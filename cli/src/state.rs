use std::fmt;

pub enum Outcome {
    Pass,
    /// `ship` did its work and leaves the merge to a person.
    Unmerged,
    /// `build` left the code as the last review that passed saw it, as after `ship` sent the unit
    /// back for a reason that was not the code. The unit skips the review, which would judge code
    /// it already passed.
    Unchanged,
    Fail,
    /// `review` ran the change and a requirement failed. Unlike a review that found something else
    /// wrong, this spends an attempt.
    Unmet,
    Inconclusive,
    /// `Inconclusive` for the second time.
    Unprovable,
    /// CI itself failed the change request's checks, not the code: they were cancelled, timed out
    /// or never started, also when run again.
    ChecksInfra,
    /// The unit's commit conflicts with a base branch that another merge moved. This costs no
    /// attempt, for the unit's own work was not found wrong.
    Conflict,
    MaxRounds,
    BaseMoved,
    /// `ship` found the unit's branch at a commit that the last proof and review did not both pass,
    /// and published nothing of it.
    Unreviewed,
    /// As `Unreviewed`, for a unit that `review` cannot judge, for it has no build summary: one
    /// taken over from a person.
    Unjudgeable,
    Unresumable,
    /// The state itself went wrong, not the work.
    Redo,
    /// The harness has no usage left and `ns` cannot wait for it. Not counted as an attempt.
    Halt,
    /// A person ran `ns unit stop`. Not counted as an attempt.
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

    pub fn logged(name: &str) -> Option<State> {
        if name == RETIRED {
            return Some(State::Build);
        }
        State::parse(name)
    }

    pub const START: State = State::Setup;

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

    pub fn merges_later(self) -> bool {
        match self {
            State::Build | State::Review | State::Ship => true,
            State::Setup | State::Retrospective | State::CleanUp | State::Done | State::Stuck => {
                false
            }
        }
    }

    pub fn on_fail(self) -> State {
        match self {
            State::Review | State::Ship => State::Build,
            State::Setup
            | State::Build
            | State::Retrospective
            | State::CleanUp
            | State::Done
            | State::Stuck => self,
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
