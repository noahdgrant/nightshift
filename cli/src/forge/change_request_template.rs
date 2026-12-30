//! Where the forges read a change request's template from:
//! <https://docs.github.com/en/communities/using-templates-to-encourage-useful-issues-and-pull-requests/creating-a-pull-request-template-for-your-repository>
//! and <https://docs.gitlab.com/user/project/description_templates/>.

use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result};

use super::{issue_forms, Address};

pub const TEXT: &str = include_str!("../../../.github/pull_request_template.md");

pub const GITHUB: &str = ".github/pull_request_template.md";
/// The one GitLab fills a new merge request in with unasked.
pub const GITLAB: &str = ".gitlab/merge_request_templates/Default.md";

const GITLAB_DIR: &str = ".gitlab/merge_request_templates";

pub fn exists(root: &Path) -> Result<bool> {
    if issue_forms::template_exists(root, "pull_request_template")? {
        return Ok(true);
    }
    let dir = root.join(GITLAB_DIR);
    match std::fs::read_dir(&dir) {
        Ok(mut entries) => Ok(entries.next().is_some()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", dir.display())),
    }
}

/// A server of one's own can have any name, so its files say so too.
pub fn on_gitlab(root: &Path, addresses: &[String]) -> bool {
    addresses
        .iter()
        .filter_map(|address| Address::parse(address))
        .any(|address| address.host.contains("gitlab"))
        || [".gitlab-ci.yml", ".gitlab"]
            .iter()
            .any(|path| root.join(path).exists())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skill;

    #[test]
    fn a_build_fills_and_a_review_judges_the_sections_of_the_template() {
        let sections: Vec<&str> = TEXT.lines().filter(|l| l.starts_with("## ")).collect();
        assert_eq!(
            sections,
            [
                "## Evidence",
                "## Risk",
                "## How to revert",
                "## Defend this",
                "## Workarounds"
            ]
        );
        let build = skill::load(skill::BUILD).unwrap();
        for text in [
            &build,
            &skill::load_for_unit(skill::BUILD).unwrap(),
            &skill::load_for_unit(skill::REVIEW).unwrap(),
            &skill::load(skill::SHIP).unwrap(),
        ] {
            assert!(
                text.contains("the problem and what changes for the user"),
                "{text}"
            );
            for section in &sections {
                assert!(text.contains(&format!("`{section}`")), "{section}: {text}");
            }
        }
    }

    #[test]
    fn a_template_in_any_place_a_forge_reads_is_the_repositorys_own() {
        for path in [
            "pull_request_template.md",
            "PULL_REQUEST_TEMPLATE.txt",
            "docs/pull_request_template.md",
            ".github/PULL_REQUEST_TEMPLATE.md",
            ".github/PULL_REQUEST_TEMPLATE/fix.md",
            ".gitlab/merge_request_templates/default.md",
            ".gitlab/merge_request_templates/Fix.md",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, "mine\n").unwrap();
            assert!(exists(dir.path()).unwrap(), "{path}");
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".gitlab/issue_templates")).unwrap();
        std::fs::write(dir.path().join("pull_request_templates.md"), "").unwrap();
        assert!(!exists(dir.path()).unwrap());
    }

    #[test]
    fn a_repository_is_on_gitlab_by_its_remote_or_by_its_files() {
        let dir = tempfile::tempdir().unwrap();
        for (address, expected) in [
            ("https://gitlab.com/o/r.git", true),
            ("git@gitlab.example.com:o/r.git", true),
            ("ssh://git@gitlab.example.com:2222/o/r.git", true),
            ("https://bitbucket.org/gitlab/r.git", false),
            ("/srv/gitlab/r.git", false),
        ] {
            let got = on_gitlab(dir.path(), &[address.to_string()]);
            assert_eq!(got, expected, "{address}");
        }
        std::fs::write(dir.path().join(".gitlab-ci.yml"), "").unwrap();
        assert!(on_gitlab(
            dir.path(),
            &["https://git.example.com/o/r".into()]
        ));
    }
}
