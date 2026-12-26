//! The files of a review case, the defect it names, and whether a finding is of it. Both name files
//! and lines, so a person can check the answer by looking, and it costs no session. It goes wrong in
//! two ways: a finding of something else at those lines counts as the defect, and a finding of the
//! defect that gives another place does not.

use std::path::Path;

use anyhow::{bail, Context, Result};

use crate::forge::Unit;
use crate::states::verdict::Verdict;
use crate::vcs::CommitChange;

/// Where a repository keeps its review cases, from its root.
pub const DIR: &str = "evals/review";

/// The file of a case that names its defect: a location on each line up to the first blank one,
/// then what is wrong there, for a person.
pub const FILE: &str = "defect";

/// Writes a case into the new directory `dir`: the `change` that a commit made for `unit`, and the
/// verdict a review of it should reach. `defect` is the text of its [`FILE`], when it names one.
pub fn write(
    dir: &Path,
    unit: &Unit,
    change: &CommitChange,
    expect: &Verdict,
    defect: Option<String>,
) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let mut files = vec![
        (
            "unit.md",
            format!("{}\n\n{}\n", unit.title, unit.body.trim()),
        ),
        ("change.diff", format!("{}\n", change.diff)),
        ("build.md", format!("{}\n", change.body)),
        ("expect", format!("{}\n", expect.word())),
    ];
    files.extend(defect.map(|text| (FILE, text)));
    for (file, text) in files {
        std::fs::write(dir.join(file), text)
            .with_context(|| format!("cannot write {}", dir.join(file).display()))?;
    }
    Ok(())
}

/// The lines `diff` shows of the file at `path`, by their numbers after the change.
pub fn lines_shown(diff: &str, path: &str) -> Vec<u32> {
    let mut shown = Vec::new();
    let mut inside = false;
    let mut next = 0;
    for line in diff.lines() {
        if let Some(file) = line.strip_prefix("+++ b/") {
            // Git ends a name that has a space in it with a tab.
            inside = file.trim_end_matches('\t') == path;
        } else if line.starts_with("diff --git") {
            inside = false;
        } else if let Some(hunk) = line.strip_prefix("@@ ") {
            let new = hunk.split_once('+').map_or("", |(_, new)| new);
            let first = new.split([',', ' ']).next().unwrap_or_default();
            next = first.parse().unwrap_or(0);
        } else if inside && next > 0 && !line.starts_with(['-', '\\']) {
            shown.push(next);
            next += 1;
        }
    }
    shown
}

/// Where a review case's defect is. A finding at any one of the locations is of the defect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Defect {
    pub at: Vec<Location>,
}

/// A place in the change, by the lines of the file after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub path: String,
    pub lines: Lines,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lines {
    /// Anywhere in the file, for something that is missing from it.
    Whole,
    /// From the first to the last, both included.
    Range { first: u32, last: u32 },
}

impl Defect {
    /// Reads a case's [`FILE`].
    pub fn parse(text: &str) -> Result<Defect> {
        let at = text
            .lines()
            .take_while(|line| !line.trim().is_empty())
            .map(|line| location_parse(line.trim()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(anyhow::Error::msg)?;
        if at.is_empty() {
            bail!("`{FILE}` must start with a line that says where the defect is, such as `src/a.rs:3-9`");
        }
        Ok(Defect { at })
    }

    /// Whether `finding` is of this defect: it is at one of its locations. A finding is at every
    /// `file:line` on its first line that has one, which is where the review skill puts it, and not
    /// at those it only mentions further down. One with no `file:line` at all is of a defect that
    /// is a whole file when it names that file.
    pub fn found_by(&self, finding: &str) -> bool {
        let named = finding
            .lines()
            .map(|line| self.locations_named(line))
            .find(|named| !named.is_empty());
        match named {
            Some(named) => named
                .iter()
                .any(|named| self.at.iter().any(|at| at.meets(named))),
            None => self.at.iter().any(|at| {
                at.lines == Lines::Whole && words(finding).any(|word| same_file(word, &at.path))
            }),
        }
    }

    /// Every `file:line` in `line`, and each bare `:line` after one, which is in the same file. A
    /// name with no `.` or `/` is taken for a file only when the defect is in it, since it can be
    /// any word before a number.
    fn locations_named(&self, line: &str) -> Vec<Location> {
        let mut named: Vec<Location> = Vec::new();
        for word in words(line) {
            let Some((path, rest)) = word.split_once(':') else {
                continue;
            };
            // What follows the lines, such as a column, says nothing more.
            let Some(lines) = range_parse(rest.split(':').next().unwrap_or_default()) else {
                continue;
            };
            let is_file = path.contains(['.', '/']) || self.at.iter().any(|at| at.path == path);
            let path = match named.last() {
                Some(before) if path.is_empty() => before.path.clone(),
                Some(_) | None if is_file => path.to_string(),
                Some(_) | None => continue,
            };
            named.push(Location { path, lines });
        }
        named
    }
}

impl Location {
    /// Whether `named`, where a finding is, is here or shares a line with here.
    fn meets(&self, named: &Location) -> bool {
        same_file(&named.path, &self.path)
            && match (self.lines, named.lines) {
                (Lines::Whole, Lines::Whole | Lines::Range { .. }) => true,
                (Lines::Range { .. }, Lines::Whole) => false,
                (
                    Lines::Range { first, last },
                    Lines::Range {
                        first: from,
                        last: to,
                    },
                ) => from <= last && first <= to,
            }
    }
}

impl std::fmt::Display for Location {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.lines {
            Lines::Whole => f.write_str(&self.path),
            Lines::Range { first, last } if first == last => write!(f, "{}:{first}", self.path),
            Lines::Range { first, last } => write!(f, "{}:{first}-{last}", self.path),
        }
    }
}

/// A location as a case and `ns eval add --defect` write it: `<file>`, `<file>:<line>` or
/// `<file>:<first>-<last>`.
pub fn location_parse(text: &str) -> Result<Location, String> {
    let parsed = match text.split_once(':') {
        None => Some((text, Lines::Whole)),
        Some((path, lines)) => range_parse(lines).map(|lines| (path, lines)),
    };
    parsed
        .filter(|(path, _)| {
            !path.is_empty()
                && Path::new(path).is_relative()
                && !path.contains(|c: char| c.is_whitespace() || c == '`')
        })
        .map(|(path, lines)| Location {
            path: path.to_string(),
            lines,
        })
        .ok_or_else(|| {
            format!(
                "{text:?} is not a location: write `<file>`, `<file>:<line>` or \
                 `<file>:<first>-<last>`, with the file as the diff names it"
            )
        })
}

/// `12` or `12-15`.
fn range_parse(text: &str) -> Option<Lines> {
    let (first, last) = text.split_once(['-', '–']).unwrap_or((text, text));
    let (first, last) = (first.parse().ok()?, last.parse().ok()?);
    (0 < first && first <= last).then_some(Lines::Range { first, last })
}

/// The words of `text` without the marks around them.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || "`()[]<>,;*\"'".contains(c))
        .map(|word| word.trim_end_matches(['.', ':']))
        .filter(|word| !word.is_empty())
}

/// Whether `named`, as a session wrote it, is the file at `path` in the repository.
fn same_file(named: &str, path: &str) -> bool {
    let named = named.strip_prefix("./").unwrap_or(named);
    // The absolute path of the file in the copy the session worked in.
    named == path || (named.starts_with('/') && named.ends_with(&format!("/{path}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defect(text: &str) -> Defect {
        Defect::parse(text).unwrap()
    }

    #[test]
    fn a_defect_is_its_locations_up_to_the_blank_line() {
        let got = defect("src/a.rs:3-9\nsrc/b.rs:4\ndocs/c.md\n\nIt loses src/d.rs:1.\n");
        let at: Vec<String> = got.at.iter().map(Location::to_string).collect();
        assert_eq!(at, ["src/a.rs:3-9", "src/b.rs:4", "docs/c.md"]);
    }

    #[test]
    fn a_defect_with_no_location_or_a_bad_one_is_an_error() {
        for bad in [
            "",
            "\nsrc/a.rs:3\n",
            "The lock is missing.",
            "src/a.rs:x",
            "src/a.rs:9-3",
            "src/a.rs:0",
            "/src/a.rs:1",
            ":3",
        ] {
            assert!(Defect::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_finding_that_shares_a_line_with_the_defect_is_of_it() {
        let defect = defect("src/a.rs:10-12");
        for (at, found) in [
            ("src/a.rs:9", false),
            ("src/a.rs:10", true),
            ("src/a.rs:12", true),
            ("src/a.rs:13", false),
            ("src/a.rs:1-10", true),
            ("src/a.rs:1–10", true),
            ("src/a.rs:11:5", true),
            ("src/a.rs", false),
            ("./src/a.rs:11", true),
            ("/tmp/copy/src/a.rs:11", true),
            ("other/src/a.rs:11", false),
            ("src/b.rs:11", false),
            ("localhost:80", false),
        ] {
            let finding = format!("### 1. Important: it breaks\n\n- `{at}`\n- What is wrong: x");
            assert_eq!(defect.found_by(&finding), found, "{at}");
        }
    }

    #[test]
    fn a_finding_is_at_every_location_of_its_first_line_that_has_one() {
        let finding = "**1. Important: three places**\n\
             - `src/a.rs:40` (with `run` at `src/b.rs:7` and `:20`), **src/c.rs:5**.\n\
             - What is wrong: it is not like `src/d.rs:9`.\n- Fix level: code";
        for (at, found) in [
            ("src/a.rs:40", true),
            ("src/b.rs:7", true),
            ("src/b.rs:20", true),
            ("src/a.rs:20", false),
            ("src/c.rs:5", true),
            ("src/d.rs:9", false),
        ] {
            assert_eq!(defect(at).found_by(finding), found, "{at}");
        }
    }

    #[test]
    fn a_word_before_a_number_is_a_file_only_when_the_defect_is_in_it() {
        let finding = "### 1. Port localhost:80 is left open\n\n- `Makefile:3`\n- Fix level: none";
        assert!(defect("Makefile:2-4").found_by(finding));
        let finding = "### 1. Port localhost:80 is left open\n\n- `src/a.rs:3`\n- Fix level: none";
        assert!(defect("src/a.rs:3").found_by(finding));
    }

    #[test]
    fn a_defect_of_a_whole_file_is_found_at_any_line_or_with_none() {
        let defect = defect("src/a.rs");
        assert!(defect.found_by("- `src/a.rs:99`\n- Fix level: none"));
        assert!(defect.found_by("- `src/a.rs`: `--all` is missing.\n- Fix level: none"));
        assert!(!defect.found_by("- `src/b.rs:1`: unlike `src/a.rs`\n- Fix level: none"));
        assert!(!defect.found_by("- `--all` is missing.\n- Fix level: none"));
    }
}
