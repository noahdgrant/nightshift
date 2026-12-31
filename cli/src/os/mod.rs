mod linux;
mod systemd;

use std::cell::RefCell;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Local, NaiveTime};

pub const COMPOUND_WORDS: [&str; 11] = [
    "!", "{", "do", "elif", "else", "function", "if", "then", "time", "until", "while",
];

/// Programs that run the command after them.
pub const RUNNERS: [&str; 14] = [
    "bash", "command", "dash", "env", "eval", "exec", "nice", "nohup", "sh", "sudo", "timeout",
    "xargs", "zsh", "stdbuf",
];

pub fn shell_named(word: &str) -> bool {
    const SHELLS: [&str; 11] = [
        "sh", "bash", "dash", "zsh", "ksh", "ash", "fish", "eval", "source", "ssh", "su",
    ];
    let name = word.rsplit('/').next().unwrap_or(word);
    SHELLS.contains(&name) || matches!(name, "$SHELL" | "${SHELL}")
}

pub fn compound_strip(words: &[String]) -> &[String] {
    let mut rest = words;
    while let Some((first, after)) = rest.split_first() {
        let within = rest.len() < words.len();
        if first == "function" {
            rest = after.get(1..).unwrap_or_default();
        } else if COMPOUND_WORDS.contains(&first.as_str())
            || (within && (assigns(first) || first == "-p"))
        {
            rest = after;
        } else {
            break;
        }
    }
    rest
}

pub fn assigns(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        let name = name.strip_suffix('+').unwrap_or(name);
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

pub trait Os {
    fn process_run(&self, cmd: Command, input: &[u8], timeout: Duration) -> Result<Finished> {
        self.process_stream(cmd, input, timeout, Duration::ZERO, &mut |_| {
            std::ops::ControlFlow::Continue(())
        })
    }

    /// Like `process_run`, and what the process leaves running in its group is ended with it.
    fn group_run(&self, cmd: Command, input: &[u8], timeout: Duration) -> Result<Finished>;

    /// A `tick` of zero gives none.
    fn process_stream(
        &self,
        cmd: Command,
        input: &[u8],
        timeout: Duration,
        tick: Duration,
        on: &mut dyn FnMut(Streamed) -> std::ops::ControlFlow<()>,
    ) -> Result<Finished>;

    fn process_interact(&self, cmd: Command) -> Result<bool>;

    fn process_replace(&self, cmd: Command) -> anyhow::Error;

    fn shell_command(&self, script: &str) -> Command;

    fn script_commands(&self, script: &str) -> Vec<Vec<String>>;

    fn time_now(&self) -> DateTime<Local>;

    /// Fails with [`Stopped`] as soon as a stop is asked of this process.
    fn sleep(&self, duration: Duration) -> Result<()>;

    /// Only what a user may still write, for a filesystem can keep some of its free space for root.
    fn disk_free(&self, path: &Path) -> Result<u64>;

    /// Until the answer is dropped, an interrupt or a request to terminate does not end this
    /// process. Fails while another one is held.
    fn interrupt_catch(&self) -> Result<Interrupts>;

    fn stop_catch(&self) -> Result<()>;

    /// Kills the process, unless it called [`Os::stop_catch`]: that one looks which of its units
    /// was asked to stop, and goes on.
    fn process_kill(&self, pid: u32) -> Result<()>;

    fn runner_stop_catch(&self) -> Result<()>;

    fn runner_stop(&self, pid: u32, stop: RunnerStop) -> Result<()>;

    fn runner_install(&self, runner: &Runner) -> Result<Installed>;

    /// Returns whether there was one.
    fn runner_remove(&self, root: &Path) -> Result<bool>;

    fn runner_check(&self, runner: &Runner) -> Result<RunnerState>;
}

pub struct Runner {
    /// The main checkout.
    pub root: PathBuf,
    pub ns: PathBuf,
    /// The `PATH` the night's tools are found by.
    pub path: String,
    pub start: NaiveTime,
    pub until: NaiveTime,
}

#[derive(Debug)]
pub struct Installed {
    pub files: Vec<PathBuf>,
    pub changed: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RunnerState {
    NotInstalled,
    Current,
    Differs,
}

pub enum Streamed<'a> {
    /// With its newline, when it has one.
    Line(&'a [u8]),
    /// How long the child has run.
    Tick(Duration),
}

pub struct Finished {
    /// `None` when it ran out of time and was killed.
    pub success: Option<bool>,
    /// `None` when it was killed, by `ns` or by a signal.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
}

/// Closes the input after it. A child that ends without reading all of it closes the pipe, which is
/// no failure here: how the child ended tells its caller what came of it.
pub fn child_feed(mut stdin: ChildStdin, input: &[u8]) {
    match stdin.write_all(input) {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => {
            eprintln!("ns: a process was not given all its input: {e}");
        }
        Ok(()) | Err(_) => {}
    }
}

pub struct Interrupts {
    caught: Arc<AtomicBool>,
    /// Whether such a signal ends the process.
    ends: Arc<AtomicBool>,
}

impl Interrupts {
    pub fn asked(&self) -> bool {
        self.caught.load(Ordering::SeqCst)
    }

    /// Whether one came until now. The next one ends the process.
    pub fn release(self) -> bool {
        let caught = Arc::clone(&self.caught);
        drop(self);
        caught.load(Ordering::SeqCst)
    }
}

impl Drop for Interrupts {
    fn drop(&mut self) {
        self.ends.store(true, Ordering::SeqCst);
    }
}

/// The signal cannot say which unit it is for, so each thread then asks for its own.
static STOP: LazyLock<Arc<AtomicBool>> = LazyLock::new(|| Arc::new(AtomicBool::new(false)));

type StopAsked = Box<dyn Fn() -> bool>;

thread_local! {
    /// Of the unit this thread works on. Outside a unit there is none, so a stop that arrives as
    /// the unit ends never reaches a program run after it, such as the command that tells the night
    /// ended.
    static ARMED: RefCell<Option<StopAsked>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The unit waits for the person who stopped it.
    ByRequest,
    /// The unit is left as it was, for the next night.
    RunnerStop,
}

impl Stop {
    /// As the `stopped` event of the run log has it.
    pub fn name(self) -> &'static str {
        match self {
            Stop::ByRequest => "by_request",
            Stop::RunnerStop => "runner_stop",
        }
    }
}

/// `ns unit stop` wins over the runner's stop, for it names the unit.
pub fn stop_requested() -> Option<Stop> {
    let asked = STOP.load(Ordering::SeqCst)
        && ARMED.with_borrow(|armed| armed.as_ref().is_some_and(|asked| asked()));
    if asked {
        Some(Stop::ByRequest)
    } else if RUNNER_ARMED.load(Ordering::SeqCst) && RUNNER_NOW.load(Ordering::SeqCst) {
        Some(Stop::RunnerStop)
    } else {
        None
    }
}

/// [`Os::stop_catch`] comes first, before anything names this process as the unit's, or a stop
/// kills the process.
pub fn stop_arm(asked: impl Fn() -> bool + 'static) {
    ARMED.set(Some(Box::new(asked)));
}

pub fn stop_disarm() {
    ARMED.set(None);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunnerStop {
    AfterUnit,
    Now,
}

static RUNNER_AFTER_UNIT: LazyLock<Arc<AtomicBool>> =
    LazyLock::new(|| Arc::new(AtomicBool::new(false)));

static RUNNER_NOW: LazyLock<Arc<AtomicBool>> = LazyLock::new(|| Arc::new(AtomicBool::new(false)));

/// Off once the sessions of the night ended, so a stop at once never kills the command that tells
/// the night ended.
static RUNNER_ARMED: AtomicBool = AtomicBool::new(false);

/// Called before the night's lock names this process, so no stop meets the default action of its
/// signal, which would end `ns` with no summary written.
pub fn runner_stop_arm(os: &dyn Os) -> Result<()> {
    os.runner_stop_catch()?;
    RUNNER_ARMED.store(true, Ordering::SeqCst);
    Ok(())
}

pub fn runner_stop_disarm() {
    RUNNER_ARMED.store(false, Ordering::SeqCst);
}

pub fn runner_stop_requested() -> Option<RunnerStop> {
    if RUNNER_NOW.load(Ordering::SeqCst) {
        Some(RunnerStop::Now)
    } else if RUNNER_AFTER_UNIT.load(Ordering::SeqCst) {
        Some(RunnerStop::AfterUnit)
    } else {
        None
    }
}

#[derive(Debug)]
pub struct Stopped(pub Stop);

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self.0 {
            Stop::ByRequest => "stopped by request",
            Stop::RunnerStop => "stopped with the runner",
        })
    }
}

impl std::error::Error for Stopped {}

pub fn stopped_of(error: &anyhow::Error) -> Option<Stop> {
    error
        .chain()
        .find_map(|e| e.downcast_ref::<Stopped>())
        .map(|s| s.0)
}

pub fn get() -> Box<dyn Os> {
    Box::new(linux::Linux)
}
