use std::time::Duration;

use anyhow::Result;
use clap::Args as ClapArgs;
use serde_json::{json, Value};

use crate::brief::Plan;
use crate::plan::Planned;
use crate::{forge, harness, plan, status, vcs};

#[derive(ClapArgs)]
pub struct Args {
    /// The unit to plan: its number on the forge.
    unit: u64,
    /// How long the session may take before it is killed and the unit is left as it was.
    #[arg(long, default_value_t = 1800)]
    harness_timeout_seconds: u64,
}

/// Plans the unit, records the plan on it and makes it ready for the agent. A unit that
/// is held, stuck or waits for something else keeps its status.
pub fn run(args: Args) -> Result<()> {
    let root = vcs::get().root_find(&std::env::current_dir()?)?;
    let plan = plan::run(
        forge::get().as_ref(),
        harness::get().as_ref(),
        &root,
        args.unit,
        Duration::from_secs(args.harness_timeout_seconds),
    )?;
    println!(
        "{}",
        planned(json!({ "unit": args.unit }), args.unit, &plan)
    );
    Ok(())
}

/// `event`, which names unit `number`, with what its plan came to, and with the status it kept and how
/// to move on from there when planning did not change it.
pub fn planned(mut event: Value, number: u64, planned: &Planned) -> Value {
    let cut = match &planned.plan {
        Plan::Slices(text) => {
            event["slices"] = json!(text);
            false
        }
        Plan::ChildUnits(text) => {
            event["child_units"] = json!(text);
            true
        }
    };
    if let Some(kept) = &planned.kept {
        event["status_kept"] = json!(kept);
        event["next"] = json!(match kept.as_str() {
            _ if cut =>
                "approve the cut in a session with `ns-sdlc-plan`, which files the child units"
                    .to_string(),
            status::WAIT => format!("`ns unit release {number}` makes it ready"),
            status::NEEDS_REPRO => format!("`ns unit troubleshoot {number}` finds the cause"),
            status::STUCK | status::WAITING_FOR_HUMAN | status::LEGACY_READY_FOR_HUMAN => format!(
                "`ns unit run {number}` goes on from where the unit is, and with `--fresh` builds it from the start by the new plan"
            ),
            _ => format!("`ns unit triage {number}` decides what happens to it next"),
        });
    }
    event
}
