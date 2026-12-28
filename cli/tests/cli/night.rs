//! `ns runner start --supervised`, driven by a fake supervisor that runs each offer with the fake
//! `claude` of `run.rs`.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::Child;

use serde_json::{json, Value};

use crate::auto::{auto, events};
use crate::common::Repo;
use crate::run::{
    after_merge_results, approve, approved_merges, codeowners_set, gh_log, lines, outstanding,
    run_with, tools, Fakes,
};
use crate::session::{ns, ns_out, offer_run};

/// The fakes of a night of units 5 and 6, which stay ready however `ns` labels them.
pub fn two_units() -> Fakes {
    Fakes {
        labels_follow_edits: false,
        units: &[5, 6],
        ..Fakes::passing()
    }
}

/// Starts `ns runner start --supervised` with `extra` arguments in the background.
fn night_spawn(repo: &Repo, path: &str, extra: &[&str]) -> Child {
    let mut args = vec![
        "runner",
        "start",
        "--supervised",
        "--ci-poll-seconds",
        "0",
        "--max-attempts",
        "2",
    ];
    args.extend(extra);
    ns(repo, path, &args).spawn().unwrap()
}

/// A time of day `minutes` from now, for `--until`.
pub fn in_minutes(minutes: i64) -> String {
    (chrono::Local::now() + chrono::Duration::minutes(minutes))
        .format("%H:%M")
        .to_string()
}

/// A time of day for an `--until` that no test reaches: as far from passed as from a day away.
pub fn in_half_a_day() -> String {
    in_minutes(720)
}

/// The file that says how far ahead of the real time `ns` reads the clock, for
/// `NS_CLOCK_AHEAD_FILE`. Until [`day_pass`] the clock is the real one.
pub fn clock_file(repo: &Repo) -> PathBuf {
    repo.path.parent().unwrap().join("clock-ahead")
}

/// Moves the clock of an `ns` started with [`clock_file`] a day on, past any `--until`.
pub fn day_pass(repo: &Repo) {
    std::fs::write(clock_file(repo), "86400").unwrap();
}

/// Sets the clock of an `ns` started with [`clock_file`] to noon, so that the date stays the same
/// from one command to the next.
pub fn noon_set(repo: &Repo) {
    let now = chrono::Local::now().naive_local();
    let noon = now.date().and_hms_opt(12, 0, 0).unwrap();
    std::fs::write(clock_file(repo), (noon - now).num_seconds().to_string()).unwrap();
}

/// What the night wrote for a person to read in the morning.
pub fn night_summary(repo: &Repo) -> String {
    let file = std::fs::read_dir(repo.path.join(".git/ns"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("night-")
        })
        .unwrap();
    std::fs::read_to_string(file).unwrap()
}

/// The ids of the offers that a supervisor could still claim or end.
fn offers_left(repo: &Repo, path: &str) -> Vec<Value> {
    lines(&ns_out(repo, path, &["session", "list"]).stdout)
}

/// Reads the night's lines until one `found` takes, and returns it with every line read.
fn night_until(
    out: &mut BufReader<std::process::ChildStdout>,
    seen: &mut Vec<Value>,
    found: impl Fn(&Value) -> bool,
) -> Value {
    loop {
        let mut line = String::new();
        assert!(out.read_line(&mut line).unwrap() > 0, "ended: {seen:?}");
        let line: Value = serde_json::from_str(&line).unwrap();
        seen.push(line.clone());
        if found(&line) {
            return line;
        }
    }
}

/// Reads the night's lines until it ends, running each offer it makes, running each offer it makes, and returns every line and
/// whether the night succeeded.
fn night_supervise(repo: &Repo, path: &str, mut night: Child) -> (Vec<Value>, bool) {
    let mut seen = Vec::new();
    for line in BufReader::new(night.stdout.take().unwrap()).lines() {
        let line: Value = serde_json::from_str(&line.unwrap()).unwrap();
        if let Some(id) = line["offer"].as_str() {
            offer_run(repo, path, id, Some("sub-model"));
        }
        seen.push(line);
    }
    (seen, night.wait().unwrap().success())
}

#[test]
fn a_supervised_night_runs_two_units_through_offers_and_starts_no_harness() {
    let repo = Repo::new();
    codeowners_set(&repo, "*\n");
    let path = tools(&repo, &two_units());
    let night = night_spawn(&repo, &path, &["--merge"]);
    let (seen, ok) = night_supervise(&repo, &path, night);
    assert!(ok, "{seen:?}");
    let ended: Vec<_> = seen.iter().filter(|l| l.get("ok").is_some()).collect();
    assert_eq!(ended.len(), 2, "{seen:?}");
    assert_eq!(
        (ended[0]["unit"].as_u64(), ended[0]["ok"].as_bool()),
        (Some(5), Some(true))
    );
    assert_eq!(
        (ended[1]["unit"].as_u64(), ended[1]["ok"].as_bool()),
        (Some(6), Some(true))
    );
    let offers: Vec<&str> = seen.iter().filter_map(|l| l["offer"].as_str()).collect();
    assert_eq!(offers.first(), Some(&"5-build-1"));
    assert!(offers.contains(&"6-build-1"), "{offers:?}");
    // Every session ran in the fake supervisor, none under `ns`: `claude` was never given `-p`.
    let calls =
        std::fs::read_to_string(repo.path.parent().unwrap().join("bin/claude.calls")).unwrap();
    assert!(!calls.contains("-p"), "{calls}");
}

#[test]
fn a_usage_limit_that_resets_after_until_ends_the_night_and_removes_the_offer() {
    let repo = Repo::new();
    let path = tools(&repo, &two_units());
    let mut night = night_spawn(&repo, &path, &["--until", &in_minutes(120)]);
    let mut out = BufReader::new(night.stdout.take().unwrap());
    let mut seen = Vec::new();
    let offer = night_until(&mut out, &mut seen, |l| l.get("offer").is_some());
    let id = offer["offer"].as_str().unwrap();
    assert!(ns_out(&repo, &path, &["session", "start", id])
        .status
        .success());
    // The reset is a day away, which is after any time `--until` can name.
    let resets = (chrono::Local::now() + chrono::Duration::hours(30)).to_rfc3339();
    let stopped = ns_out(
        &repo,
        &path,
        &["session", "stop", id, "--usage-limit", "--resets", &resets],
    );
    assert!(stopped.status.success(), "{stopped:?}");
    let stop = night_until(&mut out, &mut seen, |l| {
        l["stopped"] == "usage_limit" && l.get("unit").is_none()
    });
    assert!(
        stop["reason"].as_str().unwrap().contains("resets at"),
        "{stop}"
    );
    assert!(night.wait().unwrap().success());
    // The unit keeps its state and no attempt was spent; unit 6 was not started.
    assert!(
        seen.iter()
            .all(|l| l.get("attempt").is_none() && l["unit"] != 6),
        "{seen:?}"
    );
    assert!(offers_left(&repo, &path).is_empty());
    let summary = night_summary(&repo);
    assert!(
        summary.contains(
            "Stopped early: stopped: unit 5 is left as it was; run it again after the limit resets"
        ),
        "{summary}"
    );
}

/// Runs a night under `--supervised` that no supervisor serves, until its time to stop comes.
pub fn unclaimed_night(repo: &Repo, path: &str) -> std::process::Output {
    // Each read of the clock by `ns` is an hour later than the last, so a time 14 hours and a half
    // away passes while the first offer waits, and not before the night starts its first unit.
    let mut night = ns(
        repo,
        path,
        &[
            "runner",
            "start",
            "--supervised",
            "--ci-poll-seconds",
            "0",
            "--max-attempts",
            "2",
            "--until",
            &in_minutes(870),
        ],
    );
    night
        .env("NS_CLOCK_TICK_SECONDS", "3600")
        .spawn()
        .unwrap()
        .wait_with_output()
        .unwrap()
}

#[test]
fn an_offer_no_one_claims_by_until_is_removed_and_the_night_names_it() {
    let repo = Repo::new();
    let path = tools(&repo, &two_units());
    let out = unclaimed_night(&repo, &path);
    assert!(out.status.success(), "{out:?}");
    let seen = lines(&out.stdout);
    assert!(
        seen.contains(&json!({"unit": 5, "offer": "5-build-1", "state": "build"})),
        "{seen:?}"
    );
    assert!(
        seen.contains(&json!({"unit": 5, "stopped": "until", "offer": "5-build-1"})),
        "{seen:?}"
    );
    assert_eq!(
        seen.last().unwrap(),
        &json!({"stopped": "until", "offer": "5-build-1"})
    );
    // The unit was not run to the end, nor was the next one started, nor was the streak touched.
    assert!(
        seen.iter()
            .all(|l| l["unit"] != 6 && l["stopped"] != "went_wrong"),
        "{seen:?}"
    );
    assert!(offers_left(&repo, &path).is_empty());
    let summary = night_summary(&repo);
    assert!(
        summary.contains("its offer 5-build-1 was never claimed before `--until`"),
        "{summary}"
    );
}

/// Stops a night whose first offer `before` was done to, with `stop`, and checks that the night
/// ended on the runner's stop, no offer is left and the first offer can be neither started nor
/// ended. Returns what the night printed.
fn stopped_while_offered(
    stop: &[&str],
    before: &dyn Fn(&Repo, &str, &str),
    first_runs: bool,
) -> Vec<Value> {
    let repo = Repo::new();
    let path = tools(&repo, &two_units());
    let mut night = night_spawn(&repo, &path, &["--harness-timeout-seconds", "600"]);
    let mut out = BufReader::new(night.stdout.take().unwrap());
    let mut seen = Vec::new();
    let offer = night_until(&mut out, &mut seen, |l| l.get("offer").is_some());
    let first = offer["offer"].as_str().unwrap().to_string();
    before(&repo, &path, &first);
    let mut args = vec!["runner", "stop"];
    args.extend(stop);
    let asked = ns_out(&repo, &path, &args);
    assert!(asked.status.success(), "{asked:?}");
    // A stop that waits for the unit leaves the offer for the supervisor to run.
    if first_runs {
        offer_run(&repo, &path, &first, Some("sub-model"));
    }
    // What a supervisor does on: run every offer the night still makes, as it does until it ends.
    for line in out.lines() {
        let line: Value = serde_json::from_str(&line.unwrap()).unwrap();
        if let Some(id) = line["offer"].as_str() {
            offer_run(&repo, &path, id, Some("sub-model"));
        }
        seen.push(line);
    }
    assert!(night.wait().unwrap().success());
    assert!(offers_left(&repo, &path).is_empty());
    for verb in ["start", "end"] {
        let out = ns_out(&repo, &path, &["session", verb, &first]);
        assert_eq!(out.status.code(), Some(1), "{verb}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("there is no such offer"));
    }
    assert!(seen.iter().all(|l| l["unit"] != 6), "{seen:?}");
    seen
}

#[test]
fn a_stop_now_ends_a_night_with_a_claimed_offer_and_removes_it() {
    let claim = |repo: &Repo, path: &str, id: &str| {
        assert!(ns_out(repo, path, &["session", "start", id])
            .status
            .success());
    };
    let seen = stopped_while_offered(&["--now"], &claim, false);
    assert!(
        seen.iter()
            .any(|l| l["unit"] == 5 && l["stopped"] == "runner_stop" && l["state"] == "build"),
        "{seen:?}"
    );
    assert_eq!(seen.last().unwrap()["stopped"], "runner_stop");
}

#[test]
fn a_stop_ends_a_night_once_the_unit_it_runs_has_ended_and_leaves_no_offer() {
    let seen = stopped_while_offered(&[], &|_, _, _| {}, true);
    // Unit 5 went on to its end, and no other unit was started.
    assert!(
        seen.iter().any(|l| l["unit"] == 5 && l["ok"] == true),
        "{seen:?}"
    );
    assert_eq!(seen.last().unwrap()["stopped"], "runner_stop");
}

#[test]
fn one_background_wait_after_another_reports_every_offer_and_then_the_night_ending() {
    let repo = Repo::new();
    codeowners_set(&repo, "*\n");
    let path = tools(&repo, &two_units());
    // Each started before the offer it learns of is run, so no offer is made while none waits. The
    // timeout is only a hang guard.
    let wait = || {
        let args = [
            "unit",
            "wait",
            "--on",
            "offer,night_ended",
            "--timeout",
            "120",
        ];
        ns(&repo, &path, &args).spawn().unwrap()
    };
    let mut waiting = wait();
    let night = night_spawn(&repo, &path, &["--merge", "--max-units", "1"]);
    let mut reported = Vec::new();
    loop {
        let out = waiting.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let found = lines(&out.stdout).remove(0);
        if found["move"] == "night_ended" {
            break;
        }
        waiting = wait();
        let id = found["offer"].as_str().unwrap().to_string();
        offer_run(&repo, &path, &id, Some("sub-model"));
        reported.push(id);
    }
    assert_eq!(
        reported,
        [
            "5-build-1",
            "5-review-1",
            "5-review-2",
            "5-review-3",
            "5-retrospective-1"
        ]
    );
    assert!(night.wait_with_output().unwrap().status.success());
}

#[test]
fn a_night_of_two_units_waits_out_a_usage_limit_and_ends_on_an_offer_no_one_claims() {
    let repo = Repo::new();
    codeowners_set(&repo, "*\n");
    let path = tools(&repo, &two_units());
    // The time to stop comes when the test moves the clock, once unit 6 is offered.
    let mut night = ns(
        &repo,
        &path,
        &[
            "runner",
            "start",
            "--supervised",
            "--ci-poll-seconds",
            "0",
            "--max-attempts",
            "2",
            "--merge",
            "--until",
            &in_minutes(1410),
        ],
    );
    let mut night = night
        .env("NS_CLOCK_AHEAD_FILE", clock_file(&repo))
        .spawn()
        .unwrap();
    let mut out = BufReader::new(night.stdout.take().unwrap());
    let mut seen = Vec::new();
    // The first build meets a usage limit that resets at once, and is offered again after the
    // shortest wait `ns` makes for one.
    let first = night_until(&mut out, &mut seen, |l| l.get("offer").is_some());
    assert_eq!(first["offer"], "5-build-1");
    assert!(ns_out(&repo, &path, &["session", "start", "5-build-1"])
        .status
        .success());
    let resets = (chrono::Local::now() + chrono::Duration::seconds(1)).to_rfc3339();
    let args = [
        "session",
        "stop",
        "5-build-1",
        "--usage-limit",
        "--resets",
        &resets,
    ];
    assert!(ns_out(&repo, &path, &args).status.success());
    let again = night_until(&mut out, &mut seen, |l| l.get("offer").is_some());
    assert_eq!(again["offer"], "5-build-1");
    offer_run(&repo, &path, "5-build-1", Some("sub-model"));
    // Every other offer of unit 5 is run; those of unit 6 are left alone.
    for line in out.lines() {
        let line: Value = serde_json::from_str(&line.unwrap()).unwrap();
        match line["offer"].as_str() {
            Some(id) if id.starts_with("5-") => offer_run(&repo, &path, id, Some("sub-model")),
            Some(_) => day_pass(&repo),
            None => {}
        }
        seen.push(line);
    }
    assert!(night.wait().unwrap().success(), "{seen:?}");
    // No attempt was spent on the limit, and unit 5 merged.
    assert!(seen.iter().all(|l| l.get("attempt").is_none()), "{seen:?}");
    assert!(
        seen.iter().any(|l| l["unit"] == 5 && l["ok"] == true),
        "{seen:?}"
    );
    assert_eq!(
        seen.last().unwrap(),
        &json!({"stopped": "until", "offer": "6-build-1"})
    );
    assert!(offers_left(&repo, &path).is_empty());
    let summary = night_summary(&repo);
    assert!(summary.contains("#5"), "{summary}");
    assert!(
        summary.contains("#6: its offer 6-build-1 was never claimed"),
        "{summary}"
    );
}

/// A night of units 5 and 6, which 6 waits for, where only 5's change request needs a person.
fn chained_units() -> Fakes {
    Fakes {
        units: &[5, 6],
        chain: true,
        builds: "thing-UNIT.txt",
        ..Fakes::passing()
    }
}

#[test]
fn a_night_with_merge_merges_an_approved_change_request_and_runs_the_unit_it_blocked() {
    let repo = Repo::new();
    codeowners_set(&repo, "thing-5.txt @owner\n");
    approve(&repo, &["5", "--note", "5 is good"]);
    let out = auto(&repo, &chained_units(), &["--merge"]).success();
    let ended: Vec<_> = events(&out)
        .into_iter()
        .filter(|l| l.get("ok").is_some())
        .map(|l| (l["unit"].as_u64().unwrap(), l["ok"].as_bool().unwrap()))
        .collect();
    assert_eq!(ended, [(5, true), (6, true)]);
    let merges = approved_merges(&repo);
    assert_eq!(merges.len(), 1, "{merges:?}");
    assert_eq!(
        (merges[0]["unit"].as_str(), merges[0]["note"].as_str()),
        (Some("5"), Some("5 is good"))
    );
    let summary = night_summary(&repo);
    assert!(
        summary.contains(
            "## Merged with an approval\n\n- #5: a person's approval (unit) allowed the merge: 5 is good\n"
        ),
        "{summary}"
    );
}

#[test]
fn a_unit_approval_is_used_up_so_a_second_held_change_request_waits() {
    let repo = Repo::new();
    codeowners_set(&repo, "thing-*.txt @owner\n");
    approve(&repo, &["5"]);
    let out = auto(&repo, &chained_units(), &["--merge"]).success();
    let ran: Vec<u64> = events(&out)
        .into_iter()
        .filter(|l| l.get("ok").is_some())
        .map(|l| l["unit"].as_u64().unwrap())
        .collect();
    assert_eq!(ran, [5, 6]);
    assert_eq!(gh_log(&repo).matches("pr merge").count(), 1);
    assert_eq!(approved_merges(&repo).len(), 1);
    let summary = night_summary(&repo);
    assert!(
        summary.contains("## Waiting for a human\n\n- #6: a person merges it"),
        "{summary}"
    );
}

#[test]
fn a_night_without_the_approval_leaves_the_change_request_waiting_and_never_starts_the_next_unit() {
    let repo = Repo::new();
    codeowners_set(&repo, "thing-5.txt @owner\n");
    let out = auto(&repo, &chained_units(), &["--merge"]).success();
    let ran: Vec<u64> = events(&out)
        .into_iter()
        .filter(|l| l.get("ok").is_some())
        .map(|l| l["unit"].as_u64().unwrap())
        .collect();
    assert_eq!(ran, [5]);
    assert!(!gh_log(&repo).contains("pr merge"));
    let summary = night_summary(&repo);
    assert!(
        summary.contains("## Waiting for a human\n\n- #5: a person merges it"),
        "{summary}"
    );
    assert!(!summary.contains("Merged with an approval"), "{summary}");
}

#[test]
fn the_next_night_with_merge_merges_a_waiting_unit_approved_since_and_runs_what_it_blocked() {
    let repo = Repo::new();
    codeowners_set(&repo, "thing-5.txt @owner\n");
    auto(&repo, &chained_units(), &["--merge"]).success();
    assert!(!gh_log(&repo).contains("pr merge"));
    approve(&repo, &["5"]);
    // Without `--merge` the night leaves it be.
    auto(&repo, &chained_units(), &[]).success();
    assert!(!gh_log(&repo).contains("pr merge"));
    let out = auto(&repo, &chained_units(), &["--merge"]).success();
    let ran: Vec<u64> = events(&out)
        .into_iter()
        .filter(|l| l.get("ok").is_some())
        .map(|l| l["unit"].as_u64().unwrap())
        .collect();
    assert_eq!(ran, [5, 6]);
    assert_eq!(approved_merges(&repo).len(), 1);
}

#[test]
fn an_unclaimed_after_merge_offer_records_nothing_and_the_next_run_checks() {
    let repo = Repo::new();
    codeowners_set(&repo, "/.github/ @owner\n");
    // A usage limit leaves the merged unit in `retrospective`, so the night's first offer is the
    // after-merge check.
    let limited = Fakes {
        units: &[5],
        ..outstanding("limit")
    };
    run_with(&repo, &tools(&repo, &limited), &["--merge"]).failure();
    let confirmed = Fakes {
        units: &[5],
        ..outstanding("OUTSTANDING: R2 CONFIRMED listed")
    };
    let path = tools(&repo, &confirmed);
    let out = unclaimed_night(&repo, &path);
    assert!(out.status.success(), "{out:?}");
    let seen = lines(&out.stdout);
    assert_eq!(
        seen.last().unwrap(),
        &json!({"stopped": "until", "offer": "5-retrospective-1"}),
        "{seen:?}"
    );
    assert!(after_merge_results(&repo).is_empty());

    run_with(&repo, &path, &["--merge"]).success();
    assert_eq!(after_merge_results(&repo)[0]["result"], "confirmed");
}

#[test]
fn a_night_with_a_filter_leaves_what_is_outside_it_and_its_summary_names_the_filter() {
    let repo = Repo::new();
    auto(&repo, &Fakes::passing(), &[]).success();
    approve(&repo, &["5", "--note", "5 is good"]);
    // Unit 5 waits for a person, is approved, and is in no milestone.
    let out = auto(&repo, &Fakes::passing(), &["--merge", "--milestone", "v1"]).success();
    let ran: Vec<_> = events(&out)
        .into_iter()
        .filter(|l| l.get("ok").is_some())
        .collect();
    assert!(ran.is_empty(), "{ran:?}");
    assert!(approved_merges(&repo).is_empty());
    let summary = night_summary(&repo);
    assert!(summary.contains("\nFilter: milestone v1\n"), "{summary}");
    // The same night without the filter merges it.
    auto(&repo, &Fakes::passing(), &["--merge"]).success();
    assert_eq!(approved_merges(&repo).len(), 1);
}
