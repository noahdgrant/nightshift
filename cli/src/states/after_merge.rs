//! What only a merge can show, which a review leaves outstanding (see [`proof::outstanding_list`]).
//! The change has merged, so nothing here fails the unit.
//!
//! The session looks once and never waits, so a requirement that depends on later work, such as a
//! later change request, is left `unchecked`, and the runner checks it again each night with no
//! unit running.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context as _, Result};
use serde::Serialize;
use serde_json::json;

use super::proof::{self, Outstanding};
use super::{session_run, Context};
use crate::auto::NEEDS_TRIAGE;
use crate::forge::{self, DISCLOSURE};
use crate::harness::{halt_of, unclaimed_of, Needs, Task, Writes};
use crate::manifest::Place;
use crate::os;
use crate::runlog::{self, Entry, RunLog};
use crate::state::State;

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

/// How many nights after the retrospective an `unchecked` requirement is checked again, so that one
/// nothing will ever prove does not cost a session every night for ever.
pub const RECHECKS: usize = 5;

const ANSWER: &str = "OUTSTANDING:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    Confirmed,
    Failed,
    Unchecked,
}

impl Found {
    const ALL: [Found; 3] = [Found::Confirmed, Found::Failed, Found::Unchecked];

    fn answer(self) -> &'static str {
        match self {
            Found::Confirmed => "CONFIRMED",
            Found::Failed => "FAILED",
            Found::Unchecked => "UNCHECKED",
        }
    }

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

/// A halt or an offer no one claimed is the error, and then, as after a stop, nothing is recorded.
pub fn run(ctx: &mut Context, root: &Path) -> Result<()> {
    let workspace = ctx
        .workspace
        .as_ref()
        .context("the after-merge check ran before setup made a workspace")?;
    let (dir, branch) = (workspace.path.clone(), workspace.branch.clone());
    let id = ctx.unit.to_string();
    let log = RunLog::open(ctx.vcs.as_ref(), root)?;
    let done = results(&log, &id)?;
    let items: Vec<Outstanding> = proof::outstanding_list(&dir, &id)?
        .into_iter()
        .filter(|item| !done.iter().any(|e| e.after_merge.read() == Some(&item.id)))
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

pub fn later_find(log: &RunLog) -> Result<Vec<(u64, Vec<Outstanding>)>> {
    let mut by_unit: Vec<(String, Vec<(Outstanding, usize)>)> = Vec::new();
    for e in log.entries()? {
        let (Some(unit), Some(id), Some(result)) =
            (e.unit.as_deref(), e.after_merge.text(), e.result.as_deref())
        else {
            continue;
        };
        if !by_unit.iter().any(|(u, _)| u == unit) {
            by_unit.push((unit.to_string(), Vec::new()));
        }
        let Some((_, items)) = by_unit.iter_mut().find(|(u, _)| u == unit) else {
            continue;
        };
        let seen = items.iter().position(|(o, _)| o.id == id);
        if result != Found::Unchecked.name() {
            if let Some(seen) = seen {
                items.remove(seen);
            }
            continue;
        }
        let (Some(line), Some(section)) = (e.item, e.section) else {
            continue;
        };
        let tried = seen
            .map_or(0, |seen| items.remove(seen).1)
            .saturating_add(1);
        items.push((
            Outstanding {
                id: id.to_string(),
                line,
                section,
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

/// Runs in the main checkout, for the unit's workspace is gone.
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

struct Checked<'a> {
    dir: &'a Path,
    branch: &'a str,
    heading: &'a str,
}

#[derive(Serialize)]
struct ResultEvent<'a> {
    unit: &'a str,
    after_merge: &'a str,
    result: &'static str,
    item: &'a str,
    reason: &'a str,
    /// A later check of one left unchecked needs it, once the workspace it was read from is gone.
    #[serde(skip_serializing_if = "Option::is_none")]
    section: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    follow_up: Option<u64>,
}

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
        .model_find(Place::Review)
        .and_then(|model| Ok((model, ctx.effort_find(Place::Review)?)));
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
                writes: Writes::Workspace,
                model,
                effort,
                timeout: ctx.harness_timeout,
                resume: None,
                needs: Needs::Anything,
                keeps_workspace: true,
                env: BTreeMap::new(),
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
        let mut follow_up = None;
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
                    follow_up = Some(number);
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
        let event = json!(ResultEvent {
            unit: &id,
            after_merge: &item.id,
            result: answer.found.name(),
            item: &item.line,
            reason: &answer.reason,
            section: (answer.found == Found::Unchecked).then_some(item.section.as_str()),
            follow_up,
        });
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

/// A requirement still unchecked, as `ns unit show` prints it.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Unchecked {
    id: Option<String>,
    item: Option<String>,
    reason: Option<String>,
}

pub fn outstanding_shown(log: &RunLog, unit: &str) -> Result<Vec<Unchecked>> {
    let mut last: Vec<Unchecked> = Vec::new();
    for e in results(log, unit)? {
        let id = e.after_merge.read().cloned();
        last.retain(|o| o.id != id);
        if e.result.as_deref() == Some(Found::Unchecked.name()) {
            last.push(Unchecked {
                id,
                item: e.item,
                reason: e.reason,
            });
        }
    }
    Ok(last)
}

pub fn note(log: &RunLog, unit: &str) -> Result<String> {
    let said: Vec<String> = latest(log, unit)?
        .iter()
        .filter_map(|e| {
            let id = e.after_merge.text()?;
            let result = e.result.as_deref();
            if result == Some(Found::Failed.name()) {
                Some(match e.follow_up {
                    Some(number) => format!("{id} failed after merge, filed as unit {number}"),
                    None => format!("{id} failed after merge and no unit could be filed"),
                })
            } else if result == Some(Found::Unchecked.name()) {
                Some(format!(
                    "check {id} by hand: {}",
                    e.item.as_deref().unwrap_or_default()
                ))
            } else {
                None
            }
        })
        .collect();
    Ok(said.join("; "))
}

fn latest(log: &RunLog, unit: &str) -> Result<Vec<Entry>> {
    let mut last: Vec<Entry> = Vec::new();
    for e in results(log, unit)? {
        match last.iter_mut().find(|o| o.after_merge == e.after_merge) {
            Some(earlier) => *earlier = e,
            None => last.push(e),
        }
    }
    Ok(last)
}

fn results(log: &RunLog, unit: &str) -> Result<Vec<Entry>> {
    let mut results = log.entries_of(unit)?;
    results.retain(|e| e.after_merge.is_there());
    Ok(results)
}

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
         ## Evidence\n\nWhat the review left to the merge:\n\n{}\n\n## Since when\n\nSeen \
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
        let (found, reason) = Found::ALL
            .into_iter()
            .find_map(|f| Some((f, rest.strip_prefix(f.answer())?)))?;
        let reason = reason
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

    fn answer(found: Found, reason: &str) -> Answer {
        Answer {
            found,
            reason: reason.into(),
        }
    }

    #[test]
    fn each_requirement_takes_the_last_line_that_answers_for_it() {
        let reply = "OUTSTANDING: R1 FAILED first look\n\
                     - **OUTSTANDING:** R1 CONFIRMED the run passed\n\
                     OUTSTANDING: R2: FAILED: no listing\n\
                     OUTSTANDING: R10 UNCHECKED only a release shows it\n";
        for (id, expected) in [
            ("R1", Some(answer(Found::Confirmed, "the run passed"))),
            ("R2", Some(answer(Found::Failed, "no listing"))),
            (
                "R10",
                Some(answer(Found::Unchecked, "only a release shows it")),
            ),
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
        assert_eq!(
            json!(shown[0]),
            json!({"id": "R2", "item": "AFTER MERGE: x", "reason": "why"})
        );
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
