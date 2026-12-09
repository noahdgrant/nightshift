use anyhow::{bail, Result};
use clap::Args as ClapArgs;
use serde_json::json;

use crate::{forge, status, vcs};

#[derive(ClapArgs)]
#[command(after_help = "\
Labels each ready unit status:wait, so ns runner start leaves it alone until it is released. A
unit that is already held is left as it is. A unit that is not ready (in progress, stuck, waiting
for a person) is refused and left as it is, and the others go on. Prints one JSON line for each
unit, {\"unit\":..,\"status\":\"status:wait\",\"changed\":..}.

Exits 0 when every unit is held, 1 when some could not be, and 2 on a flag or value it does not
know.

Example: ns unit hold 12 13")]
pub struct HoldArgs {
    /// The units to hold back: their numbers on the forge.
    #[arg(required = true)]
    units: Vec<u64>,
}

#[derive(ClapArgs)]
#[command(after_help = "\
Labels each held unit status:ready-for-agent again, so ns runner start takes it. A unit that is
already ready is left as it is. A unit that is not held is refused and left as it is, and the
others go on. Prints one JSON line for each unit,
{\"unit\":..,\"status\":\"status:ready-for-agent\",\"changed\":..}.

Exits 0 when every unit is released, 1 when some could not be, and 2 on a flag or value it does
not know.

Example: ns unit release 12 13")]
pub struct ReleaseArgs {
    /// The units to release: their numbers on the forge.
    #[arg(required = true)]
    units: Vec<u64>,
}

/// Holds each of `args.units` back from the runner.
pub fn hold(args: HoldArgs) -> Result<()> {
    move_all(&args.units, status::WAIT, status::unit_hold)
}

/// Gives each of `args.units` back to the runner.
pub fn release(args: ReleaseArgs) -> Result<()> {
    move_all(&args.units, crate::auto::READY, status::unit_release)
}

/// Applies `step` to each unit, printing a line for each that is as asked. A unit it refuses is
/// reported on stderr and left as it was, and the others go on.
fn move_all(
    units: &[u64],
    label: &str,
    step: fn(&dyn forge::Forge, &std::path::Path, u64) -> Result<bool>,
) -> Result<()> {
    let root = vcs::get().root_find(&std::env::current_dir()?)?;
    let forge = forge::get();
    let mut failed = 0;
    for unit in units {
        match step(forge.as_ref(), &root, *unit) {
            Ok(changed) => println!(
                "{}",
                json!({ "unit": unit, "status": label, "changed": changed })
            ),
            Err(e) => {
                eprintln!("ns: {e:#}");
                failed += 1;
            }
        }
    }
    if failed > 0 {
        bail!("{failed} of {} units were not changed", units.len());
    }
    Ok(())
}
