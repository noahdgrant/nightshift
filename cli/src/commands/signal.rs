use std::time::Duration;

use anyhow::{bail, Result};
use clap::Args as ClapArgs;

use crate::harness::Sessions;
use crate::manifest::{self, Place};
use crate::signals::{Looker, Mode, TIMEOUT_SECONDS};
use crate::{forge, harness, os, vcs};

#[derive(ClapArgs)]
#[command(after_help = "\
A signal is a command in `[signals]` of .nightshift/nightshift.toml, as in `errors = \"scripts/errors.sh\"`.
It runs from the top of the main checkout and says by its exit status what it found: 0 is healthy and
110 is crossed. Any other status, a kill or running out of time means that it could not run, and says
nothing about health. What it prints on stdout when it crossed is the evidence, and goes on the forge.

For one that crossed, a session that only reads looks into it and ns files a unit for a person to
triage, unless one is open for the signal or the same finding was dismissed: its unit was closed as not
planned.

Prints one JSON line for each signal, {\"signal\":..,\"result\":..}, with `unit` or `reason` when it has one:
docs/EVENTS.md lists the results. Exits 1 when a signal could not run, or crossed and could not be
filed.

Example: ns signal run errors --dry-run")]
pub struct Args {
    /// The signals to run, by name. Without one, every signal.
    #[arg(value_name = "SIGNAL")]
    names: Vec<String>,
    /// Run the commands and print what they found, and start no session and file nothing.
    #[arg(long)]
    dry_run: bool,
    /// How long each command may take before it is killed.
    #[arg(long, default_value_t = TIMEOUT_SECONDS)]
    timeout_seconds: u64,
    /// How long each session may take before it is killed.
    #[arg(long, default_value_t = 1800)]
    harness_timeout_seconds: u64,
    /// The model to use, instead of the one `[model]` in `.nightshift/nightshift.toml` names for
    /// troubleshoot.
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    model: Option<String>,
}

/// Runs the signals named, one after the other, and files what each that crossed found.
pub fn run(args: Args) -> Result<()> {
    let vcs = vcs::get();
    let root = vcs.root_find(&std::env::current_dir()?)?;
    let mut signals = manifest::signals_read(&root)?;
    if signals.is_empty() {
        bail!("the repository names no signal; add one to `[signals]` in .nightshift/nightshift.toml, which `ns signal run --help` describes");
    }
    if let Some(unknown) = args
        .names
        .iter()
        .find(|name| !signals.iter().any(|s| s.name == **name))
    {
        let names: Vec<&str> = signals.iter().map(|s| s.name.as_str()).collect();
        bail!(
            "no signal is named {unknown:?}; the repository has: {}",
            names.join(", ")
        );
    }
    signals.retain(|s| args.names.is_empty() || args.names.contains(&s.name));
    let (forge, harness, os) = (forge::get(), harness::get(), os::get());
    let place = Place::Troubleshoot;
    let model = manifest::model_read(&root, place, args.model.as_deref())?;
    let effort = manifest::effort_read(&root, place, None, &*harness, model.as_deref())?;
    let state_dir = vcs.state_dir_find(&root)?;
    let looker = Looker {
        forge: forge.as_ref(),
        harness: harness.as_ref(),
        os: os.as_ref(),
        root: &root,
        state_dir: &state_dir,
        timeout: Duration::from_secs(args.timeout_seconds),
        sessions: &Sessions {
            timeout: Duration::from_secs(args.harness_timeout_seconds),
            model: model.as_deref(),
            effort: effort.as_deref(),
        },
    };
    let mode = if args.dry_run {
        Mode::DryRun
    } else {
        Mode::File
    };
    let mut failed = Vec::new();
    for signal in &signals {
        let checked = looker.look(signal, mode)?;
        println!("{}", checked.line());
        if checked.failed() {
            failed.push(format!("{}: {}", checked.signal, checked.describe()));
        }
    }
    if !failed.is_empty() {
        bail!("{}", failed.join("; "));
    }
    Ok(())
}
