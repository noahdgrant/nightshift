//! Removes files that are no longer wanted. A failure stops nothing, but for [`file_gone`].

use std::io::{ErrorKind, Result};
use std::path::Path;

use anyhow::Context;

/// For a file that would do harm where it is. One that is missing is gone.
pub fn file_gone(path: &Path) -> anyhow::Result<()> {
    gone(path, std::fs::remove_file(path))
}

pub fn file_remove(path: &Path) {
    failure_print(file_gone(path));
}

pub fn dir_remove(path: &Path) {
    failure_print(gone(path, std::fs::remove_dir_all(path)));
}

/// For a file that harms nothing where it is. A failure is not printed: the same file is come upon
/// again and again in a night, and would be named each time.
pub fn file_sweep(path: &Path) {
    failure_drop(std::fs::remove_file(path));
}

/// Leaves a directory that still holds something, which is no failure. Any other is not printed,
/// as in [`file_sweep`].
pub fn empty_dir_sweep(path: &Path) {
    failure_drop(std::fs::remove_dir(path));
}

fn gone(path: &Path, removed: Result<()>) -> anyhow::Result<()> {
    match removed {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        removed => removed.with_context(|| format!("cannot remove {}", path.display())),
    }
}

fn failure_print(gone: anyhow::Result<()>) {
    if let Err(e) = gone {
        eprintln!("ns: {e:#}");
    }
}

fn failure_drop(removed: Result<()>) {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "a sweep takes only what harms nothing where it is"
    )]
    let _ = removed;
}
