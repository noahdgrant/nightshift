//! Why a person must merge a change. `ship` and the hook that asks before a session merges both
//! judge the paths of a change by [`PathRules`]. The hook reads them from the forge, for a session
//! can merge a change request that no checkout here holds.

use std::path::Path;

use anyhow::Result;

use crate::forge::codeowners::{self, Owners};
use crate::forge::{
    ChangeRequestName, ChangeRequestSeen, Forge, MergeRead, MergeTarget, MergeWhen,
};
use crate::merge_guard::{reason_show, Merge, UNKNOWN};
use crate::runlog::RunLog;
use crate::states::risk;
use crate::two_approvals::{self, Paths};
use crate::vcs::{Committed, Vcs};
use crate::{labels, workspace};

const REASONS_SHOWN: usize = 5;

/// What a commit of the base branch says of the paths a person must merge.
pub struct PathRules {
    two: Paths,
    owners: Owners,
}

impl PathRules {
    /// Those in `commit`, which the workspace or checkout at `dir` can read.
    pub fn read(vcs: &dyn Vcs, dir: &Path, commit: &str) -> Result<PathRules> {
        Ok(PathRules {
            two: two_approvals::read(vcs, dir, commit)?,
            owners: codeowners::read(vcs, dir, commit)?,
        })
    }

    /// Why a person must merge a change to `files`: first those that need two people's approval,
    /// then those that have an owner.
    pub fn holds(&self, files: &[String]) -> Vec<String> {
        let mut holds = self.two.holds(files);
        holds.extend(self.owners.holds(files));
        holds
    }

    /// Whether [`PathRules::holds`] depends on the files.
    fn names_paths(&self) -> bool {
        matches!(self.two, Paths::Named(_)) || matches!(self.owners, Owners::Read { .. })
    }
}

/// The commit a merge names, against the one its change request was seen at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitNamed {
    Seen,
    Another,
    Missing,
}

/// Why a person is asked about a merge.
pub enum Held {
    /// It cannot be told whether one must be.
    Untold(String),
    For {
        /// The change request as the command names it, or its branch when that names none.
        name: String,
        /// The unit, when its own branch is the head.
        unit: Option<u64>,
        seen: Box<ChangeRequestSeen>,
        /// Whether a call of a tool is known to merge this very change: a unit's is the one `ship`
        /// left here, by its commit, and any other was named with its repository, is merged now, and
        /// nothing else is asked of the tool.
        tool_sure: bool,
        named: CommitNamed,
        reasons: Vec<String>,
    },
}

impl Held {
    /// Whether two people must approve the change on the forge.
    pub fn needs_two(&self) -> bool {
        match self {
            Held::Untold(_) => false,
            Held::For { reasons, .. } => reasons.iter().any(|r| two_approvals::is_hold(r)),
        }
    }

    /// Whether an approval of change requests `ns` did not make can cover it. It covers no branch of
    /// a fork, whose author may be anyone.
    pub fn other_coverable(&self) -> bool {
        match self {
            Held::Untold(_) => false,
            Held::For { unit, seen, .. } => unit.is_none() && seen.head.own && !self.needs_two(),
        }
    }

    /// What a person is told of it.
    pub fn say(&self) -> String {
        let reasons = match self {
            Held::Untold(why) => return why.clone(),
            Held::For { reasons, .. } => reasons,
        };
        let shown: Vec<String> = reasons
            .iter()
            .take(REASONS_SHOWN)
            .map(|r| reason_show(r))
            .collect();
        let more = match reasons.len().saturating_sub(REASONS_SHOWN) {
            0 => String::new(),
            more => format!("; and {more} more"),
        };
        format!(
            "A person decides on this merge: {}{more}.",
            shown.join("; ")
        )
    }
}

/// What the hook looks a merge up with.
pub struct Look<'a> {
    pub forge: &'a dyn Forge,
    /// The run log of the repository, when there is one to read.
    pub log: Option<&'a RunLog>,
    /// What the repository has the risk classifier's answer do.
    pub risk: risk::Mode,
    /// Where the session is.
    pub dir: &'a Path,
}

impl Look<'_> {
    /// Why a person is asked about `merge`, or `None` when nothing holds it.
    pub fn held_find(&self, merge: &Merge) -> Option<Held> {
        let MergeTarget::Known(place) = &merge.asked.target else {
            return Some(Held::Untold(UNKNOWN.to_string()));
        };
        let at = match &merge.at {
            Some(at) => at,
            None if place.anywhere() => self.dir,
            None => return Some(Held::Untold(UNKNOWN.to_string())),
        };
        let looked = self
            .forge
            .change_request_see(at, place)
            .and_then(|seen| Ok((self.path_holds(at, &seen)?, seen)));
        let (paths, seen) = match looked {
            Ok(looked) => looked,
            Err(e) => {
                return Some(Held::Untold(format!(
                "The forge cannot be asked whether a person must merge this change request ({}).",
                reason_show(&format!("{e:#}"))
            )))
            }
        };
        let mut reasons = Vec::new();
        if seen
            .head
            .labels
            .iter()
            .any(|l| l == labels::NEEDS_HUMAN_MERGE)
        {
            reasons.push(format!("it is labeled `{}`", labels::NEEDS_HUMAN_MERGE));
        }
        reasons.extend(paths);
        let unit = unit_of(&seen);
        let named = match &merge.asked.commit {
            Some(commit) if *commit == seen.commit => CommitNamed::Seen,
            Some(_) => CommitNamed::Another,
            None => CommitNamed::Missing,
        };
        let mut tool_sure = place.anywhere()
            && merge.asked.when == MergeWhen::Now
            && merge.asked.read == MergeRead::Whole;
        if let Some(unit) = unit {
            let (left, holds) = self.unit_holds(&unit.to_string(), &seen.commit);
            tool_sure = left;
            for hold in holds {
                if !reasons.contains(&hold) {
                    reasons.push(hold);
                }
            }
        }
        let name = match &place.name {
            ChangeRequestName::Given(name) => name.clone(),
            ChangeRequestName::CurrentBranch => seen.head.branch.clone(),
        };
        (!reasons.is_empty()).then_some(Held::For {
            name,
            unit,
            seen: Box::new(seen),
            tool_sure,
            named,
            reasons,
        })
    }

    /// What the base branch says of the paths `seen` changes. With no `CODEOWNERS` file `ship`
    /// leaves every unit for a person. Of any other change request that says only that nobody
    /// claimed a path: a session would otherwise be asked about each merge.
    fn path_holds(&self, at: &Path, seen: &ChangeRequestSeen) -> Result<Vec<String>> {
        let [first, second, third] = codeowners::PLACES;
        let files = [first, second, third, two_approvals::FILE];
        let found = self.forge.base_files_read(at, seen, &files)?;
        let found: [Committed; 4] = found
            .try_into()
            .map_err(|_| anyhow::anyhow!("the forge did not give every file asked for"))?;
        let [first, second, third, settings] = found;
        let rules = PathRules {
            two: two_approvals::of(settings),
            owners: codeowners::of([first, second, third]),
        };
        let files = if rules.names_paths() {
            self.forge.change_request_files_list(at, seen)?
        } else {
            Vec::new()
        };
        Ok(match (&rules.owners, unit_of(seen)) {
            (Owners::Missing, None) => rules.two.holds(&files),
            (Owners::Missing | Owners::Unreadable { .. } | Owners::Read { .. }, _) => {
                rules.holds(&files)
            }
        })
    }

    /// Whether `commit`, the change of `unit`, is the one `ship` left, and why a person must merge it
    /// for what only the run log says: a refused base, the risk classifier, or that `ship` has not
    /// judged it.
    fn unit_holds(&self, unit: &str, commit: &str) -> (bool, Vec<String>) {
        let unjudged = || {
            format!("the run log here does not say that `ship` left unit {unit} at {commit}, so what it found is not known")
        };
        let Some(log) = self.log else {
            return (false, vec![unjudged()]);
        };
        let read = || {
            let published = log.published_list(unit)?;
            anyhow::Ok((
                published == [commit],
                log.holds_last(unit)?,
                risk::hold_of_commit(&log.events()?, unit, commit, self.risk),
            ))
        };
        let (left_here, noted, risk) = match read() {
            Ok(read) => read,
            Err(e) => return (false, vec![format!("the run log cannot be read: {e:#}")]),
        };
        let judged = left_here && noted.is_some();
        let mut holds = noted.unwrap_or_default();
        if !judged {
            holds.push(unjudged());
        }
        if let Some(risk) = risk.filter(|risk| !holds.contains(risk)) {
            holds.push(risk);
        }
        (left_here, holds)
    }
}

/// The unit whose own branch is the head of `seen`.
pub fn unit_of(seen: &ChangeRequestSeen) -> Option<u64> {
    let branch = seen.head.own.then_some(seen.head.branch.as_str())?;
    branch.strip_prefix(workspace::BRANCH_PREFIX)?.parse().ok()
}
