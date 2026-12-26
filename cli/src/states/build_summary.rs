//! The build summary a session wrote. A session's last message may be no summary, such as a remark
//! on a background task that reported late, so a session marks the message that is one.

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::artifact;
use crate::harness::{Harness, Reply};

pub use crate::marker::SUMMARY as MARKER;

const FILE: &str = "build.md";
/// The summary the last review that passed judged.
pub(super) const REVIEWED: &str = "build.reviewed.md";

/// A unit's build summary. It is one a session marked or the one kept as `build.md`, never a
/// session's last message as such.
#[derive(Debug)]
pub struct BuildSummary(String);

impl BuildSummary {
    /// The last build summary the session of `reply` marked, whatever it said after it. `None`
    /// when it marked none.
    pub fn find(harness: &dyn Harness, reply: &Reply) -> Option<Self> {
        let said = harness.transcript_said_list(&String::from_utf8_lossy(&reply.transcript));
        // A supervised session may leave no transcript, so the reply is read on its own too.
        marked(&reply.text)
            .or_else(|| said.iter().rev().find_map(|text| marked(text)))
            .map(Self)
    }

    /// The summary the unit keeps.
    pub fn read(workspace: &Path, unit: &str) -> Result<Self> {
        artifact::read(workspace, unit, FILE).map(Self)
    }

    /// Keeps the summary as the unit's and returns its path.
    pub fn write(&self, workspace: &Path, unit: &str) -> Result<PathBuf> {
        artifact::write(workspace, unit, FILE, &self.0)
    }

    /// Keeps `text`, which a review that passes judged. A later build may leave the code as it is, and
    /// no review reads the summary it writes.
    pub fn reviewed_keep(workspace: &Path, unit: &str, text: &str) -> Result<()> {
        artifact::write(workspace, unit, REVIEWED, text).map(drop)
    }

    /// Makes the summary that review judged the unit's again. Nothing when none was kept, as by an
    /// `ns` from before it was.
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

/// What the session that is asked for a missing summary was to write it from.
pub enum Missing<'a> {
    /// A build: what it was told, and the change it left.
    Build { told: &'a str, diff: &'a str },
    /// A rewrite of the summary, whose prompt holds the change.
    Rewrite { told: &'a str },
}

/// The prompt that asks for the summary a session did not mark, after the session ended on `said`.
/// It stands on its own: a supervised run offers a resumed turn to a new agent, which knows only
/// what this says.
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
         session was told to write it, with that line first. Claim only what the change shows.\n\n\
         # What the session ended on\n\n{said}\n\n\
         # What the session was told\n\n{told}{change}\n"
    )
}

/// The summary `text` holds: what follows its first marker line. `None` without a marker line, or
/// with nothing after it.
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
