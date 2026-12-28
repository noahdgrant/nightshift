//! What each state does. A state passes by returning `Ok` and fails by returning `Err`.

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

/// How many runs of the check called `kind` (`proof`, `review`) the unit has kept in `dir`.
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

/// The artifact `build` leaves with a snapshot of the workspace as it ended the build.
pub(crate) const BUILT_SNAPSHOT: &str = "built.snapshot";

/// Everything a state works with.
pub struct Context {
    pub vcs: Box<dyn Vcs>,
    pub forge: Box<dyn Forge>,
    pub harness: Box<dyn Harness>,
    pub os: Box<dyn Os>,
    /// Where `ns` was started, inside the repository.
    pub from: PathBuf,
    pub unit: u64,
    /// Set by `setup`.
    pub workspace: Option<Workspace>,
    pub ship: ship::Options,
    /// How long a harness session may take.
    pub harness_timeout: Duration,
    /// How long the repository's checks may take.
    pub checks_timeout: Duration,
    /// The model the person asked for, which beats every key of `[model]`.
    pub model: Option<String>,
    /// The moment `ns runner start` stops, when it was told one. A usage limit that resets after it is
    /// not waited for.
    pub until: Option<DateTime<Local>>,
    /// How often a running session says it is alive. Zero says nothing until it ends.
    pub heartbeat: Duration,
}

impl Context {
    /// The context of `unit` with the real forge, harness and operating system, no workspace yet,
    /// and nothing to wait for: it does not ship, gives sessions and checks no time and beats no
    /// heartbeat. A command sets on top what it uses.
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

    /// The model a session at `place` uses.
    pub(crate) fn model_find(&self, place: Place) -> Result<Option<String>> {
        let root = self.vcs.root_find(&self.from)?;
        manifest::model_read(&root, place, self.model.as_deref())
    }

    /// The effort a session at `place` uses.
    pub(crate) fn effort_find(&self, place: Place) -> Result<Option<String>> {
        let root = self.vcs.root_find(&self.from)?;
        let model = self.model_find(place)?;
        manifest::effort_read(&root, place, None, &*self.harness, model.as_deref())
    }

    /// The variables the unit's sessions and checks get in its workspace: `[run.env]` of the main
    /// checkout, never of the workspace, so a unit cannot change its own. Empty before `setup`.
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

/// What a state produced besides its outcome, as fields of the event of the move out of it. A
/// state sets only the facts it has, and only these fields can ride on an event.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Facts {
    /// How a check ended.
    pub verdict: Option<verdict::Verdict>,
    /// How many findings a check made.
    pub findings: Option<usize>,
    /// The path in the workspace of the notes the state kept.
    pub artifact: Option<std::path::PathBuf>,
    /// The name and verdict of each review session.
    pub sessions: Option<Vec<SessionVerdict>>,
    /// How many findings of a review its verifiers did not confirm. They are not in `findings`.
    pub not_confirmed: Option<usize>,
    /// How the proof of the requirements ended.
    pub requirements: Option<verdict::Verdict>,
    /// The requirements a review left to be checked once the change has merged.
    pub outstanding: Option<Vec<String>>,
    /// The address of the change request `ship` left for a person to merge.
    pub change_request: Option<String>,
    /// The files the unit's commit could not be rebased onto the base branch in, by `ship` or
    /// before a state.
    pub conflicts: Option<Vec<crate::vcs::Conflict>>,
    /// What a state that went wrong failed with, as it was printed.
    pub error: Option<String>,
}

/// How one review session ended.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionVerdict {
    pub name: String,
    pub verdict: Option<verdict::Verdict>,
}

/// The verdict an event may carry: `PASS`, `FAIL` or `INCONCLUSIVE`. A harness can write
/// `VERDICT: ERROR` itself, and that word never reaches an event.
pub(crate) fn reported(verdict: Option<verdict::Verdict>) -> Option<verdict::Verdict> {
    verdict.filter(|v| *v != verdict::Verdict::Error)
}

impl Facts {
    /// The facts of a check: its `verdict` when the evidence has one, its `findings` count and
    /// the path of the `artifact` it kept.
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

    /// Adds the facts that are set to `event`, an object, as fields. The one place the names of
    /// the fields are spelled, and no other field of the event is touched.
    pub fn onto(&self, event: &mut serde_json::Value) {
        if let Some(v) = &self.verdict {
            event["verdict"] = v.word().into();
        }
        if let Some(n) = self.findings {
            event["findings"] = n.into();
        }
        if let Some(n) = self.not_confirmed {
            event["not_confirmed"] = n.into();
        }
        if let Some(v) = &self.requirements {
            event["requirements"] = v.word().into();
        }
        if let Some(ids) = &self.outstanding {
            event["outstanding"] = ids.clone().into();
        }
        if let Some(url) = &self.change_request {
            event["change_request"] = url.as_str().into();
        }
        if let Some(error) = &self.error {
            event["error"] = error.as_str().into();
        }
        if let Some(conflicts) = &self.conflicts {
            event["conflicts"] = conflicts
                .iter()
                .map(|c| {
                    let mut entry = serde_json::json!({ "file": c.file });
                    if let Some(commit) = &c.commit {
                        entry["commit"] = commit.as_str().into();
                    }
                    entry
                })
                .collect::<Vec<_>>()
                .into();
        }
        if let Some(path) = &self.artifact {
            event["artifact"] = path.display().to_string().into();
        }
        if let Some(sessions) = &self.sessions {
            event["sessions"] = sessions
                .iter()
                .map(|s| {
                    let mut entry = serde_json::json!({ "name": s.name });
                    if let Some(v) = &s.verdict {
                        entry["verdict"] = v.word().into();
                    }
                    entry
                })
                .collect::<Vec<_>>()
                .into();
        }
    }
}

/// How a state ended and the facts it left.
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

/// Runs one state. `Err` means the state itself went wrong, which `Outcome::Redo` repeats.
pub fn run(ctx: &mut Context, state: State) -> Result<Done> {
    match state {
        State::Setup => setup::run(ctx).map(Done::from),
        State::Build => build::run(ctx),
        State::Review => review::run(ctx),
        State::Ship => ship::run(ctx),
        State::Retrospective => retrospective::run(ctx).map(Done::from),
        State::CleanUp => clean_up::run(ctx).map(Done::from),
        _ => Ok(Outcome::Pass.into()),
    }
}

/// The unit as the sessions that work on it read it: its body is followed by its spec, its plan and
/// its other comments from the team, as [`forge::described`] shows them. An error that holds a
/// [`Waits`](crate::record_approval::Waits) when no person approved the spec or the plan as it is
/// now: no session works from a text that waits. The run log is told which spec and plan they are,
/// when they are not those it was told last.
pub(crate) fn unit_described_get(ctx: &Context) -> Result<Unit> {
    let root = ctx.vcs.root_find(&ctx.from)?;
    let mut unit = ctx.forge.unit_get(&root, ctx.unit)?;
    let comments = ctx.forge.unit_comments_list(&root, ctx.unit)?;
    let log = RunLog::open(ctx.vcs.as_ref(), &root)?;
    let id = ctx.unit.to_string();
    let records = record_approval::entry(&unit, &comments);
    if log.records_last(&id)?.as_ref() != Some(&records) {
        log.append(&serde_json::json!({ "unit": id, "records": records }))?;
    }
    if let Some(waits) = record_approval::waits_find(&unit, &comments, Begun::Yes) {
        return Err(waits.into());
    }
    unit.body = forge::described(&unit.body, &unit.url, &comments);
    Ok(unit)
}

/// Runs a session of `state` and keeps its transcript, also when the session ran out of time,
/// which is when it is most wanted.
pub(crate) fn session_run(ctx: &Context, state: State, task: &Task) -> Result<Reply> {
    sessions_run(ctx, state, std::slice::from_ref(task))?
        .pop()
        .context("the harness returned no result for a session")?
}

/// [`session_run`] for a batch of `tasks`, which the harness may run side by side: the result of
/// each, in order, and the transcript of each kept. The numbers `n..n+k` of the sessions are
/// reserved before any starts, so each is named and kept under its own whatever order they end in.
/// A usage limit on some of them is waited out once every other has ended, and only those are run
/// again, under the same numbers. An `Err` is for what stopped the batch as a whole.
pub(crate) fn sessions_run(
    ctx: &Context,
    state: State,
    tasks: &[Task],
) -> Result<Vec<Result<Reply>>> {
    let root = ctx.vcs.root_find(&ctx.from)?;
    let kept = Transcripts::open(ctx.vcs.as_ref(), &root)?;
    let unit = ctx.unit.to_string();
    // What a session says is printed as it happens and kept in the run log like a move.
    let log = RunLog::open(ctx.vcs.as_ref(), &root)?;
    let first = kept.next(&unit, state)?;
    let emit: Rc<dyn Fn(serde_json::Value)> = Rc::new(move |event| {
        // A reader that went away must not stop the session, so a failed write is ignored.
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
                first: first + i,
                heartbeat: ctx.heartbeat,
                emit: emit.clone(),
            });
            task
        })
        .collect();
    let mut results: Vec<Option<Result<Reply>>> = tasks.iter().map(|_| None).collect();
    let mut pending: Vec<usize> = (0..tasks.len()).collect();
    // A usage limit that says when it resets is waited out here, so the state goes on in place.
    let ran = harness::usage_limit_wait(
        ctx.until,
        &|| ctx.os.time_now(),
        &|d| ctx.os.sleep(d),
        || {
            let batch: Vec<Task> = pending.iter().map(|&i| tasks[i].clone()).collect();
            let mut again = Vec::new();
            let mut limited = Vec::new();
            for (&i, result) in pending.iter().zip(ctx.harness.tasks_run(&batch)) {
                match &result {
                    Err(e) if e.downcast_ref::<harness::NotRun>().is_some() => again.push(i),
                    Err(e) => {
                        if let Some(limit) = harness::usage_limit_of(e) {
                            limited.push(limit.resets);
                            again.push(i);
                        }
                    }
                    Ok(_) => {}
                }
                results[i] = Some(result);
            }
            pending = again;
            if limited.is_empty() {
                return Ok(());
            }
            // One that does not say when it resets is the one the run cannot wait for.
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
            for (k, &i) in pending.iter().enumerate() {
                results[i] = Some(Err(if k == 0 {
                    anyhow::anyhow!("{e:#}")
                } else {
                    anyhow::anyhow!("the run was stopped")
                }));
            }
        }
    }
    let results: Vec<Result<Reply>> = results
        .into_iter()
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
            kept.keep_as(&unit, state, first + i + extra + j, raw, on)?;
        }
        extra += harness::earlier_count(result);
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

    use crate::harness::UsageLimit;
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

    /// An operating system at 10:00 that records how long it was asked to sleep.
    struct Clock(Rc<RefCell<Vec<Duration>>>);

    impl Os for Clock {
        fn script_commands(&self, _: &str) -> Vec<Vec<String>> {
            unreachable!()
        }
        fn disk_free(&self, _: &std::path::Path) -> Result<u64> {
            unreachable!()
        }
        fn interrupt_catch(&self) -> Result<std::sync::Arc<std::sync::atomic::AtomicBool>> {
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

    /// The directory of a task a harness was called with, and the `SEEN` it was given.
    type Seen = Rc<RefCell<Vec<(PathBuf, Option<String>)>>>;

    /// A harness that hits a usage limit resetting at 13:00 once, then passes. It records what
    /// each call was given in its [`Seen`].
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
            unimplemented!()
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
        fn hook_shell_command_read(&self, _: &str) -> Option<crate::harness::ShellCommand> {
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
        fn hook_prompt_read(&self, _: &str) -> Option<crate::harness::Prompt> {
            unreachable!()
        }
        fn hook_finish_read(&self, _: &str) -> Option<crate::harness::Finish> {
            unreachable!()
        }
        fn hook_ending_write(&self, _: &crate::harness::Ending) -> String {
            unreachable!()
        }
        fn transcript_interrupted(&self, _: &str) -> bool {
            unreachable!()
        }
        fn task_run(&self, task: &Task) -> Result<Reply> {
            self.0.set(self.0.get() + 1);
            self.2
                .borrow_mut()
                .push((task.dir.clone(), task.env.get("SEEN").cloned()));
            let ev = task.events.as_ref().expect("a state's session has events");
            (ev.emit)(
                serde_json::json!({"unit": ev.unit, "session": "start", "state": ev.state, "n": ev.first}),
            );
            // What the run log holds while the session is still running.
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
            write: false,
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
            write: false,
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
        // Each transcript is kept under its own number.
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
            write: false,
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
        // The first call hits the usage limit and is made again once it resets.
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
