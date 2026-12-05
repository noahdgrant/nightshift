use crate::common::Repo;
use crate::run::{tools, Fakes};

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
    let hook = bin.join("on-issue-edit");
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\ngrep -q status:stuck '{log}' && mkdir -p '{dir}' && touch '{gone}'\nexit 0\n",
            log = bin.join("gh.log").display(),
            dir = gone.parent().unwrap().display(),
            gone = gone.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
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
