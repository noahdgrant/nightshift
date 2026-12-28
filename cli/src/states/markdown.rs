//! Which lines of a Markdown text are code, so that what a session quotes is not read as its own words.

/// A code fence that is open.
struct Fence {
    mark: char,
    length: usize,
}

/// The number of columns `line` is indented by, a tab going to the next multiple of four.
fn indent(line: &str) -> usize {
    let mut columns = 0;
    for c in line.chars() {
        match c {
            ' ' => columns += 1,
            '\t' => columns += 4 - columns % 4,
            _ => break,
        }
    }
    columns
}

/// The fence `line` opens. The words after backticks hold none, or the line is a code span.
fn fence_opened(line: &str) -> Option<Fence> {
    let line = line.trim();
    let mark = line.chars().next().filter(|c| ['`', '~'].contains(c))?;
    let length = line.chars().take_while(|c| *c == mark).count();
    let words = &line[length..];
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

/// Each line of `text`, with whether it is code: in a fence, the lines that open and close it included,
/// or indented by four columns outside a list and a paragraph.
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

/// `line` without its code spans, each opened by a run of backticks and closed by one as long.
pub fn spans_removed(line: &str) -> String {
    let mut kept = String::new();
    let mut rest = line;
    while let Some(at) = rest.find('`') {
        let (before, from) = rest.split_at(at);
        let words = from.trim_start_matches('`');
        let length = from.len() - words.len();
        kept.push_str(before);
        match span_end(words, length) {
            Some(end) => rest = &words[end..],
            None => rest = words,
        }
        kept.push(' ');
    }
    kept + rest
}

/// Where the span that `words` starts in ends, after the run of `length` backticks that closes it.
fn span_end(words: &str, length: usize) -> Option<usize> {
    let mut at = 0;
    while let Some(next) = words[at..].find('`') {
        let start = at + next;
        let run = words[start..].chars().take_while(|c| *c == '`').count();
        at = start + run;
        if run == length {
            return Some(at);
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
