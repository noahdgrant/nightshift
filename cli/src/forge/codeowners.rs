//! `CODEOWNERS`, the file that gives paths of a repository an owner. A person merges a change to a
//! path that has one, whoever the owner is. The file is looked for, and its lines matched, as GitHub
//! does it: https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/about-code-owners.
//! GitHub skips a line it cannot read, which would free the paths the line was to hold. Here such a
//! line holds every change instead.

use std::path::Path;

use anyhow::Result;

use crate::vcs::{Committed, FileKind, Vcs};

pub const NAME: &str = "CODEOWNERS";

/// Where the file may be, in the order it is looked for. The first one there is the only one read.
pub const PLACES: [&str; 3] = [".github/CODEOWNERS", "CODEOWNERS", "docs/CODEOWNERS"];

/// The file must be smaller than this, which is 3 MB, for GitHub to load it.
const TOO_LARGE: usize = 3_000_000;

/// What the repository says a person must merge.
#[derive(Debug, PartialEq, Eq)]
pub enum Owners {
    /// There is no file, so a person merges every change.
    Missing,
    /// The file, or a line of it, cannot be read, so a person merges every change.
    Unreadable { why: String },
    Read {
        place: &'static str,
        rules: Vec<Rule>,
    },
}

/// One line of the file that is not a comment.
#[derive(Debug, PartialEq, Eq)]
pub struct Rule {
    /// The 1-based number of the line.
    line: usize,
    /// The pattern as it is written.
    text: String,
    pattern: Pattern,
    has_owner: bool,
}

/// What `commit` has at `file`, for a commit the workspace or checkout at `dir` can read.
pub fn committed_get(vcs: &dyn Vcs, dir: &Path, commit: &str, file: &str) -> Result<Committed> {
    Ok(match vcs.workspace_file_kind(dir, commit, file)? {
        FileKind::Missing => Committed::Missing,
        FileKind::Plain => {
            let text = vcs.workspace_file_read(dir, commit, file)?;
            text.map_or(Committed::Missing, Committed::Plain)
        }
        FileKind::Other => Committed::Other,
    })
}

/// The owners in `commit`, which the workspace or checkout at `dir` can read.
pub fn read(vcs: &dyn Vcs, dir: &Path, commit: &str) -> Result<Owners> {
    let found = PLACES.map(|place| committed_get(vcs, dir, commit, place));
    let [first, second, third] = found;
    Ok(of([first?, second?, third?]))
}

/// The owners when a commit has `found` at each of [`PLACES`].
pub fn of(found: [Committed; 3]) -> Owners {
    for (place, found) in PLACES.into_iter().zip(found) {
        match found {
            Committed::Missing => {}
            Committed::Plain(text) => return parse(place, &text),
            Committed::Other => {
                return Owners::Unreadable {
                    why: format!("{place} is not a plain file"),
                }
            }
        }
    }
    Owners::Missing
}

/// The owners in `text`, the file at `place`.
pub fn parse(place: &'static str, text: &str) -> Owners {
    if text.len() >= TOO_LARGE {
        return Owners::Unreadable {
            why: format!("{place} is not under 3 MB"),
        };
    }
    // GitHub may take one for the end of a line or not, and what follows it is held or lost with that.
    if text.replace("\r\n", "\n").contains('\r') {
        return Owners::Unreadable {
            why: format!("{place} has a carriage return that no line feed follows"),
        };
    }
    let mut rules = Vec::new();
    for (index, content) in text.lines().enumerate() {
        let line = index + 1;
        match rule_parse(line, content) {
            Ok(rule) => rules.extend(rule),
            Err(why) => {
                return Owners::Unreadable {
                    why: format!("line {line} of {place} cannot be read: {why}"),
                }
            }
        }
    }
    Owners::Read { place, rules }
}

impl Owners {
    /// Why a person must merge a change to `files`, whose paths are relative to the repository's
    /// top: one sentence for each file that has an owner, or one for all of them when the file that
    /// names the owners is missing or cannot be read. Empty when nobody has to.
    pub fn holds(&self, files: &[String]) -> Vec<String> {
        let so = match self {
            Owners::Missing => {
                "so a person merges every change; `ns init --factory` writes a first one"
            }
            Owners::Unreadable { .. } => "so a person merges every change",
            Owners::Read { .. } => "so a person merges it",
        };
        let reasons = self.reasons(files).into_iter();
        reasons.map(|why| format!("{why}, {so}")).collect()
    }

    /// What makes `files` a person's to decide on, before a merge as well as at one: what
    /// [`Owners::holds`] says, without the merge.
    pub fn reasons(&self, files: &[String]) -> Vec<String> {
        match self {
            Owners::Missing => vec![format!("the base branch has no {NAME} file")],
            Owners::Unreadable { why } => vec![why.clone()],
            Owners::Read { place, rules } => files
                .iter()
                .filter_map(|file| reason_find(place, rules, file))
                .collect(),
        }
    }
}

/// Why a change to `file` is a person's to decide on: the last rule that matches it names an owner.
fn reason_find(place: &str, rules: &[Rule], file: &str) -> Option<String> {
    let last = rules.iter().rev().find(|r| r.pattern.matches(file));
    if let Some(rule) = last.filter(|r| r.has_owner) {
        return Some(format!(
            "{file} has an owner in {place} (line {}: {})",
            rule.line, rule.text
        ));
    }
    // Whatever the rules say of it: a unit could otherwise free every path, also by adding the file
    // in a place that is looked in first.
    PLACES
        .contains(&file)
        .then(|| format!("{file} says what a person must merge"))
}

/// The rule in `content`, the text of line `line`, or `None` when it is empty or a comment. The
/// error says why the line cannot be read.
fn rule_parse(line: usize, content: &str) -> Result<Option<Rule>, String> {
    let content = content.trim_matches([' ', '\t']);
    if content.is_empty() || content.starts_with('#') {
        return Ok(None);
    }
    let mut pattern = String::new();
    let mut chars = content.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => break,
            '\\' if chars.as_str().starts_with(' ') => {
                pattern.push(' ');
                chars.next();
            }
            '\\' => return Err("`\\` may only stand before a space".into()),
            '[' | ']' | '!' | '#' if c != '!' || pattern.is_empty() => {
                return Err(format!("`{c}` is not allowed there in a pattern"))
            }
            // GitHub reads these as plain text, though who writes them means a choice.
            '{' | '}' => {
                return Err(format!(
                    "`{c}` is no choice in a pattern; write a line for each name"
                ))
            }
            // U+FFFD stands for bytes that are not UTF-8, and U+FEFF is a byte order mark.
            '\u{fffd}' | '\u{feff}' => return Err("it is not plain UTF-8 text".into()),
            c if c.is_whitespace() || c.is_control() || is_invisible(c) => {
                return Err("the pattern holds a character that cannot be seen".into())
            }
            c => pattern.push(c),
        }
    }
    let text = pattern.clone();
    let pattern = Pattern::parse(&pattern)?;
    let mut has_owner = false;
    for owner in chars
        .as_str()
        .split([' ', '\t'])
        .filter(|word| !word.is_empty())
        .take_while(|word| !word.starts_with('#'))
    {
        if !is_owner(owner) {
            return Err(format!("`{owner}` is not an owner"));
        }
        has_owner = true;
    }
    Ok(Some(Rule {
        line,
        text,
        pattern,
        has_owner,
    }))
}

/// The pattern `text`, written as a line of the file would and with no owner after it, for a setting
/// that names paths in the same way. The error says why it cannot be read.
pub fn pattern_read(text: &str) -> Result<Pattern, String> {
    match rule_parse(1, text)? {
        None => Err("it names no path".into()),
        Some(rule) if rule.has_owner => Err("a path here holds no owner".into()),
        Some(rule) => Ok(rule.pattern),
    }
}

/// Whether `c` is one of the characters Unicode says to show nothing for, such as a zero width space.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{ffa0}'
        | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
        | '\u{e0000}'..='\u{e0fff}')
}

/// Whether `word` has the shape of an owner: `@user`, `@org/team` or an email address.
fn is_owner(word: &str) -> bool {
    let name = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    match word.split_once('@') {
        Some(("", owner)) => match owner.split_once('/') {
            Some((org, team)) => name(org) && name(team),
            None => name(owner),
        },
        Some((user, domain)) => {
            name(domain)
                && user
                    .chars()
                    .all(|c| c.is_ascii_graphic() && !"#,;<>()\"\\".contains(c))
        }
        None => false,
    }
}

/// A pattern of the file, which is a gitignore pattern with less allowed in it.
#[derive(Debug, PartialEq, Eq)]
pub struct Pattern {
    parts: Vec<Part>,
    end: End,
}

/// What one part of a pattern, between two slashes, matches.
#[derive(Debug, PartialEq, Eq)]
enum Part {
    /// `**`: any number of directories, also none.
    Directories,
    /// One name, in which `*` is any text and `?` any one character.
    Name(String),
}

/// What may follow, in a path, what the parts of a pattern matched.
#[derive(Debug, PartialEq, Eq)]
enum End {
    /// Nothing: `docs/*` matches no file further down.
    Nothing,
    /// Something must: the parts name a directory.
    Something,
    /// Either: the parts name a file, or a directory with all it holds.
    Anything,
}

impl Pattern {
    fn parse(text: &str) -> Result<Pattern, String> {
        if text.contains("***") {
            return Err("a pattern holds no `***`".into());
        }
        let rooted = text.strip_prefix('/');
        let directory = text.strip_suffix('/').is_some();
        let inner = rooted.unwrap_or(text);
        let inner = inner.strip_suffix('/').unwrap_or(inner);
        let names: Vec<&str> = inner.split('/').collect();
        if names.iter().any(|name| ["", ".", ".."].contains(name)) {
            return Err(format!("`{text}` matches no path"));
        }
        let mut parts: Vec<Part> = names
            .iter()
            .map(|name| match *name {
                "**" => Part::Directories,
                name => Part::Name(name.to_string()),
            })
            .collect();
        if rooted.is_none() && names.len() == 1 {
            parts.insert(0, Part::Directories);
        }
        let end = match (names.last(), directory) {
            (Some(&"**"), true) => return Err("a pattern does not end in `**/`".into()),
            (Some(&"**"), false) => {
                parts.pop();
                End::Something
            }
            (_, true) => End::Something,
            (Some(&"*"), false) => End::Nothing,
            (_, false) => End::Anything,
        };
        Ok(Pattern { parts, end })
    }

    pub fn matches(&self, file: &str) -> bool {
        let names: Vec<&str> = file.split('/').collect();
        parts_match(&self.parts, &self.end, &names)
    }

    /// Whether the pattern matches every path in the directory `dir`, at any depth.
    fn covers(&self, dir: &[&str]) -> bool {
        let parts = match (self.parts.as_slice(), &self.end) {
            // Any one name at any depth, as `*` alone or `docs/**/*`, is every path.
            ([parts @ .., Part::Directories, Part::Name(name)], End::Nothing) if name == "*" => {
                parts
            }
            (_, End::Nothing) => return false,
            (parts, End::Something | End::Anything) => parts,
        };
        // It matches `dir` or a directory above it as a whole.
        (0..=dir.len()).any(|depth| parts_match(parts, &End::Nothing, &dir[..depth]))
    }

    /// Whether some path in the directory `dir` could match the pattern.
    fn reaches(&self, dir: &[&str]) -> bool {
        parts_reach(&self.parts, &self.end, dir)
    }
}

fn parts_reach(parts: &[Part], end: &End, dir: &[&str]) -> bool {
    match (parts.split_first(), dir.split_first()) {
        // `/*` can match `dir` itself, and then no path in it.
        (None, _) => *end != End::Nothing,
        (Some(_), None) | (Some((Part::Directories, _)), Some(_)) => true,
        (Some((Part::Name(pattern), rest)), Some((name, below))) => {
            name_matches(
                &pattern.chars().collect::<Vec<_>>(),
                &name.chars().collect::<Vec<_>>(),
            ) && parts_reach(rest, end, below)
        }
    }
}

fn parts_match(parts: &[Part], end: &End, names: &[&str]) -> bool {
    match parts.split_first() {
        None => match end {
            End::Nothing => names.is_empty(),
            End::Something => !names.is_empty(),
            End::Anything => true,
        },
        Some((Part::Directories, rest)) => {
            (0..=names.len()).any(|skipped| parts_match(rest, end, &names[skipped..]))
        }
        Some((Part::Name(pattern), rest)) => names.split_first().is_some_and(|(name, below)| {
            name_matches(
                &pattern.chars().collect::<Vec<_>>(),
                &name.chars().collect::<Vec<_>>(),
            ) && parts_match(rest, end, below)
        }),
    }
}

fn name_matches(pattern: &[char], name: &[char]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some(('*', rest)) => (0..=name.len()).any(|skipped| name_matches(rest, &name[skipped..])),
        Some((c, rest)) => name
            .split_first()
            .is_some_and(|(n, left)| (*c == '?' || c == n) && name_matches(rest, left)),
    }
}

/// What the first version of the file gives an owner, whatever the repository holds: what decides
/// that a change passes, and what a session acts on.
const FIRST: [&str; 14] = [
    "/.github/",
    "/.nightshift/",
    ".claude/",
    "AGENTS.md",
    "CLAUDE.md",
    "REVIEW.md",
    NAME,
    "/docs/CODING_STANDARDS.md",
    "/docs/agents/how-to-run.md",
    "/docs/agents/deploy.md",
    "/docs/policies/",
    ".betterleaksignore",
    ".gitleaksignore",
    "osv-scanner.toml",
];

/// The first version of the file, in which `owner` owns [`FIRST`] and `scripts`, the files that the
/// checks command runs.
pub fn first_version(owner: &str, scripts: &[String]) -> String {
    let mut text = String::from(
        "# What a person must merge: `ns` leaves a change to a path that has an owner here for a person.
# The last line that matches a path wins, and a line with no owner frees its paths. Who the owner
# is does not matter to `ns`. It reads this file on the base branch.

# What decides that a change passes, and what a session acts on.
",
    );
    for pattern in FIRST {
        text.push_str(&format!("{pattern} @{owner}\n"));
    }
    text.push_str(
        "\n# What `.nightshift/check` runs. Add the scripts these call, or a unit can loosen its own checks.\n",
    );
    for script in scripts {
        text.push_str(&format!("/{} @{owner}\n", script.replace(' ', "\\ ")));
    }
    text
}

/// What the file `text` at `place` leaves without an owner of [`FIRST`], of `scripts` and of the
/// files of `tracked` that [`FIRST`] matches. A directory is left out only when every path that could
/// be in it has an owner, not only the files there now.
pub fn first_unowned(
    place: &'static str,
    text: &str,
    scripts: &[String],
    tracked: &[String],
) -> Vec<String> {
    // One that cannot be read holds every change.
    let owners = parse(place, text);
    let Owners::Read { rules, .. } = &owners else {
        return Vec::new();
    };
    let is_free = |file: &str| owners.holds(&[file.to_string()]).is_empty();
    let mut free = Vec::new();
    for first in FIRST {
        let path = first.trim_start_matches('/');
        let whole = match path.strip_suffix('/') {
            Some(dir) => !directory_owned(rules, dir),
            None => is_free(path),
        };
        if whole {
            free.push(path.to_string());
            continue;
        }
        let pattern = Pattern::parse(first).expect("a pattern of FIRST can be read");
        let deeper = tracked.iter().filter(|f| pattern.matches(f) && is_free(f));
        free.extend(deeper.cloned());
    }
    free.extend(scripts.iter().filter(|s| is_free(s)).cloned());
    free
}

/// Whether every path that could be in `dir` has an owner: a line with one covers the directory, and
/// no line after it that has none could match a path in it.
fn directory_owned(rules: &[Rule], dir: &str) -> bool {
    let names: Vec<&str> = dir.split('/').collect();
    rules
        .iter()
        .rev()
        .take_while(|r| r.has_owner || !r.pattern.reaches(&names))
        .any(|r| r.has_owner && r.pattern.covers(&names))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACE: &str = PLACES[0];

    fn held(text: &str, file: &str) -> bool {
        let owners = parse(PLACE, text);
        assert!(matches!(owners, Owners::Read { .. }), "{text}: {owners:?}");
        !owners.holds(&[file.to_string()]).is_empty()
    }

    fn why_unreadable(text: &str) -> String {
        match parse(PLACE, text) {
            Owners::Unreadable { why } => why,
            other => panic!("{text:?} was read: {other:?}"),
        }
    }

    /// The example file of GitHub's page, up to where it sets `/apps/` a first time.
    const EXAMPLE: &str = "\
# This is a comment.
*       @global-owner1 @global-owner2
*.js    @js-owner #This is an inline comment.
*.go docs@example.com
*.txt @octo-org/octocats
/build/logs/ @doctocat
docs/* docs@example.com
apps/ @octocat
/docs/ @doctocat
/scripts/ @doctocat @octocat
**/logs @octocat
/apps/ @octocat
/apps/github
";

    fn line_of(text: &str, file: &str) -> Option<usize> {
        let Owners::Read { rules, .. } = parse(PLACE, text) else {
            panic!("{text} was not read")
        };
        let rule = rules.iter().rev().find(|r| r.pattern.matches(file))?;
        Some(rule.line)
    }

    #[test]
    fn the_example_of_the_page_matches_as_the_page_says() {
        for (file, line) in [
            ("README.md", 2),
            ("src/deep/x.rs", 2),
            ("a.js", 3),
            ("src/deep/a.js", 3),
            ("cmd/main.go", 4),
            ("notes.txt", 5),
            ("sub/build/x", 2),
            ("sub/apps/x", 8),
            ("sub/apps/deep/x", 8),
            ("docs/getting-started.md", 9),
            ("docs/build-app/troubleshooting.md", 9),
            ("sub/docs/x.md", 2),
            ("scripts/deep/x.js", 10),
            ("sub/scripts/x", 2),
            ("build/logs/x", 11),
            ("scripts/logs/x", 11),
            ("deeply/nested/logs/x/y", 11),
            ("logs", 11),
            ("apps/x", 12),
            ("apps/github/x", 13),
            ("apps/github", 13),
        ] {
            assert_eq!(line_of(EXAMPLE, file), Some(line), "{file}");
        }
        assert!(!held(EXAMPLE, "apps/github/x"));
        assert!(held(EXAMPLE, "apps/x"));
        // The page's other version of the last line, where the directory has its own owner.
        let owned = EXAMPLE.replace("/apps/github\n", "/apps/github @doctocat\n");
        assert!(held(&owned, "apps/github/x"));
    }

    #[test]
    fn a_pattern_matches_what_the_page_and_gitignore_say() {
        for (pattern, matched, not) in [
            ("*", &["a", ".env", "a/b/c"][..], &[][..]),
            ("**", &["a", "a/b"], &[]),
            ("/*", &["a"], &["a/b"]),
            ("*.js", &["a.js", "x/a.js", "x.js/y"], &["a.jsx", "A.JS"]),
            (
                "/build/logs/",
                &["build/logs/a", "build/logs/a/b"],
                &["build/logs", "x/build/logs/a"],
            ),
            (
                "docs/*",
                &["docs/a.md"],
                &["docs/a/b.md", "x/docs/a.md", "docs"],
            ),
            ("docs/*/", &["docs/a/b", "docs/a/b/c"], &["docs/a"]),
            ("docs/**", &["docs/a", "docs/a/b"], &["docs", "x/docs/a"]),
            (
                "apps/",
                &["apps/a", "x/apps/a/b"],
                &["apps", "x/apps", "myapps/a"],
            ),
            (
                "**/logs",
                &["logs", "build/logs/a", "deeply/nested/logs"],
                &["logs2", "mylogs/a"],
            ),
            (
                "/a/**/z",
                &["a/z", "a/b/z", "a/b/c/z/y"],
                &["a/zz", "b/a/z"],
            ),
            (
                "/apps/github",
                &["apps/github", "apps/github/a"],
                &["apps/github2", "x/apps/github"],
            ),
            ("a/b", &["a/b", "a/b/c"], &["x/a/b"]),
            (
                "AGENTS.md",
                &["AGENTS.md", "x/AGENTS.md"],
                &["agents.md", "AGENTS.md.bak"],
            ),
            ("f?o", &["foo", "féo"], &["fo", "f/o"]),
            ("foo**bar", &["fooxbar"], &["foo/bar"]),
            (r"/a\ b/", &["a b/c"], &["a/c"]),
        ] {
            let text = format!("{pattern} @me\n");
            for file in matched {
                assert!(held(&text, file), "{pattern} does not match {file}");
            }
            for file in not {
                assert!(!held(&text, file), "{pattern} matches {file}");
            }
        }
    }

    #[test]
    fn the_last_line_that_matches_wins_and_one_with_no_owner_frees_the_path() {
        let text = "* @me\n/docs/  # anyone\n/docs/keep.md\t@me\r\n";
        assert!(held(text, "src/a"));
        assert!(!held(text, "docs/a"));
        assert!(held(text, "docs/keep.md"));
        assert!(held("/docs/\n* @me\n", "docs/a"));
        // The page: with one owner a line, the last mentioned one counts.
        assert!(!held("/a @me\n/a\n", "a"));
    }

    #[test]
    fn a_line_that_cannot_be_read_holds_every_change_and_is_named() {
        for bad in [
            // What the page says does not work.
            r"\#file @me",
            "!keep.md @me",
            "[ab].rs @me",
            // An owner that is none, which would be skipped and leave the line before it in force.
            "/scripts/ me",
            "/scripts/ @",
            "/scripts/ @org/",
            "/scripts/ @me#comment",
            "/my dir/ @me",
            "@me /scripts/",
            // A pattern that matches nothing, though its author meant something.
            "/ @me",
            "./scripts @me",
            "../x @me",
            "a//b @me",
            "***/a @me",
            "a/**/ @me",
            r"a\*b @me",
            "*.{js,ts} @me",
            "a} @me",
            "a\u{200b} @me",
            "\u{2060}/a @me",
            "a#b @me",
            "a\u{a0}@me",
            "\u{feff}* @me",
            "a\u{fffd}b @me",
        ] {
            let why = why_unreadable(&format!("# x\n{bad}\n"));
            assert!(why.starts_with("line 2 of .github/CODEOWNERS"), "{why}");
            let owners = parse(PLACE, &format!("# x\n{bad}\n"));
            let holds = owners.holds(&["any".into(), "other".into()]);
            assert_eq!(holds.len(), 1, "{bad}");
            assert!(holds[0].ends_with("so a person merges every change"));
        }
    }

    #[test]
    fn a_file_of_3_mb_is_not_read() {
        let text = "#".repeat(TOO_LARGE - 1);
        assert!(matches!(parse(PLACE, &text), Owners::Read { .. }));
        assert!(why_unreadable(&format!("{text}#")).contains("3 MB"));
    }

    #[test]
    fn a_carriage_return_alone_is_not_taken_for_text_of_the_line() {
        for text in ["# c\r* @a\r", "* @a\r", "# c\r\n# d\r*\r\n"] {
            assert!(why_unreadable(text).contains("carriage return"), "{text:?}");
        }
        assert!(held("# c\r\n* @a\r\n", "x"));
    }

    #[test]
    fn with_no_file_every_change_is_held() {
        assert_eq!(
            Owners::Missing.holds(&["a".into(), "b".into()]),
            ["the base branch has no CODEOWNERS file, so a person merges every change; `ns init --factory` writes a first one"]
        );
    }

    #[test]
    fn the_file_itself_is_held_wherever_it_could_be_read_from() {
        for place in PLACES {
            assert!(held("*\n", place), "{place}");
        }
        assert!(!held("*\n", "sub/CODEOWNERS"));
    }

    #[test]
    fn a_hold_names_the_file_the_line_and_the_pattern() {
        let owners = parse(PLACE, "# x\n*.txt @me\n");
        assert_eq!(
            owners.holds(&["a.rs".into(), "b/c.txt".into()]),
            ["b/c.txt has an owner in .github/CODEOWNERS (line 2: *.txt), so a person merges it"]
        );
    }

    #[test]
    fn the_first_version_holds_what_decides_that_a_change_passes() {
        let text = first_version("me", &["scripts/ci.sh".into(), "a b.sh".into()]);
        for file in [
            ".github/workflows/ci.yml",
            ".github/CODEOWNERS",
            ".claude/settings.json",
            ".nightshift/check",
            ".nightshift/nightshift.toml",
            "scripts/ci.sh",
            "a b.sh",
            "AGENTS.md",
            "CLAUDE.md",
            "sub/CLAUDE.md",
            "REVIEW.md",
            "CODEOWNERS",
            "docs/CODEOWNERS",
            "docs/CODING_STANDARDS.md",
            "docs/agents/how-to-run.md",
            "docs/agents/deploy.md",
            "docs/policies/privacy.md",
            ".betterleaksignore",
            "cli/osv-scanner.toml",
        ] {
            assert!(held(&text, file), "{file}");
        }
        assert!(!held(&text, "src/main.rs"));
        assert!(first_unowned(PLACE, &text, &["scripts/ci.sh".into()], &[]).is_empty());
    }

    #[test]
    fn what_an_existing_file_leaves_free_is_listed() {
        let text = "/.github/ @me\n*.md @me\n";
        let free = first_unowned(PLACE, text, &["check.sh".into()], &[]);
        assert!(free.contains(&".nightshift/".to_string()), "{free:?}");
        assert!(free.contains(&"check.sh".to_string()), "{free:?}");
        assert!(!free.contains(&".github/".to_string()), "{free:?}");
        assert!(!free.contains(&"REVIEW.md".to_string()), "{free:?}");
        assert!(first_unowned(PLACE, "* @me\n", &[], &[]).is_empty());
    }

    #[test]
    fn a_directory_is_owned_only_when_every_path_that_could_be_in_it_is() {
        let probes = [
            ".github/x",
            ".github/ci.yml",
            ".github/workflows/ci.yml",
            ".github/actions/setup/action.yml",
            ".github/a/b/c/d/e.md",
        ];
        for (text, owned) in [
            ("/.github/ @me", true),
            (".github @me", true),
            (".github/** @me", true),
            ("/.github/**/* @me", true),
            ("* @me", true),
            ("** @me", true),
            ("/* @me", false),
            ("/*/ @me", true),
            ("/.git*/ @me", true),
            ("/.github/ @me\n/docs/\n/.github2/\n/.github", false),
            ("/.github/ @me\n/docs/\n/.github2/", true),
            ("/.github/* @me", false),
            ("/.github/* @me\n/.github/*/* @me", false),
            (
                "/.github/* @me\n/.github/*/* @me\n/.github/*/*/* @me",
                false,
            ),
            ("/.github/workflows/ @me", false),
            ("*.yml @me", false),
            ("/.github/ @me\n*.md", false),
            ("/.github/ @me\n/.github/a/b/", false),
            ("/.github @me\n/*", true),
            ("/.github @me\n/.github/*", false),
            ("*.md\n/.github/ @me", true),
            ("", false),
        ] {
            let free = first_unowned(PLACE, text, &[], &[]);
            assert_eq!(!free.contains(&".github/".into()), owned, "{text}");
            // Paths made up at several depths: a directory that counts as owned holds each.
            if owned {
                assert!(probes.iter().all(|file| held(text, file)), "{text}");
            } else {
                assert!(probes.iter().any(|file| !held(text, file)), "{text}");
            }
        }
    }

    #[test]
    fn a_tracked_file_deeper_down_that_is_free_is_named() {
        let tracked = [
            "sub/AGENTS.md".to_string(),
            "sub/.claude/settings.json".into(),
            "src/a.rs".into(),
        ];
        let text = "* @me\n/sub/\n";
        assert_eq!(
            first_unowned(PLACE, text, &[], &tracked),
            [tracked[1].clone(), tracked[0].clone()]
        );
        assert!(first_unowned(PLACE, "* @me\n", &[], &tracked).is_empty());
    }

    /// Every path the repository holds for a person: a change that frees one must show here.
    #[test]
    fn this_repository_holds_what_judges_a_unit_for_a_person() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let text = std::fs::read_to_string(root.join(PLACE)).unwrap();
        for file in [
            ".betterleaksignore",
            ".claude/settings.json",
            ".githooks/pre-push",
            ".github/CODEOWNERS",
            ".github/workflows/ci.yml",
            ".nightshift/check",
            ".nightshift/nightshift.toml",
            ".release-please-manifest.json",
            "AGENTS.md",
            "CLAUDE.md",
            "REVIEW.md",
            "cli/osv-scanner.toml",
            "cli/prompts/ns-sdlc-build.md",
            "cli/src/approvals.rs",
            "cli/src/commands/hook.rs",
            "cli/src/containment.rs",
            "cli/src/forge/codeowners.rs",
            "cli/src/harness/claude/tool_merge.rs",
            "cli/src/plan_risk.rs",
            "cli/src/record_approval.rs",
            "cli/src/states/base.rs",
            "cli/src/states/passed.rs",
            "cli/src/states/risk.rs",
            "cli/src/states/ship.rs",
            "cli/src/supervise.rs",
            "cli/src/vcs/git.rs",
            "docs/CODING_STANDARDS.md",
            "docs/agents/how-to-run.md",
            "docs/agents/deploy.md",
            "docs/policies/privacy.md",
            "release-please-config.json",
            "rust-toolchain.toml",
            "scripts/ci-local.sh",
            "skills/ns-sdlc-review/SKILL.md",
        ] {
            assert!(held(&text, file), "{file}");
        }
        assert!(!held(&text, "cli/src/main.rs"));
        assert!(first_unowned(PLACE, &text, &["scripts/ci-local.sh".into()], &[]).is_empty());
    }
}
