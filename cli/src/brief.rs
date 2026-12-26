//! The parts of a unit's spec and plan that `ns` itself reads.

use anyhow::{bail, Result};

const SLICES: &str = "## Slices";
const CHILD_UNITS: &str = "## Child units";
const DIAGNOSIS: &str = "## Diagnosis";
/// What a plan has besides its slices.
const PLAN_SECTIONS: [&str; 2] = ["## What changes", "## Risks"];

/// What a planning session answered with. Both hold the whole plan.
#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    /// The unit is one change, built slice by slice.
    Slices(String),
    /// The unit is too large for one change: the child units it could be cut into, which a person
    /// approves and files.
    ChildUnits(String),
}

/// The diagnosis that `text`, a spec or a description, ends with, without its heading.
pub fn diagnosis(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let at = lines.iter().position(|l| l.trim() == DIAGNOSIS)?;
    Some(lines[at + 1..].join("\n").trim().to_string())
}

/// `spec`, empty when the unit has none, with `diagnosis` as its last section.
pub fn spec_diagnosed(spec: &str, diagnosis: &str) -> String {
    format!("{}\n\n{DIAGNOSIS}\n\n{diagnosis}", spec.trim())
        .trim()
        .to_string()
}

/// Whether `plan`, one a unit has, is a cut into child units.
pub fn is_cut(plan: &str) -> bool {
    plan.lines().any(|l| l.trim_end() == CHILD_UNITS)
}

/// The lines of `plan` under its heading `## What changes`, up to the next heading of that level or a
/// higher one.
pub fn changes_section(plan: &str) -> Vec<&str> {
    let mut lines = plan.lines();
    lines.any(|l| l.trim_end() == PLAN_SECTIONS[0]);
    lines
        .take_while(|l| !l.starts_with("# ") && !l.starts_with("## "))
        .collect()
}

/// The plan in a planning session's `reply`: all from the first heading of a plan on.
pub fn plan_parse(reply: &str) -> Result<Plan> {
    let lines: Vec<&str> = reply.lines().map(str::trim_end).collect();
    let Some(start) = lines.iter().position(|l| [SLICES, CHILD_UNITS].contains(l)) else {
        bail!("the answer is no plan:\n{}", reply.trim());
    };
    let (first, rest) = (lines[start], &lines[start + 1..]);
    let numbered = rest.iter().take_while(|l| !l.starts_with("## ")).any(|l| {
        let digits = l.chars().take_while(char::is_ascii_digit).count();
        digits > 0 && l[digits..].starts_with(". ")
    });
    if !numbered {
        bail!("the {first} section of the plan lists nothing");
    }
    let text = lines[start..].join("\n").trim().to_string();
    if first == CHILD_UNITS {
        return Ok(Plan::ChildUnits(text));
    }
    if let Some(missing) = PLAN_SECTIONS.iter().find(|s| !rest.contains(s)) {
        bail!("the plan has no {missing} section");
    }
    Ok(Plan::Slices(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLICES_TEXT: &str = "## Slices\n\n1. **A**: does a. Proof: test a.\n\n\
        ## What changes\n\n- `a.rs`: a.\n\n## Risks\n\nNone.";

    #[test]
    fn a_diagnosis_is_the_last_section_of_the_spec_or_of_a_description() {
        let alone = spec_diagnosed("", "### Repro\nrun it");
        assert_eq!(alone, "## Diagnosis\n\n### Repro\nrun it");
        assert_eq!(
            spec_diagnosed("Goal.\n", "It is off by one."),
            "Goal.\n\n## Diagnosis\n\nIt is off by one."
        );
        assert_eq!(diagnosis(&alone).as_deref(), Some("### Repro\nrun it"));
        let described = "It crashes.\r\n\r\n## Diagnosis\r\n\r\nknown\r\n";
        assert_eq!(diagnosis(described).as_deref(), Some("known"));
        assert_eq!(diagnosis("It crashes."), None);
    }

    #[test]
    fn the_plan_is_the_answer_from_its_first_heading_on() {
        assert_eq!(
            plan_parse(&format!("Here you go.\n\n{SLICES_TEXT}\n")).unwrap(),
            Plan::Slices(SLICES_TEXT.into())
        );
        let cut = "## Child units\n\n1. **A**: a.\n2. **B**: b.";
        assert_eq!(
            plan_parse(&format!("It is large.\n\n{cut}\n")).unwrap(),
            Plan::ChildUnits(cut.into())
        );
    }

    #[test]
    fn an_answer_that_is_no_whole_plan_is_refused_and_says_why() {
        for (reply, why) in [
            ("The outcome says nothing to pass.", "says nothing to pass."),
            ("1. **A**: x.", "no plan"),
            ("## Slices\n\nnone yet\n\n## Risks\n\n1. One.", "## Slices"),
            ("## Child units\n\nnone yet", "## Child units"),
            (
                "## Slices\n\n1. **A**: x.\n\n## Risks\n\nNone.",
                "## What changes",
            ),
            (
                "## Slices\n\n1. **A**: x.\n\n## What changes\n\n- a",
                "## Risks",
            ),
        ] {
            let err = plan_parse(reply).unwrap_err().to_string();
            assert!(err.contains(why), "{reply}: {err}");
        }
    }
}
