mod claude;
mod supervised;

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

use crate::forge::{MergeAsked, Posted};

/// Marks an error as the session itself failing, not a model answer `ns` cannot use.
#[derive(Debug)]
struct SessionFailed;

impl std::fmt::Display for SessionFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the harness session failed")
    }
}

pub fn session_failed(error: anyhow::Error) -> anyhow::Error {
    error.context(SessionFailed)
}

pub fn is_session_failure(error: &anyhow::Error) -> bool {
    error.downcast_ref::<SessionFailed>().is_some()
}

/// It lasts hours and clears when its window ends, so it is waited out or stopped on, never
/// repeated after seconds, and it never costs a unit an attempt.
#[derive(Debug)]
pub struct UsageLimit {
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

pub fn usage_limit_of(error: &anyhow::Error) -> Option<&UsageLimit> {
    error.downcast_ref::<UsageLimit>()
}

/// A fault of the machine's harness or settings, which every session would meet and no repeat
/// mends, so it never costs a unit an attempt.
#[derive(Debug)]
pub struct Unfit {
    pub why: String,
}

impl std::fmt::Display for Unfit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}

impl std::error::Error for Unfit {}

pub fn unfit_of(error: &anyhow::Error) -> Option<&Unfit> {
    error.downcast_ref::<Unfit>()
}

#[derive(Debug, PartialEq)]
pub struct Halt {
    /// The `stopped` value of the events that say it.
    pub name: &'static str,
    pub again: &'static str,
    /// Whether it ends by itself. A night stopped by one that does not has failed.
    pub clears: bool,
    pub reason: String,
}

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

/// So that a limit that still holds after its reset is not asked again in a tight loop.
const MIN_WAIT: Duration = Duration::from_mins(1);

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
        sleep(
            at.signed_duration_since(now())
                .to_std()
                .unwrap_or_default()
                .max(MIN_WAIT),
        )?;
    }
}

/// Whether a headless session has the repository's instructions, hooks and skills. The text says,
/// for a person, why `ns` takes it so.
#[derive(Debug, PartialEq)]
pub enum Start {
    Full,
    Reduced(String),
    Unclear(String),
}

pub trait Harness {
    fn version_get(&self) -> Result<String>;

    /// The error says what the harness takes instead. It does not know every model: `None` and a
    /// name it cannot place pass with any effort it takes.
    fn effort_check(&self, effort: &str, model: Option<&str>) -> Result<()>;

    fn containment_get(&self) -> String;

    /// Starts a session without the hooks, and ends it before it asks a model anything, so it costs
    /// no usage and changes nothing.
    fn session_probe(&self, root: &Path) -> Result<Start>;

    fn skills_dir(&self) -> &'static str;

    fn user_skills_dir(&self) -> Result<PathBuf>;

    /// The first message of a session that is to run the skill on `request`.
    fn skill_prompt(&self, skill: &str, request: &str) -> String;

    /// Why such a message cannot start the skill, by its `SKILL.md`. `None` when nothing there says
    /// so.
    fn skill_refusal(&self, text: &str) -> Option<String>;

    /// Whether such a message started the skill, by what the harness reported of the session.
    /// `None` when it reported nothing about it.
    fn skill_started(&self, raw: &str, skill: &str) -> Option<bool>;

    fn instructions_read(&self, root: &Path, file: &Path) -> bool;

    fn instructions_link(&self, root: &Path, file: &Path) -> Result<Link>;

    /// The files meant to be committed that this harness may write, from the repository's top.
    fn repository_files(&self) -> Vec<&'static str>;

    /// Returns whether it wrote.
    fn session_start_hook_install(&self, root: &Path, command: &str) -> Result<bool>;

    /// Returns whether it wrote.
    fn session_start_hook_replace(&self, root: &Path, old: &str, new: &str) -> Result<bool>;

    /// Makes the hooks whose command contains `owned` be `hooks` exactly, and leaves every other
    /// hook and setting as it is. Returns whether it wrote.
    fn hooks_set(&self, root: &Path, hooks: &[Hook], owned: &str) -> Result<bool>;

    /// Whether [`Harness::hooks_set`] would write nothing.
    fn hooks_current(&self, root: &Path, hooks: &[Hook], owned: &str) -> Result<bool>;

    /// `input` is what the harness gives a hook on stdin, here and below. `None` when the tool is
    /// not the shell, or when `input` cannot be read at all. An error when it lacks what the harness
    /// always gives, for then the hook would let everything pass without a word.
    fn hook_shell_command_read(&self, input: &str) -> Result<Option<ShellCommand>>;

    /// `None` when the tool's name does not say that it merges a change request.
    fn hook_merge_read(&self, input: &str) -> Option<ToolMerge>;

    /// What a tool posts on the forge for people to read. `None` when its name does not say that it
    /// acts on a unit or a change request.
    fn hook_post_read(&self, input: &str) -> Option<Posted>;

    /// `None` when `input` does not say where the session is saved.
    fn hook_session_read(&self, input: &str) -> Option<SavedSession>;

    /// `None` when `raw` is not a session that can be read.
    fn transcript_skill_loaded(&self, raw: &str, skill: &str) -> Option<bool>;

    fn hook_decision_write(&self, decision: &Decision) -> String;

    /// `None` when `input` cannot be read at all, and an error when it names no session.
    fn hook_prompt_read(&self, input: &str) -> Result<Option<Prompt>>;

    /// `None` when `input` cannot be read at all, and an error when it names no session.
    fn hook_finish_read(&self, input: &str) -> Result<Option<Finish>>;

    fn hook_ending_write(&self, ending: &Ending) -> String;

    /// Every text in the input of a tool call, however deep.
    fn hook_tool_texts_read(&self, input: &str) -> Vec<String>;

    /// Shows `text` to the person and gives it to the session, beside the prompt.
    fn hook_prompt_note_write(&self, text: &str) -> String;

    fn transcript_interrupted(&self, transcript: &str) -> bool;

    fn task_run(&self, task: &Task) -> Result<Reply>;

    fn runs_side_by_side(&self) -> bool {
        false
    }

    /// Whether a session waits for someone to claim it, for as long as they like.
    fn sessions_offered(&self) -> bool {
        false
    }

    /// Each task's session number is its `events.first`, moved on by the sessions started again
    /// before it, which are kept too.
    fn tasks_run(&self, tasks: &[Task]) -> Vec<Result<Reply>> {
        let mut results = Vec::new();
        let mut extra = 0;
        let mut is_stopped = false;
        for task in tasks {
            if is_stopped {
                results.push(Err(NotRun.into()));
                continue;
            }
            let mut task = task.clone();
            if let Some(events) = task.events.as_mut() {
                events.first = events.first.saturating_add(extra);
            }
            let result = self.task_run(&task);
            extra = extra.saturating_add(earlier_count(&result));
            is_stopped = match &result {
                Err(_) => true,
                Ok(reply) => task.needs.is_check() && !reply.success,
            };
            results.push(result);
        }
        results
    }

    fn transcript_render(&self, transcript: &str) -> String;

    fn transcript_messages(&self, transcript: &str) -> Vec<Message>;

    fn transcript_said_list(&self, transcript: &str) -> Vec<String>;

    fn transcript_usage(&self, transcript: &str) -> Usage;

    /// Of a session the user's harness saved, not one `ns` started: the one that holds `token` and
    /// was written since `since`.
    fn transcript_find(&self, token: &str, since: std::time::SystemTime) -> Result<Found>;

    /// Returns whether the session ended normally.
    fn session_interact(&self, dir: &Path, prompt: &str) -> Result<bool>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Link {
    Already,
    Added { path: PathBuf, import: String },
    ByHand { path: PathBuf, import: String },
}

/// Set for every session `ns` starts, so that a hook meant for one a person drives stays out.
pub const SESSION_ENV: &str = "NS_SESSION";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookEvent {
    /// Also when it resumes, is cleared or has its context summarised.
    SessionStart,
    ShellCommand,
    ToolCall,
    /// A person's or the harness's own.
    Prompt,
    Finish,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hook {
    pub event: HookEvent,
    pub command: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellCommand {
    pub script: String,
    pub dir: Option<PathBuf>,
    pub prompts: Prompts,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolMerge {
    pub asked: MergeAsked,
    pub dir: Option<PathBuf>,
    pub prompts: Prompts,
}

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
    /// The session's mode may run the command without asking.
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    /// Empty when the harness does not give it, or when it is a subagent's prompt.
    pub text: String,
    pub session: String,
    pub dir: Option<PathBuf>,
    pub transcript: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finish {
    pub session: String,
    pub dir: Option<PathBuf>,
    pub background: Background,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Background {
    /// Something that will wake the session and that can still change files or is the checks.
    Working,
    /// Also when what is left at work may never end, such as a server.
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ending {
    /// The session goes on, and is shown this.
    Hold(String),
    /// The session finishes, and the person is shown this.
    Tell(String),
}

/// With the reason the session is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Refuse(String),
    Ask(String),
    Allow(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Text(String),
    ToolCall {
        tool: String,
        input: serde_json::Value,
    },
    ToolResult(String),
}

/// Kept apart: they cost differently and are not summed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Tokens {
    /// Stops at the highest number there is, for a wrong count in a transcript must not end a run.
    pub fn add(&mut self, other: Tokens) {
        self.input = self.input.saturating_add(other.input);
        self.output = self.output.saturating_add(other.output);
        self.cache_read = self.cache_read.saturating_add(other.cache_read);
        self.cache_write = self.cache_write.saturating_add(other.cache_write);
    }

    pub fn billable(&self) -> u64 {
        self.input.saturating_add(self.output)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Usage {
    pub model: Option<String>,
    pub tokens: Option<Tokens>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writes {
    Nothing,
    /// It runs code in a copy it makes, never in `dir`.
    Copy,
    Workspace,
}

#[derive(Clone)]
pub struct Task {
    pub dir: PathBuf,
    pub prompt: String,
    pub writes: Writes,
    /// `None` takes the harness's own default, here and for the effort.
    pub model: Option<String>,
    pub effort: Option<String>,
    pub timeout: Duration,
    /// The session to carry on, by the id its reply gave.
    pub resume: Option<String>,
    pub events: Option<Events>,
    pub needs: Needs,
    /// The session must leave the workspace as it found it, whatever `writes` says. A supervised
    /// run puts the workspace back itself; a headless harness does not, so the caller does.
    pub keeps_workspace: bool,
    /// A supervised session's offer tells it to export them, for `ns` does not start its process.
    pub env: std::collections::BTreeMap<String, String>,
}

impl Task {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    Anything,
    Verdict,
    Evidence,
}

impl Needs {
    pub fn is_check(self) -> bool {
        match self {
            Needs::Anything => false,
            Needs::Verdict | Needs::Evidence => true,
        }
    }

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

/// `None` is a kind that could not be read, which is not the same as 0.
#[derive(Debug, PartialEq, Default)]
pub struct Kinds {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
}

#[derive(Clone)]
pub struct Events {
    pub unit: String,
    pub state: String,
    /// The number of the first session the task runs, the number its transcript is kept under. A
    /// session started again after a bad moment has the next one, and the sessions are kept in
    /// that order. A session that ended on a usage limit is not kept, so the session that starts
    /// in its place has its number again.
    pub first: usize,
    /// Zero sends none.
    pub heartbeat: Duration,
    pub emit: std::rc::Rc<dyn Fn(serde_json::Value)>,
}

impl Events {
    pub fn session_start(&self, n: usize, on: RunsOn) {
        (self.emit)(serde_json::json!({
            "unit": self.unit, "session": "start", "state": self.state, "n": n,
            "model": on.model, "effort": on.effort
        }));
    }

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

pub struct Sessions<'a> {
    pub timeout: Duration,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
}

#[derive(Debug)]
pub struct Reply {
    pub text: String,
    pub success: bool,
    pub session: Option<String>,
    pub transcript: Vec<u8>,
    /// Of the sessions started again before this one, oldest first.
    pub earlier: Vec<Vec<u8>>,
    pub model: KeptModel,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    Missing,
    Unreadable(PathBuf),
    Transcript(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeptModel {
    Asked,
    /// By whoever ran the session; `None` when they named none.
    Named(Option<String>),
}

#[derive(Debug)]
pub struct TimedOut {
    pub seconds: u64,
    pub transcript: Vec<u8>,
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

#[derive(Debug)]
pub struct NotRun;

impl std::fmt::Display for NotRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the session was not started because an earlier one failed")
    }
}

impl std::error::Error for NotRun {}

pub fn earlier_count(result: &Result<Reply>) -> usize {
    match result {
        Ok(reply) => reply.earlier.len(),
        Err(e) => e.downcast_ref::<TimedOut>().map_or(0, |t| t.earlier.len()),
    }
}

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

pub fn unclaimed_of(error: &anyhow::Error) -> Option<&Unclaimed> {
    error.downcast_ref::<Unclaimed>()
}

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

pub fn get() -> Box<dyn Harness> {
    of(Kind::Claude)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Given {
    /// It reads files and does nothing else.
    FilesOnly,
    /// A shell in a sandbox without a network, and the skills of the directory it starts in.
    ShellAndSkills,
}

/// A session that may read and write only the directory it starts in, and nothing under `hidden` by
/// any name. It gets nothing of the user's own: no instructions, hooks, skills or servers. One whose
/// transcript shows that it read another place all the same is an error and no reply.
pub fn confined(given: Given, hidden: Vec<PathBuf>) -> Box<dyn Harness> {
    Box::new(claude::Claude::new(crate::os::get()).confined(given, hidden))
}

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

pub fn of(kind: Kind) -> Box<dyn Harness> {
    match kind {
        Kind::Claude => Box::new(claude::Claude::new(crate::os::get())),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn at(hour: u32) -> DateTime<Local> {
        use chrono::TimeZone;
        Local.with_ymd_and_hms(2026, 3, 10, hour, 0, 0).unwrap()
    }

    fn waited(
        until: Option<DateTime<Local>>,
        resets: Option<DateTime<Local>>,
        times: u32,
    ) -> (Result<&'static str>, u32, Vec<Duration>) {
        let calls = std::cell::Cell::new(0_u32);
        let slept = std::cell::RefCell::new(Vec::new());
        let sleep = |d| {
            slept.borrow_mut().push(d);
            Ok(())
        };
        let result = usage_limit_wait(until, &|| at(10), &sleep, || {
            calls.set(calls.get().strict_add(1));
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
        assert_eq!(slept, [Duration::from_hours(3)]);
    }

    #[test]
    fn a_reset_already_past_is_waited_a_minute_not_none() {
        let (result, _, slept) = waited(None, Some(at(9)), 1);
        assert!(result.is_ok());
        assert_eq!(slept, [Duration::from_mins(1)]);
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
        fn skill_prompt(&self, _: &str, _: &str) -> String {
            unreachable!()
        }
        fn skill_refusal(&self, _: &str) -> Option<String> {
            unreachable!()
        }
        fn skill_started(&self, _: &str, _: &str) -> Option<bool> {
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
            unreachable!()
        }
        fn hooks_set(&self, _: &std::path::Path, _: &[Hook], _: &str) -> anyhow::Result<bool> {
            unreachable!()
        }
        fn hooks_current(&self, _: &std::path::Path, _: &[Hook], _: &str) -> anyhow::Result<bool> {
            unreachable!()
        }
        fn hook_shell_command_read(&self, _: &str) -> anyhow::Result<Option<ShellCommand>> {
            unreachable!()
        }
        fn hook_post_read(&self, _: &str) -> Option<crate::forge::Posted> {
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
        fn hook_prompt_read(&self, _: &str) -> anyhow::Result<Option<Prompt>> {
            unreachable!()
        }
        fn hook_finish_read(&self, _: &str) -> anyhow::Result<Option<Finish>> {
            unreachable!()
        }
        fn hook_ending_write(&self, _: &Ending) -> String {
            unreachable!()
        }
        fn hook_tool_texts_read(&self, _: &str) -> Vec<String> {
            unreachable!()
        }
        fn hook_prompt_note_write(&self, _: &str) -> String {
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
            writes: Writes::Nothing,
            model: None,
            effort: None,
            timeout: Duration::ZERO,
            resume: None,
            needs,
            keeps_workspace: false,
            env: BTreeMap::new(),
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
            seen: std::cell::RefCell::default(),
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
        for (i, task) in tasks.iter_mut().enumerate() {
            task.events.as_mut().unwrap().first = 1 + i;
        }
        let results = harness.tasks_run(&tasks);
        assert_eq!(texts(&results), ["ok true", "ok true", "ok true"]);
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
