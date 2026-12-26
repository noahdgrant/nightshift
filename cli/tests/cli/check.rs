use crate::common;

use assert_cmd::Command;
use common::Repo;

fn ns(dir: &std::path::Path, args: &[&str]) -> assert_cmd::assert::Assert {
    Command::cargo_bin("ns")
        .unwrap()
        .args(args)
        .current_dir(dir)
        .assert()
}

fn report(assert: assert_cmd::assert::Assert) -> serde_json::Value {
    serde_json::from_slice(&assert.get_output().stdout).unwrap()
}

fn runs(log: &std::path::Path) -> usize {
    std::fs::read_to_string(log).map_or(0, |t| t.lines().count())
}

/// A repository whose checks append to a log, and the workspace of unit 1.
fn with_logging_checks(command_tail: &str) -> (Repo, std::path::PathBuf, std::path::PathBuf) {
    let repo = Repo::new();
    let log = repo.path.parent().unwrap().join("checks.log");
    repo.set_check(&format!("echo ran >> {}\n{command_tail}", log.display()));
    ns(&repo.path, &["workspace", "new", "1"]).success();
    let workspace = repo.workspace("1");
    (repo, workspace, log)
}

#[test]
fn checks_that_passed_on_the_same_work_are_not_run_again() {
    let (_repo, ws, log) = with_logging_checks("exit 0");
    let first = report(ns(&ws, &["check"]).success());
    assert_eq!(
        (first["ok"].as_bool(), first["cached"].as_bool()),
        (Some(true), Some(false))
    );
    let second = report(ns(&ws, &["check"]).success());
    assert_eq!(second["cached"].as_bool(), Some(true));
    assert_eq!(runs(&log), 1);
    std::fs::write(ws.join("new.txt"), "changed").unwrap();
    ns(&ws, &["check"]).success();
    assert_eq!(runs(&log), 2);
}

#[test]
fn checks_that_failed_are_run_again() {
    let (_repo, ws, log) = with_logging_checks("exit 1");
    assert_eq!(
        report(ns(&ws, &["check"]).failure())["ok"].as_bool(),
        Some(false)
    );
    ns(&ws, &["check"]).failure();
    assert_eq!(runs(&log), 2);
}

#[test]
fn a_unit_that_changes_the_checks_is_held_to_its_change() {
    let (_repo, ws, log) = with_logging_checks("exit 0");
    ns(&ws, &["check"]).success();
    let changed = format!("echo changed >> {}\nexit 1", log.display());
    std::fs::write(ws.join(".nightshift/check"), changed).unwrap();
    ns(&ws, &["check"]).failure();
    assert_eq!(
        runs(&log),
        2,
        "the changed command ran, not the cached pass"
    );
}

#[test]
fn a_check_added_later_reaches_units_started_after_it_and_not_before() {
    let (repo, early, _log) = with_logging_checks("exit 0");
    let later_log = repo.path.parent().unwrap().join("later.log");
    repo.set_check(&format!("echo later >> {}", later_log.display()));
    ns(&repo.path, &["workspace", "new", "2"]).success();
    ns(&early, &["check"]).success();
    assert_eq!(runs(&later_log), 0);
    ns(&repo.workspace("2"), &["check"]).success();
    assert_eq!(runs(&later_log), 1);
}

#[test]
fn a_repository_with_no_checks_passes_them() {
    let repo = Repo::new();
    ns(&repo.path, &["workspace", "new", "1"]).success();
    let r = report(ns(&repo.workspace("1"), &["check"]).success());
    assert_eq!(r["configured"].as_bool(), Some(false));
}

#[test]
fn a_subdirectory_runs_the_checks_of_its_checkout_from_the_top() {
    let repo = Repo::new();
    let log = repo.path.parent().unwrap().join("checks.log");
    // Fails anywhere but at the top, where the file it reads is.
    repo.set_check(&format!("cat .nightshift/check >> {}", log.display()));
    let sub = repo.path.join("docs/deep");
    std::fs::create_dir_all(&sub).unwrap();
    let r = report(ns(&sub, &["check"]).success());
    assert_eq!(
        r,
        serde_json::json!({ "ok": true, "configured": true, "cached": false })
    );
    assert_eq!(runs(&log), 1);
}

#[test]
fn checks_that_fail_fail_from_a_subdirectory_too() {
    let (_repo, ws, log) = with_logging_checks("exit 1");
    let sub = ws.join("docs");
    std::fs::create_dir(&sub).unwrap();
    let r = report(ns(&sub, &["check"]).failure());
    assert_eq!(
        r,
        serde_json::json!({ "ok": false, "configured": true, "cached": false })
    );
    assert_eq!(runs(&log), 1);
}

#[test]
fn a_pass_is_remembered_between_the_top_and_a_subdirectory() {
    let (_repo, ws, log) = with_logging_checks("exit 0");
    let sub = ws.join("docs");
    std::fs::create_dir(&sub).unwrap();
    let cached = |dir| report(ns(dir, &["check"]).success())["cached"].as_bool();
    assert_eq!(cached(&ws), Some(false));
    assert_eq!(cached(&sub), Some(true));
    // A change outside the subdirectory counts there as well.
    std::fs::write(ws.join("new.txt"), "changed").unwrap();
    assert_eq!(cached(&sub), Some(false));
    assert_eq!(cached(&ws), Some(true));
    assert_eq!(runs(&log), 2);
}

#[test]
fn a_subdirectory_of_a_linked_worktree_runs_that_worktrees_checks() {
    let (_repo, ws, log) = with_logging_checks("exit 0");
    let own = ws.parent().unwrap().join("own.log");
    std::fs::write(
        ws.join(".nightshift/check"),
        format!("echo own >> {}", own.display()),
    )
    .unwrap();
    let sub = ws.join("docs");
    std::fs::create_dir(&sub).unwrap();
    ns(&sub, &["check"]).success();
    assert_eq!((runs(&own), runs(&log)), (1, 0));
}

#[test]
fn a_hook_in_a_linked_worktree_that_checks_from_a_subdirectory_refuses_the_commit() {
    let (repo, ws, log) = with_logging_checks("exit 1");
    std::fs::create_dir(ws.join("docs")).unwrap();
    let hooks = repo.path.join(".git/hooks");
    let ns = assert_cmd::cargo::cargo_bin("ns");
    // Git sends what a hook prints to its own stderr.
    let said = ws.parent().unwrap().join("said.json");
    let script = format!(
        "cd docs && NS_DEV=1 '{}' check >'{}'",
        ns.display(),
        said.display()
    );
    std::fs::create_dir_all(&hooks).unwrap();
    common::script(&hooks, "pre-commit", &script);
    Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["commit", "-q", "--allow-empty", "-m", "x"])
        .current_dir(&ws)
        .assert()
        .failure();
    let r: serde_json::Value = serde_json::from_slice(&std::fs::read(&said).unwrap()).unwrap();
    assert_eq!(
        r,
        serde_json::json!({ "ok": false, "configured": true, "cached": false })
    );
    assert_eq!(runs(&log), 1);
}

#[test]
fn a_work_tree_in_the_environment_does_not_choose_the_checks_or_the_files() {
    let (other, _, others_log) = with_logging_checks("exit 0");
    let (repo, _, log) = with_logging_checks("test ! -e broken");
    let check = || {
        Command::cargo_bin("ns")
            .unwrap()
            .arg("check")
            .env("GIT_WORK_TREE", &other.path)
            .current_dir(&repo.path)
            .assert()
    };
    check().success();
    assert_eq!((runs(&log), runs(&others_log)), (1, 0));
    // The pass was for the files that are here, not for the other repository's.
    std::fs::write(repo.path.join("broken"), "x").unwrap();
    check().failure();
    assert_eq!((runs(&log), runs(&others_log)), (2, 0));
}

#[test]
fn a_checkout_only_the_environment_names_is_an_error() {
    let (repo, _, log) = with_logging_checks("exit 0");
    let outside = tempfile::tempdir().unwrap();
    let out = Command::cargo_bin("ns")
        .unwrap()
        .arg("check")
        .env("GIT_DIR", repo.path.join(".git"))
        .env("GIT_WORK_TREE", outside.path())
        .current_dir(outside.path())
        .assert()
        .failure();
    assert!(out.get_output().stdout.is_empty());
    assert_eq!(runs(&log), 0);
}

#[test]
fn a_repository_with_no_checks_says_so_from_a_subdirectory() {
    let repo = Repo::new();
    let sub = repo.path.join("docs");
    std::fs::create_dir(&sub).unwrap();
    let r = report(ns(&sub, &["check"]).success());
    assert_eq!(r, serde_json::json!({ "ok": true, "configured": false }));
}

#[test]
fn checks_that_run_out_of_time_fail_and_are_not_remembered() {
    let (_repo, ws, _log) = with_logging_checks("sleep 30");
    let out = report(ns(&ws, &["check", "--timeout-seconds", "0"]).failure());
    assert_eq!(out["ok"].as_bool(), Some(false));
    // A remembered pass would make this succeed.
    ns(&ws, &["check", "--timeout-seconds", "0"]).failure();
}

/// A repository whose checks pass, holding `files` in the workspace of unit 1.
fn with_files(files: &[(&str, &[u8])]) -> (Repo, std::path::PathBuf) {
    let repo = Repo::new();
    repo.set_check("exit 0");
    for (name, content) in files {
        let file = repo.path.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, content).unwrap();
    }
    common::git(&repo.path, &["add", "."]);
    common::git(&repo.path, &["commit", "-q", "-m", "files"]);
    ns(&repo.path, &["workspace", "new", "1"]).success();
    let ws = repo.workspace("1");
    (repo, ws)
}

#[test]
fn an_invalid_rubric_file_fails_naming_the_file() {
    let (_repo, ws) = with_files(&[
        (
            "docs/agents/rubrics/good.md",
            b"---\nname: good\npass: 0.5\n---\nJudge.\n",
        ),
        (
            "docs/agents/rubrics/bad.md",
            b"---\nname: other\npass: 0.5\n---\nJudge.\n",
        ),
    ]);
    let out = ns(&ws, &["check"]).failure();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
    assert!(
        stderr.contains("docs/agents/rubrics/bad.md: its `name` is other, not bad"),
        "{stderr}"
    );
    assert!(!stderr.contains("good.md"), "{stderr}");
}

#[test]
fn an_invalid_rubric_file_fails_from_a_subdirectory_too() {
    let (_repo, ws) = with_files(&[
        (
            "docs/agents/rubrics/bad.md",
            b"---\nname: other\npass: 0.5\n---\nJudge.\n",
        ),
        ("sub/keep.txt", b"x\n"),
    ]);
    let out = ns(&ws.join("sub"), &["check"]).failure();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
    assert!(
        stderr.contains("docs/agents/rubrics/bad.md: its `name` is other, not bad"),
        "{stderr}"
    );
}

#[test]
fn an_invalid_rubric_file_still_says_whether_this_worktree_has_checks() {
    let (_repo, ws) = with_files(&[(
        "docs/agents/rubrics/bad.md",
        b"---\nname: other\npass: 0.5\n---\nJudge.\n",
    )]);
    let configured = |dir| report(ns(dir, &["check"]).failure())["configured"].as_bool();
    assert_eq!(configured(&ws), Some(true));
    std::fs::remove_file(ws.join(".nightshift/check")).unwrap();
    assert_eq!(configured(&ws), Some(false));
}

#[test]
fn a_linked_worktree_is_held_to_its_own_rubric_files_and_not_the_main_checkouts() {
    let (repo, ws) = with_files(&[("keep.txt", b"x\n")]);
    let break_in = |top: &std::path::Path| {
        let file = top.join("docs/agents/rubrics/bad.md");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "---\nname: other\npass: 0.5\n---\nJudge.\n").unwrap();
        file
    };
    let main_only = break_in(&repo.path);
    ns(&ws, &["check"]).success();
    ns(&repo.path, &["check"]).failure();
    std::fs::remove_file(main_only).unwrap();
    break_in(&ws);
    ns(&ws, &["check"]).failure();
    ns(&repo.path, &["check"]).success();
}
