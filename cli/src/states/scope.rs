//! What each proof covered, kept so that the next one knows what it may carry forward.

use std::path::Path;

use anyhow::Result;

use super::proof::KIND;
use crate::artifact;
use crate::vcs::Before;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Scope {
    Full,
    Narrowed,
}

impl Scope {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Scope::Full => "full",
            Scope::Narrowed => "narrowed",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Record {
    pub judged: Before,
    pub scope: Scope,
}

fn file(round: usize) -> String {
    format!("{KIND}-{round}.json")
}

pub(crate) fn keep(dir: &Path, id: &str, round: usize, record: &Record) -> Result<()> {
    let text = serde_json::json!({
        "commit": record.judged.head,
        "base": record.judged.base,
        "scope": record.scope.name(),
    });
    artifact::write(dir, id, &file(round), &text.to_string())?;
    Ok(())
}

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
