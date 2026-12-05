use anyhow::Result;
use clap::{Args as ClapArgs, ValueEnum};
use serde_json::json;

use crate::config;

#[derive(ClapArgs)]
pub struct Args {
    forge: Forge,
    /// The account, as `gh auth status` lists it.
    account: String,
}

#[derive(Clone, ValueEnum)]
enum Forge {
    Github,
}

pub fn run(args: Args) -> Result<()> {
    match args.forge {
        Forge::Github => {
            let account = args.account;
            let file = config::github_account_set(&account)?;
            println!(
                "{}",
                json!({ "config": file, "forge": "github", "account": account })
            );
        }
    }
    Ok(())
}
