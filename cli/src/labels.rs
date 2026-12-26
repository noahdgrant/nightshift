//! The labels `ns` reads and sets on the forge, and making sure the forge has them. `area:` labels
//! are left out: they name the parts of one repository, so only its owner knows them.

use std::path::Path;

use anyhow::Result;

use crate::forge::{self, Forge, Label, Unit};
use crate::{auto, status};

/// The kinds of change a unit can be, which are the Conventional Commit types.
const TYPES: [(&str, &str); 11] = [
    ("feat", "A new capability"),
    ("fix", "A bug fix"),
    ("docs", "Documentation only"),
    ("refactor", "A change that neither fixes nor adds"),
    ("test", "Tests only"),
    ("perf", "A faster way to do the same"),
    ("ci", "Continuous integration"),
    ("build", "The build or its dependencies"),
    ("chore", "Upkeep that is none of the above"),
    ("style", "Formatting only"),
    ("revert", "Undoes an earlier change"),
];

/// On a change request that `ns` left for a person to merge, though its checks passed.
pub const NEEDS_HUMAN_MERGE: &str = "needs-human-merge";

/// On a unit whose change is a breaking one. The repository creates it when it wants it.
pub const BREAKING_CHANGE: &str = "breaking change";

/// On a change request a person let ship though its last review left findings open.
pub const ACCEPTED_WITH_FINDINGS: &str = "accepted-with-findings";

const PRIORITY_DESCRIPTIONS: [&str; 4] = [
    "Drop everything",
    "Before new features",
    "Next in line",
    "When there is room",
];

/// The native type that stands for a Conventional Commit type, and whether it replaces the
/// `type:` label. The types without an equivalent are a Task, and keep their label.
fn native_for(kind: &str) -> (&'static str, bool) {
    match kind {
        "feat" => ("Feature", true),
        "fix" => ("Bug", true),
        _ => ("Task", false),
    }
}

/// What `ns` records of a unit's `type:` label where the repository has the native types `native`.
pub struct TypeSplit {
    /// The labels to put on the unit: those given, less the `type:` label a native type replaces.
    pub labels: Vec<String>,
    /// The native type to set, when the repository has the one that fits the unit's type.
    pub native: Option<String>,
}

/// Splits `labels`, which may hold a `type:` label, between that label and a native type. A type
/// name the repository lacks falls back to the label.
pub fn types_split(native: &[String], labels: &[String]) -> TypeSplit {
    let mut split = TypeSplit {
        labels: Vec::new(),
        native: None,
    };
    for label in labels {
        let Some(kind) = label.strip_prefix("type:") else {
            split.labels.push(label.clone());
            continue;
        };
        let (name, replaces) = native_for(kind);
        if !native.iter().any(|n| n == name) {
            split.labels.push(label.clone());
            continue;
        }
        split.native.get_or_insert(name.to_string());
        if !replaces {
            split.labels.push(label.clone());
        }
    }
    split
}

/// The names of the Conventional Commit types.
pub fn type_names() -> impl Iterator<Item = &'static str> {
    TYPES.iter().map(|(name, _)| *name)
}

/// What a Conventional Commit title says of its change.
#[derive(Debug, PartialEq, Eq)]
pub struct TitleType<'a> {
    /// The word before the scope, whether or not it is one of [`type_names`].
    pub name: &'a str,
    /// Whether a `!` marks the change as breaking.
    pub breaking: bool,
}

/// The type `title` gives, when it is a Conventional Commit title: `type(scope): subject`, the
/// scope and a `!` being optional.
pub fn title_type(title: &str) -> Option<TitleType<'_>> {
    let (head, subject) = title.split_once(": ")?;
    let (head, breaking) = match head.strip_suffix('!') {
        Some(head) => (head, true),
        None => (head, false),
    };
    let name = match head.split_once('(') {
        Some((name, scope)) if scope.ends_with(')') && scope.len() > 1 => name,
        Some(_) => return None,
        None => head,
    };
    let is_type = !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase());
    (is_type && !subject.trim().is_empty()).then_some(TitleType { name, breaking })
}

/// [`title_type`] of a title a unit can be filed with: its type is one of [`type_names`].
pub fn title_type_known(title: &str) -> Option<TitleType<'_>> {
    title_type(title).filter(|kind| type_names().any(|name| name == kind.name))
}

/// The Conventional Commit types `unit` is already marked as: those of its `type:` labels, and the
/// one its native type stands for, when that native type stands for one alone.
pub fn types_of(unit: &Unit) -> Vec<&'static str> {
    type_names()
        .filter(|kind| {
            let label = format!("type:{kind}");
            let (native, replaces) = native_for(kind);
            unit.labels.iter().any(|l| l.eq_ignore_ascii_case(&label))
                || (replaces && unit.native_type.as_deref() == Some(native))
        })
        .collect()
}

/// Every label `ns` needs where the repository has the native types `native`, with a description
/// of each.
pub fn all(native: &[String]) -> Vec<(String, String)> {
    let status =
        status::all().map(|(name, description)| (name.to_string(), description.to_string()));
    let types = TYPES
        .iter()
        .filter(|(name, _)| {
            !types_split(native, &[format!("type:{name}")])
                .labels
                .is_empty()
        })
        .map(|(name, description)| (format!("type:{name}"), description.to_string()));
    let priorities = auto::PRIORITIES
        .iter()
        .zip(PRIORITY_DESCRIPTIONS)
        .map(|(name, description)| (name.to_string(), description.to_string()));
    let needs_human_merge = (
        NEEDS_HUMAN_MERGE.to_string(),
        "A person merges this: it touches files the repository wants reviewed".to_string(),
    );
    let accepted_with_findings = (
        ACCEPTED_WITH_FINDINGS.to_string(),
        "A person let this ship with review findings still open".to_string(),
    );
    status
        .into_iter()
        .chain(types)
        .chain(priorities)
        .chain([needs_human_merge, accepted_with_findings])
        .collect()
}

/// What `ensure` did on the forge.
#[derive(Debug, Default, PartialEq)]
pub struct Ensured {
    /// The names of the labels it created.
    pub created: Vec<String>,
    /// The names of the existing labels whose description it set.
    pub described: Vec<String>,
    /// Whether it renamed `status:ready-for-human` to `status:waiting-for-human`.
    pub renamed: bool,
    /// Whether the repository has both of those, so `ensure` left both alone.
    pub both_left: bool,
}

/// Creates on the forge the labels it does not have, and sets the description of the ones it has
/// where it differs from this version's. A repository that has `status:ready-for-human` and not
/// `status:waiting-for-human` gets the old label renamed, which keeps every unit that carries it.
/// Labels outside `all` are left alone.
pub fn ensure(forge: &dyn Forge, repo: &Path) -> Result<Ensured> {
    let mut have = forge.labels_list(repo)?;
    let mut done = Ensured::default();
    let legacy = status::LEGACY_READY_FOR_HUMAN;
    let waiting = status::WAITING_FOR_HUMAN;
    let has = |have: &[Label], name: &str| have.iter().any(|l| l.name == name);
    if has(&have, legacy) {
        if has(&have, waiting) {
            done.both_left = true;
        } else {
            forge.label_rename(repo, legacy, waiting)?;
            let description = have
                .iter()
                .find(|l| l.name == legacy)
                .map(|l| l.description.clone())
                .unwrap_or_default();
            have.push(Label {
                name: waiting.to_string(),
                description,
            });
            done.renamed = true;
        }
    }
    for (name, description) in all(&forge::unit_types_get(forge, repo)) {
        match have.iter().find(|l| l.name == name) {
            None => {
                forge.label_create(repo, &name, &description)?;
                done.created.push(name);
            }
            Some(label) if label.description != description => {
                forge.label_describe(repo, &name, &description)?;
                done.described.push(name);
            }
            Some(_) => {}
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_label_is_there_once() {
        let names: Vec<String> = all(&[]).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names.len(), 11 + 11 + 4 + 2);
        assert!(names.contains(&"accepted-with-findings".to_string()));
        let mut sorted = names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len());
    }

    #[test]
    fn no_description_says_pr_names_ns_watch_or_a_skill_for_a_command() {
        for (name, description) in all(&[]) {
            let lower = description.to_lowercase();
            assert!(!lower.contains("pull request"), "{name}: {description}");
            assert!(!lower.contains("ns watch"), "{name}: {description}");
            assert!(!lower.contains("ns-"), "{name}: {description}");
            assert!(
                !description
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|w| w == "PR" || w == "PRs"),
                "{name}: {description}"
            );
        }
    }

    fn native(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_title_gives_its_type_only_when_it_is_conventional() {
        let found = |title| title_type(title).map(|t| (t.name, t.breaking));
        assert_eq!(found("fix(cli): stop the loop"), Some(("fix", false)));
        assert_eq!(found("feat!: drop it"), Some(("feat", true)));
        assert_eq!(found("feat(cli)!: drop it"), Some(("feat", true)));
        for bad in [
            "Stop the loop",
            "fix(cli:) x",
            "fix(cli: x",
            "fix(): x",
            "fix: ",
            "Fix: x",
        ] {
            assert_eq!(found(bad), None, "{bad}");
        }
    }

    #[test]
    fn without_native_types_every_label_stays() {
        let split = types_split(&[], &native(&["type:feat", "priority:high"]));
        assert_eq!(split.labels, ["type:feat", "priority:high"]);
        assert_eq!(split.native, None);
    }

    #[test]
    fn feat_and_fix_become_native_types_and_lose_their_label() {
        let have = native(&["Feature", "Bug", "Task"]);
        let split = types_split(&have, &native(&["type:feat", "area:cli"]));
        assert_eq!(split.labels, ["area:cli"]);
        assert_eq!(split.native.as_deref(), Some("Feature"));
        let split = types_split(&have, &native(&["type:fix"]));
        assert!(split.labels.is_empty());
        assert_eq!(split.native.as_deref(), Some("Bug"));
    }

    #[test]
    fn another_type_is_a_task_and_keeps_its_label() {
        let split = types_split(&native(&["Task"]), &native(&["type:refactor"]));
        assert_eq!(split.labels, ["type:refactor"]);
        assert_eq!(split.native.as_deref(), Some("Task"));
    }

    #[test]
    fn a_native_type_the_repository_lacks_falls_back_to_the_label() {
        let split = types_split(&native(&["Bug"]), &native(&["type:feat"]));
        assert_eq!(split.labels, ["type:feat"]);
        assert_eq!(split.native, None);
        let split = types_split(&native(&["Feature"]), &native(&["type:chore"]));
        assert_eq!(split.labels, ["type:chore"]);
        assert_eq!(split.native, None);
    }

    #[test]
    fn with_native_types_feat_and_fix_labels_are_not_needed() {
        let names: Vec<String> = all(&native(&["Feature", "Bug", "Task"]))
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names.len(), 11 + 9 + 4 + 2);
        assert!(!names.contains(&"type:feat".to_string()));
        assert!(!names.contains(&"type:fix".to_string()));
        assert!(names.contains(&"type:refactor".to_string()));
    }

    #[test]
    fn a_label_is_still_needed_where_its_native_type_was_removed() {
        let names: Vec<String> = all(&native(&["Bug"]))
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert!(names.contains(&"type:feat".to_string()));
        assert!(!names.contains(&"type:fix".to_string()));
    }

    #[test]
    fn the_types_are_the_ones_the_pr_title_check_allows() {
        let allowed = [
            "build", "chore", "ci", "docs", "feat", "fix", "perf", "refactor", "style", "test",
            "revert",
        ];
        let mut types: Vec<&str> = TYPES.iter().map(|(name, _)| *name).collect();
        types.sort();
        let mut allowed = allowed.to_vec();
        allowed.sort();
        assert_eq!(types, allowed);
    }
}
