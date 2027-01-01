mod answer;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Local, TimeDelta};
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::Deserialize;
use serde_json::{json, Value};
use yaml_rust2::{Yaml, YamlLoader};

use answer::{pages_read, read};

use super::{
    repository_named, Address, ApprovalsGiven, Branches, CameFrom, ChangeRequest,
    ChangeRequestAction, ChangeRequestName, ChangeRequestPlace, ChangeRequestSeen,
    ChangeRequestVerb, ChangeState, Checks, ChecksRequired, ChecksStand, Closed, Comment,
    EpochSeconds, Filed, Forge, HeadAndLabels, Label, Merge, MergeAsked, MergeRead, MergeTarget,
    MergeWhen, NotSetUp, Posted, Rerun, Unit,
};

use crate::containment::Guarded;
use crate::vcs::Committed;
use crate::{config, os, retry};

mod post;

const CONFLICTING: [&str; 2] = [
    "the merge commit cannot be cleanly created",
    "Pull Request has merge conflicts",
];

const TRANSIENT: [&str; 11] = [
    "http 5",
    "http 429",
    "rate limit",
    "timeout",
    "timed out",
    "error connecting",
    "connection",
    "dial tcp",
    "no such host",
    "tls handshake",
    "unexpected eof",
];

/// As long as `ship` waits for a first check by default.
const CHECKS_START: TimeDelta = TimeDelta::seconds(300);

const NO_LOGIN_EXIT: i32 = 4;

const RULESET: &str = "Required checks";

fn not_run(e: std::io::Error) -> anyhow::Error {
    if e.kind() == std::io::ErrorKind::NotFound {
        return NotSetUp("gh, which ns reaches GitHub with, is not installed; install it from https://cli.github.com and run `gh auth login`".into()).into();
    }
    anyhow::Error::new(e).context("cannot run gh")
}

/// Those that `gh` takes for an Enterprise server.
fn hosts_known() -> Vec<String> {
    let dir = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let config = dir("GH_CONFIG_DIR")
        .or_else(|| Some(dir("XDG_CONFIG_HOME")?.join("gh")))
        .or_else(|| Some(dir("HOME")?.join(".config/gh")));
    let text = config.and_then(|dir| std::fs::read_to_string(dir.join("hosts.yml")).ok());
    let mut hosts = hosts_read(&text.unwrap_or_default());
    hosts.extend(std::env::var("GH_HOST").ok());
    hosts
}

fn hosts_read(text: &str) -> Vec<String> {
    let documents = YamlLoader::load_from_str(text).unwrap_or_default();
    let hosts = documents.first().and_then(Yaml::as_hash).into_iter();
    hosts
        .flat_map(|hosts| hosts.keys().filter_map(Yaml::as_str))
        .map(str::to_string)
        .collect()
}

fn ssh_host(alias: &str) -> Option<String> {
    let out = Command::new("ssh")
        .args(["-G", "--", alias])
        .output()
        .ok()?;
    let settings = String::from_utf8_lossy(&out.stdout).into_owned();
    let host = settings.lines().find_map(|l| l.strip_prefix("hostname "));
    host.map(str::to_string)
}

#[derive(Debug, PartialEq, Eq)]
struct Served {
    host: String,
    path: String,
}

impl Served {
    /// `None` when the path is no `owner/name`, and must not go into a call.
    fn repository(&self) -> Option<&str> {
        let path = self.path.trim_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path);
        let (owner, name) = path.split_once('/')?;
        let plain = |part: &str| {
            !["", ".", ".."].contains(&part)
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        };
        (plain(owner) && plain(name)).then_some(path)
    }
}

fn address_served(
    address: &str,
    hosts: &[String],
    ssh: &dyn Fn(&str) -> Option<String>,
) -> Option<Served> {
    let Address { by_ssh, host, path } = Address::parse(address)?;
    let known = |host: &str| {
        host == "github.com"
            || host.ends_with(".github.com")
            || host.ends_with(".ghe.com")
            || hosts.iter().any(|h| h.eq_ignore_ascii_case(host))
    };
    let host = if known(&host) {
        host
    } else if by_ssh {
        ssh(&host)?.to_lowercase()
    } else {
        return None;
    };
    if !known(&host) {
        return None;
    }
    // Such as `ssh.github.com`, which serves only SSH.
    let host = if host.ends_with(".github.com") {
        "github.com".to_string()
    } else {
        host
    };
    Some(Served { host, path })
}

/// The repository's host, owner and name, as `gh repo set-default` takes them.
fn repository_address(json: &str) -> Result<String> {
    let url = repository_url(json)?;
    let address = url.split_once("://").map_or(&*url, |(_, rest)| rest);
    Ok(address.trim_end_matches('/').to_string())
}

fn repository_url(json: &str) -> Result<String> {
    let found: answer::RepositoryAddress =
        read(json, "the forge did not give the repository's address")?;
    Ok(found.html_url)
}

pub struct GitHub {
    program: OsString,
    retry_delay: Duration,
    token: OnceLock<std::result::Result<Option<String>, String>>,
}

impl GitHub {
    pub fn new() -> GitHub {
        GitHub::with_program("gh")
    }

    pub fn with_program(program: impl Into<OsString>) -> GitHub {
        GitHub {
            program: program.into(),
            retry_delay: retry::DELAY,
            token: OnceLock::new(),
        }
    }

    fn token(&self) -> Result<Option<&str>> {
        let found = self.token.get_or_init(|| {
            if std::env::var_os("GH_TOKEN").is_some() {
                return Ok(None);
            }
            let account = config::github_account().map_err(|e| format!("{e:#}"))?;
            let Some(account) = account else {
                return Ok(None);
            };
            let out = Command::new(&self.program)
                .args(["auth", "token", "--user", &account])
                .output();
            let out = match out {
                Ok(out) => out,
                // The call the token is for says that `gh` is not installed.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(format!("cannot run gh: {e}")),
            };
            if !out.status.success() {
                return Err(format!(
                    "gh has no login for the account {account} named in the config: {}. A GH_TOKEN already set is used instead.",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
            Ok(Some(
                String::from_utf8_lossy(&out.stdout).trim().to_string(),
            ))
        });
        match found {
            Ok(token) => Ok(token.as_deref()),
            Err(e) => bail!("{e}"),
        }
    }

    /// Only for calls that are safe to repeat: reads, and writes that leave the same result when
    /// made twice.
    fn gh(&self, repo: &Path, args: &[&str]) -> Result<String> {
        retry::retry(
            self.retry_delay,
            || self.gh_once(repo, args),
            |r| retry::error_says(r, &TRANSIENT),
        )
    }

    /// What a relationship names the unit by. It is not its number.
    fn unit_id_get(&self, repo: &Path, number: u64) -> Result<u64> {
        let json = self.gh(
            repo,
            &["api", &format!("repos/{{owner}}/{{repo}}/issues/{number}")],
        )?;
        let unit: answer::Id = read(&json, "gh did not give the unit's id")?;
        Ok(unit.id)
    }

    fn unit_parent_get(&self, repo: &Path, number: u64) -> Result<u64> {
        let json = self.gh(
            repo,
            &[
                "api",
                &format!("repos/{{owner}}/{{repo}}/issues/{number}/parent"),
            ],
        )?;
        let parent: answer::Number = read(&json, "gh did not give the parent's number")?;
        Ok(parent.number)
    }

    fn issues_list_once(&self, repo: &Path, state: &str) -> Result<Vec<answer::Issue>> {
        let json = self.gh(
            repo,
            &[
                "api",
                "--paginate",
                "--slurp",
                &format!("repos/{{owner}}/{{repo}}/issues?state={state}&per_page=100"),
            ],
        )?;
        let mut issues: Vec<answer::Issue> = pages_read(&json, UNIT_LACKING)?;
        // The forge lists change requests among its issues.
        issues.retain(|issue| issue.pull_request.is_none());
        Ok(issues)
    }

    fn pages_get<T: DeserializeOwned>(
        &self,
        repo: &Path,
        endpoint: &str,
        lacking: &'static str,
    ) -> Result<Vec<T>> {
        let endpoint = format!("{endpoint}?per_page=100");
        let json = self.gh(repo, &["api", "--paginate", "--slurp", &endpoint])?;
        pages_read(&json, lacking)
    }

    /// In lower case. One whose address belongs to no account is left out.
    fn change_request_authors_list(&self, repo: &Path, number: u64) -> Result<Vec<String>> {
        // The REST API names no co-author.
        const QUERY: &str = "query=query($owner:String!,$name:String!,$number:Int!,$endCursor:String){repository(owner:$owner,name:$name){pullRequest(number:$number){author{login} commits(first:100,after:$endCursor){pageInfo{hasNextPage endCursor} nodes{commit{authors(first:100){nodes{user{login}}} committer{user{login}}}}}}}}";
        let number = format!("number={number}");
        let mut args = vec!["api", "graphql", "--paginate", "--slurp"];
        args.extend(["-F", "owner={owner}", "-F", "name={repo}", "-F", &number]);
        args.extend(["-f", QUERY]);
        let pages: Vec<answer::Graph<answer::PullOfRepository>> = read(
            &self.gh(repo, &args)?,
            "the forge did not say who made the change request",
        )?;
        let mut logins = Vec::new();
        for page in pages {
            let found = page.repository().and_then(|r| r.pull_request);
            let (author, commits) = found.map_or((None, None), |f| (f.author, f.commits));
            let opener = author.context("the forge did not say who opened the change request")?;
            logins.push(opener.login);
            let commits = commits.and_then(|c| c.nodes);
            for node in commits.context("the forge did not list the change request's commits")? {
                let commit = node.map(|node| node.commit);
                let (authors, committer) =
                    commit.map_or((None, None), |c| (c.authors, c.committer));
                let authors = authors.and_then(|a| a.nodes);
                let authors = authors.context("the forge did not say who wrote a commit")?;
                let people = authors.into_iter().flatten().chain(committer);
                logins.extend(people.filter_map(|who| Some(who.user?.login)));
            }
        }
        anyhow::ensure!(
            !logins.is_empty(),
            "the forge did not say who made the change request"
        );
        Ok(logins.iter().map(|l| l.to_lowercase()).collect())
    }

    fn gh_once(&self, repo: &Path, args: &[&str]) -> Result<String> {
        let mut cmd = self.command(repo, args)?;
        output(args, cmd.output())
    }

    fn repository_get(&self, repo: &Path) -> Result<String> {
        self.gh(repo, &["api", "repos/{owner}/{repo}"])
    }

    /// GitHub answers for an old name with the repository that had it.
    fn origin_get(&self, repo: &Path, origin: Option<&str>) -> Result<String> {
        let origin = origin.context("there is no remote `origin`")?;
        let served = address_served(origin, &hosts_known(), &ssh_host)
            .context("its address is not on GitHub")?;
        // The address may hold a password, so it is not shown.
        let name = served
            .repository()
            .context("its address names no repository")?;
        let endpoint = format!("repos/{name}");
        let json = self.gh(repo, &["api", "--hostname", &served.host, &endpoint])?;
        repository_address(&json)
    }

    fn api_send(&self, repo: &Path, method: &str, endpoint: &str, body: &Value) -> Result<String> {
        let args = ["api", "--method", method, endpoint, "--input", "-"];
        let mut child = self
            .command(repo, &args)?
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(not_run)?;
        let stdin = child.stdin.take().context("gh has no stdin")?;
        os::child_feed(stdin, body.to_string().as_bytes());
        output(&args, child.wait_with_output())
    }

    fn command(&self, repo: &Path, args: &[&str]) -> Result<Command> {
        let mut cmd = Command::new(&self.program);
        cmd.args(args).current_dir(repo);
        if let Some(token) = self.token()? {
            cmd.env("GH_TOKEN", token);
        }
        Ok(cmd)
    }
}

fn output(args: &[&str], ran: std::io::Result<Output>) -> Result<String> {
    let out = ran.map_err(not_run)?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        let said = format!("gh {} failed: {}", args.join(" "), said.trim());
        if out.status.code() == Some(NO_LOGIN_EXIT) {
            return Err(NotSetUp(said).into());
        }
        bail!(said);
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

impl Forge for GitHub {
    fn guarded_get(&self) -> Guarded {
        Guarded {
            commands: &[
                "gh auth",
                "gh issue comment",
                "gh issue edit",
                "gh pr edit",
                "gh pr merge",
                "gh pr review",
                "gh release create",
                "gh release delete",
                "gh release edit",
                "gh release upload",
                "gh repo archive",
                "gh repo delete",
                "gh repo edit",
                "gh repo rename",
                "gh secret",
                "gh variable delete",
                "gh variable set",
                "gh workflow run",
            ],
            files: &["~/.config/gh/"],
            kept: &[],
        }
    }

    fn login_get(&self, repo: &Path) -> Result<String> {
        let json = self.gh(repo, &["api", "user"])?;
        let answer::User { login } = read(&json, "gh did not name the login")?;
        if let Some(account) = config::github_account()? {
            if account != login {
                bail!("the forge sees {login} but the config names {account}");
            }
        }
        Ok(login)
    }

    fn remote_served(&self, address: &str) -> bool {
        address_served(address, &hosts_known(), &ssh_host).is_some()
    }

    fn merge_queue_exists(&self, repo: &Path, branch: &str) -> Result<bool> {
        let args = [
            "api",
            "graphql",
            "-F",
            "owner={owner}",
            "-F",
            "name={repo}",
            "-f",
            &format!("branch={branch}"),
            "-f",
            "query=query($owner:String!,$name:String!,$branch:String!){repository(owner:$owner,name:$name){mergeQueue(branch:$branch){id}}}",
        ];
        let json = self.gh(repo, &args)?;
        let lacking = "the forge did not say whether there is a merge queue";
        let found: answer::Graph<answer::QueueOfBranch> = read(&json, lacking)?;
        Ok(found.repository().context(lacking)?.merge_queue.is_some())
    }

    fn repository_name_get(&self, repo: &Path) -> Result<String> {
        repository_address(&self.repository_get(repo)?)
    }

    /// An internal repository is private to GitHub, and all of the enterprise reads it.
    fn repository_is_private(&self, repo: &Path) -> Result<bool> {
        let found: answer::RepositoryAccess = read(
            &self.repository_get(repo)?,
            "the forge did not say whether the repository is private",
        )?;
        Ok(found.private && found.visibility.is_none_or(|v| v == "private"))
    }

    fn origin_problem(&self, repo: &Path, origin: Option<&str>) -> Option<String> {
        let changed = self.repository_name_get(repo);
        let origin = self.origin_get(repo, origin);
        let (changed, origin) = match (changed, origin) {
            (Ok(changed), Ok(origin)) if changed.eq_ignore_ascii_case(&origin) => return None,
            (Ok(changed), Ok(origin)) => (changed, origin),
            (Ok(changed), Err(why)) => return Some(format!(
                "`gh` takes this repository for {changed}, and whether `origin` is that one cannot be told: {why:#}. Correct `origin` and run this again, or run `ns init` on a terminal, where the question names the repository"
            )),
            (Err(why), _) => return Some(format!(
                "which repository `gh` takes this one for cannot be told: {why:#}"
            )),
        };
        let host = |address: &str| {
            let host = address.split('/').next().unwrap_or_default();
            host.to_lowercase()
        };
        // `gh` does not take the host from its default repository.
        let choose = if host(&changed) == host(&origin) {
            format!("run `gh repo set-default {origin}`, and unset `GH_REPO` if it is set, then run this again")
        } else {
            format!(
                "unset `GH_REPO` if it is set and run this again with `GH_HOST={}`",
                host(&origin)
            )
        };
        Some(format!(
            "`gh` takes this repository for {changed}, but `origin` is {origin}. For {origin}, {choose}; for {changed}, run `ns init` on a terminal, where the question names it"
        ))
    }

    fn default_branch_get(&self, repo: &Path) -> Result<String> {
        let found: answer::RepositoryBranch = read(
            &self.repository_get(repo)?,
            "the forge did not name the default branch",
        )?;
        Ok(found.default_branch)
    }

    /// The rulesets first: anyone who can read the repository can read those, but only an
    /// administrator can read the classic protection.
    fn branch_checks_missing(
        &self,
        repo: &Path,
        branch: &str,
        wanted: &[&str],
    ) -> Result<Vec<String>> {
        let rules = self.branch_rules_list(repo, branch)?;
        let required: Vec<String> = rules.iter().flat_map(contexts).collect();
        let lacks = |have: &[String], name: &str| !have.iter().any(|h| h == name);
        let mut missing: Vec<String> = wanted
            .iter()
            .filter(|name| lacks(&required, name))
            .map(ToString::to_string)
            .collect();
        if !missing.is_empty() {
            if let Protection::Requires(names) = self.protection_get(repo, branch)? {
                missing.retain(|name| lacks(&names, name));
            }
        }
        Ok(missing)
    }

    /// An update of a ruleset replaces its list of rules, so it sends back all that was read. A
    /// ruleset of its own, made when there is no rule to add to, leaves any other as it is.
    fn branch_checks_require(
        &self,
        repo: &Path,
        branch: &str,
        checks: &[&str],
    ) -> Result<ChecksRequired> {
        let rules = self.branch_rules_list(repo, branch)?;
        let mut left = None;
        for rule in rules.iter().filter(|r| r.kind == CHECKS_RULE) {
            match self.ruleset_find(repo, rule, branch, &rules)? {
                Ok((endpoint, ruleset)) => {
                    let required = self.checks_bound(repo, checks)?;
                    let body = ruleset_with(&ruleset, required);
                    self.api_send(repo, "PUT", &endpoint, &body)?;
                    let rule = format!("the ruleset {}", ruleset_name(&ruleset));
                    return Ok(ChecksRequired::Added { rule });
                }
                Err(why) => left = left.or(Some(why)),
            }
        }
        if let Some(why) = left {
            return Ok(ChecksRequired::ByHand { why });
        }
        match self.protection_get(repo, branch)? {
            Protection::Requires(_) => {
                let endpoint = format!("repos/{{owner}}/{{repo}}/branches/{branch}/protection/required_status_checks/contexts");
                // By name alone: the call that also binds a check to an app replaces the whole list.
                self.api_send(repo, "POST", &endpoint, &json!({ "contexts": checks }))?;
                let rule = format!("the protection of {branch}");
                Ok(ChecksRequired::Added { rule })
            }
            Protection::None | Protection::RequiresNothing => {
                let required = self.checks_bound(repo, checks)?;
                let ruleset = json!({
                    "name": RULESET,
                    "target": "branch",
                    "enforcement": "active",
                    "conditions": { "ref_name": { "include": [DEFAULT_BRANCH], "exclude": [] } },
                    "rules": [{ "type": CHECKS_RULE, "parameters": {
                        "strict_required_status_checks_policy": false,
                        "required_status_checks": required,
                    }}],
                });
                self.api_send(repo, "POST", "repos/{owner}/{repo}/rulesets", &ruleset)?;
                let rule = format!("the ruleset \"{RULESET}\"");
                Ok(ChecksRequired::Created { rule })
            }
        }
    }

    fn labels_list(&self, repo: &Path) -> Result<Vec<Label>> {
        let json = self.gh(
            repo,
            &[
                "label",
                "list",
                "--limit",
                "1000",
                "--json",
                "name,description",
            ],
        )?;
        let labels: Vec<answer::Label> = read(&json, "gh did not print a list of labels")?;
        let labels = labels.into_iter().map(|label| Label {
            name: label.name,
            description: label.description.unwrap_or_default(),
        });
        Ok(labels.collect())
    }

    fn milestones_list(&self, repo: &Path) -> Result<Vec<String>> {
        let json = self.gh(
            repo,
            &[
                "api",
                "--paginate",
                "--slurp",
                "repos/{owner}/{repo}/milestones?state=all&per_page=100",
            ],
        )?;
        let milestones: Vec<answer::Titled> = pages_read(&json, "a milestone has no title")?;
        Ok(milestones.into_iter().map(|m| m.title).collect())
    }

    fn label_describe(&self, repo: &Path, name: &str, description: &str) -> Result<()> {
        self.gh(repo, &["label", "edit", name, "--description", description])?;
        Ok(())
    }

    fn label_create(&self, repo: &Path, name: &str, description: &str) -> Result<()> {
        self.gh(
            repo,
            &["label", "create", name, "--description", description],
        )?;
        Ok(())
    }

    fn label_rename(&self, repo: &Path, from: &str, to: &str) -> Result<()> {
        self.gh(repo, &["label", "edit", from, "--name", to])?;
        Ok(())
    }

    fn release_download(
        &self,
        source: &str,
        tag: &str,
        patterns: &[&str],
        dir: &Path,
    ) -> Result<()> {
        let mut args = vec!["release", "download", tag, "--repo", source, "--dir", "."];
        for pattern in patterns {
            args.extend(["--pattern", pattern]);
        }
        self.gh(dir, &args)?;
        Ok(())
    }

    fn unit_get(&self, repo: &Path, number: u64) -> Result<Unit> {
        let json = self.gh(
            repo,
            &["api", &format!("repos/{{owner}}/{{repo}}/issues/{number}")],
        )?;
        let issue: answer::Issue = read(&json, UNIT_LACKING)?;
        // The forge numbers both alike and answers for either here.
        if issue.pull_request.is_some() {
            bail!("{number} is a change request, not a unit");
        }
        Ok(unit_from(issue))
    }

    fn unit_types_list(&self, repo: &Path) -> Result<Vec<String>> {
        // Only an organization with types turned on answers; a user-owned repository is a 404.
        let said = self.gh(repo, &["api", "orgs/{owner}/issue-types"]);
        if retry::error_says(&said, &["http 404"]).is_some() {
            return Ok(Vec::new());
        }
        let types: Vec<Option<answer::IssueType>> =
            read(&said?, "gh did not print a list of types")?;
        let enabled = types
            .into_iter()
            .flatten()
            .filter(|t| t.is_enabled != Some(false));
        Ok(enabled.map(|t| t.name).collect())
    }

    fn unit_type_set(&self, repo: &Path, number: u64, name: &str) -> Result<()> {
        self.gh(
            repo,
            &[
                "api",
                "--method",
                "PATCH",
                &format!("repos/{{owner}}/{{repo}}/issues/{number}"),
                "-f",
                &format!("type={name}"),
            ],
        )?;
        Ok(())
    }

    fn unit_labels_set(
        &self,
        repo: &Path,
        number: u64,
        add: &[String],
        remove: &[String],
    ) -> Result<()> {
        let number = number.to_string();
        let (add, remove) = (add.join(","), remove.join(","));
        let mut args = vec!["issue", "edit", &number];
        for (flag, labels) in [("--add-label", &add), ("--remove-label", &remove)] {
            if !labels.is_empty() {
                args.extend([flag, labels]);
            }
        }
        self.gh(repo, &args)?;
        Ok(())
    }

    fn unit_comments_list(&self, repo: &Path, number: u64) -> Result<Vec<Comment>> {
        let json = self.gh(
            repo,
            &[
                "api",
                "--paginate",
                "--slurp",
                &format!("repos/{{owner}}/{{repo}}/issues/{number}/comments?per_page=100"),
            ],
        )?;
        let comments: Vec<answer::IssueComment> = pages_read(&json, "a comment lacks a field")?;
        comments
            .into_iter()
            .map(|c| {
                let at = time(c.created_at.as_deref()).context("comment has no time")?;
                Ok(Comment {
                    id: c.id,
                    author: c.user.map(|user| user.login).unwrap_or_default(),
                    at,
                    changed_at: time(c.updated_at.as_deref()).unwrap_or(at),
                    body: c.body.unwrap_or_default(),
                    from_team: team(c.author_association.as_deref()),
                })
            })
            .collect()
    }

    fn unit_comment_add(&self, repo: &Path, number: u64, body: &str) -> Result<()> {
        self.gh(
            repo,
            &["issue", "comment", &number.to_string(), "--body", body],
        )?;
        Ok(())
    }

    fn unit_comment_set(&self, repo: &Path, id: u64, body: &str) -> Result<()> {
        self.gh(
            repo,
            &[
                "api",
                "--method",
                "PATCH",
                &format!("repos/{{owner}}/{{repo}}/issues/comments/{id}"),
                // `--field` would read a file for a body that starts with `@`.
                "--raw-field",
                &format!("body={body}"),
            ],
        )?;
        Ok(())
    }

    fn unit_assignee_add(&self, repo: &Path, number: u64) -> Result<()> {
        // The account `gh` runs as, which it takes from `GH_TOKEN`.
        self.gh(
            repo,
            &[
                "issue",
                "edit",
                &number.to_string(),
                "--add-assignee",
                "@me",
            ],
        )?;
        Ok(())
    }

    fn unit_close(&self, repo: &Path, number: u64) -> Result<()> {
        self.gh(
            repo,
            &[
                "issue",
                "close",
                &number.to_string(),
                "--reason",
                "not planned",
            ],
        )?;
        Ok(())
    }

    fn unit_create(&self, repo: &Path, title: &str, body: &str, labels: &[String]) -> Result<u64> {
        let labels = labels.join(",");
        let mut args = vec!["issue", "create", "--title", title, "--body", body];
        if !labels.is_empty() {
            args.extend(["--label", &labels]);
        }
        // Not through `gh`: a repeated create could file the unit twice.
        let out = self.gh_once(repo, &args)?;
        out.trim()
            .rsplit('/')
            .next()
            .and_then(|n| n.parse().ok())
            .with_context(|| format!("gh did not print the new unit's address: {}", out.trim()))
    }

    fn unit_list(&self, repo: &Path) -> Result<Vec<Unit>> {
        // The forge has been seen answering with an empty list for a repository that has open
        // units, so an empty list is asked for again before it is believed.
        let units = retry::retry(
            self.retry_delay,
            || self.issues_list_once(repo, "open"),
            |r| match r {
                Ok(units) if units.is_empty() => Some("gh listed no units".into()),
                _ => retry::error_says(r, &["not a list of pages"]),
            },
        )?;
        Ok(units.into_iter().map(unit_from).collect())
    }

    fn unit_dismissed_list(&self, repo: &Path) -> Result<Vec<Unit>> {
        // Not by a search, whose index lags behind and leaves out what is past its first thousand.
        let units = retry::retry(
            self.retry_delay,
            || self.issues_list_once(repo, "closed"),
            |r| retry::error_says(r, &["not a list of pages"]),
        )?;
        let dismissed = units
            .into_iter()
            .filter(|unit| unit.state_reason.as_deref() == Some("not_planned"));
        Ok(dismissed.map(unit_from).collect())
    }

    fn unit_filed_list(&self, repo: &Path, since: EpochSeconds) -> Result<Vec<Filed>> {
        let since = chrono::DateTime::from_timestamp(since, 0)
            .context("the time is out of range")?
            .to_rfc3339();
        // Not the list of issues over REST, which has every change request in it too.
        let json = self.gh_once(
            repo,
            &[
                "api",
                "graphql",
                "--paginate",
                "--slurp",
                "-F",
                "owner={owner}",
                "-F",
                "name={repo}",
                "-f",
                &format!("since={since}"),
                "-f",
                "query=query($owner:String!,$name:String!,$since:DateTime!,$endCursor:String){repository(owner:$owner,name:$name){issues(first:100,after:$endCursor,filterBy:{since:$since}){pageInfo{hasNextPage endCursor} nodes{createdAt authorAssociation state stateReason labels(first:50){nodes{name}}}}}}",
            ],
        )?;
        let lacking = "the forge did not list the units";
        let pages: Vec<answer::Graph<answer::IssuesOfRepository>> = read(&json, lacking)?;
        let mut filed = Vec::new();
        for page in pages {
            let issues = page.repository().and_then(|r| r.issues?.nodes);
            for issue in issues.context(lacking)? {
                filed.push(filed_from(issue.context(lacking)?)?);
            }
        }
        Ok(filed)
    }

    fn unit_blockers_list(&self, repo: &Path, number: u64) -> Result<Vec<u64>> {
        let json = self.gh(
            repo,
            &[
                "api",
                "--paginate",
                "--slurp",
                &format!(
                    "repos/{{owner}}/{{repo}}/issues/{number}/dependencies/blocked_by?per_page=100"
                ),
            ],
        )?;
        let blockers: Vec<answer::Blocker> = pages_read(&json, "a blocker lacks a field")?;
        let open = blockers.into_iter().filter(|b| b.state == "open");
        Ok(open.map(|b| b.number).collect())
    }

    fn unit_blocker_add(&self, repo: &Path, number: u64, blocker: u64) -> Result<()> {
        let id = self.unit_id_get(repo, blocker)?;
        let result = self.gh(
            repo,
            &[
                "api",
                "--method",
                "POST",
                &format!("repos/{{owner}}/{{repo}}/issues/{number}/dependencies/blocked_by"),
                "-F",
                &format!("issue_id={id}"),
            ],
        );
        match result {
            Err(e) if format!("{e:#}").to_lowercase().contains("already") => Ok(()),
            other => other.map(|_| ()),
        }
    }

    fn unit_parent_set(&self, repo: &Path, number: u64, parent: u64) -> Result<()> {
        let id = self.unit_id_get(repo, number)?;
        let result = self.gh(
            repo,
            &[
                "api",
                "--method",
                "POST",
                &format!("repos/{{owner}}/{{repo}}/issues/{parent}/sub_issues"),
                "-F",
                &format!("sub_issue_id={id}"),
            ],
        );
        let Err(refused) = result else {
            return Ok(());
        };
        // A repeated call is refused when the first one did set the parent and its answer was lost.
        match self.unit_parent_get(repo, number) {
            Ok(now) if now == parent => Ok(()),
            _ => Err(refused),
        }
    }

    fn change_request_action_read(&self, words: &[String]) -> Option<ChangeRequestAction> {
        action_read(words)
    }

    fn change_request_merge_read(&self, words: &[String]) -> Option<MergeAsked> {
        merge_read(words)
    }

    fn post_read(&self, words: &[String]) -> Option<Posted> {
        post::read(words)
    }

    fn command_only_reads(&self, words: &[String]) -> bool {
        only_reads(words)
    }

    fn repository_variable(&self) -> &'static str {
        "GH_REPO"
    }

    fn change_request_checks_list(
        &self,
        dir: &Path,
        place: &ChangeRequestPlace,
        now: DateTime<Local>,
    ) -> Result<ChecksStand> {
        let checks = self.checks_at(dir, place, &[])?;
        let mut args = place_args("view", place);
        args.extend(["--json", "headRefOid,updatedAt,url,files"]);
        let found: answer::PullChanged = read(
            &self.gh(dir, &args)?,
            "gh did not give the change request's address and commit",
        )?;
        let (repository, _) = found
            .url
            .rsplit_once("/pull/")
            .context("gh did not give the change request's address")?;
        let named = |kinds: &[Kind]| -> Vec<String> {
            let these = checks.iter().filter(|c| kinds.contains(&kind(c)));
            these.map(|c| c.name.clone()).collect()
        };
        let mut unfinished = named(&[Kind::Pending]);
        let mut failed = named(&[Kind::Failed, Kind::Infra]);
        let mut unapproved = Vec::new();
        let any = [Kind::Pending, Kind::Failed, Kind::Infra, Kind::Fine];
        let (pending, listed) = (runs_of(&checks, &[Kind::Pending]), runs_of(&checks, &any));
        let runs = self.runs_list(dir, repository, &found.head_ref_oid)?;
        for run in &runs {
            let id = run.database_id.to_string();
            let name = run.workflow_name.clone();
            if run.status != "completed" {
                if !pending.contains(&id.as_str()) {
                    unfinished.push(name);
                }
            } else if !listed.contains(&id.as_str()) && !replaced(run, &runs) {
                match run.conclusion.as_deref() {
                    Some("success" | "skipped" | "neutral") => {}
                    Some("action_required") => unapproved.push(name),
                    _ => failed.push(name),
                }
            }
        }
        if checks.is_empty()
            && [&unfinished, &failed, &unapproved]
                .iter()
                .all(|c| c.is_empty())
        {
            return self.checks_unreported(dir, repository, &found, now);
        }
        Ok(ChecksStand::Listed {
            unfinished,
            failed,
            unapproved,
        })
    }

    fn change_request_checks_required(
        &self,
        dir: &Path,
        place: &ChangeRequestPlace,
    ) -> Result<Vec<String>> {
        let checks = self.checks_at(dir, place, &["--required"])?;
        Ok(checks.into_iter().map(|c| c.name).collect())
    }

    fn change_request_action_sure(&self, dir: &Path, words: &[String]) -> bool {
        match sure_read(words) {
            // The host of a named repository depends on the environment.
            None | Some(Named::MergeWithRepository(_)) => false,
            Some(Named::Close) => true,
            // `gh` takes the repository of this variable before the one of `dir`.
            Some(_) if std::env::var_os("GH_REPO").is_some_and(|v| !v.is_empty()) => false,
            Some(Named::MergeHere) => true,
            Some(Named::MergeIn(repository)) => self
                .repository_name_get(dir)
                .is_ok_and(|here| here.eq_ignore_ascii_case(repository)),
        }
    }

    fn change_request_merge_names(&self, words: &[String], repository: &str) -> bool {
        // `gh` takes the repository of this variable before the one of the directory.
        if std::env::var_os("GH_REPO").is_some_and(|v| !v.is_empty()) {
            return false;
        }
        match sure_read(words) {
            None | Some(Named::Close | Named::MergeHere) => false,
            Some(Named::MergeIn(named) | Named::MergeWithRepository(named)) => {
                repository_named(repository, named)
            }
        }
    }

    fn change_request_find(&self, dir: &Path, name: &ChangeRequestName) -> Result<HeadAndLabels> {
        let mut args = vec!["pr", "view"];
        if let ChangeRequestName::Given(name) = name {
            args.push(name);
        }
        args.extend(["--json", "headRefName,labels,isCrossRepository"]);
        let json = self.gh(dir, &args)?;
        let head = read(
            &json,
            "gh did not give the change request's branch and labels",
        )?;
        Ok(head_and_labels(head))
    }

    fn change_request_see(
        &self,
        dir: &Path,
        place: &ChangeRequestPlace,
    ) -> Result<ChangeRequestSeen> {
        let mut args = place_args("view", place);
        args.extend([
            "--json",
            "headRefName,labels,isCrossRepository,headRefOid,baseRefName,changedFiles,url",
        ]);
        let found: answer::PullSeen = read(
            &self.gh(dir, &args)?,
            "gh did not give all that was asked of the change request",
        )?;
        for (key, text) in [
            ("url", &found.url),
            ("headRefOid", &found.head_ref_oid),
            ("baseRefName", &found.base_ref_name),
        ] {
            anyhow::ensure!(
                !text.is_empty(),
                "gh did not give the change request's {key}"
            );
        }
        let at = PullAddress::parse(&found.url)?;
        Ok(ChangeRequestSeen {
            number: at
                .number
                .parse()
                .context("gh did not give the change request's number")?,
            repository: format!("{}/{}/{}", at.host, at.owner, at.name),
            url: found.url,
            head: head_and_labels(found.head),
            commit: found.head_ref_oid,
            base: found.base_ref_name,
            files: found.changed_files,
        })
    }

    fn base_files_read(
        &self,
        dir: &Path,
        seen: &ChangeRequestSeen,
        files: &[&str],
    ) -> Result<Vec<Committed>> {
        let at = PullAddress::parse(&seen.url)?;
        let base = format!("refs/heads/{}", seen.base);
        let mut args: Vec<String> = ["api", "--hostname", at.host, "graphql"]
            .map(String::from)
            .into();
        let mut field = |name: &str, value: &str| {
            args.extend(["-f".to_string(), format!("{name}={value}")]);
        };
        field("owner", at.owner);
        field("name", at.name);
        field("base", &base);
        // `file(path:)` would give the mode too, but fails the whole query when there is no such file.
        let mut declared = String::new();
        let mut asked = String::new();
        for (i, file) in files.iter().enumerate() {
            let (parent, _) = file.rsplit_once('/').unwrap_or(("", file));
            field(&format!("d{i}"), &format!("{base}:{parent}"));
            field(&format!("f{i}"), &format!("{base}:{file}"));
            for (above, directory) in directories_above(parent).enumerate() {
                let name = format!("d{i}a{above}");
                field(&name, &format!("{base}:{directory}"));
                declared += &format!(",${name}:String!");
                asked +=
                    &format!(" {name}:object(expression:${name}){{...on Tree{{entries{{name}}}}}}");
            }
            declared += &format!(",$d{i}:String!,$f{i}:String!");
            asked += &format!(
                " d{i}:object(expression:$d{i}){{...on Tree{{entries{{name mode}}}}}} f{i}:object(expression:$f{i}){{...on Blob{{text isTruncated}}}}"
            );
        }
        field("query", &format!(
            "query($owner:String!,$name:String!,$base:String!{declared}){{repository(owner:$owner,name:$name){{base:ref(qualifiedName:$base){{name}}{asked}}}}}"
        ));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let lacking = "the forge does not have the base branch";
        let found: answer::Graph<answer::BaseFiles> = read(
            &self.gh(dir, &args)?,
            "the forge did not give the files of the base branch",
        )?;
        let found = found.repository().context(lacking)?;
        anyhow::ensure!(found.base.is_some(), lacking);
        files
            .iter()
            .enumerate()
            .map(|(i, file)| {
                let directory = found.object(&format!("d{i}"));
                let (parent, _) = file.rsplit_once('/').unwrap_or(("", file));
                let above = directories_above(parent).enumerate();
                let above = above.map(|(above, _)| found.object(&format!("d{i}a{above}")));
                // The forge follows no link: it gives one as a file, which has no entries.
                let link = |object: Option<&answer::Object>| {
                    object.is_some_and(|object| object.entries.is_none())
                };
                if std::iter::once(directory).chain(above).any(link) {
                    return Ok(Committed::BehindLink);
                }
                committed_from(file, directory, found.object(&format!("f{i}")))
            })
            .collect()
    }

    fn change_request_files_list(
        &self,
        dir: &Path,
        seen: &ChangeRequestSeen,
    ) -> Result<Vec<String>> {
        let at = PullAddress::parse(&seen.url)?;
        let endpoint = format!(
            "repos/{}/{}/pulls/{}/files?per_page=100",
            at.owner, at.name, at.number
        );
        let args = [
            "api",
            "--hostname",
            at.host,
            "--paginate",
            "--slurp",
            &endpoint,
        ];
        let files: Vec<answer::PullFile> = pages_read(
            &self.gh(dir, &args)?,
            "the forge did not name a changed file",
        )?;
        // The forge lists no more than 3000.
        anyhow::ensure!(
            files.len() as u64 == seen.files,
            "the forge lists {} of the {} files the change request changes",
            files.len(),
            seen.files
        );
        let mut paths = Vec::new();
        for file in files {
            paths.push(file.filename);
            paths.extend(file.previous_filename);
        }
        Ok(paths)
    }

    fn change_request_own_list(&self, repo: &Path, branch: &str) -> Result<Vec<ChangeRequest>> {
        const LISTED_MAX: usize = 1000;
        let json = self.gh(
            repo,
            &[
                "pr",
                "list",
                "--head",
                branch,
                "--state",
                "all",
                // `--head` goes by the name of the branch alone, so forks can put theirs before the
                // repository's own. `gh` asks for a hundred at a time, and stops at the last one.
                "--limit",
                &LISTED_MAX.to_string(),
                "--json",
                "number,url,title,body,state,headRefOid,baseRefName,mergedAt,mergeCommit,isCrossRepository",
            ],
        )?;
        let listed: Vec<answer::PullListed> =
            read(&json, "gh did not print a list of change requests")?;
        let count = listed.len();
        let own: Vec<ChangeRequest> = listed
            .into_iter()
            // Also true of one whose fork was deleted.
            .filter(|pr| !pr.is_cross_repository)
            .map(|pr| {
                Ok(ChangeRequest {
                    number: pr.number,
                    url: pr.url.unwrap_or_default(),
                    title: pr.title.unwrap_or_default(),
                    body: pr.body.unwrap_or_default(),
                    state: match pr.state.as_str() {
                        "OPEN" => ChangeState::Open,
                        "MERGED" => ChangeState::Merged,
                        "CLOSED" => ChangeState::Closed,
                        other => bail!("unknown change request state {other:?}"),
                    },
                    head: pr.head_ref_oid.unwrap_or_default(),
                    base: pr.base_ref_name.filter(|name| !name.is_empty()),
                    merged_at: time(pr.merged_at.as_deref()),
                    merged_as: pr.merge_commit.map(|commit| commit.oid),
                })
            })
            .collect::<Result<_>>()?;
        if own.is_empty() && count >= LISTED_MAX {
            bail!("the newest {LISTED_MAX} change requests from a branch {branch} are all of forks, so whether the repository has one of its own is not known");
        }
        Ok(own)
    }

    fn change_request_by_commit(&self, repo: &Path, commit: &str) -> Result<Option<CameFrom>> {
        let path = format!("repos/{{owner}}/{{repo}}/commits/{commit}/pulls");
        let said = self.gh(repo, &["api", &path]);
        if retry::error_says(&said, &["no commit found"]).is_some() {
            return Ok(None);
        }
        let found: Vec<answer::CommitPull> =
            read(&said?, "gh did not print a list of change requests")?;
        let merged = found.into_iter().find(|pr| pr.merged_at.is_some());
        Ok(merged.map(|pr| {
            let (branch, of) = pr
                .head
                .map_or((None, None), |head| (head.branch, head.repo));
            // The name of a fork's branch is whatever its owner chose. A deleted fork is `null`.
            let own = of == pr.base.and_then(|base| base.repo);
            CameFrom {
                branch: own.then(|| branch.unwrap_or_default()),
                body: pr.body.unwrap_or_default(),
            }
        }))
    }

    fn change_request_create(
        &self,
        repo: &Path,
        branches: &Branches,
        unit: u64,
        title: &str,
        body: &str,
        labels: &[String],
    ) -> Result<ChangeRequest> {
        let body = format!("{body}\n\nCloses #{unit}\n");
        let head = branches.head;
        let mut args = vec![
            "pr", "create", "--head", head, "--title", title, "--body", &body,
        ];
        if let Some(base) = branches.base {
            args.extend(["--base", base]);
        }
        for label in labels {
            args.extend(["--label", label]);
        }
        // Not repeated: a call that did succeed but reported an error would open a second one.
        self.gh_once(repo, &args)?;
        self.change_request_get(repo, head)?
            .context("the change request was created but cannot be found")
    }

    fn change_request_assignee_add(&self, repo: &Path, number: u64) -> Result<()> {
        self.gh(
            repo,
            &["pr", "edit", &number.to_string(), "--add-assignee", "@me"],
        )?;
        Ok(())
    }

    fn change_request_title_set(&self, repo: &Path, number: u64, title: &str) -> Result<()> {
        self.gh(repo, &["pr", "edit", &number.to_string(), "--title", title])?;
        Ok(())
    }

    fn change_request_body_set(&self, repo: &Path, number: u64, body: &str) -> Result<()> {
        self.gh(repo, &["pr", "edit", &number.to_string(), "--body", body])?;
        Ok(())
    }

    /// The blob's page with `?raw=true`, which GitHub answers with the file itself, and which a
    /// description shows to whoever can read the repository, a private one included.
    fn file_url_get(&self, repo: &Path, commit: &str, path: &str) -> Result<String> {
        let home = repository_url(&self.repository_get(repo)?)?;
        Ok(format!(
            "{}/blob/{commit}/{}?raw=true",
            home.trim_end_matches('/'),
            path_encode(path)
        ))
    }

    fn change_request_label_add(&self, repo: &Path, number: u64, label: &str) -> Result<()> {
        self.gh(
            repo,
            &["pr", "edit", &number.to_string(), "--add-label", label],
        )?;
        Ok(())
    }

    fn change_request_label_remove(&self, repo: &Path, number: u64, label: &str) -> Result<()> {
        self.gh(
            repo,
            &["pr", "edit", &number.to_string(), "--remove-label", label],
        )?;
        Ok(())
    }

    fn change_request_checks_get(&self, repo: &Path, number: u64) -> Result<Checks> {
        let checks = match self.checks_read(repo, number)? {
            Reported::None => return Ok(Checks::NoneReported),
            Reported::Unreadable(_) => return Ok(Checks::Pending),
            Reported::Checks(checks) => checks,
        };
        let named = |kinds: &[Kind]| -> Vec<String> {
            checks
                .iter()
                .filter(|c| kinds.contains(&kind(c)))
                .map(|c| c.name.clone())
                .collect()
        };
        // A failed job cannot be run again while its run goes on, so the checks are not judged
        // before every one has finished.
        Ok(if !named(&[Kind::Pending]).is_empty() {
            Checks::Pending
        } else if !named(&[Kind::Failed]).is_empty() {
            Checks::Failed(named(&[Kind::Failed, Kind::Infra]))
        } else if !named(&[Kind::Infra]).is_empty() {
            Checks::Infra(named(&[Kind::Infra]))
        } else {
            Checks::Passed(
                checks
                    .iter()
                    .filter(|c| c.bucket == "pass")
                    .map(|c| c.name.clone())
                    .collect(),
            )
        })
    }

    fn change_request_checks_rerun(&self, repo: &Path, number: u64) -> Result<Rerun> {
        let checks = match self.checks_read(repo, number)? {
            Reported::None | Reported::Unreadable(_) => return Ok(Rerun::Nothing),
            Reported::Checks(checks) => checks,
        };
        let runs = runs_of(&checks, &[Kind::Failed, Kind::Infra]);
        if runs.is_empty() {
            return Ok(Rerun::Nothing);
        }
        for run in runs {
            // Not repeated: a run already running again refuses a second rerun.
            self.gh_once(repo, &["run", "rerun", run, "--failed"])?;
        }
        Ok(Rerun::Started)
    }

    fn change_request_checks_output(&self, repo: &Path, number: u64) -> Result<String> {
        let checks = match self.checks_read(repo, number)? {
            Reported::None | Reported::Unreadable(_) => return Ok(String::new()),
            Reported::Checks(checks) => checks,
        };
        let mut output = String::new();
        for run in runs_of(&checks, &[Kind::Failed]) {
            output.push_str(&self.gh(repo, &["run", "view", run, "--log-failed"])?);
        }
        Ok(output)
    }

    fn approvers_list(&self, repo: &Path) -> Result<Vec<String>> {
        let own = self.login_get(repo)?;
        // Those a team or the organization gives access are listed too.
        let found: Vec<answer::Collaborator> = self.pages_get(
            repo,
            "repos/{owner}/{repo}/collaborators",
            "a collaborator lacks a field",
        )?;
        let writes = |who: &answer::Collaborator| {
            who.kind == "User" && who.permissions.as_ref().is_some_and(|may| may.push)
        };
        Ok(found
            .into_iter()
            .filter(|who| writes(who) && !who.login.eq_ignore_ascii_case(&own))
            .map(|who| who.login)
            .collect())
    }

    fn change_request_approvals_get(
        &self,
        repo: &Path,
        number: u64,
        head: &str,
    ) -> Result<ApprovalsGiven> {
        let authors = self.change_request_authors_list(repo, number)?;
        let mut able = self.approvers_list(repo)?;
        able.retain(|login| !authors.contains(&login.to_lowercase()));
        let reviews = format!("repos/{{owner}}/{{repo}}/pulls/{number}/reviews");
        let reviews: Vec<answer::Review> =
            self.pages_get(repo, &reviews, "a review lacks a field")?;
        let by = able.iter().filter(|l| approves(&reviews, l, head));
        Ok(ApprovalsGiven {
            by: by.cloned().collect(),
            able: able.len(),
        })
    }

    fn change_request_merge(&self, repo: &Path, number: u64, head: &str) -> Result<Merge> {
        // Not repeated: a second merge of a merged change request is an error.
        let merged = self.gh_once(
            repo,
            &[
                "pr",
                "merge",
                &number.to_string(),
                "--squash",
                "--match-head-commit",
                head,
            ],
        );
        match merged {
            Ok(_) => Ok(Merge::Merged),
            Err(e) if CONFLICTING.iter().any(|said| e.to_string().contains(said)) => {
                Ok(Merge::Conflicting(e))
            }
            Err(e) => Err(e),
        }
    }
}

const CHECKS_RULE: &str = "required_status_checks";
const DEFAULT_BRANCH: &str = "~DEFAULT_BRANCH";

enum Protection {
    None,
    RequiresNothing,
    Requires(Vec<String>),
}

impl GitHub {
    fn protection_get(&self, repo: &Path, branch: &str) -> Result<Protection> {
        let endpoint = format!("repos/{{owner}}/{{repo}}/branches/{branch}/protection");
        let json = match self.gh(repo, &["api", &endpoint]) {
            Ok(json) => json,
            // `gh` exposes an unprotected branch only as this message of the 404.
            Err(e) if format!("{e:#}").contains("Branch not protected") => {
                return Ok(Protection::None)
            }
            Err(e) => return Err(e),
        };
        let found: answer::BranchProtection = read(
            &json,
            "the forge did not say which checks the protection of the branch requires",
        )?;
        Ok(match found.required_status_checks {
            Some(checks) => Protection::Requires(checks.contexts),
            None => Protection::RequiresNothing,
        })
    }

    /// Each is accepted only from GitHub Actions, which runs the workflows: a status of the same
    /// name that anything else reports does not count. An Enterprise server has an id of its own
    /// for Actions.
    fn checks_bound(&self, repo: &Path, checks: &[&str]) -> Result<Vec<Value>> {
        let json = self.gh(repo, &["api", "apps/github-actions"])?;
        let answer::Id { id } = read(&json, "the forge did not give the id of GitHub Actions")?;
        Ok(checks
            .iter()
            .map(|name| json!({ "context": name, "integration_id": id }))
            .collect())
    }

    fn branch_rules_list(&self, repo: &Path, branch: &str) -> Result<Vec<answer::Rule>> {
        let endpoint = format!("repos/{{owner}}/{{repo}}/rules/branches/{branch}");
        self.pages_get(repo, &endpoint, "a rule of the branch lacks a field")
    }

    /// The inner error says why `ns` must not change the ruleset.
    fn ruleset_find(
        &self,
        repo: &Path,
        rule: &answer::Rule,
        branch: &str,
        rules: &[answer::Rule],
    ) -> Result<std::result::Result<(String, Value), String>> {
        if rule.ruleset_source_type.as_deref() != Some("Repository") {
            return Ok(Err(format!(
                "the ruleset that requires checks belongs to {}, not to this repository",
                json!(rule.ruleset_source)
            )));
        }
        let id = rule
            .ruleset_id
            .context("the forge did not say which ruleset a rule is of")?;
        let endpoint = format!("repos/{{owner}}/{{repo}}/rulesets/{id}");
        let json = self.gh(repo, &["api", &endpoint])?;
        let ruleset: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        let of_it: Vec<&answer::Rule> = rules.iter().filter(|r| r.ruleset_id == Some(id)).collect();
        Ok(match ruleset_problem(&ruleset, branch, &of_it) {
            Some(why) => Err(format!("the ruleset {} {why}", ruleset_name(&ruleset))),
            None => Ok((endpoint, ruleset)),
        })
    }
}

const RULESET_SETTINGS: [&str; 6] = [
    "name",
    "target",
    "enforcement",
    "bypass_actors",
    "conditions",
    "rules",
];
const RULESET_FACTS: [&str; 8] = [
    "id",
    "node_id",
    "_links",
    "source",
    "source_type",
    "created_at",
    "updated_at",
    "current_user_can_bypass",
];

/// As JSON. A ruleset stays as the forge gave it, so that an update can send back all of it.
fn ruleset_name(ruleset: &Value) -> &Value {
    ruleset.get("name").unwrap_or(&Value::Null)
}

/// Why `ns` must not update `ruleset`, as the end of a sentence about it. An update would drop a
/// setting that was not read or is not known.
fn ruleset_problem(ruleset: &Value, branch: &str, rules: &[&answer::Rule]) -> Option<String> {
    let Some(settings) = ruleset.as_object() else {
        return Some("was not read as one".into());
    };
    let missing = RULESET_SETTINGS
        .iter()
        .find(|k| !settings.contains_key(**k));
    if let Some(key) = missing {
        // The forge leaves out who may bypass a ruleset for a login that may not change it.
        return Some(format!("was read without its `{key}`"));
    }
    let known = |key: &str| RULESET_SETTINGS.contains(&key) || RULESET_FACTS.contains(&key);
    if let Some(key) = settings.keys().find(|k| !known(k)) {
        return Some(format!("has a setting ns does not know, `{key}`"));
    }
    let answer::Ruleset {
        rules: have,
        conditions,
    } = match Deserialize::deserialize(ruleset) {
        Ok(read) => read,
        Err(e) => return Some(format!("cannot be read: {e}")),
    };
    if rules.iter().any(|r| !have.iter().any(|h| h.kind == r.kind)) {
        return Some("was read without all of its rules".into());
    }
    let mut checks = have.iter().filter(|r| r.kind == CHECKS_RULE);
    let listed = |rule: &answer::Rule| {
        let parameters = rule.parameters.as_ref();
        parameters.is_some_and(|p| p.required_status_checks.is_some())
    };
    if !checks.next().is_some_and(listed) || checks.next().is_some() {
        return Some("does not hold one list of required checks".into());
    }
    let ours = [DEFAULT_BRANCH.to_string(), format!("refs/heads/{branch}")];
    let include = conditions.and_then(|c| c.ref_name?.include);
    let only_ours = include.is_some_and(|names| names.iter().all(|n| ours.contains(n)));
    (!only_ours).then(|| format!("is about other branches than {branch} too"))
}

fn ruleset_with(ruleset: &Value, checks: Vec<Value>) -> Value {
    let mut body: serde_json::Map<String, Value> = RULESET_SETTINGS
        .iter()
        .filter_map(|key| Some((key.to_string(), ruleset.get(*key)?.clone())))
        .collect();
    let rules = body.get_mut("rules").and_then(Value::as_array_mut);
    let rule = rules
        .into_iter()
        .flatten()
        .find(|r| r.get("type").is_some_and(|kind| kind == CHECKS_RULE));
    let list = rule.and_then(|r| {
        r.get_mut("parameters")?
            .get_mut(CHECKS_RULE)?
            .as_array_mut()
    });
    if let Some(list) = list {
        list.extend(checks);
    }
    Value::Object(body)
}

fn contexts(rule: &answer::Rule) -> Vec<String> {
    let parameters = rule
        .parameters
        .as_ref()
        .filter(|_| rule.kind == CHECKS_RULE);
    let list = parameters.and_then(|p| p.required_status_checks.as_ref());
    list.into_iter()
        .flatten()
        .map(|c| c.context.clone())
        .collect()
}

impl GitHub {
    fn checks_read(&self, repo: &Path, number: u64) -> Result<Reported> {
        self.checks_print(repo, &["pr", "checks", &number.to_string()])
    }

    fn checks_at(
        &self,
        dir: &Path,
        place: &ChangeRequestPlace,
        options: &[&str],
    ) -> Result<Vec<answer::Check>> {
        let mut args = place_args("checks", place);
        args.extend(options);
        retry::retry(
            self.retry_delay,
            || match self.checks_print(dir, &args)? {
                Reported::None => Ok(Vec::new()),
                Reported::Unreadable(said) => bail!("gh {} failed: {said}", args.join(" ")),
                Reported::Checks(checks) => Ok(checks),
            },
            |r| retry::error_says(r, &TRANSIENT),
        )
    }

    /// A run is there from the push on, and the check of a job only once the job starts: late in a
    /// run, when the jobs it needs have passed, or never when the run waits for an approval, was
    /// cancelled before or could not start.
    fn runs_list(&self, dir: &Path, repository: &str, head: &str) -> Result<Vec<answer::Run>> {
        let mut args = vec!["run", "list", "-R", repository, "--commit", head];
        args.extend([
            "--limit",
            "1000",
            "--json",
            "databaseId,status,conclusion,event,workflowName,workflowDatabaseId",
        ]);
        read(&self.gh(dir, &args)?, "gh did not print a list of runs")
    }

    fn checks_unreported(
        &self,
        dir: &Path,
        repository: &str,
        found: &answer::PullChanged,
        now: DateTime<Local>,
    ) -> Result<ChecksStand> {
        // The forge does not say when a commit was pushed, but a push is a change.
        let changed = found.updated_at.as_deref().unwrap_or_default();
        let changed = DateTime::parse_from_rfc3339(changed)
            .context("gh did not say when the change request changed")?;
        if now.signed_duration_since(changed) > CHECKS_START {
            return Ok(ChecksStand::None);
        }
        let mut paths = found.files.iter().flatten().map(|f| &f.path);
        let adds_one = paths.any(|path| path.starts_with(".github/workflows/"));
        Ok(if adds_one || self.checks_exist(dir, repository)? {
            ChecksStand::Awaited
        } else {
            ChecksStand::None
        })
    }

    fn checks_exist(&self, dir: &Path, repository: &str) -> Result<bool> {
        let recent = self.gh(
            dir,
            &[
                "pr",
                "list",
                "-R",
                repository,
                "--state",
                "all",
                "--limit",
                "10",
                "--json",
                "statusCheckRollup",
            ],
        )?;
        let recent: Vec<answer::PullRollup> =
            read(&recent, "gh did not print a list of change requests")?;
        let checked = |rollup: Vec<_>| !rollup.is_empty();
        if recent
            .into_iter()
            .any(|pr| pr.status_check_rollup.is_some_and(checked))
        {
            return Ok(true);
        }
        let workflows = self.gh(
            dir,
            &["workflow", "list", "-R", repository, "--json", "name"],
        )?;
        let workflows: Vec<IgnoredAny> = read(&workflows, "gh did not print a list of workflows")?;
        Ok(!workflows.is_empty())
    }

    fn checks_print(&self, repo: &Path, args: &[&str]) -> Result<Reported> {
        // `gh pr checks` exits non-zero while checks are pending or failing, and prints no
        // JSON when none are reported.
        let out = Command::new(&self.program)
            .args(args)
            .args(["--json", "name,bucket,state,link"])
            .current_dir(repo)
            .output()
            .context("cannot run gh")?;
        let Ok(v) = serde_json::from_slice::<Value>(&out.stdout) else {
            let said = String::from_utf8_lossy(&out.stderr);
            let none = ["no checks reported", "no required checks reported"];
            return Ok(if none.iter().any(|none| said.contains(none)) {
                Reported::None
            } else {
                Reported::Unreadable(said.trim().to_string())
            });
        };
        let checks: Vec<answer::Check> =
            serde_json::from_value(v).context("gh did not print a list of checks")?;
        Ok(if checks.is_empty() {
            Reported::None
        } else {
            Reported::Checks(checks)
        })
    }
}

struct PullAddress<'a> {
    host: &'a str,
    owner: &'a str,
    name: &'a str,
    number: &'a str,
}

impl<'a> PullAddress<'a> {
    fn parse(url: &'a str) -> Result<Self> {
        let parts: Vec<&str> = url
            .strip_prefix("https://")
            .unwrap_or_default()
            .split('/')
            .collect();
        let [host, owner, name, "pull", number] = parts[..] else {
            bail!("gh did not give the change request's address");
        };
        Ok(PullAddress {
            host,
            owner,
            name,
            number,
        })
    }
}

fn head_and_labels(head: answer::PullBranch) -> HeadAndLabels {
    HeadAndLabels {
        branch: head.head_ref_name,
        own: !head.is_cross_repository,
        labels: names(head.labels),
    }
}

fn names(named: Vec<answer::Named>) -> Vec<String> {
    named.into_iter().map(|n| n.name).collect()
}

fn directories_above(directory: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(directory.rsplit_once('/'), |(above, _)| {
        above.rsplit_once('/')
    })
    .map(|(above, _)| above)
}

fn committed_from(
    file: &str,
    directory: Option<&answer::Object>,
    blob: Option<&answer::Object>,
) -> Result<Committed> {
    const PLAIN: [u64; 2] = [0o100_644, 0o100_755];
    let name = file.rsplit('/').next().unwrap_or(file);
    let mut entries = directory
        .and_then(|d| d.entries.as_ref())
        .into_iter()
        .flatten();
    let Some(entry) = entries.find(|entry| entry.name == name) else {
        return Ok(Committed::Missing);
    };
    if !entry.mode.is_some_and(|m| PLAIN.contains(&m)) {
        return Ok(Committed::Other);
    }
    let whole = blob.filter(|blob| blob.is_truncated == Some(false));
    let text = whole.and_then(|blob| blob.text.clone());
    text.map(Committed::Plain)
        .with_context(|| format!("the forge did not give the whole text of {file}"))
}

enum Reported {
    None,
    /// No list of checks, as while they are still being set up: what `gh` said on stderr.
    Unreadable(String),
    Checks(Vec<answer::Check>),
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Kind {
    Pending,
    Failed,
    Infra,
    Fine,
}

/// Only a check of GitHub Actions has a run that `gh` can read or run again.
fn runs_of<'a>(checks: &'a [answer::Check], kinds: &[Kind]) -> Vec<&'a str> {
    let mut runs: Vec<&str> = Vec::new();
    for check in checks {
        if !kinds.contains(&kind(check)) {
            continue;
        }
        let run = check
            .link
            .as_deref()
            .and_then(|link| link.split_once("/actions/runs/"))
            .and_then(|(_, rest)| rest.split('/').next())
            .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
        if let Some(run) = run.filter(|run| !runs.contains(run)) {
            runs.push(run);
        }
    }
    runs
}

/// `gh` puts a check that never started among the pending ones, so its state is read before its
/// bucket.
fn kind(c: &answer::Check) -> Kind {
    match (c.state.as_deref(), c.bucket.as_str()) {
        (Some("CANCELLED" | "TIMED_OUT" | "STARTUP_FAILURE"), _) => Kind::Infra,
        (_, "fail" | "cancel") => Kind::Failed,
        (_, "pending") => Kind::Pending,
        _ => Kind::Fine,
    }
}

const PR_OPTIONS_WITH_VALUE: [&str; 13] = [
    "-c",
    "--comment",
    "-b",
    "--body",
    "-F",
    "--body-file",
    "-t",
    "--subject",
    "-A",
    "--author-email",
    "--match-head-commit",
    "-R",
    "--repo",
];

fn action_read(words: &[String]) -> Option<ChangeRequestAction> {
    let mut rest = words.iter();
    if rest.next()?.rsplit('/').next() != Some("gh") || help_asked(words) {
        return None;
    }
    match after_options(&mut rest)? {
        "pr" => pr_action_read(rest),
        "api" => api_merge_read(rest),
        _ => None,
    }
}

/// After an option that is not known to take no value, `--help` may be that value.
fn help_asked(words: &[String]) -> bool {
    const SWITCHES: [&str; 8] = [
        "-d",
        "--delete-branch",
        "-s",
        "--squash",
        "-m",
        "--merge",
        "-r",
        "--rebase",
    ];
    words.windows(2).any(|pair| {
        let [before, word] = pair else { return false };
        matches!(word.as_str(), "-h" | "--help")
            && (!before.starts_with('-') || SWITCHES.contains(&before.as_str()))
    })
}

enum Named<'a> {
    Close,
    MergeHere,
    MergeIn(&'a str),
    /// By its number, and the repository in an option.
    MergeWithRepository(&'a str),
}

/// Only the forms an approval covers and a refusal can rely on: the options here, none joined with
/// another, and at most one change request. `gh` has more ways to write a command than are worth
/// following.
fn sure_read(words: &[String]) -> Option<Named<'_>> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (merges, rest) = match words.as_slice() {
        ["gh", "pr", "merge", rest @ ..] => (true, rest),
        ["gh", "pr", "close", rest @ ..] => (false, rest),
        _ => return None,
    };
    let digits = |word: &str| !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit());
    let commit = |word: &str| word.bytes().all(|b| b.is_ascii_hexdigit());
    let mut name = None;
    let mut repository = None;
    let mut rest = rest.iter();
    while let Some(word) = rest.next() {
        match *word {
            "-d" | "--delete-branch" => {}
            "-s" | "--squash" | "-m" | "--merge" | "-r" | "--rebase" if merges => {}
            "--match-head-commit" if merges => {
                rest.next().filter(|word| commit(word))?;
            }
            word if merges
                && word
                    .strip_prefix("--match-head-commit=")
                    .is_some_and(commit) => {}
            word if merges && (matches!(word, "-R" | "--repo") || word.starts_with("--repo=")) => {
                let named = match word.strip_prefix("--repo=") {
                    Some(named) => named,
                    None => rest.next()?,
                };
                if expands(named) || repository.replace(named).is_some() {
                    return None;
                }
            }
            "-c" | "--comment" if !merges => {
                rest.next()?;
            }
            // The shell may make something else of these.
            word if word.starts_with('-') || expands(word) => return None,
            word => {
                if name.replace(word).is_some() {
                    return None;
                }
            }
        }
    }
    match (name, repository) {
        _ if !merges => Some(Named::Close),
        (None, None) => Some(Named::MergeHere),
        (Some(number), None) if digits(number) => Some(Named::MergeHere),
        (Some(number), Some(repository)) if digits(number) => {
            Some(Named::MergeWithRepository(repository))
        }
        (_, Some(_)) => None,
        (Some(address), None) => {
            let (repository, number) = address.strip_prefix("https://")?.rsplit_once("/pull/")?;
            digits(number).then_some(Named::MergeIn(repository))
        }
    }
}

fn replaced(run: &answer::Run, runs: &[answer::Run]) -> bool {
    runs.iter().any(|other| {
        other.workflow_database_id == run.workflow_database_id
            && other.event == run.event
            && other.database_id > run.database_id
    })
}

fn only_reads(words: &[String]) -> bool {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["gh", "pr", "checks" | "diff" | "list" | "status" | "view", ..]
        | ["gh", "run", "list" | "view" | "watch", ..]
        | ["gh", "issue", "list" | "status" | "view", ..]
        | ["gh", "repo", "view", ..]
        | ["gh", "auth", "status", ..] => true,
        // A field makes it a POST.
        ["gh", "api", rest @ ..] => !rest.iter().any(|word| {
            api_short_read(word).is_some_and(|short| matches!(short.letter, 'X' | 'f' | 'F'))
                || ["--method", "--field", "--raw-field", "--input"]
                    .iter()
                    .any(|option| word.starts_with(option))
        }),
        _ => false,
    }
}

struct ApiShort<'a> {
    letter: char,
    /// Empty when the value is the next word.
    joined: &'a str,
}

/// `-i`, which takes no value, may stand before it.
fn api_short_read(word: &str) -> Option<ApiShort<'_>> {
    let mut rest = word.strip_prefix('-')?.trim_start_matches('i').chars();
    let letter = rest.next().filter(|letter| *letter != '-')?;
    let joined = rest.as_str();
    Some(ApiShort {
        letter,
        joined: joined.strip_prefix('=').unwrap_or(joined),
    })
}

fn place_args<'a>(command: &'a str, place: &'a ChangeRequestPlace) -> Vec<&'a str> {
    let mut args = vec!["pr", command];
    if let ChangeRequestName::Given(name) = &place.name {
        args.push(name);
    }
    if let Some(repository) = &place.repository {
        args.extend(["-R", repository]);
    }
    args
}

fn expands(word: &str) -> bool {
    word.contains(['$', '`', '*', '?', '[', '{'])
}

fn merge_read(words: &[String]) -> Option<MergeAsked> {
    let (program, rest) = words.split_first()?;
    if program.rsplit('/').next() != Some("gh") {
        return None;
    }
    let mut read = MergeWords::default();
    let mut rest = rest.iter().map(String::as_str);
    while let Some(word) = rest.next() {
        read.word_read(word, &mut rest);
    }
    let name = match read.names.as_slice() {
        // Its options are others than those `read` knows.
        ["api", ..] => return api_merge_asked(words),
        _ if read.help || read.disables => return None,
        ["pr", "merge"] => ChangeRequestName::CurrentBranch,
        ["pr", "merge", name, ..] => ChangeRequestName::Given(name.to_string()),
        _ => return None,
    };
    let unsure = read.unknown
        || read.names.len() > 3
        || read
            .names
            .iter()
            .chain(&read.repository)
            .any(|w| expands(w));
    Some(MergeAsked {
        target: if unsure {
            MergeTarget::Unknown
        } else {
            MergeTarget::Known(ChangeRequestPlace {
                name,
                repository: read.repository.map(String::from),
            })
        },
        when: if read.auto {
            MergeWhen::RequirementsMet
        } else {
            MergeWhen::Now
        },
        commit: read.commit.map(String::from),
        read: MergeRead::Whole,
    })
}

#[derive(Default)]
struct MergeWords<'a> {
    names: Vec<&'a str>,
    repository: Option<&'a str>,
    commit: Option<&'a str>,
    auto: bool,
    /// It takes back an earlier `--auto` and merges nothing.
    disables: bool,
    help: bool,
    /// Another word may be the value of an option that is not known.
    unknown: bool,
}

impl<'a> MergeWords<'a> {
    fn word_read(&mut self, word: &'a str, rest: &mut impl Iterator<Item = &'a str>) {
        if word == "--" {
            self.names.extend(rest);
        } else if let Some(option) = word.strip_prefix("--") {
            let (name, value) = match option.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (option, None),
            };
            let on = !matches!(value, Some("false" | "False" | "FALSE" | "f" | "F" | "0"));
            match name {
                "repo" => self.repository = value.or_else(|| rest.next()),
                "match-head-commit" => self.commit = value.or_else(|| rest.next()),
                "author-email" | "body" | "body-file" | "subject" => {
                    if value.is_none() {
                        rest.next();
                    }
                }
                "auto" => self.auto = on,
                "disable-auto" => self.disables = on,
                "help" => self.help = on,
                "admin" | "delete-branch" | "merge" | "rebase" | "squash" => {}
                _ => self.unknown = true,
            }
        } else if let Some(options) = word.strip_prefix('-').filter(|o| !o.is_empty()) {
            self.short_read(options, rest);
        } else {
            self.names.push(word);
        }
    }

    fn short_read(&mut self, options: &'a str, rest: &mut impl Iterator<Item = &'a str>) {
        let mut letters = options.chars();
        while let Some(letter) = letters.next() {
            let after = letters.as_str();
            match letter {
                'd' | 'm' | 'r' | 's' if after.starts_with('=') => return,
                'd' | 'm' | 'r' | 's' => {}
                'h' => self.help = true,
                'A' | 'b' | 'F' | 't' | 'R' => {
                    let value = match after.strip_prefix('=').unwrap_or(after) {
                        "" => rest.next(),
                        value => Some(value),
                    };
                    if letter == 'R' {
                        self.repository = value;
                    }
                    return;
                }
                _ => {
                    self.unknown = true;
                    return;
                }
            }
        }
    }
}

/// The GraphQL API names a change request by an id only the forge can read.
fn api_merge_asked(words: &[String]) -> Option<MergeAsked> {
    const MUTATIONS: [&str; 3] = [
        "mergePullRequest",
        "enablePullRequestAutoMerge",
        "enqueuePullRequest",
    ];
    if words
        .iter()
        .any(|w| w.rsplit('/').next() == Some("graphql"))
        && words
            .iter()
            .any(|w| MUTATIONS.iter().any(|m| w.contains(m)))
    {
        return Some(MergeAsked {
            target: MergeTarget::Unknown,
            when: MergeWhen::Now,
            commit: None,
            read: MergeRead::InPart,
        });
    }
    let action = action_read(words)?;
    let path = words.iter().find(|w| w.contains("/pulls/"));
    let repository = path
        .and_then(|path| path.split_once("/pulls/"))
        .and_then(|(before, _)| before.split_once("repos/"))
        .map(|(_, repository)| repository);
    let known = |repository| {
        MergeTarget::Known(ChangeRequestPlace {
            name: action.name.clone(),
            repository,
        })
    };
    Some(MergeAsked {
        target: match repository {
            Some("{owner}/{repo}" | ":owner/:repo") => known(None),
            Some(repository) if !expands(repository) => known(Some(repository.to_string())),
            Some(_) | None => MergeTarget::Unknown,
        },
        when: MergeWhen::Now,
        commit: None,
        read: MergeRead::InPart,
    })
}

fn after_options<'a>(words: &mut impl Iterator<Item = &'a String>) -> Option<&'a str> {
    while let Some(word) = words.next() {
        match word.as_str() {
            "-R" | "--repo" => {
                words.next();
            }
            option if option.starts_with('-') => {}
            word => return Some(word),
        }
    }
    None
}

fn api_merge_read<'a>(words: impl Iterator<Item = &'a String>) -> Option<ChangeRequestAction> {
    let words: Vec<&str> = words.map(String::as_str).collect();
    let put = words.iter().enumerate().any(|(i, word)| {
        let long = word.strip_prefix("--method");
        let joined = api_short_read(word)
            .filter(|short| short.letter == 'X')
            .map(|short| short.joined)
            .or(long.map(|value| value.strip_prefix('=').unwrap_or(value)));
        let method = match joined {
            Some("") => words.iter().skip(i).nth(1).copied(),
            method => method,
        };
        method.is_some_and(|m| m.eq_ignore_ascii_case("PUT"))
    });
    if !put {
        return None;
    }
    let number = words.iter().find_map(|word| {
        let path = word.split('?').next()?;
        let number = path.strip_suffix("/merge")?.rsplit_once("pulls/")?.1;
        (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then_some(number)
    })?;
    Some(ChangeRequestAction {
        verb: ChangeRequestVerb::Merge,
        name: ChangeRequestName::Given(number.to_string()),
    })
}

fn pr_action_read<'a>(mut rest: impl Iterator<Item = &'a String>) -> Option<ChangeRequestAction> {
    let verb = match after_options(&mut rest)? {
        "close" => ChangeRequestVerb::Close,
        "merge" => ChangeRequestVerb::Merge,
        _ => return None,
    };
    let mut name = ChangeRequestName::CurrentBranch;
    while let Some(word) = rest.next() {
        if PR_OPTIONS_WITH_VALUE.contains(&word.as_str()) {
            rest.next();
        } else if !word.starts_with('-') {
            name = ChangeRequestName::Given(word.clone());
            break;
        }
    }
    Some(ChangeRequestAction { verb, name })
}

const UNIT_LACKING: &str = "a unit lacks a field";

fn unit_from(issue: answer::Issue) -> Unit {
    Unit {
        number: issue.number,
        title: issue.title.unwrap_or_default(),
        body: issue.body.unwrap_or_default(),
        labels: names(issue.labels),
        milestone: issue.milestone.map(|m| m.title),
        native_type: issue.native_type.map(|t| t.name),
        from_team: team(issue.author_association.as_deref()),
        url: issue.html_url.unwrap_or_default(),
        closed: issue.state.as_deref() == Some("closed"),
    }
}

fn filed_from(issue: answer::FiledIssue) -> Result<Filed> {
    let labels = issue.labels.and_then(|labels| labels.nodes);
    Ok(Filed {
        at: time(Some(&issue.created_at)).context("unit has no time")?,
        from_team: team(issue.author_association.as_deref()),
        labels: names(labels.into_iter().flatten().flatten().collect()),
        closed: (issue.state == "CLOSED").then_some(match issue.state_reason.as_deref() {
            Some("NOT_PLANNED" | "DUPLICATE") => Closed::Dismissed,
            Some(_) | None => Closed::Done,
        }),
    })
}

fn time(text: Option<&str>) -> Option<EpochSeconds> {
    let time = DateTime::parse_from_rfc3339(text?).ok()?;
    Some(time.timestamp())
}

/// `reviews` are oldest first. One that only comments changes nothing, and one that was dismissed
/// is no approval.
fn approves(reviews: &[answer::Review], login: &str, head: &str) -> bool {
    reviews
        .iter()
        .rev()
        .filter(|r| {
            let by = r.user.as_ref();
            by.is_some_and(|by| by.login.eq_ignore_ascii_case(login))
        })
        .find(|r| !matches!(r.state.as_str(), "COMMENTED" | "PENDING"))
        .is_some_and(|r| r.state == "APPROVED" && r.commit_id.as_deref() == Some(head))
}

fn team(association: Option<&str>) -> bool {
    matches!(association, Some("OWNER" | "MEMBER" | "COLLABORATOR"))
}

fn path_encode(path: &str) -> String {
    path.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {

    use super::*;

    fn words(script: &str) -> Vec<String> {
        script.split(' ').map(String::from).collect()
    }

    #[test]
    fn a_close_or_merge_is_read_with_the_change_request_it_names() {
        let given = |name: &str| ChangeRequestName::Given(name.into());
        for (script, verb, name) in [
            ("gh pr close 34", ChangeRequestVerb::Close, given("34")),
            (
                "gh pr close -c done --repo o/r ns/12",
                ChangeRequestVerb::Close,
                given("ns/12"),
            ),
            (
                "gh pr merge --squash -t title https://github.com/o/r/pull/34",
                ChangeRequestVerb::Merge,
                given("https://github.com/o/r/pull/34"),
            ),
            (
                "gh pr merge --squash",
                ChangeRequestVerb::Merge,
                ChangeRequestName::CurrentBranch,
            ),
        ] {
            assert_eq!(
                action_read(&words(script)),
                Some(ChangeRequestAction { verb, name }),
                "{script}"
            );
        }
        for script in ["gh pr view 34", "gh issue close 34", "git merge 34", "gh"] {
            assert_eq!(action_read(&words(script)), None, "{script}");
        }
    }

    #[test]
    fn a_put_of_the_merge_api_is_a_merge_of_the_change_request_it_names() {
        let merge = |name: &str| {
            Some(ChangeRequestAction {
                verb: ChangeRequestVerb::Merge,
                name: ChangeRequestName::Given(name.into()),
            })
        };
        for (script, expected) in [
            ("gh api -X PUT repos/o/r/pulls/34/merge", merge("34")),
            (
                "gh api --method PUT repos/o/r/pulls/34/merge -f merge_method=squash",
                merge("34"),
            ),
            ("gh api repos/o/r/pulls/34/merge --method=PUT", merge("34")),
            ("gh api -XPUT /repos/o/r/pulls/7/merge", merge("7")),
            ("gh api -X put repos/o/r/pulls/34/merge", merge("34")),
            ("gh api repos/o/r/pulls/34/merge", None),
            ("gh api -X GET repos/o/r/pulls/34/merge", None),
            ("gh api -X PUT repos/o/r/pulls/34", None),
            ("gh api -X PUT repos/o/r/pulls/34/merge/x", None),
            ("gh api -X PUT repos/o/r/pulls/abc/merge", None),
            ("gh api -X PUT repos/o/r/issues/34/labels", None),
        ] {
            assert_eq!(action_read(&words(script)), expected, "{script}");
        }
    }

    fn fake(dir: &Path, stdout: &str) -> GitHub {
        let path = dir.join("gh");
        crate::testutil::program_write(&path, format!("#!/bin/sh\ncat <<'EOF'\n{stdout}\nEOF\n"));
        GitHub::with_program(path)
    }

    #[test]
    fn only_a_merge_refused_for_a_conflict_is_said_to_be_conflicting() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("gh");
        let merge = |said: &str| {
            crate::testutil::program_write(
                &path,
                format!("#!/bin/sh\necho '{said}' >&2\nexit 1\n"),
            );
            GitHub::with_program(&path).change_request_merge(tmp.path(), 9, "abc")
        };
        for said in [
            "X Pull request o/r#9 is not mergeable: the merge commit cannot be cleanly created.",
            "GraphQL: Pull Request has merge conflicts (mergePullRequest)",
        ] {
            assert!(
                matches!(merge(said), Ok(Merge::Conflicting(e)) if e.to_string().contains(said)),
                "{said}"
            );
        }
        let policy = "is not mergeable: the base branch policy prohibits the merge.";
        assert!(merge(policy).unwrap_err().to_string().contains(policy));
    }

    #[test]
    fn a_files_address_is_its_blob_served_raw_at_the_commit() {
        let tmp = tempfile::tempdir().unwrap();
        let forge = fake(tmp.path(), r#"{"html_url":"https://github.com/o/r"}"#);
        assert_eq!(
            forge
                .file_url_get(tmp.path(), "abc123", "log in #2.png")
                .unwrap(),
            "https://github.com/o/r/blob/abc123/log%20in%20%232.png?raw=true"
        );
    }

    fn rules_fake(dir: &Path, files: &[(&str, Value)]) -> GitHub {
        for (name, json) in files {
            std::fs::write(dir.join(name), json.to_string()).unwrap();
        }
        let path = dir.join("gh");
        let script = r#"#!/bin/sh
if [ "$2" = --method ]; then echo "$4" > "DIR/sent-$3-to"; cat > "DIR/sent-$3"; exit 0; fi
case "$2" in
  */rulesets/7) cat DIR/ruleset;;
  --paginate) echo "[$(cat DIR/rules)]";;
  apps/github-actions) echo '{"id":99}';;
  */branches/main/protection) cat DIR/protection 2>/dev/null || { echo "gh: Branch not protected (HTTP 404)" >&2; exit 1; };;
  *) cat DIR/repository;;
esac
"#;
        let script = script.replace("DIR", &dir.to_string_lossy());
        crate::testutil::program_write(&path, script);
        GitHub::with_program(path)
    }

    fn sent(dir: &Path, method: &str) -> Option<(String, Value)> {
        let to = std::fs::read_to_string(dir.join(format!("sent-{method}-to"))).ok()?;
        let body = std::fs::read_to_string(dir.join(format!("sent-{method}"))).unwrap();
        Some((to.trim().into(), serde_json::from_str(&body).unwrap()))
    }

    fn sent_nothing(dir: &Path) -> bool {
        sent(dir, "PUT").is_none() && sent(dir, "POST").is_none()
    }

    fn ruleset() -> Value {
        json!({
            "id": 7, "name": "main", "target": "branch", "source_type": "Repository",
            "source": "o/r", "enforcement": "active", "node_id": "x", "_links": {},
            "created_at": "a", "updated_at": "b", "current_user_can_bypass": "never",
            "conditions": { "ref_name": { "include": ["~DEFAULT_BRANCH"], "exclude": ["refs/heads/old"] } },
            "bypass_actors": [{ "actor_id": 5, "actor_type": "RepositoryRole", "bypass_mode": "always" }],
            "rules": [
                { "type": "deletion" },
                { "type": "pull_request", "parameters": { "required_approving_review_count": 2, "new_setting": true } },
                { "type": "required_status_checks", "parameters": {
                    "strict_required_status_checks_policy": true,
                    "do_not_enforce_on_create": true,
                    "required_status_checks": [{ "context": "build", "integration_id": 15368 }]
                }}
            ]
        })
    }

    fn rules_of(ruleset: &Value) -> Value {
        let mut rules = ruleset["rules"].clone();
        for rule in rules.as_array_mut().unwrap() {
            rule["ruleset_id"] = json!(7);
            rule["ruleset_source_type"] = ruleset["source_type"].clone();
            rule["ruleset_source"] = ruleset["source"].clone();
        }
        rules
    }

    #[test]
    fn a_check_is_missing_when_neither_a_ruleset_nor_the_protection_requires_it() {
        let rules = rules_of(&ruleset());
        let classic = json!({ "required_status_checks": { "contexts": ["lint"] } });
        for (rules, protection, missing) in [
            (&rules, Some(&classic), &["test"][..]),
            (&rules, None, &["lint", "test"]),
            (&rules, Some(&json!({})), &["lint", "test"]),
            (&json!([]), Some(&classic), &["build", "test"]),
            (&json!([]), None, &["build", "lint", "test"]),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let mut files = vec![("rules", rules.clone())];
            files.extend(protection.map(|p| ("protection", p.clone())));
            let forge = rules_fake(tmp.path(), &files);
            let wanted = ["build", "lint", "test"];
            let got = forge.branch_checks_missing(tmp.path(), "main", &wanted);
            assert_eq!(got.unwrap(), missing);
        }
    }

    #[test]
    fn a_login_that_cannot_read_the_protection_sees_the_checks_a_ruleset_requires() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("gh");
        crate::testutil::program_write(&path, "#!/bin/sh\ncase \"$4\" in\n  */rules/branches/main*) echo '[[],[{\"type\":\"required_status_checks\",\"parameters\":{\"required_status_checks\":[{\"context\":\"a\"}]}}]]';;\n  *) echo 'gh: Not Found (HTTP 404)' >&2; exit 1;;\nesac\n");
        let forge = GitHub::with_program(path);
        let missing = |wanted: &[&str]| forge.branch_checks_missing(tmp.path(), "main", wanted);
        assert_eq!(missing(&["a"]).unwrap(), Vec::<String>::new());
        assert!(missing(&["a", "b"]).is_err());
    }

    #[test]
    fn checks_are_added_to_a_ruleset_that_keeps_every_other_setting() {
        let tmp = tempfile::tempdir().unwrap();
        let files = [("ruleset", ruleset()), ("rules", rules_of(&ruleset()))];
        let forge = rules_fake(tmp.path(), &files);
        let did = forge.branch_checks_require(tmp.path(), "main", &["One commit"]);
        let rule = "the ruleset \"main\"".to_string();
        assert_eq!(did.unwrap(), ChecksRequired::Added { rule });
        let (to, body) = sent(tmp.path(), "PUT").unwrap();
        assert_eq!(to, "repos/{owner}/{repo}/rulesets/7");
        assert_eq!(
            body,
            json!({
                "name": "main", "target": "branch", "enforcement": "active",
                "conditions": { "ref_name": { "include": ["~DEFAULT_BRANCH"], "exclude": ["refs/heads/old"] } },
                "bypass_actors": [{ "actor_id": 5, "actor_type": "RepositoryRole", "bypass_mode": "always" }],
                "rules": [
                    { "type": "deletion" },
                    { "type": "pull_request", "parameters": { "required_approving_review_count": 2, "new_setting": true } },
                    { "type": "required_status_checks", "parameters": {
                        "strict_required_status_checks_policy": true,
                        "do_not_enforce_on_create": true,
                        "required_status_checks": [
                            { "context": "build", "integration_id": 15368 },
                            { "context": "One commit", "integration_id": 99 }
                        ]
                    }}
                ]
            })
        );
        assert_eq!(sent(tmp.path(), "POST"), None);
    }

    #[test]
    fn a_ruleset_that_is_not_read_whole_or_not_about_this_branch_alone_is_left_as_it_is() {
        let without = |key: &str| {
            let mut ruleset = ruleset();
            ruleset.as_object_mut().unwrap().remove(key);
            ruleset
        };
        let with = |path: &str, value: Value| {
            let mut ruleset = ruleset();
            match ruleset.pointer_mut(path) {
                Some(at) => *at = value,
                None => ruleset[path.strip_prefix('/').unwrap()] = value,
            }
            ruleset
        };
        for (read, why) in [
            (without("bypass_actors"), "`bypass_actors`"),
            (without("conditions"), "`conditions`"),
            (with("/new", json!(1)), "does not know, `new`"),
            (
                with("/rules", json!([ruleset()["rules"][2]])),
                "without all of its rules",
            ),
            (
                with("/rules", json!([{ "parameters": {} }])),
                "cannot be read: missing field `type`",
            ),
            (
                with("/conditions/ref_name/include", json!(["~ALL"])),
                "other branches than main",
            ),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let files = [("ruleset", read), ("rules", rules_of(&ruleset()))];
            let forge = rules_fake(tmp.path(), &files);
            let did = forge.branch_checks_require(tmp.path(), "main", &["One commit"]);
            let ChecksRequired::ByHand { why: said } = did.unwrap() else {
                panic!("{why}");
            };
            assert!(said.contains(why), "{said}");
            assert!(sent_nothing(tmp.path()), "{why}");
        }
    }

    #[test]
    fn a_ruleset_of_the_organization_is_left_as_it_is() {
        let tmp = tempfile::tempdir().unwrap();
        let mut theirs = ruleset();
        theirs["source_type"] = json!("Organization");
        let forge = rules_fake(tmp.path(), &[("rules", rules_of(&theirs))]);
        let did = forge.branch_checks_require(tmp.path(), "main", &["One commit"]);
        assert!(matches!(did.unwrap(), ChecksRequired::ByHand { .. }));
        assert!(sent_nothing(tmp.path()));
    }

    #[test]
    fn checks_are_added_to_a_classic_protection_by_the_call_that_only_adds() {
        let tmp = tempfile::tempdir().unwrap();
        let protection = json!({ "required_status_checks": { "contexts": ["build"] } });
        let files = [("rules", json!([])), ("protection", protection)];
        let forge = rules_fake(tmp.path(), &files);
        let did = forge.branch_checks_require(tmp.path(), "main", &["a", "b"]);
        let rule = "the protection of main".to_string();
        assert_eq!(did.unwrap(), ChecksRequired::Added { rule });
        let to = "repos/{owner}/{repo}/branches/main/protection/required_status_checks/contexts";
        let body = json!({ "contexts": ["a", "b"] });
        assert_eq!(sent(tmp.path(), "POST"), Some((to.into(), body)));
        assert_eq!(sent(tmp.path(), "PUT"), None);
    }

    #[test]
    fn a_branch_with_no_rule_about_checks_gets_a_ruleset_and_any_other_rule_stays() {
        let other =
            json!([{ "type": "deletion", "ruleset_id": 7, "ruleset_source_type": "Repository" }]);
        for (rules, protection) in [
            (json!([]), None),
            (other, None),
            (
                json!([]),
                Some(json!({ "required_pull_request_reviews": {} })),
            ),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let mut files = vec![("rules", rules)];
            files.extend(protection.map(|p| ("protection", p)));
            let forge = rules_fake(tmp.path(), &files);
            let did = forge.branch_checks_require(tmp.path(), "main", &["a", "b"]);
            let rule = "the ruleset \"Required checks\"".to_string();
            assert_eq!(did.unwrap(), ChecksRequired::Created { rule });
            let body = json!({
                "name": "Required checks", "target": "branch", "enforcement": "active",
                "conditions": { "ref_name": { "include": ["~DEFAULT_BRANCH"], "exclude": [] } },
                "rules": [{ "type": "required_status_checks", "parameters": {
                    "strict_required_status_checks_policy": false,
                    "required_status_checks": [
                        { "context": "a", "integration_id": 99 },
                        { "context": "b", "integration_id": 99 }
                    ]
                }}]
            });
            let to = "repos/{owner}/{repo}/rulesets".to_string();
            assert_eq!(sent(tmp.path(), "POST"), Some((to, body)));
            assert_eq!(sent(tmp.path(), "PUT"), None);
        }
    }

    #[test]
    fn rules_the_forge_does_not_print_as_a_list_are_an_error() {
        for (said, why) in [
            ("nope", "invalid JSON"),
            ("{}", "not a list of pages"),
            ("[{}]", "not a list of pages"),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let err = fake(tmp.path(), said)
                .branch_checks_missing(tmp.path(), "main", &["a"])
                .unwrap_err();
            assert!(format!("{err:#}").contains(why), "{err:#}");
        }
    }

    #[test]
    fn a_remote_is_served_when_its_host_is_a_github_that_is_known() {
        let hosts = ["code.example.com".to_string()];
        let ssh = |alias: &str| (alias == "work").then(|| "github.com".to_string());
        let served = |address: &str| address_served(address, &hosts, &ssh).is_some();
        for address in [
            "https://github.com/o/r.git",
            "https://user:secret@GitHub.com:443/o/r",
            "git@github.com:o/r.git",
            "github.com:o/r",
            "ssh://git@ssh.github.com:443/o/r.git",
            "https://acme.ghe.com/o/r",
            "git@code.example.com:o/r.git",
            "git@work:o/r.git",
        ] {
            assert!(served(address), "{address}");
        }
        for address in [
            "https://gitlab.com/o/r.git",
            "https://gitlab.com/github.com/r.git",
            "https://github.com@gitlab.com/o/r",
            "https://notgithub.com/o/r",
            "https://work/o/r",
            "git@bitbucket.org:github.com/r.git",
            "/srv/github.com/r.git",
            "./github.com:r",
            "file:///srv/github.com/r.git",
            "",
        ] {
            assert!(!served(address), "{address}");
        }
    }

    #[test]
    fn a_remote_names_its_host_and_repository_and_nothing_else_goes_into_a_call() {
        let ssh = |alias: &str| (alias == "work").then(|| "ssh.github.com".to_string());
        let named = |address: &str| {
            let served = address_served(address, &[], &ssh).unwrap();
            let name = served.repository().map(str::to_string);
            (served.host, name)
        };
        for (address, host) in [
            ("https://github.com/o/r.x.git", "github.com"),
            ("https://user:secret@GitHub.com:443/o/r.x/", "github.com"),
            ("git@github.com:o/r.x.git", "github.com"),
            ("git@github.com:/o/r.x", "github.com"),
            ("ssh://git@ssh.github.com:443/o/r.x.git", "github.com"),
            ("work:o/r.x", "github.com"),
            ("https://acme.ghe.com/o/r.x", "acme.ghe.com"),
        ] {
            assert_eq!(
                named(address),
                (host.into(), Some("o/r.x".into())),
                "{address}"
            );
        }
        for path in [
            "", "o", "o/", "o/r/x", "o/..", "o/r?x=1", "o/{repo}", "o/r x",
        ] {
            assert_eq!(
                named(&format!("https://github.com/{path}")).1,
                None,
                "{path}"
            );
        }
    }

    fn origin_fake(dir: &Path, changed: &str, origin: &str) -> GitHub {
        let path = dir.join("gh");
        let script = format!(
            r#"#!/bin/sh
case "$*" in
  "api repos/{{owner}}/{{repo}}") echo '{{"html_url":"https://{changed}"}}';;
  "api --hostname github.com repos/o/r") echo '{{"html_url":"https://{origin}"}}';;
  *) echo 'gh: Not Found (HTTP 404)' >&2; exit 1;;
esac
"#
        );
        crate::testutil::program_write(&path, script);
        GitHub::with_program(path)
    }

    #[test]
    fn origin_is_the_repository_that_is_changed_when_the_forge_gives_both_one_address() {
        const HTTPS: Option<&str> = Some("https://github.com/o/r.git");
        for (changed, origin) in [
            ("github.com/o/r", "github.com/o/r"),
            ("github.com/O/R", "github.com/o/r"),
            ("github.com/new/name", "github.com/new/name"),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let forge = origin_fake(tmp.path(), changed, origin);
            assert_eq!(forge.origin_problem(tmp.path(), HTTPS), None, "{changed}");
        }
        for (changed, address, said) in [
            (
                "github.com/up/stream",
                HTTPS,
                &[
                    "for github.com/up/stream",
                    "`origin` is github.com/o/r.",
                    "`gh repo set-default github.com/o/r`",
                ][..],
            ),
            (
                "code.example.com/o/r",
                HTTPS,
                &[
                    "for code.example.com/o/r",
                    "`origin` is github.com/o/r.",
                    "with `GH_HOST=github.com`",
                ],
            ),
            (
                "github.com/o/r",
                None,
                &["for github.com/o/r", "no remote `origin`"],
            ),
            (
                "github.com/o/r",
                Some("https://gitlab.com/o/r"),
                &["not on GitHub"],
            ),
            (
                "github.com/o/r",
                Some("https://me:secret@github.com/o"),
                &["names no repository"],
            ),
            (
                "github.com/o/r",
                Some("https://github.com/o/gone"),
                &["Not Found"],
            ),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let forge = origin_fake(tmp.path(), changed, "github.com/o/r");
            let problem = forge.origin_problem(tmp.path(), address).unwrap();
            for part in said {
                assert!(problem.contains(part), "{part}: {problem}");
            }
            assert!(!problem.contains("secret"), "{problem}");
        }
    }

    #[test]
    fn the_hosts_gh_has_a_login_for_are_the_keys_of_its_file() {
        let text = "github.com:\n    user: a\ncode.example.com:\n    user: b\n";
        assert_eq!(hosts_read(text), ["github.com", "code.example.com"]);
        assert_eq!(hosts_read("nope"), Vec::<String>::new());
    }

    #[test]
    fn a_gh_that_is_missing_or_has_no_login_is_said_to_need_setting_up() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("gh");
        let get = || GitHub::with_program(&path).default_branch_get(tmp.path());
        let missing = get().unwrap_err();
        assert!(missing.downcast_ref::<NotSetUp>().is_some(), "{missing:#}");
        assert!(missing.to_string().contains("install it"), "{missing:#}");
        for (code, set_up) in [(4, false), (1, true)] {
            let script = format!("#!/bin/sh\necho no >&2\nexit {code}\n");
            crate::testutil::program_write(&path, script);
            let err = get().unwrap_err();
            assert_eq!(err.downcast_ref::<NotSetUp>().is_none(), set_up, "{err:#}");
        }
    }

    #[test]
    fn a_repository_is_named_with_its_host_and_owner_or_the_name_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let forge = fake(tmp.path(), r#"{"html_url":"https://code.example.com/o/r"}"#);
        let name = forge.repository_name_get(tmp.path()).unwrap();
        assert_eq!(name, "code.example.com/o/r");
        let forge = fake(tmp.path(), r#"{"message":"moved"}"#);
        assert!(forge.repository_name_get(tmp.path()).is_err());
    }

    #[test]
    fn a_repository_is_private_only_when_the_forge_says_so() {
        let tmp = tempfile::tempdir().unwrap();
        for (said, private) in [
            (r#"{"private": true, "visibility": "private"}"#, Some(true)),
            (r#"{"private": true}"#, Some(true)),
            (
                r#"{"private": true, "visibility": "internal"}"#,
                Some(false),
            ),
            (r#"{"private": false, "visibility": "public"}"#, Some(false)),
            (r#"{"visibility": "private"}"#, None),
            ("", None),
        ] {
            let read = fake(tmp.path(), said).repository_is_private(tmp.path());
            assert_eq!(read.ok(), private, "{said}");
        }
    }

    #[test]
    fn a_merge_queue_is_there_when_the_forge_names_one() {
        for (queue, there) in [(json!({ "id": "x" }), true), (Value::Null, false)] {
            let tmp = tempfile::tempdir().unwrap();
            let said = json!({ "data": { "repository": { "mergeQueue": queue } } });
            let forge = fake(tmp.path(), &said.to_string());
            assert_eq!(forge.merge_queue_exists(tmp.path(), "main").unwrap(), there);
        }
        let tmp = tempfile::tempdir().unwrap();
        let forge = fake(tmp.path(), r#"{"data":{"repository":null}}"#);
        assert!(forge.merge_queue_exists(tmp.path(), "main").is_err());
    }

    #[test]
    fn a_unit_is_read_with_its_label_names() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(
            tmp.path(),
            r#"{"number":7,"title":"t","body":"b","labels":[{"name":"a"},{"name":"b"}],"author_association":"MEMBER","html_url":"https://github.com/o/r/issues/7"}"#,
        );
        let unit = gh.unit_get(tmp.path(), 7).unwrap();
        assert_eq!(
            unit,
            Unit {
                number: 7,
                title: "t".into(),
                body: "b".into(),
                labels: vec!["a".into(), "b".into()],
                milestone: None,
                native_type: None,
                from_team: true,
                url: "https://github.com/o/r/issues/7".into(),
                closed: false,
            }
        );
    }

    #[test]
    fn a_unit_is_closed_when_the_forge_says_so() {
        for (state, closed) in [("open", false), ("closed", true)] {
            let tmp = tempfile::tempdir().unwrap();
            let gh = fake(
                tmp.path(),
                &format!(r#"{{"number":7,"title":"t","labels":[],"state":"{state}"}}"#),
            );
            assert_eq!(gh.unit_get(tmp.path(), 7).unwrap().closed, closed);
        }
    }

    #[test]
    fn a_units_comments_are_read_across_pages_with_their_author_and_time() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(
            tmp.path(),
            r#"[[{"id":31,"user":{"login":"ann"},"created_at":"2026-11-05T10:00:00Z","updated_at":"2026-11-06T09:30:00Z","body":"Both runs passed.","author_association":"OWNER"}],
                [{"id":32,"user":{"login":"zed"},"created_at":"2026-11-06T09:30:00Z","body":"me too","author_association":"NONE"}]]"#,
        );
        let comments = gh.unit_comments_list(tmp.path(), 7).unwrap();
        assert_eq!(
            comments,
            [
                Comment {
                    id: 31,
                    author: "ann".into(),
                    at: 1_793_872_800,
                    changed_at: 1_793_957_400,
                    body: "Both runs passed.".into(),
                    from_team: true,
                },
                Comment {
                    id: 32,
                    author: "zed".into(),
                    at: 1_793_957_400,
                    changed_at: 1_793_957_400,
                    body: "me too".into(),
                    from_team: false,
                },
            ]
        );
    }

    #[test]
    fn a_comment_without_a_time_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(
            tmp.path(),
            r#"[[{"id":31,"user":{"login":"ann"},"body":"b","author_association":"OWNER"}]]"#,
        );
        let err = gh.unit_comments_list(tmp.path(), 7).unwrap_err();
        assert!(
            format!("{err:#}").contains("comment has no time"),
            "{err:#}"
        );
    }

    #[test]
    fn open_units_are_listed_across_pages_without_change_requests() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(
            tmp.path(),
            r#"[[{"number":1,"title":"a","labels":[],"author_association":"NONE"},
                 {"number":2,"title":"pr","labels":[],"pull_request":{}}],
                [{"number":3,"title":"c","labels":[],"author_association":"OWNER"}]]"#,
        );
        let units = gh.unit_list(tmp.path()).unwrap();
        let seen: Vec<_> = units.iter().map(|u| (u.number, u.from_team)).collect();
        assert_eq!(seen, [(1, false), (3, true)]);
    }

    #[test]
    fn only_a_unit_closed_as_not_planned_is_dismissed() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(
            tmp.path(),
            r#"[[{"number":1,"labels":[],"state_reason":"completed"},
                 {"number":2,"labels":[],"state_reason":"not_planned","pull_request":{}},
                 {"number":3,"labels":[],"state_reason":"duplicate"}],
                [{"number":4,"labels":[],"state_reason":"not_planned"},{"number":5,"labels":[],"state_reason":null}]]"#,
        );
        let units = gh.unit_dismissed_list(tmp.path()).unwrap();
        let seen: Vec<_> = units.iter().map(|u| u.number).collect();
        assert_eq!(seen, [4]);
    }

    #[test]
    fn what_became_of_the_units_is_read_across_pages() {
        let tmp = tempfile::tempdir().unwrap();
        let page = |nodes: &str| {
            format!(r#"{{"data":{{"repository":{{"issues":{{"nodes":[{nodes}]}}}}}}}}"#)
        };
        let node = |state: &str, reason: &str| {
            format!(
                r#"{{"createdAt":"2026-11-06T21:20:00Z","authorAssociation":"OWNER","state":"{state}","stateReason":{reason},"labels":{{"nodes":[{{"name":"type:fix"}}]}}}}"#
            )
        };
        let pages = format!(
            "[{},{}]",
            page(&[node("OPEN", "null"), node("CLOSED", r#""COMPLETED""#)].join(",")),
            page(
                &[
                    node("CLOSED", r#""NOT_PLANNED""#),
                    node("CLOSED", r#""DUPLICATE""#)
                ]
                .join(",")
            )
        );
        let units = fake(tmp.path(), &pages)
            .unit_filed_list(tmp.path(), 0)
            .unwrap();
        assert_eq!(
            units[0],
            Filed {
                at: 1_794_000_000,
                from_team: true,
                labels: vec!["type:fix".into()],
                closed: None,
            }
        );
        let closed: Vec<_> = units[1..].iter().map(|u| u.closed).collect();
        let dismissed = Some(Closed::Dismissed);
        assert_eq!(closed, [Some(Closed::Done), dismissed, dismissed]);
        let silent = fake(tmp.path(), r#"[{"data":{"repository":null}}]"#);
        assert!(silent.unit_filed_list(tmp.path(), 0).is_err());
    }

    #[test]
    fn an_empty_list_of_units_is_asked_for_again() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("gh");
        let seen = tmp.path().join("seen");
        crate::testutil::program_write(&path, format!(
                "#!/bin/sh\nif [ -e {seen} ]; then echo '[[{{\"number\":1,\"title\":\"a\",\"labels\":[]}}]]'; else touch {seen}; echo '[]'; fi\n",
                seen = seen.display()
            ));
        let mut gh = GitHub::with_program(path);
        gh.retry_delay = Duration::ZERO;
        let units = gh.unit_list(tmp.path()).unwrap();
        assert_eq!(units.len(), 1);
    }

    #[test]
    fn a_commit_the_forge_does_not_have_came_from_no_change_request_and_a_silent_forge_is_an_error()
    {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("gh");
        let ask = |says: &str| {
            let text = format!("#!/bin/sh\necho 'gh: {says}' >&2; exit 1\n");
            crate::testutil::program_write(&path, text);
            let mut gh = GitHub::with_program(path.clone());
            gh.retry_delay = Duration::ZERO;
            gh.change_request_by_commit(tmp.path(), "abc")
        };
        let answer = ask("No commit found for SHA: abc (HTTP 422)");
        assert!(answer.unwrap().is_none());
        assert!(ask("Server Error (HTTP 502)").is_err());
        assert!(ask("Not Found (HTTP 404)").is_err());
    }

    #[test]
    fn an_answer_that_is_not_a_list_of_pages_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let mut gh = fake(tmp.path(), r#"{"message":"Bad gateway"}"#);
        gh.retry_delay = Duration::ZERO;
        let err = gh.unit_list(tmp.path()).unwrap_err();
        assert!(format!("{err:#}").contains("not a list of pages"));
    }

    #[test]
    fn a_field_ns_needs_and_does_not_get_is_an_error_that_names_it() {
        type Ask = fn(&GitHub, &Path) -> Result<()>;
        let unit: Ask = |gh, at| gh.unit_get(at, 7).map(drop);
        let units: Ask = |gh, at| gh.unit_list(at).map(drop);
        let comments: Ask = |gh, at| gh.unit_comments_list(at, 7).map(drop);
        let filed: Ask = |gh, at| gh.unit_filed_list(at, 0).map(drop);
        let blockers: Ask = |gh, at| gh.unit_blockers_list(at, 7).map(drop);
        let labels: Ask = |gh, at| gh.labels_list(at).map(drop);
        let milestones: Ask = |gh, at| gh.milestones_list(at).map(drop);
        let types: Ask = |gh, at| gh.unit_types_list(at).map(drop);
        let own: Ask = |gh, at| gh.change_request_own_list(at, "ns/7").map(drop);
        let checks: Ask = |gh, at| gh.change_request_checks_get(at, 9).map(drop);
        let missing: Ask = |gh, at| gh.branch_checks_missing(at, "main", &["a"]).map(drop);
        let queue: Ask = |gh, at| gh.merge_queue_exists(at, "main").map(drop);
        let found: Ask = |gh, at| {
            let name = ChangeRequestName::CurrentBranch;
            gh.change_request_find(at, &name).map(drop)
        };
        for (ask, said, field) in [
            (unit, r#"{"labels":[]}"#, "number"),
            (unit, r#"{"number":7}"#, "labels"),
            (unit, r#"{"number":7,"labels":[{}]}"#, "name"),
            (units, r#"[[{"number":7}]]"#, "labels"),
            (
                comments,
                r#"[[{"created_at":"2026-11-05T10:00:00Z"}]]"#,
                "id",
            ),
            (
                filed,
                r#"[{"data":{"repository":{"issues":{"nodes":[{"createdAt":"2026-11-05T10:00:00Z"}]}}}}]"#,
                "state",
            ),
            (blockers, r#"[[{"state":"open"}]]"#, "number"),
            (blockers, r#"[[{"number":4}]]"#, "state"),
            (labels, "[{}]", "name"),
            (milestones, "[[{}]]", "title"),
            (types, "[{}]", "name"),
            (own, r#"[{"number":9,"state":"OPEN"}]"#, "isCrossRepository"),
            (
                own,
                r#"[{"state":"OPEN","isCrossRepository":false}]"#,
                "number",
            ),
            (checks, r#"[{"name":"ci"}]"#, "bucket"),
            (checks, r#"[{"bucket":"pass"}]"#, "name"),
            (missing, "[[{}]]", "type"),
            (
                missing,
                r#"[[{"type":"required_status_checks","parameters":{"required_status_checks":[{}]}}]]"#,
                "context",
            ),
            (queue, r#"{"data":{"repository":{}}}"#, "mergeQueue"),
            (
                found,
                r#"{"headRefName":"x","isCrossRepository":false}"#,
                "labels",
            ),
            (
                found,
                r#"{"headRefName":"x","labels":[]}"#,
                "isCrossRepository",
            ),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let gh = flaky(tmp.path(), 0, "", said);
            let err = format!("{:#}", ask(&gh, tmp.path()).unwrap_err());
            assert!(
                err.contains(&format!("missing field `{field}`")),
                "{said}: {err}"
            );
            assert_eq!(calls(tmp.path()), 1, "{said} is not asked for again");
        }
    }

    #[test]
    fn what_decides_a_merge_is_an_error_when_the_forge_leaves_a_field_out() {
        const SCRIPT: &str = r#"#!/bin/sh
case "$*" in
  "pr checks"*) echo '[{"name":"ci","bucket":"pass"}]';;
  "pr view"*) echo '{"url":"https://github.com/o/r/pull/9","headRefOid":"abc"}';;
  "run list"*) echo 'RUNS';;
  "api user") echo '{"login":"me"}';;
  *pullRequest*) echo '[{"data":{"repository":{"pullRequest":{"author":{"login":"me"},"commits":{"nodes":[{"commit":{"authors":{"nodes":[AUTHOR]},"committer":null}}]}}}}}]';;
  *collaborators*) echo '[[WRITER]]';;
  *reviews*) echo '[[REVIEW]]';;
esac
"#;
        const RUNS: &str =
            r#"[{"databaseId":1,"status":"completed","workflowName":"CI","conclusion":"success"}]"#;
        const WRITER: &str = r#"{"login":"ann","type":"User","permissions":{"push":true}}"#;
        const AUTHOR: &str = r#"{"user":{"login":"zed"}}"#;
        const REVIEW: &str = r#"{"user":{"login":"ann"},"state":"APPROVED","commit_id":"abc"}"#;
        let place = ChangeRequestPlace {
            name: ChangeRequestName::CurrentBranch,
            repository: None,
        };
        let ask = |without: &str| {
            let answer = |whole: &str| {
                let mut value: Value = serde_json::from_str(whole).unwrap();
                let fields = if value.is_array() { "/0" } else { "" };
                let fields = value.pointer_mut(fields).and_then(Value::as_object_mut);
                fields.unwrap().remove(without);
                value.to_string()
            };
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("gh");
            let script = SCRIPT
                .replace("RUNS", &answer(RUNS))
                .replace("WRITER", &answer(WRITER))
                .replace("AUTHOR", &answer(AUTHOR))
                .replace("REVIEW", &answer(REVIEW));
            crate::testutil::program_write(&path, script);
            let gh = GitHub::with_program(&path);
            gh.change_request_checks_list(tmp.path(), &place, Local::now())?;
            gh.change_request_approvals_get(tmp.path(), 9, "abc")
        };
        assert_eq!(ask("nothing").unwrap(), approvals(&["ann"], 1));
        for field in [
            "databaseId",
            "status",
            "workflowName",
            "login",
            "type",
            "user",
            "state",
        ] {
            let err = format!("{:#}", ask(field).unwrap_err());
            assert!(err.contains(&format!("missing field `{field}`")), "{err}");
        }
    }

    #[test]
    fn a_protection_that_does_not_name_its_checks_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let protection = json!({ "required_status_checks": { "strict": true } });
        let files = [("rules", json!([])), ("protection", protection)];
        let forge = rules_fake(tmp.path(), &files);
        let err = forge.branch_checks_missing(tmp.path(), "main", &["a"]);
        let err = format!("{:#}", err.unwrap_err());
        assert!(err.contains("missing field `contexts`"), "{err}");
    }

    #[test]
    fn what_the_forge_may_leave_out_of_a_unit_and_its_comments_stops_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let bare = r#"{"number":7,"labels":[],"body":null,"milestone":null,"type":null}"#;
        let unit = fake(tmp.path(), bare).unit_get(tmp.path(), 7).unwrap();
        assert_eq!(
            unit,
            Unit {
                number: 7,
                title: String::new(),
                body: String::new(),
                labels: Vec::new(),
                milestone: None,
                native_type: None,
                from_team: false,
                url: String::new(),
                closed: false,
            }
        );
        let bare = r#"[[{"id":31,"user":null,"created_at":"2026-11-05T10:00:00Z"}]]"#;
        let comments = fake(tmp.path(), bare).unit_comments_list(tmp.path(), 7);
        assert_eq!(
            comments.unwrap(),
            [Comment {
                id: 31,
                author: String::new(),
                at: 1_793_872_800,
                changed_at: 1_793_872_800,
                body: String::new(),
                from_team: false,
            }]
        );
    }

    #[test]
    fn the_enabled_native_types_of_an_organization_are_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(
            tmp.path(),
            r#"[{"name":"Bug","is_enabled":true},{"name":"Feature"},{"name":"Old","is_enabled":false}]"#,
        );
        assert_eq!(gh.unit_types_list(tmp.path()).unwrap(), ["Bug", "Feature"]);
    }

    #[test]
    fn a_repository_of_a_user_has_no_native_types_and_another_failure_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let ask = |says: &str| {
            let text = format!("#!/bin/sh\necho 'gh: {says}' >&2; exit 1\n");
            let path = tmp.path().join("gh");
            crate::testutil::program_write(&path, text);
            GitHub::with_program(path).unit_types_list(tmp.path())
        };
        assert_eq!(ask("Not Found (HTTP 404)").unwrap(), Vec::<String>::new());
        assert!(ask("Forbidden (HTTP 403)").is_err());
    }

    #[test]
    fn a_list_of_native_types_that_is_not_a_list_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(tmp.path(), r#"{"message":"Not Found"}"#);
        assert!(gh.unit_types_list(tmp.path()).is_err());
    }

    #[test]
    fn a_unit_type_is_set_with_a_patch_of_its_name() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("gh");
        let log = tmp.path().join("log");
        crate::testutil::program_write(
            &path,
            format!("#!/bin/sh\necho \"$@\" > \"{}\"\n", log.display()),
        );
        GitHub::with_program(path)
            .unit_type_set(tmp.path(), 7, "Bug")
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(log).unwrap().trim(),
            "api --method PATCH repos/{owner}/{repo}/issues/7 -f type=Bug"
        );
    }

    #[test]
    fn only_the_open_blockers_of_a_unit_are_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(
            tmp.path(),
            r#"[[{"number":4,"state":"open"},{"number":5,"state":"closed"}],[{"number":6,"state":"open"}]]"#,
        );
        assert_eq!(gh.unit_blockers_list(tmp.path(), 1).unwrap(), [4, 6]);
    }

    fn blocker_fake(dir: &Path, post: &str) -> GitHub {
        let path = dir.join("gh");
        let log = dir.join("gh.log");
        crate::testutil::program_write(&path, format!(
                "#!/bin/sh\necho \"$@\" >> {}\ncase \"$*\" in\n*POST*) {post};;\n*) echo '{{\"id\":555}}';;\nesac\n",
                log.display()
            ));
        GitHub::with_program(path)
    }

    #[test]
    fn a_blocker_is_recorded_by_its_id_not_its_number() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = blocker_fake(tmp.path(), "exit 0");
        gh.unit_blocker_add(tmp.path(), 1, 4).unwrap();
        let log = std::fs::read_to_string(tmp.path().join("gh.log")).unwrap();
        assert!(log.contains("api repos/{owner}/{repo}/issues/4\n"), "{log}");
        assert!(
            log.contains("api --method POST repos/{owner}/{repo}/issues/1/dependencies/blocked_by -F issue_id=555"),
            "{log}"
        );
    }

    #[test]
    fn a_blocker_that_is_already_recorded_is_fine() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = blocker_fake(
            tmp.path(),
            "echo 'Dependency already exists (HTTP 422)' >&2; exit 1",
        );
        gh.unit_blocker_add(tmp.path(), 1, 4).unwrap();
    }

    #[test]
    fn a_blocker_the_forge_refuses_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = blocker_fake(tmp.path(), "echo 'HTTP 404' >&2; exit 1");
        assert!(gh.unit_blocker_add(tmp.path(), 1, 4).is_err());
    }

    fn parent_fake(dir: &Path, post: &str) -> GitHub {
        let path = dir.join("gh");
        let log = dir.join("gh.log");
        crate::testutil::program_write(
            &path,
            format!(
                r#"#!/bin/sh
echo "$@" >> "{log}"
case "$*" in
*"--method POST"*) {post};;
*issues/9/parent) echo '{{"number":4}}';;
*) echo '{{"id":900}}';;
esac
"#,
                log = log.display()
            ),
        );
        GitHub::with_program(path)
    }

    #[test]
    fn a_parent_is_given_its_child_by_id_not_number() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = parent_fake(tmp.path(), "exit 0");
        gh.unit_parent_set(tmp.path(), 9, 4).unwrap();
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("gh.log")).unwrap(),
            "api repos/{owner}/{repo}/issues/9\n\
             api --method POST repos/{owner}/{repo}/issues/4/sub_issues -F sub_issue_id=900\n"
        );
    }

    #[test]
    fn a_refused_parent_is_fine_only_when_it_is_the_parent_already() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = parent_fake(tmp.path(), "echo 'HTTP 422' >&2; exit 1");
        gh.unit_parent_set(tmp.path(), 9, 4).unwrap();
        let err = gh.unit_parent_set(tmp.path(), 9, 5).unwrap_err();
        assert!(format!("{err:#}").contains("HTTP 422"), "{err:#}");
    }

    #[test]
    fn a_branch_with_no_change_request_gives_none() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(tmp.path(), "[]");
        assert_eq!(gh.change_request_get(tmp.path(), "ns/u1").unwrap(), None);
    }

    #[test]
    fn a_merged_change_request_is_read() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(
            tmp.path(),
            r#"[{"number":9,"url":"u","state":"MERGED","isCrossRepository":false}]"#,
        );
        let pr = gh.change_request_get(tmp.path(), "ns/u1").unwrap().unwrap();
        assert_eq!(pr.number, 9);
        assert_eq!(pr.state, ChangeState::Merged);
        assert_eq!(pr.merged_at, None);
        assert_eq!(pr.merged_as, None);
    }

    #[test]
    fn the_change_requests_of_a_fork_are_not_the_repositorys_own() {
        let tmp = tempfile::tempdir().unwrap();
        let pr = |number: u64, state: &str, from_fork: bool| {
            format!(
                r#"{{"number":{number},"url":"u","state":"{state}","isCrossRepository":{from_fork}}}"#
            )
        };
        let list = [
            pr(5, "OPEN", true),
            pr(4, "MERGED", true),
            pr(3, "CLOSED", false),
            pr(2, "MERGED", false),
        ];
        let gh = fake(tmp.path(), &format!("[{}]", list.join(",")));
        let own = gh.change_request_own_list(tmp.path(), "ns/1").unwrap();
        let of: Vec<_> = own.iter().map(|cr| (cr.number, &cr.state)).collect();
        assert_eq!(of, [(3, &ChangeState::Closed), (2, &ChangeState::Merged)]);
        let newest = gh.change_request_get(tmp.path(), "ns/1").unwrap();
        assert_eq!(newest.unwrap().number, 3);

        let gh = fake(tmp.path(), &format!("[{}]", list[..2].join(",")));
        assert_eq!(gh.change_request_get(tmp.path(), "ns/1").unwrap(), None);

        let full = vec![pr(5, "CLOSED", true); 1000];
        let gh = fake(tmp.path(), &format!("[{}]", full.join(",")));
        let err = gh.change_request_get(tmp.path(), "ns/1").unwrap_err();
        assert!(err.to_string().contains("is not known"), "{err:#}");
    }

    #[test]
    fn when_a_change_request_merged_and_as_which_commit_is_read() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(
            tmp.path(),
            r#"[{"number":9,"url":"u","state":"MERGED","mergedAt":"2026-11-06T12:00:00Z","mergeCommit":{"oid":"abc"},"isCrossRepository":false}]"#,
        );
        let pr = gh.change_request_get(tmp.path(), "ns/u1").unwrap().unwrap();
        assert_eq!(pr.merged_at, Some(1_793_966_400));
        assert_eq!(pr.merged_as.as_deref(), Some("abc"));
    }

    fn flaky(dir: &Path, failures: u32, said: &str, stdout: &str) -> GitHub {
        let path = dir.join("gh");
        let calls = dir.join("calls");
        crate::testutil::program_write(&path, format!(
                "#!/bin/sh\necho x >> '{calls}'\n[ $(wc -l < '{calls}') -le {failures} ] && {{ echo '{said}' >&2; exit 1; }}\ncat <<'EOF'\n{stdout}\nEOF\n",
                calls = calls.display()
            ));
        let mut gh = GitHub::with_program(path);
        gh.retry_delay = Duration::ZERO;
        gh
    }

    const DOWN: &str = "error connecting to api.github.com";

    fn calls(dir: &Path) -> usize {
        std::fs::read_to_string(dir.join("calls"))
            .unwrap()
            .lines()
            .count()
    }

    #[test]
    fn a_read_that_fails_is_tried_again() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = flaky(tmp.path(), 2, DOWN, "[]");
        assert_eq!(gh.change_request_get(tmp.path(), "ns/u1").unwrap(), None);
        assert_eq!(calls(tmp.path()), 3);
    }

    #[test]
    fn a_call_that_keeps_failing_gives_up_with_its_error() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = flaky(tmp.path(), 99, DOWN, "");
        let err = gh
            .unit_labels_set(tmp.path(), 7, &["a".into()], &[])
            .unwrap_err();
        assert!(format!("{err:#}").contains(DOWN), "{err:#}");
        assert_eq!(calls(tmp.path()), retry::ATTEMPTS as usize);
    }

    fn checks_of(checks: &[(&str, &str, &str)]) -> Checks {
        let tmp = tempfile::tempdir().unwrap();
        let json: Vec<Value> = checks
            .iter()
            .map(|(name, bucket, state)| serde_json::json!({"name": name, "bucket": bucket, "state": state}))
            .collect();
        let gh = fake(tmp.path(), &Value::from(json).to_string());
        gh.change_request_checks_get(tmp.path(), 9).unwrap()
    }

    #[test]
    fn a_check_that_failed_is_the_codes_failure() {
        assert_eq!(
            checks_of(&[("lint", "pass", "SUCCESS"), ("test", "fail", "FAILURE")]),
            Checks::Failed(vec!["test".into()])
        );
    }

    #[test]
    fn checks_cancelled_timed_out_or_never_started_are_cis_failure() {
        assert_eq!(
            checks_of(&[
                ("e2e", "cancel", "CANCELLED"),
                ("slow", "fail", "TIMED_OUT"),
                ("boot", "pending", "STARTUP_FAILURE"),
                ("lint", "pass", "SUCCESS"),
            ]),
            Checks::Infra(vec!["e2e".into(), "slow".into(), "boot".into()])
        );
    }

    #[test]
    fn a_failure_of_the_code_beside_one_of_ci_is_the_codes_failure() {
        assert_eq!(
            checks_of(&[("e2e", "cancel", "CANCELLED"), ("test", "fail", "FAILURE")]),
            Checks::Failed(vec!["e2e".into(), "test".into()])
        );
    }

    #[test]
    fn a_failed_check_waits_for_the_checks_still_running() {
        assert_eq!(
            checks_of(&[
                ("test", "fail", "FAILURE"),
                ("e2e", "pending", "IN_PROGRESS")
            ]),
            Checks::Pending
        );
    }

    #[test]
    fn a_rerun_reruns_the_failed_jobs_of_each_run_with_a_failed_check_once() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("gh");
        let checks = r#"[{"name":"a","bucket":"fail","state":"FAILURE","link":"https://github.com/o/r/actions/runs/11/job/1"},
{"name":"b","bucket":"cancel","state":"CANCELLED","link":"https://github.com/o/r/actions/runs/11/job/2"},
{"name":"c","bucket":"pending","state":"STARTUP_FAILURE","link":"https://github.com/o/r/actions/runs/22/job/3"},
{"name":"d","bucket":"pass","state":"SUCCESS","link":"https://github.com/o/r/actions/runs/33/job/4"},
{"name":"e","bucket":"fail","state":"ERROR","link":"https://ci.example.com/build/5"}]"#;
        crate::testutil::program_write(&path, format!(
                "#!/bin/sh\necho \"$@\" >> '{}'\ncase \"$1\" in\npr) cat <<'EOF'\n{checks}\nEOF\n;;\nesac\n",
                tmp.path().join("args").display()
            ));
        let gh = GitHub::with_program(path);
        assert_eq!(
            gh.change_request_checks_rerun(tmp.path(), 9).unwrap(),
            Rerun::Started
        );
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("args")).unwrap(),
            "pr checks 9 --json name,bucket,state,link\nrun rerun 11 --failed\nrun rerun 22 --failed\n"
        );
    }

    #[test]
    fn the_output_of_failed_checks_is_the_failed_log_of_each_run_the_code_failed() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("gh");
        let checks = r#"[{"name":"a","bucket":"fail","state":"FAILURE","link":"https://github.com/o/r/actions/runs/11/job/1"},
{"name":"b","bucket":"fail","state":"FAILURE","link":"https://github.com/o/r/actions/runs/11/job/2"},
{"name":"c","bucket":"cancel","state":"CANCELLED","link":"https://github.com/o/r/actions/runs/22/job/3"},
{"name":"d","bucket":"fail","state":"ERROR","link":"https://ci.example.com/build/5"}]"#;
        crate::testutil::program_write(&path, format!(
                "#!/bin/sh\necho \"$@\" >> '{}'\ncase \"$1\" in\npr) cat <<'EOF'\n{checks}\nEOF\n;;\nrun) echo \"log of $3\";;\nesac\n",
                tmp.path().join("args").display()
            ));
        let gh = GitHub::with_program(path);
        assert_eq!(
            gh.change_request_checks_output(tmp.path(), 9).unwrap(),
            "log of 11\n"
        );
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("args")).unwrap(),
            "pr checks 9 --json name,bucket,state,link\nrun view 11 --log-failed\n"
        );
    }

    #[test]
    fn checks_gh_cannot_read_have_no_output() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(tmp.path(), "not json");
        assert_eq!(gh.change_request_checks_output(tmp.path(), 9).unwrap(), "");
    }

    #[test]
    fn a_rerun_of_failed_checks_outside_github_actions_reruns_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(
            tmp.path(),
            r#"[{"name":"e","bucket":"fail","state":"ERROR","link":"https://ci.example.com/build/5"},
{"name":"f","bucket":"fail","state":"FAILURE","link":"https://github.com/o/r/actions/runs/x1/job/6"}]"#,
        );
        assert_eq!(
            gh.change_request_checks_rerun(tmp.path(), 9).unwrap(),
            Rerun::Nothing
        );
    }

    #[test]
    fn a_rerun_of_checks_gh_cannot_read_reruns_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(tmp.path(), "not json");
        assert_eq!(
            gh.change_request_checks_rerun(tmp.path(), 9).unwrap(),
            Rerun::Nothing
        );
    }

    #[test]
    fn a_merge_names_the_head_commit_it_may_merge() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("gh");
        crate::testutil::program_write(
            &path,
            format!(
                "#!/bin/sh\necho \"$@\" > '{}'\n",
                tmp.path().join("args").display()
            ),
        );
        let gh = GitHub::with_program(path);
        gh.change_request_merge(tmp.path(), 9, "abc123").unwrap();
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("args"))
                .unwrap()
                .trim(),
            "pr merge 9 --squash --match-head-commit abc123"
        );
    }

    fn approvals_of(authors: Value, reviews: &[(&str, &str, &str)]) -> ApprovalsGiven {
        let tmp = tempfile::tempdir().unwrap();
        let person = |login: &str, kind: &str, push: bool| json!({"login": login, "type": kind, "permissions": {"push": push}});
        let writers = [
            person("me", "User", true),
            person("opener", "User", true),
            person("ann", "User", true),
            person("Bob", "User", true),
            person("reader", "User", false),
            person("robot[bot]", "Bot", true),
        ];
        let reviews: Vec<Value> = reviews
            .iter()
            .map(|(by, state, at)| json!({"user": {"login": by}, "state": state, "commit_id": at}))
            .collect();
        let paged = |list: &[Value]| {
            let (first, rest) = list.split_at(list.len().min(1));
            json!([first, rest]).to_string()
        };
        let made = |commits: Value| json!({"data": {"repository": {"pullRequest": {"author": {"login": "Opener"}, "commits": {"nodes": commits}}}}});
        let answers = [
            ("user", json!({"login": "Me"}).to_string()),
            (
                "made",
                json!([
                    made(json!([])),
                    made(json!([{"commit": {"authors": {"nodes": authors}, "committer": null}}]))
                ])
                .to_string(),
            ),
            ("reviews", paged(&reviews)),
            ("collaborators", paged(&writers)),
        ];
        for (name, answer) in answers {
            std::fs::write(tmp.path().join(name), answer).unwrap();
        }
        let path = tmp.path().join("gh");
        let script = r#"#!/bin/sh
for a in "$@"; do last=$a; done
case "$last" in
  user) cat DIR/user;;
  *pullRequest*) cat DIR/made;;
  */pulls/9/reviews[?]*) cat DIR/reviews;;
  */collaborators[?]*) cat DIR/collaborators;;
  *) exit 1;;
esac
"#;
        crate::testutil::program_write(&path, script.replace("DIR", &tmp.path().to_string_lossy()));
        GitHub::with_program(&path)
            .change_request_approvals_get(tmp.path(), 9, "head")
            .unwrap()
    }

    fn approvals(by: &[&str], able: usize) -> ApprovalsGiven {
        let by = by.iter().map(ToString::to_string).collect();
        ApprovalsGiven { by, able }
    }

    #[test]
    fn only_people_who_may_write_and_did_not_make_the_change_approve_it() {
        let everyone = ["me", "opener", "ann", "bob", "reader", "robot[bot]", "zed"];
        let all: Vec<_> = everyone.map(|by| (by, "APPROVED", "head")).into();
        assert_eq!(approvals_of(json!([]), &all), approvals(&["ann", "Bob"], 2));
        assert_eq!(
            approvals_of(json!([{"user": null}, {"user": {"login": "Ann"}}]), &all),
            approvals(&["Bob"], 1)
        );
    }

    #[test]
    fn an_approval_counts_once_for_the_commit_it_was_given_on_while_it_stands() {
        for (reviews, by) in [
            (
                &[("ann", "APPROVED", "head"), ("ann", "APPROVED", "head")][..],
                &["ann"][..],
            ),
            (
                &[("ann", "APPROVED", "before"), ("bob", "APPROVED", "head")],
                &["Bob"],
            ),
            (
                &[("ann", "APPROVED", "before"), ("ann", "APPROVED", "head")],
                &["ann"],
            ),
            (
                &[("ann", "APPROVED", "head"), ("ann", "COMMENTED", "head")],
                &["ann"],
            ),
            (
                &[
                    ("ann", "APPROVED", "head"),
                    ("ann", "CHANGES_REQUESTED", "head"),
                ],
                &[],
            ),
            (&[("ann", "DISMISSED", "head")], &[]),
            (&[], &[]),
        ] {
            assert_eq!(
                approvals_of(json!([]), reviews),
                approvals(by, 2),
                "{reviews:?}"
            );
        }
    }

    #[test]
    fn opening_and_merging_a_change_request_are_not_repeated() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = flaky(tmp.path(), 99, DOWN, "");
        gh.change_request_merge(tmp.path(), 9, "abc").unwrap_err();
        assert_eq!(calls(tmp.path()), 1);
        let branches = Branches {
            head: "ns/u1",
            base: Some("main"),
        };
        gh.change_request_create(tmp.path(), &branches, 7, "t", "b", &[])
            .unwrap_err();
        assert_eq!(calls(tmp.path()), 2);
    }

    #[test]
    fn only_a_failure_that_can_pass_is_tried_again() {
        for (said, repeated) in [
            ("gh: Not Found (HTTP 404)", false),
            ("GraphQL: user does not have the correct permissions", false),
            ("something nobody has seen", false),
            ("gh: Bad Gateway (HTTP 502)", true),
            ("gh: API rate limit exceeded (HTTP 429)", true),
            ("dial tcp: lookup api.github.com: no such host", true),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let gh = flaky(tmp.path(), 99, said, "");
            gh.unit_get(tmp.path(), 7).unwrap_err();
            let expected = if repeated {
                retry::ATTEMPTS as usize
            } else {
                1
            };
            assert_eq!(calls(tmp.path()), expected, "{said}");
        }
    }

    #[test]
    fn a_unit_comment_is_added_whole() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("gh");
        let said = tmp.path().join("said");
        crate::testutil::program_write(
            &path,
            format!(
                "#!/bin/sh\nfor a in \"$@\"; do printf '[%s]' \"$a\" >> '{}'; done\n",
                said.display()
            ),
        );
        GitHub::with_program(path)
            .unit_comment_add(tmp.path(), 7, "line one\nline two")
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(said).unwrap(),
            "[issue][comment][7][--body][line one\nline two]"
        );
    }

    #[test]
    fn a_comment_is_replaced_whole_where_it_stands() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("gh");
        let said = tmp.path().join("said");
        crate::testutil::program_write(
            &path,
            format!(
                "#!/bin/sh\nfor a in \"$@\"; do printf '[%s]' \"$a\" >> '{}'; done\n",
                said.display()
            ),
        );
        GitHub::with_program(path)
            .unit_comment_set(tmp.path(), 31, "@line one\nline two")
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(said).unwrap(),
            "[api][--method][PATCH][repos/{owner}/{repo}/issues/comments/31][--raw-field][body=@line one\nline two]"
        );
    }
}
