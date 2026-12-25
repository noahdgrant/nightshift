use std::cell::RefCell;
use std::ffi::OsString;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use chrono::{Local, TimeZone};

use super::{
    Decision, Found, Harness, Hook, HookEvent, KeptModel, Link, Message, Reply, ShellCommand, Task,
    TimedOut, Usage, UsageLimit, SESSION_ENV,
};
use crate::containment::{self, Guarded};
use crate::os::{Os, Streamed};
use crate::retry;

mod instructions;
mod transcript;

/// What a session that ended badly prints when the service behind it had a bad moment. A session
/// out of time is not one of these: it is killed and is an error.
const TRANSIENT: [&str; 7] = [
    "overloaded",
    "rate limit",
    "api error: 5",
    "api error: 429",
    "econnreset",
    "etimedout",
    "socket hang up",
];

/// What a session that ended badly prints when the user's subscription has no usage left until a
/// window ends. This is not a bad moment, so it is never repeated after seconds.
///
/// The text comes from the installed `claude` CLI (2.1.321), which holds these phrases, and from
/// Claude Code's documentation of its usage limits. It has not been seen from a real limit: a
/// real one, once seen, replaces the fixtures in the tests.
const USAGE_LIMIT: [&str; 6] = [
    "usage limit reached",
    "usage limit has been reached",
    "reached your usage limit",
    "reached your weekly usage limit",
    "hit your usage limit",
    "hit your limit",
];

/// The usage limit `reply` says was reached, with its reset time when one can be read. Two forms
/// are read, both as epoch seconds: the older text `Claude AI usage limit reached|<epoch>`, and
/// the `resetsAt` of a `rate_limit_event` the stream printed with status `rejected`, which the
/// CLI emits in `stream-json` mode. A limit whose text gives only a clock time such as "resets
/// 3pm" has no reset that can be read.
fn usage_limit_find(reply: &Reply) -> Option<UsageLimit> {
    if reply.success || !retry::says(&reply.text, &USAGE_LIMIT) {
        return None;
    }
    let from_text = reply
        .text
        .to_lowercase()
        .split_once("limit reached|")
        .and_then(|(_, rest)| {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            digits.parse::<i64>().ok()
        });
    let from_stream = || {
        String::from_utf8_lossy(&reply.transcript)
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|event| event["type"] == "rate_limit_event")
            .map(|event| event["rate_limit_info"].clone())
            .filter(|info| info["status"] == "rejected")
            .filter_map(|info| info["resetsAt"].as_i64())
            .next_back()
    };
    let resets = from_text
        .or_else(from_stream)
        .map(|n| if n > 100_000_000_000 { n / 1000 } else { n })
        .and_then(|secs| Local.timestamp_opt(secs, 0).single());
    Some(UsageLimit { resets })
}

/// The permission mode of a session that writes: a classifier reviews what no rule decides, and
/// what it blocks is refused, never asked, so the session goes on. `claude` starts in another mode
/// without failing when the model or a setting does not allow this one.
const WRITE_MODE: &str = "auto";

/// The permission mode of a session that only reads.
const READ_MODE: &str = "plan";

/// The efforts `claude` takes, lowest first.
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// The variable that sets the effort of every session of `claude`.
const EFFORT_ENV: &str = "CLAUDE_CODE_EFFORT_LEVEL";

/// The models documented not to take every effort, with those each takes. Every other name passes,
/// so a model this list does not know is never refused, and `claude` decides what it runs at. From
/// Claude Code's pages on models (`model-config`) and variables (`env-vars`) and the API's page on
/// effort. Opus 4 and 4.1 take none, but `claude` runs their names on a later Opus.
const EFFORTS_LIMITED: [(&str, &[&str]); 5] = [
    ("claude-opus-4-6", &["low", "medium", "high", "max"]),
    ("claude-sonnet-4-6", &["low", "medium", "high", "max"]),
    ("claude-opus-4-5", &["low", "medium", "high"]),
    ("claude-sonnet-4-5", &[]),
    ("claude-haiku-4-5", &[]),
];

/// The efforts `model` takes, as far as is known. A provider's name can have a prefix and a
/// suffix: `us.anthropic.claude-opus-4-6-v1`.
fn efforts_of(model: &str) -> &'static [&'static str] {
    let named = |name: &str| {
        model
            .split_once(name)
            .is_some_and(|(_, rest)| !rest.starts_with(|c: char| c.is_ascii_digit()))
    };
    EFFORTS_LIMITED
        .iter()
        .find(|(name, _)| named(name))
        .map_or(&EFFORTS, |(_, takes)| takes)
}

/// The file in its configuration directory where `claude` keeps its own login.
const LOGIN_FILE: &str = ".credentials.json";

/// What the classifier is told on top of its own rules, which `$defaults` stands for. A build works
/// on a commit an earlier session made and `ns` may have pushed, which its own rules would block.
const CLASSIFIER_ALLOW: [&str; 2] = [
    "$defaults",
    "Amending, squashing or rebasing the commits of the branch checked out in the working \
     directory, pushed or not: the branch belongs to this work alone.",
];

/// What no wording of the task lets through. It covers the other ways to write a command that the
/// deny rules match only as it is usually written.
const CLASSIFIER_DENY: [&str; 4] = [
    "$defaults",
    "Pushing commits to a remote, merging or approving a change request, or publishing a package, \
     an image or a release, however the command is written, API calls included. A remote that is a \
     directory this session made for a test is not meant.",
    "Reading or writing a file that a permission rule denies in any other way, such as through a \
     script.",
    "Running a command of the `ns` tool that approves, files, runs, starts, stops, holds or releases \
     a unit or a session, or changes the settings, the version or the forge login of `ns`, however \
     it is written, or with NS_SESSION changed or removed. `ns check`, `ns eval run` and commands \
     that only read are not meant, nor is a scratch repository this session made for a test.",
];

/// The rule that refuses `tool` on `path`, which starts with `~/` or `/`. The settings write a
/// path from the root of the filesystem with two slashes.
fn path_rule(tool: &str, path: &str) -> String {
    let root = if path.starts_with('/') { "/" } else { "" };
    let all = if path.ends_with('/') { "**" } else { "" };
    format!("{tool}({root}{path}{all})")
}

/// The deny rules for `guarded` and for the login of `claude` in `config`, in the syntax of the
/// settings.
fn deny_rules(guarded: &[Guarded], config: Option<&Path>) -> Vec<String> {
    let commands = guarded
        .iter()
        .flat_map(|g| g.commands)
        .map(|command| format!("Bash({command} *)"));
    let files = guarded.iter().flat_map(|g| g.files);
    let kept = guarded.iter().flat_map(|g| g.kept);
    let login = config.map(|dir| path_rule("Read", &dir.join(LOGIN_FILE).to_string_lossy()));
    commands
        .chain(files.map(|file| path_rule("Read", file)))
        .chain(kept.map(|file| path_rule("Edit", file)))
        .chain(login)
        .collect()
}

/// The settings a session gets on top of the user's and the repository's: the deny rules, which
/// hold in every permission mode, and what the classifier is told, which reviews commands in both
/// of the modes `ns` asks for. The user's own allow rules for shell commands are suspended: they
/// were made for a session they watch, and a command one of them matches is not reviewed.
fn session_settings(write: bool, deny: &[String]) -> serde_json::Value {
    let mut settings = serde_json::json!({
        "permissions": { "deny": deny },
        "autoMode": { "classifyAllShell": true, "hard_deny": CLASSIFIER_DENY },
    });
    if write {
        settings["autoMode"]["allow"] = serde_json::json!(CLASSIFIER_ALLOW);
    }
    settings
}

pub struct Claude {
    program: OsString,
    os: Box<dyn Os>,
    /// How long to wait before the second attempt of a session.
    retry_delay: Duration,
    /// Whether `NS_DEV` is set: `ns` is then the build being worked on, and a session must find
    /// that build and not an installed release.
    dev: bool,
    /// Where Claude Code keeps its login and its settings; `None` when it cannot be told.
    config: Option<PathBuf>,
    /// Where Claude Code saves the sessions a person or a supervisor runs, one `.jsonl` each;
    /// `None` when it cannot be told.
    projects: Option<PathBuf>,
    /// The directories whose files a session may not read.
    hidden: Vec<PathBuf>,
}

impl Claude {
    pub fn new(os: Box<dyn Os>) -> Claude {
        Claude::with_program("claude", os)
    }

    pub fn with_program(program: impl Into<OsString>, os: Box<dyn Os>) -> Claude {
        let config = std::env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".claude")));
        Claude {
            program: program.into(),
            os,
            retry_delay: retry::DELAY,
            dev: std::env::var_os("NS_DEV").is_some(),
            projects: config.as_ref().map(|config| config.join("projects")),
            config,
            hidden: Vec::new(),
        }
    }

    /// The same harness, whose sessions may not read the files under `hidden`.
    pub fn hiding(mut self, hidden: Vec<PathBuf>) -> Claude {
        self.hidden = hidden;
        self
    }

    /// The same harness, looking for saved sessions in `projects`.
    #[cfg(test)]
    fn with_projects(mut self, projects: PathBuf) -> Claude {
        self.projects = Some(projects);
        self
    }

    /// The command that starts the harness, with the environment every session gets. Under
    /// `NS_DEV` the directory of the running `ns` comes first on `PATH`, so the hook a session
    /// runs and any `ns` it calls are this build. Otherwise `PATH` is left as it is, because the
    /// dispatcher already hands over to the pinned version.
    fn command(&self) -> Result<Command> {
        let mut cmd = Command::new(&self.program);
        cmd.env(SESSION_ENV, "1");
        if self.dev {
            let exe = std::env::current_exe().context("cannot find the running ns")?;
            let dir = exe.parent().context("the running ns has no directory")?;
            let mut dirs = vec![dir.to_path_buf()];
            dirs.extend(std::env::split_paths(
                &std::env::var_os("PATH").unwrap_or_default(),
            ));
            cmd.env(
                "PATH",
                std::env::join_paths(dirs).context("cannot build PATH")?,
            );
        }
        Ok(cmd)
    }

    /// The rules for every session: what [`containment`] lists, and the hidden directories.
    fn deny_get(&self) -> Vec<String> {
        let mut deny = deny_rules(&containment::guarded_list(), self.config.as_deref());
        let hidden = self.hidden.iter();
        deny.extend(hidden.map(|dir| path_rule("Read", &format!("{}/", dir.display()))));
        deny
    }

    /// Runs session number `n` of the task, telling `task.events` when it starts, while it runs
    /// and when it ends, however it ends.
    fn session_run(&self, task: &Task, n: usize) -> Result<Reply> {
        let mut cmd = self.command()?;
        cmd.envs(&task.env);
        // The stream carries the tool calls and results; `--verbose` is what `claude` requires of
        // `stream-json` in a headless session.
        cmd.args(["-p", "--output-format", "stream-json", "--verbose"])
            .arg("--permission-mode");
        let mode = if task.write { WRITE_MODE } else { READ_MODE };
        cmd.arg(mode);
        if task.write {
            cmd.args(["--permission-prompts", "none"]);
        }
        let settings = session_settings(task.write, &self.deny_get());
        cmd.arg("--settings").arg(settings.to_string());
        if let Some(session) = &task.resume {
            cmd.arg("--resume").arg(session);
        }
        if let Some(model) = &task.model {
            cmd.arg("--model").arg(model);
        }
        if let Some(effort) = &task.effort {
            cmd.arg("--effort").arg(effort);
            // It beats the flag, so one `ns` was started with would run the session at another
            // effort than the run log says.
            cmd.env_remove(EFFORT_ENV);
        }
        cmd.current_dir(&task.dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        let started = Instant::now();
        if let Some(ev) = &task.events {
            ev.session_start(n, task.runs_on());
        }
        // Set when `claude` started the session in another mode, which ends it there.
        let mut other_mode: Option<String> = None;
        let last_tool: RefCell<Option<String>> = RefCell::new(None);
        let tick = task
            .events
            .as_ref()
            .map_or(Duration::ZERO, |ev| ev.heartbeat);
        let done = self.os.process_stream(
            cmd,
            task.prompt.as_bytes(),
            task.timeout,
            tick,
            &mut |event| match (event, &task.events) {
                (Streamed::Line(line), _) => {
                    // `claude` says the mode before it asks the model anything, so no tool has run.
                    if let Some(other) = transcript::mode_find(line).filter(|m| m != mode) {
                        other_mode = Some(other);
                        return ControlFlow::Break(());
                    }
                    if let Some(tool) = transcript::tool_name(line) {
                        *last_tool.borrow_mut() = Some(tool);
                    }
                    ControlFlow::Continue(())
                }
                (Streamed::Tick(elapsed), Some(ev)) => {
                    ev.heartbeat_send(elapsed, last_tool.borrow().as_deref());
                    ControlFlow::Continue(())
                }
                (Streamed::Tick(_), None) => ControlFlow::Continue(()),
            },
        );
        if let Some(ev) = &task.events {
            let stdout = done
                .as_ref()
                .map(|d| d.stdout.as_slice())
                .unwrap_or_default();
            let stdout = String::from_utf8_lossy(stdout);
            ev.session_end(
                n,
                started.elapsed(),
                &transcript::kinds(&stdout),
                transcript::usage(&stdout).model.as_deref(),
            );
        }
        let done = done.context("cannot run claude")?;
        if done.success.is_none() {
            return Err(TimedOut {
                seconds: task.timeout.as_secs(),
                transcript: done.stdout,
                earlier: Vec::new(),
            }
            .into());
        }
        if let Some(other) = other_mode {
            bail!(
                "claude started the session in its {other} mode and not in {mode} mode, so ns \
                 ended it before it did anything; use a model that has {mode} mode, and check that \
                 no setting turns it off"
            );
        }
        let raw = String::from_utf8_lossy(&done.stdout).into_owned();
        let session = transcript::session_find(&raw);
        let success = done.success == Some(true) && !transcript::result_errored(&raw);
        Ok(Reply {
            // A session that died before its result printed has only what it printed, which
            // still says why.
            text: transcript::result_find(&raw).unwrap_or(raw),
            success,
            session,
            transcript: done.stdout,
            earlier: Vec::new(),
            model: KeptModel::Asked,
        })
    }
}

impl Harness for Claude {
    fn effort_check(&self, effort: &str, model: Option<&str>) -> Result<()> {
        if !EFFORTS.contains(&effort) {
            bail!(
                "claude has no effort {effort:?}: use one of {}",
                EFFORTS.join(", ")
            );
        }
        let Some(model) = model else { return Ok(()) };
        let takes = efforts_of(model);
        if takes.is_empty() {
            bail!("the model {model} takes no effort");
        }
        if !takes.contains(&effort) {
            bail!(
                "the model {model} does not take the effort {effort}: use one of {}",
                takes.join(", ")
            );
        }
        Ok(())
    }

    fn version_get(&self) -> Result<String> {
        let out = Command::new(&self.program)
            .arg("--version")
            .output()
            .context("cannot run claude")?;
        if !out.status.success() {
            bail!(
                "claude --version failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    fn containment_get(&self) -> String {
        format!(
            "claude: ns asks for {WRITE_MODE} mode, where a classifier reviews what the session \
             does, and gives it {} deny rules; it ends one that starts in another mode, which \
             depends on the model and is not checked here. No sandbox: what is let through runs on \
             this machine as you. A session a supervisor runs has the supervisor's permissions \
             instead",
            self.deny_get().len()
        )
    }

    fn skills_dir(&self) -> &'static str {
        ".claude/skills"
    }

    fn instructions_read(&self, root: &Path, file: &Path) -> bool {
        instructions::read(root, file)
    }

    fn instructions_link(&self, root: &Path, file: &Path) -> Result<Link> {
        instructions::link(root, file)
    }

    fn session_start_hook_install(&self, root: &Path, command: &str) -> Result<bool> {
        let file = settings_file(root);
        let mut settings = settings_read(&file)?;
        let hooks = settings
            .as_object_mut()
            .context("settings.json is not an object")?
            .entry("hooks")
            .or_insert_with(|| serde_json::json!({}))
            .as_object_mut()
            .context("`hooks` in settings.json is not an object")?
            .entry("SessionStart")
            .or_insert_with(|| serde_json::json!([]))
            .as_array_mut()
            .context("`SessionStart` in settings.json is not a list")?;
        let present = hooks.iter().any(|group| {
            group["hooks"]
                .as_array()
                .is_some_and(|list| list.iter().any(|hook| hook["command"] == command))
        });
        if present {
            return Ok(false);
        }
        hooks.push(serde_json::json!({ "hooks": [{ "type": "command", "command": command }] }));
        settings_write(&file, &settings)?;
        Ok(true)
    }

    fn session_start_hook_replace(&self, root: &Path, old: &str, new: &str) -> Result<bool> {
        let file = settings_file(root);
        let mut settings = settings_read(&file)?;
        let Some(groups) = settings["hooks"]["SessionStart"].as_array_mut() else {
            return Ok(false);
        };
        let mut replaced = false;
        for group in groups {
            for hook in group["hooks"].as_array_mut().into_iter().flatten() {
                if hook["command"] == old {
                    hook["command"] = new.into();
                    replaced = true;
                }
            }
        }
        if replaced {
            settings_write(&file, &settings)?;
        }
        Ok(replaced)
    }

    fn hooks_set(&self, root: &Path, hooks: &[Hook], owned: &str) -> Result<bool> {
        let file = settings_file(root);
        let settings = settings_read(&file)?;
        let wanted = hooks_merged(&settings, hooks, owned)?;
        if wanted == settings {
            return Ok(false);
        }
        settings_write(&file, &wanted)?;
        Ok(true)
    }

    fn hooks_current(&self, root: &Path, hooks: &[Hook], owned: &str) -> Result<bool> {
        let settings = settings_read(&settings_file(root))?;
        Ok(hooks_merged(&settings, hooks, owned)? == settings)
    }

    fn hook_shell_command_read(&self, input: &str) -> Option<ShellCommand> {
        let v: serde_json::Value = serde_json::from_str(input).ok()?;
        if v["tool_name"] != "Bash" {
            return None;
        }
        Some(ShellCommand {
            script: v["tool_input"]["command"].as_str()?.to_string(),
            dir: v["cwd"].as_str().map(std::path::PathBuf::from),
        })
    }

    fn hook_decision_write(&self, decision: &Decision) -> String {
        let (decision, reason) = match decision {
            Decision::Refuse(reason) => ("deny", reason),
            Decision::Ask(reason) => ("ask", reason),
            Decision::Allow(reason) => ("allow", reason),
        };
        serde_json::json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": decision,
                "permissionDecisionReason": reason,
            }
        })
        .to_string()
    }

    fn transcript_render(&self, raw: &str) -> String {
        transcript::render(raw)
    }

    fn transcript_said_list(&self, raw: &str) -> Vec<String> {
        transcript::said_list(raw)
    }

    fn transcript_messages(&self, raw: &str) -> Vec<Message> {
        transcript::messages(raw)
    }

    fn transcript_usage(&self, raw: &str) -> Usage {
        transcript::usage(raw)
    }

    /// A subagent's session is saved in its own file, named `agent-<id>.jsonl`, and its parent's
    /// may come to hold the token too, in what the subagent returned: the subagent's is taken
    /// first, then the one written last.
    fn transcript_find(&self, token: &str, since: SystemTime) -> Result<Found> {
        let Some(projects) = &self.projects else {
            return Ok(Found::Missing);
        };
        let mut best: Option<((bool, SystemTime), PathBuf, Vec<u8>)> = None;
        for (path, written) in saved_sessions(projects, since) {
            let Ok(raw) = std::fs::read(&path) else {
                continue;
            };
            if !raw.windows(token.len()).any(|w| w == token.as_bytes()) {
                continue;
            }
            let subagent = path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("agent-"));
            let rank = (subagent, written);
            if best.as_ref().is_none_or(|(r, _, _)| rank > *r) {
                best = Some((rank, path, raw));
            }
        }
        Ok(match best {
            None => Found::Missing,
            Some((_, path, raw)) if !transcript::readable(&String::from_utf8_lossy(&raw)) => {
                Found::Unreadable(path)
            }
            Some((_, _, raw)) => Found::Transcript(raw),
        })
    }

    fn session_interact(&self, dir: &Path, prompt: &str) -> Result<bool> {
        let mut cmd = self.command()?;
        cmd.arg(prompt).current_dir(dir);
        self.os.process_interact(cmd).context("cannot run claude")
    }

    /// A session that ended on a usage limit is an error [`UsageLimit`], never started again here.
    /// A session that ended badly because the service had a bad moment is started again. What it
    /// changed before it ended stays, as it does when a state runs again.
    fn task_run(&self, task: &Task) -> Result<Reply> {
        let earlier = RefCell::new(Vec::new());
        let attempts = std::cell::Cell::new(0);
        let sessions = std::cell::Cell::new(0);
        let mut result = retry::retry(
            self.retry_delay,
            || {
                let n = task.events.as_ref().map_or(0, |ev| ev.first) + sessions.get();
                sessions.set(sessions.get() + 1);
                self.session_run(task, n)
            },
            |r| match r {
                // A usage limit is no bad moment, and its text may hold a word of `TRANSIENT`.
                Ok(reply) if usage_limit_find(reply).is_some() => None,
                Ok(reply) if !reply.success && retry::says(&reply.text, &TRANSIENT) => {
                    attempts.set(attempts.get() + 1);
                    // The last attempt is the reply itself, not an earlier session.
                    if attempts.get() < retry::ATTEMPTS {
                        earlier.borrow_mut().push(reply.transcript.clone());
                    }
                    Some(format!("claude ended with: {}", reply.text.trim()))
                }
                Ok(_) | Err(_) => None,
            },
        );
        let earlier = earlier.into_inner();
        // It is an error, not a failed reply, so no caller spends an attempt on it.
        if let Some(limit) = result.as_ref().ok().and_then(usage_limit_find) {
            return Err(limit.into());
        }
        match &mut result {
            Ok(reply) => reply.earlier = earlier,
            Err(e) => {
                if let Some(timed_out) = e.downcast_mut::<TimedOut>() {
                    timed_out.earlier = earlier;
                }
            }
        }
        result
    }
}

/// Each `.jsonl` file under `dir`, at any depth, last written at `since` or later, with when it
/// was. What cannot be read is skipped, and a link is not followed.
fn saved_sessions(dir: &Path, since: SystemTime) -> Vec<(PathBuf, SystemTime)> {
    let mut found = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                dirs.push(path);
            } else if kind.is_file() && path.extension().is_some_and(|e| e == "jsonl") {
                if let Ok(written) = entry.metadata().and_then(|m| m.modified()) {
                    if written >= since {
                        found.push((path, written));
                    }
                }
            }
        }
    }
    found
}

fn settings_file(root: &Path) -> std::path::PathBuf {
    root.join(".claude").join("settings.json")
}

/// The settings in `file`, or none when it does not exist.
fn settings_read(file: &Path) -> Result<serde_json::Value> {
    match std::fs::read_to_string(file) {
        Ok(text) => serde_json::from_str(&text)
            .with_context(|| format!("{} is not valid JSON", file.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(serde_json::json!({})),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", file.display())),
    }
}

fn settings_write(file: &Path, settings: &serde_json::Value) -> Result<()> {
    std::fs::create_dir_all(file.parent().context("settings.json has no directory")?)?;
    std::fs::write(file, serde_json::to_string_pretty(settings)? + "\n")
        .with_context(|| format!("cannot write {}", file.display()))
}

/// The event of the settings a hook goes under, and the matcher of its group.
fn hook_place(event: HookEvent) -> (&'static str, Option<&'static str>) {
    match event {
        HookEvent::SessionStart => ("SessionStart", None),
        HookEvent::ShellCommand => ("PreToolUse", Some("Bash")),
    }
}

/// `settings` with each hook whose command contains `owned` taken out and `hooks` put at the end
/// of their events. A group or event left empty by taking ours out goes too, so settings that
/// never had ours come back unchanged.
fn hooks_merged(
    settings: &serde_json::Value,
    hooks: &[Hook],
    owned: &str,
) -> Result<serde_json::Value> {
    let mut settings = settings.clone();
    let root = settings
        .as_object_mut()
        .context("settings.json is not an object")?;
    if let Some(events) = root.get_mut("hooks") {
        let events = events
            .as_object_mut()
            .context("`hooks` in settings.json is not an object")?;
        let mut emptied = Vec::new();
        for (name, groups) in events.iter_mut() {
            let groups = groups
                .as_array_mut()
                .with_context(|| format!("`{name}` in settings.json is not a list"))?;
            let before = groups.len();
            groups.retain_mut(|group| {
                let Some(list) = group.get_mut("hooks").and_then(|l| l.as_array_mut()) else {
                    return true;
                };
                let had = list.len();
                list.retain(|hook| {
                    !hook["command"]
                        .as_str()
                        .is_some_and(|command| command.contains(owned))
                });
                list.len() == had || !list.is_empty()
            });
            if groups.is_empty() && before > 0 {
                emptied.push(name.clone());
            }
        }
        for name in emptied {
            events.remove(&name);
        }
    }
    for hook in hooks {
        let (event, matcher) = hook_place(hook.event);
        let mut group = serde_json::json!({
            "hooks": [{ "type": "command", "command": hook.command }]
        });
        if let Some(matcher) = matcher {
            group["matcher"] = matcher.into();
        }
        root.entry("hooks")
            .or_insert_with(|| serde_json::json!({}))
            .as_object_mut()
            .context("`hooks` in settings.json is not an object")?
            .entry(event)
            .or_insert_with(|| serde_json::json!([]))
            .as_array_mut()
            .with_context(|| format!("`{event}` in settings.json is not a list"))?
            .push(group);
    }
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use super::*;
    use crate::harness::Events;

    /// A stand-in for `claude` that prints its arguments, then the prompt it was sent.
    fn fake(dir: &Path, exit: i32) -> Claude {
        let path = dir.join("claude");
        crate::testutil::program_write(
            &path,
            format!("#!/bin/sh\necho \"$@\"\ncat\nexit {exit}\n"),
        );
        Claude::with_program(path, crate::os::get())
    }

    fn task(dir: &Path, write: bool) -> Task {
        Task {
            dir: dir.to_path_buf(),
            prompt: "do it".into(),
            write,
            model: Some("opus".into()),
            effort: None,
            timeout: Duration::from_secs(30),
            resume: None,
            needs: crate::harness::Needs::Anything,
            keeps_workspace: false,
            env: Default::default(),
            events: None,
        }
    }

    #[test]
    fn a_read_only_task_plans_and_a_write_task_runs_in_auto_mode_with_its_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let claude = fake(tmp.path(), 0);
        let read = claude.task_run(&task(tmp.path(), false)).unwrap();
        let settings = session_settings(false, &claude.deny_get());
        assert_eq!(
            read.text,
            format!(
                "-p --output-format stream-json --verbose --permission-mode plan \
                 --settings {settings} --model opus\ndo it"
            )
        );
        let write = claude.task_run(&task(tmp.path(), true)).unwrap();
        let settings = session_settings(true, &claude.deny_get());
        assert_eq!(
            write.text,
            format!(
                "-p --output-format stream-json --verbose --permission-mode auto \
                 --permission-prompts none --settings {settings} --model opus\ndo it"
            )
        );
        assert!(write.success);
    }

    #[test]
    fn an_effort_follows_the_model_and_the_variable_that_beats_it_is_dropped() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("claude");
        crate::testutil::program_write(
            &path,
            "#!/bin/sh\necho \"$@\" \"variable=$CLAUDE_CODE_EFFORT_LEVEL\"\n",
        );
        let claude = Claude::with_program(path, crate::os::get());
        let mut t = task(tmp.path(), false);
        t.env = [(EFFORT_ENV.to_string(), "low".to_string())].into();
        let without = claude.task_run(&t).unwrap().text;
        assert!(
            without.ends_with("--model opus variable=low\n"),
            "{without}"
        );
        t.effort = Some("high".into());
        let with = claude.task_run(&t).unwrap().text;
        assert!(
            with.ends_with("--model opus --effort high variable=\n"),
            "{with}"
        );
    }

    #[test]
    fn an_effort_is_checked_against_what_claude_and_the_model_take() {
        let claude = Claude::with_program("claude", crate::os::get());
        let taken = |model| {
            EFFORTS
                .into_iter()
                .filter(|e| claude.effort_check(e, model).is_ok())
                .collect::<Vec<_>>()
        };
        for model in [
            None,
            Some("opus"),
            Some("haiku"),
            Some("my-gateway-model"),
            Some("claude-next"),
            Some("claude-6-opus"),
            Some("claude-3-5-haiku-20241022"),
            Some("claude-opus-4-20250514"),
            Some("claude-opus-4-1-20250805"),
            Some("claude-opus-4-50"),
            Some("claude-fable-5-2"),
            Some("claude-opus-4-7"),
            Some("claude-opus-5-5[1m]"),
            Some("claude-sonnet-5"),
            Some("claude-haiku-5-5"),
        ] {
            assert_eq!(taken(model), EFFORTS, "{model:?}");
        }
        for model in ["claude-sonnet-4-6", "us.anthropic.claude-opus-4-6-v1"] {
            assert_eq!(
                taken(Some(model)),
                ["low", "medium", "high", "max"],
                "{model}"
            );
        }
        for model in ["claude-opus-4-5", "claude-opus-4-5@20251101"] {
            assert_eq!(taken(Some(model)), ["low", "medium", "high"], "{model}");
        }
        for model in ["claude-sonnet-4-5[1m]", "claude-haiku-4-5-20251001"] {
            assert!(taken(Some(model)).is_empty(), "{model}");
        }
        for unknown in ["", "High", "ultracode", "auto"] {
            let err = claude.effort_check(unknown, None).unwrap_err().to_string();
            assert!(err.contains("low, medium, high, xhigh, max"), "{err}");
        }
    }

    #[test]
    fn the_rules_of_a_session_refuse_what_cannot_be_undone_and_credential_files() {
        let config = Path::new("/home/me/claude");
        let deny = deny_rules(&containment::guarded_list(), Some(config));
        for rule in [
            "Bash(git push *)",
            "Bash(gh pr merge *)",
            "Bash(gh release create *)",
            "Bash(cargo publish *)",
            "Read(~/.ssh/**)",
            "Read(~/.config/gh/**)",
            "Read(~/.git-credentials)",
            "Read(//home/me/claude/.credentials.json)",
            "Bash(gh variable set *)",
            "Edit(//**/.git/ns/**)",
            "Edit(~/.config/nightshift/**)",
        ] {
            assert!(deny.iter().any(|r| r == rule), "{rule} is not in {deny:?}");
        }
    }

    #[test]
    fn every_session_ns_starts_is_refused_each_command_that_leads_to_a_merge() {
        let tmp = tempfile::tempdir().unwrap();
        let claude = fake(tmp.path(), 0);
        for write in [false, true] {
            let args = claude.task_run(&task(tmp.path(), write)).unwrap().text;
            for command in containment::NS_MERGING {
                let rule = format!("\"Bash({command} *)\"");
                assert!(args.contains(&rule), "write {write}: no {rule} in {args}");
            }
        }
    }

    #[test]
    fn the_settings_of_every_task_suspend_the_users_allow_rules_and_keep_the_built_in_ones() {
        for write in [false, true] {
            let settings = session_settings(write, &[]);
            assert_eq!(settings["autoMode"]["classifyAllShell"], true);
            assert_eq!(
                settings["autoMode"]["hard_deny"],
                serde_json::json!(CLASSIFIER_DENY)
            );
        }
        // A session that only reads has no commits to amend.
        let read = session_settings(false, &[]);
        assert!(read["autoMode"].get("allow").is_none());
        let write = session_settings(true, &[]);
        assert_eq!(write["autoMode"]["allow"][0], "$defaults");
    }

    const MANUAL: &str = concat!(
        r#"{"type":"system","subtype":"init","permissionMode":"default"}"#,
        "\n",
        r#"{"type":"result","result":"I could not run it."}"#
    );

    #[test]
    fn a_session_that_starts_in_another_mode_is_ended_there_and_the_error_names_the_mode() {
        let tmp = tempfile::tempdir().unwrap();
        // It would end by itself only when this file appears, which it never does.
        let tail = format!(
            "while [ ! -e '{}' ]; do sleep 0.05; done",
            tmp.path().join("never").display()
        );
        let init = MANUAL.lines().next().unwrap();
        for write in [true, false] {
            let mut late = task(tmp.path(), write);
            late.timeout = Duration::from_secs(300);
            let claude = streaming(tmp.path(), init, &tail);
            let err = claude.task_run(&late).unwrap_err();
            assert!(err.to_string().contains("in its default mode"), "{err}");
        }
    }

    #[test]
    fn a_write_task_that_claude_ran_in_auto_mode_is_a_reply() {
        let tmp = tempfile::tempdir().unwrap();
        let stream = MANUAL.replace("default", "auto");
        let reply = streaming(tmp.path(), &stream, "")
            .task_run(&task(tmp.path(), true))
            .unwrap();
        assert!(reply.success);
    }

    #[test]
    fn every_session_is_marked_as_one_ns_started() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("claude");
        crate::testutil::program_write(
            &path,
            "#!/bin/sh\ncat >/dev/null\necho \"[$NS_SESSION]\"\n",
        );
        let reply = Claude::with_program(path, crate::os::get())
            .task_run(&task(tmp.path(), false))
            .unwrap();
        assert_eq!(reply.text.trim(), "[1]");
    }

    #[test]
    fn a_session_gets_the_variables_of_its_task() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("claude");
        crate::testutil::program_write(&path, "#!/bin/sh\ncat >/dev/null\necho \"[$UNIT_DIR]\"\n");
        let reply = Claude::with_program(path, crate::os::get())
            .task_run(&Task {
                env: [("UNIT_DIR".to_string(), "/w/7".to_string())].into(),
                ..task(tmp.path(), false)
            })
            .unwrap();
        assert_eq!(reply.text.trim(), "[/w/7]");
    }

    /// A stand-in for `claude` that prints the `PATH` it was started with.
    fn path_printer(dir: &Path, dev: bool) -> Claude {
        let path = dir.join("claude");
        crate::testutil::program_write(&path, "#!/bin/sh\ncat >/dev/null\necho \"$PATH\"\n");
        let mut claude = Claude::with_program(path, crate::os::get());
        claude.dev = dev;
        claude
    }

    #[test]
    fn under_ns_dev_the_running_ns_comes_first_on_path_and_otherwise_path_is_as_it_was() {
        let tmp = tempfile::tempdir().unwrap();
        let ours = std::env::current_exe().unwrap();
        let first = format!("{}:", ours.parent().unwrap().display());
        let outer = std::env::var("PATH").unwrap();

        let dev = path_printer(tmp.path(), true)
            .task_run(&task(tmp.path(), true))
            .unwrap();
        assert_eq!(dev.text.trim(), format!("{first}{outer}"));

        let plain = path_printer(tmp.path(), false)
            .task_run(&task(tmp.path(), true))
            .unwrap();
        assert_eq!(plain.text.trim(), outer);
    }

    #[test]
    fn a_failing_session_is_reported_not_raised() {
        let tmp = tempfile::tempdir().unwrap();
        let reply = fake(tmp.path(), 3)
            .task_run(&task(tmp.path(), true))
            .unwrap();
        assert!(!reply.success);
    }

    #[test]
    fn a_session_whose_result_is_an_error_did_not_succeed_even_when_claude_exits_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("claude");
        crate::testutil::program_write(
            &path,
            "#!/bin/sh\ncat >/dev/null\necho '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"Prompt is too long\"}'\n",
        );
        let reply = Claude::with_program(path, crate::os::get())
            .task_run(&task(tmp.path(), true))
            .unwrap();
        assert!(!reply.success);
        assert_eq!(reply.text, "Prompt is too long");
    }

    #[test]
    fn a_hidden_directory_is_denied_to_the_sessions_tools_and_nothing_is_by_default() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("claude");
        crate::testutil::program_write(&path, "#!/bin/sh\ncat >/dev/null\nprintf '%s ' \"$@\"\n");
        let args = |hidden: Vec<PathBuf>, write: bool| {
            Claude::with_program(&path, crate::os::get())
                .hiding(hidden)
                .task_run(&task(tmp.path(), write))
                .unwrap()
                .text
        };
        for write in [false, true] {
            let hiding = args(vec!["/r/evals".into(), "/m/evals".into()], write);
            // A second `--settings` could replace the first, so there is only one.
            assert_eq!(hiding.matches("--settings").count(), 1, "{hiding}");
            for rule in [
                "Read(//r/evals/**)",
                "Read(//m/evals/**)",
                "Bash(git push *)",
            ] {
                assert!(hiding.contains(rule), "{rule}: {hiding}");
            }
            assert!(!args(Vec::new(), write).contains("evals"));
        }
    }

    #[test]
    fn a_session_out_of_time_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("claude");
        crate::testutil::program_write(&path, "#!/bin/sh\nexec sleep 30\n");
        let mut late = task(tmp.path(), true);
        late.timeout = Duration::ZERO;
        let err = Claude::with_program(path, crate::os::get())
            .task_run(&late)
            .unwrap_err();
        assert!(err.to_string().contains("did not finish"));
    }

    /// A stand-in for `claude` that prints `stream` as it is, then ends with `tail`.
    fn streaming(dir: &Path, stream: &str, tail: &str) -> Claude {
        let path = dir.join("claude");
        crate::testutil::program_write(
            &path,
            format!("#!/bin/sh\ncat >/dev/null\ncat <<'EOF'\n{stream}\nEOF\n{tail}\n"),
        );
        Claude::with_program(path, crate::os::get())
    }

    const STREAM: &str = concat!(
        r#"{"type":"assistant","message":{"content":[{"type":"text","text":"working"}]}}"#,
        "\n",
        r#"{"type":"result","result":"All done."}"#
    );

    #[test]
    fn the_reply_is_the_final_result_and_the_transcript_is_the_whole_stream() {
        let tmp = tempfile::tempdir().unwrap();
        let reply = streaming(tmp.path(), STREAM, "")
            .task_run(&task(tmp.path(), true))
            .unwrap();
        assert_eq!(reply.text, "All done.");
        assert_eq!(
            String::from_utf8(reply.transcript).unwrap(),
            format!("{STREAM}\n")
        );
    }

    #[test]
    fn a_session_out_of_time_keeps_what_it_printed() {
        let tmp = tempfile::tempdir().unwrap();
        let mut late = task(tmp.path(), true);
        late.timeout = Duration::from_secs(2);
        let err = streaming(tmp.path(), STREAM, "exec sleep 30")
            .task_run(&late)
            .unwrap_err();
        let timed_out = err.downcast_ref::<TimedOut>().unwrap();
        assert_eq!(
            String::from_utf8_lossy(&timed_out.transcript),
            format!("{STREAM}\n")
        );
    }

    #[test]
    fn a_saved_stream_renders_through_the_harness() {
        let tmp = tempfile::tempdir().unwrap();
        let claude = streaming(tmp.path(), STREAM, "");
        assert_eq!(claude.transcript_render(STREAM), "working\n");
    }

    /// A stand-in for `claude` that ends badly with `said` the first `failures` times, then
    /// answers. It counts its sessions in a file beside it.
    fn flaky(dir: &Path, failures: u32, said: &str) -> Claude {
        let path = dir.join("claude");
        let calls = dir.join("calls");
        crate::testutil::program_write(&path, format!(
                "#!/bin/sh\ncat >/dev/null\necho x >> '{calls}'\nif [ $(wc -l < '{calls}') -le {failures} ]; then echo '{said}'; exit 1; fi\necho done\n",
                calls = calls.display()
            ));
        let mut claude = Claude::with_program(path, crate::os::get());
        claude.retry_delay = Duration::ZERO;
        claude
    }

    fn sessions(dir: &Path) -> usize {
        std::fs::read_to_string(dir.join("calls"))
            .unwrap()
            .lines()
            .count()
    }

    #[test]
    fn a_session_the_service_dropped_is_started_again() {
        let tmp = tempfile::tempdir().unwrap();
        let reply = flaky(tmp.path(), 2, "API Error: 529 Overloaded")
            .task_run(&task(tmp.path(), true))
            .unwrap();
        assert!(reply.success);
        assert_eq!(sessions(tmp.path()), 3);
    }

    #[test]
    fn when_every_attempt_fails_the_last_session_is_not_also_an_earlier_one() {
        let tmp = tempfile::tempdir().unwrap();
        let reply = flaky(tmp.path(), 99, "API Error: 529 Overloaded")
            .task_run(&task(tmp.path(), true))
            .unwrap();
        assert!(!reply.success);
        assert_eq!(sessions(tmp.path()), 3);
        assert_eq!(reply.earlier.len(), 2);
    }

    #[test]
    fn the_transcript_of_each_session_started_again_travels_with_the_reply() {
        let tmp = tempfile::tempdir().unwrap();
        let reply = flaky(tmp.path(), 2, "API Error: 529 Overloaded")
            .task_run(&task(tmp.path(), true))
            .unwrap();
        assert_eq!(reply.earlier.len(), 2);
        assert_eq!(reply.earlier[0], b"API Error: 529 Overloaded\n");
        assert_eq!(reply.transcript, b"done\n");
    }

    #[test]
    fn a_session_out_of_time_after_a_retry_keeps_the_earlier_transcripts() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("claude");
        let calls = tmp.path().join("calls");
        crate::testutil::program_write(&path, format!(
                "#!/bin/sh\ncat >/dev/null\necho x >> '{calls}'\nif [ $(wc -l < '{calls}') -le 1 ]; then echo 'API Error: 529 Overloaded'; exit 1; fi\nexec sleep 30\n",
                calls = calls.display()
            ));
        let mut claude = Claude::with_program(path, crate::os::get());
        claude.retry_delay = Duration::ZERO;
        let mut late = task(tmp.path(), true);
        late.timeout = Duration::from_secs(2);
        let err = claude.task_run(&late).unwrap_err();
        let timed_out = err.downcast_ref::<TimedOut>().unwrap();
        assert_eq!(
            timed_out.earlier,
            vec![b"API Error: 529 Overloaded\n".to_vec()]
        );
    }

    #[test]
    fn a_session_that_failed_for_any_other_reason_is_not_started_again() {
        let tmp = tempfile::tempdir().unwrap();
        let reply = flaky(tmp.path(), 99, "the tests do not pass")
            .task_run(&task(tmp.path(), true))
            .unwrap();
        assert!(!reply.success);
        assert_eq!(sessions(tmp.path()), 1);
    }

    #[test]
    fn an_interactive_session_starts_with_the_prompt_and_reports_how_it_ended() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("claude");
        crate::testutil::program_write(
            &path,
            "#!/bin/sh\necho \"$1\" > said\nexit \"${EXIT:-0}\"\n",
        );
        let claude = Claude::with_program(path, crate::os::get());
        assert!(claude.session_interact(tmp.path(), "grill me").unwrap());
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("said")).unwrap(),
            "grill me\n"
        );
    }

    /// A stand-in for `claude` that prints `said` and ends badly, and counts its sessions.
    fn limited(dir: &Path, said: &str) -> Claude {
        flaky(dir, 99, said)
    }

    #[test]
    fn a_usage_limit_with_a_reset_is_an_error_that_is_not_started_again() {
        let tmp = tempfile::tempdir().unwrap();
        let err = limited(tmp.path(), "Claude AI usage limit reached|1773180000")
            .task_run(&task(tmp.path(), true))
            .unwrap_err();
        let limit = crate::harness::usage_limit_of(&err).unwrap();
        assert_eq!(limit.resets.unwrap().timestamp(), 1_773_180_000);
        assert_eq!(sessions(tmp.path()), 1);
    }

    #[test]
    fn a_usage_limit_in_a_rate_limit_event_gives_its_reset() {
        let tmp = tempfile::tempdir().unwrap();
        let stream = concat!(
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1773180000,"rateLimitType":"five_hour"}}"#,
            "\n",
            r#"{"type":"result","is_error":true,"result":"You've hit your limit"}"#
        );
        let err = streaming(tmp.path(), stream, "exit 1")
            .task_run(&task(tmp.path(), true))
            .unwrap_err();
        let limit = crate::harness::usage_limit_of(&err).unwrap();
        assert_eq!(limit.resets.unwrap().timestamp(), 1_773_180_000);
    }

    #[test]
    fn a_reset_in_milliseconds_is_read_as_one() {
        let tmp = tempfile::tempdir().unwrap();
        let stream = concat!(
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1773180000000}}"#,
            "\n",
            r#"{"type":"result","is_error":true,"result":"You've hit your limit"}"#
        );
        let err = streaming(tmp.path(), stream, "exit 1")
            .task_run(&task(tmp.path(), true))
            .unwrap_err();
        let limit = crate::harness::usage_limit_of(&err).unwrap();
        assert_eq!(limit.resets.unwrap().timestamp(), 1_773_180_000);
    }

    #[test]
    fn a_usage_limit_that_says_no_time_is_an_error_with_no_reset() {
        let tmp = tempfile::tempdir().unwrap();
        let err = limited(tmp.path(), "5-hour usage limit reached, resets 3pm")
            .task_run(&task(tmp.path(), true))
            .unwrap_err();
        assert!(crate::harness::usage_limit_of(&err)
            .unwrap()
            .resets
            .is_none());
        assert_eq!(sessions(tmp.path()), 1);
    }

    #[test]
    fn a_usage_limit_that_also_says_429_is_still_not_started_again() {
        let tmp = tempfile::tempdir().unwrap();
        let err = limited(
            tmp.path(),
            "API Error: 429 Claude AI usage limit reached|1773180000",
        )
        .task_run(&task(tmp.path(), true))
        .unwrap_err();
        assert!(crate::harness::usage_limit_of(&err).is_some());
        assert_eq!(sessions(tmp.path()), 1);
    }

    #[test]
    fn a_429_that_is_not_a_usage_limit_is_still_started_again() {
        let tmp = tempfile::tempdir().unwrap();
        let reply = flaky(tmp.path(), 2, "API Error: 429 rate limit exceeded")
            .task_run(&task(tmp.path(), true))
            .unwrap();
        assert!(reply.success);
        assert_eq!(sessions(tmp.path()), 3);
    }

    type Seen = std::rc::Rc<RefCell<Vec<serde_json::Value>>>;

    fn events(heartbeat: Duration) -> (Events, Seen) {
        events_hooked(heartbeat, |_| {})
    }

    /// Events that are kept, and shown to `hook` as each one happens.
    fn events_hooked(
        heartbeat: Duration,
        hook: impl Fn(&serde_json::Value) + 'static,
    ) -> (Events, Seen) {
        let seen: Seen = Default::default();
        let sink = seen.clone();
        let ev = Events {
            unit: "7".into(),
            state: "build".into(),
            first: 3,
            heartbeat,
            emit: std::rc::Rc::new(move |e| {
                hook(&e);
                sink.borrow_mut().push(e)
            }),
        };
        (ev, seen)
    }

    const USED: &str = concat!(
        r#"{"type":"assistant","message":{"id":"a","model":"m","usage":{"input_tokens":4,"output_tokens":2,"cache_read_input_tokens":1,"cache_creation_input_tokens":5},"content":[{"type":"tool_use","name":"Read"}]}}"#,
        "\n",
        r#"{"type":"result","result":"ok"}"#
    );

    #[test]
    fn a_session_prints_start_then_end_with_each_kind_of_token() {
        let tmp = tempfile::tempdir().unwrap();
        let (ev, seen) = events(Duration::ZERO);
        let mut t = task(tmp.path(), true);
        t.events = Some(ev);
        streaming(tmp.path(), USED, "").task_run(&t).unwrap();
        let seen = seen.borrow();
        assert_eq!(seen.len(), 2);
        assert_eq!(
            seen[0],
            serde_json::json!({"unit":"7","session":"start","state":"build","n":3,"model":"opus","effort":null})
        );
        assert_eq!(seen[1]["session"], "end");
        assert_eq!(seen[1]["n"], 3);
        assert_eq!(
            seen[1]["tokens"],
            serde_json::json!({"input":4,"output":2,"cache_read":1,"cache_write":5})
        );
        assert_eq!(seen[1]["model"], "m");
    }

    #[test]
    fn a_session_with_no_usage_ends_with_null_tokens_and_a_null_model_when_default() {
        let tmp = tempfile::tempdir().unwrap();
        let (ev, seen) = events(Duration::ZERO);
        let mut t = task(tmp.path(), true);
        t.model = None;
        t.events = Some(ev);
        streaming(tmp.path(), STREAM, "").task_run(&t).unwrap();
        let seen = seen.borrow();
        assert!(seen[0]["model"].is_null());
        assert!(seen[1]["model"].is_null());
        assert_eq!(
            seen[1]["tokens"],
            serde_json::json!({"input":null,"output":null,"cache_read":null,"cache_write":null})
        );
    }

    #[test]
    fn a_session_out_of_time_still_prints_its_end_line() {
        let tmp = tempfile::tempdir().unwrap();
        let (ev, seen) = events(Duration::ZERO);
        let mut late = task(tmp.path(), true);
        late.timeout = Duration::from_secs(1);
        late.events = Some(ev);
        streaming(tmp.path(), USED, "exec sleep 30")
            .task_run(&late)
            .unwrap_err();
        let seen = seen.borrow();
        assert_eq!(
            seen.iter()
                .map(|e| e["session"].clone())
                .collect::<Vec<_>>(),
            ["start", "end"]
        );
        assert_eq!(seen[1]["tokens"]["input"], 4);
    }

    #[test]
    fn a_session_that_cannot_start_still_prints_its_end_line() {
        let tmp = tempfile::tempdir().unwrap();
        let (ev, seen) = events(Duration::ZERO);
        let mut t = task(tmp.path(), true);
        t.events = Some(ev);
        let missing = Claude::with_program(tmp.path().join("nope"), crate::os::get());
        assert!(missing.task_run(&t).is_err());
        assert_eq!(seen.borrow().len(), 2);
        assert_eq!(seen.borrow()[1]["session"], "end");
    }

    #[test]
    fn a_usage_limit_session_prints_an_end_line_with_its_number() {
        let tmp = tempfile::tempdir().unwrap();
        let (ev, seen) = events(Duration::ZERO);
        let mut t = task(tmp.path(), true);
        t.events = Some(ev);
        let limit = r#"{"type":"result","is_error":true,"result":"Claude AI usage limit reached|1900000000"}"#;
        let err = streaming(tmp.path(), limit, "exit 1")
            .task_run(&t)
            .unwrap_err();
        assert!(err.downcast_ref::<UsageLimit>().is_some());
        let seen = seen.borrow();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[1]["session"], "end");
        assert_eq!(seen[1]["n"], 3);
        assert!(seen[1]["seconds"].is_u64());
    }

    #[test]
    fn each_retried_session_prints_its_own_lines_with_the_next_number() {
        let tmp = tempfile::tempdir().unwrap();
        let (ev, seen) = events(Duration::ZERO);
        let mut t = task(tmp.path(), true);
        t.events = Some(ev);
        flaky(tmp.path(), 1, "API Error: 529 Overloaded")
            .task_run(&t)
            .unwrap();
        let shown: Vec<_> = seen
            .borrow()
            .iter()
            .map(|e| format!("{} {}", e["session"], e["n"]))
            .collect();
        assert_eq!(
            shown,
            [r#""start" 3"#, r#""end" 3"#, r#""start" 4"#, r#""end" 4"#]
        );
    }

    #[test]
    fn a_kind_the_stream_does_not_report_is_null_in_the_end_line() {
        let tmp = tempfile::tempdir().unwrap();
        let (ev, seen) = events(Duration::ZERO);
        let mut t = task(tmp.path(), true);
        t.events = Some(ev);
        let partial = r#"{"type":"assistant","message":{"id":"a","usage":{"input_tokens":4,"output_tokens":2},"content":[]}}"#;
        streaming(tmp.path(), partial, "").task_run(&t).unwrap();
        assert_eq!(
            seen.borrow()[1]["tokens"],
            serde_json::json!({"input":4,"output":2,"cache_read":null,"cache_write":null})
        );
    }

    #[test]
    fn heartbeats_name_the_last_tool_and_stop_when_the_session_ends() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("claude");
        let line =
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash"}]}}"#;
        // The stand-in goes on only when the test has seen what it waits for: a heartbeat with no
        // tool, then one naming the tool the stand-in ran. No step depends on the clock.
        let dir = tmp.path().to_path_buf();
        crate::testutil::program_write(&path, format!(
                "#!/bin/sh\ncat >/dev/null\nwhile [ ! -e '{d}/go1' ]; do sleep 0.05; done\necho '{line}'\nwhile [ ! -e '{d}/go2' ]; do sleep 0.05; done\n",
                d = dir.display()
            ));
        let (ev, seen) = events_hooked(Duration::from_millis(100), move |e| {
            if e["heartbeat"] == "build" {
                let go = if e["last_tool"].is_null() {
                    "go1"
                } else {
                    "go2"
                };
                std::fs::write(dir.join(go), "").unwrap();
            }
        });
        let mut t = task(tmp.path(), true);
        t.events = Some(ev);
        Claude::with_program(path, crate::os::get())
            .task_run(&t)
            .unwrap();
        let seen = seen.borrow();
        let tools: Vec<_> = seen
            .iter()
            .filter(|e| e.get("heartbeat").is_some())
            .map(|e| e["last_tool"].clone())
            .collect();
        assert_eq!(tools.first().unwrap(), &serde_json::Value::Null);
        assert_eq!(tools.last().unwrap(), "Bash");
        assert_eq!(seen[0]["session"], "start");
        assert_eq!(seen.last().unwrap()["session"], "end");
    }

    const TOKEN: &str = "ns-session-0123";

    /// A saved session that ran `ns session start`, whose output held `token`.
    fn saved(token: &str) -> String {
        format!(
            "{}\n{}\n",
            r#"{"type":"assistant","message":{"id":"a","model":"claude-sonnet-5-5","content":[{"type":"tool_use","name":"Bash","input":{"command":"ns session start 5-build-1"}}],"usage":{"input_tokens":3,"output_tokens":4}}}"#,
            format_args!(
                r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","content":"token: {token}"}}]}}}}"#
            )
        )
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn finder(projects: &Path) -> Claude {
        Claude::new(crate::os::get()).with_projects(projects.to_path_buf())
    }

    #[test]
    fn the_subagent_session_that_holds_the_token_is_found_before_its_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path();
        let sub = p.join("-repo/abc/subagents/agent-1.jsonl");
        write(&sub, &saved(TOKEN));
        write(
            &p.join("-repo/abc.jsonl"),
            &format!("{}{}", saved(TOKEN), "{\"type\":\"user\"}\n"),
        );
        write(&p.join("-repo/other.jsonl"), &saved("ns-session-9999"));
        let found = finder(p)
            .transcript_find(TOKEN, SystemTime::UNIX_EPOCH)
            .unwrap();
        assert_eq!(found, Found::Transcript(saved(TOKEN).into_bytes()));
    }

    #[test]
    fn of_two_sessions_that_hold_the_token_the_one_written_last_is_found() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path();
        let old = p.join("-a/one.jsonl");
        write(&old, &saved(TOKEN));
        std::fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000))
            .unwrap();
        let new = format!("{}{}", saved(TOKEN), "{\"type\":\"user\"}\n");
        write(&p.join("-b/two.jsonl"), &new);
        let found = finder(p)
            .transcript_find(TOKEN, SystemTime::UNIX_EPOCH)
            .unwrap();
        assert_eq!(found, Found::Transcript(new.into_bytes()));
    }

    #[test]
    fn a_session_written_before_the_claim_is_not_looked_at() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("-a/one.jsonl");
        write(&path, &saved(TOKEN));
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000))
            .unwrap();
        let since = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000);
        assert_eq!(
            finder(tmp.path()).transcript_find(TOKEN, since).unwrap(),
            Found::Missing
        );
    }

    #[test]
    fn no_session_with_the_token_or_no_folder_is_missing() {
        let tmp = tempfile::tempdir().unwrap();
        write(&tmp.path().join("-a/one.jsonl"), &saved("ns-session-9999"));
        write(&tmp.path().join("-a/notes.txt"), TOKEN);
        let at = SystemTime::UNIX_EPOCH;
        assert_eq!(
            finder(tmp.path()).transcript_find(TOKEN, at).unwrap(),
            Found::Missing
        );
        let gone = tmp.path().join("gone");
        assert_eq!(
            finder(&gone).transcript_find(TOKEN, at).unwrap(),
            Found::Missing
        );
    }

    #[test]
    fn a_session_with_the_token_that_is_not_json_events_is_unreadable() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("-a/agent-1.jsonl");
        write(&path, &format!("garbled {TOKEN} text\n"));
        assert_eq!(
            finder(tmp.path())
                .transcript_find(TOKEN, SystemTime::UNIX_EPOCH)
                .unwrap(),
            Found::Unreadable(path)
        );
    }
}
