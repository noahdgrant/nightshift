//! The page that says how the project is deployed or published, how to tell that it is healthy and
//! how to go back. `ns init` writes a first version, once, for a project that deploys or publishes
//! anything; from then on it is the repository's own.

use std::path::Path;

use anyhow::{Context, Result};

use crate::conventions::{self, Ask, Choice, Source};
use crate::deploy_guard;
use crate::instructions::{self, Added};
use crate::os;

/// Where the page is, from the repository root.
pub const PATH: &str = "docs/agents/deploy.md";

/// The first version. Each place to fill in is a line of its own that starts as the other pages' do,
/// by which `ns doctor` finds it. `(not proven)` stands on the line below each command from the start,
/// so it stays when the line is replaced, and a command never run says so.
pub const TEMPLATE: &str = "# Deploy

How the project is deployed or published, how to tell that it is healthy, and how to go back.

A session does not deploy, publish or roll back anything without the authorization this page names. Where the page names none, it asks a person first.

`(not proven)` below a command means that nobody has run it yet. Take the mark away once it has worked.

## Where it goes

| Environment or channel | Who may authorize a deploy to it |
| --- | --- |
Replace this with a row for each, such as staging, production, a package registry or a firmware channel. Who may authorize it is a person, a role or a rule, and whether a session may act on it alone, such as \"the release manager, never a session\" or \"any person or session, once the checks pass\".

## Deploy

Replace this with the command that deploys to each, or what starts it, such as a tag or a merge.
(not proven)

## Healthy

Replace this with what to look at after a deploy, such as a health address, a log or an install of the published package, and what it shows when all is well.
(not proven)

## Roll back

Replace this with the command that brings the version before back. Where there is no way back, as with some firmware or a published version, say so, and say what is checked before the deploy instead.
(not proven)

## Guarded commands

A session runs none of these before a person has said yes to it. A hook of `ns` has the harness ask, and refuses where nobody can be asked. It knows a command by its text alone, and of other tools only one that merges a change request, so it does not see what a script or another tool runs.

One to a line: how the command starts, with `*` for any text, or `merge: <branch>` for merging the change request of a branch. An empty block guards nothing.

```guarded
Replace this with each command, tag push and merge of this page that needs a person's word, such as `cargo publish`, `./scripts/deploy.sh production` or `merge: release-please--*`.
```
";

/// How the block of the page starts that lists the guarded commands.
const GUARDED: &str = "```guarded";

/// The lines of the page's list of guarded commands, or `None` when it has no such list. A line that
/// starts with `#` is a comment.
pub fn guarded_lines(page: &str) -> Option<Vec<&str>> {
    let mut lines = page.lines().map(str::trim);
    lines.find(|line| *line == GUARDED)?;
    Some(
        lines
            .take_while(|line| !line.starts_with("```"))
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect(),
    )
}

/// Whether the repository at `root` has the page, so that sessions there release by it.
pub fn exists(root: &Path) -> bool {
    root.join(PATH).is_file()
}

/// What keeps the page at `root`, which it has, from guarding the commands it should, or `None`.
pub fn guard_fault(root: &Path) -> Result<Option<String>> {
    let bytes = std::fs::read(root.join(PATH)).with_context(|| format!("cannot read {PATH}"))?;
    let page = String::from_utf8_lossy(&bytes);
    let Some(lines) = guarded_lines(&page) else {
        return Ok(Some(format!(
            "{PATH} does not list the commands a person must authorize, so nothing asks before a session runs one; add a block that starts with a line {GUARDED} and ends with a line ```, with one command to a line, such as `cargo publish`, or `merge: <branch>` for the merge of a change request, and leave it empty when a session may run them all"
        )));
    };
    if page.lines().filter(|line| line.trim() == GUARDED).count() > 1 {
        return Ok(Some(format!(
            "{PATH} has more than one block that starts with {GUARDED}, and only the first is read; put every line in that one"
        )));
    }
    let os = os::get();
    Ok(lines.iter().find_map(|line| {
        let fault = deploy_guard::line_fault(os.as_ref(), line)?;
        Some(format!(
            "`{line}` in the guarded commands of {PATH} {fault}"
        ))
    }))
}

/// The line of the repository's instructions that leads to the page.
const POINTER: &str = "- **Deploy**: `docs/agents/deploy.md` says how the project is deployed, checked and rolled back, and the skill `ns-sdlc-release` makes a release by it. Never deploy or publish without the authorization it names.";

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
        Added::Done(warnings) => warnings.iter().for_each(|w| eprintln!("{w}")),
        Added::LinksAway => eprintln!("ns: AGENTS.md or CLAUDE.md is a link to a file that is missing or outside the repository, so it does not lead to {PATH}; repair the link and run `ns init` again"),
    }
    Ok(())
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
    fn the_guarded_commands_are_the_lines_of_their_block() {
        let page = "# Deploy\n```sh\nmake ship\n```\n```guarded\n\n# a comment\n  cargo publish\r\nmerge: r--*\n```\nmake x\n";
        assert_eq!(
            guarded_lines(page),
            Some(vec!["cargo publish", "merge: r--*"])
        );
        assert_eq!(guarded_lines("```guarded\n```\n"), Some(vec![]));
        assert_eq!(guarded_lines("# Deploy\n```\ncargo publish\n```\n"), None);
    }

    #[test]
    fn the_pointer_names_the_page() {
        assert!(POINTER.contains(PATH));
    }
}
