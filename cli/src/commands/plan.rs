use std::time::Duration;

use anyhow::Result;
use clap::Args as ClapArgs;
use serde::Serialize;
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

pub fn run(args: Args) -> Result<()> {
    let root = vcs::get().root_find(&std::env::current_dir()?)?;
    let plan = plan::run(
        forge::get().as_ref(),
        harness::get().as_ref(),
        vcs::get().as_ref(),
        &root,
        args.unit,
        Duration::from_secs(args.harness_timeout_seconds),
    )?;
    println!("{}", planned(args.unit, None, &plan));
    Ok(())
}

#[derive(Serialize)]
struct Event<'a> {
    unit: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    slices: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    child_units: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status_kept: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    waits_for_approval: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
}

pub fn planned(number: u64, url: Option<&str>, planned: &Planned) -> Value {
    let (slices, child_units) = match &planned.plan {
        Plan::Slices(text) => (Some(text.as_str()), None),
        Plan::ChildUnits(text) => (None, Some(text.as_str())),
    };
    let kept = planned.kept.as_deref();
    let waits = planned.waits.as_ref();
    json!(Event {
        unit: number,
        url,
        slices,
        child_units,
        status_kept: kept,
        waits_for_approval: waits.map(|w| w.why.as_str()),
        // The approval comes before anything the status leads to.
        next: waits
            .map(|w| w.next.clone())
            .or_else(|| kept.map(|status| kept_next(number, status))),
    })
}

fn kept_next(number: u64, kept: &str) -> String {
    match kept {
        status::WAIT => format!("`ns unit release {number}` makes it ready"),
        status::NEEDS_REPRO => format!("`ns unit troubleshoot {number}` finds the cause"),
        status::STUCK | status::WAITING_FOR_HUMAN | status::LEGACY_READY_FOR_HUMAN => format!(
            "`ns unit run {number}` goes on from where the unit is, with `--decide` when its review ran out of rounds; `--fresh` builds it from the start by the new plan, and deletes its workspace and branch with whatever they hold"
        ),
        _ => format!("`ns unit triage {number}` decides what happens to it next"),
    }
}
