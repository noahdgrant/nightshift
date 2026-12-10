use crate::common::Repo;
use crate::run::{manifest_set, run_merged, run_with, tools, Fakes};

use assert_cmd::Command;
use serde_json::{json, Value};

/// Runs `ns unit run 5` on a unit whose harness fails, with no `[notify]`, so it gets stuck.
pub fn stuck(repo: &Repo) -> assert_cmd::assert::Assert {
    let config = repo.path.parent().unwrap().join("machine.toml");
    std::fs::write(&config, "").unwrap();
    let fakes = Fakes {
        exit: 1,
        ..Fakes::passing()
    };
    Command::cargo_bin("ns")
        .unwrap()
        .args([
            "unit",
            "run",
            "5",
            "--ci-poll-seconds",
            "0",
            "--max-attempts",
            "2",
        ])
        .args(["--gates", "auto"])
        .env("PATH", tools(repo, &fakes))
        .env("NS_CONFIG", &config)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .current_dir(&repo.path)
        .assert()
        .failure()
}

pub fn wait(repo: &Repo, args: &[&str]) -> assert_cmd::assert::Assert {
    Command::cargo_bin("ns")
        .unwrap()
        .args(["unit", "wait"])
        .args(args)
        .current_dir(&repo.path)
        .assert()
}

#[test]
fn wait_since_prints_a_move_another_run_made_with_no_notify_set() {
    let repo = Repo::new();
    stuck(&repo);
    let out = wait(&repo, &["--since", "0", "--timeout", "0"]).success();
    let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    let mut found: Value = serde_json::from_str(&stdout).unwrap();
    assert!(found["at"].as_u64().unwrap() > 0);
    found.as_object_mut().unwrap().remove("at");
    assert_eq!(
        found,
        json!({"move": "stuck", "unit": 5, "title": "Add a thing", "state": "stuck",
               "reason": "went_wrong", "url": ""})
    );
}

#[test]
fn a_move_is_logged_for_wait_when_the_forge_cannot_get_the_unit() {
    let repo = Repo::new();
    let bin = repo.path.parent().unwrap().join("bin");
    // Once `ns unit run` has labelled the unit stuck, the forge's unit lookup fails.
    let gone = bin.join("fails-api-repos/{owner}/{repo}/issues/5");
    std::fs::create_dir_all(&bin).unwrap();
    crate::common::script(
        &bin,
        "on-issue-edit",
        &format!(
            "grep -q status:stuck '{log}' && mkdir -p '{dir}' && touch '{gone}'\nexit 0",
            log = bin.join("gh.log").display(),
            dir = gone.parent().unwrap().display(),
            gone = gone.display(),
        ),
    );
    let run = stuck(&repo);
    let err = String::from_utf8(run.get_output().stderr.clone()).unwrap();
    assert!(
        err.contains("ns: cannot get unit 5 to tell about it"),
        "{err}"
    );
    let out = wait(&repo, &["--since", "0", "--timeout", "0"]).success();
    let mut found: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    found.as_object_mut().unwrap().remove("at");
    assert_eq!(
        found,
        json!({"move": "stuck", "unit": 5, "title": "", "state": "stuck",
               "reason": "went_wrong", "url": ""})
    );
}

#[test]
fn wait_times_out_with_nothing_printed_on_a_move_made_before_it_or_not_asked_for() {
    let repo = Repo::new();
    stuck(&repo);
    for args in [
        &["--timeout", "0"][..],
        &["--since", "0", "--timeout", "0", "--unit", "6"],
        &[
            "--since",
            "0",
            "--timeout",
            "0",
            "--on",
            "merged,night_ended",
        ],
    ] {
        let out = wait(&repo, args).code(1);
        assert!(out.get_output().stdout.is_empty(), "{args:?}");
        assert!(out.get_output().stderr.is_empty(), "{args:?}");
    }
}

#[test]
fn wait_refuses_a_move_it_does_not_know() {
    let repo = Repo::new();
    let out = wait(&repo, &["--on", "asleep", "--timeout", "0"]).code(2);
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(err.contains("none of stuck, waiting_for_human"), "{err}");
}

/// Fakes whose retrospective ends on a usage limit with no reset, after the change has merged.
fn limited_retrospective() -> Fakes {
    Fakes {
        retro: "limit",
        ..Fakes::passing()
    }
}

/// The move `ns unit wait --since 0` prints for `on`, without its time.
fn waited(repo: &Repo, on: &str) -> Value {
    let out = wait(repo, &["--since", "0", "--timeout", "0", "--on", on]).success();
    let mut found: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    found.as_object_mut().unwrap().remove("at");
    found
}

#[test]
fn wait_reports_a_unit_a_usage_limit_stopped_in_the_state_it_is_left_in() {
    let repo = Repo::new();
    run_merged(&repo, &limited_retrospective(), &["--max-attempts", "1"]).failure();
    assert_eq!(
        waited(&repo, "stopped"),
        json!({"move": "stopped", "unit": 5, "title": "Add a thing", "state": "retrospective",
               "reason": "usage_limit", "url": "https://forge.example/9"})
    );
}

#[test]
fn wait_reports_a_held_merge_as_not_merged_with_why() {
    let repo = Repo::new();
    manifest_set(&repo, "[merge]\nhuman_review = [\"*.txt\"]\n");
    run_with(&repo, &tools(&repo, &Fakes::passing()), &["--merge"]).success();
    let found = waited(&repo, "not_merged");
    assert_eq!(found["move"], "not_merged");
    assert_eq!(found["unit"], 5);
    assert_eq!(found["state"], "clean_up");
    assert_eq!(
        found["reason"],
        "thing.txt matches *.txt in merge.human_review, so a person merges it"
    );
}

#[test]
fn wait_with_no_on_reports_the_new_moves_too() {
    let repo = Repo::new();
    run_merged(&repo, &limited_retrospective(), &["--max-attempts", "1"]).failure();
    let out = wait(&repo, &["--since", "0", "--timeout", "0"]).success();
    let found: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(found["move"], "stopped");
}

#[test]
fn wait_reports_a_merge_a_person_made_during_the_night() {
    let repo = Repo::new();
    let fakes = crate::auto::merged_during_the_night(&repo);
    crate::auto::auto(&repo, &fakes, &[]);
    let out = wait(
        &repo,
        &[
            "--unit",
            "5",
            "--since",
            "0",
            "--timeout",
            "0",
            "--on",
            "merged",
        ],
    )
    .success();
    let mut found: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    found.as_object_mut().unwrap().remove("at");
    assert_eq!(
        found,
        json!({"move": "merged", "unit": 5, "title": "Add a thing", "state": "done",
               "reason": "", "url": "https://forge.example/9"})
    );
}
