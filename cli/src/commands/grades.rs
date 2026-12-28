use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use clap::Args as ClapArgs;

use crate::finding_outcomes::{self, FINDINGS_FILE};
use crate::runlog::RunLog;
use crate::stages::{self, Checks, Intents};
use crate::states::retrospective::GRADES_FILE;
use crate::transcripts::Transcripts;
use crate::{checks, escapes, forge, grades, harness, manifest, vcs};

#[derive(ClapArgs)]
#[command(after_help = "\
In the tables of rubrics, the number in brackets is how many grades there are. In `Cycle
time and tokens`, a cycle runs from a unit's first move to its merge, with the time it waited for a
person, and tokens are input and output, without what was read from or written to a cache.")]
pub struct Args {
    /// How many ISO weeks back to show, the current one included.
    #[arg(long, default_value_t = 8)]
    weeks: u32,
    /// Print one JSON line for each rubric and period, model, stage, review-round, finding-outcome, wait, cycle and unmerged-token line instead of the tables.
    #[arg(long)]
    json: bool,
}

/// Prints each rubric's pass rate and number of grades per ISO week, per `ns` version and per
/// model of the unit's last `build` session, from `grades.jsonl`, then the tables per ISO week that
/// the run log fills, one of them with the escaped defects of `grades.jsonl`, and the one of what came
/// of the review findings in [`FINDINGS_FILE`]. What became of the
/// units filed in those weeks is asked of the forge, in one call. Changes nothing and starts no session.
pub fn run(args: Args) -> Result<()> {
    let vcs = vcs::get();
    let root = vcs.root_find(&std::env::current_dir()?)?;
    let level = manifest::retrospective_share_read(&root)?;
    let events = RunLog::sibling_open(&*vcs, &root, GRADES_FILE)?.events()?;
    let entries = grades::parse(&events);
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
    let runs = RunLog::open(&*vcs, &root)?.events()?;
    let findings = RunLog::sibling_open(&*vcs, &root, FINDINGS_FILE)?.events()?;
    let harness = harness::get();
    let transcripts = Transcripts::open(&*vcs, &root)?;
    // The tokens of a unit's kept sessions; `None` when none is kept or none says its tokens.
    let kept = |unit: &str| {
        let texts: Vec<String> = transcripts
            .sessions(unit)
            .ok()?
            .iter()
            .filter_map(|s| std::fs::read(&s.path).ok())
            .map(|raw| String::from_utf8_lossy(&raw).into_owned())
            .collect();
        grades::kept_tokens(&*harness, &texts)
    };
    let since = now - i64::from(args.weeks) * 7 * 86_400;
    // The rest needs no network, so a forge that cannot be asked costs only this number.
    let filed = forge::get().unit_filed_list(&root, since);
    let intents = match &filed {
        Ok(filed) => Intents::Filed(filed),
        Err(e) => {
            eprintln!("ns: the forge did not say what became of the units filed, so the intent stage has no number: {e:#}");
            Intents::Silent
        }
    };
    let checks = match checks::command_find(&root)? {
        Some(_) => Checks::Run,
        None => Checks::Missing,
    };
    let report = grades::report(&entries, now, args.weeks)
        .with_stages(stages::rows(&runs, &intents, checks, now, args.weeks))
        .with_reviews(&runs, &escapes::parse(&events), now, args.weeks)
        .with_findings(finding_outcomes::rows(&findings, now, args.weeks))
        .with_waits(&runs, now, args.weeks)
        .with_cycles(&runs, &entries, &kept, now, args.weeks, level);
    if args.json {
        for line in report.json_lines() {
            println!("{line}");
        }
        return Ok(());
    }
    if entries.is_empty() {
        println!("There are no grades yet.");
    } else if report.has_no_grades() {
        println!("There are no grades in the last {} weeks.", args.weeks);
    }
    print!("{}", report.render());
    Ok(())
}
