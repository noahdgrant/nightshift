//! The harness of `ns unit run --supervised`: it starts no session itself. Each session a state
//! needs becomes an offer that a supervisor runs, and the run waits until the offer ends. What a
//! session saved is read by the harness the supervisor's sessions run in.

use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};

use super::{Decision, Harness, Hook, KeptModel, Message, Reply, ShellCommand, Task, Usage};
use crate::offers::{Offer, Offers, Status};
use crate::os::Os;

/// How often the run looks whether its offer ended.
const POLL: Duration = Duration::from_secs(1);

pub struct Supervised {
    /// The harness the supervisor's sessions run in, for everything but running a session.
    inner: Box<dyn Harness>,
    offers: Offers,
    os: Box<dyn Os>,
}

impl Supervised {
    pub fn new(inner: Box<dyn Harness>, offers: Offers, os: Box<dyn Os>) -> Supervised {
        Supervised { inner, offers, os }
    }

    /// Waits until the offer `id` ends and returns its reply and the model it ran on. The offer is
    /// removed once read, and also when the wait is stopped.
    fn offer_wait(&self, id: &str) -> Result<(String, Option<String>)> {
        loop {
            match self.offers.get(id)? {
                None => bail!("the offer {id} was removed before it ended"),
                Some(Offer {
                    status: Status::Ended,
                    reply,
                    ran_on,
                    ..
                }) => {
                    self.offers.remove(id)?;
                    return Ok((reply.unwrap_or_default(), ran_on));
                }
                Some(Offer {
                    status: Status::Open | Status::Claimed,
                    ..
                }) => {}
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

    /// Makes the offer `<unit>-<state>-<n>`, says so, and waits for ever until it ends. The
    /// session cannot be resumed, and its transcript is not kept yet: what is kept is empty.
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
            model: task.model.clone(),
            prompt: task.prompt.clone(),
            status: Status::Open,
            reply: None,
            ran_on: None,
        })?;
        (events.emit)(serde_json::json!({
            "unit": events.unit, "offer": id, "state": events.state
        }));
        let (text, ran_on) = self.offer_wait(&id)?;
        Ok(Reply {
            text,
            success: true,
            session: None,
            transcript: Vec::new(),
            earlier: Vec::new(),
            model: KeptModel::Named(ran_on),
        })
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
