use crate::common::{script, Repo};
use crate::run::{gh_log, lines, run, run_args, tools, Fakes};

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
fn spawn(repo: &Repo, path: &str, args: &[&str]) -> Child {
    spawn_env(repo, path, &[], args)
}

/// Starts `ns` with `args` and the variables `env` in the background, its stdout piped.
fn spawn_env(repo: &Repo, path: &str, env: &[(&str, &Path)], args: &[&str]) -> Child {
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
fn gone(pid: u32) -> bool {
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
    let mut last = log.last().unwrap().clone();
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
    assert_eq!(first_move["to"], "verify");
    assert!(first_move.get("attempt").is_none(), "{first_move}");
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
    assert!(out.status.success(), "{stderr}");
    // The command can finish before a kill reaches it, so what `ns` says of it is the proof.
    assert!(!stderr.contains("the notify command failed"), "{stderr}");
    assert_eq!(
        std::fs::read_to_string(&told).unwrap_or_default(),
        "night_ended\n",
        "{stderr}"
    );
}
