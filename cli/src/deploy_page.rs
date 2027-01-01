//! `ns init` writes a first version of the deploy page, once; from then on it is the repository's
//! own.

use std::path::Path;

use anyhow::{Context, Result};

use crate::conventions::{self, Ask, Choice, Source};
use crate::deploy_guard;
use crate::instructions::{self, Added};
use crate::os;

pub const PATH: &str = "docs/agents/deploy.md";

/// Each place to fill in is a line of its own that starts as the other pages' do, by which `ns
/// doctor` finds it. `(not proven)` stands below each command from the start, so that it stays when
/// the line is replaced.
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

Where a person may approve such a merge in the chat, with the whole message `approve release <number>`, add a second block that starts with `approvable` in place of `guarded` and has its `merge: <branch>`. A session with full access to the machine could write that approval itself.

```guarded
Replace this with each command, tag push and merge of this page that needs a person's word, such as `cargo publish`, `./scripts/deploy.sh production` or `merge: release-please--*`.
```
";

const GUARDED: &str = "```guarded";

/// The guarded merges that a person may also approve in the chat. It is a block of its own, so that
/// an `ns` that does not know it goes on asking.
const APPROVABLE: &str = "```approvable";

pub fn guarded_lines(page: &str) -> Option<Vec<&str>> {
    block_lines(page, GUARDED)
}

pub fn approvable_lines(page: &str) -> Option<Vec<&str>> {
    block_lines(page, APPROVABLE)
}

fn block_lines<'a>(page: &'a str, start: &str) -> Option<Vec<&'a str>> {
    let mut lines = page.lines().map(str::trim);
    lines.find(|line| *line == start)?;
    Some(
        lines
            .take_while(|line| !line.starts_with("```"))
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect(),
    )
}

pub fn exists(root: &Path) -> bool {
    root.join(PATH).is_file()
}

pub fn guard_fault(root: &Path) -> Result<Option<String>> {
    let bytes = std::fs::read(root.join(PATH)).with_context(|| format!("cannot read {PATH}"))?;
    let page = String::from_utf8_lossy(&bytes);
    if guarded_lines(&page).is_none() {
        return Ok(Some(format!(
            "{PATH} does not list the commands a person must authorize, so nothing asks before a session runs one; add a block that starts with a line {GUARDED} and ends with a line ```, with one command to a line, such as `cargo publish`, or `merge: <branch>` for the merge of a change request, and leave it empty when a session may run them all"
        )));
    }
    Ok(block_fault(&page).or_else(|| approvable_fault(&page)))
}

fn block_repeated(page: &str, start: &str) -> Option<String> {
    (page.lines().filter(|line| line.trim() == start).count() > 1).then(|| format!(
        "{PATH} has more than one block that starts with {start}, and only the first is read; put every line in that one"
    ))
}

/// Why not every merge that `page` lets a person approve in the chat can be read. It holds no merge,
/// for what cannot be read approves nothing.
pub fn approvable_fault(page: &str) -> Option<String> {
    let lines = approvable_lines(page)?;
    block_repeated(page, APPROVABLE).or_else(|| {
        let os = os::get();
        let line = lines
            .iter()
            .find(|line| deploy_guard::merge_branch_read(os.as_ref(), line).is_none())?;
        Some(format!(
            "`{line}` in the block {APPROVABLE} of {PATH} is not `merge: <branch>`; write `*` for a part that changes"
        ))
    })
}

/// Why the guarded commands of `page` cannot all be read. `None` also for a page with no block.
pub fn block_fault(page: &str) -> Option<String> {
    let lines = guarded_lines(page)?;
    if let Some(fault) = block_repeated(page, GUARDED) {
        return Some(fault);
    }
    let os = os::get();
    lines.iter().find_map(|line| {
        let fault = deploy_guard::line_fault(os.as_ref(), line)?;
        Some(format!(
            "`{line}` in the guarded commands of {PATH} {fault}"
        ))
    })
}

const POINTER: &str = "- **Deploy**: `docs/agents/deploy.md` says how the project is deployed, checked and rolled back, and the skill `ns-sdlc-release` makes a release by it. Never deploy or publish without the authorization it names.";

const QUESTION: &str = "Does the project deploy or publish anything?";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Written,
    /// The repository has one, and the project deploys.
    Linked,
    /// The repository has one, and nobody said that the project deploys.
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

    fn settled(first: bool, given: Option<Choice>, typed: Option<&str>) -> (Page, usize) {
        let dir = tempfile::tempdir().unwrap();
        let mut asked = 0_usize;
        let page = settle(dir.path(), first, given, &mut |_| {
            asked = asked.strict_add(1);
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
    fn the_merges_a_person_may_approve_in_the_chat_are_in_a_block_of_their_own() {
        let page =
            |lines: &str| format!("```guarded\nmerge: r--*\n```\n\n```approvable\n{lines}\n```\n");
        let both = page("# a comment\n merge: r--*");
        assert_eq!(approvable_lines(&both), Some(vec!["merge: r--*"]));
        assert_eq!(guarded_lines(&both), Some(vec!["merge: r--*"]));
        for good in [&both, &page(""), "# Deploy\n"] {
            assert_eq!(approvable_fault(good), None, "{good}");
        }
        for (line, why) in [
            ("cargo publish", "`cargo publish`"),
            ("merge: v[1", "`merge: v[1`"),
            ("merge: a\n```\n```approvable", "more than one block"),
        ] {
            let page = page(line);
            let fault = approvable_fault(&page).unwrap();
            assert!(fault.contains(why), "{fault}");
            assert_eq!(block_fault(&page), None, "it holds no merge: {line}");
        }
    }

    #[test]
    fn the_pointer_names_the_page() {
        assert!(POINTER.contains(PATH));
    }
}
