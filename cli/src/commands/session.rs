use std::io::Read;

use anyhow::{Context, Result};
use clap::Args as ClapArgs;

use chrono::{DateTime, Local};

use crate::offers::{Offer, Offers, Stop};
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
0 once the offer has ended, and 1, changing nothing, when it is not claimed, has already ended, ran
out of time or does not exist.

Also exits 1 when the reply is not taken. A reply that lacks what the state needs, such as a check's
verdict line, is turned down: the offer stays claimed for a better one, and the third turned down
fails the session. A session that must leave the workspace as it found it (one that only reads, or
a check) but changed it fails, and the workspace is put back as it was when the session was
claimed.

Example: ns session end 5-build-1 --model claude-sonnet-5-5 < reply.md")]
pub struct EndArgs {
    /// The offer to end.
    id: String,
    /// The model the session ran on, kept in the unit's record. Without it the model is unknown.
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    model: Option<String>,
}

#[derive(ClapArgs)]
#[command(after_help = "\
Ends a claimed session that will not finish. With --give-up the session fails, as one ns started
that failed: the state spends an attempt. With --usage-limit no attempt is spent: the run waits
until the limit resets, an hour from now when --resets does not say, and offers the session again
under the same id. Either way, a session that must leave the workspace as it found it has what it
changed put back. Exits 0 once stopped, and 1, changing nothing, when the offer is not claimed or
does not exist.

Examples:
  ns session stop 5-verify-1 --give-up
  ns session stop 5-verify-1 --usage-limit --resets 2026-12-06T03:00:00-05:00")]
#[command(group(clap::ArgGroup::new("how").required(true).args(["give_up", "usage_limit"])))]
pub struct StopArgs {
    /// The offer to stop.
    id: String,
    /// The session cannot be finished: it fails.
    #[arg(long)]
    give_up: bool,
    /// The supervisor reached its usage limit: the session is offered again once it resets.
    #[arg(long)]
    usage_limit: bool,
    /// When the usage limit resets, in RFC 3339, such as 2026-12-06T03:00:00-05:00.
    #[arg(long, requires = "usage_limit", value_parser = resets_parse)]
    resets: Option<DateTime<Local>>,
}

fn resets_parse(text: &str) -> Result<DateTime<Local>, String> {
    DateTime::parse_from_rfc3339(text)
        .map(|at| at.with_timezone(&Local))
        .map_err(|e| format!("{e}; give a time such as 2026-12-06T03:00:00-05:00"))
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
    let vcs = vcs::get();
    // A session that must keep the workspace is held to it as it was when the session began.
    let offer = offers()?
        .claim(&args.id, |offer| {
            offer
                .keeps_workspace
                .then(|| vcs.workspace_save(&offer.workspace))
                .transpose()
        })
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
    let vcs = vcs::get();
    offers()?
        .end(&args.id, &reply, args.model.as_deref(), |offer| {
            offer.workspace_put_back(&*vcs)
        })
        .with_context(|| format!("cannot end the offer {}", args.id))
}

/// Stops a claimed offer whose session will not finish.
pub fn stop(args: StopArgs) -> Result<()> {
    let how = if args.give_up {
        Stop::GiveUp
    } else {
        Stop::UsageLimit(args.resets)
    };
    let vcs = vcs::get();
    offers()?
        .stop(&args.id, how, |offer| offer.workspace_put_back(&*vcs))
        .with_context(|| format!("cannot stop the offer {}", args.id))
}

/// What `ns session start` prints: how the session works, then the state's prompt.
fn brief(offer: &Offer) -> String {
    let workspace = offer.workspace.display();
    let files = match (offer.write, offer.keeps_workspace) {
        (true, false) => "This session may change files in the workspace.",
        (true, true) => {
            "This session may run what changes files, but must leave the workspace as it found \
             it: a change is put back, and the session fails."
        }
        (false, _) => "This session only reads: change no file.",
    };
    format!(
        "# Session {id}\n\n\
         Work in {workspace}: change to it first, and stay in it.\n\
         {files}\n\n\
         ## Rules\n\n\
         - Work only in {workspace}.\n\
         - Run no `ns` command but the `ns session end` or `ns session stop` below.\n\
         - Push nothing, and change no branch.\n\n\
         ## How to finish\n\n\
         Write your final reply to a file and run, from {workspace}:\n\n    \
         ns session end {id} --model <the model you ran on> < <that file>\n\n\
         A reply the state cannot use is turned down, and you are told what it lacks: end the \
         session again with one that has it.\n\n\
         When you cannot finish, run `ns session stop {id} --give-up`. At a usage limit, run \
         `ns session stop {id} --usage-limit --resets <when it resets, in RFC 3339>`.\n\n\
         ## Your prompt\n\n\
         {prompt}\n",
        id = offer.id,
        prompt = offer.prompt,
    )
}
