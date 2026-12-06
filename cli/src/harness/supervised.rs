//! The harness of `ns unit run --supervised`: it starts no session itself. Each session a state
//! needs becomes an offer that a supervisor runs, and the run waits until the offer ends. What a
//! session saved is read by the harness the supervisor's sessions run in.

use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};

use super::{
    Decision, Harness, Hook, KeptModel, Message, Reply, ShellCommand, Task, TimedOut, Usage,
    UsageLimit,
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
}

impl Supervised {
    pub fn new(
        inner: Box<dyn Harness>,
        offers: Offers,
        os: Box<dyn Os>,
        vcs: Box<dyn Vcs>,
    ) -> Supervised {
        Supervised {
            inner,
            offers,
            os,
            vcs,
        }
    }

    /// Waits until the offer `id` ends and returns its session's reply. A session that failed is
    /// a reply that did not succeed, as one `ns` started that failed. A session claimed for longer
    /// than `timeout` is counted as timed out, as one `ns` started would be; one no one claims is
    /// waited for for ever. The offer is removed once read, and also when the wait is stopped, but
    /// one that timed out is kept, so a late end is told why.
    fn offer_wait(&self, id: &str, timeout: Duration) -> Result<Reply> {
        let reply = |text: String, success, ran_on| Reply {
            text,
            success,
            session: Some(id.to_string()),
            transcript: Vec::new(),
            earlier: Vec::new(),
            model: KeptModel::Named(ran_on),
        };
        let mut claimed_at = None;
        loop {
            let offer = self
                .offers
                .get(id)?
                .with_context(|| format!("the offer {id} was removed before it ended"))?;
            match offer.status {
                Status::Open => claimed_at = None,
                Status::Claimed => {
                    let now = self.os.time_now();
                    let since = *claimed_at.get_or_insert(now);
                    if (now - since).to_std().unwrap_or_default() >= timeout
                        && self
                            .offers
                            .time_out(id, |offer| offer.workspace_put_back(&*self.vcs))?
                    {
                        return Err(TimedOut {
                            seconds: timeout.as_secs(),
                            transcript: Vec::new(),
                            earlier: Vec::new(),
                        }
                        .into());
                    }
                }
                Status::Ended => {
                    self.offers.remove(id)?;
                    return Ok(reply(offer.reply.unwrap_or_default(), true, offer.ran_on));
                }
                Status::Failed(why) => {
                    self.offers.remove(id)?;
                    eprintln!("ns: the session {id} failed: {why}");
                    let said = offer.reply.unwrap_or_default();
                    let text = format!("{}\n\nThe session failed: {why}.\n", said.trim_end());
                    return Ok(reply(text.trim_start().to_string(), false, offer.ran_on));
                }
                Status::UsageLimit(resets) => {
                    self.offers.remove(id)?;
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
                return Err(e);
            }
        }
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
    /// the session to resume. Its transcript is not kept yet: what is kept is empty.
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
        })?;
        (events.emit)(serde_json::json!({
            "unit": events.unit, "offer": id, "state": events.state
        }));
        self.offer_wait(&id, task.timeout)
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

    use chrono::{DateTime, Local, TimeZone};

    use super::*;
    use crate::harness::{usage_limit_wait, Events, Needs};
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
            o.end(ID, "VERDICT: PASS", Some("m"), |_| Ok(false))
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
        task: Task,
        offered: Rc<RefCell<Vec<String>>>,
    }

    fn run(timeout: Duration, steps: Vec<Step>) -> Run {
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
        let seen = offered.clone();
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
                emit: Rc::new(move |event| {
                    seen.borrow_mut()
                        .push(event["offer"].as_str().unwrap().to_string())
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
            ),
            os,
            task,
            offered,
            _tmp: tmp,
        }
    }

    impl Run {
        fn slept(&self) -> Vec<Duration> {
            self.os.0.slept.borrow().clone()
        }

        /// Runs the session as a state does, waiting out a usage limit.
        fn session(&self) -> Result<Reply> {
            usage_limit_wait(None, &|| self.os.time_now(), &|d| self.os.sleep(d), || {
                self.harness.task_run(&self.task)
            })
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
}
