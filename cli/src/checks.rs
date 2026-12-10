//! The repository's own checks (format, lint, tests), run on the unit's workspace. A pass is
//! remembered by what the workspace holds, so checking the same work twice runs them once.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result};

use crate::artifact;
use crate::markers;
use crate::os::Os;
use crate::vcs::Vcs;

/// The file holding the command that runs the repository's checks, read from the workspace. A
/// unit that changes it is held to its change; whether the change is good is for `review` to say.
pub(crate) const COMMAND_FILE: &str = ".nightshift/check";

pub struct Report {
    pub passed: bool,
    /// Whether the pass was remembered from an earlier run on the same work.
    pub cached: bool,
    /// What the checks printed. Empty when it was streamed or came from the cache.
    pub output: String,
}

/// The command that runs the repository's checks, if the workspace at `workspace` names one.
pub fn command_find(workspace: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(workspace.join(COMMAND_FILE)) {
        Ok(text) => Ok(Some(text.trim().to_string()).filter(|c| !c.is_empty())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("cannot read {COMMAND_FILE}")),
    }
}

/// Runs the checks on the workspace at `workspace`, unless they already passed on exactly what it
/// holds. `None` when the repository has no checks. With `stream`, the checks print as they run
/// and the report's output is empty. Checks still running after `timeout` are killed and failed.
/// They run with `env` on top of the environment `ns` was started with.
pub fn run(
    vcs: &dyn Vcs,
    os: &dyn Os,
    root: &Path,
    workspace: &Path,
    env: &BTreeMap<String, String>,
    stream: bool,
    timeout: Duration,
) -> Result<Option<Report>> {
    if let Some(problems) = markers_check(vcs, workspace)? {
        if stream {
            eprintln!("{problems}");
        }
        return Ok(Some(Report {
            passed: false,
            cached: false,
            output: if stream { String::new() } else { problems },
        }));
    }
    let Some(command) = command_find(workspace)? else {
        return Ok(None);
    };
    let remembered = vcs.state_dir_find(root)?.join("checks-passed");
    let entry = remembered.join(vcs.workspace_snapshot(workspace)?);
    if std::fs::read_to_string(&entry).is_ok_and(|c| c == command) {
        return Ok(Some(Report {
            passed: true,
            cached: true,
            output: String::new(),
        }));
    }
    let (passed, output) = execute(os, &command, workspace, env, stream, timeout)?;
    if passed {
        std::fs::create_dir_all(&remembered)?;
        std::fs::write(&entry, &command)?;
    }
    Ok(Some(Report {
        passed,
        cached: false,
        output,
    }))
}

/// The artifact naming the commit the repository's checks last ran on in a unit's workspace, and
/// whether they passed there, so `verify` knows when it need not run them again.
const LAST_RUN: &str = "checks.last";

/// Keeps, in the artifacts of `unit`, that `report` ran on `commit` and whether it passed. With
/// no report, as in a repository with no checks, it keeps none.
pub fn last_run_keep(
    workspace: &Path,
    unit: &str,
    commit: &str,
    report: Option<&Report>,
) -> Result<()> {
    let Some(report) = report else {
        return artifact::remove(workspace, unit, LAST_RUN);
    };
    let result = if report.passed { "passed" } else { "failed" };
    artifact::write(workspace, unit, LAST_RUN, &format!("{commit} {result}\n"))?;
    Ok(())
}

/// Whether the last run of the checks kept for `unit` passed, on `commit`.
pub fn passed_on(workspace: &Path, unit: &str, commit: &str) -> Result<bool> {
    let path = workspace.join(artifact::DIR).join(unit).join(LAST_RUN);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
    };
    Ok(text.trim() == format!("{commit} passed"))
}

/// What is wrong with the human-review markers in the files git tracks in `workspace`, one line
/// per file naming the file and line, or `None` when every marker reads. Files that are not text
/// are skipped.
fn markers_check(vcs: &dyn Vcs, workspace: &Path) -> Result<Option<String>> {
    let mut problems = Vec::new();
    for name in vcs.workspace_files_list(workspace)? {
        let Ok(text) = std::fs::read(workspace.join(&name)).map(String::from_utf8) else {
            continue;
        };
        let Ok(text) = text else { continue };
        if let Err(e) = markers::regions_read(&text) {
            problems.push(format!("{name}:{}: {e}", e.line()));
        }
    }
    Ok((!problems.is_empty()).then(|| problems.join("\n")))
}

fn execute(
    os: &dyn Os,
    command: &str,
    dir: &Path,
    env: &BTreeMap<String, String>,
    stream: bool,
    timeout: Duration,
) -> Result<(bool, String)> {
    // Streamed, the checks print to stderr, where `ns`'s own output stays clear of them.
    let script = if stream {
        format!("{{ {command}\n}} >&2")
    } else {
        format!("{{ {command}\n}} 2>&1")
    };
    let mut cmd = os.shell_command(&script);
    cmd.current_dir(dir).envs(env).stdin(Stdio::null());
    if !stream {
        cmd.stdout(Stdio::piped());
    }
    let done = os
        .process_run(cmd, b"", timeout)
        .context("cannot run the checks")?;
    let mut output = String::from_utf8_lossy(&done.stdout).into_owned();
    if done.success.is_none() {
        let note = format!(
            "The checks did not finish within {} seconds.",
            timeout.as_secs()
        );
        if stream {
            eprintln!("{note}");
        }
        output.push_str(&format!("\n{note}\n"));
    }
    Ok((done.success == Some(true), output))
}

/// The last `lines` lines of `output`, where a failure says what failed.
pub fn tail(output: &str, lines: usize) -> String {
    let all: Vec<&str> = output.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(passed: bool) -> Report {
        Report {
            passed,
            cached: false,
            output: String::new(),
        }
    }

    #[test]
    fn a_pass_kept_on_a_commit_counts_on_that_commit_only() {
        let tmp = tempfile::tempdir().unwrap();
        last_run_keep(tmp.path(), "7", "abc", Some(&report(true))).unwrap();
        assert!(passed_on(tmp.path(), "7", "abc").unwrap());
        assert!(!passed_on(tmp.path(), "7", "def").unwrap());
    }

    #[test]
    fn a_failure_after_a_pass_on_the_same_commit_is_not_a_pass() {
        let tmp = tempfile::tempdir().unwrap();
        last_run_keep(tmp.path(), "7", "abc", Some(&report(true))).unwrap();
        last_run_keep(tmp.path(), "7", "abc", Some(&report(false))).unwrap();
        assert!(!passed_on(tmp.path(), "7", "abc").unwrap());
    }

    #[test]
    fn no_run_kept_is_not_a_pass() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(!passed_on(tmp.path(), "7", "abc").unwrap());
        last_run_keep(tmp.path(), "7", "abc", Some(&report(true))).unwrap();
        last_run_keep(tmp.path(), "7", "abc", None).unwrap();
        assert!(!passed_on(tmp.path(), "7", "abc").unwrap());
    }
}
