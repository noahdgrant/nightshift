//! The command a person sets in `[notify]` never changes what happens to a unit or a night: whatever
//! goes wrong with it is logged and `ns` goes on. Every move is also written to the run log, whether
//! or not a command is set, so that `ns unit wait` in another process sees it.

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use serde::Serialize;
use serde_json::{json, Value};

use crate::forge::Forge;
use crate::os::Os;
use crate::runlog::{Entry, RunLog};
use crate::{loose, workspace};

const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Stuck,
    WaitingForHuman,
    Merged,
    NightEnded,
    /// `ns unit wait` reports it; no command is run for it.
    Offer,
    /// A unit's run ended without moving it: a usage limit, a stop by request or the runner's stop.
    Stopped,
    NotMerged,
    /// `ns unit wait` reports it; no command is run for it, for it needs nobody.
    WaitsForUnit,
}

impl Move {
    pub const ALL: [Move; 8] = [
        Move::Stuck,
        Move::WaitingForHuman,
        Move::Merged,
        Move::NightEnded,
        Move::Offer,
        Move::Stopped,
        Move::NotMerged,
        Move::WaitsForUnit,
    ];

    pub const NOTIFIED: [Move; 6] = [
        Move::Stuck,
        Move::WaitingForHuman,
        Move::Merged,
        Move::NightEnded,
        Move::Stopped,
        Move::NotMerged,
    ];

    /// A setting a person made before the other moves existed keeps telling what it told.
    pub const DEFAULT: [Move; 4] = [
        Move::Stuck,
        Move::WaitingForHuman,
        Move::Merged,
        Move::NightEnded,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Move::Stuck => "stuck",
            Move::WaitingForHuman => "waiting_for_human",
            Move::Merged => "merged",
            Move::NightEnded => "night_ended",
            Move::Offer => "offer",
            Move::Stopped => "stopped",
            Move::NotMerged => "not_merged",
            Move::WaitsForUnit => "waits_for_unit",
        }
    }

    pub fn parse(name: &str) -> Option<Move> {
        Move::ALL.into_iter().find(|m| m.name() == name)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Settings {
    pub command: String,
    pub on: Vec<Move>,
}

pub enum Facts<'a> {
    Unit {
        unit: u64,
        title: &'a str,
        state: &'a str,
        /// Empty when nothing says.
        reason: &'a str,
        /// Of the change request when there is one, else of the unit.
        url: &'a str,
    },
    Night {
        summary: &'a Path,
    },
}

pub struct UnitFound {
    pub title: String,
    pub url: String,
}

/// Empty when the forge cannot say, so the move is still logged for `ns unit wait`.
pub fn unit_find(forge: &dyn Forge, root: &Path, unit: u64) -> UnitFound {
    let (title, unit_url) = match forge.unit_get(root, unit) {
        Ok(unit) => (unit.title, unit.url),
        Err(e) => {
            eprintln!("ns: cannot get unit {unit} to tell about it: {e:#}");
            (String::new(), String::new())
        }
    };
    let branch = workspace::locate(root, &unit.to_string()).map(|w| w.branch);
    let url = match branch.map(|b| forge.change_request_get(root, &b)) {
        Ok(Ok(Some(cr))) => cr.url,
        _ => unit_url,
    };
    UnitFound { title, url }
}

pub fn notify(os: &dyn Os, log: &RunLog, settings: Option<&Settings>, mv: Move, facts: &Facts) {
    notify_within(os, log, settings, mv, facts, TIMEOUT);
}

fn notify_within(
    os: &dyn Os,
    log: &RunLog,
    settings: Option<&Settings>,
    mv: Move,
    facts: &Facts,
    timeout: Duration,
) {
    if let Err(e) = log.append(&attention_event(mv, facts)) {
        eprintln!("ns: cannot log that {} happened: {e:#}", mv.name());
    }
    let Some(settings) = settings.filter(|s| s.on.contains(&mv)) else {
        return;
    };
    let unit = match facts {
        Facts::Unit { unit, .. } => Some(unit.to_string()),
        Facts::Night { .. } => None,
    };
    if let Some(unit) = &unit {
        match log.notified(unit, mv.name()) {
            Ok(true) => return,
            Ok(false) => {}
            Err(e) => eprintln!("ns: cannot read the run log to see who was told: {e:#}"),
        }
        // Before the command, so a move is never told twice, even when the command is slow to die.
        if let Err(e) = log.notified_append(unit, mv.name()) {
            eprintln!("ns: cannot note that {} was told: {e:#}", mv.name());
        }
    }
    if let Err(e) = command_run(os, settings, mv, facts, timeout) {
        let event = json!(NotifyFailed {
            notify: "failed",
            mv: mv.name(),
            reason: format!("{e:#}"),
            unit,
        });
        eprintln!("ns: the notify command failed: {e:#}");
        if let Err(e) = log.append(&event) {
            eprintln!("ns: cannot log it: {e:#}");
        }
    }
}

#[derive(Serialize)]
struct NotifyFailed {
    notify: &'static str,
    #[serde(rename = "move")]
    mv: &'static str,
    reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    unit: Option<String>,
}

fn attention_event(mv: Move, facts: &Facts) -> Value {
    match facts {
        Facts::Unit {
            unit,
            title,
            state,
            reason,
            url,
        } => json!({
            "attention": mv.name(),
            "unit": unit.to_string(),
            "title": title,
            "state": state,
            "reason": reason,
            "url": url,
        }),
        Facts::Night { summary } => json!({
            "attention": mv.name(),
            "summary": summary.display().to_string(),
        }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Units {
    All,
    One(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Now,
    /// In seconds since the epoch.
    Since(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timeout {
    Never,
    After(Duration),
}

pub struct Watch<'a> {
    log: &'a RunLog,
    units: Units,
    on: Vec<Move>,
    since: u64,
    offset: u64,
}

#[derive(Debug, PartialEq)]
pub struct Found {
    /// As `ns unit wait` prints it.
    pub event: Value,
    /// The id of an offer.
    pub offer: Option<String>,
}

impl<'a> Watch<'a> {
    pub fn start(log: &'a RunLog, units: Units, on: Vec<Move>, start: Start) -> Result<Watch<'a>> {
        let (offset, since) = match start {
            Start::Now => (log.end()?, 0),
            Start::Since(at) => (0, at),
        };
        Ok(Watch {
            log,
            units,
            on,
            since,
            offset,
        })
    }

    pub fn next(&mut self, timeout: Timeout, poll: Duration) -> Result<Option<Found>> {
        let started = Instant::now();
        loop {
            let (events, offset) = self.log.events_from(self.offset)?;
            self.offset = offset;
            if let Some(found) = events.into_iter().find_map(|e| self.matched(e)) {
                return Ok(Some(found));
            }
            let wait = match timeout {
                Timeout::Never => poll,
                Timeout::After(limit) => match limit.checked_sub(started.elapsed()) {
                    Some(left) if !left.is_zero() => left.min(poll),
                    _ => return Ok(None),
                },
            };
            std::thread::sleep(wait);
        }
    }

    /// `wanted` is given the offer's id and how many times that id has been logged up to it, since
    /// an id is made again after a usage limit and on a later night.
    ///
    /// A batch of offers is logged at once, so a wait started again after it reported one finds the
    /// rest here and not in what is logged after it starts.
    pub fn offer_find(&self, wanted: impl Fn(&str, usize) -> bool) -> Result<Option<Found>> {
        let (events, _) = self.log.events_from(0)?;
        let mut seen: HashMap<String, usize> = HashMap::new();
        Ok(events.into_iter().find_map(|e| {
            let entry: Entry = loose::object_read(e.clone())?;
            let id = entry.offer.read()?.clone();
            if entry.attention.is_there() {
                return None;
            }
            let times = seen.entry(id.clone()).or_default();
            *times = times.saturating_add(1);
            if !wanted(&id, *times) {
                return None;
            }
            self.matched(e)
        }))
    }

    pub fn offer_count(&self, id: &str) -> Result<usize> {
        let entries = self.log.entries()?;
        Ok(entries
            .iter()
            .filter(|e| !e.attention.is_there() && e.offer.text() == Some(id))
            .count())
    }

    fn matched(&self, mut event: Value) -> Option<Found> {
        let entry: Entry = loose::object_read(event.clone())?;
        let mv = if entry.attention.is_there() {
            Move::parse(entry.attention.text()?)?
        } else if entry.offer.is_there() {
            Move::Offer
        } else {
            return None;
        };
        if !self.on.contains(&mv) || entry.at_unsigned().unwrap_or(0) < self.since {
            return None;
        }
        let of_a_unit = match mv {
            Move::Stuck
            | Move::WaitingForHuman
            | Move::Merged
            | Move::Offer
            | Move::Stopped
            | Move::NotMerged
            | Move::WaitsForUnit => true,
            Move::NightEnded => false,
        };
        if let (Units::One(unit), true) = (self.units, of_a_unit) {
            if !entry.is_of(&unit.to_string()) {
                return None;
            }
        }
        let fields = event.as_object_mut()?;
        fields.remove("attention");
        fields.insert("move".into(), mv.name().into());
        let offer = match mv {
            Move::Offer => entry.offer.read().cloned(),
            Move::Stuck
            | Move::WaitingForHuman
            | Move::Merged
            | Move::NightEnded
            | Move::Stopped
            | Move::NotMerged
            | Move::WaitsForUnit => None,
        };
        Some(Found { event, offer })
    }
}

const FACT_VARS: [&str; 6] = [
    "NS_NOTIFY_UNIT",
    "NS_NOTIFY_TITLE",
    "NS_NOTIFY_STATE",
    "NS_NOTIFY_REASON",
    "NS_NOTIFY_URL",
    "NS_NOTIFY_SUMMARY",
];

fn command_run(
    os: &dyn Os,
    settings: &Settings,
    mv: Move,
    facts: &Facts,
    timeout: Duration,
) -> Result<()> {
    let mut cmd = os.shell_command(&settings.command);
    // Its output would mix into the events `ns` prints.
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for var in FACT_VARS {
        cmd.env_remove(var);
    }
    cmd.env("NS_NOTIFY_MOVE", mv.name());
    match facts {
        Facts::Unit {
            unit,
            title,
            state,
            reason,
            url,
        } => {
            cmd.env("NS_NOTIFY_UNIT", unit.to_string())
                .env("NS_NOTIFY_TITLE", title)
                .env("NS_NOTIFY_STATE", state)
                .env("NS_NOTIFY_REASON", reason)
                .env("NS_NOTIFY_URL", url);
        }
        Facts::Night { summary } => {
            cmd.env("NS_NOTIFY_SUMMARY", summary);
        }
    }
    match os.process_run(cmd, &[], timeout)?.success {
        Some(true) => Ok(()),
        Some(false) => bail!("the command exited with failure"),
        None => bail!(
            "the command ran past {} seconds and was killed",
            timeout.as_secs()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::os;

    struct Fixture {
        tmp: tempfile::TempDir,
        log: RunLog,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let log = RunLog::at(tmp.path().join("runs.jsonl"));
        Fixture { tmp, log }
    }

    fn settings(command: &str, on: &[Move]) -> Settings {
        Settings {
            command: command.into(),
            on: on.to_vec(),
        }
    }

    fn unit_facts() -> Facts<'static> {
        Facts::Unit {
            unit: 7,
            title: "a title; $(touch pwned)",
            state: "stuck",
            reason: "failed",
            url: "https://example.com/7",
        }
    }

    fn run(f: &Fixture, s: &Settings, mv: Move, facts: &Facts, timeout: Duration) {
        notify_within(os::get().as_ref(), &f.log, Some(s), mv, facts, timeout);
    }

    const LONG: Duration = Duration::from_mins(1);

    fn dump_command(f: &Fixture) -> String {
        let out = f.tmp.path().join("out");
        format!(
            "env | grep '^NS_NOTIFY_' | sort >> {}; echo --- >> {}",
            out.display(),
            out.display()
        )
    }

    fn dumped(f: &Fixture) -> String {
        std::fs::read_to_string(f.tmp.path().join("out")).unwrap_or_default()
    }

    #[test]
    fn a_unit_move_gives_the_command_every_fact_in_its_environment() {
        let f = fixture();
        let s = settings(&dump_command(&f), &Move::ALL);
        run(&f, &s, Move::Stuck, &unit_facts(), LONG);
        assert_eq!(
            dumped(&f),
            "NS_NOTIFY_MOVE=stuck\nNS_NOTIFY_REASON=failed\nNS_NOTIFY_STATE=stuck\n\
             NS_NOTIFY_TITLE=a title; $(touch pwned)\nNS_NOTIFY_UNIT=7\n\
             NS_NOTIFY_URL=https://example.com/7\n---\n"
        );
        assert!(!f.tmp.path().join("pwned").exists());
    }

    #[test]
    fn a_night_gives_the_summary_path_and_no_unit() {
        let f = fixture();
        let s = settings(&dump_command(&f), &Move::ALL);
        let summary = Path::new("/state/night-2026-11-17.md");
        run(&f, &s, Move::NightEnded, &Facts::Night { summary }, LONG);
        assert_eq!(
            dumped(&f),
            "NS_NOTIFY_MOVE=night_ended\nNS_NOTIFY_SUMMARY=/state/night-2026-11-17.md\n---\n"
        );
    }

    #[test]
    fn a_move_not_in_on_and_absent_settings_run_nothing() {
        let f = fixture();
        let s = settings(&dump_command(&f), &[Move::Merged]);
        run(&f, &s, Move::Stuck, &unit_facts(), LONG);
        notify_within(
            os::get().as_ref(),
            &f.log,
            None,
            Move::Stuck,
            &unit_facts(),
            LONG,
        );
        assert_eq!(dumped(&f), "");
    }

    #[test]
    fn a_move_notifies_once_per_unit_but_another_move_still_does() {
        let f = fixture();
        let s = settings(&dump_command(&f), &Move::ALL);
        run(&f, &s, Move::Stuck, &unit_facts(), LONG);
        run(&f, &s, Move::Stuck, &unit_facts(), LONG);
        assert_eq!(dumped(&f).matches("---").count(), 1);
        run(&f, &s, Move::Merged, &unit_facts(), LONG);
        assert_eq!(dumped(&f).matches("---").count(), 2);
        let other = Facts::Unit {
            unit: 8,
            title: "t",
            state: "stuck",
            reason: "",
            url: "u",
        };
        run(&f, &s, Move::Stuck, &other, LONG);
        assert_eq!(dumped(&f).matches("---").count(), 3);
    }

    #[test]
    fn a_command_that_fails_cannot_start_or_is_slow_only_leaves_a_log_line() {
        for (command, timeout) in [
            ("exit 1", LONG),
            ("no-such-program-anywhere", LONG),
            ("sleep 600", Duration::from_millis(200)),
        ] {
            let f = fixture();
            let s = settings(command, &Move::ALL);
            run(&f, &s, Move::Stuck, &unit_facts(), timeout);
            let failed: Vec<_> = f
                .log
                .events()
                .unwrap()
                .into_iter()
                .filter(|e| e["notify"] == "failed")
                .collect();
            assert_eq!(failed.len(), 1, "{command}");
            assert_eq!(failed[0]["move"], "stuck", "{command}");
            assert_eq!(failed[0]["unit"], "7", "{command}");
            assert!(failed[0]["reason"].as_str().unwrap().len() > 3, "{command}");
        }
    }

    #[test]
    fn the_reason_says_why_it_failed() {
        let f = fixture();
        run(
            &f,
            &settings("sleep 600", &Move::ALL),
            Move::Stuck,
            &unit_facts(),
            Duration::from_millis(100),
        );
        let events = f.log.events().unwrap();
        let reason = events.iter().find(|e| e["notify"] == "failed").unwrap()["reason"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(reason.contains("killed"), "{reason}");
    }

    fn variables(text: &str) -> std::collections::BTreeSet<String> {
        let mut names = std::collections::BTreeSet::new();
        for after in text.split("NS_NOTIFY_").skip(1) {
            let name = after
                .split(|c: char| !c.is_ascii_uppercase() && c != '_')
                .next();
            names.insert(format!("NS_NOTIFY_{}", name.unwrap()));
        }
        names
    }

    #[test]
    fn the_help_of_runner_start_shows_the_variables_the_command_gets_and_the_moves() {
        let code = include_str!("notify.rs");
        let (code, _) = code.split_once("#[cfg(test)]").unwrap();
        let help = crate::commands::auto::HELP;
        assert_eq!(variables(help), variables(code));
        assert_eq!(variables(code).len(), 7);
        let default = Move::DEFAULT.map(|m| format!("{:?}", m.name())).join(", ");
        assert!(help.contains(&format!("on = [{default}]")), "{help}");
        for m in Move::NOTIFIED {
            assert!(help.contains(m.name()), "{}", m.name());
        }
    }

    #[test]
    fn the_move_names_parse_back() {
        for m in Move::ALL {
            assert_eq!(Move::parse(m.name()), Some(m));
        }
        assert_eq!(Move::parse("asleep"), None);
    }

    const NO_WAIT: Timeout = Timeout::After(Duration::ZERO);
    const POLL: Duration = Duration::from_millis(10);

    fn stuck(f: &Fixture, unit: u64) {
        let facts = Facts::Unit {
            unit,
            title: "Add a thing",
            state: "stuck",
            reason: "failed",
            url: "https://example.com/7",
        };
        notify_within(os::get().as_ref(), &f.log, None, Move::Stuck, &facts, LONG);
    }

    fn without_at(mut event: Value) -> Value {
        event.as_object_mut().unwrap().remove("at");
        event
    }

    #[test]
    fn a_move_with_no_command_set_is_still_written_with_its_facts() {
        let f = fixture();
        stuck(&f, 7);
        let summary = Path::new("/state/night.md");
        notify_within(
            os::get().as_ref(),
            &f.log,
            None,
            Move::NightEnded,
            &Facts::Night { summary },
            LONG,
        );
        let events: Vec<_> = f
            .log
            .events()
            .unwrap()
            .into_iter()
            .map(without_at)
            .collect();
        assert_eq!(
            events,
            [
                json!({"attention": "stuck", "unit": "7", "title": "Add a thing", "state": "stuck",
                       "reason": "failed", "url": "https://example.com/7"}),
                json!({"attention": "night_ended", "summary": "/state/night.md"}),
            ]
        );
    }

    #[test]
    fn a_watch_reports_a_move_made_after_it_started_with_the_facts_the_command_gets() {
        let f = fixture();
        let mut watch = Watch::start(&f.log, Units::All, Move::ALL.to_vec(), Start::Now).unwrap();
        stuck(&f, 7);
        let found = watch.next(NO_WAIT, POLL).unwrap().unwrap();
        assert!(found.event["at"].as_u64().unwrap() > 1_700_000_000);
        assert_eq!(
            without_at(found.event),
            json!({"move": "stuck", "unit": "7", "title": "Add a thing", "state": "stuck",
                   "reason": "failed", "url": "https://example.com/7"})
        );
        assert_eq!(watch.next(NO_WAIT, POLL).unwrap(), None);
    }

    #[test]
    fn a_watch_ignores_a_move_made_before_it_started_unless_asked_since() {
        let f = fixture();
        stuck(&f, 7);
        let mut now = Watch::start(&f.log, Units::All, Move::ALL.to_vec(), Start::Now).unwrap();
        assert_eq!(now.next(NO_WAIT, POLL).unwrap(), None);
        let mut since =
            Watch::start(&f.log, Units::All, Move::ALL.to_vec(), Start::Since(0)).unwrap();
        assert_eq!(
            since.next(NO_WAIT, POLL).unwrap().unwrap().event["unit"],
            "7"
        );
        let mut later = Watch::start(
            &f.log,
            Units::All,
            Move::ALL.to_vec(),
            Start::Since(u64::MAX),
        )
        .unwrap();
        assert_eq!(later.next(NO_WAIT, POLL).unwrap(), None);
    }

    #[test]
    fn a_watch_of_one_unit_skips_others_but_not_the_night() {
        let f = fixture();
        let mut watch =
            Watch::start(&f.log, Units::One(8), Move::ALL.to_vec(), Start::Now).unwrap();
        stuck(&f, 7);
        assert_eq!(watch.next(NO_WAIT, POLL).unwrap(), None);
        stuck(&f, 8);
        assert_eq!(
            watch.next(NO_WAIT, POLL).unwrap().unwrap().event["unit"],
            "8"
        );
        let summary = Path::new("/s.md");
        notify_within(
            os::get().as_ref(),
            &f.log,
            None,
            Move::NightEnded,
            &Facts::Night { summary },
            LONG,
        );
        assert_eq!(
            watch.next(NO_WAIT, POLL).unwrap().unwrap().event["move"],
            "night_ended"
        );
    }

    #[test]
    fn a_watch_skips_moves_not_in_on_and_lines_that_are_no_move() {
        let f = fixture();
        let mut watch = Watch::start(&f.log, Units::All, vec![Move::Merged], Start::Now).unwrap();
        stuck(&f, 7);
        f.log
            .append(&json!({"unit": "7", "from": "build", "to": "review"}))
            .unwrap();
        f.log
            .append(&json!({"attention": "asleep", "unit": "7"}))
            .unwrap();
        assert_eq!(watch.next(NO_WAIT, POLL).unwrap(), None);
        let short = Timeout::After(Duration::from_millis(30));
        assert_eq!(watch.next(short, POLL).unwrap(), None);
    }

    #[test]
    fn a_watch_that_never_times_out_returns_once_a_move_is_there() {
        let f = fixture();
        let mut watch = Watch::start(&f.log, Units::All, Move::ALL.to_vec(), Start::Now).unwrap();
        stuck(&f, 7);
        let found = watch.next(Timeout::Never, POLL).unwrap().unwrap();
        assert_eq!(found.event["move"], "stuck");
    }
}
