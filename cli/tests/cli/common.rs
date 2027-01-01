use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tempfile::TempDir;

pub const LABEL_DESCRIPTIONS: [(&str, &str); 28] = [
    ("status:needs-triage", "Nobody has looked at this yet"),
    (
        "status:needs-define",
        "Too vague to build; waits for a spec",
    ),
    ("status:needs-repro", "A bug nobody has reproduced yet"),
    (
        "status:needs-info",
        "Waits for an answer in a comment, then for `ns unit triage`",
    ),
    ("status:ready-for-agent", "Ready for the agent to build"),
    (
        "status:wait",
        "Ready, but held back for now; ns leaves it alone",
    ),
    ("status:in-progress", "ns is working on this"),
    (
        "status:stuck",
        "A state failed every attempt or could not be proven; a person looks first",
    ),
    (
        "status:waiting-for-human",
        "Waiting for a person: a merge, hardware, credentials or a decision",
    ),
    (
        "status:split",
        "Split into child units; close it when they are done",
    ),
    ("status:wontfix", "Will not be done"),
    ("type:feat", "A new capability"),
    ("type:fix", "A bug fix"),
    ("type:docs", "Documentation only"),
    ("type:refactor", "A change that neither fixes nor adds"),
    ("type:test", "Tests only"),
    ("type:perf", "A faster way to do the same"),
    ("type:ci", "Continuous integration"),
    ("type:build", "The build or its dependencies"),
    ("type:chore", "Upkeep that is none of the above"),
    ("type:style", "Formatting only"),
    ("type:revert", "Undoes an earlier change"),
    ("priority:critical", "Drop everything"),
    ("priority:high", "Before new features"),
    ("priority:medium", "Next in line"),
    ("priority:low", "When there is room"),
    (
        "needs-human-merge",
        "A person merges this: it touches files the repository wants reviewed",
    ),
    (
        "accepted-with-findings",
        "A person let this ship with review findings still open",
    ),
];

/// `word` is `approved` or `cleared`. For a plan, `texts` holds the spec (or else the title and the
/// description) and then the plan.
pub fn approval_line(word: &str, subject: &str, texts: &[&str]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for text in texts {
        hash.update((text.trim().len() as u64).to_be_bytes());
        hash.update(text.trim().as_bytes());
    }
    let of: String = hash.finalize()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("<!-- ns:{word} {subject} {of} -->")
}

pub fn cleared_arms(issues: &str) -> String {
    let issues: Vec<serde_json::Value> = serde_json::from_str(&format!("[{issues}]")).unwrap();
    issues
        .iter()
        .map(|issue| {
            let texts = [&issue["title"], &issue["body"]].map(|t| t.as_str().unwrap_or_default());
            let comment = serde_json::json!([[{
                "id": 1, "user": { "login": "ann" }, "author_association": "OWNER",
                "created_at": "2026-11-05T10:00:00Z",
                "body": approval_line("cleared", "intent", &texts),
            }]]);
            let number = &issue["number"];
            format!("*/issues/{number}/comments*) cat <<'EOF'\n{comment}\nEOF\n;;\n")
        })
        .collect()
}

pub fn labels_json(labels: &[&str]) -> String {
    let items: Vec<String> = labels
        .iter()
        .map(|n| {
            let d = LABEL_DESCRIPTIONS
                .iter()
                .find(|(name, _)| name == n)
                .map_or("", |(_, d)| *d);
            format!(r#"{{"name":"{n}","description":"{d}"}}"#)
        })
        .collect();
    format!("[{}]", items.join(","))
}

pub const HANG_GUARD: Duration = Duration::from_mins(10);

/// For a limit that a process must reach, but only once it has got as far as the test needs, which
/// takes a slow machine longer. `reached` is given a limit in seconds, and answers `None` when the
/// limit came first.
pub fn limit_reached<T>(mut reached: impl FnMut(u64) -> Option<T>) -> T {
    let mut seconds = 1;
    loop {
        if let Some(told) = reached(seconds) {
            return told;
        }
        seconds = seconds.checked_mul(2).unwrap();
        assert!(seconds < HANG_GUARD.as_secs(), "never got far enough");
    }
}

/// Not left to the close: a process another test starts can hold a copy of the file until it execs.
pub fn lock_let_go(file: &std::fs::File) {
    file.unlock().unwrap();
}

pub fn wait_until(running: &mut [&mut Child], what: &str, mut there: impl FnMut() -> bool) {
    let started = Instant::now();
    while !there() {
        let ended = running.iter_mut().all(|c| c.try_wait().unwrap().is_some());
        assert!(!ended || there(), "ns ended before {what}");
        assert!(started.elapsed() < HANG_GUARD, "never {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

struct Written {
    bytes: Arc<Mutex<Vec<u8>>>,
    reader: JoinHandle<()>,
}

impl Written {
    fn of(mut pipe: impl Read + Send + 'static) -> Written {
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&bytes);
        let reader = std::thread::spawn(move || {
            let mut chunk = [0; 4096];
            while let Ok(n @ 1..) = pipe.read(&mut chunk) {
                kept.lock().unwrap().extend(&chunk[..n]);
            }
        });
        Written { bytes, reader }
    }

    fn so_far(&self) -> Vec<u8> {
        self.bytes.lock().unwrap().clone()
    }

    /// `None` when the pipe did not close before `until`, as when a process the child left behind
    /// holds it open.
    fn all(&self, until: Instant) -> Option<Vec<u8>> {
        while !self.reader.is_finished() {
            if Instant::now() >= until {
                return None;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Some(self.so_far())
    }
}

/// What the child started is not killed: a harness has a process group of its own, which only `ns`
/// knows.
pub fn output_wait(child: Child) -> Output {
    output_wait_for(child, HANG_GUARD)
}

fn output_wait_for(mut child: Child, limit: Duration) -> Output {
    let stdout = Written::of(child.stdout.take().unwrap());
    let stderr = Written::of(child.stderr.take().unwrap());
    let until = Instant::now().checked_add(limit).unwrap();
    let hung = |why: &str| -> ! {
        panic!(
            "{why}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&stdout.so_far()),
            String::from_utf8_lossy(&stderr.so_far())
        )
    };
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= until {
            child.kill().unwrap();
            child.wait().unwrap();
            hung("killed, for it never ended");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let (Some(out), Some(err)) = (stdout.all(until), stderr.all(until)) else {
        hung("it ended, but something it started never closed its output");
    };
    Output {
        status,
        stdout: out,
        stderr: err,
    }
}

pub fn lock_wait_seen(ns: &mut Child) {
    let pid = format!(" {} ", ns.id());
    // The kernel lists a process that waits for a lock after an arrow.
    wait_until(&mut [ns], "it waited for the lock", || {
        std::fs::read_to_string("/proc/locks")
            .unwrap()
            .lines()
            .any(|l| l.contains("->") && l.contains(&pid))
    });
}

/// The settings with three reviewers and three verifiers where they name no number, so that a test
/// has a review with every kind of session in it.
pub fn reviewed_by_three(settings: &str) -> String {
    let lines: String = ["sessions", "verifiers"]
        .iter()
        .filter(|key| !settings.lines().any(|line| line.starts_with(*key)))
        .map(|key| format!("{key} = 3\n"))
        .collect();
    match settings.split_once("[review]\n") {
        Some((before, after)) => format!("{before}[review]\n{lines}{after}"),
        None => format!("{settings}\n[review]\n{lines}"),
    }
}

pub struct Repo {
    _tmp: TempDir,
    pub path: PathBuf,
}

impl Repo {
    pub fn new() -> Repo {
        let repo = Repo::bare();
        std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
        std::fs::write(
            repo.path.join(".nightshift/nightshift.toml"),
            reviewed_by_three("layer = \"factory\"\n"),
        )
        .unwrap();
        git(&repo.path, &["add", ".nightshift/nightshift.toml"]);
        git(&repo.path, &["commit", "-q", "-m", "add the factory"]);
        repo
    }

    /// A repository `ns init` never ran in.
    pub fn bare() -> Repo {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("repo");
        std::fs::create_dir(&path).unwrap();
        git(&path, &["init", "-q", "-b", "main"]);
        git(&path, &["commit", "-q", "--allow-empty", "-m", "init"]);
        let origin = tmp.path().join("origin.git");
        git(
            tmp.path(),
            &["init", "-q", "--bare", "-b", "main", "origin.git"],
        );
        git(
            &path,
            &["remote", "add", "origin", &origin.to_string_lossy()],
        );
        Repo { _tmp: tmp, path }
    }

    /// Does nothing once a unit has a workspace, so a test may leave the remote without `main` from
    /// then on.
    pub fn main_publish_first(&self) {
        let dir = self.path.parent().unwrap();
        let published = dir.join("origin.git/refs/heads/main").exists();
        if !published && !dir.join("repo.workspaces").exists() {
            git(&self.path, &["push", "-q", "origin", "main"]);
        }
    }

    /// Gives the unit its workspace now, from what the main checkout is on, and not from the base
    /// branch once it runs.
    pub fn unit_start_here(&self, unit: &str) {
        self.main_publish_first();
        assert_cmd::Command::cargo_bin("ns")
            .unwrap()
            .args(["workspace", "new", unit, "--base", "HEAD"])
            .current_dir(&self.path)
            .assert()
            .success();
    }

    pub fn workspace(&self, unit: &str) -> PathBuf {
        self.path
            .parent()
            .unwrap()
            .join("repo.workspaces")
            .join(unit)
    }

    pub fn set_check(&self, command: &str) {
        std::fs::create_dir_all(self.path.join(".nightshift")).unwrap();
        std::fs::write(self.path.join(".nightshift/check"), command).unwrap();
        git(&self.path, &["add", ".nightshift/check"]);
        git(&self.path, &["commit", "-q", "-m", "set the checks"]);
    }

    /// As a pinned repository has them, so that a sync leaves the working tree as it was.
    pub fn hooks_commit(&self) {
        std::fs::create_dir_all(self.path.join(".claude")).unwrap();
        std::fs::write(
            self.path.join(".claude/settings.json"),
            r#"{
  "hooks": {
    "SessionStart": [
      {
        "hooks": [
          {
            "command": "command -v ns >/dev/null 2>&1 && ns hook run session-start || true",
            "type": "command"
          }
        ]
      }
    ],
    "PreToolUse": [
      {
        "hooks": [
          {
            "command": "command -v ns >/dev/null 2>&1 && ns hook run pre-tool || true",
            "type": "command"
          }
        ],
        "matcher": "Bash"
      },
      {
        "hooks": [
          {
            "command": "command -v ns >/dev/null 2>&1 && ns hook run pre-tool || true",
            "type": "command"
          }
        ],
        "matcher": "^(?!(Bash|Read|Glob|Grep)$)"
      }
    ],
    "UserPromptSubmit": [
      {
        "hooks": [
          {
            "command": "command -v ns >/dev/null 2>&1 && ns hook run prompt || true",
            "type": "command"
          }
        ]
      }
    ],
    "Stop": [
      {
        "hooks": [
          {
            "command": "command -v ns >/dev/null 2>&1 && ns hook run finish || true",
            "type": "command"
          }
        ]
      }
    ]
  }
}
"#,
        )
        .unwrap();
        git(&self.path, &["add", ".claude/settings.json"]);
        git(&self.path, &["commit", "-q", "-m", "commit the hooks"]);
    }

    pub fn branches(&self) -> Vec<String> {
        git(&self.path, &["branch", "--format=%(refname:short)"])
            .lines()
            .map(String::from)
            .collect()
    }
}

/// Removes the file, when there is one.
pub fn file_clear(path: &Path) {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        removed => removed.unwrap(),
    }
}

/// A child process writes the file, so this process never has it open for writing. If it did, a
/// process another test thread started meanwhile would inherit that descriptor and keep the file
/// busy until it execs, and running the script then fails with "text file busy".
///
/// The file is left read-only, so a test cannot open it for writing itself: call this again to
/// change it, which renames a new file over the old one.
pub fn script(bin: &Path, name: &str, body: &str) {
    use std::io::Write;
    let path = bin.join(name);
    let mut child = Command::new("sh")
        .args([
            "-c",
            "cat >\"$0.new\" && chmod 555 \"$0.new\" && mv -f \"$0.new\" \"$0\"",
        ])
        .arg(&path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    write!(stdin, "#!/bin/sh\n{body}\n").unwrap();
    drop(stdin);
    assert!(
        child.wait().unwrap().success(),
        "writing {}",
        path.display()
    );
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn a_child_that_hangs_is_killed_and_what_it_printed_is_told() {
    let mut limit = Duration::from_millis(100);
    // A slow machine may reach the limit before the child printed, so it gets longer.
    loop {
        // What the child started holds its pipes open past the kill.
        let child = Command::new("sh")
            .args(["-c", "echo said; sleep 20 & wait"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let failed = std::panic::catch_unwind(|| output_wait_for(child, limit));
        let told = failed.unwrap_err().downcast::<String>().unwrap();
        assert!(told.contains("never ended"), "{told}");
        if told.contains("stdout: said") {
            return;
        }
        limit *= 2;
    }
}

#[test]
fn a_child_that_leaves_its_output_open_does_not_hang_the_test() {
    let child = Command::new("sh")
        .args(["-c", "sleep 20 & exit 0"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let limit = Duration::from_millis(100);
    let failed = std::panic::catch_unwind(|| output_wait_for(child, limit));
    assert!(failed.unwrap_err().downcast::<String>().is_ok());
}

pub fn path_with_git_alone(repo: &Repo) -> PathBuf {
    let dir = repo.path.parent().unwrap().join("git-alone");
    std::fs::create_dir_all(&dir).unwrap();
    let path = std::env::var_os("PATH").unwrap();
    let git = std::env::split_paths(&path)
        .map(|d| d.join("git"))
        .find(|p| p.is_file());
    std::os::unix::fs::symlink(git.unwrap(), dir.join("git")).unwrap();
    dir
}
