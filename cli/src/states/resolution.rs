//! The lap after a build that only resolved a rebase conflict. The rebase that conflicted, in
//! `ship` or before a state, keeps where the unit's change was when it was last judged, and the build
//! that resolves it compares the change before and after. When the resolution changed only the
//! files the conflict named, the lap is short: `verify` proves again only what the resolution could
//! affect, and `review` runs one session on the resolution alone. Any other change gets the full
//! lap.

use std::path::Path;

use anyhow::{Context as _, Result};

use super::rounds::Rounds;
use super::verdict::{self, Verdict};
use crate::artifact;
use crate::vcs::{Before, Conflict, Vcs};

/// Where the unit's change was when it was last judged, and the files its rebase conflicted in,
/// kept for the build that resolves them.
const CONFLICT: &str = "conflict.json";

/// The lap the last build decided on, kept for `verify` and `review`.
const LAP: &str = "lap.json";

/// Which lap follows a build that resolved a rebase conflict.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Lap {
    /// The resolution changed only the files the conflict named: `comparison` is the change
    /// before the rebase compared with the change after it, and `passed` the rounds that passed
    /// before it, which the lap carries forward.
    Short {
        why: String,
        comparison: String,
        passed: Passed,
    },
    /// The resolution changed more, or could not be compared: a full verify and review.
    Full { why: String },
}

/// The verification and the review that passed before the rebase, by their round, so a later
/// run of `verify` or `review` on the lap still shows those and not a run since that did not pass.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) struct Passed {
    pub verified: usize,
    pub reviewed: usize,
}

impl Lap {
    /// The line the review keeps first, saying which path it took and why.
    pub(crate) fn path_line(&self) -> String {
        match self {
            Lap::Short { why, .. } => format!(
                "Path: short, one session on the rebase conflict's resolution, for {why}.\n\n"
            ),
            Lap::Full { why } => {
                format!("Path: full, as for new work, after a rebase conflict, for {why}.\n\n")
            }
        }
    }
}

/// Keeps, for the build that resolves them, the files a rebase of `dir` onto a moved base
/// conflicted in and the change to compare the resolution with. `head` is where the branch was
/// before the rebase. Called before the recorded base moves.
///
/// That change is the one the last review passed, not always the one the rebase met: a unit resumed
/// before `review` holds work nothing has judged, and a comparison that began after it would let a
/// short lap carry a pass forward over it. A conflict whose earlier one no build has resolved yet
/// keeps that one's change, for its recorded base is already one the branch is not on, and adds its
/// files.
pub(crate) fn conflict_keep(
    vcs: &dyn Vcs,
    dir: &Path,
    id: &str,
    head: &str,
    conflicts: &[Conflict],
) -> Result<()> {
    let mut files: Vec<String> = conflicts.iter().map(|c| c.file.clone()).collect();
    let before = if let Ok(earlier) = artifact::read(dir, id, CONFLICT) {
        // One that cannot be read stays, and the build's lap is a full one.
        let Ok((before, named)) = conflict_parse(&earlier) else {
            return Ok(());
        };
        files.extend(named);
        files.sort();
        files.dedup();
        before
    } else if let Some(passed) = super::review::passed_seen(dir, id) {
        passed
    } else {
        Before {
            base: vcs.workspace_base_find(dir)?,
            head: head.to_string(),
        }
    };
    let kept = serde_json::json!({
        "base": before.base,
        "head": before.head,
        "files": files,
    });
    artifact::write(dir, id, CONFLICT, &kept.to_string())?;
    Ok(())
}

/// Whether a rebase conflicted and no build has resolved it yet.
pub(crate) fn conflict_pending(dir: &Path, id: &str) -> bool {
    artifact::read(dir, id, CONFLICT).is_ok()
}

/// Decides the lap after a build that finished, now on `base`, and keeps it: none after an
/// ordinary build, and after one that resolved a rebase conflict, short or full. Returns it.
pub(crate) fn lap_decide(vcs: &dyn Vcs, dir: &Path, id: &str, base: &str) -> Result<Option<Lap>> {
    artifact::remove(dir, id, LAP)?;
    let Ok(kept) = artifact::read(dir, id, CONFLICT) else {
        return Ok(None);
    };
    let lap = decide(vcs, dir, id, base, &kept);
    let entry = match &lap {
        Lap::Short {
            why,
            comparison,
            passed,
        } => serde_json::json!({
            "lap": "short", "why": why, "comparison": comparison,
            "verified": passed.verified, "reviewed": passed.reviewed,
        }),
        Lap::Full { why } => serde_json::json!({ "lap": "full", "why": why }),
    };
    artifact::write(dir, id, LAP, &entry.to_string())?;
    artifact::remove(dir, id, CONFLICT)?;
    Ok(Some(lap))
}

fn decide(vcs: &dyn Vcs, dir: &Path, id: &str, base: &str, kept: &str) -> Lap {
    // The round of `kind` that passed last, when the last round passed.
    let passed = |kind| {
        let rounds = Rounds::new(dir, id, kind);
        let n = rounds.so_far();
        (rounds.nth(n).as_deref().and_then(verdict::parse) == Some(Verdict::Pass)).then_some(n)
    };
    let (Some(verified), Some(reviewed)) = (passed("verify"), passed("review")) else {
        return Lap::Full {
            why: "the unit has no verification and review that passed to carry forward".into(),
        };
    };
    let (before, named) = match conflict_parse(kept) {
        Ok(parsed) => parsed,
        Err(e) => {
            return Lap::Full {
                why: format!("ns could not read where the change was before the rebase: {e}"),
            }
        }
    };
    let rework = match vcs.workspace_rework_compare(dir, &before, base) {
        Ok(rework) => rework,
        Err(e) => {
            return Lap::Full {
                why: format!("ns could not compare the change before and after the rebase: {e:#}"),
            }
        }
    };
    let others: Vec<&str> = rework
        .files
        .iter()
        .filter(|file| !named.contains(file))
        .map(String::as_str)
        .collect();
    if others.is_empty() {
        Lap::Short {
            why: format!(
                "the build changed only the files the conflict named: {}",
                named.join(", ")
            ),
            comparison: rework.comparison,
            passed: Passed { verified, reviewed },
        }
    } else {
        Lap::Full {
            why: format!(
                "the build also changed {}, which the conflict did not name",
                others.join(", ")
            ),
        }
    }
}

fn conflict_parse(kept: &str) -> Result<(Before, Vec<String>)> {
    let value: serde_json::Value = serde_json::from_str(kept)?;
    let text = |key: &str| {
        value[key]
            .as_str()
            .map(String::from)
            .with_context(|| format!("no `{key}`"))
    };
    let files = value["files"]
        .as_array()
        .context("no `files`")?
        .iter()
        .filter_map(|f| f.as_str().map(String::from))
        .collect();
    Ok((
        Before {
            base: text("base")?,
            head: text("head")?,
        },
        files,
    ))
}

/// The lap the last build decided on; `None` after an ordinary build, or when it cannot be read,
/// and the lap is then a full one.
pub(crate) fn lap_read(dir: &Path, id: &str) -> Option<Lap> {
    let value: serde_json::Value =
        serde_json::from_str(&artifact::read(dir, id, LAP).ok()?).ok()?;
    let why = value["why"].as_str()?.to_string();
    match value["lap"].as_str()? {
        "short" => Some(Lap::Short {
            why,
            comparison: value["comparison"].as_str()?.to_string(),
            passed: Passed {
                verified: usize::try_from(value["verified"].as_u64()?).ok()?,
                reviewed: usize::try_from(value["reviewed"].as_u64()?).ok()?,
            },
        }),
        _ => Some(Lap::Full { why }),
    }
}

/// What a verification on a short lap is told: the change before the rebase compared with the
/// change after it, and `passed`, the verification that passed before the rebase.
pub(crate) fn verify_section(passed: &str, comparison: &str) -> String {
    format!(
        "\n# A rebase conflict was resolved\n\nThe verification below passed the unit's change. \
         Since then the base branch moved, the unit's commit conflicted with it, and a build \
         resolved the conflict, changing nothing but the files it named. Below is the change \
         before the rebase compared with the change after it, commit by commit. Decide which \
         requirements the resolution could affect, and prove those again. Carry every other \
         requirement forward with the verdict the verification that passed gave it, and say that \
         it was carried forward.\n\n{comparison}\n\n## The verification that passed\n\n\
         {passed}\n"
    )
}

/// What the one review session on a short lap is told: the review that passed, and the rules
/// for judging the resolution alone.
pub(crate) fn review_section(passed: &str) -> String {
    format!(
        "\n# A rebase conflict was resolved\n\nThe review below passed the unit's change. Since \
         then the base branch moved, the unit's commit conflicted with it, and a build resolved \
         the conflict, changing nothing but the files it named. The change above is the change \
         before the rebase compared with the change after it, commit by commit: review only what \
         the resolution changed. Raise a finding only for a defect the resolution introduced, \
         such as a change of the unit's or of the base branch's that it lost or mangled.\n\n\
         ## The review that passed\n\n{passed}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A workspace whose unit kept `conflict` as the conflict record, and a passing verification
    /// and review when `passed`.
    fn kept(conflict: &str, passed: bool) -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        artifact::write(tmp.path(), "5", CONFLICT, conflict).unwrap();
        if passed {
            for kind in ["verify", "review"] {
                Rounds::new(tmp.path(), "5", kind)
                    .keep("fine\nVERDICT: PASS\n")
                    .unwrap();
            }
        }
        tmp
    }

    fn full(why: &str) -> Option<Lap> {
        Some(Lap::Full { why: why.into() })
    }

    #[test]
    fn after_an_ordinary_build_there_is_no_lap_to_decide() {
        let tmp = tempfile::tempdir().unwrap();
        let vcs = crate::vcs::get();
        assert_eq!(
            lap_decide(vcs.as_ref(), tmp.path(), "5", "b").unwrap(),
            None
        );
        assert_eq!(lap_read(tmp.path(), "5"), None);
    }

    #[test]
    fn a_unit_with_nothing_that_passed_to_carry_forward_gets_a_full_lap() {
        let tmp = kept(r#"{"base":"a","head":"b","files":["x"]}"#, false);
        let vcs = crate::vcs::get();
        let lap = lap_decide(vcs.as_ref(), tmp.path(), "5", "c").unwrap();
        let why = "the unit has no verification and review that passed to carry forward";
        assert_eq!(lap, full(why));
        assert_eq!(lap_read(tmp.path(), "5"), full(why));
        assert!(artifact::read(tmp.path(), "5", CONFLICT).is_err());
    }

    #[test]
    fn a_conflict_record_that_cannot_be_read_gets_a_full_lap() {
        let tmp = kept(r#"{"base":"a","files":["x"]}"#, true);
        let vcs = crate::vcs::get();
        let lap = lap_decide(vcs.as_ref(), tmp.path(), "5", "c").unwrap();
        assert_eq!(
            lap,
            full("ns could not read where the change was before the rebase: no `head`")
        );
    }

    #[test]
    fn a_change_that_cannot_be_compared_gets_a_full_lap() {
        let tmp = kept(r#"{"base":"a","head":"b","files":["x"]}"#, true);
        let vcs = crate::vcs::get();
        let lap = lap_decide(vcs.as_ref(), tmp.path(), "5", "c").unwrap();
        let Some(Lap::Full { why }) = lap else {
            panic!("{lap:?}");
        };
        assert!(
            why.starts_with("ns could not compare the change before and after the rebase: "),
            "{why}"
        );
    }

    #[test]
    fn a_short_lap_kept_without_the_rounds_that_passed_reads_as_none() {
        let tmp = tempfile::tempdir().unwrap();
        artifact::write(
            tmp.path(),
            "5",
            LAP,
            r#"{"lap":"short","why":"w","comparison":"c"}"#,
        )
        .unwrap();
        assert_eq!(lap_read(tmp.path(), "5"), None);
        artifact::write(
            tmp.path(),
            "5",
            LAP,
            r#"{"lap":"short","why":"w","comparison":"c","verified":2,"reviewed":1}"#,
        )
        .unwrap();
        assert_eq!(
            lap_read(tmp.path(), "5"),
            Some(Lap::Short {
                why: "w".into(),
                comparison: "c".into(),
                passed: Passed {
                    verified: 2,
                    reviewed: 1
                },
            })
        );
    }

    #[test]
    fn a_later_build_forgets_the_lap_of_the_one_before() {
        let tmp = kept(r#"{"base":"a","head":"b","files":["x"]}"#, false);
        let vcs = crate::vcs::get();
        lap_decide(vcs.as_ref(), tmp.path(), "5", "c").unwrap();
        assert_eq!(
            lap_decide(vcs.as_ref(), tmp.path(), "5", "c").unwrap(),
            None
        );
        assert_eq!(lap_read(tmp.path(), "5"), None);
    }
}
