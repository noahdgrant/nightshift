//! What `ns` finds by itself, through a signal or a scan: a bug's intent, filed for a person to
//! triage. A marker in the unit says what it is about, and one closed as not planned is a dismissal,
//! whose finding is not filed again.

use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};

use crate::filing::{self, Draft};
use crate::forge::{self, Forge, Unit};
use crate::harness::{self, Harness, Needs, Reply, Sessions, Task};
use crate::{auto, brief, redact, status};

/// The sections of a bug's intent, which `ns-sdlc-intent` describes.
pub const SECTIONS: [&str; 6] = [
    "What happens",
    "What should happen",
    "How to reproduce it",
    "Impact",
    "Evidence",
    "Since when",
];

/// What the unit tells the person it waits for.
pub const DECISION: &str = "A person decides what happens to it: `ns unit triage` sends it on, or \
     closes it as not planned when its session answers `wontfix`. To dismiss it yourself, close it \
     as not planned with a comment that says why. Either way the same finding is not filed again.";

/// A bug's intent, as a session wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Intent {
    pub title: String,
    /// Every section of [`SECTIONS`], in its place.
    pub text: String,
}

impl Intent {
    /// The intent as it can be filed, as [`text_clean`] says.
    pub fn clean(self, secrets: &[String]) -> Intent {
        Intent {
            title: redact::redact(&self.title, secrets),
            text: text_clean(&self.text, secrets),
        }
    }

    /// Reads a `TITLE:` line and then `INTENT:`, with the intent below it. `None` when `lines` have
    /// no `INTENT:` line.
    pub fn parse(lines: &[&str]) -> Option<Result<Intent>> {
        let at = lines.iter().position(|l| l.trim() == "INTENT:")?;
        let read = || {
            let title =
                field(&lines[..at], "TITLE:").context("the session's intent has no TITLE: line")?;
            let text = lines[at + 1..].join("\n");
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

/// What the first of `lines` that starts with `name` says after it.
pub fn field(lines: &[&str], name: &str) -> Option<String> {
    let said = lines.iter().find_map(|l| l.trim().strip_prefix(name))?;
    Some(said.trim().to_string())
}

/// `text`, which a session wrote, as it can be filed: without its secrets, and with no line that `ns`
/// reads in a description as its own. The session quotes code, and whoever wrote that may have
/// planted one.
pub fn text_clean(text: &str, secrets: &[String]) -> String {
    let own = |line: &str| {
        !auto::blocked_by_line(line.trim()).is_empty() || brief::diagnosis(line).is_some()
    };
    redact::redact(text, secrets)
        // Every marker is a comment, those to come too.
        .replace("<!--", "&lt;!--")
        .lines()
        .map(|line| match own(line) {
            true => format!("> {line}"),
            false => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The unit a session names after `KNOWN:` or `COVERED:`, such as `#12`.
pub fn unit_parse(said: &str) -> Result<u64> {
    said.trim_start_matches('#')
        .parse()
        .map_err(|_| anyhow!("the session says {said:?} covers it, which is no unit"))
}

/// The secrets in the environment of `ns`, which [`redact::redact`] takes out.
pub fn secrets() -> Vec<String> {
    redact::secrets_of(
        std::env::vars_os().filter_map(|(name, value)| {
            Some((name.into_string().ok()?, value.into_string().ok()?))
        }),
    )
}

/// The open units of the team. Anyone can write a marker, and only the team's counts.
pub fn open_list(forge: &dyn Forge, root: &Path) -> Result<Vec<Unit>> {
    let units = forge.unit_list(root)?;
    Ok(units.into_iter().filter(|u| u.from_team).collect())
}

/// The units of the team that were closed as not planned.
pub fn dismissed_list(forge: &dyn Forge, root: &Path) -> Result<Vec<Unit>> {
    let units = forge.unit_dismissed_list(root)?;
    Ok(units.into_iter().filter(|u| u.from_team).collect())
}

/// Adds its comments to the body of `unit`, which was dismissed: they hold the reason.
pub fn reason_add(forge: &dyn Forge, root: &Path, unit: &mut Unit) -> Result<()> {
    let comments = forge
        .unit_comments_list(root, unit.number)
        .with_context(|| format!("cannot read why unit {} was dismissed", unit.number))?;
    unit.body = forge::described(&unit.body, &unit.url, &comments);
    Ok(())
}

/// The part of a prompt that names each of `units`, or says that there are none.
pub fn titles_section(units: &[Unit]) -> String {
    if units.is_empty() {
        return "(none)\n".to_string();
    }
    units
        .iter()
        .map(|unit| format!("- #{}: {}\n", unit.number, unit.title))
        .collect()
}

/// The part of a prompt that shows each of `units` whole, or says that there are none.
pub fn bodies_section<'a>(units: impl IntoIterator<Item = &'a Unit>) -> String {
    let shown: String = units
        .into_iter()
        .map(|u| format!("## #{}: {}\n\n{}\n\n", u.number, u.title, u.body.trim()))
        .collect();
    match shown.is_empty() {
        true => "(none)\n".to_string(),
        false => shown,
    }
}

/// Runs one session that only reads.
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
            write: false,
            model: sessions.model.map(str::to_string),
            effort: sessions.effort.map(str::to_string),
            timeout: sessions.timeout,
            resume: None,
            needs: Needs::Anything,
            keeps_workspace: false,
            env: Default::default(),
            events: None,
        })
        .map_err(harness::session_failed)
}

/// Files a unit for a person to triage and returns its number. `title` and `description` must hold
/// no secret.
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
                assert!(clean.contains(&marker["<!--".len()..]), "{clean}");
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
        let blockers = auto::blockers_of(&open[1], &open, &Default::default());
        assert_eq!(blockers, [0; 0], "{}", open[1].body);
        assert_eq!(
            brief::diagnosis(&text_clean("a\n ## Diagnosis\nb", &[])),
            None
        );
        // The rest stays as it was.
        let text = "## Evidence\n\n```\nif a < b && c { }\n```\nIt is blocked by #5.";
        assert_eq!(text_clean(text, &[]), text);
    }

    #[test]
    fn the_sections_are_those_of_a_bugs_intent() {
        assert_eq!(crate::skill::intent_templates()[1], SECTIONS);
    }
}
