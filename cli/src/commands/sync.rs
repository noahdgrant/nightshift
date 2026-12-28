use anyhow::Result;
use clap::Args as ClapArgs;
use serde_json::json;

use crate::containment::{place_find, Place};
use crate::{layer, manifest, settings, supervise, sync, vcs};

#[derive(ClapArgs)]
pub struct Args {}

/// Writes the skills of this `ns` where the harnesses of the checkout it is run in find them, and
/// makes their settings hold this version's hooks: those that hold a session to the checks, unless
/// `[check] before_finish` turns them off, and those for a session that supervises `ns`, unless
/// `[supervise] hooks` does, and those that hold a merge that must wait for its checks or for a
/// person, unless both settings are off, and ask before a command the deploy page guards. It adds to
/// `.nightshift/nightshift.toml`, when there is one, the settings it lacks and removes those `ns`
/// no longer reads. Run again, it changes only what differs. A repository with only the framework
/// gets neither those for a session that supervises `ns` nor the factory's settings. In a unit's
/// own session, which runs it from the committed SessionStart hook, the harness settings and
/// `.nightshift/nightshift.toml` are left as committed: a change there would be an uncommitted
/// change in the unit's workspace.
pub fn run(_args: Args) -> Result<()> {
    let top = vcs::get().workspace_find(&std::env::current_dir()?)?;
    let pin = manifest::pin_read(&top)?;
    let synced = sync::run(&top, &pin.harness)?;
    let report: Vec<_> = synced
        .iter()
        .map(|s| {
            json!({ "harness": s.harness.name(), "dir": s.dir, "written": s.written.len(), "removed": s.removed.len() })
        })
        .collect();
    let in_session = place_find() == Place::Session;
    let installed = if in_session {
        Vec::new()
    } else {
        sync::hook_respell(&top, &pin.harness, env!("CARGO_PKG_VERSION"))?;
        supervise::install(&top, &pin.harness)?
    };
    let completed = if in_session || !manifest::file_find(&top).is_file() {
        settings::Completed::default()
    } else {
        settings::file_complete(&top, layer::read(&top)?.layer())?
    };
    let hooks: Vec<_> = installed
        .iter()
        .map(|i| json!({ "harness": i.harness.name(), "written": i.written }))
        .collect();
    println!(
        "{}",
        json!({
            "synced": report,
            "hooks": hooks,
            "settings": { "added": completed.added, "removed": completed.removed },
        })
    );
    Ok(())
}
