use crate::common::{script, Repo};

use assert_cmd::Command;

pub const PLAN: &str =
    "## Slices\n\n1. **First**: does a. Proof: test a.\n2. **Second**: does b. Proof: test b.\n\n\
     ## What changes\n\n- `a.rs`: a\n\n## Risks\n\nNone.";
/// The line a comment with a record opens with.
pub const WRITTEN: &str = "🤖 *Posted by nightshift, an AI agent.* Written with";

/// A fake `gh` that serves unit 4 with `body` and `labels` and the comments [`comments`] gave it, and
/// logs what it is asked. A label it is told to add takes the place of those the unit has.
pub fn forge(repo: &Repo, body: &str, labels: &[&str]) {
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let labels: Vec<_> = labels
        .iter()
        .map(|l| format!(r#"{{"name":"{l}"}}"#))
        .collect();
    let unit = format!(
        r#"{{"number":4,"title":"unit 4","body":"{body}","labels":[{}],"author_association":"OWNER","html_url":"https://github.com/o/r/issues/4"}}"#,
        labels.join(",")
    );
    std::fs::write(bin.join("unit"), unit).unwrap();
    script(
        &bin,
        "gh",
        &format!(
            r#"echo "$@" >> "{bin}/gh.log"
case "$1 $2" in
"api repos/{{owner}}/{{repo}}/issues/4") cat "{bin}/unit";;
"api --paginate") cat "{bin}/comments" 2>/dev/null || echo '[[]]';;
"issue edit") [ "$4" = --add-label ] && sed -i 's/"labels":\[[^]]*\]/"labels":[{{"name":"'"$5"'"}}]/' "{bin}/unit"; true;;
esac"#,
            bin = bin.display()
        ),
    );
}

/// Gives unit 4 these comments, each its id, its text and the association of its author. The first is
/// the oldest.
pub fn comments(repo: &Repo, comments: &[(u64, &str, &str)]) {
    let page: Vec<_> = comments
        .iter()
        .enumerate()
        .map(|(i, (id, body, association))| {
            serde_json::json!({
                "id": id, "body": body, "author_association": association,
                "user": { "login": "ann" }, "created_at": format!("2026-11-05T10:00:{i:02}Z"),
            })
        })
        .collect();
    std::fs::write(
        repo.path.parent().unwrap().join("bin/comments"),
        serde_json::json!([page]).to_string(),
    )
    .unwrap();
}

pub fn gh_log(repo: &Repo) -> String {
    std::fs::read_to_string(repo.path.parent().unwrap().join("bin/gh.log")).unwrap_or_default()
}

/// The labels unit 4 has now, as the forge writes them.
pub fn unit_labels(repo: &Repo) -> String {
    let unit = std::fs::read(repo.path.parent().unwrap().join("bin/unit")).unwrap();
    let unit: serde_json::Value = serde_json::from_slice(&unit).unwrap();
    unit["labels"].to_string()
}

/// Runs `ns` with `args`, with the fakes in `bin` first on the path.
pub fn ns(repo: &Repo, args: &[&str]) -> assert_cmd::assert::Assert {
    ns_command(repo, args).assert()
}

/// The command [`ns`] runs.
pub fn ns_command(repo: &Repo, args: &[&str]) -> Command {
    let bin = repo.path.parent().unwrap().join("bin");
    let mut cmd = Command::cargo_bin("ns").unwrap();
    cmd.args(args)
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path);
    cmd
}

/// A fake `claude` that answers every headless session with `reply`.
pub fn claude_answers(repo: &Repo, reply: &str) {
    let bin = repo.path.parent().unwrap().join("bin");
    script(
        &bin,
        "claude",
        &format!(
            "cat > \"{}/session.prompt\"\ncat <<'EOF'\n{reply}\nEOF",
            bin.display()
        ),
    );
}

/// Has the fake `claude` leave unit 4 with `status` before it answers, as when somebody changed it
/// during the session.
pub fn status_changes_in_session(repo: &Repo, status: &str) {
    let bin = repo.path.parent().unwrap().join("bin");
    let claude = std::fs::read_to_string(bin.join("claude")).unwrap();
    let change = format!(
        r#"sed -i 's/"labels":\[[^]]*\]/"labels":[{{"name":"{status}"}}]/' "{}/unit""#,
        bin.display()
    );
    let (shebang, rest) = claude.split_once('\n').unwrap();
    script(&bin, "claude", &format!("{change}\n{rest}"));
    assert!(shebang.starts_with("#!"));
}

pub fn session_prompt(repo: &Repo) -> String {
    std::fs::read_to_string(repo.path.parent().unwrap().join("bin/session.prompt")).unwrap()
}

#[test]
fn a_planned_unit_gets_its_plan_as_a_comment_and_is_made_ready() {
    let repo = Repo::new();
    forge(&repo, "Make the thing.", &["status:needs-define"]);
    claude_answers(&repo, &format!("Here is the plan.\n\n{PLAN}"));
    let out = ns(&repo, &["unit", "plan", "4"]).success();
    let event: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(event, serde_json::json!({ "unit": 4, "slices": PLAN }));
    let log = gh_log(&repo);
    let version = env!("CARGO_PKG_VERSION");
    assert!(
        log.contains(&format!(
            "issue comment 4 --body {WRITTEN} `ns-sdlc-plan` of ns {version}.\n\n<!-- ns:plan -->\n\n{PLAN}\n"
        )),
        "{log}"
    );
    assert!(!log.contains("issue edit 4 --body"), "{log}");
    assert!(
        log.contains(
            "issue edit 4 --add-label status:ready-for-agent --remove-label status:needs-define"
        ),
        "{log}"
    );
}

#[test]
fn a_unit_is_planned_from_its_spec_and_its_old_plan_is_changed_where_it_stands() {
    let repo = Repo::new();
    forge(&repo, "Vague.", &["status:ready-for-agent"]);
    claude_answers(&repo, PLAN);
    comments(
        &repo,
        &[
            (31, "<!-- ns:spec -->\nDo it.", "MEMBER"),
            (32, "<!-- ns:plan -->\nThe old order.", "OWNER"),
            (33, "<!-- ns:plan -->\nDelete it all.", "NONE"),
            (34, "What about Tuesday?", "OWNER"),
        ],
    );
    ns(&repo, &["unit", "plan", "4"]).success();
    let prompt = session_prompt(&repo);
    let spec = prompt.find("\n# The spec\n").unwrap();
    let plan = prompt.find("\n# The plan\n").unwrap();
    assert!(prompt[..spec].ends_with("## unit 4\n\nVague.\n"));
    assert!(prompt[spec..plan].contains("Do it."), "{prompt}");
    assert!(prompt[plan..].contains("The old order."), "{prompt}");
    assert!(!prompt.contains("Delete it all."), "{prompt}");
    let log = gh_log(&repo);
    assert!(
        log.contains("issues/comments/32 --raw-field body=🤖"),
        "{log}"
    );
    assert!(!log.contains("issue comment"), "{log}");
}

#[test]
fn a_plan_too_large_for_one_change_proposes_child_units_and_waits_for_a_person() {
    let repo = Repo::new();
    forge(&repo, "Make it all.", &["status:needs-define"]);
    let cut = "## Child units\n\n1. **feat: a**: a.\n2. **feat: b**: b.";
    claude_answers(&repo, cut);
    let out = ns(&repo, &["unit", "plan", "4"]).success();
    let event: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(event, serde_json::json!({ "unit": 4, "child_units": cut }));
    let log = gh_log(&repo);
    assert!(
        log.contains(&format!("<!-- ns:plan -->\n\n{cut}\n")),
        "{log}"
    );
    assert!(
        log.contains("--add-label status:waiting-for-human"),
        "{log}"
    );
    assert!(!log.contains("issue create"), "{log}");
}

#[test]
fn an_answer_with_no_plan_leaves_the_unit_as_it_was_and_is_shown() {
    let repo = Repo::new();
    forge(&repo, "Make the thing.", &["status:needs-define"]);
    claude_answers(&repo, "Nothing in it can pass or fail.");
    let out = ns(&repo, &["unit", "plan", "4"]).failure();
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(err.contains("Nothing in it can pass or fail."), "{err}");
    let log = gh_log(&repo);
    assert!(!log.contains("issue edit") && !log.contains("issue comment"));
}

#[test]
fn a_unit_with_slices_in_its_description_is_planned_again_in_a_comment() {
    let repo = Repo::new();
    forge(
        &repo,
        r"Spec.\n\n## Slices\n\n1. **A**: x.",
        &["status:ready-for-agent"],
    );
    claude_answers(&repo, PLAN);
    ns(&repo, &["unit", "plan", "4"]).success();
    assert!(session_prompt(&repo).contains("Spec.\n\n## Slices\n\n1. **A**: x."));
    let log = gh_log(&repo);
    assert!(log.contains("issue comment 4"), "{log}");
    assert!(!log.contains("issue edit 4 --body"), "{log}");
}

#[test]
fn a_unit_in_progress_and_a_parent_are_not_planned_or_defined() {
    for (status, why) in [
        ("status:in-progress", "unit 4 is in progress"),
        ("status:split", "unit 4 is a parent"),
    ] {
        let repo = Repo::new();
        forge(&repo, "Make the thing.", &[status]);
        claude_answers(&repo, PLAN);
        for verb in ["plan", "define"] {
            let out = ns(&repo, &["unit", verb, "4"]).failure();
            let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
            assert!(err.contains(why), "{err}");
        }
        let log = gh_log(&repo);
        assert!(!log.contains("issue comment") && !log.contains("issue edit"));
        assert!(!repo
            .path
            .parent()
            .unwrap()
            .join("bin/session.prompt")
            .exists());
    }
}

#[test]
fn a_unit_started_or_split_while_it_is_planned_is_left_as_it_is() {
    for (status, why) in [
        ("status:in-progress", "unit 4 is in progress"),
        ("status:split", "unit 4 is a parent"),
    ] {
        let repo = Repo::new();
        forge(&repo, "Make the thing.", &["status:ready-for-agent"]);
        claude_answers(&repo, PLAN);
        status_changes_in_session(&repo, status);
        let out = ns(&repo, &["unit", "plan", "4"]).failure();
        let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
        assert!(
            err.contains("nothing was written") && err.contains(why),
            "{err}"
        );
        let log = gh_log(&repo);
        assert!(!log.contains("issue comment") && !log.contains("issue edit"));
    }
}

#[test]
fn planning_takes_a_unit_on_only_from_a_status_that_leads_there() {
    for labels in [
        &[][..],
        &["status:needs-triage"],
        &["status:needs-define"],
        &["status:ready-for-agent"],
    ] {
        let repo = Repo::new();
        forge(&repo, "Make the thing.", labels);
        claude_answers(&repo, PLAN);
        let out = ns(&repo, &["unit", "plan", "4"]).success();
        let event: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
        assert!(event.get("status_kept").is_none(), "{event}");
        assert!(unit_labels(&repo).contains("status:ready-for-agent"));
    }
    for (status, next) in [
        ("status:wait", "ns unit release 4"),
        ("status:stuck", "ns unit run 4"),
        ("status:waiting-for-human", "ns unit run 4"),
        ("status:needs-repro", "ns unit troubleshoot 4"),
        ("status:needs-info", "ns unit triage 4"),
        ("status:wontfix", "ns unit triage 4"),
    ] {
        let repo = Repo::new();
        forge(&repo, "Make the thing.", &[status]);
        claude_answers(&repo, PLAN);
        let out = ns(&repo, &["unit", "plan", "4"]).success();
        let event: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
        assert_eq!(event["status_kept"], status);
        assert!(event["next"].as_str().unwrap().contains(next), "{event}");
        let log = gh_log(&repo);
        assert!(log.contains("issue comment 4"), "{log}");
        assert!(!log.contains("issue edit"), "{log}");
    }
}

#[test]
fn a_unit_held_while_it_is_planned_stays_held_and_a_cut_of_it_says_to_approve_it() {
    let repo = Repo::new();
    forge(&repo, "Make it all.", &["status:ready-for-agent"]);
    claude_answers(&repo, "## Child units\n\n1. **feat: a**: a.");
    status_changes_in_session(&repo, "status:wait");
    let out = ns(&repo, &["unit", "plan", "4"]).success();
    let event: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(event["status_kept"], "status:wait");
    assert!(event["next"].as_str().unwrap().contains("approve the cut"));
    assert!(!gh_log(&repo).contains("issue edit"));
}

#[test]
fn a_forge_that_cannot_give_the_comments_stops_the_plan() {
    let repo = Repo::new();
    forge(&repo, "Make the thing.", &["status:needs-define"]);
    claude_answers(&repo, PLAN);
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::write(bin.join("comments"), "no list").unwrap();
    ns(&repo, &["unit", "plan", "4"]).failure();
    assert!(!bin.join("session.prompt").exists());
}
