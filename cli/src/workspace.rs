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
        let start = match base {
            Some(base) => Some(base.to_string()),
            // It is checked out as it is, and needs no remote.
            None if vcs.branch_is_here(&root, &wt.branch) => None,
            None => start_find(vcs, &root, unit)?,
        };
        vcs.workspace_create(&root, &wt.path, &wt.branch, start.as_deref())?;
    }
    // The skills are not committed, so the workspace has none until they are written.
    sync::run(&wt.path, &manifest::pin_read(&wt.path)?.harness)?;
    Ok(wt)
}

/// Where a new unit starts: the base branch's newest commit, whatever the main checkout is on, for
/// what starts elsewhere merges commits that are not the unit's. `None` when the remote has no base
/// branch.
fn start_find(vcs: &dyn Vcs, root: &Path, unit: &str) -> Result<Option<String>> {
    if vcs.origin_address_get(root)?.is_none() {
        return Ok(None);
    }
    let tip = vcs.base_fetch(root).with_context(|| {
        format!(
            "unit {unit} starts from the base branch's newest commit, which could not be fetched"
        )
    })?;
    let Some(tip) = tip else {
        return Ok(None);
    };
    if let Some(left) = left_out_say(vcs, root, &tip) {
        eprintln!(
            "ns: unit {unit} starts from the base branch as the remote has it, without {left} not \
             on it"
        );
    }
    Ok(Some(tip))
}

/// Only for a notice, so a main checkout that git cannot compare, as one with no commit, has none.
fn left_out_say(vcs: &dyn Vcs, root: &Path, tip: &str) -> Option<String> {
    let left = vcs.commits_only_list(root, "HEAD", &[tip]).ok()?.len();
    // In a shallow clone a count could be too low, and a commit that the base branch has can seem
    // not to be on it.
    let counted = !vcs.history_is_cut(root).ok()?;
    match left {
        0 => None,
        1 if counted => Some("the 1 commit of the main checkout that is".to_string()),
        n if counted => Some(format!("the {n} commits of the main checkout that are")),
        _ => Some("any commits of the main checkout that are".to_string()),
    }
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
