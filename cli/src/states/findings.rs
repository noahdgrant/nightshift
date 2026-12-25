//! The findings in the evidence `verify` and `review` keep. `ns unit list` reads them back, and the
//! review state marks each finding with what its verifiers said and removes the ones they did not
//! confirm from what the build and the next review are told. A verification's finding is a
//! requirement section (`### R<n>`) that is FAIL or INCONCLUSIVE; a review's is as
//! [`spans`] reads it. A review keeps a section per session, headed `# Review session: <name>`.

use super::verdict::after_label;

/// What a review session found: its name, the text of each finding that stands and of each one its
/// verifiers did not confirm.
#[derive(Debug, PartialEq, Eq)]
pub struct Session {
    pub name: String,
    pub findings: Vec<String>,
    pub not_confirmed: Vec<String>,
}

/// The label of the line the verifiers of a finding leave under it.
pub const VERIFICATION: &str = "Verification:";

/// How the verification line of a finding the verifiers did not confirm starts.
const NOT_CONFIRMED: &str = "Verification: not confirmed";

/// How the verification line of a finding the verifiers confirmed starts.
const CONFIRMED: &str = "Verification: confirmed";

/// The line the verifiers of a finding leave under it: whether it is `confirmed`, how many of
/// those that ran (`yes` of `votes.len()`) confirmed it, and how each one voted and why.
pub fn verification_line(confirmed: bool, yes: usize, votes: &[String]) -> String {
    format!(
        "- {} ({yes} of {} verifiers confirmed it): {}",
        if confirmed { CONFIRMED } else { NOT_CONFIRMED },
        votes.len(),
        votes.join(" | ")
    )
}

/// The label of the line that says where a finding's fix belongs: `repository` or `summary`.
const FIX_IN: &str = "Fix in:";

/// Whether the fix of `finding` belongs only in the build summary: its `Fix in:` line says
/// `summary`. A finding with no such line, or any other answer, is fixed in the repository, and so
/// is one at `Fix level:` `code` or `check`, whose fix changes a type, a rule or a test whatever its
/// `Fix in:` line says.
pub fn summary_only(finding: &str) -> bool {
    let says = |label: &str, words: &[&str]| {
        finding.lines().any(|line| {
            after_label(line, label).is_some_and(|rest| {
                let rest = rest
                    .trim_start_matches(|c: char| c.is_whitespace() || "*`".contains(c))
                    .to_lowercase();
                words.iter().any(|word| rest.starts_with(word))
            })
        })
    };
    says(FIX_IN, &["summary"]) && !says("Fix level:", &["code", "check"])
}

/// The findings in `text`, one session's section or more, that stand: those its verifiers
/// confirmed, or none checked.
pub fn standing(text: &str) -> Vec<String> {
    split(text).into_iter().filter(|f| confirmed(f)).collect()
}

/// Whether `text` gives an earlier finding the status still open, in bold as the review skill
/// asks.
pub fn still_open(text: &str) -> bool {
    text.lines().any(|line| bold(line, STILL_OPEN))
}

/// The text of each requirement section of a verification that is FAIL or INCONCLUSIVE.
pub fn verification(text: &str) -> Vec<String> {
    super::verdict::requirements(text)
        .into_iter()
        .filter(|r| r.verdict.as_ref().is_some_and(|v| v.unmet()))
        .map(|r| r.section)
        .collect()
}

/// What each session of a review found, in the order the review keeps them.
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
                .into_iter()
                .map(|span| lines[span].join("\n"))
                .partition(|f| confirmed(f));
            Session {
                name,
                findings,
                not_confirmed,
            }
        })
        .collect()
}

/// Each finding in `text`, one session's section or more, as it is written there.
pub fn split(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    spans(&lines)
        .into_iter()
        .map(|span| lines[span].join("\n"))
        .collect()
}

/// Whether `finding` stands: its verifiers confirmed it, or none checked it.
pub fn confirmed(finding: &str) -> bool {
    !finding.lines().any(|line| labelled(line, NOT_CONFIRMED))
}

/// `text` with `marks[k]` as a line of its own under the `k`th finding, each in its place.
pub fn mark(text: &str, marks: &[String]) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let ends: Vec<usize> = spans(&lines).into_iter().map(|span| span.end).collect();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if let Some(k) = ends.iter().position(|&end| end == i) {
            out.extend(marks.get(k).map(String::as_str));
        }
        out.push(line);
    }
    if let Some(k) = ends.iter().position(|&end| end == lines.len()) {
        out.extend(marks.get(k).map(String::as_str));
    }
    joined(text, &out)
}

/// `text` without the findings its verifiers did not confirm, for the build and the next review.
pub fn unconfirmed_removed(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let dropped: Vec<_> = spans(&lines)
        .into_iter()
        .filter(|span| !confirmed(&lines[span.clone()].join("\n")))
        .collect();
    let kept: Vec<&str> = lines
        .iter()
        .enumerate()
        .filter(|(i, _)| !dropped.iter().any(|span| span.contains(i)))
        .map(|(_, line)| *line)
        .collect();
    joined(text, &kept)
}

/// `lines` as one text, ending in a newline when `like` does.
fn joined(like: &str, lines: &[&str]) -> String {
    let mut text = lines.join("\n");
    if like.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// Whether `line` starts with `label`, as [`after_label`] reads it.
fn labelled(line: &str, label: &str) -> bool {
    after_label(line, label).is_some()
}

/// Whether `line` titles a finding: a heading below the top level, or a bold title that starts
/// with its number, as in `**1. ...**`.
fn title(line: &str) -> bool {
    line.starts_with("##")
        || line
            .strip_prefix("**")
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// Whether `line` gives an earlier finding its status, so the paragraph it starts is not part of a
/// new finding.
fn status(line: &str) -> bool {
    ["Fixed", STILL_OPEN, "Withdrawn"]
        .iter()
        .any(|word| bold(line, word))
}

/// The status of an earlier finding that is not fixed.
const STILL_OPEN: &str = "Still open";

/// Whether `line` has `word` in bold, at the start or the end of the bold text.
fn bold(line: &str, word: &str) -> bool {
    line.contains(&format!("**{word}")) || line.contains(&format!("{word}**"))
}

/// Whether `line` is the top of a section a finding never reaches back past: a top-level heading
/// such as a session's, or a verdict.
fn wall(line: &str) -> bool {
    line.starts_with("# ") || line.starts_with("VERDICT:")
}

/// The lines of each finding in `lines`. A finding ends in its `Fix level:` line and takes the
/// `Durable fix:`, `Fix in:` and `Verification:` lines after it, with the indented lines and the bold-labelled
/// bullets that follow on. It starts at the last title before it, so blank lines and paragraphs
/// inside it are kept; with no title, it starts where the text before it ended.
fn spans(lines: &[&str]) -> Vec<std::ops::Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    let mut titled = None;
    let mut earlier = false;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if line.trim().is_empty() {
            earlier = false;
        } else if wall(line) || earlier || status(line) {
            earlier = !wall(line);
            from = i + 1;
            titled = None;
        } else if labelled(line, "Fix level:") {
            let mut start = titled.unwrap_or(from);
            while lines[start].trim().is_empty() {
                start += 1;
            }
            let end = finding_end(lines, i);
            found.push(start..end);
            from = end;
            titled = None;
            i = end;
            continue;
        } else if title(line) {
            titled = Some(i);
        }
        i += 1;
    }
    found
}

/// The line after the finding whose `Fix level:` line is `lines[at]`.
fn finding_end(lines: &[&str], at: usize) -> usize {
    let bulleted = |line: &str| line.starts_with("- ") || line.starts_with("* ");
    let in_list = bulleted(lines[at]);
    let mut end = at + 1;
    for (i, &line) in lines.iter().enumerate().skip(at + 1) {
        if line.trim().is_empty() {
            continue;
        }
        let follows = i == end;
        let label = labelled(line, "Durable fix:")
            || labelled(line, FIX_IN)
            || labelled(line, VERIFICATION);
        let indented = line.starts_with([' ', '\t']);
        let bold_bullet = in_list && bulleted(line) && line[2..].trim_start().starts_with("**");
        if label || (follows && (indented || bold_bullet)) {
            end = i + 1;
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
    fn a_verification_counts_the_sections_that_are_not_proven() {
        let text = "### R1\nPASS: ran it\n\n### R2\nFAIL: wrong output\n\n### R3\n- **INCONCLUSIVE**: needs staging\n\n## Workarounds\nNone\nVERDICT: FAIL\n";
        assert_eq!(
            verification(text),
            vec![
                "### R2\nFAIL: wrong output".to_string(),
                "### R3\n- **INCONCLUSIVE**: needs staging".to_string(),
            ]
        );
    }

    #[test]
    fn a_requirement_left_to_a_check_or_to_the_merge_is_not_a_finding() {
        let text = "### R1\nCHECK `ci`: runs on the forge\n\n### R2\n**AFTER MERGE**: the first release\n\n## Workarounds\nNone\nVERDICT: PASS\n";
        assert!(verification(text).is_empty());
    }

    #[test]
    fn a_passing_verification_has_no_findings() {
        assert!(verification("### R1\nPASS\n\nVERDICT: PASS\n").is_empty());
        assert!(verification("").is_empty());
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

    /// A review laid out as real sessions write it: a heading per finding, each part a bold-labelled
    /// paragraph, and the `Durable fix:` a paragraph of its own.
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

    /// Two findings whose text is the same, as two that differ only above a blank line once were.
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
}
