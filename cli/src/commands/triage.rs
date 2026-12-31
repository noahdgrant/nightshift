use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Result};
use clap::Args as ClapArgs;
use serde_json::json;

use crate::areas::Taken;
use crate::auto::Streak;
use crate::filter::Filter;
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

pub fn run(args: Args) -> Result<()> {
    let root = vcs::get().root_find(&std::env::current_dir()?)?;
    let model = manifest::model_read(&root, Place::Triage, args.model.as_deref())?;
    let (forge, harness) = (forge::get(), harness::get());
    let effort = manifest::effort_read(&root, Place::Triage, None, &*harness, model.as_deref())?;
    let units: Vec<u64> = if let Some(unit) = args.unit {
        vec![unit]
    } else {
        let open = forge.unit_list(&root)?;
        let waiting = auto::plan(
            &open,
            &HashMap::new(),
            &Filter::default(),
            &Taken::default(),
        )
        .triage;
        let count = if args.all {
            waiting.len()
        } else {
            args.max_units
        };
        waiting.iter().take(count).map(|u| u.number).collect()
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

pub fn units_triage(
    forge: &dyn Forge,
    harness: &dyn Harness,
    vcs: &dyn Vcs,
    root: &Path,
    units: &[u64],
    limits: &Sessions,
    streak: &mut Streak,
) -> usize {
    let mut failed = 0_usize;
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
                );
            }
            Err(e) if os::stopped_of(&e).is_some() => {
                eprintln!("ns: unit {unit} was not triaged: {e:#}");
                break;
            }
            Err(e) => {
                eprintln!("ns: unit {unit} was not triaged: {e:#}");
                streak.error_record(*unit, &e, harness::is_session_failure(&e));
                failed = failed.saturating_add(1);
            }
        }
    }
    failed
}
