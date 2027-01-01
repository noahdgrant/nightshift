//! The scenario the session that proves the requirements runs on the code before the change and on
//! the change. It wrote neither, so `ship` shows what it saw in place of the build's own evidence.

use std::path::Path;

use anyhow::Result;

use super::{markdown, verdict};
use crate::vcs::Before;
use crate::{artifact, finding, labels, redact};

const FILE: &str = "scenario.md";

const HEADING: &str = "## Scenario";
const LABEL: &str = "SCENARIO:";
const BEFORE: &str = "BEFORE";
const AFTER: &str = "AFTER";

const LINES_MAX: usize = 20;
const LINE_CHARS_MAX: usize = 300;

/// The parts of the build's `## Evidence` that a run by the review does not stand in for. The build
/// prompt has it write them last.
const KEPT_FROM_BUILD: [&str; 2] = ["checks ci does not run", "not proven"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Aim {
    /// A feature, a fix or a faster way: the two sides have to differ.
    Alters,
    Other,
}

impl Aim {
    pub fn of(subject: &str) -> Aim {
        match labels::title_type_known(subject).map(|kind| kind.name) {
            Some("feat" | "fix" | "perf") => Aim::Alters,
            Some(_) | None => Aim::Other,
        }
    }
}

/// Whether an earlier proof that did not fail left a scenario, or said that there is nothing to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Earlier {
    Left,
    Missing,
}

impl Earlier {
    pub fn find(dir: &Path, unit: &str) -> Earlier {
        if artifact::read(dir, unit, FILE).is_ok() {
            Earlier::Left
        } else {
            Earlier::Missing
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Seen {
    Changed,
    Kept,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Run {
    seen: Seen,
    steps: String,
    before: String,
    after: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Scenario {
    Ran(Run),
    /// Both sides showed the same where the change was to alter it.
    Same(String),
    Carried,
    Nothing,
}

/// What keeps `ns` from reading the scenario of `evidence`, in words for the session.
pub(super) fn problem(evidence: &str, earlier: Earlier) -> Option<String> {
    read(evidence, earlier).err()
}

pub(super) fn section(at: &Before, earlier: Earlier) -> String {
    let earlier = match earlier {
        Earlier::Left => "",
        Earlier::Missing => " There is no earlier scenario to carry forward.",
    };
    format!(
        "\n# The two sides of the scenario\n\nThe code before the change is commit `{}`, and the \
         change is commit `{}`. Get the first into a temporary directory outside the workspace, \
         such as with `git archive`.{earlier}\n",
        at.base, at.head
    )
}

fn read(evidence: &str, earlier: Earlier) -> std::result::Result<Scenario, String> {
    let lines = markdown::lines(evidence);
    let is_heading = |line: &str, is_code: bool| !is_code && line.starts_with('#');
    let form = format!(
        "a section `{HEADING}` that ends in one line `{LABEL} CHANGED`, `{LABEL} KEPT`, \
         `{LABEL} SAME: <why>`, `{LABEL} CARRIED: <why>` or `{LABEL} NOTHING: <why>`"
    );
    let mut below = lines.iter();
    below
        .find(|(line, is_code)| !is_code && line.trim_end() == HEADING)
        .ok_or_else(|| format!("there is no {}", form.trim_start_matches("a ")))?;
    let section: Vec<(&str, bool)> = below
        .take_while(|(line, is_code)| !is_heading(line, *is_code))
        .copied()
        .collect();
    let said: Vec<&str> = section
        .iter()
        .filter(|(_, is_code)| !is_code)
        .filter_map(|(line, _)| verdict::after_label(line, LABEL))
        .map(|said| said.trim_matches(|c: char| c.is_whitespace() || "*`".contains(c)))
        .collect();
    let [said] = said.as_slice() else {
        return Err(format!("`{HEADING}` is not {form}"));
    };
    let (word, why) = said.split_once(':').unwrap_or((said, ""));
    let why = why.trim();
    let seen = match word.trim() {
        "CHANGED" => Seen::Changed,
        "KEPT" => Seen::Kept,
        "SAME" | "CARRIED" | "NOTHING" if why.is_empty() => {
            return Err(format!("`{LABEL} {}` does not say why", word.trim()));
        }
        "SAME" => return Ok(Scenario::Same(why.to_string())),
        "CARRIED" if earlier == Earlier::Missing => {
            return Err(format!(
                "`{LABEL} CARRIED` has no earlier scenario to stand on. Run one on both sides, or \
                 write `{LABEL} NOTHING: <why>` when the change has nothing to run"
            ));
        }
        "CARRIED" => return Ok(Scenario::Carried),
        "NOTHING" => return Ok(Scenario::Nothing),
        _ => return Err(format!("`{HEADING}` is not {form}")),
    };
    let (Some((above_before, before)), Some((above_after, after))) =
        (label_split(&section, BEFORE), label_split(&section, AFTER))
    else {
        return Err(format!(
            "`{HEADING}` lacks a line `{BEFORE}` or a line `{AFTER}`, each with a code block under it"
        ));
    };
    let steps: Vec<&str> = above_before
        .iter()
        .zip(above_after)
        .map(|((line, _), _)| *line)
        .collect();
    let steps = steps.join("\n").trim().to_string();
    if steps.is_empty() {
        return Err(format!(
            "`{HEADING}` does not say, above `{BEFORE}`, what is run and how to repeat it"
        ));
    }
    let shown = |labeled: &[(&str, bool)], label: &str| {
        block(labeled)
            .ok_or_else(|| format!("there is no code block with what was seen under `{label}`"))
    };
    let (before, after) = (shown(before, BEFORE)?, shown(after, AFTER)?);
    if seen == Seen::Changed && before != after && cut(&before).text == cut(&after).text {
        return Err(format!(
            "the first {LINES_MAX} lines under `{BEFORE}` and `{AFTER}` are the same, and `ns` cuts \
             the rest off: keep the lines that differ"
        ));
    }
    Ok(Scenario::Ran(Run {
        seen,
        steps,
        before,
        after,
    }))
}

/// With whether it is code.
type Line<'a> = (&'a str, bool);
type Part<'a, 'b> = &'a [Line<'b>];

/// What is above the first line that `is_wanted`, and the rest from that line on.
fn part_split<'a, 'b>(
    part: Part<'a, 'b>,
    is_wanted: impl Fn(&Line) -> bool,
) -> (Part<'a, 'b>, Part<'a, 'b>) {
    part.split_at(part.iter().position(is_wanted).unwrap_or(part.len()))
}

/// `None` when no line is the label.
fn label_split<'a, 'b>(section: Part<'a, 'b>, label: &str) -> Option<(Part<'a, 'b>, Part<'a, 'b>)> {
    let (above, labeled) = part_split(section, |(line, is_code)| {
        !is_code && line.trim_matches(|c: char| c.is_whitespace() || "*`:#".contains(c)) == label
    });
    (!labeled.is_empty()).then_some((above, labeled))
}

/// The code right below the label on the first line, without the lines that fence it. It is empty for a side that printed nothing.
fn block(labeled: &[(&str, bool)]) -> Option<String> {
    let code: Vec<&str> = labeled
        .iter()
        .skip(1)
        .skip_while(|(line, is_code)| !is_code && line.trim().is_empty())
        .take_while(|(_, is_code)| *is_code)
        .map(|(line, _)| *line)
        .collect();
    let is_fence = |line: &&str| line.trim().starts_with("```") || line.trim().starts_with("~~~");
    let inside = match code.as_slice() {
        [first, rest @ ..] if is_fence(first) => match rest {
            [rest @ .., last] if is_fence(last) => rest,
            rest => rest,
        },
        all => all,
    };
    let text = inside.join("\n").trim_matches('\n').trim_end().to_string();
    (!code.is_empty()).then_some(text)
}

/// The scenario of a proof, judged by what the change is to do. `Err` is what the session did wrong.
pub(super) fn judged(
    evidence: &str,
    aim: Aim,
    earlier: Earlier,
) -> std::result::Result<Scenario, String> {
    let scenario = read(evidence, earlier)?;
    let same = match &scenario {
        Scenario::Ran(run) if run.seen == Seen::Changed && run.before == run.after => {
            "the output of the two sides is the same, word for word"
        }
        Scenario::Ran(run) if run.seen == Seen::Kept && aim == Aim::Alters => {
            "the change is a feature, a fix or a faster way, and the session wrote `KEPT` for it"
        }
        Scenario::Ran(_) | Scenario::Same(_) | Scenario::Carried | Scenario::Nothing => {
            return Ok(scenario)
        }
    };
    Ok(Scenario::Same(same.to_string()))
}

/// Keeps what `ship` shows. The file is empty when there is nothing to run, and there is none when
/// the proof has no scenario to show, so that a later proof cannot carry one forward.
pub(super) fn keep(dir: &Path, unit: &str, at: &Before, scenario: Option<&Scenario>) -> Result<()> {
    match scenario {
        Some(Scenario::Ran(run)) => {
            let home = std::env::var("HOME").unwrap_or_default();
            let text = shown(run, at, &finding::secrets(), &home);
            artifact::write(dir, unit, FILE, &text).map(drop)
        }
        Some(Scenario::Nothing) => artifact::write(dir, unit, FILE, "").map(drop),
        Some(Scenario::Carried) => Ok(()),
        Some(Scenario::Same(_)) | None => artifact::remove(dir, unit, FILE),
    }
}

/// The proof's text once both sides showed the same: failed, so that the unit goes back to `build`.
pub(super) fn failed(text: &str, why: &str) -> String {
    let kept: Vec<&str> = text
        .lines()
        .filter(|l| !verdict::is_verdict_line(l))
        .collect();
    format!(
        "{}\n\nThe scenario showed the same before the change and after it: {why}. Either what was \
         to change was never reproduced, or the change does not change it. Find out which, and \
         mend the change, or give the scenario that shows it under `## Evidence`.\n\n{}\n",
        kept.join("\n").trim_end(),
        verdict::FAIL_LINE
    )
}

fn shown(run: &Run, at: &Before, secrets: &[String], home: &str) -> String {
    let private = |text: &str| match home {
        "" | "/" => text.to_string(),
        home => text.replace(home, "~"),
    };
    let output = |text: &str| {
        if text.is_empty() {
            return "It printed nothing.".to_string();
        }
        let text = private(&redact::redact(text, secrets));
        let Cut { text, left_out } = cut(&text);
        let mut fence = "```".to_string();
        while text.contains(&fence) {
            fence.push('`');
        }
        format!("{fence}text\n{text}\n{fence}{}", said_left_out(left_out))
    };
    let steps = private(&finding::text_clean(&run.steps, secrets));
    let Cut {
        text: steps,
        left_out,
    } = cut(&steps);
    // The cut, or a secret taken out, may have taken the end of a code block with it.
    let end = markdown::fence_end(&steps).map_or(String::new(), |end| format!("\n{end}"));
    let steps = steps + &end + &said_left_out(left_out);
    let meant = match run.seen {
        Seen::Changed => "",
        Seen::Kept if run.before == run.after => " Both show the same, as they are meant to.",
        Seen::Kept => {
            " Both are meant to show the same, and the session judged that what differs does not \
             matter."
        }
    };
    format!(
        "A review session that did not write the change ran this on the code before it and on the \
         change.{meant}\n\n{steps}\n\n**Before**, at `{}`:\n\n{}\n\n**After**, at `{}`:\n\n{}\n",
        short(&at.base),
        output(&run.before),
        short(&at.head),
        output(&run.after),
    )
}

fn said_left_out(lines: usize) -> String {
    match lines {
        0 => String::new(),
        1 => "\n\n1 more line is left out.".to_string(),
        n => format!("\n\n{n} more lines are left out."),
    }
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

struct Cut {
    text: String,
    /// How many lines.
    left_out: usize,
}

fn cut(text: &str) -> Cut {
    let all = text.lines().count();
    let kept: Vec<String> = text
        .lines()
        .take(LINES_MAX)
        .map(|line| {
            if line.chars().nth(LINE_CHARS_MAX).is_some() {
                line.chars().take(LINE_CHARS_MAX).collect::<String>() + "…"
            } else {
                line.to_string()
            }
        })
        .collect();
    Cut {
        text: kept.join("\n"),
        left_out: all.saturating_sub(LINES_MAX),
    }
}

/// The build summary as the change request shows it: with the review's run as its evidence, when
/// there is one.
pub(super) fn summary_with(dir: &Path, unit: &str, build: &str) -> String {
    match artifact::read(dir, unit, FILE) {
        Ok(run) if !run.is_empty() => evidence_replace(build, &run),
        Ok(_) | Err(_) => build.to_string(),
    }
}

fn evidence_replace(build: &str, run: &str) -> String {
    let text = |lines: &[Line]| -> String {
        let lines: Vec<&str> = lines.iter().map(|(line, _)| *line).collect();
        lines.join("\n").trim().to_string()
    };
    let is_section =
        |(line, is_code): &Line| !is_code && (line.starts_with("## ") || line.starts_with("# "));
    let is_evidence = |(line, is_code): &Line| !is_code && line.trim_end() == "## Evidence";
    let is_kept = |(line, is_code): &Line| {
        let said = line
            .trim_start_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        !is_code && KEPT_FROM_BUILD.iter().any(|label| said.starts_with(label))
    };
    let lines = markdown::lines(build);
    let (above, rest) = part_split(&lines, is_evidence);
    let (above, kept, below) = if let Some((_, rest)) = rest.split_first() {
        let (own, below) = part_split(rest, is_section);
        let (_, kept) = part_split(own, is_kept);
        (above, kept, below)
    } else {
        let (above, below) = part_split(&lines, is_section);
        (above, Part::default(), below)
    };
    let evidence = format!("## Evidence\n\n{}", run.trim());
    let parts: Vec<String> = [text(above), evidence, text(kept), text(below)]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect();
    parts.join("\n\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skill;

    const RAN: &str = "### R1\nPASS: ran it\n\n## Scenario\n\nCount the cats: `./count.sh cat pets.txt`\n\n\
         BEFORE\n```\n2\n```\n\n**AFTER**:\n\n```text\n1\n```\n\nSCENARIO: CHANGED\n\n## Workarounds\nNone";

    fn at() -> Before {
        Before {
            base: "aaaaaaaaaaaaaaaaaaaa".into(),
            head: "bbbbbbbbbbbbbbbbbbbb".into(),
        }
    }

    fn kept(evidence: &str, aim: Aim) -> (std::result::Result<Scenario, String>, Option<String>) {
        let tmp = tempfile::tempdir().unwrap();
        let found = judged(evidence, aim, Earlier::Left);
        keep(tmp.path(), "7", &at(), found.as_ref().ok()).unwrap();
        (found, artifact::read(tmp.path(), "7", FILE).ok())
    }

    #[test]
    fn the_prompts_give_the_form_ns_reads() {
        let review = skill::load_for_unit(skill::REVIEW).unwrap();
        let (_, form) = review.split_once("````\n").unwrap();
        let (form, _) = form.split_once("\n````").unwrap();
        assert!(
            matches!(read(form, Earlier::Missing), Ok(Scenario::Ran(_))),
            "{form}"
        );
        for end in [
            "CHANGED",
            "KEPT",
            "SAME: <why>",
            "CARRIED: <why>",
            "NOTHING: <why>",
        ] {
            assert!(review.contains(&format!("- `{LABEL} {end}`: ")), "{end}");
        }
        assert!(review.contains("`# The two sides of the scenario`"));
        assert!(section(&at(), Earlier::Left).contains("# The two sides of the scenario"));
        let build = skill::load_for_unit(skill::BUILD).unwrap();
        for text in [review, build] {
            for label in ["`Checks CI does not run", "`Not proven"] {
                assert!(text.contains(label), "{label}");
            }
        }
    }

    #[test]
    fn what_both_sides_showed_is_kept_with_their_commits() {
        let (found, shown) = kept(RAN, Aim::Alters);
        assert!(matches!(found, Ok(Scenario::Ran(_))));
        assert_eq!(
            shown.unwrap(),
            "A review session that did not write the change ran this on the code before it and on \
             the change.\n\nCount the cats: `./count.sh cat pets.txt`\n\n\
             **Before**, at `aaaaaaaaaaaa`:\n\n```text\n2\n```\n\n\
             **After**, at `bbbbbbbbbbbb`:\n\n```text\n1\n```\n"
        );
    }

    #[test]
    fn a_feature_a_fix_or_a_faster_way_that_shows_the_same_on_both_sides_is_found_out() {
        let same_output = RAN.replace("text\n1\n", "text\n2\n");
        let kept_so = same_output.replace("CHANGED", "KEPT");
        let said = RAN.replace("CHANGED", "SAME: it counted one before, too");
        for (evidence, aim, is_same) in [
            (RAN, Aim::Alters, false),
            (RAN, Aim::Other, false),
            (&same_output, Aim::Alters, true),
            (&same_output, Aim::Other, true),
            (&kept_so, Aim::Alters, true),
            (&kept_so, Aim::Other, false),
            (&said, Aim::Alters, true),
            (&said, Aim::Other, true),
        ] {
            let (found, shown) = kept(evidence, aim);
            assert_eq!(
                matches!(found, Ok(Scenario::Same(_))),
                is_same,
                "{evidence}"
            );
            assert_eq!(shown.is_some(), !is_same, "{evidence}");
        }
        let (_, shown) = kept(&kept_so, Aim::Other);
        assert!(shown.unwrap().contains("the same, as they are meant to."));
    }

    #[test]
    fn the_subject_of_the_commit_says_whether_a_change_is_to_alter_what_is_seen() {
        for subject in ["feat: a", "fix(cli)!: a", "perf: a"] {
            assert_eq!(Aim::of(subject), Aim::Alters, "{subject}");
        }
        for subject in ["refactor: a", "docs: a", "Add a thing", ""] {
            assert_eq!(Aim::of(subject), Aim::Other, "{subject}");
        }
    }

    #[test]
    fn a_scenario_ns_cannot_read_says_what_is_wrong_and_shows_nothing() {
        for (evidence, why) in [
            (
                "### R1\nPASS".to_string(),
                "there is no section `## Scenario`",
            ),
            (RAN.replace("SCENARIO: CHANGED", ""), "is not a section"),
            (RAN.replace("CHANGED", "FINE"), "is not a section"),
            (
                RAN.replace("SCENARIO: CHANGED", "SCENARIO: CHANGED\nSCENARIO: KEPT"),
                "is not a section",
            ),
            (RAN.replace("CHANGED", "NOTHING"), "does not say why"),
            (RAN.replace("BEFORE\n", ""), "lacks a line `BEFORE`"),
            (RAN.replace("```\n2\n```", "It said 2."), "under `BEFORE`"),
            (
                RAN.replace("Count the cats: `./count.sh cat pets.txt`", ""),
                "how to repeat it",
            ),
        ] {
            assert!(
                problem(&evidence, Earlier::Left).unwrap().contains(why),
                "{evidence}"
            );
            let (found, shown) = kept(&evidence, Aim::Alters);
            assert!(found.unwrap_err().contains(why), "{evidence}");
            assert_eq!(shown, None);
        }
        assert_eq!(problem(RAN, Earlier::Missing), None);
    }

    #[test]
    fn words_in_output_are_no_labels() {
        let quoted = RAN.replace("\n2\n", "\n2\nAFTER\n## Risk\nSCENARIO: SAME: x\n");
        let (found, shown) = kept(&quoted, Aim::Alters);
        assert!(matches!(found, Ok(Scenario::Ran(_))));
        assert!(shown
            .unwrap()
            .contains("2\nAFTER\n## Risk\nSCENARIO: SAME: x\n```"));
    }

    #[test]
    fn a_scenario_is_carried_forward_from_a_run_or_from_nothing_to_run_and_from_no_other() {
        let tmp = tempfile::tempdir().unwrap();
        let carried = "## Scenario\nSCENARIO: CARRIED: only a comment changed since";
        let keep = |evidence: &str| {
            let found = judged(evidence, Aim::Alters, Earlier::find(tmp.path(), "7"));
            keep(tmp.path(), "7", &at(), found.as_ref().ok()).unwrap();
            found.is_ok()
        };
        let summary = || summary_with(tmp.path(), "7", "mine");
        assert!(!keep(carried));
        for (first, shows_the_run) in [
            (RAN, true),
            ("## Scenario\nSCENARIO: NOTHING: only a page of docs", false),
        ] {
            assert!(keep(first) && keep(carried) && keep(carried));
            assert_eq!(summary().contains("**After**"), shows_the_run);
        }
        assert!(keep("## Scenario\nSCENARIO: SAME: no difference"));
        assert!(!keep(carried));
        assert!(section(&at(), Earlier::Missing).contains("no earlier scenario to carry forward"));
    }

    #[test]
    fn a_side_that_printed_nothing_says_so() {
        for empty in ["```\n```", "```\n\n```"] {
            let silent = RAN.replace("```\n2\n```", empty);
            let shown = kept(&silent, Aim::Alters).1.unwrap();
            assert!(
                shown.contains("**Before**, at `aaaaaaaaaaaa`:\n\nIt printed nothing.\n\n"),
                "{shown}"
            );
        }
    }

    #[test]
    fn what_is_said_of_the_two_sides_is_true_to_what_is_shown() {
        let differs = RAN.replace("CHANGED", "KEPT");
        let shown = kept(&differs, Aim::Other).1.unwrap();
        assert!(!shown.contains("Both show the same"), "{shown}");
        assert!(shown.contains("what differs does not matter."), "{shown}");

        let lines = "same\n".repeat(LINES_MAX);
        let late = RAN
            .replace("\n2\n", &format!("\n{lines}2\n"))
            .replace("\n1\n", &format!("\n{lines}1\n"));
        let why = kept(&late, Aim::Alters).0.unwrap_err();
        assert!(why.contains("keep the lines that differ"), "{why}");
    }

    #[test]
    fn long_steps_leave_the_sections_below_them_whole() {
        let steps = "Count the cats: `./count.sh cat pets.txt`";
        let key = "-----BEGIN PRIVATE KEY-----\nabc\n";
        for (open, end) in [("```sh", "```"), ("~~~", "~~~"), ("````md\n```", "````")] {
            for body in ["run\n".repeat(25), key.to_string()] {
                let long = RAN.replace(steps, &format!("{open}\n{body}{end}"));
                let run = kept(&long, Aim::Alters).1.unwrap();
                let text = evidence_replace("## Evidence\n\nMine.\n\n## Risk\n\nLow.", &run);
                let words: Vec<&str> = markdown::lines(&text)
                    .into_iter()
                    .filter(|(_, is_code)| !is_code)
                    .map(|(line, _)| line)
                    .collect();
                for line in ["**Before**, at `aaaaaaaaaaaa`:", "## Risk"] {
                    assert!(words.contains(&line), "{line}: {text}");
                }
                assert_eq!(
                    words
                        .iter()
                        .any(|l| l.ends_with("more lines are left out.")),
                    body != key,
                    "{text}"
                );
            }
        }
    }

    #[test]
    fn long_output_is_cut_and_says_how_much_is_left_out() {
        let lines = |n: usize| (1..=n).map(|i| format!("line {i}\n")).collect::<String>();
        let shown = |n: usize| {
            let long = RAN.replace("\n2\n", &format!("\n{}", lines(n)));
            kept(&long, Aim::Alters).1.unwrap()
        };
        assert!(!shown(20).contains("left out"));
        let one = shown(21);
        assert!(
            one.contains("line 20\n```\n\n1 more line is left out."),
            "{one}"
        );
        assert!(shown(45).contains("25 more lines are left out."));
        let wide = kept(
            &RAN.replace("\n2\n", &format!("\n{}\n", "é".repeat(400))),
            Aim::Alters,
        );
        assert!(wide
            .1
            .unwrap()
            .contains(&format!("\n{}…\n", "é".repeat(300))));
    }

    #[test]
    fn secrets_the_home_directory_and_comments_do_not_reach_the_change_request() {
        let run = Run {
            seen: Seen::Changed,
            steps: "Run it in /home/ann/x <!-- hidden".into(),
            before: "key hunter2hunter2 at /home/ann/x".into(),
            after: "ghp_0123456789abcdefghij and\n````\n".into(),
        };
        let text = shown(&run, &at(), &["hunter2hunter2".to_string()], "/home/ann");
        for private in ["/home/ann", "hunter2", "ghp_0123", "<!--"] {
            assert!(!text.contains(private), "{private}: {text}");
        }
        assert!(text.contains("at ~/x"), "{text}");
        assert!(text.contains("`````text\n"), "{text}");
    }

    #[test]
    fn the_run_takes_the_place_of_the_builds_evidence_but_for_what_it_cannot_stand_in_for() {
        let run = "The run.\n";
        for (build, expected) in [
            (
                "**Changed**: a.\n\n## Evidence\n\nMine:\n\n```\n## Risk\nNot proven\n```\n\n\
                 Checks CI does not run: the board, `run.sh`:\n\n```\nok\n```\n\n**Not proven**: b.\n\n\
                 ## Risk\n\nLow.\n",
                "**Changed**: a.\n\n## Evidence\n\nThe run.\n\nChecks CI does not run: the board, \
                 `run.sh`:\n\n```\nok\n```\n\n**Not proven**: b.\n\n## Risk\n\nLow.\n",
            ),
            (
                "a\n\n## Evidence\n\nMine.\n\n## Risk\n\nLow.",
                "a\n\n## Evidence\n\nThe run.\n\n## Risk\n\nLow.\n",
            ),
            (
                "a\n\n## Testing\n\nMine.",
                "a\n\n## Evidence\n\nThe run.\n\n## Testing\n\nMine.\n",
            ),
            ("a", "a\n\n## Evidence\n\nThe run.\n"),
        ] {
            assert_eq!(evidence_replace(build, run), expected);
        }
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(summary_with(tmp.path(), "7", "as it is"), "as it is");
    }
}
