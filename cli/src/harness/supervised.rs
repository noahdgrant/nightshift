use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{DateTime, Local};

use super::{
    Decision, Ending, Events, Finish, Found, Harness, Hook, KeptModel, Kinds, Link, Message,
    Prompt, Reply, SavedSession, ShellCommand, Start, Task, TimedOut, Tokens, ToolMerge, Unclaimed,
    Usage, UsageLimit, Writes,
};
use crate::forge::Posted;
use crate::offers::{Offer, Offers, Status};
use crate::os::Os;
use crate::vcs::Vcs;

const POLL: Duration = Duration::from_secs(1);

const USAGE_LIMIT_HOLD: chrono::TimeDelta = chrono::TimeDelta::hours(1);

pub struct Supervised {
    /// What the supervisor's sessions run in, for everything but running a session.
    inner: Box<dyn Harness>,
    offers: Offers,
    os: Box<dyn Os>,
    vcs: Box<dyn Vcs>,
    until: Option<DateTime<Local>>,
}

impl Supervised {
    pub fn new(
        inner: Box<dyn Harness>,
        offers: Offers,
        os: Box<dyn Os>,
        vcs: Box<dyn Vcs>,
        until: Option<DateTime<Local>>,
    ) -> Supervised {
        Supervised {
            inner,
            offers,
            os,
            vcs,
            until,
        }
    }

    fn offer_wait(&self, id: &str, task: &Task, events: &Events) -> Result<Reply> {
        let mut waiting = Waiting::new(id);
        loop {
            if let Some(result) = self.offer_step(&mut waiting, task, events) {
                return result;
            }
            if let Err(e) = self.os.sleep(POLL) {
                self.offer_abandon(&waiting, events);
                return Err(e);
            }
        }
    }

    /// `None` while the offer is open or claimed. One that timed out is kept, so that a late end is
    /// told why; any other is removed once read.
    fn offer_step(
        &self,
        waiting: &mut Waiting,
        task: &Task,
        events: &Events,
    ) -> Option<Result<Reply>> {
        let id = waiting.id.as_str();
        let n = events.first;
        let reply = |text: String, success, offer: Offer| Reply {
            text,
            success,
            session: Some(id.to_string()),
            transcript: offer.transcript.unwrap_or_default().into_bytes(),
            earlier: Vec::new(),
            model: KeptModel::Named(offer.ran_on),
        };
        let end = |since: Option<DateTime<Local>>, transcript: Option<&str>| {
            let now = self.os.time_now();
            let ran = now
                .signed_duration_since(since.unwrap_or(now))
                .to_std()
                .unwrap_or_default();
            let used = transcript
                .map(|t| self.inner.transcript_usage(t))
                .unwrap_or_default();
            events.session_end(n, ran, &kinds_of(used.tokens), used.model.as_deref());
        };
        let offer = match self.offers.get(id) {
            Ok(Some(offer)) => offer,
            Ok(None) => {
                return Some(Err(anyhow::anyhow!(
                    "the offer {id} was removed before it ended"
                )))
            }
            Err(e) => return Some(Err(e)),
        };
        if offer.status != Status::Open && !waiting.started {
            events.session_start(n, task.runs_on());
            waiting.started = true;
        }
        let claimed_at = &mut waiting.claimed_at;
        match offer.status {
            Status::Open => {
                *claimed_at = None;
                if self.until.is_some_and(|at| self.os.time_now() >= at) {
                    if let Err(e) = self.offers.remove(id) {
                        return Some(Err(e));
                    }
                    return Some(Err(Unclaimed {
                        offer: id.to_string(),
                    }
                    .into()));
                }
                None
            }
            Status::Claimed => {
                let now = self.os.time_now();
                let since = *claimed_at.get_or_insert(now);
                if now
                    .signed_duration_since(since)
                    .to_std()
                    .unwrap_or_default()
                    < task.timeout
                {
                    return None;
                }
                match self
                    .offers
                    .time_out(id, |offer| offer.workspace_put_back(&*self.vcs))
                {
                    Ok(true) => {
                        end(*claimed_at, None);
                        Some(Err(TimedOut {
                            seconds: task.timeout.as_secs(),
                            transcript: Vec::new(),
                            earlier: Vec::new(),
                        }
                        .into()))
                    }
                    Ok(false) => None,
                    Err(e) => Some(Err(e)),
                }
            }
            Status::Ended => {
                if let Err(e) = self.offers.remove(id) {
                    return Some(Err(e));
                }
                end(*claimed_at, offer.transcript.as_deref());
                let text = offer.reply.clone().unwrap_or_default();
                Some(Ok(reply(text, true, offer)))
            }
            Status::Failed(ref why) => {
                if let Err(e) = self.offers.remove(id) {
                    return Some(Err(e));
                }
                end(*claimed_at, offer.transcript.as_deref());
                eprintln!("ns: the session {id} failed: {why}");
                let said = offer.reply.clone().unwrap_or_default();
                let text = format!("{}\n\nThe session failed: {why}.\n", said.trim_end());
                Some(Ok(reply(text.trim_start().to_string(), false, offer)))
            }
            Status::UsageLimit(resets) => {
                if let Err(e) = self.offers.remove(id) {
                    return Some(Err(e));
                }
                end(*claimed_at, None);
                let resets =
                    resets.or_else(|| self.os.time_now().checked_add_signed(USAGE_LIMIT_HOLD));
                Some(Err(UsageLimit { resets }.into()))
            }
            Status::TimedOut => Some(Err(anyhow::anyhow!(
                "the offer {id} was counted as timed out by another run"
            ))),
        }
    }

    fn offer_abandon(&self, waiting: &Waiting, events: &Events) {
        let id = &waiting.id;
        if let Err(r) = self.offers.remove(id) {
            eprintln!("ns: cannot remove the offer {id}: {r:#}");
        }
        if waiting.started {
            let now = self.os.time_now();
            let ran = now
                .signed_duration_since(waiting.claimed_at.unwrap_or(now))
                .to_std()
                .unwrap_or_default();
            events.session_end(events.first, ran, &Kinds::default(), None);
        }
    }

    /// A turn that resumes a session is offered as a new session with its prompt.
    fn offer_make<'a>(&self, task: &'a Task) -> Result<(String, &'a Events)> {
        let events = task
            .events
            .as_ref()
            .context("a supervised session runs only for a state of a unit")?;
        let unit: u64 = events
            .unit
            .parse()
            .with_context(|| format!("{:?} is not the number of a unit", events.unit))?;
        let id = Offer::id_of(unit, &events.state, events.first);
        self.offers.make(&Offer {
            id: id.clone(),
            unit,
            state: events.state.clone(),
            workspace: task.dir.clone(),
            write: task.writes != Writes::Nothing,
            keeps_workspace: task.writes != Writes::Workspace || task.keeps_workspace,
            model: task.model.clone(),
            effort: task.effort.clone(),
            prompt: task.prompt.clone(),
            env: task.env.clone(),
            status: Status::Open,
            reply: None,
            ran_on: None,
            needs: task.needs,
            turned_down: 0,
            held: None,
            token: None,
            claimed_at: None,
            transcript: None,
        })?;
        (events.emit)(serde_json::json!({
            "unit": events.unit, "offer": id, "state": events.state
        }));
        Ok((id, events))
    }
}

struct Waiting {
    id: String,
    claimed_at: Option<DateTime<Local>>,
    started: bool,
}

impl Waiting {
    fn new(id: &str) -> Waiting {
        Waiting {
            id: id.to_string(),
            claimed_at: None,
            started: false,
        }
    }
}

fn kinds_of(tokens: Option<Tokens>) -> Kinds {
    match tokens {
        Some(t) => Kinds {
            input: Some(t.input),
            output: Some(t.output),
            cache_read: Some(t.cache_read),
            cache_write: Some(t.cache_write),
        },
        None => Kinds::default(),
    }
}

impl Harness for Supervised {
    fn effort_check(&self, effort: &str, model: Option<&str>) -> Result<()> {
        self.inner.effort_check(effort, model)
    }

    fn containment_get(&self) -> String {
        self.inner.containment_get()
    }

    fn session_probe(&self, root: &Path) -> Result<Start> {
        self.inner.session_probe(root)
    }

    fn version_get(&self) -> Result<String> {
        self.inner.version_get()
    }

    fn skills_dir(&self) -> &'static str {
        self.inner.skills_dir()
    }

    fn user_skills_dir(&self) -> Result<PathBuf> {
        self.inner.user_skills_dir()
    }

    fn skill_prompt(&self, skill: &str, request: &str) -> String {
        self.inner.skill_prompt(skill, request)
    }

    fn skill_refusal(&self, text: &str) -> Option<String> {
        self.inner.skill_refusal(text)
    }

    fn skill_started(&self, raw: &str, skill: &str) -> Option<bool> {
        self.inner.skill_started(raw, skill)
    }

    fn instructions_read(&self, root: &Path, file: &Path) -> bool {
        self.inner.instructions_read(root, file)
    }

    fn instructions_link(&self, root: &Path, file: &Path) -> Result<Link> {
        self.inner.instructions_link(root, file)
    }

    fn repository_files(&self) -> Vec<&'static str> {
        self.inner.repository_files()
    }

    fn session_start_hook_install(&self, root: &Path, command: &str) -> Result<bool> {
        self.inner.session_start_hook_install(root, command)
    }

    fn session_start_hook_replace(&self, root: &Path, old: &str, new: &str) -> Result<bool> {
        self.inner.session_start_hook_replace(root, old, new)
    }

    fn hooks_set(&self, root: &Path, hooks: &[Hook], owned: &str) -> Result<bool> {
        self.inner.hooks_set(root, hooks, owned)
    }

    fn hooks_current(&self, root: &Path, hooks: &[Hook], owned: &str) -> Result<bool> {
        self.inner.hooks_current(root, hooks, owned)
    }

    fn hook_shell_command_read(&self, input: &str) -> Result<Option<ShellCommand>> {
        self.inner.hook_shell_command_read(input)
    }

    fn hook_post_read(&self, input: &str) -> Option<Posted> {
        self.inner.hook_post_read(input)
    }

    fn hook_merge_read(&self, input: &str) -> Option<ToolMerge> {
        self.inner.hook_merge_read(input)
    }

    fn hook_session_read(&self, input: &str) -> Option<SavedSession> {
        self.inner.hook_session_read(input)
    }

    fn transcript_skill_loaded(&self, raw: &str, skill: &str) -> Option<bool> {
        self.inner.transcript_skill_loaded(raw, skill)
    }

    fn hook_decision_write(&self, decision: &Decision) -> String {
        self.inner.hook_decision_write(decision)
    }

    fn hook_prompt_read(&self, input: &str) -> Result<Option<Prompt>> {
        self.inner.hook_prompt_read(input)
    }

    fn hook_finish_read(&self, input: &str) -> Result<Option<Finish>> {
        self.inner.hook_finish_read(input)
    }

    fn hook_ending_write(&self, ending: &Ending) -> String {
        self.inner.hook_ending_write(ending)
    }

    fn hook_tool_texts_read(&self, input: &str) -> Vec<String> {
        self.inner.hook_tool_texts_read(input)
    }

    fn hook_prompt_note_write(&self, text: &str) -> String {
        self.inner.hook_prompt_note_write(text)
    }

    fn transcript_interrupted(&self, transcript: &str) -> bool {
        self.inner.transcript_interrupted(transcript)
    }

    fn task_run(&self, task: &Task) -> Result<Reply> {
        let (id, events) = self.offer_make(task)?;
        self.offer_wait(&id, task, events)
    }

    fn runs_side_by_side(&self) -> bool {
        true
    }

    fn sessions_offered(&self) -> bool {
        true
    }

    /// Makes every offer before it waits on any, so a supervisor can run them at once.
    fn tasks_run(&self, tasks: &[Task]) -> Vec<Result<Reply>> {
        let mut results: Vec<Option<Result<Reply>>> = Vec::new();
        let mut waits: Vec<Option<Waiting>> = Vec::new();
        for task in tasks {
            let (waiting, result) = match self.offer_make(task) {
                Ok((id, _)) => (Some(Waiting::new(&id)), None),
                Err(e) => (None, Some(Err(e))),
            };
            waits.push(waiting);
            results.push(result);
        }
        while results.iter().any(Option::is_none) {
            for ((task, waiting), result) in tasks.iter().zip(&mut waits).zip(&mut results) {
                let (Some(waiting), Some(events)) = (waiting.as_mut(), task.events.as_ref()) else {
                    continue;
                };
                if result.is_none() {
                    *result = self.offer_step(waiting, task, events);
                }
            }
            if results.iter().all(Option::is_some) {
                break;
            }
            if let Err(e) = self.os.sleep(POLL) {
                let mut error = Some(e);
                for ((task, waiting), result) in tasks.iter().zip(&waits).zip(&mut results) {
                    if result.is_some() {
                        continue;
                    }
                    if let (Some(waiting), Some(events)) = (waiting, task.events.as_ref()) {
                        self.offer_abandon(waiting, events);
                    }
                    *result = Some(Err(error.take().unwrap_or_else(|| {
                        anyhow::anyhow!("the wait for the offer was stopped")
                    })));
                }
            }
        }
        results
            .into_iter()
            .map(|r| r.unwrap_or_else(|| Err(anyhow::anyhow!("the offer has no result"))))
            .collect()
    }

    fn transcript_render(&self, transcript: &str) -> String {
        self.inner.transcript_render(transcript)
    }

    fn transcript_said_list(&self, transcript: &str) -> Vec<String> {
        self.inner.transcript_said_list(transcript)
    }

    fn transcript_messages(&self, transcript: &str) -> Vec<Message> {
        self.inner.transcript_messages(transcript)
    }

    fn transcript_usage(&self, transcript: &str) -> Usage {
        self.inner.transcript_usage(transcript)
    }

    fn transcript_find(&self, token: &str, since: std::time::SystemTime) -> Result<Found> {
        self.inner.transcript_find(token, since)
    }

    fn session_interact(&self, dir: &Path, prompt: &str) -> Result<bool> {
        self.inner.session_interact(dir, prompt)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use std::process::Command;
    use std::rc::Rc;

    use chrono::TimeZone;

    use super::*;
    use crate::harness::{usage_limit_wait, Needs};
    use crate::offers::Stop;
    use crate::os::Finished;

    type Step = Box<dyn Fn(&Offers)>;

    struct World {
        now: Cell<DateTime<Local>>,
        slept: RefCell<Vec<Duration>>,
        steps: RefCell<VecDeque<Step>>,
        offers: PathBuf,
    }

    #[derive(Clone)]
    struct Fake(Rc<World>);

    impl Os for Fake {
        fn script_commands(&self, _: &str) -> Vec<Vec<String>> {
            unreachable!()
        }
        fn disk_free(&self, _: &Path) -> Result<u64> {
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
            self.0.now.get()
        }
        fn sleep(&self, d: Duration) -> Result<()> {
            self.0.slept.borrow_mut().push(d);
            let slept = chrono::Duration::from_std(d).unwrap();
            let now = self.0.now.get().checked_add_signed(slept);
            self.0.now.set(now.unwrap());
            let step = self.0.steps.borrow_mut().pop_front();
            if let Some(step) = step {
                step(&Offers::at(self.0.offers.clone()));
            }
            Ok(())
        }
        fn runner_install(&self, _: &crate::os::Runner) -> Result<crate::os::Installed> {
            unreachable!()
        }
        fn runner_remove(&self, _: &Path) -> Result<bool> {
            unreachable!()
        }
        fn runner_check(&self, _: &crate::os::Runner) -> Result<crate::os::RunnerState> {
            unreachable!()
        }
    }

    fn at(hour: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 3, 10, hour, 0, 0).unwrap()
    }

    const ID: &str = "5-review-1";

    fn wait() -> Step {
        Box::new(|_| {})
    }

    fn claim() -> Step {
        Box::new(|o| {
            o.claim(ID, |_| Ok(None)).unwrap();
        })
    }

    fn end() -> Step {
        Box::new(|o| {
            o.end(ID, "VERDICT: PASS", None, Some("m"), |_| Ok(false))
                .unwrap();
        })
    }

    fn stop(how: Stop) -> Step {
        Box::new(move |o| o.stop(ID, how, |_| Ok(false)).unwrap())
    }

    struct Run {
        _tmp: tempfile::TempDir,
        harness: Supervised,
        os: Fake,
        until: Option<DateTime<Local>>,
        task: Task,
        offered: Rc<RefCell<Vec<String>>>,
        said: Rc<RefCell<Vec<serde_json::Value>>>,
    }

    fn run(timeout: Duration, steps: Vec<Step>) -> Run {
        run_until(timeout, steps, None)
    }

    fn run_until(timeout: Duration, steps: Vec<Step>, until: Option<DateTime<Local>>) -> Run {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("sessions");
        std::fs::create_dir_all(&dir).unwrap();
        let os = Fake(Rc::new(World {
            now: Cell::new(at(10)),
            slept: RefCell::new(Vec::new()),
            steps: RefCell::new(steps.into()),
            offers: dir.clone(),
        }));
        let offered = Rc::new(RefCell::new(Vec::new()));
        let said = Rc::new(RefCell::new(Vec::new()));
        let seen = offered.clone();
        let heard = said.clone();
        let task = Task {
            dir: tmp.path().to_path_buf(),
            prompt: "Check it.".into(),
            writes: Writes::Nothing,
            model: None,
            effort: None,
            timeout,
            resume: None,
            events: Some(Events {
                unit: "5".into(),
                state: "review".into(),
                first: 1,
                heartbeat: Duration::ZERO,
                emit: Rc::new(move |event| match event["offer"].as_str() {
                    Some(offer) => seen.borrow_mut().push(offer.to_string()),
                    None => heard.borrow_mut().push(event),
                }),
            }),
            needs: Needs::Verdict,
            keeps_workspace: false,
            env: BTreeMap::new(),
        };
        Run {
            harness: Supervised::new(
                super::super::get(),
                Offers::at(dir),
                Box::new(os.clone()),
                crate::vcs::get(),
                until,
            ),
            os,
            until,
            task,
            offered,
            said,
            _tmp: tmp,
        }
    }

    impl Run {
        fn slept(&self) -> Vec<Duration> {
            self.os.0.slept.borrow().clone()
        }

        fn session(&self) -> Result<Reply> {
            usage_limit_wait(
                self.until,
                &|| self.os.time_now(),
                &|d| self.os.sleep(d),
                || self.harness.task_run(&self.task),
            )
        }
    }

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn an_offer_no_one_claims_outlasts_the_timeout() {
        let mut steps: Vec<Step> = (0..5).map(|_| wait()).collect();
        steps.extend([claim(), end()]);
        let run = run(Duration::from_secs(2), steps);
        let reply = run.session().unwrap();
        assert_eq!(reply.text, "VERDICT: PASS");
        assert_eq!(reply.session.as_deref(), Some(ID));
        assert_eq!(run.slept(), [SECOND; 7]);
    }

    #[test]
    fn a_session_ended_with_a_transcript_says_its_start_and_its_end_with_what_it_records() {
        let transcript = r#"{"type":"assistant","message":{"id":"a","model":"claude-sub","usage":{"input_tokens":1,"output_tokens":2,"cache_read_input_tokens":3,"cache_creation_input_tokens":4},"content":[]}}"#;
        let ended: Step = Box::new(move |o| {
            o.end(ID, "VERDICT: PASS", Some(transcript), Some("m"), |_| {
                Ok(false)
            })
            .unwrap();
        });
        let run = run(Duration::from_mins(1), vec![claim(), wait(), ended]);
        let reply = run.session().unwrap();
        assert_eq!(reply.transcript, transcript.as_bytes());
        assert_eq!(reply.model, KeptModel::Named(Some("m".into())));
        assert_eq!(
            *run.said.borrow(),
            [
                serde_json::json!({"unit": "5", "session": "start", "state": "review", "n": 1, "model": null, "effort": null}),
                serde_json::json!({
                    "unit": "5", "session": "end", "state": "review", "n": 1, "seconds": 2,
                    "model": "claude-sub",
                    "tokens": {"input": 1, "output": 2, "cache_read": 3, "cache_write": 4}
                }),
            ]
        );
    }

    #[test]
    fn a_session_ended_with_no_transcript_ends_with_no_tokens_and_no_model() {
        let run = run(Duration::from_mins(1), vec![claim(), end()]);
        let reply = run.session().unwrap();
        assert!(reply.transcript.is_empty());
        let said = run.said.borrow();
        assert_eq!(said.len(), 2);
        assert_eq!(said[1]["model"], serde_json::Value::Null);
        assert_eq!(
            said[1]["tokens"],
            serde_json::json!({"input": null, "output": null, "cache_read": null, "cache_write": null})
        );
    }

    #[test]
    fn a_claimed_offer_that_does_not_end_in_time_is_a_timed_out_session_and_is_kept() {
        let run = run(Duration::from_secs(3), vec![wait(), claim()]);
        let error = run.session().unwrap_err();
        assert_eq!(error.downcast_ref::<TimedOut>().unwrap().seconds, 3);
        assert_eq!(run.slept(), [SECOND; 5]);
        assert_eq!(
            run.harness.offers.get(ID).unwrap().unwrap().status,
            Status::TimedOut
        );
    }

    #[test]
    fn a_session_given_up_is_a_session_that_did_not_succeed() {
        let run = run(Duration::from_mins(1), vec![claim(), stop(Stop::GiveUp)]);
        let reply = run.session().unwrap();
        assert!(!reply.success);
        assert_eq!(
            reply.text,
            "The session failed: the supervisor gave up on it.\n"
        );
        assert_eq!(run.harness.offers.get(ID).unwrap(), None);
    }

    #[test]
    fn a_task_that_does_not_write_in_the_workspace_is_offered_as_one_that_keeps_it() {
        for (writes, expected) in [
            (Writes::Nothing, (false, true)),
            (Writes::Copy, (true, true)),
            (Writes::Workspace, (true, false)),
        ] {
            let offered = Rc::new(Cell::new(None));
            let seen = offered.clone();
            let look: Step = Box::new(move |o| {
                let offer = o.get(ID).unwrap().unwrap();
                seen.set(Some((offer.write, offer.keeps_workspace)));
            });
            let mut run = run(Duration::from_mins(1), vec![look, claim(), end()]);
            run.task.writes = writes;
            run.task.keeps_workspace = false;
            run.session().unwrap();
            assert_eq!(offered.get(), Some(expected), "{writes:?}");
        }
    }

    #[test]
    fn an_offer_carries_the_variables_of_its_task() {
        let env = Rc::new(RefCell::new(None));
        let seen = env.clone();
        let look: Step =
            Box::new(move |o| *seen.borrow_mut() = Some(o.get(ID).unwrap().unwrap().env));
        let mut run = run(Duration::from_mins(1), vec![look, claim(), end()]);
        run.task.env = [("SCCACHE_BASEDIRS".to_string(), "/w/5".to_string())].into();
        run.session().unwrap();
        assert_eq!(
            *env.borrow(),
            Some([("SCCACHE_BASEDIRS".to_string(), "/w/5".to_string())].into())
        );
    }

    #[test]
    fn an_offer_timed_out_elsewhere_is_an_error() {
        let elsewhere: Step = Box::new(|o| {
            assert!(o.time_out(ID, |_| Ok(false)).unwrap());
        });
        let run = run(Duration::from_mins(1), vec![claim(), elsewhere]);
        let error = run.session().unwrap_err();
        assert_eq!(
            format!("{error}"),
            "the offer 5-review-1 was counted as timed out by another run"
        );
    }

    fn usage_limit_check(resets: Option<DateTime<Local>>, waited: Duration) {
        let steps = vec![
            claim(),
            stop(Stop::UsageLimit(resets)),
            wait(),
            claim(),
            end(),
        ];
        let run = run(Duration::from_mins(1), steps);
        let reply = run.session().unwrap();
        assert_eq!(reply.text, "VERDICT: PASS");
        assert_eq!(*run.offered.borrow(), [ID, ID]);
        assert_eq!(run.slept(), [SECOND, SECOND, waited, SECOND, SECOND]);
    }

    #[test]
    fn a_usage_limit_with_a_reset_is_waited_out_and_the_same_session_offered_again() {
        usage_limit_check(Some(at(13)), Duration::from_secs(3 * 3600 - 2));
    }

    #[test]
    fn a_usage_limit_with_no_reset_is_waited_out_for_an_hour() {
        usage_limit_check(None, Duration::from_hours(1));
    }

    #[test]
    fn a_usage_limit_that_resets_before_the_night_ends_is_waited_out() {
        let steps = vec![
            claim(),
            stop(Stop::UsageLimit(Some(at(13)))),
            wait(),
            claim(),
            end(),
        ];
        let run = run_until(Duration::from_mins(1), steps, Some(at(14)));
        assert_eq!(run.session().unwrap().text, "VERDICT: PASS");
        assert_eq!(*run.offered.borrow(), [ID, ID]);
    }

    #[test]
    fn a_usage_limit_that_resets_after_the_night_ends_is_the_error_and_is_not_waited_for() {
        let steps = vec![claim(), stop(Stop::UsageLimit(Some(at(13))))];
        let run = run_until(Duration::from_mins(1), steps, Some(at(11)));
        let error = run.session().unwrap_err();
        assert_eq!(
            crate::harness::usage_limit_of(&error).unwrap().resets,
            Some(at(13))
        );
        assert_eq!(*run.offered.borrow(), [ID]);
        assert_eq!(run.slept(), [SECOND; 2]);
        assert_eq!(run.harness.offers.get(ID).unwrap(), None);
    }

    #[test]
    fn an_offer_no_one_claims_by_the_end_of_the_night_is_removed_and_named() {
        let until = at(10) + chrono::TimeDelta::seconds(3);
        let steps: Vec<Step> = (0..10).map(|_| wait()).collect();
        let run = run_until(Duration::from_mins(1), steps, Some(until));
        let error = run.session().unwrap_err();
        assert_eq!(error.downcast_ref::<Unclaimed>().unwrap().offer, ID);
        assert_eq!(run.slept(), [SECOND; 3]);
        assert_eq!(run.harness.offers.get(ID).unwrap(), None);
        assert!(run.said.borrow().is_empty());
    }

    #[test]
    fn an_offer_claimed_by_the_end_of_the_night_runs_on() {
        let until = at(10) + chrono::TimeDelta::seconds(2);
        let steps = vec![claim(), wait(), wait(), wait(), end()];
        let run = run_until(Duration::from_mins(1), steps, Some(until));
        assert_eq!(run.session().unwrap().text, "VERDICT: PASS");
        assert_eq!(run.slept(), [SECOND; 5]);
    }

    #[test]
    fn a_batch_is_offered_whole_and_each_result_is_its_own_whatever_order_they_end_in() {
        let step = |ends: &'static [(&'static str, Option<Stop>)]| -> Step {
            Box::new(move |o| {
                for (id, stop) in ends {
                    o.claim(id, |_| Ok(None)).unwrap();
                    match stop {
                        Some(how) => o.stop(id, *how, |_| Ok(false)).unwrap(),
                        None => o
                            .end(
                                id,
                                &format!("reply of {id}\nVERDICT: PASS"),
                                None,
                                None,
                                |_| Ok(false),
                            )
                            .unwrap(),
                    }
                }
            })
        };
        let run = run(
            Duration::from_mins(1),
            vec![
                step(&[("5-review-3", None)]),
                step(&[("5-review-2", Some(Stop::GiveUp))]),
                step(&[("5-review-1", None)]),
            ],
        );
        let tasks: Vec<Task> = (1..=3)
            .map(|n| {
                let mut task = run.task.clone();
                task.events.as_mut().unwrap().first = n;
                task
            })
            .collect();
        let results = run.harness.tasks_run(&tasks);
        assert_eq!(
            *run.offered.borrow(),
            ["5-review-1", "5-review-2", "5-review-3"]
        );
        let texts: Vec<_> = results
            .iter()
            .map(|r| {
                let reply = r.as_ref().unwrap();
                (reply.text.trim().to_string(), reply.success)
            })
            .collect();
        assert_eq!(
            texts,
            [
                ("reply of 5-review-1\nVERDICT: PASS".to_string(), true),
                (
                    "The session failed: the supervisor gave up on it.".to_string(),
                    false
                ),
                ("reply of 5-review-3\nVERDICT: PASS".to_string(), true),
            ]
        );
    }

    #[test]
    fn a_usage_limit_on_one_offer_of_a_batch_offers_only_that_one_again_after_the_reset() {
        let none_open: Step = Box::new(|o| {
            assert!(o.list().unwrap().is_empty());
        });
        let limit_one: Step = Box::new(|o| {
            for id in ["5-review-1", "5-review-2", "5-review-3"] {
                o.claim(id, |_| Ok(None)).unwrap();
            }
            for id in ["5-review-1", "5-review-3"] {
                o.end(id, "VERDICT: PASS", None, None, |_| Ok(false))
                    .unwrap();
            }
            o.stop("5-review-2", Stop::UsageLimit(Some(at(13))), |_| Ok(false))
                .unwrap();
        });
        let again: Step = Box::new(|o| {
            o.claim("5-review-2", |_| Ok(None)).unwrap();
            o.end("5-review-2", "VERDICT: PASS", None, None, |_| Ok(false))
                .unwrap();
        });
        let run = run(Duration::from_mins(1), vec![limit_one, none_open, again]);
        let dir = run.task.dir.clone();
        let out = Command::new("git")
            .args(["init", "-q"])
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(out.status.success());
        let ctx = crate::states::Context {
            harness: Box::new(Supervised::new(
                super::super::get(),
                Offers::at(dir.join("sessions")),
                Box::new(run.os.clone()),
                crate::vcs::get(),
                None,
            )),
            os: Box::new(run.os.clone()),
            ..crate::states::Context::new(crate::vcs::get(), dir, 5)
        };
        let tasks = vec![run.task.clone(); 3];
        let results =
            crate::states::sessions_run(&ctx, crate::state::State::Review, &tasks).unwrap();
        assert!(results
            .iter()
            .all(|r| r.as_ref().is_ok_and(|r| r.text == "VERDICT: PASS")));
        let log = crate::runlog::RunLog::open(ctx.vcs.as_ref(), &ctx.from).unwrap();
        let offered: Vec<_> = log
            .events()
            .unwrap()
            .iter()
            .filter_map(|e| e["offer"].as_str().map(str::to_string))
            .collect();
        assert_eq!(
            offered,
            ["5-review-1", "5-review-2", "5-review-3", "5-review-2"]
        );
        assert_eq!(
            run.slept(),
            [SECOND, Duration::from_secs(3 * 3600 - 1), SECOND]
        );
    }
}
