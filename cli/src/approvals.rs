//! What a person said ahead of time about merging change requests that wait for a person: the
//! supervisor hook allows a merge an approval covers. Approvals are kept in the repository's `ns`
//! state directory, so they are never committed and never reach another machine.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use serde_json::{json, Value};

use crate::forge::ChangeRequestSeen;
use crate::runlog::RunLog;
use crate::vcs::Vcs;

/// What an approval covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Covers {
    /// One unit's change request, until it merges.
    Unit,
    /// Every unit's change request, until a time.
    All,
    /// One change request `ns` did not make, at one commit.
    ChangeRequest,
}

impl Covers {
    pub fn name(self) -> &'static str {
        match self {
            Covers::Unit => "unit",
            Covers::All => "all",
            Covers::ChangeRequest => "change_request",
        }
    }
}

/// One approval as the hook and `ns unit list` read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub covers: Covers,
    /// When an approval of all ends. `None` for that of one, which ends when its change request
    /// merges.
    pub until: Option<DateTime<Local>>,
    /// When the person gave it. `None` when the approval does not say.
    pub given: Option<DateTime<Local>>,
    /// The person's words, when they gave any.
    pub note: Option<String>,
}

impl Approval {
    /// The approval as `ns unit list` and `ns unit show` print it.
    pub fn json(&self) -> Value {
        json!({
            "covers": self.covers.name(),
            "until": self.until.map(|t| t.to_rfc3339()),
            "note": self.note,
        })
    }
}

/// The approval that lets `unit`'s change request merge at `now`. Once a recorded base of the unit
/// was refused, as `log` says, only one that names the unit and was given later does: whoever gave
/// an earlier one, or one of every unit, did not know of the refusal.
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
        Covers::Unit | Covers::All | Covers::ChangeRequest => None,
    })
}

/// What an approval until a time covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    Units,
    /// Also the change requests `ns` did not make, in the repository of this name.
    Repository(String),
}

/// Where approvals are kept.
pub trait Approvals {
    /// Approves the merge of `unit`'s change request, at `now`, replacing an approval it had.
    fn approval_unit_add(&self, unit: u64, note: Option<&str>, now: DateTime<Local>) -> Result<()>;

    /// Approves the merge of every change request in `reach` until `until`, replacing the one before.
    fn approval_all_add(
        &self,
        until: DateTime<Local>,
        note: Option<&str>,
        reach: &Reach,
    ) -> Result<()>;

    /// Approves the merge of change request `number`, which `ns` did not make, as it is in `seen`:
    /// at that commit and into that base branch.
    fn approval_change_request_add(
        &self,
        number: u64,
        seen: &ChangeRequestSeen,
        note: Option<&str>,
    ) -> Result<()>;

    /// Removes `unit`'s approval, if it has one.
    fn approval_unit_revoke(&self, unit: u64) -> Result<()>;

    /// Removes the approval of change request `number`, if it has one.
    fn approval_change_request_revoke(&self, number: u64) -> Result<()>;

    /// Removes every approval, whatever it covers.
    fn approval_revoke_all(&self) -> Result<()>;

    /// The approval that covers `unit` at `now`: its own, else the all-units one while it holds.
    fn approval_find(&self, unit: u64, now: DateTime<Local>) -> Result<Option<Approval>>;

    /// The approval that covers `seen`, which `ns` did not make, at `now`: its own, else that of the
    /// whole repository while it holds.
    fn approval_change_request_find(
        &self,
        seen: &ChangeRequestSeen,
        now: DateTime<Local>,
    ) -> Result<Option<Approval>>;

    /// Uses `approval`, which covered a merge of `unit`'s change request: a unit's own is used up,
    /// and an all-units one stays until its time.
    fn approval_use(&self, unit: u64, approval: &Approval) -> Result<()> {
        match approval.covers {
            Covers::Unit => self.approval_unit_revoke(unit),
            Covers::All | Covers::ChangeRequest => Ok(()),
        }
    }
}

/// No approvals: for a session outside a repository, which has none to read.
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
        _: u64,
        _: &ChangeRequestSeen,
        _: Option<&str>,
    ) -> Result<()> {
        anyhow::bail!("there is no repository to keep an approval in")
    }
    fn approval_change_request_revoke(&self, _: u64) -> Result<()> {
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

/// Approvals kept in one JSON file.
pub struct FileApprovals {
    path: PathBuf,
}

impl FileApprovals {
    pub fn open(vcs: &dyn Vcs, root: &Path) -> Result<FileApprovals> {
        Ok(FileApprovals {
            path: vcs.state_dir_find(root)?.join("approvals.json"),
        })
    }

    fn read(&self) -> Result<Value> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => serde_json::from_str(&text)
                .with_context(|| format!("{} is not valid JSON", self.path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", self.path.display())),
        }
    }

    /// Writes beside the file and renames, so a hook reading at the same moment never sees half.
    fn write(&self, value: &Value) -> Result<()> {
        let dir = self.path.parent().context("approvals have no directory")?;
        std::fs::create_dir_all(dir)?;
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, value.to_string())
            .with_context(|| format!("cannot write {}", tmp.display()))?;
        std::fs::rename(&tmp, &self.path)
            .with_context(|| format!("cannot write {}", self.path.display()))
    }
}

fn time_of(time: &Value) -> Option<DateTime<Local>> {
    let time = DateTime::parse_from_rfc3339(time.as_str()?).ok()?;
    Some(time.with_timezone(&Local))
}

fn note_of(note: &Value) -> Option<String> {
    note.as_str().map(String::from)
}

impl Approvals for FileApprovals {
    fn approval_unit_add(&self, unit: u64, note: Option<&str>, now: DateTime<Local>) -> Result<()> {
        let mut all = self.read()?;
        all["units"][unit.to_string()] = json!({ "note": note, "given": now.to_rfc3339() });
        self.write(&all)
    }

    fn approval_all_add(
        &self,
        until: DateTime<Local>,
        note: Option<&str>,
        reach: &Reach,
    ) -> Result<()> {
        let mut all = self.read()?;
        all["all"] = json!({ "until": until.to_rfc3339(), "note": note });
        match reach {
            Reach::Units => {}
            Reach::Repository(name) => all["all"]["other_changes"] = json!(name),
        }
        self.write(&all)
    }

    fn approval_change_request_add(
        &self,
        number: u64,
        seen: &ChangeRequestSeen,
        note: Option<&str>,
    ) -> Result<()> {
        let mut all = self.read()?;
        all["change_requests"][number.to_string()] = json!({
            "url": seen.url, "commit": seen.commit, "base": seen.base, "note": note,
        });
        self.write(&all)
    }

    fn approval_change_request_revoke(&self, number: u64) -> Result<()> {
        let mut all = self.read()?;
        if let Some(own) = all["change_requests"].as_object_mut() {
            own.remove(&number.to_string());
        }
        self.write(&all)
    }

    fn approval_unit_revoke(&self, unit: u64) -> Result<()> {
        let mut all = self.read()?;
        if let Some(units) = all["units"].as_object_mut() {
            units.remove(&unit.to_string());
        }
        self.write(&all)
    }

    fn approval_revoke_all(&self) -> Result<()> {
        self.write(&json!({}))
    }

    fn approval_find(&self, unit: u64, now: DateTime<Local>) -> Result<Option<Approval>> {
        let all = self.read()?;
        if let Some(own) = all["units"].get(unit.to_string()) {
            return Ok(Some(Approval {
                covers: Covers::Unit,
                until: None,
                given: time_of(&own["given"]),
                note: note_of(&own["note"]),
            }));
        }
        let Some(until) = time_of(&all["all"]["until"]).filter(|until| *until > now) else {
            return Ok(None);
        };
        Ok(Some(Approval {
            covers: Covers::All,
            until: Some(until),
            given: None,
            note: note_of(&all["all"]["note"]),
        }))
    }

    fn approval_change_request_find(
        &self,
        seen: &ChangeRequestSeen,
        now: DateTime<Local>,
    ) -> Result<Option<Approval>> {
        let all = self.read()?;
        let mut own = all["change_requests"]
            .as_object()
            .into_iter()
            .flat_map(|o| o.values());
        let own = own.find(|own| {
            own["url"] == seen.url && own["commit"] == seen.commit && own["base"] == seen.base
        });
        if let Some(own) = own {
            return Ok(Some(Approval {
                covers: Covers::ChangeRequest,
                until: None,
                given: None,
                note: note_of(&own["note"]),
            }));
        }
        let here = all["all"]["other_changes"]
            .as_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(&seen.repository));
        let until = time_of(&all["all"]["until"]).filter(|until| here && *until > now);
        Ok(until.map(|until| Approval {
            covers: Covers::All,
            until: Some(until),
            given: None,
            note: note_of(&all["all"]["note"]),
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
        // Used up, so unit 7 is left with the all-units approval, which two merges leave alone.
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
            // Another unit's refusal says nothing of this one.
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
            s.write(&own).unwrap();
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
        std::fs::write(&s.path, "{").unwrap();
        assert!(s.approval_find(7, at(1, 9)).is_err());
    }
}
