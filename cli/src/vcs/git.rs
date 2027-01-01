use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use anyhow::{bail, Context, Result};

use super::{
    Added, Before, CommitChange, Compared, Conflict, EpochNanos, FileKind, NoCheckout, OnConflict,
    OnlyCommit, Rebase, RemoteCommitHelp, Rework, Unfinished, Vcs, Written,
};
use crate::containment::Guarded;
use crate::{leftover, lock, os, retry};

const TRANSIENT: [&str; 10] = [
    "could not resolve host",
    "temporary failure in name resolution",
    "network is unreachable",
    "connection",
    "timed out",
    "remote end hung up",
    "early eof",
    "ssh: connect to host",
    "returned error: 5",
    "returned error: 429",
];

/// Git writes and removes the record of a workspace file by file, and another git that reads the
/// records at that instant dies on a file that is empty or gone, or on a directory that is gone.
const RECORD_CHANGING: [&str; 4] = [
    "/commondir",
    "/locked'",
    "invalid path '",
    "could not create directory of '",
];

/// Another fetch moves the ref or has just done so, and the next try finds it where it is to be.
/// What git says of a lock differs by version.
const REF_MOVED: [&str; 3] = [
    "incorrect old value provided",
    "cannot lock ref",
    "reference already exists",
];

/// With the wait doubled each time, a lock that stays is given up after about 2.5 seconds.
const REF_TRIES: u32 = 8;

const RECORD_TRIES: u32 = 100;

const STAGED: &str = "ns: work staged and not committed, held for a rebase";
const UNSTAGED: &str = "ns: work not staged, held for a rebase";

const COMMIT_FETCH_LIMIT: Duration = Duration::from_mins(5);

const RECORD_DELAY: Duration = Duration::from_millis(20);

const PUSH_SHOWN_BYTES_MAX: usize = 4000;

pub struct Git {
    retry_delay: Duration,
    record_delay: Duration,
    commit_fetch_limit: Duration,
}

impl Git {
    pub fn new() -> Git {
        Git {
            retry_delay: retry::DELAY,
            record_delay: RECORD_DELAY,
            commit_fetch_limit: COMMIT_FETCH_LIMIT,
        }
    }

    /// For a command that reads the record of every workspace. Git does so before it changes
    /// anything, but in a `worktree add` that also makes the branch.
    fn records_run(&self, dir: &Path, args: &[&str]) -> Result<String> {
        // A plain loop, not `retry::retry`: this is a local read of an instant's gap, and that
        // helper prints each wait and doubles it.
        for _ in 1..RECORD_TRIES {
            let result = run(dir, args);
            if retry::error_says(&result, &RECORD_CHANGING).is_none() {
                return result;
            }
            std::thread::sleep(self.record_delay);
        }
        run(dir, args)
    }

    /// Nothing is printed of a try that lost to another fetch, for that is usual when units start
    /// at once.
    fn ref_fetch(&self, root: &Path, into: &str) -> Result<()> {
        let mut delay = self.record_delay;
        for _ in 1..REF_TRIES {
            let result = self.remote_run(root, &["fetch", "origin", into]);
            if retry::error_says(&result, &REF_MOVED).is_none() {
                return result.map(drop);
            }
            std::thread::sleep(delay);
            delay = delay.saturating_mul(2);
        }
        let last = self.remote_run(root, &["fetch", "origin", into]);
        if retry::error_says(&last, &REF_MOVED).is_some() {
            return last.map(drop).with_context(|| {
                format!(
                    "another git holds the ref of {into}, or left its `.lock` file below \
                     `refs/remotes/origin` of the git directory"
                )
            });
        }
        last.map(drop)
    }

    /// Only for calls that leave the same result when made twice.
    fn remote_run(&self, dir: &Path, args: &[&str]) -> Result<String> {
        retry::retry(self.retry_delay, || run(dir, args), transient_find)
    }

    fn push_run(&self, dir: &Path, args: &[&str]) -> Result<()> {
        let failure = |out: &Output| {
            format!(
                "git {} failed: {}",
                args.join(" "),
                end_keep(&String::from_utf8_lossy(&out.stderr), PUSH_SHOWN_BYTES_MAX)
            )
        };
        let out = retry::retry(
            self.retry_delay,
            || output(dir, args, None),
            |r| {
                let out = r.as_ref().ok().filter(|o| !o.status.success())?;
                retry::says(&String::from_utf8_lossy(&out.stderr), &TRANSIENT).then(|| failure(out))
            },
        )?;
        if out.status.success() {
            return Ok(());
        }
        let printed = end_keep(&String::from_utf8_lossy(&out.stdout), PUSH_SHOWN_BYTES_MAX);
        if printed.is_empty() {
            bail!("{}", failure(&out));
        }
        bail!("{}\nIt printed:\n{printed}", failure(&out))
    }

    fn commit_fetch(&self, path: &Path, commit: &str) -> Result<()> {
        if !succeeds(path, &["cat-file", "-e", &format!("{commit}^{{commit}}")]) {
            let args = ["fetch", "-q", "--no-recurse-submodules", "origin", commit];
            retry::retry(
                self.retry_delay,
                || run_within(path, &args, self.commit_fetch_limit),
                transient_find,
            )?;
        }
        Ok(())
    }
}

/// For a repository whose files somebody else may have written: the user's settings can name a
/// directory of the repository itself as that of the hooks.
const NO_HOOKS: &str = "core.hooksPath=/dev/null";

/// Without `base`, the commit has no parent and holds only `files`.
fn commit_make(path: &Path, base: Option<&str>, files: &[Added], message: &str) -> Result<String> {
    // A scratch index, so that the workspace's own is left alone.
    let git_dir = run(path, &["rev-parse", "--absolute-git-dir"])?;
    let index = Path::new(&git_dir).join("ns-publish-index");
    leftover::file_remove(&index);
    let commit = (|| {
        if let Some(base) = base {
            run_with(path, &["read-tree", base], &index)?;
        }
        for file in files {
            let blob = run(
                path,
                &[
                    "hash-object",
                    "-w",
                    "--no-filters",
                    "--",
                    &file.from.to_string_lossy(),
                ],
            )?;
            run_with(
                path,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("100644,{blob},{}", file.to),
                ],
                &index,
            )?;
        }
        let tree = run_with(path, &["write-tree"], &index)?;
        let mut args = vec!["commit-tree", &tree, "-m", message];
        args.extend(base.iter().flat_map(|base| ["-p", *base]));
        run(path, &args)
    })();
    leftover::file_remove(&index);
    commit
}

impl Vcs for Git {
    /// Every push, not only a forced one: `ns` pushes a unit's branch itself.
    fn guarded_get(&self) -> Guarded {
        Guarded {
            commands: &["git push"],
            files: &["~/.git-credentials", "~/.config/git/credentials"],
            // Where `state_dir_find` puts the approvals, the run log and the locks.
            kept: &["/**/.git/ns/"],
        }
    }

    fn root_find(&self, from: &Path) -> Result<PathBuf> {
        let all = self.workspaces_list(from)?;
        all.into_iter().next().context("git lists no worktree")
    }

    fn workspaces_list(&self, from: &Path) -> Result<Vec<PathBuf>> {
        let list = self.records_run(from, &["worktree", "list", "--porcelain"])?;
        let named = list.lines().filter_map(|l| l.strip_prefix("worktree "));
        Ok(named.map(PathBuf::from).collect())
    }

    fn workspace_find(&self, from: &Path) -> Result<PathBuf> {
        let args = ["rev-parse", "--show-toplevel"];
        let out = command_at(from, &args)?.output();
        let mut top = match printed(&args, out.context("cannot run git")?) {
            Ok(top) => top,
            Err(e) if checkout_refused(from)? => return Err(e),
            Err(e) => return Err(NoCheckout(format!("{e:#}")).into()),
        };
        if top.last() == Some(&b'\n') {
            top.pop();
        }
        Ok(PathBuf::from(std::ffi::OsString::from_vec(top)))
    }

    fn remote_addresses_list(&self, path: &Path) -> Result<Vec<String>> {
        // `git remote` also lists a name that only the user's own settings mention, such as one with
        // `remote.origin.prune`; a remote that exists has an address.
        let by_address = [
            "config",
            "--name-only",
            "--get-regexp",
            r"^remote\..*\.url$",
        ];
        if !succeeds(path, &by_address) {
            return Ok(Vec::new());
        }
        let keys = run(path, &by_address)?;
        let names = keys
            .lines()
            .filter_map(|key| key.strip_prefix("remote.")?.strip_suffix(".url"));
        // As git would use it, after the user's `url.<base>.insteadOf`.
        names
            .map(|name| run(path, &["remote", "get-url", name]))
            .collect()
    }

    fn origin_address_get(&self, path: &Path) -> Result<Option<String>> {
        if !succeeds(path, &["config", "--get", "remote.origin.url"]) {
            return Ok(None);
        }
        run(path, &["remote", "get-url", "origin"]).map(Some)
    }

    fn history_is_cut(&self, root: &Path) -> Result<bool> {
        Ok(run(root, &["rev-parse", "--is-shallow-repository"])? == "true")
    }

    fn branch_is_here(&self, root: &Path, branch: &str) -> bool {
        branch_exists(root, branch)
    }

    fn workspace_create(
        &self,
        root: &Path,
        path: &Path,
        branch: &str,
        base: Option<&str>,
    ) -> Result<()> {
        let path = path.to_string_lossy();
        exclude(root, ".ns/")?;
        if !branch_exists(root, branch) {
            let base = run(root, &["rev-parse", base.unwrap_or("HEAD")])?;
            // First, for a branch that is there is taken to have its base.
            run(root, &["update-ref", &base_ref(branch), &base])?;
            run(root, &["branch", branch, &base])?;
        }
        self.records_run(root, &["worktree", "add", &path, branch])?;
        Ok(())
    }

    fn workspace_init(&self, path: &Path) -> Result<()> {
        run(path, &["-c", NO_HOOKS, "init", "-q"])?;
        self.workspace_changes_commit(path, "the first commit")
    }

    fn workspace_changes_commit(&self, path: &Path, message: &str) -> Result<()> {
        run(path, &["-c", NO_HOOKS, "add", "--all", "--force"])?;
        run(
            path,
            &[
                "-c",
                NO_HOOKS,
                "-c",
                "user.name=ns",
                "-c",
                "user.email=ns@localhost",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "--no-verify",
                "--allow-empty",
                "--allow-empty-message",
                "--cleanup=verbatim",
                "-m",
                message,
            ],
        )?;
        Ok(())
    }

    fn workspace_change_apply(&self, path: &Path, change: &Path) -> Result<()> {
        let file = change.to_str().context("the path is not UTF-8")?;
        run(
            path,
            &["-c", NO_HOOKS, "apply", "--whitespace=nowarn", "--", file],
        )?;
        Ok(())
    }

    fn state_dir_find(&self, root: &Path) -> Result<PathBuf> {
        let common = run(
            root,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )?;
        Ok(Path::new(&common).join("ns"))
    }

    fn path_is_ignored(&self, root: &Path, path: &Path) -> Result<bool> {
        // Git refuses a path that goes through a link.
        let path = std::fs::canonicalize(path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let out = command(root, &["check-ignore", "--quiet", "--"])
            .arg(&path)
            .output()
            .context("cannot run git")?;
        match out.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            Some(_) | None => bail!(
                "cannot tell whether {} is ignored: {}",
                path.display(),
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        }
    }

    fn ignore_add(&self, root: &Path, pattern: &str) -> Result<()> {
        exclude(root, pattern)
    }

    fn workspace_base_find(&self, path: &Path) -> Result<String> {
        let branch = branch_find(path)?;
        run(path, &["rev-parse", &base_ref(&branch)])
    }

    fn change_diff(&self, path: &Path, base: &str, head: &str) -> Result<String> {
        run(
            path,
            &[
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                &format!("{base}..{head}"),
            ],
        )
    }

    fn workspace_rework_compare(&self, path: &Path, before: &Before, base: &str) -> Result<Rework> {
        let was = format!("{}..{}", before.base, before.head);
        let now = format!("{base}..HEAD");
        // Git pairs two commits only when they are alike enough, and prints an unpaired one with no
        // diff.
        let comparison = run(
            path,
            &[
                "range-diff",
                "--no-color",
                "--creation-factor=999",
                &was,
                &now,
            ],
        )?;
        let files_of = |range: &str| {
            run(
                path,
                &[
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    "--no-renames",
                    "--src-prefix=a/",
                    "--dst-prefix=b/",
                    range,
                ],
            )
            .map(|text| patch_files(&text))
        };
        let (was, now) = (files_of(&was)?, files_of(&now)?);
        let mut files: Vec<String> = was
            .keys()
            .chain(now.keys())
            .filter(|file| was.get(*file) != now.get(*file))
            .cloned()
            .collect();
        files.sort();
        files.dedup();
        let outside = files
            .iter()
            .filter(|file| !was.contains_key(*file))
            .cloned()
            .collect();
        Ok(Rework {
            comparison,
            files,
            outside,
            brought: files_changed(path, &before.base, base)?,
        })
    }

    fn files_changed(&self, path: &Path, base: &str, head: &str) -> Result<Vec<String>> {
        files_changed(path, base, head)
    }

    fn change_same(&self, path: &Path, from: &Before, to: &Before) -> Result<Compared> {
        Ok(rebase_compare(path, from, to).unwrap_or_else(|e| Compared::Unknown(format!("{e:#}"))))
    }

    fn workspace_file_kind(&self, path: &Path, rev: &str, file: &str) -> Result<FileKind> {
        let entry = run(path, &["ls-tree", "-z", "--full-tree", rev, "--", file])?;
        Ok(match entry.split(' ').next() {
            Some("") | None => FileKind::Missing,
            Some("100644" | "100755") => FileKind::Plain,
            Some("040000") => FileKind::Directory,
            Some(_) => FileKind::Other,
        })
    }

    fn workspace_file_read(&self, path: &Path, rev: &str, file: &str) -> Result<Option<String>> {
        let object = format!("{rev}:{file}");
        if !succeeds(path, &["cat-file", "-e", &object]) {
            return Ok(None);
        }
        let out = command(path, &["show", &object])
            .output()
            .context("cannot run git")?;
        if !out.status.success() {
            bail!(
                "git show {object} failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(Some(String::from_utf8_lossy(&out.stdout).into_owned()))
    }

    fn workspace_files_in(&self, path: &Path, rev: &str, dir: &str) -> Result<Vec<String>> {
        let inside = format!("{dir}/");
        let entries = run(path, &["ls-tree", "-z", "--full-tree", rev, "--", &inside])?;
        Ok(entries
            .split('\0')
            .filter_map(|entry| entry.split_once('\t'))
            .filter(|(about, _)| about.starts_with("100"))
            .map(|(_, name)| name.to_string())
            .collect())
    }

    fn workspace_file_known(&self, path: &Path, file: &str) -> Result<bool> {
        if !succeeds(path, &["rev-parse", "--verify", "--quiet", "HEAD"]) {
            return Ok(false);
        }
        let args = [
            "log",
            "-1",
            "--format=%H",
            "--full-history",
            "HEAD",
            "--",
            file,
        ];
        Ok(!run(path, &args)?.is_empty())
    }

    fn commit_find(&self, path: &Path, rev: &str) -> Result<String> {
        let spec = format!("{rev}^{{commit}}");
        run(path, &["rev-parse", "--verify", "--end-of-options", &spec])
            .with_context(|| format!("there is no commit {rev}"))
    }

    fn commit_gone(&self, path: &Path, commit: &str) -> Result<bool> {
        let fetched = self.commit_fetch(path, commit);
        if retry::error_says(&fetched, &["not our ref"]).is_some() {
            return Ok(true);
        }
        fetched?;
        Ok(false)
    }

    fn commit_parent_find(&self, path: &Path, commit: &str) -> Result<Option<String>> {
        // As the commit was made: a listing of the history leaves out what a shallow clone lacks.
        let made = run(path, &["cat-file", "commit", commit])?;
        let parent = made
            .lines()
            .take_while(|line| !line.is_empty())
            .find_map(|line| line.strip_prefix("parent "));
        let Some(parent) = parent else {
            return Ok(None);
        };
        if !succeeds(path, &["cat-file", "-e", &format!("{parent}^{{commit}}")]) {
            bail!(
                "the repository has the commit {commit} without the one before it, as in a shallow \
                 clone; `git fetch --unshallow` gets the whole history"
            );
        }
        Ok(Some(parent.to_string()))
    }

    fn commit_files_write(&self, path: &Path, commit: &str, to: &Path) -> Result<()> {
        let made = tempfile::tempdir().context("cannot create a temporary directory")?;
        let index = made.path().join("index");
        run_with(path, &["-c", NO_HOOKS, "read-tree", commit], &index)?;
        let to = to.to_str().context("the path is not UTF-8")?;
        let prefix = format!("--prefix={}/", to.trim_end_matches('/'));
        run_with(
            path,
            &["-c", NO_HOOKS, "checkout-index", "--all", &prefix],
            &index,
        )?;
        Ok(())
    }

    fn commit_show(&self, path: &Path, commit: &str) -> Result<CommitChange> {
        let diff = run(
            path,
            &[
                "show",
                "--no-color",
                "--no-ext-diff",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                "--format=",
                "--no-renames",
                "--end-of-options",
                commit,
            ],
        )?;
        let subject = run(
            path,
            &["show", "-s", "--format=%s", "--end-of-options", commit],
        )?;
        let body = run(
            path,
            &["show", "-s", "--format=%b", "--end-of-options", commit],
        )?;
        Ok(CommitChange {
            diff,
            subject,
            body,
        })
    }

    fn workspace_commit_reword(&self, path: &Path, message: &str) -> Result<()> {
        // The hooks passed what the commit holds when it was made, and may take minutes.
        let args = [
            "commit",
            "-q",
            "--amend",
            "--only",
            "--no-verify",
            "--allow-empty",
        ];
        // A line that starts with `#` is text here, whatever the user's own settings say.
        run(
            path,
            &[&args[..], &["--cleanup=whitespace", "-m", message]].concat(),
        )?;
        Ok(())
    }

    fn workspace_commits_count(&self, path: &Path, base: &str) -> Result<usize> {
        let count = run(path, &["rev-list", "--count", &format!("{base}..HEAD")])?;
        count.parse().context("git printed a bad commit count")
    }

    fn workspace_snapshot(&self, path: &Path) -> Result<String> {
        let git = |args: &[&str], more: &[OsString], index: Option<&Path>| {
            let mut cmd = command_at(path, args)?;
            cmd.args(more);
            if let Some(index) = index {
                cmd.env("GIT_INDEX_FILE", index);
            }
            let out = printed(args, cmd.output().context("cannot run git")?)?;
            Ok::<_, anyhow::Error>(String::from_utf8_lossy(&out).trim().to_string())
        };
        // Each process has its own, for a hook can look while the checks start.
        let git_dir = git(&["rev-parse", "--absolute-git-dir"], &[], None)?;
        let index = Path::new(&git_dir).join(format!("ns-snapshot-index-{}", std::process::id()));
        leftover::file_remove(&index);
        // Git adds a repository inside this one by its commit alone, and fails when it has none.
        let nested = nested_find(path, &changes_find(path)?);
        let tree = (|| {
            if succeeds(path, &["rev-parse", "--verify", "--quiet", "HEAD"]) {
                git(&["read-tree", "HEAD"], &[], Some(&index))?;
            }
            let left_out = |dir: &PathBuf| spelled(":(top,exclude,literal)", dir);
            let left_out: Vec<OsString> = nested.iter().map(left_out).collect();
            git(&["add", "--all", "--", ":/"], &left_out, Some(&index))?;
            for dir in &nested {
                let holds = self.workspace_snapshot(&path.join(dir))?;
                let entry = [spelled(&format!("160000,{holds},"), dir)];
                // The commit can still have files where the repository is now.
                let add = ["update-index", "--add", "--replace", "--cacheinfo"];
                git(&add, &entry, Some(&index))?;
            }
            git(&["write-tree"], &[], Some(&index))
        })();
        leftover::file_remove(&index);
        tree
    }

    fn workspace_uncommitted_list(&self, path: &Path) -> Result<Vec<PathBuf>> {
        let changes = changes_find(path)?;
        let nested = nested_find(path, &changes);
        let mut files: Vec<PathBuf> = changes.into_iter().filter(|c| !is_checkout(c)).collect();
        for dir in nested {
            let inside = self.workspace_uncommitted_list(&path.join(&dir))?;
            files.extend(inside.iter().map(|file| dir.join(file)));
        }
        Ok(files)
    }

    fn workspace_writes_list(&self, path: &Path, since: EpochNanos) -> Result<Vec<Written>> {
        let changes = changes_find(path)?;
        let nested = nested_find(path, &changes);
        let uncommitted: BTreeSet<PathBuf> =
            changes.into_iter().filter(|c| !is_checkout(c)).collect();
        let mut files = uncommitted.clone();
        for (old, new) in commits_made(path, since / 1_000_000_000)? {
            let mut args = vec!["diff-tree", "-r", "-z", "--no-commit-id", "--name-only"];
            match &old {
                Some(old) => args.extend([old.as_str(), &new]),
                None => args.extend(["--root", &new]),
            }
            files.extend(listed(path, &args)?.iter().map(|name| path_of(name)));
        }
        let mut written = Vec::new();
        for file in files {
            let there = path.join(&file);
            let nanos = |seconds: i64, nanos: i64| {
                // A time too far off for nanoseconds is still after, or before, every other.
                seconds.saturating_mul(1_000_000_000).saturating_add(nanos)
            };
            let (at, gone) = if let Ok(m) = there.symlink_metadata() {
                // Not the time of its text, which a copy or a move can keep.
                (nanos(m.ctime(), m.ctime_nsec()), false)
            } else {
                let there = there.ancestors().skip(1).find_map(|d| d.metadata().ok());
                let there = there.context("the workspace is gone")?;
                (nanos(there.mtime(), there.mtime_nsec()), true)
            };
            if gone || at >= since {
                let committed = !uncommitted.contains(&file);
                written.push(Written {
                    file,
                    at,
                    committed,
                });
            }
        }
        for dir in nested {
            let inside = self.workspace_writes_list(&path.join(&dir), since)?;
            written.extend(inside.into_iter().map(|w| Written {
                file: dir.join(w.file),
                at: w.at,
                // This workspace's commit has none of it.
                committed: false,
            }));
        }
        Ok(written)
    }

    fn workspace_save(&self, path: &Path) -> Result<String> {
        let head = run(path, &["rev-parse", "HEAD"])?;
        Ok(format!("{head} {}", self.workspace_snapshot(path)?))
    }

    fn workspace_restore(&self, path: &Path, saved: &str) -> Result<bool> {
        if self.workspace_save(path)? == saved {
            return Ok(false);
        }
        let (head, tree) = saved
            .split_once(' ')
            .with_context(|| format!("{saved:?} is not a saved workspace"))?;
        run(path, &["reset", "-q", head])?;
        let git_dir = run(path, &["rev-parse", "--absolute-git-dir"])?;
        let index = Path::new(&git_dir).join("ns-restore-index");
        leftover::file_remove(&index);
        let restored = (|| {
            run_with(path, &["read-tree", tree], &index)?;
            run_with(path, &["checkout-index", "--all", "--force"], &index)?;
            let added = run_with(
                path,
                &["ls-files", "-z", "--others", "--exclude-standard"],
                &index,
            )?;
            for name in added.split('\0').filter(|name| !name.is_empty()) {
                let file = path.join(name);
                std::fs::remove_file(&file)
                    .with_context(|| format!("cannot remove {}", file.display()))?;
            }
            Ok(())
        })();
        leftover::file_remove(&index);
        restored.map(|()| true)
    }

    fn workspace_files_list(&self, path: &Path) -> Result<Vec<String>> {
        let names = listed(path, &["ls-files", "-z"])?;
        Ok(names
            .iter()
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .collect())
    }

    fn workspace_changes_list(&self, path: &Path) -> Result<Vec<String>> {
        let status = run(path, &["status", "--porcelain"])?;
        Ok(status.lines().map(|l| l.trim().to_string()).collect())
    }

    fn files_publish(
        &self,
        path: &Path,
        branch: &str,
        files: &[&Path],
        message: &str,
    ) -> Result<String> {
        let mut added = Vec::new();
        for file in files {
            let name = file
                .file_name()
                .with_context(|| format!("{} names no file", file.display()))?;
            added.push(Added {
                from: file.to_path_buf(),
                to: name.to_string_lossy().to_string(),
            });
        }
        let commit = commit_make(path, None, &added, message)?;
        let held = self.branch_published_find(path, branch)?;
        if let Some(held) = &held {
            self.commit_fetch(path, held)?;
            if succeeds(path, &["rev-parse", "-q", "--verify", &format!("{held}^1")]) {
                bail!(
                    "the branch {branch} on the remote is at {held}, which ns did not publish, so it \
                     was not replaced: move that commit elsewhere, delete the branch on the remote \
                     and run the unit again"
                );
            }
        }
        self.branch_publish(path, &commit, branch, held.as_deref())?;
        Ok(commit)
    }

    fn files_commit(
        &self,
        path: &Path,
        base: &str,
        files: &[Added],
        message: &str,
    ) -> Result<String> {
        commit_make(path, Some(base), files, message)
    }

    fn branch_published_find(&self, root: &Path, branch: &str) -> Result<Option<String>> {
        let name = format!("refs/heads/{branch}");
        let heads = self.remote_run(root, &["ls-remote", "origin", &name])?;
        Ok(heads
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .find_map(|(tip, head)| (head == name).then(|| tip.to_string())))
    }

    fn branch_publish(
        &self,
        path: &Path,
        commit: &str,
        branch: &str,
        over: Option<&str>,
    ) -> Result<()> {
        let name = format!("refs/heads/{branch}");
        self.push_run(
            path,
            &[
                "push",
                // Named, for a lease with no name takes what was last fetched, which any fetch
                // moves to what it is to protect. With nothing after the colon, the remote must not
                // have the branch.
                &format!("--force-with-lease={name}:{}", over.unwrap_or_default()),
                "origin",
                &format!("{commit}:{name}"),
            ],
        )
    }

    fn push_branches_find(&self, dir: &Path, words: &[String]) -> Result<Option<Vec<String>>> {
        let Some(push) = push_read(words) else {
            return Ok(None);
        };
        let dir = dir.join(&push.dir);
        let current = || -> Result<String> { run(&dir, &["branch", "--show-current"]) };
        if push.refspecs.is_empty() {
            return Ok(Some(vec![current()?]));
        }
        let mut branches = Vec::new();
        for refspec in &push.refspecs {
            let refspec = refspec.trim_start_matches('+');
            let to = refspec.rsplit_once(':').map_or(refspec, |(_, to)| to);
            let to = to.strip_prefix("refs/heads/").unwrap_or(to);
            branches.push(if to == "HEAD" {
                current()?
            } else {
                to.to_string()
            });
        }
        Ok(Some(branches))
    }

    fn command_only_reads(&self, words: &[String]) -> bool {
        const READS: [&str; 13] = [
            "blame",
            "cat-file",
            "describe",
            "diff",
            "fetch",
            "log",
            "ls-files",
            "ls-remote",
            "merge-base",
            "rev-list",
            "rev-parse",
            "show",
            "status",
        ];
        let Some((_, command, rest)) = command_read(words) else {
            return false;
        };
        // A setting can have it run any program.
        let before = words.strip_suffix(rest);
        let sets = before.is_none_or(|before| before.iter().any(|w| w == "-c"));
        !sets
            && (READS.contains(&command)
                || (command == "branch" && matches!(rest, [only] if only == "--show-current"))
                || (command == "remote" && matches!(rest, [only] if only == "-v")))
    }

    fn commits_only_list(
        &self,
        path: &Path,
        head: &str,
        others: &[&str],
    ) -> Result<Vec<OnlyCommit>> {
        self.commit_fetch(path, head)?;
        let mut args = vec!["log", "--no-show-signature", "--topo-order"];
        args.extend(["--format=%H%x00%an%x00%s", head, "--not"]);
        args.extend(others);
        args.push("--");
        let list = run(path, &args)?;
        Ok(list
            .lines()
            .filter_map(|line| {
                let mut fields = line.split('\0').map(String::from);
                Some(OnlyCommit {
                    id: fields.next()?,
                    author: fields.next()?,
                    subject: fields.next()?,
                })
            })
            .collect())
    }

    fn base_merge_is(&self, path: &Path, commit: &str, base: &str) -> bool {
        let read = |what: &str| ask(path, &["rev-parse", "-q", "--verify", what]).ok();
        let parent = |n: u8| read(&format!("{commit}^{n}"));
        let (Some(into), Some(merged), None) = (parent(1), parent(2), parent(3)) else {
            return false;
        };
        // Fails at a conflict, and in a git that cannot tell.
        let made = ask(path, &["merge-tree", "--write-tree", &into, &merged]).ok();
        made.is_some()
            && made == read(&format!("{commit}^{{tree}}"))
            && succeeds(path, &["merge-base", "--is-ancestor", &merged, base])
    }

    fn remote_commit_help(
        &self,
        path: &Path,
        branch: &str,
        held: &str,
        made_on: Option<&str>,
    ) -> RemoteCommitHelp {
        let git = format!("git -C {}", shell_word(&path.to_string_lossy()));
        let fetch = format!("{git} fetch -q origin refs/heads/{branch}");
        let aside = format!("{}-kept-{}", branch.replace('/', "-"), short(held));
        // One plain commit with the parent it was made on. A merge would start at an older commit the two
        // share, from where a file the unit added and the person removed was never there, and a rebase
        // drops merges.
        let bring = made_on.map(|made_on| {
            format!(
                "{fetch} && {git} cherry-pick --allow-empty --keep-redundant-commits \
                 \"$({git} commit-tree -p {made_on} -m 'fix: keep the work of {}' '{held}^{{tree}}')\"",
                short(held)
            )
        });
        let show = match made_on {
            Some(made_on) => format!(
                "{git} diff --no-renames --name-only -z {made_on} {held} | \
                 xargs -0 -r {git} --no-pager --literal-pathspecs diff HEAD {held} --"
            ),
            None => format!("{fetch} && {git} --no-pager diff HEAD {held}"),
        };
        RemoteCommitHelp {
            bring,
            show,
            aside: format!("{fetch} && {git} push origin {held}:refs/heads/{aside}"),
        }
    }

    fn branch_back_help(&self, path: &Path, branch: &str, held: &str, to: &str) -> String {
        let name = format!("refs/heads/{branch}");
        format!(
            "git -C {} push --force-with-lease={name}:{held} origin {to}:{name}",
            shell_word(&path.to_string_lossy())
        )
    }

    fn branch_push(
        &self,
        path: &Path,
        commit: &str,
        branch: &str,
        expected: Option<&str>,
    ) -> Result<()> {
        self.branch_publish(path, commit, branch, expected)?;
        // A push that names a commit sets no upstream. A person in the workspace goes by it, and
        // nothing of `ns` does, so a failure is only said.
        for (key, value) in [
            ("remote", "origin".to_string()),
            ("merge", format!("refs/heads/{branch}")),
        ] {
            if let Err(e) = run(path, &["config", &format!("branch.{branch}.{key}"), &value]) {
                eprintln!("ns: cannot set the upstream of {branch}: {e:#}");
            }
        }
        Ok(())
    }

    fn workspace_head_find(&self, path: &Path) -> Result<String> {
        let mut head = run(path, &["rev-parse", "HEAD"])?;
        if let Some(before) = rebase_dir_find(path)?.and_then(|dir| rebase_read(&dir, "orig-head"))
        {
            head = before;
            for held in [UNSTAGED, STAGED] {
                if subject_find(path, &head)? == held {
                    head = run(path, &["rev-parse", &format!("{head}~1")])?;
                }
            }
        }
        Ok(head)
    }

    fn commit_snapshot(&self, path: &Path, commit: &str) -> Result<String> {
        run(path, &["rev-parse", &format!("{commit}^{{tree}}")])
    }

    fn workspace_head_restore(&self, path: &Path) -> Result<()> {
        let head = run(path, &["rev-parse", "HEAD"])?;
        let tree = self.commit_snapshot(path, &head)?;
        self.workspace_restore(path, &format!("{head} {tree}"))?;
        Ok(())
    }

    fn workspace_head_move(&self, path: &Path, from: &str, to: &str) -> Result<()> {
        let head = ask(path, &["rev-parse", "HEAD"])?;
        if head != from {
            bail!("the branch has moved to {head} since");
        }
        ask(path, &["reset", "-q", "--keep", to])?;
        Ok(())
    }

    fn workspace_changes_record(&self, path: &Path) -> Result<bool> {
        let unfinished = ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD"]
            .iter()
            .any(|name| succeeds(path, &["rev-parse", "--verify", "--quiet", name]));
        if unfinished
            || rebase_dir_find(path)?.is_some()
            || !run(path, &["ls-files", "--unmerged"])?.is_empty()
        {
            return Ok(false);
        }
        let recorded = commit_held(path, STAGED)
            .and_then(|()| run(path, &["add", "--all"]))
            .and_then(|_| commit_held(path, UNSTAGED));
        if let Err(e) = recorded {
            self.workspace_changes_restore(path)?;
            return Err(e);
        }
        Ok(true)
    }

    fn workspace_changes_restore(&self, path: &Path) -> Result<()> {
        if rebase_dir_find(path)?.is_some() {
            return Ok(());
        }
        // Either may be gone: a rebase drops a commit whose change the new base already holds.
        for (held, reset) in [(UNSTAGED, "--mixed"), (STAGED, "--soft")] {
            if subject_find(path, "HEAD")? == held {
                run(path, &["reset", "-q", reset, "HEAD~1"])?;
            }
        }
        Ok(())
    }

    fn base_branch_find(&self, root: &Path) -> Result<Option<String>> {
        let head = self.remote_run(root, &["ls-remote", "--symref", "origin", "HEAD"])?;
        // Any ref whose name ends in `/HEAD` is listed too.
        Ok(head.lines().find_map(|line| {
            let (name, of) = line.strip_prefix("ref: ")?.split_once('\t')?;
            let branch = name.strip_prefix("refs/heads/")?;
            (of == "HEAD").then(|| branch.to_string())
        }))
    }

    fn base_fetch(&self, root: &Path) -> Result<Option<String>> {
        let Some(branch) = self.base_branch_find(root)? else {
            return Ok(None);
        };
        let Some(tip) = self.branch_published_find(root, &branch)? else {
            return Ok(None);
        };
        let name = format!("refs/heads/{branch}");
        let tracking = format!("refs/remotes/origin/{branch}");
        self.ref_fetch(root, &format!("+{name}:{tracking}"))?;
        // Not what the tracking ref says: a session in any workspace can move it.
        Ok(Some(self.commit_find(root, &tip)?))
    }

    fn commit_contains(&self, path: &Path, head: &str, commit: &str) -> Result<bool> {
        // The forge can move a branch by itself, as its "Update branch" does, to a commit that is
        // not here.
        self.commit_fetch(path, head)?;
        Ok(succeeds(
            path,
            &["merge-base", "--is-ancestor", commit, head],
        ))
    }

    fn change_base_find(&self, path: &Path, head: &str, merged_as: &str) -> Result<String> {
        self.commit_fetch(path, head)?;
        self.commit_fetch(path, merged_as)?;
        run(path, &["merge-base", head, &format!("{merged_as}^1")])
    }

    fn workspace_contains(&self, path: &Path, commit: &str) -> Result<bool> {
        Ok(succeeds(
            path,
            &["merge-base", "--is-ancestor", commit, "HEAD"],
        ))
    }

    fn fork_find(&self, path: &Path, head: &str, commit: &str) -> Result<String> {
        run(path, &["merge-base", head, commit])
            .with_context(|| format!("{head} shares no commit with {commit}"))
    }

    fn workspace_rebasing(&self, path: &Path) -> Result<Option<Unfinished>> {
        Ok(rebase_dir_find(path)?.map(|dir| Unfinished {
            onto: rebase_read(&dir, "onto"),
        }))
    }

    fn workspace_rebase(&self, path: &Path, onto: &str, on_conflict: OnConflict) -> Result<Rebase> {
        let head = run(path, &["rev-parse", "HEAD"])?;
        // A setting can choose the `apply` backend, which goes by the lines around a change and can
        // put it in the wrong place.
        let Err(failed) = run(path, &["-c", "rebase.backend=merge", "rebase", onto]) else {
            return Ok(Rebase::Done);
        };
        let files = unmerged_list(path)?;
        let keep = on_conflict == OnConflict::Keep && !files.is_empty();
        if !keep && rebase_dir_find(path)?.is_some() {
            run(path, &["rebase", "--abort"])?;
        }
        if files.is_empty() {
            return Err(failed);
        }
        Ok(Rebase::Conflict(conflicts_find(path, files, &head, onto)?))
    }

    fn workspace_rebase_continue(&self, path: &Path) -> Result<Rebase> {
        let dir = rebase_dir_find(path)?.context("there is no rebase to continue")?;
        let head = rebase_read(&dir, "orig-head");
        let onto = rebase_read(&dir, "onto");
        if unmerged_list(path)?.is_empty() {
            if let Err(e) = run(path, &["rebase", "--continue"]) {
                if rebase_dir_find(path)?.is_none() {
                    return Err(e);
                }
                eprintln!("ns: {e:#}");
            } else if rebase_dir_find(path)?.is_none() {
                return Ok(Rebase::Done);
            }
        }
        let files = unmerged_list(path)?;
        Ok(Rebase::Conflict(match (head, onto) {
            (Some(head), Some(onto)) => conflicts_find(path, files, &head, &onto)?,
            _ => files
                .into_iter()
                .map(|file| Conflict { file, commit: None })
                .collect(),
        }))
    }

    fn rebase_finish_help(&self) -> &'static str {
        "resolve the conflicts, stage each file with `git add` and run \
         `GIT_EDITOR=true git rebase --continue`, again for each conflict it stops at, until the \
         rebase has ended"
    }

    fn held_changes_help(&self) -> String {
        format!(
            "Work that was not committed when the rebase began may be in commits of its own, with \
             the subjects `{STAGED}` and `{UNSTAGED}`; it belongs in that one commit, with a \
             message of your own."
        )
    }

    fn workspace_base_set(&self, path: &Path, base: &str) -> Result<()> {
        let branch = branch_find(path)?;
        run(path, &["update-ref", &base_ref(&branch), base])?;
        Ok(())
    }

    fn workspace_base_anchor(&self, path: &Path, base_branch: &str) -> Result<()> {
        let tracking = format!("refs/remotes/origin/{base_branch}");
        if !succeeds(path, &["rev-parse", "--verify", "--quiet", &tracking]) {
            return Ok(());
        }
        let branch = branch_find(path)?;
        let recorded = run(path, &["rev-parse", &base_ref(&branch)])?;
        let Ok(anchor) = run(path, &["merge-base", "HEAD", &tracking]) else {
            return Ok(());
        };
        if anchor != recorded
            && succeeds(path, &["merge-base", "--is-ancestor", &recorded, &anchor])
        {
            run(path, &["update-ref", &base_ref(&branch), &anchor])?;
        }
        Ok(())
    }

    fn branch_delete(&self, root: &Path, branch: &str) -> Result<()> {
        if branch_exists(root, branch) {
            // The branch was merged on the forge, as a new commit, so git sees it as unmerged.
            self.records_run(root, &["branch", "--delete", "--force", branch])?;
        }
        run(root, &["update-ref", "-d", &base_ref(branch)])?;
        Ok(())
    }

    fn root_update(&self, root: &Path) -> Result<()> {
        self.remote_run(root, &["fetch", "origin"])?;
        if succeeds(root, &["rev-parse", "--abbrev-ref", "@{upstream}"]) {
            run(root, &["merge", "--ff-only", "@{upstream}"])?;
        }
        Ok(())
    }

    fn workspace_discard(&self, root: &Path, path: &Path) -> Result<()> {
        self.records_run(
            root,
            &["worktree", "remove", "--force", &path.to_string_lossy()],
        )?;
        Ok(())
    }

    fn workspace_remove(&self, root: &Path, path: &Path) -> Result<()> {
        self.records_run(root, &["worktree", "remove", &path.to_string_lossy()])?;
        Ok(())
    }

    fn workspaces_prune(&self, root: &Path) -> Result<()> {
        run(root, &["worktree", "prune"])?;
        Ok(())
    }
}

fn transient_find<T>(result: &Result<T>) -> Option<String> {
    retry::error_says(result, &TRANSIENT).or_else(|| retry::error_says(result, &RECORD_CHANGING))
}

fn branch_find(path: &Path) -> Result<String> {
    if let Some(rebase) = rebase_dir_find(path)? {
        if let Ok(name) = std::fs::read_to_string(rebase.join("head-name")) {
            let name = name.trim();
            return Ok(name.strip_prefix("refs/heads/").unwrap_or(name).to_string());
        }
    }
    head_branch_find(path)?.with_context(|| format!("{} is on no branch", path.display()))
}

fn head_branch_find(path: &Path) -> Result<Option<String>> {
    let read = |args: &[&str]| command(path, args).output().context("cannot run git");
    let mut out = read(&["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])?;
    // Git before 2.39 does not know `--no-recurse`, and exits like this.
    if out.status.code() == Some(129) {
        out = read(&["symbolic-ref", "--quiet", "HEAD"])?;
    }
    match out.status.code() {
        Some(0) => {
            let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
            Ok(name.strip_prefix("refs/heads/").map(String::from))
        }
        Some(1) => Ok(None),
        Some(_) | None => bail!(
            "cannot read the branch of {}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ),
    }
}

fn branch_exists(root: &Path, branch: &str) -> bool {
    let name = format!("refs/heads/{branch}");
    succeeds(root, &["rev-parse", "--verify", "--quiet", &name])
}

fn rebase_dir_find(path: &Path) -> Result<Option<PathBuf>> {
    let git_dir = PathBuf::from(run(path, &["rev-parse", "--absolute-git-dir"])?);
    // Which of the two depends on how the rebase was started.
    Ok(["rebase-merge", "rebase-apply"]
        .into_iter()
        .map(|name| git_dir.join(name))
        .find(|dir| dir.exists()))
}

fn rebase_read(dir: &Path, name: &str) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(name)).ok()?;
    Some(text.trim().to_string()).filter(|t| !t.is_empty())
}

fn unmerged_list(path: &Path) -> Result<Vec<String>> {
    let names = run(path, &["diff", "--name-only", "-z", "--diff-filter=U"])?;
    Ok(names
        .split('\0')
        .filter(|name| !name.is_empty())
        .map(String::from)
        .collect())
}

fn conflicts_find(
    path: &Path,
    files: Vec<String>,
    head: &str,
    onto: &str,
) -> Result<Vec<Conflict>> {
    let since = format!("{}..{onto}", run(path, &["merge-base", head, onto])?);
    files
        .into_iter()
        .map(|file| {
            let commit = run(path, &["log", "-1", "--format=%H", &since, "--", &file])?;
            Ok(Conflict {
                file,
                commit: Some(commit).filter(|c| !c.is_empty()),
            })
        })
        .collect()
}

fn subject_find(path: &Path, commit: &str) -> Result<String> {
    run(
        path,
        &["show", "-s", "--no-show-signature", "--format=%s", commit],
    )
}

/// Without the repository's hooks and with no signature, for the commit is undone before anyone
/// sees it.
fn commit_held(path: &Path, held: &str) -> Result<()> {
    run(
        path,
        &[
            "-c",
            "user.name=ns",
            "-c",
            "user.email=ns@localhost",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "-q",
            "--no-verify",
            "--allow-empty",
            "-m",
            held,
        ],
    )?;
    Ok(())
}

fn base_ref(branch: &str) -> String {
    format!("refs/ns/base/{branch}")
}

fn exclude(root: &Path, pattern: &str) -> Result<()> {
    let common = run(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let common = Path::new(&common);
    let file = common.join("info").join("exclude");
    // A link stays a link: what it points to is replaced.
    let file = file.canonicalize().unwrap_or(file);
    let read = || match std::fs::read(&file) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", file.display())),
    };
    let there = |text: &[u8]| text.split(|b| *b == b'\n').any(|l| l == pattern.as_bytes());
    if there(&read()?) {
        return Ok(());
    }
    // Units that start at once would each write back what they read, and lose a line.
    let _lock = lock::lock_wait(&common.join("ns"), "exclude.lock")?;
    let mut text = read()?;
    if there(&text) {
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with(b"\n") {
        text.push(b'\n');
    }
    text.extend_from_slice(pattern.as_bytes());
    text.push(b'\n');
    std::fs::create_dir_all(file.parent().context("no info directory")?)?;
    let new = file.with_extension("ns-new");
    // One a killed `ns` left may not be writable, for it has the mode of the file.
    leftover::file_remove(&new);
    let write = || {
        let mut out = std::fs::File::create(&new)?;
        out.write_all(&text)?;
        match std::fs::metadata(&file) {
            Ok(old) => out.set_permissions(old.permissions()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    };
    write().with_context(|| format!("cannot write {}", new.display()))?;
    std::fs::rename(&new, &file).with_context(|| format!("cannot write {}", file.display()))
}

struct Push {
    dir: std::path::PathBuf,
    refspecs: Vec<String>,
}

const GIT_OPTIONS_WITH_VALUE: [&str; 3] = ["-C", "-c", "--git-dir"];
const PUSH_OPTIONS_WITH_VALUE: [&str; 5] =
    ["-o", "--push-option", "--repo", "--receive-pack", "--exec"];

fn command_read(words: &[String]) -> Option<(std::path::PathBuf, &str, &[String])> {
    let (program, mut rest) = words.split_first()?;
    if program != "git" {
        return None;
    }
    let mut dir = std::path::PathBuf::new();
    loop {
        let (word, after) = rest.split_first()?;
        rest = after;
        if !word.starts_with('-') {
            return Some((dir, word, rest));
        }
        if GIT_OPTIONS_WITH_VALUE.contains(&word.as_str()) {
            let (value, after) = rest.split_first()?;
            rest = after;
            if word == "-C" {
                dir.push(value);
            }
        }
    }
}

fn push_read(words: &[String]) -> Option<Push> {
    let (dir, "push", rest) = command_read(words)? else {
        return None;
    };
    let mut rest = rest.iter();
    let mut positional = Vec::new();
    while let Some(word) = rest.next() {
        if word == "--" {
            positional.extend(rest.by_ref().cloned());
        } else if PUSH_OPTIONS_WITH_VALUE.contains(&word.as_str()) {
            rest.next();
        } else if !word.starts_with('-') {
            positional.push(word.clone());
        }
    }
    // The first is the remote; the rest are refspecs.
    let refspecs = positional.into_iter().skip(1).collect();
    Some(Push { dir, refspecs })
}

fn files_changed(path: &Path, from: &str, to: &str) -> Result<Vec<String>> {
    let range = format!("{from}..{to}");
    let names = run(path, &["diff", "--name-only", "-z", "--no-renames", &range])?;
    Ok(names
        .split('\0')
        .filter(|name| !name.is_empty())
        .map(String::from)
        .collect())
}

fn rebase_compare(path: &Path, from: &Before, to: &Before) -> Result<Compared> {
    // What the workspace says only chooses what is copied. All of it is read again in the copy.
    let mut commits = Vec::new();
    for change in [from, to] {
        commits.extend([change.base.clone(), change.head.clone()]);
        let range = format!("{}..{}", change.base, change.head);
        let listed = ask(path, &["rev-list", "--ancestry-path", &range])?;
        commits.extend(listed.lines().map(String::from));
    }
    let mut ids = commits.clone();
    for commit in [&from.base, &from.head, &to.base] {
        ids.push(ask(path, &["rev-parse", &format!("{commit}^{{tree}}")])?);
    }
    for head in [&from.head, &to.base] {
        ids.extend(objects_changed(path, &from.base, head)?);
    }
    let clean = Clean::make(path, &ids)?;

    let parents = clean.parents_list(&commits)?;
    let from_chain = chain_find(&parents, from)?;
    let to_chain = chain_find(&parents, to)?;
    let merge_base = format!("--merge-base={}", from.base);
    let merge = ["merge-tree", "--write-tree", "--no-messages", &merge_base];
    let merged = clean.output(&[&merge[..], &[&to.base, &from.head]].concat(), None)?;
    // Git's exit code for a conflict.
    if merged.status.code() == Some(1) {
        return Ok(Compared::Conflict);
    }
    let show = |head: &str, format: &str| clean.run(&["log", "--no-walk", format, head], None);
    if said("merge-tree", merged)? != show(&to.head, "--format=%T")? {
        return Ok(Compared::Another);
    }
    if from_chain.len() != to_chain.len() {
        return Ok(Compared::Recounted {
            from: from_chain.len(),
            to: to_chain.len(),
        });
    }
    // As bytes, for a message need not be UTF-8.
    let messages = |chain: &[&str]| -> Result<Vec<Vec<u8>>> {
        chain.iter().map(|c| show(c, "--format=%B")).collect()
    };
    Ok(if messages(&from_chain)? == messages(&to_chain)? {
        Compared::Same
    } else {
        Compared::Reworded
    })
}

fn ask(dir: &Path, args: &[&str]) -> Result<String> {
    let out = command(dir, args).output().context("cannot run git")?;
    let printed = said(args.first().unwrap_or(&""), out)?;
    Ok(String::from_utf8_lossy(&printed).trim().to_string())
}

fn shell_word(text: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+:@%".contains(c);
    if !text.is_empty() && text.chars().all(plain) {
        return text.to_string();
    }
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

fn objects_changed(path: &Path, from: &str, to: &str) -> Result<Vec<String>> {
    let args = [
        "diff-tree",
        "-r",
        "-t",
        "--raw",
        "--no-abbrev",
        "--no-renames",
        from,
        to,
    ];
    let changed = ask(path, &args)?;
    let mut ids = Vec::new();
    for line in changed.lines() {
        // `:<mode> <mode> <id> <id> <status>`, with a mode of zeros for what is not there. A
        // submodule names a commit of another repository.
        let mut fields = line.trim_start_matches(':').split(' ');
        let modes = [fields.next(), fields.next()];
        for (mode, id) in modes.into_iter().zip(fields) {
            if !matches!(mode, None | Some("000000" | "160000")) {
                ids.push(id.to_string());
            }
        }
    }
    Ok(ids)
}

fn chain_find<'a>(
    parents: &'a HashMap<String, Vec<String>>,
    change: &'a Before,
) -> Result<Vec<&'a str>> {
    let Before { base, head } = change;
    let mut chain = Vec::new();
    let mut commit = head;
    while commit != base {
        chain.push(commit.as_str());
        commit = match parents.get(commit).map(Vec::as_slice) {
            Some([parent]) => parent,
            Some(_) | None => bail!("{head} is not a line of commits on top of {base}"),
        };
    }
    Ok(chain)
}

/// A repository of its own that has some objects of another and nothing else of it, for a
/// comparison that no session has a say in: a session can write the settings, the attributes, the
/// refs, the grafts and the object files of the repository it works in, and each can change what
/// git makes of the same commits. No branch here has a commit, for some versions of git look for
/// attributes in one.
struct Clean {
    dir: tempfile::TempDir,
}

impl Clean {
    /// Copies the objects, so that git works out the id of each from what it holds: it does not
    /// when it reads one from an object file, so one that was overwritten would pass for the real
    /// one. Here that one is missing.
    fn make(path: &Path, ids: &[String]) -> Result<Clean> {
        let dir = tempfile::tempdir().context("cannot make a directory to compare in")?;
        let clean = Clean { dir };
        let long = ids.iter().any(|id| id.len() == 64);
        let format = format!("--object-format={}", if long { "sha256" } else { "sha1" });
        clean.run(&["init", "-q", "--bare", "--template=", &format, "."], None)?;
        let file = |name: &str| clean.dir.path().join(name);
        std::fs::write(file("ids"), ids.join("\n") + "\n")?;
        let packed = command(path, &["pack-objects", "-q", "--stdout"])
            .stdin(File::open(file("ids"))?)
            .stdout(File::create(file("copied"))?)
            .stderr(Stdio::piped())
            .spawn()
            .and_then(std::process::Child::wait_with_output)
            .context("cannot run git")?;
        said("pack-objects", packed)?;
        clean.run(
            &["index-pack", "--stdin"],
            Some(File::open(file("copied"))?),
        )?;
        Ok(clean)
    }

    /// Runs git the same way whatever the environment and the machine's own settings say.
    fn output(&self, args: &[&str], stdin: Option<File>) -> Result<Output> {
        let mut cmd = Command::new("git");
        for (name, _) in std::env::vars_os() {
            if name.as_encoded_bytes().starts_with(b"GIT_") {
                cmd.env_remove(name);
            }
        }
        cmd.args(["-c", "core.attributesFile=/dev/null"])
            .args(args)
            .current_dir(self.dir.path())
            .stdin(stdin.map_or_else(Stdio::null, Stdio::from))
            .env("GIT_DIR", self.dir.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .output()
            .context("cannot run git")
    }

    fn run(&self, args: &[&str], stdin: Option<File>) -> Result<Vec<u8>> {
        said(args.first().unwrap_or(&""), self.output(args, stdin)?)
    }

    fn parents_list(&self, commits: &[String]) -> Result<HashMap<String, Vec<String>>> {
        let file = self.dir.path().join("commits");
        std::fs::write(&file, commits.join("\n") + "\n")?;
        let args = ["log", "--no-walk", "--format=%H %P", "--stdin"];
        let listed = String::from_utf8(self.run(&args, Some(File::open(file)?))?)?;
        let mut parents = HashMap::new();
        for line in listed.lines() {
            let mut ids = line.split_whitespace().map(String::from);
            if let Some(commit) = ids.next() {
                parents.insert(commit, ids.collect());
            }
        }
        Ok(parents)
    }
}

fn said(command: &str, out: Output) -> Result<Vec<u8>> {
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        // Git follows an option it does not know with all it does know.
        let why = why.lines().next().unwrap_or("it said nothing");
        bail!("git {command} failed ({}): {why}", out.status);
    }
    Ok(out.stdout)
}

/// Shows each commit as it is: replacement refs, grafts and the commit graph file, which a session
/// in any workspace can write, would show another change or history in its place. The graft file
/// named cannot exist, for git advises on stderr about one that does.
fn command(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new("git");
    cmd.args(["-c", "core.commitGraph=false"])
        .args(args)
        .current_dir(dir)
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "/dev/null/none");
    cmd
}

/// For the checkout `dir` is in, whatever the environment says. Git runs a hook in a linked
/// worktree with `GIT_DIR` set, and then takes the directory it is started in for the top;
/// `GIT_WORK_TREE` can name another repository's files.
fn command_at(dir: &Path, args: &[&str]) -> Result<Command> {
    let mut cmd = command(dir, args);
    let names = run(dir, &["rev-parse", "--local-env-vars"])?;
    for name in names.lines() {
        // Git lists the ones `command` sets too, and those stay.
        if !cmd.get_envs().any(|(set, _)| set == name) {
            cmd.env_remove(name);
        }
    }
    Ok(cmd)
}

/// Whether a checkout is around `dir`, in which git could not find the top. Git ends the same way
/// when there is none, and what it says differs by version and language, so this looks where git
/// does.
fn checkout_refused(dir: &Path) -> Result<bool> {
    // Git answers among the repository's own files, where there is no checkout.
    let args = ["rev-parse", "--is-inside-work-tree"];
    let out = command_at(dir, &args)?.output();
    if out.context("cannot run git")?.status.success() {
        return Ok(false);
    }
    let dir = dir
        .canonicalize()
        .with_context(|| format!("cannot find {}", dir.display()))?;
    let ceilings: Vec<PathBuf> = std::env::var_os("GIT_CEILING_DIRECTORIES")
        .iter()
        .flat_map(std::env::split_paths)
        .map(|ceiling| ceiling.canonicalize().unwrap_or(ceiling))
        .collect();
    let device = |at: &Path| at.metadata().map(|m| m.dev()).ok();
    let across = std::env::var_os("GIT_DISCOVERY_ACROSS_FILESYSTEM").is_some();
    Ok(dir
        .ancestors()
        .take_while(|at| *at == dir || !ceilings.iter().any(|ceiling| ceiling == at))
        .take_while(|at| across || device(at) == device(&dir))
        .any(|at| repository_named(&at.join(".git"))))
}

/// Git passes by a `.git` directory with no `HEAD`. One that cannot be looked into counts.
fn repository_named(entry: &Path) -> bool {
    let missing = |path: &Path| {
        path.symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    };
    !missing(entry) && (!entry.is_dir() || !missing(&entry.join("HEAD")))
}

/// `patch` must have no renames: each file is found by one name.
fn patch_files(patch: &str) -> std::collections::BTreeMap<String, String> {
    let mut files = std::collections::BTreeMap::new();
    let mut current: Option<(String, String)> = None;
    for line in patch.lines() {
        if let Some(names) = line.strip_prefix("diff --git ") {
            files.extend(current.take());
            let name = names.rsplit_once(" b/").map_or(names, |(_, b)| b);
            current = Some((name.to_string(), String::new()));
        } else if let Some((_, lines)) = current.as_mut() {
            if line.starts_with("index ") {
                continue;
            }
            lines.push_str(if line.starts_with("@@") { "@@" } else { line });
            lines.push('\n');
        }
    }
    files.extend(current);
    files
}

fn run(dir: &Path, args: &[&str]) -> Result<String> {
    run_with_env(dir, args, None)
}

fn run_with(dir: &Path, args: &[&str], index: &Path) -> Result<String> {
    run_with_env(dir, args, Some(index))
}

fn run_with_env(dir: &Path, args: &[&str], index: Option<&Path>) -> Result<String> {
    let printed = printed(args, output(dir, args, index)?)?;
    Ok(String::from_utf8_lossy(&printed).trim().to_string())
}

fn path_of(name: &[u8]) -> PathBuf {
    OsString::from_vec(name.to_vec()).into()
}

fn changes_find(path: &Path) -> Result<Vec<PathBuf>> {
    // It writes no index, for the session may be using it.
    let entries = listed(
        path,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "-z",
            "--no-renames",
            "--no-show-stash",
            "--untracked-files=all",
        ],
    )?;
    let paths = entries.iter().map(|entry| {
        // The fields before the path, by the kind of the entry.
        let fields = match entry.first() {
            Some(b'1') => 8_usize,
            Some(b'u') => 10,
            Some(_) | None => 1,
        };
        let name = entry
            .splitn(fields.saturating_add(1), |b| *b == b' ')
            .nth(fields);
        name.map(path_of).context("git printed a bad status")
    });
    paths.collect()
}

/// Git ends no other change than an untracked checkout with a slash.
fn is_checkout(change: &Path) -> bool {
    change.as_os_str().as_bytes().ends_with(b"/")
}

/// A linked worktree is none: its `.git` is a file, and its work is held where it is done.
fn nested_find(path: &Path, changes: &[PathBuf]) -> Vec<PathBuf> {
    let checkouts = changes.iter().filter(|change| is_checkout(change));
    checkouts
        .filter(|dir| path.join(dir).join(".git").is_dir())
        // Without the slash, which the index has none of.
        .map(|dir| dir.components().collect())
        .collect()
}

fn spelled(before: &str, path: &Path) -> OsString {
    let mut argument = OsString::from(before);
    argument.push(path);
    argument
}

fn listed(path: &Path, args: &[&str]) -> Result<Vec<Vec<u8>>> {
    let out = command_at(path, args)?.output().context("cannot run git")?;
    let entries = printed(args, out)?;
    let entries = entries.split(|b| *b == 0).filter(|entry| !entry.is_empty());
    Ok(entries.map(<[u8]>::to_vec).collect())
}

/// Each commit made since `since`, in seconds, with the one it was made on, newest first, but for
/// those the workspace has moved away from. Git's log of `HEAD` tells them from commits that were
/// fetched, also once they are pushed; without it there are none.
fn commits_made(path: &Path, since: i64) -> Result<Vec<(Option<String>, String)>> {
    // More than one prompt leads to; the log can be long.
    let args = [
        "log",
        "-g",
        "-n",
        "200",
        "--date=unix",
        "--format=%H %gd %gs",
        "HEAD",
        "--",
    ];
    let out = command_at(path, &args)?
        .output()
        .context("cannot run git")?;
    if !out.status.success() {
        return Ok(Vec::new());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut entries = text
        .lines()
        .filter_map(|line| {
            let (id, rest) = line.split_once(' ')?;
            let (at, what) = rest.split_once(' ')?;
            let at: i64 = at.strip_prefix("HEAD@{")?.strip_suffix('}')?.parse().ok()?;
            Some((id, at, what))
        })
        .peekable();
    let mut made = Vec::new();
    while let Some((id, at, what)) = entries.next() {
        let before = entries.peek().map(|(id, _, _)| id.to_string());
        if at < since {
            break;
        }
        if before.as_deref() == Some(id) {
            continue;
        }
        let action = what.split(':').next().unwrap_or_default();
        let ends = ["(start)", "(finish)", "(abort)"];
        match action.split(' ').next().unwrap_or_default() {
            "commit" | "cherry-pick" | "revert" | "am" | "rebase"
                if !ends.iter().any(|end| action.contains(end)) =>
            {
                made.push((before, id.to_string()));
            }
            "merge" | "pull" => {}
            _ => break,
        }
    }
    Ok(made)
}

fn printed(args: &[&str], out: Output) -> Result<Vec<u8>> {
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

fn output(dir: &Path, args: &[&str], index: Option<&Path>) -> Result<Output> {
    let mut cmd = command(dir, args);
    // A rebase that goes on asks to edit the message of a commit, and nobody is there.
    cmd.env("GIT_EDITOR", "true");
    if let Some(index) = index {
        cmd.env("GIT_INDEX_FILE", index);
    }
    cmd.output().context("cannot run git")
}

fn end_keep(text: &str, limit: usize) -> String {
    let text = text.trim();
    let start = text.ceil_char_boundary(text.len().saturating_sub(limit));
    let (cut, end) = text.split_at(start);
    if cut.is_empty() {
        return end.to_string();
    }
    format!("[... {start} bytes cut from the start ...]\n{end}")
}

fn run_within(dir: &Path, args: &[&str], limit: Duration) -> Result<String> {
    // A file, for the seam that runs a process with a limit reads only its stdout.
    let mut said = tempfile::tempfile().context("cannot create a temporary file")?;
    let mut cmd = command(dir, args);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(said.try_clone().context("cannot use a temporary file")?);
    let done = os::get().process_run(cmd, &[], limit)?;
    let shown = args.join(" ");
    match done.success {
        Some(true) => Ok(String::from_utf8_lossy(&done.stdout).trim().to_string()),
        Some(false) => {
            let mut text = Vec::new();
            said.rewind()?;
            said.read_to_end(&mut text)?;
            bail!(
                "git {shown} failed: {}",
                String::from_utf8_lossy(&text).trim()
            )
        }
        // These words are none of `TRANSIENT`, for another attempt would wait as long again.
        None => bail!(
            "git {shown} was stopped: it did not finish in {} seconds",
            limit.as_secs()
        ),
    }
}

fn succeeds(dir: &Path, args: &[&str]) -> bool {
    command(dir, args)
        .output()
        .is_ok_and(|o| o.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_remote_that_cannot_be_reached_is_worth_another_attempt() {
        for (said, repeated) in [
            (
                "fatal: unable to access 'https://x/': Could not resolve host: x",
                true,
            ),
            ("ssh: connect to host x port 22: Connection timed out", true),
            ("fatal: the remote end hung up unexpectedly", true),
            (
                "error: RPC failed; HTTP 503 curl 22 The requested URL returned error: 503",
                true,
            ),
            ("! [rejected] x -> x (stale info)", false),
            ("fatal: Authentication failed for 'https://x/'", false),
            ("ERROR: Permission to x denied", false),
        ] {
            assert_eq!(crate::retry::says(said, &TRANSIENT), repeated, "{said}");
        }
    }

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
    }

    #[test]
    fn the_first_commit_has_no_parent_and_one_a_shallow_clone_lacks_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let whole = tmp.path().join("whole");
        std::fs::create_dir(&whole).unwrap();
        git(&whole, &["init", "-q"]);
        git(&whole, &["commit", "-q", "--allow-empty", "-m", "one"]);
        let first = run(&whole, &["rev-parse", "HEAD"]).unwrap();
        git(&whole, &["commit", "-q", "--allow-empty", "-m", "parent x"]);
        let second = run(&whole, &["rev-parse", "HEAD"]).unwrap();
        let parent = |dir: &Path, commit: &str| Git::new().commit_parent_find(dir, commit.trim());
        assert_eq!(parent(&whole, &first).unwrap(), None);
        assert_eq!(
            parent(&whole, &second).unwrap().as_deref(),
            Some(first.trim())
        );

        let url = format!("file://{}", whole.display());
        git(
            tmp.path(),
            &["clone", "-q", "--depth", "1", &url, "shallow"],
        );
        let err = parent(&tmp.path().join("shallow"), &second).unwrap_err();
        assert!(err.to_string().contains("shallow clone"), "{err}");
    }

    #[test]
    fn a_changed_file_with_a_non_ascii_name_is_listed_as_it_is_named() {
        let repo = tempfile::tempdir().unwrap();
        let dir = repo.path();
        git(dir, &["init", "-q"]);
        git(dir, &["commit", "-q", "--allow-empty", "-m", "base"]);
        let base = run(dir, &["rev-parse", "HEAD"]).unwrap();
        std::fs::create_dir(dir.join(".github")).unwrap();
        std::fs::write(dir.join(".github/\u{e9}.yml"), "x").unwrap();
        std::fs::write(dir.join("a.rs"), "x").unwrap();
        git(dir, &["add", "--all"]);
        git(dir, &["commit", "-q", "-m", "change"]);

        let mut files = Git::new().files_changed(dir, &base, "HEAD").unwrap();
        files.sort();

        assert_eq!(files, vec![".github/\u{e9}.yml", "a.rs"]);
    }

    fn commit_file(dir: &Path, name: &str, text: &str) -> String {
        std::fs::write(dir.join(name), text).unwrap();
        git(dir, &["add", "--all"]);
        git(dir, &["commit", "-q", "-m", name]);
        run(dir, &["rev-parse", "HEAD"]).unwrap()
    }

    fn repo_with_workspace() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        let origin = tmp.path().join("origin.git");
        std::fs::create_dir(&root).unwrap();
        git(
            tmp.path(),
            &["init", "-q", "--bare", "-b", "main", "origin.git"],
        );
        git(&root, &["init", "-q", "-b", "main"]);
        git(
            &root,
            &["remote", "add", "origin", &origin.to_string_lossy()],
        );
        git(&root, &["config", "user.name", "t"]);
        git(&root, &["config", "user.email", "t@t"]);
        commit_file(&root, "a.txt", "a\n");
        let ws = tmp.path().join("ws");
        Git::new()
            .workspace_create(&root, &ws, "ns/1", None)
            .unwrap();
        (tmp, root, ws)
    }

    /// Makes the record of the only workspace one that git finds half-written once, on its next read,
    /// and whole after that.
    fn record_half_written(root: &Path) -> std::thread::JoinHandle<()> {
        let file = root.join(".git/worktrees/ws/commondir");
        let whole = file.with_extension("whole");
        std::fs::rename(&file, &whole).unwrap();
        let made = Command::new("mkfifo").arg(&file).status().unwrap();
        assert!(made.success());
        std::thread::spawn(move || {
            // Opens once git reads it, and git reads nothing when it closes.
            let read = File::options().write(true).open(&file).unwrap();
            std::fs::rename(&whole, &file).unwrap();
            drop(read);
        })
    }

    fn record_written(written: std::thread::JoinHandle<()>) {
        let began = std::time::Instant::now();
        while !written.is_finished() {
            let waited = began.elapsed();
            assert!(waited.as_secs() < 60, "git never read the record");
            std::thread::sleep(Duration::from_millis(5));
        }
        written.join().unwrap();
    }

    #[test]
    fn the_root_is_found_while_another_workspace_is_being_created() {
        let (_tmp, root, _ws) = repo_with_workspace();
        let written = record_half_written(&root);
        assert_eq!(Git::new().root_find(&root).unwrap(), root);
        record_written(written);
    }

    #[test]
    fn a_workspace_created_while_another_is_has_its_branch_and_its_base() {
        let (tmp, root, _ws) = repo_with_workspace();
        let base = run(&root, &["rev-parse", "HEAD"]).unwrap();
        let written = record_half_written(&root);
        let two = tmp.path().join("two");
        Git::new()
            .workspace_create(&root, &two, "ns/2", None)
            .unwrap();
        record_written(written);
        assert_eq!(run(&two, &["branch", "--show-current"]).unwrap(), "ns/2");
        assert_eq!(run(&root, &["rev-parse", &base_ref("ns/2")]).unwrap(), base);
    }

    #[test]
    fn a_workspace_and_its_branch_are_removed_while_another_is_being_created() {
        let (tmp, root, _ws) = repo_with_workspace();
        let git_ = Git::new();
        for (unit, force) in [("ns/2", false), ("ns/3", true)] {
            let path = tmp.path().join("gone");
            git_.workspace_create(&root, &path, unit, None).unwrap();
            let written = record_half_written(&root);
            if force {
                git_.workspace_discard(&root, &path).unwrap();
            } else {
                git_.workspace_remove(&root, &path).unwrap();
            }
            record_written(written);
            assert!(!path.exists());
            let written = record_half_written(&root);
            git_.branch_delete(&root, unit).unwrap();
            record_written(written);
            assert!(!branch_exists(&root, unit));
        }
    }

    #[test]
    fn a_fetch_is_repeated_when_another_workspace_is_being_created() {
        let (tmp, root, _ws) = repo_with_workspace();
        git(&root, &["push", "-q", "origin", "main"]);
        // Something to fetch, for only then does git end on the record.
        git(tmp.path(), &["clone", "-q", "origin.git", "other"]);
        let other = tmp.path().join("other");
        git(&other, &["config", "user.name", "t"]);
        git(&other, &["config", "user.email", "t@t"]);
        commit_file(&other, "b.txt", "b\n");
        git(&other, &["push", "-q", "origin", "main"]);
        let git_ = Git {
            retry_delay: Duration::ZERO,
            ..Git::new()
        };
        let written = record_half_written(&root);
        git_.root_update(&root).unwrap();
        record_written(written);
        assert_eq!(
            run(&root, &["rev-parse", "origin/main"]).unwrap(),
            run(&other, &["rev-parse", "HEAD"]).unwrap()
        );
    }

    #[test]
    fn what_git_says_of_a_workspace_record_that_changes_can_pass() {
        for (said, passes) in [
            (
                "fatal: failed to read .git/worktrees/5/commondir: Success",
                true,
            ),
            (
                "fatal: failed to read '.git/worktrees/5/locked': No such file or directory",
                true,
            ),
            (
                "fatal: Invalid path '/r/.git/worktrees': No such file or directory",
                true,
            ),
            (
                "fatal: Invalid path '/r/.git/worktrees/5': No such file or directory",
                true,
            ),
            ("fatal: could not create directory of '.git/worktrees/5': No such file or directory", true),
            ("fatal: '/r.workspaces/5' already exists", false),
        ] {
            let result: Result<()> = Err(anyhow::anyhow!("git worktree list failed: {said}"));
            assert_eq!(transient_find(&result).is_some(), passes, "{said}");
        }
    }

    #[test]
    fn a_workspace_record_that_stays_broken_is_an_error_that_names_it() {
        let (_tmp, root, _ws) = repo_with_workspace();
        std::fs::write(root.join(".git/worktrees/ws/commondir"), "").unwrap();
        let git_ = Git {
            record_delay: Duration::ZERO,
            ..Git::new()
        };
        let err = git_.root_find(&root).unwrap_err().to_string();
        assert!(err.contains(".git/worktrees/ws/commondir"), "{err}");
    }

    #[test]
    fn the_top_of_a_checkout_is_named_as_it_is() {
        use std::os::unix::ffi::OsStrExt;
        let tmp = tempfile::tempdir().unwrap();
        for name in [&b"ends in a space "[..], b"caf\xe9"] {
            let top = tmp.path().join(std::ffi::OsStr::from_bytes(name));
            std::fs::create_dir_all(top.join("sub")).unwrap();
            git(&top, &["init", "-q"]);
            let found = Git::new().workspace_find(&top.join("sub")).unwrap();
            assert_eq!(found, top.canonicalize().unwrap());
        }
    }

    #[test]
    fn exclude_keeps_every_line_when_written_at_once_and_is_never_seen_half_written() {
        const WRITERS: usize = 8;
        let (_tmp, root, _) = repo_with_workspace();
        let file = root.join(".git/info/exclude");
        let user = b"/caf\xe9";
        std::fs::write(&file, user).unwrap();
        let start = std::sync::Barrier::new(WRITERS);
        std::thread::scope(|scope| {
            let writers: Vec<_> = (0..WRITERS)
                .map(|n| {
                    let (root, start) = (&root, &start);
                    scope.spawn(move || {
                        start.wait();
                        exclude(root, &format!("/{n}/")).unwrap();
                    })
                })
                .collect();
            while writers.iter().any(|w| !w.is_finished()) {
                assert!(std::fs::read(&file).unwrap().starts_with(user));
            }
        });
        let bytes = std::fs::read(&file).unwrap();
        let mut lines: Vec<&[u8]> = bytes.trim_ascii_end().split(|b| *b == b'\n').collect();
        assert_eq!(lines.remove(0), user);
        lines.sort();
        let want: Vec<String> = (0..WRITERS).map(|n| format!("/{n}/")).collect();
        assert_eq!(lines, want.iter().map(String::as_bytes).collect::<Vec<_>>());
    }

    #[test]
    fn a_file_removed_at_a_time_past_what_nanoseconds_hold_is_written_since() {
        let (_tmp, _root, ws) = repo_with_workspace();
        std::fs::remove_file(ws.join("a.txt")).unwrap();
        let far = Duration::from_secs(10_000_000_000);
        let far = std::time::SystemTime::UNIX_EPOCH.checked_add(far).unwrap();
        File::open(&ws).unwrap().set_modified(far).unwrap();
        let written = Git::new().workspace_writes_list(&ws, 0).unwrap();
        let gone = written.iter().find(|w| w.file == Path::new("a.txt"));
        assert_eq!(gone.unwrap().at, i64::MAX);
    }

    #[test]
    fn exclude_writes_nothing_when_the_line_is_there() {
        let (_tmp, root, _) = repo_with_workspace();
        exclude(&root, "/a/").unwrap();
        // No lock can be made where its directory should be.
        std::fs::remove_dir_all(root.join(".git/ns")).unwrap();
        std::fs::write(root.join(".git/ns"), "").unwrap();
        exclude(&root, "/a/").unwrap();
        assert!(exclude(&root, "/b/").is_err());
    }

    #[test]
    fn exclude_keeps_the_mode_of_the_file() {
        use std::os::unix::fs::PermissionsExt;
        let (_tmp, root, _) = repo_with_workspace();
        let file = root.join(".git/info/exclude");
        for (mode, line) in [("600", "/a/"), ("444", "/b/")] {
            let set = Command::new("chmod").arg(mode).arg(&file).status().unwrap();
            assert!(set.success());
            exclude(&root, line).unwrap();
            let kept = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(format!("{kept:o}"), mode);
        }
    }

    #[test]
    fn published_files_are_alone_on_their_branch_and_the_workspace_is_left_as_it_was() {
        let (tmp, _root, ws) = repo_with_workspace();
        let git_ = Git::new();
        std::fs::create_dir_all(ws.join(".ns/1/shots")).unwrap();
        std::fs::write(ws.join(".ns/1/shots/home.png"), "png\n").unwrap();
        std::fs::write(ws.join(".ns/1/shots/console.txt"), "none\n").unwrap();
        std::fs::write(ws.join("dirty.txt"), "dirty\n").unwrap();
        let saved = git_.workspace_save(&ws).unwrap();
        let files = [
            Path::new(".ns/1/shots/home.png"),
            Path::new(".ns/1/shots/console.txt"),
        ];
        let commit = git_
            .files_publish(&ws, "ns-screenshots/1", &files, "screenshots")
            .unwrap();
        assert_eq!(git_.workspace_save(&ws).unwrap(), saved);
        let origin = tmp.path().join("origin.git");
        assert_eq!(
            run(&origin, &["rev-parse", "refs/heads/ns-screenshots/1"]).unwrap(),
            commit
        );
        assert_eq!(
            run(&origin, &["ls-tree", "--name-only", &commit]).unwrap(),
            "console.txt\nhome.png"
        );
        assert_eq!(
            run(&origin, &["rev-list", "--count", &commit]).unwrap(),
            "1"
        );
        std::fs::write(ws.join(".ns/1/shots/home.png"), "png 2\n").unwrap();
        let again = git_
            .files_publish(&ws, "ns-screenshots/1", &files[..1], "screenshots")
            .unwrap();
        assert_eq!(
            run(
                &origin,
                &["ls-tree", "--name-only", "refs/heads/ns-screenshots/1"]
            )
            .unwrap(),
            "home.png"
        );
        assert_eq!(
            run(&origin, &["show", &format!("{again}:home.png")]).unwrap(),
            "png 2"
        );
    }

    #[test]
    fn a_published_file_is_the_one_on_disk_whatever_filter_the_repository_gives_it() {
        let (tmp, _root, ws) = repo_with_workspace();
        run(&ws, &["config", "filter.pointer.clean", "echo pointer"]).unwrap();
        std::fs::write(ws.join(".gitattributes"), "*.png filter=pointer\n").unwrap();
        std::fs::write(ws.join("home.png"), "png\n").unwrap();
        let commit = Git::new()
            .files_publish(&ws, "shots", &[Path::new("home.png")], "screenshots")
            .unwrap();
        let origin = tmp.path().join("origin.git");
        assert_eq!(
            run(&origin, &["show", &format!("{commit}:home.png")]).unwrap(),
            "png"
        );
    }

    #[test]
    fn files_are_published_on_top_of_a_base_and_nothing_of_the_checkout_changes() {
        let (tmp, root, ws) = repo_with_workspace();
        let base = commit_file(&root, "b.txt", "b\n");
        let files = tmp.path().join("files");
        std::fs::create_dir(&files).unwrap();
        std::fs::write(files.join("new"), "# as it is\n").unwrap();
        let added = [Added {
            from: files.join("new"),
            to: "deep/in/new.txt".into(),
        }];
        let before = Git::new().workspace_snapshot(&ws).unwrap();
        let commit = Git::new()
            .files_commit(&ws, &base, &added, "test: add\n\nWhy.")
            .unwrap();
        Git::new()
            .branch_publish(&ws, &commit, "cases", None)
            .unwrap();
        assert_eq!(Git::new().workspace_snapshot(&ws).unwrap(), before);
        let origin = root.parent().unwrap().join("origin.git");
        let said = |args: &[&str]| run(&origin, args).unwrap();
        assert_eq!(said(&["rev-parse", "cases"]), commit);
        assert_eq!(said(&["rev-parse", "cases~1"]), base);
        assert_eq!(
            said(&["diff", "--name-status", "cases~1", "cases"]),
            "A\tdeep/in/new.txt"
        );
        assert_eq!(said(&["show", "cases:deep/in/new.txt"]), "# as it is");
        assert_eq!(
            said(&["show", "-s", "--format=%B", "cases"]),
            "test: add\n\nWhy."
        );
    }

    #[test]
    fn a_branch_is_published_only_over_the_commit_it_is_expected_at() {
        let (_tmp, root, ws) = repo_with_workspace();
        let git_ = Git::new();
        let commit = |message: &str| git_.files_commit(&ws, "HEAD", &[], message).unwrap();
        let (ours, theirs, next) = (commit("ours"), commit("theirs"), commit("next"));
        let at = || git_.branch_published_find(&root, "cases").unwrap();
        assert_eq!(at(), None);
        let over = |over: Option<&str>| git_.branch_publish(&ws, &next, "cases", over);
        assert!(over(Some(&ours)).is_err());
        git_.branch_publish(&ws, &theirs, "cases", None).unwrap();
        for expected in [None, Some(ours.as_str())] {
            assert!(over(expected).is_err());
            assert_eq!(at().as_deref(), Some(theirs.as_str()));
        }
        over(Some(&theirs)).unwrap();
        assert_eq!(at(), Some(next));
    }

    #[test]
    fn a_restore_puts_back_files_commits_and_untracked_files_and_leaves_ignored_ones() {
        let (_tmp, _root, ws) = repo_with_workspace();
        let git_ = Git::new();
        std::fs::write(ws.join("kept.txt"), "kept\n").unwrap();
        std::fs::create_dir_all(ws.join(".ns/1")).unwrap();
        let exclude = run(&ws, &["rev-parse", "--git-path", "info/exclude"]).unwrap();
        let exclude = ws.join(exclude);
        std::fs::create_dir_all(exclude.parent().unwrap()).unwrap();
        std::fs::write(&exclude, ".ns/\n").unwrap();
        let saved = git_.workspace_save(&ws).unwrap();
        assert!(!git_.workspace_restore(&ws, &saved).unwrap());

        std::fs::write(ws.join("a.txt"), "changed\n").unwrap();
        std::fs::remove_file(ws.join("kept.txt")).unwrap();
        std::fs::create_dir(ws.join("new")).unwrap();
        std::fs::write(ws.join("new/added.txt"), "added\n").unwrap();
        std::fs::write(ws.join(".ns/1/evidence.md"), "evidence\n").unwrap();
        commit_file(&ws, "b.txt", "b\n");

        assert!(git_.workspace_restore(&ws, &saved).unwrap());
        assert_eq!(git_.workspace_save(&ws).unwrap(), saved);
        assert_eq!(std::fs::read_to_string(ws.join("a.txt")).unwrap(), "a\n");
        assert_eq!(
            std::fs::read_to_string(ws.join("kept.txt")).unwrap(),
            "kept\n"
        );
        assert!(!ws.join("new/added.txt").exists());
        assert!(!ws.join("b.txt").exists());
        assert_eq!(
            std::fs::read_to_string(ws.join(".ns/1/evidence.md")).unwrap(),
            "evidence\n"
        );
        assert_eq!(run(&ws, &["status", "--porcelain"]).unwrap(), "?? kept.txt");
    }

    #[test]
    fn the_base_branch_is_fetched_and_its_tip_returned() {
        let (_tmp, root, _ws) = repo_with_workspace();
        git(&root, &["push", "-q", "origin", "main"]);
        let tip = commit_file(&root, "b.txt", "b\n");
        git(&root, &["push", "-q", "origin", "main"]);
        let other = root.parent().unwrap().join("other");
        git(
            root.parent().unwrap(),
            &[
                "clone",
                "-q",
                &root.parent().unwrap().join("origin.git").to_string_lossy(),
                "other",
            ],
        );
        let newer = commit_file(&other, "c.txt", "c\n");
        git(&other, &["push", "-q", "origin", "main"]);

        assert_eq!(Git::new().base_fetch(&root).unwrap(), Some(newer));
        assert_ne!(
            tip,
            run(&root, &["rev-parse", "refs/remotes/origin/main"]).unwrap()
        );
    }

    #[test]
    fn the_diff_is_a_plain_patch_whatever_the_user_configured() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        git(dir, &["init", "-q", "-b", "main"]);
        git(dir, &["config", "user.name", "t"]);
        git(dir, &["config", "user.email", "t@t"]);
        let base = commit_file(dir, "a.rs", "a\n");
        commit_file(dir, "a.rs", "b\n");
        for (key, value) in [
            ("color.ui", "always"),
            ("color.diff", "always"),
            ("diff.external", "false"),
            ("diff.noprefix", "true"),
            ("diff.mnemonicPrefix", "true"),
        ] {
            git(dir, &["config", key, value]);
        }
        let between = Git::new().change_diff(dir, &base, "HEAD").unwrap();
        let shown = Git::new().commit_show(dir, "HEAD").unwrap().diff;
        for diff in [between, shown] {
            assert!(diff.starts_with("diff --git a/a.rs b/a.rs\n"), "{diff}");
            assert!(diff.ends_with("\n-a\n+b"), "{diff}");
        }
    }

    fn commit_graph_forge(root: &Path, child: &str, parent: &str) {
        git(
            root,
            &[
                "-c",
                "commitGraph.generationVersion=1",
                "commit-graph",
                "write",
                "--reachable",
            ],
        );
        let file = root.join(".git/objects/info/commit-graph");
        let mut bytes = std::fs::read(&file).unwrap();
        // The table of chunks starts at 8, each a 4-byte name and an 8-byte offset. `OIDL` is the
        // ids in order, and `CDAT` for each its tree, its two parents by place, and 8 bytes more.
        let chunk = |name: &[u8; 4]| {
            let mut entries = bytes[8..].chunks(12);
            let entry = entries.find(|entry| entry.starts_with(name)).unwrap();
            usize::try_from(u64::from_be_bytes(entry[4..].try_into().unwrap())).unwrap()
        };
        let (ids, data) = (chunk(b"OIDL"), chunk(b"CDAT"));
        let place = |id: &str| {
            let hex = |id: &[u8]| -> String { id.iter().map(|b| format!("{b:02x}")).collect() };
            let mut ids = bytes[ids..data].chunks(20);
            ids.position(|other| hex(other) == id).unwrap()
        };
        let (child, parent) = (place(child), place(parent));
        let row = bytes[data..].chunks_mut(36).nth(child).unwrap();
        row[20..24].copy_from_slice(&u32::try_from(parent).unwrap().to_be_bytes());
        std::fs::remove_file(&file).unwrap();
        std::fs::write(&file, bytes).unwrap();
    }

    #[test]
    fn a_forged_commit_graph_does_not_make_the_base_branch_hold_a_commit() {
        let (_tmp, root, ws) = repo_with_workspace();
        let hidden = commit_file(&ws, "hidden.txt", "h\n");
        let earlier = commit_file(&root, "b.txt", "b\n");
        let tip = commit_file(&root, "c.txt", "c\n");
        // Git reads the commit it is asked about itself, and its ancestors from the file.
        commit_graph_forge(&root, &earlier, &hidden);
        let believed = Command::new("git")
            .args(["merge-base", "--is-ancestor", &hidden, &tip])
            .current_dir(&root)
            .status()
            .unwrap();
        assert!(believed.success(), "git itself believes the file");
        assert!(!Git::new().commit_contains(&ws, &tip, &hidden).unwrap());
    }

    #[test]
    fn a_branch_is_read_by_its_full_name_whatever_else_has_its_name() {
        let (_tmp, root, ws) = repo_with_workspace();
        git(&root, &["push", "-q", "origin", "main"]);
        let vcs = Git::new();
        let tip = vcs.base_fetch(&root).unwrap();
        assert!(tip.is_some());
        let base = vcs.workspace_base_find(&ws).unwrap();
        let mine = commit_file(&ws, "a.txt", "mine\n");
        for name in ["refs/tags/", "refs/", "refs/remotes/"] {
            git(&root, &["update-ref", &format!("{name}main"), &mine]);
            git(&root, &["update-ref", &format!("{name}ns/1"), &base]);
        }
        assert_eq!(vcs.base_fetch(&root).unwrap(), tip);
        assert_eq!(vcs.workspace_base_find(&ws).unwrap(), base);
        vcs.branch_push(&ws, "refs/heads/ns/1", "ns/1", None)
            .unwrap();
        assert_eq!(
            run(&root, &["ls-remote", "origin", "refs/heads/ns/1"]).unwrap(),
            format!("{mine}\trefs/heads/ns/1")
        );
        git(
            &root,
            &["symbolic-ref", "refs/heads/main", "refs/heads/ns/1"],
        );
        assert_eq!(vcs.base_fetch(&root).unwrap(), tip);
    }

    #[test]
    fn a_remote_without_the_base_branch_has_no_tip() {
        let (_tmp, root, _ws) = repo_with_workspace();
        assert_eq!(Git::new().base_fetch(&root).unwrap(), None);
    }

    #[test]
    fn the_base_branch_is_the_remotes_default_whatever_the_checkout_is_on() {
        let (tmp, root, _ws) = repo_with_workspace();
        let vcs = Git::new();
        git(&root, &["push", "-q", "origin", "main:trunk"]);
        let origin = tmp.path().join("origin.git");
        git(&origin, &["symbolic-ref", "HEAD", "refs/heads/trunk"]);
        // Another ref of that name, which the listing of `HEAD` holds too.
        git(
            &origin,
            &["symbolic-ref", "refs/a/HEAD", "refs/heads/other"],
        );
        let tip = run(&root, &["rev-parse", "HEAD"]).unwrap();
        for away in [
            &["checkout", "-q", "-b", "mine"][..],
            &["checkout", "-q", "--detach"],
        ] {
            git(&root, away);
            commit_file(&root, &format!("{}.txt", away.len()), "mine\n");
            assert_eq!(vcs.base_branch_find(&root).unwrap().unwrap(), "trunk");
            assert_eq!(vcs.base_fetch(&root).unwrap().unwrap(), tip);
        }
        std::fs::remove_dir_all(origin).unwrap();
        vcs.base_fetch(&root).unwrap_err();
    }

    /// Returns the commit the workspace was branched from and the one it is rebased onto.
    fn workspace_on_a_moved_base(root: &Path, ws: &Path) -> (String, String) {
        let first = run(ws, &["rev-parse", "HEAD"]).unwrap();
        git(root, &["push", "-q", "origin", "main"]);
        let moved = commit_file(root, "b.txt", "b\n");
        git(root, &["push", "-q", "origin", "main"]);
        git(ws, &["fetch", "-q", "origin", "main"]);
        commit_file(ws, "w.txt", "w\n");
        git(ws, &["rebase", "-q", "origin/main"]);
        (first, moved)
    }

    #[test]
    fn the_recorded_base_moves_to_where_a_rebased_workspace_now_sits() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        let (first, moved) = workspace_on_a_moved_base(&root, &ws);
        assert_eq!(vcs.workspace_base_find(&ws).unwrap(), first);
        vcs.workspace_base_anchor(&ws, "main").unwrap();
        assert_eq!(vcs.workspace_base_find(&ws).unwrap(), moved);
        assert_eq!(vcs.workspace_commits_count(&ws, &moved).unwrap(), 1);
    }

    #[test]
    fn the_recorded_base_moves_also_when_the_main_checkout_is_on_no_branch() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        let (_, moved) = workspace_on_a_moved_base(&root, &ws);
        git(&root, &["checkout", "-q", "--detach"]);
        vcs.workspace_base_anchor(&ws, "main").unwrap();
        assert_eq!(vcs.workspace_base_find(&ws).unwrap(), moved);
    }

    #[test]
    fn the_recorded_base_stays_when_the_remote_was_never_fetched() {
        let (_tmp, _root, ws) = repo_with_workspace();
        let vcs = Git::new();
        let first = vcs.workspace_base_find(&ws).unwrap();
        commit_file(&ws, "w.txt", "w\n");
        vcs.workspace_base_anchor(&ws, "main").unwrap();
        assert_eq!(vcs.workspace_base_find(&ws).unwrap(), first);
    }

    #[test]
    fn a_commit_is_gone_only_when_the_remote_answers_that_it_has_none() {
        let (tmp, root, _ws) = repo_with_workspace();
        let first = run(&root, &["rev-parse", "HEAD"]).unwrap();
        let later = commit_file(&root, "later.txt", "l\n");
        git(&root, &["push", "-q", "origin", "main"]);
        let origin = tmp.path().join("origin.git");
        let url = format!("file://{}", origin.display());
        git(tmp.path(), &["clone", "-q", "--depth", "1", &url, "clone"]);
        let clone = tmp.path().join("clone");
        let gone = |commit: &str| Git::new().commit_gone(&clone, commit);
        assert!(!gone(&later).unwrap());
        let error = format!("{:#}", Git::new().commit_find(&clone, &first).unwrap_err());
        let says = format!("there is no commit {first}: git rev-parse");
        assert!(error.starts_with(&says), "{error}");
        let none = format!("{:040}", 1);
        assert!(gone(&none).unwrap());
        let away = tmp.path().join("away");
        std::fs::rename(&origin, &away).unwrap();
        assert!(gone(&first).is_err());
        assert!(gone(&none).is_err());
        std::fs::rename(&away, &origin).unwrap();
        assert!(!gone(&first).unwrap());
        assert_eq!(Git::new().commit_find(&clone, &first).unwrap(), first);
    }

    #[test]
    fn a_commit_the_remote_has_is_not_gone_when_its_submodule_commit_is() {
        let (tmp, root, _ws) = repo_with_workspace();
        let origin = |name: &str| format!("file://{}", tmp.path().join(name).display());
        let files = ["-c", "protocol.file.allow=always"];
        let part = tmp.path().join("part");
        std::fs::create_dir(&part).unwrap();
        git(&part, &["init", "-q", "-b", "main"]);
        commit_file(&part, "p.txt", "p\n");
        let url = origin("part");
        git(
            &root,
            &[&files[..], &["submodule", "add", "-q", &url, "part"]].concat(),
        );
        let lost = format!("160000,{:040},part", 1);
        git(&root, &["update-index", "--cacheinfo", &lost]);
        git(&root, &["commit", "-q", "-m", "lost"]);
        let wanted = run(&root, &["rev-parse", "HEAD"]).unwrap();
        git(&root, &["add", "part"]);
        git(&root, &["commit", "-q", "-m", "found"]);
        git(&root, &["push", "-q", "origin", "main"]);
        let clone = ["clone", "-q", "--depth", "1", "--recurse-submodules"];
        git(
            tmp.path(),
            &[&files[..], &clone, &[&origin("origin.git"), "clone"]].concat(),
        );
        let clone = tmp.path().join("clone");
        for dir in [clone.clone(), clone.join("part")] {
            git(&dir, &["config", "protocol.file.allow", "always"]);
        }
        assert!(!Git::new().commit_gone(&clone, &wanted).unwrap());
        assert_eq!(Git::new().commit_find(&clone, &wanted).unwrap(), wanted);
    }

    #[test]
    fn a_remote_that_never_answers_does_not_keep_the_fetch_of_a_commit() {
        let (_tmp, root, _ws) = repo_with_workspace();
        // The system takes the connection, and nobody reads it.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("git://{}/x.git", silent.local_addr().unwrap());
        git(&root, &["remote", "set-url", "origin", &url]);
        let vcs = Git {
            commit_fetch_limit: Duration::from_millis(100),
            ..Git::new()
        };
        let error = vcs.commit_gone(&root, &format!("{:040}", 1)).unwrap_err();
        assert!(error.to_string().contains("did not finish"), "{error:#}");
    }

    #[test]
    fn the_base_of_a_merged_change_is_the_commit_it_was_made_on_however_it_merged() {
        let ways: [(&str, &[&[&str]]); 3] = [
            (
                "squash",
                &[
                    &["merge", "-q", "--squash", "ns/1"],
                    &["commit", "-q", "-m", "squashed"],
                ],
            ),
            ("rebase", &[&["cherry-pick", "main..ns/1"]]),
            ("merge", &[&["merge", "-q", "--no-ff", "ns/1"]]),
        ];
        for (way, merge) in ways {
            let (tmp, root, ws) = repo_with_workspace();
            let base = run(&ws, &["rev-parse", "HEAD"]).unwrap();
            commit_file(&ws, "one.txt", "1\n");
            let head = commit_file(&ws, "two.txt", "2\n");
            commit_file(&root, "other.txt", "o\n");
            for args in merge {
                git(&root, args);
            }
            let merged_as = run(&root, &["rev-parse", "HEAD"]).unwrap();
            commit_file(&root, "later.txt", "l\n");
            git(&root, &["push", "-q", "origin", "main", "ns/1"]);
            assert_eq!(
                Git::new()
                    .change_base_find(&root, &head, &merged_as)
                    .unwrap(),
                base,
                "{way}"
            );

            let empty = tmp.path().join("empty");
            git(tmp.path(), &["init", "-q", "empty"]);
            let origin = tmp.path().join("origin.git");
            git(
                &empty,
                &["remote", "add", "origin", &origin.to_string_lossy()],
            );
            assert_eq!(
                Git::new()
                    .change_base_find(&empty, &head, &merged_as)
                    .unwrap(),
                base,
                "{way}, fetched"
            );
        }
    }

    #[test]
    fn a_change_whose_branch_took_in_the_base_branch_was_made_on_what_it_took_in() {
        let (_tmp, root, ws) = repo_with_workspace();
        commit_file(&ws, "mine.txt", "m\n");
        let taken = commit_file(&root, "other.txt", "o\n");
        git(&ws, &["merge", "-q", "--no-edit", "main"]);
        let head = run(&ws, &["rev-parse", "HEAD"]).unwrap();
        commit_file(&root, "more.txt", "m\n");
        let merged_as = commit_file(&root, "mine.txt", "m\n");
        assert_eq!(
            Git::new()
                .change_base_find(&root, &head, &merged_as)
                .unwrap(),
            taken
        );
    }

    #[test]
    fn a_workspace_contains_the_commits_it_is_built_on_and_not_newer_ones() {
        let (_tmp, root, ws) = repo_with_workspace();
        let first = run(&ws, &["rev-parse", "HEAD"]).unwrap();
        let newer = commit_file(&root, "b.txt", "b\n");
        let vcs = Git::new();
        assert!(vcs.workspace_contains(&ws, &first).unwrap());
        assert!(!vcs.workspace_contains(&ws, &newer).unwrap());
    }

    #[test]
    fn a_rebase_moves_the_branch_onto_the_commit_and_the_recorded_base_follows() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        let old = vcs.workspace_base_find(&ws).unwrap();
        commit_file(&ws, "mine.txt", "mine\n");
        let newer = commit_file(&root, "b.txt", "b\n");

        assert_eq!(
            vcs.workspace_rebase(&ws, &newer, OnConflict::Abort)
                .unwrap(),
            Rebase::Done
        );
        assert!(vcs.workspace_contains(&ws, &newer).unwrap());
        assert_eq!(vcs.files_changed(&ws, &old, "HEAD").unwrap().len(), 2);
        vcs.workspace_base_set(&ws, &newer).unwrap();
        assert_eq!(vcs.workspace_base_find(&ws).unwrap(), newer);
        assert_eq!(
            vcs.files_changed(&ws, &newer, "HEAD").unwrap(),
            ["mine.txt"]
        );
        assert_eq!(
            vcs.workspace_head_find(&ws).unwrap(),
            run(&ws, &["rev-parse", "HEAD"]).unwrap()
        );
    }

    #[test]
    fn a_conflicting_rebase_is_aborted_and_names_the_files() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        commit_file(&ws, "a.txt", "mine\n");
        let mine = commit_file(&ws, "b.txt", "mine\n");
        let theirs = commit_file(&root, "a.txt", "theirs\n");
        let newer = commit_file(&root, "c.txt", "c\n");

        assert_eq!(
            vcs.workspace_rebase(&ws, &newer, OnConflict::Abort)
                .unwrap(),
            Rebase::Conflict(vec![Conflict {
                file: "a.txt".into(),
                commit: Some(theirs),
            }])
        );
        assert_eq!(vcs.workspace_head_find(&ws).unwrap(), mine);
        assert!(vcs.workspace_changes_list(&ws).unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(ws.join("a.txt")).unwrap(), "mine\n");
    }

    #[test]
    fn a_rework_counts_the_files_whose_change_differs_and_not_where_its_hunks_moved() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        let lines: String = (1..=20).map(|n| format!("{n}\n")).collect();
        let start = commit_file(&root, "f.txt", &lines);
        run(&ws, &["merge", "-q", "--ff-only", &start]).unwrap();
        commit_file(&ws, "f.txt", &lines.replace("15\n", "fifteen\n"));
        std::fs::write(ws.join("b.txt"), "mine\n").unwrap();
        git(&ws, &["add", "--all"]);
        git(&ws, &["commit", "-q", "--amend", "-m", "mine"]);
        let before = Before {
            base: start,
            head: vcs.workspace_head_find(&ws).unwrap(),
        };
        let base = commit_file(&root, "f.txt", &format!("0\n{lines}"));
        assert_eq!(
            vcs.workspace_rebase(&ws, &base, OnConflict::Abort).unwrap(),
            Rebase::Done
        );

        let same = vcs.workspace_rework_compare(&ws, &before, &base).unwrap();
        assert_eq!(same.files, Vec::<String>::new());

        std::fs::write(ws.join("b.txt"), "resolved\n").unwrap();
        git(&ws, &["add", "--all"]);
        git(&ws, &["commit", "-q", "--amend", "-m", "mine"]);
        let changed = vcs.workspace_rework_compare(&ws, &before, &base).unwrap();
        assert_eq!(changed.files, vec!["b.txt".to_string()]);
        assert!(
            changed.comparison.contains("resolved"),
            "{}",
            changed.comparison
        );
    }

    fn numbered(last: usize) -> String {
        (1..=last).map(|n| format!("{n}\n")).collect()
    }

    fn all_committed(dir: &Path) -> String {
        git(dir, &["add", "--all"]);
        git(dir, &["commit", "-q", "-m", "mine"]);
        run(dir, &["rev-parse", "HEAD"]).unwrap()
    }

    fn executable_make(file: &Path) {
        let chmod = Command::new("chmod").arg("+x").arg(file).status();
        assert!(chmod.unwrap().success());
    }

    #[test]
    fn a_change_is_the_same_only_as_the_rebase_git_makes_of_it() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        let lines = numbered(20);
        let start = commit_file(&root, "f.txt", &lines);
        run(&ws, &["merge", "-q", "--ff-only", &start]).unwrap();
        std::fs::write(ws.join("b.bin"), [0u8, 159, 146]).unwrap();
        std::fs::write(ws.join("f.txt"), lines.replace("15\n", "15\nguard\n")).unwrap();
        let from = all_committed(&ws);
        let base = commit_file(&root, "f.txt", &format!("0\n{lines}"));
        vcs.workspace_rebase(&ws, &base, OnConflict::Abort).unwrap();
        let to = vcs.workspace_head_find(&ws).unwrap();
        assert_ne!(to, from);
        assert_eq!(same(&ws, &from, &to, &base).unwrap(), Compared::Same);

        let amended = |change: &dyn Fn()| {
            git(&ws, &["reset", "-q", "--hard", &to]);
            change();
            git(&ws, &["add", "--all"]);
            git(&ws, &["commit", "-q", "--amend", "-m", "mine"]);
            let head = vcs.workspace_head_find(&ws).unwrap();
            same(&ws, &from, &head, &base).unwrap()
        };
        assert_eq!(amended(&|| {}), Compared::Same);
        let moved = format!("0\n{}", lines.replace("5\n6\n", "5\nguard\n6\n"));
        assert_eq!(
            amended(&|| std::fs::write(ws.join("f.txt"), &moved).unwrap()),
            Compared::Another
        );
        // Neither is UTF-8, so only the bytes tell them apart.
        let bytes = || std::fs::write(ws.join("b.bin"), [0u8, 159, 147]).unwrap();
        assert_eq!(amended(&bytes), Compared::Another);
        assert_eq!(
            amended(&|| std::fs::write(ws.join("c.txt"), "new\n").unwrap()),
            Compared::Another
        );
        assert_eq!(
            amended(&|| executable_make(&ws.join("b.bin"))),
            Compared::Another
        );

        let base = commit_file(&root, "f.txt", &lines.replace("15\n", "XV\n"));
        git(&ws, &["reset", "-q", "--hard", &base]);
        let to = commit_file(&ws, "f.txt", &lines.replace("15\n", "XV\nguard\n"));
        assert_eq!(same(&ws, &from, &to, &base).unwrap(), Compared::Conflict);
    }

    #[test]
    fn a_clean_rebase_leaves_the_same_change_whatever_the_base_and_the_settings_did() {
        for settings in [
            &[][..],
            &[("rebase.backend", "apply")],
            &[("core.autocrlf", "true"), ("core.safecrlf", "false")],
            &[("merge.renormalize", "true")],
            &[("diff.algorithm", "patience"), ("diff.noprefix", "true")],
            &[("merge.default", "union")],
        ] {
            let (_tmp, root, ws) = repo_with_workspace();
            let vcs = Git::new();
            std::fs::create_dir(root.join("d")).unwrap();
            for file in ["f.txt", "run.sh", "d/a.txt", "d/b.txt"] {
                std::fs::write(root.join(file), format!("{file}\n{}", numbered(20))).unwrap();
            }
            let crlf = numbered(20).replace('\n', "\r\n");
            std::fs::write(root.join("crlf.txt"), &crlf).unwrap();
            let start = all_committed(&root);
            run(&ws, &["merge", "-q", "--ff-only", &start]).unwrap();
            let edit = |dir: &Path, file: &str, from: &str, to: &str| {
                let text = std::fs::read_to_string(dir.join(file)).unwrap();
                std::fs::write(dir.join(file), text.replacen(from, to, 1)).unwrap();
            };
            edit(&ws, "f.txt", "15\n", "fifteen\n");
            edit(&ws, "d/b.txt", "15\n", "fifteen\n");
            edit(&ws, "crlf.txt", "15\r\n", "fifteen\r\n");
            executable_make(&ws.join("run.sh"));
            let from = all_committed(&ws);
            git(&root, &["mv", "f.txt", "g.txt"]);
            git(&root, &["mv", "d", "e"]);
            edit(&root, "g.txt", "3\n", "three\n");
            edit(&root, "run.sh", "3\n", "three\n");
            edit(&root, "crlf.txt", "3\r\n", "three\r\n");
            std::fs::write(root.join(".gitattributes"), "*.sh text eol=lf\n").unwrap();
            let base = all_committed(&root);
            for (key, value) in settings {
                git(&root, &["config", key, value]);
            }
            assert_eq!(
                vcs.workspace_rebase(&ws, &base, OnConflict::Abort).unwrap(),
                Rebase::Done,
                "{settings:?}"
            );
            let to = vcs.workspace_head_find(&ws).unwrap();
            assert_eq!(
                same(&ws, &from, &to, &base).unwrap(),
                Compared::Same,
                "{settings:?}"
            );
        }

        let equal = numbered(9);
        let changed = equal.replace("5\n", "five\n");
        let start = format!("one\n{equal}two\n{equal}three\n{equal}");
        let unit = format!("one\n{equal}two\n{changed}three\n{equal}");
        let above = format!("zero\n{equal}");
        let base = format!("{above}{start}");
        let (compared, left) = compared_under([&start, &unit, &base], "", &|root| {
            setting(root, "rebase.backend", "apply");
        });
        assert_eq!(left, format!("{above}{unit}").trim());
        assert_eq!(compared, Compared::Same);
    }

    fn same(dir: &Path, from: &str, to: &str, onto: &str) -> Result<Compared> {
        let change = |base: String, head: &str| Before {
            base,
            head: head.to_string(),
        };
        let vcs = Git::new();
        let from = change(vcs.fork_find(dir, from, onto)?, from);
        vcs.change_same(dir, &from, &change(onto.to_string(), to))
    }

    fn why_unknown(compared: Compared) -> String {
        match compared {
            Compared::Unknown(why) => why,
            other @ (Compared::Same
            | Compared::Reworded
            | Compared::Recounted { .. }
            | Compared::Another
            | Compared::Conflict) => panic!("{other:?}"),
        }
    }

    type Set<'a> = &'a dyn Fn(&Path);

    fn compared_under(
        [start, unit, base]: [&str; 3],
        attributes: &str,
        set: Set,
    ) -> (Compared, String) {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        std::fs::write(root.join(".gitattributes"), attributes).unwrap();
        let start = commit_file(&root, "f.txt", start);
        run(&ws, &["merge", "-q", "--ff-only", &start]).unwrap();
        let from = commit_file(&ws, "f.txt", unit);
        let base = commit_file(&root, "f.txt", base);
        std::fs::create_dir_all(root.join(".git/info")).unwrap();
        set(&root);
        assert_eq!(
            vcs.workspace_rebase(&ws, &base, OnConflict::Abort).unwrap(),
            Rebase::Done
        );
        let to = vcs.workspace_head_find(&ws).unwrap();
        let left = run(&ws, &["show", "HEAD:f.txt"]).unwrap();
        (same(&ws, &from, &to, &base).unwrap(), left)
    }

    fn info_attributes_set(root: &Path, attributes: &[u8]) {
        std::fs::write(root.join(".git/info/attributes"), attributes).unwrap();
    }

    fn setting(root: &Path, key: &str, value: &str) {
        git(root, &["config", key, value]);
    }

    fn with_line(n: usize, to: &str) -> String {
        numbered(20).replace(&format!("\n{n}\n"), &format!("\n{to}\n"))
    }

    #[test]
    fn a_conflict_that_the_union_merge_resolved_is_one_and_a_clean_merge_of_such_a_file_is_not() {
        let tmp = tempfile::tempdir().unwrap();
        let elsewhere = tmp.path().join("attributes");
        std::fs::write(&elsewhere, "* merge=union\n").unwrap();
        let elsewhere = elsewhere.to_str().unwrap();
        let start = numbered(20);
        let unit = with_line(10, "mine");
        let sets: [(&str, Set); 4] = [
            ("f.txt merge=union\n", &|_| {}),
            ("", &|root| info_attributes_set(root, b"* merge=union\n")),
            ("", &|root| setting(root, "core.attributesFile", elsewhere)),
            ("", &|root| setting(root, "merge.default", "union")),
        ];
        for (n, (attributes, set)) in sets.into_iter().enumerate() {
            let compared = |base: &str| compared_under([&start, &unit, base], attributes, set).0;
            assert_eq!(compared(&with_line(10, "other")), Compared::Conflict, "{n}");
            assert_eq!(compared(&with_line(3, "other")), Compared::Same, "{n}");
        }
    }

    #[test]
    fn a_conflict_that_only_another_diff_algorithm_merges_is_one() {
        // `myers` lines these up so that nothing overlaps, and git's own choice does not.
        let texts = ["b\nc\nc\nc\n", "c\nb\nc\nc\n", "b\nc\nc\nd\nc\n"];
        let (compared, left) = compared_under(texts, "", &|root| {
            setting(root, "merge.default", "union");
            setting(root, "diff.algorithm", "myers");
        });
        assert!(left.contains('d'), "{left}");
        assert_eq!(compared, Compared::Conflict);
    }

    #[test]
    fn what_a_command_in_the_git_settings_merged_is_not_the_same_change() {
        for driver in [&b"mine"[..], b"a=b", b"x\xff"] {
            let texts = [&numbered(20), &numbered(21), &with_line(3, "other")];
            let (compared, left) = compared_under(texts.map(String::as_str), "", &|root| {
                info_attributes_set(root, &[b"f.txt merge=", driver, b"\n"].concat());
                let config = root.join(".git/config");
                let mut text = std::fs::read(&config).unwrap();
                let section = [b"[merge \"", driver, b"\"]\ndriver = echo unseen > %A\n"];
                text.extend(section.concat());
                std::fs::write(&config, text).unwrap();
            });
            assert_eq!(left, "unseen");
            assert_eq!(compared, Compared::Another, "{driver:?}");
        }
    }

    #[test]
    fn text_that_an_encoding_changed_in_the_rebase_is_not_the_same_change() {
        let unit = with_line(10, "role = \u{201c}admin\u{201d}\u{ff1b}");
        let texts = [&numbered(20), &unit, &with_line(3, "other")];
        let (compared, left) = compared_under(texts.map(String::as_str), "", &|root| {
            info_attributes_set(root, b"* working-tree-encoding=ASCII//TRANSLIT\n");
            setting(root, "merge.renormalize", "true");
        });
        assert!(!left.contains('\u{201c}'), "{left}");
        assert_eq!(compared, Compared::Another);
    }

    #[test]
    fn a_file_added_to_a_directory_the_base_renamed_is_a_conflict_whatever_the_settings_say() {
        for (key, value) in [
            ("merge.directoryRenames", "true"),
            ("merge.renames", "false"),
        ] {
            let (_tmp, root, ws) = repo_with_workspace();
            let vcs = Git::new();
            std::fs::create_dir(root.join("d")).unwrap();
            let start = commit_file(&root, "d/a.txt", &numbered(20));
            run(&ws, &["merge", "-q", "--ff-only", &start]).unwrap();
            let from = commit_file(&ws, "d/new.txt", "new\n");
            git(&root, &["mv", "d", "e"]);
            let base = all_committed(&root);
            setting(&root, key, value);
            vcs.workspace_rebase(&ws, &base, OnConflict::Abort).unwrap();
            let to = vcs.workspace_head_find(&ws).unwrap();
            let compared = same(&ws, &from, &to, &base).unwrap();
            assert_eq!(compared, Compared::Conflict, "{key}");
        }
    }

    #[test]
    fn commits_are_compared_as_they_are_whatever_a_replacement_ref_shows_for_them() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        let from = commit_file(&ws, "b.txt", "b\n");
        let base = commit_file(&root, "a.txt", "other\n");
        vcs.workspace_rebase(&ws, &base, OnConflict::Abort).unwrap();
        let rebased = vcs.workspace_head_find(&ws).unwrap();
        std::fs::write(ws.join("b.txt"), "unseen\n").unwrap();
        git(&ws, &["commit", "-q", "-a", "--amend", "-m", "unseen"]);
        let to = vcs.workspace_head_find(&ws).unwrap();
        git(&ws, &["replace", &to, &rebased]);
        let compared = same(&ws, &from, &to, &base).unwrap();
        assert_eq!(compared, Compared::Another);
    }

    #[test]
    fn the_commits_of_a_unit_are_the_same_only_with_their_messages_and_in_one_line() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        commit_file(&ws, "b.txt", "b\n");
        let from = commit_file(&ws, "c.txt", "c\n");
        let base = commit_file(&root, "a.txt", "other\n");
        vcs.workspace_rebase(&ws, &base, OnConflict::Abort).unwrap();
        let to = vcs.workspace_head_find(&ws).unwrap();
        let compared = || {
            let head = vcs.workspace_head_find(&ws).unwrap();
            same(&ws, &from, &head, &base).unwrap()
        };
        assert_eq!(compared(), Compared::Same);
        git(&ws, &["commit", "-q", "--allow-empty", "-m", "one more"]);
        assert_eq!(compared(), Compared::Recounted { from: 2, to: 3 });
        git(&ws, &["reset", "-q", "--hard", &to]);
        git(&ws, &["commit", "-q", "--amend", "-m", "feat!: another"]);
        assert_eq!(compared(), Compared::Reworded);
        git(&ws, &["reset", "-q", "--soft", &base]);
        git(&ws, &["commit", "-q", "-m", "c.txt"]);
        git(&ws, &["commit", "-q", "--allow-empty", "-m", "b.txt"]);
        assert_eq!(compared(), Compared::Reworded);

        git(&ws, &["reset", "-q", "--hard", &to]);
        git(&ws, &["switch", "-q", "-c", "side", "HEAD~1"]);
        commit_file(&ws, "side.txt", "side\n");
        git(&ws, &["merge", "-q", "--no-edit", &to]);
        let head = vcs.workspace_head_find(&ws).unwrap();
        let why = format!("{head} is not a line of commits on top of {base}");
        assert_eq!(compared(), Compared::Unknown(why));
        let onto = commit_file(&root, "a.txt", "newer\n");
        let why = format!("{to} is not a line of commits on top of {onto}");
        assert_eq!(
            same(&ws, &from, &to, &onto).unwrap(),
            Compared::Unknown(why)
        );
    }

    #[test]
    fn a_tree_whose_object_was_overwritten_is_said_in_one_line() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        let from = commit_file(&ws, "b.txt", "b\n");
        let base = commit_file(&root, "a.txt", "other\n");
        vcs.workspace_rebase(&ws, &base, OnConflict::Abort).unwrap();
        let to = vcs.workspace_head_find(&ws).unwrap();
        let tree = run(&ws, &["rev-parse", &format!("{from}^{{tree}}")]).unwrap();
        forge(&root, &tree, "no tree\n");
        let why = why_unknown(same(&ws, &from, &to, &base).unwrap());
        assert_eq!(why.lines().count(), 1, "{why}");
    }

    #[test]
    fn a_branch_moves_only_from_the_commit_given_and_over_no_file_git_does_not_track() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        let to = commit_file(&ws, "b.txt", "b\n");
        git(&ws, &["rm", "-q", "b.txt"]);
        git(&ws, &["commit", "-q", "-m", "gone"]);
        let from = vcs.workspace_head_find(&ws).unwrap();
        setting(&root, "status.showUntrackedFiles", "no");
        std::fs::write(ws.join("mine.txt"), "mine\n").unwrap();
        std::fs::write(ws.join("b.txt"), "mine\n").unwrap();
        let left = |why: &str, tried: Result<()>| {
            let said = tried.unwrap_err().to_string();
            assert!(said.contains(why), "{said}");
            assert_eq!(said.lines().count(), 1, "{said}");
            assert_eq!(vcs.workspace_head_find(&ws).unwrap(), from);
            assert_eq!(std::fs::read_to_string(ws.join("b.txt")).unwrap(), "mine\n");
        };
        let elsewhere = format!("the branch has moved to {from} since");
        left(&elsewhere, vcs.workspace_head_move(&ws, &to, &to));
        left("git reset failed", vcs.workspace_head_move(&ws, &from, &to));

        std::fs::remove_file(ws.join("b.txt")).unwrap();
        vcs.workspace_head_move(&ws, &from, &to).unwrap();
        assert_eq!(vcs.workspace_head_find(&ws).unwrap(), to);
        assert_eq!(std::fs::read_to_string(ws.join("b.txt")).unwrap(), "b\n");
        assert_eq!(
            std::fs::read_to_string(ws.join("mine.txt")).unwrap(),
            "mine\n"
        );
    }

    fn forge(root: &Path, id: &str, text: &str) {
        std::fs::write(root.join("forged"), text).unwrap();
        let other = run(root, &["hash-object", "-w", "forged"]).unwrap();
        std::fs::remove_file(root.join("forged")).unwrap();
        let object = |id: &str| {
            let (dir, name) = id.split_at(2);
            root.join(".git/objects").join(dir).join(name)
        };
        let bytes = std::fs::read(object(&other)).unwrap();
        std::fs::remove_file(object(id)).unwrap();
        std::fs::write(object(id), bytes).unwrap();
    }

    #[test]
    fn a_file_whose_object_was_overwritten_is_not_taken_for_the_one_that_passed() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        let start = commit_file(&root, "f.txt", &numbered(20));
        run(&ws, &["merge", "-q", "--ff-only", &start]).unwrap();
        let from = commit_file(&ws, "f.txt", &with_line(10, "mine"));
        let base = commit_file(&root, "f.txt", &with_line(3, "other"));
        let id = run(&ws, &["rev-parse", "HEAD:f.txt"]).unwrap();
        forge(&root, &id, &with_line(10, "evil"));
        vcs.workspace_rebase(&ws, &base, OnConflict::Abort).unwrap();
        let left = run(&ws, &["show", "HEAD:f.txt"]).unwrap();
        assert!(left.contains("evil"), "{left}");
        let to = vcs.workspace_head_find(&ws).unwrap();
        let why = why_unknown(same(&ws, &from, &to, &base).unwrap());
        assert!(why.contains(&id), "{why}");
    }

    #[test]
    fn a_unit_on_the_oldest_commit_of_a_shallow_clone_is_compared() {
        let (tmp, root, _ws) = repo_with_workspace();
        commit_file(&root, "a.txt", "newer\n");
        let clone = tmp.path().join("shallow");
        let from = format!("file://{}", root.display());
        git(tmp.path(), &["clone", "-q", "--depth=1", &from, "shallow"]);
        for (key, value) in [("user.name", "t"), ("user.email", "t@t")] {
            setting(&clone, key, value);
        }
        git(&clone, &["switch", "-q", "-c", "unit"]);
        let from = commit_file(&clone, "b.txt", "b\n");
        git(&clone, &["switch", "-q", "main"]);
        let base = commit_file(&clone, "c.txt", "c\n");
        git(&clone, &["switch", "-q", "unit"]);
        let vcs = Git::new();
        vcs.workspace_rebase(&clone, &base, OnConflict::Abort)
            .unwrap();
        let to = vcs.workspace_head_find(&clone).unwrap();
        let compared = same(&clone, &from, &to, &base).unwrap();
        assert_eq!(compared, Compared::Same);
    }

    #[test]
    fn a_push_of_a_commit_sets_the_branch_there_and_its_upstream_wherever_the_branch_is_here() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        let remote = root.with_file_name("origin.git");
        let commit = commit_file(&ws, "b.txt", "b\n");
        commit_file(&ws, "c.txt", "c\n");
        vcs.branch_push(&ws, &commit, "ns/1", None).unwrap();
        assert_eq!(run(&remote, &["rev-parse", "ns/1"]).unwrap(), commit);
        let upstream = run(&ws, &["rev-parse", "--abbrev-ref", "@{upstream}"]).unwrap();
        assert_eq!(upstream, "origin/ns/1");
    }

    #[test]
    fn a_push_is_refused_when_the_remote_is_not_at_the_commit_expected_though_it_was_fetched() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        let ours = commit_file(&ws, "b.txt", "b\n");
        let theirs = commit_file(&root, "c.txt", "c\n");
        git(&root, &["push", "-q", "origin", "main:ns/1"]);
        git(&root, &["fetch", "-q", "origin"]);
        for expected in [None, Some(ours.as_str())] {
            let said = vcs.branch_push(&ws, &ours, "ns/1", expected).unwrap_err();
            assert!(format!("{said:#}").contains("stale info"), "{said:#}");
            let held = vcs.branch_published_find(&ws, "ns/1").unwrap();
            assert_eq!(held.as_deref(), Some(theirs.as_str()));
        }
        vcs.branch_push(&ws, &ours, "ns/1", Some(&theirs)).unwrap();
        let held = vcs.branch_published_find(&ws, "ns/1").unwrap();
        assert_eq!(held.as_deref(), Some(ours.as_str()));
        assert_eq!(vcs.branch_published_find(&ws, "1").unwrap(), None);
    }

    #[test]
    fn a_word_is_quoted_for_a_shell_only_when_it_must_be() {
        assert_eq!(shell_word("/a/b-c.d_1"), "/a/b-c.d_1");
        assert_eq!(shell_word("/a b/it's"), r"'/a b/it'\''s'");
        assert_eq!(shell_word(""), "''");
    }

    #[test]
    fn published_files_do_not_replace_a_commit_somebody_made_on_top_of_them() {
        let (tmp, _root, ws) = repo_with_workspace();
        let vcs = Git::new();
        std::fs::write(ws.join("home.png"), "png\n").unwrap();
        let files = [Path::new("home.png")];
        let first = vcs.files_publish(&ws, "shots", &files, "one").unwrap();
        let origin = tmp.path().join("origin.git");
        let tree = format!("{first}^{{tree}}");
        let mut args = vec!["-c", "user.name=p", "-c", "user.email=p@p"];
        args.extend(["commit-tree", &tree, "-p", &first, "-m", "mine"]);
        let theirs = run(&origin, &args).unwrap();
        git(&origin, &["update-ref", "refs/heads/shots", &theirs]);
        let said = vcs.files_publish(&ws, "shots", &files, "two").unwrap_err();
        assert!(
            said.to_string().contains("which ns did not publish"),
            "{said:#}"
        );
        let held = vcs.branch_published_find(&ws, "shots").unwrap();
        assert_eq!(held, Some(theirs));
    }

    fn pre_push_set(root: &Path, script: &str) {
        let hook = root.join(".git/hooks/pre-push");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        let runs = root.with_file_name("runs");
        let text = format!("#!/bin/sh\necho ran >> '{}'\n{script}\n", runs.display());
        crate::testutil::program_write(&hook, text);
    }

    #[test]
    fn a_push_a_hook_stops_says_the_end_of_what_the_hook_printed_and_is_not_repeated() {
        let (_tmp, root, ws) = repo_with_workspace();
        // Over the limit, in characters of three bytes, with the words of a dropped connection last.
        pre_push_set(
            &root,
            "echo first; i=0; while [ $i -lt 2000 ]; do printf '\u{20ac}'; i=$((i+1)); done; echo\n\
             echo 'test a::b ... FAILED: connection timed out'; echo 'on stderr' >&2; exit 1",
        );
        let vcs = Git {
            retry_delay: Duration::ZERO,
            ..Git::new()
        };
        let said = format!(
            "{:#}",
            vcs.branch_push(&ws, "HEAD", "ns/1", None).unwrap_err()
        );
        let (stderr, stdout) = said.split_once("\nIt printed:\n").expect(&said);
        assert!(stderr.starts_with(
            "git push --force-with-lease=refs/heads/ns/1: origin HEAD:refs/heads/ns/1 failed: "
        ));
        assert!(stderr.contains("on stderr"), "{said}");
        assert!(stderr.contains("failed to push some refs"), "{said}");
        let (cut, kept) = stdout.split_once('\n').unwrap();
        assert_eq!(cut, "[... 2049 bytes cut from the start ...]");
        assert!(kept.starts_with('\u{20ac}'), "{said}");
        assert!(
            kept.ends_with("\u{20ac}\ntest a::b ... FAILED: connection timed out"),
            "{said}"
        );
        assert!(kept.len() <= 4000);
        let runs = std::fs::read_to_string(root.with_file_name("runs")).unwrap();
        assert_eq!(runs, "ran\n");
    }

    #[test]
    fn a_push_that_loses_the_remote_is_tried_again() {
        let (_tmp, root, ws) = repo_with_workspace();
        let tried = root.with_file_name("tried");
        let transport = format!(
            "sh -c 'if [ -e {0} ]; then exec git-receive-pack \"$@\"; fi; touch {0}; \
             echo Connection reset by peer >&2; exit 1' -",
            tried.display()
        );
        git(&root, &["config", "remote.origin.receivepack", &transport]);
        let vcs = Git {
            retry_delay: Duration::ZERO,
            ..Git::new()
        };
        vcs.branch_push(&ws, "HEAD", "ns/1", None).unwrap();
        let remote = root.with_file_name("origin.git");
        assert_eq!(
            run(&remote, &["rev-parse", "ns/1"]).unwrap(),
            run(&ws, &["rev-parse", "HEAD"]).unwrap()
        );
    }

    #[test]
    fn a_text_is_cut_only_past_its_limit_and_on_a_whole_character() {
        assert_eq!(end_keep(" abcd\n", 4), "abcd");
        assert_eq!(end_keep("", 4), "");
        assert_eq!(
            end_keep("abcdef", 4),
            "[... 2 bytes cut from the start ...]\ncdef"
        );
        assert_eq!(
            end_keep("\u{e9}\u{e9}\u{e9}", 3),
            "[... 4 bytes cut from the start ...]\n\u{e9}"
        );
    }

    #[test]
    fn a_rebase_left_unfinished_is_seen_and_its_branch_keeps_its_recorded_base() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        let base = vcs.workspace_base_find(&ws).unwrap();
        commit_file(&ws, "a.txt", "mine\n");
        let newer = commit_file(&root, "a.txt", "theirs\n");
        assert_eq!(vcs.workspace_rebasing(&ws).unwrap(), None);

        assert!(run(&ws, &["rebase", &newer]).is_err());
        assert_eq!(
            vcs.workspace_rebasing(&ws).unwrap(),
            Some(Unfinished {
                onto: Some(newer.clone())
            })
        );
        assert_eq!(vcs.workspace_base_find(&ws).unwrap(), base);
        vcs.workspace_base_set(&ws, &newer).unwrap();

        git(&ws, &["rebase", "--abort"]);
        assert_eq!(vcs.workspace_rebasing(&ws).unwrap(), None);
        assert_eq!(vcs.workspace_base_find(&ws).unwrap(), newer);
    }

    #[test]
    fn work_staged_and_not_staged_in_one_file_comes_through_a_rebase_as_it_was() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        commit_file(&ws, "mine.txt", "mine\n");
        std::fs::write(ws.join("a.txt"), "staged\n").unwrap();
        git(&ws, &["add", "a.txt"]);
        std::fs::write(ws.join("a.txt"), "not staged\n").unwrap();
        std::fs::write(ws.join("new.txt"), "new\n").unwrap();
        let newer = commit_file(&root, "b.txt", "b\n");

        assert!(vcs.workspace_changes_record(&ws).unwrap());
        assert!(vcs.workspace_changes_list(&ws).unwrap().is_empty());
        let rebased = vcs.workspace_rebase(&ws, &newer, OnConflict::Keep);
        vcs.workspace_changes_restore(&ws).unwrap();

        assert_eq!(rebased.unwrap(), Rebase::Done);
        assert_eq!(
            run(&ws, &["status", "--porcelain"]).unwrap(),
            "MM a.txt\n?? new.txt"
        );
        assert_eq!(run(&ws, &["show", ":a.txt"]).unwrap(), "staged");
        assert_eq!(
            std::fs::read_to_string(ws.join("a.txt")).unwrap(),
            "not staged\n"
        );
        assert_eq!(run(&ws, &["log", "-1", "--format=%s"]).unwrap(), "mine.txt");
        assert_eq!(run(&ws, &["rev-parse", "HEAD~1"]).unwrap(), newer);
    }

    #[test]
    fn commits_left_by_a_run_stopped_before_it_undid_them_are_undone_and_no_other() {
        let (_tmp, _root, ws) = repo_with_workspace();
        let vcs = Git::new();
        let mine = commit_file(&ws, "mine.txt", "mine\n");
        std::fs::write(ws.join("a.txt"), "edited\n").unwrap();
        assert!(vcs.workspace_changes_record(&ws).unwrap());

        vcs.workspace_changes_restore(&ws).unwrap();
        assert_eq!(vcs.workspace_head_find(&ws).unwrap(), mine);
        assert_eq!(run(&ws, &["status", "--porcelain"]).unwrap(), "M a.txt");
        vcs.workspace_changes_restore(&ws).unwrap();
        assert_eq!(vcs.workspace_head_find(&ws).unwrap(), mine);
    }

    #[test]
    fn work_in_the_middle_of_a_merge_is_not_recorded() {
        let (_tmp, _root, ws) = repo_with_workspace();
        let vcs = Git::new();
        std::fs::write(ws.join("a.txt"), "edited\n").unwrap();
        let head = vcs.workspace_head_find(&ws).unwrap();
        let merge_head = run(&ws, &["rev-parse", "--git-path", "MERGE_HEAD"]).unwrap();
        std::fs::write(ws.join(merge_head), format!("{head}\n")).unwrap();
        assert!(!vcs.workspace_changes_record(&ws).unwrap());
        assert_eq!(vcs.workspace_head_find(&ws).unwrap(), head);
    }

    #[test]
    fn a_conflict_kept_is_left_unfinished_and_continued_once_it_is_resolved() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        let mine = commit_file(&ws, "a.txt", "mine\n");
        let theirs = commit_file(&root, "a.txt", "theirs\n");
        let conflict = Rebase::Conflict(vec![Conflict {
            file: "a.txt".into(),
            commit: Some(theirs.clone()),
        }]);

        assert_eq!(
            vcs.workspace_rebase(&ws, &theirs, OnConflict::Keep)
                .unwrap(),
            conflict
        );
        assert_eq!(
            vcs.workspace_rebasing(&ws).unwrap(),
            Some(Unfinished {
                onto: Some(theirs.clone())
            })
        );
        assert_eq!(vcs.workspace_head_find(&ws).unwrap(), mine);
        assert_eq!(vcs.workspace_rebase_continue(&ws).unwrap(), conflict);

        std::fs::write(ws.join("a.txt"), "both\n").unwrap();
        git(&ws, &["add", "a.txt"]);
        assert_eq!(vcs.workspace_rebase_continue(&ws).unwrap(), Rebase::Done);
        assert_eq!(vcs.workspace_rebasing(&ws).unwrap(), None);
        assert_eq!(run(&ws, &["rev-parse", "HEAD~1"]).unwrap(), theirs);
    }

    #[test]
    fn the_head_of_an_unfinished_rebase_over_held_work_is_the_branchs_own_commit() {
        let (_tmp, root, ws) = repo_with_workspace();
        let vcs = Git::new();
        let mine = commit_file(&ws, "a.txt", "mine\n");
        let theirs = commit_file(&root, "a.txt", "theirs\n");
        std::fs::write(ws.join("staged.txt"), "staged\n").unwrap();
        git(&ws, &["add", "staged.txt"]);
        std::fs::write(ws.join("loose.txt"), "loose\n").unwrap();
        assert!(vcs.workspace_changes_record(&ws).unwrap());

        assert_eq!(
            vcs.workspace_rebase(&ws, &theirs, OnConflict::Keep)
                .unwrap(),
            Rebase::Conflict(vec![Conflict {
                file: "a.txt".into(),
                commit: Some(theirs.clone()),
            }])
        );
        assert_ne!(run(&ws, &["rev-parse", "ORIG_HEAD"]).unwrap(), mine);
        assert_eq!(vcs.workspace_head_find(&ws).unwrap(), mine);
    }

    #[test]
    fn a_rebase_that_fails_for_another_reason_is_an_error() {
        let (_tmp, _root, ws) = repo_with_workspace();
        let err = Git::new()
            .workspace_rebase(
                &ws,
                "0000000000000000000000000000000000000000",
                OnConflict::Abort,
            )
            .unwrap_err();
        assert!(err.to_string().contains("rebase"), "{err}");
    }

    #[test]
    fn a_file_of_a_commit_is_read_as_the_commit_has_it() {
        let repo = tempfile::tempdir().unwrap();
        let dir = repo.path();
        git(dir, &["init", "-q"]);
        std::fs::create_dir(dir.join("sub")).unwrap();
        commit_file(dir, "sub/a", "x\n");
        std::os::unix::fs::symlink("sub/a", dir.join("link")).unwrap();
        git(dir, &["add", "link"]);
        let base = commit_file(dir, "f", "1\n2\n3\n4\n5\n");
        commit_file(dir, "f", "1\nx\n3\n5\n6\n");
        let vcs = Git::new();

        for (file, kind) in [
            ("f", FileKind::Plain),
            ("sub/a", FileKind::Plain),
            ("sub", FileKind::Directory),
            ("link", FileKind::Other),
            ("g", FileKind::Missing),
        ] {
            assert_eq!(
                vcs.workspace_file_kind(dir, &base, file).unwrap(),
                kind,
                "{file}"
            );
        }
        assert!(vcs.workspace_file_kind(dir, "no-such-commit", "f").is_err());
        assert_eq!(
            vcs.workspace_file_read(dir, &base, "f").unwrap().as_deref(),
            Some("1\n2\n3\n4\n5\n")
        );
        assert_eq!(vcs.workspace_file_read(dir, &base, "g").unwrap(), None);
    }
}
