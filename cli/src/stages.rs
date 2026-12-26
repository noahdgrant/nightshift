//! One number for each stage by week, so that the one that costs the most rework shows. Verify and
//! review have theirs in [`review_rounds`](crate::review_rounds): the escaped defects.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use crate::auto::READY;
use crate::forge::{Closed, Filed};
use crate::grades::{grid, week_of, weeks_back};
use crate::status::{IN_PROGRESS, SPLIT, STUCK, WAIT};

/// What the forge says of the units filed in the weeks shown.
pub enum Intents<'a> {
    Filed(&'a [Filed]),
    /// It did not say.
    Silent,
}

/// Whether the repository names a command that runs its checks. Without one every build goes on.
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

    /// What of the stage's units is counted, as the JSON lines name it.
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

/// The units one stage's number is of, and what was counted among them.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Tally {
    units: usize,
    counted: usize,
}

impl Tally {
    fn add(&mut self, counted: usize) {
        self.units += 1;
        self.counted += counted;
    }

    fn cell(self, stage: Stage) -> String {
        match stage {
            // One unit's spec can change more than once, so this is no share.
            Stage::Spec => format!("{} in {} units", self.counted, self.units),
            Stage::Intent | Stage::Plan | Stage::Build => format!(
                "{:.0}% ({})",
                100.0 * self.counted as f64 / self.units as f64,
                self.units
            ),
        }
    }
}

/// One ISO week's numbers. A stage with no unit in the week has none.
#[derive(Debug, PartialEq, Eq)]
pub struct Row {
    period: String,
    stages: BTreeMap<Stage, Tally>,
}

/// Whether the intent `filed` went on to be specified, planned or built. `None` while that is open,
/// as for one that waits for a person or for an answer.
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

/// How the first checks of a unit's build came out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FirstChecks {
    Passed,
    Failed,
    /// An older run log does not say.
    NotKnown,
}

/// What `event`, one of the unit's, says of the first checks of its build; `None` when nothing.
fn first_checks(event: &Value) -> Option<FirstChecks> {
    if event.get("checks_fix").is_some() {
        return Some(FirstChecks::Failed);
    }
    if event["from"] != "build" {
        return None;
    }
    match event["reason"].as_str() {
        None | Some("unchanged") => Some(FirstChecks::Passed),
        Some("went_wrong") => match event["error"].as_str() {
            None => Some(FirstChecks::NotKnown),
            Some(error) if error.contains("the checks failed") => Some(FirstChecks::Failed),
            // The build ended before its checks ran.
            Some(_) => None,
        },
        Some(_) => None,
    }
}

/// What the run log says of one unit's spec and plan.
#[derive(Default)]
struct Built {
    /// When the first session read them.
    since: i64,
    spec: Option<String>,
    has_spec: bool,
    has_plan: bool,
    spec_changes: usize,
}

/// Whether the reviews of a unit found that its change departs from its plan.
struct Reviewed {
    /// When the first review that says so or not ended.
    first: i64,
    departed: bool,
}

/// The numbers of the last `weeks` weeks up to `now`, from the run log's `events` and what the forge
/// says of the `intents`. An intent is counted in the week it was filed, and a unit in the week its
/// spec was first built from, its first review ended or its checks first ran, whatever happened to
/// it later. A week with no number has no row.
pub fn rows(events: &[Value], intents: &Intents, checks: Checks, now: i64, weeks: u32) -> Vec<Row> {
    let mut built: BTreeMap<&str, Built> = BTreeMap::new();
    let mut reviewed: BTreeMap<&str, Reviewed> = BTreeMap::new();
    let mut checked: BTreeMap<&str, (i64, FirstChecks)> = BTreeMap::new();
    for e in events {
        let (Some(unit), Some(at)) = (e["unit"].as_str(), e["at"].as_i64()) else {
            continue;
        };
        if let Some(records) = e.get("records") {
            let spec = records["spec"]["fingerprint"].as_str().map(String::from);
            let first = !built.contains_key(unit);
            let unit = built.entry(unit).or_insert(Built {
                since: at,
                ..Built::default()
            });
            unit.has_spec |= spec.is_some();
            unit.has_plan |= records["plan"].is_object();
            unit.spec_changes += usize::from(!first && spec != unit.spec);
            unit.spec = spec;
        }
        if let Some(departed) = e["departed"].as_bool() {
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

/// What the table cannot say in a header.
const NOTE: &str =
    "in brackets: the units a share is of; few of them say little\n\
     intent went on: of the units filed in the week that were settled, those not closed as not planned\n\
     spec changes: how often a spec changed after its unit's first build began\n\
     plan departed from: units whose review found that the change departs from the plan\n\
     build passed first: units whose checks passed the first time they ran after a build\n\
     verify and review: see the escaped defects under Review rounds\n";

/// `rows` as a plain-text table with a note under it.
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
    /// One value for each stage that has a number.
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

/// How long a spec or a plan waited for a person's approval.
#[derive(Debug, PartialEq, Eq)]
pub struct Approved {
    /// `spec` or `plan`.
    pub record: &'static str,
    /// When the approval came, in seconds since the epoch.
    pub at: i64,
    pub seconds: i64,
}

/// The waits for the approval of the specs and the plans that the run log's `events` name: from the
/// last change of the text to its approval, and for a plan no earlier than the approval of its spec.
/// One approval counts once, however many sessions read the text.
pub fn approvals(events: &[Value]) -> Vec<Approved> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for e in events {
        let Some(unit) = e["unit"].as_str() else {
            continue;
        };
        let (spec, plan) = (&e["records"]["spec"], &e["records"]["plan"]);
        for (name, record, not_before) in [
            ("spec", spec, i64::MIN),
            ("plan", plan, spec["approved"].as_i64().unwrap_or(i64::MIN)),
        ] {
            let (Some(written), Some(at)) =
                (record["written"].as_i64(), record["approved"].as_i64())
            else {
                continue;
            };
            let from = written.max(not_before);
            // A text put back to what was approved before has waited for nobody.
            if at >= from && seen.insert((unit, name, at)) {
                out.push(Approved {
                    record: name,
                    at,
                    seconds: at - from,
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
            labels: labels.iter().map(|l| l.to_string()).collect(),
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
            // Written once the build had begun without one.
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
            // No plan, and one whose review does not say.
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
            let mut e = json!({"from": "build", "to": "verify"});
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
            // Not built yet.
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
            approvals(&events),
            [wait("spec", 160, 60), wait("plan", 200, 40)]
        );
    }
}
