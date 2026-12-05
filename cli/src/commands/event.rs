use std::io::{ErrorKind, Write};
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use clap::Args as ClapArgs;
use serde_json::Value;

use crate::runlog::{self, RunLog};
use crate::{os, vcs};

/// How often the run log is read again while following it.
const POLL: Duration = Duration::from_millis(250);

#[derive(ClapArgs)]
#[command(after_help = "\
Prints each event of the repository's run log as one JSON line, oldest first: the fields
ns unit run printed for it, and `at`, when it was logged in seconds since the epoch. The
events are listed in docs/EVENTS.md.

Exits 0, also when --follow is interrupted, and 2 on a flag or value it does not know.

Example: ns event list --unit 5 --since 6h --follow")]
pub struct ListArgs {
    /// Print the events logged within this long before now: a number and s, m, h or d.
    #[arg(long, value_name = "DURATION", default_value = "24h", value_parser = duration_parse)]
    since: Duration,
    /// Print only this unit's events.
    #[arg(long, value_name = "N")]
    unit: Option<u64>,
    /// Go on printing each event as it is logged, until interrupted.
    #[arg(long)]
    follow: bool,
}

/// `30m`, `6h`: a whole number and one of `s`, `m`, `h` or `d`.
fn duration_parse(text: &str) -> Result<Duration, String> {
    let bad = || format!("{text:?} is not a duration such as 30s, 30m, 6h or 2d");
    let (last, _) = text.char_indices().last().ok_or_else(bad)?;
    let (number, unit) = text.split_at(last);
    let seconds = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3_600,
        "d" => 86_400,
        _ => return Err(bad()),
    };
    let number: u64 = number.parse().map_err(|_| bad())?;
    number
        .checked_mul(seconds)
        .map(Duration::from_secs)
        .ok_or_else(bad)
}

/// Prints the events of the repository's run log, as any `ns unit run` or `ns runner start` of it
/// wrote them, from the main checkout or any workspace. Only reads the log.
pub fn list(args: ListArgs) -> Result<()> {
    let vcs = vcs::get();
    let root = vcs.root_find(&std::env::current_dir()?)?;
    let log = RunLog::open(vcs.as_ref(), &root)?;
    match print(&log, &args) {
        // A reader that went away, such as `head`, is done with the events, and that is no error.
        Err(e)
            if e.downcast_ref::<std::io::Error>()
                .is_some_and(|io| io.kind() == ErrorKind::BrokenPipe) =>
        {
            Ok(())
        }
        printed => printed,
    }
}

fn print(log: &RunLog, args: &ListArgs) -> Result<()> {
    let os = os::get();
    // Caught before the first line, so a caller who saw one can stop `ns` and get its exit 0.
    let interrupted = args.follow.then(|| os.interrupt_catch()).transpose()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let since = now.saturating_sub(args.since.as_secs());
    let mut out = std::io::stdout().lock();
    let (events, mut offset) = log.events_from(0)?;
    for event in events {
        if event["at"].as_u64().is_some_and(|at| at >= since) {
            if let Some(line) = shown(&event, args.unit) {
                writeln!(out, "{line}")?;
            }
        }
    }
    let Some(interrupted) = interrupted else {
        return Ok(());
    };
    while !interrupted.load(Ordering::Relaxed) {
        os.sleep(POLL)?;
        let (events, next) = log.events_from(offset)?;
        offset = next;
        for line in events.iter().filter_map(|e| shown(e, args.unit)) {
            writeln!(out, "{line}")?;
        }
    }
    Ok(())
}

/// `event` as it is printed, when it is one of `unit`'s or no unit was asked for.
fn shown(event: &Value, unit: Option<u64>) -> Option<Value> {
    let printed = runlog::event_printed(event);
    match unit {
        Some(n) if printed["unit"] != n => None,
        Some(_) | None => Some(printed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duration_is_a_whole_number_and_a_unit_of_time() {
        assert_eq!(duration_parse("45s"), Ok(Duration::from_secs(45)));
        assert_eq!(duration_parse("30m"), Ok(Duration::from_secs(1_800)));
        assert_eq!(duration_parse("6h"), Ok(Duration::from_secs(21_600)));
        assert_eq!(duration_parse("2d"), Ok(Duration::from_secs(172_800)));
    }

    #[test]
    fn a_duration_with_no_number_no_unit_or_another_unit_is_refused() {
        for bad in [
            "",
            "h",
            "30",
            "6w",
            "-1h",
            "1.5h",
            "h6",
            "6é",
            "99999999999999999999d",
            "300000000000000d",
        ] {
            assert_eq!(
                duration_parse(bad),
                Err(format!(
                    "{bad:?} is not a duration such as 30s, 30m, 6h or 2d"
                )),
                "{bad}"
            );
        }
    }
}
