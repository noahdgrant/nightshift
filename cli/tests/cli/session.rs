//! `ns unit run --supervised` and the `ns session` verbs, driven by a fake supervisor that runs
//! each offer with the fake `claude` of `run.rs`.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};

use assert_cmd::cargo::cargo_bin;
use serde_json::{json, Value};

use crate::common::Repo;
use crate::run::{
    codeowners_set, grades, lines, manifest_set, run_args, run_with, status_ask_check,
    status_leave_out, tools, BuildCommits, Fakes, Summary,
};

/// `ns` with `args`, run in the repository with `path`, its stdout and stderr piped.
pub fn ns(repo: &Repo, path: &str, args: &[&str]) -> Command {
    repo.main_publish_first();
    let mut cmd = Command::new(cargo_bin("ns"));
    cmd.args(args)
        .env("PATH", path)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        // Where the fake supervisor saves its sessions, and never the person's own.
        .env("CLAUDE_CONFIG_DIR", claude_config(repo))
        .current_dir(&repo.path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

fn claude_config(repo: &Repo) -> PathBuf {
    repo.path.parent().unwrap().join("claude")
}

/// What the fake supervisor saves of a session it runs.
#[derive(Clone, Copy)]
enum Saves {
    /// A Claude Code subagent's transcript, holding the token `ns session start` printed.
    Transcript,
    /// Nothing, as a harness `ns` cannot read.
    Nothing,
}

/// The tokens each saved session records, and the model.
const SAVED_MODEL: &str = "claude-sub-5-5";
const SAVED_TOKENS: [u64; 4] = [11, 22, 33, 44];

/// Saves, as Claude Code saves a subagent's session, a transcript of the offer `id` holding
/// `token`, at `name` under the parent session's folder, and returns its path.
fn transcript_save(repo: &Repo, id: &str, token: &str, name: &str) -> PathBuf {
    let [i, o, r, w] = SAVED_TOKENS;
    let lines = [
        json!({"type": "user", "isSidechain": true, "message": {"role": "user", "content": format!("Run the offer {id}.")}}),
        json!({"type": "assistant", "isSidechain": true, "message": {
            "id": "m1", "model": SAVED_MODEL, "role": "assistant",
            "content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": format!("ns session start {id}")}}],
            "usage": {"input_tokens": i - 1, "output_tokens": o - 2, "cache_read_input_tokens": r - 3, "cache_creation_input_tokens": w - 4}}}),
        json!({"type": "user", "isSidechain": true, "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "t1", "content": format!("# Session {id}\n\ntoken: {token}")}]}}),
        json!({"type": "assistant", "isSidechain": true, "message": {
            "id": "m2", "model": SAVED_MODEL, "role": "assistant",
            "content": [{"type": "text", "text": format!("Ran {id}.")}],
            "usage": {"input_tokens": 1, "output_tokens": 2, "cache_read_input_tokens": 3, "cache_creation_input_tokens": 4}}}),
    ];
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    let path = claude_config(repo)
        .join("projects/-repo/supervisor/subagents")
        .join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path
}

/// The token `ns session start` printed in `brief`.
fn token_of(brief: &str) -> String {
    let at = brief.find("ns-session-").expect(brief);
    brief[at..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect()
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
pub fn ns_with_input(repo: &Repo, path: &str, args: &[&str], input: &[u8]) -> std::process::Output {
    let mut child = ns(repo, path, args).stdin(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

/// What a supervisor's subagent does with the offer `id`: it starts the offer, hands what that
/// printed to the fake `claude` in the workspace, saves its transcript, and ends the offer with
/// its reply, naming `model` when there is one.
pub fn offer_run(repo: &Repo, path: &str, id: &str, model: Option<&str>) {
    offer_run_saving(repo, path, id, model, Saves::Transcript);
}

/// As `offer_run`, saving what `saves` says.
fn offer_run_saving(repo: &Repo, path: &str, id: &str, model: Option<&str>, saves: Saves) {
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
    let mut reply = claude.wait_with_output().unwrap().stdout;
    // A subagent replies with its words, not with the stream a headless session prints.
    if let Ok(event) = serde_json::from_slice::<Value>(&reply) {
        if let Some(said) = event["result"].as_str() {
            reply = said.as_bytes().to_vec();
        }
    }
    if let Saves::Transcript = saves {
        transcript_save(repo, id, &token_of(&brief), &format!("agent-{id}.jsonl"));
    }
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
    supervise_ending(repo, path, run, Some("sub-model"), Saves::Transcript)
}

/// As `supervise`, ending each offer with `model` and saving what `saves` says.
fn supervise_ending(
    repo: &Repo,
    path: &str,
    mut run: Child,
    model: Option<&str>,
    saves: Saves,
) -> (Vec<Value>, bool) {
    let mut seen = Vec::new();
    for line in BufReader::new(run.stdout.take().unwrap()).lines() {
        let line: Value = serde_json::from_str(&line.unwrap()).unwrap();
        if let Some(id) = line["offer"].as_str() {
            offer_run_saving(repo, path, id, model, saves);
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
    codeowners_set(&repo, "*\n");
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
    transcripts_kept_check(&repo, &path, &seen, 5, 0);
}

/// Checks that `known` sessions of unit 5 kept the transcript the fake supervisor saved, and
/// `unknown` were kept without one: `ns unit log` shows the first build's, the `session end` line
/// and the grade of each carry its tokens and model, and `ns unit show` totals the tokens.
fn transcripts_kept_check(repo: &Repo, path: &str, seen: &[Value], known: u64, unknown: u64) {
    let log = run_args(
        repo,
        path,
        &["unit", "log", "5", "--state", "build", "--last"],
    )
    .success();
    let shown = String::from_utf8_lossy(&log.get_output().stdout).into_owned();
    assert!(
        shown.starts_with(&format!(
            "== build 1 ({SAVED_MODEL}) ==\n> Bash: ns session start 5-build-1\n"
        )),
        "{shown}"
    );
    assert!(shown.ends_with("Ran 5-build-1.\n\n"), "{shown}");
    let [input, output, cache_read, cache_write] = SAVED_TOKENS;
    let tokens = json!({"input": input, "output": output, "cache_read": cache_read, "cache_write": cache_write});
    let ends: Vec<_> = seen
        .iter()
        .filter(|l| l["session"] == "end" && l["model"] == SAVED_MODEL)
        .collect();
    assert_eq!(ends.len() as u64, known, "{seen:?}");
    for end in ends {
        assert_eq!(end["tokens"], tokens, "{end}");
    }
    let graded = grades(repo)[0]["sessions"].as_array().unwrap().clone();
    assert_eq!(graded.len() as u64, known + unknown, "{graded:?}");
    let (with, without): (Vec<_>, Vec<_>) = graded.iter().partition(|s| !s["tokens"].is_null());
    assert_eq!(with.len() as u64, known, "{graded:?}");
    for session in with {
        assert_eq!(session["model"], SAVED_MODEL, "{session}");
        assert_eq!(session["tokens"], tokens, "{session}");
    }
    assert_eq!(without.len() as u64, unknown, "{graded:?}");
    let show = run_args(repo, path, &["unit", "show", "5"]).success();
    let shown: Value = serde_json::from_slice(&show.get_output().stdout).unwrap();
    let mut total = shown["tokens"].clone();
    total.as_object_mut().unwrap().remove("by_state");
    assert_eq!(
        total,
        json!({
            "known": known, "unknown": unknown,
            "input": input * known, "output": output * known,
            "cache_read": cache_read * known, "cache_write": cache_write * known,
        })
    );
}

#[test]
fn a_session_whose_transcript_is_not_found_still_counts_with_the_model_it_was_ended_with() {
    let repo = Repo::new();
    codeowners_set(&repo, "*\n");
    let path = tools(&repo, &Fakes::passing());
    let run = supervised_spawn(&repo, &path, &["--gates", "auto", "--merge"]);
    let (seen, ok) = supervise_ending(&repo, &path, run, Some("sub-model"), Saves::Nothing);
    assert!(ok, "{seen:?}");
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
            {"state": "build", "model": "sub-model", "effort": null, "tokens": null},
            {"state": "review", "model": "sub-model", "effort": null, "tokens": null},
            {"state": "review", "model": "sub-model", "effort": null, "tokens": null},
            {"state": "review", "model": "sub-model", "effort": null, "tokens": null},
            {"state": "retrospective", "model": "sub-model", "effort": null, "tokens": null},
        ])
    );
}

#[test]
fn a_session_ended_without_a_model_is_kept_with_none() {
    let repo = Repo::new();
    codeowners_set(&repo, "*\n");
    let path = tools(&repo, &Fakes::passing());
    // Every task asks for `fable`, so a fallback to the task's model would show.
    let run = supervised_spawn(
        &repo,
        &path,
        &["--gates", "auto", "--merge", "--model", "fable"],
    );
    let (seen, ok) = supervise_ending(&repo, &path, run, None, Saves::Nothing);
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
            {"state": "build", "model": null, "effort": null, "tokens": null},
            {"state": "review", "model": null, "effort": null, "tokens": null},
            {"state": "review", "model": null, "effort": null, "tokens": null},
            {"state": "review", "model": null, "effort": null, "tokens": null},
            {"state": "retrospective", "model": null, "effort": null, "tokens": null},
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

pub fn ns_out(repo: &Repo, path: &str, args: &[&str]) -> std::process::Output {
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
        "effort": null,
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
         `ns session end` keeps this session's transcript, which it finds by this session's \
         token: {token}\n\n\
         ## Your prompt\n\n",
        token = token_of(&brief),
    );
    assert!(brief.starts_with(&head), "{brief}");
    assert!(brief.contains("Add a thing"), "{brief}");
}

#[test]
fn start_prints_the_run_env_of_the_unit_for_the_session_to_export() {
    let repo = Repo::new();
    manifest_set(
        &repo,
        "[run.env]\nSEEN = \"{unit} {workspace}\"\nQUOTED = \"it's\"\n",
    );
    let path = tools(&repo, &Fakes::passing());
    let id = offer_left(&repo, &path, "5");
    let out = ns_out(&repo, &path, &["session", "start", &id]);
    assert!(out.status.success());
    let brief = String::from_utf8(out.stdout).unwrap();
    let workspace = repo.workspace("5").display().to_string();
    let section = format!(
        "- Push nothing, and change no branch.\n\n\
         ## Environment\n\n\
         Run every command of this session with these variables set, as `ns` sets them on a \
         unit's sessions: export them in each shell before anything else.\n\n    \
         export QUOTED='it'\\''s'\n    \
         export SEEN='5 {workspace}'\n\n\
         ## How to finish\n"
    );
    assert!(brief.contains(&section), "{brief}");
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
    assert_eq!(second.last().unwrap()["waiting"], "review");
    let list = ns_out(&repo, &path, &["session", "list"]);
    assert!(list.status.success() && list.stdout.is_empty(), "{list:?}");
}

/// What a supervised run printed up to its first offer, and what `ns unit wait`, `ns session list`,
/// `ns session show`, `ns unit list` and `ns unit show` then print of it.
pub struct Offered {
    pub run: Vec<Value>,
    pub wait: Vec<u8>,
    pub list: Vec<u8>,
    pub show: Vec<u8>,
    pub unit_list: Vec<u8>,
    pub unit_show: Vec<u8>,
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
        unit_list: ns_out(&repo, &path, &["unit", "list"]).stdout,
        unit_show: ns_out(&repo, &path, &["unit", "show", "5"]).stdout,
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
/// offer. Returns the run, waiting on the offer of the session that proves the
/// requirements, whose id is `5-review-1`.
fn at_review(fakes: &Fakes, extra: &[&str]) -> (Repo, String, Watched) {
    at_review_with(fakes, extra, "")
}

/// [`at_review`] in a repository whose `nightshift.toml` also holds `manifest`.
fn at_review_with(fakes: &Fakes, extra: &[&str], manifest: &str) -> (Repo, String, Watched) {
    let repo = Repo::new();
    manifest_set(&repo, manifest);
    codeowners_set(&repo, "*\n");
    let path = tools(&repo, fakes);
    let mut args = vec!["--gates", "auto", "--merge"];
    args.extend(extra);
    let mut run = Watched::new(supervised_spawn(&repo, &path, &args));
    assert_eq!(run.offer(), "5-build-1");
    offer_run(&repo, &path, "5-build-1", Some("sub-model"));
    assert_eq!(run.offer(), "5-review-1");
    (repo, path, run)
}

/// The move of a review that went wrong in its first attempt.
fn review_went_wrong(line: &Value) -> bool {
    line.get("from") == Some(&json!("review")) && line.get("reason") == Some(&json!("went_wrong"))
}

/// Checks that the review went wrong, and that the run offered its first session again as session 2.
fn review_went_wrong_check(run: &mut Watched) {
    let moved = run.until(review_went_wrong);
    assert_eq!(moved["to"], "review", "{moved}");
    assert_eq!(moved["to_attempt"], 2, "{moved}");
    assert_eq!(run.offer(), "5-review-2");
}

const TURNED_DOWN: &str = "the reply does not end with a verdict line";

#[test]
fn a_reply_with_no_verdict_or_no_evidence_is_turned_down_and_one_with_both_goes_on() {
    let (repo, path, run) = at_review(&Fakes::passing(), &[]);
    let id = "5-review-1";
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
    assert_eq!(second.status.code(), Some(1));
    let err = String::from_utf8_lossy(&second.stderr);
    assert!(err.contains("exactly one line `EVIDENCE: PASS`"), "{err}");
    let third = ns_with_input(
        &repo,
        &path,
        &["session", "end", id],
        b"### R1\nPASS\n\nEVIDENCE: PASS\n\nVERDICT: PASS\n",
    );
    assert!(third.status.success(), "{third:?}");
    let (seen, ok) = run.rest(&repo, &path);
    assert!(ok, "{seen:?}");
    assert!(!seen.iter().any(review_went_wrong), "{seen:?}");
    assert_eq!(
        seen.last().unwrap(),
        &json!({"unit": 5, "from": "clean_up", "to": "done", "to_attempt": 1})
    );
}

#[test]
fn a_check_reply_turned_down_three_times_fails_the_session_and_the_review_goes_wrong() {
    let (repo, path, mut run) = at_review(&Fakes::passing(), &[]);
    let id = "5-review-1";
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
    review_went_wrong_check(&mut run);
    run.kill();
}

#[test]
fn a_build_that_left_two_commits_gets_a_squash_offer_and_passes() {
    let repo = Repo::new();
    codeowners_set(&repo, "*\n");
    let fakes = Fakes {
        build_commits: BuildCommits::TwoUntilTold,
        ..Fakes::passing()
    };
    let path = tools(&repo, &fakes);
    let run = supervised_spawn(&repo, &path, &["--gates", "auto", "--merge"]);
    let (seen, ok) = supervise(&repo, &path, run);
    assert!(ok, "{seen:?}");
    let offers: Vec<_> = seen.iter().filter_map(|l| l["offer"].as_str()).collect();
    assert_eq!(offers[..3], ["5-build-1", "5-build-2", "5-review-1"]);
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
    let (repo, path, mut run) = at_review(&Fakes::passing(), &["--harness-timeout-seconds", "5"]);
    assert!(ns_out(&repo, &path, &["session", "start", "5-review-1"])
        .status
        .success());
    review_went_wrong_check(&mut run);
    let late = ns_with_input(
        &repo,
        &path,
        &["session", "end", "5-review-1"],
        b"### R1\nPASS\n\nEVIDENCE: PASS\n\nVERDICT: PASS\n",
    );
    assert_eq!(late.status.code(), Some(1));
    let err = String::from_utf8_lossy(&late.stderr);
    assert!(err.contains("its time ran out"), "{err}");
    run.kill();
}

#[test]
fn a_read_only_session_that_changed_files_fails_and_the_workspace_is_put_back() {
    let (repo, path, mut run) = at_review(&Fakes::passing(), &[]);
    let id = "5-review-1";
    assert!(ns_out(&repo, &path, &["session", "start", id])
        .status
        .success());
    let ws = repo.workspace("5");
    std::fs::write(ws.join("thing.txt"), "changed\n").unwrap();
    std::fs::write(ws.join("stray.txt"), "stray\n").unwrap();
    let out = ns_with_input(
        &repo,
        &path,
        &["session", "end", id],
        b"### R1\nPASS\n\nEVIDENCE: PASS\n\nVERDICT: PASS\n",
    );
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
    review_went_wrong_check(&mut run);
    run.kill();
}

#[test]
fn a_session_given_up_fails_and_the_review_goes_wrong() {
    let (repo, path, mut run) = at_review(&Fakes::passing(), &[]);
    let id = "5-review-1";
    assert!(ns_out(&repo, &path, &["session", "start", id])
        .status
        .success());
    let out = ns_out(&repo, &path, &["session", "stop", id, "--give-up"]);
    assert!(out.status.success(), "{out:?}");
    review_went_wrong_check(&mut run);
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

/// Changes a tracked file and adds one during the claimed review offer of a run at `extra`, then
/// has `stop` end the session, and checks the workspace is put back and the run reaches `done`.
fn changed_then_stopped_check(extra: &[&str], stop: &dyn Fn(&Repo, &str, &mut Watched)) {
    let (repo, path, mut run) = at_review(&Fakes::passing(), extra);
    let id = "5-review-1";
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
        let out = ns_out(repo, path, &["session", "stop", "5-review-1", "--give-up"]);
        assert!(out.status.success(), "{out:?}");
        review_went_wrong_check(run);
        offer_run(repo, path, "5-review-2", Some("sub-model"));
    });
}

#[test]
fn a_check_timed_out_after_changing_files_is_put_back_and_the_next_attempt_can_pass() {
    // Long enough for the fake build to end in time on a slow machine.
    changed_then_stopped_check(&["--harness-timeout-seconds", "5"], &|repo, path, run| {
        review_went_wrong_check(run);
        offer_run(repo, path, "5-review-2", Some("sub-model"));
    });
}

#[test]
fn a_check_at_a_usage_limit_after_changing_files_is_put_back_and_offered_again() {
    changed_then_stopped_check(&[], &|repo, path, run| {
        let args = [
            "session",
            "stop",
            "5-review-1",
            "--usage-limit",
            "--resets",
            "2000-01-01T00:00:00Z",
        ];
        let out = ns_out(repo, path, &args);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(run.offer(), "5-review-1");
        offer_run(repo, path, "5-review-1", Some("sub-model"));
    });
}

#[test]
fn start_of_a_check_says_it_must_leave_the_workspace_as_it_found_it() {
    let (repo, path, run) = at_review(&Fakes::passing(), &[]);
    let out = ns_out(&repo, &path, &["session", "start", "5-review-1"]);
    assert!(out.status.success());
    let brief = String::from_utf8(out.stdout).unwrap();
    let line = "This session may run what changes files, but must leave the workspace as it \
                found it: a change is put back, and the session fails.\n";
    assert!(brief.contains(line), "{brief}");
    run.kill();
}

#[test]
fn an_end_whose_transcript_ns_cannot_read_is_refused_and_changes_nothing() {
    let (repo, path, run) = at_review(&Fakes::passing(), &[]);
    let id = "5-review-1";
    let started = ns_out(&repo, &path, &["session", "start", id]);
    assert!(started.status.success());
    let token = token_of(&String::from_utf8(started.stdout).unwrap());
    let garbled = claude_config(&repo).join("projects/-repo/supervisor/subagents/agent-x.jsonl");
    std::fs::create_dir_all(garbled.parent().unwrap()).unwrap();
    std::fs::write(&garbled, format!("garbled {token}\n")).unwrap();
    let file = offers_dir(&repo).join(format!("{id}.json"));
    let before = std::fs::read(&file).unwrap();
    let out = ns_with_input(
        &repo,
        &path,
        &["session", "end", id],
        b"### R1\nPASS\n\nEVIDENCE: PASS\n\nVERDICT: PASS\n",
    );
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains(&format!(
            "the session's transcript, {}, is in a format ns cannot read",
            garbled.display()
        )),
        "{err}"
    );
    assert_eq!(std::fs::read(&file).unwrap(), before);
    std::fs::remove_file(&garbled).unwrap();
    transcript_save(&repo, id, &token, "agent-y.jsonl");
    let ended = ns_with_input(
        &repo,
        &path,
        &["session", "end", id],
        b"### R1\nPASS\n\nEVIDENCE: PASS\n\nVERDICT: PASS\n",
    );
    assert!(ended.status.success(), "{ended:?}");
    let (seen, ok) = run.rest(&repo, &path);
    assert!(ok, "{seen:?}");
    transcripts_kept_check(&repo, &path, &seen, 5, 0);
}

#[test]
fn a_whole_unit_reaches_done_through_a_reply_turned_down_a_lease_run_out_and_a_usage_limit() {
    // Long enough for the fake build to end in time on a slow machine.
    let (repo, path, mut run) = at_review(&Fakes::passing(), &["--harness-timeout-seconds", "5"]);
    // The first session has its reply turned down, then holds its lease until it runs out.
    let id = "5-review-1";
    assert!(ns_out(&repo, &path, &["session", "start", id])
        .status
        .success());
    let turned = ns_with_input(&repo, &path, &["session", "end", id], b"checked it\n");
    assert_eq!(turned.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&turned.stderr).contains(TURNED_DOWN));
    review_went_wrong_check(&mut run);
    // The second meets a usage limit, and is offered again under its own id once it resets.
    let id = "5-review-2";
    assert!(ns_out(&repo, &path, &["session", "start", id])
        .status
        .success());
    let args = [
        "session",
        "stop",
        id,
        "--usage-limit",
        "--resets",
        "2000-01-01T00:00:00Z",
    ];
    let limited = ns_out(&repo, &path, &args);
    assert!(limited.status.success(), "{limited:?}");
    assert_eq!(run.offer(), id);
    offer_run(&repo, &path, id, Some("sub-model"));
    let (seen, ok) = run.rest(&repo, &path);
    assert!(ok, "{seen:?}");
    assert_eq!(
        seen.last().unwrap(),
        &json!({"unit": 5, "from": "clean_up", "to": "done", "to_attempt": 1})
    );
    // Build, the second proof, two more reviews and the retrospective kept what they saved; the
    // proof that ran out of time is kept with nothing, and the one at the usage limit not at all.
    transcripts_kept_check(&repo, &path, &seen, 5, 1);
}

#[test]
fn unit_list_names_the_offer_a_unit_waits_on_and_whether_it_is_claimed() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    let unit_of = |repo: &Repo| {
        let out = ns_out(repo, &path, &["unit", "list"]);
        assert!(out.status.success(), "{out:?}");
        let listed: Value = serde_json::from_slice(&out.stdout).unwrap();
        listed["units"]
            .as_array()
            .unwrap()
            .iter()
            .find(|u| u["unit"] == 5)
            .cloned()
            .unwrap()
    };
    assert!(unit_of(&repo).get("offer").is_none());
    let id = offer_left(&repo, &path, "5");
    assert_eq!(
        unit_of(&repo)["offer"],
        json!({"id": "5-build-1", "claimed": false})
    );
    assert!(ns_out(&repo, &path, &["session", "start", &id])
        .status
        .success());
    assert_eq!(
        unit_of(&repo)["offer"],
        json!({"id": "5-build-1", "claimed": true})
    );
}

/// The ids of the offers `ns session list` shows, in the order it prints them.
fn listed(repo: &Repo, path: &str) -> Vec<String> {
    let out = ns_out(repo, path, &["session", "list"]);
    assert!(out.status.success(), "{out:?}");
    lines(&out.stdout)
        .iter()
        .map(|l| l["offer"].as_str().unwrap().to_string())
        .collect()
}

/// A supervised run, its build run and its requirements proven, waiting on the first of the review
/// sessions that run after that.
fn at_batch(fakes: &Fakes, extra: &[&str]) -> (Repo, String, Watched) {
    let (repo, path, run) = at_review(fakes, extra);
    offer_run(&repo, &path, "5-review-1", Some("sub-model"));
    (repo, path, run)
}

/// Reads the offers a batch of review sessions numbered `numbers` makes, and checks
/// `ns session list` shows them all, open together.
fn batch_of(
    repo: &Repo,
    path: &str,
    run: &mut Watched,
    numbers: std::ops::RangeInclusive<usize>,
) -> Vec<String> {
    let ids: Vec<String> = numbers.map(|n| format!("5-review-{n}")).collect();
    let offered: Vec<String> = ids.iter().map(|_| run.offer()).collect();
    assert_eq!(offered, ids);
    assert_eq!(listed(repo, path), ids);
    ids
}

fn review_move(seen: &[Value]) -> Value {
    seen.iter()
        .find(|l| l["from"] == "review")
        .unwrap_or_else(|| panic!("no move out of review: {seen:?}"))
        .clone()
}

#[test]
fn a_supervised_review_offers_the_sessions_that_follow_the_proof_at_once_and_passes_whatever_order_they_end_in(
) {
    let (repo, path, mut run) = at_batch(&Fakes::passing(), &[]);
    let ids = batch_of(&repo, &path, &mut run, 2..=3);
    for id in ids.iter().rev() {
        offer_run(&repo, &path, id, Some("sub-model"));
    }
    let (seen, ok) = run.rest(&repo, &path);
    assert!(ok, "{seen:?}");
    let moved = review_move(&seen);
    assert_eq!(
        (&moved["to"], &moved["verdict"]),
        (&json!("ship"), &json!("PASS"))
    );
    assert_eq!(
        moved["sessions"],
        json!([
            {"name": "Behavior", "verdict": "PASS"},
            {"name": "Requirements and tests", "verdict": "PASS"},
            {"name": "Maintainability", "verdict": "PASS"},
        ])
    );
    // Each transcript is kept under the number of its offer.
    transcripts_kept_check(&repo, &path, &seen, 5, 0);
}

/// Runs the offer numbered `n`, which asks a session that failed whether what the fake `claude` says
/// before its finding raises one, and checks that a new agent has all it needs to answer.
fn unread_ask(repo: &Repo, path: &str, run: &mut Watched, n: usize) {
    let ids = batch_of(repo, path, run, n..=n);
    offer_run(repo, path, &ids[0], Some("sub-model"));
    let asked = repo.path.parent().unwrap().join("bin/raising.prompt");
    let asked = std::fs::read_to_string(asked).unwrap();
    for needed in [
        "# Write the findings that miss the form",
        "\n\n> reviewed the diff\n\n",
        "# What the session ended on\n\nreviewed the diff\n\n- thing.txt:1 the thing is wrong\n",
        "+thing",
    ] {
        assert!(asked.contains(needed), "{needed}: {asked}");
    }
}

/// The review of a finding whose first two verifiers disagree, with the two review sessions
/// that follow the proof and then those two verifiers ended in the order given (indexes into each batch), and every move the
/// run made.
fn review_with_verifiers(reviews: [usize; 2], verifiers: [usize; 2]) -> Vec<Value> {
    let fakes = Fakes {
        review_fails_in: "Maintainability",
        finding: true,
        verifiers: "ncn",
        ..Fakes::passing()
    };
    let (repo, path, mut run) = at_batch(&fakes, &[]);
    let ids = batch_of(&repo, &path, &mut run, 2..=3);
    for (done, &i) in reviews.iter().enumerate() {
        offer_run(&repo, &path, &ids[i], Some("sub-model"));
        // No verifier is offered while a review session is open.
        if done == 0 {
            assert_eq!(listed(&repo, &path).len(), 1);
        }
    }
    let ids = batch_of(&repo, &path, &mut run, 4..=5);
    for i in verifiers {
        offer_run(&repo, &path, &ids[i], Some("sub-model"));
    }
    // The third is offered only now that the first two disagree.
    let ids = batch_of(&repo, &path, &mut run, 6..=6);
    offer_run(&repo, &path, &ids[0], Some("sub-model"));
    // Its only finding is rejected, so the text before it decides.
    unread_ask(&repo, &path, &mut run, 7);
    let (seen, ok) = run.rest(&repo, &path);
    assert!(ok, "{seen:?}");
    seen.into_iter()
        .filter(|l| l.get("from").is_some())
        .map(|mut l| {
            // What differs between two runs by the clock and the temporary directory alone.
            for field in ["at", "seconds", "tokens", "artifact"] {
                l.as_object_mut().unwrap().remove(field);
            }
            l
        })
        .collect()
}

#[test]
fn the_verifiers_of_a_supervised_review_are_offered_together_and_judged_whatever_order_they_end_in()
{
    let in_order = review_with_verifiers([0, 1], [0, 1]);
    let shuffled = review_with_verifiers([1, 0], [1, 0]);
    let moved = in_order.iter().find(|l| l["from"] == "review").unwrap();
    assert_eq!(
        (&moved["to"], &moved["findings"], &moved["not_confirmed"]),
        (&json!("ship"), &json!(0), &json!(1))
    );
    assert_eq!(in_order, shuffled);
}

#[test]
fn one_review_offer_given_up_does_not_cancel_the_other_and_the_review_goes_wrong() {
    let (repo, path, mut run) = at_batch(&Fakes::passing(), &[]);
    let ids = batch_of(&repo, &path, &mut run, 2..=3);
    assert!(ns_out(&repo, &path, &["session", "start", &ids[1]])
        .status
        .success());
    let out = ns_out(&repo, &path, &["session", "stop", &ids[1], "--give-up"]);
    assert!(out.status.success(), "{out:?}");
    // The other is still there to end, and the run waits for it.
    assert_eq!(listed(&repo, &path), [ids[0].clone()]);
    offer_run(&repo, &path, &ids[0], Some("sub-model"));
    let moved = run.until(|l| l["from"] == "review");
    assert_eq!(moved["reason"], "went_wrong", "{moved}");
    run.kill();
}

#[test]
fn a_verifier_whose_time_runs_out_goes_wrong_as_it_would_alone_and_the_other_ends() {
    let fakes = Fakes {
        review_fails_in: "Maintainability",
        finding: true,
        verifiers: "nnc",
        ..Fakes::passing()
    };
    let (repo, path, mut run) = at_batch(&fakes, &["--harness-timeout-seconds", "5"]);
    let ids = batch_of(&repo, &path, &mut run, 2..=3);
    for id in &ids {
        offer_run(&repo, &path, id, Some("sub-model"));
    }
    let ids = batch_of(&repo, &path, &mut run, 4..=5);
    // Claimed, and never ended.
    assert!(ns_out(&repo, &path, &["session", "start", &ids[0]])
        .status
        .success());
    offer_run(&repo, &path, &ids[1], Some("sub-model"));
    let moved = run.until(|l| l["from"] == "review");
    assert_eq!(moved["reason"], "went_wrong", "{moved}");
    run.kill();
}

#[test]
fn a_usage_limit_on_one_offer_of_a_batch_offers_only_that_one_again_after_the_reset() {
    let (repo, path, mut run) = at_batch(&Fakes::passing(), &[]);
    let ids = batch_of(&repo, &path, &mut run, 2..=3);
    assert!(ns_out(&repo, &path, &["session", "start", &ids[1]])
        .status
        .success());
    let args = [
        "session",
        "stop",
        ids[1].as_str(),
        "--usage-limit",
        "--resets",
        "2000-01-01T00:00:00Z",
    ];
    assert!(ns_out(&repo, &path, &args).status.success());
    // Offers already claimed or open may still end; nothing new is offered meanwhile.
    offer_run(&repo, &path, &ids[0], Some("sub-model"));
    assert_eq!(run.offer(), ids[1]);
    assert_eq!(listed(&repo, &path), [ids[1].clone()]);
    offer_run(&repo, &path, &ids[1], Some("sub-model"));
    let (seen, ok) = run.rest(&repo, &path);
    assert!(ok, "{seen:?}");
    // No attempt was spent: the review moves on at its first one.
    let moved = review_move(&seen);
    assert_eq!(moved["to"], "ship", "{moved}");
    assert!(moved.get("attempt").is_none(), "{moved}");
}

#[test]
fn unit_wait_called_again_after_each_exit_reports_each_offer_of_a_batch_once() {
    let (repo, path, mut run) = at_batch(&Fakes::passing(), &[]);
    let ids = batch_of(&repo, &path, &mut run, 2..=3);
    // The timeout is only a hang guard for the calls that find an offer; the last one has none.
    let wait = |timeout: &str| {
        ns_out(
            &repo,
            &path,
            &["unit", "wait", "--on", "offer", "--timeout", timeout],
        )
    };
    let told: Vec<String> = (0..2)
        .map(|_| {
            let out = wait("120");
            assert_eq!(out.status.code(), Some(0), "{out:?}");
            lines(&out.stdout)[0]["offer"].as_str().unwrap().to_string()
        })
        .collect();
    assert_eq!(told, ids);
    let out = wait("1");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty());
    run.kill();
}

#[test]
fn unit_wait_started_after_an_offer_was_made_again_reports_it() {
    let (repo, path, mut run) = at_batch(&Fakes::passing(), &[]);
    let ids = batch_of(&repo, &path, &mut run, 2..=3);
    let wait = || {
        ns_out(
            &repo,
            &path,
            &["unit", "wait", "--on", "offer", "--timeout", "120"],
        )
    };
    for _ in 0..2 {
        assert_eq!(wait().status.code(), Some(0));
    }
    assert!(ns_out(&repo, &path, &["session", "start", &ids[1]])
        .status
        .success());
    let args = [
        "session",
        "stop",
        ids[1].as_str(),
        "--usage-limit",
        "--resets",
        "2000-01-01T00:00:00Z",
    ];
    assert!(ns_out(&repo, &path, &args).status.success());
    offer_run(&repo, &path, &ids[0], Some("sub-model"));
    // The same id is offered again, and logged before this wait starts.
    assert_eq!(run.offer(), ids[1]);
    let out = wait();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(lines(&out.stdout)[0]["offer"], ids[1].as_str());
    run.kill();
}

/// Two review sessions that each raise a finding, which two verifiers each confirm.
fn two_failing_sessions() -> Fakes {
    Fakes {
        review_fails_in: "\\(Behavior\\|Maintainability\\)",
        finding: true,
        ..Fakes::passing()
    }
}

#[test]
fn the_verifiers_of_two_failing_sessions_are_offered_together_and_the_review_is_as_a_headless_one()
{
    let (repo, path, mut run) =
        at_review_with(&two_failing_sessions(), &[], "[review]\nverifiers = 2\n");
    offer_run(&repo, &path, "5-review-1", Some("sub-model"));
    let ids = batch_of(&repo, &path, &mut run, 2..=3);
    for (done, i) in [1, 0].into_iter().enumerate() {
        offer_run(&repo, &path, &ids[i], Some("sub-model"));
        // No verifier is offered while a review session is open.
        if done == 0 {
            assert_eq!(listed(&repo, &path).len(), 1);
        }
    }
    // One verifier for each of the two findings, then the second of each, as the first confirmed
    // it and a tie would not.
    for numbers in [4..=5, 6..=7] {
        let ids = batch_of(&repo, &path, &mut run, numbers);
        for i in [1, 0] {
            offer_run(&repo, &path, &ids[i], Some("sub-model"));
        }
    }
    let supervised = run.until(|l| l["from"] == "review");
    run.kill();

    let headless_repo = Repo::new();
    manifest_set(&headless_repo, "[review]\nverifiers = 2\n");
    codeowners_set(&repo, "*\n");
    let tools = tools(&headless_repo, &two_failing_sessions());
    let out = run_with(&headless_repo, &tools, &["--merge"])
        .get_output()
        .stdout
        .clone();
    let headless = lines(&out)
        .into_iter()
        .find(|l| l["from"] == "review")
        .unwrap();
    assert_eq!(
        (&supervised["findings"], &supervised["not_confirmed"]),
        (&json!(2), &json!(0))
    );
    for field in ["to", "verdict", "findings", "not_confirmed", "sessions"] {
        assert_eq!(supervised[field], headless[field], "{field}");
    }
}

#[test]
fn a_supervised_ask_for_a_missing_summary_offers_a_new_agent_all_it_needs() {
    let repo = Repo::new();
    let fakes = Fakes {
        summary: Summary::WhenAsked,
        ..Fakes::passing()
    };
    let path = tools(&repo, &fakes);
    let mut run = supervised_spawn(&repo, &path, &["--gates", "auto"]);
    let (_, build) = first_offer(&mut run);
    offer_run(&repo, &path, &build, None);
    let (_, ask) = first_offer(&mut run);
    let brief = ns_with_input(&repo, &path, &["session", "start", &ask], b"");
    run.kill().unwrap();
    run.wait().unwrap();
    let brief = String::from_utf8(brief.stdout).unwrap();
    assert_eq!(ask, "5-build-2");
    for needed in [
        "# Write the missing build summary",
        "# The unit\n\n## ",
        "The branch started at commit ",
        "# The change\n\ndiff --git",
    ] {
        assert!(brief.contains(needed), "{needed}: {brief}");
    }
}

/// Runs each offer of `run` until one asks for a status that was left out, and returns what that one
/// is told.
fn status_ask_offered(repo: &Repo, path: &str, run: &mut Watched) -> String {
    loop {
        let id = run.offer();
        offer_run(repo, path, &id, Some("sub-model"));
        let asked = repo.path.parent().unwrap().join("bin/status.prompt");
        if let Ok(asked) = std::fs::read_to_string(asked) {
            return asked;
        }
    }
}

#[test]
fn a_supervised_ask_for_a_missing_status_offers_a_new_agent_all_it_needs() {
    let fakes = Fakes {
        first_review: "VERDICT: FAIL",
        ..Fakes::passing()
    };
    let (repo, path, mut run) = at_batch(&fakes, &[]);
    status_leave_out(&repo, "F1-shs: Fixed\n");
    let asked = status_ask_offered(&repo, &path, &mut run);
    let needed = [
        "# What the session ended on\n\nLooks fine.\nVERDICT: PASS\n",
        "# Findings from the previous review\n\nreviewed the diff\n",
    ];
    status_ask_check(&asked, &needed);
    let (seen, ok) = run.rest(&repo, &path);
    assert!(ok, "{seen:?}");
}

#[test]
fn a_supervised_ask_after_a_summary_was_rewritten_holds_the_finding_and_the_new_summary() {
    let fakes = Fakes {
        review_fails_in: "Maintainability",
        finding: true,
        fix_in: "summary",
        ..Fakes::passing()
    };
    let (repo, path, mut run) = at_batch(&fakes, &[]);
    status_leave_out(&repo, "F1-shs: Fixed\n");
    let asked = status_ask_offered(&repo, &path, &mut run);
    let needed = [
        "# What the session ended on\n\nThe summary now says what the diff does.\n",
        "- thing.txt:1 the thing is wrong\n",
        "# The build summary\n\nthe summary, rewritten",
    ];
    status_ask_check(&asked, &needed);
    let (seen, ok) = run.rest(&repo, &path);
    assert!(ok, "{seen:?}");
}
