//! Linux. A child leads its own process group, and one that runs out of time takes its group
//! down with it.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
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

/// The time now. With `NS_CLOCK_TICK_SECONDS` set, which only a test sets, each read of the clock
/// reads that many seconds later than the one before, so a test reaches a time of day without
/// waiting for it.
fn clock_read(tick: Option<&str>) -> DateTime<Local> {
    let seconds = tick.and_then(|t| t.parse::<i64>().ok()).unwrap_or(0);
    let reads = CLOCK_READS.fetch_add(1, Ordering::Relaxed) as i64;
    Local::now() + chrono::Duration::seconds(seconds * reads)
}

impl Os for Linux {
    fn process_stream(
        &self,
        cmd: Command,
        input: &[u8],
        timeout: Duration,
        tick: Duration,
        on: &mut dyn FnMut(Streamed),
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
        clock_read(std::env::var("NS_CLOCK_TICK_SECONDS").ok().as_deref())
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
/// quotes, double quotes and backslashes are read as `sh` reads them. A leading `VAR=value` is an
/// assignment, not a word, and a redirection (`>`, `>>`, `>|`, `<`, `<>`, `<<`, `>&`, `<&`, `&>`
/// or `&>>`, with an optional descriptor number before it) and its target are not words either.
fn commands_split(script: &str) -> Vec<Vec<String>> {
    let mut commands = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut word: Option<String> = None;
    // The next word is a redirection's target.
    let mut target = false;
    let mut chars = script.chars().peekable();
    let end_word = |word: &mut Option<String>, words: &mut Vec<String>, target: &mut bool| {
        if let Some(w) = word.take() {
            let assignment = words.is_empty()
                && w.split_once('=').is_some_and(|(name, _)| {
                    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                });
            if std::mem::take(target) {
                return;
            }
            if !assignment {
                words.push(w);
            }
        }
    };
    let end_command =
        |words: &mut Vec<String>, commands: &mut Vec<Vec<String>>, target: &mut bool| {
            *target = false;
            if !words.is_empty() {
                commands.push(std::mem::take(words));
            }
        };
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => end_word(&mut word, &mut words, &mut target),
            '>' | '<' => {
                // Digits right before the operator name the descriptor, not a word.
                if word
                    .as_ref()
                    .is_some_and(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_digit()))
                {
                    word = None;
                }
                end_word(&mut word, &mut words, &mut target);
                let follows: &[char] = if c == '>' {
                    &['>', '&', '|']
                } else {
                    &['<', '&', '>']
                };
                if chars.next_if(|n| follows.contains(n)) == Some('<') && c == '<' {
                    chars.next_if_eq(&'-');
                }
                target = true;
            }
            '&' if chars.peek() == Some(&'>') => {
                end_word(&mut word, &mut words, &mut target);
                chars.next();
                chars.next_if_eq(&'>');
                target = true;
            }
            ';' | '&' | '|' | '\n' | '(' | ')' => {
                end_word(&mut word, &mut words, &mut target);
                end_command(&mut words, &mut commands, &mut target);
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
            '#' if word.is_none() => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
                end_word(&mut word, &mut words, &mut target);
                end_command(&mut words, &mut commands, &mut target);
            }
            c => word.get_or_insert_with(String::new).push(c),
        }
    }
    end_word(&mut word, &mut words, &mut target);
    end_command(&mut words, &mut commands, &mut target);
    commands
}

fn run(
    mut cmd: Command,
    input: &[u8],
    timeout: Duration,
    tick: Duration,
    on: &mut dyn FnMut(Streamed),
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
    let mut take = |line: Vec<u8>, on: &mut dyn FnMut(Streamed)| {
        on(Streamed::Line(&line));
        stdout.extend(line);
    };
    let started = Instant::now();
    let mut next_tick = tick;
    let mut open = reader.is_some();
    let success = loop {
        // A stop asked of `ns` ends the child at once, whatever it is doing.
        if let Some(stop) = super::stop_requested() {
            kill_group(child.id());
            child.wait().context("cannot wait for the process")?;
            group.0 = None;
            return Err(super::Stopped(stop).into());
        }
        if let Some(status) = child.try_wait().context("cannot wait for the process")? {
            break Some(status.success());
        }
        let elapsed = started.elapsed();
        if elapsed >= timeout {
            kill_group(child.id());
            child.wait().context("cannot wait for the process")?;
            break None;
        }
        if !tick.is_zero() && elapsed >= next_tick {
            on(Streamed::Tick(elapsed));
            next_tick += tick;
        }
        if open {
            match arrived.recv_timeout(Duration::from_millis(20)) {
                Ok(line) => take(line, on),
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
        take(line, on);
    }
    if let Some(reader) = reader {
        let _ = reader.join();
    }
    Ok(Finished { success, stdout })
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
        assert_eq!(split("echo a=b"), vec![vec!["echo", "a=b"]]);
    }

    #[test]
    fn the_clock_ticks_only_when_a_tick_is_set() {
        let hours = |tick| (clock_read(tick) - Local::now()).num_hours();
        assert_eq!(hours(None), 0);
        assert_eq!(hours(Some("junk")), 0);
        let first = clock_read(Some("3600"));
        let second = clock_read(Some("3600"));
        assert!(second - first >= chrono::Duration::minutes(59));
    }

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
        let marker = tmp.path().join("child-went-on");
        let script = format!(
            "echo first; sleep 1; touch {}; echo second",
            marker.display()
        );
        let mut seen = Vec::new();
        let mut early = None;
        let done = Linux
            .process_stream(
                sh(&script),
                b"",
                Duration::from_secs(30),
                Duration::ZERO,
                &mut |event| {
                    if let Streamed::Line(line) = event {
                        early.get_or_insert(!marker.exists());
                        seen.push(String::from_utf8_lossy(line).into_owned());
                    }
                },
            )
            .unwrap();
        assert_eq!(early, Some(true));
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
        let mut ticks = Vec::new();
        Linux
            .process_stream(
                sh(&script),
                b"",
                Duration::from_secs(30),
                Duration::from_millis(100),
                &mut |event| {
                    if let Streamed::Tick(elapsed) = event {
                        ticks.push(elapsed);
                        if ticks.len() == 2 {
                            std::fs::write(&go, "").unwrap();
                        }
                    }
                },
            )
            .unwrap();
        assert_eq!(ticks.len(), 2);
        assert!(ticks[0] >= Duration::from_millis(100));
        assert!(ticks[1] >= ticks[0]);
    }

    #[test]
    fn a_process_out_of_time_is_killed_with_what_it_started() {
        let tmp = tempfile::tempdir().unwrap();
        let marker = tmp.path().join("grandchild-lived");
        // The grandchild would write the marker after the kill, if it survived.
        let script = format!("(sleep 1; touch {}) & sleep 30", marker.display());
        let done = Linux
            .process_run(sh(&script), b"", Duration::from_millis(100))
            .unwrap();
        assert_eq!(done.success, None);
        thread::sleep(Duration::from_millis(1500));
        assert!(!marker.exists());
    }

    #[test]
    fn a_callback_that_panics_does_not_leave_the_child_running() {
        let tmp = tempfile::tempdir().unwrap();
        let marker = tmp.path().join("child-lived");
        let script = format!("echo hi; sleep 1; touch {}", marker.display());
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = Linux.process_stream(
                sh(&script),
                b"",
                Duration::from_secs(30),
                Duration::ZERO,
                &mut |_| panic!("stdout is closed"),
            );
        }));
        assert!(outcome.is_err());
        thread::sleep(Duration::from_millis(1500));
        assert!(!marker.exists());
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
