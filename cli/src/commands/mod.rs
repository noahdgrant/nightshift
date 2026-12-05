//! One file per command. A command's file holds its arguments and its `run`.

mod auto;
mod check;
mod config;
mod define;
mod doctor;
mod eval;
mod grades;
mod hook;
mod improve;
mod init;
mod log;
mod plan;
mod retro;
mod run;
mod runner;
mod self_;
mod status;
mod sync;
mod triage;
mod troubleshoot;
mod upgrade;
mod wait;
mod workspace;

use anyhow::Result;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum Command {
    /// Work through the repository's units unattended.
    Auto(auto::Args),
    /// Set how ns reaches the forge on this machine.
    Config(config::Args),
    /// Run the repository's checks on this workspace.
    Check(check::Args),
    /// Work out a spec for a vague unit with you, then plan it.
    Define(define::Args),
    /// Check that the repository and this machine are set up for ns.
    Doctor(doctor::Args),
    /// What the hooks that hold a supervising session to ns-supervise run.
    Hook(hook::Args),
    /// Show each rubric's pass rate per week, per ns version and per model of a unit's build state.
    Grades(grades::Args),
    /// File a unit for each cause that three graded units failed on.
    Improve(improve::Args),
    /// Show what a unit's harness sessions said and ran.
    Log(log::Args),
    /// Measure a skill on cases whose right answer is known. Makes real harness calls.
    Eval(eval::Args),
    /// Cut a unit into slices and make it ready for the agent.
    Plan(plan::Args),
    /// Pin the repository to this version of ns.
    Init(init::Args),
    /// Grade a unit whose change request a person merged, once.
    Retro(retro::Args),
    /// Move a unit through the states, printing each move.
    Run(run::Args),
    /// Start `ns auto` on a schedule, unattended.
    Runner(runner::Args),
    /// Show where each unit stands.
    Status(status::Args),
    /// Write the skills where the repository's harnesses find them.
    Sync(sync::Args),
    /// Change the version of ns the repository is pinned to.
    Upgrade(upgrade::Args),
    /// Manage the versions of ns installed on this machine.
    #[command(name = "self")]
    SelfManage(self_::Args),
    /// Diagnose a bug nobody has reproduced and send the unit on.
    Troubleshoot(troubleshoot::Args),
    /// Decide what a unit needs next and record it on the forge.
    Triage(triage::Args),
    /// Block until a unit needs attention or the night ends, and print that move.
    Wait(wait::Args),
    /// Create and remove a unit's workspace.
    Workspace(workspace::Args),
}

pub fn run(command: Command) -> Result<()> {
    match command {
        Command::Auto(args) => auto::run(args),
        Command::Check(args) => check::run(args),
        Command::Config(args) => config::run(args),
        Command::Define(args) => define::run(args),
        Command::Doctor(args) => doctor::run(args),
        Command::Eval(args) => eval::run(args),
        Command::Grades(args) => grades::run(args),
        Command::Hook(args) => hook::run(args),
        Command::Improve(args) => improve::run(args),
        Command::Init(args) => init::run(args),
        Command::Log(args) => log::run(args),
        Command::Plan(args) => plan::run(args),
        Command::Retro(args) => retro::run(args),
        Command::Run(args) => run::run(args),
        Command::Runner(args) => runner::run(args),
        Command::Status(args) => status::run(args),
        Command::Sync(args) => sync::run(args),
        Command::Upgrade(args) => upgrade::run(args),
        Command::SelfManage(args) => self_::run(args),
        Command::Triage(args) => triage::run(args),
        Command::Troubleshoot(args) => troubleshoot::run(args),
        Command::Wait(args) => wait::run(args),
        Command::Workspace(args) => workspace::run(args),
    }
}
