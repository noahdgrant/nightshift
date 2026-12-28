//! The lap: how much of a change that was already judged the review judges again.
//!
//! After a build that resolved a rebase conflict: the rebase that conflicted, in `ship` or before a
//! state, keeps where the unit's change was when it was last judged, and the build that resolves it
//! compares the change before and after. When the resolution changed only the files the conflict
//! named, the lap is short: one session proves again only what the resolution could affect and reviews
//! the resolution alone. Any other change gets the full lap.
//!
//! After a build that fixed what a review found: when the fix stayed in the files the unit had
//! already changed, only what it could affect is proven again; otherwise everything is. The change is
//! read as after any rework.
//!
//! The lap keeps what it was decided from and not what it found: a clean rebase or a person's edit
//! can change the commit before the review starts, so it reads the change again then.

use std::path::Path;

use anyhow::{Context as _, Result};

use super::proof::KIND;
use super::rounds::Rounds;
use super::scope;
use super::verdict::{self, Verdict};
use crate::artifact;
use crate::vcs::{Before, Conflict, Vcs};

/// Where the unit's change was when it was last judged, and the files its rebase conflicted in,
/// kept for the build that resolves them.
const CONFLICT: &str = "conflict.json";

/// The lap the last build decided on, kept for the review.
const LAP: &str = "lap.json";

/// Which lap a unit is on.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Lap {
    /// After a rebase conflict: the resolution changed only the files the conflict named.
    /// `comparison` is the change before the rebase compared with the change now, `brought` the
    /// files the base branch brought changes to since, `conflict` the record it was compared by, and
    /// `passed` the rounds that passed before the rebase, which the lap carries forward.
    Short {
        why: String,
        comparison: String,
        brought: Vec<String>,
        conflict: String,
        passed: Passed,
    },
    /// After a rebase conflict: the resolution changed more, or could not be compared: everything
    /// is proven and reviewed again.
    Full { why: String },
    /// After a failed review: the fix changed only files the unit had already changed. `change` is
    /// what it changed since the proof `proven` that passed, by its round, which the next one carries
    /// forward.
    Fix {
        why: String,
        change: FixChange,
        proven: usize,
    },
    /// After a failed review: the fix went outside those files, or could not be compared: every
    /// requirement is proven again.
    FixFull { why: String },
}

/// What a fix changed since a proof passed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FixChange {
    /// The diff since the commit that proof judged.
    Diff(String),
    /// The base branch moved in between, and a diff would hold what it brought.
    BaseMoved {
        /// The unit's change as it was judged compared with the change now.
        comparison: String,
        /// The files the base branch brought changes to, which the comparison leaves out.
        brought: Vec<String>,
    },
}

/// The proof and the review that passed before the rebase, by their round, so a later review on the lap
/// still shows those and not one since that did not pass.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) struct Passed {
    pub proven: usize,
    pub reviewed: usize,
}

impl Lap {
    /// The line the review after a rebase conflict keeps first, saying which path it took and why.
    /// Empty after anything else, when the review takes its usual path.
    pub(crate) fn path_line(&self) -> String {
        match self {
            Lap::Short { why, .. } => format!(
                "Path: short, one session on the rebase conflict's resolution, for {why}.\n\n"
            ),
            Lap::Full { why } => {
                format!("Path: full, as for new work, after a rebase conflict, for {why}.\n\n")
            }
            Lap::Fix { .. } | Lap::FixFull { .. } => String::new(),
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

/// Decides the lap after a build that finished, now on the commit `base` finds, and keeps it: one of a
/// conflict after a build that resolved one, one of a fix after a failed review, and none otherwise.
/// It is a full one when `base` finds none, as with no network: the build is done, and the review asks
/// again. Returns it.
pub(crate) fn lap_decide(
    vcs: &dyn Vcs,
    dir: &Path,
    id: &str,
    base: impl FnOnce() -> Result<String>,
) -> Result<Option<Lap>> {
    artifact::remove(dir, id, LAP)?;
    let lap = match artifact::read(dir, id, CONFLICT) {
        Ok(kept) => Some(match base() {
            Ok(base) => decide(vcs, dir, id, &base, &kept),
            Err(e) => Lap::Full {
                why: no_base_why(&e),
            },
        }),
        Err(_) => fix_decide(vcs, dir, id, base)?,
    };
    if let Some(lap) = &lap {
        lap_keep(dir, id, lap)?;
        artifact::remove(dir, id, CONFLICT)?;
    }
    Ok(lap)
}

fn lap_keep(dir: &Path, id: &str, lap: &Lap) -> Result<()> {
    let entry = match lap {
        Lap::Short {
            conflict, passed, ..
        } => serde_json::json!({
            "lap": "short", "conflict": conflict,
            "proven": passed.proven, "reviewed": passed.reviewed,
        }),
        Lap::Full { why } => serde_json::json!({ "lap": "full", "why": why }),
        Lap::Fix { proven, .. } => serde_json::json!({ "lap": "fix", "proven": proven }),
        Lap::FixFull { why } => serde_json::json!({ "lap": "fix_full", "why": why }),
    };
    artifact::write(dir, id, LAP, &entry.to_string())?;
    Ok(())
}

/// The last round of `kind`, when it passed.
fn round_passed(dir: &Path, id: &str, kind: &str) -> Option<usize> {
    let rounds = Rounds::new(dir, id, kind);
    let n = rounds.so_far();
    (rounds.nth(n).as_deref().and_then(verdict::parse) == Some(Verdict::Pass)).then_some(n)
}

fn no_base_why(e: &anyhow::Error) -> String {
    format!("ns could not find the base of the change after the build: {e:#}")
}

/// The lap after a build that fixed what the last review found in a change whose last proof
/// passed; `None` after any other build.
fn fix_decide(
    vcs: &dyn Vcs,
    dir: &Path,
    id: &str,
    base: impl FnOnce() -> Result<String>,
) -> Result<Option<Lap>> {
    if Rounds::new(dir, id, "review").so_far() == 0 || round_passed(dir, id, "review").is_some() {
        return Ok(None);
    }
    let Some(proven) = round_passed(dir, id, KIND) else {
        return Ok(None);
    };
    Ok(Some(match base() {
        Ok(base) => fix_compare(vcs, dir, id, &base, proven),
        Err(e) => Lap::FixFull {
            why: no_base_why(&e),
        },
    }))
}

/// The lap after a review fix, from what the branch, now on `base`, changed since the proof
/// `proven` passed.
fn fix_compare(vcs: &dyn Vcs, dir: &Path, id: &str, base: &str, proven: usize) -> Lap {
    let full = |why: String| Lap::FixFull { why };
    let Some(record) = scope::read(dir, id, proven) else {
        return full("ns did not keep which commit the last proof judged".into());
    };
    let before = record.judged;
    let compared = vcs
        .workspace_rework_compare(dir, &before, base)
        .and_then(|rework| {
            let change = if before.base == base {
                FixChange::Diff(vcs.change_diff(dir, &before.head, "HEAD")?)
            } else {
                FixChange::BaseMoved {
                    comparison: rework.comparison,
                    brought: rework.brought,
                }
            };
            Ok((change, rework.outside))
        });
    let (change, outside) = match compared {
        Ok(compared) => compared,
        Err(e) => {
            return full(format!(
                "ns could not compare the change with the one the last proof judged: {e:#}"
            ))
        }
    };
    if !outside.is_empty() {
        return full(format!(
            "since the last proof passed, the unit also changed {}, which it had not changed \
             before",
            outside.join(", ")
        ));
    }
    Lap::Fix {
        why: "since the last proof passed, the unit changed only files it had already changed"
            .into(),
        change,
        proven,
    }
}

fn decide(vcs: &dyn Vcs, dir: &Path, id: &str, base: &str, kept: &str) -> Lap {
    let (Some(proven), Some(reviewed)) =
        (round_passed(dir, id, KIND), round_passed(dir, id, "review"))
    else {
        return Lap::Full {
            why: "the unit has no proof and review that passed to carry forward".into(),
        };
    };
    conflict_compare(vcs, dir, base, kept, Passed { proven, reviewed })
}

/// The lap after a conflict, from what the branch, now on `base`, changed since the `conflict` was
/// recorded.
fn conflict_compare(vcs: &dyn Vcs, dir: &Path, base: &str, conflict: &str, passed: Passed) -> Lap {
    let (before, named) = match conflict_parse(conflict) {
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
            brought: rework.brought,
            conflict: conflict.to_string(),
            passed,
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

/// The lap the unit is on, for the branch as it is now, on `base`: a narrowed one may have become
/// full since the build. `None` after an ordinary build, or when it cannot be read, and the review
/// then does as after any rework.
pub(crate) fn lap_read(vcs: &dyn Vcs, dir: &Path, id: &str, base: &str) -> Option<Lap> {
    let value: serde_json::Value =
        serde_json::from_str(&artifact::read(dir, id, LAP).ok()?).ok()?;
    let round = |key: &str| usize::try_from(value[key].as_u64()?).ok();
    let why = value["why"].as_str().unwrap_or_default().to_string();
    match value["lap"].as_str()? {
        "short" => {
            let (proven, reviewed) = (round("proven")?, round("reviewed")?);
            // An older `ns` kept only what it had found.
            let Some(conflict) = value["conflict"].as_str() else {
                return Some(Lap::Full {
                    why: "ns did not keep where the change was before the rebase".into(),
                });
            };
            let passed = Passed { proven, reviewed };
            Some(conflict_compare(vcs, dir, base, conflict, passed))
        }
        "fix" => Some(fix_compare(vcs, dir, id, base, round("proven")?)),
        "fix_full" => Some(Lap::FixFull { why }),
        _ => Some(Lap::Full { why }),
    }
}

/// The heading of the section a review is given on a short lap.
pub(crate) const RESOLVED_HEADING: &str = "# A rebase conflict was resolved";

/// The heading of the section on what to prove again on a short lap.
pub(crate) const RESOLVED_PROOF_HEADING: &str = "# What the conflict's resolution could break";

/// The heading of the section a narrowed proof after a review fix is given.
pub(crate) const FIXED_HEADING: &str = "# A review's findings were fixed";

/// The heading of the section a full proof of a change proven before is given.
pub(crate) const WHOLE_HEADING: &str = "# Prove every requirement again";

/// What a narrowed proof is told to do with the requirements of `passed`, the proof it carries forward
/// from, when `changed` is what happened to the unit since.
fn carry_section(changed: &str, passed: &str) -> String {
    format!(
        "Decide which requirements {changed} could affect, also one that nobody mentioned, and \
         prove those again. To tell, follow what each requirement's proof runs, builds or reads \
         to the lines that changed. When it reaches one that could change what the proof shows, \
         or you doubt whether it does, prove the requirement again. That the proof reads a file \
         with a change elsewhere in it is no reason by itself. Prove again every requirement that \
         did not pass in the last evidence that judged it.\n\n\
         Carry every other requirement forward, with why {changed} cannot affect it. When you \
         cannot tell what {changed} could affect at all, prove every requirement again, carry \
         none forward, and write the line `{all}` alone in the evidence.\n\n\
         ## The evidence that passed\n\n{passed}\n",
        all = verdict::PROVED_ALL_FORMAT
    )
}

/// Names the files the base branch brought changes to, which a comparison of the unit's change
/// leaves out. Empty when it brought none, as after a revert.
fn brought_note(brought: &[String]) -> String {
    if brought.is_empty() {
        return String::new();
    }
    let files: String = brought.iter().map(|f| format!("\n- `{f}`")).collect();
    format!(
        " It leaves out what the base branch brought meanwhile, which changed these files:\n{files}"
    )
}

/// What a proof after a review fix is told: what the fix changed, and `passed`, the proof that passed
/// before it. A diff the session has as `since`, the change since the last review, is not shown again.
pub(crate) fn fix_section(passed: &str, change: &FixChange, since: Option<&str>) -> String {
    let (changed, shown) = match change {
        FixChange::Diff(text) if text.trim().is_empty() => (
            "the fix",
            "No file has changed since the commit that evidence is for.".to_string(),
        ),
        FixChange::Diff(text) if since == Some(text) => (
            "the fix",
            "What has changed since the commit that evidence is for is the diff above, since the \
             last review."
                .to_string(),
        ),
        FixChange::Diff(text) => (
            "the fix",
            format!("Below is the diff since the commit that evidence is for.\n\n{text}"),
        ),
        FixChange::BaseMoved {
            comparison,
            brought,
        } => (
            if brought.is_empty() {
                "the fix"
            } else {
                "the fix or the base branch"
            },
            format!(
                "The base branch has moved too, so below is the unit's change as that evidence \
                 judged it compared with its change now, commit by commit.{}\n\n{comparison}",
                brought_note(brought)
            ),
        ),
    };
    format!(
        "\n{FIXED_HEADING}\n\nThe evidence at the end of this section passed every requirement. \
         The review found something else wrong with the change, and it was fixed. {shown}\n\n{}",
        carry_section(changed, passed)
    )
}

/// What a full proof of a change that was proven before is told, for the reason `why`.
pub(crate) fn whole_section(why: &str) -> String {
    format!(
        "\n{WHOLE_HEADING}\n\nThis time, everything: {why}. Prove every requirement on the commit \
         you judge and carry no earlier PASS forward, whatever earlier evidence shows.\n"
    )
}

/// What the proof on a short lap is told after [`review_section`], which says what happened: the files
/// the base `brought`, and `passed`, the proof that passed before the rebase.
pub(crate) fn resolved_section(passed: &str, brought: &[String]) -> String {
    let brought = match brought_note(brought) {
        note if note.is_empty() => note,
        note => format!("The comparison above is of the unit's change alone.{note}\n\n"),
    };
    format!(
        "\n{RESOLVED_PROOF_HEADING}\n\nThe evidence at the end of this section passed every \
         requirement before the rebase. {brought}{}",
        carry_section("the resolution or the base branch", passed)
    )
}

/// What the one review session on a short lap is told: the review that passed, and the rules
/// for judging the resolution alone.
pub(crate) fn review_section(passed: &str) -> String {
    format!(
        "\n{RESOLVED_HEADING}\n\nThe review below passed the unit's change. Since \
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

    /// A workspace whose unit kept `conflict` as the conflict record, and a passing proof and
    /// review when `passed`.
    fn kept(conflict: &str, passed: bool) -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        artifact::write(tmp.path(), "5", CONFLICT, conflict).unwrap();
        if passed {
            for kind in [KIND, "review"] {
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
            lap_decide(vcs.as_ref(), tmp.path(), "5", || Ok("b".into())).unwrap(),
            None
        );
        assert_eq!(lap_read(vcs.as_ref(), tmp.path(), "5", "c"), None);
    }

    #[test]
    fn a_unit_with_nothing_that_passed_to_carry_forward_gets_a_full_lap() {
        let tmp = kept(r#"{"base":"a","head":"b","files":["x"]}"#, false);
        let vcs = crate::vcs::get();
        let lap = lap_decide(vcs.as_ref(), tmp.path(), "5", || Ok("c".into())).unwrap();
        let why = "the unit has no proof and review that passed to carry forward";
        assert_eq!(lap, full(why));
        assert_eq!(lap_read(vcs.as_ref(), tmp.path(), "5", "c"), full(why));
        assert!(artifact::read(tmp.path(), "5", CONFLICT).is_err());
    }

    #[test]
    fn a_conflict_record_that_cannot_be_read_gets_a_full_lap() {
        let tmp = kept(r#"{"base":"a","files":["x"]}"#, true);
        let vcs = crate::vcs::get();
        let lap = lap_decide(vcs.as_ref(), tmp.path(), "5", || Ok("c".into())).unwrap();
        assert_eq!(
            lap,
            full("ns could not read where the change was before the rebase: no `head`")
        );
    }

    #[test]
    fn a_base_that_cannot_be_found_gets_a_full_lap_and_not_another_build() {
        let vcs = crate::vcs::get();
        let why = "ns could not find the base of the change after the build: no network";
        let decided =
            |dir: &Path| lap_decide(vcs.as_ref(), dir, "5", || anyhow::bail!("no network"));
        let tmp = kept(r#"{"base":"a","head":"b","files":["x"]}"#, true);
        assert_eq!(decided(tmp.path()).unwrap(), full(why));
        assert_eq!(lap_read(vcs.as_ref(), tmp.path(), "5", "c"), full(why));

        let tmp = tempfile::tempdir().unwrap();
        for (kind, said) in [(KIND, "VERDICT: PASS\n"), ("review", "VERDICT: FAIL\n")] {
            Rounds::new(tmp.path(), "5", kind).keep(said).unwrap();
        }
        let fix = Some(Lap::FixFull { why: why.into() });
        assert_eq!(decided(tmp.path()).unwrap(), fix);
        assert_eq!(lap_read(vcs.as_ref(), tmp.path(), "5", "c"), fix);
    }

    #[test]
    fn a_change_that_cannot_be_compared_gets_a_full_lap() {
        let tmp = kept(r#"{"base":"a","head":"b","files":["x"]}"#, true);
        let vcs = crate::vcs::get();
        let lap = lap_decide(vcs.as_ref(), tmp.path(), "5", || Ok("c".into())).unwrap();
        let Some(Lap::Full { why }) = lap else {
            panic!("{lap:?}");
        };
        assert!(
            why.starts_with("ns could not compare the change before and after the rebase: "),
            "{why}"
        );
    }

    #[test]
    fn a_short_lap_that_does_not_say_what_it_was_decided_from_is_not_short() {
        let tmp = tempfile::tempdir().unwrap();
        let vcs = crate::vcs::get();
        let read = |lap: &str| {
            artifact::write(tmp.path(), "5", LAP, lap).unwrap();
            lap_read(vcs.as_ref(), tmp.path(), "5", "c")
        };
        assert_eq!(read(r#"{"lap":"short","why":"w","comparison":"c"}"#), None);
        assert_eq!(
            read(r#"{"lap":"short","why":"w","comparison":"c","proven":2,"reviewed":1}"#),
            full("ns did not keep where the change was before the rebase")
        );
    }

    #[test]
    fn a_section_names_the_files_the_base_brought_and_has_no_list_when_it_brought_none() {
        let list = "which changed these files:";
        let moved = |brought: &[String]| {
            let change = FixChange::BaseMoved {
                comparison: "compared".into(),
                brought: brought.to_vec(),
            };
            [
                fix_section("fine", &change, None),
                resolved_section("fine", brought),
            ]
        };
        for section in moved(&["a.txt".into(), "b.txt".into()]) {
            let named = format!("{list}\n\n- `a.txt`\n- `b.txt`\n\n");
            assert!(section.contains(&named), "{section}");
        }
        for section in moved(&[]) {
            assert!(!section.contains(list), "{section}");
        }
    }

    #[test]
    fn a_diff_the_session_has_as_the_change_since_the_last_review_is_not_shown_twice() {
        let change = FixChange::Diff("+new line".into());
        assert!(fix_section("fine", &change, None).contains("evidence is for.\n\n+new line\n"));
        let shown = fix_section("fine", &change, Some("+new line"));
        assert!(!shown.contains("+new line"), "{shown}");
        assert!(
            shown.contains("is the diff above, since the last review."),
            "{shown}"
        );
    }

    #[test]
    fn a_later_build_forgets_the_lap_of_the_one_before() {
        let tmp = kept(r#"{"base":"a","head":"b","files":["x"]}"#, false);
        let vcs = crate::vcs::get();
        lap_decide(vcs.as_ref(), tmp.path(), "5", || Ok("c".into())).unwrap();
        assert_eq!(
            lap_decide(vcs.as_ref(), tmp.path(), "5", || Ok("c".into())).unwrap(),
            None
        );
        assert_eq!(lap_read(vcs.as_ref(), tmp.path(), "5", "c"), None);
    }
}
