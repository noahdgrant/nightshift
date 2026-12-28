use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Local, TimeDelta};
use serde_json::{json, Value};
use yaml_rust2::{Yaml, YamlLoader};

use super::{
    Address, ApprovalsGiven, CameFrom, ChangeRequest, ChangeRequestAction, ChangeRequestName,
    ChangeRequestPlace, ChangeRequestSeen, ChangeRequestVerb, ChangeState, Checks, ChecksRequired,
    ChecksStand, Closed, Comment, Filed, Forge, HeadAndLabels, Label, Merge, MergeAsked, MergeRead,
    MergeTarget, MergeWhen, NotSetUp, Rerun, Unit,
};
use crate::containment::Guarded;
use crate::vcs::Committed;
use crate::{config, retry};

/// What `gh`, or the forge through it, says when it will not merge a change request because it
/// conflicts with its base branch.
const CONFLICTING: [&str; 2] = [
    "the merge commit cannot be cleanly created",
    "Pull Request has merge conflicts",
];

/// What `gh` says when a call failed for a reason that can pass: the network, the forge having a
/// bad moment, or a rate limit. Any other error is permanent, or unknown, and is not repeated.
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

/// How long after a change request changed its first check may still be on its way, as long as
/// `ship` waits for one by default.
const CHECKS_START: TimeDelta = TimeDelta::seconds(300);

/// How `gh` exits when it has no login for the host.
const NO_LOGIN: i32 = 4;

/// The name of the ruleset made for a branch that has no rule about checks.
const RULESET: &str = "Required checks";

/// The error of a `gh` that did not start.
fn not_run(e: std::io::Error) -> anyhow::Error {
    if e.kind() == std::io::ErrorKind::NotFound {
        return NotSetUp("gh, which ns reaches GitHub with, is not installed; install it from https://cli.github.com and run `gh auth login`".into()).into();
    }
    anyhow::Error::new(e).context("cannot run gh")
}

/// The hosts, besides GitHub's own, that `gh` takes for an Enterprise server: the one `GH_HOST`
/// names, and those it has a login for.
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

/// The hosts named in `text`, the file in which `gh` keeps its logins.
fn hosts_read(text: &str) -> Vec<String> {
    let documents = YamlLoader::load_from_str(text).unwrap_or_default();
    let hosts = documents.first().and_then(Yaml::as_hash).into_iter();
    hosts
        .flat_map(|hosts| hosts.keys().filter_map(Yaml::as_str))
        .map(str::to_string)
        .collect()
}

/// The host that `ssh` connects to for `alias`, which the user's settings of `ssh` may name.
fn ssh_host(alias: &str) -> Option<String> {
    let out = Command::new("ssh")
        .args(["-G", "--", alias])
        .output()
        .ok()?;
    let settings = String::from_utf8_lossy(&out.stdout).into_owned();
    let host = settings.lines().find_map(|l| l.strip_prefix("hostname "));
    host.map(str::to_string)
}

/// Where on GitHub a remote is.
#[derive(Debug, PartialEq, Eq)]
struct Served {
    /// The host `gh` knows it by.
    host: String,
    /// The part of its address after the host.
    path: String,
}

impl Served {
    /// Its `owner/name`; `None` when the path is something else, and must not go into a call.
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

/// Where the remote `address` is, when its host is GitHub's or one of `hosts`. `ssh` gives the host
/// an alias stands for; it is asked only about an address that goes by SSH and is not known
/// otherwise.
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

/// The address of the repository in `info`, what GitHub says of it, without the scheme: its host,
/// owner and name, as `gh repo set-default` takes them.
fn repository_address(info: &Value) -> Result<String> {
    let url = info["html_url"]
        .as_str()
        .context("the forge did not give the repository's address")?;
    let address = url.split_once("://").map_or(url, |(_, rest)| rest);
    Ok(address.trim_end_matches('/').to_string())
}

pub struct GitHub {
    program: OsString,
    /// How long to wait before the second attempt of a call. Each later wait is twice as long.
    retry_delay: Duration,
    /// The token of the account named in the config, got once when the first call needs it.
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

    /// The token `gh` should use: the login of the account the config names. None when a
    /// `GH_TOKEN` is already set, which wins, or when the config names no account.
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

    /// Runs `gh args` in `repo` and returns its stdout, trying again when it fails. For calls
    /// that are safe to repeat: reads, and writes that leave the same result when made twice. Only a
    /// transient failure is repeated.
    fn gh(&self, repo: &Path, args: &[&str]) -> Result<String> {
        retry::retry(
            self.retry_delay,
            || self.gh_once(repo, args),
            |r| retry::error_says(r, &TRANSIENT),
        )
    }

    /// The id of unit `number`, by which a relationship names it. It is not its number.
    fn unit_id_get(&self, repo: &Path, number: u64) -> Result<u64> {
        let json = self.gh(
            repo,
            &["api", &format!("repos/{{owner}}/{{repo}}/issues/{number}")],
        )?;
        let v: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        v["id"].as_u64().context("gh did not give the unit's id")
    }

    /// The number of the parent of unit `number`. An error when it has none.
    fn unit_parent_get(&self, repo: &Path, number: u64) -> Result<u64> {
        let json = self.gh(
            repo,
            &[
                "api",
                &format!("repos/{{owner}}/{{repo}}/issues/{number}/parent"),
            ],
        )?;
        let v: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        v["number"]
            .as_u64()
            .context("gh did not give the parent's number")
    }

    /// Lists the issues in `state` once, `open` or `closed`, as the forge answered.
    fn issues_list_once(&self, repo: &Path, state: &str) -> Result<Vec<Value>> {
        let json = self.gh(
            repo,
            &[
                "api",
                "--paginate",
                "--slurp",
                &format!("repos/{{owner}}/{{repo}}/issues?state={state}&per_page=100"),
            ],
        )?;
        let pages: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        Ok(pages
            .as_array()
            .filter(|pages| pages.iter().all(Value::is_array))
            .context("gh printed something that is not a list of pages")?
            .iter()
            .flat_map(|page| page.as_array().into_iter().flatten())
            // The forge lists change requests among its issues.
            .filter(|v| v.get("pull_request").is_none())
            .cloned()
            .collect())
    }

    /// Every entry of the list at `endpoint`, across its pages.
    fn pages_get(&self, repo: &Path, endpoint: &str) -> Result<Vec<Value>> {
        let endpoint = format!("{endpoint}?per_page=100");
        let json = self.gh(repo, &["api", "--paginate", "--slurp", &endpoint])?;
        let pages: Vec<Vec<Value>> = serde_json::from_str(&json)
            .context("gh printed something that is not a list of pages")?;
        Ok(pages.into_iter().flatten().collect())
    }

    /// The accounts that made change request `number`, in lower case: the one that opened it, and the
    /// author, each co-author and the committer of every commit of it. One whose address belongs to no
    /// account is left out.
    fn change_request_authors_list(&self, repo: &Path, number: u64) -> Result<Vec<String>> {
        // The other API names no co-author.
        const QUERY: &str = "query=query($owner:String!,$name:String!,$number:Int!,$endCursor:String){repository(owner:$owner,name:$name){pullRequest(number:$number){author{login} commits(first:100,after:$endCursor){pageInfo{hasNextPage endCursor} nodes{commit{authors(first:100){nodes{user{login}}} committer{user{login}}}}}}}}";
        let number = format!("number={number}");
        let mut args = vec!["api", "graphql", "--paginate", "--slurp"];
        args.extend(["-F", "owner={owner}", "-F", "name={repo}", "-F", &number]);
        args.extend(["-f", QUERY]);
        let pages: Vec<Value> = serde_json::from_str(&self.gh(repo, &args)?)
            .context("gh printed something that is not a list of pages")?;
        let mut logins = Vec::new();
        for page in &pages {
            let found = &page["data"]["repository"]["pullRequest"];
            let opener = found["author"]["login"].as_str();
            logins.push(opener.context("the forge did not say who opened the change request")?);
            let commits = found["commits"]["nodes"].as_array();
            for commit in commits.context("the forge did not list the change request's commits")? {
                let commit = &commit["commit"];
                let authors = commit["authors"]["nodes"].as_array();
                let authors = authors.context("the forge did not say who wrote a commit")?;
                logins.extend(authors.iter().filter_map(|a| a["user"]["login"].as_str()));
                logins.extend(commit["committer"]["user"]["login"].as_str());
            }
        }
        anyhow::ensure!(
            !logins.is_empty(),
            "the forge did not say who made the change request"
        );
        Ok(logins.iter().map(|l| l.to_lowercase()).collect())
    }

    /// Runs `gh args` in `repo` once and returns its stdout.
    fn gh_once(&self, repo: &Path, args: &[&str]) -> Result<String> {
        let mut cmd = self.command(repo, args)?;
        self.output(args, cmd.output())
    }

    /// What GitHub says of the repository that `gh` takes `repo` for.
    fn repository_get(&self, repo: &Path) -> Result<Value> {
        let json = self.gh(repo, &["api", "repos/{owner}/{repo}"])?;
        serde_json::from_str(&json).context("gh printed invalid JSON")
    }

    /// The present address of the repository at `origin`: GitHub answers for an old name with the
    /// repository that had it.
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
        let info = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        repository_address(&info)
    }

    /// Calls the forge's API at `endpoint` once with `body`, by `method`.
    fn api_send(&self, repo: &Path, method: &str, endpoint: &str, body: &Value) -> Result<String> {
        let args = ["api", "--method", method, endpoint, "--input", "-"];
        let mut child = self
            .command(repo, &args)?
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(not_run)?;
        let mut stdin = child.stdin.take().context("gh has no stdin")?;
        // A `gh` that ends without reading it says why, and that is the error to report.
        let _ = stdin.write_all(body.to_string().as_bytes());
        drop(stdin);
        self.output(&args, child.wait_with_output())
    }

    fn command(&self, repo: &Path, args: &[&str]) -> Result<Command> {
        let mut cmd = Command::new(&self.program);
        cmd.args(args).current_dir(repo);
        if let Some(token) = self.token()? {
            cmd.env("GH_TOKEN", token);
        }
        Ok(cmd)
    }

    fn output(&self, args: &[&str], ran: std::io::Result<Output>) -> Result<String> {
        let out = ran.map_err(not_run)?;
        if !out.status.success() {
            let said = String::from_utf8_lossy(&out.stderr);
            let said = format!("gh {} failed: {}", args.join(" "), said.trim());
            if out.status.code() == Some(NO_LOGIN) {
                return Err(NotSetUp(said).into());
            }
            bail!(said);
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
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
        let v: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        let login = v["login"].as_str().context("gh did not name the login")?;
        if let Some(account) = config::github_account()? {
            if account != login {
                bail!("the forge sees {login} but the config names {account}");
            }
        }
        Ok(login.to_string())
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
        let v: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        let repository = v["data"]["repository"].as_object();
        let queue = repository
            .and_then(|r| r.get("mergeQueue"))
            .context("the forge did not say whether there is a merge queue")?;
        Ok(!queue.is_null())
    }

    fn repository_name_get(&self, repo: &Path) -> Result<String> {
        repository_address(&self.repository_get(repo)?)
    }

    /// An internal repository is private to GitHub, and all of the enterprise reads it.
    fn repository_is_private(&self, repo: &Path) -> Result<bool> {
        let info = self.repository_get(repo)?;
        let private = info["private"]
            .as_bool()
            .context("the forge did not say whether the repository is private")?;
        Ok(private && info["visibility"].as_str().is_none_or(|v| v == "private"))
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
        let info = self.repository_get(repo)?;
        let branch = info["default_branch"]
            .as_str()
            .context("the forge did not name the default branch")?;
        Ok(branch.to_string())
    }

    /// Looks in the active rulesets first: anyone who can read the repository can read those, but
    /// only an administrator can read the classic protection.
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
            .map(|name| name.to_string())
            .collect();
        if !missing.is_empty() {
            if let Protection::Requires(names) = self.protection_get(repo, branch)? {
                missing.retain(|name| lacks(&names, name));
            }
        }
        Ok(missing)
    }

    /// Adds to the rule about checks the branch has: to a ruleset, whose update replaces its list of
    /// rules, by sending back all that was read, or to the classic protection, by the call that only
    /// adds. With neither it makes a ruleset of its own, which leaves any other rule as it is.
    fn branch_checks_require(
        &self,
        repo: &Path,
        branch: &str,
        checks: &[&str],
    ) -> Result<ChecksRequired> {
        let rules = self.branch_rules_list(repo, branch)?;
        let mut left = None;
        for rule in rules.iter().filter(|r| r["type"] == CHECKS_RULE) {
            match self.ruleset_find(repo, rule, branch, &rules)? {
                Ok((endpoint, ruleset)) => {
                    let required = self.checks_bound(repo, checks)?;
                    let body = ruleset_with(&ruleset, required);
                    self.api_send(repo, "PUT", &endpoint, &body)?;
                    let rule = format!("the ruleset {}", ruleset["name"]);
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
        let v: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        Ok(v.as_array()
            .context("gh did not print a list of labels")?
            .iter()
            .filter_map(|l| {
                Some(Label {
                    name: l["name"].as_str()?.to_string(),
                    description: l["description"].as_str().unwrap_or_default().to_string(),
                })
            })
            .collect())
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
        let pages: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        Ok(pages
            .as_array()
            .context("gh printed something that is not a list of pages")?
            .iter()
            .flat_map(|page| page.as_array().into_iter().flatten())
            .filter_map(|m| m["title"].as_str().map(str::to_string))
            .collect())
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
        let v: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        // The forge numbers both alike and answers for either here.
        if v.get("pull_request").is_some() {
            bail!("{number} is a change request, not a unit");
        }
        unit_from(&v)
    }

    fn unit_types_list(&self, repo: &Path) -> Result<Vec<String>> {
        // Only an organization with types turned on answers; a user-owned repository is a 404.
        let json = self.gh(repo, &["api", "orgs/{owner}/issue-types"])?;
        let v: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        Ok(v.as_array()
            .context("gh did not print a list of types")?
            .iter()
            .filter(|t| t["is_enabled"] != false)
            .filter_map(|t| t["name"].as_str().map(str::to_string))
            .collect())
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
        let pages: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        pages
            .as_array()
            .filter(|pages| pages.iter().all(Value::is_array))
            .context("gh printed something that is not a list of pages")?
            .iter()
            .flat_map(|page| page.as_array().into_iter().flatten())
            .map(|c| {
                let time = |field: &str| {
                    let time = chrono::DateTime::parse_from_rfc3339(c[field].as_str()?).ok()?;
                    Some(time.timestamp())
                };
                let at = time("created_at").context("comment has no time")?;
                Ok(Comment {
                    id: c["id"].as_u64().context("comment has no id")?,
                    author: text(&c["user"]["login"]),
                    at,
                    changed_at: time("updated_at").unwrap_or(at),
                    body: text(&c["body"]),
                    from_team: team(&c["author_association"]),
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
        // `@me` is the account `gh` runs as, which `gh` takes from `GH_TOKEN`.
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
        // `gh` prints the new unit's address, which ends with its number.
        out.trim()
            .rsplit('/')
            .next()
            .and_then(|n| n.parse().ok())
            .with_context(|| format!("gh did not print the new unit's address: {}", out.trim()))
    }

    fn unit_list(&self, repo: &Path) -> Result<Vec<Unit>> {
        // The forge has been seen answering with an empty list for a repository that has open
        // units, so an empty list is asked for again before it is believed.
        retry::retry(
            self.retry_delay,
            || self.issues_list_once(repo, "open"),
            |r| match r {
                Ok(units) if units.is_empty() => Some("gh listed no units".into()),
                _ => retry::error_says(r, &["not a list of pages"]),
            },
        )?
        .iter()
        .map(unit_from)
        .collect()
    }

    fn unit_dismissed_list(&self, repo: &Path) -> Result<Vec<Unit>> {
        // Not by a search, whose index lags behind and leaves out what is past its first thousand.
        retry::retry(
            self.retry_delay,
            || self.issues_list_once(repo, "closed"),
            |r| retry::error_says(r, &["not a list of pages"]),
        )?
        .iter()
        .filter(|v| v["state_reason"] == "not_planned")
        .map(unit_from)
        .collect()
    }

    fn unit_filed_list(&self, repo: &Path, since: i64) -> Result<Vec<Filed>> {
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
        let pages: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        let pages = pages.as_array().context("gh printed no list of pages")?;
        let mut filed = Vec::new();
        for page in pages {
            let issues = page["data"]["repository"]["issues"]["nodes"]
                .as_array()
                .context("the forge did not list the units")?;
            for issue in issues {
                filed.push(filed_from(issue)?);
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
        let pages: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        Ok(pages
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|page| page.as_array().into_iter().flatten())
            .filter(|v| v["state"] == "open")
            .filter_map(|v| v["number"].as_u64())
            .collect())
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
        let found: Value =
            serde_json::from_str(&self.gh(dir, &args)?).context("gh printed invalid JSON")?;
        let url = text(&found["url"]);
        let (repository, _) = url
            .rsplit_once("/pull/")
            .context("gh did not give the change request's address")?;
        let head = found["headRefOid"]
            .as_str()
            .context("gh did not give the change request's commit")?;
        let named = |kinds: &[Kind]| -> Vec<String> {
            let these = checks.iter().filter(|c| kinds.contains(&kind(c)));
            these.map(|c| text(&c["name"])).collect()
        };
        let mut unfinished = named(&[Kind::Pending]);
        let mut failed = named(&[Kind::Failed, Kind::Infra]);
        let mut unapproved = Vec::new();
        let any = [Kind::Pending, Kind::Failed, Kind::Infra, Kind::Fine];
        let (pending, listed) = (runs_of(&checks, &[Kind::Pending]), runs_of(&checks, &any));
        let runs = self.runs_list(dir, repository, head)?;
        for run in &runs {
            let id = run["databaseId"].to_string();
            let name = text(&run["workflowName"]);
            if run["status"] != "completed" {
                if !pending.contains(&id.as_str()) {
                    unfinished.push(name);
                }
            } else if !listed.contains(&id.as_str()) && !replaced(run, &runs) {
                match run["conclusion"].as_str() {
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
        Ok(checks.iter().map(|c| text(&c["name"])).collect())
    }

    fn change_request_action_sure(&self, dir: &Path, words: &[String]) -> bool {
        match sure_read(words) {
            None => false,
            Some(Named::Close) => true,
            // `gh` takes the repository of this variable before the one of `dir`.
            Some(_) if std::env::var_os("GH_REPO").is_some_and(|v| !v.is_empty()) => false,
            Some(Named::MergeHere) => true,
            Some(Named::MergeIn(repository)) => self
                .repository_name_get(dir)
                .is_ok_and(|here| here.eq_ignore_ascii_case(repository)),
        }
    }

    fn change_request_find(&self, dir: &Path, name: &ChangeRequestName) -> Result<HeadAndLabels> {
        let mut args = vec!["pr", "view"];
        if let ChangeRequestName::Given(name) = name {
            args.push(name);
        }
        args.extend(["--json", "headRefName,labels,isCrossRepository"]);
        let json = self.gh(dir, &args)?;
        let v: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        Ok(head_and_labels(&v))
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
        let v: Value =
            serde_json::from_str(&self.gh(dir, &args)?).context("gh printed invalid JSON")?;
        let said = |key: &str| {
            let text = v[key].as_str().filter(|text| !text.is_empty());
            text.map(str::to_string)
                .with_context(|| format!("gh did not give the change request's {key}"))
        };
        let url = said("url")?;
        let at = PullAddress::parse(&url)?;
        Ok(ChangeRequestSeen {
            repository: format!("{}/{}/{}", at.host, at.owner, at.name),
            url,
            head: head_and_labels(&v),
            commit: said("headRefOid")?,
            base: said("baseRefName")?,
            files: v["changedFiles"]
                .as_u64()
                .context("gh did not say how many files the change request changes")?,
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
            declared += &format!(",$d{i}:String!,$f{i}:String!");
            asked += &format!(
                " d{i}:object(expression:$d{i}){{...on Tree{{entries{{name mode}}}}}} f{i}:object(expression:$f{i}){{...on Blob{{text isTruncated}}}}"
            );
        }
        field("query", &format!(
            "query($owner:String!,$name:String!,$base:String!{declared}){{repository(owner:$owner,name:$name){{base:ref(qualifiedName:$base){{name}}{asked}}}}}"
        ));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let v: Value =
            serde_json::from_str(&self.gh(dir, &args)?).context("gh printed invalid JSON")?;
        let found = &v["data"]["repository"];
        anyhow::ensure!(
            found["base"]["name"].is_string(),
            "the forge does not have the base branch"
        );
        files
            .iter()
            .enumerate()
            .map(|(i, file)| committed_from(file, &found[format!("d{i}")], &found[format!("f{i}")]))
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
        let pages: Vec<Vec<Value>> = serde_json::from_str(&self.gh(dir, &args)?)
            .context("gh printed something that is not a list of pages")?;
        let files: Vec<Value> = pages.into_iter().flatten().collect();
        // The forge lists no more than 3000.
        anyhow::ensure!(
            files.len() as u64 == seen.files,
            "the forge lists {} of the {} files the change request changes",
            files.len(),
            seen.files
        );
        let mut paths = Vec::new();
        for file in &files {
            let path = file["filename"].as_str();
            paths.push(
                path.context("the forge did not name a changed file")?
                    .to_string(),
            );
            paths.extend(file["previous_filename"].as_str().map(str::to_string));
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
                "number,url,title,body,state,headRefOid,mergedAt,mergeCommit,isCrossRepository",
            ],
        )?;
        let v: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        let listed = v
            .as_array()
            .context("gh did not print a list of change requests")?;
        let own: Vec<ChangeRequest> = listed
            .iter()
            // Also true of one whose fork was deleted.
            .filter(|pr| pr["isCrossRepository"] == false)
            .map(|pr| {
                Ok(ChangeRequest {
                    number: pr["number"]
                        .as_u64()
                        .context("change request has no number")?,
                    url: text(&pr["url"]),
                    title: text(&pr["title"]),
                    body: text(&pr["body"]),
                    state: match pr["state"].as_str() {
                        Some("OPEN") => ChangeState::Open,
                        Some("MERGED") => ChangeState::Merged,
                        Some("CLOSED") => ChangeState::Closed,
                        other => bail!("unknown change request state {other:?}"),
                    },
                    head: text(&pr["headRefOid"]),
                    merged_at: pr["mergedAt"]
                        .as_str()
                        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                        .map(|t| t.timestamp()),
                    merged_as: pr["mergeCommit"]["oid"].as_str().map(String::from),
                })
            })
            .collect::<Result<_>>()?;
        if own.is_empty() && listed.len() >= LISTED_MAX {
            bail!("the newest {LISTED_MAX} change requests from a branch {branch} are all of forks, so whether the repository has one of its own is not known");
        }
        Ok(own)
    }

    fn change_request_by_commit(&self, repo: &Path, commit: &str) -> Result<Option<CameFrom>> {
        let path = format!("repos/{{owner}}/{{repo}}/commits/{commit}/pulls");
        let said = self.gh(repo, &["api", &path]);
        // A commit the forge does not have came from none of its change requests.
        if retry::error_says(&said, &["no commit found"]).is_some() {
            return Ok(None);
        }
        let v: Value = serde_json::from_str(&said?).context("gh printed invalid JSON")?;
        let found = v
            .as_array()
            .context("gh did not print a list of change requests")?;
        Ok(found
            .iter()
            .find(|pr| pr["merged_at"].is_string())
            .map(|pr| CameFrom {
                // The name of a fork's branch is whatever its owner chose. A deleted fork is `null`.
                branch: (pr["head"]["repo"]["full_name"] == pr["base"]["repo"]["full_name"])
                    .then(|| text(&pr["head"]["ref"])),
                body: text(&pr["body"]),
            }))
    }

    fn change_request_create(
        &self,
        repo: &Path,
        branch: &str,
        unit: u64,
        title: &str,
        body: &str,
        labels: &[String],
    ) -> Result<ChangeRequest> {
        let body = format!("{body}\n\nCloses #{unit}\n");
        let mut args = vec![
            "pr", "create", "--head", branch, "--title", title, "--body", &body,
        ];
        for label in labels {
            args.extend(["--label", label]);
        }
        // Not repeated: a call that did succeed but reported an error would open a second one.
        self.gh_once(repo, &args)?;
        self.change_request_get(repo, branch)?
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
        let info = self.repository_get(repo)?;
        let home = info["html_url"]
            .as_str()
            .context("the forge did not give the repository's address")?;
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
                .map(|c| text(&c["name"]))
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
            // A skipped check is fine but did not pass, so it is not named.
            Checks::Passed(
                checks
                    .iter()
                    .filter(|c| c["bucket"].as_str() == Some("pass"))
                    .map(|c| text(&c["name"]))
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
        let found = self.pages_get(repo, "repos/{owner}/{repo}/collaborators")?;
        Ok(found
            .iter()
            .filter(|who| who["type"] == "User" && who["permissions"]["push"] == true)
            .map(|who| text(&who["login"]))
            .filter(|login| !login.is_empty() && !login.eq_ignore_ascii_case(&own))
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
        let reviews = self.pages_get(repo, &reviews)?;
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

/// The type of the rule of a ruleset that requires checks.
const CHECKS_RULE: &str = "required_status_checks";
/// How a ruleset names the default branch.
const DEFAULT_BRANCH: &str = "~DEFAULT_BRANCH";

/// The classic protection of a branch.
enum Protection {
    None,
    /// It has one, with status checks turned off.
    RequiresNothing,
    /// It requires the checks of these names.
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
        let v: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        let checks = &v["required_status_checks"];
        if !checks.is_object() {
            return Ok(Protection::RequiresNothing);
        }
        let names = checks["contexts"].as_array().into_iter().flatten();
        Ok(Protection::Requires(names.map(text).collect()))
    }

    /// `checks` as a ruleset lists them, each accepted only from GitHub Actions, which runs the
    /// workflows: a status of the same name that anything else reports does not count. The id of
    /// Actions is asked for, since an Enterprise server has one of its own.
    fn checks_bound(&self, repo: &Path, checks: &[&str]) -> Result<Vec<Value>> {
        let json = self.gh(repo, &["api", "apps/github-actions"])?;
        let app: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        let id = app["id"]
            .as_u64()
            .context("the forge did not give the id of GitHub Actions")?;
        Ok(checks
            .iter()
            .map(|name| json!({ "context": name, "integration_id": id }))
            .collect())
    }

    /// The active rules of every ruleset that applies to `branch`.
    fn branch_rules_list(&self, repo: &Path, branch: &str) -> Result<Vec<Value>> {
        let endpoint = format!("repos/{{owner}}/{{repo}}/rules/branches/{branch}?per_page=100");
        let json = self.gh(repo, &["api", "--paginate", "--slurp", &endpoint])?;
        let pages: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        let pages = pages
            .as_array()
            .filter(|pages| pages.iter().all(Value::is_array))
            .context("gh printed something that is not a list of pages of rules")?;
        Ok(pages
            .iter()
            .flat_map(|page| page.as_array().into_iter().flatten())
            .cloned()
            .collect())
    }

    /// The ruleset that holds `rule`, one of the `rules` of `branch`, and its endpoint, or why `ns`
    /// must not change it.
    fn ruleset_find(
        &self,
        repo: &Path,
        rule: &Value,
        branch: &str,
        rules: &[Value],
    ) -> Result<std::result::Result<(String, Value), String>> {
        if rule["ruleset_source_type"] != "Repository" {
            return Ok(Err(format!(
                "the ruleset that requires checks belongs to {}, not to this repository",
                rule["ruleset_source"]
            )));
        }
        let id = rule["ruleset_id"]
            .as_u64()
            .context("the forge did not say which ruleset a rule is of")?;
        let endpoint = format!("repos/{{owner}}/{{repo}}/rulesets/{id}");
        let json = self.gh(repo, &["api", &endpoint])?;
        let ruleset: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        let of_it: Vec<&Value> = rules
            .iter()
            .filter(|r| r["ruleset_id"] == rule["ruleset_id"])
            .collect();
        Ok(match ruleset_problem(&ruleset, branch, &of_it) {
            Some(why) => Err(format!("the ruleset {} {why}", ruleset["name"])),
            None => Ok((endpoint, ruleset)),
        })
    }
}

/// The settings of a ruleset that an update sends, all of them as they were read.
const RULESET_SETTINGS: [&str; 6] = [
    "name",
    "target",
    "enforcement",
    "bypass_actors",
    "conditions",
    "rules",
];
/// What else the forge says of a ruleset, none of it a setting.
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

/// Why `ns` must not update `ruleset`, as the end of a sentence about it: a setting is missing from
/// what was read or unknown, so an update might drop it, or it is about more than `branch`.
/// `rules` are those the forge lists of it for the branch.
fn ruleset_problem(ruleset: &Value, branch: &str, rules: &[&Value]) -> Option<String> {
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
    let have = ruleset["rules"].as_array().map_or(&[][..], |r| r);
    if rules
        .iter()
        .any(|r| !have.iter().any(|h| h["type"] == r["type"]))
    {
        return Some("was read without all of its rules".into());
    }
    let checks: Vec<&Value> = have.iter().filter(|r| r["type"] == CHECKS_RULE).collect();
    if checks.len() != 1 || !checks[0]["parameters"][CHECKS_RULE].is_array() {
        return Some("does not hold one list of required checks".into());
    }
    let ours = [DEFAULT_BRANCH.to_string(), format!("refs/heads/{branch}")];
    let include = ruleset["conditions"]["ref_name"]["include"].as_array();
    let only_ours =
        include.is_some_and(|names| names.iter().all(|n| ours.iter().any(|o| n == o.as_str())));
    (!only_ours).then(|| format!("is about other branches than {branch} too"))
}

/// What to send to have `ruleset` require `checks` as well: every setting as it was read.
fn ruleset_with(ruleset: &Value, checks: Vec<Value>) -> Value {
    let mut body: serde_json::Map<String, Value> = RULESET_SETTINGS
        .iter()
        .map(|key| (key.to_string(), ruleset[*key].clone()))
        .collect();
    let rule = body["rules"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|r| r["type"] == CHECKS_RULE);
    if let Some(list) = rule.and_then(|r| r["parameters"][CHECKS_RULE].as_array_mut()) {
        list.extend(checks);
    }
    Value::Object(body)
}

/// The names of the checks `rule` requires; none for a rule about something else.
fn contexts(rule: &Value) -> Vec<String> {
    if rule["type"] != CHECKS_RULE {
        return Vec::new();
    }
    let list = rule["parameters"][CHECKS_RULE]
        .as_array()
        .into_iter()
        .flatten();
    list.map(|c| text(&c["context"])).collect()
}

impl GitHub {
    /// The checks on change request `number` as `gh pr checks` prints them.
    fn checks_read(&self, repo: &Path, number: u64) -> Result<Reported> {
        self.checks_print(repo, &["pr", "checks", &number.to_string()])
    }

    /// The checks on the change request at `place`, none when none is reported. Unlike
    /// [`GitHub::checks_read`], what cannot be read is an error.
    fn checks_at(
        &self,
        dir: &Path,
        place: &ChangeRequestPlace,
        options: &[&str],
    ) -> Result<Vec<Value>> {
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

    /// The runs of workflows on the commit `head`. One is there from the push on, and the check of a
    /// job only once the job starts: late in a run, when the jobs it needs have passed, or never when
    /// the run waits for an approval, was cancelled before or could not start.
    fn runs_list(&self, dir: &Path, repository: &str, head: &str) -> Result<Vec<Value>> {
        let mut args = vec!["run", "list", "-R", repository, "--commit", head];
        args.extend([
            "--limit",
            "1000",
            "--json",
            "databaseId,status,conclusion,event,workflowName,workflowDatabaseId",
        ]);
        serde_json::from_str(&self.gh(dir, &args)?).context("gh printed invalid JSON")
    }

    /// Whether the checks of the change request in `found`, which has none reported, may only not
    /// have started.
    fn checks_unreported(
        &self,
        dir: &Path,
        repository: &str,
        found: &Value,
        now: DateTime<Local>,
    ) -> Result<ChecksStand> {
        // The forge does not say when a commit was pushed, but a push is a change.
        let changed = found["updatedAt"].as_str().unwrap_or_default();
        let changed = DateTime::parse_from_rfc3339(changed)
            .context("gh did not say when the change request changed")?;
        if now.signed_duration_since(changed) > CHECKS_START {
            return Ok(ChecksStand::None);
        }
        let adds_one = found["files"].as_array().is_some_and(|files| {
            let mut paths = files.iter().filter_map(|f| f["path"].as_str());
            paths.any(|path| path.starts_with(".github/workflows/"))
        });
        Ok(if adds_one || self.checks_exist(dir, repository)? {
            ChecksStand::Awaited
        } else {
            ChecksStand::None
        })
    }

    /// Whether the repository at the address `repository` has checks: a workflow, or a recent
    /// change request with a check from anywhere.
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
        let recent: Vec<Value> =
            serde_json::from_str(&recent).context("gh printed invalid JSON")?;
        let checked = |c: &Value| {
            c["statusCheckRollup"]
                .as_array()
                .is_some_and(|checks| !checks.is_empty())
        };
        if recent.iter().any(checked) {
            return Ok(true);
        }
        let workflows = self.gh(
            dir,
            &["workflow", "list", "-R", repository, "--json", "name"],
        )?;
        let workflows: Vec<Value> =
            serde_json::from_str(&workflows).context("gh printed invalid JSON")?;
        Ok(!workflows.is_empty())
    }

    /// What `gh args`, a `gh pr checks`, prints in `repo`.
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
        let checks = v
            .as_array()
            .context("gh printed checks that are not a list")?;
        Ok(if checks.is_empty() {
            Reported::None
        } else {
            Reported::Checks(checks.clone())
        })
    }
}

/// The parts of a change request's address, `https://<host>/<owner>/<name>/pull/<number>`.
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

fn head_and_labels(v: &Value) -> HeadAndLabels {
    HeadAndLabels {
        branch: text(&v["headRefName"]),
        own: v["isCrossRepository"] == false,
        labels: v["labels"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|l| text(&l["name"]))
            .collect(),
    }
}

/// What a commit has at `file`, given the entries of the `directory` it is in and its `blob`, as the
/// forge printed them.
fn committed_from(file: &str, directory: &Value, blob: &Value) -> Result<Committed> {
    const PLAIN: [u64; 2] = [0o100644, 0o100755];
    let name = file.rsplit('/').next().unwrap_or(file);
    let mut entries = directory["entries"].as_array().into_iter().flatten();
    let Some(entry) = entries.find(|entry| entry["name"] == name) else {
        return Ok(Committed::Missing);
    };
    if !entry["mode"].as_u64().is_some_and(|m| PLAIN.contains(&m)) {
        return Ok(Committed::Other);
    }
    let text = blob["text"]
        .as_str()
        .filter(|_| blob["isTruncated"] == false);
    text.map(|text| Committed::Plain(text.to_string()))
        .with_context(|| format!("the forge did not give the whole text of {file}"))
}

/// What `gh pr checks` printed.
enum Reported {
    /// No check is reported.
    None,
    /// Something that is not a list of checks, as while they are still being set up, with what `gh`
    /// said on stderr.
    Unreadable(String),
    Checks(Vec<Value>),
}

/// How one check stands.
#[derive(PartialEq, Eq, Clone, Copy)]
enum Kind {
    Pending,
    /// A step of it failed: the code's failure.
    Failed,
    /// It was cancelled, timed out or never started: CI's failure, not the code's.
    Infra,
    /// It passed or was skipped.
    Fine,
}

/// The GitHub Actions runs, each named once, of the `checks` of `gh pr checks` that stand as one
/// of `kinds`. Only a check of GitHub Actions has a run that `gh` can read or run again.
fn runs_of<'a>(checks: &'a [Value], kinds: &[Kind]) -> Vec<&'a str> {
    let mut runs: Vec<&str> = Vec::new();
    for check in checks {
        if !kinds.contains(&kind(check)) {
            continue;
        }
        let run = check["link"]
            .as_str()
            .and_then(|link| link.split_once("/actions/runs/"))
            .and_then(|(_, rest)| rest.split('/').next())
            .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
        if let Some(run) = run.filter(|run| !runs.contains(run)) {
            runs.push(run);
        }
    }
    runs
}

/// How the check `c` of `gh pr checks` stands. `gh` puts a check that never started among the
/// pending ones, so its state is read before its bucket.
fn kind(c: &Value) -> Kind {
    match (c["state"].as_str(), c["bucket"].as_str()) {
        (Some("CANCELLED" | "TIMED_OUT" | "STARTUP_FAILURE"), _) => Kind::Infra,
        (_, Some("fail" | "cancel")) => Kind::Failed,
        (_, Some("pending")) => Kind::Pending,
        _ => Kind::Fine,
    }
}

/// The options of `gh pr close` and `gh pr merge` that take the next word as their value.
const PR_VALUED: [&str; 13] = [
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

/// `gh pr close` or `gh pr merge` read from its words, with the change request it names, or a
/// merge through the API: `gh api` with `-X PUT` or `--method PUT` on `pulls/<n>/merge`.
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

/// Whether `gh` only prints the help of the command. After an option that is not known to take no
/// value, `--help` may be that value.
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

/// A command [`sure_read`] knows the form of, and where its change request is.
enum Named<'a> {
    Close,
    /// Merges the change request of a number, or the one of the current branch.
    MergeHere,
    /// Merges the one at an address in this repository, with its host.
    MergeIn(&'a str),
}

/// Reads `gh pr merge` and `gh pr close` in the forms an approval covers and a refusal can rely on:
/// only the options here, none joined with another, and at most one change request. `None` is any other
/// form, for `gh` has more ways to write a command than are worth following.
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
            "-c" | "--comment" if !merges => {
                rest.next()?;
            }
            // The shell may make something else of these.
            word if word.starts_with('-') || word.contains(['$', '`', '*', '?', '[', '{']) => {
                return None
            }
            word => {
                if name.replace(word).is_some() {
                    return None;
                }
            }
        }
    }
    match name {
        _ if !merges => Some(Named::Close),
        None => Some(Named::MergeHere),
        Some(number) if digits(number) => Some(Named::MergeHere),
        Some(address) => {
            let (repository, number) = address.strip_prefix("https://")?.rsplit_once("/pull/")?;
            digits(number).then_some(Named::MergeIn(repository))
        }
    }
}

/// Whether another of `runs`, of the same workflow and for the same reason, started after `run`.
fn replaced(run: &Value, runs: &[Value]) -> bool {
    runs.iter().any(|other| {
        other["workflowDatabaseId"] == run["workflowDatabaseId"]
            && other["event"] == run["event"]
            && other["databaseId"].as_u64() > run["databaseId"].as_u64()
    })
}

/// Whether `words` are a `gh` command known to change nothing on GitHub.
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

/// A short option of `gh api` that takes a value.
struct ApiShort<'a> {
    letter: char,
    /// The value in the same word, empty when it is the next word.
    joined: &'a str,
}

/// The short option with a value in `word`. `-i`, the one without, may stand before it.
fn api_short_read(word: &str) -> Option<ApiShort<'_>> {
    let mut rest = word.strip_prefix('-')?.trim_start_matches('i').chars();
    let letter = rest.next().filter(|letter| *letter != '-')?;
    let joined = rest.as_str();
    Some(ApiShort {
        letter,
        joined: joined.strip_prefix('=').unwrap_or(joined),
    })
}

/// The words of `gh pr <command>` about the change request at `place`.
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

/// Whether the shell may make something else of `word`.
fn expands(word: &str) -> bool {
    word.contains(['$', '`', '*', '?', '[', '{'])
}

/// The merge `gh pr merge` in `words` makes, or a PUT of the merge API.
fn merge_read(words: &[String]) -> Option<MergeAsked> {
    if words.first()?.rsplit('/').next() != Some("gh") {
        return None;
    }
    let mut read = MergeWords::default();
    let mut rest = words[1..].iter().map(String::as_str);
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

/// The words of a `gh pr merge`, read by the options it has.
#[derive(Default)]
struct MergeWords<'a> {
    /// Those that are no option.
    names: Vec<&'a str>,
    repository: Option<&'a str>,
    commit: Option<&'a str>,
    auto: bool,
    /// It takes back an earlier `--auto` and merges nothing.
    disables: bool,
    help: bool,
    /// It has an option that is not known, so another word may be that one's value.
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

    /// Reads `options`, letters after one `-`: the first that takes a value takes the rest.
    fn short_read(&mut self, options: &'a str, rest: &mut impl Iterator<Item = &'a str>) {
        for (at, letter) in options.char_indices() {
            let after = &options[at + letter.len_utf8()..];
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

/// The merge a PUT of the merge API asks for, in the repository its path names, or one of the GraphQL
/// API, which names a change request by an id only the forge can read.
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

/// The next word that is no option, nor the repository `-R` or `--repo` gives as a word of its own.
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

/// The change request an API call names when it is a PUT of its `pulls/<n>/merge`.
fn api_merge_read<'a>(words: impl Iterator<Item = &'a String>) -> Option<ChangeRequestAction> {
    let words: Vec<&str> = words.map(String::as_str).collect();
    let put = words.iter().enumerate().any(|(i, word)| {
        let long = word.strip_prefix("--method");
        let joined = api_short_read(word)
            .filter(|short| short.letter == 'X')
            .map(|short| short.joined)
            .or(long.map(|value| value.strip_prefix('=').unwrap_or(value)));
        let method = match joined {
            Some("") => words.get(i + 1).copied(),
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

/// `gh pr close` or `gh pr merge`, after `gh pr`.
fn pr_action_read<'a>(mut rest: impl Iterator<Item = &'a String>) -> Option<ChangeRequestAction> {
    let verb = match after_options(&mut rest)? {
        "close" => ChangeRequestVerb::Close,
        "merge" => ChangeRequestVerb::Merge,
        _ => return None,
    };
    let mut name = ChangeRequestName::CurrentBranch;
    while let Some(word) = rest.next() {
        if PR_VALUED.contains(&word.as_str()) {
            rest.next();
        } else if !word.starts_with('-') {
            name = ChangeRequestName::Given(word.clone());
            break;
        }
    }
    Some(ChangeRequestAction { verb, name })
}

fn unit_from(v: &Value) -> Result<Unit> {
    Ok(Unit {
        number: v["number"].as_u64().context("unit has no number")?,
        title: text(&v["title"]),
        body: text(&v["body"]),
        labels: v["labels"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|l| text(&l["name"]))
            .collect(),
        milestone: v["milestone"]["title"].as_str().map(str::to_string),
        native_type: v["type"]["name"].as_str().map(str::to_string),
        from_team: team(&v["author_association"]),
        url: text(&v["html_url"]),
        closed: v["state"] == "closed",
    })
}

fn filed_from(v: &Value) -> Result<Filed> {
    let at = chrono::DateTime::parse_from_rfc3339(v["createdAt"].as_str().unwrap_or_default())
        .context("unit has no time")?;
    Ok(Filed {
        at: at.timestamp(),
        from_team: team(&v["authorAssociation"]),
        labels: v["labels"]["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|l| text(&l["name"]))
            .collect(),
        closed: (v["state"] == "CLOSED").then(|| match v["stateReason"].as_str() {
            Some("NOT_PLANNED" | "DUPLICATE") => Closed::Dismissed,
            Some(_) | None => Closed::Done,
        }),
    })
}

/// Whether the last word of `login` among `reviews`, oldest first, is an approval of the commit
/// `head`. A review that only comments changes nothing, and one that was dismissed is none.
fn approves(reviews: &[Value], login: &str, head: &str) -> bool {
    reviews
        .iter()
        .rev()
        .filter(|r| {
            let by = r["user"]["login"].as_str().unwrap_or_default();
            by.eq_ignore_ascii_case(login)
        })
        .find(|r| !matches!(r["state"].as_str(), Some("COMMENTED" | "PENDING")))
        .is_some_and(|r| r["state"] == "APPROVED" && r["commit_id"] == head)
}

/// Whether an author's association with the repository puts them on its team.
fn team(association: &Value) -> bool {
    matches!(
        association.as_str(),
        Some("OWNER" | "MEMBER" | "COLLABORATOR")
    )
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// `path` with each byte outside the letters, digits, `-`, `.`, `_`, `~` and `/` written as `%XX`,
/// so a file name with a space or a `#` still names the file in an address.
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

    /// A stand-in for `gh` that prints `stdout` whatever it is asked.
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

    /// A `gh` that keeps what it is sent, by method, in `sent-<method>`, and answers a read of the
    /// ruleset 7, the rules of `main`, its classic protection and the repository with the files
    /// `ruleset`, `rules`, `protection` and `repository`, each an error when there is none.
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

    /// A ruleset with settings of every kind, as the forge gives it to a login that may change it.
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

    /// The rules of `ruleset` as the forge lists them for a branch.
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
                None => ruleset[&path[1..]] = value,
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

    /// A `gh` that takes the directory for `changed` and answers for `o/r` with `origin`.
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
            // Renamed since it was cloned.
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
            // The same name on another host.
            (
                "code.example.com/o/r",
                HTTPS,
                &[
                    "for code.example.com/o/r",
                    "`origin` is github.com/o/r.",
                    "with `GH_HOST=github.com`",
                ],
            ),
            // What cannot be compared.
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
                &format!(r#"{{"number":7,"title":"t","state":"{state}"}}"#),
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
            r#"[[{"number":1,"state_reason":"completed"},
                 {"number":2,"state_reason":"not_planned","pull_request":{}},
                 {"number":3,"state_reason":"duplicate"}],
                [{"number":4,"state_reason":"not_planned"},{"number":5,"state_reason":null}]]"#,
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
    fn the_enabled_native_types_of_an_organization_are_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(
            tmp.path(),
            r#"[{"name":"Bug","is_enabled":true},{"name":"Feature"},{"name":"Old","is_enabled":false}]"#,
        );
        assert_eq!(gh.unit_types_list(tmp.path()).unwrap(), ["Bug", "Feature"]);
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

    /// A `gh` that logs its arguments, answers a read of an issue with id 555, and ends a POST as
    /// `post` says.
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

    /// A `gh` that knows unit 9 by the id 900 and its parent as 4, and answers a POST with `post`.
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

        // As many as are asked for, so an own one may come after them.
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

    /// A stand-in for `gh` that fails `failures` times, then prints `stdout`. It counts its calls
    /// in a file beside it.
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

    /// The checks `gh pr checks` reports as `checks`, each a name, a bucket and a state.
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

    /// The approvals of change request 9 as it is at `head`. The account `opener` opened it, `authors`
    /// wrote its second commit and `ns` acts as `me`. Each of `reviews` is a login, a state and a commit.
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
        // Each list comes in two pages, the first with one entry.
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
        let by = by.iter().map(|b| b.to_string()).collect();
        ApprovalsGiven { by, able }
    }

    #[test]
    fn only_people_who_may_write_and_did_not_make_the_change_approve_it() {
        let everyone = ["me", "opener", "ann", "bob", "reader", "robot[bot]", "zed"];
        let all: Vec<_> = everyone.map(|by| (by, "APPROVED", "head")).into();
        assert_eq!(approvals_of(json!([]), &all), approvals(&["ann", "Bob"], 2));
        // Who wrote a commit of it, alone or with others, is an author too, whoever opened it.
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
        gh.change_request_create(tmp.path(), "ns/u1", 7, "t", "b", &[])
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
