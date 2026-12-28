use std::path::Path;

use anyhow::{Context, Result};
use clap::Args as ClapArgs;
use serde_json::{json, Value};

use crate::harness::Kind;
use crate::user_skill::{self, Placed};
use crate::{forge, os, versions};

#[derive(ClapArgs)]
pub struct Args {
    /// The version to install, like 0.12.0. Without one only the skill is installed.
    version: Option<String>,
}

pub fn run(args: Args) -> Result<()> {
    let Some(version) = args.version else {
        let skills = Kind::ALL
            .into_iter()
            .map(skill_install)
            .collect::<Result<Vec<_>>>()?;
        let path = std::env::current_exe().context("cannot find the running ns")?;
        print(env!("CARGO_PKG_VERSION"), &path, &skills);
        return Ok(());
    };
    let path = versions::install(
        &versions::home()?,
        &version,
        forge::get().as_ref(),
        os::get().as_ref(),
    )?;
    let skills: Vec<_> = Kind::ALL
        .into_iter()
        .map(|kind| {
            skill_install(kind).unwrap_or_else(|e| {
                eprintln!("ns: the `ns-setup` skill was not installed: {e:#}");
                json!({ "harness": kind.name(), "path": null, "result": "failed" })
            })
        })
        .collect();
    print(&version, &path, &skills);
    Ok(())
}

fn skill_install(kind: Kind) -> Result<Value> {
    let (file, placed) = user_skill::install(kind)?;
    if placed == Placed::LeftAlone {
        eprintln!(
            "ns: {} is not a file ns wrote, so it was left alone; move it away and run `ns self install` again to get the one of this ns",
            file.display()
        );
    }
    Ok(json!({ "harness": kind.name(), "path": file, "result": placed.name() }))
}

fn print(version: &str, path: &Path, skills: &[Value]) {
    println!(
        "{}",
        json!({ "version": version, "path": path, "skills": skills })
    );
}
