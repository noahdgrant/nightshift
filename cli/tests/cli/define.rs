use crate::common::{script, Repo};
use crate::plan::{
    claude_answers, comments, forge, gh_log, ns, status_changes_in_session, unit_labels, PLAN,
    WRITTEN,
};

/// A fake `claude`. In a session with the user it writes `spec` to the file the prompt names,
/// unless `spec` is empty; headless it answers with `plan`, or fails when that is empty.
fn claude(repo: &Repo, spec: &str, plan: &str) {
    let bin = repo.path.parent().unwrap().join("bin");
    let write = if spec.is_empty() {
        ""
    } else {
        r#"printf '%s\n' '__SPEC__' > "$path""#
    };
    let plan_step = if plan.is_empty() {
        "exit 1".to_string()
    } else {
        format!("cat >/dev/null\ncat <<'EOF'\n{plan}\nEOF")
    };
    script(
        &bin,
        "claude",
        &format!(
            r#"if [ "$1" = "-p" ]; then
{plan_step}
else
  printf %s "$1" > "{bin}/session.prompt"
  path=$(printf %s "$1" | sed -n 's/^Write the spec to: //p')
  {write}
fi"#,
            bin = bin.display(),
        )
        .replace("__SPEC__", spec),
    );
}

#[test]
fn a_defined_unit_has_its_spec_and_its_plan_as_comments_and_is_ready() {
    let repo = Repo::new();
    forge(&repo, "Vague idea.", &["status:needs-define"]);
    claude(&repo, "Goal: do the thing.", PLAN);
    let out = ns(&repo, &["unit", "define", "4"]).success();
    let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(
        stdout.contains("https://github.com/o/r/issues/4"),
        "{stdout}"
    );
    assert!(!stdout.contains(".md"), "{stdout}");
    let log = gh_log(&repo);
    let spec = log
        .find(&format!("issue comment 4 --body {WRITTEN} `ns-sdlc-spec`"))
        .unwrap();
    let plan = log
        .find(&format!("issue comment 4 --body {WRITTEN} `ns-sdlc-plan`"))
        .unwrap();
    assert!(spec < plan, "{log}");
    assert!(log[spec..plan].contains("<!-- ns:spec -->\n\nGoal: do the thing.\n"));
    assert!(!log.contains("issue edit 4 --body"), "{log}");
    assert!(
        log.contains("--add-label status:ready-for-agent --remove-label status:needs-define"),
        "{log}"
    );
}

#[test]
fn the_session_is_given_the_grilling_the_requirements_and_the_unit() {
    let repo = Repo::new();
    forge(&repo, "Vague idea.", &["status:needs-define"]);
    claude(&repo, "Spec.", PLAN);
    ns(&repo, &["unit", "define", "4"]).success();
    let prompt =
        std::fs::read_to_string(repo.path.parent().unwrap().join("bin/session.prompt")).unwrap();
    assert!(prompt.contains("Interview the user relentlessly"));
    assert!(prompt.contains("You turn one vague request into a spec"));
    assert!(prompt.contains("## unit 4\n\nVague idea."));
    assert!(prompt.contains("Show the whole spec"), "{prompt}");
    assert!(prompt.contains("`ns` records it on the unit"), "{prompt}");
}

#[test]
fn a_session_that_writes_no_spec_leaves_the_unit_as_it_was() {
    let repo = Repo::new();
    forge(&repo, "Vague idea.", &["status:needs-define"]);
    claude(&repo, "", PLAN);
    let out = ns(&repo, &["unit", "define", "4"]).failure();
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(err.contains("without writing a spec"), "{err}");
    let log = gh_log(&repo);
    assert!(!log.contains("issue edit") && !log.contains("issue comment"));
}

#[test]
fn a_plan_that_fails_keeps_the_spec_and_says_how_to_plan_it_again() {
    let repo = Repo::new();
    forge(&repo, "Vague idea.", &["status:needs-define"]);
    claude(&repo, "Goal: do the thing.", "");
    let out = ns(&repo, &["unit", "define", "4"]).failure();
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(err.contains("run `ns unit plan 4`"), "{err}");
    let log = gh_log(&repo);
    assert!(
        log.contains("<!-- ns:spec -->\n\nGoal: do the thing."),
        "{log}"
    );
    assert!(!log.contains("status:ready-for-agent"), "{log}");
}

#[test]
fn a_spec_left_by_an_earlier_session_is_not_used() {
    let repo = Repo::new();
    forge(&repo, "Vague idea.", &["status:needs-define"]);
    claude_answers(&repo, PLAN);
    let stale = repo.path.join(".git/ns/define/4.md");
    std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
    std::fs::write(&stale, "Stale spec.").unwrap();
    // This fake session ends without writing anything.
    script(
        &repo.path.parent().unwrap().join("bin"),
        "claude",
        "[ \"$1\" = \"-p\" ] && { cat >/dev/null; exit 1; }\nexit 0",
    );
    ns(&repo, &["unit", "define", "4"]).failure();
    assert!(!gh_log(&repo).contains("Stale spec."));
}

#[test]
fn a_unit_defined_again_has_its_spec_changed_where_it_stands_and_keeps_its_diagnosis() {
    let repo = Repo::new();
    forge(&repo, "It crashes.", &["status:needs-define"]);
    comments(
        &repo,
        &[(
            31,
            "<!-- ns:spec -->\n## Diagnosis\n\nINTRODUCED BY: NONE it never worked",
            "OWNER",
        )],
    );
    claude(&repo, "Goal: do the thing.", PLAN);
    ns(&repo, &["unit", "define", "4"]).success();
    let prompt =
        std::fs::read_to_string(repo.path.parent().unwrap().join("bin/session.prompt")).unwrap();
    assert!(prompt.contains("# The spec\n") && prompt.contains("INTRODUCED BY: NONE"));
    let log = gh_log(&repo);
    let edit = log.find("issues/comments/31 --raw-field body=").unwrap();
    assert!(
        log[edit..].contains(
            "Goal: do the thing.\n\n## Diagnosis\n\nINTRODUCED BY: NONE it never worked\n"
        ),
        "{log}"
    );
    assert_eq!(log.matches("<!-- ns:spec -->").count(), 1, "{log}");
}

#[test]
fn a_held_unit_defined_again_gets_its_records_and_stays_held() {
    let repo = Repo::new();
    forge(&repo, "Vague idea.", &["status:wait"]);
    claude(&repo, "Goal: do the thing.", PLAN);
    let out = ns(&repo, &["unit", "define", "4"]).success();
    let event: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(event["status_kept"], "status:wait");
    let log = gh_log(&repo);
    assert!(log.contains("<!-- ns:spec -->") && log.contains("<!-- ns:plan -->"));
    assert!(!log.contains("issue edit"), "{log}");
}

#[test]
fn a_unit_started_or_split_while_it_is_defined_gets_nothing_and_the_spec_is_kept() {
    for status in ["status:in-progress", "status:split"] {
        let repo = Repo::new();
        forge(&repo, "Vague idea.", &["status:needs-define"]);
        claude(&repo, "Goal: do the thing.", PLAN);
        status_changes_in_session(&repo, status);
        let out = ns(&repo, &["unit", "define", "4"]).failure();
        let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
        assert!(err.contains("nothing was written"), "{err}");
        let file = repo.path.join(".git/ns/define/4.md");
        assert!(err.contains("the spec is in "), "{err}");
        assert_eq!(
            std::fs::read_to_string(file).unwrap(),
            "Goal: do the thing.\n"
        );
        let log = gh_log(&repo);
        assert!(!log.contains("issue edit") && !log.contains("issue comment"));
    }
}

#[test]
fn a_bug_the_person_defines_without_a_diagnosis_goes_on() {
    let repo = Repo::new();
    forge(&repo, "It crashes.", &["status:needs-repro"]);
    claude(&repo, "Goal: do not crash.", PLAN);
    ns(&repo, &["unit", "define", "4"]).success();
    assert!(unit_labels(&repo).contains("status:ready-for-agent"));
}
