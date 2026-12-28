use crate::common::{cleared_arms, git, script, Repo};
use crate::run::run_args;

use assert_cmd::Command;
use serde_json::{json, Value};

/// A unit as the fake `gh` lists it.
fn unit(number: u64, labels: &[&str]) -> String {
    let labels: Vec<_> = labels
        .iter()
        .map(|l| format!(r#"{{"name":"{l}"}}"#))
        .collect();
    format!(
        r#"{{"number":{number},"title":"unit {number}","body":"","labels":[{}],"author_association":"OWNER"}}"#,
        labels.join(",")
    )
}

/// Runs `ns unit list` against a fake `gh` that lists `issues` and has a change request only on the
/// branches of `change_requests`, each with its state. `runs` is the run log.
fn run_status(
    issues: &[String],
    change_requests: &[(u64, &str)],
    runs: &str,
) -> assert_cmd::assert::Assert {
    run_status_in(&Repo::new(), issues, change_requests, runs)
}

fn run_status_in(
    repo: &Repo,
    issues: &[String],
    change_requests: &[(u64, &str)],
    runs: &str,
) -> assert_cmd::assert::Assert {
    run_ns(repo, issues, change_requests, runs, "[]", &["unit", "list"])
}

/// Runs `ns` with `args` against a fake `gh`. It answers `gh api .../issues/<n>` with the issue
/// of that number in `issues` and fails for any other; `checks` is what `gh pr checks` prints.
fn run_ns(
    repo: &Repo,
    issues: &[String],
    change_requests: &[(u64, &str)],
    runs: &str,
    checks: &str,
    args: &[&str],
) -> assert_cmd::assert::Assert {
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let cases: String = change_requests
        .iter()
        .map(|(unit, state)| {
            format!(
                r#"*"--head ns/{unit} "*) echo '[{{"number":9,"url":"https://forge.example/{unit}","state":"{state}","isCrossRepository":false}}]';;"#
            )
        })
        .collect();
    let one: String = issues
        .iter()
        .map(|issue| {
            let number = serde_json::from_str::<Value>(issue).unwrap()["number"].clone();
            format!("*/issues/{number}) cat <<'EOF'\n{issue}\nEOF\n;;\n")
        })
        .collect();
    let cleared = cleared_arms(&issues.join(","));
    script(
        &bin,
        "gh",
        &format!(
            r#"case "$1" in
api) case "$*" in
{cleared}{one}*/issues/*) echo "gh: Not Found (HTTP 404)" >&2; exit 1;;
*) cat <<'EOF'
[[{}]]
EOF
;; esac;;
pr) case "$*" in "pr checks"*) echo '{checks}';; {cases} *) echo '[]';; esac;;
esac"#,
            issues.join(",")
        ),
    );
    std::fs::create_dir_all(repo.path.join(".git/ns")).unwrap();
    std::fs::write(repo.path.join(".git/ns/runs.jsonl"), runs).unwrap();
    Command::cargo_bin("ns")
        .unwrap()
        .args(args)
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path)
        .assert()
}

fn status(issues: &[String], change_requests: &[(u64, &str)], runs: &str) -> Value {
    let out = run_status(issues, change_requests, runs).success();
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

#[test]
fn a_unit_that_never_ran_has_no_state_and_no_change_request() {
    let out = status(&[unit(3, &["status:ready-for-agent"])], &[], "");
    assert_eq!(
        out,
        json!({"units": [{
            "unit": 3, "title": "unit 3", "status": "status:ready-for-agent",
            "state": null, "moved_at": null, "change_request": null, "approved": null,
            "running": null,
        }]})
    );
}

#[test]
fn a_unit_without_a_status_label_has_a_null_status() {
    let out = status(&[unit(3, &["priority:high"])], &[], "");
    assert_eq!(out["units"][0]["status"], Value::Null);
}

#[test]
fn a_done_unit_shows_its_last_move_and_its_open_change_request() {
    let runs = concat!(
        r#"{"unit":"7","from":"setup","to":"build","at":100}"#,
        "\n",
        r#"{"unit":"8","from":"setup","to":"stuck","at":150}"#,
        "\n",
        r#"{"unit":"7","from":"ship","to":"done","at":200}"#,
        "\n",
    );
    let out = status(
        &[unit(7, &["status:waiting-for-human"])],
        &[(7, "OPEN")],
        runs,
    );
    assert_eq!(
        out["units"][0],
        json!({
            "unit": 7, "title": "unit 7", "status": "status:waiting-for-human",
            "state": "done", "moved_at": 200,
            "change_request": {"url": "https://forge.example/7", "state": "open"},
            "approved": null,
            "running": null,
        })
    );
}

#[test]
fn a_stuck_unit_shows_stuck() {
    let runs = r#"{"unit":"4","from":"review","to":"stuck","at":300}"#;
    let out = status(&[unit(4, &["status:waiting-for-human"])], &[], runs);
    assert_eq!(out["units"][0]["state"], "stuck");
    assert_eq!(out["units"][0]["moved_at"], 300);
}

#[test]
fn merged_and_closed_change_requests_are_named() {
    let out = status(
        &[unit(1, &[]), unit(2, &[])],
        &[(1, "MERGED"), (2, "CLOSED")],
        "",
    );
    assert_eq!(out["units"][0]["change_request"]["state"], "merged");
    assert_eq!(out["units"][1]["change_request"]["state"], "closed");
}

#[test]
fn units_come_in_the_order_ns_auto_takes_them() {
    let out = status(
        &[
            unit(3, &[]),
            unit(1, &["priority:low"]),
            unit(2, &["priority:high"]),
        ],
        &[],
        "",
    );
    let numbers: Vec<u64> = out["units"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["unit"].as_u64().unwrap())
        .collect();
    assert_eq!(numbers, [2, 1, 3]);
}

#[test]
fn a_repository_with_no_open_units_lists_none() {
    assert_eq!(status(&[], &[], ""), json!({"units": []}));
}

#[test]
fn a_last_move_without_a_time_has_a_null_moved_at() {
    let runs = r#"{"unit":"5","from":"ship","to":"done"}"#;
    let out = status(&[unit(5, &[])], &[], runs);
    assert_eq!(out["units"][0]["state"], "done");
    assert_eq!(out["units"][0]["moved_at"], Value::Null);
}

#[test]
fn a_last_move_with_a_bad_from_state_still_gives_its_state() {
    let runs = r#"{"unit":"5","from":"nowhere","to":"done","at":1}"#;
    let out = run_status(&[unit(5, &[])], &[], runs).success();
    let json: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(json["units"][0]["state"], "done");
    assert_eq!(json["units"][0]["moved_at"], 1);
}

/// A repository whose base branch is published and which has a workspace for unit 7 on `ns/7`,
/// made from that base. Unit 7 has an open change request.
fn open_unit_repo() -> Repo {
    let repo = Repo::new();
    git(&repo.path, &["push", "-q", "origin", "main"]);
    git(
        &repo.path,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "ns/7",
            &repo.workspace("7").to_string_lossy(),
        ],
    );
    repo
}

/// Adds a commit to the origin's `main`, through a clone of its own.
fn base_moves(repo: &Repo) {
    let other = repo.path.parent().unwrap().join("other");
    let origin = repo.path.parent().unwrap().join("origin.git");
    git(
        repo.path.parent().unwrap(),
        &["clone", "-q", &origin.to_string_lossy(), "other"],
    );
    git(&other, &["commit", "-q", "--allow-empty", "-m", "other"]);
    git(&other, &["push", "-q", "origin", "main"]);
}

fn base_of(repo: &Repo, runs: &str) -> Value {
    let out = run_status_in(repo, &[unit(7, &[])], &[(7, "OPEN")], runs).success();
    let json: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    json["units"][0]["change_request"]["base"].clone()
}

#[test]
fn an_open_change_request_with_the_base_tip_is_current() {
    let repo = open_unit_repo();
    assert_eq!(base_of(&repo, ""), "current");
}

#[test]
fn an_open_change_request_without_the_base_tip_is_behind_and_status_changes_nothing() {
    let repo = open_unit_repo();
    base_moves(&repo);
    let head = git(&repo.workspace("7"), &["rev-parse", "HEAD"]);
    assert_eq!(base_of(&repo, ""), "behind");
    assert_eq!(git(&repo.workspace("7"), &["rev-parse", "HEAD"]), head);
    assert_eq!(
        std::fs::read_to_string(repo.path.join(".git/ns/runs.jsonl")).unwrap(),
        ""
    );
}

#[test]
fn an_unreachable_origin_leaves_the_base_unknown_and_the_rest_listed() {
    let repo = open_unit_repo();
    std::fs::remove_dir_all(repo.path.parent().unwrap().join("origin.git")).unwrap();
    let out = run_status_in(&repo, &[unit(7, &[])], &[(7, "OPEN")], "").success();
    let json: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(json["units"][0]["change_request"]["base"], "unknown");
    assert_eq!(json["units"][0]["unit"], 7);
    assert_eq!(json["units"][0]["change_request"]["state"], "open");
}

#[test]
fn a_base_tip_a_refresh_tested_is_current() {
    let repo = open_unit_repo();
    base_moves(&repo);
    let tip = git(
        &repo.path.parent().unwrap().join("origin.git"),
        &["rev-parse", "main"],
    );
    let runs = format!("{{\"unit\":\"7\",\"base_tested\":\"{}\"}}\n", tip.trim());
    assert_eq!(base_of(&repo, &runs), "current");
}

#[test]
fn with_the_queue_off_status_shows_no_base() {
    let repo = open_unit_repo();
    base_moves(&repo);
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "[merge]\nqueue = false\n",
    )
    .unwrap();
    assert_eq!(base_of(&repo, ""), Value::Null);
}

#[test]
fn a_merged_change_request_shows_no_base() {
    let repo = open_unit_repo();
    base_moves(&repo);
    let out = run_status_in(&repo, &[unit(7, &[])], &[(7, "MERGED")], "").success();
    let json: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(json["units"][0]["change_request"]["base"], Value::Null);
}

/// Holds `unit-<n>.lock` in the repository's `ns` state directory the way `ns unit run` does.
fn lock_held(repo: &Repo, unit: u64, record: &str) -> std::fs::File {
    lock_held_named(repo, &format!("unit-{unit}.lock"), record)
}

fn lock_held_named(repo: &Repo, name: &str, record: &str) -> std::fs::File {
    let dir = repo.path.join(".git/ns");
    std::fs::create_dir_all(&dir).unwrap();
    let file = std::fs::File::create(dir.join(name)).unwrap();
    file.lock().unwrap();
    std::fs::write(dir.join(name), record).unwrap();
    file
}

fn status_in(repo: &Repo, issues: &[String]) -> Value {
    let out = run_status_in(repo, issues, &[], "").success();
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

#[test]
fn a_unit_whose_lock_is_held_shows_its_holder_and_another_shows_null() {
    let repo = Repo::new();
    let _held = lock_held(&repo, 3, "4242 1700000000\n");
    let out = status_in(&repo, &[unit(3, &[]), unit(4, &[])]);
    assert_eq!(
        out["units"][0]["running"],
        json!({"pid": 4242, "since": 1700000000})
    );
    assert_eq!(out["units"][1]["running"], Value::Null);
}

#[test]
fn a_lock_file_left_by_a_process_killed_with_sigkill_reads_as_not_running() {
    let repo = Repo::new();
    let dir = repo.path.join(".git/ns");
    std::fs::create_dir_all(&dir).unwrap();
    let lock = dir.join("unit-3.lock");
    // Takes the lock, records itself, then waits; `exec` keeps one process, so SIGKILL ends it.
    let mut child = std::process::Command::new("sh")
        .arg("-c")
        .arg(r#"exec 9>"$1"; flock 9; echo "$$ 1700000000" >&9; echo ready; exec sleep 60"#)
        .arg("sh")
        .arg(&lock)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(child.stdout.take().unwrap()),
        &mut ready,
    )
    .unwrap();
    let alive = status_in(&repo, &[unit(3, &[])]);
    assert_eq!(
        alive["units"][0]["running"],
        json!({"pid": child.id(), "since": 1700000000})
    );
    child.kill().unwrap();
    child.wait().unwrap();
    let dead = status_in(&repo, &[unit(3, &[])]);
    assert_eq!(dead["units"][0]["running"], Value::Null);
    assert!(lock.exists(), "reading status removes nothing");
}

#[test]
fn an_in_progress_unit_nobody_runs_is_stale() {
    let out = status(&[unit(3, &["status:in-progress"])], &[], "");
    assert_eq!(
        out["units"][0],
        json!({
            "unit": 3, "title": "unit 3", "status": "status:in-progress",
            "state": null, "moved_at": null, "change_request": null, "approved": null,
            "running": null, "stale": true,
        })
    );
}

#[test]
fn a_unit_whose_blocker_is_in_an_undocumented_form_says_so() {
    let out = status(
        &[
            unit_at(1, &["status:ready-for-agent"], "Add it.\n\nBlocked by #3"),
            unit_at(
                2,
                &["status:ready-for-agent"],
                "Blocked by: #3\n\nIt is not blocked by #4.",
            ),
            unit_at(3, &["status:needs-define"], ""),
            unit_at(4, &["status:needs-define"], ""),
        ],
        &[],
        "",
    );
    let units = out["units"].as_array().unwrap();
    assert_eq!(
        units[0]["blocker_note"],
        "blocked by #3 in a line that is not in the documented form, a `Blocked by: #a, #b` first line"
    );
    for unit in &units[1..] {
        assert!(unit.get("blocker_note").is_none(), "{unit}");
    }
}

#[test]
fn an_in_progress_unit_that_is_run_is_not_stale() {
    let repo = Repo::new();
    let _held = lock_held(&repo, 3, "4242 1700000000\n");
    let out = status_in(&repo, &[unit(3, &["status:in-progress"])]);
    assert_eq!(out["units"][0]["running"]["pid"], 4242);
    assert!(out["units"][0].get("stale").is_none());
}

#[test]
fn an_in_progress_unit_that_waits_for_a_place_is_not_stale() {
    let repo = Repo::new();
    let _held = lock_held_named(&repo, "place-1-3.ticket", "4242 1700000000\n");
    let issues = [unit_at(3, &["status:in-progress"], "")];
    let out = status_in(&repo, &issues);
    assert!(out["units"][0].get("stale").is_none(), "{out}");
    assert!(attention_in(&repo, &issues, &[], "", "[]").is_empty());
}

#[test]
fn a_unit_not_in_progress_is_never_stale() {
    let out = status(
        &[
            unit(1, &["status:ready-for-agent"]),
            unit(2, &["status:stuck"]),
            unit(3, &[]),
        ],
        &[],
        "",
    );
    for unit in out["units"].as_array().unwrap() {
        assert!(unit.get("stale").is_none(), "{unit}");
    }
}

// `ns unit list <unit>`

fn detail_in(
    repo: &Repo,
    issues: &[String],
    crs: &[(u64, &str)],
    runs: &str,
    checks: &str,
) -> Value {
    detail_with(repo, issues, crs, runs, checks, &[])
}

fn detail_with(
    repo: &Repo,
    issues: &[String],
    crs: &[(u64, &str)],
    runs: &str,
    checks: &str,
    flags: &[&str],
) -> Value {
    let mut args = vec!["unit", "show", "7"];
    args.extend(flags);
    let out = run_ns(repo, issues, crs, runs, checks, &args).success();
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

/// A repository with unit 7's workspace, its recorded base at `main`, and `files` committed in it.
fn workspace_with(files: &[(&str, &str)]) -> Repo {
    let repo = open_unit_repo();
    git(&repo.path, &["update-ref", "refs/ns/base/ns/7", "main"]);
    let ws = repo.workspace("7");
    for (name, text) in files {
        let path = ws.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    git(&ws, &["add", "-A", "-f"]);
    git(&ws, &["commit", "-q", "-m", "change", "--allow-empty"]);
    repo
}

#[test]
fn a_unit_is_described_with_its_base_fields_and_nothing_is_changed() {
    let repo = Repo::new();
    let runs = "{\"unit\":\"7\",\"from\":\"setup\",\"to\":\"build\",\"at\":100}\n";
    let issues = [unit(7, &["status:in-progress"])];
    let out = detail_in(&repo, &issues, &[], runs, "[]");
    assert_eq!(out["unit"], 7);
    assert_eq!(out["title"], "unit 7");
    assert_eq!(out["status"], "status:in-progress");
    assert_eq!(out["state"], "build");
    assert_eq!(out["moved_at"], 100);
    assert_eq!(out["running"], Value::Null);
    assert_eq!(out["change_request"], Value::Null);
    assert!(out.get("stopped").is_none());
    assert!(out.get("needs").is_none());
    assert!(out.get("artifacts").is_none());
    assert!(out.get("findings").is_none());
    // Nothing the run changed: the log, the labels (no `gh` call that writes) and the workspace.
    assert_eq!(
        std::fs::read_to_string(repo.path.join(".git/ns/runs.jsonl")).unwrap(),
        runs
    );
    assert!(!repo.workspace("7").exists());
    assert_eq!(
        std::fs::read_dir(repo.path.join(".git/ns"))
            .unwrap()
            .count(),
        1
    );
}

#[test]
fn a_unit_that_does_not_exist_is_an_error_naming_it() {
    let repo = Repo::new();
    let issues = [unit(7, &[])];
    let failed = run_ns(&repo, &issues, &[], "", "[]", &["unit", "show", "999"]).failure();
    let stderr = String::from_utf8_lossy(&failed.get_output().stderr).to_string();
    assert!(stderr.contains("unit 999"), "{stderr}");
}

#[test]
fn findings_without_a_unit_is_refused() {
    let repo = Repo::new();
    run_ns(
        &repo,
        &[unit(7, &[])],
        &[],
        "",
        "[]",
        &["unit", "list", "--findings"],
    )
    .failure();
}

#[test]
fn the_attempt_and_the_most_attempts_a_state_gets() {
    let repo = Repo::new();
    let runs = concat!(
        r#"{"unit":"7","from":"setup","to":"build","at":1}"#,
        "\n",
        r#"{"unit":"7","from":"build","to":"build","reason":"failed","attempt":1,"to_attempt":2,"at":2}"#,
        "\n",
    );
    let issues = [unit(7, &["status:in-progress"])];
    let out = detail_in(&repo, &issues, &[], runs, "[]");
    assert_eq!(
        (out["attempt"].clone(), out["max_attempts"].clone()),
        (json!(2), json!(3))
    );
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "[run]\nmax_attempts = 5\n",
    )
    .unwrap();
    let out = detail_in(&repo, &issues, &[], runs, "[]");
    assert_eq!(out["max_attempts"], 5);
}

#[test]
fn checks_are_pending_passing_or_failing_with_the_names_of_the_failing() {
    let repo = Repo::new();
    let issues = [unit(7, &[])];
    let checks =
        |json: &str| detail_in(&repo, &issues, &[(7, "OPEN")], "", json)["change_request"].clone();
    let url = "https://forge.example/7";
    assert_eq!(
        checks(r#"[{"name":"a","bucket":"pass"}]"#),
        json!({"url": url, "state": "open", "checks": {"state": "passing"}})
    );
    assert_eq!(
        checks(r#"[{"name":"a","bucket":"pending"}]"#),
        json!({"url": url, "state": "open", "checks": {"state": "pending"}})
    );
    assert_eq!(
        checks("[]"),
        json!({"url": url, "state": "open", "checks": {"state": "pending"}})
    );
    assert_eq!(
        checks(
            r#"[{"name":"lint","bucket":"fail"},{"name":"test","bucket":"fail"},{"name":"a","bucket":"pass"}]"#
        ),
        json!({"url": url, "state": "open", "checks": {"state": "failing", "failing": ["lint", "test"]}})
    );
    // A merged request has no checks to wait for.
    let merged = detail_in(&repo, &issues, &[(7, "MERGED")], "", "[]")["change_request"].clone();
    assert_eq!(merged, json!({"url": url, "state": "merged"}));
}

#[test]
fn a_stuck_unit_says_why_and_in_which_state() {
    let repo = Repo::new();
    let issues = [unit(7, &["status:stuck"])];
    for reason in ["failed", "went_wrong", "inconclusive", "base_moved"] {
        let runs =
            format!(r#"{{"unit":"7","from":"review","to":"stuck","reason":"{reason}","at":5}}"#);
        let out = detail_in(&repo, &issues, &[], &runs, "[]");
        assert_eq!(out["stopped"], json!({"reason": reason, "state": "review"}));
        assert_eq!(out["attempt"], 1);
    }
}

#[test]
fn a_unit_that_is_running_or_done_has_no_stopped() {
    let repo = Repo::new();
    let issues = [unit(7, &[])];
    for last in [
        r#""from":"build","to":"review""#,
        r#""from":"ship","to":"done""#,
    ] {
        let runs = format!("{{\"unit\":\"7\",{last}}}\n");
        let out = detail_in(&repo, &issues, &[], &runs, "[]");
        assert!(out.get("stopped").is_none(), "{out}");
    }
}

/// Commits `text` as the `CODEOWNERS` of the base branch and moves unit 7 onto it.
fn owners_on_base(repo: &Repo, text: &str) {
    crate::run::codeowners_set(repo, text);
    git(&repo.workspace("7"), &["rebase", "-q", "main"]);
    git(&repo.path, &["update-ref", "refs/ns/base/ns/7", "main"]);
}

#[test]
fn a_change_held_for_review_names_its_files() {
    let repo = workspace_with(&[("src/a.rs", "fn a() {}\n")]);
    owners_on_base(&repo, "/src/ @owner\n");
    let issues = [unit(7, &["status:waiting-for-human"])];
    let out = detail_in(&repo, &issues, &[(7, "OPEN")], "", "[]");
    assert_eq!(
        out["needs"],
        json!({"review": ["src/a.rs has an owner in .github/CODEOWNERS (line 1: /src/), so a person merges it"]})
    );
}

#[test]
fn a_unit_stuck_as_inconclusive_lists_the_requirements_still_unproven() {
    let repo = workspace_with(&[(
        ".ns/7/proof-1.md",
        "### R1\nPASS\n\n### R2\nINCONCLUSIVE: needs staging\n\nVERDICT: INCONCLUSIVE\n",
    )]);
    let runs = r#"{"unit":"7","from":"review","to":"stuck","reason":"inconclusive","at":5}"#;
    let issues = [unit(7, &["status:stuck"])];
    let out = detail_in(&repo, &issues, &[], runs, "[]");
    assert_eq!(
        out["needs"],
        json!({"unproven": ["### R2\nINCONCLUSIVE: needs staging"]})
    );
    // The workspace is where the list comes from: without it there is none.
    git(
        &repo.path,
        &[
            "worktree",
            "remove",
            "--force",
            &repo.workspace("7").to_string_lossy(),
        ],
    );
    let out = detail_in(&repo, &issues, &[], runs, "[]");
    assert!(out.get("needs").is_none(), "{out}");
}

#[test]
fn a_unit_waiting_for_a_person_for_another_reason_has_no_needs() {
    // Waiting with no open change request: ns does not know what the person must do.
    let repo = workspace_with(&[("a.txt", "x\n")]);
    let issues = [unit(7, &["status:waiting-for-human"])];
    let out = detail_in(&repo, &issues, &[], "", "[]");
    assert!(out.get("needs").is_none(), "{out}");
    // An open request that touches nothing a person must review.
    owners_on_base(&repo, "*\n");
    let out = detail_in(&repo, &issues, &[(7, "OPEN")], "", "[]");
    assert!(out.get("needs").is_none(), "{out}");
}

#[test]
fn artifacts_are_the_paths_of_the_build_the_latest_proof_and_the_latest_review() {
    let repo = workspace_with(&[
        (".ns/7/build.md", "built"),
        (".ns/7/proof-1.md", "x"),
        (".ns/7/proof-2.md", "y"),
        (".ns/7/review-1.md", "z"),
    ]);
    let ws = repo.workspace("7");
    let out = detail_in(&repo, &[unit(7, &[])], &[], "", "[]");
    let dir = ws.join(".ns/7");
    assert_eq!(
        out["artifacts"],
        json!({
            "build": dir.join("build.md"),
            "proof": dir.join("proof-2.md"),
            "review": dir.join("review-1.md"),
        })
    );
}

const FAILED_PROOF: &str =
    "### R1\nPASS\n\n### R2\nFAIL: wrong\n\n### R3\nFAIL: also wrong\n\nVERDICT: FAIL\n";
const REVIEW_OF_THREE: &str = "# Review session: Behavior\n\n`a.rs:1` bad\nFix level: none\n\n# Review session: Requirements and tests\n\nVERDICT: PASS\n\n# Review session: Maintainability\n\n`b.rs:2` bad\nFix level: code\nDurable fix: T\n\n`c.rs:3` bad\nFix level: prose\n\nVERDICT: FAIL\n";

#[test]
fn findings_are_counted_for_the_latest_proof_and_each_review_session() {
    let repo = workspace_with(&[
        (".ns/7/proof-1.md", "### R1\nPASS\nVERDICT: PASS\n"),
        (".ns/7/proof-2.md", FAILED_PROOF),
        (".ns/7/review-1.md", REVIEW_OF_THREE),
    ]);
    let issues = [unit(7, &[])];
    let out = detail_in(&repo, &issues, &[], "", "[]");
    assert_eq!(
        out["findings"],
        json!({
            "proof": 2,
            "review": {"Behavior": 1, "Requirements and tests": 0, "Maintainability": 2},
        })
    );
    // With the flag the text comes too, and the counts are as before.
    let out = detail_with(&repo, &issues, &[], "", "[]", &["--findings"]);
    assert_eq!(out["findings"]["proof"], 2);
    assert_eq!(
        out["findings"]["text"]["review"]["Behavior"],
        json!(["`a.rs:1` bad\nFix level: none"])
    );
    assert_eq!(out["findings"]["text"]["proof"][0], "### R2\nFAIL: wrong");
}

#[test]
fn a_unit_whose_checks_never_ran_has_no_findings() {
    let repo = workspace_with(&[(".ns/7/build.md", "built")]);
    let out = detail_in(&repo, &[unit(7, &[])], &[], "", "[]");
    assert!(out.get("findings").is_none(), "{out}");
}

/// A kept `claude` session of unit 7 whose one message used these tokens.
fn keep_session(repo: &Repo, name: &str, usage: Option<(u64, u64, u64, u64)>) {
    let dir = repo.path.join(".git/ns/transcripts/7");
    std::fs::create_dir_all(&dir).unwrap();
    let text = match usage {
        Some((i, o, r, w)) => format!(
            r#"{{"type":"assistant","message":{{"id":"a","usage":{{"input_tokens":{i},"output_tokens":{o},"cache_read_input_tokens":{r},"cache_creation_input_tokens":{w}}},"content":[]}}}}"#
        ),
        None => r#"{"type":"result","result":"x"}"#.to_string(),
    };
    std::fs::write(dir.join(name), text).unwrap();
}

fn tokens_of_7(repo: &Repo) -> Value {
    let out = run_ns(
        repo,
        &[unit(7, &["status:in-progress"])],
        &[],
        "",
        "[]",
        &["unit", "show", "7"],
    )
    .success();
    serde_json::from_slice::<Value>(&out.get_output().stdout).unwrap()["tokens"].clone()
}

#[test]
fn a_unit_shows_four_separate_totals_by_kind_and_by_state_and_counts_unreadable_sessions() {
    let repo = Repo::new();
    keep_session(&repo, "build-1.jsonl", Some((1, 2, 3, 4)));
    keep_session(&repo, "build-2.jsonl", Some((10, 20, 30, 40)));
    keep_session(&repo, "review-1.jsonl", None);
    assert_eq!(
        tokens_of_7(&repo),
        json!({
            "known": 2, "unknown": 1,
            "input": 11, "output": 22, "cache_read": 33, "cache_write": 44,
            "by_state": {
                "build": {"known": 2, "unknown": 0, "input": 11, "output": 22, "cache_read": 33, "cache_write": 44},
                "review": {"known": 0, "unknown": 1},
            }
        })
    );
}

#[test]
fn a_running_unit_shows_the_sessions_kept_so_far_and_a_session_kept_later_adds_to_it() {
    let repo = Repo::new();
    keep_session(&repo, "build-1.jsonl", Some((1, 2, 3, 4)));
    assert_eq!(tokens_of_7(&repo)["input"], 1);
    keep_session(&repo, "review-1.jsonl", Some((5, 0, 0, 0)));
    assert_eq!(tokens_of_7(&repo)["input"], 6);
}

#[test]
fn a_unit_with_no_kept_session_has_no_totals_and_zero_known() {
    let repo = Repo::new();
    assert_eq!(
        tokens_of_7(&repo),
        json!({"known": 0, "unknown": 0, "by_state": {}})
    );
}

// `ns unit list --attention`

/// A unit as the fake `gh` lists it, with a body and its address on the forge.
fn unit_at(number: u64, labels: &[&str], body: &str) -> String {
    let mut unit: Value = serde_json::from_str(&unit(number, labels)).unwrap();
    unit["body"] = body.into();
    unit["html_url"] = format!("https://forge.example/issues/{number}").into();
    unit.to_string()
}

fn attention(issues: &[String], crs: &[(u64, &str)], runs: &str, checks: &str) -> Vec<Value> {
    attention_in(&Repo::new(), issues, crs, runs, checks)
}

fn attention_in(
    repo: &Repo,
    issues: &[String],
    crs: &[(u64, &str)],
    runs: &str,
    checks: &str,
) -> Vec<Value> {
    let out = run_ns(
        repo,
        issues,
        crs,
        runs,
        checks,
        &["unit", "list", "--attention", "--json"],
    )
    .success();
    String::from_utf8(out.get_output().stdout.clone())
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// What `ns unit list`, `ns unit list --attention --json` and `ns unit show` print of units that
/// have between them each field but those of an offer and of an approval that is waited for.
pub struct Described {
    pub list: Vec<Value>,
    pub attention: Vec<Value>,
    pub show: Vec<Value>,
}

pub fn described() -> Described {
    let repo = workspace_with(&[
        (
            ".ns/7/proof-1.md",
            "### R1\nINCONCLUSIVE: needs staging\n\nVERDICT: INCONCLUSIVE\n",
        ),
        (".ns/7/review-1.md", "VERDICT: INCONCLUSIVE\n"),
    ]);
    let _held = lock_held(&repo, 7, "4242 1700000000\n");
    std::fs::write(
        repo.path.join(".git/ns/approvals.json"),
        json!({"units": {"7": {"note": "go"}}}).to_string(),
    )
    .unwrap();
    let issues = [
        unit_at(7, &["status:stuck"], ""),
        unit_at(8, &["status:in-progress", "area:x"], ""),
        unit_at(
            9,
            &["status:ready-for-agent", "area:x"],
            "Why.\n\nBlocked by #8",
        ),
        unit_at(10, &["status:waiting-for-human"], ""),
        unit_at(11, &["status:waiting-for-human"], ""),
    ];
    let runs = [
        r#"{"unit":"7","from":"review","to":"stuck","reason":"inconclusive","at":1700000001}"#,
        r#"{"unit":"7","unreviewed":"abc","why":"moved","at":1700000002}"#,
        r#"{"unit":"7","after_merge":"R2","result":"unchecked","item":"i","reason":"r","at":1700000003}"#,
        r#"{"unit":"7","state":"ship","waits_for":8,"at":1700000004}"#,
        r#"{"unit":"8","areas":["area:x"],"at":1}"#,
        r#"{"unit":"8","from":"setup","to":"build","at":2}"#,
        r#"{"unit":"11","from":"build","to":"review","at":2}"#,
    ]
    .join("\n");
    let print = |args: &[&str]| -> Vec<Value> {
        let crs = [(7, "OPEN"), (10, "OPEN")];
        let out = run_ns(&repo, &issues, &crs, &runs, "[]", args).success();
        serde_json::Deserializer::from_slice(&out.get_output().stdout)
            .into_iter()
            .map(Result::unwrap)
            .collect()
    };
    Described {
        list: print(&["unit", "list"])[0]["units"]
            .as_array()
            .unwrap()
            .clone(),
        attention: print(&["unit", "list", "--attention", "--json"]),
        show: ["7", "8", "9"]
            .map(|unit| print(&["unit", "show", unit]))
            .concat(),
    }
}

#[test]
fn a_change_request_waiting_for_a_merge_says_merge_it_with_its_checks() {
    let runs = r#"{"unit":"7","from":"ship","to":"clean_up","reason":"waiting_for_human","at":1}"#;
    let out = attention(
        &[unit_at(7, &["status:waiting-for-human"], "")],
        &[(7, "OPEN")],
        runs,
        r#"[{"name":"lint","bucket":"fail"},{"name":"a","bucket":"pass"}]"#,
    );
    assert_eq!(
        out,
        [json!({
            "unit": 7, "title": "unit 7", "action": "merge",
            "what": "merge the change request; checks failing: lint",
            "where": "https://forge.example/7",
            "checks": {"state": "failing", "failing": ["lint"]},
        })]
    );
}

#[test]
fn a_workspace_that_cannot_be_read_fails_no_list_of_units() {
    let detach: &[&str] = &["checkout", "-q", "--detach"];
    let unrecord: &[&str] = &["update-ref", "-d", "refs/ns/base/ns/7"];
    for broken in [detach, unrecord] {
        let repo = workspace_with(&[("src/a.rs", "fn a() {}\n")]);
        git(&repo.workspace("7"), broken);
        let issues = [
            unit_at(7, &["status:waiting-for-human"], ""),
            unit_at(8, &["status:needs-info"], ""),
        ];
        let list = |args: &[&str]| {
            let out = run_ns(&repo, &issues, &[(7, "OPEN")], "", "[]", args).success();
            String::from_utf8(out.get_output().stdout.clone()).unwrap()
        };
        let out = list(&["unit", "list", "--attention"]);
        assert!(
            out.contains("#7 unit 7") && out.contains("its reasons could not be read"),
            "{out}"
        );
        assert!(out.contains("#8 unit 8"), "{out}");
        let all: Value = serde_json::from_str(&list(&["unit", "list"])).unwrap();
        assert_eq!(all["units"].as_array().unwrap().len(), 2, "{all}");
    }
}

#[test]
fn a_stuck_unit_says_read_why_with_its_reason_and_state() {
    let runs = r#"{"unit":"4","from":"review","to":"stuck","reason":"inconclusive","at":3}"#;
    let out = attention(&[unit_at(4, &["status:stuck"], "")], &[], runs, "[]");
    assert_eq!(
        out,
        [json!({
            "unit": 4, "title": "unit 4", "action": "stuck",
            "what": "read why it got stuck: inconclusive in review",
            "where": "ns unit show 4",
            "stopped": {"reason": "inconclusive", "state": "review"},
        })]
    );
}

#[test]
fn a_stuck_unit_the_run_log_does_not_explain_says_only_read_why() {
    let out = attention(&[unit_at(4, &["status:stuck"], "")], &[], "", "[]");
    assert_eq!(
        out,
        [json!({
            "unit": 4, "title": "unit 4", "action": "stuck",
            "what": "read why it got stuck", "where": "ns unit show 4",
        })]
    );
}

#[test]
fn a_stuck_unit_whose_last_move_is_not_to_stuck_says_only_read_why() {
    // A halted run marks the unit stuck without logging a move to `stuck`.
    let runs = r#"{"unit":"4","from":"setup","to":"build","at":1}"#;
    let out = attention(&[unit_at(4, &["status:stuck"], "")], &[], runs, "[]");
    assert_eq!(
        out,
        [json!({
            "unit": 4, "title": "unit 4", "action": "stuck",
            "what": "read why it got stuck", "where": "ns unit show 4",
        })]
    );
}

#[test]
fn a_merged_unit_stopped_at_a_gate_says_run_the_next_state() {
    let runs = r#"{"unit":"7","from":"ship","to":"retrospective","at":2}"#;
    let out = attention(
        &[unit_at(7, &["status:waiting-for-human"], "")],
        &[(7, "MERGED")],
        runs,
        "[]",
    );
    assert_eq!(
        out,
        [json!({
            "unit": 7, "title": "unit 7", "action": "gate",
            "what": "read the artifacts, then run retrospective", "where": "ns unit run 7",
            "waiting": "retrospective",
        })]
    );
}

#[test]
fn a_unit_stopped_at_a_gate_says_which_state_runs_next() {
    let runs = r#"{"unit":"5","from":"build","to":"review","at":2}"#;
    let out = attention(
        &[unit_at(5, &["status:waiting-for-human"], "")],
        &[],
        runs,
        "[]",
    );
    assert_eq!(
        out,
        [json!({
            "unit": 5, "title": "unit 5", "action": "gate",
            "what": "read the artifacts, then run review", "where": "ns unit run 5",
            "waiting": "review",
        })]
    );
}

#[test]
fn a_unit_that_needs_a_decision_points_at_the_unit_or_at_ns_define() {
    let out = attention(
        &[
            unit_at(1, &["status:needs-info"], ""),
            unit_at(2, &["status:needs-define"], ""),
            // Waiting with its run done and no open change request: hardware, credentials or a
            // decision only the person knows.
            unit_at(3, &["status:waiting-for-human"], ""),
        ],
        &[(3, "CLOSED")],
        r#"{"unit":"3","from":"clean_up","to":"done","at":2}"#,
        "[]",
    );
    assert_eq!(
        out,
        [
            json!({
                "unit": 1, "title": "unit 1", "action": "decide",
                "what": "answer the question in a comment, then `ns unit triage 1`",
                "where": "https://forge.example/issues/1",
            }),
            json!({
                "unit": 2, "title": "unit 2", "action": "decide",
                "what": "define what to build with the agent", "where": "ns unit define 2",
            }),
            json!({
                "unit": 3, "title": "unit 3", "action": "decide",
                "what": "decide what it waits for: hardware, credentials or a decision",
                "where": "https://forge.example/issues/3",
            }),
        ]
    );
}

#[test]
fn a_unit_whose_run_was_killed_says_run_it_again() {
    let out = attention(
        &[unit_at(3, &["status:in-progress"], "")],
        &[],
        r#"{"unit":"3","from":"setup","to":"build","at":2}"#,
        "[]",
    );
    assert_eq!(
        out,
        [json!({
            "unit": 3, "title": "unit 3", "action": "stale",
            "what": "its run was killed; resume it", "where": "ns unit run 3",
        })]
    );
}

#[test]
fn a_unit_whose_run_ended_while_the_list_was_made_is_not_called_stale() {
    let repo = Repo::new();
    let issues = [unit_at(3, &["status:in-progress"], "")];
    assert_eq!(attention_in(&repo, &issues, &[], "", "[]").len(), 1);
    let bin = repo.path.parent().unwrap().join("bin");
    let gh = std::fs::read_to_string(bin.join("gh")).unwrap();
    // The first answer is for the unit alone, read after the list.
    let ended = gh.replacen("status:in-progress", "status:waiting-for-human", 1);
    script(&bin, "gh", &ended);
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let list = |args: &[&str]| {
        let out = run_args(&repo, &path, args).success();
        String::from_utf8(out.get_output().stdout.clone()).unwrap()
    };
    assert_eq!(list(&["unit", "list", "--attention", "--json"]), "");
    assert!(!list(&["unit", "list"]).contains("stale"));
}

#[test]
fn a_stuck_unit_whose_workspace_was_changed_says_the_command_that_builds_on_it() {
    let repo = workspace_with(&[("src/a.rs", "fn a() {}\n")]);
    std::fs::write(repo.workspace("7").join("src/a.rs"), "fn b() {}\n").unwrap();
    let runs = r#"{"unit":"7","from":"ship","to":"stuck","reason":"went_wrong","at":3}"#;
    let out = attention_in(&repo, &[unit_at(7, &["status:stuck"], "")], &[], runs, "[]");
    let command = "ns unit run 7 --decide build --note \"<what you did>\"";
    assert_eq!(
        out,
        [json!({
            "unit": 7, "title": "unit 7", "action": "stuck",
            "what": "its workspace was changed since it got stuck: went_wrong in ship; build on that",
            "where": command,
            "stopped": {"reason": "went_wrong", "state": "ship", "next": command},
        })]
    );
}

#[test]
fn units_that_need_nobody_are_left_out() {
    let repo = Repo::new();
    let _held = lock_held(&repo, 3, "4242 1700000000\n");
    let out = attention_in(
        &repo,
        &[
            unit_at(1, &["status:ready-for-agent"], ""),
            // Waits only on unit 4, which needs a person and is listed instead.
            unit_at(2, &["status:ready-for-agent"], "Blocked by: #4"),
            unit_at(3, &["status:in-progress"], ""),
            unit_at(4, &["status:needs-info"], ""),
            unit_at(5, &["status:needs-triage"], ""),
            unit_at(6, &["status:needs-repro"], ""),
            // Done, and merged by a person: `ns` grades and cleans it up on its own.
            unit_at(7, &["status:waiting-for-human"], ""),
        ],
        &[(7, "MERGED")],
        r#"{"unit":"7","from":"clean_up","to":"done","at":2}"#,
        "[]",
    );
    let listed: Vec<u64> = out.iter().map(|u| u["unit"].as_u64().unwrap()).collect();
    assert_eq!(listed, [4]);
}

#[test]
fn a_unit_waiting_for_a_merge_that_merged_since_is_left_out() {
    let out = attention(
        &[unit_at(7, &["status:waiting-for-human"], "")],
        &[(7, "MERGED")],
        r#"{"unit":"7","from":"ship","to":"clean_up","reason":"waiting_for_human","at":1}"#,
        "[]",
    );
    assert!(out.is_empty(), "{out:?}");
}

#[test]
fn units_needing_a_person_come_in_the_order_ns_auto_takes_them() {
    let out = attention(
        &[
            unit_at(3, &["status:needs-info"], ""),
            unit_at(1, &["status:stuck", "priority:low"], ""),
            unit_at(2, &["status:needs-info", "priority:high"], ""),
        ],
        &[],
        "",
        "[]",
    );
    let listed: Vec<u64> = out.iter().map(|u| u["unit"].as_u64().unwrap()).collect();
    assert_eq!(listed, [2, 1, 3]);
}

#[test]
fn without_json_each_unit_is_two_lines_of_text() {
    let issues = [
        unit_at(7, &["status:waiting-for-human"], ""),
        unit_at(4, &["status:needs-info"], ""),
    ];
    let out = run_ns(
        &Repo::new(),
        &issues,
        &[(7, "OPEN")],
        "",
        r#"[{"name":"a","bucket":"pass"}]"#,
        &["unit", "list", "--attention"],
    )
    .success();
    assert_eq!(
        String::from_utf8_lossy(&out.get_output().stdout),
        "#4 unit 4\n    answer the question in a comment, then `ns unit triage 4`: https://forge.example/issues/4\n\
         #7 unit 7\n    merge the change request; checks passing: https://forge.example/7\n"
    );
}

#[test]
fn a_title_with_control_characters_is_printed_escaped() {
    let mut issue: Value = serde_json::from_str(&unit_at(4, &["status:needs-info"], "")).unwrap();
    issue["title"] = "bad\u{1b}]0;x\u{7}\nline".into();
    let out = run_ns(
        &Repo::new(),
        &[issue.to_string()],
        &[],
        "",
        "[]",
        &["unit", "list", "--attention"],
    )
    .success();
    assert_eq!(
        String::from_utf8_lossy(&out.get_output().stdout),
        "#4 bad\\u{1b}]0;x\\u{7}\\nline\n    answer the question in a comment, then `ns unit triage 4`: https://forge.example/issues/4\n"
    );
}

#[test]
fn with_nothing_to_do_the_text_says_so_and_json_prints_nothing() {
    let issues = [unit_at(1, &["status:ready-for-agent"], "")];
    let text = run_ns(
        &Repo::new(),
        &issues,
        &[],
        "",
        "[]",
        &["unit", "list", "--attention"],
    )
    .success();
    assert_eq!(
        String::from_utf8_lossy(&text.get_output().stdout),
        "Nothing needs a person.\n"
    );
    assert_eq!(attention(&issues, &[], "", "[]"), Vec::<Value>::new());
}

#[test]
fn attention_with_a_unit_and_json_without_attention_are_refused() {
    let issues = [unit_at(7, &[], "")];
    for args in [
        &["unit", "show", "7", "--attention"][..],
        &["unit", "list", "--json"][..],
        &["unit", "show", "7", "--json"][..],
    ] {
        let failed = run_ns(&Repo::new(), &issues, &[], "", "[]", args).failure();
        assert_eq!(failed.get_output().status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn a_stuck_move_missing_its_reason_or_its_state_says_what_it_has() {
    let runs = concat!(
        r#"{"unit":"1","from":"build","to":"stuck","at":1}"#,
        "\n",
        r#"{"unit":"2","from":"nowhere","to":"stuck","reason":"failed","at":1}"#,
        "\n",
        r#"{"unit":"3","from":"nowhere","to":"stuck","at":1}"#,
        "\n",
    );
    let out = attention(
        &[
            unit_at(1, &["status:stuck"], ""),
            unit_at(2, &["status:stuck"], ""),
            unit_at(3, &["status:stuck"], ""),
        ],
        &[],
        runs,
        "[]",
    );
    let said: Vec<(&str, &Value)> = out
        .iter()
        .map(|u| (u["what"].as_str().unwrap(), &u["stopped"]))
        .collect();
    assert_eq!(
        said,
        [
            (
                "read why it got stuck: in build",
                &json!({"reason": null, "state": "build"})
            ),
            (
                "read why it got stuck: failed",
                &json!({"reason": "failed", "state": null})
            ),
            (
                "read why it got stuck",
                &json!({"reason": null, "state": null})
            ),
        ]
    );
}

#[test]
fn the_old_waiting_label_also_needs_a_person_and_pending_checks_are_named() {
    let out = attention(
        &[unit_at(7, &["status:ready-for-human"], "")],
        &[(7, "OPEN")],
        "",
        "[]",
    );
    assert_eq!(out[0]["what"], "merge the change request; checks pending");
    assert_eq!(out[0]["checks"], json!({"state": "pending"}));
}

/// What `ns unit list` gives as `approved` for unit 7, with an open change request unless
/// `state` says otherwise, when the approvals file holds `approvals`.
fn approved_of(approvals: Option<Value>, state: &str) -> Value {
    let repo = Repo::new();
    if let Some(approvals) = approvals {
        std::fs::create_dir_all(repo.path.join(".git/ns")).unwrap();
        std::fs::write(
            repo.path.join(".git/ns/approvals.json"),
            approvals.to_string(),
        )
        .unwrap();
    }
    let out = run_status_in(&repo, &[unit(7, &[])], &[(7, state)], "").success();
    let json: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    json["units"][0]["approved"].clone()
}

#[test]
fn approved_says_what_approves_an_open_change_request() {
    assert_eq!(approved_of(None, "OPEN"), Value::Null);
    assert_eq!(
        approved_of(Some(json!({"units": {"7": {"note": "go"}}})), "OPEN"),
        json!({"covers": "unit", "until": null, "note": "go"})
    );
    let all = json!({"all": {"until": "2999-01-01T00:00:00+00:00", "note": "away"}});
    let found = approved_of(Some(all.clone()), "OPEN");
    assert_eq!(found["covers"], "all");
    assert_eq!(found["note"], "away");
    // Printed in the machine's time zone, so the day can differ by one.
    assert!(
        found["until"].as_str().unwrap().starts_with("2999-01-01")
            || found["until"].as_str().unwrap().starts_with("2998-12-31")
    );
    let both = json!({"units": {"7": {"note": "mine"}}, "all": all["all"]});
    assert_eq!(approved_of(Some(both), "OPEN")["covers"], "unit");
}

#[test]
fn approved_is_null_for_a_unit_with_no_open_change_request() {
    let approvals = json!({"units": {"7": {"note": "go"}}});
    assert_eq!(approved_of(Some(approvals), "MERGED"), Value::Null);
}

#[test]
fn unit_show_gives_approved_next_to_the_change_request() {
    let repo = Repo::new();
    std::fs::create_dir_all(repo.path.join(".git/ns")).unwrap();
    std::fs::write(
        repo.path.join(".git/ns/approvals.json"),
        json!({"units": {"7": {"note": "go"}}}).to_string(),
    )
    .unwrap();
    let out = run_ns(
        &repo,
        &[unit(7, &[])],
        &[(7, "OPEN")],
        "",
        "[]",
        &["unit", "show", "7"],
    )
    .success();
    let json: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(
        json["approved"],
        json!({"covers": "unit", "until": null, "note": "go"})
    );
}

#[test]
fn a_unit_counts_how_often_a_rebase_conflict_sent_it_back() {
    let repo = Repo::new();
    let issues = [unit(7, &["status:in-progress"])];
    let runs = concat!(
        r#"{"unit":"7","from":"ship","to":"build","reason":"conflict","at":1}"#,
        "\n",
        r#"{"unit":"7","from":"review","to":"build","reason":"conflict","at":2}"#,
        "\n",
        // A refresh of an open change request that conflicted, and one whose checks failed.
        r#"{"unit":"7","from":"clean_up","to":"build","reason":"failed","conflicts":[{"file":"a"}],"at":3}"#,
        "\n",
        r#"{"unit":"7","from":"ship","to":"build","reason":"failed","at":4}"#,
        "\n",
        r#"{"unit":"8","from":"ship","to":"build","reason":"conflict","at":5}"#,
        "\n",
    );
    let out = detail_in(&repo, &issues, &[], runs, "[]");
    assert_eq!(out["conflict_returns"], 3);
    let out = detail_in(&repo, &issues, &[], "", "[]");
    assert_eq!(out["conflict_returns"], 0);
}

#[test]
fn a_unit_waits_for_another_only_while_its_run_does() {
    let repo = Repo::new();
    let issues = [unit(7, &["status:in-progress"])];
    let dir = repo.path.join(".git/ns");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("unit-7.lock"), "4242 1700000000\n").unwrap();
    let waits = r#"{"unit":"7","state":"ship","waits_for":5,"at":1700000001}"#;
    let running = std::fs::File::open(dir.join("unit-7.lock")).unwrap();
    running.lock().unwrap();
    let shown = |runs: &str| detail_in(&repo, &issues, &[], runs, "[]")["waits_for"].clone();
    assert_eq!(shown(waits), 5);
    let over = r#"{"unit":"7","state":"ship","waits_for":null,"at":1700000002}"#;
    assert_eq!(shown(&format!("{waits}\n{over}")), Value::Null);
    let moved = r#"{"unit":"7","from":"ship","to":"ship","reason":"went_wrong","at":1700000002}"#;
    assert_eq!(shown(&format!("{waits}\n{moved}")), Value::Null);
    // Left by a run that died.
    assert_eq!(
        shown(&waits.replace("1700000001", "1600000000")),
        Value::Null
    );
    drop(running);
    assert_eq!(shown(waits), Value::Null);
}
