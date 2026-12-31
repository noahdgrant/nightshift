use crate::common::{labels_json, script, Repo, LABEL_DESCRIPTIONS};
use crate::plan::{gh_log, ns};

use assert_cmd::assert::Assert;
use serde_json::{json, Value};

const DISCLOSURE: &str = "🤖 *Posted by nightshift, an AI agent.*";

#[derive(Default)]
struct Forge {
    /// An error when empty.
    types: &'static str,
    /// Shell lines tried before the other answers.
    first: &'static str,
}

fn repo(forge: Forge) -> Repo {
    let repo = Repo::new();
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let mut names: Vec<&str> = LABEL_DESCRIPTIONS.iter().map(|(name, _)| *name).collect();
    names.extend(["area:cli", "area:docs", "breaking change"]);
    std::fs::write(bin.join("labels.json"), labels_json(&names)).unwrap();
    let unit = |number: u64, status: &str| {
        json!({"id": number.strict_mul(100), "number": number, "title": format!("feat: unit {number}"),
               "body": "", "labels": [{"name": status}], "author_association": "OWNER",
               "html_url": format!("https://github.com/o/r/issues/{number}")})
    };
    let (four, five, six) = (
        unit(4, "status:ready-for-agent"),
        unit(5, "status:needs-triage"),
        unit(6, "status:in-progress"),
    );
    std::fs::write(
        bin.join("open.json"),
        json!([[&four, &five, &six]]).to_string(),
    )
    .unwrap();
    let mut seven = unit(7, "status:wontfix");
    seven["state"] = "closed".into();
    let mut eight = unit(8, "");
    eight["pull_request"] = json!({});
    let nine = unit(9, "status:needs-triage");
    for (number, unit) in [
        (4, four),
        (5, five),
        (6, six),
        (7, seven),
        (8, eight),
        (9, nine),
    ] {
        std::fs::write(bin.join(format!("{number}.json")), unit.to_string()).unwrap();
    }
    let types = match forge.types {
        "" => "echo 'HTTP 404' >&2; exit 1".to_string(),
        types => format!("echo '{types}'"),
    };
    script(
        &bin,
        "gh",
        &format!(
            r#"cd "{bin}"
echo "$@" >> gh.log
case "$*" in
{first}
"label list"*) cat labels.json;;
*"issues?state=open"*) cat open.json;;
"api orgs/"*) {types};;
"issue create"*) echo https://github.com/o/r/issues/9;;
"api --method"*) ;;
"api repos/{{owner}}/{{repo}}/issues/"[4-9]) cat "${{2##*/}}.json";;
esac"#,
            bin = bin.display(),
            first = forge.first,
        ),
    );
    std::fs::write(repo.path.join("unit.md"), "## Goal\n\nIt works.\n").unwrap();
    repo
}

fn printed(out: &Assert) -> Value {
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

fn stderr(out: &Assert) -> String {
    String::from_utf8(out.get_output().stderr.clone()).unwrap()
}

fn changed(repo: &Repo) -> bool {
    let log = gh_log(repo);
    log.contains("issue create") || log.contains("issue edit") || log.contains("--method")
}

#[test]
fn a_new_unit_is_filed_with_its_labels_and_links_and_its_parent_is_split() {
    let repo = repo(Forge::default());
    let out = ns(
        &repo,
        &[
            "unit",
            "new",
            "feat(cli): add it",
            "unit.md",
            "--priority",
            "high",
            "--area",
            "cli,docs",
            "--parent",
            "4",
            "--blocked-by",
            "5",
        ],
    )
    .success();
    assert_eq!(
        printed(&out),
        json!({
            "unit": 9,
            "title": "feat(cli): add it",
            "labels": ["type:feat", "priority:high", "area:cli", "area:docs", "status:needs-triage"],
            "type": null,
            "parent": 4,
            "blocked_by": [5],
        })
    );
    let log = gh_log(&repo);
    for call in [
        format!("issue create --title feat(cli): add it --body {DISCLOSURE}\n\n## Goal\n\nIt works.\n --label type:feat,priority:high,area:cli,area:docs,status:needs-triage\n"),
        "issues/4/sub_issues -F sub_issue_id=900\n".into(),
        "issues/9/dependencies/blocked_by -F issue_id=500\n".into(),
        "issue edit 4 --add-label status:split --remove-label status:ready-for-agent\n".into(),
    ] {
        assert!(log.contains(&call), "{call}\nnot in\n{log}");
    }
}

#[test]
fn a_unit_with_nothing_but_a_title_and_a_description_is_left_for_triage() {
    let repo = repo(Forge::default());
    let out = ns(&repo, &["unit", "new", "fix!: stop it", "unit.md"]).success();
    assert_eq!(
        printed(&out)["labels"],
        json!(["type:fix", "status:needs-triage", "breaking change"])
    );
    let log = gh_log(&repo);
    assert!(
        !log.contains("--method") && !log.contains("issue edit"),
        "{log}"
    );
}

#[test]
fn a_native_type_replaces_the_type_label() {
    let repo = repo(Forge {
        types: r#"[{"name":"Feature"},{"name":"Bug"}]"#,
        ..Forge::default()
    });
    let out = ns(&repo, &["unit", "new", "fix: stop it", "unit.md"]).success();
    assert_eq!(printed(&out)["labels"], json!(["status:needs-triage"]));
    assert_eq!(printed(&out)["type"], "Bug");
    assert!(gh_log(&repo).contains("issues/9 -f type=Bug"));
}

#[test]
fn native_types_that_cannot_be_read_are_said_and_a_repository_without_them_is_not() {
    for (types, said) in [("[{}]", true), ("", false)] {
        let repo = repo(Forge {
            types,
            ..Forge::default()
        });
        let out = ns(&repo, &["unit", "new", "fix: stop it", "unit.md"]).success();
        assert_eq!(printed(&out)["type"], Value::Null);
        let err = stderr(&out);
        assert_eq!(err.contains("missing field `name`"), said, "{err}");
        assert_eq!(err.contains("native types"), said, "{err}");
    }
}

#[test]
fn a_dry_run_prints_the_unit_and_files_nothing() {
    let repo = repo(Forge::default());
    let args = ["unit", "new", "fix: stop it", "unit.md", "--parent", "4"];
    let out = ns(&repo, &[&args[..], &["--dry-run"]].concat()).success();
    assert_eq!(
        printed(&out),
        json!({"dry_run": true, "title": "fix: stop it", "type": null, "parent": 4,
               "labels": ["type:fix", "status:needs-triage"], "blocked_by": []})
    );
    assert!(!changed(&repo), "{}", gh_log(&repo));
}

#[test]
fn a_unit_that_is_wrong_is_refused_before_anything_is_filed() {
    let repo = repo(Forge::default());
    std::fs::write(repo.path.join("empty.md"), "\n").unwrap();
    for (args, says) in [
        (
            &["Stop it", "unit.md"][..],
            "not a Conventional Commit title",
        ),
        (&["feet: stop it", "unit.md"], "one of the types feat, fix"),
        (&["fix: a", "empty.md"], "the description is empty"),
        (&["fix: a", "none.md"], "cannot read none.md"),
        (
            &["feat: unit 5", "unit.md"],
            "unit 5 is open with the same title",
        ),
        (
            &["fix: a", "unit.md", "--area", "web"],
            "no label area:web; its areas are: cli, docs",
        ),
        (&["fix: a", "unit.md", "--parent", "7"], "unit 7 is closed"),
        (
            &["fix: a", "unit.md", "--parent", "6"],
            "unit 6 is in progress",
        ),
        (
            &["fix: a", "unit.md", "--blocked-by", "7"],
            "unit 7 is closed",
        ),
        (
            &["fix: a", "unit.md", "--parent", "8", "--dry-run"],
            "8 is a change request, not a unit",
        ),
        (
            &["fix: a", "unit.md", "--parent", "4", "--blocked-by", "4"],
            "cannot be blocked by its parent 4",
        ),
    ] {
        let out = ns(&repo, &[&["unit", "new"], args].concat()).code(1);
        assert!(stderr(&out).contains(says), "{args:?}: {}", stderr(&out));
    }
    ns(
        &repo,
        &["unit", "new", "fix: a", "unit.md", "--priority", "soon"],
    )
    .code(2);
    assert!(!changed(&repo), "{}", gh_log(&repo));
}

#[test]
fn a_repository_without_the_labels_is_told_what_creates_them() {
    let repo = repo(Forge {
        first: r#""label list"*) echo '[{"name":"type:fix"},{"name":"status:needs-triage"}]';;"#,
        ..Forge::default()
    });
    let args = ["unit", "new", "fix: a", "unit.md", "--parent", "4"];
    let out = ns(&repo, &args).code(1);
    let says = "no label status:split; run `ns init --factory`";
    assert!(stderr(&out).contains(says), "{}", stderr(&out));
    assert!(!changed(&repo));
}

#[test]
fn a_unit_filed_without_one_of_its_links_is_printed_and_said_not_to_be_filed_again() {
    let repo = repo(Forge {
        first: r#"*sub_issues*|*/parent) echo 'HTTP 403' >&2; exit 1;;"#,
        ..Forge::default()
    });
    let args = [
        "unit",
        "new",
        "fix: a",
        "unit.md",
        "--parent",
        "4",
        "--blocked-by",
        "5",
    ];
    let out = ns(&repo, &args).code(1);
    let line = printed(&out);
    assert_eq!((&line["unit"], &line["parent"]), (&json!(9), &Value::Null));
    assert_eq!(line["blocked_by"], json!([5]));
    let err = stderr(&out);
    assert!(
        err.contains("unit 9 was filed, so do not file it again"),
        "{err}"
    );
    assert!(
        err.contains("it is not under its parent 4, which is labeled status:split all the same"),
        "{err}"
    );
    assert!(gh_log(&repo).contains("issue edit 4 --add-label status:split"));
}

#[test]
fn a_repository_with_only_the_framework_is_told_how_to_add_the_factory() {
    let repo = repo(Forge::default());
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "layer = \"framework\"\n",
    )
    .unwrap();
    let out = ns(&repo, &["unit", "new", "fix: a", "unit.md"]).failure();
    assert!(stderr(&out).contains("ns init --factory"));
    assert_eq!(gh_log(&repo), "");
}
