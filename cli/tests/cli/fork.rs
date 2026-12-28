//! A change request from a fork whose branch has the name of a unit's. Anyone can open one, and the
//! forge lists it with the unit's own.

use crate::common::Repo;
use crate::run::{
    codeowners_set, forge_mark, gh_log, run, run_log, run_with, stuck_in, tools, DefectAndFix,
    Fakes, MergedBy,
};

/// A forge that lists a fork's change request 30 in `state` before those of unit 5.
fn fork(repo: &Repo, state: &str) {
    forge_mark(repo, "fork", &format!("ns/5 {state}\n"));
}

/// `ns` asked for nothing of the fork's change request.
fn assert_fork_left_alone(repo: &Repo) {
    let log = gh_log(repo);
    let named = log.split([' ', '\n', '/', '=']).any(|word| word == "30");
    assert!(!named, "{log}");
}

#[test]
fn ship_opens_the_units_own_change_request_beside_an_open_one_of_a_fork() {
    let repo = Repo::new();
    codeowners_set(&repo, "/.github/ @owner\n");
    let path = tools(&repo, &Fakes::passing());
    fork(&repo, "OPEN");
    run_with(&repo, &path, &["--merge"]).success();
    assert_fork_left_alone(&repo);
    let log = gh_log(&repo);
    assert_eq!(log.matches("pr create --head ns/5").count(), 1, "{log}");
    assert_eq!(log.matches("pr merge 9 --squash").count(), 1, "{log}");
    assert!(!repo.workspace("5").exists());
}

#[test]
fn a_unit_that_waits_for_its_merge_still_waits_whatever_became_of_one_of_a_fork() {
    for state in ["OPEN", "CLOSED", "MERGED"] {
        let repo = Repo::new();
        let path = tools(&repo, &Fakes::passing());
        run(&repo, &path).success();
        fork(&repo, state);
        let moves = run_log(&repo).iter().filter(|e| !e["to"].is_null()).count();
        let out = run(&repo, &path).success().get_output().stdout.clone();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("https://forge.example/9"), "{state}: {out}");
        let after = run_log(&repo).iter().filter(|e| !e["to"].is_null()).count();
        assert_eq!(after, moves, "{state}");
        assert!(repo.workspace("5").exists(), "{state}");
        assert_fork_left_alone(&repo);

        // Its own merge ends it as ever.
        forge_mark(&repo, "merged", "");
        run(&repo, &path).success();
        assert!(!repo.workspace("5").exists(), "{state}");
    }
}

#[test]
fn a_stuck_unit_resumes_where_it_is_stuck_whatever_became_of_one_of_a_fork() {
    for state in ["OPEN", "CLOSED", "MERGED"] {
        let repo = Repo::new();
        let path = stuck_in(&repo, "review");
        fork(&repo, state);
        run(&repo, &path).success();
        let log = run_log(&repo);
        assert!(log.iter().all(|e| e.get("took_over").is_none()), "{state}");
        let resumed = log
            .iter()
            .find(|e| e["from"] == "stuck")
            .unwrap_or_else(|| panic!("{state}: {log:?}"));
        assert_eq!(resumed["to"], "build", "{state}");
        assert_fork_left_alone(&repo);
    }
}

#[test]
fn a_change_request_a_person_opened_from_the_units_branch_is_taken_over_beside_one_of_a_fork() {
    let repo = Repo::new();
    codeowners_set(&repo, "/.github/ @owner\n");
    let path = stuck_in(&repo, "review");
    forge_mark(&repo, "opened", "");
    fork(&repo, "OPEN");
    run_with(&repo, &path, &["--merge"]).success();
    assert!(run_log(&repo).iter().any(|e| e["took_over"] == 9));
    assert!(gh_log(&repo).contains("pr merge 9 --squash"));
    assert_fork_left_alone(&repo);
}

#[test]
fn a_defect_that_came_in_from_a_fork_is_not_of_the_unit_its_branch_is_named_for() {
    // The description says which unit the change closed, or nothing does.
    for (body, unit) in [("Closes #5", Some("5")), ("Words.", None)] {
        let units = DefectAndFix::introduced(&Fakes::passing(), "", MergedBy::Ns);
        units.as_an_older_ns_left_it();
        let pulls = serde_json::json!([{
            "number": 30, "merged_at": "2026-11-06T12:00:00Z", "body": body,
            "head": {"ref": "ns/7", "repo": {"full_name": "o/fork"}},
            "base": {"ref": "main", "repo": {"full_name": "o/r"}},
        }]);
        forge_mark(&units.repo, "commit-pulls", &pulls.to_string());
        assert_eq!(units.fixed()["introduced_in"].as_str(), unit, "{body}");
    }
}
