//! The repository's own scan scripts and commit hook, run in a scratch repository. A shell
//! script stands in for each scanner, so no test downloads one.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

use crate::common::script;

struct Scratch {
    dir: TempDir,
}

impl Scratch {
    /// A repository with this one's scan scripts and pre-commit hook, no scanner installed,
    /// and a `ci-local.sh` that says it ran.
    fn new() -> Self {
        let scratch = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let repo = scratch.repo();
        for file in [
            "scripts/scanner.sh",
            "scripts/scan-secrets.sh",
            "scripts/scan-dependencies.sh",
            ".githooks/pre-commit",
            ".githooks/pre-push",
        ] {
            // Linked, not copied, so the test runs the files as they are.
            let to = repo.join(file);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(from.join(file), to).unwrap();
        }
        executable(&repo.join("scripts/ci-local.sh"), "echo checks ran >&2\n");
        std::fs::create_dir_all(repo.join("cli")).unwrap();
        std::fs::write(repo.join("cli/Cargo.lock"), "one\n").unwrap();
        std::fs::write(repo.join("notes.md"), "one\n").unwrap();
        scratch.ok("git", &["init", "-q", "-b", "main"]);
        scratch.ok("git", &["add", "."]);
        scratch.ok("git", &["commit", "-q", "-m", "one"]);
        scratch.ok("git", &["config", "core.hooksPath", ".githooks"]);
        scratch
    }

    fn repo(&self) -> PathBuf {
        self.dir.path().join("repo")
    }

    fn run(&self, program: &str, args: &[&str]) -> Output {
        let mut command = Command::new(program);
        // A hook that runs these tests names its own repository in these.
        for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            command.env_remove(name);
        }
        command
            .args(args)
            .current_dir(self.repo())
            .env("XDG_CACHE_HOME", self.dir.path().join("cache"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap()
    }

    fn ok(&self, program: &str, args: &[&str]) -> String {
        let out = self.run(program, args);
        assert!(out.status.success(), "{program} {args:?}: {}", stderr(&out));
        String::from_utf8(out.stdout).unwrap()
    }

    /// Puts a script where `scanner.sh path` looks for the pinned `name`.
    fn scanner_install(&self, name: &str, script: &str) {
        let asked = stderr(&self.run("scripts/scanner.sh", &["path", name]));
        let version = asked.split_whitespace().nth(1).unwrap();
        let kept = self
            .dir
            .path()
            .join(format!("cache/nightshift/scanners/{name}-{version}/{name}"));
        executable(&kept, script);
    }

    fn commit(&self, file: &str, text: &str) -> Output {
        std::fs::write(self.repo().join(file), text).unwrap();
        self.ok("git", &["add", file]);
        self.run("git", &["commit", "-q", "-m", "two"])
    }
}

fn executable(path: &Path, text: &str) {
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir).unwrap();
    script(dir, path.file_name().unwrap().to_str().unwrap(), text);
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn a_commit_with_no_scanner_goes_through_and_says_it_was_not_scanned() {
    let scratch = Scratch::new();
    let out = scratch.commit("notes.md", "two\n");
    let said = stderr(&out);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("NOT scanned for secrets"), "{said}");
    assert!(said.contains("scripts/scanner.sh install"), "{said}");
    assert!(said.contains("checks ran"), "{said}");
}

#[test]
fn a_scan_asked_for_by_name_fails_with_no_scanner() {
    let scratch = Scratch::new();
    for script in ["scripts/scan-secrets.sh", "scripts/scan-dependencies.sh"] {
        let out = scratch.run(script, &[]);
        assert_eq!(out.status.code(), Some(1), "{script}: {}", stderr(&out));
    }
}

#[test]
fn a_staged_secret_stops_the_commit() {
    let scratch = Scratch::new();
    scratch.scanner_install("betterleaks", "if grep -q '^+a-secret'; then exit 3; fi\n");
    let out = scratch.commit("notes.md", "a-secret\n");
    let said = stderr(&out);
    assert!(!out.status.success(), "{said}");
    assert!(said.contains(".betterleaksignore"), "{said}");
    assert!(!said.contains("checks ran"), "{said}");

    let out = scratch.commit("notes.md", "two\n");
    assert!(out.status.success(), "{}", stderr(&out));
}

/// A comment on a line could otherwise accept a finding with no reason, in any file.
#[test]
fn neither_scan_obeys_a_comment_that_allows_a_line() {
    let scratch = Scratch::new();
    scratch.scanner_install(
        "betterleaks",
        "case \" $* \" in *' --no-allow-signatures '*) exit 0 ;; esac\nexit 1\n",
    );
    scratch.ok("scripts/scan-secrets.sh", &[]);
    scratch.ok("scripts/scan-secrets.sh", &["--staged"]);
}

#[test]
fn a_push_scans_the_commit_it_pushes_and_not_head() {
    let scratch = Scratch::new();
    scratch.ok("git", &["init", "-q", "--bare", "../remote"]);
    scratch.ok("git", &["switch", "-q", "-c", "other"]);
    assert!(scratch.commit("notes.md", "two\n").status.success());
    let other = scratch.ok("git", &["rev-parse", "other"]);
    scratch.ok("git", &["switch", "-q", "main"]);
    let refuse_other = format!(
        "case \"$*\" in *--revision={}*) exit 1 ;; esac\n",
        other.trim()
    );
    scratch.scanner_install("betterleaks", &refuse_other);

    let out = scratch.run("git", &["push", "-q", "../remote", "other"]);
    assert!(!out.status.success(), "{}", stderr(&out));
    scratch.ok("git", &["push", "-q", "../remote", "main"]);
}

#[test]
fn a_push_scans_the_dependencies_of_the_commit_it_pushes_and_not_of_the_checkout() {
    let scratch = Scratch::new();
    scratch.ok("git", &["init", "-q", "--bare", "../remote"]);
    scratch.ok("git", &["update-ref", "refs/remotes/origin/main", "main"]);
    scratch.ok("git", &["switch", "-q", "-c", "other"]);
    let out = scratch.commit("cli/Cargo.lock", "vulnerable\n");
    assert!(out.status.success(), "{}", stderr(&out));
    scratch.ok("git", &["switch", "-q", "main"]);
    scratch.scanner_install(
        "osv-scanner",
        "for file; do :; done; if grep -q vulnerable \"$file\"; then exit 1; fi\n",
    );
    let out = scratch.run("git", &["push", "-q", "../remote", "other"]);
    let said = stderr(&out);
    assert!(!out.status.success(), "{said}");
    assert!(said.contains("known vulnerability"), "{said}");
    scratch.ok("git", &["push", "-q", "../remote", "main"]);
}

#[test]
fn a_push_of_a_commit_with_no_lockfile_scans_no_dependency() {
    let scratch = Scratch::new();
    scratch.ok("git", &["init", "-q", "--bare", "../remote"]);
    scratch.ok("git", &["update-ref", "refs/remotes/origin/main", "main"]);
    scratch.scanner_install("osv-scanner", "for file; do :; done; [ -e \"$file\" ]\n");
    let tree = scratch.ok("git", &["rev-parse", "HEAD:scripts"]);
    let alone = scratch.ok("git", &["commit-tree", "-m", "alone", tree.trim()]);
    let to = format!("{}:refs/heads/alone", alone.trim());
    let out = scratch.run("git", &["push", "-q", "../remote", &to]);
    let said = stderr(&out);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("has no cli/Cargo.lock"), "{said}");
}

#[test]
fn a_lockfile_git_cannot_read_is_not_a_missing_one() {
    for unread in ["HEAD:cli/Cargo.lock", "HEAD:cli"] {
        let scratch = Scratch::new();
        scratch.scanner_install("osv-scanner", "exit 0\n");
        let out = scratch.commit("cli/Cargo.lock", "another\n");
        assert!(out.status.success(), "{}", stderr(&out));
        let id = scratch.ok("git", &["rev-parse", unread]);
        let (start, rest) = id.trim().split_at(2);
        let object = format!(".git/objects/{start}/{rest}");
        std::fs::remove_file(scratch.repo().join(object)).unwrap();
        let args = ["--if-installed", "--revision", "HEAD"];
        let out = scratch.run("scripts/scan-dependencies.sh", &args);
        let said = stderr(&out);
        assert!(!out.status.success(), "{said}");
        assert!(!said.contains("has no cli/Cargo.lock"), "{said}");
    }
}

#[test]
fn a_scanner_that_breaks_stops_the_commit() {
    let scratch = Scratch::new();
    // Which it says with the 1 that it would also give for a finding, were it not told another.
    scratch.scanner_install("betterleaks", "cat >/dev/null\nexit 1\n");
    let out = scratch.commit("notes.md", "two\n");
    let said = stderr(&out);
    assert!(!out.status.success(), "{said}");
    assert!(said.contains("the scanner failed"), "{said}");
    assert!(!said.contains("looks like a secret"), "{said}");
}

#[test]
fn only_a_change_to_what_the_dependency_scan_reads_asks_for_it() {
    let scratch = Scratch::new();
    let changed = || {
        scratch
            .ok("scripts/scan-dependencies.sh", &["--changed", "base"])
            .trim()
            .to_string()
    };
    scratch.ok("git", &["branch", "base"]);
    assert!(scratch.commit("notes.md", "two\n").status.success());
    assert_eq!(changed(), "false");
    assert!(scratch.commit("cli/Cargo.lock", "two\n").status.success());
    assert_eq!(changed(), "true");
}
