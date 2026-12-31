use crate::common::{approval_line, script, Repo};
use crate::plan::{
    claude_answers, comment_edited_in_session, comments, forge, gh_log, ns, ns_command,
    status_changes_in_session, unit_labels, PLAN, WRITTEN,
};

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
        format!("cat <<'EOF'\n{plan}\nEOF")
    };
    script(
        &bin,
        "claude",
        &format!(
            r#"if [ "$1" = "-p" ]; then
case "$(cat)" in *"The risk of one change"*) echo 'RISK: PASS it only adds a file'; exit;; esac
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

fn define_on_a_terminal(repo: &Repo, answer: &str) -> (bool, String) {
    let ns = ns_command(repo, &[]);
    let define = format!("'{}' unit define 4", ns.get_program().to_string_lossy());
    let out = assert_cmd::Command::new("script")
        .args(["-qec", &define, "/dev/null"])
        .envs(ns.get_envs().filter_map(|(k, v)| Some((k, v?))))
        .current_dir(&repo.path)
        .write_stdin(format!("{answer}\n"))
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n");
    (out.status.success(), text)
}

fn event_in(text: &str) -> serde_json::Value {
    let line = text.lines().find_map(|l| l.get(l.find('{')?..));
    serde_json::from_str(line.unwrap_or_else(|| panic!("no event: {text}"))).unwrap()
}

#[test]
fn a_defined_unit_has_its_spec_and_its_plan_as_comments_and_is_ready() {
    let repo = Repo::new();
    forge(&repo, "Vague idea.", &["status:needs-define"]);
    claude(&repo, "Goal: do the thing.", PLAN);
    let (ended_well, text) = define_on_a_terminal(&repo, "y");
    assert!(ended_well, "{text}");
    let shown = text.find("\nGoal: do the thing.\n").unwrap();
    assert!(shown < text.find("Do you approve it?").unwrap(), "{text}");
    let event = event_in(&text);
    assert_eq!(event["url"], "https://github.com/o/r/issues/4");
    assert_eq!(event["slices"], PLAN);
    assert!(event.get("waits_for_approval").is_none(), "{event}");
    let log = gh_log(&repo);
    let spec = log
        .find(&format!("issue comment 4 --body {WRITTEN} `ns-sdlc-spec`"))
        .unwrap();
    let plan = log
        .find(&format!("issue comment 4 --body {WRITTEN} `ns-sdlc-plan`"))
        .unwrap();
    let line = approval_line("approved", "spec", &["Goal: do the thing."]);
    let approved = log.find(&line).unwrap();
    assert!(spec < approved && approved < plan, "{log}");
    assert!(log
        .get(spec..plan)
        .unwrap()
        .contains("<!-- ns:spec -->\n\nGoal: do the thing.\n"));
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
    assert!(prompt.contains("Settle what is asked"));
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
    let (ended_well, err) = define_on_a_terminal(&repo, "y");
    assert!(!ended_well, "{err}");
    assert!(err.contains("`ns unit plan 4` tries it again"), "{err}");
    assert!(!err.contains("nothing was written"), "{err}");
    let log = gh_log(&repo);
    assert!(
        log.contains("<!-- ns:spec -->\n\nGoal: do the thing."),
        "{log}"
    );
    assert!(!log.contains("status:ready-for-agent"), "{log}");
}

#[test]
fn a_spec_of_an_earlier_session_that_cannot_be_removed_starts_no_session() {
    let repo = Repo::new();
    forge(&repo, "Vague idea.", &["status:needs-define"]);
    claude(&repo, "Goal: do the thing.", PLAN);
    let stale = repo.path.join(".git/ns/define/4.md");
    std::fs::create_dir_all(&stale).unwrap();
    let out = ns(&repo, &["unit", "define", "4"]).failure();
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    let says = format!("cannot remove {}", stale.display());
    assert!(err.contains(&says), "{err}");
    let bin = repo.path.parent().unwrap().join("bin");
    assert!(!bin.join("session.prompt").exists());
}

#[test]
fn a_spec_that_cannot_be_removed_once_it_is_on_the_unit_is_said_and_stops_nothing() {
    let repo = Repo::new();
    forge(&repo, "Vague idea.", &["status:needs-define"]);
    let bin = repo.path.parent().unwrap().join("bin");
    script(
        &bin,
        "claude",
        r#"[ "$1" = "-p" ] && exit 1
path=$(printf %s "$1" | sed -n 's/^Write the spec to: //p')
echo 'Goal: do the thing.' > "$path"
chmod a-w "${path%/*}""#,
    );
    let out = ns(&repo, &["unit", "define", "4"]).success();
    let dir = repo.path.join(".git/ns/define");
    let writable = std::process::Command::new("chmod")
        .args(["u+w".as_ref(), dir.as_os_str()])
        .status();
    assert!(writable.unwrap().success());
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    let says = format!("ns: cannot remove {}", dir.join("4.md").display());
    assert!(err.contains(&says), "{err}");
    assert!(gh_log(&repo).contains("<!-- ns:spec -->\n\nGoal: do the thing."));
}

#[test]
fn a_spec_left_by_an_earlier_session_is_not_used() {
    let repo = Repo::new();
    forge(&repo, "Vague idea.", &["status:needs-define"]);
    claude_answers(&repo, PLAN);
    let stale = repo.path.join(".git/ns/define/4.md");
    std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
    std::fs::write(&stale, "Stale spec.").unwrap();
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
    let edit = "issues/comments/31 --raw-field body=";
    let (_, edited) = log.split_once(edit).unwrap();
    assert!(
        edited.contains(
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
    let event = event_in(&define_on_a_terminal(&repo, "yes").1);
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
    assert!(define_on_a_terminal(&repo, "y").0);
    assert!(unit_labels(&repo).contains("status:ready-for-agent"));
}

#[test]
fn a_spec_the_person_does_not_approve_is_on_the_unit_and_is_not_planned() {
    for answer in ["", "n", "I approve"] {
        let repo = Repo::new();
        forge(&repo, "Vague idea.", &["status:needs-triage"]);
        claude(&repo, "Goal: do the thing.", PLAN);
        let (ended_well, text) = define_on_a_terminal(&repo, answer);
        assert!(ended_well, "{text}");
        let event = event_in(&text);
        assert!(event["waits_for_approval"].is_string(), "{event}");
        let log = gh_log(&repo);
        assert!(log.contains("<!-- ns:spec -->"), "{log}");
        assert!(!log.contains("ns:approved") && !log.contains("<!-- ns:plan -->"));
        assert!(unit_labels(&repo).contains("status:needs-define"));
    }
}

#[test]
fn a_session_that_defines_a_unit_with_no_terminal_approves_nothing() {
    let repo = Repo::new();
    forge(&repo, "Vague idea.", &["status:needs-define"]);
    claude(&repo, "Goal: do the thing.", PLAN);
    let out = ns(&repo, &["unit", "define", "4"]).success();
    let event: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert!(event["waits_for_approval"].is_string(), "{event}");
    assert!(event["next"].as_str().unwrap().contains("ns unit approve"));
    assert!(!gh_log(&repo).contains("ns:approved"));
}

#[test]
fn a_spec_that_somebody_edits_while_it_is_defined_again_is_not_written_over() {
    let repo = Repo::new();
    forge(&repo, "Vague idea.", &["status:needs-define"]);
    comments(&repo, &[(31, "<!-- ns:spec -->\nOld goal.", "OWNER")]);
    claude(&repo, "Goal: do the thing.", PLAN);
    comment_edited_in_session(&repo, "Old goal.", "Goal of somebody else.");
    let out = ns(&repo, &["unit", "define", "4"]).failure();
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(err.contains("changed its spec"), "{err}");
    assert!(err.contains("nothing was written") && err.contains("the spec is in "));
    assert!(!gh_log(&repo).contains("--raw-field"));
}

#[test]
fn the_session_is_given_what_the_team_said_on_the_unit_and_nothing_from_outside_it() {
    let repo = Repo::new();
    forge(&repo, "Vague idea.", &["status:needs-define"]);
    comments(
        &repo,
        &[
            (9, "The second file.", "MEMBER"),
            (10, "Drop it all.", "NONE"),
        ],
    );
    claude(&repo, "Spec.", PLAN);
    ns(&repo, &["unit", "define", "4"]).success();
    let prompt =
        std::fs::read_to_string(repo.path.parent().unwrap().join("bin/session.prompt")).unwrap();
    assert!(
        prompt.contains(
            "Vague idea.\n\n# Comments from the team\n\n### ann, 2026-11-05 10:00 UTC\n\nThe second file.\n"
        ),
        "{prompt}"
    );
    assert!(!prompt.contains("Drop it all."), "{prompt}");
}
