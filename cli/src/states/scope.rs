//! How much of the unit each proof covered, kept beside its evidence, so the next one knows what it may
//! carry forward.

use std::path::Path;

use anyhow::Result;

use super::proof::KIND;
use crate::artifact;
use crate::vcs::Before;

/// How much of the unit a proof covered.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Scope {
    /// Every requirement, on the commit it judged.
    Full,
    /// Some requirements; the others may be carried forward from an earlier proof.
    Narrowed,
}

impl Scope {
    /// The word the run log and the kept file use.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Scope::Full => "full",
            Scope::Narrowed => "narrowed",
        }
    }
}

/// What `ns` keeps of a proof beside its evidence.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Record {
    /// The commit it judged and the base that commit was on.
    pub judged: Before,
    pub scope: Scope,
}

fn file(round: usize) -> String {
    format!("{KIND}-{round}.json")
}

/// Keeps `record` for the proof kept as `proof-<round>.md`.
pub(crate) fn keep(dir: &Path, id: &str, round: usize, record: &Record) -> Result<()> {
    let text = serde_json::json!({
        "commit": record.judged.head,
        "base": record.judged.base,
        "scope": record.scope.name(),
    });
    artifact::write(dir, id, &file(round), &text.to_string())?;
    Ok(())
}

/// What was kept of the proof `round`; `None` when nothing was, or it cannot be read.
pub(crate) fn read(dir: &Path, id: &str, round: usize) -> Option<Record> {
    let value: serde_json::Value =
        serde_json::from_str(&artifact::read(dir, id, &file(round)).ok()?).ok()?;
    let text = |key: &str| value[key].as_str().map(String::from);
    Some(Record {
        judged: Before {
            base: text("base")?,
            head: text("commit")?,
        },
        scope: match value["scope"].as_str()? {
            "full" => Scope::Full,
            "narrowed" => Scope::Narrowed,
            _ => return None,
        },
    })
}
