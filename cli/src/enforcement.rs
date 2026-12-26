//! What holds a change request to the conventions a repository chose: a check for each, which runs
//! on the forge without `ns`, and the forge's branch rules, which require it. The check is one `ns`
//! writes, or one of the repository's own that its settings name.

use std::path::Path;

use anyhow::{Context, Result};

use crate::conventions::{self, Ask, Choice, Convention, OwnCheck};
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
#[derive(Debug, Clone)]
pub struct Workflow {
    convention: Convention,
    /// Its path from the repository root.
    pub path: String,
    /// The name its check reports, which the branch rules require. Another name would drop the
    /// requirement, or have every merge wait for a check that never reports.
    pub check: String,
    origin: Origin,
}

/// Whose check of a convention it is.
#[derive(Debug, Clone, Copy)]
enum Origin {
    /// The one `ns init` writes, with this text. The file there may be an earlier or edited one.
    Ns { text: &'static str },
    /// One the settings of the repository name, which `ns` never writes.
    Repository,
}

/// The workflow of each of `chosen` in the repository at `root`: the one its settings name, else the
/// one `ns` writes.
pub fn workflows(root: &Path, chosen: &[Convention]) -> Result<Vec<Workflow>> {
    chosen
        .iter()
        .map(|convention| {
            Ok(match conventions::own_check(root, *convention)? {
                Some(OwnCheck { workflow, name }) => Workflow {
                    convention: *convention,
                    path: workflow,
                    check: name,
                    origin: Origin::Repository,
                },
                None => {
                    let Written { path, text, check } = written_of(*convention);
                    Workflow {
                        convention: *convention,
                        path: path.to_string(),
                        check: check.to_string(),
                        origin: Origin::Ns { text },
                    }
                }
            })
        })
        .collect()
}

/// The workflow `ns` writes for one convention.
struct Written {
    path: &'static str,
    text: &'static str,
    check: &'static str,
}

fn written_of(convention: Convention) -> Written {
    match convention {
        Convention::ConventionalTitles => Written {
            path: ".github/workflows/pr-title.yml",
            text: include_str!("../../.github/workflows/pr-title.yml"),
            check: "Conventional Commit title",
        },
        Convention::ClosesIssue => Written {
            path: ".github/workflows/closes-unit.yml",
            text: include_str!("../../.github/workflows/closes-unit.yml"),
            check: "Closes a unit",
        },
        Convention::OneCommit => Written {
            path: ".github/workflows/one-commit.yml",
            text: include_str!("../../.github/workflows/one-commit.yml"),
            check: "One commit",
        },
    }
}

/// Every file `ns` may write to check the conventions, from the repository root.
pub fn paths() -> impl Iterator<Item = &'static str> {
    Convention::ALL
        .into_iter()
        .map(|convention| written_of(convention).path)
        .chain([SCRIPT.0])
}

/// The files `ns` writes for `workflows` of the repository at `root`, each a path from there and its
/// text: its own workflows, and the script when any of `workflows` calls it.
pub fn files<'a>(root: &Path, workflows: &'a [Workflow]) -> Vec<(&'a str, &'static str)> {
    let mut files: Vec<_> = workflows
        .iter()
        .filter_map(|w| match w.origin {
            Origin::Ns { text } => Some((w.path.as_str(), text)),
            Origin::Repository => None,
        })
        .collect();
    let (script, _) = SCRIPT;
    let called = |w: &Workflow| {
        std::fs::read_to_string(root.join(&w.path)).is_ok_and(|text| text.contains(script))
    };
    if !files.is_empty() || workflows.iter().any(called) {
        files.push(SCRIPT);
    }
    files
}

impl Workflow {
    /// The setting that names a check of the repository's own in its place.
    fn setting(&self) -> String {
        format!("`{}.{}`", conventions::TABLE, self.convention.check_key())
    }

    /// What to do about a file that is not sure to report the check, other than to correct it.
    fn otherwise(&self) -> String {
        match self.origin {
            Origin::Ns { .. } => "delete the file and run `ns init` for a new one".into(),
            Origin::Repository => format!("name another in {}", self.setting()),
        }
    }

    /// What is wrong with it in the repository at `root`, and how to fix it; `None` when it is sure
    /// to report its check. The file is the repository's to edit, whoever wrote it.
    pub fn problem(&self, root: &Path) -> Option<String> {
        let Workflow { path, check, .. } = self;
        let Ok(text) = std::fs::read_to_string(root.join(path)) else {
            let setting = self.setting();
            return Some(match self.origin {
                Origin::Ns { .. } => format!("{path} is missing; run `ns init`, then commit it, or name a workflow of your own that checks the same in {setting}"),
                Origin::Repository => format!("{path}, which {setting} names, is missing; correct that setting"),
            });
        };
        if text.contains("labeled") || text.contains("cancel-in-progress") {
            return Some(format!("{path} still has `labeled` or `cancel-in-progress`, which block a merge once its check is required; remove `labeled` and `unlabeled` from the pull_request types and remove the `concurrency` block"));
        }
        if let Some(doubt) = workflow::doubt(&text, check, Event::ChangeRequest) {
            return Some(format!("{path} {doubt}, so ns is not sure that it reports `{check}` on every change request; correct it, or {}", self.otherwise()));
        }
        let (script, _) = SCRIPT;
        if text.contains(script) && !root.join(script).is_file() {
            return Some(format!(
                "{path} calls {script}, which is missing; run `ns init`, then commit it"
            ));
        }
        None
    }

    /// That the file in the repository at `root` where `ns` writes its own does not call the script,
    /// which neither an earlier `ns`'s nor a repository's own does; `None` when it does, is missing
    /// or is the one the settings name.
    pub fn other(&self, root: &Path) -> Option<String> {
        match self.origin {
            Origin::Ns { .. } => {}
            Origin::Repository => return None,
        }
        let path = &self.path;
        let text = std::fs::read_to_string(root.join(path)).ok()?;
        let (script, _) = SCRIPT;
        (!text.contains(script)).then(|| format!("{path} does not call {script}: it is from an earlier ns, which looked only at the change request and never at its commit, or your own; delete it and run `ns init` for this version's, or keep your own by naming it in {}", self.setting()))
    }
}

/// A check that is not sure to report in a merge queue, and why.
pub struct QueueProblem {
    pub check: String,
    pub why: String,
}

/// Those of `workflows` of the repository at `root` that are not sure to report in the merge queue
/// that `branch` has. None when it has no queue, nor one that has a [`Workflow::problem`] already.
pub fn queue_problems(
    forge: &dyn Forge,
    root: &Path,
    branch: &str,
    workflows: &[Workflow],
) -> Result<Vec<QueueProblem>> {
    let problem = |w: &Workflow| {
        let Workflow { path, check, .. } = w;
        let text = std::fs::read_to_string(root.join(path)).ok()?;
        let doubt = workflow::doubt(&text, check, Event::MergeQueue)?;
        Some(QueueProblem {
            check: check.clone(),
            why: format!("{path} {doubt}, and {branch} has a merge queue, which would wait for `{check}` for ever; add `merge_group:` to its events, or {}", w.otherwise()),
        })
    };
    let problems: Vec<_> = workflows
        .iter()
        .filter(|w| w.problem(root).is_none())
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

/// Offers to have the forge require the checks of `workflows` before a change request merges into the
/// default branch, and does so only on a yes, `given` by the flag or typed. `ask` is `None` with no
/// terminal. What it did or could not do is said on stderr; the forge failing is not an error, since
/// the repository is set up without it. The question names the repository; a yes from the flag, which
/// nobody was asked for, changes only the one `origin` points at.
pub fn offer(
    vcs: &dyn Vcs,
    forge: &dyn Forge,
    root: &Path,
    hosting: Hosting,
    workflows: &[Workflow],
    given: Option<Choice>,
    ask: Option<Ask>,
) -> Offer {
    if workflows.is_empty() {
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
    for workflow in workflows {
        // A required check that no job reports has every change request wait for ever.
        match workflow.problem(root) {
            None => sure.push(workflow.clone()),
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

/// The check of each of `workflows`, once: one of a repository's own may check two conventions.
pub fn checks_of(workflows: &[Workflow]) -> Vec<&str> {
    let mut checks: Vec<&str> = Vec::new();
    for workflow in workflows {
        if !checks.contains(&workflow.check.as_str()) {
            checks.push(&workflow.check);
        }
    }
    checks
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
    sure: &[Workflow],
    given: Option<Choice>,
    ask: Option<Ask>,
) -> Result<Offer> {
    let branch = forge.default_branch_get(root)?;
    let mut missing = forge.branch_checks_missing(root, &branch, &checks_of(sure))?;
    if missing.is_empty() {
        return Ok(Offer::Already);
    }
    for QueueProblem { check, why } in queue_problems(forge, root, &branch, sure)? {
        eprintln!("ns: {why}. Until then its check is not required");
        missing.retain(|name| *name != check);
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
        let workflows = workflows(dir.path(), &Convention::ALL).unwrap();
        for (path, text) in files(dir.path(), &workflows) {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        for workflow in &workflows {
            assert_eq!(workflow.problem(dir.path()), None);
            assert_eq!(workflow.other(dir.path()), None);
        }
        for convention in Convention::ALL {
            let Written { text, check, .. } = written_of(convention);
            assert_eq!(workflow::doubt(text, check, Event::MergeQueue), None);
            assert!(text.contains(SCRIPT.0));
        }
        std::fs::remove_file(dir.path().join(SCRIPT.0)).unwrap();
        for workflow in &workflows {
            let problem = workflow.problem(dir.path()).unwrap();
            assert!(problem.contains("which is missing"), "{problem}");
        }
    }

    #[test]
    fn a_workflow_whose_job_has_another_name_reports_nothing_that_can_be_required() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".github/workflows/one-commit.yml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let one = workflows(dir.path(), &[Convention::OneCommit]).unwrap();
        let problem = |text: &str| {
            std::fs::write(&path, text).unwrap();
            one[0].problem(dir.path())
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
        let other = one[0].other(dir.path()).unwrap();
        assert!(other.contains("earlier ns"), "{other}");
    }

    #[test]
    fn one_check_of_the_repositorys_own_may_serve_two_conventions_and_call_the_script() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".nightshift")).unwrap();
        std::fs::create_dir_all(dir.path().join(".github/workflows")).unwrap();
        let own = "{ workflow = \".github/workflows/a.yml\", name = \"Change\" }";
        let text = format!("[conventions]\ncloses_issue_check = {own}\none_commit_check = {own}\n");
        std::fs::write(crate::manifest::file_find(dir.path()), text).unwrap();
        let both = [Convention::ClosesIssue, Convention::OneCommit];
        let workflows = workflows(dir.path(), &both).unwrap();
        assert_eq!(checks_of(&workflows), ["Change"]);
        assert_eq!(files(dir.path(), &workflows), []);
        let calls = format!("run: {}\n", SCRIPT.0);
        std::fs::write(dir.path().join(".github/workflows/a.yml"), calls).unwrap();
        assert_eq!(files(dir.path(), &workflows), [SCRIPT]);
    }

    #[test]
    fn a_change_to_a_check_waits_for_a_person_here_and_where_ns_init_wrote_the_codeowners() {
        let first = codeowners::first_version("me", &[]);
        let ours = include_str!("../../.github/CODEOWNERS");
        for text in [first.as_str(), ours] {
            let owners = codeowners::parse(codeowners::PLACES[0], text);
            let dir = tempfile::tempdir().unwrap();
            let workflows = workflows(dir.path(), &Convention::ALL).unwrap();
            for (path, _) in files(dir.path(), &workflows) {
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
            let Written { path, text, .. } = written_of(convention);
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
