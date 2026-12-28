//! Several units at once in a repository, up to `[run] max_running`, and those that wait.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdout, ExitStatus};

use serde_json::{json, Value};

use crate::common::{script, Repo};
use crate::night::{clock_file, day_pass, in_minutes};
use crate::run::{lines, manifest_set, run_args, run_log, tools, Fakes};
use crate::session::{ns_out, offer_run};
use crate::stop::{spawn, spawn_env};

/// An `ns` in the background, whose lines are read as it prints them.
pub struct Running {
    child: Child,
    out: BufReader<ChildStdout>,
    seen: Vec<Value>,
}

impl Running {
    fn new(repo: &Repo, path: &str, args: &[&str]) -> Running {
        Running::of(spawn(repo, path, args))
    }

    fn of(mut child: Child) -> Running {
        let out = BufReader::new(child.stdout.take().unwrap());
        Running {
            child,
            out,
            seen: Vec::new(),
        }
    }

    /// Reads on until a line `found` takes. Each line must be whole JSON.
    fn until(&mut self, found: impl Fn(&Value) -> bool) -> Value {
        loop {
            let mut line = String::new();
            let read = self.out.read_line(&mut line).unwrap();
            assert!(read > 0, "ended: {:?}", self.seen);
            let line: Value = serde_json::from_str(&line).unwrap();
            self.seen.push(line.clone());
            if found(&line) {
                return line;
            }
        }
    }

    /// Reads to the end, and returns every line, what it said on stderr and how it exited.
    pub fn ended(mut self) -> (Vec<Value>, String, ExitStatus) {
        let mut rest = Vec::new();
        self.out.read_to_end(&mut rest).unwrap();
        self.seen.extend(lines(&rest));
        let mut stderr = String::new();
        let mut err = self.child.stderr.take().unwrap();
        err.read_to_string(&mut stderr).unwrap();
        (self.seen, stderr, self.child.wait().unwrap())
    }
}

/// Tools for the ready `units`, whose builds each wait for [`go`], in a repository with `settings`.
fn units(repo: &Repo, units: &'static [u64], settings: &str) -> String {
    manifest_set(repo, settings);
    let fakes = Fakes {
        labels_follow_edits: false,
        builds: "thing-UNIT.txt",
        units,
        ..Fakes::passing()
    };
    let path = tools(repo, &fakes);
    builds_gate(repo);
    path
}

/// Has the build of each unit wait for [`go`].
pub fn builds_gate(repo: &Repo) {
    let bin = repo.path.parent().unwrap().join("bin");
    script(
        &bin,
        "on-build",
        &format!(
            r#"u=$(basename "$PWD"); touch "{bin}/building-$u"; while [ ! -e "{bin}/go-$u" ] && [ -d "{bin}" ]; do sleep 0.05; done"#,
            bin = bin.display()
        ),
    );
}

/// Lets the build of `unit` go on.
pub fn go(repo: &Repo, unit: u64) {
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::write(bin.join(format!("go-{unit}")), "").unwrap();
}

pub fn builds(repo: &Repo, unit: u64) -> bool {
    let bin = repo.path.parent().unwrap().join("bin");
    bin.join(format!("building-{unit}")).exists()
}

/// Waits until `unit` builds. The test binary's own timeout is the hang guard.
pub fn building(repo: &Repo, unit: u64) {
    while !builds(repo, unit) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn unit_run(repo: &Repo, path: &str, unit: &str) -> Running {
    let args = ["unit", "run", unit, "--gates", "auto"];
    Running::new(
        repo,
        path,
        &[&args[..], &["--ci-poll-seconds", "0"]].concat(),
    )
}

pub fn night(repo: &Repo, path: &str, extra: &[&str]) -> Running {
    let args = ["runner", "start", "--ci-poll-seconds", "0"];
    Running::new(repo, path, &[&args[..], extra].concat())
}

fn waits(line: &Value) -> bool {
    line.get("waits_for_place").is_some() || line.get("waits_for_disk").is_some()
}

const TWO: &str = "[run]\nmax_running = 2\n";

#[test]
fn a_unit_past_the_limit_names_those_that_run_and_starts_when_one_dies() {
    let repo = Repo::new();
    let path = units(&repo, &[5, 6, 7], TWO);
    let mut five = unit_run(&repo, &path, "5");
    building(&repo, 5);
    let six = unit_run(&repo, &path, "6");
    building(&repo, 6);
    let mut seven = unit_run(&repo, &path, "7");
    let wait = json!({"unit": 7, "waits_for_place": [5, 6], "ahead": []});
    assert_eq!(seven.until(|_| true), wait);
    assert!(!repo.workspace("7").exists());
    // SIGKILL, so nothing of the run tidies up after it.
    five.child.kill().unwrap();
    five.child.wait().unwrap();
    building(&repo, 7);
    for unit in [5, 6, 7] {
        go(&repo, unit);
    }
    for run in [six, seven] {
        let (seen, stderr, status) = run.ended();
        assert!(status.success(), "{seen:?} {stderr}");
    }
    // The run log has it too, for `ns event list`.
    let logged = run_log(&repo);
    assert!(logged.iter().any(|e| e["unit"] == "7" && waits(e)));
}

/// Starts unit 6 while unit 5 has the one place, and stops it while it waits. Returns what it
/// printed.
pub fn waited_for_place() -> Vec<Value> {
    let repo = Repo::new();
    let path = units(&repo, &[5, 6], "");
    let five = unit_run(&repo, &path, "5");
    building(&repo, 5);
    let mut six = unit_run(&repo, &path, "6");
    six.until(waits);
    let asked = run_args(&repo, &path, &["unit", "stop", "6"]).success();
    assert_eq!(
        lines(&asked.get_output().stdout),
        [json!({"unit": 6, "pid": six.child.id()})]
    );
    let (seen, stderr, status) = six.ended();
    assert_eq!(status.code(), Some(1));
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(
        stderr.contains(
            "unit 6 was stopped by request while it waited to start, and is left as it was"
        ),
        "{stderr}"
    );
    assert!(!repo.workspace("6").exists());
    go(&repo, 5);
    assert!(five.ended().2.success());
    seen
}

#[test]
fn a_unit_stopped_while_it_waits_ends_and_is_left_as_it_was() {
    let wait = json!({"unit": 6, "waits_for_place": [5], "ahead": []});
    assert_eq!(waited_for_place(), [wait]);
}

/// Runs unit 5 below the free space it needs until it says so, and stops it. Returns what it
/// printed.
pub fn waited_for_disk() -> Vec<Value> {
    let repo = Repo::new();
    let path = units(&repo, &[5], "[run]\nmin_free_disk = \"999999T\"\n");
    let mut five = unit_run(&repo, &path, "5");
    five.until(waits);
    run_args(&repo, &path, &["unit", "stop", "5"]).success();
    five.ended().0
}

#[test]
fn a_unit_does_not_start_below_the_free_space_it_needs() {
    let seen = waited_for_disk();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0]["waits_for_disk"], 1_099_510_528_264_372_224_u64);
    assert!(seen[0]["free"].as_u64().unwrap() > 0);
}

#[test]
fn a_bad_limit_or_free_space_stops_ns_before_it_runs_anything() {
    for (settings, key) in [
        ("[run]\nmax_running = 0\n", "run.max_running"),
        ("[run]\nmin_free_disk = \"20X\"\n", "run.min_free_disk"),
    ] {
        for args in [&["unit", "run", "5"][..], &["runner", "start"]] {
            let repo = Repo::new();
            let path = units(&repo, &[5], settings);
            let out = run_args(&repo, &path, args).code(1);
            let stderr = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
            assert!(stderr.contains(key), "{args:?}: {stderr}");
            assert!(!repo.workspace("5").exists());
            assert!(run_log(&repo).iter().all(|e| e.get("unit").is_none()));
        }
    }
}

#[test]
fn a_night_runs_two_units_at_once_and_a_stop_lets_both_finish() {
    let repo = Repo::new();
    let path = units(&repo, &[5, 6, 7], TWO);
    let night = night(&repo, &path, &[]);
    building(&repo, 5);
    building(&repo, 6);
    run_args(&repo, &path, &["runner", "stop"]).success();
    go(&repo, 6);
    go(&repo, 5);
    let (seen, stderr, status) = night.ended();
    assert!(status.success(), "{stderr}");
    let mut ended: Vec<u64> = seen
        .iter()
        .filter(|l| l["ok"] == true)
        .map(|l| l["unit"].as_u64().unwrap())
        .collect();
    ended.sort();
    assert_eq!(ended, [5, 6], "{seen:?}");
    assert_eq!(seen.last().unwrap()["stopped"], "runner_stop");
    // Every line but the last is of one unit, and says which.
    let (_, of_units) = seen.split_last().unwrap();
    assert!(of_units.iter().all(|l| l["unit"].is_u64()), "{seen:?}");
    assert!(!builds(&repo, 7));
}

#[test]
fn a_stop_of_one_unit_leaves_the_other_that_the_night_runs_alone() {
    let repo = Repo::new();
    let path = units(&repo, &[5, 6], TWO);
    let mut night = night(&repo, &path, &[]);
    building(&repo, 5);
    building(&repo, 6);
    run_args(&repo, &path, &["unit", "stop", "6"]).success();
    let first = night.until(|l| l.get("ok").is_some());
    assert_eq!((&first["unit"], &first["ok"]), (&json!(6), &json!(false)));
    go(&repo, 5);
    let (seen, stderr, status) = night.ended();
    assert!(status.success(), "{stderr}");
    let last = seen.iter().rfind(|l| l.get("ok").is_some()).unwrap();
    assert_eq!((&last["unit"], &last["ok"]), (&json!(5), &json!(true)));
    assert!(seen
        .iter()
        .all(|l| l["unit"] != 5 || l.get("stopped").is_none()));
}

/// The night's summary file.
fn summary(repo: &Repo) -> String {
    let file = std::fs::read_dir(repo.path.join(".git/ns"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            name.starts_with("night-")
        })
        .unwrap();
    std::fs::read_to_string(file).unwrap()
}

#[test]
fn a_stop_now_stops_every_unit_and_the_one_started_by_hand_too() {
    let repo = Repo::new();
    let path = units(&repo, &[5, 6, 7], "[run]\nmax_running = 3\n");
    let by_hand = unit_run(&repo, &path, "7");
    building(&repo, 7);
    let night = night(&repo, &path, &[]);
    building(&repo, 5);
    building(&repo, 6);
    let asked = run_args(&repo, &path, &["runner", "stop", "--now"]).success();
    assert_eq!(
        lines(&asked.get_output().stdout),
        [json!({"pid": night.child.id(), "stop": "now", "units": [7]})]
    );
    let (seen, stderr, status) = night.ended();
    assert!(status.success(), "{stderr}");
    for unit in [5, 6] {
        let stopped = json!({"unit": unit, "stopped": "runner_stop", "state": "build"});
        assert!(seen.contains(&stopped), "{seen:?}");
    }
    let (seen, _, status) = by_hand.ended();
    assert_eq!(status.code(), Some(1));
    let stopped = json!({"unit": 7, "stopped": "by_request", "state": "build"});
    assert_eq!(seen.last().unwrap(), &stopped);
    let summary = summary(&repo);
    assert!(
        summary.contains("Stopped early: the runner was stopped at once"),
        "{summary}"
    );
    // Each resumes where it was stopped.
    for unit in [5, 6, 7] {
        go(&repo, unit);
        let (seen, stderr, status) = unit_run(&repo, &path, &unit.to_string()).ended();
        assert!(status.success(), "{stderr}");
        assert_eq!(seen[0], json!({"unit": unit, "state": "build"}));
    }
}

#[test]
fn a_stop_now_without_a_night_stops_every_unit_and_a_plain_stop_only_names_them() {
    let repo = Repo::new();
    let path = units(&repo, &[5, 6], TWO);
    let five = unit_run(&repo, &path, "5");
    let six = unit_run(&repo, &path, "6");
    building(&repo, 5);
    building(&repo, 6);
    let plain = run_args(&repo, &path, &["runner", "stop"]).code(1);
    assert!(plain.get_output().stdout.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&plain.get_output().stderr),
        "ns: no ns runner start is running in this repository, so nothing was stopped; `ns runner stop --now` stops the units that run or wait to start: 5, 6\n"
    );
    let asked = run_args(&repo, &path, &["runner", "stop", "--now"]).success();
    assert_eq!(
        lines(&asked.get_output().stdout),
        [json!({"pid": null, "stop": "now", "units": [5, 6]})]
    );
    for (unit, run) in [(5, five), (6, six)] {
        let (seen, _, status) = run.ended();
        assert_eq!(status.code(), Some(1));
        let stopped = json!({"unit": unit, "stopped": "by_request", "state": "build"});
        assert_eq!(seen.last().unwrap(), &stopped);
    }
}

/// The end of a unit that was stopped while it waited to start.
fn stopped_in_wait(repo: &Repo, run: Running, unit: u64) {
    let (seen, stderr, status) = run.ended();
    assert_eq!(status.code(), Some(1));
    assert!(
        stderr.contains(&format!(
            "unit {unit} was stopped by request while it waited to start, and is left as it was"
        )),
        "{seen:?} {stderr}"
    );
    assert!(!builds(repo, unit));
}

#[test]
fn a_stop_now_stops_a_waiting_unit_too_so_it_does_not_take_the_place_it_frees() {
    let repo = Repo::new();
    let path = units(&repo, &[5, 6], "");
    let five = unit_run(&repo, &path, "5");
    building(&repo, 5);
    let mut six = unit_run(&repo, &path, "6");
    six.until(waits);
    let asked = run_args(&repo, &path, &["runner", "stop", "--now"]).success();
    assert_eq!(
        lines(&asked.get_output().stdout),
        [json!({"pid": null, "stop": "now", "units": [5, 6]})]
    );
    assert_eq!(five.ended().0.last().unwrap()["stopped"], "by_request");
    stopped_in_wait(&repo, six, 6);
}

#[test]
fn a_stop_now_stops_a_unit_that_waits_with_none_running() {
    let repo = Repo::new();
    let path = units(&repo, &[5], "[run]\nmin_free_disk = \"999999T\"\n");
    let mut five = unit_run(&repo, &path, "5");
    five.until(waits);
    let plain = run_args(&repo, &path, &["runner", "stop"]).code(1);
    let stderr = String::from_utf8_lossy(&plain.get_output().stderr).into_owned();
    assert!(
        stderr.ends_with("the units that run or wait to start: 5\n"),
        "{stderr}"
    );
    let asked = run_args(&repo, &path, &["runner", "stop", "--now"]).success();
    assert_eq!(
        lines(&asked.get_output().stdout),
        [json!({"pid": null, "stop": "now", "units": [5]})]
    );
    stopped_in_wait(&repo, five, 5);
}

#[test]
fn a_stop_now_with_a_night_stops_a_unit_that_waits_for_its_place() {
    let repo = Repo::new();
    let path = units(&repo, &[5, 6], "");
    let night = night(&repo, &path, &[]);
    building(&repo, 5);
    let mut six = unit_run(&repo, &path, "6");
    six.until(waits);
    let asked = run_args(&repo, &path, &["runner", "stop", "--now"]).success();
    assert_eq!(
        lines(&asked.get_output().stdout),
        [json!({"pid": night.child.id(), "stop": "now", "units": [6]})]
    );
    let (seen, stderr, status) = night.ended();
    assert!(status.success(), "{stderr}");
    assert_eq!(seen.last().unwrap()["stopped"], "runner_stop");
    stopped_in_wait(&repo, six, 6);
}

/// Holds the lock `name` with the record of a process that is gone, as when it ends just after
/// `ns` found it.
fn lock_of_a_process_gone(repo: &Repo, name: &str) -> std::fs::File {
    let mut lock = std::fs::File::create(repo.path.join(".git/ns").join(name)).unwrap();
    lock.lock().unwrap();
    // Above the largest pid Linux gives.
    lock.write_all(b"4194305 1700000000\n").unwrap();
    lock
}

#[test]
fn a_stop_now_stops_the_units_when_the_night_ended_meanwhile() {
    let repo = Repo::new();
    let path = units(&repo, &[5], "");
    let five = unit_run(&repo, &path, "5");
    building(&repo, 5);
    let _ended = lock_of_a_process_gone(&repo, "auto.lock");
    let asked = run_args(&repo, &path, &["runner", "stop", "--now"]).success();
    let printed = asked.get_output();
    assert_eq!(
        lines(&printed.stdout),
        [json!({"pid": null, "stop": "now", "units": [5]})]
    );
    assert_eq!(
        String::from_utf8_lossy(&printed.stderr),
        "ns: cannot stop ns runner start: no process 4194305 to stop\n"
    );
    assert_eq!(five.ended().0.last().unwrap()["stopped"], "by_request");
}

#[test]
fn a_stop_now_without_a_night_stops_the_others_when_one_unit_ended_meanwhile() {
    let repo = Repo::new();
    let path = units(&repo, &[5, 6], TWO);
    let six = unit_run(&repo, &path, "6");
    building(&repo, 6);
    let _ended = lock_of_a_process_gone(&repo, "unit-5.lock");
    let asked = run_args(&repo, &path, &["runner", "stop", "--now"]).success();
    let printed = asked.get_output();
    assert_eq!(
        lines(&printed.stdout),
        [json!({"pid": null, "stop": "now", "units": [6]})]
    );
    assert_eq!(
        String::from_utf8_lossy(&printed.stderr),
        "ns: cannot stop unit 5: no process 4194305 to stop\n"
    );
    assert_eq!(six.ended().0.last().unwrap()["stopped"], "by_request");

    let asked = run_args(&repo, &path, &["runner", "stop", "--now"]).code(1);
    let printed = asked.get_output();
    assert!(printed.stdout.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&printed.stderr),
        "ns: cannot stop unit 5: no process 4194305 to stop\nns: nothing was stopped\n"
    );
}

/// Starts a night into a repository whose one place a unit started by hand has, and lets that unit
/// end once the night waits. Returns what the night printed.
pub fn night_waited_for_a_place() -> Vec<Value> {
    let repo = Repo::new();
    let path = units(&repo, &[5, 6], "");
    let by_hand = unit_run(&repo, &path, "6");
    building(&repo, 6);
    let mut night = night(&repo, &path, &["--max-units", "1"]);
    night.until(waits);
    assert!(!builds(&repo, 5));
    go(&repo, 6);
    go(&repo, 5);
    assert!(by_hand.ended().2.success());
    let (seen, stderr, status) = night.ended();
    assert!(status.success(), "{stderr}");
    seen
}

#[test]
fn a_night_leaves_a_place_to_a_unit_started_by_hand_and_takes_it_once_that_ends() {
    let seen = night_waited_for_a_place();
    assert_eq!(seen[0], json!({"waits_for_place": [6], "ahead": []}));
    let ended = seen.iter().find(|l| l.get("ok").is_some()).unwrap();
    assert_eq!((&ended["unit"], &ended["ok"]), (&json!(5), &json!(true)));
}

/// Starts a night below the free space a unit needs and stops it once it waits. Returns what it
/// printed.
pub fn night_waited_for_disk() -> Vec<Value> {
    let repo = Repo::new();
    let path = units(&repo, &[5], "[run]\nmin_free_disk = \"999999T\"\n");
    let mut night = night(&repo, &path, &[]);
    night.until(waits);
    run_args(&repo, &path, &["runner", "stop"]).success();
    night.ended().0
}

#[test]
fn a_night_below_the_free_space_a_unit_needs_starts_none_and_a_stop_ends_its_wait() {
    let seen = night_waited_for_disk();
    assert!(waits(&seen[0]), "{seen:?}");
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert_eq!(seen[1]["stopped"], "runner_stop");
}

#[test]
fn a_night_with_nothing_ready_ends_without_waiting_for_a_place_or_the_disk() {
    let repo = Repo::new();
    let path = units(&repo, &[6], "");
    let by_hand = unit_run(&repo, &path, "6");
    building(&repo, 6);
    let night_ends = || {
        let (seen, stderr, status) = night(&repo, &path, &[]).ended();
        assert!(status.success(), "{stderr}");
        assert_eq!(seen, Vec::<Value>::new());
    };
    night_ends();
    manifest_set(
        &repo,
        "[run]\nmax_running = 2\nmin_free_disk = \"999999T\"\n",
    );
    night_ends();
    go(&repo, 6);
    assert!(by_hand.ended().2.success());
}

#[test]
fn an_unclaimed_offer_leaves_the_session_of_another_unit_to_end() {
    let repo = Repo::new();
    let path = units(&repo, &[5, 6, 7], TWO);
    let args = [
        "runner",
        "start",
        "--supervised",
        "--ci-poll-seconds",
        "0",
        // A claimed session times out by the clock, which leaps here.
        "--harness-timeout-seconds",
        "100000000",
        "--until",
        &in_minutes(1410),
    ];
    let clock = clock_file(&repo);
    let env = [("NS_CLOCK_AHEAD_FILE", clock.as_path())];
    let mut night = Running::of(spawn_env(&repo, &path, &env, &args));
    for _ in 0..2 {
        night.until(|l| l.get("offer").is_some());
    }
    std::thread::scope(|scope| {
        scope.spawn(|| offer_run(&repo, &path, "5-build-1", Some("sub-model")));
        building(&repo, 5);
        day_pass(&repo);
        let six = night.until(|l| l.get("ok").is_some());
        assert_eq!(six["unit"], 6, "{six}");
        // The session of unit 5 ends well after that, or `offer_run` fails.
        go(&repo, 5);
    });
    let (seen, stderr, status) = night.ended();
    assert!(status.success(), "{stderr}");
    assert!(seen.iter().all(|l| l["unit"] != 7), "{seen:?}");
    // Unit 5 goes on from the session it ended to its next, which no one claims.
    let unclaimed: Vec<&Value> = seen
        .iter()
        .filter(|l| l["stopped"] == "until" && l.get("unit").is_some())
        .map(|l| &l["offer"])
        .collect();
    assert_eq!(unclaimed, ["6-build-1", "5-review-1"]);
    let summary = summary(&repo);
    assert!(
        summary.contains("- #6: its offer 6-build-1 was never claimed"),
        "{summary}"
    );
}

#[test]
fn a_supervised_night_offers_the_sessions_of_two_units_before_either_is_claimed() {
    let repo = Repo::new();
    let path = units(&repo, &[5, 6], TWO);
    go(&repo, 5);
    go(&repo, 6);
    let mut night = night(&repo, &path, &["--supervised"]);
    let offer = |l: &Value| l.get("offer").is_some();
    let mut open = vec![night.until(offer), night.until(offer)];
    open.sort_by_key(|l| l["unit"].as_u64());
    assert_eq!(
        open,
        [
            json!({"unit": 5, "offer": "5-build-1", "state": "build"}),
            json!({"unit": 6, "offer": "6-build-1", "state": "build"}),
        ]
    );
    assert_eq!(
        lines(&ns_out(&repo, &path, &["session", "list"]).stdout).len(),
        2
    );
    let mut ended = 0;
    let mut next = open.into_iter();
    while ended < 2 {
        let line = match next.next() {
            Some(line) => line,
            None => night.until(|l| l.get("offer").is_some() || l.get("ok").is_some()),
        };
        match line["offer"].as_str() {
            Some(id) => offer_run(&repo, &path, id, Some("sub-model")),
            None => {
                assert_eq!(line["ok"], true, "{line}");
                ended += 1;
            }
        }
    }
    assert!(night.ended().2.success());
}
