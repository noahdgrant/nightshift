use anyhow::Result;
use clap::Args as ClapArgs;
use serde_json::json;

use crate::{forge, os, versions};

#[derive(ClapArgs)]
pub struct Args {
    /// The version to install, like 0.12.0.
    version: String,
}

pub fn run(args: Args) -> Result<()> {
    let path = versions::install(
        &versions::home()?,
        &args.version,
        forge::get().as_ref(),
        os::get().as_ref(),
    )?;
    println!("{}", json!({ "version": args.version, "path": path }));
    Ok(())
}
