use std::time::Duration;

use anyhow::{bail, Result};
use clap::Args as ClapArgs;
use serde_json::json;

use crate::states::retrospective::{self, Late};
use crate::states::Context;
use crate::{lock, vcs};

#[derive(ClapArgs)]
#[command(after_help = "\
One session grades the unit by the rubrics ns came with and those of the repository, each a file
docs/agents/rubrics/<name>.md:

  ---
  name: <name>
  pass: 0.7
  ---
  What to judge, and a scale of values from 0 to 1, each with what it means.

`pass` is the lowest score that passes. A file named efficiency, redundant-tests, verbosity or
followed-the-brief takes the place of that rubric of ns.")]
pub struct Args {
    /// The unit to grade: its number on the forge. Its change request must have merged, and its
    /// workspace must still be there.
    unit: u64,
    /// The model the retrospective uses, instead of the one `[retrospective] model` in
    /// `.nightshift/nightshift.toml` names.
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    model: Option<String>,
    /// How long the retrospective's session may take before it is killed.
    #[arg(long, default_value_t = 3600)]
    harness_timeout_seconds: u64,
    /// How often, while the session runs, to print a heartbeat. 0 prints none.
    #[arg(long, default_value_t = 60)]
    heartbeat_seconds: u64,
}

/// Grades a unit whose change request a person merged, by the same retrospective `ship` leads to,
/// and prints `{"unit", "retrospective"}`: `graded`, `skipped` when the retrospective kept no
/// grade (the run log says why), or `already_graded` when the unit has grades and nothing ran. Its
/// workspace and branch are left for `ns unit run` to clean up.
pub fn run(args: Args) -> Result<()> {
    let from = std::env::current_dir()?;
    let vcs = vcs::get();
    let root = vcs.root_find(&from)?;
    let unit = args.unit.to_string();
    // The same lock as `ns unit run`, so the two never grade or clean up the unit at once, and
    // `ns unit stop` stops the grading.
    let _lock = lock::unit_lock_take(&vcs.state_dir_find(&root)?, &unit)?;
    let mut ctx = Context {
        harness_timeout: Duration::from_secs(args.harness_timeout_seconds),
        model: args.model,
        heartbeat: Duration::from_secs(args.heartbeat_seconds),
        ..Context::new(vcs, from, args.unit)
    };
    let said = match retrospective::merged_grade(&mut ctx)? {
        Late::Graded => "graded",
        Late::Skipped => "skipped",
        Late::AlreadyGraded => "already_graded",
        Late::NotMerged => {
            bail!("the change request of unit {unit} has not merged; nothing was graded")
        }
        Late::NoWorkspace => {
            bail!("the workspace of unit {unit} is gone, so there is nothing to grade it from")
        }
    };
    println!("{}", json!({ "unit": args.unit, "retrospective": said }));
    Ok(())
}
