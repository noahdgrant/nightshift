use std::path::Path;
use std::process::Command;

use serde_json::{json, Value};

use crate::common::script;

struct Change {
    title: &'static str,
    from: Value,
    head: &'static str,
    base: &'static str,
    commits: Vec<&'static str>,
    body: Value,
}

const GOOD: &str = "feat(cli): a thing\n\nWhy.\n\nCloses #12\n\nCo-Authored-By: a <a@b>";

/// As the forge renders it.
const DESCRIBED: &str = r#"<p dir="auto">Greets nobody twice.</p>
<h2 dir="auto">Evidence</h2>
<p dir="auto">Before:</p>
<div class="highlight" dir="auto"><pre class="notranslate">$ greet
Hello, !</pre></div>
<h2 dir="auto">Risk</h2>
<p dir="auto">Low.</p>
<h2 dir="auto">How to revert</h2>
<p dir="auto">Revert the commit.</p>
<h2 dir="auto">Defend this</h2>
<p dir="auto">None</p>
<h2 dir="auto">Workarounds</h2>
<p dir="auto">None</p>
<p dir="auto"><span class="issue-keyword">Closes</span> <a href="https://github.com/o/r/issues/12">#12</a></p>
<p dir="auto">🤖 Generated with <a href="https://claude.com/claude-code" rel="nofollow">Claude Code</a></p>"#;

impl Change {
    fn described(body: &str) -> Change {
        Change {
            body: json!(body),
            ..Change::good()
        }
    }

    fn of(title: &'static str, commits: &[&'static str]) -> Change {
        Change {
            title,
            from: json!({ "full_name": "o/r" }),
            head: "feat/a-thing",
            base: "main",
            commits: commits.to_vec(),
            body: json!(DESCRIBED),
        }
    }

    fn good() -> Change {
        Change::of("feat(cli): a thing", &[GOOD])
    }

    fn check(&self, convention: &str) -> (bool, String) {
        let tmp = tempfile::tempdir().unwrap();
        self.check_in(tmp.path(), convention, "")
    }

    fn check_in(&self, dir: &Path, convention: &str, first: &str) -> (bool, String) {
        self.check_on(dir, convention, first, ("pull_request", "9"))
    }

    fn check_on(
        &self,
        dir: &Path,
        convention: &str,
        first: &str,
        (event, number): (&str, &str),
    ) -> (bool, String) {
        let write = |name: &str, json: Value| {
            std::fs::write(dir.join(name), json.to_string()).unwrap();
        };
        write(
            "pr",
            json!({
                "title": self.title, "body_html": self.body, "commits": self.commits.len(),
                "head": { "ref": self.head, "repo": self.from },
                "base": { "ref": self.base, "repo": { "full_name": "o/r" } },
            }),
        );
        let commits: Vec<Value> = self
            .commits
            .iter()
            .map(|message| {
                let merge = message.starts_with("Merge ");
                let parents = if merge { json!([{}, {}]) } else { json!([{}]) };
                json!({ "parents": parents, "commit": { "message": message } })
            })
            .collect();
        write("commits", json!(commits));
        write("issue-12", json!({ "number": 12 }));
        write("issue-13", json!({ "number": 13, "pull_request": {} }));
        let gh = r#"cd "DIR"
FIRST
[ "$1" = api ] || exit 9
for a in "$@"; do last=$a; done
case "$*" in
  *" repos/o/r/pulls/9/commits?per_page=100 "*) file=commits;;
  *" repos/o/r/pulls/9 "*) file=pr;;
  *" repos/o/r/issues/"*) file=issue-$(echo "$*" | sed 's|.*/issues/\([0-9]*\).*|\1|');;
esac
[ -e "$file" ] || { echo "gh: Not Found (HTTP 404)" >&2; exit 1; }
jq -r "$last" "$file""#;
        let gh = gh
            .replace("DIR", &dir.to_string_lossy())
            .replace("FIRST", first);
        script(dir, "gh", &gh);
        script(dir, "sleep", "true");
        let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
        let out = Command::new("bash")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../.github/scripts/check-conventions.sh"
            ))
            .arg(convention)
            .env("PATH", path)
            .env("REPO", "o/r")
            .env("PR", number)
            .env("EVENT", event)
            .current_dir(dir)
            .output()
            .unwrap();
        let said = [out.stdout, out.stderr].concat();
        (
            out.status.success(),
            String::from_utf8_lossy(&said).into_owned(),
        )
    }

    fn passes(&self, convention: &str) {
        let (ok, said) = self.check(convention);
        assert!(ok, "{convention}: {said}");
    }

    fn fails(&self, convention: &str, why: &str) {
        let (ok, said) = self.check(convention);
        assert!(!ok, "{convention}: {said}");
        assert!(said.contains("::error::"), "{said}");
        assert!(said.contains(why), "{said}");
    }
}

const ALL: [&str; 4] = ["title", "issue", "one-commit", "description"];

#[test]
fn a_change_that_keeps_every_convention_passes_each_check() {
    for convention in ALL {
        Change::good().passes(convention);
    }
}

#[test]
fn a_title_is_a_conventional_commit_and_the_commits_own() {
    for title in [
        "fix: a",
        "feat!: a",
        "chore(repo)!: a: b",
        "revert: feat: a",
    ] {
        Change::of(title, &[title]).passes("title");
    }
    for title in [
        "Add a thing",
        "feature: a",
        "feat : a",
        "feat:a",
        "feat: ",
        "feat(): a",
        "Feat: a",
        "",
    ] {
        Change::of(title, &["feat: a"]).fails("title", "The change request's title is not");
    }
    Change::of("feat: a", &["Add a thing"]).fails("title", "A commit's title is not");
    Change::of("feat: a", &["feat: b\n\nfeat: a"]).fails("title", "'feat: b' and 'feat: a'");
}

#[test]
fn with_several_commits_each_has_a_conventional_title_but_a_merge() {
    let merge = "Merge branch 'main' into feat/a-thing";
    Change::of("feat: a", &["feat: a", "fix: b", merge]).passes("title");
    Change::of("feat: a", &["feat: a", "wip"]).fails("title", "'wip'");
}

#[test]
fn a_commits_body_closes_an_issue_that_exists() {
    for commit in [
        "feat: a\n\nCloses #12",
        "feat: a\r\n\r\nfixes: #12\r\n",
        "feat: a\n\nWhy.\nResolved #12, at last.",
        "feat: a\n\nCloses #12, which also prefixes #77 and closes #78a",
    ] {
        Change::of("feat: a", &[commit]).passes("issue");
    }
    for commit in [
        "feat: a",
        "feat: a\n\nSee #12",
        "feat: a\n\nCloses 12",
        "feat: a\n\nCloses #12a",
        "feat: a\n\nThis closes #12",
        "Closes #12",
    ] {
        Change::of("feat: a", &[commit]).fails("issue", "No commit has a line in its body");
    }
    Change::of("feat: a", &["feat: a\n\nCloses #12\nCloses #99"])
        .fails("issue", "#99, which does not exist");
    Change::of("feat: a", &["feat: a\n\nCloses #12, closes #13"])
        .fails("issue", "#13, which is a change request");
}

#[test]
fn a_change_request_holds_one_commit_and_a_merge_of_the_base_counts() {
    let merge = "Merge branch 'main' into feat/a-thing";
    Change::of("feat: a", &[GOOD, merge]).fails("one-commit", "holds 2 commits");
}

fn h2(section: &str) -> String {
    format!("<h2 dir=\"auto\">{section}</h2>")
}

#[test]
fn a_description_has_every_section_with_something_in_it() {
    let sections = [
        ("Evidence", "Risk"),
        ("Risk", "How to revert"),
        ("How to revert", "Defend this"),
        ("Defend this", "Workarounds"),
        ("Workarounds", ""),
    ];
    for (section, next) in sections {
        let renamed = DESCRIBED.replace(&h2(section), &h2("Other"));
        Change::described(&renamed).fails("description", &format!("no section `## {section}`"));
        let heading = h2(section);
        let (above, rest) = DESCRIBED.split_once(&heading).unwrap();
        let end = match next {
            "" => "<p dir=\"auto\"><span".to_string(),
            next => h2(next),
        };
        let (_, below) = rest.split_once(&end).unwrap();
        for nothing in [
            "\n",
            "\n<h3 dir=\"auto\">Before</h3>\n",
            "\n<hr>\n",
            "\n<h1>Other</h1>\n<p>a</p>\n",
        ] {
            let body = format!("{above}{heading}{nothing}{end}{below}");
            Change::described(&body).fails(
                "description",
                &format!("`## {section}` of the description is empty"),
            );
        }
    }
    let mut none = Change::good();
    for body in [Value::Null, json!("")] {
        none.body = body;
        none.fails("description", "no section `## Evidence`");
    }
}

/// The forge's page ends with the last heading, with no newline.
#[test]
fn a_template_left_as_it_is_says_which_section_is_empty() {
    let page = |text: &str| -> String {
        let headings = text.lines().filter_map(|l| l.strip_prefix("## "));
        headings.map(h2).collect::<Vec<_>>().join("\n")
    };
    let template = page(include_str!("../../../.github/pull_request_template.md"));
    Change::described(&template).fails("description", "`## Evidence` of the description is empty");
    let last = h2("Workarounds");
    let (above, _) = DESCRIBED.split_once(&last).unwrap();
    Change::described(&format!("{above}{last}")).fails(
        "description",
        "`## Workarounds` of the description is empty",
    );
}

#[test]
fn text_between_two_smaller_headings_of_one_line_is_something_to_say() {
    let line = "<h3>Before</h3><p>2</p><h3>After</h3>";
    Change::described(&DESCRIBED.replace("<p dir=\"auto\">Low.</p>", line)).passes("description");
}

#[test]
fn none_fills_only_the_sections_that_can_have_nothing_to_say() {
    let filled = |was: &str, none: &str| Change::described(&DESCRIBED.replace(was, none));
    for none in ["None", "none.", "N/A", "Nothing", "<strong>None</strong>"] {
        filled("Low.", none).fails("description", "`## Risk` of the description says only");
        filled("Revert the commit.", none).fails("description", "`## How to revert`");
        filled(">None<", &format!(">{none}<")).passes("description");
    }
    filled("Low.", "None of the callers changes.").passes("description");
}

#[test]
fn a_picture_or_a_line_that_names_an_issue_in_passing_is_something_to_say() {
    for shown in [
        r#"<a href="https://a.example/a.png"><img src="https://a.example/a.png" alt="a"></a>"#,
        r#"<video src="https://a.example/a.mp4" controls="controls"></video>"#,
        r##"Fixes <a href="#">#12</a> for two writers at once."##,
    ] {
        Change::described(&DESCRIBED.replace("Low.", shown)).passes("description");
    }
}

#[test]
fn a_heading_that_output_quotes_is_no_section() {
    let quoted = DESCRIBED.replace(&h2("Risk"), "<pre>## Risk\n&lt;h2&gt;Risk&lt;/h2&gt;</pre>");
    Change::described(&quoted).fails("description", "no section `## Risk`");
}

/// Once the branch below has merged, the forge moves this one to the main branch, and it holds both
/// commits until it is rebased.
#[test]
fn a_stacked_change_request_passes_on_the_branch_below_it_and_is_rebased_after() {
    let mut stacked = Change::good();
    stacked.base = "feat/below";
    for convention in ALL {
        stacked.passes(convention);
    }
    stacked.base = "main";
    stacked.commits = vec!["feat: below\n\nCloses #12", GOOD];
    stacked.fails("one-commit", "git rebase -i origin/main");
}

#[test]
fn a_revert_is_a_change_like_any_other() {
    let forges_own = "Revert \"feat: a\"";
    Change::of(
        forges_own,
        &["Revert \"feat: a\"\n\nThis reverts commit abc."],
    )
    .fails("title", "A revert is `revert: ");
    let revert = Change::of(
        "revert: feat: a",
        &["revert: feat: a\n\nThis reverts commit abc."],
    );
    revert.passes("title");
    revert.fails("issue", "With no issue for the work, open one first");
}

#[test]
fn a_releases_own_changes_are_exempt_and_a_fork_cannot_claim_it() {
    for head in ["release-please--branches--main", "ns-pin--v1.2.3"] {
        let mut release = Change::of("Release", &["Release", "more"]);
        release.body = Value::Null;
        release.head = head;
        for convention in ALL {
            release.passes(convention);
        }
        // `Null` is a fork that was deleted since.
        for from in [json!({ "full_name": "eve/r" }), Value::Null] {
            release.from = from;
            for convention in ALL {
                release.fails(convention, "::error::");
            }
        }
    }
    let mut other = Change::of("Release", &["Release"]);
    for head in ["my-release-please--branches--main", "ns-pin", "ns/12"] {
        other.head = head;
        other.fails("title", "is not a Conventional Commit");
    }
}

#[test]
fn what_an_outsider_writes_is_not_run() {
    let tmp = tempfile::tempdir().unwrap();
    let mut change = Change::of(
        "feat: $(touch ran) `touch ran`\n::set-output name=x::y",
        &["feat: $(touch ran)\n\nCloses #12;touch ran\nCloses #$(touch ran)"],
    );
    change.head = "$(touch${IFS}ran)";
    change.base = "';touch ran;'";
    change.body = json!(
        "<h2>$(touch ran)</h2>`touch ran`\n::set-output name=x::y\n<h2>Risk</h2>$(touch ran)"
    );
    for convention in ALL {
        let (_, said) = change.check_in(tmp.path(), convention, "");
        assert!(!said.contains("\n::set-output"), "{said}");
    }
    assert!(!tmp.path().join("ran").exists());
}

/// A merge queue tries a merge that is no change request, so there is no number and nothing to
/// read.
#[test]
fn in_a_merge_queue_each_check_passes_and_says_what_was_proven_before() {
    let tmp = tempfile::tempdir().unwrap();
    let run = |convention: &str, event: &str| {
        let bad = Change::of("bad", &["bad", "bad"]);
        bad.check_on(tmp.path(), convention, "touch asked", (event, ""))
    };
    for convention in ALL {
        let (ok, said) = run(convention, "merge_group");
        assert!(ok, "{said}");
        assert!(said.contains("proven on each change request"), "{said}");
        assert!(!run(convention, "push").0);
    }
    assert!(!run("nothing", "merge_group").0);
    assert!(!tmp.path().join("asked").exists());
    assert!(!run("title", "pull_request").0);
}

#[test]
fn a_forge_that_fails_is_asked_again_and_never_passes_a_check() {
    let tmp = tempfile::tempdir().unwrap();
    let once = "[ -e failed ] || { touch failed; echo 'HTTP 502' >&2; exit 1; }";
    assert!(Change::good().check_in(tmp.path(), "issue", once).0);
    let down = "case \"$*\" in *issues*) echo 'HTTP 502' >&2; exit 1;; esac";
    let (ok, said) = Change::good().check_in(tmp.path(), "issue", down);
    assert!(!ok && said.contains("Run this job again"), "{said}");
    let (ok, _) = Change::good().check_in(tmp.path(), "title", "echo 'HTTP 502' >&2; exit 1");
    assert!(!ok);
}
