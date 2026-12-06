//! Coding-agent harnesses behind one trait. Everything specific to one lives in its own file.

mod claude;
mod supervised;

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Result};
use chrono::{DateTime, Local};

/// Marks an error as the harness session itself failing (it did not start, finish or answer in
/// time), not a model answer `ns` cannot use.
#[derive(Debug)]
struct SessionFailed;

impl std::fmt::Display for SessionFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the harness session failed")
    }
}

/// Marks `error` as a failed session.
pub fn session_failed(error: anyhow::Error) -> anyhow::Error {
    error.context(SessionFailed)
}

/// Whether `error` was marked by [`session_failed`].
pub fn is_session_failure(error: &anyhow::Error) -> bool {
    error.downcast_ref::<SessionFailed>().is_some()
}

/// The error of a session the harness refused because the user's usage limit is reached. It
/// lasts hours and clears when its window ends, so it is waited out or stopped on, never repeated
/// after seconds, and it never costs a unit an attempt.
#[derive(Debug)]
pub struct UsageLimit {
    /// When the limit ends, when the harness said so in a way that could be read.
    pub resets: Option<DateTime<Local>>,
}

impl std::fmt::Display for UsageLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.resets {
            Some(at) => write!(
                f,
                "the harness usage limit is reached and resets at {}",
                at.format("%Y-%m-%d %H:%M")
            ),
            None => {
                f.write_str("the harness usage limit is reached and it does not say when it resets")
            }
        }
    }
}

impl std::error::Error for UsageLimit {}

/// The usage limit `error` is, however much context is on top of it.
pub fn usage_limit_of(error: &anyhow::Error) -> Option<&UsageLimit> {
    error.downcast_ref::<UsageLimit>()
}

/// The longest `ns` sleeps for a reset that is already past, so a limit that still holds is not
/// asked again in a tight loop.
const MIN_WAIT: Duration = Duration::from_secs(60);

/// Makes `call`, and while it fails on a usage limit that says when it resets, prints that it is
/// waiting, `sleep`s until then and makes it again, so the state goes on where it was. A limit
/// with no reset time, or one that resets after `until`, is returned as the error, and so is a
/// `sleep` that fails, as one a stop ends.
pub fn usage_limit_wait<T>(
    until: Option<DateTime<Local>>,
    now: &dyn Fn() -> DateTime<Local>,
    sleep: &dyn Fn(Duration) -> Result<()>,
    mut call: impl FnMut() -> Result<T>,
) -> Result<T> {
    loop {
        let error = match call() {
            Err(e) => e,
            ok => return ok,
        };
        let Some(at) = usage_limit_of(&error).and_then(|limit| limit.resets) else {
            return Err(error);
        };
        if until.is_some_and(|deadline| at > deadline) {
            return Err(error.context("that is after the time `ns runner start` stops"));
        }
        eprintln!(
            "ns: usage limit reached; waiting until {}",
            at.format("%Y-%m-%d %H:%M")
        );
        sleep((at - now()).to_std().unwrap_or_default().max(MIN_WAIT))?;
    }
}

pub trait Harness {
    /// The version the harness reports. An error when it cannot be started.
    fn version_get(&self) -> Result<String>;

    /// Where, relative to a repository's top, this harness looks for skills.
    fn skills_dir(&self) -> &'static str;

    /// Makes the harness run `command` whenever a session starts in the repository at `root`, by
    /// a file meant to be committed. Does nothing when it already does. Returns whether it wrote.
    fn session_start_hook_install(&self, root: &Path, command: &str) -> Result<bool>;

    /// Replaces, where it stands, each hook of the repository at `root` that runs `old` when a
    /// session starts with one that runs `new`, in the file
    /// [`Harness::session_start_hook_install`] writes. Returns whether it wrote.
    fn session_start_hook_replace(&self, root: &Path, old: &str, new: &str) -> Result<bool>;

    /// Makes the hooks of the repository at `root` whose command contains `owned` be `hooks`
    /// exactly, by the file meant to be committed that [`Harness::session_start_hook_install`]
    /// writes, and leaves every other hook and setting as it is. Returns whether it wrote.
    fn hooks_set(&self, root: &Path, hooks: &[Hook], owned: &str) -> Result<bool>;

    /// Whether the hooks of the repository at `root` whose command contains `owned` are `hooks`
    /// exactly, so that [`Harness::hooks_set`] would write nothing.
    fn hooks_current(&self, root: &Path, hooks: &[Hook], owned: &str) -> Result<bool>;

    /// The shell command a session is about to run, read from what the harness gives a hook on
    /// stdin before a tool runs; `None` when the tool is not the shell.
    fn hook_shell_command_read(&self, input: &str) -> Option<ShellCommand>;

    /// What a hook prints for the harness to act on `decision`.
    fn hook_decision_write(&self, decision: &Decision) -> String;

    /// Runs one headless session and waits for it to finish.
    fn task_run(&self, task: &Task) -> Result<Reply>;

    /// A saved session transcript as plain text: what the agent said, each tool call and the
    /// start of each tool result, in order.
    fn transcript_render(&self, transcript: &str) -> String;

    /// The messages of a saved session transcript, in order: what the agent said, each tool call
    /// and each tool result, whole.
    fn transcript_messages(&self, transcript: &str) -> Vec<Message>;

    /// The model and the tokens a saved session transcript records.
    fn transcript_usage(&self, transcript: &str) -> Usage;

    /// The transcript of a session the user's harness saved, not one `ns` started: the one that
    /// holds `token` and was written since `since`.
    fn transcript_find(&self, token: &str, since: std::time::SystemTime) -> Result<Found>;

    /// Starts a session the user takes part in, on their terminal, that begins with `prompt`.
    /// Returns when the user ends it, and whether it ended normally.
    fn session_interact(&self, dir: &Path, prompt: &str) -> Result<bool>;
}

/// Set in the environment of every harness session `ns` starts, so that a hook meant for a
/// session a person drives can tell it is in one of the units' own sessions and stay out.
pub const SESSION_ENV: &str = "NS_SESSION";

/// When a hook runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookEvent {
    /// A session starts, resumes, is cleared or has its context summarised.
    SessionStart,
    /// A session is about to run a shell command; the hook may refuse it or ask the person.
    ShellCommand,
}

/// A command the harness runs on `event`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hook {
    pub event: HookEvent,
    pub command: &'static str,
}

/// A shell command a session is about to run, and the directory it runs in when the harness
/// says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellCommand {
    pub script: String,
    pub dir: Option<PathBuf>,
}

/// What a hook says about a shell command, with the reason the session is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// The command does not run.
    Refuse(String),
    /// The person is asked whether it runs.
    Ask(String),
}

/// One message of a session: what the agent said, a tool it called or what the tool returned.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Text(String),
    ToolCall {
        tool: String,
        input: serde_json::Value,
    },
    ToolResult(String),
}

/// The four token totals of a session, kept apart: they cost differently and are not summed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl std::ops::AddAssign for Tokens {
    /// Adds each kind to its own kind; the four are never summed together.
    fn add_assign(&mut self, other: Tokens) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
    }
}

impl Tokens {
    /// Input plus output: the figure a unit's cost is counted in. Cache reads and writes are not in it.
    pub fn billable(&self) -> u64 {
        self.input + self.output
    }
}

/// What a session's transcript says about its model and its tokens. `None` is what it does not say.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Usage {
    pub model: Option<String>,
    pub tokens: Option<Tokens>,
}

#[derive(Clone)]
pub struct Task {
    /// Where the session works.
    pub dir: PathBuf,
    pub prompt: String,
    /// Whether the session may change files. Without it the session only reads.
    pub write: bool,
    /// The model to use. `None` takes the harness's own default.
    pub model: Option<String>,
    /// How long the session may take. A session still running then is killed and is an error.
    pub timeout: Duration,
    /// The session to carry on, by the id its reply gave. `None` starts a new one.
    pub resume: Option<String>,
    /// Where the session says it started, ended and is still working. `None` says nothing.
    pub events: Option<Events>,
    /// What the session's reply must hold for the state to use it.
    pub needs: Needs,
    /// Whether the session must leave the workspace as it found it, as a check must, even when it
    /// may change files while it runs. A session that only reads must always.
    pub keeps_workspace: bool,
}

/// What a session's reply must hold for its state to use it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    /// Any reply will do.
    Anything,
    /// A check's reply: it ends with a verdict line.
    Verdict,
}

impl Needs {
    /// What `reply` lacks that it needs, `None` when it has it.
    pub fn missing(self, reply: &str) -> Option<&'static str> {
        match self {
            Needs::Anything => None,
            Needs::Verdict => crate::states::verdict::parse(reply).is_none().then_some(
                "the reply does not end with a verdict line: `VERDICT: PASS`, `VERDICT: FAIL`, \
                 `VERDICT: INCONCLUSIVE` or `VERDICT: ERROR`",
            ),
        }
    }

    /// The word an offer keeps it under.
    pub fn name(self) -> &'static str {
        match self {
            Needs::Anything => "anything",
            Needs::Verdict => "verdict",
        }
    }

    pub fn parse(name: &str) -> Option<Needs> {
        [Needs::Anything, Needs::Verdict]
            .into_iter()
            .find(|n| n.name() == name)
    }
}

/// Each kind of token a session used, kept apart and never summed. `None` for a kind that could
/// not be read, which is not the same as 0.
#[derive(Debug, PartialEq, Default)]
pub struct Kinds {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
}

/// Where a session reports to, and what it reports about. It knows the shape of the lines `ns`
/// prints; a harness only says what it read from its session.
#[derive(Clone)]
pub struct Events {
    /// The unit's number, as the other events print it: a string.
    pub unit: String,
    pub state: String,
    /// The number of the first session the task runs, the number its transcript is kept under. A
    /// session started again after a bad moment has the next one, and the sessions are kept in
    /// that order. A session that ended on a usage limit is not kept, so the session that starts
    /// in its place has its number again.
    pub first: usize,
    /// How often a heartbeat is sent while the session runs. Zero sends none.
    pub heartbeat: Duration,
    /// Takes each event as a JSON object.
    pub emit: std::rc::Rc<dyn Fn(serde_json::Value)>,
}

impl Events {
    pub fn session_start(&self, n: usize, model: Option<&str>) {
        (self.emit)(serde_json::json!({
            "unit": self.unit, "session": "start", "state": self.state, "n": n, "model": model
        }));
    }

    /// Says session `n` ended after `ran`, with the `tokens` and the `model` its transcript
    /// records.
    pub fn session_end(&self, n: usize, ran: Duration, tokens: &Kinds, model: Option<&str>) {
        (self.emit)(serde_json::json!({
            "unit": self.unit, "session": "end", "state": self.state, "n": n,
            "seconds": ran.as_secs(), "model": model,
            "tokens": {
                "input": tokens.input, "output": tokens.output,
                "cache_read": tokens.cache_read, "cache_write": tokens.cache_write
            }
        }));
    }

    pub fn heartbeat_send(&self, ran: Duration, last_tool: Option<&str>) {
        (self.emit)(serde_json::json!({
            "unit": self.unit, "heartbeat": self.state, "seconds": ran.as_secs(),
            "last_tool": last_tool
        }));
    }
}

/// How a batch of sessions runs.
pub struct Sessions<'a> {
    /// How long one session may take.
    pub timeout: Duration,
    /// The model each session uses. `None` takes the harness's own default.
    pub model: Option<&'a str>,
}

#[derive(Debug)]
pub struct Reply {
    pub text: String,
    /// Whether the session ended normally.
    pub success: bool,
    /// The id to resume this session by. `None` when the harness gave none.
    pub session: Option<String>,
    /// Everything the session printed, as the harness prints it: what was read and run, not only
    /// the final `text`.
    pub transcript: Vec<u8>,
    /// The transcripts of the sessions started again before this one, oldest first.
    pub earlier: Vec<Vec<u8>>,
    /// The model to keep beside the session's transcript.
    pub model: KeptModel,
}

/// What [`Harness::transcript_find`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    /// No saved session holds the token, such as one a harness `ns` cannot read ran.
    Missing,
    /// The session at this path holds the token, but is not in a format `ns` can read.
    Unreadable(PathBuf),
    /// The session's transcript.
    Transcript(Vec<u8>),
}

/// The model kept beside a session's transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeptModel {
    /// The one the task asked for, as a session `ns` started runs on.
    Asked,
    /// The one named by whoever ran the session; `None` when they named none.
    Named(Option<String>),
}

/// The error of a session that ran out of time and was killed. It keeps what the session
/// produced up to then.
#[derive(Debug)]
pub struct TimedOut {
    pub seconds: u64,
    pub transcript: Vec<u8>,
    /// The transcripts of the sessions started again before this one, oldest first.
    pub earlier: Vec<Vec<u8>>,
}

impl std::fmt::Display for TimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the harness did not finish within {} seconds",
            self.seconds
        )
    }
}

impl std::error::Error for TimedOut {}

/// The error of a supervised offer that no one claimed before the night ended. The offer is
/// removed and its unit is left as it was, for the next night.
#[derive(Debug)]
pub struct Unclaimed {
    pub offer: String,
}

impl std::fmt::Display for Unclaimed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the offer {} was not claimed before the time `ns runner start` stops",
            self.offer
        )
    }
}

impl std::error::Error for Unclaimed {}

/// The unclaimed offer `error` is, however much context is on top of it.
pub fn unclaimed_of(error: &anyhow::Error) -> Option<&Unclaimed> {
    error.downcast_ref::<Unclaimed>()
}

/// The harnesses a repository can name in its manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Claude,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Claude => "claude",
        }
    }

    pub fn parse(name: &str) -> Result<Kind> {
        match name {
            "claude" => Ok(Kind::Claude),
            "codex" => bail!("the codex harness is not supported yet"),
            other => bail!("there is no harness named {other}"),
        }
    }
}

/// The harness `ns` uses. The only place one is chosen.
pub fn get() -> Box<dyn Harness> {
    of(Kind::Claude)
}

/// The harness of a supervised run: each session is an offer in `offers` that a supervisor runs.
/// An offer no one has claimed by `until` is removed.
pub fn supervised(
    offers: crate::offers::Offers,
    until: Option<DateTime<Local>>,
) -> Box<dyn Harness> {
    Box::new(supervised::Supervised::new(
        get(),
        offers,
        crate::os::get(),
        crate::vcs::get(),
        until,
    ))
}

/// The harness of `kind`.
pub fn of(kind: Kind) -> Box<dyn Harness> {
    match kind {
        Kind::Claude => Box::new(claude::Claude::new(crate::os::get())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(hour: u32) -> DateTime<Local> {
        use chrono::TimeZone;
        Local.with_ymd_and_hms(2026, 3, 10, hour, 0, 0).unwrap()
    }

    /// Calls `usage_limit_wait` with a call that hits `limit` `times` times, then passes. Returns
    /// the result, how many calls were made and how long it slept each time.
    fn waited(
        until: Option<DateTime<Local>>,
        resets: Option<DateTime<Local>>,
        times: u32,
    ) -> (Result<&'static str>, u32, Vec<Duration>) {
        let calls = std::cell::Cell::new(0);
        let slept = std::cell::RefCell::new(Vec::new());
        let sleep = |d| {
            slept.borrow_mut().push(d);
            Ok(())
        };
        let result = usage_limit_wait(until, &|| at(10), &sleep, || {
            calls.set(calls.get() + 1);
            if calls.get() <= times {
                return Err(UsageLimit { resets }.into());
            }
            Ok("done")
        });
        (result, calls.get(), slept.into_inner())
    }

    #[test]
    fn a_limit_with_a_reset_is_slept_through_and_the_call_made_again() {
        let (result, calls, slept) = waited(None, Some(at(13)), 1);
        assert_eq!(result.unwrap(), "done");
        assert_eq!(calls, 2);
        assert_eq!(slept, [Duration::from_secs(3 * 3600)]);
    }

    #[test]
    fn a_reset_already_past_is_waited_a_minute_not_none() {
        let (result, _, slept) = waited(None, Some(at(9)), 1);
        assert!(result.is_ok());
        assert_eq!(slept, [Duration::from_secs(60)]);
    }

    #[test]
    fn a_limit_with_no_reset_is_returned_without_a_sleep() {
        let (result, calls, slept) = waited(None, None, 1);
        assert!(usage_limit_of(&result.unwrap_err()).is_some());
        assert_eq!(calls, 1);
        assert!(slept.is_empty());
    }

    #[test]
    fn a_reset_after_the_deadline_is_returned_without_a_sleep() {
        let (result, calls, slept) = waited(Some(at(12)), Some(at(13)), 1);
        let error = result.unwrap_err();
        assert!(usage_limit_of(&error).is_some());
        assert!(format!("{error:#}").contains("after the time `ns runner start` stops"));
        assert_eq!(calls, 1);
        assert!(slept.is_empty());
        assert!(waited(Some(at(13)), Some(at(13)), 1).0.is_ok());
    }

    #[test]
    fn a_stop_during_the_wait_is_returned_and_the_call_not_made_again() {
        let mut calls = 0;
        let stopped = |_| Err(crate::os::Stopped(crate::os::Stop::RunnerStop).into());
        let result: Result<()> = usage_limit_wait(None, &|| at(10), &stopped, || {
            calls += 1;
            Err(UsageLimit {
                resets: Some(at(13)),
            }
            .into())
        });
        assert_eq!(
            crate::os::stopped_of(&result.unwrap_err()),
            Some(crate::os::Stop::RunnerStop)
        );
        assert_eq!(calls, 1);
    }

    #[test]
    fn any_other_error_is_returned_at_once() {
        let mut calls = 0;
        let result: Result<()> = usage_limit_wait(None, &|| at(10), &|_| panic!("slept"), || {
            calls += 1;
            Err(anyhow::anyhow!("no"))
        });
        assert!(result.is_err());
        assert_eq!(calls, 1);
    }

    #[test]
    fn a_marked_error_is_a_session_failure_even_with_more_context_on_top() {
        let marked = session_failed(anyhow::anyhow!("not logged in")).context("unit 4");
        assert!(is_session_failure(&marked));
        assert_eq!(
            format!("{marked:#}"),
            "unit 4: the harness session failed: not logged in"
        );
    }

    #[test]
    fn an_unmarked_error_is_not_a_session_failure() {
        assert!(!is_session_failure(&anyhow::anyhow!("no ROUTE line")));
    }
}
