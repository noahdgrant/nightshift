use anyhow::{Context, Result};
use clap::Args as ClapArgs;
use serde_json::{json, Value};

use crate::approvals::{approval_in_force, FileApprovals};
use crate::areas::{self, Areas, Taken};
use crate::forge::{ChangeState, Checks, Forge, Unit};
use crate::offers::{self, Offers};
use crate::record_approval::{self, Begun, Waits};
use crate::runlog::{Reason, Resume, RunLog};
use crate::state::State;
use crate::states::{self, findings, left, ship};
use crate::transcripts::Transcripts;
use crate::vcs::Vcs;
use crate::{
    artifact, auto, forge, harness, lock, manifest, places, status, token_totals, vcs, workspace,
};

/// Whether `unit_describe` asks the forge for the change request's checks, which the list skips.
#[derive(Clone, Copy, PartialEq)]
enum ChecksRead {
    Skip,
    Read,
}

/// Whether `findings` carries the text of the findings as well as their counts.
#[derive(Clone, Copy, PartialEq)]
enum FindingsText {
    CountsOnly,
    WithText,
}

/// Whether the unit's change request is held for a person to review.
#[derive(Clone, Copy, PartialEq)]
enum ReviewHold {
    Held,
    NotHeld,
}

#[derive(ClapArgs)]
pub struct ListArgs {
    /// List only the units a person must act on, each with what to do and where: a change
    /// request to merge, a spec or a plan to approve, a stuck unit to read, one whose run was killed
    /// to resume, a gate to pass, or a decision on the unit.
    #[arg(long)]
    attention: bool,
    /// With `--attention`, print one JSON line for each unit instead of text.
    #[arg(long, requires = "attention")]
    json: bool,
}

#[derive(ClapArgs)]
pub struct ShowArgs {
    /// The unit to describe in full: its number on the forge.
    unit: u64,
    /// Also give the text of its findings.
    #[arg(long)]
    findings: bool,
}

/// What `ns unit list` and `ns unit show` ask for: one unit in full, or the list.
pub struct Args {
    unit: Option<u64>,
    findings: bool,
    attention: bool,
    json: bool,
}

impl From<ListArgs> for Args {
    fn from(list: ListArgs) -> Args {
        Args {
            unit: None,
            findings: false,
            attention: list.attention,
            json: list.json,
        }
    }
}

impl From<ShowArgs> for Args {
    fn from(show: ShowArgs) -> Args {
        Args {
            unit: Some(show.unit),
            findings: show.findings,
            attention: false,
            json: false,
        }
    }
}

/// Prints every open unit, in the order `ns runner start` takes them, with its status, where the run log
/// says it stands, and its change request, and for an open one whether it is `current` with the
/// base branch or `behind` it, which only the unit's workspace can say. Given a unit, prints that
/// one in full instead: see `unit_detail`. Changes nothing.
pub fn run(args: Args) -> Result<()> {
    let vcs = vcs::get();
    let root = vcs.root_find(&std::env::current_dir()?)?;
    let forge = forge::get();
    let log = RunLog::open(vcs.as_ref(), &root)?;
    let queue = manifest::merge_queue_read(&root)?;
    if let Some(number) = args.unit {
        let unit = forge
            .unit_get(&root, number)
            .with_context(|| format!("unit {number} does not exist or cannot be read"))?;
        let detail = unit_detail(
            forge.as_ref(),
            vcs.as_ref(),
            &log,
            &root,
            queue,
            &unit,
            if args.findings {
                FindingsText::WithText
            } else {
                FindingsText::CountsOnly
            },
        )?;
        println!("{detail}");
        return Ok(());
    }
    if args.attention {
        let mut open = forge.unit_list(&root)?;
        open.sort_by_key(auto::order);
        let mut items = Vec::new();
        for unit in &open {
            items.extend(attention_find(
                forge.as_ref(),
                vcs.as_ref(),
                &log,
                &root,
                unit,
            )?);
        }
        if args.json {
            items.iter().for_each(|item| println!("{item}"));
        } else if items.is_empty() {
            println!("Nothing needs a person.");
        } else {
            for item in &items {
                let text = |key: &str| terminal_safe(item[key].as_str().unwrap_or_default());
                println!(
                    "#{} {}\n    {}: {}",
                    item["unit"],
                    text("title"),
                    text("what"),
                    text("where")
                );
            }
        }
        return Ok(());
    }
    println!("{}", json!({ "units": units_list(&root)? }));
    Ok(())
}

/// Every open unit of the repository at `root`, in the order `ns runner start` takes them, as `ns unit list`
/// lists it.
pub(crate) fn units_list(root: &std::path::Path) -> Result<Vec<Value>> {
    let vcs = vcs::get();
    let forge = forge::get();
    let log = RunLog::open(vcs.as_ref(), root)?;
    let queue = manifest::merge_queue_read(root)?;
    let mut open = forge.unit_list(root)?;
    open.sort_by_key(auto::order);
    let taken = Areas::open(vcs.as_ref(), root)?.taken(&open)?;
    open.iter()
        .map(|unit| {
            let mut described = unit_describe(
                forge.as_ref(),
                vcs.as_ref(),
                &log,
                root,
                queue,
                unit,
                ChecksRead::Skip,
            )?;
            area_waits_describe(&mut described, unit, &taken);
            let named: Vec<String> = auto::blockers_undocumented(unit, &open)
                .iter()
                .map(|n| format!("#{n}"))
                .collect();
            if !named.is_empty() {
                described["blocker_note"] = format!(
                    "blocked by {} in a line that is not in the documented form, a `Blocked by: #a, #b` first line",
                    named.join(", ")
                )
                .into();
            }
            Ok(described)
        })
        .collect()
}

/// Notes on a ready unit the areas it waits for, each with the unit that has taken it, when
/// `ns runner start` would pass it over for them.
fn area_waits_describe(described: &mut Value, unit: &Unit, taken: &Taken) {
    let waits = taken.waits_of(unit);
    if !waits.is_empty() && unit.labels.iter().any(|l| l == auto::READY) {
        described["waits_for_areas"] = areas::waits_json(&waits);
    }
}

/// `text` with each control character written as its escape, so forge text (a title anyone who
/// opens an issue chooses) cannot move the cursor or send sequences to the person's terminal.
fn terminal_safe(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() {
                c.escape_default().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// Whether `unit` is in progress with no process that runs it or waits for a place to: its run died
/// without a trace.
fn is_stale(
    forge: &dyn Forge,
    root: &std::path::Path,
    state_dir: &std::path::Path,
    unit: &Unit,
) -> Result<bool> {
    let in_progress = |unit: &Unit| unit.labels.iter().any(|l| l == status::IN_PROGRESS);
    let lock = lock::unit_lock_name(&unit.number.to_string());
    let has_process = || -> Result<bool> {
        // The wait first: a unit that gets its place holds the lock before it lets go of its ticket.
        Ok(places::waiting_holder(state_dir, unit.number)?.is_some()
            || lock::lock_holder(state_dir, &lock).is_some())
    };
    // Read again, for its run may have ended since `unit` was read, or another begun.
    Ok(in_progress(unit)
        && !has_process()?
        && in_progress(&forge.unit_get(root, unit.number)?)
        && !has_process()?)
}

/// The state a run of unit `id` that got stuck, was stopped or was killed ended in. `None` when it
/// ended in another way, and when the run log does not say, which must not fail a list.
fn cut_off_in(log: &RunLog, id: &str) -> Option<State> {
    match log.resume(id).ok()? {
        Resume::At(state) => (!log.is_waiting(id).ok()?).then_some(state),
        Resume::Stuck(state) => Some(state),
        Resume::Fresh | Resume::WaitingForMerge | Resume::Finished => None,
    }
}

/// The command that goes on with what a person changed in the workspace of unit `id`, which ended in
/// `state`. `None` when nobody did, and when that cannot be read, which must not fail a list.
fn repair_command(
    vcs: &dyn Vcs,
    root: &std::path::Path,
    id: &str,
    state: Option<State>,
) -> Option<String> {
    let dir = workspace::locate(root, id).ok()?.path;
    if !dir.exists() {
        return None;
    }
    let state = state?;
    match left::person_edit(vcs, &dir, id, state).ok()?? {
        left::Edit::Uncommitted => Some(left::build_command(id)),
        // `ship` has a commit reviewed by itself.
        left::Edit::Committed => (state == State::Review).then(|| left::build_command(id)),
    }
}

fn unit_describe(
    forge: &dyn Forge,
    vcs: &dyn Vcs,
    log: &RunLog,
    root: &std::path::Path,
    queue: bool,
    unit: &Unit,
    checks: ChecksRead,
) -> Result<Value> {
    let id = unit.number.to_string();
    let last = log.last_move(&id)?;
    let wanted = workspace::locate(root, &id)?;
    let change_request = match forge.change_request_get(root, &wanted.branch)? {
        None => None,
        Some(cr) => {
            let state = match cr.state {
                ChangeState::Open => "open",
                ChangeState::Merged => "merged",
                ChangeState::Closed => "closed",
            };
            let mut described = json!({ "url": cr.url, "state": state });
            if checks == ChecksRead::Read && cr.state == ChangeState::Open {
                described["checks"] =
                    checks_describe(forge.change_request_checks_get(root, cr.number)?);
            }
            if queue && cr.state == ChangeState::Open && wanted.path.exists() {
                // An unreachable origin must not fail the whole list; the base is just unknown.
                described["base"] = match ship::base_behind(vcs, log, root, &wanted.path, &id) {
                    Ok(Some(_)) => "behind",
                    Ok(None) => "current",
                    Err(_) => "unknown",
                }
                .into();
            }
            Some(described)
        }
    };
    let state_dir = vcs.state_dir_find(root)?;
    let running = lock::lock_holder(&state_dir, &lock::unit_lock_name(&id));
    let label = unit
        .labels
        .iter()
        .find(|l| l.starts_with(auto::STATE_PREFIX));
    let open = change_request
        .as_ref()
        .is_some_and(|cr| cr["state"] == "open");
    let approved = if open {
        let approvals = FileApprovals::open(vcs, root)?;
        approval_in_force(&approvals, log, unit.number, chrono::Local::now())?.map(|a| a.json())
    } else {
        None
    };
    let mut described = json!({
        "unit": unit.number,
        "title": unit.title,
        "status": label,
        "state": last.as_ref().map(|m| m.to.to_string()),
        "moved_at": last.and_then(|m| m.at),
        "change_request": change_request,
        "approved": approved,
        "running": running.as_ref().map(|h| json!({ "pid": h.pid, "since": h.since })),
    });
    if running.is_none() && is_stale(forge, root, &state_dir, unit)? {
        described["stale"] = true.into();
    }
    // A supervised run waits on it: claimed, a supervisor works on it; open, none has yet.
    let offers = Offers::of(&state_dir).list()?;
    if let Some(offer) = offers.iter().find(|o| o.unit == unit.number) {
        described["offer"] =
            json!({ "id": offer.id, "claimed": offer.status == offers::Status::Claimed });
    }
    Ok(described)
}

fn checks_describe(checks: Checks) -> Value {
    match checks {
        Checks::Passed(_) => json!({ "state": "passing" }),
        Checks::Failed(names) | Checks::Infra(names) => {
            json!({ "state": "failing", "failing": names })
        }
        // No check reported yet on an open request: none has started, so it is not passing.
        Checks::Pending | Checks::NoneReported => json!({ "state": "pending" }),
    }
}

/// Why `unit` waits for a person to approve its spec or its plan, when its status is one from which
/// it would be planned or built next.
fn approval_waits_find(
    forge: &dyn Forge,
    log: &RunLog,
    root: &std::path::Path,
    unit: &Unit,
) -> Result<Option<Waits>> {
    let has = |label: &str| unit.labels.iter().any(|l| l == label);
    let builds = has(auto::READY) || has(status::WAITING_FOR_HUMAN);
    if !builds && !has(status::NEEDS_DEFINE) {
        return Ok(None);
    }
    let comments = forge.unit_comments_list(root, unit.number)?;
    if !builds {
        // Without a spec it waits for one, and with an approved one for a plan.
        return Ok(record_approval::spec_waits_find(unit, &comments));
    }
    let begun = super::run::unit_begun(log, unit.number)?;
    // One that waits for a person and never ran waits for something else, unless it has a record.
    let begun = if has(auto::READY) { begun } else { Begun::Yes };
    Ok(record_approval::waits_find(unit, &comments, begun))
}

/// What a person must do next on `unit`, in a few words, and where to do it, or `None` when the
/// unit needs nobody: it is ready with nothing to approve, running, waiting on other units, or its run reached `done` and
/// it waits only for `ns` to grade a change request a person merged. The status label says whether a person is needed; the run log
/// and the change request say which action.
fn attention_find(
    forge: &dyn Forge,
    vcs: &dyn Vcs,
    log: &RunLog,
    root: &std::path::Path,
    unit: &Unit,
) -> Result<Option<Value>> {
    let has = |label: &str| unit.labels.iter().any(|l| l == label);
    let n = unit.number;
    let id = n.to_string();
    let item = |action: &str, what: &str, place: &str| json!({ "unit": n, "title": unit.title, "action": action, "what": what, "where": place });
    if has(status::NEEDS_INFO) {
        return Ok(Some(item(
            "decide",
            &format!("answer the question in a comment, then `ns unit triage {n}`"),
            &unit.url,
        )));
    }
    let approve = |waits: Waits| Ok(Some(item("approve", &waits.why, &waits.next)));
    if has(auto::READY) {
        return approval_waits_find(forge, log, root, unit)?.map_or(Ok(None), approve);
    }
    if has(status::NEEDS_DEFINE) {
        if let Some(waits) = approval_waits_find(forge, log, root, unit)? {
            return approve(waits);
        }
        if record_approval::plan_due(unit, &forge.unit_comments_list(root, n)?) {
            return Ok(Some(item(
                "plan",
                "plan it from its approved spec",
                &format!("ns unit plan {n}"),
            )));
        }
        return Ok(Some(item(
            "decide",
            "define what to build with the agent",
            &format!("ns unit define {n}"),
        )));
    }
    if has(status::STUCK) {
        let Some(stopped) = log.last_move(&id)?.filter(|m| m.to == State::Stuck) else {
            return Ok(Some(item(
                "stuck",
                "read why it got stuck",
                &format!("ns unit show {n}"),
            )));
        };
        let reason = stopped.reason.map(|r| r.name());
        let state = stopped.from.map(|s| s.to_string());
        let why = match (reason, &state) {
            (Some(reason), Some(state)) => format!(": {reason} in {state}"),
            (Some(reason), None) => format!(": {reason}"),
            (None, Some(state)) => format!(": in {state}"),
            (None, None) => String::new(),
        };
        let moved = match stopped.reason {
            Some(Reason::Unreviewed) => log.unreviewed_last(&id)?,
            Some(_) | None => None,
        };
        let moved = moved
            .and_then(|e| Some(format!("; {}", e["why"].as_str()?)))
            .unwrap_or_default();
        let mut told = json!({ "reason": reason, "state": state });
        let mut found = match repair_command(vcs, root, &id, stopped.from) {
            Some(command) => {
                told["next"] = command.as_str().into();
                item(
                    "stuck",
                    &format!(
                        "its workspace was changed since it got stuck{why}{moved}; build on that"
                    ),
                    &command,
                )
            }
            None => item(
                "stuck",
                &format!("read why it got stuck{why}{moved}"),
                &format!("ns unit show {n}"),
            ),
        };
        found["stopped"] = told;
        return Ok(Some(found));
    }
    if is_stale(forge, root, &vcs.state_dir_find(root)?, unit)? {
        return Ok(Some(
            match repair_command(vcs, root, &id, cut_off_in(log, &id)) {
                Some(command) => item(
                    "stale",
                    "its run was killed, and its workspace holds changes; build on them",
                    &command,
                ),
                None => item(
                    "stale",
                    "its run was killed; resume it",
                    &format!("ns unit run {n}"),
                ),
            },
        ));
    }
    if !has(status::WAITING_FOR_HUMAN) && !has(status::LEGACY_READY_FOR_HUMAN) {
        return Ok(None);
    }
    let workspace::Workspace {
        path: dir, branch, ..
    } = workspace::locate(root, &id)?;
    match forge.change_request_get(root, &branch)? {
        // Only a run that reached `done` or waited for the merge is graded and cleaned up by `ns`
        // on its own; one that stopped at a gate after the merge waits for a person like any
        // other gate.
        Some(cr)
            if cr.state == ChangeState::Merged
                && matches!(
                    log.resume(&id),
                    Ok(Resume::Finished | Resume::WaitingForMerge)
                ) =>
        {
            return Ok(None)
        }
        Some(cr) if cr.state == ChangeState::Open => {
            let checks = checks_describe(forge.change_request_checks_get(root, cr.number)?);
            let said = match checks["failing"].as_array() {
                Some(names) => {
                    let names: Vec<&str> = names.iter().filter_map(Value::as_str).collect();
                    format!("failing: {}", names.join(", "))
                }
                None => checks["state"].as_str().unwrap_or_default().to_string(),
            };
            // The first reason, as `ship` gives it; `ns unit show` has them all.
            let why = match dir.exists() {
                true => match ship::holds_list(vcs, root, &dir, &id) {
                    Ok(holds) => holds.into_iter().next(),
                    // One workspace that cannot be read must not fail the whole list.
                    Err(e) => Some(format!("its reasons could not be read: {e:#}")),
                },
                false => None,
            };
            let why = why.map(|why| format!("; {why}")).unwrap_or_default();
            let mut found = item(
                "merge",
                &format!("merge the change request; checks {said}{why}"),
                &cr.url,
            );
            found["checks"] = checks;
            return Ok(Some(found));
        }
        Some(_) | None => {}
    }
    if let Some(waits) = approval_waits_find(forge, log, root, unit)? {
        return approve(waits);
    }
    // A run stopped at a gate leaves the unit's last move into the state it runs next.
    let gate = log
        .last_move(&id)?
        .map(|m| m.to)
        .filter(|s| s.next().is_some());
    Ok(Some(match gate {
        Some(next) => {
            let mut found = match repair_command(vcs, root, &id, cut_off_in(log, &id)) {
                Some(command) => item(
                    "gate",
                    &format!(
                        "it stopped in {next}, and its workspace was changed since; build on that"
                    ),
                    &command,
                ),
                None => item(
                    "gate",
                    &format!("read the artifacts, then run {next}"),
                    &format!("ns unit run {n}"),
                ),
            };
            found["waiting"] = next.to_string().into();
            found
        }
        None => item(
            "decide",
            "decide what it waits for: hardware, credentials or a decision",
            &unit.url,
        ),
    }))
}

/// One unit in full: what `unit_describe` gives, with its spec and its plan and who approved them, the
/// approval it waits for, the attempt it is in out of the most a state
/// may have, how often a rebase conflict sent it back to `build`, the unit it waits for when that
/// one merges next, why it stopped when it is stuck, the commit `ship` found that no review has
/// judged, what a person must do when the unit waits for one, the tokens of its kept sessions, the
/// paths of its artifacts, and how many findings the checks made (their text with `text`). What
/// needs the unit's workspace is left out when the workspace is gone.
fn unit_detail(
    forge: &dyn Forge,
    vcs: &dyn Vcs,
    log: &RunLog,
    root: &std::path::Path,
    queue: bool,
    unit: &Unit,
    text: FindingsText,
) -> Result<Value> {
    let id = unit.number.to_string();
    let mut described = unit_describe(forge, vcs, log, root, queue, unit, ChecksRead::Read)?;
    let areas = Areas::open(vcs, root)?;
    // Only a ready unit that has not started can wait, so no other costs a look at every unit.
    if unit.labels.iter().any(|l| l == auto::READY) && areas.due(unit.number)? {
        area_waits_describe(&mut described, unit, &areas.taken(&forge.unit_list(root)?)?);
    }
    let comments = forge.unit_comments_list(root, unit.number)?;
    described["records"] = record_approval::describe(unit, &comments);
    if let Some(waits) = approval_waits_find(forge, log, root, unit)? {
        described["waits_for_approval"] = waits.why.into();
        described["next"] = waits.next.into();
    }
    described["attempt"] = json!(log.attempt(&id)?);
    described["max_attempts"] = manifest::max_attempts_read(root)?.into();
    described["conflict_returns"] = log.conflict_returns(&id)?.into();
    if let Some(since) = described["running"]["since"].as_u64() {
        if let Some(other) = log.waits_for(&id, since)? {
            described["waits_for"] = other.into();
        }
    }
    // Only the sessions kept so far: the one running is kept when it ends.
    let kept = Transcripts::open(vcs, root)?.sessions(&id)?;
    described["tokens"] = token_totals::read(&*harness::get(), &kept).json();
    let last = log.last_move(&id)?;
    let stuck = last.filter(|m| m.to == State::Stuck);
    if let Some(m) = &stuck {
        described["stopped"] = json!({
            "reason": m.reason.map(|r| r.name()),
            "state": m.from.map(|s| s.to_string()),
        });
        if let Some(command) = repair_command(vcs, root, &id, m.from) {
            described["stopped"]["next"] = command.into();
        }
    }
    if stuck.is_none() && described["running"].is_null() && described.get("next").is_none() {
        let repair = repair_command(vcs, root, &id, cut_off_in(log, &id));
        let resume = || (described["stale"] == true).then(|| format!("ns unit run {id}"));
        if let Some(command) = repair.or_else(resume) {
            described["next"] = command.into();
        }
    }
    if let Some(event) = log.unreviewed_last(&id)? {
        described["unreviewed"] = json!({ "commit": event["unreviewed"], "why": event["why"] });
    }
    // Left by a merged unit, whose workspace may be gone by now.
    let left = states::after_merge::outstanding_shown(log, &id)?;
    if !left.is_empty() {
        described["after_merge"] = left.into();
    }
    let wanted = workspace::locate(root, &id)?;
    if !wanted.path.exists() {
        return Ok(described);
    }
    let dir = wanted.path;
    let open = described["change_request"]["state"] == "open";
    let waiting = described["status"] == status::WAITING_FOR_HUMAN;
    let held = if open && waiting {
        ReviewHold::Held
    } else {
        ReviewHold::NotHeld
    };
    if let Some(needs) = needs_find(vcs, root, &dir, &id, stuck, held)? {
        described["needs"] = needs;
    }
    described["artifacts"] = artifacts_list(&dir, &id);
    if let Some(found) = findings_read(&dir, &id, text) {
        described["findings"] = found;
    }
    Ok(described)
}

/// What a person must do, when `ns` knows: for a change request that waits for a person, the files
/// that make them merge it; for a unit stuck as inconclusive, the requirements still
/// unproven. A unit that waits for another reason (hardware, credentials, a decision) has none, for
/// `ns` does not know what the person must do then.
fn needs_find(
    vcs: &dyn Vcs,
    root: &std::path::Path,
    dir: &std::path::Path,
    id: &str,
    stuck: Option<crate::runlog::Move>,
    held: ReviewHold,
) -> Result<Option<Value>> {
    if stuck.is_some_and(|m| m.reason == Some(crate::runlog::Reason::Inconclusive)) {
        return Ok(states::unproven_list(dir, id)
            .ok()
            .filter(|l| !l.is_empty())
            .map(|unproven| json!({ "unproven": unproven })));
    }
    if held == ReviewHold::Held {
        let holds = ship::holds_list(vcs, root, dir, id)?;
        if !holds.is_empty() {
            return Ok(Some(json!({ "review": holds })));
        }
    }
    Ok(None)
}

/// The paths, in the workspace, of the build summary, the latest proof and the latest
/// review, for each that exists.
fn artifacts_list(dir: &std::path::Path, id: &str) -> Value {
    let path = |name: String| dir.join(artifact::DIR).join(id).join(name);
    let latest = |kind: &str| {
        let n = states::rounds_so_far(dir, id, kind);
        (n > 0).then(|| path(format!("{kind}-{n}.md")))
    };
    let mut listed = serde_json::Map::new();
    let build = path("build.md".into());
    if build.exists() {
        listed.insert("build".into(), json!(build));
    }
    for kind in ["proof", "review"] {
        if let Some(p) = latest(kind) {
            listed.insert(kind.into(), json!(p));
        }
    }
    Value::Object(listed)
}

/// How many requirements the latest proof left unmet and how many findings each session of the latest review made, with
/// their text when asked. `None` when no check has run.
fn findings_read(dir: &std::path::Path, id: &str, text: FindingsText) -> Option<Value> {
    let read = |kind: &str| {
        let n = states::rounds_so_far(dir, id, kind);
        (n > 0)
            .then(|| artifact::read(dir, id, &format!("{kind}-{n}.md")).ok())
            .flatten()
    };
    let proof = read("proof").map(|t| findings::unmet(&t));
    let review = read("review").map(|t| findings::review(&t));
    if proof.is_none() && review.is_none() {
        return None;
    }
    let mut counts = serde_json::Map::new();
    let mut texts = serde_json::Map::new();
    if let Some(found) = proof {
        counts.insert("proof".into(), found.len().into());
        texts.insert("proof".into(), json!(found));
    }
    if let Some(sessions) = review {
        let count = |s: &findings::Session| (s.name.clone(), json!(s.findings.len()));
        let text = |s: &findings::Session| (s.name.clone(), json!(s.findings));
        counts.insert(
            "review".into(),
            Value::Object(sessions.iter().map(count).collect()),
        );
        texts.insert(
            "review".into(),
            Value::Object(sessions.iter().map(text).collect()),
        );
    }
    if text == FindingsText::WithText {
        counts.insert("text".into(), Value::Object(texts));
    }
    Some(Value::Object(counts))
}
