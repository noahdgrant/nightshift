//! How many review rounds units take before they pass, by week, from the run log.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use crate::escapes::{self, Defect, MadeFor, Merge, Origin};
use crate::grades::{grid, quantile, week_of, weeks_back};
use crate::runlog::Reason;

/// One ISO week's reviews. The units are those whose first review ended in the week, whenever
/// their later ones did; the findings are those of the reviews that ended in it.
#[derive(Debug, PartialEq)]
pub struct Row {
    pub period: String,
    pub units: usize,
    pub passed_first: usize,
    /// The units that passed their first or their second review.
    pub passed_by_second: usize,
    /// `None` when no unit had its first review in the week.
    pub median_rounds: Option<f64>,
    /// `None` when no review of the week logged what its verifiers said.
    pub checked: Option<Checked>,
    pub escaped: Escaped,
}

/// The defects found so far that the changes merged in one week introduced.
#[derive(Debug, Default, PartialEq)]
pub struct Escaped {
    pub defects: usize,
    /// The units merged in the week whose merged commit is known, whenever their first review ended.
    pub merged: usize,
    pub week: Settled,
}

/// Whether a week's defects have had time to be found.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    /// One of the last [`RECENT_WEEKS`].
    #[default]
    Recent,
    Older,
}

/// How many of the latest weeks are marked as looking better than they are. A defect can be found
/// at any time, so this is a first guess and not a promise about the older ones.
const RECENT_WEEKS: u32 = 4;

impl Escaped {
    /// `None` when no unit merged in the week.
    fn per_100(&self) -> Option<f64> {
        (self.merged > 0).then(|| 100.0 * self.defects as f64 / self.merged as f64)
    }
}

/// What the escaped defects of the weeks shown do not count.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct LeftOut {
    /// The units merged in these weeks whose merged commit the run log does not hold. A defect of one
    /// may have been found with nobody to say so, so none of them counts as a unit without defects.
    pub units: usize,
    /// The fixes merged in these weeks whose defect such a unit introduced, whenever it merged.
    pub of_such_units: usize,
    /// The fixes nobody could name the change for.
    pub not_known: usize,
    /// The fixes of a change that is of no unit the run log saw merge.
    pub no_unit: usize,
    /// The fixes of a change whose unit the forge did not say.
    pub forge_silent: usize,
}

impl LeftOut {
    pub fn is_empty(&self) -> bool {
        *self == LeftOut::default()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "kind": "escaped_left_out",
            "units": self.units,
            "of_such_units": self.of_such_units,
            "not_known": self.not_known,
            "no_unit": self.no_unit,
            "forge_silent": self.forge_silent,
        })
    }

    /// The lines that say so, one for each reason there is.
    pub fn note(&self) -> String {
        [
            (
                self.units,
                "units: the run log does not hold the commit they merged as",
            ),
            (
                self.of_such_units,
                "defects: a unit whose merged commit the run log does not hold introduced them",
            ),
            (
                self.not_known,
                "defects: which change introduced them is not known",
            ),
            (
                self.no_unit,
                "defects: the change that introduced them is of no unit the run log saw merge",
            ),
            (
                self.forge_silent,
                "defects: the forge did not say which unit introduced them",
            ),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| format!("left out of escaped defects: {n} {what}\n"))
        .collect()
    }
}

/// How the unit that introduced a defect stands in the rate.
enum Standing {
    /// It counts, in the week it merged at this time.
    Counted(i64),
    UnitLeftOut,
    NoUnit,
    ForgeSilent,
    NotKnown,
    /// Nothing escaped.
    NoChange,
}

fn standing(defect: &Defect, merges: &BTreeMap<&str, Merge>) -> Standing {
    match &defect.origin {
        Origin::NotKnown => Standing::NotKnown,
        Origin::NoChange => Standing::NoChange,
        Origin::Commit { made_for, .. } => match made_for {
            MadeFor::NoUnit => Standing::NoUnit,
            MadeFor::NotSaid => Standing::ForgeSilent,
            MadeFor::Unit(unit) => match merges.get(unit.as_str()) {
                None => Standing::NoUnit,
                Some(Merge { commit: None, .. }) => Standing::UnitLeftOut,
                Some(Merge {
                    commit: Some(_),
                    at,
                }) => Standing::Counted(*at),
            },
        },
    }
}

/// What the escaped defects of the last `weeks` weeks up to `now` leave out. A unit is there by the
/// week it merged, and a defect by the week its fix merged.
pub fn left_out(events: &[Value], defects: &[Defect], now: i64, weeks: u32) -> LeftOut {
    let merges = escapes::merges(events);
    let keys = weeks_back(now, weeks);
    let shown = |at: i64| week_of(at).is_some_and(|w| keys.contains(&w));
    let mut out = LeftOut {
        units: merges
            .values()
            .filter(|m| m.commit.is_none() && shown(m.at))
            .count(),
        ..LeftOut::default()
    };
    for defect in defects.iter().filter(|d| shown(d.at)) {
        match standing(defect, &merges) {
            Standing::Counted(_) | Standing::NoChange => {}
            Standing::UnitLeftOut => out.of_such_units += 1,
            Standing::NoUnit => out.no_unit += 1,
            Standing::ForgeSilent => out.forge_silent += 1,
            Standing::NotKnown => out.not_known += 1,
        }
    }
    out
}

/// The findings of the reviews that logged how many their verifiers did not confirm.
#[derive(Debug, Default, PartialEq)]
pub struct Checked {
    /// All of them, those not confirmed included.
    pub findings: usize,
    pub not_confirmed: usize,
}

/// One column of the table: its header and what it shows for a week.
struct Column {
    name: &'static str,
    cell: fn(&Row) -> String,
}

const COLUMNS: [Column; 7] = [
    Column {
        name: "week",
        cell: |r| r.period.clone(),
    },
    Column {
        name: "units",
        cell: |r| r.units.to_string(),
    },
    Column {
        name: "passed first",
        cell: |r| share(r.passed_first, r.units),
    },
    Column {
        name: "passed by second",
        cell: |r| share(r.passed_by_second, r.units),
    },
    Column {
        name: "median rounds",
        cell: |r| {
            r.median_rounds
                .map_or("-".to_string(), |m| format!("{m:.1}"))
        },
    },
    Column {
        name: "not confirmed",
        cell: |r| match &r.checked {
            Some(c) if c.findings > 0 => {
                format!("{} ({})", share(c.not_confirmed, c.findings), c.findings)
            }
            Some(_) | None => "-".to_string(),
        },
    },
    Column {
        name: "escaped defects",
        cell: |r| match r.escaped.per_100() {
            Some(per_100) => format!(
                "{} in {} units ({per_100:.1} for each 100){}",
                r.escaped.defects,
                r.escaped.merged,
                match r.escaped.week {
                    Settled::Recent => " *",
                    Settled::Older => "",
                }
            ),
            None => "-".to_string(),
        },
    },
];

/// `part` of `whole` as a percentage; `-` of nothing.
fn share(part: usize, whole: usize) -> String {
    if whole == 0 {
        return "-".to_string();
    }
    format!("{:.0}%", 100.0 * part as f64 / whole as f64)
}

impl Row {
    pub fn to_json(&self) -> Value {
        json!({
            "kind": "review_rounds",
            "period": self.period,
            "units": self.units,
            "passed_first": self.passed_first,
            "passed_by_second": self.passed_by_second,
            "median_rounds": self.median_rounds,
            "findings": self.checked.as_ref().map(|c| c.findings),
            "not_confirmed": self.checked.as_ref().map(|c| c.not_confirmed),
            "merged": self.escaped.merged,
            "escaped": self.escaped.defects,
            "escaped_per_100": self.escaped.per_100(),
            "escaped_recent": self.escaped.week == Settled::Recent,
        })
    }
}

/// What the table cannot say in a header.
const NOTE: &str = "not confirmed: share of the findings raised (their number in brackets), only \
                    from reviews that logged their verifiers' counts; one still open in a later \
                    review counts again\n\
                    escaped defects: those found so far that the units merged in the week introduced\n\
                    * a recent week looks better than it is: more of its defects may not have been \
                    found yet\n";

/// `rows` as a plain-text table with a note under it.
pub fn table(rows: &[Row]) -> String {
    grid(
        std::iter::once(COLUMNS.iter().map(|c| c.name.to_string()).collect())
            .chain(
                rows.iter()
                    .map(|r| COLUMNS.iter().map(|c| (c.cell)(r)).collect()),
            )
            .collect(),
    ) + NOTE
}

/// How one review round judged the change.
#[derive(Clone, Copy, PartialEq)]
enum Judged {
    Passed,
    Failed,
}

/// How the review round that `event` ends judged the change; `None` for any other event. It reads
/// the move and not its `verdict`, which older lines lack.
fn judged(event: &Value) -> Option<Judged> {
    // A review that rewrote the build summary failed a round, and goes on in the same state.
    if event["state"] == "review" && event.get("summary_fix").is_some() {
        return Some(Judged::Failed);
    }
    if event["from"] != "review" {
        return None;
    }
    let Some(reason) = event["reason"].as_str() else {
        return Some(Judged::Passed);
    };
    // An older `ns` ran `verify` once more after some reviews that passed.
    if reason == "verify_full" {
        return Some(Judged::Passed);
    }
    // A rebase conflict (`conflict`, which is no `Reason`) is found before the review starts.
    match Reason::parse(reason)? {
        Reason::Failed | Reason::MaxRounds | Reason::Inconclusive => Some(Judged::Failed),
        Reason::WentWrong
        | Reason::BaseMoved
        | Reason::Unreviewed
        | Reason::ChecksInfra
        | Reason::WaitingForHuman => None,
    }
}

/// A unit's review rounds up to the first that passed.
struct Reviewed {
    /// When the first round ended.
    first: i64,
    rounds: usize,
    passed: bool,
}

/// The review rounds of the last `weeks` weeks up to `now`, from the run log's `events`. A unit
/// that has not passed counts the rounds it has had. Each of the `defects` is counted in the week the
/// unit that introduced it merged. A week with no review and no counted merge has no row.
pub fn rows(events: &[Value], defects: &[Defect], now: i64, weeks: u32) -> Vec<Row> {
    let mut reviewed: BTreeMap<&str, Reviewed> = BTreeMap::new();
    let mut checked: BTreeMap<String, Checked> = BTreeMap::new();
    // The units rebased for a review that has not started. When the checks then fail, the unit
    // leaves `review` as `failed` with nothing judged, and older failed reviews look the same.
    let mut not_started: BTreeSet<&str> = BTreeSet::new();
    for e in events {
        let (Some(unit), Some(at)) = (e["unit"].as_str(), e["at"].as_i64()) else {
            continue;
        };
        if e["state"] == "review" && e.get("rebase").is_some() {
            not_started.insert(unit);
        } else if e["state"] == "review" && e.get("round").is_some() {
            not_started.remove(unit);
        }
        let unjudged = e.get("to").is_some() && not_started.remove(unit);
        if let Some(judged) = judged(e).filter(|_| !unjudged) {
            let unit = reviewed.entry(unit).or_insert(Reviewed {
                first: at,
                rounds: 0,
                passed: false,
            });
            // A review after the first pass, such as one after a rebase conflict, is another matter.
            if !unit.passed {
                unit.rounds += 1;
                unit.passed = judged == Judged::Passed;
            }
        }
        // The `waiting` event repeats the counts of the move before it.
        if e["from"] == "review" {
            if let (Some(stand), Some(not), Some(week)) = (
                e["findings"].as_u64(),
                e["not_confirmed"].as_u64(),
                week_of(at),
            ) {
                let week = checked.entry(week).or_default();
                week.findings += (stand + not) as usize;
                week.not_confirmed += not as usize;
            }
        }
    }
    let mut by_week: BTreeMap<String, Vec<Reviewed>> = BTreeMap::new();
    for unit in reviewed.into_values() {
        if let Some(week) = week_of(unit.first) {
            by_week.entry(week).or_default().push(unit);
        }
    }
    let merges = escapes::merges(events);
    let mut escaped: BTreeMap<String, Escaped> = BTreeMap::new();
    let counted = merges.values().filter(|m| m.commit.is_some());
    for week in counted.filter_map(|m| week_of(m.at)) {
        escaped.entry(week).or_default().merged += 1;
    }
    for defect in defects {
        if let Standing::Counted(at) = standing(defect, &merges) {
            if let Some(week) = week_of(at) {
                escaped.entry(week).or_default().defects += 1;
            }
        }
    }
    let recent = weeks_back(now, RECENT_WEEKS);
    weeks_back(now, weeks)
        .into_iter()
        .filter_map(|period| {
            let mut escaped = escaped.remove(&period).unwrap_or_default();
            if !recent.contains(&period) {
                escaped.week = Settled::Older;
            }
            let units = by_week.remove(&period).unwrap_or_default();
            let checked = checked.remove(&period);
            if units.is_empty() && checked.is_none() && escaped.merged == 0 {
                return None;
            }
            let passed_within = |rounds| {
                units
                    .iter()
                    .filter(|u| u.passed && u.rounds <= rounds)
                    .count()
            };
            let mut rounds: Vec<f64> = units.iter().map(|u| u.rounds as f64).collect();
            rounds.sort_by(f64::total_cmp);
            Some(Row {
                period,
                units: units.len(),
                passed_first: passed_within(1),
                passed_by_second: passed_within(2),
                median_rounds: (!rounds.is_empty()).then(|| quantile(&rounds, 0.5)),
                checked,
                escaped,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Friday 2026-11-06, in ISO week 45.
    const NOW: i64 = 1_794_000_000;
    const WEEK: i64 = 7 * 86_400;

    /// The move out of a review that failed, as an older `ns` logged it.
    fn failed(unit: &str, at: i64) -> Value {
        json!({"unit": unit, "from": "review", "to": "build", "reason": "failed", "at": at})
    }

    fn passed(unit: &str, at: i64) -> Value {
        json!({"unit": unit, "from": "review", "to": "ship", "at": at})
    }

    fn with_findings(mut event: Value, stand: usize, not_confirmed: usize) -> Value {
        event["findings"] = stand.into();
        event["not_confirmed"] = not_confirmed.into();
        event
    }

    fn only(events: &[Value]) -> Row {
        let mut rows = rows(events, &[], NOW, 8);
        assert_eq!(rows.len(), 1, "{rows:?}");
        rows.remove(0)
    }

    #[test]
    fn units_are_counted_by_the_round_they_passed_in() {
        let row = only(&[
            passed("1", NOW),
            failed("2", NOW),
            passed("2", NOW),
            failed("3", NOW),
            failed("3", NOW),
            failed("3", NOW),
            passed("3", NOW),
            failed("4", NOW),
        ]);
        assert_eq!(
            row,
            Row {
                period: "2026-W45".into(),
                units: 4,
                passed_first: 1,
                passed_by_second: 2,
                median_rounds: Some(1.5),
                checked: None,
                escaped: Escaped::default(),
            }
        );
    }

    #[test]
    fn a_unit_is_in_the_week_its_first_review_ended() {
        let rows = rows(
            &[
                failed("1", NOW - WEEK),
                passed("1", NOW),
                passed("2", NOW),
                passed("3", NOW - 9 * WEEK),
            ],
            &[],
            NOW,
            8,
        );
        let units: Vec<_> = rows
            .iter()
            .map(|r| (r.period.as_str(), r.units, r.passed_by_second))
            .collect();
        assert_eq!(units, [("2026-W44", 1, 1), ("2026-W45", 1, 1)]);
    }

    #[test]
    fn only_a_review_that_judged_the_change_is_a_round() {
        let mv = |from: &str, to: &str, reason: &str| json!({"unit": "1", "from": from, "to": to, "reason": reason, "at": NOW});
        let row = only(&[
            mv("verify", "build", "failed"),
            mv("review", "review", "went_wrong"),
            mv("review", "build", "conflict"),
            json!({"unit": "1", "state": "review", "round": 1, "ran": [], "kept": [], "at": NOW}),
            passed("1", NOW),
        ]);
        assert_eq!((row.passed_first, row.median_rounds), (1, Some(1.0)));
    }

    #[test]
    fn checks_that_fail_on_a_rebase_before_the_review_are_no_round() {
        let rebase = || json!({"unit": "1", "state": "review", "rebase": "clean", "at": NOW});
        let round = || json!({"unit": "1", "state": "review", "round": 1, "ran": [], "at": NOW});
        // Never judged, a week earlier: neither a round nor the unit's week.
        let mut earlier = [rebase(), failed("1", NOW)];
        for e in &mut earlier {
            e["at"] = (NOW - WEEK).into();
        }
        let [rebased, back] = earlier;
        let row = only(&[rebased, back, round(), passed("1", NOW)]);
        assert_eq!((row.passed_first, row.median_rounds), (1, Some(1.0)));
        // A run that died in its review is rebased again when it is resumed.
        let row = only(&[
            rebase(),
            round(),
            rebase(),
            failed("1", NOW),
            round(),
            passed("1", NOW),
        ]);
        assert_eq!((row.passed_first, row.median_rounds), (1, Some(1.0)));
        // The review ran after the rebase, and failed.
        let row = only(&[
            rebase(),
            round(),
            failed("1", NOW),
            round(),
            passed("1", NOW),
        ]);
        assert_eq!((row.passed_first, row.median_rounds), (0, Some(2.0)));
    }

    #[test]
    fn a_change_a_person_accepted_did_not_pass() {
        let row = only(&[
            json!({"unit": "1", "from": "review", "to": "stuck", "reason": "max_rounds", "at": NOW}),
            json!({"unit": "1", "from": "stuck", "to": "ship", "decided": "accept", "at": NOW}),
        ]);
        assert_eq!((row.units, row.passed_by_second), (1, 0));
    }

    #[test]
    fn a_review_after_the_first_pass_adds_no_round() {
        let row = only(&[passed("1", NOW), failed("1", NOW), passed("1", NOW)]);
        assert_eq!((row.passed_first, row.median_rounds), (1, Some(1.0)));
    }

    #[test]
    fn a_review_that_passed_and_asked_for_a_full_verification_passed() {
        let row = only(&[
            json!({"unit": "1", "from": "review", "to": "verify", "reason": "verify_full", "at": NOW}),
        ]);
        assert_eq!((row.passed_first, row.median_rounds), (1, Some(1.0)));
    }

    #[test]
    fn a_review_that_rewrote_the_build_summary_took_two_rounds() {
        let row = only(&[
            json!({"unit": "1", "state": "review", "round": 2, "summary_fix": "rewritten", "at": NOW}),
            passed("1", NOW),
        ]);
        assert_eq!(
            (row.passed_first, row.passed_by_second, row.median_rounds),
            (0, 1, Some(2.0))
        );
    }

    #[test]
    fn findings_are_in_the_week_of_their_review_and_a_repeated_count_is_left_out() {
        let rows = rows(
            &[
                failed("1", NOW - WEEK),
                with_findings(failed("1", NOW), 2, 1),
                with_findings(passed("1", NOW), 0, 1),
                with_findings(json!({"unit": "1", "waiting": "ship", "at": NOW}), 0, 1),
            ],
            &[],
            NOW,
            8,
        );
        assert_eq!(rows[0].checked, None);
        assert_eq!((rows[1].units, rows[1].median_rounds), (0, None));
        assert_eq!(
            rows[1].checked,
            Some(Checked {
                findings: 4,
                not_confirmed: 2
            })
        );
    }

    #[test]
    fn the_table_shows_a_dash_where_a_week_has_no_data() {
        let rows = rows(
            &[
                failed("1", NOW - WEEK),
                passed("2", NOW - WEEK),
                with_findings(failed("1", NOW), 3, 1),
            ],
            &[],
            NOW,
            8,
        );
        assert_eq!(
            table(&rows),
            "week      units  passed first  passed by second  median rounds  not confirmed  escaped defects\n\
             2026-W44  2      50%           50%               1.5            -              -\n\
             2026-W45  0      -             -                 -              25% (4)        -\n\
             not confirmed: share of the findings raised (their number in brackets), only from reviews that logged their verifiers' counts; one still open in a later review counts again\n\
             escaped defects: those found so far that the units merged in the week introduced\n\
             * a recent week looks better than it is: more of its defects may not have been found yet\n"
        );
    }

    #[test]
    fn a_line_of_json_has_null_where_a_week_has_no_data() {
        assert_eq!(
            only(&[passed("1", NOW)]).to_json(),
            json!({
                "kind": "review_rounds", "period": "2026-W45", "units": 1, "passed_first": 1,
                "passed_by_second": 1, "median_rounds": 1.0, "findings": null,
                "not_confirmed": null, "merged": 0, "escaped": 0, "escaped_per_100": null,
                "escaped_recent": true,
            })
        );
    }

    fn merged(unit: &str, at: i64) -> Value {
        json!({"unit": unit, "change_request": 9, "merged_at": at, "merged_as": unit, "at": at})
    }

    fn defect(origin: Origin, at: i64) -> Defect {
        Defect {
            fixed_by: "90".into(),
            origin,
            at,
        }
    }

    fn by(unit: Option<&str>) -> Origin {
        Origin::Commit {
            commit: "abc".into(),
            made_for: unit.map_or(MadeFor::NoUnit, |u| MadeFor::Unit(u.into())),
        }
    }

    #[test]
    fn a_defect_is_in_the_week_the_unit_that_introduced_it_merged() {
        let log = [
            merged("1", NOW - 5 * WEEK),
            merged("2", NOW - 5 * WEEK),
            merged("3", NOW - 5 * WEEK),
            merged("4", NOW - 5 * WEEK),
            merged("90", NOW),
        ];
        let rows = rows(&log, &[defect(by(Some("1")), NOW)], NOW, 8);
        let cells: Vec<String> = rows.iter().map(COLUMNS[6].cell).collect();
        assert_eq!(
            cells,
            [
                "1 in 4 units (25.0 for each 100)",
                "0 in 1 units (0.0 for each 100) *"
            ]
        );
        let line = rows[0].to_json();
        assert_eq!(line["period"], "2026-W40");
        assert_eq!((&line["merged"], &line["escaped"]), (&json!(4), &json!(1)));
        assert_eq!(line["escaped_per_100"], 25.0);
        assert_eq!(line["escaped_recent"], false);
    }

    #[test]
    fn what_the_rate_leaves_out_is_told_with_each_reason() {
        let older = |unit: &str, at: i64| json!({"unit": unit, "from": "ship", "to": "retrospective", "at": at});
        let log = [
            merged("1", NOW - 20 * WEEK),
            older("2", NOW - WEEK),
            older("3", NOW - 20 * WEEK),
        ];
        let silent = Origin::Commit {
            commit: "abc".into(),
            made_for: MadeFor::NotSaid,
        };
        let defects = [
            defect(by(Some("1")), NOW),
            defect(by(Some("2")), NOW),
            defect(by(Some("3")), NOW),
            defect(by(Some("7")), NOW),
            defect(by(None), NOW),
            defect(silent, NOW),
            defect(Origin::NotKnown, NOW),
            defect(Origin::NotKnown, NOW - 20 * WEEK),
            defect(Origin::NoChange, NOW),
        ];
        // A unit that cannot be told to have no defect is no unit without one.
        assert_eq!(rows(&log, &defects, NOW, 8), []);
        let out = left_out(&log, &defects, NOW, 8);
        assert_eq!(
            out,
            LeftOut {
                units: 1,
                of_such_units: 2,
                not_known: 1,
                no_unit: 2,
                forge_silent: 1,
            }
        );
        assert_eq!(out.note().lines().count(), 5);
        assert!(
            out.note().starts_with(
                "left out of escaped defects: 1 units: the run log does not hold the commit they merged as\n"
            ),
            "{}",
            out.note()
        );
        assert_eq!(left_out(&log[..1], &[], NOW, 8).note(), "");
    }
}
