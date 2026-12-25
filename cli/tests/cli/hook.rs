use crate::common::{git, script, Repo};

use assert_cmd::Command;
use serde_json::{json, Value};

/// A `gh` whose `pr view` prints `view.json` beside it, or fails when there is none, and that logs
/// every call.
fn gh(repo: &Repo) -> std::path::PathBuf {
    let tmp = repo.path.parent().unwrap();
    let bin = tmp.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    script(
        &bin,
        "gh",
        &format!(
            "echo \"$@\" >> \"{log}\"\ncase \"$1 $2\" in\n  \"pr view\") if [ -f \"{view}\" ]; then cat \"{view}\"; else echo 'no pull requests found' >&2; exit 1; fi;;\n  \"api --paginate\") cat \"{units}\";;\n  \"pr list\") echo '[]';;\nesac",
            log = tmp.join("gh.log").display(),
            view = tmp.join("view.json").display(),
            units = tmp.join("units.json").display(),
        ),
    );
    bin
}

/// The change request `gh pr view` finds: its head branch and labels.
fn change_request(repo: &Repo, branch: &str, labels: &[&str]) {
    let labels: Vec<_> = labels.iter().map(|l| json!({ "name": l })).collect();
    std::fs::write(
        repo.path.parent().unwrap().join("view.json"),
        json!({ "headRefName": branch, "labels": labels }).to_string(),
    )
    .unwrap();
}

fn gh_log(repo: &Repo) -> String {
    std::fs::read_to_string(repo.path.parent().unwrap().join("gh.log")).unwrap_or_default()
}

fn hook(repo: &Repo, event: &str, input: &str) -> Command {
    let bin = gh(repo);
    let mut cmd = Command::cargo_bin("ns").unwrap();
    cmd.args(["hook", "run", event])
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .env_remove("NS_SESSION")
        .env_remove("GH_TOKEN")
        .env("NS_CONFIG", repo.path.parent().unwrap().join("config.toml"))
        .current_dir(&repo.path)
        .write_stdin(input.to_string());
    cmd
}

/// What `ns hook run pre-tool` prints for a Bash call of `command` run in `repo`: the decision and its
/// reason, or `None` when it lets the command run.
fn decide(repo: &Repo, command: &str) -> Option<(String, String)> {
    let input = json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
        "cwd": repo.path,
    });
    let out = hook(repo, "pre-tool", &input.to_string())
        .assert()
        .success();
    let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    if stdout.trim().is_empty() {
        return None;
    }
    let v: Value = serde_json::from_str(&stdout).unwrap();
    let out = &v["hookSpecificOutput"];
    assert_eq!(out["hookEventName"], "PreToolUse");
    Some((
        out["permissionDecision"].as_str().unwrap().to_string(),
        out["permissionDecisionReason"]
            .as_str()
            .unwrap()
            .to_string(),
    ))
}

fn verdict(repo: &Repo, command: &str) -> Option<String> {
    decide(repo, command).map(|(d, _)| d)
}

#[test]
fn a_push_naming_a_unit_branch_is_refused_with_what_to_run_instead() {
    let repo = Repo::new();
    let (decision, reason) = decide(&repo, "git push origin ns/12").unwrap();
    assert_eq!(decision, "deny");
    assert!(reason.contains("ns unit run <unit>"), "{reason}");
    for command in [
        "git push --force-with-lease origin ns/12",
        "git push origin HEAD:ns/12",
        "git push origin +main:refs/heads/ns/12",
        "cd /tmp && git push -u origin ns/12",
        "git -C . push origin ns/12",
    ] {
        assert_eq!(
            verdict(&repo, command).as_deref(),
            Some("deny"),
            "{command}"
        );
    }
}

#[test]
fn a_push_from_a_unit_branch_with_no_refspec_or_only_head_is_refused() {
    let repo = Repo::new();
    git(&repo.path, &["checkout", "-q", "-b", "ns/12"]);
    for command in [
        "git push",
        "git push origin",
        "git push -f origin",
        "git push origin HEAD",
        "git push origin 2>&1",
        "git push origin 2>&1 | tail",
        "git push >/dev/null 2>&1",
        "git push origin > out.log",
        "git push origin &>/dev/null",
    ] {
        assert_eq!(
            verdict(&repo, command).as_deref(),
            Some("deny"),
            "{command}"
        );
    }
    assert_eq!(verdict(&repo, "git push origin HEAD:main"), None);
}

#[test]
fn a_push_of_another_branch_or_text_that_mentions_a_unit_branch_runs() {
    let repo = Repo::new();
    for command in [
        "git push",
        "git push origin main",
        "git push origin HEAD",
        "git commit -m 'do not git push origin ns/12'",
        "echo \"git push origin ns/12\"",
        "git log ns/12 && git push origin main",
        "ls",
    ] {
        assert_eq!(verdict(&repo, command), None, "{command}");
    }
}

#[test]
fn closing_a_unit_change_request_is_refused() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &[]);
    let (decision, reason) = decide(&repo, "gh pr close 34 --comment 'redo'").unwrap();
    assert_eq!(decision, "deny");
    assert!(reason.contains("ns unit run <unit> --fresh"), "{reason}");
    assert!(gh_log(&repo).contains("pr view 34 --json headRefName,labels"));
}

#[test]
fn closing_another_change_request_runs() {
    let repo = Repo::new();
    change_request(&repo, "fix-typo", &[]);
    assert_eq!(verdict(&repo, "gh pr close 34"), None);
}

#[test]
fn a_change_request_the_forge_cannot_find_is_left_to_the_forge() {
    let repo = Repo::new();
    assert_eq!(verdict(&repo, "gh pr close 34"), None);
    assert_eq!(verdict(&repo, "gh pr merge 34"), None);
}

#[test]
fn merging_a_change_request_held_for_a_person_asks_first() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    let (decision, reason) = decide(&repo, "gh pr merge --squash 34").unwrap();
    assert_eq!(decision, "ask");
    assert!(reason.contains("needs-human-merge"), "{reason}");
    assert!(gh_log(&repo).contains("pr view 34 --json headRefName,labels"));
}

/// Runs `ns unit approve` with `args` in `repo`.
fn approve(repo: &Repo, args: &[&str]) -> assert_cmd::assert::Assert {
    Command::cargo_bin("ns")
        .unwrap()
        .args(["unit", "approve"])
        .args(args)
        .env("NS_CONFIG", repo.path.parent().unwrap().join("config.toml"))
        .current_dir(&repo.path)
        .assert()
}

/// The run log's entries that say a merge was allowed.
fn merges_logged(repo: &Repo) -> Vec<Value> {
    std::fs::read_to_string(repo.path.join(".git/ns/runs.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|e| e["attention"] == "merge_approved")
        .collect()
}

#[test]
fn an_approved_unit_merge_is_allowed_and_logged_with_the_note() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    approve(&repo, &["12", "--note", "12 is good to merge"]).success();
    let (decision, _) = decide(&repo, "gh pr merge --squash 34").unwrap();
    assert_eq!(decision, "allow");
    let logged = merges_logged(&repo);
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert_eq!(logged[0]["unit"], "12");
    assert_eq!(logged[0]["change_request"], "34");
    assert_eq!(logged[0]["approval"], "unit");
    assert_eq!(logged[0]["note"], "12 is good to merge");
}

#[test]
fn an_approved_merge_chained_with_another_command_is_left_to_the_harness() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    approve(&repo, &["12"]).success();
    assert_eq!(verdict(&repo, "gh pr merge 34 && echo done"), None);
    assert_eq!(merges_logged(&repo), Vec::<Value>::new());
}

#[test]
fn an_approved_merge_with_hidden_code_or_no_command_is_left_to_the_harness() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    approve(&repo, &["12"]).success();
    for script in [
        "gh pr merge 34 \"$(echo x)\"",
        "gh pr merge 34 `echo x`",
        "gh pr merge 34 > f",
        "X=1 gh pr merge 34",
        "> f",
        "FOO=1",
    ] {
        assert_eq!(verdict(&repo, script), None, "{script}");
    }
    assert_eq!(merges_logged(&repo), Vec::<Value>::new());
}

#[test]
fn a_merge_of_a_unit_nobody_approved_still_asks_and_logs_nothing() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    approve(&repo, &["13"]).success();
    assert_eq!(verdict(&repo, "gh pr merge 34").as_deref(), Some("ask"));
    assert_eq!(merges_logged(&repo), Vec::<Value>::new());
}

#[test]
fn a_refused_base_asks_unless_the_unit_was_approved_after_it() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    let refused_at = |at: i64| {
        let event = json!({"unit": "12", "state": "verify", "base_refused": "abc", "at": at});
        std::fs::create_dir_all(repo.path.join(".git/ns")).unwrap();
        std::fs::write(repo.path.join(".git/ns/runs.jsonl"), format!("{event}\n")).unwrap();
    };
    let now = chrono::Local::now().timestamp();
    approve(&repo, &["12"]).success();
    refused_at(now + 3600);
    assert_eq!(verdict(&repo, "gh pr merge 34").as_deref(), Some("ask"));
    refused_at(now - 3600);
    assert_eq!(verdict(&repo, "gh pr merge 34").as_deref(), Some("allow"));
    approve(&repo, &["--revoke", "12"]).success();
    approve(&repo, &["--all", "--until", "06:30"]).success();
    refused_at(now - 3600);
    assert_eq!(verdict(&repo, "gh pr merge 34").as_deref(), Some("ask"));
}

#[test]
fn an_approval_lifts_neither_a_push_nor_a_close() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    approve(&repo, &["12"]).success();
    approve(&repo, &["--all", "--until", "06:30"]).success();
    assert_eq!(
        verdict(&repo, "git push origin ns/12").as_deref(),
        Some("deny")
    );
    assert_eq!(verdict(&repo, "gh pr close 34").as_deref(), Some("deny"));
    assert_eq!(
        verdict(&repo, "gh pr merge 34; git push origin ns/12").as_deref(),
        Some("deny")
    );
}

#[test]
fn all_without_until_is_an_error_and_writes_nothing() {
    let repo = Repo::new();
    approve(&repo, &["--all"]).failure();
    assert!(!repo.path.join(".git/ns/approvals.json").exists());
}

#[test]
fn an_all_approval_allows_until_its_time_and_asks_after() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    approve(&repo, &["--all", "--until", "06:30", "--note", "away"]).success();
    assert_eq!(verdict(&repo, "gh pr merge 34").as_deref(), Some("allow"));
    assert_eq!(merges_logged(&repo)[0]["approval"], "all");
    std::fs::write(
        repo.path.join(".git/ns/approvals.json"),
        json!({ "all": { "until": "2000-01-01T00:00:00+00:00", "note": null } }).to_string(),
    )
    .unwrap();
    assert_eq!(verdict(&repo, "gh pr merge 34").as_deref(), Some("ask"));
}

#[test]
fn a_revoked_approval_asks_again() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    approve(&repo, &["12"]).success();
    approve(&repo, &["--revoke", "12"]).success();
    assert_eq!(verdict(&repo, "gh pr merge 34").as_deref(), Some("ask"));
}

#[test]
fn revoking_all_clears_unit_and_all_approvals() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    approve(&repo, &["12"]).success();
    approve(&repo, &["--all", "--until", "06:30"]).success();
    approve(&repo, &["--revoke", "--all"]).success();
    assert_eq!(verdict(&repo, "gh pr merge 34").as_deref(), Some("ask"));
}

#[test]
fn a_merge_through_the_api_asks_unapproved_and_is_allowed_approved() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    let api = "gh api -X PUT repos/o/r/pulls/34/merge -f merge_method=squash";
    assert_eq!(verdict(&repo, api).as_deref(), Some("ask"));
    approve(&repo, &["12"]).success();
    assert_eq!(verdict(&repo, api).as_deref(), Some("allow"));
    assert_eq!(merges_logged(&repo)[0]["change_request"], "34");
}

#[test]
fn merging_a_change_request_not_held_runs() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["type:feat"]);
    assert_eq!(verdict(&repo, "gh pr merge 34 --squash"), None);
}

#[test]
fn a_refusal_wins_over_a_question_in_one_command() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    assert_eq!(
        verdict(&repo, "gh pr merge 34; git push origin ns/12").as_deref(),
        Some("deny")
    );
}

#[test]
fn a_tool_that_is_not_a_shell_command_is_let_through() {
    let repo = Repo::new();
    let input = json!({ "tool_name": "Read", "tool_input": { "file_path": "/x" } });
    hook(&repo, "pre-tool", &input.to_string())
        .assert()
        .success()
        .stdout("");
}

#[test]
fn in_a_session_ns_started_the_hooks_do_nothing() {
    let repo = Repo::new();
    let input =
        json!({ "tool_name": "Bash", "tool_input": { "command": "git push origin ns/12" } });
    hook(&repo, "pre-tool", &input.to_string())
        .env("NS_SESSION", "1")
        .assert()
        .success()
        .stdout("");
    hook(&repo, "session-start", "{}")
        .env("NS_SESSION", "1")
        .assert()
        .success()
        .stdout("");
    assert_eq!(gh_log(&repo), "");
}

/// The open units `gh` lists, as one page of the issues API.
fn units(repo: &Repo, units: Value) {
    std::fs::write(
        repo.path.parent().unwrap().join("units.json"),
        json!([units]).to_string(),
    )
    .unwrap();
}

fn unit(number: u64, title: &str, label: &str) -> Value {
    json!({
        "number": number,
        "title": title,
        "body": "",
        "labels": [{ "name": label }],
        "author_association": "OWNER",
        "html_url": format!("https://github.com/o/r/issues/{number}"),
    })
}

#[test]
fn a_session_starts_with_the_open_units_and_the_skill_to_load() {
    let repo = Repo::new();
    units(
        &repo,
        json!([
            unit(7, "Add a flag", "status:stuck"),
            unit(9, "Fix the parser", "status:ready-for-agent"),
        ]),
    );
    let out = hook(&repo, "session-start", "{}").assert().success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(
        text.contains("- #7 Add a flag: stuck\n- #9 Fix the parser: ready-for-agent\n"),
        "{text}"
    );
    assert!(text.contains("load the ns-supervise skill"), "{text}");
}

#[test]
fn a_session_still_hears_of_the_skill_when_the_units_cannot_be_read() {
    let repo = Repo::new();
    let out = hook(&repo, "session-start", "{}").assert().success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(text.contains("`ns unit list` failed"), "{text}");
    assert!(text.contains("load the ns-supervise skill"), "{text}");
}

#[test]
fn ns_supervise_tells_a_session_to_record_an_approval_and_not_to_work_round_the_hook() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let skill = std::fs::read_to_string(root.join("skills/ns-supervise/SKILL.md")).unwrap();
    assert!(
        skill.contains("`ns unit approve <unit>... --note"),
        "{skill}"
    );
    assert!(skill.contains("Never work round the hook"), "{skill}");
    let glossary = std::fs::read_to_string(root.join("docs/GLOSSARY.md")).unwrap();
    assert!(glossary.contains("**Approval**"));
    assert!(glossary.contains("`approve`"));
}
