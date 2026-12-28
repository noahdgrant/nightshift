use std::path::Path;

use anyhow::{bail, Result};

use super::Context;
use crate::escapes;
use crate::finding_outcomes;
use crate::forge::ChangeState;
use crate::state::Outcome;
use crate::vcs::Vcs;
use crate::workspace;

/// Once the unit's change request has merged, brings the main checkout up to date, removes
/// the unit's workspace and its branch, and forgets workspaces whose directory is gone. A change
/// request still open is the human's to merge, so its workspace stays, and so does one with work
/// the change request does not hold. Before it removes anything it keeps what came of the findings of
/// the unit's reviews, and what the retrospective could not, as when the forge did not answer.
pub fn run(ctx: &mut Context) -> Result<Outcome> {
    match merged_clean_up(ctx)? {
        CleanUp::Open | CleanUp::Removed => Ok(Outcome::Pass),
        CleanUp::Kept(why) => bail!("the workspace was kept: {why}"),
    }
}

/// Says that the change request of `unit` at `url` is closed, and how to go on.
pub fn closed_say(unit: &str, url: &str) -> String {
    format!(
        "the change request {url} was closed without merging: reopen it, then run `ns unit run \
         {unit}`, or start over with `ns unit run {unit} --fresh`, which deletes the unit's \
         workspace and branch"
    )
}

/// What `merged_clean_up` did.
#[derive(Debug, PartialEq)]
pub enum CleanUp {
    /// The change request is still open, so nothing was removed.
    Open,
    /// The workspace and branch are gone.
    Removed,
    /// The change request merged, but the workspace holds work it does not, which this says.
    Kept(String),
}

/// Does what `run` does. Safe to repeat: a workspace or branch already gone is not an error.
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
        // Checked here, just before the removal, so no caller can skip it, and a commit made since a
        // caller last looked, such as during the retrospective, is not deleted with the branch.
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

/// Says what work the workspace at `path` holds that a change request whose head is `head` does
/// not: uncommitted changes, or commits not on the forge. `None` when it holds none.
pub fn unsaved_work_find(vcs: &dyn Vcs, path: &Path, head: &str) -> Result<Option<String>> {
    let changes = vcs.workspace_changes_list(path)?;
    if !changes.is_empty() {
        return Ok(Some(format!("uncommitted changes: {}", changes.join(", "))));
    }
    let at = vcs.workspace_head_find(path)?;
    // A workspace behind the change request, which the forge moved itself, holds nothing unsaved.
    if !vcs.commit_contains(path, head, &at)? {
        return Ok(Some(format!(
            "commits not on the forge: the workspace is at {at}, the change request at {head}"
        )));
    }
    Ok(None)
}
