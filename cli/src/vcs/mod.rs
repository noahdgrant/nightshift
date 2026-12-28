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

/// What a commit has at a path, with the text of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Committed {
    Missing,
    Plain(String),
    /// What [`FileKind::Other`] is.
    Other,
}

/// A file of a workspace that was written or removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    /// Its path from the top of the workspace.
    pub file: PathBuf,
    /// When, in nanoseconds since the epoch. Of one that is gone, when its directory last changed.
    pub at: i64,
    /// Whether it is as the workspace's commit has it, so that only a commit made here changed it.
    pub committed: bool,
}

/// A file for a new commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    /// Where its text is on this machine.
    pub from: PathBuf,
    /// Its path in the commit, from the top of the repository.
    pub to: String,
}

/// The error of a directory that no checkout is around, which is not one the version control refuses
/// to read.
#[derive(Debug)]
pub struct NoCheckout(pub String);

impl std::fmt::Display for NoCheckout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NoCheckout {}

pub trait Vcs {
    /// The root of the main checkout of the repository `from` is in, even when `from` is
    /// another workspace of it.
    fn root_find(&self, from: &Path) -> Result<PathBuf>;

    /// What of the version control a session that writes unattended is kept from.
    fn guarded_get(&self) -> crate::containment::Guarded;

    /// The top of the checkout `from` is in, which is a workspace's own directory inside one. The
    /// directory alone decides it, never the environment, which a hook gets from the version control.
    /// With no checkout there the error is a [`NoCheckout`].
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
    /// files, untracked files that are not ignored, and their contents, also those of a repository
    /// made inside it, which a commit would not hold. Two snapshots are equal
    /// exactly when nothing changed between them.
    fn workspace_snapshot(&self, path: &Path) -> Result<String>;

    /// The paths in the workspace at `path` of the files that differ from its commit, gone and
    /// untracked ones too, also those of a repository made inside it. A linked worktree inside it is
    /// none.
    fn workspace_uncommitted_list(&self, path: &Path) -> Result<Vec<PathBuf>>;

    /// The files of the workspace at `path` that were written since `since`, in nanoseconds since
    /// the epoch, and those that are gone, whenever that was. Only those count that differ from the
    /// workspace's commit or that a commit made here since then changed: not what was fetched, or
    /// what moving to another commit wrote. A commit the workspace has moved away from since does
    /// not count either. It reads no file that git knows is unchanged and no untracked one.
    fn workspace_writes_list(&self, path: &Path, since: i64) -> Result<Vec<Written>>;

    /// Saves the workspace at `path` as it is: its commit, and the contents of its tracked files
    /// and of its untracked files that are not ignored. [`Vcs::workspace_restore`] puts it back.
    fn workspace_save(&self, path: &Path) -> Result<String>;

    /// Puts the workspace at `path` back as [`Vcs::workspace_save`] saved it in `saved`, when it
    /// changed since, and returns whether it had. Files added since that are not ignored are
    /// removed, and ignored files are left as they are. So is what changed in a repository
    /// made inside it.
    fn workspace_restore(&self, path: &Path, saved: &str) -> Result<bool>;

    /// A directory shared by all of the repository's workspaces where `ns` keeps what it
    /// remembers.
    fn state_dir_find(&self, root: &Path) -> Result<PathBuf>;

    /// Keeps files matching `pattern` out of the repository's changes, in every workspace of it,
    /// without a committed ignore file. `pattern` is anchored at the workspace's top.
    fn ignore_add(&self, root: &Path, pattern: &str) -> Result<()>;

    /// The commit the workspace's branch started from.
    fn workspace_base_find(&self, path: &Path) -> Result<String>;

    /// What the commit `head` changed since `base`, as a patch.
    fn change_diff(&self, path: &Path, base: &str, head: &str) -> Result<String>;

    /// How the workspace's branch, now on `base`, changes the code differently from the same
    /// branch as it was before a rebase, `before`: the comparison of the two changes, and the
    /// files whose change differs. A change that differs only in where its hunks sit, not in
    /// their lines, does not count.
    fn workspace_rework_compare(&self, path: &Path, before: &Before, base: &str) -> Result<Rework>;

    /// The files the commit `head` changed since `base`, relative to the top of the repository. A
    /// file that moved is listed under both names.
    fn files_changed(&self, path: &Path, base: &str, head: &str) -> Result<Vec<String>>;

    /// Whether `to` holds the change of `from` as a rebase onto the base of `to` leaves it: its files
    /// are exactly those the rebase gives, and the messages of the commits on top of each base are
    /// the same in the same order. That rebase goes by nothing of the repository but those commits,
    /// for a session can write the rest, and it does not look for where either leaves the base
    /// branch: a head that is not a line of commits on top of the base given with it is `Unknown`.
    /// All are full ids.
    fn change_same(&self, path: &Path, from: &Before, to: &Before) -> Result<Compared>;

    /// What commit `rev` has at `file`, relative to the top of the repository.
    fn workspace_file_kind(&self, path: &Path, rev: &str, file: &str) -> Result<FileKind>;

    /// The text of `file` at commit `rev`, or `None` when the commit has no such file.
    fn workspace_file_read(&self, path: &Path, rev: &str, file: &str) -> Result<Option<String>>;

    /// The plain files directly in the directory `dir` at commit `rev`, both relative to the top of
    /// the repository, by name. Empty when the commit has no such directory.
    fn workspace_files_in(&self, path: &Path, rev: &str, dir: &str) -> Result<Vec<String>>;

    /// Whether a commit the workspace at `path` stands on ever held or removed `file`, as far as its
    /// history is there.
    fn workspace_file_known(&self, path: &Path, file: &str) -> Result<bool>;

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

    /// The files git tracks in the directory `path`, such as the top of a workspace, relative to it.
    fn workspace_files_list(&self, path: &Path) -> Result<Vec<String>>;

    /// The changes in the workspace at `path` that are not committed, one per entry, and empty
    /// when everything is committed. Files `ns` keeps there are not counted.
    fn workspace_changes_list(&self, path: &Path) -> Result<Vec<String>>;

    /// The commits in the history of `head`, itself first, that none of `others` has in its own. `head` is
    /// fetched from the remote when it is not here.
    fn commits_only_list(
        &self,
        path: &Path,
        head: &str,
        others: &[&str],
    ) -> Result<Vec<OnlyCommit>>;

    /// Whether `commit` does nothing but merge `base`, or a commit it comes from, into another: its files
    /// are what git makes of the two with no conflict.
    fn base_merge_is(&self, path: &Path, commit: &str, base: &str) -> bool;

    /// The commands for a person who finds `branch` on the remote at `held`, run in the checkout at
    /// `path`. `held` was made on `made_on`, a commit of its history, when that is known.
    fn remote_commit_help(
        &self,
        path: &Path,
        branch: &str,
        held: &str,
        made_on: Option<&str>,
    ) -> RemoteCommitHelp;

    /// The command that puts `branch` on the remote back from `held` to `to`, a commit the checkout at
    /// `path` has.
    fn branch_back_help(&self, path: &Path, branch: &str, held: &str, to: &str) -> String;

    /// Points `branch` on the remote at `commit`, which the repository at `path` has, wherever the
    /// branch of that name here is by now. Refused when the remote's is not at `expected`, or, for
    /// `None`, when the remote has one: whoever moved it would lose what they pushed.
    fn branch_push(
        &self,
        path: &Path,
        commit: &str,
        branch: &str,
        expected: Option<&str>,
    ) -> Result<()>;

    /// Publishes `files`, paths relative to the workspace at `path`, as the only files of a new
    /// commit with no parent, each at the top of its tree under its own file name, and points
    /// `branch` on the remote at it, in place of the last one published there. Refused when the branch
    /// is at a commit with a parent, which this never makes. Returns the commit. The workspace's own
    /// branch, index and files are left as they are.
    fn files_publish(
        &self,
        path: &Path,
        branch: &str,
        files: &[&Path],
        message: &str,
    ) -> Result<String>;

    /// Makes a commit on top of `base` that adds `files`, and returns it. No branch is at it, and the
    /// checkout at `path` is left as it is.
    fn files_commit(
        &self,
        path: &Path,
        base: &str,
        files: &[Added],
        message: &str,
    ) -> Result<String>;

    /// The commit the remote says its `branch` is at, not what a local ref says. `None` when it has
    /// no such branch.
    fn branch_published_find(&self, root: &Path, branch: &str) -> Result<Option<String>>;

    /// Points `branch` on the remote at `commit`, which the repository at `path` has, and fails when
    /// the remote's is not at `over` by then. `None` is for a branch the remote does not have.
    fn branch_publish(
        &self,
        path: &Path,
        commit: &str,
        branch: &str,
        over: Option<&str>,
    ) -> Result<()>;

    /// The branches of the remote that `words`, one command of a shell script run in `dir`, would
    /// write to when it is a push with the VCS's own command-line tool; `None` when it is not one.
    /// A push that names no branch, or names only the current one by an alias, writes to the
    /// branch `dir` is on.
    fn push_branches_find(&self, dir: &Path, words: &[String]) -> Result<Option<Vec<String>>>;

    /// Whether `words`, one command of a shell script, is one of the VCS's own command-line tool that
    /// is known to change nothing on the remote and to leave the checkout on its branch.
    fn command_only_reads(&self, words: &[String]) -> bool;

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

    /// The newest commit that is part of the history of both `head` and `commit`: where `head`
    /// leaves the base branch, when `commit` is its newest. An error when they share none.
    fn fork_find(&self, path: &Path, head: &str, commit: &str) -> Result<String>;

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

    /// What `workspace_snapshot` gives for a workspace that holds `commit` and no other change.
    fn commit_snapshot(&self, path: &Path, commit: &str) -> Result<String>;

    /// Makes the files in the workspace at `path` those of its branch's commit, as they are not
    /// once something else has moved the branch. What is not committed is lost, but not ignored
    /// files.
    fn workspace_head_restore(&self, path: &Path) -> Result<()>;

    /// Moves the workspace's branch from the commit `from` to `to`, with the files the two differ
    /// in. Every other file stays as it is, also one git does not track, but a file git ignores that is
    /// where `to` has one is overwritten. An error that says why, with nothing changed, when the
    /// branch is not at `from` or work that is not committed is in the way.
    fn workspace_head_move(&self, path: &Path, from: &str, to: &str) -> Result<()>;

    /// Records the base the workspace's branch is judged against: the commit count
    /// starts from it. It may be a commit the branch has yet to be rebased onto.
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

/// How a commit compares with a rebase of another.
#[derive(Debug, PartialEq, Eq)]
pub enum Compared {
    /// It holds exactly the files and the messages the rebase gives.
    Same,
    /// It holds exactly the files, with other messages.
    Reworded,
    /// It holds exactly the files, in `to` commits where the other has `from`.
    Recounted {
        from: usize,
        to: usize,
    },
    Another,
    /// The rebase conflicts, so whatever the commit holds was resolved by something.
    Conflict,
    /// The rebase could not be worked out, for this reason.
    Unknown(String),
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

/// A change as it was at some time, as before a rebase: the commit it started from and its head.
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

/// One commit of a list for people.
pub struct OnlyCommit {
    pub id: String,
    pub author: String,
    pub subject: String,
}

/// The commands, each one line for a shell, that keep a commit a person pushed.
pub struct RemoteCommitHelp {
    /// Makes all that it changed since the commit it was made on one more commit of the checkout's branch.
    /// `None` when that commit is not known.
    pub bring: Option<String>,
    /// Shows what it has that the checkout's commit does not, in the files it changed, or in all.
    pub show: String,
    /// Puts it on a branch of its own on the remote.
    pub aside: String,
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
