//! Define: turns one vague unit into a spec in a session with the user, records it on the unit, and
//! plans it. The user decides what the spec says; `ns` is the only one that changes the unit.

use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};

use crate::forge::{self, Forge, Unit};
use crate::harness::Harness;
use crate::plan::Planned;
use crate::record::{self, Record, Records};
use crate::vcs::Vcs;
use crate::{auto, brief, plan, record_approval, skill, status};

/// The statuses a new spec takes a unit on from. A bug nobody has reproduced is among them, for the
/// session asked the person first whether to go on without a diagnosis.
const MOVES_ON: [&str; 4] = [
    auto::NEEDS_TRIAGE,
    status::NEEDS_REPRO,
    status::NEEDS_DEFINE,
    auto::READY,
];

/// Defines unit `number` of the repository at `root` and plans it, and returns the plan. A
/// session that writes no spec leaves the unit as it was. When only the plan fails, the unit keeps
/// its spec and `ns unit plan` can be run on it.
///
/// `approved` shows the spec it is given to the person and asks whether they approve it: the session
/// asked them too, and only its word says that they did. Without their yes the unit waits with its
/// spec, and there is no plan.
pub fn run(
    forge: &dyn Forge,
    harness: &dyn Harness,
    vcs: &dyn Vcs,
    root: &Path,
    number: u64,
    plan_timeout: Duration,
    approved: &mut dyn FnMut(&str) -> Result<bool>,
) -> Result<Option<Planned>> {
    let unit = forge.unit_get(root, number)?;
    plan::unit_check(&unit)?;
    let comments = forge.unit_comments_list(root, number)?;
    let records = Records::of(&comments);
    let described = forge::described(&unit.body, &unit.url, &comments);
    let file = vcs
        .state_dir_find(root)?
        .join("define")
        .join(format!("{number}.md"));
    std::fs::create_dir_all(file.parent().context("the spec has no directory")?)?;
    // A spec left by an earlier session is not this one's.
    let _ = std::fs::remove_file(&file);
    let ended = harness.session_interact(root, &prompt(&unit, &described, &file)?)?;
    let mut spec = std::fs::read_to_string(&file).unwrap_or_default();
    if spec.trim().is_empty() {
        let how = if ended { "ended" } else { "ended badly" };
        bail!("the session {how} without writing a spec, so unit {number} is unchanged");
    }
    let (unit, comments) = plan::unit_reread(forge, root, &unit, &records)
        .with_context(|| format!("the spec is in {}", file.display()))?;
    // The new spec takes the place of the one with the diagnosis, which the build and the
    // retrospective still need.
    let diagnosis = records.spec.as_deref().and_then(brief::diagnosis);
    if let Some(diagnosis) = diagnosis.filter(|_| brief::diagnosis(&spec).is_none()) {
        spec = brief::spec_diagnosed(&spec, &diagnosis);
    }
    record::record_set(
        forge,
        root,
        number,
        &comments,
        Record::Spec,
        skill::SPEC,
        &spec,
    )?;
    // Until it is planned, so a plan that fails leaves no ready unit behind.
    if plan::status_kept(&unit, &MOVES_ON).is_none() {
        status::unit_status_set(forge, root, number, status::NEEDS_DEFINE)?;
    }
    let _ = std::fs::remove_file(&file);
    if !approved(spec.trim())? {
        return Ok(None);
    }
    record_approval::spec_approve(forge, root, number, spec.trim())?;
    let comments = forge.unit_comments_list(root, number)?;
    plan::unit_plan(forge, harness, vcs, root, &unit, &comments, plan_timeout)
        .map(Some)
        .with_context(|| {
            format!("the spec of unit {number} is on the unit and approved, and the plan failed; `ns unit plan {number}` tries it again")
        })
}

fn prompt(unit: &Unit, described: &str, file: &Path) -> Result<String> {
    Ok(format!(
        "{}\n\n{}\n\n# The unit\n\n## {}\n\n{}\n\nShow the whole spec to the person in this conversation, and ask them to approve it or say what \
to change. Only once they approve, write it to the file below, then stop. `ns` records it on the \
unit afterwards; never edit the issue yourself.\n\nWrite the spec to: {}\n",
        skill::load(skill::GRILLING)?,
        skill::load_for_unit(skill::SPEC)?,
        unit.title,
        described,
        file.display()
    ))
}
