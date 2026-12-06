//! The offers of supervised runs: each a session a run of `ns unit run --supervised` waits for a
//! supervisor to run. One offer is one file, `sessions/<id>.json` in the repository's `ns` state
//! directory. It is open when made, claimed by `ns session start`, and ended by `ns session end`
//! with the session's reply; the run that made it reads the reply and removes the file.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::{json, Value};

use crate::lock;

/// The lock every change to an offer is made under, so that two claims of one offer never both
/// win. It sits beside the offers and is not one.
const LOCK: &str = "offers.lock";

/// Where an offer is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Made, and no one has claimed it.
    Open,
    /// A supervisor's session works on it.
    Claimed,
    /// The session ended with its reply, which the run has not read yet.
    Ended,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Status::Open => "open",
            Status::Claimed => "claimed",
            Status::Ended => "ended",
        }
    }

    fn parse(name: &str) -> Option<Status> {
        [Status::Open, Status::Claimed, Status::Ended]
            .into_iter()
            .find(|s| s.name() == name)
    }
}

/// One session a run waits for.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    /// `<unit>-<state>-<n>`, `n` the number its transcript is kept under.
    pub id: String,
    pub unit: u64,
    pub state: String,
    /// Where the session works.
    pub workspace: PathBuf,
    /// Whether the session may change files.
    pub write: bool,
    /// The model `ns` would choose for it. `None` is the harness's own.
    pub model: Option<String>,
    /// What the session is told to do.
    pub prompt: String,
    pub status: Status,
    /// The session's final reply, once it ended.
    pub reply: Option<String>,
    /// The model the session ran on, as the one who ended it named it.
    pub ran_on: Option<String>,
}

impl Offer {
    /// The name of the offer of session `n` of `state` for `unit`.
    pub fn id_of(unit: u64, state: &str, n: usize) -> String {
        format!("{unit}-{state}-{n}")
    }

    /// What `ns session show` and `ns session list` print of it: everything but the prompt and the
    /// reply.
    pub fn shown(&self) -> Value {
        json!({
            "offer": self.id,
            "unit": self.unit,
            "state": self.state,
            "workspace": self.workspace.display().to_string(),
            "write": self.write,
            "model": self.model,
            "claimed": self.status == Status::Claimed,
        })
    }

    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "unit": self.unit,
            "state": self.state,
            "workspace": self.workspace.display().to_string(),
            "write": self.write,
            "model": self.model,
            "prompt": self.prompt,
            "status": self.status.name(),
            "reply": self.reply,
            "ran_on": self.ran_on,
        })
    }

    fn from_json(v: &Value) -> Option<Offer> {
        Some(Offer {
            id: v["id"].as_str()?.to_string(),
            unit: v["unit"].as_u64()?,
            state: v["state"].as_str()?.to_string(),
            workspace: PathBuf::from(v["workspace"].as_str()?),
            write: v["write"].as_bool()?,
            model: v["model"].as_str().map(String::from),
            prompt: v["prompt"].as_str()?.to_string(),
            status: Status::parse(v["status"].as_str()?)?,
            reply: v["reply"].as_str().map(String::from),
            ran_on: v["ran_on"].as_str().map(String::from),
        })
    }
}

/// Why an offer could not be claimed or ended. Nothing was changed.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    Unknown,
    /// Not claimed yet: an offer is ended only by the session that claimed it.
    Unclaimed,
    Claimed,
    Ended,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refused::Unknown => {
                "there is no such offer: it was never made, its run read its reply, or the unit \
                 was stopped; `ns session list` shows the open offers"
            }
            Refused::Unclaimed => "it is not claimed; `ns session start` claims it",
            Refused::Claimed => "it is already claimed",
            Refused::Ended => "it has already ended",
        })
    }
}

impl std::error::Error for Refused {}

pub struct Offers {
    dir: PathBuf,
}

impl Offers {
    /// The offers kept in `dir`.
    pub fn at(dir: PathBuf) -> Offers {
        Offers { dir }
    }

    /// The offers of the repository whose `ns` state directory is `state_dir`.
    pub fn of(state_dir: &Path) -> Offers {
        Offers::at(state_dir.join("sessions"))
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    /// Writes `offer`, in place of any offer of the same id a run that died left behind.
    pub fn make(&self, offer: &Offer) -> Result<()> {
        let _lock = lock::lock_wait(&self.dir, LOCK)?;
        self.write(offer)
    }

    /// Replaces the offer's file at once, so a reader sees the old offer or the new, never half.
    fn write(&self, offer: &Offer) -> Result<()> {
        let path = self.path(&offer.id);
        let new = path.with_extension("json.new");
        std::fs::write(&new, offer.to_json().to_string())
            .with_context(|| format!("cannot write {}", new.display()))?;
        std::fs::rename(&new, &path).with_context(|| format!("cannot write {}", path.display()))
    }

    /// The offer `id`, `None` when there is none.
    pub fn get(&self, id: &str) -> Result<Option<Offer>> {
        // An id is a file name, and one that reaches out of the directory names no offer.
        if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
            return Ok(None);
        }
        let path = self.path(id);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
        };
        let value: Value = serde_json::from_str(&text)
            .with_context(|| format!("{} is not an offer", path.display()))?;
        Offer::from_json(&value)
            .with_context(|| format!("{} is not an offer", path.display()))
            .map(Some)
    }

    /// The offers that have not ended, by id. A file that is not an offer is skipped.
    pub fn list(&self) -> Result<Vec<Offer>> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e).context("cannot read the offers"),
        };
        let mut offers = Vec::new();
        for entry in entries {
            let name = entry?.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".json") else {
                continue;
            };
            if let Ok(Some(offer)) = self.get(id) {
                if offer.status != Status::Ended {
                    offers.push(offer);
                }
            }
        }
        offers.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(offers)
    }

    /// Claims the open offer `id` and returns it. A [`Refused`] error, and nothing changed, when
    /// it is not open.
    pub fn claim(&self, id: &str) -> Result<Offer> {
        let _lock = lock::lock_wait(&self.dir, LOCK)?;
        let mut offer = self.get(id)?.ok_or(Refused::Unknown)?;
        match offer.status {
            Status::Open => {}
            Status::Claimed => return Err(Refused::Claimed.into()),
            Status::Ended => return Err(Refused::Ended.into()),
        }
        offer.status = Status::Claimed;
        self.write(&offer)?;
        Ok(offer)
    }

    /// Ends the claimed offer `id` with the session's `reply` and the model it `ran_on`. A
    /// [`Refused`] error, and nothing changed, when it is not claimed.
    pub fn end(&self, id: &str, reply: &str, ran_on: Option<&str>) -> Result<()> {
        let _lock = lock::lock_wait(&self.dir, LOCK)?;
        let mut offer = self.get(id)?.ok_or(Refused::Unknown)?;
        match offer.status {
            Status::Claimed => {}
            Status::Open => return Err(Refused::Unclaimed.into()),
            Status::Ended => return Err(Refused::Ended.into()),
        }
        offer.status = Status::Ended;
        offer.reply = Some(reply.to_string());
        offer.ran_on = ran_on.map(String::from);
        self.write(&offer)
    }

    /// Removes the offer `id`, whatever its status. Removing one that is gone does nothing.
    pub fn remove(&self, id: &str) -> Result<()> {
        let _lock = lock::lock_wait(&self.dir, LOCK)?;
        match std::fs::remove_file(self.path(id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(e).with_context(|| format!("cannot remove the offer {id}"))
            }
            _ => Ok(()),
        }
    }

    /// Removes every offer of `unit` that has not ended, and returns their ids.
    pub fn unit_remove(&self, unit: u64) -> Result<Vec<String>> {
        let mut removed = Vec::new();
        for offer in self.list()?.into_iter().filter(|o| o.unit == unit) {
            self.remove(&offer.id)?;
            removed.push(offer.id);
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused_of(error: &anyhow::Error) -> Option<&Refused> {
        error.downcast_ref::<Refused>()
    }

    fn store() -> (tempfile::TempDir, Offers) {
        let tmp = tempfile::tempdir().unwrap();
        let offers = Offers::of(tmp.path());
        (tmp, offers)
    }

    fn offer(unit: u64, state: &str, n: usize) -> Offer {
        Offer {
            id: Offer::id_of(unit, state, n),
            unit,
            state: state.into(),
            workspace: PathBuf::from("/w/5"),
            write: true,
            model: Some("opus".into()),
            prompt: "Build it.".into(),
            status: Status::Open,
            reply: None,
            ran_on: None,
        }
    }

    #[test]
    fn an_offer_is_named_unit_state_n() {
        assert_eq!(Offer::id_of(5, "build", 2), "5-build-2");
    }

    #[test]
    fn a_made_offer_reads_back_as_it_was_written() {
        let (_tmp, offers) = store();
        offers.make(&offer(5, "build", 1)).unwrap();
        assert_eq!(offers.get("5-build-1").unwrap(), Some(offer(5, "build", 1)));
        assert_eq!(offers.get("5-build-2").unwrap(), None);
    }

    #[test]
    fn a_claim_takes_an_open_offer_once() {
        let (_tmp, offers) = store();
        offers.make(&offer(5, "build", 1)).unwrap();
        assert_eq!(offers.claim("5-build-1").unwrap().status, Status::Claimed);
        let again = offers.claim("5-build-1").unwrap_err();
        assert_eq!(refused_of(&again), Some(&Refused::Claimed));
        assert_eq!(
            offers.get("5-build-1").unwrap().unwrap().status,
            Status::Claimed
        );
    }

    #[test]
    fn an_ended_or_unknown_offer_cannot_be_claimed_or_ended() {
        let (_tmp, offers) = store();
        offers.make(&offer(5, "build", 1)).unwrap();
        offers.claim("5-build-1").unwrap();
        offers.end("5-build-1", "done", Some("sonnet")).unwrap();
        let ended = offers.get("5-build-1").unwrap().unwrap();
        assert_eq!(ended.status, Status::Ended);
        assert_eq!(ended.reply.as_deref(), Some("done"));
        assert_eq!(ended.ran_on.as_deref(), Some("sonnet"));
        for id in ["5-build-1", "9-build-1", "../x", ""] {
            let claim = offers.claim(id).unwrap_err();
            let end = offers.end(id, "x", None).unwrap_err();
            let want = if id == "5-build-1" {
                Refused::Ended
            } else {
                Refused::Unknown
            };
            assert_eq!(refused_of(&claim), Some(&want), "{id}");
            assert_eq!(refused_of(&end), Some(&want), "{id}");
        }
        assert_eq!(offers.get("5-build-1").unwrap().unwrap(), ended);
    }

    #[test]
    fn an_open_offer_is_not_ended_before_it_is_claimed() {
        let (_tmp, offers) = store();
        offers.make(&offer(5, "build", 1)).unwrap();
        let end = offers.end("5-build-1", "x", None).unwrap_err();
        assert_eq!(refused_of(&end), Some(&Refused::Unclaimed));
        assert_eq!(offers.get("5-build-1").unwrap(), Some(offer(5, "build", 1)));
    }

    #[test]
    fn list_holds_the_offers_that_have_not_ended_and_skips_strangers() {
        let (_tmp, offers) = store();
        offers.make(&offer(5, "verify", 1)).unwrap();
        offers.make(&offer(5, "build", 1)).unwrap();
        offers.make(&offer(6, "build", 1)).unwrap();
        offers.claim("6-build-1").unwrap();
        offers.end("6-build-1", "x", None).unwrap();
        std::fs::write(offers.dir.join("junk.json"), "{").unwrap();
        let ids: Vec<_> = offers.list().unwrap().into_iter().map(|o| o.id).collect();
        assert_eq!(ids, ["5-build-1", "5-verify-1"]);
    }

    #[test]
    fn unit_remove_removes_only_that_units_offers() {
        let (_tmp, offers) = store();
        offers.make(&offer(5, "build", 1)).unwrap();
        offers.make(&offer(6, "build", 1)).unwrap();
        assert_eq!(offers.unit_remove(5).unwrap(), ["5-build-1"]);
        assert_eq!(offers.get("5-build-1").unwrap(), None);
        assert!(offers.get("6-build-1").unwrap().is_some());
        offers.remove("5-build-1").unwrap();
    }
}
