//! What came of each finding of a unit's reviews, kept in `findings.jsonl` when the unit is done, for
//! the reviews go with its workspace. `ns grade list` counts them by week.
//!
//! No session is asked anything for it. An outcome comes from the votes of the finding's verifiers,
//! from the last status a review gave it, which `ns` keeps on a line with the finding's name, or from a
//! person who accepted the change with it. What these do not say is [`Outcome::Unknown`], and no other
//! text is read for it. They do not tell a finding that was wrong from one about
//! something intended or one that did not matter, so there is no outcome for those.
//!
//! The text of a finding can describe a security fault. The file is this user's alone, and nothing
//! here prints a text or puts one in a prompt.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::Result;
use serde_json::{json, Value};

use crate::grades::{grid, week_of, weeks_back};
use crate::runlog::{Decision, RunLog};
use crate::state::State;
use crate::states::findings::{self, Names, Said, Status, Votes};
use crate::states::review;
use crate::states::rounds::Rounds;
use crate::states::verdict::{self, Verdict};
use crate::vcs::Vcs;
use crate::{finding, redact, withheld};

/// The file in the repository's `ns` state directory, one JSON line for each unit that is done.
pub const FINDINGS_FILE: &str = "findings.jsonl";

/// What came of a finding, as far as it is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    /// The last review that was asked about it said that the defect is gone.
    Fixed,
    /// It should not have been raised: at least half of its verifiers rejected it, or a later
    /// review took it back.
    Wrong,
    /// The last review left it open and a person had the change ship as it was. Whether they found it
    /// wrong, intended or too small to matter, they did not say.
    Accepted,
    Unknown,
}

const OUTCOMES: [Outcome; 4] = [
    Outcome::Fixed,
    Outcome::Wrong,
    Outcome::Accepted,
    Outcome::Unknown,
];

impl Outcome {
    fn name(self) -> &'static str {
        match self {
            Outcome::Fixed => "fixed",
            Outcome::Wrong => "wrong",
            Outcome::Accepted => "accepted",
            Outcome::Unknown => "unknown",
        }
    }

    fn parse(name: &str) -> Option<Outcome> {
        OUTCOMES.into_iter().find(|o| o.name() == name)
    }
}

/// One finding of a unit's reviews.
#[derive(Debug)]
struct Raised {
    /// What `ns` calls it over all rounds.
    name: String,
    /// The review session that raised it, and the round it did so in, from 1.
    session: String,
    round: usize,
    text: String,
    outcome: Outcome,
    /// The last round that left it open.
    open_in: Option<usize>,
    /// Whether it is also what its session gave as the status of an earlier finding, so it may be that
    /// one again.
    is_status: bool,
}

impl Raised {
    /// The finding `name`, which `session` has as `text` in `round`, before any later one.
    fn new(name: String, session: String, round: usize, text: String) -> Raised {
        let outcome = if findings::confirmed(&text) {
            Outcome::Unknown
        } else {
            Outcome::Wrong
        };
        Raised {
            session,
            round: findings::raised_in(&name).unwrap_or(round),
            outcome,
            open_in: None,
            is_status: false,
            name,
            text,
        }
    }

    fn to_json(&self, secrets: &[String]) -> Value {
        let areas = review::areas_of(&self.session).iter().map(|a| a.name());
        json!({
            "name": self.name,
            "round": self.round,
            "session": self.session,
            "areas": areas.collect::<Vec<_>>(),
            "place": place(&self.text),
            "votes": findings::votes(&self.text)
                .map(|Votes { confirmed, of }| json!({ "confirmed": confirmed, "of": of })),
            "fix_level": findings::fix_level(&self.text),
            "outcome": self.outcome.name(),
            "text": redact::redact(&self.text, secrets),
        })
    }
}

/// The first file `finding` names with a line of it, as `src/a.rs:12-14, 40`.
fn place(finding: &str) -> Option<String> {
    // What its verifiers said may name another file.
    let own = findings::unverified(finding);
    own.split(|c: char| c.is_whitespace() || "`*\"'()[]<>,;".contains(c))
        .filter_map(|word| word.split([':', '#']).next())
        .filter(|path| path.contains(['.', '/']))
        .find_map(|path| withheld::place_of(&own, path))
}

/// Every finding of the review `rounds` of a unit that has a name, in the order they were raised, with
/// what came of it: the last status a round gave it by that name. `accepted` says whether a person had
/// the change ship after the last round.
fn outcomes(rounds: &[String], accepted: Accepted) -> Vec<Raised> {
    let mut all: Vec<Raised> = Vec::new();
    for (round, text) in (1..).zip(rounds) {
        // As the review after it reads it, so what has a name only there has the same one here.
        let names = Names::new(round, rounds[..round].join("\n"));
        let review = review::Previous::read(text, names);
        for section in review::sections(&review.text) {
            let statuses = findings::statuses(&section.text);
            for text in findings::split(&section.text) {
                let Some(name) = findings::name(&text).map(str::to_string) else {
                    continue;
                };
                // A finding still open, or in a section kept as it was, is there again.
                if all.iter().any(|raised| raised.name == name)
                    || is_kept_again(&all, &section.session, round, &text)
                {
                    continue;
                }
                let is_status = statuses
                    .iter()
                    .any(|(name, _)| findings::status_said(&text, name) != Said::Missing);
                all.push(Raised {
                    is_status,
                    ..Raised::new(name, section.session.clone(), round, text)
                });
            }
            for (name, status) in statuses {
                if let Some(raised) = all.iter_mut().find(|raised| raised.name == name) {
                    raised.outcome = match status {
                        Status::Fixed => Outcome::Fixed,
                        Status::Withdrawn => Outcome::Wrong,
                        Status::StillOpen => Outcome::Unknown,
                    };
                }
            }
        }
        // No review follows one that passed, so nobody is asked about what it says.
        if verdict::parse(text) == Some(Verdict::Pass) {
            continue;
        }
        for open in review.open {
            match all.iter_mut().find(|raised| raised.name == open.name) {
                Some(raised) => raised.open_in = Some(round),
                // What a failed session said that is no finding in the form.
                None => all.push(Raised {
                    open_in: Some(round),
                    ..Raised::new(open.name, open.session, round, open.text)
                }),
            }
        }
    }
    if accepted == Accepted::Yes {
        for raised in all.iter_mut().filter(|r| r.open_in == Some(rounds.len())) {
            if !raised.is_status {
                raised.outcome = Outcome::Accepted;
            }
        }
    }
    all
}

/// Whether `text`, which `session` has in `round`, is a finding of an earlier round that its verifiers
/// rejected. A section an older `ns` kept without names got new ones when it was kept again.
fn is_kept_again(all: &[Raised], session: &str, round: usize, text: &str) -> bool {
    let text = findings::own_lines_removed(text);
    !findings::confirmed(&text)
        && all.iter().any(|raised| {
            raised.round < round
                && raised.session == session
                && findings::own_lines_removed(&raised.text) == text
        })
}

/// Whether a person had a unit ship though its last review failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Accepted {
    Yes,
    No,
}

/// What the run log's `events` say a person decided on `unit` after its last review.
fn accepted(events: &[Value], unit: &str) -> Accepted {
    let review = State::Review.to_string();
    let last = events.iter().filter(|e| e["unit"] == unit).rfind(|e| {
        e.get("decided").is_some() || (e["state"] == review.as_str() && e.get("judged").is_some())
    });
    match last {
        Some(event) if event["decided"] == Decision::Accept.name() => Accepted::Yes,
        Some(_) | None => Accepted::No,
    }
}

/// Keeps the findings of the reviews of `unit`, whose workspace is `dir`, with what came of each.
/// The last line of a unit counts, and nothing is written when it says the same already, or when the
/// reviews raised nothing.
pub fn keep(vcs: &dyn Vcs, root: &Path, unit: &str, dir: &Path) -> Result<()> {
    let rounds = Rounds::new(dir, unit, "review");
    let texts: Vec<String> = (1..=rounds.so_far())
        .filter_map(|n| rounds.nth(n))
        .collect();
    let accepted = accepted(&RunLog::open(vcs, root)?.events()?, unit);
    let secrets = finding::secrets();
    let found: Vec<Value> = outcomes(&texts, accepted)
        .iter()
        .map(|raised| raised.to_json(&secrets))
        .collect();
    let store = RunLog::sibling_open(vcs, root, FINDINGS_FILE)?;
    let kept = store.events()?;
    let before = kept.iter().rfind(|e| e["unit"] == unit);
    let said = before.and_then(|e| e["findings"].as_array());
    if said.map_or(found.is_empty(), |said| *said == found) {
        return Ok(());
    }
    store.private_ensure()?;
    store.append(&json!({
        "unit": unit, "version": env!("CARGO_PKG_VERSION"), "findings": found,
    }))
}

/// [`keep`] for a unit whose workspace may go now. A failure is said and stops nothing.
pub fn last_keep(vcs: &dyn Vcs, root: &Path, unit: &str, dir: &Path) {
    if let Err(e) = keep(vcs, root, unit, dir) {
        eprintln!("ns: cannot keep what came of the review findings of unit {unit}: {e:#}");
    }
}

/// How many findings a row needs before its shares say much. A first guess.
const FEW: usize = 10;

/// What came of the findings that one kind of review session raised on the units done in one week.
#[derive(Debug, PartialEq, Eq)]
pub struct Row {
    period: String,
    /// The review areas the session covered, or its name when it is none this `ns` knows.
    areas: Vec<String>,
    counts: BTreeMap<Outcome, usize>,
}

impl Row {
    fn findings(&self) -> usize {
        self.counts.values().sum()
    }

    fn count(&self, outcome: Outcome) -> usize {
        self.counts.get(&outcome).copied().unwrap_or_default()
    }

    fn is_few(&self) -> bool {
        self.findings() < FEW
    }

    pub fn to_json(&self) -> Value {
        let mut line = json!({
            "kind": "finding_outcomes",
            "period": self.period,
            "areas": self.areas,
            "findings": self.findings(),
            "few": self.is_few(),
        });
        for outcome in OUTCOMES {
            line[outcome.name()] = self.count(outcome).into();
        }
        line
    }
}

/// The rows of the last `weeks` weeks up to `now`, from the lines of [`FINDINGS_FILE`]. A unit counts
/// in the week its last line was kept, just after it was done. A week with no finding has no row.
pub fn rows(lines: &[Value], now: i64, weeks: u32) -> Vec<Row> {
    let units: BTreeMap<&str, &Value> = lines
        .iter()
        .filter_map(|line| Some((line["unit"].as_str()?, line)))
        .collect();
    let mut counted: BTreeMap<(String, Vec<String>), BTreeMap<Outcome, usize>> = BTreeMap::new();
    for line in units.into_values() {
        let Some(week) = line["at"].as_i64().and_then(week_of) else {
            continue;
        };
        for found in line["findings"].as_array().into_iter().flatten() {
            let mut areas: Vec<String> = found["areas"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|area| area.as_str().map(String::from))
                .collect();
            if areas.is_empty() {
                areas.extend(found["session"].as_str().map(String::from));
            }
            // One a later `ns` knows and this one does not.
            let outcome = found["outcome"].as_str().and_then(Outcome::parse);
            *counted
                .entry((week.clone(), areas))
                .or_default()
                .entry(outcome.unwrap_or(Outcome::Unknown))
                .or_default() += 1;
        }
    }
    let shown: BTreeSet<String> = weeks_back(now, weeks).into_iter().collect();
    counted
        .into_iter()
        .filter(|((week, _), _)| shown.contains(week))
        .map(|((period, areas), counts)| Row {
            period,
            areas,
            counts,
        })
        .collect()
}

/// What the table cannot say in a header.
const NOTE: &str = "* few findings: their shares say little\n\
    fixed: a later review said the defect is gone\n\
    wrong: at least half of its verifiers rejected it, or a later review withdrew it\n\
    accepted: left open by the last review when a person had the change ship\n\
    unknown: none of these, so the other shares are at least what is shown\n";

/// `rows` as a plain-text table with a note under it.
pub fn table(rows: &[Row]) -> String {
    let header = ["week", "review areas", "findings"]
        .into_iter()
        .chain(OUTCOMES.map(Outcome::name))
        .map(String::from)
        .collect();
    let body = rows.iter().map(|row| {
        let all = row.findings();
        let few = if row.is_few() { " *" } else { "" };
        [
            row.period.clone(),
            row.areas.join(", "),
            format!("{all}{few}"),
        ]
        .into_iter()
        .chain(
            OUTCOMES
                .iter()
                .map(|&o| format!("{:.0}%", 100.0 * row.count(o) as f64 / all as f64)),
        )
        .collect()
    });
    grid(std::iter::once(header).chain(body).collect()) + NOTE
}

#[cfg(test)]
mod tests {
    use super::*;

    // Friday 2026-11-06, in ISO week 45.
    const NOW: i64 = 1_794_000_000;

    fn finding(name: &str, what: &str) -> String {
        format!(
            "### {what}\n\n**Where:** `src/{what}.rs:1`\n\n**Fix level:** `code`\n\
             - Finding name: {name}\n\n"
        )
    }

    /// The section of the session `name` in a kept review, which said `text` and ended in `verdict`.
    fn section(name: &str, text: &str, verdict: &str) -> String {
        format!("# Review session: {name}\n\n{text}\nVERDICT: {verdict}\n\n")
    }

    fn failed(text: &str) -> String {
        section("Behavior", text, "FAIL") + "VERDICT: FAIL\n"
    }

    fn passed(text: &str) -> String {
        section("Behavior", text, "PASS") + "VERDICT: PASS\n"
    }

    /// The title of each finding with its outcome.
    fn check(rounds: &[&String], accepted: Accepted, expected: &[(&str, &str)]) {
        let rounds: Vec<String> = rounds.iter().map(|round| round.to_string()).collect();
        let all = outcomes(&rounds, accepted);
        let found: Vec<(&str, &str)> = all
            .iter()
            .map(|r| {
                let title = r.text.lines().next().unwrap();
                (title.trim_start_matches("### "), r.outcome.name())
            })
            .collect();
        assert_eq!(found, expected);
    }

    fn leak_and_race() -> String {
        failed(&(finding("F1-shs", "leak") + &finding("F1-mgt", "race")))
    }

    #[test]
    fn a_status_line_says_what_came_of_the_finding_it_names() {
        let next = passed("- Finding status: F1-mgt Withdrawn\n- Finding status: F1-shs Fixed\n");
        let expected = [("leak", "fixed"), ("race", "wrong")];
        check(&[&leak_and_race(), &next], Accepted::No, &expected);
    }

    #[test]
    fn the_last_status_of_a_finding_counts_whatever_the_order_of_the_rounds_between() {
        let race = finding("F1-mgt", "race");
        // It holds the finding still open again, which is no new one.
        let second = failed(&format!(
            "- Finding status: F1-mgt Still open\n- Finding status: F1-shs Fixed\n\n{race}"
        ));
        let expected = [("leak", "fixed"), ("race", "unknown")];
        check(&[&leak_and_race(), &second], Accepted::No, &expected);
        let third = passed("- Finding status: F1-mgt Fixed\n");
        let expected = [("leak", "fixed"), ("race", "fixed")];
        check(
            &[&leak_and_race(), &second, &third],
            Accepted::No,
            &expected,
        );
        let back = failed(&format!(
            "- Finding status: F1-shs Still open\n- Finding status: F1-mgt Fixed\n\n{}",
            finding("F1-shs", "leak")
        ));
        let expected = [("leak", "accepted"), ("race", "fixed")];
        check(
            &[&leak_and_race(), &second, &back],
            Accepted::Yes,
            &expected,
        );
    }

    #[test]
    fn what_a_session_writes_without_a_status_line_settles_nothing() {
        let leak = failed(&finding("F1-shs", "leak"));
        for said in [
            "**Finding 1: Fixed.**",
            "1. **Withdrawn**: the leak.",
            "F1-shs: Fixed",
            "All is fixed.",
        ] {
            check(
                &[&leak, &passed(said)],
                Accepted::No,
                &[("leak", "unknown")],
            );
        }
    }

    #[test]
    fn a_finding_its_verifiers_rejected_was_wrong_and_one_in_a_kept_section_counts_once() {
        let rejected = "### guess\n- Fix level: none\n\
            - Verification: not confirmed (0 of 2 verifiers confirmed it): not confirmed, a\n\
            - Finding name: F1-shs\n";
        let kept = section("Behavior", rejected, "PASS");
        let spec = "Requirements and tests";
        let first =
            kept.clone() + &section(spec, &finding("F1-mgt", "gap"), "FAIL") + "VERDICT: FAIL\n";
        let settled = section(spec, "- Finding status: F1-mgt Fixed", "PASS");
        let second = kept + &settled + "VERDICT: PASS\n";
        let expected = [("guess", "wrong"), ("gap", "fixed")];
        check(&[&first, &second], Accepted::No, &expected);
    }

    #[test]
    fn a_status_from_another_session_than_the_one_that_raised_the_finding_counts() {
        let first = section("All areas", &finding("F1-shs", "leak"), "FAIL") + "VERDICT: FAIL\n";
        let next = passed("- Finding status: F1-shs Fixed\n");
        check(&[&first, &next], Accepted::No, &[("leak", "fixed")]);
    }

    #[test]
    fn a_person_who_ships_the_change_accepts_only_what_the_last_review_left_open() {
        let leak = failed(&finding("F1-shs", "leak"));
        check(&[&leak], Accepted::Yes, &[("leak", "accepted")]);
        let next = failed(&format!(
            "- Finding status: F1-shs Fixed\n\n{}",
            finding("F2-xpc", "typo")
        ));
        let expected = [("leak", "fixed"), ("typo", "accepted")];
        check(&[&leak, &next], Accepted::Yes, &expected);
        // The last review says nothing of it, and a session that passed left nothing open.
        let silent = section("Maintainability", &finding("F2-xpc", "typo"), "PASS");
        let silent = silent + &section("Behavior", "Hm.", "FAIL") + "VERDICT: FAIL\n";
        let expected = [
            ("leak", "unknown"),
            ("typo", "unknown"),
            ("What a failed review session said", "accepted"),
        ];
        check(&[&leak, &silent], Accepted::Yes, &expected);
    }

    #[test]
    fn a_review_kept_without_names_is_read_with_those_the_next_one_was_given() {
        let first = failed("### leak\n- Fix level: code\n\n### race\n- Fix level: code\n");
        let next = passed("- Finding status: F1-mgt Fixed\n");
        let expected = [("leak", "unknown"), ("race", "fixed")];
        check(&[&first, &next], Accepted::No, &expected);
    }

    #[test]
    fn what_a_failed_session_said_out_of_the_form_is_one_finding_from_the_start() {
        let first = failed("The leak is there.");
        let title = "What a failed review session said";
        for (status, expected) in [("Fixed", "fixed"), ("Withdrawn", "wrong")] {
            let next = passed(&format!("- Finding status: F1-shs {status}\n"));
            check(&[&first, &next], Accepted::No, &[(title, expected)]);
        }
        check(&[&first], Accepted::Yes, &[(title, "accepted")]);
        check(&[&first], Accepted::No, &[(title, "unknown")]);
        let all = outcomes(&[first], Accepted::No);
        assert!(all[0].text.contains("\n> The leak is there.\n"));
        assert_eq!((all[0].name.as_str(), all[0].round), ("F1-shs", 1));
    }

    #[test]
    fn a_status_read_as_a_new_finding_is_not_accepted() {
        let leak = failed(&finding("F1-shs", "leak"));
        let next = failed(
            "- Finding status: F1-shs Fixed\n\n\
             F1-shs: Fixed\nIt is closed.\n- Fix level: code\n- Finding name: F2-xpc\n",
        );
        let expected = [("leak", "fixed"), ("F1-shs: Fixed", "unknown")];
        check(&[&leak, &next], Accepted::Yes, &expected);
    }

    #[test]
    fn a_rejected_finding_that_got_a_name_only_when_it_was_kept_again_counts_once() {
        let rejected = "### guess\n- Fix level: none\n\
            - Verification: not confirmed (0 of 2 verifiers confirmed it): not confirmed, a\n";
        let spec = "Requirements and tests";
        let first = section("Behavior", &rejected.repeat(2), "PASS")
            + &section(spec, "- `a.rs:1` gap\n- Fix level: code\n", "FAIL")
            + "VERDICT: FAIL\n";
        let kept = format!("{rejected}- Finding name: F2-xpc\n{rejected}- Finding name: F2-kbx\n");
        let second = section("Behavior", &kept, "PASS")
            + &section(spec, "- Finding status: F1-tdd Fixed", "PASS")
            + "VERDICT: PASS\n";
        let expected = [
            ("guess", "wrong"),
            ("guess", "wrong"),
            ("- `a.rs:1` gap", "fixed"),
        ];
        check(&[&first, &second], Accepted::No, &expected);
    }

    #[test]
    fn a_failed_session_kept_whole_was_raised_in_the_round_its_name_says() {
        let next = "- Finding status: F1-shs Still open\n\n\
            ### What a failed review session said\n\n> a hole\n\n- Fix level: none\n\
            - Finding name: F1-shs\n";
        let rounds = [failed("a hole"), failed(next)];
        let all = outcomes(&rounds, Accepted::Yes);
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].round, all[0].outcome), (1, Outcome::Accepted));
    }

    #[test]
    fn only_an_accept_after_the_last_review_of_the_unit_counts() {
        let judged = json!({"unit": "5", "state": "review", "judged": "c"});
        let decided = |unit: &str, what: &str| json!({"unit": unit, "decided": what});
        let accept = decided("5", "accept");
        for (events, expected) in [
            (vec![judged.clone(), accept.clone()], Accepted::Yes),
            (vec![accept.clone(), judged.clone()], Accepted::No),
            (vec![judged.clone(), decided("6", "accept")], Accepted::No),
            (vec![judged.clone(), decided("5", "close")], Accepted::No),
            (vec![], Accepted::No),
        ] {
            assert_eq!(accepted(&events, "5"), expected, "{events:?}");
        }
    }

    #[test]
    fn a_place_is_the_first_file_with_a_line_that_the_finding_itself_names() {
        for (text, expected) in [
            ("- `src/a.rs:12-14` wrong, see b.rs:3", Some("src/a.rs:12-14")),
            ("### 1. No test (`service.rs:126`)", Some("service.rs:126")),
            ("**Where:** `config.rs`, line 29.", Some("config.rs:29")),
            ("The README. It is wrong, e.g. at the top", None),
            (
                "It is wrong\n- Verification: confirmed (1 of 1 verifiers confirmed it): confirmed, see a.rs:3",
                None,
            ),
        ] {
            assert_eq!(place(text).as_deref(), expected, "{text}");
        }
    }

    #[test]
    fn what_is_kept_has_the_areas_the_place_the_votes_and_no_secret() {
        let raised = Raised {
            name: "F2-xpc".into(),
            session: "Behavior".into(),
            round: 2,
            text: "- `a.rs:3` logs hunter2-hunter2\n- Fix level: check\n\
                   - Verification: confirmed (2 of 3 verifiers confirmed it): confirmed, a"
                .into(),
            outcome: Outcome::Unknown,
            open_in: Some(2),
            is_status: false,
        };
        assert_eq!(
            raised.to_json(&["hunter2-hunter2".into()]),
            json!({
                "name": "F2-xpc",
                "round": 2,
                "session": "Behavior",
                "areas": ["correctness", "security"],
                "place": "a.rs:3",
                "votes": {"confirmed": 2, "of": 3},
                "fix_level": "check",
                "outcome": "unknown",
                "text": "- `a.rs:3` logs [removed]\n- Fix level: check\n\
                         - Verification: confirmed (2 of 3 verifiers confirmed it): confirmed, a",
            })
        );
    }

    fn line(unit: &str, at: i64, areas: &[&str], outcomes: &[&str]) -> Value {
        let found: Vec<Value> = outcomes
            .iter()
            .map(|o| json!({"session": "S", "areas": areas, "outcome": o}))
            .collect();
        json!({"unit": unit, "at": at, "findings": found})
    }

    #[test]
    fn findings_are_counted_by_week_and_areas_from_the_last_line_of_each_unit() {
        let lines = [
            line("1", NOW, &["spec"], &["unknown"; 4]),
            line("1", NOW, &["spec"], &["fixed", "fixed", "wrong"]),
            line("2", NOW, &["spec"], &["accepted"]),
            line("3", NOW - 7 * 86_400, &["tests"], &["fixed"; 10]),
            line("4", NOW, &[], &["from a later ns"]),
            line("5", NOW - 90 * 86_400, &["spec"], &["fixed"]),
            json!({"at": NOW}),
        ];
        assert_eq!(
            table(&rows(&lines, NOW, 8)),
            format!(
                "week      review areas  findings  fixed  wrong  accepted  unknown\n\
                 2026-W44  tests         10        100%   0%     0%        0%\n\
                 2026-W45  S             1 *       0%     0%     0%        100%\n\
                 2026-W45  spec          4 *       50%    25%    25%       0%\n\
                 {NOTE}"
            )
        );
        assert_eq!(
            rows(&lines, NOW, 1)[1].to_json(),
            json!({
                "kind": "finding_outcomes", "period": "2026-W45", "areas": ["spec"],
                "findings": 4, "few": true,
                "fixed": 2, "wrong": 1, "accepted": 1, "unknown": 0,
            })
        );
        assert_eq!(rows(&[], NOW, 8), []);
    }
}
