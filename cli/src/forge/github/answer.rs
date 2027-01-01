//! What GitHub answers, as far as `ns` reads it. A field that is no `Option` is one `ns` needs, and
//! an answer without it is an error. An `Option` is one that GitHub may leave empty, or one that
//! `ns` works without.

use anyhow::{Context, Result};
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::Deserialize;
use serde_json::Value;

use crate::forge::Unreadable;

/// `lacking` says what is missing when the answer is JSON but not a `T`.
pub fn read<T: DeserializeOwned>(json: &str, lacking: &'static str) -> Result<T> {
    serde_json::from_str(json).map_err(|e| {
        let what = if e.is_data() {
            lacking
        } else {
            "gh printed invalid JSON"
        };
        anyhow::Error::new(e).context(what)
    })
}

/// Of `--paginate --slurp`. The pages are read before what is on them, so that an answer that is no
/// list of pages, which can pass, is told from one that lacks a field, which does not.
pub fn pages_read<T: DeserializeOwned>(json: &str, lacking: &'static str) -> Result<Vec<T>> {
    let pages: Vec<Vec<Value>> = read(json, "gh printed something that is not a list of pages")?;
    pages
        .into_iter()
        .flatten()
        .map(|item| serde_json::from_value(item).context(Unreadable(lacking)))
        .collect()
}

#[derive(Deserialize)]
pub struct Id {
    pub id: u64,
}

#[derive(Deserialize)]
pub struct Number {
    pub number: u64,
}

#[derive(Deserialize)]
pub struct Named {
    pub name: String,
}

#[derive(Deserialize)]
pub struct Titled {
    pub title: String,
}

#[derive(Deserialize)]
pub struct User {
    pub login: String,
}

#[derive(Deserialize)]
pub struct RepositoryAddress {
    pub html_url: String,
}

#[derive(Deserialize)]
pub struct RepositoryAccess {
    pub private: bool,
    /// An older Enterprise server does not give it.
    pub visibility: Option<String>,
}

#[derive(Deserialize)]
pub struct RepositoryBranch {
    pub default_branch: String,
}

#[derive(Deserialize)]
pub struct Label {
    pub name: String,
    pub description: Option<String>,
}

#[derive(Deserialize)]
pub struct IssueType {
    pub name: String,
    pub is_enabled: Option<bool>,
}

#[derive(Deserialize)]
pub struct Issue {
    pub number: u64,
    pub labels: Vec<Named>,
    pub title: Option<String>,
    pub body: Option<String>,
    pub milestone: Option<Titled>,
    #[serde(rename = "type")]
    pub native_type: Option<Named>,
    pub author_association: Option<String>,
    pub html_url: Option<String>,
    pub state: Option<String>,
    pub state_reason: Option<String>,
    /// There only on a change request, which the forge lists among its issues.
    pub pull_request: Option<IgnoredAny>,
}

#[derive(Deserialize)]
pub struct Blocker {
    pub number: u64,
    pub state: String,
}

#[derive(Deserialize)]
pub struct IssueComment {
    pub id: u64,
    /// `None` when the account was deleted.
    pub user: Option<User>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub body: Option<String>,
    pub author_association: Option<String>,
}

#[derive(Deserialize)]
pub struct Collaborator {
    pub login: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub permissions: Option<Permissions>,
}

#[derive(Deserialize)]
pub struct Permissions {
    pub push: bool,
}

#[derive(Deserialize)]
pub struct Review {
    /// `None` when the account was deleted.
    pub user: Option<User>,
    pub state: String,
    /// `None` when the forge no longer has the commit.
    pub commit_id: Option<String>,
}

#[derive(Deserialize)]
pub struct PullFile {
    pub filename: String,
    pub previous_filename: Option<String>,
}

#[derive(Deserialize)]
pub struct CommitPull {
    pub merged_at: Option<String>,
    pub head: Option<Side>,
    pub base: Option<Side>,
    pub body: Option<String>,
}

#[derive(Deserialize)]
pub struct Side {
    #[serde(rename = "ref")]
    pub branch: Option<String>,
    /// `None` when the fork was deleted.
    pub repo: Option<FullName>,
}

#[derive(Deserialize, PartialEq, Eq)]
pub struct FullName {
    pub full_name: String,
}

#[derive(Deserialize)]
pub struct BranchProtection {
    pub required_status_checks: Option<ProtectionChecks>,
}

#[derive(Deserialize)]
pub struct ProtectionChecks {
    pub contexts: Vec<String>,
}

#[derive(Deserialize)]
pub struct Rule {
    #[serde(rename = "type")]
    pub kind: String,
    pub parameters: Option<RuleParameters>,
    /// This and the next two are there only in a list of the rules of a branch.
    pub ruleset_id: Option<u64>,
    pub ruleset_source: Option<String>,
    pub ruleset_source_type: Option<String>,
}

#[derive(Deserialize)]
pub struct RuleParameters {
    /// There only in a rule about checks.
    pub required_status_checks: Option<Vec<RequiredCheck>>,
}

#[derive(Deserialize)]
pub struct RequiredCheck {
    pub context: String,
}

#[derive(Deserialize)]
pub struct Ruleset {
    pub rules: Vec<Rule>,
    pub conditions: Option<Conditions>,
}

#[derive(Deserialize)]
pub struct Conditions {
    pub ref_name: Option<RefNames>,
}

#[derive(Deserialize)]
pub struct RefNames {
    pub include: Option<Vec<String>>,
}

/// An answer of the GraphQL API.
#[derive(Deserialize)]
pub struct Graph<T> {
    data: Option<GraphData<T>>,
}

#[derive(Deserialize)]
struct GraphData<T> {
    repository: Option<T>,
}

impl<T> Graph<T> {
    pub fn repository(self) -> Option<T> {
        self.data?.repository
    }
}

/// The forge gives `null` for what the login may not see.
#[derive(Deserialize)]
pub struct Nodes<T> {
    pub nodes: Option<Vec<Option<T>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueOfBranch {
    /// `None` when there is no queue. The attribute makes an answer that does not say an error.
    #[serde(deserialize_with = "Option::deserialize")]
    pub merge_queue: Option<IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullOfRepository {
    pub pull_request: Option<MadeBy>,
}

#[derive(Deserialize)]
pub struct MadeBy {
    /// `None` when the account was deleted.
    pub author: Option<User>,
    pub commits: Option<Nodes<CommitNode>>,
}

#[derive(Deserialize)]
pub struct CommitNode {
    pub commit: Commit,
}

#[derive(Deserialize)]
pub struct Commit {
    pub authors: Option<Nodes<Actor>>,
    pub committer: Option<Actor>,
}

#[derive(Deserialize)]
pub struct Actor {
    /// `None` when the address belongs to no account. The attribute makes an answer that does not
    /// say an error, for that person would count as one who did not make the change.
    #[serde(deserialize_with = "Option::deserialize")]
    pub user: Option<User>,
}

#[derive(Deserialize)]
pub struct IssuesOfRepository {
    pub issues: Option<Nodes<FiledIssue>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FiledIssue {
    pub created_at: String,
    pub author_association: Option<String>,
    pub state: String,
    pub state_reason: Option<String>,
    pub labels: Option<Nodes<Named>>,
}

#[derive(Deserialize)]
pub struct BaseFiles {
    pub base: Option<Named>,
    /// By the alias the query gives each. `None` when the base branch has no such file.
    #[serde(flatten)]
    pub objects: std::collections::HashMap<String, Option<Object>>,
}

impl BaseFiles {
    pub fn object(&self, alias: &str) -> Option<&Object> {
        self.objects.get(alias)?.as_ref()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Object {
    /// Only of a directory.
    pub entries: Option<Vec<Entry>>,
    /// Only of a file, and `None` when it is not text.
    pub text: Option<String>,
    pub is_truncated: Option<bool>,
}

#[derive(Deserialize)]
pub struct Entry {
    pub name: String,
    /// Asked for only in the directory a file is in, not in those above it.
    pub mode: Option<u64>,
}

// The rest are what `gh` prints of its own, under the names given to `--json`.

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullBranch {
    pub head_ref_name: String,
    pub labels: Vec<Named>,
    pub is_cross_repository: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullSeen {
    #[serde(flatten)]
    pub head: PullBranch,
    pub head_ref_oid: String,
    pub base_ref_name: String,
    pub changed_files: u64,
    pub url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullChanged {
    pub head_ref_oid: String,
    pub url: String,
    pub updated_at: Option<String>,
    pub files: Option<Vec<ChangedPath>>,
}

#[derive(Deserialize)]
pub struct ChangedPath {
    pub path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullListed {
    pub number: u64,
    pub state: String,
    pub is_cross_repository: bool,
    pub url: Option<String>,
    pub title: Option<String>,
    pub body: Option<String>,
    pub head_ref_oid: Option<String>,
    pub base_ref_name: Option<String>,
    pub merged_at: Option<String>,
    pub merge_commit: Option<MergeCommit>,
}

#[derive(Deserialize)]
pub struct MergeCommit {
    pub oid: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRollup {
    /// `None` when it has no check.
    pub status_check_rollup: Option<Vec<IgnoredAny>>,
}

#[derive(Deserialize)]
pub struct Check {
    pub name: String,
    pub bucket: String,
    pub state: Option<String>,
    /// `None` when what reports the check gives no address.
    pub link: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub database_id: u64,
    pub status: String,
    pub workflow_name: String,
    pub conclusion: Option<String>,
    pub event: Option<String>,
    pub workflow_database_id: Option<u64>,
}
