//! The whole message `approve release <number>` lets a session make one merge that the deploy page
//! guards.

use serde_json::{json, Value};

use crate::chat::{approvals, framework_hooked, hooked, prompt, tool};
use crate::common::Repo;
use crate::hook::{
    approve, change_request, checks, checks_aside, decided, forge_says, guard, hook, merges_logged,
    other_change, owners, two_people, PLAIN,
};

const RELEASE: &str = "approve release 34";
const BRANCH: &str = "release-please--branches--main";
const LINE: &str = "merge: release-please--*";
const MERGE: &str = "gh pr merge 34 --squash --match-head-commit 0123abc";
const MODES: [&str; 2] = ["default", "bypassPermissions"];

fn page_says(repo: &Repo, mode: u32, page: &str) {
    let says = json!({ "data": { "repository": {
        "base": { "name": "main" },
        "d0": { "entries": [{ "name": "deploy.md", "mode": mode }] },
        "f0": { "text": page, "isTruncated": false },
    } } });
    forge_says(repo, "page.json", &says.to_string());
}

fn page(approvable: &str) -> String {
    format!("# Deploy\n\n```guarded\n{LINE}\ngh release create\n```\n\n```approvable\n{approvable}\n```\n")
}

/// A release whose merge the deploy page guards, here and on the base branch, where the page also
/// lets a person approve it in the chat. Its file has an owner too.
fn release() -> Repo {
    release_in(hooked())
}

fn release_in(repo: Repo) -> Repo {
    change_request(&repo, BRANCH, &[]);
    owners(&repo, "/src/ @me\n");
    let manifest = repo.path.join(".nightshift/nightshift.toml");
    let settings = std::fs::read_to_string(&manifest).unwrap();
    guard(&repo, &format!("{LINE}\ngh release create"));
    std::fs::write(manifest, settings).unwrap();
    page_says(&repo, PLAIN, &page(LINE));
    repo
}

fn approved() -> Repo {
    let repo = release();
    let said = prompt(&repo, RELEASE).unwrap();
    assert!(said.contains("is recorded in"), "{said}");
    repo
}

fn run(repo: &Repo, command: &str, mode: &str) -> (String, String) {
    tool(repo, "Bash", &json!({ "command": command }), mode)
        .unwrap_or_else(|| panic!("{command} is let through with nothing said"))
}

fn merge_by_tool(repo: &Repo, other: &Value, mode: &str) -> (String, String) {
    let mut input = json!({ "number": 34, "repository": "o/r", "expectedHeadSha": "0123abc" });
    let fields = input.as_object_mut().unwrap();
    fields.extend(other.as_object().unwrap().clone());
    tool(repo, "mcp__t3-code__pull_request_merge", &input, mode).unwrap()
}

fn assert_held(repo: &Repo) {
    for (mode, expected) in MODES.iter().zip(["ask", "deny"]) {
        for (decision, reason) in [
            run(repo, MERGE, mode),
            merge_by_tool(repo, &json!({}), mode),
        ] {
            assert_eq!(decision, expected, "{mode}: {reason}");
        }
    }
    assert!(merges_logged(repo).is_empty());
}

#[test]
fn the_message_lets_the_session_make_the_guarded_merge_in_every_mode_and_it_is_logged() {
    let framework = || {
        let repo = other_change();
        framework_hooked(&repo);
        repo
    };
    for start in [&hooked as &dyn Fn() -> Repo, &framework] {
        for owned in ["/src/ @me\n", "/docs/ @me\n"] {
            let repo = release_in(start());
            owners(&repo, owned);
            assert_held(&repo);
            let said = prompt(&repo, RELEASE).unwrap();
            for part in [
                "is recorded in",
                r#""commit":"0123abc""#,
                r#""approved":"release""#,
            ] {
                assert!(said.contains(part), "{part}: {said}");
            }
            for mode in MODES {
                assert_eq!(run(&repo, MERGE, mode).0, "allow", "{mode}");
                assert_eq!(merge_by_tool(&repo, &json!({}), mode).0, "allow", "{mode}");
            }
            let logged = merges_logged(&repo);
            assert_eq!(logged.len(), 4);
            for entry in logged {
                assert_eq!(entry["approval"], "release");
                assert_eq!(entry["commit"], "0123abc");
            }
        }
    }
}

#[test]
fn the_command_gives_and_takes_back_the_same_approval() {
    let (typed, by_chat) = (release(), approved());
    approve(&typed, &["--change-request", "34", "--release"]).success();
    assert!(approvals(&typed).is_some());
    assert_eq!(approvals(&typed), approvals(&by_chat));
    assert_eq!(run(&typed, MERGE, "default").0, "allow");
    approve(&by_chat, &["--revoke", "--change-request", "34"]).success();
    assert_held(&by_chat);
    for args in [
        vec!["--release"],
        vec!["--release", "--change-request", "34", "--repository", "iof"],
        vec!["--release", "--change-request", "34", "--revoke"],
        vec!["--release", "--all", "--until", "06:30"],
    ] {
        approve(&release(), &args).failure();
    }
}

#[test]
fn no_other_approval_releases_anything() {
    let repo = release();
    let said = prompt(&repo, "approve 34").unwrap();
    for part in ["approved nothing", "`approve release 34`"] {
        assert!(said.contains(part), "{part}: {said}");
    }
    prompt(
        &repo,
        &format!("approve all until {}", crate::night::in_half_a_day()),
    )
    .unwrap();
    assert_held(&repo);
}

#[test]
fn it_holds_for_its_commit_base_and_change_request_alone() {
    for other in [
        json!({ "headRefOid": "4567def" }),
        json!({ "baseRefName": "next" }),
        json!({ "url": "https://github.com/o/r/pull/35" }),
    ] {
        let repo = approved();
        let mut seen = json!({
            "headRefOid": "0123abc", "baseRefName": "main", "changedFiles": 1,
            "url": "https://github.com/o/r/pull/34", "headRefName": BRANCH, "labels": [],
            "isCrossRepository": false,
        });
        let fields = seen.as_object_mut().unwrap();
        fields.extend(other.as_object().unwrap().clone());
        forge_says(&repo, "view.json", &seen.to_string());
        assert_held(&repo);
    }
}

#[test]
fn only_the_page_of_the_base_branch_turns_it_on_and_for_the_branches_it_names() {
    let off = [
        (PLAIN, format!("```guarded\n{LINE}\n```\n"), "does not let"),
        (PLAIN, page("merge: hotfix/*"), "does not let"),
        (PLAIN, page(""), "does not let"),
        (PLAIN, page("release-please--*"), "`release-please--*`"),
        (PLAIN, page(LINE) + "```approvable\n```\n", "more than one"),
        (0o120_000, page(LINE), "not a plain file"),
    ];
    for (mode, says, why) in off {
        let repo = release();
        let here = repo.path.join("docs/agents/deploy.md");
        std::fs::write(here, page(LINE)).unwrap();
        page_says(&repo, mode, &says);
        let said = prompt(&repo, RELEASE).unwrap();
        for part in ["approved nothing", why] {
            assert!(said.contains(part), "{part}: {said}");
        }
        assert_eq!(approvals(&repo), None);
        // Nor when the page took it back after the approval.
        let repo = approved();
        page_says(&repo, mode, &says);
        assert_held(&repo);
    }
}

#[test]
fn it_passes_no_unfinished_or_failed_check() {
    for bucket in [("ci", "pending", "QUEUED"), ("ci", "fail", "FAILURE")] {
        let repo = approved();
        forge_says(&repo, "checks.sh", &checks(&[bucket]));
        for mode in MODES {
            let (decision, reason) = run(&repo, MERGE, mode);
            assert_eq!(decision, "deny");
            assert!(reason.contains("Not every check"), "{reason}");
        }
    }
    let repo = approved();
    checks_aside(&repo);
    assert_held(&repo);
    let said = prompt(&repo, RELEASE).unwrap();
    assert!(said.contains("nothing looks at their checks"), "{said}");
}

#[test]
fn a_merge_that_is_not_read_whole_or_does_more_is_not_let_through() {
    let repo = approved();
    for command in [
        format!("{MERGE} --admin"),
        format!("{MERGE} --auto"),
        format!("{MERGE} && gh release create v1"),
        format!("{MERGE}; echo done"),
        format!("bash -c '{MERGE}'"),
        format!("GH_REPO=o/x {MERGE}"),
        "gh release create v1".to_string(),
        "gh pr merge 34 --squash --match-head-commit 4567def".to_string(),
    ] {
        let (decision, reason) = run(&repo, &command, "default");
        assert_eq!(decision, "ask", "{command}");
        let form = reason.contains(&format!("only written as `{MERGE}`"));
        let told = !command.starts_with("gh release") && !command.starts_with("GH_REPO");
        assert_eq!(form, told, "{command}: {reason}");
        assert_eq!(
            run(&repo, &command, "bypassPermissions").0,
            "deny",
            "{command}"
        );
    }
    let auto = json!({ "auto": true });
    assert_eq!(merge_by_tool(&repo, &auto, "bypassPermissions").0, "deny");
    assert!(merges_logged(&repo).is_empty());
}

#[test]
fn an_approved_merge_that_lacks_its_commit_or_repository_is_told_what_to_run() {
    let repo = approved();
    let (decision, reason) = run(&repo, "gh pr merge 34 --squash", "default");
    assert_eq!(decision, "deny");
    assert!(reason.contains(MERGE), "{reason}");
    let (decision, reason) = merge_by_tool(&repo, &json!({ "repository": null }), "default");
    assert_eq!(decision, "deny");
    assert!(reason.contains("`repository`: `o/r`"), "{reason}");
}

#[test]
fn what_it_does_not_cover_is_not_approved() {
    let fork = release();
    let seen = json!({
        "headRefOid": "0123abc", "baseRefName": "main", "changedFiles": 1, "labels": [],
        "url": "https://github.com/o/r/pull/34", "headRefName": BRANCH, "isCrossRepository": true,
    });
    forge_says(&fork, "view.json", &seen.to_string());
    let two = release();
    two_people(&two);
    let unit = release();
    change_request(&unit, "ns/12", &[]);
    page_says(&unit, PLAIN, &page("merge: *"));
    for (repo, why) in [
        (fork, "is from a fork"),
        (two, "two_approvals"),
        (unit, "is unit 12's"),
    ] {
        let said = prompt(&repo, RELEASE).unwrap();
        for part in ["approved nothing", why] {
            assert!(said.contains(part), "{part}: {said}");
        }
        assert_eq!(approvals(&repo), None);
    }
}

#[test]
fn two_people_asked_for_after_the_approval_hold_the_merge() {
    let repo = approved();
    two_people(&repo);
    assert_held(&repo);
}

#[test]
fn a_session_that_ns_started_gets_nothing_from_it() {
    let repo = approved();
    let input = json!({
        "hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": repo.path,
        "tool_input": { "command": MERGE },
    });
    let mut started = hook(&repo, "pre-tool", &input.to_string());
    let (decision, reason) = decided(started.env("NS_SESSION", "1")).unwrap();
    assert_eq!(decision, "deny");
    assert!(!reason.contains("approve release"), "{reason}");
}

#[test]
fn a_held_merge_names_the_message_where_the_page_allows_it() {
    let repo = release();
    for mode in MODES {
        for (_, reason) in [
            run(&repo, MERGE, mode),
            merge_by_tool(&repo, &json!({}), mode),
        ] {
            assert!(reason.contains("`approve release 34`"), "{reason}");
        }
    }
    page_says(&repo, PLAIN, &page(""));
    let (_, reason) = run(&repo, MERGE, "default");
    assert!(!reason.contains("approve release"), "{reason}");
}
