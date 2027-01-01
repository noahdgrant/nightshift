use crate::common::{git, script, Repo};
use crate::night::in_half_a_day;

use assert_cmd::Command;
use serde_json::{json, Value};

fn gh(repo: &Repo) -> std::path::PathBuf {
    gh_in(repo.path.parent().unwrap())
}

/// The other repository, `o/iof`: what `gh` says of it is in files of its own in `elsewhere`, and
/// it answers there when the command names that repository or runs in its checkout.
pub fn elsewhere(repo: &Repo) -> std::path::PathBuf {
    let dir = repo.path.parent().unwrap().join("elsewhere");
    gh_in(&dir);
    std::fs::write(dir.join("page.json"), base_files(&[])).unwrap();
    let owners = base_files(&[(".github/CODEOWNERS", PLAIN, "/src/ @me\n")]);
    std::fs::write(dir.join("base.json"), owners).unwrap();
    std::fs::create_dir_all(dir.join("iof")).unwrap();
    elsewhere_says(repo, &json!({}));
    dir
}

pub fn elsewhere_says(repo: &Repo, more: &Value) {
    let mut says = json!({
        "headRefName": "fix-typo", "labels": [], "isCrossRepository": false,
        "url": "https://github.com/o/iof/pull/34",
    });
    let fields = says.as_object_mut().unwrap();
    fields.extend(more.as_object().unwrap().clone());
    forge_says(repo, "elsewhere/view.json", &seen(&says));
}

pub fn elsewhere_guards(repo: &Repo, mode: u32, lines: &str) {
    let page = json!({ "data": { "repository": {
        "base": { "name": "main" },
        "d0": { "entries": [{ "name": "deploy.md", "mode": mode }] },
        "f0": { "text": format!("# Deploy\n\n```guarded\n{lines}\n```\n"), "isTruncated": false },
    } } });
    forge_says(repo, "elsewhere/page.json", &page.to_string());
}

fn gh_in(tmp: &std::path::Path) -> std::path::PathBuf {
    let bin = tmp.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for (file, default) in [
        ("head.json", changed("2026-01-01T00:00:00Z")),
        ("checks.sh", checks(&[("ci", "pass", "SUCCESS")])),
        ("runs.json", "[]".to_string()),
        ("recent.json", "[]".to_string()),
        ("files.json", files(&[("src/a.rs", None)])),
        ("base.json", base_files(&[])),
    ] {
        if !tmp.join(file).exists() {
            std::fs::write(tmp.join(file), default).unwrap();
        }
    }
    script(
        &bin,
        "gh",
        &format!(
            "case \"$* $PWD \" in *\"/iof \"*|*\"name=iof \"*|*\"/iof/\"*) if [ -f \"{there}\" ]; then exec \"{there}\" \"$@\"; fi;; esac\necho \"$@\" >> \"{log}\"\ncase \"$1 $2\" in\n  \"pr view\" | \"pr checks\") if [ ! -f \"{view}\" ] && [ ! -f \"{named}-$3.json\" ]; then echo 'no pull requests found' >&2; exit 1; fi;;\nesac\ncase \"$*\" in\n  \"pr view\"*baseRefName*) ;;\n  *\" graphql \"*deploy.md*) cat \"{page}\"; exit;;\n  *\" graphql \"*) cat \"{base}\"; exit;;\n  *\"/files?per_page\"*) cat \"{files}\"; exit;;\n  \"pr view\"*headRefOid*) cat \"{head}\"; exit;;\nesac\ncase \"$1 $2\" in\n  \"pr checks\") eval \"$(cat \"{checks}\")\";;\n  \"run list\") cat \"{runs}\";;\n  \"workflow list\") echo '[]';;\n  \"pr view\") if [ -f \"{named}-$3.json\" ]; then cat \"{named}-$3.json\"; elif [ -f \"{view}\" ]; then cat \"{view}\"; else echo 'no pull requests found' >&2; exit 1; fi;;\n  \"api --paginate\") cat \"{units}\";;\n  \"pr list\") case \"$*\" in *\"--limit 10 \"*) cat \"{recent}\";; *) echo '[]';; esac;;\n  \"api repos/{{owner}}/{{repo}}\") [ ! -f \"{nameless}\" ] && echo '{{\"html_url\":\"https://github.com/o/r\"}}';;\nesac",
            there = tmp.join("elsewhere/bin/gh").display(),
            page = tmp.join("page.json").display(),
            nameless = tmp.join("nameless").display(),
            log = tmp.join("gh.log").display(),
            view = tmp.join("view.json").display(),
            head = tmp.join("head.json").display(),
            checks = tmp.join("checks.sh").display(),
            runs = tmp.join("runs.json").display(),
            recent = tmp.join("recent.json").display(),
            base = tmp.join("base.json").display(),
            files = tmp.join("files.json").display(),
            named = tmp.join("view").display(),
            units = tmp.join("units.json").display(),
        ),
    );
    bin
}

fn changed(at: &str) -> String {
    json!({
        "headRefOid": "0123abc",
        "updatedAt": at,
        "url": "https://github.com/o/r/pull/34",
        "files": [{ "path": "src/a.rs" }],
    })
    .to_string()
}

pub fn checks(checks: &[(&str, &str, &str)]) -> String {
    let checks: Vec<_> = checks
        .iter()
        .map(|(name, bucket, state)| {
            json!({ "name": name, "bucket": bucket, "state": state,
                "link": format!("https://github.com/o/r/actions/runs/{}/job/1", name.len()) })
        })
        .collect();
    format!("echo '{}'", json!(checks))
}

pub fn forge_says(repo: &Repo, file: &str, text: &str) {
    std::fs::write(repo.path.parent().unwrap().join(file), text).unwrap();
}

pub fn change_request(repo: &Repo, branch: &str, labels: &[&str]) {
    let labels: Vec<_> = labels.iter().map(|l| json!({ "name": l })).collect();
    view(
        repo,
        &json!({ "headRefName": branch, "labels": labels, "isCrossRepository": false }),
    );
}

fn view(repo: &Repo, says: &Value) {
    forge_says(repo, "view.json", &seen(says));
}

fn seen(says: &Value) -> String {
    let mut seen = json!({
        "headRefOid": "0123abc",
        "baseRefName": "main",
        "changedFiles": 1,
        "url": "https://github.com/o/r/pull/34",
    });
    let all = seen.as_object_mut().unwrap();
    all.extend(says.as_object().unwrap().clone());
    seen.to_string()
}

fn files(files: &[(&str, Option<&str>)]) -> String {
    let files: Vec<_> = files
        .iter()
        .map(|(name, before)| json!({ "filename": name, "previous_filename": before }))
        .collect();
    json!([files]).to_string()
}

pub fn base_files(files: &[(&str, u32, &str)]) -> String {
    let mut base = json!({ "base": { "name": "main" } });
    let asked = [
        ".github/CODEOWNERS",
        "CODEOWNERS",
        "docs/CODEOWNERS",
        ".nightshift/nightshift.toml",
    ];
    for (i, path) in asked.iter().enumerate() {
        if let Some((_, mode, text)) = files.iter().find(|(name, ..)| name == path) {
            let name = path.rsplit('/').next();
            base[format!("d{i}")] = json!({ "entries": [{ "name": name, "mode": mode }] });
            base[format!("f{i}")] = json!({ "text": text, "isTruncated": false });
        }
    }
    json!({ "data": { "repository": base } }).to_string()
}

pub const PLAIN: u32 = 0o100_644;

pub fn two_people(repo: &Repo) {
    let two = "[merge]\ntwo_approvals = [\"/src/\"]\n";
    let base = base_files(&[(".nightshift/nightshift.toml", PLAIN, two)]);
    forge_says(repo, "base.json", &base);
}

pub fn owners(repo: &Repo, text: &str) {
    let file = base_files(&[(".github/CODEOWNERS", PLAIN, text)]);
    forge_says(repo, "base.json", &file);
}

fn shipped(repo: &Repo, unit: &str, commit: &str, holds: &[&str]) {
    let dir = repo.path.join(".git/ns");
    std::fs::create_dir_all(&dir).unwrap();
    let pushed = json!({ "unit": unit, "state": "ship", "pushed": commit });
    let held = json!({ "unit": unit, "state": "ship", "holds": holds });
    std::fs::write(dir.join("runs.jsonl"), format!("{pushed}\n{held}\n")).unwrap();
}

fn change_request_named(repo: &Repo, name: &str, branch: &str, labels: &[&str]) {
    let labels: Vec<_> = labels.iter().map(|l| json!({ "name": l })).collect();
    std::fs::write(
        repo.path
            .parent()
            .unwrap()
            .join(format!("view-{name}.json")),
        seen(&json!({ "headRefName": branch, "labels": labels, "isCrossRepository": false })),
    )
    .unwrap();
}

const CHECKS_ASIDE: &str = "[check]\nbefore_merge = false\n";

pub fn checks_aside(repo: &Repo) {
    let file = repo.path.join(".nightshift/nightshift.toml");
    std::fs::write(file, format!("layer = \"factory\"\n{CHECKS_ASIDE}")).unwrap();
}

fn gh_log(repo: &Repo) -> String {
    std::fs::read_to_string(repo.path.parent().unwrap().join("gh.log")).unwrap_or_default()
}

pub fn hook(repo: &Repo, event: &str, input: &str) -> Command {
    let bin = gh(repo);
    let mut cmd = Command::cargo_bin("ns").unwrap();
    cmd.args(["hook", "run", event])
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .env_remove("NS_SESSION")
        .env_remove("GH_TOKEN")
        .env_remove("GH_REPO")
        .env("NS_CONFIG", repo.path.parent().unwrap().join("config.toml"))
        .current_dir(&repo.path)
        .write_stdin(input.to_string());
    cmd
}

/// `None` when the hook lets the command run.
pub fn decide(repo: &Repo, command: &str) -> Option<(String, String)> {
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

pub fn verdict(repo: &Repo, command: &str) -> Option<String> {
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
fn a_push_to_a_unit_branch_in_a_loop_a_condition_or_a_group_is_refused() {
    let repo = Repo::new();
    for script in inside("git push origin ns/12") {
        assert_eq!(verdict(&repo, &script).as_deref(), Some("deny"), "{script}");
    }
    for script in inside("git push origin fix-typo") {
        assert_eq!(verdict(&repo, &script), None, "{script}");
    }
}

#[test]
fn an_option_that_may_take_help_as_its_value_leaves_a_merge_or_a_close() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    for (command, expected) in [
        ("gh pr close 34 --comment --help", "deny"),
        ("gh pr merge 34 -sb --help", "ask"),
    ] {
        assert_eq!(
            verdict(&repo, command).as_deref(),
            Some(expected),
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
    assert!(gh_log(&repo).contains("pr view 34 --json headRefName,labels,isCrossRepository"));
}

#[test]
fn closing_another_change_request_runs() {
    let repo = Repo::new();
    change_request(&repo, "fix-typo", &[]);
    assert_eq!(verdict(&repo, "gh pr close 34"), None);
}

#[test]
fn a_close_of_a_change_request_the_forge_cannot_find_is_left_to_the_forge() {
    let repo = Repo::new();
    assert_eq!(verdict(&repo, "gh pr close 34"), None);
}

#[test]
fn merging_a_change_request_held_for_a_person_asks_first() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    let (decision, reason) = decide(&repo, "gh pr merge --squash 34").unwrap();
    assert_eq!(decision, "ask");
    assert!(reason.contains("needs-human-merge"), "{reason}");
    assert!(gh_log(&repo).contains("pr view 34 --json headRefName,labels,isCrossRepository"));
}

pub fn approve(repo: &Repo, args: &[&str]) -> assert_cmd::assert::Assert {
    let path = format!("{}:{}", gh(repo).display(), std::env::var("PATH").unwrap());
    Command::cargo_bin("ns")
        .unwrap()
        .args(["unit", "approve"])
        .args(args)
        .env("PATH", path)
        .env_remove("NS_SESSION")
        .env_remove("GH_TOKEN")
        .env_remove("GH_REPO")
        .env("NS_CONFIG", repo.path.parent().unwrap().join("config.toml"))
        .current_dir(&repo.path)
        .assert()
}

pub fn merges_logged(repo: &Repo) -> Vec<Value> {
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
fn a_change_request_of_a_fork_is_not_the_units_whose_branch_name_it_has() {
    for of_fork in [json!(true), Value::Null] {
        for approval in [&["12"][..], &["--all", "--until", &in_half_a_day()]] {
            let repo = Repo::new();
            let held = json!([{ "name": "needs-human-merge" }]);
            view(
                &repo,
                &json!({ "headRefName": "ns/12", "labels": held, "isCrossRepository": of_fork }),
            );
            approve(&repo, approval).success();
            for merge in ["gh pr merge 34 --squash", "gh pr merge"] {
                assert_eq!(verdict(&repo, merge).as_deref(), Some("ask"), "{of_fork}");
            }
            assert!(merges_logged(&repo).is_empty());
            assert_eq!(verdict(&repo, "gh pr close 34"), None, "{of_fork}");
        }
    }
}

#[test]
fn an_approval_covers_a_merge_only_in_a_form_that_is_read_whole() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    approve(&repo, &["12"]).success();
    for command in [
        "gh pr merge",
        "gh pr merge 34",
        "gh pr merge --squash 34 --delete-branch",
        "gh pr merge 34 -s -d --match-head-commit 0123abc",
        "gh pr merge https://github.com/o/r/pull/34 --squash",
        "gh pr merge https://github.com/O/R/pull/34",
    ] {
        assert_eq!(
            verdict(&repo, command).as_deref(),
            Some("allow"),
            "{command}"
        );
    }
    let allowed = merges_logged(&repo).len();
    for command in [
        "gh pr merge 34 -R other/repo",
        "gh pr merge 34 --repo=other/repo",
        "gh -R other/repo pr merge 34",
        "gh pr merge https://github.com/other/repo/pull/34",
        "gh pr merge https://example.com/o/r/pull/34",
        "gh api -X PUT repos/other/repo/pulls/34/merge",
        "gh pr merge -sb 34 35",
        "gh pr merge 34 35",
        "gh pr merge 34 \"$(echo x)\"",
        "gh pr merge 34 `echo x`",
        "gh pr merge --match-head-commit * 34",
        "gh pr merge 34 --squash --new-flag",
        "gh pr merge ns/12",
        "gh pr merge https://github.com/o/r/pull/34/files",
        "gh api -X PUT repos/o/r/pulls/34/merge",
        "./gh pr merge 34",
    ] {
        assert_eq!(verdict(&repo, command).as_deref(), Some("ask"), "{command}");
    }
    assert_eq!(merges_logged(&repo).len(), allowed);
}

#[test]
fn an_approval_covers_no_merge_when_the_environment_names_a_repository() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    approve(&repo, &["12"]).success();
    let input = json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": "gh pr merge 34" },
        "cwd": repo.path,
    });
    let out = hook(&repo, "pre-tool", &input.to_string())
        .env("GH_REPO", "other/repo")
        .assert()
        .success();
    let out = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(out.contains(r#""permissionDecision":"ask""#), "{out}");
    assert!(merges_logged(&repo).is_empty());
}

#[test]
fn a_close_that_is_not_read_whole_is_asked() {
    let repo = Repo::new();
    change_request(&repo, "fix-typo", &[]);
    for command in [
        "gh pr close 34 --comment '🤖 *Posted by nightshift, an AI agent.* Not now.' -d",
        "gh pr close fix-typo",
        "gh pr close 34 && gh pr close 35",
        "gh pr close https://github.com/other/repo/pull/34",
    ] {
        assert_eq!(verdict(&repo, command), None, "{command}");
    }
    let unread = [
        "gh pr close -dc '🤖 *Posted by nightshift, an AI agent.* 35' 34",
        "gh pr close 35 34",
        "gh pr close 34 -R other/repo",
        "N=34; gh pr close $N",
        "GH_REPO=o/r gh pr close 37",
        "cd ../x && gh pr close 37",
    ];
    for command in unread {
        let (decision, reason) = decide(&repo, command).unwrap();
        assert_eq!(decision, "ask", "{command}");
        assert!(reason.contains("ns/<unit>"), "{reason}");
    }
    std::fs::remove_file(repo.path.parent().unwrap().join("view.json")).unwrap();
    for command in unread {
        assert_eq!(verdict(&repo, command).as_deref(), Some("ask"), "{command}");
    }
    change_request(&repo, "ns/12", &[]);
    for command in unread {
        assert_eq!(
            verdict(&repo, command).as_deref(),
            Some("deny"),
            "{command}"
        );
    }
}

#[test]
fn an_approved_merge_in_a_script_with_anything_else_asks() {
    let repo = Repo::new();
    checks_aside(&repo);
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    approve(&repo, &["12"]).success();
    for script in [
        "GH_REPO=other/repo gh pr merge 34 --squash",
        "export GH_REPO=other/repo; gh pr merge 34 --squash",
        "cd ../x && gh pr merge 34 --squash",
        "gh repo set-default o/x && gh pr merge 34",
        "gh pr checkout 35 && gh pr merge",
        // The first can switch the branch the second one goes by.
        "gh pr merge -d; gh pr merge",
        "gh pr merge 34 -d; gh pr merge",
        "gh pr merge 34 && echo done",
        "gh pr merge 34 --squash && git pull",
        "gh pr merge 34 > f",
        "X=1 gh pr merge 34",
    ] {
        assert_eq!(verdict(&repo, script).as_deref(), Some("ask"), "{script}");
    }
    assert_eq!(merges_logged(&repo), Vec::<Value>::new());
    assert_eq!(
        verdict(&repo, "gh pr merge 34 --squash && gh pr merge 34").as_deref(),
        Some("allow")
    );
}

fn inside(command: &str) -> Vec<String> {
    vec![
        format!("for n in 34; do {command}; done"),
        format!("for n in 34\ndo {command}\ndone"),
        format!("while ! {command}; do sleep 5; done"),
        format!("until {command}; do sleep 5; done"),
        format!("if {command}; then echo ok; fi"),
        format!("if true; then {command}; fi"),
        format!("if a; then b; elif {command}; then c; fi"),
        format!("if a; then b; else {command}; fi"),
        format!("! {command}"),
        format!("{{ {command}; }}"),
        format!("time {command}"),
        format!("time -p {command}"),
        format!("function f {{ {command}; }}; f"),
        format!("f() {{ {command}; }}; f"),
        format!("for n in 34; do X=1 {command}; done"),
        format!("case x in x) {command};; esac"),
    ]
}

#[test]
fn a_merge_or_a_close_in_a_loop_a_condition_or_a_group_is_held_to_the_rules() {
    let repo = Repo::new();
    checks_aside(&repo);
    change_request_named(&repo, "34", "ns/12", &["needs-human-merge"]);
    change_request_named(&repo, "35", "fix-typo", &[]);
    for approved in [false, true] {
        if approved {
            approve(&repo, &["12"]).success();
        }
        for script in inside("gh pr merge 34 --squash") {
            let (decision, reason) = decide(&repo, &script).expect(&script);
            assert_eq!(decision, "ask", "{script}");
            assert!(reason.contains("needs-human-merge"), "{reason}");
        }
    }
    assert_eq!(merges_logged(&repo), Vec::<Value>::new());
    for script in inside("gh pr merge 35 --squash") {
        assert_eq!(verdict(&repo, &script), None, "{script}");
    }
    for (command, expected) in [
        ("gh pr close 34", "deny"),
        ("gh pr close 35", "ask"),
        ("gh pr close $n", "ask"),
        ("gh pr merge $n", "ask"),
        ("gh pr merge --squash \"$n\"", "ask"),
    ] {
        for script in inside(command) {
            assert_eq!(
                verdict(&repo, &script).as_deref(),
                Some(expected),
                "{script}"
            );
        }
    }
    let (_, reason) = decide(&repo, "for n in 34 35; do gh pr merge $n; done").unwrap();
    assert!(
        reason.contains("cannot be told which change request this merges"),
        "{reason}"
    );
    let (decision, reason) = decide(&repo, "if gh pr merge 36; then echo; fi").unwrap();
    assert_eq!(decision, "ask");
    assert!(reason.contains("whether a person must merge"), "{reason}");
}

#[test]
fn a_script_that_only_mentions_a_merge_or_a_close_gets_no_question() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    let scripts = [
        "for f in *.rs; do rustfmt \"$f\"; done",
        "if ! cargo test; then echo failed; else git status; fi",
        "while read -r n; do gh pr view \"$n\"; done < list",
        "until gh pr checks 34; do sleep 30; done",
        "{ date; gh pr list; } > out",
        "time cargo build && ! grep -q x f",
        "for n in 34 35; do gh pr comment $n --body '🤖 *Posted by nightshift, an AI agent.* gh pr merge 34'; done",
        "if grep -q 'gh pr merge' f; then echo 'then gh pr merge 34'; fi",
        "for n in 34; do echo \"gh pr merge $n\"; done",
        "for n in 34; do echo gh pr close $n; done",
        "if true; then git commit -m 'do: gh pr close 34; gh pr merge 34'; fi",
        "for n in 34; do # gh pr merge $n\n  gh pr view $n\ndone",
        "cat > merge.sh <<'EOF'\nfor n in 34; do gh pr merge $n; done\nEOF\ngit add merge.sh",
        "gh pr merge --help",
        "gh pr merge -h",
        "gh pr merge 34 --squash --help",
        "gh pr merge --help 2>&1 | head -40",
        "gh pr close --help | cat",
        "gh pr close -h",
        "gh pr --help merge",
        "git checkout -b x && cat > n.md <<'EOF'\ngh pr merge in a loop gets past.\nEOF\ngit add n.md",
        "cargo fmt && cat > n.md <<'EOF'\ngh pr merge and gh pr view differ\nEOF",
        "git checkout -b x && cat > n.md <<'EOF'\nif gh pr close fails, say so\nEOF",
        "cat > n.md <<'EOF'\nif git push origin ns/12 fails\nEOF\nbash scripts/check.sh; ls | grep sh",
        "python3 - <<'EOF'\nx = 1\ngh pr merge 34\nEOF",
        "cat > /tmp/n.md <<'EOF'\n🤖 *Posted by nightshift, an AI agent.*\ngh pr merge 34\nEOF\ntimeout 60 gh pr create --body-file /tmp/n.md",
        "cat > n.md <<'EOF'\ngh pr merge 34\nEOF\ncat > x.sh <<'EOF'\nls\nEOF\nbash x.sh",
        "gh pr create --body-file - <<EOF\n🤖 *Posted by nightshift, an AI agent.*\n$(date)\ngh pr merge 34 on \\`main\\`\nEOF",
        "git commit -F - <<'EOF'\nfix: a loop\n\nif gh pr merge 34; then gh pr close 35; fi\nEOF",
        "git commit -m \"$(cat <<'EOF'\nfix: a loop\n\ndo gh pr merge $n; done\nEOF\n)\"",
    ];
    for script in scripts {
        assert_eq!(verdict(&repo, script), None, "{script}");
    }
    guard(&repo, "merge: release-please--*");
    for script in scripts {
        assert_eq!(verdict(&repo, script), None, "guarded: {script}");
    }
}

#[test]
fn a_variable_added_to_before_a_merge_does_not_hide_it() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    let script = "GH_REPO+=x/y gh pr merge 34";
    assert_eq!(verdict(&repo, script).as_deref(), Some("ask"));
    approve(&repo, &["12"]).success();
    for script in [script, "GH_REPO+=x/y; gh pr merge 34"] {
        assert_eq!(verdict(&repo, script).as_deref(), Some("ask"), "{script}");
    }
    assert_eq!(merges_logged(&repo), Vec::<Value>::new());
}

#[test]
fn the_question_of_a_close_says_what_its_comment_may_not_hold() {
    let repo = Repo::new();
    change_request(&repo, "fix-typo", &[]);
    for text in ["costs $5", "a > b", "a < b", "see `x`"] {
        let (decision, reason) = decide(
            &repo,
            &format!("gh pr close 34 --comment '{DISCLOSURE} {text}'"),
        )
        .unwrap();
        assert_eq!(decision, "ask", "{text}");
        assert!(
            reason.contains("holds no `$`, `>`, `<` or backtick"),
            "{reason}"
        );
    }
}

#[test]
fn a_script_with_no_command_is_left_to_the_harness() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    approve(&repo, &["12"]).success();
    for script in ["> f", "FOO=1"] {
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
        let event = json!({"unit": "12", "state": "review", "base_refused": "abc", "at": at});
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
    approve(&repo, &["--all", "--until", &in_half_a_day()]).success();
    refused_at(now - 3600);
    assert_eq!(verdict(&repo, "gh pr merge 34").as_deref(), Some("ask"));
}

#[test]
fn an_approval_lifts_neither_a_push_nor_a_close() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    approve(&repo, &["12"]).success();
    approve(&repo, &["--all", "--until", &in_half_a_day()]).success();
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
    approve(
        &repo,
        &["--all", "--until", &in_half_a_day(), "--note", "away"],
    )
    .success();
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
    approve(&repo, &["--all", "--until", &in_half_a_day()]).success();
    approve(&repo, &["--revoke", "--all"]).success();
    assert_eq!(verdict(&repo, "gh pr merge 34").as_deref(), Some("ask"));
}

#[test]
fn a_merge_through_the_api_asks_approved_or_not() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    let api = "gh api -X PUT repos/o/r/pulls/34/merge -f merge_method=squash";
    assert_eq!(verdict(&repo, api).as_deref(), Some("ask"));
    approve(&repo, &["12"]).success();
    assert_eq!(verdict(&repo, api).as_deref(), Some("ask"));
}

#[test]
fn merging_a_change_request_not_held_runs() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["type:feat"]);
    owners(&repo, "/scripts/ @me\n");
    shipped(&repo, "12", "0123abc", &[]);
    assert_eq!(verdict(&repo, "gh pr merge 34 --squash"), None);
    assert!(merges_logged(&repo).is_empty());
}

#[test]
fn a_merge_of_a_path_with_an_owner_asks_with_no_label_in_every_layer() {
    for repo in [Repo::new(), framework()] {
        change_request(&repo, "fix-typo", &[]);
        owners(&repo, "/src/ @me\n");
        for command in [
            "gh pr merge 34 --squash",
            "timeout 60 gh pr merge --auto 34",
        ] {
            let (decision, reason) = decide(&repo, command).unwrap();
            assert_eq!(decision, "ask", "{command}");
            assert!(
                reason.contains("src/a.rs has an owner in .github/CODEOWNERS (line 1: /src/)"),
                "{reason}"
            );
        }
        owners(&repo, "/docs/ @me\n");
        assert_eq!(decide(&repo, "gh pr merge 34"), None);
        forge_says(&repo, "files.json", &files(&[("b.rs", Some("docs/b.rs"))]));
        let (decision, reason) = decide(&repo, "gh pr merge 34").unwrap();
        assert_eq!(decision, "ask");
        assert!(reason.contains("docs/b.rs has an owner"), "{reason}");
    }
}

#[test]
fn with_no_owners_file_only_the_merge_of_a_unit_asks() {
    for repo in [Repo::new(), framework()] {
        change_request(&repo, "fix-typo", &[]);
        assert_eq!(decide(&repo, "gh pr merge 34"), None);
        assert!(!gh_log(&repo).contains("/files"), "{}", gh_log(&repo));
    }
    let repo = Repo::new();
    change_request(&repo, "ns/12", &[]);
    shipped(&repo, "12", "0123abc", &[]);
    let (decision, reason) = decide(&repo, "gh pr merge 34").unwrap();
    assert_eq!(decision, "ask");
    assert!(reason.contains("has no CODEOWNERS file"), "{reason}");
}

#[test]
fn a_merge_asks_when_the_owners_or_the_files_cannot_be_told() {
    let repo = framework();
    let truncated = base_files(&[("CODEOWNERS", PLAIN, "/docs/ @me\n")])
        .replace("\"isTruncated\":false", "\"isTruncated\":true");
    let gone = json!({ "data": { "repository": { "base": null } } }).to_string();
    for base in [
        "{}".to_string(),
        gone,
        truncated,
        base_files(&[("CODEOWNERS", 0o120_000, "x")]),
        base_files(&[("CODEOWNERS", PLAIN, "/docs/ me\n")]),
    ] {
        forge_says(&repo, "base.json", &base);
        assert_eq!(
            verdict(&repo, "gh pr merge 34").as_deref(),
            Some("ask"),
            "{base}"
        );
    }
    owners(&repo, "/docs/ @me\n");
    view(
        &repo,
        &json!({ "headRefName": "x", "labels": [], "isCrossRepository": false, "changedFiles": 2 }),
    );
    let (decision, reason) = decide(&repo, "gh pr merge 34").unwrap();
    assert_eq!(decision, "ask");
    assert!(reason.contains("lists 1 of the 2 files"), "{reason}");
}

#[test]
fn a_merge_that_two_people_must_approve_asks_and_an_approval_does_not_cover_it() {
    let repo = Repo::new();
    let two = "[merge]\ntwo_approvals = [\"/src/\"]\n";
    forge_says(
        &repo,
        "base.json",
        &base_files(&[
            (".github/CODEOWNERS", PLAIN, "/docs/ @me\n"),
            (".nightshift/nightshift.toml", PLAIN, two),
        ]),
    );
    change_request(&repo, "fix-typo", &[]);
    let (decision, reason) = decide(&repo, "gh pr merge 34").unwrap();
    assert_eq!(decision, "ask");
    assert!(reason.contains("src/a.rs matches `/src/`"), "{reason}");
    change_request(&repo, "ns/12", &[]);
    shipped(&repo, "12", "0123abc", &[]);
    approve(&repo, &["12"]).success();
    let (decision, reason) = decide(&repo, "gh pr merge 34").unwrap();
    assert_eq!(decision, "ask");
    assert!(
        reason.contains("does not look whether they have"),
        "{reason}"
    );
    assert!(merges_logged(&repo).is_empty());
}

#[test]
fn a_merge_of_a_unit_asks_for_what_ship_found_and_when_it_found_nothing_of_this_commit() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &[]);
    owners(&repo, "/docs/ @me\n");
    let asks = |why: &str| {
        let (decision, reason) = decide(&repo, "gh pr merge 34").unwrap();
        assert_eq!(decision, "ask");
        assert!(reason.contains(why), "{reason}");
    };
    asks("what it found is not known");
    shipped(&repo, "12", "4567def", &[]);
    asks("what it found is not known");
    shipped(&repo, "12", "0123abc", &["the recorded base was refused"]);
    asks("the recorded base was refused");
    approve(&repo, &["12"]).success();
    assert_eq!(verdict(&repo, "gh pr merge 34").as_deref(), Some("allow"));
    assert_eq!(merges_logged(&repo).len(), 1);
}

#[test]
fn a_merge_of_a_unit_asks_unless_a_classifier_that_holds_passed_this_commit() {
    // Only the base branch has the setting.
    let repo = Repo::new();
    let set = |risk: &str| {
        let setting = format!("[merge]\nrisk = \"{risk}\"\n");
        let base = base_files(&[
            (".github/CODEOWNERS", PLAIN, "/docs/ @me\n"),
            (".nightshift/nightshift.toml", PLAIN, &setting),
        ]);
        forge_says(&repo, "base.json", &base);
    };
    set("hold");
    change_request(&repo, "ns/12", &[]);
    let answered = |commit: &str, risk: &str| {
        shipped(&repo, "12", "0123abc", &[]);
        let log = repo.path.join(".git/ns/runs.jsonl");
        let answer = json!({ "unit": "12", "commit": commit, "base": "b", "risk": risk, "reason": "it drops a table" });
        let before = std::fs::read_to_string(&log).unwrap();
        std::fs::write(&log, format!("{before}{answer}\n")).unwrap();
        decide(&repo, "gh pr merge 34").map(|(_, reason)| reason)
    };
    assert_eq!(answered("0123abc", "pass"), None);
    let held = answered("0123abc", "hold").unwrap();
    assert!(held.contains("it drops a table"), "{held}");
    for (commit, risk) in [("4567def", "pass"), ("0123abc", "failed")] {
        let held = answered(commit, risk).unwrap();
        assert!(
            held.contains("has given no answer on this commit"),
            "{held}"
        );
    }
    set("held");
    let held = answered("0123abc", "pass").unwrap();
    assert!(held.contains("`merge.risk` in"), "{held}");
    let mut linked: Value = serde_json::from_str(&base_files(&[])).unwrap();
    linked["data"]["repository"]["d3"] = json!({});
    forge_says(&repo, "base.json", &linked.to_string());
    let held = answered("0123abc", "pass").unwrap();
    assert!(held.contains("is a link, so a person merges it"), "{held}");
}

#[test]
fn a_merge_of_an_owned_path_is_refused_where_a_question_reaches_nobody() {
    let repo = framework();
    owners(&repo, "/src/ @me\n");
    let merge = json!({ "command": "gh pr merge 34" });
    let bypass = tool_input(&repo, "Bash", &merge, "bypassPermissions").to_string();
    assert_eq!(
        decided(&mut hook(&repo, "pre-tool", &bypass)).unwrap().0,
        "deny"
    );
    let default = tool_input(&repo, "Bash", &merge, "default").to_string();
    let mut unattended = hook(&repo, "pre-tool", &default);
    unattended.env("NS_SESSION", "1");
    assert_eq!(decided(&mut unattended).unwrap().0, "deny");
}

#[test]
fn an_approval_given_ahead_answers_for_an_owned_path_of_a_unit_and_of_nothing_else() {
    for approval in [&["12"][..], &["--all", "--until", "06:30"]] {
        let repo = Repo::new();
        owners(&repo, "/src/ @me\n");
        change_request(&repo, "ns/12", &[]);
        shipped(&repo, "12", "0123abc", &["src/a.rs has an owner"]);
        assert_eq!(verdict(&repo, "gh pr merge 34").as_deref(), Some("ask"));
        approve(&repo, approval).success();
        for mode in ["default", "bypassPermissions"] {
            let merge = json!({ "command": "gh pr merge 34 --squash" });
            let input = tool_input(&repo, "Bash", &merge, mode).to_string();
            let (decision, _) = decided(&mut hook(&repo, "pre-tool", &input)).unwrap();
            assert_eq!(decision, "allow", "{mode}");
        }
        assert_eq!(merges_logged(&repo).len(), 2);
        change_request(&repo, "fix-typo", &[]);
        assert_eq!(verdict(&repo, "gh pr merge 34").as_deref(), Some("ask"));
    }
}

#[test]
fn a_merge_by_a_tool_asks_for_an_owned_path_until_the_unit_is_approved() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &[]);
    owners(&repo, "/src/ @me\n");
    let merge = || {
        let input = json!({ "repository": "o/r", "number": 34 });
        let input = tool_input(&repo, "mcp__t3-code__pull_request_merge", &input, "default");
        decided(&mut hook(&repo, "pre-tool", &input.to_string())).unwrap()
    };
    let (decision, reason) = merge();
    assert_eq!(decision, "ask");
    assert!(reason.contains("src/a.rs has an owner"), "{reason}");
    approve(&repo, &["12"]).success();
    // It may be the unit 12 of another repository.
    assert_eq!(merge().0, "ask");
    shipped(&repo, "12", "0123abc", &[]);
    assert_eq!(merge().0, "allow");
    assert_eq!(merges_logged(&repo).len(), 1);
}

const ALL_OTHER: [&str; 6] = [
    "--all",
    "--until",
    "06:30",
    "--other-changes",
    "--note",
    "until I am up",
];

const MERGE: &str = "gh pr merge 34 --match-head-commit 0123abc";

pub fn other_change() -> Repo {
    let repo = Repo::new();
    change_request(&repo, "fix-typo", &[]);
    owners(&repo, "/src/ @me\n");
    repo
}

pub fn t3_merge(repo: &Repo, more: Value) -> (String, String) {
    let mut input = json!({ "number": 34, "repository": "o/r", "expectedHeadSha": "0123abc" });
    let fields = input.as_object_mut().unwrap();
    fields.extend(more.as_object().unwrap().clone());
    let input = tool_input(repo, "mcp__t3-code__pull_request_merge", &input, "default");
    decided(&mut hook(repo, "pre-tool", &input.to_string())).unwrap()
}

#[test]
fn an_approval_of_other_changes_lets_a_command_and_a_tool_merge_them_and_logs_each_commit() {
    for (approval, covers) in [
        (&ALL_OTHER[..], "all"),
        (
            &["--change-request", "34", "--note", "until I am up"],
            "change_request",
        ),
    ] {
        let repo = other_change();
        assert_eq!(t3_merge(&repo, json!({})).0, "ask");
        approve(&repo, approval).success();
        assert_eq!(
            verdict(&repo, &format!("{MERGE} --squash")).as_deref(),
            Some("allow")
        );
        assert_eq!(
            t3_merge(&repo, json!({ "method": "squash", "auto": false })).0,
            "allow"
        );
        let logged = merges_logged(&repo);
        assert_eq!(logged.len(), 2);
        for entry in logged {
            assert_eq!(entry["change_request"], "https://github.com/o/r/pull/34");
            assert_eq!(entry["commit"], "0123abc");
            assert_eq!(entry["approval"], covers);
            assert_eq!(entry["note"], "until I am up");
            assert_eq!(entry["unit"], Value::Null);
        }
    }
}

#[test]
fn an_approval_of_other_changes_covers_no_other_repository_fork_auto_merge_or_stack() {
    for approval in [&ALL_OTHER[..], &["--change-request", "34"]] {
        let repo = other_change();
        approve(&repo, approval).success();
        for more in [
            json!({ "auto": true }),
            json!({ "stack": true }),
            json!({ "environmentId": "elsewhere" }),
            // The change request of a branch, which the tool may look up from another directory.
            json!({ "number": null, "repository": null }),
            json!({ "repository": null, "auto": true }),
            json!({ "repository": null, "stack": true }),
            json!({ "repository": null, "admin": true }),
            json!({ "repository": null, "environmentId": "elsewhere" }),
            json!({ "repository": null, "expectedHeadSha": "4567def" }),
            json!({ "admin": true }),
            json!({ "mergeWhenReady": true }),
            json!({ "auto": "true" }),
            json!({ "stack": "true" }),
            json!({ "pullNumber": 35 }),
        ] {
            assert_eq!(t3_merge(&repo, more.clone()).0, "ask", "{more}");
        }
        for command in [
            "gh pr merge 34 --match-head-commit 0123abc --auto",
            "gh pr merge 34 --match-head-commit 0123abc --admin",
            "gh pr merge 34 --match-head-commit 0123abc -R other/repo",
            "gh api -X PUT repos/o/r/pulls/34/merge",
        ] {
            assert_eq!(verdict(&repo, command).as_deref(), Some("ask"), "{command}");
        }
        let elsewhere = json!({
            "headRefName": "fix-typo", "labels": [], "isCrossRepository": false,
            "url": "https://github.com/other/repo/pull/34",
        });
        view(&repo, &elsewhere);
        assert_eq!(verdict(&repo, MERGE).as_deref(), Some("ask"));
        assert_eq!(
            t3_merge(&repo, json!({ "repository": "other/repo" })).0,
            "ask"
        );
        for of_fork in [json!(true), Value::Null] {
            let fork =
                json!({ "headRefName": "fix-typo", "labels": [], "isCrossRepository": of_fork });
            view(&repo, &fork);
            let (decision, reason) = decide(&repo, MERGE).unwrap();
            assert_eq!(decision, "ask");
            assert!(!reason.contains("--other-changes"), "{reason}");
            assert_eq!(t3_merge(&repo, json!({})).0, "ask");
        }
        assert!(merges_logged(&repo).is_empty());
    }
}

#[test]
fn an_approval_of_one_change_request_holds_for_its_commit_and_base_and_for_no_other() {
    for layer in [Layer::Factory, Layer::Framework] {
        let repo = other_change();
        layer_set(&repo, layer);
        approve(&repo, &["--change-request", "34"]).success();
        for changed in [
            json!({ "headRefOid": "4567def" }),
            json!({ "baseRefName": "release" }),
            json!({ "url": "https://github.com/o/r/pull/35" }),
        ] {
            let mut says =
                json!({ "headRefName": "fix-typo", "labels": [], "isCrossRepository": false });
            let fields = says.as_object_mut().unwrap();
            fields.extend(changed.as_object().unwrap().clone());
            view(&repo, &says);
            assert_eq!(verdict(&repo, MERGE).as_deref(), Some("ask"), "{changed}");
            let moved = "gh pr merge 34 --match-head-commit 4567def";
            assert_eq!(verdict(&repo, moved).as_deref(), Some("ask"), "{changed}");
        }
        change_request(&repo, "fix-typo", &[]);
        assert_eq!(verdict(&repo, MERGE).as_deref(), Some("allow"));
        change_request_named(&repo, "33", "below", &[]);
        let below = repo.path.parent().unwrap().join("view-33.json");
        let text = std::fs::read_to_string(&below).unwrap();
        std::fs::write(&below, text.replace("pull/34", "pull/33")).unwrap();
        assert_eq!(
            verdict(&repo, &format!("{} && {MERGE}", MERGE.replace("34", "33"))).as_deref(),
            Some("ask")
        );
        assert_eq!(merges_logged(&repo).len(), 1);
    }
}

#[test]
fn an_approval_of_other_changes_ends_when_it_lapses_is_revoked_or_is_replaced() {
    for layer in [Layer::Factory, Layer::Framework] {
        let repo = other_change();
        layer_set(&repo, layer);
        let asks = || assert_eq!(verdict(&repo, MERGE).as_deref(), Some("ask"));
        approve(&repo, &["--change-request", "34"]).success();
        approve(&repo, &["--revoke", "--change-request", "34"]).success();
        asks();
        for ends in [
            &["--revoke", "--all"][..],
            // An approval for units alone.
            &["--all", "--until", "06:30"],
        ] {
            approve(&repo, &ALL_OTHER).success();
            assert_eq!(verdict(&repo, MERGE).as_deref(), Some("allow"));
            if layer == Layer::Framework && !ends.contains(&"--revoke") {
                let refused = approve(&repo, ends).failure();
                let said = String::from_utf8_lossy(&refused.get_output().stderr).into_owned();
                assert!(said.contains("needs the factory"), "{said}");
                continue;
            }
            approve(&repo, ends).success();
            asks();
        }
        approve(&repo, &["--change-request", "34"]).success();
        approve(&repo, &["--revoke", "--all"]).success();
        asks();
        approve(&repo, &ALL_OTHER).success();
        let file = repo.path.join(".git/ns/approvals.json");
        let mut kept: Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        kept["all"]["until"] = json!("2000-01-01T00:00:00+00:00");
        std::fs::write(&file, kept.to_string()).unwrap();
        asks();
    }
}

#[test]
fn an_approval_of_other_changes_passes_no_check_no_second_person_and_nothing_untold() {
    for layer in [Layer::Factory, Layer::Framework] {
        let repo = other_change();
        layer_set(&repo, layer);
        approve(&repo, &ALL_OTHER).success();
        approve(&repo, &["--change-request", "34"]).success();
        for state in [
            ("test", "pending", "IN_PROGRESS"),
            ("test", "fail", "FAILURE"),
        ] {
            forge_says(&repo, "checks.sh", &checks(&[state]));
            refusal(&repo, MERGE);
            assert_eq!(t3_merge(&repo, json!({})).0, "deny");
        }
        forge_says(&repo, "checks.sh", "exit 1");
        assert_eq!(verdict(&repo, MERGE).as_deref(), Some("ask"));
        forge_says(&repo, "checks.sh", &checks(&[("ci", "pass", "SUCCESS")]));
        let two = "[merge]\ntwo_approvals = [\"/src/\"]\n";
        let base = base_files(&[(".nightshift/nightshift.toml", PLAIN, two)]);
        forge_says(&repo, "base.json", &base);
        let (decision, reason) = decide(&repo, MERGE).unwrap();
        assert_eq!(decision, "ask");
        assert!(!reason.contains("ns unit approve"), "{reason}");
        assert_eq!(t3_merge(&repo, json!({})).0, "ask");
        forge_says(&repo, "base.json", "{}");
        assert_eq!(verdict(&repo, MERGE).as_deref(), Some("ask"));
        assert!(merges_logged(&repo).is_empty());
    }
}

#[test]
fn a_merge_of_another_change_that_cannot_be_recorded_asks() {
    let repo = other_change();
    approve(&repo, &ALL_OTHER).success();
    std::fs::create_dir(repo.path.join(".git/ns/runs.jsonl")).unwrap();
    assert_eq!(verdict(&repo, MERGE).as_deref(), Some("ask"));
}

#[test]
fn an_approval_of_all_with_other_changes_covers_the_units_too() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    approve(&repo, &ALL_OTHER).success();
    assert_eq!(verdict(&repo, MERGE).as_deref(), Some("allow"));
    assert_eq!(merges_logged(&repo)[0]["unit"], "12");
}

#[test]
fn a_change_request_of_a_unit_or_a_fork_is_not_approved_by_its_number() {
    let repo = Repo::new();
    let refused = |why: &str| {
        let out = approve(&repo, &["--change-request", "34"]).failure();
        let said = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
        assert!(said.contains(why), "{said}");
    };
    change_request(&repo, "ns/12", &[]);
    refused("run `ns unit approve 12`");
    let fork = json!({ "headRefName": "x", "labels": [], "isCrossRepository": true });
    view(&repo, &fork);
    refused("from a fork");
    assert!(!repo.path.join(".git/ns/approvals.json").exists());
}

#[test]
fn the_question_of_a_merge_names_the_approval_that_avoids_it_where_there_is_one() {
    let repo = other_change();
    for layer in [Layer::Factory, Layer::Framework] {
        layer_set(&repo, layer);
        let (_, reason) = decide(&repo, MERGE).unwrap();
        for names in [
            "`ns unit approve --change-request <number>`",
            "`ns unit approve --all --until <time> --other-changes`",
            "`gh pr merge <number> --squash --match-head-commit <commit>`",
            "`expectedHeadSha`",
        ] {
            assert!(reason.contains(names), "{reason}");
        }
    }
    layer_set(&repo, Layer::Unreadable);
    let (_, reason) = decide(&repo, MERGE).unwrap();
    assert!(!reason.contains("ns unit approve"), "{reason}");
}

#[test]
fn a_session_that_approves_other_changes_has_a_person_asked_in_every_mode() {
    let repo = Repo::new();
    let rules_off = "layer = \"factory\"\n[supervise]\nhooks = false\n";
    let framework = "layer = \"framework\"\n";
    for rules in ["layer = \"factory\"\n", rules_off, framework] {
        std::fs::write(repo.path.join(".nightshift/nightshift.toml"), rules).unwrap();
        for command in [
            "ns unit approve --all --until 06:30 --other-changes",
            "ns unit approve --change-request 34 # --revoke",
            "ns unit approve --change-request=34 --note 'no --revoke'",
            "cd /tmp && NS_DEV=1 /opt/ns unit approve --change-request 34",
            "bash -c 'ns unit approve --change-request 34'",
            "find . -exec ns unit approve --change-request 34 \\; -name --revoke",
            "if true; then ns unit approve --change-request 34; fi",
            "echo '{}' | ns hook run prompt",
            "echo '{}' | ns hook run -- prompt",
            "echo '{}' | NS_DEV=1 /opt/ns hook --any run --other x -- prompt",
        ] {
            for (mode, session, expected) in [
                ("default", None, "ask"),
                ("acceptEdits", None, "ask"),
                ("auto", None, "ask"),
                ("dontAsk", None, "ask"),
                ("bypassPermissions", None, "deny"),
                ("default", Some("1"), "deny"),
            ] {
                let input = tool_input(&repo, "Bash", &json!({ "command": command }), mode);
                let mut cmd = hook(&repo, "pre-tool", &input.to_string());
                cmd.envs(session.map(|s| ("NS_SESSION", s)));
                let (decision, reason) = decided(&mut cmd).unwrap_or_else(|| panic!("{command}"));
                assert_eq!(decision, expected, "{command} {mode}");
                assert!(reason.contains("Only a person gives"), "{reason}");
            }
        }
        for command in [
            "ns unit approve --revoke --change-request 34",
            "ns unit approve --all --until 06:30",
            "NS_DEV=1 /opt/ns unit approve --revoke --change-request 34",
            "grep -rn other-changes docs",
        ] {
            assert_eq!(decide(&repo, command), None, "{command}");
        }
    }
}

const TOOL_FIELDS: &str = "`number`: `34`, `repository`: `o/r` and `expectedHeadSha`: `0123abc`";

#[test]
fn an_approved_merge_by_a_tool_that_names_no_repository_is_refused_with_the_fields_to_give() {
    for approval in [&ALL_OTHER[..], &["--change-request", "34"]] {
        let repo = other_change();
        let unnamed = json!({ "repository": null });
        let (decision, reason) = t3_merge(&repo, unnamed.clone());
        assert_eq!(decision, "ask");
        assert!(
            reason.contains("without `repository` no approval covers"),
            "{reason}"
        );
        approve(&repo, approval).success();
        for (more, lacks) in [
            (unnamed.clone(), "does not name its repository."),
            (
                json!({ "repository": null, "expectedHeadSha": null }),
                "does not name its repository and its commit.",
            ),
        ] {
            let (decision, reason) = t3_merge(&repo, more);
            assert_eq!(decision, "deny");
            for says in [
                "A person approved the merge of https://github.com/o/r/pull/34 beforehand",
                "Nobody needs to be asked",
                lacks,
                TOOL_FIELDS,
            ] {
                assert!(reason.contains(says), "{says}: {reason}");
            }
        }
        assert!(merges_logged(&repo).is_empty());
        assert_eq!(t3_merge(&repo, json!({})).0, "allow");
    }
}

#[derive(Debug, Clone, Copy)]
enum HeldAs {
    Nothing,
    Owned,
    Unit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Factory,
    Framework,
    Unreadable,
    NotSetUp,
}

pub fn layer_set(repo: &Repo, layer: Layer) {
    let manifest = repo.path.join(".nightshift/nightshift.toml");
    let text = match layer {
        Layer::Factory => "layer = \"factory\"\n",
        Layer::Framework => "layer = \"framework\"\n",
        Layer::Unreadable => "layer = \"all\"\n",
        Layer::NotSetUp => return std::fs::remove_file(manifest).unwrap(),
    };
    std::fs::write(manifest, text).unwrap();
}

#[derive(Debug, Clone, Copy)]
enum Page {
    GuardsReleases,
    GuardsNothing,
}

fn merge_repo(held: HeldAs, page: Page) -> Repo {
    let repo = Repo::new();
    match held {
        HeldAs::Nothing => change_request(&repo, "fix-typo", &[]),
        HeldAs::Owned => {
            change_request(&repo, "fix-typo", &[]);
            owners(&repo, "/src/ @me\n");
        }
        HeldAs::Unit => {
            change_request(&repo, "ns/12", &["needs-human-merge"]);
            shipped(&repo, "12", "0123abc", &[]);
        }
    }
    match page {
        Page::GuardsReleases => {
            let manifest = repo.path.join(".nightshift/nightshift.toml");
            let factory = std::fs::read_to_string(&manifest).unwrap();
            guard(&repo, "merge: release-please--*");
            std::fs::write(&manifest, factory).unwrap();
        }
        Page::GuardsNothing => {}
    }
    repo
}

#[test]
fn every_merge_by_a_tool_is_let_through_told_what_it_lacks_or_asked_by_what_covers_it() {
    use HeldAs::{Nothing, Owned, Unit};
    use Layer::{Factory, Framework, NotSetUp, Unreadable};
    use Page::{GuardsNothing, GuardsReleases};
    const REPOSITORY: &str = "does not name its repository.";
    const COMMIT: &str = "does not name its commit.";
    const BOTH: &str = "does not name its repository and its commit.";
    let full = json!({ "number": 34, "repository": "o/r", "expectedHeadSha": "0123abc" });
    let no_repository = json!({ "number": 34, "expectedHeadSha": "0123abc" });
    let no_commit = json!({ "number": 34, "repository": "o/r" });
    let neither = json!({ "number": 34 });
    // The answers with an approval and with none.
    let table = [
        (Owned, GuardsReleases, &full, "allow", "person"),
        (Owned, GuardsReleases, &no_repository, REPOSITORY, "person"),
        (Owned, GuardsReleases, &no_commit, COMMIT, "person"),
        (Owned, GuardsReleases, &neither, BOTH, "person"),
        (Owned, GuardsNothing, &full, "allow", "person"),
        (Owned, GuardsNothing, &no_repository, REPOSITORY, "person"),
        (Owned, GuardsNothing, &no_commit, COMMIT, "person"),
        (Owned, GuardsNothing, &neither, BOTH, "person"),
        (Nothing, GuardsReleases, &full, "nothing", "nothing"),
        (
            Nothing,
            GuardsReleases,
            &no_repository,
            "nothing",
            "nothing",
        ),
        (Nothing, GuardsReleases, &no_commit, "nothing", "nothing"),
        (Nothing, GuardsReleases, &neither, BOTH, "person"),
        (Nothing, GuardsNothing, &full, "nothing", "nothing"),
        (Nothing, GuardsNothing, &no_repository, "nothing", "nothing"),
        (Nothing, GuardsNothing, &no_commit, "nothing", "nothing"),
        (Nothing, GuardsNothing, &neither, "nothing", "nothing"),
        (Unit, GuardsReleases, &full, "allow", "person"),
        (Unit, GuardsReleases, &no_repository, "allow", "person"),
        (Unit, GuardsReleases, &no_commit, "allow", "person"),
        (Unit, GuardsReleases, &neither, BOTH, "person"),
        (Unit, GuardsNothing, &full, "allow", "person"),
        (Unit, GuardsNothing, &no_repository, "allow", "person"),
        (Unit, GuardsNothing, &no_commit, "allow", "person"),
        (Unit, GuardsNothing, &neither, "allow", "person"),
    ];
    let table = table.iter().flat_map(|row| {
        [Factory, Framework, Unreadable, NotSetUp]
            .into_iter()
            .map(move |layer| (layer, row))
    });
    for (layer, &(held, page, input, approved, unapproved)) in table {
        let one = match held {
            Unit => &["12"][..],
            Nothing | Owned => &["--change-request", "34"],
        };
        for approval in [&ALL_OTHER[..], one, &[]] {
            let repo = merge_repo(held, page);
            let expected = match (layer, held) {
                _ if approval.is_empty() => unapproved,
                (Framework, Unit) if approval == ALL_OTHER => approved,
                // One for a unit was given while the repository had the factory.
                (Factory, _) | (Framework, Nothing | Owned) | (Unreadable | NotSetUp, Unit) => {
                    approved
                }
                (Framework, Unit) | (Unreadable | NotSetUp, Nothing | Owned) => unapproved,
            };
            if layer == Framework {
                layer_set(&repo, layer);
            }
            if !approval.is_empty() {
                let given = approve(&repo, approval);
                if (layer, approval) == (Framework, &["12"]) {
                    let refused = given.failure();
                    let said = String::from_utf8_lossy(&refused.get_output().stderr).into_owned();
                    assert!(said.contains("needs the factory"), "{said}");
                } else {
                    given.success();
                }
            }
            if matches!(layer, Unreadable | NotSetUp) {
                layer_set(&repo, layer);
            }
            for (mode, person) in [("default", "ask"), ("bypassPermissions", "deny")] {
                let input = tool_input(&repo, "mcp__t3-code__pull_request_merge", input, mode);
                let answer = decided(&mut hook(&repo, "pre-tool", &input.to_string()));
                let answer = answer.as_ref().map(|(d, r)| (d.as_str(), r.as_str()));
                let is = match answer {
                    None => "nothing",
                    Some(("allow", _)) => "allow",
                    Some(("deny", r)) if r.contains(TOOL_FIELDS) => [REPOSITORY, COMMIT, BOTH]
                        .into_iter()
                        .find(|lacks| r.contains(lacks))
                        .unwrap_or("another"),
                    Some((d, r)) if d == person && !r.contains("Nobody needs") => "person",
                    Some(_) => "another",
                };
                let cell =
                    format!("{layer:?} {held:?} {page:?} {approval:?} {input} {mode}: {answer:?}");
                assert_eq!(is, expected, "{cell}");
            }
        }
    }
}

#[test]
fn an_approved_unit_beside_a_guarded_merge_is_asked_where_its_approval_does_not_cover_the_call() {
    for approval in [&["12"][..], &["--all", "--until", "06:30"]] {
        let repo = merge_repo(HeldAs::Unit, Page::GuardsReleases);
        approve(&repo, approval).success();
        let asks = |more: Value| {
            let mut input = json!({ "repository": null, "expectedHeadSha": null });
            let fields = input.as_object_mut().unwrap();
            fields.extend(more.as_object().unwrap().clone());
            let (decision, reason) = t3_merge(&repo, input);
            assert_eq!(decision, "ask", "{more}");
            assert!(!reason.contains("Nobody needs"), "{more}: {reason}");
        };
        asks(json!({ "auto": true }));
        asks(json!({ "number": null }));
        asks(json!({ "expectedHeadSha": "4567def" }));
        shipped(&repo, "12", "4567def", &[]);
        asks(json!({}));
        shipped(&repo, "12", "0123abc", &[]);
        let two = "[merge]\ntwo_approvals = [\"/src/\"]\n";
        let base = base_files(&[(".nightshift/nightshift.toml", PLAIN, two)]);
        forge_says(&repo, "base.json", &base);
        asks(json!({}));
        assert!(merges_logged(&repo).is_empty());
    }
}

#[test]
fn an_approved_merge_by_a_tool_that_names_too_little_is_refused_beside_a_guarded_merge() {
    let neither = json!({ "repository": null, "expectedHeadSha": null });
    let approved = "A person approved the merge";
    let guards = "guards `merge: release-please--*`";
    let release = "release-please--branches--main";
    let one = ["--change-request", "34"];
    for (approval, held) in [
        (&ALL_OTHER[..], HeldAs::Owned),
        (&ALL_OTHER[..], HeldAs::Nothing),
        (&one, HeldAs::Owned),
        (&one, HeldAs::Nothing),
    ] {
        let repo = merge_repo(held, Page::GuardsReleases);
        let asks = |more: &Value| {
            let (decision, reason) = t3_merge(&repo, more.clone());
            assert_eq!(decision, "ask", "{more}");
            assert!(reason.contains(guards), "{more}: {reason}");
            assert!(!reason.contains(approved), "{more}: {reason}");
        };
        asks(&neither);
        approve(&repo, approval).success();
        let (decision, reason) = t3_merge(&repo, neither.clone());
        assert_eq!(decision, "deny");
        assert!(reason.contains(approved), "{reason}");
        assert!(reason.contains(TOOL_FIELDS), "{reason}");
        for unsure in [
            json!({ "repository": null, "expectedHeadSha": null, "admin": true }),
            json!({ "repository": null, "expectedHeadSha": null, "number": null }),
            json!({ "repository": null, "expectedHeadSha": null, "stack": true }),
            json!({ "repository": null, "expectedHeadSha": "4567def" }),
        ] {
            asks(&unsure);
        }
        assert!(merges_logged(&repo).is_empty());
        change_request(&repo, release, &[]);
        // One given before the page guarded the merge.
        let page = repo.path.join("docs/agents/deploy.md");
        let guarded = std::fs::read_to_string(&page).unwrap();
        std::fs::remove_file(&page).unwrap();
        approve(&repo, approval).success();
        std::fs::write(&page, guarded).unwrap();
        for more in [
            neither.clone(),
            json!({ "repository": null }),
            json!({ "expectedHeadSha": null }),
            json!({}),
        ] {
            asks(&more);
        }
        change_request(&repo, "fix-typo", &[]);
        forge_says(&repo, "view.json", "not said");
        asks(&neither);
    }
}

#[test]
fn a_merge_that_names_no_repository_or_commit_asks_where_no_approval_covers_it() {
    let unnamed = [
        json!({ "repository": null }),
        json!({ "expectedHeadSha": null }),
        json!({ "repository": null, "expectedHeadSha": null }),
    ];
    let asks = |repo: &Repo| {
        for more in &unnamed {
            let (decision, reason) = t3_merge(repo, more.clone());
            assert_eq!(decision, "ask", "{more}");
            assert!(!reason.contains("Nobody needs to be asked"), "{reason}");
        }
    };
    let repo = other_change();
    approve(&repo, &["--change-request", "34"]).success();
    let moved = json!({
        "headRefName": "fix-typo", "labels": [], "isCrossRepository": false,
        "headRefOid": "4567def",
    });
    view(&repo, &moved);
    asks(&repo);
    approve(&repo, &ALL_OTHER).success();
    let fork = json!({ "headRefName": "fix-typo", "labels": [], "isCrossRepository": true });
    view(&repo, &fork);
    asks(&repo);
    change_request(&repo, "fix-typo", &[]);
    let two = "[merge]\ntwo_approvals = [\"/src/\"]\n";
    let base = base_files(&[(".nightshift/nightshift.toml", PLAIN, two)]);
    forge_says(&repo, "base.json", &base);
    asks(&repo);
}

#[test]
fn an_approved_merge_that_names_no_commit_tells_the_session_what_to_run_and_another_commit_asks() {
    for approval in [&ALL_OTHER[..], &["--change-request", "34"]] {
        let repo = other_change();
        approve(&repo, approval).success();
        for (decision, reason) in [
            decide(&repo, "gh pr merge 34 --squash").unwrap(),
            t3_merge(&repo, json!({ "expectedHeadSha": null })),
        ] {
            // The harness gives a session the reason of a refusal, and not that of a question.
            assert_eq!(decision, "deny");
            assert!(reason.contains("Nobody needs to be asked"), "{reason}");
            assert!(reason.contains("does not name its commit."), "{reason}");
            assert!(
                reason.contains("`gh pr merge 34 --squash --match-head-commit 0123abc`"),
                "{reason}"
            );
            assert!(reason.contains(TOOL_FIELDS), "{reason}");
        }
        let told = "gh pr merge 34 --squash --match-head-commit 0123abc";
        assert_eq!(verdict(&repo, told).as_deref(), Some("allow"));
        assert_eq!(merges_logged(&repo).len(), 1);
        let joined = "gh pr merge 34 --squash --match-head-commit=0123abc";
        assert_eq!(verdict(&repo, joined).as_deref(), Some("allow"));
        for unsure in ["0123abc --admin", "$(cat f)", "0123abc*", "HEAD"] {
            let command = format!("gh pr merge 34 --match-head-commit={unsure}");
            assert_ne!(
                verdict(&repo, &command).as_deref(),
                Some("allow"),
                "{command}"
            );
        }
        assert_eq!(merges_logged(&repo).len(), 2);
        for another in ["4567def", "0123"] {
            let command = format!("gh pr merge 34 --squash --match-head-commit={another}");
            assert_eq!(
                verdict(&repo, &command).as_deref(),
                Some("ask"),
                "{command}"
            );
            let command = format!("gh pr merge 34 --squash --match-head-commit {another}");
            assert_eq!(verdict(&repo, &command).as_deref(), Some("ask"));
            let twice = format!("{MERGE} --match-head-commit {another}");
            assert_eq!(verdict(&repo, &twice).as_deref(), Some("ask"));
            let named = json!({ "expectedHeadSha": another });
            assert_eq!(t3_merge(&repo, named).0, "ask");
        }
        assert_eq!(merges_logged(&repo).len(), 2);
    }
}

#[test]
fn with_the_checks_off_an_approval_of_other_changes_does_not_answer_and_says_so() {
    for approval in [&ALL_OTHER[..], &["--change-request", "34"]] {
        let repo = other_change();
        let warned = |out: &assert_cmd::assert::Assert| {
            let said = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
            said.contains("no approval answers for") && said.contains("before_merge")
        };
        assert!(!warned(&approve(&repo, approval).success()));
        checks_aside(&repo);
        assert!(warned(&approve(&repo, approval).success()));
        assert!(!warned(&approve(&repo, &["--all", "--until", "06:30"])));
        approve(&repo, approval).success();
        for command in [MERGE, "gh pr merge 34"] {
            let (decision, reason) = decide(&repo, command).unwrap();
            assert_eq!(decision, "ask");
            assert!(reason.contains("nothing looks at the checks"), "{reason}");
            assert!(!reason.contains("ns unit approve"), "{reason}");
        }
        assert_eq!(t3_merge(&repo, json!({})).0, "ask");
        assert!(merges_logged(&repo).is_empty());
    }
}

#[test]
fn an_approval_of_other_changes_covers_a_release_unless_the_deploy_page_guards_it() {
    for layer in [Layer::Factory, Layer::Framework] {
        let repo = Repo::new();
        layer_set(&repo, layer);
        change_request(&repo, "release-please--branches--main", &[]);
        owners(&repo, "/src/ @me\n");
        let out = approve(&repo, &ALL_OTHER).success();
        let printed: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
        assert_eq!(
            printed["beware"],
            "Of the change requests ns did not make, this covers a release's too, but none whose merge the deploy page guards or that two people must approve."
        );
        assert_eq!(verdict(&repo, MERGE).as_deref(), Some("allow"));
        guard(&repo, "merge: release-please--*");
        layer_set(&repo, layer);
        for (decision, reason) in [
            decide(&repo, MERGE).unwrap(),
            decide(&repo, "gh pr merge 34").unwrap(),
            t3_merge(&repo, json!({})),
        ] {
            assert_eq!(decision, "ask");
            assert!(
                reason.contains("guards `merge: release-please--*`"),
                "{reason}"
            );
            assert!(!reason.contains("ns unit approve"), "{reason}");
        }
        assert_eq!(merges_logged(&repo).len(), 1);
    }
}

#[test]
fn the_owners_hold_a_merge_when_its_checks_do_not_and_no_other_command() {
    let repo = Repo::new();
    checks_aside(&repo);
    change_request(&repo, "fix-typo", &[]);
    owners(&repo, "/src/ @me\n");
    assert_eq!(verdict(&repo, "gh pr merge 34").as_deref(), Some("ask"));
    let merge = tool_input(
        &repo,
        "Bash",
        &json!({ "command": "gh pr merge 34" }),
        "default",
    );
    let mut late = hook(&repo, "pre-tool", &merge.to_string());
    late.env("NS_MERGE_GUARD_LIMIT_SECONDS", "0");
    let (_, reason) = decided(&mut late).unwrap();
    assert!(reason.contains("did not say in time"), "{reason}");
    forge_says(&repo, "gh.log", "");
    for command in ["ls", "git push", "gh pr view 34", "gh pr merge --help"] {
        assert_eq!(decide(&repo, command), None, "{command}");
    }
    assert_eq!(gh_log(&repo), "");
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
    assert!(text.contains("load ns-triage instead"), "{text}");
}

#[test]
fn a_session_still_hears_of_the_skill_when_the_units_cannot_be_read() {
    let repo = Repo::new();
    let out = hook(&repo, "session-start", "{}").assert().success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(text.contains("`ns unit list` failed"), "{text}");
    assert!(text.contains("load the ns-supervise skill"), "{text}");
    assert!(text.contains("load ns-triage instead"), "{text}");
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

pub fn guard(repo: &Repo, lines: &str) {
    framework_settings(repo, CHECKS_ASIDE);
    std::fs::create_dir_all(repo.path.join("docs/agents")).unwrap();
    std::fs::write(
        repo.path.join("docs/agents/deploy.md"),
        format!("# Deploy\n\n```sh\nmake ship\n```\n\n```guarded\n{lines}\n```\n"),
    )
    .unwrap();
}

#[test]
fn two_parentheses_before_a_here_document_hide_nothing_after_it() {
    let repo = Repo::new();
    checks_aside(&repo);
    let manifest = repo.path.join(".nightshift/nightshift.toml");
    let factory = std::fs::read_to_string(&manifest).unwrap();
    guard(&repo, "cargo publish");
    std::fs::write(&manifest, factory).unwrap();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    let commit = "git commit -F - <<'EOF'\nfix: it can't be\nEOF";
    let python = "python3 - <<'EOF'\nprint((1, 2), 3)\nEOF";
    for (script, expected) in [
        (format!("{python}\n{commit}\ngh pr merge 34"), Some("ask")),
        (
            format!("{python}\n{commit}\ngit push origin ns/12"),
            Some("deny"),
        ),
        (format!("{python}\n{commit}\ncargo publish"), Some("ask")),
        (
            format!("grep -E '((a|b)c)' f\n{commit}\ngh pr merge 34"),
            Some("ask"),
        ),
        (
            "grep -E '((a|b)c)' f; cat > n.md <<'EOF'\ngh pr close 34 is refused\nEOF".into(),
            None,
        ),
        // Not closed on its line, so no arithmetic.
        (
            "((cat <<'EOF'\nit can't be\nEOF\n) | wc)\ngh pr merge 34".into(),
            Some("ask"),
        ),
        // A shift, with a line below that would end a here-document.
        ("x=$(( 1 << 2 ))\ngh pr merge 34\n2".into(), Some("ask")),
        ("(( x << 2 ))\ngh pr merge 34\n2".into(), Some("ask")),
        ("x=$(((1+1)<<n))\ngh pr merge 34\nn".into(), Some("ask")),
    ] {
        assert_eq!(verdict(&repo, &script).as_deref(), expected, "{script}");
    }
}

#[test]
fn a_here_document_a_shell_may_run_is_held_to_the_rules() {
    let repo = Repo::new();
    checks_aside(&repo);
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    for (opening, command, expected) in [
        ("cat <<'EOF' | bash", "gh pr merge 34", "ask"),
        ("timeout 600 bash <<'EOF'", "gh pr merge 34", "ask"),
        ("env X=1 bash <<'EOF'", "gh pr merge 34", "ask"),
        ("cat <<'EOF' | sh", "git push origin ns/12", "deny"),
        ("sudo bash <<EOF", "git push origin ns/12", "deny"),
        ("cat <<EOF", "$(gh pr merge 34)", "ask"),
        ("nix develop <<'EOF'", "git push origin ns/12", "deny"),
        ("nix-shell <<'EOF'", "git push origin ns/12", "deny"),
        ("sudo -i <<'EOF'", "gh pr merge 34", "ask"),
        ("sudo -s <<'EOF'", "gh pr merge 34", "ask"),
        ("sudo -iu deploy <<'EOF'", "gh pr merge 34", "ask"),
        ("${SHELL:-bash} <<'EOF'", "gh pr merge 34", "ask"),
        ("$BASH <<'EOF'", "gh pr merge 34", "ask"),
        ("bash <<EOF", "for n in 34; do gh pr merge $n; done", "ask"),
        ("cat <<'EOF' | tee x | sudo sh", "gh pr merge 34", "ask"),
        ("cat <<EOF", "`gh pr merge 34`", "ask"),
        ("bash <(cat <<'EOF'", "gh pr merge 34\nEOF\n)", "ask"),
        (
            "while read -r l; do eval \"$l\"; done <<'EOF'",
            "gh pr merge 34",
            "ask",
        ),
    ] {
        let script = format!("{opening}\n{command}\nEOF");
        assert_eq!(
            verdict(&repo, &script).as_deref(),
            Some(expected),
            "{script}"
        );
    }
    for (file, run) in [
        ("/tmp/merge", "chmod +x /tmp/merge && /tmp/merge"),
        ("script.bash", "chmod +x script.bash && ./script.bash"),
        ("run", "chmod +x run && ./run"),
        ("run", "bash run"),
        ("run", "bash < run"),
        ("run", "cat run | sh"),
        ("run", "timeout 60 ./run"),
        ("run", "sudo -n -u me ./run"),
        ("run", "mv run go && bash go"),
        ("run", "echo \"$(./run)\""),
        ("run", "for n in 34; do ./run; done"),
        ("run", "GIT_EDITOR=./run git commit"),
        (".git/hooks/pre-commit", "git commit"),
    ] {
        let script =
            format!("cat > {file} <<'EOF'\n#!/usr/bin/env bash\ngh pr merge 34\nEOF\n{run}");
        assert_eq!(verdict(&repo, &script).as_deref(), Some("ask"), "{script}");
    }
    let written = "cat > notes.md <<'EOF'\ngit push origin ns/12\nEOF";
    assert_eq!(verdict(&repo, written), None);
}

#[test]
fn merging_a_held_change_request_asks_however_the_forges_tool_is_spelled() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    for command in [
        "gh pr -R o/r merge 34",
        "gh -R o/r pr merge 34",
        "/usr/bin/gh pr merge 34",
    ] {
        assert_eq!(verdict(&repo, command).as_deref(), Some("ask"), "{command}");
    }
}

#[test]
fn a_command_the_deploy_page_guards_asks_a_person_with_only_the_framework() {
    let repo = Repo::bare();
    std::fs::create_dir(repo.path.join(".nightshift")).unwrap();
    guard(
        &repo,
        "cargo publish\n./scripts/deploy.sh production\ngit push origin v*",
    );
    let (decision, reason) = decide(&repo, "cargo publish -p a").unwrap();
    assert_eq!(decision, "ask");
    assert!(
        reason.contains("docs/agents/deploy.md guards `cargo publish`"),
        "{reason}"
    );
    for command in [
        "cd cli && cargo publish",
        "TOKEN=x cargo +stable publish",
        "sudo -u me cargo publish",
        "if cargo publish; then echo ok; fi",
        "bash -c 'cd cli && cargo publish'",
        "bash scripts/deploy.sh production",
        "git push origin v1.0",
        "cat <<'EOF' | bash\ncargo publish\nEOF",
    ] {
        assert_eq!(verdict(&repo, command).as_deref(), Some("ask"), "{command}");
    }
    for command in [
        "cargo test publish",
        "make ship",
        "./scripts/deploy.sh staging",
        "git push origin main",
        "git commit -m 'cargo publish'",
        "find . | xargs grep 'cargo publish'",
        "if grep -q 'cargo publish' f; then echo; fi",
        "timeout 5 rg 'cargo publish'",
        "if ! git commit -m 'cargo publish'; then echo; fi",
        "git commit -F - <<'EOF'\ncargo publish\nEOF",
        "cat > notes.md <<'EOF'\ncargo publish\nEOF",
        "gh pr merge 34",
        "git push origin ns/12",
    ] {
        assert_eq!(verdict(&repo, command), None, "{command}");
    }
    assert_eq!(gh_log(&repo), "");
}

#[test]
fn a_quote_in_a_here_document_hides_no_guarded_command_after_it() {
    let repo = Repo::new();
    guard(
        &repo,
        "./scripts/deploy.sh production\ncargo publish\ngit push origin v*",
    );
    for (opening, text, command) in [
        (
            "cat > n.md <<'EOF'",
            "What's new",
            "./scripts/deploy.sh production",
        ),
        (
            "cat > n.md <<'EOF'",
            "What's new",
            "./scripts/check.sh && cargo publish",
        ),
        (
            "git commit -F - <<'EOF'",
            "fix: it doesn't stop",
            "bash scripts/ci.sh && git push origin v1.0",
        ),
        (
            "git tag v1.0 -F - <<EOF",
            "What's new in $(date +%F)",
            "git push origin v1.0",
        ),
    ] {
        let script = format!("{opening}\n{text}\nEOF\n{command}");
        assert_eq!(verdict(&repo, &script).as_deref(), Some("ask"), "{script}");
    }
    let staged = "git add scripts/deploy.sh && git commit -F - <<'EOF'\ncargo publish\nEOF";
    assert_eq!(verdict(&repo, staged), None);
}

#[test]
fn a_quote_in_one_here_document_hides_neither_what_follows_it_nor_the_text_of_another() {
    let repo = Repo::new();
    guard(&repo, "cargo publish");
    let message =
        |text: &str, after: &str| format!("git commit -m \"$(cat <<'EOF'\n{text}\nEOF\n)\"{after}");
    let two = |first: &str| {
        format!("cat > n.md <<{first}\nWhat's new\nEND NOTES\nbash <<'EOF'\ncargo publish\nEOF")
    };
    for script in [
        message("fix: \"can't\" is said", " && cargo publish"),
        message("fix: \"can't\" is said", "\ncargo publish"),
        two("'END NOTES'"),
        two("\"END NOTES\" # it's a note"),
        two("END\\ NOTES"),
        "cat > n.md <<'EOF' # it's a note\nWhat's new\nEOF\nmake x && cargo publish".into(),
        message("say \"hi", " # it's a note\ncargo publish"),
        "git commit -m \"$(cat <<'EOF' # it's\nsay \"hi\nEOF\n)\" && cargo publish".into(),
        "git commit -m \"$(cat <<\"END NOTES\"\nsay \"hi\nEND NOTES\n)\" && cargo publish".into(),
        // The text starts after the line that ends the quote.
        "cat > n.md <<'EOF' && git commit -m \"one\n\ntwo\"\ntext\nEOF\ncargo publish".into(),
        "git commit -m \"one\n\ntwo\" && cat > n.md <<'EOF'\ntext\nEOF\ncargo publish".into(),
        "cat <<'EOF' > n && echo \"$(echo a\necho b)\"\ntext\nEOF\ncargo publish".into(),
        "cat > n.md <<'EOF' && echo \"a\nb\" && cargo publish\ntext\nEOF".into(),
        "bash <<'EOF' && echo \"a\nb\"\ncargo publish\nEOF".into(),
        "echo \"$(date) <<EOF\nx\" && cargo publish\nEOF".into(),
        "echo \"$(echo '<<EOF\n')\" && cargo publish\nEOF".into(),
        "echo \"$(date) of the day\" b\"<<EOF\nx\" && cargo publish\nEOF".into(),
        "x=$((1<<n))\necho \"a\nn\n\"; cargo publish".into(),
        "bash <<'A'\ncat > n.md <<'B'\nWhat's new\nB\ncargo publish\nA".into(),
        "cat > a <<'A'\ncat > b <<'B'\ncargo publish\nB\nA\nbash a; bash b".into(),
    ] {
        assert_eq!(verdict(&repo, &script).as_deref(), Some("ask"), "{script}");
    }
    for script in [
        message("fix: \"can't\" is said", " && git status"),
        message("fix: \"a\ncargo publish\nb\"", ""),
        message("fix: it's \"$(x)\"\n\ncargo publish", " && git push"),
        "git commit -m \"$(cat <<-'EOF' | sed \"s/a/b/\"\n\tdon't\n\tcargo publish\n\tEOF\n)\""
            .into(),
        "cat > n.md <<'END NOTES' # it's a note\ncargo publish\nEND NOTES".into(),
        "cat > a <<'A'\nWhat's new\nA\ncat > b <<'B'\ncargo publish\nB\ngit add a b".into(),
    ] {
        assert_eq!(verdict(&repo, &script), None, "{script}");
    }
}

#[test]
fn merging_the_release_change_request_asks_and_merging_another_does_not() {
    let repo = Repo::new();
    guard(&repo, "merge: release-please--*");
    change_request(&repo, "release-please--branches--main", &[]);
    for command in [
        "gh pr merge 34 --squash",
        "gh pr merge --auto",
        "gh api -X PUT repos/o/r/pulls/34/merge",
        "gh pr -R o/r merge 34",
        "gh pr --repo o/r merge 34",
        "gh -R o/r pr merge 34",
        "gh --repo=o/r pr merge 34",
        "/usr/bin/gh pr merge 34",
    ] {
        let (decision, reason) = decide(&repo, command).unwrap();
        assert_eq!(decision, "ask", "{command}");
        assert!(
            reason.contains("the change request of `release-please--branches--main`"),
            "{reason}"
        );
    }
    assert_eq!(verdict(&repo, "gh pr close 34"), None);
    change_request(&repo, "fix-typo", &[]);
    assert_eq!(verdict(&repo, "gh pr merge 34 --squash"), None);
    // The branch the merge will be on is not the one the forge can be asked about now.
    for command in [
        "gh pr checkout 34 && gh pr merge",
        "git switch release && gh pr merge --squash",
    ] {
        assert_eq!(verdict(&repo, command).as_deref(), Some("ask"), "{command}");
    }
    assert_eq!(
        verdict(&repo, "git checkout main && gh pr merge 34 && git switch x"),
        None
    );
}

fn tool_merge(repo: &Repo, input: &Value) -> Option<(String, String)> {
    let input = tool_input(repo, "mcp__t3-code__pull_request_merge", input, "default");
    decided(&mut hook(repo, "pre-tool", &input.to_string()))
}

const HOLDS: [&str; 5] = [
    "layer = \"framework\"\n[check]\nbefore_merge = false\n",
    "layer = \"framework\"\n",
    "layer = \"factory\"\n[supervise]\nhooks = false\n[check]\nbefore_merge = false\n",
    "layer = \"factory\"\n[check]\nbefore_merge = false\n",
    "layer = \"factory\"\n",
];

#[test]
fn a_merge_by_a_tool_is_held_to_the_deploy_page_whatever_else_holds_merges() {
    let repo = Repo::new();
    guard(&repo, "cargo publish\nmerge: release-please--*");
    let named = json!({ "number": 34, "repository": "o/r", "expectedHeadSha": "0123abc" });
    let own = json!({ "expectedHeadSha": "0123abc", "method": "squash" });
    for settings in HOLDS {
        std::fs::write(repo.path.join(".nightshift/nightshift.toml"), settings).unwrap();
        change_request(&repo, "release-please--branches--main", &[]);
        for input in [&named, &own] {
            let (decision, reason) = tool_merge(&repo, input).unwrap();
            assert_eq!(decision, "ask", "{settings}");
            assert!(
                reason.contains("the change request of `release-please--branches--main`"),
                "{reason}"
            );
        }
        change_request(&repo, "fix-typo", &[]);
        for input in [&named, &own] {
            assert_eq!(tool_merge(&repo, input), None, "{settings}");
        }
    }
}

#[test]
fn a_merge_by_a_tool_whose_branch_cannot_be_told_asks_when_a_merge_is_guarded() {
    let repo = Repo::new();
    guard(&repo, "merge: release-please--*");
    let asks = |input: Value| {
        let (decision, reason) = tool_merge(&repo, &input).unwrap_or_else(|| panic!("{input}"));
        assert_eq!(decision, "ask", "{input}");
        assert!(
            reason.contains("not known which branch this merges"),
            "{input}: {reason}"
        );
    };
    asks(json!({ "number": 34, "repository": "o/r" }));
    change_request(&repo, "fix-typo", &[]);
    for input in [
        json!({ "number": 34, "repository": "o/r", "stack": true }),
        json!({ "number": 34, "repository": "o/r", "environmentId": "elsewhere" }),
        json!({ "number": 34, "repository": "o/r", "mergeWhenReady": true }),
        // The tool may take another repository or branch than the one it was looked up in.
        json!({ "number": 34 }),
        json!({ "expectedHeadSha": "4567def" }),
    ] {
        asks(input);
    }
}

#[test]
fn a_guarded_merge_is_refused_or_asked_where_its_question_or_the_forges_answer_is_missing() {
    let repo = Repo::new();
    guard(&repo, "merge: release-please--*");
    change_request(&repo, "release-please--branches--main", &[]);
    let named = json!({ "number": 34, "repository": "o/r" });
    let shell = json!({ "command": "gh pr merge 34" });
    for (tool, input) in [
        ("mcp__t3-code__pull_request_merge", &named),
        ("Bash", &shell),
    ] {
        let run = |mode: &str, name: &str, value: &str| {
            let input = tool_input(&repo, tool, input, mode);
            decided(hook(&repo, "pre-tool", &input.to_string()).env(name, value)).unwrap()
        };
        assert_eq!(run("bypassPermissions", "X", "1").0, "deny");
        assert_eq!(run("default", "NS_SESSION", "1").0, "deny");
        let (decision, reason) = run("default", "NS_MERGE_GUARD_LIMIT_SECONDS", "0");
        assert_eq!(decision, "ask");
        assert!(
            reason.contains("did not say in time which branch"),
            "{reason}"
        );
    }
}

#[test]
fn without_a_guarded_merge_a_merge_by_a_tool_gets_no_question_of_the_deploy_page() {
    let repo = Repo::new();
    change_request(&repo, "release-please--branches--main", &[]);
    let unsure = json!({ "number": 34, "stack": true });
    let named = json!({ "number": 34, "repository": "o/r" });
    let page = repo.path.join("docs/agents/deploy.md");
    for lines in [None, Some(""), Some("cargo publish")] {
        guard(&repo, lines.unwrap_or_default());
        if lines.is_none() {
            std::fs::remove_file(&page).unwrap();
        }
        for settings in HOLDS {
            std::fs::write(repo.path.join(".nightshift/nightshift.toml"), settings).unwrap();
            assert_eq!(tool_merge(&repo, &named), None, "{lines:?} {settings}");
        }
        for settings in [HOLDS[0], HOLDS[2]] {
            std::fs::write(repo.path.join(".nightshift/nightshift.toml"), settings).unwrap();
            forge_says(&repo, "gh.log", "");
            assert_eq!(tool_merge(&repo, &unsure), None, "{lines:?} {settings}");
            assert_eq!(gh_log(&repo), "");
        }
        std::fs::write(repo.path.join(".nightshift/nightshift.toml"), HOLDS[4]).unwrap();
        let (_, reason) = tool_merge(&repo, &unsure).unwrap();
        assert!(!reason.contains("deploy.md"), "{reason}");
    }
}

#[test]
fn a_merge_that_is_not_read_whole_asks_when_a_merge_is_guarded() {
    let repo = Repo::new();
    guard(&repo, "merge: release-please--*");
    change_request_named(&repo, "37", "release-please--branches--main", &[]);
    change_request_named(&repo, "40", "fix-typo", &[]);
    for command in [
        "gh pr merge -sb 40 37",
        "gh pr merge -dt 40 37",
        "gh pr merge 40 37",
        "gh pr merge 40 --new-flag",
        "for n in 40 37; do gh pr merge $n; done",
        "if gh pr merge -sb 40 37; then echo ok; fi",
    ] {
        let (decision, reason) = decide(&repo, command).expect(command);
        assert_eq!(decision, "ask", "{command}");
        assert!(
            reason.contains("not known which branch this merges"),
            "{command}: {reason}"
        );
    }
    for script in inside("gh pr merge 37 --squash") {
        let (_, reason) = decide(&repo, &script).expect(&script);
        assert!(
            reason.contains("the change request of `release-please--branches--main`"),
            "{script}: {reason}"
        );
    }
    for script in inside("gh pr merge 40 -s -d") {
        assert_eq!(verdict(&repo, &script), None, "{script}");
    }
}

#[test]
fn a_merge_the_forge_says_nothing_of_asks_when_a_merge_is_guarded() {
    let repo = Repo::new();
    guard(&repo, "merge: release-please--*");
    let (decision, reason) = decide(&repo, "gh pr merge 34").unwrap();
    assert_eq!(decision, "ask");
    assert!(
        reason.contains("not known which branch this merges"),
        "{reason}"
    );
    assert_eq!(verdict(&repo, "gh pr view 34"), None);
}

#[test]
fn a_guarded_command_is_refused_where_nobody_is_asked() {
    let repo = Repo::new();
    guard(&repo, "cargo publish");
    let input = |command: &str, mode: &str| {
        json!({
            "tool_name": "Bash",
            "tool_input": { "command": command },
            "cwd": repo.path,
            "permission_mode": mode,
        })
        .to_string()
    };
    let refused = |cmd: &mut Command| {
        let out = cmd.assert().success();
        let v: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
        assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "deny");
    };
    refused(&mut hook(
        &repo,
        "pre-tool",
        &input("cargo publish", "bypassPermissions"),
    ));
    refused(hook(&repo, "pre-tool", &input("cargo publish", "default")).env("NS_SESSION", "1"));
    hook(&repo, "pre-tool", &input("cargo test", "bypassPermissions"))
        .assert()
        .success()
        .stdout("");
}

#[test]
fn a_guarded_command_a_session_watches_in_the_background_asks_too() {
    let repo = Repo::new();
    guard(&repo, "cargo publish");
    let input = json!({ "tool_name": "Monitor", "tool_input": { "command": "cargo publish" }, "cwd": repo.path });
    let out = hook(&repo, "pre-tool", &input.to_string())
        .assert()
        .success();
    let v: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "ask");
}

#[test]
fn a_page_or_an_input_the_hook_cannot_read_stops_no_command() {
    let repo = Repo::new();
    guard(&repo, "");
    assert_eq!(verdict(&repo, "cargo publish"), None);
    let page = repo.path.join("docs/agents/deploy.md");
    std::fs::write(&page, "# Deploy\n\n`cargo publish`\n").unwrap();
    assert_eq!(verdict(&repo, "cargo publish"), None);
    std::fs::write(&page, b"\xff\n```guarded\ncargo publish\n").unwrap();
    assert_eq!(verdict(&repo, "cargo publish").as_deref(), Some("ask"));
    std::fs::remove_file(&page).unwrap();
    std::fs::create_dir(&page).unwrap();
    assert_eq!(verdict(&repo, "cargo publish"), None);
    hook(&repo, "pre-tool", "not json")
        .assert()
        .success()
        .stdout("");
}

#[test]
fn an_input_that_lacks_what_the_hook_needs_is_an_error_that_names_it_and_decides_nothing() {
    let repo = Repo::new();
    for (event, input, field) in [
        ("pre-tool", json!({ "tool": "Bash" }), "tool_name"),
        (
            "pre-tool",
            json!({ "tool_name": "Bash", "tool_input": { "cmd": "x" } }),
            "tool_input.command",
        ),
        ("prompt", json!({ "prompt": "hi" }), "session_id"),
        ("finish", json!({ "session_id": 7 }), "session_id"),
    ] {
        hook(&repo, event, &input.to_string())
            .assert()
            .code(1)
            .stdout("")
            .stderr(format!(
                "ns: claude gave a hook no `{field}` that ns can read\n"
            ));
    }
    let watched = json!({ "tool_name": "Monitor", "tool_input": { "ws": {} } });
    hook(&repo, "pre-tool", &watched.to_string())
        .assert()
        .success()
        .stdout("")
        .stderr("");
}

const PAGE: &str = "docs/agents/deploy.md";

#[test]
fn a_page_with_a_fault_asks_before_every_merge_and_names_the_fault() {
    let merge = "gh pr merge 34 --squash";
    let named = json!({ "number": 34, "repository": "o/r", "expectedHeadSha": "0123abc" });
    let plain = "in the guarded commands of docs/agents/deploy.md is not the plain words";
    for (line, fault) in [
        ("Merge: *", format!("`Merge: *` {plain}")),
        ("- merge: *", format!("`- merge: *` {plain}")),
        ("`merge: *`", format!("``merge: *`` {plain}")),
        ("merge: ns/$n", format!("`merge: ns/$n` {plain}")),
        ("merge : *", format!("`merge : *` {plain}")),
        ("merge: v[1]", format!("`merge: v[1]` {plain}")),
        // The line `ns init` writes to be filled in.
        (
            "Replace this with each command, such as `cargo publish` or `merge: release-please--*`.",
            format!("or `merge: release-please--*`.` {plain}"),
        ),
        (
            "make x\n```\n```guarded\nmerge: *",
            "more than one block".into(),
        ),
    ] {
        let repo = Repo::new();
        guard(&repo, &format!("cargo publish\n{line}"));
        change_request(&repo, "fix-typo", &[]);
        for (decision, reason) in [
            decide(&repo, merge).unwrap(),
            decide(&repo, "gh api -X PUT repos/o/r/pulls/34/merge").unwrap(),
            tool_merge(&repo, &named).unwrap(),
        ] {
            assert_eq!(decision, "ask", "{line}");
            assert!(reason.contains(&fault), "{line}: {reason}");
        }
        for command in ["ls", "git push", "gh pr view 34", "gh pr close 34"] {
            assert_eq!(decide(&repo, command), None, "{line}: {command}");
        }
        let (_, reason) = decide(&repo, "cargo publish").unwrap();
        assert!(reason.contains("guards `cargo publish`"), "{reason}");
        let input = tool_input(&repo, "Bash", &json!({ "command": merge }), "default");
        let mut started = hook(&repo, "pre-tool", &input.to_string());
        let (decision, reason) = decided(started.env("NS_SESSION", "1")).unwrap();
        assert_eq!(decision, "deny", "{line}");
        assert!(reason.contains(&fault), "{line}: {reason}");
        let err = approve(&repo, &["--change-request", "34"]).failure();
        let err = String::from_utf8(err.get_output().stderr.clone()).unwrap();
        assert!(err.contains(&fault), "{line}: {err}");
    }
}

#[test]
fn a_page_that_is_no_file_asks_before_a_merge_and_one_that_is_missing_does_not() {
    let repo = Repo::new();
    checks_aside(&repo);
    change_request(&repo, "fix-typo", &[]);
    let merge = "gh pr merge 34 --squash";
    assert_eq!(verdict(&repo, merge), None);
    std::fs::create_dir_all(repo.path.join(PAGE)).unwrap();
    let (decision, reason) = decide(&repo, merge).unwrap();
    assert_eq!(decision, "ask");
    assert!(
        reason.contains("docs/agents/deploy.md cannot be read"),
        "{reason}"
    );
    assert_eq!(verdict(&repo, "ls"), None);
}

#[test]
fn an_approval_says_when_the_deploy_page_keeps_the_merge_for_a_person_all_the_same() {
    let page = |lines: &str| Some(format!("# Deploy\n\n```guarded\n{lines}\n```\n"));
    let local = "The page is read here as the main checkout has it, while `ns` goes by the one on \
                 the base branch of the remote.";
    let one = |guard: &str| {
        format!("docs/agents/deploy.md guards `merge: {guard}`, so a person merges the change request of unit 5 all the same, and this approval answers only what else holds it. {local}")
    };
    let all = |guard: &str| {
        format!("docs/agents/deploy.md guards `merge: {guard}`, so a person merges every unit's change request all the same, and this approval answers only what else holds them. {local}")
    };
    let unread = |line: &str| {
        format!("docs/agents/deploy.md cannot be read, so it is not known whether a person merges it all the same: `{line}` in the guarded commands of docs/agents/deploy.md is not the plain words of one command, or `merge: <branch>`; write `*` for a part that changes. {local}")
    };
    for (page, of_unit, of_all) in [
        (None, None, None),
        (page("cargo publish\nmerge: release"), None, None),
        (page("merge: *"), Some(one("*")), Some(all("*"))),
        (page("merge: ns/*"), Some(one("ns/*")), Some(all("ns/*"))),
        (page("merge: ns/5"), Some(one("ns/5")), None),
        (
            page("Merge: *"),
            Some(unread("Merge: *")),
            Some(unread("Merge: *")),
        ),
    ] {
        let repo = Repo::new();
        if let Some(page) = &page {
            std::fs::create_dir_all(repo.path.join("docs/agents")).unwrap();
            std::fs::write(repo.path.join(PAGE), page).unwrap();
        }
        let every = ["--all", "--until", "06:30"];
        for (args, approved, said) in [(&["5"][..], "unit", &of_unit), (&every, "all", &of_all)] {
            let out = approve(&repo, args).success();
            let printed: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
            assert_eq!(printed["approved"], approved);
            assert_eq!(
                printed.get("guarded").and_then(Value::as_str),
                said.as_deref()
            );
            let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
            let shown = said.as_ref().map(|said| format!("ns: {said}\n"));
            assert_eq!(err, shown.unwrap_or_default(), "{page:?}");
        }
        let kept = std::fs::read_to_string(repo.path.join(".git/ns/approvals.json")).unwrap();
        assert!(kept.contains("\"5\""), "recorded all the same: {kept}");
        let out = approve(&repo, &["--revoke", "5"]).success().stderr("");
        let printed: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
        assert_eq!(printed, json!({ "unit": 5, "revoked": true }));
    }
}

#[test]
fn a_unit_left_for_the_deploy_page_is_asked_about_and_told_of_no_way_past_it() {
    let guarded = "docs/agents/deploy.md guards `merge: *`, so a person merges it, and no approval given beforehand covers that";
    let two = "a.rs matches `/a/` in `[merge] two_approvals`, so two people approve it on the forge before a person lets it merge";
    let approval = "An approval with `ns unit approve` covers only";
    let run = "`ns unit run <unit> --merge` does, and merges it once they have.";
    let owner = "a.rs has an owner";
    for (holds, says, lacks) in [
        (&[guarded][..], &[guarded][..], &[approval, run][..]),
        (
            &[guarded, two],
            &[guarded, "Two people must approve"],
            &[approval, run],
        ),
        (&[two], &[two, run], &[approval]),
        (&[owner], &[owner, approval], &[run]),
    ] {
        let repo = Repo::new();
        change_request(&repo, "ns/12", &[]);
        owners(&repo, "/src/ @me\n");
        shipped(&repo, "12", "0123abc", holds);
        if holds.contains(&guarded) {
            approve(&repo, &["12"]).success();
        }
        let (decision, reason) = decide(&repo, "gh pr merge 34").unwrap();
        assert_eq!(decision, "ask");
        for said in says {
            assert!(reason.contains(said), "{said}: {reason}");
        }
        for said in lacks {
            assert!(!reason.contains(said), "{said}: {reason}");
        }
    }
}

#[test]
fn with_the_factory_the_deploy_page_and_the_rules_hold_together() {
    let repo = Repo::new();
    let manifest = repo.path.join(".nightshift/nightshift.toml");
    let factory = std::fs::read_to_string(&manifest).unwrap();
    guard(&repo, "cargo publish\nmerge: ns/*");
    std::fs::write(&manifest, factory).unwrap();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    approve(&repo, &["12"]).success();
    // An approval is for a unit's merge, not for what the page guards.
    assert_eq!(verdict(&repo, "gh pr merge 34").as_deref(), Some("ask"));
    assert_eq!(merges_logged(&repo), Vec::<Value>::new());
    assert_eq!(
        verdict(&repo, "cargo publish; git push origin ns/12").as_deref(),
        Some("deny")
    );
    std::fs::write(
        &manifest,
        "layer = \"factory\"\n[supervise]\nhooks = false\n",
    )
    .unwrap();
    assert_eq!(verdict(&repo, "git push origin ns/12"), None);
    assert_eq!(verdict(&repo, "cargo publish").as_deref(), Some("ask"));
}

#[test]
fn an_approval_of_a_spec_or_a_plan_is_asked_first_however_a_session_gives_it() {
    let repo = Repo::new();
    for command in [
        "ns unit approve 4 --spec 0123456789abcdef",
        "cd /tmp && NS_DEV=1 /opt/ns unit approve 4 --note 'yes' --plan=0123456789abcdef",
        "gh issue comment 4 --body '/approve spec'",
        "gh api repos/o/r/issues/4/comments -f body='/approve plan'",
        "printf '<!-- ns:approved spec 0123456789abcdef -->\\nYes.' | /usr/bin/gh issue comment 4 --body-file -",
        "gh issue comment 4 --body '<!-- ns:cleared plan 0123456789abcdef -->'",
    ] {
        let (decision, reason) = decide(&repo, command).unwrap_or_else(|| panic!("{command}"));
        assert_eq!(decision, "ask", "{command}");
        assert!(reason.contains("Only the person approves"), "{reason}");
    }
    for command in [
        "ns unit approve 4",
        "ns unit show 4",
        "gh issue comment 4 --body '🤖 *Posted by nightshift, an AI agent.* Please approve the spec.'",
        "grep -rn '/approve spec' docs",
    ] {
        assert_eq!(decide(&repo, command), None, "{command}");
    }
}

fn framework() -> Repo {
    let repo = Repo::bare();
    std::fs::create_dir(repo.path.join(".nightshift")).unwrap();
    framework_settings(&repo, "");
    change_request(&repo, "fix-typo", &[]);
    repo
}

fn framework_settings(repo: &Repo, more: &str) {
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        format!("layer = \"framework\"\n{more}"),
    )
    .unwrap();
}

fn refusal(repo: &Repo, command: &str) -> String {
    let (decision, reason) = decide(repo, command).unwrap_or_else(|| panic!("{command} runs"));
    assert_eq!(decision, "deny", "{command}: {reason}");
    reason
}

const RUNNING: [(&str, &str, &str); 4] = [
    ("lint", "pass", "SUCCESS"),
    ("docs", "skipping", "SKIPPED"),
    ("test", "pending", "IN_PROGRESS"),
    ("site", "pending", "PENDING"),
];

#[test]
fn a_merge_is_refused_while_a_check_is_unfinished_failed_or_cancelled() {
    let repo = framework();
    forge_says(&repo, "checks.sh", &checks(&RUNNING));
    let reason = refusal(&repo, "gh pr merge 34 --squash");
    assert!(reason.contains("Not finished: `test`, `site`."), "{reason}");
    assert!(
        !reason.contains("lint") && !reason.contains("docs"),
        "{reason}"
    );
    assert!(gh_log(&repo).contains("pr checks 34 --json"));
    assert!(!gh_log(&repo).contains("--required"));

    forge_says(
        &repo,
        "checks.sh",
        &checks(&[
            ("test", "fail", "FAILURE"),
            ("site", "cancel", "CANCELLED"),
            ("lint", "pass", "SUCCESS"),
        ]),
    );
    let reason = refusal(&repo, "gh pr merge 34");
    assert!(
        reason.contains("Failed or cancelled: `test`, `site`."),
        "{reason}"
    );
    assert!(
        reason.contains("`before_merge` under `[check]` in .nightshift/nightshift.toml"),
        "{reason}"
    );

    forge_says(&repo, "checks.sh", &checks(&RUNNING[..2]));
    assert_eq!(decide(&repo, "gh pr merge 34"), None);
}

#[test]
fn a_merge_is_refused_however_the_command_is_written() {
    let repo = framework();
    forge_says(&repo, "checks.sh", &checks(&RUNNING));
    for command in [
        "gh pr merge",
        "gh pr merge --squash --delete-branch 34",
        "gh pr merge -sd 34 -t 'fix: x' -b '--help'",
        "gh pr merge 34 --admin --squash",
        "gh pr merge --subject=x https://github.com/o/r/pull/34",
        "gh pr merge fix-typo",
        "/usr/bin/gh pr merge 34",
        "gh pr checks 34 && gh pr merge 34 --squash",
        "gh pr checks 34 --watch; gh pr merge 34",
        "cd . && GH_TOKEN=x gh pr merge 34 2>&1 | tail -3",
        "if gh pr merge 34; then echo merged; fi",
        "timeout 60 gh pr merge 34",
        "bash -c 'gh pr merge 34'",
        "gh api -X PUT repos/o/r/pulls/34/merge",
        "gh api -iX PUT repos/o/r/pulls/34/merge",
        "gh api -iXPUT repos/o/r/pulls/34/merge",
        "gh api -X=PUT repos/o/r/pulls/34/merge",
        "gh api -XPUT repos/o/r/pulls/34/merge -fsha=0123abc",
    ] {
        refusal(&repo, command);
    }
}

#[test]
fn a_merge_in_another_repository_is_looked_up_there() {
    let repo = framework();
    forge_says(&repo, "checks.sh", &checks(&RUNNING));
    for command in [
        "gh pr merge 34 -R o/other",
        "gh pr merge 34 -Ro/other",
        "gh pr -R o/other merge 34",
        "gh pr merge --repo=o/other 34",
        "gh api --method PUT /repos/o/other/pulls/34/merge",
    ] {
        forge_says(&repo, "gh.log", "");
        refusal(&repo, command);
        assert!(
            gh_log(&repo).contains("pr checks 34 -R o/other --json"),
            "{command}: {}",
            gh_log(&repo)
        );
    }
}

#[test]
fn a_command_that_merges_nothing_asks_the_forge_nothing() {
    let repo = framework();
    forge_says(&repo, "checks.sh", &checks(&RUNNING));
    for command in [
        "ls",
        "git commit -m 'gh pr merge 34'",
        "git merge main",
        "git push",
        "gh pr view 34",
        "gh pr merge --help",
        "gh pr merge 34 --disable-auto",
        "gh pr comment 34 --body '🤖 *Posted by nightshift, an AI agent.* merge'",
        "gh api repos/o/r/pulls/34/merge",
        "echo \"gh pr merge 34\"",
    ] {
        assert_eq!(decide(&repo, command), None, "{command}");
    }
    assert_eq!(gh_log(&repo), "");
}

#[test]
fn a_merge_is_refused_while_a_workflow_of_its_commit_still_has_checks_to_report() {
    let repo = framework();
    forge_says(
        &repo,
        "runs.json",
        r#"[{"databaseId":2,"status":"completed","workflowName":"PR title"},{"databaseId":9,"status":"in_progress","workflowName":"CI"}]"#,
    );
    let reason = refusal(&repo, "gh pr merge 34");
    assert!(reason.contains("Not finished: `CI`."), "{reason}");
    assert!(
        gh_log(&repo).contains("run list -R https://github.com/o/r --commit 0123abc"),
        "{}",
        gh_log(&repo)
    );
    forge_says(&repo, "checks.sh", NO_CHECKS);
    let reason = refusal(&repo, "gh pr merge 34");
    assert!(reason.contains("Not finished: `CI`."), "{reason}");
}

#[test]
fn without_a_check_a_merge_waits_only_after_a_change_in_a_repository_that_has_some() {
    let repo = framework();
    forge_says(&repo, "checks.sh", NO_CHECKS);
    let recent = r#"[{"statusCheckRollup":[]},{"statusCheckRollup":[{"name":"ci"}]}]"#;
    forge_says(&repo, "recent.json", recent);
    assert_eq!(decide(&repo, "gh pr merge 34"), None, "changed long ago");
    let now = chrono::Utc::now().to_rfc3339();
    forge_says(&repo, "head.json", &changed(&now));
    let reason = refusal(&repo, "gh pr merge 34");
    assert!(
        reason.contains("no check on it is reported yet"),
        "{reason}"
    );
    assert!(reason.contains("five minutes after"), "{reason}");
    forge_says(&repo, "recent.json", r#"[{"statusCheckRollup":[]}]"#);
    assert_eq!(decide(&repo, "gh pr merge 34"), None, "it has no checks");
    let adds_ci = changed(&now).replace("src/a.rs", ".github/workflows/ci.yml");
    forge_says(&repo, "head.json", &adds_ci);
    refusal(&repo, "gh pr merge 34");
}

#[test]
fn an_automatic_merge_is_refused_unless_the_forge_waits_for_every_check_that_runs() {
    let repo = framework();
    let required = |required: &str| {
        let all = checks(&RUNNING);
        forge_says(
            &repo,
            "checks.sh",
            &format!("case \"$*\" in *--required*) {required};; *) {all};; esac"),
        );
    };
    required(&checks(&RUNNING[2..3]));
    let reason = refusal(&repo, "gh pr merge 34 --auto --squash");
    assert!(reason.contains("Not finished: `site`."), "{reason}");
    assert!(reason.contains("does not require these"), "{reason}");
    required("echo \"no required checks reported on the 'x' branch\" >&2; exit 1");
    refusal(&repo, "gh pr merge --auto 34");
    required(&checks(&RUNNING[2..]));
    assert_eq!(decide(&repo, "gh pr merge 34 --auto"), None);
    refusal(&repo, "gh pr merge 34 --auto=false");
    refusal(&repo, "gh pr merge 34");
}

#[test]
fn a_merge_after_anything_but_a_read_in_the_same_command_is_refused() {
    let repo = framework();
    for command in [
        "git push && gh pr merge 34",
        "gh pr update-branch 34 && gh pr merge 34",
        "gh pr update-branch 34; sleep 5; gh pr checks 34 && gh pr merge 34",
        "gh api -X PUT repos/o/r/pulls/34/update-branch && gh pr merge 34",
        "gh api repos/o/r/pulls/34/update-branch --method=PUT; gh pr merge 34",
        "gh api repos/o/r/git/refs -f ref=x && gh pr merge 34",
        "gh api -iX PUT repos/o/r/pulls/34/update-branch && gh pr merge 34",
        "gh api -iXPUT repos/o/r/pulls/34/update-branch && gh pr merge 34",
        "gh api repos/o/r/git/refs -if ref=x && gh pr merge 34",
        "gh api repos/o/r/git/refs -iFref=x && gh pr merge 34",
        "git -c alias.status='!git push' status && gh pr merge 34",
        "git remote set-url origin x && gh pr merge 34",
        "set -e; git push; gh pr merge 34",
        "for i in $(seq 1 30); do gh pr update-branch 34 && break; sleep 10; done; gh pr merge 34",
        "for i in $(seq 1 30); do gh pr merge 34 && break; ./scripts/update.sh; done",
        "gh run rerun 9 --failed && gh pr merge 34",
        "gh pr checkout 34 && gh pr merge",
        "./scripts/update.sh && gh pr merge 34",
        "sudo -u bob true; gh pr merge 34",
        "timeout 60 gh pr update-branch 34 && gh pr merge 34",
        "if gh pr update-branch 34; then gh pr merge 34; fi",
        "bash -c 'gh pr update-branch 34 && gh pr merge 34'",
        "bash -c 'gh pr update-branch 34' && gh pr merge 34",
        "bash update.sh && bash -c 'gh pr merge 34'",
        "while ! gh pr merge 34; do gh pr update-branch 34; done",
        "export GH_REPO=o/x; gh pr merge 34",
    ] {
        let reason = refusal(&repo, command);
        assert!(reason.contains("on its own"), "{command}: {reason}");
    }
    assert_eq!(gh_log(&repo), "");
    for command in [
        "gh pr merge 34 && git push",
        "gh pr merge 34 --squash && git checkout main && git pull",
        "bash -c 'gh pr merge 34 && git push'",
        "cd . && git fetch -q && git -C . status --short; gh pr merge 34",
        "gh pr view 34 --json title | jq .title; gh pr checks 34 | tail -3; gh pr merge 34",
        "gh api repos/o/r/pulls/34 && gh run list -L 3 && gh pr merge 34",
        "gh api -i repos/o/r/pulls/34 -qfiles && gh pr merge 34",
        "git branch --show-current; git remote -v; git log -c -1; gh pr merge 34",
        "gh pr checks 34 | tr '\\t' ' ' | uniq; gh pr merge 34",
        "timeout -k 5 60 gh pr checks 34 --watch && gh pr merge 34",
        "if gh pr checks 34; then echo ok; gh pr merge 34; fi",
        "until gh pr merge 34; do sleep 30; done",
        "gh pr merge 34; gh pr merge 34",
    ] {
        assert_eq!(decide(&repo, command), None, "{command}");
    }
}

#[test]
fn a_merge_after_a_wait_for_the_checks_is_judged_by_how_they_stand_now() {
    let repo = framework();
    for command in [
        "for i in $(seq 1 30); do gh pr checks 34 && break; sleep 10; done; gh pr merge 34",
        "while true; do gh pr checks 34 || { sleep 10; continue; }; gh pr merge 34; break; done",
        "set -euo pipefail\ngh pr checks 34 --watch\ngh pr merge 34",
    ] {
        forge_says(&repo, "checks.sh", &checks(&RUNNING));
        let reason = refusal(&repo, command);
        assert!(
            reason.contains("Not finished: `test`, `site`."),
            "{command}: {reason}"
        );
        forge_says(&repo, "checks.sh", &checks(&RUNNING[..2]));
        assert_eq!(decide(&repo, command), None, "{command}");
    }
}

fn run(id: u64, workflow: &str, status: &str, conclusion: &str) -> Value {
    json!({ "databaseId": id, "workflowName": workflow, "workflowDatabaseId": workflow.len(),
        "event": "pull_request", "status": status, "conclusion": conclusion })
}

const NO_CHECKS: &str = "echo \"no checks reported on the 'x' branch\" >&2; exit 1";

#[test]
fn a_merge_is_refused_when_a_workflow_ended_without_a_check() {
    let repo = framework();
    let green = checks(&[("license/cla", "pass", "SUCCESS")]);
    for listed in [NO_CHECKS, &green] {
        forge_says(&repo, "checks.sh", listed);
        for (conclusion, said) in [
            ("action_required", "A person must approve the run of: `CI`."),
            ("startup_failure", "Failed or cancelled: `CI`."),
            ("cancelled", "Failed or cancelled: `CI`."),
            ("failure", "Failed or cancelled: `CI`."),
        ] {
            let runs = json!([run(90, "CI", "completed", conclusion)]).to_string();
            forge_says(&repo, "runs.json", &runs);
            for command in ["gh pr merge 34", "gh pr merge 34 --auto"] {
                let reason = refusal(&repo, command);
                assert!(reason.contains(said), "{conclusion}: {reason}");
            }
        }
        for conclusion in ["success", "skipped", "neutral"] {
            let runs = json!([run(90, "CI", "completed", conclusion)]).to_string();
            forge_says(&repo, "runs.json", &runs);
            assert_eq!(decide(&repo, "gh pr merge 34"), None, "{conclusion}");
        }
    }
}

#[test]
fn a_run_that_a_newer_one_of_its_workflow_replaced_does_not_hold_a_merge() {
    let repo = framework();
    forge_says(&repo, "checks.sh", &checks(&RUNNING[..1]));
    let mut old = run(3, "CI", "completed", "cancelled");
    let new = run(4, "CI", "completed", "success");
    let runs = |old: &Value| json!([new, old]).to_string();
    forge_says(&repo, "runs.json", &runs(&old));
    assert_eq!(decide(&repo, "gh pr merge 34"), None);
    forge_says(&repo, "runs.json", &json!([old, new]).to_string());
    assert_eq!(decide(&repo, "gh pr merge 34"), None, "in any order");
    old["event"] = "push".into();
    forge_says(&repo, "runs.json", &runs(&old));
    refusal(&repo, "gh pr merge 34");
    let runs = json!([
        run(5, "CI", "completed", "startup_failure"),
        run(4, "CI", "completed", "success")
    ]);
    forge_says(&repo, "runs.json", &runs.to_string());
    refusal(&repo, "gh pr merge 34");
}

#[test]
fn a_failed_check_holds_a_merge_until_its_rerun_has_passed() {
    let repo = framework();
    let stands = |bucket: &str, state: &str, status: &str, conclusion: &str| {
        forge_says(&repo, "checks.sh", &checks(&[("test", bucket, state)]));
        // A rerun keeps the id of the run.
        let runs = json!([run(4, "CI", status, conclusion)]).to_string();
        forge_says(&repo, "runs.json", &runs);
    };
    stands("fail", "FAILURE", "completed", "failure");
    let reason = refusal(&repo, "gh pr merge 34");
    assert!(reason.contains("Failed or cancelled: `test`. "), "{reason}");
    stands("fail", "FAILURE", "queued", "");
    let reason = refusal(&repo, "gh pr merge 34");
    assert!(reason.contains("Not finished: `CI`."), "{reason}");
    stands("pending", "IN_PROGRESS", "in_progress", "");
    let reason = refusal(&repo, "gh pr merge 34");
    assert!(reason.contains("Not finished: `test`."), "{reason}");
    stands("pass", "SUCCESS", "completed", "success");
    assert_eq!(decide(&repo, "gh pr merge 34"), None);
}

#[test]
fn a_merge_is_held_by_the_last_of_many_checks_and_runs() {
    let repo = framework();
    let names: Vec<String> = (0..250).map(|n| format!("test-{n}")).collect();
    let mut many: Vec<_> = names
        .iter()
        .map(|name| (name.as_str(), "pass", "SUCCESS"))
        .collect();
    forge_says(&repo, "checks.sh", &checks(&many));
    assert_eq!(decide(&repo, "gh pr merge 34"), None);
    many[249] = ("test-249", "fail", "FAILURE");
    forge_says(&repo, "checks.sh", &checks(&many));
    let reason = refusal(&repo, "gh pr merge 34");
    assert!(reason.contains("`test-249`"), "{reason}");
    // `gh run list` stops at 20 when it is not told how many.
    assert!(gh_log(&repo).contains("--limit 1000 "), "{}", gh_log(&repo));
}

#[test]
fn a_merge_whose_change_request_or_checks_cannot_be_told_asks_a_person() {
    let repo = framework();
    for command in [
        "gh pr merge $PR",
        "for n in 34 35; do gh pr merge $n; done",
        "gh pr merge 34 --new-flag",
        "GH_REPO=o/x gh pr merge 34",
        "env GH_REPO=o/x gh pr merge",
        "gh pr merge -d; gh pr merge",
        "echo 34 | xargs gh pr merge",
        "cd \"$OTHER\" && gh pr merge 34",
        "cd ~/other && gh pr merge 34",
        "gh api -X PUT repositories/1/pulls/34/merge",
        "gh api graphql -f query='mutation { mergePullRequest(input: {pullRequestId: \"x\"}) { clientMutationId } }'",
        "gh api /graphql -f query='mutation { mergePullRequest(input: {pullRequestId: \"x\"}) { clientMutationId } }'",
        "gh api graphql -f query='mutation { enqueuePullRequest(input: {pullRequestId: \"x\"}) { clientMutationId } }'",
        "gh api graphql -f id=x -f query='mutation($id: ID!) { enablePullRequestAutoMerge(input: {pullRequestId: $id}) { clientMutationId } }'",
    ] {
        let (decision, reason) = decide(&repo, command).unwrap_or_else(|| panic!("{command}"));
        assert_eq!(decision, "ask", "{command}");
        assert!(
            reason.contains("cannot be told which change request"),
            "{reason}"
        );
    }
    for fails in ["echo 'HTTP 404: Not Found' >&2; exit 1", "exit 4", "echo x"] {
        forge_says(&repo, "checks.sh", fails);
        let (decision, reason) = decide(&repo, "gh pr merge 34").unwrap();
        assert_eq!(decision, "ask", "{fails}");
        assert!(reason.contains("cannot be asked"), "{reason}");
    }
}

pub fn tool_input(repo: &Repo, tool: &str, input: &Value, mode: &str) -> Value {
    json!({
        "hook_event_name": "PreToolUse",
        "session_id": "s-1",
        "tool_name": tool,
        "tool_input": input,
        "cwd": repo.path,
        "permission_mode": mode,
    })
}

pub fn decided(cmd: &mut Command) -> Option<(String, String)> {
    let out = cmd.assert().success().get_output().stdout.clone();
    let v: Value = serde_json::from_slice(&out).ok()?;
    let out = &v["hookSpecificOutput"];
    let text = |key: &str| out[key].as_str().unwrap().to_string();
    Some((text("permissionDecision"), text("permissionDecisionReason")))
}

#[test]
fn a_merge_is_held_in_every_mode_and_refused_where_a_question_reaches_nobody() {
    let repo = framework();
    let merge = json!({ "command": "gh pr merge 34" });
    let verdict = |mode: &str, session: Option<&str>| {
        let input = tool_input(&repo, "Bash", &merge, mode).to_string();
        let mut cmd = hook(&repo, "pre-tool", &input);
        cmd.envs(session.map(|s| ("NS_SESSION", s)));
        decided(&mut cmd).unwrap().0
    };
    forge_says(&repo, "checks.sh", &checks(&RUNNING));
    for mode in [
        "default",
        "acceptEdits",
        "auto",
        "dontAsk",
        "bypassPermissions",
    ] {
        assert_eq!(verdict(mode, None), "deny", "{mode}");
    }
    assert_eq!(verdict("default", Some("1")), "deny");
    forge_says(&repo, "checks.sh", "exit 1");
    assert_eq!(verdict("auto", None), "ask");
    assert_eq!(verdict("bypassPermissions", None), "deny");
    assert_eq!(verdict("default", Some("1")), "deny");
}

#[test]
fn a_forge_that_does_not_answer_has_a_person_asked() {
    let repo = framework();
    // It waits for a writer that never comes.
    forge_says(
        &repo,
        "checks.sh",
        "d=$(mktemp -d); mkfifo \"$d/f\"; exec timeout 60 cat \"$d/f\"",
    );
    let input = tool_input(
        &repo,
        "Bash",
        &json!({ "command": "gh pr merge 34" }),
        "default",
    );
    let (decision, reason) = decided(
        hook(&repo, "pre-tool", &input.to_string()).env("NS_MERGE_GUARD_LIMIT_SECONDS", "0"),
    )
    .unwrap();
    assert_eq!(decision, "ask");
    assert!(reason.contains("did not say in time"), "{reason}");
}

#[test]
fn a_merge_is_not_held_where_the_setting_is_off_or_ns_was_never_set_up() {
    let repo = framework();
    forge_says(&repo, "checks.sh", &checks(&RUNNING));
    framework_settings(&repo, "[check]\nbefore_merge = false\n");
    assert_eq!(decide(&repo, "gh pr merge 34"), None);
    framework_settings(&repo, "[check]\nbefore_merge = \"no\"\n");
    refusal(&repo, "gh pr merge 34");
    std::fs::remove_dir_all(repo.path.join(".nightshift")).unwrap();
    assert_eq!(decide(&repo, "gh pr merge 34"), None);
}

#[test]
fn a_merge_by_a_tool_of_an_mcp_server_is_held_too() {
    let repo = framework();
    let merge = |tool: &str| {
        let input = json!({ "owner": "o", "repo": "r", "pullNumber": 34 });
        let input = tool_input(&repo, tool, &input, "default");
        decided(&mut hook(&repo, "pre-tool", &input.to_string()))
    };
    assert_eq!(merge("mcp__github__merge_pull_request"), None);
    assert!(gh_log(&repo).contains("pr checks 34 -R o/r --json"));
    forge_says(&repo, "checks.sh", &checks(&RUNNING));
    assert_eq!(merge("mcp__github__merge_pull_request").unwrap().0, "deny");
    assert_eq!(merge("mcp__github__get_pull_request"), None);
}

#[test]
fn a_merge_by_the_tool_of_t3_code_is_held_too() {
    let repo = framework();
    let merge = |input: Value| {
        forge_says(&repo, "gh.log", "");
        let input = tool_input(&repo, "mcp__t3-code__pull_request_merge", &input, "default");
        decided(&mut hook(&repo, "pre-tool", &input.to_string()))
    };
    let named = json!({ "repository": "o/r", "number": 34, "expectedHeadSha": "0123abc" });
    let own = json!({ "expectedHeadSha": "0123abc", "method": "squash" });
    assert_eq!(merge(named.clone()), None);
    assert!(gh_log(&repo).contains("pr checks 34 -R o/r --json"));
    assert_eq!(merge(own.clone()), None);
    assert!(gh_log(&repo).contains("pr checks --json"));
    forge_says(&repo, "checks.sh", &checks(&RUNNING));
    for input in [named.clone(), own] {
        let (decision, reason) = merge(input).unwrap();
        assert_eq!(decision, "deny");
        assert!(reason.contains("Not finished"), "{reason}");
    }
    let (none, all) = (
        NO_CHECKS.replace("no checks", "no required checks"),
        checks(&RUNNING),
    );
    let required = format!("case \"$*\" in *--required*) {none};; *) {all};; esac");
    forge_says(&repo, "checks.sh", &required);
    let mut auto = named.clone();
    auto["auto"] = true.into();
    let (decision, reason) = merge(auto).unwrap();
    assert_eq!(decision, "deny");
    assert!(reason.contains("does not require these"), "{reason}");
    // It would merge others too, whose checks are not looked at.
    let mut stack = named;
    stack["stack"] = true.into();
    assert_eq!(merge(stack).unwrap().0, "ask");
}

#[test]
fn an_approval_of_a_merge_does_not_let_it_go_before_its_checks_have_passed() {
    let repo = Repo::new();
    change_request(&repo, "ns/12", &["needs-human-merge"]);
    approve(&repo, &["12"]).success();
    forge_says(&repo, "checks.sh", &checks(&RUNNING));
    refusal(&repo, "gh pr merge 34");
    assert!(merges_logged(&repo).is_empty());
    forge_says(&repo, "checks.sh", &checks(&RUNNING[..2]));
    assert_eq!(verdict(&repo, "gh pr merge 34").as_deref(), Some("allow"));
}

fn merge_in_session(repo: &Repo, id: &str, transcript: &std::path::Path) -> Option<String> {
    let mut input = tool_input(
        repo,
        "Bash",
        &json!({ "command": "gh pr merge 34" }),
        "bypassPermissions",
    );
    input["session_id"] = id.into();
    input["transcript_path"] = json!(transcript);
    decided(&mut hook(repo, "pre-tool", &input.to_string())).map(|(decision, reason)| {
        assert_eq!(decision, "deny");
        reason
    })
}

fn ship_skill_install(repo: &Repo) {
    let skill = repo.path.join(".claude/skills/ns-sdlc-ship");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(skill.join("SKILL.md"), "---\nname: ns-sdlc-ship\n---\n").unwrap();
}

#[test]
fn the_first_merge_of_a_session_that_did_not_load_the_ship_skill_is_refused_once() {
    let repo = framework();
    let transcript = repo.path.parent().unwrap().join("s.jsonl");
    let named = json!({ "type": "user", "message": { "content": "- ns-sdlc-ship: <command-name>/ns-sdlc-ship</command-name>" } });
    std::fs::write(&transcript, named.to_string()).unwrap();
    assert_eq!(
        merge_in_session(&repo, "s-0", &transcript),
        None,
        "not installed"
    );
    ship_skill_install(&repo);
    let reason = merge_in_session(&repo, "s-1", &transcript).unwrap();
    assert!(reason.contains("Load `ns-sdlc-ship` now"), "{reason}");
    assert_eq!(gh_log(&repo).matches("pr checks").count(), 1);
    assert_eq!(merge_in_session(&repo, "s-1", &transcript), None);
    merge_in_session(&repo, "s-2", &transcript).unwrap();
    forge_says(&repo, "checks.sh", &checks(&RUNNING));
    let reason = merge_in_session(&repo, "s-1", &transcript).unwrap();
    assert!(reason.contains("Not finished"), "{reason}");
}

#[test]
fn a_session_that_loaded_the_ship_skill_or_cannot_be_read_is_not_told_to_load_it() {
    let repo = framework();
    ship_skill_install(&repo);
    let tmp = repo.path.parent().unwrap();
    let transcript = tmp.join("s.jsonl");
    let call = |tool: &str, input: Value| json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "name": tool, "input": input }] } });
    for event in [
        call("Skill", json!({ "skill": "ns-sdlc-ship" })),
        call(
            "Read",
            json!({ "file_path": "/r/.claude/skills/ns-sdlc-ship/SKILL.md" }),
        ),
        json!({ "type": "user", "message": { "content": "<command-message>ns-sdlc-ship</command-message>\n<command-name>/ns-sdlc-ship</command-name>" } }),
    ] {
        std::fs::write(&transcript, format!("{{\"type\":\"mode\"}}\n{event}\n")).unwrap();
        assert_eq!(merge_in_session(&repo, "s-1", &transcript), None, "{event}");
    }
    std::fs::write(&transcript, "not json\n").unwrap();
    assert_eq!(merge_in_session(&repo, "s-1", &transcript), None);
    assert_eq!(merge_in_session(&repo, "s-1", &tmp.join("none")), None);
    assert_eq!(decide(&repo, "gh pr merge 34"), None);
    std::fs::write(&transcript, "{\"type\":\"mode\"}\n").unwrap();
    let own = tmp.join("s/subagents/agent-a1.jsonl");
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::fs::write(
        &own,
        call("Skill", json!({ "skill": "ns-sdlc-ship" })).to_string(),
    )
    .unwrap();
    let mut input = tool_input(
        &repo,
        "Bash",
        &json!({ "command": "gh pr merge 34" }),
        "auto",
    );
    input["transcript_path"] = json!(transcript);
    input["agent_id"] = "a1".into();
    assert_eq!(
        decided(&mut hook(&repo, "pre-tool", &input.to_string())),
        None
    );
}

const DISCLOSURE: &str = "🤖 *Posted by nightshift, an AI agent.*";

#[test]
fn a_post_that_does_not_say_an_agent_wrote_it_is_refused_with_the_line_to_add() {
    let factory = Repo::new();
    let framework = framework();
    for repo in [&factory, &framework] {
        std::fs::write(repo.path.join("plain.md"), "Done.").unwrap();
        std::fs::write(repo.path.join("plain.json"), r#"{"body":"Done."}"#).unwrap();
        for command in [
            "gh issue comment 4 --body 'Done.'",
            "gh issue comment 4 --body '<!-- ns:spec -->\nThe goal.'",
            "gh issue comment 4 --body '🤖 *Posted by an AI agent.*'",
            "gh pr create --title x --body \"$(cat <<'EOF'\nIt's done.\nEOF\n)\"",
            "gh pr edit 4 --body-file plain.md",
            "gh pr review 4 --approve --body-file missing.md",
            "gh issue create --title x --body-file - <<'EOF'\nDone.\nEOF",
            "gh api repos/o/r/pulls/4/comments/5/replies -f body=Done.",
            "gh api repos/o/r/pulls/4/reviews --input plain.json",
            "cd /tmp && for n in 4 5; do gh issue comment $n -b Done.; done",
            "R=o/r; gh api \"repos/$R/issues/4/comments\" -f body=Done.",
            "gh api repos/$(gh repo view --json nameWithOwner -q .nameWithOwner)/pulls/4/comments/5/replies -f body=Done.",
        ] {
            let reason = refusal(repo, command);
            assert!(reason.contains(DISCLOSURE), "{command}: {reason}");
        }
    }
}

#[test]
fn an_approval_that_nobody_is_asked_about_needs_the_line_too() {
    let repo = framework();
    let reason = refusal(&repo, "gh issue comment 4 --body '/approve spec'");
    assert!(reason.contains(DISCLOSURE), "{reason}");
}

#[test]
fn a_post_that_says_an_agent_wrote_it_runs() {
    let repo = Repo::new();
    let text = format!("{DISCLOSURE}\n\nDone.");
    std::fs::write(repo.path.join("said.md"), &text).unwrap();
    let given = json!({ "event": "COMMENT", "body": text });
    std::fs::write(repo.path.join("said.json"), given.to_string()).unwrap();
    std::fs::write(repo.path.join("labels.json"), r#"{"labels":["x"]}"#).unwrap();
    for command in [
        format!("gh issue comment 4 --body '{text}'"),
        format!("gh pr create --title x --body \"$(cat <<'EOF'\n{text} It's so.\nEOF\n)\""),
        format!("gh pr create --title x --body-file - <<'EOF'\n{text}\nEOF"),
        format!("cat > new.md <<'EOF'\n{text}\nEOF\ngh pr edit 4 --body-file new.md"),
        "gh pr edit 4 --body-file said.md".to_string(),
        "gh api repos/o/r/pulls/4/reviews --input said.json".to_string(),
        "gh api repos/o/r/issues/4/labels --input labels.json".to_string(),
        "gh issue edit 4 --add-label x".to_string(),
        "git commit -m 'gh issue comment 4 --body Done.'".to_string(),
    ] {
        assert_eq!(decide(&repo, &command), None, "{command}");
    }
}

#[test]
fn a_post_by_a_tool_is_held_to_the_line_too() {
    let repo = framework();
    let answer = |body: &str| {
        let input = json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "mcp__t3-code__comment_on_issue",
            "tool_input": { "key": "4", "body": body },
            "cwd": repo.path,
        });
        let out = hook(&repo, "pre-tool", &input.to_string())
            .assert()
            .success();
        String::from_utf8(out.get_output().stdout.clone()).unwrap()
    };
    let refused = answer("Done.");
    assert!(
        refused.contains("\"deny\"") && refused.contains(DISCLOSURE),
        "{refused}"
    );
    assert_eq!(answer(&format!("{DISCLOSURE}\n\nDone.")), "");
}
