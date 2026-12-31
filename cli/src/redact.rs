//! It knows the usual shapes of a secret and no more, so it is a net under the care of whoever
//! writes the text, not a promise.

pub const REMOVED: &str = "[removed]";

const TOKEN_STARTS: [&str; 21] = [
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "sk-",
    "sk_live_",
    "sk_test_",
    "rk_live_",
    "xoxb-",
    "xoxp-",
    "xoxa-",
    "xoxs-",
    "AKIA",
    "ASIA",
    "AIza",
    "npm_",
    "pypi-",
    "hf_",
];

const TOKEN_REST_MIN: usize = 12;

const SECRET_NAMES: [&str; 12] = [
    "password",
    "passwd",
    "secret",
    "token",
    "api_key",
    "api-key",
    "apikey",
    "access_key",
    "private_key",
    "credential",
    "authorization",
    "db_pass",
];

/// A shorter value would take out words that only happen to match.
const VARIABLE_MIN: usize = 8;

pub fn secrets_of(variables: impl Iterator<Item = (String, String)>) -> Vec<String> {
    let mut values: Vec<String> = variables
        .filter(|(name, value)| is_secret_name(name) && value.len() >= VARIABLE_MIN)
        .map(|(_, value)| value)
        .collect();
    // A value that holds another goes first, or the rest of it would stay.
    values.sort_by_key(|value| std::cmp::Reverse(value.len()));
    values
}

/// The ways a log that escapes its text writes the character a terminal sequence starts with.
const ESCAPES_WRITTEN: [&str; 5] = ["\\u001b", "\\u001B", "\\x1b", "\\x1B", "\\033"];

/// More of them, which other text holds too, as `^[[:alpha:]]` does. Each counts only where a whole
/// colour code follows, or it would take the first letter off a token.
const ESCAPES_AMBIGUOUS: [&str; 4] = ["#033", "\\e", "\\u{1b}", "^["];

/// A `?` stands in the code that hides the cursor. Without a number only the two that `grep` and
/// `git` write count, `m` and `K`.
fn colour_follows(text: &str) -> bool {
    let end = text
        .find(|c: char| !c.is_ascii_digit() && c != ';' && c != '?')
        .unwrap_or(text.len());
    let (numbers, rest) = text.split_at(end);
    rest.starts_with(['m', 'K'])
        || (numbers.contains(|c: char| c.is_ascii_digit())
            && rest.starts_with(|c: char| c.is_ascii_alphabetic()))
}

fn ambiguous_replace(text: &str, written: &str) -> String {
    let start = format!("{written}[");
    let mut parts = text.split(start.as_str());
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        out.push_str(if colour_follows(part) {
            "\u{1b}["
        } else {
            &start
        });
        out.push_str(part);
    }
    out
}

/// A sequence or a control character can stand within a secret or right before it, and hide it.
fn plain(text: &str) -> String {
    let mut text = text.replace("\r\n", "\n").replace('\r', "\n");
    for written in ESCAPES_WRITTEN {
        text = text.replace(&format!("{written}["), "\u{1b}[");
    }
    for written in ESCAPES_AMBIGUOUS {
        text = ambiguous_replace(&text, written);
    }
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        // Looked for once: a line of nothing but starts would else be read again for each.
        let last_end = STRING_ENDS.iter().filter_map(|end| line.rfind(end)).max();
        let mut rest = line;
        while !rest.is_empty() {
            let (before, from) = split_before(rest, |c| c.is_control() && c != '\n' && c != '\t');
            out.push_str(before);
            let ends = last_end.is_some_and(|end| end > line.len().saturating_sub(from.len()));
            rest = control_strip(from, ends);
        }
    }
    out
}

/// What ends a sequence that holds a text, such as a title.
const STRING_ENDS: [&str; 3] = ["\u{7}", "\u{1b}\\", "\u{9c}"];

/// What follows the first character that `is_end` says yes to starts with that character.
fn split_before(text: &str, is_end: impl Fn(char) -> bool) -> (&str, &str) {
    text.find(is_end)
        .and_then(|at| text.split_at_checked(at))
        .unwrap_or((text, ""))
}

/// `text` without the sequence or the control character it starts with. `ends` says whether one of
/// [`STRING_ENDS`] comes later in `text`, which is one line.
fn control_strip(text: &str, ends: bool) -> &str {
    let mut chars = text.chars();
    let first = chars.next();
    let after = chars.as_str();
    // Each kind has a form of one character and one of an escape and a letter.
    let (kind, body) = match (first, chars.next()) {
        (Some('\u{1b}'), Some(kind)) if kind.is_ascii_graphic() || kind == ' ' => {
            (kind, chars.as_str())
        }
        (Some('\u{9b}'), _) => ('[', after),
        (Some('\u{9d}'), _) => (']', after),
        (Some('\u{90}' | '\u{98}' | '\u{9e}' | '\u{9f}'), _) => ('P', after),
        _ => return after,
    };
    match kind {
        '[' => {
            let rest = body.trim_start_matches(|c| ('0'..='?').contains(&c));
            let rest = rest.trim_start_matches(|c| (' '..='/').contains(&c));
            rest.strip_prefix(|c| ('@'..='~').contains(&c))
                .unwrap_or(rest)
        }
        // A title or a link, up to its end. One that does not end on its line hides nothing.
        ']' | 'P' | 'X' | '^' | '_' if ends => body
            .char_indices()
            .find_map(|(at, _)| {
                let from = body.get(at..)?;
                STRING_ENDS.iter().find_map(|end| from.strip_prefix(end))
            })
            .unwrap_or(body),
        ' '..='/' => {
            let rest = body.trim_start_matches(|c| (' '..='/').contains(&c));
            rest.strip_prefix(|c| ('0'..='~').contains(&c))
                .unwrap_or(rest)
        }
        _ => body,
    }
}

pub fn redact(text: &str, known: &[String]) -> String {
    let mut text = plain(text);
    for secret in known {
        text = text.replace(secret.as_str(), REMOVED);
    }
    let mut lines = Vec::new();
    let mut in_key = false;
    for line in text.split('\n') {
        if in_key {
            in_key = !line.contains("-----END");
        } else if line.contains("-----BEGIN") && line.contains("PRIVATE KEY") {
            in_key = !line.contains("-----END");
            lines.push(REMOVED.to_string());
        } else {
            lines.push(words_redact(&values_redact(line)));
        }
    }
    lines.join("\n")
}

fn is_secret_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SECRET_NAMES.iter().any(|secret| name.contains(secret))
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// After `authorization` the rest of the line goes, for the scheme comes first.
fn values_redact(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(['=', ':']) {
        let (before, after) = rest.split_at(at.saturating_add(1));
        out.push_str(before);
        rest = after;
        // The name may be quoted, as in JSON.
        let left = before.strip_suffix(['=', ':']).unwrap_or(before);
        let left = left.trim_end_matches([' ', '"', '\'']);
        let name = left.rsplit(|c| !is_name_char(c)).next().unwrap_or(left);
        if !is_secret_name(name) {
            continue;
        }
        let value = rest.trim_start();
        out.push_str(rest.strip_suffix(value).unwrap_or_default());
        let quoted = ['"', '\'']
            .into_iter()
            .find_map(|quote| Some((quote, value.strip_prefix(quote)?)));
        let (secret, after) = match quoted {
            _ if name.eq_ignore_ascii_case("authorization") => (value, ""),
            Some((quote, value)) => {
                out.push(quote);
                split_before(value, |c| c == quote)
            }
            None => split_before(value, |c| c.is_whitespace() || ",;&\"'".contains(c)),
        };
        if !secret.is_empty() {
            out.push_str(REMOVED);
        }
        rest = after;
    }
    out + rest
}

fn words_redact(line: &str) -> String {
    let in_word = |c: char| is_name_char(c) || ".@:%+~/".contains(c);
    let mut out = String::new();
    let mut rest = line;
    while !rest.is_empty() {
        let (before, from) = split_before(rest, in_word);
        let (word, after) = split_before(from, |c| !in_word(c));
        out.push_str(before);
        out.push_str(&word_redact(word));
        rest = after;
    }
    out
}

fn word_redact(word: &str) -> String {
    if let Some((scheme, address)) = word.split_once("://") {
        let (host, path) = split_before(address, |c| c == '/');
        return match host.rsplit_once('@') {
            Some((_, host)) => {
                let shown = parts_redact(&format!("@{host}{path}"));
                format!("{scheme}://{REMOVED}{shown}")
            }
            None => format!("{scheme}://{}", parts_redact(address)),
        };
    }
    let is_email = word.split_once('@').is_some_and(|(user, host)| {
        !user.is_empty() && host.trim_end_matches(['.', ':']).contains('.')
    });
    if is_email {
        return REMOVED.to_string();
    }
    parts_redact(word)
}

fn parts_redact(word: &str) -> String {
    let is_end = |c: char| !(is_name_char(c) || c == '.');
    word.split_inclusive(is_end)
        .map(|part| {
            let token = part.trim_end_matches(is_end);
            if is_token(token) {
                format!("{REMOVED}{}", part.strip_prefix(token).unwrap_or_default())
            } else {
                part.to_string()
            }
        })
        .collect()
}

fn is_token(word: &str) -> bool {
    let known = TOKEN_STARTS.iter().any(|start| {
        word.strip_prefix(start)
            .is_some_and(|rest| rest.len() >= TOKEN_REST_MIN)
    });
    // A JSON web token: three parts, the first of which is a JSON object.
    known || (word.starts_with("eyJ") && word.matches('.').count() == 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_looks_like_a_secret_or_a_person_is_taken_out_and_the_rest_stays() {
        // Made up here, in pieces, so that no scanner takes the test for a leak.
        let token = format!("ghp{}", "_0123456789abcdefghij");
        let web = format!("ey{}", "Jhbg.eyJzdWI.c2ln");
        for (text, wanted) in [
            (
                "5 of 20 runs failed: https://forge.example/o/r/runs/7?x=1 at 10:42:07",
                "5 of 20 runs failed: https://forge.example/o/r/runs/7?x=1 at 10:42:07",
            ),
            ("task-runner sk-ip AKIA ok", "task-runner sk-ip AKIA ok"),
            (&format!("used {token}."), "used [removed]"),
            (&format!("(x={token})"), "(x=[removed])"),
            (
                &format!("https://h.example/{token}/a"),
                "https://h.example/[removed]/a",
            ),
            (&format!("got {web} back"), "got [removed] back"),
            ("DB_PASSWORD=hunter2 next", "DB_PASSWORD=[removed] next"),
            (
                r#"{"api_key": "a b", "n": 1}"#,
                r#"{"api_key": "[removed]", "n": 1}"#,
            ),
            ("Authorization: Bearer abc def", "Authorization: [removed]"),
            ("DB_PASS=hunter2 PWD=/srv", "DB_PASS=[removed] PWD=/srv"),
            ("tests_passed: 12, bypass=on", "tests_passed: 12, bypass=on"),
            ("password=", "password="),
            (
                "postgres://bob:pw@db.example/x",
                "postgres://[removed]@db.example/x",
            ),
            ("mail to ann@corp.example, now", "mail to [removed], now"),
            ("a é — ü=1", "a é — ü=1"),
        ] {
            assert_eq!(redact(text, &[]), wanted, "{text}");
        }
    }

    #[test]
    fn a_terminal_sequence_goes_whole_and_hides_no_secret() {
        let token = format!("ghp{}", "_0123456789abcdefghij");
        for (text, wanted) in [
            (format!("a \x1b[31m{token}\x1b[0m b"), "a [removed] b"),
            (
                "\x1b[1;36mpassword\x1b[0m\x1b[2m=\x1b[0mhunter2 x".into(),
                "password=[removed] x",
            ),
            ("pass\u{0}word=hunter2".into(), "password=[removed]"),
            // As a log in JSON writes it.
            (
                format!(r#"{{"msg":"\u001b[31m{token}\u001B[0m"}}"#),
                r#"{"msg":"[removed]"}"#,
            ),
            // One character for the start, a charset, a link and a title.
            (format!("\u{9b}31m{token}\x1b(B"), "[removed]"),
            (
                "\x1b]8;;https://h.example\x1b\\api_key\x1b]8;;\x07=abc".into(),
                "api_key=[removed]",
            ),
            (format!("10%\r{token}\r\nend"), "10%\n[removed]\nend"),
            // Cut short, or not one at all.
            ("\x1b]0;all\nstays\x1b".into(), "0;all\nstays"),
            ("\x1b[31".into(), ""),
            ("\x1bé\x1b[é \x1b[1é[0m".into(), "éé é[0m"),
            ("a[0] [31m]\tb".into(), "a[0] [31m]\tb"),
        ] {
            assert_eq!(redact(&text, &[]), wanted, "{text:?}");
        }
    }

    #[test]
    fn each_way_a_log_writes_a_terminal_sequence_hides_no_secret() {
        let token = format!("ghp{}", "_0123456789abcdefghij");
        for written in ESCAPES_WRITTEN.iter().chain(&ESCAPES_AMBIGUOUS) {
            for (before, after) in [("31m", "0m"), ("01;31m", "m"), ("K", "K"), ("?25l", "?25h")] {
                let text = format!("a {written}[{before}{token}{written}[{after} b");
                assert_eq!(redact(&text, &[]), "a [removed] b", "{text}");
            }
        }
    }

    #[test]
    fn text_that_only_looks_like_a_terminal_sequence_stays_and_hides_no_secret() {
        let token = format!("ghp{}", "_0123456789abcdefghij");
        for written in ESCAPES_AMBIGUOUS {
            let text = format!("{written}[{token}]");
            assert_eq!(redact(&text, &[]), format!("{written}[[removed]]"));
        }
        for text in ["^[[:alpha:]]", r"C:\e[0]", "^[[0-9]", "^[[?a]", "^[["] {
            assert_eq!(redact(text, &[]), text);
        }
    }

    #[test]
    fn a_line_of_sequences_with_or_without_an_end_is_read_in_a_moment() {
        for (sequence, last) in [("\x1b]", ""), ("\x1b]", "\x07"), ("\x1b]\x07", "")] {
            let text = sequence.repeat(256 * 1024 / sequence.len()) + last;
            let started = std::time::Instant::now();
            assert_eq!(redact(&text, &[]), "");
            // Reading the rest of the line again for each start would take minutes.
            let took = started.elapsed();
            assert!(took.as_secs() < 10, "{sequence:?} {last:?}: {took:?}");
        }
    }

    #[test]
    fn a_private_key_goes_whole_also_when_it_was_cut() {
        let begin = format!("-----BEGIN {} KEY-----", "PRIVATE");
        let end = format!("-----END {} KEY-----", "PRIVATE");
        assert_eq!(
            redact(&format!("a\n{begin}\nMII\n{end}\nb"), &[]),
            "a\n[removed]\nb"
        );
        assert_eq!(redact(&format!("a\n{begin}\nMII"), &[]), "a\n[removed]");
    }

    #[test]
    fn a_secret_of_the_environment_goes_wherever_it_stands() {
        let variables = [
            ("DEPLOY_TOKEN", "zq81-longer"),
            ("API_TOKEN", "zq81-lon"),
            ("SHORT_TOKEN", "abc"),
            ("HOME", "/home/someone"),
        ]
        .map(|(name, value)| (name.to_string(), value.to_string()));
        let known = secrets_of(variables.into_iter());
        assert_eq!(
            redact("x zq81-longer/abc/home/someone zq81-lon", &known),
            "x [removed]/abc/home/someone [removed]"
        );
    }
}
