use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::Args as ClapArgs;
use serde_json::{json, Value};

use super::stop::unit_stop;
use crate::lock::Holder;
use crate::os::{Os, Runner, RunnerStop};
use crate::{lock, manifest, os, places, summary, vcs};

/// What `ns runner` does to the schedule.
pub enum Action {
    Install,
    Remove,
}

pub fn run(action: Action) -> Result<()> {
    let vcs = vcs::get();
    let root = vcs.root_find(&std::env::current_dir()?)?;
    let os = os::get();
    let out = match action {
        Action::Install => install(
            os.as_ref(),
            &root,
            std::env::current_exe().context("cannot find the running ns")?,
            std::env::var("PATH").context("PATH is not set to a text value")?,
            &vcs.state_dir_find(&root)?,
        )?,
        Action::Remove => remove(os.as_ref(), &root)?,
    };
    println!("{out}");
    Ok(())
}

#[derive(ClapArgs)]
#[command(after_help = "\
Asks the ns runner start that runs in this repository to end its night once every unit it runs has
ended: it starts no other unit, triage or troubleshoot session, writes the night's summary and
prints {\"stopped\":\"runner_stop\",\"reason\":..}. With --now it also stops the units it runs at
once, as an interrupt (SIGINT) or a request to terminate (SIGTERM) does: each gets back the
status label it had before, prints {\"unit\":..,\"stopped\":\"runner_stop\",\"state\":..}, and the
next ns runner start resumes it in that state. --now also stops every other unit that runs or
waits to start in the repository, such as one a person started with ns unit run, as ns unit stop
does, and does so when no ns runner start runs too.
Prints {\"pid\":..,\"stop\":\"after_unit\"|\"now\"}, the ns runner start asked to stop, as one JSON line,
with --now also \"units\", the units stopped outside the runner; the pid is null when --now stopped
no ns runner start.

Exits 0 once the stop is asked, 1 when there was nothing to stop (without --now, no ns runner
start; with it, no unit that runs or waits either) or nothing could be stopped, and 2 on a flag or
value it does not know.

Example: ns runner stop --now")]
pub struct StopArgs {
    /// Also stop every unit that runs or waits to start in the repository at once, each left to resume.
    #[arg(long)]
    now: bool,
}

/// Asks the night to end and, with `--now`, every other unit that runs to stop. Changes nothing
/// when there is nothing to ask.
pub fn stop(args: StopArgs) -> Result<()> {
    let vcs = vcs::get();
    let root = vcs.root_find(&std::env::current_dir()?)?;
    let state_dir = vcs.state_dir_find(&root)?;
    // The lock, not a pid left in its file, says whether a night runs.
    let night = lock::lock_holder(&state_dir, super::auto::NIGHT_LOCK).map(|holder| holder.pid);
    let asked = if args.now {
        now_stop(&state_dir, night)?
    } else {
        after_unit_stop(&state_dir, night)?
    };
    println!("{asked}");
    Ok(())
}

fn after_unit_stop(state_dir: &Path, night: Option<u32>) -> Result<Value> {
    let Some(pid) = night else {
        let units: BTreeSet<u64> = places::units_waiting(state_dir)?
            .into_iter()
            .chain(lock::units_running(state_dir)?)
            .map(|(unit, _)| unit)
            .collect();
        let mut nothing =
            "no ns runner start is running in this repository, so nothing was stopped".to_string();
        if !units.is_empty() {
            let units: Vec<String> = units.iter().map(u64::to_string).collect();
            nothing = format!(
                "{nothing}; `ns runner stop --now` stops the units that run or wait to start: {}",
                units.join(", ")
            );
        }
        bail!(nothing);
    };
    os::get().runner_stop(pid, RunnerStop::AfterUnit)?;
    Ok(json!({ "pid": pid, "stop": "after_unit" }))
}

fn now_stop(state_dir: &Path, mut night: Option<u32>) -> Result<Value> {
    // Before anything that runs is stopped, which frees a place, and before the locks are read, so
    // a unit that gets its place in between is not missed.
    let waiting = places::units_waiting(state_dir)?;
    let mut found = night.is_some() || !waiting.is_empty();
    let mut units = BTreeSet::new();
    units_stop(state_dir, waiting, &mut units);
    if let Some(pid) = night {
        if let Err(e) = os::get().runner_stop(pid, RunnerStop::Now) {
            // It may have ended since, as a unit may.
            eprintln!("ns: cannot stop ns runner start: {e:#}");
            night = None;
        }
    }
    let mut running = lock::units_running(state_dir)?;
    // The runner stops its own units.
    running.retain(|(unit, holder)| Some(holder.pid) != night && !units.contains(unit));
    found |= !running.is_empty();
    units_stop(state_dir, running, &mut units);
    if !found {
        bail!("no ns runner start is running in this repository and no unit runs or waits to start, so nothing was stopped");
    }
    if night.is_none() && units.is_empty() {
        bail!("nothing was stopped");
    }
    Ok(json!({ "pid": night, "stop": "now", "units": units }))
}

/// Stops each of `asked` and adds those it stopped to `stopped`.
fn units_stop(state_dir: &Path, asked: Vec<(u64, Holder)>, stopped: &mut BTreeSet<u64>) {
    for (unit, holder) in asked {
        match unit_stop(state_dir, unit, holder) {
            Ok(()) => {
                stopped.insert(unit);
            }
            // It may have ended since; the others are stopped all the same.
            Err(e) => eprintln!("ns: cannot stop unit {unit}: {e:#}"),
        }
    }
}

/// The runner for the repository at `root`, from its settings and the running `ns`.
pub fn runner_build(root: &Path, ns: PathBuf, path: String) -> Result<Runner> {
    let times = manifest::runner_read(root)?;
    Ok(Runner {
        root: root.to_path_buf(),
        ns,
        path,
        start: times.start,
        until: times.until,
    })
}

/// Installs the runner. The settings are read first, so a bad one writes nothing.
fn install(os: &dyn Os, root: &Path, ns: PathBuf, path: String, state_dir: &Path) -> Result<Value> {
    let runner = runner_build(root, ns, path)?;
    let done = os.runner_install(&runner)?;
    Ok(json!({
        "installed": done.files,
        "changed": done.changed,
        "start": runner.start.format("%H:%M").to_string(),
        "until": runner.until.format("%H:%M").to_string(),
        "summaries": state_dir.join(summary::NAME_PATTERN),
    }))
}

fn remove(os: &dyn Os, root: &Path) -> Result<Value> {
    Ok(json!({ "removed": os.runner_remove(root)? }))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::process::Command;
    use std::time::Duration;

    use chrono::{DateTime, Local};

    use super::*;
    use crate::os::{Finished, Installed, RunnerState};

    /// An operating system that only writes down the runner it was asked to install or remove.
    #[derive(Default)]
    struct Recording {
        installed: RefCell<Vec<String>>,
        removed: RefCell<Vec<PathBuf>>,
    }

    impl Os for Recording {
        fn script_commands(&self, _: &str) -> Vec<Vec<String>> {
            unreachable!()
        }
        fn disk_free(&self, _: &Path) -> Result<u64> {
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
            unreachable!()
        }
        fn sleep(&self, _: Duration) -> Result<()> {
            unreachable!()
        }
        fn runner_install(&self, r: &Runner) -> Result<Installed> {
            self.installed
                .borrow_mut()
                .push(format!("{} {} {}", r.ns.display(), r.start, r.until));
            Ok(Installed {
                files: vec![PathBuf::from("/units/a.service")],
                changed: true,
            })
        }
        fn runner_remove(&self, root: &Path) -> Result<bool> {
            self.removed.borrow_mut().push(root.to_path_buf());
            Ok(true)
        }
        fn runner_check(&self, _: &Runner) -> Result<RunnerState> {
            unreachable!()
        }
    }

    fn repo(settings: &str) -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".nightshift")).unwrap();
        std::fs::write(tmp.path().join(".nightshift/nightshift.toml"), settings).unwrap();
        tmp
    }

    #[test]
    fn install_hands_the_os_the_settings_times_and_says_where_the_summaries_go() {
        let repo = repo("[runner]\nstart = \"21:30\"\n");
        let os = Recording::default();
        let out = install(
            &os,
            repo.path(),
            "/bin/ns".into(),
            "/bin".into(),
            Path::new("/state"),
        )
        .unwrap();
        assert_eq!(*os.installed.borrow(), ["/bin/ns 21:30:00 06:00:00"]);
        assert_eq!(
            out,
            json!({
                "installed": ["/units/a.service"],
                "changed": true,
                "start": "21:30",
                "until": "06:00",
                "summaries": "/state/night-YYYY-MM-DD.md",
            })
        );
    }

    #[test]
    fn a_time_that_is_not_a_time_of_day_writes_nothing() {
        let repo = repo("[runner]\nuntil = \"25:99\"\n");
        let os = Recording::default();
        let err = install(
            &os,
            repo.path(),
            "/bin/ns".into(),
            "/bin".into(),
            Path::new("/state"),
        )
        .unwrap_err();
        assert!(err.to_string().contains("runner.until"), "{err}");
        assert!(os.installed.borrow().is_empty());
    }

    #[test]
    fn remove_asks_the_os_to_remove_this_repositorys_runner() {
        let os = Recording::default();
        let out = remove(&os, Path::new("/work/repo")).unwrap();
        assert_eq!(out, json!({ "removed": true }));
        assert_eq!(*os.removed.borrow(), [PathBuf::from("/work/repo")]);
    }
}
