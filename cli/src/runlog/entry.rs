use serde::de::IgnoredAny;
use serde::Deserialize;

use super::{Decision, TAKEN_OVER};
use crate::loose::{plain, texts, Field};
use crate::record_approval::RecordsSeen;
use crate::state::State;

/// One line of the run log, as far as `ns` reads it back. Another version of `ns` may have written
/// it, so every field may be missing.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Entry {
    #[serde(deserialize_with = "plain")]
    pub unit: Option<String>,
    /// In seconds since the epoch.
    #[serde(deserialize_with = "plain")]
    pub at: Option<i64>,

    // A move, and what the state it leaves came to.
    #[serde(deserialize_with = "plain")]
    pub from: Option<String>,
    pub to: Field<String>,
    #[serde(deserialize_with = "plain")]
    pub to_attempt: Option<u64>,
    #[serde(deserialize_with = "plain")]
    pub attempt: Option<u64>,
    #[serde(deserialize_with = "plain")]
    pub reason: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub error: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub verdict: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub findings: Option<usize>,
    #[serde(deserialize_with = "plain")]
    pub not_confirmed: Option<usize>,
    pub conflicts: Field<IgnoredAny>,

    // What a state did.
    pub state: Field<String>,
    #[serde(deserialize_with = "plain")]
    pub why: Option<String>,
    pub checks_fix: Field<IgnoredAny>,
    pub summary_fix: Field<IgnoredAny>,
    pub round: Field<IgnoredAny>,
    pub rebase: Field<IgnoredAny>,
    #[serde(deserialize_with = "plain")]
    pub departed: Option<bool>,
    pub records: Field<RecordsSeen>,

    // Which commits were judged, and which stand for them.
    #[serde(deserialize_with = "plain")]
    pub commit: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub base: Option<String>,
    pub judged: Field<String>,
    #[serde(deserialize_with = "plain")]
    pub proved: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub carried_from: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub carried_to: Option<String>,
    pub unreviewed: Field<String>,
    #[serde(deserialize_with = "plain")]
    pub pushing: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub pushed: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub put_back: Option<String>,
    pub took_over: Field<u64>,

    // Whether a person must merge.
    pub base_refused: Field<String>,
    #[serde(deserialize_with = "plain")]
    pub base_rechecked: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub passed: Option<bool>,
    pub base_tested: Field<String>,
    pub not_merged: Field<String>,
    #[serde(deserialize_with = "plain")]
    pub guarded: Option<String>,
    #[serde(deserialize_with = "texts")]
    pub holds: Option<Vec<String>>,
    #[serde(deserialize_with = "plain")]
    pub risk: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub risk_label: Option<String>,

    // What a person decided, and what was told to one.
    pub decided: Field<String>,
    pub attention: Field<String>,
    #[serde(deserialize_with = "plain")]
    pub notified: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub approval: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub note: Option<String>,

    // Where a run is, and what it waits for.
    pub waiting: Field<IgnoredAny>,
    pub stopped: Field<String>,
    /// `Other`, a `null`, once the wait is over.
    pub waits_for: Field<u64>,
    pub offer: Field<String>,
    #[serde(deserialize_with = "texts")]
    pub areas: Option<Vec<String>>,

    // The merge, and what comes after it.
    #[serde(deserialize_with = "plain")]
    pub change_request: Option<ChangeRequestNamed>,
    pub merged: Field<u64>,
    #[serde(deserialize_with = "plain")]
    pub merged_at: Option<i64>,
    #[serde(deserialize_with = "plain")]
    pub merged_as: Option<String>,
    pub after_merge: Field<String>,
    #[serde(deserialize_with = "plain")]
    pub result: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub item: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub section: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub follow_up: Option<u64>,

    // The review cases made of defects.
    #[serde(deserialize_with = "plain")]
    pub eval_case: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub case: Option<String>,
    #[serde(deserialize_with = "texts")]
    pub cases: Option<Vec<String>>,
    #[serde(deserialize_with = "plain")]
    pub introduced_in: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum ChangeRequestNamed {
    Number(u64),
    /// Its address, or what the command that merges it calls it.
    Text(String),
}

impl Entry {
    pub fn is_of(&self, unit: &str) -> bool {
        self.unit.as_deref() == Some(unit)
    }

    /// Also a move to a state this `ns` has no more.
    pub fn is_move(&self) -> bool {
        self.to.is_there()
    }

    pub fn is_from(&self, state: State) -> bool {
        self.from.as_deref() == Some(&state.to_string())
    }

    pub fn is_to(&self, state: State) -> bool {
        self.to.text() == Some(&state.to_string())
    }

    pub fn is_in(&self, state: State) -> bool {
        self.state.text() == Some(&state.to_string())
    }

    pub fn left_logged(&self) -> Option<State> {
        self.from.as_deref().and_then(State::logged)
    }

    pub fn to_logged(&self) -> Option<State> {
        self.to.text().and_then(State::logged)
    }

    /// When it was written, in seconds since the epoch.
    pub fn at_unsigned(&self) -> Option<u64> {
        self.at.and_then(|at| u64::try_from(at).ok())
    }

    pub fn is_pass(&self) -> bool {
        self.verdict.as_deref() == Some("PASS")
    }

    pub fn is_judged_review(&self) -> bool {
        self.is_in(State::Review) && self.judged.is_there()
    }

    pub fn is_accepted(&self) -> bool {
        self.decided.text() == Some(Decision::Accept.name())
    }

    pub(super) fn is_taken_over(&self) -> bool {
        self.verdict.as_deref() == Some(TAKEN_OVER)
    }
}
