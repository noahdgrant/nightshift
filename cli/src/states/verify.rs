use anyhow::{Context as _, Result};

use std::path::Path;

use super::rounds::Rounds;
use super::verdict::{self, Verdict, INCONCLUSIVE_LINE};
use super::{check, findings, Context, Done};
use crate::artifact;
use crate::manifest::Place;
use crate::skill;
use crate::state::{Outcome, State};

/// Has the harness check the build against the unit's description by running it. See
/// [`check::run`] for how it ends. Every verification is kept as `verify-<n>.md`, and one after a
/// failing or inconclusive verification is shown that one. A verification that is inconclusive
/// right after an inconclusive one leaves the unit unprovable, so it is stuck.
pub fn run(ctx: &mut Context) -> Result<Done> {
    let dir = ctx
        .workspace
        .as_ref()
        .context("verify ran before setup made a workspace")?
        .path
        .clone();
    let id = ctx.unit.to_string();
    let unit = crate::forge::unit_described_get(ctx.forge.as_ref(), &dir, ctx.unit)?;
    let build = artifact::read(&dir, &id, "build.md")?;
    let skill = skill::load(skill::VERIFY)?;
    let verifications = Rounds::new(&dir, &id, "verify");
    let previous = verifications.last_unmet();
    let outcome = check::run(
        ctx,
        State::Verify,
        Place::Verify,
        true,
        prompt(&skill, &unit.title, &unit.body, &build, previous.as_deref()),
    )?;
    let text = artifact::read(&dir, &id, "evidence.md")?;
    let kept = verifications.keep(&text)?;
    let again = previous
        .as_deref()
        .is_some_and(|p| verdict::parse(p) == Some(Verdict::Inconclusive));
    Ok(Done {
        outcome: match outcome {
            Outcome::Inconclusive if again => Outcome::Unprovable,
            other => other,
        },
        facts: super::Facts::check(
            verdict::parse(&text),
            findings::verification(&text).len(),
            &kept,
        ),
    })
}

const NOT_PROVEN_HEADING: &str = "Not proven (Should, Could)";

/// What a human needs to unstick a unit verify could not prove: the sections of the last
/// verification that are inconclusive (leaving out those under `Not proven (Should, Could)`), each with what would make it checkable. The whole
/// verification when none can be told apart.
pub fn unproven_note(dir: &Path, unit: &str) -> Result<String> {
    let text = last_read(dir, unit)?;
    let unproven = unproven_sections(&text);
    let body = if unproven.is_empty() {
        text.trim().to_string()
    } else {
        unproven.join("\n\n")
    };
    Ok(format!(
        "Verification could not prove these Must requirements, twice, so this unit is stuck and a person looks first. \
         Each says what would make it checkable.\n\n{body}\n"
    ))
}

/// The Must requirements the last verification left unproven, one section each, as
/// `unproven_note` words them. An empty list when none can be told apart; an error when the unit has no verification to read.
pub fn unproven_list(dir: &Path, unit: &str) -> Result<Vec<String>> {
    Ok(unproven_sections(&last_read(dir, unit)?))
}

fn last_read(dir: &Path, unit: &str) -> Result<String> {
    let n = Rounds::new(dir, unit, "verify").so_far();
    artifact::read(dir, unit, &format!("verify-{n}.md"))
}

fn unproven_sections(text: &str) -> Vec<String> {
    let mut sections: Vec<Vec<&str>> = Vec::new();
    // The level of the `Not proven (Should, Could)` heading while inside it: a Should or Could
    // does not stick the unit, so nothing under that heading goes in the note.
    let mut skipping: Option<usize> = None;
    for line in text.lines().filter(|l| l.trim() != INCONCLUSIVE_LINE) {
        if line.starts_with('#') {
            let level = line.chars().take_while(|c| *c == '#').count();
            if skipping.is_some_and(|l| level <= l) {
                skipping = None;
            }
            if skipping.is_none() && line.contains(NOT_PROVEN_HEADING) {
                skipping = Some(level);
            }
        }
        if skipping.is_some() {
            continue;
        }
        if line.starts_with('#') || sections.is_empty() {
            sections.push(Vec::new());
        }
        sections
            .last_mut()
            .expect("a section was just pushed")
            .push(line);
    }
    sections
        .iter()
        .map(|s| s.join("\n"))
        .filter(|s| s.contains("INCONCLUSIVE"))
        .collect()
}

pub(crate) fn prompt(
    skill: &str,
    title: &str,
    body: &str,
    build: &str,
    previous: Option<&str>,
) -> String {
    let previous = previous
        .map(|text| format!("\n# Findings from the previous verification\n\n{text}"))
        .unwrap_or_default();
    format!(
        "{}\n\n# The unit\n\n## {title}\n\n{body}\n\n# The build summary\n\n{build}\n{previous}",
        skill
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_note_keeps_only_the_unproven_sections() {
        let tmp = tempfile::tempdir().unwrap();
        Rounds::new(tmp.path(), "7", "verify")
            .keep("### R1\nPASS\n\n### R2\nINCONCLUSIVE: needs staging\nVERDICT: INCONCLUSIVE\n")
            .unwrap();
        let note = unproven_note(tmp.path(), "7").unwrap();
        assert!(
            note.contains("### R2\nINCONCLUSIVE: needs staging"),
            "{note}"
        );
        assert!(!note.contains("R1"), "{note}");
        assert!(!note.contains("VERDICT"), "{note}");
    }

    #[test]
    fn the_note_leaves_out_the_unproven_should_and_could() {
        let tmp = tempfile::tempdir().unwrap();
        Rounds::new(tmp.path(), "7", "verify")
            .keep("### R1\nINCONCLUSIVE: needs staging\n\n## Not proven (Should, Could)\n\n### R2\nINCONCLUSIVE: costly run\n\n## Workarounds\nNone\nVERDICT: INCONCLUSIVE\n")
            .unwrap();
        let note = unproven_note(tmp.path(), "7").unwrap();
        assert!(
            note.contains("### R1\nINCONCLUSIVE: needs staging"),
            "{note}"
        );
        assert!(!note.contains("R2"), "{note}");
        assert!(!note.contains("costly run"), "{note}");
    }

    #[test]
    fn the_note_keeps_a_must_written_before_the_not_proven_heading() {
        let tmp = tempfile::tempdir().unwrap();
        Rounds::new(tmp.path(), "7", "verify")
            .keep("### R1\nINCONCLUSIVE: needs staging\n\n### R2\nPASS\n\n## Not proven (Should, Could)\n### R3\nINCONCLUSIVE: costly run\n### R4\nINCONCLUSIVE: slow\nVERDICT: INCONCLUSIVE\n")
            .unwrap();
        let note = unproven_note(tmp.path(), "7").unwrap();
        assert!(
            note.contains("### R1\nINCONCLUSIVE: needs staging"),
            "{note}"
        );
        assert!(!note.contains("R3") && !note.contains("R4"), "{note}");
    }

    #[test]
    fn the_verify_skill_ends_pass_when_only_a_should_is_unproven() {
        let file = format!(
            "{}/../skills/ns-verify/SKILL.md",
            env!("CARGO_MANIFEST_DIR")
        );
        let skill = std::fs::read_to_string(file).unwrap();
        assert!(skill.contains(
            "when no requirement is FAIL and at least one **Must** requirement is INCONCLUSIVE"
        ));
        assert!(skill.contains(&format!("`## {NOT_PROVEN_HEADING}`")));
        assert!(skill.contains("with every Must PASS, the verdict is PASS"));
        assert!(skill.contains("A Should or Could that is FAIL still makes the verdict FAIL"));
        assert!(skill.contains("counts as a Must"));
    }

    #[test]
    fn the_note_holds_the_whole_verification_when_no_section_is_marked() {
        let tmp = tempfile::tempdir().unwrap();
        Rounds::new(tmp.path(), "7", "verify")
            .keep("could not run it\nVERDICT: INCONCLUSIVE\n")
            .unwrap();
        let note = unproven_note(tmp.path(), "7").unwrap();
        assert!(note.contains("could not run it"), "{note}");
    }
}
