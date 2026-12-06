//! The harness of `ns unit run --supervised`: it starts no session itself. Each session a state
//! needs becomes an offer that a supervisor runs, and the run waits until the offer ends. What a
//! session saved is read by the harness the supervisor's sessions run in.

use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Local};

use super::{
    Decision, Events, Found, Harness, Hook, KeptModel, Kinds, Message, Reply, ShellCommand, Task,
    TimedOut, Tokens, Unclaimed, Usage, UsageLimit,
};
use crate::offers::{Offer, Offers, Status};
use crate::os::Os;
use crate::vcs::Vcs;

/// How often the run looks whether its offer ended.
const POLL: Duration = Duration::from_secs(1);

/// How long a supervisor's usage limit is taken to last when it did not say when it resets.
const USAGE_LIMIT_HOLD: chrono::TimeDelta = chrono::TimeDelta::hours(1);

pub struct Supervised {
    /// The harness the supervisor's sessions run in, for everything but running a session.
    inner: Box<dyn Harness>,
    offers: Offers,
    os: Box<dyn Os>,
    /// Puts back the workspace of a session that timed out after changing what it must not.
    vcs: Box<dyn Vcs>,
    /// The moment the night ends, when it was told one: an offer no one has claimed by then is
    /// removed.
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

    /// Waits until the offer `id` ends and returns its session's reply, with the transcript
    /// `ns session end` found. A session that failed is a reply that did not succeed, as one `ns`
    /// started that failed. A session claimed for longer than `task.timeout` is counted as timed
    /// out, as one `ns` started would be; one no one claims is waited for for ever, or until the night
    /// ends, when it is removed and is the `Unclaimed` error. The offer is
    /// removed once read, and also when the wait is stopped, but one that timed out is kept, so a
    /// late end is told why. Its session is said to start once the claim is seen, and to end
    /// however it ends.
    fn offer_wait(&self, id: &str, task: &Task, events: &Events) -> Result<Reply> {
        let n = events.first;
        let reply = |text: String, success, offer: Offer| Reply {
            text,
            success,
            session: Some(id.to_string()),
            transcript: offer.transcript.unwrap_or_default().into_bytes(),
            earlier: Vec::new(),
            model: KeptModel::Named(offer.ran_on),
        };
        let mut claimed_at = None;
        let mut started = false;
        let start = |started: &mut bool| {
            if !*started {
                events.session_start(n, task.model.as_deref());
                *started = true;
            }
        };
        let end = |since: Option<DateTime<Local>>, transcript: Option<&str>| {
            let now = self.os.time_now();
            let ran = (now - since.unwrap_or(now)).to_std().unwrap_or_default();
            let used = transcript
                .map(|t| self.inner.transcript_usage(t))
                .unwrap_or_default();
            events.session_end(n, ran, &kinds_of(used.tokens), used.model.as_deref());
        };
        loop {
            let offer = self
                .offers
                .get(id)?
                .with_context(|| format!("the offer {id} was removed before it ended"))?;
            if offer.status != Status::Open {
                start(&mut started);
            }
            match offer.status {
                Status::Open => {
                    claimed_at = None;
                    if self.until.is_some_and(|at| self.os.time_now() >= at) {
                        self.offers.remove(id)?;
                        return Err(Unclaimed {
                            offer: id.to_string(),
                        }
                        .into());
                    }
                }
                Status::Claimed => {
                    let now = self.os.time_now();
                    let since = *claimed_at.get_or_insert(now);
                    if (now - since).to_std().unwrap_or_default() >= task.timeout
                        && self
                            .offers
                            .time_out(id, |offer| offer.workspace_put_back(&*self.vcs))?
                    {
                        end(claimed_at, None);
                        return Err(TimedOut {
                            seconds: task.timeout.as_secs(),
                            transcript: Vec::new(),
                            earlier: Vec::new(),
                        }
                        .into());
                    }
                }
                Status::Ended => {
                    self.offers.remove(id)?;
                    end(claimed_at, offer.transcript.as_deref());
                    let text = offer.reply.clone().unwrap_or_default();
                    return Ok(reply(text, true, offer));
                }
                Status::Failed(ref why) => {
                    self.offers.remove(id)?;
                    end(claimed_at, offer.transcript.as_deref());
                    eprintln!("ns: the session {id} failed: {why}");
                    let said = offer.reply.clone().unwrap_or_default();
                    let text = format!("{}\n\nThe session failed: {why}.\n", said.trim_end());
                    return Ok(reply(text.trim_start().to_string(), false, offer));
                }
                Status::UsageLimit(resets) => {
                    self.offers.remove(id)?;
                    end(claimed_at, None);
                    let resets = resets.unwrap_or_else(|| self.os.time_now() + USAGE_LIMIT_HOLD);
                    return Err(UsageLimit {
                        resets: Some(resets),
                    }
                    .into());
                }
                Status::TimedOut => {
                    bail!("the offer {id} was counted as timed out by another run")
                }
            }
            if let Err(e) = self.os.sleep(POLL) {
                if let Err(r) = self.offers.remove(id) {
                    eprintln!("ns: cannot remove the offer {id}: {r:#}");
                }
                if started {
                    end(claimed_at, None);
                }
                return Err(e);
            }
        }
    }
}

/// Each kind of `tokens`, all `None` when they are not known.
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
    fn version_get(&self) -> Result<String> {
        self.inner.version_get()
    }

    fn skills_dir(&self) -> &'static str {
        self.inner.skills_dir()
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

    fn hook_shell_command_read(&self, input: &str) -> Option<ShellCommand> {
        self.inner.hook_shell_command_read(input)
    }

    fn hook_decision_write(&self, decision: &Decision) -> String {
        self.inner.hook_decision_write(decision)
    }

    /// Makes the offer `<unit>-<state>-<n>`, says so, and waits until it ends. A turn that resumes
    /// a session is offered as a new session with its prompt, and the reply names its offer as
    /// the session to resume. Its transcript is the one `ns session end` found, and empty when it
    /// found none.
    fn task_run(&self, task: &Task) -> Result<Reply> {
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
            write: task.write,
            keeps_workspace: !task.write || task.keeps_workspace,
            model: task.model.clone(),
            prompt: task.prompt.clone(),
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
        self.offer_wait(&id, task, events)
    }

    fn transcript_render(&self, transcript: &str) -> String {
        self.inner.transcript_render(transcript)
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
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use std::process::Command;
    use std::rc::Rc;

    use chrono::TimeZone;

    use super::*;
    use crate::harness::{usage_limit_wait, Needs};
    use crate::offers::Stop;
    use crate::os::Finished;

    /// What the fake supervisor does to the offers while the run sleeps, one step a sleep.
    type Step = Box<dyn Fn(&Offers)>;

    /// The clock and the sleeps of a run, and the supervisor acting while it sleeps.
    struct World {
        now: Cell<DateTime<Local>>,
        slept: RefCell<Vec<Duration>>,
        steps: RefCell<VecDeque<Step>>,
        offers: PathBuf,
    }

    /// An operating system whose clock moves only by what the run sleeps.
    #[derive(Clone)]
    struct Fake(Rc<World>);

    impl Os for Fake {
        fn script_commands(&self, _: &str) -> Vec<Vec<String>> {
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
            _: &mut dyn FnMut(crate::os::Streamed),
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
            self.0.now.set(self.0.now.get() + d);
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

    const ID: &str = "5-verify-1";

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
                .unwrap()
        })
    }

    fn stop(how: Stop) -> Step {
        Box::new(move |o| o.stop(ID, how, |_| Ok(false)).unwrap())
    }

    /// A supervised run of one verify session that may take `timeout`, with the supervisor taking
    /// `steps`, and what it offered and slept.
    struct Run {
        _tmp: tempfile::TempDir,
        harness: Supervised,
        os: Fake,
        until: Option<DateTime<Local>>,
        task: Task,
        offered: Rc<RefCell<Vec<String>>>,
        /// Every line the run printed but its offers.
        said: Rc<RefCell<Vec<serde_json::Value>>>,
    }

    fn run(timeout: Duration, steps: Vec<Step>) -> Run {
        run_until(timeout, steps, None)
    }

    /// As `run`, in a night that stops at `until`.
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
            write: false,
            model: None,
            timeout,
            resume: None,
            events: Some(Events {
                unit: "5".into(),
                state: "verify".into(),
                first: 1,
                heartbeat: Duration::ZERO,
                emit: Rc::new(move |event| match event["offer"].as_str() {
                    Some(offer) => seen.borrow_mut().push(offer.to_string()),
                    None => heard.borrow_mut().push(event),
                }),
            }),
            needs: Needs::Verdict,
            keeps_workspace: false,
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

        /// Runs the session as a state does, waiting out a usage limit.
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
            .unwrap()
        });
        let run = run(Duration::from_secs(60), vec![claim(), wait(), ended]);
        let reply = run.session().unwrap();
        assert_eq!(reply.transcript, transcript.as_bytes());
        assert_eq!(reply.model, KeptModel::Named(Some("m".into())));
        assert_eq!(
            *run.said.borrow(),
            [
                serde_json::json!({"unit": "5", "session": "start", "state": "verify", "n": 1, "model": null}),
                serde_json::json!({
                    "unit": "5", "session": "end", "state": "verify", "n": 1, "seconds": 2,
                    "model": "claude-sub",
                    "tokens": {"input": 1, "output": 2, "cache_read": 3, "cache_write": 4}
                }),
            ]
        );
    }

    #[test]
    fn a_session_ended_with_no_transcript_ends_with_no_tokens_and_no_model() {
        let run = run(Duration::from_secs(60), vec![claim(), end()]);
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
        // Seen claimed after the second sleep, and timed out three seconds later.
        assert_eq!(run.slept(), [SECOND; 5]);
        assert_eq!(
            run.harness.offers.get(ID).unwrap().unwrap().status,
            Status::TimedOut
        );
    }

    #[test]
    fn a_session_given_up_is_a_session_that_did_not_succeed() {
        let run = run(Duration::from_secs(60), vec![claim(), stop(Stop::GiveUp)]);
        let reply = run.session().unwrap();
        assert!(!reply.success);
        assert_eq!(
            reply.text,
            "The session failed: the supervisor gave up on it.\n"
        );
        assert_eq!(run.harness.offers.get(ID).unwrap(), None);
    }

    #[test]
    fn a_read_only_task_is_offered_as_one_that_keeps_the_workspace() {
        let kept = Rc::new(Cell::new(None));
        let seen = kept.clone();
        let look: Step =
            Box::new(move |o| seen.set(Some(o.get(ID).unwrap().unwrap().keeps_workspace)));
        let mut run = run(Duration::from_secs(60), vec![look, claim(), end()]);
        run.task.write = false;
        run.task.keeps_workspace = false;
        run.session().unwrap();
        assert_eq!(kept.get(), Some(true));
    }

    #[test]
    fn an_offer_timed_out_elsewhere_is_an_error() {
        let elsewhere: Step = Box::new(|o| {
            assert!(o.time_out(ID, |_| Ok(false)).unwrap());
        });
        let run = run(Duration::from_secs(60), vec![claim(), elsewhere]);
        let error = run.session().unwrap_err();
        assert_eq!(
            format!("{error}"),
            "the offer 5-verify-1 was counted as timed out by another run"
        );
    }

    /// Reports a usage limit that `resets`, and checks that the run waited `waited` and then
    /// offered the same session again, which ended.
    fn usage_limit_check(resets: Option<DateTime<Local>>, waited: Duration) {
        let steps = vec![
            claim(),
            stop(Stop::UsageLimit(resets)),
            wait(),
            claim(),
            end(),
        ];
        let run = run(Duration::from_secs(60), steps);
        let reply = run.session().unwrap();
        assert_eq!(reply.text, "VERDICT: PASS");
        assert_eq!(*run.offered.borrow(), [ID, ID]);
        assert_eq!(run.slept(), [SECOND, SECOND, waited, SECOND, SECOND]);
    }

    #[test]
    fn a_usage_limit_with_a_reset_is_waited_out_and_the_same_session_offered_again() {
        // The limit is reported at 10:00:02 and resets at 13:00.
        usage_limit_check(Some(at(13)), Duration::from_secs(3 * 3600 - 2));
    }

    #[test]
    fn a_usage_limit_with_no_reset_is_waited_out_for_an_hour() {
        usage_limit_check(None, Duration::from_secs(3600));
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
        let run = run_until(Duration::from_secs(60), steps, Some(at(14)));
        assert_eq!(run.session().unwrap().text, "VERDICT: PASS");
        assert_eq!(*run.offered.borrow(), [ID, ID]);
    }

    #[test]
    fn a_usage_limit_that_resets_after_the_night_ends_is_the_error_and_is_not_waited_for() {
        let steps = vec![claim(), stop(Stop::UsageLimit(Some(at(13))))];
        let run = run_until(Duration::from_secs(60), steps, Some(at(11)));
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
        let run = run_until(Duration::from_secs(60), steps, Some(until));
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
        let run = run_until(Duration::from_secs(60), steps, Some(until));
        assert_eq!(run.session().unwrap().text, "VERDICT: PASS");
        assert_eq!(run.slept(), [SECOND; 5]);
    }
}
