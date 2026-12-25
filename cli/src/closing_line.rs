//! The line of a commit's message that closes its unit, such as `Closes #12`. The forge closes the
//! unit once a commit with it is on the base branch, and a check looks for it in the change request.

/// The words that close a unit when a number follows them.
const KEYWORDS: [&str; 9] = [
    "close", "closes", "closed", "fix", "fixes", "fixed", "resolve", "resolves", "resolved",
];

/// Whether `line` starts by closing unit `unit`.
fn closes(line: &str, unit: u64) -> bool {
    let Some((word, rest)) = line.split_once(' ') else {
        return false;
    };
    let word = word.strip_suffix(':').unwrap_or(word).to_lowercase();
    let Some(rest) = rest.trim_start().strip_prefix('#') else {
        return false;
    };
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let (number, after) = rest.split_at(digits);
    KEYWORDS.contains(&word.as_str())
        && number.parse() == Ok(unit)
        && !after.starts_with(|c: char| c.is_alphanumeric() || c == '_')
}

/// Whether `paragraph` holds only trailers, such as `Co-authored-by: a name`, among which is the
/// line `git cherry-pick -x` adds.
fn trailers(paragraph: &str) -> bool {
    paragraph.lines().all(|line| {
        line.starts_with("(cherry picked from commit ")
            || line.split_once(": ").is_some_and(|(token, _)| {
                !token.is_empty() && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            })
    })
}

/// The message with this `subject` and `body` given the line that closes unit `unit`, or `None` when
/// it has one. The line goes before the trailers the message ends in, which are read as such only at
/// its end.
pub fn add(subject: &str, body: &str, unit: u64) -> Option<String> {
    if body.lines().any(|line| closes(line, unit)) {
        return None;
    }
    let body = body.trim();
    let (text, last) = body.rsplit_once("\n\n").unwrap_or(("", body));
    let line = format!("Closes #{unit}");
    let parts = if trailers(last) {
        [subject, text, &line, last]
    } else {
        [subject, body, &line, ""]
    };
    let parts: Vec<&str> = parts.into_iter().filter(|p| !p.is_empty()).collect();
    Some(parts.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_that_closes_the_unit_is_left_as_it_is() {
        for body in [
            "Closes #12",
            "Why.\n\nfixes: #12\n\nCo-authored-by: a",
            "Resolved  #12, at last.",
        ] {
            assert_eq!(add("feat: a", body, 12), None, "{body}");
        }
    }

    #[test]
    fn the_line_is_added_at_the_end_and_before_the_trailers() {
        for (body, message) in [
            ("", "feat: a\n\nCloses #12"),
            ("Why.\n", "feat: a\n\nWhy.\n\nCloses #12"),
            (
                "Why.\n\nMore: of\nit.",
                "feat: a\n\nWhy.\n\nMore: of\nit.\n\nCloses #12",
            ),
            (
                "Why.\n\nCo-authored-by: a <a@b>\nSigned-off-by: b",
                "feat: a\n\nWhy.\n\nCloses #12\n\nCo-authored-by: a <a@b>\nSigned-off-by: b",
            ),
            (
                "Why.\n\nSigned-off-by: b\n(cherry picked from commit abc)",
                "feat: a\n\nWhy.\n\nCloses #12\n\nSigned-off-by: b\n(cherry picked from commit abc)",
            ),
            (
                "Co-authored-by: a <a@b>",
                "feat: a\n\nCloses #12\n\nCo-authored-by: a <a@b>",
            ),
        ] {
            assert_eq!(add("feat: a", body, 12).as_deref(), Some(message));
        }
    }

    #[test]
    fn another_number_or_a_mention_does_not_close_the_unit() {
        for body in [
            "Closes #123",
            "Closes #1",
            "This closes #12",
            "See #12",
            "Closes #12a",
            "Closes 12",
        ] {
            assert!(add("feat: a", body, 12).is_some(), "{body}");
        }
    }
}
