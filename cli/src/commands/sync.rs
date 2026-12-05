use anyhow::Result;
use clap::Args as ClapArgs;
use serde_json::json;

use crate::{harness, manifest, supervise, sync, vcs};

#[derive(ClapArgs)]
pub struct Args {}

/// Writes the skills of this `ns` where the harnesses of the checkout it is run in find them, and
/// makes their settings hold this version's hooks for a session that supervises `ns`, or none when
/// `[supervise] hooks` turns them off. Run again, it changes only what differs. In a unit's own
/// session, which runs it from the committed SessionStart hook, the settings are left as committed:
/// a change there would be an uncommitted change in the unit's workspace.
pub fn run(_args: Args) -> Result<()> {
    let top = vcs::get().workspace_find(&std::env::current_dir()?)?;
    let pin = manifest::pin_read(&top)?;
    let synced = sync::run(&top, &pin.harness)?;
    let report: Vec<_> = synced
        .iter()
        .map(|s| {
            json!({ "harness": s.harness.name(), "dir": s.dir, "written": s.written, "removed": s.removed })
        })
        .collect();
    let installed = if std::env::var_os(harness::SESSION_ENV).is_some() {
        Vec::new()
    } else {
        supervise::install(&top, &pin.harness)?
    };
    let hooks: Vec<_> = installed
        .iter()
        .map(|i| json!({ "harness": i.harness.name(), "written": i.written }))
        .collect();
    println!("{}", json!({ "synced": report, "hooks": hooks }));
    Ok(())
}
