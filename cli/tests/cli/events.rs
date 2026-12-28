//! `docs/EVENTS.md` is the contract of the JSON `ns` prints. These tests drive the commands through
//! the fakes of `run.rs` and `auto.rs`, and fail when the output and the document disagree in
//! either direction: a line or field the document does not list, or one it lists that no scenario
//! printed.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::approval::waiting_shown;
use crate::areas::refused_and_passed_over;
use crate::auto::{
    auto, auto_by, auto_env, dry_run, events as auto_events, three_units_on_a_broken_harness, unit,
    units_then_idle,
};
use crate::code_scan;
use crate::common::Repo;
use crate::log::{kept, log};
use crate::night::{in_half_a_day, two_units, unclaimed_night};
use crate::places::{
    night_waited_for_a_place, night_waited_for_disk, waited_for_disk, waited_for_place,
};
use crate::rebase::{base_rechecked, base_refused, resumed_on_a_moved_base};
use crate::reservation::waited;
use crate::reviewed::moved_before_ship;
use crate::run::{
    codeowners_set, finished_then, forge_mark, gate_on_heartbeat, lines, open_behind,
    out_of_rounds, outstanding, run, run_args, run_with, set_manifest,
    stuck_unproven_then_answered, stuck_with_person_opened_change_request, tools, BuildCommits, Ci,
    Fakes, FAIL, OPEN_BLOCKER,
};
use crate::session::offered;
use crate::signal::every_result;
use crate::status::described;
use crate::stop::{runner_stopped_now, stopped_in_build};
use crate::two_approvals;
use crate::wait::{stuck, wait};

/// A line `ns` printed, and the command that printed it.
type Seen = (&'static str, Value);

/// What the document says of one event: each field and the JSON types it may have.
#[derive(Default)]
struct Documented {
    fields: BTreeMap<String, BTreeSet<String>>,
}

/// The events of `docs/EVENTS.md`: a `###` heading names an event, `ns unit run: move` for example, and
/// the table under it has one row for each field: `| `field` | type | meaning |`, the type being
/// JSON types joined by ` or `.
fn document_parse(text: &str) -> BTreeMap<String, Documented> {
    let mut events: BTreeMap<String, Documented> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        if let Some(title) = line.strip_prefix("### ") {
            let name = title.replace('`', "").trim().to_string();
            events.entry(name.clone()).or_default();
            current = Some(name);
        } else if line.starts_with('#') {
            current = None;
        } else if let (Some(name), Some(row)) = (&current, line.strip_prefix('|')) {
            let cells: Vec<&str> = row.split('|').map(str::trim).collect();
            let Some(field) = cells.first().and_then(|c| c.strip_prefix('`')) else {
                continue;
            };
            let types = cells.get(1).copied().unwrap_or_default();
            events.get_mut(name).unwrap().fields.insert(
                field.trim_end_matches('`').to_string(),
                types
                    .replace('`', "")
                    .split(" or ")
                    .map(str::to_string)
                    .collect(),
            );
        }
    }
    events
}

/// The event of the document that a printed line is. `None` for a line that is none of them.
fn event_of(command: &str, line: &Value) -> Option<String> {
    let has = |key: &str| line.get(key).is_some();
    let name = match command {
        "auto" if has("queue") => "plan",
        "auto" if has("ok") => "unit",
        "auto" if has("signal") => "signal",
        "auto" | "scan" if has("scan") => "scan",
        "scan" if has("withheld") => "withheld",
        "auto" if has("idle") => "idle",
        "auto" if has("stopped") && !has("unit") => "stopped",
        "retro" if has("retrospective") => "retrospective",
        "run" | "auto" | "retro" => match () {
            _ if has("blocked_by") => "blocked_by",
            _ if has("waits_for_approval") => "waits_for_approval",
            _ if has("waits_for_areas") => "waits_for_areas",
            _ if has("took_over") => "took_over",
            _ if has("merged") => "merged",
            _ if has("after_merge") => "after_merge",
            _ if has("comments_since_stuck") => "comments_since_stuck",
            _ if has("decided") => "decided",
            _ if has("waiting") => "waiting",
            _ if has("unreviewed") => "unreviewed",
            _ if has("not_merged") => "not_merged",
            _ if has("waits_for") => "waits_for",
            _ if has("waits_for_place") => "waits_for_place",
            _ if has("waits_for_disk") => "waits_for_disk",
            _ if has("rerun") => "rerun",
            _ if has("rebase") => "rebase",
            _ if has("base_refused") => "base_refused",
            _ if has("base_rechecked") => "base_rechecked",
            _ if has("stopped") => return Some("ns unit run: stopped".to_string()),
            _ if has("offer") => "offer",
            _ if line["session"] == "start" => "session start",
            _ if line["session"] == "end" => "session end",
            _ if has("heartbeat") => "heartbeat",
            _ if has("from") => "move",
            _ if has("state") => "state",
            _ => return None,
        },
        "log" if has("kind") => "message",
        "wait" if line["move"] == "night_ended" => "night_ended",
        "wait" if line["move"] == "offer" => "offer",
        "session_list" | "session_show" if has("offer") => "offer",
        "wait" if has("move") => "unit",
        "stop" | "runner_stop" if has("pid") => "stop",
        "unit_list" | "attention" | "unit_show" if has("title") => "unit",
        "signal" if has("signal") => "signal",
        _ => return None,
    };
    let owner = match (command, name) {
        ("log", _) => "ns unit log --json",
        (_, "signal") => "ns signal run",
        (_, "scan") => "ns scan run",
        (_, "withheld") => "ns scan list",
        ("auto", "plan" | "unit" | "stopped" | "idle") => "ns runner start",
        ("retro", "retrospective") => "ns unit grade",
        ("wait", _) => "ns unit wait",
        ("stop", _) => "ns unit stop",
        ("runner_stop", _) => "ns runner stop",
        ("session_list" | "session_show", _) => "ns session list",
        ("unit_list", _) => "ns unit list",
        ("attention", _) => "ns unit list --attention --json",
        ("unit_show", _) => "ns unit show",
        _ => "ns unit run",
    };
    Some(format!("{owner}: {name}"))
}

fn type_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// What is wrong between the document and the lines `ns` printed, one sentence each. Empty when
/// the document lists exactly what was printed.
fn problems(document: &str, seen: &[Seen]) -> Vec<String> {
    let documented = document_parse(document);
    let mut problems = Vec::new();
    // A script matches a unit across commands, so it is one type on every event.
    for (name, event) in &documented {
        if let Some(types) = event.fields.get("unit") {
            if types.iter().ne(["number"].iter()) {
                problems.push(format!(
                    "{name}: unit must be a number, the document says {types:?}"
                ));
            }
        }
    }
    let mut printed: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (command, line) in seen {
        let Some(name) = event_of(command, line) else {
            problems.push(format!("no event of the document is this line: {line}"));
            continue;
        };
        let Some(event) = documented.get(&name) else {
            problems.push(format!("the document has no event {name}"));
            continue;
        };
        let fields = printed.entry(name.clone()).or_default();
        for (key, value) in line.as_object().into_iter().flatten() {
            fields.insert(key.clone());
            match event.fields.get(key) {
                None => problems.push(format!("{name} printed {key}, which the document lacks")),
                Some(types) if !types.contains(type_of(value)) => problems.push(format!(
                    "{name}: {key} is a {}, the document says {types:?}",
                    type_of(value)
                )),
                Some(_) => {}
            }
        }
    }
    for (name, event) in &documented {
        match printed.get(name) {
            None => problems.push(format!("{name} is documented and was never printed")),
            Some(fields) => {
                for field in event.fields.keys().filter(|f| !fields.contains(*f)) {
                    problems.push(format!(
                        "{name}: {field} is documented and was never printed"
                    ));
                }
            }
        }
    }
    problems.sort();
    problems.dedup();
    problems
}

fn tagged(command: &'static str, out: &[u8]) -> Vec<Seen> {
    lines(out).into_iter().map(|l| (command, l)).collect()
}

fn run_out(command: &'static str, out: assert_cmd::assert::Assert) -> Vec<Seen> {
    tagged(command, &out.get_output().stdout)
}

fn auto_seen(out: &assert_cmd::assert::Assert) -> Vec<Seen> {
    auto_events(out).into_iter().map(|l| ("auto", l)).collect()
}

/// `ns unit run` through a unit: its states, moves with a model, a failed state, then the gates.
fn run_scenarios() -> Vec<Vec<Seen>> {
    let mut all = Vec::new();
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    all.push(run_out("run", run(&repo, &path)));
    // A build session held until a heartbeat is printed.
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    gate_on_heartbeat(&repo);
    all.push(run_out(
        "run",
        run_with(&repo, &path, &["--heartbeat-seconds", "1"]),
    ));
    let repo = Repo::new();
    let failing = Fakes {
        verdict: FAIL,
        first_verdict: FAIL,
        ..Fakes::passing()
    };
    all.push(run_out(
        "run",
        run_with(&repo, &tools(&repo, &failing), &[]),
    ));
    // Stopped at a gate.
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    all.push(run_out(
        "run",
        run_args(
            &repo,
            &path,
            &["unit", "run", "5", "--ci-poll-seconds", "0"],
        ),
    ));
    // Each run goes one state further: the gates after build and review.
    for _ in 0..2 {
        all.push(run_out(
            "run",
            run_args(
                &repo,
                &path,
                &["unit", "run", "5", "--ci-poll-seconds", "0"],
            ),
        ));
    }
    all.push(run_out("run", moved_before_ship()));
    // A requirement only the merge can show: listed at the gate after the review, and checked once
    // the change has merged, where it fails and a unit is filed.
    let repo = Repo::new();
    let fakes = outstanding("OUTSTANDING: R2 FAILED nothing listed");
    let path = tools(&repo, &fakes);
    for _ in 0..3 {
        all.push(run_out(
            "run",
            run_args(
                &repo,
                &path,
                &["unit", "run", "5", "--ci-poll-seconds", "0"],
            ),
        ));
    }
    let repo = Repo::new();
    codeowners_set(&repo, "/.github/ @owner\n");
    all.push(run_out(
        "run",
        run_with(&repo, &tools(&repo, &fakes), &["--merge"]),
    ));
    // A requirement that depends on a later change request is left unchecked, with its section.
    let repo = Repo::new();
    codeowners_set(&repo, "/.github/ @owner\n");
    let unchecked = outstanding("OUTSTANDING: R2 UNCHECKED the next change request restores them");
    all.push(run_out(
        "run",
        run_with(&repo, &tools(&repo, &unchecked), &["--merge"]),
    ));
    // Taken over once a person has opened the change request; and once it has merged.
    let repo = Repo::new();
    codeowners_set(&repo, "/.github/ @owner\n");
    let path = stuck_with_person_opened_change_request(&repo);
    all.push(run_out("run", run_with(&repo, &path, &["--merge"])));
    let repo = Repo::new();
    let path = stuck_with_person_opened_change_request(&repo);
    forge_mark(&repo, "merged", "");
    all.push(run_out("run", run(&repo, &path)));
    // Resumed after the team answered a unit stuck unproven.
    let repo = Repo::new();
    let path = stuck_unproven_then_answered(&repo);
    all.push(run_out("run", run(&repo, &path)));
    // A person decides on the findings a review left open after its last round: back to `build`
    // with a note, and closed.
    let repo = Repo::new();
    let path = out_of_rounds(&repo);
    all.push(run_out(
        "run",
        run_with(&repo, &path, &["--decide", "build", "--note", "leave it"]),
    ));
    let repo = Repo::new();
    let path = out_of_rounds(&repo);
    all.push(run_out(
        "run",
        run_with(&repo, &path, &["--decide", "close"]),
    ));
    // Resumed on a base branch that moved.
    for out in resumed_on_a_moved_base() {
        all.push(tagged("run", &out));
    }
    // A build that moved the unit's recorded base.
    all.push(tagged("run", &base_refused()));
    // A base refused, pushed, and refused again.
    all.extend(base_rechecked().iter().map(|out| tagged("run", out)));
    // Blocked by an open unit.
    let repo = Repo::new();
    let blocked = Fakes {
        blocked_by: Some(OPEN_BLOCKER),
        ..Fakes::passing()
    };
    all.push(run_out(
        "run",
        run_with(&repo, &tools(&repo, &blocked), &[]),
    ));
    // A unit that nothing says may skip its spec, run by hand and passed over by a night.
    let uncleared = Fakes {
        cleared: false,
        ..Fakes::passing()
    };
    let repo = Repo::new();
    all.push(run_out("run", run(&repo, &tools(&repo, &uncleared))));
    all.push(auto_seen(&auto(&Repo::new(), &uncleared, &[])));
    // A usage limit stops the run.
    let repo = Repo::new();
    let limited = Fakes {
        build_commits: BuildCommits::TwoResumeLimited,
        ..Fakes::passing()
    };
    all.push(run_out("run", run(&repo, &tools(&repo, &limited))));
    // Checks that fail once and pass when run again.
    let repo = Repo::new();
    let flaky = Fakes {
        ci: Ci::FlakyOnce,
        ..Fakes::passing()
    };
    all.push(run_out("run", run(&repo, &tools(&repo, &flaky))));
    // A change a person must merge.
    let repo = Repo::new();
    codeowners_set(&repo, "*.txt @owner\n");
    all.push(run_out(
        "run",
        run_with(&repo, &tools(&repo, &Fakes::passing()), &["--merge"]),
    ));
    // A finished unit whose change request is open: current, refreshed, and sent back with the evidence.
    let repo = Repo::new();
    let path = finished_then(&repo, "opened");
    all.push(run_out("run", run(&repo, &path)));
    // A finished unit whose change request a person merged since: it is graded, then cleaned up.
    let repo = Repo::new();
    let path = finished_then(&repo, "merged");
    all.push(run_out("run", run(&repo, &path)));
    let repo = Repo::new();
    let (path, _) = open_behind(&repo, "other.txt");
    all.push(run_out("run", run(&repo, &path)));
    let repo = Repo::new();
    let (path, _) = open_behind(&repo, "thing.txt");
    all.push(run_out("run", run(&repo, &path)));
    all
}

/// `ns runner start`: a dry run, a night that runs a unit, one that stops on a harness that went wrong,
/// one that stops on a usage limit, and one that stops at its time.
fn auto_scenarios() -> Vec<Vec<Seen>> {
    let mut all = Vec::new();
    let plan = dry_run(
        &[
            unit(1, &["status:ready-for-agent"], "OWNER"),
            unit(2, &[], "OWNER"),
            unit(3, &["status:ready-for-agent"], "NONE"),
        ]
        .join(","),
    );
    all.push(vec![("auto", plan)]);
    let repo = Repo::new();
    all.push(auto_seen(&auto(&repo, &Fakes::passing(), &["--merge"])));
    all.push(wait_out(&repo, "night_ended"));
    let repo = Repo::new();
    all.push(auto_seen(
        &auto(&repo, &three_units_on_a_broken_harness(), &[]).failure(),
    ));
    let repo = Repo::new();
    let limited = Fakes {
        build_commits: BuildCommits::LimitedFarAhead,
        ..Fakes::passing()
    };
    all.push(auto_seen(
        &auto_by(
            &repo,
            &limited,
            &["--until", &in_half_a_day()],
            Some(std::time::Duration::from_secs(120)),
        )
        .success(),
    ));
    all.push(until_stop());
    // A night that runs a signal first.
    let repo = Repo::new();
    set_manifest(&repo, "[signals]\nok = \"true\"\n");
    all.push(auto_seen(&auto(&repo, &Fakes::passing(), &[]).success()));
    all.extend(every_result().into_iter().map(|out| run_out("signal", out)));
    all.extend(
        code_scan::every_result()
            .into_iter()
            .map(|out| run_out("scan", out)),
    );
    let repo = Repo::new();
    all.push(auto_seen(&units_then_idle(&repo).success()));
    // A supervised night whose first offer no one claims before its time to stop.
    let repo = Repo::new();
    let path = tools(&repo, &two_units());
    let out = unclaimed_night(&repo, &path);
    all.push(
        lines(&out.stdout)
            .into_iter()
            .map(|l| ("auto", l))
            .collect(),
    );
    all
}

/// A night whose time to stop comes while it runs. Each read of the clock by `ns` is an hour
/// later than the last, so a deadline three and a half hours ahead passes after the first unit.
fn until_stop() -> Vec<Seen> {
    let deadline = (chrono::Local::now() + chrono::Duration::minutes(210)).format("%H:%M");
    let repo = Repo::new();
    let fakes = Fakes {
        labels_follow_edits: false,
        units: &[1, 2, 3, 4, 5, 6],
        ..Fakes::passing()
    };
    let out = auto_env(
        &repo,
        &fakes,
        &["--until", &deadline.to_string()],
        &[("NS_CLOCK_TICK_SECONDS", "3600")],
    );
    auto_seen(&out)
}

/// `ns unit grade` on a unit a person merged: graded, then already graded.
fn retro_scenario() -> Vec<Seen> {
    let repo = Repo::new();
    let path = finished_then(&repo, "merged");
    let mut seen = run_out(
        "retro",
        run_args(&repo, &path, &["unit", "grade", "5"]).success(),
    );
    seen.extend(run_out(
        "retro",
        run_args(&repo, &path, &["unit", "grade", "5"]).success(),
    ));
    seen
}

/// What `ns unit wait` prints of the first `mv` in the run log so far.
fn wait_out(repo: &Repo, mv: &str) -> Vec<Seen> {
    let args = ["--since", "0", "--timeout", "0", "--on", mv];
    run_out("wait", wait(repo, &args).success())
}

/// `ns unit wait` on a unit that got stuck.
fn wait_scenario() -> Vec<Seen> {
    let repo = Repo::new();
    stuck(&repo);
    wait_out(&repo, "stuck")
}

/// A unit that waits in `ship` for one that merges next, and what `ns unit wait` prints of it.
fn waits_for_scenario() -> Vec<Seen> {
    let (run, told) = waited();
    let mut seen = tagged("run", &run);
    seen.extend(tagged("wait", &told));
    seen
}

/// `ns unit stop` on a unit whose build session hangs, and what its run prints.
fn stop_scenario() -> Vec<Seen> {
    let (run, stop) = stopped_in_build();
    let mut seen = tagged("run", &run);
    seen.extend(tagged("stop", &stop));
    seen
}

/// `ns runner stop --now` on a night whose unit's build session hangs, and what the night prints.
fn runner_stop_scenario() -> Vec<Seen> {
    let (night, stop) = runner_stopped_now();
    let mut seen = tagged("auto", &night);
    seen.extend(tagged("runner_stop", &stop));
    seen
}

/// A supervised run up to its first offer, with what `ns unit wait`, `ns session list`,
/// `ns session show`, `ns unit list` and `ns unit show` print of the offer.
fn supervised_scenario() -> Vec<Seen> {
    let offered = offered();
    let mut seen: Vec<Seen> = offered.run.into_iter().map(|l| ("run", l)).collect();
    seen.extend(tagged("wait", &offered.wait));
    seen.extend(tagged("session_list", &offered.list));
    seen.extend(tagged("session_show", &offered.show));
    for list in lines(&offered.unit_list) {
        let units = list["units"].as_array().unwrap().clone();
        seen.extend(units.into_iter().map(|unit| ("unit_list", unit)));
    }
    seen.extend(tagged("unit_show", &offered.unit_show));
    seen
}

/// Units as `ns unit list`, its `--attention --json` and `ns unit show` describe them.
fn described_scenario() -> Vec<Seen> {
    let described = described();
    let list = described.list.into_iter().map(|l| ("unit_list", l));
    let attention = described.attention.into_iter().map(|l| ("attention", l));
    let show = described.show.into_iter().chain([waiting_shown()]);
    list.chain(attention)
        .chain(show.map(|l| ("unit_show", l)))
        .collect()
}

/// Units and nights that wait to start, for a place and for free disk space.
fn waits_to_start_scenario() -> Vec<Seen> {
    let runs = [waited_for_place(), waited_for_disk()].concat();
    let nights = [night_waited_for_a_place(), night_waited_for_disk()].concat();
    let runs = runs.into_iter().map(|l| ("run", l));
    runs.chain(nights.into_iter().map(|l| ("auto", l)))
        .collect()
}

/// A unit that shares an area with one that has taken it, run by hand and passed over by a night.
fn areas_scenario() -> Vec<Seen> {
    let (run, night) = refused_and_passed_over();
    let run = run.into_iter().map(|l| ("run", l));
    run.chain(night.into_iter().map(|l| ("auto", l))).collect()
}

/// `ns unit log --json` on a unit with three sessions.
fn log_scenario() -> Vec<Seen> {
    let out = log(&kept(), &["5", "--json"]).success();
    tagged("log", &out.get_output().stdout)
}

fn everything_printed() -> Vec<Seen> {
    std::thread::scope(|scope| {
        let runs = scope.spawn(run_scenarios);
        let autos = scope.spawn(auto_scenarios);
        let mut all: Vec<Seen> = runs.join().unwrap().into_iter().flatten().collect();
        all.extend(autos.join().unwrap().into_iter().flatten());
        all.extend(log_scenario());
        all.extend(retro_scenario());
        all.extend(wait_scenario());
        all.extend(waits_for_scenario());
        all.extend(stop_scenario());
        all.extend(runner_stop_scenario());
        all.extend(supervised_scenario());
        all.extend(waits_to_start_scenario());
        all.extend(areas_scenario());
        all.extend(described_scenario());
        all.extend(tagged("run", &two_approvals::waited()));
        all
    })
}

const DOCUMENT: &str = include_str!("../../../docs/EVENTS.md");

#[test]
fn the_document_lists_exactly_what_ns_prints() {
    let seen = everything_printed();
    let problems = problems(DOCUMENT, &seen);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

const SAMPLE: &str = "\
### ns unit run: state\n\n| Field | Type | Meaning |\n|---|---|---|\n| `unit` | number | the unit |\n| `state` | string | the state |\n";

fn sample() -> Vec<Seen> {
    vec![("run", serde_json::json!({"unit": 5, "state": "build"}))]
}

#[test]
fn the_checker_accepts_a_document_that_lists_what_was_printed() {
    assert_eq!(problems(SAMPLE, &sample()), Vec::<String>::new());
}

#[test]
fn the_checker_fails_when_a_printed_field_is_dropped_from_the_document() {
    let without = SAMPLE.replace("| `state` | string | the state |\n", "");
    assert_eq!(
        problems(&without, &sample()),
        ["ns unit run: state printed state, which the document lacks"]
    );
}

#[test]
fn the_checker_fails_when_a_printed_event_is_not_in_the_document() {
    let seen = vec![("run", serde_json::json!({"unit": 5, "waiting": "build"}))];
    assert_eq!(
        problems(SAMPLE, &seen),
        [
            "ns unit run: state is documented and was never printed".to_string(),
            "the document has no event ns unit run: waiting".to_string(),
        ]
    );
}

#[test]
fn the_checker_fails_when_a_documented_field_or_event_is_never_printed() {
    let more = format!("{SAMPLE}| `extra` | string | never printed |\n\n### ns unit run: waiting\n\n| `unit` | number | x |\n");
    assert_eq!(
        problems(&more, &sample()),
        [
            "ns unit run: state: extra is documented and was never printed".to_string(),
            "ns unit run: waiting is documented and was never printed".to_string(),
        ]
    );
}

#[test]
fn the_checker_fails_when_a_field_has_a_type_the_document_does_not_list() {
    let seen = vec![("run", serde_json::json!({"unit": "5", "state": "build"}))];
    let got = problems(SAMPLE, &seen);
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(
        got[0].starts_with("ns unit run: state: unit is a string"),
        "{got:?}"
    );
}

#[test]
fn the_checker_fails_when_the_document_gives_unit_a_type_other_than_number() {
    let split = SAMPLE.replace("| `unit` | number |", "| `unit` | string |");
    let seen = vec![("run", serde_json::json!({"unit": "5", "state": "build"}))];
    assert_eq!(
        problems(&split, &seen),
        ["ns unit run: state: unit must be a number, the document says {\"string\"}"]
    );
}
