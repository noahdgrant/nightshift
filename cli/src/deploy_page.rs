//! The page that says how the project is deployed or published, how to tell that it is healthy and
//! how to go back. `ns init` writes a first version, once, for a project that deploys or publishes
//! anything; from then on it is the repository's own.

use std::path::Path;

use anyhow::Result;

use crate::conventions::{self, Ask, Choice, Source};
use crate::instructions::{self, Added};

/// Where the page is, from the repository root.
pub const PATH: &str = "docs/agents/deploy.md";

/// How each place of [`TEMPLATE`] that a person fills in starts.
const PLACEHOLDER: &str = "[Fill in:";

/// The first version. `(not proven)` stands after each command from the start, so one that is
/// filled in and never run says so.
pub const TEMPLATE: &str = "# Deploy

How the project is deployed or published, how to tell that it is healthy, and how to go back.

A session does not deploy, publish or roll back anything without the authorization this page names. Where the page names none, it asks a person first.

`(not proven)` after a command means that nobody has run it yet. Take the mark away once it has worked.

## Where it goes

| Environment or channel | Who may authorize a deploy to it |
| --- | --- |
| [Fill in: a row for each, such as staging, production, a package registry or a firmware channel.] | [Fill in: a person, a role or a rule, and whether a session may act on it alone, such as \"the release manager, never a session\" or \"any person or session, once the checks pass\".] |

## Deploy

[Fill in: the command that deploys to each, or what starts it, such as a tag or a merge.] (not proven)

## Healthy

[Fill in: what to look at after a deploy, such as a health address, a log or an install of the published package, and what it shows when all is well.] (not proven)

## Roll back

[Fill in: the command that brings the version before back. Where there is no way back, as with some firmware or a published version, say so, and say what is checked before the deploy instead.] (not proven)
";

/// The line of the repository's instructions that leads to the page.
const POINTER: &str = "- **Deploy**: `docs/agents/deploy.md` says how the project is deployed, checked and rolled back. Never deploy or publish without the authorization it names.";

const QUESTION: &str = "Does the project deploy or publish anything?";

/// What `ns init` learned about the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// The project deploys, so the page is written.
    Written,
    /// The repository has one, which is its own, and the project deploys, so it is linked.
    Linked,
    /// The repository has one, and nobody said that the project deploys, so nothing is written.
    There,
    Declined,
    /// Nobody was there to answer, or an earlier run has asked.
    NotAsked,
}

impl Page {
    pub fn name(self) -> &'static str {
        match self {
            Page::Written => "written",
            Page::Linked | Page::There => "there",
            Page::Declined => "declined",
            Page::NotAsked => "not_asked",
        }
    }
}

/// Settles whether the repository at `root` gets the page, asking only when it has none, no flag
/// answers and this is its `first` setup. It writes nothing.
pub fn settle(root: &Path, first: bool, given: Option<Choice>, ask: Ask) -> Result<Page> {
    if root.join(PATH).symlink_metadata().is_ok() {
        return Ok(match given {
            Some(Choice::Yes) => Page::Linked,
            Some(Choice::No) | None => Page::There,
        });
    }
    let (choice, source) = match given {
        Some(choice) => (choice, Source::Flag),
        None if first => conventions::choice_ask(QUESTION, Choice::No, ask)?,
        None => return Ok(Page::NotAsked),
    };
    Ok(match (choice, source) {
        (_, Source::Default) => Page::NotAsked,
        (Choice::Yes, _) => Page::Written,
        (Choice::No, _) => Page::Declined,
    })
}

/// Has the repository's instructions lead to the page, unless they name it already.
pub fn link(root: &Path) -> Result<()> {
    let have = instructions::read(root)?.map_or(String::new(), |(_, text)| text);
    if have.contains(PATH) {
        return Ok(());
    }
    match instructions::lines_add(root, &[POINTER.to_string()])? {
        Added::Done => {}
        Added::LinksAway => eprintln!("ns: AGENTS.md or CLAUDE.md is a link to a file that is missing or outside the repository, so it does not lead to {PATH}; repair the link and run `ns init` again"),
    }
    Ok(())
}

/// The numbers of the lines of `text`, a repository's page, that still hold a placeholder.
pub fn placeholders(text: &str) -> Vec<usize> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| line.contains(PLACEHOLDER))
        .map(|(index, _)| index + 1)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page for `first` and `given` when a person types `typed`, or is not there.
    fn settled(first: bool, given: Option<Choice>, typed: Option<&str>) -> (Page, usize) {
        let dir = tempfile::tempdir().unwrap();
        let mut asked = 0;
        let page = settle(dir.path(), first, given, &mut |_| {
            asked += 1;
            Ok(typed.map(String::from))
        });
        (page.unwrap(), asked)
    }

    #[test]
    fn only_a_yes_writes_the_page_and_it_is_asked_for_once() {
        for (first, given, typed, page, asked) in [
            (true, None, Some("yes"), Page::Written, 1),
            (true, None, Some("no"), Page::Declined, 1),
            (true, None, Some(""), Page::Declined, 1),
            (true, None, None, Page::NotAsked, 1),
            (false, None, Some("yes"), Page::NotAsked, 0),
            (true, Some(Choice::No), Some("yes"), Page::Declined, 0),
            (false, Some(Choice::Yes), None, Page::Written, 0),
        ] {
            let said = settled(first, given, typed);
            assert_eq!(said, (page, asked), "{first} {given:?} {typed:?}");
        }
    }

    #[test]
    fn the_first_version_is_all_placeholders_to_doctor_until_each_is_filled_in() {
        let open = placeholders(TEMPLATE);
        let headings = TEMPLATE.lines().filter(|l| l.starts_with("## ")).count();
        assert_eq!((open.len(), headings), (4, 4));
        let filled: String = TEMPLATE
            .lines()
            .map(|line| match line.split_once(PLACEHOLDER) {
                Some((before, _)) => format!("{before}`make it` (not proven)\n"),
                None => format!("{line}\n"),
            })
            .collect();
        assert_eq!(placeholders(&filled), Vec::<usize>::new());
    }

    #[test]
    fn the_pointer_names_the_page() {
        assert!(POINTER.contains(PATH));
    }
}
