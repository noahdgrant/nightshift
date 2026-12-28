use crate::common::Repo;

use assert_cmd::Command;

fn upgrade(repo: &Repo, extra: &[&str]) -> serde_json::Value {
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["pin", "set"])
        .args(extra)
        .current_dir(&repo.path)
        .assert()
        .success();
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

fn manifest(repo: &Repo) -> String {
    std::fs::read_to_string(repo.path.join(".nightshift/nightshift.toml")).unwrap()
}

#[test]
fn upgrade_pins_this_version_and_writes_its_skills() {
    let repo = Repo::bare();
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "version = \"0.0.1\"\n",
    )
    .unwrap();
    let report = upgrade(&repo, &[]);
    assert_eq!(report["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(report["synced"], true);
    assert!(manifest(&repo).contains(&format!("version = \"{}\"", env!("CARGO_PKG_VERSION"))));
    assert!(repo
        .path
        .join(".claude/skills/ns-sdlc-build/SKILL.md")
        .is_file());
    let settings = std::fs::read_to_string(repo.path.join(".claude/settings.json")).unwrap();
    assert!(settings.contains("ns hook run session-start"), "{settings}");
    assert!(settings.contains("ns hook run pre-tool"), "{settings}");
}

#[test]
fn upgrade_rewrites_the_old_sync_hook_to_the_new_spelling() {
    let repo = Repo::bare();
    std::fs::create_dir_all(repo.path.join(".claude")).unwrap();
    std::fs::write(
        repo.path.join(".claude/settings.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"command -v ns >/dev/null 2>&1 && ns sync >/dev/null || true"}]}]}}"#,
    )
    .unwrap();
    upgrade(&repo, &[]);
    let settings = std::fs::read_to_string(repo.path.join(".claude/settings.json")).unwrap();
    assert!(
        settings
            .contains("\"command -v ns >/dev/null 2>&1 && ns repository sync >/dev/null || true\""),
        "{settings}"
    );
    assert!(!settings.contains("&& ns sync "), "{settings}");
}

#[test]
fn upgrade_adds_the_settings_the_file_lacks_and_keeps_the_files_values() {
    let repo = Repo::bare();
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "version = \"0.0.1\"\n[review]\nsessions = 1\nstale = true\n",
    )
    .unwrap();
    let report = upgrade(&repo, &[]);
    assert_eq!(
        report["settings"]["removed"],
        serde_json::json!(["review.stale"])
    );
    assert_eq!(report["defaults_changed"], serde_json::json!([]));
    let text = manifest(&repo);
    assert!(
        text.contains("[review]\n# Review sessions that share the six review areas: 1, 3 or 6.\nsessions = 1\n"),
        "{text}"
    );
    assert!(text.contains("\nmax_attempts = 3\n"), "{text}");
}

#[test]
fn upgrade_to_another_version_pins_it_and_leaves_the_skills_to_that_version() {
    let repo = Repo::bare();
    let report = upgrade(&repo, &["9.9.9"]);
    assert_eq!(report["synced"], false);
    assert!(manifest(&repo).contains("version = \"9.9.9\""));
    assert!(!repo.path.join(".claude/skills").exists());
    assert!(!manifest(&repo).contains("max_attempts"));
}

fn worktree(repo: &Repo) -> std::path::PathBuf {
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
    dir
}

#[test]
fn upgrade_in_a_worktree_changes_the_worktree_and_names_it() {
    let repo = Repo::bare();
    let dir = worktree(&repo);
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["pin", "set", "9.9.9"])
        .current_dir(&dir)
        .assert()
        .success();
    let report: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(
        report["checkout"],
        dir.canonicalize().unwrap().to_string_lossy().as_ref()
    );
    let pin = std::fs::read_to_string(dir.join(".nightshift/nightshift.toml")).unwrap();
    assert!(pin.contains("version = \"9.9.9\""));
    assert!(!repo.path.join(".nightshift/nightshift.toml").exists());
}

#[test]
fn upgrade_in_the_main_checkout_names_it() {
    let repo = Repo::bare();
    let report = upgrade(&repo, &["9.9.9"]);
    assert_eq!(
        report["checkout"],
        repo.path.canonicalize().unwrap().to_string_lossy().as_ref()
    );
    assert!(manifest(&repo).contains("version = \"9.9.9\""));
}

const SETTINGS_NEW: &str = r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"command -v ns >/dev/null 2>&1 && ns repository sync >/dev/null || true"}]},{"hooks":[{"type":"command","command":"command -v ns >/dev/null 2>&1 && ns hook run session-start || true"}]}],"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"command -v ns >/dev/null 2>&1 && ns hook run pre-tool || true"}]}]}}"#;

const SETTINGS_OLD: &str = r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"command -v ns >/dev/null 2>&1 && ns sync >/dev/null || true"}]},{"hooks":[{"type":"command","command":"command -v ns >/dev/null 2>&1 && ns hook session-start || true"}]}],"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"command -v ns >/dev/null 2>&1 && ns hook pre-tool || true"}]}]}}"#;

fn settings_write(repo: &Repo, text: &str) {
    std::fs::create_dir_all(repo.path.join(".claude")).unwrap();
    std::fs::write(repo.path.join(".claude/settings.json"), text).unwrap();
}

fn hook_commands(repo: &Repo) -> Vec<String> {
    let text = std::fs::read_to_string(repo.path.join(".claude/settings.json")).unwrap();
    let settings: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut commands = Vec::new();
    for groups in settings["hooks"].as_object().unwrap().values() {
        for group in groups.as_array().unwrap() {
            for hook in group["hooks"].as_array().unwrap() {
                commands.push(hook["command"].as_str().unwrap().to_string());
            }
        }
    }
    commands.sort();
    commands
}

#[test]
fn upgrade_to_a_version_before_noun_verb_spells_the_hooks_the_old_way() {
    let repo = Repo::bare();
    settings_write(&repo, SETTINGS_NEW);
    upgrade(&repo, &["0.10.0"]);
    assert_eq!(
        hook_commands(&repo),
        [
            "command -v ns >/dev/null 2>&1 && ns hook pre-tool || true",
            "command -v ns >/dev/null 2>&1 && ns hook session-start || true",
            "command -v ns >/dev/null 2>&1 && ns sync >/dev/null || true",
        ]
    );
}

#[test]
fn upgrade_to_a_version_before_noun_verb_drops_the_hooks_it_does_not_have() {
    let finish = |settings: &str| {
        let mut settings: serde_json::Value = serde_json::from_str(settings).unwrap();
        for (event, name) in [("UserPromptSubmit", "prompt"), ("Stop", "finish")] {
            let command = format!("command -v ns >/dev/null 2>&1 && ns hook run {name} || true");
            settings["hooks"][event] =
                serde_json::json!([{ "hooks": [{ "type": "command", "command": command }] }]);
        }
        settings.to_string()
    };
    let factory = Repo::bare();
    settings_write(&factory, &finish(SETTINGS_NEW));
    upgrade(&factory, &["0.10.0"]);
    assert_eq!(
        hook_commands(&factory),
        [
            "command -v ns >/dev/null 2>&1 && ns hook pre-tool || true",
            "command -v ns >/dev/null 2>&1 && ns hook session-start || true",
            "command -v ns >/dev/null 2>&1 && ns sync >/dev/null || true",
        ]
    );
    let framework = Repo::bare();
    settings_write(&framework, &finish(r#"{"hooks":{}}"#));
    upgrade(&framework, &["0.10.0"]);
    assert_eq!(hook_commands(&framework), Vec::<String>::new());
    let merges = Repo::bare();
    let hook = serde_json::json!([{ "type": "command", "command": "command -v ns >/dev/null 2>&1 && ns hook run pre-tool || true" }]);
    let groups =
        ["Bash", "mcp__.*[Mm]erge.*"].map(|m| serde_json::json!({ "matcher": m, "hooks": hook }));
    settings_write(
        &merges,
        &finish(&serde_json::json!({ "hooks": { "PreToolUse": groups } }).to_string()),
    );
    upgrade(&merges, &["0.10.0"]);
    assert_eq!(hook_commands(&merges), Vec::<String>::new());
}

#[test]
fn upgrade_to_a_version_before_noun_verb_takes_away_the_hook_of_the_deploy_page() {
    let repo = Repo::bare();
    settings_write(
        &repo,
        r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"command -v ns >/dev/null 2>&1 && ns hook run pre-tool || true"}]}]}}"#,
    );
    upgrade(&repo, &["0.10.0"]);
    assert_eq!(hook_commands(&repo), Vec::<String>::new());
}

#[test]
fn upgrade_to_another_version_after_noun_verb_spells_the_hooks_the_new_way() {
    let repo = Repo::bare();
    settings_write(&repo, SETTINGS_OLD);
    upgrade(&repo, &["9.9.9"]);
    assert_eq!(
        hook_commands(&repo),
        [
            "command -v ns >/dev/null 2>&1 && ns hook run pre-tool || true",
            "command -v ns >/dev/null 2>&1 && ns hook run session-start || true",
            "command -v ns >/dev/null 2>&1 && ns repository sync >/dev/null || true",
        ]
    );
}

#[test]
fn upgrade_to_another_version_adds_no_hook_the_settings_lacked() {
    let repo = Repo::bare();
    settings_write(&repo, r#"{"hooks":{}}"#);
    upgrade(&repo, &["0.10.0"]);
    assert_eq!(hook_commands(&repo), Vec::<String>::new());
}

/// `ns pin set` in `repo`, which must succeed: what it printed, and what it said beside that.
fn said(repo: &Repo, extra: &[&str]) -> (serde_json::Value, String) {
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["pin", "set"])
        .args(extra)
        .current_dir(&repo.path)
        .assert()
        .success();
    let out = out.get_output();
    let report = serde_json::from_slice(&out.stdout).unwrap();
    (report, String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn a_move_keeps_the_order_of_the_keys_in_the_settings() {
    let repo = Repo::bare();
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "version = \"0.19.1\"\nlayer = \"factory\"\n[check]\nbefore_merge = false\n",
    )
    .unwrap();
    let before = r#"{
  "permissions": {
    "deny": [],
    "allow": [
      "Bash(ls)"
    ]
  },
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "Bash",
        "hooks": [
          {
            "type": "command",
            "command": "command -v ns >/dev/null 2>&1 && ns hook run pre-tool || true"
          }
        ]
      }
    ],
    "SessionStart": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "command -v ns >/dev/null 2>&1 && ns repository sync >/dev/null || true"
          }
        ]
      },
      {
        "hooks": [
          {
            "command": "command -v ns >/dev/null 2>&1 && ns hook run session-start || true",
            "type": "command"
          }
        ]
      }
    ]
  },
  "env": {
    "B": "1",
    "A": "2"
  }
}
"#;
    settings_write(&repo, before);
    upgrade(&repo, &[]);
    let added = r#",
    "Stop": [
      {
        "hooks": [
          {
            "command": "command -v ns >/dev/null 2>&1 && ns hook run finish || true",
            "type": "command"
          }
        ]
      }
    ],
    "UserPromptSubmit": [
      {
        "hooks": [
          {
            "command": "command -v ns >/dev/null 2>&1 && ns hook run prompt || true",
            "type": "command"
          }
        ]
      }
    ]
  },
  "env""#;
    let after = std::fs::read_to_string(repo.path.join(".claude/settings.json")).unwrap();
    let merges = r#",
      {
        "hooks": [
          {
            "command": "command -v ns >/dev/null 2>&1 && ns hook run pre-tool || true",
            "type": "command"
          }
        ],
        "matcher": "mcp__.*[Mm]erge.*"
      }
    ],
    "SessionStart""#;
    let expected = before
        .replace("\n  },\n  \"env\"", added)
        .replace("\n    ],\n    \"SessionStart\"", merges);
    assert_eq!(after, expected);
}

#[test]
fn a_move_names_the_files_it_changed() {
    let repo = Repo::bare();
    settings_write(&repo, SETTINGS_OLD);
    let (report, _) = said(&repo, &[]);
    assert_eq!(
        report["files_written"],
        serde_json::json!([".claude/settings.json", ".nightshift/nightshift.toml"])
    );
    let skills = report["skill_files_written"].as_array().unwrap();
    assert!(skills.contains(&".claude/skills/ns-grilling/SKILL.md".into()));
    let (again, _) = said(&repo, &[]);
    for field in ["files_written", "skill_files_written", "skills_removed"] {
        assert_eq!(again[field], serde_json::json!([]), "{field}");
    }

    let (other, err) = said(&repo, &["9.9.9"]);
    assert_eq!(
        other["files_written"],
        serde_json::json!([".nightshift/nightshift.toml"])
    );
    assert_eq!(other["skill_files_written"], serde_json::json!([]));
    assert_eq!(other["doctor_failed"], serde_json::Value::Null);
    assert!(err.contains("run `ns doctor` with that version"), "{err}");
}

#[test]
fn a_move_says_what_the_new_version_asks_of_the_repository() {
    let repo = Repo::bare();
    let write = |path: &str, text: &str| {
        let path = repo.path.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        ".nightshift/nightshift.toml",
        "version = \"0.19.1\"\nlayer = \"framework\"\n",
    );
    write(".nightshift/check", "./check.sh\n");
    write("AGENTS.md", "Run `./check.sh`.\n");
    write("docs/CODING_STANDARDS.md", "# Standards\n");
    write("docs/agents/deploy.md", "# Deploy\n\nRun `make ship`.\n");
    let (report, err) = said(&repo, &[]);
    let failed = report["doctor_failed"].as_array().unwrap();
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0]["name"], "pages");
    let detail = failed[0]["detail"].as_str().unwrap();
    assert!(detail.contains("add a block that starts with a line ```guarded"));
    assert!(
        err.contains(&format!(
            "`ns doctor` now fails its `pages` check: {detail}"
        )),
        "{err}"
    );
    const NOTE: &str = "only a run of `ns check` counts";
    assert!(err.contains(NOTE), "{err}");

    // The fault is said until it is mended, the news only on the move.
    write("docs/agents/deploy.md", "# Deploy\n\n```guarded\n```\n");
    let (report, err) = said(&repo, &[]);
    assert_eq!(report["doctor_failed"], serde_json::json!([]));
    assert!(!err.contains(NOTE), "{err}");
    assert!(!err.contains("now fails"), "{err}");

    write(
        ".nightshift/nightshift.toml",
        "version = \"0.19.1\"\nlayer = \"framework\"\n[check]\nbefore_finish = false\n",
    );
    assert!(!said(&repo, &[]).1.contains(NOTE));
}
