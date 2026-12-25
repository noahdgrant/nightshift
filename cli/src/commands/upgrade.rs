use std::path::Path;

use anyhow::Result;
use clap::Args as ClapArgs;
use serde_json::json;

use crate::layer::{self, Layer};
use crate::{manifest, settings, supervise, sync, vcs};

#[derive(ClapArgs)]
pub struct Args {
    /// The version to pin the repository to. Default: the version of this `ns`.
    version: Option<String>,
}

/// Changes the version the repository is pinned to. The skills are written only for this `ns`'s
/// own version, with the hooks for a session that supervises `ns`, so the pin's commit carries
/// them; for another, the `ns` of that version writes them when it next runs `ns repository sync`,
/// and the hooks already there are respelled the way that version runs them, so they still reach
/// it, the sync hook among them. For this
/// `ns`'s own version it also adds the settings the file lacks, removes those `ns` no longer reads,
/// and lists each default that changed since the old pin with the file's value, which it leaves.
pub fn run(args: Args) -> Result<()> {
    let root = vcs::get().workspace_find(&std::env::current_dir()?)?;
    let own = env!("CARGO_PKG_VERSION");
    let version = args.version.unwrap_or_else(|| own.to_string());
    let mut pin = manifest::pin_read(&root)?;
    // Before the pin is written. The `ns` of another version may still read the key.
    if version == own && layer::read(&root)?.layer() == Layer::Factory {
        manifest::human_review_refuse(&root)?;
    }
    let old = pin.version.replace(version.clone());
    manifest::pin_write(&root, &pin)?;
    let synced = version == own;
    let mut completed = settings::Completed::default();
    let mut changed: Vec<settings::Changed> = Vec::new();
    sync::hook_respell(&root, &pin.harness, &version)?;
    if synced {
        sync::run(&root, &pin.harness)?;
        supervise::install(&root, &pin.harness)?;
        (completed, changed) = report(
            &root,
            layer::read(&root)?.layer(),
            old.as_deref(),
            own,
            settings::DEFAULT_CHANGES,
        )?;
    } else {
        supervise::respell(&root, &pin.harness, &version)?;
    }
    println!(
        "{}",
        json!({
            "version": version,
            "synced": synced,
            "checkout": root,
            "settings": { "added": completed.added, "removed": completed.removed },
            "defaults_changed": changed
                .iter()
                .map(|c| json!({ "key": c.key, "old": c.old, "new": c.new, "value": c.value }))
                .collect::<Vec<_>>(),
        })
    );
    Ok(())
}

/// Lists each default in `changes` that changed after the old pin `old` up to `own`, with the
/// file's value, then completes the settings file. The values are read before the missing keys are
/// added, so a key the file lacked shows no value rather than the new default just written.
fn report(
    root: &Path,
    layer: Layer,
    old: Option<&str>,
    own: &str,
    changes: &[settings::DefaultChange],
) -> Result<(settings::Completed, Vec<settings::Changed>)> {
    let changed = match old {
        Some(old) => settings::defaults_changed(changes, &manifest::document_read(root)?, old, own),
        None => Vec::new(),
    };
    Ok((settings::file_complete(root, layer)?, changed))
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
        assert!(text.contains("\nsessions = 3\n"), "{text}");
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
