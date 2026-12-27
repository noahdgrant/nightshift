//! One file per command. A command's file holds its arguments and its `run`.

mod approve;
pub mod auto;
mod check;
mod config;
mod define;
mod doctor;
mod eval;
mod event;
mod grades;
mod hold;
mod hook;
mod improve;
pub mod init;
mod log;
mod new;
mod plan;
mod retro;
mod run;
mod runner;
mod scan;
mod self_;
mod session;
mod signal;
mod status;
mod stop;
mod sync;
mod triage;
mod troubleshoot;
mod upgrade;
mod wait;
mod workspace;

use anyhow::Result;
use clap::Subcommand;

use crate::{layer, vcs};

// The nouns. Each command is `ns <noun> <verb>`; a noun alone lists its verbs. `init`,
// `check` and `doctor` are the bare verbs at the top, as `ns-design-cli` allows.
#[derive(Subcommand)]
pub enum Command {
    /// Set the repository up: the framework, and with --factory the factory too.
    Init(init::Args),
    /// Take a unit from the forge to a merged change, and see where each unit stands.
    #[command(subcommand, arg_required_else_help = true)]
    Unit(Unit),
    /// Run the sessions a supervised run of a unit offers, one at a time.
    #[command(subcommand, arg_required_else_help = true)]
    Session(Session),
    /// Create and remove a unit's workspace, and prune those of merged units.
    #[command(subcommand, arg_required_else_help = true)]
    Workspace(Workspace),
    /// Run the repository's checks on this workspace.
    Check(check::Args),
    /// Work through the repository's units unattended, now or each night.
    #[command(subcommand, arg_required_else_help = true)]
    Runner(Runner),
    /// Keep what ns writes in the repository current.
    #[command(subcommand, arg_required_else_help = true)]
    Repository(Repository),
    /// Check that the repository and this machine are set up for ns.
    Doctor(doctor::Args),
    /// Change the version of ns the repository is pinned to.
    #[command(subcommand, arg_required_else_help = true)]
    Pin(Pin),
    /// Read the units' grades and file units for what they keep failing on.
    #[command(subcommand, arg_required_else_help = true)]
    Grade(Grade),
    /// Watch what the project runs, and file a unit for what goes wrong there.
    #[command(subcommand, arg_required_else_help = true)]
    Signal(Signal),
    /// Read a part of the code again for security faults and drift from the coding standards.
    #[command(subcommand, arg_required_else_help = true)]
    Scan(Scan),
    /// Measure a skill on cases whose right answer is known. Makes real harness calls.
    #[command(subcommand, arg_required_else_help = true)]
    Eval(Eval),
    /// Replay past units on models to compare them. Makes real harness calls.
    #[command(subcommand, arg_required_else_help = true)]
    Replay(Replay),
    /// What the hooks that hold a supervising session to ns-supervise run.
    #[command(subcommand, arg_required_else_help = true)]
    Hook(Hook),
    /// Read the run log: every unit's moves, however each was started.
    #[command(subcommand, arg_required_else_help = true)]
    Event(Event),
    /// Install the versions of ns this machine runs, and the skill that sets a repository up.
    #[command(name = "self", subcommand, arg_required_else_help = true)]
    Self_(Self_),
    /// Set how ns reaches the forge on this machine.
    #[command(subcommand, arg_required_else_help = true)]
    Forge(Forge),
}

#[derive(Subcommand)]
pub enum Unit {
    /// File a new unit on the forge with the labels, the parent and the blockers it needs.
    New(new::Args),
    /// Decide what a unit needs next and record it on the forge.
    Triage(triage::Args),
    /// Work out a spec for a vague unit with you, then plan it.
    Define(define::Args),
    /// Plan how a unit is built, slice by slice, and make it ready for the agent.
    Plan(plan::Args),
    /// Diagnose a bug nobody has reproduced and send the unit on.
    Troubleshoot(troubleshoot::Args),
    /// Move a unit through the states, printing each move.
    Run(run::Args),
    /// End the run of a unit now, in the state it is in, to resume it later.
    Stop(stop::Args),
    /// List the open units and where each stands. Changes nothing.
    List(status::ListArgs),
    /// Show one unit in full. Changes nothing.
    Show(status::ShowArgs),
    /// Show what a unit's harness sessions said and ran.
    Log(log::Args),
    /// Block until a unit needs attention or the night ends, and print that move.
    Wait(wait::Args),
    /// Grade a unit whose change request a person merged, once.
    Grade(retro::Args),
    /// Approve a unit's spec or plan, or ahead of time the merge of change requests that wait for a
    /// person.
    Approve(approve::Args),
    /// Hold ready units back from the runner, so it skips them until they are released.
    Hold(hold::HoldArgs),
    /// Give held units back to the runner.
    Release(hold::ReleaseArgs),
}

#[derive(Subcommand)]
pub enum Session {
    /// List the offers that have not ended. Changes nothing.
    List(session::ListArgs),
    /// Show one offer. Changes nothing.
    Show(session::ShowArgs),
    /// Claim an open offer and print the workspace, the rules and the prompt of its session.
    Start(session::StartArgs),
    /// End a claimed offer with the session's final reply, read on stdin.
    End(session::EndArgs),
    /// Stop a claimed offer whose session will not finish: give it up, or report a usage limit.
    Stop(session::StopArgs),
}

#[derive(Subcommand)]
pub enum Workspace {
    /// Create a unit's workspace, or print the one that exists.
    New(workspace::NewArgs),
    /// Remove a unit's workspace and keep its branch.
    Remove(workspace::RemoveArgs),
    /// Grade, then remove, the workspace and branch of each unit whose change request merged.
    Prune(workspace::PruneArgs),
}

#[derive(Subcommand)]
pub enum Runner {
    /// Work through the repository's units unattended, now.
    Start(Box<auto::Args>),
    /// Start `ns runner start` for this repository each night, from its `[runner]` times, and
    /// keep a summary of each night.
    #[command(after_help = "\
Needs Linux with systemd, whose user service and timer it writes. The night runs without --merge,
so a person merges each change request, and ns grade improve runs after it. Run it again after a
change to `[runner]` in .nightshift/nightshift.toml or a move to another ns.")]
    Install,
    /// Stop starting `ns runner start` for this repository and delete what `install` wrote.
    Remove,
    /// End the night of the `ns runner start` that runs, once its unit ends or, with --now, at once.
    Stop(runner::StopArgs),
}

#[derive(Subcommand)]
pub enum Repository {
    /// Write the skills where the repository's harnesses find them.
    Sync(sync::Args),
}

#[derive(Subcommand)]
pub enum Pin {
    /// Pin the repository to a version of ns.
    Set(upgrade::Args),
}

#[derive(Subcommand)]
pub enum Grade {
    /// Show each rubric's pass rate per week, per ns version and per model of a unit's build
    /// state.
    List(grades::Args),
    /// File a unit for each cause that three graded units failed on.
    Improve(improve::Args),
}

#[derive(Subcommand)]
pub enum Signal {
    /// Run the repository's signals, and file a unit for each that crossed its threshold.
    Run(signal::Args),
}

#[derive(Subcommand)]
pub enum Scan {
    /// Scan today's part of the code, and file a unit for each of its worst findings.
    Run(scan::RunArgs),
    /// Print what each scan so far read, found and cost, and the withheld findings that wait.
    List,
}

#[derive(Subcommand)]
pub enum Eval {
    /// Run the intent, spec, plan, review (verifiers included) or verify skill on its cases and
    /// report how often it is right. Every run is one or more real harness calls and costs
    /// subscription time.
    ///
    /// Prints one JSON object. A run is right when it gives the expected verdict or, for a review
    /// case that names its defect, when a finding of that defect was confirmed. A run of intent,
    /// spec or plan is a conversation with a scripted person, and is right when its text holds what
    /// the case says it should and lacks what it should not. Exits 0 when every
    /// run was right or, with `--against`, when no case is `worse` or `unclear`, and 1 otherwise. A run that went wrong
    /// itself counts under `errors`, not `wrong`. A usage limit ends the runs and is in no count.
    Run(eval::RunArgs),
    /// Write the change a commit made, and the unit it was for, as a case in evals/review. Use
    /// it after a defect got past review, so the change that carried it is a case.
    Add(eval::AddArgs),
    /// List merged units worth keeping as review cases. Changes nothing and starts no session.
    Suggest(eval::SuggestArgs),
}

#[derive(Subcommand)]
pub enum Replay {
    /// Replay the cases in evals/replay on each model and show how many pass, against the tokens
    /// they cost. Every replay is a build and a grading session and costs subscription time. With
    /// `--risk`, ask the risk classifier about changes that merged instead, one session each.
    Run(eval::ReplayArgs),
    /// Keep a past unit as a case in evals/replay: its text and the commit its change request was
    /// made on.
    Add(eval::AddReplayArgs),
}

#[derive(Subcommand)]
pub enum Hook {
    /// Run what a hook runs on a session's event.
    Run(hook::Args),
}

#[derive(Subcommand)]
pub enum Event {
    /// Print the events of the repository's run log, oldest first. Changes nothing.
    List(event::ListArgs),
}

#[derive(Subcommand)]
pub enum Self_ {
    /// Download a version of ns from its release, so a repository pinned to it can run, and put this
    /// ns's `ns-setup` skill with your own skills. With no version, only the skill.
    Install(self_::Args),
}

#[derive(Subcommand)]
pub enum Forge {
    /// Name the account whose login ns uses for the forge. A `GH_TOKEN` already set wins.
    Set(config::Args),
}

/// Whether the command works on units, which only a repository with the factory has. Those that
/// stop or remove what a factory left behind go on without it, as does the hooks' own command.
fn factory_needed(command: &Command) -> bool {
    match command {
        Command::Unit(verb) => !matches!(verb, Unit::Stop(_)),
        Command::Workspace(verb) => match verb {
            Workspace::New(_) => true,
            Workspace::Remove(_) | Workspace::Prune(_) => false,
        },
        Command::Session(_) | Command::Signal(_) | Command::Scan(_) => true,
        Command::Grade(_) | Command::Replay(_) | Command::Event(_) => true,
        Command::Runner(verb) => match verb {
            Runner::Start(_) | Runner::Install => true,
            Runner::Stop(_) | Runner::Remove => false,
        },
        Command::Eval(verb) => match verb {
            Eval::Add(_) | Eval::Suggest(_) => true,
            Eval::Run(_) => false,
        },
        Command::Init(_) | Command::Check(_) | Command::Doctor(_) => false,
        Command::Repository(_) | Command::Pin(_) | Command::Hook(_) => false,
        Command::Self_(_) | Command::Forge(_) => false,
    }
}

pub fn run(command: Command) -> Result<()> {
    if factory_needed(&command) {
        let (vcs, here) = (vcs::get(), std::env::current_dir()?);
        layer::factory_require(&vcs.root_find(&here)?, &vcs.workspace_find(&here)?)?;
    }
    match command {
        Command::Init(args) => init::run(args),
        Command::Unit(verb) => match verb {
            Unit::New(args) => new::run(args),
            Unit::Triage(args) => triage::run(args),
            Unit::Define(args) => define::run(args),
            Unit::Plan(args) => plan::run(args),
            Unit::Troubleshoot(args) => troubleshoot::run(args),
            Unit::Run(args) => run::run(args),
            Unit::Stop(args) => stop::run(args),
            Unit::List(args) => status::run(args.into()),
            Unit::Show(args) => status::run(args.into()),
            Unit::Log(args) => log::run(args),
            Unit::Wait(args) => wait::run(args),
            Unit::Grade(args) => retro::run(args),
            Unit::Approve(args) => approve::run(args),
            Unit::Hold(args) => hold::hold(args),
            Unit::Release(args) => hold::release(args),
        },
        Command::Session(verb) => match verb {
            Session::List(args) => session::list(args),
            Session::Show(args) => session::show(args),
            Session::Start(args) => session::start(args),
            Session::End(args) => session::end(args),
            Session::Stop(args) => session::stop(args),
        },
        Command::Workspace(verb) => match verb {
            Workspace::New(args) => workspace::new(args),
            Workspace::Remove(args) => workspace::remove(args),
            Workspace::Prune(args) => workspace::prune(args),
        },
        Command::Check(args) => check::run(args),
        Command::Doctor(args) => doctor::run(args),
        Command::Runner(verb) => match verb {
            Runner::Start(args) => auto::run(*args),
            Runner::Install => runner::run(runner::Action::Install),
            Runner::Remove => runner::run(runner::Action::Remove),
            Runner::Stop(args) => runner::stop(args),
        },
        Command::Repository(Repository::Sync(args)) => sync::run(args),
        Command::Pin(Pin::Set(args)) => upgrade::run(args),
        Command::Grade(verb) => match verb {
            Grade::List(args) => grades::run(args),
            Grade::Improve(args) => improve::run(args),
        },
        Command::Signal(Signal::Run(args)) => signal::run(args),
        Command::Scan(verb) => match verb {
            Scan::Run(args) => scan::run(args),
            Scan::List => scan::list(),
        },
        Command::Eval(verb) => match verb {
            Eval::Run(args) => eval::run(args),
            Eval::Add(args) => eval::add(args),
            Eval::Suggest(args) => eval::suggest(args),
        },
        Command::Replay(verb) => match verb {
            Replay::Run(args) => eval::replay_run(args),
            Replay::Add(args) => eval::replay_add(args),
        },
        Command::Hook(Hook::Run(args)) => hook::run(args),
        Command::Event(Event::List(args)) => event::list(args),
        Command::Self_(Self_::Install(args)) => self_::run(args),
        Command::Forge(Forge::Set(args)) => config::run(args),
    }
}
