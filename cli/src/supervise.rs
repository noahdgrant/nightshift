//! The rules of `ns-supervise` for a session that supervises `ns`, which loads the skill once and
//! can lose it when its context is summarised. A hook only wires the harness to `ns hook run`, so
//! the rules are kept and tested here.

use std::path::Path;

use anyhow::Result;
use chrono::{DateTime, Local};
use serde_json::{json, Value};

use crate::approvals::{approval_in_force, Approval, Approvals};
use crate::containment::Place;
use crate::deploy_guard::{commands_find, person_ask, stands_alone};
use crate::forge::{ChangeRequestName, ChangeRequestSeen, ChangeRequestVerb, Forge};
use crate::harness::{self, Decision, Hook, HookEvent, Kind, Prompts};
use crate::layer::{self, Layer, Recorded};
use crate::manifest::{self, CheckBeforeFinish, CheckBeforeMerge, SuperviseHooks};
use crate::merge_guard::YES;
use crate::merge_holds::{CommitNamed, Held, ToolCall};
use crate::os::{self, Os};
use crate::record::Record;
use crate::record_approval::{by_hand, MARKERS};
use crate::runlog::{Entry, RunLog};
use crate::vcs::Vcs;
use crate::{deploy_page, finish, loose, workspace};

/// What every command of these hooks and those of `finish` contains, and no other hook's does: how
/// `ns` tells its own apart from the rest of the settings when it replaces them.
pub const OWNED: &str = "ns hook ";

const PRE_TOOL: Hook = Hook {
    event: HookEvent::ShellCommand,
    command: "command -v ns >/dev/null 2>&1 && ns hook run pre-tool || true",
};

const TOOL_CALL: Hook = Hook {
    event: HookEvent::ToolCall,
    command: PRE_TOOL.command,
};

const HOOKS: [Hook; 2] = [
    Hook {
        event: HookEvent::SessionStart,
        command: "command -v ns >/dev/null 2>&1 && ns hook run session-start || true",
    },
    PRE_TOOL,
];

/// [`HOOKS`] as the versions before `ns <noun> <verb>` spelled them.
const HOOKS_OLD: [Hook; 2] = [
    Hook {
        event: HookEvent::SessionStart,
        command: "command -v ns >/dev/null 2>&1 && ns hook session-start || true",
    },
    Hook {
        event: HookEvent::ShellCommand,
        command: "command -v ns >/dev/null 2>&1 && ns hook pre-tool || true",
    },
];

pub fn hooks_wanted(root: &Path) -> Result<Vec<Hook>> {
    let supervised = match layer::read(root)? {
        Recorded::NotSetUp => return Ok(Vec::new()),
        Recorded::Named(Layer::Framework) => SuperviseHooks::Off,
        Recorded::Unnamed | Recorded::Named(Layer::Factory) => {
            manifest::supervise_hooks_read(root)?
        }
    };
    let merges = manifest::check_before_merge_read(root)?;
    let mut wanted = Vec::new();
    match supervised {
        SuperviseHooks::On => {
            wanted.extend(HOOKS);
            wanted.push(TOOL_CALL);
        }
        SuperviseHooks::Off if merges == CheckBeforeMerge::On || deploy_page::exists(root) => {
            wanted.extend([PRE_TOOL, TOOL_CALL]);
        }
        SuperviseHooks::Off => {}
    }
    match manifest::check_before_finish_read(root)? {
        CheckBeforeFinish::On => wanted.extend(finish::HOOKS),
        CheckBeforeFinish::Off => {}
    }
    Ok(wanted)
}

/// Whether the hooks that `ns` wants are there and look at what a session gives a tool.
pub fn tool_calls_held(root: &Path) -> Result<bool> {
    let wanted = hooks_wanted(root)?;
    Ok(wanted.contains(&TOOL_CALL) && harness::get().hooks_current(root, &wanted, OWNED)?)
}

/// Returns words that end a sentence begun with "the hooks that".
pub fn hooks_describe(root: &Path, hooks: &[Hook]) -> String {
    let holds = |these: &[Hook]| these.iter().all(|h| hooks.contains(h));
    [
        (
            holds(&HOOKS),
            "hold a session supervising ns to ns-supervise",
        ),
        (holds(&[TOOL_CALL]), "hold a merge that must wait"),
        (
            holds(&[PRE_TOOL]) && deploy_page::exists(root),
            "ask before what the deploy page guards",
        ),
        (
            holds(&finish::HOOKS),
            "tell a session to run the checks before it finishes",
        ),
    ]
    .into_iter()
    .filter(|(there, _)| *there)
    .map(|(_, what)| what)
    .collect::<Vec<_>>()
    .join(" or ")
}

/// The hook also runs without these rules, for a deploy page and for merges. Settings that cannot
/// be read turn nothing off.
pub fn rules_wanted(root: &Path) -> SuperviseHooks {
    match layer::read(root) {
        Ok(Recorded::Named(Layer::Framework)) => SuperviseHooks::Off,
        Ok(Recorded::Named(Layer::Factory) | Recorded::Unnamed | Recorded::NotSetUp) | Err(_) => {
            manifest::supervise_hooks_read(root).unwrap_or(SuperviseHooks::On)
        }
    }
}

pub struct Installed {
    pub harness: Kind,
    pub written: bool,
}

pub fn install(root: &Path, kinds: &[Kind]) -> Result<Vec<Installed>> {
    let hooks = hooks_wanted(root)?;
    kinds
        .iter()
        .map(|kind| {
            Ok(Installed {
                harness: *kind,
                written: harness::of(*kind).hooks_set(root, &hooks, OWNED)?,
            })
        })
        .collect()
}

/// Settings that hold other hooks, or none, are left as they are.
///
/// An old version has neither the hooks of `finish` nor [`TOOL_CALL`], so they go. It knows no
/// deploy page either, so a [`PRE_TOOL`] without the rest of [`HOOKS`] goes too: it would hold the
/// session to the rules of `ns-supervise`.
pub fn respell(root: &Path, kinds: &[Kind], version: &str) -> Result<()> {
    let mut respelled: Vec<(Vec<Hook>, &[Hook])> = Vec::new();
    if crate::dispatch::spelled_old(version) {
        for (shared, to) in [(&HOOKS[..], &HOOKS_OLD[..]), (&[PRE_TOOL], &[]), (&[], &[])] {
            for merges in [&[][..], &[TOOL_CALL]] {
                for finish in [&[][..], &finish::HOOKS] {
                    respelled.push(([shared, merges, finish].concat(), to));
                }
            }
        }
    } else {
        respelled.push((HOOKS_OLD.to_vec(), &HOOKS));
    }
    for kind in kinds {
        let harness = harness::of(*kind);
        for (from, to) in &respelled {
            if harness.hooks_current(root, from, OWNED)? {
                harness.hooks_set(root, to, OWNED)?;
                break;
            }
        }
    }
    Ok(())
}

const PUSH: &str = "This pushes to an ns/<unit> branch by hand. ns then finds the unit's change request at a commit its workspace does not hold, and stops. Bring a unit's change request up to date, or resume the unit, with `ns unit run <unit>`.";

pub const MERGE_APPROVED: &str = "merge_approved";

/// The hook cannot hear what the person said, so it asks.
const APPROVE: &str = "This records that a person approved the spec or the plan of a unit. Only the person approves, after they have read that text: go on only when they said so, in this conversation.";

/// Not seen are the words of a comment kept in a file, and a call of the forge's API by another
/// tool.
pub fn approves(forge: &dyn Forge, script: &str, commands: &[Vec<String>]) -> bool {
    let by_ns = commands.iter().any(|words| {
        let after = words.windows(2).position(|w| w == ["unit", "approve"]);
        let after = after.and_then(|at| words.get(at..)).unwrap_or_default();
        after
            .iter()
            .any(|w| w.starts_with("--spec") || w.starts_with("--plan"))
    });
    let marked = MARKERS.iter().any(|m| script.contains(m))
        || [Record::Spec, Record::Plan]
            .iter()
            .any(|r| script.contains(&by_hand(*r)));
    by_ns
        || (marked && {
            let guarded = forge.guarded_get();
            let tools: Vec<&str> = guarded
                .commands
                .iter()
                .filter_map(|c| c.split(' ').next())
                .collect();
            let is_tool = |word: &String| {
                Path::new(word)
                    .file_name()
                    .is_some_and(|name| tools.iter().any(|t| name == *t))
            };
            commands.iter().flatten().any(is_tool)
        })
}

const APPROVE_OTHER: &str = "This records that a person lets sessions merge change requests that `ns` did not make without being asked. Only a person gives that approval.";
const APPROVE_OTHER_YES: &str = "Say yes only if you want exactly this.";

/// This holds wherever merges are held, so also without the rules of `ns-supervise`.
pub fn other_approval_decide(
    os: &dyn Os,
    script: &str,
    place: Place,
    prompts: Prompts,
) -> Option<Decision> {
    let gives = commands_find(os, script).iter().any(|words| {
        let after = words.windows(2).position(|w| w == ["unit", "approve"]);
        let revokes = is_ns(words) && words.iter().any(|w| w == "--revoke");
        // It records an approval from the message it is given.
        let mut rest = words.iter();
        if ["hook", "run", "prompt"]
            .iter()
            .all(|w| rest.any(|r| r == w))
        {
            return true;
        }
        !revokes
            && after
                .and_then(|at| words.get(at..))
                .unwrap_or_default()
                .iter()
                .any(|w| w.starts_with("--other-changes") || w.starts_with("--change-request"))
    });
    gives.then(|| person_ask(place, prompts, APPROVE_OTHER, APPROVE_OTHER_YES))
}

fn is_ns(words: &[String]) -> bool {
    let program = words.iter().find(|w| !os::assigns(w));
    program.is_some_and(|program| program.rsplit('/').next() == Some("ns"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtherApprovals {
    Answer,
    /// Nothing looks at the checks of a merge, so a person does.
    ChecksOff,
    /// None counts here, or something else is asked about that none answers.
    None,
}

const MERGE_OTHER: &str = "To let sessions merge without this question, a person sends the whole message `approve <number>` in this chat, or runs `ns unit approve --change-request <number>` for this one at its present commit, or `ns unit approve --all --until <time> --other-changes` for all of this repository until then. For a change request of another repository, the message is `approve <owner>/<name> <number>` and the command has `--repository <owner>/<name>` too. After that a session merges without anyone being asked, when it names the commit:";

const MERGE_OTHER_FORM: &str = "`gh pr merge <number> --squash --match-head-commit <commit>`, with `--repo <owner>/<name>`, unquoted, for another repository and nothing before or after it, or a merge tool that takes `expectedHeadSha`, given only that, `number`, `repository` as `<owner>/<name>`, and `method`: without `repository` no approval covers a merge by a tool. The commit is the full one that was reviewed, and the newest of the change request.";

const MERGE_CHECKS_OFF: &str = "No approval given beforehand answers this while `before_merge` under `[check]` in .nightshift/nightshift.toml is false, for then nothing looks at the checks.";

const MERGE_APPROVAL: &str = "An approval with `ns unit approve` covers only a script of nothing but approved merges, each written as `gh pr merge <number or address>` with no option but `--squash`, `--merge`, `--rebase`, `--delete-branch` or `--match-head-commit <commit>`.";

const CLOSE: &str = "It cannot be told for certain which change request this closes, and closing the one of an ns/<unit> branch by hand leaves the unit stuck. Write it as `gh pr close <number>`, with nothing before or after it and no option but `--comment <text>`, whose text holds no `$`, `>`, `<` or backtick, and `--delete-branch`.";

const MERGE_TWO: &str = "Two people must approve this change on the forge before it merges ([merge] two_approvals), and this command does not look whether they have.";

const MERGE_TWO_RUN: &str = "`ns unit run <unit> --merge` does, and merges it once they have.";

/// What the version control or the forge cannot say is let through, but for a close that is not
/// read whole.
pub fn shell_command_decide(
    os: &dyn Os,
    vcs: &dyn Vcs,
    forge: &dyn Forge,
    script: &str,
    dir: &Path,
) -> Option<Decision> {
    let unit_branch = |branch: &str| branch.starts_with(workspace::BRANCH_PREFIX);
    let commands = os.script_commands(script);
    let mut ask = approves(forge, script, &commands).then(|| Decision::Ask(APPROVE.to_string()));
    for words in &commands {
        let words = os::compound_strip(words);
        if let Ok(Some(branches)) = vcs.push_branches_find(dir, words) {
            if branches.iter().any(|b| unit_branch(b)) {
                return Some(Decision::Refuse(PUSH.to_string()));
            }
        }
        let Some(action) = forge.change_request_action_read(words) else {
            continue;
        };
        match action.verb {
            ChangeRequestVerb::Close => {}
            ChangeRequestVerb::Merge => continue,
        }
        let found = forge.change_request_find(dir, &action.name).ok();
        if let Some(found) = found.filter(|found| found.own && unit_branch(&found.branch)) {
            return Some(Decision::Refuse(format!(
                "This closes the change request of an ns unit ({}). Closing one by hand leaves the unit stuck. Resume the unit with `ns unit run <unit>`, or start it over with `ns unit run <unit> --fresh`.",
                found.branch
            )));
        }
        if !script_is_sure(forge, script, &commands, dir) {
            ask = Some(Decision::Ask(CLOSE.to_string()));
        }
    }
    ask
}

/// What stands before a merge or a close, or in it unseen, can make it act on another repository or
/// branch than it is looked up in. The splitter does not report code that a substitution, a
/// redirection or an assignment hides, so a script with any of them is not sure.
fn script_is_sure(forge: &dyn Forge, script: &str, commands: &[Vec<String>], dir: &Path) -> bool {
    commands_are_plain(forge, script, commands)
        && commands
            .iter()
            .all(|words| forge.change_request_action_sure(dir, words))
}

fn commands_are_plain(forge: &dyn Forge, script: &str, commands: &[Vec<String>]) -> bool {
    script_is_plain(script)
        && commands.iter().all(|words| {
            forge
                .change_request_action_read(words)
                // A merge can delete the current branch and leave the checkout on another.
                .is_some_and(|a| a.name != ChangeRequestName::CurrentBranch || commands.len() == 1)
        })
}

pub struct Merging<'a> {
    pub os: &'a dyn Os,
    pub forge: &'a dyn Forge,
    pub approvals: &'a dyn Approvals,
    pub log: Option<&'a RunLog>,
    pub place: Place,
    pub prompts: Prompts,
    pub dir: &'a Path,
    pub others: OtherApprovals,
}

#[derive(Clone, Copy)]
pub enum MergeBy<'a> {
    Script(&'a str),
    Tool,
}

impl Merging<'_> {
    pub fn merge_decide(&self, by: MergeBy, held: &[Option<Held>]) -> Option<Decision> {
        if held.iter().all(Option::is_none) {
            return None;
        }
        if let Some(allowed) = self.approved_find(by, held) {
            let mut recorded = true;
            for entry in &allowed {
                let Some(log) = self.log else { break };
                if let Err(e) = log.append(entry) {
                    eprintln!("ns: cannot log the merge an approval allowed: {e:#}");
                    let entry: Entry = loose::object_read(entry.clone()).unwrap_or_default();
                    recorded &= entry.unit.is_some();
                }
            }
            if recorded {
                return Some(Decision::Allow(
                    "A person approved this merge ahead of time with `ns unit approve`."
                        .to_string(),
                ));
            }
        }
        if let Some(refused) = self.approved_unnamed_refuse(by, held) {
            return Some(refused);
        }
        let held: Vec<&Held> = held.iter().flatten().collect();
        let mut found: Vec<String> = Vec::new();
        for said in held.iter().map(|h| h.say()) {
            if !found.contains(&said) {
                found.push(said);
            }
        }
        let units: Vec<_> = held
            .iter()
            .filter(|h| matches!(h, Held::For { unit: Some(_), .. }))
            .collect();
        if held.iter().any(|h| h.other_coverable()) {
            match self.others {
                OtherApprovals::Answer => found.push(format!("{MERGE_OTHER} {MERGE_OTHER_FORM}")),
                OtherApprovals::ChecksOff => found.push(MERGE_CHECKS_OFF.to_string()),
                OtherApprovals::None => {}
            }
        }
        if units.iter().any(|h| h.needs_two()) {
            found.push(MERGE_TWO.to_string());
            if units.iter().any(|h| h.needs_two() && !h.deploy_guarded()) {
                found.push(MERGE_TWO_RUN.to_string());
            }
        } else if units.iter().any(|h| !h.deploy_guarded()) {
            found.push(MERGE_APPROVAL.to_string());
        }
        Some(person_ask(self.place, self.prompts, &found.join(" "), YES))
    }

    fn approved_find(&self, by: MergeBy, held: &[Option<Held>]) -> Option<Vec<Value>> {
        // What an approval may cover first, for the rest can ask the forge.
        let allowed: Vec<Value> = held
            .iter()
            .map(|held| self.approval_entry(held.as_ref()?))
            .collect::<Option<_>>()?;
        self.form_sure(by, held).then_some(allowed)
    }

    /// Whether what is run merges these very change requests and does nothing else.
    fn form_sure(&self, by: MergeBy, held: &[Option<Held>]) -> bool {
        match by {
            MergeBy::Script(script) => {
                let commands = self.os.script_commands(script);
                let sure = |words: &[String], held: &Held| {
                    self.forge.change_request_action_sure(self.dir, words)
                        || self.merges_elsewhere(script, words, held)
                };
                commands.len() == held.len()
                    && commands_are_plain(self.forge, script, &commands)
                    && commands
                        .iter()
                        .zip(held)
                        .all(|(words, held)| held.as_ref().is_some_and(|held| sure(words, held)))
            }
            MergeBy::Tool => held.iter().flatten().all(|held| match held {
                Held::For {
                    unit: Some(unit), ..
                } => unit.left_here,
                Held::For {
                    unit: None, tool, ..
                } => *tool == ToolCall::Sure,
                Held::Untold(_) => false,
            }),
        }
    }

    /// Whether `words` stands alone and itself names the repository it merges in, and that is
    /// another than this one.
    /// The number of a unit says nothing there.
    fn merges_elsewhere(&self, script: &str, words: &[String], held: &Held) -> bool {
        let Held::For {
            unit: None, seen, ..
        } = held
        else {
            return false;
        };
        stands_alone(script, words)
            && self
                .forge
                .change_request_merge_names(words, &seen.repository)
            && self
                .forge
                .repository_name_get(self.dir)
                .is_ok_and(|here| !here.eq_ignore_ascii_case(&seen.repository))
    }

    /// What to run instead, when an approval would cover these merges if they named their commits
    /// and, by a tool, their repository. A question about them would reach only a person, and the
    /// session could not learn from it what to write.
    pub fn approved_unnamed_refuse(&self, by: MergeBy, held: &[Option<Held>]) -> Option<Decision> {
        let found: Vec<String> = held
            .iter()
            .map(|held| {
                let held = held.as_ref()?;
                let Held::For {
                    unit,
                    seen,
                    named,
                    tool,
                    ..
                } = held
                else {
                    return None;
                };
                if matches!(by, MergeBy::Tool) && unit.as_ref().is_some_and(|u| !u.left_here) {
                    return None;
                }
                let lacks = match (by, tool, named) {
                    (MergeBy::Tool, ToolCall::RepositoryMissing, CommitNamed::Seen) => {
                        "its repository"
                    }
                    (MergeBy::Tool, ToolCall::RepositoryMissing, CommitNamed::Missing) => {
                        "its repository and its commit"
                    }
                    (MergeBy::Tool, ToolCall::Sure, CommitNamed::Missing)
                    | (MergeBy::Script(_), _, CommitNamed::Missing) => "its commit",
                    (MergeBy::Tool, ToolCall::Unsure, _)
                    | (_, _, CommitNamed::Seen | CommitNamed::Another) => return None,
                };
                self.held_approval_find(held)?;
                Some(merge_unnamed_say(seen, lacks))
            })
            .collect::<Option<_>>()?;
        let sure = match by {
            MergeBy::Script(_) => self.form_sure(by, held),
            MergeBy::Tool => true,
        };
        sure.then(|| Decision::Refuse(found.join(" ")))
    }

    /// The approval that covers this change request at the commit it has now.
    fn held_approval_find(&self, held: &Held) -> Option<Approval> {
        let Held::For { unit, seen, .. } = held else {
            return None;
        };
        if held.needs_two() || held.deploy_guarded() {
            return None;
        }
        let now = self.os.time_now();
        match unit {
            Some(unit) => approval_find(self.approvals, self.log, now, unit.number),
            None if self.others == OtherApprovals::Answer && held.other_coverable() => {
                approval_or_ask(self.approvals.approval_change_request_find(seen, now))
            }
            None => None,
        }
    }

    fn approval_entry(&self, held: &Held) -> Option<Value> {
        let Held::For {
            name,
            unit,
            seen,
            named,
            ..
        } = held
        else {
            return None;
        };
        if unit.is_none() && *named != CommitNamed::Seen {
            return None;
        }
        let approval = self.held_approval_find(held)?;
        let Some(unit) = unit else {
            return Some(json!({
                "attention": MERGE_APPROVED,
                "change_request": seen.url,
                "commit": seen.commit,
                "approval": approval.covers.name(),
                "note": approval.note,
            }));
        };
        Some(json!({
            "attention": MERGE_APPROVED,
            "unit": unit.number.to_string(),
            "change_request": name,
            "approval": approval.covers.name(),
            "note": approval.note,
        }))
    }
}

pub fn merge_unnamed_say(seen: &ChangeRequestSeen, lacks: &str) -> String {
    let ChangeRequestSeen {
        number,
        url,
        commit,
        ..
    } = seen;
    let repository = seen.repository_short();
    format!(
        "A person approved the merge of {url} beforehand, but the approval does not cover a merge written like this one, which does not name {lacks}. Nobody needs to be asked. Run it again as `gh pr merge {number} --squash --match-head-commit {commit}`, with `--merge` or `--rebase` in place of `--squash` when that is the method you asked for, `--repo {repository}` when that is another repository than the session is in, and nothing before or after it, or with a merge tool that takes `expectedHeadSha`, given `number`: `{number}`, `repository`: `{repository}` and `expectedHeadSha`: `{commit}`, and nothing else but `method`. That commit is the newest of the change request: merge it only when it is the one that was reviewed."
    )
}

/// Conservative: a quoted `$` or `>` also makes the script not plain.
fn script_is_plain(script: &str) -> bool {
    !script.contains(['`', '$', '>', '<'])
        && !script
            .split(['&', ';', '|', '\n', '(', '{'])
            .any(|command| command.split_whitespace().next().is_some_and(os::assigns))
}

fn approval_find(
    approvals: &dyn Approvals,
    log: Option<&RunLog>,
    now: DateTime<Local>,
    unit: u64,
) -> Option<Approval> {
    let found = match log {
        Some(log) => approval_in_force(approvals, log, unit, now),
        None => approvals.approval_find(unit, now),
    };
    approval_or_ask(found)
}

fn approval_or_ask(found: Result<Option<Approval>>) -> Option<Approval> {
    found.unwrap_or_else(|e| {
        eprintln!("ns: cannot read the approvals, so the merge is asked: {e:#}");
        None
    })
}

pub fn orientation(units: Result<Vec<Value>>) -> String {
    let listed = match units {
        Err(e) => format!("`ns unit list` failed, so the units are not listed here: {e:#}\n"),
        Ok(units) => {
            let lines: String = units.iter().filter_map(unit_line).collect();
            if lines.is_empty() {
                "No unit of this repository has a status (from `ns unit list`).\n".to_string()
            } else {
                format!(
                    "Units of this repository that are not done (from `ns unit list`):\n{lines}"
                )
            }
        }
    };
    format!("{listed}\nWhen you start, resume or check on units with `ns`, load the ns-supervise skill first and follow it. When the user asks what is next for an issue or whether it is ready to build, load ns-triage instead and change nothing: `ns unit triage` sets labels.\n")
}

fn unit_line(unit: &Value) -> Option<String> {
    let status = unit["status"].as_str()?;
    let mut line = format!(
        "- #{} {}: {}",
        unit["unit"],
        unit["title"].as_str().unwrap_or_default(),
        status.strip_prefix("status:").unwrap_or(status)
    );
    if let Some(state) = unit["state"].as_str() {
        line += &format!(", state {state}");
    }
    let cr = &unit["change_request"];
    if cr["state"] == "open" {
        line += &format!(
            ", change request {}",
            cr["url"].as_str().unwrap_or_default()
        );
        if let Some(base) = cr["base"].as_str() {
            line += &format!(" ({base})");
        }
    }
    Some(line + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_line_names_its_state_and_open_change_request_with_its_base() {
        let unit = serde_json::json!({
            "unit": 7,
            "title": "Add a flag",
            "status": "status:waiting-for-human",
            "state": "clean_up",
            "change_request": { "url": "https://x/pull/8", "state": "open", "base": "behind" },
        });
        assert_eq!(
            unit_line(&unit).unwrap(),
            "- #7 Add a flag: waiting-for-human, state clean_up, change request https://x/pull/8 (behind)\n"
        );
    }

    #[test]
    fn a_closed_change_request_is_left_out_and_a_unit_with_no_status_is_not_listed() {
        let merged = serde_json::json!({
            "unit": 7, "title": "T", "status": "status:in-progress", "state": null,
            "change_request": { "url": "https://x/pull/8", "state": "merged" },
        });
        assert_eq!(unit_line(&merged).unwrap(), "- #7 T: in-progress\n");
        let bare = serde_json::json!({ "unit": 9, "title": "T", "status": null });
        assert_eq!(unit_line(&bare), None);
        assert!(orientation(Ok(vec![bare])).starts_with("No unit of this repository has a status"));
    }

    use crate::approvals::Covers;
    use crate::forge::*;
    use crate::labels;
    use crate::merge_guard::Merge;
    use crate::merge_holds::Look;
    use crate::two_approvals;
    use crate::vcs::{CommitChange, Committed, Compared, FileKind, OnConflict, Rebase, Unfinished};
    use chrono::TimeZone;
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::Duration;

    fn at(day: u32, hour: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 3, day, hour, 0, 0)
            .earliest()
            .unwrap()
    }

    /// At a fixed time. It reads a script as words split on `&&`.
    struct Clock(DateTime<Local>);

    impl Os for Clock {
        fn script_commands(&self, script: &str) -> Vec<Vec<String>> {
            script
                .split("&&")
                .map(|c| c.split_whitespace().map(String::from).collect())
                .collect()
        }
        fn disk_free(&self, _: &Path) -> Result<u64> {
            unreachable!()
        }
        fn interrupt_catch(&self) -> Result<crate::os::Interrupts> {
            unreachable!()
        }
        fn stop_catch(&self) -> Result<()> {
            unreachable!()
        }
        fn process_kill(&self, _: u32) -> Result<()> {
            unreachable!()
        }
        fn runner_stop_catch(&self) -> Result<()> {
            unreachable!()
        }
        fn runner_stop(&self, _: u32, _: crate::os::RunnerStop) -> Result<()> {
            unreachable!()
        }
        fn group_run(
            &self,
            _: std::process::Command,
            _: &[u8],
            _: std::time::Duration,
        ) -> anyhow::Result<crate::os::Finished> {
            unreachable!()
        }
        fn process_stream(
            &self,
            _: Command,
            _: &[u8],
            _: Duration,
            _: Duration,
            _: &mut dyn FnMut(crate::os::Streamed) -> std::ops::ControlFlow<()>,
        ) -> Result<crate::os::Finished> {
            unreachable!()
        }
        fn process_interact(&self, _: Command) -> Result<bool> {
            unreachable!()
        }
        fn process_replace(&self, _: Command) -> anyhow::Error {
            unreachable!()
        }
        fn shell_command(&self, _: &str) -> Command {
            unreachable!()
        }
        fn time_now(&self) -> DateTime<Local> {
            self.0
        }
        fn sleep(&self, _: Duration) -> Result<()> {
            unreachable!()
        }
        fn runner_install(&self, _: &crate::os::Runner) -> Result<crate::os::Installed> {
            unreachable!()
        }
        fn runner_remove(&self, _: &Path) -> Result<bool> {
            unreachable!()
        }
        fn runner_check(&self, _: &crate::os::Runner) -> Result<crate::os::RunnerState> {
            unreachable!()
        }
    }

    struct Pushes;

    impl Vcs for Pushes {
        fn guarded_get(&self) -> crate::containment::Guarded {
            unreachable!()
        }
        fn push_branches_find(&self, _: &Path, words: &[String]) -> Result<Option<Vec<String>>> {
            Ok((words.first().map(String::as_str) == Some("push")).then(|| words[1..].to_vec()))
        }
        fn command_only_reads(&self, _: &[String]) -> bool {
            unreachable!()
        }
        fn path_is_ignored(&self, _: &Path, _: &Path) -> Result<bool> {
            unreachable!()
        }
        fn state_dir_find(&self, _: &Path) -> Result<PathBuf> {
            unreachable!()
        }
        fn root_find(&self, _: &Path) -> Result<PathBuf> {
            unreachable!()
        }
        fn workspaces_list(&self, _: &Path) -> Result<Vec<PathBuf>> {
            unreachable!()
        }
        fn workspace_find(&self, _: &Path) -> Result<PathBuf> {
            unreachable!()
        }
        fn remote_addresses_list(&self, _: &Path) -> Result<Vec<String>> {
            unreachable!()
        }
        fn origin_address_get(&self, _: &Path) -> Result<Option<String>> {
            unreachable!()
        }
        fn history_is_cut(&self, _: &Path) -> Result<bool> {
            unreachable!()
        }
        fn branch_is_here(&self, _: &Path, _: &str) -> bool {
            unreachable!()
        }
        fn workspace_create(&self, _: &Path, _: &Path, _: &str, _: Option<&str>) -> Result<()> {
            unreachable!()
        }
        fn workspace_init(&self, _: &Path) -> Result<()> {
            unreachable!()
        }
        fn workspace_changes_commit(&self, _: &Path, _: &str) -> Result<()> {
            unreachable!()
        }
        fn workspace_change_apply(&self, _: &Path, _: &Path) -> Result<()> {
            unreachable!()
        }
        fn workspace_snapshot(&self, _: &Path) -> Result<String> {
            unreachable!()
        }
        fn files_publish(&self, _: &Path, _: &str, _: &[&Path], _: &str) -> Result<String> {
            unreachable!()
        }
        fn files_commit(
            &self,
            _: &Path,
            _: &str,
            _: &[crate::vcs::Added],
            _: &str,
        ) -> Result<String> {
            unreachable!()
        }
        fn branch_published_find(&self, _: &Path, _: &str) -> Result<Option<String>> {
            unreachable!()
        }
        fn branch_publish(&self, _: &Path, _: &str, _: &str, _: Option<&str>) -> Result<()> {
            unreachable!()
        }
        fn workspace_uncommitted_list(&self, _: &Path) -> Result<Vec<PathBuf>> {
            unreachable!()
        }
        fn workspace_writes_list(&self, _: &Path, _: i64) -> Result<Vec<crate::vcs::Written>> {
            unreachable!()
        }
        fn workspace_save(&self, _: &Path) -> Result<String> {
            unreachable!()
        }
        fn workspace_restore(&self, _: &Path, _: &str) -> Result<bool> {
            unreachable!()
        }
        fn ignore_add(&self, _: &Path, _: &str) -> Result<()> {
            unreachable!()
        }
        fn workspace_base_find(&self, _: &Path) -> Result<String> {
            unreachable!()
        }
        fn change_diff(&self, _: &Path, _: &str, _: &str) -> Result<String> {
            unreachable!()
        }
        fn files_changed(&self, _: &Path, _: &str, _: &str) -> Result<Vec<String>> {
            unreachable!()
        }
        fn change_same(
            &self,
            _: &Path,
            _: &crate::vcs::Before,
            _: &crate::vcs::Before,
        ) -> Result<Compared> {
            unreachable!()
        }
        fn workspace_rework_compare(
            &self,
            _: &Path,
            _: &crate::vcs::Before,
            _: &str,
        ) -> Result<crate::vcs::Rework> {
            unreachable!()
        }
        fn workspace_file_kind(&self, _: &Path, _: &str, _: &str) -> Result<FileKind> {
            unreachable!()
        }
        fn workspace_file_read(&self, _: &Path, _: &str, _: &str) -> Result<Option<String>> {
            unreachable!()
        }
        fn workspace_files_in(&self, _: &Path, _: &str, _: &str) -> Result<Vec<String>> {
            unreachable!()
        }
        fn workspace_file_known(&self, _: &Path, _: &str) -> Result<bool> {
            unreachable!()
        }
        fn commit_find(&self, _: &Path, _: &str) -> Result<String> {
            unreachable!()
        }
        fn commit_parent_find(&self, _: &Path, _: &str) -> Result<Option<String>> {
            unreachable!()
        }
        fn commit_files_write(&self, _: &Path, _: &str, _: &Path) -> Result<()> {
            unreachable!()
        }
        fn commit_show(&self, _: &Path, _: &str) -> Result<CommitChange> {
            unreachable!()
        }
        fn workspace_commit_reword(&self, _: &Path, _: &str) -> Result<()> {
            unreachable!()
        }
        fn workspace_commits_count(&self, _: &Path, _: &str) -> Result<usize> {
            unreachable!()
        }
        fn workspace_files_list(&self, _: &Path) -> Result<Vec<String>> {
            unreachable!()
        }
        fn workspace_changes_list(&self, _: &Path) -> Result<Vec<String>> {
            unreachable!()
        }
        fn commits_only_list(
            &self,
            _: &Path,
            _: &str,
            _: &[&str],
        ) -> Result<Vec<crate::vcs::OnlyCommit>> {
            unreachable!()
        }
        fn base_merge_is(&self, _: &Path, _: &str, _: &str) -> bool {
            unreachable!()
        }
        fn remote_commit_help(
            &self,
            _: &Path,
            _: &str,
            _: &str,
            _: Option<&str>,
        ) -> crate::vcs::RemoteCommitHelp {
            unreachable!()
        }
        fn branch_back_help(&self, _: &Path, _: &str, _: &str, _: &str) -> String {
            unreachable!()
        }
        fn branch_push(&self, _: &Path, _: &str, _: &str, _: Option<&str>) -> Result<()> {
            unreachable!()
        }
        fn workspace_head_find(&self, _: &Path) -> Result<String> {
            unreachable!()
        }
        fn base_branch_find(&self, _: &Path) -> Result<Option<String>> {
            unreachable!()
        }
        fn base_fetch(&self, _: &Path) -> Result<Option<String>> {
            unreachable!()
        }
        fn commit_contains(&self, _: &Path, _: &str, _: &str) -> Result<bool> {
            unreachable!()
        }
        fn commit_gone(&self, _: &Path, _: &str) -> Result<bool> {
            unreachable!()
        }
        fn change_base_find(&self, _: &Path, _: &str, _: &str) -> Result<String> {
            unreachable!()
        }
        fn fork_find(&self, _: &Path, _: &str, _: &str) -> Result<String> {
            unreachable!()
        }
        fn workspace_rebasing(&self, _: &Path) -> Result<Option<Unfinished>> {
            unreachable!()
        }
        fn workspace_contains(&self, _: &Path, _: &str) -> Result<bool> {
            unreachable!()
        }
        fn workspace_rebase(&self, _: &Path, _: &str, _: OnConflict) -> Result<Rebase> {
            unreachable!()
        }
        fn workspace_rebase_continue(&self, _: &Path) -> Result<Rebase> {
            unreachable!()
        }
        fn rebase_finish_help(&self) -> &'static str {
            unreachable!()
        }
        fn held_changes_help(&self) -> String {
            unreachable!()
        }
        fn workspace_changes_record(&self, _: &Path) -> Result<bool> {
            unreachable!()
        }
        fn workspace_changes_restore(&self, _: &Path) -> Result<()> {
            unreachable!()
        }
        fn commit_snapshot(&self, _: &Path, _: &str) -> Result<String> {
            unreachable!()
        }
        fn workspace_head_move(&self, _: &Path, _: &str, _: &str) -> Result<()> {
            unreachable!()
        }
        fn workspace_head_restore(&self, _: &Path) -> Result<()> {
            unreachable!()
        }
        fn workspace_base_set(&self, _: &Path, _: &str) -> Result<()> {
            unreachable!()
        }
        fn workspace_base_anchor(&self, _: &Path, _: &str) -> Result<()> {
            unreachable!()
        }
        fn branch_delete(&self, _: &Path, _: &str) -> Result<()> {
            unreachable!()
        }
        fn root_update(&self, _: &Path) -> Result<()> {
            unreachable!()
        }
        fn workspace_discard(&self, _: &Path, _: &Path) -> Result<()> {
            unreachable!()
        }
        fn workspace_remove(&self, _: &Path, _: &Path) -> Result<()> {
            unreachable!()
        }
        fn workspaces_prune(&self, _: &Path) -> Result<()> {
            unreachable!()
        }
    }

    /// A forge where `merge <name>` and `close <name>` act on change request `<name>`, whose head
    /// is `ns/<name>` and which waits for a person. `merge` alone acts on the current branch,
    /// `ns/12`. A `plain` change request has no label and is no unit's.
    struct Named;

    impl Forge for Named {
        fn post_read(&self, _: &[String]) -> Option<crate::forge::Posted> {
            unreachable!()
        }
        fn repository_is_private(&self, _: &Path) -> Result<bool> {
            unreachable!()
        }
        fn guarded_get(&self) -> crate::containment::Guarded {
            unreachable!()
        }
        fn milestones_list(&self, _: &Path) -> Result<Vec<String>> {
            unreachable!()
        }
        fn change_request_merge_read(&self, words: &[String]) -> Option<MergeAsked> {
            let action = self.change_request_action_read(words)?;
            let place = ChangeRequestPlace {
                name: action.name,
                repository: None,
            };
            (action.verb == ChangeRequestVerb::Merge).then_some(MergeAsked {
                target: MergeTarget::Known(place),
                when: MergeWhen::Now,
                commit: None,
                read: MergeRead::Whole,
            })
        }
        fn change_request_see(
            &self,
            dir: &Path,
            place: &ChangeRequestPlace,
        ) -> Result<ChangeRequestSeen> {
            Ok(ChangeRequestSeen {
                number: 1,
                url: "https://f/o/r/pull/1".into(),
                repository: "f/o/r".into(),
                head: self.change_request_find(dir, &place.name)?,
                commit: "abc".into(),
                base: "main".into(),
                files: 0,
            })
        }
        fn base_files_read(
            &self,
            _: &Path,
            _: &ChangeRequestSeen,
            _: &[&str],
        ) -> Result<Vec<Committed>> {
            let owners = Committed::Plain("/x @me\n".into());
            let none = Committed::Missing;
            Ok(vec![owners, none.clone(), none.clone(), none])
        }
        fn change_request_files_list(
            &self,
            _: &Path,
            _: &ChangeRequestSeen,
        ) -> Result<Vec<String>> {
            Ok(Vec::new())
        }
        fn command_only_reads(&self, _: &[String]) -> bool {
            unreachable!()
        }
        fn repository_variable(&self) -> &'static str {
            unreachable!()
        }
        fn change_request_checks_list(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestPlace,
            _: chrono::DateTime<chrono::Local>,
        ) -> Result<crate::forge::ChecksStand> {
            unreachable!()
        }
        fn change_request_checks_required(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestPlace,
        ) -> Result<Vec<String>> {
            unreachable!()
        }
        fn change_request_merge_names(&self, _: &[String], _: &str) -> bool {
            true
        }
        fn change_request_action_sure(&self, _: &Path, _: &[String]) -> bool {
            true
        }
        fn change_request_action_read(&self, words: &[String]) -> Option<ChangeRequestAction> {
            let verb = match words.first()?.as_str() {
                "merge" => ChangeRequestVerb::Merge,
                "close" => ChangeRequestVerb::Close,
                _ => return None,
            };
            let name = match words.get(1) {
                Some(n) => ChangeRequestName::Given(n.clone()),
                None => ChangeRequestName::CurrentBranch,
            };
            Some(ChangeRequestAction { verb, name })
        }
        fn change_request_find(&self, _: &Path, name: &ChangeRequestName) -> Result<HeadAndLabels> {
            let (branch, labels) = match name {
                ChangeRequestName::CurrentBranch => ("ns/12".to_string(), true),
                ChangeRequestName::Given(n) if n == "plain" => ("fix-typo".to_string(), false),
                ChangeRequestName::Given(n) => (format!("ns/{n}"), true),
            };
            Ok(HeadAndLabels {
                branch,
                own: true,
                labels: labels
                    .then(|| labels::NEEDS_HUMAN_MERGE.to_string())
                    .into_iter()
                    .collect(),
            })
        }
        fn login_get(&self, _: &Path) -> Result<String> {
            unreachable!()
        }
        fn remote_served(&self, _: &str) -> bool {
            unreachable!()
        }
        fn merge_queue_exists(&self, _: &Path, _: &str) -> Result<bool> {
            unreachable!()
        }
        fn repository_name_get(&self, _: &Path) -> Result<String> {
            unreachable!()
        }
        fn origin_problem(&self, _: &Path, _: Option<&str>) -> Option<String> {
            unreachable!()
        }
        fn default_branch_get(&self, _: &Path) -> Result<String> {
            unreachable!()
        }
        fn branch_checks_missing(&self, _: &Path, _: &str, _: &[&str]) -> Result<Vec<String>> {
            unreachable!()
        }
        fn branch_checks_require(
            &self,
            _: &Path,
            _: &str,
            _: &[&str],
        ) -> Result<crate::forge::ChecksRequired> {
            unreachable!()
        }
        fn unit_get(&self, _: &Path, _: u64) -> Result<Unit> {
            unreachable!()
        }
        fn labels_list(&self, _: &Path) -> Result<Vec<Label>> {
            unreachable!()
        }
        fn label_create(&self, _: &Path, _: &str, _: &str) -> Result<()> {
            unreachable!()
        }
        fn label_rename(&self, _: &Path, _: &str, _: &str) -> Result<()> {
            unreachable!()
        }
        fn label_describe(&self, _: &Path, _: &str, _: &str) -> Result<()> {
            unreachable!()
        }
        fn unit_types_list(&self, _: &Path) -> Result<Vec<String>> {
            unreachable!()
        }
        fn unit_type_set(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn unit_labels_set(&self, _: &Path, _: u64, _: &[String], _: &[String]) -> Result<()> {
            unreachable!()
        }
        fn unit_comments_list(&self, _: &Path, _: u64) -> Result<Vec<Comment>> {
            unreachable!()
        }
        fn unit_comment_add(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn unit_comment_set(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn unit_assignee_add(&self, _: &Path, _: u64) -> Result<()> {
            unreachable!()
        }
        fn unit_close(&self, _: &Path, _: u64) -> Result<()> {
            unreachable!()
        }
        fn unit_create(&self, _: &Path, _: &str, _: &str, _: &[String]) -> Result<u64> {
            unreachable!()
        }
        fn unit_filed_list(&self, _: &Path, _: i64) -> Result<Vec<crate::forge::Filed>> {
            unreachable!()
        }
        fn unit_dismissed_list(&self, _: &Path) -> Result<Vec<Unit>> {
            unreachable!()
        }
        fn unit_list(&self, _: &Path) -> Result<Vec<Unit>> {
            unreachable!()
        }
        fn unit_blockers_list(&self, _: &Path, _: u64) -> Result<Vec<u64>> {
            unreachable!()
        }
        fn unit_blocker_add(&self, _: &Path, _: u64, _: u64) -> Result<()> {
            unreachable!()
        }
        fn unit_parent_set(&self, _: &Path, _: u64, _: u64) -> Result<()> {
            unreachable!()
        }
        fn change_request_own_list(&self, _: &Path, _: &str) -> Result<Vec<ChangeRequest>> {
            unreachable!()
        }
        fn change_request_by_commit(
            &self,
            _: &Path,
            _: &str,
        ) -> Result<Option<crate::forge::CameFrom>> {
            unreachable!()
        }
        fn change_request_create(
            &self,
            _: &Path,
            _: &crate::forge::Branches,
            _: u64,
            _: &str,
            _: &str,
            _: &[String],
        ) -> Result<ChangeRequest> {
            unreachable!()
        }
        fn change_request_assignee_add(&self, _: &Path, _: u64) -> Result<()> {
            unreachable!()
        }
        fn change_request_title_set(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn change_request_body_set(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn file_url_get(&self, _: &Path, _: &str, _: &str) -> Result<String> {
            unreachable!()
        }
        fn change_request_label_add(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn change_request_label_remove(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn change_request_checks_get(&self, _: &Path, _: u64) -> Result<Checks> {
            unreachable!()
        }
        fn change_request_checks_rerun(&self, _: &Path, _: u64) -> Result<Rerun> {
            unreachable!()
        }
        fn change_request_checks_output(&self, _: &Path, _: u64) -> Result<String> {
            unreachable!()
        }
        fn release_download(&self, _: &str, _: &str, _: &[&str], _: &Path) -> Result<()> {
            unreachable!()
        }
        fn approvers_list(&self, _: &Path) -> Result<Vec<String>> {
            unreachable!()
        }
        fn change_request_approvals_get(
            &self,
            _: &Path,
            _: u64,
            _: &str,
        ) -> Result<crate::forge::ApprovalsGiven> {
            unreachable!()
        }
        fn change_request_merge(&self, _: &Path, _: u64, _: &str) -> Result<crate::forge::Merge> {
            unreachable!()
        }
    }

    #[derive(Default)]
    struct Held {
        units: Vec<(u64, Option<String>)>,
        all: Option<DateTime<Local>>,
        broken: bool,
    }

    impl Approvals for Held {
        fn approval_unit_add(&self, _: u64, _: Option<&str>, _: DateTime<Local>) -> Result<()> {
            unreachable!()
        }
        fn approval_all_add(
            &self,
            _: DateTime<Local>,
            _: Option<&str>,
            _: &crate::approvals::Reach,
        ) -> Result<()> {
            unreachable!()
        }
        fn approval_change_request_add(
            &self,
            _: &crate::approvals::Repository,
            _: u64,
            _: &ChangeRequestSeen,
            _: Option<&str>,
        ) -> Result<()> {
            unreachable!()
        }
        fn approval_change_request_revoke(
            &self,
            _: &crate::approvals::Repository,
            _: u64,
        ) -> Result<()> {
            unreachable!()
        }
        fn approval_release_add(
            &self,
            _: u64,
            _: &ChangeRequestSeen,
            _: Option<&str>,
        ) -> Result<()> {
            unreachable!()
        }
        fn approval_release_find(&self, _: &ChangeRequestSeen) -> Result<Option<Approval>> {
            unreachable!()
        }
        fn approval_change_request_find(
            &self,
            _: &ChangeRequestSeen,
            _: DateTime<Local>,
        ) -> Result<Option<Approval>> {
            unreachable!()
        }
        fn approval_unit_revoke(&self, _: u64) -> Result<()> {
            unreachable!()
        }
        fn approval_revoke_all(&self) -> Result<()> {
            unreachable!()
        }
        fn approval_find(&self, unit: u64, now: DateTime<Local>) -> Result<Option<Approval>> {
            anyhow::ensure!(!self.broken, "the file is not valid JSON");
            if let Some((_, note)) = self.units.iter().find(|(u, _)| *u == unit) {
                return Ok(Some(Approval {
                    covers: Covers::Unit,
                    until: None,
                    given: None,
                    note: note.clone(),
                }));
            }
            Ok(self.all.filter(|until| *until > now).map(|until| Approval {
                covers: Covers::All,
                until: Some(until),
                given: None,
                note: Some("away".into()),
            }))
        }
    }

    fn unit_12() -> Held {
        Held {
            units: vec![(12, Some("12 is good".into()))],
            ..Held::default()
        }
    }

    fn decide(
        now: DateTime<Local>,
        held: &Held,
        log: Option<&RunLog>,
        script: &str,
    ) -> Option<String> {
        let (os, dir) = (Clock(now), Path::new("."));
        let look = Look {
            forge: &Named,
            log,
            dir,
        };
        let merges = os.script_commands(script).into_iter();
        let found: Vec<_> = merges
            .filter_map(|words| Named.change_request_merge_read(&words))
            .map(|asked| {
                let merge = Merge {
                    asked,
                    at: Some(dir.to_path_buf()),
                };
                Some(look.merge_see(&merge)).filter(crate::merge_holds::Held::for_a_person)
            })
            .collect();
        let merging = Merging {
            os: &os,
            forge: &Named,
            approvals: held,
            log,
            place: Place::Outside,
            prompts: Prompts::Shown,
            dir,
            others: OtherApprovals::Answer,
        };
        let decision = shell_command_decide(&os, &Pushes, &Named, script, dir)
            .or_else(|| merging.merge_decide(MergeBy::Script(script), &found));
        decision.map(|d| match d {
            Decision::Allow(_) => "allow".to_string(),
            Decision::Ask(_) => "ask".to_string(),
            Decision::Refuse(_) => "refuse".to_string(),
        })
    }

    fn log_in(dir: &tempfile::TempDir) -> RunLog {
        RunLog::at(dir.path().join("runs.jsonl"))
    }

    fn lines(dir: &tempfile::TempDir) -> Vec<Value> {
        std::fs::read_to_string(dir.path().join("runs.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn an_approved_merge_is_allowed_and_logged_and_an_unapproved_one_asks() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(&dir);
        assert_eq!(
            decide(at(10, 9), &unit_12(), Some(&log), "merge 12").as_deref(),
            Some("allow")
        );
        let entries = lines(&dir);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["attention"], "merge_approved");
        assert_eq!(entries[0]["unit"], "12");
        assert_eq!(entries[0]["change_request"], "12");
        assert_eq!(entries[0]["approval"], "unit");
        assert_eq!(entries[0]["note"], "12 is good");
        assert_eq!(
            decide(at(10, 9), &unit_12(), Some(&log), "merge 13").as_deref(),
            Some("ask")
        );
        assert_eq!(lines(&dir).len(), 1);
    }

    #[test]
    fn an_approved_merge_of_a_change_that_needs_two_people_is_asked() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(&dir);
        let paths = two_approvals::parse("[merge]\ntwo_approvals = [\"/a/\"]\n");
        log.holds_append("12", &paths.holds(&["a/x".to_string()]))
            .unwrap();
        let decided = || decide(at(10, 9), &unit_12(), Some(&log), "merge 12");
        assert_eq!(decided().as_deref(), Some("ask"));
        assert_eq!(lines(&dir).len(), 1, "nothing says that it was approved");
        log.holds_append("12", &["x has an owner".to_string()])
            .unwrap();
        assert_eq!(decided().as_deref(), Some("allow"));
    }

    #[test]
    fn a_merge_that_names_no_change_request_logs_the_current_branch() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(&dir);
        assert_eq!(
            decide(at(10, 9), &unit_12(), Some(&log), "merge").as_deref(),
            Some("allow")
        );
        assert_eq!(lines(&dir)[0]["change_request"], "ns/12");
    }

    #[test]
    fn an_all_units_approval_allows_before_its_deadline_and_asks_after() {
        let held = Held {
            all: Some(at(10, 12)),
            ..Held::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(&dir);
        assert_eq!(
            decide(at(10, 11), &held, Some(&log), "merge 15").as_deref(),
            Some("allow")
        );
        assert_eq!(lines(&dir)[0]["approval"], "all");
        assert_eq!(
            decide(at(10, 13), &held, Some(&log), "merge 15").as_deref(),
            Some("ask")
        );
        assert_eq!(lines(&dir).len(), 1);
    }

    #[test]
    fn a_change_request_without_the_label_is_not_asked_about() {
        assert_eq!(
            decide(at(10, 9), &Held::default(), None, "merge plain"),
            None
        );
    }

    #[test]
    fn a_push_or_a_close_is_refused_even_with_an_approval() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(&dir);
        let held = Held {
            all: Some(at(10, 12)),
            ..unit_12()
        };
        assert_eq!(
            decide(at(10, 9), &held, Some(&log), "push ns/12").as_deref(),
            Some("refuse")
        );
        assert_eq!(
            decide(at(10, 9), &held, Some(&log), "close 12").as_deref(),
            Some("refuse")
        );
        assert_eq!(
            decide(at(10, 9), &held, Some(&log), "merge 12 && push ns/12").as_deref(),
            Some("refuse")
        );
        assert!(lines(&dir).is_empty());
    }

    #[test]
    fn an_approved_merge_with_another_command_is_asked() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(&dir);
        assert_eq!(
            decide(at(10, 9), &unit_12(), Some(&log), "merge 12 && curl x").as_deref(),
            Some("ask")
        );
        assert_eq!(
            decide(at(10, 9), &unit_12(), Some(&log), "curl x && merge 12").as_deref(),
            Some("ask")
        );
        assert_eq!(
            decide(at(10, 9), &unit_12(), Some(&log), "merge 12 && merge 12").as_deref(),
            Some("allow")
        );
        assert_eq!(lines(&dir).len(), 2);
    }

    #[test]
    fn an_approved_merge_with_hidden_code_is_asked_and_no_command_is_left_to_the_harness() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(&dir);
        for (script, expected) in [
            ("merge 12 \"$(echo x)\"", Some("ask")),
            ("merge 12 `echo x`", Some("ask")),
            ("merge 12 > f", Some("ask")),
            ("merge 12 < f", Some("ask")),
            ("", None),
            ("> f", None),
            ("FOO=1", None),
        ] {
            assert_eq!(
                decide(at(10, 9), &unit_12(), Some(&log), script).as_deref(),
                expected,
                "{script}"
            );
        }
        assert!(lines(&dir).is_empty());
    }

    #[test]
    fn one_approved_merge_and_one_unapproved_ask_and_log_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(&dir);
        assert_eq!(
            decide(at(10, 9), &unit_12(), Some(&log), "merge 12 && merge 13").as_deref(),
            Some("ask")
        );
        assert_eq!(
            decide(at(10, 9), &unit_12(), Some(&log), "merge 13 && merge 12").as_deref(),
            Some("ask")
        );
        assert!(lines(&dir).is_empty());
    }

    #[test]
    fn approvals_that_cannot_be_read_ask() {
        let held = Held {
            broken: true,
            ..unit_12()
        };
        assert_eq!(
            decide(at(10, 9), &held, None, "merge 12").as_deref(),
            Some("ask")
        );
    }

    #[test]
    fn a_run_log_that_cannot_be_read_asks_for_it_may_hold_a_refusal() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("runs.jsonl")).unwrap();
        assert_eq!(
            decide(at(10, 9), &unit_12(), Some(&log_in(&dir)), "merge 12").as_deref(),
            Some("ask")
        );
    }

    #[test]
    fn a_merge_is_allowed_without_a_log_and_when_the_log_cannot_be_written() {
        assert_eq!(
            decide(at(10, 9), &unit_12(), None, "merge 12").as_deref(),
            Some("allow")
        );
        // No one can make a directory in `/proc`, so the log reads as empty and takes no line.
        let log = RunLog::at("/proc/ns/runs.jsonl".into());
        assert_eq!(
            decide(at(10, 9), &unit_12(), Some(&log), "merge 12").as_deref(),
            Some("allow")
        );
    }
}
