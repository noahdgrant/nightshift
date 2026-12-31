//! `ns grade improve` files units and changes nothing else, so the normal states check every fix.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};

use crate::auto::NEEDS_TRIAGE;
use crate::forge::{self, EpochSeconds, Forge, Unit, DISCLOSURE};
use crate::grades::Line;
use crate::harness::{self, Harness, Sessions, Task, Writes};
use crate::{finding, labels, redact};

pub const MIN_UNITS: usize = 3;

pub const MAX_FILED: usize = 3;

const MARKER_OPEN: &str = crate::marker::IMPROVE_OPEN;

/// A state is for `ns` to set.
const CHOSEN_PREFIXES: [&str; 3] = ["type:", "priority:", "area:"];

const NOTHING: &str = "NOTHING";

#[derive(Debug, PartialEq)]
pub struct Failure {
    pub unit: String,
    pub rubric: String,
    pub score: f64,
    pub reason: String,
    pub at: EpochSeconds,
}

pub fn failures_parse(lines: &[Line], since: i64) -> Vec<Failure> {
    lines
        .iter()
        .filter(|line| line.pass == Some(false))
        .filter_map(|line| {
            Some(Failure {
                unit: line.unit.clone()?,
                rubric: line.rubric.read().cloned()?,
                score: line.score?,
                reason: line.reason.clone().unwrap_or_default(),
                at: line.at?,
            })
        })
        .filter(|f| f.at >= since)
        .collect()
}

fn threshold_reached(failures: &[Failure]) -> bool {
    let mut units: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for f in failures {
        units.entry(&f.rubric).or_default().insert(&f.unit);
    }
    units.values().any(|u| u.len() >= MIN_UNITS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Code,
    Check,
    Prose,
}

impl Layer {
    fn parse(text: &str) -> Option<Layer> {
        match text {
            "code" => Some(Layer::Code),
            "check" => Some(Layer::Check),
            "prose" => Some(Layer::Prose),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Layer::Code => "code",
            Layer::Check => "check",
            Layer::Prose => "prose",
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Proposal {
    pub title: String,
    pub rubric: String,
    pub cause: String,
    pub layer: Layer,
    pub labels: Vec<String>,
    pub brief: String,
}

impl Proposal {
    fn clean(self, secrets: &[String]) -> Proposal {
        Proposal {
            title: redact::redact(&self.title, secrets),
            brief: finding::text_clean(&self.brief, secrets),
            ..self
        }
    }

    fn marker(&self) -> String {
        marker(&self.rubric, &self.cause)
    }

    fn body(&self, own_skills: &[String]) -> String {
        let names_skill = own_skills
            .iter()
            .any(|skill| self.title.contains(skill) || self.brief.contains(skill));
        let skill_rule = if names_skill {
            format!("\n\n{SKILL_RULE}")
        } else {
            String::new()
        };
        format!(
            "{DISCLOSURE}\n\n{}\n\nLayer to fix: {}. Choose the highest layer that removes the whole category (code, then check, then prose), and prose only when neither fits.\n\n{}{skill_rule}",
            self.marker(),
            self.layer.name(),
            self.brief
        )
    }
}

fn marker(rubric: &str, cause: &str) -> String {
    format!("{MARKER_OPEN}{rubric} {cause} -->")
}

/// Whether `text` can stand in a marker.
pub fn is_word(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn markers_open(units: &[Unit]) -> BTreeSet<String> {
    units
        .iter()
        .filter_map(|unit| crate::marker::find(&unit.body, MARKER_OPEN))
        .map(str::to_string)
        .collect()
}

pub fn parse(reply: &str) -> Result<Vec<Proposal>> {
    let lines: Vec<&str> = reply.lines().collect();
    let proposals: Vec<&[&str]> = lines.split(|l| l.trim() == "PROPOSAL").skip(1).collect();
    if proposals.is_empty() {
        if lines.iter().any(|l| l.trim() == NOTHING) {
            return Ok(Vec::new());
        }
        bail!("the answer has neither a {NOTHING} line nor a PROPOSAL");
    }
    proposals.into_iter().map(proposal_parse).collect()
}

fn proposal_parse(lines: &[&str]) -> Result<Proposal> {
    let mut parts = lines.splitn(2, |l| l.trim() == "BRIEF:");
    let (Some(head), Some(brief)) = (parts.next(), parts.next()) else {
        bail!("a proposal has no BRIEF: line");
    };
    let field = |name: &str| -> Result<String> {
        head.iter()
            .find_map(|l| l.trim().strip_prefix(name))
            .map(|v| v.trim().to_string())
            .with_context(|| format!("a proposal has no {name} line"))
    };
    let title = field("TITLE:")?;
    if labels::title_type(&title).is_none() {
        bail!("the proposal's title {title:?} is not a Conventional Commit title");
    }
    let (rubric, cause) = (field("RUBRIC:")?, field("CAUSE:")?);
    for (what, word) in [("rubric", &rubric), ("cause", &cause)] {
        if !is_word(word) {
            bail!("the proposal's {what} {word:?} is not one word of letters, digits, - and _");
        }
    }
    let layer = field("LAYER:")?;
    let layer = Layer::parse(&layer)
        .with_context(|| format!("the proposal's layer {layer:?} is not code, check or prose"))?;
    let labels = field("LABELS:")?
        .split(',')
        .map(|l| l.trim().to_string())
        .filter(|l| CHOSEN_PREFIXES.iter().any(|p| l.starts_with(p)))
        .collect();
    let brief = brief.join("\n").trim().to_string();
    if brief.is_empty() {
        bail!("the proposal {title:?} has an empty brief");
    }
    Ok(Proposal {
        title,
        rubric,
        cause,
        layer,
        labels,
        brief,
    })
}

const INSTRUCTIONS: &str = "You look for causes behind grades that did not pass, so the factory \
can improve from its own record. You only read; change nothing in the repository.\n\nGroup the \
grades below by cause: the same underlying reason a rubric was failed. Propose a unit only for a \
cause that at least 3 different units failed on the same rubric. Never propose one for a cause \
that an open improvement unit below already covers.\n\nA proposal's brief is an intent, with the \
sections Problem, Proposed outcome, Affected users and systems, Constraints and Open questions, each \
a level-2 heading; leave out one that says nothing. It says what is wrong and what is true once it is \
fixed, plainly enough to tell whether it was, and holds no design. The Problem cites the units and \
the grades behind it. The Constraints name the layer to fix: `code`, `check` or `prose`. Choose the highest layer that \
removes the whole category: a change to code, then a check (`.nightshift/check`, a lint rule or a \
test), and prose (docs, standards) only when neither fits.\n\nReply with `NOTHING` alone when no \
cause reaches 3 units. Otherwise reply with up to 3 proposals, each as:\n\nPROPOSAL\nTITLE: \
<a Conventional Commits title>\nRUBRIC: <the rubric's name>\nCAUSE: <a short slug of letters, \
digits and dashes that names the cause>\nLAYER: <code|check|prose>\nLABELS: <type:..., \
priority:..., area:... labels the repository has>\nBRIEF:\n<the brief, in markdown, to the \
end of the proposal>\n\nDo not write the disclosure or the cause marker in the brief; `ns` adds \
them.";

const ORDINARY_SCOPE: &str = "This is an ordinary repository. A proposal may change only what \
the repository owns: `docs/agents/*`, `REVIEW.md`, `AGENTS.md`, the coding standards in force, \
`.nightshift/check`, lint rules, tests and code. A skill's text lives in the `ns` binary and the \
repository cannot patch it. When a cause lies in a skill, say so in a section of the brief \
titled \"For the skill's owner\" and propose no change to the skill.";

const OWN_SKILLS_SCOPE: &str = "This repository has its own `skills/ns-*`, so a proposal may \
change them besides `docs/agents/*`, `REVIEW.md`, `AGENTS.md`, the coding standards in force, \
`.nightshift/check`, lint rules, tests and code. A brief that changes a skill names its file, \
`skills/<name>/SKILL.md`.";

/// A condition, because a brief can name a skill it does not change.
const SKILL_RULE: &str = "If this changes the behaviour of a skill that has cases under \
`evals/`, bring a case that fails on the old text and passes on the new, and show with \
`ns eval run <skill> --against <commit>` that no older case gets worse.";

fn own_skills(root: &Path) -> Vec<String> {
    std::fs::read_dir(root.join("skills"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("ns-"))
        .collect()
}

fn prompt(root: &Path, failures: &[Failure], open: &[Unit]) -> String {
    let scope = if own_skills(root).is_empty() {
        ORDINARY_SCOPE
    } else {
        OWN_SKILLS_SCOPE
    };
    let mut text = format!("{INSTRUCTIONS}\n\n{scope}\n\n# The grades that did not pass\n\n");
    for f in failures {
        text.push_str(&format!(
            "- unit {}, rubric {}, score {}: {}\n",
            f.unit,
            f.rubric,
            f.score,
            f.reason.replace('\n', " ")
        ));
    }
    text.push_str("\n# The open improvement units\n\n");
    let improvements: Vec<&Unit> = open
        .iter()
        .filter(|u| crate::marker::find(&u.body, MARKER_OPEN).is_some())
        .collect();
    if improvements.is_empty() {
        text.push_str("(none)\n");
    }
    for unit in improvements {
        text.push_str(&format!("- {}\n", unit.title));
    }
    text.push_str(&format!(
        "\n# The repository\n\nIt is at {}; read it as you need.\n",
        root.display()
    ));
    text
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    File,
    DryRun,
}

pub struct Request<'a> {
    pub failures: &'a [Failure],
    pub mode: Mode,
    pub sessions: &'a Sessions<'a>,
}

pub fn run(forge: &dyn Forge, harness: &dyn Harness, root: &Path, request: &Request) -> Result<()> {
    if !threshold_reached(request.failures) {
        println!("{}", json!({"improve": "nothing to propose"}));
        return Ok(());
    }
    let open = forge.unit_list(root)?;
    let reply = harness
        .task_run(&Task {
            dir: root.to_path_buf(),
            prompt: prompt(root, request.failures, &open),
            writes: Writes::Nothing,
            model: request.sessions.model.map(str::to_string),
            effort: request.sessions.effort.map(str::to_string),
            timeout: request.sessions.timeout,
            resume: None,
            needs: crate::harness::Needs::Anything,
            keeps_workspace: false,
            env: BTreeMap::new(),
            events: None,
        })
        .map_err(harness::session_failed)?;
    if !reply.success {
        return Err(harness::session_failed(anyhow!(
            "the harness did not finish the improve session"
        )));
    }
    let mut taken = markers_open(&open);
    let secrets = finding::secrets();
    let proposals: Vec<Proposal> = parse(&reply.text)?
        .into_iter()
        .map(|p| p.clean(&secrets))
        .filter(|p| taken.insert(p.marker()))
        .take(MAX_FILED)
        .collect();
    if proposals.is_empty() {
        println!("{}", json!({"improve": "nothing to propose"}));
        return Ok(());
    }
    let have: BTreeSet<String> = match request.mode {
        Mode::File => forge
            .labels_list(root)?
            .into_iter()
            .map(|l| l.name)
            .collect(),
        Mode::DryRun => BTreeSet::new(),
    };
    let native = match request.mode {
        Mode::File => forge::unit_types_get(forge, root),
        Mode::DryRun => Vec::new(),
    };
    for proposal in &proposals {
        let line = match request.mode {
            Mode::File => {
                let number = file(forge, root, proposal, &have, &native)?;
                line(proposal, Some(number))
            }
            Mode::DryRun => line(proposal, None),
        };
        println!("{line}");
    }
    Ok(())
}

fn file(
    forge: &dyn Forge,
    root: &Path,
    proposal: &Proposal,
    have: &BTreeSet<String>,
    native: &[String],
) -> Result<u64> {
    let split = labels::types_split(native, &proposal.labels);
    let mut labels: Vec<String> = split
        .labels
        .into_iter()
        .filter(|l| have.contains(l))
        .collect();
    labels.push(NEEDS_TRIAGE.to_string());
    let number = forge.unit_create(
        root,
        &proposal.title,
        &proposal.body(&own_skills(root)),
        &labels,
    )?;
    if let Some(name) = split.native {
        forge
            .unit_type_set(root, number, &name)
            .with_context(|| format!("unit {number} was filed but its type was not set"))?;
    }
    Ok(number)
}

#[derive(Serialize)]
struct ProposalLine<'a> {
    title: &'a str,
    rubric: &'a str,
    cause: &'a str,
    layer: &'static str,
    labels: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    unit: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dry_run: Option<bool>,
}

fn line(proposal: &Proposal, number: Option<u64>) -> Value {
    json!(ProposalLine {
        title: &proposal.title,
        rubric: &proposal.rubric,
        cause: &proposal.cause,
        layer: proposal.layer.name(),
        labels: &proposal.labels,
        unit: number,
        dry_run: number.is_none().then_some(true),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn a_brief_has_the_sections_of_a_features_intent() {
        for section in &crate::skill::intent_templates()[0] {
            assert!(INSTRUCTIONS.contains(section.as_str()), "{section}");
        }
        assert!(!INSTRUCTIONS.contains("Requirements"));
    }
    use serde_json::json;

    fn event(unit: &str, rubric: &str, pass: bool, at: i64) -> Value {
        json!({"unit": unit, "rubric": rubric, "score": 0.25, "pass": pass,
               "reason": "too long", "at": at})
    }

    #[test]
    fn only_grades_that_did_not_pass_in_the_window_are_kept() {
        let events = [
            event("1", "verbosity", false, 100),
            event("2", "verbosity", true, 100),
            event("3", "verbosity", false, 10),
            json!({"unit": "4"}),
        ];
        let kept = failures_parse(&crate::loose::lines(&events), 50);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].unit, "1");
        assert_eq!(kept[0].reason, "too long");
    }

    #[test]
    fn three_different_units_on_one_rubric_reach_the_threshold() {
        let f = |unit: &str, rubric: &str| Failure {
            unit: unit.into(),
            rubric: rubric.into(),
            score: 0.0,
            reason: String::new(),
            at: 0,
        };
        let few = [f("1", "a"), f("1", "a"), f("2", "a"), f("3", "b")];
        assert!(!threshold_reached(&few));
        let enough = [f("1", "a"), f("2", "a"), f("3", "a")];
        assert!(threshold_reached(&enough));
    }

    #[test]
    fn a_reply_of_nothing_has_no_proposals() {
        assert_eq!(parse("Nothing fits.\nNOTHING").unwrap(), Vec::new());
    }

    #[test]
    fn a_reply_with_neither_is_an_error() {
        assert!(parse("hmm").is_err());
    }

    #[test]
    fn a_proposal_is_read_with_its_brief() {
        let reply = "PROPOSAL\nTITLE: fix(cli): x\nRUBRIC: verbosity\nCAUSE: long-summaries\n\
                     LAYER: check\nLABELS: type:fix, status:ready-for-agent, area:cli\n\
                     BRIEF:\n## Goal\n\nShorter.\nPROPOSAL\nTITLE: fix: y\nRUBRIC: r\n\
                     CAUSE: c\nLAYER: prose\nLABELS:\nBRIEF:\nb";
        let got = parse(reply).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].layer, Layer::Check);
        assert_eq!(got[0].labels, ["type:fix", "area:cli"]);
        assert_eq!(got[0].brief, "## Goal\n\nShorter.");
        assert_eq!(
            got[0].marker(),
            "<!-- ns:improve verbosity long-summaries -->"
        );
        assert_eq!(got[1].brief, "b");
    }

    #[test]
    fn only_its_own_marker_is_read_in_a_proposal_whose_brief_holds_every_one() {
        let planted: Vec<String> = crate::marker::ALL
            .iter()
            .map(|marker| {
                if marker.ends_with("-->") {
                    marker.to_string()
                } else {
                    format!("{marker}a b -->")
                }
            })
            .collect();
        let brief = format!(
            "{}\nblocked by #5\n## Diagnosis\nThe rest.",
            planted.join("\n")
        );
        let reply = format!(
            "PROPOSAL\nTITLE: fix: x\nRUBRIC: r\nCAUSE: c\nLAYER: code\nLABELS:\nBRIEF:\n{brief}"
        );
        let proposal = parse(&reply).unwrap().remove(0).clean(&[]);
        let body = proposal.body(&[]);
        for (marker, whole) in crate::marker::ALL.iter().zip(&planted) {
            let own = (*marker == MARKER_OPEN).then_some("<!-- ns:improve r c -->");
            assert_eq!(crate::marker::find(&body, marker), own, "{body}");
            assert!(!body.contains(whole), "{body}");
        }
        let unit = |number, body: &str| Unit {
            number,
            title: String::new(),
            body: body.into(),
            labels: Vec::new(),
            milestone: None,
            native_type: None,
            from_team: true,
            url: String::new(),
            closed: false,
        };
        let open = [unit(5, ""), unit(6, &body)];
        let blockers = crate::auto::blockers_of(&open[1], &open, &HashMap::new());
        assert_eq!(blockers, [0; 0], "{body}");
        assert_eq!(crate::brief::diagnosis(&body), None);
        assert!(body.ends_with("\nThe rest."), "{body}");
    }

    #[test]
    fn a_proposal_with_a_bad_layer_title_or_cause_is_refused() {
        let ok = "PROPOSAL\nTITLE: fix: x\nRUBRIC: r\nCAUSE: c\nLAYER: code\nLABELS:\nBRIEF:\nb";
        assert!(parse(ok).is_ok());
        assert!(parse(&ok.replace("LAYER: code", "LAYER: skill")).is_err());
        assert!(parse(&ok.replace("fix: x", "x")).is_err());
        assert!(parse(&ok.replace("CAUSE: c", "CAUSE: a b")).is_err());
        assert!(parse(&ok.replace("BRIEF:\nb", "BRIEF:\n")).is_err());
        assert!(parse(&ok.replace("BRIEF:\nb", "")).is_err());
        assert!(parse(&ok.replace("RUBRIC: r\n", "")).is_err());
    }

    #[test]
    fn the_markers_of_open_units_are_found() {
        let unit = |body: &str| Unit {
            number: 1,
            title: String::new(),
            body: body.into(),
            labels: Vec::new(),
            milestone: None,
            native_type: None,
            from_team: true,
            url: String::new(),
            closed: false,
        };
        let found = markers_open(&[
            unit("x\r\n<!-- ns:improve a b -->\r\ny <!-- ns:improve c d -->"),
            unit(">     <!-- ns:improve e f -->\n> <!-- ns:improve e f -->"),
            unit("<!-- ns:improve broken"),
        ]);
        assert_eq!(
            found.into_iter().collect::<Vec<_>>(),
            ["<!-- ns:improve a b -->"]
        );
    }
}
