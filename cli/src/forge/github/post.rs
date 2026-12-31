use std::path::PathBuf;

use crate::forge::Posted;

pub fn read(words: &[String]) -> Option<Posted> {
    let (first, rest) = words.split_first()?;
    // The splitter ends a command at an unquoted `$(…)`, and what follows it starts the next.
    let after = ["/issues", "/pulls", "/comments", "/reviews"];
    if after.iter().any(|part| first.starts_with(part)) {
        return api_read(&words.iter().map(String::as_str).collect::<Vec<_>>());
    }
    if first.rsplit('/').next() != Some("gh") || super::help_asked(words) {
        return None;
    }
    let mut rest = rest.iter();
    let noun = super::after_options(&mut rest)?;
    if noun == "api" {
        return api_read(&rest.map(String::as_str).collect::<Vec<_>>());
    }
    if !matches!(noun, "issue" | "pr") {
        return None;
    }
    let verb = super::after_options(&mut rest)?;
    let options = match verb {
        "comment" => &Options {
            switches: "ew",
            ..BODY
        },
        "create" | "new" => &Options {
            switches: "defw",
            ..BODY
        },
        "edit" => &BODY,
        "revert" => &Options {
            switches: "d",
            ..BODY
        },
        "review" => &Options {
            switches: "acr",
            ..BODY
        },
        "close" | "reopen" => &Options {
            text: ("comment", 'c'),
            file: None,
            switches: "d",
        },
        _ => return None,
    };
    let rest: Vec<&str> = rest.map(String::as_str).collect();
    let filled = matches!(verb, "create" | "new")
        && rest.iter().any(|word| {
            word.starts_with("--fill") || word.starts_with("-f") || matches!(*word, "-df" | "-wf")
        });
    // The description is then the message of the commits.
    options
        .read(&rest)
        .filter(|posted| verb != "review" || *posted != Posted::Text(String::new()))
        .or_else(|| filled.then(|| Posted::Text(String::new())))
}

struct Options {
    text: (&'static str, char),
    file: Option<(&'static str, char)>,
    /// The short options that take no value.
    switches: &'static str,
}

const BODY: Options = Options {
    text: ("body", 'b'),
    file: Some(("body-file", 'F')),
    switches: "",
};

impl Options {
    fn read(&self, words: &[&str]) -> Option<Posted> {
        words.iter().enumerate().find_map(|(at, word)| {
            let before = at.checked_sub(1).and_then(|before| words.get(before));
            if matches!(before, Some(&("-t" | "--title"))) {
                return None;
            }
            let next = words.get(at.saturating_add(1)).copied();
            if let Some(long) = word.strip_prefix("--") {
                let (name, value) = match long.split_once('=') {
                    Some((name, value)) => (name, Some(value)),
                    None => (long, next),
                };
                if name == self.text.0 {
                    return Some(text_read(value));
                }
                return (name == self.file?.0).then(|| file_read(value));
            }
            let short = word.strip_prefix('-')?;
            let from = short.trim_start_matches(|c| self.switches.contains(c));
            let mut letters = from.chars();
            let letter = letters.next()?;
            let value = match letters.as_str() {
                "" => next,
                joined => Some(joined.strip_prefix('=').unwrap_or(joined)),
            };
            if letter == self.text.1 {
                return Some(text_read(value));
            }
            (letter == self.file?.1).then(|| file_read(value))
        })
    }
}

/// Of a text that the shell replaces a later part of, the start can still be read.
fn text_read(value: Option<&str>) -> Posted {
    match value {
        Some(text) if !text.starts_with(['$', '`']) => Posted::Text(text.to_string()),
        Some(_) | None => Posted::Unseen,
    }
}

fn path_read(value: Option<&str>) -> Option<PathBuf> {
    value
        .filter(|path| *path != "-" && !path.starts_with('~') && !super::expands(path))
        .map(PathBuf::from)
}

fn file_read(value: Option<&str>) -> Posted {
    path_read(value).map_or(Posted::Unseen, Posted::File)
}

fn api_read(words: &[&str]) -> Option<Posted> {
    let graphql = words
        .iter()
        .any(|w| w.rsplit('/').next() == Some("graphql"));
    if !graphql && !words.iter().any(|word| takes_text(word)) {
        return None;
    }
    let mut inline = false;
    for (at, word) in words.iter().enumerate() {
        let Some((option, value)) = api_option_read(word, words.get(at.saturating_add(1)).copied())
        else {
            continue;
        };
        if option == ApiOption::Input && !graphql {
            return Some(path_read(Some(value)).map_or(Posted::Unseen, Posted::JsonFile));
        }
        match value.split_once('=') {
            Some(("body", text)) => {
                return Some(match text.strip_prefix('@') {
                    Some(file) if option == ApiOption::Field => file_read(Some(file)),
                    Some(_) | None => text_read(Some(text)),
                })
            }
            Some((name, _)) => inline |= name.starts_with("comments["),
            None => {}
        }
    }
    // With the colon it is given, and without it only asked for.
    let has = |text: &str| words.iter().any(|w| w.contains(text));
    if graphql && has("mutation") && (has("body:") || has("body :")) {
        return Some(Posted::Unseen);
    }
    // The review that holds them says it for all.
    inline.then(|| Posted::Text(String::new()))
}

#[derive(PartialEq, Eq)]
enum ApiOption {
    /// `@` before its value names a file.
    Field,
    RawField,
    Input,
}

fn api_option_read<'a>(word: &'a str, next: Option<&'a str>) -> Option<(ApiOption, &'a str)> {
    for (name, option) in [
        ("--field", ApiOption::Field),
        ("--raw-field", ApiOption::RawField),
        ("--input", ApiOption::Input),
    ] {
        if word == name {
            return Some((option, next?));
        }
        if let Some(value) = word.strip_prefix(name).and_then(|v| v.strip_prefix('=')) {
            return Some((option, value));
        }
    }
    let short = super::api_short_read(word)?;
    let option = match short.letter {
        'F' => ApiOption::Field,
        'f' => ApiOption::RawField,
        _ => return None,
    };
    match short.joined {
        "" => Some((option, next?)),
        joined => Some((option, joined)),
    }
}

/// Whether `word` is the path of an issue or a pull request, or of what is said on one. One variable
/// may stand for the owner and the repository, and what follows an unquoted `$(…)` is cut off from
/// what stands before it.
fn takes_text(word: &str) -> bool {
    const NO_TEXT: [&str; 5] = [
        "assignees",
        "labels",
        "lock",
        "merge",
        "requested_reviewers",
    ];
    let path = substitutions_shorten(word);
    let path = path.split('?').next().unwrap_or_default();
    let (rooted, path) = match path.split_once("repos/") {
        Some((_, path)) => (true, path),
        None => (false, path),
    };
    let parts: Vec<&str> = path.split('/').collect();
    let of_text = |part: &str| matches!(part, "issues" | "pulls");
    let named = match parts.as_slice() {
        ["", part, ..] => of_text(part) || matches!(*part, "comments" | "reviews"),
        [first, part, ..] if first.starts_with('$') && of_text(part) => true,
        [_, _, part, ..] => rooted && of_text(part),
        _ => false,
    };
    named
        && !path.contains(char::is_whitespace)
        && !parts.last().is_some_and(|last| NO_TEXT.contains(last))
}

/// Leaves a `$` for each substitution, which may hold spaces and slashes of its own.
fn substitutions_shorten(word: &str) -> String {
    let mut short = String::new();
    let mut chars = word.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '`' => {
                chars.by_ref().find(|c| *c == '`');
                short.push('$');
            }
            '$' if chars.next_if_eq(&'(').is_some() => {
                let mut depth = 1_u32;
                chars.by_ref().find(|c| {
                    match c {
                        '(' => depth = depth.saturating_add(1),
                        ')' => depth = depth.saturating_sub(1),
                        _ => {}
                    }
                    depth == 0
                });
                short.push('$');
            }
            c => short.push(c),
        }
    }
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_line(line: &[&str]) -> Option<Posted> {
        read(&line.iter().map(ToString::to_string).collect::<Vec<_>>())
    }

    #[test]
    fn what_a_command_posts_is_read_however_its_options_are_written() {
        let text = |text: &str| Some(Posted::Text(text.into()));
        let comments = "repos/o/r/issues/4/comments";
        for (line, posted) in [
            (
                &["gh", "issue", "comment", "4", "--body", "Hi"][..],
                text("Hi"),
            ),
            (
                &["/usr/bin/gh", "-R", "o/r", "pr", "comment", "-bHi"],
                text("Hi"),
            ),
            (&["gh", "pr", "edit", "4", "--body=Hi"], text("Hi")),
            (&["gh", "pr", "review", "4", "-ab", "Hi"], text("Hi")),
            (&["gh", "pr", "review", "4", "-c", "-b", "Hi"], text("Hi")),
            (&["gh", "pr", "revert", "4", "--body", "Hi"], text("Hi")),
            (&["gh", "issue", "close", "4", "-c", "Hi"], text("Hi")),
            (&["gh", "pr", "new", "-tbug", "-b", "Hi"], text("Hi")),
            (&["gh", "pr", "create", "--fill"], text("")),
            (
                &["gh", "pr", "create", "--fill", "--body", "Hi"],
                text("Hi"),
            ),
            (
                &["gh", "issue", "create", "-F", "a.md"],
                Some(Posted::File("a.md".into())),
            ),
            (
                &["gh", "pr", "create", "--body-file", "-"],
                Some(Posted::Unseen),
            ),
            (
                &["gh", "pr", "create", "--body-file", "$F"],
                Some(Posted::Unseen),
            ),
            (
                &["gh", "pr", "create", "--body", "$BODY"],
                Some(Posted::Unseen),
            ),
            (&["gh", "api", comments, "-f", "body=Hi"], text("Hi")),
            (
                &["gh", "api", comments, "-f", "body=@ann hi"],
                text("@ann hi"),
            ),
            (
                &["gh", "api", comments, "--field=body=@a.md"],
                Some(Posted::File("a.md".into())),
            ),
            (
                &[
                    "gh",
                    "api",
                    "repos/o/r/pulls/4/reviews",
                    "--input",
                    "a.json",
                ],
                Some(Posted::JsonFile("a.json".into())),
            ),
            (
                &[
                    "gh",
                    "api",
                    "repos/o/r/pulls/4/reviews",
                    "-f",
                    "comments[][body]=Hi",
                ],
                text(""),
            ),
            (
                &[
                    "gh",
                    "api",
                    "graphql",
                    "-f",
                    "query=mutation { addComment(input: {body: \"Hi\"}) }",
                ],
                Some(Posted::Unseen),
            ),
            (
                &["gh", "api", "repos/$R/issues/4/comments", "-f", "body=Hi"],
                text("Hi"),
            ),
            (
                &["gh", "api", "repos/$(gh repo view)/pulls", "-f", "body=Hi"],
                text("Hi"),
            ),
            (
                &["/pulls/4/comments/5/replies", "-f", "body=Hi"],
                text("Hi"),
            ),
            (
                &[
                    "gh",
                    "api",
                    "graphql",
                    "-F",
                    "query=@m.graphql",
                    "-f",
                    "body=Hi",
                ],
                text("Hi"),
            ),
            (
                &["gh", "pr", "edit", "4", "--title", "-build", "-b", "Hi"],
                text("Hi"),
            ),
            (&["gh", "pr", "edit", "4", "--title", "-build"], None),
            (
                &["gh", "pr", "review", "4", "--approve", "--body", ""],
                None,
            ),
            (
                &["gh", "api", "repos/o/r/issues/4/labels", "--input", "-"],
                None,
            ),
            (
                &[
                    "gh",
                    "api",
                    "graphql",
                    "-f",
                    "query=mutation { resolveReviewThread { body } }",
                ],
                None,
            ),
            (&["gh", "api", "repos/o/r/releases", "-f", "body=Hi"], None),
            (
                &["gh", "api", "repos/o/issues/releases", "-f", "body=Hi"],
                None,
            ),
            (
                &[
                    "gh",
                    "api",
                    "repos/o/r/contents/issues/a.md",
                    "--input",
                    "-",
                ],
                None,
            ),
            (
                &[
                    "gh",
                    "api",
                    "repos/$R/issues/$(gh pr view -q .n)/comments",
                    "-f",
                    "body=Hi",
                ],
                text("Hi"),
            ),
            (
                &[
                    "gh",
                    "api",
                    "repos/o/r/issues/$(cat a/n)/comments",
                    "-f",
                    "body=Hi",
                ],
                text("Hi"),
            ),
            (
                &[
                    "gh",
                    "api",
                    "repos/`gh repo view`/issues/4/comments",
                    "-f",
                    "body=Hi",
                ],
                text("Hi"),
            ),
            (
                &["gh", "api", "$B/issues/4/comments", "-f", "body=Hi"],
                text("Hi"),
            ),
            (&["/comments", "-f", "body=Hi"], text("Hi")),
            (&["gh", "issue", "edit", "4", "--add-label", "x"], None),
            (&["gh", "pr", "review", "4", "--approve"], None),
            (&["gh", "pr", "close", "4", "-d"], None),
            (&["gh", "pr", "merge", "4", "--body", "Hi"], None),
            (&["gh", "pr", "view", "4", "--json", "body"], None),
            (&["gh", "release", "create", "v1", "-F", "a.md"], None),
            (&["gh", "api", comments], None),
            (
                &["gh", "api", "repos/o/r/issues/4", "-f", "state=closed"],
                None,
            ),
            (
                &["gh", "api", "repos/o/r/pulls/4/merge", "-f", "body=Hi"],
                None,
            ),
            (
                &["gh", "api", "graphql", "-f", "query={ issue { body } }"],
                None,
            ),
            (&["echo", "gh", "issue", "comment", "--body", "Hi"], None),
        ] {
            assert_eq!(read_line(line), posted, "{line:?}");
        }
    }
}
