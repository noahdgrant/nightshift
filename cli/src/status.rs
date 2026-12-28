use std::path::Path;

use anyhow::Result;

use crate::auto::STATE_PREFIX;
use crate::forge::Forge;

pub const NEEDS_REPRO: &str = "status:needs-repro";
pub const NEEDS_DEFINE: &str = "status:needs-define";
/// No night looks at the unit again by itself: `ns unit triage` does, once it has its answer.
pub const NEEDS_INFO: &str = "status:needs-info";
pub const WONTFIX: &str = "status:wontfix";
pub const IN_PROGRESS: &str = "status:in-progress";
pub const STUCK: &str = "status:stuck";
pub const WAIT: &str = "status:wait";
pub const WAITING_FOR_HUMAN: &str = "status:waiting-for-human";
pub const SPLIT: &str = "status:split";
/// The name [`WAITING_FOR_HUMAN`] had before it was told apart from [`STUCK`]. `ns` never sets it.
pub const LEGACY_READY_FOR_HUMAN: &str = "status:ready-for-human";

pub fn all() -> [(&'static str, &'static str); 11] {
    [
        (crate::auto::NEEDS_TRIAGE, "Nobody has looked at this yet"),
        (NEEDS_DEFINE, "Too vague to build; waits for a spec"),
        (NEEDS_REPRO, "A bug nobody has reproduced yet"),
        (
            NEEDS_INFO,
            "Waits for an answer in a comment, then for `ns unit triage`",
        ),
        (crate::auto::READY, "Ready for the agent to build"),
        (WAIT, "Ready, but held back for now; ns leaves it alone"),
        (IN_PROGRESS, "ns is working on this"),
        (
            STUCK,
            "A state failed every attempt or could not be proven; a person looks first",
        ),
        (
            WAITING_FOR_HUMAN,
            "Waiting for a person: a merge, hardware, credentials or a decision",
        ),
        (SPLIT, "Split into child units; close it when they are done"),
        (WONTFIX, "Will not be done"),
    ]
}

pub fn unit_status_set(forge: &dyn Forge, repo: &Path, unit: u64, status: &str) -> Result<()> {
    let labels = forge.unit_get(repo, unit)?.labels;
    let add: Vec<String> = if labels.iter().any(|l| l == status) {
        Vec::new()
    } else {
        vec![status.to_string()]
    };
    let remove: Vec<String> = labels
        .into_iter()
        .filter(|l| l.starts_with(STATE_PREFIX) && l != status)
        .collect();
    if add.is_empty() && remove.is_empty() {
        return Ok(());
    }
    forge.unit_labels_set(repo, unit, &add, &remove)
}

fn unit_status_move(
    forge: &dyn Forge,
    repo: &Path,
    unit: u64,
    from: &str,
    to: &str,
    why: &str,
) -> Result<bool> {
    let labels = forge.unit_get(repo, unit)?.labels;
    if labels.iter().any(|l| l == to) {
        return Ok(false);
    }
    if !labels.iter().any(|l| l == from) {
        let now = labels
            .iter()
            .find(|l| l.starts_with(STATE_PREFIX))
            .map_or("no status", String::as_str);
        anyhow::bail!("unit {unit} has {now}, not {from}, so it is {why}; nothing was changed");
    }
    unit_status_set(forge, repo, unit, to)?;
    Ok(true)
}

pub fn unit_hold(forge: &dyn Forge, repo: &Path, unit: u64) -> Result<bool> {
    let why = "not ready, and only a ready unit can be held";
    unit_status_move(forge, repo, unit, crate::auto::READY, WAIT, why)
}

pub fn unit_release(forge: &dyn Forge, repo: &Path, unit: u64) -> Result<bool> {
    let why = "not on hold, and only a held unit can be released";
    unit_status_move(forge, repo, unit, WAIT, crate::auto::READY, why)
}

pub fn unit_status_clear(forge: &dyn Forge, repo: &Path, unit: u64) -> Result<()> {
    let labels = forge.unit_get(repo, unit)?.labels;
    let remove: Vec<String> = labels
        .into_iter()
        .filter(|l| l.starts_with(STATE_PREFIX))
        .collect();
    if remove.is_empty() {
        return Ok(());
    }
    forge.unit_labels_set(repo, unit, &[], &remove)
}
