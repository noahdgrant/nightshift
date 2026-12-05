//! The hooks that hold a session supervising `ns` to the rules of `ns-supervise`, which a session
//! loads once and can lose when its context is summarised. A hook only wires the harness to
//! `ns hook run`, so the rules are kept and tested here and the repository holds the wiring alone.

use std::path::Path;

use anyhow::Result;
use serde_json::Value;

use crate::forge::{ChangeRequestVerb, Forge};
use crate::harness::{self, Decision, Hook, HookEvent, Kind};
use crate::manifest::{self, SuperviseHooks};
use crate::os::Os;
use crate::vcs::Vcs;
use crate::{labels, workspace};

/// What every command of these hooks contains, and no other hook's does: how `ns` tells its own
/// apart from the rest of the settings when it replaces them.
pub const OWNED: &str = "ns hook ";

/// The hooks, each a no-op on a machine without `ns`.
const HOOKS: [Hook; 2] = [
    Hook {
        event: HookEvent::SessionStart,
        command: "command -v ns >/dev/null 2>&1 && ns hook run session-start || true",
    },
    Hook {
        event: HookEvent::ShellCommand,
        command: "command -v ns >/dev/null 2>&1 && ns hook run pre-tool || true",
    },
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

/// The hooks the repository at `root` wants: all of them, or none when it turned them off.
pub fn hooks_wanted(root: &Path) -> Result<&'static [Hook]> {
    Ok(match manifest::supervise_hooks_read(root)? {
        SuperviseHooks::On => &HOOKS,
        SuperviseHooks::Off => &[],
    })
}

/// Whether installing the hooks wrote the settings of one harness.
pub struct Installed {
    pub harness: Kind,
    pub written: bool,
}

/// Makes the settings of each of `kinds` at `root` hold the hooks this `ns` wants, replacing the
/// ones an earlier `ns` wrote, or none when the repository turned them off.
pub fn install(root: &Path, kinds: &[Kind]) -> Result<Vec<Installed>> {
    let hooks = hooks_wanted(root)?;
    kinds
        .iter()
        .map(|kind| {
            Ok(Installed {
                harness: *kind,
                written: harness::of(*kind).hooks_set(root, hooks, OWNED)?,
            })
        })
        .collect()
}

/// Rewrites the hooks of each of `kinds` at `root`, when they are this `ns`'s or an earlier one's
/// exactly, to the spelling the `ns` of `version` runs. Settings that hold other hooks, or none,
/// are left as they are, so a version that has no hooks is given none.
pub fn respell(root: &Path, kinds: &[Kind], version: &str) -> Result<()> {
    let (from, to) = if crate::dispatch::spelled_old(version) {
        (&HOOKS, &HOOKS_OLD)
    } else {
        (&HOOKS_OLD, &HOOKS)
    };
    for kind in kinds {
        let harness = harness::of(*kind);
        if harness.hooks_current(root, from, OWNED)? {
            harness.hooks_set(root, to, OWNED)?;
        }
    }
    Ok(())
}

const PUSH: &str = "This pushes to an ns/<unit> branch by hand. ns then finds the unit's change request at a commit its workspace does not hold, and stops. Bring a unit's change request up to date, or resume the unit, with `ns unit run <unit>`.";

const MERGE: &str = "This change request is labeled needs-human-merge: merge it only when the person has said to, in this conversation.";

/// What the rules say about a session running `script` in `dir`: a push to a unit's branch and
/// closing a unit's change request are refused, and merging a change request held for a person
/// is asked first. Only a command's own words are read, so text that mentions a unit's branch is
/// not refused. A refusal wins over a question. What the VCS or forge cannot say is let through.
pub fn shell_command_decide(
    os: &dyn Os,
    vcs: &dyn Vcs,
    forge: &dyn Forge,
    script: &str,
    dir: &Path,
) -> Option<Decision> {
    let unit_branch = |branch: &str| branch.starts_with(workspace::BRANCH_PREFIX);
    let mut ask = None;
    for words in os.script_commands(script) {
        if let Ok(Some(branches)) = vcs.push_branches_find(dir, &words) {
            if branches.iter().any(|b| unit_branch(b)) {
                return Some(Decision::Refuse(PUSH.to_string()));
            }
        }
        let Some(action) = forge.change_request_action_read(&words) else {
            continue;
        };
        let Ok(found) = forge.change_request_find(dir, &action.name) else {
            continue;
        };
        match action.verb {
            ChangeRequestVerb::Close if unit_branch(&found.branch) => {
                return Some(Decision::Refuse(format!(
                    "This closes the change request of an ns unit ({}). Closing one by hand leaves the unit stuck. Resume the unit with `ns unit run <unit>`, or start it over with `ns unit run <unit> --fresh`.",
                    found.branch
                )));
            }
            ChangeRequestVerb::Merge
                if found.labels.iter().any(|l| l == labels::NEEDS_HUMAN_MERGE) =>
            {
                ask = Some(Decision::Ask(MERGE.to_string()));
            }
            ChangeRequestVerb::Close | ChangeRequestVerb::Merge => {}
        }
    }
    ask
}

/// What a session is told when it starts: the open units that have a status, as `ns unit list`
/// lists them in `units`, and to load `ns-supervise` before it drives `ns`. When the units cannot
/// be read it says so, and still names the skill.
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
    format!("{listed}\nWhen you start, resume or check on units with `ns`, load the ns-supervise skill first and follow it.\n")
}

/// One unit as a line, or `None` when it has no status.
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
}
