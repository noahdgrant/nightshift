//! What `ns` finds by itself, through a signal or a scan. A unit of one that is closed as not
//! planned is a dismissal, whose finding is not filed again.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{bail, Context, Result};

use crate::filing::{self, Draft};
use crate::forge::{self, Forge, Unit};
use crate::harness::{self, Harness, Needs, Reply, Sessions, Task, Writes};
use crate::{auto, brief, redact, status};

pub const SECTIONS: [&str; 6] = [
    "What happens",
    "What should happen",
    "How to reproduce it",
    "Impact",
    "Evidence",
    "Since when",
];

pub const DECISION: &str = "A person decides what happens to it: `ns unit triage` sends it on, or \
     closes it as not planned when its session answers `wontfix`. To dismiss it yourself, close it \
     as not planned with a comment that says why. Either way the same finding is not filed again.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Intent {
    pub title: String,
    pub text: String,
}

impl Intent {
    pub fn clean(self, secrets: &[String]) -> Intent {
        Intent {
            title: redact::redact(&self.title, secrets),
            text: text_clean(&self.text, secrets),
        }
    }

    pub fn parse(lines: &[&str]) -> Option<Result<Intent>> {
        let mut parts = lines.splitn(2, |l| l.trim() == "INTENT:");
        let (head, below) = (parts.next()?, parts.next()?);
        let read = || {
            let title = field(head, "TITLE:").context("the session's intent has no TITLE: line")?;
            let text = below.join("\n");
            let found: Vec<&str> = text
                .lines()
                .filter_map(|l| l.strip_prefix("## "))
                .map(str::trim)
                .collect();
            if found != SECTIONS {
                bail!(
                    "the session's intent has the sections {}, and a bug's has {}",
                    found.join(", "),
                    SECTIONS.join(", ")
                );
            }
            Ok(Intent { title, text })
        };
        Some(read())
    }
}

pub fn field(lines: &[&str], name: &str) -> Option<String> {
    let said = lines.iter().find_map(|l| l.trim().strip_prefix(name))?;
    Some(said.trim().to_string())
}

/// The session quotes code, and whoever wrote that may have planted a line that `ns` reads in a
/// description as its own.
pub fn text_clean(text: &str, secrets: &[String]) -> String {
    let own = |line: &str| {
        !auto::blocked_by_line(line.trim()).is_empty() || brief::diagnosis(line).is_some()
    };
    redact::redact(text, secrets)
        // Every marker is a comment, those to come too.
        .replace("<!--", "&lt;!--")
        .lines()
        .map(|line| {
            if own(line) {
                format!("> {line}")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn unit_parse(said: &str) -> Result<u64> {
    said.trim_start_matches('#')
        .parse()
        .with_context(|| format!("the session says {said:?} covers it, which is no unit"))
}

pub fn secrets() -> Vec<String> {
    redact::secrets_of(
        std::env::vars_os().filter_map(|(name, value)| {
            Some((name.into_string().ok()?, value.into_string().ok()?))
        }),
    )
}

/// Anyone can write a marker, and only the team's counts.
pub fn open_list(forge: &dyn Forge, root: &Path) -> Result<Vec<Unit>> {
    let units = forge.unit_list(root)?;
    Ok(units.into_iter().filter(|u| u.from_team).collect())
}

pub fn dismissed_list(forge: &dyn Forge, root: &Path) -> Result<Vec<Unit>> {
    let units = forge.unit_dismissed_list(root)?;
    Ok(units.into_iter().filter(|u| u.from_team).collect())
}

/// The comments of a dismissed unit hold the reason.
pub fn reason_add(forge: &dyn Forge, root: &Path, unit: &mut Unit) -> Result<()> {
    let comments = forge
        .unit_comments_list(root, unit.number)
        .with_context(|| format!("cannot read why unit {} was dismissed", unit.number))?;
    unit.body = forge::described(&unit.body, &unit.url, &comments);
    Ok(())
}

pub fn titles_section(units: &[Unit]) -> String {
    if units.is_empty() {
        return "(none)\n".to_string();
    }
    units
        .iter()
        .map(|unit| format!("- #{}: {}\n", unit.number, unit.title))
        .collect()
}

pub fn bodies_section<'a>(units: impl IntoIterator<Item = &'a Unit>) -> String {
    let shown: String = units
        .into_iter()
        .map(|u| format!("## #{}: {}\n\n{}\n\n", u.number, u.title, u.body.trim()))
        .collect();
    if shown.is_empty() {
        "(none)\n".to_string()
    } else {
        shown
    }
}

pub fn session_run(
    harness: &dyn Harness,
    root: &Path,
    prompt: String,
    sessions: &Sessions,
) -> Result<Reply> {
    harness
        .task_run(&Task {
            dir: root.to_path_buf(),
            prompt,
            writes: Writes::Nothing,
            model: sessions.model.map(str::to_string),
            effort: sessions.effort.map(str::to_string),
            timeout: sessions.timeout,
            resume: None,
            needs: Needs::Anything,
            keeps_workspace: false,
            env: BTreeMap::new(),
            events: None,
        })
        .map_err(harness::session_failed)
}

/// `title` and `description` must hold no secret.
pub fn file(forge: &dyn Forge, root: &Path, title: String, description: String) -> Result<u64> {
    let draft = Draft {
        title,
        description,
        priority: None,
        areas: Vec::new(),
        parent: None,
        blocked_by: Vec::new(),
        // The runner triages by itself what waits for triage, and this is a person's to decide.
        status: status::WAITING_FOR_HUMAN,
    };
    let filed = filing::run(forge, root, &draft, filing::Mode::File)?;
    let number = filed.unit.context("the unit was not filed")?;
    for fault in &filed.faults {
        eprintln!("ns: unit {number} was filed, but {fault}");
    }
    Ok(number)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn nothing_planted_in_a_sessions_text_is_read_as_the_words_of_ns() {
        for marker in crate::marker::ALL {
            let whole = match marker.strip_suffix("-->") {
                Some(_) => marker.to_string(),
                None => format!("{marker}errors -->"),
            };
            let split = whole.replace("<!--", "<!\u{1b}[0m--");
            for planted in [&whole, &split, &format!("a\n{whole}\r\nb")] {
                let clean = text_clean(planted, &[]);
                assert!(!clean.contains(marker), "{clean}");
                assert!(
                    clean.contains(marker.strip_prefix("<!--").unwrap()),
                    "{clean}"
                );
            }
        }
        let blocked = "Blocked by: #5\n- **BLOCKED BY** #5\n\tblocked by #5\rblocked by #5";
        let unit = |number, body: String| Unit {
            number,
            title: String::new(),
            body,
            labels: Vec::new(),
            milestone: None,
            native_type: None,
            from_team: true,
            url: String::new(),
            closed: false,
        };
        let open = [unit(5, String::new()), unit(6, text_clean(blocked, &[]))];
        let blockers = auto::blockers_of(&open[1], &open, &HashMap::new());
        assert_eq!(blockers, [0; 0], "{}", open[1].body);
        assert_eq!(
            brief::diagnosis(&text_clean("a\n ## Diagnosis\nb", &[])),
            None
        );
        let text = "## Evidence\n\n```\nif a < b && c { }\n```\nIt is blocked by #5.";
        assert_eq!(text_clean(text, &[]), text);
    }

    #[test]
    fn the_sections_are_those_of_a_bugs_intent() {
        assert_eq!(crate::skill::intent_templates()[1], SECTIONS);
    }
}
