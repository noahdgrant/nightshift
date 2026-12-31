//! What came of each finding of a unit's reviews, kept in `findings.jsonl` when the unit is done,
//! for the reviews go with its workspace.
//!
//! No session is asked anything for it, and what the votes, the statuses and a person who accepted
//! the change do not say is [`Outcome::Unknown`].
//!
//! The text of a finding can describe a security fault. The file is this user's alone, and nothing
//! here prints a text or puts one in a prompt.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::forge::EpochSeconds;
use crate::grades::{grid, week_of, weeks_back};
use crate::loose::{self, plain, texts};
use crate::numbers::percent;
use crate::runlog::{Entry, RunLog};
use crate::states::findings::{self, Names, Said, Status, Votes};
use crate::states::review;
use crate::states::rounds::Rounds;
use crate::states::verdict::{self, Verdict};
use crate::vcs::Vcs;
use crate::{finding, redact, withheld};

pub const FINDINGS_FILE: &str = "findings.jsonl";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    Fixed,
    Wrong,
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

#[derive(Debug)]
struct Raised {
    name: String,
    session: String,
    round: usize,
    text: String,
    outcome: Outcome,
    /// The last round that left it open.
    open_in: Option<usize>,
    /// It is also what its session gave as the status of an earlier finding, so it may be that one
    /// again.
    is_status: bool,
}

impl Raised {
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

fn place(finding: &str) -> Option<String> {
    let own = findings::unverified(finding);
    own.split(|c: char| c.is_whitespace() || "`*\"'()[]<>,;".contains(c))
        .filter_map(|word| word.split([':', '#']).next())
        .filter(|path| path.contains(['.', '/']))
        .find_map(|path| withheld::place_of(&own, path))
}

fn outcomes(rounds: &[String], accepted: Accepted) -> Vec<Raised> {
    let mut all: Vec<Raised> = Vec::new();
    for (round, text) in (1..).zip(rounds) {
        // As the review after it reads it, so what has a name only there has the same one here.
        let so_far: Vec<&str> = rounds.iter().take(round).map(String::as_str).collect();
        let names = Names::new(round, so_far.join("\n"));
        let review = review::Previous::read(text, names);
        for section in review::sections(&review.text) {
            let statuses = findings::statuses(&section.text);
            for text in findings::split(&section.text) {
                let Some(name) = findings::name(&text).map(str::to_string) else {
                    continue;
                };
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

/// An older `ns` kept a section without names, whose findings got new ones when it was kept again.
fn is_kept_again(all: &[Raised], session: &str, round: usize, text: &str) -> bool {
    let text = findings::unnamed(text);
    !findings::confirmed(&text)
        && all.iter().any(|raised| {
            raised.round < round
                && raised.session == session
                && findings::unnamed(&raised.text) == text
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Accepted {
    Yes,
    No,
}

/// One line of [`FINDINGS_FILE`], which another version of `ns` may have written.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Line {
    #[serde(deserialize_with = "plain")]
    unit: Option<String>,
    #[serde(deserialize_with = "plain")]
    at: Option<EpochSeconds>,
    /// As they were written, so that what another `ns` kept of one is told from what this one does.
    #[serde(deserialize_with = "plain")]
    findings: Option<Vec<Value>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Found {
    #[serde(deserialize_with = "texts")]
    areas: Option<Vec<String>>,
    #[serde(deserialize_with = "plain")]
    session: Option<String>,
    #[serde(deserialize_with = "plain")]
    outcome: Option<String>,
}

fn accepted(entries: &[Entry], unit: &str) -> Accepted {
    let last = entries
        .iter()
        .filter(|e| e.is_of(unit))
        .rfind(|e| e.decided.is_there() || e.is_judged_review());
    match last {
        Some(entry) if entry.is_accepted() => Accepted::Yes,
        Some(_) | None => Accepted::No,
    }
}

pub fn keep(vcs: &dyn Vcs, root: &Path, unit: &str, dir: &Path) -> Result<()> {
    let rounds = Rounds::new(dir, unit, "review");
    let texts: Vec<String> = (1..=rounds.so_far())
        .filter_map(|n| rounds.nth(n))
        .collect();
    let accepted = accepted(&RunLog::open(vcs, root)?.entries()?, unit);
    let secrets = finding::secrets();
    let found: Vec<Value> = outcomes(&texts, accepted)
        .iter()
        .map(|raised| raised.to_json(&secrets))
        .collect();
    let store = RunLog::sibling_open(vcs, root, FINDINGS_FILE)?;
    let kept: Vec<Line> = store.read()?;
    let before = kept.iter().rfind(|line| line.unit.as_deref() == Some(unit));
    let said = before.and_then(|line| line.findings.as_ref());
    if said.map_or(found.is_empty(), |said| *said == found) {
        return Ok(());
    }
    store.private_ensure()?;
    store.append(&json!({
        "unit": unit, "version": env!("CARGO_PKG_VERSION"), "findings": found,
    }))
}

/// For a unit whose workspace may go now, which a failure does not stop.
pub fn last_keep(vcs: &dyn Vcs, root: &Path, unit: &str, dir: &Path) {
    if let Err(e) = keep(vcs, root, unit, dir) {
        eprintln!("ns: cannot keep what came of the review findings of unit {unit}: {e:#}");
    }
}

/// How many findings a row needs before its shares say much. A first guess.
const FEW: usize = 10;

#[derive(Debug, PartialEq, Eq)]
pub struct Row {
    period: String,
    /// Or the session's name, when it is none this `ns` knows.
    areas: Vec<String>,
    counts: BTreeMap<Outcome, usize>,
}

#[derive(Serialize)]
struct RowLine<'a> {
    kind: &'static str,
    period: &'a str,
    areas: &'a [String],
    findings: usize,
    few: bool,
    /// One field for each outcome.
    #[serde(flatten)]
    counts: BTreeMap<&'static str, usize>,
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
        let count = |outcome: Outcome| (outcome.name(), self.count(outcome));
        json!(RowLine {
            kind: "finding_outcomes",
            period: &self.period,
            areas: &self.areas,
            findings: self.findings(),
            few: self.is_few(),
            counts: OUTCOMES.into_iter().map(count).collect(),
        })
    }
}

pub fn rows(lines: &[Line], now: i64, weeks: u32) -> Vec<Row> {
    let units: BTreeMap<&str, &Line> = lines
        .iter()
        .filter_map(|line| Some((line.unit.as_deref()?, line)))
        .collect();
    let mut counted: BTreeMap<(String, Vec<String>), BTreeMap<Outcome, usize>> = BTreeMap::new();
    for line in units.into_values() {
        let Some(week) = line.at.and_then(week_of) else {
            continue;
        };
        for found in line.findings.iter().flatten() {
            let found: Found = loose::object_read(found.clone()).unwrap_or_default();
            let mut areas = found.areas.unwrap_or_default();
            if areas.is_empty() {
                areas.extend(found.session);
            }
            // A later `ns` may know one that this one does not.
            let outcome = found.outcome.as_deref().and_then(Outcome::parse);
            let count = counted
                .entry((week.clone(), areas))
                .or_default()
                .entry(outcome.unwrap_or(Outcome::Unknown))
                .or_default();
            *count = count.saturating_add(1);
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

const NOTE: &str = "* few findings: their shares say little\n\
    fixed: a later review said the defect is gone\n\
    wrong: at least half of its verifiers rejected it, or a later review withdrew it\n\
    accepted: left open by the last review when a person had the change ship\n\
    unknown: none of these, so the other shares are at least what is shown\n";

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
                .map(|&o| format!("{:.0}%", percent(row.count(o), all))),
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

    fn section(name: &str, text: &str, verdict: &str) -> String {
        format!("# Review session: {name}\n\n{text}\nVERDICT: {verdict}\n\n")
    }

    fn failed(text: &str) -> String {
        section("Behavior", text, "FAIL") + "VERDICT: FAIL\n"
    }

    fn passed(text: &str) -> String {
        section("Behavior", text, "PASS") + "VERDICT: PASS\n"
    }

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
            assert_eq!(
                accepted(&loose::lines(&events), "5"),
                expected,
                "{events:?}"
            );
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

    fn rows(lines: &[Value], now: i64, weeks: u32) -> Vec<Row> {
        super::rows(&loose::lines(lines), now, weeks)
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
