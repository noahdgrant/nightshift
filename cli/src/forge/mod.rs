pub mod change_request_template;
pub mod codeowners;
mod github;
pub mod issue_forms;
pub mod workflow;

use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::{DateTime, Local};

use crate::marker::POSTED;
use crate::record::{self, Records};
use crate::record_approval;
use crate::vcs::Committed;

pub type EpochSeconds = i64;

struct Address {
    by_ssh: bool,
    host: String,
    path: String,
}

impl Address {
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
    /// Fails when the forge knows `ns` by another login than the config names.
    fn login_get(&self, repo: &Path) -> Result<String>;

    fn remote_served(&self, address: &str) -> bool;

    /// With its host and owner. With several remotes, as in a fork, it may not be the one a person
    /// has in mind.
    fn repository_name_get(&self, repo: &Path) -> Result<String>;

    fn repository_is_private(&self, repo: &Path) -> Result<bool>;

    /// Why the repository that a call for `repo` would change is not surely the one at `origin`,
    /// the address it was cloned from; `None` when it is.
    fn origin_problem(&self, repo: &Path, origin: Option<&str>) -> Option<String>;

    fn default_branch_get(&self, repo: &Path) -> Result<String>;

    fn merge_queue_exists(&self, repo: &Path, branch: &str) -> Result<bool>;

    /// Those of `wanted` that the forge does not require of a change request.
    fn branch_checks_missing(
        &self,
        repo: &Path,
        branch: &str,
        wanted: &[&str],
    ) -> Result<Vec<String>>;

    /// Keeps every other setting of a rule the branch has, and leaves one that cannot be read whole
    /// as it is.
    fn branch_checks_require(
        &self,
        repo: &Path,
        branch: &str,
        checks: &[&str],
    ) -> Result<ChecksRequired>;

    fn unit_get(&self, repo: &Path, number: u64) -> Result<Unit>;

    fn labels_list(&self, repo: &Path) -> Result<Vec<Label>>;

    fn milestones_list(&self, repo: &Path) -> Result<Vec<String>>;

    fn label_create(&self, repo: &Path, name: &str, description: &str) -> Result<()>;

    fn label_rename(&self, repo: &Path, from: &str, to: &str) -> Result<()>;

    fn label_describe(&self, repo: &Path, name: &str, description: &str) -> Result<()>;

    /// Empty when the repository can have none.
    fn unit_types_list(&self, repo: &Path) -> Result<Vec<String>>;

    fn unit_type_set(&self, repo: &Path, number: u64, name: &str) -> Result<()>;

    fn unit_labels_set(
        &self,
        repo: &Path,
        number: u64,
        add: &[String],
        remove: &[String],
    ) -> Result<()>;

    /// Oldest first.
    fn unit_comments_list(&self, repo: &Path, number: u64) -> Result<Vec<Comment>>;

    fn unit_comment_add(&self, repo: &Path, number: u64, body: &str) -> Result<()>;

    fn unit_comment_set(&self, repo: &Path, id: u64, body: &str) -> Result<()>;

    /// Assigns the account `ns` acts as.
    fn unit_assignee_add(&self, repo: &Path, number: u64) -> Result<()>;

    /// As not planned.
    fn unit_close(&self, repo: &Path, number: u64) -> Result<()>;

    /// A call that fails may still have filed the unit, so it is not repeated.
    fn unit_create(&self, repo: &Path, title: &str, body: &str, labels: &[String]) -> Result<u64>;

    /// The open ones.
    fn unit_list(&self, repo: &Path) -> Result<Vec<Unit>>;

    fn unit_dismissed_list(&self, repo: &Path) -> Result<Vec<Unit>>;

    /// The units, open and closed, that changed at `since` or later: at least every one filed
    /// since. Asked for once and not again when that fails, for a report that is also read with no
    /// network.
    fn unit_filed_list(&self, repo: &Path, since: EpochSeconds) -> Result<Vec<Filed>>;

    /// The open ones. The error is `Unreadable` when any of them, open or not, lacks a field.
    fn unit_blockers_list(&self, repo: &Path, number: u64) -> Result<Vec<u64>>;

    /// Adding one that is already there is not an error.
    fn unit_blocker_add(&self, repo: &Path, number: u64, blocker: u64) -> Result<()>;

    /// Setting the parent the unit already has is not an error.
    fn unit_parent_set(&self, repo: &Path, number: u64, parent: u64) -> Result<()>;

    fn change_request_get(&self, repo: &Path, branch: &str) -> Result<Option<ChangeRequest>> {
        let own = self.change_request_own_list(repo, branch)?;
        Ok(own.into_iter().next())
    }

    /// The newest first. One from a branch of that name in a fork, which anyone can open, is not
    /// among them.
    fn change_request_own_list(&self, repo: &Path, branch: &str) -> Result<Vec<ChangeRequest>>;

    /// `None` when none did, also when the forge does not have the commit.
    fn change_request_by_commit(&self, repo: &Path, commit: &str) -> Result<Option<CameFrom>>;

    /// `words` is one command of a shell script; `None` when it is not the forge's own command-line
    /// tool closing or merging a change request.
    fn change_request_action_read(&self, words: &[String]) -> Option<ChangeRequestAction>;

    fn change_request_merge_read(&self, words: &[String]) -> Option<MergeAsked>;

    /// What the command `words` posts for people to read: a comment, a review or a description.
    fn post_read(&self, words: &[String]) -> Option<Posted>;

    /// False also when it is not known.
    fn command_only_reads(&self, words: &[String]) -> bool;

    /// The variable that has the forge's own command-line tool look in another repository.
    fn repository_variable(&self) -> &'static str;

    fn change_request_checks_list(
        &self,
        dir: &Path,
        place: &ChangeRequestPlace,
        now: DateTime<Local>,
    ) -> Result<ChecksStand>;

    /// Of the checks that are reported.
    fn change_request_checks_required(
        &self,
        dir: &Path,
        place: &ChangeRequestPlace,
    ) -> Result<Vec<String>>;

    /// Whether `words`, a command [`Forge::change_request_action_read`] reads, run in `dir`, has
    /// one of the few forms that are read whole, so that it acts on the change request that was
    /// read and on no other. For a merge, that one is also in the repository of `dir`.
    fn change_request_action_sure(&self, dir: &Path, words: &[String]) -> bool;

    /// Whether `words` merges one change request in one of the forms that are read whole, and itself
    /// names `repository`, as [`Forge::repository_name_get`] gives it.
    fn change_request_merge_names(&self, words: &[String], repository: &str) -> bool;

    fn guarded_get(&self) -> crate::containment::Guarded;

    fn change_request_find(&self, dir: &Path, name: &ChangeRequestName) -> Result<HeadAndLabels>;

    fn change_request_see(
        &self,
        dir: &Path,
        place: &ChangeRequestPlace,
    ) -> Result<ChangeRequestSeen>;

    /// At the newest commit of the base branch, in the order of `files`.
    fn base_files_read(
        &self,
        dir: &Path,
        seen: &ChangeRequestSeen,
        files: &[&str],
    ) -> Result<Vec<Committed>>;

    /// For a renamed file its old path too. An error when the forge does not list them all.
    fn change_request_files_list(
        &self,
        dir: &Path,
        seen: &ChangeRequestSeen,
    ) -> Result<Vec<String>>;

    /// Linked to `unit`, so that merging it closes the unit on the forge.
    fn change_request_create(
        &self,
        repo: &Path,
        branches: &Branches,
        unit: u64,
        title: &str,
        body: &str,
        labels: &[String],
    ) -> Result<ChangeRequest>;

    fn change_request_assignee_add(&self, repo: &Path, number: u64) -> Result<()>;

    fn change_request_title_set(&self, repo: &Path, number: u64, title: &str) -> Result<()>;

    fn change_request_body_set(&self, repo: &Path, number: u64, body: &str) -> Result<()>;

    /// An address that an image in a description can show.
    fn file_url_get(&self, repo: &Path, commit: &str, path: &str) -> Result<String>;

    fn change_request_label_add(&self, repo: &Path, number: u64, label: &str) -> Result<()>;

    fn change_request_label_remove(&self, repo: &Path, number: u64, label: &str) -> Result<()>;

    fn change_request_checks_get(&self, repo: &Path, number: u64) -> Result<Checks>;

    fn change_request_checks_rerun(&self, repo: &Path, number: u64) -> Result<Rerun>;

    /// Of the failed checks, and only what the forge keeps.
    fn change_request_checks_output(&self, repo: &Path, number: u64) -> Result<String>;

    /// `source` is `owner/name`.
    fn release_download(
        &self,
        source: &str,
        tag: &str,
        patterns: &[&str],
        dir: &Path,
    ) -> Result<()>;

    /// The people who may write to the repository: no bot, and not the account `ns` acts as.
    fn approvers_list(&self, repo: &Path) -> Result<Vec<String>>;

    /// Those of the commit `head` that still stand. One of an earlier commit does not count.
    fn change_request_approvals_get(
        &self,
        repo: &Path,
        number: u64,
        head: &str,
    ) -> Result<ApprovalsGiven>;

    /// As one commit, and only while its head is the commit `head`.
    fn change_request_merge(&self, repo: &Path, number: u64, head: &str) -> Result<Merge>;
}

/// An error is a reason not to start the unit: the forge named what blocks it, and an open blocker
/// may be among what cannot be read. A forge that does not answer blocks nothing.
pub fn blockers_get(forge: &dyn Forge, repo: &Path, number: u64) -> Result<Vec<u64>> {
    forge.unit_blockers_list(repo, number).or_else(|e| {
        let unreadable = e.downcast_ref::<Unreadable>().is_some();
        let e = e.context(format!("cannot read what blocks unit {number}"));
        if unreadable {
            return Err(e);
        }
        eprintln!("ns: {e:#}");
        Ok(Vec::new())
    })
}

pub fn unit_types_get(forge: &dyn Forge, repo: &Path) -> Vec<String> {
    forge.unit_types_list(repo).unwrap_or_else(|e| {
        eprintln!("ns: cannot read the native types of units: {e:#}");
        Vec::new()
    })
}

pub fn unit_recorded_get(forge: &dyn Forge, repo: &Path, number: u64) -> Result<Unit> {
    let mut unit = forge.unit_get(repo, number)?;
    unit.body = record::records_get(forge, repo, number)?.after(&unit.body);
    Ok(unit)
}

pub fn unit_comments_get(forge: &dyn Forge, repo: &Path, number: u64) -> Vec<Comment> {
    forge.unit_comments_list(repo, number).unwrap_or_else(|e| {
        eprintln!("ns: cannot read the comments on unit {number}: {e:#}");
        Vec::new()
    })
}

pub fn unit_comment_post(forge: &dyn Forge, repo: &Path, number: u64, text: &str) -> Result<()> {
    forge.unit_comment_add(repo, number, &format!("{DISCLOSURE} {POSTED}\n\n{text}"))
}

pub const COMMENTS_LIMIT: usize = 20_000;

pub fn described(body: &str, url: &str, comments: &[Comment]) -> String {
    let body = Records::of(comments).after(body);
    format!("{body}{}", team_thread(url, comments))
}

pub fn team_thread(url: &str, comments: &[Comment]) -> String {
    let team: Vec<&Comment> = comments
        .iter()
        .filter(|c| c.from_team && !record::is_record(c) && !record_approval::is_clearance(c))
        .collect();
    thread(url, &team)
}

pub fn thread(url: &str, comments: &[&Comment]) -> String {
    if comments.is_empty() {
        return String::new();
    }
    let mut size = 0_usize;
    let shown = comments
        .iter()
        .rev()
        .take_while(|c| {
            size = size.saturating_add(c.body.chars().count());
            size <= COMMENTS_LIMIT
        })
        .count();
    let mut text = "\n\n# Comments from the team\n".to_string();
    let cut = comments.len().saturating_sub(shown);
    if cut > 0 {
        text.push_str(&format!(
            "\n_Older comments left out: {cut}. Read them at {url}._\n"
        ));
    }
    for c in comments.iter().skip(cut) {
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

/// Every post that `ns` or a session makes on the forge starts with this line.
pub const DISCLOSURE: &str = "🤖 *Posted by nightshift, an AI agent.*";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Posted {
    Text(String),
    File(PathBuf),
    /// It holds what a call of the forge's API is given.
    JsonFile(PathBuf),
    /// Known only once the command runs.
    Unseen,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    pub description: String,
}

#[derive(Debug)]
pub struct NotSetUp(pub String);

impl std::fmt::Display for NotSetUp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotSetUp {}

/// The forge answered, and something in its answer lacks a field `ns` needs. Asking again gives the
/// same answer.
#[derive(Debug)]
pub struct Unreadable(pub &'static str);

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Unreadable {}

#[derive(Debug, PartialEq, Eq)]
pub enum ChecksRequired {
    Created { rule: String },
    Added { rule: String },
    ByHand { why: String },
}

#[derive(Debug, PartialEq, Eq)]
pub struct Unit {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub labels: Vec<String>,
    pub milestone: Option<String>,
    pub native_type: Option<String>,
    pub from_team: bool,
    pub url: String,
    pub closed: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Filed {
    pub at: EpochSeconds,
    pub from_team: bool,
    pub labels: Vec<String>,
    pub closed: Option<Closed>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    Done,
    /// As not planned, or as the duplicate of another.
    Dismissed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub id: u64,
    pub author: String,
    pub at: EpochSeconds,
    /// `at` while nobody edited it.
    pub changed_at: EpochSeconds,
    pub body: String,
    pub from_team: bool,
}

impl Comment {
    pub fn by_ns(&self) -> bool {
        self.body
            .strip_prefix(DISCLOSURE)
            .is_some_and(|rest| rest.trim_start().starts_with(POSTED))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ChangeRequest {
    pub number: u64,
    pub url: String,
    pub title: String,
    pub body: String,
    pub state: ChangeState,
    /// The commit its head branch is at.
    pub head: String,
    /// The branch it merges into, or `None` when the forge does not name it.
    pub base: Option<String>,
    /// `None` also when it merged and the forge gives no time.
    pub merged_at: Option<EpochSeconds>,
    /// The commit of the base branch, the last of them when there are several. `None` also when it
    /// merged and the forge names none.
    pub merged_as: Option<String>,
}

pub struct Branches<'a> {
    pub head: &'a str,
    /// `None` leaves it to the forge.
    pub base: Option<&'a str>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct CameFrom {
    /// `None` when it is in a fork.
    pub branch: Option<String>,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeRequestName {
    /// Its number, its address or its head branch.
    Given(String),
    CurrentBranch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeRequestVerb {
    Close,
    Merge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRequestAction {
    pub verb: ChangeRequestVerb,
    pub name: ChangeRequestName,
}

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

    /// Whether it names the repository that the forge found `seen` in, and names no other.
    pub fn names_repository_of(&self, seen: &ChangeRequestSeen) -> bool {
        let by_address = match &self.name {
            ChangeRequestName::Given(name) if name.contains("://") => {
                let parts = name.split_at_checked(seen.url.len());
                parts.is_some_and(|(same, rest)| {
                    same.eq_ignore_ascii_case(&seen.url)
                        && !rest.starts_with(|c: char| c.is_ascii_digit())
                })
            }
            ChangeRequestName::Given(_) | ChangeRequestName::CurrentBranch => {
                self.repository.is_some()
            }
        };
        let by_name = self
            .repository
            .as_ref()
            .is_none_or(|named| repository_named(&seen.repository, named));
        by_address && by_name
    }
}

/// Whether a command or a tool that names `named`, with its host or without, means `repository`.
pub fn repository_named(repository: &str, named: &str) -> bool {
    [repository, repository_hostless(repository)]
        .iter()
        .any(|repository| repository.eq_ignore_ascii_case(named))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeAsked {
    pub target: MergeTarget,
    pub when: MergeWhen,
    /// The only commit the forge may merge.
    pub commit: Option<String>,
    pub read: MergeRead,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeRead {
    Whole,
    /// Something in it may change what is merged, or how.
    InPart,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeTarget {
    Known(ChangeRequestPlace),
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeWhen {
    Now,
    RequirementsMet,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ChecksStand {
    None,
    /// None is reported yet, on a change request that changed a moment ago in a repository that has
    /// checks.
    Awaited,
    /// With the workflows that no check stands for: one that still runs is unfinished, and one that
    /// ended without success is failed.
    Listed {
        unfinished: Vec<String>,
        failed: Vec<String>,
        /// The workflows that run only once a person approves it.
        unapproved: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadAndLabels {
    pub branch: String,
    /// Whether the forge says that the branch is in the repository itself. In a fork, the branch can
    /// have the name of a unit's and is not the unit's.
    pub own: bool,
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRequestSeen {
    pub number: u64,
    pub url: String,
    /// As [`Forge::repository_name_get`] gives it.
    pub repository: String,
    pub head: HeadAndLabels,
    pub commit: String,
    pub base: String,
    pub files: u64,
}

impl ChangeRequestSeen {
    /// Without its host, as a person names it.
    pub fn repository_short(&self) -> &str {
        repository_hostless(&self.repository)
    }
}

pub fn repository_hostless(repository: &str) -> &str {
    repository
        .split_once('/')
        .map_or(repository, |(_, short)| short)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Rerun {
    Started,
    Nothing,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ApprovalsGiven {
    /// Each is one of `approvers_list` who neither opened the change request nor wrote a commit of
    /// it.
    pub by: Vec<String>,
    /// How many people could give one.
    pub able: usize,
}

/// Any other refusal is an error.
#[derive(Debug)]
pub enum Merge {
    Merged,
    Conflicting(anyhow::Error),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Checks {
    Pending,
    /// None has started yet, or the repository has none.
    NoneReported,
    Passed(Vec<String>),
    /// At least one failed for the code: a step of it failed.
    Failed(Vec<String>),
    /// Every one failed for CI itself: it was cancelled, it timed out, or it never started.
    Infra(Vec<String>),
}

#[derive(Debug, PartialEq, Eq)]
pub enum ChangeState {
    Open,
    Merged,
    Closed,
}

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
                &format!("{DISCLOSURE} {POSTED}\n\nStuck."),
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
             🤖 *Posted by nightshift, an AI agent.* <!-- ns:posted -->\n\nStuck.\n\n\
             ### bob, 2026-11-06 21:20 UTC\n\nUse the second run.\n"
        );
    }

    #[test]
    fn a_comment_is_by_ns_when_its_disclosure_has_the_marker() {
        for (body, by_ns) in [
            (
                "🤖 *Posted by nightshift, an AI agent.* <!-- ns:posted -->\n\nStuck.",
                true,
            ),
            (
                "🤖 *Posted by nightshift, an AI agent.*\n\nThe second one.",
                false,
            ),
            (
                "Quoting ns:\n🤖 *Posted by nightshift, an AI agent.* <!-- ns:posted -->",
                false,
            ),
        ] {
            assert_eq!(comment("ann", 0, body, true).by_ns(), by_ns, "{body}");
        }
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
        once(spec.strip_prefix("<!-- ns:spec -->\n").unwrap());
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
        fn post_read(&self, _: &[String]) -> Option<crate::forge::Posted> {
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
        fn change_request_merge_names(&self, _: &[String], _: &str) -> bool {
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
            _: &Branches,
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
        fn post_read(&self, _: &[String]) -> Option<crate::forge::Posted> {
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
        fn change_request_merge_names(&self, _: &[String], _: &str) -> bool {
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
            _: &Branches,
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
        assert_eq!(blockers_get(&forge, Path::new("."), 1).unwrap(), [3, 5]);
    }

    #[test]
    fn a_forge_that_cannot_say_blocks_nothing() {
        let forge = Blockers(Err("404"));
        let blockers = blockers_get(&forge, Path::new("."), 1);
        assert_eq!(blockers.unwrap(), Vec::<u64>::new());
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
