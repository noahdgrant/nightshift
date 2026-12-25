//! The commit a unit's change is judged from. The recorded base is kept where a session in the
//! workspace can move it, so nothing is judged from it: the base is worked out from the base branch
//! as the remote has it, and a recorded base that is no commit of that branch is refused.

use std::path::Path;

use anyhow::{Context as _, Result};
use serde_json::json;

use super::Context;
use crate::runlog::{self, RunLog};
use crate::state::State;
use crate::vcs::Vcs;

/// Why a person must merge a unit whose base nothing could be held to.
pub(super) const UNCHECKED_HOLD: &str =
    "there was no base branch to check the unit's recorded base against, for the remote has none \
     or the main checkout is on no branch, so a person merges it";

/// The `why` of a recorded base refused because nothing could be held to it.
const UNCHECKED_WHY: &str =
    "the remote has no base branch to check the recorded base against, or the main checkout is on \
     no branch";

/// The commit a unit's change is judged from.
pub(super) enum Base {
    /// Where the unit's branch leaves the base branch as the remote has it now. What a change
    /// request would merge is then all in the diff, whatever the recorded base says.
    OfBranch {
        fork: String,
        /// The base branch's newest commit, as the remote has it.
        tip: String,
    },
    /// The recorded base, for the remote has no base branch or the main checkout is on none, so
    /// there is nothing to hold it to.
    Unchecked(String),
}

impl Base {
    pub(super) fn commit(self) -> String {
        match self {
            Base::OfBranch { fork: commit, .. } | Base::Unchecked(commit) => commit,
        }
    }
}

/// The base the unit's change, now the commit `head`, is judged from in `state`. A recorded base
/// that is no commit of the base branch is refused, and so is one there is no base branch to check
/// against.
pub(super) fn judged(ctx: &Context, state: State, head: &str) -> Result<Base> {
    let dir = &ctx
        .workspace
        .as_ref()
        .context("a unit was to be judged with no workspace")?
        .path;
    let root = ctx.vcs.root_find(&ctx.from)?;
    let recorded = ctx.vcs.workspace_base_find(dir)?;
    let Some(tip) = ctx.vcs.base_fetch(&root)? else {
        // Kept for a base branch that is there again by the time `ship` looks.
        refuse(ctx, &root, state, &recorded, UNCHECKED_WHY)?;
        return Ok(Base::Unchecked(recorded));
    };
    recorded_check(ctx, &root, state, dir, &recorded, &tip)?;
    let fork = ctx.vcs.fork_find(dir, head, &tip)?;
    Ok(Base::OfBranch { fork, tip })
}

/// Refuses `recorded`, the recorded base, when it is no commit of the base branch, whose newest
/// commit is `tip`.
pub(super) fn recorded_check(
    ctx: &Context,
    root: &Path,
    state: State,
    dir: &Path,
    recorded: &str,
    tip: &str,
) -> Result<()> {
    if ctx.vcs.commit_contains(dir, tip, recorded)? {
        return passed(ctx, root, state, recorded);
    }
    refuse(
        ctx,
        root,
        state,
        recorded,
        "the recorded base is not a commit of the base branch: a session moved it, or the unit \
         started from commits that were not pushed, or the base branch was rewritten",
    )
}

/// Prints and logs that `recorded`, the recorded base, passed a check after one that refused it, so
/// that the refusal is no longer shown. What `ship` holds the unit for does not read it.
fn passed(ctx: &Context, root: &Path, state: State, recorded: &str) -> Result<()> {
    let id = ctx.unit.to_string();
    let log = RunLog::open(ctx.vcs.as_ref(), root)?;
    if log.base_refusal_stands(&id, recorded)? != Some(true) {
        return Ok(());
    }
    let event = json!({
        "unit": id,
        "state": state.to_string(),
        "base_rechecked": recorded,
        "passed": true,
    });
    println!("{}", runlog::event_printed(&event));
    log.append(&event)
}

/// Prints and logs that `recorded`, the recorded base, is refused, and `why`. Once for each commit,
/// and as a `base_rechecked` when a check of it passed since.
/// From then on `ship` holds the unit for a person (see [`refusals_list`]), though the recorded base
/// may be put right since.
fn refuse(ctx: &Context, root: &Path, state: State, recorded: &str, why: &str) -> Result<()> {
    let id = ctx.unit.to_string();
    let log = RunLog::open(ctx.vcs.as_ref(), root)?;
    let state = state.to_string();
    let event = match log.base_refusal_stands(&id, recorded)? {
        Some(true) => return Ok(()),
        // No second `base_refused`: an approval given since the first would not count any more.
        Some(false) => json!({
            "unit": id, "state": state, "base_rechecked": recorded, "passed": false, "why": why,
        }),
        None => json!({ "unit": id, "state": state, "base_refused": recorded, "why": why }),
    };
    println!("{}", runlog::event_printed(&event));
    log.append(&event)
}

/// Why a person must merge the change of the unit `id` in `dir`, one sentence for each recorded base
/// that was refused and that `base`, a commit of the base branch, does not hold. One it holds was
/// pushed since, as the commits of the main checkout a unit started from may be.
pub(super) fn refusals_list(
    vcs: &dyn Vcs,
    root: &Path,
    dir: &Path,
    id: &str,
    base: &str,
) -> Result<Vec<String>> {
    let mut why = Vec::new();
    for refused in RunLog::open(vcs, root)?.bases_refused(id)? {
        if !vcs.commit_contains(dir, base, &refused)? {
            why.push(refused_hold(&refused));
        }
    }
    Ok(why)
}

/// Whether a recorded base of the unit was refused and that stands, `base` being what `judged` found.
pub(super) fn refused(
    ctx: &Context,
    root: &Path,
    dir: &Path,
    id: &str,
    base: &Base,
) -> Result<bool> {
    match base {
        Base::OfBranch { fork, .. } => {
            Ok(!refusals_list(ctx.vcs.as_ref(), root, dir, id, fork)?.is_empty())
        }
        Base::Unchecked(_) => Ok(true),
    }
}

/// The sentence for a recorded base that is no commit of the base branch.
fn refused_hold(refused: &str) -> String {
    format!(
        "the unit's recorded base was {refused}, which is not a commit of the base branch, so a \
         person merges it"
    )
}

/// The holds of [`refusals_list`] and [`UNCHECKED_HOLD`] that stand for the unit `id`, as far as the
/// run log tells, for a caller that may not ask the remote. `recorded` is the unit's recorded base:
/// an earlier one that was refused and that it holds has reached the base branch since, but one that
/// is still recorded has not been put right.
pub(super) fn refusals_logged(
    vcs: &dyn Vcs,
    root: &Path,
    dir: &Path,
    id: &str,
    recorded: &str,
) -> Result<Vec<String>> {
    let mut holds: Vec<(String, String)> = Vec::new();
    // Every commit refused so far, also one whose hold has ended, for it may be refused again.
    let mut seen: Vec<String> = Vec::new();
    for event in RunLog::open(vcs, root)?.events()? {
        if event["unit"] != id {
            continue;
        }
        if event["passed"] == true {
            holds.retain(|(refused, _)| event["base_rechecked"] != *refused);
        } else if let Some(refused) = event["base_refused"]
            .as_str()
            .or(event["base_rechecked"].as_str())
        {
            let why = if event["why"] == UNCHECKED_WHY {
                UNCHECKED_HOLD.to_string()
            } else {
                refused_hold(refused)
            };
            seen.push(refused.to_string());
            holds.push((refused.to_string(), why));
        } else if let Some(why) = event["not_merged"].as_str() {
            // `ship` asked the remote, and it gives a refusal before any other reason.
            if why == UNCHECKED_HOLD {
                let last = seen.last().cloned().unwrap_or_default();
                holds.push((last, why.to_string()));
            } else if let Some(refused) = seen.iter().find(|r| why == refused_hold(r)) {
                holds.retain(|(_, why)| why != UNCHECKED_HOLD);
                holds.push((refused.clone(), why.to_string()));
            } else {
                holds.clear();
            }
        }
    }
    let mut stand: Vec<String> = Vec::new();
    for (refused, why) in holds {
        let reached = refused != recorded && vcs.commit_contains(dir, recorded, &refused)?;
        if !reached && !stand.contains(&why) {
            stand.push(why);
        }
    }
    Ok(stand)
}
