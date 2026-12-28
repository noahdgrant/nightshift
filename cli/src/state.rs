//! The states a unit moves through. `next` and `on_fail` are the whole transition table, and an
//! [`Outcome`] says which way a state's run points.

use std::fmt;

/// How one run of a state ended.
pub enum Outcome {
    /// The state did its work.
    Pass,
    /// `ship` did its work but the change has not merged, so a person merges it: the unit skips
    /// `retrospective` and goes to `clean_up`.
    Unmerged,
    /// `build` left the code as the last review that passed saw it, as after `ship` sent the unit back
    /// for a reason that was not the code. The unit goes straight to `ship`: the review it skips would
    /// judge code it already passed.
    Unchanged,
    /// The state ran and found the work before it wrong. The unit goes to `State::on_fail`.
    Fail,
    /// `review` ran the change and a requirement failed. The unit goes back to `build`, and unlike a
    /// review that found something else wrong, this spends an attempt.
    Unmet,
    /// The state ran and could not prove the work either way. The unit runs the same state once
    /// more, shown what was left unproven.
    Inconclusive,
    /// The state ran again and still could not prove the work. The unit is stuck.
    Unprovable,
    /// `ship` found the change request's checks failed by CI itself, not by the code: cancelled,
    /// timed out or never started, also when run again. The unit runs `ship` again.
    ChecksInfra,
    /// `ship`, or the resume of the unit in `build` or `review`, could not rebase the
    /// unit onto a base branch that another merge moved: the unit's commit conflicts with it. The unit goes back to `build` to resolve it, and that
    /// costs no attempt, for the unit's own work was not found wrong.
    Conflict,
    /// `review` failed in its last round, as `[review] max_rounds` counts them. The unit is stuck
    /// until a person decides what to do with the findings still open.
    MaxRounds,
    /// The state could not go on because the base branch kept moving. The unit is stuck.
    BaseMoved,
    /// `ship` found the unit's branch at a commit that the last proof and review did not both
    /// pass, and published nothing of it. The unit goes back to `review`, which judges what is there.
    Unreviewed,
    /// As `Unreviewed`, for a unit that `review` cannot judge, for it has no build summary:
    /// one taken over from a person. The unit is stuck, and the reason says what to do.
    Unjudgeable,
    /// The state could not resume the session it needed to. The unit is stuck for a human.
    Unresumable,
    /// The state itself went wrong. The unit runs the same state again.
    Redo,
    /// The harness has no usage left and `ns` cannot wait for it. The run stops with the unit as
    /// it was, and the state is not counted as an attempt.
    Halt,
    /// A person asked the run to stop with `ns unit stop`. The run stops with the unit in the
    /// state it was in, and the state is not counted as an attempt.
    Stop,
}

/// The state between `build` and `review` in the run logs of an older `ns`.
pub const RETIRED: &str = "verify";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    Setup,
    Build,
    Review,
    Ship,
    Retrospective,
    CleanUp,
    Done,
    Stuck,
}

impl State {
    /// The state called `name`, as it is printed.
    pub fn parse(name: &str) -> Option<State> {
        [
            State::Setup,
            State::Build,
            State::Review,
            State::Ship,
            State::Retrospective,
            State::CleanUp,
            State::Done,
            State::Stuck,
        ]
        .into_iter()
        .find(|s| s.to_string() == name)
    }

    /// The state a run log names `name`. A unit an older `ns` left in `verify`, a state there is no more,
    /// starts over from its build.
    pub fn logged(name: &str) -> Option<State> {
        if name == RETIRED {
            return Some(State::Build);
        }
        State::parse(name)
    }

    pub const START: State = State::Setup;

    /// Where a unit goes when the state passes.
    pub fn next(self) -> Option<State> {
        match self {
            State::Setup => Some(State::Build),
            State::Build => Some(State::Review),
            State::Review => Some(State::Ship),
            State::Ship => Some(State::Retrospective),
            State::Retrospective => Some(State::CleanUp),
            State::CleanUp => Some(State::Done),
            State::Done | State::Stuck => None,
        }
    }

    /// Whether a unit in this state has work to show and is still to merge it.
    pub fn merges_later(self) -> bool {
        match self {
            State::Build | State::Review | State::Ship => true,
            State::Setup | State::Retrospective | State::CleanUp | State::Done | State::Stuck => {
                false
            }
        }
    }

    /// Where a unit goes when the state finds the work before it wrong. `review` and `ship` (a
    /// failed check on the change request) send the unit back to `build`; any other state runs again.
    pub fn on_fail(self) -> State {
        match self {
            State::Review | State::Ship => State::Build,
            other => other,
        }
    }
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            State::Setup => "setup",
            State::Build => "build",
            State::Review => "review",
            State::Ship => "ship",
            State::Retrospective => "retrospective",
            State::CleanUp => "clean_up",
            State::Done => "done",
            State::Stuck => "stuck",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retrospective_sits_between_ship_and_clean_up() {
        assert_eq!(State::Ship.next(), Some(State::Retrospective));
        assert_eq!(State::Retrospective.next(), Some(State::CleanUp));
        assert_eq!(State::parse("retrospective"), Some(State::Retrospective));
        assert_eq!(State::Retrospective.to_string(), "retrospective");
    }
}
