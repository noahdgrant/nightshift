use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Result};
use clap::Args as ClapArgs;
use serde_json::{json, Value};

use crate::forge::{self, ChangeState};
use crate::states::clean_up::{self, CleanUp};
use crate::states::{retrospective, Context};
use crate::{lock, status, vcs, workspace};

/// How long a unit's retrospective may take before it is killed, as for `ns unit grade`.
const HARNESS_TIMEOUT: Duration = Duration::from_secs(3600);

#[derive(ClapArgs)]
pub struct NewArgs {
    unit: u64,
    /// The ref to branch from. Default: HEAD.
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

/// Removes the workspace and branch of each unit whose change request merged, after grading the
/// unit when it has no grades, and then forgets workspaces whose directory is gone.
pub fn prune(args: PruneArgs) -> Result<()> {
    let from = std::env::current_dir()?;
    let vcs = vcs::get();
    let root = vcs.root_find(&from)?;
    let forge = forge::get();
    let (mut count, mut bytes, mut failed) = (0, 0, 0);
    for unit in workspace::units_list(&root)? {
        match unit_prune(&from, &root, forge.as_ref(), unit, args.dry_run) {
            Ok(None) => {}
            Ok(Some(line)) => {
                if let Some(size) = line["bytes"].as_u64() {
                    count += 1;
                    bytes += size;
                }
                println!("{line}");
            }
            Err(e) => {
                eprintln!("ns: unit {unit}: {e:#}");
                failed += 1;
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

/// Prunes the workspace of `unit` when its change request merged, and says what it did. `None`
/// when the change request has not merged, so the workspace is still needed.
fn unit_prune(
    from: &Path,
    root: &Path,
    forge: &dyn forge::Forge,
    unit: u64,
    dry_run: bool,
) -> Result<Option<Value>> {
    let vcs = vcs::get();
    let wanted = workspace::locate(root, &unit.to_string())?;
    let cr = match forge.change_request_get(root, &wanted.branch)? {
        Some(cr) if cr.state == ChangeState::Merged => cr,
        Some(_) | None => return Ok(None),
    };
    let mut line = json!({ "unit": unit, "path": wanted.path });
    if let Some(why) = clean_up::unsaved_work_find(vcs.as_ref(), &wanted.path, &cr.head)? {
        return Ok(Some(skipped(line, why)));
    }
    line["bytes"] = workspace::size(&wanted.path)?.into();
    if dry_run {
        line["prune"] = "would_remove".into();
        return Ok(Some(line));
    }
    // The same lock as `ns unit run`, so a unit is never pruned while it runs.
    let _lock = lock::unit_lock_take(&vcs.state_dir_find(root)?, &unit.to_string())?;
    let mut ctx = Context {
        harness_timeout: HARNESS_TIMEOUT,
        ..Context::new(vcs, from.to_path_buf(), unit)
    };
    retrospective::merged_grade(&mut ctx)?;
    match clean_up::merged_clean_up(&mut ctx)? {
        CleanUp::Removed => {}
        CleanUp::Kept(why) => return Ok(Some(skipped(line, why))),
        CleanUp::Open => bail!("the change request is open again"),
    }
    status::unit_status_clear(ctx.forge.as_ref(), root, unit)?;
    line["prune"] = "removed".into();
    Ok(Some(line))
}

/// `line` for a workspace left for the work it holds, which `why` says.
fn skipped(mut line: Value, why: String) -> Value {
    if let Some(map) = line.as_object_mut() {
        map.remove("bytes");
    }
    line["prune"] = "skipped".into();
    line["why"] = why.into();
    line
}
