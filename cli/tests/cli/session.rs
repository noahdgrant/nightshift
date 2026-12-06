//! `ns unit run --supervised` and the `ns session` verbs, driven by a fake supervisor that runs
//! each offer with the fake `claude` of `run.rs`.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};

use assert_cmd::cargo::cargo_bin;
use serde_json::{json, Value};

use crate::common::Repo;
use crate::run::{grades, lines, manifest_set, run_args, tools, BuildCommits, Fakes};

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
         - Run no `ns` command but the `ns session end` or `ns session stop` below.\n\
         - Push nothing, and change no branch.\n\n\
         ## How to finish\n\n\
         Write your final reply to a file and run, from {workspace}:\n\n    \
         ns session end 5-build-1 --model <the model you ran on> < <that file>\n\n\
         A reply the state cannot use is turned down, and you are told what it lacks: end the \
         session again with one that has it.\n\n\
         When you cannot finish, run `ns session stop 5-build-1 --give-up`. At a usage limit, run \
         `ns session stop 5-build-1 --usage-limit --resets <when it resets, in RFC 3339>`.\n\n\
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
    // The run prints the offer before it logs it, so it is killed only once the wait has read it
    // from the log. The timeout is only a hang guard.
    let args = [
        "unit",
        "wait",
        "--since",
        "0",
        "--timeout",
        "120",
        "--on",
        "offer",
    ];
    let wait = ns_out(&repo, &path, &args).stdout;
    run.kill().unwrap();
    run.wait().unwrap();
    Offered {
        run: seen,
        wait,
        list: ns_out(&repo, &path, &["session", "list"]).stdout,
        show: ns_out(&repo, &path, &["session", "show", &id]).stdout,
    }
}

/// A supervised run whose lines a test reads one offer at a time.
struct Watched {
    run: Child,
    out: BufReader<ChildStdout>,
    seen: Vec<Value>,
}

impl Watched {
    fn new(mut run: Child) -> Watched {
        let out = BufReader::new(run.stdout.take().unwrap());
        Watched {
            run,
            out,
            seen: Vec::new(),
        }
    }

    /// Reads the run's lines until one `found` takes, and returns it.
    fn until(&mut self, found: impl Fn(&Value) -> bool) -> Value {
        loop {
            let mut line = String::new();
            assert!(
                self.out.read_line(&mut line).unwrap() > 0,
                "ended: {:?}",
                self.seen
            );
            let line: Value = serde_json::from_str(&line).unwrap();
            self.seen.push(line.clone());
            if found(&line) {
                return line;
            }
        }
    }

    /// Reads the run's lines until it makes an offer, and returns its id.
    fn offer(&mut self) -> String {
        let line = self.until(|l| l.get("offer").is_some());
        line["offer"].as_str().unwrap().to_string()
    }

    /// Runs every offer left, as `supervise` does, and returns every line and whether the run
    /// succeeded.
    fn rest(mut self, repo: &Repo, path: &str) -> (Vec<Value>, bool) {
        for line in self.out.lines() {
            let line: Value = serde_json::from_str(&line.unwrap()).unwrap();
            if let Some(id) = line["offer"].as_str() {
                offer_run(repo, path, id, Some("sub-model"));
            }
            self.seen.push(line);
        }
        (self.seen, self.run.wait().unwrap().success())
    }

    fn kill(mut self) {
        self.run.kill().unwrap();
        self.run.wait().unwrap();
    }
}

/// Starts a supervised run that may merge, with `fakes` and `extra` arguments, and runs its build
/// offer. Returns the run, waiting on its verify offer, whose id is `5-verify-1`.
fn at_verify(fakes: &Fakes, extra: &[&str]) -> (Repo, String, Watched) {
    let repo = Repo::new();
    manifest_set(&repo, "[merge]\nhuman_review = []\n");
    let path = tools(&repo, fakes);
    let mut args = vec!["--gates", "auto", "--merge"];
    args.extend(extra);
    let mut run = Watched::new(supervised_spawn(&repo, &path, &args));
    assert_eq!(run.offer(), "5-build-1");
    offer_run(&repo, &path, "5-build-1", Some("sub-model"));
    assert_eq!(run.offer(), "5-verify-1");
    (repo, path, run)
}

/// The move of a verify that went wrong in its first attempt.
fn verify_went_wrong(line: &Value) -> bool {
    line.get("from") == Some(&json!("verify")) && line.get("reason") == Some(&json!("went_wrong"))
}

/// Checks that verify went wrong, and that the run offered verify again as session 2.
fn verify_went_wrong_check(run: &mut Watched) {
    let moved = run.until(verify_went_wrong);
    assert_eq!(moved["to"], "verify", "{moved}");
    assert_eq!(moved["to_attempt"], 2, "{moved}");
    assert_eq!(run.offer(), "5-verify-2");
}

const TURNED_DOWN: &str = "the reply does not end with a verdict line";

#[test]
fn a_check_reply_with_no_verdict_is_turned_down_and_one_with_a_verdict_goes_on() {
    let (repo, path, run) = at_verify(&Fakes::passing(), &[]);
    let id = "5-verify-1";
    assert!(ns_out(&repo, &path, &["session", "start", id])
        .status
        .success());
    let first = ns_with_input(&repo, &path, &["session", "end", id], b"checked it\n");
    assert_eq!(first.status.code(), Some(1));
    let err = String::from_utf8_lossy(&first.stderr);
    assert!(err.contains(TURNED_DOWN), "{err}");
    assert!(err.contains("2 more turned down"), "{err}");
    let show = ns_out(&repo, &path, &["session", "show", id]);
    assert_eq!(lines(&show.stdout)[0]["claimed"], true);
    let second = ns_with_input(
        &repo,
        &path,
        &["session", "end", id],
        b"checked it\nVERDICT: PASS\n",
    );
    assert!(second.status.success(), "{second:?}");
    let (seen, ok) = run.rest(&repo, &path);
    assert!(ok, "{seen:?}");
    assert!(!seen.iter().any(verify_went_wrong), "{seen:?}");
    assert_eq!(
        seen.last().unwrap(),
        &json!({"unit": 5, "from": "clean_up", "to": "done", "to_attempt": 1})
    );
}

#[test]
fn a_check_reply_turned_down_three_times_fails_the_session_and_verify_goes_wrong() {
    let (repo, path, mut run) = at_verify(&Fakes::passing(), &[]);
    let id = "5-verify-1";
    assert!(ns_out(&repo, &path, &["session", "start", id])
        .status
        .success());
    for _ in 0..2 {
        let out = ns_with_input(&repo, &path, &["session", "end", id], b"checked it\n");
        assert_eq!(out.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&out.stderr).contains(TURNED_DOWN));
    }
    let third = ns_with_input(&repo, &path, &["session", "end", id], b"checked it\n");
    assert_eq!(third.status.code(), Some(1));
    let err = String::from_utf8_lossy(&third.stderr);
    assert!(
        err.contains("the session failed: its reply was turned down 3 times"),
        "{err}"
    );
    verify_went_wrong_check(&mut run);
    run.kill();
}

#[test]
fn a_build_that_left_two_commits_gets_a_squash_offer_and_passes() {
    let repo = Repo::new();
    manifest_set(&repo, "[merge]\nhuman_review = []\n");
    let fakes = Fakes {
        build_commits: BuildCommits::TwoUntilTold,
        ..Fakes::passing()
    };
    let path = tools(&repo, &fakes);
    let run = supervised_spawn(&repo, &path, &["--gates", "auto", "--merge"]);
    let (seen, ok) = supervise(&repo, &path, run);
    assert!(ok, "{seen:?}");
    let offers: Vec<_> = seen.iter().filter_map(|l| l["offer"].as_str()).collect();
    assert_eq!(offers[..3], ["5-build-1", "5-build-2", "5-verify-1"]);
    let log = std::fs::read_to_string(repo.path.join(".git/ns/runs.jsonl")).unwrap_or_default();
    let squashed = seen
        .iter()
        .chain(lines(log.as_bytes()).iter())
        .any(|l| l["squash"] == "squashed");
    assert!(squashed, "{seen:?}");
    assert_eq!(
        seen.last().unwrap(),
        &json!({"unit": 5, "from": "clean_up", "to": "done", "to_attempt": 1})
    );
}

#[test]
fn a_claimed_offer_that_does_not_end_in_time_is_a_timed_out_session_and_a_late_end_is_refused() {
    // Long enough for the fake build to end in time on a slow machine.
    let (repo, path, mut run) = at_verify(&Fakes::passing(), &["--harness-timeout-seconds", "5"]);
    assert!(ns_out(&repo, &path, &["session", "start", "5-verify-1"])
        .status
        .success());
    verify_went_wrong_check(&mut run);
    let late = ns_with_input(
        &repo,
        &path,
        &["session", "end", "5-verify-1"],
        b"VERDICT: PASS\n",
    );
    assert_eq!(late.status.code(), Some(1));
    let err = String::from_utf8_lossy(&late.stderr);
    assert!(err.contains("its time ran out"), "{err}");
    run.kill();
}

#[test]
fn a_read_only_session_that_changed_files_fails_and_the_workspace_is_put_back() {
    let (repo, path, mut run) = at_verify(&Fakes::passing(), &[]);
    let id = "5-verify-1";
    assert!(ns_out(&repo, &path, &["session", "start", id])
        .status
        .success());
    let ws = repo.workspace("5");
    std::fs::write(ws.join("thing.txt"), "changed\n").unwrap();
    std::fs::write(ws.join("stray.txt"), "stray\n").unwrap();
    let out = ns_with_input(&repo, &path, &["session", "end", id], b"VERDICT: PASS\n");
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("the session failed: it must leave the workspace as it found it"),
        "{err}"
    );
    assert_eq!(
        std::fs::read_to_string(ws.join("thing.txt")).unwrap(),
        "thing\n"
    );
    assert!(!ws.join("stray.txt").exists());
    assert!(ws.join(".ns/5/build.md").exists());
    verify_went_wrong_check(&mut run);
    run.kill();
}

#[test]
fn a_session_given_up_fails_and_verify_goes_wrong() {
    let (repo, path, mut run) = at_verify(&Fakes::passing(), &[]);
    let id = "5-verify-1";
    assert!(ns_out(&repo, &path, &["session", "start", id])
        .status
        .success());
    let out = ns_out(&repo, &path, &["session", "stop", id, "--give-up"]);
    assert!(out.status.success(), "{out:?}");
    verify_went_wrong_check(&mut run);
    run.kill();
}

#[test]
fn stop_needs_one_way_to_stop_and_a_reset_it_can_read() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    for (args, why) in [
        (&["session", "stop", "5-build-1"][..], "--give-up"),
        (
            &["session", "stop", "5-build-1", "--give-up", "--usage-limit"],
            "cannot be used with",
        ),
        (
            &[
                "session",
                "stop",
                "5-build-1",
                "--resets",
                "2026-12-06T03:00:00-05:00",
            ],
            "--usage-limit",
        ),
        (
            &[
                "session",
                "stop",
                "5-build-1",
                "--usage-limit",
                "--resets",
                "3pm",
            ],
            "give a time such as 2026-12-06T03:00:00-05:00",
        ),
    ] {
        let out = ns_out(&repo, &path, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(why), "{args:?}: {err}");
    }
    let unknown = ns_out(
        &repo,
        &path,
        &["session", "stop", "5-build-1", "--usage-limit"],
    );
    assert_eq!(unknown.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("there is no such offer"));
}

/// Changes a tracked file and adds one during the claimed verify offer of a run at `extra`, then
/// has `stop` end the session, and checks the workspace is put back and the run reaches `done`.
fn changed_then_stopped_check(extra: &[&str], stop: &dyn Fn(&Repo, &str, &mut Watched)) {
    let (repo, path, mut run) = at_verify(&Fakes::passing(), extra);
    let id = "5-verify-1";
    assert!(ns_out(&repo, &path, &["session", "start", id])
        .status
        .success());
    let ws = repo.workspace("5");
    std::fs::write(ws.join("thing.txt"), "changed\n").unwrap();
    std::fs::write(ws.join("stray.txt"), "stray\n").unwrap();
    stop(&repo, &path, &mut run);
    assert_eq!(
        std::fs::read_to_string(ws.join("thing.txt")).unwrap(),
        "thing\n"
    );
    assert!(!ws.join("stray.txt").exists());
    assert!(ws.join(".ns/5/build.md").exists());
    let (seen, ok) = run.rest(&repo, &path);
    assert!(ok, "{seen:?}");
    assert_eq!(
        seen.last().unwrap(),
        &json!({"unit": 5, "from": "clean_up", "to": "done", "to_attempt": 1})
    );
}

#[test]
fn a_check_given_up_after_changing_files_is_put_back_and_the_next_attempt_can_pass() {
    changed_then_stopped_check(&[], &|repo, path, run| {
        let out = ns_out(repo, path, &["session", "stop", "5-verify-1", "--give-up"]);
        assert!(out.status.success(), "{out:?}");
        verify_went_wrong_check(run);
        offer_run(repo, path, "5-verify-2", Some("sub-model"));
    });
}

#[test]
fn a_check_timed_out_after_changing_files_is_put_back_and_the_next_attempt_can_pass() {
    // Long enough for the fake build to end in time on a slow machine.
    changed_then_stopped_check(&["--harness-timeout-seconds", "5"], &|repo, path, run| {
        verify_went_wrong_check(run);
        offer_run(repo, path, "5-verify-2", Some("sub-model"));
    });
}

#[test]
fn a_check_at_a_usage_limit_after_changing_files_is_put_back_and_offered_again() {
    changed_then_stopped_check(&[], &|repo, path, run| {
        let args = [
            "session",
            "stop",
            "5-verify-1",
            "--usage-limit",
            "--resets",
            "2000-01-01T00:00:00Z",
        ];
        let out = ns_out(repo, path, &args);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(run.offer(), "5-verify-1");
        offer_run(repo, path, "5-verify-1", Some("sub-model"));
    });
}

#[test]
fn start_of_a_check_says_it_must_leave_the_workspace_as_it_found_it() {
    let (repo, path, run) = at_verify(&Fakes::passing(), &[]);
    let out = ns_out(&repo, &path, &["session", "start", "5-verify-1"]);
    assert!(out.status.success());
    let brief = String::from_utf8(out.stdout).unwrap();
    let line = "This session may run what changes files, but must leave the workspace as it \
                found it: a change is put back, and the session fails.\n";
    assert!(brief.contains(line), "{brief}");
    run.kill();
}
