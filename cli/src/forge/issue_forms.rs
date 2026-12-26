//! GitHub's issue forms: what a person fills in to file a unit on the web. They ask for the two
//! templates of `ns-sdlc-intent`. GitHub says where they go and what they hold:
//! https://docs.github.com/en/communities/using-templates-to-encourage-useful-issues-and-pull-requests/syntax-for-issue-forms.

use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result};

use crate::auto::NEEDS_TRIAGE;
use crate::labels;

struct Form {
    path: &'static str,
    text: &'static str,
    /// The kind of change it files, as one of the `type:` labels.
    kind: &'static str,
    /// The label GitHub gives a new repository for that kind.
    default_label: &'static str,
}

const FORMS: [Form; 2] = [
    Form {
        path: ".github/ISSUE_TEMPLATE/feature.yml",
        text: include_str!("issue_forms/feature.yml"),
        kind: "type:feat",
        default_label: "enhancement",
    },
    Form {
        path: ".github/ISSUE_TEMPLATE/bug.yml",
        text: include_str!("issue_forms/bug.yml"),
        kind: "type:fix",
        default_label: "bug",
    },
];

/// The directories GitHub looks for templates in.
const PLACES: [&str; 3] = ["", ".github", "docs"];

/// A file, as its path from the repository root and its text.
#[derive(Debug, PartialEq, Eq)]
pub struct File {
    pub path: &'static str,
    pub text: String,
}

/// Whether the repository at `root` has templates of its own, of any kind and in any of their
/// places. A `config.yml` alone counts: it says how the repository wants its issues filed.
pub fn exist(root: &Path) -> Result<bool> {
    template_exists(root, "issue_template")
}

/// Whether the repository at `root` has a file or a directory `name`, in small letters, with any
/// ending and in any of the places GitHub looks for a template: `issue_template/`,
/// `ISSUE_TEMPLATE.md`, or one with no ending.
pub(super) fn template_exists(root: &Path, name: &str) -> Result<bool> {
    for place in PLACES {
        let dir = root.join(place);
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", dir.display())),
        };
        for entry in entries {
            let file = entry?.file_name().to_string_lossy().to_ascii_lowercase();
            if file.split('.').next() == Some(name) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The paths of the forms from the repository root.
pub fn paths() -> impl Iterator<Item = &'static str> {
    FORMS.iter().map(|form| form.path)
}

/// The forms for a repository that has the labels `have` and the native types `native`. Each names
/// only those, and none when it has none that fits. None names a `type:` label: triage gives a unit
/// its type and takes no other away, so a chore filed as a feature would end up with two. A native
/// type is replaced instead.
pub fn files(have: &[String], native: &[String]) -> Vec<File> {
    let has = |label: &str| have.iter().any(|h| h == label);
    FORMS
        .iter()
        .map(|form| {
            let split = labels::types_split(native, &[form.kind.to_string()]);
            let kind = match &split.native {
                Some(_) => None,
                None => (!has(form.kind) && has(form.default_label)).then_some(form.default_label),
            };
            let labels: Vec<String> = kind
                .into_iter()
                .chain(has(NEEDS_TRIAGE).then_some(NEEDS_TRIAGE))
                .map(|label| format!("{label:?}"))
                .collect();
            let mut keys = String::new();
            if let Some(name) = split.native {
                keys.push_str(&format!("type: {name}\n"));
            }
            if !labels.is_empty() {
                keys.push_str(&format!("labels: [{}]\n", labels.join(", ")));
            }
            File {
                path: form.path,
                text: form.text.replacen("body:\n", &format!("{keys}body:\n"), 1),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skill;
    use yaml_rust2::{Yaml, YamlLoader};

    fn strings(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    fn parsed(have: &[&str], native: &[&str]) -> Vec<Yaml> {
        files(&strings(have), &strings(native))
            .iter()
            .map(|file| YamlLoader::load_from_str(&file.text).unwrap().remove(0))
            .collect()
    }

    fn labels(form: &Yaml) -> Vec<&str> {
        let list = form["labels"].as_vec();
        list.into_iter()
            .flatten()
            .filter_map(Yaml::as_str)
            .collect()
    }

    #[test]
    fn the_forms_ask_for_the_two_templates_of_the_intent_skill() {
        let forms: Vec<Vec<String>> = parsed(&[], &[])
            .iter()
            .map(|form| {
                assert!(form["name"].as_str().is_some() && form["description"].as_str().is_some());
                let fields = form["body"].as_vec().unwrap().iter();
                fields
                    .filter(|field| field["type"].as_str() == Some("textarea"))
                    .map(|field| field["attributes"]["label"].as_str().unwrap().to_string())
                    .collect()
            })
            .collect();
        assert_eq!(forms, skill::intent_templates());
    }

    #[test]
    fn a_form_names_only_labels_and_types_the_repository_has() {
        for (have, native, feature, bug) in [
            (&[][..], &[][..], &[][..], &[][..]),
            (
                &["type:feat", "type:fix", "status:needs-triage", "bug"],
                &[],
                &["status:needs-triage"],
                &["status:needs-triage"],
            ),
            (&["bug", "enhancement"], &[], &["enhancement"], &["bug"]),
            (
                &["status:needs-triage", "bug"],
                &["Feature", "Bug", "Task"],
                &["status:needs-triage"],
                &["status:needs-triage"],
            ),
        ] {
            let forms = parsed(have, native);
            assert_eq!(labels(&forms[0]), feature, "{have:?}");
            assert_eq!(labels(&forms[1]), bug, "{have:?}");
            let types = [forms[0]["type"].as_str(), forms[1]["type"].as_str()];
            let expected = if native.is_empty() {
                [None, None]
            } else {
                [Some("Feature"), Some("Bug")]
            };
            assert_eq!(types, expected, "{have:?}");
        }
    }

    #[test]
    fn a_template_of_any_kind_in_any_place_is_the_repositorys_own() {
        for path in [
            ".github/ISSUE_TEMPLATE/config.yml",
            ".github/ISSUE_TEMPLATE/ours.md",
            ".github/issue_template.md",
            "ISSUE_TEMPLATE.md",
            "docs/ISSUE_TEMPLATE",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "mine\n").unwrap();
            assert!(exist(dir.path()).unwrap(), "{}", path.display());
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("docs")).unwrap();
        std::fs::write(dir.path().join("docs/issue_templates.md"), "").unwrap();
        assert!(!exist(dir.path()).unwrap());
    }
}
