use crate::common;

use assert_cmd::Command;
use common::{git, Repo};

fn ns(repo: &Repo, args: &[&str]) -> assert_cmd::assert::Assert {
    Command::cargo_bin("ns")
        .unwrap()
        .args(args)
        .current_dir(&repo.path)
        .assert()
}

#[test]
fn new_creates_the_workspace_on_its_branch_and_is_idempotent() {
    let repo = Repo::new();
    ns(&repo, &["workspace", "new", "1"]).success();
    assert!(repo.workspace("1").is_dir());
    assert!(repo.branches().contains(&"ns/1".to_string()));
    ns(&repo, &["workspace", "new", "1"]).success();
}

#[test]
fn remove_keeps_the_branch_and_new_checks_it_out_again() {
    let repo = Repo::new();
    ns(&repo, &["workspace", "new", "1"]).success();
    ns(&repo, &["workspace", "remove", "1"]).success();
    assert!(!repo.workspace("1").exists());
    assert!(repo.branches().contains(&"ns/1".to_string()));
    ns(&repo, &["workspace", "new", "1"]).success();
    assert!(repo.workspace("1").is_dir());
}

#[test]
fn new_and_remove_print_the_unit_as_a_number() {
    let repo = Repo::new();
    let out = ns(&repo, &["workspace", "new", "3"]).success();
    let line: serde_json::Value =
        serde_json::from_slice(&out.get_output().stdout).expect("one JSON line");
    assert_eq!(line["unit"], serde_json::json!(3));
    assert_eq!(line["branch"], serde_json::json!("ns/3"));
    let out = ns(&repo, &["workspace", "remove", "3"]).success();
    let line: serde_json::Value =
        serde_json::from_slice(&out.get_output().stdout).expect("one JSON line");
    assert_eq!(line, serde_json::json!({ "unit": 3, "removed": true }));
}

fn commit(repo: &Repo, name: &str) -> String {
    std::fs::write(repo.path.join(name), name).unwrap();
    git(&repo.path, &["add", name]);
    git(&repo.path, &["commit", "-q", "-m", name]);
    git(&repo.path, &["rev-parse", "HEAD"])
}

fn started_at(repo: &Repo, unit: &str) -> [String; 2] {
    let record = format!("refs/ns/base/ns/{unit}");
    [
        git(&repo.workspace(unit), &["rev-parse", "HEAD"]),
        git(&repo.path, &["rev-parse", &record]),
    ]
}

fn said(ran: &assert_cmd::assert::Assert) -> String {
    String::from_utf8(ran.get_output().stderr.clone()).unwrap()
}

#[test]
fn a_new_unit_starts_from_the_remotes_base_branch_whatever_the_main_checkout_is_on() {
    let behind: &[&[&str]] = &[&["reset", "-q", "--hard", "HEAD~1"]];
    let detached: &[&[&str]] = &[&["checkout", "-q", "--detach", "HEAD~1"]];
    let branch: &[&[&str]] = &[&["checkout", "-q", "-b", "mine"]];
    for (commands, unpushed, notice) in [
        (behind, 0, ""),
        (detached, 0, ""),
        (
            branch,
            1,
            "without the 1 commit of the main checkout that is not on it",
        ),
        (
            &[],
            2,
            "without the 2 commits of the main checkout that are not on it",
        ),
    ] {
        let repo = Repo::new();
        let tip = commit(&repo, "theirs");
        git(&repo.path, &["push", "-q", "origin", "main"]);
        // What the checkout last heard of the remote does not count.
        git(
            &repo.path,
            &["update-ref", "refs/remotes/origin/main", "main~1"],
        );
        for command in commands {
            git(&repo.path, command);
        }
        for n in 0..unpushed {
            commit(&repo, &format!("mine-{n}"));
        }
        let here = git(&repo.path, &["rev-parse", "HEAD"]);
        let ran = ns(&repo, &["workspace", "new", "1"]).success();
        assert_eq!(started_at(&repo, "1"), [tip.clone(), tip]);
        let said = said(&ran);
        assert!(said.contains(notice), "{said}");
        assert_eq!(said.contains("main checkout"), unpushed > 0, "{said}");
        assert_eq!(git(&repo.path, &["rev-parse", "HEAD"]), here);

        ns(&repo, &["workspace", "new", "2", "--base", "HEAD"]).success();
        assert_eq!(started_at(&repo, "2"), [here.clone(), here]);
    }
}

#[test]
fn a_new_unit_starts_from_the_main_checkout_when_the_remote_has_no_base_branch() {
    for without in [None, Some(["remote", "remove", "origin"])] {
        let repo = Repo::new();
        if let Some(command) = without {
            git(&repo.path, &command);
        }
        let here = git(&repo.path, &["rev-parse", "HEAD"]);
        ns(&repo, &["workspace", "new", "1"]).success();
        assert_eq!(started_at(&repo, "1"), [here.clone(), here]);
    }
}

#[test]
fn a_new_unit_does_not_start_when_the_remote_does_not_answer_and_one_that_has_a_branch_does() {
    let repo = Repo::new();
    git(&repo.path, &["push", "-q", "origin", "main"]);
    ns(&repo, &["workspace", "new", "1"]).success();
    ns(&repo, &["workspace", "remove", "1"]).success();
    git(&repo.path, &["remote", "set-url", "origin", "/nowhere"]);
    let said = said(&ns(&repo, &["workspace", "new", "2"]).failure());
    assert!(said.contains("which could not be fetched"), "{said}");
    assert!(!repo.workspace("2").exists());
    assert!(!repo.branches().contains(&"ns/2".to_string()));
    ns(&repo, &["workspace", "new", "1"]).success();
}

#[test]
fn units_started_at_once_all_start_from_a_base_branch_that_just_moved() {
    let repo = Repo::new();
    for round in 0..4_u32 {
        let tip = commit(&repo, &format!("theirs-{round}"));
        git(&repo.path, &["push", "-q", "origin", "main"]);
        // As when another clone pushed it.
        let before = ["update-ref", "refs/remotes/origin/main", "main~1"];
        git(&repo.path, &before);
        let units: Vec<String> = (1..=8_u32).map(|n| format!("{round}{n}")).collect();
        let units: Vec<&str> = units.iter().map(|u| u.trim_start_matches('0')).collect();
        std::thread::scope(|scope| {
            for &unit in &units {
                scope.spawn(|| ns(&repo, &["workspace", "new", unit]).success());
            }
        });
        for &unit in &units {
            assert_eq!(started_at(&repo, unit), [tip.clone(), tip.clone()]);
        }
    }
}

#[test]
fn a_lock_on_the_base_branchs_ref_is_waited_out_and_named_when_it_stays() {
    let repo = Repo::new();
    git(&repo.path, &["push", "-q", "origin", "main"]);
    let locked = |unit: &str| {
        let tip = commit(&repo, unit);
        git(&repo.path, &["push", "-q", "origin", "main"]);
        let before = ["update-ref", "refs/remotes/origin/main", "main~1"];
        git(&repo.path, &before);
        let lock = repo.path.join(".git/refs/remotes/origin/main.lock");
        std::fs::write(&lock, "").unwrap();
        (tip, lock)
    };
    let (tip, lock) = locked("1");
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(400));
            std::fs::remove_file(&lock).unwrap();
        });
        ns(&repo, &["workspace", "new", "1"]).success();
    });
    assert_eq!(started_at(&repo, "1"), [tip.clone(), tip]);

    let (_, _stays) = locked("2");
    let said = said(&ns(&repo, &["workspace", "new", "2"]).failure());
    assert!(said.contains("left its `.lock` file"), "{said}");
    assert!(!repo.workspace("2").exists());
}

#[test]
fn a_shallow_clone_does_not_count_the_commits_a_unit_is_without() {
    let repo = Repo::new();
    git(&repo.path, &["push", "-q", "origin", "main"]);
    git(&repo.path, &["checkout", "-q", "-b", "mine"]);
    for n in 0..3_u32 {
        commit(&repo, &format!("mine-{n}"));
    }
    git(&repo.path, &["push", "-q", "origin", "mine"]);
    let dir = repo.path.parent().unwrap();
    let url = format!("file://{}", dir.join("origin.git").display());
    git(
        dir,
        &["clone", "-q", "--depth", "1", "-b", "mine", &url, "cut"],
    );
    let ran = Command::cargo_bin("ns")
        .unwrap()
        .args(["workspace", "new", "1"])
        .current_dir(dir.join("cut"))
        .assert()
        .success();
    let said = said(&ran);
    assert!(
        said.contains("without any commits of the main checkout that are"),
        "{said}"
    );
}

#[test]
fn a_bad_unit_id_is_refused() {
    let repo = Repo::new();
    ns(&repo, &["workspace", "new", "Bad Id"]).failure();
}

#[test]
fn a_new_workspace_has_the_skills_a_session_in_it_finds() {
    let repo = Repo::new();
    ns(&repo, &["workspace", "new", "7"]).success();
    let workspace = repo.workspace("7");
    assert!(workspace
        .join(".claude/skills/ns-sdlc-build/SKILL.md")
        .is_file());
    assert_eq!(common::git(&workspace, &["status", "--porcelain"]), "");
}

mod prune {
    use crate::common::{git, script, Repo};
    use crate::run::{
        finished_then, forge_ahead_during_retrospective, forge_mark, grades, lines, run_args,
    };

    fn big_file_put(repo: &Repo) {
        std::fs::write(repo.workspace("5").join(".ns/big"), vec![b'x'; 1_000_000]).unwrap();
    }

    fn prune(repo: &Repo, path: &str, args: &[&str]) -> Vec<serde_json::Value> {
        let mut all = vec!["workspace", "prune"];
        all.extend_from_slice(args);
        let out = run_args(repo, path, &all)
            .success()
            .get_output()
            .stdout
            .clone();
        lines(&out)
            .into_iter()
            .filter(|l| l.get("prune").is_some() || l.get("workspaces").is_some())
            .collect()
    }

    #[test]
    fn a_dry_run_lists_a_merged_units_workspace_and_its_size_and_removes_nothing() {
        let repo = Repo::new();
        let path = finished_then(&repo, "merged");
        big_file_put(&repo);
        let out = prune(&repo, &path, &["--dry-run"]);
        assert_eq!(out.len(), 2, "{out:?}");
        assert_eq!(out[0]["unit"], 5);
        assert_eq!(out[0]["prune"], "would_remove");
        assert_eq!(
            out[0]["path"],
            repo.workspace("5").to_string_lossy().as_ref()
        );
        let bytes = out[0]["bytes"].as_u64().unwrap();
        assert!(bytes >= 1_000_000, "{bytes}");
        assert_eq!(
            out[1],
            serde_json::json!({"workspaces": 1, "bytes": bytes, "dry_run": true})
        );
        assert!(repo.workspace("5").is_dir());
        assert!(repo.branches().contains(&"ns/5".to_string()));
        assert!(grades(&repo).is_empty());
    }

    #[test]
    fn a_merged_units_workspace_is_graded_then_removed_with_its_branch() {
        let repo = Repo::new();
        let path = finished_then(&repo, "merged");
        big_file_put(&repo);
        let out = prune(&repo, &path, &[]);
        assert_eq!(out.len(), 2, "{out:?}");
        assert_eq!(out[0]["unit"], 5);
        assert_eq!(out[0]["prune"], "removed");
        let bytes = out[0]["bytes"].as_u64().unwrap();
        assert!(bytes >= 1_000_000, "{bytes}");
        assert_eq!(
            out[1],
            serde_json::json!({"workspaces": 1, "bytes": bytes, "dry_run": false})
        );
        assert_eq!(grades(&repo).len(), 4);
        assert!(!repo.workspace("5").exists());
        assert!(!repo.branches().contains(&"ns/5".to_string()));
        assert_eq!(
            prune(&repo, &path, &[]),
            [serde_json::json!({"workspaces": 0, "bytes": 0, "dry_run": false})]
        );
    }

    #[test]
    fn the_record_of_a_workspace_whose_directory_is_gone_is_pruned() {
        let repo = Repo::new();
        let path = finished_then(&repo, "opened");
        let gone = repo.path.parent().unwrap().join("gone");
        git(
            &repo.path,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "gone",
                &gone.to_string_lossy(),
            ],
        );
        std::fs::remove_dir_all(&gone).unwrap();
        prune(&repo, &path, &[]);
        let listed = git(&repo.path, &["worktree", "list", "--porcelain"]);
        assert!(!listed.contains("gone"), "{listed}");
    }

    #[test]
    fn an_open_units_workspace_is_left_and_not_listed() {
        let repo = Repo::new();
        let path = finished_then(&repo, "opened");
        assert_eq!(
            prune(&repo, &path, &[]),
            [serde_json::json!({"workspaces": 0, "bytes": 0, "dry_run": false})]
        );
        assert!(repo.workspace("5").is_dir());
        assert!(repo.branches().contains(&"ns/5".to_string()));
    }

    #[test]
    fn a_merged_units_workspace_with_uncommitted_changes_is_reported_and_left() {
        let repo = Repo::new();
        let path = finished_then(&repo, "merged");
        std::fs::write(repo.workspace("5").join("notes.txt"), "mine\n").unwrap();
        for args in [&["--dry-run"][..], &[]] {
            let out = prune(&repo, &path, args);
            assert_eq!(out.len(), 2, "{out:?}");
            assert_eq!(out[0]["unit"], 5);
            assert_eq!(out[0]["prune"], "skipped");
            assert_eq!(out[0]["why"], "uncommitted changes: ?? notes.txt");
            assert_eq!(out[1]["workspaces"], 0);
        }
        assert!(repo.workspace("5").join("notes.txt").is_file());
        assert!(grades(&repo).is_empty());
    }

    #[test]
    fn a_merged_units_workspace_with_commits_not_on_the_forge_is_reported_and_left() {
        let repo = Repo::new();
        let path = finished_then(&repo, "merged");
        let head = git(&repo.workspace("5"), &["rev-parse", "HEAD"]);
        forge_mark(&repo, "pr-head", head.trim());
        git(
            &repo.workspace("5"),
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "later",
            ],
        );
        let out = prune(&repo, &path, &[]);
        assert_eq!(out[0]["prune"], "skipped");
        assert_eq!(
            out[0]["why"],
            format!(
                "commits not on the forge: the workspace is at {}, the change request at {}",
                git(&repo.workspace("5"), &["rev-parse", "HEAD"]).trim(),
                head.trim()
            )
        );
        assert!(repo.workspace("5").is_dir());
        assert!(grades(&repo).is_empty());
    }

    #[test]
    fn a_commit_made_while_the_unit_is_graded_keeps_its_workspace_and_branch() {
        let repo = Repo::new();
        let path = finished_then(&repo, "merged");
        let head = git(&repo.workspace("5"), &["rev-parse", "HEAD"]);
        forge_mark(&repo, "pr-head", head.trim());
        script(
            &repo.path.parent().unwrap().join("bin"),
            "on-retro",
            &format!(
                "git -C '{}' -c user.name=t -c user.email=t@t commit -q --allow-empty -m later",
                repo.workspace("5").display()
            ),
        );
        let out = prune(&repo, &path, &[]);
        let later = git(&repo.workspace("5"), &["rev-parse", "HEAD"]);
        assert_eq!(out[0]["prune"], "skipped", "{out:?}");
        assert_eq!(
            out[0]["why"],
            format!(
                "commits not on the forge: the workspace is at {}, the change request at {}",
                later.trim(),
                head.trim()
            )
        );
        assert_eq!(out[1]["workspaces"], 0);
        assert!(repo.workspace("5").is_dir());
        assert!(repo.branches().contains(&"ns/5".to_string()));
    }

    #[test]
    fn a_workspace_the_forge_moved_the_change_request_past_is_removed() {
        let repo = Repo::new();
        let path = finished_then(&repo, "merged");
        forge_ahead_during_retrospective(&repo);
        let out = prune(&repo, &path, &[]);
        assert_eq!(out[0]["prune"], "removed", "{out:?}");
        assert!(!repo.workspace("5").exists());
        assert!(!repo.branches().contains(&"ns/5".to_string()));
    }

    #[test]
    fn a_change_request_open_again_after_grading_fails_and_keeps_its_workspace() {
        let repo = Repo::new();
        let path = finished_then(&repo, "merged");
        let bin = repo.path.parent().unwrap().join("bin");
        script(
            &bin,
            "on-retro",
            &format!("rm -f '{}'", bin.join("merged").display()),
        );
        let out = run_args(&repo, &path, &["workspace", "prune"]).failure();
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
        assert!(
            stderr.contains("ns: unit 5: the change request is open again"),
            "{stderr}"
        );
        assert!(repo.workspace("5").is_dir());
        assert!(repo.branches().contains(&"ns/5".to_string()));
    }

    #[test]
    fn a_change_request_head_the_forge_does_not_have_fails_and_keeps_its_workspace() {
        let repo = Repo::new();
        let path = finished_then(&repo, "merged");
        forge_mark(&repo, "pr-head", "0123456789abcdef0123456789abcdef01234567");
        let out = run_args(&repo, &path, &["workspace", "prune"]).failure();
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
        assert!(stderr.contains("ns: unit 5: "), "{stderr}");
        assert!(repo.workspace("5").is_dir());
        assert!(repo.branches().contains(&"ns/5".to_string()));
        assert!(grades(&repo).is_empty());
    }

    #[test]
    fn a_forge_error_is_said_and_fails_the_command() {
        let repo = Repo::new();
        let path = finished_then(&repo, "merged");
        forge_mark(&repo, "fails-pr-list", "");
        let out = run_args(&repo, &path, &["workspace", "prune"]).failure();
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
        assert!(stderr.contains("ns: unit 5: "), "{stderr}");
        assert!(repo.workspace("5").is_dir());
    }
}
