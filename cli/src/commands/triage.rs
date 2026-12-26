use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Result};
use clap::Args as ClapArgs;
use serde_json::json;

use crate::auto::Streak;
use crate::forge::Forge;
use crate::harness::{Harness, Sessions};
use crate::manifest::{self, Place};
use crate::vcs::Vcs;
use crate::{auto, forge, harness, os, triage, vcs};

#[derive(ClapArgs)]
pub struct Args {
    /// The unit to triage: its number on the forge. Without it, the units nobody has triaged.
    unit: Option<u64>,
    /// How many untriaged units to triage, oldest and highest priority first.
    #[arg(long, default_value_t = 1, conflicts_with_all = ["unit", "all"])]
    max_units: usize,
    /// Triage every untriaged unit.
    #[arg(long, conflicts_with = "unit")]
    all: bool,
    /// How long the session may take before it is killed and the unit is left as it was.
    #[arg(long, default_value_t = 1800)]
    harness_timeout_seconds: u64,
    /// The model to use, instead of the one `[model]` in `.nightshift/nightshift.toml` names.
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    model: Option<String>,
}

/// Decides what each unit needs next, and records the decision as the unit's labels. A unit that
/// cannot be triaged is reported and left as it was, and the others go on.
pub fn run(args: Args) -> Result<()> {
    let root = vcs::get().root_find(&std::env::current_dir()?)?;
    // Read here so a bad value stops `ns` before it runs anything.
    let model = manifest::model_read(&root, Place::Triage, args.model.as_deref())?;
    let (forge, harness) = (forge::get(), harness::get());
    let effort = manifest::effort_read(&root, Place::Triage, None, &*harness, model.as_deref())?;
    let units: Vec<u64> = match args.unit {
        Some(unit) => vec![unit],
        None => {
            let open = forge.unit_list(&root)?;
            let waiting = auto::plan(
                &open,
                &Default::default(),
                &Default::default(),
                &Default::default(),
            )
            .triage;
            let count = if args.all {
                waiting.len()
            } else {
                args.max_units
            };
            waiting.iter().take(count).map(|u| u.number).collect()
        }
    };
    let failed = units_triage(
        forge.as_ref(),
        harness.as_ref(),
        vcs::get().as_ref(),
        &root,
        &units,
        &Sessions {
            timeout: Duration::from_secs(args.harness_timeout_seconds),
            model: model.as_deref(),
            effort: effort.as_deref(),
        },
        &mut Streak::new(0),
    );
    if failed > 0 {
        bail!("{failed} of {} units were not triaged", units.len());
    }
    Ok(())
}

/// Triages each of `units`, printing one JSON line for each that was. A unit that cannot be
/// triaged is reported on stderr and left as it was. Returns how many could not be. A failed
/// session counts toward `streak`, and once it is reached no more units are triaged.
pub fn units_triage(
    forge: &dyn Forge,
    harness: &dyn Harness,
    vcs: &dyn Vcs,
    root: &Path,
    units: &[u64],
    limits: &Sessions,
    streak: &mut Streak,
) -> usize {
    let mut failed = 0;
    for unit in units {
        if streak.reached() || os::runner_stop_requested().is_some() {
            break;
        }
        match triage::run(forge, harness, vcs, root, *unit, limits) {
            Ok(triaged) => {
                streak.record(*unit, false);
                println!(
                    "{}",
                    json!({
                        "unit": unit,
                        "route": triaged.route.name(),
                        "labels": triaged.labels,
                        "why": triaged.why,
                        "blocked_by": triaged.blocked_by,
                    })
                )
            }
            // The runner was stopped at once: the session did not go wrong, and the night ends.
            Err(e) if os::stopped_of(&e).is_some() => {
                eprintln!("ns: unit {unit} was not triaged: {e:#}");
                break;
            }
            Err(e) => {
                eprintln!("ns: unit {unit} was not triaged: {e:#}");
                streak.error_record(*unit, &e, harness::is_session_failure(&e));
                failed += 1;
            }
        }
    }
    failed
}
