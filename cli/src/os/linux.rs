//! Linux. A child leads its own process group, and one that runs out of time takes its group
//! down with it.

use std::io::{BufRead, BufReader, Write};
use std::iter::Peekable;
use std::ops::ControlFlow;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::Chars;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use signal_hook::consts::{SIGINT, SIGTERM, SIGUSR1, SIGUSR2};

use super::{systemd, Finished, Installed, Os, Runner, RunnerState, RunnerStop, Streamed};

pub struct Linux;

static CLOCK_READS: AtomicU64 = AtomicU64::new(0);

/// How far from the real time `ns` reads the clock. Only a test sets either, to reach a time of day
/// without waiting for it.
#[derive(Default)]
struct ClockShift {
    /// `NS_CLOCK_TICK_SECONDS`: each read is this many seconds later than the one before.
    tick: Option<String>,
    /// `NS_CLOCK_AHEAD_FILE`: a file with the seconds the clock is ahead, none while it is missing.
    /// The test writes it when the time is to have passed, however often `ns` read the clock.
    ahead: Option<PathBuf>,
}

impl ClockShift {
    /// What the environment sets. A release build reads none of it: there the time decides when an
    /// approval ends, and no one may move it.
    fn from_env() -> ClockShift {
        if !cfg!(debug_assertions) {
            return ClockShift::default();
        }
        ClockShift {
            tick: std::env::var("NS_CLOCK_TICK_SECONDS").ok(),
            ahead: std::env::var_os("NS_CLOCK_AHEAD_FILE").map(PathBuf::from),
        }
    }
}

/// The time now, shifted by `shift`.
fn clock_read(shift: &ClockShift) -> DateTime<Local> {
    let seconds = |text: Option<&str>| text.and_then(|t| t.trim().parse::<i64>().ok()).unwrap_or(0);
    let reads = CLOCK_READS.fetch_add(1, Ordering::Relaxed) as i64;
    let ahead = shift
        .ahead
        .as_ref()
        .and_then(|file| std::fs::read_to_string(file).ok());
    let shifted = seconds(shift.tick.as_deref()) * reads + seconds(ahead.as_deref());
    Local::now() + chrono::Duration::seconds(shifted)
}

impl Os for Linux {
    fn process_stream(
        &self,
        cmd: Command,
        input: &[u8],
        timeout: Duration,
        tick: Duration,
        on: &mut dyn FnMut(Streamed) -> ControlFlow<()>,
    ) -> Result<Finished> {
        run(cmd, input, timeout, tick, on)
    }

    fn process_interact(&self, mut cmd: Command) -> Result<bool> {
        // Not a group of its own: a group that is not in front of the terminal is stopped when it
        // reads from it.
        Ok(cmd.status().context("cannot start the process")?.success())
    }

    fn process_replace(&self, mut cmd: Command) -> anyhow::Error {
        anyhow::Error::new(cmd.exec()).context("cannot start the process")
    }

    fn shell_command(&self, script: &str) -> Command {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(script);
        cmd
    }

    fn script_commands(&self, script: &str) -> Vec<Vec<String>> {
        commands_split(script)
    }

    fn time_now(&self) -> DateTime<Local> {
        clock_read(&ClockShift::from_env())
    }

    fn sleep(&self, duration: Duration) -> Result<()> {
        // A wait can last hours, so it looks for a stop as often as a running child does.
        let end = Instant::now() + duration;
        loop {
            if let Some(stop) = super::stop_requested() {
                return Err(super::Stopped(stop).into());
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            thread::sleep(left.min(Duration::from_millis(20)));
        }
    }

    fn disk_free(&self, path: &Path) -> Result<u64> {
        let there = path
            .ancestors()
            .find(|p| p.exists())
            .with_context(|| format!("{} has no parent that exists", path.display()))?;
        let stat = rustix::fs::statvfs(there)
            .with_context(|| format!("cannot read the free disk space at {}", there.display()))?;
        Ok(stat.f_bavail.saturating_mul(stat.f_frsize))
    }

    fn interrupt_catch(&self) -> Result<Arc<AtomicBool>> {
        let caught = Arc::new(AtomicBool::new(false));
        for signal in [SIGINT, SIGTERM] {
            signal_hook::flag::register(signal, Arc::clone(&caught))
                .context("cannot catch the signals that stop ns")?;
        }
        Ok(caught)
    }

    fn stop_catch(&self) -> Result<()> {
        static CAUGHT: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        if CAUGHT.get().is_some() {
            return Ok(());
        }
        signal_hook::flag::register(SIGUSR1, Arc::clone(&super::STOP))
            .context("cannot catch the signal that stops a unit")?;
        let _ = CAUGHT.set(());
        Ok(())
    }

    fn process_kill(&self, pid: u32) -> Result<()> {
        let status = Command::new("kill")
            .args(["-s", "USR1", "--", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .context("cannot run kill")?;
        anyhow::ensure!(status.success(), "no process {pid} to stop");
        Ok(())
    }

    fn runner_stop_catch(&self) -> Result<()> {
        static CAUGHT: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        if CAUGHT.get().is_some() {
            return Ok(());
        }
        signal_hook::flag::register(SIGUSR2, Arc::clone(&super::RUNNER_AFTER_UNIT))
            .context("cannot catch the signal that stops the runner")?;
        for signal in [SIGINT, SIGTERM] {
            signal_hook::flag::register(signal, Arc::clone(&super::RUNNER_NOW))
                .context("cannot catch the signals that stop ns")?;
        }
        let _ = CAUGHT.set(());
        Ok(())
    }

    fn runner_stop(&self, pid: u32, stop: RunnerStop) -> Result<()> {
        // At once is what an interrupt or `systemctl --user stop` asks, so it is the same signal.
        let signal = match stop {
            RunnerStop::AfterUnit => "USR2",
            RunnerStop::Now => "TERM",
        };
        let status = Command::new("kill")
            .args(["-s", signal, "--", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .context("cannot run kill")?;
        anyhow::ensure!(status.success(), "no process {pid} to stop");
        Ok(())
    }

    fn runner_install(&self, runner: &Runner) -> Result<Installed> {
        systemd::install(&systemd::dir_find()?, runner, &mut systemd::ctl)
    }

    fn runner_remove(&self, root: &Path) -> Result<bool> {
        systemd::remove(&systemd::dir_find()?, root, &mut systemd::ctl)
    }

    fn runner_check(&self, runner: &Runner) -> Result<RunnerState> {
        systemd::check(&systemd::dir_find()?, runner)
    }
}

/// Splits a POSIX shell script into its simple commands: a new command starts after an unquoted
/// `;`, `&`, `|`, newline, `(` or `)`. Within one, words part at unquoted blanks, and single
/// quotes, double quotes and backslashes are read as `sh` reads them. A leading `VAR=value` or
/// `VAR+=value` is an assignment, not a word, and a redirection (`>`, `>>`, `>|`, `<`, `<>`, `<<`,
/// `>&`, `<&`, `&>` or `&>>`, with an optional descriptor number before it) and its target are not words either.
///
/// The text of a here-document is input, not commands, unless it goes to a shell ([`text_run`]): then
/// its own commands follow. The shell runs the substitutions in a text whose end is not quoted, so
/// those are read wherever the text goes.
fn commands_split(script: &str) -> Vec<Vec<String>> {
    let (mut commands, mut texts) = simples_split(script);
    let mut read = Vec::new();
    for text in texts.iter().filter(|text| !text.quoted) {
        for inner in substitutions_find(&text.body) {
            read.extend(commands_split(&inner));
        }
    }
    // A text that is run can run the file another was written to, or hold here-documents too.
    while let Some(at) = texts.iter().position(|text| text_run(text, &commands)) {
        let (more, inner) = simples_split(&texts.swap_remove(at).body);
        let base = commands.len();
        texts.extend(inner.into_iter().map(|text| Text {
            of: text.of + base,
            until: text.until + base,
            ..text
        }));
        commands.extend(more);
    }
    let words = commands.into_iter().map(|command| command.words);
    words
        .filter(|words| !words.is_empty())
        .chain(read)
        .collect()
}

/// A simple command as [`simples_split`] reads it.
#[derive(Default)]
struct Simple {
    /// Empty when it only redirects, as after a `)`.
    words: Vec<String>,
    /// What is written before its words, such as `VAR=value`.
    assignments: Vec<String>,
    /// The targets of its redirections.
    targets: Vec<String>,
    /// Whether it reads what another command prints: after a `|`, or by `<(…)` or `>(…)`.
    fed: bool,
    /// Whether the next command reads what it prints.
    piped: bool,
}

/// The text of a here-document.
struct Text {
    body: String,
    /// Whether its end was quoted, so that nothing in it is replaced.
    quoted: bool,
    /// The command that reads it, as a place in the list of them.
    of: usize,
    /// Where the commands of the script it stands in end in that list.
    until: usize,
}

/// Whether a shell runs `text`, as far as `commands`, those around it, say: a shell reads it, or
/// reads what is printed, or runs the file it is written to. A program that runs its input in
/// another way is not known, so a text it is given is no command.
fn text_run(text: &Text, commands: &[Simple]) -> bool {
    const CLOSERS: [&str; 4] = ["}", "done", "fi", "esac"];
    let closes = |command: &Simple| {
        let first = command.words.first();
        first.is_none_or(|word| CLOSERS.contains(&word.as_str()))
    };
    let Some(own) = commands.get(text.of) else {
        return true;
    };
    if shell_runs(&own.words)
        || commands
            .iter()
            .any(|command| (command.fed || closes(own)) && shell_runs(&command.words))
    {
        return true;
    }
    // Where the text is written: by its own command and those it is piped to, or by the loop or the
    // group they stand in.
    let mut files = Vec::new();
    let mut piped = true;
    for command in &commands[text.of..text.until] {
        if piped || closes(command) {
            files.extend(&command.targets);
            if command.words.iter().any(|word| word == "tee") {
                files.extend(&command.words);
            }
        }
        piped = piped && command.piped;
    }
    files.retain(|file| !file.is_empty());
    let is = |word: &str, file: &str| file_name(word) == file_name(file);
    for command in commands {
        let moves = command
            .words
            .first()
            .is_some_and(|word| ["cp", "mv", "ln", "install"].contains(&file_name(word)));
        if moves && command.words.iter().any(|w| files.iter().any(|f| is(w, f))) {
            files.extend(&command.words);
        }
    }
    // `git` runs these files.
    let hook = |file: &&String| file.contains(".git/hooks/") || file.contains(".githooks/");
    files.iter().any(hook)
        || commands.iter().any(|command| {
            files
                .iter()
                .any(|file| file_run(command, &|word| is(word, file)))
        })
}

/// Whether `command` runs the file that `is` tells the name of, itself or in a substitution.
fn file_run(command: &Simple, is: &dyn Fn(&str) -> bool) -> bool {
    // Variables that name a program to run.
    const PROGRAMS: [&str; 5] = ["EDITOR", "PAGER", "ASKPASS", "COMMAND", "BASH_ENV"];
    let named = |word: &String| {
        word.split_once('=')
            .is_some_and(|(name, value)| PROGRAMS.iter().any(|p| name.ends_with(p)) && is(value))
    };
    let words = super::compound_strip(&command.words);
    words.first().is_some_and(|word| is(word))
        || shell_runs(words) && words.iter().chain(&command.targets).any(|word| is(word))
        || wrapped(words).iter().any(|word| is(word))
        || command.assignments.iter().chain(words).any(named)
        || words.iter().chain(&command.assignments).any(|word| {
            substitutions_find(word).iter().any(|inner| {
                let (commands, _) = simples_split(inner);
                commands.iter().any(|command| file_run(command, is))
            })
        })
}

/// Whether `word`, the first of a command, runs another command that is in its words.
fn wraps(word: &str) -> bool {
    const OTHERS: [&str; 7] = [
        "chroot", "doas", "docker", "kubectl", "nix", "podman", "setsid",
    ];
    let name = file_name(word);
    super::RUNNERS.contains(&name) || OTHERS.contains(&name) || word.starts_with('$')
}

/// The words of a command that a first word that [`wraps`] may take for the program it runs: up to
/// the first that is no option, value of one, number or variable.
fn wrapped(words: &[String]) -> &[String] {
    if !words.first().is_some_and(|word| wraps(word)) {
        return &[];
    }
    let taken = |at: usize| {
        let word = &words[at];
        word.starts_with(|c: char| c == '-' || c.is_ascii_digit())
            || words[at - 1].starts_with('-')
            || super::assigns(word)
            || wraps(word)
    };
    let last = (1..words.len()).find(|at| !taken(*at));
    &words[1..last.map_or(words.len(), |at| at + 1)]
}

/// Whether a command of `words` is a shell that runs its input, or the file it is given.
fn shell_runs(words: &[String]) -> bool {
    let words = super::compound_strip(words);
    let Some((first, rest)) = words.split_first() else {
        return false;
    };
    let name = file_name(first);
    let variable = first.starts_with('$') && {
        let first = first.to_lowercase();
        first.contains("bash") || first.contains("shell")
    };
    // `sudo -i` and `sudo -s` start one.
    let login = |word: &String| {
        word.starts_with('-') && !word.starts_with("--") && word.contains(['i', 's'])
    };
    super::shell_named(first)
        || variable
        || matches!(name, "." | "nix-shell")
        || wraps(first) && rest.iter().any(|word| super::shell_named(word))
        || matches!(name, "sudo" | "doas") && rest.iter().any(login)
        || name == "nix" && rest.iter().any(|word| word == "develop" || word == "shell")
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The scripts that the shell runs in `text` to replace them by what they print: `$(…)` and those
/// between backticks. One in another is a part of it.
fn substitutions_find(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '`' => found.push(chars.by_ref().take_while(|c| *c != '`').collect()),
            '$' if chars.next_if_eq(&'(').is_some() => {
                let mut depth = 1;
                let inner = chars.by_ref().take_while(|c| {
                    match c {
                        '(' => depth += 1,
                        ')' => depth -= 1,
                        _ => {}
                    }
                    depth > 0
                });
                found.push(inner.collect());
            }
            _ => {}
        }
    }
    found
}

/// Whether a here-document can open after `inside`: what was read of a `$(…)` between double quotes
/// since it opened or since the last text in it. Not where that has ended, and not after what this
/// does not read, such as an open single quote: a text seen where there is none would hide commands.
fn substitution_open(inside: &str) -> bool {
    inside.matches('\'').count().is_multiple_of(2) && !inside.contains([')', '(', '#', '\\'])
}

/// The simple commands of `script` without the texts of its here-documents, and those texts. One in a
/// substitution between double quotes is a part of its word instead, as the rest of the
/// substitution is.
fn simples_split(script: &str) -> (Vec<Simple>, Vec<Text>) {
    let mut commands: Vec<Simple> = Vec::new();
    let mut texts: Vec<Text> = Vec::new();
    let mut command = Simple::default();
    let mut word: Option<String> = None;
    // The next word is a redirection's target.
    let mut target = false;
    // That target is the end of a here-document, or the text after `<<<`, and no file.
    let mut ends = false;
    // A `((` is open on this line.
    let mut arithmetic = false;
    // The here-documents whose text starts on the next line, each with the place of its command.
    let mut documents: Vec<(usize, Document)> = Vec::new();
    // The same of a `$(…)` between the double quotes of the word, and where in the word it is read
    // from.
    let mut inner: Vec<Document> = Vec::new();
    let mut substitution: Option<usize> = None;
    let mut chars = script.chars().peekable();
    let end_word =
        |word: &mut Option<String>, command: &mut Simple, target: &mut bool, ends: bool| {
            if let Some(w) = word.take() {
                if std::mem::take(target) {
                    if !ends {
                        command.targets.push(w);
                    }
                } else if command.words.is_empty() && super::assigns(&w) {
                    command.assignments.push(w);
                } else {
                    command.words.push(w);
                }
            }
        };
    while let Some(c) = chars.next() {
        if word.is_none() {
            substitution = None;
            inner.clear();
        }
        match c {
            ' ' | '\t' => end_word(&mut word, &mut command, &mut target, ends),
            '>' | '<' => {
                // Digits right before the operator name the descriptor, not a word.
                if word
                    .as_ref()
                    .is_some_and(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_digit()))
                {
                    word = None;
                }
                end_word(&mut word, &mut command, &mut target, ends);
                let follows: &[char] = if c == '>' {
                    &['>', '&', '|']
                } else {
                    &['<', '&', '>']
                };
                let doubled = chars.next_if(|n| follows.contains(n)) == Some('<');
                if doubled {
                    let line: String = chars.clone().take_while(|c| *c != '\n').collect();
                    // In arithmetic it is a shift.
                    if !(arithmetic && line.contains("))")) {
                        let document = document_read(&mut chars.clone());
                        documents.extend(document.map(|document| (commands.len(), document)));
                        // So that its command is kept also when it has no words.
                        command.targets.push(String::new());
                    }
                    chars.next_if_eq(&'-');
                }
                ends = c == '<' && doubled;
                target = true;
            }
            '&' if chars.peek() == Some(&'>') => {
                end_word(&mut word, &mut command, &mut target, ends);
                chars.next();
                chars.next_if_eq(&'>');
                ends = false;
                target = true;
            }
            ';' | '&' | '|' | '\n' | '(' | ')' => {
                end_word(&mut word, &mut command, &mut target, ends);
                match c {
                    '(' if chars.peek() == Some(&'(') => arithmetic = true,
                    ')' if chars.peek() == Some(&')') => arithmetic = false,
                    '\n' => arithmetic = false,
                    _ => {}
                }
                let or = c == '|' && chars.next_if_eq(&'|').is_some();
                let pipe = c == '|' && !or;
                // `<(…)` or `>(…)`.
                let process = c == '(' && std::mem::take(&mut target);
                target = false;
                command.fed |= process;
                command.piped = pipe;
                if !command.words.is_empty()
                    || !command.targets.is_empty()
                    || !command.assignments.is_empty()
                {
                    commands.push(std::mem::take(&mut command));
                }
                command.fed |= pipe || process;
                if c == '\n' {
                    for (of, document) in documents.drain(..) {
                        let rest: String = chars.clone().collect();
                        let length = document.length(&rest);
                        let body: String = chars.by_ref().take(length).collect();
                        if !body.is_empty() {
                            let quoted = document.quoted;
                            texts.push(Text {
                                body,
                                quoted,
                                of,
                                until: 0,
                            });
                        }
                    }
                }
            }
            '\'' => {
                let w = word.get_or_insert_with(String::new);
                for c in chars.by_ref() {
                    if c == '\'' {
                        break;
                    }
                    w.push(c);
                }
            }
            '"' => {
                let w = word.get_or_insert_with(String::new);
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' if matches!(chars.peek(), Some('"' | '\\' | '$' | '`')) => {
                            w.extend(chars.next());
                        }
                        '$' if chars.next_if_eq(&'(').is_some() => {
                            w.push_str("$(");
                            substitution = Some(w.len());
                            inner.clear();
                        }
                        '<' if chars.next_if_eq(&'<').is_some() => {
                            let mut after = chars.clone();
                            let document = document_read(&mut after).filter(|document| {
                                let below: String =
                                    after.clone().skip_while(|c| *c != '\n').collect();
                                document.length(below.get(1..).unwrap_or_default()) > 0
                            });
                            let open =
                                substitution.is_some_and(|from| substitution_open(&w[from..]));
                            w.push_str("<<");
                            if let Some(document) = document.filter(|_| open) {
                                // Its quotes are none of the word's.
                                w.push_str(&document.end);
                                inner.push(document);
                                chars = after;
                            }
                        }
                        // A quote in the text of a here-document ends nothing.
                        '\n' => {
                            // A comment may stand before the text.
                            let open = substitution.is_some_and(|from| {
                                let line = w[from..].rsplit('\n').next().unwrap_or_default();
                                let read = w[from..].len() - line.len();
                                let line = line.split_once(" #").map_or(line, |(line, _)| line);
                                substitution_open(&w[from..from + read + line.len()])
                            });
                            w.push('\n');
                            for document in inner.drain(..) {
                                if open {
                                    let rest: String = chars.clone().collect();
                                    w.extend(chars.by_ref().take(document.length(&rest)));
                                    substitution = Some(w.len());
                                }
                            }
                        }
                        c => w.push(c),
                    }
                }
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    if next != '\n' {
                        word.get_or_insert_with(String::new).push(next);
                    }
                }
            }
            // Up to the end of its line, where the text of a here-document may start.
            '#' if word.is_none() => while chars.next_if(|c| *c != '\n').is_some() {},
            c => word.get_or_insert_with(String::new).push(c),
        }
    }
    end_word(&mut word, &mut command, &mut target, ends);
    commands.push(command);
    for text in &mut texts {
        text.until = commands.len();
    }
    (commands, texts)
}

/// A here-document of a script.
struct Document {
    /// The line that ends it.
    end: String,
    /// Whether that line is quoted where it is named, so that nothing in the text is replaced.
    quoted: bool,
    /// Whether tabs may stand before that line, as after `<<-`.
    tabs: bool,
}

impl Document {
    /// How many characters of `text`, which starts with this document, it takes up with its last
    /// line. None when nothing ends it: then `<<` was no here-document, but a shift in arithmetic.
    fn length(&self, text: &str) -> usize {
        let mut length = 0;
        for line in text.split_inclusive('\n') {
            length += line.chars().count();
            let line = line.strip_suffix('\n').unwrap_or(line);
            let line = if self.tabs {
                line.trim_start_matches('\t')
            } else {
                line
            };
            if line == self.end {
                return length;
            }
        }
        0
    }
}

/// The here-document that `chars`, what follows its `<<`, name the end of. `None` when it is `<<<`,
/// which has no text on the next line. It takes what it reads.
fn document_read(chars: &mut Peekable<Chars>) -> Option<Document> {
    let tabs = chars.next_if_eq(&'-').is_some();
    if chars.peek() == Some(&'<') {
        return None;
    }
    while chars.next_if(|c| matches!(c, ' ' | '\t')).is_some() {}
    let mut end = String::new();
    let mut quoted = false;
    let mut open = None;
    // What ends it is left.
    let ends = |c: char, open: Option<char>| {
        c == '\n' || open.is_none() && (c.is_whitespace() || ";&|<>()".contains(c))
    };
    while let Some(c) = chars.next_if(|c| !ends(*c, open)) {
        match (c, open) {
            (c, Some(quote)) if c == quote => open = None,
            (c, Some(_)) => end.push(c),
            ('\'' | '"', None) => {
                quoted = true;
                open = Some(c);
            }
            ('\\', None) => {
                quoted = true;
                end.extend(chars.next());
            }
            (c, None) => end.push(c),
        }
    }
    Some(Document { end, quoted, tabs })
}

fn run(
    mut cmd: Command,
    input: &[u8],
    timeout: Duration,
    tick: Duration,
    on: &mut dyn FnMut(Streamed) -> ControlFlow<()>,
) -> Result<Finished> {
    cmd.process_group(0);
    let mut child = cmd.spawn().context("cannot start the process")?;
    let feed = child.stdin.take().map(|mut stdin| {
        let input = input.to_vec();
        // A child that exits early closes the pipe, which is not this thread's problem.
        thread::spawn(move || {
            let _ = stdin.write_all(&input);
        })
    });
    // The reader sends each line as it arrives; the loop below hands it on.
    let (lines, arrived) = mpsc::channel::<Vec<u8>>();
    let reader = child.stdout.take().map(|stdout| {
        thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            loop {
                let mut line = Vec::new();
                match stdout.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if lines.send(line).is_err() {
                            break;
                        }
                    }
                }
            }
        })
    });
    // A callback that panics unwinds out of here, and the child must not outlive it.
    let mut group = GroupGuard(Some(child.id()));
    let mut stdout = Vec::new();
    let mut take = |line: Vec<u8>, on: &mut dyn FnMut(Streamed) -> ControlFlow<()>| {
        let next = on(Streamed::Line(&line));
        stdout.extend(line);
        next
    };
    let started = Instant::now();
    let mut next_tick = tick;
    let mut open = reader.is_some();
    let mut next = ControlFlow::Continue(());
    let (success, code) = loop {
        if next.is_break() {
            kill_group(child.id());
            child.wait().context("cannot wait for the process")?;
            break (Some(false), None);
        }
        // A stop asked of `ns` ends the child at once, whatever it is doing.
        if let Some(stop) = super::stop_requested() {
            kill_group(child.id());
            child.wait().context("cannot wait for the process")?;
            group.0 = None;
            return Err(super::Stopped(stop).into());
        }
        if let Some(status) = child.try_wait().context("cannot wait for the process")? {
            break (Some(status.success()), status.code());
        }
        let elapsed = started.elapsed();
        if elapsed >= timeout {
            kill_group(child.id());
            child.wait().context("cannot wait for the process")?;
            break (None, None);
        }
        if !tick.is_zero() && elapsed >= next_tick {
            next = on(Streamed::Tick(elapsed));
            next_tick += tick;
            if next.is_break() {
                continue;
            }
        }
        if open {
            match arrived.recv_timeout(Duration::from_millis(20)) {
                Ok(line) => next = take(line, on),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => open = false,
            }
        } else {
            thread::sleep(Duration::from_millis(20));
        }
    };
    group.0 = None;
    if let Some(feed) = feed {
        let _ = feed.join();
    }
    // What the child printed last is still in the channel until the reader reaches the end.
    for line in arrived {
        // The child is gone, so there is nothing left to end.
        let _ = take(line, on);
    }
    if let Some(reader) = reader {
        let _ = reader.join();
    }
    Ok(Finished {
        success,
        code,
        stdout,
    })
}

/// Kills the child's process group when dropped, unless the child is already gone.
struct GroupGuard(Option<u32>);

impl Drop for GroupGuard {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            kill_group(pid);
        }
    }
}

/// Kills the process group led by `pid`, which this module started and which is its own group.
fn kill_group(pid: u32) {
    let _ = Command::new("kill")
        .args(["-s", "KILL", "--", &format!("-{pid}")])
        .status();
}

#[cfg(test)]
mod tests {
    fn split(script: &str) -> Vec<Vec<String>> {
        commands_split(script)
    }

    #[test]
    fn a_script_splits_into_its_commands_at_each_operator() {
        assert_eq!(
            split("cd /tmp && git push origin ns/1; ls | wc -l\necho a & (pwd)"),
            vec![
                vec!["cd", "/tmp"],
                vec!["git", "push", "origin", "ns/1"],
                vec!["ls"],
                vec!["wc", "-l"],
                vec!["echo", "a"],
                vec!["pwd"],
            ]
        );
        assert_eq!(
            split("git push origin 2>&1 | tail"),
            vec![vec!["git", "push", "origin"], vec!["tail"]]
        );
        assert_eq!(split("git push >/dev/null 2>&1"), vec![vec!["git", "push"]]);
    }

    #[test]
    fn a_redirection_and_its_target_are_not_words() {
        assert_eq!(
            split("git push origin > out.log 2>> err <in &>all >| x 3<&0 <>rw 2>& 1"),
            vec![vec!["git", "push", "origin"]]
        );
        assert_eq!(split("echo a>b c"), vec![vec!["echo", "a", "c"]]);
        assert_eq!(
            split("echo ns/1>f; ls"),
            vec![vec!["echo", "ns/1"], vec!["ls"]]
        );
        assert_eq!(split("cat <<-EOF a <&- b"), vec![vec!["cat", "a", "b"]]);
        assert_eq!(
            split(r"echo '2>&1' x\>y"),
            vec![vec!["echo", "2>&1", "x>y"]]
        );
    }

    #[test]
    fn the_text_of_a_here_document_is_no_command_unless_a_shell_may_run_it() {
        for script in [
            "cat > f <<'EOF' | wc\ncargo publish\nEOF\nls",
            "cat <<-\"EOF\" | wc\n\tcargo publish\n\tEOF\nls",
            "cat <<A <<B | wc\ncargo publish\nA\ncargo yank\nB\nls",
            "cat <<EOF | wc\ncargo publish\nit's\nEOF\nls",
        ] {
            assert_eq!(
                split(script),
                vec![vec!["cat"], vec!["wc"], vec!["ls"]],
                "{script}"
            );
        }
        let publish = vec!["cargo", "publish"];
        for script in [
            "bash <<EOF\ncargo publish\nEOF",
            "cat <<'EOF' | bash\ncargo publish\nEOF",
            "timeout 600 /bin/bash <<'EOF'\ncargo publish\nEOF",
            "env X=1 bash <<'EOF'\ncargo publish\nEOF",
            "sudo bash <<EOF\ncargo publish\nEOF",
            "tee >(sh) <<'EOF'\ncargo publish\nEOF",
            ". /dev/stdin <<'EOF'\ncargo publish\nEOF",
            "cat > x.sh <<'EOF'\ncargo publish\nEOF\nchmod +x x.sh && ./x.sh",
            "cat <<EOF\n$(cargo publish)\nEOF",
            "cat > x <<'EOF'\ncargo publish\nEOF\necho \"$(./x)\"",
            "cat > x <<'EOF'\ncargo publish\nEOF\nGIT_EDITOR=./x git commit",
            "cat > .git/hooks/pre-commit <<'EOF'\ncargo publish\nEOF\ngit commit",
            "cat > x.py <<'EOF'\nit's\nEOF\n./x.sh; cargo publish",
            "x=$((1<<2))\ncargo publish",
            "cat <<< EOF\ncargo publish\nEOF",
        ] {
            assert!(
                split(script).iter().any(|words| *words == publish),
                "{script}"
            );
        }
    }

    #[test]
    fn quoted_text_is_one_word_and_never_a_command() {
        assert_eq!(
            split(r#"git commit -m 'a; git push origin ns/1' -m "say \"hi\" && go" it\ is"#),
            vec![vec![
                "git",
                "commit",
                "-m",
                "a; git push origin ns/1",
                "-m",
                "say \"hi\" && go",
                "it is",
            ]]
        );
    }

    #[test]
    fn an_assignment_before_a_command_and_a_comment_are_not_words() {
        assert_eq!(
            split("GIT_TRACE=1 git push # git push origin ns/1\nls"),
            vec![vec!["git", "push"], vec!["ls"]]
        );
        assert_eq!(split("a=''"), Vec::<Vec<String>>::new());
        assert_eq!(split("a+=x ls"), vec![vec!["ls"]]);
        assert_eq!(split("echo a=b"), vec![vec!["echo", "a=b"]]);
    }

    #[test]
    fn the_clock_ticks_only_when_a_tick_is_set() {
        let ticking = |tick: Option<&str>| {
            clock_read(&ClockShift {
                tick: tick.map(String::from),
                ..ClockShift::default()
            })
        };
        let hours = |tick| (ticking(tick) - Local::now()).num_hours();
        assert_eq!(hours(None), 0);
        assert_eq!(hours(Some("junk")), 0);
        let first = ticking(Some("3600"));
        let second = ticking(Some("3600"));
        assert!(second - first >= chrono::Duration::minutes(59));
    }

    #[test]
    fn the_clock_is_ahead_by_what_its_file_says_once_there_is_one() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("ahead");
        let shift = ClockShift {
            ahead: Some(file.clone()),
            ..ClockShift::default()
        };
        assert!(clock_read(&shift) - Local::now() < chrono::Duration::hours(1));
        std::fs::write(&file, "86400").unwrap();
        assert!(clock_read(&shift) - Local::now() > chrono::Duration::hours(23));
    }

    use std::io::Read;
    use std::process::Stdio;

    use super::*;

    fn sh(script: &str) -> Command {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        cmd
    }

    #[test]
    fn a_process_that_finishes_gives_its_output() {
        let done = Linux
            .process_run(sh("cat; exit 3"), b"hi", Duration::from_secs(30))
            .unwrap();
        assert_eq!(done.success, Some(false));
        assert_eq!(done.stdout, b"hi");
    }

    #[test]
    fn a_line_reaches_the_callback_before_the_child_exits() {
        let tmp = tempfile::tempdir().unwrap();
        let go = tmp.path().join("go");
        // The child goes on only once the callback has its first line.
        let script = format!(
            "echo first; while [ ! -e {} ]; do sleep 0.05; done; echo second",
            go.display()
        );
        let mut seen = Vec::new();
        let done = Linux
            .process_stream(
                sh(&script),
                b"",
                Duration::from_secs(30),
                Duration::ZERO,
                &mut |event| {
                    if let Streamed::Line(line) = event {
                        seen.push(String::from_utf8_lossy(line).into_owned());
                        std::fs::write(&go, "").unwrap();
                    }
                    ControlFlow::Continue(())
                },
            )
            .unwrap();
        assert_eq!(seen, ["first\n", "second\n"]);
        assert_eq!(done.success, Some(true));
        assert_eq!(done.stdout, b"first\nsecond\n");
    }

    #[test]
    fn a_silent_child_gets_a_tick_each_interval_until_it_ends() {
        let tmp = tempfile::tempdir().unwrap();
        let go = tmp.path().join("go");
        // The child ends when the callback has seen two ticks, so the test waits on that event and
        // not on the clock.
        let script = format!("while [ ! -e {} ]; do sleep 0.05; done", go.display());
        let interval = Duration::from_millis(100);
        let mut ticks = Vec::new();
        Linux
            .process_stream(
                sh(&script),
                b"",
                Duration::from_secs(30),
                interval,
                &mut |event| {
                    if let Streamed::Tick(elapsed) = event {
                        ticks.push(elapsed);
                        if ticks.len() == 2 {
                            std::fs::write(&go, "").unwrap();
                        }
                    }
                    ControlFlow::Continue(())
                },
            )
            .unwrap();
        // A slow child may meet a third tick before it sees that it is to end.
        assert!(ticks.len() >= 2, "{ticks:?}");
        for (due, tick) in (1..).zip(&ticks) {
            assert!(*tick >= interval * due, "{ticks:?}");
        }
    }

    /// What the processes that write to stderr said there, read once the last of them is gone.
    fn said(mut stderr: std::io::PipeReader) -> String {
        let mut text = String::new();
        stderr.read_to_string(&mut text).unwrap();
        text
    }

    #[test]
    fn a_process_out_of_time_is_killed_with_what_it_started() {
        let script = "(echo up; sleep 30; echo lived) >&2 & sleep 60";
        let mut timeout = Duration::from_millis(100);
        // A slow machine may start the grandchild only after the timeout: then there was nothing
        // to kill, so it gets longer.
        loop {
            let (stderr, writer) = std::io::pipe().unwrap();
            let mut cmd = sh(script);
            cmd.stderr(writer);
            let done = Linux.process_run(cmd, b"", timeout).unwrap();
            assert_eq!(done.success, None);
            let said = said(stderr);
            if !said.is_empty() {
                assert_eq!(said, "up\n");
                return;
            }
            timeout *= 2;
        }
    }

    #[test]
    fn a_callback_that_breaks_ends_the_child_and_what_it_started() {
        let tmp = tempfile::tempdir().unwrap();
        // The child ends by itself only when this file appears, which it never does.
        let script = format!(
            "echo hi; while [ ! -e {} ]; do sleep 0.05; done",
            tmp.path().join("never").display()
        );
        let done = Linux
            .process_stream(
                sh(&script),
                b"",
                Duration::from_secs(300),
                Duration::ZERO,
                &mut |_| ControlFlow::Break(()),
            )
            .unwrap();
        assert_eq!(done.success, Some(false));
        assert_eq!(done.stdout, b"hi\n");
    }

    #[test]
    fn a_callback_that_panics_does_not_leave_the_child_running() {
        let (stderr, writer) = std::io::pipe().unwrap();
        let mut cmd = sh("echo hi; sleep 20; echo lived >&2");
        cmd.stderr(writer);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = Linux.process_stream(
                cmd,
                b"",
                Duration::from_secs(30),
                Duration::ZERO,
                &mut |_| panic!("stdout is closed"),
            );
        }));
        assert!(outcome.is_err());
        assert_eq!(said(stderr), "");
    }

    #[test]
    fn the_free_space_of_a_path_not_made_yet_is_that_of_its_nearest_parent() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(Linux.disk_free(tmp.path()).unwrap() > 0);
        assert!(Linux.disk_free(&tmp.path().join("a/b")).unwrap() > 0);
    }

    #[test]
    fn a_process_that_does_not_catch_the_stop_is_killed_by_it() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        Linux.process_kill(child.id()).unwrap();
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn a_process_that_does_not_catch_the_runners_stop_is_ended_by_it() {
        for stop in [RunnerStop::AfterUnit, RunnerStop::Now] {
            let mut child = Command::new("sleep").arg("30").spawn().unwrap();
            Linux.runner_stop(child.id(), stop).unwrap();
            assert!(!child.wait().unwrap().success());
        }
    }

    #[test]
    fn a_runners_stop_for_a_process_that_is_gone_is_an_error_naming_it() {
        let mut child = Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        let err = Linux.runner_stop(pid, RunnerStop::Now).unwrap_err();
        assert_eq!(err.to_string(), format!("no process {pid} to stop"));
    }

    #[test]
    fn a_stop_for_a_process_that_is_gone_is_an_error_naming_it() {
        let mut child = Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        let err = Linux.process_kill(pid).unwrap_err();
        assert_eq!(err.to_string(), format!("no process {pid} to stop"));
    }
}
