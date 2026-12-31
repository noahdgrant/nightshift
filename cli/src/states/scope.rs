//! What each proof covered, kept so that the next one knows what it may carry forward.

use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::proof::KIND;
use crate::vcs::Before;
use crate::{artifact, loose};

#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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

#[derive(Serialize, Deserialize)]
struct Kept {
    commit: String,
    base: String,
    scope: Scope,
}

fn file(round: usize) -> String {
    format!("{KIND}-{round}.json")
}

pub(crate) fn keep(dir: &Path, id: &str, round: usize, record: &Record) -> Result<()> {
    let kept = Kept {
        commit: record.judged.head.clone(),
        base: record.judged.base.clone(),
        scope: record.scope,
    };
    artifact::write(dir, id, &file(round), &serde_json::to_string(&kept)?)?;
    Ok(())
}

pub(crate) fn read(dir: &Path, id: &str, round: usize) -> Option<Record> {
    let kept: Kept = loose::parse(artifact::read(dir, id, &file(round)).ok()?)?;
    Some(Record {
        judged: Before {
            base: kept.base,
            head: kept.commit,
        },
        scope: kept.scope,
    })
}
