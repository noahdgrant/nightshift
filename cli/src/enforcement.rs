//! What holds a change request to the conventions a repository chose: a check for each, which runs
//! on the forge without `ns`, and the forge's branch rules, which require it.

use std::path::Path;

use anyhow::{Context, Result};

use crate::conventions::{self, Ask, Choice, Convention};
use crate::forge::workflow::{self, Event};
use crate::forge::{ChecksRequired, Forge};
use crate::layer::Layer;
use crate::vcs::Vcs;

/// The script the workflows call.
const SCRIPT: (&str, &str) = (
    ".github/scripts/check-conventions.sh",
    include_str!("../../.github/scripts/check-conventions.sh"),
);

/// The workflow that checks one convention.
pub struct Workflow {
    /// Its path from the repository root.
    pub path: &'static str,
    text: &'static str,
    /// The name its check reports, which the branch rules require. Another name would drop the
    /// requirement, or have every merge wait for a check that never reports.
    pub check: &'static str,
}

pub fn workflow_of(convention: Convention) -> Workflow {
    match convention {
        Convention::ConventionalTitles => Workflow {
            path: ".github/workflows/pr-title.yml",
            text: include_str!("../../.github/workflows/pr-title.yml"),
            check: "Conventional Commit title",
        },
        Convention::ClosesIssue => Workflow {
            path: ".github/workflows/closes-unit.yml",
            text: include_str!("../../.github/workflows/closes-unit.yml"),
            check: "Closes a unit",
        },
        Convention::OneCommit => Workflow {
            path: ".github/workflows/one-commit.yml",
            text: include_str!("../../.github/workflows/one-commit.yml"),
            check: "One commit",
        },
    }
}

/// The files that check `chosen`, each a path from the repository root and its text: the workflow of
/// each and the script they call.
pub fn files(chosen: &[Convention]) -> Vec<(&'static str, &'static str)> {
    let mut files: Vec<_> = chosen
        .iter()
        .map(|c| workflow_of(*c))
        .map(|w| (w.path, w.text))
        .collect();
    if !files.is_empty() {
        files.push(SCRIPT);
    }
    files
}

/// What is wrong in the repository at `root` with the check of `convention`, and how to fix it;
/// `None` when its workflow is sure to report it. The workflow is the repository's own and may differ.
pub fn workflow_problem(root: &Path, convention: Convention) -> Option<String> {
    let Workflow { path, check, .. } = workflow_of(convention);
    let Ok(text) = std::fs::read_to_string(root.join(path)) else {
        return Some(format!("{path} is missing; run `ns init`, then commit it"));
    };
    if text.contains("labeled") || text.contains("cancel-in-progress") {
        return Some(format!("{path} still has `labeled` or `cancel-in-progress`, which block a merge once its check is required; remove `labeled` and `unlabeled` from the pull_request types and remove the `concurrency` block"));
    }
    if let Some(doubt) = workflow::doubt(&text, check, Event::ChangeRequest) {
        return Some(format!("{path} {doubt}, so ns is not sure that it reports `{check}` on every change request; correct it, or delete the file and run `ns init` for a new one"));
    }
    let (script, _) = SCRIPT;
    if text.contains(script) && !root.join(script).is_file() {
        return Some(format!(
            "{path} calls {script}, which is missing; run `ns init`, then commit it"
        ));
    }
    None
}

/// That the workflow of `convention` in the repository at `root` does not call the script, which
/// neither an earlier `ns`'s nor a repository's own does; `None` when it does or is missing.
pub fn workflow_other(root: &Path, convention: Convention) -> Option<String> {
    let path = workflow_of(convention).path;
    let text = std::fs::read_to_string(root.join(path)).ok()?;
    let (script, _) = SCRIPT;
    (!text.contains(script)).then(|| format!("{path} does not call {script}: it is from an earlier ns, which looked only at the change request and never at its commit, or your own; delete it and run `ns init` for this version's"))
}

/// Those of `conventions` whose workflow in the repository at `root` is not sure to report in the
/// merge queue that `branch` has, each with why. None when it has no queue, nor one that has a
/// [`workflow_problem`] already.
pub fn queue_problems(
    forge: &dyn Forge,
    root: &Path,
    branch: &str,
    conventions: &[Convention],
) -> Result<Vec<(Convention, String)>> {
    let problem = |convention: &Convention| {
        let Workflow { path, check, .. } = workflow_of(*convention);
        let text = std::fs::read_to_string(root.join(path)).ok()?;
        let doubt = workflow::doubt(&text, check, Event::MergeQueue)?;
        Some((*convention, format!("{path} {doubt}, and {branch} has a merge queue, which would wait for `{check}` for ever; add `merge_group:` to its events, or delete the file and run `ns init` for a new one")))
    };
    let problems: Vec<_> = conventions
        .iter()
        .filter(|c| workflow_problem(root, **c).is_none())
        .filter_map(problem)
        .collect();
    // The forge is asked only when the answer matters.
    if problems.is_empty()
        || !forge
            .merge_queue_exists(root, branch)
            .with_context(|| format!("whether {branch} has a merge queue cannot be read"))?
    {
        return Ok(Vec::new());
    }
    Ok(problems)
}

/// Where the checks of a repository could run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hosting {
    NoRemote,
    /// It has remotes, and none is on the forge the workflows are for.
    Elsewhere,
    Served,
}

impl Hosting {
    /// Why nothing enforces the conventions of the repository; `None` when the forge can.
    pub fn unenforced(self) -> Option<&'static str> {
        match self {
            Hosting::NoRemote => {
                Some("the repository has no remote, so nothing enforces its conventions")
            }
            Hosting::Elsewhere => Some(
                "no remote of the repository is on GitHub, the only forge ns has checks for, so nothing enforces its conventions",
            ),
            Hosting::Served => None,
        }
    }
}

/// Where the repository at `root` is, read from the addresses of its remotes without a call to the
/// forge. The factory works only with the forge, so a remote of a repository that has it is there.
pub fn hosting(vcs: &dyn Vcs, forge: &dyn Forge, root: &Path, layer: Layer) -> Result<Hosting> {
    let addresses = vcs.remote_addresses_list(root)?;
    let served = match layer {
        Layer::Factory => true,
        Layer::Framework => addresses.iter().any(|a| forge.remote_served(a)),
    };
    Ok(match (addresses.is_empty(), served) {
        (true, _) => Hosting::NoRemote,
        (false, true) => Hosting::Served,
        (false, false) => Hosting::Elsewhere,
    })
}

/// What `ns init` did about having the forge require the checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// There is no forge, so nothing enforces the conventions.
    NoForge,
    /// There is no check to require.
    NoChecks,
    /// Nobody was there to ask, so the forge was not looked at.
    NotAsked,
    /// The forge requires each of them already.
    Already,
    Declined,
    Created,
    Added,
    /// Nothing was changed, and a person was told what to add.
    ByHand,
}

impl Offer {
    pub fn name(self) -> &'static str {
        match self {
            Offer::NoForge => "no_forge",
            Offer::NoChecks => "no_checks",
            Offer::NotAsked => "not_asked",
            Offer::Already => "already",
            Offer::Declined => "declined",
            Offer::Created => "created",
            Offer::Added => "added",
            Offer::ByHand => "by_hand",
        }
    }
}

/// Offers to have the forge require the checks of `chosen` before a change request merges into the
/// default branch, and does so only on a yes, `given` by the flag or typed. `ask` is `None` with no
/// terminal. What it did or could not do is said on stderr; the forge failing is not an error, since
/// the repository is set up without it. The question names the repository; a yes from the flag, which
/// nobody was asked for, changes only the one `origin` points at.
pub fn offer(
    vcs: &dyn Vcs,
    forge: &dyn Forge,
    root: &Path,
    hosting: Hosting,
    chosen: &[Convention],
    given: Option<Choice>,
    ask: Option<Ask>,
) -> Offer {
    if chosen.is_empty() {
        return Offer::NoChecks;
    }
    if let Some(why) = hosting.unenforced() {
        eprintln!("ns: {why}; run `ns init` again once it is on GitHub");
        return Offer::NoForge;
    }
    if given == Some(Choice::No) {
        return Offer::Declined;
    }
    if given.is_none() && ask.is_none() {
        return Offer::NotAsked;
    }
    let mut sure = Vec::new();
    for convention in chosen {
        // A required check that no job reports has every change request wait for ever.
        match workflow_problem(root, *convention) {
            None => sure.push(*convention),
            Some(problem) => eprintln!("ns: {problem}. Until then its check is not required"),
        }
    }
    if sure.is_empty() {
        return Offer::NoChecks;
    }
    // Named before anything is asked or changed: with a fork, the forge may mean the other one.
    let repository = match forge.repository_name_get(root) {
        Ok(name) => name,
        Err(e) => return by_hand("the default branch", &checks_of(&sure), &format!("{e:#}")),
    };
    if given == Some(Choice::Yes) {
        let problem = match vcs.origin_address_get(root) {
            Ok(address) => forge.origin_problem(root, address.as_deref()),
            Err(e) => Some(format!("the address of `origin` cannot be read: {e:#}")),
        };
        if let Some(problem) = problem {
            eprintln!(
                "ns: no branch rule was changed, so nothing new requires {}: {problem}",
                listed(&checks_of(&sure))
            );
            return Offer::ByHand;
        }
    }
    require(forge, root, &repository, &sure, given, ask).unwrap_or_else(|e| {
        let branch = format!("the default branch of {repository}");
        by_hand(&branch, &checks_of(&sure), &format!("{e:#}"))
    })
}

fn checks_of(conventions: &[Convention]) -> Vec<&'static str> {
    conventions.iter().map(|c| workflow_of(*c).check).collect()
}

fn by_hand<S: AsRef<str>>(branch: &str, checks: &[S], why: &str) -> Offer {
    eprintln!(
        "ns: {why}, so no branch rule was changed; in the forge's settings, have the rules of {branch} require: {}",
        listed(checks)
    );
    Offer::ByHand
}

fn listed<S: AsRef<str>>(checks: &[S]) -> String {
    let names: Vec<String> = checks.iter().map(|c| format!("`{}`", c.as_ref())).collect();
    names.join(", ")
}

fn require(
    forge: &dyn Forge,
    root: &Path,
    repository: &str,
    sure: &[Convention],
    given: Option<Choice>,
    ask: Option<Ask>,
) -> Result<Offer> {
    let branch = forge.default_branch_get(root)?;
    let mut missing = forge.branch_checks_missing(root, &branch, &checks_of(sure))?;
    if missing.is_empty() {
        return Ok(Offer::Already);
    }
    for (convention, problem) in queue_problems(forge, root, &branch, sure)? {
        eprintln!("ns: {problem}. Until then its check is not required");
        missing.retain(|name| name != workflow_of(convention).check);
    }
    if missing.is_empty() {
        return Ok(Offer::NoChecks);
    }
    let names = listed(&missing);
    let choice = match (given, ask) {
        (Some(choice), _) => choice,
        (None, Some(ask)) => {
            let question = format!("Have the forge require {names} before a change merges into {branch} of {repository}? From then on nobody can push to {branch} there directly, unless a rule lets them.");
            conventions::choice_ask(&question, Choice::No, ask)?.0
        }
        (None, None) => Choice::No,
    };
    if choice == Choice::No {
        return Ok(Offer::Declined);
    }
    let missing: Vec<&str> = missing.iter().map(String::as_str).collect();
    let (offer, rule) = match forge.branch_checks_require(root, &branch, &missing)? {
        ChecksRequired::ByHand { why } => {
            let branch = format!("{branch} of {repository}");
            return Ok(by_hand(&branch, &missing, &why));
        }
        ChecksRequired::Created { rule } => (Offer::Created, rule),
        ChecksRequired::Added { rule } => (Offer::Added, rule),
    };
    eprintln!("ns: {rule} now requires {names} on {branch} of {repository}. Bring the workflows to {branch} in a change request; one opened before them cannot merge until it is rebased onto them");
    Ok(offer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::codeowners;
    use crate::labels;

    #[test]
    fn a_workflow_reports_the_check_that_is_required_and_calls_the_script() {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files(&Convention::ALL) {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        for convention in Convention::ALL {
            assert_eq!(workflow_problem(dir.path(), convention), None);
            assert_eq!(workflow_other(dir.path(), convention), None);
            let Workflow { text, check, .. } = workflow_of(convention);
            assert_eq!(workflow::doubt(text, check, Event::MergeQueue), None);
            assert!(workflow_of(convention).text.contains(SCRIPT.0));
        }
        std::fs::remove_file(dir.path().join(SCRIPT.0)).unwrap();
        for convention in Convention::ALL {
            let problem = workflow_problem(dir.path(), convention).unwrap();
            assert!(problem.contains("which is missing"), "{problem}");
        }
    }

    #[test]
    fn a_workflow_whose_job_has_another_name_reports_nothing_that_can_be_required() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".github/workflows/one-commit.yml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let problem = |text: &str| {
            std::fs::write(&path, text).unwrap();
            workflow_problem(dir.path(), Convention::OneCommit)
        };
        let job = "    runs-on: x\n    steps: [{ run: a }]\n";
        let workflow =
            |jobs: &str| format!("name: One commit\non: pull_request\njobs:\n{jobs}{job}");
        for jobs in ["  check:\n", "  one:\n    name: One commit only\n"] {
            let renamed = problem(&workflow(jobs)).unwrap();
            assert!(
                renamed.contains("no job with the name `One commit`"),
                "{renamed}"
            );
        }
        let named = workflow("  one:\n    name: \"One commit\"\n");
        assert_eq!(problem(&named), None);
        let other = workflow_other(dir.path(), Convention::OneCommit).unwrap();
        assert!(other.contains("earlier ns"), "{other}");
    }

    #[test]
    fn a_change_to_a_check_waits_for_a_person_here_and_where_ns_init_wrote_the_codeowners() {
        let first = codeowners::first_version("me", &[]);
        let ours = include_str!("../../.github/CODEOWNERS");
        for text in [first.as_str(), ours] {
            let owners = codeowners::parse(codeowners::PLACES[0], text);
            for (path, _) in files(&Convention::ALL) {
                assert!(!owners.holds(&[path.to_string()]).is_empty(), "{path}");
            }
        }
    }

    #[test]
    fn the_script_takes_the_types_ns_knows() {
        let mut types: Vec<&str> = labels::type_names().collect();
        types.sort_unstable();
        let line = format!("\ntypes='{}'\n", types.join("|"));
        assert!(SCRIPT.1.contains(&line), "{line}");
    }

    #[test]
    fn a_workflow_is_pinned_can_only_read_and_puts_no_text_of_a_change_in_a_script() {
        for convention in Convention::ALL {
            let Workflow { path, text, .. } = workflow_of(convention);
            for line in text.lines().filter(|l| l.contains("uses:")) {
                let (_, version) = line.split_once('@').unwrap();
                let sha = version.split_whitespace().next().unwrap();
                let hex = sha.chars().all(|c| c.is_ascii_hexdigit());
                assert!(sha.len() == 40 && hex, "{line}");
            }
            assert!(!text.contains("write"), "{path}");
            assert!(!text.contains("pull_request_target"), "{path}");
            assert!(text.contains("types: [opened, synchronize, reopened, edited]"));
            let given: Vec<&str> = text.lines().filter(|l| l.contains("${{")).collect();
            assert_eq!(
                given,
                [
                    "          EVENT: ${{ github.event_name }}",
                    "          GH_TOKEN: ${{ github.token }}",
                    "          REPO: ${{ github.repository }}",
                    "          PR: ${{ github.event.pull_request.number }}",
                ],
                "{path}"
            );
        }
    }
}
