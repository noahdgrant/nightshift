use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Result};
use clap::Args as ClapArgs;
use serde::Serialize;
use serde_json::json;

use crate::forge::{self, ChangeState};
use crate::states::clean_up::{self, CleanUp};
use crate::states::{retrospective, Context};
use crate::{lock, status, vcs, workspace};

/// The default of `ns unit grade`.
const HARNESS_TIMEOUT: Duration = Duration::from_hours(1);

#[derive(ClapArgs)]
pub struct NewArgs {
    unit: u64,
    /// The ref to branch from. Default: the base branch's newest commit on the remote, or HEAD when
    /// the remote has no base branch.
    #[arg(long)]
    base: Option<String>,
}

#[derive(ClapArgs)]
pub struct RemoveArgs {
    unit: u64,
}

#[derive(ClapArgs)]
#[command(after_help = "\
Prints one JSON line for each workspace whose unit's change request merged: {\"unit\", \"path\",
\"prune\"} with \"bytes\" when it is \"removed\" or, with --dry-run, \"would_remove\", and \"why\"
when it is \"skipped\" for uncommitted changes or commits not on the forge. The last line is
{\"workspaces\", \"bytes\", \"dry_run\"}: how many it removed and the bytes that freed. A unit
that has no grades is graded first, which runs its retrospective. When ns unit stop stops that
grading, the unit's workspace and branch are kept, and prune goes on to the next unit.

Exits 0 when every merged unit's workspace was removed or skipped, 1 when one could not be looked
at or removed or its grading was stopped (stderr says why), and 2 on a flag it does not know.

Example: ns workspace prune --dry-run")]
pub struct PruneArgs {
    /// List what would be removed and the bytes it would free, and change nothing.
    #[arg(long)]
    dry_run: bool,
}

pub fn new(args: NewArgs) -> Result<()> {
    let here = std::env::current_dir()?;
    let wt = workspace::ensure(
        vcs::get().as_ref(),
        &here,
        &args.unit.to_string(),
        args.base.as_deref(),
    )?;
    println!(
        "{}",
        json!({ "unit": args.unit, "path": wt.path, "branch": wt.branch })
    );
    Ok(())
}

pub fn remove(args: RemoveArgs) -> Result<()> {
    let here = std::env::current_dir()?;
    let removed = workspace::remove(vcs::get().as_ref(), &here, &args.unit.to_string())?;
    println!("{}", json!({ "unit": args.unit, "removed": removed }));
    Ok(())
}

pub fn prune(args: PruneArgs) -> Result<()> {
    let from = std::env::current_dir()?;
    let vcs = vcs::get();
    let root = vcs.root_find(&from)?;
    let forge = forge::get();
    let (mut count, mut bytes, mut failed) = (0_usize, 0_u64, 0_usize);
    for unit in workspace::units_list(&root)? {
        match unit_prune(&from, &root, forge.as_ref(), unit, args.dry_run) {
            Ok(None) => {}
            Ok(Some(line)) => {
                if let Some(size) = line.bytes {
                    count = count.saturating_add(1);
                    bytes = bytes.saturating_add(size);
                }
                println!("{}", json!(line));
            }
            Err(e) => {
                eprintln!("ns: unit {unit}: {e:#}");
                failed = failed.saturating_add(1);
            }
        }
    }
    if !args.dry_run {
        vcs.workspaces_prune(&root)?;
    }
    println!(
        "{}",
        json!({ "workspaces": count, "bytes": bytes, "dry_run": args.dry_run })
    );
    if failed > 0 {
        bail!("{failed} workspace(s) of merged units could not be pruned; see above");
    }
    Ok(())
}

#[derive(Serialize)]
struct Pruned {
    unit: u64,
    path: PathBuf,
    prune: &'static str,
    /// Not there when the workspace was skipped.
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    why: Option<String>,
}

fn unit_prune(
    from: &Path,
    root: &Path,
    forge: &dyn forge::Forge,
    unit: u64,
    dry_run: bool,
) -> Result<Option<Pruned>> {
    let vcs = vcs::get();
    let wanted = workspace::locate(root, &unit.to_string())?;
    let cr = match forge.change_request_get(root, &wanted.branch)? {
        Some(cr) if cr.state == ChangeState::Merged => cr,
        Some(_) | None => return Ok(None),
    };
    let pruned = |prune, bytes| Pruned {
        unit,
        path: wanted.path.clone(),
        prune,
        bytes: Some(bytes),
        why: None,
    };
    let skipped = |why| Pruned {
        unit,
        path: wanted.path.clone(),
        prune: "skipped",
        bytes: None,
        why: Some(why),
    };
    if let Some(why) = clean_up::unsaved_work_find(vcs.as_ref(), &wanted.path, &cr.head)? {
        return Ok(Some(skipped(why)));
    }
    let bytes = workspace::size(&wanted.path)?;
    if dry_run {
        return Ok(Some(pruned("would_remove", bytes)));
    }
    let _lock = lock::unit_lock_take(&vcs.state_dir_find(root)?, &unit.to_string())?;
    let mut ctx = Context {
        harness_timeout: HARNESS_TIMEOUT,
        ..Context::new(vcs, from.to_path_buf(), unit)
    };
    retrospective::merged_grade(&mut ctx)?;
    match clean_up::merged_clean_up(&mut ctx)? {
        CleanUp::Removed => {}
        CleanUp::Kept(why) => return Ok(Some(skipped(why))),
        CleanUp::Open => bail!("the change request is open again"),
    }
    status::unit_status_clear(ctx.forge.as_ref(), root, unit)?;
    Ok(Some(pruned("removed", bytes)))
}
