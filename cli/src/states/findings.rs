use sha2::{Digest, Sha256};

use super::verdict::{self, after_label};

const NAME: &str = "Finding name:";

const STATUS: &str = "Finding status:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Fixed,
    StillOpen,
    Withdrawn,
}

const STATUSES: [Status; 3] = [Status::Fixed, Status::StillOpen, Status::Withdrawn];

impl Status {
    fn word(self) -> &'static str {
        match self {
            Status::Fixed => "Fixed",
            Status::StillOpen => "Still open",
            Status::Withdrawn => "Withdrawn",
        }
    }
}

/// Without vowels, so that no tag spells a word.
const LETTERS: &[u8; 19] = b"bcdfghjkmnpqrstvwxz";

pub struct Names {
    round: usize,
    count: usize,
    taken: String,
}

impl Names {
    /// `taken` is what the unit's reviews say up to this one, itself included.
    pub fn new(round: usize, taken: String) -> Names {
        Names {
            round,
            count: 0,
            taken,
        }
    }

    pub fn round(&self) -> usize {
        self.round
    }

    pub fn next(&mut self) -> String {
        loop {
            self.count = self.count.saturating_add(1);
            let name = name_of(self.round, self.count);
            if !self.taken.contains(&name) {
                self.taken.push_str(&format!("\n{name}"));
                return name;
            }
        }
    }

    pub fn is_own(&self, name: &str) -> bool {
        name.starts_with(&format!("F{}-", self.round))
    }
}

/// Such as `F1-shs`. It has a tag and not `n`, because a session numbers findings itself, as
/// `F2-1`, and would come to the same name for another one.
fn name_of(round: usize, n: usize) -> String {
    let hash = Sha256::digest(format!("{round}-{n}"));
    let tag: String = hash
        .iter()
        .take(3)
        .filter_map(|byte| LETTERS.iter().cycle().nth(usize::from(*byte)))
        .map(|letter| char::from(*letter))
        .collect();
    format!("F{round}-{tag}")
}

pub fn name(finding: &str) -> Option<&str> {
    let line = finding.lines().find_map(|line| after_label(line, NAME))?;
    Some(line.trim())
}

pub fn name_line(name: &str) -> String {
    format!("- {NAME} {name}")
}

pub fn named(text: &str, names: &mut Names) -> String {
    let marks: Vec<Option<String>> = split(text)
        .iter()
        .map(|finding| match name(finding) {
            Some(_) => None,
            None => Some(name_line(&names.next())),
        })
        .collect();
    marked(text, &marks)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    One(Status),
    Missing,
    Differs,
}

fn bare(line: &str) -> String {
    let line = line.replace(['*', '`'], "");
    let line = line.trim_start_matches(|c: char| c.is_whitespace() || "-#".contains(c));
    line.trim_end().to_string()
}

fn status_of(rest: &str) -> Option<Status> {
    let rest = rest.trim().trim_end_matches('.').to_lowercase();
    STATUSES
        .into_iter()
        .find(|s| rest == s.word().to_lowercase())
}

/// A line that has a status and other words may take it back, so it makes the others count for
/// nothing.
pub fn status_said(reply: &str, name: &str) -> Said {
    let mut said = Said::Missing;
    for line in reply.lines().map(bare) {
        let Some(rest) = line.strip_prefix(name).and_then(|l| l.strip_prefix(':')) else {
            continue;
        };
        said = match (status_of(rest), said) {
            (Some(status), Said::Missing) => Said::One(status),
            (Some(status), Said::One(before)) if before == status => said,
            (Some(_), Said::One(_) | Said::Differs) => Said::Differs,
            (None, _) => {
                let rest = rest.to_lowercase();
                if STATUSES
                    .iter()
                    .any(|s| rest.contains(&s.word().to_lowercase()))
                {
                    return Said::Missing;
                }
                said
            }
        };
    }
    said
}

pub fn status_line(name: &str, status: Status) -> String {
    format!("- {STATUS} {name} {}", status.word())
}

pub fn open_unasked<'a>(text: &'a str, asked: &[&str]) -> Vec<&'a str> {
    let open = Status::StillOpen.word().to_lowercase();
    text.lines()
        .filter(|line| {
            let name = bare(line);
            let name = name.trim_start_matches(|c: char| !c.is_alphabetic());
            let mut words = name.split(|c: char| !c.is_ascii_alphanumeric() && c != '-');
            let name = words.next().unwrap_or(name);
            !line.starts_with('>')
                && is_name(&name.to_uppercase())
                && !asked.contains(&name)
                && line.to_lowercase().contains(&open)
        })
        .collect()
}

pub fn open_in_bold<'a>(text: &'a str, asked: &[&str]) -> Vec<&'a str> {
    text.lines()
        .filter(|line| {
            let bare = bare(line);
            let name = bare.split_once(':').map(|(name, _)| name);
            !line.starts_with('>')
                && !name.is_some_and(|name| asked.contains(&name))
                && bold(line, Status::StillOpen.word())
        })
        .collect()
}

/// The lines a review session said that may raise a finding `ns` does not read. The verifiers judge
/// none of these on its own.
pub fn unread(text: &str) -> Vec<&str> {
    let lines: Vec<&str> = text.lines().collect();
    let found = spans(&lines);
    let end = match verdict::parse(text) {
        Some(_) => lines.iter().rposition(|line| !line.trim().is_empty()),
        None => None,
    };
    let mut unread = Vec::new();
    let mut under = Under::Nothing;
    for (i, &line) in lines.iter().enumerate() {
        if let Some(span) = found.iter().find(|span| span.at.contains(&i)) {
            under = Under::Nothing;
            if i == span.at.start {
                unread.extend(crowded(span.lines));
            }
        } else if line.trim().is_empty() {
            under = match under {
                Under::Departures => Under::Departures,
                Under::Nothing | Under::Status | Under::Departed => Under::Nothing,
            };
        } else if Some(i) == end || is_furniture(line) {
            under = match under {
                Under::Departures | Under::Departed => Under::Departed,
                Under::Nothing | Under::Status => Under::Nothing,
            };
        } else if status_given(line) {
            under = Under::Status;
        } else if let Some(rest) = bare(line).strip_prefix(super::review::DEPARTURES) {
            under = if rest.len() > 1 {
                Under::Departed
            } else {
                Under::Departures
            };
        } else if wall(line) {
            // A heading over the whole review.
            under = Under::Nothing;
        } else if title(line) || at_place(line) || under == Under::Nothing {
            under = Under::Nothing;
            unread.push(line);
        } else if under == Under::Departures {
            under = Under::Departed;
        }
    }
    unread
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Under {
    Nothing,
    /// The reason under the status of an earlier finding.
    Status,
    /// The departures from the plan, before the first of them.
    Departures,
    /// The paragraph that says the departures.
    Departed,
}

/// The lines of `finding` that may be another one.
fn crowded<'a>(finding: &[&'a str]) -> Vec<&'a str> {
    let labels = |line: &str| {
        [
            "Fix level:",
            "Durable fix:",
            FIX_IN,
            EVIDENCE,
            VERIFICATION,
            NAME,
        ]
        .iter()
        .any(|label| labelled(line, label))
    };
    let is_titled = finding
        .first()
        .is_some_and(|line| title(line) && !is_furniture(line));
    let level = finding.iter().position(|line| labelled(line, "Fix level:"));
    let (body, tail) = finding.split_at(level.unwrap_or(finding.len()));
    let own = if is_titled {
        0
    } else {
        let last = body
            .iter()
            .rposition(|line| !line.trim().is_empty() && !labels(line));
        last.and_then(|last| {
            body.iter()
                .take(last)
                .rposition(|line| line.trim().is_empty())
        })
        .map_or(0, |blank| blank.saturating_add(1))
    };
    let (before, own) = body.split_at(own);
    let places = own.iter().filter(|line| at_place(line)).count();
    let titles = own
        .iter()
        .skip(usize::from(is_titled))
        .filter(|line| !labels(line) && can_title(line))
        .count();
    let has_two = places > 1 || titles.saturating_add(usize::from(is_titled)) > 1;
    before
        .iter()
        .chain(if has_two { own } else { &[] })
        .chain(
            tail.iter()
                .filter(|line| !labels(line) && !line.starts_with([' ', '\t'])),
        )
        .copied()
        .filter(|line| !line.trim().is_empty() && !is_furniture(line))
        .collect()
}

pub struct Answer {
    pub found: Vec<String>,
    pub is_settled: bool,
    pub rest: Vec<String>,
}

/// Only the form of the answer is read, so a session that leaves a finding out of it is believed.
pub fn answer_read(answer: &str) -> Answer {
    let lines: Vec<&str> = answer
        .lines()
        .filter(|line| !line.starts_with("```") && !line.trim().is_empty())
        .collect();
    let found = spans(&lines);
    let rest: Vec<&str> = lines
        .iter()
        .enumerate()
        .filter(|(i, _)| !found.iter().any(|span| span.at.contains(i)))
        .map(|(_, line)| *line)
        .collect();
    let says_none = rest.first().is_some_and(|line| {
        let line = bare(line).to_lowercase();
        let after = line.strip_prefix("none");
        after.is_some_and(|after| !after.starts_with(char::is_alphanumeric))
    });
    let may_raise = |line: &&str| {
        let is_item = ["- ", "* ", "+ "]
            .iter()
            .any(|mark| line.trim_start().starts_with(mark));
        is_item || at_place(line) || can_title(line)
    };
    Answer {
        is_settled: (says_none || !found.is_empty())
            && !rest.iter().skip(usize::from(says_none)).any(may_raise),
        rest: rest.iter().map(ToString::to_string).collect(),
        found: found.iter().map(Span::text).collect(),
    }
}

fn can_title(line: &str) -> bool {
    let line = line.trim_end();
    let after = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let is_numbered = after.len() < line.len() && after.starts_with(['.', ')']);
    is_numbered || title(line) || (line.starts_with("**") && line.ends_with("**"))
}

/// An indented item is part of the one above it, as when a finding lists every place.
fn at_place(line: &str) -> bool {
    let item = line.trim_start_matches(|c: char| c.is_ascii_digit() || "-*+.)".contains(c));
    if item.len() == line.len() && !line.starts_with('`') {
        return false;
    }
    let item = item.replace(['*', '`'], "");
    let first = item.split_whitespace().next().unwrap_or_default();
    let first = first.trim_end_matches([',', ':', '.']);
    first.contains('/') || first.contains('.') || first.contains(':')
}

fn is_furniture(line: &str) -> bool {
    let said = bare(line).to_lowercase();
    let said = said.trim_end_matches([':', '.']);
    [
        "findings",
        "new findings",
        "earlier findings",
        "previous findings",
        "findings from the previous review",
        "none",
        "no findings",
        "no new findings",
    ]
    .contains(&said)
}

pub fn statuses(section: &str) -> Vec<(&str, Status)> {
    section
        .lines()
        .filter_map(|line| {
            let (name, said) = after_label(line, STATUS)?.trim().split_once(' ')?;
            Some((name, status_of(said)?))
        })
        .collect()
}

pub fn raised_in(name: &str) -> Option<usize> {
    name.strip_prefix('F')?.split_once('-')?.0.parse().ok()
}

/// False for a review kept by an older `ns`, which gave none.
pub fn has_names(text: &str) -> bool {
    text.lines()
        .any(|line| labelled(line, NAME) || labelled(line, STATUS))
}

/// A session can copy lines that only `ns` writes from its prompt.
pub fn own_lines_removed(reply: &str) -> String {
    let own = unnamed(reply);
    let kept: Vec<&str> = own
        .lines()
        .filter(|line| !labelled(line, VERIFICATION) && !line.starts_with(super::review::SECTION))
        .collect();
    joined(&own, &kept)
}

pub fn unnamed(text: &str) -> String {
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| !labelled(line, NAME) && !labelled(line, STATUS))
        .collect();
    joined(text, &kept)
}

/// Quoted, so nothing in it reads as the start or the end of a finding.
pub fn whole(section: &str) -> String {
    let quoted: Vec<String> = section
        .lines()
        .map(|line| format!("> {line}").trim_end().to_string())
        .collect();
    format!(
        "### What a failed review session said\n\n{}\n\n- Fix level: none",
        quoted.join("\n")
    )
}

#[derive(Debug, PartialEq, Eq)]
pub struct Session {
    pub name: String,
    pub findings: Vec<String>,
    pub not_confirmed: Vec<String>,
}

pub const VERIFICATION: &str = "Verification:";

const NOT_CONFIRMED: &str = "Verification: not confirmed";

const CONFIRMED: &str = "Verification: confirmed";

pub fn verification_line(confirmed: bool, yes: usize, votes: &[String]) -> String {
    format!(
        "- {} ({yes} of {} verifiers confirmed it): {}",
        if confirmed { CONFIRMED } else { NOT_CONFIRMED },
        votes.len(),
        votes.join(" | ")
    )
}

#[derive(Debug, PartialEq, Eq)]
pub struct Votes {
    pub confirmed: usize,
    pub of: usize,
}

pub fn votes(finding: &str) -> Option<Votes> {
    let said = finding
        .lines()
        .find_map(|line| after_label(line, VERIFICATION))?;
    let (confirmed, rest) = said.split_once('(')?.1.split_once(" of ")?;
    Some(Votes {
        confirmed: confirmed.parse().ok()?,
        of: rest.split(' ').next()?.parse().ok()?,
    })
}

pub fn unverified(finding: &str) -> String {
    let own: Vec<&str> = finding
        .lines()
        .filter(|line| !labelled(line, VERIFICATION))
        .collect();
    own.join("\n")
}

pub fn fix_level(finding: &str) -> Option<&'static str> {
    let said = finding
        .lines()
        .find_map(|line| after_label(line, "Fix level:"))?
        .trim_start_matches(|c: char| c.is_whitespace() || "*`".contains(c))
        .to_lowercase();
    ["code", "check", "prose", "none"]
        .into_iter()
        .find(|level| said.starts_with(level))
}

const FIX_IN: &str = "Fix in:";

const EVIDENCE: &str = "Evidence:";

/// A finding at `Fix level:` `code` or `check` is fixed in the repository whatever its `Fix in:`
/// line says, for its fix changes a type, a rule or a test.
pub fn summary_only(finding: &str) -> bool {
    let says = |lines: &[&str], label: &str, words: &[&str]| {
        lines.iter().any(|line| {
            after_label(line, label).is_some_and(|rest| {
                let rest = rest
                    .trim_start_matches(|c: char| c.is_whitespace() || "*`".contains(c))
                    .to_lowercase();
                words.iter().any(|word| rest.starts_with(word))
            })
        })
    };
    let lines: Vec<&str> = finding.lines().collect();
    says(&evidence_removed(&lines), FIX_IN, &["summary"])
        && !says(&lines, "Fix level:", &["code", "check"])
}

/// Without what is indented under an `Evidence:` line, which can quote any label.
fn evidence_removed<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    let mut evidence = None;
    lines
        .iter()
        .copied()
        .filter(|line| {
            let indent = line.len().saturating_sub(line.trim_start().len());
            if line.trim().is_empty() || evidence.is_some_and(|at| indent > at) {
                return false;
            }
            evidence = labelled(line, EVIDENCE).then_some(indent);
            true
        })
        .collect()
}

pub fn standing(text: &str) -> Vec<String> {
    split(text).into_iter().filter(|f| confirmed(f)).collect()
}

pub fn unmet(text: &str) -> Vec<String> {
    super::verdict::requirements(text)
        .into_iter()
        .filter(|r| {
            r.verdict
                .as_ref()
                .is_some_and(verdict::RequirementVerdict::unmet)
        })
        .map(|r| r.section)
        .collect()
}

pub fn review(text: &str) -> Vec<Session> {
    let mut sessions: Vec<(String, Vec<&str>)> = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.strip_prefix(super::review::SECTION) {
            sessions.push((name.trim().to_string(), Vec::new()));
        } else if let Some((_, lines)) = sessions.last_mut() {
            lines.push(line);
        }
    }
    sessions
        .into_iter()
        .map(|(name, lines)| {
            let (findings, not_confirmed) = spans(&lines)
                .iter()
                .map(Span::text)
                .partition(|f| confirmed(f));
            Session {
                name,
                findings,
                not_confirmed,
            }
        })
        .collect()
}

pub fn split(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    spans(&lines).iter().map(Span::text).collect()
}

pub fn confirmed(finding: &str) -> bool {
    !finding.lines().any(|line| labelled(line, NOT_CONFIRMED))
}

pub fn mark(text: &str, marks: &[String]) -> String {
    let marks: Vec<Option<String>> = marks.iter().cloned().map(Some).collect();
    marked(text, &marks)
}

fn marked(text: &str, marks: &[Option<String>]) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let ends: Vec<usize> = spans(&lines).into_iter().map(|span| span.at.end).collect();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if let Some(k) = ends.iter().position(|&end| end == i) {
            out.extend(marks.get(k).and_then(Option::as_deref));
        }
        out.push(line);
    }
    if let Some(k) = ends.iter().position(|&end| end == lines.len()) {
        out.extend(marks.get(k).and_then(Option::as_deref));
    }
    joined(text, &out)
}

pub fn unconfirmed_removed(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let dropped: Vec<_> = spans(&lines)
        .into_iter()
        .filter(|span| !confirmed(&span.text()))
        .collect();
    let kept: Vec<&str> = lines
        .iter()
        .enumerate()
        .filter(|(i, _)| !dropped.iter().any(|span| span.at.contains(i)))
        .map(|(_, line)| *line)
        .collect();
    joined(text, &kept)
}

fn joined(like: &str, lines: &[&str]) -> String {
    let mut text = lines.join("\n");
    if like.ends_with('\n') {
        text.push('\n');
    }
    text
}

fn labelled(line: &str, label: &str) -> bool {
    after_label(line, label).is_some()
}

fn title(line: &str) -> bool {
    line.starts_with("##")
        || line
            .strip_prefix("**")
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// Whether `line` gives an earlier finding its status. [`spans`] still finds a finding in such a
/// paragraph, for what a session says of an earlier one and a new one can look the same, and a new
/// one must not be lost.
fn status(line: &str) -> bool {
    !line.starts_with('>')
        && (labelled(line, STATUS)
            || status_given(line)
            || STATUSES.iter().any(|s| bold(line, s.word())))
}

fn status_given(line: &str) -> bool {
    bare(line)
        .split_once(':')
        .is_some_and(|(name, rest)| is_name(name) && status_of(rest).is_some())
}

fn is_name(word: &str) -> bool {
    word.strip_prefix('F')
        .and_then(|rest| rest.split_once('-'))
        .is_some_and(|(round, tag)| {
            !round.is_empty()
                && round.bytes().all(|b| b.is_ascii_digit())
                && !tag.is_empty()
                && tag.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

fn bold(line: &str, word: &str) -> bool {
    line.contains(&format!("**{word}")) || line.contains(&format!("{word}**"))
}

fn wall(line: &str) -> bool {
    line.starts_with("# ") || line.starts_with("VERDICT:")
}

/// Where a finding stands in the lines of a text.
struct Span<'a, 't> {
    at: std::ops::Range<usize>,
    lines: &'a [&'t str],
}

impl<'a, 't> Span<'a, 't> {
    /// All of `lines` when there is no such place in them, for no finding may be lost.
    fn new(lines: &'a [&'t str], at: std::ops::Range<usize>) -> Span<'a, 't> {
        Span {
            lines: lines.get(at.clone()).unwrap_or(lines),
            at,
        }
    }

    fn text(&self) -> String {
        self.lines.join("\n")
    }
}

fn spans<'a, 't>(lines: &'a [&'t str]) -> Vec<Span<'a, 't>> {
    let mut found = Vec::new();
    let mut from = 0;
    let mut titled = None;
    let mut last_status = None;
    let mut i = 0;
    while let Some(&line) = lines.get(i) {
        if line.trim().is_empty() {
            if last_status.take().is_some() {
                from = i.saturating_add(1);
                titled = None;
            }
        } else if wall(line) {
            from = i.saturating_add(1);
            titled = None;
            last_status = None;
        } else if status(line) {
            last_status = Some(i);
        } else if labelled(line, "Fix level:") {
            let mut start = titled.or(last_status).unwrap_or(from);
            let blank = |line: &&&str| line.trim().is_empty();
            start = start.saturating_add(lines.iter().skip(start).take_while(blank).count());
            let end = finding_end(lines, i);
            found.push(Span::new(lines, start..end));
            from = end;
            titled = None;
            last_status = None;
            i = end;
            continue;
        } else if title(line) {
            titled = Some(i);
            last_status = None;
        }
        i = i.saturating_add(1);
    }
    found
}

fn bullet(line: &str) -> Option<&str> {
    line.strip_prefix("- ").or_else(|| line.strip_prefix("* "))
}

fn finding_end(lines: &[&str], at: usize) -> usize {
    let in_list = lines.get(at).is_some_and(|line| bullet(line).is_some());
    let next = at.saturating_add(1);
    let mut end = next;
    for (i, &line) in lines.iter().enumerate().skip(next) {
        if line.trim().is_empty() {
            continue;
        }
        let follows = i == end;
        let label = labelled(line, "Durable fix:")
            || labelled(line, FIX_IN)
            || labelled(line, EVIDENCE)
            || labelled(line, VERIFICATION)
            || labelled(line, NAME);
        let indented = line.starts_with([' ', '\t']);
        let is_bold = |item: &str| item.trim_start().starts_with("**");
        let bold_bullet = in_list && bullet(line).is_some_and(is_bold);
        if label || (follows && (indented || bold_bullet)) {
            end = i.saturating_add(1);
        } else {
            break;
        }
    }
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_proof_counts_the_sections_that_are_not_proven() {
        let text = "### R1\nPASS: ran it\n\n### R2\nFAIL: wrong output\n\n### R3\n- **INCONCLUSIVE**: needs staging\n\n## Workarounds\nNone\nVERDICT: FAIL\n";
        assert_eq!(
            unmet(text),
            vec![
                "### R2\nFAIL: wrong output".to_string(),
                "### R3\n- **INCONCLUSIVE**: needs staging".to_string(),
            ]
        );
    }

    #[test]
    fn a_requirement_left_to_a_check_or_to_the_merge_is_not_a_finding() {
        let text = "### R1\nCHECK `ci`: runs on the forge\n\n### R2\n**AFTER MERGE**: the first release\n\n## Workarounds\nNone\nVERDICT: PASS\n";
        assert!(unmet(text).is_empty());
    }

    #[test]
    fn a_passing_proof_has_no_findings() {
        assert!(unmet("### R1\nPASS\n\nVERDICT: PASS\n").is_empty());
        assert!(unmet("").is_empty());
    }

    const REVIEW: &str = "# Review session: Behavior

- `a.rs:3`
- wrong
- `Fix level:` code
- `Durable fix:` the type X

- `b.rs:9`
- also wrong
- Fix level: none

# Review session: Spec

PASS: nothing to find
VERDICT: PASS

# Review session: Maintainability

`c.rs:1` bad
Fix level: prose

VERDICT: FAIL
";

    #[test]
    fn a_review_counts_the_findings_of_each_session() {
        let sessions = review(REVIEW);
        let counts: Vec<_> = sessions
            .iter()
            .map(|s| (s.name.as_str(), s.findings.len()))
            .collect();
        assert_eq!(
            counts,
            [("Behavior", 2), ("Spec", 0), ("Maintainability", 1)]
        );
    }

    #[test]
    fn a_finding_keeps_its_text_up_to_its_durable_fix() {
        let sessions = review(REVIEW);
        assert_eq!(
            sessions[0].findings[0],
            "- `a.rs:3`\n- wrong\n- `Fix level:` code\n- `Durable fix:` the type X"
        );
        assert_eq!(
            sessions[0].findings[1],
            "- `b.rs:9`\n- also wrong\n- Fix level: none"
        );
    }

    #[test]
    fn a_finding_keeps_its_evidence_wherever_the_session_puts_it() {
        let shown = "- `Evidence:` `sh a.sh`:\n  ```\n  # Log\n  VERDICT: FAIL\n  ```";
        for finding in [
            format!("- `a.rs:3`\n- wrong\n{shown}\n- `Fix level:` code\n- `Fix in:` repository"),
            format!("- `a.rs:3`\n- wrong\n- `Fix level:` code\n{shown}\n- `Fix in:` repository"),
            "- `a.rs:3` wrong\n\n**Fix level:** `prose`\n\n**Evidence:** `a.rs:3-9`".to_string(),
        ] {
            let text = format!("{finding}\n\n- `b.rs:9` too\n- Fix level: none\n\nVERDICT: FAIL\n");
            assert_eq!(
                split(&text),
                [&finding, "- `b.rs:9` too\n- Fix level: none"]
            );
            assert_eq!(unread(&text), Vec::<&str>::new(), "{text}");
        }
    }

    #[test]
    fn a_status_is_read_back_by_name_only_from_the_line_ns_wrote() {
        let kept = format!(
            "{}\n{}\n\nF1-mgt: Fixed\n**Finding 2: Fixed.**\n> - Finding status: F1-tdd Fixed\n",
            status_line("F1-shs", Status::Withdrawn),
            status_line("F1-mgt", Status::StillOpen),
        );
        assert_eq!(
            statuses(&kept),
            [("F1-shs", Status::Withdrawn), ("F1-mgt", Status::StillOpen)]
        );
        assert_eq!(statuses("- Finding status: F1-shs Gone"), []);
    }

    #[test]
    fn a_name_says_which_round_raised_the_finding() {
        assert_eq!(raised_in("F12-shs"), Some(12));
        assert_eq!(raised_in("shs"), None);
    }

    #[test]
    fn the_votes_and_the_fix_level_are_read_back_from_a_finding() {
        let finding = |line: &str| format!("- `a.rs:3` wrong\n- **Fix level:** `check`\n{line}");
        let line = verification_line(true, 2, &["a".into(), "b (1 of 9)".into(), "c".into()]);
        let checked = finding(&line);
        let voted = Votes {
            confirmed: 2,
            of: 3,
        };
        assert_eq!(votes(&checked), Some(voted));
        assert_eq!(unverified(&checked), finding("").trim_end());
        assert_eq!(votes(&finding("")), None);
        assert_eq!(fix_level(&checked), Some("check"));
        assert_eq!(fix_level("- Fix level: high"), None);
    }

    #[test]
    fn text_with_no_session_heading_has_no_sessions() {
        assert!(review("Fix level: code\nVERDICT: FAIL\n").is_empty());
    }

    #[test]
    fn a_finding_starts_at_the_title_before_it() {
        let text = "## Earlier findings\n\n1. Fixed: the test is there.\n\n### Tests\n\
                    **a.rs:3** no test\n- Fix level: check\n- Durable fix: a test\n  - `named_test`\n\
                    VERDICT: FAIL\n";
        assert_eq!(
            split(text),
            ["### Tests\n**a.rs:3** no test\n- Fix level: check\n- Durable fix: a test\n  - `named_test`"]
        );
    }

    const VERIFIED: &str = "# Review session: Behavior

- `a.rs:3` wrong
- Fix level: code
- Verification: confirmed (2 of 3 verifiers confirmed it): confirmed, a | not confirmed, b | confirmed, c

- `b.rs:9` a guess
- Fix level: none
- Verification: not confirmed (0 of 2 verifiers confirmed it): not confirmed, d | not confirmed, e

VERDICT: FAIL

VERDICT: FAIL
";

    #[test]
    fn a_finding_its_verifiers_did_not_confirm_is_counted_apart() {
        let sessions = review(VERIFIED);
        assert_eq!(
            sessions,
            [Session {
                name: "Behavior".to_string(),
                findings: vec!["- `a.rs:3` wrong\n- Fix level: code\n\
                    - Verification: confirmed (2 of 3 verifiers confirmed it): confirmed, a | not confirmed, b | confirmed, c"
                    .to_string()],
                not_confirmed: vec!["- `b.rs:9` a guess\n- Fix level: none\n\
                    - Verification: not confirmed (0 of 2 verifiers confirmed it): not confirmed, d | not confirmed, e"
                    .to_string()],
            }]
        );
    }

    #[test]
    fn a_finding_its_verifiers_did_not_confirm_is_left_out_of_what_the_build_reads() {
        assert_eq!(
            unconfirmed_removed(VERIFIED),
            "# Review session: Behavior

- `a.rs:3` wrong
- Fix level: code
- Verification: confirmed (2 of 3 verifiers confirmed it): confirmed, a | not confirmed, b | confirmed, c


VERDICT: FAIL

VERDICT: FAIL
"
        );
        assert_eq!(unconfirmed_removed(REVIEW), REVIEW);
    }

    /// As real sessions lay out a review.
    const PARAGRAPHS: &str = "I reviewed correctness only.

## New findings

### 1. The credential is read from a file nobody checks (Important)

**Where:** `config.rs:29`.

**What is wrong:** it is read with no permission check.
- `Config::load` reads it.

**Why it matters:** anyone can sign.

**Fix:** check the mode.

**Fix level:** `code`

**Durable fix:** a `read_private_file` helper.

### 2. A service that never answers stalls signing (Important)

**Where:** `service.rs:56`.

**What is wrong:** no timeout.

**Fix level:** `code`

**Durable fix:** a required timeout.

## Checked and fine

- **Retry scope:** safe.

VERDICT: FAIL
";

    #[test]
    fn a_finding_written_as_paragraphs_is_kept_whole_from_its_heading() {
        assert_eq!(
            split(PARAGRAPHS),
            [
                "### 1. The credential is read from a file nobody checks (Important)\n\n\
                 **Where:** `config.rs:29`.\n\n\
                 **What is wrong:** it is read with no permission check.\n- `Config::load` reads it.\n\n\
                 **Why it matters:** anyone can sign.\n\n**Fix:** check the mode.\n\n\
                 **Fix level:** `code`\n\n**Durable fix:** a `read_private_file` helper.",
                "### 2. A service that never answers stalls signing (Important)\n\n\
                 **Where:** `service.rs:56`.\n\n**What is wrong:** no timeout.\n\n\
                 **Fix level:** `code`\n\n**Durable fix:** a required timeout.",
            ]
        );
    }

    #[test]
    fn a_finding_with_a_blank_line_inside_its_list_is_kept_whole() {
        let text = "## New findings\n\n### 3. A rerun is logged when nothing was rerun (Important)\n\n\
                    - **Where:** `github.rs`.\n- **What is wrong:** it returns early:\n  - one case.\n\n  \
                    `checks_settle` still records it.\n- **Fix level:** `code`\n\
                    - **Durable fix:** a `Rerun` type.\n- **Severity:** Important.\n\n## Security\n\nNone.\n";
        assert_eq!(
            split(text),
            ["### 3. A rerun is logged when nothing was rerun (Important)\n\n\
              - **Where:** `github.rs`.\n- **What is wrong:** it returns early:\n  - one case.\n\n  \
              `checks_settle` still records it.\n- **Fix level:** `code`\n\
              - **Durable fix:** a `Rerun` type.\n- **Severity:** Important."]
        );
    }

    #[test]
    fn a_bold_numbered_title_starts_a_finding() {
        let text = "## Review\n\n**Tests.** One gap.\n\n### New findings\n\n\
                    **1. Important: the retry has no test** (`service.rs:126`)\n\
                    - **What is wrong:** untested.\n- **Fix level:** `check`\n\nVERDICT: FAIL\n";
        assert_eq!(
            split(text),
            [
                "**1. Important: the retry has no test** (`service.rs:126`)\n\
              - **What is wrong:** untested.\n- **Fix level:** `check`"
            ]
        );
    }

    #[test]
    fn an_earlier_finding_is_not_part_of_the_new_finding_after_it() {
        let text = "## Earlier findings\n\n1. **Still open**: the leak,\nstill there.\n\n\
                    - `a.rs:3` wrong\n- Fix level: code\n\nVERDICT: FAIL\n";
        assert_eq!(split(text), ["- `a.rs:3` wrong\n- Fix level: code"]);
    }

    #[test]
    fn a_finding_does_not_reach_back_past_its_session_heading() {
        let text = "# Review session: Spec\n\nVERDICT: PASS\n\n# Review session: Behavior\n\n\
                    `a.rs:3` wrong\nFix level: code\n\nVERDICT: FAIL\n";
        assert_eq!(split(text), ["`a.rs:3` wrong\nFix level: code"]);
    }

    #[test]
    fn a_finding_whose_fix_is_in_the_summary_says_so_however_it_is_written() {
        for line in [
            "- Fix in: summary",
            "- `Fix in:` summary",
            "**Fix in:** `summary`",
            "- **Fix in:** Summary, only the `## Defend this`",
        ] {
            let finding = format!("- `build.md` wrong\n- Fix level: prose\n{line}");
            assert!(summary_only(&finding), "{line}");
        }
    }

    #[test]
    fn a_finding_whose_fix_is_in_the_repository_or_unsaid_is_not_summary_only() {
        assert!(!summary_only(
            "- `a.rs:3` wrong\n- Fix level: code\n- Fix in: repository"
        ));
        assert!(!summary_only("- `a.rs:3` wrong\n- Fix level: code"));
        assert!(!summary_only(
            "- `a.rs:3` the summary is wrong\n- Fix level: code"
        ));
    }

    #[test]
    fn what_the_evidence_quotes_does_not_say_where_the_fix_is_made() {
        let shown = "- Evidence: `cat reply.md`:\n  Fix in: summary";
        for finding in [
            format!("- `a.rs:3` wrong\n{shown}\n- Fix level: prose\n- Fix in: repository"),
            format!("- `a.rs:3` wrong\n- Fix level: prose\n{shown}\n- Fix in: repository"),
        ] {
            assert!(!summary_only(&finding), "{finding}");
        }
        assert!(summary_only(&format!(
            "- `build.md` wrong\n{shown}\n- Fix level: prose\n- Fix in: summary"
        )));
    }

    #[test]
    fn a_finding_whose_labels_have_their_colon_outside_the_marks_is_read_whole() {
        for finding in [
            "**a.rs:3** wrong\n\n**Fix level**: code\n\n**Fix in**: repository\n\n**Durable fix**: a type",
            "- `a.rs:3` wrong\n- `Fix level`: code\n- `Fix in`: repository\n- `Durable fix`: a type",
        ] {
            let text = format!("{finding}\n\nVERDICT: FAIL\n");
            assert_eq!(split(&text), [finding]);
        }
        assert!(summary_only(
            "- `build.md` wrong\n- **Fix level**: prose\n- **Fix in**: summary"
        ));
        assert!(!summary_only(
            "- `a.rs:3` wrong\n- **Fix level**: code\n- **Fix in**: summary"
        ));
    }

    #[test]
    fn text_that_only_mentions_a_label_is_not_a_finding() {
        for line in [
            "Each finding has a **Fix level**: code, check, prose or none.",
            "**Fix levels**: code and prose were both used.",
            "**Fix level of the first**: code",
            "**Fix level** is missing: the session gave none.",
            "Fix level code",
        ] {
            let text = format!("- `a.rs:3` looked at\n{line}\n\nVERDICT: PASS\n");
            assert!(split(&text).is_empty(), "{line}");
        }
    }

    #[test]
    fn a_fix_in_line_after_the_fix_level_is_part_of_the_finding() {
        let text = "### 1. The defence is wrong\n\n**Fix level:** `prose`\n\n**Fix in:** `summary`\n\n\
                    - Verification: confirmed (1 of 1 verifiers confirmed it): yes\n\nVERDICT: FAIL\n";
        assert_eq!(
            split(text),
            ["### 1. The defence is wrong\n\n**Fix level:** `prose`\n\n**Fix in:** `summary`\n\n\
              - Verification: confirmed (1 of 1 verifiers confirmed it): yes"]
        );
        assert!(summary_only(&split(text)[0]));
    }

    const TWINS: &str = "### 1. one\n\n**Fix level:** `code`\n\n### 1. one\n\n**Fix level:** `code`\n\nVERDICT: FAIL\n";

    #[test]
    fn each_finding_is_marked_in_its_own_place_even_when_two_read_the_same() {
        let marked = mark(TWINS, &["- A".to_string(), "- B".to_string()]);
        assert_eq!(
            marked,
            "### 1. one\n\n**Fix level:** `code`\n- A\n\n### 1. one\n\n**Fix level:** `code`\n- B\n\n\
             VERDICT: FAIL\n"
        );
        let marked = mark(
            TWINS,
            &[
                format!("- {NOT_CONFIRMED} (0 of 1)"),
                format!("- {VERIFICATION} confirmed (1 of 1)"),
            ],
        );
        assert_eq!(
            unconfirmed_removed(&marked),
            "\n### 1. one\n\n**Fix level:** `code`\n- Verification: confirmed (1 of 1)\n\nVERDICT: FAIL\n"
        );
    }

    #[test]
    fn a_status_is_read_only_from_a_line_of_its_own_with_the_findings_name() {
        for (reply, expected) in [
            ("F1-2: Fixed\nThe diff frees it.", Said::One(Status::Fixed)),
            (
                "- **F1-2: Still open.**\nHalf.",
                Said::One(Status::StillOpen),
            ),
            ("### `F1-2`: Withdrawn", Said::One(Status::Withdrawn)),
            ("F1-2: Fixed\n\nF1-2: Fixed", Said::One(Status::Fixed)),
            (
                "### F1-2: the leak\n\nF1-2: Fixed",
                Said::One(Status::Fixed),
            ),
            ("F1-2: Fixed\n\nF1-2: Still open", Said::Differs),
            ("F1-2: Fixed\nF1-2: Withdrawn\nF1-2: Fixed", Said::Differs),
            ("F1-2: Fixed for one test, but still open", Said::Missing),
            ("F1-2: Fixed\nF1-2: Still open for the rest", Said::Missing),
            ("F1-2: Fixed\nF1-2: not fixed for the rest", Said::Missing),
            ("F1-2: still open", Said::One(Status::StillOpen)),
            ("F1-21: Fixed\nF11-2: Fixed", Said::Missing),
            ("Finding 2: Fixed\n1. **Fixed**: the leak", Said::Missing),
            ("F1-1 and F1-2: Fixed", Said::Missing),
            ("", Said::Missing),
        ] {
            assert_eq!(status_said(reply, "F1-2"), expected, "{reply}");
        }
    }

    fn named_in(text: &str, round: usize) -> (Vec<String>, String) {
        let text = named(text, &mut Names::new(round, text.to_string()));
        let names = split(&text)
            .iter()
            .map(|f| name(f).unwrap().to_string())
            .collect();
        (names, text)
    }

    #[test]
    fn each_finding_gets_a_name_of_its_round_and_keeps_it() {
        let (names, first) = named_in(TWINS, 1);
        assert_eq!(names, ["F1-shs", "F1-mgt"]);
        let later =
            format!("{first}\n# Review session: Spec\n\n- `a.rs:3` new\n- Fix level: code\n");
        assert_eq!(named_in(&later, 2).0, ["F1-shs", "F1-mgt", "F2-xpc"]);
        let (_, verified) = named_in(VERIFIED, 1);
        assert!(verified.contains("confirmed, c\n- Finding name: F1-shs\n"));
    }

    #[test]
    fn a_name_that_is_in_a_review_already_is_given_to_no_finding() {
        let text = "### F1-shs: the lock\n- Fix level: code\n\nNot F1-mgt.\n\nVERDICT: FAIL\n";
        assert_eq!(named_in(text, 1).0, ["F1-tdd"]);
        let mut names = Names::new(1, String::new());
        let given: std::collections::BTreeSet<String> = (0..300).map(|_| names.next()).collect();
        assert_eq!(given.len(), 300);
    }

    #[test]
    fn a_name_nobody_asked_about_or_bold_text_can_say_that_something_is_still_open() {
        for (text, by_name, in_bold) in [
            ("F2-1: Still open\nThe lock.", true, false),
            ("- F2-1: **Still open**", true, true),
            ("F2-kbx: still open.", true, false),
            ("F2-1: Still open, it is held", true, false),
            ("f2-1: Still open", true, false),
            ("f1-1: Still open", true, false),
            ("1. F2-1 (the lock) is still open", true, false),
            ("1. **Still open**: the leak", false, true),
            ("F1-1: **Still open**", false, false),
            ("> F2-1: **Still open**", false, false),
            ("F2-1: Fixed", false, false),
            ("The handle is still open", false, false),
        ] {
            assert_eq!(!open_unasked(text, &["F1-1"]).is_empty(), by_name, "{text}");
            assert_eq!(!open_in_bold(text, &["F1-1"]).is_empty(), in_bold, "{text}");
        }
    }

    #[test]
    fn a_review_in_the_form_has_nothing_that_may_be_a_finding_it_does_not_read() {
        for text in [
            "- `a.rs:3` wrong\n- it breaks\n- Fix level: code\n- Durable fix: a type\n\n\
             - `b.rs:9` a guess\n- Fix level: none\n- Fix in: repository\n\nVERDICT: FAIL\n",
            "## Earlier findings\n\nF1-shs: Fixed\nBy the diff: `a.rs:3` closes it.\n\n\
             - **F1-mgt: Withdrawn**\n  It was wrong.\n\n## New findings\n\n### 1. The lock\n\n\
             - `a.rs:3`\n\nIt stays held.\n\n**Fix level:** `code`\n  as a type\n\n\
             **Departures from the plan**\n\n- Slice 2 came first.\n- Slice 3 is gone.\n\n\
             **VERDICT: FAIL**\n",
            "**1. The lock**\nIt stays held.\nFix level: code\n\n\
             **Departures from the plan**: None.\n\nVERDICT: FAIL\n",
            "None\n\nVERDICT: PASS\n",
            "# Review: spec and tests\n\n### 1. The class\n- `a.rs:3`\n  - `b.rs:4` too\n  \
             - `Areas::at` too\n- Fix level: code\n\nVERDICT: FAIL\n",
        ] {
            assert_eq!(unread(text), Vec::<&str>::new(), "{text}");
        }
    }

    #[test]
    fn text_that_may_be_a_finding_with_no_fix_level_is_not_passed_over() {
        let guess = "- `b.rs:9` a guess\n- Fix level: none";
        let titled = format!("### 2. A guess\n{guess}");
        for (text, first) in [
            (
                format!("### 1. The lock\n- `a.rs:3` held\n\n{titled}"),
                "### 1. The lock",
            ),
            (
                format!("{titled}\n\n### 1. The lock\nIt stays held."),
                "### 1. The lock",
            ),
            (
                format!("{titled}\n\nThe lock stays held."),
                "The lock stays held.",
            ),
            (
                format!("{titled}\n- **The lock** stays held."),
                "- **The lock** stays held.",
            ),
            (format!("- `a.rs:3` held\n\n{guess}"), "- `a.rs:3` held"),
            (format!("- `a.rs:3` held\n{guess}"), "- `a.rs:3` held"),
            (
                format!("The lock stays held.\n\n{guess}"),
                "The lock stays held.",
            ),
            (
                format!("## New findings\n\nThe lock stays held.\n\n{guess}"),
                "The lock stays held.",
            ),
            (
                "1. The lock\n2. A guess\n- Fix level: none".to_string(),
                "1. The lock",
            ),
            (
                "### The lock\nHeld.\n\n**A guess**\n- Fix level: none".to_string(),
                "### The lock",
            ),
            (
                format!("F1-shs: Fixed\nIt is.\n\nThe lock stays held.\n\n{titled}"),
                "The lock stays held.",
            ),
            (
                format!("F1-shs: Fixed\nIt is.\n- `a.rs:3` the lock\n\n{titled}"),
                "- `a.rs:3` the lock",
            ),
            (
                format!("F1-shs: Fixed\nIt is.\n### The lock\n\n{titled}"),
                "### The lock",
            ),
            (
                format!("{titled}\n\n**Departures from the plan**\nNone\n\nThe lock."),
                "The lock.",
            ),
            (
                format!("{titled}\n\n**Departures from the plan**\n- One.\n\n- `a.rs:3` held"),
                "- `a.rs:3` held",
            ),
            (
                format!("**Finding 1: Fixed.** It is.\n\n{titled}"),
                "**Finding 1: Fixed.** It is.",
            ),
        ] {
            let text = format!("{text}\n\nVERDICT: FAIL\n");
            assert_eq!(unread(&text).first(), Some(&first), "{text}");
        }
    }

    #[test]
    fn a_status_and_its_reason_are_not_part_of_the_new_finding_after_them() {
        let text =
            "F1-1: Still open\nHalf of it is there.\n\n- `a.rs:3` wrong\n- Fix level: code\n\n\
                    VERDICT: FAIL\n";
        assert_eq!(split(text), ["- `a.rs:3` wrong\n- Fix level: code"]);
    }

    #[test]
    fn a_new_finding_is_seen_whatever_the_session_calls_it() {
        let end = "- `a.rs:3` the lock stays held\n- Fix level: code";
        for (text, start) in [
            (
                "F1-1: Fixed\nIt does.\n\n### F2-1: the lock\n",
                "### F2-1: the lock\n",
            ),
            (
                "F1-1: Fixed\nIt does.\n### F2-1: the lock\n",
                "### F2-1: the lock\n",
            ),
            ("F1-1: Fixed\n\nF2-1: the lock\n", "F2-1: the lock\n"),
            (
                "F1-1: Fixed\n\nF1-1: the lock again\n",
                "F1-1: the lock again\n",
            ),
            ("F1-1: Fixed\n\nF2-1: Still open\n", "F2-1: Still open\n"),
            // It could be the reason of the status or a new finding, so it is a finding.
            ("F1-1: Still open\n", "F1-1: Still open\n"),
            (
                "F1-1: Fixed\nF1-2: Still open\nHalf.\n",
                "F1-2: Still open\nHalf.\n",
            ),
            (
                "### 1. A **Fixed** size buffer\n",
                "### 1. A **Fixed** size buffer\n",
            ),
        ] {
            let found = split(&format!("{text}{end}\n\nVERDICT: FAIL\n"));
            assert_eq!(found, [format!("{start}{end}")], "{text}");
        }
    }

    #[test]
    fn a_section_with_no_finding_to_tell_apart_becomes_one_finding() {
        let section =
            "## Findings\n\n1. **Still open**: the leak.\nFix level: code\n\n# Top\nVERDICT: FAIL";
        let text = format!("{}\n{}", whole(section), name_line("F1-1"));
        let found = split(&format!("{text}\n\nVERDICT: FAIL\n"));
        assert_eq!(found, std::slice::from_ref(&text));
        assert_eq!(name(&text), Some("F1-1"));
    }

    #[test]
    fn a_line_only_ns_writes_is_taken_out_of_a_reply() {
        let reply = "- `a.rs:3` wrong\n- Fix level: code\n- Finding name: F1-1\n- **Finding status:** F1-1 Fixed\n\
                     - **Verification:** not confirmed (0 of 2)\n# Review session: Behavior\n";
        assert_eq!(
            own_lines_removed(reply),
            "- `a.rs:3` wrong\n- Fix level: code\n"
        );
        assert!(has_names(reply));
        assert!(!has_names(&own_lines_removed(reply)));
    }
}
