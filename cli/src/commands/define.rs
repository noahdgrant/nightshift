use std::io::{BufRead, IsTerminal, Write};
use std::time::Duration;

use anyhow::Result;
use clap::Args as ClapArgs;
use serde_json::json;

use super::plan::planned;
use crate::{define, forge, harness, vcs};

#[derive(ClapArgs)]
pub struct Args {
    /// The unit to define: its number on the forge.
    unit: u64,
    /// How long the planning session may take before it is killed.
    #[arg(long, default_value_t = 1800)]
    harness_timeout_seconds: u64,
}

/// Works out a spec for the unit with you, records it, asks you to approve it, plans it and makes it
/// ready for the agent.
pub fn run(args: Args) -> Result<()> {
    let vcs = vcs::get();
    let root = vcs.root_find(&std::env::current_dir()?)?;
    let unit = forge::get().unit_get(&root, args.unit)?;
    let plan = define::run(
        forge::get().as_ref(),
        harness::get().as_ref(),
        vcs.as_ref(),
        &root,
        args.unit,
        Duration::from_secs(args.harness_timeout_seconds),
        &mut |spec| spec_approved(args.unit, spec),
    )?;
    let mut event = json!({ "unit": args.unit, "url": unit.url });
    event = match &plan {
        Some(plan) => planned(event, args.unit, plan),
        None => {
            event["waits_for_approval"] =
                json!("no person has approved its spec, so it is not planned");
            event["next"] = json!(format!(
                "read it with `ns unit show {0}` and approve it with `ns unit approve`, then `ns unit plan {0}`",
                args.unit
            ));
            event
        }
    };
    println!("{event}");
    Ok(())
}

/// Shows the person the spec that is on unit `number` now and asks whether they approve it. `ns` asks
/// this itself, for the session that wrote the spec could say yes for them. No terminal is no yes.
fn spec_approved(number: u64, spec: &str) -> Result<bool> {
    if !std::io::stdin().is_terminal() {
        return Ok(false);
    }
    eprint!(
        "\n{spec}\n\nThis is the spec on unit {number} now. Do you approve it? `ns` plans nothing before. [y/N] "
    );
    std::io::stderr().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(matches!(
        line.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}
