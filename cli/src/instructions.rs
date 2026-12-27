//! The files a harness reads in every session, whether or not `ns` started it: `AGENTS.md` and a
//! `CLAUDE.md` that holds it. They are the repository's own. `ns` writes them once, later only
//! adds lines at the end, and never changes or removes one.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::forge::codeowners;

/// The repository's coding standards, which `ns init` writes once.
pub const STANDARDS_PATH: &str = "docs/CODING_STANDARDS.md";
/// The first version of [`STANDARDS_PATH`].
pub const STANDARDS: &str = include_str!("../../standards/CODING_STANDARDS.md");
/// Where an earlier `ns` kept standards of its own, which it overwrote.
pub const STANDARDS_RETIRED_PATH: &str = ".nightshift/coding-standards.md";

const AGENTS_MD: &str = "# Instructions\n\nWhat every session follows in this repository.\n";
const CLAUDE_MD: &str = "@AGENTS.md\n";

/// The lines every repository gets, each with its label and what it points to. A file that
/// already names that, or has a line with the label, has its own words for it and is given none.
const POINTERS: [(&str, &str, &str); 4] = [
    (
        "- **Checks**",
        crate::checks::COMMAND_FILE,
        "- **Checks**: `ns check` runs the repository's checks, the command in `.nightshift/check`. They pass before a change is done.",
    ),
    (
        "- **Coding standards**",
        STANDARDS_PATH,
        "- **Coding standards**: `docs/CODING_STANDARDS.md`.",
    ),
    (
        "- **Project pages**",
        "docs/agents/",
        "- **Project pages**: `docs/agents/` says what the repository is built with and how to run it.",
    ),
    (
        "- **Stages**",
        "`ns-sdlc-<stage>`",
        "- **Stages**: a change goes from intent to spec, plan, build, verify, review and ship. Each stage has a skill, `ns-sdlc-<stage>`, and a small change can start at build. Load `ns-sdlc-ship` before you open or merge a change request (a pull request).",
    ),
];

/// The line, as in [`POINTERS`], of a repository that has the file which gives paths an owner. With
/// the framework alone nothing else holds back a change to one.
const OWNED: (&str, &str, &str) = (
    "- **Owned files**",
    codeowners::NAME,
    "- **Owned files**: a change to a file with an owner in `CODEOWNERS` is not merged until that owner has approved it. An agent's review or comment under the owner's account is not that approval.",
);

/// The pointers the repository at `root` gets.
fn pointers(root: &Path) -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    let has_owners = codeowners::PLACES
        .iter()
        .any(|place| root.join(place).symlink_metadata().is_ok());
    POINTERS.into_iter().chain(has_owners.then_some(OWNED))
}

/// Writes `AGENTS.md` and a `CLAUDE.md` that holds it when the repository has neither, and returns
/// the files it wrote. One that exists is the owner's, and a second file written beside it could
/// contradict it, so it blocks both. A dangling symlink counts as a file, and a file is created
/// only if absent, so no write follows a link out of the repository. `CLAUDE.md` goes first and is
/// removed if `AGENTS.md` fails, so a failed run leaves neither and a rerun can finish.
pub fn files_write(root: &Path) -> Result<Vec<&'static str>> {
    let (agents, claude) = (root.join("AGENTS.md"), root.join("CLAUDE.md"));
    if agents.symlink_metadata().is_ok() || claude.symlink_metadata().is_ok() {
        return Ok(Vec::new());
    }
    pair_create(&agents, &claude)?;
    Ok(vec!["AGENTS.md", "CLAUDE.md"])
}

/// Creates a file only if absent and removes it again if its text cannot be written, so a failure
/// never leaves an empty file that a rerun would take for the owner's.
fn create(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    if let Err(e) = file.write_all(text.as_bytes()) {
        let _ = std::fs::remove_file(path);
        return Err(e);
    }
    Ok(())
}

fn pair_create(agents: &Path, claude: &Path) -> Result<()> {
    create(claude, CLAUDE_MD).context("CLAUDE.md was not written")?;
    if let Err(e) = create(agents, AGENTS_MD) {
        let _ = std::fs::remove_file(claude);
        return Err(e).context("AGENTS.md was not written");
    }
    Ok(())
}

/// The repository's `AGENTS.md`, or its `CLAUDE.md` when that is all it has, and its text. `None`
/// when it has neither, or a link to nothing: that is the owner's, and writing would create what
/// it points to.
pub fn read(root: &Path) -> Result<Option<(PathBuf, String)>> {
    let Some(path) = ["AGENTS.md", "CLAUDE.md"]
        .map(|name| root.join(name))
        .into_iter()
        .find(|p| p.symlink_metadata().is_ok())
    else {
        return Ok(None);
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(Some((path, text))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// `have` with `lines` at its end, `gap` between them, in the line endings `have` uses.
pub fn appended(have: &str, gap: &str, lines: &str) -> String {
    let kept = have.trim_end();
    let gap = if kept.is_empty() { "" } else { gap };
    let new = format!("{gap}{lines}\n");
    let new = if have.contains("\r\n") {
        new.replace('\n', "\r\n")
    } else {
        new
    };
    format!("{kept}{new}")
}

/// Whether [`lines_add`] could write to the repository's instructions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Added {
    /// Written. Each warning is about a pointer's line the repository words itself, which was left
    /// alone though it does not name the pointer's path.
    Done(Vec<String>),
    /// They are a link to nothing, or to a file outside the repository. Nothing was written.
    LinksAway,
}

/// Whether `path`, the repository's instructions, is a link to a file outside the repository.
pub fn links_away(root: &Path, path: &Path) -> Result<bool> {
    Ok(!path.canonicalize()?.starts_with(root.canonicalize()?))
}

/// Adds to the end of the repository's instructions the pointers they lack, then `lines`. A
/// pointer whose label a line has already is not added, and is returned as a warning.
pub fn lines_add(root: &Path, lines: &[String]) -> Result<Added> {
    let Some((path, have)) = read(root)? else {
        return Ok(Added::LinksAway);
    };
    if links_away(root, &path)? {
        return Ok(Added::LinksAway);
    }
    let mut missing = Vec::new();
    let mut warnings = Vec::new();
    for (label, target, line) in pointers(root) {
        if have.contains(target) {
            continue;
        }
        match line_find(&have, label) {
            None => missing.push(line),
            Some(_) => warnings.push(format!(
                "ns: AGENTS.md already has a line that starts `{label}`, so it was left alone, but it does not name `{target}`; check that it says this: {line}"
            )),
        }
    }
    let new: Vec<&str> = missing
        .into_iter()
        .chain(lines.iter().map(String::as_str))
        .collect();
    if new.is_empty() {
        return Ok(Added::Done(warnings));
    }
    // The lines `ns` adds start in bold, so a later run goes on with their list.
    let continues = have
        .trim_end()
        .lines()
        .last()
        .is_some_and(|l| l.starts_with("- **"));
    let gap = if continues { "\n" } else { "\n\n" };
    std::fs::write(&path, appended(&have, gap, &new.join("\n")))
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(Added::Done(warnings))
}

/// The line of `text` that starts with `label`, such as `- **Titles**`, whatever it goes on to say.
pub fn line_find<'a>(text: &'a str, label: &str) -> Option<&'a str> {
    text.lines()
        .map(str::trim)
        .find(|line| line.starts_with(label))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_agents_md_takes_claude_md_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let claude = dir.path().join("CLAUDE.md");
        let agents = dir.path().join("missing").join("AGENTS.md");
        let err = pair_create(&agents, &claude).unwrap_err();
        assert_eq!(err.to_string(), "AGENTS.md was not written");
        assert!(claude.symlink_metadata().is_err());
    }

    #[test]
    fn a_failed_claude_md_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let claude = dir.path().join("missing").join("CLAUDE.md");
        let agents = dir.path().join("AGENTS.md");
        let err = pair_create(&agents, &claude).unwrap_err();
        assert_eq!(err.to_string(), "CLAUDE.md was not written");
        assert!(agents.symlink_metadata().is_err());
    }

    #[test]
    fn a_pointer_is_added_only_when_its_path_is_not_named_and_the_list_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let mine = "# Mine\n\nRun `.nightshift/check`. See `docs/CODING_STANDARDS.md` and each `ns-sdlc-<stage>`.\n";
        std::fs::write(dir.path().join("AGENTS.md"), mine).unwrap();
        for line in ["- **A**: one.", "- **B**: two."] {
            let added = lines_add(dir.path(), &[line.to_string()]).unwrap();
            assert_eq!(added, Added::Done(vec![]));
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join("AGENTS.md")).unwrap(),
            format!("{mine}\n- **Project pages**: `docs/agents/` says what the repository is built with and how to run it.\n- **A**: one.\n- **B**: two.\n")
        );
    }

    #[test]
    fn a_line_with_the_label_of_a_pointer_is_not_given_a_second() {
        let dir = tempfile::tempdir().unwrap();
        let mine =
            "# Mine\n\n- **Checks**: `scripts/ci.sh`.\n- **Coding standards**: see the wiki.\n";
        std::fs::write(dir.path().join("AGENTS.md"), mine).unwrap();
        let added = lines_add(dir.path(), &[]).unwrap();
        assert_eq!(
            added,
            Added::Done(vec![
                "ns: AGENTS.md already has a line that starts `- **Checks**`, so it was left alone, but it does not name `.nightshift/check`; check that it says this: - **Checks**: `ns check` runs the repository's checks, the command in `.nightshift/check`. They pass before a change is done.".to_string(),
                "ns: AGENTS.md already has a line that starts `- **Coding standards**`, so it was left alone, but it does not name `docs/CODING_STANDARDS.md`; check that it says this: - **Coding standards**: `docs/CODING_STANDARDS.md`.".to_string(),
            ])
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("AGENTS.md")).unwrap(),
            format!("{mine}- **Project pages**: `docs/agents/` says what the repository is built with and how to run it.\n- **Stages**: a change goes from intent to spec, plan, build, verify, review and ship. Each stage has a skill, `ns-sdlc-<stage>`, and a small change can start at build. Load `ns-sdlc-ship` before you open or merge a change request (a pull request).\n")
        );
    }

    #[test]
    fn a_link_out_of_the_repository_is_not_written_through() {
        let outside = tempfile::tempdir().unwrap();
        let theirs = outside.path().join("shared.md");
        std::fs::write(&theirs, "theirs\n").unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(&theirs, dir.path().join("AGENTS.md")).unwrap();
        assert_eq!(lines_add(dir.path(), &[]).unwrap(), Added::LinksAway);
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "theirs\n");
    }
}
