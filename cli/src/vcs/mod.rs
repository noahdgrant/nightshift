//! Version control behind one trait. Everything specific to a tool lives in its own file here.

mod git;

use std::path::{Path, PathBuf};

use anyhow::Result;

/// What a commit has at a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Missing,
    /// A file whose text is its own.
    Plain,
    /// A directory, a link or another repository.
    Other,
}

pub trait Vcs {
    /// The root of the main checkout of the repository `from` is in, even when `from` is
    /// another workspace of it.
    fn root_find(&self, from: &Path) -> Result<PathBuf>;

    /// What of the version control a session that writes unattended is kept from.
    fn guarded_get(&self) -> crate::containment::Guarded;

    /// The top of the checkout `from` is in, which is a workspace's own directory inside one.
    fn workspace_find(&self, from: &Path) -> Result<PathBuf>;

    /// The address of each remote of the repository `path` is in. With none it has no forge either.
    fn remote_addresses_list(&self, path: &Path) -> Result<Vec<String>>;

    /// The address of the remote the repository `path` is in was cloned from and pushes to, if any.
    fn origin_address_get(&self, path: &Path) -> Result<Option<String>>;

    /// Adds a workspace at `path` on `branch` for the repository at `root`. A branch that
    /// exists is checked out; otherwise it is created from `base`, or from the current
    /// commit when `base` is `None`.
    fn workspace_create(
        &self,
        root: &Path,
        path: &Path,
        branch: &str,
        base: Option<&str>,
    ) -> Result<()>;

    /// Makes the existing directory `path` a repository with one commit of everything in it.
    fn workspace_init(&self, path: &Path) -> Result<()>;

    /// A fingerprint of everything in the workspace at `path` that a commit would hold: tracked
    /// files, untracked files that are not ignored, and their contents. Two snapshots are equal
    /// exactly when nothing changed between them.
    fn workspace_snapshot(&self, path: &Path) -> Result<String>;

    /// Saves the workspace at `path` as it is: its commit, and the contents of its tracked files
    /// and of its untracked files that are not ignored. [`Vcs::workspace_restore`] puts it back.
    fn workspace_save(&self, path: &Path) -> Result<String>;

    /// Puts the workspace at `path` back as [`Vcs::workspace_save`] saved it in `saved`, when it
    /// changed since, and returns whether it had. Files added since that are not ignored are
    /// removed, and ignored files are left as they are.
    fn workspace_restore(&self, path: &Path, saved: &str) -> Result<bool>;

    /// A directory shared by all of the repository's workspaces where `ns` keeps what it
    /// remembers.
    fn state_dir_find(&self, root: &Path) -> Result<PathBuf>;

    /// Keeps files matching `pattern` out of the repository's changes, in every workspace of it,
    /// without a committed ignore file. `pattern` is anchored at the workspace's top.
    fn ignore_add(&self, root: &Path, pattern: &str) -> Result<()>;

    /// The commit the workspace's branch started from.
    fn workspace_base_find(&self, path: &Path) -> Result<String>;

    /// What the workspace's branch changed since `base`, as a patch.
    fn workspace_diff(&self, path: &Path, base: &str) -> Result<String>;

    /// How the workspace's branch, now on `base`, changes the code differently from the same
    /// branch as it was before a rebase, `before`: the comparison of the two changes, and the
    /// files whose change differs. A change that differs only in where its hunks sit, not in
    /// their lines, does not count.
    fn workspace_rework_compare(&self, path: &Path, before: &Before, base: &str) -> Result<Rework>;

    /// The files the workspace's branch changed since `base`, relative to the top of the
    /// repository. A file that moved is listed under both names.
    fn workspace_files_changed(&self, path: &Path, base: &str) -> Result<Vec<String>>;

    /// What commit `rev` has at `file`, relative to the top of the repository.
    fn workspace_file_kind(&self, path: &Path, rev: &str, file: &str) -> Result<FileKind>;

    /// The text of `file` at commit `rev`, or `None` when the commit has no such file.
    fn workspace_file_read(&self, path: &Path, rev: &str, file: &str) -> Result<Option<String>>;

    /// The full id of the commit `rev` names in the repository at `path`; an error when it names
    /// no commit.
    fn commit_find(&self, path: &Path, rev: &str) -> Result<String>;

    /// Whether neither the repository at `path` nor its remote has `commit`, a full id. Fetches it
    /// when only the remote has it; an error when the remote does not say.
    fn commit_gone(&self, path: &Path, commit: &str) -> Result<bool>;

    /// What the commit changed and said.
    fn commit_show(&self, path: &Path, commit: &str) -> Result<CommitChange>;

    /// Gives the last commit of the workspace's branch the message `message`. What it changed stays,
    /// and so does what is not committed.
    fn workspace_commit_reword(&self, path: &Path, message: &str) -> Result<()>;

    /// How many commits the workspace's branch holds past `base`.
    fn workspace_commits_count(&self, path: &Path, base: &str) -> Result<usize>;

    /// The files git tracks in the workspace at `path`, relative to its top.
    fn workspace_files_list(&self, path: &Path) -> Result<Vec<String>>;

    /// The changes in the workspace at `path` that are not committed, one per entry, and empty
    /// when everything is committed. Files `ns` keeps there are not counted.
    fn workspace_changes_list(&self, path: &Path) -> Result<Vec<String>>;

    /// Publishes `branch` from the workspace at `path` to the remote.
    fn branch_push(&self, path: &Path, branch: &str) -> Result<()>;

    /// Publishes `files`, paths relative to the workspace at `path`, as the only files of a new
    /// commit with no parent, each at the top of its tree under its own file name, and points
    /// `branch` on the remote at it, whatever it held. Returns the commit. The workspace's own
    /// branch, index and files are left as they are.
    fn files_publish(
        &self,
        path: &Path,
        branch: &str,
        files: &[&Path],
        message: &str,
    ) -> Result<String>;

    /// The branches of the remote that `words`, one command of a shell script run in `dir`, would
    /// write to when it is a push with the VCS's own command-line tool; `None` when it is not one.
    /// A push that names no branch, or names only the current one by an alias, writes to the
    /// branch `dir` is on.
    fn push_branches_find(&self, dir: &Path, words: &[String]) -> Result<Option<Vec<String>>>;

    /// The commit the workspace's branch is at. While a rebase of it is unfinished, the commit it was
    /// at before, without the commits `workspace_changes_record` made.
    fn workspace_head_find(&self, path: &Path) -> Result<String>;

    /// Fetches the base branch (the branch the main checkout at `root` is on) from the remote and
    /// returns the commit the remote says it is at, not what a local ref says. `None` when the
    /// remote has no such branch.
    fn base_fetch(&self, root: &Path) -> Result<Option<String>>;

    /// Whether `commit` is part of the history of `head`, a commit the remote has, such as a change
    /// request's head. The workspace at `path` fetches `head` when it does not have it.
    fn commit_contains(&self, path: &Path, head: &str, commit: &str) -> Result<bool>;

    /// The commit a merged change was made on, given `head`, the last commit of its branch, and
    /// `merged_as`, the commit of the base branch it merged as: the last commit the branch has in
    /// common with the base branch as it was before the merge. It holds for a squash, a rebase and a
    /// merge commit, also when others merged in between. The repository at `path` fetches a commit it
    /// does not have.
    fn change_base_find(&self, path: &Path, head: &str, merged_as: &str) -> Result<String>;

    /// Whether `commit` is part of the workspace's branch.
    fn workspace_contains(&self, path: &Path, commit: &str) -> Result<bool>;

    /// The newest commit of the workspace's branch that is part of the history of `commit`: where the
    /// branch leaves the base branch, when `commit` is its newest. An error when they share none.
    fn workspace_fork_find(&self, path: &Path, commit: &str) -> Result<String>;

    /// The rebase of the workspace's branch that was started and has not ended, as by a session
    /// that was stopped while it resolved a conflict. `None` when there is none.
    fn workspace_rebasing(&self, path: &Path) -> Result<Option<Unfinished>>;

    /// Rebases the workspace's branch onto `onto`, and on a conflict does what `on_conflict` says.
    fn workspace_rebase(&self, path: &Path, onto: &str, on_conflict: OnConflict) -> Result<Rebase>;

    /// Continues the rebase `workspace_rebasing` found, when no file has a conflict left. A conflict
    /// that is left, a new one, or a rebase that cannot go on, whose list of files is then empty,
    /// leaves it unfinished.
    fn workspace_rebase_continue(&self, path: &Path) -> Result<Rebase>;

    /// How a session finishes a rebase left unfinished, with the tool's own commands, as the end of
    /// a sentence that tells it to.
    fn rebase_finish_help(&self) -> &'static str;

    /// Where the work that `workspace_changes_record` held for a rebase is while the rebase is
    /// unfinished, and what a session does with it, as sentences that tell it to.
    fn held_changes_help(&self) -> String;

    /// Puts the work in the workspace that is not committed, but not ignored files, in commits of
    /// its own on the branch, so a rebase takes it along. `workspace_changes_restore` undoes it.
    /// False, with nothing changed, when it cannot be: another operation, such as a merge, is
    /// unfinished there.
    fn workspace_changes_record(&self, path: &Path) -> Result<bool>;

    /// Undoes the commits `workspace_changes_record` made that the branch ends in, if any: their work
    /// is again not committed, staged as it was. Does nothing while a rebase is unfinished.
    fn workspace_changes_restore(&self, path: &Path) -> Result<()>;

    /// What `workspace_snapshot` gives for a workspace that holds its branch's commit and no other
    /// change.
    fn workspace_head_snapshot(&self, path: &Path) -> Result<String>;

    /// Records the base the workspace's branch is judged against: `workspace_diff` and the
    /// commit count start from it. It may be a commit the branch has yet to be rebased onto.
    fn workspace_base_set(&self, path: &Path, base: &str) -> Result<()>;

    /// Moves the recorded base to the commit where the workspace's branch leaves the base
    /// branch, as the remote-tracking ref of the main checkout at `root` last saw it. Reads
    /// only local refs. The base stays put when the tracking ref is missing, or when the new
    /// commit would not be past the recorded base (the branch has not been rebased onto it).
    fn workspace_base_anchor(&self, root: &Path, path: &Path) -> Result<()>;

    /// Deletes `branch` from the repository at `root`, and what `ns` remembers of where it
    /// started. The branch must not be checked out in any workspace.
    fn branch_delete(&self, root: &Path, branch: &str) -> Result<()>;

    /// Brings the main checkout at `root` up to date with what its branch tracks on the remote,
    /// by fast-forward only. Does nothing when the branch tracks nothing.
    fn root_update(&self, root: &Path) -> Result<()>;

    /// Removes the workspace at `path` even when it holds changes that are not committed.
    fn workspace_discard(&self, root: &Path, path: &Path) -> Result<()>;

    /// Removes the workspace at `path` and keeps its branch. Fails when the workspace has
    /// uncommitted changes.
    fn workspace_remove(&self, root: &Path, path: &Path) -> Result<()>;

    /// Forgets the workspaces of the repository at `root` whose directory is gone.
    fn workspaces_prune(&self, root: &Path) -> Result<()>;
}

/// What a rebase that conflicts leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnConflict {
    /// The rebase is aborted, and the workspace is as it was.
    Abort,
    /// The rebase stays unfinished, with the conflicts in the workspace.
    Keep,
}

/// How a rebase of the workspace's branch ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Rebase {
    /// The branch now sits on the new commit.
    Done,
    /// The branch could not be moved. These are the files that conflicted.
    Conflict(Vec<Conflict>),
}

/// A rebase that was started and has not ended.
#[derive(Debug, PartialEq, Eq)]
pub struct Unfinished {
    /// The commit the branch is rebased onto. `None` when the tool does not say.
    pub onto: Option<String>,
}

/// One file a rebase conflicted in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// The file's path in the repository.
    pub file: String,
    /// The newest commit on the new base, since the branch left it, that changed the file: the
    /// change the branch's own conflicts with. `None` when no commit there changed it by this name,
    /// as when the branch's own commit renamed it and the base changed it under the old name.
    pub commit: Option<String>,
}

/// Where a workspace's branch was before a rebase: the commit it started from and its head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Before {
    pub base: String,
    pub head: String,
}

/// How a branch's change after a rebase differs from the same change before it.
#[derive(Debug, PartialEq, Eq)]
pub struct Rework {
    /// The two changes compared, commit by commit, as text a session reads.
    pub comparison: String,
    /// The files whose change differs, relative to the top of the repository.
    pub files: Vec<String>,
    /// Those of `files` that the change before did not touch at all.
    pub outside: Vec<String>,
    /// The files the base branch changed between the two bases.
    pub brought: Vec<String>,
}

/// The version control `ns` uses. The only place a tool is chosen.
pub fn get() -> Box<dyn Vcs> {
    Box::new(git::Git::new())
}

/// What one commit changed and said.
pub struct CommitChange {
    /// The diff the commit made.
    pub diff: String,
    /// The first line of its message.
    pub subject: String,
    /// The body of its message: what follows the subject line.
    pub body: String,
}
