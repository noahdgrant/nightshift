//! A unit's status on the forge: the one `status:` label that says where the unit is. Only `ns`
//! changes it.

use std::path::Path;

use anyhow::Result;

use crate::auto::STATE_PREFIX;
use crate::forge::Forge;

/// The unit is a bug nobody has reproduced yet.
pub const NEEDS_REPRO: &str = "status:needs-repro";
/// The unit is too vague to build and waits for a spec.
pub const NEEDS_DEFINE: &str = "status:needs-define";
/// The unit needs an answer before anything else, and `ns unit triage` once it has one: no night looks
/// at it again by itself.
pub const NEEDS_INFO: &str = "status:needs-info";
/// The unit will not be done.
pub const WONTFIX: &str = "status:wontfix";
/// `ns unit run` has the unit.
pub const IN_PROGRESS: &str = "status:in-progress";
/// The unit ended `stuck`: a state failed every attempt, or its review could not prove it twice.
pub const STUCK: &str = "status:stuck";
/// A person holds the unit back though it is ready: `ns runner start` leaves it alone until they
/// label it `status:ready-for-agent` again. A person sets it, never `ns`.
pub const WAIT: &str = "status:wait";
/// The unit waits for a person and is not stuck: a merge, hardware, credentials or a decision.
pub const WAITING_FOR_HUMAN: &str = "status:waiting-for-human";
/// The unit is a parent: its child units carry the work, so nothing takes it.
pub const SPLIT: &str = "status:split";
/// The name `WAITING_FOR_HUMAN` had before it was told apart from `STUCK`. `ns` never sets it.
pub const LEGACY_READY_FOR_HUMAN: &str = "status:ready-for-human";

/// Every status label `ns` sets, with what it tells a reader of the forge.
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

/// Makes `status` the only status label on `unit`.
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

/// Moves `unit` from `from` to `to`, both status labels, and says whether it changed anything. A
/// unit that already has `to` is left as it is; one with any other status is an error naming it,
/// and is not changed.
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

/// Holds back a ready unit: `status:ready-for-agent` becomes [`WAIT`]. Returns whether it changed.
pub fn unit_hold(forge: &dyn Forge, repo: &Path, unit: u64) -> Result<bool> {
    let why = "not ready, and only a ready unit can be held";
    unit_status_move(forge, repo, unit, crate::auto::READY, WAIT, why)
}

/// Gives a held unit back to the runner: [`WAIT`] becomes `status:ready-for-agent`. Returns whether
/// it changed.
pub fn unit_release(forge: &dyn Forge, repo: &Path, unit: u64) -> Result<bool> {
    let why = "not on hold, and only a held unit can be released";
    unit_status_move(forge, repo, unit, WAIT, crate::auto::READY, why)
}

/// Takes the status label off `unit`, for a unit whose change request has merged.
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
