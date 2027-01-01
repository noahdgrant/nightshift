//! What a person said ahead of time about merging change requests that wait for a person. Kept in
//! the repository's `ns` state directory, so it is never committed and never reaches another
//! machine.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Map, Value};

use crate::forge::ChangeRequestSeen;
use crate::loose::{self, plain};
use crate::runlog::RunLog;
use crate::vcs::Vcs;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Covers {
    Unit,
    All,
    /// One change request that `ns` did not make, at one commit.
    ChangeRequest,
    /// As [`Covers::ChangeRequest`], also where the deploy page guards the merge.
    Release,
}

impl Covers {
    pub fn name(self) -> &'static str {
        match self {
            Covers::Unit => "unit",
            Covers::All => "all",
            Covers::ChangeRequest => "change_request",
            Covers::Release => "release",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub covers: Covers,
    /// `None` for an approval that ends when its change request merges.
    pub until: Option<DateTime<Local>>,
    pub given: Option<DateTime<Local>>,
    pub note: Option<String>,
}

impl Approval {
    pub fn json(&self) -> Value {
        json!({
            "covers": self.covers.name(),
            "until": self.until.map(|t| t.to_rfc3339()),
            "note": self.note,
        })
    }
}

/// Once a recorded base of the unit was refused, whoever gave an earlier approval, or one of every
/// unit, did not know of the refusal.
pub fn approval_in_force(
    approvals: &dyn Approvals,
    log: &RunLog,
    unit: u64,
    now: DateTime<Local>,
) -> Result<Option<Approval>> {
    let Some(approval) = approvals.approval_find(unit, now)? else {
        return Ok(None);
    };
    let Some(refused) = log.base_refused_last(&unit.to_string())? else {
        return Ok(Some(approval));
    };
    let later = approval
        .given
        .and_then(|given| u64::try_from(given.timestamp()).ok())
        .is_some_and(|given| given > refused);
    Ok(match approval.covers {
        Covers::Unit if later => Some(approval),
        Covers::Unit | Covers::All | Covers::ChangeRequest | Covers::Release => None,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    Units,
    /// Also the change requests `ns` did not make, in the repository of this name.
    Repository(String),
}

/// Where a change request is, as an approval of it alone is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Repository {
    /// The one the approval is kept in.
    Own,
    /// Another, by its name as [`crate::forge::Forge::repository_name_get`] gives it.
    Other(String),
}

impl Repository {
    fn key(&self, number: u64) -> String {
        match self {
            Repository::Own => number.to_string(),
            Repository::Other(name) => format!("{}#{number}", name.to_ascii_lowercase()),
        }
    }
}

pub trait Approvals {
    fn approval_unit_add(&self, unit: u64, note: Option<&str>, now: DateTime<Local>) -> Result<()>;

    fn approval_all_add(
        &self,
        until: DateTime<Local>,
        note: Option<&str>,
        reach: &Reach,
    ) -> Result<()>;

    /// A change request that `ns` did not make, at the commit and into the base branch of `seen`.
    fn approval_change_request_add(
        &self,
        repository: &Repository,
        number: u64,
        seen: &ChangeRequestSeen,
        note: Option<&str>,
    ) -> Result<()>;

    /// As [`Approvals::approval_change_request_add`], in this repository and also for a merge that the
    /// deploy page guards.
    fn approval_release_add(
        &self,
        number: u64,
        seen: &ChangeRequestSeen,
        note: Option<&str>,
    ) -> Result<()>;

    fn approval_unit_revoke(&self, unit: u64) -> Result<()>;

    /// That of a release too.
    fn approval_change_request_revoke(&self, repository: &Repository, number: u64) -> Result<()>;

    fn approval_revoke_all(&self) -> Result<()>;

    fn approval_find(&self, unit: u64, now: DateTime<Local>) -> Result<Option<Approval>>;

    fn approval_change_request_find(
        &self,
        seen: &ChangeRequestSeen,
        now: DateTime<Local>,
    ) -> Result<Option<Approval>>;

    fn approval_release_find(&self, seen: &ChangeRequestSeen) -> Result<Option<Approval>>;

    fn approval_use(&self, unit: u64, approval: &Approval) -> Result<()> {
        match approval.covers {
            Covers::Unit => self.approval_unit_revoke(unit),
            Covers::All | Covers::ChangeRequest | Covers::Release => Ok(()),
        }
    }
}

pub struct NoApprovals;

impl Approvals for NoApprovals {
    fn approval_unit_add(&self, _: u64, _: Option<&str>, _: DateTime<Local>) -> Result<()> {
        anyhow::bail!("there is no repository to keep an approval in")
    }
    fn approval_all_add(&self, _: DateTime<Local>, _: Option<&str>, _: &Reach) -> Result<()> {
        anyhow::bail!("there is no repository to keep an approval in")
    }
    fn approval_change_request_add(
        &self,
        _: &Repository,
        _: u64,
        _: &ChangeRequestSeen,
        _: Option<&str>,
    ) -> Result<()> {
        anyhow::bail!("there is no repository to keep an approval in")
    }
    fn approval_release_add(&self, _: u64, _: &ChangeRequestSeen, _: Option<&str>) -> Result<()> {
        anyhow::bail!("there is no repository to keep an approval in")
    }
    fn approval_release_find(&self, _: &ChangeRequestSeen) -> Result<Option<Approval>> {
        Ok(None)
    }
    fn approval_change_request_revoke(&self, _: &Repository, _: u64) -> Result<()> {
        Ok(())
    }
    fn approval_change_request_find(
        &self,
        _: &ChangeRequestSeen,
        _: DateTime<Local>,
    ) -> Result<Option<Approval>> {
        Ok(None)
    }
    fn approval_unit_revoke(&self, _: u64) -> Result<()> {
        Ok(())
    }
    fn approval_revoke_all(&self) -> Result<()> {
        Ok(())
    }
    fn approval_find(&self, _: u64, _: DateTime<Local>) -> Result<Option<Approval>> {
        Ok(None)
    }
}

pub struct FileApprovals {
    path: PathBuf,
}

impl FileApprovals {
    pub fn open(vcs: &dyn Vcs, root: &Path) -> Result<FileApprovals> {
        Ok(FileApprovals {
            path: vcs.state_dir_find(root)?.join("approvals.json"),
        })
    }

    fn read(&self) -> Result<Kept> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Kept::default()),
            Err(e) => {
                return Err(e).with_context(|| format!("cannot read {}", self.path.display()))
            }
        };
        let value: Value = serde_json::from_str(&text)
            .with_context(|| format!("{} is not valid JSON", self.path.display()))?;
        loose::object_read(value)
            .with_context(|| format!("{} holds no JSON object", self.path.display()))
    }

    /// Renamed into place, so that a hook reading at the same moment never sees half.
    fn write(&self, kept: &Kept) -> Result<()> {
        let dir = self.path.parent().context("approvals have no directory")?;
        std::fs::create_dir_all(dir)?;
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string(kept)?)
            .with_context(|| format!("cannot write {}", tmp.display()))?;
        std::fs::rename(&tmp, &self.path)
            .with_context(|| format!("cannot write {}", self.path.display()))
    }
}

/// What the file holds. Two versions of `ns` may keep approvals in it, so what this one does not
/// know is written back as it was.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// By the unit's number.
    #[serde(deserialize_with = "map", skip_serializing_if = "Map::is_empty")]
    units: Map<String, Value>,
    #[serde(skip_serializing_if = "Value::is_null")]
    all: Value,
    /// By [`Repository::key`].
    #[serde(deserialize_with = "map", skip_serializing_if = "Map::is_empty")]
    change_requests: Map<String, Value>,
    /// By the number of the change request, each as in `change_requests`. Apart from those, so that
    /// none of them counts for a release.
    #[serde(deserialize_with = "map", skip_serializing_if = "Map::is_empty")]
    releases: Map<String, Value>,
    #[serde(flatten)]
    others: Map<String, Value>,
}

fn map<'de, D: Deserializer<'de>>(from: D) -> Result<Map<String, Value>, D::Error> {
    Ok(plain(from)?.unwrap_or_default())
}

/// The approval of one unit counts however little it says.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct UnitKept {
    #[serde(deserialize_with = "plain")]
    note: Option<String>,
    /// An older `ns` did not keep it.
    #[serde(deserialize_with = "plain")]
    given: Option<String>,
}

/// It covers nothing without `until`, and no change request `ns` did not make without
/// `other_changes`.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct AllKept {
    #[serde(deserialize_with = "plain")]
    until: Option<String>,
    #[serde(deserialize_with = "plain")]
    note: Option<String>,
    /// The name of the repository.
    #[serde(deserialize_with = "plain", skip_serializing_if = "Option::is_none")]
    other_changes: Option<String>,
}

/// It covers nothing without all but the note.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct ChangeRequestKept {
    #[serde(deserialize_with = "plain")]
    url: Option<String>,
    #[serde(deserialize_with = "plain")]
    commit: Option<String>,
    #[serde(deserialize_with = "plain")]
    base: Option<String>,
    #[serde(deserialize_with = "plain")]
    note: Option<String>,
}

impl ChangeRequestKept {
    fn of(seen: &ChangeRequestSeen, note: Option<&str>) -> ChangeRequestKept {
        ChangeRequestKept {
            url: Some(seen.url.clone()),
            commit: Some(seen.commit.clone()),
            base: Some(seen.base.clone()),
            note: note.map(String::from),
        }
    }

    /// The one of `among` that covers `seen`.
    fn find(among: &Map<String, Value>, seen: &ChangeRequestSeen) -> Option<ChangeRequestKept> {
        among
            .values()
            .filter_map(|own| loose::object_read::<ChangeRequestKept>(own.clone()))
            .find(|own| own.covers(seen))
    }

    fn covers(&self, seen: &ChangeRequestSeen) -> bool {
        self.url.as_ref() == Some(&seen.url)
            && self.commit.as_ref() == Some(&seen.commit)
            && self.base.as_ref() == Some(&seen.base)
    }
}

impl Kept {
    fn all_in_force(&self, now: DateTime<Local>) -> Option<(AllKept, DateTime<Local>)> {
        let all: AllKept = loose::object_read(self.all.clone())?;
        let until = time_of(all.until.as_deref()?).filter(|until| *until > now)?;
        Some((all, until))
    }
}

fn time_of(time: &str) -> Option<DateTime<Local>> {
    let time = DateTime::parse_from_rfc3339(time).ok()?;
    Some(time.with_timezone(&Local))
}

impl Approvals for FileApprovals {
    fn approval_unit_add(&self, unit: u64, note: Option<&str>, now: DateTime<Local>) -> Result<()> {
        let mut kept = self.read()?;
        let own = UnitKept {
            note: note.map(String::from),
            given: Some(now.to_rfc3339()),
        };
        kept.units
            .insert(unit.to_string(), serde_json::to_value(own)?);
        self.write(&kept)
    }

    fn approval_all_add(
        &self,
        until: DateTime<Local>,
        note: Option<&str>,
        reach: &Reach,
    ) -> Result<()> {
        let mut kept = self.read()?;
        kept.all = serde_json::to_value(AllKept {
            until: Some(until.to_rfc3339()),
            note: note.map(String::from),
            other_changes: match reach {
                Reach::Units => None,
                Reach::Repository(name) => Some(name.clone()),
            },
        })?;
        self.write(&kept)
    }

    fn approval_change_request_add(
        &self,
        repository: &Repository,
        number: u64,
        seen: &ChangeRequestSeen,
        note: Option<&str>,
    ) -> Result<()> {
        let mut kept = self.read()?;
        let own = ChangeRequestKept::of(seen, note);
        kept.change_requests
            .insert(repository.key(number), serde_json::to_value(own)?);
        self.write(&kept)
    }

    fn approval_release_add(
        &self,
        number: u64,
        seen: &ChangeRequestSeen,
        note: Option<&str>,
    ) -> Result<()> {
        let mut kept = self.read()?;
        let own = serde_json::to_value(ChangeRequestKept::of(seen, note))?;
        kept.releases.insert(number.to_string(), own);
        self.write(&kept)
    }

    fn approval_change_request_revoke(&self, repository: &Repository, number: u64) -> Result<()> {
        let mut kept = self.read()?;
        match repository {
            Repository::Own => {
                kept.releases.remove(&number.to_string());
            }
            Repository::Other(_) => {}
        }
        kept.change_requests.remove(&repository.key(number));
        self.write(&kept)
    }

    fn approval_unit_revoke(&self, unit: u64) -> Result<()> {
        let mut kept = self.read()?;
        kept.units.remove(&unit.to_string());
        self.write(&kept)
    }

    fn approval_revoke_all(&self) -> Result<()> {
        self.write(&Kept::default())
    }

    fn approval_find(&self, unit: u64, now: DateTime<Local>) -> Result<Option<Approval>> {
        let kept = self.read()?;
        if let Some(own) = kept.units.get(&unit.to_string()) {
            let own: UnitKept = loose::object_read(own.clone()).unwrap_or_default();
            return Ok(Some(Approval {
                covers: Covers::Unit,
                until: None,
                given: own.given.as_deref().and_then(time_of),
                note: own.note,
            }));
        }
        Ok(kept.all_in_force(now).map(|(all, until)| Approval {
            covers: Covers::All,
            until: Some(until),
            given: None,
            note: all.note,
        }))
    }

    fn approval_release_find(&self, seen: &ChangeRequestSeen) -> Result<Option<Approval>> {
        let found = ChangeRequestKept::find(&self.read()?.releases, seen);
        Ok(found.map(|own| Approval {
            covers: Covers::Release,
            until: None,
            given: None,
            note: own.note,
        }))
    }

    /// The approval of a release also answers for what else holds its merge.
    fn approval_change_request_find(
        &self,
        seen: &ChangeRequestSeen,
        now: DateTime<Local>,
    ) -> Result<Option<Approval>> {
        if let Some(release) = self.approval_release_find(seen)? {
            return Ok(Some(release));
        }
        let kept = self.read()?;
        if let Some(own) = ChangeRequestKept::find(&kept.change_requests, seen) {
            return Ok(Some(Approval {
                covers: Covers::ChangeRequest,
                until: None,
                given: None,
                note: own.note,
            }));
        }
        let all = kept.all_in_force(now).filter(|(all, _)| {
            all.other_changes
                .as_ref()
                .is_some_and(|name| name.eq_ignore_ascii_case(&seen.repository))
        });
        Ok(all.map(|(all, until)| Approval {
            covers: Covers::All,
            until: Some(until),
            given: None,
            note: all.note,
        }))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use chrono::TimeZone;

    pub fn at(day: u32, hour: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 3, day, hour, 0, 0)
            .earliest()
            .unwrap()
    }

    pub fn store(dir: &Path) -> FileApprovals {
        FileApprovals {
            path: dir.join("approvals.json"),
        }
    }

    #[test]
    fn a_unit_approval_covers_that_unit_with_its_note_until_revoked() {
        let tmp = tempfile::tempdir().unwrap();
        let s = store(tmp.path());
        s.approval_unit_add(142, Some("142 is good"), at(1, 8))
            .unwrap();
        assert_eq!(
            s.approval_find(142, at(1, 9)).unwrap(),
            Some(Approval {
                covers: Covers::Unit,
                until: None,
                given: Some(at(1, 8)),
                note: Some("142 is good".into())
            })
        );
        assert_eq!(s.approval_find(143, at(1, 9)).unwrap(), None);
        s.approval_unit_revoke(142).unwrap();
        assert_eq!(s.approval_find(142, at(1, 9)).unwrap(), None);
    }

    #[test]
    fn an_all_approval_holds_until_its_time_and_a_unit_approval_wins_over_it() {
        let tmp = tempfile::tempdir().unwrap();
        let s = store(tmp.path());
        s.approval_all_add(at(2, 6), None, &Reach::Units).unwrap();
        let found = s.approval_find(7, at(1, 23)).unwrap().unwrap();
        assert_eq!((found.covers, found.until), (Covers::All, Some(at(2, 6))));
        assert_eq!(s.approval_find(7, at(2, 6)).unwrap(), None);
        s.approval_unit_add(7, Some("mine"), at(1, 8)).unwrap();
        let found = s.approval_find(7, at(1, 23)).unwrap().unwrap();
        assert_eq!(found.covers, Covers::Unit);
    }

    #[test]
    fn a_unit_approval_covers_one_merge_and_an_all_approval_covers_every_merge_until_its_time() {
        let tmp = tempfile::tempdir().unwrap();
        let s = store(tmp.path());
        s.approval_unit_add(7, None, at(1, 8)).unwrap();
        s.approval_all_add(at(2, 6), None, &Reach::Units).unwrap();
        let own = s.approval_find(7, at(1, 9)).unwrap().unwrap();
        assert_eq!(own.covers, Covers::Unit);
        s.approval_use(7, &own).unwrap();
        let all = s.approval_find(7, at(1, 9)).unwrap().unwrap();
        assert_eq!(all.covers, Covers::All);
        s.approval_use(7, &all).unwrap();
        s.approval_use(8, &all).unwrap();
        assert!(s.approval_find(7, at(1, 23)).unwrap().is_some());
        assert!(s.approval_find(8, at(1, 23)).unwrap().is_some());
        assert_eq!(s.approval_find(7, at(2, 6)).unwrap(), None);
    }

    #[test]
    fn after_a_refusal_only_a_later_approval_that_names_the_unit_is_in_force() {
        let refused = u64::try_from(at(1, 9).timestamp()).unwrap();
        for (given, log, in_force) in [
            (Some(at(1, 8)), true, false),
            (Some(at(1, 9)), true, false),
            (Some(at(1, 10)), true, true),
            (None, true, false),
            (None, false, true),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let s = store(tmp.path());
            let runs = tmp.path().join("runs.jsonl");
            let unit = if log { "7" } else { "8" };
            let line = json!({"unit": unit, "base_refused": "abc", "at": refused});
            std::fs::write(&runs, format!("{line}\n")).unwrap();
            let log = RunLog::at(runs);
            s.approval_all_add(at(2, 6), None, &Reach::Units).unwrap();
            let found = |s: &FileApprovals| {
                approval_in_force(s, &log, 7, at(1, 11))
                    .unwrap()
                    .map(|a| a.covers)
            };
            let all = (unit == "8").then_some(Covers::All);
            assert_eq!(found(&s), all, "one of every unit");
            let own = json!({"units": {"7": {"given": given.map(|t| t.to_rfc3339())}}});
            std::fs::write(&s.path, own.to_string()).unwrap();
            assert_eq!(found(&s), in_force.then_some(Covers::Unit), "{given:?}");
        }
    }

    #[test]
    fn revoking_all_clears_unit_and_all_approvals() {
        let tmp = tempfile::tempdir().unwrap();
        let s = store(tmp.path());
        s.approval_unit_add(7, None, at(1, 8)).unwrap();
        s.approval_all_add(at(2, 6), None, &Reach::Units).unwrap();
        s.approval_revoke_all().unwrap();
        assert_eq!(s.approval_find(7, at(1, 9)).unwrap(), None);
        assert_eq!(s.approval_find(8, at(1, 9)).unwrap(), None);
    }

    #[test]
    fn a_file_that_is_not_json_is_an_error_and_not_an_approval() {
        let tmp = tempfile::tempdir().unwrap();
        let s = store(tmp.path());
        for text in ["{", "[]"] {
            std::fs::write(&s.path, text).unwrap();
            assert!(s.approval_find(7, at(1, 9)).is_err(), "{text}");
            let all = s.approval_all_add(at(2, 6), None, &Reach::Units);
            assert!(all.is_err(), "{text}");
        }
    }

    fn seen() -> ChangeRequestSeen {
        ChangeRequestSeen {
            number: 9,
            url: "https://forge/o/r/pull/9".into(),
            commit: "abc".into(),
            base: "main".into(),
            repository: "o/r".into(),
            files: 1,
            head: crate::forge::HeadAndLabels {
                branch: "b".into(),
                own: true,
                labels: Vec::new(),
            },
        }
    }

    #[test]
    fn an_approval_that_lacks_what_it_is_held_to_covers_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let s = store(tmp.path());
        let until = at(2, 6).to_rfc3339();
        for (kept, unit, change_request) in [
            (
                json!({"units": {"7": {"note": "an older ns"}}}),
                true,
                false,
            ),
            (json!({"units": {"8": {}}, "all": {}}), false, false),
            (json!({"units": null, "all": {"until": until}}), true, false),
            (
                json!({"all": {"until": 5, "other_changes": "o/r"}}),
                false,
                false,
            ),
            (
                json!({"all": {"until": until, "other_changes": "o/r"}}),
                true,
                true,
            ),
            (
                json!({"all": {"until": until, "other_changes": 5}}),
                true,
                false,
            ),
            (json!({"all": [until], "units": []}), false, false),
            (
                json!({"change_requests": {"9": {}, "8": null}}),
                false,
                false,
            ),
            (
                json!({"change_requests": {"9": {"url": seen().url, "commit": "abc"}}}),
                false,
                false,
            ),
            (
                json!({"change_requests": {"9": {"url": seen().url, "commit": "abc", "base": "main"}, "8": 1}}),
                false,
                true,
            ),
        ] {
            std::fs::write(&s.path, kept.to_string()).unwrap();
            let found = s.approval_find(7, at(1, 9)).unwrap();
            assert_eq!(found.is_some(), unit, "{kept}");
            let found = s.approval_change_request_find(&seen(), at(1, 9)).unwrap();
            assert_eq!(found.is_some(), change_request, "{kept}");
        }
    }

    #[test]
    fn an_approval_of_a_release_is_apart_from_that_of_a_change_request_and_answers_for_both() {
        let tmp = tempfile::tempdir().unwrap();
        let s = store(tmp.path());
        let covers = |found: Result<Option<Approval>>| found.unwrap().map(|own| own.covers);
        let both = || {
            (
                covers(s.approval_release_find(&seen())),
                covers(s.approval_change_request_find(&seen(), at(1, 9))),
            )
        };
        s.approval_change_request_add(&Repository::Own, 9, &seen(), None)
            .unwrap();
        assert_eq!(both(), (None, Some(Covers::ChangeRequest)));
        s.approval_release_add(9, &seen(), None).unwrap();
        assert_eq!(both(), (Some(Covers::Release), Some(Covers::Release)));
        s.approval_change_request_revoke(&Repository::Other("h/o/r".into()), 9)
            .unwrap();
        assert_eq!(both(), (Some(Covers::Release), Some(Covers::Release)));
        s.approval_change_request_revoke(&Repository::Own, 9)
            .unwrap();
        assert_eq!(both(), (None, None));
        s.approval_release_add(9, &seen(), None).unwrap();
        s.approval_revoke_all().unwrap();
        assert_eq!(both(), (None, None));
    }

    #[test]
    fn what_a_later_ns_keeps_stays_when_this_one_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let s = store(tmp.path());
        let later = json!({"new": 1, "units": {"7": {"note": null, "new": [2]}, "8": {}}});
        std::fs::write(&s.path, later.to_string()).unwrap();
        s.approval_unit_revoke(8).unwrap();
        let text = std::fs::read_to_string(&s.path).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({"new": 1, "units": {"7": {"note": null, "new": [2]}}})
        );
    }
}
