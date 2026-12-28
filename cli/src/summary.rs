//! What a night of `ns runner start` did, as a file a person reads in the morning: the units that merged,
//! those that wait for a human and those that are stuck, each with its reason.

use chrono::NaiveDate;

use crate::os::Stop;
use crate::runlog::Move;
use crate::signals::Checked;
use crate::state::State;
use crate::status;
use crate::token_totals::Sum;

/// What the summary file is called, for a person told where to look.
pub const NAME_PATTERN: &str = "night-YYYY-MM-DD.md";

/// The file of the night that started on `date`: `NAME_PATTERN` with the date in place.
pub fn file_name(date: NaiveDate) -> String {
    NAME_PATTERN.replace("YYYY-MM-DD", &date.format("%Y-%m-%d").to_string())
}

/// How the run of one unit ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Run {
    Done,
    /// Stopped with `ns unit stop`, or with the runner.
    Stopped(Stop),
    /// Ended by an offer no one claimed before the night's `--until`: its id.
    Unclaimed(String),
    /// Ended because no session could run, which also stopped the night.
    Halted,
    Failed(String),
}

/// A unit that `ns runner start` ran, and how its run ended.
#[derive(Debug, PartialEq, Eq)]
pub struct Ended {
    pub unit: u64,
    pub run: Run,
    /// The tokens of the sessions this run kept.
    pub tokens: Sum,
}

/// Where a unit ended up. Only the outcomes that need a person carry a reason.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Merged,
    Waiting(String),
    Stuck(String),
    /// Stopped and left as it was, for the next night.
    Stopped(String),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub unit: u64,
    pub outcome: Outcome,
    /// The tokens of the sessions the unit's run kept.
    pub tokens: Sum,
}

/// Where a unit that `ns runner start` ran ended up. `labels` are its labels on the forge now, or why they
/// could not be read: a unit whose labels are unknown is never reported as merged. `last_move` is
/// its last move in the run log and `run` how its run ended.
pub fn entry_find(
    unit: u64,
    labels: Result<&[String], &str>,
    last_move: Option<&Move>,
    run: &Run,
    tokens: Sum,
) -> Entry {
    let error = match run {
        Run::Failed(e) => Some(e.as_str()),
        Run::Done | Run::Stopped(_) | Run::Unclaimed(_) | Run::Halted => None,
    };
    let labels = match labels {
        Ok(labels) => labels,
        Err(e) => {
            let reason = format!("its labels could not be read from the forge: {e}");
            return Entry {
                unit,
                outcome: Outcome::Stuck(reason),
                tokens,
            };
        }
    };
    let has = |label: &str| labels.iter().any(|l| l == label);
    let outcome = if *run == Run::Stopped(Stop::ByRequest) {
        Outcome::Waiting(format!(
            "a person stopped it; `ns unit run {unit}` resumes it where it stopped"
        ))
    } else if *run == Run::Stopped(Stop::RunnerStop) {
        Outcome::Stopped(
            "the runner was stopped while it ran; the next `ns runner start` resumes it where it stopped".into(),
        )
    } else if let Run::Unclaimed(offer) = run {
        Outcome::Stopped(format!(
            "its offer {offer} was never claimed before `--until`; the next `ns runner start` offers it again"
        ))
    } else if *run == Run::Halted {
        Outcome::Stopped(
            "its session could not run, for the reason the night stopped; it is left as it was, and the next `ns runner start` resumes it".into(),
        )
    } else if has(status::STUCK) {
        let reason = last_move
            .filter(|m| m.to == State::Stuck)
            .and_then(|m| m.reason)
            .map(|r| r.describe().to_string())
            .or_else(|| error.map(str::to_string))
            .unwrap_or_else(|| "the run log gives no reason".to_string());
        Outcome::Stuck(reason)
    } else if has(status::WAITING_FOR_HUMAN) || has(status::LEGACY_READY_FOR_HUMAN) {
        Outcome::Waiting(
            "a person merges it or decides: a merge, an approval, hardware, credentials or a decision"
                .into(),
        )
    } else if let Some(error) = error {
        Outcome::Stuck(error.to_string())
    } else if labels
        .iter()
        .any(|l| l.starts_with(crate::auto::STATE_PREFIX))
    {
        Outcome::Stuck("the run ended and the unit is still marked as in progress or ready".into())
    } else {
        Outcome::Merged
    };
    Entry {
        unit,
        outcome,
        tokens,
    }
}

/// A merge of a change request that waits for a person, which an approval allowed.
#[derive(Debug, PartialEq, Eq)]
pub struct ApprovedMerge {
    /// The unit as `#5`, or the address of a change request `ns` did not make and its commit.
    pub what: String,
    /// What the approval covered: `unit`, `all` or `change_request`.
    pub approval: String,
    /// The person's words, when they gave any.
    pub note: Option<String>,
}

/// The merges an approval allowed that `events`, the run log's, hold from second `since` on.
pub fn approved_merges(events: &[serde_json::Value], since: u64) -> Vec<ApprovedMerge> {
    events
        .iter()
        .filter(|e| e["attention"] == crate::supervise::MERGE_APPROVED)
        .filter(|e| e["at"].as_u64().is_some_and(|at| at >= since))
        .filter_map(|e| {
            let what = match e["unit"].as_str() {
                Some(unit) => format!("#{unit}"),
                None => format!(
                    "{} at {}",
                    e["change_request"].as_str()?,
                    e["commit"].as_str()?
                ),
            };
            Some(ApprovedMerge {
                what,
                approval: e["approval"].as_str()?.to_string(),
                note: e["note"].as_str().map(String::from),
            })
        })
        .collect()
}

/// What a night did before its first unit.
#[derive(Default, Clone, Copy)]
pub struct Before<'a> {
    /// What came of each signal the repository names.
    pub signals: &'a [Checked],
    /// What came of the night's scan, for a person. `None` when the repository asks for none tonight.
    pub scan: Option<&'a str>,
}

/// The file's text. `stopped` is why the night ended before the units ran out, if it did.
/// `approved` are the merges an approval allowed during the night, and `became_ready` the units
/// it ran that were not ready when it started.
pub fn render(
    date: NaiveDate,
    entries: &[Entry],
    stopped: Option<&str>,
    approved: &[ApprovedMerge],
    became_ready: &[u64],
    filter: Option<&str>,
    before: Before,
) -> String {
    let mut text = format!("# ns runner, night of {date}\n");
    if let Some(filter) = filter {
        text.push_str(&format!("\nFilter: {filter}\n"));
    }
    if let Some(why) = stopped {
        text.push_str(&format!("\nStopped early: {why}\n"));
    }
    if !before.signals.is_empty() {
        text.push_str("\n## Signals\n\n");
        for checked in before.signals {
            text.push_str(&format!("- `{}`: {}\n", checked.signal, checked.describe()));
        }
    }
    if let Some(scan) = before.scan {
        text.push_str(&format!("\n## Scan\n\n{scan}\n"));
    }
    if entries.is_empty() {
        text.push_str("\nNo unit was ready to run.\n");
        return text;
    }
    let mut night = Sum::default();
    for e in entries {
        night.merge(&e.tokens);
    }
    text.push_str(&format!("\nTokens of the night: {}\n", night.text()));
    let mut merged = Vec::new();
    let mut waiting = Vec::new();
    let mut stuck = Vec::new();
    let mut stopped_units = Vec::new();
    for e in entries {
        let tokens = e.tokens.text();
        match &e.outcome {
            Outcome::Merged => merged.push(format!("- #{}\n  Tokens: {tokens}\n", e.unit)),
            Outcome::Waiting(r) => {
                waiting.push(format!("- #{}: {r}\n  Tokens: {tokens}\n", e.unit))
            }
            Outcome::Stuck(r) => stuck.push(format!("- #{}: {r}\n  Tokens: {tokens}\n", e.unit)),
            Outcome::Stopped(r) => {
                stopped_units.push(format!("- #{}: {r}\n  Tokens: {tokens}\n", e.unit))
            }
        }
    }
    let mut sections = vec![
        ("Merged", merged),
        ("Waiting for a human", waiting),
        ("Stuck", stuck),
    ];
    // Only a night that was stopped has one, so the other nights' files read as before.
    if !stopped_units.is_empty() {
        sections.push(("Stopped", stopped_units));
    }
    if !approved.is_empty() {
        let lines = approved
            .iter()
            .map(|a| {
                let note = a.note.as_ref().map_or(String::new(), |n| format!(": {n}"));
                format!(
                    "- {}: a person's approval ({}) allowed the merge{note}\n",
                    a.what, a.approval
                )
            })
            .collect();
        sections.push(("Merged with an approval", lines));
    }
    if !became_ready.is_empty() {
        let lines = became_ready.iter().map(|u| format!("- #{u}\n")).collect();
        sections.push(("Became ready during the night", lines));
    }
    for (title, lines) in sections {
        text.push_str(&format!("\n## {title}\n\n"));
        if lines.is_empty() {
            text.push_str("None\n");
        }
        for line in lines {
            text.push_str(&line);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runlog::Reason;
    use serde_json::json;

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 3, 10).unwrap()
    }

    #[test]
    fn the_file_is_named_by_date() {
        assert_eq!(file_name(date()), "night-2026-03-10.md");
    }

    #[test]
    fn a_night_with_no_unit_says_so() {
        assert_eq!(
            render(date(), &[], None, &[], &[], None, Before::default()),
            "# ns runner, night of 2026-03-10\n\nNo unit was ready to run.\n"
        );
    }

    fn sum(known: usize, unknown: usize, t: [u64; 4]) -> Sum {
        let tokens = crate::harness::Tokens {
            input: t[0],
            output: t[1],
            cache_read: t[2],
            cache_write: t[3],
        };
        Sum {
            tokens,
            known,
            unknown,
        }
    }

    #[test]
    fn a_night_with_units_lists_each_with_its_reason_and_tokens() {
        let entries = [
            Entry {
                unit: 4,
                outcome: Outcome::Merged,
                tokens: sum(1, 0, [1, 2, 3, 4]),
            },
            Entry {
                unit: 7,
                outcome: Outcome::Waiting("a person merges it".into()),
                tokens: sum(0, 1, [0; 4]),
            },
            Entry {
                unit: 9,
                outcome: Outcome::Stuck("boom".into()),
                tokens: sum(1, 1, [100, 200, 300, 400]),
            },
            Entry {
                unit: 11,
                outcome: Outcome::Merged,
                tokens: sum(2, 0, [10, 20, 30, 40]),
            },
        ];
        assert_eq!(
            render(date(), &entries, Some("2 units in a row went wrong"), &[], &[], None, Before::default()),
            "# ns runner, night of 2026-03-10\n\
             \n\
             Stopped early: 2 units in a row went wrong\n\
             \n\
             Tokens of the night: input 111, output 222, cache_read 333, cache_write 444, 2 unreadable and left out\n\
             \n\
             ## Merged\n\
             \n\
             - #4\n  Tokens: input 1, output 2, cache_read 3, cache_write 4\n\
             - #11\n  Tokens: input 10, output 20, cache_read 30, cache_write 40\n\
             \n\
             ## Waiting for a human\n\
             \n\
             - #7: a person merges it\n  Tokens: no tokens known, 1 unreadable and left out\n\
             \n\
             ## Stuck\n\
             \n\
             - #9: boom\n  Tokens: input 100, output 200, cache_read 300, cache_write 400, 1 unreadable and left out\n"
        );
    }

    #[test]
    fn a_section_with_no_unit_says_none() {
        let entries = [Entry {
            unit: 4,
            outcome: Outcome::Merged,
            tokens: Sum::default(),
        }];
        let text = render(date(), &entries, None, &[], &[], None, Before::default());
        assert!(text.contains("## Waiting for a human\n\nNone\n"), "{text}");
        assert!(text.contains("## Stuck\n\nNone\n"), "{text}");
    }

    fn find(labels: &[&str], last_move: Option<&Move>, run: &Run) -> Outcome {
        entry_find(1, Ok(&labels_of(labels)), last_move, run, Sum::default()).outcome
    }

    #[test]
    fn a_unit_a_person_stopped_waits_for_them_and_says_how_to_resume_it() {
        assert_eq!(
            find(
                &[status::WAITING_FOR_HUMAN],
                None,
                &Run::Stopped(Stop::ByRequest)
            ),
            Outcome::Waiting(
                "a person stopped it; `ns unit run 1` resumes it where it stopped".into()
            )
        );
    }

    #[test]
    fn a_unit_the_runner_stopped_is_left_for_the_next_night_and_not_called_stuck() {
        assert_eq!(
            find(&["status:ready-for-agent"], None, &Run::Stopped(Stop::RunnerStop)),
            Outcome::Stopped(
                "the runner was stopped while it ran; the next `ns runner start` resumes it where it stopped".into()
            )
        );
    }

    #[test]
    fn a_unit_whose_offer_no_one_claimed_names_the_offer_and_is_not_called_stuck() {
        assert_eq!(
            find(
                &["status:ready-for-agent"],
                None,
                &Run::Unclaimed("5-build-1".into())
            ),
            Outcome::Stopped(
                "its offer 5-build-1 was never claimed before `--until`; the next `ns runner start` offers it again".into()
            )
        );
    }

    #[test]
    fn a_stopped_night_lists_its_stopped_unit_last_in_a_section_of_its_own() {
        let entries = [Entry {
            unit: 5,
            outcome: Outcome::Stopped("left as it was".into()),
            tokens: Sum::default(),
        }];
        let text = render(
            date(),
            &entries,
            Some("the runner was stopped"),
            &[],
            &[],
            None,
            Before::default(),
        );
        assert!(
            text.ends_with("## Stuck\n\nNone\n\n## Stopped\n\n- #5: left as it was\n  Tokens: no tokens known\n"),
            "{text}"
        );
        assert!(
            text.contains("\nStopped early: the runner was stopped\n"),
            "{text}"
        );
    }

    fn labels_of(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_unit_is_sorted_by_its_label_and_a_stuck_one_gives_the_runs_reason() {
        let stuck_move = Move {
            from: Some(State::Review),
            to: State::Stuck,
            at: Some(1),
            reason: Some(Reason::Inconclusive),
        };
        let failed = |e: &str| Run::Failed(e.to_string());
        assert_eq!(
            find(&[status::STUCK], Some(&stuck_move), &failed("x")),
            Outcome::Stuck("the review could not prove every requirement, twice".into())
        );
        assert_eq!(
            find(&[status::STUCK], None, &failed("the harness died")),
            Outcome::Stuck("the harness died".into())
        );
        assert_eq!(
            find(&[status::STUCK], None, &Run::Done),
            Outcome::Stuck("the run log gives no reason".into())
        );
        for label in [status::WAITING_FOR_HUMAN, status::LEGACY_READY_FOR_HUMAN] {
            assert!(matches!(
                find(&[label], None, &Run::Done),
                Outcome::Waiting(_)
            ));
        }
        assert_eq!(find(&[], None, &Run::Done), Outcome::Merged);
        assert_eq!(
            find(&[], None, &failed("cannot reach the forge")),
            Outcome::Stuck("cannot reach the forge".into())
        );
        assert!(matches!(
            find(&[status::IN_PROGRESS], None, &Run::Done),
            Outcome::Stuck(_)
        ));
    }

    #[test]
    fn a_unit_whose_labels_could_not_be_read_is_stuck_and_never_merged() {
        let e = entry_find(5, Err("rate limited"), None, &Run::Done, Sum::default());
        assert_eq!(
            e.outcome,
            Outcome::Stuck("its labels could not be read from the forge: rate limited".into())
        );
    }

    #[test]
    fn a_merge_an_approval_allowed_is_listed_with_its_note() {
        let events = [
            json!({"attention": "merge_approved", "unit": "4", "approval": "all", "note": null, "at": 99}),
            json!({"attention": "merge_approved", "unit": "5", "approval": "unit", "note": "5 is good", "at": 100}),
            json!({"unit": "6", "merged": 9, "at": 101}),
            json!({"attention": "merge_approved", "change_request": "https://f/o/r/pull/34", "commit": "abc", "approval": "all", "note": null, "at": 102}),
        ];
        let approved = approved_merges(&events, 100);
        assert_eq!(
            approved,
            [
                ApprovedMerge {
                    what: "#5".into(),
                    approval: "unit".into(),
                    note: Some("5 is good".into())
                },
                ApprovedMerge {
                    what: "https://f/o/r/pull/34 at abc".into(),
                    approval: "all".into(),
                    note: None
                }
            ]
        );
        let text = render(date(), &[], None, &approved, &[], None, Before::default());
        assert!(
            !text.contains("Merged with an approval"),
            "a night with no unit says only that: {text}"
        );
        let entries = [Entry {
            unit: 5,
            outcome: Outcome::Merged,
            tokens: Sum::default(),
        }];
        let text = render(
            date(),
            &entries,
            None,
            &approved,
            &[],
            None,
            Before::default(),
        );
        assert!(
            text.contains(
                "## Merged with an approval\n\n- #5: a person's approval (unit) allowed the merge: 5 is good\n- https://f/o/r/pull/34 at abc: a person's approval (all) allowed the merge\n"
            ),
            "{text}"
        );
        assert!(
            !render(date(), &entries, None, &[], &[], None, Before::default()).contains("approval")
        );
    }

    #[test]
    fn a_night_lists_the_units_that_became_ready_during_it_and_only_then() {
        let entries = [Entry {
            unit: 5,
            outcome: Outcome::Merged,
            tokens: Sum::default(),
        }];
        let text = render(
            date(),
            &entries,
            None,
            &[],
            &[5, 8],
            None,
            Before::default(),
        );
        assert!(
            text.ends_with("## Stuck\n\nNone\n\n## Became ready during the night\n\n- #5\n- #8\n"),
            "{text}"
        );
        assert!(
            !render(date(), &entries, None, &[], &[], None, Before::default())
                .contains("Became ready")
        );
    }
}
