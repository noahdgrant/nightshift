//! A place in a file, as an output names it. A mention is matched by file and lines, so a person can
//! check the answer by looking, and it costs no session. It says that the place was named, and not
//! what was said of it.

use std::path::Path;

/// Each line by its number after the change.
pub fn lines_shown(diff: &str, path: &str) -> Vec<u32> {
    let mut shown = Vec::new();
    let mut inside = false;
    let mut next = 0_u32;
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
            next = next.saturating_add(1);
        }
    }
    shown
}

/// `lines` are numbered as in the file after the change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub path: String,
    pub lines: Lines,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lines {
    /// Anywhere in the file, for something that is missing from it.
    Whole,
    Range {
        first: u32,
        last: u32,
    },
}

/// Whether `text` names a line of one of `places`, or the file of one that is a whole file.
pub fn is_named(places: &[Location], text: &str) -> bool {
    let whole = |word: &str| {
        let mut files = places.iter().filter(|place| place.lines == Lines::Whole);
        files.any(|place| same_file(word, &place.path))
    };
    text.lines().any(|line| {
        let named = named_find(places, line);
        named
            .iter()
            .any(|named| places.iter().any(|place| place.meets(named)))
            || words(line).any(whole)
    })
}

/// A bare `:line` after a `file:line` is in the same file.
fn named_find(places: &[Location], line: &str) -> Vec<Location> {
    let mut named: Vec<Location> = Vec::new();
    for word in words(line) {
        let Some((path, rest)) = word.split_once(':') else {
            continue;
        };
        // What follows the lines, such as a column, says nothing more.
        let Some(lines) = range_parse(rest.split(':').next().unwrap_or_default()) else {
            continue;
        };
        let is_file = path.contains(['.', '/']) || places.iter().any(|place| place.path == path);
        let path = match named.last() {
            Some(before) if path.is_empty() => before.path.clone(),
            Some(_) | None if is_file => path.to_string(),
            Some(_) | None => continue,
        };
        named.push(Location { path, lines });
    }
    named
}

impl Location {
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

fn range_parse(text: &str) -> Option<Lines> {
    let (first, last) = text.split_once(['-', '–']).unwrap_or((text, text));
    let (first, last) = (first.parse().ok()?, last.parse().ok()?);
    (0 < first && first <= last).then_some(Lines::Range { first, last })
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || "`()[]<>,;*\"'".contains(c))
        .map(|word| word.trim_end_matches(['.', ':']))
        .filter(|word| !word.is_empty())
}

fn same_file(named: &str, path: &str) -> bool {
    let named = named.strip_prefix("./").unwrap_or(named);
    // The absolute path of the file in the copy the session worked in.
    named == path || (named.starts_with('/') && named.ends_with(&format!("/{path}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(place: &str, text: &str) -> bool {
        is_named(&[location_parse(place).unwrap()], text)
    }

    #[test]
    fn what_is_no_location_is_an_error() {
        for bad in [
            "",
            "The lock is missing.",
            "src/a.rs:x",
            "src/a.rs:9-3",
            "src/a.rs:0",
            "/src/a.rs:1",
            ":3",
        ] {
            assert!(location_parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_place_is_named_by_any_line_it_shares() {
        for (at, is) in [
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
            let text = format!("### 1. Important: it breaks\n\n- `{at}`\n- What is wrong: x");
            assert_eq!(named("src/a.rs:10-12", &text), is, "{at}");
        }
    }

    #[test]
    fn every_place_of_a_text_counts_and_a_bare_line_is_in_the_file_before_it() {
        let text = "- `src/a.rs:40` (with `run` at `src/b.rs:7` and `:20`), **src/c.rs:5**.\n\
             - It is not like `src/d.rs:9`.\n";
        for (at, is) in [
            ("src/a.rs:40", true),
            ("src/b.rs:7", true),
            ("src/b.rs:20", true),
            ("src/a.rs:20", false),
            ("src/c.rs:5", true),
            ("src/d.rs:9", true),
        ] {
            assert_eq!(named(at, text), is, "{at}");
        }
    }

    #[test]
    fn a_word_with_no_dot_is_a_file_only_when_the_place_is_in_it() {
        let text = "Port localhost:80 is left open in `Makefile:3`.";
        assert!(named("Makefile:2-4", text));
        assert!(!named("src/a.rs:80", text));
    }

    #[test]
    fn a_whole_file_is_named_at_any_line_or_with_none() {
        assert!(named("src/a.rs", "- `src/a.rs:99`"));
        assert!(named("src/a.rs", "- `src/a.rs`: `--all` is missing."));
        assert!(!named("src/a.rs", "- `--all` is missing."));
    }

    #[test]
    fn a_hunk_that_starts_at_the_highest_line_shows_that_line() {
        let diff = format!("+++ b/a.rs\n@@ -1 +{} @@\n+a\n+b\n", u32::MAX);
        let shown = lines_shown(&diff, "a.rs");
        assert_eq!(shown.first(), Some(&u32::MAX));
    }
}
