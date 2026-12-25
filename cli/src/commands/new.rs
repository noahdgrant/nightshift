use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::builder::PossibleValuesParser;
use clap::Args as ClapArgs;

use crate::auto::NEEDS_TRIAGE;
use crate::filing::{self, Draft, Mode};
use crate::{forge, vcs};

#[derive(ClapArgs)]
#[command(after_help = "\
Labels the unit with the type its title gives, --priority, --area and status:needs-triage. The
disclosure line is put on top of the description. The parent is labeled status:split, so that ns
works on its child units and not on it.

Prints one JSON line, {\"unit\":..,\"title\":..,\"labels\":[..],\"type\":..,\"parent\":..,\"blocked_by\":[..]}:
what the forge holds. `type` is the native type set, or null. With --dry-run it has \"dry_run\":true
and no `unit`.

Exits 0 when the unit is filed as asked and 2 on a flag or value it does not know. Exits 1 when
nothing was filed, such as for a title an open unit has already, and also when the unit was filed
but a link is missing: then the line is printed, and stderr says what to add by hand.

Example: ns unit new 'fix(cli): stop the loop' unit.md --priority high --area forge --parent 12 --blocked-by 13,14")]
pub struct Args {
    /// Its title, a Conventional Commit title such as `fix(cli): stop the loop`.
    title: String,
    /// The file that holds its description, in markdown, or `-` to read it on stdin.
    description: PathBuf,
    /// How urgent it is. Without it, triage decides.
    #[arg(long, value_parser = PossibleValuesParser::new(["critical", "high", "medium", "low"]))]
    priority: Option<String>,
    /// What it is about: the names of `area:` labels the repository has, without `area:`.
    #[arg(long, value_name = "AREA", value_delimiter = ',')]
    area: Vec<String>,
    /// The open unit it is a child of.
    #[arg(long, value_name = "UNIT")]
    parent: Option<u64>,
    /// The open units that must be done first.
    #[arg(long, value_name = "UNIT", value_delimiter = ',')]
    blocked_by: Vec<u64>,
    /// Check the unit and print what would be filed, and file nothing.
    #[arg(long)]
    dry_run: bool,
}

pub fn run(args: Args) -> Result<()> {
    let root = vcs::get().root_find(&std::env::current_dir()?)?;
    let draft = Draft {
        description: description_read(&args.description)?,
        title: args.title,
        priority: args.priority,
        areas: args.area,
        parent: args.parent,
        blocked_by: args.blocked_by,
        status: NEEDS_TRIAGE,
    };
    let mode = if args.dry_run {
        Mode::DryRun
    } else {
        Mode::File
    };
    let filed = filing::run(forge::get().as_ref(), &root, &draft, mode)?;
    println!("{}", filed.line());
    match filed.unit {
        Some(unit) if !filed.faults.is_empty() => bail!(
            "unit {unit} was filed, so do not file it again, but {}",
            filed.faults.join("; ")
        ),
        _ => Ok(()),
    }
}

fn description_read(file: &Path) -> Result<String> {
    if file == Path::new("-") {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .context("cannot read the description on stdin")?;
        return Ok(text);
    }
    std::fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))
}
