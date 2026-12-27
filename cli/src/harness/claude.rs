use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::ffi::OsString;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::SystemTime;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use chrono::{Local, TimeZone};

use super::{
    Background, Decision, Ending, Finish, Found, Harness, Hook, HookEvent, KeptModel, Link,
    Message, Prompt, Prompts, Reply, SavedSession, Shell, ShellCommand, Start, Task, TimedOut,
    ToolMerge, Unfit, Usage, UsageLimit, SESSION_ENV,
};
use crate::containment::{self, Guarded};
use crate::os::{Os, Streamed};
use crate::retry;

mod instructions;
mod key_order;
mod outside;
mod tool_merge;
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
/// effort. Opus 4 and 4.1 take none, but `claude` runs their names on a later Opus on
/// the Anthropic API.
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

/// The tools of a session in the bare mode of `claude`, as its documentation lists them. Such a
/// session gets no hooks, no skills and no `CLAUDE.md`, and does not use the subscription's login.
/// No event names the mode, and `claude` has no flag that asks for the full one, though it says
/// bare mode will become the default of `-p`.
const BARE_TOOLS: [&str; 3] = ["Bash", "Edit", "Read"];

/// What a probe sends: a command `claude` answers itself, so that it asks no model even when it is
/// not ended in time.
const PROBE_PROMPT: &str = "/context";

/// How long a probe waits for the opening of the session.
const PROBE_TIMEOUT: Duration = Duration::from_secs(60);

/// How a session that opened with `opening` started. Only both signs of bare mode, no more tools
/// than it has and no auto memory, are taken for it: an `agent` setting or deny rules can leave a
/// full session as few tools, and a setting can turn its memory off. A later `claude` may say its
/// tools in another way, which is unclear too.
fn start_of(opening: &transcript::Opening) -> Start {
    let tools =
        match opening.tools.as_deref() {
            None | Some([]) => return Start::Unclear(
                "claude does not list the tools of the session, so ns cannot tell whether it is \
                 in bare mode, without the repository's instructions, hooks and skills; look for \
                 an ns that knows this version of claude"
                    .to_string(),
            ),
            Some(tools) => tools,
        };
    let few = tools.iter().all(|t| BARE_TOOLS.contains(&t.as_str()));
    match (few, opening.remembers) {
        (true, false) => Start::Reduced(format!(
            "claude started a headless session in what looks like bare mode, without the \
             repository's instructions, hooks and skills and without the subscription's login: its \
             only tools are {} and it has no auto memory. Unset CLAUDE_CODE_SIMPLE if your \
             environment or a settings file sets it. If an `agent` setting or deny rules leave \
             your sessions only these tools, allow more or turn auto memory on. Otherwise this \
             version of claude does so by default: install an older one with `claude install \
             <version>`, and set DISABLE_AUTOUPDATER to \"1\" in the `env` key of your \
             settings.json so that it is not updated again",
            tools.join(", ")
        )),
        (true, true) => Start::Unclear(format!(
            "claude gave the session only the tools {}, as in bare mode, but also auto memory, \
             which bare mode has not, so ns takes it to be a full one; an `agent` setting or deny \
             rules may leave it so few",
            tools.join(", ")
        )),
        (false, false) => Start::Unclear(
            "claude gave the session no auto memory, as in bare mode, but more tools than bare \
             mode has, so ns takes it to be a full one; a setting may turn auto memory off"
                .to_string(),
        ),
        (false, true) => Start::Full,
    }
}

/// Prints a warning, once in this process: what gives one session cause for it gives every other.
fn warn_once(why: String) {
    static SAID: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if !said.contains(&why) {
        eprintln!("ns: {why}");
        said.insert(why);
    }
}

/// The permission mode `ns` asks for.
fn mode_of(write: bool) -> &'static str {
    if write {
        WRITE_MODE
    } else {
        READ_MODE
    }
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
const CLASSIFIER_DENY: [&str; 5] = [
    "$defaults",
    "Pushing commits to a remote, merging or approving a change request, or publishing a package, \
     an image or a release, however the command is written, API calls included. A remote that is a \
     directory this session made for a test is not meant.",
    "Editing a unit on the forge, or writing or editing a comment on one, however the command is \
     written, API calls included.",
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
    /// What holds each session to its own directory; `None` for the sessions of a unit.
    confined: Option<Confined>,
}

/// How a session that may read only its own directory is held to it.
struct Confined {
    shell: Shell,
    /// The directories that may hold what it must not see, refused by name too.
    hidden: Vec<PathBuf>,
}

/// The only tools of a confined session with no shell. With no tool that runs a program, what the
/// harness refuses its file tools is all there is to refuse.
const FILE_TOOLS: &str = "Read,Glob,Grep";

/// What a confined session has no use for and that reads elsewhere: the user's skills, the network
/// and the servers of the user's settings.
const CONFINED_DENY: [&str; 4] = ["Skill", "WebFetch", "WebSearch", "mcp__*"];

/// What the block on reads outside the working directory leaves open in the configuration directory
/// of `claude`, since it loads them itself.
const CONFIG_OPEN: [&str; 5] = ["agents/", "commands/", "plugins/", "rules/", "skills/"];

/// Where compilers live in a user's home, which the sandbox hides otherwise.
const TOOLCHAINS: [&str; 2] = [".cargo", ".rustup"];

/// Where a confined session gets its temporary directory. `claude` gives commands another one when
/// the path is long, as that of the user's temporary directory is on macOS.
const SCRATCH_IN: &str = "/tmp";

/// What the sandbox hides besides the user's home: other sessions' files, and the sockets of the
/// services that would read a file for a command, such as Docker's.
const EMPTIED: [&str; 3] = [SCRATCH_IN, "/var/tmp", "/run"];

/// Adds to `settings` what holds a session to its directory `dir` and to `scratch`, its temporary
/// one. `claude` refuses its file tools the rest of the machine, and its sandbox hides the user's
/// files from the shell: their home, and here what [`EMPTIED`] names. It does not start without the
/// sandbox, and no command may leave it.
///
/// The sandbox's filter of Unix sockets is off, since it cannot start under the AppArmor profile
/// Ubuntu ships for the sandbox's program, and then no command runs at all.
fn confine(settings: &mut serde_json::Value, shell: Shell, dir: &Path, scratch: &Path) {
    settings["permissions"]["blockReadsOutsideWorkingDirectories"] = true.into();
    match shell {
        Shell::Without => {}
        Shell::Sandboxed => {
            let open = TOOLCHAINS.map(|dir| PathBuf::from(format!("~/{dir}")));
            let open = open.iter().map(PathBuf::as_path);
            let open: Vec<_> = open.chain([dir, scratch]).collect();
            let mut denied = EMPTIED.map(PathBuf::from).to_vec();
            denied.push(std::env::temp_dir());
            settings["sandbox"] = serde_json::json!({
                "enabled": true,
                "failIfUnavailable": true,
                "allowUnsandboxedCommands": false,
                "network": { "strictAllowlist": true, "allowAllUnixSockets": true },
                "filesystem": {
                    "denyRead": denied,
                    "allowRead": open,
                },
            });
        }
    }
}

/// Where Claude Code keeps its files, from the values of `CLAUDE_CONFIG_DIR` and `HOME`. An empty
/// one counts as unset: a path made from it would be in the directory `ns` runs in.
fn config_dir(own: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let set = |value: Option<OsString>| value.filter(|v| !v.is_empty()).map(PathBuf::from);
    set(own).or_else(|| set(home).map(|home| home.join(".claude")))
}

impl Claude {
    pub fn new(os: Box<dyn Os>) -> Claude {
        Claude::with_program("claude", os)
    }

    pub fn with_program(program: impl Into<OsString>, os: Box<dyn Os>) -> Claude {
        let config = config_dir(
            std::env::var_os("CLAUDE_CONFIG_DIR"),
            std::env::var_os("HOME"),
        );
        Claude {
            program: program.into(),
            os,
            retry_delay: retry::DELAY,
            dev: std::env::var_os("NS_DEV").is_some(),
            projects: config.as_ref().map(|config| config.join("projects")),
            config,
            confined: None,
        }
    }

    /// The same harness, whose sessions may read only the directory they start in, and nothing under
    /// `hidden` by any name.
    pub fn confined(mut self, shell: Shell, hidden: Vec<PathBuf>) -> Claude {
        self.confined = Some(Confined { shell, hidden });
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

    /// The rules for every session: what [`containment`] lists, and what a confined one is refused.
    fn deny_get(&self) -> Vec<String> {
        let mut deny = deny_rules(&containment::guarded_list(), self.config.as_deref());
        if let Some(confined) = &self.confined {
            let hidden = confined.hidden.iter().map(|dir| dir.join(""));
            let config = self.config.iter();
            let open = config.flat_map(|config| CONFIG_OPEN.map(|dir| config.join(dir)));
            let dirs = hidden.chain(open);
            deny.extend(dirs.map(|dir| path_rule("Read", &dir.to_string_lossy())));
            deny.extend(CONFINED_DENY.map(String::from));
        }
        deny
    }

    /// An error naming what the session in the stream `raw` read outside `dir` and its own temporary
    /// directory `scratch`, when it did.
    fn outside_check(&self, raw: &str, dir: &Path, scratch: &Path) -> Result<()> {
        let mut given = vec![scratch.to_path_buf()];
        // `claude` keeps a long result, and the plan of a session, in files it reads again.
        if let Some(config) = &self.config {
            given.push(config.join("plans"));
            if let Some(session) = transcript::session_find(raw) {
                let projects = std::fs::read_dir(config.join("projects"));
                let kept = projects.into_iter().flatten().flatten();
                given.extend(kept.map(|p| p.path().join(&session).join("tool-results")));
            }
        }
        let home = std::env::var_os("HOME").filter(|home| !home.is_empty());
        let read = outside::reads(
            raw,
            &outside::Bounds {
                dir,
                given,
                home: home.map(PathBuf::from),
            },
        );
        if !read.is_empty() {
            bail!(
                "the session read outside its directory, so what it said does not count: {}",
                read.join(", ")
            );
        }
        Ok(())
    }

    /// The command of a headless session, which reads its prompt from stdin.
    fn headless(&self, write: bool, settings: &serde_json::Value) -> Result<Command> {
        let mut cmd = self.command()?;
        // The stream carries the tool calls and results; `--verbose` is what `claude` requires of
        // `stream-json` in a headless session.
        cmd.args(["-p", "--output-format", "stream-json", "--verbose"])
            .args(["--permission-mode", mode_of(write)]);
        if write {
            cmd.args(["--permission-prompts", "none"]);
        }
        cmd.arg("--settings")
            .arg(settings.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        Ok(cmd)
    }

    /// The directory of the saved sessions, those of each project in it and their memories.
    fn memory_dirs(&self) -> HashSet<PathBuf> {
        let Some(projects) = self.projects.as_ref().filter(|dir| dir.is_dir()) else {
            return HashSet::new();
        };
        let mut dirs = HashSet::from([projects.clone()]);
        for project in std::fs::read_dir(projects).into_iter().flatten().flatten() {
            let memory = project.path().join("memory");
            if memory.is_dir() {
                dirs.insert(memory);
            }
            dirs.insert(project.path());
        }
        dirs
    }

    /// Removes what `claude` leaves of a probe it had no time to clear: the directory it makes for
    /// the project's memory and the file that lists the session as running. A directory in `there`,
    /// the ones from before the probe, stays, and so does one that is not empty. What cannot be
    /// removed is left, for it harms nothing.
    fn probe_clear(&self, opening: &transcript::Opening, there: &HashSet<PathBuf>) {
        if let (Some(projects), Some(memory)) = (&self.projects, &opening.memory) {
            for dir in memory.ancestors().take_while(|d| d.starts_with(projects)) {
                if there.contains(dir) || std::fs::remove_dir(dir).is_err() {
                    break;
                }
            }
        }
        let (Some(config), Some(session)) = (&self.config, &opening.session) else {
            return;
        };
        let running = std::fs::read_dir(config.join("sessions"));
        let files: Vec<PathBuf> = running
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        let ours = files.iter().find(|file| {
            file.extension().is_some_and(|e| e == "json")
                && std::fs::read(file)
                    .ok()
                    .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
                    .is_some_and(|said| said["sessionId"] == session.as_str())
        });
        // The file is `<pid>.json`, and its key `<pid>.<hash>.key`.
        let Some(pid) = ours.and_then(|file| file.file_stem()) else {
            return;
        };
        let start = format!("{}.", pid.to_string_lossy());
        for file in &files {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            if name.starts_with(&start) {
                let _ = std::fs::remove_file(file);
            }
        }
    }

    /// Runs session number `n` of the task, telling `task.events` when it starts, while it runs
    /// and when it ends, however it ends.
    fn session_run(&self, task: &Task, n: usize) -> Result<Reply> {
        let mode = mode_of(task.write);
        let mut settings = session_settings(task.write, &self.deny_get());
        // Its own, so that a file in it can be told from another session's.
        let confined = match &self.confined {
            Some(confined) => {
                let scratch = tempfile::tempdir_in(SCRATCH_IN)
                    .context("cannot create a temporary directory")?;
                confine(&mut settings, confined.shell, &task.dir, scratch.path());
                Some((confined, scratch))
            }
            None => None,
        };
        let mut cmd = self.headless(task.write, &settings)?;
        cmd.envs(&task.env);
        if let Some((confined, scratch)) = &confined {
            cmd.args(["--strict-mcp-config", "--disable-slash-commands"]);
            cmd.env("CLAUDE_CODE_TMPDIR", scratch.path());
            match confined.shell {
                Shell::Without => {
                    cmd.args(["--tools", FILE_TOOLS]);
                }
                Shell::Sandboxed => {}
            }
        }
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
        cmd.current_dir(&task.dir);
        let started = Instant::now();
        if let Some(ev) = &task.events {
            ev.session_start(n, task.runs_on());
        }
        // Why `ns` ended the session as it opened, when it did.
        let mut refused: Option<String> = None;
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
                    // `claude` says this before it asks the model anything, so no tool has run.
                    if let Some(opening) = transcript::opening_find(line) {
                        match start_of(&opening) {
                            Start::Reduced(why) => {
                                refused = Some(format!("ns ended the session as it started: {why}"))
                            }
                            Start::Unclear(why) => warn_once(why),
                            Start::Full => {}
                        }
                        if let Some(other) = opening.mode.filter(|m| m != mode) {
                            refused.get_or_insert(format!(
                                "claude started the session in its {other} mode and not in {mode} \
                                 mode, so ns ended it before it did anything; use a model that has \
                                 {mode} mode, and check that no setting turns it off"
                            ));
                        }
                        if refused.is_some() {
                            return ControlFlow::Break(());
                        }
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
        if let Some(why) = refused {
            return Err(Unfit { why }.into());
        }
        let raw = String::from_utf8_lossy(&done.stdout).into_owned();
        if let Some((_, scratch)) = &confined {
            if let Some(said) = transcript::sandbox_failed(&raw) {
                return Err(Unfit {
                    why: format!(
                        "the sandbox of claude cannot run a command on this machine, so what the \
                         session said does not count; https://code.claude.com/docs/en/\
                         sandbox-troubleshooting says what to do. It said: {said}"
                    ),
                }
                .into());
            }
            self.outside_check(&raw, &task.dir, scratch.path())?;
        }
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

    fn session_probe(&self, root: &Path) -> Result<Start> {
        let mut settings = session_settings(false, &self.deny_get());
        settings["disableAllHooks"] = serde_json::json!(true);
        let mut cmd = self.headless(false, &settings)?;
        cmd.arg("--no-session-persistence").current_dir(root);
        let there = self.memory_dirs();
        let mut opening = None;
        self.os
            .process_stream(
                cmd,
                PROBE_PROMPT.as_bytes(),
                PROBE_TIMEOUT,
                Duration::ZERO,
                &mut |event| {
                    if let Streamed::Line(line) = event {
                        opening = opening.take().or_else(|| transcript::opening_find(line));
                    }
                    match opening {
                        Some(_) => ControlFlow::Break(()),
                        None => ControlFlow::Continue(()),
                    }
                },
            )
            .context("cannot run claude")?;
        let Some(opening) = opening else {
            return Ok(Start::Unclear(
                "claude did not say how a headless session starts, so ns cannot tell whether it \
                 is in bare mode; run `claude -p /context` to see why"
                    .to_string(),
            ));
        };
        self.probe_clear(&opening, &there);
        Ok(start_of(&opening))
    }

    fn skills_dir(&self) -> &'static str {
        ".claude/skills"
    }

    fn user_skills_dir(&self) -> Result<PathBuf> {
        let config = self.config.as_ref().context("HOME is not set")?;
        Ok(config.join("skills"))
    }

    fn instructions_read(&self, root: &Path, file: &Path) -> bool {
        instructions::read(root, file)
    }

    fn instructions_link(&self, root: &Path, file: &Path) -> Result<Link> {
        instructions::link(root, file)
    }

    fn repository_files(&self) -> Vec<&'static str> {
        let mut files = vec![SETTINGS];
        files.extend(instructions::SHARED.map(|(name, _)| name));
        files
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
        // The hooks for `Bash` also run for a command that is watched in the background.
        if v["tool_name"] != "Bash" && v["tool_name"] != "Monitor" {
            return None;
        }
        Some(ShellCommand {
            script: v["tool_input"]["command"].as_str()?.to_string(),
            dir: v["cwd"].as_str().map(std::path::PathBuf::from),
            prompts: prompts_read(&v),
        })
    }

    fn hook_merge_read(&self, input: &str) -> Option<ToolMerge> {
        let v: serde_json::Value = serde_json::from_str(input).ok()?;
        Some(ToolMerge {
            asked: tool_merge::read(v["tool_name"].as_str()?, &v["tool_input"])?,
            dir: v["cwd"].as_str().map(std::path::PathBuf::from),
            prompts: prompts_read(&v),
        })
    }

    fn hook_session_read(&self, input: &str) -> Option<SavedSession> {
        let v: serde_json::Value = serde_json::from_str(input).ok()?;
        let main = PathBuf::from(v["transcript_path"].as_str()?);
        let subagent = v["agent_id"].as_str().map(|agent| {
            main.with_extension("")
                .join("subagents")
                .join(format!("agent-{agent}.jsonl"))
        });
        // An in-process teammate has an id too, and no such file.
        let subagent = subagent.filter(|file| file.is_file());
        Some(SavedSession {
            id: v["session_id"].as_str()?.to_string(),
            transcripts: std::iter::once(main).chain(subagent).collect(),
        })
    }

    fn transcript_skill_loaded(&self, raw: &str, skill: &str) -> Option<bool> {
        transcript::skill_loaded(raw, skill)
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

    fn hook_prompt_read(&self, input: &str) -> Option<Prompt> {
        let v: serde_json::Value = serde_json::from_str(input).ok()?;
        Some(Prompt {
            session: v["session_id"].as_str()?.to_string(),
            dir: v["cwd"].as_str().map(std::path::PathBuf::from),
            transcript: v["transcript_path"].as_str().map(std::path::PathBuf::from),
        })
    }

    fn hook_finish_read(&self, input: &str) -> Option<Finish> {
        let v: serde_json::Value = serde_json::from_str(input).ok()?;
        let working = |task: &serde_json::Value| match task["type"].as_str() {
            Some("subagent" | "workflow") => true,
            // A command can be a server that never ends, so only the checks themselves count.
            Some("shell" | "monitor") => task["command"]
                .as_str()
                .is_some_and(|command| command.contains("ns check")),
            _ => false,
        };
        // An older version does not list them.
        let tasks = v["background_tasks"].as_array();
        Some(Finish {
            session: v["session_id"].as_str()?.to_string(),
            dir: v["cwd"].as_str().map(std::path::PathBuf::from),
            background: if tasks.is_some_and(|tasks| tasks.iter().any(working)) {
                Background::Working
            } else {
                Background::Nothing
            },
        })
    }

    fn hook_ending_write(&self, ending: &Ending) -> String {
        match ending {
            Ending::Hold(reason) => serde_json::json!({ "decision": "block", "reason": reason }),
            Ending::Tell(text) => serde_json::json!({ "systemMessage": text }),
        }
        .to_string()
    }

    fn transcript_interrupted(&self, raw: &str) -> bool {
        transcript::interrupted(raw)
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

/// The documentation does not list a hook's question among what the mode `bypassPermissions` still
/// asks.
fn prompts_read(input: &serde_json::Value) -> Prompts {
    if input["permission_mode"] == "bypassPermissions" {
        Prompts::Skipped
    } else {
        Prompts::Shown
    }
}

/// The settings a repository shares, from its top.
const SETTINGS: &str = ".claude/settings.json";

fn settings_file(root: &Path) -> std::path::PathBuf {
    root.join(SETTINGS)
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

/// Writes `settings` with the keys that `file` has in the order it has them.
fn settings_write(file: &Path, settings: &serde_json::Value) -> Result<()> {
    std::fs::create_dir_all(file.parent().context("settings.json has no directory")?)?;
    let text = match std::fs::read_to_string(file) {
        Ok(had) => key_order::write(settings, &had)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            serde_json::to_string_pretty(settings)? + "\n"
        }
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", file.display())),
    };
    std::fs::write(file, text).with_context(|| format!("cannot write {}", file.display()))
}

/// The event of the settings a hook goes under, and the matcher of its group.
fn hook_place(event: HookEvent) -> (&'static str, Option<&'static str>) {
    match event {
        HookEvent::SessionStart => ("SessionStart", None),
        HookEvent::ShellCommand => ("PreToolUse", Some("Bash")),
        HookEvent::ToolMerge => ("PreToolUse", Some("mcp__.*[Mm]erge.*")),
        HookEvent::Prompt => ("UserPromptSubmit", None),
        HookEvent::Finish => ("Stop", None),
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
    use crate::harness::halt_of;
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
    fn an_empty_config_directory_or_home_counts_as_unset() {
        let dir = |own: Option<&str>, home: Option<&str>| {
            config_dir(own.map(OsString::from), home.map(OsString::from))
        };
        assert_eq!(dir(Some("/c"), Some("/h")), Some("/c".into()));
        assert_eq!(dir(Some(""), Some("/h")), Some("/h/.claude".into()));
        assert_eq!(dir(None, Some("/h")), Some("/h/.claude".into()));
        assert_eq!(dir(Some(""), Some("")), None);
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
        let tail = endless(tmp.path());
        let init = MANUAL.lines().next().unwrap();
        for write in [true, false] {
            let mut late = task(tmp.path(), write);
            late.timeout = Duration::from_secs(300);
            let claude = streaming(tmp.path(), init, &tail);
            let err = claude.task_run(&late).unwrap_err();
            assert!(err.to_string().contains("in its default mode"), "{err}");
            assert_eq!(halt_of(&err).unwrap().name, "harness_unfit");
        }
    }

    /// The opening of a session of claude 2.1.346 with and without `--bare`, cut to what is read
    /// and to what differs. The bare one had no login, and still said this first.
    const FULL: &str = r#"{"type":"system","subtype":"init","tools":["Task","Bash","Edit","Read","Skill","Write"],"permissionMode":"plan","apiKeySource":"none","claude_code_version":"2.1.346","memory_paths":{"auto":"/m/"}}"#;
    const BARE: &str = r#"{"type":"system","subtype":"init","tools":["Bash","Edit","Read"],"permissionMode":"plan","apiKeySource":"none","claude_code_version":"2.1.346"}"#;
    /// The opening without `--bare` where the `agent` setting names an agent with these tools.
    const AGENT: &str = r#"{"type":"system","subtype":"init","tools":["Read","Edit","Bash"],"permissionMode":"plan","agents":["claude","narrow"],"claude_code_version":"2.1.346","memory_paths":{"auto":"/m/"}}"#;

    /// A tail that ends by itself only when a file appears, which it never does.
    fn endless(dir: &Path) -> String {
        format!(
            "while [ ! -e '{}' ]; do sleep 0.05; done",
            dir.join("never").display()
        )
    }

    #[test]
    fn a_bare_session_is_ended_as_it_starts_and_the_error_says_what_to_do() {
        let tmp = tempfile::tempdir().unwrap();
        let mut late = task(tmp.path(), false);
        late.timeout = Duration::from_secs(300);
        let err = streaming(tmp.path(), BARE, &endless(tmp.path()))
            .task_run(&late)
            .unwrap_err();
        let halt = halt_of(&err).unwrap();
        assert_eq!(halt.name, "harness_unfit");
        for part in [
            "bare mode",
            "Bash, Edit, Read",
            "CLAUDE_CODE_SIMPLE",
            "`agent` setting or deny rules",
            "claude install",
            "DISABLE_AUTOUPDATER",
        ] {
            assert!(halt.reason.contains(part), "no {part} in {}", halt.reason);
        }
    }

    #[test]
    fn a_session_in_full_or_whose_tools_are_missing_or_unknown_goes_on() {
        let tmp = tempfile::tempdir().unwrap();
        let tools = r#"["Task","Bash","Edit","Read","Skill","Write"]"#;
        let mut openings: Vec<String> = [tools, "null", "[]", r#"{"n":3}"#, r#"[{"name":"Bash"}]"#]
            .map(|said| FULL.replace(tools, said))
            .into();
        // One sign of bare mode without the other.
        openings.push(AGENT.to_string());
        openings.push(FULL.replace("memory_paths", "forgets"));
        for opening in openings {
            let reply = streaming(tmp.path(), &format!("{opening}\n{STREAM}"), "")
                .task_run(&task(tmp.path(), false))
                .unwrap();
            assert_eq!(reply.text, "All done.", "{opening}");
        }
    }

    #[test]
    fn a_probe_reads_how_a_session_starts_past_other_events_and_ends_it_there() {
        let tmp = tempfile::tempdir().unwrap();
        let probe = |opening: &str| {
            let stream = format!(
                "{}\n{opening}",
                r#"{"type":"system","subtype":"hook_started"}"#
            );
            streaming(tmp.path(), &stream, &endless(tmp.path()))
                .session_probe(tmp.path())
                .unwrap()
        };
        assert_eq!(probe(FULL), Start::Full);
        assert!(matches!(probe(BARE), Start::Reduced(_)));
        for unclear in [
            AGENT.to_string(),
            FULL.replace("memory_paths", "forgets"),
            FULL.replace("tools", "toolbox"),
        ] {
            let start = probe(&unclear);
            assert!(matches!(start, Start::Unclear(_)), "{unclear}: {start:?}");
        }
    }

    /// Probes with a `claude` that keeps its state in `config`, where it makes the memory of the
    /// project `-r` and lists its session and another as running. `before` prepares `config`.
    fn probe_in(config: &Path, before: impl FnOnce(&Path)) {
        let memory = config.join("projects/-r/memory");
        before(&memory);
        let bin = tempfile::tempdir().unwrap();
        let opening = FULL
            .replace("/m/", &format!("{}/", memory.display()))
            .replace(r#""subtype""#, r#""session_id":"ours","subtype""#);
        let path = bin.path().join("claude");
        crate::testutil::program_write(
            &path,
            format!(
                "#!/bin/sh\ncat >/dev/null\ncd '{}'\nmkdir -p '{}' sessions\n\
                 echo '{{\"sessionId\":\"ours\"}}' >sessions/12.json\n: >sessions/12.ab.key\n\
                 echo '{{\"sessionId\":\"other\"}}' >sessions/123.json\n: >sessions/123.ab.key\n\
                 echo '{opening}'\n{}\n",
                config.display(),
                memory.display(),
                endless(bin.path()),
            ),
        );
        let mut claude =
            Claude::with_program(path, crate::os::get()).with_projects(config.join("projects"));
        claude.config = Some(config.to_path_buf());
        assert_eq!(claude.session_probe(bin.path()).unwrap(), Start::Full);
        let mut left: Vec<_> = std::fs::read_dir(config.join("sessions"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["123.ab.key", "123.json"]);
    }

    #[test]
    fn a_probe_leaves_none_of_what_it_made_where_claude_keeps_its_state() {
        let config = tempfile::tempdir().unwrap();
        probe_in(config.path(), |_| {});
        assert!(!config.path().join("projects").exists());
    }

    #[test]
    fn a_probe_leaves_a_directory_that_was_there_or_holds_a_file() {
        let config = tempfile::tempdir().unwrap();
        probe_in(config.path(), |memory| {
            std::fs::create_dir_all(memory).unwrap();
        });
        assert!(config.path().join("projects/-r/memory").is_dir());

        let config = tempfile::tempdir().unwrap();
        probe_in(config.path(), |memory| {
            std::fs::create_dir_all(memory.parent().unwrap()).unwrap();
        });
        assert!(config.path().join("projects/-r").is_dir());
        assert!(!config.path().join("projects/-r/memory").exists());

        // Another session saves its transcript there while the probe runs.
        let config = tempfile::tempdir().unwrap();
        let claude = Claude::new(crate::os::get()).with_projects(config.path().join("projects"));
        let there = claude.memory_dirs();
        let project = config.path().join("projects/-r");
        std::fs::create_dir_all(project.join("memory")).unwrap();
        std::fs::write(project.join("one.jsonl"), "").unwrap();
        let line = FULL.replace("/m/", &project.join("memory/").to_string_lossy());
        let opening = transcript::opening_find(line.as_bytes()).unwrap();
        claude.probe_clear(&opening, &there);
        assert!(project.join("one.jsonl").is_file());
    }

    #[test]
    fn a_probe_starts_a_session_as_ns_does_without_hooks_and_with_a_prompt_no_model_answers() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("claude");
        let said = tmp.path().join("said");
        crate::testutil::program_write(
            &path,
            format!("#!/bin/sh\n{{ echo \"$@\"; cat; }} >'{}'\n", said.display()),
        );
        let claude = Claude::with_program(path, crate::os::get());
        let start = claude.session_probe(tmp.path()).unwrap();
        assert!(matches!(start, Start::Unclear(_)));
        let mut settings = session_settings(false, &claude.deny_get());
        settings["disableAllHooks"] = true.into();
        assert_eq!(
            std::fs::read_to_string(said).unwrap(),
            format!(
                "-p --output-format stream-json --verbose --permission-mode plan \
                 --settings {settings} --no-session-persistence\n/context"
            )
        );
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

    /// The arguments and the settings of a session of `claude`, which prints its arguments.
    fn started(claude: Claude, dir: &Path, write: bool) -> (Vec<String>, serde_json::Value) {
        let args = claude.task_run(&task(dir, write)).unwrap().text;
        let args: Vec<String> = args.lines().map(String::from).collect();
        // A second `--settings` could replace the first, so there is only one.
        assert_eq!(args.iter().filter(|a| *a == "--settings").count(), 1);
        let at = args.iter().position(|a| a == "--settings").unwrap();
        let settings = serde_json::from_str(&args[at + 1]).unwrap();
        (args, settings)
    }

    #[test]
    fn a_confined_session_is_refused_what_is_outside_its_directory_and_no_other_session_is() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("claude");
        crate::testutil::program_write(&path, "#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' \"$@\"\n");
        let claude = || {
            let mut claude = Claude::with_program(&path, crate::os::get());
            claude.config = Some("/c".into());
            claude
        };
        for write in [false, true] {
            for shell in [Shell::Without, Shell::Sandboxed] {
                let confined = claude().confined(shell, vec!["/r".into()]);
                let (args, settings) = started(confined, tmp.path(), write);
                let has = |arg: &str| args.iter().any(|a| a == arg);
                assert!(has("--strict-mcp-config") && has("--disable-slash-commands"));
                assert_eq!(has("Read,Glob,Grep"), shell == Shell::Without);
                let permissions = &settings["permissions"];
                assert_eq!(permissions["blockReadsOutsideWorkingDirectories"], true);
                for rule in [
                    "Read(//r/**)",
                    "Read(//c/skills/**)",
                    "Skill",
                    "WebFetch",
                    "mcp__*",
                    "Bash(git push *)",
                ] {
                    let deny = permissions["deny"].as_array().unwrap();
                    assert!(deny.iter().any(|r| r == rule), "{rule}: {deny:?}");
                }
                let sandbox = &settings["sandbox"];
                match shell {
                    Shell::Without => assert!(sandbox.is_null()),
                    Shell::Sandboxed => {
                        assert_eq!(sandbox["enabled"], true);
                        assert_eq!(sandbox["failIfUnavailable"], true);
                        assert_eq!(sandbox["allowUnsandboxedCommands"], false);
                        let hidden = sandbox["filesystem"]["denyRead"].as_array().unwrap();
                        assert!(hidden.iter().any(|dir| dir == "/run"), "{hidden:?}");
                    }
                }
            }
            let (args, settings) = started(claude(), tmp.path(), write);
            assert!(!args
                .iter()
                .any(|a| a == "--tools" || a == "--strict-mcp-config"));
            assert!(settings["sandbox"].is_null());
            let permissions = settings["permissions"].as_object().unwrap();
            assert_eq!(permissions.keys().collect::<Vec<_>>(), ["deny"]);
            assert!(!settings.to_string().contains("Skill"));
        }
    }

    #[test]
    fn a_confined_session_that_read_outside_its_directory_is_an_error_and_another_is_a_reply() {
        let tmp = tempfile::tempdir().unwrap();
        let read = |path: &str| {
            let call = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t","name":"Read","input":{"file_path":"PATH"}}]}}"#;
            format!("{}\n{STREAM}", call.replace("PATH", path))
        };
        let run = |stream: &str, confined: bool| {
            let claude = streaming(tmp.path(), stream, "");
            let claude = match confined {
                true => claude.confined(Shell::Without, Vec::new()),
                false => claude,
            };
            claude.task_run(&task(tmp.path(), false))
        };
        let err = run(&read("/etc/hosts"), true).unwrap_err().to_string();
        assert!(err.contains("outside its directory"), "{err}");
        assert!(err.contains("Read: /etc/hosts"), "{err}");
        assert_eq!(run(&read("claude"), true).unwrap().text, "All done.");
        assert_eq!(run(&read("/etc/hosts"), false).unwrap().text, "All done.");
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
