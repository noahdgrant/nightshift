//! Which units a night works, when it is not all of them: those of a milestone, of some types and
//! with some labels. A unit matches when it matches each of the three that is given.

use std::path::Path;

use anyhow::{bail, Result};
use serde_json::{json, Value};

use crate::forge::{Forge, Unit};
use crate::{labels, triage};

/// The default lets every unit through.
#[derive(Debug, Default, Clone)]
pub struct Filter {
    pub milestone: Option<String>,
    /// Conventional Commit types, of which a unit is one.
    pub types: Vec<String>,
    /// Labels, of which a unit carries one.
    pub labels: Vec<String>,
}

impl Filter {
    pub fn is_empty(&self) -> bool {
        self.milestone.is_none() && self.types.is_empty() && self.labels.is_empty()
    }

    /// Why `unit` is not one of these; `None` when it is.
    pub fn miss(&self, unit: &Unit) -> Option<String> {
        self.milestone_miss(unit)
            .or_else(|| self.types_miss(&labels::types_of(unit)))
            .or_else(|| self.labels_miss(unit))
    }

    /// Why no triage could make `unit` one of these; `None` when one might. Triage sets no
    /// milestone, and adds labels without removing any.
    pub fn triage_miss(&self, unit: &Unit) -> Option<String> {
        self.milestone_miss(unit)
            .or_else(|| {
                let have = labels::types_of(unit);
                (!have.is_empty()).then(|| self.types_miss(&have)).flatten()
            })
            .or_else(|| {
                let addable = self.labels.iter().any(|wanted| {
                    triage::CHOSEN_PREFIXES.iter().any(|prefix| {
                        starts_with(wanted, prefix)
                            && !unit.labels.iter().any(|l| starts_with(l, prefix))
                    })
                });
                (!addable).then(|| self.labels_miss(unit)).flatten()
            })
    }

    fn milestone_miss(&self, unit: &Unit) -> Option<String> {
        let wanted = self.milestone.as_ref()?;
        let has = unit.milestone.as_ref().is_some_and(|m| same(m, wanted));
        (!has).then(|| miss_text(&format!("not in milestone {wanted}")))
    }

    fn types_miss(&self, have: &[&str]) -> Option<String> {
        let has = self.types.is_empty() || self.types.iter().any(|t| have.contains(&t.as_str()));
        (!has).then(|| miss_text(&format!("not of type {}", self.types.join(" or "))))
    }

    fn labels_miss(&self, unit: &Unit) -> Option<String> {
        let has = self.labels.is_empty()
            || self
                .labels
                .iter()
                .any(|wanted| unit.labels.iter().any(|l| same(l, wanted)));
        (!has).then(|| miss_text(&format!("not labeled {}", self.labels.join(" or "))))
    }

    /// The filter in one line for a person; `None` when it lets every unit through.
    pub fn describe(&self) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(milestone) = &self.milestone {
            parts.push(format!("milestone {milestone}"));
        }
        if !self.types.is_empty() {
            parts.push(format!("type {}", self.types.join(" or ")));
        }
        if !self.labels.is_empty() {
            parts.push(format!("label {}", self.labels.join(" or ")));
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    pub fn json(&self) -> Value {
        json!({ "milestone": self.milestone, "types": self.types, "labels": self.labels })
    }
}

/// An error when `filter` names a milestone or a label the repository at `repo` does not have, so
/// a mistyped one does not leave a night with nothing to do.
pub fn filter_check(filter: &Filter, forge: &dyn Forge, repo: &Path) -> Result<()> {
    if let Some(wanted) = &filter.milestone {
        name_check("milestone", wanted, &forge.milestones_list(repo)?)?;
    }
    if !filter.labels.is_empty() {
        let have: Vec<String> = forge
            .labels_list(repo)?
            .into_iter()
            .map(|l| l.name)
            .collect();
        for wanted in &filter.labels {
            name_check("label", wanted, &have)?;
        }
    }
    Ok(())
}

fn name_check(kind: &str, wanted: &str, have: &[String]) -> Result<()> {
    if have.iter().any(|name| same(name, wanted)) {
        return Ok(());
    }
    let have = if have.is_empty() {
        "none".to_string()
    } else {
        have.join(", ")
    };
    bail!("no {kind} is named \"{wanted}\"; the repository has: {have}")
}

fn miss_text(why: &str) -> String {
    format!("outside the filter: {why}")
}

/// The forge's names differ only in case when they are the same name.
fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn starts_with(name: &str, prefix: &str) -> bool {
    name.to_lowercase().starts_with(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(labels: &[&str]) -> Unit {
        Unit {
            number: 1,
            title: String::new(),
            body: String::new(),
            labels: labels.iter().map(|l| l.to_string()).collect(),
            milestone: None,
            native_type: None,
            from_team: true,
            url: String::new(),
            closed: false,
        }
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }

    #[test]
    fn the_filter_is_said_in_one_line_and_an_empty_one_is_not_said() {
        assert_eq!(Filter::default().describe(), None);
        let filter = Filter {
            milestone: Some("v1".into()),
            types: strings(&["fix", "perf"]),
            labels: strings(&["area:cli"]),
        };
        assert_eq!(
            filter.describe().as_deref(),
            Some("milestone v1, type fix or perf, label area:cli")
        );
    }

    #[test]
    fn an_untriaged_unit_without_a_label_triage_never_adds_is_ruled_out() {
        let filter = Filter {
            labels: strings(&["good first issue"]),
            ..Filter::default()
        };
        assert_eq!(
            filter.triage_miss(&unit(&[])).as_deref(),
            Some("outside the filter: not labeled good first issue")
        );
        assert_eq!(filter.triage_miss(&unit(&["Good First Issue"])), None);
    }

    #[test]
    fn a_name_the_repository_has_none_of_says_so() {
        let err = name_check("milestone", "v1", &[]).unwrap_err();
        assert_eq!(
            err.to_string(),
            "no milestone is named \"v1\"; the repository has: none"
        );
    }
}
