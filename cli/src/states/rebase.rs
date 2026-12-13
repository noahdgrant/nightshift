//! What a resumed unit does when the base branch moved while it was stopped: its branch is
//! rebased first, so `build`, `verify` and `review` work against the base it will merge into.

use std::path::Path;

use anyhow::{Context as _, Result};
use serde_json::json;

use super::{resolution, review, ship, verdict, Context, Done, Facts, BUILT_SNAPSHOT};
use crate::artifact;
use crate::runlog::{self, RunLog};
use crate::state::{Outcome, State};
use crate::vcs::Rebase;

/// How the rebase of a resumed unit went, as the `rebase` event says it.
#[derive(Clone, Copy)]
enum Went {
    Clean,
    Conflict,
    /// Nothing was rebased, for this reason, and the new base is left to `ship`.
    Skipped(&'static str),
}

/// A base branch that moved since the unit's base was recorded.
struct Moved {
    onto: String,
    base: String,
}

/// Brings a unit resumed in `state` onto a base branch that moved since the unit's base was
/// recorded, and returns how the state ends when the unit must go back to `build` before it runs:
/// the rebase conflicted, or the repository's checks failed on the rebased head, which `verify` and
/// `review` must not judge before they pass. `None` when the state is to run: after a clean rebase,
/// when the base has not moved, and for a state that does not work against the base.
///
/// `build` runs the checks on what it leaves, so none run before it. A workspace that holds work not
/// committed, or a rebase a session left unfinished, is not touched.
///
/// The recorded base moves last, so a run stopped on the way does again what is left.
pub fn resumed(ctx: &Context, state: State) -> Result<Option<Done>> {
    let judges = match state {
        State::Build => false,
        State::Verify | State::Review => true,
        State::Setup
        | State::Ship
        | State::Retrospective
        | State::CleanUp
        | State::Done
        | State::Stuck => return Ok(None),
    };
    let dir = &ctx
        .workspace
        .as_ref()
        .context("a unit was resumed with no workspace")?
        .path;
    let id = &ctx.unit.to_string();
    let vcs = ctx.vcs.as_ref();
    let root = vcs.root_find(&ctx.from)?;
    let Some(onto) = vcs.base_fetch(&root)? else {
        return Ok(None);
    };
    let base = vcs.workspace_base_find(dir)?;
    // A base ahead of the remote's, as one with commits not pushed, has not been moved past.
    if vcs.commit_contains(dir, &base, &onto)? {
        return Ok(None);
    }
    let moved = Moved { onto, base };
    let log = |went| event_log(ctx, &root, id, state, went, &moved);
    if vcs.workspace_rebasing(dir)? {
        log(Went::Skipped("rebasing"))?;
        return Ok(None);
    }
    // The branch is there already when a build rebased it, or a run was stopped after it did.
    let there = vcs.workspace_contains(dir, &moved.onto)?;
    if (judges || !there) && !vcs.workspace_changes_list(dir)?.is_empty() {
        log(Went::Skipped("uncommitted"))?;
        return Ok(None);
    }
    let told = (!judges)
        .then(|| verdict::evidence_ending_in(dir, id, verdict::Verdict::Fail))
        .flatten();
    let head = vcs.workspace_head_find(dir)?;
    // A check goes wrong on a workspace that is not as the build left it. One that was not so
    // before the rebase must not pass for it after.
    let built = judges && (there || built_kept(ctx, dir, id)?);
    if !there {
        if let Rebase::Conflict(conflicts) = vcs.workspace_rebase(dir, &moved.onto)? {
            ship::conflict_leave(ctx, dir, id, &moved.onto, &conflicts)?;
            if let Some(told) = told {
                let conflict = artifact::read(dir, id, "evidence.md")?;
                evidence_join(dir, id, &conflict, &told)?;
            }
            log(Went::Conflict)?;
            return Ok(Some(Done {
                outcome: Outcome::Conflict,
                facts: Facts {
                    conflicts: Some(conflicts),
                    ..Facts::default()
                },
            }));
        }
        if let Some(told) = told.filter(|_| resolution::conflict_pending(dir, id)) {
            let gone = "The base branch moved again, and the unit was rebased onto it with no \
                        conflict, so there is none left to resolve.";
            evidence_join(dir, id, gone, &told)?;
        }
    }
    if built {
        built_keep(ctx, dir, id)?;
    }
    let passed = !judges || ship::rebased_check(ctx, &root, dir, id)?;
    if built {
        // The build took its snapshot after the checks too, with whatever they left.
        built_keep(ctx, dir, id)?;
    }
    vcs.workspace_base_set(dir, &moved.onto)?;
    // Work no review has seen stays unseen: the next review then reads the whole change.
    if review::saw(dir, id, &head) {
        review::seen_rebased(vcs, dir, id)?;
    }
    log(Went::Clean)?;
    Ok((!passed).then(|| Outcome::Fail.into()))
}

/// Whether the workspace is as the last build left it.
fn built_kept(ctx: &Context, dir: &Path, id: &str) -> Result<bool> {
    let snapshot = ctx.vcs.workspace_snapshot(dir)?;
    Ok(artifact::read(dir, id, BUILT_SNAPSHOT).is_ok_and(|built| built == snapshot))
}

/// Takes the workspace as it is now for what the last build left.
fn built_keep(ctx: &Context, dir: &Path, id: &str) -> Result<()> {
    artifact::write(dir, id, BUILT_SNAPSHOT, &ctx.vcs.workspace_snapshot(dir)?)?;
    Ok(())
}

/// Writes evidence for `build` that says `first` and then `told`, what it was already told to fix
/// and may not have fixed yet.
fn evidence_join(dir: &Path, id: &str, first: &str, told: &str) -> Result<()> {
    let body = |text: &str| {
        let lines: Vec<&str> = text
            .lines()
            .filter(|l| !verdict::is_verdict_line(l))
            .collect();
        lines.join("\n").trim().to_string()
    };
    let text = format!(
        "{}\n\n# What the build was already told\n\nIt was stopped before it ended, so this may \
         not be fixed yet.\n\n{}\n{}\n",
        body(first),
        body(told),
        verdict::FAIL_LINE
    );
    artifact::write(dir, id, "evidence.md", &text)?;
    Ok(())
}

/// Prints and logs what became of the unit's branch, so a reader of the run log sees why its base
/// moved before `ship`, or why it did not.
fn event_log(
    ctx: &Context,
    root: &Path,
    id: &str,
    state: State,
    went: Went,
    moved: &Moved,
) -> Result<()> {
    let mut event = json!({
        "unit": id,
        "state": state.to_string(),
        "rebase": match went {
            Went::Clean => "clean",
            Went::Conflict => "conflict",
            Went::Skipped(_) => "skipped",
        },
        "onto": moved.onto,
        "base": moved.base,
    });
    if let Went::Skipped(why) = went {
        event["why"] = why.into();
    }
    println!("{}", runlog::event_printed(&event));
    RunLog::open(ctx.vcs.as_ref(), root)?.append(&event)
}
