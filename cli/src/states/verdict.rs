//! The last line of a check's evidence says how the check ended.

use super::{markdown, musts};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The work meets the unit.
    Pass,
    /// The work does not meet the unit.
    Fail,
    /// No requirement failed, but at least one could not be proven from the workspace.
    Inconclusive,
    /// The check itself went wrong, so it says nothing about the work.
    Error,
}

impl Verdict {
    /// The last line of evidence that says it. The one table of verdicts and their words.
    pub fn line(&self) -> &'static str {
        match self {
            Verdict::Pass => PASS_LINE,
            Verdict::Fail => FAIL_LINE,
            Verdict::Inconclusive => INCONCLUSIVE_LINE,
            Verdict::Error => ERROR_LINE,
        }
    }

    /// The word after [`VERDICT_PREFIX`] that says it.
    pub fn word(&self) -> &'static str {
        self.line().strip_prefix(VERDICT_PREFIX).unwrap_or_default()
    }
}

/// What every verdict line starts with.
pub const VERDICT_PREFIX: &str = "VERDICT: ";

/// Whether `line` is a verdict line, however it is indented.
pub fn is_verdict_line(line: &str) -> bool {
    line.trim_start().starts_with(VERDICT_PREFIX)
}

pub const PASS_LINE: &str = "VERDICT: PASS";
pub const FAIL_LINE: &str = "VERDICT: FAIL";
pub const INCONCLUSIVE_LINE: &str = "VERDICT: INCONCLUSIVE";
pub const ERROR_LINE: &str = "VERDICT: ERROR";

/// The verdict on the last non-empty line of `evidence`, if that line is one. The line may be
/// wrapped in `**` or `__` emphasis or backticks and end with one full stop, but its words must be
/// exact.
pub fn parse(evidence: &str) -> Option<Verdict> {
    match unmarked(evidence.lines().rev().find(|l| !l.trim().is_empty())?) {
        PASS_LINE => Some(Verdict::Pass),
        FAIL_LINE => Some(Verdict::Fail),
        INCONCLUSIVE_LINE => Some(Verdict::Inconclusive),
        ERROR_LINE => Some(Verdict::Error),
        _ => None,
    }
}

/// `line`, trimmed, without the emphasis or code marks that wrap it or one full stop at its end.
fn unmarked(line: &str) -> &str {
    let mut line = line.trim();
    let mut stopped = false;
    loop {
        if let Some(rest) = line.strip_suffix('.').filter(|_| !stopped) {
            line = rest;
            stopped = true;
        } else if let Some(rest) = ["**", "__", "`"]
            .iter()
            .find_map(|mark| line.strip_prefix(mark)?.strip_suffix(mark))
        {
            line = rest;
        } else {
            return line;
        }
    }
}

/// What starts the line a proof ends in, with a word of [`VERDICT_PREFIX`]'s after it. The same reply
/// goes on with findings and ends in a verdict line of its own.
pub const EVIDENCE_PREFIX: &str = "EVIDENCE: ";

/// The two parts of the reply of a session that proved the requirements and reviewed the change.
#[derive(Debug, PartialEq, Eq)]
pub struct EvidenceSplit {
    pub evidence: String,
    pub verdict: Verdict,
    /// What it said after the evidence.
    pub rest: String,
}

/// Splits `text` at its one line, outside code, that says how the evidence before it ended.
/// `None` when it has no such line or more than one: which part is which is then a guess.
pub fn evidence_split(text: &str) -> Option<EvidenceSplit> {
    let lines: Vec<&str> = text.lines().collect();
    let found: Vec<(usize, Verdict)> = markdown::lines(text)
        .into_iter()
        .enumerate()
        .filter(|(_, (_, is_code))| !is_code)
        .filter_map(|(i, (line, _))| Some((i, evidence_verdict(line)?)))
        .collect();
    match found.as_slice() {
        [(at, verdict)] => Some(EvidenceSplit {
            evidence: lines[..*at].join("\n"),
            verdict: verdict.clone(),
            rest: lines[at + 1..].join("\n").trim_start().to_string(),
        }),
        _ => None,
    }
}

fn evidence_verdict(line: &str) -> Option<Verdict> {
    let word = unmarked(line).strip_prefix(EVIDENCE_PREFIX)?;
    [Verdict::Pass, Verdict::Fail, Verdict::Inconclusive]
        .into_iter()
        .find(|v| v.word() == word)
}

macro_rules! check_word {
    () => {
        "CHECK"
    };
}

/// The word that starts the verdict line of a requirement left to a check of the change request.
pub const CHECK_WORD: &str = check_word!();

/// The verdict line of a requirement left to a check of the change request, as the session
/// writes it.
pub const CHECK_FORMAT: &str = concat!(check_word!(), " `<name>`: <why>");

/// The words that start the verdict line of a requirement only a merge can show.
pub const AFTER_MERGE_WORDS: &str = "AFTER MERGE";

macro_rules! no_page_words {
    () => {
        "NO PAGE:"
    };
}

/// The line of a proof of a UI change that has no page to show, as the session writes it.
pub const NO_PAGE_FORMAT: &str = concat!(no_page_words!(), " <why>");

/// Whether a line of `text` says there is no page to show and why, however it is bulleted or
/// bolded.
pub fn declares_no_page(text: &str) -> bool {
    declared(text, no_page_words!()).is_some()
}

macro_rules! proved_all_words {
    () => {
        "PROVED ALL:"
    };
}

/// The line of a proof that was asked to prove only some requirements again and proved
/// them all, as the session writes it.
pub const PROVED_ALL_FORMAT: &str = concat!(proved_all_words!(), " <why>");

/// Why a proof asked to prove only some requirements again proved them all, when a line of
/// `text` says it did.
pub fn proved_all(text: &str) -> Option<&str> {
    declared(text, proved_all_words!())
}

/// What `line` says after `label`, when it starts with it, however it is bulleted, bolded or quoted.
/// The colon a label ends in may be inside its bold or code marks or right after them.
pub fn after_label<'a>(line: &'a str, label: &str) -> Option<&'a str> {
    let line = line.trim_start_matches(|c: char| c.is_whitespace() || "-*`".contains(c));
    line.strip_prefix(label).or_else(|| {
        line.strip_prefix(label.strip_suffix(':')?)?
            .trim_start_matches(['*', '`'])
            .strip_prefix(':')
    })
}

/// What the first line of `text` that starts with `words` says after them, however it is bulleted
/// or bolded. `None` when no line says anything after them.
fn declared<'a>(text: &'a str, words: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let why =
            after_label(line, words)?.trim_matches(|c: char| c.is_whitespace() || "*`".contains(c));
        (!why.is_empty()).then_some(why)
    })
}

macro_rules! missing_screenshot_words {
    () => {
        "MISSING SCREENSHOT:"
    };
}

/// The line of a requirement the repository's browser tests could not prove, because they take no
/// screenshot of a step it names, as the session writes it.
pub const MISSING_SCREENSHOT_FORMAT: &str =
    concat!(missing_screenshot_words!(), " <the page and step>");

/// The steps `section` says the browser tests take no screenshot of, one for each
/// `MISSING SCREENSHOT:` line, however it is bulleted or bolded.
pub fn missing_screenshots(section: &str) -> Vec<String> {
    section
        .lines()
        .filter_map(|line| {
            let step = after_label(line, missing_screenshot_words!())?
                .trim_matches(|c: char| c.is_whitespace() || c == '*');
            (!step.is_empty()).then(|| step.to_string())
        })
        .collect()
}

/// The heading a proof puts its unproven Should and Could requirements under.
pub const NOT_PROVEN_HEADING: &str = "Not proven (Should, Could)";

/// How a proof judged one requirement, from the first line of its section that starts
/// with a verdict, except that a section that mentions `CHECK` is never a plain PASS (see
/// `section_verdict`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequirementVerdict {
    Pass,
    Fail,
    Inconclusive,
    /// Left to the named checks of the change request, one per CHECK line, each of which `ship`
    /// waits on.
    Check(Vec<String>),
    /// Only the merge, or what happens after it, can show it. It does not count against the
    /// proof, and is checked once the change has merged.
    AfterMerge,
    /// The section mentions `CHECK` on a line that is not a CHECK line naming one check in
    /// backticks (a PASS line or the heading included), or has a CHECK line but its first verdict
    /// is FAIL or INCONCLUSIVE, so `ship` could not wait on that check.
    /// Unmet, and a passing proof with one, whether a Must, Should or Could, is refused,
    /// so a slip in the format does not let the unit merge without waiting.
    Unreadable,
}

impl RequirementVerdict {
    /// Whether it leaves the requirement unmet, so the proof counts it as a finding.
    pub fn unmet(&self) -> bool {
        match self {
            RequirementVerdict::Fail
            | RequirementVerdict::Inconclusive
            | RequirementVerdict::Unreadable => true,
            RequirementVerdict::Pass
            | RequirementVerdict::AfterMerge
            | RequirementVerdict::Check(_) => false,
        }
    }
}

/// One requirement section (`### R<n>`) of a proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requirement {
    /// The section's text, trimmed, without any `VERDICT: ` line.
    pub section: String,
    pub verdict: Option<RequirementVerdict>,
    /// Whether it is under the `Not proven (Should, Could)` heading, so a Should or Could.
    pub should_or_could: bool,
}

impl Requirement {
    /// What the heading calls it, such as `R2`.
    pub fn id(&self) -> &str {
        self.section
            .lines()
            .next()
            .unwrap_or_default()
            .trim_start_matches('#')
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .trim_end_matches([':', '.', ','])
    }

    /// The requirements its heading starts with, such as `R2`, or `R1` and `R2` for `R1, R2: x`.
    pub fn named(&self) -> Vec<&str> {
        names(self.section.lines().next().unwrap_or_default())
    }

    /// The names a proof that carries it forward has to have shown.
    pub fn ids(&self) -> Vec<&str> {
        let named = self.named();
        if named.len() > 1 {
            named
        } else {
            vec![self.id()]
        }
    }

    /// Whether the proof met it.
    pub fn met(&self) -> bool {
        self.verdict.as_ref().is_some_and(|v| !v.unmet())
    }

    /// The checks of the change request it is left to.
    pub fn checks(&self) -> &[String] {
        match &self.verdict {
            Some(RequirementVerdict::Check(names)) => names,
            Some(
                RequirementVerdict::Pass
                | RequirementVerdict::Fail
                | RequirementVerdict::Inconclusive
                | RequirementVerdict::AfterMerge
                | RequirementVerdict::Unreadable,
            )
            | None => &[],
        }
    }

    /// Its lines under the heading that are not code.
    fn said(&self) -> impl Iterator<Item = &str> {
        markdown::lines(&self.section)
            .into_iter()
            .skip(1)
            .filter(|(_, is_code)| !is_code)
            .map(|(line, _)| line)
    }

    /// Whether its PASS line says, right after the verdict or in brackets that open there, that the
    /// proof is an earlier one's. A bare PASS line goes on in the line below it. The words
    /// anywhere else are the proof's own.
    pub fn carried(&self) -> Carried {
        let lines: Vec<&str> = self.said().filter(|l| !l.trim().is_empty()).collect();
        let said = lines.iter().enumerate().filter_map(|(i, line)| {
            if requirement_verdict(line) != Some(RequirementVerdict::Pass) {
                return None;
            }
            let after = line.split_once("PASS").map_or("", |(_, after)| after);
            let is_bare = !after.chars().any(char::is_alphanumeric);
            Some(carried_said(if is_bare {
                lines.get(i + 1).copied().unwrap_or_default()
            } else {
                after
            }))
        });
        said.fold(Carried::No, |found, next| match found {
            Carried::No => next,
            Carried::Yes | Carried::Unclear => found,
        })
    }

    /// Whether its verdict lines give one verdict: a FAIL or an INCONCLUSIVE is the only one, and any
    /// others are PASS, CHECK and at most one AFTER MERGE, the only one `after_merge` reads.
    pub fn is_of_one_mind(&self) -> bool {
        let verdicts: Vec<_> = self.said().filter_map(requirement_verdict).collect();
        let is_unmet = |v: &RequirementVerdict| match v {
            RequirementVerdict::Fail | RequirementVerdict::Inconclusive => true,
            RequirementVerdict::Pass
            | RequirementVerdict::Check(_)
            | RequirementVerdict::AfterMerge
            | RequirementVerdict::Unreadable => false,
        };
        let after_merge = verdicts
            .iter()
            .filter(|v| **v == RequirementVerdict::AfterMerge)
            .count();
        after_merge <= 1 && (verdicts.len() <= 1 || !verdicts.iter().any(is_unmet))
    }

    /// The `AFTER MERGE` line of a requirement that has a part left to check once the change has
    /// merged. None when it has no such line, or when the proof did not meet it.
    pub fn after_merge(&self) -> Option<&str> {
        match &self.verdict {
            Some(
                RequirementVerdict::Pass
                | RequirementVerdict::AfterMerge
                | RequirementVerdict::Check(_),
            ) => self
                .said()
                .find(|l| requirement_verdict(l) == Some(RequirementVerdict::AfterMerge))
                .map(str::trim),
            Some(
                RequirementVerdict::Fail
                | RequirementVerdict::Inconclusive
                | RequirementVerdict::Unreadable,
            )
            | None => None,
        }
    }
}

/// The requirements `line` starts with, after what marks it as a heading or a list item.
fn names(line: &str) -> Vec<&str> {
    let is_mark = |c: char| "*`".contains(c) || c.is_whitespace();
    let mut rest = line.trim_start_matches(|c: char| !c.is_alphabetic());
    let mut names = Vec::new();
    while let Some((name, after)) = musts::own_id(rest) {
        names.push(name);
        let after = after.trim_start_matches(is_mark);
        let next = [", and ", ",", "&", "/", "and "]
            .into_iter()
            .find_map(|joint| after.strip_prefix(joint));
        match next {
            Some(next) => rest = next.trim_start_matches(is_mark),
            None => break,
        }
    }
    names
}

/// The requirement sections of a proof, in order. A `### ` heading starts one; any
/// heading above that level ends it, so `## Workarounds` is not part of one.
pub fn requirements(text: &str) -> Vec<Requirement> {
    sections(text).requirements
}

/// The requirements that lines below the `Not proven (Should, Could)` heading start with, those of
/// the headings there aside.
pub fn not_proven(text: &str) -> Vec<&str> {
    sections(text)
        .not_proven
        .into_iter()
        .flat_map(names)
        .collect()
}

struct Sections<'a> {
    requirements: Vec<Requirement>,
    /// The lines in no requirement that are not code.
    outside: Vec<&'a str>,
    /// The lines below the `Not proven (Should, Could)` heading that are neither code nor headings.
    not_proven: Vec<&'a str>,
}

fn sections(text: &str) -> Sections<'_> {
    let mut outside = Vec::new();
    let mut below = Vec::new();
    let mut found: Vec<(Vec<(&str, bool)>, bool)> = Vec::new();
    let mut inside = false;
    // The level of the `Not proven (Should, Could)` heading while inside it.
    let mut not_proven: Option<usize> = None;
    for (line, is_code) in markdown::lines(text) {
        if is_verdict_line(line) {
            continue;
        }
        // In code, a `#` line is a shell comment or a shebang, not a heading.
        if !is_code && line.starts_with('#') {
            let level = line.chars().take_while(|c| *c == '#').count();
            if not_proven.is_some_and(|l| level <= l) {
                not_proven = None;
            }
            if line.contains(NOT_PROVEN_HEADING) {
                not_proven = Some(level);
                inside = false;
            } else if level == 3 {
                found.push((Vec::new(), not_proven.is_some()));
                inside = true;
            } else if level < 3 {
                inside = false;
            }
        } else if !is_code && not_proven.is_some() {
            below.push(line);
        }
        match found.last_mut().filter(|_| inside) {
            Some((lines, _)) => lines.push((line, is_code)),
            None if is_code => {}
            None => outside.push(line),
        }
    }
    let requirements = found
        .into_iter()
        .map(|(lines, should_or_could)| Requirement {
            verdict: section_verdict(&lines),
            section: lines
                .iter()
                .map(|(line, _)| *line)
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_string(),
            should_or_could,
        })
        .collect();
    Sections {
        requirements,
        outside,
        not_proven: below,
    }
}

/// The lines of a proof that say FAIL or INCONCLUSIVE beside the verdict lines of its requirements.
pub fn strays(text: &str) -> Vec<String> {
    let Sections {
        requirements,
        outside,
        ..
    } = sections(text);
    let mut found: Vec<String> = Vec::new();
    for r in &requirements {
        let heading = r.section.lines().next().unwrap_or_default();
        for line in std::iter::once(heading).chain(r.said()) {
            let verdict = Some(line)
                .filter(|line| *line != heading)
                .and_then(requirement_verdict);
            let said = match verdict {
                // The verdict itself is no stray.
                Some(RequirementVerdict::Fail | RequirementVerdict::Inconclusive) => line
                    .trim_start_matches(|c: char| !c.is_alphanumeric())
                    .trim_start_matches(char::is_alphanumeric),
                Some(
                    RequirementVerdict::Pass
                    | RequirementVerdict::Check(_)
                    | RequirementVerdict::AfterMerge
                    | RequirementVerdict::Unreadable,
                )
                | None => line,
            };
            if says_unmet(said) {
                found.push(line.trim().to_string());
            }
        }
    }
    found.extend(
        outside
            .into_iter()
            .filter(|line| says_unmet(line))
            .map(|line| line.trim().to_string()),
    );
    found
}

/// Whether `line` has FAIL or INCONCLUSIVE as a word of its own outside code.
fn says_unmet(line: &str) -> bool {
    markdown::spans_removed(line)
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .map(|word| word.trim_matches('_'))
        .any(|word| word == Verdict::Fail.word() || word == Verdict::Inconclusive.word())
}

/// The verdict of a section, its heading first, each line with whether it is code, which gives no
/// verdict: its first verdict line's, except that a section
/// whose first verdict line is PASS, CHECK or AFTER MERGE, and that has a CHECK line, is left to every check
/// its CHECK lines name, each of which `ship` waits on. Every line that mentions `CHECK`, the
/// heading and PASS lines included, must be a CHECK line (see `check_line`), and a section that
/// mentions `CHECK` must have PASS, CHECK or AFTER MERGE as its first verdict, or the section is
/// unreadable,
/// so no check a session names is dropped, even under an INCONCLUSIVE Should or Could.
fn section_verdict(lines: &[(&str, bool)]) -> Option<RequirementVerdict> {
    let verdicts: Vec<(usize, RequirementVerdict)> = lines
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, (_, is_code))| !is_code)
        .filter_map(|(i, (l, _))| requirement_verdict(l).map(|v| (i, v)))
        .collect();
    let mut checks: Vec<String> = Vec::new();
    for (i, (line, _)) in lines.iter().enumerate() {
        if !mentions_check(line) {
            continue;
        }
        match verdicts.iter().find(|(at, _)| *at == i) {
            Some((_, RequirementVerdict::Check(names))) => {
                for name in names {
                    if !checks.contains(name) {
                        checks.push(name.clone());
                    }
                }
            }
            Some(_) | None => return Some(RequirementVerdict::Unreadable),
        }
    }
    match verdicts.first() {
        None => None,
        Some((_, first)) if checks.is_empty() => Some(first.clone()),
        Some((
            _,
            RequirementVerdict::Pass
            | RequirementVerdict::AfterMerge
            | RequirementVerdict::Check(_),
        )) => Some(RequirementVerdict::Check(checks)),
        Some(_) => Some(RequirementVerdict::Unreadable),
    }
}

/// Whether `line` has the word `CHECK` anywhere in it, as a whole word. `_` joins a word only
/// inside it, so a name such as `IOF_CHECK_SKIP` on a PASS line is not a mention of a check,
/// while `__CHECK__`, the word in underscore emphasis, still is.
fn mentions_check(line: &str) -> bool {
    line.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|word| word.trim_matches('_') == CHECK_WORD)
}

/// Whether `rest`, what follows the word `CHECK`, carries on the same word, as `_ALL` does in
/// `CHECK_ALL`.
fn word_goes_on(rest: &str) -> bool {
    let joined = rest.strip_prefix('_').unwrap_or(rest);
    joined.starts_with(|c: char| c.is_alphanumeric())
}

/// Whether the proof of a requirement is an earlier one's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carried {
    No,
    /// It names the commit it was proven on, as [`CARRIED_FORMAT`] does.
    Yes,
    /// It seems to say so in other words, so nobody can tell whether it may.
    Unclear,
}

/// The verdict line of a requirement carried forward, as the session writes it.
pub const CARRIED_FORMAT: &str = "PASS (carried forward from <sha>): <why>";

/// What starts a line that hands the proof to an earlier one without [`CARRIED_FORMAT`].
const HANDED_ON: [&str; 19] = [
    "carried forward from",
    "carried from",
    "carried over",
    "taken over from",
    "kept from",
    "unchanged since",
    "unchanged from",
    "as before",
    "as in the last",
    "as in the previous",
    "as in the earlier",
    "same as",
    "from the evidence of",
    "from the last",
    "from the previous",
    "from the earlier",
    "from proof",
    "already proven",
    "already shown",
];

/// What `after`, which follows a PASS, says of where the proof comes from, at once or in brackets that
/// open at once. Every other line is the proof's own words.
fn carried_said(after: &str) -> Carried {
    let plain = after.replace(['*', '_', '`'], "").to_lowercase();
    let start = plain.trim_start_matches(|c: char| c.is_whitespace() || ":;,.-–—+".contains(c));
    let inside = start.strip_prefix(['(', '[']);
    let is_alone = inside
        .and_then(|inside| inside.split_once([')', ']']))
        .is_some_and(|(held, _)| held.trim() == "carried forward");
    let said = inside.unwrap_or(start).trim_start();
    let commit = said
        .strip_prefix("carried forward from ")
        .and_then(|from| from.split(|c: char| !c.is_alphanumeric()).next());
    if commit.is_some_and(is_commit) {
        Carried::Yes
    } else if is_alone || HANDED_ON.iter().any(|words| said.starts_with(words)) {
        Carried::Unclear
    } else {
        Carried::No
    }
}

/// Whether `word` reads as the id of a commit, whole or cut short.
fn is_commit(word: &str) -> bool {
    word.len() >= 7 && word.chars().all(|c| c.is_ascii_hexdigit())
}

/// The verdict a line of a requirement section gives, however it is bulleted or bolded.
fn requirement_verdict(line: &str) -> Option<RequirementVerdict> {
    let unbulleted = line.trim_start_matches(|c: char| c.is_whitespace() || "-*+".contains(c));
    if let Some(rest) = unbulleted
        .strip_prefix(CHECK_WORD)
        .filter(|r| !word_goes_on(r))
    {
        return Some(
            check_line(rest).map_or(RequirementVerdict::Unreadable, |name| {
                RequirementVerdict::Check(vec![name.to_string()])
            }),
        );
    }
    let line = unbulleted.trim_start_matches('*');
    // A span that holds more than the verdict is what a program printed.
    let span = line
        .strip_prefix('`')
        .map(|from| from.split_once('`').map_or(from, |(span, _)| span));
    let (line, is_span) = (span.unwrap_or(line), span.is_some());
    [
        ("PASS", RequirementVerdict::Pass),
        ("FAIL", RequirementVerdict::Fail),
        ("INCONCLUSIVE", RequirementVerdict::Inconclusive),
        (AFTER_MERGE_WORDS, RequirementVerdict::AfterMerge),
    ]
    .into_iter()
    .find_map(|(word, verdict)| {
        let rest = line.strip_prefix(word)?;
        let is_verdict = if is_span {
            rest.is_empty()
        } else {
            verdict == RequirementVerdict::Fail || !word_goes_on(rest)
        };
        is_verdict.then_some(verdict)
    })
}

/// The one check a CHECK line names, from what follows the word `CHECK`: an optional `**`, a
/// space, the name in backticks, then `:` and the reason, or the end of the line. Only the first
/// backticked span is the name, so the reason may have code in backticks. None for anything
/// else, such as no name, an empty one, or a second name after the first.
fn check_line(rest: &str) -> Option<&str> {
    let rest = rest.strip_prefix("**").unwrap_or(rest);
    let (name, after) = rest
        .strip_prefix(' ')?
        .trim_start()
        .strip_prefix('`')?
        .split_once('`')?;
    let name = name.trim();
    (!name.is_empty() && (after.trim().is_empty() || after.starts_with(':'))).then_some(name)
}

/// The evidence the unit has so far, if it ends in `verdict`.
pub fn evidence_ending_in(
    workspace: &std::path::Path,
    unit: &str,
    verdict: Verdict,
) -> Option<String> {
    let text = crate::artifact::read(workspace, unit, "evidence.md").ok()?;
    (parse(&text) == Some(verdict)).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_evidence_ends_at_its_one_line_outside_a_fence() {
        let split = |text: &str| evidence_split(text).map(|s| (s.evidence, s.verdict, s.rest));
        assert_eq!(
            split("### R1\nPASS\n\n**EVIDENCE: FAIL**\n\n- a.rs:1\nVERDICT: FAIL\n"),
            Some((
                "### R1\nPASS\n".into(),
                Verdict::Fail,
                "- a.rs:1\nVERDICT: FAIL".into()
            ))
        );
        let quoted = "```\nEVIDENCE: PASS\n```\nEVIDENCE: INCONCLUSIVE\nVERDICT: PASS";
        assert_eq!(split(quoted).unwrap().1, Verdict::Inconclusive);
        for text in [
            "### R1\nPASS\nVERDICT: PASS",
            "EVIDENCE: PASS\nEVIDENCE: FAIL\nVERDICT: PASS",
            "EVIDENCE: ERROR\nVERDICT: PASS",
            "It says EVIDENCE: PASS\nVERDICT: PASS",
        ] {
            assert_eq!(split(text), None, "{text}");
        }
    }

    #[test]
    fn a_verdict_in_code_does_not_count() {
        let shown = "```ns run```\n\n```\nEVIDENCE: PASS\n```\nEVIDENCE: FAIL\nVERDICT: PASS";
        assert_eq!(evidence_split(shown).unwrap().verdict, Verdict::Fail);
        for only in [
            "```\nEVIDENCE: PASS\n```",
            "~~~\nEVIDENCE: PASS\n~~~",
            "seen\n\n    EVIDENCE: PASS",
        ] {
            assert_eq!(evidence_split(only), None, "{only}");
        }
        for section in [
            "### R1\n```\nPASS: x\n```\n",
            "### R1\n~~~\nPASS: x\n~~~\n",
            "### R1\nran\n\n    PASS: x\n",
        ] {
            assert_eq!(verdicts(section), [None], "{section}");
        }
        let failed = "### R1\n```\nPASS: x\n```\nFAIL: it is not";
        assert_eq!(verdicts(failed), [Some(RequirementVerdict::Fail)]);
    }

    #[test]
    fn no_page_is_declared_by_a_line_that_gives_a_reason() {
        for (text, declared) in [
            ("NO PAGE: only a README changed", true),
            (
                "checked\n- **NO PAGE:** the page is removed\nVERDICT: PASS",
                true,
            ),
            ("`NO PAGE: a test file`", true),
            ("**NO PAGE**: a test file", true),
            ("**NO PAGE**:", false),
            ("NO PAGE:", false),
            ("**NO PAGE:**  ", false),
            ("NO PAGE only a README changed", false),
            ("There is NO PAGE: to show", false),
        ] {
            assert_eq!(declares_no_page(text), declared, "{text}");
        }
    }

    #[test]
    fn a_proof_that_proved_every_requirement_says_why_on_a_line_of_its_own() {
        let text = "### R1\nPASS: ran it\n\n- **PROVED ALL:** every test loads the changed file\n";
        assert_eq!(proved_all(text), Some("every test loads the changed file"));
        assert_eq!(proved_all("PROVED ALL:\nVERDICT: PASS\n"), None);
        assert_eq!(proved_all("### R1\nPASS: I PROVED ALL: of it\n"), None);
    }

    #[test]
    fn a_missing_screenshot_is_read_with_its_colon_inside_or_outside_the_marks() {
        let section = "### R1\nINCONCLUSIVE: no image\n- **MISSING SCREENSHOT:** the form\n\
                       - **MISSING SCREENSHOT**: the list in `Fields`\n\
                       A **MISSING SCREENSHOT**: line names a step.";
        assert_eq!(
            missing_screenshots(section),
            ["the form", "the list in `Fields`"]
        );
    }

    #[test]
    fn a_requirement_is_carried_forward_when_its_verdict_line_says_so() {
        for (section, carried) in [
            (
                "### R1\n- **PASS** (carried forward from the verification of abc): `./x`",
                Carried::Unclear,
            ),
            (
                "### R1\nPASS: carried forward from 5b05db39: no",
                Carried::Yes,
            ),
            (
                "### R1\nPASS (carried forward): no change",
                Carried::Unclear,
            ),
            (
                "### R1\nPASS (Carried forward from the verification)",
                Carried::Unclear,
            ),
            (
                "### R1\nPASS (**carried forward** from `5b05db39`): no",
                Carried::Yes,
            ),
            (
                "### R1\n**PASS** — carried forward from `5b05db39`",
                Carried::Yes,
            ),
            (
                "### R1\n**PASS**\n(carried forward from the verification of abc)",
                Carried::Unclear,
            ),
            (
                "### R1\nPASS (carried forward from the evidence of `5b05db39`)",
                Carried::Unclear,
            ),
            (
                "### R1\nPASS (carried forward from the last review)",
                Carried::Unclear,
            ),
            (
                "### R1\nPASS (carried forward from proof-1)",
                Carried::Unclear,
            ),
            (
                "### R1\nPASS (carried forward from commit `5b05db39`)",
                Carried::Unclear,
            ),
            (
                "### R1\nPASS: taken over from the last proof",
                Carried::Unclear,
            ),
            // What a proof may say of the program or of itself.
            (
                "### R1\nPASS: `carried forward: 40` is printed for May",
                Carried::No,
            ),
            (
                "### R1\nPASS (columns opening, carried forward, closing): ran it",
                Carried::No,
            ),
            ("### R1\nPASS (carried forward: none): ran it", Carried::No),
            (
                "### R1\nPASS: carried forward from the email verification page, 40 is shown",
                Carried::Unclear,
            ),
            (
                "### R1\nPASS: carried forward from commit 5b05db39 to main by git cherry-pick",
                Carried::Unclear,
            ),
            (
                "### R1\nPASS: `total` prints 40, carried forward from the previous month",
                Carried::No,
            ),
            (
                "### R1\nPASS: ran it again, not carried forward from the last verification",
                Carried::No,
            ),
            (
                "### R1\nPASS: 21 of 21. The server tests are carried forward from 5b05db39",
                Carried::No,
            ),
            (
                "### R1\nPASS: carried forward balances add up to 40",
                Carried::No,
            ),
            (
                "### R1\nPASS: carried forward from the previous month, 40 is shown",
                Carried::Unclear,
            ),
            (
                "### R1\nPASS (not carried forward from the last verification): ran it",
                Carried::No,
            ),
            (
                "### R1\nPASS (the total is carried forward from last month): 40",
                Carried::No,
            ),
            (
                "### R1\n**PASS**\nThe total is carried forward from 5b05db39",
                Carried::No,
            ),
            (
                "### R1\nPASS: the flag is carried forward to `x`",
                Carried::No,
            ),
            (
                "### R1\nPASS: ran it\nnot (carried forward) this time",
                Carried::No,
            ),
        ] {
            assert_eq!(requirements(section)[0].carried(), carried, "{section}");
        }
    }

    #[test]
    fn every_verdict_parses_from_its_line_and_has_its_word() {
        let all = [
            (Verdict::Pass, "PASS"),
            (Verdict::Fail, "FAIL"),
            (Verdict::Inconclusive, "INCONCLUSIVE"),
            (Verdict::Error, "ERROR"),
        ];
        for (v, word) in all {
            assert_eq!(v.word(), word);
            assert_eq!(parse(&format!("VERDICT: {word}")), Some(v));
        }
    }

    #[test]
    fn a_verdict_reads_through_light_markdown_but_its_words_stay_exact() {
        let read = [
            ("**VERDICT: FAIL**", Some(Verdict::Fail)),
            ("__VERDICT: PASS__", Some(Verdict::Pass)),
            ("`VERDICT: INCONCLUSIVE`", Some(Verdict::Inconclusive)),
            ("VERDICT: ERROR.", Some(Verdict::Error)),
            ("**VERDICT: FAIL**.", Some(Verdict::Fail)),
            ("**VERDICT: FAIL.**", Some(Verdict::Fail)),
            ("**`VERDICT: PASS`**", Some(Verdict::Pass)),
            ("  **VERDICT: PASS**  ", Some(Verdict::Pass)),
            ("**VERDICT: FAIL", None),
            ("VERDICT: FAIL**", None),
            ("**VERDICT: FAIL__", None),
            ("**VERDICT:** FAIL", None),
            ("**verdict: fail**", None),
            ("**VERDICT: FAILED**", None),
            ("VERDICT: PASS..", None),
            ("****", None),
            ("**.**", None),
        ];
        for (line, expected) in read {
            assert_eq!(parse(&format!("findings\n{line}\n")), expected, "{line}");
        }
    }

    fn verdicts(text: &str) -> Vec<Option<RequirementVerdict>> {
        requirements(text).into_iter().map(|r| r.verdict).collect()
    }

    #[test]
    fn each_requirement_takes_the_first_line_that_gives_a_verdict() {
        let text = "### R1\nran it\n- **PASS**: saw it\nFAIL was the old output\n\n\
                    ### R2\nFAIL: wrong\n### R3\n`INCONCLUSIVE`: staging\n\n\
                    ### R4\nCHECK `release / build`: forge only\n\n\
                    ### R5\n**AFTER MERGE**: the release. Follow-up: read it\n\n\
                    ### R6\nnotes, no verdict\n";
        assert_eq!(
            verdicts(text),
            [
                Some(RequirementVerdict::Pass),
                Some(RequirementVerdict::Fail),
                Some(RequirementVerdict::Inconclusive),
                Some(RequirementVerdict::Check(vec![
                    "release / build".to_string()
                ])),
                Some(RequirementVerdict::AfterMerge),
                None,
            ]
        );
    }

    #[test]
    fn an_after_merge_item_is_met_for_now_and_outstanding_until_the_merge() {
        let cases = [
            ("### R1\nAFTER MERGE: the release", true),
            (
                "### R1\nPASS: the file is there\n- **AFTER MERGE**: the forge lists it",
                true,
            ),
            ("### R1\nCHECK `ci`: forge\nAFTER MERGE: the cache", true),
            ("### R1\nPASS: ran it", false),
            (
                "### R1\nFAIL: no file\nAFTER MERGE: the forge lists it",
                false,
            ),
            (
                "### R1\nINCONCLUSIVE: no runner\nAFTER MERGE: the cache",
                false,
            ),
        ];
        for (section, outstanding) in cases {
            let found = &requirements(section)[0];
            assert_eq!(found.after_merge().is_some(), outstanding, "{section}");
        }
        assert!(!RequirementVerdict::AfterMerge.unmet());
    }

    #[test]
    fn an_outstanding_item_is_named_by_its_heading_and_says_its_after_merge_line() {
        let found =
            &requirements("### R2: the policy is listed\nPASS: there\n- AFTER MERGE: listing\n")[0];
        assert_eq!(found.id(), "R2");
        assert_eq!(found.after_merge(), Some("- AFTER MERGE: listing"));
    }

    #[test]
    fn a_word_that_only_starts_with_check_is_no_verdict() {
        assert_eq!(verdicts("### R1\nCHECKED by hand in `ci`\n"), [None]);
    }

    #[test]
    fn a_section_that_mentions_check_is_read_by_the_check_line_grammar() {
        let check = |names: &[&str]| {
            Some(RequirementVerdict::Check(
                names.iter().map(|n| n.to_string()).collect(),
            ))
        };
        let unreadable = Some(RequirementVerdict::Unreadable);
        let cases = [
            // Well formed: optional list markers and bold, CHECK, one name, then `:` or the end.
            ("### R1\nCHECK `ci`: forge only", check(&["ci"])),
            ("### R1\nCHECK `release / build`", check(&["release / build"])),
            ("### R1\nCHECK `ci`:", check(&["ci"])),
            ("### R1\n- CHECK `ci`: forge only", check(&["ci"])),
            ("### R1\n* CHECK `ci`: forge only", check(&["ci"])),
            ("### R1\n+ CHECK `ci`: forge only", check(&["ci"])),
            (
                "### R1\n- **CHECK** `ci`: runs `scripts/check.sh`",
                check(&["ci"]),
            ),
            ("### R1\nCHECK `ci`: the CHECK job", check(&["ci"])),
            (
                "### R1\n- PASS locally: script ran\n- CHECK `ci`: forge only",
                check(&["ci"]),
            ),
            (
                "### R1\n```\nPASS  tests/x.test.js\n```\nCHECK `e2e`: forge only",
                check(&["e2e"]),
            ),
            (
                "### R1\n- CHECK `lint`: forge only\n- CHECK `e2e`: forge only",
                check(&["lint", "e2e"]),
            ),
            (
                "### R1\n- PASS locally\n- CHECK `lint`: a\n- CHECK `e2e`: b\n- CHECK `lint`: again",
                check(&["lint", "e2e"]),
            ),
            // A name that only contains the word, joined by `_`, is not a mention of it.
            (
                "### R1\nPASS: `env -u IOF_CHECK_SKIP scripts/check.sh zephyr` exited 0\n\
                 CHECK `Zephyr`: only the change request's own run shows it",
                check(&["Zephyr"]),
            ),
            ("### R1\nPASS: `CHECK_ALL=1 make` exited 0", Some(RequirementVerdict::Pass)),
            ("### R1\nCHECK_ALL=1 make\nPASS: exited 0", Some(RequirementVerdict::Pass)),
            // The word in underscore emphasis is still a mention, so it is refused, not dropped.
            ("### R1\nPASS: ran it\n__CHECK__ `ci`: why", unreadable.clone()),
            ("### R1\nPASS: ran it\n_CHECK_ `ci`: why", unreadable.clone()),
            // No name, or not exactly one name in backticks.
            ("### R1\nCHECK: the forge", unreadable.clone()),
            ("### R1\nCHECK ci: forge only", unreadable.clone()),
            ("### R1\nCHECK ``: empty", unreadable.clone()),
            ("### R1\nCHECK `ci: unclosed", unreadable.clone()),
            ("### R1\nCHECK`ci`: no space", unreadable.clone()),
            ("### R1\nCHECK `lint`, `e2e`: x", unreadable.clone()),
            ("### R1\nCHECK `lint` and `e2e`: x", unreadable.clone()),
            ("### R1\nCHECK `lint`/`e2e`: x", unreadable.clone()),
            ("### R1\nCHECK `ci`. forge only", unreadable.clone()),
            ("### R1\n**CHECK `ci`**: forge only", unreadable.clone()),
            ("### R1\n`CHECK` `ci`: forge only", unreadable.clone()),
            // CHECK off the start of the line: a number, a label, a quote, a heading.
            ("### R1\n1. CHECK `ci`: forge only", unreadable.clone()),
            ("### R1\nVerdict: CHECK `ci`", unreadable.clone()),
            ("### R1\n> CHECK `ci`: forge only", unreadable.clone()),
            ("### R1: CHECK `ci`\nforge only", unreadable.clone()),
            ("### R1: CHECK `ci`\nPASS: ran it", unreadable.clone()),
            // Any other line that mentions CHECK, a PASS line included.
            ("### R1\nPASS: the `CHECK` job ran", unreadable.clone()),
            (
                "### R1\nCHECK `ci`: forge only\nPASS locally: the `CHECK` job's script ran",
                unreadable.clone(),
            ),
            (
                "### R1\nPASS locally: script ran\n1. CHECK `ci`: forge only",
                unreadable.clone(),
            ),
            ("### R1\nPASS locally\nCHECK ci: forge only", unreadable.clone()),
            (
                "### R1\nCHECK `lint`: forge only\n1. CHECK `e2e`: forge only",
                unreadable.clone(),
            ),
            (
                "### R1\nCHECK `lint`: forge only\nCHECK e2e: forge only",
                unreadable.clone(),
            ),
            (
                "### R1\nCHECK `lint`: forge only\nCHECK `e2e`, `ci`: forge only",
                unreadable.clone(),
            ),
            // CHECK in a section whose first verdict line is not PASS or CHECK.
            ("### R1\nINCONCLUSIVE: CHECK e2e would show it", unreadable.clone()),
            (
                "### R1\nINCONCLUSIVE: no runner here\nCHECK `e2e`: only the forge runs it",
                unreadable.clone(),
            ),
            ("### R1\nFAIL: wrong\nCHECK `e2e`: forge only", unreadable.clone()),
            (
                "### R1\nAFTER MERGE: the release\nCHECK `e2e`: forge only",
                check(&["e2e"]),
            ),
        ];
        for (section, expected) in cases {
            assert_eq!(verdicts(section), [expected], "{section}");
        }
        assert!(RequirementVerdict::Unreadable.unmet());
    }

    #[test]
    fn a_hash_line_in_a_code_fence_does_not_end_the_requirement() {
        let text =
            "### R1\n```sh\n#!/bin/sh\n# run the job script locally\nscripts/check.sh\n```\n\
                    PASS locally\nCHECK `ci`: forge only\n### R2\nPASS: ran it\n";
        assert_eq!(
            requirements(text),
            [
                Requirement {
                    section: "### R1\n```sh\n#!/bin/sh\n# run the job script locally\n\
                              scripts/check.sh\n```\nPASS locally\nCHECK `ci`: forge only"
                        .to_string(),
                    verdict: Some(RequirementVerdict::Check(vec!["ci".to_string()])),
                    should_or_could: false,
                },
                Requirement {
                    section: "### R2\nPASS: ran it".to_string(),
                    verdict: Some(RequirementVerdict::Pass),
                    should_or_could: false,
                },
            ]
        );
    }

    #[test]
    fn a_requirement_under_the_not_proven_heading_is_a_should_or_could() {
        let text = "intro\n### R1\nINCONCLUSIVE: a\n\n## Not proven (Should, Could)\n\n\
                    ### R2\nINCONCLUSIVE: b\n\n## Workarounds\nNone\nVERDICT: INCONCLUSIVE\n";
        assert_eq!(
            requirements(text),
            [
                Requirement {
                    section: "### R1\nINCONCLUSIVE: a".to_string(),
                    verdict: Some(RequirementVerdict::Inconclusive),
                    should_or_could: false,
                },
                Requirement {
                    section: "### R2\nINCONCLUSIVE: b".to_string(),
                    verdict: Some(RequirementVerdict::Inconclusive),
                    should_or_could: true,
                },
            ]
        );
    }

    #[test]
    fn a_verdict_line_is_not_part_of_the_last_requirement() {
        assert_eq!(
            requirements("### R1\nPASS\nVERDICT: PASS\n")[0].section,
            "### R1\nPASS"
        );
    }

    #[test]
    fn a_pass_carried_forward_counts_as_a_pass_under_the_judged_commit() {
        let text = "Judged commit: 0123abc\n\n### R1\nPASS (carried forward from the verification of 89ef012): `cargo test e2e`. The diff touches only `README.md`.\nVERDICT: PASS\n";
        assert_eq!(
            requirements(text)[0].verdict,
            Some(RequirementVerdict::Pass)
        );
        assert_eq!(parse(text), Some(Verdict::Pass));
    }

    #[test]
    fn only_the_last_line_counts() {
        assert_eq!(parse("a\nVERDICT: PASS\n\n"), Some(Verdict::Pass));
        assert_eq!(
            parse("VERDICT: PASS\nbut then\nVERDICT: FAIL"),
            Some(Verdict::Fail)
        );
        assert_eq!(
            parse("VERDICT: FAIL\nthen\nVERDICT: ERROR"),
            Some(Verdict::Error)
        );
        assert_eq!(parse("VERDICT: PASS\nmore"), None);
        assert_eq!(
            parse("a\nVERDICT: INCONCLUSIVE\n"),
            Some(Verdict::Inconclusive)
        );
        assert_eq!(parse("VERDICT: INCONCLUSIVE\nmore"), None);
        assert_eq!(
            parse("VERDICT: INCONCLUSIVE\nVERDICT: FAIL"),
            Some(Verdict::Fail)
        );
        assert_eq!(parse(""), None);
    }
}
