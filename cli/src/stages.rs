use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use crate::auto::READY;
use crate::forge::{Closed, EpochSeconds, Filed};
use crate::grades::{grid, week_of, weeks_back};
use crate::numbers::percent;
use crate::runlog::Entry;
use crate::state::State;
use crate::status::{IN_PROGRESS, SPLIT, STUCK, WAIT};

pub enum Intents<'a> {
    Filed(&'a [Filed]),
    Silent,
}

/// With no command that runs the checks, every build goes on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Checks {
    Run,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Intent,
    Spec,
    Plan,
    Build,
}

const STAGES: [Stage; 4] = [Stage::Intent, Stage::Spec, Stage::Plan, Stage::Build];

impl Stage {
    fn name(self) -> &'static str {
        match self {
            Stage::Intent => "intent",
            Stage::Spec => "spec",
            Stage::Plan => "plan",
            Stage::Build => "build",
        }
    }

    fn counts(self) -> &'static str {
        match self {
            Stage::Intent => "went_on",
            Stage::Spec => "changes",
            Stage::Plan => "departed",
            Stage::Build => "passed_first",
        }
    }

    fn header(self) -> &'static str {
        match self {
            Stage::Intent => "intent went on",
            Stage::Spec => "spec changes",
            Stage::Plan => "plan departed from",
            Stage::Build => "build passed first",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Tally {
    units: usize,
    counted: usize,
}

impl Tally {
    fn add(&mut self, counted: usize) {
        self.units = self.units.saturating_add(1);
        self.counted = self.counted.saturating_add(counted);
    }

    fn cell(self, stage: Stage) -> String {
        match stage {
            // One unit's spec can change more than once, so this is no share.
            Stage::Spec => format!("{} in {} units", self.counted, self.units),
            Stage::Intent | Stage::Plan | Stage::Build => {
                format!("{:.0}% ({})", percent(self.counted, self.units), self.units)
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Row {
    period: String,
    stages: BTreeMap<Stage, Tally>,
}

/// `None` while that is open, as for an intent that waits for a person or for an answer.
fn went_on(filed: &Filed) -> Option<bool> {
    match filed.closed {
        Some(Closed::Done) => Some(true),
        Some(Closed::Dismissed) => Some(false),
        None => {
            let on = [READY, WAIT, IN_PROGRESS, STUCK, SPLIT];
            let on = filed.labels.iter().any(|l| on.contains(&l.as_str()));
            on.then_some(true)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FirstChecks {
    Passed,
    Failed,
    /// An older run log does not say.
    NotKnown,
}

fn first_checks(entry: &Entry) -> Option<FirstChecks> {
    if entry.checks_fix.is_there() {
        return Some(FirstChecks::Failed);
    }
    if !entry.is_from(State::Build) {
        return None;
    }
    match entry.reason.as_deref() {
        None | Some("unchanged") => Some(FirstChecks::Passed),
        Some("went_wrong") => match entry.error.as_deref() {
            None => Some(FirstChecks::NotKnown),
            Some(error) if error.contains("the checks failed") => Some(FirstChecks::Failed),
            // The build ended before its checks ran.
            Some(_) => None,
        },
        Some(_) => None,
    }
}

#[derive(Default)]
struct Built {
    /// When the first session read the spec and the plan.
    since: i64,
    spec: Option<String>,
    has_spec: bool,
    has_plan: bool,
    spec_changes: usize,
}

struct Reviewed {
    /// When the first review that says so or not ended.
    first: i64,
    departed: bool,
}

/// An intent is counted in the week it was filed, and a unit in the week its spec was first built
/// from, its first review ended or its checks first ran, whatever happened to it later.
pub fn rows(
    entries: &[Entry],
    intents: &Intents,
    checks: Checks,
    now: i64,
    weeks: u32,
) -> Vec<Row> {
    let mut built: BTreeMap<&str, Built> = BTreeMap::new();
    let mut reviewed: BTreeMap<&str, Reviewed> = BTreeMap::new();
    let mut checked: BTreeMap<&str, (i64, FirstChecks)> = BTreeMap::new();
    for e in entries {
        let (Some(unit), Some(at)) = (e.unit.as_deref(), e.at) else {
            continue;
        };
        if e.records.is_there() {
            let records = e.records.read().cloned().unwrap_or_default();
            let spec = records.spec.and_then(|spec| spec.fingerprint);
            let first = !built.contains_key(unit);
            let unit = built.entry(unit).or_insert(Built {
                since: at,
                ..Built::default()
            });
            unit.has_spec |= spec.is_some();
            unit.has_plan |= records.plan.is_some();
            unit.spec_changes = unit
                .spec_changes
                .saturating_add(usize::from(!first && spec != unit.spec));
            unit.spec = spec;
        }
        if let Some(departed) = e.departed {
            let unit = reviewed.entry(unit).or_insert(Reviewed {
                first: at,
                departed: false,
            });
            unit.departed |= departed;
        }
        if let Some(first) = first_checks(e) {
            checked.entry(unit).or_insert((at, first));
        }
    }
    let mut tallies: BTreeMap<(String, Stage), Tally> = BTreeMap::new();
    let mut count = |at: i64, stage: Stage, counted: usize| {
        if let Some(week) = week_of(at) {
            tallies.entry((week, stage)).or_default().add(counted);
        }
    };
    if let Intents::Filed(filed) = intents {
        // Only the team's units are worked, so another's says nothing of the stage.
        for intent in filed.iter().filter(|f| f.from_team) {
            if let Some(on) = went_on(intent) {
                count(intent.at, Stage::Intent, usize::from(on));
            }
        }
    }
    for unit in built.values().filter(|u| u.has_spec) {
        count(unit.since, Stage::Spec, unit.spec_changes);
    }
    for (name, unit) in &reviewed {
        // A review may say that nothing departs from a plan that is not there.
        if built.get(name).is_some_and(|b| b.has_plan) {
            count(unit.first, Stage::Plan, usize::from(unit.departed));
        }
    }
    if checks == Checks::Run {
        for (at, first) in checked.into_values() {
            match first {
                FirstChecks::Passed => count(at, Stage::Build, 1),
                FirstChecks::Failed => count(at, Stage::Build, 0),
                FirstChecks::NotKnown => {}
            }
        }
    }
    weeks_back(now, weeks)
        .into_iter()
        .filter_map(|period| {
            let stages: BTreeMap<Stage, Tally> = STAGES
                .into_iter()
                .filter_map(|s| Some((s, *tallies.get(&(period.clone(), s))?)))
                .collect();
            (!stages.is_empty()).then_some(Row { period, stages })
        })
        .collect()
}

const NOTE: &str =
    "in brackets: the units a share is of; few of them say little\n\
     intent went on: of the units filed in the week that were settled, those not closed as not planned\n\
     spec changes: how often a spec changed after its unit's first build began\n\
     plan departed from: units whose review found that the change departs from the plan\n\
     build passed first: units whose checks passed the first time they ran after a build\n\
     review: see the escaped defects under Review rounds\n";

pub fn table(rows: &[Row]) -> String {
    let header = std::iter::once("week".to_string())
        .chain(STAGES.iter().map(|s| s.header().to_string()))
        .collect();
    let body = rows.iter().map(|row| {
        let cell = |s: &Stage| row.stages.get(s).map_or("-".to_string(), |t| t.cell(*s));
        std::iter::once(row.period.clone())
            .chain(STAGES.iter().map(cell))
            .collect()
    });
    grid(std::iter::once(header).chain(body).collect()) + NOTE
}

impl Row {
    pub fn to_json(&self) -> Vec<Value> {
        self.stages
            .iter()
            .map(|(stage, tally)| {
                json!({
                    "kind": "stage",
                    "stage": stage.name(),
                    "period": self.period,
                    "units": tally.units,
                    stage.counts(): tally.counted,
                })
            })
            .collect()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Approved {
    /// `spec` or `plan`.
    pub record: &'static str,
    pub at: EpochSeconds,
    pub seconds: i64,
}

/// The wait for a plan starts no earlier than the approval of its spec.
pub fn approvals(entries: &[Entry]) -> Vec<Approved> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for e in entries {
        let (Some(unit), Some(records)) = (e.unit.as_deref(), e.records.read()) else {
            continue;
        };
        let (spec, plan) = (records.spec.as_ref(), records.plan.as_ref());
        let spec_approved = spec.and_then(|spec| spec.approved);
        for (name, record, not_before) in [
            ("spec", spec, i64::MIN),
            ("plan", plan, spec_approved.unwrap_or(i64::MIN)),
        ] {
            let (Some(written), Some(at)) = (
                record.and_then(|r| r.written),
                record.and_then(|r| r.approved),
            ) else {
                continue;
            };
            let from = written.max(not_before);
            // A text put back to what was approved before has waited for nobody.
            if at >= from && seen.insert((unit, name, at)) {
                out.push(Approved {
                    record: name,
                    at,
                    seconds: at.saturating_sub(from),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loose::lines;

    // Friday 2026-11-06, in ISO week 45.
    const NOW: i64 = 1_794_000_000;
    const WEEK: i64 = 7 * 86_400;

    fn at(unit: &str, at: i64, mut event: Value) -> Value {
        event["unit"] = unit.into();
        event["at"] = at.into();
        event
    }

    fn records(unit: &str, when: i64, spec: Option<&str>, plan: Option<&str>) -> Value {
        let of = |text: Option<&str>| text.map(|f| json!({"fingerprint": f}));
        at(
            unit,
            when,
            json!({"records": {"spec": of(spec), "plan": of(plan)}}),
        )
    }

    fn rows(events: &[Value], intents: &Intents, checks: Checks, now: i64, weeks: u32) -> Vec<Row> {
        super::rows(&lines(events), intents, checks, now, weeks)
    }

    fn cells(events: &[Value], intents: &Intents) -> Vec<Vec<String>> {
        table(&rows(events, intents, Checks::Run, NOW, 2))
            .lines()
            .skip(1)
            .take_while(|l| l.starts_with("2026"))
            .map(|l| l.split("  ").map(str::trim).map(String::from).collect())
            .map(|l: Vec<String>| l.into_iter().filter(|c| !c.is_empty()).collect())
            .collect()
    }

    fn filed(at: i64, labels: &[&str], closed: Option<Closed>) -> Filed {
        Filed {
            at,
            from_team: true,
            labels: labels.iter().map(ToString::to_string).collect(),
            closed,
        }
    }

    #[test]
    fn an_intent_went_on_unless_it_was_dismissed_and_an_open_question_is_not_counted() {
        let outsider = Filed {
            from_team: false,
            ..filed(NOW, &[], Some(Closed::Dismissed))
        };
        let intents = [
            filed(NOW, &[], Some(Closed::Done)),
            filed(NOW, &["type:fix", "status:in-progress"], None),
            filed(NOW, &["status:ready-for-agent"], None),
            filed(NOW, &["status:wontfix"], Some(Closed::Dismissed)),
            filed(NOW, &["status:needs-triage"], None),
            filed(NOW, &["status:waiting-for-human"], None),
            filed(NOW - WEEK, &[], Some(Closed::Dismissed)),
            filed(NOW - 9 * WEEK, &[], Some(Closed::Done)),
            outsider,
        ];
        assert_eq!(
            cells(&[], &Intents::Filed(&intents)),
            [
                ["2026-W44", "0% (1)", "-", "-", "-"],
                ["2026-W45", "75% (4)", "-", "-", "-"],
            ]
        );
        assert_eq!(cells(&[], &Intents::Silent), Vec::<Vec<String>>::new());
    }

    #[test]
    fn a_spec_is_counted_each_time_it_changes_after_the_first_build_began() {
        let events = [
            records("1", NOW - WEEK, Some("a"), None),
            records("1", NOW, Some("a"), Some("p")),
            records("1", NOW, Some("b"), Some("p")),
            records("1", NOW, Some("a"), Some("p")),
            records("2", NOW - WEEK, Some("a"), None),
            records("3", NOW, None, None),
            records("3", NOW, Some("a"), None),
            records("4", NOW, None, None),
        ];
        assert_eq!(
            cells(&events, &Intents::Silent),
            [
                ["2026-W44", "-", "2 in 2 units", "-", "-"],
                ["2026-W45", "-", "1 in 1 units", "-", "-"],
            ]
        );
    }

    #[test]
    fn a_change_departed_when_any_review_of_a_unit_with_a_plan_found_it() {
        let review = |unit, departed| at(unit, NOW, json!({"judged": "c", "departed": departed}));
        let events = [
            records("1", NOW, None, Some("p")),
            review("1", true),
            review("1", false),
            records("2", NOW, None, Some("p")),
            review("2", false),
            records("3", NOW, None, None),
            review("3", false),
            records("4", NOW, None, Some("p")),
            at("4", NOW, json!({"judged": "c"})),
        ];
        assert_eq!(
            cells(&events, &Intents::Silent),
            [["2026-W45", "-", "-", "50% (2)", "-"]]
        );
    }

    #[test]
    fn a_build_passed_first_when_its_first_checks_did() {
        let to = |unit, reason: Option<&str>, error: Option<&str>| {
            let mut e = json!({"from": "build", "to": "review"});
            if let Some(reason) = reason {
                e["reason"] = reason.into();
            }
            if let Some(error) = error {
                e["error"] = error.into();
            }
            at(unit, NOW, e)
        };
        let events = [
            to("1", None, None),
            // Sent back by a review: only the first checks count.
            at("1", NOW, json!({"state": "build", "checks_fix": "resumed"})),
            at("2", NOW, json!({"state": "build", "checks_fix": "resumed"})),
            to("2", None, None),
            // The harness failed before the checks ran, and then they passed.
            to("3", Some("went_wrong"), Some("the harness did not finish")),
            to("3", None, None),
            to("4", Some("went_wrong"), Some("the checks failed")),
            // An older log says that it went wrong and not why.
            to("5", Some("went_wrong"), None),
            to("5", None, None),
            at("6", NOW, json!({"from": "setup", "to": "build"})),
        ];
        assert_eq!(
            cells(&events, &Intents::Silent),
            [["2026-W45", "-", "-", "-", "50% (4)"]]
        );
        let none = rows(&events, &Intents::Silent, Checks::Missing, NOW, 2);
        assert_eq!(none, []);
    }

    #[test]
    fn json_has_a_line_for_each_stage_with_a_number() {
        let events = [records("1", NOW, Some("a"), None)];
        let intents = [filed(NOW, &[], Some(Closed::Done))];
        let rows = rows(&events, &Intents::Filed(&intents), Checks::Run, NOW, 1);
        assert_eq!(
            rows[0].to_json(),
            [
                json!({"kind": "stage", "stage": "intent", "period": "2026-W45", "units": 1, "went_on": 1}),
                json!({"kind": "stage", "stage": "spec", "period": "2026-W45", "units": 1, "changes": 0}),
            ]
        );
    }

    #[test]
    fn a_wait_runs_from_the_last_change_of_the_text_to_its_approval_once_for_each() {
        let entry = |spec: Value, plan: Value| {
            at("1", NOW, json!({"records": {"spec": spec, "plan": plan}}))
        };
        let spec = json!({"fingerprint": "a", "written": 100, "approved": 160});
        let events = [
            entry(spec.clone(), Value::Null),
            // The plan was there before the spec was approved.
            entry(
                spec.clone(),
                json!({"fingerprint": "p", "written": 110, "approved": 200}),
            ),
            // A plan that waited for no person, and a spec put back to the text approved before.
            entry(
                json!({"fingerprint": "a", "written": 300, "approved": 161}),
                json!({"fingerprint": "q", "written": 310, "approved": null}),
            ),
        ];
        let wait = |record, at, seconds| Approved {
            record,
            at,
            seconds,
        };
        assert_eq!(
            approvals(&lines(&events)),
            [wait("spec", 160, 60), wait("plan", 200, 40)]
        );
    }
}
