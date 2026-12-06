use std::io::Read;

use anyhow::{Context, Result};
use clap::Args as ClapArgs;

use crate::offers::{Offer, Offers};
use crate::vcs;

#[derive(ClapArgs)]
#[command(after_help = "\
Prints one JSON line for each offer that has not ended, ordered by id, with the fields of
ns session show. Changes nothing. Exits 0, also when there is none.

Example: ns session list")]
pub struct ListArgs {}

#[derive(ClapArgs)]
#[command(after_help = "\
Prints the offer as one JSON line: offer, unit, state, workspace, write (whether the session may
change files), model (the one ns would choose; null is the harness's own) and claimed. Changes
nothing. Exits 0, and 1 when there is no such offer.

Example: ns session show 5-build-1")]
pub struct ShowArgs {
    /// The offer: `<unit>-<state>-<n>`, as `ns unit run --supervised` and `ns unit wait` print it.
    id: String,
}

#[derive(ClapArgs)]
#[command(after_help = "\
Prints, as text, the workspace to work in, whether the session may change files, the rules of the
session and how to finish it, then the state's prompt. Exits 0 once claimed, and 1, changing
nothing, when the offer is already claimed, has ended or does not exist.

Example: ns session start 5-build-1")]
pub struct StartArgs {
    /// The offer to claim.
    id: String,
}

#[derive(ClapArgs)]
#[command(after_help = "\
Reads the session's final reply on stdin, and the run that made the offer goes on with it. Exits
0 once the offer has ended, and 1, changing nothing, when it is not claimed, has already ended or
does not exist.

Example: ns session end 5-build-1 --model claude-sonnet-5-5 < reply.md")]
pub struct EndArgs {
    /// The offer to end.
    id: String,
    /// The model the session ran on, kept in the unit's record. Without it the model is unknown.
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    model: Option<String>,
}

fn offers() -> Result<Offers> {
    let vcs = vcs::get();
    let root = vcs.root_find(&std::env::current_dir()?)?;
    Ok(Offers::of(&vcs.state_dir_find(&root)?))
}

/// Prints the offers that have not ended. Changes nothing.
pub fn list(_: ListArgs) -> Result<()> {
    for offer in offers()?.list()? {
        println!("{}", offer.shown());
    }
    Ok(())
}

/// Prints one offer. Changes nothing.
pub fn show(args: ShowArgs) -> Result<()> {
    let offer = offers()?.get(&args.id)?.with_context(|| {
        format!(
            "there is no offer {}; `ns session list` shows them",
            args.id
        )
    })?;
    println!("{}", offer.shown());
    Ok(())
}

/// Claims an offer and prints what its session is to do.
pub fn start(args: StartArgs) -> Result<()> {
    let offer = offers()?
        .claim(&args.id)
        .with_context(|| format!("cannot start the offer {}", args.id))?;
    print!("{}", brief(&offer));
    Ok(())
}

/// Ends a claimed offer with the reply read on stdin.
pub fn end(args: EndArgs) -> Result<()> {
    let mut reply = String::new();
    std::io::stdin()
        .read_to_string(&mut reply)
        .context("cannot read the reply on stdin")?;
    offers()?
        .end(&args.id, &reply, args.model.as_deref())
        .with_context(|| format!("cannot end the offer {}", args.id))
}

/// What `ns session start` prints: how the session works, then the state's prompt.
fn brief(offer: &Offer) -> String {
    let workspace = offer.workspace.display();
    let files = if offer.write {
        "This session may change files in the workspace."
    } else {
        "This session only reads: change no file."
    };
    format!(
        "# Session {id}\n\n\
         Work in {workspace}: change to it first, and stay in it.\n\
         {files}\n\n\
         ## Rules\n\n\
         - Work only in {workspace}.\n\
         - Run no `ns` command but the `ns session end` below.\n\
         - Push nothing, and change no branch.\n\n\
         ## How to finish\n\n\
         Write your final reply to a file and run, from {workspace}:\n\n    \
         ns session end {id} --model <the model you ran on> < <that file>\n\n\
         ## Your prompt\n\n\
         {prompt}\n",
        id = offer.id,
        prompt = offer.prompt,
    )
}
