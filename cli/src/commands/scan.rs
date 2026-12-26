use std::time::Duration;

use anyhow::{bail, Result};
use clap::Args as ClapArgs;
use serde_json::json;

use crate::harness::Sessions;
use crate::manifest::{self, Place};
use crate::scans::{self, Part, Scanner};
use crate::{forge, harness, os, vcs, withheld};

#[derive(ClapArgs)]
#[command(after_help = "\
One session reads a part of the main checkout's code for security faults and drift from the coding
standards, and another one checks each finding, worst first, until 3 are confirmed or 5 are checked: at
most 6 sessions, not counting those started again after an error that can pass. Each only reads. ns
files a unit for each that is confirmed, for a person to triage, unless one has it already or it was
dismissed: its unit was closed as not planned.

Everyone who can read the repository can read a unit. So unless the forge says that the repository is
private, a finding that may be a security fault is not filed: it is kept in a file on this machine,
and stderr says where. The finding is known while the file is there; delete it to settle it.

The date says which part it is, so a second run on the same day reads the same one. `ns runner start`
does this on the nights of `[scan] nights` in .nightshift/nightshift.toml, as in `nights = [\"sun\"]`.

Prints one JSON line, {\"scan\":..,\"part\":..}, with the units it filed, the files it kept, how many findings it left out and the
tokens it used: docs/EVENTS.md lists the fields. Exits 1 when it did not finish.

Example: ns scan run --dry-run")]
pub struct RunArgs {
    /// Print the part and its files, and start no session and file nothing.
    #[arg(long)]
    dry_run: bool,
    /// How long each session may take before it is killed.
    #[arg(long, default_value_t = 3600)]
    harness_timeout_seconds: u64,
    /// The model to use, instead of the one `[model]` in `.nightshift/nightshift.toml` names for
    /// review.
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    model: Option<String>,
}

/// Scans the part of the code whose turn it is today.
pub fn run(args: RunArgs) -> Result<()> {
    let vcs = vcs::get();
    let root = vcs.root_find(&std::env::current_dir()?)?;
    let today = os::get().time_now().date_naive();
    if args.dry_run {
        let part = Part::find(vcs.as_ref(), &root, today)?;
        println!("{}", scans::planned_line(today, &part));
        return Ok(());
    }
    let (forge, harness) = (forge::get(), harness::get());
    let model = manifest::model_read(&root, Place::Review, args.model.as_deref())?;
    let effort = manifest::effort_read(&root, Place::Review, None, &*harness, model.as_deref())?;
    let scan = Scanner {
        vcs: vcs.as_ref(),
        forge: forge.as_ref(),
        harness: harness.as_ref(),
        root: &root,
        state_dir: &vcs.state_dir_find(&root)?,
        sessions: &Sessions {
            timeout: Duration::from_secs(args.harness_timeout_seconds),
            model: model.as_deref(),
            effort: effort.as_deref(),
        },
    }
    .run(today)?;
    if scan.failed() {
        bail!("{}", scan.describe());
    }
    Ok(())
}

/// Prints what each scan did, oldest first, and then each withheld finding that is not settled.
pub fn list() -> Result<()> {
    let vcs = vcs::get();
    let root = vcs.root_find(&std::env::current_dir()?)?;
    for scan in scans::kept_open(vcs.as_ref(), &root)?.events()? {
        println!("{scan}");
    }
    for found in withheld::list(&vcs.state_dir_find(&root)?)? {
        println!(
            "{}",
            json!({ "withheld": found.path, "place": found.place() })
        );
    }
    Ok(())
}
