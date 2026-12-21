use std::path::Path;

use anyhow::{bail, Result};
use clap::Args as ClapArgs;
use serde_json::json;

use crate::lock::Holder;
use crate::offers::Offers;
use crate::{lock, os, places, vcs};

#[derive(ClapArgs)]
#[command(after_help = "\
Asks the ns unit run, ns runner start, ns unit grade or ns workspace prune that runs the unit
to stop it, and leaves the other units that process runs alone. It kills the unit's harness session at once, prints
{\"unit\":..,\"stopped\":\"by_request\",\"state\":..} and ends it. A run labels the unit
status:waiting-for-human, and ns unit run <unit> resumes it in that state; a stopped grading keeps
the unit's workspace, and ns unit grade <unit> grades it again. The unit's offer of a supervised
run is removed, so ns session start and ns session end of it are turned down. An ns unit run that
still waits for a place ends too, and leaves the unit as it was.
Prints {\"unit\":..,\"pid\":..}, the process asked to stop, as one JSON line.

Exits 0 once the stop is asked, 1 when no process is running the unit, and 2 on a flag or value
it does not know.

Example: ns unit stop 5")]
pub struct Args {
    /// The unit to stop: its number on the forge.
    unit: u64,
}

/// Asks the process that holds the unit's lock to stop the unit. Changes nothing when none does.
pub fn run(args: Args) -> Result<()> {
    let vcs = vcs::get();
    let root = vcs.root_find(&std::env::current_dir()?)?;
    let unit = args.unit.to_string();
    // The lock, not a pid left in its file, says whether a process runs the unit, or waits to.
    let state_dir = vcs.state_dir_find(&root)?;
    let running = lock::lock_holder(&state_dir, &lock::unit_lock_name(&unit));
    let holder = match running {
        Some(holder) => holder,
        None => match places::waiting_holder(&state_dir, args.unit)? {
            Some(holder) => holder,
            None => bail!("no process is running unit {unit}, so nothing was stopped; `ns unit list` shows the units that run"),
        },
    };
    unit_stop(&state_dir, args.unit, holder)?;
    println!("{}", json!({ "unit": args.unit, "pid": holder.pid }));
    Ok(())
}

/// Asks `holder` to stop `unit`, and removes the offer the unit waits on.
pub fn unit_stop(state_dir: &Path, unit: u64, holder: Holder) -> Result<()> {
    lock::unit_stop_ask(os::get().as_ref(), state_dir, &unit.to_string(), holder)?;
    // After the stop is asked, so the run does not take a removed offer for a session gone wrong.
    Offers::of(state_dir).unit_remove(unit)?;
    Ok(())
}
