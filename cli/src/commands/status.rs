use anyhow::{Context, Result};
use clap::Args as ClapArgs;
use serde::Serialize;
use serde_json::{json, Value};

use crate::approvals::{approval_in_force, FileApprovals};
use crate::areas::{self, Areas, Taken};
use crate::forge::{ChangeState, Checks, Forge, Unit};
use crate::offers::{self, Offers};
use crate::record_approval::{self, Begun, Waits};
use crate::runlog::{Reason, Resume, RunLog};
use crate::state::State;
use crate::states::after_merge::{self, Unchecked};
use crate::states::{self, findings, left, ship};
use crate::transcripts::Transcripts;
use crate::vcs::Vcs;
use crate::{
    artifact, auto, forge, harness, lock, manifest, places, status, token_totals, vcs, workspace,
};

/// The state of a change request that can still merge.
const OPEN: &str = "open";

#[derive(Clone, Copy, PartialEq)]
enum ChecksRead {
    Skip,
    Read,
}

#[derive(Clone, Copy, PartialEq)]
enum FindingsText {
    CountsOnly,
    WithText,
}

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
        let detail = json!(detail);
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
            for item in &items {
                println!("{}", json!(item));
            }
        } else if items.is_empty() {
            println!("Nothing needs a person.");
        } else {
            for item in &items {
                println!(
                    "#{} {}\n    {}: {}",
                    item.unit,
                    terminal_safe(&item.title),
                    terminal_safe(&item.what),
                    terminal_safe(&item.place)
                );
            }
        }
        return Ok(());
    }
    println!("{}", json!({ "units": units_list(&root)? }));
    Ok(())
}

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
            described.waits_for_areas = area_waits_describe(unit, &taken);
            let named: Vec<String> = auto::blockers_undocumented(unit, &open)
                .iter()
                .map(|n| format!("#{n}"))
                .collect();
            if !named.is_empty() {
                described.blocker_note = Some(format!(
                    "blocked by {} in a line that is not in the documented form, a `Blocked by: #a, #b` first line",
                    named.join(", ")
                ));
            }
            Ok(json!(described))
        })
        .collect()
}

fn area_waits_describe(unit: &Unit, taken: &Taken) -> Option<Value> {
    let waits = taken.waits_of(unit);
    (!waits.is_empty() && unit.labels.iter().any(|l| l == auto::READY))
        .then(|| areas::waits_json(&waits))
}

/// Anyone who opens an issue chooses its title, which must not send control sequences to the
/// person's terminal.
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

fn cut_off_in(log: &RunLog, id: &str) -> Option<State> {
    match log.resume(id).ok()? {
        Resume::At(state) => (!log.is_waiting(id).ok()?).then_some(state),
        Resume::Stuck(state) => Some(state),
        Resume::Fresh | Resume::WaitingForMerge | Resume::Finished => None,
    }
}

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

/// A unit as `ns unit list` prints it.
#[derive(Serialize)]
struct Described {
    unit: u64,
    title: String,
    status: Option<String>,
    state: Option<String>,
    moved_at: Option<u64>,
    change_request: Option<ChangeRequestDescribed>,
    approved: Option<Value>,
    running: Option<Running>,
    /// Only ever `true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    stale: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    offer: Option<OfferDescribed>,
    #[serde(skip_serializing_if = "Option::is_none")]
    waits_for_areas: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    blocker_note: Option<String>,
}

#[derive(Serialize)]
struct ChangeRequestDescribed {
    url: String,
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    checks: Option<ChecksDescribed>,
    /// Whether the unit has the newest base branch.
    #[serde(skip_serializing_if = "Option::is_none")]
    base: Option<&'static str>,
}

#[derive(Serialize)]
struct ChecksDescribed {
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    failing: Option<Vec<String>>,
}

#[derive(Serialize)]
struct Running {
    pid: u32,
    since: u64,
}

#[derive(Serialize)]
struct OfferDescribed {
    id: String,
    claimed: bool,
}

fn unit_describe(
    forge: &dyn Forge,
    vcs: &dyn Vcs,
    log: &RunLog,
    root: &std::path::Path,
    queue: bool,
    unit: &Unit,
    checks: ChecksRead,
) -> Result<Described> {
    let id = unit.number.to_string();
    let last = log.last_move(&id)?;
    let wanted = workspace::locate(root, &id)?;
    let change_request = match forge.change_request_get(root, &wanted.branch)? {
        None => None,
        Some(cr) => {
            let state = match cr.state {
                ChangeState::Open => OPEN,
                ChangeState::Merged => "merged",
                ChangeState::Closed => "closed",
            };
            let mut described = ChangeRequestDescribed {
                url: cr.url,
                state,
                checks: None,
                base: None,
            };
            if checks == ChecksRead::Read && cr.state == ChangeState::Open {
                let checks = forge.change_request_checks_get(root, cr.number)?;
                described.checks = Some(checks_describe(checks));
            }
            if queue && cr.state == ChangeState::Open && wanted.path.exists() {
                described.base = Some(match ship::base_behind(vcs, log, root, &wanted.path, &id) {
                    Ok(Some(_)) => "behind",
                    Ok(None) => "current",
                    Err(_) => "unknown",
                });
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
    let open = change_request.as_ref().is_some_and(|cr| cr.state == OPEN);
    let approved = if open {
        let approvals = FileApprovals::open(vcs, root)?;
        approval_in_force(&approvals, log, unit.number, chrono::Local::now())?.map(|a| a.json())
    } else {
        None
    };
    let stale = running.is_none() && is_stale(forge, root, &state_dir, unit)?;
    let mut offers = Offers::of(&state_dir).list()?.into_iter();
    let offer = offers.find(|o| o.unit == unit.number);
    Ok(Described {
        unit: unit.number,
        title: unit.title.clone(),
        status: label.cloned(),
        state: last.as_ref().map(|m| m.to.to_string()),
        moved_at: last.and_then(|m| m.at),
        change_request,
        approved,
        running: running.map(|h| Running {
            pid: h.pid,
            since: h.since,
        }),
        stale: stale.then_some(true),
        offer: offer.map(|o| OfferDescribed {
            claimed: o.status == offers::Status::Claimed,
            id: o.id,
        }),
        waits_for_areas: None,
        blocker_note: None,
    })
}

fn checks_describe(checks: Checks) -> ChecksDescribed {
    let (state, failing) = match checks {
        Checks::Passed(_) => ("passing", None),
        Checks::Failed(names) | Checks::Infra(names) => ("failing", Some(names)),
        Checks::Pending | Checks::NoneReported => ("pending", None),
    };
    ChecksDescribed { state, failing }
}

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
        return Ok(record_approval::spec_waits_find(unit, &comments));
    }
    let begun = super::run::unit_begun(log, unit.number)?;
    // One that waits for a person and never ran waits for something else, unless it has a record.
    let begun = if has(auto::READY) { begun } else { Begun::Yes };
    Ok(record_approval::waits_find(unit, &comments, begun))
}

/// A unit a person must act on.
#[derive(Serialize)]
struct Item {
    unit: u64,
    title: String,
    action: &'static str,
    what: String,
    #[serde(rename = "where")]
    place: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    stopped: Option<StoppedIn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    checks: Option<ChecksDescribed>,
    /// The state it waits to run, at a gate.
    #[serde(skip_serializing_if = "Option::is_none")]
    waiting: Option<String>,
}

/// Where a unit got stuck.
#[derive(Serialize)]
struct StoppedIn {
    reason: Option<&'static str>,
    state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
}

fn attention_find(
    forge: &dyn Forge,
    vcs: &dyn Vcs,
    log: &RunLog,
    root: &std::path::Path,
    unit: &Unit,
) -> Result<Option<Item>> {
    let has = |label: &str| unit.labels.iter().any(|l| l == label);
    let n = unit.number;
    let id = n.to_string();
    let item = |action: &'static str, what: &str, place: &str| Item {
        unit: n,
        title: unit.title.clone(),
        action,
        what: what.to_string(),
        place: place.to_string(),
        stopped: None,
        checks: None,
        waiting: None,
    };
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
        let reason = stopped.reason.map(Reason::name);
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
            .and_then(|e| Some(format!("; {}", e.why?)))
            .unwrap_or_default();
        let next = repair_command(vcs, root, &id, stopped.from);
        let found = match &next {
            Some(command) => item(
                "stuck",
                &format!("its workspace was changed since it got stuck{why}{moved}; build on that"),
                command,
            ),
            None => item(
                "stuck",
                &format!("read why it got stuck{why}{moved}"),
                &format!("ns unit show {n}"),
            ),
        };
        return Ok(Some(Item {
            stopped: Some(StoppedIn {
                reason,
                state,
                next,
            }),
            ..found
        }));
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
            let said = match &checks.failing {
                Some(names) => format!("failing: {}", names.join(", ")),
                None => checks.state.to_string(),
            };
            let why = if dir.exists() {
                match ship::holds_list(vcs, root, &dir, &id) {
                    Ok(holds) => holds.into_iter().next(),
                    Err(e) => Some(format!("its reasons could not be read: {e:#}")),
                }
            } else {
                None
            };
            let why = why.map(|why| format!("; {why}")).unwrap_or_default();
            let found = item(
                "merge",
                &format!("merge the change request; checks {said}{why}"),
                &cr.url,
            );
            return Ok(Some(Item {
                checks: Some(checks),
                ..found
            }));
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
            let found = match repair_command(vcs, root, &id, cut_off_in(log, &id)) {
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
            Item {
                waiting: Some(next.to_string()),
                ..found
            }
        }
        None => item(
            "decide",
            "decide what it waits for: hardware, credentials or a decision",
            &unit.url,
        ),
    }))
}

/// A unit as `ns unit show` prints it.
#[derive(Serialize)]
struct Detail {
    #[serde(flatten)]
    described: Described,
    records: Value,
    attempt: Option<u32>,
    max_attempts: u32,
    conflict_returns: usize,
    tokens: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    waits_for_approval: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    waits_for: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stopped: Option<StoppedIn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unreviewed: Option<UnreviewedCommit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    after_merge: Option<Vec<Unchecked>>,
    #[serde(flatten)]
    in_workspace: Option<InWorkspace>,
}

#[derive(Serialize)]
struct UnreviewedCommit {
    commit: Option<String>,
    why: Option<String>,
}

/// What only the workspace says of a unit, so none of it is there once that is removed.
#[derive(Serialize)]
struct InWorkspace {
    #[serde(skip_serializing_if = "Option::is_none")]
    needs: Option<Value>,
    artifacts: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    findings: Option<Value>,
}

fn unit_detail(
    forge: &dyn Forge,
    vcs: &dyn Vcs,
    log: &RunLog,
    root: &std::path::Path,
    queue: bool,
    unit: &Unit,
    text: FindingsText,
) -> Result<Detail> {
    let id = unit.number.to_string();
    let mut described = unit_describe(forge, vcs, log, root, queue, unit, ChecksRead::Read)?;
    let areas = Areas::open(vcs, root)?;
    if unit.labels.iter().any(|l| l == auto::READY) && areas.due(unit.number)? {
        described.waits_for_areas =
            area_waits_describe(unit, &areas.taken(&forge.unit_list(root)?)?);
    }
    let comments = forge.unit_comments_list(root, unit.number)?;
    let waits = approval_waits_find(forge, log, root, unit)?;
    let (waits_for_approval, mut next) = waits.map(|w| (w.why, w.next)).unzip();
    let attempt = log.attempt(&id)?;
    let max_attempts = manifest::max_attempts_read(root)?;
    let conflict_returns = log.conflict_returns(&id)?;
    let waits_for = match &described.running {
        Some(running) => log.waits_for(&id, running.since)?,
        None => None,
    };
    let kept = Transcripts::open(vcs, root)?.sessions(&id)?;
    let last = log.last_move(&id)?;
    let stuck = last.filter(|m| m.to == State::Stuck);
    let stopped = stuck.as_ref().map(|m| StoppedIn {
        reason: m.reason.map(Reason::name),
        state: m.from.map(|s| s.to_string()),
        next: repair_command(vcs, root, &id, m.from),
    });
    if stuck.is_none() && described.running.is_none() && next.is_none() {
        let repair = repair_command(vcs, root, &id, cut_off_in(log, &id));
        let resume = || described.stale.map(|_| format!("ns unit run {id}"));
        next = repair.or_else(resume);
    }
    let unreviewed = log.unreviewed_last(&id)?.map(|entry| UnreviewedCommit {
        commit: entry.unreviewed.read().cloned(),
        why: entry.why,
    });
    let left = after_merge::outstanding_shown(log, &id)?;
    let wanted = workspace::locate(root, &id)?;
    let in_workspace = wanted
        .path
        .exists()
        .then(|| workspace_describe(vcs, root, &wanted.path, &described, stuck, text))
        .transpose()?;
    Ok(Detail {
        described,
        records: record_approval::describe(unit, &comments),
        attempt,
        max_attempts,
        conflict_returns,
        tokens: token_totals::read(&*harness::get(), &kept).json(),
        waits_for_approval,
        next,
        waits_for,
        stopped,
        unreviewed,
        after_merge: (!left.is_empty()).then_some(left),
        in_workspace,
    })
}

fn workspace_describe(
    vcs: &dyn Vcs,
    root: &std::path::Path,
    dir: &std::path::Path,
    described: &Described,
    stuck: Option<crate::runlog::Move>,
    text: FindingsText,
) -> Result<InWorkspace> {
    let id = described.unit.to_string();
    let open = described
        .change_request
        .as_ref()
        .is_some_and(|cr| cr.state == OPEN);
    let waiting = described.status.as_deref() == Some(status::WAITING_FOR_HUMAN);
    let held = if open && waiting {
        ReviewHold::Held
    } else {
        ReviewHold::NotHeld
    };
    Ok(InWorkspace {
        needs: needs_find(vcs, root, dir, &id, stuck, held)?,
        artifacts: artifacts_list(dir, &id),
        findings: findings_read(dir, &id, text),
    })
}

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
