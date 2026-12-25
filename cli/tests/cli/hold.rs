use crate::common::Repo;
use crate::plan::{forge, gh_log, ns, ns_command};

use serde_json::{json, Value};

fn printed(out: &assert_cmd::assert::Assert) -> Vec<Value> {
    String::from_utf8(out.get_output().stdout.clone())
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn stderr(out: &assert_cmd::assert::Assert) -> String {
    String::from_utf8(out.get_output().stderr.clone()).unwrap()
}

#[test]
fn a_ready_unit_is_held_and_the_runner_label_is_swapped_for_wait() {
    let repo = Repo::new();
    forge(&repo, "Spec.", &["status:ready-for-agent", "type:fix"]);
    let out = ns(&repo, &["unit", "hold", "4"]).success();
    assert_eq!(
        printed(&out),
        [json!({"unit": 4, "status": "status:wait", "changed": true})]
    );
    let log = gh_log(&repo);
    assert!(
        log.contains("issue edit 4 --add-label status:wait --remove-label status:ready-for-agent"),
        "{log}"
    );
}

#[test]
fn a_unit_already_held_is_left_as_it_is() {
    let repo = Repo::new();
    forge(&repo, "Spec.", &["status:wait"]);
    let out = ns(&repo, &["unit", "hold", "4"]).success();
    assert_eq!(
        printed(&out),
        [json!({"unit": 4, "status": "status:wait", "changed": false})]
    );
    assert!(!gh_log(&repo).contains("issue edit"));
}

#[test]
fn a_unit_that_is_not_ready_is_refused_and_left_as_it_is() {
    for status in ["status:in-progress", "status:stuck", "status:needs-define"] {
        let repo = Repo::new();
        forge(&repo, "Spec.", &[status]);
        let out = ns(&repo, &["unit", "hold", "4"]).failure();
        let err = stderr(&out);
        assert!(err.contains(&format!("unit 4 has {status}")), "{err}");
        assert!(!gh_log(&repo).contains("issue edit"));
        assert!(printed(&out).is_empty());
    }
}

#[test]
fn a_held_unit_is_released_to_the_runner() {
    let repo = Repo::new();
    forge(&repo, "Spec.", &["status:wait"]);
    let out = ns(&repo, &["unit", "release", "4"]).success();
    assert_eq!(
        printed(&out),
        [json!({"unit": 4, "status": "status:ready-for-agent", "changed": true})]
    );
    let log = gh_log(&repo);
    assert!(
        log.contains("issue edit 4 --add-label status:ready-for-agent --remove-label status:wait"),
        "{log}"
    );
}

#[test]
fn a_unit_already_ready_is_left_as_it_is_by_release() {
    let repo = Repo::new();
    forge(&repo, "Spec.", &["status:ready-for-agent"]);
    let out = ns(&repo, &["unit", "release", "4"]).success();
    assert_eq!(
        printed(&out),
        [json!({"unit": 4, "status": "status:ready-for-agent", "changed": false})]
    );
    assert!(!gh_log(&repo).contains("issue edit"));
}

#[test]
fn a_unit_that_is_not_held_is_refused_by_release() {
    let repo = Repo::new();
    forge(&repo, "Spec.", &["status:stuck"]);
    let out = ns(&repo, &["unit", "release", "4"]).failure();
    assert!(stderr(&out).contains("unit 4 has status:stuck"));
    assert!(!gh_log(&repo).contains("issue edit"));
}

#[test]
fn a_unit_that_cannot_be_read_does_not_stop_the_others() {
    let repo = Repo::new();
    forge(&repo, "Spec.", &["status:ready-for-agent"]);
    // The fake forge knows no unit 5.
    let out = ns(&repo, &["unit", "hold", "5", "4"]).failure();
    assert_eq!(
        printed(&out),
        [json!({"unit": 4, "status": "status:wait", "changed": true})]
    );
    assert!(stderr(&out).contains("1 of 2 units were not changed"));
}

#[test]
fn hold_and_release_need_a_unit() {
    let repo = Repo::new();
    for verb in ["hold", "release"] {
        ns(&repo, &["unit", verb]).code(2);
    }
}

#[test]
fn a_session_ns_started_cannot_approve_hold_or_run_a_unit_and_can_still_read_the_run_log() {
    let repo = Repo::new();
    forge(&repo, "Spec.", &["status:ready-for-agent"]);
    let in_session = |args: &[&str]| ns_command(&repo, args).env("NS_SESSION", "1").assert();
    for args in [
        &["unit", "approve", "--all", "--until", "06:00"][..],
        &["unit", "hold", "4"],
        &["unit", "run", "4", "--merge"],
        &["unit", "new", "fix: a thing", "unit.md"],
    ] {
        let err = stderr(&in_session(args).failure());
        assert!(err.contains("not for a session that ns started"), "{err}");
    }
    assert!(!repo.path.join(".git/ns/approvals.json").exists());
    assert!(!gh_log(&repo).contains("issue edit"));
    in_session(&["event", "list"]).success();
}
