//! `ns`: the Nightshift CLI.

mod approvals;
mod areas;
mod artifact;
mod auto;
mod brief;
mod checks;
mod closing_line;
mod commands;
mod config;
mod containment;
mod conventions;
mod define;
mod deploy_guard;
mod deploy_page;
mod dispatch;
mod enforcement;
mod escapes;
mod file_changes;
mod filing;
mod filter;
mod finding;
mod finding_outcomes;
mod finish;
mod forge;
mod grades;
mod harness;
mod improve;
mod instructions;
mod labels;
mod layer;
mod lock;
mod manifest;
mod marker;
mod merge_guard;
mod merge_holds;
mod notify;
mod offers;
mod os;
mod places;
mod plan;
mod plan_risk;
mod policies;
mod record;
mod record_approval;
mod redact;
mod retired_skill;
mod retry;
mod review_case;
mod review_rounds;
mod rubric;
mod runlog;
mod scans;
mod settings;
mod signals;
mod skill;
mod stages;
mod state;
mod states;
mod status;
mod suggest;
mod summary;
mod supervise;
mod sync;
mod token_totals;
mod transcripts;
mod triage;
mod troubleshoot;
mod two_approvals;
mod ui;
mod until;
mod user_skill;
mod vcs;
mod versions;
mod withheld;
mod workspace;

#[cfg(test)]
mod testutil {
    use std::io::Write;
    use std::path::Path;
    use std::process::{Command, Stdio};

    /// Writes `contents` to `path` as a program a test can run.
    ///
    /// A child process writes the file, so this process never has it open for writing. If it did,
    /// a process another test thread started meanwhile would inherit that descriptor and keep the
    /// file busy until it execs, and running the program then fails with "text file busy".
    ///
    /// The file is left read-only, so a test cannot open it for writing itself: a program is
    /// changed by writing it again with this function, which renames a new file over the old one.
    pub fn program_write(path: &Path, contents: impl AsRef<[u8]>) {
        let mut child = Command::new("sh")
            .args([
                "-c",
                "cat >\"$0.new\" && chmod 555 \"$0.new\" && mv -f \"$0.new\" \"$0\"",
            ])
            .arg(path)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(contents.as_ref()).unwrap();
        drop(stdin);
        assert!(
            child.wait().unwrap().success(),
            "writing {}",
            path.display()
        );
    }

    #[test]
    fn a_written_program_runs() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("fake");
        program_write(&path, "#!/bin/sh\necho \"ran $1\"\n");
        let out = Command::new(&path).arg("once").output().unwrap();
        assert_eq!(out.stdout, b"ran once\n");
    }

    #[test]
    fn a_written_program_cannot_be_opened_for_writing() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("fake");
        program_write(&path, "#!/bin/sh\n");
        let err = std::fs::write(&path, "#!/bin/sh\necho changed\n").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn a_written_program_can_be_written_again() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("fake");
        program_write(&path, "#!/bin/sh\necho first\n");
        program_write(&path, "#!/bin/sh\necho second\n");
        let out = Command::new(&path).output().unwrap();
        assert_eq!(out.stdout, b"second\n");
    }
}

use clap::Parser;

#[derive(Parser)]
#[command(name = "ns", version)]
struct Cli {
    #[command(subcommand)]
    command: commands::Command,
}

fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    let allowed = containment::command_check(&args, containment::place_find());
    if let Err(e) = allowed
        .and_then(|()| dispatch::run(&args))
        .and_then(|()| commands::run(Cli::parse().command))
    {
        eprintln!("ns: {e:#}");
        std::process::exit(1);
    }
}
