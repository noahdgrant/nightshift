use crate::common::{script, Repo};

use assert_cmd::Command;

fn unit(number: u64, labels: &[&str], association: &str) -> String {
    let labels: Vec<_> = labels
        .iter()
        .map(|l| format!(r#"{{"name":"{l}"}}"#))
        .collect();
    format!(
        r#"{{"number":{number},"title":"unit {number}","body":"","labels":[{}],"author_association":"{association}"}}"#,
        labels.join(",")
    )
}

/// How the fake `claude` starts: it passes the risk of every change, and goes on for a triage.
const RISK: &str = r#"case "$(cat)" in *"The risk of one change"*) echo 'RISK: PASS it is only text'; exit;; esac"#;

/// Runs `ns unit triage 4` with `extra` arguments. The fake `gh` knows unit 4, which
/// needs triage, and the fake `claude` answers `reply`.
fn triage(repo: &Repo, reply: &str, extra: &[&str]) -> assert_cmd::assert::Assert {
    triage_by(repo, reply, "OWNER", extra)
}

/// Like [`triage`], with the unit's author known to the forge as `association` when it is read.
fn triage_by(
    repo: &Repo,
    reply: &str,
    association: &str,
    extra: &[&str],
) -> assert_cmd::assert::Assert {
    crate::run::codeowners_set(repo, "/owned/ @ann\n");
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let read = unit(4, &["status:needs-triage"], association);
    script(
        &bin,
        "gh",
        &format!(
            r#"echo "$@" >> "{bin}/gh.log"
case "$1 $2" in
"api --paginate") echo '[[]]';;
"api repos/{{owner}}/{{repo}}/issues/4") echo '{read}';;
"api orgs/{{owner}}/issue-types") cat "{bin}/types.json";;
"api --method") if [ -f "{bin}/patch-fails" ]; then echo denied >&2; exit 1; fi;;
"issue comment") if [ -f "{bin}/comment-fails" ]; then echo denied >&2; exit 1; fi;;
esac"#,
            bin = bin.display()
        ),
    );
    script(
        &bin,
        "claude",
        &format!(
            "{RISK}\necho \"$*\" >> \"{bin}/claude.args\"\ncat <<'EOF'\n{reply}\nEOF",
            bin = bin.display()
        ),
    );
    Command::cargo_bin("ns")
        .unwrap()
        .args(["unit", "triage", "4"])
        .args(extra)
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path)
        .assert()
}

/// Gives the repository the native types in `json`, as the forge lists them for an organization.
fn native_types(repo: &Repo, json: &str) {
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("types.json"), json).unwrap();
}

const ALL_NATIVE: &str = r#"[{"name":"Task"},{"name":"Bug"},{"name":"Feature"}]"#;

fn gh_log(repo: &Repo) -> String {
    std::fs::read_to_string(repo.path.parent().unwrap().join("bin/gh.log")).unwrap()
}

#[test]
fn a_unit_triaged_to_build_is_made_ready_and_gets_a_comment_with_the_reason() {
    let repo = Repo::new();
    let reply = "Clear and small.\n\nLABELS: type:feat, priority:high\nTOUCHES: thing.txt (new)\nROUTE: build";
    let out = triage(&repo, reply, &[]).success();
    let event: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(event["unit"], 4);
    assert_eq!(event["route"], "build");
    assert_eq!(event["why"], "Clear and small.");
    let log = gh_log(&repo);
    assert!(
        log.contains(
            "issue edit 4 --add-label type:feat,priority:high,status:ready-for-agent --remove-label status:needs-triage"
        ),
        "{log}"
    );
    assert!(!log.contains("issue close"), "{log}");
    let body = comment(&repo);
    assert!(
        body.starts_with("🤖 *Posted by nightshift, an AI agent.*\n\n"),
        "{body}"
    );
    assert!(body.contains("**build**"), "{body}");
    assert!(body.contains("Clear and small."), "{body}");
}

#[test]
fn without_native_types_the_type_is_a_label_and_no_type_is_set() {
    let repo = Repo::new();
    triage(
        &repo,
        "Ok.\nLABELS: type:feat\nTOUCHES: thing.txt (new)\nROUTE: build",
        &[],
    )
    .success();
    let log = gh_log(&repo);
    assert!(log.contains("--add-label type:feat,"), "{log}");
    assert!(!log.contains("PATCH"), "{log}");
}

#[test]
fn a_failed_lookup_of_native_types_means_labels() {
    let repo = Repo::new();
    triage(
        &repo,
        "Ok.\nLABELS: type:fix\nTOUCHES: thing.txt (new)\nROUTE: build",
        &[],
    )
    .success();
    let log = gh_log(&repo);
    assert!(log.contains("orgs/{owner}/issue-types"), "{log}");
    assert!(log.contains("--add-label type:fix,"), "{log}");
}

#[test]
fn with_native_types_feat_is_a_feature_without_a_label() {
    let repo = Repo::new();
    native_types(&repo, ALL_NATIVE);
    triage(
        &repo,
        "Ok.\nLABELS: type:feat, priority:high\nTOUCHES: thing.txt (new)\nROUTE: build",
        &[],
    )
    .success();
    let log = gh_log(&repo);
    assert!(
        log.contains("--add-label priority:high,status:ready-for-agent "),
        "{log}"
    );
    assert!(!log.contains("type:feat"), "{log}");
    assert!(
        log.contains("api --method PATCH repos/{owner}/{repo}/issues/4 -f type=Feature"),
        "{log}"
    );
}

#[test]
fn with_native_types_fix_is_a_bug_without_a_label() {
    let repo = Repo::new();
    native_types(&repo, ALL_NATIVE);
    triage(
        &repo,
        "Ok.\nLABELS: type:fix\nTOUCHES: thing.txt (new)\nROUTE: build",
        &[],
    )
    .success();
    let log = gh_log(&repo);
    assert!(!log.contains("type:fix"), "{log}");
    assert!(log.contains("-f type=Bug"), "{log}");
}

#[test]
fn with_native_types_another_type_is_a_task_and_keeps_its_label() {
    let repo = Repo::new();
    native_types(&repo, ALL_NATIVE);
    triage(
        &repo,
        "Ok.\nLABELS: type:refactor\nTOUCHES: thing.txt (new)\nROUTE: build",
        &[],
    )
    .success();
    let log = gh_log(&repo);
    assert!(log.contains("--add-label type:refactor,"), "{log}");
    assert!(log.contains("-f type=Task"), "{log}");
}

#[test]
fn a_failed_native_type_set_leaves_the_unit_untouched() {
    let repo = Repo::new();
    native_types(&repo, ALL_NATIVE);
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::write(bin.join("patch-fails"), "").unwrap();
    triage(&repo, "Ok.\nLABELS: type:feat\nROUTE: wontfix", &[]).failure();
    let log = gh_log(&repo);
    assert!(!log.contains("issue edit"), "{log}");
    assert!(!log.contains("issue close"), "{log}");
}

#[test]
fn a_native_type_the_organization_removed_falls_back_to_the_label() {
    let repo = Repo::new();
    native_types(&repo, r#"[{"name":"Task"},{"name":"Bug"}]"#);
    triage(
        &repo,
        "Ok.\nLABELS: type:feat\nTOUCHES: thing.txt (new)\nROUTE: build",
        &[],
    )
    .success();
    let log = gh_log(&repo);
    assert!(log.contains("--add-label type:feat,"), "{log}");
    assert!(!log.contains("PATCH"), "{log}");
}

#[test]
fn a_wontfix_unit_is_closed() {
    let repo = Repo::new();
    triage(
        &repo,
        "Already done.\nLABELS: type:chore\nROUTE: wontfix",
        &[],
    )
    .success();
    let log = gh_log(&repo);
    assert!(
        log.contains("--add-label type:chore,status:wontfix"),
        "{log}"
    );
    assert!(log.contains("issue close 4 --reason not planned"), "{log}");
}

#[test]
fn an_answer_ns_cannot_use_leaves_the_unit_as_it_was() {
    let repo = Repo::new();
    for reply in [
        "No route line.",
        "Text.\nLABELS: status:ready-for-agent\nTOUCHES: thing.txt (new)\nROUTE: build",
    ] {
        triage(&repo, reply, &[]).failure();
        let log = gh_log(&repo);
        assert!(!log.contains("issue edit"), "{log}");
    }
}

#[test]
fn a_unit_whose_author_turns_out_not_to_be_on_the_team_is_not_triaged() {
    let repo = Repo::new();
    triage_by(
        &repo,
        "Text.\nTOUCHES: thing.txt (new)\nROUTE: build",
        "NONE",
        &[],
    )
    .failure();
    let log = gh_log(&repo);
    assert!(
        !log.contains("issue comment") && !log.contains("issue edit"),
        "{log}"
    );
}

/// Runs `ns unit triage` with `extra` arguments against a fake `gh` that lists units 7 and 8 as
/// untriaged, 9 as ready and 6 as the one a stranger filed, and a fake `claude` that answers
/// `reply` to every unit.
fn triage_many(repo: &Repo, reply: &str, extra: &[&str]) -> assert_cmd::assert::Assert {
    crate::run::codeowners_set(repo, "/owned/ @ann\n");
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let list = [
        unit(8, &[], "OWNER"),
        unit(7, &["status:needs-triage"], "OWNER"),
        unit(9, &["status:ready-for-agent"], "OWNER"),
        unit(6, &[], "NONE"),
    ]
    .join(",");
    script(
        &bin,
        "gh",
        &format!(
            r#"echo "$@" >> "{bin}/gh.log"
case "$*" in */comments*) echo '[[]]'; exit 0;; esac
case "$1 $2" in
"api --paginate") echo '[[{list}]]';;
"api repos/{{owner}}/{{repo}}/issues/7") echo '{seven}';;
"api repos/{{owner}}/{{repo}}/issues/8") echo '{eight}';;
esac"#,
            bin = bin.display(),
            seven = unit(7, &["status:needs-triage"], "OWNER"),
            eight = unit(8, &[], "OWNER"),
        ),
    );
    script(
        &bin,
        "claude",
        &format!("{RISK}\ncat <<'EOF'\n{reply}\nEOF"),
    );
    Command::cargo_bin("ns")
        .unwrap()
        .args(["unit", "triage"])
        .args(extra)
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path)
        .assert()
}

fn triaged(out: &assert_cmd::assert::Assert) -> Vec<u64> {
    String::from_utf8(out.get_output().stdout.clone())
        .unwrap()
        .lines()
        .map(|l| {
            serde_json::from_str::<serde_json::Value>(l).unwrap()["unit"]
                .as_u64()
                .unwrap()
        })
        .collect()
}

#[test]
fn without_a_unit_the_first_untriaged_unit_is_triaged() {
    let repo = Repo::new();
    let out = triage_many(&repo, "Text.\nTOUCHES: thing.txt (new)\nROUTE: build", &[]).success();
    assert_eq!(triaged(&out), [7]);
}

#[test]
fn max_units_triages_that_many_untriaged_units_in_order() {
    let repo = Repo::new();
    let out = triage_many(
        &repo,
        "Text.\nTOUCHES: thing.txt (new)\nROUTE: build",
        &["--max-units", "2"],
    )
    .success();
    assert_eq!(triaged(&out), [7, 8]);
    let log = gh_log(&repo);
    assert!(
        !log.contains("issue edit 9") && !log.contains("issue edit 6"),
        "{log}"
    );
}

#[test]
fn all_triages_every_untriaged_unit() {
    let repo = Repo::new();
    let out = triage_many(
        &repo,
        "Text.\nTOUCHES: thing.txt (new)\nROUTE: build",
        &["--all"],
    )
    .success();
    assert_eq!(triaged(&out), [7, 8]);
}

#[test]
fn a_unit_that_cannot_be_triaged_does_not_stop_the_others() {
    let repo = Repo::new();
    let out = triage_many(&repo, "No route line.", &["--all"]).failure();
    let log = gh_log(&repo);
    assert!(!log.contains("issue edit"), "{log}");
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(
        err.contains("unit 7 was not triaged") && err.contains("unit 8 was not triaged"),
        "{err}"
    );
}

#[test]
fn a_unit_number_cannot_be_combined_with_a_count() {
    let repo = Repo::new();
    triage_many(
        &repo,
        "Text.\nTOUCHES: thing.txt (new)\nROUTE: build",
        &["7", "--all"],
    )
    .failure();
    triage_many(
        &repo,
        "Text.\nTOUCHES: thing.txt (new)\nROUTE: build",
        &["7", "--max-units", "2"],
    )
    .failure();
}

#[test]
fn all_and_a_count_exclude_each_other() {
    let repo = Repo::new();
    triage_many(
        &repo,
        "Text.\nTOUCHES: thing.txt (new)\nROUTE: build",
        &["--all", "--max-units", "2"],
    )
    .failure();
}

/// Runs `ns unit triage 4` against a fake `gh` where units 4, 3 and 5 are open and issue 6 is closed,
/// and a fake `claude` that answers `reply`. `list` and `post` are shell commands that stand for
/// the forge's answer to listing the open units and to recording a blocker.
fn triage_blocked(repo: &Repo, reply: &str, list: &str, post: &str) -> assert_cmd::assert::Assert {
    crate::run::codeowners_set(repo, "/owned/ @ann\n");
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    script(
        &bin,
        "gh",
        &format!(
            r#"echo "$@" >> "{bin}/gh.log"
case "$*" in */comments*) echo '[[]]'; exit 0;; esac
case "$1 $2" in
"api repos/{{owner}}/{{repo}}/issues/4") echo '{four}';;
"api repos/{{owner}}/{{repo}}/issues/3") echo '{{"id":333,"number":3}}';;
"api repos/{{owner}}/{{repo}}/issues/5") echo '{{"id":555,"number":5}}';;
"api --paginate") {list};;
"api --method") {post};;
esac"#,
            bin = bin.display(),
            four = unit(4, &["status:needs-triage"], "OWNER"),
        ),
    );
    script(
        &bin,
        "claude",
        &format!("{RISK}\ncat <<'EOF'\n{reply}\nEOF"),
    );
    Command::cargo_bin("ns")
        .unwrap()
        .args(["unit", "triage", "4"])
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path)
        .assert()
}

fn open_units() -> String {
    format!(
        "echo '[[{}]]'",
        [
            unit(4, &[], "OWNER"),
            unit(3, &[], "OWNER"),
            unit(5, &[], "OWNER")
        ]
        .join(",")
    )
}

fn blocked_by(out: &assert_cmd::assert::Assert) -> serde_json::Value {
    let event: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    event["blocked_by"].clone()
}

fn stderr(out: &assert_cmd::assert::Assert) -> String {
    String::from_utf8(out.get_output().stderr.clone()).unwrap()
}

#[test]
fn each_listed_blocker_is_recorded_and_printed() {
    let repo = Repo::new();
    let out = triage_blocked(
        &repo,
        "Needs two others.\nBLOCKED_BY: 3, 5\nTOUCHES: thing.txt (new)\nROUTE: build",
        &open_units(),
        "true",
    )
    .success();
    assert_eq!(blocked_by(&out), serde_json::json!([3, 5]));
    let log = gh_log(&repo);
    for (blocker, id) in [(3, 333), (5, 555)] {
        let post = format!(
            "api --method POST repos/{{owner}}/{{repo}}/issues/4/dependencies/blocked_by -F issue_id={id}"
        );
        assert!(log.contains(&post), "blocker {blocker}: {log}");
    }
}

#[test]
fn a_reply_without_blockers_records_none() {
    let repo = Repo::new();
    let out = triage_blocked(
        &repo,
        "Alone.\nTOUCHES: thing.txt (new)\nROUTE: build",
        &open_units(),
        "true",
    )
    .success();
    assert_eq!(blocked_by(&out), serde_json::json!([]));
    assert!(!gh_log(&repo).contains("dependencies"), "{}", gh_log(&repo));
}

#[test]
fn the_unit_itself_a_closed_issue_and_an_unknown_number_are_ignored_with_a_note() {
    let repo = Repo::new();
    let out = triage_blocked(
        &repo,
        "Text.\nBLOCKED_BY: 4, 6, 99, 3\nTOUCHES: thing.txt (new)\nROUTE: build",
        &open_units(),
        "true",
    )
    .success();
    assert_eq!(blocked_by(&out), serde_json::json!([3]));
    let (err, log) = (stderr(&out), gh_log(&repo));
    assert!(err.contains("unit 4 cannot be blocked by itself"), "{err}");
    assert!(err.contains("unit 6 is not an open unit"), "{err}");
    assert!(err.contains("unit 99 is not an open unit"), "{err}");
    assert_eq!(log.matches("dependencies").count(), 1, "{log}");
}

#[test]
fn a_blocker_that_is_already_recorded_is_not_an_error() {
    let repo = Repo::new();
    let out = triage_blocked(
        &repo,
        "Text.\nBLOCKED_BY: 3\nTOUCHES: thing.txt (new)\nROUTE: build",
        &open_units(),
        "echo 'Dependency already exists (HTTP 422)' >&2; exit 1",
    )
    .success();
    assert_eq!(blocked_by(&out), serde_json::json!([3]));
}

#[test]
fn a_blocker_the_forge_refuses_is_noted_and_the_triage_still_succeeds() {
    let repo = Repo::new();
    let out = triage_blocked(
        &repo,
        "Text.\nBLOCKED_BY: 3, 5\nTOUCHES: thing.txt (new)\nROUTE: build",
        &open_units(),
        "case \"$*\" in *issue_id=333*) echo 'HTTP 500' >&2; exit 1;; esac",
    )
    .success();
    assert_eq!(blocked_by(&out), serde_json::json!([5]));
    assert!(
        stderr(&out).contains("not recorded as blocked by 3"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn when_the_open_units_cannot_be_listed_nothing_is_recorded_and_the_triage_still_succeeds() {
    let repo = Repo::new();
    let out = triage_blocked(
        &repo,
        "Text.\nBLOCKED_BY: 3\nTOUCHES: thing.txt (new)\nROUTE: build",
        "echo 'HTTP 500' >&2; exit 1",
        "true",
    )
    .success();
    assert_eq!(blocked_by(&out), serde_json::json!([]));
    assert!(
        stderr(&out).contains("was not recorded as blocked"),
        "{}",
        stderr(&out)
    );
    assert!(!gh_log(&repo).contains("dependencies"));
}

fn claude_args(repo: &Repo) -> String {
    std::fs::read_to_string(repo.path.parent().unwrap().join("bin/claude.args")).unwrap()
}

const BUILD_REPLY: &str = "Small.\n\nLABELS: type:feat\nTOUCHES: thing.txt (new)\nROUTE: build";

#[test]
fn triage_uses_no_model_without_a_model_table() {
    let repo = Repo::new();
    triage(&repo, BUILD_REPLY, &[]).success();
    assert!(!claude_args(&repo).contains("--model"));
}

#[test]
fn triage_uses_its_own_model_then_the_default_and_the_option_beats_both() {
    let repo = Repo::new();
    crate::run::set_manifest(&repo, "[model]\ndefault = \"sonnet\"\nbuild = \"opus\"\n");
    triage(&repo, BUILD_REPLY, &[]).success();
    assert!(claude_args(&repo).contains("--model sonnet"));

    let repo = Repo::new();
    crate::run::set_manifest(&repo, "[model]\ndefault = \"sonnet\"\ntriage = \"haiku\"\n");
    triage(&repo, BUILD_REPLY, &[]).success();
    assert!(claude_args(&repo).contains("--model haiku"));

    let repo = Repo::new();
    crate::run::set_manifest(&repo, "[model]\ndefault = \"sonnet\"\ntriage = \"haiku\"\n");
    triage(&repo, BUILD_REPLY, &["--model", "opus"]).success();
    assert!(claude_args(&repo).contains("--model opus"));
}

#[test]
fn triage_uses_its_effort_and_a_bad_one_runs_nothing() {
    let repo = Repo::new();
    crate::run::set_manifest(&repo, "[effort]\ntriage = \"low\"\n");
    triage(&repo, BUILD_REPLY, &[]).success();
    assert!(claude_args(&repo).contains("--effort low"));

    let repo = Repo::new();
    crate::run::set_manifest(&repo, "[effort]\ntriage = \"hgih\"\n");
    let err = stderr(&triage(&repo, BUILD_REPLY, &[]).failure());
    assert!(err.contains("effort.triage"), "{err}");
    assert!(!repo.path.parent().unwrap().join("bin/claude.args").exists());
}

#[test]
fn triage_with_a_bad_model_table_names_the_key_and_runs_nothing() {
    let repo = Repo::new();
    crate::run::set_manifest(&repo, "[model]\ntriage = 3\n");
    let out = triage(&repo, BUILD_REPLY, &[]).failure();
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(
        err.contains("model.triage") && err.contains("nightshift.toml"),
        "{err}"
    );
    assert!(!repo.path.parent().unwrap().join("bin/claude.args").exists());
}

/// The body of the comment `ns unit triage` posted on unit 4, from the fake `gh`'s log.
fn comment(repo: &Repo) -> String {
    let log = gh_log(repo);
    let start = log
        .find("issue comment 4 --body ")
        .unwrap_or_else(|| panic!("no comment on unit 4: {log}"));
    log[start + "issue comment 4 --body ".len()..].to_string()
}

#[test]
fn a_unit_routed_elsewhere_gets_a_comment_with_the_route_the_labels_and_the_reason() {
    let repo = Repo::new();
    let reply =
        "It does not say what done looks like.\n\nLABELS: type:feat, priority:high\nROUTE: define";
    triage(&repo, reply, &[]).success();
    let body = comment(&repo);
    assert!(body.contains("**define**"), "{body}");
    assert!(
        body.contains("`type:feat`, `priority:high`, `status:needs-define`"),
        "{body}"
    );
    assert!(
        body.contains("It does not say what done looks like."),
        "{body}"
    );
}

#[test]
fn the_comment_says_it_came_from_ns_triage_and_which_version() {
    let repo = Repo::new();
    triage(&repo, "Unclear.\nLABELS: type:fix\nROUTE: info", &[]).success();
    let body = comment(&repo);
    assert!(
        body.contains(&format!("`ns unit triage` {}", env!("CARGO_PKG_VERSION"))),
        "{body}"
    );
}

#[test]
fn a_native_type_is_named_in_the_comment() {
    let repo = Repo::new();
    native_types(&repo, ALL_NATIVE);
    triage(&repo, "Unclear.\nLABELS: type:fix\nROUTE: human", &[]).success();
    let body = comment(&repo);
    assert!(body.contains("type Bug"), "{body}");
    assert!(body.contains("`status:waiting-for-human`"), "{body}");
}

#[test]
fn a_wontfix_unit_is_commented_before_it_is_closed() {
    let repo = Repo::new();
    triage(
        &repo,
        "Already done.\nLABELS: type:chore\nROUTE: wontfix",
        &[],
    )
    .success();
    let log = gh_log(&repo);
    let (comment, close) = (
        log.find("issue comment 4").expect(&log),
        log.find("issue close 4").expect(&log),
    );
    assert!(comment < close, "{log}");
}

#[test]
fn a_unit_triaged_again_gets_a_new_comment_with_the_new_reason() {
    let repo = Repo::new();
    triage(&repo, "First reason.\nROUTE: define", &[]).success();
    triage(&repo, "Second reason.\nROUTE: info", &[]).success();
    let log = gh_log(&repo);
    assert_eq!(log.matches("issue comment 4 --body").count(), 2, "{log}");
    let (first, second) = (
        log.find("First reason.").expect(&log),
        log.find("Second reason.").expect(&log),
    );
    assert!(first < second, "{log}");
}

#[test]
fn a_comment_the_forge_refuses_is_noted_and_the_triage_still_succeeds() {
    let repo = Repo::new();
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("comment-fails"), "").unwrap();
    let out = triage(&repo, "Unclear.\nROUTE: define", &[]).success();
    let event: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(event["route"], "define");
    assert!(
        stderr(&out).contains("unit 4 got no comment with the reason"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn a_unit_triaged_again_to_build_gets_a_comment_with_the_new_route() {
    let repo = Repo::new();
    triage(
        &repo,
        "It does not say what done looks like.\nROUTE: define",
        &[],
    )
    .success();
    triage(
        &repo,
        "Now it says what done looks like.\nTOUCHES: thing.txt (new)\nROUTE: build",
        &[],
    )
    .success();
    let log = gh_log(&repo);
    let last = &log[log.rfind("issue comment 4 --body ").expect(&log)..];
    assert!(last.contains("**build**"), "{log}");
    assert!(last.contains("`status:ready-for-agent`"), "{log}");
    assert!(last.contains("Now it says what done looks like."), "{log}");
    assert!(!last.contains("does not say"), "{log}");
}

#[test]
fn a_unit_that_skips_the_spec_says_so_and_why_and_that_is_for_its_text_alone() {
    let repo = Repo::new();
    triage(&repo, "Small.\nTOUCHES: `a.rs` (new)\nROUTE: build", &[]).success();
    let body = comment(&repo);
    let line = crate::common::approval_line("cleared", "intent", &["unit 4", ""]);
    assert!(
        body.starts_with(&format!(
            "🤖 *Posted by nightshift, an AI agent.*\n\n{line}\n"
        )),
        "{body}"
    );
    assert!(
        body.contains("The spec is skipped") && body.contains("it is only text"),
        "{body}"
    );
}

#[test]
fn a_risky_unit_or_one_whose_files_are_not_named_cannot_skip_the_spec() {
    for (touches, why) in [
        (
            "TOUCHES: owned/a.rs (new), a.rs (new)\n",
            "owned/a.rs has an owner",
        ),
        (
            "TOUCHES: owned/a.rs (new)\nTOUCHES: a.rs (new)\n",
            "owned/a.rs has an owner",
        ),
        ("TOUCHES: a.rs\n", "no file a.rs"),
        ("TOUCHES: the parser\n", "is not the path of a file"),
        ("", "is not the path of a file"),
    ] {
        let repo = Repo::new();
        let reply = format!("Small.\n{touches}ROUTE: build");
        let out = triage(&repo, &reply, &[]).success();
        let event: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
        assert_eq!(event["route"], "define");
        let body = comment(&repo);
        assert!(
            body.contains("cannot skip the spec") && body.contains(why),
            "{body}"
        );
        assert!(!body.contains("ns:cleared"), "{body}");
        assert!(gh_log(&repo).contains("--add-label status:needs-define"));
    }
}
