//! Asks a person before a session runs a command that the deploy page guards. The harness's own
//! question is the authorization: the session cannot answer it, and needs nothing kept that it
//! could write itself. Only for a merge in the block `approvable` of the page on the base branch is
//! a kept approval enough, and a session with full access to the machine could write that one.
//!
//! It cannot see what a script or an alias runs, what a variable or a substitution stands for, or
//! another spelling of the same command. A session can also edit the page or the harness's
//! settings. So it catches a mistake, and is no replacement for branch rules and for keeping
//! credentials from sessions.

use std::io::ErrorKind;
use std::path::Path;

use anyhow::{bail, Context, Result};
use globset::GlobBuilder;

use crate::containment::Place;
use crate::deploy_page;
use crate::forge::codeowners;
use crate::forge::{
    repository_hostless, ChangeRequestName, ChangeRequestSeen, ChangeRequestVerb, Forge,
    MergeAsked, MergeRead, MergeTarget,
};
use crate::harness::{Decision, Prompts, ShellCommand};
use crate::merge_guard::reason_show;
use crate::os::{shell_named, Os, COMPOUND_WORDS, RUNNERS};
use crate::vcs::{Committed, Vcs};
use crate::workspace;

const MERGE: &str = "merge:";

/// How each hold ends, by which [`is_hold`] knows it in the run log.
const SO: &str = "so a person merges it, and no approval given beforehand covers that";

#[derive(Debug, PartialEq, Eq)]
enum Guarded {
    Command(Vec<String>),
    Merge(String),
}

/// Reads `line` as a session's command is read. `None` when it is not one command, or not one
/// branch.
fn guarded_read(os: &dyn Os, line: &str) -> Option<Guarded> {
    let (merge, rest) = match line.strip_prefix(MERGE) {
        Some(rest) => (true, rest),
        None => (false, line),
    };
    let mut commands = os.script_commands(rest);
    let mut words = commands.pop()?;
    if !commands.is_empty() {
        return None;
    }
    if merge {
        let branch = words.pop()?;
        return words.is_empty().then_some(Guarded::Merge(branch));
    }
    // What follows the guarded words is free, and may be nothing.
    while words.last().is_some_and(|word| word == "*") {
        words.pop();
    }
    (!words.is_empty()).then_some(Guarded::Command(words))
}

pub fn line_fault(os: &dyn Os, line: &str) -> Option<&'static str> {
    const PLAIN: &str = "is not the plain words of one command, or `merge: <branch>`; write `*` for a part that changes";
    if line.contains(['<', '>', '$', '&', '|', ';', '(', ')', '`']) {
        return Some(PLAIN);
    }
    match guarded_read(os, line) {
        None => Some(PLAIN),
        // No branch has one of these in its name, so they are meant to stand for a choice.
        Some(Guarded::Merge(branch)) => branch.contains(['[', ']', '?']).then_some(PLAIN),
        Some(Guarded::Command(words)) => {
            let Some(program) = words.first() else {
                return Some(PLAIN);
            };
            // The mark or number of a list, another word than `merge:`, or a line quoted whole.
            let number = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
            let no_program = program == "*"
                || program.eq_ignore_ascii_case("merge")
                || program.starts_with('-')
                || program.ends_with(':')
                || program.strip_suffix('.').is_some_and(number)
                || program.contains(char::is_whitespace);
            no_program.then_some(PLAIN)
        }
    }
}

/// The branch of a line `merge: <branch>` that has no fault.
pub fn merge_branch_read(os: &dyn Os, line: &str) -> Option<String> {
    match (line_fault(os, line), guarded_read(os, line)) {
        (None, Some(Guarded::Merge(branch))) => Some(branch),
        (Some(_), _) | (None, Some(Guarded::Command(_)) | None) => None,
    }
}

/// `None` when the page guards none of the commands. When it cannot be read whole, only what it can
/// be read to guard and every merge are asked about. A merge that names another repository is held
/// to the page there instead, and asked about when that cannot be read.
pub fn decide(
    os: &dyn Os,
    forge: &dyn Forge,
    call: &ShellCommand,
    dir: &Path,
    page: &PageHere,
    place: Place,
) -> Option<Decision> {
    let mut merges = Merges::default();
    let found = commands_find(os, &call.script).iter().find_map(|words| {
        let found = guard_find(os, forge, dir, page, &call.script, words, &mut merges);
        merges.branch_moved |= words.iter().skip(1).any(|w| MOVES.contains(&w.as_str()));
        found
    })?;
    Some(person_ask(place, call.prompts, &found, YES))
}

const YES: &str = "Say yes only if that page lets you authorize it and you know what goes out.";

fn page_read(root: &Path) -> std::io::Result<String> {
    match std::fs::read(root.join(deploy_page::PATH)) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(String::new())
        }
        Err(e) => Err(e),
    }
}

/// The deploy page as a checkout has it.
#[derive(Default)]
pub struct PageHere {
    guards: Vec<(String, Guarded)>,
    fault: Option<String>,
    /// The branch whose merge a person approved as a release.
    approved: Option<String>,
}

impl PageHere {
    pub fn read(os: &dyn Os, root: &Path) -> PageHere {
        match page_read(root) {
            Ok(page) => PageHere {
                guards: guards_of(os, &page),
                fault: deploy_page::block_fault(&page),
                approved: None,
            },
            Err(e) => PageHere {
                guards: Vec::new(),
                fault: Some(format!("{e:#}")),
                approved: None,
            },
        }
    }

    /// The page with the merge of `branch` left to the approval a person gave of it.
    pub fn approved(self, branch: &str) -> PageHere {
        PageHere {
            approved: Some(branch.to_string()),
            ..self
        }
    }

    fn merge_found(&self, branch: &str) -> Option<String> {
        if self.approved.as_deref() == Some(branch) {
            return None;
        }
        merge_found(deploy_page::PATH, &branches_guarded(&self.guards), branch)
    }

    fn merge_unread(&self) -> Option<String> {
        let fault = self.fault.as_ref()?;
        Some(format!(
            "{} cannot be read, so it is not known whether it guards this merge: {fault}.",
            deploy_page::PATH
        ))
    }

    /// Why the approval of the merge of `unit` does not let `ns` make it.
    pub fn approval_overruled(&self, unit: u64) -> Option<String> {
        let branch = format!("{}{unit}", workspace::BRANCH_PREFIX);
        self.overruled(
            |guard| like(guard, &branch),
            &format!("the change request of unit {unit}"),
            "it",
        )
    }

    /// As [`PageHere::approval_overruled`], when that holds for whatever unit.
    pub fn approvals_overruled(&self) -> Option<String> {
        self.overruled(
            |guard| guard.ends_with('*') && like(guard, workspace::BRANCH_PREFIX),
            "every unit's change request",
            "them",
        )
    }

    fn overruled(&self, met: impl Fn(&str) -> bool, what: &str, held: &str) -> Option<String> {
        const LOCAL: &str = "The page is read here as the main checkout has it, while `ns` goes by the one on the base branch of the remote.";
        let page = deploy_page::PATH;
        if let Some(fault) = &self.fault {
            return Some(format!("{page} cannot be read, so it is not known whether a person merges it all the same: {fault}. {LOCAL}"));
        }
        let branches = branches_guarded(&self.guards);
        let guard = branches.into_iter().find(|guard| met(guard))?;
        Some(format!("{page} guards `{MERGE} {guard}`, so a person merges {what} all the same, and this approval answers only what else holds {held}. {LOCAL}"))
    }
}

fn guards_of(os: &dyn Os, page: &str) -> Vec<(String, Guarded)> {
    let lines = deploy_page::guarded_lines(page).unwrap_or_default();
    lines
        .into_iter()
        .filter_map(|line| Some((line.to_string(), guarded_read(os, line)?)))
        .collect()
}

fn branches_guarded(guards: &[(String, Guarded)]) -> Vec<&str> {
    guards
        .iter()
        .filter_map(|(_, guard)| match guard {
            Guarded::Merge(branch) => Some(branch.as_str()),
            Guarded::Command(_) => None,
        })
        .collect()
}

fn page_elsewhere(seen: &ChangeRequestSeen) -> String {
    format!("{} of {}", deploy_page::PATH, seen.repository_short())
}

fn page_committed(found: &Committed) -> Result<&str> {
    Ok(match found {
        Committed::Missing => "",
        Committed::Plain(text) => text,
        Committed::Other => bail!("it is not a plain file"),
        Committed::BehindLink => bail!("a directory of its path is a link"),
    })
}

/// The branches whose merge the page guards, as a base branch has it.
fn branches_committed(os: &dyn Os, found: &Committed) -> Result<Vec<String>> {
    let page = page_committed(found)?;
    if let Some(fault) = deploy_page::block_fault(page) {
        bail!("{fault}");
    }
    let guards = guards_of(os, page);
    let branches = branches_guarded(&guards);
    Ok(branches.into_iter().map(String::from).collect())
}

/// Why `ns` itself does not merge the change request of `branch`: the page of `commit`, the base
/// branch's newest, guards that, or cannot be read.
pub fn merge_hold(
    os: &dyn Os,
    vcs: &dyn Vcs,
    dir: &Path,
    commit: &str,
    branch: &str,
) -> Result<Option<String>> {
    let found = codeowners::committed_get(vcs, dir, commit, deploy_page::PATH)?;
    Ok(match branches_committed(os, &found) {
        Ok(branches) => branches
            .iter()
            .find(|guard| like(guard, branch))
            .map(|guard| format!("{} guards `{MERGE} {guard}`, {SO}", deploy_page::PATH)),
        Err(e) => Some(unread_hold(&format!("{e:#}"))),
    })
}

/// As [`merge_hold`], where there is no page to read.
pub fn unread_hold(why: &str) -> String {
    format!(
        "{} of the base branch cannot be read: {}, {SO}",
        deploy_page::PATH,
        reason_show(why)
    )
}

/// The rules `ns` read are those of `base`, so it merges into no other branch.
pub fn elsewhere_hold(into: &str, base: &str) -> String {
    format!("the change request merges into `{into}` and not into the base branch `{base}`, {SO}")
}

pub fn is_hold(hold: &str) -> bool {
    hold.ends_with(SO)
}

/// The branches whose merge is guarded by the deploy page of the repository of `seen`, as the base
/// branch has it.
fn branches_elsewhere(
    os: &dyn Os,
    forge: &dyn Forge,
    dir: &Path,
    seen: &ChangeRequestSeen,
) -> Result<Vec<String>> {
    page_of_base(forge, dir, seen)
        .and_then(|found| branches_committed(os, &found))
        .with_context(|| format!("cannot read {}", page_elsewhere(seen)))
}

fn page_of_base(forge: &dyn Forge, dir: &Path, seen: &ChangeRequestSeen) -> Result<Committed> {
    let mut found = forge.base_files_read(dir, seen, &[deploy_page::PATH])?;
    match (found.pop(), found.is_empty()) {
        (Some(page), true) => Ok(page),
        (Some(_), false) | (None, _) => bail!("the forge did not give it"),
    }
}

/// Why no message in the chat approves the merge of `seen` as a release. The page of the base branch
/// says it, for a session can edit the one of its checkout.
pub fn release_refusal(
    os: &dyn Os,
    forge: &dyn Forge,
    dir: &Path,
    seen: &ChangeRequestSeen,
) -> Option<String> {
    let (page, base) = (deploy_page::PATH, &seen.base);
    let read = || {
        let found = page_of_base(forge, dir, seen)?;
        let text = page_committed(&found)?;
        if let Some(fault) = deploy_page::approvable_fault(text) {
            bail!("{fault}");
        }
        let lines = deploy_page::approvable_lines(text).unwrap_or_default();
        anyhow::Ok(lines.iter().any(|line| {
            merge_branch_read(os, line).is_some_and(|branch| like(&branch, &seen.head.branch))
        }))
    };
    match read() {
        Ok(true) => None,
        Ok(false) => Some(format!(
            "{page} on `{base}` does not let a person approve the merge of `{}` in the chat, for which it needs a block that starts with ```approvable and has `{MERGE} <branch>`",
            seen.head.branch
        )),
        Err(e) => Some(format!(
            "{page} on `{base}` cannot be read: {}",
            reason_show(&format!("{e:#}"))
        )),
    }
}

/// Why a person is asked before any merge of `seen`, which is in another repository than the
/// session.
pub fn elsewhere_guarded(
    os: &dyn Os,
    forge: &dyn Forge,
    dir: &Path,
    seen: &ChangeRequestSeen,
) -> Result<Option<String>> {
    let branches = branches_elsewhere(os, forge, dir, seen)?;
    let branches: Vec<&str> = branches.iter().map(String::as_str).collect();
    Ok(merge_found(
        &page_elsewhere(seen),
        &branches,
        &seen.head.branch,
    ))
}

enum Elsewhere {
    /// The page here judges it, for it may merge in this repository.
    Here,
    Unguarded,
    Asks(String),
    Unknown(String),
}

/// Holds a merge that names its repository itself to the page there. `sure` says whether the call
/// is known to merge what was looked up, in the repository it names, and nothing else.
fn elsewhere_find(
    os: &dyn Os,
    forge: &dyn Forge,
    dir: &Path,
    asked: &MergeAsked,
    form: &str,
    sure: &dyn Fn(&ChangeRequestSeen) -> bool,
) -> Elsewhere {
    let place = match &asked.target {
        MergeTarget::Known(place) if place.anywhere() => place,
        MergeTarget::Known(_) | MergeTarget::Unknown => return Elsewhere::Here,
    };
    let seen = match forge.change_request_see(dir, place) {
        Ok(seen) => seen,
        Err(e) => {
            return Elsewhere::Unknown(format!(
                "The forge does not say which change request this merges, so it is not known whether a deploy page guards it ({}).",
                reason_show(&format!("{e:#}"))
            ))
        }
    };
    // A repository without a remote has no name.
    let here = forge.repository_name_get(dir).ok();
    if here
        .as_ref()
        .is_some_and(|here| here.eq_ignore_ascii_case(&seen.repository))
    {
        return Elsewhere::Here;
    }
    let page = page_elsewhere(&seen);
    let branches = match branches_elsewhere(os, forge, dir, &seen) {
        Ok(branches) => branches,
        Err(e) => {
            return Elsewhere::Asks(format!(
                "It is not known whether the deploy page there guards this merge ({}).",
                reason_show(&format!("{e:#}"))
            ))
        }
    };
    let branches: Vec<&str> = branches.iter().map(String::as_str).collect();
    if let Some(found) = merge_found(&page, &branches, &seen.head.branch) {
        return Elsewhere::Asks(found);
    }
    let sure = sure(&seen);
    if !sure && !branches.is_empty() {
        return Elsewhere::Asks(merge_unknown(&page, &branches, form));
    }
    // The environment of the command can change the host that a name without one is on.
    let named_apart = here.is_some_and(|here| {
        !repository_hostless(&here).eq_ignore_ascii_case(seen.repository_short())
    });
    if sure && named_apart {
        Elsewhere::Unguarded
    } else {
        Elsewhere::Here
    }
}

pub enum ToolGuarded {
    Asks(Decision),
    /// The change request looked up is not guarded, but the call names too little for the tool to
    /// be sure to take the same one.
    NamedTooLittle(Decision),
}

impl ToolGuarded {
    pub fn said_add(self, more: &str) -> ToolGuarded {
        let add = |decision| match decision {
            Decision::Ask(why) => Decision::Ask(format!("{why} {more}")),
            Decision::Refuse(why) => Decision::Refuse(format!("{why} {more}")),
            Decision::Allow(why) => Decision::Allow(why),
        };
        match self {
            ToolGuarded::Asks(decision) => ToolGuarded::Asks(add(decision)),
            ToolGuarded::NamedTooLittle(decision) => ToolGuarded::NamedTooLittle(add(decision)),
        }
    }

    pub fn decision(self) -> Decision {
        match self {
            ToolGuarded::Asks(decision) | ToolGuarded::NamedTooLittle(decision) => decision,
        }
    }
}

pub fn tool_decide(
    os: &dyn Os,
    forge: &dyn Forge,
    asked: &MergeAsked,
    dir: &Path,
    page: &PageHere,
    place: Place,
    prompts: Prompts,
) -> Option<ToolGuarded> {
    let branches = branches_guarded(&page.guards);
    let ask = |found: &str| person_ask(place, prompts, found, YES);
    let sure = |seen: &ChangeRequestSeen| {
        asked.read == MergeRead::Whole
            && matches!(&asked.target, MergeTarget::Known(place) if place.names_repository_of(seen))
    };
    match elsewhere_find(os, forge, dir, asked, TOOL_FORM, &sure) {
        Elsewhere::Unknown(why) if branches.is_empty() && page.fault.is_none() => {
            return Some(ToolGuarded::Asks(ask(&why)))
        }
        Elsewhere::Here | Elsewhere::Unknown(_) => {}
        Elsewhere::Unguarded => return None,
        Elsewhere::Asks(found) => return Some(ToolGuarded::Asks(ask(&found))),
    }
    if let Some(unread) = page.merge_unread() {
        return Some(ToolGuarded::Asks(ask(&unread)));
    }
    if branches.is_empty() {
        return None;
    }
    let seen = match &asked.target {
        MergeTarget::Known(at) => forge.change_request_see(dir, at).ok().map(|seen| {
            // The tool may look from another directory than this hook does.
            let same = at.anywhere() || asked.commit.as_ref() == Some(&seen.commit);
            (seen.head.branch, same)
        }),
        MergeTarget::Unknown => None,
    };
    let unknown = || ask(&merge_unknown(deploy_page::PATH, &branches, TOOL_FORM));
    let Some((branch, same)) = seen else {
        return Some(ToolGuarded::Asks(unknown()));
    };
    if let Some(found) = page.merge_found(&branch) {
        return Some(ToolGuarded::Asks(ask(&found)));
    }
    match asked.read {
        MergeRead::InPart => Some(ToolGuarded::Asks(unknown())),
        MergeRead::Whole => (!same).then(|| ToolGuarded::NamedTooLittle(unknown())),
    }
}

pub fn unanswered(place: Place, prompts: Prompts) -> Decision {
    let found = "The forge did not say in time which branch this merges, so it is not known whether a deploy page guards it.";
    person_ask(place, prompts, found, YES)
}

const COMMAND_FORM: &str = "Written as `gh pr merge <number>`, for another repository with nothing before or after it and no quotes, and with no option but `--squash`, `--merge`, `--rebase`, `--delete-branch`, `--match-head-commit <commit>` or, for another repository, `--repo <owner>/<name>`, it can be looked up.";

const TOOL_FORM: &str = "Asked with the number and the repository of one change request, and nothing else but how to merge it and its newest commit, it can be looked up.";

fn merge_found(page: &str, branches: &[&str], branch: &str) -> Option<String> {
    let guard = branches.iter().find(|guard| like(guard, branch))?;
    Some(format!(
        "{page} guards `{MERGE} {guard}`, and this merges the change request of `{branch}`."
    ))
}

/// Why a person is asked before any merge of the change request of `branch`.
pub fn branch_guarded(os: &dyn Os, root: &Path, branch: &str) -> Option<String> {
    let page = PageHere::read(os, root);
    page.merge_unread().or_else(|| page.merge_found(branch))
}

fn merge_unknown(page: &str, branches: &[&str], form: &str) -> String {
    format!(
        "{page} guards `{MERGE} {}`, and it is not known which branch this merges. {form}",
        branches.join("`, `")
    )
}

pub fn person_ask(place: Place, prompts: Prompts, found: &str, yes: &str) -> Decision {
    match (place, prompts) {
        (Place::Outside, Prompts::Shown) => Decision::Ask(format!(
            "{found} {yes} (To the session: a person answers this. If nobody can, do not look for another way to run it: stop, and leave the command to a person.)"
        )),
        (Place::Outside, Prompts::Skipped) => Decision::Refuse(format!(
            "{found} A person must be asked first, and this session's permission mode may skip the question. Do not look for another way to run it: a person runs it, or changes the mode so that they are asked."
        )),
        (Place::Session, _) => Decision::Refuse(format!(
            "{found} A person must be asked first, and nobody is there in a session ns started. Do not look for another way to run it: say in your reply that a person must."
        )),
    }
}

/// The simple commands of `script`, and for one that runs another, such as `sudo` or `if`, each
/// command that may start in its words, also inside a word that is given to a shell.
pub fn commands_find(os: &dyn Os, script: &str) -> Vec<Vec<String>> {
    let commands = os.script_commands(script).into_iter();
    commands
        .flat_map(|words| command_find(os, words, script.len()))
        .collect()
}

pub fn command_find(os: &dyn Os, words: Vec<String>, script_length: usize) -> Vec<Vec<String>> {
    let mut found = Vec::new();
    if words
        .first()
        .is_some_and(|w| RUNNERS.contains(&file_name(w)) || COMPOUND_WORDS.contains(&w.as_str()))
    {
        let mut left = words.as_slice();
        let mut in_shell = false;
        while let Some((passed, after @ [word, ..])) = left.split_first() {
            left = after;
            in_shell |= shell_named(passed);
            found.push(after.to_vec());
            // Shorter than the script, so this ends.
            if in_shell && word.contains(char::is_whitespace) && word.len() < script_length {
                found.extend(commands_find(os, word));
            }
        }
    }
    found.push(words);
    found
}

const MOVES: [&str; 3] = ["checkout", "co", "switch"];

#[derive(Default)]
struct Merges {
    looked_up: Vec<(ChangeRequestName, Option<String>)>,
    /// A command before may have moved the checkout to another branch, so what the forge says now
    /// of the change request of the current one is not what will be merged.
    branch_moved: bool,
}

fn guard_find(
    os: &dyn Os,
    forge: &dyn Forge,
    dir: &Path,
    here: &PageHere,
    script: &str,
    words: &[String],
    merges: &mut Merges,
) -> Option<String> {
    let page = deploy_page::PATH;
    for (line, guard) in &here.guards {
        match guard {
            Guarded::Command(guard) if command_meets(guard, words) => {
                return Some(format!("{page} guards `{line}`, and this runs it."));
            }
            Guarded::Command(_) | Guarded::Merge(_) => {}
        }
    }
    let branches = branches_guarded(&here.guards);
    let unknown = || merge_unknown(page, &branches, COMMAND_FORM);
    if let Some(asked) = forge.change_request_merge_read(words) {
        let sure = |seen: &ChangeRequestSeen| {
            stands_alone(script, words) && forge.change_request_merge_names(words, &seen.repository)
        };
        match elsewhere_find(os, forge, dir, &asked, COMMAND_FORM, &sure) {
            Elsewhere::Here => {}
            Elsewhere::Unguarded => return None,
            Elsewhere::Asks(found) => return Some(found),
            Elsewhere::Unknown(why) if branches.is_empty() && here.fault.is_none() => {
                return Some(why)
            }
            Elsewhere::Unknown(_) => return Some(here.merge_unread().unwrap_or_else(unknown)),
        }
    }
    if here.fault.is_none() && branches.is_empty() {
        return None;
    }
    let action = forge.change_request_action_read(words)?;
    match action.verb {
        ChangeRequestVerb::Merge => {}
        ChangeRequestVerb::Close => return None,
    }
    if let Some(unread) = here.merge_unread() {
        return Some(unread);
    }
    let known = merges
        .looked_up
        .iter()
        .find(|(name, _)| *name == action.name);
    let branch = match known {
        _ if merges.branch_moved && action.name == ChangeRequestName::CurrentBranch => None,
        Some((_, branch)) => branch.clone(),
        None => {
            let found = forge.change_request_find(dir, &action.name).ok();
            let branch = found.map(|found| found.branch);
            merges.looked_up.push((action.name, branch.clone()));
            branch
        }
    };
    if let Some(branch) = &branch {
        if let Some(found) = here.merge_found(branch) {
            return Some(found);
        }
        // One that is not read whole may merge another than the one that was looked up.
        if forge.change_request_action_sure(dir, words) {
            return None;
        }
    }
    Some(unknown())
}

/// Whether `script` is `words` and nothing else, in characters that no shell makes something else
/// of. Whatever is not known to be harmless may change what a merge beside it or in it does.
pub fn stands_alone(script: &str, words: &[String]) -> bool {
    let harmless = |c: char| c.is_ascii_alphanumeric() || " -_./:=".contains(c);
    script.chars().all(harmless)
        && script
            .split_whitespace()
            .eq(words.iter().map(String::as_str))
}

fn command_meets(guard: &[String], words: &[String]) -> bool {
    let (Some((program, guard)), Some((first, words))) = (guard.split_first(), words.split_first())
    else {
        return false;
    };
    if !like(file_name(program), file_name(first)) {
        return false;
    }
    let mut words = words.iter();
    guard.iter().all(|wanted| {
        let mut value_may_follow = false;
        for word in words.by_ref() {
            if like(wanted, word) {
                return true;
            }
            // `+` starts the toolchain of `cargo`.
            let option = word.starts_with(['-', '+']);
            if !option && !value_may_follow {
                return false;
            }
            value_may_follow = option && !word.contains('=');
        }
        false
    })
}

pub fn file_name(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

fn like(pattern: &str, text: &str) -> bool {
    let parts: Vec<String> = pattern.split('*').map(globset::escape).collect();
    GlobBuilder::new(&parts.join("*"))
        .build()
        .is_ok_and(|glob| glob.compile_matcher().is_match(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::os;

    fn meets(guard: &str, command: &str) -> bool {
        let words: Vec<String> = command.split(' ').map(String::from).collect();
        let Some(Guarded::Command(guard)) = guarded_read(os::get().as_ref(), guard) else {
            panic!("{guard} is no command")
        };
        command_meets(&guard, &words)
    }

    #[test]
    fn a_command_meets_a_guard_whose_words_it_starts_with_options_between_them_aside() {
        for (guard, command) in [
            ("cargo publish", "cargo publish"),
            ("cargo publish", "cargo publish -p a --locked"),
            ("cargo publish", "cargo +nightly --locked publish"),
            ("cargo publish", "/usr/bin/cargo --config x publish"),
            (
                "./scripts/deploy.sh production",
                "scripts/deploy.sh --fast production",
            ),
            ("git push origin v*", "git -C cli push -f origin v1.2.0"),
            ("kubectl -n prod apply", "kubectl -n prod apply -f x"),
            (
                "gh workflow run release[1].yml",
                "gh workflow run release[1].yml",
            ),
            ("NODE_ENV=production npm run deploy", "npm run deploy"),
            ("AWS_PROFILE=prod ./deploy.sh", "./deploy.sh"),
            ("cargo publish # crates.io", "cargo publish"),
            ("cargo publish *", "cargo publish"),
            ("cargo publish *", "cargo publish -p a"),
            ("make 'ship'", "make ship"),
        ] {
            assert!(meets(guard, command), "{guard}: {command}");
        }
        for (guard, command) in [
            ("cargo publish", "cargo test publish"),
            ("cargo publish", "cargo"),
            ("cargo publish", "echo cargo publish"),
            ("cargo publish", "cargo --config=x test publish"),
            ("cargo publish", "cargo publisher"),
            (
                "./scripts/deploy.sh production",
                "scripts/deploy.sh staging",
            ),
            ("git push origin v*", "git push origin main"),
        ] {
            assert!(!meets(guard, command), "{guard}: {command}");
        }
    }

    #[test]
    fn a_line_that_could_guard_nothing_has_a_fault() {
        let os = os::get();
        for line in [
            "cargo publish # crates.io",
            "AWS_PROFILE=prod ./deploy.sh",
            "merge: release-please--*",
            "merge: release # of each week",
            "git push origin v*",
            "gh workflow run release[1].yml",
            "git merge release",
            "merge: {a,b}",
        ] {
            assert_eq!(line_fault(os.as_ref(), line), None, "{line}");
        }
        for line in [
            "merge:",
            "merge: a b",
            "Merge: release",
            "merge : *",
            "Merge release",
            "MERGE",
            "merge: v[1",
            "merge: v1]",
            "merge: v?",
            "- cargo publish",
            "* cargo publish",
            "1. cargo publish",
            "'cargo publish'",
            "\"cargo publish\"",
            "*",
            "X=1",
            "git push origin v<version>",
            "make a && make b",
            "`cargo publish`",
        ] {
            assert!(line_fault(os.as_ref(), line).is_some(), "{line}");
        }
    }
}
