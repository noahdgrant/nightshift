//! Coding-agent harnesses behind one trait. Everything specific to one lives in its own file.

mod claude;
mod supervised;

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Result};
use chrono::{DateTime, Local};

use crate::forge::MergeAsked;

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

/// The error of a session `ns` ended as it started, because the harness did not start it as `ns`
/// asked. It is a fault of the machine's harness or settings, which every session would meet and no
/// repeat mends, so it never costs a unit an attempt.
#[derive(Debug)]
pub struct Unfit {
    /// What is wrong and what to do, in a sentence for a person.
    pub why: String,
}

impl std::fmt::Display for Unfit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}

impl std::error::Error for Unfit {}

/// The unfit harness `error` is of, however much context is on top of it.
pub fn unfit_of(error: &anyhow::Error) -> Option<&Unfit> {
    error.downcast_ref::<Unfit>()
}

/// Why no session can run now, through no fault of the work.
#[derive(Debug, PartialEq)]
pub struct Halt {
    /// The `stopped` value of the events that say it.
    pub name: &'static str,
    /// When to run again what it stopped, for a person.
    pub again: &'static str,
    /// Whether it ends by itself. A night stopped by one that does not has failed.
    pub clears: bool,
    /// The error, in a sentence.
    pub reason: String,
}

/// The halt `error` is, however much context is on top of it. The unit it falls on is left as it
/// was, and no other is started.
pub fn halt_of(error: &anyhow::Error) -> Option<Halt> {
    let (name, again, clears) = if usage_limit_of(error).is_some() {
        ("usage_limit", "run it again after the limit resets", true)
    } else if unfit_of(error).is_some() {
        ("harness_unfit", "run it again once that is fixed", false)
    } else {
        return None;
    };
    Some(Halt {
        name,
        again,
        clears,
        reason: format!("{error:#}"),
    })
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

/// How a headless session starts.
#[derive(Debug, PartialEq)]
pub enum Start {
    /// With the repository's instructions, hooks and skills.
    Full,
    /// Without them; the text says why `ns` takes it so and what to do.
    Reduced(String),
    /// The harness does not say; the text says what is missing.
    Unclear(String),
}

pub trait Harness {
    /// The version the harness reports. An error when it cannot be started.
    fn version_get(&self) -> Result<String>;

    /// An error, saying what it takes instead, when the harness does not take `effort`, or knows
    /// that `model` does not. It does not know every model: `None` and a name it cannot place pass
    /// with any effort it takes.
    fn effort_check(&self, effort: &str, model: Option<&str>) -> Result<()>;

    /// What holds a headless session that writes, in a sentence for a person.
    fn containment_get(&self) -> String;

    /// How a headless session `ns` starts at `root` would start. It starts one, without the hooks,
    /// and ends it before it asks a model anything, so it costs no usage and changes nothing.
    fn session_probe(&self, root: &Path) -> Result<Start>;

    /// Where, relative to a repository's top, this harness looks for skills.
    fn skills_dir(&self) -> &'static str;

    /// Where this harness looks for the user's own skills, which it finds in every repository.
    fn user_skills_dir(&self) -> Result<PathBuf>;

    /// Whether a session a person starts at `root` reads `file`, the repository's instructions.
    fn instructions_read(&self, root: &Path, file: &Path) -> bool;

    /// Makes every session started at `root` read `file`, the repository's instructions, by a line
    /// in a file meant to be committed. The rest of that file is kept.
    fn instructions_link(&self, root: &Path, file: &Path) -> Result<Link>;

    /// The files meant to be committed that this harness may write in a repository, from its top: its
    /// settings, and those [`Harness::instructions_link`] adds a line to.
    fn repository_files(&self) -> Vec<&'static str>;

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

    /// The merge of a change request a tool that is no shell is about to make, read from the same;
    /// `None` when its name does not say that it makes one or its input does not name which.
    fn hook_merge_read(&self, input: &str) -> Option<ToolMerge>;

    /// The session a hook runs in, read from what the harness gives it on stdin; `None` when that
    /// does not say where the session is saved.
    fn hook_session_read(&self, input: &str) -> Option<SavedSession>;

    /// Whether the saved session in `raw` has loaded `skill`, by a call of its own or typed by a
    /// person. `None` when it is not a session that can be read.
    fn transcript_skill_loaded(&self, raw: &str, skill: &str) -> Option<bool>;

    /// What a hook prints for the harness to act on `decision`.
    fn hook_decision_write(&self, decision: &Decision) -> String;

    /// What the harness gives a hook on stdin as a prompt comes in, or `None` when it names no
    /// session.
    fn hook_prompt_read(&self, input: &str) -> Option<Prompt>;

    /// What the harness gives a hook on stdin as a session is about to finish, or `None` when it
    /// names no session.
    fn hook_finish_read(&self, input: &str) -> Option<Finish>;

    /// What a hook prints for the harness to act on `ending`.
    fn hook_ending_write(&self, ending: &Ending) -> String;

    /// Whether a person interrupted the session in `transcript`, a part of what the harness saved of
    /// one a person drives.
    fn transcript_interrupted(&self, transcript: &str) -> bool;

    /// Runs one headless session and waits for it to finish.
    fn task_run(&self, task: &Task) -> Result<Reply>;

    /// Whether [`Harness::tasks_run`] runs its tasks side by side. A caller that must look at the
    /// workspace between sessions runs them one batch each when it does not.
    fn runs_side_by_side(&self) -> bool {
        false
    }

    /// Whether a session is offered to someone, who may take as long as they like to claim it.
    fn sessions_offered(&self) -> bool {
        false
    }

    /// Runs `tasks` and returns each one's result, in the order given. The default runs them one
    /// after another and stops at the first that fails, or that a check session did not finish,
    /// the rest being [`NotRun`]; a harness that
    /// can run them side by side overrides it. Each task's session number is its
    /// `events.first`, moved on by the sessions started again before it, which are kept too.
    fn tasks_run(&self, tasks: &[Task]) -> Vec<Result<Reply>> {
        let mut results = Vec::new();
        let mut extra = 0;
        for (i, task) in tasks.iter().enumerate() {
            let stopped = |r: &Result<Reply>| match r {
                Err(_) => true,
                Ok(reply) => tasks[i - 1].needs.is_check() && !reply.success,
            };
            if results.last().is_some_and(stopped) {
                results.push(Err(NotRun.into()));
                continue;
            }
            let mut task = task.clone();
            if let Some(events) = task.events.as_mut() {
                events.first += extra;
            }
            let result = self.task_run(&task);
            extra += earlier_count(&result);
            results.push(result);
        }
        results
    }

    /// A saved session transcript as plain text: what the agent said, each tool call and the
    /// start of each tool result, in order.
    fn transcript_render(&self, transcript: &str) -> String;

    /// The messages of a saved session transcript, in order: what the agent said, each tool call
    /// and each tool result, whole.
    fn transcript_messages(&self, transcript: &str) -> Vec<Message>;

    /// What the agent itself said in a saved session transcript, in order: not what it was told,
    /// and not what a subagent of its own said.
    fn transcript_said_list(&self, transcript: &str) -> Vec<String>;

    /// The model and the tokens a saved session transcript records.
    fn transcript_usage(&self, transcript: &str) -> Usage;

    /// The transcript of a session the user's harness saved, not one `ns` started: the one that
    /// holds `token` and was written since `since`.
    fn transcript_find(&self, token: &str, since: std::time::SystemTime) -> Result<Found>;

    /// Starts a session the user takes part in, on their terminal, that begins with `prompt`.
    /// Returns when the user ends it, and whether it ended normally.
    fn session_interact(&self, dir: &Path, prompt: &str) -> Result<bool>;
}

/// What [`Harness::instructions_link`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum Link {
    /// A session reads the instructions already.
    Already,
    /// The line `import` was added at the end of `path`.
    Added { path: PathBuf, import: String },
    /// `path` needs the line `import`, and `ns` cannot safely add it.
    ByHand { path: PathBuf, import: String },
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
    /// A session is about to merge a change request with a tool that is no shell; the hook may
    /// refuse it or ask the person.
    ToolMerge,
    /// A prompt comes in, a person's or the harness's own.
    Prompt,
    /// A session is about to finish; the hook may tell it to go on.
    Finish,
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
    pub prompts: Prompts,
}

/// A merge a session is about to make with a tool that is no shell, as [`ShellCommand`] is a
/// command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolMerge {
    pub asked: MergeAsked,
    pub dir: Option<PathBuf>,
    pub prompts: Prompts,
}

/// A session and where the harness saves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedSession {
    pub id: String,
    /// The session's own file, then that of its subagent when the hook runs in one.
    pub transcripts: Vec<PathBuf>,
}

/// Whether the harness shows a person the question of a hook, as far as it says. One with nobody
/// to show it to refuses the command itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prompts {
    Shown,
    /// The session is in a mode that may run the command without asking.
    Skipped,
}

/// A prompt a session is about to work on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub session: String,
    /// The directory the session is in, when the harness says.
    pub dir: Option<PathBuf>,
    /// Where the harness saves the session, when it says.
    pub transcript: Option<PathBuf>,
}

/// A session that is about to finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finish {
    pub session: String,
    /// The directory the session is in, when the harness says.
    pub dir: Option<PathBuf>,
    pub background: Background,
}

/// What a session that is about to finish left at work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Background {
    /// Something that will wake the session and that can still change files or is the checks.
    Working,
    /// Nothing, or only what may never end, such as a server.
    Nothing,
}

/// What a hook says as a session is about to finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ending {
    /// The session goes on, and is shown this.
    Hold(String),
    /// The session finishes, and the person is shown this.
    Tell(String),
}

/// What a hook says about a shell command, with the reason the session is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// The command does not run.
    Refuse(String),
    /// The person is asked whether it runs.
    Ask(String),
    /// The command runs without asking: a person said so ahead of time.
    Allow(String),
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
    /// The effort to use, one [`Harness::effort_check`] passed. `None` takes the harness's own
    /// default.
    pub effort: Option<String>,
    /// How long the session may take. A session still running then is killed and is an error.
    pub timeout: Duration,
    /// The session to carry on, by the id its reply gave. `None` starts a new one.
    pub resume: Option<String>,
    /// Where the session says it started, ended and is still working. `None` says nothing.
    pub events: Option<Events>,
    /// What the session's reply must hold for the state to use it.
    pub needs: Needs,
    /// Whether the session must leave the workspace as it found it, as a check must, even when it
    /// may change files while it runs. A session that only reads must always. A supervised run puts
    /// the workspace back itself; a headless harness does not, so the caller does.
    pub keeps_workspace: bool,
    /// Variables the session gets on top of the environment `ns` was started with. A supervised
    /// session's offer tells it to export them, for `ns` does not start its process.
    pub env: std::collections::BTreeMap<String, String>,
}

impl Task {
    /// What the session is asked to run on.
    pub fn runs_on(&self) -> RunsOn<'_> {
        RunsOn {
            model: self.model.as_deref(),
            effort: self.effort.as_deref(),
        }
    }
}

/// What a session runs on. `None` is the harness's own default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunsOn<'a> {
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
}

/// What a session's reply must hold for its state to use it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    /// Any reply will do.
    Anything,
    /// A check's reply: it ends with a verdict line.
    Verdict,
    /// A check's reply that proves the requirements: it also has one line that ends the evidence.
    Evidence,
}

impl Needs {
    /// Whether a reply without it says nothing on what was checked.
    pub fn is_check(self) -> bool {
        match self {
            Needs::Anything => false,
            Needs::Verdict | Needs::Evidence => true,
        }
    }

    /// What `reply` lacks that it needs, `None` when it has it.
    pub fn missing(self, reply: &str) -> Option<&'static str> {
        match self {
            Needs::Anything => None,
            Needs::Verdict => crate::states::verdict::parse(reply).is_none().then_some(
                "the reply does not end with a verdict line: `VERDICT: PASS`, `VERDICT: FAIL`, \
                 `VERDICT: INCONCLUSIVE` or `VERDICT: ERROR`",
            ),
            Needs::Evidence => Needs::Verdict.missing(reply).or_else(|| {
                crate::states::verdict::evidence_split(reply).is_none().then_some(
                    "the reply does not have exactly one line `EVIDENCE: PASS`, `EVIDENCE: FAIL` or \
                     `EVIDENCE: INCONCLUSIVE`, after the evidence and before the findings",
                )
            }),
        }
    }

    /// The word an offer keeps it under.
    pub fn name(self) -> &'static str {
        match self {
            Needs::Anything => "anything",
            Needs::Verdict => "verdict",
            Needs::Evidence => "evidence",
        }
    }

    pub fn parse(name: &str) -> Option<Needs> {
        [Needs::Anything, Needs::Verdict, Needs::Evidence]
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
    pub fn session_start(&self, n: usize, on: RunsOn) {
        (self.emit)(serde_json::json!({
            "unit": self.unit, "session": "start", "state": self.state, "n": n,
            "model": on.model, "effort": on.effort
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
    /// The effort each session uses. `None` takes the harness's own default.
    pub effort: Option<&'a str>,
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

/// The result of a task [`Harness::tasks_run`] did not start because an earlier one failed.
#[derive(Debug)]
pub struct NotRun;

impl std::fmt::Display for NotRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the session was not started because an earlier one failed")
    }
}

impl std::error::Error for NotRun {}

/// How many sessions started again before the one `result` is of were kept besides it.
pub fn earlier_count(result: &Result<Reply>) -> usize {
    match result {
        Ok(reply) => reply.earlier.len(),
        Err(e) => e.downcast_ref::<TimedOut>().map_or(0, |t| t.earlier.len()),
    }
}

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
    pub const ALL: [Kind; 1] = [Kind::Claude];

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

/// Whether a session that may read only its own directory can run commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    /// It has no tool that runs one.
    Without,
    /// Each runs in a sandbox that hides the user's files and the network.
    Sandboxed,
}

/// The harness [`get`] gives, whose sessions may read only the directory they start in, and nothing
/// under `hidden` by any name. A read outside it is refused, and a session whose transcript shows one
/// all the same is an error and no reply.
pub fn confined(shell: Shell, hidden: Vec<PathBuf>) -> Box<dyn Harness> {
    Box::new(claude::Claude::new(crate::os::get()).confined(shell, hidden))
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

    /// A harness that answers each task with the next of `results`, and notes the prompt of each
    /// task it was given and the session number it was to keep it under.
    struct Scripted {
        results: std::cell::RefCell<std::collections::VecDeque<Result<Reply>>>,
        seen: std::cell::RefCell<Vec<(String, Option<usize>)>>,
    }

    impl Harness for Scripted {
        fn effort_check(&self, _: &str, _: Option<&str>) -> Result<()> {
            unreachable!()
        }
        fn containment_get(&self) -> String {
            unreachable!()
        }
        fn session_probe(&self, _: &std::path::Path) -> Result<Start> {
            unreachable!()
        }
        fn version_get(&self) -> Result<String> {
            unreachable!()
        }
        fn skills_dir(&self) -> &'static str {
            unreachable!()
        }
        fn user_skills_dir(&self) -> Result<PathBuf> {
            unreachable!()
        }
        fn instructions_read(&self, _: &std::path::Path, _: &std::path::Path) -> bool {
            unreachable!()
        }
        fn instructions_link(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
        ) -> Result<crate::harness::Link> {
            unreachable!()
        }
        fn repository_files(&self) -> Vec<&'static str> {
            unreachable!()
        }
        fn session_start_hook_install(&self, _: &std::path::Path, _: &str) -> Result<bool> {
            unreachable!()
        }
        fn session_start_hook_replace(
            &self,
            _: &std::path::Path,
            _: &str,
            _: &str,
        ) -> Result<bool> {
            unimplemented!()
        }
        fn hooks_set(&self, _: &std::path::Path, _: &[Hook], _: &str) -> anyhow::Result<bool> {
            unreachable!()
        }
        fn hooks_current(&self, _: &std::path::Path, _: &[Hook], _: &str) -> anyhow::Result<bool> {
            unreachable!()
        }
        fn hook_shell_command_read(&self, _: &str) -> Option<ShellCommand> {
            unreachable!()
        }
        fn hook_merge_read(&self, _: &str) -> Option<crate::harness::ToolMerge> {
            unreachable!()
        }
        fn hook_session_read(&self, _: &str) -> Option<crate::harness::SavedSession> {
            unreachable!()
        }
        fn transcript_skill_loaded(&self, _: &str, _: &str) -> Option<bool> {
            unreachable!()
        }
        fn hook_decision_write(&self, _: &Decision) -> String {
            unreachable!()
        }
        fn hook_prompt_read(&self, _: &str) -> Option<Prompt> {
            unreachable!()
        }
        fn hook_finish_read(&self, _: &str) -> Option<Finish> {
            unreachable!()
        }
        fn hook_ending_write(&self, _: &Ending) -> String {
            unreachable!()
        }
        fn transcript_interrupted(&self, _: &str) -> bool {
            unreachable!()
        }
        fn task_run(&self, task: &Task) -> Result<Reply> {
            let first = task.events.as_ref().map(|e| e.first);
            self.seen.borrow_mut().push((task.prompt.clone(), first));
            self.results
                .borrow_mut()
                .pop_front()
                .expect("a scripted result")
        }
        fn transcript_find(&self, _: &str, _: std::time::SystemTime) -> anyhow::Result<Found> {
            unreachable!()
        }
        fn transcript_render(&self, _: &str) -> String {
            unreachable!()
        }
        fn transcript_said_list(&self, _: &str) -> Vec<String> {
            Vec::new()
        }
        fn transcript_messages(&self, _: &str) -> Vec<Message> {
            unreachable!()
        }
        fn transcript_usage(&self, _: &str) -> Usage {
            unreachable!()
        }
        fn session_interact(&self, _: &std::path::Path, _: &str) -> Result<bool> {
            unreachable!()
        }
    }

    fn reply(success: bool, earlier: usize) -> Reply {
        Reply {
            text: String::new(),
            success,
            session: None,
            transcript: Vec::new(),
            earlier: vec![Vec::new(); earlier],
            model: KeptModel::Asked,
        }
    }

    fn task(prompt: &str, needs: Needs) -> Task {
        Task {
            dir: PathBuf::new(),
            prompt: prompt.into(),
            write: false,
            model: None,
            effort: None,
            timeout: Duration::ZERO,
            resume: None,
            needs,
            keeps_workspace: false,
            env: Default::default(),
            events: Some(Events {
                unit: "7".into(),
                state: "review".into(),
                first: 1,
                heartbeat: Duration::ZERO,
                emit: std::rc::Rc::new(|_| {}),
            }),
        }
    }

    fn scripted(results: Vec<Result<Reply>>) -> Scripted {
        Scripted {
            results: std::collections::VecDeque::from(results).into(),
            seen: Default::default(),
        }
    }

    fn texts(results: &[Result<Reply>]) -> Vec<String> {
        results
            .iter()
            .map(|r| match r {
                Ok(reply) => format!("ok {}", reply.success),
                Err(e) if e.downcast_ref::<NotRun>().is_some() => "not run".into(),
                Err(e) => format!("err {e}"),
            })
            .collect()
    }

    #[test]
    fn the_default_tasks_run_runs_tasks_one_after_another_each_after_the_sessions_started_again() {
        let harness = scripted(vec![
            Ok(reply(true, 2)),
            Ok(reply(true, 0)),
            Ok(reply(true, 0)),
        ]);
        let mut tasks = [
            task("a", Needs::Verdict),
            task("b", Needs::Verdict),
            task("c", Needs::Verdict),
        ];
        // The numbers `sessions_run` reserved.
        for (i, task) in tasks.iter_mut().enumerate() {
            task.events.as_mut().unwrap().first = 1 + i;
        }
        let results = harness.tasks_run(&tasks);
        assert_eq!(texts(&results), ["ok true", "ok true", "ok true"]);
        // The first kept two sessions besides its own, so the others move on by two.
        assert_eq!(
            *harness.seen.borrow(),
            [
                ("a".to_string(), Some(1)),
                ("b".to_string(), Some(4)),
                ("c".to_string(), Some(5)),
            ]
        );
    }

    #[test]
    fn the_default_tasks_run_does_not_start_the_tasks_after_one_that_failed() {
        let harness = scripted(vec![Ok(reply(true, 0)), Err(anyhow::anyhow!("boom"))]);
        let tasks = [
            task("a", Needs::Verdict),
            task("b", Needs::Verdict),
            task("c", Needs::Verdict),
        ];
        let results = harness.tasks_run(&tasks);
        assert_eq!(texts(&results), ["ok true", "err boom", "not run"]);
        assert_eq!(harness.seen.borrow().len(), 2);
    }

    #[test]
    fn the_default_tasks_run_stops_after_a_check_that_did_not_finish_but_not_after_another_session()
    {
        let harness = scripted(vec![Ok(reply(false, 0))]);
        let tasks = [task("a", Needs::Verdict), task("b", Needs::Verdict)];
        assert_eq!(texts(&harness.tasks_run(&tasks)), ["ok false", "not run"]);
        assert_eq!(harness.seen.borrow().len(), 1);

        let harness = scripted(vec![Ok(reply(false, 0)), Ok(reply(true, 0))]);
        let tasks = [task("a", Needs::Anything), task("b", Needs::Anything)];
        assert_eq!(texts(&harness.tasks_run(&tasks)), ["ok false", "ok true"]);
    }
}
