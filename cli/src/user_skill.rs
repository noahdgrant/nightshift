//! Puts the skill that sets a repository up with the user's own skills, where a harness finds it in
//! a repository that has never seen `ns`. It is the skill of the running `ns`, which is also the one
//! that runs `ns init` where nothing is pinned.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::harness::{self, Kind};
use crate::skill;

/// How the line starts by which `ns` knows a copy it wrote, whatever its version. The line is a
/// comment in the frontmatter, so a harness does not show it to a session.
const MARK: &str = "# Written by `ns self install`";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    Written,
    /// This version's skill was there already.
    Current,
    /// There is a skill of that name that `ns` did not write.
    LeftAlone,
}

impl Placed {
    pub fn name(self) -> &'static str {
        match self {
            Placed::Written => "written",
            Placed::Current => "current",
            Placed::LeftAlone => "left_alone",
        }
    }
}

/// Puts the skill where harness `kind` finds the user's own, and returns its file.
pub fn install(kind: Kind) -> Result<(PathBuf, Placed)> {
    let text = skill::embedded()
        .iter()
        .find(|(name, _)| *name == skill::SETUP)
        .map(|(_, text)| *text)
        .context("this ns has no skill that sets a repository up")?;
    let dir = harness::of(kind).user_skills_dir()?.join(skill::SETUP);
    let placed = place(&dir, text)?;
    Ok((dir.join("SKILL.md"), placed))
}

/// `text` with the line that marks it as written by `ns`.
fn marked(text: &str) -> Result<String> {
    let rest = text
        .strip_prefix("---\n")
        .context("the skill has no frontmatter")?;
    Ok(format!(
        "---\n{MARK}, which replaces this file. Delete this line to keep a copy of your own.\n{rest}"
    ))
}

fn place(dir: &Path, text: &str) -> Result<Placed> {
    let file = dir.join("SKILL.md");
    let linked = |path: &Path| path.symlink_metadata().is_ok_and(|m| m.is_symlink());
    if linked(dir) || linked(&file) || (dir.exists() && !dir.is_dir()) {
        return Ok(Placed::LeftAlone);
    }
    let wanted = marked(text)?;
    match std::fs::read(&file) {
        Ok(have) if have == wanted.as_bytes() => return Ok(Placed::Current),
        Ok(have) => {
            let have = String::from_utf8_lossy(&have);
            if !have.lines().nth(1).is_some_and(|l| l.starts_with(MARK)) {
                return Ok(Placed::LeftAlone);
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", file.display())),
    }
    let failed = || format!("cannot write {}", file.display());
    std::fs::create_dir_all(dir).with_context(failed)?;
    // Whole or not at all: half a file has no mark, and would be left alone for ever.
    let new = dir.join(format!(".SKILL.md.{}", std::process::id()));
    std::fs::write(&new, wanted)
        .and_then(|()| std::fs::rename(&new, &file))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&new);
        })
        .with_context(failed)?;
    Ok(Placed::Written)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "---\nname: ns-setup\n---\n# Setup\n";

    #[test]
    fn a_copy_of_another_version_is_replaced_and_this_versions_is_left() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("skills/ns-setup");
        assert_eq!(place(&dir, TEXT).unwrap(), Placed::Written);
        assert_eq!(place(&dir, TEXT).unwrap(), Placed::Current);
        let newer = TEXT.replace("# Setup", "# Newer");
        assert_eq!(place(&dir, &newer).unwrap(), Placed::Written);
        assert_eq!(
            std::fs::read_to_string(dir.join("SKILL.md")).unwrap(),
            "---\n# Written by `ns self install`, which replaces this file. Delete this line to keep a copy of your own.\nname: ns-setup\n---\n# Newer\n"
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }

    #[test]
    fn a_skill_ns_did_not_write_is_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("ns-setup");
        std::fs::create_dir(&dir).unwrap();
        let theirs = format!("{TEXT}\n{MARK}\n");
        std::fs::write(dir.join("SKILL.md"), &theirs).unwrap();
        assert_eq!(place(&dir, TEXT).unwrap(), Placed::LeftAlone);
        assert_eq!(
            std::fs::read_to_string(dir.join("SKILL.md")).unwrap(),
            theirs
        );
    }

    #[test]
    fn a_link_is_the_users_even_when_it_leads_to_a_copy_ns_wrote() {
        let tmp = tempfile::tempdir().unwrap();
        let kept = tmp.path().join("kept");
        place(&kept, TEXT).unwrap();
        let link = tmp.path().join("ns-setup");
        std::os::unix::fs::symlink(&kept, &link).unwrap();
        let newer = TEXT.replace("# Setup", "# Newer");
        assert_eq!(place(&link, &newer).unwrap(), Placed::LeftAlone);
        assert_eq!(place(&kept, TEXT).unwrap(), Placed::Current);
    }
}
