use std::io::Read;
use std::path::PathBuf;

use anyhow::Result;
use clap::{Args as ClapArgs, ValueEnum};

use super::approve;
use crate::approvals::{Approvals, FileApprovals, NoApprovals};
use crate::containment::{place_find, Place};
use crate::deploy_guard::ToolGuarded;
use crate::forge::MergeAsked;
use crate::harness::{Decision, Prompts, ShellCommand, ToolMerge};
use crate::layer::{self, Recorded};
use crate::manifest::SuperviseHooks;
use crate::merge_holds::Held;
use crate::runlog::RunLog;
use crate::states::risk;
use crate::supervise::{MergeBy, OtherApprovals};
use crate::{
    deploy_guard, disclosure, finish, forge, harness, manifest, merge_guard, merge_holds, os,
    supervise, vcs,
};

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
    /// Read the harness's description of a prompt on stdin, keep where the workspace stands, and
    /// record the approval that a person's whole message gives.
    Prompt,
    /// Read the harness's description of a session that is about to finish on stdin, and tell it to
    /// run the checks when they have not passed on what it changed.
    Finish,
}

/// A session `ns` started needs no more than the tool hook: the other rules are for the session
/// that supervises `ns`, and the checks run after a unit's session.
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
            let Some(prompt) = harness.hook_prompt_read(&input_read()?)? else {
                return Ok(());
            };
            let dir = dir_or_here(prompt.dir.clone())?;
            if let Some(message) = approve::Message::read(&prompt.text) {
                let note = message.answer(&dir);
                println!("{}", harness.hook_prompt_note_write(&note));
            }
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
            let Some(finish) = harness.hook_finish_read(&input_read()?)? else {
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

const APPROVES: &str = "This holds a text that, as a whole message to a session, is a person's approval of a merge. Only a person sends that: ask them to, and do not write it for them. Within a longer text it is no approval and is not refused.";

enum Call {
    Shell(ShellCommand),
    Merge(ToolMerge),
}

fn pre_tool(input: String, place: Place) -> Result<Option<Decision>> {
    let harness = harness::get();
    if harness
        .hook_tool_texts_read(&input)
        .iter()
        .any(|t| approve::Message::read(t).is_some())
    {
        return Ok(Some(Decision::Refuse(APPROVES.into())));
    }
    if let Some(posted) = harness.hook_post_read(&input) {
        return Ok(disclosure::tool_decide(&posted));
    }
    let shell = harness.hook_shell_command_read(&input)?.map(Call::Shell);
    let Some(call) = shell.or_else(|| harness.hook_merge_read(&input).map(Call::Merge)) else {
        return Ok(None);
    };
    if let Call::Shell(call) = &call {
        let commands = deploy_guard::commands_find(os::get().as_ref(), &call.script);
        if commands
            .iter()
            .flatten()
            .any(|word| approve::Message::read(word).is_some())
        {
            return Ok(Some(Decision::Refuse(APPROVES.into())));
        }
    }
    let (said, prompts) = match &call {
        Call::Shell(call) => (call.dir.clone(), call.prompts),
        Call::Merge(call) => (call.dir.clone(), call.prompts),
    };
    let dir = dir_or_here(said)?;
    let checkout = vcs::get().workspace_find(&dir).ok();
    let checks = checkout.as_deref().is_some_and(merge_guard::wanted);
    let rules = match (place, &checkout) {
        (Place::Session, _) => SuperviseHooks::Off,
        (Place::Outside, Some(root)) => supervise::rules_wanted(root),
        (Place::Outside, None) => SuperviseHooks::On,
    };
    let merges = match &call {
        Call::Shell(call) => {
            merge_guard::merges(os::get().as_ref(), forge::get().as_ref(), &call.script)
        }
        Call::Merge(_) => true,
    };
    let held = (checks || rules == SuperviseHooks::On) && merges;
    let session = Session {
        harness_input: input,
        dir,
        checkout,
        place,
        prompts,
        checks,
        rules,
    };
    if let (false, Call::Shell(call)) = (merges, &call) {
        return Ok(session.shell_decide(call));
    }
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "nobody listens after the time is up, and the hook has then answered"
        )]
        let _ = tell.send(if held {
            session.merge_decide(&call)
        } else {
            session.other_decide(&call)
        });
    });
    Ok(told.recv_timeout(merge_guard::limit()).unwrap_or_else(|_| {
        Some(if held {
            merge_guard::unanswered(place, prompts)
        } else {
            deploy_guard::unanswered(place, prompts)
        })
    }))
}

struct Session {
    harness_input: String,
    dir: PathBuf,
    checkout: Option<PathBuf>,
    place: Place,
    prompts: Prompts,
    /// Whether a merge waits for its checks.
    checks: bool,
    rules: SuperviseHooks,
}

impl Session {
    fn other_decide(&self, call: &Call) -> Option<Decision> {
        match call {
            Call::Shell(call) => self.shell_decide(call),
            Call::Merge(call) => self.tool_guarded(&call.asked).map(ToolGuarded::decision),
        }
    }

    fn tool_guarded(&self, asked: &MergeAsked) -> Option<ToolGuarded> {
        deploy_guard::tool_decide(
            os::get().as_ref(),
            forge::get().as_ref(),
            asked,
            &self.dir,
            self.checkout.as_ref()?,
            self.place,
            self.prompts,
        )
    }

    fn shell_decide(&self, call: &ShellCommand) -> Option<Decision> {
        let (os, forge) = (os::get(), forge::get());
        let guarded = self.checkout.as_ref().and_then(|root| {
            deploy_guard::decide(
                os.as_ref(),
                forge.as_ref(),
                call,
                &self.dir,
                root,
                self.place,
            )
        });
        let approves =
            supervise::other_approval_decide(os.as_ref(), &call.script, self.place, self.prompts);
        let guarded = stronger(guarded, approves);
        if matches!(guarded, Some(Decision::Refuse(_))) {
            return guarded;
        }
        let ruled = match self.rules {
            SuperviseHooks::Off => None,
            SuperviseHooks::On => supervise::shell_command_decide(
                os.as_ref(),
                vcs::get().as_ref(),
                forge.as_ref(),
                &call.script,
                &self.dir,
            ),
        };
        let decided = stronger(guarded, ruled);
        if matches!(decided, Some(Decision::Refuse(_))) {
            return decided;
        }
        let undisclosed = disclosure::decide(
            os.as_ref(),
            forge.as_ref(),
            self.rules,
            &call.script,
            &self.dir,
        );
        stronger(decided, undisclosed)
    }

    fn merge_decide(&self, call: &Call) -> Option<Decision> {
        let (os, vcs, forge, harness) = (os::get(), vcs::get(), forge::get(), harness::get());
        let session = harness.hook_session_read(&self.harness_input);
        let guard = merge_guard::Merging {
            os: os.as_ref(),
            vcs: vcs.as_ref(),
            forge: forge.as_ref(),
            session: session.as_ref(),
            harness: harness.as_ref(),
            prompts: self.prompts,
            place: self.place,
            root: self.checkout.as_deref().unwrap_or(&self.dir),
            dir: &self.dir,
        };
        let checked = match call {
            _ if !self.checks => None,
            Call::Shell(call) => guard.script_decide(&call.script),
            Call::Merge(call) => guard.tool_decide(&call.asked),
        };
        if matches!(checked, Some(Decision::Refuse(_))) {
            return checked;
        }
        let guarded = match call {
            Call::Shell(call) => self.shell_decide(call).map(ToolGuarded::Asks),
            Call::Merge(call) => self.tool_guarded(&call.asked),
        };
        let named_too_little =
            checked.is_none() && matches!(guarded, Some(ToolGuarded::NamedTooLittle(_)));
        let asked = stronger(checked, guarded.map(ToolGuarded::decision));
        if matches!(asked, Some(Decision::Refuse(_))) && !named_too_little {
            return asked;
        }
        let merges = match call {
            Call::Shell(call) => guard.merges_find(&call.script),
            Call::Merge(call) => vec![merge_guard::Merge {
                asked: call.asked.clone(),
                at: Some(self.dir.clone()),
            }],
        };
        let root = vcs.root_find(&self.dir);
        let state = root.and_then(|root| {
            Ok((
                FileApprovals::open(vcs.as_ref(), &root)?,
                RunLog::open(vcs.as_ref(), &root)?,
                // A setting that cannot be read turns nothing off.
                manifest::risk_mode_read(&root).unwrap_or(risk::Mode::Hold),
                // Where the layer cannot be read, no approval of another change counts.
                layer::read(&root).unwrap_or(Recorded::NotSetUp),
            ))
        });
        let (log, risk, layer) = match &state {
            Ok((_, log, risk, layer)) => (Some(log), *risk, *layer),
            Err(_) => (None, risk::Mode::Hold, Recorded::NotSetUp),
        };
        let look = merge_holds::Look {
            forge: forge.as_ref(),
            log,
            risk,
            dir: &self.dir,
        };
        let seen: Vec<_> = merges.iter().map(|m| Some(look.merge_see(m))).collect();
        let merging = |asked: Option<&Decision>| {
            let others = match (layer, asked, self.place) {
                (Recorded::NotSetUp, _, _) | (_, Some(_), _) | (_, _, Place::Session) => {
                    OtherApprovals::None
                }
                (Recorded::Unnamed | Recorded::Named(_), None, Place::Outside) if self.checks => {
                    OtherApprovals::Answer
                }
                (Recorded::Unnamed | Recorded::Named(_), None, Place::Outside) => {
                    OtherApprovals::ChecksOff
                }
            };
            // An approval is for a merge a person must make, not for what else is asked about here.
            let approvals: &dyn Approvals = match (&state, asked, self.place) {
                (Ok((approvals, ..)), None, Place::Outside) => approvals,
                (Ok(_), _, _) | (Err(_), _, _) => &NoApprovals,
            };
            supervise::Merging {
                os: os.as_ref(),
                forge: forge.as_ref(),
                approvals,
                log,
                place: self.place,
                prompts: self.prompts,
                dir: &self.dir,
                others,
            }
        };
        let by = match call {
            Call::Shell(call) => MergeBy::Script(&call.script),
            Call::Merge(_) => MergeBy::Tool,
        };
        if named_too_little {
            // The guard judges the merge again once it names what it lacks.
            if let Some(refused) = merging(None).approved_unnamed_refuse(by, &seen) {
                return Some(refused);
            }
        }
        let held: Vec<_> = seen
            .into_iter()
            .map(|seen| seen.filter(Held::for_a_person))
            .collect();
        let decided = merging(asked.as_ref()).merge_decide(by, &held);
        stronger(asked, decided)
    }
}

fn stronger(first: Option<Decision>, second: Option<Decision>) -> Option<Decision> {
    match (first, second) {
        (Some(Decision::Refuse(why)), _) | (_, Some(Decision::Refuse(why))) => {
            Some(Decision::Refuse(why))
        }
        (Some(Decision::Ask(first)), Some(Decision::Ask(second))) if first != second => {
            Some(Decision::Ask(format!("{first}\n\n{second}")))
        }
        (Some(Decision::Ask(why)), _) | (_, Some(Decision::Ask(why))) => Some(Decision::Ask(why)),
        (first, second) => first.or(second),
    }
}

fn input_read() -> Result<String> {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    Ok(input)
}

fn dir_or_here(said: Option<PathBuf>) -> Result<PathBuf> {
    Ok(match said {
        Some(dir) => dir,
        None => std::env::current_dir()?,
    })
}
