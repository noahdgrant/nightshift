//! What only a merge can show. A verification leaves such a requirement outstanding rather than
//! counting it against the unit (see [`verify::outstanding_list`]), and `retrospective` has one
//! harness session check it once the change has merged. Each is checked once, however often the
//! retrospective runs: the run log says which were. The change has merged, so nothing here fails
//! the unit: what could not be checked is named for a person, and what does not hold is filed as a
//! new unit.
//!
//! The session looks once and never waits, so a requirement that depends on later work, such as a
//! later change request, is left `unchecked`. The runner checks such a requirement again each
//! night with no unit running ([`later_find`], [`later_run`]), up to [`RECHECKS`] times.

use std::path::Path;

use anyhow::{Context as _, Result};
use serde_json::{json, Value};

use super::verify::{self, Outstanding};
use super::{session_run, Context};
use crate::auto::NEEDS_TRIAGE;
use crate::forge::{self, DISCLOSURE};
use crate::harness::{halt_of, unclaimed_of, Needs, Task};
use crate::manifest::Place;
use crate::os;
use crate::runlog::{self, RunLog};
use crate::state::State;

/// What the session is told before it is shown the outstanding requirements.
const INSTRUCTIONS: &str = "You check what only a merge could show. The change of one unit has \
merged into the base branch, and the requirements below each have a part, on their `AFTER MERGE` \
line, that nothing could prove before. Check each one now where you can: read the forge with its \
command-line tool, such as a run of a workflow on the base branch that already exists or a read of \
its API. You only look: change no file in the workspace, and change nothing on the forge.\n\nNever \
wait for anything that has not happened yet, and never poll or sleep: a run that is still going, \
or a later change request, release or person that the requirement depends on, is not something \
you wait for. Look once, and answer for what you saw.\n\nAnswer `CONFIRMED` only when you saw the \
end state, `FAILED` only when you saw that it does not hold, and `UNCHECKED` when you cannot see \
either, such as what depends on a later change request, a later release or a person. For an \
`UNCHECKED` say what would prove it, so it can be checked once it exists.\n\nEnd your reply with \
one line for each requirement, and nothing after them:\n\nOUTSTANDING: <id> <CONFIRMED|FAILED|\
UNCHECKED> <what you saw, or what would prove it, on one line>";

/// How many nights after the retrospective an item left `unchecked` is checked again. What is
/// still unchecked after that is left to a person, so a requirement nothing will ever prove does
/// not cost a session every night for ever.
pub const RECHECKS: usize = 5;

/// What starts each line of the reply that answers for a requirement.
const ANSWER: &str = "OUTSTANDING:";

/// What the check of one requirement found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    Confirmed,
    Failed,
    Unchecked,
}

impl Found {
    const ALL: [Found; 3] = [Found::Confirmed, Found::Failed, Found::Unchecked];

    /// The word of the session's reply.
    fn answer(self) -> &'static str {
        match self {
            Found::Confirmed => "CONFIRMED",
            Found::Failed => "FAILED",
            Found::Unchecked => "UNCHECKED",
        }
    }

    /// The word of the event.
    fn name(self) -> &'static str {
        match self {
            Found::Confirmed => "confirmed",
            Found::Failed => "failed",
            Found::Unchecked => "unchecked",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Answer {
    found: Found,
    reason: String,
}

/// Checks each requirement the unit's last verification left outstanding that the run log has no
/// result for, with one session. Each result is printed and logged, one that failed is filed as a
/// new unit, and a comment on the unit reports them all. With none outstanding nothing runs. A
/// halt or an offer no one claimed is the error, and so nothing is recorded; a stop records
/// nothing either.
pub fn run(ctx: &mut Context, root: &Path) -> Result<()> {
    let workspace = ctx
        .workspace
        .as_ref()
        .context("the after-merge check ran before setup made a workspace")?;
    let (dir, branch) = (workspace.path.clone(), workspace.branch.clone());
    let id = ctx.unit.to_string();
    let log = RunLog::open(ctx.vcs.as_ref(), root)?;
    let done = results(&log, &id)?;
    let items: Vec<Outstanding> = verify::outstanding_list(&dir, &id)?
        .into_iter()
        .filter(|item| !done.iter().any(|e| e["after_merge"] == item.id.as_str()))
        .collect();
    check(
        ctx,
        root,
        &log,
        &Checked {
            dir: &dir,
            branch: &branch,
            heading: "The change has merged. What only the merge could show:",
        },
        &items,
    )
}

/// The requirements the run log holds as left `unchecked` for a later check, by unit: each one
/// whose last result is `unchecked`, that kept its section to check from, and that has been
/// checked at most [`RECHECKS`] times since the first.
pub fn later_find(log: &RunLog) -> Result<Vec<(u64, Vec<Outstanding>)>> {
    let mut by_unit: Vec<(String, Vec<(Outstanding, usize)>)> = Vec::new();
    for e in log.events()? {
        let (Some(unit), Some(id), Some(result)) = (
            e["unit"].as_str(),
            e["after_merge"].as_str(),
            e["result"].as_str(),
        ) else {
            continue;
        };
        let at = match by_unit.iter().position(|(u, _)| u == unit) {
            Some(at) => at,
            None => {
                by_unit.push((unit.to_string(), Vec::new()));
                by_unit.len() - 1
            }
        };
        let items = &mut by_unit[at].1;
        let seen = items.iter().position(|(o, _)| o.id == id);
        if result != Found::Unchecked.name() {
            if let Some(seen) = seen {
                items.remove(seen);
            }
            continue;
        }
        let (Some(line), Some(section)) = (e["item"].as_str(), e["section"].as_str()) else {
            continue;
        };
        let tried = seen.map_or(0, |seen| items.remove(seen).1) + 1;
        items.push((
            Outstanding {
                id: id.to_string(),
                line: line.to_string(),
                section: section.to_string(),
            },
            tried,
        ));
    }
    Ok(by_unit
        .into_iter()
        .filter_map(|(unit, items)| {
            let items: Vec<Outstanding> = items
                .into_iter()
                .filter(|(_, tried)| *tried <= RECHECKS)
                .map(|(item, _)| item)
                .collect();
            Some((unit.parse().ok()?, items)).filter(|(_, items)| !items.is_empty())
        })
        .collect())
}

/// Checks `items` of the unit again, now that it is merged and its workspace is gone, with one
/// session in the main checkout. Each result is recorded, reported and filed as [`run`] does.
/// Errors as [`run`] does.
pub fn later_run(ctx: &mut Context, root: &Path, items: &[Outstanding]) -> Result<()> {
    let id = ctx.unit.to_string();
    let branch = crate::workspace::locate(root, &id)?.branch;
    let log = RunLog::open(ctx.vcs.as_ref(), root)?;
    check(
        ctx,
        root,
        &log,
        &Checked {
            dir: root,
            branch: &branch,
            heading: "A later check of what only the merge could show:",
        },
        items,
    )
}

/// Where and how [`check`] looks.
struct Checked<'a> {
    /// Where the session runs, and what is put back after it.
    dir: &'a Path,
    /// The branch of the unit's change request, which gives its address.
    branch: &'a str,
    /// How the comment on the unit starts.
    heading: &'a str,
}

/// Checks `items` with one session in `at.dir`, then records and reports each result.
fn check(
    ctx: &mut Context,
    root: &Path,
    log: &RunLog,
    at: &Checked,
    items: &[Outstanding],
) -> Result<()> {
    let (dir, branch) = (at.dir.to_path_buf(), at.branch);
    let id = ctx.unit.to_string();
    if items.is_empty() {
        return Ok(());
    }
    let url = match ctx.forge.change_request_get(root, branch) {
        Ok(Some(cr)) => cr.url,
        Ok(None) => String::new(),
        Err(e) => {
            eprintln!("ns: cannot get the change request of unit {id}: {e:#}");
            String::new()
        }
    };
    let on = ctx
        .model_find(Place::Verify)
        .and_then(|model| Ok((model, ctx.effort_find(Place::Verify)?)));
    let reply = on.and_then(|(model, effort)| {
        // A headless harness does not hold a session to `keeps_workspace`, and a file left here
        // would make `clean_up` keep the workspace and leave the merged unit stuck.
        let saved = ctx.vcs.workspace_save(&dir)?;
        let reply = session_run(
            ctx,
            State::Retrospective,
            &Task {
                dir: dir.clone(),
                prompt: prompt(&url, items),
                // Reading the forge runs commands, which a session that only reads may not.
                write: true,
                model,
                effort,
                timeout: ctx.harness_timeout,
                resume: None,
                needs: Needs::Anything,
                keeps_workspace: true,
                env: Default::default(),
                events: None,
            },
        );
        match ctx.vcs.workspace_restore(&dir, &saved) {
            Ok(true) if !ctx.vcs.workspace_save(&dir).is_ok_and(|now| now == saved) => eprintln!(
                "ns: put the workspace of unit {id} back, but not what the after-merge check changed in a repository inside it"
            ),
            Ok(true) => eprintln!(
                "ns: put the workspace of unit {id} back: the after-merge check changed it"
            ),
            Ok(false) => {}
            Err(e) => eprintln!("ns: cannot put the workspace of unit {id} back: {e:#}"),
        }
        reply
    });
    if os::stop_requested().is_some() {
        return Ok(());
    }
    let (text, unanswered) = match reply {
        Ok(reply) if reply.success => (reply.text, "the session gave no answer for it".to_string()),
        Ok(_) => (
            String::new(),
            "the harness did not finish the check".to_string(),
        ),
        Err(e) if halt_of(&e).is_some() || unclaimed_of(&e).is_some() => return Err(e),
        Err(e) => (String::new(), format!("{e:#}").replace('\n', " ")),
    };
    let mut report = Vec::new();
    for item in items {
        let answer = answer_find(&text, &item.id).unwrap_or_else(|| Answer {
            found: Found::Unchecked,
            reason: unanswered.clone(),
        });
        let mut event = json!({
            "unit": id,
            "after_merge": item.id,
            "result": answer.found.name(),
            "item": item.line,
            "reason": answer.reason,
        });
        // What a later check needs, once the workspace the section was read from is gone.
        if answer.found == Found::Unchecked {
            event["section"] = item.section.clone().into();
        }
        let mut said = format!(
            "- **{}** {}: {}\n  {}",
            item.id,
            answer.found.name(),
            answer.reason,
            item.line.trim_start_matches(['-', '*', '+', ' '])
        );
        match answer.found {
            Found::Failed => match follow_up_file(ctx, root, &url, item, &answer.reason) {
                Ok(number) => {
                    event["follow_up"] = number.into();
                    said.push_str(&format!("\n  Filed as #{number}."));
                }
                Err(e) => {
                    eprintln!(
                        "ns: cannot file the follow-up of {} of unit {id}: {e:#}",
                        item.id
                    );
                    said.push_str("\n  No follow-up unit could be filed, so a person files it.");
                }
            },
            Found::Confirmed | Found::Unchecked => {}
        }
        println!("{}", runlog::event_printed(&event));
        log.append(&event)?;
        report.push(said);
    }
    let comment = format!("{}\n\n{}", at.heading, report.join("\n"));
    if let Err(e) = forge::unit_comment_post(ctx.forge.as_ref(), root, ctx.unit, &comment) {
        eprintln!("ns: cannot comment on unit {id}: {e:#}");
    }
    Ok(())
}

/// What `ns unit show` lists of the unit: each requirement whose last result is `unchecked`, as
/// the id, the `AFTER MERGE` line, and the reason, which says what would prove it.
pub fn outstanding_shown(log: &RunLog, unit: &str) -> Result<Vec<Value>> {
    let mut last: Vec<Value> = Vec::new();
    for e in results(log, unit)? {
        last.retain(|o| o["id"] != e["after_merge"]);
        if e["result"] == Found::Unchecked.name() {
            last.push(json!({
                "id": e["after_merge"],
                "item": e["item"],
                "reason": e["reason"],
            }));
        }
    }
    Ok(last)
}

/// What a person is told of the unit's outstanding requirements when it is done: those that were
/// not checked, to check by hand, and those that failed. Empty when every one was confirmed or the
/// unit had none.
pub fn note(log: &RunLog, unit: &str) -> Result<String> {
    let said: Vec<String> = latest(log, unit)?
        .iter()
        .filter_map(|e| {
            let id = e["after_merge"].as_str()?;
            if e["result"] == Found::Failed.name() {
                Some(match e["follow_up"].as_u64() {
                    Some(number) => format!("{id} failed after merge, filed as unit {number}"),
                    None => format!("{id} failed after merge and no unit could be filed"),
                })
            } else if e["result"] == Found::Unchecked.name() {
                Some(format!(
                    "check {id} by hand: {}",
                    e["item"].as_str().unwrap_or_default()
                ))
            } else {
                None
            }
        })
        .collect();
    Ok(said.join("; "))
}

/// The last after-merge result the run log holds of each requirement of `unit`, in the order the
/// requirements were first answered for: a later check replaces what an earlier one left.
fn latest(log: &RunLog, unit: &str) -> Result<Vec<Value>> {
    let mut last: Vec<Value> = Vec::new();
    for e in results(log, unit)? {
        match last
            .iter()
            .position(|o| o["after_merge"] == e["after_merge"])
        {
            Some(at) => last[at] = e,
            None => last.push(e),
        }
    }
    Ok(last)
}

/// The after-merge results the run log holds of `unit`.
fn results(log: &RunLog, unit: &str) -> Result<Vec<Value>> {
    Ok(log
        .events()?
        .into_iter()
        .filter(|e| e["unit"] == unit && e.get("after_merge").is_some())
        .collect())
}

/// Files a unit for `item`, which does not hold, and returns its number. It waits for triage like
/// any unit `ns` files itself.
fn follow_up_file(
    ctx: &Context,
    root: &Path,
    url: &str,
    item: &Outstanding,
    reason: &str,
) -> Result<u64> {
    let unit = ctx.unit;
    let title = format!("fix: {} of unit {unit} does not hold after merge", item.id);
    let body = format!(
        "{DISCLOSURE}\n\n## What happens\n\nThe change of #{unit} merged ({url}), and a check after \
         the merge found that part of it does not hold:\n\n{reason}\n\n## What should happen\n\n\
         What the `AFTER MERGE` line under Evidence says is true.\n\n## How to reproduce it\n\nLook \
         at what that line says to look at, now that the change has merged.\n\n## Impact\n\nUnknown\n\n\
         ## Evidence\n\nWhat the verification left to the merge:\n\n{}\n\n## Since when\n\nSeen \
         in a check after that merge. Whether it held before is unknown.\n",
        item.section
    );
    ctx.forge
        .unit_create(root, &title, &body, &[NEEDS_TRIAGE.to_string()])
}

fn prompt(url: &str, items: &[Outstanding]) -> String {
    let sections: Vec<&str> = items.iter().map(|i| i.section.as_str()).collect();
    format!(
        "{INSTRUCTIONS}\n\n# The change request\n\n{url}\n\n# The requirements\n\n{}\n",
        sections.join("\n\n")
    )
}

/// The last line of `reply` that answers for the requirement `id`, however it is bulleted or
/// bolded.
fn answer_find(reply: &str, id: &str) -> Option<Answer> {
    reply.lines().rev().find_map(|line| {
        let marks = |c: char| c.is_whitespace() || "-*`".contains(c);
        let rest = line.trim_start_matches(marks).strip_prefix(ANSWER)?;
        let (named, rest) = rest
            .trim_start_matches(marks)
            .split_once(char::is_whitespace)?;
        if named.trim_end_matches([':', '*', '`']) != id {
            return None;
        }
        let rest = rest.trim_start_matches(marks);
        let found = Found::ALL
            .into_iter()
            .find(|f| rest.starts_with(f.answer()))?;
        let reason = rest[found.answer().len()..]
            .trim_start_matches(|c: char| marks(c) || ":,.".contains(c))
            .trim_end();
        Some(Answer {
            found,
            reason: reason.to_string(),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(found: Found, reason: &str) -> Option<Answer> {
        Some(Answer {
            found,
            reason: reason.into(),
        })
    }

    #[test]
    fn each_requirement_takes_the_last_line_that_answers_for_it() {
        let reply = "OUTSTANDING: R1 FAILED first look\n\
                     - **OUTSTANDING:** R1 CONFIRMED the run passed\n\
                     OUTSTANDING: R2: FAILED: no listing\n\
                     OUTSTANDING: R10 UNCHECKED only a release shows it\n";
        for (id, expected) in [
            ("R1", answer(Found::Confirmed, "the run passed")),
            ("R2", answer(Found::Failed, "no listing")),
            ("R10", answer(Found::Unchecked, "only a release shows it")),
            ("R3", None),
        ] {
            assert_eq!(answer_find(reply, id), expected, "{id}");
        }
    }

    fn log_with(lines: &[&str]) -> (tempfile::TempDir, RunLog) {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("runs.jsonl");
        std::fs::write(&path, lines.join("\n")).unwrap();
        (tmp, RunLog::at(path))
    }

    fn after(unit: &str, id: &str, result: &str, section: Option<&str>) -> String {
        let mut e = json!({
            "unit": unit, "after_merge": id, "result": result,
            "item": "AFTER MERGE: x", "reason": "why",
        });
        if let Some(section) = section {
            e["section"] = section.into();
        }
        e.to_string()
    }

    #[test]
    fn only_a_requirement_whose_last_result_is_unchecked_and_kept_its_section_is_checked_later() {
        let (_tmp, log) = log_with(&[
            &after("5", "R1", "unchecked", Some("### R1")),
            &after("5", "R2", "unchecked", Some("### R2")),
            &after("5", "R2", "confirmed", None),
            &after("5", "R3", "unchecked", None),
            &after("6", "R1", "unchecked", Some("### R1 of six")),
            &after("6", "R1", "unchecked", Some("### R1 of six")),
        ]);
        let later = later_find(&log).unwrap();
        let named: Vec<(u64, Vec<&str>)> = later
            .iter()
            .map(|(unit, items)| (*unit, items.iter().map(|i| i.id.as_str()).collect()))
            .collect();
        assert_eq!(named, [(5, vec!["R1"]), (6, vec!["R1"])]);
        assert_eq!(later[1].1[0].section, "### R1 of six");
    }

    #[test]
    fn a_requirement_is_checked_again_at_most_rechecks_times() {
        let one = after("5", "R1", "unchecked", Some("### R1"));
        // The retrospective's result and RECHECKS later ones.
        let lines = vec![one.as_str(); RECHECKS + 1];
        let (_tmp, log) = log_with(&lines);
        assert!(later_find(&log).unwrap().is_empty());
        let (_tmp, log) = log_with(&lines[..RECHECKS]);
        assert_eq!(later_find(&log).unwrap().len(), 1);
    }

    #[test]
    fn what_a_later_check_confirmed_is_no_longer_told_to_be_checked_by_hand() {
        let (_tmp, log) = log_with(&[
            &after("5", "R1", "unchecked", Some("### R1")),
            &after("5", "R2", "unchecked", Some("### R2")),
            &after("5", "R1", "confirmed", None),
        ]);
        assert_eq!(note(&log, "5").unwrap(), "check R2 by hand: AFTER MERGE: x");
        let shown = outstanding_shown(&log, "5").unwrap();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0]["id"], "R2");
    }

    #[test]
    fn a_line_with_no_known_result_answers_nothing() {
        for reply in [
            "OUTSTANDING: R1 NOT CONFIRMED hm",
            "OUTSTANDING: R1",
            "R1 CONFIRMED",
        ] {
            assert_eq!(answer_find(reply, "R1"), None, "{reply}");
        }
    }
}
