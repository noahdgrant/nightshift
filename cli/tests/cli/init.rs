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
            "echo \"$@\" >> \"{log}\"\ncase \"$1 $2\" in\n  \"label list\") cat \"{have}\";;\n  \"api orgs/{{owner}}/issue-types\") cat \"{types}\";;\n  \"api user\") echo '{{\"login\":\"me\"}}';;\n  \"label create\") if [ -e \"{fail}\" ]; then echo denied >&2; exit 1; fi;;\nesac\nexit 0",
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

/// Has the remote of `repo`, if it has one, be at `address`.
fn remote_move(repo: &Repo, address: &str) {
    // `git remote` also lists one that only the settings of the user running the tests name.
    let get = ["config", "--local", "--default", "", "remote.origin.url"];
    if !crate::common::git(&repo.path, &get).trim().is_empty() {
        crate::common::git(&repo.path, &["remote", "set-url", "origin", address]);
    }
}

/// `ns init` for the framework alone in a repository on GitHub, with a `gh` that logs any call made
/// to it.
fn framework_cmd(repo: &Repo) -> Command {
    let bin = gh(repo);
    remote_move(repo, "https://github.com/o/r.git");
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
fn the_factory_gets_a_first_codeowners_owned_by_the_login_and_the_framework_none() {
    let repo = Repo::bare();
    framework_in(&repo);
    assert!(!repo.path.join(".github/CODEOWNERS").exists());
    let script = repo.path.join("scripts/ci.sh");
    std::fs::create_dir_all(script.parent().unwrap()).unwrap();
    std::fs::write(script, "").unwrap();
    std::fs::write(repo.path.join(".nightshift/check"), "scripts/ci.sh\n").unwrap();
    let out = init_cmd(&repo, &repo.path).assert().success();
    let said = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
    assert!(
        said.contains("wrote .github/CODEOWNERS") && said.contains("runs: scripts/ci.sh."),
        "{said}"
    );
    let file = repo.path.join(".github/CODEOWNERS");
    let text = std::fs::read_to_string(&file).unwrap();
    for line in ["/.github/ @me", "/.nightshift/ @me", "/scripts/ci.sh @me"] {
        assert!(text.lines().any(|l| l == line), "{line}: {text}");
    }
    std::fs::write(&file, "/.github/* @team\n").unwrap();
    std::fs::write(repo.path.join(".nightshift/check"), "bash $TOP/ci.sh\n").unwrap();
    let out = init_cmd(&repo, &repo.path).assert().success();
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "/.github/* @team\n"
    );
    let said = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
    assert!(
        said.contains("does not give an owner to all of .github/, .nightshift/, .claude/")
            && said.contains(".nightshift/check names $TOP/ci.sh, which ns did not find"),
        "{said}"
    );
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
    assert!(repo
        .path
        .join(".claude/skills/ns-sdlc-build/SKILL.md")
        .is_file());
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
        serde_json::json!(
            ["Bash", "mcp__.*[Mm]erge.*"].map(|matcher| serde_json::json!({
                "matcher": matcher,
                "hooks": [{
                    "type": "command",
                    "command": "command -v ns >/dev/null 2>&1 && ns hook run pre-tool || true"
                }]
            }))
        )
    );
}

#[test]
fn init_installs_no_supervise_hook_when_the_repository_turned_them_off() {
    let repo = Repo::bare();
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "[supervise]\nhooks = false\n[check]\nbefore_merge = false\n",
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
            ".github/CODEOWNERS",
            ".github/ISSUE_TEMPLATE/bug.yml",
            ".github/ISSUE_TEMPLATE/feature.yml",
            ".github/pull_request_template.md",
            ".github/scripts/check-conventions.sh",
            ".github/workflows/closes-unit.yml",
            ".github/workflows/one-commit.yml",
            ".github/workflows/pr-title.yml",
            ".nightshift/check",
            ".nightshift/nightshift.toml",
            "AGENTS.md",
            "CLAUDE.md",
            "REVIEW.md",
            "docs/CODING_STANDARDS.md",
            "docs/agents/how-to-run.md",
            "docs/agents/labels.md",
            "docs/agents/stack.md"
        ]
    );
}

const TITLES: &str = "- **Titles**: the title of a commit is a Conventional Commit, `type(scope): subject`, and its change request has the same title.\n";
const ISSUES: &str = "- **Issues**: each change closes an issue, with the line `Closes #<number>` in its commit's body and at the end of its change request's. With no issue for the work, open one first. Only a release closes none.\n";
const ONE_COMMIT: &str = "- **One commit**: a change request holds exactly one commit. Amend it for a later change, and rebase onto the base branch instead of merging it in.\n";
const POINTERS: &str = "- **Checks**: `ns check` runs the repository's checks, the command in `.nightshift/check`. They pass before a change is done.\n- **Coding standards**: `docs/CODING_STANDARDS.md`.\n- **Project pages**: `docs/agents/` says what the repository is built with and how to run it.\n- **Stages**: a change goes from intent to spec, plan, build, verify, review and ship. Each stage has a skill, `ns-sdlc-<stage>`, and a small change can start at build. Load `ns-sdlc-ship` before you open or merge a change request (a pull request).\n";
const OWNED: &str = "- **Owned files**: a change to a file with an owner in `CODEOWNERS` is not merged until that owner has approved it. An agent's review or comment under the owner's account is not that approval.\n";
const HEAD: &str = "# Instructions\n\nWhat every session follows in this repository.\n";

fn agents(repo: &Repo) -> String {
    std::fs::read_to_string(repo.path.join("AGENTS.md")).unwrap()
}

#[test]
fn a_repository_with_neither_gets_an_agents_md_with_the_rules_and_a_claude_md_that_holds_it() {
    let repo = Repo::bare();
    let report = init_in(&repo);
    assert_eq!(
        agents(&repo),
        format!("{HEAD}\n{POINTERS}{OWNED}{TITLES}{ISSUES}{ONE_COMMIT}")
    );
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
fn the_flags_choose_the_conventions_and_what_the_project_is_without_a_terminal() {
    let repo = Repo::bare();
    let out = framework_cmd(&repo)
        .args(["--closes-issue", "no", "--one-commit", "yes"])
        .args(["--project-is", "A tool.", "--project-is-not", "A service."])
        .assert()
        .success();
    let report: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(
        report["conventions"],
        serde_json::json!({
            "conventional_titles": { "chosen": true, "source": "default" },
            "closes_issue": { "chosen": false, "source": "flag" },
            "one_commit": { "chosen": true, "source": "flag" }
        })
    );
    let written = format!("{HEAD}\n{POINTERS}- **What this is**: A tool.\n- **What this is not**: A service.\n{TITLES}{ONE_COMMIT}");
    assert_eq!(agents(&repo), written);
    let settings = manifest(&repo);
    for line in [
        "\nconventional_titles = true\n",
        "\ncloses_issue = false\n",
        "\none_commit = true\n",
    ] {
        assert!(settings.contains(line), "{settings}");
    }
    // Run again, it takes the saved answers and changes nothing.
    let again = framework_in(&repo);
    assert_eq!(again["conventions"]["closes_issue"]["source"], "saved");
    assert_eq!(agents(&repo), written);
    assert_eq!(manifest(&repo), settings);
    // The factory adds the one that was turned down and, for its `CODEOWNERS`, the owned files.
    let factory = init_in(&repo);
    assert_eq!(factory["conventions"]["closes_issue"]["source"], "factory");
    assert_eq!(agents(&repo), format!("{written}{OWNED}{ISSUES}"));
    assert!(manifest(&repo).contains("\ncloses_issue = true\n"));
}

#[test]
fn a_repository_with_owners_is_told_to_wait_for_their_approval_unless_it_says_so_itself() {
    for place in [".github/CODEOWNERS", "CODEOWNERS", "docs/CODEOWNERS"] {
        let repo = Repo::bare();
        let file = repo.path.join(place);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "* @me\n").unwrap();
        framework_in(&repo);
        let first = format!("{HEAD}\n{POINTERS}{OWNED}{TITLES}{ISSUES}{ONE_COMMIT}");
        assert_eq!(agents(&repo), first, "{place}");
        framework_in(&repo);
        assert_eq!(agents(&repo), first, "{place}, run again");
    }

    let repo = Repo::bare();
    std::fs::write(repo.path.join("CODEOWNERS"), "* @me\n").unwrap();
    let mine = "# Mine\n\nNever merge what `CODEOWNERS` gives to Ada.\n";
    std::fs::write(repo.path.join("AGENTS.md"), mine).unwrap();
    framework_in(&repo);
    assert_eq!(
        agents(&repo),
        format!("{mine}\n{POINTERS}{TITLES}{ISSUES}{ONE_COMMIT}")
    );
}

/// Runs `cmd`, which must succeed, and returns its report and what it said on stderr.
fn said(cmd: &mut Command) -> (serde_json::Value, String) {
    let out = cmd.assert().success();
    let out = out.get_output();
    (
        serde_json::from_slice(&out.stdout).unwrap(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn a_claude_md_that_does_not_lead_to_agents_md_gets_the_import_and_init_says_so() {
    let repo = Repo::bare();
    std::fs::write(repo.path.join("AGENTS.md"), "ours\n").unwrap();
    std::fs::write(repo.path.join("CLAUDE.md"), "# Claude\n\nmine\n").unwrap();
    let (report, err) = said(&mut framework_cmd(&repo));
    assert_eq!(
        report["instructions_linked"],
        serde_json::json!(["CLAUDE.md"])
    );
    assert!(
        err.contains("a claude session would not have read AGENTS.md, so the line `@AGENTS.md` was added at the end of CLAUDE.md"),
        "{err}"
    );
    let claude = || std::fs::read_to_string(repo.path.join("CLAUDE.md")).unwrap();
    assert_eq!(claude(), "# Claude\n\nmine\n\n@AGENTS.md\n");
    assert!(agents(&repo).starts_with("ours\n") && agents(&repo).contains(TITLES));
    let (again, err) = said(framework_cmd(&repo).args(["--deploys", "no"]));
    assert_eq!(again["instructions_linked"], serde_json::json!([]));
    assert_eq!(err, "");
    assert_eq!(claude(), "# Claude\n\nmine\n\n@AGENTS.md\n");
}

#[test]
fn a_layout_that_leads_to_the_rules_is_left_as_it_is() {
    for link in ["CLAUDE.md", "AGENTS.md"] {
        let other = if link == "CLAUDE.md" {
            "AGENTS.md"
        } else {
            "CLAUDE.md"
        };
        let repo = Repo::bare();
        std::fs::write(repo.path.join(other), "ours\n").unwrap();
        std::os::unix::fs::symlink(other, repo.path.join(link)).unwrap();
        let mut cmd = framework_cmd(&repo);
        for quiet in ["--deploys", "--templates", "--check-before-finish"] {
            cmd.args([quiet, "no"]);
        }
        let (report, err) = said(&mut cmd);
        assert_eq!(report["instructions_linked"], serde_json::json!([]));
        assert_eq!(err, "");
        assert!(repo.path.join(link).is_symlink());
        assert!(agents(&repo).starts_with("ours\n") && agents(&repo).contains(TITLES));
    }
}

#[test]
fn a_dangling_agents_md_saves_no_convention_so_a_run_after_the_repair_writes_them() {
    let repo = Repo::bare();
    std::os::unix::fs::symlink("rules.md", repo.path.join("AGENTS.md")).unwrap();
    let (_, err) = said(&mut framework_cmd(&repo));
    assert!(
        err.contains("repair the link and run `ns init` again"),
        "{err}"
    );
    assert!(!manifest(&repo).contains("\none_commit = "));
    std::fs::write(repo.path.join("rules.md"), "ours\n").unwrap();
    framework_in(&repo);
    assert_eq!(
        agents(&repo),
        format!("ours\n\n{POINTERS}{TITLES}{ISSUES}{ONE_COMMIT}")
    );
    assert!(manifest(&repo).contains("\none_commit = true\n"));
}

#[test]
fn a_reworded_line_is_known_by_its_label_and_never_doubled() {
    let repo = Repo::bare();
    framework_in(&repo);
    let mine = agents(&repo).replace(TITLES, "- **Titles**: like `fix: a thing`.\n");
    std::fs::write(repo.path.join("AGENTS.md"), &mine).unwrap();
    let (_, err) = said(framework_cmd(&repo).args(["--conventional-titles", "no"]));
    assert!(
        err.contains("remove it: - **Titles**: like `fix: a thing`."),
        "{err}"
    );
    let (_, err) = said(framework_cmd(&repo).args(["--conventional-titles", "yes"]));
    assert!(
        err.contains("already has a line that starts `- **Titles**`"),
        "{err}"
    );
    assert_eq!(agents(&repo), mine);
}

#[test]
fn without_a_remote_only_the_factory_has_each_change_close_an_issue() {
    let repo = Repo::bare();
    crate::common::git(&repo.path, &["remote", "remove", "origin"]);
    let closes = |report: serde_json::Value| report["conventions"]["closes_issue"].clone();
    assert_eq!(
        closes(framework_in(&repo)),
        serde_json::json!({ "chosen": false, "source": "default" })
    );
    assert!(!agents(&repo).contains("**Issues**"));
    assert_eq!(
        closes(init_in(&repo)),
        serde_json::json!({ "chosen": true, "source": "factory" })
    );
    assert!(agents(&repo).contains(ISSUES));
}

#[test]
fn a_convention_turned_off_later_is_saved_and_its_line_is_left_for_a_person() {
    let repo = Repo::bare();
    framework_in(&repo);
    let before = agents(&repo);
    let out = framework_cmd(&repo)
        .args(["--one-commit", "no"])
        .assert()
        .success();
    let err = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
    assert!(err.contains(ONE_COMMIT.trim_end()), "{err}");
    assert!(manifest(&repo).contains("\none_commit = false\n"));
    assert_eq!(agents(&repo), before);
}

#[test]
fn the_factory_refuses_to_turn_a_convention_off_and_changes_nothing() {
    let repo = Repo::bare();
    let out = init_cmd(&repo, &repo.path)
        .args(["--one-commit", "no"])
        .assert()
        .failure();
    let err = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
    assert!(err.contains("the factory needs"), "{err}");
    assert_eq!(changes(&repo), [".nightshift/check"]);
}

#[test]
fn the_coding_standards_are_written_once_and_never_changed_again() {
    let repo = Repo::bare();
    framework_in(&repo);
    let file = repo.path.join("docs/CODING_STANDARDS.md");
    assert!(std::fs::read_to_string(&file)
        .unwrap()
        .starts_with("# Coding standards\n"));
    std::fs::write(&file, "mine\n").unwrap();
    init_in(&repo);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
}

#[test]
fn a_repository_with_either_file_keeps_its_text_gets_the_pointer_and_no_other_file() {
    for have in ["AGENTS.md", "CLAUDE.md"] {
        let repo = Repo::bare();
        std::fs::write(repo.path.join(have), "mine\n").unwrap();
        let report = init_in(&repo);
        assert_eq!(report["instruction_files"], serde_json::json!([]));
        let kept = std::fs::read_to_string(repo.path.join(have)).unwrap();
        assert_eq!(
            kept,
            format!("mine\n\n{POINTERS}{OWNED}{TITLES}{ISSUES}{ONE_COMMIT}")
        );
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
    assert_eq!(created.len(), 28 - 2);
    assert!(!created.iter().any(|l| l == "status:wontfix"));
    let log = gh_log(&repo);
    assert_eq!(log.matches("label create").count(), 26, "{log}");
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
    assert_eq!(report["labels_created"].as_array().unwrap().len(), 28 - 2);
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
fn init_adds_its_lines_once_to_an_agents_file_the_repository_has() {
    let repo = Repo::bare();
    std::fs::write(repo.path.join("AGENTS.md"), "# Mine\n\n- Be kind.\n").unwrap();
    init_in(&repo);
    init_in(&repo);
    let agents = std::fs::read_to_string(repo.path.join("AGENTS.md")).unwrap();
    assert_eq!(
        agents,
        format!("# Mine\n\n- Be kind.\n\n{POINTERS}{OWNED}{TITLES}{ISSUES}{ONE_COMMIT}")
    );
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
fn init_writes_the_check_of_each_chosen_convention_and_no_other() {
    let workflows = |repo: &Repo| -> Vec<String> {
        let all = changes(repo).into_iter();
        all.filter(|f| f.starts_with(".github/") && !f.to_lowercase().contains("_template"))
            .collect()
    };
    const SCRIPT: &str = ".github/scripts/check-conventions.sh";
    for (flags, written) in [
        (
            &["--closes-issue", "no", "--one-commit", "no"][..],
            &[SCRIPT, ".github/workflows/pr-title.yml"][..],
        ),
        (
            &["--conventional-titles", "no", "--one-commit", "no"],
            &[SCRIPT, ".github/workflows/closes-unit.yml"],
        ),
        (
            &["--conventional-titles", "no", "--closes-issue", "no"],
            &[SCRIPT, ".github/workflows/one-commit.yml"],
        ),
        (
            &[
                "--conventional-titles",
                "no",
                "--closes-issue",
                "no",
                "--one-commit",
                "no",
            ],
            &[],
        ),
    ] {
        let repo = Repo::bare();
        let (report, _) = said(framework_cmd(&repo).args(flags));
        assert_eq!(workflows(&repo), written);
        assert_eq!(report["workflows_written"], written.len());
        assert_eq!(framework_in(&repo)["workflows_written"], 0);
        // Nobody was there to ask, so only the labels for the issue forms were read, once.
        assert_eq!(gh_log(&repo), FORMS_READ);
    }
}

#[test]
fn without_a_remote_init_says_that_nothing_enforces_the_conventions() {
    let repo = Repo::bare();
    crate::common::git(&repo.path, &["remote", "remove", "origin"]);
    let (report, err) = said(framework_cmd(&repo).args(["--require-checks", "yes"]));
    assert_eq!(report["checks_required"], "no_forge");
    assert_eq!(report["change_request_template_written"], false);
    assert!(err.contains("nothing enforces its conventions"), "{err}");
    assert_eq!(gh_log(&repo), "");
}

#[test]
fn on_another_forge_init_writes_no_workflow_calls_nothing_and_says_nothing_enforces() {
    let repo = Repo::bare();
    let mut cmd = framework_cmd(&repo);
    remote_move(&repo, "https://gitlab.com/o/r.git");
    let (report, err) = said(cmd.args(["--require-checks", "yes"]));
    assert_eq!(report["checks_required"], "no_forge");
    assert_eq!(report["workflows_written"], 0);
    assert!(!repo.path.join(".github").exists());
    assert!(err.contains("nothing enforces its conventions"), "{err}");
    assert_eq!(gh_log(&repo), "");
}

#[test]
fn on_github_without_gh_init_writes_the_workflows_and_says_to_install_it() {
    let repo = Repo::bare();
    let mut cmd = framework_cmd(&repo);
    cmd.env("PATH", crate::common::path_with_git_alone(&repo));
    let (report, err) = said(cmd.args(["--require-checks", "yes"]));
    assert_eq!(report["checks_required"], "by_hand");
    assert_eq!(report["workflows_written"], 4);
    assert!(err.contains("install it from"), "{err}");
    assert_eq!(report["issue_forms_written"], 2);
    assert!(!form(&repo, "bug").contains("\nlabels:"));
    assert!(err.contains("the issue forms may lack labels"), "{err}");
}

#[test]
fn init_writes_a_change_request_template_where_the_forge_of_the_repository_reads_it() {
    for (address, path) in [
        (
            "https://github.com/o/r.git",
            ".github/pull_request_template.md",
        ),
        (
            "git@gitlab.example.com:o/r.git",
            ".gitlab/merge_request_templates/Default.md",
        ),
    ] {
        let repo = Repo::bare();
        let init = || {
            let mut cmd = framework_cmd(&repo);
            remote_move(&repo, address);
            said(&mut cmd).0["change_request_template_written"].clone()
        };
        assert_eq!(init(), true, "{address}");
        let text = std::fs::read_to_string(repo.path.join(path)).unwrap();
        let sections: Vec<_> = text.lines().filter(|l| l.starts_with('#')).collect();
        assert_eq!(sections, ["## Testing", "## Risk", "## How to revert"]);

        // The repository's from now on: an edit stays, and so does its removal once committed.
        std::fs::write(repo.path.join(path), "mine\n").unwrap();
        assert_eq!(init(), false, "{address}");
        assert_eq!(
            std::fs::read_to_string(repo.path.join(path)).unwrap(),
            "mine\n"
        );
        let git = |args: &[&str]| crate::common::git(&repo.path, args);
        git(&["add", path]);
        git(&["commit", "-q", "-m", "docs: add the template"]);
        git(&["rm", "-q", path]);
        git(&["commit", "-q", "-m", "docs: remove the template"]);
        assert_eq!(init(), false, "{address}");
        assert!(!repo.path.join(path).exists());
    }

    let elsewhere = Repo::bare();
    let mut cmd = framework_cmd(&elsewhere);
    remote_move(&elsewhere, "https://bitbucket.org/o/r.git");
    let (report, _) = said(&mut cmd);
    assert_eq!(report["change_request_template_written"], false);
}

#[test]
fn init_adds_no_change_request_template_beside_one_the_repository_has() {
    let repo = Repo::bare();
    std::fs::create_dir(repo.path.join("docs")).unwrap();
    let own = repo.path.join("docs/PULL_REQUEST_TEMPLATE.md");
    std::fs::write(&own, "mine\n").unwrap();
    let report = framework_in(&repo);
    assert_eq!(report["change_request_template_written"], false);
    assert_eq!(std::fs::read_to_string(own).unwrap(), "mine\n");
    assert!(!repo.path.join(".github/pull_request_template.md").exists());
}

const TEMPLATES: [&str; 3] = [
    ".github/ISSUE_TEMPLATE/bug.yml",
    ".github/ISSUE_TEMPLATE/feature.yml",
    ".github/pull_request_template.md",
];

fn templates(repo: &Repo) -> Vec<&'static str> {
    let there = |path: &&str| repo.path.join(path).exists();
    TEMPLATES.into_iter().filter(there).collect()
}

#[test]
fn a_repository_that_wants_no_templates_says_so_once() {
    let told = Repo::bare();
    let (report, err) = said(framework_cmd(&told).args(["--templates", "no"]));
    assert_eq!(report["issue_forms_written"], 0);
    assert_eq!(report["change_request_template_written"], false);
    assert_eq!(
        report["templates"],
        serde_json::json!({ "chosen": false, "source": "flag" })
    );
    assert!(!err.contains("--templates no"), "{err}");
    assert_eq!(templates(&told), [""; 0]);
    assert!(manifest(&told).contains("\n[init]\n# Whether `ns init` writes a change request template and issue forms in a repository that has none: true or false; false leaves them out for good.\ntemplates = false\n"));
    let again = framework_in(&told);
    assert_eq!(
        again["templates"],
        serde_json::json!({ "chosen": false, "source": "saved" })
    );
    assert_eq!(templates(&told), [""; 0]);

    // One that got them, and deleted them before a commit, says so in the settings.
    let later = Repo::bare();
    let (report, err) = said(&mut framework_cmd(&later));
    assert_eq!(report["templates"]["source"], "default");
    assert!(err.contains("run `ns init --templates no`"), "{err}");
    assert_eq!(templates(&later), TEMPLATES);
    for path in TEMPLATES {
        std::fs::remove_file(later.path.join(path)).unwrap();
    }
    std::fs::remove_dir(later.path.join(".github/ISSUE_TEMPLATE")).unwrap();
    let off = manifest(&later).replace("\ntemplates = true\n", "\ntemplates = false\n");
    std::fs::write(later.path.join(".nightshift/nightshift.toml"), off).unwrap();
    framework_in(&later);
    assert_eq!(templates(&later), [""; 0]);
    framework_cmd(&later)
        .args(["--templates", "yes"])
        .assert()
        .success();
    assert_eq!(templates(&later), TEMPLATES);
}

#[test]
fn an_answer_about_the_templates_that_cannot_be_read_stops_init_before_it_writes() {
    let repo = Repo::bare();
    std::fs::create_dir(repo.path.join(".nightshift")).unwrap();
    let text = "layer = \"framework\"\n[init]\ntemplates = \"no\"\n";
    std::fs::write(repo.path.join(".nightshift/nightshift.toml"), text).unwrap();
    let out = framework_cmd(&repo).assert().failure();
    let err = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
    assert!(err.contains("`init.templates`"), "{err}");
    assert!(err.contains("is not true or false"), "{err}");
    assert_eq!(changes(&repo), [".nightshift/nightshift.toml"]);
}

#[test]
fn init_names_each_file_it_wrote_or_changed() {
    let sorted = |mut files: Vec<String>| {
        files.sort();
        files
    };
    let named = |report: &serde_json::Value, field: &str| -> Vec<String> {
        serde_json::from_value(report[field].clone()).unwrap()
    };
    let framework = Repo::bare();
    let (report, _) = said(framework_cmd(&framework).args(["--deploys", "yes"]));
    let files = named(&report, "files_written");
    assert_eq!(files, sorted(changes(&framework)));
    for path in TEMPLATES.iter().chain(&["docs/agents/deploy.md"]) {
        assert!(files.iter().any(|f| f == path), "{path}: {files:?}");
    }
    let skills = named(&report, "skill_files_written");
    assert!(skills.contains(&".claude/skills/ns-grilling/SKILL.md".to_string()));
    assert_eq!(report["skills_written"], skills.len());

    let factory = Repo::bare();
    let files = named(&init_in(&factory), "files_written");
    assert_eq!(files, sorted(changes(&factory)));
    assert!(files.contains(&".github/CODEOWNERS".to_string()));

    // Only what differs, whoever the file belongs to.
    let again = Repo::bare();
    std::fs::write(again.path.join("AGENTS.md"), "# Mine\n").unwrap();
    std::fs::write(again.path.join("CLAUDE.md"), "# Mine too\n").unwrap();
    crate::common::git(&again.path, &["add", "."]);
    crate::common::git(&again.path, &["commit", "-q", "-m", "docs: add mine"]);
    let files = named(&framework_in(&again), "files_written");
    assert_eq!(files, sorted(changes(&again)));
    assert!(files.contains(&"CLAUDE.md".to_string()), "{files:?}");
    let report = framework_in(&again);
    for field in ["files_written", "skill_files_written", "skills_removed"] {
        assert_eq!(named(&report, field), Vec::<String>::new(), "{field}");
    }
}

#[test]
fn init_tells_a_repository_with_rules_of_its_own_once_that_only_ns_check_counts() {
    const NOTE: &str = "only a run of `ns check` counts";
    // The AGENTS.md that `ns` writes names `ns check`.
    let (_, err) = said(&mut framework_cmd(&Repo::bare()));
    assert!(!err.contains(NOTE), "{err}");
    let own = || {
        let repo = Repo::bare();
        std::fs::write(repo.path.join("AGENTS.md"), "Run `./check.sh`.\n").unwrap();
        repo
    };
    let repo = own();
    let (_, err) = said(&mut framework_cmd(&repo));
    assert!(err.contains(NOTE), "{err}");
    let (_, err) = said(&mut framework_cmd(&repo));
    assert!(!err.contains(NOTE), "{err}");
    let off = own();
    let (_, err) = said(framework_cmd(&off).args(["--check-before-finish", "no"]));
    assert!(!err.contains(NOTE), "{err}");
}

/// What `ns init` asks the forge for before it writes the issue forms.
const FORMS_READ: &str =
    "label list --limit 1000 --json name,description\napi orgs/{owner}/issue-types\n";

fn form(repo: &Repo, name: &str) -> String {
    let path = format!(".github/ISSUE_TEMPLATE/{name}.yml");
    std::fs::read_to_string(repo.path.join(path)).unwrap()
}

#[test]
fn on_github_init_writes_two_issue_forms_with_the_labels_the_repository_has() {
    let factory = Repo::bare();
    let report = init_in(&factory);
    assert_eq!(report["issue_forms_written"], 2);
    // The label it has just made, which the forge's list does not show yet, and no type.
    for name in ["feature", "bug"] {
        assert!(form(&factory, name).contains("\nlabels: [\"status:needs-triage\"]\nbody:\n"));
    }

    let framework = Repo::bare();
    gh(&framework);
    std::fs::write(
        framework.path.parent().unwrap().join("labels.json"),
        labels_json(&["bug"]),
    )
    .unwrap();
    assert_eq!(framework_in(&framework)["issue_forms_written"], 2);
    assert!(form(&framework, "bug").contains("\nlabels: [\"bug\"]\n"));
    assert!(!form(&framework, "feature").contains("\nlabels:"));
}

#[test]
fn init_leaves_a_repository_with_a_template_of_its_own_as_it_is() {
    let repo = Repo::bare();
    let dir = repo.path.join(".github/ISSUE_TEMPLATE");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("bug.yml"), "mine\n").unwrap();
    let report = framework_in(&repo);
    assert_eq!(report["issue_forms_written"], 0);
    assert_eq!(form(&repo, "bug"), "mine\n");
    assert!(!dir.join("feature.yml").exists());
    assert_eq!(gh_log(&repo), "");

    // One it wrote and a person then deleted stays deleted, and so do both once committed.
    let repo = Repo::bare();
    framework_in(&repo);
    std::fs::remove_file(repo.path.join(".github/ISSUE_TEMPLATE/feature.yml")).unwrap();
    assert_eq!(framework_in(&repo)["issue_forms_written"], 0);
    let git = |args: &[&str]| crate::common::git(&repo.path, args);
    git(&["add", ".github/ISSUE_TEMPLATE"]);
    git(&["commit", "-q", "-m", "chore: add the bug form"]);
    git(&["rm", "-q", "-r", ".github/ISSUE_TEMPLATE"]);
    assert_eq!(framework_in(&repo)["issue_forms_written"], 0);
    git(&["commit", "-q", "-m", "chore: remove the bug form"]);
    assert_eq!(framework_in(&repo)["issue_forms_written"], 0);
    assert!(!repo.path.join(".github/ISSUE_TEMPLATE").exists());
}

#[test]
fn init_says_that_a_workflow_it_leaves_alone_does_not_read_the_commit() {
    let repo = Repo::bare();
    let dir = repo.path.join(".github/workflows");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("closes-unit.yml"), "mine\n").unwrap();
    let (_, err) = said(&mut framework_cmd(&repo));
    assert!(err.contains("closes-unit.yml does not call"), "{err}");
    assert!(!err.contains("pr-title.yml does not call"), "{err}");
}

/// A `gh` whose repository, `o/r`, has the default branch `main` with no rule, which logs what it is
/// sent.
fn unruled_gh(repo: &Repo) {
    unruled_gh_of(repo, "o/r", "o/r");
}

/// The same, which takes the checkout for `changed` and answers for `o/r` with `origin`.
fn unruled_gh_of(repo: &Repo, changed: &str, origin: &str) {
    let tmp = repo.path.parent().unwrap();
    script(
        &tmp.join("bin"),
        "gh",
        &format!(
            r#"echo "$@" >> "{log}"
case "$*" in
  *--input*) cat >> "{log}";;
  *rules/branches/main*) if grep -q -e --input "{log}"; then echo '[[{{"type":"required_status_checks","parameters":{{"required_status_checks":[{{"context":"Conventional Commit title"}},{{"context":"Closes a unit"}},{{"context":"One commit"}}]}}}}]]'; else echo '[[]]'; fi;;
  *graphql*) echo '{{"data":{{"repository":{{"mergeQueue":{{"id":"q"}}}}}}}}';;
  "api apps/github-actions") echo '{{"id":15368}}';;
  */protection) echo 'gh: Branch not protected (HTTP 404)' >&2; exit 1;;
  "api --hostname github.com repos/o/r") echo '{{"html_url":"https://github.com/{origin}"}}';;
  "api repos/"*) echo '{{"default_branch":"main","html_url":"https://github.com/{changed}"}}';;
esac"#,
            log = tmp.join("gh.log").display()
        ),
    );
}

const CREATES: &str = "api --method POST repos/{owner}/{repo}/rulesets --input -";

#[test]
fn init_has_the_forge_require_the_checks_once_when_told_yes_and_never_when_told_no() {
    let repo = Repo::bare();
    let mut cmd = framework_cmd(&repo);
    unruled_gh(&repo);
    let (report, _) = said(cmd.args(["--require-checks", "no"]));
    assert_eq!(report["checks_required"], "declined");
    assert!(!gh_log(&repo).contains("rules"), "{}", gh_log(&repo));
    let run = |answer: &str| {
        let mut cmd = framework_cmd(&repo);
        unruled_gh(&repo);
        said(cmd.args(["--require-checks", answer]))
    };
    let (report, err) = run("yes");
    assert_eq!(report["checks_required"], "created");
    assert!(
        err.contains(
            "`Conventional Commit title`, `Closes a unit`, `One commit` on main of github.com/o/r"
        ),
        "{err}"
    );
    assert!(gh_log(&repo).contains(CREATES), "{}", gh_log(&repo));
    assert_eq!(run("yes").0["checks_required"], "already");
    assert_eq!(gh_log(&repo).matches("--method").count(), 1);
}

/// Nobody is asked, so only the repository that `origin` points at is changed.
#[test]
fn the_flag_leaves_the_rules_of_another_repository_than_origin_alone() {
    let repo = Repo::bare();
    let mut cmd = framework_cmd(&repo);
    unruled_gh_of(&repo, "up/stream", "o/r");
    let (report, err) = said(cmd.args(["--require-checks", "yes"]));
    assert_eq!(report["checks_required"], "by_hand");
    assert_eq!(report["workflows_written"], 4);
    for part in [
        "no branch rule was changed",
        "`gh` takes this repository for github.com/up/stream, but `origin` is github.com/o/r",
        "`gh repo set-default github.com/o/r`",
    ] {
        assert!(err.contains(part), "{part}: {err}");
    }
    assert!(!gh_log(&repo).contains("--method"), "{}", gh_log(&repo));
}

#[test]
fn the_flag_changes_a_repository_that_was_renamed_since_it_was_cloned() {
    let repo = Repo::bare();
    let mut cmd = framework_cmd(&repo);
    unruled_gh_of(&repo, "O/New", "o/new");
    let (report, err) = said(cmd.args(["--require-checks", "yes"]));
    assert_eq!(report["checks_required"], "created");
    assert!(err.contains("on main of github.com/O/New."), "{err}");
}

/// `script` gives `ns` a terminal, so a person's answer can be typed.
#[test]
fn on_a_terminal_only_a_typed_yes_makes_the_rule() {
    for (typed, result) in [("", "declined"), ("no", "declined"), ("yes", "created")] {
        let repo = Repo::bare();
        framework_in(&repo);
        // A fork, whose question names the repository it would change.
        unruled_gh_of(&repo, "up/stream", "o/r");
        let ns = assert_cmd::cargo::cargo_bin("ns");
        let bin = repo.path.parent().unwrap().join("bin");
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        let out = Command::new("script")
            .args(["-qec", &format!("'{}' init", ns.display()), "/dev/null"])
            .env("PATH", path)
            .current_dir(&repo.path)
            .write_stdin(format!("{typed}\n"))
            .assert()
            .success();
        let shown = String::from_utf8_lossy(&out.get_output().stdout).into_owned();
        assert!(
            shown.contains("before a change merges into main of github.com/up/stream?"),
            "{shown}"
        );
        assert!(
            shown.contains(&format!("\"checks_required\":\"{result}\"")),
            "{shown}"
        );
        assert_eq!(gh_log(&repo).contains(CREATES), result == "created");
    }
}

#[test]
fn a_check_whose_workflow_does_not_report_it_is_not_required() {
    let repo = Repo::bare();
    let dir = repo.path.join(".github/workflows");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("one-commit.yml"), "mine\n").unwrap();
    let mut cmd = framework_cmd(&repo);
    unruled_gh(&repo);
    let (report, err) = said(cmd.args(["--require-checks", "yes"]));
    assert_eq!(report["checks_required"], "created");
    assert!(err.contains("one-commit.yml is not a workflow"), "{err}");
    let log = gh_log(&repo);
    assert!(
        log.contains("\"Closes a unit\"") && !log.contains("One commit"),
        "{log}"
    );
}

/// The forge has a merge queue, which would wait for a check of a workflow that never runs in it.
#[test]
fn a_check_that_does_not_report_in_the_merge_queue_there_is_is_not_required() {
    let repo = Repo::bare();
    let dir = repo.path.join(".github/workflows");
    std::fs::create_dir_all(&dir).unwrap();
    let mine = "on: pull_request\njobs:\n  a:\n    name: One commit\n    runs-on: x\n    steps: [{ run: a }]\n";
    std::fs::write(dir.join("one-commit.yml"), mine).unwrap();
    let mut cmd = framework_cmd(&repo);
    unruled_gh(&repo);
    let (report, err) = said(cmd.args(["--require-checks", "yes"]));
    assert_eq!(report["checks_required"], "created");
    assert!(err.contains("main has a merge queue"), "{err}");
    let log = gh_log(&repo);
    assert!(
        log.contains("\"Closes a unit\"") && !log.contains("\"One commit\""),
        "{log}"
    );
}

#[test]
fn rules_that_cannot_be_read_are_left_alone_and_init_says_what_to_add() {
    let repo = Repo::bare();
    let mut cmd = framework_cmd(&repo);
    script(
        &repo.path.parent().unwrap().join("bin"),
        "gh",
        "echo 'gh: Must have admin rights (HTTP 403)' >&2; exit 1",
    );
    let (report, err) = said(cmd.args(["--require-checks", "yes", "--closes-issue", "no"]));
    assert_eq!(report["checks_required"], "by_hand");
    assert!(err.contains("no branch rule was changed"), "{err}");
    assert!(
        err.contains("require: `Conventional Commit title`, `One commit`"),
        "{err}"
    );
}

#[test]
fn an_existing_closes_unit_workflow_is_left_alone() {
    let repo = Repo::bare();
    let dir = repo.path.join(".github/workflows");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("closes-unit.yml"), "mine\n").unwrap();
    std::fs::write(dir.join("pr-title.yml"), "mine\n").unwrap();
    std::fs::write(dir.join("one-commit.yml"), "mine\n").unwrap();
    // The script.
    assert_eq!(init_in(&repo)["workflows_written"], 1);
    assert_eq!(
        std::fs::read_to_string(dir.join("closes-unit.yml")).unwrap(),
        "mine\n"
    );
}

/// A repository whose settings name `closes-issue.yml`, which it has, as its own check that a change
/// closes an issue.
fn with_own_check() -> Repo {
    let repo = Repo::bare();
    let dir = repo.path.join(".github/workflows");
    std::fs::create_dir_all(&dir).unwrap();
    let own = "on: [pull_request, merge_group]\njobs:\n  a:\n    name: Closes an issue\n    runs-on: x\n    steps: [{ run: a }]\n";
    std::fs::write(dir.join("closes-issue.yml"), own).unwrap();
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "layer = \"framework\"\n[conventions]\ncloses_issue_check = { workflow = \".github/workflows/closes-issue.yml\", name = \"Closes an issue\" }\n",
    )
    .unwrap();
    repo
}

#[test]
fn a_check_of_the_repositorys_own_gets_no_second_one_and_is_required_by_its_own_name() {
    let repo = with_own_check();
    let run = || {
        let mut cmd = framework_cmd(&repo);
        unruled_gh(&repo);
        said(cmd.args(["--require-checks", "yes"]))
    };
    let (report, err) = run();
    // The workflows of the other two conventions and the script they call.
    assert_eq!(report["workflows_written"], 3);
    assert!(!repo.path.join(".github/workflows/closes-unit.yml").exists());
    assert!(!err.contains("delete it"), "{err}");
    assert_eq!(report["checks_required"], "created");
    let log = gh_log(&repo);
    assert!(
        log.contains("\"Closes an issue\"") && !log.contains("Closes a unit"),
        "{log}"
    );
    assert!(manifest(&repo).contains("closes_issue_check = { workflow"));
    assert_eq!(run().0["workflows_written"], 0);
}

#[test]
fn with_only_a_check_of_the_repositorys_own_init_writes_nothing_for_the_forge_to_run() {
    let repo = with_own_check();
    let args = ["--conventional-titles", "no", "--one-commit", "no"];
    let (report, _) = said(framework_cmd(&repo).args(args));
    assert_eq!(report["workflows_written"], 0);
    assert!(!repo.path.join(".github/scripts").exists());
}

#[test]
fn a_setting_of_an_own_check_that_cannot_be_read_stops_init_before_it_writes() {
    let repo = Repo::bare();
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    let text = "layer = \"framework\"\n[conventions]\none_commit_check = \"One\"\n";
    std::fs::write(repo.path.join(".nightshift/nightshift.toml"), text).unwrap();
    let assert = framework_cmd(&repo).assert().failure();
    let err = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
    assert!(err.contains("`conventions.one_commit_check`"), "{err}");
    assert_eq!(manifest(&repo), text);
    assert!(!repo.path.join("AGENTS.md").exists());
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
        "\n## What this is\n\n<!-- ",
        "\n## Where the risks are\n\n<!-- ",
        "\n## What is costly to fix\n\n<!-- ",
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

const DEPLOY: &str = "- **Deploy**: `docs/agents/deploy.md` says how the project is deployed, checked and rolled back, and the skill `ns-sdlc-release` makes a release by it. Never deploy or publish without the authorization it names.\n";

#[test]
fn a_project_that_deploys_gets_the_page_once_with_a_line_that_leads_to_it() {
    let repo = Repo::bare();
    let run = |answer: &str| said(framework_cmd(&repo).args(["--deploys", answer])).0;
    let page = repo.path.join("docs/agents/deploy.md");
    assert_eq!(run("no")["deploy_page"], "declined");
    assert!(!page.exists());
    assert!(!agents(&repo).contains("deploy"), "{}", agents(&repo));

    assert_eq!(run("yes")["deploy_page"], "written");
    let text = std::fs::read_to_string(&page).unwrap();
    for part in [
        "\nA session does not deploy, publish or roll back anything without the authorization this page names.",
        "\n| Environment or channel | Who may authorize a deploy to it |\n",
        "\n## Deploy\n\nReplace this with the command",
        "\n## Healthy\n\nReplace this with ",
        "\n## Roll back\n\nReplace this with ",
        "\n```guarded\nReplace this with ",
        "Where there is no way back, as with some firmware or a published version, say so, and say what is checked before the deploy instead.",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(agents(&repo).ends_with(DEPLOY), "{}", agents(&repo));
    // The same run gives it the skill, and the hook that asks before a guarded command.
    let skill = ".claude/skills/ns-sdlc-release/SKILL.md";
    assert!(repo.path.join(skill).is_file());
    let settings = std::fs::read_to_string(repo.path.join(".claude/settings.json")).unwrap();
    assert!(settings.contains("ns hook run pre-tool"), "{settings}");

    std::fs::write(&page, "mine\n").unwrap();
    let linked = agents(&repo);
    for answer in ["yes", "no"] {
        assert_eq!(run(answer)["deploy_page"], "there");
        assert_eq!(std::fs::read_to_string(&page).unwrap(), "mine\n");
        assert_eq!(agents(&repo), linked);
    }
}

/// A page of a person's own is named in `AGENTS.md` only when somebody says that the project deploys.
#[test]
fn a_deploy_page_that_is_there_is_linked_only_on_a_yes() {
    let repo = Repo::bare();
    let page = repo.path.join("docs/agents/deploy.md");
    std::fs::create_dir_all(page.parent().unwrap()).unwrap();
    std::fs::write(&page, "mine\n").unwrap();
    for answer in [&["--deploys", "no"][..], &[]] {
        let (report, _) = said(framework_cmd(&repo).args(answer));
        assert_eq!(report["deploy_page"], "there", "{answer:?}");
        assert!(!agents(&repo).contains("deploy"), "{}", agents(&repo));
    }
    let (report, _) = said(framework_cmd(&repo).args(["--deploys", "yes"]));
    assert_eq!(report["deploy_page"], "there");
    assert!(agents(&repo).ends_with(DEPLOY), "{}", agents(&repo));
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "mine\n");
}

#[test]
fn with_nobody_to_say_whether_the_project_deploys_nothing_is_written_and_the_flag_is_named() {
    let repo = Repo::bare();
    let (report, err) = said(&mut framework_cmd(&repo));
    assert_eq!(report["deploy_page"], "not_asked");
    assert!(err.contains("`ns init --deploys yes`"), "{err}");
    assert!(!repo.path.join("docs/agents/deploy.md").exists());
}

/// `script` gives `ns` a terminal. The questions before this one are answered with their defaults.
#[test]
fn on_a_terminal_only_a_typed_yes_writes_the_deploy_page() {
    for (typed, result) in [("", "declined"), ("yes", "written")] {
        let repo = Repo::bare();
        crate::common::git(&repo.path, &["remote", "remove", "origin"]);
        let ns = assert_cmd::cargo::cargo_bin("ns");
        let init = format!("'{}' init --check true", ns.display());
        let run = |typed: &str| {
            let out = Command::new("script")
                .args(["-qec", &init, "/dev/null"])
                .current_dir(&repo.path)
                .write_stdin(typed.to_string())
                .assert()
                .success();
            String::from_utf8_lossy(&out.get_output().stdout).into_owned()
        };
        let question = "Does the project deploy or publish anything? [y/N]";
        let shown = run(&format!("\n\n\n\n\n{typed}\n"));
        assert!(shown.contains(question), "{shown}");
        assert!(
            shown.contains(&format!("\"deploy_page\":\"{result}\"")),
            "{shown}"
        );
        let page = repo.path.join("docs/agents/deploy.md");
        assert_eq!(page.exists(), result == "written");
        // Like what the project is, it is asked once.
        assert!(!run("").contains(question));
    }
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
    for name in ["closes-unit.yml", "one-commit.yml", "pr-title.yml"] {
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
            ".nightshift/nightshift.toml",
            "AGENTS.md",
            "CLAUDE.md",
            "REVIEW.md",
            "docs/CODING_STANDARDS.md",
            "docs/agents/how-to-run.md",
            "docs/agents/stack.md"
        ]
    );
    assert!(repo
        .path
        .join(".claude/skills/ns-sdlc-build/SKILL.md")
        .is_file());
    let text = manifest(&repo);
    assert!(text.contains("\nlayer = \"framework\"\n"), "{text}");
    let tables: Vec<&str> = text.lines().filter(|l| l.starts_with('[')).collect();
    assert_eq!(tables, ["[conventions]", "[check]", "[init]"], "{text}");
    let hooks = settings(&repo)["hooks"].to_string();
    assert!(hooks.contains("ns repository sync"), "{hooks}");
    assert!(hooks.contains("ns hook run finish"), "{hooks}");
    assert!(!hooks.contains("ns hook run session-start"), "{hooks}");
    assert!(hooks.contains("ns hook run pre-tool"), "{hooks}");
}

#[test]
fn init_told_no_leaves_out_the_hooks_that_hold_a_session_to_the_checks_and_keeps_the_answer() {
    let repo = Repo::bare();
    crate::common::git(&repo.path, &["remote", "remove", "origin"]);
    let report = framework_in(&repo);
    assert_eq!(
        report["check_before_finish"],
        serde_json::json!({ "chosen": true, "source": "default" })
    );
    assert!(manifest(&repo).contains("\nbefore_finish = true\n"));
    Command::cargo_bin("ns")
        .unwrap()
        .args(["init", "--check-before-finish", "no"])
        .current_dir(&repo.path)
        .assert()
        .success();
    let text = manifest(&repo);
    assert!(text.contains("\nbefore_finish = false\n"), "{text}");
    let again = framework_in(&repo);
    assert_eq!(
        again["check_before_finish"],
        serde_json::json!({ "chosen": false, "source": "saved" })
    );
    let hooks = settings(&repo)["hooks"].to_string();
    assert!(!hooks.contains("ns hook run finish"), "{hooks}");
    assert!(!hooks.contains("ns hook run prompt"), "{hooks}");
}

#[test]
fn init_with_the_factory_adds_to_the_framework_what_is_missing() {
    let upgraded = Repo::bare();
    framework_in(&upgraded);
    std::fs::write(upgraded.path.join("docs/agents/stack.md"), "mine\n").unwrap();
    let report = init_in(&upgraded);
    assert_eq!(report["layer"], "factory");
    assert_eq!(report["labels_created"].as_array().unwrap().len(), 28);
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
    let agents =
        "# Mine\n\nSee `docs/CODING_STANDARDS.md`, `.nightshift/check`, `docs/agents/` and `ns-sdlc-<stage>`.\n";
    let mine = [
        ("AGENTS.md", agents),
        ("CLAUDE.md", "mine, and @AGENTS.md\n"),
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
