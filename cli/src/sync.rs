//! Puts the skills that came with this `ns` where each of the repository's harnesses finds them,
//! for a session the user takes part in. A copy is a function of the version, so it is kept out
//! of the repository's changes and rewritten whenever it differs. The coding standards are the
//! exception: they are one committed file, `.nightshift/coding-standards.md`, replaced when the
//! version changes.
//!
//! With `NS_DEV` set, in a repository that has a `skills` directory of its own (nightshift's), a
//! skill is a link to that directory's copy instead, so an edit to a skill shows in a session
//! without a rebuild.

use std::path::Path;

use anyhow::{Context, Result};

use crate::harness::Kind;
use crate::{harness, skill, vcs};

#[derive(Debug, PartialEq, Eq)]
pub struct Synced {
    pub harness: Kind,
    pub dir: String,
    /// Skills written because they were missing or differed.
    pub written: usize,
    /// Skills `ns` once wrote that this version no longer has.
    pub removed: usize,
}

pub fn run(root: &Path, kinds: &[Kind]) -> Result<Vec<Synced>> {
    let standards = standards_write(root)?;
    let mut synced = kinds
        .iter()
        .map(|kind| one(root, *kind))
        .collect::<Result<Vec<_>>>()?;
    if let Some(first) = synced.first_mut() {
        first.written += standards;
    }
    Ok(synced)
}

/// Writes the coding standards of this `ns` to the file a repository commits, if it differs.
/// Returns how many files it wrote.
fn standards_write(root: &Path) -> Result<usize> {
    let path = root.join(skill::STANDARDS_PATH);
    if std::fs::read_to_string(&path).ok().as_deref() == Some(skill::STANDARDS) {
        return Ok(0);
    }
    std::fs::create_dir_all(path.parent().context("the standards have no directory")?)?;
    std::fs::write(&path, skill::STANDARDS)
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(1)
}

const AGENTS_MD: &str = "# Instructions\n\nWrite the standards a harness follows in this repository here: how to build and test it, the style of its code, and how to name a commit.\n";
const CLAUDE_MD: &str = "@AGENTS.md\n";

/// Writes `AGENTS.md` and a `CLAUDE.md` that holds it when the repository has neither, and returns
/// the files it wrote. One that exists is the owner's, and a second file written beside it could
/// contradict it, so it blocks both. A dangling symlink counts as a file, and a file is created
/// only if absent, so no write follows a link out of the repository. `CLAUDE.md` goes first and is
/// removed if `AGENTS.md` fails, so a failed run leaves neither and a rerun can finish.
pub fn instruction_files_write(root: &Path) -> Result<Vec<&'static str>> {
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

/// What a harness runs when a session starts. A machine without `ns` goes on without it.
pub const HOOK: &str = "command -v ns >/dev/null 2>&1 && ns repository sync >/dev/null || true";

/// [`HOOK`] as the versions before `ns <noun> <verb>` wrote it.
const HOOK_OLD: &str = "command -v ns >/dev/null 2>&1 && ns sync >/dev/null || true";

/// Makes each of `kinds` at `root` run [`HOOK`] when a session starts, in place of a [`HOOK_OLD`]
/// an earlier `ns` wrote. Returns, for each, whether it wrote.
pub fn hook_install(root: &Path, kinds: &[Kind]) -> Result<Vec<bool>> {
    kinds
        .iter()
        .map(|kind| {
            let harness = harness::of(*kind);
            let respelled = harness.session_start_hook_replace(root, HOOK_OLD, HOOK)?;
            Ok(harness.session_start_hook_install(root, HOOK)? || respelled)
        })
        .collect()
}

/// Rewrites the hook for each of `kinds` at `root`, where it stands, to the spelling the `ns` of
/// `version` runs: [`HOOK_OLD`] for a version before `ns <noun> <verb>`, [`HOOK`] for any other.
/// Settings that hold no such hook are left as they are.
pub fn hook_respell(root: &Path, kinds: &[Kind], version: &str) -> Result<()> {
    let (from, to) = if crate::dispatch::spelled_old(version) {
        (HOOK, HOOK_OLD)
    } else {
        (HOOK_OLD, HOOK)
    };
    for kind in kinds {
        harness::of(*kind).session_start_hook_replace(root, from, to)?;
    }
    Ok(())
}

fn one(root: &Path, kind: Kind) -> Result<Synced> {
    let dir = harness::of(kind).skills_dir();
    let base = root.join(dir);
    let through = link_target(root, dir)?;
    vcs::get().ignore_add(root, &format!("/{dir}/ns-*"))?;
    if let Some(target) = through {
        vcs::get().ignore_add(root, &format!("/{target}/ns-*"))?;
    }
    let source = root.join("skills");
    let linked = std::env::var_os("NS_DEV").is_some() && source.is_dir();
    let mut written = 0;
    for (name, text) in skill::embedded() {
        let at = base.join(name);
        let is_link = at.symlink_metadata().is_ok_and(|m| m.is_symlink());
        if linked && source.join(name).is_dir() {
            if is_link && std::fs::read_link(&at)? == Path::new("../../skills").join(name) {
                continue;
            }
            std::fs::create_dir_all(&base)?;
            remove(&at)?;
            std::os::unix::fs::symlink(Path::new("../../skills").join(name), &at)
                .with_context(|| format!("cannot link {}", at.display()))?;
            written += 1;
            continue;
        }
        // A link left by a development run must not be written through into the source.
        if is_link {
            remove(&at)?;
        }
        let file = at.join("SKILL.md");
        let wanted = skill::file_for_session(name, text);
        if std::fs::read_to_string(&file).ok().as_deref() == Some(wanted.as_str()) {
            continue;
        }
        std::fs::create_dir_all(file.parent().context("a skill has no directory")?)?;
        std::fs::write(&file, wanted)
            .with_context(|| format!("cannot write {}", file.display()))?;
        written += 1;
    }
    let mut removed = 0;
    for entry in std::fs::read_dir(&base)? {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with("ns-") && !skill::embedded().iter().any(|(n, _)| *n == name) {
            remove(&path)?;
            removed += 1;
        }
    }
    Ok(Synced {
        harness: kind,
        dir: dir.to_string(),
        written,
        removed,
    })
}

/// When `dir` is a symbolic link, the folder it points to as a path from the top of `root`, so the
/// skills written through the link can be excluded too. A link that points outside `root` is an
/// error that names the link.
fn link_target(root: &Path, dir: &str) -> Result<Option<String>> {
    let link = root.join(dir);
    if !link.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
        return Ok(None);
    }
    let to = std::fs::read_link(&link)?;
    let mut parts: Vec<_> = if to.is_absolute() {
        Vec::new()
    } else {
        Path::new(dir)
            .parent()
            .map(|p| p.components().collect())
            .unwrap_or_default()
    };
    let rest = if to.is_absolute() {
        to.strip_prefix(root).ok().map(Path::to_path_buf)
    } else {
        Some(to.clone())
    };
    let outside = || anyhow::anyhow!("{dir} links to {}, outside the repository", to.display());
    let rest = rest.ok_or_else(outside)?;
    for part in rest.components() {
        match part {
            std::path::Component::ParentDir => {
                parts.pop().ok_or_else(outside)?;
            }
            std::path::Component::Normal(_) => parts.push(part),
            _ => {}
        }
    }
    let target: std::path::PathBuf = parts.iter().collect();
    Ok(Some(target.to_string_lossy().into_owned()))
}

/// Removes a skill directory, or the link that stands for it, without touching what it links to.
fn remove(path: &Path) -> Result<()> {
    if path.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
        std::fs::remove_file(path)?;
    } else if path.is_dir() {
        std::fs::remove_dir_all(path)?;
    } else if path.exists() {
        std::fs::remove_file(path)?;
    }
    Ok(())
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
}
