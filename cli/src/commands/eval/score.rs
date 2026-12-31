//! The runs of a case put together, and compared with those of another version.

use serde_json::{json, Value};

use super::case::Case;
use super::points::{Outcome, Point, Role, Seen};
use super::runs::Done;

#[derive(Default)]
pub struct Score {
    /// `None` is a run that went wrong itself.
    pub runs: Vec<Option<Done>>,
}

/// How often a point was seen, over the runs that did not go wrong themselves.
enum Count {
    Held {
        held: usize,
        of: usize,
        unsure: usize,
    },
    /// `None` for a run whose number is unsure.
    Numbers(Vec<Option<u64>>),
}

impl Score {
    fn done(&self) -> impl Iterator<Item = &Done> {
        self.runs.iter().flatten()
    }

    fn outcomes(&self, outcome: Outcome) -> usize {
        self.done().filter(|run| run.outcome == outcome).count()
    }

    pub fn right(&self) -> usize {
        self.outcomes(Outcome::Right)
    }

    fn errors(&self) -> usize {
        self.runs.iter().filter(|run| run.is_none()).count()
    }

    fn count(&self, at: usize, point: &Point) -> Count {
        let seen = || {
            self.done()
                .map(|run| run.seen.get(at).copied().unwrap_or(Seen::Unsure))
        };
        if point.is_number() {
            let number = |seen| match seen {
                Seen::Number(number) => Some(number),
                Seen::Held | Seen::NotHeld | Seen::Unsure => None,
            };
            return Count::Numbers(seen().map(number).collect());
        }
        Count::Held {
            held: seen().filter(|seen| *seen == Seen::Held).count(),
            of: seen().count(),
            unsure: seen().filter(|seen| *seen == Seen::Unsure).count(),
        }
    }

    pub fn report(&self, case: &Case) -> Value {
        let points: Vec<Value> = case
            .points
            .iter()
            .enumerate()
            .map(|(at, point)| {
                let (name, role) = (&point.name, point.role.word());
                match self.count(at, point) {
                    Count::Held { held, of, unsure } => json!({
                        "point": name, "in": role, "held": held, "of": of, "unsure": unsure,
                    }),
                    Count::Numbers(numbers) => {
                        json!({ "point": name, "in": role, "numbers": numbers })
                    }
                }
            })
            .collect();
        let run = |run: &Done| {
            json!({
                "result": run.outcome.word(),
                "text": run.text,
                "read": run.read,
                "check": run.check,
            })
        };
        json!({
            "matches": self.right(),
            "wrong": self.outcomes(Outcome::Wrong),
            "unsure": self.outcomes(Outcome::Unsure),
            "errors": self.errors(),
            "points": points,
            "results": self.runs.iter().map(|done| done.as_ref().map(run)).collect::<Vec<_>>(),
        })
    }

    /// What a person reads of it.
    pub fn told(&self, case: &Case) -> String {
        let mut line = format!(
            "{}: {} of {} right",
            case.name,
            self.right(),
            self.runs.len()
        );
        for (count, word) in [
            (self.outcomes(Outcome::Unsure), "unsure"),
            (self.errors(), "went wrong"),
        ] {
            if count > 0 {
                line += &format!(", {count} {word}");
            }
        }
        line
    }
}

fn count_told(count: &Count) -> String {
    match count {
        Count::Held { held, of, unsure } => {
            let unsure = match unsure {
                0 => String::new(),
                unsure => format!(", unsure {unsure}"),
            };
            format!("{held} of {of}{unsure}")
        }
        Count::Numbers(numbers) => {
            let numbers: Vec<String> = numbers
                .iter()
                .map(|number| number.map_or("unsure".into(), |n| n.to_string()))
                .collect();
            numbers.join(", ")
        }
    }
}

fn role_told(role: Role) -> &'static str {
    match role {
        Role::Holds => "",
        Role::Lacks => " (should not)",
        Role::Counts => " (counted)",
    }
}

/// A line for each point of the case.
pub fn points_told(case: &Case, before: Option<&Score>, now: &Score) -> Vec<String> {
    let line = |(at, point): (usize, &Point)| {
        let told = |score: &Score| count_told(&score.count(at, point));
        let counts = match before {
            Some(before) => format!("{} then, {} now", told(before), told(now)),
            None => told(now),
        };
        let verb = if point.is_number() { "" } else { "held " };
        format!("{}{}: {verb}{counts}", point.name, role_told(point.role))
    };
    case.points.iter().enumerate().map(line).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Better,
    Worse,
    /// The counts are the same, or so close that one version run twice gives them by chance.
    NoneShown,
    /// Not every run was right or wrong.
    Unclear,
}

/// The fewest right runs between two versions that make one better. It is the normal approximation
/// for one time in twenty by chance, at versions that are right half of the time, where chance does
/// most. With few runs it is rough: chance gives up to 12.5% at 2 runs, 7% at 4 and 8% at 8. One
/// run never reaches it.
pub fn apart_min(runs: u32) -> usize {
    let apart = 1.96 * (f64::from(runs) / 2.0).sqrt();
    (0..u32::MAX).take_while(|n| f64::from(*n) < apart).count()
}

impl Change {
    /// By the right runs alone: a point that is counted decides nothing.
    pub fn of(before: &Score, now: &Score, runs: u32) -> Change {
        let whole = |score: &Score| {
            let wrong = score.outcomes(Outcome::Wrong);
            score.right().saturating_add(wrong) == runs as usize
        };
        if !whole(before) || !whole(now) {
            return Change::Unclear;
        }
        Change::between(before.right(), now.right(), runs)
    }

    fn between(before: usize, now: usize, runs: u32) -> Change {
        if now.abs_diff(before) < apart_min(runs) {
            Change::NoneShown
        } else if now > before {
            Change::Better
        } else {
            Change::Worse
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Change::Better => "better",
            Change::Worse => "worse",
            Change::NoneShown => "no difference shown",
            Change::Unclear => "unclear",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_more_runs_the_more_right_ones_have_to_lie_between_two_versions() {
        let apart = [1, 2, 3, 5, 10, 20].map(apart_min);
        assert_eq!(apart, [2, 2, 3, 4, 5, 7]);
        assert_eq!(Change::between(0, 3, 3), Change::Better);
        assert_eq!(Change::between(1, 3, 3), Change::NoneShown);
        assert_eq!(Change::between(8, 3, 10), Change::Worse);
        assert_eq!(Change::between(7, 3, 10), Change::NoneShown);
    }
}
