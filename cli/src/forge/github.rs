use std::ffi::OsString;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::Value;

use super::{
    BranchProtection, BranchRules, ChangeRequest, ChangeRequestAction, ChangeRequestName,
    ChangeRequestVerb, ChangeState, Checks, Comment, Forge, HeadAndLabels, Label, Merge, Rerun,
    Unit,
};
use crate::containment::Guarded;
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
                .output()
                .map_err(|e| format!("cannot run gh: {e}"))?;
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

    /// Lists the open units once, as the forge answered.
    fn unit_list_once(&self, repo: &Path) -> Result<Vec<Unit>> {
        let json = self.gh(
            repo,
            &[
                "api",
                "--paginate",
                "--slurp",
                "repos/{owner}/{repo}/issues?state=open&per_page=100",
            ],
        )?;
        let pages: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        pages
            .as_array()
            .filter(|pages| pages.iter().all(Value::is_array))
            .context("gh printed something that is not a list of pages")?
            .iter()
            .flat_map(|page| page.as_array().into_iter().flatten())
            // The forge lists change requests among its issues.
            .filter(|v| v.get("pull_request").is_none())
            .map(unit_from)
            .collect()
    }

    /// Runs `gh args` in `repo` once and returns its stdout.
    fn gh_once(&self, repo: &Path, args: &[&str]) -> Result<String> {
        let mut cmd = Command::new(&self.program);
        cmd.args(args).current_dir(repo);
        if let Some(token) = self.token()? {
            cmd.env("GH_TOKEN", token);
        }
        let out = cmd.output().context("cannot run gh")?;
        if !out.status.success() {
            bail!(
                "gh {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

impl Forge for GitHub {
    fn guarded_get(&self) -> Guarded {
        Guarded {
            commands: &[
                "gh auth",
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

    /// Reads the classic branch protection of the default branch. A branch protected only by
    /// rulesets reads as unprotected.
    fn branch_protection_get(&self, repo: &Path) -> Result<BranchProtection> {
        let json = self.gh(repo, &["api", "repos/{owner}/{repo}"])?;
        let info: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        let branch = info["default_branch"]
            .as_str()
            .context("the forge did not name the default branch")?
            .to_string();
        let endpoint = format!("repos/{{owner}}/{{repo}}/branches/{branch}/protection");
        let (protected, required_checks) = match self.gh(repo, &["api", &endpoint]) {
            Ok(json) => {
                let v: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
                let checks = &v["required_status_checks"];
                let names = checks.is_object().then(|| {
                    checks["contexts"]
                        .as_array()
                        .map(|names| names.iter().map(text).collect())
                        .unwrap_or_default()
                });
                (true, names)
            }
            // `gh` exposes an unprotected branch only as this message of the 404.
            Err(e) if format!("{e:#}").contains("Branch not protected") => (false, None),
            Err(e) => return Err(e),
        };
        Ok(BranchProtection {
            branch,
            protected,
            required_checks,
        })
    }

    /// Reads the active rulesets that apply to `branch`, as the forge merges them.
    fn branch_rules_get(&self, repo: &Path, branch: &str) -> Result<BranchRules> {
        let endpoint = format!("repos/{{owner}}/{{repo}}/rules/branches/{branch}");
        let json = self.gh(repo, &["api", &endpoint])?;
        let rules: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        let rules = rules
            .as_array()
            .context("gh printed something that is not a list of rules")?;
        let required_checks = rules
            .iter()
            .filter(|r| r["type"] == "required_status_checks")
            .flat_map(|r| {
                r["parameters"]["required_status_checks"]
                    .as_array()
                    .into_iter()
                    .flatten()
            })
            .map(|c| text(&c["context"]))
            .collect();
        Ok(BranchRules {
            applies: !rules.is_empty(),
            required_checks,
            setting: "the ruleset in the repository settings (Settings, Rules, Rulesets)".into(),
        })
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

    fn unit_body_set(&self, repo: &Path, number: u64, body: &str) -> Result<()> {
        self.gh(
            repo,
            &["issue", "edit", &number.to_string(), "--body", body],
        )?;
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
                Ok(Comment {
                    author: text(&c["user"]["login"]),
                    at: c["created_at"]
                        .as_str()
                        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                        .context("comment has no time")?
                        .timestamp(),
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
            || self.unit_list_once(repo),
            |r| match r {
                Ok(units) if units.is_empty() => Some("gh listed no units".into()),
                _ => retry::error_says(r, &["not a list of pages"]),
            },
        )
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

    fn change_request_find(&self, dir: &Path, name: &ChangeRequestName) -> Result<HeadAndLabels> {
        let mut args = vec!["pr", "view"];
        if let ChangeRequestName::Given(name) = name {
            args.push(name);
        }
        args.extend(["--json", "headRefName,labels"]);
        let json = self.gh(dir, &args)?;
        let v: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        Ok(HeadAndLabels {
            branch: text(&v["headRefName"]),
            labels: v["labels"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|l| text(&l["name"]))
                .collect(),
        })
    }

    fn change_request_get(&self, repo: &Path, branch: &str) -> Result<Option<ChangeRequest>> {
        let json = self.gh(
            repo,
            &[
                "pr",
                "list",
                "--head",
                branch,
                "--state",
                "all",
                "--limit",
                "1",
                "--json",
                "number,url,title,body,state,headRefOid,mergedAt,mergeCommit",
            ],
        )?;
        let v: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
        let Some(pr) = v.as_array().and_then(|a| a.first()) else {
            return Ok(None);
        };
        let state = match pr["state"].as_str() {
            Some("OPEN") => ChangeState::Open,
            Some("MERGED") => ChangeState::Merged,
            Some("CLOSED") => ChangeState::Closed,
            other => bail!("unknown change request state {other:?}"),
        };
        Ok(Some(ChangeRequest {
            number: pr["number"]
                .as_u64()
                .context("change request has no number")?,
            url: text(&pr["url"]),
            title: text(&pr["title"]),
            body: text(&pr["body"]),
            state,
            head: text(&pr["headRefOid"]),
            merged_at: pr["mergedAt"]
                .as_str()
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                .map(|t| t.timestamp()),
            merged_as: pr["mergeCommit"]["oid"].as_str().map(String::from),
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
        let json = self.gh(repo, &["api", "repos/{owner}/{repo}"])?;
        let info: Value = serde_json::from_str(&json).context("gh printed invalid JSON")?;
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

    fn change_request_checks_get(&self, repo: &Path, number: u64) -> Result<Checks> {
        let checks = match self.checks_read(repo, number)? {
            Reported::None => return Ok(Checks::NoneReported),
            Reported::Unreadable => return Ok(Checks::Pending),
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
            Reported::None | Reported::Unreadable => return Ok(Rerun::Nothing),
            Reported::Checks(checks) => checks,
        };
        let runs = runs_failed(&checks, &[Kind::Failed, Kind::Infra]);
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
            Reported::None | Reported::Unreadable => return Ok(String::new()),
            Reported::Checks(checks) => checks,
        };
        let mut output = String::new();
        for run in runs_failed(&checks, &[Kind::Failed]) {
            output.push_str(&self.gh(repo, &["run", "view", run, "--log-failed"])?);
        }
        Ok(output)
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

impl GitHub {
    /// The checks on change request `number` as `gh pr checks` prints them.
    fn checks_read(&self, repo: &Path, number: u64) -> Result<Reported> {
        // `gh pr checks` exits non-zero while checks are pending or failing, and prints no
        // JSON when none are reported.
        let out = Command::new(&self.program)
            .args([
                "pr",
                "checks",
                &number.to_string(),
                "--json",
                "name,bucket,state,link",
            ])
            .current_dir(repo)
            .output()
            .context("cannot run gh")?;
        let Ok(v) = serde_json::from_slice::<Value>(&out.stdout) else {
            let said = String::from_utf8_lossy(&out.stderr);
            return Ok(if said.contains("no checks reported") {
                Reported::None
            } else {
                Reported::Unreadable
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

/// What `gh pr checks` printed.
enum Reported {
    /// No check is reported.
    None,
    /// Something that is not a list of checks, as while they are still being set up.
    Unreadable,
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
fn runs_failed<'a>(checks: &'a [Value], kinds: &[Kind]) -> Vec<&'a str> {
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
    if rest.next()? != "gh" {
        return None;
    }
    match rest.next()?.as_str() {
        "pr" => pr_action_read(rest),
        "api" => api_merge_read(rest),
        _ => None,
    }
}

/// The change request an API call names when it is a PUT of its `pulls/<n>/merge`.
fn api_merge_read<'a>(words: impl Iterator<Item = &'a String>) -> Option<ChangeRequestAction> {
    let words: Vec<&str> = words.map(String::as_str).collect();
    let put = words.iter().enumerate().any(|(i, word)| match *word {
        "-X" | "--method" => words
            .get(i + 1)
            .is_some_and(|m| m.eq_ignore_ascii_case("PUT")),
        _ => {
            let method = word
                .strip_prefix("--method=")
                .or_else(|| word.strip_prefix("-X"));
            method.is_some_and(|m| m.eq_ignore_ascii_case("PUT"))
        }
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
    let verb = match rest.next()?.as_str() {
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

    #[test]
    fn a_protected_default_branch_lists_its_required_checks() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("gh");
        crate::testutil::program_write(&path, "#!/bin/sh\ncase \"$2\" in\n  repos/{owner}/{repo}) echo '{\"default_branch\":\"trunk\"}';;\n  repos/{owner}/{repo}/branches/trunk/protection) echo '{\"required_status_checks\":{\"contexts\":[\"a\",\"b\"]}}';;\nesac\n");
        let got = GitHub::with_program(path)
            .branch_protection_get(tmp.path())
            .unwrap();
        assert_eq!(
            got,
            BranchProtection {
                branch: "trunk".into(),
                protected: true,
                required_checks: Some(vec!["a".into(), "b".into()]),
            }
        );
    }

    #[test]
    fn a_default_branch_the_forge_says_is_not_protected_has_no_required_checks() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("gh");
        crate::testutil::program_write(&path, "#!/bin/sh\ncase \"$2\" in\n  repos/{owner}/{repo}) echo '{\"default_branch\":\"main\"}';;\n  *) echo 'Branch not protected (HTTP 404)' >&2; exit 1;;\nesac\n");
        let got = GitHub::with_program(path)
            .branch_protection_get(tmp.path())
            .unwrap();
        assert!(!got.protected);
        assert_eq!(got.required_checks, None);
    }

    #[test]
    fn a_protection_without_status_checks_has_no_required_checks() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("gh");
        crate::testutil::program_write(&path, "#!/bin/sh\ncase \"$2\" in\n  repos/{owner}/{repo}) echo '{\"default_branch\":\"main\"}';;\n  *) echo '{\"required_pull_request_reviews\":{}}';;\nesac\n");
        let got = GitHub::with_program(path)
            .branch_protection_get(tmp.path())
            .unwrap();
        assert!(got.protected);
        assert_eq!(got.required_checks, None);
    }

    #[test]
    fn the_rules_of_a_branch_list_the_checks_they_require() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("gh");
        crate::testutil::program_write(&path, "#!/bin/sh\ncase \"$2\" in\n  repos/{owner}/{repo}/rules/branches/trunk) echo '[{\"type\":\"pull_request\"},{\"type\":\"required_status_checks\",\"parameters\":{\"required_status_checks\":[{\"context\":\"a\"},{\"context\":\"b\"}]}}]';;\nesac\n");
        let got = GitHub::with_program(path)
            .branch_rules_get(tmp.path(), "trunk")
            .unwrap();
        assert!(got.applies);
        assert_eq!(got.required_checks, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn rules_the_forge_prints_as_invalid_json_are_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(tmp.path(), "nope");
        let err = gh.branch_rules_get(tmp.path(), "main").unwrap_err();
        assert!(format!("{err:#}").contains("invalid JSON"), "{err:#}");
    }

    #[test]
    fn rules_the_forge_prints_as_something_other_than_a_list_are_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(tmp.path(), "{}");
        let err = gh.branch_rules_get(tmp.path(), "main").unwrap_err();
        assert!(
            format!("{err:#}").contains("not a list of rules"),
            "{err:#}"
        );
    }

    #[test]
    fn a_branch_no_rule_applies_to_has_no_required_checks() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(tmp.path(), "[]");
        let got = gh.branch_rules_get(tmp.path(), "main").unwrap();
        assert!(!got.applies);
        assert!(got.required_checks.is_empty());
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
            r#"[[{"user":{"login":"ann"},"created_at":"2026-11-05T10:00:00Z","body":"Both runs passed.","author_association":"OWNER"}],
                [{"user":{"login":"zed"},"created_at":"2026-11-06T09:30:00Z","body":"me too","author_association":"NONE"}]]"#,
        );
        let comments = gh.unit_comments_list(tmp.path(), 7).unwrap();
        assert_eq!(
            comments,
            [
                Comment {
                    author: "ann".into(),
                    at: 1_793_872_800,
                    body: "Both runs passed.".into(),
                    from_team: true,
                },
                Comment {
                    author: "zed".into(),
                    at: 1_793_957_400,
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
            r#"[[{"user":{"login":"ann"},"body":"b","author_association":"OWNER"}]]"#,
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
        let gh = fake(tmp.path(), r#"[{"number":9,"url":"u","state":"MERGED"}]"#);
        let pr = gh.change_request_get(tmp.path(), "ns/u1").unwrap().unwrap();
        assert_eq!(pr.number, 9);
        assert_eq!(pr.state, ChangeState::Merged);
        assert_eq!(pr.merged_at, None);
        assert_eq!(pr.merged_as, None);
    }

    #[test]
    fn when_a_change_request_merged_and_as_which_commit_is_read() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake(
            tmp.path(),
            r#"[{"number":9,"url":"u","state":"MERGED","mergedAt":"2026-11-06T12:00:00Z","mergeCommit":{"oid":"abc"}}]"#,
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
    fn a_unit_body_is_replaced_whole() {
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
            .unit_body_set(tmp.path(), 7, "line one\nline two")
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(said).unwrap(),
            "[issue][edit][7][--body][line one\nline two]"
        );
    }
}
