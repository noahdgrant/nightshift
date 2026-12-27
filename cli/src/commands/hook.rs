use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::{Args as ClapArgs, ValueEnum};

use crate::approvals::{Approvals, FileApprovals, NoApprovals};
use crate::containment::{place_find, Place};
use crate::harness::{Decision, ShellCommand, ToolMerge};
use crate::manifest::SuperviseHooks;
use crate::runlog::RunLog;
use crate::{deploy_guard, finish, forge, harness, merge_guard, os, supervise, vcs};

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

/// What the hooks `ns init` and `ns repository sync` install run, in a session a person drives.
/// None changes anything in the workspace. In a session `ns` started for a unit, they only refuse a
/// merge whose checks have not passed and what the deploy page guards: the other rules are for the
/// session that supervises `ns`, and the checks run after a unit's session.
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
            if let Some(decision) = pre_tool(input_read()?, place)? {
                println!("{}", harness::get().hook_decision_write(&decision));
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

/// A tool call the hook looks at.
enum Call {
    Shell(ShellCommand),
    Merge(ToolMerge),
}

/// What is said of the tool call in `input`. A merge gets an answer even when the forge gives none.
fn pre_tool(input: String, place: Place) -> Result<Option<Decision>> {
    let harness = harness::get();
    let shell = harness.hook_shell_command_read(&input).map(Call::Shell);
    let Some(call) = shell.or_else(|| harness.hook_merge_read(&input).map(Call::Merge)) else {
        return Ok(None);
    };
    let (said, prompts) = match &call {
        Call::Shell(call) => (call.dir.clone(), call.prompts),
        Call::Merge(call) => (call.dir.clone(), call.prompts),
    };
    let dir = dir_or_here(said)?;
    // Outside a repository there is no page and no setting.
    let checkout = vcs::get().workspace_find(&dir).ok();
    let held = checkout.clone().filter(|root| {
        merge_guard::wanted(root)
            && match &call {
                Call::Shell(call) => {
                    merge_guard::merges(os::get().as_ref(), forge::get().as_ref(), &call.script)
                }
                Call::Merge(_) => true,
            }
    });
    let Some(root) = held else {
        return Ok(match &call {
            Call::Shell(call) => shell_decide(call, &dir, checkout.as_deref(), place, None),
            Call::Merge(_) => None,
        });
    };
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (os, vcs, forge, harness) = (os::get(), vcs::get(), forge::get(), harness::get());
        let session = harness.hook_session_read(&input);
        let merging = merge_guard::Merging {
            os: os.as_ref(),
            vcs: vcs.as_ref(),
            forge: forge.as_ref(),
            session: session.as_ref(),
            harness: harness.as_ref(),
            prompts,
            place,
            root: &root,
            dir: &dir,
        };
        let decision = match &call {
            Call::Merge(call) => merging.tool_decide(&call.asked),
            Call::Shell(call) => {
                let held = merging.script_decide(&call.script);
                shell_decide(call, &dir, Some(&root), place, held)
            }
        };
        // Nobody listens after the time is up.
        let _ = tell.send(decision);
    });
    // The thread may also have ended badly.
    Ok(told
        .recv_timeout(merge_guard::limit())
        .unwrap_or_else(|_| Some(merge_guard::unanswered(place, prompts))))
}

/// What the deploy page of `checkout` and the rules of `ns-supervise` say of `call`, with what was
/// said of the merges in it.
fn shell_decide(
    call: &ShellCommand,
    dir: &Path,
    checkout: Option<&Path>,
    place: Place,
    held: Option<Decision>,
) -> Option<Decision> {
    if matches!(held, Some(Decision::Refuse(_))) {
        return held;
    }
    let vcs = vcs::get();
    let os = os::get();
    let forge = forge::get();
    let guarded = checkout
        .and_then(|root| deploy_guard::decide(os.as_ref(), forge.as_ref(), call, dir, root, place));
    let guarded = stronger(guarded, held);
    let rules = match (place, checkout) {
        (Place::Session, _) => SuperviseHooks::Off,
        (Place::Outside, Some(root)) => supervise::rules_wanted(root),
        (Place::Outside, None) => SuperviseHooks::On,
    };
    if rules == SuperviseHooks::Off || matches!(guarded, Some(Decision::Refuse(_))) {
        return guarded;
    }
    // Outside a repository there is nothing to approve or log: no merge is allowed.
    let state = vcs.root_find(dir).and_then(|root| {
        Ok((
            FileApprovals::open(vcs.as_ref(), &root)?,
            RunLog::open(vcs.as_ref(), &root)?,
        ))
    });
    // An approval is for a unit's merge, not for what is asked about here.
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
        dir,
    );
    stronger(guarded, ruled)
}

/// The decision that holds when both are given: a refusal wins over a question, and a question over
/// an allowance.
fn stronger(first: Option<Decision>, second: Option<Decision>) -> Option<Decision> {
    match (first, second) {
        (Some(Decision::Refuse(why)), _) | (_, Some(Decision::Refuse(why))) => {
            Some(Decision::Refuse(why))
        }
        (Some(Decision::Ask(first)), Some(Decision::Ask(second))) => {
            Some(Decision::Ask(format!("{first}\n\n{second}")))
        }
        (Some(Decision::Ask(why)), _) | (_, Some(Decision::Ask(why))) => Some(Decision::Ask(why)),
        (first, second) => first.or(second),
    }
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
