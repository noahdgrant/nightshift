use std::collections::BTreeMap;
use std::io::Read;

use std::time::{Duration, SystemTime};

use anyhow::{bail, Context, Result};
use clap::Args as ClapArgs;

use chrono::{DateTime, Local};

use crate::harness::{self, Found};
use crate::offers::{Offer, Offers, Status, Stop};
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
change files), model and effort (the ones ns would choose; null is the harness's own) and claimed.
Changes nothing. Exits 0, and 1 when there is no such offer.

Example: ns session show 5-build-1")]
pub struct ShowArgs {
    /// The offer: `<unit>-<state>-<n>`, as `ns unit run --supervised` and `ns unit wait` print it.
    id: String,
}

#[derive(ClapArgs)]
#[command(after_help = "\
Prints, as text, the workspace to work in, whether the session may change files, the rules of the
session, the variables it must export (the [run.env] of the unit, when there are any), how to
finish it and a token new to this claim, then the state's prompt. Run it in the
session that does the work, so its transcript holds the token. Exits 0 once claimed, and 1, changing
nothing, when the offer is already claimed, has ended or does not exist.

Example: ns session start 5-build-1")]
pub struct StartArgs {
    /// The offer to claim.
    id: String,
}

#[derive(ClapArgs)]
#[command(after_help = "\
Reads the session's final reply on stdin, and the run that made the offer goes on with it. The
session's transcript is the one the harness saved that holds the token ns session start printed
(Claude Code saves them under $CLAUDE_CONFIG_DIR/projects, or else ~/.claude/projects). It is kept
with the model it records, and --model stands in when it records none; a session with no such
transcript is kept without one. Exits 0 once the offer has ended, and 1, changing nothing, when it
is not claimed, has already ended, ran out of time or does not exist, or when its transcript is in
a format ns cannot read.

Also exits 1 when the reply is not taken. A reply that lacks what the state needs, such as a check's
verdict line, is turned down: the offer stays claimed for a better one, and the third turned down
fails the session. A session that must leave the workspace as it found it (one that only reads, or
a check) but changed it fails, and the workspace is put back as it was when the session was
claimed.

Example: ns session end 5-build-1 --model claude-sonnet-5-5 < reply.md")]
pub struct EndArgs {
    /// The offer to end.
    id: String,
    /// The model the session ran on, kept in the unit's record when its transcript names none.
    /// Without either the model is unknown.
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

/// Ends a claimed offer with the reply read on stdin, and the transcript of its session that the
/// harness saved, found by the token `ns session start` printed.
pub fn end(args: EndArgs) -> Result<()> {
    let mut reply = String::new();
    std::io::stdin()
        .read_to_string(&mut reply)
        .context("cannot read the reply on stdin")?;
    let vcs = vcs::get();
    let offers = offers()?;
    let transcript = transcript_find(&offers, &args.id)
        .with_context(|| format!("cannot end the offer {}", args.id))?;
    let harness = harness::get();
    // The model the transcript records is the one the session ran on; `--model` only stands in.
    let ran_on = transcript
        .as_deref()
        .and_then(|t| harness.transcript_usage(t).model)
        .or(args.model);
    offers
        .end(
            &args.id,
            &reply,
            transcript.as_deref(),
            ran_on.as_deref(),
            |offer| offer.workspace_put_back(&*vcs),
        )
        .with_context(|| format!("cannot end the offer {}", args.id))
}

/// The transcript of the claimed offer `id`'s session, `None` when the harness saved none that
/// holds its token. One in a format `ns` cannot read is an error, and the offer is left as it
/// was. An offer that is not claimed has none, and its end is refused for that.
fn transcript_find(offers: &Offers, id: &str) -> Result<Option<String>> {
    let Some(Offer {
        status: Status::Claimed,
        token: Some(token),
        claimed_at,
        ..
    }) = offers.get(id)?
    else {
        return Ok(None);
    };
    // A file system may keep a coarse time of writing, a second or two behind the claim.
    let since = claimed_at.map_or(SystemTime::UNIX_EPOCH, |at| {
        SystemTime::from(at) - Duration::from_secs(2)
    });
    match harness::get().transcript_find(&token, since)? {
        Found::Missing => Ok(None),
        Found::Unreadable(path) => bail!(
            "the session's transcript, {}, is in a format ns cannot read; give the session up \
             with `ns session stop {id} --give-up`",
            path.display()
        ),
        Found::Transcript(raw) => Ok(Some(String::from_utf8_lossy(&raw).into_owned())),
    }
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
         {env}\
         ## How to finish\n\n\
         Write your final reply to a file and run, from {workspace}:\n\n    \
         ns session end {id} --model <the model you ran on> < <that file>\n\n\
         A reply the state cannot use is turned down, and you are told what it lacks: end the \
         session again with one that has it.\n\n\
         When you cannot finish, run `ns session stop {id} --give-up`. At a usage limit, run \
         `ns session stop {id} --usage-limit --resets <when it resets, in RFC 3339>`.\n\n\
         `ns session end` keeps this session's transcript, which it finds by this session's \
         token: {token}\n\n\
         ## Your prompt\n\n\
         {prompt}\n",
        id = offer.id,
        env = env_section(&offer.env),
        token = offer.token.as_deref().unwrap_or_default(),
        prompt = offer.prompt,
    )
}

/// The variables a session must run its commands with, as lines it can paste into a shell. A
/// supervisor starts the session, so `ns` cannot set them on its process. Empty when there are
/// none.
fn env_section(env: &BTreeMap<String, String>) -> String {
    if env.is_empty() {
        return String::new();
    }
    let exports: String = env
        .iter()
        .map(|(name, value)| format!("    export {name}='{}'\n", value.replace('\'', "'\\''")))
        .collect();
    format!(
        "## Environment\n\n\
         Run every command of this session with these variables set, as `ns` sets them on a \
         unit's sessions: export them in each shell before anything else.\n\n\
         {exports}\n"
    )
}
