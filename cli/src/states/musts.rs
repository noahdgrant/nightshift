//! The requirements of a unit that it marks with a priority, read from its spec or, without one, from its
//! description, so that a proof can be held to having judged each Must.

use super::markdown;

/// A Must requirement, under the name its section of a proof has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Must {
    pub id: String,
    pub text: String,
}

/// What a unit marks of its requirements.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Marked {
    pub musts: Vec<Must>,
    /// The names of its Should and Could requirements.
    optional: Vec<String>,
}

impl Marked {
    /// Whether the unit marks `id` as a Should or Could. In a unit with no Must that can be read, the way
    /// it marks them is not understood, so every requirement is taken for one.
    pub fn is_optional(&self, id: &str) -> bool {
        !self.musts.is_empty()
            && !self.musts.iter().any(|must| must.id == id)
            && self.optional.iter().any(|name| is_related(id, name))
    }
}

/// Whether the requirement `id` is `whole` or a part of it, as `R1.2` is of `R1`.
pub(super) fn is_within(id: &str, whole: &str) -> bool {
    id.strip_prefix(whole)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

pub(super) fn is_related(a: &str, b: &str) -> bool {
    is_within(a, b) || is_within(b, a)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Priority {
    Must,
    Should,
    Could,
    Wont,
}

/// The priority `text` starts with, in any case, and what follows it.
fn priority(text: &str) -> Option<(Priority, &str)> {
    [
        ("must", Priority::Must),
        ("should", Priority::Should),
        ("could", Priority::Could),
        ("won't", Priority::Wont),
        ("won’t", Priority::Wont),
    ]
    .into_iter()
    .find_map(|(word, priority)| {
        let said = text.get(..word.len())?;
        let rest = &text[word.len()..];
        let rest = rest.strip_prefix('s').unwrap_or(rest);
        let is_word = !rest.starts_with(|c: char| c.is_alphanumeric());
        (is_word && said.to_lowercase() == word)
            .then(|| (priority, rest.strip_prefix(" have").unwrap_or(rest)))
    })
}

/// The id a requirement gives itself, such as `R2` or `R2.1`, and what follows it.
pub(super) fn own_id(text: &str) -> Option<(&str, &str)> {
    let mut rest = after_number(text, 'R')?;
    while let Some(after) = after_number(rest, '.') {
        rest = after;
    }
    Some((&text[..text.len() - rest.len()], rest))
}

/// What follows `mark` and a number at the start of `text`.
fn after_number(text: &str, mark: char) -> Option<&str> {
    let digits = text.strip_prefix(mark)?;
    let rest = digits.trim_start_matches(|c: char| c.is_ascii_digit());
    let is_number = rest.len() < digits.len() && !rest.starts_with(|c: char| c.is_alphanumeric());
    is_number.then_some(rest)
}

/// The text of a list item that is in no other.
fn item(line: &str) -> Option<&str> {
    if line.starts_with("  ") || line.starts_with('\t') {
        return None;
    }
    let line = line.trim_start();
    let numbered = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let rest = if numbered.len() < line.len() {
        numbered.strip_prefix(['.', ')'])
    } else {
        line.strip_prefix(['-', '*', '+'])
    };
    rest?.strip_prefix(' ').map(str::trim)
}

/// The priority the list item or heading `said` gives itself, after its `id` when it has one: `Must: a`,
/// `(Must) a`, `Must - a` or `**Must** a`. In `Must be quick` the word is part of the sentence.
fn own_priority(said: &str) -> Option<Priority> {
    const MARKS: [char; 3] = ['*', '_', '`'];
    let start = said.trim_start_matches(MARKS);
    let rest = own_id(start).map_or(said, |(_, rest)| rest);
    let word = rest.trim_start_matches(|c| " :.([-–—".contains(c) || MARKS.contains(&c));
    let (found, after) = priority(word)?;
    let is_emphasized =
        rest[..rest.len() - word.len()].ends_with(MARKS) && after.starts_with(MARKS);
    let next = after.trim_start_matches(MARKS);
    let is_apart = next.starts_with([':', ')', ']', ','])
        || next
            .strip_prefix(' ')
            .is_some_and(|next| next.starts_with(['-', '–', '—']));
    (is_emphasized || is_apart).then_some(found)
}

/// What `body`, a unit's description with its records after it, marks of its requirements. One with no
/// name of its own has its number among all but the Won't ones, as the review skill counts.
pub fn read(body: &str) -> Marked {
    let body = body.split("\n# The plan\n").next().unwrap_or(body);
    let body = body
        .split("\n# Comments from the team\n")
        .next()
        .unwrap_or(body);
    let text = body
        .split_once("\n# The spec\n")
        .map_or(body, |(_, spec)| spec);
    // The priority of what follows, with the level of its heading. A line that is no heading ends at
    // any.
    let mut group: Option<(Priority, usize)> = None;
    // Whether the list items here say more of the requirement in the heading above them.
    let mut is_detail = false;
    let mut count = 0;
    let mut marked = Marked::default();
    for (line, is_code) in markdown::lines(text) {
        if is_code {
            continue;
        }
        let level = line.chars().take_while(|c| *c == '#').count();
        let in_item = item(line);
        let said = in_item.unwrap_or(line.trim_start_matches('#').trim());
        let plain = said.replace(['*', '_', '`'], "");
        let id = own_id(&plain).map(|(id, _)| id);
        if level > 0 {
            is_detail = false;
            if group.is_some_and(|(_, above)| level <= above) {
                group = None;
            }
        }
        if in_item.is_none() {
            let alone =
                priority(&plain).filter(|(_, rest)| level > 0 || ["", ":"].contains(&rest.trim()));
            if let Some((found, _)) = alone {
                group = Some((found, if level > 0 { level } else { usize::MAX }));
                is_detail = false;
                continue;
            }
            if level == 0 || id.is_none() {
                continue;
            }
        } else if is_detail {
            continue;
        }
        let Some(found) = own_priority(said).or(group.map(|(found, _)| found)) else {
            continue;
        };
        is_detail = in_item.is_none();
        if found == Priority::Wont {
            continue;
        }
        count += 1;
        let id = id.map_or_else(|| format!("R{count}"), str::to_string);
        match found {
            Priority::Must => marked.musts.push(Must {
                id,
                text: said.to_string(),
            }),
            Priority::Should | Priority::Could => marked.optional.push(id),
            Priority::Wont => {}
        }
    }
    marked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(body: &str) -> Vec<String> {
        read(body).musts.into_iter().map(|must| must.id).collect()
    }

    #[test]
    fn a_must_is_read_in_each_way_a_spec_marks_one() {
        for (body, expected) in [
            (
                "### Must\n\n- a\n  - of a\n- b\n\n### Should\n\n- c\n",
                vec!["R1", "R2"],
            ),
            (
                "**Must**\n- a\n\n**Could**:\n- b\n\nMust:\n1. c\n",
                vec!["R1", "R3"],
            ),
            ("- Must: a\n- Should: b\n- **Must**: c\n", vec!["R1", "R3"]),
            ("- **R4 (Must)**: a\n- R5 (Should): b\n", vec!["R4"]),
            ("## R1 (Must): a\ntext\n## R2 (Could): b\n", vec!["R1"]),
            ("## Won't\n- a\n## Must have\n- b\n", vec!["R1"]),
            ("## Must\n- a\n## Risks\n- b\n", vec!["R1"]),
            ("## Must\n```\n- a\n```\n- b\n", vec!["R1"]),
            ("### MUST\n- a\n### Musts\n- b\n", vec!["R1", "R2"]),
            (
                "- **Must** a\n- **Should** b\n- `Must` c\n",
                vec!["R1", "R3"],
            ),
            ("- R1 — Must — a\n- R2 - Should - b\n", vec!["R1"]),
            (
                "### Must\n#### Greets\n- a\n#### Counts\n- b\n### Should\n- c\n",
                vec!["R1", "R2"],
            ),
            (
                "### Must\n#### R1: a\n- more of it\n#### R2: b\n",
                vec!["R1", "R2"],
            ),
            ("Make the thing.\n\n- Must be quick\n- Musty\n", vec![]),
        ] {
            assert_eq!(ids(body), expected, "{body}");
        }
    }

    #[test]
    fn a_requirement_is_optional_only_in_a_unit_whose_musts_are_read() {
        assert!(read("- Must: a\n- Should: b\n").is_optional("R2"));
        assert!(!read("- Must: a\n- Should: b\n").is_optional("R1"));
        assert!(!read("- Must: a\n- Should: b\n").is_optional("R3"));
        assert!(!read("- Should: a\n").is_optional("R1"));
    }

    #[test]
    fn the_spec_holds_over_the_description_and_the_plan_and_comments_add_none() {
        let body = "Do it.\n\n## Must\n- a\n- b\n\n# The spec\n\n## Must\n- c\n\n# The plan\n\n\
                    ## Must\n- d\n\n# Comments from the team\n\n- Must: e\n";
        let must = Must {
            id: "R1".into(),
            text: "c".into(),
        };
        assert_eq!(read(body).musts, [must]);
    }
}
