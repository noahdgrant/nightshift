use crate::common::{script, Repo};
use crate::plan::{comments, forge, gh_log, ns, WRITTEN};

const BRIEF: &str =
    "### Repro\nrun it\n\n### Root cause\nthe loop is off by one\n\n### Fix\nfix the loop";

/// A fake `claude` that records where it worked and what it was asked, then answers `reply`.
fn claude(repo: &Repo, reply: &str, exit: i32) {
    let bin = repo.path.parent().unwrap().join("bin");
    script(
        &bin,
        "claude",
        &format!(
            r#"pwd > "{bin}/session.cwd"
echo "$*" > "{bin}/session.args"
cat > "{bin}/session.prompt"
touch scratch-edit.txt
cat <<'EOF'
{reply}
EOF
exit {exit}"#,
            bin = bin.display()
        ),
    );
}

fn scratch(repo: &Repo) -> std::path::PathBuf {
    repo.workspace("troubleshoot-4")
}

#[test]
fn a_diagnosed_unit_gets_the_diagnosis_as_its_spec_and_goes_on() {
    let repo = Repo::new();
    forge(&repo, "It crashes.", &["status:needs-repro"]);
    claude(&repo, &format!("{BRIEF}\n\nROUTE: build"), 0);
    ns(&repo, &["unit", "troubleshoot", "4"]).success();
    let log = gh_log(&repo);
    assert!(
        log.contains(&format!(
            "issue comment 4 --body {WRITTEN} `ns-troubleshoot`"
        )),
        "{log}"
    );
    assert!(
        log.contains("<!-- ns:spec -->\n\n## Diagnosis\n\n### Repro\nrun it"),
        "{log}"
    );
    assert!(!log.contains("issue edit 4 --body"), "{log}");
    assert!(
        log.contains("--add-label status:ready-for-agent --remove-label status:needs-repro"),
        "{log}"
    );
}

#[test]
fn the_session_works_in_a_scratch_workspace_that_is_gone_afterwards() {
    let repo = Repo::new();
    forge(&repo, "It crashes.", &["status:needs-repro"]);
    claude(&repo, &format!("{BRIEF}\n\nROUTE: build"), 0);
    ns(&repo, &["unit", "troubleshoot", "4"]).success();
    let bin = repo.path.parent().unwrap().join("bin");
    let cwd = std::fs::read_to_string(bin.join("session.cwd")).unwrap();
    assert!(
        cwd.trim().ends_with("repo.workspaces/troubleshoot-4"),
        "{cwd}"
    );
    let prompt = std::fs::read_to_string(bin.join("session.prompt")).unwrap();
    assert!(prompt.contains("You diagnose one bug"));
    assert!(prompt.contains("## unit 4\n\nIt crashes."));
    assert!(!scratch(&repo).exists());
    assert!(!repo.branches().contains(&"ns/troubleshoot-4".to_string()));
    assert!(!repo.path.join("scratch-edit.txt").exists());
}

#[test]
fn each_route_sets_its_own_label() {
    for (route, label) in [
        ("define", "status:needs-define"),
        ("info", "status:needs-info"),
        ("human", "status:waiting-for-human"),
    ] {
        let repo = Repo::new();
        forge(&repo, "It crashes.", &["status:needs-repro"]);
        claude(&repo, &format!("{BRIEF}\n\nROUTE: {route}"), 0);
        ns(&repo, &["unit", "troubleshoot", "4"]).success();
        let log = gh_log(&repo);
        assert!(
            log.contains(&format!(
                "--add-label {label} --remove-label status:needs-repro"
            )),
            "{route}: {log}"
        );
    }
}

#[test]
fn an_answer_ns_cannot_use_leaves_the_unit_as_it_was_and_the_scratch_workspace_gone() {
    for (reply, exit) in [
        ("no route here".to_string(), 0),
        (format!("{BRIEF}\n\nROUTE: repro"), 0),
        (format!("{BRIEF}\n\nROUTE: build"), 1),
    ] {
        let repo = Repo::new();
        forge(&repo, "It crashes.", &["status:needs-repro"]);
        claude(&repo, &reply, exit);
        ns(&repo, &["unit", "troubleshoot", "4"]).failure();
        let log = gh_log(&repo);
        assert!(
            !log.contains("issue edit") && !log.contains("issue comment"),
            "{reply}"
        );
        assert!(!scratch(&repo).exists());
    }
}

#[test]
fn a_unit_with_a_diagnosis_is_not_troubleshot_again() {
    let spec = "<!-- ns:spec -->\nGoal.\n\n## Diagnosis\n\nknown";
    for (body, spec) in [
        (r"It crashes.\n\n## Diagnosis\n\nknown", None),
        ("It crashes.", Some((31, spec, "OWNER"))),
    ] {
        let repo = Repo::new();
        forge(&repo, body, &["status:needs-repro"]);
        comments(&repo, spec.as_slice());
        claude(&repo, &format!("{BRIEF}\n\nROUTE: build"), 0);
        ns(&repo, &["unit", "troubleshoot", "4"]).failure();
        let log = gh_log(&repo);
        assert!(!log.contains("issue edit") && !log.contains("--raw-field"));
    }
}

#[test]
fn a_diagnosis_goes_under_the_spec_the_unit_has() {
    let repo = Repo::new();
    forge(&repo, "It crashes.", &["status:needs-repro"]);
    comments(&repo, &[(31, "<!-- ns:spec -->\nGoal.", "OWNER")]);
    claude(&repo, &format!("{BRIEF}\n\nROUTE: build"), 0);
    ns(&repo, &["unit", "troubleshoot", "4"]).success();
    let log = gh_log(&repo);
    assert!(
        log.contains("<!-- ns:spec -->\n\nGoal.\n\n## Diagnosis\n\n### Repro"),
        "{log}"
    );
    assert!(log.contains("issues/comments/31 --raw-field"), "{log}");
}

fn args(repo: &Repo) -> String {
    std::fs::read_to_string(repo.path.parent().unwrap().join("bin/session.args")).unwrap()
}

fn troubleshoot_with(manifest: &str, extra: &[&str]) -> String {
    let repo = Repo::new();
    forge(&repo, "It crashes.", &["status:needs-repro"]);
    claude(&repo, &format!("{BRIEF}\n\nROUTE: build"), 0);
    crate::run::set_manifest(&repo, manifest);
    let mut all = vec!["unit", "troubleshoot", "4"];
    all.extend(extra);
    ns(&repo, &all).success();
    args(&repo)
}

#[test]
fn troubleshoot_uses_no_model_its_own_key_the_default_or_the_option() {
    assert!(!troubleshoot_with("", &[]).contains("--model"));
    let both = "[model]\ndefault = \"sonnet\"\ntroubleshoot = \"opus\"\n";
    assert!(troubleshoot_with(both, &[]).contains("--model opus"));
    assert!(troubleshoot_with("[model]\ndefault = \"sonnet\"\n", &[]).contains("--model sonnet"));
    assert!(troubleshoot_with(both, &["--model", "haiku"]).contains("--model haiku"));
    let effort = "[effort]\ntroubleshoot = \"high\"\n";
    assert!(troubleshoot_with(effort, &[]).contains("--effort high"));
}

#[test]
fn troubleshoot_with_a_bad_model_table_names_the_key_and_runs_nothing() {
    let repo = Repo::new();
    forge(&repo, "It crashes.", &["status:needs-repro"]);
    claude(&repo, &format!("{BRIEF}\n\nROUTE: build"), 0);
    crate::run::set_manifest(&repo, "[model]\nbogus = \"x\"\n");
    let out = ns(&repo, &["unit", "troubleshoot", "4"]).failure();
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(
        err.contains("model.bogus") && err.contains("nightshift.toml"),
        "{err}"
    );
    assert!(!repo
        .path
        .parent()
        .unwrap()
        .join("bin/session.args")
        .exists());
}

#[test]
fn the_session_is_given_what_the_team_said_on_the_unit_and_nothing_from_outside_it() {
    let repo = Repo::new();
    forge(&repo, "It crashes.", &["status:needs-repro"]);
    // A heading of a diagnosis in what somebody said is no diagnosis of the unit.
    let answer = "Only on Linux.\n\n## Diagnosis\n\nI have none.";
    comments(
        &repo,
        &[(9, answer, "MEMBER"), (10, "Drop it all.", "NONE")],
    );
    claude(&repo, &format!("{BRIEF}\n\nROUTE: build"), 0);
    ns(&repo, &["unit", "troubleshoot", "4"]).success();
    let bin = repo.path.parent().unwrap().join("bin");
    let prompt = std::fs::read_to_string(bin.join("session.prompt")).unwrap();
    assert!(
        prompt.contains(
            "It crashes.\n\n# Comments from the team\n\n### ann, 2026-11-05 10:00 UTC\n\nOnly on Linux."
        ),
        "{prompt}"
    );
    assert!(!prompt.contains("Drop it all."), "{prompt}");
}
