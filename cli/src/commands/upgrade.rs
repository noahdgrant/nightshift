use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::Args as ClapArgs;
use serde_json::json;

use crate::commands::doctor;
use crate::file_changes::Before;
use crate::layer::{self, Layer};
use crate::manifest::CheckBeforeFinish;
use crate::{finish, harness, language_pack, manifest, settings, supervise, sync, vcs};

#[derive(ClapArgs)]
pub struct Args {
    /// The version to pin the repository to. Default: the version of this `ns`.
    version: Option<String>,
}

pub fn run(args: Args) -> Result<()> {
    let root = vcs::get().workspace_find(&std::env::current_dir()?)?;
    let own = env!("CARGO_PKG_VERSION");
    let version = args.version.unwrap_or_else(|| own.to_string());
    let mut pin = manifest::pin_read(&root)?;
    // Before the pin is written. The `ns` of another version may still read the key.
    if version == own && layer::read(&root)?.layer() == Layer::Factory {
        manifest::human_review_refuse(&root)?;
    }
    let files = pin
        .harness
        .iter()
        .flat_map(|k| harness::of(*k).repository_files());
    let before = Before::read(&root, files.chain([manifest::PATH]));
    let old = pin.version.replace(version.clone());
    manifest::pin_write(&root, &pin)?;
    let synced = version == own;
    let mut completed = settings::Completed::default();
    let mut changed: Vec<settings::Changed> = Vec::new();
    let mut skills = Vec::new();
    let mut failed = None;
    let mut lints_lacking = None;
    let packs = packs_taken(&root);
    sync::hook_respell(&root, &pin.harness, &version)?;
    if synced {
        skills = sync::run(&root, &pin.harness)?;
        supervise::install(&root, &pin.harness)?;
        (completed, changed) = report(
            &root,
            layer::read(&root)?.layer(),
            old.as_deref(),
            own,
            settings::DEFAULT_CHANGES,
        )?;
        failed = failures(&root);
        lints_lacking = packs.map(|packs| {
            packs
                .iter()
                .filter(|pack| !pack.complete())
                .inspect(|pack| pack.tell())
                .map(language_pack::Taken::report)
                .collect::<Vec<_>>()
        });
        let moved = old.as_deref() != Some(own);
        if moved && manifest::check_before_finish_read(&root).ok() == Some(CheckBeforeFinish::On) {
            eprintln!("ns: with ns {own}, {}", finish::NOTE);
        }
    } else {
        supervise::respell(&root, &pin.harness, &version)?;
        eprintln!("ns: ns {version} may ask more of the repository; run `ns doctor` with that version to see what");
        if packs.is_some_and(|packs| !packs.is_empty()) {
            eprintln!("ns: the language pack of ns {version} may have lints the settings lack; run `ns pin set` with that version to list them");
        }
    }
    println!(
        "{}",
        json!({
            "version": version,
            "synced": synced,
            "checkout": root,
            "files_written": before.changed(),
            "skill_files_written": skills.iter().flat_map(|s| &s.written).collect::<Vec<_>>(),
            "skills_removed": skills.iter().flat_map(|s| &s.removed).collect::<Vec<_>>(),
            "doctor_failed": failed,
            "settings": { "added": completed.added, "removed": completed.removed },
            "defaults_changed": changed
                .iter()
                .map(|c| json!({ "key": c.key, "old": c.old, "new": c.new, "value": c.value }))
                .collect::<Vec<_>>(),
            "language_pack_lints_lacking": lints_lacking,
        })
    );
    Ok(())
}

/// `None` when the repository's files cannot be listed, which is no reason for the upgrade to fail.
fn packs_taken(root: &Path) -> Option<Vec<language_pack::Taken>> {
    match vcs::get().workspace_files_list(root) {
        Ok(files) => {
            let files: Vec<PathBuf> = files.into_iter().map(PathBuf::from).collect();
            Some(language_pack::taken_list(root, &files))
        }
        Err(e) => {
            eprintln!(
                "ns: the lints a language pack has and the settings lack cannot be told: {e:#}"
            );
            None
        }
    }
}

/// `None` when the checks cannot be made, which is no reason for the upgrade to fail.
fn failures(root: &Path) -> Option<Vec<serde_json::Value>> {
    match doctor::repository_failures(root) {
        Ok(failed) => {
            for check in &failed {
                eprintln!(
                    "ns: `ns doctor` now fails its `{}` check: {}",
                    check.name, check.detail
                );
            }
            eprintln!("ns: run `ns doctor` for the checks of this machine and of the forge, which were not made");
            let list = failed.iter();
            Some(
                list.map(|c| json!({ "name": c.name, "detail": c.detail }))
                    .collect(),
            )
        }
        Err(e) => {
            eprintln!("ns: what `ns doctor` now fails cannot be told: {e:#}; run it to see");
            None
        }
    }
}

fn report(
    root: &Path,
    layer: Layer,
    old: Option<&str>,
    own: &str,
    changes: &[settings::DefaultChange],
) -> Result<(settings::Completed, Vec<settings::Changed>)> {
    let new_defaults = match old {
        Some(old) => settings::defaults_changed(changes, &manifest::document_read(root)?, old, own),
        None => Vec::new(),
    };
    Ok((settings::file_complete(root, layer)?, new_defaults))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Changed, DefaultChange};

    const CHANGES: &[DefaultChange] = &[
        DefaultChange {
            version: "0.12.0",
            table: "run",
            key: "max_attempts",
            old: "3",
            new: "4",
        },
        DefaultChange {
            version: "0.12.0",
            table: "review",
            key: "sessions",
            old: "3",
            new: "6",
        },
    ];

    #[test]
    fn an_upgrade_reports_a_changed_default_with_the_files_value_read_before_completing() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join(".nightshift")).unwrap();
        std::fs::write(
            root.path().join(".nightshift/nightshift.toml"),
            "[run]\nmax_attempts = 3\n",
        )
        .unwrap();
        let (completed, changed) = report(
            root.path(),
            Layer::Factory,
            Some("0.11.0"),
            "0.12.0",
            CHANGES,
        )
        .unwrap();
        assert_eq!(
            changed,
            [
                Changed {
                    key: "run.max_attempts".into(),
                    old: "3".into(),
                    new: "4".into(),
                    value: Some("3".into()),
                },
                Changed {
                    key: "review.sessions".into(),
                    old: "3".into(),
                    new: "6".into(),
                    value: None,
                },
            ]
        );
        assert!(completed.added.contains(&"review.sessions".to_string()));
        let text =
            std::fs::read_to_string(root.path().join(".nightshift/nightshift.toml")).unwrap();
        assert!(text.contains("\nsessions = 1\n"), "{text}");
    }

    #[test]
    fn an_upgrade_from_no_pin_reports_no_changed_default_and_still_completes() {
        let root = tempfile::tempdir().unwrap();
        let (completed, changed) =
            report(root.path(), Layer::Factory, None, "0.12.0", CHANGES).unwrap();
        assert_eq!(changed, []);
        assert!(completed.added.contains(&"run.max_attempts".to_string()));
    }
}
