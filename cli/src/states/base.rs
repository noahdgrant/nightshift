//! The commit a unit's change is judged from. A session in the workspace can move the recorded
//! base, so nothing is judged from it: the base is worked out from the base branch as the remote
//! has it, and a recorded base that is no commit of that branch is refused.

use std::num::NonZeroUsize;
use std::path::Path;

use anyhow::{Context as _, Result};
use serde_json::json;

use super::Context;
use crate::runlog::{self, Entry, RunLog};
use crate::state::State;
use crate::vcs::Vcs;

pub(super) const UNCHECKED_HOLD: &str =
    "there was no base branch to check the unit's recorded base against, for the remote names \
     none, so a person merges it";

const UNCHECKED_WHY: &str = "the remote names no base branch to check the recorded base against";

/// How each `ns` began [`UNCHECKED_HOLD`], for the run log keeps the words of an older one.
const UNCHECKED_BEGINS: &str =
    "there was no base branch to check the unit's recorded base against, ";

/// What each `ns` wrote in [`UNCHECKED_WHY`], for the same reason.
const UNCHECKED_SAYS: &str = "no base branch to check the recorded base against";

pub(super) enum Base {
    /// Where the unit's branch leaves the base branch as the remote has it now, so that the diff
    /// holds all a change request would merge, whatever the recorded base says.
    OfBranch {
        fork: String,
        tip: String,
    },
    Unchecked(String),
}

impl Base {
    pub(super) fn commit(self) -> String {
        match self {
            Base::OfBranch { fork: commit, .. } | Base::Unchecked(commit) => commit,
        }
    }
}

pub(super) fn judged(ctx: &Context, state: State, head: &str) -> Result<Base> {
    let dir = &ctx
        .workspace
        .as_ref()
        .context("a unit was to be judged with no workspace")?
        .path;
    let root = ctx.vcs.root_find(&ctx.from)?;
    let recorded = ctx.vcs.workspace_base_find(dir)?;
    let Some(tip) = ctx.vcs.base_fetch(&root)? else {
        // Logged, for the base branch may be there again by the time `ship` looks.
        refuse(ctx, &root, state, &recorded, UNCHECKED_WHY)?;
        return Ok(Base::Unchecked(recorded));
    };
    recorded_check(ctx, &root, state, dir, &recorded, &tip)?;
    let fork = ctx.vcs.fork_find(dir, head, &tip)?;
    Ok(Base::OfBranch { fork, tip })
}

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
         started from commits that were not pushed or from another branch, or the base branch was \
         rewritten",
    )
}

/// Ends only the showing of an earlier refusal: what `ship` holds the unit for does not read it.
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

/// From then on `ship` holds the unit for a person (see [`refusals_list`]), though the recorded
/// base may be put right since.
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

/// Why a person merges `head`, for each refused base.
pub(super) fn refusals_list(
    vcs: &dyn Vcs,
    root: &Path,
    dir: &Path,
    id: &str,
    base: &str,
    head: &str,
) -> Result<Vec<String>> {
    let refused = refused_find(vcs, root, dir, id, base)?.into_iter();
    Ok(refused
        .map(|refused| {
            let along = along_count(vcs, dir, base, &refused, head);
            refused_hold(&refused, along)
        })
        .collect())
}

/// Leaves out a refused base that `base`, a commit of the base branch, holds: it was pushed since,
/// as the commits of the main checkout a unit started from may be.
fn refused_find(
    vcs: &dyn Vcs,
    root: &Path,
    dir: &Path,
    id: &str,
    base: &str,
) -> Result<Vec<String>> {
    let mut stand = Vec::new();
    for refused in RunLog::open(vcs, root)?.bases_refused(id)? {
        if !vcs.commit_contains(dir, base, &refused)? {
            stand.push(refused);
        }
    }
    Ok(stand)
}

/// How many commits of `head` are there only for the unit started from `refused`. `None` when
/// `head` no longer holds `refused` itself, as after a rebase, or git cannot tell.
fn along_count(
    vcs: &dyn Vcs,
    dir: &Path,
    base: &str,
    refused: &str,
    head: &str,
) -> Option<NonZeroUsize> {
    if !vcs.commit_contains(dir, head, refused).ok()? {
        return None;
    }
    let along = vcs.commits_only_list(dir, refused, &[base]).ok()?;
    NonZeroUsize::new(along.len())
}

pub(super) fn refused(
    ctx: &Context,
    root: &Path,
    dir: &Path,
    id: &str,
    base: &Base,
) -> Result<bool> {
    match base {
        Base::OfBranch { fork, .. } => {
            Ok(!refused_find(ctx.vcs.as_ref(), root, dir, id, fork)?.is_empty())
        }
        Base::Unchecked(_) => Ok(true),
    }
}

const REFUSED: &str = "the unit's recorded base was ";

/// How each `ns` began [`refused_hold`]: an older one ended there.
fn refused_begins(refused: &str) -> String {
    format!(
        "{REFUSED}{refused}, which is not a commit of the base branch, so a \
         person merges it"
    )
}

/// Whether both refuse one commit, whatever else they say of it.
pub(super) fn refusal_same(one: &str, other: &str) -> bool {
    let refused = |why: &str| {
        let (refused, _) = why.strip_prefix(REFUSED)?.split_once(',')?;
        Some(refused.to_string())
    };
    refused(one).is_some_and(|commit| refused(other) == Some(commit))
}

/// `along` is how many commits merge with the unit's own.
fn refused_hold(refused: &str, along: Option<NonZeroUsize>) -> String {
    let (holds, them) = match along.map(NonZeroUsize::get) {
        Some(1) => ("also holds the commit".to_string(), "it"),
        Some(n) => (format!("also holds the {n} commits"), "them"),
        None => ("may also hold commits".to_string(), "them"),
    };
    format!(
        "{}: the change request {holds} between the base branch and that start, and merging or \
         approving the unit merges {them} as well",
        refused_begins(refused)
    )
}

/// The refusals of the unit, each with what else an approval merges, as far as the run log tells.
pub fn refusals_noted(log: &RunLog, id: &str) -> Result<Vec<String>> {
    let entries = log.entries_of(id)?;
    if let Some(holds) = log.holds_last(id)? {
        let refused: Vec<&str> = entries
            .iter()
            .filter_map(|e| e.base_refused.text())
            .collect();
        let noted = holds.into_iter().filter_map(|hold| {
            if hold.starts_with(UNCHECKED_BEGINS) {
                return Some(unchecked_noted(&hold));
            }
            let of = refused
                .iter()
                .find(|r| hold.starts_with(&refused_begins(r)))?;
            // An older `ns` did not say what merges along.
            let older = hold == refused_begins(of);
            Some(if older { refused_hold(of, None) } else { hold })
        });
        return Ok(noted.collect());
    }
    let mut stand = Vec::new();
    for entry in &entries {
        let Some(refused) = entry.base_refused.text() else {
            continue;
        };
        if log.base_refusal_stands(id, refused)? == Some(true) {
            stand.push(if unchecked(entry) {
                unchecked_noted(UNCHECKED_HOLD)
            } else {
                refused_hold(refused, None)
            });
        }
    }
    Ok(stand)
}

fn unchecked_noted(hold: &str) -> String {
    format!(
        "{hold}: the change request may also hold commits that are not the unit's own, and merging \
         or approving the unit merges them as well"
    )
}

/// Whether a refusal says only that there was no base branch to check the commit against.
fn unchecked(refusal: &Entry) -> bool {
    let why = refusal.why.as_deref();
    why.is_some_and(|why| why.contains(UNCHECKED_SAYS))
}

/// The holds of [`refusals_list`] and [`UNCHECKED_HOLD`] as far as the run log tells, for a caller
/// that may not ask the remote. An earlier base that was refused and that `recorded` holds has
/// reached the base branch since, but one that is still recorded has not been put right.
pub(super) fn refusals_logged(
    vcs: &dyn Vcs,
    root: &Path,
    dir: &Path,
    id: &str,
    recorded: &str,
) -> Result<Vec<String>> {
    let mut holds: Vec<(String, String)> = Vec::new();
    // Also a commit whose hold has ended, for it may be refused again.
    let mut seen: Vec<String> = Vec::new();
    for entry in RunLog::open(vcs, root)?.entries_of(id)? {
        let rechecked = entry.base_rechecked.as_deref();
        if entry.passed == Some(true) {
            holds.retain(|(refused, _)| rechecked != Some(refused.as_str()));
        } else if let Some(refused) = entry.base_refused.text().or(rechecked) {
            let why = if unchecked(&entry) {
                UNCHECKED_HOLD.to_string()
            } else {
                refused_hold(refused, None)
            };
            seen.push(refused.to_string());
            holds.push((refused.to_string(), why));
        } else if let Some(why) = entry.not_merged.text() {
            // `ship` asked the remote, and it gives a refusal before any other reason.
            let of_none = |why: &str| why.starts_with(UNCHECKED_BEGINS);
            if of_none(why) {
                let said = holds.iter_mut().filter(|(_, why)| of_none(why));
                said.for_each(|(_, said)| *said = why.to_string());
                let last = seen.last().cloned().unwrap_or_default();
                holds.push((last, why.to_string()));
            } else if let Some(refused) = seen.iter().find(|r| why.starts_with(&refused_begins(r)))
            {
                // What `ship` said of this commit knows how many commits there are.
                holds.retain(|(of, why)| of != refused && !of_none(why));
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
