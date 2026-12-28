//! Tells what a person changed in a workspace from what the sessions of `ns` left there. A review
//! has its session undo what the build did not leave, and `ship` publishes only commits, so either
//! would go on without a person's work.

use std::path::Path;

use anyhow::Result;

use super::BUILT_SNAPSHOT;
use crate::artifact;
use crate::state::State;
use crate::vcs::Vcs;

pub const LEFT_SNAPSHOT: &str = "left.snapshot";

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

/// Called as a run starts, for its sessions change the workspace: a run that is killed keeps none.
pub fn forget(dir: &Path, unit: &str) -> Result<()> {
    artifact::remove(dir, unit, LEFT_SNAPSHOT)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Uncommitted,
    /// No session undoes it, and nothing ships before a review passed it.
    Committed,
}

/// With no snapshot, as after a run that was killed, anything the build did not leave counts, for
/// work that is lost costs more than one more command.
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

pub fn build_command(unit: &str) -> String {
    format!("ns unit run {unit} --decide build --note \"<what you did>\"")
}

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
