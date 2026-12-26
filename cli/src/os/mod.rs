//! The operating system behind one trait: processes, the shell, links and where the user's files
//! live. Everything specific to one lives in its own file.

mod linux;
mod systemd;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Local, NaiveTime};

/// Words of the shell that a command may follow in a loop, a condition, a negation or a group. The
/// shell takes them for no part of the command.
pub const COMPOUND_WORDS: [&str; 11] = [
    "!", "{", "do", "elif", "else", "function", "if", "then", "time", "until", "while",
];

/// Programs that run the command after them, as [`COMPOUND_WORDS`] do.
pub const RUNNERS: [&str; 14] = [
    "bash", "command", "dash", "env", "eval", "exec", "nice", "nohup", "sh", "sudo", "timeout",
    "xargs", "zsh", "stdbuf",
];

/// Whether `word` of a command names a shell, or what runs its input or its words as one does.
pub fn shell_named(word: &str) -> bool {
    const SHELLS: [&str; 11] = [
        "sh", "bash", "dash", "zsh", "ksh", "ash", "fish", "eval", "source", "ssh", "su",
    ];
    let name = word.rsplit('/').next().unwrap_or(word);
    SHELLS.contains(&name) || matches!(name, "$SHELL" | "${SHELL}")
}

/// The command in `words`, one of [`Os::script_commands`], without the [`COMPOUND_WORDS`] before it
/// and the variables set after those, the name of a `function` and the `-p` of `time`.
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

/// Whether `word` sets a variable, or adds to one, when it stands before a command.
pub fn assigns(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        let name = name.strip_suffix('+').unwrap_or(name);
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

pub trait Os {
    /// Starts `cmd` and waits for it, at most `timeout`. A piped stdin is fed `input` and closed;
    /// a piped stdout is collected. A child out of time is killed with everything it started.
    fn process_run(&self, cmd: Command, input: &[u8], timeout: Duration) -> Result<Finished> {
        self.process_stream(cmd, input, timeout, Duration::ZERO, &mut |_| {
            std::ops::ControlFlow::Continue(())
        })
    }

    /// Like [`Os::process_run`], and `on` is called for each line of a piped stdout when it
    /// arrives, and with the time since the start every `tick` while the child runs (`tick` zero:
    /// never). When `on` breaks, the child is killed at once with everything it started, and has not
    /// exited with success. The whole stdout is still collected in the result.
    fn process_stream(
        &self,
        cmd: Command,
        input: &[u8],
        timeout: Duration,
        tick: Duration,
        on: &mut dyn FnMut(Streamed) -> std::ops::ControlFlow<()>,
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
    /// substitutions are not read. The commands of a here-document follow the others when `script`
    /// gives it to a shell, or runs the file it is written to.
    fn script_commands(&self, script: &str) -> Vec<Vec<String>>;

    /// The time of day by the clock on the wall.
    fn time_now(&self) -> DateTime<Local>;

    /// Blocks for `duration`, or until a stop is asked of this process ([`stop_requested`]),
    /// which it returns as [`Stopped`]. So no wait, such as for a usage limit to reset or for a
    /// change request's checks, outlasts a stop.
    fn sleep(&self, duration: Duration) -> Result<()>;

    /// The bytes a user may still write to the filesystem that holds `path`. A `path` that does not
    /// exist yet is taken to go where its nearest parent that does is.
    fn disk_free(&self, path: &Path) -> Result<u64>;

    /// From now on, an interrupt or a request to terminate sets the flag returned instead of
    /// ending the process, so the caller can stop where it is safe and exit as it chooses.
    fn interrupt_catch(&self) -> Result<Arc<AtomicBool>>;

    /// From now on, the signal [`Os::process_kill`] sends sets the flag [`stop_requested`] reads
    /// instead of ending the process. Calling it again changes nothing.
    fn stop_catch(&self) -> Result<()>;

    /// Tells the process `pid` to look which of its units was asked to stop. One that called
    /// [`Os::stop_catch`] kills the child that unit runs at once, with its group, and goes on to
    /// report the stop; any other process is killed. Fails when there is no such process.
    fn process_kill(&self, pid: u32) -> Result<()>;

    /// From now on, the signals [`Os::runner_stop`] sends, an interrupt and a request to terminate
    /// set the flags [`runner_stop_requested`] reads instead of ending the process. Calling it
    /// again changes nothing.
    fn runner_stop_catch(&self) -> Result<()>;

    /// Asks the `ns runner start` that is process `pid` to stop as `stop` says. One that called
    /// [`Os::runner_stop_catch`] ends its night in order; any other process is ended. Fails when
    /// there is no such process.
    fn runner_stop(&self, pid: u32, stop: RunnerStop) -> Result<()>;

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
    /// The status the child exited with. `None` when it was killed, by `ns` or by a signal.
    pub code: Option<i32>,
    /// What the child printed to a piped stdout, up to the end or the kill.
    pub stdout: Vec<u8>,
}

/// Set for good by the first stop asked of this process, once [`Os::stop_catch`] was called. The
/// signal cannot say which unit it is for, so each thread then asks for its own. An `Arc` because
/// the signal handler holds it.
static STOP: LazyLock<Arc<AtomicBool>> = LazyLock::new(|| Arc::new(AtomicBool::new(false)));

/// Says whether a stop was asked of one unit.
type StopAsked = Box<dyn Fn() -> bool>;

thread_local! {
    /// Of the unit this thread works on, while it does. A process works on several units at once,
    /// each on a thread of its own, and a stop is for one of them. Outside a unit there is none,
    /// so a stop that arrives as the unit ends never reaches a program run after it, such as the
    /// command that tells the night ended.
    static ARMED: RefCell<Option<StopAsked>> = const { RefCell::new(None) };
}

/// Who asked the unit this thread works on to stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// `ns unit stop`: the unit waits for the person who stopped it.
    ByRequest,
    /// `ns runner stop --now`, an interrupt or a request to terminate the runner: the unit is
    /// left as it was, for the next night.
    RunnerStop,
}

impl Stop {
    /// Its name in the `stopped` event.
    pub fn name(self) -> &'static str {
        match self {
            Stop::ByRequest => "by_request",
            Stop::RunnerStop => "runner_stop",
        }
    }
}

/// Whether a stop was asked of the unit this thread works on since [`stop_arm`], or of the night
/// this process runs since [`runner_stop_arm`], and by whom. `ns unit stop` wins over the runner's
/// stop, for it names the unit.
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

/// Makes a stop from now on the business of this thread when `asked` says so. The caller caught
/// the stop with [`Os::stop_catch`] before anything named this process as the unit's.
pub fn stop_arm(asked: impl Fn() -> bool + 'static) {
    ARMED.set(Some(Box::new(asked)));
}

/// Ends this thread's hold on the stop: a stop asked from now on changes nothing.
pub fn stop_disarm() {
    ARMED.set(None);
}

/// How far a stop asked of `ns runner start` goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunnerStop {
    /// Every unit that runs finishes, and no other starts.
    AfterUnit,
    /// Every unit that runs, or the session, is stopped at once too.
    Now,
}

/// Set by the signal [`Os::runner_stop`] sends for [`RunnerStop::AfterUnit`], once
/// [`Os::runner_stop_catch`] was called.
static RUNNER_AFTER_UNIT: LazyLock<Arc<AtomicBool>> =
    LazyLock::new(|| Arc::new(AtomicBool::new(false)));

/// Set by [`RunnerStop::Now`], an interrupt or a request to terminate, once
/// [`Os::runner_stop_catch`] was called.
static RUNNER_NOW: LazyLock<Arc<AtomicBool>> = LazyLock::new(|| Arc::new(AtomicBool::new(false)));

/// Set while the night runs its sessions, so a stop at once never kills the command that tells
/// the night ended.
static RUNNER_ARMED: AtomicBool = AtomicBool::new(false);

/// Catches the runner's stop with `os`. Called before the night's lock names this process, so no
/// stop meets the default action of its signal, which would end `ns` with no summary written.
pub fn runner_stop_arm(os: &dyn Os) -> Result<()> {
    os.runner_stop_catch()?;
    RUNNER_ARMED.store(true, Ordering::SeqCst);
    Ok(())
}

/// Ends the night's sessions: a stop at once from now on kills no child.
pub fn runner_stop_disarm() {
    RUNNER_ARMED.store(false, Ordering::SeqCst);
}

/// The stop asked of the night this process runs, if any. A stop at once wins.
pub fn runner_stop_requested() -> Option<RunnerStop> {
    if RUNNER_NOW.load(Ordering::SeqCst) {
        Some(RunnerStop::Now)
    } else if RUNNER_AFTER_UNIT.load(Ordering::SeqCst) {
        Some(RunnerStop::AfterUnit)
    } else {
        None
    }
}

/// A child killed, or never started, because a stop was asked of this process.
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

/// Who stopped what `error` is, or was caused by, if it was a stop asked of this process.
pub fn stopped_of(error: &anyhow::Error) -> Option<Stop> {
    error
        .chain()
        .find_map(|e| e.downcast_ref::<Stopped>())
        .map(|s| s.0)
}

/// The operating system `ns` runs on. The only place one is chosen.
pub fn get() -> Box<dyn Os> {
    Box::new(linux::Linux)
}
