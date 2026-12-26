use anyhow::{bail, Result};
use chrono::NaiveTime;
use clap::Args as ClapArgs;
use serde_json::json;

use crate::approvals::{Approvals, FileApprovals};
use crate::record::Record;
use crate::{forge, os, record_approval, until, vcs};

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
    /// When `--all` ends, a time of day like 06:30; one already past today means tomorrow.
    #[arg(long, value_parser = until::time_parse, conflicts_with = "revoke")]
    until: Option<NaiveTime>,
    /// The person's words. They are kept with the approval of a merge and written to the run log with
    /// each merge it allows; those on a spec or a plan are in the comment on the unit.
    #[arg(long, conflicts_with = "revoke")]
    note: Option<String>,
    /// Remove the approvals of the units, or of every unit with `--all`, instead of adding.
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
    approve(&approvals, &args, os::get().time_now())
}

fn approve(
    approvals: &dyn Approvals,
    args: &Args,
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
            approvals.approval_all_add(until, note)?;
            println!(
                "{}",
                json!({ "approved": "all", "until": until.to_rfc3339(), "note": note })
            );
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
        (_, false, _) => bail!("name the units to approve, or use --all"),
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
        let err = approve(&s, &parse(&["--all"]).unwrap(), at(1, 9)).unwrap_err();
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
        let tmp = tempfile::tempdir().unwrap();
        let args = parse(&["7", "--until", "06:30"]).unwrap();
        assert!(approve(&store(tmp.path()), &args, at(1, 9)).is_err());
        assert!(approve(&store(tmp.path()), &parse(&[]).unwrap(), at(1, 9)).is_err());
    }
}
