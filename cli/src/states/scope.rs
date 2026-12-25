//! How much of the unit each verification proved, kept beside its evidence, so the next build knows
//! what the last one judged and `review` knows how many narrowed ones ran since a full one.

use std::path::Path;

use anyhow::Result;

use super::rounds::Rounds;
use crate::artifact;
use crate::vcs::Before;

/// How much of the unit a verification proved.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Scope {
    /// Every requirement, on the commit it judged.
    Full,
    /// Some requirements; the others may be carried forward from an earlier verification.
    Narrowed,
}

impl Scope {
    /// The word the run log and the kept file use.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Scope::Full => "full",
            Scope::Narrowed => "narrowed",
        }
    }
}

/// What `ns` keeps of a verification beside its evidence.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Record {
    /// The commit it judged and the base that commit was on.
    pub judged: Before,
    pub scope: Scope,
}

fn file(round: usize) -> String {
    format!("verify-{round}.json")
}

/// Keeps `record` for the verification kept as `verify-<round>.md`.
pub(crate) fn keep(dir: &Path, id: &str, round: usize, record: &Record) -> Result<()> {
    let text = serde_json::json!({
        "commit": record.judged.head,
        "base": record.judged.base,
        "scope": record.scope.name(),
    });
    artifact::write(dir, id, &file(round), &text.to_string())?;
    Ok(())
}

/// What was kept of the verification `round`; `None` when nothing was, or it cannot be read.
pub(crate) fn read(dir: &Path, id: &str, round: usize) -> Option<Record> {
    let value: serde_json::Value =
        serde_json::from_str(&artifact::read(dir, id, &file(round)).ok()?).ok()?;
    let text = |key: &str| value[key].as_str().map(String::from);
    Some(Record {
        judged: Before {
            base: text("base")?,
            head: text("commit")?,
        },
        scope: match value["scope"].as_str()? {
            "full" => Scope::Full,
            "narrowed" => Scope::Narrowed,
            _ => return None,
        },
    })
}

/// How many commits the unit's verifications judged narrowed since the last full one. One run again
/// on the same commit, as after an inconclusive one, counts once. A verification nothing was kept
/// of, as an older `ns` left, counts as a full one.
pub(crate) fn narrowed_since_full(dir: &Path, id: &str) -> usize {
    let mut commits: Vec<String> = (1..=Rounds::new(dir, id, "verify").so_far())
        .rev()
        .map_while(|round| read(dir, id, round).filter(|r| r.scope == Scope::Narrowed))
        .map(|r| r.judged.head)
        .collect();
    commits.dedup();
    commits.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verified(dir: &Path, rounds: &[(&str, Scope)]) {
        for (commit, scope) in rounds {
            let verifications = Rounds::new(dir, "5", "verify");
            verifications.keep("fine\nVERDICT: PASS\n").unwrap();
            let record = Record {
                judged: Before {
                    base: "b".into(),
                    head: commit.to_string(),
                },
                scope: *scope,
            };
            let round = verifications.so_far();
            keep(dir, "5", round, &record).unwrap();
            assert_eq!(read(dir, "5", round), Some(record));
        }
    }

    #[test]
    fn narrowed_verifications_are_counted_by_commit_back_to_the_last_full_one() {
        use Scope::{Full, Narrowed};
        let cases: [(&[(&str, Scope)], usize); 5] = [
            (&[], 0),
            (&[("a", Full)], 0),
            (&[("a", Full), ("b", Narrowed), ("c", Narrowed)], 2),
            (&[("a", Full), ("b", Narrowed), ("b", Narrowed)], 1),
            (&[("a", Narrowed), ("b", Full), ("c", Narrowed)], 1),
        ];
        for (rounds, count) in cases {
            let tmp = tempfile::tempdir().unwrap();
            verified(tmp.path(), rounds);
            assert_eq!(narrowed_since_full(tmp.path(), "5"), count, "{rounds:?}");
        }
    }

    #[test]
    fn a_verification_nothing_was_kept_of_counts_as_a_full_one() {
        let tmp = tempfile::tempdir().unwrap();
        verified(tmp.path(), &[("a", Scope::Narrowed)]);
        Rounds::new(tmp.path(), "5", "verify")
            .keep("fine\nVERDICT: PASS\n")
            .unwrap();
        assert_eq!(read(tmp.path(), "5", 2), None);
        verified(tmp.path(), &[("c", Scope::Narrowed)]);
        assert_eq!(narrowed_since_full(tmp.path(), "5"), 1);
    }
}
