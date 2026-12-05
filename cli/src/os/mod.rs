//! The operating system behind one trait: processes, the shell, links and where the user's files
//! live. Everything specific to one lives in its own file.

mod linux;
mod systemd;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Local, NaiveTime};

pub trait Os {
    /// Starts `cmd` and waits for it, at most `timeout`. A piped stdin is fed `input` and closed;
    /// a piped stdout is collected. A child out of time is killed with everything it started.
    fn process_run(&self, cmd: Command, input: &[u8], timeout: Duration) -> Result<Finished> {
        self.process_stream(cmd, input, timeout, Duration::ZERO, &mut |_| {})
    }

    /// Like [`Os::process_run`], and `on` is called for each line of a piped stdout when it
    /// arrives, and with the time since the start every `tick` while the child runs (`tick` zero:
    /// never). The whole stdout is still collected in the result.
    fn process_stream(
        &self,
        cmd: Command,
        input: &[u8],
        timeout: Duration,
        tick: Duration,
        on: &mut dyn FnMut(Streamed),
    ) -> Result<Finished>;

    /// Starts `cmd` on the user's terminal and waits for it. The user works with it, so it has no
    /// time limit. Returns whether it exited with success.
    fn process_interact(&self, cmd: Command) -> Result<bool>;

    /// Replaces this process with `cmd`, which keeps its environment, arguments and terminal.
    /// Returns only the reason it could not.
    fn process_replace(&self, cmd: Command) -> anyhow::Error;

    /// A command that runs `script` in the system's shell.
    fn shell_command(&self, script: &str) -> Command;

    /// The simple commands of `script`, as the system's shell would split it, each as its words
    /// with the quoting taken off. Text inside quotes stays one word, so a command named only in
    /// an argument is not one of them. A redirection and its target are not words, and
    /// substitutions are not read.
    fn script_commands(&self, script: &str) -> Vec<Vec<String>>;

    /// The time of day by the clock on the wall.
    fn time_now(&self) -> DateTime<Local>;

    /// Blocks for `duration`.
    fn sleep(&self, duration: Duration);

    /// From now on, an interrupt or a request to terminate sets the flag returned instead of
    /// ending the process, so the caller can stop where it is safe and exit as it chooses.
    fn interrupt_catch(&self) -> Result<Arc<AtomicBool>>;

    /// From now on, the signal [`Os::process_kill`] sends sets the flag [`stop_requested`] reads
    /// instead of ending the process. Calling it again changes nothing.
    fn stop_catch(&self) -> Result<()>;

    /// Asks the process `pid` to stop the unit it runs. One that called [`Os::stop_catch`] kills
    /// the child it runs at once, with its group, and goes on to report the stop; any other
    /// process is killed. Fails when there is no such process.
    fn process_kill(&self, pid: u32) -> Result<()>;

    /// Writes what starts `ns runner start` for `runner.root` on a schedule, and turns the schedule on.
    /// Changes nothing that is already as `runner` says.
    fn runner_install(&self, runner: &Runner) -> Result<Installed>;

    /// Turns off and deletes the runner of the repository at `root`. Returns whether there was one.
    fn runner_remove(&self, root: &Path) -> Result<bool>;

    /// Whether the installed runner is the one `runner` describes.
    fn runner_check(&self, runner: &Runner) -> Result<RunnerState>;
}

/// What a runner is told about the repository it starts `ns` for.
pub struct Runner {
    /// The repository's main checkout, where `ns runner start` runs.
    pub root: PathBuf,
    /// The `ns` that starts the night: the one that installed the runner.
    pub ns: PathBuf,
    /// The `PATH` the night's tools (`git`, the forge's CLI, the harness) are found by.
    pub path: String,
    /// When the night starts.
    pub start: NaiveTime,
    /// The time of day `ns runner start` stops starting units.
    pub until: NaiveTime,
}

#[derive(Debug)]
pub struct Installed {
    /// The files that make up the runner.
    pub files: Vec<PathBuf>,
    /// Whether any of them was written, because it was new or different.
    pub changed: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RunnerState {
    NotInstalled,
    /// Installed, and it matches the settings and the running `ns`.
    Current,
    /// Installed, and it differs from what `ns runner install` would write now.
    Differs,
}

/// What happens while a child runs.
pub enum Streamed<'a> {
    /// A line of stdout, with its newline when it has one.
    Line(&'a [u8]),
    /// The child has run this long.
    Tick(Duration),
}

pub struct Finished {
    /// Whether the child exited with success. `None` when it ran out of time and was killed.
    pub success: Option<bool>,
    /// What the child printed to a piped stdout, up to the end or the kill.
    pub stdout: Vec<u8>,
}

/// Set when a stop was asked of this process, once [`Os::stop_catch`] was called. An `Arc` because
/// the signal handler holds it.
static STOP: LazyLock<Arc<AtomicBool>> = LazyLock::new(|| Arc::new(AtomicBool::new(false)));

/// Set while this process holds a unit's lock, so a stop that arrives as the unit ends never
/// reaches a program run after it, such as the command that tells the night ended.
static ARMED: AtomicBool = AtomicBool::new(false);

/// Whether a stop was asked of the unit this process holds since [`stop_arm`].
pub fn stop_requested() -> bool {
    ARMED.load(Ordering::SeqCst) && STOP.load(Ordering::SeqCst)
}

/// Catches the stop with `os` and forgets one asked before, so a stop from now on is this unit's.
/// Called before the unit's lock names this process, so the stop is never its default action.
pub fn stop_arm(os: &dyn Os) -> Result<()> {
    os.stop_catch()?;
    STOP.store(false, Ordering::SeqCst);
    ARMED.store(true, Ordering::SeqCst);
    Ok(())
}

/// Ends the unit's hold on the stop: a stop asked from now on changes nothing.
pub fn stop_disarm() {
    ARMED.store(false, Ordering::SeqCst);
}

/// A child killed, or never started, because a stop was asked of this process.
#[derive(Debug)]
pub struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("stopped by request")
    }
}

impl std::error::Error for Stopped {}

/// Whether `error` is, or was caused by, a stop asked of this process.
pub fn stopped_of(error: &anyhow::Error) -> bool {
    error.chain().any(|e| e.is::<Stopped>())
}

/// The operating system `ns` runs on. The only place one is chosen.
pub fn get() -> Box<dyn Os> {
    Box::new(linux::Linux)
}
