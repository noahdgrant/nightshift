use crate::common::{cleared_arms, script, wait_until, Repo};
use crate::run::{
    base_advanced, check_runs, codeowners_set, counted_check, gate_on_heartbeat, gh_log,
    main_published, models_used, origin, run_with, runs_on, set_manifest, tools, transcript_keep,
    BuildCommits, Fakes, FAIL,
};

use std::time::Duration;

use assert_cmd::Command;

/// Runs `ns runner start --dry-run` against a fake `gh` that lists `issues` on one page.
pub fn dry_run(issues: &str) -> serde_json::Value {
    let repo = Repo::new();
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let cleared = cleared_arms(issues);
    script(
        &bin,
        "gh",
        &format!("case \"$*\" in\n{cleared}*) cat <<'EOF'\n[[{issues}]]\nEOF\n;;\nesac"),
    );
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["runner", "start", "--dry-run"])
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path)
        .assert()
        .success();
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

pub fn unit(number: u64, labels: &[&str], association: &str) -> String {
    let labels: Vec<_> = labels
        .iter()
        .map(|l| format!(r#"{{"name":"{l}"}}"#))
        .collect();
    format!(
        r#"{{"number":{number},"title":"unit {number}","body":"","labels":[{}],"author_association":"{association}"}}"#,
        labels.join(",")
    )
}

fn numbers(list: &serde_json::Value) -> Vec<u64> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|u| u["unit"].as_u64().unwrap())
        .collect()
}

#[test]
fn the_plan_lists_the_queue_and_what_to_triage_in_order() {
    let issues = [
        unit(3, &["status:ready-for-agent"], "OWNER"),
        unit(1, &["status:ready-for-agent", "priority:high"], "MEMBER"),
        unit(4, &[], "OWNER"),
        unit(5, &["status:ready-for-agent"], "NONE"),
    ]
    .join(",");
    let plan = dry_run(&issues);
    assert_eq!(numbers(&plan["queue"]), [1, 3]);
    assert_eq!(numbers(&plan["triage"]), [4]);
    assert_eq!(numbers(&plan["skipped"]), [5]);
}

/// Runs `ns runner start --dry-run` with `extra` arguments against a fake `gh` that lists `issues`,
/// the milestones `v1` and `v2` and the label `area:cli`.
fn filtered_dry_run(issues: &str, extra: &[&str]) -> assert_cmd::assert::Assert {
    let repo = Repo::new();
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let cleared = cleared_arms(issues);
    script(
        &bin,
        "gh",
        &format!(
            r#"case "$*" in
{cleared}*/milestones*) echo '[[{{"title":"v1"}},{{"title":"v2"}}]]';;
"label list"*) echo '[{{"name":"area:cli","description":""}}]';;
*dependencies/blocked_by*) echo '[[]]';;
*) cat <<'EOF'
[[{issues}]]
EOF
;;
esac"#
        ),
    );
    Command::cargo_bin("ns")
        .unwrap()
        .args(["runner", "start", "--dry-run"])
        .args(extra)
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path)
        .assert()
}

/// A unit of the team as the forge lists it, with its milestone and native type, if it has them.
fn unit_of(
    number: u64,
    milestone: Option<&str>,
    native: Option<&str>,
    labels: &[&str],
    body: &str,
) -> String {
    serde_json::json!({
        "number": number,
        "title": format!("unit {number}"),
        "body": body,
        "labels": labels.iter().map(|l| serde_json::json!({ "name": l })).collect::<Vec<_>>(),
        "milestone": milestone.map(|t| serde_json::json!({ "title": t })),
        "type": native.map(|n| serde_json::json!({ "name": n })),
        "author_association": "OWNER",
    })
    .to_string()
}

#[test]
fn a_filtered_plan_holds_only_what_matches_and_says_why_the_rest_is_left_out() {
    const READY: &str = "status:ready-for-agent";
    let issues = [
        unit_of(1, Some("v1"), None, &[READY, "type:perf", "area:cli"], ""),
        unit_of(2, Some("v1"), Some("Bug"), &[READY, "area:cli"], ""),
        unit_of(3, Some("v2"), None, &[READY, "type:fix", "area:cli"], ""),
        unit_of(4, Some("v1"), None, &[READY, "type:docs", "area:cli"], ""),
        unit_of(6, Some("v1"), None, &[READY, "type:fix"], ""),
        unit_of(7, Some("v1"), None, &[], ""),
        unit_of(8, None, None, &[], ""),
        unit_of(
            9,
            Some("v1"),
            None,
            &[READY, "type:fix", "area:cli"],
            "Blocked by: #3",
        ),
        unit_of(10, Some("v1"), Some("Feature"), &[], ""),
        unit_of(11, Some("v1"), None, &["area:repo"], ""),
        unit_of(
            12,
            Some("v1"),
            None,
            &["status:needs-repro", "type:fix", "area:cli"],
            "",
        ),
        unit_of(
            13,
            Some("v2"),
            None,
            &["status:needs-repro", "type:fix", "area:cli"],
            "",
        ),
    ]
    .join(",");
    let out = filtered_dry_run(
        &issues,
        &[
            "--milestone",
            "V1",
            "--type",
            "fix,perf",
            "--label",
            "area:cli",
        ],
    )
    .success();
    let plan: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(numbers(&plan["queue"]), [1, 2]);
    assert_eq!(numbers(&plan["triage"]), [7]);
    assert_eq!(numbers(&plan["repro"]), [12]);
    let skipped: Vec<_> = plan["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| (u["unit"].as_u64().unwrap(), u["why"].as_str().unwrap()))
        .collect();
    assert_eq!(
        skipped,
        [
            (3, "outside the filter: not in milestone V1"),
            (4, "outside the filter: not of type fix or perf"),
            (6, "outside the filter: not labeled area:cli"),
            (8, "outside the filter: not in milestone V1"),
            (9, "blocked by #3"),
            (10, "outside the filter: not of type fix or perf"),
            (11, "outside the filter: not labeled area:cli"),
            (13, "outside the filter: not in milestone V1"),
        ]
    );
    assert_eq!(
        plan["filter"],
        serde_json::json!({ "milestone": "V1", "types": ["fix", "perf"], "labels": ["area:cli"] })
    );
}

#[test]
fn a_milestone_or_label_that_does_not_exist_is_an_error_that_names_those_that_do() {
    for (flag, said) in [
        (
            "--milestone",
            "no milestone is named \"v9\"; the repository has: v1, v2",
        ),
        (
            "--label",
            "no label is named \"v9\"; the repository has: area:cli",
        ),
    ] {
        let out = filtered_dry_run("", &[flag, "v9"]).code(1);
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
        assert!(stderr.contains(said), "{stderr}");
        assert!(out.get_output().stdout.is_empty());
    }
}

#[test]
fn a_type_that_is_not_a_conventional_commit_type_is_a_usage_error() {
    let out = filtered_dry_run("", &["--type", "feature"]).code(2);
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
    assert!(stderr.contains("feat, fix"), "{stderr}");
}

const UNTRIAGED: &str = "[]";

/// Runs `ns runner start` with `extra` arguments against the fakes of `ns unit run`, which serve one unit, 5.
/// Runs `ns runner start` with two attempts a state unless `extra` says otherwise.
pub fn auto(repo: &Repo, fakes: &Fakes, extra: &[&str]) -> assert_cmd::assert::Assert {
    auto_by(repo, fakes, extra, None)
}

/// Like [`auto`], killed after `hang_guard` if it has not ended. The guard is never what a test
/// checks.
pub fn auto_by(
    repo: &Repo,
    fakes: &Fakes,
    extra: &[&str],
    hang_guard: Option<Duration>,
) -> assert_cmd::assert::Assert {
    auto_run(repo, fakes, extra, hang_guard, false, &[])
}

/// Like [`auto`], with environment variables set on `ns`.
pub fn auto_env(
    repo: &Repo,
    fakes: &Fakes,
    extra: &[&str],
    env: &[(&str, &str)],
) -> assert_cmd::assert::Assert {
    auto_run(repo, fakes, extra, None, false, env)
}

fn auto_run(
    repo: &Repo,
    fakes: &Fakes,
    extra: &[&str],
    hang_guard: Option<Duration>,
    attempts_unset: bool,
    env: &[(&str, &str)],
) -> assert_cmd::assert::Assert {
    let path = tools(repo, fakes);
    repo.main_publish_first();
    let mut cmd = Command::cargo_bin("ns").unwrap();
    if let Some(guard) = hang_guard {
        cmd.timeout(guard);
    }
    cmd.args(["runner", "start", "--ci-poll-seconds", "0"]);
    if !extra.contains(&"--max-attempts") && !attempts_unset {
        cmd.args(["--max-attempts", "2"]);
    }
    cmd.args(extra)
        .env("PATH", path)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .envs(env.iter().copied())
        .current_dir(&repo.path)
        .assert()
}

pub fn events(out: &assert_cmd::assert::Assert) -> Vec<serde_json::Value> {
    String::from_utf8(out.get_output().stdout.clone())
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn label_edits(repo: &Repo) -> Vec<String> {
    std::fs::read_to_string(repo.path.parent().unwrap().join("bin/gh.log"))
        .unwrap()
        .lines()
        .filter(|l| l.starts_with("issue edit") && !l.contains("assignee"))
        .map(String::from)
        .collect()
}

#[test]
fn auto_triages_the_untriaged_unit_then_runs_it() {
    let repo = Repo::new();
    codeowners_set(&repo, "/.github/ @owner\n");
    let fakes = Fakes {
        labels: UNTRIAGED,
        ..Fakes::passing()
    };
    let out = auto(&repo, &fakes, &["--merge"]).success();
    let events = events(&out);
    assert_eq!(events[0]["route"], "build");
    let last = events.last().unwrap();
    assert_eq!(last["unit"], 5);
    assert_eq!(last["ok"], true);
    assert_eq!(last["status"], serde_json::json!([]));
    assert_eq!(last["change_request"], "https://forge.example/9");
    assert_eq!(last["error"], serde_json::Value::Null);
    assert_eq!(
        label_edits(&repo),
        [
            "issue edit 5 --add-label type:feat,status:ready-for-agent",
            "issue edit 5 --add-label status:in-progress --remove-label status:ready-for-agent",
            "issue edit 5 --remove-label status:in-progress",
        ]
    );
}

#[test]
fn auto_gives_each_unit_the_heartbeat_option() {
    let repo = Repo::new();
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    gate_on_heartbeat(&repo);
    let out = auto(&repo, &Fakes::passing(), &["--heartbeat-seconds", "1"]).success();
    assert!(
        events(&out)
            .iter()
            .any(|e| e["heartbeat"] == "build" && e["last_tool"].is_null()),
        "{:?}",
        events(&out)
    );
}

#[test]
fn auto_runs_a_ready_unit_without_triaging_it() {
    let repo = Repo::new();
    let out = auto(&repo, &Fakes::passing(), &["--merge"]).success();
    assert!(events(&out).iter().all(|e| e.get("route").is_none()));
    assert!(!label_edits(&repo)[0].contains("type:feat"));
}

#[test]
fn max_units_limits_how_many_ready_units_are_run() {
    let repo = Repo::new();
    let out = auto(&repo, &Fakes::passing(), &["--max-units", "0"]).success();
    assert!(events(&out).is_empty());
    assert!(label_edits(&repo).is_empty());
}

#[test]
fn a_stuck_unit_is_left_for_a_human_and_auto_reports_it() {
    let repo = Repo::new();
    let broken = Fakes {
        exit: 1,
        ..Fakes::passing()
    };
    let out = auto(&repo, &broken, &[]).failure();
    let events = events(&out);
    let last = events.last().unwrap();
    assert_eq!(last["ok"], false);
    assert_eq!(last["error"], "unit 5 is stuck in build");
    assert_eq!(last["change_request"], serde_json::Value::Null);
    assert_eq!(last["status"], serde_json::json!(["status:stuck"]));
    assert_eq!(
        label_edits(&repo).last().unwrap(),
        "issue edit 5 --add-label status:stuck --remove-label status:in-progress"
    );
}

#[test]
fn auto_does_not_take_over_a_change_request_a_person_opened_for_a_stuck_unit() {
    let repo = Repo::new();
    let broken = Fakes {
        exit: 1,
        ..Fakes::passing()
    };
    auto(&repo, &broken, &["--merge"]).failure();
    std::fs::write(repo.path.parent().unwrap().join("bin/opened"), "").unwrap();
    // The forge still lists the unit as ready, so `ns runner start` reaches it.
    let still_ready = Fakes {
        labels_follow_edits: false,
        ..Fakes::passing()
    };
    let out = auto(&repo, &still_ready, &["--merge"]).get_output().clone();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains("took_over"), "{stdout}");
    assert!(!gh_log(&repo).contains("pr merge"));
    assert!(repo.workspace("5").is_dir());
}

#[test]
fn a_unit_is_run_once_even_when_it_is_still_ready_afterwards() {
    let repo = Repo::new();
    let stuck_ready = Fakes {
        labels_follow_edits: false,
        ..Fakes::passing()
    };
    let out = auto_by(
        &repo,
        &stuck_ready,
        &["--merge"],
        Some(Duration::from_secs(120)),
    )
    .success();
    let ran = events(&out)
        .into_iter()
        .filter(|e| e.get("ok").is_some())
        .count();
    assert_eq!(ran, 1);
}

fn lock_path(repo: &Repo) -> std::path::PathBuf {
    repo.path.join(".git/ns/auto.lock")
}

/// Holds the lock `ns runner start` takes, as another `ns runner start` would.
fn lock_held(repo: &Repo) -> std::fs::File {
    std::fs::create_dir_all(lock_path(repo).parent().unwrap()).unwrap();
    let file = std::fs::File::create(lock_path(repo)).unwrap();
    file.lock().unwrap();
    file
}

#[test]
fn a_second_auto_does_not_start_while_one_runs() {
    let repo = Repo::new();
    let held = lock_held(&repo);
    let out = auto(&repo, &Fakes::passing(), &[]).failure();
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(err.contains("another ns runner start is running"), "{err}");
    assert!(label_edits_none(&repo));
    drop(held);
    auto(&repo, &Fakes::passing(), &["--merge"]).success();
}

fn label_edits_none(repo: &Repo) -> bool {
    std::fs::read_to_string(repo.path.parent().unwrap().join("bin/gh.log"))
        .map_or(true, |log| !log.contains("issue edit"))
}

#[test]
fn a_dry_run_does_not_need_the_lock() {
    let repo = Repo::new();
    let _held = lock_held(&repo);
    auto(&repo, &Fakes::passing(), &["--dry-run"]).success();
}

#[test]
fn a_unit_someone_is_running_is_reported_and_left_alone() {
    let repo = Repo::new();
    let path = repo.path.join(".git/ns/unit-5.lock");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let held = std::fs::File::create(path).unwrap();
    held.lock().unwrap();
    let out = auto(&repo, &Fakes::passing(), &[]).failure();
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(err.contains("unit 5 is already being run"), "{err}");
    assert!(label_edits_none(&repo));
}

/// A time of day a minute before now, which `--until` takes to be tomorrow.
fn a_minute_ago() -> String {
    (chrono::Local::now() - chrono::Duration::minutes(1))
        .format("%H:%M")
        .to_string()
}

/// A night that runs its one unit, then waits for another until its time to stop, a minute short
/// of a day away. Each read of the clock by `ns` is an hour later than the last, so the wait is
/// over in a few looks, and `--poll-seconds 0` keeps each one from waiting on the real clock.
pub fn units_then_idle(repo: &Repo) -> assert_cmd::assert::Assert {
    auto_env(
        repo,
        &Fakes::passing(),
        &["--merge", "--until", &a_minute_ago(), "--poll-seconds", "0"],
        &[("NS_CLOCK_TICK_SECONDS", "3600")],
    )
}

#[test]
fn units_run_while_the_time_to_stop_is_still_ahead_and_then_the_night_waits_for_it() {
    let repo = Repo::new();
    let out = units_then_idle(&repo).success();
    let seen = events(&out);
    assert!(seen.iter().any(|e| e["unit"] == 5 && e["ok"] == true));
    let ran = seen.iter().position(|e| e["unit"] == 5 && e["ok"] == true);
    let idle = seen.iter().position(|e| e.get("idle").is_some());
    assert!(idle > ran, "{seen:?}");
    assert_eq!(
        seen.last().unwrap(),
        &serde_json::json!({"stopped": "until"})
    );
}

#[test]
fn a_time_that_is_not_a_time_of_day_is_refused() {
    let repo = Repo::new();
    auto(&repo, &Fakes::passing(), &["--until", "late"]).failure();
    assert!(label_edits_none(&repo));
}

#[test]
fn auto_troubleshoots_a_unit_that_needs_a_reproduction_before_running_it() {
    let repo = Repo::new();
    let fakes = Fakes {
        labels: r#"[{"name":"status:needs-repro"}]"#,
        ..Fakes::passing()
    };
    let out = auto(&repo, &fakes, &["--merge"]).success();
    let events = events(&out);
    assert_eq!(events[0]["route"], "build");
    assert_eq!(events.last().unwrap()["ok"], true);
    let edits = label_edits(&repo);
    assert!(
        !edits.iter().any(|e| e.contains("--body")),
        "the description stays as it was: {edits:?}"
    );
    assert!(edits.iter().any(
        |e| e.contains("--add-label status:ready-for-agent --remove-label status:needs-repro")
    ));
}

#[test]
fn a_change_ready_to_merge_is_reported_with_its_address_and_left_for_a_human() {
    let repo = Repo::new();
    let out = auto(&repo, &Fakes::passing(), &[]).success();
    let events = events(&out);
    let last = events.last().unwrap();
    assert_eq!(last["ok"], true);
    assert_eq!(last["change_request"], "https://forge.example/9");
    assert_eq!(
        last["status"],
        serde_json::json!(["status:waiting-for-human"])
    );
}

fn grade_count(repo: &Repo) -> usize {
    std::fs::read_to_string(repo.path.join(".git/ns/grades.jsonl"))
        .unwrap_or_default()
        .lines()
        .count()
}

#[test]
fn auto_grades_and_cleans_up_a_unit_whose_change_request_a_person_merged_once() {
    let repo = Repo::new();
    auto(&repo, &Fakes::passing(), &[]).success();
    assert_eq!(grade_count(&repo), 0);
    // A night that finds the change still waiting for a person leaves the unit as it is.
    auto(&repo, &Fakes::passing(), &[]).success();
    assert_eq!(grade_count(&repo), 0);
    assert!(repo.workspace("5").is_dir());
    std::fs::write(repo.path.parent().unwrap().join("bin/merged"), "").unwrap();
    let out = auto(&repo, &Fakes::passing(), &[]).success();
    let stdout = String::from_utf8_lossy(&out.get_output().stdout).into_owned();
    assert_eq!(grade_count(&repo), 4, "{stdout}");
    assert!(!repo.workspace("5").exists());
    assert!(!gh_log(&repo).contains("pr merge"));
    auto(&repo, &Fakes::passing(), &[]).success();
    assert_eq!(grade_count(&repo), 4);
}

#[test]
fn a_merged_unit_whose_grading_goes_wrong_is_said_and_left_for_another_night() {
    let repo = Repo::new();
    auto(&repo, &Fakes::passing(), &[]).success();
    std::fs::write(repo.path.parent().unwrap().join("bin/merged"), "").unwrap();
    let limited = Fakes {
        retro: "limit",
        ..Fakes::passing()
    };
    let out = auto(&repo, &limited, &[]).success();
    assert!(
        stderr(&out).contains("ns: unit 5: stopped: unit 5 is left as it was"),
        "{}",
        stderr(&out)
    );
    assert_eq!(grade_count(&repo), 0);
    assert!(repo.workspace("5").is_dir());
    auto(&repo, &Fakes::passing(), &[]).success();
    assert_eq!(grade_count(&repo), 4);
    assert!(!repo.workspace("5").exists());
}

#[test]
fn a_merged_unit_graded_by_auto_is_reported_as_a_unit_of_the_night() {
    let repo = Repo::new();
    auto(&repo, &Fakes::passing(), &[]).success();
    std::fs::write(repo.path.parent().unwrap().join("bin/merged"), "").unwrap();
    let out = auto(&repo, &Fakes::passing(), &[]).success();
    let units: Vec<_> = events(&out)
        .into_iter()
        .filter(|e| e.get("ok").is_some())
        .collect();
    assert_eq!(units.len(), 1, "{units:?}");
    assert_eq!(units[0]["unit"], 5);
    assert_eq!(units[0]["ok"], true);
    assert_eq!(units[0]["error"], serde_json::Value::Null);
}

/// Fakes serving units 5 and 6, where a person merges unit 5's change request as soon as its run
/// leaves it waiting for them, while the night goes on.
pub fn merged_during_the_night(repo: &Repo) -> Fakes {
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    script(
        &bin,
        "on-issue-edit",
        &format!(
            "tail -1 '{log}' | grep -q 'issue edit 5 .*--add-label status:waiting-for-human' && echo ns/5 >> '{merged}'\nexit 0",
            log = bin.join("gh.log").display(),
            merged = bin.join("merged").display(),
        ),
    );
    Fakes {
        units: &[5, 6],
        labels_follow_edits: false,
        labels: r#"[{"name":"status:ready-for-agent"}]"#,
        ..Fakes::passing()
    }
}

#[test]
fn a_unit_a_person_merged_during_the_night_is_graded_and_pruned_before_the_next_unit() {
    let repo = Repo::new();
    let fakes = merged_during_the_night(&repo);
    let out = auto(&repo, &fakes, &[]);
    let ran: Vec<_> = events(&out)
        .into_iter()
        .filter(|e| e.get("ok").is_some())
        .map(|e| e["unit"].clone())
        .collect();
    assert_eq!(ran, [5, 5, 6], "{}", stderr(&out));
    assert_eq!(grade_count(&repo), 4);
    assert!(!repo.workspace("5").exists());
    assert!(!repo.branches().contains(&"ns/5".to_string()));
}

#[test]
fn a_forge_error_on_a_merged_unit_does_not_stop_the_night() {
    let repo = Repo::new();
    auto(&repo, &Fakes::passing(), &[]).success();
    std::fs::write(repo.path.parent().unwrap().join("bin/fails-pr-list"), "").unwrap();
    let six = Fakes {
        units: &[6],
        labels_follow_edits: false,
        ..Fakes::passing()
    };
    let out = auto(&repo, &six, &[]).failure();
    assert!(stderr(&out).contains("ns: unit 5: "), "{}", stderr(&out));
    let ran: Vec<_> = events(&out)
        .into_iter()
        .filter(|e| e.get("ok").is_some())
        .map(|e| e["unit"].clone())
        .collect();
    assert_eq!(ran, [6]);
    assert!(repo.workspace("5").is_dir());
}

#[test]
fn auto_reports_why_a_change_was_not_merged() {
    let repo = Repo::new();
    codeowners_set(&repo, "/.github/ @owner\n");
    let fakes = Fakes {
        builds: ".github/workflows/ci.yml",
        ..Fakes::passing()
    };
    let out = auto(&repo, &fakes, &["--merge"]).success();
    let events = events(&out);
    let reason = events
        .iter()
        .find_map(|e| e["not_merged"].as_str())
        .expect("a not_merged event");
    assert_eq!(
        reason,
        ".github/workflows/ci.yml has an owner in .github/CODEOWNERS (line 1: /.github/), so a person merges it"
    );
    assert_eq!(
        events.last().unwrap()["status"],
        serde_json::json!(["status:waiting-for-human"])
    );
}

/// Three ready units, 1 to 3, whose harness always exits non-zero.
pub fn three_units_on_a_broken_harness() -> Fakes {
    Fakes {
        exit: 1,
        labels_follow_edits: false,
        units: &[1, 2, 3],
        ..Fakes::passing()
    }
}

fn started_units(out: &assert_cmd::assert::Assert) -> Vec<u64> {
    events(out)
        .iter()
        .filter(|e| e.get("ok").is_some())
        .map(|e| e["unit"].as_u64().unwrap())
        .collect()
}

#[test]
fn auto_stops_the_night_after_two_units_in_a_row_go_wrong_on_the_harness() {
    let repo = Repo::new();
    let out = auto(&repo, &three_units_on_a_broken_harness(), &[]).failure();
    assert_eq!(started_units(&out), [1, 2]);
    let stop = events(&out)
        .into_iter()
        .find(|e| e.get("stopped").is_some())
        .unwrap();
    assert_eq!(stop["stopped"], "went_wrong");
    assert_eq!(stop["units"], serde_json::json!([1, 2]));
    assert!(stop["reason"].as_str().unwrap().contains("in a row"));
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(
        err.contains("stopped: 2 units in a row went wrong (1, 2)"),
        "{err}"
    );
}

#[test]
fn a_usage_limit_that_resets_after_until_stops_ns_auto_at_once() {
    let repo = Repo::new();
    let fakes = Fakes {
        build_commits: BuildCommits::LimitedFarAhead,
        ..Fakes::passing()
    };
    // The guard only keeps a broken run from hanging for the 70 years the reset is away.
    let out = auto_by(
        &repo,
        &fakes,
        &["--until", "06:30"],
        Some(Duration::from_secs(120)),
    )
    .success();
    let stop = events(&out)
        .into_iter()
        .find(|e| e.get("stopped").is_some())
        .unwrap();
    assert_eq!(stop["stopped"], "usage_limit");
    assert!(!label_edits(&repo)
        .iter()
        .any(|l| l.contains("status:stuck")));
    let log = std::fs::read_to_string(repo.path.join(".git/ns/runs.jsonl")).unwrap_or_default();
    assert!(!log.contains(r#""to":"stuck""#), "{log}");
}

#[test]
fn a_night_warns_once_that_its_sessions_show_one_sign_of_bare_mode() {
    let repo = Repo::new();
    let path = tools(&repo, &three_units_on_a_broken_harness());
    let bin = repo.path.parent().unwrap().join("bin");
    crate::common::script(
        &bin,
        "claude",
        &format!(
            r#"cat >/dev/null; echo x >> "{}/sessions"
echo '{{"type":"system","subtype":"init","tools":["Read","Edit","Bash"],"memory_paths":{{"auto":"/m/"}},"permissionMode":"auto"}}'
exit 1"#,
            bin.display()
        ),
    );
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["runner", "start", "--max-attempts", "2"])
        .env("PATH", path)
        .current_dir(&repo.path)
        .assert()
        .failure();
    let sessions = std::fs::read_to_string(bin.join("sessions")).unwrap();
    assert_eq!(sessions.lines().count(), 4, "{sessions}");
    let err = stderr(&out);
    assert_eq!(err.matches("as in bare mode").count(), 1, "{err}");
}

/// Runs a night of three ready units whose sessions open with `event`, which `ns` ends there, and
/// checks that it stops at the first for `reason` and leaves every unit as it was.
fn night_halted(event: &'static str, reason: &str) {
    let repo = Repo::new();
    let fakes = Fakes {
        build_commits: BuildCommits::Opens(event),
        labels_follow_edits: false,
        units: &[1, 2, 3],
        ..Fakes::passing()
    };
    let out = auto(&repo, &fakes, &[]).failure();
    assert_eq!(started_units(&out), [1]);
    let night = events(&out)
        .into_iter()
        .find(|e| e.get("stopped").is_some() && e.get("unit").is_none())
        .unwrap();
    assert_eq!(night["stopped"], "harness_unfit");
    assert!(
        night["reason"].as_str().unwrap().contains(reason),
        "{night}"
    );

    let bin = repo.path.parent().unwrap().join("bin");
    let calls = std::fs::read_to_string(bin.join("claude.calls")).unwrap();
    assert_eq!(calls.lines().count(), 1, "{calls}");
    assert!(!label_edits(&repo)
        .iter()
        .any(|l| l.contains("status:stuck")));
    let summary = crate::night::night_summary(&repo);
    assert!(summary.contains("\nStopped early: "), "{summary}");
    assert!(summary.contains(reason), "{summary}");
    assert!(summary.contains("## Stuck\n\nNone\n"), "{summary}");
    assert!(summary.contains("## Stopped\n\n- #1: "), "{summary}");

    // The fake forge changes the labels of a unit only when there is one.
    let repo = Repo::new();
    let alone = Fakes {
        labels_follow_edits: true,
        units: &[5],
        ..fakes
    };
    auto(&repo, &alone, &[]).failure();
    let edits = label_edits(&repo);
    assert_eq!(edits.len(), 2, "{edits:?}");
    assert!(
        edits[1].contains("--add-label status:ready-for-agent"),
        "{edits:?}"
    );
}

#[test]
fn a_night_whose_sessions_start_bare_stops_at_once_and_leaves_every_unit_as_it_was() {
    night_halted(
        r#"{"type":"system","subtype":"init","tools":["Bash","Edit","Read"],"permissionMode":"auto"}"#,
        "DISABLE_AUTOUPDATER",
    );
}

#[test]
fn a_night_whose_sessions_start_in_another_mode_stops_at_once_and_leaves_every_unit_as_it_was() {
    night_halted(
        r#"{"type":"system","subtype":"init","tools":["Bash","Edit","Read","Skill"],"memory_paths":{"auto":"/m/"},"permissionMode":"default"}"#,
        "in its default mode",
    );
}

#[test]
fn a_limit_of_zero_runs_every_unit_however_many_go_wrong() {
    let repo = Repo::new();
    let out = auto(
        &repo,
        &three_units_on_a_broken_harness(),
        &["--max-failures-in-a-row", "0"],
    )
    .failure();
    assert_eq!(started_units(&out), [1, 2, 3]);
    assert!(events(&out).iter().all(|e| e.get("stopped").is_none()));
}

#[test]
fn units_stuck_for_failing_checks_do_not_stop_the_night() {
    let repo = Repo::new();
    let fakes = Fakes {
        first_review: FAIL,
        review: FAIL,
        labels_follow_edits: false,
        units: &[1, 2, 3],
        ..Fakes::passing()
    };
    let out = auto(&repo, &fakes, &["--max-failures-in-a-row", "1"]).failure();
    assert_eq!(started_units(&out), [1, 2, 3]);
    assert!(events(&out).iter().all(|e| e.get("stopped").is_none()));
}

/// How many times each unit's verification ran, by unit.
fn verify_runs(repo: &Repo, unit: &str) -> usize {
    std::fs::read_to_string(repo.path.join(".git/ns/runs.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .filter(|e| e["unit"] == unit && e["from"] == "verify")
        .count()
}

fn failing_verifications_of_two_units() -> Fakes {
    Fakes {
        first_verdict: FAIL,
        verdict: FAIL,
        labels_follow_edits: false,
        units: &[1, 2],
        ..Fakes::passing()
    }
}

#[test]
fn auto_gives_every_unit_the_setting_of_the_repository() {
    let repo = Repo::new();
    set_manifest(&repo, "[run]\nmax_attempts = 4\n");
    auto_run(
        &repo,
        &failing_verifications_of_two_units(),
        &[],
        None,
        true,
        &[],
    )
    .failure();
    assert_eq!(verify_runs(&repo, "1"), 4);
    assert_eq!(verify_runs(&repo, "2"), 4);
}

#[test]
fn auto_with_no_setting_gives_every_unit_three_attempts() {
    let repo = Repo::new();
    auto_run(
        &repo,
        &failing_verifications_of_two_units(),
        &[],
        None,
        true,
        &[],
    )
    .failure();
    assert_eq!(verify_runs(&repo, "1"), 3);
    assert_eq!(verify_runs(&repo, "2"), 3);
}

#[test]
fn auto_gives_every_unit_the_option_over_the_setting() {
    let repo = Repo::new();
    set_manifest(&repo, "[run]\nmax_attempts = 4\n");
    auto(
        &repo,
        &failing_verifications_of_two_units(),
        &["--max-attempts", "1"],
    )
    .failure();
    assert_eq!(verify_runs(&repo, "1"), 1);
    assert_eq!(verify_runs(&repo, "2"), 1);
}

#[test]
fn auto_with_a_bad_setting_is_an_error_and_runs_nothing() {
    let repo = Repo::new();
    set_manifest(&repo, "[run]\nmax_attempts = 0\n");
    let out = auto_run(&repo, &Fakes::passing(), &[], None, true, &[]).failure();
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(err.contains("run.max_attempts"), "{err}");
    assert!(out.get_output().stdout.is_empty());
}

#[test]
fn auto_with_a_bad_review_sessions_setting_is_an_error_and_runs_nothing() {
    for value in ["2", "\"3\""] {
        let repo = Repo::new();
        set_manifest(&repo, &format!("[review]\nsessions = {value}\n"));
        let out = auto_run(&repo, &Fakes::passing(), &[], None, true, &[]).failure();
        let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
        assert!(err.contains("review.sessions"), "{value}: {err}");
        assert!(out.get_output().stdout.is_empty(), "{value}");
    }
}

#[test]
fn auto_with_a_bad_review_verifiers_setting_is_an_error_and_runs_nothing() {
    for value in ["-1", "\"3\"", "1.5"] {
        let repo = Repo::new();
        set_manifest(&repo, &format!("[review]\nverifiers = {value}\n"));
        let out = auto_run(&repo, &Fakes::passing(), &[], None, true, &[]).failure();
        let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
        assert!(err.contains("review.verifiers"), "{value}: {err}");
        assert!(out.get_output().stdout.is_empty(), "{value}");
    }
}

#[test]
fn auto_with_a_bad_review_max_rounds_setting_is_an_error_and_runs_nothing() {
    for value in ["0", "-1", "\"5\"", "2.5"] {
        let repo = Repo::new();
        set_manifest(&repo, &format!("[review]\nmax_rounds = {value}\n"));
        let out = auto_run(&repo, &Fakes::passing(), &[], None, true, &[]).failure();
        let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
        assert!(err.contains("review.max_rounds"), "{value}: {err}");
        assert!(out.get_output().stdout.is_empty(), "{value}");
    }
}

#[test]
fn auto_deletes_old_transcripts_and_keeps_newer_ones() {
    let repo = Repo::new();
    let old = transcript_keep(&repo, "build-1.jsonl", 8);
    let new = transcript_keep(&repo, "build-2.jsonl", 6);
    auto(&repo, &Fakes::passing(), &[]).success();
    assert!(!old.exists());
    assert!(new.exists());
}

#[test]
fn auto_with_a_bad_transcript_days_setting_is_an_error_and_runs_nothing() {
    let repo = Repo::new();
    set_manifest(&repo, "[run]\ntranscript_days = -1\n");
    let old = transcript_keep(&repo, "build-1.jsonl", 40);
    let out = auto_run(&repo, &Fakes::passing(), &[], None, true, &[]).failure();
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(err.contains("run.transcript_days"), "{err}");
    assert!(out.get_output().stdout.is_empty());
    assert!(old.exists());
}

#[test]
fn auto_with_a_bad_ci_timeout_setting_is_an_error_and_runs_nothing() {
    let repo = Repo::new();
    set_manifest(&repo, "[ship]\nci_timeout_seconds = 0\n");
    let out = auto_run(&repo, &Fakes::passing(), &[], None, true, &[]).failure();
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(err.contains("ship.ci_timeout_seconds"), "{err}");
    assert!(out.get_output().stdout.is_empty());
}

/// Three issues nobody has triaged, whose triage sessions end as `sessions` says.
fn three_untriaged(sessions: &'static str) -> Fakes {
    Fakes {
        labels: UNTRIAGED,
        labels_follow_edits: false,
        units: &[1, 2, 3],
        sessions,
        ..Fakes::passing()
    }
}

fn stderr(out: &assert_cmd::assert::Assert) -> String {
    String::from_utf8(out.get_output().stderr.clone()).unwrap()
}

fn tried(err: &str, what: &str) -> usize {
    err.matches(what).count()
}

#[test]
fn auto_stops_triaging_after_two_sessions_in_a_row_fail() {
    let repo = Repo::new();
    let out = auto(&repo, &three_untriaged("fff"), &[]).failure();
    let err = stderr(&out);
    assert_eq!(tried(&err, "was not triaged"), 2, "{err}");
    assert!(err.contains("unit 1 was not triaged"), "{err}");
    assert!(err.contains("unit 2 was not triaged"), "{err}");
    assert!(
        err.contains("stopped: 2 units in a row went wrong (1, 2)"),
        "{err}"
    );
    assert!(events(&out).iter().any(|e| e["stopped"] == "went_wrong"));
}

#[test]
fn a_triage_that_succeeds_between_two_failures_ends_the_streak() {
    let repo = Repo::new();
    let out = auto(&repo, &three_untriaged("fsf"), &[]).failure();
    let err = stderr(&out);
    assert_eq!(tried(&err, "was not triaged"), 2, "{err}");
    assert!(!err.contains("stopped:"), "{err}");
    assert_eq!(events(&out).len(), 1);
}

#[test]
fn a_limit_of_zero_triages_every_unit_however_many_sessions_fail() {
    let repo = Repo::new();
    let out = auto(
        &repo,
        &three_untriaged("fff"),
        &["--max-failures-in-a-row", "0"],
    )
    .failure();
    let err = stderr(&out);
    assert_eq!(tried(&err, "was not triaged"), 3, "{err}");
    assert!(!err.contains("stopped:"), "{err}");
}

#[test]
fn a_triage_answer_ns_cannot_use_does_not_count_toward_the_stop() {
    let repo = Repo::new();
    let out = auto(&repo, &three_untriaged("bbb"), &[]).failure();
    let err = stderr(&out);
    assert_eq!(tried(&err, "was not triaged"), 3, "{err}");
    assert!(!err.contains("stopped:"), "{err}");
}

#[test]
fn a_failed_triage_streak_keeps_auto_from_troubleshooting_or_running_more() {
    let repo = Repo::new();
    let fakes = Fakes {
        labels: UNTRIAGED,
        units: &[1, 2],
        labels_follow_edits: false,
        sessions: "ff",
        ..Fakes::passing()
    };
    let out = auto(&repo, &fakes, &["--max-failures-in-a-row", "2"]).failure();
    assert!(started_units(&out).is_empty());
    assert!(stderr(&out).contains("stopped: 2 units in a row went wrong (1, 2)"));
}

#[test]
fn auto_stops_troubleshooting_after_two_sessions_in_a_row_fail() {
    let repo = Repo::new();
    let fakes = Fakes {
        labels: r#"[{"name":"status:needs-repro"}]"#,
        labels_follow_edits: false,
        units: &[1, 2, 3],
        sessions: "fff",
        ..Fakes::passing()
    };
    let out = auto(&repo, &fakes, &[]).failure();
    let err = stderr(&out);
    assert_eq!(tried(&err, "was not troubleshot"), 2, "{err}");
    assert!(
        err.contains("stopped: 2 units in a row went wrong (1, 2)"),
        "{err}"
    );
}

#[test]
fn a_troubleshoot_that_succeeds_ends_the_streak() {
    let repo = Repo::new();
    let fakes = Fakes {
        labels: r#"[{"name":"status:needs-repro"}]"#,
        labels_follow_edits: false,
        units: &[1, 2, 3],
        sessions: "fsf",
        ..Fakes::passing()
    };
    let out = auto(&repo, &fakes, &[]).failure();
    let err = stderr(&out);
    assert_eq!(tried(&err, "was not troubleshot"), 2, "{err}");
    assert!(!err.contains("stopped:"), "{err}");
}

#[test]
fn a_troubleshoot_answer_ns_cannot_use_does_not_count_toward_the_stop() {
    let repo = Repo::new();
    let fakes = Fakes {
        labels: r#"[{"name":"status:needs-repro"}]"#,
        labels_follow_edits: false,
        units: &[1, 2, 3],
        sessions: "bbb",
        ..Fakes::passing()
    };
    let out = auto(&repo, &fakes, &[]).failure();
    let err = stderr(&out);
    assert_eq!(tried(&err, "was not troubleshot"), 3, "{err}");
    assert!(!err.contains("stopped:"), "{err}");
}

#[test]
fn a_unit_the_forge_says_is_blocked_waits_and_is_named_in_the_dry_run() {
    let repo = Repo::new();
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let issues = [
        unit(1, &["status:ready-for-agent"], "OWNER"),
        unit(2, &["status:ready-for-agent"], "OWNER"),
        unit(3, &["status:ready-for-agent"], "OWNER"),
    ]
    .join(",");
    let cleared = cleared_arms(&issues);
    // Unit 1 has an open blocker and a closed one, unit 2 a closed one, unit 3 none; the call for
    // unit 3 fails.
    script(
        &bin,
        "gh",
        &format!(
            r#"case "$*" in
{cleared}*issues/1/dependencies*) echo '[[{{"number":7,"state":"open"}},{{"number":8,"state":"closed"}}]]';;
*issues/2/dependencies*) echo '[[{{"number":8,"state":"closed"}}]]';;
*issues/3/dependencies*) echo 'HTTP 404' >&2; exit 1;;
*) echo '[[{issues}]]';;
esac"#
        ),
    );
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["runner", "start", "--dry-run"])
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path)
        .assert()
        .success();
    let plan: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(numbers(&plan["queue"]), [2, 3]);
    assert_eq!(
        plan["skipped"],
        serde_json::json!([{ "unit": 1, "why": "blocked by #7" }])
    );
}

#[test]
fn auto_gives_triage_troubleshoot_and_the_states_their_own_models() {
    let repo = Repo::new();
    codeowners_set(&repo, "/.github/ @owner\n");
    set_manifest(
        &repo,
        "[model]\ndefault = \"sonnet\"\ntriage = \"haiku\"\ntroubleshoot = \"fable\"\nbuild = \"opus\"\n",
    );
    let fakes = Fakes {
        labels: UNTRIAGED,
        ..Fakes::passing()
    };
    auto(&repo, &fakes, &[]).success();
    assert_eq!(models_used(&repo, "triage"), ["haiku"]);
    assert_eq!(models_used(&repo, "build"), ["opus"]);
    assert_eq!(models_used(&repo, "verify"), ["sonnet"]);
}

#[test]
fn auto_troubleshoots_with_the_troubleshoot_model() {
    let repo = Repo::new();
    set_manifest(
        &repo,
        "[model]\ndefault = \"sonnet\"\ntroubleshoot = \"fable\"\n",
    );
    let fakes = Fakes {
        labels: r#"[{"name":"status:needs-repro"}]"#,
        labels_follow_edits: false,
        units: &[1],
        ..Fakes::passing()
    };
    auto(&repo, &fakes, &["--max-units", "0"]).success();
    assert_eq!(models_used(&repo, "troubleshoot"), ["fable"]);
}

#[test]
fn the_model_option_of_auto_beats_every_key_for_every_session() {
    let repo = Repo::new();
    codeowners_set(&repo, "/.github/ @owner\n");
    set_manifest(&repo, "[model]\ndefault = \"sonnet\"\ntriage = \"haiku\"\n");
    let fakes = Fakes {
        labels: UNTRIAGED,
        ..Fakes::passing()
    };
    auto(&repo, &fakes, &["--model", "opus"]).success();
    for kind in ["triage", "build", "verify"] {
        assert_eq!(models_used(&repo, kind), ["opus"], "{kind}");
    }
    assert_eq!(models_used(&repo, "review"), ["opus"; 3]);
}

#[test]
fn auto_gives_triage_troubleshoot_and_the_states_their_own_efforts() {
    let table = "[effort]\ndefault = \"low\"\ntriage = \"medium\"\ntroubleshoot = \"max\"\n";
    let repo = Repo::new();
    codeowners_set(&repo, "/.github/ @owner\n");
    set_manifest(&repo, table);
    let fakes = Fakes {
        labels: UNTRIAGED,
        ..Fakes::passing()
    };
    auto(&repo, &fakes, &[]).success();
    assert_eq!(runs_on(&repo, "triage"), ["--effort medium"]);
    assert_eq!(runs_on(&repo, "build"), ["--effort low"]);
    let repo = Repo::new();
    set_manifest(&repo, table);
    let fakes = Fakes {
        labels: r#"[{"name":"status:needs-repro"}]"#,
        labels_follow_edits: false,
        units: &[1],
        ..Fakes::passing()
    };
    auto(&repo, &fakes, &["--max-units", "0"]).success();
    assert_eq!(runs_on(&repo, "troubleshoot"), ["--effort max"]);
}

#[test]
fn auto_with_an_effort_the_model_does_not_take_is_an_error_and_runs_nothing() {
    let repo = Repo::new();
    set_manifest(
        &repo,
        "[model]\ntroubleshoot = \"claude-haiku-4-5\"\n[effort]\ntroubleshoot = \"low\"\n",
    );
    let out = auto_run(&repo, &Fakes::passing(), &[], None, true, &[]).failure();
    assert!(stderr(&out).contains("effort.troubleshoot"));
    assert!(out.get_output().stdout.is_empty());
}

#[test]
fn auto_with_a_bad_model_table_is_an_error_and_runs_nothing() {
    let repo = Repo::new();
    set_manifest(&repo, "[model]\nbuild = 7\n");
    let out = auto_run(&repo, &Fakes::passing(), &[], None, true, &[]).failure();
    assert!(stderr(&out).contains("model.build"));
    assert!(out.get_output().stdout.is_empty());
}

#[test]
fn auto_leaves_an_open_change_request_alone_however_far_behind_its_base_is() {
    let repo = Repo::new();
    counted_check(&repo, false);
    main_published(&repo);
    let stays_ready = Fakes {
        labels_follow_edits: false,
        ..Fakes::passing()
    };
    run_with(&repo, &tools(&repo, &stays_ready), &[]).success();
    base_advanced(&repo, "other.txt", "other");
    let pushed = crate::common::git(&origin(&repo), &["rev-parse", "ns/5"]);
    let looks = gh_log(&repo).matches("pr checks").count();
    let out = auto_by(&repo, &stays_ready, &[], Some(Duration::from_secs(120))).success();
    assert!(
        events(&out).iter().all(|e| e.get("refresh").is_none()),
        "{:?}",
        events(&out)
    );
    assert_eq!(
        crate::common::git(&origin(&repo), &["rev-parse", "ns/5"]),
        pushed
    );
    assert_eq!(check_runs(&repo), 1);
    assert_eq!(gh_log(&repo).matches("pr checks").count(), looks);
}

#[test]
fn status_names_the_ns_auto_process_as_the_one_running_its_unit() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    let bin = repo.path.parent().unwrap().join("bin");
    // The first harness session waits for the test; the rest run the generated fake.
    std::fs::rename(bin.join("claude"), bin.join("claude.real")).unwrap();
    crate::common::script(
        &bin,
        "claude",
        &format!(
            r#"p="$(cat)"
if [ ! -e "{b}/started" ]; then touch "{b}/started"; while [ ! -e "{b}/release" ]; do sleep 0.05; done; fi
printf %s "$p" | "{b}/claude.real" "$@""#,
            b = bin.display()
        ),
    );
    let mut auto = std::process::Command::new(assert_cmd::cargo::cargo_bin("ns"))
        .args([
            "runner",
            "start",
            "--ci-poll-seconds",
            "0",
            "--max-attempts",
            "2",
        ])
        .env("PATH", &path)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .current_dir(&repo.path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    wait_until(&mut [&mut auto], "the harness started", || {
        bin.join("started").exists()
    });
    let read = || -> serde_json::Value {
        let out = Command::cargo_bin("ns")
            .unwrap()
            .args(["unit", "list"])
            .env("PATH", &path)
            .current_dir(&repo.path)
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let during = read();
    assert!(repo.path.join(".git/ns/auto.lock").exists());
    std::fs::write(bin.join("release"), "").unwrap();
    auto.wait().unwrap();
    let after = read();
    assert_eq!(during["units"].as_array().unwrap().len(), 1);
    assert_eq!(during["units"][0]["running"]["pid"], auto.id());
    assert_eq!(after["units"][0]["running"], serde_json::Value::Null);
}
