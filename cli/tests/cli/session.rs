//! `ns unit run --supervised` and the `ns session` verbs, driven by a fake supervisor that runs
//! each offer with the fake `claude` of `run.rs`.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use assert_cmd::cargo::cargo_bin;
use serde_json::{json, Value};

use crate::common::Repo;
use crate::run::{grades, lines, manifest_set, run_args, tools, Fakes};

/// `ns` with `args`, run in the repository with `path`, its stdout and stderr piped.
fn ns(repo: &Repo, path: &str, args: &[&str]) -> Command {
    let mut cmd = Command::new(cargo_bin("ns"));
    cmd.args(args)
        .env("PATH", path)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .current_dir(&repo.path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

/// Starts `ns unit run 5 --supervised` with `extra` arguments in the background.
pub fn supervised_spawn(repo: &Repo, path: &str, extra: &[&str]) -> Child {
    unit_supervised_spawn(repo, path, "5", extra)
}

/// Starts `ns unit run <unit> --supervised` with `extra` arguments in the background.
fn unit_supervised_spawn(repo: &Repo, path: &str, unit: &str, extra: &[&str]) -> Child {
    let mut args = vec![
        "unit",
        "run",
        unit,
        "--supervised",
        "--ci-poll-seconds",
        "0",
        "--max-attempts",
        "2",
    ];
    args.extend(extra);
    ns(repo, path, &args).spawn().unwrap()
}

/// Runs `ns` with `args`, `input` on its stdin, and returns what it did.
fn ns_with_input(repo: &Repo, path: &str, args: &[&str], input: &[u8]) -> std::process::Output {
    let mut child = ns(repo, path, args).stdin(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

/// What a supervisor's subagent does with the offer `id`: it starts the offer, hands what that
/// printed to the fake `claude` in the workspace, and ends the offer with its reply, naming
/// `model` when there is one.
fn offer_run(repo: &Repo, path: &str, id: &str, model: Option<&str>) {
    let started = ns_with_input(repo, path, &["session", "start", id], b"");
    assert!(started.status.success(), "{started:?}");
    let brief = String::from_utf8(started.stdout).unwrap();
    let workspace = brief
        .lines()
        .find_map(|l| l.strip_prefix("Work in "))
        .and_then(|l| l.split(':').next())
        .unwrap();
    let mut claude = Command::new("claude")
        .env("PATH", path)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .current_dir(workspace)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    claude
        .stdin
        .take()
        .unwrap()
        .write_all(brief.as_bytes())
        .unwrap();
    let reply = claude.wait_with_output().unwrap().stdout;
    let mut args = vec!["session", "end", id];
    if let Some(model) = model {
        args.extend(["--model", model]);
    }
    let ended = ns_with_input(repo, path, &args, &reply);
    assert!(ended.status.success(), "{ended:?}");
}

/// Reads the run's lines until it exits, running each offer it makes and ending it with the
/// model `sub-model`, and returns every line and whether it succeeded.
pub fn supervise(repo: &Repo, path: &str, run: Child) -> (Vec<Value>, bool) {
    supervise_ending(repo, path, run, Some("sub-model"))
}

/// As `supervise`, ending each offer with `model`.
fn supervise_ending(
    repo: &Repo,
    path: &str,
    mut run: Child,
    model: Option<&str>,
) -> (Vec<Value>, bool) {
    let mut seen = Vec::new();
    for line in BufReader::new(run.stdout.take().unwrap()).lines() {
        let line: Value = serde_json::from_str(&line.unwrap()).unwrap();
        if let Some(id) = line["offer"].as_str() {
            offer_run(repo, path, id, model);
        }
        seen.push(line);
    }
    (seen, run.wait().unwrap().success())
}

/// Reads the run's lines until it makes an offer, and returns them with the offer's id.
pub fn first_offer(run: &mut Child) -> (Vec<Value>, String) {
    let mut seen = Vec::new();
    let mut out = BufReader::new(run.stdout.as_mut().unwrap());
    loop {
        let mut line = String::new();
        assert!(out.read_line(&mut line).unwrap() > 0, "no offer: {seen:?}");
        let line: Value = serde_json::from_str(&line).unwrap();
        let id = line["offer"].as_str().map(String::from);
        seen.push(line);
        if let Some(id) = id {
            return (seen, id);
        }
    }
}

fn offers_dir(repo: &Repo) -> PathBuf {
    repo.path.join(".git/ns/sessions")
}

#[test]
fn a_supervised_unit_runs_to_done_through_offers_and_starts_no_harness() {
    let repo = Repo::new();
    manifest_set(&repo, "[merge]\nhuman_review = []\n");
    let path = tools(&repo, &Fakes::passing());
    let run = supervised_spawn(&repo, &path, &["--gates", "auto", "--merge"]);
    let (seen, ok) = supervise(&repo, &path, run);
    assert!(ok, "{seen:?}");
    let offers: Vec<_> = seen
        .iter()
        .filter(|l| l.get("offer").is_some())
        .cloned()
        .collect();
    assert_eq!(
        offers,
        [
            json!({"unit": 5, "offer": "5-build-1", "state": "build"}),
            json!({"unit": 5, "offer": "5-verify-1", "state": "verify"}),
            json!({"unit": 5, "offer": "5-review-1", "state": "review"}),
            json!({"unit": 5, "offer": "5-review-2", "state": "review"}),
            json!({"unit": 5, "offer": "5-review-3", "state": "review"}),
            json!({"unit": 5, "offer": "5-retrospective-1", "state": "retrospective"}),
        ]
    );
    assert_eq!(
        seen.last().unwrap(),
        &json!({"unit": 5, "from": "clean_up", "to": "done", "to_attempt": 1})
    );
    // Every session ran in the fake supervisor, none under `ns`: `claude` was never given `-p`.
    let calls =
        std::fs::read_to_string(repo.path.parent().unwrap().join("bin/claude.calls")).unwrap();
    assert!(!calls.contains("-p"), "{calls}");
    // No offer is left once its reply was read.
    let left = std::fs::read_dir(offers_dir(&repo))
        .map(|d| d.filter_map(|e| e.ok()).collect::<Vec<_>>())
        .unwrap_or_default();
    assert!(
        left.iter()
            .all(|e| !e.file_name().to_string_lossy().ends_with(".json")),
        "{left:?}"
    );
    let log = run_args(&repo, &path, &["unit", "log", "5", "--state", "build"]).success();
    assert_eq!(
        String::from_utf8_lossy(&log.get_output().stdout),
        "== build 1 (sub-model) ==\n\
         The transcript is missing: the session ran under a supervisor and was not kept.\n\n"
    );
    let json = run_args(&repo, &path, &["unit", "log", "5", "--last", "--json"]).success();
    assert_eq!(
        lines(&json.get_output().stdout),
        [json!({"state": "retrospective", "n": 1, "kind": "missing"})]
    );
    // The grade line counts each session, its tokens unknown and its model the one it was ended
    // with.
    let sessions = grades(&repo)[0]["sessions"].clone();
    assert_eq!(
        sessions,
        json!([
            {"state": "build", "model": "sub-model", "tokens": null},
            {"state": "verify", "model": "sub-model", "tokens": null},
            {"state": "review", "model": "sub-model", "tokens": null},
            {"state": "review", "model": "sub-model", "tokens": null},
            {"state": "review", "model": "sub-model", "tokens": null},
            {"state": "retrospective", "model": "sub-model", "tokens": null},
        ])
    );
}

#[test]
fn a_session_ended_without_a_model_is_kept_with_none() {
    let repo = Repo::new();
    manifest_set(&repo, "[merge]\nhuman_review = []\n");
    let path = tools(&repo, &Fakes::passing());
    // Every task asks for `fable`, so a fallback to the task's model would show.
    let run = supervised_spawn(
        &repo,
        &path,
        &["--gates", "auto", "--merge", "--model", "fable"],
    );
    let (seen, ok) = supervise_ending(&repo, &path, run, None);
    assert!(ok, "{seen:?}");
    let log = run_args(&repo, &path, &["unit", "log", "5", "--state", "build"]).success();
    assert_eq!(
        String::from_utf8_lossy(&log.get_output().stdout),
        "== build 1 (harness default model) ==\n\
         The transcript is missing: the session ran under a supervisor and was not kept.\n\n"
    );
    let sessions = grades(&repo)[0]["sessions"].clone();
    assert_eq!(
        sessions,
        json!([
            {"state": "build", "model": null, "tokens": null},
            {"state": "verify", "model": null, "tokens": null},
            {"state": "review", "model": null, "tokens": null},
            {"state": "review", "model": null, "tokens": null},
            {"state": "review", "model": null, "tokens": null},
            {"state": "retrospective", "model": null, "tokens": null},
        ])
    );
}

/// Starts `ns unit wait --unit 5 --since 0` with `on` before a supervised run of unit 5, and
/// checks that it exits with the run's first offer.
fn unit_wait_offer_check(on: &[&str]) {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    // Started before the run, and from the log's start, so it cannot miss the offer however late
    // it reads. The timeout is only a hang guard, so a wait that ignores offers fails.
    let mut args = vec![
        "unit",
        "wait",
        "--unit",
        "5",
        "--since",
        "0",
        "--timeout",
        "120",
    ];
    args.extend(on);
    let wait = ns(&repo, &path, &args).spawn().unwrap();
    let mut run = supervised_spawn(&repo, &path, &["--gates", "auto"]);
    let (_, id) = first_offer(&mut run);
    let out = wait.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let mut found = lines(&out.stdout).remove(0);
    assert!(found["at"].as_u64().unwrap() > 0);
    found.as_object_mut().unwrap().remove("at");
    assert_eq!(
        found,
        json!({"move": "offer", "unit": 5, "offer": "5-build-1", "state": "build"})
    );
    assert_eq!(id, "5-build-1");
    run.kill().unwrap();
    run.wait().unwrap();
}

#[test]
fn unit_wait_exits_with_the_offer_a_supervised_run_makes() {
    unit_wait_offer_check(&["--on", "offer"]);
}

#[test]
fn unit_wait_by_default_exits_with_the_offer_a_supervised_run_makes() {
    unit_wait_offer_check(&[]);
}

/// Starts a supervised run of `unit` until it offers its build, then kills it at once, so the
/// offer stays as it was made with no run to read it.
fn offer_left(repo: &Repo, path: &str, unit: &str) -> String {
    let mut run = unit_supervised_spawn(repo, path, unit, &["--gates", "auto"]);
    let (_, id) = first_offer(&mut run);
    run.kill().unwrap();
    run.wait().unwrap();
    id
}

fn ns_out(repo: &Repo, path: &str, args: &[&str]) -> std::process::Output {
    ns_with_input(repo, path, args, b"")
}

fn shown(repo: &Repo, unit: &str, id: &str, claimed: bool) -> Value {
    json!({
        "offer": id,
        "unit": unit.parse::<u64>().unwrap(),
        "state": "build",
        "workspace": repo.workspace(unit).display().to_string(),
        "write": true,
        "model": null,
        "claimed": claimed,
    })
}

#[test]
fn list_and_show_give_each_offer_and_whether_it_is_claimed() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    let open = offer_left(&repo, &path, "5");
    let claimed = offer_left(&repo, &path, "6");
    assert!(ns_out(&repo, &path, &["session", "start", &claimed])
        .status
        .success());
    let list = ns_out(&repo, &path, &["session", "list"]);
    assert!(list.status.success());
    assert_eq!(
        lines(&list.stdout),
        [
            shown(&repo, "5", "5-build-1", false),
            shown(&repo, "6", "6-build-1", true)
        ]
    );
    let show = ns_out(&repo, &path, &["session", "show", &open]);
    assert!(show.status.success());
    assert_eq!(lines(&show.stdout), [shown(&repo, "5", "5-build-1", false)]);
    let unknown = ns_out(&repo, &path, &["session", "show", "9-build-1"]);
    assert_eq!(unknown.status.code(), Some(1));
    assert!(unknown.stdout.is_empty());
}

#[test]
fn start_prints_the_workspace_the_rules_and_then_the_prompt() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    let id = offer_left(&repo, &path, "5");
    let out = ns_out(&repo, &path, &["session", "start", &id]);
    assert!(out.status.success());
    let brief = String::from_utf8(out.stdout).unwrap();
    let workspace = repo.workspace("5").display().to_string();
    let head = format!(
        "# Session 5-build-1\n\n\
         Work in {workspace}: change to it first, and stay in it.\n\
         This session may change files in the workspace.\n\n\
         ## Rules\n\n\
         - Work only in {workspace}.\n\
         - Run no `ns` command but the `ns session end` below.\n\
         - Push nothing, and change no branch.\n\n\
         ## How to finish\n\n\
         Write your final reply to a file and run, from {workspace}:\n\n    \
         ns session end 5-build-1 --model <the model you ran on> < <that file>\n\n\
         ## Your prompt\n\n"
    );
    assert!(brief.starts_with(&head), "{brief}");
    assert!(brief.contains("Add a thing"), "{brief}");
}

#[test]
fn a_claim_or_an_end_that_cannot_be_made_fails_and_changes_nothing() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    let id = offer_left(&repo, &path, "5");
    let file = offers_dir(&repo).join(format!("{id}.json"));
    let refused = |args: &[&str], input: &[u8], why: &str| {
        let before = std::fs::read(&file).unwrap();
        let out = ns_with_input(&repo, &path, args, input);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(why), "{args:?}: {err}");
        assert_eq!(std::fs::read(&file).unwrap(), before, "{args:?}");
    };
    refused(&["session", "end", &id], b"early", "it is not claimed");
    assert!(ns_out(&repo, &path, &["session", "start", &id])
        .status
        .success());
    refused(&["session", "start", &id], b"", "it is already claimed");
    let ended = ns_with_input(&repo, &path, &["session", "end", &id], b"the reply");
    assert!(ended.status.success());
    refused(&["session", "start", &id], b"", "it has already ended");
    refused(&["session", "end", &id], b"again", "it has already ended");
    for args in [
        &["session", "start", "9-build-1"][..],
        &["session", "end", "9-build-1"],
    ] {
        let out = ns_out(&repo, &path, args);
        assert_eq!(out.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&out.stderr).contains("there is no such offer"));
    }
}

/// Stops unit 5 while its build is offered, after `before` is done to the offer, and checks that
/// the run stopped, no offer is left, and the offer can be neither started nor ended.
fn stopped_while_offered(before: &dyn Fn(&Repo, &str, &str)) {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    let mut run = supervised_spawn(&repo, &path, &["--gates", "auto"]);
    let (_, id) = first_offer(&mut run);
    before(&repo, &path, &id);
    let stop = ns_out(&repo, &path, &["unit", "stop", "5"]);
    assert!(stop.status.success(), "{stop:?}");
    let out = run.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert_eq!(
        lines(&out.stdout).last().unwrap(),
        &json!({"unit": 5, "stopped": "by_request", "state": "build"})
    );
    let list = ns_out(&repo, &path, &["session", "list"]);
    assert!(list.stdout.is_empty(), "{list:?}");
    for verb in ["start", "end"] {
        let out = ns_out(&repo, &path, &["session", verb, &id]);
        assert_eq!(out.status.code(), Some(1), "{verb}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("there is no such offer"));
    }
}

#[test]
fn a_stop_ends_a_supervised_run_with_an_open_offer_and_removes_it() {
    stopped_while_offered(&|_, _, _| {});
}

#[test]
fn a_stop_ends_a_supervised_run_with_a_claimed_offer_and_removes_it() {
    stopped_while_offered(&|repo, path, id| {
        assert!(ns_out(repo, path, &["session", "start", id])
            .status
            .success());
    });
}

#[test]
fn gates_stop_a_supervised_run_between_states_with_no_offer_open() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    let (first, ok) = supervise(&repo, &path, supervised_spawn(&repo, &path, &[]));
    assert!(ok, "{first:?}");
    assert_eq!(
        first.last().unwrap(),
        &json!({"unit": 5, "waiting": "build"})
    );
    let (second, ok) = supervise(&repo, &path, supervised_spawn(&repo, &path, &[]));
    assert!(ok, "{second:?}");
    assert!(second.contains(&json!({"unit": 5, "offer": "5-build-1", "state": "build"})));
    assert_eq!(second.last().unwrap()["waiting"], "verify");
    let list = ns_out(&repo, &path, &["session", "list"]);
    assert!(list.status.success() && list.stdout.is_empty(), "{list:?}");
}

/// What a supervised run printed up to its first offer, and what `ns unit wait`, `ns session list`
/// and `ns session show` then print of it.
pub struct Offered {
    pub run: Vec<Value>,
    pub wait: Vec<u8>,
    pub list: Vec<u8>,
    pub show: Vec<u8>,
}

pub fn offered() -> Offered {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    let mut run = supervised_spawn(&repo, &path, &["--gates", "auto"]);
    let (seen, id) = first_offer(&mut run);
    run.kill().unwrap();
    run.wait().unwrap();
    let args = [
        "unit",
        "wait",
        "--since",
        "0",
        "--timeout",
        "0",
        "--on",
        "offer",
    ];
    Offered {
        run: seen,
        wait: ns_out(&repo, &path, &args).stdout,
        list: ns_out(&repo, &path, &["session", "list"]).stdout,
        show: ns_out(&repo, &path, &["session", "show", &id]).stdout,
    }
}
