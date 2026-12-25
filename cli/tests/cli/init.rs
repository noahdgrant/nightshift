use crate::common::{labels_json, script, Repo, LABEL_DESCRIPTIONS};

use assert_cmd::Command;

/// A `gh` that has the labels listed in `labels.json` next to it, and logs every call.
fn gh(repo: &Repo) -> std::path::PathBuf {
    let tmp = repo.path.parent().unwrap();
    let bin = tmp.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let have = tmp.join("labels.json");
    if !have.exists() {
        std::fs::write(&have, "[]").unwrap();
    }
    script(
        &bin,
        "gh",
        &format!(
            "echo \"$@\" >> \"{log}\"\ncase \"$1 $2\" in\n  \"label list\") cat \"{have}\";;\n  \"api orgs/{{owner}}/issue-types\") cat \"{types}\";;\n  \"label create\") if [ -e \"{fail}\" ]; then echo denied >&2; exit 1; fi;;\nesac\nexit 0",
            log = tmp.join("gh.log").display(),
            have = have.display(),
            fail = tmp.join("gh-fails").display(),
            types = tmp.join("types.json").display(),
        ),
    );
    bin
}

fn gh_log(repo: &Repo) -> String {
    std::fs::read_to_string(repo.path.parent().unwrap().join("gh.log")).unwrap_or_default()
}

fn init_cmd(repo: &Repo, dir: &std::path::Path) -> Command {
    let bin = gh(repo);
    let mut cmd = Command::cargo_bin("ns").unwrap();
    cmd.args(["init", "--factory", "--check", "true"])
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(dir);
    cmd
}

/// `ns init` for the framework alone, with a `gh` that logs any call made to it.
fn framework_cmd(repo: &Repo) -> Command {
    let bin = gh(repo);
    let mut cmd = Command::cargo_bin("ns").unwrap();
    cmd.args(["init", "--check", "true"])
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path);
    cmd
}

fn framework_in(repo: &Repo) -> serde_json::Value {
    let out = framework_cmd(repo).assert().success();
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

/// The paths of the files `git` sees as changes.
fn changes(repo: &Repo) -> Vec<String> {
    crate::common::git(&repo.path, &["status", "--porcelain", "-uall"])
        .lines()
        .map(|l| l[3..].to_string())
        .collect()
}

fn init_at(repo: &Repo, dir: &std::path::Path) -> serde_json::Value {
    let out = init_cmd(repo, dir).assert().success();
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

fn init_in(repo: &Repo) -> serde_json::Value {
    init_at(repo, &repo.path)
}

fn manifest(repo: &Repo) -> String {
    std::fs::read_to_string(repo.path.join(".nightshift/nightshift.toml")).unwrap()
}

#[test]
fn init_pins_the_repository_to_this_version_with_the_claude_harness() {
    let repo = Repo::bare();
    let report = init_in(&repo);
    assert_eq!(report["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(report["harness"], serde_json::json!(["claude"]));
    let text = manifest(&repo);
    assert!(text.contains(&format!("version = \"{}\"", env!("CARGO_PKG_VERSION"))));
    assert!(text.contains("harness = [\"claude\"]"));
}

#[test]
fn init_writes_every_setting_with_its_default_and_comment() {
    let repo = Repo::bare();
    init_in(&repo);
    let text = manifest(&repo);
    assert!(
        text.contains("[run]\n# Variables each unit's sessions and checks get in its workspace, read from the main checkout: a table of strings that may name {unit}, {workspace} and {env:NAME}, NAME's value in ns's own environment.\n# env = { SCCACHE_BASEDIRS = \"{workspace}\" }  # unset: they get only ns's own environment\n# Free space the filesystem of the workspaces must have before a unit starts: a size such as \"20G\", a whole number and K, M, G or T; a unit below it waits.\n# min_free_disk = \"20G\"  # unset: the disk is not looked at\n# Attempts a state may spend before its unit is stuck: a whole number of at least 1. `--max-attempts` wins over it.\nmax_attempts = 3\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "\n# build = \"<model>\"  # unset: `default`, else the harness's default model\n"
        ),
        "{text}"
    );
    assert!(text.contains("[runner]\n"), "{text}");
}

#[test]
fn init_run_again_changes_nothing() {
    let repo = Repo::bare();
    init_in(&repo);
    let once = manifest(&repo);
    init_in(&repo);
    assert_eq!(manifest(&repo), once);
}

#[test]
fn init_works_from_inside_the_repository() {
    let repo = Repo::bare();
    let inner = repo.path.join("a/b");
    std::fs::create_dir_all(&inner).unwrap();
    init_at(&repo, &inner);
    assert!(repo.path.join(".nightshift/nightshift.toml").is_file());
    assert!(!inner.join(".nightshift").exists());
}

#[test]
fn the_rest_of_the_manifest_is_left_as_it_was() {
    let repo = Repo::bare();
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    let mine = "# my factory\nname = \"mine\"\n";
    std::fs::write(repo.path.join(".nightshift/nightshift.toml"), mine).unwrap();
    init_in(&repo);
    assert!(manifest(&repo).starts_with(mine.trim_end()));
}

#[test]
fn the_harnesses_a_repository_names_are_kept() {
    let repo = Repo::bare();
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "harness = [\"claude\"]\n",
    )
    .unwrap();
    assert_eq!(init_in(&repo)["harness"], serde_json::json!(["claude"]));
}

fn settings(repo: &Repo) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(repo.path.join(".claude/settings.json")).unwrap())
        .unwrap()
}

#[test]
fn init_writes_the_skills_and_a_hook_that_keeps_them_current_in_a_session() {
    let repo = Repo::bare();
    let report = init_in(&repo);
    assert_eq!(report["skills_written"], 19);
    assert!(repo.path.join(".claude/skills/ns-build/SKILL.md").is_file());
    let hook = &settings(&repo)["hooks"]["SessionStart"][0]["hooks"][0];
    assert_eq!(hook["type"], "command");
    assert!(hook["command"]
        .as_str()
        .unwrap()
        .contains("ns repository sync"));
}

#[test]
fn the_hook_is_added_once_and_the_rest_of_the_settings_stay() {
    let repo = Repo::bare();
    std::fs::create_dir_all(repo.path.join(".claude")).unwrap();
    std::fs::write(
        repo.path.join(".claude/settings.json"),
        r#"{"permissions":{"allow":["Bash(ls)"]},"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo hi"}]}]}}"#,
    )
    .unwrap();
    assert_eq!(init_in(&repo)["hooks"][0]["written"], true);
    assert_eq!(init_in(&repo)["hooks"][0]["written"], false);
    let settings = settings(&repo);
    assert_eq!(settings["permissions"]["allow"][0], "Bash(ls)");
    assert_eq!(
        settings["hooks"]["SessionStart"].as_array().unwrap().len(),
        3
    );
}

#[test]
fn init_respells_the_sync_hook_an_older_ns_wrote_and_adds_no_second_one() {
    let repo = Repo::bare();
    std::fs::create_dir_all(repo.path.join(".claude")).unwrap();
    std::fs::write(
        repo.path.join(".claude/settings.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"command -v ns >/dev/null 2>&1 && ns sync >/dev/null || true"}]}]}}"#,
    )
    .unwrap();
    assert_eq!(init_in(&repo)["hooks"][0]["written"], true);
    assert_eq!(
        settings(&repo)["hooks"]["SessionStart"][0],
        serde_json::json!({ "hooks": [{
            "type": "command",
            "command": "command -v ns >/dev/null 2>&1 && ns repository sync >/dev/null || true"
        }] })
    );
    assert_eq!(
        settings(&repo)["hooks"]["SessionStart"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn init_installs_the_hooks_that_hold_a_supervising_session_to_the_rules() {
    let repo = Repo::bare();
    init_in(&repo);
    let command = |hook: &serde_json::Value| hook["hooks"][0]["command"].clone();
    let settings = settings(&repo);
    let starts: Vec<_> = settings["hooks"]["SessionStart"]
        .as_array()
        .unwrap()
        .iter()
        .map(command)
        .collect();
    assert_eq!(
        starts,
        [
            "command -v ns >/dev/null 2>&1 && ns repository sync >/dev/null || true",
            "command -v ns >/dev/null 2>&1 && ns hook run session-start || true"
        ]
    );
    assert_eq!(
        settings["hooks"]["PreToolUse"],
        serde_json::json!([{
            "matcher": "Bash",
            "hooks": [{
                "type": "command",
                "command": "command -v ns >/dev/null 2>&1 && ns hook run pre-tool || true"
            }]
        }])
    );
}

#[test]
fn init_installs_no_supervise_hook_when_the_repository_turned_them_off() {
    let repo = Repo::bare();
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "[supervise]\nhooks = false\n",
    )
    .unwrap();
    init_in(&repo);
    let settings = settings(&repo);
    assert_eq!(
        settings["hooks"]["SessionStart"].as_array().unwrap().len(),
        1
    );
    assert_eq!(settings["hooks"].get("PreToolUse"), None);
}

#[test]
fn the_skills_init_writes_are_not_changes_but_the_manifest_hook_agents_file_standards_and_workflow_are(
) {
    let repo = Repo::bare();
    init_in(&repo);
    let status = crate::common::git(&repo.path, &["status", "--porcelain", "-uall"]);
    assert_eq!(
        status.lines().map(|l| &l[3..]).collect::<Vec<_>>(),
        [
            ".claude/settings.json",
            ".github/workflows/closes-unit.yml",
            ".github/workflows/pr-title.yml",
            ".nightshift/check",
            ".nightshift/coding-standards.md",
            ".nightshift/nightshift.toml",
            "AGENTS.md",
            "CLAUDE.md",
            "REVIEW.md",
            "docs/agents/how-to-run.md",
            "docs/agents/labels.md",
            "docs/agents/stack.md"
        ]
    );
}

#[test]
fn a_repository_with_neither_gets_a_minimal_agents_md_and_a_claude_md_that_holds_it() {
    let repo = Repo::bare();
    let report = init_in(&repo);
    let agents = std::fs::read_to_string(repo.path.join("AGENTS.md")).unwrap();
    assert!(
        agents.starts_with("# Instructions\n\nWrite the standards a harness follows in this repository here: how to build and test it, the style of its code, and how to name a commit.\n"),
        "{agents}"
    );
    assert!(agents.contains("coding-standards.md"), "{agents}");
    assert_eq!(
        std::fs::read_to_string(repo.path.join("CLAUDE.md")).unwrap(),
        "@AGENTS.md\n"
    );
    assert_eq!(
        report["instruction_files"],
        serde_json::json!(["AGENTS.md", "CLAUDE.md"])
    );
}

#[test]
fn a_repository_with_either_file_keeps_its_text_gets_the_pointer_and_no_other_file() {
    for have in ["AGENTS.md", "CLAUDE.md"] {
        let repo = Repo::bare();
        std::fs::write(repo.path.join(have), "mine\n").unwrap();
        let report = init_in(&repo);
        assert_eq!(report["instruction_files"], serde_json::json!([]));
        let kept = std::fs::read_to_string(repo.path.join(have)).unwrap();
        assert!(kept.starts_with("mine\n"), "{kept}");
        assert_eq!(kept.matches("coding-standards.md").count(), 1, "{kept}");
        let other = if have == "AGENTS.md" {
            "CLAUDE.md"
        } else {
            "AGENTS.md"
        };
        assert!(!repo.path.join(other).exists());
    }
}

#[cfg(unix)]
#[test]
fn a_dangling_symlink_counts_as_a_file_and_is_not_written_through() {
    let repo = Repo::bare();
    let outside = repo.path.join("outside-new-file");
    std::os::unix::fs::symlink(&outside, repo.path.join("CLAUDE.md")).unwrap();
    let report = init_in(&repo);
    assert_eq!(report["instruction_files"], serde_json::json!([]));
    assert!(!outside.exists());
    assert!(!repo.path.join("AGENTS.md").exists());
}

#[test]
fn init_creates_the_labels_the_forge_lacks_and_only_those() {
    let repo = Repo::bare();
    gh(&repo);
    std::fs::write(
        repo.path.parent().unwrap().join("labels.json"),
        labels_json(&["status:wontfix", "type:feat"]),
    )
    .unwrap();
    let report = init_in(&repo);
    let created = report["labels_created"].as_array().unwrap();
    assert_eq!(created.len(), 27 - 2);
    assert!(!created.iter().any(|l| l == "status:wontfix"));
    let log = gh_log(&repo);
    assert_eq!(log.matches("label create").count(), 25, "{log}");
    assert!(
        log.contains("label create status:ready-for-agent --description"),
        "{log}"
    );
    assert!(
        log.contains("label create needs-human-merge --description"),
        "{log}"
    );
    assert!(!log.contains("label create type:feat"), "{log}");
    assert!(log.contains("label create type:fix --description"), "{log}");
    assert!(
        log.contains("label create priority:high --description"),
        "{log}"
    );
    assert!(!log.contains("label create area:"), "{log}");
}

#[test]
fn on_a_repository_with_native_types_init_skips_the_feat_and_fix_labels() {
    let repo = Repo::bare();
    gh(&repo);
    std::fs::write(
        repo.path.parent().unwrap().join("types.json"),
        r#"[{"name":"Task"},{"name":"Bug"},{"name":"Feature"}]"#,
    )
    .unwrap();
    let report = init_in(&repo);
    assert_eq!(report["labels_created"].as_array().unwrap().len(), 27 - 2);
    let log = gh_log(&repo);
    assert!(!log.contains("label create type:feat"), "{log}");
    assert!(!log.contains("label create type:fix"), "{log}");
    assert!(
        log.contains("label create type:refactor --description"),
        "{log}"
    );
    assert!(!log.contains("PATCH"), "{log}");
}

#[test]
fn init_run_again_with_every_label_there_creates_none() {
    let repo = Repo::bare();
    let all: Vec<&str> = LABEL_DESCRIPTIONS.iter().map(|(name, _)| *name).collect();
    gh(&repo);
    std::fs::write(
        repo.path.parent().unwrap().join("labels.json"),
        labels_json(&all),
    )
    .unwrap();
    let report = init_in(&repo);
    assert_eq!(report["labels_created"].as_array().unwrap().len(), 0);
    assert_eq!(report["labels_described"], 0);
    let log = gh_log(&repo);
    assert!(!log.contains("label create"), "{log}");
    assert!(!log.contains("label edit"), "{log}");
}

#[test]
fn labels_that_cannot_be_created_fail_init_and_leave_the_layer_so_plain_init_still_works() {
    let repo = Repo::bare();
    framework_in(&repo);
    let before = manifest(&repo);
    gh(&repo);
    std::fs::write(repo.path.parent().unwrap().join("gh-fails"), "").unwrap();
    let assert = init_cmd(&repo, &repo.path).assert().failure();
    let err = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
    assert!(
        err.contains("labels were not created") && err.contains("denied"),
        "{err}"
    );
    assert_eq!(manifest(&repo), before);
    assert_eq!(framework_in(&repo)["layer"], "framework");
    std::fs::remove_file(repo.path.parent().unwrap().join("gh-fails")).unwrap();
    assert_eq!(init_in(&repo)["layer"], "factory");
}

#[test]
fn init_writes_an_agents_file_that_points_to_the_shipped_coding_standards() {
    let repo = Repo::bare();
    init_in(&repo);
    let agents = std::fs::read_to_string(repo.path.join("AGENTS.md")).unwrap();
    assert!(
        agents.contains("`.nightshift/coding-standards.md`"),
        "{agents}"
    );
    assert!(repo.path.join(".nightshift/coding-standards.md").is_file());
}

#[test]
fn init_adds_the_pointer_once_to_an_agents_file_the_repository_has() {
    let repo = Repo::bare();
    std::fs::write(repo.path.join("AGENTS.md"), "# Mine\n\n- Be kind.\n").unwrap();
    init_in(&repo);
    init_in(&repo);
    let agents = std::fs::read_to_string(repo.path.join("AGENTS.md")).unwrap();
    assert!(agents.starts_with("# Mine\n\n- Be kind.\n"), "{agents}");
    assert_eq!(agents.matches("coding-standards.md").count(), 1, "{agents}");
}

#[test]
fn an_agents_file_that_cannot_be_read_fails_init_and_is_left_as_it_is() {
    let repo = Repo::bare();
    let bytes = [0xff, 0xfe, b'#', 0x00];
    std::fs::write(repo.path.join("AGENTS.md"), bytes).unwrap();
    let assert = init_cmd(&repo, &repo.path).assert().failure();
    let err = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
    assert!(err.contains("cannot read"), "{err}");
    assert_eq!(std::fs::read(repo.path.join("AGENTS.md")).unwrap(), bytes);
}

#[test]
fn init_writes_the_check_that_a_change_request_closes_a_unit() {
    let repo = Repo::bare();
    let report = init_in(&repo);
    let text =
        std::fs::read_to_string(repo.path.join(".github/workflows/closes-unit.yml")).unwrap();
    assert!(text.contains("name: PR closes a unit"));
    assert!(text.contains("closingIssuesReferences"));
    assert!(text.contains("release-please--branches--"));
    assert!(!text.contains("skip-closes-unit"));
    assert_eq!(report["workflows_written"], 2);
    assert_eq!(init_in(&repo)["workflows_written"], 0);
}

#[test]
fn init_writes_the_check_that_a_change_request_title_is_a_conventional_commit() {
    let repo = Repo::bare();
    init_in(&repo);
    let text = std::fs::read_to_string(repo.path.join(".github/workflows/pr-title.yml")).unwrap();
    assert!(text.contains("name: PR title"));
    assert!(text.contains("pr-conventional-commits"));
}

#[test]
fn an_existing_closes_unit_workflow_is_left_alone() {
    let repo = Repo::bare();
    let dir = repo.path.join(".github/workflows");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("closes-unit.yml"), "mine\n").unwrap();
    std::fs::write(dir.join("pr-title.yml"), "mine\n").unwrap();
    assert_eq!(init_in(&repo)["workflows_written"], 0);
    assert_eq!(
        std::fs::read_to_string(dir.join("closes-unit.yml")).unwrap(),
        "mine\n"
    );
}

#[test]
fn init_writes_the_given_check_command_and_leaves_an_existing_file_alone() {
    let repo = Repo::bare();
    init_in(&repo);
    let file = repo.path.join(".nightshift/check");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "true\n");
    std::fs::write(&file, "mine\n").unwrap();
    init_in(&repo);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
}

#[test]
fn init_writes_the_agent_pages_and_leaves_an_existing_one_alone() {
    let repo = Repo::bare();
    let dir = repo.path.join("docs/agents");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("labels.md"), "mine\n").unwrap();
    init_in(&repo);
    assert_eq!(
        std::fs::read_to_string(dir.join("labels.md")).unwrap(),
        "mine\n"
    );
    assert!(std::fs::read_to_string(dir.join("stack.md"))
        .unwrap()
        .starts_with("# Stack"));
    assert!(std::fs::read_to_string(dir.join("how-to-run.md"))
        .unwrap()
        .contains(".nightshift/check"));
}

#[test]
fn init_writes_a_review_page_that_works_before_a_person_edits_it() {
    let repo = Repo::bare();
    init_in(&repo);
    let page = std::fs::read_to_string(repo.path.join("REVIEW.md")).unwrap();
    for part in [
        "\n## What failure means here\n\n<!-- ",
        "A change fails here when it breaks something that works today, loses or leaks data, or cannot be undone.",
        "names a file and a line, or the screenshot that shows it",
        "\n## What to skip\n\n- ",
        "At most five",
    ] {
        assert!(page.contains(part), "{part}: {page}");
    }
    // `/code-review` replaces a line of the page that is only `@<file>` with that file.
    assert!(!page.lines().any(|l| l.starts_with('@')), "{page}");
}

#[test]
fn init_leaves_an_existing_review_page_as_it_was() {
    let repo = Repo::bare();
    let page = repo.path.join("REVIEW.md");
    std::fs::write(&page, "mine\n").unwrap();
    init_in(&repo);
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "mine\n");
}

#[test]
fn init_with_no_terminal_and_no_checks_command_fails_and_says_what_to_pass() {
    let repo = Repo::bare();
    let bin = gh(&repo);
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["init"])
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path)
        .assert()
        .failure();
    let err = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(err.contains("--check '<command>'"), "{err}");
    assert!(!repo.path.join(".nightshift/check").exists());
}

#[test]
fn the_workflows_init_writes_are_the_ones_this_repository_runs() {
    let repo = Repo::bare();
    init_in(&repo);
    for name in ["closes-unit.yml", "pr-title.yml"] {
        let written = std::fs::read(repo.path.join(".github/workflows").join(name)).unwrap();
        let ours = std::fs::read(format!(
            "{}/../.github/workflows/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        assert_eq!(written, ours, "{name}");
    }
}

#[test]
fn init_renames_the_old_ready_for_human_label_and_creates_stuck() {
    let repo = Repo::bare();
    gh(&repo);
    std::fs::write(
        repo.path.parent().unwrap().join("labels.json"),
        r#"[{"name":"status:ready-for-human","description":"Needs a person: hardware, credentials, a judgement call, or a stuck run"}]"#,
    )
    .unwrap();
    let report = init_in(&repo);
    assert_eq!(report["labels_renamed"], true);
    assert_eq!(report["labels_described"], 1);
    assert!(
        gh_log(&repo).contains("label edit status:waiting-for-human --description Waiting for a person: a merge, hardware, credentials or a decision"),
        "{}",
        gh_log(&repo)
    );
    let log = gh_log(&repo);
    assert!(
        log.contains("label edit status:ready-for-human --name status:waiting-for-human"),
        "{log}"
    );
    assert!(
        !log.contains("label create status:waiting-for-human"),
        "{log}"
    );
    assert!(
        log.contains("label create status:stuck --description A state failed every attempt or could not be proven; a person looks first"),
        "{log}"
    );
}

#[test]
fn init_leaves_both_labels_alone_and_says_so() {
    let repo = Repo::bare();
    gh(&repo);
    std::fs::write(
        repo.path.parent().unwrap().join("labels.json"),
        r#"[{"name":"status:ready-for-human"},{"name":"status:waiting-for-human"}]"#,
    )
    .unwrap();
    let out = init_cmd(&repo, &repo.path).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("has both"), "{err}");
    let log = gh_log(&repo);
    assert!(!log.contains("label edit status:ready-for-human"), "{log}");
    assert!(!log.contains("--name"), "{log}");
}

#[test]
fn init_sets_the_description_of_a_label_it_owns_and_leaves_the_others_alone() {
    let repo = Repo::bare();
    gh(&repo);
    std::fs::write(
        repo.path.parent().unwrap().join("labels.json"),
        r#"[{"name":"status:ready-for-agent","description":"Agent Brief written; ns watch picks it up overnight"},
            {"name":"type:fix","description":"A bug fix"},
            {"name":"status:in-review","description":"An open PR from nightshift is waiting for human review"},
            {"name":"area:cli","description":"The cli"}]"#,
    )
    .unwrap();
    let report = init_in(&repo);
    assert_eq!(report["labels_described"], 1);
    let log = gh_log(&repo);
    assert!(
        log.contains(
            "label edit status:ready-for-agent --description Ready for the agent to build"
        ),
        "{log}"
    );
    assert_eq!(log.matches("label edit").count(), 1, "{log}");
    assert!(!log.contains("status:in-review"), "{log}");
    assert!(!log.contains("area:cli"), "{log}");
}

#[test]
fn init_in_a_worktree_writes_its_files_there_and_names_it() {
    let repo = Repo::bare();
    let dir = repo.path.parent().unwrap().join("elsewhere");
    crate::common::git(
        &repo.path,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "other",
            &dir.to_string_lossy(),
        ],
    );
    let report = init_at(&repo, &dir);
    assert_eq!(
        report["checkout"],
        dir.canonicalize().unwrap().to_string_lossy().as_ref()
    );
    assert!(dir.join(".nightshift/nightshift.toml").is_file());
    assert!(dir.join("docs/agents").is_dir());
    assert!(!repo.path.join(".nightshift").exists());
    assert!(!repo.path.join("docs").exists());
}

#[test]
fn init_in_the_main_checkout_names_it() {
    let repo = Repo::bare();
    let report = init_in(&repo);
    assert_eq!(
        report["checkout"],
        repo.path.canonicalize().unwrap().to_string_lossy().as_ref()
    );
}

#[test]
fn init_sets_up_only_the_framework_and_never_asks_the_forge() {
    let repo = Repo::bare();
    crate::common::git(&repo.path, &["remote", "remove", "origin"]);
    let report = framework_in(&repo);
    assert_eq!(report["layer"], "framework");
    assert_eq!(report["workflows_written"], 0);
    assert_eq!(report["labels_created"], serde_json::json!([]));
    assert_eq!(gh_log(&repo), "");
    assert_eq!(
        changes(&repo),
        [
            ".claude/settings.json",
            ".nightshift/check",
            ".nightshift/coding-standards.md",
            ".nightshift/nightshift.toml",
            "AGENTS.md",
            "CLAUDE.md",
            "REVIEW.md",
            "docs/agents/how-to-run.md",
            "docs/agents/stack.md"
        ]
    );
    assert!(repo.path.join(".claude/skills/ns-build/SKILL.md").is_file());
    let text = manifest(&repo);
    assert!(text.contains("\nlayer = \"framework\"\n"), "{text}");
    let tables: Vec<&str> = text.lines().filter(|l| l.starts_with('[')).collect();
    assert_eq!(tables, ["[check]"], "{text}");
    let hooks = settings(&repo)["hooks"].to_string();
    assert!(hooks.contains("ns repository sync"), "{hooks}");
    assert!(!hooks.contains("ns hook"), "{hooks}");
}

#[test]
fn init_with_the_factory_adds_to_the_framework_what_is_missing() {
    let upgraded = Repo::bare();
    framework_in(&upgraded);
    std::fs::write(upgraded.path.join("docs/agents/stack.md"), "mine\n").unwrap();
    let report = init_in(&upgraded);
    assert_eq!(report["layer"], "factory");
    assert_eq!(report["labels_created"].as_array().unwrap().len(), 27);
    assert_eq!(
        std::fs::read_to_string(upgraded.path.join("docs/agents/stack.md")).unwrap(),
        "mine\n"
    );
    let fresh = Repo::bare();
    init_in(&fresh);
    assert_eq!(changes(&upgraded), changes(&fresh));
    assert_eq!(settings(&upgraded), settings(&fresh));
    let keys = |repo: &Repo| {
        let mut keys: Vec<String> = manifest(repo)
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
            .map(String::from)
            .collect();
        keys.sort();
        keys
    };
    assert_eq!(keys(&upgraded), keys(&fresh));
}

#[test]
fn init_run_again_without_the_flag_keeps_the_factory() {
    let repo = Repo::bare();
    init_in(&repo);
    let once = manifest(&repo);
    assert_eq!(framework_in(&repo)["layer"], "factory");
    assert_eq!(manifest(&repo), once);
}

#[test]
fn init_run_again_leaves_the_files_a_repository_edited() {
    let repo = Repo::bare();
    framework_in(&repo);
    let agents = "# Mine\n\nSee `.nightshift/coding-standards.md`.\n";
    let mine = [
        ("AGENTS.md", agents),
        ("CLAUDE.md", "mine\n"),
        (".nightshift/check", "mine\n"),
        ("docs/agents/stack.md", "mine\n"),
        ("docs/agents/how-to-run.md", "mine\n"),
        ("REVIEW.md", "mine\n"),
    ];
    for (path, text) in mine {
        std::fs::write(repo.path.join(path), text).unwrap();
    }
    framework_in(&repo);
    for (path, text) in mine {
        let have = std::fs::read_to_string(repo.path.join(path)).unwrap();
        assert_eq!(have, text, "{path}");
    }
}

#[test]
fn init_without_the_flag_does_not_guess_the_layer_of_a_repository_from_before_the_layers() {
    let repo = Repo::bare();
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    let before = "version = \"0.18.0\"\n";
    std::fs::write(repo.path.join(".nightshift/nightshift.toml"), before).unwrap();
    let out = framework_cmd(&repo).assert().failure();
    let err = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
    assert!(err.contains("run `ns init --factory` to keep"), "{err}");
    assert_eq!(manifest(&repo), before);
    assert_eq!(changes(&repo), [".nightshift/nightshift.toml"]);
}

#[test]
fn a_command_that_needs_the_factory_says_so_and_how_to_add_it() {
    let never = Repo::bare();
    let framework = Repo::bare();
    framework_in(&framework);
    for repo in [&never, &framework] {
        for words in [
            &["unit", "list"][..],
            &["unit", "run", "5"],
            &["session", "list"],
            &["workspace", "new", "5"],
            &["runner", "start"],
            &["grade", "list"],
            &["event", "list"],
            &["eval", "suggest"],
            &["replay", "run", "opus"],
        ] {
            let out = Command::cargo_bin("ns")
                .unwrap()
                .args(words)
                .current_dir(&repo.path)
                .assert()
                .failure();
            let err = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
            assert!(
                err.contains("needs the factory") && err.contains("`ns init --factory`"),
                "{words:?}: {err}"
            );
        }
        Command::cargo_bin("ns")
            .unwrap()
            .arg("check")
            .current_dir(&repo.path)
            .assert()
            .success();
    }
}

#[test]
fn what_a_factory_left_behind_can_be_stopped_and_removed_without_it() {
    let repo = Repo::new();
    repo.standards_commit();
    let ns = |words: &[&str]| {
        Command::cargo_bin("ns")
            .unwrap()
            .args(words)
            .current_dir(&repo.path)
            .assert()
    };
    ns(&["workspace", "new", "5"]).success();
    assert!(repo.workspace("5").exists());
    let file = repo.path.join(".nightshift/nightshift.toml");
    let text = manifest(&repo).replace("layer = \"factory\"", "layer = \"framework\"");
    std::fs::write(file, text).unwrap();
    ns(&["workspace", "remove", "5"]).success();
    assert!(!repo.workspace("5").exists());
    for words in [&["runner", "stop"][..], &["unit", "stop", "5"]] {
        let out = ns(words);
        let err = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
        assert!(!err.contains("needs the factory"), "{words:?}: {err}");
    }
}

#[test]
fn a_factory_only_a_linked_worktree_has_is_told_to_go_to_the_main_checkout() {
    let repo = Repo::bare();
    let dir = repo.path.parent().unwrap().join("elsewhere");
    let at = dir.to_string_lossy();
    crate::common::git(&repo.path, &["worktree", "add", "-q", "-b", "other", &at]);
    init_at(&repo, &dir);
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["unit", "list"])
        .current_dir(&dir)
        .assert()
        .failure();
    let err = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
    assert!(err.contains("bring the commit there"), "{err}");
    assert!(!err.contains("run `ns init"), "{err}");
}
