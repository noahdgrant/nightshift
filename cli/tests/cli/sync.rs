use crate::common::{git, script, Repo};

use assert_cmd::Command;

fn sync_in(dir: &std::path::Path) -> serde_json::Value {
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["repository", "sync"])
        .env_remove("NS_DEV")
        .current_dir(dir)
        .assert()
        .success();
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

fn skill_file(repo: &Repo, name: &str) -> std::path::PathBuf {
    repo.path.join(".claude/skills").join(name).join("SKILL.md")
}

fn shipped(name: &str) -> String {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../skills");
    std::fs::read_to_string(dir.join(name).join("SKILL.md")).unwrap()
}

#[test]
fn sync_writes_every_skill_where_claude_finds_it() {
    let repo = Repo::new();
    let report = sync_in(&repo.path);
    assert_eq!(report["synced"][0]["harness"], "claude");
    assert_eq!(report["synced"][0]["dir"], ".claude/skills");
    assert_eq!(report["synced"][0]["written"], 20);
    // `ns self install` puts it with the user's own, and a session would find it twice.
    assert!(!skill_file(&repo, "ns-setup").exists());
    assert_eq!(
        std::fs::read_to_string(skill_file(&repo, "ns-grilling")).unwrap(),
        shipped("ns-grilling")
    );
}

const HELD: &str = "\ndisable-model-invocation: true\n";

/// The skills of the checkout at `dir` that run only when the user types their name.
fn held_in(dir: &std::path::Path) -> Vec<String> {
    let mut held: Vec<String> = std::fs::read_dir(dir.join(".claude/skills"))
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| {
            let text = std::fs::read_to_string(e.path().join("SKILL.md")).unwrap();
            text.contains(HELD)
        })
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    held.sort();
    held
}

#[test]
fn in_a_persons_checkout_a_session_may_start_the_review_itself() {
    let repo = Repo::new();
    sync_in(&repo.path);
    assert_eq!(held_in(&repo.path), ["ns-triage"]);
    assert_eq!(
        std::fs::read_to_string(skill_file(&repo, "ns-sdlc-review")).unwrap(),
        shipped("ns-sdlc-review")
    );
}

/// A workspace of unit 7, where `ns` makes them.
fn unit_workspace(repo: &Repo) -> std::path::PathBuf {
    let workspace = repo.workspace("7");
    let path = workspace.to_string_lossy();
    git(&repo.path, &["worktree", "add", "-q", "-b", "ns/7", &path]);
    workspace
}

const STATE_SKILLS: [&str; 8] = [
    "ns-sdlc-build",
    "ns-sdlc-plan",
    "ns-sdlc-review",
    "ns-sdlc-ship",
    "ns-sdlc-spec",
    "ns-triage",
    "ns-troubleshoot",
    "ns-verify-review",
];

#[test]
fn in_a_units_workspace_no_states_skill_starts_by_itself() {
    let repo = Repo::new();
    let workspace = unit_workspace(&repo);
    sync_in(&workspace);
    assert_eq!(held_in(&workspace), STATE_SKILLS);
}

#[test]
fn in_development_a_units_workspace_holds_the_states_skills_too() {
    let repo = Repo::new();
    source_skill(&repo, "ns-sdlc-review", "SOURCE\n");
    source_skill(&repo, "ns-grilling", "SOURCE\n");
    git(&repo.path, &["add", "skills"]);
    git(&repo.path, &["commit", "-q", "-m", "skills"]);
    let workspace = unit_workspace(&repo);
    sync_dev_in(&workspace);
    assert_eq!(held_in(&workspace), STATE_SKILLS);
    let linked = workspace.join(".claude/skills/ns-grilling");
    assert!(linked.symlink_metadata().unwrap().is_symlink());
}

#[test]
fn sync_run_again_writes_nothing_and_repairs_an_edited_skill() {
    let repo = Repo::new();
    sync_in(&repo.path);
    assert_eq!(sync_in(&repo.path)["synced"][0]["written"], 0);
    std::fs::write(skill_file(&repo, "ns-grilling"), "EDITED\n").unwrap();
    assert_eq!(sync_in(&repo.path)["synced"][0]["written"], 1);
    assert_eq!(
        std::fs::read_to_string(skill_file(&repo, "ns-grilling")).unwrap(),
        shipped("ns-grilling")
    );
}

fn settings(repo: &Repo) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(repo.path.join(".claude/settings.json")).unwrap())
        .unwrap()
}

const SESSION_START: &str = "command -v ns >/dev/null 2>&1 && ns hook run session-start || true";
/// The tools of an MCP server that merge.
const MERGES: &str = "mcp__.*[Mm]erge.*";
const PRE_TOOL: &str = "command -v ns >/dev/null 2>&1 && ns hook run pre-tool || true";
const PROMPT: &str = "command -v ns >/dev/null 2>&1 && ns hook run prompt || true";
const FINISH: &str = "command -v ns >/dev/null 2>&1 && ns hook run finish || true";

#[test]
fn sync_installs_the_hooks_that_hold_a_supervising_session_to_the_rules() {
    let repo = Repo::new();
    let report = sync_in(&repo.path);
    assert_eq!(
        report["hooks"],
        serde_json::json!([{ "harness": "claude", "written": true }])
    );
    assert_eq!(
        settings(&repo),
        serde_json::json!({
            "hooks": {
                "SessionStart": [
                    { "hooks": [{ "type": "command", "command": SESSION_START }] }
                ],
                "PreToolUse": [
                    { "matcher": "Bash", "hooks": [{ "type": "command", "command": PRE_TOOL }] },
                    { "matcher": MERGES, "hooks": [{ "type": "command", "command": PRE_TOOL }] }
                ],
                "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": PROMPT }] }],
                "Stop": [{ "hooks": [{ "type": "command", "command": FINISH }] }]
            }
        })
    );
    assert_eq!(sync_in(&repo.path)["hooks"][0]["written"], false);
}

#[test]
fn sync_replaces_the_hooks_an_older_ns_wrote_and_leaves_the_rest() {
    let repo = Repo::new();
    std::fs::create_dir_all(repo.path.join(".claude")).unwrap();
    std::fs::write(
        repo.path.join(".claude/settings.json"),
        r#"{"permissions":{"allow":["Bash(ls)"]},"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo hi"},{"type":"command","command":"ns hook orient"}]}],"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"ns hook guard"}]}],"Stop":[]}}"#,
    )
    .unwrap();
    assert_eq!(sync_in(&repo.path)["hooks"][0]["written"], true);
    assert_eq!(
        settings(&repo),
        serde_json::json!({
            "permissions": { "allow": ["Bash(ls)"] },
            "hooks": {
                "SessionStart": [
                    { "hooks": [{ "type": "command", "command": "echo hi" }] },
                    { "hooks": [{ "type": "command", "command": SESSION_START }] }
                ],
                "PreToolUse": [
                    { "matcher": "Bash", "hooks": [{ "type": "command", "command": PRE_TOOL }] },
                    { "matcher": MERGES, "hooks": [{ "type": "command", "command": PRE_TOOL }] }
                ],
                "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": PROMPT }] }],
                "Stop": [{ "hooks": [{ "type": "command", "command": FINISH }] }]
            }
        })
    );
}

#[test]
fn the_hooks_that_hold_a_session_to_the_checks_are_for_the_framework_too_and_have_their_own_setting(
) {
    let repo = Repo::bare();
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    let manifest = repo.path.join(".nightshift/nightshift.toml");
    std::fs::write(&manifest, "layer = \"framework\"\n").unwrap();
    sync_in(&repo.path);
    assert_eq!(
        settings(&repo),
        serde_json::json!({
            "hooks": {
                "PreToolUse": [
                    { "matcher": "Bash", "hooks": [{ "type": "command", "command": PRE_TOOL }] },
                    { "matcher": MERGES, "hooks": [{ "type": "command", "command": PRE_TOOL }] }
                ],
                "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": PROMPT }] }],
                "Stop": [{ "hooks": [{ "type": "command", "command": FINISH }] }]
            }
        })
    );
    std::fs::write(
        &manifest,
        "layer = \"factory\"\n\n[check]\nbefore_finish = false\n",
    )
    .unwrap();
    sync_in(&repo.path);
    let hooks = settings(&repo)["hooks"].to_string();
    assert!(hooks.contains(PRE_TOOL), "{hooks}");
    assert!(
        !hooks.contains("Stop") && !hooks.contains("UserPromptSubmit"),
        "{hooks}"
    );
}

/// The session-start hook `ns init` writes, as a version before noun verb wrote it.
const SYNC_HOOK_OLD: &str = "command -v ns >/dev/null 2>&1 && ns sync >/dev/null || true";
const SYNC_HOOK: &str = "command -v ns >/dev/null 2>&1 && ns repository sync >/dev/null || true";

#[test]
fn sync_rewrites_the_old_sync_hook_to_the_new_spelling_where_it_stood() {
    let repo = Repo::new();
    std::fs::create_dir_all(repo.path.join(".claude")).unwrap();
    std::fs::write(
        repo.path.join(".claude/settings.json"),
        format!(
            r#"{{"hooks":{{"SessionStart":[{{"hooks":[{{"type":"command","command":"{SYNC_HOOK_OLD}"}}]}},{{"hooks":[{{"type":"command","command":"echo hi"}}]}}]}}}}"#
        ),
    )
    .unwrap();
    sync_in(&repo.path);
    let start = &settings(&repo)["hooks"]["SessionStart"];
    assert_eq!(
        start[0],
        serde_json::json!({ "hooks": [{ "type": "command", "command": SYNC_HOOK }] })
    );
    assert_eq!(
        start[1],
        serde_json::json!({ "hooks": [{ "type": "command", "command": "echo hi" }] })
    );
}

#[test]
fn sync_adds_no_sync_hook_to_settings_that_had_none() {
    let repo = Repo::new();
    sync_in(&repo.path);
    let text = std::fs::read_to_string(repo.path.join(".claude/settings.json")).unwrap();
    assert!(!text.contains("sync"), "{text}");
}

#[test]
fn with_the_hooks_turned_off_sync_removes_them_and_leaves_the_rest() {
    let repo = Repo::new();
    sync_in(&repo.path);
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "[supervise]\nhooks = false\n\n[check]\nbefore_finish = false\nbefore_merge = false\n",
    )
    .unwrap();
    let mut with_mine = settings(&repo);
    with_mine["hooks"]["SessionStart"]
        .as_array_mut()
        .unwrap()
        .insert(
            0,
            serde_json::json!({ "hooks": [{ "type": "command", "command": "echo hi" }] }),
        );
    std::fs::write(
        repo.path.join(".claude/settings.json"),
        with_mine.to_string(),
    )
    .unwrap();
    assert_eq!(sync_in(&repo.path)["hooks"][0]["written"], true);
    assert_eq!(
        settings(&repo),
        serde_json::json!({
            "hooks": {
                "SessionStart": [{ "hooks": [{ "type": "command", "command": "echo hi" }] }]
            }
        })
    );
}

#[test]
fn a_hooks_setting_that_is_not_true_or_false_fails_sync() {
    let repo = Repo::new();
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "[supervise]\nhooks = 1\n",
    )
    .unwrap();
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["repository", "sync"])
        .current_dir(&repo.path)
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
    assert!(stderr.contains("`supervise.hooks`"), "{stderr}");
}

#[test]
fn the_skills_are_not_changes_to_the_repository() {
    let repo = Repo::bare();
    sync_in(&repo.path);
    assert_eq!(git(&repo.path, &["status", "--porcelain"]), "");
}

/// `ns-design-doc` as 0.19.1 shipped it. The skill has another name now.
const RELEASED: &str = include_str!("../fixtures/retired_skills/ns-design-doc.md");

fn skill_put(dir: &std::path::Path, name: &str, text: &str) -> std::path::PathBuf {
    let skill = dir.join(name);
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(skill.join("SKILL.md"), text).unwrap();
    skill
}

#[test]
fn sync_takes_away_a_released_copy_of_a_renamed_skill_as_written_in_any_checkout() {
    let repo = Repo::new();
    let skills = repo.path.join(".claude/skills");
    let held = RELEASED.replacen("\n---\n", &format!("{HELD}---\n"), 1);
    for text in [RELEASED, &held] {
        let old = skill_put(&skills, "ns-design-doc", text);
        assert_eq!(sync_in(&repo.path)["synced"][0]["removed"], 1);
        assert!(!old.exists());
    }
    assert!(skill_file(&repo, "ns-sdlc-plan").is_file());
}

#[test]
fn sync_takes_away_a_development_link_to_a_renamed_skill_once_it_leads_nowhere() {
    let repo = Repo::new();
    let link = repo.path.join(".claude/skills/ns-build");
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink("../../skills/ns-build", &link).unwrap();
    let own = skill_put(&repo.path.join("skills"), "ns-build", "MINE\n");
    assert_eq!(sync_in(&repo.path)["synced"][0]["removed"], 0);
    std::fs::remove_dir_all(own).unwrap();
    assert_eq!(sync_in(&repo.path)["synced"][0]["removed"], 1);
    assert!(link.symlink_metadata().is_err());
}

#[test]
fn sync_takes_away_no_skill_that_a_person_wrote_or_changed() {
    let repo = Repo::new();
    let skills = repo.path.join(".claude/skills");
    let edited = format!("{RELEASED}\nOur own rule.\n");
    let with_a_script = skill_put(&skills, "ns-design-doc", RELEASED);
    std::fs::write(with_a_script.join("run.sh"), "mine\n").unwrap();
    let elsewhere = skill_put(&repo.path.join("tools"), "build", RELEASED);
    let link = skills.join("ns-build");
    std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
    let kept = [
        (skill_put(&skills, "ns-mine", "MINE\n"), "MINE\n"),
        (skill_put(&skills, "my-skill", "MINE\n"), "MINE\n"),
        (skill_put(&skills, "ns-review", "MINE\n"), "MINE\n"),
        (skill_put(&skills, "ns-verify", &edited), &edited),
        (with_a_script, RELEASED),
        (link, RELEASED),
    ];
    assert_eq!(sync_in(&repo.path)["synced"][0]["removed"], 0);
    // An edit is what keeps this one: its name and the rest of its text are those of a release.
    let changed = skill_put(&skills, "ns-design-doc", &edited);
    std::fs::remove_file(changed.join("run.sh")).unwrap();
    assert_eq!(sync_in(&repo.path)["synced"][0]["removed"], 0);
    assert!(changed.join("SKILL.md").is_file());
    for (skill, text) in &kept[..4] {
        let have = std::fs::read_to_string(skill.join("SKILL.md")).unwrap();
        assert_eq!(have, *text, "{}", skill.display());
    }
    assert!(kept[5].0.join("SKILL.md").is_file());
}

/// Commits a copy a release wrote at `at` in the repository at `top`, and syncs `repo`.
fn committed_copy_is_kept(repo: &Repo, top: &std::path::Path, at: &str) {
    let copy = skill_put(&top.join(at), "ns-design-doc", RELEASED);
    git(top, &["add", "-f", "."]);
    git(top, &["commit", "-q", "-m", "our own"]);
    assert_eq!(sync_in(&repo.path)["synced"][0]["removed"], 0);
    assert!(copy.join("SKILL.md").is_file());
    // Out of git it is one that `ns` wrote, so what kept it is the commit.
    git(top, &["rm", "-q", "-r", "--cached", "."]);
    assert_eq!(sync_in(&repo.path)["synced"][0]["removed"], 1);
    assert!(!copy.exists());
}

#[test]
fn a_committed_copy_is_kept_wherever_the_skills_folder_really_is() {
    let link = |to: &str, at: std::path::PathBuf| {
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(to, at).unwrap();
    };

    let plain = Repo::bare();
    committed_copy_is_kept(&plain, &plain.path, ".claude/skills");

    let linked_parent = Repo::bare();
    link("agents", linked_parent.path.join(".claude"));
    committed_copy_is_kept(&linked_parent, &linked_parent.path, "agents/skills");

    let chain = Repo::bare();
    link("../shared/skills", chain.path.join(".claude/skills"));
    link("real", chain.path.join("shared/skills"));
    committed_copy_is_kept(&chain, &chain.path, "shared/real");

    // A repository inside the repository, which is what a submodule is on disk.
    let nested = Repo::bare();
    let inner = nested.path.join(".claude/skills");
    std::fs::create_dir_all(&inner).unwrap();
    git(&inner, &["init", "-q"]);
    git(&inner, &["config", "user.email", "t@example.com"]);
    git(&inner, &["config", "user.name", "t"]);
    committed_copy_is_kept(&nested, &inner, "");
}

#[test]
fn a_hook_in_a_linked_worktree_keeps_a_committed_copy() {
    let repo = Repo::bare();
    skill_put(&repo.path.join(".claude/skills"), "ns-design-doc", RELEASED);
    git(&repo.path, &["add", "."]);
    git(&repo.path, &["commit", "-q", "-m", "our own"]);
    let linked = repo.path.parent().unwrap().join("linked");
    let at = linked.to_string_lossy();
    git(&repo.path, &["worktree", "add", "-q", "-b", "other", &at]);
    // Git sends what a hook prints to its own stderr.
    let said = linked.parent().unwrap().join("said.json");
    let ns = assert_cmd::cargo::cargo_bin("ns");
    let sync = format!(
        "test -n \"$GIT_DIR\" && env -u NS_DEV NS_DISPATCHED=1 '{}' repository sync >'{}'",
        ns.display(),
        said.display()
    );
    let hooks = repo.path.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    script(&hooks, "pre-commit", &sync);
    git(&linked, &["commit", "-q", "--allow-empty", "-m", "x"]);
    let report: serde_json::Value = serde_json::from_slice(&std::fs::read(&said).unwrap()).unwrap();
    assert_eq!(report["synced"][0]["removed"], 0);
    let copy = linked.join(".claude/skills/ns-design-doc/SKILL.md");
    assert!(copy.is_file());
}

#[test]
fn an_old_copy_whose_folder_is_in_no_repository_is_left_and_said() {
    let repo = Repo::new();
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), repo.path.join(".claude")).unwrap();
    let old = skill_put(&outside.path().join("skills"), "ns-design-doc", RELEASED);
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["repository", "sync"])
        .env_remove("NS_DEV")
        .current_dir(&repo.path)
        .assert()
        .success();
    let said = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
    assert!(
        said.contains("left the skills of an earlier ns in .claude/skills"),
        "{said}"
    );
    assert!(old.exists());
}

#[test]
fn a_workspace_of_the_repository_ignores_the_skills_too() {
    let repo = Repo::bare();
    sync_in(&repo.path);
    let workspace = repo.path.parent().unwrap().join("other");
    git(
        &repo.path,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "other",
            &workspace.to_string_lossy(),
        ],
    );
    sync_in(&workspace);
    assert!(workspace
        .join(".claude/skills/ns-sdlc-build/SKILL.md")
        .is_file());
    assert_eq!(git(&workspace, &["status", "--porcelain"]), "");
}

#[test]
fn sync_in_a_units_session_leaves_the_supervise_hooks_alone() {
    let repo = Repo::new();
    let workspace = repo.path.parent().unwrap().join("other");
    git(
        &repo.path,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "other",
            &workspace.to_string_lossy(),
        ],
    );
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["repository", "sync"])
        .env_remove("NS_DEV")
        .env("NS_SESSION", "1")
        .current_dir(&workspace)
        .assert()
        .success();
    let report: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(report["hooks"], serde_json::json!([]));
    assert!(workspace
        .join(".claude/skills/ns-sdlc-build/SKILL.md")
        .is_file());
    assert_eq!(git(&workspace, &["status", "--porcelain"]), "");
}

fn sync_dev(repo: &Repo) {
    sync_dev_in(&repo.path);
}

fn sync_dev_in(dir: &std::path::Path) {
    Command::cargo_bin("ns")
        .unwrap()
        .args(["repository", "sync"])
        .env("NS_DEV", "1")
        .current_dir(dir)
        .assert()
        .success();
}

fn source_skill(repo: &Repo, name: &str, text: &str) {
    let dir = repo.path.join("skills").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("SKILL.md"), text).unwrap();
}

#[test]
fn in_development_a_skill_is_a_link_to_the_repositorys_own_so_an_edit_shows_at_once() {
    let repo = Repo::bare();
    source_skill(&repo, "ns-sdlc-build", "FIRST\n");
    sync_dev(&repo);
    let link = repo.path.join(".claude/skills/ns-sdlc-build");
    assert!(link.symlink_metadata().unwrap().is_symlink());
    assert_eq!(
        std::fs::read_to_string(link.join("SKILL.md")).unwrap(),
        "FIRST\n"
    );
    source_skill(&repo, "ns-sdlc-build", "SECOND\n");
    assert_eq!(
        std::fs::read_to_string(link.join("SKILL.md")).unwrap(),
        "SECOND\n"
    );
    assert_eq!(
        git(&repo.path, &["status", "--porcelain", "-uall"]).trim(),
        "?? skills/ns-sdlc-build/SKILL.md"
    );
}

#[test]
fn a_skill_the_repository_has_no_source_for_is_still_written_in_development() {
    let repo = Repo::new();
    source_skill(&repo, "ns-sdlc-build", "FIRST\n");
    sync_dev(&repo);
    let grilling = repo.path.join(".claude/skills/ns-grilling");
    assert!(!grilling.symlink_metadata().unwrap().is_symlink());
    assert_eq!(
        std::fs::read_to_string(grilling.join("SKILL.md")).unwrap(),
        shipped("ns-grilling")
    );
}

#[test]
fn leaving_development_replaces_the_links_and_never_writes_through_them() {
    let repo = Repo::new();
    source_skill(&repo, "ns-triage", "SOURCE\n");
    sync_dev(&repo);
    sync_in(&repo.path);
    let triage = repo.path.join(".claude/skills/ns-triage");
    assert!(!triage.symlink_metadata().unwrap().is_symlink());
    assert_eq!(
        std::fs::read_to_string(triage.join("SKILL.md")).unwrap(),
        crate_file_for_session("ns-triage")
    );
    assert_eq!(
        std::fs::read_to_string(repo.path.join("skills/ns-triage/SKILL.md")).unwrap(),
        "SOURCE\n"
    );
}

#[test]
fn without_a_skills_directory_ns_dev_changes_nothing() {
    let repo = Repo::new();
    sync_dev(&repo);
    let build = repo.path.join(".claude/skills/ns-sdlc-build");
    assert!(!build.symlink_metadata().unwrap().is_symlink());
}

fn crate_file_for_session(name: &str) -> String {
    let text = shipped(name);
    text.replacen("\n---\n", "\ndisable-model-invocation: true\n---\n", 1)
}

#[test]
fn sync_writes_no_coding_standards_and_leaves_the_file_an_older_ns_kept() {
    let repo = Repo::new();
    let old = repo.path.join(".nightshift/coding-standards.md");
    sync_in(&repo.path);
    assert!(!old.exists());
    assert!(!repo.path.join("docs/CODING_STANDARDS.md").exists());
    std::fs::write(&old, "mine\n").unwrap();
    sync_in(&repo.path);
    assert_eq!(std::fs::read_to_string(&old).unwrap(), "mine\n");
}

#[test]
fn sync_removes_the_standards_an_older_ns_wrote_beside_the_skills() {
    let repo = Repo::new();
    let old = repo.path.join(".claude/skills/ns-coding-standards.md");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, "OLD\n").unwrap();
    sync_in(&repo.path);
    assert!(!old.exists());
}

fn linked_skills(repo: &Repo, target: &str) {
    std::fs::create_dir_all(repo.path.join(".claude")).unwrap();
    std::os::unix::fs::symlink(target, repo.path.join(".claude/skills")).unwrap();
}

#[test]
fn skills_written_through_a_symlinked_skills_folder_are_not_changes_to_the_repository() {
    let repo = Repo::bare();
    let mine = repo.path.join(".agents/skills/mine");
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::write(mine.join("SKILL.md"), "MINE\n").unwrap();
    linked_skills(&repo, "../.agents/skills");
    git(&repo.path, &["add", ".agents", ".claude"]);
    git(&repo.path, &["commit", "-m", "skills"]);

    sync_in(&repo.path);
    assert_eq!(
        std::fs::read_to_string(repo.path.join(".agents/skills/ns-grilling/SKILL.md")).unwrap(),
        shipped("ns-grilling")
    );
    assert_eq!(git(&repo.path, &["status", "--porcelain"]), "");
    assert_eq!(
        std::fs::read_to_string(mine.join("SKILL.md")).unwrap(),
        "MINE\n"
    );
    assert_eq!(sync_in(&repo.path)["synced"][0]["written"], 0);

    skill_put(&repo.path.join(".agents/skills"), "ns-design-doc", RELEASED);
    assert_eq!(sync_in(&repo.path)["synced"][0]["removed"], 1);
    assert!(!repo.path.join(".agents/skills/ns-design-doc").exists());
}

fn exclude(repo: &Repo) -> String {
    std::fs::read_to_string(repo.path.join(".git/info/exclude")).unwrap_or_default()
}

fn sync_fails(repo: &Repo) -> String {
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["repository", "sync"])
        .env_remove("NS_DEV")
        .current_dir(&repo.path)
        .assert()
        .failure();
    String::from_utf8_lossy(&out.get_output().stderr).to_string()
}

#[test]
fn a_skills_link_that_leaves_the_repository_is_an_error_and_writes_nothing() {
    let repo = Repo::new();
    let outside = tempfile::tempdir().unwrap();
    linked_skills(&repo, outside.path().to_str().unwrap());
    let err = sync_fails(&repo);
    assert!(err.contains(".claude/skills"), "{err}");
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
    assert!(!exclude(&repo).contains("ns-*"));
}

#[test]
fn a_relative_skills_link_that_climbs_out_of_the_repository_is_an_error_and_writes_nothing() {
    let repo = Repo::new();
    linked_skills(&repo, "../../outside");
    let err = sync_fails(&repo);
    assert!(err.contains(".claude/skills"), "{err}");
    assert!(!exclude(&repo).contains("ns-*"));
    assert!(!repo.path.join(".agents").exists());
}

#[test]
fn an_absolute_skills_link_into_the_repository_is_excluded_like_a_relative_one() {
    let repo = Repo::new();
    std::fs::create_dir_all(repo.path.join(".agents/skills")).unwrap();
    let target = repo.path.join(".agents/skills");
    linked_skills(&repo, target.to_str().unwrap());
    sync_in(&repo.path);
    assert!(
        exclude(&repo).contains("/.agents/skills/ns-*\n"),
        "{}",
        exclude(&repo)
    );
    assert!(repo
        .path
        .join(".agents/skills/ns-grilling/SKILL.md")
        .exists());
}

#[test]
fn a_skills_link_to_a_sibling_folder_is_excluded_from_the_top() {
    let repo = Repo::new();
    std::fs::create_dir_all(repo.path.join(".claude/real")).unwrap();
    linked_skills(&repo, "./real");
    sync_in(&repo.path);
    assert!(
        exclude(&repo).contains("/.claude/real/ns-*\n"),
        "{}",
        exclude(&repo)
    );
    assert!(repo.path.join(".claude/real/ns-grilling/SKILL.md").exists());
}

fn manifest_write(repo: &Repo, text: &str) {
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(repo.path.join(".nightshift/nightshift.toml"), text).unwrap();
}

fn manifest(repo: &Repo) -> String {
    std::fs::read_to_string(repo.path.join(".nightshift/nightshift.toml")).unwrap()
}

#[test]
fn sync_adds_the_settings_the_file_lacks_and_removes_the_ones_no_longer_read() {
    let repo = Repo::new();
    manifest_write(
        &repo,
        "# mine\n[run]\nmax_attempts = 9 # why\nold_knob = 1\n",
    );
    let report = sync_in(&repo.path);
    assert_eq!(
        report["settings"]["removed"],
        serde_json::json!(["run.old_knob"])
    );
    let added = report["settings"]["added"].as_array().unwrap();
    assert!(added.contains(&"run.transcript_days".into()), "{report}");
    assert!(!added.contains(&"run.max_attempts".into()), "{report}");
    let text = manifest(&repo);
    assert!(
        text.contains("harness = [\"claude\"]\n# mine\n[run]\n# Variables each unit's sessions and checks get in its workspace, read from the main checkout: a table of strings that may name {unit}, {workspace} and {env:NAME}, NAME's value in ns's own environment.\n# env = { SCCACHE_BASEDIRS = \"{workspace}\" }  # unset: they get only ns's own environment\n# Free space the filesystem of the workspaces must have before a unit starts: a size such as \"20G\", a whole number and K, M, G or T; a unit below it waits.\n# min_free_disk = \"20G\"  # unset: the disk is not looked at\n# Attempts a state may spend before its unit is stuck: a whole number of at least 1. `--max-attempts` wins over it.\nmax_attempts = 9 # why\n"),
        "{text}"
    );
    assert!(!text.contains("old_knob"), "{text}");
    assert!(text.contains("\ntranscript_days = 7\n"), "{text}");
    let again = sync_in(&repo.path);
    assert_eq!(
        again["settings"],
        serde_json::json!({ "added": [], "removed": [] })
    );
    assert_eq!(manifest(&repo), text);
}

#[test]
fn sync_in_a_units_session_leaves_the_settings_file_as_committed() {
    let repo = Repo::new();
    manifest_write(&repo, "[run]\nold_knob = 1\n");
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["repository", "sync"])
        .env_remove("NS_DEV")
        .env("NS_SESSION", "1")
        .current_dir(&repo.path)
        .assert()
        .success();
    let report: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(
        report["settings"],
        serde_json::json!({ "added": [], "removed": [] })
    );
    assert_eq!(manifest(&repo), "[run]\nold_knob = 1\n");
}

#[test]
fn sync_without_a_settings_file_writes_none() {
    let repo = Repo::bare();
    sync_in(&repo.path);
    assert!(!repo.path.join(".nightshift/nightshift.toml").exists());
}

#[test]
fn sync_in_a_repository_with_only_the_framework_writes_nothing_of_the_factory() {
    let repo = Repo::bare();
    manifest_write(&repo, "layer = \"framework\"\n");
    let report = sync_in(&repo.path);
    assert_eq!(report["synced"][0]["written"], 18);
    let hooks = settings(&repo)["hooks"].to_string();
    assert!(!hooks.contains("session-start"), "{hooks}");
    let text = manifest(&repo);
    let tables: Vec<&str> = text.lines().filter(|l| l.starts_with('[')).collect();
    assert_eq!(tables, ["[conventions]", "[check]", "[init]"], "{text}");
}

#[test]
fn sync_leaves_the_layer_of_a_repository_from_before_the_layers_unnamed_and_keeps_its_factory() {
    let repo = Repo::bare();
    let version = env!("CARGO_PKG_VERSION");
    manifest_write(&repo, &format!("version = \"{version}\"\n"));
    assert_eq!(sync_in(&repo.path)["hooks"][0]["written"], true);
    let text = manifest(&repo);
    assert!(!text.contains("layer ="), "{text}");
    assert!(text.contains("\n[runner]\n"), "{text}");
}

#[test]
fn the_hook_for_a_merge_by_a_tool_is_there_while_the_checks_or_the_supervise_hooks_want_it() {
    let repo = Repo::bare();
    for (supervise, checks, matchers) in [
        (true, true, &["Bash", "mcp__.*[Mm]erge.*"][..]),
        (true, false, &["Bash", "mcp__.*[Mm]erge.*"]),
        (false, true, &["Bash", "mcp__.*[Mm]erge.*"]),
        (false, false, &[]),
    ] {
        manifest_write(
            &repo,
            &format!("layer = \"factory\"\n[supervise]\nhooks = {supervise}\n[check]\nbefore_merge = {checks}\n"),
        );
        sync_in(&repo.path);
        let settings = settings(&repo);
        let installed = settings["hooks"]["PreToolUse"].as_array();
        let installed: Vec<_> = installed.into_iter().flatten().collect();
        let found: Vec<_> = installed
            .iter()
            .map(|h| h["matcher"].as_str().unwrap())
            .collect();
        assert_eq!(found, matchers, "{supervise} {checks}");
        assert!(installed
            .iter()
            .all(|h| h["hooks"][0]["command"] == PRE_TOOL));
    }
}

#[test]
fn a_repository_has_the_release_skill_and_its_hook_only_while_it_has_a_deploy_page() {
    let repo = Repo::bare();
    manifest_write(
        &repo,
        "layer = \"framework\"\n[check]\nbefore_merge = false\n",
    );
    let page = repo.path.join("docs/agents/deploy.md");
    std::fs::create_dir_all(page.parent().unwrap()).unwrap();
    std::fs::write(&page, "# Deploy\n").unwrap();
    assert_eq!(sync_in(&repo.path)["hooks"][0]["written"], true);
    assert_eq!(
        settings(&repo)["hooks"]["PreToolUse"],
        serde_json::json!([
            { "matcher": "Bash", "hooks": [{ "type": "command", "command": PRE_TOOL }] }
        ])
    );
    let skill = skill_file(&repo, "ns-sdlc-release");
    assert!(skill.is_file());
    std::fs::remove_file(&page).unwrap();
    let report = sync_in(&repo.path);
    assert_eq!(report["hooks"][0]["written"], true);
    assert_eq!(report["synced"][0]["removed"], 1);
    assert!(!skill.exists());
    assert!(settings(&repo)["hooks"]["PreToolUse"].is_null());
}

#[test]
fn a_repository_has_the_factorys_skills_only_while_it_has_the_factory() {
    let repo = Repo::new();
    let has = |name| skill_file(&repo, name).is_file();
    manifest_write(&repo, "layer = \"framework\"\n");
    sync_in(&repo.path);
    assert!(has("ns-sdlc-ship") && !has("ns-supervise") && !has("ns-triage"));
    manifest_write(&repo, "layer = \"factory\"\n");
    assert_eq!(sync_in(&repo.path)["synced"][0]["written"], 2);
    assert!(has("ns-supervise") && has("ns-triage"));
    manifest_write(&repo, "layer = \"framework\"\n");
    assert_eq!(sync_in(&repo.path)["synced"][0]["removed"], 2);
    assert!(!has("ns-supervise") && !has("ns-triage"));
}

#[test]
fn a_repository_has_the_skill_for_what_it_runs_only_while_it_names_a_signal() {
    let repo = Repo::bare();
    let skill = skill_file(&repo, "ns-sdlc-maintain");
    manifest_write(
        &repo,
        "layer = \"framework\"\n[signals]\nerrors = \"scripts/errors.sh\"\n",
    );
    sync_in(&repo.path);
    assert!(skill.is_file());
    // A sync takes no key of the table for a setting it does not know.
    let text = std::fs::read_to_string(repo.path.join(".nightshift/nightshift.toml")).unwrap();
    assert!(
        text.contains("\nerrors = \"scripts/errors.sh\"\n"),
        "{text}"
    );
    manifest_write(&repo, "layer = \"framework\"\n");
    assert_eq!(sync_in(&repo.path)["synced"][0]["removed"], 1);
    assert!(!skill.exists());
    let text = std::fs::read_to_string(repo.path.join(".nightshift/nightshift.toml")).unwrap();
    assert!(!text.contains("signals"), "{text}");
}
