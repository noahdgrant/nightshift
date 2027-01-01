use std::path::Path;

use anyhow::{bail, ensure, Context, Result};
use chrono::{DateTime, Duration, Local, NaiveTime};
use clap::Args as ClapArgs;
use serde::Serialize;
use serde_json::{json, Value};

use crate::approvals::{Approvals, Covers, FileApprovals, Reach, Repository};
use crate::deploy_guard::PageHere;
use crate::forge::{ChangeRequestName, ChangeRequestPlace, ChangeRequestSeen, Forge};
use crate::layer::{self, Layer};
use crate::merge_guard::reason_show;
use crate::merge_holds::{path_holds, two_people_find, unit_of};
use crate::record::Record;
use crate::runlog::RunLog;
use crate::states::base;
use crate::{deploy_guard, forge, merge_guard, os, record_approval, supervise, until, vcs};

#[derive(ClapArgs, Default)]
pub struct Args {
    /// The units whose change requests may be merged, or with `--spec` or `--plan` the one unit it is
    /// of: their numbers on the forge.
    #[arg(conflicts_with = "all")]
    units: Vec<u64>,
    /// Approve the unit's spec and no merge: the spec with this fingerprint, which `ns unit show`
    /// gives with its text. `ns` plans nothing before.
    #[arg(long, value_name = "FINGERPRINT", conflicts_with_all = ["all", "until", "revoke", "plan"])]
    spec: Option<String>,
    /// Approve the unit's plan and no merge: the plan with this fingerprint, which `ns unit show`
    /// gives with its text. Only the plan of a risky change needs it.
    #[arg(long, value_name = "FINGERPRINT", conflicts_with_all = ["all", "until", "revoke"])]
    plan: Option<String>,
    /// Every unit's change request, until `--until`. With `--revoke`, every approval.
    #[arg(long)]
    all: bool,
    /// With `--all`, let sessions also merge the change requests ns did not make: those from this
    /// repository's own branches, a release's too unless the deploy page guards its merge.
    #[arg(long, requires = "all", conflicts_with_all = ["units", "revoke", "spec", "plan"])]
    other_changes: bool,
    /// Let sessions merge this change request, which ns did not make, at the commit it has now and
    /// no later one. The merge must name that commit. Can be given more than once.
    #[arg(long, value_name = "NUMBER", conflicts_with_all = ["units", "all", "until", "spec", "plan"])]
    change_request: Vec<u64>,
    /// Let sessions make the merge of the `--change-request` also where the deploy page guards it, as
    /// that of a release. The page on its base branch must allow that.
    #[arg(long, requires = "change_request", conflicts_with_all = ["all", "units", "repository", "revoke"])]
    release: bool,
    /// The repository of the `--change-request`, when it is another: `owner/name`, or a name alone
    /// for the owner of this one.
    #[arg(long, value_parser = RepositoryNamed::parse, requires = "change_request")]
    repository: Option<RepositoryNamed>,
    /// When `--all` ends, a time of day like 06:30; one already past today means tomorrow.
    #[arg(long, value_parser = until::time_parse, conflicts_with = "revoke")]
    until: Option<NaiveTime>,
    /// The person's words. They are kept with the approval of a merge and written to the run log with
    /// each merge it allows; those on a spec or a plan are in the comment on the unit.
    #[arg(long, conflicts_with = "revoke")]
    note: Option<String>,
    /// Remove the approvals of the units or change requests, or every one with `--all`, instead of
    /// adding.
    #[arg(long)]
    revoke: bool,
}

impl Args {
    /// An approval that names a unit, or covers units alone, says nothing without the factory.
    pub fn layer_needed(&self) -> Layer {
        if self.other_changes || !self.change_request.is_empty() || (self.revoke && self.all) {
            Layer::Framework
        } else {
            Layer::Factory
        }
    }
}

pub fn run(args: Args) -> Result<()> {
    let vcs = vcs::get();
    let root = vcs.root_find(&std::env::current_dir()?)?;
    let text = match (&args.spec, &args.plan) {
        (Some(of), _) => Some((Record::Spec, of)),
        (None, Some(of)) => Some((Record::Plan, of)),
        (None, None) => None,
    };
    if let Some((record, of)) = text {
        let [unit] = args.units[..] else {
            bail!("name the one unit whose {} you approve", record.name());
        };
        let forge = forge::get();
        let note = args.note.as_deref();
        let event = record_approval::approve(forge.as_ref(), &root, unit, record, of, note)?;
        println!("{event}");
        return Ok(());
    }
    let dir = std::env::current_dir()?;
    if let Some(warning) = warning_find(&args, &dir)? {
        eprintln!("ns: {warning}");
    }
    let along = along_list(&args, &RunLog::open(vcs.as_ref(), &root)?)?;
    let now = os::get().time_now();
    merges_approve(&args, &dir, now, &mut |event| {
        println!("{event}");
        if let Some(guarded) = event.get("guarded").and_then(Value::as_str) {
            eprintln!("ns: {guarded}");
        }
    })?;
    for said in along {
        eprintln!("ns: {said}");
    }
    Ok(())
}

/// What merges with each unit named beside its own change.
fn along_list(args: &Args, log: &RunLog) -> Result<Vec<String>> {
    let mut along = Vec::new();
    if args.revoke {
        return Ok(along);
    }
    for unit in &args.units {
        let noted = base::refusals_noted(log, &unit.to_string())?;
        along.extend(noted.iter().map(|hold| format!("unit {unit}: {hold}")));
    }
    Ok(along)
}

/// Why this approval would answer for no change request that ns did not make.
fn warning_find(args: &Args, dir: &Path) -> Result<Option<&'static str>> {
    if !args.other_changes && (args.change_request.is_empty() || args.revoke) {
        return Ok(None);
    }
    let checkout = vcs::get().workspace_find(dir)?;
    Ok((!merge_guard::wanted(&checkout)).then_some(CHECKS_OFF))
}

fn merges_approve(
    args: &Args,
    dir: &Path,
    now: DateTime<Local>,
    say: &mut dyn FnMut(Value),
) -> Result<()> {
    let vcs = vcs::get();
    let root = vcs.root_find(dir)?;
    let approvals = FileApprovals::open(vcs.as_ref(), &root)?;
    if !args.change_request.is_empty() {
        let checkout = vcs.workspace_find(dir)?;
        let forge = forge::get();
        return change_requests_approve(forge.as_ref(), &approvals, &root, &checkout, args, say);
    }
    let reach = if args.other_changes {
        Reach::Repository(forge::get().repository_name_get(&root)?)
    } else {
        Reach::Units
    };
    let page = PageHere::read(os::get().as_ref(), &root);
    approve(&approvals, args, &reach, &page, now, say)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RepositoryNamed {
    /// `None` for the owner of the repository it is named in.
    owner: Option<String>,
    name: String,
}

impl RepositoryNamed {
    fn parse(text: &str) -> Result<RepositoryNamed> {
        let (owner, name) = match text.split_once('/') {
            Some((owner, name)) => (Some(owner), name),
            None => (None, text),
        };
        let plain = |part: &str| {
            let known = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
            !part.is_empty()
                && part.chars().all(known)
                && !part.starts_with('-')
                && !matches!(part, "." | "..")
        };
        ensure!(
            plain(name) && owner.is_none_or(plain),
            "write a repository as `owner/name`, or its name alone"
        );
        // Either may be meant for something else: a second change request, or every one.
        ensure!(
            owner.is_some()
                || !(name.eq_ignore_ascii_case("all") || name.bytes().all(|b| b.is_ascii_digit())),
            "write a repository of this name as `owner/name`"
        );
        Ok(RepositoryNamed {
            owner: owner.map(String::from),
            name: name.to_string(),
        })
    }

    fn find(&self, forge: &dyn Forge, root: &Path) -> Result<Repository> {
        let here = forge.repository_name_get(root)?;
        let (host, rest) = here
            .split_once('/')
            .context("the forge did not name the host of this repository")?;
        let (own, _) = rest
            .rsplit_once('/')
            .context("the forge did not name the owner of this repository")?;
        let owner = self.owner.as_deref().unwrap_or(own);
        let full = format!("{host}/{owner}/{}", self.name);
        Ok(if full.eq_ignore_ascii_case(&here) {
            Repository::Own
        } else {
            Repository::Other(full)
        })
    }
}

impl std::fmt::Display for RepositoryNamed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(owner) = &self.owner {
            write!(f, "{owner}/")?;
        }
        f.write_str(&self.name)
    }
}

fn repository_find(forge: &dyn Forge, root: &Path, args: &Args) -> Result<Repository> {
    match &args.repository {
        Some(named) => named.find(forge, root),
        None => Ok(Repository::Own),
    }
}

/// An approval that is the whole message of a person to a session. A harness does not say who wrote
/// a message, so the hook on tool calls refuses a session every text that this reads as one.
pub struct Message {
    args: Args,
    /// What gives the same approval in a terminal.
    command: String,
}

impl Message {
    pub fn read(text: &str) -> Option<Message> {
        // A program between two sessions may take a byte order mark for white space.
        let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        let words: Vec<&str> = text.split(' ').collect();
        // A phone writes the first letter of a message large.
        match words[..] {
            ["approve" | "Approve", given] => Some(Message {
                args: Args {
                    change_request: vec![number_read(given)?],
                    ..Args::default()
                },
                command: format!("ns unit approve --change-request {given}"),
            }),
            // A repository of this name is written with its owner.
            ["approve" | "Approve", "release", given] => Some(Message {
                args: Args {
                    change_request: vec![number_read(given)?],
                    release: true,
                    ..Args::default()
                },
                command: format!("ns unit approve --change-request {given} --release"),
            }),
            ["approve" | "Approve", repository, given] => {
                let repository = RepositoryNamed::parse(repository).ok()?;
                Some(Message {
                    command: format!(
                        "ns unit approve --change-request {given} --repository {repository}"
                    ),
                    args: Args {
                        change_request: vec![number_read(given)?],
                        repository: Some(repository),
                        ..Args::default()
                    },
                })
            }
            ["approve" | "Approve", "all", "until", time] => Some(Message {
                args: Args {
                    all: true,
                    other_changes: true,
                    until: Some(until::time_parse(time).ok()?),
                    ..Args::default()
                },
                command: format!("ns unit approve --all --until {time} --other-changes"),
            }),
            _ => None,
        }
    }

    /// Returns what to tell the person and the session.
    pub fn answer(&self, dir: &Path) -> String {
        let (command, shown) = (&self.command, dir.display());
        match self.record(dir) {
            Ok(said) => format!(
                "ns: the message is recorded in {shown}, as `{command}` in a terminal would: {said}"
            ),
            Err(why) if why.is::<Unanswerable>() => {
                format!("ns: the message approved nothing in {shown}: {why}. Tell the person.")
            }
            Err(why) => format!(
                "ns: the message approved nothing: {why:#}. A person can run `{command}` in a terminal instead, in {shown}. A session does not: tell the person."
            ),
        }
    }

    /// A message can wait for the session until its time is past, which would then mean tomorrow.
    fn time_check(&self, now: DateTime<Local>) -> Result<()> {
        let ahead = |time| until::deadline_find(now, time).signed_duration_since(now);
        if self.args.until.is_some_and(|time| ahead(time) > FARTHEST) {
            bail!(
                "its time has probably passed, for the next one is more than {} hours ahead",
                FARTHEST.num_hours()
            );
        }
        Ok(())
    }

    fn record(&self, dir: &Path) -> Result<String> {
        let vcs = vcs::get();
        let (root, checkout) = (vcs.root_find(dir)?, vcs.workspace_find(dir)?);
        layer::require(self.args.layer_needed(), &root, &checkout)?;
        if !supervise::tool_calls_held(&checkout)? {
            bail!("the hook that keeps a session from sending such a message itself is not installed as this ns has it, and `ns repository sync` installs it unless .nightshift/nightshift.toml turns it off");
        }
        // The same time decides whether the message is late and when its approval ends.
        let now = os::get().time_now();
        self.time_check(now)?;
        let warning = warning_find(&self.args, dir)?;
        let covers_units = self.args.all && layer::read(&root)?.layer() == Layer::Factory;
        if warning.is_some() && !covers_units {
            let forge = forge::get();
            let repository = repository_find(forge.as_ref(), &root, &self.args)?;
            change_requests_find(forge.as_ref(), &root, &checkout, &repository, &self.args)?;
            return Err(Unanswerable(CHECKS_OFF.to_string()).into());
        }
        let mut said = Vec::new();
        merges_approve(&self.args, dir, now, &mut |event| {
            said.push(event.to_string());
        })?;
        said.extend(warning.map(|warning| format!("But {warning}")));
        Ok(said.join(" "))
    }
}

fn number_read(given: &str) -> Option<u64> {
    let number: u64 = given.parse().ok()?;
    (number.to_string() == given).then_some(number)
}

/// Why no approval given beforehand lets this merge go through, however it is given.
#[derive(Debug)]
struct Unanswerable(String);

impl std::fmt::Display for Unanswerable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unanswerable {}

/// Lets an evening's message name the next morning, and finds one that waited up to six hours.
const FARTHEST: Duration = Duration::hours(18);

const CHECKS_OFF: &str = "no approval answers for the change requests ns did not make, for `before_merge` under `[check]` in .nightshift/nightshift.toml is false and nothing looks at their checks";

const RELEASE: &str =
    "Of the change requests ns did not make, this covers a release's too, but none whose merge the deploy page guards or that two people must approve.";

fn change_requests_find(
    forge: &dyn Forge,
    root: &Path,
    checkout: &Path,
    repository: &Repository,
    args: &Args,
) -> Result<Vec<(u64, ChangeRequestSeen)>> {
    let find = |number: &u64| {
        let place = ChangeRequestPlace {
            name: ChangeRequestName::Given(number.to_string()),
            repository: match repository {
                Repository::Own => None,
                Repository::Other(name) => Some(name.clone()),
            },
        };
        let looked = forge.change_request_see(root, &place);
        let seen = match repository {
            Repository::Own => looked.with_context(|| format!("the forge does not give change request {number} of this repository; for one of another repository the whole message is `approve <repository> {number}`, and the command has `--repository <repository>` too"))?,
            Repository::Other(name) => {
                let seen = looked?;
                if !seen.repository.eq_ignore_ascii_case(name) {
                    let now = seen.repository_short();
                    return Err(Unanswerable(format!("the repository named is {now} now, so name it as that")).into());
                }
                seen
            }
        };
        match unanswerable_find(forge, root, checkout, repository, *number, &seen, args)? {
            Some(why) => Err(Unanswerable(why).into()),
            None => Ok((*number, seen)),
        }
    };
    args.change_request.iter().map(find).collect()
}

fn unanswerable_find(
    forge: &dyn Forge,
    root: &Path,
    checkout: &Path,
    repository: &Repository,
    number: u64,
    seen: &ChangeRequestSeen,
    args: &Args,
) -> Result<Option<String>> {
    let named = match repository {
        Repository::Own => format!("change request {number}"),
        Repository::Other(_) => {
            format!("change request {number} of {}", seen.repository_short())
        }
    };
    if let Some(unit) = unit_of(seen) {
        let advice = match repository {
            Repository::Own => match layer::read(root)?.layer() {
                Layer::Factory => format!("run `ns unit approve {unit}`"),
                Layer::Framework => {
                    "to approve a unit needs the factory, so merge it yourself".to_string()
                }
            },
            Repository::Other(_) => {
                format!("run `ns unit approve {unit}` in a checkout of that repository, or merge it yourself")
            }
        };
        return Ok(Some(format!("{named} is unit {unit}'s: {advice}")));
    }
    if !seen.head.own {
        return Ok(Some(format!("{named} is from a fork, and no approval given beforehand covers one: merge it yourself")));
    }
    let os = os::get();
    let refusal = || deploy_guard::release_refusal(os.as_ref(), forge, root, seen);
    if args.release {
        if let Some(why) = refusal() {
            return Ok(Some(format!(
                "{named} is not approved as a release: {why}. Merge it yourself"
            )));
        }
    } else {
        let guard = match repository {
            Repository::Own => {
                deploy_guard::branch_guarded(os.as_ref(), checkout, &seen.head.branch)
                    .map(|guard| (guard, refusal().is_none()))
            }
            Repository::Other(_) => {
                deploy_guard::elsewhere_guarded(os.as_ref(), forge, root, seen)?
                    .map(|guard| (guard, false))
            }
        };
        if let Some((guard, in_chat)) = guard {
            let instead = if in_chat {
                format!("To release it, send `approve release {number}` as a whole message, or merge it yourself")
            } else {
                "Merge it yourself".to_string()
            };
            return Ok(Some(format!(
                "no approval given beforehand covers {named}: {guard} {instead}"
            )));
        }
    }
    let holds = path_holds(forge, root, seen);
    let holds = match repository {
        // The hook that judges the merge asks the forge again, so no answer here refuses nothing.
        Repository::Own => holds.unwrap_or_default(),
        Repository::Other(_) => holds?,
    };
    Ok(two_people_find(&holds).map(|two| {
        let two = reason_show(two);
        format!(
            "no approval given beforehand covers {named}: {two}. Merge it yourself once they have"
        )
    }))
}

#[derive(Serialize)]
struct ChangeRequestRevoked {
    change_request: u64,
    revoked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    repository: Option<String>,
}

#[derive(Serialize)]
struct ChangeRequestApproved<'a> {
    change_request: u64,
    approved: &'static str,
    commit: &'a str,
    note: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    repository: Option<&'a str>,
}

/// When one change request cannot be approved, none is.
fn change_requests_approve(
    forge: &dyn Forge,
    approvals: &dyn Approvals,
    root: &Path,
    checkout: &Path,
    args: &Args,
    say: &mut dyn FnMut(Value),
) -> Result<()> {
    let repository = repository_find(forge, root, args)?;
    if args.revoke {
        for number in &args.change_request {
            approvals.approval_change_request_revoke(&repository, *number)?;
            say(json!(ChangeRequestRevoked {
                change_request: *number,
                revoked: true,
                repository: args.repository.as_ref().map(ToString::to_string),
            }));
        }
        return Ok(());
    }
    let found = change_requests_find(forge, root, checkout, &repository, args)?;
    let note = args.note.as_deref();
    for (number, seen) in &found {
        let covers = if args.release {
            approvals.approval_release_add(*number, seen, note)?;
            Covers::Release
        } else {
            approvals.approval_change_request_add(&repository, *number, seen, note)?;
            Covers::ChangeRequest
        };
        say(json!(ChangeRequestApproved {
            change_request: *number,
            approved: covers.name(),
            commit: &seen.commit,
            note,
            repository: args.repository.as_ref().map(|_| seen.repository_short()),
        }));
    }
    Ok(())
}

#[derive(Default, Serialize)]
struct UnitsApproved<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    unit: Option<u64>,
    approved: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    until: Option<String>,
    note: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    other_changes: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    beware: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    guarded: Option<String>,
}

fn approve(
    approvals: &dyn Approvals,
    args: &Args,
    reach: &Reach,
    page: &PageHere,
    now: DateTime<Local>,
    say: &mut dyn FnMut(Value),
) -> Result<()> {
    let note = args.note.as_deref();
    match (args.revoke, args.all, args.units.as_slice()) {
        (true, true, _) => {
            approvals.approval_revoke_all()?;
            say(json!({ "revoked": "all" }));
        }
        (true, false, units) if !units.is_empty() => {
            for unit in units {
                approvals.approval_unit_revoke(*unit)?;
                say(json!({ "unit": unit, "revoked": true }));
            }
        }
        (false, true, _) => {
            let Some(time) = args.until else {
                bail!("--all needs --until <time>, so an approval for every unit always ends");
            };
            let until = until::deadline_find(now, time);
            approvals.approval_all_add(until, note, reach)?;
            let (other_changes, beware) = match reach {
                Reach::Units => (None, None),
                Reach::Repository(name) => (Some(name.as_str()), Some(RELEASE)),
            };
            say(json!(UnitsApproved {
                unit: None,
                approved: "all",
                until: Some(until.to_rfc3339()),
                note,
                other_changes,
                beware,
                guarded: page.approvals_overruled(),
            }));
        }
        (false, false, units) if !units.is_empty() => {
            if args.until.is_some() {
                bail!("--until goes with --all: an approval of one unit ends when its change request merges");
            }
            for unit in units {
                approvals.approval_unit_add(*unit, note, now)?;
                say(json!(UnitsApproved {
                    unit: Some(*unit),
                    approved: "unit",
                    note,
                    guarded: page.approval_overruled(*unit),
                    ..UnitsApproved::default()
                }));
            }
        }
        (_, false, _) => bail!("name the units to approve, or use --all or --change-request"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approvals::tests::{at, store};
    use clap::Parser;

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        args: Args,
    }

    fn parse(words: &[&str]) -> Result<Args, clap::Error> {
        Cli::try_parse_from([&["approve"], words].concat()).map(|c| c.args)
    }

    #[test]
    fn all_without_until_is_an_error_and_approves_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let s = store(tmp.path());
        let err = approve(
            &s,
            &parse(&["--all"]).unwrap(),
            &Reach::Units,
            &PageHere::default(),
            at(1, 9),
            &mut |_| (),
        )
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("--all needs --until"),
            "{err:#}"
        );
        assert_eq!(s.approval_find(7, at(1, 9)).unwrap(), None);
    }

    #[test]
    fn a_time_already_past_today_ends_tomorrow() {
        let tmp = tempfile::tempdir().unwrap();
        let s = store(tmp.path());
        approve(
            &s,
            &parse(&["--all", "--until", "06:30"]).unwrap(),
            &Reach::Units,
            &PageHere::default(),
            at(1, 22),
            &mut |_| (),
        )
        .unwrap();
        let found = s.approval_find(7, at(1, 23)).unwrap().unwrap();
        let tomorrow = at(2, 6) + chrono::Duration::minutes(30);
        assert_eq!(found.until, Some(tomorrow));
        assert_eq!(s.approval_find(7, tomorrow).unwrap(), None);
    }

    #[test]
    fn a_message_whose_time_is_more_than_18_hours_ahead_came_too_late() {
        let late = |text: &str, now| Message::read(text).unwrap().time_check(now).is_err();
        let minute = Duration::minutes(1);
        for (text, now, expected) in [
            ("approve all until 18:00", at(1, 18) - minute, false),
            ("approve all until 18:00", at(1, 18), true),
            ("approve all until 18:00", at(1, 18) + minute, true),
            ("approve all until 18:00", at(2, 0) - minute, true),
            ("approve all until 18:00", at(2, 0), false),
            ("approve all until 06:30", at(1, 22), false),
            ("approve 34", at(1, 18), false),
        ] {
            assert_eq!(late(text, now), expected, "{text} at {now}");
        }
    }

    #[test]
    fn units_with_until_or_all_with_units_are_refused() {
        assert!(parse(&["7", "--all"]).is_err());
        assert!(parse(&["--revoke", "7", "--until", "06:30"]).is_err());
        assert!(parse(&["7", "--other-changes"]).is_err());
        assert!(parse(&["--other-changes"]).is_err());
        assert!(parse(&["--revoke", "--all", "--other-changes"]).is_err());
        assert!(parse(&["7", "--change-request", "34"]).is_err());
        assert!(parse(&["--all", "--change-request", "34"]).is_err());
        let tmp = tempfile::tempdir().unwrap();
        let args = parse(&["7", "--until", "06:30"]).unwrap();
        assert!(approve(
            &store(tmp.path()),
            &args,
            &Reach::Units,
            &PageHere::default(),
            at(1, 9),
            &mut |_| ()
        )
        .is_err());
        assert!(approve(
            &store(tmp.path()),
            &parse(&[]).unwrap(),
            &Reach::Units,
            &PageHere::default(),
            at(1, 9),
            &mut |_| (),
        )
        .is_err());
    }
}
