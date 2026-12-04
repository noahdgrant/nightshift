use anyhow::{Context as _, Result};

use super::rounds::Rounds;
use super::verdict::{self, Verdict, FAIL_LINE, PASS_LINE};
use super::{check, findings, Context, Done, Facts, SessionVerdict};
use crate::artifact;
use crate::manifest::{self, Place};
use crate::runlog::RunLog;
use crate::skill;
use crate::state::{Outcome, State};

/// One part of the change a review judges. The skill has a section for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Correctness,
    Security,
    Spec,
    Tests,
    Architecture,
    DocsAndComments,
}

impl Area {
    /// The area's name, as the skill's section for it and a session's prompt call it.
    pub fn name(self) -> &'static str {
        match self {
            Area::Correctness => "correctness",
            Area::Security => "security",
            Area::Spec => "spec",
            Area::Tests => "tests",
            Area::Architecture => "architecture",
            Area::DocsAndComments => "docs and comments",
        }
    }

    /// Whether a change to a doc, and not only to code, is something the area judges.
    fn judges_docs(self) -> bool {
        match self {
            Area::Spec | Area::DocsAndComments => true,
            Area::Correctness | Area::Security | Area::Tests | Area::Architecture => false,
        }
    }
}

/// What one review session looks at: a name for it, and the review areas it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Focus {
    pub name: &'static str,
    pub areas: &'static [Area],
}

const AREAS: [Area; 6] = [
    Area::Correctness,
    Area::Security,
    Area::Spec,
    Area::Tests,
    Area::Architecture,
    Area::DocsAndComments,
];

const ALL: [Focus; 1] = [Focus {
    name: "All areas",
    areas: &AREAS,
}];

const GROUPS: [Focus; 3] = [
    Focus {
        name: "Behavior",
        areas: &[Area::Correctness, Area::Security],
    },
    Focus {
        name: "Requirements and tests",
        areas: &[Area::Spec, Area::Tests],
    },
    Focus {
        name: "Maintainability",
        areas: &[Area::Architecture, Area::DocsAndComments],
    },
];

const EACH: [Focus; 6] = [
    Focus {
        name: "Correctness",
        areas: &[Area::Correctness],
    },
    Focus {
        name: "Security",
        areas: &[Area::Security],
    },
    Focus {
        name: "Spec",
        areas: &[Area::Spec],
    },
    Focus {
        name: "Tests",
        areas: &[Area::Tests],
    },
    Focus {
        name: "Architecture",
        areas: &[Area::Architecture],
    },
    Focus {
        name: "Docs and comments",
        areas: &[Area::DocsAndComments],
    },
];

/// The sessions a review of `sessions` (1, 3 or 6, as `[review] sessions` allows) runs, in order.
pub fn focuses(sessions: u32) -> &'static [Focus] {
    match sessions {
        1 => &ALL,
        3 => &GROUPS,
        _ => &EACH,
    }
}

/// The heading that starts a session's section in the kept review.
pub(super) const SECTION: &str = "# Review session: ";

/// Has the harness review the unit's changes, in one, three or six sessions one after another. They
/// read the change and change nothing. See [`check::run`] for how a session ends; a review fails
/// when any session fails, and goes wrong when any session does.
pub fn run(ctx: &mut Context) -> Result<Done> {
    let dir = ctx
        .workspace
        .as_ref()
        .context("review ran before setup made a workspace")?
        .path
        .clone();
    let root = ctx.vcs.root_find(&ctx.from)?;
    let sessions = manifest::review_sessions_read(&root)?;
    let unit = crate::forge::unit_described_get(ctx.forge.as_ref(), &dir, ctx.unit)?;
    let build = artifact::read(&dir, &ctx.unit.to_string(), "build.md")?;
    let base = ctx.vcs.workspace_base_find(&dir)?;
    let diff = ctx.vcs.workspace_diff(&dir, &base)?;
    let skill = skill::load(skill::REVIEW)?;
    let skill = instructions(&skill, &standards_read(&root));
    let id = ctx.unit.to_string();
    let reviews = Rounds::new(&dir, &id, "review");
    let last = reviews.last();
    let previous = reviews.last_unmet();
    let round = reviews.so_far() + 1;
    let head = ctx.vcs.workspace_head_find(&dir)?;
    let since = since_read(ctx, &dir, &id, round)?;
    let plan: Vec<_> = focuses(sessions)
        .iter()
        .map(|focus| (focus, kept(last.as_deref(), since.as_deref(), focus)))
        .collect();
    let names = |keeps: bool| -> Vec<&str> {
        plan.iter()
            .filter(|(_, held)| held.is_some() == keeps)
            .map(|(focus, _)| focus.name)
            .collect()
    };
    let log = RunLog::open(ctx.vcs.as_ref(), &root)?;
    log.append(&serde_json::json!({
        "unit": id, "state": "review", "round": round,
        "read": if since.is_some() { "since_last" } else { "whole" },
        "ran": names(false), "kept": names(true),
    }))?;
    let mut kept = Vec::new();
    let mut passed = true;
    for (focus, held) in plan {
        if let Some(section) = held {
            kept.push((focus, section.to_string()));
            continue;
        }
        let earlier = previous
            .as_deref()
            .and_then(|text| earlier_findings(text, focus));
        let outcome = check::run(
            ctx,
            State::Review,
            Place::Review,
            false,
            prompt(
                &skill,
                focus,
                &unit.title,
                &unit.body,
                &build,
                &diff,
                Earlier {
                    findings: earlier,
                    since: since.as_deref(),
                },
            ),
        )?;
        passed &= matches!(outcome, Outcome::Pass);
        kept.push((focus, artifact::read(&dir, &id, "evidence.md")?));
    }
    // A review asks for only PASS and FAIL; any other verdict does not let the unit ship.
    let text = merge(&kept, passed);
    artifact::write(&dir, &id, "evidence.md", &text)?;
    let path = reviews.keep(&text)?;
    artifact::write(&dir, &id, HEAD_FILE, &head)?;
    Ok(Done {
        outcome: if passed { Outcome::Pass } else { Outcome::Fail },
        facts: facts(&kept, &text, &path),
    })
}

/// The facts of a review: the merged `verdict`, the `findings` of every session added up, the
/// `artifact` and a `sessions` entry with the name and verdict of each session.
fn facts(sessions: &[(&Focus, String)], merged: &str, artifact: &std::path::Path) -> Facts {
    let found = findings::review(merged)
        .iter()
        .map(|s| s.findings.len())
        .sum();
    let mut facts = Facts::check(verdict::parse(merged), found, artifact);
    facts.sessions = Some(
        sessions
            .iter()
            .map(|(focus, text)| SessionVerdict {
                name: focus.name.to_string(),
                verdict: super::reported(verdict::parse(text)),
            })
            .collect(),
    );
    facts
}

/// The commit the last review saw, kept with the unit's other notes.
const HEAD_FILE: &str = "review.head";

/// The diff from the commit the previous review saw to the head, for a review after the first.
/// `None` for the first review, when no commit was kept, and when the diff to that commit cannot
/// be made (any `git diff` error, such as a commit that is gone); the review then reads the whole
/// change.
fn since_read(
    ctx: &Context,
    dir: &std::path::Path,
    id: &str,
    round: usize,
) -> Result<Option<String>> {
    if round == 1 {
        return Ok(None);
    }
    let Ok(seen) = artifact::read(dir, id, HEAD_FILE) else {
        return Ok(None);
    };
    let seen = seen.trim();
    // The rework rewrites the unit's one commit, so `seen` is rarely an ancestor of the head; the
    // diff still reads between any two commits. Any failure to make it falls back to `whole`.
    Ok(ctx.vcs.workspace_diff(dir, seen).ok())
}

/// The review that merges what each session found: a section for each session, then the verdict
/// line the CLI reads.
fn merge(sessions: &[(&Focus, String)], passed: bool) -> String {
    let mut text = String::new();
    for (focus, found) in sessions {
        text.push_str(&format!("{SECTION}{}\n\n{}\n\n", focus.name, found.trim()));
    }
    text.push_str(if passed { PASS_LINE } else { FAIL_LINE });
    text.push('\n');
    text
}

/// What the session of `focus` found in the kept review `text`, when its verdict was not a pass.
fn earlier_findings<'a>(text: &'a str, focus: &Focus) -> Option<&'a str> {
    section(text, focus).filter(|section| {
        matches!(
            verdict::parse(section),
            Some(Verdict::Fail | Verdict::Inconclusive)
        )
    })
}

/// The section the session of `focus` keeps from the last review `last`, instead of running again:
/// only when that section passed, and `since`, the diff since that review, reaches none of the
/// session's areas. `None` when the session runs: on a first review, when the whole change is
/// read, or when the last review has no section for it.
fn kept<'a>(last: Option<&'a str>, since: Option<&str>, focus: &Focus) -> Option<&'a str> {
    let since = since?;
    let section = section(last?, focus)?;
    let passed = verdict::parse(section) == Some(Verdict::Pass);
    (passed && !focus.areas.iter().any(|&area| reaches(since, area))).then_some(section)
}

/// The extensions of files that are docs, not code. A `.txt` file is left out: it is as often a
/// build file (`CMakeLists.txt`), a dependency list (`requirements.txt`) or test data.
const DOCS: [&str; 4] = ["md", "markdown", "rst", "adoc"];

/// Whether `diff`, a unified diff as `git diff` makes it, changes anything `area` judges. Every
/// area judges a change to code, any file that is not a doc under its old or new name, and spec
/// and docs and comments a change to a doc as well. A diff with text but no file header it can read (coloured, say)
/// reaches every area, so a session runs rather than keeps a verdict on a guess.
fn reaches(diff: &str, area: Area) -> bool {
    let mut files = diff
        .lines()
        .filter_map(|line| line.strip_prefix("diff --git "))
        // Both names, so a rename from code to a doc still counts as a change to code.
        .flat_map(|names| match names.rsplit_once(" b/") {
            Some((a, b)) => [a, b],
            None => [names, names],
        })
        .peekable();
    if files.peek().is_none() {
        return !diff.trim().is_empty();
    }
    files.any(|file| {
        let doc = std::path::Path::new(file)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| DOCS.contains(&e));
        !doc || area.judges_docs()
    })
}

/// The section the session of `focus` wrote in the kept review `text`, without its heading.
fn section<'a>(text: &'a str, focus: &Focus) -> Option<&'a str> {
    let heading = format!("{SECTION}{}\n", focus.name);
    let from = if text.starts_with(&heading) {
        0
    } else {
        text.find(&format!("\n{heading}"))? + 1
    };
    let section = &text[from + heading.len()..];
    // The last section is followed by the review's own verdict line, which is not its.
    let section = match section.find(&format!("\n{SECTION}")) {
        Some(end) => &section[..end],
        None => section
            .trim_end()
            .rsplit_once('\n')
            .map_or("", |(own, _)| own),
    };
    Some(section.trim())
}

/// The one verdict a set of sessions comes to, when each gave `verdicts`: `None` when a session
/// gave none, ERROR when one said so, FAIL when any gave anything else but PASS, PASS otherwise.
pub fn verdicts_merge(verdicts: &[Option<Verdict>]) -> Option<Verdict> {
    let mut merged = Verdict::Pass;
    for verdict in verdicts {
        match verdict {
            None => return None,
            Some(Verdict::Pass) => {}
            Some(Verdict::Error) => merged = Verdict::Error,
            Some(_) if merged == Verdict::Pass => merged = Verdict::Fail,
            Some(_) => {}
        }
    }
    Some(merged)
}

/// The coding standards a review judges against: the ones that ship with `ns`, then each file the
/// repository's `AGENTS.md` (or its `CLAUDE.md`) names in backticks that exists in `root`. The
/// shipped standards' own copy is left out, since they come first.
pub fn standards_read(root: &std::path::Path) -> String {
    let mut text = format!("## {}\n\n{}\n\n", skill::STANDARDS_PATH, skill::STANDARDS);
    let Some(pointers) = ["AGENTS.md", "CLAUDE.md"]
        .iter()
        .find_map(|name| std::fs::read_to_string(root.join(name)).ok())
    else {
        return text;
    };
    let mut seen = Vec::new();
    for path in pointers.split('`').skip(1).step_by(2) {
        let skip = !path.ends_with(".md")
            || std::path::Path::new(path).is_absolute()
            || path.contains("..")
            || path == skill::STANDARDS_PATH
            || seen.contains(&path);
        if skip {
            continue;
        }
        if let Ok(file) = std::fs::read_to_string(root.join(path)) {
            text.push_str(&format!("## {path}\n\n{}\n\n", file.trim_end()));
            seen.push(path);
        }
    }
    text
}

/// What a review session starts with: the review skill, then the coding standards it judges by.
pub fn instructions(skill: &str, standards: &str) -> String {
    format!("{skill}\n\n# The coding standards\n\n{standards}")
}

/// What a review session is told about the reviews before it: its own findings that were not met,
/// and the diff since the commit the last review saw.
#[derive(Default, Clone, Copy)]
pub struct Earlier<'a> {
    pub findings: Option<&'a str>,
    pub since: Option<&'a str>,
}

/// What a review after the first is told about the diff since the last review.
const SINCE_RULES: &str = "# Changed since the last review\n\n\
    Review this diff. The change above is for reference. Raise a new Important finding only for a \
    defect this diff introduced: a defect that was already there when the last review read that \
    code is not raised, even in code this diff touches. A Critical finding is raised wherever it \
    is. Do not raise again a finding the previous review marked Fixed or Withdrawn, unless this \
    diff undid the fix. An earlier finding still open stays open.";

/// The prompt that has the harness review a change with one session. `ns eval review` builds the
/// same one.
pub fn prompt(
    skill: &str,
    focus: &Focus,
    title: &str,
    body: &str,
    build: &str,
    diff: &str,
    earlier: Earlier,
) -> String {
    let previous = earlier
        .findings
        .map(|text| format!("# Findings from the previous review\n\n{text}\n\n"))
        .unwrap_or_default();
    let since = earlier
        .since
        .map(|diff| {
            let diff = if diff.trim().is_empty() {
                "Nothing changed since the last review."
            } else {
                diff
            };
            format!("\n{SINCE_RULES}\n\n{diff}\n")
        })
        .unwrap_or_default();
    format!(
        "{skill}\n\n# Your focus\n\n{}: review only these areas: {}. Leave the others out.\n\n\
         # The unit\n\n## {title}\n\n{body}\n\n# The build summary\n\n{build}\n\n\
         {previous}# The change\n\n{diff}\n{since}",
        focus.name,
        focus
            .areas
            .iter()
            .map(|area| area.name())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(sessions: u32) -> Vec<&'static str> {
        focuses(sessions).iter().map(|f| f.name).collect()
    }

    #[test]
    fn a_review_reports_the_merged_verdict_the_findings_and_each_sessions_verdict() {
        let found = "- a.rs:1\n- Fix level: code\n- Durable fix: a type\n\n- b.rs:2\n- Fix level: prose\nVERDICT: FAIL";
        let kept: Vec<(&Focus, String)> = vec![
            (&GROUPS[0], found.to_string()),
            (&GROUPS[1], "fine\nVERDICT: PASS".to_string()),
            (&GROUPS[2], "fine\nVERDICT: PASS".to_string()),
        ];
        let text = merge(&kept, false);
        let facts = facts(&kept, &text, std::path::Path::new("/w/.ns/7/review-1.md"));
        assert_eq!(
            {
                let mut event = serde_json::json!({});
                facts.onto(&mut event);
                event
            },
            serde_json::json!({
                "verdict": "FAIL",
                "findings": 2,
                "artifact": "/w/.ns/7/review-1.md",
                "sessions": [
                    {"name": "Behavior", "verdict": "FAIL"},
                    {"name": "Requirements and tests", "verdict": "PASS"},
                    {"name": "Maintainability", "verdict": "PASS"},
                ],
            })
        );
    }

    #[test]
    fn a_session_that_ends_in_error_has_no_verdict_in_its_entry() {
        let kept: Vec<(&Focus, String)> = vec![(&GROUPS[0], "broke\nVERDICT: ERROR".to_string())];
        let facts = facts(
            &kept,
            "VERDICT: FAIL",
            std::path::Path::new("/w/.ns/7/review-1.md"),
        );
        let mut event = serde_json::json!({});
        facts.onto(&mut event);
        assert_eq!(event["sessions"], serde_json::json!([{"name": "Behavior"}]));
    }

    #[test]
    fn one_session_has_every_area_three_have_groups_and_six_have_one_each() {
        assert_eq!(focuses(1)[0].areas, AREAS);
        assert_eq!(
            names(3),
            ["Behavior", "Requirements and tests", "Maintainability"]
        );
        assert_eq!(focuses(3)[0].areas, [Area::Correctness, Area::Security]);
        assert_eq!(focuses(3)[1].areas, [Area::Spec, Area::Tests]);
        assert_eq!(
            focuses(3)[2].areas,
            [Area::Architecture, Area::DocsAndComments]
        );
        assert_eq!(focuses(6).len(), 6);
        let each: Vec<_> = focuses(6).iter().flat_map(|f| f.areas.to_vec()).collect();
        assert_eq!(each, AREAS);
        assert!(focuses(6).iter().all(|f| f.areas.len() == 1));
    }

    #[test]
    fn the_prompt_names_the_focus_and_only_the_focus() {
        let got = prompt(
            "SKILL",
            &GROUPS[0],
            "T",
            "B",
            "built",
            "diff",
            Earlier::default(),
        );
        assert_eq!(
            got,
            "SKILL\n\n# Your focus\n\nBehavior: review only these areas: correctness, security. \
             Leave the others out.\n\n# The unit\n\n## T\n\nB\n\n# The build summary\n\nbuilt\n\n\
             # The change\n\ndiff\n"
        );
        let got = prompt(
            "S",
            &EACH[5],
            "T",
            "B",
            "b",
            "d",
            Earlier {
                findings: Some("old\nVERDICT: FAIL"),
                since: None,
            },
        );
        assert!(got.contains("Docs and comments: review only these areas: docs and comments."));
        assert!(got
            .contains("# Findings from the previous review\n\nold\nVERDICT: FAIL\n\n# The change"));
    }

    #[test]
    fn a_later_review_is_given_the_diff_since_the_last_one_and_the_rule_for_code_it_leaves_out() {
        let first = prompt("S", &ALL[0], "T", "B", "b", "WHOLE", Earlier::default());
        assert!(!first.contains("Changed since the last review"));
        let later = prompt(
            "S",
            &ALL[0],
            "T",
            "B",
            "b",
            "WHOLE",
            Earlier {
                since: Some("SINCE"),
                ..Earlier::default()
            },
        );
        assert!(later.contains("# The change\n\nWHOLE\n\n# Changed since the last review\n\n"));
        assert!(later.ends_with("\nSINCE\n"));
        assert!(later.contains("Review this diff."));
        assert!(
            later.contains("Raise a new Important finding only for a defect this diff introduced")
        );
        assert!(later.contains("A Critical finding is raised wherever it is."));
        assert!(later.contains("Fixed or Withdrawn"));
    }

    #[test]
    fn a_later_review_with_an_empty_diff_says_nothing_changed() {
        let got = prompt(
            "S",
            &ALL[0],
            "T",
            "B",
            "b",
            "WHOLE",
            Earlier {
                since: Some(""),
                ..Earlier::default()
            },
        );
        assert!(got.ends_with("\nNothing changed since the last review.\n"));
    }

    #[test]
    fn the_skill_asks_for_one_finding_per_class_and_limits_later_rounds() {
        let skill = crate::skill::load(crate::skill::REVIEW).unwrap();
        assert!(skill.contains("report one finding that names the class and lists every instance"));
        assert!(skill.contains("`# Changed since the last review`"));
        assert!(
            skill.contains("Raise a new Important finding only for a defect the diff introduced")
        );
    }

    const CODE_EDIT: &str = "diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n\
        --- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-let a = 1;\n+let a = 2;\n";
    const DOC_EDIT: &str = "diff --git a/README.md b/README.md\nindex 1..2 100644\n\
        --- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-old\n+new\n";
    fn edit_of(file: &str) -> String {
        format!(
            "diff --git a/{file} b/{file}\nindex 1..2 100644\n--- a/{file}\n+++ b/{file}\n\
             @@ -1 +1 @@\n-old\n+new\n"
        )
    }

    fn reached_by(diff: &str) -> Vec<&'static str> {
        AREAS
            .into_iter()
            .filter(|&area| reaches(diff, area))
            .map(Area::name)
            .collect()
    }

    const EVERY_AREA: [&str; 6] = [
        "correctness",
        "security",
        "spec",
        "tests",
        "architecture",
        "docs and comments",
    ];

    #[test]
    fn a_change_to_code_reaches_every_area() {
        assert_eq!(reached_by(CODE_EDIT), EVERY_AREA);
    }

    #[test]
    fn a_change_to_a_doc_reaches_spec_and_docs_only() {
        assert_eq!(reached_by(DOC_EDIT), ["spec", "docs and comments"]);
        let added = "diff --git a/docs/b.md b/docs/b.md\nnew file mode 100644\n";
        assert_eq!(reached_by(added), ["spec", "docs and comments"]);
    }

    #[test]
    fn a_change_to_a_build_file_or_test_data_reaches_every_area() {
        for file in ["CMakeLists.txt", "requirements.txt", "tests/vectors.txt"] {
            assert_eq!(reached_by(&edit_of(file)), EVERY_AREA, "{file}");
        }
    }

    #[test]
    fn a_diff_of_a_doc_and_code_reaches_every_area() {
        let diff = format!("{DOC_EDIT}{CODE_EDIT}");
        assert_eq!(reached_by(&diff), EVERY_AREA);
    }

    #[test]
    fn a_rename_from_code_to_a_doc_reaches_every_area() {
        let diff = "diff --git a/src/a.rs b/docs/a.md\nsimilarity index 100%\n\
            rename from src/a.rs\nrename to docs/a.md\n";
        assert_eq!(reached_by(diff), EVERY_AREA);
    }

    #[test]
    fn a_rename_between_docs_reaches_spec_and_docs_only() {
        let diff = "diff --git a/docs/a.md b/docs/b.rst\nsimilarity index 100%\n\
            rename from docs/a.md\nrename to docs/b.rst\n";
        assert_eq!(reached_by(diff), ["spec", "docs and comments"]);
    }

    #[test]
    fn a_changed_binary_file_reaches_every_area() {
        let diff = "diff --git a/logo.png b/logo.png\nindex 1..2 100644\n\
            Binary files a/logo.png and b/logo.png differ\n";
        assert_eq!(reached_by(diff), EVERY_AREA);
    }

    #[test]
    fn a_diff_it_cannot_read_reaches_every_area() {
        let coloured = "\x1b[1mdiff --git a/README.md b/README.md\x1b[m\n\
            \x1b[31m-old\x1b[m\n\x1b[32m+new\x1b[m\n";
        assert_eq!(reached_by(coloured), EVERY_AREA);
    }

    #[test]
    fn an_empty_diff_reaches_nothing() {
        assert!(reached_by("").is_empty());
        assert!(reached_by("\n").is_empty());
    }

    #[test]
    fn a_session_that_passed_and_is_not_reached_keeps_its_pass() {
        let last = merge(
            &[
                (&EACH[0], found("hole\nVERDICT: FAIL\n")),
                (&EACH[1], found("safe\nVERDICT: PASS\n")),
                (&EACH[2], found("met\nVERDICT: PASS\n")),
            ],
            false,
        );
        let last = Some(last.as_str());
        // A diff of a doc reaches neither security nor anything else that judges code only.
        assert_eq!(
            kept(last, Some(DOC_EDIT), &EACH[1]),
            Some("safe\nVERDICT: PASS")
        );
        // A session whose areas the diff reaches runs, even after a pass.
        assert_eq!(kept(last, Some(DOC_EDIT), &EACH[2]), None);
        assert_eq!(kept(last, Some(CODE_EDIT), &EACH[1]), None);
        // A session that failed runs, whatever the diff reaches.
        assert_eq!(kept(last, Some(""), &EACH[0]), None);
        assert_eq!(kept(last, Some(""), &EACH[2]), Some("met\nVERDICT: PASS"));
    }

    #[test]
    fn every_session_runs_without_a_diff_since_the_last_review_or_its_section() {
        let last = merge(&[(&GROUPS[2], found("tidy\nVERDICT: PASS\n"))], true);
        assert_eq!(kept(Some(&last), None, &GROUPS[2]), None);
        assert_eq!(kept(None, Some(""), &GROUPS[2]), None);
        assert_eq!(kept(Some(&last), Some(""), &EACH[4]), None);
        assert_eq!(
            kept(Some(&last), Some(""), &GROUPS[2]),
            Some("tidy\nVERDICT: PASS")
        );
    }

    #[test]
    fn the_instructions_are_the_skill_then_the_standards() {
        assert_eq!(
            instructions("SKILL", "STD"),
            "SKILL\n\n# The coding standards\n\nSTD"
        );
    }

    #[test]
    fn the_standards_are_the_shipped_ones_then_the_files_agents_md_points_to() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/RULES.md"), "rules text").unwrap();
        std::fs::write(
            root.join("AGENTS.md"),
            "- **Rules**: `docs/RULES.md`, and `docs/GONE.md`, `src/main.rs`, \
             `.nightshift/coding-standards.md`, `docs/RULES.md`.\n",
        )
        .unwrap();
        let got = standards_read(root);
        assert_eq!(
            got,
            format!(
                "## .nightshift/coding-standards.md\n\n{}\n\n## docs/RULES.md\n\nrules text\n\n",
                skill::STANDARDS
            )
        );
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(
            standards_read(empty.path()),
            format!(
                "## .nightshift/coding-standards.md\n\n{}\n\n",
                skill::STANDARDS
            )
        );
    }

    #[test]
    fn a_claude_md_is_read_for_pointers_when_there_is_no_agents_md() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("RULES.md"), "rules text").unwrap();
        std::fs::write(root.join("CLAUDE.md"), "Read `RULES.md`.\n").unwrap();
        assert!(standards_read(root).ends_with("## RULES.md\n\nrules text\n\n"));
    }

    #[test]
    fn a_pointer_out_of_the_repository_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(dir.path().join("secret.md"), "secret").unwrap();
        let outside = dir.path().join("secret.md");
        std::fs::write(
            root.join("AGENTS.md"),
            format!("`../secret.md` `{}`\n", outside.display()),
        )
        .unwrap();
        assert!(!standards_read(&root).contains("secret"));
    }

    #[test]
    fn a_file_named_twice_is_read_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("RULES.md"), "rules text").unwrap();
        std::fs::write(root.join("AGENTS.md"), "`RULES.md` and again `RULES.md`\n").unwrap();
        assert_eq!(standards_read(root).matches("rules text").count(), 1);
    }

    fn found(text: &str) -> String {
        text.to_string()
    }

    #[test]
    fn the_kept_review_has_a_section_per_session_and_ends_in_the_verdict() {
        let a = (&GROUPS[0], found("all good\nVERDICT: PASS\n"));
        let b = (&GROUPS[1], found("bad\nVERDICT: FAIL\n"));
        assert_eq!(
            merge(&[a.clone(), b.clone()], false),
            "# Review session: Behavior\n\nall good\nVERDICT: PASS\n\n\
             # Review session: Requirements and tests\n\nbad\nVERDICT: FAIL\n\nVERDICT: FAIL\n"
        );
        assert_eq!(
            merge(&[a], true),
            "# Review session: Behavior\n\nall good\nVERDICT: PASS\n\nVERDICT: PASS\n"
        );
    }

    #[test]
    fn a_session_is_shown_only_its_own_unmet_findings() {
        let text = merge(
            &[
                (&GROUPS[0], found("hole\nVERDICT: FAIL\n")),
                (&GROUPS[1], found("fine\nVERDICT: PASS\n")),
                (&GROUPS[2], found("hm\nVERDICT: INCONCLUSIVE\n")),
            ],
            false,
        );
        assert_eq!(
            earlier_findings(&text, &GROUPS[0]),
            Some("hole\nVERDICT: FAIL")
        );
        assert_eq!(earlier_findings(&text, &GROUPS[1]), None);
        assert_eq!(
            earlier_findings(&text, &GROUPS[2]),
            Some("hm\nVERDICT: INCONCLUSIVE")
        );
        assert_eq!(earlier_findings(&text, &EACH[0]), None);
        assert_eq!(
            earlier_findings("no sections\nVERDICT: FAIL\n", &GROUPS[0]),
            None
        );
    }

    #[test]
    fn a_finding_with_a_fix_level_is_passed_on_whole() {
        let finding = "src/a.rs:3 a path built from a string\nFix level: code\nDurable fix: a `RepoPath` type\nVERDICT: FAIL\n";
        let text = merge(&[(&GROUPS[0], found(finding))], false);
        assert_eq!(
            earlier_findings(&text, &GROUPS[0]),
            Some(finding.trim_end())
        );
    }

    #[test]
    fn the_last_section_does_not_take_the_reviews_own_verdict() {
        let text = merge(
            &[
                (&GROUPS[0], found("hole\nVERDICT: FAIL\n")),
                (&GROUPS[1], found("fine\nVERDICT: PASS\n")),
            ],
            false,
        );
        assert_eq!(earlier_findings(&text, &GROUPS[1]), None);
    }

    #[test]
    fn any_session_that_is_not_a_pass_fails_the_review_and_one_without_a_verdict_leaves_none() {
        use Verdict::*;
        assert_eq!(verdicts_merge(&[Some(Pass), Some(Pass)]), Some(Pass));
        assert_eq!(verdicts_merge(&[Some(Pass), Some(Fail)]), Some(Fail));
        assert_eq!(
            verdicts_merge(&[Some(Inconclusive), Some(Pass)]),
            Some(Fail)
        );
        assert_eq!(verdicts_merge(&[Some(Fail), Some(Error)]), Some(Error));
        assert_eq!(verdicts_merge(&[Some(Error), Some(Fail)]), Some(Error));
        assert_eq!(verdicts_merge(&[Some(Fail), None]), None);
        assert_eq!(verdicts_merge(&[None]), None);
    }
}
