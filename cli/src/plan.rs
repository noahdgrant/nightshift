//! Plan: works out how one unit is built and records it as the unit's plan. The harness reads and
//! answers; `ns` is the only one that changes the unit.

use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};

use crate::brief::Plan;
use crate::forge::{Forge, Unit};
use crate::harness::{Harness, Task};
use crate::record::{self, Record, Records};
use crate::{auto, brief, skill, status};

/// The statuses planning takes a unit on from. Any other is a person's decision, or waits for
/// something a plan does not settle, so the unit keeps it.
const MOVES_ON: [&str; 3] = [auto::NEEDS_TRIAGE, status::NEEDS_DEFINE, auto::READY];

/// A unit's new plan and what became of its status.
#[derive(Debug)]
pub struct Planned {
    pub plan: Plan,
    /// The status the unit had and keeps, when planning did not take it on.
    pub kept: Option<String>,
}

/// Plans unit `number` of the repository at `root`: asks the harness for the plan, records it on the
/// unit and sends the unit on, unless its status is one it keeps. One with a plan already is planned again, from that plan.
pub fn run(
    forge: &dyn Forge,
    harness: &dyn Harness,
    root: &Path,
    number: u64,
    timeout: Duration,
) -> Result<Planned> {
    let unit = forge.unit_get(root, number)?;
    unit_check(&unit)?;
    let records = record::records_get(forge, root, number)?;
    unit_plan(forge, harness, root, &unit, &records, timeout)
}

/// Fails when `unit` is not one whose spec or plan `ns` may change now.
pub fn unit_check(unit: &Unit) -> Result<()> {
    let number = unit.number;
    if !unit.from_team {
        bail!("the author of unit {number} is not on the team");
    }
    let has = |status: &str| unit.labels.iter().any(|l| l == status);
    if has(status::IN_PROGRESS) {
        bail!("unit {number} is in progress, and its sessions work from the plan it has");
    }
    if has(status::SPLIT) {
        bail!("unit {number} is a parent, and its child units carry the work");
    }
    Ok(())
}

/// Reads unit `number` again after a session, which can take long enough for the unit to have been
/// started or split meanwhile. Fails when it was, before anything is written.
pub fn unit_reread(forge: &dyn Forge, root: &Path, number: u64) -> Result<Unit> {
    let unit = forge.unit_get(root, number)?;
    unit_check(&unit)
        .context("the unit changed during the session, so nothing was written to it")?;
    Ok(unit)
}

/// The status of `unit` that is none of `moves_on`, if it has one.
pub fn status_kept(unit: &Unit, moves_on: &[&str]) -> Option<String> {
    unit.labels
        .iter()
        .find(|l| l.starts_with(auto::STATE_PREFIX) && !moves_on.contains(&l.as_str()))
        .cloned()
}

/// Like [`run`], for a `unit` that passed [`unit_check`] and its `records`, just read or written.
pub fn unit_plan(
    forge: &dyn Forge,
    harness: &dyn Harness,
    root: &Path,
    unit: &Unit,
    records: &Records,
    timeout: Duration,
) -> Result<Planned> {
    let number = unit.number;
    let reply = harness.task_run(&Task {
        dir: root.to_path_buf(),
        prompt: format!(
            "{}\n\n# The unit\n\n## {}\n\n{}\n",
            skill::load_for_unit(skill::PLAN)?,
            unit.title,
            records.after(&unit.body)
        ),
        write: false,
        model: None,
        effort: None,
        timeout,
        resume: None,
        needs: crate::harness::Needs::Anything,
        keeps_workspace: false,
        env: Default::default(),
        events: None,
    })?;
    if !reply.success {
        bail!("the harness did not finish planning unit {number}");
    }
    let plan = brief::plan_parse(&reply.text)?;
    let (text, next) = match &plan {
        Plan::Slices(text) => (text, auto::READY),
        // Nothing files a child until a person has approved the cut.
        Plan::ChildUnits(text) => (text, status::WAITING_FOR_HUMAN),
    };
    let kept = status_kept(&unit_reread(forge, root, number)?, &MOVES_ON);
    record::record_set(forge, root, number, Record::Plan, skill::PLAN, text)?;
    if kept.is_none() {
        status::unit_status_set(forge, root, number, next)?;
    }
    Ok(Planned { plan, kept })
}
