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
    Background, Decision, Ending, Finish, Found, Given, Harness, Hook, HookEvent, KeptModel, Link,
    Message, Prompt, Prompts, Reply, SavedSession, ShellCommand, Start, Task, TimedOut, ToolMerge,
    Unfit, Usage, UsageLimit, Writes, SESSION_ENV,
};
use crate::containment::{self, Guarded};
use crate::os::{Os, Streamed};
use crate::{leftover, loose, retry};

use settings::{
    AutoMode, Permissions, Sandbox, SandboxFilesystem, SandboxNetwork, SessionSettings, Settings,
};
use written::{BackgroundKind, BackgroundTask, HookInput, RunningSession, ToolInput};

mod instructions;
mod key_order;
mod outside;
mod settings;
mod tool_merge;
mod tool_post;
mod transcript;
mod written;

const TRANSIENT: [&str; 7] = [
    "overloaded",
    "rate limit",
    "api error: 5",
    "api error: 429",
    "econnreset",
    "etimedout",
    "socket hang up",
];

/// From the installed `claude` CLI (2.1.321), which holds these phrases, and Claude Code's
/// documentation of its usage limits, not from a real limit: one, once seen, replaces the fixtures
/// in the tests.
const USAGE_LIMIT: [&str; 6] = [
    "usage limit reached",
    "usage limit has been reached",
    "reached your usage limit",
    "reached your weekly usage limit",
    "hit your usage limit",
    "hit your limit",
];

/// An older `claude` gives the reset in its text, `Claude AI usage limit reached|<epoch>`, and a
/// newer one in the stream. A text with only a clock time, such as "resets 3pm", has none that can
/// be read.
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
            .filter_map(loose::parse::<written::Event>)
            .filter(|event| event.kind == Some(written::EventKind::RateLimitEvent))
            .filter_map(|event| event.rate_limit_info)
            .filter(|limit| limit.status.as_deref() == Some("rejected"))
            .filter_map(|limit| limit.resets_at)
            .next_back()
    };
    let resets = from_text
        .or_else(from_stream)
        .map(|n| if n > 100_000_000_000 { n / 1000 } else { n })
        .and_then(|secs| Local.timestamp_opt(secs, 0).single());
    Some(UsageLimit { resets })
}

/// A classifier reviews what no rule decides, and what it blocks is refused, never asked, so the
/// session goes on. `claude` starts in another mode without failing when the model or a setting
/// does not allow this one.
const WRITE_MODE: &str = "auto";

const READ_MODE: &str = "plan";

const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

const EFFORT_ENV: &str = "CLAUDE_CODE_EFFORT_LEVEL";

/// From Claude Code's pages `model-config` and `env-vars` and the API's page on effort. Every other
/// name passes, and `claude` decides what it runs at. Opus 4 and 4.1 take none, but `claude` runs
/// their names on a later Opus on the Anthropic API.
const EFFORTS_LIMITED: [(&str, &[&str]); 5] = [
    ("claude-opus-4-6", &["low", "medium", "high", "max"]),
    ("claude-sonnet-4-6", &["low", "medium", "high", "max"]),
    ("claude-opus-4-5", &["low", "medium", "high"]),
    ("claude-sonnet-4-5", &[]),
    ("claude-haiku-4-5", &[]),
];

/// A provider's name can have a prefix and a suffix: `us.anthropic.claude-opus-4-6-v1`.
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

/// As the documentation of `claude` lists them. Such a session gets no hooks, no skills and no
/// `CLAUDE.md`, and does not use the subscription's login. No event names the mode, and no flag
/// asks for the full one, though `claude` says bare mode will become the default of `-p`.
const BARE_TOOLS: [&str; 3] = ["Bash", "Edit", "Read"];

/// `claude` answers this itself, so a probe asks no model even when it is not ended in time.
const PROBE_PROMPT: &str = "/context";

const PROBE_TIMEOUT: Duration = Duration::from_mins(1);

/// Only both signs together are taken for bare mode: an `agent` setting or deny rules can leave a
/// full session as few tools, and a setting can turn its memory off.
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

fn warn_once(why: String) {
    static SAID: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let mut said = SAID
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !said.contains(&why) {
        eprintln!("ns: {why}");
        said.insert(why);
    }
}

fn mode_of(writes: Writes) -> &'static str {
    match writes {
        Writes::Nothing => READ_MODE,
        Writes::Copy | Writes::Workspace => WRITE_MODE,
    }
}

const LOGIN_FILE: &str = ".credentials.json";

/// `$defaults` stands for the classifier's own rules, which would block work on a commit an earlier
/// session made and `ns` may have pushed.
const CLASSIFIER_ALLOW: [&str; 2] = [
    "$defaults",
    "Amending, squashing or rebasing the commits of the branch checked out in the working \
     directory, pushed or not: the branch belongs to this work alone.",
];

/// No wording of the task lets these through. They cover the other ways to write a command that the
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

/// The settings write a path from the root of the filesystem with two slashes.
fn path_rule(tool: &str, path: &str) -> String {
    let root = if path.starts_with('/') { "/" } else { "" };
    let all = if path.ends_with('/') { "**" } else { "" };
    format!("{tool}({root}{path}{all})")
}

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

/// The deny rules hold in every permission mode, and the classifier reviews commands in both that
/// `ns` asks for. `classifyAllShell` suspends the user's own allow rules for shell commands: they
/// were made for a session they watch, and a command one of them matches is not reviewed.
fn session_settings(writes: Writes, deny: Vec<String>) -> SessionSettings {
    SessionSettings {
        permissions: Permissions {
            deny,
            block_reads_outside_working_directories: None,
            block_writes_outside_working_directories: None,
        },
        auto_mode: AutoMode {
            classify_all_shell: true,
            hard_deny: &CLASSIFIER_DENY,
            allow: (writes == Writes::Workspace).then_some(&CLASSIFIER_ALLOW),
        },
        sandbox: None,
        disable_all_hooks: None,
    }
}

pub struct Claude {
    program: OsString,
    os: Box<dyn Os>,
    retry_delay: Duration,
    dev: bool,
    config: Option<PathBuf>,
    projects: Option<PathBuf>,
    confined: Option<Confined>,
}

struct Confined {
    given: Given,
    hidden: Vec<PathBuf>,
}

/// For a session with no shell. With no tool that runs a program, what the harness refuses its file
/// tools is all there is to refuse.
const FILE_TOOLS: &str = "Read,Glob,Grep";

/// What reads elsewhere.
const CONFINED_DENY: [&str; 3] = ["WebFetch", "WebSearch", "mcp__*"];

/// What the block on reads outside the working directory leaves open in the configuration directory
/// of `claude`, since it loads them itself.
const CONFIG_OPEN: [&str; 5] = ["agents/", "commands/", "plugins/", "rules/", "skills/"];

/// Where compilers live in a user's home, which the sandbox hides otherwise.
const TOOLCHAINS: [&str; 2] = [".cargo", ".rustup"];

/// `claude` gives commands another temporary directory when the path is long, as that of the user's
/// is on macOS.
const SCRATCH_IN: &str = "/tmp";

/// What of the top of the filesystem the shell of a confined session can read, where Linux keeps
/// programs and their settings. All the rest is hidden, for a project can be anywhere in it.
const SYSTEM: [&str; 10] = [
    "bin", "dev", "etc", "gnu", "nix", "opt", "proc", "sbin", "sys", "usr",
];

/// Those a Linux distribution adds to, such as `lib64`.
const LIBRARIES: &str = "lib";

fn hidden_list(top: &Path) -> Result<Vec<PathBuf>> {
    let mut hidden = Vec::new();
    for entry in std::fs::read_dir(top).with_context(|| format!("cannot read {}", top.display()))? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_system = SYSTEM.contains(&name.as_str()) || name.starts_with(LIBRARIES);
        if !is_system && entry.path().is_dir() {
            hidden.push(entry.path());
        }
    }
    hidden.sort();
    Ok(hidden)
}

/// `claude` refuses its file tools the rest of the machine, and its sandbox hides all but the
/// system and the user's toolchains from the shell. The sandbox's filter of Unix sockets is off,
/// since it cannot start under the `AppArmor` profile Ubuntu ships for the sandbox's program, and
/// then no command runs at all.
fn confine(
    settings: &mut SessionSettings,
    confined: &Confined,
    dir: &Path,
    scratch: &Path,
) -> Result<()> {
    let permissions = &mut settings.permissions;
    permissions.block_reads_outside_working_directories = Some(true);
    permissions.block_writes_outside_working_directories = Some(true);
    match confined.given {
        Given::FilesOnly => {}
        Given::ShellAndSkills => {
            let open = TOOLCHAINS.map(|dir| PathBuf::from(format!("~/{dir}")));
            let given = [dir, scratch].map(Path::to_path_buf);
            let mut denied = hidden_list(Path::new("/"))?;
            denied.push(std::env::temp_dir());
            denied.extend(confined.hidden.iter().cloned());
            settings.sandbox = Some(Sandbox {
                enabled: true,
                fail_if_unavailable: true,
                allow_unsandboxed_commands: false,
                network: SandboxNetwork {
                    strict_allowlist: true,
                    allow_all_unix_sockets: true,
                },
                filesystem: SandboxFilesystem {
                    deny_read: denied,
                    allow_read: open.into_iter().chain(given).collect(),
                },
            });
        }
    }
    Ok(())
}

/// An empty value counts as unset: a path made from it would be in the directory `ns` runs in.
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

    pub fn confined(mut self, given: Given, hidden: Vec<PathBuf>) -> Claude {
        self.confined = Some(Confined { given, hidden });
        self
    }

    #[cfg(test)]
    fn with_projects(mut self, projects: PathBuf) -> Claude {
        self.projects = Some(projects);
        self
    }

    /// Under `NS_DEV` the running `ns` comes first on `PATH`, so any `ns` a session calls is this
    /// build. Otherwise `PATH` is left as it is, because the dispatcher already hands over to the
    /// pinned version.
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

    fn headless(&self, writes: Writes, settings: &SessionSettings) -> Result<Command> {
        let mut cmd = self.command()?;
        // `claude` requires `--verbose` of `stream-json` in a headless session.
        cmd.args(["-p", "--output-format", "stream-json", "--verbose"])
            .args(["--permission-mode", mode_of(writes)]);
        if writes != Writes::Nothing {
            cmd.args(["--permission-prompts", "none"]);
        }
        cmd.arg("--settings")
            .arg(serde_json::to_value(settings)?.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        Ok(cmd)
    }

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

    /// Removes what `claude` leaves of a probe it had no time to clear, but no directory in
    /// `there`, those from before the probe. What cannot be removed harms nothing.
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
                    .and_then(loose::parse::<RunningSession>)
                    .is_some_and(|said| said.session_id.as_ref() == Some(session))
        });
        // The file is `<pid>.json`, and its key `<pid>.<hash>.key`.
        let Some(pid) = ours.and_then(|file| file.file_stem()) else {
            return;
        };
        let start = format!("{}.", pid.to_string_lossy());
        for file in &files {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            if name.starts_with(&start) {
                leftover::file_sweep(file);
            }
        }
    }

    fn session_run(&self, task: &Task, n: usize) -> Result<Reply> {
        let mode = mode_of(task.writes);
        let mut deny = self.deny_get();
        // No mode of `claude` runs code and also keeps its hands off the working directory.
        if task.writes == Writes::Copy {
            deny.push(path_rule("Edit", &task.dir.join("").to_string_lossy()));
        }
        let mut settings = session_settings(task.writes, deny);
        // Its own, so that a file in it can be told from another session's.
        let confined = match &self.confined {
            Some(confined) => {
                let scratch = tempfile::tempdir_in(SCRATCH_IN)
                    .context("cannot create a temporary directory")?;
                confine(&mut settings, confined, &task.dir, scratch.path())?;
                Some((confined, scratch))
            }
            None => None,
        };
        let mut cmd = self.headless(task.writes, &settings)?;
        cmd.envs(&task.env);
        if let Some((confined, scratch)) = &confined {
            cmd.args(["--strict-mcp-config", "--setting-sources", "project"]);
            cmd.env("CLAUDE_CODE_TMPDIR", scratch.path());
            match confined.given {
                Given::FilesOnly => {
                    cmd.args(["--disable-slash-commands", "--tools", FILE_TOOLS]);
                }
                Given::ShellAndSkills => {}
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
                                refused =
                                    Some(format!("ns ended the session as it started: {why}"));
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
        let mut settings = session_settings(Writes::Nothing, self.deny_get());
        settings.disable_all_hooks = Some(true);
        let mut cmd = self.headless(Writes::Nothing, &settings)?;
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

    fn skill_prompt(&self, skill: &str, request: &str) -> String {
        format!("/{skill} {request}")
    }

    fn skill_refusal(&self, text: &str) -> Option<String> {
        const KEY: &str = "user-invocable";
        let head = text.strip_prefix("---\n")?.split("\n---").next()?;
        let head = yaml_rust2::YamlLoader::load_from_str(head).ok()?;
        (head.first()?[KEY].as_bool() == Some(false)).then(|| {
            format!("it has `{KEY}: false`, so only the model can start it and no message does")
        })
    }

    fn skill_started(&self, raw: &str, skill: &str) -> Option<bool> {
        transcript::skill_started(raw, skill)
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
        if !settings.hook_ensure(SESSION_START, command)? {
            return Ok(false);
        }
        settings_write(&file, &settings)?;
        Ok(true)
    }

    fn session_start_hook_replace(&self, root: &Path, old: &str, new: &str) -> Result<bool> {
        let file = settings_file(root);
        let mut settings = settings_read(&file)?;
        let replaced = settings.hook_replace(SESSION_START, old, new)?;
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

    fn hook_shell_command_read(&self, input: &str) -> Result<Option<ShellCommand>> {
        let Some(input) = loose::parse::<HookInput>(input) else {
            return Ok(None);
        };
        let command = ToolInput::read(&input.tool_input).command;
        let script = match hook_needs(input.tool_name.as_deref(), "tool_name")? {
            "Bash" => hook_needs(command, "tool_input.command")?,
            // The hooks for `Bash` also run for one that is watched in the background, which can
            // watch something else than a command.
            "Monitor" => match command {
                Some(command) => command,
                None => return Ok(None),
            },
            _ => return Ok(None),
        };
        Ok(Some(ShellCommand {
            script,
            prompts: prompts_read(&input),
            dir: input.cwd,
        }))
    }

    fn hook_merge_read(&self, input: &str) -> Option<ToolMerge> {
        let input: HookInput = loose::parse(input)?;
        Some(ToolMerge {
            asked: tool_merge::read(input.tool_name.as_deref()?, &input.tool_input)?,
            prompts: prompts_read(&input),
            dir: input.cwd,
        })
    }

    fn hook_post_read(&self, input: &str) -> Option<crate::forge::Posted> {
        let input: HookInput = loose::parse(input)?;
        tool_post::read(input.tool_name.as_deref()?, &input.tool_input)
    }

    fn hook_session_read(&self, input: &str) -> Option<SavedSession> {
        let input: HookInput = loose::parse(input)?;
        let main = input.transcript_path?;
        let agent = input.agent_id.as_ref().and_then(|agent| agent.as_str());
        let subagent = agent.map(|agent| {
            main.with_extension("")
                .join("subagents")
                .join(format!("agent-{agent}.jsonl"))
        });
        // An in-process teammate has an id too, and no such file.
        let subagent = subagent.filter(|file| file.is_file());
        Some(SavedSession {
            id: input.session_id?,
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

    fn hook_prompt_read(&self, input: &str) -> Result<Option<Prompt>> {
        let Some(input) = loose::parse::<HookInput>(input) else {
            return Ok(None);
        };
        let typed = input.prompt.filter(|_| input.agent_id.is_none());
        Ok(Some(Prompt {
            text: typed.unwrap_or_default(),
            session: hook_needs(input.session_id, "session_id")?,
            dir: input.cwd,
            transcript: input.transcript_path,
        }))
    }

    fn hook_finish_read(&self, input: &str) -> Result<Option<Finish>> {
        let Some(input) = loose::parse::<HookInput>(input) else {
            return Ok(None);
        };
        let working = |task: &BackgroundTask| match task.kind {
            Some(BackgroundKind::Subagent | BackgroundKind::Workflow) => true,
            // A command can be a server that never ends, so only the checks themselves count.
            Some(BackgroundKind::Shell | BackgroundKind::Monitor) => task
                .command
                .as_ref()
                .is_some_and(|command| command.contains("ns check")),
            Some(BackgroundKind::Other) | None => false,
        };
        Ok(Some(Finish {
            session: hook_needs(input.session_id, "session_id")?,
            dir: input.cwd,
            background: if input.background_tasks.iter().any(working) {
                Background::Working
            } else {
                Background::Nothing
            },
        }))
    }

    fn hook_ending_write(&self, ending: &Ending) -> String {
        match ending {
            Ending::Hold(reason) => serde_json::json!({ "decision": "block", "reason": reason }),
            Ending::Tell(text) => serde_json::json!({ "systemMessage": text }),
        }
        .to_string()
    }

    fn hook_tool_texts_read(&self, input: &str) -> Vec<String> {
        fn texts(value: &serde_json::Value, found: &mut Vec<String>) {
            match value {
                serde_json::Value::String(text) => found.push(text.clone()),
                serde_json::Value::Array(items) => items.iter().for_each(|v| texts(v, found)),
                serde_json::Value::Object(fields) => fields.iter().for_each(|(key, v)| {
                    found.push(key.clone());
                    texts(v, found);
                }),
                serde_json::Value::Null
                | serde_json::Value::Bool(_)
                | serde_json::Value::Number(_) => {}
            }
        }
        let mut found = Vec::new();
        if let Some(input) = loose::parse::<HookInput>(input) {
            texts(&input.tool_input, &mut found);
        }
        found
    }

    fn hook_prompt_note_write(&self, text: &str) -> String {
        serde_json::json!({
            "systemMessage": text,
            "hookSpecificOutput": {
                "hookEventName": "UserPromptSubmit",
                "additionalContext": text,
            }
        })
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

    /// A subagent's parent may come to hold the token too, in what the subagent returned, so the
    /// subagent's is taken first, then the one written last.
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

    /// What a session changed before it is started again stays, as it does when a state runs again.
    fn task_run(&self, task: &Task) -> Result<Reply> {
        let earlier = RefCell::new(Vec::new());
        let attempts = std::cell::Cell::new(0_u32);
        let sessions = std::cell::Cell::new(0);
        let mut result = retry::retry(
            self.retry_delay,
            || {
                let first = task.events.as_ref().map_or(0, |ev| ev.first);
                let n = first.saturating_add(sessions.get());
                sessions.set(sessions.get().saturating_add(1));
                self.session_run(task, n)
            },
            |r| match r {
                // A usage limit is no bad moment, and its text may hold a word of `TRANSIENT`.
                Ok(reply) if usage_limit_find(reply).is_some() => None,
                Ok(reply) if !reply.success && retry::says(&reply.text, &TRANSIENT) => {
                    attempts.set(attempts.get().saturating_add(1));
                    if attempts.get() < retry::ATTEMPTS {
                        earlier.borrow_mut().push(reply.transcript.clone());
                    }
                    Some(format!("claude ended with: {}", reply.text.trim()))
                }
                Ok(_) | Err(_) => None,
            },
        );
        let earlier = earlier.into_inner();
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

/// Follows no link.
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

/// Without the field the hook would do nothing, as if there were nothing to do.
fn hook_needs<T>(field: Option<T>, name: &str) -> Result<T> {
    field.with_context(|| format!("claude gave a hook no `{name}` that ns can read"))
}

/// The documentation does not list a hook's question among what the mode `bypassPermissions` still
/// asks.
fn prompts_read(input: &HookInput) -> Prompts {
    if input.permission_mode.as_deref() == Some("bypassPermissions") {
        Prompts::Skipped
    } else {
        Prompts::Shown
    }
}

const SESSION_START: &str = "SessionStart";

const SETTINGS: &str = ".claude/settings.json";

fn settings_file(root: &Path) -> std::path::PathBuf {
    root.join(SETTINGS)
}

fn settings_read(file: &Path) -> Result<Settings> {
    match std::fs::read_to_string(file) {
        Ok(text) => Settings::read(
            serde_json::from_str(&text)
                .with_context(|| format!("{} is not valid JSON", file.display()))?,
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", file.display())),
    }
}

fn settings_write(file: &Path, settings: &Settings) -> Result<()> {
    let settings = &serde_json::to_value(settings)?;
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

fn hook_place(event: HookEvent) -> (&'static str, Option<&'static str>) {
    match event {
        HookEvent::SessionStart => (SESSION_START, None),
        HookEvent::ShellCommand => ("PreToolUse", Some("Bash")),
        // What only reads sends nothing, and is called most. A tool nobody thought of is looked at.
        HookEvent::ToolCall => ("PreToolUse", Some("^(?!(Bash|Read|Glob|Grep)$)")),
        HookEvent::Prompt => ("UserPromptSubmit", None),
        HookEvent::Finish => ("Stop", None),
    }
}

fn hooks_merged(settings: &Settings, hooks: &[Hook], owned: &str) -> Result<Settings> {
    let mut settings = settings.clone();
    settings.hooks_remove(owned)?;
    for hook in hooks {
        let (event, matcher) = hook_place(hook.event);
        settings.hook_add(event, matcher, hook.command)?;
    }
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::time::Duration;

    use super::*;
    use crate::harness::halt_of;
    use crate::harness::Events;

    fn fake(dir: &Path, exit: i32) -> Claude {
        let path = dir.join("claude");
        crate::testutil::program_write(
            &path,
            format!("#!/bin/sh\necho \"$@\"\ncat\nexit {exit}\n"),
        );
        Claude::with_program(path, crate::os::get())
    }

    fn settings_given(writes: Writes, deny: &[String]) -> serde_json::Value {
        serde_json::to_value(session_settings(writes, deny.to_vec())).unwrap()
    }

    fn writes_of(write: bool) -> Writes {
        if write {
            Writes::Workspace
        } else {
            Writes::Nothing
        }
    }

    fn task(dir: &Path, write: bool) -> Task {
        Task {
            dir: dir.to_path_buf(),
            prompt: "do it".into(),
            writes: writes_of(write),
            model: Some("opus".into()),
            effort: None,
            timeout: Duration::from_secs(30),
            resume: None,
            needs: crate::harness::Needs::Anything,
            keeps_workspace: false,
            env: BTreeMap::new(),
            events: None,
        }
    }

    #[test]
    fn a_change_of_the_hooks_keeps_what_ns_does_not_know_and_gives_it_back_unchanged() {
        let kept = serde_json::json!({
            "model": "m", "ratio": 1.0, "nothing": null,
            "hooks": {
                "SessionStart": [
                    "a text",
                    { "hooks": "none" },
                    { "matcher": "x", "new": [1], "hooks": [
                        7,
                        { "type": "prompt", "prompt": "p" },
                        { "type": "command", "command": "mine", "timeout": 5, "if": null },
                    ] },
                ],
                "Stop": [],
                "NewEvent": [{ "matcher": null, "hooks": [] }],
            },
        });
        let tmp = tempfile::tempdir().unwrap();
        let claude = Claude::with_program("claude", crate::os::get());
        let file = settings_file(tmp.path());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, kept.to_string()).unwrap();
        let now = || -> serde_json::Value {
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap()
        };
        let hooks = [HookEvent::ShellCommand, HookEvent::SessionStart].map(|event| Hook {
            event,
            command: "ns hook run x",
        });
        assert!(claude.hooks_set(tmp.path(), &hooks, "ns hook").unwrap());
        assert!(claude.hooks_current(tmp.path(), &hooks, "ns hook").unwrap());
        let mut wanted = kept.clone();
        let ours = serde_json::json!({ "type": "command", "command": "ns hook run x" });
        wanted["hooks"]["PreToolUse"] =
            serde_json::json!([{ "matcher": "Bash", "hooks": [ours.clone()] }]);
        let started = wanted["hooks"]["SessionStart"].as_array_mut().unwrap();
        started.push(serde_json::json!({ "hooks": [ours] }));
        assert_eq!(now(), wanted);
        assert!(claude.hooks_set(tmp.path(), &[], "ns hook").unwrap());
        assert_eq!(now(), kept);
        assert!(claude
            .session_start_hook_replace(tmp.path(), "mine", "new")
            .unwrap());
        wanted = kept;
        wanted["hooks"]["SessionStart"][2]["hooks"][2]["command"] = "new".into();
        assert_eq!(now(), wanted);
        assert!(!claude
            .session_start_hook_install(tmp.path(), "new")
            .unwrap());
    }

    #[test]
    fn settings_of_a_shape_ns_cannot_change_are_an_error_that_names_the_part() {
        let tmp = tempfile::tempdir().unwrap();
        let claude = Claude::with_program("claude", crate::os::get());
        let file = settings_file(tmp.path());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let replaced = || claude.session_start_hook_replace(tmp.path(), "a", "b");
        let installed = || claude.session_start_hook_install(tmp.path(), "a");
        for (text, wrong) in [
            ("[1]", "settings.json is not an object"),
            (
                r#"{"hooks":[]}"#,
                "`hooks` in settings.json is not an object",
            ),
        ] {
            std::fs::write(&file, text).unwrap();
            assert_eq!(replaced().unwrap_err().to_string(), wrong);
            assert_eq!(installed().unwrap_err().to_string(), wrong);
        }
        for (text, wrong) in [
            (
                r#"{"hooks":null}"#,
                "`hooks` in settings.json is not an object",
            ),
            (
                r#"{"hooks":{"SessionStart":{}}}"#,
                "`SessionStart` in settings.json is not a list",
            ),
        ] {
            std::fs::write(&file, text).unwrap();
            assert!(!replaced().unwrap());
            assert_eq!(installed().unwrap_err().to_string(), wrong);
            assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        }
        std::fs::write(&file, r#"{"hooks":{"Stop":1}}"#).unwrap();
        assert!(installed().unwrap());
        assert_eq!(
            claude
                .hooks_set(tmp.path(), &[], "ns hook")
                .unwrap_err()
                .to_string(),
            "`Stop` in settings.json is not a list"
        );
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
        let settings = settings_given(Writes::Nothing, &claude.deny_get());
        assert_eq!(
            read.text,
            format!(
                "-p --output-format stream-json --verbose --permission-mode plan \
                 --settings {settings} --model opus\ndo it"
            )
        );
        let write = claude.task_run(&task(tmp.path(), true)).unwrap();
        let settings = settings_given(Writes::Workspace, &claude.deny_get());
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
    fn a_task_that_runs_code_in_a_copy_is_refused_to_write_in_its_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let claude = fake(tmp.path(), 0);
        let mut copy = task(tmp.path(), false);
        copy.writes = Writes::Copy;
        let mut deny = claude.deny_get();
        deny.push(format!("Edit(/{}/**)", tmp.path().display()));
        let settings = settings_given(Writes::Nothing, &deny);
        assert_eq!(
            claude.task_run(&copy).unwrap().text,
            format!(
                "-p --output-format stream-json --verbose --permission-mode auto \
                 --permission-prompts none --settings {settings} --model opus\ndo it"
            )
        );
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
            let settings = settings_given(writes_of(write), &[]);
            assert_eq!(settings["autoMode"]["classifyAllShell"], true);
            assert_eq!(
                settings["autoMode"]["hard_deny"],
                serde_json::json!(CLASSIFIER_DENY)
            );
        }
        let read = settings_given(Writes::Nothing, &[]);
        assert!(read["autoMode"].get("allow").is_none());
        let write = settings_given(Writes::Workspace, &[]);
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
            late.timeout = Duration::from_mins(5);
            let claude = streaming(tmp.path(), init, &tail);
            let err = claude.task_run(&late).unwrap_err();
            assert!(err.to_string().contains("in its default mode"), "{err}");
            assert_eq!(halt_of(&err).unwrap().name, "harness_unfit");
        }
    }

    /// Of claude 2.1.346 with and without `--bare`, cut to what is read and to what differs.
    const FULL: &str = r#"{"type":"system","subtype":"init","tools":["Task","Bash","Edit","Read","Skill","Write"],"permissionMode":"plan","apiKeySource":"none","claude_code_version":"2.1.346","memory_paths":{"auto":"/m/"}}"#;
    const BARE: &str = r#"{"type":"system","subtype":"init","tools":["Bash","Edit","Read"],"permissionMode":"plan","apiKeySource":"none","claude_code_version":"2.1.346"}"#;
    /// Without `--bare`, where the `agent` setting names an agent with these tools.
    const AGENT: &str = r#"{"type":"system","subtype":"init","tools":["Read","Edit","Bash"],"permissionMode":"plan","agents":["claude","narrow"],"claude_code_version":"2.1.346","memory_paths":{"auto":"/m/"}}"#;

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
        late.timeout = Duration::from_mins(5);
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
        let mut settings = settings_given(Writes::Nothing, &claude.deny_get());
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

    fn started(claude: Claude, dir: &Path, write: bool) -> (Vec<String>, serde_json::Value) {
        let args = claude.task_run(&task(dir, write)).unwrap().text;
        let args: Vec<String> = args.lines().map(String::from).collect();
        // A second `--settings` could replace the first, so there is only one.
        assert_eq!(args.iter().filter(|a| *a == "--settings").count(), 1);
        let settings = args.iter().skip_while(|a| *a != "--settings").nth(1);
        let settings = serde_json::from_str(settings.unwrap()).unwrap();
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
            for given in [Given::FilesOnly, Given::ShellAndSkills] {
                let confined = claude().confined(given, vec!["/r".into()]);
                let (args, settings) = started(confined, tmp.path(), write);
                let has = |arg: &str| args.iter().any(|a| a == arg);
                assert!(has("--strict-mcp-config"));
                assert!(args
                    .windows(2)
                    .any(|a| a == ["--setting-sources", "project"]));
                assert_eq!(has("Read,Glob,Grep"), given == Given::FilesOnly);
                assert_eq!(has("--disable-slash-commands"), given == Given::FilesOnly);
                let permissions = &settings["permissions"];
                assert_eq!(permissions["blockReadsOutsideWorkingDirectories"], true);
                assert_eq!(permissions["blockWritesOutsideWorkingDirectories"], true);
                for rule in [
                    "Read(//r/**)",
                    "Read(//c/skills/**)",
                    "WebFetch",
                    "mcp__*",
                    "Bash(git push *)",
                ] {
                    let deny = permissions["deny"].as_array().unwrap();
                    assert!(deny.iter().any(|r| r == rule), "{rule}: {deny:?}");
                }
                let sandbox = &settings["sandbox"];
                match given {
                    Given::FilesOnly => assert!(sandbox.is_null()),
                    Given::ShellAndSkills => {
                        assert_eq!(sandbox["enabled"], true);
                        assert_eq!(sandbox["failIfUnavailable"], true);
                        assert_eq!(sandbox["allowUnsandboxedCommands"], false);
                        let hidden = sandbox["filesystem"]["denyRead"].as_array().unwrap();
                        for dir in ["/run", "/r"] {
                            assert!(hidden.iter().any(|h| h == dir), "{dir}: {hidden:?}");
                        }
                    }
                }
            }
            let (args, settings) = started(claude(), tmp.path(), write);
            assert!(!args
                .iter()
                .any(|a| a == "--tools" || a == "--strict-mcp-config" || a == "--setting-sources"));
            assert!(settings["sandbox"].is_null());
            let permissions = settings["permissions"].as_object().unwrap();
            assert_eq!(permissions.keys().collect::<Vec<_>>(), ["deny"]);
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
            let claude = if confined {
                claude.confined(Given::FilesOnly, Vec::new())
            } else {
                claude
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

    /// The limit doubles until it comes after the session got as far as the test needs, which takes
    /// a slow machine longer. `reached` answers `None` when it came before.
    fn limit_reached<T>(mut reached: impl FnMut(&Path, Duration) -> Option<T>) -> T {
        let mut limit = Duration::from_secs(1);
        loop {
            let tmp = tempfile::tempdir().unwrap();
            if let Some(told) = reached(tmp.path(), limit) {
                return told;
            }
            limit = limit.saturating_mul(2);
            assert!(limit < Duration::from_mins(10), "never got far enough");
        }
    }

    const PRINTED_THEN_HANGS: &str = "touch printed; exec sleep 600";

    #[test]
    fn a_session_out_of_time_keeps_what_it_printed() {
        let err = limit_reached(|dir, limit| {
            let mut late = task(dir, true);
            late.timeout = limit;
            let err = streaming(dir, STREAM, PRINTED_THEN_HANGS)
                .task_run(&late)
                .unwrap_err();
            dir.join("printed").exists().then_some(err)
        });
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
        let err = limit_reached(|dir, limit| {
            let path = dir.join("claude");
            let calls = dir.join("calls");
            crate::testutil::program_write(&path, format!(
                "#!/bin/sh\ncat >/dev/null\necho x >> '{calls}'\nif [ $(wc -l < '{calls}') -le 1 ]; then echo 'API Error: 529 Overloaded'; exit 1; fi\nexec sleep 600\n",
                calls = calls.display()
            ));
            let mut claude = Claude::with_program(path, crate::os::get());
            claude.retry_delay = Duration::ZERO;
            let mut late = task(dir, true);
            late.timeout = limit;
            let err = claude.task_run(&late).unwrap_err();
            let calls = std::fs::read_to_string(calls).unwrap_or_default();
            (calls.lines().count() == 2).then_some(err)
        });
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

    fn events_hooked(
        heartbeat: Duration,
        hook: impl Fn(&serde_json::Value) + 'static,
    ) -> (Events, Seen) {
        let seen: Seen = Seen::default();
        let sink = seen.clone();
        let ev = Events {
            unit: "7".into(),
            state: "build".into(),
            first: 3,
            heartbeat,
            emit: std::rc::Rc::new(move |e| {
                hook(&e);
                sink.borrow_mut().push(e);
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
        let seen = limit_reached(|dir, limit| {
            let (ev, seen) = events(Duration::ZERO);
            let mut late = task(dir, true);
            late.timeout = limit;
            late.events = Some(ev);
            streaming(dir, USED, PRINTED_THEN_HANGS)
                .task_run(&late)
                .unwrap_err();
            dir.join("printed").exists().then_some(seen)
        });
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
