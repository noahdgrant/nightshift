use std::io::Read;
use std::path::PathBuf;

use anyhow::Result;
use clap::{Args as ClapArgs, ValueEnum};

use crate::approvals::{Approvals, FileApprovals, NoApprovals};
use crate::containment::{place_find, Place};
use crate::harness::{Decision, Prompts, ShellCommand, ToolMerge};
use crate::layer::{self, Layer, Recorded};
use crate::manifest::SuperviseHooks;
use crate::runlog::RunLog;
use crate::states::risk;
use crate::supervise::{MergeBy, OtherApprovals};
use crate::{
    deploy_guard, finish, forge, harness, manifest, merge_guard, merge_holds, os, supervise, vcs,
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
    /// Read the harness's description of a prompt on stdin and keep where the workspace stands.
    Prompt,
    /// Read the harness's description of a session that is about to finish on stdin, and tell it to
    /// run the checks when they have not passed on what it changed.
    Finish,
}

/// What the hooks `ns init` and `ns repository sync` install run, in a session a person drives.
/// None changes anything in the workspace. In a session `ns` started for a unit, they only refuse a
/// merge whose checks have not passed or that a person must make, an approval of such merges, and
/// what the deploy page guards: the other rules are for the session that supervises `ns`, and the
/// checks run after a unit's session.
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
    if !held {
        return Ok(match &call {
            Call::Shell(call) => session.shell_decide(call),
            Call::Merge(_) => None,
        });
    }
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // Nobody listens after the time is up.
        let _ = tell.send(session.merge_decide(&call));
    });
    // The thread may also have ended badly.
    Ok(told
        .recv_timeout(merge_guard::limit())
        .unwrap_or_else(|_| Some(merge_guard::unanswered(place, prompts))))
}

/// The session a tool call is from, and what holds it there.
struct Session {
    /// What the harness gave the hook.
    harness_input: String,
    dir: PathBuf,
    /// The top of the checkout it is in.
    checkout: Option<PathBuf>,
    place: Place,
    prompts: Prompts,
    /// Whether its merges wait for their checks.
    checks: bool,
    rules: SuperviseHooks,
}

impl Session {
    /// What the deploy page and the rules of `ns-supervise` say of `call`, but for its merges, and
    /// what is said when it approves merges.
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
        if self.rules == SuperviseHooks::Off || matches!(guarded, Some(Decision::Refuse(_))) {
            return guarded;
        }
        let ruled = supervise::shell_command_decide(
            os.as_ref(),
            vcs::get().as_ref(),
            forge.as_ref(),
            &call.script,
            &self.dir,
        );
        stronger(guarded, ruled)
    }

    /// What is said of `call`, which merges: whether its checks have passed, then what else holds it,
    /// then whether a person must merge.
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
        let ruled = match call {
            Call::Shell(call) => self.shell_decide(call),
            Call::Merge(_) => None,
        };
        let mut asked = stronger(checked, ruled);
        if matches!(asked, Some(Decision::Refuse(_))) {
            return asked;
        }
        let merges = match call {
            Call::Shell(call) => guard.merges_find(&call.script),
            Call::Merge(call) => vec![merge_guard::Merge {
                asked: call.asked.clone(),
                at: Some(self.dir.clone()),
            }],
        };
        // Outside a repository there is nothing to approve or log: no merge is allowed.
        let root = vcs.root_find(&self.dir);
        let state = root.and_then(|root| {
            Ok((
                FileApprovals::open(vcs.as_ref(), &root)?,
                RunLog::open(vcs.as_ref(), &root)?,
                // A setting that cannot be read turns nothing off.
                manifest::risk_mode_read(&root).unwrap_or(risk::Mode::Hold),
                layer::read(&root).map_or(Layer::Framework, Recorded::layer),
            ))
        });
        let (log, risk, layer) = match &state {
            Ok((_, log, risk, layer)) => (Some(log), *risk, *layer),
            Err(_) => (None, risk::Mode::Hold, Layer::Framework),
        };
        let look = merge_holds::Look {
            forge: forge.as_ref(),
            log,
            risk,
            dir: &self.dir,
        };
        let held: Vec<_> = merges.iter().map(|merge| look.held_find(merge)).collect();
        // The deploy page reads commands. An approval must not carry a tool past it.
        if let (Call::Merge(_), Some(root)) = (call, &self.checkout) {
            for held in held.iter().flatten().filter(|held| held.other_coverable()) {
                if let merge_holds::Held::For { seen, .. } = held {
                    let branch = &seen.head.branch;
                    let (place, prompts) = (self.place, self.prompts);
                    let guarded =
                        deploy_guard::branch_decide(os.as_ref(), root, branch, place, prompts);
                    asked = stronger(asked, guarded);
                }
            }
        }
        let others = match (layer, &asked, self.place) {
            (Layer::Factory, None, Place::Outside) if self.checks => OtherApprovals::Answer,
            (Layer::Factory, None, Place::Outside) => OtherApprovals::ChecksOff,
            (Layer::Factory | Layer::Framework, _, _) => OtherApprovals::None,
        };
        // An approval is for a merge a person must make, not for what else is asked about here.
        let approvals: &dyn Approvals = match (&state, &asked, self.place) {
            (Ok((approvals, ..)), None, Place::Outside) => approvals,
            (Ok(_), _, _) | (Err(_), _, _) => &NoApprovals,
        };
        let merging = supervise::Merging {
            os: os.as_ref(),
            forge: forge.as_ref(),
            approvals,
            log,
            place: self.place,
            prompts: self.prompts,
            dir: &self.dir,
            others,
        };
        let by = match call {
            Call::Shell(call) => MergeBy::Script(&call.script),
            Call::Merge(_) => MergeBy::Tool,
        };
        stronger(asked, merging.merge_decide(by, &held))
    }
}

/// The decision that holds when both are given: a refusal wins over a question, and a question over
/// an allowance.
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
