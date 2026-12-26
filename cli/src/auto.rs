//! What `ns runner start` decides from the units a repository has open: which to triage and which to run,
//! in what order. Pure: it reads units and changes nothing.

use std::collections::HashMap;

use crate::areas::{self, Taken};
use crate::filter::Filter;
use crate::forge::Unit;
use crate::harness::{self, Halt};

/// A unit that is ready for the agent.
pub const READY: &str = "status:ready-for-agent";
/// A unit nobody has looked at since it was filed.
pub const NEEDS_TRIAGE: &str = "status:needs-triage";
/// Every state label starts with this.
pub const STATE_PREFIX: &str = "status:";
/// Priority labels, highest first.
pub const PRIORITIES: [&str; 4] = [
    "priority:critical",
    "priority:high",
    "priority:medium",
    "priority:low",
];

/// The units in a row whose harness session failed, and how many of them stop the night.
pub struct Streak {
    /// `None` never stops.
    limit: Option<usize>,
    units: Vec<u64>,
    /// Why the night stopped when no session could run, such as on a usage limit it could not wait
    /// out. Not a failure of any unit.
    halt: Option<Halt>,
}

impl Streak {
    /// A streak that stops at `limit` units. `0` turns it off.
    pub fn new(limit: usize) -> Streak {
        Streak {
            limit: (limit > 0).then_some(limit),
            units: Vec::new(),
            halt: None,
        }
    }

    /// Notes that unit `unit` ended with `error`. A halt stops the night without adding to
    /// the streak or ending it; anything else is `record`ed, with `session_failed` as given.
    pub fn error_record(&mut self, unit: u64, error: &anyhow::Error, session_failed: bool) {
        if self.reached() {
            return;
        }
        match harness::halt_of(error) {
            Some(halt) => self.halt = Some(halt),
            None => self.record(unit, session_failed),
        }
    }

    /// Why the night stopped because no session could run, if it did.
    pub fn halt(&self) -> Option<&Halt> {
        self.halt.as_ref()
    }

    /// Notes how unit `unit` ended: a failed session adds to the streak, anything else ends it. A
    /// streak that was reached stays as it is, so a unit that still ran then starts no other.
    pub fn record(&mut self, unit: u64, session_failed: bool) {
        if self.reached() {
            return;
        }
        if session_failed {
            self.units.push(unit);
        } else {
            self.units.clear();
        }
    }

    /// Whether no more units should be started: enough in a row failed, or a halt stopped the
    /// night.
    pub fn reached(&self) -> bool {
        self.halt.is_some() || self.limit.is_some_and(|n| self.units.len() >= n)
    }

    /// The units in the streak, in the order they failed.
    pub fn units(&self) -> &[u64] {
        &self.units
    }
}

pub struct Plan<'a> {
    /// Ready units to run, first to run first.
    pub queue: Vec<&'a Unit>,
    /// Units to triage, first to triage first.
    pub triage: Vec<&'a Unit>,
    /// Units that need a reproduction, first to troubleshoot first.
    pub repro: Vec<&'a Unit>,
    /// Ready units that wait for areas other units have taken, first to run first.
    pub passed_over: Vec<(&'a Unit, Vec<areas::Wait>)>,
    /// Units left out for any other reason, and why.
    pub skipped: Vec<(&'a Unit, String)>,
}

/// Sorts `open` units into the queue, the triage list and the skipped. `native` holds, by unit, the
/// open units the forge itself says block it. A unit outside `filter` is skipped, and still blocks
/// the units it blocks. `taken` is what the open units have taken of the areas.
pub fn plan<'a>(
    open: &'a [Unit],
    native: &HashMap<u64, Vec<u64>>,
    filter: &Filter,
    taken: &Taken,
) -> Plan<'a> {
    let mut plan = Plan {
        queue: Vec::new(),
        triage: Vec::new(),
        repro: Vec::new(),
        passed_over: Vec::new(),
        skipped: Vec::new(),
    };
    for unit in open {
        if !unit.from_team {
            plan.skipped
                .push((unit, "its author is not on the team".into()));
            continue;
        }
        let blockers: Vec<String> = blockers_of(unit, open, native)
            .into_iter()
            .map(|n| format!("#{n}"))
            .collect();
        let has = |label: &str| unit.labels.iter().any(|l| l == label);
        let untriaged =
            has(NEEDS_TRIAGE) || !unit.labels.iter().any(|l| l.starts_with(STATE_PREFIX));
        let miss = if has(READY) || has(crate::status::NEEDS_REPRO) {
            filter.miss(unit)
        } else if untriaged {
            filter.triage_miss(unit)
        } else {
            continue;
        };
        if let Some(why) = miss {
            plan.skipped.push((unit, why));
        } else if has(READY) {
            let waits = taken.waits_of(unit);
            if !blockers.is_empty() {
                plan.skipped
                    .push((unit, format!("blocked by {}", blockers.join(", "))));
            } else if !waits.is_empty() {
                plan.passed_over.push((unit, waits));
            } else {
                plan.queue.push(unit);
            }
        } else if has(crate::status::NEEDS_REPRO) {
            plan.repro.push(unit);
        } else {
            plan.triage.push(unit);
        }
    }
    plan.queue.sort_by_key(|u| order(u));
    plan.triage.sort_by_key(|u| order(u));
    plan.repro.sort_by_key(|u| order(u));
    plan.passed_over.sort_by_key(|(u, _)| order(u));
    plan
}

impl Plan<'_> {
    /// Takes each unit that `why` gives a reason for out of the queue, and skips it for that.
    pub fn queue_hold(&mut self, why: impl Fn(&Unit) -> Option<String>) {
        for unit in std::mem::take(&mut self.queue) {
            match why(unit) {
                Some(why) => self.skipped.push((unit, why)),
                None => self.queue.push(unit),
            }
        }
    }
}

/// Highest priority first, then lowest number. A unit with no priority goes last.
pub fn order(unit: &Unit) -> (usize, u64) {
    let rank = PRIORITIES
        .iter()
        .position(|p| unit.labels.iter().any(|l| l == p))
        .unwrap_or(PRIORITIES.len());
    (rank, unit.number)
}

/// The open units that block `unit`: those its `Blocked by:` line names, those another line of its
/// body names as `blocked by #n` and those in `native`, each once.
pub fn blockers_of(unit: &Unit, open: &[Unit], native: &HashMap<u64, Vec<u64>>) -> Vec<u64> {
    let mut found: Vec<u64> = Vec::new();
    let from_text = blockers(&unit.body)
        .into_iter()
        .filter(|n| open.iter().any(|u| u.number == *n));
    let from_forge = native.get(&unit.number).into_iter().flatten().copied();
    for n in from_text
        .chain(blockers_undocumented(unit, open))
        .chain(from_forge)
    {
        if !found.contains(&n) {
            found.push(n);
        }
    }
    found
}

/// The open units a line of `unit`'s body names as `blocked by #a, #b`, in any case and with or
/// without the colon, that the documented first line (see `blockers`) does not name. A line that
/// does not start with the words, a quoted line, a fenced code block and an inline code span name
/// none.
pub fn blockers_undocumented(unit: &Unit, open: &[Unit]) -> Vec<u64> {
    let documented = blockers(&unit.body);
    let mut found: Vec<u64> = Vec::new();
    let mut fenced = false;
    for line in unit.body.lines().map(str::trim) {
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        for n in blocked_by_line(line) {
            let open_other = n != unit.number && open.iter().any(|u| u.number == n);
            if open_other && !documented.contains(&n) && !found.contains(&n) {
                found.push(n);
            }
        }
    }
    found
}

/// The numbers a line names after `blocked by`, when it starts with those words once the
/// markdown around them (a bullet, bold) is stripped. A quoted line names none: it is a report, and
/// may be an outsider's words. Reading stops at the first word that is not `#n`, `and` or `&`.
pub fn blocked_by_line(line: &str) -> Vec<u64> {
    const WORDS: &str = "blocked by";
    let decoration = |c: char| matches!(c, '-' | '*' | '_') || c.is_whitespace();
    let line = line.trim_start_matches(decoration);
    let Some(head) = line.get(..WORDS.len()) else {
        return Vec::new();
    };
    if !head.eq_ignore_ascii_case(WORDS) {
        return Vec::new();
    }
    let rest = line[WORDS.len()..].trim_start_matches(|c: char| decoration(c) || c == ':');
    let mut numbers = Vec::new();
    for word in rest.split(|c: char| c.is_whitespace() || c == ',') {
        let word = word.trim_end_matches(['.', ';', '*', '_']);
        if word.is_empty() || word == "and" || word == "&" {
            continue;
        }
        match word.strip_prefix('#').and_then(|n| n.parse().ok()) {
            Some(n) => numbers.push(n),
            None => break,
        }
    }
    numbers
}

/// The units named by a `Blocked by: #a, #b` line, which is the first line of the body, or the
/// first after a line that starts with 🤖.
fn blockers(body: &str) -> Vec<u64> {
    let mut lines = body.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = match lines.next() {
        Some(l) if l.starts_with('🤖') => lines.next(),
        other => other,
    };
    let Some(list) = first.and_then(|l| l.strip_prefix("Blocked by:")) else {
        return Vec::new();
    };
    list.split(',')
        .filter_map(|n| n.trim().strip_prefix('#')?.parse().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_streak_is_reached_at_its_limit_and_a_success_ends_it() {
        let mut streak = Streak::new(2);
        streak.record(1, true);
        assert!(!streak.reached());
        streak.record(2, false);
        streak.record(3, true);
        assert!(!streak.reached());
        streak.record(4, true);
        assert!(streak.reached());
        assert_eq!(streak.units(), [3, 4]);
    }

    #[test]
    fn a_usage_limit_stops_the_night_without_touching_the_streak() {
        let mut streak = Streak::new(2);
        streak.record(1, true);
        let limit = anyhow::Error::new(crate::harness::UsageLimit { resets: None });
        streak.error_record(2, &limit, true);
        assert!(streak.reached());
        assert_eq!(streak.units(), [1]);
        assert_eq!(
            streak.halt().map(|halt| halt.reason.as_str()),
            Some("the harness usage limit is reached and it does not say when it resets")
        );
        let mut other = Streak::new(2);
        other.error_record(3, &anyhow::anyhow!("boom"), true);
        assert!(!other.reached());
        assert_eq!(other.units(), [3]);
    }

    #[test]
    fn a_streak_with_a_limit_of_zero_is_never_reached() {
        let mut streak = Streak::new(0);
        for unit in 1..=5 {
            streak.record(unit, true);
        }
        assert!(!streak.reached());
    }

    fn unit(number: u64, labels: &[&str], body: &str, from_team: bool) -> Unit {
        Unit {
            number,
            title: format!("unit {number}"),
            body: body.into(),
            labels: labels.iter().map(|l| l.to_string()).collect(),
            milestone: None,
            native_type: None,
            from_team,
            url: String::new(),
            closed: false,
        }
    }

    fn numbers(units: &[&Unit]) -> Vec<u64> {
        units.iter().map(|u| u.number).collect()
    }

    #[test]
    fn the_queue_runs_the_highest_priority_first_then_the_oldest() {
        let open = [
            unit(4, &[READY], "", true),
            unit(3, &[READY, "priority:low"], "", true),
            unit(9, &[READY, "priority:high"], "", true),
            unit(2, &[READY, "priority:high"], "", true),
        ];
        assert_eq!(
            numbers(
                &plan(
                    &open,
                    &HashMap::new(),
                    &Filter::default(),
                    &Taken::default()
                )
                .queue
            ),
            [2, 9, 3, 4]
        );
    }

    #[test]
    fn only_the_teams_units_are_worked() {
        let open = [unit(1, &[READY], "", false), unit(2, &[], "", false)];
        let plan = plan(
            &open,
            &HashMap::new(),
            &Filter::default(),
            &Taken::default(),
        );
        assert!(plan.queue.is_empty() && plan.triage.is_empty());
        assert_eq!(plan.skipped.len(), 2);
    }

    #[test]
    fn a_unit_with_an_open_blocker_waits_and_one_with_a_closed_blocker_runs() {
        let open = [
            unit(1, &[READY], "Blocked by: #2, #7", true),
            unit(2, &["status:needs-define"], "", true),
            unit(
                3,
                &[READY],
                "🤖 *Posted by an AI agent.*\n\nBlocked by: #7",
                true,
            ),
            unit(4, &[READY], "Blocked by: #2", true),
        ];
        let plan = plan(
            &open,
            &HashMap::new(),
            &Filter::default(),
            &Taken::default(),
        );
        assert_eq!(numbers(&plan.queue), [3]);
        let why: Vec<_> = plan
            .skipped
            .iter()
            .map(|(u, w)| (u.number, w.as_str()))
            .collect();
        assert_eq!(why, [(1, "blocked by #2"), (4, "blocked by #2")]);
    }

    #[test]
    fn a_ready_unit_waits_for_an_area_another_unit_has_taken_and_stays_out_of_the_queue() {
        let tmp = tempfile::tempdir().unwrap();
        let areas = areas::Areas::at(tmp.path(), true);
        let open = [
            unit(1, &["status:stuck", "area:cli"], "", true),
            unit(2, &[READY, "area:cli"], "", true),
            unit(3, &[READY, "area:web"], "", true),
            unit(4, &[READY, "area:cli", "priority:high"], "", true),
            unit(5, &[READY, "area:cli"], "Blocked by: #3", true),
            unit(6, &[READY], "", true),
            unit(7, &[READY, "area:web"], "", true),
        ];
        areas.take(&open, 1, areas::Sharing::Refused).unwrap();
        let taken = areas.taken(&open).unwrap();
        let plan = plan(&open, &HashMap::new(), &Filter::default(), &taken);
        // Nothing has taken the area units 3 and 7 share, so both are still to run.
        assert_eq!(numbers(&plan.queue), [3, 6, 7]);
        let waits = [areas::Wait {
            unit: 1,
            area: "area:cli".into(),
        }];
        let passed_over: Vec<_> = plan
            .passed_over
            .iter()
            .map(|(u, w)| (u.number, w.as_slice()))
            .collect();
        assert_eq!(passed_over, [(4, &waits[..]), (2, &waits[..])]);
        assert_eq!(plan.skipped.len(), 1);
        assert_eq!(plan.skipped[0].1, "blocked by #3");
    }

    #[test]
    fn a_blocker_named_outside_the_documented_form_still_blocks() {
        let open = [
            unit(1, &[READY], "Add a thing.\n\nBlocked by #5", true),
            unit(2, &[READY], "Add a thing.\n\n- blocked by: #5, #6\n", true),
            unit(
                3,
                &[READY],
                "Add a thing.\n\n**BLOCKED BY** #5 and #6.",
                true,
            ),
            unit(4, &[READY], "Blocked by: #5\n\nblocked by #5", true),
            unit(5, &["status:needs-define"], "", true),
            unit(6, &["status:needs-define"], "", true),
        ];
        let said = |n: u64| blockers_undocumented(&open[n as usize - 1], &open);
        assert_eq!(said(1), [5]);
        assert_eq!(said(2), [5, 6]);
        assert_eq!(said(3), [5, 6]);
        assert_eq!(
            said(4),
            Vec::<u64>::new(),
            "the first line already names #5"
        );
        let plan = plan(
            &open,
            &HashMap::new(),
            &Filter::default(),
            &Taken::default(),
        );
        assert!(plan.queue.is_empty());
        let why: Vec<_> = plan
            .skipped
            .iter()
            .map(|(u, w)| (u.number, w.as_str()))
            .collect();
        assert_eq!(
            why,
            [
                (1, "blocked by #5"),
                (2, "blocked by #5, #6"),
                (3, "blocked by #5, #6"),
                (4, "blocked by #5")
            ]
        );
    }

    #[test]
    fn an_unrelated_mention_of_blocked_by_blocks_nothing() {
        let body = "Add a thing. It is not blocked by #5.\n\nnot blocked by #5\n\
                    Whether it is blocked by #5 is unknown.\n\
                    Use `blocked by #5` in the text.\n\
                    ```\nBlocked by #5\n```\n\
                    > Blocked by #5\n>     blocked by #5\n- > blocked by #5\n\
                    Blocked by #99, which is closed.\nBlocked by the parser.\nBlocked by #1 (itself)";
        let open = [
            unit(1, &[READY], body, true),
            unit(5, &["status:needs-define"], "", true),
        ];
        assert!(blockers_undocumented(&open[0], &open).is_empty());
        assert_eq!(
            numbers(
                &plan(
                    &open,
                    &HashMap::new(),
                    &Filter::default(),
                    &Taken::default()
                )
                .queue
            ),
            [1]
        );
    }

    #[test]
    fn a_unit_the_forge_says_is_blocked_waits_and_both_sources_name_a_blocker_once() {
        let open = [
            unit(1, &[READY], "", true),
            unit(2, &[READY], "Blocked by: #5", true),
            unit(3, &[READY], "Blocked by: #4", true),
            unit(4, &["status:needs-define"], "", true),
            unit(5, &["status:needs-define"], "", true),
            unit(6, &[READY], "", true),
        ];
        // The forge lists only open blockers: unit 6 has none, and 1's are #5 alone.
        let native = HashMap::from([(1, vec![5]), (2, vec![5]), (3, vec![9])]);
        let plan = plan(&open, &native, &Filter::default(), &Taken::default());
        assert_eq!(numbers(&plan.queue), [6]);
        let why: Vec<_> = plan
            .skipped
            .iter()
            .map(|(u, w)| (u.number, w.as_str()))
            .collect();
        assert_eq!(
            why,
            [
                (1, "blocked by #5"),
                (2, "blocked by #5"),
                (3, "blocked by #4, #9")
            ]
        );
    }

    #[test]
    fn units_that_need_a_reproduction_are_listed_to_troubleshoot() {
        let open = [
            unit(2, &[crate::status::NEEDS_REPRO], "", true),
            unit(1, &[crate::status::NEEDS_REPRO, "priority:high"], "", true),
            unit(3, &[crate::status::NEEDS_REPRO], "", false),
        ];
        let plan = plan(
            &open,
            &HashMap::new(),
            &Filter::default(),
            &Taken::default(),
        );
        assert_eq!(numbers(&plan.repro), [1, 2]);
        assert!(plan.queue.is_empty() && plan.triage.is_empty());
    }

    #[test]
    fn units_nobody_has_triaged_are_triaged_and_those_in_another_state_are_left_alone() {
        let open = [
            unit(1, &[], "", true),
            unit(2, &[NEEDS_TRIAGE], "", true),
            unit(3, &["status:needs-info"], "", true),
            unit(4, &["status:in-progress"], "", true),
            unit(5, &["priority:high"], "", true),
            unit(6, &[crate::status::WAIT], "", true),
        ];
        assert_eq!(
            numbers(
                &plan(
                    &open,
                    &HashMap::new(),
                    &Filter::default(),
                    &Taken::default()
                )
                .triage
            ),
            [5, 1, 2]
        );
    }

    #[test]
    fn a_unit_on_hold_is_neither_built_nor_triaged() {
        let open = [
            unit(1, &[READY], "", true),
            unit(2, &[crate::status::WAIT, "priority:critical"], "", true),
        ];
        let plan = plan(
            &open,
            &HashMap::new(),
            &Filter::default(),
            &Taken::default(),
        );
        assert_eq!(numbers(&plan.queue), [1]);
        assert!(plan.triage.is_empty() && plan.repro.is_empty() && plan.skipped.is_empty());
    }
}
