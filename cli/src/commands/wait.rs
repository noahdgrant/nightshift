use std::time::Duration;

use anyhow::Result;
use clap::Args as ClapArgs;

use crate::notify::{Move, Start, Timeout, Units, Watch};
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
    /// Report only these moves: stuck, waiting_for_human, merged, night_ended, offer. All of
    /// them by default.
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

/// Blocks until a unit of the repository gets stuck, waits for a person or merges, or the night
/// ends, as any `ns unit run` or `ns runner start` writes it to the run log, and prints that move as one JSON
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
    match watch.next(timeout, POLL)? {
        Some(found) => println!("{}", runlog::event_printed(&found)),
        None => std::process::exit(1),
    }
    Ok(())
}
