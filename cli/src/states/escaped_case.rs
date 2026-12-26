//! An escaped defect as a review case: the change that introduced it passed its review, so the
//! review is to be tested on it. `retrospective` does this last, once the fix has merged and is
//! graded, and nothing here fails the unit: what goes wrong is said, and a later retrospective goes
//! on with it.
//!
//! One session judges each defect and says where in the change it is. A fair one is kept as the
//! files of a case in the `ns` state directory, and all that are kept there go into one change
//! request that a person merges or refuses. While one is open the next cases gather. Everyone who
//! can read the repository can read a case, so one about a security fault goes only where that is
//! nobody else.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context as _, Result};
use serde_json::{json, Value};

use super::retrospective::{cut_middle, GRADES_FILE};
use super::{session_run, Context};
use crate::escapes::{self, Defect, MadeFor, Origin};
use crate::forge::{self, ChangeState, Unit, DISCLOSURE};
use crate::harness::{halt_of, unclaimed_of, Needs, Task};
use crate::manifest::{self, Place};
use crate::review_case::{self, Lines, Location};
use crate::runlog::RunLog;
use crate::state::State;
use crate::states::verdict::Verdict;
use crate::vcs::{Added, CommitChange};
use crate::{finding, lock, os, redact};

const PROMPT: &str = include_str!("../../prompts/escaped-case.md");

/// The branch every such change request comes from, so that the forge can say whether one is open,
/// whichever machine opened it. It is no unit's branch, so nothing of `ns` builds or merges it.
const BRANCH: &str = "ns-eval-cases";

/// The title of the unit, the commit and the change request alike.
const TITLE: &str = "test(evals): add review cases of defects that got past review";

/// The directory in the state directory that holds the cases not proposed yet.
const KEPT_DIR: &str = "eval-cases";

/// The most defects one retrospective looks at, each with at most one session.
const JUDGED_MAX: usize = 3;

/// How many sessions about one defect may go wrong before it is left alone, and how many pushes of
/// one case may be refused.
const TRIES_MAX: usize = 2;

/// The largest change that makes a case, in bytes of its diff: a reader is to see it whole.
const CHANGE_BYTES_MAX: usize = 40 * 1024;

/// How much of the fix the session is shown, in bytes.
const FIX_BYTES_MAX: usize = 40 * 1024;

/// The most lines one place may have. In a longer one a finding of anything would count.
const PLACE_LINES_MAX: u32 = 40;

/// A defect that no case was made of yet and none was refused.
#[derive(Debug, PartialEq, Eq)]
struct Pending {
    /// The unit that fixed it, and the commit that merged as.
    fixed_by: String,
    fix: String,
    /// The commit that introduced it, and its unit.
    commit: String,
    unit: Option<String>,
}

/// What became of a defect.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// Kept as the case of this name.
    Kept(String),
    /// It makes no fair case, for this reason, and is not looked at again.
    LeftOut(String),
    /// Its session went wrong, for this reason.
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Security,
    Other,
}

impl Kind {
    /// The directory in [`KEPT_DIR`] with its cases.
    fn dir(self) -> &'static str {
        match self {
            Kind::Security => "security",
            Kind::Other => "other",
        }
    }
}

/// Judges the newest escaped defects nobody has judged, keeps those that make a fair case, and
/// proposes what is kept. It does nothing in a repository that has no review cases, or whose
/// retrospective is disabled.
pub fn run(ctx: &Context, root: &Path) -> Result<()> {
    if !root.join(review_case::DIR).is_dir() || !manifest::retrospective_read(root)?.enabled {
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
    let defects = escapes::parse(&grades.events()?);
    let kept = state_dir.join(KEPT_DIR);
    let events = log.events()?;
    leftovers_remove(&kept, &events)?;
    for pending in pending_find(&defects, &events).into_iter().take(JUDGED_MAX) {
        let outcome = match judge(ctx, root, &log, &kept, &pending) {
            Ok(outcome) => outcome,
            Err(e) if halt_of(&e).is_some() || unclaimed_of(&e).is_some() => return Err(e),
            // Such as a forge that is down. It cost no session.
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

/// The run log's line about a defect.
fn outcome_line(pending: &Pending, outcome: &Outcome) -> Value {
    let (word, key, said) = match outcome {
        Outcome::Kept(name) => ("kept", "case", name),
        Outcome::LeftOut(why) => ("left_out", "reason", why),
        Outcome::Failed(why) => ("failed", "reason", why),
    };
    json!({
        "unit": pending.fixed_by,
        "eval_case": word,
        "commit": pending.commit,
        "introduced_in": pending.unit,
        key: said.replace('\n', " "),
    })
}

/// The defects to judge, the one fixed last first, so that one that cannot be judged for long does
/// not hold up the next. `events` are the run log's. A defect waits while the forge has not said
/// which unit introduced it, or what the fix merged as.
fn pending_find(defects: &[Defect], events: &[Value]) -> Vec<Pending> {
    let merges = escapes::merges(events);
    let judged = |unit: &str| {
        let said = |word: &str| {
            let of = |e: &&Value| e["unit"] == unit && e["eval_case"] == word;
            events.iter().filter(of).count()
        };
        said("kept") + said("left_out") > 0 || said("failed") >= TRIES_MAX
    };
    let mut pending: Vec<(i64, Pending)> = defects
        .iter()
        .filter(|defect| !judged(&defect.fixed_by))
        .filter_map(|defect| {
            let Origin::Commit { commit, made_for } = &defect.origin else {
                return None;
            };
            let unit = match made_for {
                MadeFor::Unit(unit) => Some(unit.clone()),
                MadeFor::NoUnit => None,
                MadeFor::NotSaid => return None,
            };
            let pending = Pending {
                fixed_by: defect.fixed_by.clone(),
                fix: merges.get(defect.fixed_by.as_str())?.commit?.to_string(),
                commit: commit.clone(),
                unit,
            };
            Some((defect.at, pending))
        })
        .collect();
    pending.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    pending.into_iter().map(|(_, pending)| pending).collect()
}

/// Whether a review of `ns` passed the change of `unit` that merged as `commit`, as the run log's
/// `events` say. One a person let through though its review failed did not get past the review.
fn review_passed(events: &[Value], unit: &str, commit: &str) -> bool {
    let merged = escapes::merges(events)
        .get(unit)
        .is_some_and(|merge| merge.commit == Some(commit));
    let last = events
        .iter()
        .rfind(|e| e["unit"] == unit && e["state"] == "review" && e.get("judged").is_some());
    merged && last.is_some_and(|e| e["verdict"] == "PASS")
}

/// Judges one defect, and keeps its case in the directory `kept` when it is fair. What needs no
/// session is looked at first. An error is for what may answer later, and for a halt.
fn judge(
    ctx: &Context,
    root: &Path,
    log: &RunLog,
    kept: &Path,
    pending: &Pending,
) -> Result<Outcome> {
    let left_out = |why: &str| Ok(Outcome::LeftOut(why.to_string()));
    let events = log.events()?;
    let commit = pending.commit.as_str();
    let unit = pending
        .unit
        .as_ref()
        .filter(|u| review_passed(&events, u, commit));
    let Some(number) = unit.and_then(|unit| unit.parse::<u64>().ok()) else {
        return left_out("the run log knows no review that passed the change that introduced it");
    };
    let secrets = finding::secrets();
    let clean = |text: &str| redact::redact(text, &secrets);
    let change = ctx.vcs.commit_show(root, commit)?;
    let of_commit = |e: &Value| e["eval_case"] == "kept" && e["commit"] == commit;
    if events.iter().any(of_commit) || is_case(root, &change.diff)? {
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
        // Its words may tell of a fault, and this log is on this machine alone.
        Answer::Unfair(why) => return Ok(Outcome::LeftOut(clean(&why))),
        Answer::Unread(why) => return Ok(Outcome::Failed(why.to_string())),
    };
    // When the forge cannot say, the case is kept on this machine, and `propose` asks again.
    let private = || ctx.forge.repository_is_private(root);
    if said.kind == Kind::Security && matches!(private(), Ok(false)) {
        return left_out("it may be a security fault, and the repository is not private");
    }
    let name = format!("escaped-{commit:.12}");
    let at: String = said.at.iter().map(|at| format!("{at}\n")).collect();
    let defect = format!("{at}\n{}\n", clean(&said.wrong));
    case_keep(&kept.join(said.kind.dir()), &name, &unit, &change, defect)?;
    Ok(Outcome::Kept(name))
}

/// Writes the case `name` into the directory `dir`, whole or not at all.
fn case_keep(
    dir: &Path,
    name: &str,
    unit: &Unit,
    change: &CommitChange,
    defect: String,
) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let made = tempfile::Builder::new().prefix(".").tempdir_in(dir)?;
    review_case::write(made.path(), unit, change, &Verdict::Fail, Some(defect))?;
    let to = dir.join(name);
    std::fs::rename(made.path(), &to).with_context(|| format!("cannot keep {}", to.display()))
}

/// Whether a review case of the repository at `root` has the change `diff`, as one that a person
/// added.
fn is_case(root: &Path, diff: &str) -> Result<bool> {
    Ok(dirs_list(&root.join(review_case::DIR))?.iter().any(|case| {
        std::fs::read_to_string(case.join("change.diff"))
            .is_ok_and(|text| text.trim() == diff.trim())
    }))
}

/// The directories in `dir`, by name, without those being written. None when it does not exist.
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

/// What the session is given.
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

/// What the session says, or why it said nothing. The error is a halt or an offer no one claimed.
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
            write: false,
            model: ctx.model_find(Place::Review)?,
            effort: ctx.effort_find(Place::Review)?,
            timeout: ctx.harness_timeout,
            resume: None,
            needs: Needs::Anything,
            keeps_workspace: false,
            env: Default::default(),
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

/// What the session answered.
#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Fair(Said),
    /// Why it is not fair.
    Unfair(String),
    /// Why its answer cannot be read.
    Unread(&'static str),
}

/// What it says of a fair case.
#[derive(Debug, PartialEq, Eq)]
struct Said {
    kind: Kind,
    /// Places that the diff shows; at least one.
    at: Vec<Location>,
    wrong: String,
}

/// Reads the answer of a session about the change `diff`. A place the diff does not show whole is
/// none, and whatever does not clearly say another kind is security.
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
    // In any other form it is unclear too, such as in bold.
    let mut kinds = lines
        .iter()
        .filter(|line| line.contains("KIND:"))
        .peekable();
    let other = kinds.peek().is_some() && kinds.all(|line| *line == "KIND: other");
    let at: Vec<Location> = all("AT:")
        .filter_map(|at| review_case::location_parse(at.trim_matches('`')).ok())
        .filter(|at| is_shown(at, diff))
        .collect();
    if at.is_empty() {
        return Answer::Unfair("the change does not show a place of the defect".to_string());
    }
    let Some(wrong) = all("WRONG:").next_back().filter(|wrong| !wrong.is_empty()) else {
        return Answer::Unread("its answer does not say what is wrong");
    };
    Answer::Fair(Said {
        kind: match other {
            true => Kind::Other,
            false => Kind::Security,
        },
        at,
        wrong: wrong.to_string(),
    })
}

/// Whether `diff` shows every line of `at`, and they are few enough to be a place.
fn is_shown(at: &Location, diff: &str) -> bool {
    match at.lines {
        // Any finding in the file would count.
        Lines::Whole => false,
        Lines::Range { first, last } => {
            let shown = review_case::lines_shown(diff, &at.path);
            first <= last
                && last - first < PLACE_LINES_MAX
                && (first..=last).all(|line| shown.contains(&line))
        }
    }
}

/// Removes from the directory `kept` what a run that ended halfway left there: a case the run log
/// `events` do not say was kept. The defect is judged again, and may then make no case, or one about
/// a security fault.
fn leftovers_remove(kept: &Path, events: &[Value]) -> Result<()> {
    for kind in [Kind::Other, Kind::Security] {
        for case in dirs_list(&kept.join(kind.dir()))? {
            let name = name_of(&case);
            let said = |e: &Value| e["eval_case"] == "kept" && e["case"] == name.as_str();
            if !events.iter().any(said) {
                case_remove(&case)?;
            }
        }
    }
    Ok(())
}

/// The name of the case in the directory `case`.
fn name_of(case: &Path) -> String {
    let name = case.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

fn case_remove(case: &Path) -> Result<()> {
    std::fs::remove_dir_all(case).with_context(|| format!("cannot remove {}", case.display()))
}

/// Opens one change request with the cases in the directory `kept`, unless one is open already.
/// Those about a security fault stay there while the repository is not known to be private, and so
/// does one that was in [`TRIES_MAX`] refused pushes.
fn propose(ctx: &Context, root: &Path, log: &RunLog, kept: &Path) -> Result<()> {
    let mut cases = dirs_list(&kept.join(Kind::Other.dir()))?;
    let mut security = dirs_list(&kept.join(Kind::Security.dir()))?;
    if cases.is_empty() && security.is_empty() {
        return Ok(());
    }
    let events = log.events()?;
    let said = |word: &'static str| events.iter().filter(move |e| e["eval_case"] == word);
    let holds = |e: &Value, case: &Path| {
        let name = name_of(case);
        let names = e["cases"].as_array();
        names.is_some_and(|names| names.iter().any(|n| *n == name))
    };
    let own = ctx.forge.change_request_own_list(root, BRANCH)?;
    // Proposed by a run that ended before it could remove them.
    let proposed = |case: &PathBuf| {
        said("pushing").any(|e| holds(e, case) && own.iter().any(|cr| e["commit"] == *cr.head))
    };
    for of_kind in [&mut cases, &mut security] {
        for case in of_kind.extract_if(.., |case| proposed(case)) {
            case_remove(&case)?;
        }
    }
    if own.iter().any(|cr| cr.state == ChangeState::Open) {
        return Ok(());
    }
    // Asked again: it may have been made public since the case was kept.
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
        let to = format!("{}/{name}", review_case::DIR);
        // Merged from an earlier change request that `ns` did not see it had opened.
        let expect = format!("{to}/expect");
        if ctx.vcs.workspace_file_read(root, &base, &expect)?.is_some() {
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
            if !said("pushing").any(|e| e["commit"] == at.as_str()) {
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
                for case in cases.iter().filter(|case| refused(case) + 1 >= TRIES_MAX) {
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
        ctx.forge
            .change_request_create(root, BRANCH, unit, TITLE, &body(&names, &events), &[])?;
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

/// Why the cases are added.
const WHY: &str = "Each case is a change whose review passed it and that a later unit found a defect in,\nso the review is tested against what it really missed.";

const UNIT_TEXT: &str = "Reviews passed changes that a later unit found a defect in. `ns` keeps such changes as \
     review cases and proposes them in the change request that closes this unit.\n\nA person merges or \
     refuses that change request: nothing builds this unit. To refuse it, close both.";

/// The description of the change request with the cases `names`, which the run log's `events` tell
/// the units of.
fn body(names: &[String], events: &[Value]) -> String {
    let list: String = names
        .iter()
        .map(|name| {
            let kept = events
                .iter()
                .rfind(|e| e["eval_case"] == "kept" && e["case"] == name.as_str());
            let said = kept.and_then(|e| {
                let (unit, fixed_by) = (e["introduced_in"].as_str()?, e["unit"].as_str()?);
                Some(format!(
                    ": the change of #{unit}, with a defect that #{fixed_by} fixed"
                ))
            });
            format!("- `{name}`{}\n", said.unwrap_or_default())
        })
        .collect();
    format!(
        "{DISCLOSURE}\n\n{}\n\n{list}\nA session judged that a careful reader can find each defect in \
         the change, and gave its place. No eval was run on them.\n\nBefore you merge, read each case: \
         that its `defect` names the right lines, that nothing in it is private, and that nothing else \
         is wrong with the change. It is the real change, so cut it down where that makes it clearer. \
         To refuse one, delete its directory. To refuse all, close this change request and its unit: \
         `ns` does not propose the same changes again.",
        WHY.replace('\n', " ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -10,3 +10,4 @@ fn a() {\n one\n-two\n+2\n+3\n four\ndiff --git a/b.rs b/b.rs\nnew file mode 100644\n--- /dev/null\n+++ b/b.rs\n@@ -0,0 +1 @@\n+x\n";

    fn said(more: &str) -> String {
        format!("Read it.\nFAIR: yes\n{more}\nWRONG: it drops a line.")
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
            other => panic!("{text}: {other:?}"),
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
        let shown = |at: &str| is_shown(&review_case::location_parse(at).unwrap(), &diff);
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
                other => panic!("{kind}: {other:?}"),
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
        let found = pending_find(&defects, &events);
        let units: Vec<_> = found.iter().map(|p| p.fixed_by.as_str()).collect();
        assert_eq!(units, ["7", "3", "2"]);
        assert_eq!((&found[0].fix[..], &found[1].unit), ("fix7", &None));
    }

    #[test]
    fn a_review_passed_the_change_only_when_its_last_one_did_and_it_merged_as_that_commit() {
        let judged = |verdict: &str| json!({"unit": "1", "state": "review", "judged": "c", "verdict": verdict, "at": 1});
        let merged = json!({"unit": "1", "merged_as": "abc", "at": 2});
        let accepted = json!({"unit": "1", "decided": "accept", "at": 2});
        let passed = |events: &[Value]| review_passed(events, "1", "abc");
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
