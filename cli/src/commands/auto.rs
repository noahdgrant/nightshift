use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, SystemTime};

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Local, NaiveTime};
use clap::builder::PossibleValuesParser;
use clap::Args as ClapArgs;
use serde_json::json;

use super::{run as unit_run, triage, troubleshoot};
use crate::approvals::{approval_in_force, FileApprovals};
use crate::areas::{self, Areas, Sharing, Taken};
use crate::auto::Streak;
use crate::filter::{self, Filter};
use crate::forge::ChangeState;
use crate::forge::Forge;
use crate::harness::Sessions;
use crate::lock::UnitHold;
use crate::manifest::{Place, Signal};
use crate::notify::{self, Facts, Move as Notice};
use crate::offers::Offers;
use crate::os::Os;
use crate::places::{self, Asked, Places, Wait};
use crate::record_approval::{waits_find, waits_of, Begun, Waits};
use crate::runlog::{Move, Reason, Resume, RunLog};
use crate::scans::{self, Scan, Scanner};
use crate::signals::{Checked, Looker};
use crate::state::State;
use crate::states::{after_merge, Context as UnitContext};
use crate::token_totals::{self, Sum};
use crate::transcripts::Session;
use crate::transcripts::Transcripts;
use crate::{
    auto, config, forge, harness, labels, lock, manifest, os, signals, summary, until, vcs,
    workspace,
};

pub const HELP: &str = "\
--milestone, --type and --label narrow what the night triages, troubleshoots, runs and merges on
an approval. A unit matches each of them that is given, and any one value of --type and of --label.
A unit outside them still blocks the units it blocks. A unit nobody has triaged is triaged unless
what it already carries rules it out. A milestone or label the repository does not have is an
error.

To be told when a unit needs you, here or in ns unit run, set a command in
~/.config/nightshift/config.toml:

  [notify]
  command = \"notify-send \\\"$NS_NOTIFY_MOVE: $NS_NOTIFY_TITLE\\\"\"
  on = [\"stuck\", \"waiting_for_human\", \"merged\", \"night_ended\"]

A shell runs it for each move in `on`, which is those four when it is left out and can also name
stopped (a run ended before its unit moved) and not_merged (ship left the change request to a
person). It gets NS_NOTIFY_MOVE, NS_NOTIFY_UNIT, NS_NOTIFY_TITLE, NS_NOTIFY_STATE,
NS_NOTIFY_REASON and NS_NOTIFY_URL, or for night_ended NS_NOTIFY_SUMMARY, the path of the night's
summary, and is killed after 30 seconds.

Example: ns runner start --milestone v1.0 --type fix,perf";

#[derive(ClapArgs)]
#[command(after_help = HELP)]
pub struct Args {
    /// Work only the units in this milestone, given by its title.
    #[arg(long)]
    milestone: Option<String>,
    /// Work only the units of these Conventional Commit types: repeat it or separate them with
    /// commas.
    #[arg(long = "type", value_name = "TYPE", value_delimiter = ',', value_parser = PossibleValuesParser::new(labels::type_names()))]
    types: Vec<String>,
    /// Work only the units with one of these labels: repeat it or separate them with commas.
    #[arg(long = "label", value_name = "LABEL", value_delimiter = ',')]
    labels: Vec<String>,
    /// Print what would be triaged and run, in order, and change nothing.
    #[arg(long)]
    dry_run: bool,
    /// How many ready units to run. Without it, every one that is ready.
    #[arg(long)]
    max_units: Option<usize>,
    /// Start no unit after this time of day, like 06:30. A unit already running finishes. If
    /// the time has passed today, it means tomorrow.
    #[arg(long, value_parser = until::time_parse)]
    until: Option<NaiveTime>,
    /// With `--until`, how many seconds to wait before looking again for a ready unit when none
    /// is. Each look also triages the units filed since the last. A unit that waits for a place is
    /// chosen again as often, with or without `--until`.
    #[arg(long, default_value_t = 300)]
    poll_seconds: u64,
    /// Start no more units after this many in a row got stuck because a state kept going wrong
    /// (the harness did not finish, ran out of time, the forge did not answer), not because
    /// checks failed, or this many triage or troubleshoot sessions in a row failed. A unit that
    /// finishes or fails its checks, or a session that ends, ends the streak. 0 turns it off.
    #[arg(long, default_value_t = 2)]
    max_failures_in_a_row: usize,
    /// Start no harness session for the units: offer each for a supervisor to run with `ns
    /// session start` and `ns session end`, as `ns unit run --supervised` does. The night's
    /// triage and troubleshoot sessions, and those of a signal or a scan, stay headless.
    #[arg(long)]
    supervised: bool,
    #[command(flatten)]
    options: unit_run::Options,
}

impl Args {
    fn filter(&self) -> Filter {
        Filter {
            milestone: self.milestone.clone(),
            types: self.types.clone(),
            labels: self.labels.clone(),
        }
    }
}

/// Runs the signals the repository names and the scan it asks for tonight, triages every unit nobody
/// has triaged, then runs the ready units, up to `[run] max_running` at once and each unattended,
/// until none is left or `--max-units` have been run. With `--until`, a night that runs out of ready units waits and looks again until that time. A unit that is stuck or goes
/// wrong is marked stuck by `ns unit run`, and the next unit goes on, unless too many in a row went
/// wrong.
pub fn run(args: Args) -> Result<()> {
    // Read first so a bad value stops `ns` before it runs anything.
    let notify = config::notify()?;
    let here = std::env::current_dir()?;
    let vcs = vcs::get();
    let root = vcs.root_find(&here)?;
    let forge = forge::get();
    // Before the lock, so a mistyped name writes no summary over an earlier night's.
    filter::filter_check(&args.filter(), forge.as_ref(), &root)?;
    if args.dry_run {
        night_run(
            &args,
            vcs.as_ref(),
            &root,
            os::get().as_ref(),
            Mode::DryRun,
            &mut Streak::new(0),
        )?;
        return Ok(());
    }
    let state_dir = vcs.state_dir_find(&root)?;
    let os = os::get();
    os::runner_stop_arm(os.as_ref())?;
    // Two at once would run the same units twice. Taken before anything else can fail, so that
    // every night that gets this far leaves a summary; a refused one leaves none, because the
    // run that holds the lock owns the night's file.
    let _lock = night_lock(&state_dir)?;
    let night = os.time_now().date_naive();
    let log = RunLog::open(vcs.as_ref(), &root)?;
    // The run log stamps its entries with the real clock, which `os` may fake.
    let started = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut streak = Streak::new(args.max_failures_in_a_row);
    let ended = RefCell::new(Vec::new());
    let became_ready = RefCell::new(Vec::new());
    let signals = RefCell::new(Vec::new());
    let scan = RefCell::new(None);
    let ran = night_run(
        &args,
        vcs.as_ref(),
        &root,
        os.as_ref(),
        Mode::Live {
            log: &log,
            ended: &ended,
            became_ready: &became_ready,
            signals: &signals,
            night,
            scan: &scan,
        },
        &mut streak,
    );
    // What follows only tells the night's end, and the notify command is not killed by a stop.
    os::runner_stop_disarm();
    let runner_stop = os::runner_stop_requested();
    let went_wrong = went_wrong_text(streak.units().len());
    let approved = summary::approved_merges(&log.events().unwrap_or_default(), started);
    // Written even when the night went wrong, which is when a person most needs it.
    let stopped = stopped_find(
        streak.halt().map(|halt| halt.reason.as_str()),
        streak.reached(),
        streak.units().len(),
        runner_stop,
        &ran,
    );
    night_write(
        forge.as_ref(),
        &root,
        &state_dir,
        night,
        ended.into_inner(),
        &Ending {
            stopped: stopped.as_deref(),
            approved: &approved,
            became_ready: &became_ready.into_inner(),
            filter: args.filter().describe().as_deref(),
            before: summary::Before {
                signals: &signals.into_inner(),
                scan: scan.into_inner().as_deref(),
            },
        },
        &|unit| log.last_move(&unit.to_string()).ok().flatten(),
    )?;
    notify::notify(
        os.as_ref(),
        &log,
        notify.as_ref(),
        Notice::NightEnded,
        &Facts::Night {
            summary: &state_dir.join(summary::file_name(night)),
        },
    );
    let failed = ran?;
    if let Some(halt) = streak.halt() {
        let reason = &halt.reason;
        println!("{}", json!({ "stopped": halt.name, "reason": reason }));
        if !halt.clears {
            bail!("stopped: {reason}");
        }
        // Every unit is as it was, so this is a clean stop and not a failure.
        eprintln!("ns: stopped: {reason}");
        return Ok(());
    }
    if streak.reached() {
        println!(
            "{}",
            json!({
                "stopped": "went_wrong",
                "reason": went_wrong,
                "units": streak.units(),
            })
        );
        bail!(
            "stopped: {} units in a row went wrong ({}), which looks like the harness and not the code",
            streak.units().len(),
            streak.units().iter().map(u64::to_string).collect::<Vec<_>>().join(", ")
        );
    }
    if let Some(stop) = runner_stop {
        let reason = runner_stop_text(stop);
        println!("{}", json!({ "stopped": "runner_stop", "reason": reason }));
        eprintln!("ns: stopped: {reason}");
    }
    if failed > 0 {
        bail!("{failed} units, signals or scans were not triaged, did not finish or could not run");
    }
    Ok(())
}

fn went_wrong_text(units: usize) -> String {
    format!("{units} units in a row got stuck because a state kept going wrong")
}

fn runner_stop_text(stop: os::RunnerStop) -> &'static str {
    match stop {
        os::RunnerStop::AfterUnit => {
            "the runner was stopped with `ns runner stop`, once every unit it ran had ended"
        }
        os::RunnerStop::Now => {
            "the runner was stopped at once, with `ns runner stop --now`, an interrupt or a request to terminate"
        }
    }
}

/// Why the night ended before the units ran out, if it did, for the summary. A halt comes
/// first, then too many units in a row going wrong, then a stop asked of the runner, then an error
/// that cut the night short.
fn stopped_find(
    halt: Option<&str>,
    streak_reached: bool,
    streak_units: usize,
    runner_stop: Option<os::RunnerStop>,
    ran: &Result<usize>,
) -> Option<String> {
    if let Some(reason) = halt {
        return Some(reason.to_string());
    }
    if streak_reached {
        return Some(went_wrong_text(streak_units));
    }
    if let Some(stop) = runner_stop {
        return Some(runner_stop_text(stop).to_string());
    }
    ran.as_ref().err().map(|e| format!("{e:#}"))
}

/// The line `ns runner start` prints after a unit: how it ended and the night's running total, to which
/// `tokens`, the unit's own, is added first. A unit whose sessions are all unreadable adds nothing
/// to the kinds.
fn unit_line(
    unit: u64,
    ended: &Result<()>,
    night: &mut Sum,
    tokens: &Sum,
    status: &[String],
    change_request: Option<&str>,
) -> serde_json::Value {
    night.merge(tokens);
    json!({
        "unit": unit,
        "ok": ended.is_ok(),
        "tokens": night.json(),
        "status": status,
        "change_request": change_request,
        "error": ended.as_ref().err().map(|e| format!("{e:#}")),
    })
}

/// Runs `run` and totals the tokens of the sessions it kept, so earlier nights' sessions are not
/// counted. When the sessions cannot be listed before or after, they are unknown, not none.
fn kept_during<T>(
    transcripts: &Transcripts,
    harness: &dyn harness::Harness,
    unit: u64,
    run: impl FnOnce() -> T,
) -> (T, Sum) {
    let id = unit.to_string();
    let before = transcripts.sessions(&id);
    let result = run();
    let after = transcripts.sessions(&id);
    let tokens = match (before, after) {
        (Ok(before), Ok(after)) => token_totals::read(harness, &new_sessions(&before, after)).all,
        (before, after) => {
            let e = before.err().or(after.err()).unwrap();
            eprintln!("ns: unit {unit}: its sessions cannot be counted: {e:#}");
            Sum {
                unknown: 1,
                ..Sum::default()
            }
        }
    };
    (result, tokens)
}

/// The sessions of `after` that are not in `before`: what a unit's run kept.
fn new_sessions(before: &[Session], after: Vec<Session>) -> Vec<Session> {
    after
        .into_iter()
        .filter(|s| !before.iter().any(|b| b.path == s.path))
        .collect()
}

/// Whether a night is for real or only shows what it would do.
enum Mode<'a> {
    DryRun,
    /// `log` is the run log, `ended` is where each unit run is noted and `became_ready` where
    /// each unit run that was not ready when the night started is.
    Live {
        log: &'a RunLog,
        ended: &'a RefCell<Vec<summary::Ended>>,
        became_ready: &'a RefCell<Vec<u64>>,
        /// Where what came of each signal is noted.
        signals: &'a RefCell<Vec<Checked>>,
        /// The date the night started on.
        night: chrono::NaiveDate,
        /// Where what came of the scan is noted, for a person.
        scan: &'a RefCell<Option<String>>,
    },
}

/// Why a night ended and what it did that its units' labels do not say.
struct Ending<'a> {
    /// Why the night ended before the units ran out, if it did.
    stopped: Option<&'a str>,
    /// The merges an approval allowed during the night.
    approved: &'a [summary::ApprovedMerge],
    /// The units the night ran that were not ready when it started.
    became_ready: &'a [u64],
    /// What the night was narrowed to, if it was.
    filter: Option<&'a str>,
    /// What it did before its first unit.
    before: summary::Before<'a>,
}

/// Writes the night's summary file into `state_dir`: each unit of `ended` with where it ended up on
/// the forge, or as stuck when the forge cannot say. `last_move` gives a unit's last move in the
/// run log.
fn night_write(
    forge: &dyn Forge,
    root: &Path,
    state_dir: &Path,
    night: chrono::NaiveDate,
    ended: Vec<summary::Ended>,
    ending: &Ending,
    last_move: &dyn Fn(u64) -> Option<Move>,
) -> Result<()> {
    let entries: Vec<_> = ended
        .iter()
        .map(|e| {
            let labels = forge
                .unit_get(root, e.unit)
                .map(|u| u.labels)
                .map_err(|err| format!("{err:#}"));
            summary::entry_find(
                e.unit,
                labels.as_deref().map_err(String::as_str),
                last_move(e.unit).as_ref(),
                &e.run,
                e.tokens,
            )
        })
        .collect();
    let file = state_dir.join(summary::file_name(night));
    std::fs::write(
        &file,
        summary::render(
            night,
            &entries,
            ending.stopped,
            ending.approved,
            ending.became_ready,
            ending.filter,
            ending.before,
        ),
    )
    .with_context(|| format!("cannot write {}", file.display()))
}

/// Everything of a night up to the summary: triage, troubleshooting and the units. Returns how
/// many did not end well. A dry run only lists the plan.
fn night_run(
    args: &Args,
    vcs: &dyn vcs::Vcs,
    root: &Path,
    os: &dyn Os,
    mode: Mode,
    streak: &mut Streak,
) -> Result<usize> {
    // Worked out once, so every unit of the night gets the same number.
    let mut options = args.options.clone();
    options.max_attempts = Some(match options.max_attempts {
        Some(n) => n,
        None => manifest::max_attempts_read(root)?,
    });
    options.ci_timeout_seconds = Some(match options.ci_timeout_seconds {
        Some(n) => n,
        None => manifest::ci_timeout_read(root)?,
    });
    let keep = manifest::transcript_days_read(root)?;
    // Read here so a bad value stops `ns` before it runs anything.
    manifest::human_review_refuse(root)?;
    manifest::review_sessions_read(root)?;
    manifest::review_verifiers_read(root)?;
    manifest::review_max_rounds_read(root)?;
    manifest::retrospective_share_read(root)?;
    manifest::model_read(root, Place::Build, None)?;
    let signals = manifest::signals_read(root)?;
    let scan_nights = manifest::scan_nights_read(root)?;
    manifest::efforts_check(
        root,
        &Place::ALL,
        &*harness::get(),
        args.options.model.as_deref(),
    )?;
    let state_dir = vcs.state_dir_find(root)?;
    let places = Places::read(root, &state_dir)?;
    let areas = Areas::open(vcs, root)?;
    let forge = forge::get();
    let filter = args.filter();
    let open = forge.unit_list(root)?;
    let mut plan = auto::plan(
        &open,
        &blockers_read(forge.as_ref(), root, &open),
        &filter,
        &areas.taken(&open)?,
    );
    plan.queue_hold(|unit| {
        Some(format!(
            "waits for an approval: {}",
            approval_waits_find(forge.as_ref(), root, unit)?
        ))
    });
    let Mode::Live {
        log,
        ended,
        became_ready,
        signals: noted,
        night,
        scan: scan_noted,
    } = mode
    else {
        let list = |units: &[&forge::Unit]| -> Vec<_> {
            units
                .iter()
                .map(|u| json!({ "unit": u.number, "title": u.title }))
                .collect()
        };
        println!(
            "{}",
            json!({
                "queue": list(&plan.queue),
                "triage": list(&plan.triage),
                "repro": list(&plan.repro),
                "skipped": plan.skipped.iter()
                    .map(|(u, why)| json!({ "unit": u.number, "why": why }))
                    .chain(plan.passed_over.iter().map(|(u, waits)| json!({
                        "unit": u.number,
                        "why": format!("passed over for {}", areas::waits_describe(waits)),
                    })))
                    .collect::<Vec<_>>(),
                "filter": filter.json(),
            })
        );
        return Ok(0);
    };

    Transcripts::open(vcs, root)?.prune(keep, SystemTime::now());
    let deadline = args
        .until
        .map(|time| until::deadline_find(os.time_now(), time));
    // Before the others, so what they block runs the same night.
    let approved = if args.options.merge {
        approved_waiting_find(log, forge.as_ref(), vcs, root, os, &filter)?
    } else {
        Vec::new()
    };
    let harness = harness::get();
    let runs_on = |place| -> Result<(Option<String>, Option<String>)> {
        let model = manifest::model_read(root, place, args.options.model.as_deref())?;
        let effort = manifest::effort_read(root, place, None, &*harness, model.as_deref())?;
        Ok((model, effort))
    };
    let (triage_model, triage_effort) = runs_on(Place::Triage)?;
    let (troubleshoot_model, troubleshoot_effort) = runs_on(Place::Troubleshoot)?;
    let timeout = Duration::from_secs(args.options.harness_timeout_seconds);
    let triage_sessions = Sessions {
        timeout,
        model: triage_model.as_deref(),
        effort: triage_effort.as_deref(),
    };
    let troubleshoot_sessions = Sessions {
        timeout,
        model: troubleshoot_model.as_deref(),
        effort: troubleshoot_effort.as_deref(),
    };
    // Before the night's sessions and units, so that none of them can use up the night first. An error
    // above, such as a forge that does not list the units, still ends it with no signal run.
    let mut failed = signals_look(
        &Looker {
            forge: forge.as_ref(),
            harness: harness.as_ref(),
            os,
            root,
            state_dir: &state_dir,
            timeout: Duration::from_secs(signals::TIMEOUT_SECONDS),
            sessions: &troubleshoot_sessions,
        },
        &signals,
        &mut noted.borrow_mut(),
    );
    let (review_model, review_effort) = runs_on(Place::Review)?;
    let scanner = Scanner {
        vcs,
        forge: forge.as_ref(),
        harness: harness.as_ref(),
        root,
        state_dir: &state_dir,
        sessions: &Sessions {
            timeout,
            model: review_model.as_deref(),
            effort: review_effort.as_deref(),
        },
    };
    match night_scan(&scanner, &scan_nights, night) {
        Ok(None) => {}
        Ok(Some(scan)) => {
            if scan.failed() {
                eprintln!("ns: scan: {}", scan.describe());
                failed += 1;
            }
            scan_noted.replace(Some(scan.describe()));
        }
        Err(e) => {
            eprintln!("ns: scan: {e:#}");
            failed += 1;
            scan_noted.replace(Some(format!("It could not be made: {e:#}")));
        }
    }
    // One passed over for an area is ready, and only waits.
    let passed_over = plan.passed_over.iter().map(|(u, _)| *u);
    let ready_at_start: HashSet<u64> = plan
        .queue
        .iter()
        .copied()
        .chain(passed_over)
        .map(|u| u.number)
        .collect();
    let waiting: Vec<u64> = plan.triage.iter().map(|u| u.number).collect();
    // Every unit given to triage tonight, so one whose triage failed is not tried at each look.
    let mut tried: HashSet<u64> = waiting.iter().copied().collect();
    failed += triage::units_triage(
        forge.as_ref(),
        harness.as_ref(),
        vcs,
        root,
        &waiting,
        &triage_sessions,
        streak,
    );
    // Triage may have sent units to be reproduced.
    let open = forge.unit_list(root)?;
    let repro: Vec<u64> = auto::plan(&open, &HashMap::new(), &filter, &Taken::default())
        .repro
        .iter()
        .map(|u| u.number)
        .collect();
    failed += troubleshoot::units_troubleshoot(
        forge.as_ref(),
        harness.as_ref(),
        vcs,
        root,
        &repro,
        &troubleshoot_sessions,
        streak,
    );
    failed += later_checks(args, log, root, deadline, streak);
    let limits = Night {
        first: approved,
        max_units: args.max_units,
        deadline,
        poll: Duration::from_secs(args.poll_seconds),
        ready_at_start,
        filter: filter.clone(),
    };
    let transcripts = Transcripts::open(vcs, root)?;
    let work = |unit: u64, place: UnitHold| {
        let id = unit.to_string();
        // The unit's last move before it ran, to tell a move this run wrote from an older one.
        let before = log.last_move(&id).ok().flatten();
        let harness = harness::get();
        let (result, tokens) = kept_during(&transcripts, harness.as_ref(), unit, || {
            unit_run::run(unit_run::Args::unattended(
                unit,
                place,
                options.clone(),
                deadline,
                if args.supervised {
                    unit_run::Sessions::Supervised
                } else {
                    unit_run::Sessions::Headless
                },
            ))
        });
        UnitEnd {
            unit,
            went_wrong: result.is_err()
                && went_wrong_since(before, log.last_move(&id).ok().flatten()),
            ended: result,
            tokens,
        }
    };
    let ran = std::thread::scope(|scope| {
        units_run(
            forge.as_ref(),
            os,
            root,
            &limits,
            streak,
            &mut || merged_since_find(log, forge.as_ref(), root),
            &mut |streak| {
                triage_new(forge.as_ref(), root, &filter, &mut tried, &mut |units| {
                    triage::units_triage(
                        forge.as_ref(),
                        harness.as_ref(),
                        vcs,
                        root,
                        units,
                        &triage_sessions,
                        streak,
                    )
                })
            },
            &mut Threads {
                scope,
                places: &places,
                areas: &areas,
                os,
                work: &work,
                ended,
                ends: mpsc::channel(),
            },
            &mut became_ready.borrow_mut(),
        )
    });
    if args.supervised {
        if let Err(e) = offers_remove(&state_dir) {
            eprintln!("ns: cannot remove the night's open offers: {e:#}");
        }
    }
    Ok(failed + ran?)
}

/// Runs each of `signals`, prints what came of it and adds that to `noted`, until the runner is
/// stopped. Returns how many could not run, or crossed and could not be filed.
fn signals_look(looker: &Looker, signals: &[Signal], noted: &mut Vec<Checked>) -> usize {
    let mut failed = 0;
    for signal in signals {
        if os::runner_stop_requested().is_some() {
            break;
        }
        match looker.look(signal, signals::Mode::File) {
            Ok(checked) => {
                println!("{}", checked.line());
                if checked.failed() {
                    eprintln!("ns: signal {}: {}", checked.signal, checked.describe());
                    failed += 1;
                }
                noted.push(checked);
            }
            Err(e) => {
                eprintln!("ns: signal {}: {e:#}", signal.name);
                break;
            }
        }
    }
    failed
}

/// Scans the part of the code whose turn it is, when `night` is one of `nights` and has no whole
/// scan yet, unless the runner is stopped.
fn night_scan(
    scanner: &Scanner,
    nights: &[chrono::Weekday],
    night: chrono::NaiveDate,
) -> Result<Option<Scan>> {
    // Looked at first, so that a night without a scan reads nothing for it.
    if !nights.contains(&chrono::Datelike::weekday(&night)) || os::runner_stop_requested().is_some()
    {
        return Ok(None);
    }
    let kept = scans::kept_open(scanner.vcs, scanner.root)?.events()?;
    if scans::is_done(night, &kept) {
        return Ok(None);
    }
    scanner.run(night).map(Some)
}

/// Checks again what units that merged left `unchecked` after their retrospective, as
/// [`after_merge::later_find`] says, with no unit running: one session for each unit, before the
/// night's units start. A check that fails is said and the night goes on; a usage limit ends the
/// night's work like any other, and an offer no one claimed or a stop ends this. Returns how many
/// checks failed.
fn later_checks(
    args: &Args,
    log: &RunLog,
    root: &Path,
    deadline: Option<DateTime<Local>>,
    streak: &mut Streak,
) -> usize {
    let later = match after_merge::later_find(log) {
        Ok(later) => later,
        Err(e) => {
            eprintln!("ns: cannot read what merged units left to check: {e:#}");
            return 0;
        }
    };
    let mut failed = 0;
    for (unit, items) in later {
        if streak.reached() || os::runner_stop_requested().is_some() {
            break;
        }
        if deadline.is_some_and(|at| os::get().time_now() >= at) {
            break;
        }
        let mut ctx = UnitContext {
            harness_timeout: Duration::from_secs(args.options.harness_timeout_seconds),
            model: args.options.model.clone(),
            until: deadline,
            heartbeat: Duration::from_secs(args.options.heartbeat_seconds),
            ..UnitContext::new(vcs::get(), root.to_path_buf(), unit)
        };
        if args.supervised {
            match vcs::get().state_dir_find(root) {
                Ok(dir) => ctx.harness = harness::supervised(Offers::of(&dir), deadline),
                Err(e) => {
                    eprintln!("ns: cannot check unit {unit} again: {e:#}");
                    continue;
                }
            }
        }
        if let Err(e) = after_merge::later_run(&mut ctx, root, &items) {
            eprintln!("ns: unit {unit}: {e:#}");
            if harness::unclaimed_of(&e).is_some() {
                break;
            }
            if harness::halt_of(&e).is_some() {
                streak.error_record(unit, &e, false);
            } else {
                failed += 1;
            }
        }
    }
    failed
}

/// Removes every offer still open or claimed when the night's units are done, which no run waits
/// on any more, so a supervisor's `ns session start` or `ns session end` of one is turned down. An
/// offer of a unit someone else runs is theirs, and stays.
fn offers_remove(state_dir: &Path) -> Result<()> {
    let running = lock::units_running(state_dir)?;
    let offers = Offers::of(state_dir);
    for offer in offers.list()? {
        if !running.iter().any(|(unit, _)| *unit == offer.unit) {
            offers.remove(&offer.id)?;
        }
    }
    Ok(())
}

/// The units whose run is done, or waits for a merge, and whose change request a person merged since, while their
/// workspace is still there to grade them from. Running one, as `ns unit run <unit>` would, grades it,
/// unless it has grades, and cleans it up. A unit the forge or the disk cannot tell about is said
/// on stderr and left for another night, and the next is looked at.
fn merged_since_find(log: &RunLog, forge: &dyn Forge, root: &Path) -> Result<Vec<u64>> {
    let mut merged = Vec::new();
    for unit in logged_units(log)? {
        let Ok(number) = unit.parse::<u64>() else {
            continue;
        };
        if !matches!(
            log.resume(&unit),
            Ok(Resume::Finished | Resume::WaitingForMerge)
        ) {
            continue;
        }
        match merged_since(forge, root, &unit) {
            Ok(true) => merged.push(number),
            Ok(false) => {}
            Err(e) => eprintln!("ns: unit {unit}: {e:#}"),
        }
    }
    Ok(merged)
}

/// The units the run log names, once each, in the order it first names them.
fn logged_units(log: &RunLog) -> Result<Vec<String>> {
    let mut units: Vec<String> = Vec::new();
    for event in log.events()? {
        if let Some(unit) = event["unit"].as_str() {
            if !units.iter().any(|u| u == unit) {
                units.push(unit.to_string());
            }
        }
    }
    Ok(units)
}

/// The units that wait for a person to merge their open change request, while their workspace is
/// still there, and that an approval covers now: a night with `--merge` runs them, and `ship`
/// merges them. A unit the forge or the disk cannot tell about is said on stderr and left.
fn approved_waiting_find(
    log: &RunLog,
    forge: &dyn Forge,
    vcs: &dyn vcs::Vcs,
    root: &Path,
    os: &dyn Os,
    filter: &Filter,
) -> Result<Vec<u64>> {
    let approvals = FileApprovals::open(vcs, root)?;
    let mut approved = Vec::new();
    for unit in logged_units(log)? {
        let Ok(number) = unit.parse::<u64>() else {
            continue;
        };
        if !matches!(log.resume(&unit), Ok(Resume::WaitingForMerge)) {
            continue;
        }
        let found = workspace::locate(root, &unit).and_then(|wanted| {
            if !wanted.path.exists() {
                return Ok(false);
            }
            let open = forge
                .change_request_get(root, &wanted.branch)?
                .is_some_and(|cr| cr.state == ChangeState::Open);
            Ok(open
                && approval_in_force(&approvals, log, number, os.time_now())?.is_some()
                && (filter.is_empty() || filter.miss(&forge.unit_get(root, number)?).is_none()))
        });
        match found {
            Ok(true) => approved.push(number),
            Ok(false) => {}
            Err(e) => eprintln!("ns: unit {unit}: {e:#}"),
        }
    }
    Ok(approved)
}

/// Whether the finished `unit` still has its workspace and its change request has merged.
fn merged_since(forge: &dyn Forge, root: &Path, unit: &str) -> Result<bool> {
    let wanted = workspace::locate(root, unit)?;
    if !wanted.path.exists() {
        return Ok(false);
    }
    Ok(forge
        .change_request_get(root, &wanted.branch)?
        .is_some_and(|cr| cr.state == ChangeState::Merged))
}

/// The name of the lock [`night_lock`] takes, which names the process that runs the night.
pub const NIGHT_LOCK: &str = "auto.lock";

/// The lock that keeps two `ns runner start` out of one repository. It fails at once, naming itself, when
/// another holds it; the operating system lets go of it when its holder dies.
fn night_lock(state_dir: &Path) -> Result<lock::Lock> {
    lock::lock_take(
        state_dir,
        NIGHT_LOCK,
        "another ns runner start is running in this repository",
    )
}

/// What the forge says blocks each ready unit of `open`, by unit. Only a ready unit's blockers
/// matter to the plan, so only those are asked for.
fn blockers_read(forge: &dyn Forge, root: &Path, open: &[forge::Unit]) -> HashMap<u64, Vec<u64>> {
    open.iter()
        .filter(|u| u.from_team && u.labels.iter().any(|l| l == auto::READY))
        .map(|u| (u.number, forge::blockers_get(forge, root, u.number)))
        .collect()
}

/// Why the ready `unit` waits for a person to approve its spec or its plan, and what they do, or
/// `None` when it may run. One whose comments cannot be read is not run either.
fn approval_waits_find(forge: &dyn Forge, root: &Path, unit: &forge::Unit) -> Option<String> {
    let find = || -> Result<Option<Waits>> {
        let comments = forge.unit_comments_list(root, unit.number)?;
        if waits_find(unit, &comments, Begun::No).is_none() {
            return Ok(None);
        }
        let log = RunLog::open(vcs::get().as_ref(), root)?;
        let begun = super::run::unit_begun(&log, unit.number)?;
        Ok(waits_find(unit, &comments, begun))
    };
    match find() {
        Ok(waits) => waits.map(|w| format!("{}. Next: {}", w.why, w.next)),
        Err(e) => Some(format!("what it waits for cannot be read: {e:#}")),
    }
}

/// Whether a unit's run moved it into `stuck` because a state kept going wrong. `before` and
/// `after` are its last move in the run log before and after the run: a move the run did not write
/// says nothing about it.
fn went_wrong_since(before: Option<Move>, after: Option<Move>) -> bool {
    after != before
        && matches!(
            after,
            Some(Move {
                to: State::Stuck,
                reason: Some(Reason::WentWrong),
                ..
            })
        )
}

/// Triages the units of the forge that wait for triage and are not in `tried`, with `triage`, and
/// adds them to `tried`. Returns how many `triage` says could not be triaged.
fn triage_new(
    forge: &dyn Forge,
    root: &Path,
    filter: &Filter,
    tried: &mut HashSet<u64>,
    triage: &mut dyn FnMut(&[u64]) -> usize,
) -> Result<usize> {
    let open = forge.unit_list(root)?;
    let new: Vec<u64> = auto::plan(&open, &HashMap::new(), filter, &Taken::default())
        .triage
        .iter()
        .map(|u| u.number)
        .filter(|n| tried.insert(*n))
        .collect();
    if new.is_empty() {
        return Ok(0);
    }
    Ok(triage(&new))
}

/// What `units_run` starts before the ready units, when it stops starting units and how it waits
/// for one to become ready.
#[derive(Default)]
struct Night {
    /// The units to start first, before the ready ones: those an approval lets a night with
    /// `--merge` merge.
    first: Vec<u64>,
    /// How many units to start. `None` is every ready one.
    max_units: Option<usize>,
    /// The moment after which no unit is started. A unit already running finishes. Until it, a
    /// night with no ready unit waits for one; without it, the night ends.
    deadline: Option<DateTime<Local>>,
    /// How long to wait before looking again when no unit is ready.
    poll: Duration,
    /// The units ready when the night started. A unit run from the queue that is not among them
    /// became ready during the night.
    ready_at_start: HashSet<u64>,
    /// Which ready units are run.
    filter: Filter,
}

/// A unit of the night whose run ended.
struct UnitEnd {
    unit: u64,
    ended: Result<()>,
    /// Over the sessions its run kept.
    tokens: Sum,
    /// Whether it got stuck because a state kept going wrong.
    went_wrong: bool,
}

/// What came of asking for a unit to be started.
enum Start {
    Started,
    /// It has no place now.
    Waits(Wait),
    /// Someone else runs it, or waits to, or took one of its areas since it was chosen.
    Busy,
}

/// Runs the night's units, each in a place of its own beside the others, and hands over each one
/// that ended.
trait Crew {
    /// Why no unit could start now, or `None` when one could. Each of `own`, the units the night
    /// has not heard the end of, still has its place, so how it ended is known before the next
    /// starts in it.
    fn wait_find(&self, own: &HashSet<u64>) -> Result<Option<Wait>>;
    /// The units someone runs or waits to run, in this night or not.
    fn units_busy(&self) -> Result<Vec<u64>>;
    /// What the `open` units have taken of the areas.
    fn areas_taken(&self, open: &[forge::Unit]) -> Result<Taken>;
    /// Starts `unit`, which takes its areas when it is one of the `open` units.
    fn unit_start(&mut self, unit: u64, open: &[forge::Unit]) -> Result<Start>;
    /// A unit that ended and was not handed over yet, if there is one now.
    fn end_find(&mut self) -> Option<UnitEnd>;
    /// The next unit to end, waiting for it. Asked only while one runs.
    fn end_wait(&mut self) -> UnitEnd;
}

/// The crew of a real night: a thread for each unit.
struct Threads<'scope, 'env, F> {
    scope: &'scope std::thread::Scope<'scope, 'env>,
    places: &'env Places,
    areas: &'env Areas,
    os: &'env dyn Os,
    /// Runs a unit in the place taken for it. Its thread is the one a stop of the unit reaches.
    work: &'env F,
    /// Where each unit that ended is noted for the summary.
    ended: &'env RefCell<Vec<summary::Ended>>,
    ends: (mpsc::Sender<UnitEnd>, mpsc::Receiver<UnitEnd>),
}

impl<F> Threads<'_, '_, F> {
    /// Notes `end` for the summary on its way to the night.
    fn end_note(&self, end: UnitEnd) -> UnitEnd {
        let run = match &end.ended {
            Ok(()) => summary::Run::Done,
            Err(e) => match (os::stopped_of(e), harness::unclaimed_of(e)) {
                (Some(by), _) => summary::Run::Stopped(by),
                (None, Some(unclaimed)) => summary::Run::Unclaimed(unclaimed.offer.clone()),
                (None, None) if harness::halt_of(e).is_some() => summary::Run::Halted,
                (None, None) => summary::Run::Failed(format!("{e:#}")),
            },
        };
        self.ended.borrow_mut().push(summary::Ended {
            unit: end.unit,
            run,
            tokens: end.tokens,
        });
        end
    }
}

impl<F: Fn(u64, UnitHold) -> UnitEnd + Sync> Crew for Threads<'_, '_, F> {
    fn wait_find(&self, own: &HashSet<u64>) -> Result<Option<Wait>> {
        self.places.wait_find(self.os, own)
    }

    fn units_busy(&self) -> Result<Vec<u64>> {
        self.places.units_busy()
    }

    fn areas_taken(&self, open: &[forge::Unit]) -> Result<Taken> {
        self.areas.taken(open)
    }

    fn unit_start(&mut self, unit: u64, open: &[forge::Unit]) -> Result<Start> {
        let place = match self.places.place_take(self.os, unit)? {
            Asked::Taken(place) => place,
            Asked::Waits(wait) => return Ok(Start::Waits(wait)),
            Asked::Busy => return Ok(Start::Busy),
        };
        // Here and not in its thread, so the next unit is chosen knowing them.
        if !self.areas.take(open, unit, Sharing::Refused)?.is_empty() {
            return Ok(Start::Busy);
        }
        let (work, ends) = (self.work, self.ends.0.clone());
        self.scope.spawn(move || {
            // The night waits for the end of every unit it started, so one that panics needs one.
            let end =
                catch_unwind(AssertUnwindSafe(|| work(unit, place))).unwrap_or_else(|_| UnitEnd {
                    unit,
                    ended: Err(anyhow::anyhow!("the run of unit {unit} panicked")),
                    tokens: Sum::default(),
                    went_wrong: false,
                });
            // The night outlives the thread, so someone always receives it.
            let _ = ends.send(end);
        });
        Ok(Start::Started)
    }

    fn end_find(&mut self) -> Option<UnitEnd> {
        let end = self.ends.1.try_recv().ok()?;
        Some(self.end_note(end))
    }

    fn end_wait(&mut self) -> UnitEnd {
        let end = self.ends.1.recv().expect("the crew keeps a sender");
        self.end_note(end)
    }
}

/// Which list of the night a unit to start is from.
enum Source {
    /// An approval lets the night merge it.
    First,
    /// A person merged it since its run ended.
    Merged,
    Queue,
}

/// The units the night started, so that each is run once, even when it is still ready afterwards,
/// and once more for its merge.
#[derive(Default)]
struct Started {
    /// `--max-units` counts these, so a run for a merge of one already run takes no place.
    units: HashSet<u64>,
    for_merge: HashSet<u64>,
    /// Those that have not ended.
    running: HashSet<u64>,
    /// The ready units passed over for the areas they wait for, as last said.
    passed_over: BTreeMap<u64, Vec<areas::Wait>>,
    /// The ready units that wait for an approval, and why, as last said.
    unapproved: BTreeMap<u64, String>,
}

impl Started {
    /// Says that the ready `unit` waits for an approval, as `why` does, once until that changes.
    fn unapproved_say(&mut self, unit: u64, why: &str) {
        if self.unapproved.get(&unit).is_none_or(|said| said != why) {
            println!("{}", json!({ "unit": unit, "waits_for_approval": why }));
            eprintln!("ns: passed over #{unit}, which waits for an approval: {why}");
            self.unapproved.insert(unit, why.to_string());
        }
    }

    /// Says which ready units are passed over for an area, each once until what it waits for
    /// changes.
    fn passed_over_say(&mut self, passed_over: BTreeMap<u64, Vec<areas::Wait>>) {
        for (unit, waits) in &passed_over {
            if self.passed_over.get(unit) != Some(waits) {
                println!(
                    "{}",
                    json!({ "unit": unit, "waits_for_areas": areas::waits_json(waits) })
                );
                eprintln!(
                    "ns: passed over #{unit} for {}",
                    areas::waits_describe(waits)
                );
            }
        }
        self.passed_over = passed_over;
    }

    fn note(&mut self, unit: u64, source: &Source) {
        match source {
            // One an approval covers already goes as far as its merge lets it.
            Source::First | Source::Merged => {
                self.for_merge.insert(unit);
            }
            Source::Queue => {}
        }
        self.units.insert(unit);
        self.running.insert(unit);
    }
}

/// What the night can do next.
enum Step {
    /// Look again at once: a unit was started, or the one chosen is run by someone else now.
    Again,
    /// Its own units have every place, so one has to end before another is chosen.
    Full,
    /// A unit is there to start, and there is no place for it.
    Waits(Wait),
    NoneReady,
}

/// Starts the units the night runs first, then the ready units, each as soon as `crew` has a place
/// for it, until none is left or the night says stop, and lets those that run then finish. It
/// prints how each ended with the night's running tokens, and returns how many did not end well.
/// Before each ready unit it asks `merged` which units a person merged since their run ended, and
/// runs each of those first, once a night, so a merge made during the night is graded and its
/// workspace pruned before the next unit starts. When no unit is ready before the deadline, it
/// waits `limits.poll`, asks `look` to triage what was filed meanwhile, and looks again; `look`
/// gives how many could not be triaged. Each unit run from the queue that was not ready at the
/// start is added to `became_ready`. A unit that got stuck because a state kept going wrong counts
/// toward `streak`, in the order the units end, which also stops the night once it is reached.
/// An error stops the night as well, and is returned once every unit has ended.
#[allow(clippy::too_many_arguments)]
fn units_run(
    forge: &dyn Forge,
    os: &dyn Os,
    root: &Path,
    limits: &Night,
    streak: &mut Streak,
    merged: &mut dyn FnMut() -> Result<Vec<u64>>,
    look: &mut dyn FnMut(&mut Streak) -> Result<usize>,
    crew: &mut dyn Crew,
    became_ready: &mut Vec<u64>,
) -> Result<usize> {
    let mut failed = 0;
    let mut tokens = Sum::default();
    let mut started = Started::default();
    // Said once, until it changes.
    let mut said: Option<Wait> = None;
    // Set when the night starts no other unit, whatever else would let it.
    let mut closed = false;
    let mut broken = None;
    loop {
        let mut open = !closed
            && limits.max_units.is_none_or(|max| started.units.len() < max)
            && !streak.reached()
            && os::runner_stop_requested().is_none();
        if open && limits.deadline.is_some_and(|at| os.time_now() >= at) {
            println!("{}", json!({ "stopped": "until" }));
            closed = true;
            open = false;
        }
        if !open && started.running.is_empty() {
            break;
        }
        let mut go_on = || -> Result<Option<UnitEnd>> {
            if !open {
                return Ok(Some(crew.end_wait()));
            }
            // How it ended may be a reason to start no other.
            if let Some(end) = crew.end_find() {
                return Ok(Some(end));
            }
            let step = unit_next(
                forge,
                root,
                limits,
                merged,
                crew,
                &mut started,
                became_ready,
            )?;
            match step {
                Step::Again => {
                    said = None;
                    Ok(None)
                }
                // Only an end of its own unit can free a place, and it is told of that.
                Step::Full => Ok(Some(crew.end_wait())),
                Step::Waits(wait) => {
                    place_wait(os, crew, limits, &started.running, &mut said, wait)
                }
                Step::NoneReady => {
                    let Some(at) = limits.deadline else {
                        // What runs may unblock another unit when it ends.
                        return if started.running.is_empty() {
                            closed = true;
                            Ok(None)
                        } else {
                            Ok(Some(crew.end_wait()))
                        };
                    };
                    let now = os.time_now();
                    let wait = (at - now).to_std().unwrap_or_default().min(limits.poll);
                    let next_look = now + chrono::Duration::from_std(wait)?;
                    println!("{}", json!({ "idle": next_look.to_rfc3339() }));
                    eprintln!(
                        "ns: no unit is ready; looking again at {}",
                        next_look.format("%H:%M:%S")
                    );
                    let end = pause(os, crew, wait)?;
                    if end.is_none() && os::runner_stop_requested().is_none() && os.time_now() < at
                    {
                        failed += look(streak)?;
                    }
                    Ok(end)
                }
            }
        };
        let end = match go_on() {
            Ok(end) => end,
            Err(e) => {
                closed = true;
                broken.get_or_insert(e);
                None
            }
        };
        let Some(end) = end else {
            continue;
        };
        started.running.remove(&end.unit);
        if end_settle(forge, root, streak, &mut tokens, &mut failed, &end) == Offered::Unclaimed {
            closed = true;
        }
    }
    match broken {
        Some(e) => Err(e),
        None => Ok(failed),
    }
}

/// Whether units of `own`, the night's, have every place, so none is kept or taken by another.
fn own_only(wait: &Wait, own: &HashSet<u64>) -> bool {
    match wait {
        Wait::Place { running, ahead } => {
            ahead.is_empty() && running.iter().all(|u| own.contains(u))
        }
        Wait::Disk { .. } => false,
    }
}

/// Waits, for the reason `wait`, with the unit the night chose, and prints each reason not in
/// `said`. It ends when the night is to choose again: there may be a place, a unit of `own` ended,
/// which it returns, the runner was asked to stop, the deadline came, or `limits.poll` passed, as
/// the unit may not be ready any more. Only the places are looked at meanwhile, not the forge.
fn place_wait(
    os: &dyn Os,
    crew: &mut dyn Crew,
    limits: &Night,
    own: &HashSet<u64>,
    said: &mut Option<Wait>,
    mut wait: Wait,
) -> Result<Option<UnitEnd>> {
    let began = os.time_now();
    loop {
        if !said.as_ref().is_some_and(|s| s.same_news(&wait)) {
            println!("{}", wait.event());
            eprintln!("ns: the next unit waits: {}", wait.describe());
            *said = Some(wait);
        }
        let end = pause(os, crew, places::POLL)?;
        let now = os.time_now();
        if end.is_some()
            || os::runner_stop_requested().is_some()
            || limits.deadline.is_some_and(|at| now >= at)
            || (now - began).to_std().unwrap_or_default() >= limits.poll
        {
            return Ok(end);
        }
        let Some(still) = crew.wait_find(own)? else {
            return Ok(None);
        };
        wait = still;
    }
}

/// Starts the next unit of the night, if there is one and a place for it.
fn unit_next(
    forge: &dyn Forge,
    root: &Path,
    limits: &Night,
    merged: &mut dyn FnMut() -> Result<Vec<u64>>,
    crew: &mut dyn Crew,
    started: &mut Started,
    became_ready: &mut Vec<u64>,
) -> Result<Step> {
    let wait = crew.wait_find(&started.running)?;
    if wait.as_ref().is_some_and(|w| own_only(w, &started.running)) {
        return Ok(Step::Full);
    }
    let busy = crew.units_busy()?;
    let free = |n: &u64| !busy.contains(n);
    let ran = |n: &u64| started.units.contains(n);
    // Only a unit from the queue starts for the first time, and takes its areas.
    let mut open = Vec::new();
    let first = limits.first.iter().copied().find(|n| !ran(n) && free(n));
    let next = match first {
        Some(unit) => Some((unit, Source::First)),
        None => {
            let merge = |n: &u64| !started.for_merge.contains(n) && free(n);
            match merged()?.into_iter().find(merge) {
                Some(unit) => Some((unit, Source::Merged)),
                None => {
                    // Read again: triage and the units just run change what is ready and what is
                    // blocked.
                    open = forge.unit_list(root)?;
                    let blockers = blockers_read(forge, root, &open);
                    let taken = crew.areas_taken(&open)?;
                    let plan = auto::plan(&open, &blockers, &limits.filter, &taken);
                    let passed_over = plan
                        .passed_over
                        .into_iter()
                        .map(|(u, waits)| (u.number, waits))
                        .filter(|(n, _)| !ran(n) && free(n))
                        .collect();
                    let ready: Vec<&forge::Unit> = plan
                        .queue
                        .into_iter()
                        .filter(|u| !ran(&u.number) && free(&u.number))
                        .collect();
                    started.passed_over_say(passed_over);
                    // Only those before the one that runs are asked about, each look anew.
                    let mut next = None;
                    for unit in ready {
                        match approval_waits_find(forge, root, unit) {
                            Some(why) => started.unapproved_say(unit.number, &why),
                            None => {
                                next = Some((unit.number, Source::Queue));
                                break;
                            }
                        }
                    }
                    next
                }
            }
        }
    };
    let Some((unit, source)) = next else {
        return Ok(Step::NoneReady);
    };
    // Only now, so a night with nothing to start does not wait for a place.
    if let Some(wait) = wait {
        return Ok(Step::Waits(wait));
    }
    match crew.unit_start(unit, &open)? {
        Start::Started => {
            // Only one from the queue can have become ready.
            if matches!(source, Source::Queue) && !limits.ready_at_start.contains(&unit) {
                became_ready.push(unit);
            }
            started.note(unit, &source);
            Ok(Step::Again)
        }
        Start::Waits(wait) => Ok(Step::Waits(wait)),
        Start::Busy => Ok(Step::Again),
    }
}

/// Waits for `wait`, or until a unit of `crew` ended, which it returns, or the runner was asked to
/// stop. In steps, so either ends the wait.
fn pause(os: &dyn Os, crew: &mut dyn Crew, wait: Duration) -> Result<Option<UnitEnd>> {
    let mut left = wait;
    loop {
        if let Some(end) = crew.end_find() {
            return Ok(Some(end));
        }
        if left.is_zero() || os::runner_stop_requested().is_some() {
            return Ok(None);
        }
        let step = left.min(Duration::from_secs(1));
        if let Err(e) = os.sleep(step) {
            if os::stopped_of(&e).is_some() {
                return Ok(None);
            }
            return Err(e);
        }
        left -= step;
    }
}

/// Whether a unit ended because no one claimed its offer before the night's time to stop.
#[derive(PartialEq)]
enum Offered {
    Unclaimed,
    ClaimedOrNone,
}

/// Counts how a unit ended toward `streak` and `failed`, and prints its line.
fn end_settle(
    forge: &dyn Forge,
    root: &Path,
    streak: &mut Streak,
    tokens: &mut Sum,
    failed: &mut usize,
    end: &UnitEnd,
) -> Offered {
    let unit = end.unit;
    let mut unclaimed = None;
    match &end.ended {
        // A person or the runner's stop stopped it: the unit did not go wrong.
        Err(e) if os::stopped_of(e).is_some() => {
            eprintln!("ns: unit {unit}: {e:#}");
            streak.record(unit, false);
        }
        // The night ended with its offer unclaimed: the unit keeps its state and the streak is
        // not touched.
        Err(e) if harness::unclaimed_of(e).is_some() => {
            eprintln!("ns: unit {unit}: {e:#}");
            unclaimed = harness::unclaimed_of(e).map(|u| u.offer.clone());
        }
        // A person changed its spec or its plan, which waits for them now.
        Err(e) if waits_of(e).is_some() => {
            eprintln!("ns: unit {unit}: {e:#}");
            streak.record(unit, false);
        }
        Err(e) => {
            eprintln!("ns: unit {unit}: {e:#}");
            *failed += 1;
            streak.error_record(unit, e, end.went_wrong);
        }
        Ok(()) => streak.record(unit, false),
    }
    let status: Vec<String> = forge
        .unit_get(root, unit)
        .map(|u| u.labels)
        .unwrap_or_default()
        .into_iter()
        .filter(|l| l.starts_with(auto::STATE_PREFIX))
        .collect();
    // A unit that never got as far as a change request has none.
    let change_request = workspace::locate(root, &unit.to_string())
        .ok()
        .and_then(|w| forge.change_request_get(root, &w.branch).ok().flatten())
        .map(|cr| cr.url);
    println!(
        "{}",
        unit_line(
            unit,
            &end.ended,
            tokens,
            &end.tokens,
            &status,
            change_request.as_deref(),
        )
    );
    match unclaimed {
        Some(offer) => {
            println!("{}", json!({ "stopped": "until", "offer": offer }));
            Offered::Unclaimed
        }
        None => Offered::ClaimedOrNone,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::process::Command;

    use chrono::{Duration as Span, TimeZone};

    use super::*;
    use crate::forge::{ChangeRequest, Checks, Unit};
    use crate::os::Finished;

    /// Ready units 1, 2 and 3, and nothing else. The forge says an open unit 99 blocks each unit
    /// in `blocked`.
    #[derive(Default)]
    struct Ready {
        blocked: &'static [u64],
        /// Whether the forge fails to give a unit back.
        get_fails: bool,
        /// Labels that replace a unit's, by number. A number above 3 is a unit of its own.
        labels: RefCell<HashMap<u64, Vec<String>>>,
    }

    impl Ready {
        fn label(&self, unit: u64, label: &str) {
            self.labels.borrow_mut().insert(unit, vec![label.into()]);
        }
    }

    impl Forge for Ready {
        fn repository_is_private(&self, _: &Path) -> Result<bool> {
            unreachable!()
        }
        fn guarded_get(&self) -> crate::containment::Guarded {
            unreachable!()
        }
        fn milestones_list(&self, _: &Path) -> Result<Vec<String>> {
            unreachable!()
        }
        fn change_request_merge_read(&self, _: &[String]) -> Option<crate::forge::MergeAsked> {
            unreachable!()
        }
        fn command_only_reads(&self, _: &[String]) -> bool {
            unreachable!()
        }
        fn repository_variable(&self) -> &'static str {
            unreachable!()
        }
        fn change_request_checks_list(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestPlace,
            _: chrono::DateTime<chrono::Local>,
        ) -> Result<crate::forge::ChecksStand> {
            unreachable!()
        }
        fn change_request_checks_required(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestPlace,
        ) -> Result<Vec<String>> {
            unreachable!()
        }
        fn change_request_action_sure(&self, _: &Path, _: &[String]) -> bool {
            unreachable!()
        }
        fn change_request_action_read(
            &self,
            _: &[String],
        ) -> Option<crate::forge::ChangeRequestAction> {
            unreachable!()
        }
        fn change_request_see(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestPlace,
        ) -> Result<crate::forge::ChangeRequestSeen> {
            unreachable!()
        }
        fn base_files_read(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestSeen,
            _: &[&str],
        ) -> Result<Vec<crate::vcs::Committed>> {
            unreachable!()
        }
        fn change_request_files_list(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestSeen,
        ) -> Result<Vec<String>> {
            unreachable!()
        }
        fn change_request_find(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestName,
        ) -> Result<crate::forge::HeadAndLabels> {
            unreachable!()
        }
        fn remote_served(&self, _: &str) -> bool {
            unreachable!()
        }
        fn merge_queue_exists(&self, _: &Path, _: &str) -> Result<bool> {
            unreachable!()
        }
        fn repository_name_get(&self, _: &Path) -> Result<String> {
            unreachable!()
        }
        fn origin_problem(&self, _: &Path, _: Option<&str>) -> Option<String> {
            unreachable!()
        }
        fn default_branch_get(&self, _: &Path) -> Result<String> {
            unreachable!()
        }
        fn branch_checks_missing(&self, _: &Path, _: &str, _: &[&str]) -> Result<Vec<String>> {
            unreachable!()
        }
        fn branch_checks_require(
            &self,
            _: &Path,
            _: &str,
            _: &[&str],
        ) -> Result<crate::forge::ChecksRequired> {
            unreachable!()
        }
        fn login_get(&self, _: &Path) -> Result<String> {
            unreachable!()
        }
        fn unit_blocker_add(&self, _: &Path, _: u64, _: u64) -> Result<()> {
            unreachable!()
        }
        fn unit_parent_set(&self, _: &Path, _: u64, _: u64) -> Result<()> {
            unreachable!()
        }
        fn unit_blockers_list(&self, _: &Path, number: u64) -> Result<Vec<u64>> {
            Ok(if self.blocked.contains(&number) {
                vec![99]
            } else {
                Vec::new()
            })
        }
        fn unit_create(&self, _: &Path, _: &str, _: &str, _: &[String]) -> Result<u64> {
            unreachable!()
        }
        fn unit_filed_list(&self, _: &Path, _: i64) -> Result<Vec<crate::forge::Filed>> {
            unreachable!()
        }
        fn unit_dismissed_list(&self, _: &Path) -> Result<Vec<Unit>> {
            unreachable!()
        }
        fn unit_list(&self, _: &Path) -> Result<Vec<Unit>> {
            let labels = self.labels.borrow();
            let mut numbers: Vec<u64> = (1..=3).chain(labels.keys().copied()).collect();
            numbers.sort();
            numbers.dedup();
            Ok(numbers
                .into_iter()
                .map(|number| Unit {
                    number,
                    title: String::new(),
                    body: String::new(),
                    labels: labels
                        .get(&number)
                        .cloned()
                        .unwrap_or_else(|| vec![auto::READY.into()]),
                    milestone: None,
                    native_type: None,
                    from_team: true,
                    url: String::new(),
                    closed: false,
                })
                .collect())
        }
        fn unit_get(&self, _: &Path, number: u64) -> Result<Unit> {
            if self.get_fails {
                anyhow::bail!("rate limited");
            }
            Ok(Unit {
                number,
                title: String::new(),
                body: String::new(),
                labels: Vec::new(),
                milestone: None,
                native_type: None,
                from_team: true,
                url: String::new(),
                closed: false,
            })
        }
        fn unit_types_list(&self, _: &Path) -> Result<Vec<String>> {
            unreachable!()
        }
        fn unit_type_set(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn labels_list(&self, _: &Path) -> Result<Vec<crate::forge::Label>> {
            unreachable!()
        }
        fn label_create(&self, _: &Path, _: &str, _: &str) -> Result<()> {
            unreachable!()
        }
        fn label_rename(&self, _: &Path, _: &str, _: &str) -> Result<()> {
            unreachable!()
        }
        fn label_describe(&self, _: &Path, _: &str, _: &str) -> Result<()> {
            unreachable!()
        }
        fn unit_labels_set(&self, _: &Path, _: u64, _: &[String], _: &[String]) -> Result<()> {
            unreachable!()
        }
        /// Each unit may skip its spec.
        fn unit_comments_list(
            &self,
            root: &Path,
            number: u64,
        ) -> Result<Vec<crate::forge::Comment>> {
            let unit = self
                .unit_list(root)?
                .into_iter()
                .find(|u| u.number == number);
            Ok(vec![crate::forge::Comment {
                id: number,
                author: String::new(),
                at: 0,
                changed_at: 0,
                body: crate::record_approval::intent_cleared_line(&unit.unwrap()),
                from_team: true,
            }])
        }
        fn unit_comment_add(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn unit_comment_set(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn unit_assignee_add(&self, _: &Path, _: u64) -> Result<()> {
            unreachable!()
        }
        fn unit_close(&self, _: &Path, _: u64) -> Result<()> {
            unreachable!()
        }
        fn change_request_assignee_add(&self, _: &Path, _: u64) -> Result<()> {
            unreachable!()
        }
        fn change_request_title_set(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn change_request_body_set(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn file_url_get(&self, _: &Path, _: &str, _: &str) -> Result<String> {
            unreachable!()
        }
        fn change_request_label_add(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn change_request_label_remove(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn change_request_own_list(&self, _: &Path, _: &str) -> Result<Vec<ChangeRequest>> {
            Ok(Vec::new())
        }
        fn change_request_by_commit(
            &self,
            _: &Path,
            _: &str,
        ) -> Result<Option<crate::forge::CameFrom>> {
            unreachable!()
        }
        fn change_request_create(
            &self,
            _: &Path,
            _: &str,
            _: u64,
            _: &str,
            _: &str,
            _: &[String],
        ) -> Result<ChangeRequest> {
            unreachable!()
        }
        fn change_request_checks_get(&self, _: &Path, _: u64) -> Result<Checks> {
            unreachable!()
        }
        fn change_request_checks_rerun(&self, _: &Path, _: u64) -> Result<crate::forge::Rerun> {
            unreachable!()
        }
        fn change_request_checks_output(&self, _: &Path, _: u64) -> Result<String> {
            unreachable!()
        }
        fn approvers_list(&self, _: &Path) -> Result<Vec<String>> {
            unreachable!()
        }
        fn change_request_approvals_get(
            &self,
            _: &Path,
            _: u64,
            _: &str,
        ) -> Result<forge::ApprovalsGiven> {
            unreachable!()
        }
        fn change_request_merge(&self, _: &Path, _: u64, _: &str) -> Result<crate::forge::Merge> {
            unreachable!()
        }
        fn release_download(&self, _: &str, _: &str, _: &[&str], _: &Path) -> Result<()> {
            unreachable!()
        }
    }

    /// A crew with one place that runs each unit to its end as it is started.
    struct Inline<'a> {
        run_unit: &'a mut dyn FnMut(u64) -> (Result<()>, Sum),
        went_wrong: &'a mut dyn FnMut(u64) -> bool,
        ended: Option<UnitEnd>,
    }

    impl Crew for Inline<'_> {
        fn wait_find(&self, _: &HashSet<u64>) -> Result<Option<Wait>> {
            Ok(self.ended.as_ref().map(|end| Wait::Place {
                running: vec![end.unit],
                ahead: Vec::new(),
            }))
        }
        fn units_busy(&self) -> Result<Vec<u64>> {
            Ok(Vec::new())
        }
        fn areas_taken(&self, _: &[Unit]) -> Result<Taken> {
            Ok(Taken::default())
        }
        fn unit_start(&mut self, unit: u64, _: &[Unit]) -> Result<Start> {
            let (ended, tokens) = (self.run_unit)(unit);
            self.ended = Some(UnitEnd {
                unit,
                went_wrong: ended.is_err() && (self.went_wrong)(unit),
                ended,
                tokens,
            });
            Ok(Start::Started)
        }
        fn end_find(&mut self) -> Option<UnitEnd> {
            self.ended.take()
        }
        fn end_wait(&mut self) -> UnitEnd {
            self.ended.take().unwrap()
        }
    }

    /// `units_run` with one place and `run_unit` to run a unit in it.
    #[allow(clippy::too_many_arguments)]
    fn units_run(
        forge: &dyn Forge,
        os: &dyn Os,
        root: &Path,
        limits: &Night,
        streak: &mut Streak,
        merged: &mut dyn FnMut() -> Result<Vec<u64>>,
        look: &mut dyn FnMut(&mut Streak) -> Result<usize>,
        run_unit: &mut dyn FnMut(u64) -> (Result<()>, Sum),
        went_wrong: &mut dyn FnMut(u64) -> bool,
        became_ready: &mut Vec<u64>,
    ) -> Result<usize> {
        let mut crew = Inline {
            run_unit,
            went_wrong,
            ended: None,
        };
        super::units_run(
            forge,
            os,
            root,
            limits,
            streak,
            merged,
            look,
            &mut crew,
            became_ready,
        )
    }

    /// An operating system whose clock only moves when a test moves it.
    struct Clock(Cell<DateTime<Local>>);

    impl Os for Clock {
        fn script_commands(&self, _: &str) -> Vec<Vec<String>> {
            unreachable!()
        }
        fn disk_free(&self, _: &Path) -> Result<u64> {
            unreachable!()
        }
        fn interrupt_catch(&self) -> Result<std::sync::Arc<std::sync::atomic::AtomicBool>> {
            unreachable!()
        }
        fn stop_catch(&self) -> Result<()> {
            unreachable!()
        }
        fn process_kill(&self, _: u32) -> Result<()> {
            unreachable!()
        }
        fn runner_stop_catch(&self) -> Result<()> {
            unreachable!()
        }
        fn runner_stop(&self, _: u32, _: crate::os::RunnerStop) -> Result<()> {
            unreachable!()
        }
        fn process_stream(
            &self,
            _: Command,
            _: &[u8],
            _: Duration,
            _: Duration,
            _: &mut dyn FnMut(crate::os::Streamed) -> std::ops::ControlFlow<()>,
        ) -> Result<Finished> {
            unreachable!()
        }
        fn process_interact(&self, _: Command) -> Result<bool> {
            unreachable!()
        }
        fn process_replace(&self, _: Command) -> anyhow::Error {
            unreachable!()
        }
        fn shell_command(&self, _: &str) -> Command {
            unreachable!()
        }
        fn time_now(&self) -> DateTime<Local> {
            self.0.get()
        }
        fn sleep(&self, duration: Duration) -> Result<()> {
            self.0.set(self.0.get() + Span::from_std(duration).unwrap());
            Ok(())
        }
        fn runner_install(&self, _: &crate::os::Runner) -> Result<crate::os::Installed> {
            unreachable!()
        }
        fn runner_remove(&self, _: &Path) -> Result<bool> {
            unreachable!()
        }
        fn runner_check(&self, _: &crate::os::Runner) -> Result<crate::os::RunnerState> {
            unreachable!()
        }
    }

    fn start() -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 3, 10, 22, 0, 0)
            .earliest()
            .unwrap()
    }

    /// Runs the ready units with a clock that each unit moves on by `each`, and returns the units
    /// that were started.
    fn started(limits: Night, each: Span) -> Vec<u64> {
        let clock = Clock(Cell::new(start()));
        let started = RefCell::new(Vec::new());
        units_run(
            &Ready::default(),
            &clock,
            Path::new("."),
            &limits,
            &mut Streak::new(0),
            &mut || Ok(Vec::new()),
            &mut |_| Ok(0),
            &mut |unit| {
                started.borrow_mut().push(unit);
                clock.0.set(clock.0.get() + each);
                (Ok(()), Sum::default())
            },
            &mut |_| false,
            &mut Vec::new(),
        )
        .unwrap();
        started.into_inner()
    }

    /// A crew with several places whose units run until the test ends them, one at a time and each
    /// an hour after the last. It writes down what happened, in order.
    struct SideBySide<'a> {
        clock: &'a Clock,
        max_running: usize,
        /// A unit a person started, which runs until the time given.
        by_hand: Option<(u64, DateTime<Local>)>,
        /// The disk has less free space than a unit needs until then.
        disk_low: Option<DateTime<Local>>,
        /// The units in the order they end, each with how.
        ends: Vec<(u64, How)>,
        running: Vec<u64>,
        happened: Vec<String>,
    }

    #[derive(Clone, Copy)]
    enum How {
        Well,
        WentWrong,
        Unclaimed,
    }

    impl SideBySide<'_> {
        fn new<'a>(clock: &'a Clock, max_running: usize, ends: &[(u64, How)]) -> SideBySide<'a> {
            SideBySide {
                clock,
                max_running,
                by_hand: None,
                disk_low: None,
                ends: ends.to_vec(),
                running: Vec::new(),
                happened: Vec::new(),
            }
        }

        fn by_hand(&self) -> Option<u64> {
            let (unit, until) = self.by_hand?;
            (self.clock.time_now() < until).then_some(unit)
        }

        /// Runs a night of the ready units 1, 2 and 3, and 4 when it is one, over this crew.
        fn night(&mut self, forge: &Ready, limits: &Night, streak: &mut Streak) -> Result<usize> {
            super::units_run(
                forge,
                self.clock,
                Path::new("."),
                limits,
                streak,
                &mut || Ok(Vec::new()),
                &mut |_| Ok(0),
                self,
                &mut Vec::new(),
            )
        }
    }

    impl Crew for SideBySide<'_> {
        fn wait_find(&self, own: &HashSet<u64>) -> Result<Option<Wait>> {
            assert_eq!(own, &self.running.iter().copied().collect());
            let mut running = self.running.clone();
            running.extend(self.by_hand());
            if running.len() >= self.max_running {
                return Ok(Some(Wait::Place {
                    running,
                    ahead: Vec::new(),
                }));
            }
            let low = self.disk_low.is_some_and(|at| self.clock.time_now() < at);
            Ok(low.then_some(Wait::Disk {
                free: 5,
                needed: 20,
            }))
        }
        fn units_busy(&self) -> Result<Vec<u64>> {
            Ok(self.by_hand().into_iter().collect())
        }
        fn areas_taken(&self, _: &[Unit]) -> Result<Taken> {
            Ok(Taken::default())
        }
        fn unit_start(&mut self, unit: u64, _: &[Unit]) -> Result<Start> {
            self.running.push(unit);
            self.happened.push(format!("start {unit}"));
            Ok(Start::Started)
        }
        fn end_find(&mut self) -> Option<UnitEnd> {
            None
        }
        fn end_wait(&mut self) -> UnitEnd {
            let (unit, how) = self.ends.remove(0);
            self.running.retain(|u| *u != unit);
            self.happened.push(format!("end {unit}"));
            self.clock.0.set(self.clock.0.get() + Span::hours(1));
            UnitEnd {
                unit,
                ended: match how {
                    How::Well => Ok(()),
                    How::WentWrong => Err(anyhow::anyhow!("stuck")),
                    How::Unclaimed => Err(harness::Unclaimed {
                        offer: format!("{unit}-build-1"),
                    }
                    .into()),
                },
                tokens: Sum::default(),
                went_wrong: matches!(how, How::WentWrong),
            }
        }
    }

    use How::{Unclaimed, Well, WentWrong};

    #[test]
    fn two_units_run_at_once_and_a_third_starts_when_one_ends() {
        let clock = Clock(Cell::new(start()));
        let mut crew = SideBySide::new(&clock, 2, &[(2, Well), (1, Well), (3, Well)]);
        crew.night(&Ready::default(), &Night::default(), &mut Streak::new(0))
            .unwrap();
        assert_eq!(
            crew.happened,
            ["start 1", "start 2", "end 2", "start 3", "end 1", "end 3"]
        );
    }

    #[test]
    fn a_unit_started_by_hand_keeps_its_place_and_the_night_fills_it_once_it_ends() {
        let clock = Clock(Cell::new(start()));
        let mut crew = SideBySide::new(&clock, 2, &[(1, Well), (2, Well), (3, Well)]);
        // It ends while unit 1 runs, and the night does not wait for the end of unit 1.
        crew.by_hand = Some((9, start() + Span::seconds(5)));
        crew.night(&Ready::default(), &Night::default(), &mut Streak::new(0))
            .unwrap();
        assert_eq!(
            crew.happened,
            ["start 1", "start 2", "end 1", "start 3", "end 2", "end 3"]
        );
    }

    #[test]
    fn a_ready_unit_that_someone_else_runs_is_passed_over() {
        let clock = Clock(Cell::new(start()));
        let mut crew = SideBySide::new(&clock, 2, &[(2, Well), (3, Well), (1, Well)]);
        crew.by_hand = Some((1, start() + Span::seconds(5)));
        crew.night(&Ready::default(), &Night::default(), &mut Streak::new(0))
            .unwrap();
        assert_eq!(crew.happened[0], "start 2");
    }

    /// Runs a night with nothing ready over `crew`, until `deadline`. Returns how many times it
    /// looked for new units.
    fn nothing_ready(crew: &mut SideBySide, deadline: Option<DateTime<Local>>) -> usize {
        let forge = Ready::default();
        for unit in 1..=3 {
            forge.label(unit, crate::status::WAIT);
        }
        let limits = Night {
            deadline,
            poll: Duration::from_secs(300),
            ..Night::default()
        };
        let mut looks = 0;
        super::units_run(
            &forge,
            crew.clock,
            Path::new("."),
            &limits,
            &mut Streak::new(0),
            &mut || Ok(Vec::new()),
            &mut |_| {
                looks += 1;
                Ok(0)
            },
            crew,
            &mut Vec::new(),
        )
        .unwrap();
        assert!(crew.happened.is_empty(), "{:?}", crew.happened);
        looks
    }

    #[test]
    fn a_night_with_nothing_ready_ends_at_once_while_a_unit_started_by_hand_runs() {
        let clock = Clock(Cell::new(start()));
        let mut crew = SideBySide::new(&clock, 1, &[]);
        crew.by_hand = Some((9, start() + Span::hours(2)));
        assert_eq!(nothing_ready(&mut crew, None), 0);
        assert_eq!(clock.0.get(), start());
    }

    #[test]
    fn a_night_with_nothing_ready_ends_at_once_while_the_disk_is_low() {
        let clock = Clock(Cell::new(start()));
        let mut crew = SideBySide::new(&clock, 1, &[]);
        crew.disk_low = Some(start() + Span::hours(2));
        assert_eq!(nothing_ready(&mut crew, None), 0);
        assert_eq!(clock.0.get(), start());
    }

    #[test]
    fn a_night_looks_for_new_units_until_its_deadline_whatever_place_or_disk_there_is() {
        let until = start() + Span::hours(2);
        for (by_hand, disk_low) in [(Some((9, until)), None), (None, Some(until))] {
            let clock = Clock(Cell::new(start()));
            let mut crew = SideBySide::new(&clock, 1, &[]);
            (crew.by_hand, crew.disk_low) = (by_hand, disk_low);
            // Every five minutes, and not at the deadline.
            let looks = nothing_ready(&mut crew, Some(start() + Span::hours(1)));
            assert_eq!(looks, 11);
        }
    }

    /// Runs a night over `crew` that starts one unit and chooses again every five minutes.
    /// Returns when it chose.
    fn one_unit_chosen(crew: &mut SideBySide, forge: &Ready) -> Vec<DateTime<Local>> {
        let clock = crew.clock;
        let limits = Night {
            max_units: Some(1),
            deadline: Some(start() + Span::hours(1)),
            poll: Duration::from_secs(300),
            ..Night::default()
        };
        let mut chosen = Vec::new();
        super::units_run(
            forge,
            clock,
            Path::new("."),
            &limits,
            &mut Streak::new(0),
            &mut || {
                chosen.push(clock.0.get());
                // Held while it waits.
                if chosen.len() == 2 {
                    forge.label(1, crate::status::WAIT);
                }
                Ok(Vec::new())
            },
            &mut |_| Ok(0),
            crew,
            &mut Vec::new(),
        )
        .unwrap();
        chosen
    }

    #[test]
    fn the_unit_that_waits_is_chosen_again_at_each_look_and_once_it_has_a_place() {
        let clock = Clock(Cell::new(start()));
        let mut crew = SideBySide::new(&clock, 1, &[(2, Well)]);
        crew.by_hand = Some((9, start() + Span::seconds(400)));
        let chosen = one_unit_chosen(&mut crew, &Ready::default());
        assert_eq!(chosen, [0, 300, 400].map(|s| start() + Span::seconds(s)));
        assert_eq!(crew.happened, ["start 2", "end 2"]);
    }

    #[test]
    fn a_unit_that_waits_is_not_started_after_the_deadline() {
        let clock = Clock(Cell::new(start()));
        let mut crew = SideBySide::new(&clock, 1, &[]);
        crew.disk_low = Some(start() + Span::hours(2));
        one_unit_chosen(&mut crew, &Ready::default());
        assert!(crew.happened.is_empty());
        assert_eq!(clock.0.get(), start() + Span::hours(1));
    }

    #[test]
    fn an_unclaimed_offer_starts_no_other_unit_and_the_one_that_runs_finishes() {
        let clock = Clock(Cell::new(start()));
        let mut crew = SideBySide::new(&clock, 2, &[(1, Unclaimed), (2, Well)]);
        let failed = crew
            .night(&Ready::default(), &Night::default(), &mut Streak::new(1))
            .unwrap();
        assert_eq!(failed, 0);
        assert_eq!(crew.happened, ["start 1", "start 2", "end 1", "end 2"]);
    }

    #[test]
    fn max_units_counts_the_units_started_however_many_run_at_once() {
        let clock = Clock(Cell::new(start()));
        let forge = Ready::default();
        forge.label(4, auto::READY);
        let mut crew = SideBySide::new(&clock, 2, &[(1, Well), (2, Well), (3, Well)]);
        let limits = Night {
            max_units: Some(3),
            ..Night::default()
        };
        crew.night(&forge, &limits, &mut Streak::new(0)).unwrap();
        assert_eq!(
            crew.happened,
            ["start 1", "start 2", "end 1", "start 3", "end 2", "end 3"]
        );
    }

    #[test]
    fn a_unit_that_ends_well_between_two_that_went_wrong_resets_the_count() {
        let clock = Clock(Cell::new(start()));
        let forge = Ready::default();
        forge.label(4, auto::READY);
        let ends = [(1, WentWrong), (2, Well), (3, WentWrong), (4, Well)];
        let mut crew = SideBySide::new(&clock, 2, &ends);
        let mut streak = Streak::new(2);
        crew.night(&forge, &Night::default(), &mut streak).unwrap();
        assert!(!streak.reached());
        assert!(crew.happened.contains(&"start 4".to_string()));
    }

    #[test]
    fn a_streak_reached_while_a_unit_runs_starts_no_other_even_when_that_one_ends_well() {
        let clock = Clock(Cell::new(start()));
        let forge = Ready::default();
        forge.label(4, auto::READY);
        let ends = [(1, WentWrong), (2, WentWrong), (3, Well)];
        let mut crew = SideBySide::new(&clock, 2, &ends);
        let mut streak = Streak::new(2);
        assert_eq!(
            crew.night(&forge, &Night::default(), &mut streak).unwrap(),
            2
        );
        assert_eq!(
            crew.happened,
            ["start 1", "start 2", "end 1", "start 3", "end 2", "end 3"]
        );
        assert_eq!(streak.units(), [1, 2]);
    }

    #[test]
    fn after_the_deadline_both_units_that_run_finish_and_none_starts() {
        let clock = Clock(Cell::new(start()));
        let mut crew = SideBySide::new(&clock, 2, &[(1, Well), (2, Well)]);
        let limits = Night {
            deadline: Some(start() + Span::minutes(30)),
            poll: Duration::from_secs(300),
            ..Night::default()
        };
        crew.night(&Ready::default(), &limits, &mut Streak::new(0))
            .unwrap();
        assert_eq!(crew.happened, ["start 1", "start 2", "end 1", "end 2"]);
    }

    #[test]
    fn an_error_starts_no_other_unit_and_is_returned_once_those_that_run_ended() {
        let clock = Clock(Cell::new(start()));
        let mut crew = SideBySide::new(&clock, 3, &[(1, Well)]);
        let mut looks = 0;
        let err = super::units_run(
            &Ready::default(),
            &clock,
            Path::new("."),
            &Night::default(),
            &mut Streak::new(0),
            &mut || {
                looks += 1;
                if looks == 1 {
                    Ok(Vec::new())
                } else {
                    bail!("the run log is gone")
                }
            },
            &mut |_| Ok(0),
            &mut crew,
            &mut Vec::new(),
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "the run log is gone");
        assert_eq!(crew.happened, ["start 1", "end 1"]);
    }

    #[test]
    fn a_unit_that_panics_ends_as_one_that_failed() {
        let tmp = tempfile::tempdir().unwrap();
        let places = Places::read(tmp.path(), tmp.path()).unwrap();
        let areas = Areas::at(tmp.path(), true);
        let (os, ended) = (os::get(), RefCell::new(Vec::new()));
        let work = |_, _| panic!("boom");
        std::thread::scope(|scope| {
            let mut crew = Threads {
                scope,
                places: &places,
                areas: &areas,
                os: os.as_ref(),
                work: &work,
                ended: &ended,
                ends: mpsc::channel(),
            };
            assert!(matches!(crew.unit_start(1, &[]).unwrap(), Start::Started));
            let end = crew.end_wait();
            assert_eq!(
                end.ended.unwrap_err().to_string(),
                "the run of unit 1 panicked"
            );
        });
        // Its place is free again.
        assert!(places.units_busy().unwrap().is_empty());
        assert_eq!(ended.borrow().len(), 1);
    }

    #[test]
    fn a_unit_whose_area_was_taken_since_it_was_chosen_is_not_started() {
        let tmp = tempfile::tempdir().unwrap();
        let places = Places::read(tmp.path(), tmp.path()).unwrap();
        let areas = Areas::at(tmp.path(), true);
        let open = [1, 2].map(|number| Unit {
            labels: vec![auto::READY.into(), "area:cli".into()],
            ..Ready::default().unit_get(Path::new("."), number).unwrap()
        });
        let left = areas.take(&open, 1, Sharing::Refused).unwrap();
        assert!(left.is_empty());
        let (os, ended) = (os::get(), RefCell::new(Vec::new()));
        let work = |_, _| panic!("unit 2 was started");
        std::thread::scope(|scope| {
            let mut crew = Threads {
                scope,
                places: &places,
                areas: &areas,
                os: os.as_ref(),
                work: &work,
                ended: &ended,
                ends: mpsc::channel(),
            };
            assert!(matches!(crew.unit_start(2, &open).unwrap(), Start::Busy));
        });
        assert!(places.units_busy().unwrap().is_empty());
    }

    #[test]
    fn an_offer_of_a_unit_someone_else_runs_outlives_the_night() {
        let tmp = tempfile::tempdir().unwrap();
        let offers = Offers::of(tmp.path());
        for unit in [5, 6] {
            offers
                .make(&crate::offers::tests::offer(unit, "build", 1))
                .unwrap();
        }
        let _run = lock::unit_lock_take(tmp.path(), "6").unwrap();
        offers_remove(tmp.path()).unwrap();
        let left: Vec<u64> = offers.list().unwrap().iter().map(|o| o.unit).collect();
        assert_eq!(left, [6]);
    }

    #[test]
    fn units_that_overlap_each_count_only_their_own_sessions() {
        let tmp = tempfile::tempdir().unwrap();
        let transcripts = Transcripts::at(tmp.path().to_path_buf());
        let harness = harness::get();
        let keep = |unit: &str, input, output| {
            let text = transcript(input, output);
            transcripts
                .keep(unit, State::Build, text.as_bytes(), None)
                .unwrap()
        };
        // Unit 8 starts and ends while unit 7 runs.
        let (eight, seven) = kept_during(&transcripts, harness.as_ref(), 7, || {
            keep("7", 1, 2);
            let ((), eight) = kept_during(&transcripts, harness.as_ref(), 8, || {
                keep("8", 10, 20);
                keep("7", 100, 200);
            });
            eight
        });
        let counted = |sum: &Sum| (sum.known, sum.tokens.input, sum.tokens.output);
        assert_eq!(counted(&seven), (2, 101, 202));
        assert_eq!(counted(&eight), (1, 10, 20));
        let ended = [(8, eight), (7, seven)].map(|(unit, tokens)| summary::Ended {
            unit,
            run: summary::Run::Done,
            tokens,
        });
        let text = night_text(&Ready::default(), ended.into(), None);
        assert!(text.contains("input 111, output 222"), "{text}");
        assert!(
            text.contains("- #7\n  Tokens: input 101, output 202"),
            "{text}"
        );
        assert!(
            text.contains("- #8\n  Tokens: input 10, output 20"),
            "{text}"
        );
    }

    #[test]
    fn no_unit_is_started_after_the_deadline_and_the_one_running_finishes() {
        let limits = Night {
            first: Vec::new(),
            max_units: None,
            deadline: Some(start() + Span::hours(1)),
            ..Night::default()
        };
        // Unit 2 starts at 22:30:30, before the deadline, and ends at 23:01, after it. Unit 3 never
        // starts.
        let started = started(limits, Span::minutes(30) + Span::seconds(30));
        assert_eq!(started, [1, 2]);
    }

    #[test]
    fn the_queue_of_the_night_holds_only_what_matches_its_filter() {
        let forge = Ready::default();
        forge
            .labels
            .borrow_mut()
            .insert(2, vec![auto::READY.into(), "area:cli".into()]);
        let started = RefCell::new(Vec::new());
        units_run(
            &forge,
            &Clock(Cell::new(start())),
            Path::new("."),
            &Night {
                filter: Filter {
                    labels: vec!["area:cli".into()],
                    ..Filter::default()
                },
                ..Night::default()
            },
            &mut Streak::new(0),
            &mut || Ok(Vec::new()),
            &mut |_| Ok(0),
            &mut |unit| {
                started.borrow_mut().push(unit);
                (Ok(()), Sum::default())
            },
            &mut |_| false,
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(started.into_inner(), [2]);
    }

    #[test]
    fn a_unit_filed_during_the_night_is_not_triaged_when_the_filter_rules_it_out() {
        let forge = Ready::default();
        forge.label(4, auto::NEEDS_TRIAGE);
        let mut tried = HashSet::new();
        let filter = Filter {
            milestone: Some("v1".into()),
            ..Filter::default()
        };
        triage_new(&forge, Path::new("."), &filter, &mut tried, &mut |units| {
            panic!("triaged {units:?}")
        })
        .unwrap();
        assert!(tried.is_empty());
    }

    #[test]
    fn the_first_units_run_before_the_queue_and_count_toward_max_units() {
        let started = RefCell::new(Vec::new());
        units_run(
            &Ready::default(),
            &Clock(Cell::new(start())),
            Path::new("."),
            &Night {
                first: vec![7, 2],
                max_units: Some(3),
                deadline: None,
                ..Night::default()
            },
            &mut Streak::new(0),
            &mut || Ok(Vec::new()),
            &mut |_| Ok(0),
            &mut |unit| {
                started.borrow_mut().push(unit);
                (Ok(()), Sum::default())
            },
            &mut |_| false,
            &mut Vec::new(),
        )
        .unwrap();
        // Unit 2 is ready too, and is run once.
        assert_eq!(started.into_inner(), [7, 2, 1]);
    }

    #[test]
    fn a_unit_merged_after_its_run_runs_again_before_the_next_unit_and_once_a_night() {
        let started = RefCell::new(Vec::new());
        units_run(
            &Ready::default(),
            &Clock(Cell::new(start())),
            Path::new("."),
            &Night {
                first: Vec::new(),
                max_units: None,
                deadline: None,
                ..Night::default()
            },
            &mut Streak::new(0),
            // Unit 1's merge is found after its run, and its workspace is never pruned.
            &mut || {
                Ok(if started.borrow().contains(&1) {
                    vec![1]
                } else {
                    Vec::new()
                })
            },
            &mut |_| Ok(0),
            &mut |unit| {
                started.borrow_mut().push(unit);
                (Ok(()), Sum::default())
            },
            &mut |_| false,
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(started.into_inner(), [1, 1, 2, 3]);
    }

    /// Runs the ready units 1, 2 and 3 under `night`, with `merged` finding `unit` once it has run,
    /// and returns the units started.
    fn started_with_a_merge_of(unit: u64, night: Night) -> Vec<u64> {
        let started = RefCell::new(Vec::new());
        units_run(
            &Ready::default(),
            &Clock(Cell::new(start())),
            Path::new("."),
            &night,
            &mut Streak::new(0),
            // Its workspace is never pruned, so it is found after every later unit too.
            &mut || {
                Ok(if started.borrow().contains(&unit) {
                    vec![unit]
                } else {
                    Vec::new()
                })
            },
            &mut |_| Ok(0),
            &mut |unit| {
                started.borrow_mut().push(unit);
                (Ok(()), Sum::default())
            },
            &mut |_| false,
            &mut Vec::new(),
        )
        .unwrap();
        started.into_inner()
    }

    #[test]
    fn a_run_for_a_merge_does_not_count_toward_max_units() {
        let night = Night {
            first: Vec::new(),
            max_units: Some(2),
            deadline: None,
            ..Night::default()
        };
        assert_eq!(started_with_a_merge_of(1, night), [1, 1, 2]);
    }

    #[test]
    fn a_first_unit_found_merged_after_its_run_is_not_run_again() {
        let night = Night {
            first: vec![7],
            max_units: None,
            deadline: None,
            ..Night::default()
        };
        assert_eq!(started_with_a_merge_of(7, night), [7, 1, 2, 3]);
    }

    #[test]
    fn a_unit_the_forge_says_is_blocked_is_not_started() {
        let started = RefCell::new(Vec::new());
        units_run(
            &Ready {
                blocked: &[2],
                ..Ready::default()
            },
            &Clock(Cell::new(start())),
            Path::new("."),
            &Night {
                first: Vec::new(),
                max_units: None,
                deadline: None,
                ..Night::default()
            },
            &mut Streak::new(0),
            &mut || Ok(Vec::new()),
            &mut |_| Ok(0),
            &mut |unit| {
                started.borrow_mut().push(unit);
                (Ok(()), Sum::default())
            },
            &mut |_| false,
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(started.into_inner(), [1, 3]);
    }

    #[test]
    fn only_ready_units_of_the_team_are_asked_about() {
        let unit = |number, labels: &[&str], from_team| Unit {
            number,
            title: String::new(),
            body: String::new(),
            labels: labels.iter().map(|l| l.to_string()).collect(),
            milestone: None,
            native_type: None,
            from_team,
            url: String::new(),
            closed: false,
        };
        let open = [
            unit(1, &[auto::READY], true),
            unit(2, &[auto::READY], true),
            unit(3, &[], true),
            unit(4, &[auto::READY], false),
        ];
        let read = blockers_read(
            &Ready {
                blocked: &[2, 3, 4],
                ..Ready::default()
            },
            Path::new("."),
            &open,
        );
        assert_eq!(read, HashMap::from([(1, Vec::new()), (2, vec![99])]));
    }

    #[test]
    fn a_deadline_that_has_already_passed_starts_nothing() {
        let limits = Night {
            first: Vec::new(),
            max_units: None,
            deadline: Some(start() - Span::minutes(1)),
            ..Night::default()
        };
        assert!(started(limits, Span::minutes(1)).is_empty());
    }

    #[test]
    fn without_a_deadline_every_ready_unit_is_started() {
        let limits = Night {
            first: Vec::new(),
            max_units: None,
            deadline: None,
            ..Night::default()
        };
        assert_eq!(started(limits, Span::hours(9)), [1, 2, 3]);
    }

    #[test]
    fn the_deadline_and_the_count_each_stop_the_night() {
        let limits = Night {
            first: Vec::new(),
            max_units: Some(1),
            deadline: Some(start() + Span::hours(9)),
            ..Night::default()
        };
        assert_eq!(started(limits, Span::minutes(1)), [1]);
    }

    #[test]
    fn a_second_ns_auto_is_refused_by_the_lock_and_one_after_the_first_ends_is_not() {
        let tmp = tempfile::tempdir().unwrap();
        let first = night_lock(tmp.path()).unwrap();
        let err = night_lock(tmp.path()).err().unwrap();
        assert_eq!(
            err.to_string(),
            "another ns runner start is running in this repository"
        );
        drop(first);
        night_lock(tmp.path()).unwrap();
    }

    #[test]
    fn a_lock_file_left_by_a_process_that_died_does_not_block() {
        let tmp = tempfile::tempdir().unwrap();
        // A dead process holds no lock but may leave its file.
        std::fs::write(tmp.path().join("auto.lock"), "").unwrap();
        night_lock(tmp.path()).unwrap();
    }

    fn night_text(forge: &Ready, ended: Vec<summary::Ended>, stopped: Option<&str>) -> String {
        let tmp = tempfile::tempdir().unwrap();
        let date = chrono::NaiveDate::from_ymd_opt(2026, 3, 10).unwrap();
        night_write(
            forge,
            Path::new("."),
            tmp.path(),
            date,
            ended,
            &Ending {
                stopped,
                approved: &[],
                became_ready: &[],
                filter: None,
                before: Default::default(),
            },
            &|_| None,
        )
        .unwrap();
        std::fs::read_to_string(tmp.path().join("night-2026-03-10.md")).unwrap()
    }

    #[test]
    fn a_usage_limit_is_named_before_a_streak_or_an_error() {
        let ran: Result<usize> = Err(anyhow::anyhow!("boom"));
        assert_eq!(
            stopped_find(Some("limit hit"), true, 3, Some(os::RunnerStop::Now), &ran).as_deref(),
            Some("limit hit")
        );
    }

    #[test]
    fn a_streak_is_named_before_an_error() {
        let ran: Result<usize> = Err(anyhow::anyhow!("boom"));
        assert_eq!(
            stopped_find(None, true, 3, Some(os::RunnerStop::Now), &ran).as_deref(),
            Some("3 units in a row got stuck because a state kept going wrong")
        );
    }

    #[test]
    fn a_stop_of_the_runner_is_named_before_an_error() {
        let ran: Result<usize> = Err(anyhow::anyhow!("boom"));
        assert_eq!(
            stopped_find(None, false, 0, Some(os::RunnerStop::AfterUnit), &ran).as_deref(),
            Some("the runner was stopped with `ns runner stop`, once every unit it ran had ended")
        );
        assert_eq!(
            stopped_find(None, false, 0, Some(os::RunnerStop::Now), &ran).as_deref(),
            Some("the runner was stopped at once, with `ns runner stop --now`, an interrupt or a request to terminate")
        );
    }

    #[test]
    fn an_error_alone_is_the_reason_the_night_stopped() {
        let ran: Result<usize> = Err(anyhow::anyhow!("forge down").context("cannot list"));
        assert_eq!(
            stopped_find(None, false, 0, None, &ran).as_deref(),
            Some("cannot list: forge down")
        );
    }

    #[test]
    fn a_night_that_ran_out_of_units_did_not_stop_early() {
        assert_eq!(stopped_find(None, false, 0, None, &Ok(2)), None);
    }

    #[test]
    fn a_night_with_no_unit_still_writes_its_summary() {
        assert_eq!(
            night_text(&Ready::default(), Vec::new(), None),
            "# ns runner, night of 2026-03-10\n\nNo unit was ready to run.\n"
        );
    }

    #[test]
    fn a_night_that_stopped_early_says_why_in_its_summary() {
        let text = night_text(
            &Ready::default(),
            Vec::new(),
            Some("cannot read the settings"),
        );
        assert!(
            text.contains("Stopped early: cannot read the settings\n"),
            "{text}"
        );
    }

    #[test]
    fn a_unit_whose_run_failed_is_listed_stuck_with_the_error() {
        let ended = vec![
            summary::Ended {
                unit: 1,
                run: summary::Run::Done,
                tokens: Sum::default(),
            },
            summary::Ended {
                unit: 2,
                run: summary::Run::Failed("boom".into()),
                tokens: Sum::default(),
            },
        ];
        let text = night_text(&Ready::default(), ended, None);
        assert!(
            text.contains("## Merged\n\n- #1\n  Tokens: no tokens known\n"),
            "{text}"
        );
        assert!(
            text.contains("## Stuck\n\n- #2: boom\n  Tokens: no tokens known\n"),
            "{text}"
        );
    }

    fn session(path: &str) -> Session {
        Session {
            state: crate::state::State::Build,
            n: 1,
            path: path.into(),
            model: None,
            effort: None,
        }
    }

    #[test]
    fn a_unit_run_counts_only_the_sessions_kept_during_it() {
        let before = [session("7/build-1.jsonl")];
        let after = vec![session("7/build-1.jsonl"), session("7/review-1.jsonl")];
        assert_eq!(new_sessions(&before, after), [session("7/review-1.jsonl")]);
    }

    fn known(i: u64, o: u64, r: u64, w: u64) -> Sum {
        Sum {
            tokens: crate::harness::Tokens {
                input: i,
                output: o,
                cache_read: r,
                cache_write: w,
            },
            known: 1,
            unknown: 0,
        }
    }

    #[test]
    fn each_units_line_shows_the_nights_running_total_and_an_unreadable_unit_adds_nothing() {
        let unreadable = Sum {
            unknown: 1,
            ..Sum::default()
        };
        let mut night = Sum::default();
        let line = |night: &mut Sum, unit, tokens: Sum| {
            unit_line(unit, &Ok(()), night, &tokens, &[], None)
        };
        assert_eq!(
            line(&mut night, 1, known(1, 2, 3, 4)),
            json!({"unit": 1, "ok": true, "status": [], "change_request": null, "error": null,
                "tokens": {"known": 1, "unknown": 0, "input": 1, "output": 2, "cache_read": 3, "cache_write": 4}})
        );
        assert_eq!(
            line(&mut night, 2, unreadable)["tokens"],
            json!({"known": 1, "unknown": 1, "input": 1, "output": 2, "cache_read": 3, "cache_write": 4})
        );
        assert_eq!(
            line(&mut night, 3, known(10, 20, 30, 40))["tokens"],
            json!({"known": 2, "unknown": 1, "input": 11, "output": 22, "cache_read": 33, "cache_write": 44})
        );
    }

    fn transcript(input: u64, output: u64) -> String {
        format!(
            r#"{{"type":"assistant","message":{{"id":"a","model":"m","usage":{{"input_tokens":{input},"output_tokens":{output},"cache_read_input_tokens":3,"cache_creation_input_tokens":4}}}}}}"#
        )
    }

    #[test]
    fn a_run_counts_the_sessions_it_kept_and_not_those_of_earlier_nights() {
        let tmp = tempfile::tempdir().unwrap();
        let transcripts = Transcripts::at(tmp.path().to_path_buf());
        transcripts
            .keep("7", State::Build, transcript(100, 200).as_bytes(), None)
            .unwrap();
        let harness = harness::get();
        let (result, tokens) = kept_during(&transcripts, harness.as_ref(), 7, || {
            transcripts
                .keep("7", State::Review, transcript(1, 2).as_bytes(), None)
                .unwrap();
            transcripts
                .keep("7", State::Review, b"not a transcript", None)
                .unwrap();
            "ran"
        });
        assert_eq!(result, "ran");
        assert_eq!(
            tokens.json(),
            json!({"known": 1, "unknown": 1, "input": 1, "output": 2, "cache_read": 3, "cache_write": 4})
        );
    }

    #[test]
    fn sessions_that_cannot_be_listed_are_unknown_and_not_none() {
        let tmp = tempfile::tempdir().unwrap();
        // The unit's directory is a file, so listing it fails.
        std::fs::write(tmp.path().join("7"), "").unwrap();
        let transcripts = Transcripts::at(tmp.path().to_path_buf());
        let harness = harness::get();
        let (_, tokens) = kept_during(&transcripts, harness.as_ref(), 7, || ());
        assert_eq!(tokens.json(), json!({"known": 0, "unknown": 1}));
    }

    #[test]
    fn a_unit_the_forge_cannot_describe_is_not_listed_as_merged() {
        let forge = Ready {
            get_fails: true,
            ..Ready::default()
        };
        let ended = vec![summary::Ended {
            unit: 1,
            run: summary::Run::Done,
            tokens: Sum::default(),
        }];
        let text = night_text(&forge, ended, None);
        assert!(text.contains("## Merged\n\nNone\n"), "{text}");
        assert!(
            text.contains("- #1: its labels could not be read from the forge: rate limited\n  Tokens: no tokens known\n"),
            "{text}"
        );
    }

    #[derive(Clone, Copy)]
    enum End {
        Finishes,
        ChecksFail,
        WentWrong,
        Stopped,
    }

    /// Runs the ready units, each ending as the next of `ends`, and returns the units started.
    fn ended(streak: &mut Streak, ends: [End; 3]) -> Vec<u64> {
        ended_counted(streak, ends).0
    }

    /// Like [`ended`], also with how many units `units_run` counts as not ending well.
    fn ended_counted(streak: &mut Streak, ends: [End; 3]) -> (Vec<u64>, usize) {
        let limits = Night {
            first: Vec::new(),
            max_units: None,
            deadline: None,
            ..Night::default()
        };
        let clock = Clock(Cell::new(start()));
        let started = RefCell::new(Vec::new());
        let end_of = |unit: u64| ends[unit as usize - 1];
        let failed = units_run(
            &Ready::default(),
            &clock,
            Path::new("."),
            &limits,
            streak,
            &mut || Ok(Vec::new()),
            &mut |_| Ok(0),
            &mut |unit| {
                started.borrow_mut().push(unit);
                let ended = match end_of(unit) {
                    End::Finishes => Ok(()),
                    End::ChecksFail | End::WentWrong => Err(anyhow::anyhow!("stuck")),
                    End::Stopped => {
                        Err(anyhow::Error::new(os::Stopped(os::Stop::ByRequest)).context("stopped"))
                    }
                };
                (ended, Sum::default())
            },
            &mut |unit| matches!(end_of(unit), End::WentWrong),
            &mut Vec::new(),
        )
        .unwrap();
        (started.into_inner(), failed)
    }

    #[test]
    fn a_stopped_unit_between_two_that_went_wrong_ends_the_streak_and_is_not_a_failure() {
        let mut streak = Streak::new(2);
        let (started, failed) =
            ended_counted(&mut streak, [End::WentWrong, End::Stopped, End::WentWrong]);
        assert_eq!(started, [1, 2, 3]);
        assert!(!streak.reached());
        assert_eq!(streak.units(), [3]);
        assert_eq!(failed, 2);
    }

    #[test]
    fn a_usage_limit_stops_the_night_and_is_not_a_unit_that_went_wrong() {
        let mut streak = Streak::new(2);
        let started = RefCell::new(Vec::new());
        units_run(
            &Ready::default(),
            &Clock(Cell::new(start())),
            Path::new("."),
            &Night {
                first: Vec::new(),
                max_units: None,
                deadline: None,
                ..Night::default()
            },
            &mut streak,
            &mut || Ok(Vec::new()),
            &mut |_| Ok(0),
            &mut |unit| {
                started.borrow_mut().push(unit);
                (
                    Err(anyhow::Error::new(crate::harness::UsageLimit {
                        resets: None,
                    })),
                    Sum::default(),
                )
            },
            &mut |_| true,
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(started.into_inner(), [1]);
        assert!(streak.units().is_empty());
        assert!(streak.halt().is_some());
    }

    fn moved(to: State, reason: Option<Reason>, at: u64) -> Option<Move> {
        Some(Move {
            from: Some(State::Build),
            to,
            at: Some(at),
            reason,
        })
    }

    #[test]
    fn only_a_new_move_into_stuck_for_a_wrong_state_counts_as_going_wrong() {
        let wrong = || moved(State::Stuck, Some(Reason::WentWrong), 2);
        assert!(went_wrong_since(None, wrong()));
        assert!(went_wrong_since(moved(State::Review, None, 1), wrong()));
        assert!(!went_wrong_since(
            None,
            moved(State::Stuck, Some(Reason::Failed), 2)
        ));
        assert!(!went_wrong_since(None, moved(State::Done, None, 2)));
        assert!(!went_wrong_since(None, None));
        // The same move as before the run: an older night's, not this run's.
        assert!(!went_wrong_since(
            moved(State::Stuck, Some(Reason::WentWrong), 2),
            wrong()
        ));
    }

    #[test]
    fn units_that_went_wrong_in_a_row_stop_the_night_and_are_named() {
        let mut streak = Streak::new(2);
        let started = ended(&mut streak, [End::WentWrong, End::WentWrong, End::Finishes]);
        assert_eq!(started, [1, 2]);
        assert!(streak.reached());
        assert_eq!(streak.units(), [1, 2]);
    }

    #[test]
    fn a_unit_stuck_for_failing_checks_does_not_count_and_ends_the_streak() {
        let mut streak = Streak::new(2);
        let started = ended(
            &mut streak,
            [End::WentWrong, End::ChecksFail, End::WentWrong],
        );
        assert_eq!(started, [1, 2, 3]);
        assert!(!streak.reached());
    }

    #[test]
    fn a_unit_that_finishes_ends_the_streak() {
        let mut streak = Streak::new(2);
        let started = ended(&mut streak, [End::WentWrong, End::Finishes, End::WentWrong]);
        assert_eq!(started, [1, 2, 3]);
        assert!(!streak.reached());
    }

    #[test]
    fn without_a_limit_every_unit_runs_however_many_went_wrong() {
        let mut streak = Streak::new(0);
        let started = ended(&mut streak, [End::WentWrong; 3]);
        assert_eq!(started, [1, 2, 3]);
        assert!(!streak.reached());
    }

    #[test]
    fn failures_of_triage_and_of_runs_are_one_streak() {
        // Unit 9's triage session failed before the night's units ran.
        let mut streak = Streak::new(2);
        streak.record(9, true);
        let started = ended(&mut streak, [End::WentWrong, End::Finishes, End::Finishes]);
        assert_eq!(started, [1]);
        assert_eq!(streak.units(), [9, 1]);
    }

    #[test]
    fn a_streak_already_reached_starts_no_unit() {
        let mut streak = Streak::new(1);
        streak.record(9, true);
        assert!(ended(&mut streak, [End::Finishes; 3]).is_empty());
    }

    /// A night of units 1, 2 and 3, all on hold, until `deadline` an hour from the start with a
    /// look every five minutes. `look` is what each look does. Returns the units started, with
    /// the time each started, and those that became ready.
    fn idle_night(
        forge: &Ready,
        deadline: Option<DateTime<Local>>,
        look: &mut dyn FnMut(&mut Streak) -> Result<usize>,
    ) -> (Vec<(u64, DateTime<Local>)>, Vec<u64>) {
        for unit in 1..=3 {
            forge.label(unit, crate::status::WAIT);
        }
        let clock = Clock(Cell::new(start()));
        let started = RefCell::new(Vec::new());
        let mut became_ready = Vec::new();
        units_run(
            forge,
            &clock,
            Path::new("."),
            &Night {
                deadline,
                poll: Duration::from_secs(300),
                ..Night::default()
            },
            &mut Streak::new(0),
            &mut || Ok(Vec::new()),
            look,
            &mut |unit| {
                started.borrow_mut().push((unit, clock.0.get()));
                (Ok(()), Sum::default())
            },
            &mut |_| false,
            &mut became_ready,
        )
        .unwrap();
        (started.into_inner(), became_ready)
    }

    #[test]
    fn with_a_deadline_a_night_with_nothing_ready_waits_and_runs_a_unit_released_meanwhile() {
        let forge = Ready::default();
        let mut looks = 0;
        let (started, became_ready) =
            idle_night(&forge, Some(start() + Span::hours(1)), &mut |_| {
                looks += 1;
                // Released from hold during the second wait.
                if looks == 2 {
                    forge.label(2, auto::READY);
                }
                Ok(0)
            });
        assert_eq!(started, [(2, start() + Span::minutes(10))]);
        assert_eq!(became_ready, [2]);
        // It went on looking every five minutes until the deadline, which takes no look.
        assert_eq!(looks, 11);
    }

    #[test]
    fn a_unit_filed_for_triage_during_the_wait_is_triaged_once_and_run_the_same_night() {
        let forge = Ready::default();
        let mut tried = HashSet::from([9]);
        let mut triaged = Vec::new();
        let mut looks = 0;
        let (started, became_ready) =
            idle_night(&forge, Some(start() + Span::hours(1)), &mut |_| {
                looks += 1;
                if looks == 1 {
                    forge.label(4, auto::NEEDS_TRIAGE);
                    // Already given to triage tonight, which failed: it is not tried again.
                    forge.label(9, auto::NEEDS_TRIAGE);
                }
                triage_new(
                    &forge,
                    Path::new("."),
                    &Filter::default(),
                    &mut tried,
                    &mut |units| {
                        triaged.extend_from_slice(units);
                        forge.label(4, auto::READY);
                        0
                    },
                )
            });
        assert_eq!(triaged, [4]);
        assert_eq!(started, [(4, start() + Span::minutes(5))]);
        assert_eq!(became_ready, [4]);
    }

    #[test]
    fn a_wait_ends_at_the_deadline_and_takes_no_look_there() {
        let forge = Ready::default();
        for unit in 1..=3 {
            forge.label(unit, crate::status::WAIT);
        }
        let clock = Clock(Cell::new(start()));
        let looks = RefCell::new(Vec::new());
        units_run(
            &forge,
            &clock,
            Path::new("."),
            &Night {
                // Not a whole number of five-minute waits, so the last wait is cut to two minutes.
                deadline: Some(start() + Span::minutes(62)),
                poll: Duration::from_secs(300),
                ..Night::default()
            },
            &mut Streak::new(0),
            &mut || Ok(Vec::new()),
            &mut |_| {
                looks.borrow_mut().push(clock.0.get());
                Ok(0)
            },
            &mut |_| (Ok(()), Sum::default()),
            &mut |_| false,
            &mut Vec::new(),
        )
        .unwrap();
        let looks = looks.into_inner();
        assert_eq!(looks.len(), 12);
        assert_eq!(looks.last(), Some(&(start() + Span::minutes(60))));
        assert_eq!(clock.0.get(), start() + Span::minutes(62));
    }

    #[test]
    fn without_a_deadline_a_night_with_nothing_ready_ends_without_looking_again() {
        let forge = Ready::default();
        let mut looks = 0;
        let (started, became_ready) = idle_night(&forge, None, &mut |_| {
            looks += 1;
            Ok(0)
        });
        assert!(started.is_empty());
        assert!(became_ready.is_empty());
        assert_eq!(looks, 0);
    }

    #[test]
    fn a_unit_ready_when_the_night_started_did_not_become_ready_during_it() {
        let mut became_ready = Vec::new();
        units_run(
            &Ready::default(),
            &Clock(Cell::new(start())),
            Path::new("."),
            &Night {
                ready_at_start: HashSet::from([1, 3]),
                ..Night::default()
            },
            &mut Streak::new(0),
            &mut || Ok(Vec::new()),
            &mut |_| Ok(0),
            &mut |_| (Ok(()), Sum::default()),
            &mut |_| false,
            &mut became_ready,
        )
        .unwrap();
        assert_eq!(became_ready, [2]);
    }
}
