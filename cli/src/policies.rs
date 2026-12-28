//! A project's policies: its rules on a subject such as privacy, one short page each, which says who
//! owns it and which stages work to it. A stage's skill tells its session to read the pages that
//! name it, so any session does. The sessions of `review` are handed the pages as they were
//! before the unit's change, so a unit cannot loosen a rule that judges it.

use std::path::Path;

use anyhow::{bail, Context, Result};

use crate::commands::init;
use crate::skill;
use crate::vcs::Vcs;

/// Where the pages are, from the repository root. A project with no policy has no such directory.
pub const DIR: &str = "docs/policies";

/// What starts the paragraph of a plan that says which pages it applied.
pub const APPLIED: &str = "**Policies";

const OWNER: &str = "**Owner**:";
const STAGES: &str = "**Stages**:";
/// What follows a rule that must always hold: the check or hook that enforces it, or that none does.
const ALWAYS: &str = "**Always**:";
/// A stage there is no more. The review does its work, and so works to a page that names only this one.
const RETIRED_STAGE: &str = "verify";

#[derive(Debug, PartialEq, Eq)]
pub struct Page {
    /// From the repository root.
    pub path: String,
    pub text: String,
}

impl Page {
    /// What the page's line that starts with `label` says. `None` without such a line.
    fn field(&self, label: &str) -> Option<&str> {
        self.text
            .lines()
            .find_map(|line| line.trim().strip_prefix(label))
            .map(str::trim)
    }

    /// The stages the page names, as it writes them.
    fn stages(&self) -> Vec<&str> {
        let said = self.field(STAGES).unwrap_or_default();
        said.split(',')
            .map(str::trim)
            .filter(|stage| !stage.is_empty())
            .collect()
    }

    fn names(&self, stage: &str) -> bool {
        self.stages().iter().any(|s| s.eq_ignore_ascii_case(stage))
    }

    /// What keeps a stage from working to the page.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.field(OWNER).is_none_or(str::is_empty) {
            problems.push(format!("no line `{OWNER} <who decides what it says>`"));
        }
        let known: Vec<&str> = skill::stages().collect();
        let named = self.stages();
        if named.is_empty() {
            problems.push(format!(
                "no line `{STAGES} <stages, with commas>`, of {}",
                known.join(", ")
            ));
        }
        if self.names(RETIRED_STAGE) {
            problems.push(if self.names("review") {
                format!(
                    "`{RETIRED_STAGE}` is no stage any more; delete it, for `review` does its work"
                )
            } else {
                format!(
                    "`{RETIRED_STAGE}` is no stage any more; write `review`, which does its work"
                )
            });
        }
        let unknown = named.iter().filter(|named| {
            !named.eq_ignore_ascii_case(RETIRED_STAGE)
                && !known.iter().any(|stage| named.eq_ignore_ascii_case(stage))
        });
        problems.extend(unknown.map(|stage| {
            format!(
                "`{stage}` is not a stage; the stages are {}",
                known.join(", ")
            )
        }));
        let is_rule = |line: &str| {
            !line.is_empty() && ![OWNER, STAGES, "#"].iter().any(|s| line.starts_with(s))
        };
        if !self.text.lines().map(str::trim).any(is_rule) {
            problems.push("no rule".to_string());
        }
        for (index, line) in self.text.lines().enumerate() {
            let number = index + 1;
            if init::PLACEHOLDERS.iter().any(|asks| line.contains(asks)) {
                problems.push(format!("text to replace is left on line {number}"));
            }
            // What enforces the rule may stand on the next line of the same paragraph.
            let goes_on = self
                .text
                .lines()
                .nth(number)
                .map(str::trim)
                .is_some_and(|next| {
                    !next.is_empty()
                        && !["- ", "* ", "#"].iter().any(|s| next.starts_with(s))
                        && !next.trim_start_matches(char::is_numeric).starts_with(". ")
                });
            if line.trim().ends_with(ALWAYS) && !goes_on {
                problems.push(format!(
                    "line {number} does not say what enforces its rule, or that nothing does yet"
                ));
            }
        }
        problems
    }
}

/// The policy `text` holds at `path`, or `None` for a file that is none: one that is not markdown, or
/// a `README.md` that names no owner and no stages, which is about the directory.
fn page(path: String, text: String) -> Option<Page> {
    let is_readme = path
        .rsplit('/')
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("README.md"));
    let is_markdown = path.ends_with(".md");
    let page = Page { path, text };
    let is_policy = [OWNER, STAGES].iter().any(|l| page.field(l).is_some());
    (is_markdown && (is_policy || !is_readme)).then_some(page)
}

/// The pages in the checkout at `root`, by path.
pub fn read(root: &Path) -> Result<Vec<Page>> {
    match root.join(DIR).symlink_metadata() {
        // A commit holds only where a link leads, so `review` would be given no page.
        Ok(about) if !about.is_dir() => {
            bail!("{DIR} is a link or a file; make it a directory that holds the pages")
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("cannot read {DIR}")),
    }
    let entries =
        std::fs::read_dir(root.join(DIR)).with_context(|| format!("cannot read {DIR}"))?;
    let mut pages = Vec::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("cannot read {DIR}"))?;
        let path = format!("{DIR}/{}", entry.file_name().to_string_lossy());
        // Nothing would hand these to a session, and nobody would notice.
        if !entry.file_type()?.is_file() {
            bail!("{path} is a directory or a link; a policy is one plain file in {DIR}/");
        }
        let text = std::fs::read(entry.path()).with_context(|| format!("cannot read {path}"))?;
        pages.extend(page(path, String::from_utf8_lossy(&text).into_owned()));
    }
    pages.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(pages)
}

/// The pages at `commit`, which the workspace at `dir` can read, by path.
pub fn read_at(vcs: &dyn Vcs, dir: &Path, commit: &str) -> Result<Vec<Page>> {
    let mut pages = Vec::new();
    for path in vcs.workspace_files_in(dir, commit, DIR)? {
        let text = vcs.workspace_file_read(dir, commit, &path)?;
        pages.extend(text.and_then(|text| page(path, text)));
    }
    Ok(pages)
}

/// The part of a session's instructions that holds those of `pages` that name `stage`. With none it
/// says so, so the session does not take a page the change adds for one.
pub fn section(pages: &[Page], stage: &str) -> String {
    let naming: Vec<String> = pages
        .iter()
        .filter(|page| page.names(stage) || (stage == "review" && page.names(RETIRED_STAGE)))
        .map(|page| format!("## {}\n\n{}", page.path, page.text.trim_end()))
        .collect();
    let text = match naming.is_empty() {
        true => "The repository has none for this stage.".to_string(),
        false => naming.join("\n\n"),
    };
    format!("# The policies\n\n{text}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILLED: &str = "# Privacy\n\n**Owner**: the maintainer\n\n**Stages**: spec, review\n\n- No personal data in logs. **Always**: nothing enforces it yet.\n";

    fn privacy(text: &str) -> Page {
        Page {
            path: "docs/policies/privacy.md".to_string(),
            text: text.to_string(),
        }
    }

    #[test]
    fn a_page_goes_only_to_the_stages_it_names() {
        let pages = [privacy(FILLED)];
        assert_eq!(
            section(&pages, "review"),
            format!(
                "# The policies\n\n## docs/policies/privacy.md\n\n{}",
                FILLED.trim_end()
            )
        );
        let none = "# The policies\n\nThe repository has none for this stage.";
        assert_eq!(section(&pages, "build"), none);
        assert_eq!(section(&[], "review"), none);
    }

    #[test]
    fn a_page_that_names_only_the_stage_the_review_took_over_goes_to_the_review() {
        let page = privacy(&FILLED.replace("spec, review", "verify"));
        assert!(section(&[page], "review").contains("No personal data in logs."));
    }

    #[test]
    fn a_stage_is_named_in_any_case() {
        let page = privacy(&FILLED.replace("spec, review", "Spec, Review"));
        assert_eq!(page.problems(), Vec::<String>::new());
        assert!(section(&[page], "review").contains("No personal data in logs."));
    }

    #[test]
    fn what_enforces_a_rule_may_be_on_the_next_line_but_not_in_the_next_rule() {
        let wrapped = |next: &str| {
            privacy(&FILLED.replace("nothing enforces it yet.", &format!("\n{next}"))).problems()
        };
        assert_eq!(wrapped("  `scripts/logs.sh`."), Vec::<String>::new());
        assert_eq!(wrapped("- Another rule.").len(), 1);
        assert_eq!(wrapped("2. Another rule.").len(), 1);
    }

    #[test]
    fn a_readme_is_a_page_only_when_it_names_an_owner_or_stages() {
        let file = |name: &str, text: &str| page(format!("{DIR}/{name}"), text.to_string());
        assert_eq!(file("README.md", "# What is here\n"), None);
        assert_eq!(file("notes.txt", FILLED), None);
        assert!(file("README.md", FILLED).is_some());
        assert!(file("README.md", "**Owner**: me\n").is_some());
        assert!(file("privacy.md", "# What is here\n").is_some());
    }

    #[test]
    fn a_filled_in_page_has_no_problem_and_each_gap_is_named() {
        assert_eq!(privacy(FILLED).problems(), Vec::<String>::new());
        assert_eq!(
            privacy(&FILLED.replace('\n', "\r\n")).problems(),
            Vec::<String>::new()
        );
        for (from, to, problem) in [
            ("the maintainer", "", "no line `**Owner**: "),
            ("**Owner**: the maintainer", "", "no line `**Owner**: "),
            ("spec, review", " , ", "no line `**Stages**: "),
            ("spec, review", "spec, reveiw", "`reveiw` is not a stage; "),
            (
                "- No personal data in logs. **Always**: nothing enforces it yet.",
                "",
                "no rule",
            ),
            (
                "the maintainer",
                "Replace this with the person who decides.",
                "text to replace is left on line 3",
            ),
            (
                "No personal data in logs.",
                "Replace this with a rule.",
                "text to replace is left on line 7",
            ),
            (
                "nothing enforces it yet.",
                "",
                "line 7 does not say what enforces its rule",
            ),
        ] {
            let problems = privacy(&FILLED.replace(from, to)).problems();
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(problems[0].starts_with(problem), "{problems:?}");
        }
    }

    #[test]
    fn the_skill_of_each_stage_says_which_pages_it_reads() {
        for stage in skill::stages() {
            let text = skill::load(&format!("ns-sdlc-{stage}")).unwrap();
            assert!(text.contains(&format!("`{DIR}/`")), "{stage}");
            let names = format!("**Stages** line names `{stage}`");
            assert!(text.contains(&names), "{stage}");
        }
    }

    /// The change under review may have deleted the pages, or loosened them.
    #[test]
    fn the_review_takes_the_pages_from_the_commit_the_change_started_from() {
        let text = skill::load(skill::REVIEW).unwrap();
        for needed in [
            "the commit the change started from",
            "When `<base>` has `docs/policies/`",
            "`# The policies`",
            "`git ls-tree --full-tree --name-only <base> docs/policies/`",
            "`git show <base>:",
            "a commit message does not count",
        ] {
            assert!(text.contains(needed), "{needed}");
        }
        assert!(!text.contains("the repository has `docs/policies/`"));
    }

    /// The page the setup skill has a session write is one `ns doctor` fails until it is filled in,
    /// for no other reason.
    #[test]
    fn the_page_of_the_setup_skill_lacks_only_its_answers() {
        let skill = skill::load(skill::SETUP).unwrap();
        let (_, rest) = skill.split_once("```markdown\n").unwrap();
        let (template, _) = rest.split_once("```").unwrap();
        let problems = privacy(template).problems();
        assert!(!problems.is_empty());
        for problem in &problems {
            assert!(problem.starts_with("text to replace is left"), "{problem}");
        }
    }
}
