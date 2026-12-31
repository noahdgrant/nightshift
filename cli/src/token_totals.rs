use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{json, Value};

use crate::harness::{Harness, Reply, TimedOut, Tokens};
use crate::state::State;
use crate::transcripts::Session;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Sum {
    pub tokens: Tokens,
    pub known: usize,
    pub unknown: usize,
}

#[derive(Serialize)]
struct SumLine {
    known: usize,
    unknown: usize,
    #[serde(flatten)]
    tokens: Option<Tokens>,
}

#[derive(Serialize)]
struct TotalsLine<'a> {
    #[serde(flatten)]
    all: Value,
    by_state: BTreeMap<&'a str, Value>,
}

impl Sum {
    fn add(&mut self, tokens: Option<Tokens>) {
        match tokens {
            Some(t) => {
                self.tokens.add(t);
                self.known = self.known.saturating_add(1);
            }
            None => self.unknown = self.unknown.saturating_add(1),
        }
    }

    pub fn result_add(&mut self, harness: &dyn Harness, result: &anyhow::Result<Reply>) {
        let (earlier, last) = match result {
            Ok(reply) => (&reply.earlier[..], &reply.transcript[..]),
            Err(e) => match e.downcast_ref::<TimedOut>() {
                Some(timed_out) => (&timed_out.earlier[..], &timed_out.transcript[..]),
                // The session may have used some, and kept nothing that says so.
                None => (&[][..], &[][..]),
            },
        };
        for raw in earlier.iter().map(Vec::as_slice).chain([last]) {
            self.add(
                harness
                    .transcript_usage(&String::from_utf8_lossy(raw))
                    .tokens,
            );
        }
    }

    pub fn sessions(&self) -> usize {
        self.known.saturating_add(self.unknown)
    }

    pub fn merge(&mut self, other: &Sum) {
        self.tokens.add(other.tokens);
        self.unknown = self.unknown.saturating_add(other.unknown);
        self.known = self.known.saturating_add(other.known);
    }

    pub fn json(&self) -> Value {
        json!(SumLine {
            known: self.known,
            unknown: self.unknown,
            tokens: (self.known > 0).then_some(self.tokens),
        })
    }

    pub fn text(&self) -> String {
        let mut text = if self.known == 0 {
            "no tokens known".to_string()
        } else {
            format!(
                "input {}, output {}, cache_read {}, cache_write {}",
                self.tokens.input,
                self.tokens.output,
                self.tokens.cache_read,
                self.tokens.cache_write
            )
        };
        if self.unknown > 0 {
            text.push_str(&format!(", {} unreadable and left out", self.unknown));
        }
        text
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub all: Sum,
    pub by_state: BTreeMap<String, Sum>,
}

impl Totals {
    pub fn json(&self) -> Value {
        let by_state = self.by_state.iter();
        json!(TotalsLine {
            all: self.all.json(),
            by_state: by_state
                .map(|(state, sum)| (state.as_str(), sum.json()))
                .collect(),
        })
    }
}

pub fn total(sessions: &[(State, Option<Tokens>)]) -> Totals {
    let mut totals = Totals::default();
    for (state, tokens) in sessions {
        totals.all.add(*tokens);
        totals
            .by_state
            .entry(state.to_string())
            .or_default()
            .add(*tokens);
    }
    totals
}

pub fn read(harness: &dyn Harness, sessions: &[Session]) -> Totals {
    let used: Vec<_> = sessions
        .iter()
        .map(|s| {
            let tokens = std::fs::read(&s.path).ok().and_then(|raw| {
                harness
                    .transcript_usage(&String::from_utf8_lossy(&raw))
                    .tokens
            });
            (s.state, tokens)
        })
        .collect();
    total(&used)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(input: u64, output: u64, cache_read: u64, cache_write: u64) -> Tokens {
        Tokens {
            input,
            output,
            cache_read,
            cache_write,
        }
    }

    #[test]
    fn kinds_are_totaled_apart_and_by_state() {
        let totals = total(&[
            (State::Build, Some(t(1, 2, 3, 4))),
            (State::Build, Some(t(10, 20, 30, 40))),
            (State::Review, Some(t(100, 200, 300, 400))),
        ]);
        assert_eq!(
            totals.json(),
            json!({
                "known": 3, "unknown": 0,
                "input": 111, "output": 222, "cache_read": 333, "cache_write": 444,
                "by_state": {
                    "build": {"known": 2, "unknown": 0, "input": 11, "output": 22, "cache_read": 33, "cache_write": 44},
                    "review": {"known": 1, "unknown": 0, "input": 100, "output": 200, "cache_read": 300, "cache_write": 400},
                }
            })
        );
    }

    #[test]
    fn an_unreadable_session_is_counted_unknown_and_left_out() {
        let totals = total(&[(State::Build, Some(t(1, 2, 3, 4))), (State::Build, None)]);
        assert_eq!(
            totals.json(),
            json!({
                "known": 1, "unknown": 1,
                "input": 1, "output": 2, "cache_read": 3, "cache_write": 4,
                "by_state": {
                    "build": {"known": 1, "unknown": 1, "input": 1, "output": 2, "cache_read": 3, "cache_write": 4},
                }
            })
        );
    }

    #[test]
    fn only_unreadable_sessions_give_no_totals_and_not_zeros() {
        let totals = total(&[(State::Review, None)]);
        assert_eq!(
            totals.json(),
            json!({
                "known": 0, "unknown": 1,
                "by_state": {"review": {"known": 0, "unknown": 1}}
            })
        );
        assert_eq!(
            total(&[]).json(),
            json!({"known": 0, "unknown": 0, "by_state": {}})
        );
    }

    #[test]
    fn a_wrong_count_leaves_a_total_at_the_highest_number() {
        let mut a = total(&[(State::Build, Some(t(u64::MAX, 2, 3, 4)))]).all;
        a.merge(&total(&[(State::Build, Some(t(1, 20, 30, 40)))]).all);
        assert_eq!(a.tokens, t(u64::MAX, 22, 33, 44));
    }

    #[test]
    fn merging_adds_totals_and_counts() {
        let mut a = total(&[(State::Build, Some(t(1, 2, 3, 4)))]).all;
        a.merge(
            &total(&[
                (State::Build, Some(t(10, 20, 30, 40))),
                (State::Build, None),
            ])
            .all,
        );
        assert_eq!(
            a.json(),
            json!({"known": 2, "unknown": 1, "input": 11, "output": 22, "cache_read": 33, "cache_write": 44})
        );
        let mut none = Sum::default();
        none.merge(&Sum::default());
        assert_eq!(none, Sum::default());
    }

    #[test]
    fn text_names_each_kind_and_the_unknown() {
        let sum = total(&[(State::Build, Some(t(1, 2, 3, 4))), (State::Build, None)]).all;
        assert_eq!(
            sum.text(),
            "input 1, output 2, cache_read 3, cache_write 4, 1 unreadable and left out"
        );
        assert_eq!(Sum::default().text(), "no tokens known");
    }

    #[test]
    fn every_session_of_a_result_is_counted_also_when_it_ran_out_of_time() {
        let raw = |output: u64| {
            format!(r#"{{"type":"assistant","message":{{"id":"a","model":"m","content":[],"usage":{{"input_tokens":1,"output_tokens":{output}}}}}}}"#).into_bytes()
        };
        let timed_out = crate::harness::session_failed(anyhow::Error::new(TimedOut {
            seconds: 3,
            transcript: raw(20),
            earlier: vec![raw(5)],
        }));
        let mut sum = Sum::default();
        sum.result_add(crate::harness::get().as_ref(), &Err(timed_out));
        assert_eq!((sum.sessions(), sum.tokens), (2, t(2, 25, 0, 0)));
        let refused = anyhow::anyhow!("refused");
        sum.result_add(crate::harness::get().as_ref(), &Err(refused));
        assert_eq!((sum.known, sum.unknown), (2, 1));
    }
}
