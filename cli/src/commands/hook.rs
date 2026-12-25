use std::io::Read;

use anyhow::Result;
use clap::{Args as ClapArgs, ValueEnum};

use crate::approvals::{Approvals, FileApprovals, NoApprovals};
use crate::containment::{place_find, Place};
use crate::runlog::RunLog;
use crate::{forge, harness, os, supervise, vcs};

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
}

/// What the hooks `ns init --factory` and `ns repository sync` install run, in a session a person drives. Neither
/// changes anything. In a session `ns` started for a unit, both print nothing: the rules are for
/// the session that supervises `ns`.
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
            let mut input = String::new();
            std::io::stdin().read_to_string(&mut input)?;
            let harness = harness::get();
            let Some(call) = harness.hook_shell_command_read(&input) else {
                return Ok(());
            };
            let dir = match call.dir {
                Some(dir) => dir,
                None => std::env::current_dir()?,
            };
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
    }
    Ok(())
}
