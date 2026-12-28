use crate::common::{script, Repo};
use crate::run::{
    after_merge_results, gh_log, lines, outstanding, proof_undoes_when_told, refused, run,
    run_args, tools, Ci, Fakes, GO_ON,
};

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use assert_cmd::cargo::cargo_bin;

fn bin(repo: &Repo) -> PathBuf {
    repo.path.parent().unwrap().join("bin")
}

/// Makes the first build session hang until it is killed, after writing its pid to `build.pid`.
fn first_build_hangs(repo: &Repo) {
    let bin = bin(repo);
    script(
        &bin,
        "on-build",
        &format!(
            r#"[ -e "{bin}/hung" ] && exit 0; touch "{bin}/hung"; echo $$ > "{bin}/build.pid.new"; mv "{bin}/build.pid.new" "{bin}/build.pid"; exec sleep 600"#,
            bin = bin.display()
        ),
    );
}

/// Starts `ns` with `args` in the background, its stdout piped.
pub fn spawn(repo: &Repo, path: &str, args: &[&str]) -> Child {
    spawn_env(repo, path, &[], args)
}

/// Starts `ns` with `args` and the variables `env` in the background, its stdout piped.
pub fn spawn_env(repo: &Repo, path: &str, env: &[(&str, &Path)], args: &[&str]) -> Child {
    Command::new(cargo_bin("ns"))
        .args(args)
        .envs(env.iter().copied())
        .env("PATH", path)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .current_dir(&repo.path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Waits for the hung build to have started and returns its pid.
fn hung_build(repo: &Repo) -> u32 {
    pid_written(repo, "build.pid")
}

/// Waits for a hung session to write its pid to `name` and returns it. The test binary's own
/// timeout is the hang guard.
fn pid_written(repo: &Repo, name: &str) -> u32 {
    let file = bin(repo).join(name);
    loop {
        if let Ok(pid) = std::fs::read_to_string(&file) {
            return pid.trim().parse().unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Whether the process `pid` is gone, or a zombie nobody has reaped yet.
pub fn gone(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |stat| {
        stat.rsplit(") ").next().unwrap().starts_with('Z')
    })
}

fn run_log(repo: &Repo) -> Vec<serde_json::Value> {
    let file = repo.path.join(".git/ns/runs.jsonl");
    lines(&std::fs::read(file).unwrap_or_default())
}

fn stop(repo: &Repo, path: &str) -> assert_cmd::assert::Assert {
    run_args(repo, path, &["unit", "stop", "5"])
}

fn ns_dir(repo: &Repo) -> PathBuf {
    repo.path.join(".git/ns")
}

/// Runs unit 5 until its build session hangs and stops it. Returns what the run and `ns unit stop`
/// printed.
pub fn stopped_in_build() -> (Vec<u8>, Vec<u8>) {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    first_build_hangs(&repo);
    let ns = spawn(&repo, &path, &["unit", "run", "5", "--gates", "auto"]);
    hung_build(&repo);
    let asked = stop(&repo, &path).success().get_output().stdout.clone();
    (ns.wait_with_output().unwrap().stdout, asked)
}

/// Makes the session that proves the requirements hang, after writing its pid to `prove.pid`.
fn proof_hangs(repo: &Repo) {
    let hang = format!(
        r#"echo $$ > "{0}/prove.pid.new"; mv "{0}/prove.pid.new" "{0}/prove.pid"; exec sleep 600"#,
        bin(repo).display()
    );
    script(&bin(repo), "on-prove", &hang);
}

/// A unit whose run was killed with SIGKILL in `review`, and the `PATH` of fakes that pass.
fn killed_in_review() -> (Repo, String) {
    let repo = Repo::new();
    let fakes = Fakes {
        labels: r#"[{"name":"status:ready-for-agent"}]"#,
        labels_follow_edits: true,
        ..Fakes::passing()
    };
    let path = tools(&repo, &fakes);
    proof_hangs(&repo);
    let mut ns = spawn(&repo, &path, &["unit", "run", "5", "--gates", "auto"]);
    let session = pid_written(&repo, "prove.pid");
    ns.kill().unwrap();
    ns.wait().unwrap();
    let session = session.to_string();
    let killed = Command::new("kill").args(["-9", &session]).status();
    assert!(killed.unwrap().success());
    proof_undoes_when_told(&repo);
    (repo, path)
}

/// What `--attention` says to run for unit 5, and what `ns unit show` does.
fn told_to_run(repo: &Repo, path: &str) -> [serde_json::Value; 2] {
    let print = |args: &[&str]| {
        let out = run_args(repo, path, args).success();
        lines(&out.get_output().stdout)[0].clone()
    };
    let listed = print(&["unit", "list", "--attention", "--json"]);
    assert_eq!(listed["action"], "stale", "{listed}");
    [
        listed["where"].clone(),
        print(&["unit", "show", "5"])["next"].clone(),
    ]
}

#[test]
fn an_edit_to_a_unit_whose_run_was_killed_in_review_is_refused_and_kept() {
    let (repo, path) = killed_in_review();
    let edit = repo.workspace("5").join("repair.txt");
    std::fs::write(&edit, "repaired\n").unwrap();
    assert_eq!(told_to_run(&repo, &path), [GO_ON, GO_ON]);
    refused(run(&repo, &path));
    refused(run(&repo, &path));
    assert!(edit.exists());
}

#[test]
fn a_unit_whose_run_was_killed_in_review_with_nothing_changed_resumes_there() {
    let (repo, path) = killed_in_review();
    assert_eq!(
        told_to_run(&repo, &path),
        ["ns unit run 5", "ns unit run 5"]
    );
    let out = run(&repo, &path).success();
    assert_eq!(lines(&out.get_output().stdout)[0]["state"], "review");
}

#[test]
fn an_edit_to_a_unit_stopped_in_review_is_refused_and_kept() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    proof_hangs(&repo);
    let ns = spawn(&repo, &path, &["unit", "run", "5", "--gates", "auto"]);
    pid_written(&repo, "prove.pid");
    stop(&repo, &path).success();
    ns.wait_with_output().unwrap();
    let edit = repo.workspace("5").join("repair.txt");
    std::fs::write(&edit, "repaired\n").unwrap();
    refused(run(&repo, &path));
    assert!(edit.exists());

    // Without it, the unit resumes where it was stopped.
    std::fs::remove_file(&edit).unwrap();
    script(&bin(&repo), "on-prove", "true");
    let out = run(&repo, &path).success();
    assert_eq!(lines(&out.get_output().stdout)[0]["state"], "review");
}

#[test]
fn a_stop_kills_the_build_session_and_the_run_ends_waiting_for_a_human() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    first_build_hangs(&repo);
    let ns = spawn(
        &repo,
        &path,
        &[
            "unit",
            "run",
            "5",
            "--gates",
            "auto",
            "--ci-poll-seconds",
            "0",
            "--harness-timeout-seconds",
            "600",
        ],
    );
    let session = hung_build(&repo);
    let asked = stop(&repo, &path).success();
    assert_eq!(
        lines(&asked.get_output().stdout),
        [serde_json::json!({"unit": 5, "pid": ns.id()})]
    );
    let out = ns.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(gone(session), "the harness session outlived the stop");
    let printed = lines(&out.stdout);
    let stopped = serde_json::json!({"unit": 5, "stopped": "by_request", "state": "build"});
    assert_eq!(printed.last().unwrap(), &stopped);
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains(
            "ns: stopped: unit 5 was stopped by request in build; `ns unit run 5` resumes it there"
        ),
        "{stderr}"
    );
    // Logged, with no move: the unit resumes in `build` and spent no attempt.
    let log = run_log(&repo);
    let mut last = log
        .iter()
        .rfind(|e| e.get("stopped").is_some())
        .unwrap()
        .clone();
    last.as_object_mut().unwrap().remove("at");
    assert_eq!(
        last,
        serde_json::json!({"unit": "5", "stopped": "by_request", "state": "build"})
    );
    assert!(log
        .iter()
        .all(|e| e["to"] != "build" || e["from"] != "build"));
    assert!(log.iter().all(|e| e["to"] != "stuck"));
    let edits: Vec<String> = gh_log(&repo)
        .lines()
        .filter(|l| l.starts_with("issue edit") && l.contains("--add-label"))
        .map(String::from)
        .collect();
    assert!(
        edits
            .last()
            .unwrap()
            .contains("--add-label status:waiting-for-human"),
        "{edits:?}"
    );
    assert!(
        edits.iter().all(|l| !l.contains("status:stuck")),
        "{edits:?}"
    );

    let resumed = run(&repo, &path).success();
    let printed = lines(&resumed.get_output().stdout);
    assert_eq!(printed[0], serde_json::json!({"unit": 5, "state": "build"}));
    let first_move = printed.iter().find(|e| e.get("to").is_some()).unwrap();
    assert_eq!(first_move["from"], "build");
    assert_eq!(first_move["to"], "review");
    assert!(first_move.get("attempt").is_none(), "{first_move}");
}

#[test]
fn a_stop_by_request_is_a_move_a_waiting_supervisor_reports_with_the_state_it_left() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    first_build_hangs(&repo);
    let ns = spawn(
        &repo,
        &path,
        &[
            "unit",
            "run",
            "5",
            "--gates",
            "auto",
            "--harness-timeout-seconds",
            "600",
        ],
    );
    hung_build(&repo);
    stop(&repo, &path).success();
    ns.wait_with_output().unwrap();
    let out = crate::wait::wait(
        &repo,
        &["--since", "0", "--timeout", "0", "--on", "stopped"],
    )
    .success();
    let mut found: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    found.as_object_mut().unwrap().remove("at");
    assert_eq!(
        found,
        serde_json::json!({"move": "stopped", "unit": 5, "title": "Add a thing",
                           "state": "build", "reason": "by_request", "url": ""})
    );
}

fn nothing_changed(repo: &Repo) {
    assert!(!bin(repo).join("gh.log").exists(), "the forge was called");
    assert!(
        !ns_dir(repo).join("runs.jsonl").exists(),
        "the run log was written"
    );
}

#[test]
fn a_stop_on_a_unit_nothing_runs_is_an_error_and_changes_nothing() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    let out = stop(&repo, &path).code(1);
    assert!(out.get_output().stdout.is_empty());
    let stderr = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert_eq!(
        stderr,
        "ns: no process is running unit 5, so nothing was stopped; `ns unit list` shows the units that run\n"
    );
    nothing_changed(&repo);
}

#[test]
fn a_lock_file_left_by_a_crashed_run_is_not_a_process_to_stop() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    let dir = ns_dir(&repo);
    std::fs::create_dir_all(&dir).unwrap();
    // The pid of this test: were the record taken for a holder, the stop would reach it.
    let record = format!("{} 1700000000\n", std::process::id());
    std::fs::write(dir.join("unit-5.lock"), &record).unwrap();
    let out = stop(&repo, &path).code(1);
    let stderr = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(stderr.contains("no process is running unit 5"), "{stderr}");
    nothing_changed(&repo);
    assert_eq!(
        std::fs::read_to_string(dir.join("unit-5.lock")).unwrap(),
        record
    );
}

fn night_summary(repo: &Repo) -> String {
    let dir: &Path = &ns_dir(repo);
    let file = std::fs::read_dir(dir)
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

#[test]
fn a_night_goes_on_to_the_next_unit_after_a_stop_and_does_not_fail_for_it() {
    let repo = Repo::new();
    let fakes = Fakes {
        labels_follow_edits: false,
        units: &[5, 6],
        ..Fakes::passing()
    };
    let path = tools(&repo, &fakes);
    first_build_hangs(&repo);
    let night = spawn(
        &repo,
        &path,
        &[
            "runner",
            "start",
            "--ci-poll-seconds",
            "0",
            "--max-attempts",
            "2",
            "--max-units",
            "2",
            "--harness-timeout-seconds",
            "600",
        ],
    );
    hung_build(&repo);
    stop(&repo, &path).success();
    let out = night.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let printed = lines(&out.stdout);
    let ended: Vec<&serde_json::Value> = printed.iter().filter(|e| e.get("ok").is_some()).collect();
    assert_eq!(ended.len(), 2, "{printed:?}");
    assert_eq!(ended[0]["unit"], 5);
    assert_eq!(ended[1]["unit"], 6);
    assert_eq!(ended[1]["ok"], true, "{printed:?}");
    assert!(printed
        .iter()
        .any(|e| e == &serde_json::json!({"unit": 6, "state": "setup"})));
    // Unit 6 ran its states, so the stop asked of unit 5 did not carry over to it.
    assert!(
        printed
            .iter()
            .any(|e| e["unit"] == 6 && e["from"] == "setup" && e["to"] == "build"),
        "{printed:?}"
    );
    assert!(
        printed
            .iter()
            .all(|e| e["unit"] != 6 || e.get("stopped").is_none()),
        "{printed:?}"
    );
    assert!(printed.iter().all(|e| e["stopped"] != "went_wrong"));
    let summary = night_summary(&repo);
    assert!(
        summary.contains("- #5: a person stopped it; `ns unit run 5` resumes it where it stopped"),
        "{summary}"
    );
}

#[test]
fn a_stop_ends_the_grading_of_a_unit_and_its_session_with_it() {
    let repo = Repo::new();
    crate::run::finished_then(&repo, "merged");
    let path = tools(
        &repo,
        &Fakes {
            retro: "hang",
            ..Fakes::passing()
        },
    );
    let ns = spawn(&repo, &path, &["unit", "grade", "5"]);
    let session = pid_written(&repo, "retro.pid");
    stop(&repo, &path).success();
    let out = ns.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(gone(session), "the harness session outlived the stop");
    let stopped = serde_json::json!({"unit": 5, "stopped": "by_request", "state": "retrospective"});
    assert_eq!(lines(&out.stdout).last().unwrap(), &stopped);
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains(
            "ns: stopped: grading unit 5 was stopped by request; `ns unit grade 5` grades it again"
        ),
        "{stderr}"
    );
    let mut last = run_log(&repo).last().unwrap().clone();
    last.as_object_mut().unwrap().remove("at");
    assert_eq!(
        last,
        serde_json::json!({"unit": "5", "stopped": "by_request", "state": "retrospective"})
    );
}

#[test]
fn a_stopped_after_merge_check_records_nothing_and_the_next_grading_checks() {
    let repo = Repo::new();
    let fakes = outstanding("OUTSTANDING: R2 CONFIRMED listed");
    let path = tools(&repo, &fakes);
    run(&repo, &path).success();
    let bin = bin(&repo);
    std::fs::write(bin.join("merged"), "").unwrap();
    script(
        &bin,
        "on-after-merge",
        &format!(
            r#"echo log > run.log; echo $$ > "{bin}/after.pid.new"; mv "{bin}/after.pid.new" "{bin}/after.pid"; exec sleep 600"#,
            bin = bin.display()
        ),
    );
    let ns = spawn(&repo, &path, &["unit", "grade", "5"]);
    let session = pid_written(&repo, "after.pid");
    stop(&repo, &path).success();
    let out = ns.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(gone(session), "the harness session outlived the stop");
    assert!(after_merge_results(&repo).is_empty());
    assert!(crate::run::grades(&repo).is_empty());
    let calls = std::fs::read_to_string(bin.join("claude.calls")).unwrap();
    assert!(!calls.contains("retrospective "), "{calls}");
    assert!(!repo.workspace("5").join("run.log").exists());

    std::fs::remove_file(bin.join("on-after-merge")).unwrap();
    run_args(&repo, &path, &["unit", "grade", "5"]).success();
    assert_eq!(after_merge_results(&repo)[0]["result"], "confirmed");
}

#[test]
fn a_stop_while_a_unit_is_pruned_keeps_its_workspace_and_branch() {
    let repo = Repo::new();
    crate::run::finished_then(&repo, "merged");
    let path = tools(
        &repo,
        &Fakes {
            retro: "hang",
            ..Fakes::passing()
        },
    );
    let ns = spawn(&repo, &path, &["workspace", "prune"]);
    let session = pid_written(&repo, "retro.pid");
    stop(&repo, &path).success();
    let out = ns.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(gone(session), "the harness session outlived the stop");
    let stopped = serde_json::json!({"unit": 5, "stopped": "by_request", "state": "retrospective"});
    assert!(
        lines(&out.stdout).contains(&stopped),
        "{:?}",
        lines(&out.stdout)
    );
    assert!(
        !lines(&out.stdout).iter().any(|l| l.get("prune").is_some()),
        "{:?}",
        lines(&out.stdout)
    );
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains(
            "ns: unit 5: stopped: grading unit 5 was stopped by request; `ns unit grade 5` grades it again"
        ),
        "{stderr}"
    );
    assert!(repo.workspace("5").is_dir());
    assert!(repo.branches().contains(&"ns/5".to_string()));
    assert!(crate::run::grades(&repo).is_empty());
    let mut last = run_log(&repo).last().unwrap().clone();
    last.as_object_mut().unwrap().remove("at");
    assert_eq!(
        last,
        serde_json::json!({"unit": "5", "stopped": "by_request", "state": "retrospective"})
    );
}

#[test]
fn a_night_whose_last_unit_was_stopped_still_tells_that_it_ended() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    first_build_hangs(&repo);
    let tmp = repo.path.parent().unwrap();
    let told = tmp.join("told");
    let config = tmp.join("machine.toml");
    std::fs::write(
        &config,
        format!(
            "[notify]\ncommand = \"echo $NS_NOTIFY_MOVE >> {}\"\non = [\"night_ended\"]\n",
            told.display()
        ),
    )
    .unwrap();
    let night = spawn_env(
        &repo,
        &path,
        &[("NS_CONFIG", &config)],
        &[
            "runner",
            "start",
            "--ci-poll-seconds",
            "0",
            "--harness-timeout-seconds",
            "600",
        ],
    );
    hung_build(&repo);
    stop(&repo, &path).success();
    let out = night.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{:?} {stderr}", out.status);
    // The command can finish before a kill reaches it, so what `ns` says of it is the proof.
    assert!(!stderr.contains("the notify command failed"), "{stderr}");
    assert_eq!(
        std::fs::read_to_string(&told).unwrap_or_default(),
        "night_ended\n",
        "{stderr}"
    );
}

/// Starts a night of the ready `units`, after `first_build` set up how the first build runs. With
/// one unit, its labels follow the edits `ns` makes.
fn night_of(
    repo: &Repo,
    units: &'static [u64],
    first_build: impl FnOnce(&Repo),
) -> (String, Child) {
    let fakes = Fakes {
        labels_follow_edits: units.len() == 1,
        units,
        ..Fakes::passing()
    };
    let path = tools(repo, &fakes);
    first_build(repo);
    let night = spawn(
        repo,
        &path,
        &[
            "runner",
            "start",
            "--ci-poll-seconds",
            "0",
            "--max-attempts",
            "2",
            "--max-units",
            "2",
            "--harness-timeout-seconds",
            "600",
        ],
    );
    (path, night)
}

fn runner_stop(repo: &Repo, path: &str, args: &[&str]) -> assert_cmd::assert::Assert {
    let mut all = vec!["runner", "stop"];
    all.extend_from_slice(args);
    run_args(repo, path, &all)
}

const STOPPED_AT_ONCE: &str = "the runner was stopped at once, with `ns runner stop --now`, an interrupt or a request to terminate";

/// What a night stopped at once while unit 5 was in `state` leaves: unit 5 with its label back and
/// logged where it stopped, the summary and no lock.
fn stopped_at_once(repo: &Repo, path: &str, night: Child, state: &str) {
    let out = night.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{:?} {stderr}", out.status);
    let printed = lines(&out.stdout);
    let unit_stopped = serde_json::json!({"unit": 5, "stopped": "runner_stop", "state": state});
    assert!(printed.contains(&unit_stopped), "{printed:?}");
    assert_eq!(
        printed.last().unwrap(),
        &serde_json::json!({"stopped": "runner_stop", "reason": STOPPED_AT_ONCE})
    );
    assert!(
        stderr.contains(&format!("ns: unit 5: stopped: unit 5 was stopped with the runner in {state} and left as it was; the next `ns runner start` resumes it there")),
        "{stderr}"
    );
    // Logged with no move, so the next night resumes it in `build`.
    let logged: Vec<serde_json::Value> = run_log(repo)
        .into_iter()
        .filter(|e| e["unit"] == "5")
        .collect();
    let mut last = logged
        .iter()
        .rfind(|e| e.get("stopped").is_some())
        .unwrap()
        .clone();
    last.as_object_mut().unwrap().remove("at");
    assert_eq!(
        last,
        serde_json::json!({"unit": "5", "stopped": "runner_stop", "state": state})
    );
    let edits: Vec<String> = gh_log(repo)
        .lines()
        .filter(|l| l.starts_with("issue edit 5") && l.contains("-label"))
        .map(String::from)
        .collect();
    assert!(
        edits
            .last()
            .unwrap()
            .contains("--add-label status:ready-for-agent"),
        "{edits:?}"
    );
    assert!(
        edits
            .iter()
            .all(|l| !l.contains("status:stuck") && !l.contains("status:waiting-for-human")),
        "{edits:?}"
    );
    let summary = night_summary(repo);
    assert!(
        summary.contains(&format!("\nStopped early: {STOPPED_AT_ONCE}\n")),
        "{summary}"
    );
    assert!(
        summary.contains("## Stopped\n\n- #5: the runner was stopped while it ran; the next `ns runner start` resumes it where it stopped\n"),
        "{summary}"
    );
    // The night let go of its lock, so no runner is left to stop.
    runner_stop(repo, path, &[]).code(1);
}

/// Runs a night whose unit 5 hangs in build and stops it with `ns runner stop --now`. Returns what
/// the night and `ns runner stop` printed.
pub fn runner_stopped_now() -> (Vec<u8>, Vec<u8>) {
    let repo = Repo::new();
    let (path, night) = night_of(&repo, &[5], first_build_hangs);
    hung_build(&repo);
    let asked = runner_stop(&repo, &path, &["--now"])
        .success()
        .get_output()
        .stdout
        .clone();
    (night.wait_with_output().unwrap().stdout, asked)
}

#[test]
fn a_runner_stopped_now_stops_its_unit_and_leaves_it_as_it_was_with_the_summary_written() {
    let repo = Repo::new();
    let (path, night) = night_of(&repo, &[5], first_build_hangs);
    let session = hung_build(&repo);
    let asked = runner_stop(&repo, &path, &["--now"]).success();
    assert_eq!(
        lines(&asked.get_output().stdout),
        [serde_json::json!({"pid": night.id(), "stop": "now", "units": []})]
    );
    stopped_at_once(&repo, &path, night, "build");
    assert!(gone(session), "the harness session outlived the stop");
}

#[test]
fn an_interrupt_or_a_request_to_terminate_ends_the_night_as_a_stop_now_does() {
    for signal in ["INT", "TERM"] {
        let repo = Repo::new();
        let (path, night) = night_of(&repo, &[5], first_build_hangs);
        let session = hung_build(&repo);
        let sent = Command::new("kill")
            .args(["-s", signal, "--", &night.id().to_string()])
            .status()
            .unwrap();
        assert!(sent.success());
        stopped_at_once(&repo, &path, night, "build");
        assert!(gone(session), "the harness session outlived the stop");
    }
}

#[test]
fn a_request_to_terminate_while_the_checks_are_pending_ends_the_night_in_order() {
    let repo = Repo::new();
    let fakes = Fakes {
        ci: Ci::NeverFinishes,
        labels_follow_edits: true,
        units: &[5],
        ..Fakes::passing()
    };
    let path = tools(&repo, &fakes);
    let bin = bin(&repo);
    script(
        &bin,
        "on-pr-checks",
        &format!(
            r#"echo $$ > "{bin}/checks.pid.new"; mv "{bin}/checks.pid.new" "{bin}/checks.pid""#,
            bin = bin.display()
        ),
    );
    // A wait between looks far longer than the test's own timeout, so only a stop ends it.
    let night = spawn(
        &repo,
        &path,
        &["runner", "start", "--ci-poll-seconds", "86400"],
    );
    pid_written(&repo, "checks.pid");
    let sent = Command::new("kill")
        .args(["-s", "TERM", "--", &night.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
    stopped_at_once(&repo, &path, night, "ship");
}

#[test]
fn a_runner_stopped_lets_its_unit_finish_then_starts_no_other() {
    let repo = Repo::new();
    let bin = bin(&repo);
    // The first build waits for `go`, so the stop is asked while the unit runs.
    let (path, night) = night_of(&repo, &[5, 6], |repo| {
        script(
            &bin,
            "on-build",
            &format!(
                r#"[ -e "{bin}/hung" ] && exit 0; touch "{bin}/hung"; echo $$ > "{bin}/build.pid.new"; mv "{bin}/build.pid.new" "{bin}/build.pid"; while [ ! -e "{bin}/go" ]; do sleep 0.05; done"#,
                bin = self::bin(repo).display()
            ),
        )
    });
    hung_build(&repo);
    let asked = runner_stop(&repo, &path, &[]).success();
    assert_eq!(
        lines(&asked.get_output().stdout),
        [serde_json::json!({"pid": night.id(), "stop": "after_unit"})]
    );
    std::fs::write(bin.join("go"), "").unwrap();
    let out = night.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let printed = lines(&out.stdout);
    let ended: Vec<&serde_json::Value> = printed.iter().filter(|e| e.get("ok").is_some()).collect();
    assert_eq!(ended.len(), 1, "{printed:?}");
    assert_eq!(ended[0]["unit"], 5);
    assert_eq!(ended[0]["ok"], true, "{printed:?}");
    assert!(printed.iter().all(|e| e["unit"] != 6), "{printed:?}");
    let reason = "the runner was stopped with `ns runner stop`, once every unit it ran had ended";
    assert_eq!(
        printed.last().unwrap(),
        &serde_json::json!({"stopped": "runner_stop", "reason": reason})
    );
    let summary = night_summary(&repo);
    assert!(
        summary.contains(&format!("\nStopped early: {reason}\n")),
        "{summary}"
    );
}

#[test]
fn a_runner_stop_with_nothing_running_is_an_error_and_changes_nothing() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    let dir = ns_dir(&repo);
    std::fs::create_dir_all(&dir).unwrap();
    // Left by a killed run. The pid is this test's, so a stop that believed the file would reach it.
    let record = format!("{} 1700000000\n", std::process::id());
    std::fs::write(dir.join("unit-5.lock"), record).unwrap();
    for (args, said) in [
        (
            &[][..],
            "ns: no ns runner start is running in this repository, so nothing was stopped\n",
        ),
        (
            &["--now"],
            "ns: no ns runner start is running in this repository and no unit runs or waits to start, so nothing was stopped\n",
        ),
    ] {
        let out = runner_stop(&repo, &path, args).code(1);
        assert!(out.get_output().stdout.is_empty());
        assert_eq!(
            String::from_utf8(out.get_output().stderr.clone()).unwrap(),
            said
        );
    }
    nothing_changed(&repo);
}

/// The labels of a unit triage looks at, and of one troubleshoot looks at, with what `ns` says
/// of a unit whose session ended without an answer.
const SESSIONS: [(&str, &str); 2] = [
    ("[]", "was not triaged"),
    (r#"[{"name":"status:needs-repro"}]"#, "was not troubleshot"),
];

/// Starts a night of units 1 to 3, all labeled `labels`, whose first triage or troubleshoot
/// session waits for `go`, and waits for that session to start. A unit that goes wrong ends the
/// night, so a stop that counted toward the units in a row would show.
fn night_in_session(repo: &Repo, labels: &'static str) -> (String, Child, u32) {
    let fakes = Fakes {
        labels,
        labels_follow_edits: false,
        units: &[1, 2, 3],
        sessions: "w",
        ..Fakes::passing()
    };
    let path = tools(repo, &fakes);
    let night = spawn(
        repo,
        &path,
        &["runner", "start", "--max-failures-in-a-row", "1"],
    );
    let session = pid_written(repo, "session.pid");
    (path, night, session)
}

/// How many triage or troubleshoot sessions the night started.
fn sessions_started(repo: &Repo) -> u32 {
    std::fs::read_to_string(bin(repo).join("sessions"))
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

#[test]
fn a_runner_stopped_now_in_triage_or_troubleshoot_ends_the_night_without_counting_the_session() {
    for (labels, not_done) in SESSIONS {
        let repo = Repo::new();
        let (path, night, session) = night_in_session(&repo, labels);
        runner_stop(&repo, &path, &["--now"]).success();
        let out = night.wait_with_output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{labels}: {:?} {stderr}", out.status);
        assert!(gone(session), "{labels}: the session outlived the stop");
        assert!(stderr.contains(&format!("unit 1 {not_done}")), "{stderr}");
        assert!(!stderr.contains("went wrong"), "{stderr}");
        assert_eq!(sessions_started(&repo), 1, "{labels}");
        assert_eq!(
            lines(&out.stdout).last().unwrap(),
            &serde_json::json!({"stopped": "runner_stop", "reason": STOPPED_AT_ONCE}),
            "{labels}"
        );
    }
}

#[test]
fn a_runner_stopped_in_triage_or_troubleshoot_lets_the_session_finish_then_starts_no_other() {
    for (labels, not_done) in SESSIONS {
        let repo = Repo::new();
        let (path, night, _) = night_in_session(&repo, labels);
        runner_stop(&repo, &path, &[]).success();
        std::fs::write(bin(&repo).join("go"), "").unwrap();
        let out = night.wait_with_output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{labels}: {:?} {stderr}", out.status);
        assert!(!stderr.contains(not_done), "{stderr}");
        assert_eq!(sessions_started(&repo), 1, "{labels}");
        let printed = lines(&out.stdout);
        assert_eq!(printed[0]["unit"], 1, "{printed:?}");
        assert!(printed.iter().all(|e| e.get("ok").is_none()), "{printed:?}");
        assert_eq!(
            printed.last().unwrap(),
            &serde_json::json!({"stopped": "runner_stop", "reason": "the runner was stopped with `ns runner stop`, once every unit it ran had ended"}),
            "{labels}"
        );
    }
}

/// Starts a night with no unit ready, until a minute short of a day away with a look every ten
/// minutes, and stops it with `ns runner stop` and `args` once it waits. Returns what it printed.
fn stopped_while_idle(args: &[&str]) -> Vec<serde_json::Value> {
    let repo = Repo::new();
    let fakes = Fakes {
        units: &[],
        ..Fakes::passing()
    };
    let path = tools(&repo, &fakes);
    let until = (chrono::Local::now() - chrono::Duration::minutes(1))
        .format("%H:%M")
        .to_string();
    let mut night = spawn(
        &repo,
        &path,
        &[
            "runner",
            "start",
            "--until",
            &until,
            "--poll-seconds",
            "600",
        ],
    );
    let mut out = BufReader::new(night.stdout.take().unwrap());
    let mut printed = Vec::new();
    loop {
        let mut line = String::new();
        assert!(out.read_line(&mut line).unwrap() > 0, "ended: {printed:?}");
        let line: serde_json::Value = serde_json::from_str(&line).unwrap();
        printed.push(line.clone());
        if line.get("idle").is_some() {
            break;
        }
    }
    runner_stop(&repo, &path, args).success();
    // Waiting out the ten minutes would outlast the test binary's timeout, which is the hang guard.
    printed.extend(
        out.lines()
            .map(|l| serde_json::from_str(&l.unwrap()).unwrap()),
    );
    assert!(night.wait().unwrap().success(), "{printed:?}");
    // The stop ended the wait, and no look followed it.
    let idle = printed.iter().filter(|e| e.get("idle").is_some()).count();
    assert_eq!(idle, 1, "{printed:?}");
    printed
}

#[test]
fn a_runner_stopped_while_no_unit_is_ready_ends_the_wait() {
    let printed = stopped_while_idle(&[]);
    let reason = "the runner was stopped with `ns runner stop`, once every unit it ran had ended";
    assert_eq!(
        printed.last().unwrap(),
        &serde_json::json!({"stopped": "runner_stop", "reason": reason})
    );
}

#[test]
fn a_runner_stopped_now_while_no_unit_is_ready_ends_the_wait() {
    let printed = stopped_while_idle(&["--now"]);
    assert_eq!(
        printed.last().unwrap(),
        &serde_json::json!({"stopped": "runner_stop", "reason": STOPPED_AT_ONCE})
    );
}
