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
