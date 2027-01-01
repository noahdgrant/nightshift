use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command as Process, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use assert_cmd::cargo::CommandCargoExt;
use assert_cmd::Command;
use serde_json::{json, Value};

use crate::common::{git, wait_until, Repo, HANG_GUARD};
use crate::run::{lines, open_behind, run, run_args, tools, BuildCommits, Fakes, OPEN_BLOCKER};

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn log_path(repo: &Repo) -> PathBuf {
    repo.path.join(".git/ns/runs.jsonl")
}

fn log_write(repo: &Repo, lines: &[String]) {
    let path = log_path(repo);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        lines.iter().map(|l| format!("{l}\n")).collect::<String>(),
    )
    .unwrap();
}

fn list(dir: &Path, args: &[&str]) -> Vec<Value> {
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["event", "list"])
        .args(args)
        .current_dir(dir)
        .assert()
        .success();
    String::from_utf8(out.get_output().stdout.clone())
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn workspace_add(repo: &Repo) -> PathBuf {
    let dir = repo.workspace("5");
    git(
        &repo.path,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "ns/5",
            &dir.to_string_lossy(),
        ],
    );
    dir
}

#[test]
fn the_last_24_hours_of_the_log_print_oldest_first_from_the_main_checkout_and_a_workspace() {
    let repo = Repo::new();
    let recent = now() - 60;
    log_write(
        &repo,
        &[
            json!({"unit": "5", "state": "setup", "at": now() - 2 * 86_400}).to_string(),
            json!({"unit": "5", "from": "setup", "to": "build", "to_attempt": 1, "at": recent})
                .to_string(),
            "not json".to_string(),
            json!({"unit": "6", "state": "setup", "at": recent + 1}).to_string(),
        ],
    );
    let before = std::fs::read(log_path(&repo)).unwrap();
    let expected = vec![
        json!({"unit": 5, "from": "setup", "to": "build", "to_attempt": 1, "at": recent}),
        json!({"unit": 6, "state": "setup", "at": recent + 1}),
    ];
    assert_eq!(list(&repo.path, &[]), expected);
    assert_eq!(list(&workspace_add(&repo), &[]), expected);
    assert_eq!(std::fs::read(log_path(&repo)).unwrap(), before);
}

#[test]
fn a_repository_with_no_log_prints_nothing_and_writes_no_log() {
    let repo = Repo::new();
    assert_eq!(list(&repo.path, &[]), Vec::<Value>::new());
    assert!(!log_path(&repo).exists());
}

#[test]
fn since_and_unit_narrow_the_events_and_combine() {
    let repo = Repo::new();
    let t = now();
    log_write(
        &repo,
        &[
            json!({"unit": "5", "state": "setup", "at": t - 3_600}).to_string(),
            json!({"unit": "6", "state": "setup", "at": t - 3_000}).to_string(),
            json!({"unit": "5", "state": "build", "at": t - 60}).to_string(),
            json!({"unit": "6", "state": "build", "at": t - 30}).to_string(),
        ],
    );
    assert_eq!(
        list(&repo.path, &["--since", "30m"]),
        vec![
            json!({"unit": 5, "state": "build", "at": t - 60}),
            json!({"unit": 6, "state": "build", "at": t - 30}),
        ]
    );
    assert_eq!(
        list(&repo.path, &["--unit", "5"]),
        vec![
            json!({"unit": 5, "state": "setup", "at": t - 3_600}),
            json!({"unit": 5, "state": "build", "at": t - 60}),
        ]
    );
    assert_eq!(
        list(&repo.path, &["--unit", "5", "--since", "30m"]),
        vec![json!({"unit": 5, "state": "build", "at": t - 60})]
    );
}

#[test]
fn a_bad_duration_is_refused_with_exit_2() {
    let repo = Repo::new();
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["event", "list", "--since", "6w"])
        .current_dir(&repo.path)
        .assert()
        .code(2);
    let stderr = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(
        stderr.contains("\"6w\" is not a duration such as 30s, 30m, 6h or 2d"),
        "{stderr}"
    );
}

#[test]
fn an_event_of_a_shape_ns_does_not_know_prints_unchanged_with_at() {
    let repo = Repo::new();
    let t = now();
    log_write(
        &repo,
        &[json!({"unit": "5", "heartbeat": 1, "at": t}).to_string()],
    );
    assert_eq!(
        list(&repo.path, &[]),
        vec![json!({"unit": 5, "heartbeat": 1, "at": t})]
    );
}

fn printed_are_listed(repo: &Repo, out: &assert_cmd::assert::Assert) -> Vec<Value> {
    let printed = lines(&out.get_output().stdout);
    let listed: Vec<Value> = list(&repo.path, &["--unit", "5"])
        .into_iter()
        .map(|mut e| {
            assert!(e["at"].as_u64().unwrap() > 0, "{e}");
            e.as_object_mut().unwrap().remove("at");
            e
        })
        .collect();
    let mut rest = listed.iter();
    for line in &printed {
        assert!(
            rest.any(|e| e == line),
            "{line} is not listed, in order, among {listed:#?}"
        );
    }
    printed
}

#[test]
fn a_run_that_starts_moves_and_waits_for_a_merge_is_listed_line_for_line() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    let out = run(&repo, &path).success();
    let printed = printed_are_listed(&repo, &out);
    assert_eq!(printed[0], json!({"unit": 5, "state": "setup"}));
    let out = run(&repo, &path).success();
    let printed = printed_are_listed(&repo, &out);
    assert_eq!(
        printed,
        [json!({
            "unit": 5,
            "waiting": "merge",
            "change_request": "https://forge.example/9",
            "refresh": "current"
        })]
    );
}

#[test]
fn a_run_that_waits_at_a_gate_is_listed_line_for_line() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    let out = run_args(
        &repo,
        &path,
        &["unit", "run", "5", "--ci-poll-seconds", "0"],
    )
    .success();
    let printed = printed_are_listed(&repo, &out);
    assert_eq!(
        printed.last().unwrap(),
        &json!({"unit": 5, "waiting": "build"})
    );
}

#[test]
fn a_blocked_unit_is_listed_line_for_line() {
    let repo = Repo::new();
    let fakes = Fakes {
        blocked_by: Some(OPEN_BLOCKER),
        ..Fakes::passing()
    };
    let out = run(&repo, &tools(&repo, &fakes)).failure();
    let printed = printed_are_listed(&repo, &out);
    assert_eq!(printed, [json!({"unit": 5, "blocked_by": [3]})]);
}

#[test]
fn a_run_stopped_by_a_usage_limit_is_listed_line_for_line() {
    let repo = Repo::new();
    let fakes = Fakes {
        build_commits: BuildCommits::TwoResumeLimited,
        ..Fakes::passing()
    };
    let out = run(&repo, &tools(&repo, &fakes)).failure();
    let printed = printed_are_listed(&repo, &out);
    assert_eq!(printed.last().unwrap()["stopped"], "usage_limit");
}

#[test]
fn a_finished_unit_sent_back_by_a_failed_refresh_is_listed_line_for_line() {
    let repo = Repo::new();
    let (path, _) = open_behind(&repo, "thing.txt");
    let out = run(&repo, &path).success();
    let printed = printed_are_listed(&repo, &out);
    assert_eq!(printed.len(), 1);
    assert_eq!(printed[0]["to"], "build");
    assert!(printed[0]["evidence"]
        .as_str()
        .unwrap()
        .contains("thing.txt"));
}

fn follow(repo: &Repo, args: &[&str]) -> (Child, BufReader<ChildStdout>) {
    let mut child = Process::cargo_bin("ns")
        .unwrap()
        .args(["event", "list", "--follow"])
        .args(args)
        .current_dir(&repo.path)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    (child, stdout)
}

fn line_next(stdout: &mut BufReader<ChildStdout>) -> Value {
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let mut event: Value = serde_json::from_str(&line).unwrap();
    assert!(event["at"].as_u64().unwrap() > 0, "{event}");
    event.as_object_mut().unwrap().remove("at");
    event
}

fn append(repo: &Repo, text: &str) {
    use std::io::Write;
    let path = log_path(repo);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    file.write_all(text.as_bytes()).unwrap();
}

fn signal(child: &Child, name: &str) {
    let sent = Process::new("kill")
        .args([format!("-{name}"), child.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
}

#[test]
fn follow_waits_for_a_log_that_does_not_exist_prints_what_ns_and_others_append_and_exits_0_on_sigint(
) {
    let repo = Repo::new();
    let (mut child, mut stdout) = follow(&repo, &["--unit", "5"]);
    append(
        &repo,
        &format!("{}\n", json!({"unit": "6", "state": "setup", "at": now()})),
    );
    append(&repo, r#"{"unit":"5","#);
    append(&repo, &format!("\"state\":\"setup\",\"at\":{}}}\n", now()));
    assert_eq!(line_next(&mut stdout), json!({"unit": 5, "state": "setup"}));
    let fakes = Fakes {
        blocked_by: Some(OPEN_BLOCKER),
        ..Fakes::passing()
    };
    run(&repo, &tools(&repo, &fakes)).failure();
    assert_eq!(
        line_next(&mut stdout),
        json!({"unit": 5, "blocked_by": [3]})
    );
    signal(&child, "INT");
    assert_eq!(child.wait().unwrap().code(), Some(0));
}

#[test]
fn follow_prints_the_window_first_and_exits_0_on_sigterm() {
    let repo = Repo::new();
    log_write(
        &repo,
        &[json!({"unit": "5", "state": "build", "at": now()}).to_string()],
    );
    let before = std::fs::read(log_path(&repo)).unwrap();
    let (mut child, mut stdout) = follow(&repo, &[]);
    assert_eq!(line_next(&mut stdout), json!({"unit": 5, "state": "build"}));
    signal(&child, "TERM");
    assert_eq!(child.wait().unwrap().code(), Some(0));
    assert_eq!(std::fs::read(log_path(&repo)).unwrap(), before);
}

#[test]
fn follow_exits_0_when_its_reader_goes_away() {
    let repo = Repo::new();
    log_write(
        &repo,
        &[json!({"unit": "5", "state": "build", "at": now()}).to_string()],
    );
    let (mut child, mut stdout) = follow(&repo, &[]);
    let read = std::thread::spawn(move || {
        line_next(&mut stdout);
    });
    wait_until(&mut [&mut child], "its first line", || read.is_finished());
    read.join().unwrap();
    // A process another test starts can hold a copy of the reader until it execs, and a line written
    // meanwhile finds a reader. So lines are added until `ns` ends.
    let started = Instant::now();
    let status = loop {
        append(
            &repo,
            &format!("{}\n", json!({"unit": "5", "state": "review", "at": now()})),
        );
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > HANG_GUARD {
            child.kill().unwrap();
            panic!("ns runs on without a reader");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(status.code(), Some(0));
}
