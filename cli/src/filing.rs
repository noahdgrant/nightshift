//! Filing: puts a new unit on the forge with the labels it needs, under its parent and behind what
//! blocks it. All that can be wrong with it is looked for before anything is filed.

use std::path::Path;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use crate::forge::{self, Forge, Unit, DISCLOSURE};
use crate::{labels, status};

/// A unit to file.
pub struct Draft {
    pub title: String,
    pub description: String,
    /// The name of a priority, without `priority:`. Triage chooses one when there is none.
    pub priority: Option<String>,
    /// The names of its areas, without `area:`.
    pub areas: Vec<String>,
    pub parent: Option<u64>,
    pub blocked_by: Vec<u64>,
    /// Its state label: `status:needs-triage`, or what it waits for instead.
    pub status: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    File,
    /// Check the draft and file nothing.
    DryRun,
}

/// What the forge holds of a filed unit, or would hold after a dry run.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Filed {
    /// Its number; none after a dry run.
    pub unit: Option<u64>,
    pub title: String,
    pub labels: Vec<String>,
    pub native_type: Option<String>,
    pub parent: Option<u64>,
    pub blocked_by: Vec<u64>,
    /// What went wrong once the unit was filed, and so is missing from it.
    pub faults: Vec<String>,
}

impl Filed {
    /// The JSON line for it. `faults` are left out: they are for a person.
    pub fn line(&self) -> Value {
        let mut line = json!({
            "title": self.title,
            "labels": self.labels,
            "type": self.native_type,
            "parent": self.parent,
            "blocked_by": self.blocked_by,
        });
        match self.unit {
            Some(unit) => line["unit"] = unit.into(),
            None => line["dry_run"] = true.into(),
        }
        line
    }
}

/// Files `draft` in the repository at `root`, or only checks it. Its labels are the type its title
/// gives, its priority, its areas and its status, and its parent becomes
/// `status:split`, so that nothing builds the parent itself. An error means that nothing was filed,
/// unless it says otherwise.
pub fn run(forge: &dyn Forge, root: &Path, draft: &Draft, mode: Mode) -> Result<Filed> {
    if draft.description.trim().is_empty() {
        bail!("the description is empty");
    }
    let wanted = labels_wanted(draft)?;
    let parent = links_check(forge, root, draft)?;
    let split = labels::types_split(&forge::unit_types_get(forge, root), &wanted.labels);
    let have: Vec<String> = forge
        .labels_list(root)?
        .into_iter()
        .map(|l| l.name)
        .collect();
    let mut set = split.labels;
    set.push(draft.status.to_string());
    let needed = set.iter().map(String::as_str);
    labels_check(needed.chain(parent.as_ref().map(|_| status::SPLIT)), &have)?;
    if wanted.breaking && have.iter().any(|l| l == labels::BREAKING_CHANGE) {
        set.push(labels::BREAKING_CHANGE.to_string());
    }

    let mut blocked_by = draft.blocked_by.clone();
    blocked_by.sort();
    blocked_by.dedup();
    let mut filed = Filed {
        title: draft.title.clone(),
        labels: set,
        ..Filed::default()
    };
    if mode == Mode::DryRun {
        filed.native_type = split.native;
        filed.parent = draft.parent;
        filed.blocked_by = blocked_by;
        return Ok(filed);
    }
    let body = format!("{DISCLOSURE}\n\n{}\n", draft.description.trim());
    let number = forge
        .unit_create(root, &draft.title, &body, &filed.labels)
        .context("the unit may have been filed all the same, so look on the forge before you file it again")?;
    filed.unit = Some(number);
    // The unit exists from here on, so a failure is told and the rest is still done.
    if let Some(name) = split.native {
        match forge.unit_type_set(root, number, &name) {
            Ok(()) => filed.native_type = Some(name),
            Err(e) => filed
                .faults
                .push(format!("its type {name} is not set: {e:#}")),
        }
    }
    for blocker in blocked_by {
        match forge.unit_blocker_add(root, number, blocker) {
            Ok(()) => filed.blocked_by.push(blocker),
            Err(e) => filed
                .faults
                .push(format!("it is not recorded as blocked by {blocker}: {e:#}")),
        }
    }
    if let Some(parent) = parent {
        let (parent, label) = (parent.number, status::SPLIT);
        let linked = forge.unit_parent_set(root, number, parent);
        let labeled = status::unit_status_set(forge, root, parent, label);
        match linked {
            Ok(()) => filed.parent = Some(parent),
            Err(e) => {
                let still = match labeled {
                    Ok(()) => format!(", which is labeled {label} all the same"),
                    Err(_) => String::new(),
                };
                filed
                    .faults
                    .push(format!("it is not under its parent {parent}{still}: {e:#}"))
            }
        }
        if let Err(e) = labeled {
            filed
                .faults
                .push(format!("its parent {parent} is not labeled {label}: {e:#}"));
        }
    }
    Ok(filed)
}

struct Wanted {
    /// The `type:`, `priority:` and `area:` labels.
    labels: Vec<String>,
    breaking: bool,
}

fn labels_wanted(draft: &Draft) -> Result<Wanted> {
    let kind = labels::title_type(&draft.title)
        .filter(|kind| labels::type_names().any(|name| name == kind.name));
    let Some(kind) = kind else {
        let types: Vec<&str> = labels::type_names().collect();
        bail!(
            "the title {:?} is not a Conventional Commit title, `type(scope): subject`, with one of the types {}",
            draft.title,
            types.join(", ")
        );
    };
    let mut labels = vec![format!("type:{}", kind.name)];
    labels.extend(draft.priority.iter().map(|p| format!("priority:{p}")));
    labels.extend(draft.areas.iter().map(|a| format!("area:{a}")));
    Ok(Wanted {
        labels,
        breaking: kind.breaking,
    })
}

/// Checks `draft` against the units of the forge, and returns the one that is its parent. The units
/// it names are read one by one, since the list may not show yet one that was just filed.
fn links_check(forge: &dyn Forge, root: &Path, draft: &Draft) -> Result<Option<Unit>> {
    let open = forge.unit_list(root)?;
    if let Some(same) = open.iter().find(|u| u.title == draft.title) {
        bail!("unit {} is open with the same title", same.number);
    }
    let get = |number: u64| {
        let unit = forge
            .unit_get(root, number)
            .with_context(|| format!("cannot read unit {number}"))?;
        if unit.closed {
            bail!("unit {number} is closed, so nothing can be its child or wait for it");
        }
        Ok(unit)
    };
    for blocker in &draft.blocked_by {
        get(*blocker)?;
        if draft.parent == Some(*blocker) {
            bail!("a unit cannot be blocked by its parent {blocker}, which waits for it");
        }
    }
    let Some(parent) = draft.parent.map(get).transpose()? else {
        return Ok(None);
    };
    if parent.labels.iter().any(|l| l == status::IN_PROGRESS) {
        bail!(
            "unit {} is in progress, so it cannot be split into child units",
            parent.number
        );
    }
    Ok(Some(parent))
}

/// Fails on the first of `needed` the repository, which has the labels `have`, lacks.
fn labels_check<'a>(needed: impl Iterator<Item = &'a str>, have: &[String]) -> Result<()> {
    for label in needed {
        if have.iter().any(|h| h == label) {
            continue;
        }
        if !label.starts_with("area:") {
            bail!("the repository has no label {label}; run `ns init --factory`, which creates it");
        }
        let areas: Vec<&str> = have
            .iter()
            .filter_map(|h| h.strip_prefix("area:"))
            .collect();
        bail!(
            "the repository has no label {label}; its areas are: {}",
            areas.join(", ")
        );
    }
    Ok(())
}
