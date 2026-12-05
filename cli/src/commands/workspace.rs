use anyhow::Result;
use clap::Args as ClapArgs;
use serde_json::json;

use crate::vcs;
use crate::workspace;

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
