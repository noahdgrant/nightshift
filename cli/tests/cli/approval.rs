//! The approval of a spec and of a plan: how a person gives it, and that nothing is built without.

use serde_json::{json, Value};

use crate::auto::{auto, events as auto_events};
use crate::common::{approval_line, Repo};
use crate::plan::{comments, forge, gh_log, ns, PLAN};
use crate::run::{gh_log as run_gh_log, lines, run, run_args, tools, Fakes};

const SPEC: &str = "<!-- ns:spec -->\nDo it.";

fn planned() -> String {
    format!("<!-- ns:plan -->\n{PLAN}")
}

/// The fingerprint in the line a comment that approves `texts` opens with.
fn fingerprint(subject: &str, texts: &[&str]) -> String {
    let line = approval_line("approved", subject, texts);
    line.split(' ').nth(3).unwrap().to_string()
}

fn printed(out: &assert_cmd::assert::Assert) -> Value {
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

fn stderr(out: &assert_cmd::assert::Assert) -> String {
    String::from_utf8(out.get_output().stderr.clone()).unwrap()
}

/// What `ns unit show` prints of a unit whose spec no person has approved.
pub fn waiting_shown() -> Value {
    let repo = Repo::new();
    forge(&repo, "Vague.", &["status:needs-define"]);
    comments(&repo, &[(31, SPEC, "OWNER")]);
    printed(&ns(&repo, &["unit", "show", "4"]).success())
}

#[test]
fn a_person_reads_the_spec_approves_that_text_and_the_unit_says_who_and_when() {
    let repo = Repo::new();
    forge(&repo, "Vague.", &["status:needs-define"]);
    comments(&repo, &[(31, SPEC, "OWNER")]);
    let shown = printed(&ns(&repo, &["unit", "show", "4"]).success());
    let spec = &shown["records"]["spec"];
    assert_eq!(spec["text"], "Do it.");
    assert_eq!(spec["approved"], Value::Null);
    assert!(shown["waits_for_approval"].is_string(), "{shown}");
    let of = spec["fingerprint"].as_str().unwrap();

    let approve = [
        "unit",
        "approve",
        "4",
        "--spec",
        of,
        "--note",
        "Yes, go on.",
    ];
    let out = printed(&ns(&repo, &approve).success());
    assert_eq!(
        out,
        json!({
            "unit": 4, "approved": "spec", "fingerprint": of, "by": "ann",
            "next": "`ns unit plan 4` plans it",
        })
    );
    let shown = printed(&ns(&repo, &["unit", "show", "4"]).success());
    let approved = &shown["records"]["spec"]["approved"];
    assert_eq!(approved["by"], "ann");
    assert!(approved["at"].as_str().unwrap().starts_with("2026-11-06T"));
    assert!(approved["words"]
        .as_str()
        .unwrap()
        .contains("> Yes, go on."));
    assert!(shown.get("waits_for_approval").is_none(), "{shown}");

    // A second time adds nothing.
    ns(&repo, &approve).success();
    assert_eq!(gh_log(&repo).matches("ns:approved").count(), 1);
}

#[test]
fn an_approval_is_for_the_text_it_names_and_for_no_other() {
    let repo = Repo::new();
    forge(&repo, "Vague.", &["status:needs-define"]);
    comments(&repo, &[(31, SPEC, "OWNER")]);
    let old = fingerprint("spec", &["Do it before."]);
    let err = stderr(&ns(&repo, &["unit", "approve", "4", "--spec", &old]).failure());
    assert!(err.contains("Nothing was approved"), "{err}");
    let err = stderr(&ns(&repo, &["unit", "approve", "4", "--plan", &old]).failure());
    assert!(err.contains("has no plan"), "{err}");
    assert!(!gh_log(&repo).contains("issue comment"));
}

#[test]
fn a_plan_is_approved_only_after_its_spec_and_never_as_a_cut() {
    let of = fingerprint("plan", &["Do it.", PLAN]);
    let approve = ["unit", "approve", "4", "--plan", &of];
    let plan = planned();
    let repo = Repo::new();
    forge(&repo, "Vague.", &["status:ready-for-agent"]);
    comments(&repo, &[(31, SPEC, "OWNER"), (32, &plan, "OWNER")]);
    let err = stderr(&ns(&repo, &approve).failure());
    assert!(err.contains("approve the spec before its plan"), "{err}");

    comments(
        &repo,
        &[
            (31, SPEC, "OWNER"),
            (32, &plan, "OWNER"),
            (33, "/approve spec", "OWNER"),
        ],
    );
    ns(&repo, &approve).success();
    let shown = printed(&ns(&repo, &["unit", "show", "4"]).success());
    assert_eq!(shown["records"]["plan"]["approved"]["by"], "ann");
    assert!(shown.get("waits_for_approval").is_none(), "{shown}");

    let cut = "## Child units\n\n1. **feat: a**: a.";
    let of = fingerprint("plan", &["Do it.", cut]);
    comments(
        &repo,
        &[
            (31, SPEC, "OWNER"),
            (32, &format!("<!-- ns:plan -->\n{cut}"), "OWNER"),
            (33, "/approve spec", "OWNER"),
        ],
    );
    let err = stderr(&ns(&repo, &["unit", "approve", "4", "--plan", &of]).failure());
    assert!(err.contains("`ns-sdlc-plan`"), "{err}");
}

#[test]
fn the_approval_of_a_text_is_not_the_approval_of_a_merge() {
    let repo = Repo::new();
    forge(&repo, "Vague.", &["status:needs-define"]);
    comments(&repo, &[(31, SPEC, "OWNER")]);
    let of = fingerprint("spec", &["Do it."]);
    ns(&repo, &["unit", "approve", "4", "--spec", &of]).success();
    assert!(!repo.path.join(".git/ns/approvals.json").exists());
    for bad in [
        &["unit", "approve", "--all", "--spec", &of][..],
        &["unit", "approve", "4", "5", "--spec", &of],
        &["unit", "approve", "--spec", &of],
        &["unit", "approve", "4", "--revoke", "--spec", &of],
        &["unit", "approve", "4", "--plan", &of, "--spec", &of],
    ] {
        ns(&repo, bad).failure();
    }
    let writes = gh_log(&repo).matches("issue comment").count();
    ns(&repo, &["unit", "approve", "4"]).success();
    assert!(repo.path.join(".git/ns/approvals.json").exists());
    assert_eq!(gh_log(&repo).matches("issue comment").count(), writes);
}

#[test]
fn a_session_that_ns_started_approves_nothing() {
    let repo = Repo::new();
    forge(&repo, "Vague.", &["status:needs-define"]);
    comments(&repo, &[(31, SPEC, "OWNER")]);
    let of = fingerprint("spec", &["Do it."]);
    let mut approve = crate::plan::ns_command(&repo, &["unit", "approve", "4", "--spec", &of]);
    let err = stderr(&approve.env("NS_SESSION", "1").assert().failure());
    assert!(err.contains("not for a session that ns started"), "{err}");
    assert!(!gh_log(&repo).contains("issue comment"));
}

/// Pages of comments by the team for the fakes of `run`, oldest first.
fn page(bodies: &[&str]) -> &'static str {
    let page: Vec<Value> = bodies
        .iter()
        .enumerate()
        .map(|(i, body)| {
            json!({
                "id": 31 + i, "body": body, "author_association": "OWNER",
                "user": { "login": "ann" }, "created_at": format!("2026-11-05T10:00:{i:02}Z"),
            })
        })
        .collect();
    // The fake prints it with `echo`, which reads one level of escapes.
    let page = json!([page]).to_string().replace("\\n", "\\\\n");
    Box::leak(page.into_boxed_str())
}

/// A unit that is ready and waits, as its comments say it, and what the wait is about.
fn waiting() -> Vec<(Fakes, &'static str)> {
    let with = |bodies: &[&str], cleared| Fakes {
        comments: page(bodies),
        cleared,
        ..Fakes::passing()
    };
    let plan = planned();
    let changed = approval_line("approved", "plan", &["Do it otherwise.", PLAN]);
    let by_outsider = "<!-- ns:plan -->\n## Child units\n\n1. **feat: a**: a.";
    vec![
        (with(&[], false), "it has no spec"),
        (with(&[SPEC], true), "no person has approved its spec"),
        (with(&["/approve spec", SPEC], true), "approved its spec"),
        (with(&[&plan], true), "it has a plan and no spec"),
        (
            with(&[SPEC, &plan, "/approve spec"], true),
            "no person has approved its plan",
        ),
        (
            with(&[SPEC, &plan, "/approve spec", &changed], true),
            "no person has approved its plan",
        ),
        (
            with(&[SPEC, by_outsider, "/approve spec", "/approve plan"], true),
            "cuts it into child units",
        ),
    ]
}

#[test]
fn a_unit_that_waits_is_not_run_by_hand_and_keeps_its_status() {
    for (fakes, why) in waiting() {
        let repo = Repo::new();
        let out = run(&repo, &tools(&repo, &fakes)).failure();
        let printed = lines(&out.get_output().stdout);
        assert_eq!(printed.len(), 1, "{printed:?}");
        let waits = printed[0]["waits_for_approval"].as_str().unwrap();
        assert!(waits.contains(why), "{waits}");
        assert!(printed[0]["next"].is_string());
        assert!(!run_gh_log(&repo).contains("issue edit"), "{why}");
        assert!(!repo.workspace("5").exists());
    }
}

#[test]
fn the_runner_passes_over_a_unit_that_waits_and_says_so_once() {
    for (fakes, why) in waiting() {
        let repo = Repo::new();
        let out = auto(&repo, &fakes, &[]).success();
        let said: Vec<Value> = auto_events(&out);
        let waits: Vec<&Value> = said
            .iter()
            .filter(|e| e.get("waits_for_approval").is_some())
            .collect();
        assert_eq!(waits.len(), 1, "{said:?}");
        assert!(waits[0]["waits_for_approval"]
            .as_str()
            .unwrap()
            .contains(why));
        assert!(!run_gh_log(&repo).contains("issue edit"), "{why}");

        let plan = printed(&auto(&repo, &fakes, &["--dry-run"]).success());
        assert_eq!(plan["queue"], json!([]));
        let skipped = plan["skipped"][0]["why"].as_str().unwrap();
        assert!(skipped.starts_with("waits for an approval: ") && skipped.contains(why));
    }
}

#[test]
fn a_workspace_made_by_hand_is_no_run_and_lets_no_unit_go_on() {
    let repo = Repo::new();
    let fakes = Fakes {
        cleared: false,
        ..Fakes::passing()
    };
    let path = tools(&repo, &fakes);
    run_args(&repo, &path, &["workspace", "new", "5"]).success();
    assert!(repo.workspace("5").exists());
    let plan = printed(&auto(&repo, &fakes, &["--dry-run"]).success());
    assert_eq!(plan["queue"], json!([]));
    let skipped = plan["skipped"][0]["why"].as_str().unwrap();
    assert!(skipped.starts_with("waits for an approval: it has no spec"));
    let list = ["unit", "list", "--attention", "--json"];
    let item = printed(&run_args(&repo, &path, &list).success());
    assert_eq!(item["action"], "approve");
    let err = stderr(&run(&repo, &path).failure());
    assert!(err.contains("it has no spec"), "{err}");
}

#[test]
fn attention_lists_a_ready_unit_that_waits_with_what_to_do() {
    for (fakes, why) in waiting() {
        let repo = Repo::new();
        let path = tools(&repo, &fakes);
        let list = ["unit", "list", "--attention", "--json"];
        let item = printed(&run_args(&repo, &path, &list).success());
        assert_eq!(item["action"], "approve");
        assert!(item["what"].as_str().unwrap().contains(why), "{item}");
        assert!(item["where"].is_string());
    }
}

#[test]
fn an_approved_or_a_cleared_unit_is_built_and_attention_does_not_list_it() {
    let plan = planned();
    let spec_line = approval_line("approved", "spec", &["Do it."]);
    let plan_line = approval_line("approved", "plan", &["Do it.", PLAN]);
    let cleared = approval_line("cleared", "plan", &["Do it.", PLAN]);
    let alone = approval_line("cleared", "plan", &["Add a thing", "Make the thing.", PLAN]);
    for bodies in [
        &[SPEC, "/approve spec"][..],
        &[SPEC, &plan, "/approve spec", "/approve plan"],
        &[SPEC, &plan, &spec_line, &plan_line],
        &[SPEC, &plan, &spec_line, &cleared],
        &[&plan, &alone],
    ] {
        let repo = Repo::new();
        let fakes = Fakes {
            comments: page(bodies),
            cleared: false,
            ..Fakes::passing()
        };
        let path = tools(&repo, &fakes);
        let list = run_args(&repo, &path, &["unit", "list", "--attention"]).success();
        let list = String::from_utf8(list.get_output().stdout.clone()).unwrap();
        assert_eq!(list, "Nothing needs a person.\n");
        run(&repo, &path).success();
        assert!(run_gh_log(&repo).contains("pr create"), "{bodies:?}");
    }
}

#[test]
fn a_spec_edited_while_the_unit_is_built_stops_the_run_for_a_person_and_an_approval_resumes_it() {
    let repo = Repo::new();
    let fakes = |bodies: &[&str]| Fakes {
        comments: page(bodies),
        ..Fakes::passing()
    };
    let path = tools(&repo, &fakes(&[SPEC, "/approve spec"]));
    let stop_after_build = ["unit", "run", "5", "--ci-poll-seconds", "0"];
    run_args(&repo, &path, &stop_after_build).success();
    run_args(&repo, &path, &stop_after_build).success();

    let edited = "<!-- ns:spec -->\nDo it otherwise.";
    let line = approval_line("approved", "spec", &["Do it."]);
    let path = tools(&repo, &fakes(&[edited, &line]));
    let out = run(&repo, &path).failure();
    let printed = lines(&out.get_output().stdout);
    let last = printed.last().unwrap();
    assert!(last["waits_for_approval"]
        .as_str()
        .unwrap()
        .contains("spec"));
    let err = stderr(&out);
    assert!(err.contains("stopped in review"), "{err}");
    let edits = run_gh_log(&repo);
    let edit = edits
        .lines()
        .rfind(|l| l.starts_with("issue edit"))
        .unwrap();
    assert!(
        edit.contains("--add-label status:waiting-for-human"),
        "{edit}"
    );
    let list = ["unit", "list", "--attention", "--json"];
    let item: Value = self::printed(&run_args(&repo, &path, &list).success());
    assert_eq!(item["action"], "approve");

    let path = tools(&repo, &fakes(&[edited, "/approve spec"]));
    let out = run(&repo, &path).success();
    let moved = lines(&out.get_output().stdout);
    assert_eq!(moved[0]["state"], "review", "{moved:?}");

    let list = run_args(&repo, &path, &["grade", "list", "--json"]).success();
    let stage = lines(&list.get_output().stdout)
        .into_iter()
        .find(|l| l["stage"] == "spec")
        .unwrap();
    assert_eq!((&stage["units"], &stage["changes"]), (&json!(1), &json!(1)));
}
