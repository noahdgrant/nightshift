use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};

use crate::brief::Plan;
use crate::forge::{self, Comment, Forge, Unit};
use crate::harness::{Harness, Task, Writes};
use crate::record::{self, Record, Records};
use crate::record_approval::{self, Begun, Waits};
use crate::states::risk::Risk;
use crate::vcs::Vcs;
use crate::{auto, brief, plan_risk, skill, status};

/// Any other is a person's decision, or waits for something a plan does not settle, so the unit
/// keeps it.
const MOVES_ON: [&str; 3] = [auto::NEEDS_TRIAGE, status::NEEDS_DEFINE, auto::READY];

#[derive(Debug)]
pub struct Planned {
    pub plan: Plan,
    /// The status the unit had and keeps, when planning did not take it on.
    pub kept: Option<String>,
    pub waits: Option<Waits>,
}

pub fn run(
    forge: &dyn Forge,
    harness: &dyn Harness,
    vcs: &dyn Vcs,
    root: &Path,
    number: u64,
    timeout: Duration,
) -> Result<Planned> {
    let unit = forge.unit_get(root, number)?;
    unit_check(&unit)?;
    let comments = forge.unit_comments_list(root, number)?;
    unit_plan(forge, harness, vcs, root, &unit, &comments, timeout)
}

pub fn unit_check(unit: &Unit) -> Result<()> {
    let number = unit.number;
    if !unit.from_team {
        bail!("the author of unit {number} is not on the team");
    }
    if unit.closed {
        bail!("unit {number} is closed");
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

/// The session can take long enough for the unit to have been started or split, or its text edited,
/// meanwhile.
pub fn unit_reread(
    forge: &dyn Forge,
    root: &Path,
    before: &Unit,
    records: &Records,
) -> Result<(Unit, Vec<Comment>)> {
    let unit = forge.unit_get(root, before.number)?;
    let comments = forge.unit_comments_list(root, before.number)?;
    let now = Records::of(&comments);
    let changed = [
        (
            "description",
            unit.title != before.title || unit.body != before.body,
        ),
        ("spec", now.spec != records.spec),
        ("plan", now.plan != records.plan),
    ];
    let changed = changed.iter().find(|(_, changed)| *changed);
    unit_check(&unit)
        .and_then(|()| match changed {
            Some((what, _)) => bail!("somebody changed its {what}, which the session worked from"),
            None => Ok(()),
        })
        .context("the unit changed during the session, so nothing was written to it")?;
    Ok((unit, comments))
}

pub fn status_kept(unit: &Unit, moves_on: &[&str]) -> Option<String> {
    unit.labels
        .iter()
        .find(|l| l.starts_with(auto::STATE_PREFIX) && !moves_on.contains(&l.as_str()))
        .cloned()
}

pub fn prompt(skill: &str, title: &str, text: &str) -> String {
    format!("{skill}\n\n# The unit\n\n## {title}\n\n{text}\n")
}

pub fn unit_plan(
    forge: &dyn Forge,
    harness: &dyn Harness,
    vcs: &dyn Vcs,
    root: &Path,
    unit: &Unit,
    comments: &[Comment],
    timeout: Duration,
) -> Result<Planned> {
    let number = unit.number;
    if let Some(waits) = record_approval::spec_waits_find(unit, comments) {
        return Err(waits.into());
    }
    let mut records = Records::of(comments);
    // Without a spec, an answer may stand in the comments alone.
    let said = match records.spec {
        Some(_) => String::new(),
        None => forge::team_thread(&unit.url, comments),
    };
    let reply = harness.task_run(&Task {
        dir: root.to_path_buf(),
        prompt: prompt(
            &skill::load_for_unit(skill::PLAN)?,
            &unit.title,
            &format!("{}{said}", records.after(&unit.body)),
        ),
        writes: Writes::Nothing,
        model: None,
        effort: None,
        timeout,
        resume: None,
        needs: crate::harness::Needs::Anything,
        keeps_workspace: false,
        env: BTreeMap::new(),
        events: None,
    })?;
    if !reply.success {
        bail!("the harness did not finish planning unit {number}");
    }
    let plan = brief::plan_parse(&reply.text)?;
    let (Plan::Slices(text) | Plan::ChildUnits(text)) = &plan;
    let (now, comments) = unit_reread(forge, root, unit, &records)?;
    let kept = status_kept(&now, &MOVES_ON);
    record::record_set(
        forge,
        root,
        number,
        &comments,
        Record::Plan,
        skill::PLAN,
        text,
    )?;
    records.plan = Some(text.clone());
    let next = match &plan {
        Plan::Slices(text) => slices_settle(
            forge, harness, vcs, root, &now, &records, &said, text, timeout,
        )?,
        // Nothing files a child until a person has approved the cut.
        Plan::ChildUnits(_) => status::WAITING_FOR_HUMAN,
    };
    if kept.is_none() {
        status::unit_status_set(forge, root, number, next)?;
    }
    // Read again, for the approval may have come meanwhile.
    let comments = forge.unit_comments_list(root, number)?;
    let waits = record_approval::waits_find(&now, &comments, Begun::No);
    Ok(Planned { plan, kept, waits })
}

/// `said` is what the plan was made from besides the description and the records.
#[expect(
    clippy::too_many_arguments,
    reason = "its one caller has each as a value of its own, and a struct would only list them again"
)]
fn slices_settle(
    forge: &dyn Forge,
    harness: &dyn Harness,
    vcs: &dyn Vcs,
    root: &Path,
    unit: &Unit,
    records: &Records,
    said: &str,
    text: &str,
    timeout: Duration,
) -> Result<&'static str> {
    let number = unit.number;
    let named = plan_risk::Named::by_plan(text);
    let whole = format!("# {}\n\n{}{said}", unit.title, records.after(&unit.body));
    let risk = plan_risk::judge(vcs, harness, root, named, &whole, timeout)
        .unwrap_or_else(|e| Risk::Hold(format!("its risk could not be judged: {e:#}")));
    let why = match risk {
        Risk::Pass(reason) => {
            record_approval::plan_clear(forge, root, unit, records, &reason)?;
            return Ok(auto::READY);
        }
        Risk::Hold(why) => record_approval::quoted(&why),
    };
    let (says, next) = match records.spec {
        Some(_) => (
            format!(
                "The plan waits for a person to approve it, because the change is risky: {why}\n\n\
                 Read it, then approve it in a session or with `ns unit approve`, or comment `{}` \
                 here. `ns` builds nothing from it before.",
                record_approval::by_hand(Record::Plan)
            ),
            auto::READY,
        ),
        None => (
            format!(
                "This unit cannot skip the spec, because the change is risky: {why}\n\n\
                 `ns unit define {number}` works out a spec, which a person approves."
            ),
            status::NEEDS_DEFINE,
        ),
    };
    forge::unit_comment_post(forge, root, number, &says)?;
    Ok(next)
}
