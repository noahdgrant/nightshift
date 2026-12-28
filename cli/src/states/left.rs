//! Tells what a person changed in the workspace of a unit that is stuck or stopped from what the
//! sessions of `ns` left there. A review has its session undo what the build did not leave, and
//! `ship` publishes only commits, so either would go on without a person's work.

use std::path::Path;

use anyhow::Result;

use super::BUILT_SNAPSHOT;
use crate::artifact;
use crate::state::State;
use crate::vcs::Vcs;

/// The snapshot of the workspace as the last run that got stuck or was stopped left it.
pub const LEFT_SNAPSHOT: &str = "left.snapshot";

/// Keeps how the run that ends in `state` leaves the workspace at `dir`. A snapshot that cannot be
/// made is said, and none is kept.
pub fn keep(vcs: &dyn Vcs, dir: &Path, unit: &str, state: State) {
    if !leaves_out(state) || !dir.exists() {
        return;
    }
    let kept = forget(dir, unit)
        .and_then(|()| vcs.workspace_snapshot(dir))
        .and_then(|snapshot| artifact::write(dir, unit, LEFT_SNAPSHOT, &snapshot));
    if let Err(e) = kept {
        eprintln!("ns: cannot keep how the workspace of unit {unit} was left: {e:#}");
    }
}

/// Forgets it as a run starts, whose sessions change the workspace: a run that is killed keeps none.
pub fn forget(dir: &Path, unit: &str) -> Result<()> {
    artifact::remove(dir, unit, LEFT_SNAPSHOT)
}

/// What a person changed in a workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    /// No session may start: it could be undone or left out.
    Uncommitted,
    /// It is on the branch. No session undoes it and nothing ships before a review passed it, but
    /// `review` may still refuse a commit the build did not make.
    Committed,
}

/// What a person changed in the workspace at `dir` of a unit that would resume in `state`, if that
/// state does not take it in. With no snapshot, as after a run that was killed, anything the build
/// did not leave counts, for work that is lost costs more than one more command.
pub fn person_edit(vcs: &dyn Vcs, dir: &Path, unit: &str, state: State) -> Result<Option<Edit>> {
    if !leaves_out(state) {
        return Ok(None);
    }
    let left = artifact::read(dir, unit, LEFT_SNAPSHOT).ok();
    let now = vcs.workspace_snapshot(dir)?;
    if left.as_ref() == Some(&now)
        || artifact::read(dir, unit, BUILT_SNAPSHOT).is_ok_and(|built| built == now)
    {
        return Ok(None);
    }
    Ok(Some(if now == vcs.commit_snapshot(dir, "HEAD")? {
        Edit::Committed
    } else {
        Edit::Uncommitted
    }))
}

/// The command that goes on with a person's work in the workspace of `unit`.
pub fn build_command(unit: &str) -> String {
    format!("ns unit run {unit} --decide build --note \"<what you did>\"")
}

/// Whether `state` goes on without what is only in the workspace.
fn leaves_out(state: State) -> bool {
    match state {
        State::Review | State::Ship => true,
        State::Setup
        | State::Build
        | State::Retrospective
        | State::CleanUp
        | State::Done
        | State::Stuck => false,
    }
}
