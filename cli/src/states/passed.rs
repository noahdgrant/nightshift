//! The commit a unit's last verification and review passed, the only one `ship` publishes. The run
//! log keeps it, and not the unit's branch, which any session in the repository can move.

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use serde_json::json;

use super::{check, Context, BUILT_SNAPSHOT};
use crate::artifact;
use crate::checks;
use crate::runlog::{self, RunLog};
use crate::state::State;
use crate::vcs::{Before, Compared, Vcs};

/// What `ship` finds on the unit's branch.
pub(super) enum Passed {
    /// This commit, which the last verification and the last review both passed.
    Commit(String),
    Not(Unreviewed),
}

/// A commit on the unit's branch that the last verification and review did not both pass.
pub(super) struct Unreviewed {
    pub head: String,
    /// The commit the last review passed, when the run log holds one.
    pub reviewed: Option<String>,
    /// Whether `ns` just made it by a rebase of `reviewed`, which it did not publish.
    pub by_rebase: bool,
    pub why: String,
}

/// Who looks at a commit that did not pass.
pub(super) enum Next {
    /// `verify` and then `review`.
    Judge,
    /// A person, for the unit has no build summary, without which neither can.
    Person,
}

/// Whether the commit the unit's branch is at is the one the last verification and review passed.
pub(super) fn commit_find(ctx: &Context, root: &Path, dir: &Path, id: &str) -> Result<Passed> {
    let head = ctx.vcs.workspace_head_find(dir)?;
    let judged = RunLog::open(ctx.vcs.as_ref(), root)?.judged(id)?;
    let why = match (&judged.reviewed, &judged.verified) {
        (Some(reviewed), Some(verified)) if *reviewed == head && *verified == head => {
            return Ok(Passed::Commit(head))
        }
        (Some(reviewed), _) if *reviewed == head => format!(
            "the unit's branch is at {head}, which the last review passed and the last verification \
             did not"
        ),
        (Some(reviewed), _) => format!(
            "the unit's branch is at {head}, and {} {reviewed}: something other than ns moved the \
             branch since",
            judged.reviewed_say()
        ),
        (None, _) => format!(
            "the unit's branch is at {head}, and the run log holds no commit that a review passed"
        ),
    };
    Ok(Passed::Not(Unreviewed {
        head,
        reviewed: judged.reviewed,
        by_rebase: false,
        why,
    }))
}

/// Prints and logs that `ship` publishes nothing of what the unit's branch holds, and why, and
/// makes the workspace ready for whoever looks at it next, which it returns. For `verify`, because a
/// check is held to what the last build left, which the branch is no longer at. For a person, a
/// rebase by `ns` is undone, so that the unit can be run again once what changed it is gone.
pub(super) fn unreviewed_note(
    ctx: &Context,
    root: &Path,
    dir: &Path,
    id: &str,
    found: &Unreviewed,
) -> Result<Next> {
    let vcs = ctx.vcs.as_ref();
    let mut why = found.why.clone();
    let next = if artifact::read(dir, id, "build.md").is_ok() {
        Next::Judge
    } else {
        why += &person_ready(vcs, dir, found)?;
        Next::Person
    };
    let mut event = json!({
        "unit": id,
        "state": State::Ship.to_string(),
        "unreviewed": found.head,
        "why": why,
    });
    if let Some(reviewed) = &found.reviewed {
        event["reviewed"] = reviewed.as_str().into();
    }
    println!("{}", runlog::event_printed(&event));
    RunLog::open(ctx.vcs.as_ref(), root)?.append(&event)?;
    // The rebase before `verify` finishes it, and takes its result for the build's.
    if matches!(next, Next::Person) || vcs.workspace_rebasing(dir)?.is_some() {
        return Ok(next);
    }
    let head = vcs.commit_snapshot(dir, &found.head)?;
    let files = vcs.workspace_snapshot(dir)?;
    if files != head {
        // The branch moved and the files did not. They are lost only when `ns` knows them: as the
        // build left them, or as the commit that passed has them.
        let mut known = vec![artifact::read(dir, id, BUILT_SNAPSHOT).unwrap_or_default()];
        if let Some(reviewed) = &found.reviewed {
            known.push(vcs.commit_snapshot(dir, reviewed)?);
        }
        if !known.contains(&files) {
            bail!(
                "{}, and the workspace holds changes that are not committed: commit them or remove \
                 them, then run the unit again",
                found.why
            );
        }
        vcs.workspace_head_restore(dir)?;
    }
    artifact::write(dir, id, BUILT_SNAPSHOT, &head)?;
    Ok(next)
}

/// Undoes the rebase that made what was `found`, if one did and nothing is in the way, and says what a
/// person can do with a unit that has no build summary.
fn person_ready(vcs: &dyn Vcs, dir: &Path, found: &Unreviewed) -> Result<String> {
    let unjudged = ". Nothing was pushed. The unit has no build summary, which `verify` and \
                    `review` need, so ns cannot have that commit judged.";
    let Some(reviewed) = &found.reviewed else {
        return Ok(format!("{unjudged} Merge the change request yourself"));
    };
    let mut left = String::new();
    if found.by_rebase {
        let undone = if vcs.workspace_changes_list(dir)?.is_empty() {
            vcs.workspace_head_move(dir, &found.head, reviewed)
        } else {
            Err(anyhow!("the workspace holds work that is not committed"))
        };
        match undone {
            Ok(()) => {
                return Ok(format!(
                    "{unjudged} The branch is back at {reviewed}. Remove what changed the rebase, \
                     such as a git hook, and run the unit again, or merge the change request \
                     yourself"
                ))
            }
            Err(e) => left = format!(" ns did not undo the rebase: {e:#}."),
        }
    }
    Ok(format!(
        "{unjudged}{left} Put the branch back at {reviewed}, then run the unit again or merge the change \
         request yourself"
    ))
}

/// Who made a commit that may stand for the one that passed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Made {
    /// A rebase by `ns`, which keeps the message.
    ByRebase,
    /// A build, which may have been asked for another message.
    ByBuild,
}

/// Whether what a commit passed holds for the one made from it.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Carried {
    Yes,
    /// It does not, for this reason, said of the new commit.
    No(String),
}

/// Notes that the unit's change is on the commit `to`, which was on `from`, when what `from` passed
/// holds for `to`: it is what a rebase makes of `from` onto `onto`, a commit `ns` itself read from
/// the remote, with the same message unless a build made it. `onto` is `None` when nothing rebased
/// the branch, so that both start from the same commit. The one `from` starts from is what its diff
/// was taken from when it was judged, as the run log says, and is not worked out again: a session
/// can change what the repository says of its history.
pub(super) fn carry(
    ctx: &Context,
    root: &Path,
    dir: &Path,
    state: State,
    made: Made,
    [from, to]: [&str; 2],
    onto: Option<&str>,
) -> Result<Carried> {
    if from == to {
        return Ok(Carried::Yes);
    }
    let vcs = ctx.vcs.as_ref();
    let log = RunLog::open(vcs, root)?;
    let id = ctx.unit.to_string();
    let Some(base) = log.judged(&id)?.bases.remove(from).flatten() else {
        return Ok(Carried::No(format!(
            "ns cannot tell whether it holds the change of {from}: the run log does not say which \
             commit the diff of {from} was taken from"
        )));
    };
    let onto = onto.unwrap_or(&base).to_string();
    let change = |base: &str, head: &str| Before {
        base: base.to_string(),
        head: head.to_string(),
    };
    let compared = vcs.change_same(dir, &change(&base, from), &change(&onto, to))?;
    let why = match (compared, made) {
        (Compared::Same, _) | (Compared::Reworded | Compared::Recounted { .. }, Made::ByBuild) => {
            log.append(&json!({
                "unit": id,
                "state": state.to_string(),
                "carried_from": from,
                "carried_to": to,
                "base": onto,
            }))?;
            return Ok(Carried::Yes);
        }
        (Compared::Reworded, Made::ByRebase) => format!("it has another message than {from}"),
        (Compared::Recounted { from: had, to: has }, Made::ByRebase) => {
            format!("the number of its commits is {has}, and that of {from} is {had}")
        }
        (Compared::Another, _) => format!("it holds another change than a rebase of {from}"),
        (Compared::Conflict, _) => format!(
            "a rebase of {from} conflicts, so something other than ns resolved what it holds"
        ),
        (Compared::Unknown(e), _) => {
            format!("ns cannot tell whether it holds the change of {from}: {e}")
        }
    };
    Ok(Carried::No(why))
}

/// Makes a check that is about to judge `commit` go wrong when the unit's branch is not at it any
/// more, or the files its sessions would look at are not those of it: what they said would then be
/// kept as said of a commit they did not see.
pub(super) fn as_built_check(ctx: &Context, dir: &Path, id: &str, commit: &str) -> Result<()> {
    let vcs = ctx.vcs.as_ref();
    let built = artifact::read(dir, id, BUILT_SNAPSHOT)?;
    // The checks may leave files behind, which the build's snapshot then holds with the commit.
    let holds = vcs.workspace_head_find(dir)? == commit
        && (built == vcs.commit_snapshot(dir, commit)? || checks::passed_on(dir, id, commit)?);
    if holds {
        return Ok(());
    }
    let problem = "the unit's branch is not as the build left it, so a check would not look at \
                   the commit it judges";
    Err(check::went_wrong(dir, id, "", problem)?)
}
