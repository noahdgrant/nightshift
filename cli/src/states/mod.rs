pub mod after_merge;
mod base;
pub mod build;
pub(crate) mod build_summary;
mod check;
pub mod clean_up;
mod escaped_case;
pub mod findings;
pub mod left;
mod markdown;
pub mod merge_queue;
mod musts;
mod passed;
pub mod proof;
pub mod rebase;
pub(crate) mod resolution;
pub mod retrospective;
pub mod review;
pub mod review_page;
pub mod risk;
pub mod rounds;
pub(crate) mod scope;
mod setup;
pub mod ship;
pub mod standards;
mod summary_section;
pub mod verdict;

pub use proof::{unproven_list, unproven_note};

pub fn rounds_so_far(dir: &std::path::Path, unit: &str, kind: &str) -> usize {
    rounds::Rounds::new(dir, unit, kind).so_far()
}

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Context as _, Result};
use chrono::{DateTime, Local};
use serde::Serialize;
use serde_json::{json, Value};

use crate::forge::{self, Forge, Unit};
use crate::harness::{self, Events, Harness, KeptModel, Reply, RunsOn, Task, TimedOut};
use crate::manifest::{self, Place};
use crate::os::Os;
use crate::record_approval::{self, Begun};
use crate::runlog::{self, RunLog};
use crate::state::{Outcome, State};
use crate::transcripts::Transcripts;
use crate::vcs::Vcs;
use crate::workspace::Workspace;

pub(crate) const BUILT_SNAPSHOT: &str = "built.snapshot";

pub struct Context {
    pub vcs: Box<dyn Vcs>,
    pub forge: Box<dyn Forge>,
    pub harness: Box<dyn Harness>,
    pub os: Box<dyn Os>,
    /// Where `ns` was started, inside the repository.
    pub from: PathBuf,
    pub unit: u64,
    pub workspace: Option<Workspace>,
    pub ship: ship::Options,
    pub harness_timeout: Duration,
    pub checks_timeout: Duration,
    /// The model the person asked for, which beats every key of `[model]`.
    pub model: Option<String>,
    /// When `ns runner start` stops. A usage limit that resets after it is not waited for.
    pub until: Option<DateTime<Local>>,
    /// Zero says nothing until the session ends.
    pub heartbeat: Duration,
}

impl Context {
    /// Gives sessions and checks no time: a command sets on top what it uses.
    pub fn new(vcs: Box<dyn Vcs>, from: PathBuf, unit: u64) -> Self {
        Context {
            vcs,
            forge: crate::forge::get(),
            harness: crate::harness::get(),
            os: crate::os::get(),
            from,
            unit,
            workspace: None,
            ship: ship::Options::default(),
            harness_timeout: Duration::ZERO,
            checks_timeout: Duration::ZERO,
            model: None,
            until: None,
            heartbeat: Duration::ZERO,
        }
    }

    pub(crate) fn model_find(&self, place: Place) -> Result<Option<String>> {
        let root = self.vcs.root_find(&self.from)?;
        manifest::model_read(&root, place, self.model.as_deref())
    }

    pub(crate) fn effort_find(&self, place: Place) -> Result<Option<String>> {
        let root = self.vcs.root_find(&self.from)?;
        let model = self.model_find(place)?;
        manifest::effort_read(&root, place, None, &*self.harness, model.as_deref())
    }

    /// `[run.env]` of the main checkout, never of the workspace, so a unit cannot change its own.
    pub(crate) fn unit_env(&self) -> Result<BTreeMap<String, String>> {
        let Some(workspace) = &self.workspace else {
            return Ok(BTreeMap::new());
        };
        let root = self.vcs.root_find(&self.from)?;
        manifest::unit_env_read(&root)?.expand(&manifest::UnitPlace {
            unit: &self.unit.to_string(),
            workspace: &workspace.path,
            outer: &|name| std::env::var(name).ok(),
        })
    }
}

/// What a state produced besides its outcome, as fields of the event of the move out of it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Facts {
    pub verdict: Option<verdict::Verdict>,
    pub findings: Option<usize>,
    pub artifact: Option<std::path::PathBuf>,
    pub sessions: Option<Vec<SessionVerdict>>,
    /// Not counted in `findings`.
    pub not_confirmed: Option<usize>,
    pub requirements: Option<verdict::Verdict>,
    pub outstanding: Option<Vec<String>>,
    /// The address, when `ship` left it for a person to merge.
    pub change_request: Option<String>,
    pub conflicts: Option<Vec<crate::vcs::Conflict>>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionVerdict {
    pub name: String,
    pub verdict: Option<verdict::Verdict>,
}

/// An event with the facts, as they are printed and logged.
#[derive(Serialize)]
struct WithFacts<'a> {
    #[serde(flatten)]
    event: &'a Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    verdict: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    findings: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    not_confirmed: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    requirements: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outstanding: Option<&'a [String]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    change_request: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    conflicts: Option<Vec<ConflictSeen<'a>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artifact: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sessions: Option<Vec<SessionSeen<'a>>>,
}

#[derive(Serialize)]
struct ConflictSeen<'a> {
    file: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    commit: Option<&'a str>,
}

#[derive(Serialize)]
struct SessionSeen<'a> {
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    verdict: Option<&'static str>,
}

impl ConflictSeen<'_> {
    fn of(conflict: &crate::vcs::Conflict) -> ConflictSeen<'_> {
        ConflictSeen {
            file: &conflict.file,
            commit: conflict.commit.as_deref(),
        }
    }
}

impl SessionSeen<'_> {
    fn of(session: &SessionVerdict) -> SessionSeen<'_> {
        SessionSeen {
            name: &session.name,
            verdict: session.verdict.as_ref().map(verdict::Verdict::word),
        }
    }
}

/// A harness can write `VERDICT: ERROR` itself, and that word never reaches an event.
pub(crate) fn reported(verdict: Option<verdict::Verdict>) -> Option<verdict::Verdict> {
    verdict.filter(|v| *v != verdict::Verdict::Error)
}

impl Facts {
    pub(crate) fn check(
        verdict: Option<verdict::Verdict>,
        findings: usize,
        artifact: &std::path::Path,
    ) -> Facts {
        Facts {
            verdict: reported(verdict),
            findings: Some(findings),
            artifact: Some(artifact.to_path_buf()),
            sessions: None,
            not_confirmed: None,
            requirements: None,
            outstanding: None,
            change_request: None,
            conflicts: None,
            error: None,
        }
    }

    pub fn onto(&self, event: &mut Value) {
        let word = |v: &Option<verdict::Verdict>| v.as_ref().map(verdict::Verdict::word);
        *event = json!(WithFacts {
            event,
            verdict: word(&self.verdict),
            findings: self.findings,
            not_confirmed: self.not_confirmed,
            requirements: word(&self.requirements),
            outstanding: self.outstanding.as_deref(),
            change_request: self.change_request.as_deref(),
            error: self.error.as_deref(),
            conflicts: self
                .conflicts
                .as_ref()
                .map(|conflicts| conflicts.iter().map(ConflictSeen::of).collect()),
            artifact: self.artifact.as_ref().map(|p| p.display().to_string()),
            sessions: self
                .sessions
                .as_ref()
                .map(|sessions| sessions.iter().map(SessionSeen::of).collect()),
        });
    }
}

pub struct Done {
    pub outcome: Outcome,
    pub facts: Facts,
}

impl From<Outcome> for Done {
    fn from(outcome: Outcome) -> Self {
        Done {
            outcome,
            facts: Facts::default(),
        }
    }
}

/// `Err` means the state itself went wrong, which `Outcome::Redo` repeats.
pub fn run(ctx: &mut Context, state: State) -> Result<Done> {
    match state {
        State::Setup => setup::run(ctx).map(Done::from),
        State::Build => build::run(ctx),
        State::Review => review::run(ctx),
        State::Ship => ship::run(ctx),
        State::Retrospective => retrospective::run(ctx).map(Done::from),
        State::CleanUp => clean_up::run(ctx).map(Done::from),
        State::Done | State::Stuck => Ok(Outcome::Pass.into()),
    }
}

/// The error holds a [`Waits`](crate::record_approval::Waits) when no person approved the spec or
/// the plan as it is now: no session works from a text that waits.
pub(crate) fn unit_described_get(ctx: &Context) -> Result<Unit> {
    let root = ctx.vcs.root_find(&ctx.from)?;
    let mut unit = ctx.forge.unit_get(&root, ctx.unit)?;
    let comments = ctx.forge.unit_comments_list(&root, ctx.unit)?;
    let log = RunLog::open(ctx.vcs.as_ref(), &root)?;
    let id = ctx.unit.to_string();
    let records = record_approval::seen(&unit, &comments);
    if log.records_last(&id)?.as_ref() != Some(&records) {
        log.append(&serde_json::json!({ "unit": id, "records": records }))?;
    }
    if let Some(waits) = record_approval::waits_find(&unit, &comments, Begun::Yes) {
        return Err(waits.into());
    }
    unit.body = forge::described(&unit.body, &unit.url, &comments);
    Ok(unit)
}

pub(crate) fn session_run(ctx: &Context, state: State, task: &Task) -> Result<Reply> {
    sessions_run(ctx, state, std::slice::from_ref(task))?
        .pop()
        .context("the harness returned no result for a session")?
}

/// The numbers of the sessions are reserved before any starts, so each is named and kept under its
/// own whatever order they end in. A usage limit on some of them is waited out once every other has
/// ended, and only those are run again, under the same numbers.
///
/// An `Err` is for what stopped the batch as a whole.
pub(crate) fn sessions_run(
    ctx: &Context,
    state: State,
    tasks: &[Task],
) -> Result<Vec<Result<Reply>>> {
    let root = ctx.vcs.root_find(&ctx.from)?;
    let kept = Transcripts::open(ctx.vcs.as_ref(), &root)?;
    let unit = ctx.unit.to_string();
    let log = RunLog::open(ctx.vcs.as_ref(), &root)?;
    let first = kept.next(&unit, state)?;
    let emit: Rc<dyn Fn(serde_json::Value)> = Rc::new(move |event| {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "a reader that went away must not stop the session, and the log has the event"
        )]
        let _ = writeln!(std::io::stdout(), "{}", runlog::event_printed(&event));
        if let Err(e) = log.append(&event) {
            eprintln!("ns: cannot log an event: {e:#}");
        }
    });
    let in_workspace = |task: &Task| ctx.workspace.as_ref().is_some_and(|w| w.path == task.dir);
    let env = if tasks.iter().any(in_workspace) {
        ctx.unit_env()?
    } else {
        BTreeMap::new()
    };
    let tasks: Vec<Task> = tasks
        .iter()
        .enumerate()
        .map(|(i, task)| {
            let mut task = task.clone();
            if in_workspace(&task) {
                task.env.extend(env.clone());
            }
            task.events = Some(Events {
                unit: unit.clone(),
                state: state.to_string(),
                first: first.saturating_add(i),
                heartbeat: ctx.heartbeat,
                emit: emit.clone(),
            });
            task
        })
        .collect();
    let mut results: BTreeMap<usize, Result<Reply>> = BTreeMap::new();
    let mut pending: Vec<(usize, &Task)> = tasks.iter().enumerate().collect();
    let ran = harness::usage_limit_wait(
        ctx.until,
        &|| ctx.os.time_now(),
        &|d| ctx.os.sleep(d),
        || {
            let batch: Vec<Task> = pending.iter().map(|(_, task)| (*task).clone()).collect();
            let mut again = Vec::new();
            let mut limited = Vec::new();
            for (&(i, task), result) in pending.iter().zip(ctx.harness.tasks_run(&batch)) {
                match &result {
                    Err(e) if e.downcast_ref::<harness::NotRun>().is_some() => {
                        again.push((i, task));
                    }
                    Err(e) => {
                        if let Some(limit) = harness::usage_limit_of(e) {
                            limited.push(limit.resets);
                            again.push((i, task));
                        }
                    }
                    Ok(_) => {}
                }
                results.insert(i, result);
            }
            pending = again;
            if limited.is_empty() {
                return Ok(());
            }
            // A limit that does not say when it resets is the one the run cannot wait for.
            let resets = limited.iter().copied().collect::<Option<Vec<_>>>();
            Err(harness::UsageLimit {
                resets: resets.and_then(|all| all.into_iter().max()),
            }
            .into())
        },
    );
    if let Err(e) = ran {
        if harness::usage_limit_of(&e).is_none() {
            // The run was stopped while it waited.
            for (k, (i, _)) in pending.iter().enumerate() {
                let error = if k == 0 {
                    anyhow::anyhow!("{e:#}")
                } else {
                    anyhow::anyhow!("the run was stopped")
                };
                results.insert(*i, Err(error));
            }
        }
    }
    let results: Vec<Result<Reply>> = (0..tasks.len())
        .map(|i| results.remove(&i))
        .map(|r| r.unwrap_or_else(|| Err(harness::NotRun.into())))
        .collect();
    let mut extra = 0;
    for (i, (task, result)) in tasks.iter().zip(&results).enumerate() {
        let (raws, on): (Vec<&Vec<u8>>, RunsOn) = match result {
            Ok(reply) => (
                reply.earlier.iter().chain([&reply.transcript]).collect(),
                match &reply.model {
                    KeptModel::Asked => task.runs_on(),
                    // Whoever ran it chose its effort, and does not say it.
                    KeptModel::Named(model) => RunsOn {
                        model: model.as_deref(),
                        effort: None,
                    },
                },
            ),
            Err(e) => match e.downcast_ref::<TimedOut>() {
                Some(t) => (
                    t.earlier.iter().chain([&t.transcript]).collect(),
                    task.runs_on(),
                ),
                None => (Vec::new(), RunsOn::default()),
            },
        };
        for (j, raw) in raws.into_iter().enumerate() {
            let n = [i, extra, j].into_iter().fold(first, usize::saturating_add);
            kept.keep_as(&unit, state, n, raw, on)?;
        }
        extra = extra.saturating_add(harness::earlier_count(result));
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_verdict_adds_no_verdict_field() {
        let facts = Facts::check(
            Some(verdict::Verdict::Error),
            0,
            std::path::Path::new("a.md"),
        );
        let mut event = serde_json::json!({"unit": "u"});
        facts.onto(&mut event);
        assert_eq!(
            event,
            serde_json::json!({"unit": "u", "findings": 0, "artifact": "a.md"})
        );
    }

    use crate::harness::{UsageLimit, Writes};
    use crate::os::Finished;
    use chrono::TimeZone;
    use std::cell::{Cell, RefCell};
    use std::process::Command;
    use std::rc::Rc;

    fn at(hour: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 3, 10, hour, 0, 0)
            .earliest()
            .unwrap()
    }

    struct Clock(Rc<RefCell<Vec<Duration>>>);

    impl Os for Clock {
        fn script_commands(&self, _: &str) -> Vec<Vec<String>> {
            unreachable!()
        }
        fn disk_free(&self, _: &std::path::Path) -> Result<u64> {
            unreachable!()
        }
        fn interrupt_catch(&self) -> Result<crate::os::Interrupts> {
            unreachable!()
        }
        fn stop_catch(&self) -> Result<()> {
            unreachable!()
        }
        fn process_kill(&self, _: u32) -> Result<()> {
            unreachable!()
        }
        fn runner_stop_catch(&self) -> Result<()> {
            unreachable!()
        }
        fn runner_stop(&self, _: u32, _: crate::os::RunnerStop) -> Result<()> {
            unreachable!()
        }
        fn group_run(
            &self,
            _: std::process::Command,
            _: &[u8],
            _: std::time::Duration,
        ) -> anyhow::Result<crate::os::Finished> {
            unreachable!()
        }
        fn process_stream(
            &self,
            _: Command,
            _: &[u8],
            _: Duration,
            _: Duration,
            _: &mut dyn FnMut(crate::os::Streamed) -> std::ops::ControlFlow<()>,
        ) -> Result<Finished> {
            unreachable!()
        }
        fn process_interact(&self, _: Command) -> Result<bool> {
            unreachable!()
        }
        fn process_replace(&self, _: Command) -> anyhow::Error {
            unreachable!()
        }
        fn shell_command(&self, _: &str) -> Command {
            unreachable!()
        }
        fn time_now(&self) -> DateTime<Local> {
            at(10)
        }
        fn sleep(&self, d: Duration) -> Result<()> {
            self.0.borrow_mut().push(d);
            Ok(())
        }
        fn runner_install(&self, _: &crate::os::Runner) -> Result<crate::os::Installed> {
            unreachable!()
        }
        fn runner_remove(&self, _: &std::path::Path) -> Result<bool> {
            unreachable!()
        }
        fn runner_check(&self, _: &crate::os::Runner) -> Result<crate::os::RunnerState> {
            unreachable!()
        }
    }

    /// The directory of each task a harness was called with, and the `SEEN` it was given.
    type Seen = Rc<RefCell<Vec<(PathBuf, Option<String>)>>>;

    struct Limited(Rc<Cell<u32>>, Rc<RefCell<Vec<usize>>>, Seen);

    impl Harness for Limited {
        fn repository_files(&self) -> Vec<&'static str> {
            unreachable!()
        }
        fn effort_check(&self, _: &str, _: Option<&str>) -> Result<()> {
            unreachable!()
        }
        fn containment_get(&self) -> String {
            unreachable!()
        }
        fn session_probe(&self, _: &std::path::Path) -> Result<crate::harness::Start> {
            unreachable!()
        }
        fn version_get(&self) -> Result<String> {
            unreachable!()
        }
        fn skills_dir(&self) -> &'static str {
            unreachable!()
        }
        fn user_skills_dir(&self) -> anyhow::Result<std::path::PathBuf> {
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
        fn hooks_set(
            &self,
            _: &std::path::Path,
            _: &[crate::harness::Hook],
            _: &str,
        ) -> anyhow::Result<bool> {
            unreachable!()
        }
        fn hooks_current(
            &self,
            _: &std::path::Path,
            _: &[crate::harness::Hook],
            _: &str,
        ) -> anyhow::Result<bool> {
            unreachable!()
        }
        fn hook_shell_command_read(
            &self,
            _: &str,
        ) -> anyhow::Result<Option<crate::harness::ShellCommand>> {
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
        fn hook_decision_write(&self, _: &crate::harness::Decision) -> String {
            unreachable!()
        }
        fn hook_prompt_read(&self, _: &str) -> anyhow::Result<Option<crate::harness::Prompt>> {
            unreachable!()
        }
        fn hook_finish_read(&self, _: &str) -> anyhow::Result<Option<crate::harness::Finish>> {
            unreachable!()
        }
        fn hook_ending_write(&self, _: &crate::harness::Ending) -> String {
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
            self.0.set(self.0.get().strict_add(1));
            self.2
                .borrow_mut()
                .push((task.dir.clone(), task.env.get("SEEN").cloned()));
            let ev = task.events.as_ref().expect("a state's session has events");
            (ev.emit)(
                serde_json::json!({"unit": ev.unit, "session": "start", "state": ev.state, "n": ev.first}),
            );
            let log = RunLog::open(crate::vcs::get().as_ref(), &task.dir).unwrap();
            self.1.borrow_mut().push(log.events().unwrap().len());
            if self.0.get() == 1 {
                return Err(UsageLimit {
                    resets: Some(at(13)),
                }
                .into());
            }
            Ok(Reply {
                text: "done".into(),
                success: true,
                session: None,
                transcript: b"{}".to_vec(),
                earlier: Vec::new(),
                model: crate::harness::KeptModel::Asked,
            })
        }
        fn transcript_find(
            &self,
            _: &str,
            _: std::time::SystemTime,
        ) -> anyhow::Result<crate::harness::Found> {
            unreachable!()
        }
        fn transcript_render(&self, _: &str) -> String {
            unreachable!()
        }
        fn transcript_said_list(&self, _: &str) -> Vec<String> {
            Vec::new()
        }
        fn transcript_messages(&self, _: &str) -> Vec<crate::harness::Message> {
            unreachable!()
        }
        fn transcript_usage(&self, _: &str) -> crate::harness::Usage {
            unreachable!()
        }
        fn session_interact(&self, _: &std::path::Path, _: &str) -> Result<bool> {
            unreachable!()
        }
    }

    #[test]
    fn session_run_waits_out_a_usage_limit_with_a_reset_and_calls_again() {
        let repo = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(repo.path())
                .output()
                .unwrap();
            assert!(out.status.success());
        };
        git(&["init", "-q"]);
        let slept = Rc::new(RefCell::new(Vec::new()));
        let calls = Rc::new(Cell::new(0));
        let logged = Rc::new(RefCell::new(Vec::new()));
        // Two sessions of the state are already kept, so the next is number 3.
        let kept = Transcripts::open(crate::vcs::get().as_ref(), repo.path()).unwrap();
        kept.keep("7", State::Build, b"{}", None).unwrap();
        kept.keep("7", State::Build, b"{}", None).unwrap();
        let ctx = Context {
            harness: Box::new(Limited(calls.clone(), logged.clone(), Rc::default())),
            os: Box::new(Clock(slept.clone())),
            harness_timeout: Duration::from_secs(1),
            checks_timeout: Duration::from_secs(1),
            ..Context::new(crate::vcs::get(), repo.path().to_path_buf(), 7)
        };
        let task = Task {
            dir: repo.path().to_path_buf(),
            prompt: String::new(),
            writes: Writes::Nothing,
            model: None,
            effort: None,
            timeout: Duration::from_secs(1),
            resume: None,
            needs: crate::harness::Needs::Anything,
            keeps_workspace: false,
            env: Default::default(),
            events: None,
        };
        let reply = session_run(&ctx, State::Build, &task).unwrap();
        assert_eq!(reply.text, "done");
        assert_eq!(calls.get(), 2);
        assert_eq!(*slept.borrow(), [Duration::from_secs(3 * 3600)]);
        // Each session's start was in the run log while the session still ran, not after it.
        assert_eq!(*logged.borrow(), [1, 2]);
        let log = RunLog::open(ctx.vcs.as_ref(), repo.path()).unwrap();
        let events = log.events().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["session"], "start");
        assert_eq!(events[0]["state"], "build");
        assert_eq!(events[0]["unit"], "7");
        assert_eq!(events[0]["n"], 3);
    }

    #[test]
    fn sessions_run_runs_a_headless_batch_one_at_a_time_and_waits_out_a_limit_once() {
        let repo = tempfile::tempdir().unwrap();
        let out = Command::new("git")
            .args(["init", "-q"])
            .current_dir(repo.path())
            .output()
            .unwrap();
        assert!(out.status.success());
        let slept = Rc::new(RefCell::new(Vec::new()));
        let calls = Rc::new(Cell::new(0));
        let ctx = Context {
            harness: Box::new(Limited(calls.clone(), Rc::default(), Rc::default())),
            os: Box::new(Clock(slept.clone())),
            ..Context::new(crate::vcs::get(), repo.path().to_path_buf(), 7)
        };
        let task = |prompt: &str| Task {
            dir: repo.path().to_path_buf(),
            prompt: prompt.to_string(),
            writes: Writes::Nothing,
            model: None,
            effort: None,
            timeout: Duration::from_secs(1),
            resume: None,
            needs: crate::harness::Needs::Anything,
            keeps_workspace: false,
            env: Default::default(),
            events: None,
        };
        let results =
            sessions_run(&ctx, State::Review, &[task("a"), task("b"), task("c")]).unwrap();
        assert_eq!(results.len(), 3);
        assert!(results
            .iter()
            .all(|r| r.as_ref().is_ok_and(|r| r.text == "done")));
        // The first session hit the limit, so the others were not started until the reset; then
        // all three ran, one after another.
        assert_eq!(calls.get(), 4);
        assert_eq!(*slept.borrow(), [Duration::from_secs(3 * 3600)]);
        let log = RunLog::open(ctx.vcs.as_ref(), repo.path()).unwrap();
        let started: Vec<_> = log
            .events()
            .unwrap()
            .iter()
            .map(|e| e["n"].as_u64().unwrap())
            .collect();
        assert_eq!(started, [1, 1, 2, 3]);
        let kept = Transcripts::open(ctx.vcs.as_ref(), repo.path()).unwrap();
        let numbers: Vec<_> = kept.sessions("7").unwrap().iter().map(|s| s.n).collect();
        assert_eq!(numbers, [1, 2, 3]);
    }
    #[test]
    fn only_the_sessions_in_the_units_workspace_get_its_run_env() {
        let repo = tempfile::tempdir().unwrap();
        let out = Command::new("git")
            .args(["init", "-q"])
            .current_dir(repo.path())
            .output()
            .unwrap();
        assert!(out.status.success());
        std::fs::create_dir_all(repo.path().join(".nightshift")).unwrap();
        std::fs::write(
            repo.path().join(".nightshift/nightshift.toml"),
            "[run.env]\nSEEN = \"{unit} {workspace}\"\n",
        )
        .unwrap();
        let workspace = repo.path().join("w");
        std::fs::create_dir_all(&workspace).unwrap();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let ctx = Context {
            harness: Box::new(Limited(Rc::default(), Rc::default(), seen.clone())),
            os: Box::new(Clock(Rc::default())),
            workspace: Some(Workspace {
                path: workspace.clone(),
                branch: "ns/7".into(),
            }),
            ..Context::new(crate::vcs::get(), repo.path().to_path_buf(), 7)
        };
        let task = |dir: &std::path::Path| Task {
            dir: dir.to_path_buf(),
            prompt: String::new(),
            writes: Writes::Nothing,
            model: None,
            effort: None,
            timeout: Duration::from_secs(1),
            resume: None,
            needs: crate::harness::Needs::Anything,
            keeps_workspace: false,
            env: Default::default(),
            events: None,
        };
        sessions_run(
            &ctx,
            State::Retrospective,
            &[task(&workspace), task(repo.path())],
        )
        .unwrap();
        let in_workspace = Some(format!("7 {}", workspace.display()));
        assert_eq!(
            *seen.borrow(),
            [
                (workspace.clone(), in_workspace.clone()),
                (workspace.clone(), in_workspace),
                (repo.path().to_path_buf(), None),
            ]
        );
    }
}
