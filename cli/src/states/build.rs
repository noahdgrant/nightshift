use std::collections::BTreeMap;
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
use crate::harness::{halt_of, unclaimed_of, Reply, Task, TimedOut, Writes};
use crate::manifest::Place;
use crate::runlog::RunLog;
use crate::skill;
use crate::state::{Outcome, State};

const PROBLEM: &str = "build.problem";

/// Without it a later build, such as one that resolves a rebase conflict, writes a summary of its
/// own work alone, and review judges the whole change by it.
const EARLIER_SUMMARY: &str = "# The summary of the earlier build\n\n\
    An earlier build of this unit left the summary below. Yours replaces it, so it must still \
    describe the unit's whole change: keep what still holds, among it the **Assumptions**, \
    `## Risk`, `## How to revert` and `## Defend this`, run the scenario of `## Evidence` again when \
    your work can have changed what it shows, change what your work made untrue, and add what you \
    changed.";

const CHECKS_FIXES_MAX: usize = 2;

/// The harness owns the commit and its message. `build` only makes sure nothing is left uncommitted
/// and the branch holds one commit.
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
    // Asked before the session, for a remote that fails then costs none.
    let base_branch = ctx.vcs.base_branch_find(&root)?;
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
            writes: Writes::Workspace,
            model: ctx.model_find(Place::Build)?,
            effort: ctx.effort_find(Place::Build)?,
            timeout: ctx.harness_timeout,
            resume: None,
            needs: crate::harness::Needs::Anything,
            keeps_workspace: false,
            env: BTreeMap::new(),
            events: None,
        },
    )?;
    if !reply.success {
        // A summary it marked before it failed is still the latest.
        summary_keep(ctx, &dir, &id, &reply)?;
        bail!("the harness did not finish the build");
    }
    let mut summary = summary_keep(ctx, &dir, &id, &reply)?;
    let log = RunLog::open(ctx.vcs.as_ref(), &root)?;
    let mut session = reply.session.clone();
    // Asked before the checks, so whatever the asking changes is checked too.
    if summary.is_none() {
        base_anchor(ctx, &dir, base_branch.as_deref())?;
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
        // The commits of an unfinished rebase are not all on the branch yet, so there is nothing to
        // count or check.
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
        base_anchor(ctx, &dir, base_branch.as_deref())?;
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
        // Before the checks, so they and the states after them see the commit that ships.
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
        if fixes == CHECKS_FIXES_MAX {
            log.checks_fix_append(&id, "limit")?;
        } else if let Some(fixed) = checks_fix(ctx, &log, &dir, &id, &mut session, &problem)? {
            summary = summary_keep(ctx, &dir, &id, &fixed)?.or(summary);
            fixes = fixes.saturating_add(1);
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
        Some(Lap::Fix { .. } | Lap::FixFull { .. }) | None => None,
    };
    if let Some((kind, why)) = resolved {
        log.append(&serde_json::json!({
            "unit": id, "state": "build", "lap": kind, "why": why,
        }))?;
    }
    let snapshot = ctx.vcs.workspace_snapshot(&dir)?;
    artifact::write(&dir, &id, BUILT_SNAPSHOT, &snapshot)?;
    // After `ship` sent the unit back for a reason that was not the code, the code may be what the
    // last review passed, which would judge it again for nothing.
    if let Some(seen) = review::passed_unchanged(ctx, &dir, &id) {
        // No review reads what this build wrote, and the change request shows a person the summary.
        BuildSummary::reviewed_restore(&dir, &id)?;
        let (made, both) = (passed::Made::ByBuild, [seen.as_str(), &head]);
        let carried = passed::carry(ctx, &root, &dir, State::Build, made, both, None)?;
        if let passed::Carried::No(why) = carried {
            eprintln!("ns: the unit's branch is judged again at {head}: {why}");
        }
        let judged = log.judged(&id)?;
        // `ship` goes by the run log, so what it does not hold is judged again.
        if judged.reviewed.as_ref() != Some(&head) || judged.proven.as_ref() != Some(&head) {
            return Ok(done(Outcome::Pass, summary));
        }
        log.append(&serde_json::json!({
            "unit": id, "state": "build", "skipped": ["review"],
            "why": format!("the code is the code the last review passed, at {seen}"),
        }))?;
        return Ok(done(Outcome::Unchanged, summary));
    }
    Ok(done(Outcome::Pass, summary))
}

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

fn base_anchor(ctx: &Context, dir: &Path, base_branch: Option<&str>) -> Result<()> {
    match base_branch {
        Some(base_branch) => ctx.vcs.workspace_base_anchor(dir, base_branch),
        None => Ok(()),
    }
}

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

/// `None` also when the session did not finish. A time limit, a halt or an unclaimed offer is an
/// error, as for any session, for the run to handle.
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
            writes: Writes::Workspace,
            model: ctx.model_find(Place::Build)?,
            effort: ctx.effort_find(Place::Build)?,
            timeout: ctx.harness_timeout,
            resume: Some(session),
            needs: crate::harness::Needs::Anything,
            keeps_workspace: false,
            env: BTreeMap::new(),
            events: None,
        },
    );
    match resumed {
        Ok(r) if r.success => Ok(Some(r)),
        Err(e)
            if e.downcast_ref::<TimedOut>().is_some()
                || halt_of(&e).is_some()
                || unclaimed_of(&e).is_some() =>
        {
            Err(e)
        }
        Ok(_) | Err(_) => Ok(None),
    }
}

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

fn checks_note() -> Result<String> {
    let ns = std::env::current_exe().context("cannot find the ns program")?;
    Ok(format!(
        "ns runs the repository's checks with `{} check` after you finish and hands back to you \
         what fails, so do not run them yourself: run only the tests and tools your change touches.",
        ns.display()
    ))
}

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

/// For `run` and `replay_prompt` alike, so a replay sends what `ns unit run` sends.
fn prompt_inputs(dir: &Path, root: &Path) -> Result<(String, Option<String>)> {
    let skill = standards::instructions(
        &skill::load_for_unit(skill::BUILD)?,
        standards::read(root).trim_end(),
    );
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
