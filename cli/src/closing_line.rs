//! The line of a commit's message that closes its unit, such as `Closes #12`. The forge closes the
//! unit once a commit with it is on the base branch, and a check looks for it in the change request.

/// The words by which the forge closes a unit.
const KEYWORDS: [&str; 9] = [
    "close", "closes", "closed", "fix", "fixes", "fixed", "resolve", "resolves", "resolved",
];

fn closed_by(line: &str) -> Option<u64> {
    let (word, rest) = line.split_once(' ')?;
    let word = word.strip_suffix(':').unwrap_or(word).to_lowercase();
    let rest = rest.trim_start().strip_prefix('#')?;
    let digits = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let (number, after) = rest.split_at(digits);
    let closes = KEYWORDS.contains(&word.as_str())
        && !after.starts_with(|c: char| c.is_alphanumeric() || c == '_');
    number.parse().ok().filter(|_| closes)
}

pub fn unit_find(message: &str) -> Option<u64> {
    message.lines().rev().find_map(closed_by)
}

fn trailers(paragraph: &str) -> bool {
    paragraph.lines().all(|line| {
        line.starts_with("(cherry picked from commit ")
            || line.split_once(": ").is_some_and(|(token, _)| {
                !token.is_empty() && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            })
    })
}

/// Trailers are read as such only at the end of a message, so the line goes before them.
pub fn add(subject: &str, body: &str, unit: u64) -> Option<String> {
    if body.lines().any(|line| closed_by(line) == Some(unit)) {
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
    fn a_message_is_of_the_unit_its_last_closing_line_names() {
        for (message, unit) in [
            ("Why.\n\nCloses #12\n\nCo-authored-by: a <b>", Some(12)),
            ("Closes #3\r\n\r\nfixes: #7.\r\n", Some(7)),
            ("See #7. It closes the gap.\nCloses the gap", None),
        ] {
            assert_eq!(unit_find(message), unit, "{message}");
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
