//! Why a person must merge a change. The hook that asks before a session merges reads the paths
//! from the forge, for a session can merge a change request that no checkout here holds.

use std::path::Path;

use anyhow::Result;

use crate::deploy_guard;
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

pub struct PathRules {
    two: Paths,
    owners: Owners,
}

impl PathRules {
    pub fn read(vcs: &dyn Vcs, dir: &Path, commit: &str) -> Result<PathRules> {
        Ok(PathRules {
            two: two_approvals::read(vcs, dir, commit)?,
            owners: codeowners::read(vcs, dir, commit)?,
        })
    }

    pub fn holds(&self, files: &[String]) -> Vec<String> {
        let mut holds = self.two.holds(files);
        holds.extend(self.owners.holds(files));
        holds
    }

    /// Whether [`PathRules::holds`] depends on the files: without that, the forge is not asked for
    /// them.
    fn names_paths(&self) -> bool {
        matches!(self.two, Paths::Named(_)) || matches!(self.owners, Owners::Read { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitNamed {
    Seen,
    Another,
    Missing,
}

/// Whether a call of a tool, as it is written, is known to merge the very change that was looked up:
/// it names the repository, merges now, and asks nothing else of the tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCall {
    Sure,
    /// Only its repository is missing: the tool may look in another than the hook did.
    RepositoryMissing,
    Unsure,
}

pub struct HeldUnit {
    pub number: u64,
    /// Whether the commit is the one `ship` left here. A call of a tool is then known to merge this
    /// very change, however it is written.
    pub left_here: bool,
}

pub enum Held {
    Untold(String),
    For {
        /// The change request as the command names it, or its branch when that names none.
        name: String,
        /// The unit, when its own branch is the head.
        unit: Option<HeldUnit>,
        seen: Box<ChangeRequestSeen>,
        tool: ToolCall,
        named: CommitNamed,
        /// Empty when nothing holds it for a person.
        reasons: Vec<String>,
    },
}

impl Held {
    pub fn for_a_person(&self) -> bool {
        match self {
            Held::Untold(_) => true,
            Held::For { reasons, .. } => !reasons.is_empty(),
        }
    }

    pub fn needs_two(&self) -> bool {
        match self {
            Held::Untold(_) => false,
            Held::For { reasons, .. } => two_people_find(reasons).is_some(),
        }
    }

    /// Has it held also where nothing else holds it, so that the approval of a release answers for it
    /// and is logged.
    pub fn release_add(&mut self) {
        match self {
            Held::Untold(_) => {}
            Held::For { reasons, .. } => {
                reasons.push(format!("{} guards it", crate::deploy_page::PATH));
            }
        }
    }

    /// Whether `ship` left it because the deploy page guards its merge.
    pub fn deploy_guarded(&self) -> bool {
        match self {
            Held::Untold(_) => false,
            Held::For { reasons, .. } => reasons.iter().any(|r| deploy_guard::is_hold(r)),
        }
    }

    /// An approval covers no branch of a fork, whose author may be anyone.
    pub fn other_coverable(&self) -> bool {
        match self {
            Held::Untold(_) => false,
            Held::For { unit, seen, .. } => unit.is_none() && seen.head.own && !self.needs_two(),
        }
    }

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

pub struct Look<'a> {
    pub forge: &'a dyn Forge,
    pub log: Option<&'a RunLog>,
    pub dir: &'a Path,
}

impl Look<'_> {
    pub fn merge_see(&self, merge: &Merge) -> Held {
        let MergeTarget::Known(place) = &merge.asked.target else {
            return Held::Untold(UNKNOWN.to_string());
        };
        let at = match &merge.at {
            Some(at) => at,
            None if place.anywhere() => self.dir,
            None => return Held::Untold(UNKNOWN.to_string()),
        };
        let looked = self
            .forge
            .change_request_see(at, place)
            .and_then(|seen| Ok((rules_see(self.forge, at, &seen)?, seen)));
        let (rules, seen) = match looked {
            Ok(looked) => looked,
            Err(e) => {
                return Held::Untold(format!(
                "The forge cannot be asked whether a person must merge this change request ({}).",
                reason_show(&format!("{e:#}"))
            ))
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
        reasons.extend(rules.paths);
        let named = match &merge.asked.commit {
            Some(commit) if *commit == seen.commit => CommitNamed::Seen,
            Some(_) => CommitNamed::Another,
            None => CommitNamed::Missing,
        };
        let tool = match (merge.asked.when, merge.asked.read, &place.name) {
            (MergeWhen::Now, MergeRead::Whole, _) if place.anywhere() => {
                if place.names_repository_of(&seen) {
                    ToolCall::Sure
                } else {
                    ToolCall::Unsure
                }
            }
            (MergeWhen::Now, MergeRead::Whole, ChangeRequestName::Given(_)) => {
                ToolCall::RepositoryMissing
            }
            (MergeWhen::Now | MergeWhen::RequirementsMet, _, _) => ToolCall::Unsure,
        };
        let unit = unit_of(&seen).map(|number| {
            let (left_here, holds) =
                self.unit_holds(&number.to_string(), &seen.commit, &rules.risk);
            for hold in holds {
                if !reasons.contains(&hold) {
                    reasons.push(hold);
                }
            }
            HeldUnit { number, left_here }
        });
        let name = match &place.name {
            ChangeRequestName::Given(name) => name.clone(),
            ChangeRequestName::CurrentBranch => seen.head.branch.clone(),
        };
        Held::For {
            name,
            unit,
            seen: Box::new(seen),
            tool,
            named,
            reasons,
        }
    }

    /// Whether `commit` is the one `ship` left, and why a person must merge it for what only the
    /// run log says.
    fn unit_holds(&self, unit: &str, commit: &str, setting: &risk::Setting) -> (bool, Vec<String>) {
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
                risk::hold_of_commit(&log.entries()?, unit, commit, setting),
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

/// Why two people must approve on the forge, which no approval given beforehand answers.
pub fn two_people_find(reasons: &[String]) -> Option<&String> {
    reasons.iter().find(|r| two_approvals::is_hold(r))
}

/// What the branch a change request merges into says of its merge.
struct RulesSeen {
    paths: Vec<String>,
    risk: risk::Setting,
}

pub fn path_holds(forge: &dyn Forge, at: &Path, seen: &ChangeRequestSeen) -> Result<Vec<String>> {
    Ok(rules_see(forge, at, seen)?.paths)
}

/// With no `CODEOWNERS` file `ship` leaves every unit for a person. Of any other change request
/// that says only that nobody claimed a path: a session would otherwise be asked about each
/// merge.
fn rules_see(forge: &dyn Forge, at: &Path, seen: &ChangeRequestSeen) -> Result<RulesSeen> {
    let [first, second, third] = codeowners::PLACES;
    let files = [first, second, third, two_approvals::FILE];
    let found = forge.base_files_read(at, seen, &files)?;
    let found: [Committed; 4] = found.try_into().map_err(|found: Vec<Committed>| {
        let (given, asked) = (found.len(), files.len());
        anyhow::anyhow!("the forge did not give every file asked for: {given} of {asked}")
    })?;
    let [first, second, third, settings] = found;
    let risk = risk::Setting::of(&settings);
    let rules = PathRules {
        two: two_approvals::of(settings),
        owners: codeowners::of([first, second, third]),
    };
    let files = if rules.names_paths() {
        forge.change_request_files_list(at, seen)?
    } else {
        Vec::new()
    };
    let paths = match (&rules.owners, unit_of(seen)) {
        (Owners::Missing, None) => rules.two.holds(&files),
        (Owners::Missing | Owners::Unreadable { .. } | Owners::Read { .. }, _) => {
            rules.holds(&files)
        }
    };
    Ok(RulesSeen { paths, risk })
}

pub fn unit_of(seen: &ChangeRequestSeen) -> Option<u64> {
    let branch = seen.head.own.then_some(seen.head.branch.as_str())?;
    branch.strip_prefix(workspace::BRANCH_PREFIX)?.parse().ok()
}
