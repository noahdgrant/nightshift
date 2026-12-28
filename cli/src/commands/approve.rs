use std::path::Path;

use anyhow::{bail, Result};
use chrono::NaiveTime;
use clap::Args as ClapArgs;
use serde_json::json;

use crate::approvals::{Approvals, FileApprovals, Reach};
use crate::forge::{ChangeRequestName, ChangeRequestPlace, Forge};
use crate::merge_holds::unit_of;
use crate::record::Record;
use crate::{forge, merge_guard, os, record_approval, until, vcs};

#[derive(ClapArgs)]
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

/// Approves, or with `--revoke` stops approving, the merge of change requests that wait for a
/// person, and prints one JSON line for each approval changed. The supervisor hook allows a merge
/// an approval covers. With `--spec` or `--plan` it approves that text of one unit instead, as a
/// comment on the unit.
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
    let approvals = FileApprovals::open(vcs.as_ref(), &root)?;
    if args.other_changes || !args.change_request.is_empty() && !args.revoke {
        let checkout = vcs.workspace_find(&std::env::current_dir()?)?;
        if !merge_guard::wanted(&checkout) {
            eprintln!("ns: {CHECKS_OFF}");
        }
    }
    if !args.change_request.is_empty() {
        return change_requests_approve(forge::get().as_ref(), &approvals, &root, &args);
    }
    let reach = if args.other_changes {
        Reach::Repository(forge::get().repository_name_get(&root)?)
    } else {
        Reach::Units
    };
    approve(&approvals, &args, &reach, os::get().time_now())
}

const CHECKS_OFF: &str = "sessions are still asked about the change requests ns did not make, for `before_merge` under `[check]` in .nightshift/nightshift.toml is false and nothing looks at their checks";

const RELEASE: &str =
    "This covers a release's change request too, unless the deploy page guards its merge.";

/// Approves the change requests `args` names, or takes their approvals back. When one of them cannot
/// be approved, none is.
fn change_requests_approve(
    forge: &dyn Forge,
    approvals: &dyn Approvals,
    root: &Path,
    args: &Args,
) -> Result<()> {
    if args.revoke {
        for number in &args.change_request {
            approvals.approval_change_request_revoke(*number)?;
            println!("{}", json!({ "change_request": number, "revoked": true }));
        }
        return Ok(());
    }
    let mut found = Vec::new();
    for number in &args.change_request {
        let place = ChangeRequestPlace {
            name: ChangeRequestName::Given(number.to_string()),
            repository: None,
        };
        let seen = forge.change_request_see(root, &place)?;
        if let Some(unit) = unit_of(&seen) {
            bail!("change request {number} is unit {unit}'s: run `ns unit approve {unit}`");
        }
        if !seen.head.own {
            bail!("change request {number} is from a fork, and no approval given beforehand covers one: merge it yourself");
        }
        found.push((number, seen));
    }
    let note = args.note.as_deref();
    for (number, seen) in &found {
        approvals.approval_change_request_add(**number, seen, note)?;
        println!(
            "{}",
            json!({ "change_request": number, "approved": "change_request", "commit": seen.commit, "note": note })
        );
    }
    Ok(())
}

fn approve(
    approvals: &dyn Approvals,
    args: &Args,
    reach: &Reach,
    now: chrono::DateTime<chrono::Local>,
) -> Result<()> {
    let note = args.note.as_deref();
    match (args.revoke, args.all, args.units.as_slice()) {
        (true, true, _) => {
            approvals.approval_revoke_all()?;
            println!("{}", json!({ "revoked": "all" }));
        }
        (true, false, units) if !units.is_empty() => {
            for unit in units {
                approvals.approval_unit_revoke(*unit)?;
                println!("{}", json!({ "unit": unit, "revoked": true }));
            }
        }
        (false, true, _) => {
            let Some(time) = args.until else {
                bail!("--all needs --until <time>, so an approval for every unit always ends");
            };
            let until = until::deadline_find(now, time);
            approvals.approval_all_add(until, note, reach)?;
            let mut event = json!({ "approved": "all", "until": until.to_rfc3339(), "note": note });
            match reach {
                Reach::Units => {}
                Reach::Repository(name) => {
                    event["other_changes"] = json!(name);
                    event["beware"] = json!(RELEASE);
                }
            }
            println!("{event}");
        }
        (false, false, units) if !units.is_empty() => {
            if args.until.is_some() {
                bail!("--until goes with --all: an approval of one unit ends when its change request merges");
            }
            for unit in units {
                approvals.approval_unit_add(*unit, note, now)?;
                println!(
                    "{}",
                    json!({ "unit": unit, "approved": "unit", "note": note })
                );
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
        let err = approve(&s, &parse(&["--all"]).unwrap(), &Reach::Units, at(1, 9)).unwrap_err();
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
            at(1, 22),
        )
        .unwrap();
        let found = s.approval_find(7, at(1, 23)).unwrap().unwrap();
        let tomorrow = at(2, 6) + chrono::Duration::minutes(30);
        assert_eq!(found.until, Some(tomorrow));
        assert_eq!(s.approval_find(7, tomorrow).unwrap(), None);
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
        assert!(approve(&store(tmp.path()), &args, &Reach::Units, at(1, 9)).is_err());
        assert!(approve(
            &store(tmp.path()),
            &parse(&[]).unwrap(),
            &Reach::Units,
            at(1, 9)
        )
        .is_err());
    }
}
