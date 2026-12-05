use crate::common;

use assert_cmd::Command;
use common::Repo;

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
    repo.standards_commit();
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
    repo.standards_commit();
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

#[test]
fn a_bad_unit_id_is_refused() {
    let repo = Repo::new();
    ns(&repo, &["workspace", "new", "Bad Id"]).failure();
}

#[test]
fn a_new_workspace_has_the_skills_a_session_in_it_finds() {
    let repo = Repo::new();
    repo.standards_commit();
    ns(&repo, &["workspace", "new", "7"]).success();
    let workspace = repo.workspace("7");
    assert!(workspace.join(".claude/skills/ns-build/SKILL.md").is_file());
    assert_eq!(common::git(&workspace, &["status", "--porcelain"]), "");
}
