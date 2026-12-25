use std::io::Read;
use std::path::PathBuf;

use anyhow::Result;
use clap::{Args as ClapArgs, ValueEnum};

use crate::approvals::{Approvals, FileApprovals, NoApprovals};
use crate::containment::{place_find, Place};
use crate::runlog::RunLog;
use crate::{finish, forge, harness, os, supervise, vcs};

#[derive(ClapArgs)]
pub struct Args {
    /// The session's event.
    event: Event,
}

#[derive(Clone, ValueEnum)]
enum Event {
    /// Print the open units and the skill to load, for a session that starts.
    SessionStart,
    /// Read the harness's description of a tool call on stdin and print whether it may run.
    PreTool,
    /// Read the harness's description of a prompt on stdin and keep where the workspace stands.
    Prompt,
    /// Read the harness's description of a session that is about to finish on stdin, and tell it to
    /// run the checks when they have not passed on what it changed.
    Finish,
}

/// What the hooks `ns init` and `ns repository sync` install run, in a session a person drives. None
/// changes anything in the workspace. In a session `ns` started for a unit, they print nothing: the
/// rules are for the session that supervises `ns`, and the checks run after a unit's session.
pub fn run(args: Args) -> Result<()> {
    if place_find() == Place::Session {
        return Ok(());
    }
    match args.event {
        Event::SessionStart => {
            let units = vcs::get()
                .root_find(&std::env::current_dir()?)
                .and_then(|root| super::status::units_list(&root));
            print!("{}", supervise::orientation(units));
        }
        Event::PreTool => {
            let harness = harness::get();
            let Some(call) = harness.hook_shell_command_read(&input_read()?) else {
                return Ok(());
            };
            let dir = dir_or_here(call.dir)?;
            let vcs = vcs::get();
            // Outside a repository there is nothing to approve or log: no merge is allowed.
            let state = vcs.root_find(&dir).and_then(|root| {
                Ok((
                    FileApprovals::open(vcs.as_ref(), &root)?,
                    RunLog::open(vcs.as_ref(), &root)?,
                ))
            });
            let (approvals, log): (&dyn Approvals, Option<&RunLog>) = match &state {
                Ok((approvals, log)) => (approvals, Some(log)),
                Err(_) => (&NoApprovals, None),
            };
            let decision = supervise::shell_command_decide(
                os::get().as_ref(),
                vcs.as_ref(),
                forge::get().as_ref(),
                approvals,
                log,
                &call.script,
                &dir,
            );
            if let Some(decision) = decision {
                println!("{}", harness.hook_decision_write(&decision));
            }
        }
        Event::Prompt => {
            let harness = harness::get();
            let Some(prompt) = harness.hook_prompt_read(&input_read()?) else {
                return Ok(());
            };
            let dir = dir_or_here(prompt.dir.clone())?;
            finish::prompt_keep(
                os::get().as_ref(),
                vcs::get().as_ref(),
                harness.as_ref(),
                &prompt,
                &dir,
            )?;
        }
        Event::Finish => {
            let harness = harness::get();
            let Some(finish) = harness.hook_finish_read(&input_read()?) else {
                return Ok(());
            };
            let dir = dir_or_here(finish.dir.clone())?;
            if let Some(ending) =
                finish::decide(os::get().as_ref(), vcs::get().as_ref(), &finish, &dir)?
            {
                println!("{}", harness.hook_ending_write(&ending));
            }
        }
    }
    Ok(())
}

/// What the harness gives the hook on stdin.
fn input_read() -> Result<String> {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    Ok(input)
}

/// The directory the harness said the session is in, or the one the hook is run in.
fn dir_or_here(said: Option<PathBuf>) -> Result<PathBuf> {
    Ok(match said {
        Some(dir) => dir,
        None => std::env::current_dir()?,
    })
}
