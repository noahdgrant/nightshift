//! What a person said ahead of time about merging change requests that wait for a person: the
//! supervisor hook allows a merge an approval covers. Approvals are kept in the repository's `ns`
//! state directory, so they are never committed and never reach another machine.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use serde_json::{json, Value};

use crate::vcs::Vcs;

/// What an approval covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Covers {
    /// One unit's change request, until it merges.
    Unit,
    /// Every unit's change request, until a time.
    All,
}

impl Covers {
    pub fn name(self) -> &'static str {
        match self {
            Covers::Unit => "unit",
            Covers::All => "all",
        }
    }
}

/// One approval as the hook and `ns unit list` read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub covers: Covers,
    /// When an all-units approval ends. `None` for a unit's, which ends when its change request
    /// merges.
    pub until: Option<DateTime<Local>>,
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

/// Where approvals are kept.
pub trait Approvals {
    /// Approves the merge of `unit`'s change request, replacing an approval it had.
    fn approval_unit_add(&self, unit: u64, note: Option<&str>) -> Result<()>;

    /// Approves the merge of every unit's change request until `until`, replacing the one before.
    fn approval_all_add(&self, until: DateTime<Local>, note: Option<&str>) -> Result<()>;

    /// Removes `unit`'s approval, if it has one.
    fn approval_unit_revoke(&self, unit: u64) -> Result<()>;

    /// Removes every approval: each unit's and the all-units one.
    fn approval_revoke_all(&self) -> Result<()>;

    /// The approval that covers `unit` at `now`: its own, else the all-units one while it holds.
    fn approval_find(&self, unit: u64, now: DateTime<Local>) -> Result<Option<Approval>>;

    /// Uses `approval`, which covered a merge of `unit`'s change request: a unit's own is used up,
    /// and an all-units one stays until its time.
    fn approval_use(&self, unit: u64, approval: &Approval) -> Result<()> {
        match approval.covers {
            Covers::Unit => self.approval_unit_revoke(unit),
            Covers::All => Ok(()),
        }
    }
}

/// No approvals: for a session outside a repository, which has none to read.
pub struct NoApprovals;

impl Approvals for NoApprovals {
    fn approval_unit_add(&self, _: u64, _: Option<&str>) -> Result<()> {
        anyhow::bail!("there is no repository to keep an approval in")
    }
    fn approval_all_add(&self, _: DateTime<Local>, _: Option<&str>) -> Result<()> {
        anyhow::bail!("there is no repository to keep an approval in")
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

fn note_of(note: &Value) -> Option<String> {
    note.as_str().map(String::from)
}

impl Approvals for FileApprovals {
    fn approval_unit_add(&self, unit: u64, note: Option<&str>) -> Result<()> {
        let mut all = self.read()?;
        all["units"][unit.to_string()] = json!({ "note": note });
        self.write(&all)
    }

    fn approval_all_add(&self, until: DateTime<Local>, note: Option<&str>) -> Result<()> {
        let mut all = self.read()?;
        all["all"] = json!({ "until": until.to_rfc3339(), "note": note });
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
                note: note_of(&own["note"]),
            }));
        }
        let Some(until) = all["all"]["until"]
            .as_str()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&Local))
            .filter(|until| *until > now)
        else {
            return Ok(None);
        };
        Ok(Some(Approval {
            covers: Covers::All,
            until: Some(until),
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
        s.approval_unit_add(142, Some("142 is good")).unwrap();
        assert_eq!(
            s.approval_find(142, at(1, 9)).unwrap(),
            Some(Approval {
                covers: Covers::Unit,
                until: None,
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
        s.approval_all_add(at(2, 6), None).unwrap();
        let found = s.approval_find(7, at(1, 23)).unwrap().unwrap();
        assert_eq!((found.covers, found.until), (Covers::All, Some(at(2, 6))));
        assert_eq!(s.approval_find(7, at(2, 6)).unwrap(), None);
        s.approval_unit_add(7, Some("mine")).unwrap();
        let found = s.approval_find(7, at(1, 23)).unwrap().unwrap();
        assert_eq!(found.covers, Covers::Unit);
    }

    #[test]
    fn a_unit_approval_covers_one_merge_and_an_all_approval_covers_every_merge_until_its_time() {
        let tmp = tempfile::tempdir().unwrap();
        let s = store(tmp.path());
        s.approval_unit_add(7, None).unwrap();
        s.approval_all_add(at(2, 6), None).unwrap();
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
    fn revoking_all_clears_unit_and_all_approvals() {
        let tmp = tempfile::tempdir().unwrap();
        let s = store(tmp.path());
        s.approval_unit_add(7, None).unwrap();
        s.approval_all_add(at(2, 6), None).unwrap();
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
