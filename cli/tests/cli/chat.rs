use assert_cmd::Command;
use serde_json::{json, Value};

use crate::common::Repo;
use crate::hook::{
    approve, change_request, checks_aside, decided, forge_says, guard, hook, layer_set,
    other_change, t3_merge, tool_input, two_people, Layer,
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

/// The framework installs no hook that starts a session.
fn framework_hooked(repo: &Repo) {
    layer_set(repo, Layer::Framework);
    repo.hooks_commit();
    let file = repo.path.join(".claude/settings.json");
    let mut settings: Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    settings["hooks"]
        .as_object_mut()
        .unwrap()
        .remove("SessionStart");
    std::fs::write(file, settings.to_string()).unwrap();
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
        let framework = other_change();
        framework_hooked(&framework);
        for by_chat in [by_chat, framework] {
            let said = prompt(&by_chat, text).unwrap();
            assert!(said.contains("is recorded in"), "{said}");
            assert!(approvals(&typed).is_some());
            assert_eq!(approvals(&by_chat), approvals(&typed), "{text}");
            assert_eq!(t3_merge(&by_chat, json!({})).0, "allow");
        }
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
fn the_answer_names_the_commit() {
    let said = prompt(&hooked(), NUMBER).unwrap();
    assert!(said.contains(r#""commit":"0123abc""#), "{said}");
}

#[test]
fn with_the_checks_off_a_message_records_only_what_covers_units() {
    let all = format!("approve all until {}", in_half_a_day());
    let factory = hooked();
    checks_aside(&factory);
    let framework = other_change();
    framework_hooked(&framework);
    guard(&framework, "make ship");
    for (repo, text) in [(&factory, NUMBER), (&framework, NUMBER), (&framework, &all)] {
        let said = prompt(repo, text).unwrap();
        for part in ["approved nothing", "no approval answers for"] {
            assert!(said.contains(part), "{part}: {said}");
        }
        assert!(!said.contains("in a terminal"), "{said}");
        assert_eq!(approvals(repo), None);
    }
    let said = prompt(&factory, &all).unwrap();
    for part in ["is recorded in", "no approval answers for"] {
        assert!(said.contains(part), "{part}: {said}");
    }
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
    let factory = Repo::new();
    factory.hooks_commit();
    let checks_off = Repo::new();
    checks_off.hooks_commit();
    checks_aside(&checks_off);
    let framework = Repo::new();
    framework_hooked(&framework);
    let by_unit = "run `ns unit approve 12`";
    for (repo, advice) in [
        (&factory, by_unit),
        (&checks_off, by_unit),
        (&framework, "needs the factory, so merge it yourself"),
    ] {
        change_request(repo, "ns/12", &[]);
        let said = prompt(repo, NUMBER).unwrap();
        assert!(said.contains("is unit 12's"), "{said}");
        assert!(said.contains(advice), "{said}");
        assert!(!said.contains("in a terminal"), "{said}");
        assert_eq!(
            said.contains("`ns unit approve"),
            advice == by_unit,
            "{said}"
        );
        assert_eq!(approvals(repo), None);
    }
}

#[test]
fn a_change_that_no_approval_answers_for_is_approved_neither_by_a_message_nor_by_the_command() {
    for layer in [Layer::Factory, Layer::Framework] {
        for (guarded, why, who) in [
            (
                true,
                "guards `merge: release-please--*`",
                "Merge it yourself",
            ),
            (
                false,
                "`/src/` in `[merge] two_approvals`",
                "Merge it yourself once they have",
            ),
        ] {
            let repo = other_change();
            match layer {
                Layer::Framework => framework_hooked(&repo),
                _ => repo.hooks_commit(),
            }
            if guarded {
                change_request(&repo, "release-please--main", &[]);
                guard(&repo, "merge: release-please--*");
                layer_set(&repo, layer);
            } else {
                two_people(&repo);
            }
            let typed = approve(&repo, &["--change-request", "34"]).failure();
            let typed = String::from_utf8_lossy(&typed.get_output().stderr).into_owned();
            let said = prompt(&repo, NUMBER).unwrap();
            assert!(said.contains("approved nothing"), "{said}");
            assert!(!said.contains("in a terminal"), "{said}");
            for text in [&typed, &said] {
                assert!(text.contains(why) && text.contains(who), "{text}");
            }
            assert_eq!(approvals(&repo), None);
            assert_eq!(t3_merge(&repo, json!({})).0, "ask");
            let all = format!("approve all until {}", in_half_a_day());
            let said = prompt(&repo, &all).unwrap();
            assert!(said.contains("is recorded in"), "{said}");
            assert!(
                said.contains("none whose merge the deploy page guards or that two people"),
                "{said}"
            );
        }
    }
}

#[test]
fn what_the_forge_does_not_say_refuses_an_approval_only_where_the_approval_needs_it() {
    let repo = hooked();
    forge_says(&repo, "base.json", "not said");
    assert!(prompt(&repo, NUMBER).unwrap().contains("is recorded in"));
    let repo = hooked();
    forge_says(&repo, "view.json", "not said");
    let said = prompt(&repo, NUMBER).unwrap();
    assert!(said.contains("approved nothing"), "{said}");
    assert!(said.contains(IN_A_TERMINAL), "{said}");
    assert_eq!(approvals(&repo), None);
}
