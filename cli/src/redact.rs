//! Takes what looks like a secret or an address of a person out of text `ns` is about to put where
//! others read it. It knows the usual shapes and no more, so it is a net under the care of whoever
//! writes the text, not a promise.

/// What stands in the place of what was taken out.
pub const REMOVED: &str = "[removed]";

/// How the tokens of well-known services start.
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

/// The fewest characters after its start that make a word a token.
const TOKEN_REST_MIN: usize = 12;

/// Words in the name of a setting whose value is a secret.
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

/// The shortest value of an environment variable that is looked for. A shorter one would take out
/// words that only happen to match.
const VARIABLE_MIN: usize = 8;

/// The values of those of `variables`, an environment as names and values, that are secrets by name.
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

/// Whether `text` starts with the rest of a colour code after its `[`: numbers with semicolons, or
/// a `?` as the code that hides the cursor has, then a letter. Without a number only the two that
/// `grep` and `git` write count, `m` and `K`.
fn colour_follows(text: &str) -> bool {
    let end = text
        .find(|c: char| !c.is_ascii_digit() && c != ';' && c != '?')
        .unwrap_or(text.len());
    let (numbers, rest) = text.split_at(end);
    rest.starts_with(['m', 'K'])
        || (numbers.contains(|c: char| c.is_ascii_digit())
            && rest.starts_with(|c: char| c.is_ascii_alphabetic()))
}

/// `text` with the character itself wherever `written` stands for it before a colour code.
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

/// `text` as a person reads it in a terminal: without colours and the other sequences for it, and
/// without control characters. Either can stand within a secret or right before it, and hide it.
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
        while let Some(at) = rest.find(|c: char| c.is_control() && c != '\n' && c != '\t') {
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            let ends = last_end.is_some_and(|end| end > line.len() - rest.len());
            rest = &rest[control_len(rest, ends)..];
        }
        out.push_str(rest);
    }
    out
}

/// What ends a sequence that holds a text, such as a title.
const STRING_ENDS: [&str; 3] = ["\u{7}", "\u{1b}\\", "\u{9c}"];

/// How long the terminal sequence is that `text` starts with, or its first character when that
/// starts none. `ends` says whether one of [`STRING_ENDS`] comes later in `text`, which is one line.
fn control_len(text: &str, ends: bool) -> usize {
    let first = text.chars().next().map_or(0, char::len_utf8);
    // Each kind has a form of one character and one of an escape and a letter.
    let (kind, start) = match (&text[..first], text[first..].chars().next()) {
        ("\u{1b}", Some(kind)) if kind.is_ascii_graphic() || kind == ' ' => (kind, first + 1),
        ("\u{9b}", _) => ('[', first),
        ("\u{9d}", _) => (']', first),
        ("\u{90}" | "\u{98}" | "\u{9e}" | "\u{9f}", _) => ('P', first),
        _ => return first,
    };
    let body = &text[start..];
    let while_in = |from: &str, set: std::ops::RangeInclusive<char>| {
        from.find(|c| !set.contains(&c)).unwrap_or(from.len())
    };
    // One character of `set`, when it is next.
    let last = |from: &str, set: std::ops::RangeInclusive<char>| {
        usize::from(from.starts_with(|c| set.contains(&c)))
    };
    match kind {
        '[' => {
            let mut end = while_in(body, '0'..='?');
            end += while_in(&body[end..], ' '..='/');
            start + end + last(&body[end..], '@'..='~')
        }
        // A title or a link, up to its end. One that does not end on its line hides nothing.
        ']' | 'P' | 'X' | '^' | '_' if ends => body
            .char_indices()
            .find_map(|(at, _)| {
                let end = STRING_ENDS
                    .iter()
                    .find(|end| body[at..].starts_with(**end))?;
                Some(start + at + end.len())
            })
            .unwrap_or(start),
        ' '..='/' => {
            let end = while_in(body, ' '..='/');
            start + end + last(&body[end..], '0'..='~')
        }
        _ => start,
    }
}

/// `text` without terminal sequences, each of `known`, private keys, tokens of well-known services,
/// the values of settings with a secret's name, logins in addresses and email addresses.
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

/// `line` without the value after each `name=` or `name:` whose name is a secret's: up to the
/// closing quote, or the next blank or separator. After `authorization` the rest of the line goes,
/// for the scheme comes first.
fn values_redact(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(['=', ':']) {
        let (before, after) = rest.split_at(at + 1);
        out.push_str(before);
        rest = after;
        // The name may be quoted, as in JSON.
        let left = before[..at].trim_end_matches([' ', '"', '\'']);
        let name = &left[left.trim_end_matches(is_name_char).len()..];
        if !is_secret_name(name) {
            continue;
        }
        let value = rest.trim_start();
        out.push_str(&rest[..rest.len() - value.len()]);
        let (open, end) = match value.chars().next() {
            _ if name.eq_ignore_ascii_case("authorization") => (0, value.len()),
            Some(quote @ ('"' | '\'')) => {
                (1, value[1..].find(quote).map_or(value.len(), |end| end + 1))
            }
            _ => (
                0,
                value
                    .find(|c: char| c.is_whitespace() || ",;&\"'".contains(c))
                    .unwrap_or(value.len()),
            ),
        };
        out.push_str(&value[..open]);
        if end > open {
            out.push_str(REMOVED);
        }
        rest = &value[end..];
    }
    out + rest
}

/// `line` without the words that are a token, an email address or the login of an address.
fn words_redact(line: &str) -> String {
    let in_word = |c: char| is_name_char(c) || ".@:%+~/".contains(c);
    let mut out = String::new();
    let mut rest = line;
    while let Some(start) = rest.find(in_word) {
        out.push_str(&rest[..start]);
        let word = &rest[start..];
        let end = word.find(|c| !in_word(c)).unwrap_or(word.len());
        out.push_str(&word_redact(&word[..end]));
        rest = &word[end..];
    }
    out + rest
}

fn word_redact(word: &str) -> String {
    if let Some((scheme, address)) = word.split_once("://") {
        let host_end = address.find('/').unwrap_or(address.len());
        return match address[..host_end].rfind('@') {
            Some(at) => format!("{scheme}://{REMOVED}{}", parts_redact(&address[at..])),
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

/// `word` without each part between `/`, `:`, `@` and the like that is a token.
fn parts_redact(word: &str) -> String {
    let is_end = |c: char| !(is_name_char(c) || c == '.');
    word.split_inclusive(is_end)
        .map(|part| {
            let token = part.trim_end_matches(is_end);
            if is_token(token) {
                format!("{REMOVED}{}", &part[token.len()..])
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
            // Minutes when each start reads the rest of the line.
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
