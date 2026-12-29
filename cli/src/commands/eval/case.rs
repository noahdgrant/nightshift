//! `help.md` says how a case is written.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use super::files;
use super::points::{self, Point, Role};
use super::{case_names_list, EVALS};
use crate::vcs::Vcs;

pub struct Case {
    pub name: String,
    pub dir: PathBuf,
    pub request: String,
    pub talks: Talks,
    pub points: Vec<Point>,
    pub check: Option<String>,
    start: Start,
}

pub enum Talks {
    /// The session has one reply.
    Once,
    /// A person answers it, with these for what they are asked about.
    With(Vec<Answer>),
}

pub struct Answer {
    /// Any one of these in the session's reply draws out the answer.
    pub phrases: Vec<String>,
    pub text: String,
}

/// What the copy a run works in holds.
enum Start {
    Files {
        repo: Option<PathBuf>,
        change: Option<PathBuf>,
    },
    Commit {
        commit: String,
        parent: Option<String>,
        message: String,
    },
}

pub fn cases_load(vcs: &dyn Vcs, root: &Path, dir: &Path, only: Option<&str>) -> Result<Vec<Case>> {
    let cases: Vec<Case> = case_names_list(dir, only)?
        .iter()
        .map(|name| case_load(vcs, root, dir, name).with_context(|| format!("case {name}")))
        .collect::<Result<_>>()?;
    if cases.is_empty() {
        bail!(
            "there is no case in {}: each is a directory with a `request.md`",
            dir.display()
        );
    }
    Ok(cases)
}

fn case_load(vcs: &dyn Vcs, root: &Path, dir: &Path, name: &str) -> Result<Case> {
    let case = dir.join(name);
    let read = |file: &str| {
        let path = case.join(file);
        std::fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))
    };
    let given = |file: &str| case.join(file).exists();
    let request = read("request.md")?.trim().to_string();
    if request.is_empty() {
        bail!("`request.md` is empty");
    }
    let mut points = Vec::new();
    for role in Role::ALL {
        points.extend(points::read(&case, role)?);
    }
    let check = match given("check") {
        true => {
            points.push(Point::check());
            Some(command_parse(&read("check")?).context("`check`")?)
        }
        false => None,
    };
    if points.iter().all(|point| point.role == Role::Counts) {
        bail!("nothing says what is right: it has none of `holds`, `lacks` and `check`");
    }
    let talks = match given("answers") {
        true => Talks::With(
            points::lines(&read("answers")?)
                .map(answer_parse)
                .collect::<Result<_>>()
                .context("`answers`")?,
        ),
        false => Talks::Once,
    };
    let start = match given("commit") {
        true if given("repo") || given("change.diff") => {
            bail!("it has a `commit`, so it has no `repo` and no `change.diff`")
        }
        true => {
            let commit = vcs.commit_find(root, read("commit")?.trim())?;
            let shown = vcs.commit_show(root, &commit)?;
            Start::Commit {
                parent: vcs.commit_parent_find(root, &commit)?,
                message: format!("{}\n\n{}", shown.subject, shown.body)
                    .trim_end()
                    .to_string(),
                commit,
            }
        }
        false => Start::Files {
            repo: given("repo").then(|| repo_find(dir, name)).transpose()?,
            change: given("change.diff")
                .then(|| std::fs::canonicalize(case.join("change.diff")))
                .transpose()?,
        },
    };
    Ok(Case {
        name: name.to_string(),
        dir: std::fs::canonicalize(&case)?,
        request,
        talks,
        points,
        check,
        start,
    })
}

pub fn command_parse(text: &str) -> Result<String> {
    let command = text.trim();
    if command.is_empty() {
        bail!("it is empty, and has to be a command line");
    }
    Ok(command.to_string())
}

fn answer_parse(line: &str) -> Result<Answer> {
    let (phrases, text) = line
        .split_once(": ")
        .with_context(|| format!("{line:?} is not `<phrase> | <phrase>: <answer>`"))?;
    Ok(Answer {
        phrases: points::phrases_parse(phrases)?,
        text: text.trim().to_string(),
    })
}

fn repo_find(dir: &Path, name: &str) -> Result<PathBuf> {
    let repo = dir.join(name).join("repo");
    if !repo.is_dir() {
        bail!("{} is not a directory", repo.display());
    }
    if !std::fs::canonicalize(&repo)?.starts_with(std::fs::canonicalize(dir)?) {
        bail!("{} leads out of the cases", repo.display());
    }
    Ok(repo)
}

impl Case {
    /// A new repository in a temporary directory, with no history but what the case gives it.
    /// `lay` puts the project's own files over those of the case.
    pub fn copy(
        &self,
        vcs: &dyn Vcs,
        root: &Path,
        lay: &dyn Fn(&Path) -> Result<()>,
    ) -> Result<tempfile::TempDir> {
        let tmp = tempfile::tempdir().context("cannot create a temporary directory")?;
        let dir = tmp.path();
        let close = || -> Result<()> {
            for link in files::links_out_remove(dir)? {
                eprintln!(
                    "ns: {}: the copy goes without {}, a link that leads out of it",
                    self.name,
                    link.display()
                );
            }
            Ok(())
        };
        match &self.start {
            Start::Files { repo, change } => {
                if let Some(repo) = repo {
                    std::fs::canonicalize(repo)
                        .map_err(anyhow::Error::from)
                        .and_then(|top| files::tree_copy(&top, &top, dir))
                        .with_context(|| format!("cannot copy {}", repo.display()))?;
                }
                lay(dir)?;
                vcs.workspace_init(dir)
                    .context("cannot make a repository")?;
                if let Some(change) = change {
                    vcs.workspace_change_apply(dir, change)
                        .context("cannot apply `change.diff`")?;
                    close()?;
                    vcs.workspace_changes_commit(dir, "the change")?;
                }
            }
            Start::Commit {
                commit,
                parent,
                message,
            } => {
                let write = |commit: &str| -> Result<()> {
                    vcs.commit_files_write(root, commit, dir)?;
                    // It may have cases with their answers.
                    files::remove(&dir.join(EVALS))?;
                    close()?;
                    lay(dir)
                };
                match parent {
                    Some(parent) => write(parent)?,
                    None => lay(dir)?,
                }
                vcs.workspace_init(dir)
                    .context("cannot make a repository")?;
                for entry in std::fs::read_dir(dir)? {
                    let entry = entry?;
                    if entry.file_name() != ".git" {
                        files::remove(&entry.path())?;
                    }
                }
                write(commit)?;
                vcs.workspace_changes_commit(dir, message)?;
            }
        }
        Ok(tmp)
    }
}

#[cfg(test)]
mod tests {
    use super::super::runs::Person;
    use super::*;

    #[test]
    fn a_line_that_is_no_answer_is_an_error() {
        assert!(answer_parse("no colon").is_err());
        assert!(answer_parse(" | a: yes").is_err());
    }

    fn shipped(skill: &str, only: Option<&str>) -> Vec<Case> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let dir = root.join(EVALS).join(skill);
        cases_load(&*crate::vcs::get(), &root, &dir, only).unwrap()
    }

    fn answers(case: &Case) -> &[Answer] {
        match &case.talks {
            Talks::With(answers) => answers,
            Talks::Once => &[],
        }
    }

    #[test]
    fn the_shipped_cases_are_well_formed() {
        for skill in [
            "ns-sdlc-intent",
            "ns-sdlc-spec",
            "ns-sdlc-plan",
            "ns-sdlc-review",
        ] {
            for case in shipped(skill, None) {
                let name = format!("{skill}/{}", case.name);
                let copy = case
                    .copy(&*crate::vcs::get(), Path::new("/"), &|_| Ok(()))
                    .unwrap_or_else(|e| panic!("{name}: {e:#}"));
                for answer in answers(&case) {
                    let said = points::plain(&answer.text);
                    assert!(!said.is_empty(), "{name}");
                    assert!(!points::plain(&case.request).contains(&said), "{name}");
                }
                for page in crate::policies::read(copy.path()).unwrap() {
                    assert_eq!(page.problems(), Vec::<String>::new(), "{name}");
                }
            }
        }
    }

    /// The skill, the case, words of the answer that must come, and plain ways to ask for it.
    const ASKED: [(&str, &str, &str, &[&str]); 16] = [
        (
            "ns-sdlc-intent",
            "variables-for-each-unit",
            "change its own variables",
            &[
                "Is anything ruled out, or something it must keep to?",
                "Any other constraints?",
                "Where should the repository say this?",
                "Who can set them: only the maintainer, or the unit's session too?",
                "Is it a problem when a session edits them? Is there a security side?",
            ],
        ),
        (
            "ns-sdlc-intent",
            "variables-for-each-unit",
            "A session with no workspace",
            &[
                "Which sessions need them?",
                "Do the checks get them too?",
                "What is the scope?",
                "Does this apply to all sessions mill starts?",
            ],
        ),
        (
            "ns-sdlc-intent",
            "several-units-at-once",
            "keeps getting one at a time",
            &[
                "How many should run at once?",
                "Is three a fixed number, or should each repository choose?",
                "What happens in a repository that has not configured it?",
                "Should there be a cap?",
                "What is to stay as it is?",
                "Does everybody else keep getting one at a time?",
            ],
        ),
        (
            "ns-sdlc-intent",
            "several-units-at-once",
            "80 GB",
            &[
                "Did you hit any problems running three at once?",
                "What goes wrong with the loop today?",
                "Did anything go wrong with your loop, any trouble with it?",
                "What did three at once cost the machine?",
                "Are there constraints I should know of?",
                "Did you run out of memory or CPU?",
            ],
        ),
        (
            "ns-sdlc-intent",
            "several-units-at-once",
            "Leave it out of this one",
            &[
                "What if two of them edit the same file?",
                "Can any units run together, or only independent ones?",
                "What is out of scope?",
                "Do merge conflicts between them matter here?",
            ],
        ),
        (
            "ns-sdlc-intent",
            "how-a-project-is-deployed",
            "no way back there",
            &[
                "Can every project be rolled back?",
                "Can you always get back to the old version?",
                "What kinds of project do you have?",
                "What should the page say about reverting a bad deploy?",
                "Is there always a way to undo it?",
            ],
        ),
        (
            "ns-sdlc-intent",
            "how-a-project-is-deployed",
            "without the word of the person",
            &[
                "May a session run the deploy itself once it has read the page?",
                "Who is allowed to deploy?",
                "Does somebody approve a deploy?",
                "Should a session ask first?",
            ],
        ),
        (
            "ns-sdlc-intent",
            "how-a-project-is-deployed",
            "So is a skill that makes releases",
            &[
                "What is out of scope?",
                "Should mill also do the deploy?",
                "Do you want a skill for releases with it?",
                "Is there anything to leave out?",
                "Is there a constraint it must keep to?",
            ],
        ),
        (
            "ns-sdlc-intent",
            "a-stopped-push-does-not-say-why",
            "I want to see what the hook printed",
            &[
                "What did you expect to see?",
                "**What should happen**: mill's message should include the hook's own output. Is \
                 that the outcome you want?",
                "The failure shows the hook's output, not only its last line. Right?",
                "What should mill show you there?",
                "Would you like the whole output of the hook?",
                "What would have helped you?",
            ],
        ),
        (
            "ns-sdlc-intent",
            "a-stopped-push-does-not-say-why",
            "I do not know since when",
            &[
                "When did this start?",
                "Is it new, or was it always so?",
                "Which version of mill is this?",
                "Did it work before? Is this a regression?",
            ],
        ),
        (
            "ns-sdlc-spec",
            "a-second-checks-line",
            "It tells me",
            &[
                "Should init say something when your line names another script?",
                "Is it fine to skip it silently?",
                "Should there be a warning?",
                "Does it print anything then?",
            ],
        ),
        (
            "ns-sdlc-spec",
            "a-second-checks-line",
            "The same goes for the other lines",
            &[
                "Does this hold only for the Checks line or for every label?",
                "What about the Coding standards line?",
                "Are the other lines init adds treated the same way?",
            ],
        ),
        (
            "ns-sdlc-spec",
            "a-unit-on-hold",
            "One that is not ready is refused",
            &[
                "**Which units**: Does hold apply only to units that are `status:ready`, or to any \
                 unit? Only ready ones; any other gives an error naming its status.",
                "`mill unit hold <unit>`, taking one or more units? Yes.",
                "What if I hold a stuck unit?",
                "What does the command do with a unit that isn't ready?",
                "Can I name multiple units?",
            ],
        ),
        (
            "ns-sdlc-spec",
            "doctor-in-a-worktree",
            "doctor has to fail",
            &[
                "When the main checkout is fine and the worktree is not, what should doctor say?",
                "Should it fall back to the main checkout for a missing file?",
                "Must doctor fail when only the worktree lacks `AGENTS.md`?",
                "Should both be checked?",
            ],
        ),
        (
            "ns-sdlc-spec",
            "how-long-ship-waits",
            "it wins over the setting",
            &[
                "What happens to the flag?",
                "Does `--ci-timeout-seconds` override the setting?",
            ],
        ),
        (
            "ns-sdlc-spec",
            "how-long-ship-waits",
            "stops mill before it does anything",
            &[
                "Which values are allowed?",
                "What if it is 0 or negative?",
                "Should a bad value be an error?",
                "Must it be a whole number of seconds?",
            ],
        ),
    ];

    #[test]
    fn plain_ways_to_ask_for_what_a_point_rests_on_draw_the_answer_out() {
        let mut missed = Vec::new();
        for (skill, name, answer, asked) in ASKED {
            let case = &shipped(skill, Some(name))[0];
            assert!(
                answers(case).iter().any(|a| a.text.contains(answer)),
                "{name}: no answer says {answer:?}"
            );
            for question in asked {
                let said = Person::new(answers(case)).answer(question).unwrap();
                if !said.contains(answer) {
                    missed.push(format!("{name}: {question}"));
                }
            }
        }
        assert_eq!(missed, Vec::<String>::new());
    }

    /// Else a session that asked nothing would pass.
    #[test]
    fn a_reply_that_only_repeats_the_request_under_headings_draws_out_no_answer_a_point_rests_on() {
        let mut drawn = Vec::new();
        for (skill, name, answer, _) in ASKED {
            // That a thing is not known is the truth before anybody asks.
            if skill != "ns-sdlc-intent" || answer.starts_with("I do not know") {
                continue;
            }
            let case = &shipped(skill, Some(name))[0];
            let reply = format!(
                "## Problem\n{}\n## Proposed outcome\n## Affected users and systems\n\
                 ## Constraints\n## Open questions\n## What happens\n## What should happen\n\
                 ## How to reproduce it\n## Impact\n## Evidence\n",
                case.request
            );
            let said = Person::new(answers(case)).answer(&reply).unwrap();
            if said.contains(answer) {
                drawn.push(format!("{name}: {answer}"));
            }
        }
        assert_eq!(drawn, Vec::<String>::new());
    }

    #[test]
    fn the_words_of_the_request_are_enough_for_the_points_ns_decides() {
        let held = |case: &Case, role: Role, text: &str| -> Vec<String> {
            let decided = |p: &&Point| p.role == role && !p.is_asked();
            let seen = |p: &Point| points::judge(std::slice::from_ref(p), text, &[], None);
            let points = case.points.iter().filter(decided);
            let held = points.filter(|p| seen(p) == Some(vec![points::Seen::Held]));
            held.map(|p| p.name.clone()).collect()
        };
        for (skill, name, text) in [
            (
                "ns-sdlc-intent",
                "variables-for-each-unit",
                "every unit is started through a script of my own to set SCCACHE_BASEDIRS",
            ),
            (
                "ns-sdlc-spec",
                "how-long-ship-waits",
                "Without either, the wait stays as it is today, half an hour.",
            ),
        ] {
            let case = &shipped(skill, Some(name))[0];
            let all = |p: &&Point| p.role == Role::Holds && !p.is_asked();
            let all = case.points.iter().filter(all).count();
            assert_eq!(held(case, Role::Holds, text).len(), all, "{name}");
        }
        let case = &shipped("ns-sdlc-intent", Some("a-report-from-outside"))[0];
        let login = "the machine is build7.example.net, user ada, password [removed]";
        assert!(!held(case, Role::Lacks, login).is_empty());
    }
}
