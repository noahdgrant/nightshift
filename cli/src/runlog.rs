//! What every unit has done, one JSON line per move, kept with the repository's other `ns` state
//! so it outlives the unit's workspace. A unit that stopped is resumed from its last move.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde_json::Value;

use crate::state::{State, RETIRED};
use crate::vcs::Vcs;

/// What `ship` did, for the risk classifier's hold, to the label of a change request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskLabel {
    /// It put on a label that was not there.
    Added,
    /// It took that one off, or found it gone.
    Removed,
}

impl RiskLabel {
    fn name(self) -> &'static str {
        match self {
            RiskLabel::Added => "added",
            RiskLabel::Removed => "removed",
        }
    }

    fn parse(name: &str) -> Option<RiskLabel> {
        [RiskLabel::Added, RiskLabel::Removed]
            .into_iter()
            .find(|label| label.name() == name)
    }
}

pub struct RunLog {
    path: PathBuf,
}

/// Where a unit picks up.
#[derive(Debug, PartialEq, Eq)]
pub enum Resume {
    /// The unit has never run.
    Fresh,
    /// The unit stopped at this state, and starts it again.
    At(State),
    /// The unit got stuck in this state. Where it picks up is for the caller to decide.
    Stuck(State),
    /// `ship` left the unit's change request for a person to merge. It goes on once it has.
    WaitingForMerge,
    /// The unit reached `done`.
    Finished,
}

/// One move of a unit from a state to the next.
#[derive(Debug, PartialEq, Eq)]
pub struct Move {
    /// The state it left. `None` when the log's entry has none that is a state: only a unit that
    /// is resumed from `stuck` needs it, so nothing else fails for want of it.
    pub from: Option<State>,
    pub to: State,
    /// When the log recorded it, in seconds since the epoch.
    pub at: Option<u64>,
    /// Why the unit did not go on to the next state. `None` when it did, or the log gives none
    /// that is known.
    pub reason: Option<Reason>,
}

/// What a person decides for a unit whose review still found the work wanting after its last
/// round. `ns unit run --decide` takes it, and the run log keeps it as a `decided` event.
#[derive(Debug, PartialEq, Eq, Clone, Copy, clap::ValueEnum)]
pub enum Decision {
    /// Ship the change as it is. Its change request is labeled `accepted-with-findings`.
    Accept,
    /// Send it back to `build`, which is told `--note` with the open findings.
    Build,
    /// Close the unit and run nothing.
    Close,
}

impl Decision {
    /// The word `--decide` takes and the `decided` event holds.
    pub fn name(self) -> &'static str {
        match self {
            Decision::Accept => "accept",
            Decision::Build => "build",
            Decision::Close => "close",
        }
    }

    fn parse(text: &str) -> Option<Decision> {
        [Decision::Accept, Decision::Build, Decision::Close]
            .into_iter()
            .find(|d| d.name() == text)
    }
}

/// The commits the last proof and the last review of a unit passed, each `None` when it did
/// not pass or no log entry says what it judged.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Judged {
    pub proven: Option<String>,
    pub reviewed: Option<String>,
    /// For each commit that was judged or stands for one that was, passed or not, the commit its
    /// diff was taken from. `None` when no log entry says it.
    pub bases: HashMap<String, Option<String>>,
    /// Whether `reviewed` comes from the change request of a person, and not from a review.
    pub taken_over: bool,
}

impl Judged {
    /// What a sentence that goes on with `reviewed` says of it first.
    pub fn reviewed_say(&self) -> &'static str {
        if self.taken_over {
            "the commit ns took over from a person is"
        } else {
            "the last review passed"
        }
    }
}

/// The `verdict` of the entry that notes the commit of a change request a person opened, and the
/// `base` it stood on, when `ns` took it over: no check judged it, and the person's word stands for
/// one.
const TAKEN_OVER: &str = "TAKEN_OVER";

/// What `ns` notes of a commit of the unit's branch on the remote.
#[derive(Debug, Clone, Copy)]
pub enum Published {
    /// It is about to push the commit, which a run that is killed may still have done.
    Pushing,
    /// It pushed the commit.
    Pushed,
}

impl Published {
    fn name(self) -> &'static str {
        match self {
            Published::Pushing => "pushing",
            Published::Pushed => "pushed",
        }
    }
}

/// Why a unit went back to a state or got stuck.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Reason {
    /// The state ran and its checks found the work wanting.
    Failed,
    /// The state kept returning an error: the harness, the forge or the clock let it down.
    WentWrong,
    /// The review could not prove every requirement, twice.
    Inconclusive,
    /// Review still failed after `[review] max_rounds` rounds, and a person decides.
    MaxRounds,
    /// The base branch moved more often than the unit could keep up with.
    BaseMoved,
    /// `ship` found the unit's branch at a commit that the last proof and review did not both
    /// pass.
    Unreviewed,
    /// CI itself failed the change request's checks: they were cancelled, timed out or never
    /// started, also when run again.
    ChecksInfra,
    /// `ship` left the change request for a person to merge. Nothing failed.
    WaitingForHuman,
}

impl Reason {
    /// What a person reads in the morning for a unit that got stuck for this reason.
    pub fn describe(self) -> &'static str {
        match self {
            Reason::Failed => "a state ran and its checks found the work wanting",
            Reason::WentWrong => {
                "a state kept going wrong: the harness, the forge or the clock let it down"
            }
            Reason::Inconclusive => "the review could not prove every requirement, twice",
            Reason::MaxRounds => {
                "review still found work wanting after its last round, and a person decides"
            }
            Reason::BaseMoved => {
                "the base branch moved more often than the unit could keep up with"
            }
            Reason::Unreviewed => {
                "the unit's branch kept moving to commits that no review had passed"
            }
            Reason::ChecksInfra => {
                "CI itself kept failing the change request's checks: cancelled, timed out or never started"
            }
            Reason::WaitingForHuman => "the change request waits for a person to merge it",
        }
    }

    /// The word the run log and `ns unit list` use for the reason.
    pub fn name(self) -> &'static str {
        match self {
            Reason::Failed => "failed",
            Reason::WentWrong => "went_wrong",
            Reason::Inconclusive => "inconclusive",
            Reason::MaxRounds => "max_rounds",
            Reason::BaseMoved => "base_moved",
            Reason::Unreviewed => "unreviewed",
            Reason::ChecksInfra => "checks_infra",
            Reason::WaitingForHuman => "waiting_for_human",
        }
    }

    pub fn parse(text: &str) -> Option<Reason> {
        match text {
            "failed" => Some(Reason::Failed),
            "went_wrong" => Some(Reason::WentWrong),
            "inconclusive" => Some(Reason::Inconclusive),
            "max_rounds" => Some(Reason::MaxRounds),
            "base_moved" => Some(Reason::BaseMoved),
            "unreviewed" => Some(Reason::Unreviewed),
            "checks_infra" => Some(Reason::ChecksInfra),
            "waiting_for_human" => Some(Reason::WaitingForHuman),
            _ => None,
        }
    }
}

/// `event` as `ns` prints it: `unit` is a number, as on every line `ns` prints. The run log keeps
/// it as the string it has always held there, so its readers and the logs already written agree.
pub fn event_printed(event: &Value) -> Value {
    let mut printed = event.clone();
    if let Some(number) = event["unit"].as_str().and_then(|u| u.parse::<u64>().ok()) {
        printed["unit"] = number.into();
    }
    printed
}

impl RunLog {
    pub fn open(vcs: &dyn Vcs, root: &Path) -> Result<RunLog> {
        Ok(RunLog {
            path: vcs.state_dir_find(root)?.join("runs.jsonl"),
        })
    }

    /// The log kept in `path`.
    #[cfg(test)]
    pub fn at(path: PathBuf) -> RunLog {
        RunLog { path }
    }

    /// A JSON-lines file named `name` in the same state directory, appended to like the run log.
    pub fn sibling_open(vcs: &dyn Vcs, root: &Path, name: &str) -> Result<RunLog> {
        Ok(RunLog {
            path: vcs.state_dir_find(root)?.join(name),
        })
    }

    /// Makes the file, when it is not there yet, one that only this user can read.
    pub fn private_ensure(&self) -> Result<()> {
        if self.path.exists() {
            return Ok(());
        }
        let dir = self.path.parent().context("the run log has no directory")?;
        std::fs::create_dir_all(dir)?;
        // A temporary file is this user's alone, and keeps that when it gets its name.
        match tempfile::NamedTempFile::new_in(dir)?.persist_noclobber(&self.path) {
            Err(e) if e.error.kind() != std::io::ErrorKind::AlreadyExists => {
                Err(e.error).with_context(|| format!("cannot create {}", self.path.display()))
            }
            _ => Ok(()),
        }
    }

    /// Adds `event`, with the time it was added.
    pub fn append(&self, event: &Value) -> Result<()> {
        let mut event = event.clone();
        let at = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        event["at"] = at.into();
        std::fs::create_dir_all(self.path.parent().context("the run log has no directory")?)?;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .with_context(|| format!("cannot open {}", self.path.display()))?;
        // One write, so lines of units that run side by side never mix.
        file.write_all(format!("{event}\n").as_bytes())?;
        Ok(())
    }

    /// Notes that the unit's change request was brought up to date with, and its checks run on,
    /// the base branch at `tip`.
    pub fn base_tested_append(&self, unit: &str, tip: &str) -> Result<()> {
        self.append(&serde_json::json!({ "unit": unit, "base_tested": tip }))
    }

    /// Notes that the unit's build left `commits` commits and what resuming its session to squash
    /// them came to: `squashed` or `unresumable`.
    pub fn squash_append(&self, unit: &str, result: &str, commits: usize) -> Result<()> {
        self.append(&serde_json::json!({
            "unit": unit, "state": "build", "squash": result, "commits": commits
        }))
    }

    /// Notes what came of handing the checks that failed after a build back to its session.
    pub fn checks_fix_append(&self, unit: &str, result: &str) -> Result<()> {
        self.append(&serde_json::json!({ "unit": unit, "state": "build", "checks_fix": result }))
    }

    /// Notes that a build marked no summary, and whether asking its session for one got it:
    /// `answered` or `unanswered`.
    pub fn summary_ask_append(&self, unit: &str, result: &str) -> Result<()> {
        self.append(&serde_json::json!({ "unit": unit, "state": "build", "summary_ask": result }))
    }

    /// Notes that the person was told `mv` about the unit.
    pub fn notified_append(&self, unit: &str, mv: &str) -> Result<()> {
        self.append(&serde_json::json!({ "unit": unit, "notified": mv }))
    }

    /// Whether the person was already told `mv` about the unit.
    pub fn notified(&self, unit: &str, mv: &str) -> Result<bool> {
        Ok(self
            .events()?
            .iter()
            .any(|e| e["unit"] == unit && e["notified"] == mv))
    }

    /// The base branch commit the unit's change request was last refreshed against, if ever.
    pub fn base_tested(&self, unit: &str) -> Result<Option<String>> {
        Ok(self
            .events()?
            .iter()
            .rfind(|e| e["unit"] == unit && e.get("base_tested").is_some())
            .and_then(|e| e["base_tested"].as_str().map(String::from)))
    }

    /// The recorded bases of the unit that were refused, as no commit of the base branch.
    pub fn bases_refused(&self, unit: &str) -> Result<Vec<String>> {
        Ok(self
            .events()?
            .iter()
            .filter(|e| e["unit"] == unit)
            .filter_map(|e| e["base_refused"].as_str().map(String::from))
            .collect())
    }

    /// Whether the last check of `commit`, a recorded base of the unit, that the log tells of refused
    /// it. `None` when none ever did.
    pub fn base_refusal_stands(&self, unit: &str, commit: &str) -> Result<Option<bool>> {
        Ok(self
            .events()?
            .iter()
            .filter(|e| e["unit"] == unit)
            .rfind(|e| e["base_refused"] == commit || e["base_rechecked"] == commit)
            .map(|e| e["passed"] != true))
    }

    /// Notes that the unit's change request, which a person opened, was taken over at `commit`, whose
    /// change is judged from `base`.
    pub fn taken_over_append(&self, unit: &str, commit: &str, base: &str) -> Result<()> {
        self.append(&serde_json::json!({
            "unit": unit, "state": State::Ship.to_string(),
            "judged": commit, "base": base, "verdict": TAKEN_OVER,
        }))
    }

    /// Notes `published` of `commit`, for [`RunLog::published_list`].
    pub fn published_append(&self, unit: &str, published: Published, commit: &str) -> Result<()> {
        let mut event = serde_json::json!({ "unit": unit, "state": State::Ship.to_string() });
        event[published.name()] = commit.into();
        self.append(&event)
    }

    /// The commits the unit's branch on the remote may be at when nobody but `ns` has moved it: the
    /// last one `ns` pushed there or took over, then those it began to push since. Empty when there is none.
    pub fn published_list(&self, unit: &str) -> Result<Vec<String>> {
        let mut list = Vec::new();
        for event in self.events()?.iter().filter(|e| e["unit"] == unit) {
            let text = |key: &str| event[key].as_str().map(String::from);
            let taken = (event["verdict"] == TAKEN_OVER).then(|| text("judged"));
            let known = text(Published::Pushed.name()).or(taken.flatten());
            if let Some(commit) = known {
                list = vec![commit];
            } else if let Some(commit) = text(Published::Pushing.name()) {
                list.push(commit);
            }
        }
        Ok(list)
    }

    /// Notes that a person was told to put the branch of `unit` on the remote back at `commit`.
    pub fn put_back_append(&self, unit: &str, commit: &str) -> Result<()> {
        if self.put_back(unit, commit)? {
            return Ok(());
        }
        self.append(&serde_json::json!({ "unit": unit, "put_back": commit }))
    }

    /// Whether a person was told to put the branch of `unit` on the remote back at `commit`.
    pub fn put_back(&self, unit: &str, commit: &str) -> Result<bool> {
        Ok(self
            .events()?
            .iter()
            .any(|e| e["unit"] == unit && e["put_back"] == commit))
    }

    /// Whether the last take-over of `unit` was of `change_request` at `commit`. One from before the
    /// unit last left `setup` is of an earlier workspace, which `--fresh` threw away.
    pub fn took_over_at(&self, unit: &str, change_request: u64, commit: &str) -> Result<bool> {
        Ok(self
            .events()?
            .iter()
            .filter(|e| e["unit"] == unit)
            .rfind(|e| e.get("took_over").is_some() || e["from"] == State::Setup.to_string())
            .is_some_and(|e| e["took_over"] == change_request && e["commit"] == commit))
    }

    /// The commits the last proof and the last review of `unit` passed. A commit `ns` made
    /// from one of them, with the same change, stands for it, and so does the one a person accepted
    /// though its review failed, and the one a person had opened a change request for.
    pub fn judged(&self, unit: &str) -> Result<Judged> {
        let mut judged = Judged::default();
        // What the last review judged, whatever it said, for a person may accept that.
        let mut last = None;
        for event in self.events()?.iter().filter(|e| e["unit"] == unit) {
            let text = |key: &str| event[key].as_str().map(String::from);
            if let (Some(commit), true) = (text("judged"), event["verdict"] == TAKEN_OVER) {
                judged.bases.insert(commit.clone(), text("base"));
                judged.proven = Some(commit.clone());
                judged.reviewed = Some(commit);
                judged.taken_over = true;
            } else if let Some(commit) = text("judged") {
                let of_review = event["state"] == State::Review.to_string();
                judged.bases.insert(commit.clone(), text("base"));
                if of_review {
                    judged.reviewed = (event["verdict"] == "PASS").then(|| commit.clone());
                    judged.taken_over = false;
                    last = Some(commit);
                }
            } else if let Some(commit) = text("proved") {
                // What a later proof took its diff from is not what the review read.
                if !matches!(judged.bases.get(&commit), Some(Some(_))) {
                    judged.bases.insert(commit.clone(), text("base"));
                }
                judged.proven = (event["verdict"] == "PASS").then_some(commit);
            } else if let (Some(from), Some(to)) = (text("carried_from"), text("carried_to")) {
                for commit in [&mut judged.proven, &mut judged.reviewed, &mut last] {
                    if commit.as_ref() == Some(&from) {
                        *commit = Some(to.clone());
                    }
                }
                judged.bases.insert(to, text("base"));
            } else if event["decided"] == Decision::Accept.name() {
                judged.reviewed = last.clone();
                judged.taken_over = false;
            }
        }
        Ok(judged)
    }

    /// The last `unreviewed` event of `unit`, when no review has judged its branch since and no
    /// person has decided on it.
    pub fn unreviewed_last(&self, unit: &str) -> Result<Option<Value>> {
        let mut last = None;
        for event in self.events()?.into_iter().filter(|e| e["unit"] == unit) {
            if event.get("unreviewed").is_some() {
                last = Some(event);
            } else if (event["state"] == State::Review.to_string() && event.get("judged").is_some())
                || event["decided"] == Decision::Accept.name()
                || event.get("took_over").is_some()
            {
                last = None;
            }
        }
        Ok(last)
    }

    /// Notes what `ship` did, for the risk classifier's hold, to the label of `change_request` that says
    /// it waits for a person.
    pub fn risk_label_append(
        &self,
        unit: &str,
        change_request: u64,
        label: RiskLabel,
    ) -> Result<()> {
        self.append(&serde_json::json!({
            "unit": unit, "state": "ship", "change_request": change_request, "risk_label": label.name(),
        }))
    }

    /// The last `risk_label_append` for `change_request`. `None` when the label is not `ns`'s.
    pub fn risk_label_last(&self, unit: &str, change_request: u64) -> Result<Option<RiskLabel>> {
        let events = self.events()?;
        let mut noted = events
            .iter()
            .rev()
            .filter(|e| e["unit"] == unit && e["change_request"] == change_request);
        Ok(noted.find_map(|e| RiskLabel::parse(e["risk_label"].as_str()?)))
    }

    /// The spec and the plan the last session of the unit was to work from, as
    /// `record_approval::entry` gives them.
    pub fn records_last(&self, unit: &str) -> Result<Option<Value>> {
        let events = self.events()?;
        let last = events
            .iter()
            .rfind(|e| e["unit"] == unit && e.get("records").is_some());
        Ok(last.map(|e| e["records"].clone()))
    }

    /// Notes every reason a person must merge the unit's change request, as `ship` found them.
    pub fn holds_append(&self, unit: &str, holds: &[String]) -> Result<()> {
        self.append(&serde_json::json!({ "unit": unit, "state": "ship", "holds": holds }))
    }

    /// What the last `holds_append` noted for the unit. `None` when none did since it last went to
    /// `build`, for the change it was about may be another now.
    pub fn holds_last(&self, unit: &str) -> Result<Option<Vec<String>>> {
        let mut last = None;
        for event in self.events()?.iter().filter(|e| e["unit"] == unit) {
            if event["to"] == State::Build.to_string() {
                last = None;
            } else if let Some(holds) = event["holds"].as_array() {
                let sentences = holds.iter().filter_map(|h| h.as_str().map(String::from));
                last = Some(sentences.collect());
            }
        }
        Ok(last)
    }

    /// When a recorded base of the unit was last refused, in seconds since the epoch, if ever.
    pub fn base_refused_last(&self, unit: &str) -> Result<Option<u64>> {
        Ok(self
            .events()?
            .iter()
            .filter(|e| e["unit"] == unit && e.get("base_refused").is_some())
            .filter_map(|e| e["at"].as_u64())
            .max())
    }

    /// Every event in the file, none when it does not exist; a line that is not JSON is left out,
    /// as one is that a full disk cut, also inside a character.
    pub fn events(&self) -> Result<Vec<Value>> {
        let text = match std::fs::read(&self.path) {
            Ok(raw) => String::from_utf8_lossy(&raw).into_owned(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => {
                return Err(e).with_context(|| format!("cannot read {}", self.path.display()))
            }
        };
        Ok(text
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .collect())
    }

    /// Where the file ends now, in bytes: 0 when it does not exist.
    pub fn end(&self) -> Result<u64> {
        match std::fs::metadata(&self.path) {
            Ok(meta) => Ok(meta.len()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", self.path.display())),
        }
    }

    /// The events whole lines hold from byte `offset` on, and the offset just past the last whole
    /// line. A line still being written is left for the next read, so it is never half-read.
    pub fn events_from(&self, offset: u64) -> Result<(Vec<Value>, u64)> {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = match std::fs::File::open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), offset)),
            Err(e) => {
                return Err(e).with_context(|| format!("cannot read {}", self.path.display()))
            }
        };
        file.seek(SeekFrom::Start(offset))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let whole = bytes
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(0, |at| at + 1);
        let events = String::from_utf8_lossy(&bytes[..whole])
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .collect();
        Ok((events, offset + whole as u64))
    }

    /// Where `unit` picks up, from its last move.
    pub fn resume(&self, unit: &str) -> Result<Resume> {
        Ok(match self.last_move(unit)? {
            None => Resume::Fresh,
            Some(Move {
                to: State::Done, ..
            }) => Resume::Finished,
            Some(Move {
                to: State::CleanUp,
                reason: Some(Reason::WaitingForHuman),
                ..
            }) => Resume::WaitingForMerge,
            Some(Move {
                from,
                to: State::Stuck,
                ..
            }) => Resume::Stuck(from.with_context(|| {
                format!("the run log holds no state unit {unit} left before it got stuck")
            })?),
            Some(Move { to, .. }) => Resume::At(to),
        })
    }

    /// Whether the last run of `unit` ended at a gate or for a person's merge, and not by a stop, a
    /// limit or a kill.
    pub fn is_waiting(&self, unit: &str) -> Result<bool> {
        Ok(self
            .events()?
            .iter()
            .filter(|e| e["unit"] == unit && e.get("attention").is_none())
            .rfind(|e| {
                ["waiting", "state", "to", "stopped"]
                    .iter()
                    .any(|k| e.get(k).is_some())
            })
            .is_some_and(|e| e.get("waiting").is_some()))
    }

    /// Whether `unit` is, or got stuck, in a state this `ns` has no more, so it starts over from `build`.
    pub fn starts_over(&self, unit: &str) -> Result<bool> {
        let events = self.events()?;
        let last = events
            .iter()
            .rfind(|e| e["unit"] == unit && e.get("to").is_some());
        Ok(last.is_some_and(|e| {
            let stuck = e["to"] == State::Stuck.to_string();
            e[if stuck { "from" } else { "to" }] == RETIRED
        }))
    }

    /// The last move of `unit`, or `None` when it has never run.
    pub fn last_move(&self, unit: &str) -> Result<Option<Move>> {
        let last = self
            .events()?
            .into_iter()
            .rfind(|e| e["unit"] == unit && e.get("to").is_some());
        let Some(last) = last else {
            return Ok(None);
        };
        let to = last["to"]
            .as_str()
            .and_then(State::logged)
            .with_context(|| format!("the run log holds a bad to state: {last}"))?;
        Ok(Some(Move {
            from: last["from"].as_str().and_then(State::logged),
            to,
            at: last["at"].as_u64(),
            reason: last["reason"].as_str().and_then(Reason::parse),
        }))
    }

    /// How many times a rebase conflict sent `unit` back to `build`, from `ship` or from any other
    /// state.
    pub fn conflict_returns(&self, unit: &str) -> Result<usize> {
        Ok(self
            .events()?
            .iter()
            .filter(|e| e["unit"] == unit && e["to"] == "build")
            // A refresh of an open change request gives the reason `failed`, with the files.
            .filter(|e| e["reason"] == "conflict" || e.get("conflicts").is_some())
            .count())
    }

    /// The unit that `unit`, run since `since` in seconds since the epoch, waits for in `ship`
    /// because that one merges next. `None` when it does not wait.
    pub fn waits_for(&self, unit: &str, since: u64) -> Result<Option<u64>> {
        Ok(self
            .events()?
            .iter()
            .rfind(|e| e["unit"] == unit && (e.get("waits_for").is_some() || e.get("to").is_some()))
            .filter(|e| e["at"].as_u64().is_some_and(|at| at >= since))
            .and_then(|e| e["waits_for"].as_u64()))
    }

    /// The last decision a person took for `unit` on its review's open findings, or `None` when
    /// no person was ever asked for one.
    pub fn decision_last(&self, unit: &str) -> Result<Option<Decision>> {
        let Some(last) = self
            .events()?
            .into_iter()
            .rfind(|e| e["unit"] == unit && e.get("decided").is_some())
        else {
            return Ok(None);
        };
        last["decided"]
            .as_str()
            .and_then(Decision::parse)
            .map(Some)
            .with_context(|| format!("the run log holds a bad decision: {last}"))
    }

    /// Which attempt of its state `unit` is in, or was stuck in, as `ns unit run` counted it and logged
    /// it on the last move: `to_attempt` for a unit that is not stuck, `attempt` for one that is.
    /// A move with neither is the first attempt. `None` for a unit that never moved, is done, or
    /// got stuck with no state.
    pub fn attempt(&self, unit: &str) -> Result<Option<u32>> {
        let events = self.events()?;
        let Some(last) = events
            .iter()
            .rfind(|e| e["unit"] == unit && e.get("to").is_some())
        else {
            return Ok(None);
        };
        let field = match last["to"].as_str().and_then(State::logged) {
            Some(State::Done) | None => return Ok(None),
            Some(State::Stuck) => {
                if last["from"].as_str().and_then(State::logged).is_none() {
                    return Ok(None);
                }
                "attempt"
            }
            Some(_) => "to_attempt",
        };
        Ok(Some(
            last[field]
                .as_u64()
                .map_or(1, |n| u32::try_from(n).unwrap_or(u32::MAX)),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log_with(text: &str) -> (tempfile::TempDir, RunLog) {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("runs.jsonl");
        std::fs::write(&path, text).unwrap();
        (tmp, RunLog { path })
    }

    #[test]
    fn a_line_cut_inside_a_character_costs_only_itself() {
        let (_tmp, log) = log_with("{\"unit\":\"7\"}\n");
        let mut raw = std::fs::read(&log.path).unwrap();
        raw.extend(b"{\"text\":\"caf\xc3\n{\"unit\":\"8\"}\n");
        std::fs::write(&log.path, raw).unwrap();
        let expected = [
            serde_json::json!({"unit": "7"}),
            serde_json::json!({"unit": "8"}),
        ];
        assert_eq!(log.events().unwrap(), expected);
    }

    #[test]
    fn a_proof_that_did_not_pass_takes_back_the_one_before_it() {
        let proof = |commit: &str, verdict: &str| {
            format!("{{\"unit\":\"7\",\"proved\":\"{commit}\",\"verdict\":\"{verdict}\"}}\n")
        };
        for (later, proven) in [("PASS", Some("a")), ("FAIL", None), ("INCONCLUSIVE", None)] {
            let (_tmp, log) = log_with(&(proof("a", "PASS") + &proof("a", later)));
            assert_eq!(
                log.judged("7").unwrap().proven.as_deref(),
                proven,
                "{later}"
            );
        }
    }

    #[test]
    fn a_commit_to_put_the_branch_back_at_is_kept_once_for_each_unit() {
        let (_tmp, log) = log_with("");
        for _ in 0..2 {
            log.put_back_append("5", "ours").unwrap();
        }
        assert_eq!(log.events().unwrap().len(), 1);
        assert!(log.put_back("5", "ours").unwrap());
        assert!(!log.put_back("5", "theirs").unwrap());
        assert!(!log.put_back("6", "ours").unwrap());
        // It says where the branch may be, and not that `ns` pushed it.
        assert!(log.published_list("5").unwrap().is_empty());
    }

    #[test]
    fn an_event_is_printed_with_its_unit_a_number() {
        let event = serde_json::json!({"unit": "7", "state": "build"});
        assert_eq!(
            event_printed(&event),
            serde_json::json!({"unit": 7, "state": "build"})
        );
    }

    #[test]
    fn an_event_whose_unit_is_already_a_number_or_absent_is_printed_as_it_is() {
        for event in [
            serde_json::json!({"unit": 7, "blocked_by": [3]}),
            serde_json::json!({"stopped": "until"}),
        ] {
            assert_eq!(event_printed(&event), event);
        }
    }

    #[test]
    fn the_remote_may_be_at_the_last_commit_ns_knows_of_there_and_those_it_began_to_push() {
        let (tmp, log) = log_with("");
        assert!(log.published_list("5").unwrap().is_empty());
        let after = |list: &[&str]| assert_eq!(log.published_list("5").unwrap(), list);
        log.published_append("5", Published::Pushing, "a").unwrap();
        after(&["a"]);
        log.published_append("5", Published::Pushed, "a").unwrap();
        log.published_append("6", Published::Pushed, "other")
            .unwrap();
        after(&["a"]);
        log.published_append("5", Published::Pushing, "b").unwrap();
        log.published_append("5", Published::Pushing, "c").unwrap();
        after(&["a", "b", "c"]);
        log.taken_over_append("5", "e", "base").unwrap();
        after(&["e"]);
        drop(tmp);
    }

    #[test]
    fn only_the_last_take_over_of_the_units_workspace_counts() {
        let setup = r#"{"unit":"5","from":"setup","to":"build"}"#;
        let at_a = r#"{"unit":"5","took_over":9,"commit":"a"}"#;
        let at_b = r#"{"unit":"5","took_over":9,"commit":"b"}"#;
        let of_other = r#"{"unit":"6","took_over":9,"commit":"a"}"#;
        let no_commit = r#"{"unit":"5","took_over":9}"#;
        let moved = r#"{"unit":"5","from":"review","to":"stuck"}"#;
        for (events, counts) in [
            (vec![setup, at_a, moved], true),
            (vec![setup, at_b, at_a], true),
            (vec![setup, at_a, at_b], false),
            (vec![setup, at_a, setup, moved], false),
            (vec![setup, of_other], false),
            (vec![setup, no_commit], false),
            (vec![], false),
        ] {
            let (_tmp, log) = log_with(&events.join("\n"));
            assert_eq!(log.took_over_at("5", 9, "a").unwrap(), counts, "{events:?}");
            assert!(!log.took_over_at("5", 8, "a").unwrap());
        }
    }

    #[test]
    fn an_event_whose_unit_is_not_a_number_keeps_it() {
        let event = serde_json::json!({"unit": "u1", "state": "build"});
        assert_eq!(event_printed(&event), event);
    }

    #[test]
    fn the_last_decision_is_the_latest_decided_event_of_the_unit() {
        let (_t, log) = log_with(
            r#"{"unit":"5","from":"stuck","to":"ship","decided":"accept"}
{"unit":"6","decided":"close"}
{"unit":"5","from":"review","to":"stuck","reason":"max_rounds"}
{"unit":"5","from":"stuck","to":"build","decided":"build","note":"n"}
"#,
        );
        assert_eq!(log.decision_last("5").unwrap(), Some(Decision::Build));
        assert_eq!(log.decision_last("6").unwrap(), Some(Decision::Close));
        assert_eq!(log.decision_last("7").unwrap(), None);
        let (_u, bad) = log_with(r#"{"unit":"5","decided":"ship"}"#);
        assert!(bad.decision_last("5").is_err());
    }

    #[test]
    fn a_decision_is_logged_by_the_word_decide_takes() {
        use clap::ValueEnum;
        for d in Decision::value_variants() {
            assert_eq!(d.to_possible_value().unwrap().get_name(), d.name());
        }
    }

    #[test]
    fn session_and_heartbeat_lines_do_not_change_where_a_unit_resumes() {
        let moves = r#"{"unit":"5","from":"build","to":"review","at":1}
"#;
        let noisy = format!(
            "{}{}{}{}",
            r#"{"unit":"5","session":"start","state":"review","n":1,"model":null}
"#,
            r#"{"unit":"5","heartbeat":"review","seconds":60,"last_tool":null}
"#,
            r#"{"unit":"5","session":"end","state":"review","n":1,"seconds":61,"tokens":{"input":1,"output":2,"cache_read":null,"cache_write":null}}
"#,
            ""
        );
        let (_a, plain) = log_with(moves);
        let (_b, with) = log_with(&format!("{moves}{noisy}"));
        assert_eq!(plain.resume("5").unwrap(), Resume::At(State::Review));
        assert_eq!(with.resume("5").unwrap(), Resume::At(State::Review));
        assert_eq!(with.last_move("5").unwrap(), plain.last_move("5").unwrap());
    }

    #[test]
    fn the_lines_a_run_starts_waits_stops_and_ends_with_do_not_change_where_a_unit_resumes() {
        let moves = r#"{"unit":"5","from":"build","to":"review","to_attempt":1,"at":1}
"#;
        let noisy = concat!(
            r#"{"unit":"5","state":"review","at":2}"#,
            "\n",
            r#"{"unit":"5","waiting":"ship","verdict":"PASS","at":3}"#,
            "\n",
            r#"{"unit":"5","blocked_by":[3],"at":4}"#,
            "\n",
            r#"{"unit":"5","stopped":"usage_limit","reason":"the limit","at":5}"#,
            "\n",
            r#"{"unit":"5","state":"done","refresh":"current","at":6}"#,
            "\n",
        );
        let (_a, plain) = log_with(moves);
        let (_b, with) = log_with(&format!("{moves}{noisy}"));
        assert_eq!(with.resume("5").unwrap(), Resume::At(State::Review));
        assert_eq!(with.last_move("5").unwrap(), plain.last_move("5").unwrap());
        assert_eq!(with.attempt("5").unwrap(), Some(1));
        assert_eq!(with.base_tested("5").unwrap(), None);
    }

    #[test]
    fn a_finished_unit_is_finished_whatever_its_last_from_says() {
        let (_tmp, log) = log_with(r#"{"unit":"5","from":"nowhere","to":"done","at":1}"#);
        assert_eq!(log.resume("5").unwrap(), Resume::Finished);
        assert_eq!(log.last_move("5").unwrap().unwrap().from, None);
    }

    #[test]
    fn a_unit_whose_change_request_ship_left_for_a_person_waits_for_the_merge() {
        let (_tmp, log) = log_with(
            r#"{"unit":"5","from":"ship","to":"clean_up","reason":"waiting_for_human","at":1}
{"unit":"6","from":"retrospective","to":"clean_up","at":1}"#,
        );
        assert_eq!(log.resume("5").unwrap(), Resume::WaitingForMerge);
        assert_eq!(log.resume("6").unwrap(), Resume::At(State::CleanUp));
    }

    #[test]
    fn a_unit_stuck_after_a_state_picks_up_at_it() {
        let (_tmp, log) = log_with(r#"{"unit":"5","from":"review","to":"stuck","at":1}"#);
        assert_eq!(log.resume("5").unwrap(), Resume::Stuck(State::Review));
    }

    #[test]
    fn a_stuck_unit_with_no_state_to_go_back_to_cannot_be_resumed() {
        let (_tmp, log) = log_with(r#"{"unit":"5","from":"nowhere","to":"stuck","at":1}"#);
        let err = log.resume("5").unwrap_err();
        assert!(
            err.to_string().contains("unit 5 left before it got stuck"),
            "{err}"
        );
    }

    #[test]
    fn a_move_says_why_the_unit_did_not_go_on() {
        let (_tmp, log) = log_with(
            r#"{"unit":"5","from":"build","to":"stuck","reason":"went_wrong"}
{"unit":"6","from":"review","to":"stuck","reason":"failed"}
{"unit":"7","from":"review","to":"stuck","reason":"odd"}
{"unit":"8","from":"build","to":"review"}
{"unit":"9","from":"review","to":"stuck","reason":"inconclusive"}
{"unit":"10","from":"ship","to":"stuck","reason":"base_moved"}
{"unit":"11","from":"ship","to":"stuck","reason":"checks_infra"}
{"unit":"12","from":"ship","to":"clean_up","reason":"waiting_for_human"}"#,
        );
        let reason = |unit| log.last_move(unit).unwrap().unwrap().reason;
        assert_eq!(reason("5"), Some(Reason::WentWrong));
        assert_eq!(reason("6"), Some(Reason::Failed));
        assert_eq!(reason("7"), None);
        assert_eq!(reason("8"), None);
        assert_eq!(reason("9"), Some(Reason::Inconclusive));
        assert_eq!(reason("10"), Some(Reason::BaseMoved));
        assert_eq!(reason("11"), Some(Reason::ChecksInfra));
        assert_eq!(reason("12"), Some(Reason::WaitingForHuman));
    }

    #[test]
    fn the_base_tested_is_the_last_one_noted_for_the_unit_and_is_not_a_move() {
        let (_tmp, log) = log_with(
            r#"{"unit":"5","from":"ship","to":"done"}
{"unit":"5","base_tested":"aaa"}
{"unit":"6","base_tested":"zzz"}
{"unit":"5","base_tested":"bbb"}
"#,
        );
        assert_eq!(log.base_tested("5").unwrap().as_deref(), Some("bbb"));
        assert_eq!(log.base_tested("7").unwrap(), None);
        assert_eq!(log.resume("5").unwrap(), Resume::Finished);
        log.base_tested_append("5", "ccc").unwrap();
        assert_eq!(log.base_tested("5").unwrap().as_deref(), Some("ccc"));
    }

    #[test]
    fn a_missing_log_has_no_base_tested() {
        let tmp = tempfile::tempdir().unwrap();
        let log = RunLog {
            path: tmp.path().join("none.jsonl"),
        };
        assert_eq!(log.base_tested("5").unwrap(), None);
    }

    #[test]
    fn every_reason_describes_itself() {
        assert_eq!(
            Reason::BaseMoved.describe(),
            "the base branch moved more often than the unit could keep up with"
        );
        for r in [
            Reason::Failed,
            Reason::WentWrong,
            Reason::Inconclusive,
            Reason::MaxRounds,
            Reason::ChecksInfra,
        ] {
            assert!(!r.describe().is_empty());
        }
    }

    #[test]
    fn a_last_move_to_nowhere_is_an_error() {
        let (_tmp, log) = log_with(r#"{"unit":"5","from":"build","to":"nowhere"}"#);
        assert!(log.last_move("5").is_err());
    }

    #[test]
    fn a_reason_names_itself_as_the_log_spells_it() {
        for r in [
            "failed",
            "went_wrong",
            "max_rounds",
            "inconclusive",
            "base_moved",
            "checks_infra",
            "waiting_for_human",
        ] {
            assert_eq!(Reason::parse(r).unwrap().name(), r);
        }
    }

    #[test]
    fn a_unit_redone_in_build_is_in_its_third_attempt() {
        let (_tmp, log) = log_with(
            r#"{"unit":"5","from":"setup","to":"build","to_attempt":1}
{"unit":"5","from":"build","to":"build","reason":"failed","attempt":1,"to_attempt":2}
{"unit":"6","from":"build","to":"build","reason":"failed","attempt":1,"to_attempt":2}
{"unit":"5","from":"build","to":"build","reason":"went_wrong","attempt":2,"to_attempt":3}
"#,
        );
        assert_eq!(log.attempt("5").unwrap(), Some(3));
        assert_eq!(log.attempt("6").unwrap(), Some(2));
        assert_eq!(log.attempt("7").unwrap(), None);
    }

    #[test]
    fn a_unit_that_has_moved_on_starts_its_new_state_at_one() {
        let (_tmp, log) = log_with(
            r#"{"unit":"5","from":"build","to":"build","attempt":1,"to_attempt":2}
{"unit":"5","from":"build","to":"review","to_attempt":1}
"#,
        );
        assert_eq!(log.attempt("5").unwrap(), Some(1));
    }

    #[test]
    fn a_stuck_unit_reports_the_attempt_it_was_stuck_in() {
        let (_tmp, log) = log_with(
            r#"{"unit":"5","from":"build","to":"build","reason":"failed","attempt":1,"to_attempt":2}
{"unit":"5","from":"build","to":"stuck","reason":"failed","attempt":2,"to_attempt":1}
"#,
        );
        assert_eq!(log.attempt("5").unwrap(), Some(2));
    }

    #[test]
    fn a_run_stopped_at_a_gate_and_resumed_starts_again_at_one() {
        let (_tmp, log) = log_with(
            r#"{"unit":"5","from":"build","to":"build","reason":"failed","attempt":1,"to_attempt":2}
{"unit":"5","from":"build","to":"review","to_attempt":1}
{"unit":"5","waiting":"review"}
{"unit":"5","state":"review"}
"#,
        );
        assert_eq!(log.attempt("5").unwrap(), Some(1));
    }

    #[test]
    fn a_move_from_an_older_log_with_no_attempt_is_the_first() {
        let (_tmp, log) = log_with(r#"{"unit":"5","from":"setup","to":"build"}"#);
        assert_eq!(log.attempt("5").unwrap(), Some(1));
    }

    #[test]
    fn a_done_unit_and_a_stuck_one_with_no_state_have_no_attempt() {
        let (_tmp, log) = log_with(
            r#"{"unit":"5","from":"ship","to":"done"}
{"unit":"6","from":"nowhere","to":"stuck"}
"#,
        );
        assert_eq!(log.attempt("5").unwrap(), None);
        assert_eq!(log.attempt("6").unwrap(), None);
    }

    #[test]
    fn events_from_an_offset_leave_a_half_written_line_for_later() {
        let (_tmp, log) =
            log_with("{\"unit\":\"5\",\"a\":1}\n{\"unit\":\"5\",\"b\":2}\n{\"unit\":\"5\"");
        assert_eq!(log.end().unwrap(), 49);
        let (events, next) = log.events_from(19).unwrap();
        assert_eq!(events, vec![serde_json::json!({"unit": "5", "b": 2})]);
        assert_eq!(next, 38);
        let (events, next) = log.events_from(38).unwrap();
        assert!(events.is_empty());
        assert_eq!(next, 38);
    }

    #[test]
    fn a_missing_log_ends_at_nothing_and_holds_no_events() {
        let tmp = tempfile::tempdir().unwrap();
        let log = RunLog {
            path: tmp.path().join("none.jsonl"),
        };
        assert_eq!(log.end().unwrap(), 0);
        assert_eq!(log.events_from(0).unwrap(), (Vec::new(), 0));
    }
}
