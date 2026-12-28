//! Code forges (units and change requests) behind one trait. Everything specific to one lives
//! in its own file.

pub mod change_request_template;
pub mod codeowners;
mod github;
pub mod issue_forms;
pub mod workflow;

use std::path::Path;

use anyhow::Result;
use chrono::{DateTime, Local};

use crate::record::{self, Records};
use crate::record_approval;
use crate::vcs::Committed;

/// The parts of a remote's address.
struct Address {
    by_ssh: bool,
    /// In small letters, with no user and no port.
    host: String,
    /// What follows the host.
    path: String,
}

impl Address {
    /// `None` when `address` names no host, as a path does.
    fn parse(address: &str) -> Option<Self> {
        let (by_ssh, authority, path) = match address.split_once("://") {
            Some((scheme, rest)) => {
                let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
                (scheme.contains("ssh"), authority, path)
            }
            // `user@host:path`. With a slash before the colon it is a path.
            None => match address.split_once(':') {
                Some((host, path)) if !host.contains('/') => (true, host, path),
                Some(_) | None => return None,
            },
        };
        let host = authority.rsplit('@').next().unwrap_or_default();
        let host = host.split(':').next().unwrap_or_default().to_lowercase();
        (!host.is_empty()).then(|| Self {
            by_ssh,
            host,
            path: path.to_string(),
        })
    }
}

pub trait Forge {
    /// The login the forge sees `ns` as when it works on the repository at `repo`. An error
    /// when the forge answers with a login other than the account the config names.
    fn login_get(&self, repo: &Path) -> Result<String>;

    /// Whether this forge serves the remote at `address`, known without calling the forge.
    fn remote_served(&self, address: &str) -> bool;

    /// The name of the repository on the forge that `repo` stands for, with its host and owner. With
    /// several remotes, as in a fork, it may not be the one a person has in mind.
    fn repository_name_get(&self, repo: &Path) -> Result<String>;

    /// Whether only the people given access to the repository on the forge that `repo` stands for can
    /// read it, and what is filed there.
    fn repository_is_private(&self, repo: &Path) -> Result<bool>;

    /// Why the repository that a call for `repo` would change is not surely the one at `origin`,
    /// the address of the remote it was cloned from, and how to go on. `None` when it is.
    fn origin_problem(&self, repo: &Path, origin: Option<&str>) -> Option<String>;

    /// The default branch of the repository at `repo`.
    fn default_branch_get(&self, repo: &Path) -> Result<String>;

    /// Whether changes reach `branch` through a merge queue of the forge.
    fn merge_queue_exists(&self, repo: &Path, branch: &str) -> Result<bool>;

    /// Those of the checks `wanted` that nothing on the forge requires of a change request before it
    /// merges into `branch`.
    fn branch_checks_missing(
        &self,
        repo: &Path,
        branch: &str,
        wanted: &[&str],
    ) -> Result<Vec<String>>;

    /// Has the forge require each of `checks`, which `branch_checks_missing` returned, of a change
    /// request before it merges into `branch`. A rule the branch has keeps every other setting, and
    /// one that cannot be read whole is left as it is.
    fn branch_checks_require(
        &self,
        repo: &Path,
        branch: &str,
        checks: &[&str],
    ) -> Result<ChecksRequired>;

    /// The unit `number` of the repository at `repo`.
    fn unit_get(&self, repo: &Path, number: u64) -> Result<Unit>;

    /// The labels the repository at `repo` has, with their descriptions.
    fn labels_list(&self, repo: &Path) -> Result<Vec<Label>>;

    /// The titles of the milestones the repository at `repo` has, open and closed.
    fn milestones_list(&self, repo: &Path) -> Result<Vec<String>>;

    /// Creates the label `name`, which the repository does not have.
    fn label_create(&self, repo: &Path, name: &str, description: &str) -> Result<()>;

    /// Renames the label `from` to `to`, which keeps every unit that carries it.
    fn label_rename(&self, repo: &Path, from: &str, to: &str) -> Result<()>;

    /// Sets the description of the label `name`, which the repository has.
    fn label_describe(&self, repo: &Path, name: &str, description: &str) -> Result<()>;

    /// The names of the native unit types the repository at `repo` has. An error when the forge
    /// cannot say; none when it has no such types.
    fn unit_types_list(&self, repo: &Path) -> Result<Vec<String>>;

    /// Sets the native type of unit `number` to `name`, one of those `unit_types_list` names.
    fn unit_type_set(&self, repo: &Path, number: u64, name: &str) -> Result<()>;

    /// Adds and removes labels on unit `number`.
    fn unit_labels_set(
        &self,
        repo: &Path,
        number: u64,
        add: &[String],
        remove: &[String],
    ) -> Result<()>;

    /// Every comment on unit `number`, oldest first.
    fn unit_comments_list(&self, repo: &Path, number: u64) -> Result<Vec<Comment>>;

    /// Adds a comment with `body` to unit `number`.
    fn unit_comment_add(&self, repo: &Path, number: u64, body: &str) -> Result<()>;

    /// Replaces the text of the comment `id` on a unit with `body`, where it stands.
    fn unit_comment_set(&self, repo: &Path, id: u64, body: &str) -> Result<()>;

    /// Adds the account `ns` acts as to the assignees of unit `number`. Those already there stay.
    fn unit_assignee_add(&self, repo: &Path, number: u64) -> Result<()>;

    /// Closes unit `number` as not planned.
    fn unit_close(&self, repo: &Path, number: u64) -> Result<()>;

    /// Files a new unit with `title`, `body` and `labels`, and returns its number. A call that
    /// fails may still have filed the unit, so it is not repeated.
    fn unit_create(&self, repo: &Path, title: &str, body: &str, labels: &[String]) -> Result<u64>;

    /// Every open unit of the repository at `repo`.
    fn unit_list(&self, repo: &Path) -> Result<Vec<Unit>>;

    /// Every unit of the repository at `repo` that was closed as not planned, as `unit_close` and a
    /// person who dismisses one do.
    fn unit_dismissed_list(&self, repo: &Path) -> Result<Vec<Unit>>;

    /// The units of the repository at `repo`, open and closed, that changed at `since`, in seconds
    /// since the epoch, or later: at least every one filed since. It is asked once and not again when
    /// that fails, for a report that is also read with no network.
    fn unit_filed_list(&self, repo: &Path, since: i64) -> Result<Vec<Filed>>;

    /// The numbers of the open units that block unit `number` by the forge's own relationship.
    fn unit_blockers_list(&self, repo: &Path, number: u64) -> Result<Vec<u64>>;

    /// Records that unit `number` is blocked by unit `blocker`. Recording one that is already
    /// there is not an error.
    fn unit_blocker_add(&self, repo: &Path, number: u64, blocker: u64) -> Result<()>;

    /// Makes unit `parent` the parent of unit `number`. Making it so when it already is, is not an
    /// error.
    fn unit_parent_set(&self, repo: &Path, number: u64, parent: u64) -> Result<()>;

    /// The newest change request opened from `branch` of the repository itself, if there is one: for a
    /// unit's branch, the unit's change request.
    fn change_request_get(&self, repo: &Path, branch: &str) -> Result<Option<ChangeRequest>> {
        let own = self.change_request_own_list(repo, branch)?;
        Ok(own.into_iter().next())
    }

    /// The change requests opened from `branch` of the repository itself, the newest first. One from a
    /// branch of that name in a fork, which anyone can open, is not among them.
    fn change_request_own_list(&self, repo: &Path, branch: &str) -> Result<Vec<ChangeRequest>>;

    /// The merged change request that brought `commit` into the base branch, or `None` when none
    /// did, also when the forge does not have the commit.
    fn change_request_by_commit(&self, repo: &Path, commit: &str) -> Result<Option<CameFrom>>;

    /// What `words`, one command of a shell script, does to a change request when it is the
    /// forge's own command-line tool closing or merging one; `None` when it is not.
    fn change_request_action_read(&self, words: &[String]) -> Option<ChangeRequestAction>;

    /// The merge `words`, one command of a shell script, asks for when it is one of the forge's own
    /// command-line tool; `None` when it is not.
    fn change_request_merge_read(&self, words: &[String]) -> Option<MergeAsked>;

    /// Whether `words`, one command of a shell script, is one of the forge's own command-line tool that
    /// is known to change nothing on the forge.
    fn command_only_reads(&self, words: &[String]) -> bool;

    /// The variable that has the forge's own command-line tool look in another repository.
    fn repository_variable(&self) -> &'static str;

    /// How each check on the change request at `place` stands at the time `now`, seen from `dir`.
    /// An error when the forge cannot say.
    fn change_request_checks_list(
        &self,
        dir: &Path,
        place: &ChangeRequestPlace,
        now: DateTime<Local>,
    ) -> Result<ChecksStand>;

    /// The names of the reported checks the forge requires of the change request at `place`.
    fn change_request_checks_required(
        &self,
        dir: &Path,
        place: &ChangeRequestPlace,
    ) -> Result<Vec<String>>;

    /// Whether `words`, a command [`Forge::change_request_action_read`] reads, run in `dir`, has one of
    /// the few forms that are read whole, so that it acts on the change request that was read and on no
    /// other. For a merge, that one is also in the repository of `dir`.
    fn change_request_action_sure(&self, dir: &Path, words: &[String]) -> bool;

    /// What of the forge's own command-line tool a session that writes unattended is kept from.
    fn guarded_get(&self) -> crate::containment::Guarded;

    /// The head branch and labels of the change request `name` stands for, as the forge's own
    /// command-line tool reads it run in `dir`: [`ChangeRequestName`] says how. An error when
    /// there is none or the forge cannot say.
    fn change_request_find(&self, dir: &Path, name: &ChangeRequestName) -> Result<HeadAndLabels>;

    /// The change request at `place`, seen from `dir`, as a judgement of its merge needs it. An
    /// error when there is none or the forge cannot say.
    fn change_request_see(
        &self,
        dir: &Path,
        place: &ChangeRequestPlace,
    ) -> Result<ChangeRequestSeen>;

    /// What the newest commit of the base branch of `seen` has at each of `files`, in their order.
    fn base_files_read(
        &self,
        dir: &Path,
        seen: &ChangeRequestSeen,
        files: &[&str],
    ) -> Result<Vec<Committed>>;

    /// Every path `seen` changes, for a file it renames the old one too. An error when the forge
    /// does not list them all.
    fn change_request_files_list(
        &self,
        dir: &Path,
        seen: &ChangeRequestSeen,
    ) -> Result<Vec<String>>;

    /// Opens a change request from `branch` for unit `unit`, linked to the unit so that merging
    /// it closes the unit on the forge. The change request carries `labels`.
    fn change_request_create(
        &self,
        repo: &Path,
        branch: &str,
        unit: u64,
        title: &str,
        body: &str,
        labels: &[String],
    ) -> Result<ChangeRequest>;

    /// Adds the account `ns` acts as to the assignees of change request `number`. Those already
    /// there stay.
    fn change_request_assignee_add(&self, repo: &Path, number: u64) -> Result<()>;

    /// Gives change request `number` the title `title`.
    fn change_request_title_set(&self, repo: &Path, number: u64, title: &str) -> Result<()>;

    /// Gives change request `number` the description `body`, in place of the one it has.
    fn change_request_body_set(&self, repo: &Path, number: u64, body: &str) -> Result<()>;

    /// The address that serves the file `path` of `commit` on the forge as it is, so an image in a
    /// description can show it. `path` is relative to the top of the commit's tree.
    fn file_url_get(&self, repo: &Path, commit: &str, path: &str) -> Result<String>;

    /// Adds `label` to change request `number`.
    fn change_request_label_add(&self, repo: &Path, number: u64, label: &str) -> Result<()>;

    /// Takes `label` off change request `number`.
    fn change_request_label_remove(&self, repo: &Path, number: u64, label: &str) -> Result<()>;

    /// How the checks on change request `number` stand.
    fn change_request_checks_get(&self, repo: &Path, number: u64) -> Result<Checks>;

    /// Runs again the failed checks on change request `number` that the forge can run again.
    fn change_request_checks_rerun(&self, repo: &Path, number: u64) -> Result<Rerun>;

    /// The output of the failed checks on change request `number` that the forge keeps it for,
    /// empty when it keeps none.
    fn change_request_checks_output(&self, repo: &Path, number: u64) -> Result<String>;

    /// Downloads the files of release `tag` of the repository `source` ("owner/name") whose names
    /// match one of `patterns` into `dir`.
    fn release_download(
        &self,
        source: &str,
        tag: &str,
        patterns: &[&str],
        dir: &Path,
    ) -> Result<()>;

    /// The accounts whose approval of a change request of `ns` can count in the repository at `repo`:
    /// the people who may write to it. No bot is one, and nor is the account `ns` acts as.
    fn approvers_list(&self, repo: &Path) -> Result<Vec<String>>;

    /// Who has approved change request `number` as it is at the commit `head`, by a review on the
    /// forge that still stands. One of an earlier commit does not count.
    fn change_request_approvals_get(
        &self,
        repo: &Path,
        number: u64,
        head: &str,
    ) -> Result<ApprovalsGiven>;

    /// Merges change request `number` into its base as one commit, only when its head is the
    /// commit `head`. A change request that has moved on since is refused.
    fn change_request_merge(&self, repo: &Path, number: u64, head: &str) -> Result<Merge>;
}

/// The open units the forge says block unit `number`. A forge that cannot say, because the call
/// fails or it has no such relationship, blocks nothing; the failure is noted on stderr.
pub fn blockers_get(forge: &dyn Forge, repo: &Path, number: u64) -> Vec<u64> {
    forge.unit_blockers_list(repo, number).unwrap_or_else(|e| {
        eprintln!("ns: cannot read what blocks unit {number}: {e:#}");
        Vec::new()
    })
}

/// The native unit types the forge says the repository has. A forge that cannot say, because the
/// call fails or the repository has no such types, has none.
pub fn unit_types_get(forge: &dyn Forge, repo: &Path) -> Vec<String> {
    forge.unit_types_list(repo).unwrap_or_default()
}

/// The unit `number` with its body followed by its spec and its plan, and by no other comment.
pub fn unit_recorded_get(forge: &dyn Forge, repo: &Path, number: u64) -> Result<Unit> {
    let mut unit = forge.unit_get(repo, number)?;
    unit.body = record::records_get(forge, repo, number)?.after(&unit.body);
    Ok(unit)
}

/// The comments on unit `number`, oldest first. A forge that cannot give them gives none; the
/// failure is noted on stderr.
pub fn unit_comments_get(forge: &dyn Forge, repo: &Path, number: u64) -> Vec<Comment> {
    forge.unit_comments_list(repo, number).unwrap_or_else(|e| {
        eprintln!("ns: cannot read the comments on unit {number}: {e:#}");
        Vec::new()
    })
}

/// Posts `text` as a comment on unit `number`, after [`DISCLOSURE`]. The only way `ns` comments
/// on a unit, except for its records (`record::record_set`), which open with it too, so [`Comment::by_ns`] can tell its comments from a person's.
pub fn unit_comment_post(forge: &dyn Forge, repo: &Path, number: u64, text: &str) -> Result<()> {
    forge.unit_comment_add(repo, number, &format!("{DISCLOSURE}\n\n{text}"))
}

/// The most characters of comment bodies a unit's sessions are shown. Older comments are left out
/// first. The spec and the plan are never left out and do not count.
pub const COMMENTS_LIMIT: usize = 20_000;

/// A unit's `body`, then its spec and its plan in full, then its other `comments` from the team, as
/// [`team_thread`] shows them.
pub fn described(body: &str, url: &str, comments: &[Comment]) -> String {
    let body = Records::of(comments).after(body);
    format!("{body}{}", team_thread(url, comments))
}

/// Those of `comments` that are from the team and hold no spec and no plan, as [`thread`] shows
/// them. Comments from outside the team are left out, as units from outside it are, and so is one with
/// which `ns` cleared an intent or a plan, which tells a session nothing.
pub fn team_thread(url: &str, comments: &[Comment]) -> String {
    let team: Vec<&Comment> = comments
        .iter()
        .filter(|c| c.from_team && !record::is_record(c) && !record_approval::is_clearance(c))
        .collect();
    thread(url, &team)
}

/// `comments` of the team, oldest first, under one heading and each with its author and date. A
/// comment `ns` posted itself is marked so. When their bodies come to more than [`COMMENTS_LIMIT`],
/// the oldest are left out and a line says how many, and where to read them. Empty when there are
/// none.
pub fn thread(url: &str, comments: &[&Comment]) -> String {
    if comments.is_empty() {
        return String::new();
    }
    let mut size = 0;
    let shown = comments
        .iter()
        .rev()
        .take_while(|c| {
            size += c.body.chars().count();
            size <= COMMENTS_LIMIT
        })
        .count();
    let mut text = "\n\n# Comments from the team\n".to_string();
    let cut = comments.len() - shown;
    if cut > 0 {
        text.push_str(&format!(
            "\n_Older comments left out: {cut}. Read them at {url}._\n"
        ));
    }
    for c in &comments[cut..] {
        let date = chrono::DateTime::from_timestamp(c.at, 0)
            .map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string())
            .unwrap_or_default();
        let by_ns = if c.by_ns() {
            ", posted by ns itself"
        } else {
            ""
        };
        text.push_str(&format!(
            "\n### {}, {date}{by_ns}\n\n{}\n",
            c.author,
            c.body.trim()
        ));
    }
    text
}

/// Every post `ns` makes on the forge starts with this line.
pub const DISCLOSURE: &str = "🤖 *Posted by nightshift, an AI agent.*";

/// A label on the forge: its name and its description, empty when it has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    pub description: String,
}

/// The error of a forge that this machine is not set up to call, with what to do about it.
#[derive(Debug)]
pub struct NotSetUp(pub String);

impl std::fmt::Display for NotSetUp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotSetUp {}

/// What asking the forge to require checks did.
#[derive(Debug, PartialEq, Eq)]
pub enum ChecksRequired {
    /// The branch had no rule about checks, so one was made, by this name.
    Created { rule: String },
    /// The checks were added to this rule, which the branch had.
    Added { rule: String },
    /// Nothing was changed, for this reason: a person adds the checks.
    ByHand { why: String },
}

#[derive(Debug, PartialEq, Eq)]
pub struct Unit {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub labels: Vec<String>,
    /// The title of the milestone the unit is in.
    pub milestone: Option<String>,
    /// The name of the forge's own type of the unit, where it has such types.
    pub native_type: Option<String>,
    /// Whether the unit's author is on the repository's team. Only the team's units are worked.
    pub from_team: bool,
    /// The unit's address on the forge.
    pub url: String,
    pub closed: bool,
}

/// What became of a unit since it was filed.
#[derive(Debug, PartialEq, Eq)]
pub struct Filed {
    /// When it was filed, in seconds since the epoch.
    pub at: i64,
    /// Whether its author is on the repository's team.
    pub from_team: bool,
    pub labels: Vec<String>,
    /// How it was closed. `None` while it is open.
    pub closed: Option<Closed>,
}

/// How a unit was closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    Done,
    /// As not planned, or as the duplicate of another.
    Dismissed,
}

/// A comment on a unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    /// What the forge knows it by.
    pub id: u64,
    /// The login of the account that posted it.
    pub author: String,
    /// When it was posted, in seconds since the epoch.
    pub at: i64,
    /// When its text last changed, in seconds since the epoch: `at` while nobody edited it.
    pub changed_at: i64,
    pub body: String,
    /// Whether its author is on the repository's team.
    pub from_team: bool,
}

impl Comment {
    /// Whether `ns` posted it: every comment `ns` posts opens with [`DISCLOSURE`].
    pub fn by_ns(&self) -> bool {
        self.body.starts_with(DISCLOSURE)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ChangeRequest {
    pub number: u64,
    pub url: String,
    pub title: String,
    /// Its description.
    pub body: String,
    pub state: ChangeState,
    /// The commit its head branch is at on the forge.
    pub head: String,
    /// When it merged, in seconds since the epoch. `None` while it has not, or when the forge
    /// gives no time.
    pub merged_at: Option<i64>,
    /// The commit of the base branch it merged as, the last of them when there are several. `None`
    /// while it has not merged, or when the forge names none.
    pub merged_as: Option<String>,
}

/// The change request a commit came from.
#[derive(Debug, PartialEq, Eq)]
pub struct CameFrom {
    /// Its head branch, or `None` when that is in a fork.
    pub branch: Option<String>,
    /// Its description.
    pub body: String,
}

/// A change request named as a person names it to the forge's own command-line tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeRequestName {
    /// Its number, its address or its head branch, as the tool takes them.
    Given(String),
    /// None: the tool takes the one of the branch it runs on.
    CurrentBranch,
}

/// What a command does to a change request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeRequestVerb {
    Close,
    Merge,
}

/// A command that closes or merges a change request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRequestAction {
    pub verb: ChangeRequestVerb,
    pub name: ChangeRequestName,
}

/// A change request, and the repository it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRequestPlace {
    pub name: ChangeRequestName,
    /// `None` for the repository of the directory it is looked up from.
    pub repository: Option<String>,
}

impl ChangeRequestPlace {
    /// Whether it is the same one from every directory.
    pub fn anywhere(&self) -> bool {
        match &self.name {
            ChangeRequestName::Given(name) => self.repository.is_some() || name.contains("://"),
            ChangeRequestName::CurrentBranch => false,
        }
    }
}

/// A merge a session asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeAsked {
    pub target: MergeTarget,
    pub when: MergeWhen,
    /// The commit the forge merges, and no other.
    pub commit: Option<String>,
    pub read: MergeRead,
}

/// How much of what was asked is understood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeRead {
    Whole,
    /// Something in it may change what is merged, or how.
    InPart,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeTarget {
    Known(ChangeRequestPlace),
    /// What was asked does not say for certain which one.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeWhen {
    Now,
    /// By the forge itself, once what it requires is met.
    RequirementsMet,
}

/// How the checks on a change request stand, each by itself.
#[derive(Debug, PartialEq, Eq)]
pub enum ChecksStand {
    /// None is reported and none is to be expected.
    None,
    /// None is reported yet, on a change request that changed a moment ago in a repository that has
    /// checks.
    Awaited,
    /// Those that neither passed nor were skipped, by name, and the workflows that no check stands
    /// for: one that still runs among the unfinished, and one that ended without success among the
    /// failed.
    Listed {
        unfinished: Vec<String>,
        failed: Vec<String>,
        /// The workflows that run only once a person approves it.
        unapproved: Vec<String>,
    },
}

/// The head branch of a change request and the names of its labels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadAndLabels {
    pub branch: String,
    /// Whether the forge says that the branch is in the repository itself. In a fork, the branch can
    /// have the name of a unit's and is not the unit's.
    pub own: bool,
    pub labels: Vec<String>,
}

/// A change request, as a judgement of its merge needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRequestSeen {
    pub url: String,
    /// The name of its repository, as [`Forge::repository_name_get`] gives it.
    pub repository: String,
    pub head: HeadAndLabels,
    /// The commit its head branch is at.
    pub commit: String,
    pub base: String,
    pub files: u64,
}

/// What asking the forge to run failed checks again did.
#[derive(Debug, PartialEq, Eq)]
pub enum Rerun {
    /// The forge runs at least one failed check again.
    Started,
    /// No failed check is one the forge can run again, so none runs.
    Nothing,
}

/// The approvals of a change request that count.
#[derive(Debug, PartialEq, Eq)]
pub struct ApprovalsGiven {
    /// Each person who gave one: one of `approvers_list` who neither opened the change request nor
    /// wrote a commit of it.
    pub by: Vec<String>,
    /// How many people could give one.
    pub able: usize,
}

/// What the forge did when asked to merge a change request. Any other refusal is an error.
#[derive(Debug)]
pub enum Merge {
    Merged,
    /// It conflicts with its base branch, so the forge did not merge it: its own words.
    Conflicting(anyhow::Error),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Checks {
    /// Some check has not finished.
    Pending,
    /// No check is reported: none has started yet, or the repository has none.
    NoneReported,
    /// Every check finished and none failed: the names of those that passed.
    Passed(Vec<String>),
    /// The names of the checks that failed, when one of them failed for the code: a step of it
    /// failed.
    Failed(Vec<String>),
    /// The names of the checks that failed, when every one failed for CI itself: it was
    /// cancelled, it timed out, or it never started.
    Infra(Vec<String>),
}

#[derive(Debug, PartialEq, Eq)]
pub enum ChangeState {
    Open,
    Merged,
    Closed,
}

/// The forge `ns` uses. The only place one is chosen.
pub fn get() -> Box<dyn Forge> {
    Box::new(github::GitHub::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(author: &str, at: i64, body: &str, from_team: bool) -> Comment {
        Comment {
            id: 0,
            author: author.into(),
            at,
            changed_at: at,
            body: body.into(),
            from_team,
        }
    }

    #[test]
    fn the_teams_comments_follow_the_body_oldest_first_with_author_and_date() {
        let comments = [
            comment("ann", 1_793_872_800, "Both runs passed.", true),
            comment("zed", 1_793_900_000, "me too", false),
            comment(
                "ns-bot",
                1_793_957_400,
                &format!("{DISCLOSURE}\n\nStuck."),
                true,
            ),
            comment("bob", 1_794_000_000, "Use the second run.", true),
        ];
        assert_eq!(
            described("Make the thing.", "https://f/7", &comments),
            "Make the thing.\n\n\
             # Comments from the team\n\n\
             ### ann, 2026-11-05 10:00 UTC\n\nBoth runs passed.\n\n\
             ### ns-bot, 2026-11-06 09:30 UTC, posted by ns itself\n\n\
             🤖 *Posted by nightshift, an AI agent.*\n\nStuck.\n\n\
             ### bob, 2026-11-06 21:20 UTC\n\nUse the second run.\n"
        );
    }

    #[test]
    fn a_comment_is_by_ns_when_it_starts_with_the_disclosure() {
        let ns = comment("ann", 0, &format!("{DISCLOSURE}\n\nStuck."), true);
        let person = comment("ann", 0, &format!("Quoting ns:\n{DISCLOSURE}"), true);
        assert_eq!((ns.by_ns(), person.by_ns()), (true, false));
    }

    #[test]
    fn a_unit_without_team_comments_is_its_body() {
        let comments = [comment("zed", 1_793_900_000, "me too", false)];
        assert_eq!(
            described("Make the thing.", "u", &comments),
            "Make the thing."
        );
    }

    #[test]
    fn a_long_thread_loses_its_oldest_comments_first_and_says_so() {
        let long = "x".repeat(COMMENTS_LIMIT / 2);
        let comments = [
            comment("ann", 1_793_872_800, "first", true),
            comment("ann", 1_793_872_801, "second", true),
            comment("bob", 1_793_872_802, &long, true),
            comment("bob", 1_793_872_803, &long, true),
        ];
        let text = described("b", "https://f/7", &comments);
        assert!(
            text.starts_with(
                "b\n\n# Comments from the team\n\n\
                 _Older comments left out: 2. Read them at https://f/7._\n\n\
                 ### bob, 2026-11-05 10:00 UTC\n\nxxx"
            ),
            "{text}"
        );
        assert!(
            !text.contains("first") && !text.contains("second"),
            "{text}"
        );
        assert_eq!(text.matches("### bob").count(), 2, "{text}");
    }

    #[test]
    fn the_spec_and_the_plan_are_whole_and_once_however_long_the_thread_is() {
        let spec = format!("<!-- ns:spec -->\nThe goal. {}", "s".repeat(COMMENTS_LIMIT));
        let comments = [
            comment(
                "ann",
                1_793_872_800,
                "<!-- ns:spec -->\nAn older goal.",
                true,
            ),
            comment("ann", 1_793_872_801, &spec, true),
            comment("ann", 1_793_872_802, "<!-- ns:plan -->\nThe order.", true),
            comment("zed", 1_793_872_803, "<!-- ns:plan -->\nOutsider.", false),
            comment("ann", 1_793_872_804, "first", true),
            comment("bob", 1_793_872_805, &"x".repeat(COMMENTS_LIMIT), true),
        ];
        let text = described("b", "https://f/7", &comments);
        let once = |part: &str| assert_eq!(text.matches(part).count(), 1, "{part}");
        once(&spec["<!-- ns:spec -->\n".len()..]);
        once("The order.");
        once("_Older comments left out: 1. Read them at https://f/7._");
        for gone in ["An older goal.", "Outsider.", "first", "ns:spec"] {
            assert!(!text.contains(gone), "{gone}");
        }
        assert!(text.find("The goal.") < text.find("The order."));
        assert!(text.find("The order.") < text.find("# Comments from the team"));
    }

    struct Blockers(Result<Vec<u64>, &'static str>);

    struct Types(Result<Vec<String>, &'static str>);

    impl Forge for Types {
        fn repository_is_private(&self, _: &Path) -> Result<bool> {
            unreachable!()
        }
        fn guarded_get(&self) -> crate::containment::Guarded {
            unreachable!()
        }
        fn milestones_list(&self, _: &Path) -> Result<Vec<String>> {
            unreachable!()
        }
        fn change_request_merge_read(&self, _: &[String]) -> Option<crate::forge::MergeAsked> {
            unreachable!()
        }
        fn command_only_reads(&self, _: &[String]) -> bool {
            unreachable!()
        }
        fn repository_variable(&self) -> &'static str {
            unreachable!()
        }
        fn change_request_checks_list(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestPlace,
            _: chrono::DateTime<chrono::Local>,
        ) -> Result<crate::forge::ChecksStand> {
            unreachable!()
        }
        fn change_request_checks_required(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestPlace,
        ) -> Result<Vec<String>> {
            unreachable!()
        }
        fn change_request_action_sure(&self, _: &Path, _: &[String]) -> bool {
            unreachable!()
        }
        fn change_request_action_read(
            &self,
            _: &[String],
        ) -> Option<crate::forge::ChangeRequestAction> {
            unreachable!()
        }
        fn change_request_see(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestPlace,
        ) -> Result<crate::forge::ChangeRequestSeen> {
            unreachable!()
        }
        fn base_files_read(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestSeen,
            _: &[&str],
        ) -> Result<Vec<crate::vcs::Committed>> {
            unreachable!()
        }
        fn change_request_files_list(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestSeen,
        ) -> Result<Vec<String>> {
            unreachable!()
        }
        fn change_request_find(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestName,
        ) -> Result<crate::forge::HeadAndLabels> {
            unreachable!()
        }
        fn unit_types_list(&self, _: &Path) -> Result<Vec<String>> {
            self.0.clone().map_err(|e| anyhow::anyhow!(e))
        }
        fn unit_type_set(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn unit_blockers_list(&self, _: &Path, _: u64) -> Result<Vec<u64>> {
            unreachable!()
        }
        fn unit_blocker_add(&self, _: &Path, _: u64, _: u64) -> Result<()> {
            unreachable!()
        }
        fn unit_parent_set(&self, _: &Path, _: u64, _: u64) -> Result<()> {
            unreachable!()
        }
        fn login_get(&self, _: &Path) -> Result<String> {
            unreachable!()
        }
        fn remote_served(&self, _: &str) -> bool {
            unreachable!()
        }
        fn merge_queue_exists(&self, _: &Path, _: &str) -> Result<bool> {
            unreachable!()
        }
        fn repository_name_get(&self, _: &Path) -> Result<String> {
            unreachable!()
        }
        fn origin_problem(&self, _: &Path, _: Option<&str>) -> Option<String> {
            unreachable!()
        }
        fn default_branch_get(&self, _: &Path) -> Result<String> {
            unreachable!()
        }
        fn branch_checks_missing(&self, _: &Path, _: &str, _: &[&str]) -> Result<Vec<String>> {
            unreachable!()
        }
        fn branch_checks_require(&self, _: &Path, _: &str, _: &[&str]) -> Result<ChecksRequired> {
            unreachable!()
        }
        fn unit_get(&self, _: &Path, _: u64) -> Result<Unit> {
            unreachable!()
        }
        fn labels_list(&self, _: &Path) -> Result<Vec<Label>> {
            unreachable!()
        }
        fn label_create(&self, _: &Path, _: &str, _: &str) -> Result<()> {
            unreachable!()
        }
        fn label_rename(&self, _: &Path, _: &str, _: &str) -> Result<()> {
            unreachable!()
        }
        fn label_describe(&self, _: &Path, _: &str, _: &str) -> Result<()> {
            unreachable!()
        }
        fn unit_labels_set(&self, _: &Path, _: u64, _: &[String], _: &[String]) -> Result<()> {
            unreachable!()
        }
        fn unit_comments_list(&self, _: &Path, _: u64) -> Result<Vec<Comment>> {
            unreachable!()
        }
        fn unit_comment_add(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn unit_comment_set(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn unit_assignee_add(&self, _: &Path, _: u64) -> Result<()> {
            unreachable!()
        }
        fn unit_close(&self, _: &Path, _: u64) -> Result<()> {
            unreachable!()
        }
        fn unit_filed_list(&self, _: &Path, _: i64) -> Result<Vec<crate::forge::Filed>> {
            unreachable!()
        }
        fn unit_dismissed_list(&self, _: &Path) -> Result<Vec<Unit>> {
            unreachable!()
        }
        fn unit_list(&self, _: &Path) -> Result<Vec<Unit>> {
            unreachable!()
        }
        fn unit_create(&self, _: &Path, _: &str, _: &str, _: &[String]) -> Result<u64> {
            unreachable!()
        }
        fn change_request_own_list(&self, _: &Path, _: &str) -> Result<Vec<ChangeRequest>> {
            unreachable!()
        }
        fn change_request_by_commit(
            &self,
            _: &Path,
            _: &str,
        ) -> Result<Option<crate::forge::CameFrom>> {
            unreachable!()
        }
        fn change_request_create(
            &self,
            _: &Path,
            _: &str,
            _: u64,
            _: &str,
            _: &str,
            _: &[String],
        ) -> Result<ChangeRequest> {
            unreachable!()
        }
        fn change_request_assignee_add(&self, _: &Path, _: u64) -> Result<()> {
            unreachable!()
        }
        fn change_request_title_set(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn change_request_body_set(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn file_url_get(&self, _: &Path, _: &str, _: &str) -> Result<String> {
            unreachable!()
        }
        fn change_request_label_add(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn change_request_label_remove(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn change_request_checks_get(&self, _: &Path, _: u64) -> Result<Checks> {
            unreachable!()
        }
        fn change_request_checks_rerun(&self, _: &Path, _: u64) -> Result<Rerun> {
            unreachable!()
        }
        fn change_request_checks_output(&self, _: &Path, _: u64) -> Result<String> {
            unreachable!()
        }
        fn release_download(&self, _: &str, _: &str, _: &[&str], _: &Path) -> Result<()> {
            unreachable!()
        }
        fn approvers_list(&self, _: &Path) -> Result<Vec<String>> {
            unreachable!()
        }
        fn change_request_approvals_get(
            &self,
            _: &Path,
            _: u64,
            _: &str,
        ) -> Result<ApprovalsGiven> {
            unreachable!()
        }
        fn change_request_merge(&self, _: &Path, _: u64, _: &str) -> Result<Merge> {
            unreachable!()
        }
    }

    impl Forge for Blockers {
        fn repository_is_private(&self, _: &Path) -> Result<bool> {
            unreachable!()
        }
        fn guarded_get(&self) -> crate::containment::Guarded {
            unreachable!()
        }
        fn milestones_list(&self, _: &Path) -> Result<Vec<String>> {
            unreachable!()
        }
        fn change_request_merge_read(&self, _: &[String]) -> Option<crate::forge::MergeAsked> {
            unreachable!()
        }
        fn command_only_reads(&self, _: &[String]) -> bool {
            unreachable!()
        }
        fn repository_variable(&self) -> &'static str {
            unreachable!()
        }
        fn change_request_checks_list(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestPlace,
            _: chrono::DateTime<chrono::Local>,
        ) -> Result<crate::forge::ChecksStand> {
            unreachable!()
        }
        fn change_request_checks_required(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestPlace,
        ) -> Result<Vec<String>> {
            unreachable!()
        }
        fn change_request_action_sure(&self, _: &Path, _: &[String]) -> bool {
            unreachable!()
        }
        fn change_request_action_read(
            &self,
            _: &[String],
        ) -> Option<crate::forge::ChangeRequestAction> {
            unreachable!()
        }
        fn change_request_see(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestPlace,
        ) -> Result<crate::forge::ChangeRequestSeen> {
            unreachable!()
        }
        fn base_files_read(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestSeen,
            _: &[&str],
        ) -> Result<Vec<crate::vcs::Committed>> {
            unreachable!()
        }
        fn change_request_files_list(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestSeen,
        ) -> Result<Vec<String>> {
            unreachable!()
        }
        fn change_request_find(
            &self,
            _: &Path,
            _: &crate::forge::ChangeRequestName,
        ) -> Result<crate::forge::HeadAndLabels> {
            unreachable!()
        }
        fn unit_types_list(&self, _: &Path) -> Result<Vec<String>> {
            unreachable!()
        }
        fn unit_type_set(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn unit_blockers_list(&self, _: &Path, _: u64) -> Result<Vec<u64>> {
            self.0.clone().map_err(|e| anyhow::anyhow!(e))
        }
        fn login_get(&self, _: &Path) -> Result<String> {
            unreachable!()
        }
        fn remote_served(&self, _: &str) -> bool {
            unreachable!()
        }
        fn merge_queue_exists(&self, _: &Path, _: &str) -> Result<bool> {
            unreachable!()
        }
        fn repository_name_get(&self, _: &Path) -> Result<String> {
            unreachable!()
        }
        fn origin_problem(&self, _: &Path, _: Option<&str>) -> Option<String> {
            unreachable!()
        }
        fn default_branch_get(&self, _: &Path) -> Result<String> {
            unreachable!()
        }
        fn branch_checks_missing(&self, _: &Path, _: &str, _: &[&str]) -> Result<Vec<String>> {
            unreachable!()
        }
        fn branch_checks_require(&self, _: &Path, _: &str, _: &[&str]) -> Result<ChecksRequired> {
            unreachable!()
        }
        fn unit_blocker_add(&self, _: &Path, _: u64, _: u64) -> Result<()> {
            unreachable!()
        }
        fn unit_parent_set(&self, _: &Path, _: u64, _: u64) -> Result<()> {
            unreachable!()
        }
        fn unit_get(&self, _: &Path, _: u64) -> Result<Unit> {
            unreachable!()
        }
        fn labels_list(&self, _: &Path) -> Result<Vec<Label>> {
            unreachable!()
        }
        fn label_create(&self, _: &Path, _: &str, _: &str) -> Result<()> {
            unreachable!()
        }
        fn label_rename(&self, _: &Path, _: &str, _: &str) -> Result<()> {
            unreachable!()
        }
        fn label_describe(&self, _: &Path, _: &str, _: &str) -> Result<()> {
            unreachable!()
        }
        fn unit_labels_set(&self, _: &Path, _: u64, _: &[String], _: &[String]) -> Result<()> {
            unreachable!()
        }
        fn unit_comments_list(&self, _: &Path, _: u64) -> Result<Vec<Comment>> {
            unreachable!()
        }
        fn unit_comment_add(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn unit_comment_set(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn unit_assignee_add(&self, _: &Path, _: u64) -> Result<()> {
            unreachable!()
        }
        fn unit_close(&self, _: &Path, _: u64) -> Result<()> {
            unreachable!()
        }
        fn unit_filed_list(&self, _: &Path, _: i64) -> Result<Vec<crate::forge::Filed>> {
            unreachable!()
        }
        fn unit_dismissed_list(&self, _: &Path) -> Result<Vec<Unit>> {
            unreachable!()
        }
        fn unit_list(&self, _: &Path) -> Result<Vec<Unit>> {
            unreachable!()
        }
        fn unit_create(&self, _: &Path, _: &str, _: &str, _: &[String]) -> Result<u64> {
            unreachable!()
        }
        fn change_request_own_list(&self, _: &Path, _: &str) -> Result<Vec<ChangeRequest>> {
            unreachable!()
        }
        fn change_request_by_commit(
            &self,
            _: &Path,
            _: &str,
        ) -> Result<Option<crate::forge::CameFrom>> {
            unreachable!()
        }
        fn change_request_create(
            &self,
            _: &Path,
            _: &str,
            _: u64,
            _: &str,
            _: &str,
            _: &[String],
        ) -> Result<ChangeRequest> {
            unreachable!()
        }
        fn change_request_assignee_add(&self, _: &Path, _: u64) -> Result<()> {
            unreachable!()
        }
        fn change_request_title_set(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn change_request_body_set(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn file_url_get(&self, _: &Path, _: &str, _: &str) -> Result<String> {
            unreachable!()
        }
        fn change_request_label_add(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn change_request_label_remove(&self, _: &Path, _: u64, _: &str) -> Result<()> {
            unreachable!()
        }
        fn change_request_checks_get(&self, _: &Path, _: u64) -> Result<Checks> {
            unreachable!()
        }
        fn change_request_checks_rerun(&self, _: &Path, _: u64) -> Result<Rerun> {
            unreachable!()
        }
        fn change_request_checks_output(&self, _: &Path, _: u64) -> Result<String> {
            unreachable!()
        }
        fn release_download(&self, _: &str, _: &str, _: &[&str], _: &Path) -> Result<()> {
            unreachable!()
        }
        fn approvers_list(&self, _: &Path) -> Result<Vec<String>> {
            unreachable!()
        }
        fn change_request_approvals_get(
            &self,
            _: &Path,
            _: u64,
            _: &str,
        ) -> Result<ApprovalsGiven> {
            unreachable!()
        }
        fn change_request_merge(&self, _: &Path, _: u64, _: &str) -> Result<Merge> {
            unreachable!()
        }
    }

    #[test]
    fn the_forges_blockers_are_returned() {
        let forge = Blockers(Ok(vec![3, 5]));
        assert_eq!(blockers_get(&forge, Path::new("."), 1), [3, 5]);
    }

    #[test]
    fn a_forge_that_cannot_say_blocks_nothing() {
        let forge = Blockers(Err("404"));
        assert_eq!(blockers_get(&forge, Path::new("."), 1), Vec::<u64>::new());
    }

    #[test]
    fn the_native_types_the_forge_names_are_returned() {
        let forge = Types(Ok(vec!["Bug".into(), "Task".into()]));
        assert_eq!(unit_types_get(&forge, Path::new(".")), ["Bug", "Task"]);
    }

    #[test]
    fn a_failed_lookup_of_native_types_means_none() {
        let forge = Types(Err("404"));
        assert_eq!(unit_types_get(&forge, Path::new(".")), Vec::<String>::new());
    }
}
