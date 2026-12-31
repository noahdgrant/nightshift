use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::skill::Checkout;
use crate::vcs::Vcs;
use crate::{manifest, sync};

pub(crate) const BRANCH_PREFIX: &str = "ns/";

pub struct Workspace {
    pub path: PathBuf,
    pub branch: String,
}

pub fn check_unit_id(id: &str) -> Result<()> {
    let mut chars = id.chars();
    let ok = matches!(chars.next(), Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !ok {
        bail!("invalid unit id {id:?}: use lowercase letters, digits and dashes, starting with a letter or digit");
    }
    Ok(())
}

pub fn ensure(vcs: &dyn Vcs, from: &Path, unit: &str, base: Option<&str>) -> Result<Workspace> {
    check_unit_id(unit)?;
    let root = vcs.root_find(from)?;
    let wt = locate(&root, unit)?;
    if !wt.path.exists() {
        vcs.workspace_create(&root, &wt.path, &wt.branch, base)?;
    }
    // The skills are not committed, so the workspace has none until they are written.
    sync::run(&wt.path, &manifest::pin_read(&wt.path)?.harness)?;
    Ok(wt)
}

/// Keeps the branch, and refuses a workspace with uncommitted changes. Returns whether there was a
/// workspace to remove.
pub fn remove(vcs: &dyn Vcs, from: &Path, unit: &str) -> Result<bool> {
    check_unit_id(unit)?;
    let root = vcs.root_find(from)?;
    let wt = locate(&root, unit)?;
    if !wt.path.exists() {
        return Ok(false);
    }
    vcs.workspace_remove(&root, &wt.path)?;
    Ok(true)
}

pub fn discard(vcs: &dyn Vcs, from: &Path, unit: &str) -> Result<()> {
    check_unit_id(unit)?;
    let root = vcs.root_find(from)?;
    let wt = locate(&root, unit)?;
    if wt.path.exists() {
        vcs.workspace_discard(&root, &wt.path)?;
    }
    vcs.branch_delete(&root, &wt.branch)
}

pub fn locate(root: &Path, unit: &str) -> Result<Workspace> {
    Ok(Workspace {
        path: dir_find(root)?.join(unit),
        branch: format!("{BRANCH_PREFIX}{unit}"),
    })
}

pub(crate) fn dir_find(root: &Path) -> Result<PathBuf> {
    let name = root
        .file_name()
        .context("repository has no directory name")?;
    let mut dir = name.to_os_string();
    dir.push(".workspaces");
    let parent = root
        .parent()
        .context("repository has no parent directory")?;
    Ok(parent.join(dir))
}

pub fn checkout_find(vcs: &dyn Vcs, top: &Path) -> Result<Checkout> {
    let workspaces = dir_find(&vcs.root_find(top)?)?;
    Ok(if top.parent() == Some(workspaces.as_path()) {
        Checkout::Unit
    } else {
        Checkout::Own
    })
}

pub fn units_list(root: &Path) -> Result<Vec<u64>> {
    let dir = dir_find(root)?;
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", dir.display())),
    };
    let mut units = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        if let Some(unit) = entry.file_name().to_str().and_then(|n| n.parse().ok()) {
            units.push(unit);
        }
    }
    units.sort_unstable();
    Ok(units)
}

pub fn size(path: &Path) -> Result<u64> {
    // A link can lead out of the workspace, or back into it for ever.
    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("cannot read {}", path.display()))?;
    if !meta.is_dir() {
        return Ok(meta.len());
    }
    let mut total = 0_u64;
    for entry in std::fs::read_dir(path)? {
        total = total.saturating_add(size(&entry?.path())?);
    }
    Ok(total)
}
