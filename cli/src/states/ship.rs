use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{bail, Context as _, Result};
use serde_json::json;

use super::base::{self, Base};
use super::merge_queue;
use super::passed::{self, Carried, Made, Next, Passed, Unreviewed};
use super::risk;
use super::rounds::Rounds;
use super::summary_section;
use super::{Context, Done, Facts};
use crate::approvals::{approval_in_force, Approval, Approvals, FileApprovals};
use crate::artifact;
use crate::checks;
use crate::forge::codeowners;
use crate::forge::{
    ChangeRequest, ChangeRequestName, ChangeState, Checks, Merge, Rerun, DISCLOSURE,
};
use crate::labels;
use crate::marker::{APPROVALS_END, APPROVALS_START, SCREENSHOTS_END, SCREENSHOTS_START};
use crate::runlog::{self, Decision, Published, RiskLabel, RunLog};
use crate::state::{Outcome, State};
use crate::two_approvals::{self, Short};
use crate::ui;
use crate::vcs::{Conflict, OnConflict, OnlyCommit, Rebase, Vcs};
use crate::workspace;

/// The default waits for nothing and merges nothing: for a command that never ships.
#[derive(Default)]
pub struct Options {
    /// Merge the change request once its checks pass.
    pub merge: bool,
    /// How often to look at the checks.
    pub poll: Duration,
    /// How long to wait for the checks before the state goes wrong.
    pub timeout: Duration,
    /// How long to wait for the first check to be reported. A repository with no checks has
    /// none to wait for after that.
    pub start: Duration,
    /// Serialize merges: bring the branch up to date with the base branch before it is pushed, and
    /// merge under a lock only a head that was tested on the base branch's newest commit.
    pub queue: bool,
    /// With `queue`, let a unit that a rebase conflict sends back to `build` reserve the next
    /// merge, and wait for the units that did.
    pub reserve_after_conflict: bool,
    /// How many times the base branch may move while one change request is merged before the
    /// unit is stuck.
    pub max_base_moves: u32,
    /// Run the repository's checks on a branch rebased onto the base branch before it is pushed.
    /// Without it the change request's checks are the only ones the rebased branch gets.
    pub recheck_locally: bool,
    /// Whether the risk classifier's answer holds a change or is only recorded, or it is not asked.
    pub risk: risk::Mode,
}

/// Publishes the unit's branch, opens a change request for it, waits for its checks and, when
/// asked, merges it. With `queue`, the branch is first rebased onto the base branch when that has
/// moved and, with `recheck_locally`, the repository's checks run on the result. A unit that is to be merged takes the
/// merge lock before that and holds it until it is merged or leaves `ship`, so the units that
/// merge go one at a time, each onto a base branch that holds the one before. One a conflict then
/// sends back to `build` reserves the next merge with `reserve_after_conflict`, and the others wait
/// for it before they take the lock. The lock does not
/// keep out a merge from outside `ns`: the base branch is fetched again before the merge, and
/// the unit goes round again if it moved. Without `queue` the branch is rebased in the same way
/// only once the forge refuses the merge because the change request conflicts, or once a check a
/// requirement was left to did not run and the base branch has moved: a forge may run no check on
/// a change request that conflicts. The address of the change request is kept as `ship.md`. The
/// work is already committed: `build` is the only state that commits.
///
/// Only the commit the last verification and review passed is published and merged, by its id, or
/// one `ns` made of it by a rebase that left the same change and message. A branch at any other
/// commit goes back to `verify`. One that moves while `ship` waits changes nothing of what is
/// merged.
///
/// Failed checks run again once before `ship` decides. Checks that fail again find the build
/// wrong: the evidence names them, ends in a failing verdict, and the unit goes back to `build`.
/// Checks that CI itself failed again, cancelled, timed out or never started, do not: `ship` is
/// tried again. A change request left for a person to merge is named in the facts.
pub fn run(ctx: &mut Context) -> Result<Done> {
    let workspace = ctx
        .workspace
        .as_ref()
        .context("ship ran before setup made a workspace")?;
    let (dir, branch) = (workspace.path.clone(), workspace.branch.clone());
    let id = ctx.unit.to_string();
    let root = ctx.vcs.root_find(&ctx.from)?;
    remote_check(ctx, &dir, &branch, &id, &ctx.vcs.workspace_head_find(&dir)?)?;
    let mut commit = match passed::commit_find(ctx, &root, &dir, &id)? {
        Passed::Commit(commit) => commit,
        Passed::Not(found) => {
            return Ok(
                match passed::unreviewed_note(ctx, &root, &dir, &id, &found)? {
                    Next::Judge => Outcome::Unreviewed.into(),
                    Next::Person => Outcome::Unjudgeable.into(),
                },
            );
        }
    };
    // Whether a person must merge the unit, as far as the commit before any rebase says.
    let judged = hold_find(ctx, &root, &dir, &id, &commit)?;
    // Asked before the lock is taken, so only the units that wait for a reservation of this one wait
    // for the session too, which is why it is a short one. Not asked for a unit that waits for a
    // person anyway.
    let risk = match &judged {
        Judged::Free { base, tip } => risk::hold_find(ctx, &root, &dir, base, tip, &commit)?,
        Judged::Held(_) | Judged::NotMerging => None,
    };
    let mut human = match &risk {
        Some(reason) => Some(risk::held_say(reason)),
        None => judged.held(),
    };
    // A person's approval of a merge that waits for a person, as it stands now. It is read again
    // once the checks pass, for a person may give one while `ship` waits on them.
    let approval = approval_for(ctx, &root, &human);
    // Held from before the rebase until this function returns, whichever way it does. An approved
    // merge is one `ns` makes, so it goes in line too; one approved only later takes the lock then.
    let mut lock = if ctx.ship.queue && ctx.ship.merge && (human.is_none() || approval.is_some()) {
        Some(merge_queue::lock_take(ctx, &root)?)
    } else {
        None
    };
    let mut moves = 0;
    // Without the queue, set when the change request may conflict with the base branch.
    let mut rebase = false;
    loop {
        if moves > ctx.ship.max_base_moves {
            let event = json!({
                "unit": id,
                "state": "ship",
                "not_merged": format!("the base branch kept moving: it moved {moves} times while the change request was being merged"),
            });
            println!("{}", runlog::event_printed(&event));
            return Ok(Outcome::BaseMoved.into());
        }
        if ctx.ship.queue || std::mem::take(&mut rebase) {
            if let Some(tip) = ctx.vcs.base_fetch(&root)? {
                match refresh(ctx, &root, &dir, &id, &tip, &mut commit)? {
                    Refresh::Failed => return Ok(Outcome::Fail.into()),
                    Refresh::Unreviewed => return Ok(Outcome::Unreviewed.into()),
                    Refresh::Unjudgeable => return Ok(Outcome::Unjudgeable.into()),
                    Refresh::Conflicted(conflicts) => {
                        // Only a unit `ns` was about to merge lost the merge to another.
                        if lock.is_some() && ctx.ship.reserve_after_conflict {
                            merge_queue::reserve(ctx, &root);
                        }
                        return Ok(Done {
                            outcome: Outcome::Conflict,
                            facts: Facts {
                                conflicts: Some(conflicts),
                                ..Facts::default()
                            },
                        });
                    }
                    Refresh::Current | Refresh::Refreshed | Refresh::Rechecked => {}
                }
            }
        }
        let cr = publish(ctx, &dir, &branch, &id, &commit)?;
        let (number, url) = (cr.number, cr.url.clone());
        if ctx.ship.merge && human.is_none() {
            risk_undescribe(ctx, &root, &dir, &branch)?;
        }
        match checks_wait(ctx, &dir, number, &id)? {
            Waited::Passed => {}
            Waited::Failed(outcome) => return Ok(outcome.into()),
            Waited::NotRun(evidence) => {
                // With the queue the branch was rebased before it was pushed.
                if ctx.ship.queue || !base_moved(ctx, &root, &dir, &commit)? {
                    evidence_fail_write(&dir, &id, &evidence)?;
                    return Ok(Outcome::Fail.into());
                }
                rebase = true;
                moves += 1;
                continue;
            }
        }
        if !ctx.ship.merge {
            let tip = ctx.vcs.base_fetch(&root)?;
            approvals_look(ctx, &root, &dir, &cr, &commit, tip.as_deref())?;
            holds_note(ctx, &root, &dir, &commit, None, tip)?;
            return Ok(unmerged(url));
        }
        // The base branch may have moved and given a path the change touches an owner: decide again
        // on what is to be merged.
        if human.is_none() {
            human = hold_find(ctx, &root, &dir, &id, &commit)?.held();
        }
        // Nothing else has a change need two people, so without a hold nobody is counted.
        let mut tip = None;
        let mut short = None;
        if human.is_some() {
            tip = ctx.vcs.base_fetch(&root)?;
            short = approvals_look(ctx, &root, &dir, &cr, &commit, tip.as_deref())?;
        } else {
            approvals_show(ctx, &dir, &cr, None)?;
        }
        // One person's approval does not stand in for the two the change needs.
        let mut approval = approval_for(ctx, &root, &human).filter(|_| short.is_none());
        // An approval given while the checks ran: the merge goes in line, and the base branch is
        // looked at below under the lock.
        if ctx.ship.queue && lock.is_none() && approval.is_some() {
            lock = Some(merge_queue::lock_take(ctx, &root)?);
            // Another unit's whole `ship` may have passed, and an approval been withdrawn in it.
            tip = ctx.vcs.base_fetch(&root)?;
            short = approvals_look(ctx, &root, &dir, &cr, &commit, tip.as_deref())?;
            approval = approval_for(ctx, &root, &human).filter(|_| short.is_none());
        }
        if let (Some(why), None) = (&human, &approval) {
            let mut label_is_new = false;
            if let Some(reason) = &risk {
                risk_describe(ctx, &dir, &branch, &commit, reason)?;
                label_is_new = !labeled(ctx, &dir, number)?;
            }
            ctx.forge
                .change_request_label_add(&dir, number, labels::NEEDS_HUMAN_MERGE)?;
            let log = RunLog::open(ctx.vcs.as_ref(), &root)?;
            if label_is_new {
                log.risk_label_append(&id, number, RiskLabel::Added)?;
            }
            let mut event = json!({
                "unit": id,
                "state": "ship",
                "not_merged": why,
            });
            if let Some(short) = &short {
                event["approvals"] = short.waits_say().into();
            }
            println!("{}", runlog::event_printed(&event));
            log.append(&event)?;
            holds_note(ctx, &root, &dir, &commit, Some(why), tip)?;
            return Ok(unmerged(url));
        }
        // With the queue, a base branch that has moved is not merged onto: the unit goes round.
        if !(ctx.ship.queue && base_moved(ctx, &root, &dir, &commit)?) {
            match ctx.forge.change_request_merge(&dir, number, &commit)? {
                Merge::Merged => {
                    // Before the retrospective, which no other unit has to wait for.
                    merge_queue::release(ctx, &root);
                    if let Some(approval) = &approval {
                        approved_merge_note(ctx, &root, &id, &branch, approval)?;
                    }
                    return Ok(Outcome::Pass.into());
                }
                Merge::Conflicting(refused) => {
                    // A rebase changes nothing on a branch that holds the base's newest commit,
                    // and with the queue the next attempt of `ship` rebases.
                    if ctx.ship.queue || !base_moved(ctx, &root, &dir, &commit)? {
                        return Err(refused);
                    }
                    rebase = true;
                }
            }
        }
        moves += 1;
    }
}

/// The approval that covers the unit when its change request waits for a person (`human`) and the
/// run merges. One that cannot be read is said on stderr and is none: the change request waits.
fn approval_for(ctx: &Context, root: &Path, human: &Option<String>) -> Option<Approval> {
    if human.is_none() {
        return None;
    }
    approval_find(ctx, root).unwrap_or_else(|e| {
        eprintln!("ns: cannot read the approvals, so the change request waits for a person: {e:#}");
        None
    })
}

/// The approval that covers the unit now, whether or not its change request waits for a person.
pub fn approval_find(ctx: &Context, root: &Path) -> Result<Option<Approval>> {
    let approvals = FileApprovals::open(ctx.vcs.as_ref(), root)?;
    let log = RunLog::open(ctx.vcs.as_ref(), root)?;
    approval_in_force(&approvals, &log, ctx.unit, ctx.os.time_now())
}

/// Writes the merge `approval` allowed to the run log as the `attention` entry the supervisor hook
/// writes, and uses the approval up. A failure to log is said and not raised: the change request
/// is already merged, and running `ship` again would only look at it.
fn approved_merge_note(
    ctx: &Context,
    root: &Path,
    id: &str,
    branch: &str,
    approval: &Approval,
) -> Result<()> {
    let event = json!({
        "attention": crate::supervise::MERGE_APPROVED,
        "unit": id,
        "change_request": branch,
        "approval": approval.covers.name(),
        "note": approval.note,
    });
    if let Err(e) = RunLog::open(ctx.vcs.as_ref(), root).and_then(|log| log.append(&event)) {
        eprintln!("ns: cannot log the merge an approval allowed: {e:#}");
    }
    FileApprovals::open(ctx.vcs.as_ref(), root)?.approval_use(ctx.unit, approval)
}

/// Says in the description of the unit's change request that the risk classifier held it, and why. The
/// description is read again first, for `publish` may just have written it.
fn risk_describe(
    ctx: &Context,
    dir: &Path,
    branch: &str,
    commit: &str,
    reason: &str,
) -> Result<()> {
    let shown = risk::section(ctx.unit, commit, reason);
    let lines = (risk::SECTION_START, risk::SECTION_END);
    section_set(ctx, dir, branch, lines, Some(&shown))
}

/// Puts `shown` in the description of the unit's change request between `lines`, the first and the last
/// of its section, or takes the section out when there is none.
fn section_set(
    ctx: &Context,
    dir: &Path,
    branch: &str,
    (start, end): (&str, &str),
    shown: Option<&str>,
) -> Result<()> {
    let Some(cr) = ctx.forge.change_request_get(dir, branch)? else {
        return Ok(());
    };
    let body = section_splice(&cr.body, start, end, shown);
    if body != cr.body {
        ctx.forge.change_request_body_set(dir, cr.number, &body)?;
    }
    Ok(())
}

/// Takes off what the classifier's hold put on the unit's change request, now that nothing holds the
/// change: the section, and the label when the run log says it came with the hold.
fn risk_undescribe(ctx: &Context, root: &Path, dir: &Path, branch: &str) -> Result<()> {
    if !risk_held_before(ctx, root)? {
        return Ok(());
    }
    let Some(cr) = ctx
        .forge
        .change_request_get(dir, branch)?
        .filter(|cr| cr.state == ChangeState::Open)
    else {
        return Ok(());
    };
    let log = RunLog::open(ctx.vcs.as_ref(), root)?;
    let id = ctx.unit.to_string();
    if log.risk_label_last(&id, cr.number)? == Some(RiskLabel::Added) {
        if labeled(ctx, dir, cr.number)? {
            ctx.forge
                .change_request_label_remove(dir, cr.number, labels::NEEDS_HUMAN_MERGE)?;
        }
        log.risk_label_append(&id, cr.number, RiskLabel::Removed)?;
    }
    let (start, end) = (risk::SECTION_START, risk::SECTION_END);
    let body = section_splice(&cr.body, start, end, None);
    if body != cr.body {
        ctx.forge.change_request_body_set(dir, cr.number, &body)?;
    }
    Ok(())
}

/// Whether the run log says that the risk classifier held a change of the unit.
fn risk_held_before(ctx: &Context, root: &Path) -> Result<bool> {
    let log = RunLog::open(ctx.vcs.as_ref(), root)?;
    Ok(risk::held_before(&log.events()?, &ctx.unit.to_string()))
}

/// Whether change request `number` has the label of one that waits for a person.
fn labeled(ctx: &Context, dir: &Path, number: u64) -> Result<bool> {
    let name = ChangeRequestName::Given(number.to_string());
    let labels = ctx.forge.change_request_find(dir, &name)?.labels;
    Ok(labels.iter().any(|l| l == labels::NEEDS_HUMAN_MERGE))
}

/// `ship`'s end when the change request at `url` is left for a person to merge.
fn unmerged(url: String) -> Done {
    Done {
        outcome: Outcome::Unmerged,
        facts: Facts {
            change_request: Some(url),
            ..Facts::default()
        },
    }
}

/// Whether a person must merge the unit's change, as far as its base and its paths say.
enum Judged {
    /// The run does not merge it, so nobody asks.
    NotMerging,
    /// One must, for this reason.
    Held(String),
    /// None must. The change is what the branch has since `base`, which is on the base branch, and
    /// `tip` is that branch's newest commit.
    Free { base: String, tip: String },
}

impl Judged {
    fn held(self) -> Option<String> {
        match self {
            Judged::Held(why) => Some(why),
            Judged::NotMerging | Judged::Free { .. } => None,
        }
    }
}

/// Why a person must merge `commit`, the unit's change, when it is to be merged: a recorded base of
/// the unit was refused, there is no base branch to check it against, or the change touches a path
/// that has an owner on the base branch, as the remote has that branch now.
fn hold_find(ctx: &Context, root: &Path, dir: &Path, id: &str, commit: &str) -> Result<Judged> {
    if !ctx.ship.merge {
        return Ok(Judged::NotMerging);
    }
    let vcs = ctx.vcs.as_ref();
    let (base, tip) = match base::judged(ctx, State::Ship, commit)? {
        Base::OfBranch { fork, tip } => (fork, tip),
        Base::Unchecked(_) => return Ok(Judged::Held(base::UNCHECKED_HOLD.to_string())),
    };
    let refused = base::refusals_list(vcs, root, dir, id, &base)?;
    if let Some(why) = refused.into_iter().next() {
        return Ok(Judged::Held(why));
    }
    let files = vcs.files_changed(dir, &base, commit)?;
    let holds = path_holds(vcs, dir, &tip, &files)?;
    Ok(match holds.into_iter().next() {
        Some(why) => Judged::Held(why),
        None => Judged::Free { base, tip },
    })
}

/// Why a person must merge a change to `files`, as `commit` of the base branch says of their paths:
/// first those that need two people's approval, then those that have an owner.
fn path_holds(vcs: &dyn Vcs, dir: &Path, commit: &str, files: &[String]) -> Result<Vec<String>> {
    let mut holds = two_approvals::read(vcs, dir, commit)?.holds(files);
    holds.extend(codeowners::read(vcs, dir, commit)?.holds(files));
    Ok(holds)
}

/// Counts the approvals of two people that `commit`, which the change request `cr` is at, needs, and
/// has the description say what is missing. `tip` is the base branch's newest commit, as the remote
/// just said, or none when there is no such branch. `None` when it needs none or has them. Whoever
/// counts them, or pushes another commit, does it here, so that the description stays true.
pub fn approvals_look(
    ctx: &Context,
    root: &Path,
    dir: &Path,
    cr: &ChangeRequest,
    commit: &str,
    tip: Option<&str>,
) -> Result<Option<Short>> {
    let short = approvals_short(ctx, root, dir, cr.number, commit, tip)?;
    approvals_show(ctx, dir, cr, short.as_ref())?;
    Ok(short)
}

/// Has the description of `cr` say what is missing in `short`, or nothing of it. A section that cannot
/// be taken out is said on stderr and not raised: nothing is missing, so it holds up no merge.
fn approvals_show(
    ctx: &Context,
    dir: &Path,
    cr: &ChangeRequest,
    short: Option<&Short>,
) -> Result<()> {
    if short.is_none() && !cr.body.contains(APPROVALS_START) {
        return Ok(());
    }
    let shown = short.map(|s| s.section(ctx.unit));
    let lines = (APPROVALS_START, APPROVALS_END);
    let branch = format!("{}{}", workspace::BRANCH_PREFIX, ctx.unit);
    match section_set(ctx, dir, &branch, lines, shown.as_deref()) {
        Err(e) if short.is_none() => {
            eprintln!(
                "ns: the description of change request {} still says that it waits for approvals, \
                 which it does not; take that section out by hand: {e:#}",
                cr.number
            );
            Ok(())
        }
        set => set,
    }
}

/// What is missing of the two approvals that `commit`, which change request `number` is at, needs by
/// `tip`. `None` when it needs none or has them.
fn approvals_short(
    ctx: &Context,
    root: &Path,
    dir: &Path,
    number: u64,
    commit: &str,
    tip: Option<&str>,
) -> Result<Option<Short>> {
    let vcs = ctx.vcs.as_ref();
    let hold = match tip {
        Some(tip) => {
            let paths = two_approvals::read(vcs, dir, tip)?;
            if paths == two_approvals::Paths::Unset {
                return Ok(None);
            }
            let fork = vcs.fork_find(dir, commit, tip)?;
            let files = vcs.files_changed(dir, &fork, commit)?;
            paths.holds(&files).into_iter().next()
        }
        // The recorded base is no answer, for a session can move it, so the main checkout is asked.
        None => two_approvals::read(vcs, root, "HEAD")?.hold_unchecked(),
    };
    let Some(hold) = hold else {
        return Ok(None);
    };
    let given = ctx
        .forge
        .change_request_approvals_get(dir, number, commit)?;
    Ok(Short::find(hold, commit, given))
}

/// Writes to the run log every reason a person must merge `commit`, the unit's change, which
/// `hold_find` gives the first of, by `tip`, the base branch as the remote just said: [`holds_list`] then
/// shows them whatever a session does to the recorded base. `given` is the reason `ship` gave, if
/// any.
pub fn holds_note(
    ctx: &Context,
    root: &Path,
    dir: &Path,
    commit: &str,
    given: Option<&str>,
    tip: Option<String>,
) -> Result<()> {
    let vcs = ctx.vcs.as_ref();
    let id = &ctx.unit.to_string();
    let (mut holds, given) = match tip {
        Some(tip) => {
            let fork = vcs.fork_find(dir, commit, &tip)?;
            let files = vcs.files_changed(dir, &fork, commit)?;
            let mut holds = base::refusals_list(vcs, root, dir, id, &fork)?;
            holds.extend(path_holds(vcs, dir, &tip, &files)?);
            holds.extend(risk::hold_recorded(vcs, root, dir, id, &fork, commit)?);
            (holds, given)
        }
        None => (
            holds_recorded(vcs, root, dir, id, commit)?,
            given.or(Some(base::UNCHECKED_HOLD)),
        ),
    };
    if let Some(given) = given.filter(|given| !holds.iter().any(|h| h == given)) {
        holds.insert(0, given.to_string());
    }
    let log = RunLog::open(vcs, root)?;
    if log.holds_last(id)?.as_ref() == Some(&holds) {
        return Ok(());
    }
    log.holds_append(id, &holds)
}

/// Every reason a person must merge the change of the unit `id` in `dir`: those `ship` found when it
/// left the change request, or, when it has not since the last build, what the recorded base says.
/// It asks nothing of the remote and moves nothing, so `ns unit list` may call it.
pub fn holds_list(vcs: &dyn Vcs, root: &Path, dir: &Path, id: &str) -> Result<Vec<String>> {
    match RunLog::open(vcs, root)?.holds_last(id)? {
        Some(holds) => Ok(holds),
        None => holds_recorded(vcs, root, dir, id, &vcs.workspace_head_find(dir)?),
    }
}

/// Each recorded base of the unit that was refused or could not be checked, as the run log says,
/// then each path `commit` changes that has an owner and the risk classifier's hold, as the
/// recorded base says.
fn holds_recorded(
    vcs: &dyn Vcs,
    root: &Path,
    dir: &Path,
    id: &str,
    commit: &str,
) -> Result<Vec<String>> {
    let base = vcs.workspace_base_find(dir)?;
    let files = vcs.files_changed(dir, &base, commit)?;
    let mut holds = base::refusals_logged(vcs, root, dir, id, &base)?;
    holds.extend(path_holds(vcs, dir, &base, &files)?);
    holds.extend(risk::hold_recorded(vcs, root, dir, id, &base, commit)?);
    Ok(holds)
}

/// What bringing a branch up to date with the base branch did.
#[derive(Debug, PartialEq, Eq)]
pub enum Refresh {
    /// The branch already held the base branch's newest commit, so nothing ran.
    Current,
    /// The branch was rebased onto the base branch and the repository's checks passed on it, or,
    /// without `recheck_locally`, were left to the change request's.
    Refreshed,
    /// The branch already held the base branch's newest commit, and the change request's checks,
    /// which `open_recheck` found had not passed, now have.
    Rechecked,
    /// The checks failed on the rebased branch, and the evidence says so: the unit must go back
    /// to `build`.
    Failed,
    /// The rebase conflicted with what another merge brought into the base branch in these
    /// files, and the evidence names them: the unit must go back to `build` to resolve them. The
    /// build always leaves the branch on the base it was given, so a conflict is always with a
    /// commit merged since.
    Conflicted(Vec<Conflict>),
    /// The branch is not at the commit the last verification and review passed, or the rebase left
    /// another change or message than that commit's, and nothing was pushed: the unit must go back
    /// to `verify`.
    Unreviewed,
    /// As `Unreviewed`, for a unit with no build summary, which `verify` and `review` cannot judge: a
    /// person must look at it.
    Unjudgeable,
}

/// The files of `conflicts`, each with the commit on the base it conflicts with, as the build
/// that resolves them reads them: `a.txt (changed by abc123), b.txt`.
fn conflicts_named(conflicts: &[Conflict]) -> String {
    conflicts
        .iter()
        .map(|c| match &c.commit {
            Some(commit) => format!("{} (changed by {commit})", c.file),
            None => c.file.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Brings the branch up to date with the base branch, whose newest commit is `tip`, when `commit`,
/// the one that passed, lacks it, and runs the repository's checks on the result unless
/// `recheck_locally` is off: then the change request's checks are left to judge it. Neither
/// `verify` nor `review` runs again after a clean rebase, for the unit's own change is as it was,
/// and the commit the last review saw moves to the rebased head. `commit` is then that head, which
/// holds the same change: the branch is read once before the rebase and once after it, for
/// something else may move it.
fn refresh(
    ctx: &Context,
    root: &Path,
    dir: &Path,
    id: &str,
    tip: &str,
    commit: &mut String,
) -> Result<Refresh> {
    if ctx.vcs.commit_contains(dir, commit, tip)? {
        // A run stopped between the rebase and the move of the recorded base leaves it stale.
        ctx.vcs.workspace_base_set(dir, tip)?;
        return Ok(Refresh::Current);
    }
    let unreviewed = |found: Unreviewed| {
        Ok(match passed::unreviewed_note(ctx, root, dir, id, &found)? {
            Next::Judge => Refresh::Unreviewed,
            Next::Person => Refresh::Unjudgeable,
        })
    };
    let head = match passed::commit_find(ctx, root, dir, id)? {
        Passed::Commit(head) => head,
        Passed::Not(found) => return unreviewed(found),
    };
    let left = OnConflict::Abort;
    if let Rebase::Conflict(conflicts) = ctx.vcs.workspace_rebase(dir, tip, left)? {
        conflict_leave(ctx, dir, id, &head, tip, &conflicts, left)?;
        return Ok(Refresh::Conflicted(conflicts));
    }
    ctx.vcs.workspace_base_set(dir, tip)?;
    let rebased = ctx.vcs.workspace_head_find(dir)?;
    let both = [head.as_str(), &rebased];
    let carried = passed::carry(ctx, root, dir, State::Ship, Made::ByRebase, both, Some(tip))?;
    if let Carried::No(why) = carried {
        let judged = RunLog::open(ctx.vcs.as_ref(), root)?.judged(id)?;
        let why = format!(
            "the unit's branch is at {rebased} after its rebase onto the base branch, and {} \
             {head}: {why}",
            judged.reviewed_say()
        );
        return unreviewed(Unreviewed {
            head: rebased,
            reviewed: Some(head),
            by_rebase: true,
            why,
        });
    }
    *commit = rebased;
    if !ctx.ship.recheck_locally {
        super::review::seen_rebased(ctx.vcs.as_ref(), dir, id, commit)?;
        return Ok(Refresh::Refreshed);
    }
    if !rebased_check(ctx, root, dir, id)? {
        return Ok(Refresh::Failed);
    }
    // The change is the one the review passed, so a later build that leaves it so is not judged
    // again for the commits the rebase brought in.
    super::review::seen_rebased(ctx.vcs.as_ref(), dir, id, commit)?;
    Ok(Refresh::Refreshed)
}

/// Leaves the unit in `dir`, whose branch was at `head`, for `build` to resolve the `conflicts` its
/// rebase onto `tip` met: the evidence names them and says what the rebase left, and the recorded
/// base moves to `tip`, for the build is judged against it.
pub(super) fn conflict_leave(
    ctx: &Context,
    dir: &Path,
    id: &str,
    head: &str,
    tip: &str,
    conflicts: &[Conflict],
    left: OnConflict,
) -> Result<()> {
    super::resolution::conflict_keep(ctx.vcs.as_ref(), dir, id, head, conflicts)?;
    ctx.vcs.workspace_base_set(dir, tip)?;
    let met = if conflicts.is_empty() {
        "The base branch moved and the rebase of the unit's branch onto it stopped.".to_string()
    } else {
        format!(
            "The base branch moved and the unit's commit conflicts with it in: {}.",
            conflicts_named(conflicts)
        )
    };
    let todo = match left {
        OnConflict::Abort => "Rebase onto the base branch and resolve them.".to_string(),
        OnConflict::Keep => format!(
            "The rebase onto {tip} is unfinished in the workspace, with what is left to resolve. Do \
             not start another: {}. Then squash the branch into one commit. {}",
            ctx.vcs.rebase_finish_help(),
            ctx.vcs.held_changes_help()
        ),
    };
    let evidence = format!("{met} {todo}\n{}\n", super::verdict::FAIL_LINE);
    artifact::write(dir, id, "evidence.md", &evidence)?;
    Ok(())
}

/// Runs the repository's checks on the branch in `dir` once it was rebased onto a base branch that
/// moved, and returns whether they passed. When they did not, the evidence holds what they said.
pub(super) fn rebased_check(ctx: &Context, root: &Path, dir: &Path, id: &str) -> Result<bool> {
    let report = checks::run(
        ctx.vcs.as_ref(),
        ctx.os.as_ref(),
        root,
        dir,
        &ctx.unit_env()?,
        false,
        ctx.checks_timeout,
    )?;
    checks::last_run_keep(dir, id, &ctx.vcs.workspace_head_find(dir)?, report.as_ref())?;
    let Some(report) = report.filter(|r| !r.passed) else {
        return Ok(true);
    };
    let evidence = format!(
        "The base branch moved, and the checks failed on the unit rebased onto it:\n{}\nFix them.\n{}\n",
        checks::tail(&report.output, 40),
        super::verdict::FAIL_LINE
    );
    artifact::write(dir, id, "evidence.md", &evidence)?;
    Ok(false)
}

/// The base branch's newest commit when the open change request of the unit in `dir` lacks it and
/// no refresh has already tested it, and `None` when the change request is current.
pub fn base_behind(
    vcs: &dyn Vcs,
    log: &RunLog,
    root: &Path,
    dir: &Path,
    unit: &str,
) -> Result<Option<String>> {
    let Some(tip) = vcs.base_fetch(root)? else {
        return Ok(None);
    };
    if log.base_tested(unit)?.as_deref() == Some(tip.as_str())
        || vcs.workspace_contains(dir, &tip)?
    {
        return Ok(None);
    }
    Ok(Some(tip))
}

/// Brings the change request of a unit that is done, and still open, up to date with the base
/// branch, whose newest commit is `tip`: the refresh `run` makes, then the push and the wait for
/// the change request's checks. `verify` and `review` do not run again.
pub fn open_refresh(ctx: &Context, tip: &str) -> Result<Refresh> {
    let workspace = ctx
        .workspace
        .as_ref()
        .context("a refresh ran before there was a workspace")?;
    let (dir, branch) = (workspace.path.clone(), workspace.branch.clone());
    let id = ctx.unit.to_string();
    let root = ctx.vcs.root_find(&ctx.from)?;
    remote_check(ctx, &dir, &branch, &id, &ctx.vcs.workspace_head_find(&dir)?)?;
    let mut commit = match passed::commit_find(ctx, &root, &dir, &id)? {
        Passed::Commit(commit) => commit,
        Passed::Not(found) => {
            return Ok(
                match passed::unreviewed_note(ctx, &root, &dir, &id, &found)? {
                    Next::Judge => Refresh::Unreviewed,
                    Next::Person => Refresh::Unjudgeable,
                },
            );
        }
    };
    match refresh(ctx, &root, &dir, &id, tip, &mut commit)? {
        Refresh::Refreshed => {}
        other => return Ok(other),
    }
    let number = publish(ctx, &dir, &branch, &id, &commit)?.number;
    open_checks_wait(ctx, &dir, number, &id, Refresh::Refreshed)
}

/// Looks again at the checks on change request `number` of a unit that is done and already holds
/// the base branch's newest commit, for a refresh that did not see them pass: waits for them, and
/// runs failed ones again, when CI itself failed them or, without `recheck_locally`, when they
/// failed or still run, for then nothing else has judged the rebased branch. `Current` otherwise.
pub fn open_recheck(ctx: &Context, number: u64) -> Result<Refresh> {
    let dir = &ctx
        .workspace
        .as_ref()
        .context("a recheck ran before there was a workspace")?
        .path;
    match ctx.forge.change_request_checks_get(dir, number)? {
        Checks::Infra(_) => {}
        Checks::Pending | Checks::Failed(_) if !ctx.ship.recheck_locally => {}
        Checks::Pending | Checks::Failed(_) | Checks::NoneReported | Checks::Passed(_) => {
            return Ok(Refresh::Current)
        }
    }
    open_checks_wait(ctx, dir, number, &ctx.unit.to_string(), Refresh::Rechecked)
}

/// The branch that holds the screenshots of a unit's change request.
fn screenshots_branch(id: &str) -> String {
    format!("ns-screenshots/{id}")
}

/// `body`, the description of a change request already open, with its screenshots' section
/// replaced by `shown`, or removed when there is none. A description with no such section is
/// given `shown` ahead of the line that closes the unit.
fn body_splice(body: &str, shown: Option<&str>) -> String {
    section_splice(body, SCREENSHOTS_START, SCREENSHOTS_END, shown)
}

/// [`body_splice`] for the section between the lines `start_line` and `end_line`.
fn section_splice(body: &str, start_line: &str, end_line: &str, shown: Option<&str>) -> String {
    // The last one: the build summary above the section may quote the line.
    let section = body.rfind(start_line).and_then(|start| {
        let end = body[start..].find(end_line)?;
        Some((start, start + end + end_line.len()))
    });
    let (before, after) = match (section, shown) {
        (Some((start, end)), _) => (&body[..start], &body[end..]),
        (None, None) => return body.to_string(),
        (None, Some(_)) => body.split_at(body.rfind("\nCloses #").unwrap_or(body.len())),
    };
    let after = after.trim_start();
    let mut parts = vec![before.trim_end()];
    parts.extend(shown);
    parts.push(after);
    parts.retain(|p| !p.is_empty());
    let mut spliced = parts.join("\n\n");
    if body.ends_with('\n') && !spliced.ends_with('\n') {
        spliced.push('\n');
    }
    spliced
}

/// The description of a unit's change request: the disclosure, the build summary and, when the
/// change touches the UI, the section that shows its screenshots.
fn body_write(build: &str, shown: Option<&str>) -> String {
    // A session named the files the screenshots' section shows.
    let shown = shown
        .map(|s| format!("\n\n{}", risk::markers_off(s)))
        .unwrap_or_default();
    format!("{DISCLOSURE}\n\n{}{shown}", summary_section::section(build))
}

/// The build summary of what `ship` publishes. `None` when the unit has none, and when a person
/// opened its change request and the unit was taken over: what is published is then their change, and
/// a summary an earlier build left may not be true of it.
fn summary_find(ctx: &Context, dir: &Path, id: &str) -> Result<Option<String>> {
    let log = RunLog::open(ctx.vcs.as_ref(), &ctx.vcs.root_find(&ctx.from)?)?;
    if log.judged(id)?.taken_over {
        return Ok(None);
    }
    Ok(artifact::read(dir, id, "build.md").ok())
}

/// Publishes the screenshots the last verification took, and returns the section of the change
/// request's description that shows them. `None` when it took none, as for a change that touches
/// no UI.
///
/// The forge takes no image uploaded with a description, so the images go on a branch of their
/// own, `ns-screenshots/<unit>`, and the description links to them there at the commit that holds
/// them. A branch, not a CI artifact: a description can show an image from a branch where it
/// stands, and a branch needs no workflow in the repository and does not expire. It is replaced
/// each time `ship` publishes, and kept after the unit is done so the description goes on showing
/// them.
fn screenshots_publish(ctx: &Context, dir: &Path, id: &str) -> Result<Option<String>> {
    let shots = ui::screenshots_list(dir, id)?;
    if shots.images.is_empty() {
        return Ok(None);
    }
    let branch = screenshots_branch(id);
    let images: Vec<&Path> = shots.images.iter().map(PathBuf::as_path).collect();
    let commit = ctx.vcs.files_publish(
        dir,
        &branch,
        &images,
        &format!("Screenshots of the pages unit {id} changes"),
    )?;
    let mut shown = Vec::new();
    for image in &images {
        let name = image
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let url = ctx.forge.file_url_get(dir, &commit, &name)?;
        shown.push(format!("### {name}\n\n![{name}]({url})"));
    }
    Ok(Some(screenshots_section(&branch, &shown)))
}

/// The section of the description that shows the screenshots, each `### <name>` with its image.
fn screenshots_section(branch: &str, shown: &[String]) -> String {
    format!(
        "{SCREENSHOTS_START}\n## Screenshots\n\nThe verification took these of the pages this change touches. They \
         are kept on the branch `{branch}`, because the forge takes no image uploaded with a \
         description.\n\n{}\n{SCREENSHOTS_END}",
        shown.join("\n\n")
    )
}

/// Waits for the checks on change request `number` of a unit that is done: `passed` when they
/// pass.
fn open_checks_wait(
    ctx: &Context,
    dir: &Path,
    number: u64,
    id: &str,
    passed: Refresh,
) -> Result<Refresh> {
    Ok(match checks_wait(ctx, dir, number, id)? {
        // Not the code's failure, so the unit stays done, and the next run of it looks again.
        Waited::Failed(Outcome::ChecksInfra) => {
            bail!("CI itself failed the checks on the change request; run the unit again later")
        }
        Waited::Failed(_) => Refresh::Failed,
        Waited::NotRun(evidence) => {
            evidence_fail_write(dir, id, &evidence)?;
            Refresh::Failed
        }
        Waited::Passed => passed,
    })
}

/// Whether the base branch has a commit that `commit`, about to be merged, lacks.
fn base_moved(ctx: &Context, root: &Path, dir: &Path, commit: &str) -> Result<bool> {
    match ctx.vcs.base_fetch(root)? {
        Some(tip) => Ok(!ctx.vcs.commit_contains(dir, commit, &tip)?),
        None => Ok(false),
    }
}

/// The unit's branch, for a look at the one on the remote.
pub struct Branch<'a> {
    pub id: &'a str,
    pub name: &'a str,
    /// The unit's workspace, or the main checkout while it has none.
    pub dir: &'a Path,
}

/// Looks at the unit's branch on the remote before a run starts in `state`, so that one `ship` would
/// refuse to replace stops the run before anything rewrites the workspace's branch or costs a
/// session. `ship` looks for itself.
pub fn remote_start_check(
    vcs: &dyn Vcs,
    log: &RunLog,
    branch: &Branch,
    state: State,
) -> Result<()> {
    let head = vcs.workspace_head_find(branch.dir)?;
    let (checkout, keeps) = match state {
        State::Setup => (Checkout::Main, head.clone()),
        // A build squashes the branch, so what it comes from now is not in what `ship` pushes.
        State::Build => (Checkout::Workspace, vcs.workspace_base_find(branch.dir)?),
        State::Verify | State::Review => (Checkout::Workspace, head.clone()),
        State::Ship | State::Retrospective | State::CleanUp | State::Done | State::Stuck => {
            return Ok(())
        }
    };
    remote_look(vcs, log, branch, &head, &keeps, checkout)?;
    Ok(())
}

/// [`remote_look`] in `ship`, which is about to push `commit` or what a rebase makes of it.
fn remote_check(
    ctx: &Context,
    dir: &Path,
    name: &str,
    id: &str,
    commit: &str,
) -> Result<Option<String>> {
    let vcs = ctx.vcs.as_ref();
    let log = RunLog::open(vcs, &vcs.root_find(&ctx.from)?)?;
    let branch = Branch { id, name, dir };
    remote_look(vcs, &log, &branch, commit, commit, Checkout::Workspace)
}

/// The checkout a look at the remote is made from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Checkout {
    /// The main one, for the unit has no workspace or is about to lose it.
    Main,
    Workspace,
}

/// The commit `branch` is at on the remote, if any, when `ours`, the unit's commit, may replace it: `ns`
/// put it there, took it over or told a person to put it there, or it is in the history of `keeps`, which
/// is `ours` or the part of it that will not be made anew. Any other may be work
/// that a push would lose. Nothing here tells whether a commit made anew still has that work, so it is an
/// error, until a person puts the branch back, which is their word that nothing more is needed of it.
fn remote_look(
    vcs: &dyn Vcs,
    log: &RunLog,
    branch: &Branch,
    ours: &str,
    keeps: &str,
    checkout: Checkout,
) -> Result<Option<String>> {
    let Branch { id, name, dir } = branch;
    let Some(held) = vcs.branch_published_find(dir, name)? else {
        return Ok(None);
    };
    let known = log.published_list(id)?;
    if known.contains(&held)
        || log.put_back(id, &held)?
        || vcs.commit_contains(dir, keeps, &held)?
    {
        return Ok(Some(held));
    }
    let base = vcs.base_fetch(&vcs.root_find(dir)?)?;
    // Before there is a workspace, the base branch as the remote has it, for the main checkout may hold work
    // that nobody pushed.
    let start = match (checkout, &base) {
        (Checkout::Main, Some(tip)) => tip,
        (Checkout::Main, None) | (Checkout::Workspace, _) => ours,
    };
    let back = known.first().map_or(start, String::as_str);
    if back == held {
        // Before a build, a commit the workspace is at: there is nothing to put back until it is made anew.
        return Ok(Some(held));
    }
    if known.is_empty() {
        // Before it is said, so that `ns` knows the commit when it is there.
        log.put_back_append(id, back)?;
    }
    let drop = vcs.branch_back_help(dir, name, &held, back);
    let mut others = vec![ours, back];
    others.extend(base.as_deref());
    let only = vcs.commits_only_list(dir, &held, &others)?;
    let listed = only_say(&only);
    let them = if only.len() == 1 { "it" } else { "them" };
    // Nobody's work is in such a merge, so to drop it is the usual thing to do.
    let updated = !only.is_empty()
        && base
            .as_deref()
            .is_some_and(|tip| only.iter().all(|c| vcs.base_merge_is(dir, &c.id, tip)));
    let hint = if updated {
        ", as after \"Update branch\" on the change request"
    } else {
        ""
    };
    let unpublished = if known.is_empty() && checkout == Checkout::Main && base.is_none() {
        format!(
            "\nThat pushes {back}, the commit the main checkout is at, and all it comes from. The remote may \
             not have them."
        )
    } else {
        String::new()
    };
    let mut made_on = None;
    if checkout == Checkout::Workspace {
        // The workspace's commit first: when the person built on it, nothing in between is missed.
        for commit in std::iter::once(ours).chain(known.iter().rev().map(String::as_str)) {
            if made_on.is_none() && vcs.commit_contains(dir, &held, commit)? {
                made_on = Some(commit);
            }
        }
    }
    let help = vcs.remote_commit_help(dir, name, &held, made_on);
    let keep = match (checkout, help.bring) {
        (Checkout::Main, _) => format!(
            "To keep {them}, put the branch on another name before that:\n  {}",
            help.aside
        ),
        (Checkout::Workspace, bring) => {
            let bring = match bring {
                Some(bring) => format!(
                    "bring all that changed there into the workspace:\n  {bring}\nLook at what of it is \
                     missing or different there. Nothing printed is nothing missing:\n  {}",
                    help.show
                ),
                None => format!(
                    "make the changes you want in the workspace yourself, and commit them there: ns cannot \
                     tell which commit of its own they were made on. This shows what would make the \
                     workspace the same as the branch on the remote:\n  {}",
                    help.show
                ),
            };
            format!(
                "To keep {them}, {bring}\nWhen the workspace has all you want, put the branch back, and \
                 have it built on:\n  {drop}\n  ns unit run {id} --decide build --note 'Keep the work of \
                 commit {held}'"
            )
        }
    };
    bail!(
        "the branch {name} on the remote is at {held}, which ns has no record of pushing. Nothing was \
         pushed or merged. {listed}\nTo drop {them}{hint}, put the branch back and run the unit \
         again:\n  {drop}{unpublished}\n{keep}\nOnce the branch is put back, the remote no longer has \
         {them}, and ns goes on without asking again. To find {them} later, note this id: {held}"
    )
}

/// The most commits a refusal lists.
const ONLY_SHOWN: usize = 20;

/// Lists `only`, the commits that a branch put back would lose, for the person who decides on them.
fn only_say(only: &[OnlyCommit]) -> String {
    if only.is_empty() {
        return "It has no commit that is not in the workspace or on the base branch too."
            .to_string();
    }
    let clean = |text: &str| -> String { text.chars().filter(|c| !c.is_control()).collect() };
    let mut said = "Only the remote has, newest first:".to_string();
    for commit in only.iter().take(ONLY_SHOWN) {
        let (author, subject) = (clean(&commit.author), clean(&commit.subject));
        said += &format!("\n- {} by {author}: {subject}", commit.id);
    }
    if only.len() > ONLY_SHOWN {
        said += &format!("\n- and {} more", only.len() - ONLY_SHOWN);
    }
    said
}

/// Points the branch on the remote at `commit` and returns its change request, opened if it has
/// none or only one that was closed without merging. The change request is titled with the subject
/// of the build's commit, a Conventional Commit title that becomes the commit on the base branch
/// when it is squash-merged; one already open is retitled when its title differs, and a merged one
/// never is.
fn publish(
    ctx: &Context,
    dir: &Path,
    branch: &str,
    id: &str,
    commit: &str,
) -> Result<ChangeRequest> {
    let expected = remote_check(ctx, dir, branch, id, commit)?;
    let log = RunLog::open(ctx.vcs.as_ref(), &ctx.vcs.root_find(&ctx.from)?)?;
    log.published_append(id, Published::Pushing, commit)?;
    ctx.vcs
        .branch_push(dir, commit, branch, expected.as_deref())?;
    log.published_append(id, Published::Pushed, commit)?;
    let subject = ctx.vcs.commit_show(dir, commit)?.subject;
    // One closed without merging is passed over: it cannot be merged, and the forge will not
    // reopen it once the branch was force-pushed.
    let existing = ctx
        .forge
        .change_request_get(dir, branch)?
        .filter(|cr| cr.state != ChangeState::Closed);
    let change_request = match existing {
        Some(existing) => {
            // A merged one is left alone: its title is already the commit on the base branch.
            let open = match existing.state {
                ChangeState::Open => true,
                ChangeState::Merged | ChangeState::Closed => false,
            };
            if open && existing.title != subject {
                ctx.forge
                    .change_request_title_set(dir, existing.number, &subject)?;
            }
            // The verification since the change request opened took its own screenshots, and any
            // the description shows are of pages as an earlier build left them. A merged one's
            // are not published again: that would drop the commit its description shows.
            if open {
                let shown = screenshots_publish(ctx, dir, id)?.map(|s| risk::markers_off(&s));
                let body = match summary_find(ctx, dir, id)? {
                    Some(build) => summary_section::update(&existing.body, &build),
                    None => existing.body.clone(),
                };
                let body = body_splice(&body, shown.as_deref());
                if body != existing.body {
                    ctx.forge
                        .change_request_body_set(dir, existing.number, &body)?;
                }
                // It names the commit that was pushed before, and its count.
                if existing.body.contains(APPROVALS_START) {
                    let root = ctx.vcs.root_find(&ctx.from)?;
                    let tip = ctx.vcs.base_fetch(&root)?;
                    approvals_look(ctx, &root, dir, &existing, commit, tip.as_deref())?;
                }
            }
            existing
        }
        None => {
            // Read only here: a taken-over unit has a change request already and may have no `build.md`.
            let unit = ctx.forge.unit_get(dir, ctx.unit)?;
            let build = artifact::read(dir, id, "build.md")?;
            let shown = screenshots_publish(ctx, dir, id)?;
            let body = body_write(&build, shown.as_deref());
            // `status:` labels say where the unit is, so only the unit carries them.
            let labels: Vec<String> = unit
                .labels
                .iter()
                .filter(|l| {
                    ["type:", "area:", "priority:"]
                        .iter()
                        .any(|p| l.starts_with(p))
                })
                .cloned()
                .collect();
            ctx.forge
                .change_request_create(dir, branch, ctx.unit, &subject, &body, &labels)?
        }
    };
    // The assignee is for people to read; a unit does not depend on it.
    if let Err(e) = ctx
        .forge
        .change_request_assignee_add(dir, change_request.number)
    {
        eprintln!("ns: cannot assign the change request: {e:#}");
    }
    // A change shipped though its last review failed is one a person let through, but only when a
    // person said so: a change request someone opened by hand after a failed review is not one.
    let accepted = RunLog::open(ctx.vcs.as_ref(), &ctx.vcs.root_find(&ctx.from)?)?
        .decision_last(id)?
        == Some(Decision::Accept);
    if accepted && Rounds::new(dir, id, "review").last_unmet().is_some() {
        ctx.forge.change_request_label_add(
            dir,
            change_request.number,
            labels::ACCEPTED_WITH_FINDINGS,
        )?;
    }
    artifact::write(dir, id, "ship.md", &format!("{}\n", change_request.url))?;
    Ok(change_request)
}

/// How the wait for a change request's checks ended.
enum Waited {
    Passed,
    /// `Fail` when the code failed them, and the evidence says so; `ChecksInfra` when CI itself
    /// failed them and `ship` is to be tried again.
    Failed(Outcome),
    /// A check a requirement was left to did not run. This is the evidence for `build`, not yet
    /// written, for `ship` may rebase and look again.
    NotRun(String),
}

/// Writes `evidence`, ending in a failing verdict, for `build` to read.
fn evidence_fail_write(dir: &Path, id: &str, evidence: &str) -> Result<()> {
    artifact::write(
        dir,
        id,
        "evidence.md",
        &format!("{evidence}\n{}\n", super::verdict::FAIL_LINE),
    )?;
    Ok(())
}

/// Waits for the checks on change request `number`, running the failed ones again once, and for
/// every check the last verification left a requirement to to have passed. One that has not passed
/// once the others have finished (or none is reported) after the first check had time to start did
/// not run. Each rerun and how it ended is kept in the run log. Without
/// `recheck_locally` these are the only checks a rebased branch gets, so the evidence of a failure
/// holds their output, as a failing local check's would. That goes by the setting and not by
/// whether this call rebased: an earlier `ship` may have, before CI itself failed.
fn checks_wait(ctx: &Context, dir: &Path, number: u64, id: &str) -> Result<Waited> {
    let deferred = super::verify::deferred_list(dir, id)?;
    let required: Vec<String> = deferred.iter().map(|d| d.check.clone()).collect();
    let log = RunLog::open(ctx.vcs.as_ref(), &ctx.vcs.root_find(&ctx.from)?)?;
    let ended = checks_settle(
        &ctx.ship,
        &required,
        &|d| ctx.os.sleep(d),
        || ctx.forge.change_request_checks_get(dir, number),
        || ctx.forge.change_request_checks_rerun(dir, number),
        |mut note| {
            note["unit"] = id.into();
            note["state"] = "ship".into();
            println!("{}", runlog::event_printed(&note));
            log.append(&note)
        },
    )?;
    match ended {
        Ended::Passed(passed) => {
            let missing: Vec<&super::verify::Deferred> = deferred
                .iter()
                .filter(|d| !passed.contains(&d.check))
                .collect();
            if missing.is_empty() {
                return Ok(Waited::Passed);
            }
            let mut names: Vec<&str> = missing.iter().map(|d| d.check.as_str()).collect();
            names.dedup();
            let sections: Vec<&str> = missing.iter().map(|d| d.section.as_str()).collect();
            Ok(Waited::NotRun(format!(
                "The check {} that verify left requirements to did not run on the change \
                 request, or was skipped. Make it run, or prove the requirements another way.\n{}\n",
                names.join(", "),
                sections.join("\n\n")
            )))
        }
        Ended::Failed(names) => {
            let mut evidence = format!(
                "The checks on the change request failed, and again when they ran again: {}. \
                 Fix them.\n",
                names.join(", ")
            );
            if !ctx.ship.recheck_locally {
                evidence.push_str(
                    "`ship` does not run the checks itself after a rebase, so the failure may \
                     come from what the base branch gained.\n",
                );
                evidence.push_str(&checks_output(ctx, dir, number));
            }
            let left: Vec<&str> = deferred
                .iter()
                .filter(|d| names.contains(&d.check))
                .map(|d| d.section.as_str())
                .collect();
            if !left.is_empty() {
                evidence.push_str(&format!(
                    "Verify left these requirements to them:\n{}\n",
                    left.join("\n\n")
                ));
            }
            evidence_fail_write(dir, id, &evidence)?;
            Ok(Waited::Failed(Outcome::Fail))
        }
        // The code is not to blame, so nothing is written for `build`.
        Ended::Infra(names) => {
            eprintln!(
                "ns: CI itself failed the checks on the change request, and again when they ran \
                 again: {}",
                names.join(", ")
            );
            Ok(Waited::Failed(Outcome::ChecksInfra))
        }
    }
}

/// The end of the output of the failed checks on change request `number`, as evidence takes it,
/// or nothing when the forge keeps none or cannot give it, which is said on stderr: the names of
/// the checks are evidence enough to go on.
fn checks_output(ctx: &Context, dir: &Path, number: u64) -> String {
    match ctx.forge.change_request_checks_output(dir, number) {
        Ok(output) if output.trim().is_empty() => String::new(),
        Ok(output) => format!("{}\n", checks::tail(&output, 40)),
        Err(e) => {
            eprintln!("ns: cannot read the output of the failed checks: {e:#}");
            String::new()
        }
    }
}

/// How the checks on a change request ended.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    /// The names of the checks that passed.
    Passed(Vec<String>),
    /// The names of the checks that failed, one of them for the code.
    Failed(Vec<String>),
    /// The names of the checks that failed, every one for CI itself.
    Infra(Vec<String>),
}

/// Looks at the checks with `get` until they end, and runs the failed ones again with `rerun`
/// once before it decides: a check that passes when run again did not fail. Checks that pass
/// without every one of `required` have not ended until `[ship] start` has passed, so a required
/// check the forge reports late is waited for. `note` is given the rerun once the forge has
/// started it, with the names of the checks it runs again, and then how it ended: `passed`,
/// `failed`, `checks_infra`, or `unfinished` when the rerun did not finish in time or its checks
/// could not be read. When the forge refuses the rerun or has nothing to run again, `note` is
/// given `not_rerun` alone and the first failure stands. Each wait between looks is `sleep`, so a
/// stop ends it.
fn checks_settle(
    options: &Options,
    required: &[String],
    sleep: &dyn Fn(Duration) -> Result<()>,
    mut get: impl FnMut() -> Result<Checks>,
    rerun: impl FnOnce() -> Result<Rerun>,
    mut note: impl FnMut(serde_json::Value) -> Result<()>,
) -> Result<Ended> {
    let first = checks_end(options, required, sleep, &mut get, NoneReported::Passes)?;
    let names = match &first {
        Ended::Passed(_) => return Ok(first),
        Ended::Failed(names) | Ended::Infra(names) => names.clone(),
    };
    match rerun() {
        Ok(Rerun::Started) => {}
        Ok(Rerun::Nothing) => {
            note(json!({ "rerun": names, "result": "not_rerun" }))?;
            return Ok(first);
        }
        Err(e) => {
            eprintln!("ns: cannot run the failed checks again: {e:#}");
            note(json!({ "rerun": names, "result": "not_rerun" }))?;
            return Ok(first);
        }
    }
    note(json!({ "rerun": names }))?;
    // The forge gets a moment to start the rerun.
    sleep(options.poll)?;
    let again = checks_end(options, required, sleep, &mut get, NoneReported::Waits);
    let result = match &again {
        Ok(Ended::Passed(_)) => "passed",
        Ok(Ended::Failed(_)) => "failed",
        Ok(Ended::Infra(_)) => "checks_infra",
        Err(_) => "unfinished",
    };
    note(json!({ "rerun": names, "result": result }))?;
    again
}

/// What checks that no one reports mean once `[ship] start` has passed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NoneReported {
    /// The repository has no checks, so they passed.
    Passes,
    /// A rerun the forge has not reported yet, so they are waited for.
    Waits,
}

/// Looks at the checks with `get` until they end or `[ship] timeout` passes. Checks that passed
/// without one of `required` end once `[ship] start` has passed. Each wait between looks is
/// `sleep`.
fn checks_end(
    options: &Options,
    required: &[String],
    sleep: &dyn Fn(Duration) -> Result<()>,
    get: &mut impl FnMut() -> Result<Checks>,
    none_reported: NoneReported,
) -> Result<Ended> {
    let started = Instant::now();
    loop {
        match get()? {
            Checks::Passed(names) if required.iter().all(|r| names.contains(r)) => {
                return Ok(Ended::Passed(names))
            }
            Checks::Passed(names) if started.elapsed() >= options.start => {
                return Ok(Ended::Passed(names))
            }
            Checks::Failed(names) => return Ok(Ended::Failed(names)),
            Checks::Infra(names) => return Ok(Ended::Infra(names)),
            Checks::NoneReported
                if none_reported == NoneReported::Passes && started.elapsed() >= options.start =>
            {
                return Ok(Ended::Passed(Vec::new()))
            }
            Checks::NoneReported | Checks::Pending | Checks::Passed(_)
                if started.elapsed() >= options.timeout =>
            {
                bail!("the checks on the change request did not finish in time")
            }
            Checks::NoneReported | Checks::Pending | Checks::Passed(_) => sleep(options.poll)?,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;

    use serde_json::Value;

    use super::*;
    use crate::os;

    #[test]
    fn a_long_list_of_commits_is_cut_and_says_how_many_more_there_are() {
        let commits = |n: usize| -> Vec<OnlyCommit> {
            let commit = |i| OnlyCommit {
                id: format!("id{i}"),
                author: "Bob\u{1b}[2J".to_string(),
                subject: format!("fix: {i}"),
            };
            (1..=n).map(commit).collect()
        };
        let all = only_say(&commits(ONLY_SHOWN));
        assert!(all.ends_with("\n- id20 by Bob[2J: fix: 20"), "{all}");
        let cut = only_say(&commits(ONLY_SHOWN + 3));
        assert_eq!(cut, format!("{all}\n- and 3 more"));
    }

    /// Options that give the checks `start` to be reported and `timeout` to finish.
    fn waiting(start: u64, timeout: u64) -> Options {
        Options {
            merge: false,
            poll: Duration::ZERO,
            timeout: Duration::from_secs(timeout),
            start: Duration::from_secs(start),
            queue: false,
            reserve_after_conflict: false,
            max_base_moves: 0,
            recheck_locally: true,
            risk: risk::Mode::Record,
        }
    }

    /// How checks that the forge reports as `reported`, one answer per look, end under `options`,
    /// with the reruns asked for and the notes made. A rerun ends as `rerun` says.
    fn settled_with(
        options: &Options,
        reported: Vec<Checks>,
        rerun: fn() -> Result<Rerun>,
    ) -> (Result<Ended>, usize, Vec<Value>) {
        settled_requiring(options, &[], reported, rerun)
    }

    /// `settled_with`, waiting for each check in `required` to pass.
    fn settled_requiring(
        options: &Options,
        required: &[String],
        reported: Vec<Checks>,
        rerun: fn() -> Result<Rerun>,
    ) -> (Result<Ended>, usize, Vec<Value>) {
        let reported = RefCell::new(VecDeque::from(reported));
        let reruns = RefCell::new(0);
        let mut notes = Vec::new();
        let ended = checks_settle(
            options,
            required,
            &|_| Ok(()),
            || {
                Ok(reported
                    .borrow_mut()
                    .pop_front()
                    .expect("looked once too often"))
            },
            || {
                *reruns.borrow_mut() += 1;
                rerun()
            },
            |note| {
                notes.push(note);
                Ok(())
            },
        );
        (ended, reruns.into_inner(), notes)
    }

    /// `settled_with` given an hour for everything, for checks that end.
    fn settled(reported: Vec<Checks>, rerun: fn() -> Result<Rerun>) -> (Ended, usize, Vec<Value>) {
        let (ended, reruns, notes) = settled_with(&waiting(3600, 3600), reported, rerun);
        (ended.unwrap(), reruns, notes)
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn the_screenshots_are_put_in_a_description_and_the_rest_of_it_is_kept() {
        let shown = "<!-- ns-screenshots -->\nnew\n<!-- /ns-screenshots -->";
        for (body, shown, expected) in [
            ("Words.", Some(shown), "Words.\n\n<!-- ns-screenshots -->\nnew\n<!-- /ns-screenshots -->"),
            (
                "Words.\n\nCloses #5\n",
                Some(shown),
                "Words.\n\n<!-- ns-screenshots -->\nnew\n<!-- /ns-screenshots -->\n\nCloses #5\n",
            ),
            (
                "Quotes <!-- ns-screenshots --> here.\r\n\r\n<!-- ns-screenshots -->\r\nold\r\n<!-- /ns-screenshots -->\r\n\r\nMore.",
                Some(shown),
                "Quotes <!-- ns-screenshots --> here.\n\n<!-- ns-screenshots -->\nnew\n<!-- /ns-screenshots -->\n\nMore.",
            ),
            ("A.\n\n<!-- ns-screenshots -->\nold\n<!-- /ns-screenshots -->", None, "A."),
            ("Words.\n", None, "Words.\n"),
            ("", Some(shown), shown),
        ] {
            assert_eq!(body_splice(body, shown), expected, "{body:?}");
        }
    }

    #[test]
    fn checks_that_pass_are_not_run_again() {
        let (ended, reruns, notes) =
            settled(vec![Checks::Pending, Checks::Passed(Vec::new())], || {
                Ok(Rerun::Started)
            });
        assert_eq!(ended, Ended::Passed(Vec::new()));
        assert_eq!(reruns, 0);
        assert!(notes.is_empty());
    }

    #[test]
    fn a_stop_while_the_checks_are_pending_ends_the_wait_with_the_stop() {
        let looks = RefCell::new(0);
        let ended = checks_settle(
            &waiting(3600, 3600),
            &[],
            &|_| Err(os::Stopped(os::Stop::RunnerStop).into()),
            || {
                *looks.borrow_mut() += 1;
                Ok(Checks::Pending)
            },
            || unreachable!("a stopped wait runs nothing again"),
            |_| unreachable!("a stopped wait notes nothing"),
        );
        assert_eq!(
            os::stopped_of(&ended.unwrap_err()),
            Some(os::Stop::RunnerStop)
        );
        assert_eq!(looks.into_inner(), 1);
    }

    #[test]
    fn a_check_that_passes_when_run_again_is_not_a_failure() {
        let (ended, reruns, notes) = settled(
            vec![
                Checks::Failed(names(&["e2e"])),
                Checks::Pending,
                Checks::Passed(Vec::new()),
            ],
            || Ok(Rerun::Started),
        );
        assert_eq!(ended, Ended::Passed(Vec::new()));
        assert_eq!(reruns, 1);
        assert_eq!(
            notes,
            [
                serde_json::json!({ "rerun": ["e2e"] }),
                serde_json::json!({ "rerun": ["e2e"], "result": "passed" }),
            ]
        );
    }

    #[test]
    fn a_check_that_fails_twice_is_the_codes_failure() {
        let (ended, reruns, notes) = settled(
            vec![
                Checks::Failed(names(&["test"])),
                Checks::Failed(names(&["test"])),
            ],
            || Ok(Rerun::Started),
        );
        assert_eq!(ended, Ended::Failed(names(&["test"])));
        assert_eq!(reruns, 1);
        assert_eq!(
            notes[1],
            serde_json::json!({ "rerun": ["test"], "result": "failed" })
        );
    }

    #[test]
    fn a_check_ci_broke_twice_is_cis_failure() {
        let (ended, reruns, notes) = settled(
            vec![
                Checks::Infra(names(&["e2e"])),
                Checks::Infra(names(&["e2e"])),
            ],
            || Ok(Rerun::Started),
        );
        assert_eq!(ended, Ended::Infra(names(&["e2e"])));
        assert_eq!(reruns, 1);
        assert_eq!(
            notes[1],
            serde_json::json!({ "rerun": ["e2e"], "result": "checks_infra" })
        );
    }

    #[test]
    fn a_rerun_the_forge_refuses_decides_on_the_first_failure() {
        let (ended, reruns, notes) = settled(vec![Checks::Infra(names(&["e2e"]))], || {
            anyhow::bail!("HTTP 403")
        });
        assert_eq!(ended, Ended::Infra(names(&["e2e"])));
        assert_eq!(reruns, 1);
        assert_eq!(
            notes,
            [serde_json::json!({ "rerun": ["e2e"], "result": "not_rerun" })]
        );
    }

    #[test]
    fn failed_checks_the_forge_cannot_run_again_decide_on_the_first_failure() {
        let (ended, reruns, notes) =
            settled(vec![Checks::Failed(names(&["e2e"]))], || Ok(Rerun::Nothing));
        assert_eq!(ended, Ended::Failed(names(&["e2e"])));
        assert_eq!(reruns, 1);
        assert_eq!(
            notes,
            [serde_json::json!({ "rerun": ["e2e"], "result": "not_rerun" })]
        );
    }

    #[test]
    fn no_checks_reported_after_a_rerun_are_waited_for_not_passed() {
        let (ended, reruns, _) = settled_with(
            &waiting(0, 3600),
            vec![
                Checks::Failed(names(&["e2e"])),
                Checks::NoneReported,
                Checks::Failed(names(&["e2e"])),
            ],
            || Ok(Rerun::Started),
        );
        assert_eq!(ended.unwrap(), Ended::Failed(names(&["e2e"])));
        assert_eq!(reruns, 1);
    }

    #[test]
    fn a_rerun_that_does_not_finish_in_time_is_logged_unfinished() {
        let (ended, _, notes) = settled_with(
            &waiting(0, 0),
            vec![Checks::Failed(names(&["e2e"])), Checks::Pending],
            || Ok(Rerun::Started),
        );
        assert_eq!(
            ended.unwrap_err().to_string(),
            "the checks on the change request did not finish in time"
        );
        assert_eq!(
            notes,
            [
                serde_json::json!({ "rerun": ["e2e"] }),
                serde_json::json!({ "rerun": ["e2e"], "result": "unfinished" }),
            ]
        );
    }

    #[test]
    fn a_required_check_reported_late_is_waited_for() {
        let (ended, reruns, _) = settled_requiring(
            &waiting(3600, 3600),
            &names(&["Check"]),
            vec![
                Checks::Passed(names(&["lint"])),
                Checks::Passed(names(&["lint", "Check"])),
            ],
            || Ok(Rerun::Started),
        );
        assert_eq!(ended.unwrap(), Ended::Passed(names(&["lint", "Check"])));
        assert_eq!(reruns, 0);
    }

    #[test]
    fn checks_that_pass_without_a_required_one_end_once_start_has_passed() {
        let (ended, reruns, _) = settled_requiring(
            &waiting(0, 3600),
            &names(&["Check"]),
            vec![Checks::Passed(names(&["lint"]))],
            || Ok(Rerun::Started),
        );
        assert_eq!(ended.unwrap(), Ended::Passed(names(&["lint"])));
        assert_eq!(reruns, 0);
    }

    #[test]
    fn checks_that_pass_without_a_required_one_time_out_before_start() {
        let (ended, _, _) = settled_requiring(
            &waiting(3600, 0),
            &names(&["Check"]),
            vec![Checks::Passed(names(&["lint"]))],
            || Ok(Rerun::Started),
        );
        assert_eq!(
            ended.unwrap_err().to_string(),
            "the checks on the change request did not finish in time"
        );
    }
}
