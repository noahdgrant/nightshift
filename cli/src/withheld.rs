//! The withheld findings: those of a scan that may be security faults in a repository others can
//! read. A unit there would publish the fault, so each is one file in the `ns` state directory,
//! which only this user can read. The file is all there is: while it is there the finding is known,
//! and deleting it settles it.

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::NaiveDate;

use crate::marker;

const DIR: &str = "withheld";

/// What the name of each starts with.
const PREFIX: &str = "withheld-";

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

    /// The file it belongs to and the lines of it that its text names, as [`place_of`] gives them.
    /// `None` when no line can be read: its file alone would stand for every other fault there.
    pub fn place(&self) -> Option<String> {
        place_of(&self.text, marker::scanned_file(&self.text)?)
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
            let path = dir.join(format!("{PREFIX}{date}-{n}.md"));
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

/// Whether `text` holds the name of a withheld finding, or one much like it.
pub fn is_named_in(text: &str) -> bool {
    text.to_ascii_lowercase().contains(PREFIX)
}

/// The part of a prompt that names each of `found` whose place is known, or says that there are none.
/// What a session answers may be filed, so it is told where each is and no word of what it is.
pub fn section(found: &[Withheld]) -> String {
    let known: String = found
        .iter()
        .filter_map(|w| Some(format!("- {}: `{}`\n", w.name(), w.place()?)))
        .collect();
    match known.is_empty() {
        true => "(none)\n".to_string(),
        false => known,
    }
}

/// Where in `file` the words of `text` are about, as `src/a.rs:12-14, 40`: a path and numbers, and
/// nothing else of the text. `None` when it names no line of the file in a form that is read.
pub fn place_of(text: &str, file: &str) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    let name = file.rsplit('/').next().unwrap_or(file);
    let mut paths = vec![file];
    paths.extend((name != file).then_some(name));
    for path in paths {
        for (at, _) in text.match_indices(path) {
            let before = &text[..at];
            let before = before.strip_suffix("./").unwrap_or(before);
            // The end of a longer path is another file.
            let longer = |c: char| c.is_alphanumeric() || matches!(c, '/' | '.' | '-' | '_');
            if !before.ends_with(longer) {
                for line in lines_read(&text[at + path.len()..]) {
                    if !lines.contains(&line) {
                        lines.push(line);
                    }
                }
            }
        }
    }
    (!lines.is_empty()).then(|| format!("{file}:{}", lines.join(", ")))
}

/// The lines at the start of `rest`, what follows a path: `:12-14`, `#L12`, `, line 12`,
/// ` (lines 12, 40 and 77)`, also after the end of the path's backticks. Each is `12` or `12-14`.
fn lines_read(rest: &str) -> Vec<String> {
    let rest = rest.trim_start_matches(['`', '*', '"', '\'']);
    // Straight after the path a number is a line. Further on only a word says so.
    let near = rest.strip_prefix(':').or_else(|| rest.strip_prefix('#'));
    let near = near.filter(|r| number(r).is_some());
    let spaced = || {
        let rest = rest.trim_start_matches([' ', ',', ':', '(']);
        let rest = ["at ", "on ", "in "]
            .iter()
            .find_map(|word| rest.strip_prefix(word))
            .unwrap_or(rest);
        ["lines ", "line ", "Lines ", "Line "]
            .iter()
            .find_map(|word| rest.strip_prefix(word))
    };
    let Some(mut rest) = near.or_else(spaced) else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    while let Some((first, after)) = number(rest) {
        rest = after;
        let to = ["-", "\u{2013}", " to "]
            .iter()
            .find_map(|to| number(rest.strip_prefix(to)?));
        lines.push(match to {
            Some((last, after)) => {
                rest = after;
                format!("{first}-{last}")
            }
            None => first.to_string(),
        });
        let next = [", and ", ", ", ",", " and ", " & "]
            .iter()
            .find_map(|and| rest.strip_prefix(and));
        match next {
            Some(after) => rest = after,
            None => break,
        }
    }
    lines
}

/// The number `text` starts with, as `12` or `L12`, and what follows it.
fn number(text: &str) -> Option<(&str, &str)> {
    let text = text.strip_prefix('L').unwrap_or(text);
    let end = text.bytes().take_while(u8::is_ascii_digit).count();
    (end > 0).then(|| text.split_at(end))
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
        std::fs::remove_file(first).unwrap();
        let left: Vec<PathBuf> = list(dir.path())
            .unwrap()
            .into_iter()
            .map(|w| w.path)
            .collect();
        assert_eq!(left, [second]);
    }

    #[test]
    fn the_lines_of_a_file_are_read_in_the_forms_people_write() {
        for (text, lines) in [
            ("src/app.rs:12-14", "12-14"),
            ("`src/app.rs`:12", "12"),
            ("**`src/app.rs`**: line 12", "12"),
            ("src/app.rs, line 12", "12"),
            ("src/app.rs (lines 12-14)", "12-14"),
            ("`src/app.rs` at lines 12 to 14.", "12-14"),
            ("./src/app.rs:12:5", "12"),
            ("app.rs:12", "12"),
            ("src/app.rs#L12", "12"),
            ("src/app.rs#L12-L14", "12-14"),
            ("src/app.rs:12, 40 and 77", "12, 40, 77"),
            (
                "src/app.rs:12\u{2013}14, lib/src/app.rs:9, src/app.rs:12, src/app.rs:40",
                "12-14, 12, 40",
            ),
        ] {
            let place = place_of(text, "src/app.rs");
            assert_eq!(place, Some(format!("src/app.rs:{lines}")), "{text}");
        }
        for unknown in [
            "",
            "src/app.rs",
            "src/app.rs: 3 callers",
            "src/app.rs has 3 callers",
            "src/app.rs:main",
            "lib/src/app.rs:9 and my-app.rs:9",
            "src/other.rs:9",
        ] {
            assert_eq!(place_of(unknown, "src/app.rs"), None, "{unknown}");
        }
    }

    #[test]
    fn a_session_is_told_where_a_finding_is_and_not_what_it_is() {
        let marked = "<!-- ns:scan src/a.rs -->\n\nA hole";
        let found = |text: String| Withheld {
            path: "withheld-2026-03-10-1.md".into(),
            text: format!("# fix: the hole\n\n{text}\n"),
        };
        let placed = found(format!("{marked} at src/a.rs:12."));
        // A file alone would stand for every fault in it.
        let unplaced = [format!("{marked}."), "A hole at src/a.rs:12.".to_string()].map(found);
        assert_eq!(section(&unplaced), "(none)\n");
        let [one, other] = unplaced;
        assert_eq!(
            section(&[one, placed, other]),
            "- withheld-2026-03-10-1: `src/a.rs:12`\n"
        );
    }
}
