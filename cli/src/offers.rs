//! The offers of supervised runs: each a session a run of `ns unit run --supervised` waits for a
//! supervisor to run. One offer is one file, `sessions/<id>.json` in the repository's `ns` state
//! directory. It is open when made, claimed by `ns session start`, and ended by `ns session end`
//! with the session's reply; the run that made it reads the reply and removes the file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use serde_json::{json, Value};

use crate::harness::Needs;
use crate::lock;
use crate::vcs::Vcs;

/// The lock every change to an offer is made under, so that two claims of one offer never both
/// win. It sits beside the offers and is not one.
const LOCK: &str = "offers.lock";

/// Where an offer is in its life.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Made, and no one has claimed it.
    Open,
    /// A supervisor's session works on it.
    Claimed,
    /// The session ended with its reply, which the run has not read yet.
    Ended,
    /// The session failed, for the reason given, and the run has not read it yet.
    Failed(String),
    /// The supervisor reached its usage limit, which resets at the time given when it said one.
    UsageLimit(Option<DateTime<Local>>),
    /// The session did not end within its time, and the run counted it as timed out. The offer is
    /// kept so that a late `ns session end` is told so.
    TimedOut,
}

impl Status {
    fn name(&self) -> &'static str {
        match self {
            Status::Open => "open",
            Status::Claimed => "claimed",
            Status::Ended => "ended",
            Status::Failed(_) => "failed",
            Status::UsageLimit(_) => "usage_limit",
            Status::TimedOut => "timed_out",
        }
    }

    /// Whether a supervisor may still claim it or end it.
    fn live(&self) -> bool {
        match self {
            Status::Open | Status::Claimed => true,
            Status::Ended | Status::Failed(_) | Status::UsageLimit(_) | Status::TimedOut => false,
        }
    }
}

/// How a supervisor stops a claimed session it cannot finish.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// It gave up: the session fails.
    GiveUp,
    /// It reached its usage limit, which resets at the time given when it said one.
    UsageLimit(Option<DateTime<Local>>),
}

/// How many replies a state cannot use an offer turns down before its session fails.
pub const TURN_DOWNS: u32 = 3;

/// A token no other claim has: what `ns session end` looks for in the harness's saved sessions.
/// It needs only to be unique, not secret.
fn token_new(id: &str) -> String {
    use sha2::{Digest, Sha256};
    use std::hash::{BuildHasher, Hasher};
    let mut seed = std::collections::hash_map::RandomState::new().build_hasher();
    seed.write(id.as_bytes());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let digest = Sha256::new()
        .chain_update(id)
        .chain_update(nanos.to_le_bytes())
        .chain_update(std::process::id().to_le_bytes())
        .chain_update(seed.finish().to_le_bytes())
        .finalize();
    let hex: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("ns-session-{hex}")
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
    /// Whether the session must leave the workspace as it found it. A session that only reads
    /// must always.
    pub keeps_workspace: bool,
    /// The model `ns` would choose for it. `None` is the harness's own.
    pub model: Option<String>,
    /// The effort `ns` would choose for it. `None` is the harness's own.
    pub effort: Option<String>,
    /// What the session is told to do.
    pub prompt: String,
    /// The variables the session is told to run its commands with, as `ns` would set them on a
    /// session it started.
    pub env: BTreeMap<String, String>,
    pub status: Status,
    /// The session's final reply, once it ended.
    pub reply: Option<String>,
    /// The model the session ran on, as the one who ended it named it.
    pub ran_on: Option<String>,
    /// What its reply must hold for the state to use it.
    pub needs: Needs,
    /// How many replies it turned down.
    pub turned_down: u32,
    /// The workspace as it was when a session that must keep it claimed it, to put it back to.
    pub held: Option<String>,
    /// The one-off token `ns session start` printed, by which `ns session end` finds the
    /// session's transcript; set at the claim.
    pub token: Option<String>,
    /// When it was claimed.
    pub claimed_at: Option<DateTime<Local>>,
    /// The session's transcript, once it ended and one was found.
    pub transcript: Option<String>,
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
            "effort": self.effort,
            "claimed": self.status == Status::Claimed,
        })
    }

    /// Puts the workspace back as it was held at the claim, and says whether the session had
    /// changed it. One that need not keep the workspace holds nothing, and is never put back.
    pub fn workspace_put_back(&self, vcs: &dyn Vcs) -> Result<bool> {
        match &self.held {
            Some(saved) => vcs.workspace_restore(&self.workspace, saved),
            None => Ok(false),
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "unit": self.unit,
            "state": self.state,
            "workspace": self.workspace.display().to_string(),
            "write": self.write,
            "keeps_workspace": self.keeps_workspace,
            "model": self.model,
            "effort": self.effort,
            "prompt": self.prompt,
            "env": self.env,
            "status": self.status.name(),
            "why": match &self.status {
                Status::Failed(why) => Some(why.as_str()),
                _ => None,
            },
            "resets": match self.status {
                Status::UsageLimit(resets) => resets.map(|at| at.to_rfc3339()),
                _ => None,
            },
            "reply": self.reply,
            "ran_on": self.ran_on,
            "needs": self.needs.name(),
            "turned_down": self.turned_down,
            "held": self.held,
            "token": self.token,
            "claimed_at": self.claimed_at.map(|at| at.to_rfc3339()),
            "transcript": self.transcript,
        })
    }

    fn from_json(v: &Value) -> Option<Offer> {
        Some(Offer {
            id: v["id"].as_str()?.to_string(),
            unit: v["unit"].as_u64()?,
            state: v["state"].as_str()?.to_string(),
            workspace: PathBuf::from(v["workspace"].as_str()?),
            write: v["write"].as_bool()?,
            keeps_workspace: v["keeps_workspace"].as_bool()?,
            model: v["model"].as_str().map(String::from),
            effort: v["effort"].as_str().map(String::from),
            prompt: v["prompt"].as_str()?.to_string(),
            // An offer an older `ns` made has none.
            env: match v.get("env") {
                None => BTreeMap::new(),
                Some(env) => env
                    .as_object()?
                    .iter()
                    .map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                    .collect::<Option<_>>()?,
            },
            status: match v["status"].as_str()? {
                "open" => Status::Open,
                "claimed" => Status::Claimed,
                "ended" => Status::Ended,
                "failed" => Status::Failed(v["why"].as_str()?.to_string()),
                "usage_limit" => Status::UsageLimit(match v["resets"].as_str() {
                    Some(at) => Some(DateTime::parse_from_rfc3339(at).ok()?.with_timezone(&Local)),
                    None => None,
                }),
                "timed_out" => Status::TimedOut,
                _ => return None,
            },
            reply: v["reply"].as_str().map(String::from),
            ran_on: v["ran_on"].as_str().map(String::from),
            needs: Needs::parse(v["needs"].as_str()?)?,
            turned_down: u32::try_from(v["turned_down"].as_u64()?).ok()?,
            held: v["held"].as_str().map(String::from),
            token: v["token"].as_str().map(String::from),
            claimed_at: match v["claimed_at"].as_str() {
                Some(at) => Some(DateTime::parse_from_rfc3339(at).ok()?.with_timezone(&Local)),
                None => None,
            },
            transcript: v["transcript"].as_str().map(String::from),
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
    /// Its session did not end in time, and the run counted it as timed out.
    TimedOut,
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
            Refused::TimedOut => {
                "its time ran out: the run counted the session as timed out, and offers the \
                 session again under the next number while the state has attempts left"
            }
        })
    }
}

impl std::error::Error for Refused {}

/// Why `ns session end` did not take a reply. Unlike [`Refused`], the offer changed.
#[derive(Debug, PartialEq, Eq)]
pub enum NotTaken {
    /// The reply lacks what the state needs, and the offer stays claimed for a better one.
    TurnedDown { missing: &'static str, left: u32 },
    /// The session failed for the reason given, and the run goes on without it.
    Failed(String),
}

impl std::fmt::Display for NotTaken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotTaken::TurnedDown { missing, left } => write!(
                f,
                "the reply is turned down: {missing}; end the session again with one that has it \
                 ({left} more turned down and the session fails)"
            ),
            NotTaken::Failed(why) => write!(f, "the session failed: {why}"),
        }
    }
}

impl std::error::Error for NotTaken {}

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

    /// The offers that a supervisor may still claim or end, by id.
    pub fn list(&self) -> Result<Vec<Offer>> {
        let mut offers = self.all()?;
        offers.retain(|o| o.status.live());
        Ok(offers)
    }

    /// Every offer, by id. A file that is not an offer is skipped.
    fn all(&self) -> Result<Vec<Offer>> {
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
                offers.push(offer);
            }
        }
        offers.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(offers)
    }

    /// Claims the open offer `id` and returns it, holding in it what `hold` returns of it, with a
    /// new token and the time. A [`Refused`] error, and nothing changed, when it is not open.
    pub fn claim(
        &self,
        id: &str,
        hold: impl FnOnce(&Offer) -> Result<Option<String>>,
    ) -> Result<Offer> {
        let _lock = lock::lock_wait(&self.dir, LOCK)?;
        let mut offer = self.claimable(id, Status::Open)?;
        offer.held = hold(&offer)?;
        offer.token = Some(token_new(id));
        offer.claimed_at = Some(Local::now());
        offer.status = Status::Claimed;
        self.write(&offer)?;
        Ok(offer)
    }

    /// The offer `id`, when its status is `want`; a [`Refused`] error otherwise.
    fn claimable(&self, id: &str, want: Status) -> Result<Offer> {
        let offer = self.get(id)?.ok_or(Refused::Unknown)?;
        if offer.status == want {
            return Ok(offer);
        }
        Err(match offer.status {
            Status::Open => Refused::Unclaimed,
            Status::Claimed => Refused::Claimed,
            Status::Ended | Status::Failed(_) | Status::UsageLimit(_) => Refused::Ended,
            Status::TimedOut => Refused::TimedOut,
        }
        .into())
    }

    /// Ends the claimed offer `id` with the session's `reply`, its `transcript` when one was found,
    /// and the model it `ran_on`. A
    /// [`Refused`] error, and nothing changed, when it is not claimed. First `put_back` is asked
    /// whether the session changed what it must not, putting it back: then the session fails.
    /// A reply that lacks what the offer needs is turned down, and the [`TURN_DOWNS`]th fails the
    /// session. Each is a [`NotTaken`] error.
    pub fn end(
        &self,
        id: &str,
        reply: &str,
        transcript: Option<&str>,
        ran_on: Option<&str>,
        put_back: impl FnOnce(&Offer) -> Result<bool>,
    ) -> Result<()> {
        let _lock = lock::lock_wait(&self.dir, LOCK)?;
        let mut offer = self.claimable(id, Status::Claimed)?;
        offer.reply = Some(reply.to_string());
        offer.transcript = transcript.map(String::from);
        offer.ran_on = ran_on.map(String::from);
        let not_taken = if put_back(&offer)? {
            let why = "it must leave the workspace as it found it, but changed it; the \
                       workspace is put back as it was when the session was claimed"
                .to_string();
            offer.status = Status::Failed(why.clone());
            Some(NotTaken::Failed(why))
        } else if let Some(missing) = offer.needs.missing(reply) {
            offer.turned_down += 1;
            if offer.turned_down >= TURN_DOWNS {
                let why = format!("its reply was turned down {TURN_DOWNS} times: {missing}");
                offer.status = Status::Failed(why.clone());
                Some(NotTaken::Failed(why))
            } else {
                offer.reply = None;
                offer.transcript = None;
                offer.ran_on = None;
                Some(NotTaken::TurnedDown {
                    missing,
                    left: TURN_DOWNS - offer.turned_down,
                })
            }
        } else {
            offer.status = Status::Ended;
            None
        };
        self.write(&offer)?;
        match not_taken {
            Some(e) => Err(e.into()),
            None => Ok(()),
        }
    }

    /// Stops the claimed offer `id` as `how` says, once `put_back` has put back what its session
    /// changed and must not have, as [`Offers::end`] does. A [`Refused`] error, and nothing
    /// changed, when it is not claimed.
    pub fn stop(
        &self,
        id: &str,
        how: Stop,
        put_back: impl FnOnce(&Offer) -> Result<bool>,
    ) -> Result<()> {
        let _lock = lock::lock_wait(&self.dir, LOCK)?;
        let mut offer = self.claimable(id, Status::Claimed)?;
        // The stop says already how the session ends; a change only has to be undone, so that
        // the next session is not held to it.
        put_back(&offer)?;
        offer.status = match how {
            Stop::GiveUp => Status::Failed("the supervisor gave up on it".into()),
            Stop::UsageLimit(resets) => Status::UsageLimit(resets),
        };
        self.write(&offer)
    }

    /// Counts the claimed offer `id` as timed out, once `put_back` has put back what its session
    /// changed and must not have, and returns whether it was still claimed. One that has moved on
    /// is left as it is, for the run to read.
    pub fn time_out(
        &self,
        id: &str,
        put_back: impl FnOnce(&Offer) -> Result<bool>,
    ) -> Result<bool> {
        let _lock = lock::lock_wait(&self.dir, LOCK)?;
        let Some(mut offer) = self.get(id)? else {
            return Ok(false);
        };
        if offer.status != Status::Claimed {
            return Ok(false);
        }
        put_back(&offer)?;
        offer.status = Status::TimedOut;
        self.write(&offer)?;
        Ok(true)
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

    /// Removes every offer of `unit`, and returns the ids of those a supervisor could still
    /// claim or end.
    pub fn unit_remove(&self, unit: u64) -> Result<Vec<String>> {
        let mut removed = Vec::new();
        for offer in self.all()?.into_iter().filter(|o| o.unit == unit) {
            self.remove(&offer.id)?;
            if offer.status.live() {
                removed.push(offer.id);
            }
        }
        Ok(removed)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn refused_of(error: &anyhow::Error) -> Option<&Refused> {
        error.downcast_ref::<Refused>()
    }

    fn store() -> (tempfile::TempDir, Offers) {
        let tmp = tempfile::tempdir().unwrap();
        let offers = Offers::of(tmp.path());
        (tmp, offers)
    }

    pub(crate) fn offer(unit: u64, state: &str, n: usize) -> Offer {
        Offer {
            id: Offer::id_of(unit, state, n),
            unit,
            state: state.into(),
            workspace: PathBuf::from("/w/5"),
            write: true,
            keeps_workspace: false,
            model: Some("opus".into()),
            effort: Some("high".into()),
            prompt: "Build it.".into(),
            env: [("A".to_string(), "it's".to_string())].into(),
            status: Status::Open,
            reply: None,
            ran_on: None,
            needs: Needs::Anything,
            turned_down: 0,
            held: None,
            token: None,
            claimed_at: None,
            transcript: None,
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

    /// Writes `offer`'s file as an `ns` would, with its `env` field replaced by `env`, or left
    /// out when `env` is `None`.
    fn offer_file_write(offers: &Offers, offer: &Offer, env: Option<Value>) {
        let mut json = offer.to_json();
        let fields = json.as_object_mut().unwrap();
        match env {
            Some(env) => fields.insert("env".into(), env),
            None => fields.remove("env"),
        };
        std::fs::create_dir_all(&offers.dir).unwrap();
        std::fs::write(offers.path(&offer.id), json.to_string()).unwrap();
    }

    #[test]
    fn an_offer_without_an_effort_reads_as_having_none() {
        let (_tmp, offers) = store();
        let older = Offer {
            effort: None,
            ..offer(5, "build", 1)
        };
        let mut json = older.to_json();
        json.as_object_mut().unwrap().remove("effort");
        std::fs::create_dir_all(&offers.dir).unwrap();
        std::fs::write(offers.path(&older.id), json.to_string()).unwrap();
        assert_eq!(offers.get("5-build-1").unwrap(), Some(older));
    }

    #[test]
    fn an_offer_without_env_reads_as_having_none() {
        let (_tmp, offers) = store();
        let older = Offer {
            env: BTreeMap::new(),
            ..offer(5, "build", 1)
        };
        offer_file_write(&offers, &older, None);
        assert_eq!(offers.get("5-build-1").unwrap(), Some(older));
    }

    #[test]
    fn an_offer_whose_env_is_not_strings_reads_as_none() {
        let (_tmp, offers) = store();
        for env in [json!({"A": 1}), json!(["A"]), json!(null)] {
            offer_file_write(&offers, &offer(5, "build", 1), Some(env.clone()));
            let read = offers.get("5-build-1").unwrap_err();
            assert!(
                format!("{read:#}").ends_with("5-build-1.json is not an offer"),
                "{env}: {read:#}"
            );
            assert_eq!(offers.list().unwrap(), Vec::new(), "{env}");
        }
    }

    #[test]
    fn a_claim_takes_an_open_offer_once() {
        let (_tmp, offers) = store();
        offers.make(&offer(5, "build", 1)).unwrap();
        assert_eq!(
            offers.claim("5-build-1", |_| Ok(None)).unwrap().status,
            Status::Claimed
        );
        let again = offers.claim("5-build-1", |_| Ok(None)).unwrap_err();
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
        offers.claim("5-build-1", |_| Ok(None)).unwrap();
        offers
            .end("5-build-1", "done", None, Some("sonnet"), |_| Ok(false))
            .unwrap();
        let ended = offers.get("5-build-1").unwrap().unwrap();
        assert_eq!(ended.status, Status::Ended);
        assert_eq!(ended.reply.as_deref(), Some("done"));
        assert_eq!(ended.ran_on.as_deref(), Some("sonnet"));
        for id in ["5-build-1", "9-build-1", "../x", ""] {
            let claim = offers.claim(id, |_| Ok(None)).unwrap_err();
            let end = offers.end(id, "x", None, None, |_| Ok(false)).unwrap_err();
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
        let end = offers
            .end("5-build-1", "x", None, None, |_| Ok(false))
            .unwrap_err();
        assert_eq!(refused_of(&end), Some(&Refused::Unclaimed));
        assert_eq!(offers.get("5-build-1").unwrap(), Some(offer(5, "build", 1)));
    }

    #[test]
    fn list_holds_the_offers_that_have_not_ended_and_skips_strangers() {
        let (_tmp, offers) = store();
        offers.make(&offer(5, "verify", 1)).unwrap();
        offers.make(&offer(5, "build", 1)).unwrap();
        offers.make(&offer(6, "build", 1)).unwrap();
        offers.claim("6-build-1", |_| Ok(None)).unwrap();
        offers
            .end("6-build-1", "x", None, None, |_| Ok(false))
            .unwrap();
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

    /// A claimed offer of a check, which needs a verdict line.
    fn claimed_check(offers: &Offers) -> &'static str {
        let mut check = offer(5, "verify", 1);
        check.needs = Needs::Verdict;
        check.keeps_workspace = true;
        offers.make(&check).unwrap();
        offers.claim("5-verify-1", |_| Ok(None)).unwrap();
        "5-verify-1"
    }

    fn not_taken_of(error: &anyhow::Error) -> Option<&NotTaken> {
        error.downcast_ref::<NotTaken>()
    }

    #[test]
    fn a_reply_without_what_it_needs_is_turned_down_and_the_offer_stays_claimed() {
        let (_tmp, offers) = store();
        let id = claimed_check(&offers);
        let error = offers
            .end(id, "looked", None, None, |_| Ok(false))
            .unwrap_err();
        let missing = "the reply does not end with a verdict line: `VERDICT: PASS`, \
                       `VERDICT: FAIL`, `VERDICT: INCONCLUSIVE` or `VERDICT: ERROR`";
        assert_eq!(
            not_taken_of(&error),
            Some(&NotTaken::TurnedDown { missing, left: 2 })
        );
        let offer = offers.get(id).unwrap().unwrap();
        assert_eq!(offer.status, Status::Claimed);
        assert_eq!(offer.turned_down, 1);
        assert_eq!(offer.reply, None);
        offers
            .end(id, "looked\nVERDICT: PASS\n", None, Some("m"), |_| {
                Ok(false)
            })
            .unwrap();
        let ended = offers.get(id).unwrap().unwrap();
        assert_eq!(ended.status, Status::Ended);
        assert_eq!(ended.reply.as_deref(), Some("looked\nVERDICT: PASS\n"));
    }

    #[test]
    fn the_third_reply_turned_down_fails_the_session() {
        let (_tmp, offers) = store();
        let id = claimed_check(&offers);
        for left in [2, 1] {
            let error = offers.end(id, "no", None, None, |_| Ok(false)).unwrap_err();
            assert!(
                matches!(not_taken_of(&error), Some(NotTaken::TurnedDown { left: l, .. }) if *l == left)
            );
        }
        let error = offers.end(id, "no", None, None, |_| Ok(false)).unwrap_err();
        let why = "its reply was turned down 3 times: the reply does not end with a verdict \
                   line: `VERDICT: PASS`, `VERDICT: FAIL`, `VERDICT: INCONCLUSIVE` or \
                   `VERDICT: ERROR`";
        assert_eq!(not_taken_of(&error), Some(&NotTaken::Failed(why.into())));
        assert_eq!(
            offers.get(id).unwrap().unwrap().status,
            Status::Failed(why.into())
        );
        assert!(offers.list().unwrap().is_empty());
    }

    #[test]
    fn a_session_that_changed_what_it_must_not_fails_whatever_its_reply() {
        let (_tmp, offers) = store();
        let id = claimed_check(&offers);
        let error = offers
            .end(id, "VERDICT: PASS", None, None, |_| Ok(true))
            .unwrap_err();
        let why = "it must leave the workspace as it found it, but changed it; the workspace \
                   is put back as it was when the session was claimed";
        assert_eq!(not_taken_of(&error), Some(&NotTaken::Failed(why.into())));
        assert_eq!(
            offers.get(id).unwrap().unwrap().status,
            Status::Failed(why.into())
        );
    }

    #[test]
    fn a_claim_holds_what_it_is_given_and_an_end_is_asked_with_it() {
        let (_tmp, offers) = store();
        offers.make(&offer(5, "build", 1)).unwrap();
        let claimed = offers
            .claim("5-build-1", |_| Ok(Some("saved".into())))
            .unwrap();
        assert_eq!(claimed.held.as_deref(), Some("saved"));
        let mut asked = None;
        offers
            .end("5-build-1", "done", None, None, |o| {
                asked = o.held.clone();
                Ok(false)
            })
            .unwrap();
        assert_eq!(asked.as_deref(), Some("saved"));
    }

    #[test]
    fn each_claim_has_a_token_of_its_own() {
        let (_tmp, offers) = store();
        offers.make(&offer(5, "build", 1)).unwrap();
        offers.make(&offer(5, "build", 2)).unwrap();
        let a = offers.claim("5-build-1", |_| Ok(None)).unwrap();
        let b = offers.claim("5-build-2", |_| Ok(None)).unwrap();
        let (a, b) = (a.token.unwrap(), b.token.unwrap());
        assert!(
            a.starts_with("ns-session-") && a.len() == "ns-session-".len() + 32,
            "{a}"
        );
        assert_ne!(a, b);
        let kept = offers.get("5-build-1").unwrap().unwrap();
        assert_eq!(kept.token.as_deref(), Some(a.as_str()));
        assert!(kept.claimed_at.is_some());
    }

    #[test]
    fn an_end_keeps_the_transcript_and_a_reply_turned_down_does_not() {
        let (_tmp, offers) = store();
        let id = claimed_check(&offers);
        offers
            .end(id, "looked", Some("{}"), None, |_| Ok(false))
            .unwrap_err();
        assert_eq!(offers.get(id).unwrap().unwrap().transcript, None);
        offers
            .end(
                id,
                "VERDICT: PASS",
                Some("{\"type\":\"user\"}"),
                None,
                |_| Ok(false),
            )
            .unwrap();
        assert_eq!(
            offers.get(id).unwrap().unwrap().transcript.as_deref(),
            Some("{\"type\":\"user\"}")
        );
    }

    #[test]
    fn a_stop_ends_only_a_claimed_offer_as_it_says() {
        let (_tmp, offers) = store();
        offers.make(&offer(5, "build", 1)).unwrap();
        let early = offers
            .stop("5-build-1", Stop::GiveUp, |_| Ok(false))
            .unwrap_err();
        assert_eq!(refused_of(&early), Some(&Refused::Unclaimed));
        offers.claim("5-build-1", |_| Ok(None)).unwrap();
        offers
            .stop("5-build-1", Stop::GiveUp, |_| Ok(false))
            .unwrap();
        assert_eq!(
            offers.get("5-build-1").unwrap().unwrap().status,
            Status::Failed("the supervisor gave up on it".into())
        );
        let again = offers
            .stop("5-build-1", Stop::GiveUp, |_| Ok(false))
            .unwrap_err();
        assert_eq!(refused_of(&again), Some(&Refused::Ended));

        use chrono::TimeZone;
        let at = Local.with_ymd_and_hms(2026, 3, 10, 13, 0, 0).unwrap();
        for (n, resets) in [(2, Some(at)), (3, None)] {
            offers.make(&offer(5, "build", n)).unwrap();
            let id = Offer::id_of(5, "build", n);
            offers.claim(&id, |_| Ok(None)).unwrap();
            offers
                .stop(&id, Stop::UsageLimit(resets), |_| Ok(false))
                .unwrap();
            assert_eq!(
                offers.get(&id).unwrap().unwrap().status,
                Status::UsageLimit(resets)
            );
        }
    }

    #[test]
    fn a_stop_and_a_time_out_put_the_workspace_back_with_what_the_claim_held() {
        let (_tmp, offers) = store();
        use chrono::TimeZone;
        let at = Local.with_ymd_and_hms(2026, 3, 10, 13, 0, 0).unwrap();
        for (n, how) in [
            (1, Some(Stop::GiveUp)),
            (2, Some(Stop::UsageLimit(Some(at)))),
            (3, None),
        ] {
            offers.make(&offer(5, "verify", n)).unwrap();
            let id = Offer::id_of(5, "verify", n);
            offers
                .claim(&id, |_| Ok(Some(format!("saved {n}"))))
                .unwrap();
            let mut asked = None;
            let put_back = |o: &Offer| {
                asked = o.held.clone();
                Ok(true)
            };
            match how {
                Some(how) => offers.stop(&id, how, put_back).unwrap(),
                None => assert!(offers.time_out(&id, put_back).unwrap()),
            }
            assert_eq!(asked, Some(format!("saved {n}")), "{id}");
        }
    }

    #[test]
    fn an_offer_out_of_time_is_kept_and_a_late_end_is_told_why() {
        let (_tmp, offers) = store();
        offers.make(&offer(5, "build", 1)).unwrap();
        assert!(!offers.time_out("5-build-1", |_| Ok(false)).unwrap());
        offers.claim("5-build-1", |_| Ok(None)).unwrap();
        assert!(offers.time_out("5-build-1", |_| Ok(false)).unwrap());
        let late = offers
            .end("5-build-1", "x", None, None, |_| Ok(false))
            .unwrap_err();
        assert_eq!(refused_of(&late), Some(&Refused::TimedOut));
        assert!(format!("{late}").contains("its time ran out"));
        assert!(offers.list().unwrap().is_empty());
        assert!(offers.unit_remove(5).unwrap().is_empty());
        assert_eq!(offers.get("5-build-1").unwrap(), None);
    }
}
