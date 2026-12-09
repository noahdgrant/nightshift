//! What only a merge can show. A verification leaves such a requirement outstanding rather than
//! counting it against the unit (see [`verify::outstanding_list`]), and `retrospective` has one
//! harness session check it once the change has merged. Each is checked once, however often the
//! retrospective runs: the run log says which were. The change has merged, so nothing here fails
//! the unit: what could not be checked is named for a person, and what does not hold is filed as a
//! new unit.

use std::path::Path;

use anyhow::{Context as _, Result};
use serde_json::{json, Value};

use super::verify::{self, Outstanding};
use super::{session_run, Context};
use crate::auto::NEEDS_TRIAGE;
use crate::forge::{self, DISCLOSURE};
use crate::harness::{unclaimed_of, usage_limit_of, Needs, Task};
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
/// usage limit or an offer no one claimed is the error, and so nothing is recorded; a stop records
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
    if items.is_empty() {
        return Ok(());
    }
    let url = match ctx.forge.change_request_get(root, &branch) {
        Ok(Some(cr)) => cr.url,
        Ok(None) => String::new(),
        Err(e) => {
            eprintln!("ns: cannot get the change request of unit {id}: {e:#}");
            String::new()
        }
    };
    let reply = ctx.model_find(Place::Verify).and_then(|model| {
        // A headless harness does not hold a session to `keeps_workspace`, and a file left here
        // would make `clean_up` keep the workspace and leave the merged unit stuck.
        let saved = ctx.vcs.workspace_save(&dir)?;
        let reply = session_run(
            ctx,
            State::Retrospective,
            &Task {
                dir: dir.clone(),
                prompt: prompt(&url, &items),
                // Reading the forge runs commands, which a session that only reads may not.
                write: true,
                model,
                timeout: ctx.harness_timeout,
                resume: None,
                needs: Needs::Anything,
                keeps_workspace: true,
                events: None,
            },
        );
        match ctx.vcs.workspace_restore(&dir, &saved) {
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
        Err(e) if usage_limit_of(&e).is_some() || unclaimed_of(&e).is_some() => return Err(e),
        Err(e) => (String::new(), format!("{e:#}").replace('\n', " ")),
    };
    let mut report = Vec::new();
    for item in &items {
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
    let comment = format!(
        "The change has merged. What only the merge could show:\n\n{}",
        report.join("\n")
    );
    if let Err(e) = forge::unit_comment_post(ctx.forge.as_ref(), root, ctx.unit, &comment) {
        eprintln!("ns: cannot comment on unit {id}: {e:#}");
    }
    Ok(())
}

/// What a person is told of the unit's outstanding requirements when it is done: those that were
/// not checked, to check by hand, and those that failed. Empty when every one was confirmed or the
/// unit had none.
pub fn note(log: &RunLog, unit: &str) -> Result<String> {
    let said: Vec<String> = results(log, unit)?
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
        "{DISCLOSURE}\n\nThe change of #{unit} merged ({url}), and a check after the merge found \
         that part of it does not hold:\n\n{reason}\n\n## What the verification left to the \
         merge\n\n{}\n\n## Done when\n\n- What the `AFTER MERGE` line above says is true.\n",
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
