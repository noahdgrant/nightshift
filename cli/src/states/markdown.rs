//! Which lines of a Markdown text are code, so that what a session quotes is not read as its own words.

struct Fence {
    mark: char,
    length: usize,
}

fn indent(line: &str) -> usize {
    let mut columns = 0_usize;
    for c in line.chars() {
        match c {
            ' ' => columns = columns.saturating_add(1),
            '\t' => columns = columns.saturating_add(1).next_multiple_of(4),
            _ => break,
        }
    }
    columns
}

/// Words after backticks that hold another backtick make the line a code span.
fn fence_opened(line: &str) -> Option<Fence> {
    let line = line.trim();
    let mark = line.chars().next().filter(|c| ['`', '~'].contains(c))?;
    let length = line.chars().take_while(|c| *c == mark).count();
    let words = line.trim_start_matches(mark);
    (length >= 3 && !(mark == '`' && words.contains('`'))).then_some(Fence { mark, length })
}

impl Fence {
    fn is_closed_by(&self, line: &str) -> bool {
        let line = line.trim();
        line.len() >= self.length && line.chars().all(|c| c == self.mark)
    }
}

fn is_list_item(line: &str) -> bool {
    let line = line.trim_start();
    let rest = line.strip_prefix(['-', '*', '+']).or_else(|| {
        line.trim_start_matches(|c: char| c.is_ascii_digit())
            .strip_prefix(['.', ')'])
            .filter(|_| line.starts_with(|c: char| c.is_ascii_digit()))
    });
    rest.is_some_and(|rest| rest.starts_with([' ', '\t']))
}

pub fn lines(text: &str) -> Vec<(&str, bool)> {
    let mut fence: Option<Fence> = None;
    let mut in_list = false;
    // Whether an indented line here would be code and not go on with a paragraph.
    let mut may_indent = true;
    text.lines()
        .map(|line| {
            if let Some(open) = &fence {
                if open.is_closed_by(line) {
                    fence = None;
                }
                may_indent = true;
                return (line, true);
            }
            if line.trim().is_empty() {
                may_indent = true;
                return (line, false);
            }
            let indented = indent(line) >= 4;
            if indented && !in_list && may_indent {
                return (line, true);
            }
            if !indented || in_list {
                fence = fence_opened(line);
            }
            if fence.is_some() {
                return (line, true);
            }
            if is_list_item(line) {
                in_list = true;
            } else if indent(line) == 0 && may_indent {
                in_list = false;
            }
            may_indent = line.starts_with('#');
            (line, false)
        })
        .collect()
}

/// The line that closes the fence `text` leaves open, if it does.
pub fn fence_end(text: &str) -> Option<String> {
    let is_open = |text: &str| {
        lines(&format!("{text}\nwords"))
            .last()
            .is_some_and(|(_, is_code)| *is_code)
    };
    let mut so_far = String::new();
    let mut opener = None;
    for line in text.lines() {
        so_far.push_str(line);
        so_far.push('\n');
        if is_open(&so_far) {
            opener.get_or_insert(line);
        } else {
            opener = None;
        }
    }
    let line = opener?;
    let fence = fence_opened(line)?;
    let indented = line.strip_suffix(line.trim_start())?;
    let marks = fence.mark.to_string().repeat(fence.length);
    Some(format!("{indented}{marks}"))
}

pub fn spans_removed(line: &str) -> String {
    let mut kept = String::new();
    let mut rest = line;
    while let Some(at) = rest.find('`') {
        let (before, from) = rest.split_at(at);
        let words = from.trim_start_matches('`');
        let length = from.len().saturating_sub(words.len());
        kept.push_str(before);
        rest = span_after(words, length).unwrap_or(words);
        kept.push(' ');
    }
    kept + rest
}

/// What follows the run of `length` backticks that closes the span `words` starts in.
fn span_after(words: &str, length: usize) -> Option<&str> {
    let mut rest = words;
    while let Some(from) = rest.find('`').and_then(|at| rest.get(at..)) {
        let run = from.chars().take_while(|c| *c == '`').count();
        rest = from.trim_start_matches('`');
        if run == length {
            return Some(rest);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_span_is_removed_up_to_the_run_of_backticks_that_closes_it() {
        for (line, left) in [
            ("a `b` c", vec!["a", "c"]),
            ("a ``b ` c`` d", vec!["a", "d"]),
            ("a `b c", vec!["a", "b", "c"]),
            ("a ``b` c", vec!["a", "b", "c"]),
        ] {
            let found = spans_removed(line);
            let words: Vec<&str> = found.split_whitespace().collect();
            assert_eq!(words, left, "{line}");
        }
    }

    fn code(text: &str) -> Vec<&str> {
        lines(text)
            .into_iter()
            .filter(|(_, is_code)| *is_code)
            .map(|(line, _)| line.trim())
            .collect()
    }

    #[test]
    fn a_fence_opens_and_closes_as_markdown_says() {
        for (text, expected) in [
            ("```sh\na\n```\nb", vec!["```sh", "a", "```"]),
            (
                "~~~\na\n```\nb\n~~~\nc",
                vec!["~~~", "a", "```", "b", "~~~"],
            ),
            ("````\n```\na\n````\nb", vec!["````", "```", "a", "````"]),
            ("```ns run```\nb", vec![]),
            (
                "```\na\n``` not closed\nb",
                vec!["```", "a", "``` not closed", "b"],
            ),
            ("- x\n\n    ```\n    a\n    ```\nb", vec!["```", "a", "```"]),
        ] {
            assert_eq!(code(text), expected, "{text}");
        }
    }

    #[test]
    fn a_fence_left_open_is_closed_by_a_line_like_the_one_that_opened_it() {
        for (text, end) in [
            ("a", None),
            ("```\na\n```", None),
            ("```sh\na", Some("```")),
            ("~~~\n```\na", Some("~~~")),
            ("````\n```\na\n```", Some("````")),
            ("```\na\n```\n~~~\nb", Some("~~~")),
            ("- x\n\n    ```\n    a", Some("    ```")),
            ("```sh\na\n    ```py\nb", Some("```")),
            ("    ```\n\n```\na", Some("```")),
        ] {
            assert_eq!(fence_end(text).as_deref(), end, "{text}");
        }
    }

    #[test]
    fn an_indented_line_is_code_outside_a_paragraph_and_a_list() {
        for (text, expected) in [
            ("a\n\n    b\n    c\nd", vec!["b", "c"]),
            ("### R1\n\tb", vec!["b"]),
            ("a\n    goes on", vec![]),
            ("- a\n\n    goes on\n    - b", vec![]),
            ("- a\n\nb\n\n    c", vec!["c"]),
        ] {
            assert_eq!(code(text), expected, "{text}");
        }
    }
}
