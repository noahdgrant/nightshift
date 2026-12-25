//! What a unit does when the base branch moved before `build`, `verify` or `review` starts: its
//! branch is rebased first, so the state works against the base it will merge into.

use std::path::Path;

use anyhow::{Context as _, Result};
use serde_json::json;

use super::{
    base as judged_base,
    passed::{self as judged, Carried},
    resolution, review, ship, verdict, Context, Done, Facts, BUILT_SNAPSHOT,
};
use crate::artifact;
use crate::checks;
use crate::runlog::{self, RunLog};
use crate::state::{Outcome, State};
use crate::vcs::{Conflict, OnConflict, Rebase, Unfinished, Vcs};

/// How the rebase of a unit went, as the `rebase` event says it.
#[derive(Clone, Copy)]
enum Went {
    Clean,
    Conflict,
    /// Nothing was rebased, for this reason, and the new base is left to `ship`.
    Skipped(&'static str),
}

/// The base a unit is rebased onto, and the one recorded before.
struct Moved {
    onto: String,
    base: String,
}

/// What of the workspace is as the last build left it, which `verify` and `review` are held to.
#[derive(Clone, Copy)]
enum Built {
    /// All of it.
    Workspace,
    /// The branch's commit. What is not committed came later, as from a check that died, which its
    /// next run puts back.
    Head,
    /// Neither, so it must not pass for the build's after a rebase.
    Neither,
}

/// Brings a unit about to start `state` onto a base branch that moved since the unit's base was
/// recorded, and returns how the state ends when the unit must go back to `build` before it runs:
/// the rebase conflicted, or the repository's checks failed on the rebased head, which `verify` and
/// `review` must not judge before they pass. `None` when the state is to run: after a clean rebase,
/// when the base has not moved, and for a state that does not work against the base.
///
/// `build` runs the checks on what it leaves, so none run before it. Work that is not committed
/// goes along, and a rebase a stopped session left unfinished is finished first, whether the base
/// moved or not.
///
/// The recorded base moves last, so a run stopped on the way does again what is left.
pub fn before(ctx: &Context, state: State) -> Result<Option<Done>> {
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
        .context("a unit was to be rebased with no workspace")?
        .path;
    let id = &ctx.unit.to_string();
    let vcs = ctx.vcs.as_ref();
    let root = vcs.root_find(&ctx.from)?;
    vcs.workspace_changes_restore(dir)?;
    let unfinished = vcs.workspace_rebasing(dir)?;
    let base = vcs.workspace_base_find(dir)?;
    // A base ahead of the remote's, as one with commits not pushed, has not been moved past.
    let tip = vcs.base_fetch(&root)?;
    if let Some(tip) = &tip {
        // Before a rebase moves the recorded base, and with it what a session did to it.
        judged_base::recorded_check(ctx, &root, state, dir, &base, tip)?;
    }
    // Not the recorded base, which a session can move, once there is a base branch.
    let onto = tip.clone().unwrap_or_else(|| base.clone());
    let newer = match tip {
        Some(tip) if !vcs.commit_contains(dir, &base, &tip)? => Some(tip),
        Some(_) | None => None,
    };
    if newer.is_none() && unfinished.is_none() {
        return Ok(None);
    }
    let mut moved = Moved {
        onto: newer.unwrap_or_else(|| base.clone()),
        base,
    };
    let told = (!judges)
        .then(|| verdict::evidence_ending_in(dir, id, verdict::Verdict::Fail))
        .flatten();
    // Read before the work that is not committed goes into commits of its own.
    let head = vcs.workspace_head_find(dir)?;
    let conflicted = |moved: &Moved, conflicts: Vec<Conflict>, left| -> Result<Option<Done>> {
        ship::conflict_leave(ctx, dir, id, &head, &moved.onto, &conflicts, left)?;
        if let Some(told) = &told {
            let conflict = artifact::read(dir, id, "evidence.md")?;
            evidence_join(dir, id, &conflict, told)?;
        }
        event_log(ctx, &root, id, state, Went::Conflict, moved)?;
        Ok(Some(Done {
            outcome: Outcome::Conflict,
            facts: Facts {
                conflicts: Some(conflicts),
                ..Facts::default()
            },
        }))
    };
    if let Some(unfinished) = &unfinished {
        if let Rebase::Conflict(conflicts) = vcs.workspace_rebase_continue(dir)? {
            moved.onto = unfinished_onto(vcs, dir, unfinished, &moved)?;
            return conflicted(&moved, conflicts, OnConflict::Keep);
        }
        vcs.workspace_changes_restore(dir)?;
    }
    // The branch is there already when a build rebased it, or a run was stopped after it did.
    let there = vcs.workspace_contains(dir, &moved.onto)?;
    let built = if judges {
        built_find(vcs, dir, id, there || unfinished.is_some())?
    } else {
        Built::Neither
    };
    if !there {
        let left = if vcs.workspace_changes_list(dir)?.is_empty() {
            OnConflict::Abort
        } else if vcs.workspace_changes_record(dir)? {
            OnConflict::Keep
        } else {
            event_log(ctx, &root, id, state, Went::Skipped("uncommitted"), &moved)?;
            return Ok(None);
        };
        let rebased = vcs.workspace_rebase(dir, &moved.onto, left);
        // Before an error is returned too. A rebase that stays unfinished keeps its commits.
        vcs.workspace_changes_restore(dir)?;
        if let Rebase::Conflict(conflicts) = rebased? {
            return conflicted(&moved, conflicts, left);
        }
    }
    if !there || unfinished.is_some() {
        if let Some(told) = told
            .as_ref()
            .filter(|_| resolution::conflict_pending(dir, id))
        {
            let gone = "The unit has since been rebased onto the base branch with no conflict \
                        left, so there is none left to resolve.";
            evidence_join(dir, id, gone, told)?;
        }
    }
    let rebased = vcs.workspace_head_find(dir)?;
    // Before the checks, during which the run may be stopped.
    let (made, both) = (judged::Made::ByRebase, [head.as_str(), &rebased]);
    let log = RunLog::open(vcs, &root)?;
    // Nothing holds for a commit nothing judged, as before the first verification.
    let same = log.judged(id)?.bases.contains_key(&head)
        && match judged::carry(ctx, &root, dir, state, made, both, Some(&onto))? {
            Carried::Yes => true,
            Carried::No(why) => {
                eprintln!("ns: the unit's branch is judged again at {rebased}: {why}");
                false
            }
        };
    built_keep(vcs, dir, id, built)?;
    let passed = !judges || ship::rebased_check(ctx, &root, dir, id)?;
    // The build took its snapshot after the checks too, with whatever they left.
    built_keep(vcs, dir, id, built)?;
    vcs.workspace_base_set(dir, &moved.onto)?;
    // Work no review has seen stays unseen: the next review then reads the whole change.
    if same && review::saw(dir, id, &head) {
        review::seen_rebased(vcs, dir, id, &rebased)?;
    }
    event_log(ctx, &root, id, state, Went::Clean, &moved)?;
    Ok((!passed).then(|| Outcome::Fail.into()))
}

/// The base the build that finishes `unfinished` is judged against: the commit it goes onto, which
/// may be behind the base branch by now. A session may also have rebased onto a commit that is no
/// newer base, as to squash its own commits; the recorded base then stays.
fn unfinished_onto(
    vcs: &dyn Vcs,
    dir: &Path,
    unfinished: &Unfinished,
    moved: &Moved,
) -> Result<String> {
    Ok(match &unfinished.onto {
        Some(onto)
            if vcs.commit_contains(dir, &moved.onto, onto)?
                && vcs.commit_contains(dir, onto, &moved.base)? =>
        {
            onto.clone()
        }
        Some(_) | None => moved.base.clone(),
    })
}

/// What of the workspace is as the last build left it. `rebased` says that a rebase moved it since,
/// so its snapshot tells nothing and its commit is taken for the build's.
fn built_find(vcs: &dyn Vcs, dir: &Path, id: &str, rebased: bool) -> Result<Built> {
    if rebased {
        return Ok(if vcs.workspace_changes_list(dir)?.is_empty() {
            Built::Workspace
        } else {
            Built::Head
        });
    }
    let built = artifact::read(dir, id, BUILT_SNAPSHOT).unwrap_or_default();
    let commit = vcs.workspace_head_find(dir)?;
    let head = built == vcs.commit_snapshot(dir, &commit)?;
    // Files as the build left them say nothing of a branch that something else has moved.
    let kept = head || checks::passed_on(dir, id, &commit)?;
    Ok(if kept && built == vcs.workspace_snapshot(dir)? {
        Built::Workspace
    } else if head {
        Built::Head
    } else {
        Built::Neither
    })
}

/// Takes what `built` names, as it is now, for what the last build left.
fn built_keep(vcs: &dyn Vcs, dir: &Path, id: &str, built: Built) -> Result<()> {
    let snapshot = match built {
        Built::Workspace => vcs.workspace_snapshot(dir)?,
        Built::Head => vcs.commit_snapshot(dir, "HEAD")?,
        Built::Neither => return Ok(()),
    };
    artifact::write(dir, id, BUILT_SNAPSHOT, &snapshot)?;
    Ok(())
}

/// What stands between a conflict and what the build was told before it.
const ALREADY_TOLD: &str =
    "# What the build was already told\n\nIt was stopped before it ended, so \
                            this may not be fixed yet.";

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
    let (first, told) = (body(first), body(told));
    // Said again on each resume, the same conflict would pile up.
    let told = told.strip_prefix(&first).unwrap_or(&told).trim_start();
    let told = told.strip_prefix(ALREADY_TOLD).unwrap_or(told).trim();
    if told.is_empty() {
        artifact::write(
            dir,
            id,
            "evidence.md",
            &format!("{first}\n{}\n", verdict::FAIL_LINE),
        )?;
        return Ok(());
    }
    let text = format!(
        "{first}\n\n{ALREADY_TOLD}\n\n{told}\n{}\n",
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
