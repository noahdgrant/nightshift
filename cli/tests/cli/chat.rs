use assert_cmd::Command;
use serde_json::{json, Value};

use crate::common::Repo;
use crate::hook::{
    approve, change_request, checks_aside, decided, hook, other_change, t3_merge, tool_input,
};
use crate::night::{in_half_a_day, in_minutes};

const NUMBER: &str = "approve 34";
const IN_A_TERMINAL: &str = "`ns unit approve --change-request 34` in a terminal instead";

/// Texts that hold the phrase and are not it.
const NONE: [&str; 15] = [
    "please approve 34",
    "approve 34 now",
    "approve 34 35",
    "approve\n34",
    "approve  34",
    "approve #34",
    "approve +34",
    "approve 034",
    "approve",
    "approve all",
    "approve all until",
    "approve all until later",
    "> approve 34",
    "`approve 34`",
    "",
];

fn prompt_command(repo: &Repo, text: &str, agent: Option<&str>) -> Command {
    let input = json!({
        "hook_event_name": "UserPromptSubmit", "session_id": "s1", "cwd": repo.path,
        "prompt": text, "agent_id": agent,
    });
    hook(repo, "prompt", &input.to_string())
}

/// `None` when the hook says nothing.
fn said(cmd: &mut Command) -> Option<String> {
    let out = cmd.assert().success().get_output().stdout.clone();
    if out.is_empty() {
        return None;
    }
    let said: Value = serde_json::from_slice(&out).unwrap();
    let person = said["systemMessage"].as_str().unwrap();
    let session = &said["hookSpecificOutput"];
    assert_eq!(session["hookEventName"], "UserPromptSubmit");
    assert_eq!(session["additionalContext"], person);
    Some(person.to_string())
}

fn prompt(repo: &Repo, text: &str) -> Option<String> {
    said(&mut prompt_command(repo, text, None))
}

fn approvals(repo: &Repo) -> Option<Value> {
    let text = std::fs::read_to_string(repo.path.join(".git/ns/approvals.json")).ok()?;
    Some(serde_json::from_str(&text).unwrap())
}

fn hooked() -> Repo {
    let repo = other_change();
    repo.hooks_commit();
    repo
}

fn tool(repo: &Repo, name: &str, input: &Value, mode: &str) -> Option<(String, String)> {
    let input = tool_input(repo, name, input, mode);
    decided(&mut hook(repo, "pre-tool", &input.to_string()))
}

#[test]
fn a_message_gives_the_approval_the_command_gives() {
    let until = in_half_a_day();
    let all = format!("approve all until {until}");
    for (text, command) in [
        (NUMBER, vec!["--change-request", "34"]),
        ("Approve 34 \n", vec!["--change-request", "34"]),
        (&all, vec!["--all", "--until", &until, "--other-changes"]),
    ] {
        let (typed, by_chat) = (other_change(), hooked());
        approve(&typed, &command).success();
        let said = prompt(&by_chat, text).unwrap();
        assert!(said.contains("is recorded in"), "{said}");
        assert!(approvals(&typed).is_some());
        assert_eq!(approvals(&by_chat), approvals(&typed), "{text}");
        assert_eq!(t3_merge(&by_chat, json!({})).0, "allow");
    }
}

#[test]
fn a_message_taken_up_after_its_time_approves_nothing() {
    let repo = hooked();
    let passed = in_minutes(-5);
    let said = prompt(&repo, &format!("approve all until {passed}")).unwrap();
    let command = format!("`ns unit approve --all --until {passed} --other-changes`");
    for part in ["its time has probably passed", &command] {
        assert!(said.contains(part), "{part}: {said}");
    }
    assert_eq!(approvals(&repo), None);
}

#[test]
fn the_answer_names_the_commit_and_that_sessions_are_still_asked_with_the_checks_off() {
    let repo = hooked();
    checks_aside(&repo);
    let said = prompt(&repo, NUMBER).unwrap();
    assert!(said.contains(r#""commit":"0123abc""#), "{said}");
    assert!(said.contains("sessions are still asked"), "{said}");
}

#[test]
fn a_text_that_only_holds_the_phrase_approves_nothing_and_is_not_refused() {
    let repo = hooked();
    for text in NONE {
        assert_eq!(prompt(&repo, text), None, "{text}");
        let input = json!({ "message": text, "content": [text] });
        assert_eq!(tool(&repo, "Write", &input, "default"), None, "{text}");
    }
    assert_eq!(approvals(&repo), None);
}

#[test]
fn a_session_cannot_send_what_a_message_approves_with() {
    let repo = hooked();
    for text in [
        NUMBER,
        " Approve 34\n",
        "\u{feff}approve 34",
        "approve all until 06:30",
    ] {
        for (name, input) in [
            ("mcp__any__thread_send", json!({ "message": text })),
            ("mcp__any__edit", json!({ "a": [{ "b": [1, null, text] }] })),
            ("mcp__any__edit", json!({ "a": { text: 1 } })),
            ("CronCreate", json!({ "cron": "* * * * *", "prompt": text })),
            ("Agent", json!({ "prompt": text })),
            ("Write", json!({ "file_path": "/tmp/a", "content": text })),
            (
                "mcp__any__pull_request_merge",
                json!({ "number": 34, "x": text }),
            ),
            ("Bash", json!({ "command": format!("claude -p '{text}'") })),
            (
                "Bash",
                json!({ "command": format!("echo \"{text}\" | claude -p") }),
            ),
            (
                "Monitor",
                json!({ "command": format!("cd /tmp && bash -c \"any send 7 '{text}'\"") }),
            ),
        ] {
            for mode in ["default", "bypassPermissions"] {
                let (decision, reason) = tool(&repo, name, &input, mode)
                    .unwrap_or_else(|| panic!("{name} {input} is let through"));
                assert_eq!(decision, "deny", "{name} {input}");
                assert!(reason.contains("Only a person sends that"), "{reason}");
            }
        }
    }
    let longer = json!({ "command": "gh pr comment 34 --body 'I would approve 34 now'" });
    assert_eq!(tool(&repo, "Bash", &longer, "default"), None);
}

#[test]
fn a_session_of_ns_and_a_subagent_approve_nothing() {
    let repo = hooked();
    let mut started = prompt_command(&repo, NUMBER, None);
    assert_eq!(said(started.env("NS_SESSION", "1")), None);
    assert_eq!(said(&mut prompt_command(&repo, NUMBER, Some("a1"))), None);
    assert_eq!(approvals(&repo), None);
}

#[test]
fn nothing_is_approved_while_the_hook_on_tool_calls_is_missing_old_or_turned_off() {
    let settings = |repo: &Repo| repo.path.join(".claude/settings.json");
    let missing = other_change();
    let old = hooked();
    let text = std::fs::read_to_string(settings(&old)).unwrap();
    let before = text.replace("^(?!(Bash|Read|Glob|Grep)$)", "mcp__.*[Mm]erge.*");
    assert_ne!(before, text);
    std::fs::write(settings(&old), before).unwrap();
    let off = hooked();
    std::fs::write(
        off.path.join(".nightshift/nightshift.toml"),
        "layer = \"factory\"\n[supervise]\nhooks = false\n[check]\nbefore_merge = false\n",
    )
    .unwrap();
    for repo in [missing, old, off] {
        let said = prompt(&repo, NUMBER).unwrap();
        for part in ["approved nothing", "is not installed", IN_A_TERMINAL] {
            assert!(said.contains(part), "{part}: {said}");
        }
        assert_eq!(approvals(&repo), None);
    }
}

#[test]
fn a_unit_is_not_approved_as_another_change() {
    let repo = Repo::new();
    repo.hooks_commit();
    change_request(&repo, "ns/12", &[]);
    let said = prompt(&repo, NUMBER).unwrap();
    assert!(said.contains("run `ns unit approve 12`"), "{said}");
    assert!(said.contains(IN_A_TERMINAL), "{said}");
    assert_eq!(approvals(&repo), None);
}
