use std::io::Read;
use std::path::PathBuf;

use anyhow::Result;
use clap::{Args as ClapArgs, ValueEnum};

use crate::approvals::{Approvals, FileApprovals, NoApprovals};
use crate::containment::{place_find, Place};
use crate::harness::Decision;
use crate::manifest::SuperviseHooks;
use crate::runlog::RunLog;
use crate::{deploy_guard, finish, forge, harness, os, supervise, vcs};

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
/// changes anything in the workspace. In a session `ns` started for a unit, they only refuse what
/// the deploy page guards: the other rules are for the session that supervises `ns`, and the checks
/// run after a unit's session.
pub fn run(args: Args) -> Result<()> {
    let place = place_find();
    match (args.event, place) {
        (Event::SessionStart | Event::Prompt | Event::Finish, Place::Session) => {}
        (Event::SessionStart, Place::Outside) => {
            let units = vcs::get()
                .root_find(&std::env::current_dir()?)
                .and_then(|root| super::status::units_list(&root));
            print!("{}", supervise::orientation(units));
        }
        (Event::PreTool, _) => {
            let harness = harness::get();
            let Some(call) = harness.hook_shell_command_read(&input_read()?) else {
                return Ok(());
            };
            let dir = dir_or_here(call.dir.clone())?;
            let vcs = vcs::get();
            let os = os::get();
            let forge = forge::get();
            // Outside a repository there is no page and no setting.
            let checkout = vcs.workspace_find(&dir).ok();
            let guarded = checkout.as_ref().and_then(|root| {
                deploy_guard::decide(os.as_ref(), forge.as_ref(), &call, &dir, root, place)
            });
            let rules = match (place, &checkout) {
                (Place::Session, _) => SuperviseHooks::Off,
                (Place::Outside, Some(root)) => supervise::rules_wanted(root),
                (Place::Outside, None) => SuperviseHooks::On,
            };
            if rules == SuperviseHooks::Off || matches!(guarded, Some(Decision::Refuse(_))) {
                if let Some(decision) = guarded {
                    println!("{}", harness.hook_decision_write(&decision));
                }
                return Ok(());
            }
            // Outside a repository there is nothing to approve or log: no merge is allowed.
            let state = vcs.root_find(&dir).and_then(|root| {
                Ok((
                    FileApprovals::open(vcs.as_ref(), &root)?,
                    RunLog::open(vcs.as_ref(), &root)?,
                ))
            });
            // An approval is for a unit's merge, not for what the deploy page guards.
            let (approvals, log): (&dyn Approvals, Option<&RunLog>) = match (&state, &guarded) {
                (Ok((approvals, log)), None) => (approvals, Some(log)),
                (Ok(_), Some(_)) | (Err(_), _) => (&NoApprovals, None),
            };
            let ruled = supervise::shell_command_decide(
                os.as_ref(),
                vcs.as_ref(),
                forge.as_ref(),
                approvals,
                log,
                &call.script,
                &dir,
            );
            let decision = match ruled {
                Some(Decision::Refuse(why)) => Some(Decision::Refuse(why)),
                Some(Decision::Ask(_) | Decision::Allow(_)) | None => guarded.or(ruled),
            };
            if let Some(decision) = decision {
                println!("{}", harness.hook_decision_write(&decision));
            }
        }
        (Event::Prompt, Place::Outside) => {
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
        (Event::Finish, Place::Outside) => {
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
