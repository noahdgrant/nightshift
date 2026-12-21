//! Which unit has taken which area, so that two units about the same thing do not run at once.
//!
//! A unit takes the areas its `area:` labels name when its run first starts, which the run log
//! keeps as `{"unit":..,"areas":[..]}`, and lets go of them when its change merges or it is closed.
//! Areas are looked at and taken under one lock, so two units that start together never both take
//! one.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde_json::{json, Value};

use crate::forge::Unit;
use crate::runlog::RunLog;
use crate::state::State;
use crate::vcs::Vcs;
use crate::{lock, manifest};

/// Every label that names an area starts with this.
const PREFIX: &str = "area:";

/// Held while areas are looked at and taken.
const AREAS_LOCK: &str = "areas.lock";

/// An area a unit waits for, and the unit that has taken it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wait {
    pub unit: u64,
    pub area: String,
}

/// The waits as `ns` prints them, in an event or on a unit.
pub fn waits_json(waits: &[Wait]) -> Value {
    waits
        .iter()
        .map(|w| json!({ "unit": w.unit, "area": w.area }))
        .collect()
}

/// The waits in words, after "for ".
pub fn waits_describe(waits: &[Wait]) -> String {
    let said: Vec<String> = waits
        .iter()
        .map(|w| format!("{}, which #{} has taken", w.area, w.unit))
        .collect();
    said.join(", and ")
}

/// Whether a unit may start although another has taken one of its areas.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sharing {
    Refused,
    Allowed,
}

/// The areas the open units have taken.
#[derive(Default)]
pub struct Taken(Vec<Holding>);

struct Holding {
    unit: u64,
    areas: Vec<String>,
}

impl Taken {
    /// What each of the `open` units has taken, as the run log's `events` say.
    fn of(events: &[Value], open: &[Unit]) -> Taken {
        let mut held = held_find(events);
        Taken(
            open.iter()
                .filter_map(|unit| {
                    Some(Holding {
                        unit: unit.number,
                        areas: match held.remove(&unit.number)? {
                            Held::Recorded(areas) => areas,
                            Held::AsLabeled => areas_of(unit),
                        },
                    })
                })
                .collect(),
        )
    }

    /// The areas `unit` cannot take now, each with a unit that has it. None for a unit that has
    /// taken its own already, whoever else has them.
    pub fn waits_of(&self, unit: &Unit) -> Vec<Wait> {
        if self.0.iter().any(|h| h.unit == unit.number) {
            return Vec::new();
        }
        let wanted = areas_of(unit);
        self.0
            .iter()
            .flat_map(|h| h.areas.iter().map(|area| (h.unit, area)))
            .filter(|(_, area)| wanted.contains(area))
            .map(|(unit, area)| Wait {
                unit,
                area: area.clone(),
            })
            .collect()
    }
}

/// The areas of one repository.
pub struct Areas {
    state_dir: PathBuf,
    log: RunLog,
    /// `[run] one_unit_per_area`. Without it no unit takes an area, and none waits for one.
    one_unit_per_area: bool,
}

impl Areas {
    /// The areas of the repository at `root`. A bad setting is an error.
    pub fn open(vcs: &dyn Vcs, root: &Path) -> Result<Areas> {
        Ok(Areas {
            state_dir: vcs.state_dir_find(root)?,
            log: RunLog::open(vcs, root)?,
            one_unit_per_area: manifest::one_unit_per_area_read(root)?,
        })
    }

    /// The areas of a repository that keeps its `ns` state in `state_dir`.
    #[cfg(test)]
    pub fn at(state_dir: &Path, one_unit_per_area: bool) -> Areas {
        Areas {
            state_dir: state_dir.to_path_buf(),
            log: RunLog::at(state_dir.join("runs.jsonl")),
            one_unit_per_area,
        }
    }

    /// What each of the `open` units has taken.
    pub fn taken(&self, open: &[Unit]) -> Result<Taken> {
        if !self.one_unit_per_area {
            return Ok(Taken::default());
        }
        Ok(Taken::of(&self.log.events()?, open))
    }

    /// Whether `unit` has yet to take its areas before it starts.
    pub fn due(&self, unit: u64) -> Result<bool> {
        Ok(self.one_unit_per_area && !held_find(&self.log.events()?).contains_key(&unit))
    }

    /// Takes the areas of `unit`, one of the `open` units, or changes nothing and returns those it
    /// has to wait for. A unit that has taken them keeps them as they are.
    pub fn take(&self, open: &[Unit], unit: u64, sharing: Sharing) -> Result<Vec<Wait>> {
        let Some(this) = open.iter().find(|u| u.number == unit) else {
            return Ok(Vec::new());
        };
        if !self.one_unit_per_area {
            return Ok(Vec::new());
        }
        let _lock = lock::lock_wait(&self.state_dir, AREAS_LOCK)?;
        let events = self.log.events()?;
        if held_find(&events).contains_key(&unit) {
            return Ok(Vec::new());
        }
        if sharing == Sharing::Refused {
            let waits = Taken::of(&events, open).waits_of(this);
            if !waits.is_empty() {
                return Ok(waits);
            }
        }
        self.log
            .append(&json!({ "unit": unit.to_string(), "areas": areas_of(this) }))?;
        Ok(Vec::new())
    }
}

/// The areas `unit` is labeled with.
fn areas_of(unit: &Unit) -> Vec<String> {
    unit.labels
        .iter()
        .filter(|l| l.starts_with(PREFIX))
        .cloned()
        .collect()
}

/// The areas of a unit whose run has started and whose change has not merged.
enum Held {
    /// Those its start recorded.
    Recorded(Vec<String>),
    /// Those it is labeled with: it started with the rule off, or before `ns` had it.
    AsLabeled,
}

/// The units that have taken their areas, as far as the run log's `events` say. A unit that was
/// closed is still among them, for only the forge knows.
fn held_find(events: &[Value]) -> HashMap<u64, Held> {
    let mut held = HashMap::new();
    for event in events {
        // What a person was told says nothing about where the unit is.
        if event.get("attention").is_some() {
            continue;
        }
        let Some(unit) = event["unit"].as_str().and_then(|u| u.parse().ok()) else {
            continue;
        };
        if let Some(areas) = event["areas"].as_array() {
            let areas = areas.iter().filter_map(|a| a.as_str().map(String::from));
            held.insert(unit, Held::Recorded(areas.collect()));
            continue;
        }
        let state = |key: &str| event[key].as_str().and_then(State::parse);
        let at = state("to").or_else(|| state("state"));
        if event.get("merged").is_some() || matches!(at, Some(State::Retrospective | State::Done)) {
            held.remove(&unit);
        } else if at.is_some_and(before_merge) || state("from").is_some_and(before_merge) {
            held.entry(unit).or_insert(Held::AsLabeled);
        }
    }
    held
}

/// Whether a unit is in `state` only before its change merges. One in `clean_up` or `stuck` may be
/// on either side, as the state it came from says.
fn before_merge(state: State) -> bool {
    match state {
        State::Setup | State::Build | State::Verify | State::Review | State::Ship => true,
        State::Retrospective | State::CleanUp | State::Done | State::Stuck => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(number: u64, labels: &[&str]) -> Unit {
        Unit {
            number,
            title: String::new(),
            body: String::new(),
            labels: labels.iter().map(|l| l.to_string()).collect(),
            milestone: None,
            native_type: None,
            from_team: true,
            url: String::new(),
            closed: false,
        }
    }

    fn wait(unit: u64, area: &str) -> Wait {
        Wait {
            unit,
            area: area.into(),
        }
    }

    fn areas(events: &[Value], one_unit_per_area: bool) -> (tempfile::TempDir, Areas) {
        let tmp = tempfile::tempdir().unwrap();
        let areas = Areas::at(tmp.path(), one_unit_per_area);
        for event in events {
            areas.log.append(event).unwrap();
        }
        (tmp, areas)
    }

    /// What unit 2, of `area:cli`, waits for while unit 1, of the same area, has done `events`.
    fn waits_after(events: &[Value]) -> Vec<Wait> {
        let open = [unit(1, &["area:cli"]), unit(2, &["area:cli"])];
        areas(events, true)
            .1
            .taken(&open)
            .unwrap()
            .waits_of(&open[1])
    }

    fn started() -> Value {
        json!({"unit": "1", "state": "setup"})
    }

    fn moved(from: &str, to: &str) -> Value {
        json!({"unit": "1", "from": from, "to": to})
    }

    #[test]
    fn a_unit_that_never_started_has_taken_nothing() {
        assert_eq!(waits_after(&[]), []);
        assert_eq!(waits_after(&[json!({"unit": "1", "blocked_by": [3]})]), []);
        let place = json!({"unit": "1", "waits_for_place": [9], "ahead": []});
        assert_eq!(waits_after(&[place]), []);
    }

    #[test]
    fn a_unit_keeps_its_areas_whatever_its_state_until_its_change_merges() {
        let left = json!({
            "unit": "1", "from": "ship", "to": "clean_up", "reason": "waiting_for_human"
        });
        for (what, events) in [
            ("in setup, running or dead", vec![started()]),
            ("in build", vec![started(), moved("setup", "build")]),
            ("stuck", vec![started(), moved("build", "stuck")]),
            ("stuck, with no start logged", vec![moved("setup", "stuck")]),
            (
                "stopped",
                vec![
                    started(),
                    moved("setup", "build"),
                    json!({"unit": "1", "stopped": "by_request", "state": "build"}),
                ],
            ),
            (
                "at a gate",
                vec![
                    moved("build", "verify"),
                    json!({"unit": "1", "waiting": "verify"}),
                ],
            ),
            (
                "waiting for a merge",
                vec![
                    left,
                    json!({"unit": "1", "waiting": "merge"}),
                    json!({"unit": "1", "attention": "waiting_for_human", "state": "done"}),
                ],
            ),
            (
                "closed change request, stuck in clean_up",
                vec![
                    moved("ship", "clean_up"),
                    json!({"unit": "1", "state": "clean_up"}),
                    moved("clean_up", "stuck"),
                ],
            ),
        ] {
            assert_eq!(waits_after(&events), [wait(1, "area:cli")], "{what}");
        }
    }

    #[test]
    fn a_unit_lets_go_of_its_areas_when_its_change_merges() {
        let begun = [started(), moved("review", "ship")];
        for (what, after) in [
            ("merged by ns", vec![moved("ship", "retrospective")]),
            (
                "stuck in the retrospective",
                vec![
                    moved("ship", "retrospective"),
                    moved("retrospective", "stuck"),
                ],
            ),
            (
                "stuck in clean_up after it",
                vec![
                    moved("ship", "retrospective"),
                    moved("retrospective", "clean_up"),
                    moved("clean_up", "stuck"),
                ],
            ),
            (
                "found merged by a person",
                vec![moved("ship", "clean_up"), json!({"unit": "1", "merged": 9})],
            ),
            ("done", vec![moved("clean_up", "done")]),
        ] {
            let events = [&begun[..], &after].concat();
            assert_eq!(waits_after(&events), [], "{what}");
        }
    }

    #[test]
    fn a_finished_unit_that_goes_back_to_build_takes_its_areas_again() {
        let events = [started(), moved("clean_up", "done"), moved("done", "build")];
        assert_eq!(waits_after(&events), [wait(1, "area:cli")]);
    }

    #[test]
    fn a_closed_unit_lets_go_of_its_areas() {
        let open = [unit(2, &["area:cli"])];
        let (_tmp, areas) = areas(&[started()], true);
        assert_eq!(areas.taken(&open).unwrap().waits_of(&open[0]), []);
    }

    #[test]
    fn only_a_shared_area_label_makes_a_unit_wait_and_each_is_named() {
        let open = [
            unit(1, &["area:cli", "area:docs", "type:feat"]),
            unit(2, &["type:feat"]),
            unit(3, &["area:web", "type:feat"]),
            unit(4, &["area:docs", "area:cli"]),
        ];
        let (_tmp, areas) = areas(&[started()], true);
        let taken = areas.taken(&open).unwrap();
        assert_eq!(taken.waits_of(&open[1]), []);
        assert_eq!(taken.waits_of(&open[2]), []);
        let waits = taken.waits_of(&open[3]);
        assert_eq!(waits, [wait(1, "area:cli"), wait(1, "area:docs")]);
        assert_eq!(
            waits_describe(&waits),
            "area:cli, which #1 has taken, and area:docs, which #1 has taken"
        );
    }

    #[test]
    fn a_unit_keeps_the_areas_it_started_with_when_its_labels_change() {
        let (_tmp, areas) = areas(&[], true);
        let at_start = [unit(1, &["area:cli"])];
        assert_eq!(areas.take(&at_start, 1, Sharing::Refused).unwrap(), []);
        let open = [
            unit(1, &["area:web"]),
            unit(2, &["area:cli"]),
            unit(3, &["area:web"]),
        ];
        let taken = areas.taken(&open).unwrap();
        assert_eq!(taken.waits_of(&open[1]), [wait(1, "area:cli")]);
        assert_eq!(taken.waits_of(&open[2]), []);
    }

    #[test]
    fn a_unit_takes_its_areas_once_and_one_that_shares_them_takes_none_unless_allowed() {
        let (_tmp, areas) = areas(&[], true);
        let open = [
            unit(1, &["area:cli"]),
            unit(2, &["area:cli"]),
            unit(3, &["area:cli"]),
        ];
        assert!(areas.due(1).unwrap());
        for _ in 0..2 {
            assert_eq!(areas.take(&open, 1, Sharing::Refused).unwrap(), []);
        }
        assert!(!areas.due(1).unwrap());
        assert_eq!(areas.log.events().unwrap().len(), 1);
        let first = [wait(1, "area:cli")];
        assert_eq!(areas.take(&open, 2, Sharing::Refused).unwrap(), first);
        assert!(areas.due(2).unwrap());
        assert_eq!(areas.take(&open, 2, Sharing::Allowed).unwrap(), []);
        // Both have it now, and neither waits for the other.
        assert_eq!(areas.take(&open, 1, Sharing::Refused).unwrap(), []);
        assert_eq!(
            areas.take(&open, 3, Sharing::Refused).unwrap(),
            [wait(1, "area:cli"), wait(2, "area:cli")]
        );
    }

    #[test]
    fn of_two_units_that_start_together_only_one_takes_the_area() {
        let (_tmp, areas) = areas(&[], true);
        let open = [unit(1, &["area:cli"]), unit(2, &["area:cli"])];
        let refused = std::thread::scope(|scope| {
            let runs = [1, 2].map(|n| {
                let (areas, open) = (&areas, &open);
                scope.spawn(move || areas.take(open, n, Sharing::Refused).unwrap())
            });
            runs.map(|r| r.join().unwrap())
        });
        assert_eq!(refused.iter().filter(|w| !w.is_empty()).count(), 1);
    }

    #[test]
    fn with_the_rule_off_nothing_is_taken_or_waited_for() {
        let (_tmp, areas) = areas(&[started()], false);
        let open = [unit(1, &["area:cli"]), unit(2, &["area:cli"])];
        assert_eq!(areas.taken(&open).unwrap().waits_of(&open[1]), []);
        assert!(!areas.due(2).unwrap());
        assert_eq!(areas.take(&open, 2, Sharing::Refused).unwrap(), []);
        assert_eq!(areas.log.events().unwrap().len(), 1);
    }

    #[test]
    fn a_unit_the_forge_does_not_list_takes_nothing() {
        let (_tmp, areas) = areas(&[], true);
        assert_eq!(areas.take(&[], 7, Sharing::Refused).unwrap(), []);
        assert!(areas.log.events().unwrap().is_empty());
    }
}
