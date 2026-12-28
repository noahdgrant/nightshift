use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, SystemTime};

use anyhow::{bail, Context as _, Result};
use chrono::{DateTime, Local};
use clap::{Args as ClapArgs, ValueEnum};
use serde_json::{json, Value};

use crate::approvals::FileApprovals;
use crate::areas::{self, Areas, Sharing};
use crate::artifact;
use crate::forge::{ChangeRequest, ChangeState};
use crate::lock::{UnitHold, UnitLock};
use crate::manifest::Place;
use crate::notify::{self, Facts, Move as Notice, Settings};
use crate::offers::Offers;
use crate::places::{self, Places};
use crate::record_approval::{self, waits_of, Begun, Waits};
use crate::runlog::{self, Decision, Move, Reason, Resume, RunLog};
use crate::state::{Outcome, State, RETIRED};
use crate::states::clean_up::{self, CleanUp};
use crate::states::merge_queue::Reservations;
use crate::states::ship::Refresh;
use crate::states::verdict::{self, Verdict};
use crate::states::{
    self, after_merge, left, retrospective, review, ship, Context, Done, BUILT_SNAPSHOT,
};
use crate::transcripts::Transcripts;
use crate::vcs::Vcs;
use crate::{
    auto, config, finding_outcomes, forge, harness, manifest, os, record, status, two_approvals,
    vcs, workspace,
};

#[derive(ClapArgs)]
pub struct Args {
    /// The unit to take to a merged change: its number on the forge.
    unit: u64,
    /// Delete the unit's workspace and branch, whatever they hold, and start over from `setup`.
    #[arg(long)]
    fresh: bool,
    /// Run the unit although the units that block it are open.
    #[arg(long)]
    ignore_blockers: bool,
    /// Run the unit although another unit has taken one of its areas.
    #[arg(long)]
    same_area: bool,
    /// Stop between states for the human, or go on.
    #[arg(long, value_enum, default_value_t = Gates::Stop)]
    gates: Gates,
    /// What to do with a unit whose review still found the work wanting after `[review]
    /// max_rounds` rounds. Without it such a unit does not run, unless a person merged its change
    /// request: then it is taken over to `retrospective`. `build` also works on any other unit that
    /// is in or stuck in `build`, `review` or `ship`, waits for a merge, or is `done`
    /// with its change request still open.
    #[arg(long, value_enum, conflicts_with = "fresh")]
    decide: Option<Decision>,
    /// What `build` is told, with the open findings, when `--decide build` sends the unit to it.
    #[arg(long, requires = "decide", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    note: Option<String>,
    /// Start no harness session: offer each session for a supervisor to run with `ns session
    /// start` and `ns session end`, and wait for it.
    #[arg(long)]
    supervised: bool,
    #[command(flatten)]
    options: Options,
    /// Whether `ns runner start` started the run, which never refreshes an open change request.
    #[arg(skip)]
    from_auto: bool,
    /// The moment `ns runner start` stops, which a usage limit must not make a run wait past.
    #[arg(skip)]
    until: Option<DateTime<Local>>,
    /// The place `ns runner start` took for the unit. Without it the run waits for one.
    #[arg(skip)]
    place: Option<UnitHold>,
}

/// What a run of a unit is told, which `ns runner start` passes on to each unit it runs.
#[derive(ClapArgs, Clone)]
pub struct Options {
    /// How many attempts a state may spend before the unit is stuck; a rebase conflict spends
    /// none. Without it, `[run] max_attempts` in `.nightshift/nightshift.toml`, or 3 when
    /// the repository does not set it.
    #[arg(long)]
    pub max_attempts: Option<u32>,
    /// Merge the change request once its checks pass. Without it, `ship` stops at ready to merge.
    #[arg(long)]
    pub merge: bool,
    /// How often to look at the change request's checks.
    #[arg(long, default_value_t = 30)]
    ci_poll_seconds: u64,
    /// How long to wait for the checks to finish before the state goes wrong. Without it,
    /// `[ship] ci_timeout_seconds` in `.nightshift/nightshift.toml`, or 1800 when the repository
    /// does not set it.
    #[arg(long)]
    pub ci_timeout_seconds: Option<u64>,
    /// How long to wait for the first check to be reported. After that a repository with no
    /// checks is taken to have none.
    #[arg(long, default_value_t = 300)]
    ci_start_seconds: u64,
    /// How long a harness session may take before it is killed and the state goes wrong.
    #[arg(long, default_value_t = 3600)]
    pub harness_timeout_seconds: u64,
    /// How long the repository's checks may take before they are killed and count as failed.
    #[arg(long, default_value_t = 1800)]
    checks_timeout_seconds: u64,
    /// The model every session uses, instead of the ones `[model]` in
    /// `.nightshift/nightshift.toml` names.
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub model: Option<String>,
    /// How often, while a harness session runs, to print a heartbeat. 0 prints none.
    #[arg(long, default_value_t = 60)]
    pub heartbeat_seconds: u64,
}

/// Who runs the sessions of a unit's run.
#[derive(Clone, Copy)]
pub enum Sessions {
    /// `ns` starts the harness itself.
    Headless,
    /// A supervisor runs each session from an offer.
    Supervised,
}

impl Args {
    /// A fresh or resumed run of `unit`, in the `place` taken for it, that goes on between states
    /// without a human.
    pub fn unattended(
        unit: u64,
        place: UnitHold,
        options: Options,
        until: Option<DateTime<Local>>,
        sessions: Sessions,
    ) -> Args {
        Args {
            unit,
            fresh: false,
            ignore_blockers: false,
            same_area: false,
            gates: Gates::Auto,
            decide: None,
            note: None,
            supervised: match sessions {
                Sessions::Headless => false,
                Sessions::Supervised => true,
            },
            options,
            from_auto: true,
            until,
            place: Some(place),
        }
    }
}

/// Whether `ns unit run` stops for the human between states.
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Gates {
    /// Stop before each state after the first one this run starts. Run again to go on.
    Stop,
    /// Go on without stopping.
    Auto,
}

/// Walks the unit through its states, from where it last stopped.
pub fn run(mut args: Args) -> Result<()> {
    let unit = args.unit.to_string();
    match (args.decide, &args.note) {
        (Some(Decision::Build), None) => {
            bail!("--decide build needs --note with what build is to do")
        }
        (Some(Decision::Accept | Decision::Close), Some(_)) => {
            bail!("--note goes only with --decide build")
        }
        _ => {}
    }
    // Read first so a bad value stops `ns` before it runs anything.
    let notify = config::notify()?;
    let from = std::env::current_dir()?;
    let vcs = vcs::get();
    let root = vcs.root_find(&from)?;
    let max_attempts = match args.options.max_attempts {
        Some(n) => n,
        None => manifest::max_attempts_read(&root)?,
    };
    let ci_timeout = match args.options.ci_timeout_seconds {
        Some(n) => n,
        None => manifest::ci_timeout_read(&root)?,
    };
    let keep = manifest::transcript_days_read(&root)?;
    // Read here so a bad value stops `ns` before it runs anything.
    manifest::review_sessions_read(&root)?;
    manifest::review_verifiers_read(&root)?;
    manifest::review_max_rounds_read(&root)?;
    manifest::retrospective_share_read(&root)?;
    manifest::model_read(&root, Place::Build, None)?;
    manifest::efforts_check(
        &root,
        &[Place::Build, Place::Review, Place::Risk],
        &*harness::get(),
        args.options.model.as_deref(),
    )?;
    manifest::retrospective_read(&root)?;
    manifest::human_review_refuse(&root)?;
    let queue = manifest::merge_queue_read(&root)?;
    let reserve_after_conflict = manifest::reserve_after_conflict_read(&root)?;
    let max_base_moves = manifest::max_base_moves_read(&root)?;
    let recheck_locally = manifest::recheck_locally_read(&root)?;
    let risk = manifest::risk_mode_read(&root)?;
    let rebase_on_resume = manifest::rebase_on_resume_read(&root)?;
    // Held until the function ends. Taken before anything of the unit's is read or deleted, and
    // a stop is caught from here on.
    let state_dir = vcs.state_dir_find(&root)?;
    let places = Places::read(&root, &state_dir)?;
    let areas = Areas::open(vcs.as_ref(), &root)?;
    let log = RunLog::open(vcs.as_ref(), &root)?;
    let _lock = match args.place.take() {
        Some(place) => place.work(),
        None => place_wait(&places, &log, args.unit)?,
    };
    Transcripts::open(vcs.as_ref(), &root)?.prune(keep, SystemTime::now());
    // A unit that has begun is not stopped, so that resuming it never hits a blocker.
    let begun = !args.fresh && unit_begun(&log, args.unit)? == Begun::Yes;
    let has_workspace = !args.fresh && workspace::locate(&root, &unit)?.path.exists();
    if !begun && !has_workspace && !args.ignore_blockers {
        blockers_check(forge::get().as_ref(), &log, &root, args.unit)?;
    }
    if !begun {
        approval_check(forge::get().as_ref(), &log, &root, args.unit)?;
    }
    // A decision is only for a unit that has begun, and is refused below for any other.
    let starts =
        args.decide.is_none() && (args.fresh || matches!(log.resume(&unit)?, Resume::Fresh));
    // Before anything is deleted, rewritten or paid for.
    let remote_check = |vcs: &dyn Vcs, state: State| -> Result<()> {
        let workspace = workspace::locate(&root, &unit)?;
        let (state, dir) = if args.fresh || !workspace.path.exists() {
            (State::Setup, &root)
        } else {
            (state, &workspace.path)
        };
        let branch = ship::Branch {
            id: &unit,
            name: &workspace.branch,
            dir,
        };
        ship::remote_start_check(vcs, &log, &branch, state)
    };
    if starts {
        remote_check(vcs.as_ref(), State::Setup)?;
        let sharing = if args.same_area {
            Sharing::Allowed
        } else {
            Sharing::Refused
        };
        areas_take(
            &areas,
            forge::get().as_ref(),
            &log,
            &root,
            args.unit,
            sharing,
        )?;
    }
    let resume = if args.fresh {
        workspace::discard(vcs.as_ref(), &from, &unit)?;
        Resume::Fresh
    } else {
        if log.starts_over(&unit)? {
            eprintln!(
                "ns: unit {unit} was in `{RETIRED}`, a state ns no longer has: it starts over from \
                 `build`"
            );
        }
        log.resume(&unit)?
    };
    // What a run that crashed or stopped at a gate left reserved is the unit's only while this run
    // may still merge it.
    let reservations = Reservations::of(&state_dir);
    let reserves = queue && reserve_after_conflict && args.options.merge;
    if !(reserves && matches!(resume, Resume::At(s) if s.merges_later())) {
        reservations.remove(args.unit)?;
    }
    // A unit whose review ran out of rounds waits for a person's decision, and only it takes one.
    let out_of_rounds = matches!(resume, Resume::Stuck(State::Review))
        && matches!(
            log.last_move(&unit)?,
            Some(Move {
                reason: Some(Reason::MaxRounds),
                ..
            })
        );
    // `--decide build` sends a unit back to `build` whatever it stopped for; the other decisions are
    // about a review's findings. A unit before `build` has nothing to build on yet.
    // One that an older `ns` left `done` with its change request open is not finished either.
    let left_open = || -> Result<bool> {
        let workspace = workspace::locate(&root, &unit)?;
        Ok(workspace.path.exists()
            && forge::get()
                .change_request_get(&root, &workspace.branch)?
                .is_some_and(|cr| cr.state == ChangeState::Open))
    };
    let builds_again = args.decide == Some(Decision::Build)
        && (matches!(
            resume,
            Resume::Stuck(State::Build | State::Review | State::Ship)
                | Resume::At(State::Build | State::Review | State::Ship)
                | Resume::WaitingForMerge
        ) || (resume == Resume::Finished && left_open()?));
    if args.decide.is_some() && !out_of_rounds && !builds_again {
        bail!(
            "unit {unit} is not waiting for a decision: `--decide accept` and `--decide close` are \
             for a review that ran out of rounds, and `--decide build` for a unit in `build`, \
             `review` or `ship`, that waits for a merge, or that is `done` with its \
             change request still open; run it without --decide"
        );
    }
    // Where the decision finds the unit. From there it is one for a stuck unit.
    let decided_in = match &resume {
        Resume::Fresh | Resume::Stuck(_) => State::Stuck,
        Resume::At(state) => *state,
        Resume::WaitingForMerge => State::CleanUp,
        Resume::Finished => State::Done,
    };
    let resume = match resume {
        Resume::At(state) if builds_again => Resume::Stuck(state),
        Resume::WaitingForMerge | Resume::Finished if builds_again => Resume::Stuck(State::Ship),
        Resume::Fresh
        | Resume::At(_)
        | Resume::Stuck(_)
        | Resume::WaitingForMerge
        | Resume::Finished => resume,
    };
    let mut ctx = Context {
        ship: ship::Options {
            merge: args.options.merge,
            poll: Duration::from_secs(args.options.ci_poll_seconds),
            timeout: Duration::from_secs(ci_timeout),
            start: Duration::from_secs(args.options.ci_start_seconds),
            queue,
            max_base_moves,
            recheck_locally,
            reserve_after_conflict,
            risk,
        },
        harness_timeout: Duration::from_secs(args.options.harness_timeout_seconds),
        checks_timeout: Duration::from_secs(args.options.checks_timeout_seconds),
        model: args.options.model.clone(),
        until: args.until,
        heartbeat: Duration::from_secs(args.options.heartbeat_seconds),
        ..Context::new(vcs, from, args.unit)
    };
    if args.supervised {
        ctx.harness = harness::supervised(Offers::of(&ctx.vcs.state_dir_find(&root)?), args.until);
    }
    let planned = match resume {
        Resume::Fresh => State::START,
        Resume::At(state) | Resume::Stuck(state) => state,
        Resume::Finished => return finished(ctx, &log, args.from_auto, Finish::Done),
        // The person's merge, once it is there, is graded and cleaned up like `ns`'s own.
        Resume::WaitingForMerge => {
            let workspace::Workspace { path, branch, .. } = workspace::locate(&root, &unit)?;
            match ctx.forge.change_request_get(&root, &branch)? {
                Some(cr) => match cr.state {
                    ChangeState::Merged => {
                        let approvals = FileApprovals::open(ctx.vcs.as_ref(), &root)?;
                        retrospective::merged_note(&log, &approvals, &unit, &cr)?;
                        State::Retrospective
                    }
                    ChangeState::Open => {
                        // A person's approval since the run left it waiting lets `--merge` finish it.
                        let approved =
                            ctx.ship.merge && ship::approval_find(&ctx, &root)?.is_some();
                        // Not while it lacks one of two people's: `ship` could only rebase it, and an
                        // approval already given would not count for the new commit.
                        let two = |hold: &String| two_approvals::is_hold(hold);
                        // Without the queue nothing below refreshes the change request, so it is
                        // counted here also for a merge that nobody has approved yet.
                        let needs_two = (approved || !ctx.ship.queue)
                            && path.exists()
                            && log.holds_last(&unit)?.iter().flatten().any(two);
                        let short = match log.judged(&unit)?.reviewed {
                            Some(commit) if needs_two => {
                                let tip = ctx.vcs.base_fetch(&root)?;
                                let tip = tip.as_deref();
                                ship::approvals_look(&ctx, &root, &path, &cr, &commit, tip)?
                            }
                            Some(_) | None => None,
                        };
                        if approved && short.is_none() {
                            State::Ship
                        } else {
                            let refreshes = !args.from_auto && short.is_none();
                            let finish = Finish::WaitingForMerge {
                                url: cr.url,
                                approvals: short.map(|s| s.waits_say()),
                            };
                            return finished(ctx, &log, !refreshes, finish);
                        }
                    }
                    ChangeState::Closed => State::CleanUp,
                },
                None => State::CleanUp,
            }
        }
    };
    if planned != State::Setup {
        let workspace = workspace::locate(&root, &unit)?;
        if planned != State::CleanUp && !workspace.path.exists() {
            bail!(
                "the workspace of unit {unit} is gone: {}",
                workspace.path.display()
            );
        }
        ctx.workspace = Some(workspace);
    }
    let start = match resume {
        // A merge by a person already decided; otherwise the person's decision comes first, and an
        // open or closed change request on the branch does not take it over.
        Resume::Stuck(stuck_in) if out_of_rounds || args.decide.is_some() => {
            match change_request_find(&ctx, &root)? {
                Some(
                    cr @ ChangeRequest {
                        state: ChangeState::Merged,
                        ..
                    },
                ) => takeover(&ctx, &log, &unit, cr, stuck_in)?
                    .context("a merged change request is always taken over")?,
                Some(ChangeRequest {
                    state: ChangeState::Open | ChangeState::Closed,
                    ..
                })
                | None => {
                    if args.decide == Some(Decision::Build) {
                        remote_check(ctx.vcs.as_ref(), State::Build)?;
                    }
                    if matches!(args.decide, None | Some(Decision::Accept)) {
                        person_edit_refuse(&ctx, &unit, State::Ship)?;
                    }
                    let note = args.note.as_deref();
                    match decided(&ctx, &log, &unit, decided_in, args.decide, note)? {
                        Next::Resume(state) => state,
                        Next::Close => return unit_close(&ctx, &log, &root, &unit),
                    }
                }
            }
        }
        // `ns runner start` never resumes a stuck unit, so it never takes one over either. A unit stuck in
        // `setup` has no workspace, and one stuck in `clean_up` is past the change request. In
        // `ship` the change request is `ns`'s own while it is open, so only a merge or a close by a
        // person moves the unit.
        Resume::Stuck(stuck_in @ (State::Build | State::Review | State::Ship))
            if !args.from_auto =>
        {
            let found = match change_request_find(&ctx, &root)? {
                Some(cr) => takeover(&ctx, &log, &unit, cr, stuck_in)?,
                None => None,
            };
            if found.is_none() {
                remote_check(ctx.vcs.as_ref(), stuck_in)?;
                person_edit_refuse(&ctx, &unit, stuck_in)?;
            } else if uncommitted_edit(&ctx, &unit, State::Ship)? {
                eprintln!(
                    "ns: the change request is taken over as it is, without what is not committed in \
                     the workspace of unit {unit}"
                );
            }
            match (found, stuck_in) {
                (Some(state), _) => state,
                (None, State::Review) => stuck_check_resume(&ctx, &log, &unit, stuck_in)?,
                (None, _) => planned,
            }
        }
        Resume::Stuck(stuck_in @ State::Review) => {
            remote_check(ctx.vcs.as_ref(), stuck_in)?;
            person_edit_refuse(&ctx, &unit, stuck_in)?;
            stuck_check_resume(&ctx, &log, &unit, stuck_in)?
        }
        // Looked at above, before its area was taken.
        Resume::Fresh => planned,
        Resume::At(_)
        | Resume::Finished
        | Resume::WaitingForMerge
        | Resume::Stuck(
            State::Setup
            | State::Build
            | State::Ship
            | State::Retrospective
            | State::CleanUp
            | State::Done
            | State::Stuck,
        ) => {
            remote_check(ctx.vcs.as_ref(), planned)?;
            // At a gate `ns` left nothing behind, and `review` itself judges what is there.
            if !log.is_waiting(&unit)? {
                person_edit_refuse(&ctx, &unit, planned)?;
            }
            planned
        }
    };
    // What the unit was labeled before, to give back when a usage limit or the runner stops the run.
    let label_before = ctx
        .forge
        .unit_get(&root, args.unit)?
        .labels
        .into_iter()
        .find(|l| l.starts_with(auto::STATE_PREFIX));
    status::unit_status_set(ctx.forge.as_ref(), &root, args.unit, status::IN_PROGRESS)?;
    // The assignee is for people to read; a unit does not depend on it.
    if let Err(e) = ctx.forge.unit_assignee_add(&root, args.unit) {
        eprintln!("ns: cannot assign the unit: {e:#}");
    }
    let halted = std::cell::RefCell::new(None);
    let stopped = std::cell::Cell::new(None);
    // The state a run last started, which a halt leaves the unit in.
    let running = std::cell::Cell::new(None);
    // Whether the first state is one a unit resumes in, which `build` meets a moved base only as.
    let mut resuming = resume != Resume::Fresh;
    let phase = |state, _attempt| {
        running.set(Some(state));
        // A stop wins over whatever the state made of its killed session, and the state it
        // stopped is where the unit resumes.
        let stop = |by| {
            stopped.set(Some((state, by)));
            Outcome::Stop.into()
        };
        if let Some(by) = os::stop_requested() {
            return stop(by);
        }
        let rebased = if rebase_on_resume && (resuming || state != State::Build) {
            states::rebase::before(&ctx, state)
        } else {
            Ok(None)
        };
        // One that went wrong, or was stopped, is still due when the state runs again.
        resuming &= rebased.is_err();
        let ran = match rebased {
            Ok(Some(back)) => Ok(back),
            Ok(None) => states::run(&mut ctx, state),
            Err(e) => Err(e),
        };
        if let Some(by) = os::stop_requested() {
            return stop(by);
        }
        match ran {
            Ok(done) => done,
            // No session could run, which is not the state going wrong: the run stops and the state
            // is not counted.
            // Nor is a spec or a plan that changed and waits for a person.
            Err(e)
                if harness::halt_of(&e).is_some()
                    || harness::unclaimed_of(&e).is_some()
                    || waits_of(&e).is_some() =>
            {
                *halted.borrow_mut() = Some(e);
                Outcome::Halt.into()
            }
            Err(e) => {
                let error = format!("{e:#}");
                eprintln!("ns: {state} went wrong: {error}");
                states::Done {
                    outcome: Outcome::Redo,
                    facts: states::Facts {
                        error: Some(error),
                        ..Default::default()
                    },
                }
            }
        }
    };
    let harness = harness::get();
    let dir = workspace::locate(&root, &unit)?.path;
    // Whether the workspace holds changes from before this run that no build has taken in, which
    // must not be kept as what the run left.
    let found_changed =
        std::cell::Cell::new(left::person_edit(vcs::get().as_ref(), &dir, &unit, start)?.is_some());
    let mut sink = |mut event: Value| -> Result<()> {
        if let Some(place) = event["from"]
            .as_str()
            .and_then(State::parse)
            .and_then(session_place)
        {
            let model = manifest::model_read(&root, place, args.options.model.as_deref())?;
            event["effort"] =
                manifest::effort_read(&root, place, None, &*harness, model.as_deref())?.into();
            event["model"] = model.into();
        }
        if event["from"] == State::Build.to_string() {
            found_changed.set(false);
        }
        if event["to"] == State::Stuck.to_string() && !found_changed.get() {
            if let Some(stuck_in) = event["from"].as_str().and_then(State::parse) {
                left::keep(vcs::get().as_ref(), &dir, &unit, stuck_in);
            }
        }
        println!("{}", runlog::event_printed(&event));
        log.append(&event)
    };
    // The person's merge was the decision a gate waits for, so the rest of the unit runs on.
    let gates = match resume {
        Resume::WaitingForMerge => Gates::Auto,
        Resume::Fresh | Resume::At(_) | Resume::Stuck(_) | Resume::Finished => args.gates,
    };
    let log_start = log.end()?;
    left::forget(&dir, &unit)?;
    let ended = walk(&unit, start, gates, max_attempts, phase, &mut sink);
    // Stuck, stopped or left to a person, the unit does not merge next. At a gate it still may.
    if !matches!(ended, Ok(state) if state.merges_later()) {
        if let Err(e) = reservations.remove(args.unit) {
            eprintln!("ns: {e:#}");
        }
    }
    let told = Told {
        ctx: &ctx,
        log: &log,
        root: &root,
        settings: notify.as_ref(),
    };
    // It resumes in this state, and nothing is logged that says it is not stuck there any more.
    let ended_early = match &*halted.borrow() {
        Some(_) => running.get(),
        None => stopped.get().map(|(state, _)| state),
    };
    if let Some(state) = ended_early.filter(|_| !found_changed.get()) {
        left::keep(ctx.vcs.as_ref(), &dir, &unit, state);
    }
    if let Some((state, by)) = stopped.get() {
        // Nothing was logged for the state that was stopped, so a run resumes in it. A person who
        // stopped the unit is waited for, and it is not stuck; a unit the runner stopped is left
        // as it was, for the next night.
        let set = match (by, &label_before) {
            (os::Stop::ByRequest, _) => status::unit_status_set(
                ctx.forge.as_ref(),
                &root,
                args.unit,
                status::WAITING_FOR_HUMAN,
            ),
            (os::Stop::RunnerStop, Some(label)) => {
                status::unit_status_set(ctx.forge.as_ref(), &root, args.unit, label)
            }
            (os::Stop::RunnerStop, None) => {
                status::unit_status_clear(ctx.forge.as_ref(), &root, args.unit)
            }
        };
        if let Err(e) = set {
            eprintln!("ns: cannot set the status of unit {unit}: {e:#}");
        }
        let event = json!({ "unit": unit, "stopped": by.name(), "state": state.to_string() });
        println!("{}", runlog::event_printed(&event));
        if let Err(l) = log.append(&event) {
            eprintln!("ns: cannot log an event: {l:#}");
        }
        told.tell(Notice::Stopped, &state.to_string(), by.name());
        let how = match by {
            os::Stop::ByRequest => format!("by request in {state}; `ns unit run {unit}` resumes it there"),
            os::Stop::RunnerStop => format!(
                "with the runner in {state} and left as it was; the next `ns runner start` resumes it there"
            ),
        };
        return Err(anyhow::Error::new(os::Stopped(by))
            .context(format!("stopped: unit {unit} was stopped {how}")));
    }
    if let Some(e) = halted.into_inner() {
        let left = running.get().map_or_else(String::new, |s| s.to_string());
        if let Some(waits) = waits_of(&e) {
            let forge = ctx.forge.as_ref();
            if let Err(s) =
                status::unit_status_set(forge, &root, args.unit, status::WAITING_FOR_HUMAN)
            {
                eprintln!("ns: cannot set the status of unit {unit}: {s:#}");
            }
            waits_say(&log, args.unit, waits)?;
            told.tell(Notice::WaitingForHuman, &left, "approval");
            return Err(e.context(format!(
                "unit {unit} stopped in {left}, and `ns unit run {unit}` resumes it there once it is approved"
            )));
        }
        // Nothing was logged for the state that was halted, so a run resumes where this began.
        let restored = match &label_before {
            Some(label) => status::unit_status_set(ctx.forge.as_ref(), &root, args.unit, label),
            None => status::unit_status_clear(ctx.forge.as_ref(), &root, args.unit),
        };
        if let Err(r) = restored {
            eprintln!("ns: cannot give unit {unit} its status back: {r:#}");
        }
        let (event, again) = match (harness::unclaimed_of(&e), harness::halt_of(&e)) {
            (Some(unclaimed), _) => (
                json!({ "unit": unit, "stopped": "until", "offer": unclaimed.offer }),
                "the next `ns runner start` offers it again",
            ),
            (None, Some(halt)) => (
                json!({ "unit": unit, "stopped": halt.name, "reason": halt.reason }),
                halt.again,
            ),
            // Nothing else is kept as what halted the run.
            (None, None) => return Err(e),
        };
        println!("{}", runlog::event_printed(&event));
        // The stop is what the caller must hear, so a log that cannot be written is only said.
        if let Err(l) = log.append(&event) {
            eprintln!("ns: cannot log an event: {l:#}");
        }
        let why = event["stopped"].as_str().unwrap_or_default();
        told.tell(Notice::Stopped, &left, why);
        return Err(e.context(format!("stopped: unit {unit} is left as it was; {again}")));
    }
    if ended.is_err() {
        if let Err(e) = stuck_comment_add(&ctx, &log, &root, &unit) {
            eprintln!("ns: {e:#}");
        }
    }
    let status = if matches!(ended, Ok(State::Done)) {
        finished_status_set(&told, &unit)
    } else {
        // Stuck, or gone wrong, is a unit a person looks at first; waiting at a gate is only
        // waiting for a person to go on.
        let label = if ended.is_err() {
            status::STUCK
        } else {
            status::WAITING_FOR_HUMAN
        };
        let set = status::unit_status_set(ctx.forge.as_ref(), &root, args.unit, label);
        match &ended {
            Err(_) => {
                let reason = log
                    .last_move(&unit)
                    .ok()
                    .flatten()
                    .and_then(|m| m.reason)
                    .map_or("", Reason::name);
                told.tell(Notice::Stuck, "stuck", reason);
            }
            Ok(state) => {
                let why = match log.resume(&unit)? {
                    Resume::WaitingForMerge => WAITING_MERGE,
                    Resume::Fresh | Resume::At(_) | Resume::Stuck(_) | Resume::Finished => "gate",
                };
                // Before the move to the person, which a supervisor listening for both reads
                // second, with the reason `ship` gave for not merging.
                for held in not_merged_since(&log, &unit, log_start) {
                    told.tell(Notice::NotMerged, &state.to_string(), &held);
                }
                told.tell(Notice::WaitingForHuman, &state.to_string(), why);
            }
        }
        set
    };
    match (ended, status) {
        (Err(e), Err(s)) => {
            eprintln!("ns: cannot set the status of unit {unit}: {s:#}");
            Err(e)
        }
        (Err(e), Ok(())) => Err(e),
        (Ok(_), status) => status,
    }
}

/// Waits for a place for `unit`, printing and logging each reason it waits. A stop asked of the unit
/// meanwhile ends the wait with nothing of the unit changed.
fn place_wait(places: &Places, log: &RunLog, unit: u64) -> Result<UnitLock> {
    let mut say = |wait: &places::Wait| -> Result<()> {
        let mut event = wait.event();
        event["unit"] = unit.to_string().into();
        println!("{}", runlog::event_printed(&event));
        eprintln!("ns: unit {unit} waits: {}", wait.describe());
        log.append(&event)
    };
    places
        .place_wait(os::get().as_ref(), unit, &mut say)
        .map_err(|e| {
            if os::stopped_of(&e).is_some() {
                e.context(format!(
                    "stopped: unit {unit} was stopped by request while it waited to start, and is \
                     left as it was"
                ))
            } else {
                e
            }
        })
}

/// Where the sessions of `state` take their model and effort from, for a state that starts any.
fn session_place(state: State) -> Option<Place> {
    match state {
        State::Build => Some(Place::Build),
        State::Review => Some(Place::Review),
        _ => None,
    }
}

/// Stops a unit that open units block, after printing them as one JSON line and logging it. The
/// blockers are those the forge names and those its `Blocked by:` line names.
fn blockers_check(forge: &dyn forge::Forge, log: &RunLog, root: &Path, unit: u64) -> Result<()> {
    let open = forge.unit_list(root)?;
    let Some(this) = open.iter().find(|u| u.number == unit) else {
        return Ok(());
    };
    let native = HashMap::from([(unit, forge::blockers_get(forge, root, unit))]);
    let blockers = auto::blockers_of(this, &open, &native);
    if blockers.is_empty() {
        return Ok(());
    }
    let event = json!({ "unit": unit.to_string(), "blocked_by": blockers });
    println!("{}", runlog::event_printed(&event));
    log.append(&event)?;
    bail!("unit {unit} is blocked; run it anyway with --ignore-blockers")
}

/// Whether a run of `unit` has started. Only the run log says so: `ns workspace new` makes a
/// workspace too.
pub(super) fn unit_begun(log: &RunLog, unit: u64) -> Result<Begun> {
    Ok(match log.last_move(&unit.to_string())? {
        Some(_) => Begun::Yes,
        None => Begun::No,
    })
}

/// Stops a unit that waits for a person to approve its spec or its plan before anything of it
/// changes, after printing that as one JSON line and logging it.
fn approval_check(forge: &dyn forge::Forge, log: &RunLog, root: &Path, unit: u64) -> Result<()> {
    let described = forge.unit_get(root, unit)?;
    let comments = forge.unit_comments_list(root, unit)?;
    match record_approval::waits_find(&described, &comments, Begun::No) {
        None => Ok(()),
        Some(waits) => {
            waits_say(log, unit, &waits)?;
            Err(waits.into())
        }
    }
}

/// Prints and logs that `unit` waits for an approval.
fn waits_say(log: &RunLog, unit: u64, waits: &Waits) -> Result<()> {
    let event = json!({
        "unit": unit.to_string(), "waits_for_approval": waits.why, "next": waits.next,
    });
    println!("{}", runlog::event_printed(&event));
    log.append(&event)
}

/// Takes the areas of a unit that is about to start, or stops it when other units have taken them,
/// after printing which as one JSON line and logging it.
fn areas_take(
    areas: &Areas,
    forge: &dyn forge::Forge,
    log: &RunLog,
    root: &Path,
    unit: u64,
    sharing: Sharing,
) -> Result<()> {
    // `ns runner start` took them with the unit's place.
    if !areas.due(unit)? {
        return Ok(());
    }
    let waits = areas.take(&forge.unit_list(root)?, unit, sharing)?;
    if waits.is_empty() {
        return Ok(());
    }
    let event = json!({
        "unit": unit.to_string(),
        "waits_for_areas": areas::waits_json(&waits),
    });
    println!("{}", runlog::event_printed(&event));
    log.append(&event)?;
    bail!(
        "unit {unit} waits for {}; a unit keeps its areas until its change merges or it is closed. \
         Run it anyway with --same-area",
        areas::waits_describe(&waits)
    )
}

/// Tells the forge what a person needs to go on with a stuck unit: what its review could not
/// prove, or the findings its review left open after its last round. Nothing for any other reason.
fn stuck_comment_add(ctx: &Context, log: &RunLog, root: &Path, unit: &str) -> Result<()> {
    let reason = match log.last_move(unit)? {
        Some(Move {
            to: State::Stuck,
            reason: Some(reason),
            ..
        }) => reason,
        _ => return Ok(()),
    };
    let (note, what): (fn(&Path, &str) -> Result<String>, _) = match reason {
        Reason::Inconclusive => (
            states::unproven_note,
            "cannot say what review left unproven",
        ),
        Reason::MaxRounds => (
            review::open_findings_note,
            "cannot list the findings review left open",
        ),
        Reason::Failed
        | Reason::WentWrong
        | Reason::BaseMoved
        | Reason::Unreviewed
        | Reason::ChecksInfra
        | Reason::WaitingForHuman => return Ok(()),
    };
    let dir = &ctx
        .workspace
        .as_ref()
        .context("a stuck unit has no workspace")?
        .path;
    note(dir, unit)
        .and_then(|note| forge::unit_comment_post(ctx.forge.as_ref(), root, ctx.unit, &note))
        .context(what)
}

/// What a unit whose review ran out of rounds does next, as a person decided.
enum Next {
    /// It picks up at this state.
    Resume(State),
    /// It is closed, and nothing runs.
    Close,
}

/// Where a unit whose review ran out of rounds picks up, as the person `decision` says: `ship`
/// for `accept`, `build` for `build`, which is told `note` before the open findings, and
/// [`Next::Close`] for `close`, which the caller does. With no decision it is an error, and
/// nothing runs. The move, which is `from` where the unit is, is printed and logged with the decision.
fn decided(
    ctx: &Context,
    log: &RunLog,
    unit: &str,
    from: State,
    decision: Option<Decision>,
    note: Option<&str>,
) -> Result<Next> {
    let dir = &ctx
        .workspace
        .as_ref()
        .context("a stuck unit has no workspace")?
        .path;
    let (to, decision) = match decision {
        None => bail!(
            "unit {unit} is stuck: its review still found the work wanting after `[review] \
             max_rounds` rounds, and its open findings are in a comment on the unit. Decide with \
             `ns unit run {unit} --decide accept`, `--decide build --note \"<what to do>\"` or \
             `--decide close`"
        ),
        Some(Decision::Close) => return Ok(Next::Close),
        Some(Decision::Accept) => {
            if log.judged(unit)?.proven.is_none() {
                bail!(
                    "unit {unit} cannot be accepted: its last review did not prove every \
                     requirement. Decide with `ns unit run {unit} --decide build --note \"<what to \
                     do>\"` or `--decide close`, or merge the change yourself"
                );
            }
            (State::Ship, Decision::Accept)
        }
        Some(Decision::Build) => {
            let note = note.context("--decide build needs --note")?;
            // A unit stuck before any check has no evidence, and the note is all build is told.
            // `build` is shown only evidence that ends in FAIL, so whatever verdict the stuck
            // check ended with gives way to one.
            let findings = artifact::read(dir, unit, "evidence.md").unwrap_or_default();
            let findings: Vec<&str> = findings
                .lines()
                .filter(|l| !verdict::is_verdict_line(l))
                .collect();
            artifact::write(
                dir,
                unit,
                "evidence.md",
                &format!(
                    "# What a person decided about these findings\n\n{note}\n\n{}\n\n{}\n",
                    findings.join("\n").trim_end(),
                    Verdict::Fail.line()
                ),
            )?;
            (State::Build, Decision::Build)
        }
    };
    let mut event = json!({
        "unit": unit,
        "from": from.to_string(),
        "to": to.to_string(),
        "decided": decision.name(),
    });
    if let Some(note) = note {
        event["note"] = note.into();
    }
    println!("{}", runlog::event_printed(&event));
    log.append(&event)?;
    Ok(Next::Resume(to))
}

/// Closes a unit a person decided not to go on with after its review ran out of rounds, and takes
/// its status away. Its workspace and branch stay. The decision is printed and logged, and what came
/// of the findings of its reviews is kept, for the unit is done.
fn unit_close(ctx: &Context, log: &RunLog, root: &Path, unit: &str) -> Result<()> {
    ctx.forge.unit_close(root, ctx.unit)?;
    status::unit_status_clear(ctx.forge.as_ref(), root, ctx.unit)?;
    let event = json!({ "unit": unit, "decided": Decision::Close.name() });
    println!("{}", runlog::event_printed(&event));
    log.append(&event)?;
    if let Some(workspace) = &ctx.workspace {
        finding_outcomes::last_keep(ctx.vcs.as_ref(), root, unit, &workspace.path);
    }
    Ok(())
}

/// The change request of the stuck unit's branch, if the forge has one.
fn change_request_find(ctx: &Context, root: &Path) -> Result<Option<ChangeRequest>> {
    let workspace = ctx
        .workspace
        .as_ref()
        .context("a stuck unit has no workspace")?;
    ctx.forge.change_request_get(root, &workspace.branch)
}

/// Whether `cr` is the change request `ship` opened for the unit, which `ship.md` records. One a
/// person opened by hand has no `ship.md`. The workspace's head need not descend from `cr`'s: the
/// build a conflict sends the unit back to rebases the branch, and `ship` pushes it with a lease
/// that fails when anyone else pushed to the branch.
fn shipped_by_ns(ctx: &Context, unit: &str, cr: &ChangeRequest) -> Result<bool> {
    let workspace = ctx
        .workspace
        .as_ref()
        .context("a stuck unit has no workspace")?;
    Ok(artifact::read(&workspace.path, unit, "ship.md").is_ok_and(|url| url.trim() == cr.url))
}

/// Where a stuck unit goes when a person opened its change request `cr` by hand: `ship` for an open
/// one, so `ns` waits for it and merges it as for a unit it shipped itself, `retrospective` for one
/// that has merged. A closed one is an error, so that the unit goes on where it is stuck once it is
/// reopened, unless it is from before the unit started over. `None` when the unit resumes where it is stuck: in `ship` with an open change
/// request, or with a workspace that has moved on from one taken over before. Any other open or merged
/// one must be at the commit the workspace holds, or `ns` stops before it changes anything. The
/// take-over is printed and logged with the change request's number.
fn takeover(
    ctx: &Context,
    log: &RunLog,
    unit: &str,
    cr: ChangeRequest,
    stuck_in: State,
) -> Result<Option<State>> {
    let workspace = ctx
        .workspace
        .as_ref()
        .context("a stuck unit has no workspace")?;
    // A unit stuck in `ship` with its own open change request resumes as it always did.
    if cr.state == ChangeState::Open && stuck_in == State::Ship {
        return Ok(None);
    }
    // The commit there is one `ns` told a person to put the branch back at, which is no word for it. When
    // that was where the unit starts, the forge may have closed the change request for being empty.
    if log.put_back(unit, &cr.head)? {
        let empty = || {
            let base = match ctx.vcs.base_fetch(&ctx.vcs.root_find(&ctx.from)?)? {
                Some(tip) => tip,
                None => ctx.vcs.workspace_base_find(&workspace.path)?,
            };
            ctx.vcs.commit_contains(&workspace.path, &base, &cr.head)
        };
        let ours = match cr.state {
            ChangeState::Open => true,
            ChangeState::Closed => empty()?,
            ChangeState::Merged => false,
        };
        if ours {
            if cr.state == ChangeState::Open && !shipped_by_ns(ctx, unit, &cr)? {
                eprintln!(
                    "ns: the change request {} is not taken over, for ns said to put its branch back at \
                     {}: the unit goes on where it stopped. To skip `review`, merge it \
                     yourself",
                    cr.url, cr.head
                );
            }
            return Ok(None);
        }
    }
    // `ns`'s own change request is behind the workspace by the commits a conflict build made, which
    // `ship` pushes; it is no take-over.
    if cr.state == ChangeState::Open && shipped_by_ns(ctx, unit, &cr)? {
        return Ok(None);
    }
    let head = ctx.vcs.workspace_head_find(&workspace.path)?;
    let (state, todo) = match cr.state {
        ChangeState::Open => (
            State::Ship,
            "Put both at the commit you want, by a push to the change request or by moving the \
             workspace's branch, and run the unit again. ns then takes the change request over and \
             ships that commit without `review`",
        ),
        ChangeState::Merged => (
            State::Retrospective,
            "Keep what the workspace holds and the merge does not on another branch, move the \
             workspace's branch to the change request's commit, and run the unit again",
        ),
        ChangeState::Closed if head == cr.head || shipped_by_ns(ctx, unit, &cr)? => {
            bail!(clean_up::closed_say(unit, &cr.url))
        }
        // From before the unit started over: `ship` opens another.
        ChangeState::Closed => return Ok(None),
    };
    // A merged change request can be an older one that reused the branch name, and `clean_up`
    // would throw away the workspace's newer work.
    if head != cr.head {
        // Taken over before, and nobody pushed since: what the workspace holds beyond the change
        // request is judged where the unit is stuck, and `ship` pushes only what passed.
        if cr.state == ChangeState::Open && log.took_over_at(unit, cr.number, &cr.head)? {
            return Ok(None);
        }
        bail!(
            "the workspace of unit {unit} is at {head}, which is not the head of the change \
             request {}, at {}; nothing was changed. {todo}",
            cr.url,
            cr.head
        );
    }
    if cr.state == ChangeState::Open {
        let dir = &workspace.path;
        let base = match ctx.vcs.base_fetch(&ctx.vcs.root_find(&ctx.from)?)? {
            Some(tip) => ctx.vcs.fork_find(dir, &cr.head, &tip)?,
            None => ctx.vcs.workspace_base_find(dir)?,
        };
        // Before the take-over, so that a run stopped in between leaves none without its base.
        log.taken_over_append(unit, &cr.head, &base)?;
    }
    let mut event = json!({ "unit": unit, "took_over": cr.number, "commit": cr.head });
    if let Some(merged_at) = cr.merged_at {
        event["merged_at"] = merged_at.into();
    }
    println!("{}", runlog::event_printed(&event));
    log.append(&event)?;
    Ok(Some(state))
}

/// Whether a unit about to go on in `state` would do so without what is not committed in its
/// workspace.
fn uncommitted_edit(ctx: &Context, unit: &str, state: State) -> Result<bool> {
    let Some(workspace) = &ctx.workspace else {
        return Ok(false);
    };
    let edit = left::person_edit(ctx.vcs.as_ref(), &workspace.path, unit, state)?;
    Ok(edit == Some(left::Edit::Uncommitted))
}

/// Stops such a unit before anything of it changes.
fn person_edit_refuse(ctx: &Context, unit: &str, state: State) -> Result<()> {
    if uncommitted_edit(ctx, unit, state)? {
        bail!(
            "the workspace of unit {unit} holds changes that are not committed, made since its last \
             run or left by one that was killed, and {state} would go on without them. Nothing was \
             run. Have them built on and reviewed with `{}`, or remove them and run the unit again",
            left::build_command(unit)
        );
    }
    Ok(())
}

/// Where a unit stuck in the check `stuck_in` picks up. A workspace exactly as the last build left
/// it holds nothing the failed check could judge differently, so the unit goes back to `build`,
/// which is told the failing findings. Otherwise the check itself changed it, and runs again.
/// The move is printed and logged like any other.
fn stuck_check_resume(ctx: &Context, log: &RunLog, unit: &str, stuck_in: State) -> Result<State> {
    let dir = &ctx
        .workspace
        .as_ref()
        .context("a stuck unit has no workspace")?
        .path;
    // Nothing was wrong with the build, so the build has nothing to change.
    if let Some(Move {
        reason: Some(Reason::Inconclusive),
        at,
        ..
    }) = log.last_move(unit)?
    {
        comments_since_note(ctx, log, dir, unit, at)?;
        return Ok(stuck_in);
    }
    let snapshot = ctx.vcs.workspace_snapshot(dir)?;
    match artifact::read(dir, unit, BUILT_SNAPSHOT) {
        Ok(built) if built == snapshot => {
            let event = json!({
                "unit": unit,
                "from": State::Stuck.to_string(),
                "to": State::Build.to_string(),
                "reason": format!("nothing changed since {stuck_in} failed"),
            });
            println!("{}", runlog::event_printed(&event));
            log.append(&event)?;
            Ok(State::Build)
        }
        _ => Ok(stuck_in),
    }
}

/// Notes, printed and in the run log, how many comments from the team, not posted by `ns`, a unit
/// stuck unproven got, or had edited, after `stuck_at`, so a person can tell the review is shown their answer.
/// Nothing is noted when there are none, or when the time it got stuck is not known. A forge that
/// cannot give the comments is noted on stderr, and the unit goes on.
fn comments_since_note(
    ctx: &Context,
    log: &RunLog,
    dir: &Path,
    unit: &str,
    stuck_at: Option<u64>,
) -> Result<()> {
    let Some(stuck_at) = stuck_at.and_then(|t| i64::try_from(t).ok()) else {
        return Ok(());
    };
    let newer = forge::unit_comments_get(ctx.forge.as_ref(), dir, ctx.unit)
        .iter()
        .filter(|c| c.from_team && c.changed_at > stuck_at)
        // `ns` changes a record only when a person has it do so, so a changed one is an answer.
        .filter(|c| !c.by_ns() || record::is_record(c))
        .count();
    if newer > 0 {
        let event = json!({ "unit": unit, "comments_since_stuck": newer });
        println!("{}", runlog::event_printed(&event));
        log.append(&event)?;
    }
    Ok(())
}

/// Where a unit whose run has ended is.
enum Finish {
    /// It reached `done`.
    Done,
    /// Its change request, at `url`, is open and waits for a person to merge it, and for `approvals`
    /// when two people must approve it.
    WaitingForMerge {
        url: String,
        approvals: Option<String>,
    },
}

impl Finish {
    /// The state the unit's last move went to.
    fn state(&self) -> State {
        match self {
            Finish::Done => State::Done,
            Finish::WaitingForMerge { .. } => State::CleanUp,
        }
    }

    /// The line that says where the unit is.
    fn line(&self, unit: &str) -> Value {
        match self {
            Finish::Done => json!({ "unit": unit, "state": State::Done.to_string() }),
            Finish::WaitingForMerge { url, approvals } => {
                let mut line =
                    json!({ "unit": unit, "waiting": WAITING_MERGE, "change_request": url });
                if let Some(approvals) = approvals {
                    line["approvals"] = approvals.as_str().into();
                }
                line
            }
        }
    }
}

/// Looks again at a unit whose run has ended, `finish` says where, and prints it as one JSON line.
/// A change request that is still open and behind its base branch is refreshed first, unless
/// it is left `as_it_is`, as when `ns runner start` asked or it lacks one of two people's approvals:
/// the line then says whether it was current, refreshed, or sent back to `build`. For a unit that is done, one that has merged since is graded, unless it has grades,
/// then cleaned up, and the unit's status goes with it. A change request still open changes
/// nothing else.
fn finished(mut ctx: Context, log: &RunLog, as_it_is: bool, finish: Finish) -> Result<()> {
    let root = ctx.vcs.root_find(&ctx.from)?;
    let unit = ctx.unit.to_string();
    let mut line = finish.line(&unit);
    if ctx.ship.queue && !as_it_is {
        if let Some(refresh) = open_refresh(&mut ctx, log, &root, &unit)? {
            match refresh {
                Refresh::Current => line["refresh"] = "current".into(),
                Refresh::Refreshed => line["refresh"] = "refreshed".into(),
                Refresh::Rechecked => line["refresh"] = "rechecked".into(),
                Refresh::Failed => return sent_back(&ctx, log, &unit, finish.state(), None),
                Refresh::Conflicted(conflicts) => {
                    return sent_back(&ctx, log, &unit, finish.state(), Some(conflicts))
                }
                Refresh::Unreviewed | Refresh::Unjudgeable => {
                    // The next run of `ship` stops for a person if what is wrong is still there.
                    let to = if refresh == Refresh::Unjudgeable {
                        State::Ship
                    } else {
                        State::Review
                    };
                    let event = json!({
                        "unit": unit,
                        "from": finish.state().to_string(),
                        "to": to.to_string(),
                        "reason": Reason::Unreviewed.name(),
                    });
                    println!("{}", runlog::event_printed(&event));
                    return log.append(&event);
                }
            }
        }
    }
    println!("{}", runlog::event_printed(&line));
    log.append(&line)?;
    match finish {
        Finish::WaitingForMerge { .. } => return Ok(()),
        Finish::Done => {}
    }
    // A change request a person merged after `ship` left it is graded before its workspace goes.
    retrospective::merged_grade(&mut ctx)?;
    match clean_up::merged_clean_up(&mut ctx)? {
        CleanUp::Removed => status::unit_status_clear(ctx.forge.as_ref(), &root, ctx.unit),
        CleanUp::Open => Ok(()),
        CleanUp::Kept(why) => bail!("the workspace was kept: {why}"),
    }
}

/// Brings the change request of a finished unit up to date with the base branch when it is open
/// and behind. `None` when it is not open.
fn open_refresh(
    ctx: &mut Context,
    log: &RunLog,
    root: &Path,
    unit: &str,
) -> Result<Option<Refresh>> {
    let wanted = workspace::locate(root, unit)?;
    let cr = match ctx.forge.change_request_get(root, &wanted.branch)? {
        Some(cr) if cr.state == ChangeState::Open => cr,
        _ => return Ok(None),
    };
    if !wanted.path.exists() {
        bail!(
            "the workspace of unit {unit} is gone: {}",
            wanted.path.display()
        );
    }
    let dir = wanted.path.clone();
    ctx.workspace = Some(wanted);
    let refresh = match ship::base_behind(ctx.vcs.as_ref(), log, root, &dir, unit)? {
        // A refresh that did not see the checks pass left the branch current.
        None => ship::open_recheck(ctx, cr.number)?,
        Some(tip) => {
            let refresh = ship::open_refresh(ctx, &tip)?;
            if refresh == Refresh::Refreshed {
                log.base_tested_append(unit, &tip)?;
            }
            refresh
        }
    };
    // The base branch may have moved, and with it what holds the change.
    if matches!(
        refresh,
        Refresh::Current | Refresh::Refreshed | Refresh::Rechecked
    ) {
        // What was pushed, unless an older `ns` pushed it and logged no commit.
        let commit = match log.judged(unit)?.reviewed {
            Some(commit) => commit,
            None => ctx.vcs.workspace_head_find(&dir)?,
        };
        let tip = ctx.vcs.base_fetch(root)?;
        ship::approvals_look(ctx, root, &dir, &cr, &commit, tip.as_deref())?;
        ship::holds_note(ctx, root, &dir, &commit, None, tip)?;
    }
    Ok(Some(refresh))
}

/// Moves a finished unit back to `build` from `from`, the state it ended in, because refreshing its
/// change request failed, and prints the move with the evidence and any files the rebase
/// conflicted in, so a person sees why before merging.
fn sent_back(
    ctx: &Context,
    log: &RunLog,
    unit: &str,
    from: State,
    conflicts: Option<Vec<vcs::Conflict>>,
) -> Result<()> {
    let dir = &ctx
        .workspace
        .as_ref()
        .context("a refresh ran before there was a workspace")?
        .path;
    let mut event = json!({
        "unit": unit,
        "from": from.to_string(),
        "to": State::Build.to_string(),
        "reason": "failed",
        "evidence": artifact::read(dir, unit, "evidence.md")?,
    });
    states::Facts {
        conflicts,
        ..states::Facts::default()
    }
    .onto(&mut event);
    log.append(&event)?;
    println!("{}", runlog::event_printed(&event));
    Ok(())
}

/// What `ns unit run` needs to tell a person about the unit it runs.
struct Told<'a> {
    ctx: &'a Context,
    log: &'a RunLog,
    root: &'a Path,
    settings: Option<&'a Settings>,
}

impl Told<'_> {
    /// Logs `mv` and runs the notify command for it, with what `notify::unit_find` says of the unit.
    fn tell(&self, mv: Notice, state: &str, reason: &str) {
        let ctx = self.ctx;
        let found = notify::unit_find(ctx.forge.as_ref(), self.root, ctx.unit);
        let facts = Facts::Unit {
            unit: ctx.unit,
            title: &found.title,
            state,
            reason,
            url: &found.url,
        };
        notify::notify(ctx.os.as_ref(), self.log, self.settings, mv, &facts);
    }
}

/// Sets the status of a unit whose states are all done: none when its change request merged,
/// otherwise it is ready to merge and waits for a person. Tells the person either way.
fn finished_status_set(told: &Told, unit: &str) -> Result<()> {
    let ctx = told.ctx;
    let branch = workspace::locate(told.root, unit)?.branch;
    let merged = matches!(
        ctx.forge.change_request_get(told.root, &branch)?,
        Some(cr) if cr.state == ChangeState::Merged
    );
    let set = if merged {
        status::unit_status_clear(ctx.forge.as_ref(), told.root, ctx.unit)
    } else {
        status::unit_status_set(
            ctx.forge.as_ref(),
            told.root,
            ctx.unit,
            status::WAITING_FOR_HUMAN,
        )
    };
    if merged {
        let left = after_merge::note(told.log, unit).unwrap_or_else(|e| {
            eprintln!("ns: cannot read what is left to check of unit {unit}: {e:#}");
            String::new()
        });
        told.tell(Notice::Merged, "done", &left);
    } else {
        told.tell(Notice::WaitingForHuman, "done", "merge");
    }
    set
}

/// Why `ship` did not merge the change request of `unit`, for each time it said so in the run log
/// from the offset `start` on.
fn not_merged_since(log: &RunLog, unit: &str, start: u64) -> Vec<String> {
    log.events_from(start)
        .map(|(events, _)| events)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e["unit"] == unit)
        .filter_map(|e| Some(e.get("not_merged")?.as_str()?.to_string()))
        .collect()
}

/// What a unit waits for when `ship` left its change request for a person to merge, as the
/// `waiting` event says it.
const WAITING_MERGE: &str = "merge";

/// Moves the unit from `start` to `done`, or to `stuck` when a state would spend more than
/// `max_attempts` attempts in all. A rebase conflict gives back the attempts of `build`,
/// `review` and `ship`, so it spends none. A review that failed on its findings is not counted either:
/// it sends the unit to `build` with the count of `build` and `review` started again, for
/// `[review] max_rounds` limits it. One in which a requirement failed is. A branch `ship` finds at a
/// commit that has not passed goes back to `review` up to `max_attempts` times. With `Gates::Stop` it also stops, ready to go on, before
/// every state after the first. A change request `ship` leaves for a person to merge ends the walk
/// at `clean_up`, waiting for the merge. `phase` runs a state given its attempt number (from 1).
/// Every move is passed to `sink` as one JSON event.
fn walk<D: Into<Done>>(
    unit: &str,
    start: State,
    gates: Gates,
    max_attempts: u32,
    mut phase: impl FnMut(State, u32) -> D,
    sink: &mut impl FnMut(Value) -> Result<()>,
) -> Result<State> {
    let mut state = start;
    let mut stuck_in = start;
    let mut runs: HashMap<State, u32> = HashMap::new();
    let mut unreviewed = 0;
    sink(json!({ "unit": unit, "state": state.to_string() }))?;
    while let Some(next) = state.next() {
        let attempt = runs.entry(state).or_insert(0);
        *attempt += 1;
        let attempt = *attempt;
        let Done { outcome, facts } = phase(state, attempt).into();
        if matches!(outcome, Outcome::Halt | Outcome::Stop) {
            bail!("unit {unit} was stopped in {state}");
        }
        let to = match outcome {
            Outcome::Pass => next,
            Outcome::Unmerged => State::CleanUp,
            Outcome::Unchanged => State::Ship,
            Outcome::Halt | Outcome::Stop => {
                unreachable!("a halted or stopped run returns before it moves")
            }
            Outcome::Unprovable
            | Outcome::MaxRounds
            | Outcome::BaseMoved
            | Outcome::Unjudgeable
            | Outcome::Unresumable => State::Stuck,
            Outcome::Unreviewed => {
                // Nothing the unit ran was found wrong, so each state has all its attempts. The
                // times it goes round are counted on their own.
                for again in [State::Review, State::Ship] {
                    runs.remove(&again);
                }
                unreviewed += 1;
                if unreviewed <= max_attempts {
                    State::Review
                } else {
                    State::Stuck
                }
            }
            // A review that failed on its findings spends no attempt: `[review] max_rounds` is its only
            // limit. The build and review it sends the unit back to start their count again.
            Outcome::Fail if state == State::Review => {
                for again in [State::Build, State::Review] {
                    runs.remove(&again);
                }
                state.on_fail()
            }
            Outcome::Conflict => {
                // Another merge caused the conflict, so the run of the state that met it and the
                // runs it causes of the states before it are given back.
                for s in [State::Build, State::Review, State::Ship] {
                    if let Some(n) = runs.get_mut(&s) {
                        *n = n.saturating_sub(1);
                    }
                }
                State::Build
            }
            Outcome::Fail
            | Outcome::Unmet
            | Outcome::Redo
            | Outcome::Inconclusive
            | Outcome::ChecksInfra => {
                let back = match outcome {
                    Outcome::Fail | Outcome::Unmet => state.on_fail(),
                    _ => state,
                };
                if runs.get(&back).copied().unwrap_or(0) < max_attempts {
                    back
                } else {
                    State::Stuck
                }
            }
        };
        // `to_attempt` is the attempt the state moved to will be in, so a reader of the log needs
        // no count of its own.
        let to_attempt = runs.get(&to).copied().unwrap_or(0) + 1;
        let mut event = json!({
            "unit": unit,
            "from": state.to_string(),
            "to": to.to_string(),
            "to_attempt": to_attempt,
        });
        if to != next {
            event["attempt"] = attempt.into();
            event["reason"] = match outcome {
                Outcome::Redo | Outcome::Unresumable => "went_wrong",
                Outcome::Halt | Outcome::Stop => {
                    unreachable!("a halted or stopped run returns before it moves")
                }
                Outcome::Unmerged => "waiting_for_human",
                Outcome::Unchanged => "unchanged",
                Outcome::Pass | Outcome::Fail | Outcome::Unmet => "failed",
                Outcome::Inconclusive | Outcome::Unprovable => "inconclusive",
                Outcome::MaxRounds => "max_rounds",
                Outcome::BaseMoved => "base_moved",
                Outcome::Unreviewed | Outcome::Unjudgeable => Reason::Unreviewed.name(),
                Outcome::ChecksInfra => "checks_infra",
                Outcome::Conflict => "conflict",
            }
            .into();
        }
        // What the state produced rides on the move out of it, and is repeated at a gate.
        facts.onto(&mut event);
        sink(event)?;
        if to == State::Stuck {
            stuck_in = state;
        }
        state = to;
        // The rest is the person's merge: the run ends whatever the gates, and the next one goes
        // on once it has merged.
        if matches!(outcome, Outcome::Unmerged) {
            let mut waiting = json!({ "unit": unit, "waiting": WAITING_MERGE });
            facts.onto(&mut waiting);
            sink(waiting)?;
            return Ok(state);
        }
        if gates == Gates::Stop
            && matches!(outcome, Outcome::Pass | Outcome::Unchanged)
            && state.next().is_some()
        {
            let mut waiting = json!({ "unit": unit, "waiting": state.to_string() });
            facts.onto(&mut waiting);
            sink(waiting)?;
            return Ok(state);
        }
    }
    if state == State::Stuck {
        match stuck_in {
            // Only a build takes a person's work into the commit that is reviewed and shipped.
            State::Review | State::Ship => bail!(
                "unit {unit} is stuck in {stuck_in}; if you change its workspace, go on with `{}`",
                left::build_command(unit)
            ),
            State::Setup
            | State::Build
            | State::Retrospective
            | State::CleanUp
            | State::Done
            | State::Stuck => bail!("unit {unit} is stuck in {stuck_in}"),
        }
    }
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::states::verdict::Verdict;
    use crate::states::{Facts, SessionVerdict};

    fn heartbeat_parse(extra: &[&str]) -> u64 {
        #[derive(clap::Parser)]
        struct Wrap {
            #[command(flatten)]
            options: Options,
        }
        let args = ["ns"].into_iter().chain(extra.iter().copied());
        clap::Parser::try_parse_from(args)
            .map(|w: Wrap| w.options.heartbeat_seconds)
            .unwrap()
    }

    #[test]
    fn the_heartbeat_is_every_60_seconds_unless_told_otherwise_and_0_turns_it_off() {
        assert_eq!(heartbeat_parse(&[]), 60);
        assert_eq!(heartbeat_parse(&["--heartbeat-seconds", "5"]), 5);
        assert_eq!(heartbeat_parse(&["--heartbeat-seconds", "0"]), 0);
    }

    fn moves(unit_outcomes: impl FnMut(State, u32) -> Outcome) -> (Vec<String>, bool) {
        moves_with(2, unit_outcomes)
    }

    fn moves_with(
        max_attempts: u32,
        unit_outcomes: impl FnMut(State, u32) -> Outcome,
    ) -> (Vec<String>, bool) {
        let mut events = Vec::new();
        let result = walk(
            "u1",
            State::START,
            Gates::Auto,
            max_attempts,
            unit_outcomes,
            &mut |e| {
                events.push(e);
                Ok(())
            },
        );
        let moves = events
            .iter()
            .skip(1)
            .map(|v| {
                format!(
                    "{}>{}",
                    v["from"].as_str().unwrap(),
                    v["to"].as_str().unwrap()
                )
            })
            .collect();
        (moves, result.is_ok())
    }

    fn facts_of(facts: Facts) -> Done {
        let mut done = Done::from(Outcome::Pass);
        done.facts = facts;
        done
    }

    fn check_of(verdict: Verdict, findings: usize, artifact: &str) -> Facts {
        Facts::check(Some(verdict), findings, std::path::Path::new(artifact))
    }

    /// Every event of a walk from `setup` whose states pass, each with the facts `facts` gives.
    fn events_with(gates: Gates, facts: impl Fn(State) -> Done) -> Vec<Value> {
        let mut events = Vec::new();
        let _ = walk("u1", State::START, gates, 2, |s, _| facts(s), &mut |e| {
            events.push(e);
            Ok(())
        });
        events
    }

    fn review_facts(s: State) -> Done {
        match s {
            State::Review => facts_of(check_of(Verdict::Pass, 2, "/w/.ns/1/review-1.md")),
            _ => Outcome::Pass.into(),
        }
    }

    #[test]
    fn a_move_carries_the_facts_its_state_set_and_a_move_with_none_is_unchanged() {
        let events = events_with(Gates::Auto, review_facts);
        assert_eq!(
            events[3],
            json!({
                "unit": "u1", "from": "review", "to": "ship", "to_attempt": 1,
                "verdict": "PASS", "findings": 2, "artifact": "/w/.ns/1/review-1.md",
            })
        );
        assert_eq!(
            events[1].to_string(),
            r#"{"from":"setup","to":"build","to_attempt":1,"unit":"u1"}"#
        );
    }

    #[test]
    fn a_waiting_event_repeats_the_facts_of_the_move_before_it() {
        let mut events = Vec::new();
        let _ = walk(
            "u1",
            State::Review,
            Gates::Stop,
            2,
            |s, _| review_facts(s),
            &mut |e| {
                events.push(e);
                Ok(())
            },
        );
        assert_eq!(
            events[2],
            json!({
                "unit": "u1", "waiting": "ship",
                "verdict": "PASS", "findings": 2, "artifact": "/w/.ns/1/review-1.md",
            })
        );
    }

    #[test]
    fn a_waiting_event_after_a_move_with_no_facts_has_only_unit_and_waiting() {
        let mut events = Vec::new();
        let _ = walk(
            "u1",
            State::Setup,
            Gates::Stop,
            2,
            |_, _| Outcome::Pass,
            &mut |e| {
                events.push(e);
                Ok(())
            },
        );
        assert_eq!(events[2], json!({ "unit": "u1", "waiting": "build" }));
    }

    #[test]
    fn a_review_move_and_the_waiting_after_it_carry_its_sessions() {
        let review = |s: State| match s {
            State::Review => facts_of(Facts {
                sessions: Some(vec![SessionVerdict {
                    name: "Behavior".into(),
                    verdict: Some(Verdict::Fail),
                }]),
                ..check_of(Verdict::Fail, 2, "/w/.ns/1/review-1.md")
            }),
            _ => Outcome::Pass.into(),
        };
        let mut events = Vec::new();
        let _ = walk(
            "u1",
            State::Review,
            Gates::Stop,
            2,
            |s, _| review(s),
            &mut |e| {
                events.push(e);
                Ok(())
            },
        );
        for event in &events[1..] {
            assert_eq!(event["sessions"][0]["name"], "Behavior", "{event}");
            assert_eq!(event["findings"], 2, "{event}");
            assert_eq!(event["verdict"], "FAIL", "{event}");
        }
        assert_eq!(events[2]["waiting"], "ship");
    }

    #[test]
    fn a_build_move_has_an_artifact_and_no_verdict_or_findings() {
        let events = events_with(Gates::Auto, |s| match s {
            State::Build => facts_of(Facts {
                artifact: Some("/w/.ns/1/build.md".into()),
                ..Facts::default()
            }),
            _ => Outcome::Pass.into(),
        });
        assert_eq!(events[2]["artifact"], "/w/.ns/1/build.md");
        assert!(events[2].get("verdict").is_none() && events[2].get("findings").is_none());
        assert!(events[3].get("artifact").is_none(), "{}", events[3]);
    }

    #[test]
    fn a_caller_that_reads_only_the_old_keys_sees_the_same_events() {
        let old = ["unit", "from", "to", "to_attempt", "state", "waiting"];
        let keep = |events: Vec<Value>| -> Vec<Value> {
            events
                .into_iter()
                .map(|e| {
                    let kept: serde_json::Map<String, Value> = e
                        .as_object()
                        .unwrap()
                        .iter()
                        .filter(|(k, _)| old.contains(&k.as_str()))
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    Value::Object(kept)
                })
                .collect()
        };
        let plain = events_with(Gates::Stop, |_| Outcome::Pass.into());
        let rich = events_with(Gates::Stop, review_facts);
        assert_eq!(keep(plain), keep(rich));
    }

    #[test]
    fn a_halted_state_stops_the_walk_with_no_move_and_no_attempt_spent() {
        let mut events = Vec::new();
        let mut calls = 0;
        let result = walk(
            "u1",
            State::Build,
            Gates::Auto,
            1,
            |_, _| {
                calls += 1;
                Outcome::Halt
            },
            &mut |e| {
                events.push(e);
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(calls, 1);
        assert_eq!(events.len(), 1, "only the starting state is reported");
    }

    #[test]
    fn a_stopped_state_ends_the_walk_with_no_move_and_no_attempt_spent() {
        let mut events = Vec::new();
        let mut calls = 0;
        let result = walk(
            "u1",
            State::Review,
            Gates::Auto,
            1,
            |_, _| {
                calls += 1;
                Outcome::Stop
            },
            &mut |e| {
                events.push(e);
                Ok(())
            },
        );
        assert_eq!(
            result.unwrap_err().to_string(),
            "unit u1 was stopped in review"
        );
        assert_eq!(calls, 1);
        assert_eq!(events, vec![json!({"unit": "u1", "state": "review"})]);
    }

    #[test]
    fn a_failure_is_retried_then_passes() {
        let (moves, ok) = moves(|s, attempt| {
            if s == State::CleanUp && attempt == 1 {
                Outcome::Fail
            } else {
                Outcome::Pass
            }
        });
        assert!(ok);
        assert_eq!(
            moves,
            [
                "setup>build",
                "build>review",
                "review>ship",
                "ship>retrospective",
                "retrospective>clean_up",
                "clean_up>clean_up",
                "clean_up>done",
            ]
        );
    }

    #[test]
    fn a_state_that_keeps_failing_sticks_the_unit() {
        let (moves, ok) = moves(|s, _| {
            if s == State::CleanUp {
                Outcome::Fail
            } else {
                Outcome::Pass
            }
        });
        assert!(!ok);
        assert_eq!(
            moves,
            [
                "setup>build",
                "build>review",
                "review>ship",
                "ship>retrospective",
                "retrospective>clean_up",
                "clean_up>clean_up",
                "clean_up>stuck",
            ]
        );
    }

    #[test]
    fn a_change_request_left_for_a_person_ends_the_run_waiting_for_a_merge() {
        let mut events = Vec::new();
        let unmerged = || {
            let mut done = Done::from(Outcome::Unmerged);
            done.facts.change_request = Some("https://forge/pr/9".into());
            done
        };
        let end = walk(
            "u1",
            State::Ship,
            Gates::Stop,
            2,
            |s, _| match s {
                State::Ship => unmerged(),
                _ => Outcome::Pass.into(),
            },
            &mut |e| {
                events.push(e);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(end, State::CleanUp);
        assert_eq!(
            events[1..],
            [
                json!({
                    "unit": "u1", "from": "ship", "to": "clean_up", "to_attempt": 1,
                    "attempt": 1, "reason": "waiting_for_human",
                    "change_request": "https://forge/pr/9",
                }),
                json!({
                    "unit": "u1", "waiting": "merge", "change_request": "https://forge/pr/9",
                }),
            ]
        );
    }

    #[test]
    fn a_change_request_left_for_a_person_is_logged_as_waiting_for_human_not_failed() {
        let mut events = Vec::new();
        let _ = walk(
            "u1",
            State::Ship,
            Gates::Auto,
            2,
            |s, _| match s {
                State::Ship => Outcome::Unmerged,
                _ => Outcome::Pass,
            },
            &mut |e| {
                events.push(e);
                Ok(())
            },
        );
        assert_eq!(
            events[1],
            json!({
                "unit": "u1", "from": "ship", "to": "clean_up", "to_attempt": 1,
                "attempt": 1, "reason": "waiting_for_human",
            })
        );
    }

    #[test]
    fn a_build_that_left_the_code_unchanged_stops_at_the_gate_before_ship() {
        let mut events = Vec::new();
        let end = walk(
            "u1",
            State::Build,
            Gates::Stop,
            2,
            |s, _| match s {
                State::Build => Outcome::Unchanged,
                _ => Outcome::Pass,
            },
            &mut |e| {
                events.push(e);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(end, State::Ship);
        assert_eq!(
            events[1..],
            [
                json!({
                    "unit": "u1", "from": "build", "to": "ship", "to_attempt": 1,
                    "attempt": 1, "reason": "unchanged",
                }),
                json!({ "unit": "u1", "waiting": "ship" }),
            ]
        );
    }

    #[test]
    fn a_review_with_an_unmet_requirement_goes_back_to_build() {
        let (moves, ok) = moves(|s, attempt| {
            if s == State::Review && attempt == 1 {
                Outcome::Unmet
            } else {
                Outcome::Pass
            }
        });
        assert!(ok);
        assert_eq!(
            moves,
            [
                "setup>build",
                "build>review",
                "review>build",
                "build>review",
                "review>ship",
                "ship>retrospective",
                "retrospective>clean_up",
                "clean_up>done",
            ]
        );
    }

    #[test]
    fn going_back_to_build_for_an_unmet_requirement_is_limited_by_its_attempts() {
        let (moves, ok) = moves(|s, _| {
            if s == State::Review {
                Outcome::Unmet
            } else {
                Outcome::Pass
            }
        });
        assert!(!ok);
        assert_eq!(
            moves,
            [
                "setup>build",
                "build>review",
                "review>build",
                "build>review",
                "review>stuck",
            ]
        );
    }

    #[test]
    fn every_move_logs_the_attempt_of_the_state_it_goes_to() {
        let mut events = Vec::new();
        let _ = walk(
            "u1",
            State::START,
            Gates::Auto,
            2,
            |s, _| {
                if s == State::Review {
                    Outcome::Unmet
                } else {
                    Outcome::Pass
                }
            },
            &mut |e| {
                events.push(e);
                Ok(())
            },
        );
        let seen: Vec<(String, u64)> = events
            .iter()
            .skip(1)
            .map(|e| {
                (
                    format!(
                        "{}>{}",
                        e["from"].as_str().unwrap(),
                        e["to"].as_str().unwrap()
                    ),
                    e["to_attempt"].as_u64().unwrap(),
                )
            })
            .collect();
        let expected: Vec<(String, u64)> = [
            ("setup>build", 1),
            ("build>review", 1),
            ("review>build", 2),
            ("build>review", 2),
            ("review>stuck", 1),
        ]
        .iter()
        .map(|(m, n)| (m.to_string(), *n))
        .collect();
        assert_eq!(seen, expected);
    }

    #[test]
    fn a_state_that_goes_wrong_is_run_again_even_when_its_failure_goes_back() {
        let (moves, ok) = moves(|s, attempt| match (s, attempt) {
            (State::Review, 1) => Outcome::Redo,
            _ => Outcome::Pass,
        });
        assert!(ok);
        assert_eq!(
            moves,
            [
                "setup>build",
                "build>review",
                "review>review",
                "review>ship",
                "ship>retrospective",
                "retrospective>clean_up",
                "clean_up>done",
            ]
        );
    }

    #[test]
    fn an_inconclusive_state_runs_again_and_one_that_is_unprovable_sticks() {
        let (moves, ok) = moves(|s, attempt| match (s, attempt) {
            (State::Review, 1) => Outcome::Inconclusive,
            _ => Outcome::Pass,
        });
        assert!(ok);
        assert_eq!(
            &moves[1..4],
            ["build>review", "review>review", "review>ship"]
        );
        let (moves, ok) = moves_with(1, |s, _| match s {
            State::Review => Outcome::Unprovable,
            _ => Outcome::Pass,
        });
        assert!(!ok);
        assert_eq!(moves.last().unwrap(), "review>stuck");
        let (moves, _) = self::moves(|s, _| match s {
            State::Review => Outcome::Inconclusive,
            _ => Outcome::Pass,
        });
        assert_eq!(moves.last().unwrap(), "review>stuck");
    }

    /// The reason on each event that has one, for a unit whose every state ends as `outcome`.
    fn reasons(outcome: fn() -> Outcome) -> Vec<String> {
        let mut events = Vec::new();
        let _ = walk(
            "u1",
            State::START,
            Gates::Auto,
            2,
            |_, _| outcome(),
            &mut |e| {
                events.push(e);
                Ok(())
            },
        );
        events
            .iter()
            .filter_map(|e| e["reason"].as_str().map(String::from))
            .collect()
    }

    #[test]
    fn a_state_that_returns_an_error_is_logged_as_gone_wrong_and_a_failed_check_as_failed() {
        assert_eq!(reasons(|| Outcome::Redo), ["went_wrong", "went_wrong"]);
        assert_eq!(reasons(|| Outcome::Fail), ["failed", "failed"]);
        assert_eq!(
            reasons(|| Outcome::Inconclusive),
            ["inconclusive", "inconclusive"]
        );
        assert_eq!(reasons(|| Outcome::Unprovable), ["inconclusive"]);
    }

    #[test]
    fn a_rebase_conflict_in_ship_goes_back_to_build_and_spends_no_attempt() {
        // With one attempt each, any attempt spent on the conflict would leave the unit stuck.
        let mut ships = 0;
        let (moves, finished) = moves_with(1, |s, _| {
            if s == State::Ship {
                ships += 1;
                if ships == 1 {
                    return Outcome::Conflict;
                }
            }
            Outcome::Pass
        });
        assert!(finished);
        assert_eq!(
            moves,
            [
                "setup>build",
                "build>review",
                "review>ship",
                "ship>build",
                "build>review",
                "review>ship",
                "ship>retrospective",
                "retrospective>clean_up",
                "clean_up>done",
            ]
        );
        let (mut events, mut ships) = (Vec::new(), 0);
        let _ = walk(
            "u1",
            State::START,
            Gates::Auto,
            1,
            |s, _| {
                if s == State::Ship {
                    ships += 1;
                    if ships == 1 {
                        return Outcome::Conflict;
                    }
                }
                Outcome::Pass
            },
            &mut |e| {
                events.push(e);
                Ok(())
            },
        );
        assert_eq!(
            events[4],
            json!({
                "unit": "u1", "from": "ship", "to": "build", "to_attempt": 1,
                "attempt": 1, "reason": "conflict",
            })
        );
    }

    #[test]
    fn a_failure_after_a_rebase_conflict_has_every_attempt_it_had_before() {
        // The conflict gives back the runs it caused, so an unmet requirement after it still has
        // its second build.
        let (mut ships, mut reviews) = (0, 0);
        let (moves, finished) = moves_with(2, |s, _| match s {
            State::Ship => {
                ships += 1;
                if ships == 1 {
                    Outcome::Conflict
                } else {
                    Outcome::Pass
                }
            }
            State::Review => {
                reviews += 1;
                if reviews == 2 {
                    Outcome::Unmet
                } else {
                    Outcome::Pass
                }
            }
            _ => Outcome::Pass,
        });
        assert!(finished, "{moves:?}");
        assert_eq!(
            &moves[3..],
            [
                "ship>build",
                "build>review",
                "review>build",
                "build>review",
                "review>ship",
                "ship>retrospective",
                "retrospective>clean_up",
                "clean_up>done",
            ]
        );
    }

    #[test]
    fn a_review_out_of_rounds_sticks_the_unit_at_once_as_max_rounds() {
        let (moves, ok) = moves_with(3, |s, _| match s {
            State::Review => Outcome::MaxRounds,
            _ => Outcome::Pass,
        });
        assert!(!ok);
        assert_eq!(moves, ["setup>build", "build>review", "review>stuck"]);
        assert_eq!(reasons(|| Outcome::MaxRounds), ["max_rounds"]);
    }

    #[test]
    fn a_review_that_fails_on_findings_alone_spends_no_attempt() {
        // Review fails four times, then passes in its fifth round, with 3 attempts: it ships.
        let mut rounds = 0;
        let (moves, ok) = moves_with(3, |s, _| match s {
            State::Review => {
                rounds += 1;
                if rounds < 5 {
                    Outcome::Fail
                } else {
                    Outcome::Pass
                }
            }
            _ => Outcome::Pass,
        });
        assert!(ok);
        assert_eq!(moves.iter().filter(|m| *m == "review>build").count(), 4);
        assert!(moves.contains(&"review>ship".to_string()));

        // A build that a failed review sent back is still limited by its attempts.
        let mut reviews = 0;
        let mut events = Vec::new();
        let _ = walk(
            "u1",
            State::START,
            Gates::Auto,
            2,
            |s, _| match s {
                State::Review => {
                    reviews += 1;
                    if reviews == 1 {
                        Outcome::Fail
                    } else {
                        Outcome::Unmet
                    }
                }
                _ => Outcome::Pass,
            },
            &mut |e| {
                events.push(e);
                Ok(())
            },
        );
        let seen: Vec<String> = events
            .iter()
            .skip(1)
            .map(|e| {
                format!(
                    "{}>{} {}",
                    e["from"].as_str().unwrap(),
                    e["to"].as_str().unwrap(),
                    e["to_attempt"]
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                "setup>build 1",
                "build>review 1",
                "review>build 1",
                "build>review 1",
                "review>build 2",
                "build>review 2",
                "review>stuck 1",
            ]
        );
    }

    #[test]
    fn checks_ci_failed_run_ship_again_and_never_send_the_unit_to_build() {
        let (moves, finished) = moves_with(3, |s, _| match s {
            State::Ship => Outcome::ChecksInfra,
            _ => Outcome::Pass,
        });
        assert_eq!(
            moves,
            [
                "setup>build",
                "build>review",
                "review>ship",
                "ship>ship",
                "ship>ship",
                "ship>stuck",
            ]
        );
        assert!(!finished);
        let mut events = Vec::new();
        let _ = walk(
            "u1",
            State::Ship,
            Gates::Auto,
            2,
            |_, _| Outcome::ChecksInfra,
            &mut |e| {
                events.push(e);
                Ok(())
            },
        );
        let reasons: Vec<_> = events.iter().filter_map(|e| e["reason"].as_str()).collect();
        assert_eq!(reasons, ["checks_infra", "checks_infra"]);
    }
}
