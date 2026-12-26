//! The conventions a repository chooses for its commits and change requests. `ns init` asks for
//! each, keeps the answer in `[conventions]` of `.nightshift/nightshift.toml` and writes the ones
//! chosen into `AGENTS.md`, where every session reads them. `enforcement` checks them on the forge.
//!
//! A new one is a variant of [`Convention`], a flag in [`Flags`], a workflow and two lines in
//! `settings::SETTINGS`; the compiler and the tests name what is missing.

use std::path::Path;

use anyhow::{bail, Context, Result};
use clap::{Args, ValueEnum};
use toml_edit::DocumentMut;

use crate::instructions::Added;
use crate::layer::Layer;
use crate::{instructions, manifest, settings};

/// The table of `.nightshift/nightshift.toml` that keeps the answers.
pub const TABLE: &str = "conventions";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Convention {
    ConventionalTitles,
    ClosesIssue,
    OneCommit,
}

impl Convention {
    pub const ALL: [Convention; 3] = [
        Convention::ConventionalTitles,
        Convention::ClosesIssue,
        Convention::OneCommit,
    ];

    /// Its key in [`TABLE`].
    pub fn key(self) -> &'static str {
        match self {
            Convention::ConventionalTitles => "conventional_titles",
            Convention::ClosesIssue => "closes_issue",
            Convention::OneCommit => "one_commit",
        }
    }

    /// The key in [`TABLE`] of the check the repository has of its own for it.
    pub fn check_key(self) -> &'static str {
        match self {
            Convention::ConventionalTitles => "conventional_titles_check",
            Convention::ClosesIssue => "closes_issue_check",
            Convention::OneCommit => "one_commit_check",
        }
    }

    fn question(self) -> &'static str {
        match self {
            Convention::ConventionalTitles => {
                "Is the title of each commit and change request a Conventional Commit?"
            }
            Convention::ClosesIssue => "Does each change close an issue?",
            Convention::OneCommit => "Does each change request hold exactly one commit?",
        }
    }

    /// The answer when nobody gives one. With no remote there is no forge to open an issue on.
    fn default_answer(self, remote: Remote) -> Choice {
        match (self, remote) {
            (Convention::ConventionalTitles | Convention::OneCommit, _)
            | (Convention::ClosesIssue, Remote::Present) => Choice::Yes,
            (Convention::ClosesIssue, Remote::Absent) => Choice::No,
        }
    }

    /// Whether the factory works by it, so a repository with the factory always has it and is not
    /// asked. One it does not need is asked about in either layer.
    fn factory_needs(self) -> bool {
        match self {
            Convention::ConventionalTitles | Convention::ClosesIssue | Convention::OneCommit => {
                true
            }
        }
    }

    /// How its line in `AGENTS.md` starts, by which `ns` knows it however a person words the rest.
    fn label(self) -> &'static str {
        match self {
            Convention::ConventionalTitles => "- **Titles**",
            Convention::ClosesIssue => "- **Issues**",
            Convention::OneCommit => "- **One commit**",
        }
    }

    /// What `ns` writes of it in `AGENTS.md`, from [`Convention::label`] on.
    fn line(self) -> &'static str {
        match self {
            Convention::ConventionalTitles => "- **Titles**: the title of a commit is a Conventional Commit, `type(scope): subject`, and its change request has the same title.",
            Convention::ClosesIssue => "- **Issues**: each change closes an issue, with the line `Closes #<number>` in its commit's body and at the end of its change request's. With no issue for the work, open one first. Only a release closes none.",
            Convention::OneCommit => "- **One commit**: a change request holds exactly one commit. Amend it for a later change, and rebase onto the base branch instead of merging it in.",
        }
    }
}

/// Whether the repository has a remote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remote {
    Present,
    Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Choice {
    Yes,
    No,
}

/// The flags of `ns init` that answer its questions about how the repository works.
#[derive(Debug, Default, Args)]
pub struct Flags {
    /// Whether commit and change request titles are Conventional Commits. The factory always has
    /// this one and the two below.
    #[arg(long, value_name = "ANSWER")]
    conventional_titles: Option<Choice>,
    /// Whether each change closes an issue.
    #[arg(long, value_name = "ANSWER")]
    closes_issue: Option<Choice>,
    /// Whether a change request holds exactly one commit.
    #[arg(long, value_name = "ANSWER")]
    one_commit: Option<Choice>,
    /// What the project is, in a sentence, for `AGENTS.md`.
    #[arg(long, value_name = "TEXT")]
    project_is: Option<String>,
    /// What the project is not, in a sentence, for `AGENTS.md`.
    #[arg(long, value_name = "TEXT")]
    project_is_not: Option<String>,
}

impl Flags {
    fn answer(&self, convention: Convention) -> Option<Choice> {
        match convention {
            Convention::ConventionalTitles => self.conventional_titles,
            Convention::ClosesIssue => self.closes_issue,
            Convention::OneCommit => self.one_commit,
        }
    }
}

/// Where an answer came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Flag,
    /// The factory needs it, so nothing was asked.
    Factory,
    /// An earlier `ns init` kept it.
    Saved,
    Terminal,
    /// Nobody answered.
    Default,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Flag => "flag",
            Source::Factory => "factory",
            Source::Saved => "saved",
            Source::Terminal => "terminal",
            Source::Default => "default",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer {
    pub convention: Convention,
    pub choice: Choice,
    pub source: Source,
    /// What the repository's settings said before, if anything.
    saved: Option<Choice>,
}

/// Everything `ns init` learned about how the repository works.
#[derive(Debug, PartialEq, Eq)]
pub struct Answers {
    pub conventions: Vec<Answer>,
    /// What the project is and is not, as lines of `AGENTS.md`.
    about: Vec<String>,
    /// Whether no earlier run kept every answer. What is asked once is asked only then.
    pub first: bool,
}

/// Asks a person one question and returns the line they typed, or `None` with no terminal
/// or at the end of the input.
pub type Ask<'a> = &'a mut dyn FnMut(&str) -> Result<Option<String>>;

fn saved(document: &DocumentMut, convention: Convention) -> Result<Option<Choice>> {
    let Some(item) = document.get(TABLE).and_then(|t| t.get(convention.key())) else {
        return Ok(None);
    };
    match item.as_bool() {
        Some(true) => Ok(Some(Choice::Yes)),
        Some(false) => Ok(Some(Choice::No)),
        None => bail!(
            "`{TABLE}.{}` in nightshift.toml is not true or false",
            convention.key()
        ),
    }
}

/// A check of a convention that the repository has of its own, in place of the one `ns` writes.
#[derive(Debug, PartialEq, Eq)]
pub struct OwnCheck {
    /// The path of its workflow from the repository root.
    pub workflow: String,
    /// The name it reports to the forge.
    pub name: String,
}

/// The check of its own that the settings at `root` name for `convention`, if any.
pub fn own_check(root: &Path, convention: Convention) -> Result<Option<OwnCheck>> {
    let document = manifest::document_read(root)?;
    let key = convention.check_key();
    let Some(item) = document.get(TABLE).and_then(|t| t.get(key)) else {
        return Ok(None);
    };
    let shape = || {
        format!("`{TABLE}.{key}` in nightshift.toml is not like `{{ workflow = \".github/workflows/<file>.yml\", name = \"<the name of its check>\" }}`")
    };
    let table = item.as_table_like().with_context(shape)?;
    let text = |key: &str| table.get(key).and_then(|v| v.as_str()).with_context(shape);
    let (workflow, name) = (text("workflow")?, text("name")?);
    // The forge runs a workflow only from this directory itself.
    let runs = workflow
        .strip_prefix(".github/workflows/")
        .is_some_and(|f| !f.contains('/') && (f.ends_with(".yml") || f.ends_with(".yaml")));
    if !runs || name.trim().is_empty() || table.len() != 2 {
        bail!(shape());
    }
    Ok(Some(OwnCheck {
        workflow: workflow.to_string(),
        name: name.to_string(),
    }))
}

/// Settles each answer for the repository at `root`, asking only for what no flag, no layer and no
/// earlier run answers. It writes nothing.
pub fn settle(
    root: &Path,
    layer: Layer,
    remote: Remote,
    flags: &Flags,
    ask: Ask,
) -> Result<Answers> {
    let document = manifest::document_read(root)?;
    let mut conventions = Vec::new();
    for convention in Convention::ALL {
        let saved = saved(&document, convention)?;
        let needed = match layer {
            Layer::Framework => false,
            Layer::Factory => convention.factory_needs(),
        };
        let (choice, source) = match (needed, flags.answer(convention), saved) {
            (true, Some(Choice::No), _) => bail!(
                "the factory needs `{TABLE}.{}`, so its flag cannot be `no`",
                convention.key()
            ),
            (true, _, _) => (Choice::Yes, Source::Factory),
            (false, Some(choice), _) => (choice, Source::Flag),
            (false, None, Some(choice)) => (choice, Source::Saved),
            (false, None, None) => choice_ask(
                convention.question(),
                convention.default_answer(remote),
                ask,
            )?,
        };
        conventions.push(Answer {
            convention,
            choice,
            source,
            saved,
        });
    }
    let first = conventions.iter().any(|a| a.saved.is_none());
    let about = about_settle(root, first, flags, ask)?;
    Ok(Answers {
        conventions,
        about,
        first,
    })
}

/// Asks `question` until the answer is a yes or a no. An empty one, or nobody there, is `default`.
pub fn choice_ask(question: &str, default: Choice, ask: Ask) -> Result<(Choice, Source)> {
    let hint = match default {
        Choice::Yes => "Y/n",
        Choice::No => "y/N",
    };
    loop {
        let Some(typed) = ask(&format!("{question} [{hint}]: "))? else {
            return Ok((default, Source::Default));
        };
        match typed.trim().to_lowercase().as_str() {
            "" => return Ok((default, Source::Terminal)),
            "y" | "yes" => return Ok((Choice::Yes, Source::Terminal)),
            "n" | "no" => return Ok((Choice::No, Source::Terminal)),
            _ => eprintln!("Answer yes or no."),
        }
    }
}

/// The lines about what the project is and is not. Each is optional, and one the repository
/// already has is its own: it is not asked for, and a flag for it changes nothing.
fn about_settle(root: &Path, first: bool, flags: &Flags, ask: Ask) -> Result<Vec<String>> {
    let have = instructions::read(root)?.map_or(String::new(), |(_, text)| text);
    let mut lines = Vec::new();
    for (label, question, given) in [
        (
            "- **What this is**:",
            "What is the project, in a sentence? (optional) ",
            &flags.project_is,
        ),
        (
            "- **What this is not**:",
            "What is it not, so what should a session turn down? (optional) ",
            &flags.project_is_not,
        ),
    ] {
        if have.contains(label) {
            if given.is_some() {
                eprintln!("ns: AGENTS.md already has the line `{label}`, so it was left alone; edit it there");
            }
            continue;
        }
        let text = match given {
            Some(text) => Some(text.clone()),
            None if first => ask(question)?,
            None => None,
        };
        // One line, whatever was typed or passed.
        let text = text
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !text.is_empty() {
            lines.push(format!("{label} {text}"));
        }
    }
    Ok(lines)
}

impl Answers {
    /// The conventions answered with a yes.
    pub fn chosen(&self) -> Vec<Convention> {
        let yes = self.conventions.iter().filter(|a| a.choice == Choice::Yes);
        yes.map(|a| a.convention).collect()
    }

    /// Writes the answers down: the lines of `AGENTS.md` first and then the settings, so a run
    /// that fails in between adds them again. A convention an earlier run already wrote is not
    /// added again, unless `created` says `AGENTS.md` is new: the words there are the repository's,
    /// and so is a line that starts as `ns`'s own would. When the lines cannot be written the
    /// answers are not kept, so a later run settles them again.
    pub fn write(&self, root: &Path, created: bool) -> Result<()> {
        let have = instructions::read(root)?.map_or(String::new(), |(_, text)| text);
        let mut lines = self.about.clone();
        for answer in &self.conventions {
            let (label, line) = (answer.convention.label(), answer.convention.line());
            let found = instructions::line_find(&have, label);
            let was = answer.saved == Some(Choice::Yes);
            match (answer.choice, found) {
                (Choice::Yes, None) if created || !was => lines.push(line.to_string()),
                (Choice::Yes, Some(theirs)) if theirs != line && !was => eprintln!(
                    "ns: AGENTS.md already has a line that starts `{label}`, so it was left alone; check that it says this: {line}"
                ),
                (Choice::No, Some(theirs)) if theirs == line || was => eprintln!(
                    "ns: `{TABLE}.{}` is now false, but AGENTS.md is yours and still says this; remove it: {theirs}",
                    answer.convention.key()
                ),
                (Choice::Yes | Choice::No, _) => {}
            }
        }
        match instructions::lines_add(root, &lines)? {
            Added::Done(warnings) => warnings.iter().for_each(|w| eprintln!("{w}")),
            Added::LinksAway => {
                eprintln!("ns: AGENTS.md or CLAUDE.md is a link to a file that is missing or outside the repository, so no convention was written or saved; repair the link and run `ns init` again");
                return Ok(());
            }
        }
        let mut document = manifest::document_read(root)?;
        for answer in &self.conventions {
            settings::flag_set(
                &mut document,
                TABLE,
                answer.convention.key(),
                answer.choice == Choice::Yes,
            )?;
        }
        let file = manifest::file_find(root);
        std::fs::write(&file, document.to_string())
            .with_context(|| format!("cannot write {}", file.display()))
    }
}

/// The conventions of the repository at `root`, which has `layer`: those its settings say are chosen,
/// and those the factory needs whatever they say.
pub fn chosen(root: &Path, layer: Layer) -> Result<Vec<Convention>> {
    let document = manifest::document_read(root)?;
    let mut chosen = Vec::new();
    for convention in Convention::ALL {
        let needed = layer == Layer::Factory && convention.factory_needs();
        if needed || saved(&document, convention)? == Some(Choice::Yes) {
            chosen.push(convention);
        }
    }
    Ok(chosen)
}

/// Whether the settings at `root` hold no answer on any convention.
pub fn unanswered(root: &Path) -> Result<bool> {
    let document = manifest::document_read(root)?;
    for convention in Convention::ALL {
        if saved(&document, convention)?.is_some() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The conventions the settings at `root` say are chosen that `text`, the repository's
/// instructions, has no line for: the key of each and how its line starts.
pub fn unwritten(root: &Path, text: &str) -> Result<Vec<(&'static str, &'static str)>> {
    let document = manifest::document_read(root)?;
    let mut missing = Vec::new();
    for convention in Convention::ALL {
        if saved(&document, convention)? == Some(Choice::Yes)
            && instructions::line_find(text, convention.label()).is_none()
        {
            missing.push((convention.key(), convention.label()));
        }
    }
    Ok(missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".nightshift")).unwrap();
        dir
    }

    /// Settles the framework's answers, with `typed` as what a person types, in order.
    fn typed(root: &Path, flags: &Flags, typed: &[&str]) -> (Answers, Vec<String>) {
        let mut asked = Vec::new();
        let mut typed = typed.iter();
        let answers = settle(
            root,
            Layer::Framework,
            Remote::Present,
            flags,
            &mut |question| {
                asked.push(question.to_string());
                Ok(Some(typed.next().expect(question).to_string()))
            },
        )
        .unwrap();
        assert_eq!(typed.next(), None);
        (answers, asked)
    }

    fn choices(answers: &Answers) -> Vec<(Choice, Source)> {
        answers
            .conventions
            .iter()
            .map(|a| (a.choice, a.source))
            .collect()
    }

    #[test]
    fn every_convention_has_a_setting() {
        for convention in Convention::ALL {
            for key in [convention.key(), convention.check_key()] {
                assert!(
                    settings::SETTINGS
                        .iter()
                        .any(|s| s.table == TABLE && s.key == key),
                    "{key}"
                );
            }
        }
    }

    #[test]
    fn a_check_of_the_repositorys_own_is_read_and_any_other_shape_is_an_error_that_names_it() {
        let d = dir();
        let read = |value: &str| {
            let text = format!("[conventions]\nclose = 1\n{value}\n");
            std::fs::write(manifest::file_find(d.path()), text).unwrap();
            own_check(d.path(), Convention::ClosesIssue)
        };
        assert_eq!(read("").unwrap(), None);
        let own = OwnCheck {
            workflow: ".github/workflows/a.yaml".into(),
            name: "Closes an issue".into(),
        };
        for value in [
            "closes_issue_check = { workflow = \".github/workflows/a.yaml\", name = \"Closes an issue\" }",
            "[conventions.closes_issue_check]\nworkflow = \".github/workflows/a.yaml\"\nname = \"Closes an issue\"",
        ] {
            assert_eq!(read(value).unwrap().as_ref(), Some(&own), "{value}");
        }
        for value in [
            "\"Closes an issue\"",
            "{ name = \"One\" }",
            "{ workflow = \".github/workflows/a.yml\" }",
            "{ workflow = \".github/workflows/a.yml\", name = \" \" }",
            "{ workflow = \".github/workflows/a.yml\", name = 1 }",
            "{ workflow = \".github/workflows/a.yml\", name = \"One\", job = \"a\" }",
            "{ workflow = \"a.yml\", name = \"One\" }",
            "{ workflow = \".github/workflows/../a.yml\", name = \"One\" }",
            "{ workflow = \".github/workflows/a.sh\", name = \"One\" }",
        ] {
            let error = read(&format!("closes_issue_check = {value}")).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("`conventions.closes_issue_check`"),
                "{value}: {error}"
            );
        }
    }

    #[test]
    fn a_convention_line_starts_with_its_label() {
        for convention in Convention::ALL {
            let start = format!("{}: ", convention.label());
            assert!(convention.line().starts_with(&start), "{convention:?}");
        }
    }

    #[test]
    fn with_no_remote_closing_an_issue_defaults_to_no() {
        let d = dir();
        let mut asked = Vec::new();
        let answers = settle(
            d.path(),
            Layer::Framework,
            Remote::Absent,
            &Flags::default(),
            &mut |question| {
                asked.push(question.to_string());
                Ok(None)
            },
        )
        .unwrap();
        assert_eq!(
            choices(&answers),
            [
                (Choice::Yes, Source::Default),
                (Choice::No, Source::Default),
                (Choice::Yes, Source::Default)
            ]
        );
        assert_eq!(asked[1], "Does each change close an issue? [y/N]: ");
    }

    #[test]
    fn a_person_is_asked_each_question_and_an_empty_answer_takes_the_default() {
        let d = dir();
        let (answers, asked) = typed(
            d.path(),
            &Flags::default(),
            &["", "maybe", "No", "y", "", ""],
        );
        assert_eq!(
            choices(&answers),
            [
                (Choice::Yes, Source::Terminal),
                (Choice::No, Source::Terminal),
                (Choice::Yes, Source::Terminal)
            ]
        );
        assert_eq!(asked[1], "Does each change close an issue? [Y/n]: ");
        assert_eq!(asked[1], asked[2]);
        assert_eq!(answers.about, Vec::<String>::new());
    }

    #[test]
    fn a_flag_answers_its_question_and_no_terminal_takes_the_default() {
        let d = dir();
        let flags = Flags {
            one_commit: Some(Choice::No),
            project_is: Some("A tool\nfor trees.".into()),
            ..Flags::default()
        };
        let answers = settle(
            d.path(),
            Layer::Framework,
            Remote::Present,
            &flags,
            &mut |_| Ok(None),
        )
        .unwrap();
        assert_eq!(
            choices(&answers),
            [
                (Choice::Yes, Source::Default),
                (Choice::Yes, Source::Default),
                (Choice::No, Source::Flag)
            ]
        );
        assert_eq!(answers.about, ["- **What this is**: A tool for trees."]);
    }

    #[test]
    fn saved_answers_are_kept_and_nothing_is_asked_again() {
        let d = dir();
        let (answers, _) = typed(
            d.path(),
            &Flags::default(),
            &["n", "", "", "", "Not a bank."],
        );
        std::fs::write(d.path().join("AGENTS.md"), "ours\n").unwrap();
        answers.write(d.path(), true).unwrap();
        let (again, asked) = typed(d.path(), &Flags::default(), &[]);
        assert_eq!(asked, Vec::<String>::new());
        assert_eq!(
            choices(&again),
            [
                (Choice::No, Source::Saved),
                (Choice::Yes, Source::Saved),
                (Choice::Yes, Source::Saved)
            ]
        );
    }

    #[test]
    fn the_factory_has_every_convention_and_refuses_a_no() {
        let d = dir();
        std::fs::write(
            manifest::file_find(d.path()),
            "[conventions]\none_commit = false\n",
        )
        .unwrap();
        let mut asked = Vec::new();
        let mut ask = |question: &str| {
            asked.push(question.to_string());
            Ok(Some(String::new()))
        };
        let answers = settle(
            d.path(),
            Layer::Factory,
            Remote::Absent,
            &Flags::default(),
            &mut ask,
        )
        .unwrap();
        assert_eq!(choices(&answers), [(Choice::Yes, Source::Factory); 3]);
        // Only what the project is and is not, which the factory cannot know.
        assert_eq!(asked.len(), 2);
        let flags = Flags {
            one_commit: Some(Choice::No),
            ..Flags::default()
        };
        let error = settle(
            d.path(),
            Layer::Factory,
            Remote::Absent,
            &flags,
            &mut |_| Ok(None),
        )
        .unwrap_err();
        assert!(error.to_string().contains("`conventions.one_commit`"));
    }

    #[test]
    fn an_answer_that_is_not_true_or_false_is_an_error_that_names_it() {
        let d = dir();
        std::fs::write(
            manifest::file_find(d.path()),
            "[conventions]\none_commit = 1\n",
        )
        .unwrap();
        let error = settle(
            d.path(),
            Layer::Framework,
            Remote::Present,
            &Flags::default(),
            &mut |_| Ok(None),
        )
        .unwrap_err();
        assert!(error.to_string().contains("`conventions.one_commit`"));
    }
}
