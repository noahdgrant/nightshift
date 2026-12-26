//! Puts the skills that came with this `ns` where each of the repository's harnesses finds them,
//! for a session the user takes part in. A copy is a function of the version, so it is kept out
//! of the repository's changes and rewritten whenever it differs.
//!
//! With `NS_DEV` set, in a repository that has a `skills` directory of its own (nightshift's), a
//! skill is a link to that directory's copy instead, so an edit to a skill shows in a session
//! without a rebuild.
//!
//! A repository with only the framework gets no skill that is only about the factory, one without a
//! deploy page none that is about releases, and one that names no signal none about what it runs.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::harness::Kind;
use crate::skill::{Checkout, Deploys, Watched};
use crate::{deploy_page, harness, layer, manifest, retired_skill, skill, vcs, workspace};

#[derive(Debug, PartialEq, Eq)]
pub struct Synced {
    pub harness: Kind,
    pub dir: String,
    /// The path, from the top of the repository, of each skill written because it was missing or
    /// differed.
    pub written: Vec<String>,
    /// The path of each copy `ns` once wrote of a skill this version no longer has, or that is not
    /// for this repository, which it removed.
    pub removed: Vec<String>,
}

pub fn run(root: &Path, kinds: &[Kind]) -> Result<Vec<Synced>> {
    kinds.iter().map(|kind| one(root, *kind)).collect()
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
    let checkout = workspace::checkout_find(vcs::get().as_ref(), root)?;
    let deploys = if deploy_page::exists(root) {
        Deploys::Yes
    } else {
        Deploys::No
    };
    let watched = if manifest::signals_read(root)?.is_empty() {
        Watched::No
    } else {
        Watched::Yes
    };
    let skills: Vec<_> =
        skill::embedded_for(layer::read(root)?.layer(), deploys, watched).collect();
    let source = root.join("skills");
    let linked = std::env::var_os("NS_DEV").is_some() && source.is_dir();
    let mut written = Vec::new();
    for (name, text) in &skills {
        let at = base.join(name);
        let is_link = at.symlink_metadata().is_ok_and(|m| m.is_symlink());
        // A link cannot carry the line that keeps the skill from starting by itself in a unit.
        let held = checkout == Checkout::Unit && skill::typed_only(name, checkout);
        if linked && !held && source.join(name).is_dir() {
            if is_link && std::fs::read_link(&at)? == source_link(name) {
                continue;
            }
            std::fs::create_dir_all(&base)?;
            remove(&at)?;
            std::os::unix::fs::symlink(source_link(name), &at)
                .with_context(|| format!("cannot link {}", at.display()))?;
            written.push(format!("{dir}/{name}"));
            continue;
        }
        // A link left by a development run must not be written through into the source.
        if is_link {
            remove(&at)?;
        }
        let file = at.join("SKILL.md");
        let wanted = skill::file_for_session(name, text, checkout);
        if std::fs::read_to_string(&file).ok().as_deref() == Some(wanted.as_str()) {
            continue;
        }
        std::fs::create_dir_all(file.parent().context("a skill has no directory")?)?;
        std::fs::write(&file, wanted)
            .with_context(|| format!("cannot write {}", file.display()))?;
        written.push(format!("{dir}/{name}/SKILL.md"));
    }
    let mut stale = Vec::new();
    for entry in std::fs::read_dir(&base)? {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if !skills.iter().any(|(n, _)| *n == name) && written_by_ns(&path, &name)? {
            stale.push((name.into_owned(), path));
        }
    }
    if !stale.is_empty() {
        // Asked where the folder really is, which a link or a submodule can put outside `root`'s own
        // list of files.
        match vcs::get().workspace_files_list(&base.canonicalize()?) {
            Ok(committed) => {
                stale.retain(|(name, _)| !committed.iter().any(|f| Path::new(f).starts_with(name)))
            }
            Err(e) => {
                eprintln!("ns: left the skills of an earlier ns in {dir}, for it is not known whether they are committed: {e:#}");
                stale.clear();
            }
        }
    }
    for (_, path) in &stale {
        remove(path)?;
    }
    Ok(Synced {
        harness: kind,
        dir: dir.to_string(),
        written,
        removed: stale
            .iter()
            .map(|(name, _)| format!("{dir}/{name}"))
            .collect(),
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

/// The coding standards of its own that an earlier `ns` wrote beside the skills.
const STANDARDS_RETIRED: &str = "ns-coding-standards.md";

/// Whether the entry `path` of a skills directory is what `ns` wrote for skill `name`, which it does
/// not write here now. A copy of a skill it still has is known by its name alone, and one of a
/// skill it renamed by its text, for its old name is anyone's to use.
fn written_by_ns(path: &Path, name: &str) -> Result<bool> {
    let kind = path.symlink_metadata()?.file_type();
    if name == STANDARDS_RETIRED {
        return Ok(kind.is_file());
    }
    let retired = retired_skill::name_is(name);
    if !retired && !skill::embedded().iter().any(|(n, _)| *n == name) {
        return Ok(false);
    }
    if kind.is_symlink() {
        // The folder went when the skill was renamed. One that is there is the repository's own.
        return Ok(std::fs::read_link(path)? == source_link(name) && !(retired && path.exists()));
    }
    if !kind.is_dir() {
        return Ok(false);
    }
    for entry in std::fs::read_dir(path)? {
        if entry?.file_name() != "SKILL.md" {
            return Ok(false);
        }
    }
    if !retired {
        return Ok(true);
    }
    match std::fs::read(path.join("SKILL.md")) {
        Ok(text) => Ok(retired_skill::text_is(
            name,
            &String::from_utf8_lossy(&text),
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// Where the link a development run makes for skill `name` points.
fn source_link(name: &str) -> PathBuf {
    Path::new("../../skills").join(name)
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
