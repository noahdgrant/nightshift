use assert_cmd::Command;
use serde_json::{json, Value};

use crate::common::Repo;
use crate::hook::{
    approve, base_files, change_request, checks, checks_aside, decide, decided, elsewhere,
    elsewhere_guards, elsewhere_says, forge_says, guard, hook, layer_set, merges_logged,
    other_change, t3_merge, tool_input, two_people, verdict, Layer, PLAIN,
};
use crate::night::{in_half_a_day, in_minutes};

const NUMBER: &str = "approve 34";
const ELSEWHERE: &str = "approve iof 34";
const IN_A_TERMINAL: &str = "`ns unit approve --change-request 34` in a terminal instead";

/// Texts that hold the phrase and are not it.
const NONE: [&str; 33] = [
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
    "please approve iof 34",
    "approve iof 34 now",
    "approve iof #34",
    "approve iof 034",
    "approve iof\n34",
    "approve  iof 34",
    "approve all 34",
    "approve o/iof/x 34",
    "approve o/ 34",
    "approve /iof 34",
    "approve o/.. 34",
    "approve -iof 34",
    "approve 34 iof",
    "APPROVE iof 34",
    "approve release",
    "approve release 34 now",
    "approve release #34",
    "approve release iof 34",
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

pub fn prompt(repo: &Repo, text: &str) -> Option<String> {
    said(&mut prompt_command(repo, text, None))
}

pub fn approvals(repo: &Repo) -> Option<Value> {
    let text = std::fs::read_to_string(repo.path.join(".git/ns/approvals.json")).ok()?;
    Some(serde_json::from_str(&text).unwrap())
}

pub fn hooked() -> Repo {
    let repo = other_change();
    repo.hooks_commit();
    repo
}

/// The framework installs no hook that starts a session.
pub fn framework_hooked(repo: &Repo) {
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

pub fn tool(repo: &Repo, name: &str, input: &Value, mode: &str) -> Option<(String, String)> {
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
        ELSEWHERE,
        "Approve o/iof 34",
        "approve release 34",
        "Approve release 34\n",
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
    let longer = json!({ "command": "gh pr comment 34 --body '🤖 *Posted by nightshift, an AI agent.* I would approve 34 now'" });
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
            if layer == Layer::Framework {
                framework_hooked(&repo);
            } else {
                repo.hooks_commit();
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

const MERGE_HERE: &str = "gh pr merge 34 --squash --match-head-commit 0123abc";
const MERGE_ELSEWHERE: &str = "gh pr merge 34 --repo o/iof --squash --match-head-commit 0123abc";

fn elsewhere_hooked() -> Repo {
    let repo = hooked();
    elsewhere(&repo);
    repo
}

fn elsewhere_merges() -> Vec<String> {
    vec![
        MERGE_ELSEWHERE.to_string(),
        MERGE_ELSEWHERE.replace("--repo o", "-R github.com/o"),
        MERGE_ELSEWHERE.replace("--repo o", "--repo=O"),
        "gh pr merge https://github.com/o/iof/pull/34 --match-head-commit 0123abc".to_string(),
    ]
}

fn assert_elsewhere(repo: &Repo, expected: &str) {
    for command in elsewhere_merges() {
        let said = verdict(repo, &command);
        assert_eq!(said.as_deref(), Some(expected), "{command}");
    }
    let by_tool = t3_merge(repo, json!({ "repository": "o/iof" }));
    assert_eq!(by_tool.0, expected, "{}", by_tool.1);
}

#[test]
fn a_message_that_names_a_repository_lets_the_session_merge_there_and_nowhere_else() {
    let typed = elsewhere_hooked();
    let by_flag = ["--change-request", "34", "--repository", "iof"];
    let printed = approve(&typed, &by_flag).success();
    let printed: Value = serde_json::from_slice(&printed.get_output().stdout).unwrap();
    assert_eq!(printed["repository"], "o/iof");
    for text in [ELSEWHERE, "Approve o/iof 34", "approve O/iof 34\n"] {
        let repo = elsewhere_hooked();
        assert_elsewhere(&repo, "ask");
        let said = prompt(&repo, text).unwrap();
        for part in [
            "is recorded in",
            r#""repository":"o/iof""#,
            r#""change_request":34"#,
            r#""commit":"0123abc""#,
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }
        assert_eq!(
            approvals(&repo).unwrap()["change_requests"]
                .as_object()
                .unwrap()
                .len(),
            1
        );
        assert_elsewhere(&repo, "allow");
        let logged = merges_logged(&repo);
        assert_eq!(logged.len(), 5);
        for entry in logged {
            assert_eq!(entry["change_request"], "https://github.com/o/iof/pull/34");
            assert_eq!(entry["commit"], "0123abc");
        }
        assert_eq!(verdict(&repo, MERGE_HERE).as_deref(), Some("ask"));
        assert_eq!(t3_merge(&repo, json!({})).0, "ask");
        assert_eq!(t3_merge(&repo, json!({ "repository": null })).0, "ask");
    }
}

#[test]
fn an_approval_elsewhere_holds_for_its_commit_base_and_change_request_alone() {
    let repo = elsewhere_hooked();
    prompt(&repo, ELSEWHERE).unwrap();
    for changed in [
        json!({ "headRefOid": "4567def" }),
        json!({ "baseRefName": "release" }),
        json!({ "url": "https://github.com/o/iof/pull/35" }),
        json!({ "url": "https://github.com/p/iof/pull/34" }),
    ] {
        elsewhere_says(&repo, &changed);
        assert_elsewhere(&repo, "ask");
    }
    elsewhere_says(&repo, &json!({}));
    assert_elsewhere(&repo, "allow");
}

#[test]
fn approvals_of_one_number_in_two_repositories_stand_side_by_side() {
    let repo = elsewhere_hooked();
    let here = || verdict(&repo, MERGE_HERE);
    prompt(&repo, NUMBER).unwrap();
    assert_elsewhere(&repo, "ask");
    prompt(&repo, ELSEWHERE).unwrap();
    assert_elsewhere(&repo, "allow");
    assert_eq!(here().as_deref(), Some("allow"));
    let revoke = ["--revoke", "--change-request", "34"];
    approve(&repo, &[&revoke[..], &["--repository", "O/iof"]].concat()).success();
    assert_elsewhere(&repo, "ask");
    assert_eq!(here().as_deref(), Some("allow"));
    prompt(&repo, ELSEWHERE).unwrap();
    approve(&repo, &revoke).success();
    assert_elsewhere(&repo, "allow");
    assert_eq!(here().as_deref(), Some("ask"));
}

#[test]
fn a_message_that_names_this_repository_gives_what_the_number_alone_gives() {
    let (named, plain) = (hooked(), hooked());
    let said = prompt(&named, "approve r 34").unwrap();
    assert!(said.contains(r#""repository":"o/r""#), "{said}");
    prompt(&plain, NUMBER).unwrap();
    assert_eq!(approvals(&named), approvals(&plain));
}

#[test]
fn an_approval_of_all_covers_no_other_repository() {
    let repo = elsewhere_hooked();
    prompt(&repo, &format!("approve all until {}", in_half_a_day())).unwrap();
    assert_eq!(verdict(&repo, MERGE_HERE).as_deref(), Some("allow"));
    assert_elsewhere(&repo, "ask");
}

#[test]
fn a_merge_elsewhere_names_its_commit_and_passes_its_checks() {
    let repo = elsewhere_hooked();
    prompt(&repo, ELSEWHERE).unwrap();
    let (decision, reason) = decide(&repo, "gh pr merge 34 --repo o/iof").unwrap();
    assert_eq!(decision, "deny");
    assert!(reason.contains("`--repo o/iof`"), "{reason}");
    for command in [
        format!("{MERGE_ELSEWHERE} --admin"),
        format!("{MERGE_ELSEWHERE} --repo o/r"),
    ] {
        assert_eq!(
            verdict(&repo, &command).as_deref(),
            Some("ask"),
            "{command}"
        );
    }
    forge_says(
        &repo,
        "elsewhere/checks.sh",
        &checks(&[("ci", "fail", "FAILURE")]),
    );
    assert_elsewhere(&repo, "deny");
}

#[test]
fn an_approval_of_a_unit_covers_none_of_that_number_elsewhere() {
    let repo = elsewhere_hooked();
    elsewhere_says(&repo, &json!({ "headRefName": "ns/12" }));
    approve(&repo, &["12"]).success();
    assert_elsewhere(&repo, "ask");
}

#[test]
fn what_cannot_be_approved_beforehand_is_not_approved_elsewhere_either() {
    type Change = fn(&Repo);
    let release = json!({ "headRefName": "release-please--main" });
    let cases: [(Change, Value, &str); 11] = [
        (
            |_| (),
            json!({ "headRefName": "ns/12" }),
            "34 of o/iof is unit 12's",
        ),
        (|_| (), json!({ "isCrossRepository": true }), "from a fork"),
        (
            |_| (),
            json!({ "url": "https://github.com/p/iof/pull/34" }),
            "is p/iof now",
        ),
        (
            |repo| elsewhere_guards(repo, PLAIN, "merge: release-please--*"),
            release.clone(),
            "docs/agents/deploy.md of o/iof guards `merge: release-please--*`",
        ),
        (
            |repo| elsewhere_guards(repo, 0o120_000, "merge: x"),
            json!({}),
            "cannot read docs/agents/deploy.md of o/iof",
        ),
        (
            |repo| elsewhere_says_of_page(repo, &json!({ "d0": {} })),
            json!({}),
            "a directory of its path is a link",
        ),
        (
            |repo| elsewhere_says_of_page(repo, &json!({ "d0": null, "d0a0": {} })),
            json!({}),
            "a directory of its path is a link",
        ),
        (
            |repo| elsewhere_guards(repo, PLAIN, "merge: a b"),
            json!({}),
            "`merge: a b` in the guarded commands of docs/agents/deploy.md is not the plain words",
        ),
        (
            |repo| forge_says(repo, "elsewhere/page.json", "{}"),
            json!({}),
            "cannot read docs/agents/deploy.md of o/iof",
        ),
        (
            |repo| forge_says(repo, "elsewhere/base.json", "{}"),
            json!({}),
            "does not have the base branch",
        ),
        (
            |repo| forge_says(repo, "elsewhere/view.json", "not said"),
            json!({}),
            "`ns unit approve --change-request 34 --repository iof` in a terminal",
        ),
    ];
    for (change, says, why) in cases {
        let repo = elsewhere_hooked();
        elsewhere_says(&repo, &says);
        change(&repo);
        let said = prompt(&repo, ELSEWHERE).unwrap();
        assert!(said.contains("approved nothing"), "{why}: {said}");
        assert!(said.contains(why), "{why}: {said}");
        approve(&repo, &["--change-request", "34", "--repository", "iof"]).failure();
        assert_eq!(approvals(&repo), None, "{why}");
    }
    let repo = elsewhere_hooked();
    let base = repo.path.parent().unwrap().join("base.json");
    two_people(&repo);
    let base = std::fs::read_to_string(base).unwrap();
    forge_says(&repo, "elsewhere/base.json", &base);
    let said = prompt(&repo, ELSEWHERE).unwrap();
    assert!(said.contains("Merge it yourself once they have"), "{said}");
    assert_eq!(approvals(&repo), None);
}

#[test]
fn a_merge_that_the_deploy_page_there_guards_by_then_asks_with_an_approval_in_force() {
    for owned in [true, false] {
        let repo = elsewhere_hooked();
        if !owned {
            forge_says(&repo, "elsewhere/base.json", &base_files(&[]));
        }
        prompt(&repo, ELSEWHERE).unwrap();
        elsewhere_guards(&repo, PLAIN, "merge: fix-*");
        assert_elsewhere(&repo, "ask");
        let (_, reason) = decide(&repo, MERGE_ELSEWHERE).unwrap();
        assert!(
            reason.contains("docs/agents/deploy.md of o/iof guards `merge: fix-*`"),
            "{reason}"
        );
        forge_says(&repo, "elsewhere/page.json", "{}");
        assert_elsewhere(&repo, "ask");
        assert!(merges_logged(&repo).is_empty());
    }
}

#[test]
fn the_deploy_page_here_guards_no_merge_elsewhere() {
    for lines in ["merge: *", "Merge: *"] {
        let repo = elsewhere_hooked();
        let manifest = repo.path.join(".nightshift/nightshift.toml");
        let settings = std::fs::read_to_string(&manifest).unwrap();
        guard(&repo, lines);
        std::fs::write(manifest, settings).unwrap();
        prompt(&repo, ELSEWHERE).unwrap();
        assert_elsewhere(&repo, "allow");
        assert_eq!(verdict(&repo, MERGE_HERE).as_deref(), Some("ask"));
    }
}

#[test]
fn an_answer_that_found_nothing_here_names_the_form_with_a_repository() {
    let repo = hooked();
    std::fs::remove_file(repo.path.parent().unwrap().join("view.json")).unwrap();
    let said = prompt(&repo, NUMBER).unwrap();
    assert!(said.contains("approved nothing"), "{said}");
    assert!(said.contains("`approve <repository> 34`"), "{said}");
}

fn elsewhere_says_of_page(repo: &Repo, objects: &Value) {
    let mut found = json!({ "base": { "name": "main" } });
    let fields = found.as_object_mut().unwrap();
    fields.extend(objects.as_object().unwrap().clone());
    let page = json!({ "data": { "repository": found } });
    forge_says(repo, "elsewhere/page.json", &page.to_string());
}

/// Scripts that name another repository, or go into a checkout of it, and may merge in this one.
fn merges_that_may_be_here(repo: &Repo) -> Vec<String> {
    let iof = repo.path.parent().unwrap().join("elsewhere/iof");
    let iof = iof.display();
    vec![
        MERGE_HERE.to_string(),
        format!("cd {iof} && {MERGE_HERE}"),
        format!("(cd {iof} && gh pr view 34); {MERGE_HERE}"),
        format!("(cd {iof}) && {MERGE_HERE}"),
        format!("cd {iof} | cat && {MERGE_HERE}"),
        format!("cd {iof} & {MERGE_HERE}"),
        format!("[ -d x ] && cd {iof}; {MERGE_HERE}"),
        format!("false && cd {iof}; {MERGE_HERE}"),
        format!("cd {iof} && GH_REPO=o/r {MERGE_HERE}"),
        format!("GH_REPO=o/iof {MERGE_HERE}"),
        format!("{MERGE_ELSEWHERE} && {MERGE_HERE}"),
    ]
}

/// Merges that name another repository, beside something that may change where they or another
/// merge.
fn merges_beside_more(repo: &Repo) -> Vec<String> {
    let iof = repo.path.parent().unwrap().join("elsewhere/iof");
    let iof = iof.display();
    let there = MERGE_ELSEWHERE;
    vec![
        format!("bash -c 'cd {iof}'; {MERGE_HERE}"),
        format!("echo --repo o/r | xargs {there}"),
        format!("X=\"$(gh pr merge 34)\" {there}"),
        format!("{there} > \"$(gh pr merge 34)\""),
        format!("{there} > /tmp/$(gh pr merge 34)"),
        format!("GH_HOST=x.y {there}"),
        format!("env GH_HOST=x.y {there}"),
        format!("export GH_HOST=x.y; {there}"),
        format!("GH_REPO=o/r {there}"),
        format!("X=1 {there}"),
        format!("cd {iof} && {there}"),
        format!("(cd {iof}) && {there}"),
        format!("({there})"),
        format!("{{ {there}; }}"),
        format!("{there} &"),
        format!("{there}\ngh pr merge 34"),
        format!("{there} \\\n --repo o/r"),
        format!("{there} && {there}"),
        format!("if true; then {there}; fi"),
        format!("bash -c '{there}'"),
        format!("bash -c '{there} \"$@\"' x --repo o/r"),
        format!("sudo {there}"),
        format!("timeout 9 {there}"),
        format!("gh() {{ command gh \"$@\" --repo o/r; }}; {there}"),
        format!("{there} $X"),
        format!("{there} <(gh pr merge 34)"),
        format!("{there} <<X\n$(gh pr merge 34)\nX"),
        there.replace("o/iof", "\"o/iof\""),
        there.replace("o/iof", "{o/iof,o/r}"),
    ]
}

const GUARDED_HERE: &str = "docs/agents/deploy.md guards `merge: release-please--*`";

#[test]
fn a_merge_that_is_not_known_to_be_elsewhere_is_held_to_the_deploy_page_here() {
    for settings in ["", "[check]\nbefore_merge = false\n"] {
        for approved in [true, false] {
            let repo = elsewhere_hooked();
            forge_says(&repo, "elsewhere/base.json", &base_files(&[]));
            if approved {
                prompt(&repo, ELSEWHERE).unwrap();
            }
            change_request(&repo, "release-please--main", &[]);
            guard(&repo, "merge: release-please--*");
            let manifest = repo.path.join(".nightshift/nightshift.toml");
            std::fs::write(manifest, format!("layer = \"framework\"\n{settings}")).unwrap();
            for command in merges_that_may_be_here(&repo) {
                let (decision, reason) =
                    decide(&repo, &command).unwrap_or_else(|| panic!("{command} runs"));
                assert_eq!(decision, "ask", "{command}: {reason}");
                assert!(reason.contains(GUARDED_HERE), "{command}: {reason}");
            }
            for command in merges_beside_more(&repo) {
                let (decision, reason) =
                    decide(&repo, &command).unwrap_or_else(|| panic!("{command} runs"));
                // With the checks on, some of these are refused before the page is read.
                assert!(
                    (decision == "deny" && settings.is_empty())
                        || (decision == "ask" && reason.contains(GUARDED_HERE)),
                    "{command}: {decision} {reason}"
                );
            }
            for command in elsewhere_merges() {
                assert_eq!(verdict(&repo, &command), None, "{command}");
            }
        }
    }
}

#[test]
fn an_approval_elsewhere_answers_for_no_merge_that_is_not_known_to_be_there() {
    let repo = elsewhere_hooked();
    prompt(&repo, ELSEWHERE).unwrap();
    for command in merges_that_may_be_here(&repo) {
        let said = verdict(&repo, &command);
        assert_eq!(said.as_deref(), Some("ask"), "{command}");
    }
    for command in merges_beside_more(&repo) {
        let said = verdict(&repo, &command).unwrap_or_else(|| panic!("{command} runs"));
        assert_ne!(said, "allow", "{command}");
    }
    assert!(merges_logged(&repo).is_empty());
}

#[test]
fn a_repository_without_a_name_is_asked_about_no_merge_elsewhere_that_nothing_guards() {
    let repo = elsewhere_hooked();
    forge_says(&repo, "nameless", "");
    forge_says(&repo, "elsewhere/base.json", &base_files(&[]));
    assert_eq!(verdict(&repo, MERGE_ELSEWHERE), None);
    elsewhere_guards(&repo, PLAIN, "merge: fix-*");
    assert_eq!(verdict(&repo, MERGE_ELSEWHERE).as_deref(), Some("ask"));
}
