use std::path::Path;

use anyhow::{bail, Result};

use super::Context;
use crate::escapes;
use crate::finding_outcomes;
use crate::forge::ChangeState;
use crate::state::Outcome;
use crate::vcs::Vcs;
use crate::workspace;

pub fn run(ctx: &mut Context) -> Result<Outcome> {
    match merged_clean_up(ctx)? {
        CleanUp::Open | CleanUp::Removed => Ok(Outcome::Pass),
        CleanUp::Kept(why) => bail!("the workspace was kept: {why}"),
    }
}

pub fn closed_say(unit: &str, url: &str) -> String {
    format!(
        "the change request {url} was closed without merging: reopen it, then run `ns unit run \
         {unit}`, or start over with `ns unit run {unit} --fresh`, which deletes the unit's \
         workspace and branch"
    )
}

#[derive(Debug, PartialEq)]
pub enum CleanUp {
    Open,
    Removed,
    Kept(String),
}

/// Safe to repeat: a workspace or branch already gone is not an error.
pub fn merged_clean_up(ctx: &mut Context) -> Result<CleanUp> {
    let root = ctx.vcs.root_find(&ctx.from)?;
    let unit = ctx.unit.to_string();
    let wanted = workspace::locate(&root, &unit)?;
    let cr = match ctx.forge.change_request_get(&root, &wanted.branch)? {
        None => bail!("the unit has no change request to clean up after"),
        Some(cr) => match cr.state {
            ChangeState::Open => return Ok(CleanUp::Open),
            ChangeState::Closed => bail!(closed_say(&unit, &cr.url)),
            ChangeState::Merged => cr,
        },
    };
    // The last chance: the build summary and the reviews go with the workspace, and nothing looks at
    // the unit again.
    escapes::last_keep(ctx, &root, &unit, &cr, &wanted.path);
    if wanted.path.exists() {
        finding_outcomes::last_keep(ctx.vcs.as_ref(), &root, &unit, &wanted.path);
        if let Some(why) = unsaved_work_find(ctx.vcs.as_ref(), &wanted.path, &cr.head)? {
            return Ok(CleanUp::Kept(why));
        }
    }
    ctx.vcs.root_update(&root)?;
    workspace::remove(ctx.vcs.as_ref(), &ctx.from, &unit)?;
    ctx.workspace = None;
    ctx.vcs.branch_delete(&root, &wanted.branch)?;
    // A workspace whose directory was deleted by hand is still recorded until it is pruned.
    ctx.vcs.workspaces_prune(&root)?;
    Ok(CleanUp::Removed)
}

pub fn unsaved_work_find(vcs: &dyn Vcs, path: &Path, head: &str) -> Result<Option<String>> {
    let changes = vcs.workspace_changes_list(path)?;
    if !changes.is_empty() {
        return Ok(Some(format!("uncommitted changes: {}", changes.join(", "))));
    }
    let at = vcs.workspace_head_find(path)?;
    if !vcs.commit_contains(path, head, &at)? {
        return Ok(Some(format!(
            "commits not on the forge: the workspace is at {at}, the change request at {head}"
        )));
    }
    Ok(None)
}
