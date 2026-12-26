//! The withheld findings: those of a scan that may be security faults in a repository others can
//! read. A unit there would publish the fault, so each is one file in the `ns` state directory,
//! which only this user can read. The file is all there is: while it is there the finding is known,
//! and deleting it settles it.

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::NaiveDate;

const DIR: &str = "withheld";

/// One such finding.
#[derive(Debug, PartialEq, Eq)]
pub struct Withheld {
    pub path: PathBuf,
    text: String,
}

impl Withheld {
    /// What a session calls it: `withheld-2026-03-10-1`.
    pub fn name(&self) -> &str {
        self.path
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
    }

    pub fn title(&self) -> &str {
        let first = self.text.lines().next().unwrap_or_default();
        first.trim_start_matches('#').trim()
    }
}

/// Every one that is not settled, by name.
pub fn list(state_dir: &Path) -> Result<Vec<Withheld>> {
    let dir = state_dir.join(DIR);
    let read = || -> std::io::Result<Vec<Withheld>> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            // One that is being written has no such name yet.
            if path.extension().is_some_and(|e| e == "md") {
                let text = String::from_utf8_lossy(&std::fs::read(&path)?).into_owned();
                found.push(Withheld { path, text });
            }
        }
        found.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(found)
    };
    match read() {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        found => {
            found.with_context(|| format!("cannot read the withheld findings in {}", dir.display()))
        }
    }
}

/// Keeps a finding of the scan of `date` and returns its file, whole or not at all.
pub fn keep(state_dir: &Path, date: NaiveDate, title: &str, text: &str) -> Result<PathBuf> {
    let dir = state_dir.join(DIR);
    let write = || -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(&dir)?;
        // A temporary file is this user's alone, and keeps that when it gets its name.
        let mut file = tempfile::NamedTempFile::new_in(&dir)?;
        writeln!(file, "# {title}\n\n{text}")?;
        for n in 1.. {
            let path = dir.join(format!("withheld-{date}-{n}.md"));
            match file.persist_noclobber(&path) {
                Ok(_) => return Ok(path),
                Err(e) if e.error.kind() == ErrorKind::AlreadyExists => file = e.file,
                Err(e) => return Err(e.error),
            }
        }
        unreachable!("a number is free")
    };
    write().with_context(|| format!("cannot keep a withheld finding in {}", dir.display()))
}

/// The part of a prompt that shows each of `found` whole, or says that there are none.
pub fn section(found: &[Withheld]) -> String {
    if found.is_empty() {
        return "(none)\n".to_string();
    }
    let shown = found.iter().map(|w| {
        format!(
            "## {}: {}\n",
            w.name(),
            w.text.trim_start_matches('#').trim()
        )
    });
    shown.collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finding_is_known_until_its_file_is_deleted_and_no_file_is_written_over() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(list(dir.path()).unwrap(), []);
        let date = NaiveDate::from_ymd_opt(2026, 3, 10).unwrap();
        let first = keep(dir.path(), date, "fix: one", "The hole.").unwrap();
        let second = keep(dir.path(), date, "fix: two", "Another.").unwrap();
        std::fs::write(dir.path().join(DIR).join(".tmp1"), "half").unwrap();
        let found = list(dir.path()).unwrap();
        let named: Vec<_> = found.iter().map(|w| (w.name(), w.title())).collect();
        assert_eq!(
            named,
            [
                ("withheld-2026-03-10-1", "fix: one"),
                ("withheld-2026-03-10-2", "fix: two")
            ]
        );
        assert_eq!(
            section(&found[..1]),
            "## withheld-2026-03-10-1: fix: one\n\nThe hole.\n"
        );
        std::fs::remove_file(first).unwrap();
        let left: Vec<PathBuf> = list(dir.path())
            .unwrap()
            .into_iter()
            .map(|w| w.path)
            .collect();
        assert_eq!(left, [second]);
    }
}
