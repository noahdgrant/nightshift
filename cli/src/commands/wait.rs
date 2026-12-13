use std::time::Duration;

use anyhow::Result;
use clap::Args as ClapArgs;

use crate::notify::{Move, Start, Timeout, Units, Watch};
use crate::offers::{Offers, Status};
use crate::runlog::{self, RunLog};
use crate::vcs;

/// How often the run log is read again while nothing has happened.
const POLL: Duration = Duration::from_millis(500);

#[derive(ClapArgs)]
#[command(after_help = "\
Prints the move as one JSON line with the facts a [notify] command gets. Its fields are listed
in docs/EVENTS.md, under ns unit wait.

Exits 0 with the move, 1 with nothing printed when --timeout passed first, and 2 on a flag or
value it does not know.

Example: ns unit wait --unit 5 --on stuck,merged --timeout 3600")]
pub struct Args {
    /// Report only this unit's moves, and the night ending.
    #[arg(long, value_name = "N")]
    unit: Option<u64>,
    /// Report only these moves: stuck, waiting_for_human, merged, night_ended, offer, stopped,
    /// not_merged, waits_for_unit. All of them by default.
    #[arg(long, value_delimiter = ',', value_parser = move_parse, value_name = "MOVES")]
    on: Vec<Move>,
    /// Give up after this many seconds. Waits for ever by default.
    #[arg(long, value_name = "SECONDS")]
    timeout: Option<u64>,
    /// Also report a move logged before `ns unit wait` started, at or after this time, in seconds since
    /// the epoch.
    #[arg(long, value_name = "SECONDS")]
    since: Option<u64>,
}

fn move_parse(name: &str) -> Result<Move, String> {
    Move::parse(name).ok_or_else(|| {
        format!(
            "{name:?} is none of {}",
            Move::ALL.map(Move::name).join(", ")
        )
    })
}

/// Blocks until a unit of the repository gets stuck, waits for a person, merges, is stopped, is left unmerged or waits for a
/// unit that merges next, or the night ends, as any `ns unit run` or `ns runner start` writes it to the run log, and prints that move as one JSON
/// line. Changes nothing.
pub fn run(args: Args) -> Result<()> {
    let vcs = vcs::get();
    let root = vcs.root_find(&std::env::current_dir()?)?;
    let log = RunLog::open(vcs.as_ref(), &root)?;
    let units = args.unit.map_or(Units::All, Units::One);
    let on = if args.on.is_empty() {
        Move::ALL.to_vec()
    } else {
        args.on
    };
    let start = args.since.map_or(Start::Now, Start::Since);
    let timeout = args
        .timeout
        .map_or(Timeout::Never, |s| Timeout::After(Duration::from_secs(s)));
    let mut watch = Watch::start(&log, units, on, start)?;
    // The offers a supervisor was told of; `ns unit wait` is started again after each, and a batch
    // is logged at once.
    let state_dir = vcs.state_dir_find(&root)?;
    let told = Told::at(state_dir.join("waited-offers"));
    let offers = Offers::of(&state_dir);
    let backlog = match start {
        Start::Now => watch.offer_find(|id, times| {
            !told.has(id, times)
                && offers
                    .get(id)
                    .ok()
                    .flatten()
                    .is_some_and(|o| o.status == Status::Open)
        })?,
        Start::Since(_) => None,
    };
    let found = match backlog {
        Some(found) => Some(found),
        None => watch.next(timeout, POLL)?,
    };
    match found {
        Some(found) => {
            if found["move"] == "offer" {
                if let Some(id) = found["offer"].as_str() {
                    told.add(id, watch.offer_count(id)?)?;
                }
            }
            println!("{}", runlog::event_printed(&found));
        }
        None => std::process::exit(1),
    }
    Ok(())
}

/// The offers `ns unit wait` has printed, one a line: an id and how many times the run log held an
/// offer under it then. An id is made again, so the id alone would hide the new offer.
struct Told(std::path::PathBuf);

impl Told {
    fn at(path: std::path::PathBuf) -> Told {
        Told(path)
    }

    /// Whether the `times`th offer under `id` was printed, or a later one was.
    fn has(&self, id: &str, times: usize) -> bool {
        std::fs::read_to_string(&self.0).is_ok_and(|text| {
            text.lines()
                .filter_map(|l| l.split_once(' '))
                .any(|(told, n)| told == id && n.parse::<usize>().is_ok_and(|n| n >= times))
        })
    }

    fn add(&self, id: &str, times: usize) -> Result<()> {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.0)?;
        writeln!(file, "{id} {times}")?;
        Ok(())
    }
}
