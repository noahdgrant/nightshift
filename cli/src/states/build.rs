use std::path::{Path, PathBuf};

use anyhow::{bail, Context as _, Result};

use super::build_summary::{self, BuildSummary, Missing};
use super::resolution::{self, Lap};
use super::verdict::{self, Verdict};
use super::{base, passed, review, standards};
use super::{session_run, Context, Done, BUILT_SNAPSHOT};
use crate::artifact;
use crate::checks;
use crate::closing_line;
use crate::forge::Unit;
use crate::harness::{halt_of, unclaimed_of, Reply, Task, TimedOut};
use crate::manifest::Place;
use crate::runlog::RunLog;
use crate::skill;
use crate::state::{Outcome, State};

/// What the last build run did wrong, kept for the next one.
const PROBLEM: &str = "build.problem";

/// What a build is told before the summary an earlier build of the unit left. A later build, such
/// as one that resolves a rebase conflict, otherwise writes a summary of its own work alone, and
/// review judges the whole change by it.
const EARLIER_SUMMARY: &str = "# The summary of the earlier build\n\n\
    An earlier build of this unit left the summary below. Yours replaces it, so it must still \
    describe the unit's whole change: keep what still holds, among it the **Assumptions**, \
    `## Risk`, `## How to revert` and `## Defend this`, change what your work made untrue, and add \
    what you changed.";

/// How many times a build hands failed checks back to its own session before it goes wrong.
const CHECKS_FIXES: usize = 2;

/// Has the harness implement the unit in the unit's workspace and commit its work as one commit,
/// and keeps the summary the harness marked as `build.md` and a snapshot of the result, for `verify` to
/// hold the workspace to. The harness owns the commit and its message. `build` only makes sure
/// nothing is left uncommitted and the branch holds one commit; a build that did not goes wrong,
/// and its next run is told what. A message that does not close the unit is given the line that
/// does.
pub fn run(ctx: &mut Context) -> Result<Done> {
    let dir = ctx
        .workspace
        .as_ref()
        .context("build ran before setup made a workspace")?
        .path
        .clone();
    let id = ctx.unit.to_string();
    let unit = super::unit_described_get(ctx)?;
    let evidence = verdict::evidence_ending_in(&dir, &id, Verdict::Fail);
    let problem = artifact::read(&dir, &id, PROBLEM).ok();
    let earlier = BuildSummary::read(&dir, &id).ok();
    let base = ctx.vcs.workspace_base_find(&dir)?;
    let root = ctx.vcs.root_find(&ctx.from)?;
    let (skill, checks_note) = prompt_inputs(&dir, &root)?;
    let told = prompt(
        &skill,
        &unit,
        &base,
        checks_note.as_deref(),
        earlier.as_ref().map(BuildSummary::as_str),
        evidence.as_deref(),
        problem.as_deref(),
    );
    let reply = session_run(
        ctx,
        State::Build,
        &Task {
            dir: dir.clone(),
            prompt: told.clone(),
            write: true,
            model: ctx.model_find(Place::Build)?,
            effort: ctx.effort_find(Place::Build)?,
            timeout: ctx.harness_timeout,
            resume: None,
            needs: crate::harness::Needs::Anything,
            keeps_workspace: false,
            env: Default::default(),
            events: None,
        },
    )?;
    if !reply.success {
        // A summary it marked before it failed is still the latest. Its transcript has the rest.
        summary_keep(ctx, &dir, &id, &reply)?;
        bail!("the harness did not finish the build");
    }
    let mut summary = summary_keep(ctx, &dir, &id, &reply)?;
    let log = RunLog::open(ctx.vcs.as_ref(), &root)?;
    let mut session = reply.session.clone();
    // Asked before the checks, so whatever the asking changes is checked too.
    if summary.is_none() {
        ctx.vcs.workspace_base_anchor(&root, &dir)?;
        let base = ctx.vcs.workspace_base_find(&dir)?;
        let diff = ctx.vcs.change_diff(&dir, &base, "HEAD")?;
        let missing = Missing::Build {
            told: &told,
            diff: &diff,
        };
        let ask = build_summary::ask(missing, &reply.text);
        let asked = resume(ctx, &dir, session.clone(), ask)?;
        if let Some(asked) = asked {
            summary = summary_keep(ctx, &dir, &id, &asked)?;
            session = asked.session.or(session);
        }
        let result = if summary.is_some() {
            "answered"
        } else {
            "unanswered"
        };
        log.summary_ask_append(&id, result)?;
    }
    let mut fixes = 0;
    loop {
        // Its commits are not all on the branch yet, so there is nothing to count or check.
        if ctx.vcs.workspace_rebasing(&dir)?.is_some() {
            let problem = format!(
                "The last build ended with a rebase unfinished. When it still is, {}.",
                ctx.vcs.rebase_finish_help()
            );
            artifact::write(&dir, &id, PROBLEM, &problem)?;
            bail!("{problem}");
        }
        // The build may have rebased onto a base branch that moved, so the commits are counted
        // from where the branch now sits on it.
        ctx.vcs.workspace_base_anchor(&root, &dir)?;
        let base = ctx.vcs.workspace_base_find(&dir)?;
        if ctx.vcs.workspace_contains(&dir, &base)? {
            let n = ctx.vcs.workspace_commits_count(&dir, &base)?;
            if n > 1 {
                let Some(squashed) = squash(ctx, &log, &dir, &id, session.clone(), n)? else {
                    return Ok(done(Outcome::Unresumable, summary));
                };
                summary = summary_keep(ctx, &dir, &id, &squashed)?.or(summary);
            }
        }
        if let Some(problem) = what_is_left(ctx, &dir, &base)? {
            artifact::write(&dir, &id, PROBLEM, &problem)?;
            bail!("{problem}");
        }
        // Here, so the checks and the states after them see the commit that ships.
        let said = ctx.vcs.commit_show(&dir, "HEAD")?;
        if let Some(message) = closing_line::add(&said.subject, &said.body, ctx.unit) {
            ctx.vcs.workspace_commit_reword(&dir, &message)?;
        }
        let report = checks::run(
            ctx.vcs.as_ref(),
            ctx.os.as_ref(),
            &root,
            &dir,
            &ctx.unit_env()?,
            false,
            ctx.checks_timeout,
        )?;
        let head = ctx.vcs.workspace_head_find(&dir)?;
        checks::last_run_keep(&dir, &id, &head, report.as_ref())?;
        let Some(report) = report else {
            break;
        };
        if report.passed {
            break;
        }
        let problem = format!(
            "The checks failed:\n{}\nFix them.",
            checks::tail(&report.output, 40)
        );
        if fixes == CHECKS_FIXES {
            log.checks_fix_append(&id, "limit")?;
        } else if let Some(fixed) = checks_fix(ctx, &log, &dir, &id, &mut session, &problem)? {
            summary = summary_keep(ctx, &dir, &id, &fixed)?.or(summary);
            fixes += 1;
            continue;
        }
        artifact::write(&dir, &id, PROBLEM, &problem)?;
        bail!("the checks failed");
    }
    if summary.is_none() {
        let problem = format!(
            "The last build wrote no build summary. End with one, with the line `{}` first.",
            build_summary::MARKER
        );
        artifact::write(&dir, &id, PROBLEM, &problem)?;
        bail!("the build wrote no build summary");
    }
    artifact::remove(&dir, &id, PROBLEM)?;
    let head = ctx.vcs.workspace_head_find(&dir)?;
    // What a lap leaves out nothing judges again, so it is decided on a base no session chose.
    let base = || Ok(base::judged(ctx, State::Build, &head)?.commit());
    let resolved = match resolution::lap_decide(ctx.vcs.as_ref(), &dir, &id, base)? {
        Some(Lap::Short { why, .. }) => Some(("short", why)),
        Some(Lap::Full { why }) => Some(("full", why)),
        // `verify` logs what it does with these.
        Some(Lap::Fix { .. } | Lap::FixFull { .. } | Lap::BeforeShip { .. }) | None => None,
    };
    if let Some((kind, why)) = resolved {
        log.append(&serde_json::json!({
            "unit": id, "state": "build", "lap": kind, "why": why,
        }))?;
    }
    let snapshot = ctx.vcs.workspace_snapshot(&dir)?;
    artifact::write(&dir, &id, BUILT_SNAPSHOT, &snapshot)?;
    // After `ship` sent the unit back for a reason that was not the code, the code may be what the
    // last review passed: `verify` and `review` would judge it again for nothing.
    if let Some(seen) = review::passed_unchanged(ctx, &dir, &id)? {
        // No review reads what this build wrote, and the change request shows a person the summary.
        BuildSummary::reviewed_restore(&dir, &id)?;
        let (made, both) = (passed::Made::ByBuild, [seen.as_str(), &head]);
        let carried = passed::carry(ctx, &root, &dir, State::Build, made, both, None)?;
        if let passed::Carried::No(why) = carried {
            eprintln!("ns: the unit's branch is judged again at {head}: {why}");
        }
        let judged = log.judged(&id)?;
        // `ship` goes by the run log, so what it does not hold is judged again.
        if judged.reviewed.as_ref() != Some(&head) {
            return Ok(done(Outcome::Pass, summary));
        }
        if !resolution::verified_for_ship(&dir, &id) || judged.verified.as_ref() != Some(&head) {
            resolution::before_ship_keep(&dir, &id)?;
            return Ok(done(Outcome::Pass, summary));
        }
        log.append(&serde_json::json!({
            "unit": id, "state": "build", "skipped": ["verify", "review"],
            "why": format!("the code is the code the last review passed, at {seen}"),
        }))?;
        return Ok(done(Outcome::Unchanged, summary));
    }
    Ok(done(Outcome::Pass, summary))
}

/// Keeps the summary the session of `reply` marked, if any, as `build.md` and returns its path. A
/// `build.md` of an earlier session stays as it is when this one marked none.
fn summary_keep(ctx: &Context, dir: &Path, id: &str, reply: &Reply) -> Result<Option<PathBuf>> {
    BuildSummary::find(ctx.harness.as_ref(), reply)
        .map(|summary| summary.write(dir, id))
        .transpose()
}

fn done(outcome: Outcome, summary: Option<PathBuf>) -> Done {
    let mut done = Done::from(outcome);
    done.facts.artifact = summary;
    done
}

/// Has the build's own session, resumed, squash the `n` commits it left into one. That is not an
/// attempt: the build goes on to count the commits as usual. `None` when the session cannot be
/// resumed.
fn squash(
    ctx: &Context,
    log: &RunLog,
    dir: &Path,
    id: &str,
    session: Option<String>,
    n: usize,
) -> Result<Option<Reply>> {
    let prompt = format!(
        "The branch holds {n} commits on top of the base. Squash them into one commit whose \
         message summarises all of them, in the repository's commit style. Leave nothing \
         uncommitted."
    );
    let squashed = resume(ctx, dir, session, prompt)?;
    let result = if squashed.is_some() {
        "squashed"
    } else {
        "unresumable"
    };
    log.squash_append(id, result, n)?;
    Ok(squashed)
}

/// Hands the checks that failed after the build, as `problem` says, back to the build's own
/// session to fix, and keeps in `session` the id to resume it by next. That is not an attempt: the
/// build checks its work again as usual. The reply that fixed them, or `None` when the session cannot be resumed, and the build
/// goes wrong as it would with no session to hand the checks back to.
fn checks_fix(
    ctx: &Context,
    log: &RunLog,
    dir: &Path,
    id: &str,
    session: &mut Option<String>,
    problem: &str,
) -> Result<Option<Reply>> {
    let prompt = format!(
        "{problem} Keep your work as one commit on the branch, amending it, and leave nothing \
         uncommitted."
    );
    let fixed = resume(ctx, dir, session.clone(), prompt);
    // Also when the session was cut short, for the log has nothing else that says the checks failed.
    log.checks_fix_append(
        id,
        match &fixed {
            Ok(Some(_)) => "resumed",
            Ok(None) => "unresumable",
            Err(_) => "unfinished",
        },
    )?;
    let fixed = fixed?;
    if let Some(id) = fixed.as_ref().and_then(|reply| reply.session.clone()) {
        *session = Some(id);
    }
    Ok(fixed)
}

/// Resumes the build's `session` with `prompt`. `None` when there is no session to resume, or it
/// did not finish. A time limit, a halt or an unclaimed offer is an error, as for any
/// session, for the run to handle.
fn resume(
    ctx: &Context,
    dir: &Path,
    session: Option<String>,
    prompt: String,
) -> Result<Option<Reply>> {
    let Some(session) = session else {
        return Ok(None);
    };
    let resumed = session_run(
        ctx,
        State::Build,
        &Task {
            dir: dir.to_path_buf(),
            prompt,
            write: true,
            model: ctx.model_find(Place::Build)?,
            effort: ctx.effort_find(Place::Build)?,
            timeout: ctx.harness_timeout,
            resume: Some(session),
            needs: crate::harness::Needs::Anything,
            keeps_workspace: false,
            env: Default::default(),
            events: None,
        },
    );
    match resumed {
        Ok(r) if r.success => Ok(Some(r)),
        Ok(_) => Ok(None),
        Err(e)
            if e.downcast_ref::<TimedOut>().is_some()
                || halt_of(&e).is_some()
                || unclaimed_of(&e).is_some() =>
        {
            Err(e)
        }
        Err(_) => Ok(None),
    }
}

/// What a finished build got wrong about its commits, if anything: it must leave nothing
/// uncommitted and exactly one commit on the branch.
fn what_is_left(ctx: &Context, dir: &Path, base: &str) -> Result<Option<String>> {
    // A commit that held work for a rebase is not the build's own.
    ctx.vcs.workspace_changes_restore(dir)?;
    let left = ctx.vcs.workspace_changes_list(dir)?;
    if !left.is_empty() {
        return Ok(Some(format!(
            "The last build left uncommitted changes: {}. Commit them.",
            left.join(", ")
        )));
    }
    if !ctx.vcs.workspace_contains(dir, base)? {
        return Ok(Some(format!(
            "The branch does not sit on commit {base}. Rebase onto the base branch."
        )));
    }
    Ok(match ctx.vcs.workspace_commits_count(dir, base)? {
        1 => None,
        0 => Some("The last build left no commit on the branch. Commit your work.".into()),
        n => Some(format!(
            "The last build left {n} commits on the branch. Squash them into one."
        )),
    })
}

/// Tells the harness that ns runs the repository's checks after it, and with what, so it does not
/// spend its own time limit on them.
fn checks_note() -> Result<String> {
    let ns = std::env::current_exe().context("cannot find the ns program")?;
    Ok(format!(
        "ns runs the repository's checks with `{} check` after you finish and hands back to you \
         what fails, so do not run them yourself: run only the tests and tools your change touches.",
        ns.display()
    ))
}

/// What `build` is given for a unit with this `title` and `body`, started on `base`, as a first
/// attempt: no earlier findings. `ns replay run` builds with it in a workspace of its own.
pub(crate) fn replay_prompt(dir: &Path, title: &str, body: &str, base: &str) -> Result<String> {
    let unit = Unit {
        number: 0,
        title: title.to_string(),
        body: body.to_string(),
        labels: Vec::new(),
        milestone: None,
        native_type: None,
        from_team: true,
        url: String::new(),
        closed: false,
    };
    let (skill, note) = prompt_inputs(dir, dir)?;
    Ok(prompt(
        &skill,
        &unit,
        base,
        note.as_deref(),
        None,
        None,
        None,
    ))
}

/// The skill text and the checks note every build prompt starts from, for `run` and for
/// `replay_prompt` alike, so a replay sends what `ns unit run` sends. The skill ends in the coding
/// standards `root` holds, the text the review judges by.
fn prompt_inputs(dir: &Path, root: &Path) -> Result<(String, Option<String>)> {
    // The build tells the harness to follow the test-driven loop, so the loop goes with it.
    let skill = format!(
        "{}\n\n{}",
        skill::load_for_unit(skill::BUILD)?,
        skill::load(skill::TDD)?
    );
    let skill = standards::instructions(&skill, standards::read(root).trim_end());
    let note = checks::command_find(dir)?
        .is_some()
        .then(checks_note)
        .transpose()?;
    Ok((skill, note))
}

fn prompt(
    skill: &str,
    unit: &Unit,
    base: &str,
    checks_note: Option<&str>,
    earlier: Option<&str>,
    evidence: Option<&str>,
    problem: Option<&str>,
) -> String {
    let mut prompt = format!(
        "{}\n\n# The unit\n\n## {}\n\n{}\n\nThe branch started at commit {base}.\n",
        skill, unit.title, unit.body
    );
    if let Some(note) = checks_note {
        prompt.push_str(&format!("\n{note}\n"));
    }
    if let Some(earlier) = earlier {
        prompt.push_str(&format!("\n{EARLIER_SUMMARY}\n\n{earlier}\n"));
    }
    if let Some(evidence) = evidence {
        prompt.push_str(&format!(
            "\n# A check of your earlier work found it wrong\n\n{evidence}\n"
        ));
    }
    if let Some(problem) = problem {
        prompt.push_str(&format!("\n# {problem}\n"));
    }
    prompt
}
