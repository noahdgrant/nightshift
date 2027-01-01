mod git;

use std::path::{Path, PathBuf};

use anyhow::Result;

pub type EpochNanos = i64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Missing,
    Plain,
    Directory,
    /// A link or another repository.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Committed {
    Missing,
    Plain(String),
    Other,
    /// A directory of its path is a link or another repository, which only a checkout follows.
    BehindLink,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub file: PathBuf,
    /// Of a file that is gone, when its directory last changed.
    pub at: EpochNanos,
    /// It is as the workspace's commit has it, so that only a commit made here changed it.
    pub committed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    pub from: PathBuf,
    pub to: String,
}

/// Not the error of a checkout that the version control refuses to read.
#[derive(Debug)]
pub struct NoCheckout(pub String);

impl std::fmt::Display for NoCheckout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NoCheckout {}

pub trait Vcs {
    /// The root of the main checkout, also when `from` is in another workspace.
    fn root_find(&self, from: &Path) -> Result<PathBuf>;

    /// Every workspace of the repository, wherever it was made, the main checkout first.
    fn workspaces_list(&self, from: &Path) -> Result<Vec<PathBuf>>;

    fn guarded_get(&self) -> crate::containment::Guarded;

    /// Goes by the directory alone, never the environment, which a hook gets from the version
    /// control. With no checkout there the error is a [`NoCheckout`].
    fn workspace_find(&self, from: &Path) -> Result<PathBuf>;

    fn remote_addresses_list(&self, path: &Path) -> Result<Vec<String>>;

    fn origin_address_get(&self, path: &Path) -> Result<Option<String>>;

    /// Whether the repository lacks the older commits, as a shallow clone does.
    fn history_is_cut(&self, root: &Path) -> Result<bool>;

    fn branch_is_here(&self, root: &Path, branch: &str) -> bool;

    /// A `branch` that exists is checked out as it is; `base` is for a new one, and `None` is the
    /// current commit.
    fn workspace_create(
        &self,
        root: &Path,
        path: &Path,
        branch: &str,
        base: Option<&str>,
    ) -> Result<()>;

    /// Every file there is committed, an ignored one too.
    fn workspace_init(&self, path: &Path) -> Result<()>;

    /// Commits every change there is, to an ignored file too.
    fn workspace_changes_commit(&self, path: &Path, message: &str) -> Result<()>;

    /// `change` is a file that holds a diff. What it changes is not committed.
    fn workspace_change_apply(&self, path: &Path, change: &Path) -> Result<()>;

    /// Two are equal exactly when nothing that a commit would hold changed between them, nor
    /// anything in a repository made inside the workspace, which a commit would not hold.
    fn workspace_snapshot(&self, path: &Path) -> Result<String>;

    fn workspace_uncommitted_list(&self, path: &Path) -> Result<Vec<PathBuf>>;

    /// The files written since `since`, and those that are gone, whenever that was. Only those
    /// count that differ from the workspace's commit or that a commit made here since then changed:
    /// not what was fetched, or what moving to another commit wrote.
    fn workspace_writes_list(&self, path: &Path, since: EpochNanos) -> Result<Vec<Written>>;

    fn workspace_save(&self, path: &Path) -> Result<String>;

    /// Returns whether the workspace had changed since. What changed in a repository made inside it
    /// is left as it is.
    fn workspace_restore(&self, path: &Path, saved: &str) -> Result<bool>;

    /// `path` is in the workspace `root`. A committed file is not ignored, whatever the patterns say.
    fn path_is_ignored(&self, root: &Path, path: &Path) -> Result<bool>;

    /// Shared by all of the repository's workspaces.
    fn state_dir_find(&self, root: &Path) -> Result<PathBuf>;

    /// In every workspace of the repository, without a committed ignore file.
    fn ignore_add(&self, root: &Path, pattern: &str) -> Result<()>;

    fn workspace_base_find(&self, path: &Path) -> Result<String>;

    fn change_diff(&self, path: &Path, base: &str, head: &str) -> Result<String>;

    fn workspace_rework_compare(&self, path: &Path, before: &Before, base: &str) -> Result<Rework>;

    /// A file that moved is listed under both names.
    fn files_changed(&self, path: &Path, base: &str, head: &str) -> Result<Vec<String>>;

    /// Whether `to` holds the change of `from` as a rebase onto the base of `to` leaves it. That
    /// rebase goes by nothing of the repository but the commits, for a session can write the rest.
    /// All ids are full.
    fn change_same(&self, path: &Path, from: &Before, to: &Before) -> Result<Compared>;

    fn workspace_file_kind(&self, path: &Path, rev: &str, file: &str) -> Result<FileKind>;

    fn workspace_file_read(&self, path: &Path, rev: &str, file: &str) -> Result<Option<String>>;

    /// Only the plain files, and none when the commit has no such directory.
    fn workspace_files_in(&self, path: &Path, rev: &str, dir: &str) -> Result<Vec<String>>;

    /// Whether a commit the workspace stands on ever held or removed `file`, as far as its history
    /// is here.
    fn workspace_file_known(&self, path: &Path, file: &str) -> Result<bool>;

    fn commit_find(&self, path: &Path, rev: &str) -> Result<String>;

    /// Fetches `commit`, a full id, when only the remote has it.
    fn commit_gone(&self, path: &Path, commit: &str) -> Result<bool>;

    /// `None` for the first commit of a history. A parent the repository does not have is an error.
    fn commit_parent_find(&self, path: &Path, commit: &str) -> Result<Option<String>>;

    /// Writes the files of the commit into the directory `to`.
    fn commit_files_write(&self, path: &Path, commit: &str, to: &Path) -> Result<()>;

    fn commit_show(&self, path: &Path, commit: &str) -> Result<CommitChange>;

    fn workspace_commit_reword(&self, path: &Path, message: &str) -> Result<()>;

    fn workspace_commits_count(&self, path: &Path, base: &str) -> Result<usize>;

    fn workspace_files_list(&self, path: &Path) -> Result<Vec<String>>;

    fn workspace_changes_list(&self, path: &Path) -> Result<Vec<String>>;

    /// The commits in the history of `head`, itself first, that none of `others` has. `head` is
    /// fetched when it is not here.
    fn commits_only_list(
        &self,
        path: &Path,
        head: &str,
        others: &[&str],
    ) -> Result<Vec<OnlyCommit>>;

    /// Whether `commit` does nothing but merge a commit of `base` into another: its files are what
    /// git makes of the two with no conflict.
    fn base_merge_is(&self, path: &Path, commit: &str, base: &str) -> bool;

    /// `held` was made on `made_on`, when that is known.
    fn remote_commit_help(
        &self,
        path: &Path,
        branch: &str,
        held: &str,
        made_on: Option<&str>,
    ) -> RemoteCommitHelp;

    fn branch_back_help(&self, path: &Path, branch: &str, held: &str, to: &str) -> String;

    /// Refused when the remote's branch is not at `expected`, or, for `None`, when the remote has
    /// one: whoever moved it would lose what they pushed.
    fn branch_push(
        &self,
        path: &Path,
        commit: &str,
        branch: &str,
        expected: Option<&str>,
    ) -> Result<()>;

    fn files_publish(
        &self,
        path: &Path,
        branch: &str,
        files: &[&Path],
        message: &str,
    ) -> Result<String>;

    /// No branch is at the commit it returns.
    fn files_commit(
        &self,
        path: &Path,
        base: &str,
        files: &[Added],
        message: &str,
    ) -> Result<String>;

    /// Asks the remote, for a session can move a local ref.
    fn branch_published_find(&self, root: &Path, branch: &str) -> Result<Option<String>>;

    /// Fails when the remote's branch is not at `over`. `None` is for a branch the remote does not
    /// have.
    fn branch_publish(
        &self,
        path: &Path,
        commit: &str,
        branch: &str,
        over: Option<&str>,
    ) -> Result<()>;

    /// `words` is one command of a shell script run in `dir`; `None` when it is no push. One that
    /// names no branch writes to the branch `dir` is on.
    fn push_branches_find(&self, dir: &Path, words: &[String]) -> Result<Option<Vec<String>>>;

    /// Whether the command is known to change nothing on the remote and to leave the checkout on
    /// its branch.
    fn command_only_reads(&self, words: &[String]) -> bool;

    fn workspace_head_find(&self, path: &Path) -> Result<String>;

    /// The base branch is the remote's default branch, as the remote says it now: a session can
    /// move any local ref. `None` when the remote names none.
    fn base_branch_find(&self, root: &Path) -> Result<Option<String>>;

    /// The base branch's newest commit.
    fn base_fetch(&self, root: &Path) -> Result<Option<String>>;

    /// `head` is a commit the remote has, and is fetched when it is not here.
    fn commit_contains(&self, path: &Path, head: &str, commit: &str) -> Result<bool>;

    /// `head` is the last commit of the change's branch, and `merged_as` the commit of the base
    /// branch it merged as. Each is fetched when it is not here.
    fn change_base_find(&self, path: &Path, head: &str, merged_as: &str) -> Result<String>;

    fn workspace_contains(&self, path: &Path, commit: &str) -> Result<bool>;

    fn fork_find(&self, path: &Path, head: &str, commit: &str) -> Result<String>;

    fn workspace_rebasing(&self, path: &Path) -> Result<Option<Unfinished>>;

    fn workspace_rebase(&self, path: &Path, onto: &str, on_conflict: OnConflict) -> Result<Rebase>;

    /// A rebase that cannot go on though no file has a conflict left is a [`Rebase::Conflict`] with
    /// no files.
    fn workspace_rebase_continue(&self, path: &Path) -> Result<Rebase>;

    /// The end of a sentence that tells a session to finish the rebase.
    fn rebase_finish_help(&self) -> &'static str;

    fn held_changes_help(&self) -> String;

    /// Puts the work that is not committed in commits of its own, so that a rebase takes it along,
    /// until `workspace_changes_restore`. False, with nothing changed, when another operation, such
    /// as a merge, is unfinished there.
    fn workspace_changes_record(&self, path: &Path) -> Result<bool>;

    /// Does nothing while a rebase is unfinished.
    fn workspace_changes_restore(&self, path: &Path) -> Result<()>;

    /// What `workspace_snapshot` gives for a workspace that holds `commit` and no other change.
    fn commit_snapshot(&self, path: &Path, commit: &str) -> Result<String>;

    /// What is not committed is lost, but not ignored files.
    fn workspace_head_restore(&self, path: &Path) -> Result<()>;

    /// A file git ignores is overwritten where `to` has one.
    fn workspace_head_move(&self, path: &Path, from: &str, to: &str) -> Result<()>;

    /// It may be a commit the branch has yet to be rebased onto.
    fn workspace_base_set(&self, path: &Path, base: &str) -> Result<()>;

    /// Asks nothing of the remote, for one that fails would throw a finished build away. The recorded
    /// base stays when the branch has not been rebased past it.
    fn workspace_base_anchor(&self, path: &Path, base_branch: &str) -> Result<()>;

    fn branch_delete(&self, root: &Path, branch: &str) -> Result<()>;

    fn root_update(&self, root: &Path) -> Result<()>;

    fn workspace_discard(&self, root: &Path, path: &Path) -> Result<()>;

    /// Keeps the branch. Fails when the workspace has changes that are not committed.
    fn workspace_remove(&self, root: &Path, path: &Path) -> Result<()>;

    fn workspaces_prune(&self, root: &Path) -> Result<()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnConflict {
    Abort,
    Keep,
}

/// How a commit compares with a rebase of another.
#[derive(Debug, PartialEq, Eq)]
pub enum Compared {
    Same,
    Reworded,
    Recounted { from: usize, to: usize },
    Another,
    Conflict,
    Unknown(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Rebase {
    Done,
    Conflict(Vec<Conflict>),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Unfinished {
    pub onto: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub file: String,
    /// The newest commit that changed the file on the new base since the branch left it. `None`
    /// when none did by this name, as when the branch renamed it.
    pub commit: Option<String>,
}

/// A change as it was at some time, as before a rebase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Before {
    pub base: String,
    pub head: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Rework {
    pub comparison: String,
    pub files: Vec<String>,
    /// Those of `files` that the change before did not touch at all.
    pub outside: Vec<String>,
    /// The files the base branch changed between the two bases.
    pub brought: Vec<String>,
}

pub fn get() -> Box<dyn Vcs> {
    Box::new(git::Git::new())
}

pub struct OnlyCommit {
    pub id: String,
    pub author: String,
    pub subject: String,
}

pub struct RemoteCommitHelp {
    /// Makes all that the commit changed one more commit of the checkout's branch. `None` when it
    /// is not known what it was made on.
    pub bring: Option<String>,
    pub show: String,
    /// Puts the commit on a branch of its own on the remote.
    pub aside: String,
}

pub struct CommitChange {
    pub diff: String,
    pub subject: String,
    pub body: String,
}
