//! One run of a case: what is measured works in a copy, and its output is read against the points.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{Context, Result};

use super::case::{Answer, Case, Talks};
use super::files::Laid;
use super::points::{self, Outcome, Seen};
use crate::harness::{halt_of, Harness, Needs, Reply, Sessions, Task, Writes};
use crate::os::Os;
use crate::vcs::Vcs;
use crate::{supervise, sync};

const UNKNOWN: &str =
    "Anything else you asked, I do not know: do not decide it in my name, leave it \
open. Go on with what you have. When you have shown me the whole text, I approve it.";

const END: &str = "That is all the time I have, and I approve the text. Reply once more with the \
whole of it as it is to be kept, and with nothing else.";

const SETTING: &str =
    "The user is in this conversation: each of your replies is shown to them, and \
their next message answers it. Ask in your reply, not with a tool. There is no network here. Where \
you would file, write or keep a text, your reply with the whole of it does that.";

/// Of the questions about one output. A point whose answers differ is unsure.
const READINGS: u32 = 2;

pub enum Subject {
    Skill(String),
    /// A command line of the shell.
    Command(String),
}

/// The project as it is now or as it was at a commit.
pub struct Version {
    pub laid: Laid,
    /// The directory a command finds the project in.
    pub project: PathBuf,
}

pub struct Bench<'a> {
    pub vcs: &'a dyn Vcs,
    pub os: &'a dyn Os,
    /// Runs the skill.
    pub harness: &'a dyn Harness,
    /// Answers the questions about an output.
    pub judge: &'a dyn Harness,
    pub root: &'a Path,
    pub subject: &'a Subject,
    pub limits: Sessions<'a>,
    pub judge_limits: Sessions<'a>,
}

pub struct Done {
    pub outcome: Outcome,
    /// Of each point of the case, in its order.
    pub seen: Vec<Seen>,
    pub text: String,
    /// What the sessions that read the text answered, so that a person can check it.
    pub read: Vec<String>,
    /// What the case's own command printed.
    pub check: Option<String>,
}

struct Ran {
    code: i32,
    output: String,
}

/// How often one run of the case starts or resumes a session at most.
pub fn sessions_max(subject: &Subject, case: &Case) -> usize {
    let own = match (subject, &case.talks) {
        (Subject::Command(_), _) => 0,
        (Subject::Skill(_), Talks::Once) => 1,
        (Subject::Skill(_), Talks::With(answers)) => answers.len().saturating_add(3),
    };
    let is_asked = case.points.iter().any(points::Point::is_asked);
    own.saturating_add(if is_asked { READINGS as usize } else { 0 })
}

impl Bench<'_> {
    /// `None` when the run went wrong itself, which is then said. An error is a halt.
    pub fn case_run(&self, version: &Version, case: &Case) -> Result<Option<Done>> {
        let failed = |why: &str| {
            eprintln!("ns: a run of {} failed: {why}", case.name);
            Ok(None)
        };
        match self.done(version, case) {
            Ok(done) => Ok(Some(done)),
            Err(e) if halt_of(&e).is_some() => Err(e),
            Err(e) => failed(&format!("{e:#}")),
        }
    }

    fn done(&self, version: &Version, case: &Case) -> Result<Done> {
        let copy = case.copy(self.vcs, self.root, &|dir| self.lay(version, dir))?;
        let dir = copy.path();
        let text = match (self.subject, &case.talks) {
            (Subject::Command(command), _) => {
                let ran = self
                    .shell_run(
                        command,
                        dir,
                        &format!("{}\n", case.request),
                        ("NS_PROJECT", &version.project),
                    )
                    .context("the command")?;
                anyhow::ensure!(
                    ran.code == 0,
                    "the command ended with exit code {}",
                    ran.code
                );
                ran.output
            }
            (Subject::Skill(skill), Talks::Once) => {
                let prompt = self.harness.skill_prompt(skill, &case.request);
                self.started(skill, self.say(dir, prompt, None)?)?.text
            }
            (Subject::Skill(skill), Talks::With(answers)) => {
                self.talk(skill, dir, &case.request, answers)?
            }
        };
        let check = match &case.check {
            Some(check) => {
                let ran = self
                    .shell_run(
                        &format!("{{ {check}\n}} 2>&1"),
                        dir,
                        &text,
                        ("NS_CASE", &case.dir),
                    )
                    .context("`check`")?;
                anyhow::ensure!(
                    matches!(ran.code, 0 | 1),
                    "`check` ended with exit code {}, which is neither 0 for right nor 1 for \
                     wrong: {}",
                    ran.code,
                    ran.output.trim()
                );
                Some(ran)
            }
            None => None,
        };
        let read = self.read(case, &text)?;
        let is_check_right = check.as_ref().map(|ran| ran.code == 0);
        let seen =
            points::judge(&case.points, &text, &read, is_check_right).with_context(|| {
                format!(
                    "a session that read its output did not answer every question: {}",
                    read.join("\n")
                )
            })?;
        Ok(Done {
            outcome: Outcome::of(&case.points, &seen),
            seen,
            text,
            read,
            check: check.map(|ran| ran.output),
        })
    }

    /// The hooks of `ns` are taken out, since one would write the installed version of a skill over
    /// the one that is measured.
    fn lay(&self, version: &Version, dir: &Path) -> Result<()> {
        version.laid.lay(dir)?;
        for owned in [supervise::OWNED, sync::HOOK] {
            self.harness
                .hooks_set(dir, &[], owned)
                .context("cannot take the hooks of `ns` out of the copy")?;
        }
        Ok(())
    }

    fn say(&self, dir: &Path, prompt: String, resume: Option<String>) -> Result<Reply> {
        let task = Task {
            writes: Writes::Workspace,
            resume,
            ..task(dir, prompt, &self.limits)
        };
        reply(self.harness, &task)
    }

    fn started(&self, skill: &str, reply: Reply) -> Result<Reply> {
        let raw = String::from_utf8_lossy(&reply.transcript);
        anyhow::ensure!(
            self.harness.skill_started(&raw, skill) != Some(false),
            "the skill {skill} did not start: the harness does not have it among what a message can \
             start"
        );
        Ok(reply)
    }

    fn talk(&self, skill: &str, dir: &Path, request: &str, answers: &[Answer]) -> Result<String> {
        let request = format!("{request}\n\n# This conversation\n\n{SETTING}\n");
        let mut person = Person::new(answers);
        let prompt = self.harness.skill_prompt(skill, &request);
        let mut reply = self.started(skill, self.say(dir, prompt, None)?)?;
        loop {
            let answer = person.answer(&reply.text);
            let ends = answer.is_none();
            let session = reply
                .session
                .context("its session has no id to go on with")?;
            let message = answer.unwrap_or_else(|| END.to_string());
            reply = self.say(dir, message, Some(session))?;
            if ends {
                return Ok(reply.text);
            }
        }
    }

    fn read(&self, case: &Case, text: &str) -> Result<Vec<String>> {
        let Some(prompt) = points::questions_prompt(&case.points, text) else {
            return Ok(Vec::new());
        };
        // Not the copy: the text alone is to answer.
        let empty = tempfile::tempdir().context("cannot create a temporary directory")?;
        let task = task(empty.path(), prompt, &self.judge_limits);
        (0..READINGS)
            .map(|_| Ok(reply(self.judge, &task)?.text))
            .collect()
    }

    fn shell_run(
        &self,
        script: &str,
        dir: &Path,
        input: &str,
        (key, place): (&str, &Path),
    ) -> Result<Ran> {
        let mut cmd = self.os.shell_command(script);
        cmd.current_dir(dir)
            .env(key, place)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let timeout = self.limits.timeout;
        let done = self.os.group_run(cmd, input.as_bytes(), timeout)?;
        anyhow::ensure!(
            done.success.is_some(),
            "it did not finish within {} seconds",
            timeout.as_secs()
        );
        Ok(Ran {
            code: done.code.context("it was killed")?,
            output: String::from_utf8_lossy(&done.stdout).into_owned(),
        })
    }
}

fn task(dir: &Path, prompt: String, limits: &Sessions) -> Task {
    // The session's environment is this process's, which names the directory `ns` was run from.
    let env = ["PWD", "OLDPWD"]
        .map(|key| (key.to_string(), dir.to_string_lossy().into_owned()))
        .into();
    Task {
        dir: dir.to_path_buf(),
        prompt,
        writes: Writes::Nothing,
        model: limits.model.map(str::to_string),
        effort: limits.effort.map(str::to_string),
        timeout: limits.timeout,
        resume: None,
        needs: Needs::Anything,
        keeps_workspace: false,
        env,
        events: None,
    }
}

fn reply(harness: &dyn Harness, task: &Task) -> Result<Reply> {
    let reply = harness.task_run(task)?;
    anyhow::ensure!(reply.success, "its session did not end normally");
    Ok(reply)
}

pub struct Person<'a> {
    left: Vec<&'a Answer>,
    asked_more: bool,
}

impl<'a> Person<'a> {
    pub fn new(answers: &'a [Answer]) -> Person<'a> {
        Person {
            left: answers.iter().collect(),
            asked_more: false,
        }
    }

    pub fn answer(&mut self, said: &str) -> Option<String> {
        let said = points::plain(said);
        let (now, left): (Vec<_>, Vec<_>) = self
            .left
            .iter()
            .partition(|a| points::says(&said, &a.phrases));
        self.left = left;
        if now.is_empty() && std::mem::replace(&mut self.asked_more, true) {
            return None;
        }
        let mut message: Vec<&str> = now.iter().map(|a| a.text.as_str()).collect();
        message.push(UNKNOWN);
        Some(message.join("\n\n"))
    }
}
