//! A session's last message may be no summary, such as a remark on a background task that reported
//! late, so a session marks the message that is one.

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::artifact;
use crate::harness::{Harness, Reply};

pub use crate::marker::SUMMARY as MARKER;

const FILE: &str = "build.md";
pub(super) const REVIEWED: &str = "build.reviewed.md";

#[derive(Debug)]
pub struct BuildSummary(String);

impl BuildSummary {
    pub fn find(harness: &dyn Harness, reply: &Reply) -> Option<Self> {
        let said = harness.transcript_said_list(&String::from_utf8_lossy(&reply.transcript));
        // A supervised session may leave no transcript, so the reply is read on its own too.
        marked(&reply.text)
            .or_else(|| said.iter().rev().find_map(|text| marked(text)))
            .map(Self)
    }

    pub fn read(workspace: &Path, unit: &str) -> Result<Self> {
        artifact::read(workspace, unit, FILE).map(Self)
    }

    pub fn write(&self, workspace: &Path, unit: &str) -> Result<PathBuf> {
        artifact::write(workspace, unit, FILE, &self.0)
    }

    /// Keeps the summary a review passed. A later build may leave the code as it is, and no review
    /// reads the summary it writes.
    pub fn reviewed_keep(workspace: &Path, unit: &str, text: &str) -> Result<()> {
        artifact::write(workspace, unit, REVIEWED, text).map(drop)
    }

    pub fn reviewed_restore(workspace: &Path, unit: &str) -> Result<()> {
        match artifact::read(workspace, unit, REVIEWED) {
            Ok(text) => Self(text).write(workspace, unit).map(drop),
            Err(_) => Ok(()),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub enum Missing<'a> {
    Build {
        told: &'a str,
        diff: &'a str,
    },
    /// `told` holds the change already.
    Rewrite {
        told: &'a str,
    },
}

pub fn ask(missing: Missing, said: &str) -> String {
    let (told, change) = match missing {
        Missing::Build { told, diff } => (told, format!("\n\n# The change\n\n{diff}")),
        Missing::Rewrite { told } => (told, String::new()),
    };
    format!(
        "# Write the missing build summary\n\n\
         A session ended with no build summary: no message of it has the line `{MARKER}` on its \
         own. You are that session resumed, or a new one that did none of its work. The work is \
         done, so do not do it again and change no file. Below are what the session was told and \
         what it ended on. Reply with the build summary of the unit's whole change, as the \
         session was told to write it, with that line first. Claim only what the change \
         shows, and never make up output: for evidence you do not have, say under `## Evidence` \
         what was not proven.\n\n\
         # What the session ended on\n\n{said}\n\n\
         # What the session was told\n\n{told}{change}\n"
    )
}

fn marked(text: &str) -> Option<String> {
    let mut lines = text.lines();
    lines.by_ref().find(|line| line.trim() == MARKER)?;
    let summary = lines.collect::<Vec<_>>().join("\n");
    let summary = summary.trim();
    (!summary.is_empty()).then(|| format!("{summary}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::states::review;

    #[test]
    fn a_summary_is_what_follows_the_first_marker_line() {
        let text = "Done.\n<!-- ns:summary -->\n\n- one\n<!-- ns:summary -->\n- two\n";
        assert_eq!(
            marked(text).as_deref(),
            Some("- one\n<!-- ns:summary -->\n- two\n")
        );
    }

    #[test]
    fn a_marker_named_in_a_sentence_or_followed_by_nothing_marks_no_summary() {
        assert_eq!(marked("I put `<!-- ns:summary -->` first.\nmore"), None);
        assert_eq!(marked("<!-- ns:summary -->\n\n"), None);
    }

    #[test]
    fn every_text_that_asks_for_a_summary_names_the_marker() {
        let build = crate::skill::load_for_unit(crate::skill::BUILD).unwrap();
        let ask = ask(Missing::Rewrite { told: "" }, "");
        for text in [build.as_str(), ask.as_str(), review::SUMMARY_RULES] {
            assert!(text.lines().any(|line| line.contains(MARKER)), "{text}");
        }
    }
}
