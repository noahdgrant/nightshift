//! The offers of supervised runs: each a session that a run of `ns unit run --supervised` waits for
//! a supervisor to run. It is claimed by `ns session start` and ended by `ns session end`; the run
//! that made it reads the reply and removes the file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::harness::Needs;
use crate::lock;
use crate::loose::plain;
use crate::vcs::Vcs;

/// Every change to an offer is made under it, so that two claims of one offer never both win.
const LOCK: &str = "offers.lock";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Open,
    Claimed,
    Ended,
    Failed(String),
    /// With the time it resets, when the supervisor gave one.
    UsageLimit(Option<DateTime<Local>>),
    /// Kept, so that a late `ns session end` is told so.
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

    fn live(&self) -> bool {
        match self {
            Status::Open | Status::Claimed => true,
            Status::Ended | Status::Failed(_) | Status::UsageLimit(_) | Status::TimedOut => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    GiveUp,
    /// With the time it resets, when the supervisor gave one.
    UsageLimit(Option<DateTime<Local>>),
}

pub const TURN_DOWNS: u32 = 3;

/// It needs only to be unique, not secret: `ns session end` looks for it in the harness's saved
/// sessions.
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
    let hex: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
    format!("ns-session-{hex}")
}

#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    /// `<unit>-<state>-<n>`, where `n` is the number its transcript is kept under.
    pub id: String,
    pub unit: u64,
    pub state: String,
    pub workspace: PathBuf,
    pub write: bool,
    /// Whether the session must leave the workspace as it found it. A session that only reads
    /// must always.
    pub keeps_workspace: bool,
    /// The one `ns` would choose. `None` is the harness's own.
    pub model: Option<String>,
    /// The one `ns` would choose. `None` is the harness's own.
    pub effort: Option<String>,
    pub prompt: String,
    pub env: BTreeMap<String, String>,
    pub status: Status,
    pub reply: Option<String>,
    /// As the one who ended it named it.
    pub ran_on: Option<String>,
    pub needs: Needs,
    pub turned_down: u32,
    /// The workspace as it was at the claim, for a session that must leave it so.
    pub held: Option<String>,
    /// Printed by `ns session start`, and by it `ns session end` finds the session's transcript.
    pub token: Option<String>,
    pub claimed_at: Option<DateTime<Local>>,
    pub transcript: Option<String>,
}

impl Offer {
    pub fn id_of(unit: u64, state: &str, n: usize) -> String {
        format!("{unit}-{state}-{n}")
    }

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

    pub fn workspace_put_back(&self, vcs: &dyn Vcs) -> Result<bool> {
        match &self.held {
            Some(saved) => vcs.workspace_restore(&self.workspace, saved),
            None => Ok(false),
        }
    }

    fn kept(&self) -> OfferKept {
        OfferKept {
            id: self.id.clone(),
            unit: self.unit,
            state: self.state.clone(),
            workspace: self.workspace.clone(),
            write: self.write,
            keeps_workspace: self.keeps_workspace,
            model: self.model.clone(),
            effort: self.effort.clone(),
            prompt: self.prompt.clone(),
            env: self.env.clone(),
            status: self.status.name().to_string(),
            why: match &self.status {
                Status::Failed(why) => Some(why.clone()),
                Status::Open
                | Status::Claimed
                | Status::Ended
                | Status::UsageLimit(_)
                | Status::TimedOut => None,
            },
            resets: match self.status {
                Status::UsageLimit(resets) => resets.map(|at| at.to_rfc3339()),
                Status::Open
                | Status::Claimed
                | Status::Ended
                | Status::Failed(_)
                | Status::TimedOut => None,
            },
            reply: self.reply.clone(),
            ran_on: self.ran_on.clone(),
            needs: self.needs.name().to_string(),
            turned_down: self.turned_down,
            held: self.held.clone(),
            token: self.token.clone(),
            claimed_at: self.claimed_at.map(|at| at.to_rfc3339()),
            transcript: self.transcript.clone(),
        }
    }

    fn read(kept: OfferKept) -> Result<Offer> {
        let time = |at: Option<String>| -> Result<Option<DateTime<Local>>> {
            at.map(|at| Ok(DateTime::parse_from_rfc3339(&at)?.with_timezone(&Local)))
                .transpose()
        };
        Ok(Offer {
            status: match kept.status.as_str() {
                "open" => Status::Open,
                "claimed" => Status::Claimed,
                "ended" => Status::Ended,
                "failed" => Status::Failed(kept.why.context("missing field `why`")?),
                "usage_limit" => Status::UsageLimit(time(kept.resets).context("bad `resets`")?),
                "timed_out" => Status::TimedOut,
                other => bail!("unknown `status` {other:?}"),
            },
            needs: Needs::parse(&kept.needs)
                .with_context(|| format!("unknown `needs` {:?}", kept.needs))?,
            claimed_at: time(kept.claimed_at).context("bad `claimed_at`")?,
            id: kept.id,
            unit: kept.unit,
            state: kept.state,
            workspace: kept.workspace,
            write: kept.write,
            keeps_workspace: kept.keeps_workspace,
            model: kept.model,
            effort: kept.effort,
            prompt: kept.prompt,
            env: kept.env,
            reply: kept.reply,
            ran_on: kept.ran_on,
            turned_down: kept.turned_down,
            held: kept.held,
            token: kept.token,
            transcript: kept.transcript,
        })
    }
}

/// What the file of an offer holds.
#[derive(Serialize, Deserialize)]
struct OfferKept {
    id: String,
    unit: u64,
    state: String,
    workspace: PathBuf,
    write: bool,
    keeps_workspace: bool,
    #[serde(default, deserialize_with = "plain")]
    model: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    effort: Option<String>,
    prompt: String,
    /// An offer an older `ns` made has none.
    #[serde(default)]
    env: BTreeMap<String, String>,
    status: String,
    /// Of `failed`, which needs it.
    #[serde(default, deserialize_with = "plain")]
    why: Option<String>,
    /// Of `usage_limit`.
    #[serde(default, deserialize_with = "plain")]
    resets: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    reply: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    ran_on: Option<String>,
    needs: String,
    turned_down: u32,
    #[serde(default, deserialize_with = "plain")]
    held: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    token: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    claimed_at: Option<String>,
    #[serde(default, deserialize_with = "plain")]
    transcript: Option<String>,
}

/// Nothing was changed.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    Unknown,
    Unclaimed,
    Claimed,
    Ended,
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

/// Unlike with [`Refused`], the offer changed.
#[derive(Debug, PartialEq, Eq)]
pub enum NotTaken {
    TurnedDown { missing: &'static str, left: u32 },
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
    pub fn at(dir: PathBuf) -> Offers {
        Offers { dir }
    }

    pub fn of(state_dir: &Path) -> Offers {
        Offers::at(state_dir.join("sessions"))
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    /// Takes the place of an offer of the same id that a run that died left behind.
    pub fn make(&self, offer: &Offer) -> Result<()> {
        let _lock = lock::lock_wait(&self.dir, LOCK)?;
        self.write(offer)
    }

    /// At once, so a reader sees the old offer or the new, never half.
    fn write(&self, offer: &Offer) -> Result<()> {
        let path = self.path(&offer.id);
        let new = path.with_extension("json.new");
        std::fs::write(&new, serde_json::to_string(&offer.kept())?)
            .with_context(|| format!("cannot write {}", new.display()))?;
        std::fs::rename(&new, &path).with_context(|| format!("cannot write {}", path.display()))
    }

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
        serde_json::from_str::<OfferKept>(&text)
            .map_err(anyhow::Error::from)
            .and_then(Offer::read)
            .with_context(|| format!("{} is not an offer", path.display()))
            .map(Some)
    }

    pub fn list(&self) -> Result<Vec<Offer>> {
        let mut offers = self.all()?;
        offers.retain(|o| o.status.live());
        Ok(offers)
    }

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

    /// `hold` returns what the offer keeps as `held`.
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

    /// `put_back` undoes what the session changed and must not have, and says whether there was
    /// any.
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
            offer.turned_down = offer.turned_down.saturating_add(1);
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
                    left: TURN_DOWNS.saturating_sub(offer.turned_down),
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

    /// Returns whether it was still claimed. One that has moved on is left as it is, for the run to
    /// read.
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

    pub fn remove(&self, id: &str) -> Result<()> {
        let _lock = lock::lock_wait(&self.dir, LOCK)?;
        match std::fs::remove_file(self.path(id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(e).with_context(|| format!("cannot remove the offer {id}"))
            }
            _ => Ok(()),
        }
    }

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

    fn offer_file_write(offers: &Offers, offer: &Offer, env: Option<Value>) {
        let mut json = serde_json::to_value(offer.kept()).unwrap();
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
        let mut json = serde_json::to_value(older.kept()).unwrap();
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
                format!("{read:#}").contains("5-build-1.json is not an offer: invalid type"),
                "{env}: {read:#}"
            );
            assert_eq!(offers.list().unwrap(), Vec::new(), "{env}");
        }
    }

    #[test]
    fn an_offer_that_lacks_what_it_needs_is_refused_with_the_name_of_that() {
        let (_tmp, offers) = store();
        offers.make(&offer(5, "build", 1)).unwrap();
        let path = offers.path("5-build-1");
        let whole: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for field in [
            "prompt",
            "keeps_workspace",
            "needs",
            "status",
            "turned_down",
        ] {
            let mut json = whole.clone();
            json.as_object_mut().unwrap().remove(field);
            std::fs::write(&path, json.to_string()).unwrap();
            let read = format!("{:#}", offers.get("5-build-1").unwrap_err());
            assert!(read.contains(&format!("missing field `{field}`")), "{read}");
        }
        let mut json = whole.clone();
        json["status"] = "failed".into();
        std::fs::write(&path, json.to_string()).unwrap();
        let read = format!("{:#}", offers.get("5-build-1").unwrap_err());
        assert!(
            read.ends_with("is not an offer: missing field `why`"),
            "{read}"
        );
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
        offers.make(&offer(5, "review", 1)).unwrap();
        offers.make(&offer(5, "build", 1)).unwrap();
        offers.make(&offer(6, "build", 1)).unwrap();
        offers.claim("6-build-1", |_| Ok(None)).unwrap();
        offers
            .end("6-build-1", "x", None, None, |_| Ok(false))
            .unwrap();
        std::fs::write(offers.dir.join("junk.json"), "{").unwrap();
        let ids: Vec<_> = offers.list().unwrap().into_iter().map(|o| o.id).collect();
        assert_eq!(ids, ["5-build-1", "5-review-1"]);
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

    fn claimed_check(offers: &Offers) -> &'static str {
        let mut check = offer(5, "review", 1);
        check.needs = Needs::Verdict;
        check.keeps_workspace = true;
        offers.make(&check).unwrap();
        offers.claim("5-review-1", |_| Ok(None)).unwrap();
        "5-review-1"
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
            offers.make(&offer(5, "review", n)).unwrap();
            let id = Offer::id_of(5, "review", n);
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
