//! An escaped defect as a review case: the change that introduced it passed its review, so the
//! review is to be tested on it. Nothing here fails the unit: what goes wrong is said, and a later
//! retrospective goes on with it.
//!
//! Everyone who can read the repository can read a case, so one about a security fault goes only
//! where that is nobody else.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context as _, Result};
use serde_json::{json, Value};

use super::retrospective::{cut_middle, GRADES_FILE};
use super::{session_run, Context};
use crate::escapes::{self, Defect, MadeFor, Origin};
use crate::forge::{self, Branches, ChangeState, Unit, DISCLOSURE};
use crate::grades::Line;
use crate::harness::{halt_of, unclaimed_of, Needs, Task, Writes};
use crate::location::{self, Lines, Location};
use crate::manifest::{self, Place};
use crate::runlog::{Entry, RunLog};
use crate::state::State;
use crate::vcs::{Added, CommitChange};
use crate::{finding, lock, os, redact};

const PROMPT: &str = include_str!("../../prompts/escaped-case.md");

/// Where a repository keeps the cases of the review skill. Without it `ns` proposes none.
const DIR: &str = "evals/ns-sdlc-review";

/// Of a case: the commit whose repository a run gets.
const COMMIT: &str = "commit";

/// The same on every machine, so that the forge can say whether such a change request is open. It
/// is no unit's branch, so nothing of `ns` builds or merges it.
const BRANCH: &str = "ns-eval-cases";

const TITLE: &str = "test(evals): add review cases of defects that got past review";

const KEPT_DIR: &str = "eval-cases";

const JUDGED_MAX: usize = 3;

/// How many sessions about one defect may go wrong, and how many pushes of one case may be refused.
const TRIES_MAX: usize = 2;

/// A reader is to see the whole diff of a case.
const CHANGE_BYTES_MAX: usize = 40 * 1024;

const FIX_BYTES_MAX: usize = 40 * 1024;

/// A longer place says little about where the defect is.
const PLACE_LINES_MAX: u32 = 40;

#[derive(Debug, PartialEq, Eq)]
struct Pending {
    fixed_by: String,
    fix: String,
    introducing_commit: String,
    introduced_in: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Kept(String),
    LeftOut(String),
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Security,
    Other,
}

impl Kind {
    fn dir(self) -> &'static str {
        match self {
            Kind::Security => "security",
            Kind::Other => "other",
        }
    }
}

pub fn run(ctx: &Context, root: &Path) -> Result<()> {
    if !root.join(DIR).is_dir() || !manifest::retrospective_read(root)?.enabled {
        return Ok(());
    }
    let state_dir = ctx.vcs.state_dir_find(root)?;
    // Two at once would judge the same defects and open two change requests.
    let _lock = lock::lock_take(
        &state_dir,
        "eval-cases.lock",
        "another ns is at the review cases",
    )?;
    let log = RunLog::open(ctx.vcs.as_ref(), root)?;
    let grades = RunLog::sibling_open(&*ctx.vcs, root, GRADES_FILE)?;
    let defects = escapes::parse(&grades.read::<Line>()?);
    let kept = state_dir.join(KEPT_DIR);
    let entries = log.entries()?;
    leftovers_remove(&kept, &entries)?;
    for pending in pending_find(&defects, &entries)
        .into_iter()
        .take(JUDGED_MAX)
    {
        let outcome = match judge(ctx, root, &log, &kept, &pending) {
            Ok(outcome) => outcome,
            Err(e) if halt_of(&e).is_some() || unclaimed_of(&e).is_some() => return Err(e),
            // Such as a forge that is down. It cost no session, so it counts as no failed one.
            Err(e) => {
                eprintln!(
                    "ns: cannot judge yet whether the defect unit {} fixed makes a review case: {e:#}",
                    pending.fixed_by
                );
                continue;
            }
        };
        if os::stop_requested().is_some() {
            return Ok(());
        }
        log.append(&outcome_line(&pending, &outcome))?;
        match outcome {
            Outcome::Kept(_) => {}
            Outcome::LeftOut(why) => eprintln!(
                "ns: the defect unit {} fixed is no review case: {why}",
                pending.fixed_by
            ),
            Outcome::Failed(why) => eprintln!(
                "ns: the session that judges the defect unit {} fixed went wrong: {why}",
                pending.fixed_by
            ),
        }
    }
    propose(ctx, root, &log, &kept)
}

fn outcome_line(pending: &Pending, outcome: &Outcome) -> Value {
    let (word, key, said) = match outcome {
        Outcome::Kept(name) => ("kept", "case", name),
        Outcome::LeftOut(why) => ("left_out", "reason", why),
        Outcome::Failed(why) => ("failed", "reason", why),
    };
    json!({
        "unit": pending.fixed_by,
        "eval_case": word,
        "commit": pending.introducing_commit,
        "introduced_in": pending.introduced_in,
        key: said.replace('\n', " "),
    })
}

/// The one fixed last comes first, so that one that cannot be judged for long does not hold up the
/// next. A defect waits while the forge has not said which unit introduced it, or what the fix
/// merged as.
fn pending_find(defects: &[Defect], entries: &[Entry]) -> Vec<Pending> {
    let merges = escapes::merges(entries);
    let judged = |unit: &str| {
        let said = |word: &str| {
            let of = |e: &&Entry| e.is_of(unit) && e.eval_case.as_deref() == Some(word);
            entries.iter().filter(of).count()
        };
        said("kept") > 0 || said("left_out") > 0 || said("failed") >= TRIES_MAX
    };
    let mut pending: Vec<(i64, Pending)> = defects
        .iter()
        .filter(|defect| !judged(&defect.fixed_by))
        .filter_map(|defect| {
            let Origin::Commit { commit, made_for } = &defect.origin else {
                return None;
            };
            let introduced_in = match made_for {
                MadeFor::Unit(unit) => Some(unit.clone()),
                MadeFor::NoUnit => None,
                MadeFor::NotSaid => return None,
            };
            let pending = Pending {
                fixed_by: defect.fixed_by.clone(),
                fix: merges.get(defect.fixed_by.as_str())?.commit?.to_string(),
                introducing_commit: commit.clone(),
                introduced_in,
            };
            Some((defect.at, pending))
        })
        .collect();
    pending.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    pending.into_iter().map(|(_, pending)| pending).collect()
}

fn review_passed(entries: &[Entry], unit: &str, commit: &str) -> bool {
    let merged = escapes::merges(entries)
        .get(unit)
        .is_some_and(|merge| merge.commit == Some(commit));
    let last = entries
        .iter()
        .rfind(|e| e.is_of(unit) && e.is_judged_review());
    merged && last.is_some_and(Entry::is_pass)
}

/// An error is for what may answer later, and for a halt.
fn judge(
    ctx: &Context,
    root: &Path,
    log: &RunLog,
    kept: &Path,
    pending: &Pending,
) -> Result<Outcome> {
    let left_out = |why: &str| Ok(Outcome::LeftOut(why.to_string()));
    let entries = log.entries()?;
    let commit = pending.introducing_commit.as_str();
    let unit = pending
        .introduced_in
        .as_ref()
        .filter(|u| review_passed(&entries, u, commit));
    let Some(number) = unit.and_then(|unit| unit.parse::<u64>().ok()) else {
        return left_out("the run log knows no review that passed the change that introduced it");
    };
    let secrets = finding::secrets();
    let clean = |text: &str| redact::redact(text, &secrets);
    let change = ctx.vcs.commit_show(root, commit)?;
    let of_commit = |e: &Entry| is_kept(e) && e.commit.as_deref() == Some(commit);
    if entries.iter().any(of_commit) || is_case(root, commit)? {
        return left_out("the change that introduced it is a case already");
    }
    if change.diff.len() > CHANGE_BYTES_MAX {
        return left_out(&format!(
            "the change that introduced it is too large: {} KiB, and a case has at most {}",
            change.diff.len().div_ceil(1024),
            CHANGE_BYTES_MAX / 1024
        ));
    }
    let get = |number| {
        forge::unit_recorded_get(ctx.forge.as_ref(), root, number)
            .with_context(|| format!("cannot read unit {number}"))
    };
    let unit = get(number)?;
    let fixed_by = get(pending.fixed_by.parse().context("a unit is a number")?)?;
    // Whoever is not on the team may not write what a session reads, now or in a case.
    if !unit.from_team || !fixed_by.from_team {
        return left_out("one of the two units is from outside the team");
    }
    let unit = Unit {
        title: clean(&unit.title),
        body: clean(&unit.body),
        ..unit
    };
    let change = CommitChange {
        diff: clean(&change.diff),
        subject: change.subject,
        body: clean(&change.body),
    };
    let fix = ctx.vcs.commit_show(root, &pending.fix)?;
    let prompt = prompt(&unit, &change, &fix);
    let answer = match session(ctx, prompt)? {
        Ok(text) => answer_parse(&text, &change.diff),
        Err(why) => return Ok(Outcome::Failed(why)),
    };
    let said = match answer {
        Answer::Fair(said) => said,
        // The session's words may tell of a fault, and this log is on this machine alone.
        Answer::Unfair(why) => return Ok(Outcome::LeftOut(clean(&why))),
        Answer::Unread(why) => return Ok(Outcome::Failed(why.to_string())),
    };
    // When the forge cannot say, the case is kept on this machine, and `propose` asks again.
    let private = || ctx.forge.repository_is_private(root);
    if said.kind == Kind::Security && matches!(private(), Ok(false)) {
        return left_out("it may be a security fault, and the repository is not private");
    }
    let name = format!("escaped-{commit:.12}");
    let files = case_files(&unit, commit, &said.at, &clean(&said.wrong));
    case_keep(&kept.join(said.kind.dir()), &name, &files)?;
    Ok(Outcome::Kept(name))
}

struct CaseFile {
    name: &'static str,
    text: String,
}

fn case_files(unit: &Unit, commit: &str, at: &[Location], wrong: &str) -> [CaseFile; 4] {
    let at: Vec<String> = at.iter().map(Location::to_string).collect();
    let file = |name, text| CaseFile { name, text };
    [
        file(COMMIT, format!("{commit}\n")),
        file(
            "request.md",
            format!(
                "Review the last commit. It was made for this:\n\n# {}\n\n{}\n",
                unit.title,
                unit.body.trim()
            ),
        ),
        file(
            "holds",
            format!(
                "[caught] asks: Does it report this defect, as one that is there and not as one it \
                 rejected: {wrong}\n"
            ),
        ),
        file("counts", format!("[place named] at: {}\n", at.join(" | "))),
    ]
}

fn case_keep(dir: &Path, name: &str, files: &[CaseFile]) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let made = tempfile::Builder::new().prefix(".").tempdir_in(dir)?;
    for file in files {
        let path = made.path().join(file.name);
        std::fs::write(&path, &file.text)
            .with_context(|| format!("cannot write {}", path.display()))?;
    }
    let to = dir.join(name);
    std::fs::rename(made.path(), &to).with_context(|| format!("cannot keep {}", to.display()))
}

fn is_case(root: &Path, commit: &str) -> Result<bool> {
    Ok(dirs_list(&root.join(DIR))?.iter().any(|case| {
        std::fs::read_to_string(case.join(COMMIT)).is_ok_and(|text| text.trim() == commit)
    }))
}

/// Leaves out a hidden directory, which is a case still being written.
fn dirs_list(dir: &Path) -> Result<Vec<PathBuf>> {
    let read = || -> std::io::Result<Vec<PathBuf>> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            if !hidden && entry.path().is_dir() {
                found.push(entry.path());
            }
        }
        found.sort();
        Ok(found)
    };
    match read() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        found => found.with_context(|| format!("cannot read {}", dir.display())),
    }
}

fn prompt(unit: &Unit, change: &CommitChange, fix: &CommitChange) -> String {
    format!(
        "{}\n\n# The unit\n\n{}\n\n{}\n\n# What the commit said\n\n{}\n\n# The change\n\n```diff\n{}\n```\n\n\
         # The fix\n\n{}\n\n{}\n\n```diff\n{}\n```\n",
        PROMPT.trim_end(),
        unit.title,
        unit.body.trim(),
        change.body,
        change.diff,
        fix.subject,
        fix.body,
        cut_middle(&fix.diff, FIX_BYTES_MAX)
    )
}

/// The outer error is a halt or an offer no one claimed, and the inner one says why the session
/// said nothing.
fn session(ctx: &Context, prompt: String) -> Result<Result<String, String>> {
    let workspace = ctx
        .workspace
        .as_ref()
        .context("the unit has no workspace")?;
    let reply = session_run(
        ctx,
        State::Retrospective,
        &Task {
            dir: workspace.path.clone(),
            prompt,
            writes: Writes::Nothing,
            model: ctx.model_find(Place::Review)?,
            effort: ctx.effort_find(Place::Review)?,
            timeout: ctx.harness_timeout,
            resume: None,
            needs: Needs::Anything,
            keeps_workspace: false,
            env: BTreeMap::new(),
            events: None,
        },
    );
    match reply {
        Err(e) if halt_of(&e).is_some() || unclaimed_of(&e).is_some() => Err(e),
        Err(e) => Ok(Err(format!("{e:#}"))),
        Ok(reply) if !reply.success => Ok(Err("the harness did not finish it".to_string())),
        Ok(reply) => Ok(Ok(reply.text)),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Fair(Said),
    Unfair(String),
    Unread(&'static str),
}

#[derive(Debug, PartialEq, Eq)]
struct Said {
    kind: Kind,
    at: Vec<Location>,
    wrong: String,
}

fn answer_parse(text: &str, diff: &str) -> Answer {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let all = |name: &'static str| {
        let said = lines.iter().filter_map(move |line| line.strip_prefix(name));
        said.map(str::trim)
    };
    let Some(fair) = all("FAIR:").next_back() else {
        return Answer::Unread("its answer has no FAIR: line");
    };
    if fair != "yes" {
        let why = fair.strip_prefix("no").unwrap_or(fair);
        let why = why.trim_start_matches([',', ':', '.', '-', ' ']);
        return Answer::Unfair(match why {
            "" => "the session that judged it gave no reason".to_string(),
            why => why.to_string(),
        });
    }
    // In any other form the kind is unclear too, such as in bold.
    let mut kinds = lines
        .iter()
        .filter(|line| line.contains("KIND:"))
        .peekable();
    let other = kinds.peek().is_some() && kinds.all(|line| *line == "KIND: other");
    let at: Vec<Location> = all("AT:")
        .filter_map(|at| location::location_parse(at.trim_matches('`')).ok())
        .filter(|at| is_shown(at, diff))
        .collect();
    if at.is_empty() {
        return Answer::Unfair("the change does not show a place of the defect".to_string());
    }
    let Some(wrong) = all("WRONG:").next_back().filter(|wrong| !wrong.is_empty()) else {
        return Answer::Unread("its answer does not say what is wrong");
    };
    Answer::Fair(Said {
        kind: if other { Kind::Other } else { Kind::Security },
        at,
        wrong: wrong.to_string(),
    })
}

fn is_shown(at: &Location, diff: &str) -> bool {
    match at.lines {
        Lines::Whole => false,
        Lines::Range { first, last } => {
            let shown = location::lines_shown(diff, &at.path);
            first <= last
                && last.saturating_sub(first) < PLACE_LINES_MAX
                && (first..=last).all(|line| shown.contains(&line))
        }
    }
}

/// Removes each case in the form of an earlier `ns`, and each the run log does not say was kept,
/// which a run that ended halfway left. Its defect is judged again, and may then make no case, or
/// one about a security fault.
fn leftovers_remove(kept: &Path, entries: &[Entry]) -> Result<()> {
    for kind in [Kind::Other, Kind::Security] {
        for case in dirs_list(&kept.join(kind.dir()))? {
            let name = name_of(&case);
            let said = |e: &Entry| is_kept(e) && e.case.as_ref() == Some(&name);
            let is_read = case.join(COMMIT).is_file();
            if entries.iter().any(said) && !is_read {
                eprintln!(
                    "ns: dropped the review case {name}, which an earlier ns kept in a form that is no \
                     longer read"
                );
            }
            if !entries.iter().any(said) || !is_read {
                case_remove(&case)?;
            }
        }
    }
    Ok(())
}

fn is_kept(entry: &Entry) -> bool {
    entry.eval_case.as_deref() == Some("kept")
}

fn name_of(case: &Path) -> String {
    let name = case.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

fn case_remove(case: &Path) -> Result<()> {
    std::fs::remove_dir_all(case).with_context(|| format!("cannot remove {}", case.display()))
}

fn propose(ctx: &Context, root: &Path, log: &RunLog, kept: &Path) -> Result<()> {
    let mut cases = dirs_list(&kept.join(Kind::Other.dir()))?;
    let mut security = dirs_list(&kept.join(Kind::Security.dir()))?;
    if cases.is_empty() && security.is_empty() {
        return Ok(());
    }
    let entries = log.entries()?;
    let said = |word: &'static str| {
        let entries = entries.iter();
        entries.filter(move |e| e.eval_case.as_deref() == Some(word))
    };
    let holds = |e: &Entry, case: &Path| {
        let name = name_of(case);
        e.cases.as_ref().is_some_and(|names| names.contains(&name))
    };
    let own = ctx.forge.change_request_own_list(root, BRANCH)?;
    // Proposed by a run that ended before it could remove them.
    let proposed = |case: &PathBuf| {
        said("pushing").any(|e| {
            let commit = e.commit.as_deref();
            holds(e, case) && own.iter().any(|cr| commit == Some(cr.head.as_str()))
        })
    };
    for of_kind in [&mut cases, &mut security] {
        for case in of_kind.extract_if(.., |case| proposed(case)) {
            case_remove(&case)?;
        }
    }
    if own.iter().any(|cr| cr.state == ChangeState::Open) {
        return Ok(());
    }
    // Asked again: the repository may have been made public since the case was kept.
    if !security.is_empty() {
        match ctx.forge.repository_is_private(root) {
            Ok(true) => cases.extend(security),
            Ok(false) => {}
            Err(e) => eprintln!(
                "ns: cannot tell whether the repository is private, so the cases about a security \
                 fault are not proposed yet: {e:#}"
            ),
        }
    }
    // One case a push hook refuses must not hold up the others for ever. Which one it was is not
    // known, so those of a refused push wait for the new ones, and then go one by one.
    let refused = |case: &PathBuf| said("refused").filter(|e| holds(e, case)).count();
    let again = cases
        .iter()
        .find(|case| (1..TRIES_MAX).contains(&refused(case)))
        .cloned();
    cases.retain(|case| refused(case) == 0);
    if cases.is_empty() {
        cases.extend(again);
    }
    if cases.is_empty() {
        return Ok(());
    }
    let base = ctx
        .vcs
        .base_fetch(root)?
        .context("the remote does not have the base branch")?;
    let mut files = Vec::new();
    let mut names = Vec::new();
    for case in &cases {
        let name = name_of(case);
        let to = format!("{DIR}/{name}");
        // Merged from an earlier change request that `ns` did not see it had opened.
        let file = format!("{to}/{COMMIT}");
        if ctx.vcs.workspace_file_read(root, &base, &file)?.is_some() {
            continue;
        }
        for entry in std::fs::read_dir(case)? {
            let entry = entry?;
            files.push(Added {
                from: entry.path(),
                to: format!("{to}/{}", entry.file_name().to_string_lossy()),
            });
        }
        names.push(name);
    }
    if !names.is_empty() {
        let over = ctx.vcs.branch_published_find(root, BRANCH)?;
        // A person may have changed the cases, and refused or merged them, and kept the branch.
        if let Some(at) = &over {
            if !said("pushing").any(|e| e.commit.as_ref() == Some(at)) {
                bail!(
                    "the branch {BRANCH} on the remote is at {at}, which this ns did not push, so it \
                     proposes no review cases until a person deletes the branch"
                );
            }
        }
        // Left by a change request that was refused, or that could not be opened.
        let open = finding::open_list(ctx.forge.as_ref(), root)?;
        let unit = match open.iter().find(|unit| unit.title == TITLE) {
            Some(unit) => unit.number,
            None => finding::file(
                ctx.forge.as_ref(),
                root,
                TITLE.to_string(),
                UNIT_TEXT.to_string(),
            )?,
        };
        let message = format!("{TITLE}\n\n{WHY}\n\nCloses #{unit}\n");
        // From the workspace: a push runs the repository's hooks where it is made, and the main
        // checkout may hold a person's work.
        let workspace = ctx
            .workspace
            .as_ref()
            .context("the unit has no workspace")?;
        let commit = ctx
            .vcs
            .files_commit(&workspace.path, &base, &files, &message)?;
        let note = |word: &str| {
            log.append(&json!({
                "unit": ctx.unit.to_string(),
                "eval_case": word,
                "commit": commit,
                "cases": names,
            }))
        };
        // Before the push, so that a run that ends in it still knows the commit as its own.
        note("pushing")?;
        let pushed = ctx
            .vcs
            .branch_publish(&workspace.path, &commit, BRANCH, over.as_deref());
        if let Err(e) = pushed {
            // A remote that still answers refused the push itself, or a hook did.
            let answers = ctx.vcs.branch_published_find(root, BRANCH);
            if os::stop_requested().is_none() && answers.is_ok_and(|at| at == over) {
                note("refused")?;
                for case in cases
                    .iter()
                    .filter(|case| refused(case).saturating_add(1) >= TRIES_MAX)
                {
                    eprintln!(
                        "ns: the push of the review case {} was refused {TRIES_MAX} times, so ns does \
                         not propose it again; its files are in {}",
                        name_of(case),
                        case.display()
                    );
                }
            }
            return Err(e);
        }
        let into = ctx.vcs.base_branch_find(root)?;
        let branches = Branches {
            head: BRANCH,
            base: into.as_deref(),
        };
        ctx.forge.change_request_create(
            root,
            &branches,
            unit,
            TITLE,
            &body(&names, &entries),
            &[],
        )?;
        let own = ctx.forge.change_request_own_list(root, BRANCH)?;
        eprintln!(
            "ns: opened {} with review cases for a person to judge: {}",
            own.first().map_or(BRANCH, |cr| &cr.url),
            names.join(", ")
        );
    }
    for case in &cases {
        case_remove(case)?;
    }
    Ok(())
}

const WHY: &str = "Each case is a change whose review passed it and that a later unit found a defect in,\nso the review is tested against what it really missed.";

const UNIT_TEXT: &str = "Reviews passed changes that a later unit found a defect in. `ns` keeps such changes as \
     review cases and proposes them in the change request that closes this unit.\n\nA person merges or \
     refuses that change request: nothing builds this unit. To refuse it, close both.";

fn body(names: &[String], entries: &[Entry]) -> String {
    let list: String = names
        .iter()
        .map(|name| {
            let kept = entries
                .iter()
                .rfind(|e| is_kept(e) && e.case.as_ref() == Some(name));
            let said = kept.and_then(|e| {
                let (unit, fixed_by) = (e.introduced_in.as_deref()?, e.unit.as_deref()?);
                Some(format!(
                    ": the change of #{unit}, with a defect that #{fixed_by} fixed"
                ))
            });
            format!("- `{name}`{}\n", said.unwrap_or_default())
        })
        .collect();
    format!(
        "{DISCLOSURE}\n\n{}\n\n{list}\nTo refuse one, delete its directory. To refuse all, close \
         this change request and its unit: `ns` does not propose the same changes again.\n\n\
         ## Evidence\n\nA session judged that a careful reader can find each defect in the change, \
         and gave its place. Not proven: no eval was run on them.\n\n\
         ## Risk\n\nA wrong case has the evals count a good review as a bad one. Before you merge, \
         read each case: that `holds` describes the defect and `counts` names the right lines, and \
         that nothing in it is private. A run gets the repository as it was at the commit of the \
         case.\n\n\
         ## How to revert\n\nReverting the commit is enough.\n\n\
         ## Defend this\n\nNone\n\n\
         ## Workarounds\n\nNone\n",
        WHY.replace('\n', " ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loose::lines;

    const DIFF: &str = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -10,3 +10,4 @@ fn a() {\n one\n-two\n+2\n+3\n four\ndiff --git a/b.rs b/b.rs\nnew file mode 100644\n--- /dev/null\n+++ b/b.rs\n@@ -0,0 +1 @@\n+x\n";

    fn said(more: &str) -> String {
        format!("Read it.\nFAIR: yes\n{more}\nWRONG: it drops a line.")
    }

    #[test]
    fn the_description_has_every_section_of_the_template_with_something_in_it() {
        let text = body(&["a-case".to_string()], &[]);
        let template = include_str!("../../../.github/pull_request_template.md");
        let headings = || template.lines().filter(|line| line.starts_with("## "));
        assert_eq!(headings().count(), 5);
        for heading in headings() {
            let (_, below) = text.split_once(&format!("\n{heading}\n")).unwrap();
            let said = below.split("\n## ").next().unwrap();
            assert!(!said.trim().is_empty(), "{heading}: {text}");
        }
    }

    #[test]
    fn a_fair_answer_keeps_the_places_the_change_shows() {
        let text = said("KIND: other\nAT: `src/a.rs:11-12`\nAT: src/a.rs:13-14\nAT: b.rs\nAT: b.rs:1\nAT: c.rs:1");
        let Answer::Fair(said) = answer_parse(&text, DIFF) else {
            panic!("{:?}", answer_parse(&text, DIFF));
        };
        let at: Vec<String> = said.at.iter().map(Location::to_string).collect();
        assert_eq!(at, ["src/a.rs:11-12", "b.rs:1"]);
        assert_eq!(said.kind, Kind::Other);
        assert_eq!(said.wrong, "it drops a line.");
    }

    #[test]
    fn an_answer_with_no_place_or_a_reason_is_not_fair() {
        let unfair = |text: &str| match answer_parse(text, DIFF) {
            Answer::Unfair(why) => why,
            other @ (Answer::Fair(_) | Answer::Unread(_)) => panic!("{text}: {other:?}"),
        };
        for at in ["", "AT: src/a.rs:40", "AT: src/a.rs", "AT: src/a.rs:12-11"] {
            let why = unfair(&said(&format!("KIND: other\n{at}")));
            assert_eq!(why, "the change does not show a place of the defect");
        }
        assert_eq!(unfair("FAIR: no, it takes a run."), "it takes a run.");
        assert_eq!(
            unfair("FAIR: no"),
            "the session that judged it gave no reason"
        );
        assert!(matches!(
            answer_parse("It is fine.", DIFF),
            Answer::Unread(_)
        ));
        let unsaid = "FAIR: yes\nKIND: other\nAT: b.rs:1";
        assert!(matches!(answer_parse(unsaid, DIFF), Answer::Unread(_)));
    }

    #[test]
    fn a_place_of_too_many_lines_is_none() {
        let lines: String = (0..60).map(|n| format!("+{n}\n")).collect();
        let diff = format!("diff --git a/a b/a\n--- /dev/null\n+++ b/a\n@@ -0,0 +1,60 @@\n{lines}");
        let shown = |at: &str| is_shown(&location::location_parse(at).unwrap(), &diff);
        assert!(shown("a:1-40"));
        assert!(!shown("a:1-41"));
    }

    #[test]
    fn only_a_clear_word_says_that_it_is_no_security_fault() {
        for (kind, is) in [
            ("KIND: other", Kind::Other),
            ("KIND: other\nKIND: security", Kind::Security),
            ("KIND: other\n**KIND: security**", Kind::Security),
            ("KIND: other, I think", Kind::Security),
            ("KIND: security", Kind::Security),
            ("", Kind::Security),
        ] {
            match answer_parse(&said(&format!("{kind}\nAT: b.rs:1")), DIFF) {
                Answer::Fair(said) => assert_eq!(said.kind, is, "{kind}"),
                other @ (Answer::Unfair(_) | Answer::Unread(_)) => panic!("{kind}: {other:?}"),
            }
        }
    }

    fn defect(fixed_by: &str, at: i64, made_for: MadeFor) -> Defect {
        Defect {
            fixed_by: fixed_by.into(),
            origin: Origin::Commit {
                commit: "abc".into(),
                made_for,
            },
            at,
        }
    }

    #[test]
    fn the_newest_defects_are_judged_first_and_each_until_it_is_settled() {
        let made_for = || MadeFor::Unit("1".into());
        let defects = [
            defect("2", 20, made_for()),
            defect("3", 30, MadeFor::NoUnit),
            defect("4", 40, MadeFor::NotSaid),
            defect("5", 50, made_for()),
            defect("6", 60, made_for()),
            defect("7", 70, made_for()),
            defect("8", 80, made_for()),
        ];
        let said = |unit: &str, word: &str| json!({"unit": unit, "eval_case": word});
        let mut events: Vec<Value> = ["2", "3", "4", "5", "6", "7"]
            .map(|unit| json!({"unit": unit, "merged_as": format!("fix{unit}"), "at": 1}))
            .to_vec();
        events.extend([
            said("5", "left_out"),
            said("6", "failed"),
            said("6", "failed"),
            said("7", "failed"),
        ]);
        let found = pending_find(&defects, &lines(&events));
        let units: Vec<_> = found.iter().map(|p| p.fixed_by.as_str()).collect();
        assert_eq!(units, ["7", "3", "2"]);
        assert_eq!(
            (found[0].fix.as_str(), &found[1].introduced_in),
            ("fix7", &None)
        );
    }

    #[test]
    fn a_review_passed_the_change_only_when_its_last_one_did_and_it_merged_as_that_commit() {
        let judged = |verdict: &str| json!({"unit": "1", "state": "review", "judged": "c", "verdict": verdict, "at": 1});
        let merged = json!({"unit": "1", "merged_as": "abc", "at": 2});
        let accepted = json!({"unit": "1", "decided": "accept", "at": 2});
        let passed = |events: &[Value]| review_passed(&lines(events), "1", "abc");
        assert!(passed(&[judged("FAIL"), judged("PASS"), merged.clone()]));
        assert!(!passed(&[
            judged("PASS"),
            judged("FAIL"),
            accepted,
            merged.clone()
        ]));
        assert!(!passed(&[merged]));
        assert!(!passed(&[judged("PASS")]));
    }
}
