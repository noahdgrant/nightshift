//! `ns replay run --risk`: ask the risk classifier about changes that merged, to see what it would
//! have held before `[merge] risk` lets it hold anything.

use std::collections::BTreeSet;
use std::io::IsTerminal;
use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context as _, Result};
use serde_json::{json, Value};

use super::{session, start_decided, Env, ReplayArgs};
use crate::forge::codeowners::{self, Owners};
use crate::forge::{ChangeState, Forge};
use crate::harness::Sessions;
use crate::manifest::{self, Place};
use crate::runlog::RunLog;
use crate::states::review_page;
use crate::states::risk::{self, Risk};
use crate::vcs::Vcs;
use crate::{forge, harness, vcs, workspace};

/// A unit's change as it merged.
struct Merged {
    unit: u64,
    title: String,
    url: String,
    diff: String,
}

/// The units the run log says reached `done` or that a person merged, by number. The forge says which
/// of them merged.
fn units_past(events: &[Value]) -> Vec<u64> {
    let units: BTreeSet<u64> = events
        .iter()
        .filter(|e| e["to"] == "done" || e["merged"].is_u64())
        .filter_map(|e| e["unit"].as_str()?.parse().ok())
        .collect();
    units.into_iter().collect()
}

/// The change of `unit` as it merged, or `None` when its change request has not merged.
fn merged_find(vcs: &dyn Vcs, forge: &dyn Forge, root: &Path, unit: u64) -> Result<Option<Merged>> {
    let branch = workspace::locate(root, &unit.to_string())?.branch;
    let Some(cr) = forge
        .change_request_get(root, &branch)?
        .filter(|cr| cr.state == ChangeState::Merged)
    else {
        return Ok(None);
    };
    let commit = cr
        .merged_as
        .context("the forge does not say which commit it merged as")?;
    // Fetches the commit when the repository does not have it yet.
    vcs.commit_contains(root, &commit, &commit)?;
    let diff = vcs.commit_show(root, &commit)?.diff;
    if diff.trim().is_empty() {
        bail!("commit {commit} shows no change, as a merge commit does not");
    }
    Ok(Some(Merged {
        unit,
        title: cr.title,
        url: cr.url,
        diff,
    }))
}

/// The files `diff`, a plain diff with no renames, changes.
fn files_changed(diff: &str) -> Vec<String> {
    diff.lines()
        .filter_map(|line| line.strip_prefix("diff --git "))
        .map(|names| names.rsplit_once(" b/").map_or(names, |(_, file)| file))
        .map(String::from)
        .collect()
}

/// What one model said over all its sessions.
#[derive(Default)]
struct Tally {
    sessions: usize,
    held: usize,
    failed: usize,
    tokens: Option<u64>,
}

pub fn run(args: ReplayArgs) -> Result<()> {
    let vcs = vcs::get();
    let forge = forge::get();
    let cwd = std::env::current_dir()?;
    let top = vcs.workspace_find(&cwd)?;
    let root = vcs.root_find(&cwd)?;
    let models = if args.model.is_empty() {
        vec![manifest::model_read(&top, Place::Risk, None)?]
    } else {
        args.model.iter().cloned().map(Some).collect()
    };
    // The page as it is here, committed or not, so an edit to it can be tried.
    let page = match std::fs::read_to_string(top.join(review_page::PATH)) {
        Ok(page) => Some(page),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", review_page::PATH)),
    };
    let harness = harness::get();
    let mut on = Vec::new();
    for model in models {
        let effort = manifest::effort_read(&top, Place::Risk, None, &*harness, model.as_deref())?;
        on.push((model, effort));
    }
    let units = if args.unit.is_empty() {
        units_past(&RunLog::open(&*vcs, &root)?.events()?)
    } else {
        args.unit.clone()
    };
    let tip = match vcs.base_fetch(&root)? {
        Some(tip) => tip,
        None => vcs.commit_find(&root, "HEAD")?,
    };
    let owners: Owners = codeowners::read(&*vcs, &root, &tip)?;
    let (mut changes, mut waiting, mut left_out) = (Vec::new(), 0, 0);
    for unit in units {
        match merged_find(&*vcs, &*forge, &root, unit) {
            // The classifier is not asked about a change that waits for a person anyway.
            Ok(Some(merged)) if !owners.holds(&files_changed(&merged.diff)).is_empty() => {
                waiting += 1;
            }
            Ok(Some(merged)) => changes.push(merged),
            Ok(None) => {
                eprintln!("ns: unit {unit} has no merged change request, so it is left out");
                left_out += 1;
            }
            Err(e) => {
                eprintln!("ns: unit {unit} is left out: {e:#}");
                left_out += 1;
            }
        }
    }
    let sessions = changes.len() as u64 * on.len() as u64 * u64::from(args.runs);
    eprintln!(
        "{} merged units on {} models, {} runs: {sessions} sessions. {waiting} more wait for a person by CODEOWNERS as it is now, and {left_out} are left out.",
        changes.len(),
        on.len(),
        args.runs
    );
    if changes.is_empty() {
        bail!("there is no merged unit to ask about");
    }
    if let Some(max) = args.max_runs {
        if sessions > max {
            bail!("it would run {sessions} sessions, more than --max-runs {max}");
        }
    }
    if !start_decided(
        args.yes,
        std::io::stdin().is_terminal(),
        &mut std::io::stdin().lock(),
    )? {
        eprintln!("ns: not started");
        return Ok(());
    }
    let env = Env {
        vcs: &*vcs,
        harness: harness.as_ref(),
        root: &root,
        rubrics: &[],
        timeout: Duration::from_secs(args.harness_timeout_seconds),
    };
    for (model, effort) in &on {
        let limits = Sessions {
            timeout: env.timeout,
            model: model.as_deref(),
            effort: effort.as_deref(),
        };
        let mut tally = Tally::default();
        for change in &changes {
            for _ in 0..args.runs {
                let room = risk::room_make(&*vcs)?;
                let prompt = risk::prompt(page.as_deref(), &change.diff);
                let task = risk::task(room.path(), prompt, &limits);
                let said =
                    session(&env, &task, &mut tally.tokens)?.map(|r| risk::answer_read(&r.text));
                tally.sessions += 1;
                match &said {
                    Some(Risk::Hold(_)) => tally.held += 1,
                    Some(Risk::Pass(_)) => {}
                    None => tally.failed += 1,
                }
                // Printed as it ends, so a run a usage limit stops keeps what it has.
                said_print(change, model.as_deref(), said.as_ref(), args.json);
            }
        }
        let name = model.as_deref();
        if args.json {
            println!(
                "{}",
                json!({
                    "model": name, "units": changes.len(), "sessions": tally.sessions,
                    "held": tally.held, "failed": tally.failed, "waiting_anyway": waiting,
                    "tokens": tally.tokens,
                })
            );
        } else {
            println!(
                "{}: held {} of {} sessions over {} units, {} failed, {} tokens",
                name.unwrap_or("the harness's default model"),
                tally.held,
                tally.sessions,
                changes.len(),
                tally.failed,
                tally
                    .tokens
                    .map_or("unknown".to_string(), |t| t.to_string()),
            );
        }
    }
    Ok(())
}

/// Prints what the classifier `said` of `change`, `None` when its session gave no answer.
fn said_print(change: &Merged, model: Option<&str>, said: Option<&Risk>, as_json: bool) {
    let word = said.map_or("failed", Risk::word);
    let reason = said.map(Risk::reason);
    let Merged {
        unit, title, url, ..
    } = change;
    if as_json {
        println!(
            "{}",
            json!({
                "unit": unit, "title": title, "change_request": url, "model": model,
                "risk": word, "reason": reason,
            })
        );
    } else {
        println!(
            "{word} #{unit} {title}: {} ({url})",
            reason.unwrap_or("the session gave no answer")
        );
    }
}
