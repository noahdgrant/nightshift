//! Asks a person before a session runs a command that the deploy page guards. The harness's own
//! question is the authorization: the session cannot answer it, and needs nothing kept that it
//! could write itself.
//!
//! It cannot see what a script or an alias runs, what a variable or a substitution stands for, or
//! another spelling of the same command. A session can also edit the page or the harness's
//! settings. So it catches a mistake, and is no replacement for branch rules and for keeping
//! credentials from sessions.

use std::path::Path;

use anyhow::{bail, Context, Result};
use globset::GlobBuilder;

use crate::containment::Place;
use crate::deploy_page;
use crate::forge::{
    repository_hostless, ChangeRequestName, ChangeRequestSeen, ChangeRequestVerb, Forge,
    MergeAsked, MergeRead, MergeTarget,
};
use crate::harness::{Decision, Prompts, ShellCommand};
use crate::merge_guard::reason_show;
use crate::os::{shell_named, Os, COMPOUND_WORDS, RUNNERS};
use crate::vcs::Committed;

const MERGE: &str = "merge:";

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
        Some(Guarded::Merge(_)) => None,
        Some(Guarded::Command(words)) => {
            let Some(program) = words.first() else {
                return Some(PLAIN);
            };
            // The mark or number of a list, another word than `merge:`, or a line quoted whole.
            let number = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
            let no_program = program == "*"
                || program.starts_with('-')
                || program.ends_with(':')
                || program.strip_suffix('.').is_some_and(number)
                || program.contains(char::is_whitespace);
            no_program.then_some(PLAIN)
        }
    }
}

/// `None` when the page guards none of the commands, or cannot be read. A merge that
/// names another repository is held to the page there instead, and asked about when that cannot be
/// read.
pub fn decide(
    os: &dyn Os,
    forge: &dyn Forge,
    call: &ShellCommand,
    dir: &Path,
    root: &Path,
    place: Place,
) -> Option<Decision> {
    let guards = guards_read(os, root);
    let mut merges = Merges::default();
    let found = commands_find(os, &call.script).iter().find_map(|words| {
        let found = guard_find(os, forge, dir, &guards, &call.script, words, &mut merges);
        merges.branch_moved |= words.iter().skip(1).any(|w| MOVES.contains(&w.as_str()));
        found
    })?;
    Some(person_ask(place, call.prompts, &found, YES))
}

const YES: &str = "Say yes only if that page lets you authorize it and you know what goes out.";

fn page_read(root: &Path) -> Option<String> {
    match std::fs::read(root.join(deploy_page::PATH)) {
        Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!(
                    "ns: cannot read {}, so it guards no command: {e}",
                    deploy_page::PATH
                );
            }
            None
        }
    }
}

fn guards_read(os: &dyn Os, root: &Path) -> Vec<(String, Guarded)> {
    guards_of(os, &page_read(root).unwrap_or_default())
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

/// The branches whose merge is guarded by the deploy page of the repository of `seen`, as the base
/// branch has it.
fn branches_elsewhere(
    os: &dyn Os,
    forge: &dyn Forge,
    dir: &Path,
    seen: &ChangeRequestSeen,
) -> Result<Vec<String>> {
    let read = || {
        let found = forge.base_files_read(dir, seen, &[deploy_page::PATH])?;
        let page = match found.as_slice() {
            [Committed::Missing] => "",
            [Committed::Plain(text)] => text,
            [Committed::Other] => bail!("it is not a plain file"),
            [Committed::BehindLink] => bail!("a directory of its path is a link"),
            [] | [_, _, ..] => bail!("the forge did not give it"),
        };
        let lines = deploy_page::guarded_lines(page).unwrap_or_default();
        let unread = |line: &&&str| line.starts_with(MERGE) && guarded_read(os, line).is_none();
        if let Some(line) = lines.iter().find(unread) {
            bail!("`{line}` names no one branch");
        }
        let guards = guards_of(os, page);
        let branches = branches_guarded(&guards);
        Ok(branches.into_iter().map(String::from).collect())
    };
    read().with_context(|| format!("cannot read {}", page_elsewhere(seen)))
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
    root: &Path,
    place: Place,
    prompts: Prompts,
) -> Option<ToolGuarded> {
    let guards = guards_read(os, root);
    let branches = branches_guarded(&guards);
    let ask = |found: &str| person_ask(place, prompts, found, YES);
    let sure = |seen: &ChangeRequestSeen| {
        asked.read == MergeRead::Whole
            && matches!(&asked.target, MergeTarget::Known(place) if place.names_repository_of(seen))
    };
    match elsewhere_find(os, forge, dir, asked, TOOL_FORM, &sure) {
        Elsewhere::Unknown(why) if branches.is_empty() => {
            return Some(ToolGuarded::Asks(ask(&why)))
        }
        Elsewhere::Here | Elsewhere::Unknown(_) => {}
        Elsewhere::Unguarded => return None,
        Elsewhere::Asks(found) => return Some(ToolGuarded::Asks(ask(&found))),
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
    if let Some(found) = merge_found(deploy_page::PATH, &branches, &branch) {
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
    merge_found(
        deploy_page::PATH,
        &branches_guarded(&guards_read(os, root)),
        branch,
    )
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
    guards: &[(String, Guarded)],
    script: &str,
    words: &[String],
    merges: &mut Merges,
) -> Option<String> {
    let page = deploy_page::PATH;
    for (line, guard) in guards {
        match guard {
            Guarded::Command(guard) if command_meets(guard, words) => {
                return Some(format!("{page} guards `{line}`, and this runs it."));
            }
            Guarded::Command(_) | Guarded::Merge(_) => {}
        }
    }
    let branches = branches_guarded(guards);
    let unknown = || merge_unknown(page, &branches, COMMAND_FORM);
    if let Some(asked) = forge.change_request_merge_read(words) {
        let sure = |seen: &ChangeRequestSeen| {
            stands_alone(script, words) && forge.change_request_merge_names(words, &seen.repository)
        };
        match elsewhere_find(os, forge, dir, &asked, COMMAND_FORM, &sure) {
            Elsewhere::Here => {}
            Elsewhere::Unguarded => return None,
            Elsewhere::Asks(found) => return Some(found),
            Elsewhere::Unknown(why) if branches.is_empty() => return Some(why),
            Elsewhere::Unknown(_) => return Some(unknown()),
        }
    }
    if branches.is_empty() {
        return None;
    }
    let action = forge.change_request_action_read(words)?;
    match action.verb {
        ChangeRequestVerb::Merge => {}
        ChangeRequestVerb::Close => return None,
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
        if let Some(found) = merge_found(page, &branches, branch) {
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
        ] {
            assert_eq!(line_fault(os.as_ref(), line), None, "{line}");
        }
        for line in [
            "merge:",
            "merge: a b",
            "Merge: release",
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
