mod conversation;
mod replay;

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Context as _, Result};
use clap::{Args as ClapArgs, ValueEnum};
use serde_json::{json, Value};

use crate::harness::{halt_of, Harness, Reply, Sessions, Shell, Task};
use crate::manifest::Place;
use crate::policies;
use crate::review_case::{self, Defect};
use crate::runlog::{self, RunLog};
use crate::skill;
use crate::states::findings;
use crate::states::proof;
use crate::states::resolution::{fix_section, FixChange};
use crate::states::review::{self, Focus};
use crate::states::review_page;
use crate::states::standards;
use crate::states::verdict::{self, Verdict};
use crate::vcs::Vcs;
use crate::{harness, manifest, supervise, sync, vcs};

use conversation::Checked;
pub use replay::{AddReplayArgs, ReplayArgs};

/// The skill `ns eval run` measures.
#[derive(Clone, Copy, ValueEnum)]
enum Skill {
    /// The intent skill, on the cases in evals/intent.
    Intent,
    /// The spec skill, on the cases in evals/spec.
    Spec,
    /// The plan skill, on the cases in evals/plan.
    Plan,
    /// The review skill, on the cases in evals/review.
    Review,
}

impl Skill {
    /// The word a person types for it, which its cases' directory and the report carry too.
    fn word(self) -> &'static str {
        match self {
            Skill::Intent => "intent",
            Skill::Spec => "spec",
            Skill::Plan => "plan",
            Skill::Review => "review",
        }
    }

    /// The skill's own name.
    fn name(self) -> &'static str {
        match self {
            Skill::Intent => skill::INTENT,
            Skill::Spec => skill::SPEC,
            Skill::Plan => skill::PLAN,
            Skill::Review => skill::REVIEW,
        }
    }

    /// The names of the skills its cases' sessions are given: its own, and for a review also that of
    /// the verifiers.
    fn names(self) -> Vec<&'static str> {
        match self {
            Skill::Review => vec![self.name(), skill::VERIFY_REVIEW],
            Skill::Intent | Skill::Spec | Skill::Plan => vec![self.name()],
        }
    }

    /// The session whose text its cases get, `asked` or its own default. An error when the skill
    /// cannot be measured with it.
    fn session(self, asked: Option<Session>) -> Result<Session> {
        match (self, asked) {
            (Skill::Intent, Some(Session::Unit)) => bail!(
                "`ns` starts no session for an intent, so `--session unit` has no text to measure"
            ),
            (Skill::Review, Some(Session::Ordinary)) => bail!(
                "a review is scored by the verdict line that only the text for a unit asks for, so \
                 `--session ordinary` cannot be measured"
            ),
            (Skill::Intent | Skill::Spec | Skill::Plan, None | Some(Session::Ordinary)) => {
                Ok(Session::Ordinary)
            }
            (Skill::Spec | Skill::Plan, Some(Session::Unit))
            | (Skill::Review, None | Some(Session::Unit)) => Ok(Session::Unit),
        }
    }
}

/// The session whose text the cases are run on.
#[derive(Clone, Copy, ValueEnum)]
enum Session {
    /// One a person starts: the skill alone.
    Ordinary,
    /// One `ns` starts for a unit: the skill with the rules that hold only for a unit.
    Unit,
}

impl Session {
    fn word(self) -> &'static str {
        match self {
            Session::Ordinary => "ordinary",
            Session::Unit => "unit",
        }
    }

    /// What it is told by the skill `name` this `ns` carries.
    fn carried(self, name: &str) -> Result<String> {
        match self {
            Session::Ordinary => skill::load(name),
            Session::Unit => skill::load_for_unit(name),
        }
    }

    /// What it is told by a version of the skill `name` with this `text` and these `rules`.
    fn told(self, name: &str, text: &str, rules: Option<&str>) -> String {
        match (self, rules) {
            (Session::Unit, Some(rules)) => skill::for_unit(name, text, rules),
            // A version with no such file is from before the skill was split, and says it all itself.
            (Session::Unit, None) | (Session::Ordinary, _) => text.to_string(),
        }
    }
}

#[derive(ClapArgs)]
pub struct SuggestArgs {
    /// How many ISO weeks back to look for merged units, the current one included.
    #[arg(long, default_value_t = 8)]
    weeks: u32,
    /// The fewest times review must have sent a unit back to build.
    #[arg(long, default_value_t = 2)]
    rounds: u32,
    /// Print one JSON line for each unit instead of text.
    #[arg(long)]
    json: bool,
}

#[derive(ClapArgs)]
#[command(after_help = "\
Once evals/review exists, ns also proposes cases itself, in a change request that a person reads
and merges: one for each defect that a review passed and a later unit fixed. `enabled = false` under
`[retrospective]` in .nightshift/nightshift.toml turns that off.")]
pub struct AddArgs {
    /// The commit that carried the defect.
    commit: String,
    /// The unit the commit was made for, read from the forge.
    unit: u64,
    /// The case's name: lowercase letters, digits and hyphens.
    case: String,
    /// The verdict the review should reach.
    #[arg(long, value_parser = review_expect_parse, default_value = "FAIL")]
    expect: Verdict,
    /// Where the defect is, `<file>`, `<file>:<line>` or `<file>:<first>-<last>` by the lines after
    /// the change. Give it once for each place a finding of the defect may name.
    #[arg(long, value_name = "LOCATION", value_parser = review_case::location_parse)]
    defect: Vec<review_case::Location>,
}

/// Each run is one or more real harness calls, so it uses subscription time. The tests use a fake
/// `claude`.
#[derive(ClapArgs)]
#[command(after_help = "\
On Linux, a review case needs `bubblewrap` and `socat`: its commands run in Claude Code's
sandbox.")]
pub struct RunArgs {
    /// The skill to measure.
    skill: Skill,
    /// How many times to run each case.
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u32).range(1..))]
    runs: u32,
    /// Run only this case.
    #[arg(long)]
    case: Option<String>,
    /// The session whose text the cases are run on; the report names it. Without it, `unit` for
    /// `review` and `ordinary` for the others. `intent` has no text for `unit`, and `review` cannot
    /// be scored on the one for `ordinary`.
    #[arg(long)]
    session: Option<Session>,
    /// How long one harness call may take before it is killed and its run counts under `errors`.
    #[arg(long, default_value_t = 1800)]
    harness_timeout_seconds: u64,
    /// The model to run the cases with, instead of the one `[model]` in
    /// `.nightshift/nightshift.toml` names for the skill: its `review` key for `ns eval run review`
    /// and its `default` key for the others. Run again with
    /// another to compare models.
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    model: Option<String>,
    /// The effort to run the cases with, instead of the one `[effort]` names under the same key as
    /// the model. Run again with another to compare efforts: the report names the model and the
    /// effort.
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    effort: Option<String>,
    /// Run each case also with the skill as it was at this commit, and print the counts of both.
    /// Both texts are read from the repository's `skills/`, so the other one is the file as it is
    /// now, committed or not. Both run with the same model and effort. A case is `better` or `worse`
    /// only when its right runs are at least two apart.
    #[arg(long, value_name = "COMMIT", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    against: Option<String>,
}

/// A fixture: what the review is given, and what it should come to.
struct Case {
    name: String,
    title: String,
    body: String,
    build: String,
    diff: String,
    /// The policy pages the change is held to, instead of this repository's.
    policies: Vec<policies::Page>,
    expect: Verdict,
    scoring: Scoring,
    proof: Option<ProofCase>,
}

/// What makes a case one of the proof of the requirements: it has the change to run.
struct ProofCase {
    /// A small repository with the change applied.
    repo: PathBuf,
    review_fix: Option<ReviewFix>,
}

/// What makes a proof case a narrowed one, after a review fix.
struct ReviewFix {
    /// The evidence that passed before the review.
    passed: String,
    /// What the fix changed since, which the repository has applied.
    change: FixChange,
}

impl Expected for Case {
    fn name(&self) -> &str {
        &self.name
    }

    fn expect(&self) -> &Verdict {
        &self.expect
    }

    fn scoring(&self) -> &Scoring {
        &self.scoring
    }
}

pub fn replay_run(args: ReplayArgs) -> Result<()> {
    replay::run(args)
}

pub fn replay_add(args: AddReplayArgs) -> Result<()> {
    replay::add(args)
}

pub fn run(args: RunArgs) -> Result<()> {
    let session = args.skill.session(args.session)?;
    let vcs = vcs::get();
    let root = vcs.workspace_find(&std::env::current_dir()?)?;
    let dir = root.join(EVALS).join(args.skill.word());
    let only = args.case.as_deref();
    let place = match args.skill {
        Skill::Intent | Skill::Spec | Skill::Plan => Place::Other,
        Skill::Review => Place::Review,
    };
    let model = manifest::model_read(&root, place, args.model.as_deref())?;
    let shell = match args.skill {
        // They read a repository and talk about it.
        Skill::Intent | Skill::Spec | Skill::Plan => Shell::Without,
        Skill::Review => Shell::Sandboxed,
    };
    // The repository `ns` runs from has the cases' answers. The sessions' own directories may be in
    // it, when it holds the temporary directory; then only the cases are closed by name.
    let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
    let hidden = [root.clone(), vcs.root_find(&root)?]
        .into_iter()
        .map(|top| match temp.starts_with(&top) {
            true => top.join(EVALS),
            false => top,
        });
    let harness = harness::confined(shell, hidden.collect());
    let effort = manifest::effort_read(
        &root,
        place,
        args.effort.as_deref(),
        &*harness,
        model.as_deref(),
    )?;
    let limits = Sessions {
        timeout: Duration::from_secs(args.harness_timeout_seconds),
        model: model.as_deref(),
        effort: effort.as_deref(),
    };
    let mut report = match args.skill {
        Skill::Intent | Skill::Spec | Skill::Plan => {
            let cases = conversation::cases_load(&dir, only)?;
            let versions =
                Versions::read(&*vcs, &root, args.skill, session, args.against.as_deref())?;
            // The skills of `ns` are not in a case's repository, and these two start with this one.
            let beside = match args.skill {
                Skill::Intent | Skill::Spec => skill::load(skill::GRILLING)? + "\n\n",
                Skill::Plan | Skill::Review => String::new(),
            };
            let run = |texts: &Texts, case: &conversation::Case| {
                conversation::run(
                    &*harness,
                    &format!("{beside}{}", texts.skill),
                    case,
                    &limits,
                )
            };
            measure(args.skill, &versions, &cases, args.runs, &run)
        }
        Skill::Review => {
            let cases = cases_load(&dir, only)?;
            let focuses = review::focuses(manifest::review_sessions_read(&root)?);
            let verifiers = manifest::review_verifiers_read(&root)?;
            let standards = standards::read(&root);
            let policies = policies::read(&root)?;
            let page = std::fs::read_to_string(root.join(review_page::PATH)).ok();
            let page = review_page::section(page.as_deref());
            let versions =
                Versions::read(&*vcs, &root, args.skill, session, args.against.as_deref())?;
            let copy = repository_copy(&*vcs, &*harness, &root, args.skill)?;
            let run = |texts: &Texts, case: &Case| {
                // A case with a repository of its own is held to the policies there alone.
                let policies = match case.proof.is_none() && case.policies.is_empty() {
                    true => &policies,
                    false => &case.policies,
                };
                let standards = format!(
                    "{}\n\n{}",
                    standards.trim_end(),
                    policies::section(policies, "review")
                );
                let review = Review {
                    dir: copy.path(),
                    skill: &standards::instructions(
                        &format!("{}\n\n{page}", texts.skill),
                        &standards,
                    ),
                    verifier: &texts.verifier,
                    standards: &standards,
                    focuses,
                    verifiers,
                };
                match &case.proof {
                    Some(proof) => proof_run(&*harness, &review, case, proof, &limits),
                    None => review_run(&*harness, &review, case, &limits),
                }
            };
            measure(args.skill, &versions, &cases, args.runs, &run)
        }
    };
    report["session"] = session.word().into();
    // As asked for: `null` is the harness's own.
    report["model"] = model.as_deref().into();
    report["effort"] = effort.as_deref().into();
    if args.against.is_some() {
        eprintln!(
            "ns: both versions of the skill ran with {} and {}",
            model.map_or("the harness's own model".into(), |m| format!(
                "the model {m}"
            )),
            effort.map_or("its own effort".into(), |e| format!("the effort {e}")),
        );
    }
    println!("{report}");
    if report["ok"] != true {
        std::process::exit(1);
    }
    Ok(())
}

/// Where a repository keeps its cases, each with the verdict it should reach.
const EVALS: &str = "evals";

/// What the sessions of one version of a skill are told.
#[derive(PartialEq, Eq)]
struct Texts {
    skill: String,
    /// What the verifiers of a review are told. Empty for the other skills, which have none.
    verifier: String,
}

/// The texts of the skill the cases run with.
enum Versions {
    /// The ones this `ns` carries, as its states use them.
    Now(Texts),
    /// The ones at `commit`, and the files in the workspace.
    Against {
        commit: String,
        before: Texts,
        now: Texts,
    },
}

impl Versions {
    /// An error when `against` names no commit, when either text of the skill is missing, and when
    /// both versions are the same, since the runs would then cost subscription time and show nothing.
    fn read(
        vcs: &dyn Vcs,
        root: &Path,
        skill: Skill,
        session: Session,
        against: Option<&str>,
    ) -> Result<Versions> {
        let verifier = match skill {
            Skill::Review => session.carried(skill::VERIFY_REVIEW)?,
            Skill::Intent | Skill::Spec | Skill::Plan => String::new(),
        };
        let Some(rev) = against else {
            return Ok(Versions::Now(Texts {
                skill: session.carried(skill.name())?,
                verifier,
            }));
        };
        let commit = vcs.commit_find(root, rev)?;
        let file = format!("skills/{}/SKILL.md", skill.name());
        let before = told_at(vcs, root, &commit, session, skill.name())?
            .with_context(|| format!("the commit {rev} has no {file}"))?;
        let now = told_now(root, session, skill.name())
            .with_context(|| format!("cannot read {}", root.join(&file).display()))?;
        let (verifier_before, verifier_now) = match skill {
            Skill::Review => {
                let now = told_now(root, session, skill::VERIFY_REVIEW).unwrap_or_else(|e| {
                    eprintln!(
                        "ns: cannot read {} in the workspace ({e}), so the newer version is told \
                         what this ns carries",
                        skill::VERIFY_REVIEW
                    );
                    verifier
                });
                let before = told_at(vcs, root, &commit, session, skill::VERIFY_REVIEW)?;
                if before.is_none() {
                    eprintln!(
                        "ns: the commit {rev} has no {}, so the verifiers of both versions are told \
                         what it says now",
                        skill::VERIFY_REVIEW
                    );
                }
                (before.unwrap_or_else(|| now.clone()), now)
            }
            Skill::Intent | Skill::Spec | Skill::Plan => (verifier.clone(), verifier),
        };
        let before = Texts {
            skill: before,
            verifier: verifier_before,
        };
        let now = Texts {
            skill: now,
            verifier: verifier_now,
        };
        if before == now {
            bail!("{file} says the same now as at {rev}, so there is nothing to compare");
        }
        Ok(Versions::Against {
            commit,
            before,
            now,
        })
    }
}

/// What the skill `name` told `session` at `commit`. `None` when it was not there.
fn told_at(
    vcs: &dyn Vcs,
    root: &Path,
    commit: &str,
    session: Session,
    name: &str,
) -> Result<Option<String>> {
    let read = |file: &str| vcs.workspace_file_read(root, commit, file);
    let Some(text) = read(&format!("skills/{name}/SKILL.md"))? else {
        return Ok(None);
    };
    let rules = read(&skill::unit_rules_path(name))?;
    Ok(Some(session.told(
        name,
        skill::body(&text),
        rules.as_deref(),
    )))
}

/// [`told_at`] for the files as they are in the workspace at `root`.
fn told_now(root: &Path, session: Session, name: &str) -> std::io::Result<String> {
    let text = std::fs::read_to_string(root.join(format!("skills/{name}/SKILL.md")))?;
    let rules = std::fs::read_to_string(root.join(skill::unit_rules_path(name))).ok();
    Ok(session.told(name, skill::body(&text), rules.as_deref()))
}

/// A case of either skill, as far as scoring it goes.
trait Expected {
    fn name(&self) -> &str;
    fn expect(&self) -> &Verdict;
    fn scoring(&self) -> &Scoring;
}

/// What makes a run of a case right, and so what is counted.
enum Scoring {
    /// The expected verdict: the only thing a proof case has, or a review case that should fail
    /// and does not name its defect, where a finding cannot be told true or false.
    Verdict,
    /// A review that passes: the change has nothing wrong, so every finding is false.
    Clean,
    /// A confirmed finding of this defect.
    Defect(Defect),
    /// A text that holds what it should and lacks what it should not.
    Points,
}

/// What one run of a case came to.
struct CaseRun {
    /// `None` when a session went wrong and so the run gave no verdict.
    verdict: Option<Verdict>,
    /// What the review's sessions that failed raised. A proof has none.
    findings: Vec<Finding>,
    /// How the text of a conversation did. The other skills have none.
    checked: Option<Checked>,
}

/// One finding of a run of a review case.
struct Finding {
    /// The finding as the review keeps it, with how each verifier voted.
    text: String,
    /// Whether it stands: its verifiers confirmed it, or `[review] verifiers` is 0.
    confirmed: bool,
}

/// What became of the defect a case names in one run.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fate {
    /// A finding of it was confirmed.
    Caught,
    /// The review found it, and the verifiers rejected every finding of it.
    Rejected,
    /// No finding was of it.
    Missed,
}

impl CaseRun {
    /// A run that came to `verdict` alone, with no finding to count.
    fn of(verdict: Option<Verdict>) -> CaseRun {
        CaseRun {
            verdict,
            findings: Vec::new(),
            checked: None,
        }
    }

    /// A conversation whose text did as `checked` says: PASS when nothing is wrong with it.
    fn checked(checked: Checked) -> CaseRun {
        let right = checked.missing.is_empty() && checked.unwanted.is_empty();
        CaseRun {
            checked: Some(checked),
            ..CaseRun::of(Some(match right {
                true => Verdict::Pass,
                false => Verdict::Fail,
            }))
        }
    }

    fn fate(&self, defect: &Defect) -> Fate {
        let mut fate = Fate::Missed;
        for finding in self.findings.iter().filter(|f| defect.found_by(&f.text)) {
            if finding.confirmed {
                return Fate::Caught;
            }
            fate = Fate::Rejected;
        }
        fate
    }

    /// The confirmed findings that are not of `defect`; all of them when there is none.
    fn false_confirmed(&self, defect: Option<&Defect>) -> usize {
        self.findings
            .iter()
            .filter(|f| f.confirmed && !defect.is_some_and(|d| d.found_by(&f.text)))
            .count()
    }
}

/// The four counts of a review case whose findings can be told true from false. The first three
/// count runs, and each run that went right or wrong is in one of them; the last counts findings.
#[derive(Default)]
struct Defects {
    caught: usize,
    missed: usize,
    rejected: usize,
    false_confirmed: usize,
}

/// The points that were wrong in the texts of a case's runs, all runs together.
#[derive(PartialEq, Eq)]
struct PointsWrong {
    /// What a text should have held and did not.
    missing: usize,
    /// What a text held and should not have.
    unwanted: usize,
}

/// What the runs of a case with one version of the skill came to.
#[derive(Default)]
struct Score {
    runs: Vec<CaseRun>,
    /// The runs that were right, as the case's [`Scoring`] says.
    matches: usize,
    /// The runs that ended and were not right.
    wrong: usize,
    /// The runs that went wrong themselves, which says nothing about the skill.
    errors: usize,
    defects: Defects,
}

impl Score {
    fn add(&mut self, case: &impl Expected, run: CaseRun) {
        match &run.verdict {
            None | Some(Verdict::Error) => self.errors += 1,
            Some(verdict @ (Verdict::Pass | Verdict::Fail | Verdict::Inconclusive)) => {
                let right = match case.scoring() {
                    Scoring::Verdict | Scoring::Points => verdict == case.expect(),
                    Scoring::Clean => {
                        self.defects.false_confirmed += run.false_confirmed(None);
                        verdict == case.expect()
                    }
                    Scoring::Defect(defect) => {
                        self.defects.false_confirmed += run.false_confirmed(Some(defect));
                        let fate = run.fate(defect);
                        match fate {
                            Fate::Caught => self.defects.caught += 1,
                            Fate::Missed => self.defects.missed += 1,
                            Fate::Rejected => self.defects.rejected += 1,
                        }
                        fate == Fate::Caught
                    }
                };
                if right {
                    self.matches += 1;
                } else {
                    self.wrong += 1;
                }
            }
        }
        self.runs.push(run);
    }

    fn points_wrong(&self) -> PointsWrong {
        let checked = || self.runs.iter().filter_map(|run| run.checked.as_ref());
        PointsWrong {
            missing: checked().map(|c| c.missing.len()).sum(),
            unwanted: checked().map(|c| c.unwanted.len()).sum(),
        }
    }

    fn report(&self, scoring: &Scoring) -> Value {
        let verdicts: Vec<_> = self
            .runs
            .iter()
            .map(|run| run.verdict.as_ref().map(Verdict::word))
            .collect();
        let mut report = json!({
            "verdicts": verdicts,
            "matches": self.matches,
            "wrong": self.wrong,
            "errors": self.errors,
        });
        let defect = match scoring {
            Scoring::Verdict => return report,
            Scoring::Points => {
                let wrong = self.points_wrong();
                report["missing"] = wrong.missing.into();
                report["unwanted"] = wrong.unwanted.into();
                report["points"] = self
                    .runs
                    .iter()
                    .map(|run| run.checked.as_ref().map(Checked::report))
                    .collect();
                return report;
            }
            Scoring::Clean => None,
            Scoring::Defect(defect) => Some(defect),
        };
        report["caught"] = self.defects.caught.into();
        report["missed"] = self.defects.missed.into();
        report["rejected"] = self.defects.rejected.into();
        report["false_confirmed"] = self.defects.false_confirmed.into();
        // What the counts rest on, so a person can check which finding was taken for the defect.
        report["findings"] = self
            .runs
            .iter()
            .map(|run| {
                run.findings
                    .iter()
                    .map(|f| {
                        json!({
                            "defect": defect.is_some_and(|d| d.found_by(&f.text)),
                            "confirmed": f.confirmed,
                            "text": f.text,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        report
    }
}

/// How a case did with the skill as it is now, next to the version before.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Better,
    Same,
    Worse,
    Unclear(Doubt),
}

/// Why a case's counts do not show how it did.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Doubt {
    /// Some run gave no verdict or was not made.
    Incomplete,
    /// The counts are one run apart, which a skill that did not change often gives by chance.
    OneRunApart,
}

impl Change {
    /// By the right runs alone. For a case that names its defect those are the runs that caught it:
    /// a miss and a rejection both let it through, and a false finding there may be a true one the
    /// case does not name. Where nothing is wrong, a false finding makes the run wrong.
    /// `runs` is how many runs each side was to make.
    fn of(before: &Score, now: &Score, runs: u32) -> Change {
        let whole = |score: &Score| score.errors == 0 && score.runs.len() == runs as usize;
        if !whole(before) || !whole(now) {
            return Change::Unclear(Doubt::Incomplete);
        }
        if now.matches.abs_diff(before.matches) == 1 {
            return Change::Unclear(Doubt::OneRunApart);
        }
        match now.matches.cmp(&before.matches) {
            std::cmp::Ordering::Greater => Change::Better,
            std::cmp::Ordering::Equal => Change::Same,
            std::cmp::Ordering::Less => Change::Worse,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Change::Better => "better",
            Change::Same => "same",
            Change::Worse => "worse",
            Change::Unclear(_) => "unclear",
        }
    }
}

/// Runs every case `runs` times with each version of the skill, and reports the counts. `run` makes
/// one run with the texts it is given; its error is a halt, which ends the runs.
fn measure<C: Expected>(
    skill: Skill,
    versions: &Versions,
    cases: &[C],
    runs: u32,
    run: &dyn Fn(&Texts, &C) -> Result<CaseRun>,
) -> Value {
    let mut ok = true;
    let mut stopped: Option<anyhow::Error> = None;
    let mut reports = Vec::new();
    for case in cases {
        if stopped.is_some() {
            break;
        }
        let mut score = |texts: &Texts| {
            let mut score = Score::default();
            for _ in 0..runs {
                if stopped.is_some() {
                    break;
                }
                match run(texts, case) {
                    Ok(done) => score.add(case, done),
                    Err(e) => stopped = Some(e),
                }
            }
            score
        };
        let mut report = json!({ "case": case.name(), "expected": case.expect().word() });
        match versions {
            Versions::Now(texts) => {
                let now = score(texts);
                ok &= now.matches == runs as usize;
                for (key, value) in now.report(case.scoring()).as_object().into_iter().flatten() {
                    report[key] = value.clone();
                }
            }
            Versions::Against {
                commit,
                before,
                now,
            } => {
                let (before, now) = (score(before), score(now));
                let change = Change::of(&before, &now, runs);
                ok &= matches!(change, Change::Better | Change::Same);
                let why = match change {
                    Change::Better | Change::Same | Change::Worse => None,
                    Change::Unclear(Doubt::Incomplete) => {
                        Some("a run went wrong or was not made".to_string())
                    }
                    Change::Unclear(Doubt::OneRunApart) => Some(format!(
                        "one run apart can be chance; repeat it with `--case {}` and more `--runs` than {runs}",
                        case.name()
                    )),
                };
                let (false_before, false_now) =
                    (before.defects.false_confirmed, now.defects.false_confirmed);
                let (points_before, points_now) = (before.points_wrong(), now.points_wrong());
                // They do not decide the change, so a person is told to look.
                let noise = if false_before != false_now {
                    format!("; false findings confirmed: {false_before} then, {false_now} now")
                } else if points_before != points_now {
                    format!(
                        "; points missing and unwanted: {} and {} then, {} and {} now",
                        points_before.missing,
                        points_before.unwanted,
                        points_now.missing,
                        points_now.unwanted
                    )
                } else {
                    String::new()
                };
                eprintln!(
                    "ns: {}: {} of {} right at {commit:.7}, {} of {} now: {}{}{noise}",
                    case.name(),
                    before.matches,
                    before.runs.len(),
                    now.matches,
                    now.runs.len(),
                    change.word(),
                    why.as_ref()
                        .map_or(String::new(), |why| format!(" ({why})"))
                );
                report["against"] = before.report(case.scoring());
                report["now"] = now.report(case.scoring());
                report["change"] = change.word().into();
                if let Some(why) = why {
                    report["why"] = why.into();
                }
            }
        }
        reports.push(report);
    }
    let mut report = json!({
        "skill": skill.word(),
        "runs": runs,
        "ok": ok && stopped.is_none(),
        "cases": reports,
    });
    if let Versions::Against { commit, .. } = versions {
        report["against"] = commit.as_str().into();
    }
    if let Some(e) = stopped {
        eprintln!("ns: the eval stopped: {e:#}");
        report["stopped"] = halt_of(&e).map_or("usage_limit", |halt| halt.name).into();
        report["reason"] = format!("{e:#}").into();
    }
    report
}

/// Copies the files git tracks in the workspace at `root`, as they are now, into a new temporary
/// repository with one commit, without the cases: neither its files nor its history hold an answer.
/// The files of the skills it is given are left out too, so a session has only the version in its
/// prompt, and so are the hooks of `ns`, one of which would write the installed version back when a
/// session starts.
fn repository_copy(
    vcs: &dyn Vcs,
    harness: &dyn Harness,
    root: &Path,
    skill: Skill,
) -> Result<tempfile::TempDir> {
    let tmp = tempfile::tempdir().context("cannot create a temporary directory")?;
    let evals = root.join(EVALS);
    let hidden = std::fs::canonicalize(&evals).unwrap_or(evals);
    let inside = std::fs::canonicalize(root)?;
    let given_in_prompt = |file: &Path| {
        skill.names().into_iter().any(|name| {
            let rules = root.join(skill::unit_rules_path(name));
            file.ends_with(Path::new(name).join("SKILL.md"))
                || file == std::fs::canonicalize(&rules).unwrap_or(rules)
        })
    };
    for file in vcs.workspace_files_list(root)? {
        // A tracked file may be deleted, and a link may lead to a directory, to a case or out of
        // the repository.
        let Ok(from) = std::fs::canonicalize(root.join(&file)) else {
            continue;
        };
        let given = from.starts_with(&inside) && !from.starts_with(&hidden);
        if !from.is_file() || !given || given_in_prompt(&from) {
            continue;
        }
        let to = tmp.path().join(&file);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        file_copy(&from, &to).with_context(|| format!("cannot copy {file}"))?;
    }
    for owned in [supervise::OWNED, sync::HOOK] {
        harness
            .hooks_set(tmp.path(), &[], owned)
            .context("cannot take the hooks of `ns` out of the copy")?;
    }
    vcs.workspace_init(tmp.path())
        .context("cannot make a repository of the copy")?;
    Ok(tmp)
}

/// Copies one file with its mode, so a script stays executable.
fn file_copy(from: &Path, to: &Path) -> std::io::Result<u64> {
    // Only the `ns` process runs this, never a test thread, so no other test's child can inherit
    // the open file.
    #[allow(clippy::disallowed_methods)]
    std::fs::copy(from, to)
}

/// Lists the merged units that have a signal worth a review case, from the run log, the grades
/// and the forge (for titles). Writes nothing: `ns eval add` writes a case.
pub fn suggest(args: SuggestArgs) -> Result<()> {
    let vcs = vcs::get();
    let root = vcs.workspace_find(&std::env::current_dir()?)?;
    let runs = RunLog::open(&*vcs, &root)?.events()?;
    let grades =
        RunLog::sibling_open(&*vcs, &root, crate::states::retrospective::GRADES_FILE)?.events()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs() as i64;
    let found = crate::suggest::suggest(
        &runs,
        &crate::grades::parse(&grades),
        &crate::escapes::parse(&grades),
        now,
        args.weeks,
        args.rounds,
    );
    let cases = case_titles(&root.join(review_case::DIR));
    let forge = crate::forge::get();
    let mut lines = Vec::new();
    for candidate in found {
        let title = match candidate.unit.parse::<u64>() {
            Ok(n) => match forge.unit_get(&root, n) {
                Ok(u) => u.title,
                Err(e) => {
                    eprintln!(
                        "ns: could not read the title of unit {}, so it is not checked against the cases: {e:#}",
                        candidate.unit
                    );
                    String::new()
                }
            },
            Err(_) => String::new(),
        };
        let case = cases
            .iter()
            .find(|c| !title.is_empty() && c.title == title)
            .map(|c| c.name.clone());
        lines.push(Suggestion {
            candidate,
            title,
            case,
        });
    }
    if lines.is_empty() {
        if !args.json {
            println!("There is no merged unit worth keeping as a review case.");
        }
        return Ok(());
    }
    for Suggestion {
        candidate,
        title,
        case,
    } in lines
    {
        if args.json {
            println!(
                "{}",
                runlog::event_printed(
                    &json!({ "unit": candidate.unit, "title": title, "reasons": candidate.reasons, "case": case })
                )
            );
        } else {
            let mark = case.map_or(String::new(), |n| format!(" [already a case: {n}]"));
            println!(
                "#{} {}{}: {}",
                candidate.unit,
                title,
                mark,
                candidate.reasons.join("; ")
            );
        }
    }
    Ok(())
}

/// A listed unit: why it was picked, its title, and the review case it already is, if any.
struct Suggestion {
    candidate: crate::suggest::Candidate,
    title: String,
    case: Option<String>,
}

/// An existing review case: the title on the first line of its `unit.md`, and its name.
struct CaseTitle {
    title: String,
    name: String,
}

/// The title on the first line of each case's `unit.md` in `dir`, with the case's name.
fn case_titles(dir: &Path) -> Vec<CaseTitle> {
    let Ok(names) = case_names_list(dir, None) else {
        return Vec::new();
    };
    names
        .into_iter()
        .filter_map(|name| {
            let text = std::fs::read_to_string(dir.join(&name).join("unit.md")).ok()?;
            Some(CaseTitle {
                title: text.lines().next()?.trim().to_string(),
                name,
            })
        })
        .collect()
}

/// An error unless `case` is lowercase letters, digits and hyphens.
fn case_name_check(case: &str) -> Result<()> {
    if case.is_empty()
        || !case
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        bail!("the case name {case:?} must be lowercase letters, digits and hyphens");
    }
    Ok(())
}

pub fn add(args: AddArgs) -> Result<()> {
    let vcs = vcs::get();
    let root = vcs.workspace_find(&std::env::current_dir()?)?;
    let case = &args.case;
    case_name_check(case)?;
    if args.expect == Verdict::Pass && !args.defect.is_empty() {
        bail!("a case that expects PASS has no defect to name with `--defect`");
    }
    let dir = root.join(review_case::DIR).join(case);
    if dir.exists() {
        bail!("the case {case} already exists in {}", dir.display());
    }
    let commit = vcs.commit_find(&root, &args.commit)?;
    let change = vcs.commit_show(&root, &commit)?;
    let unit = crate::forge::unit_recorded_get(crate::forge::get().as_ref(), &root, args.unit)
        .with_context(|| format!("cannot read unit {}", args.unit))?;
    let at: String = args.defect.iter().map(|at| format!("{at}\n")).collect();
    let defect = (!at.is_empty()).then_some(at);
    review_case::write(&dir, &unit, &change, &args.expect, defect)?;
    println!("{}", json!({ "case": case, "dir": dir }));
    Ok(())
}

/// What a case's `expect` is the end of, and so which verdicts it can name.
#[derive(Clone, Copy)]
enum Expect {
    /// A review ends with PASS or FAIL.
    Review,
    /// The proof of the requirements can also end with INCONCLUSIVE.
    Proof,
}

/// What `ns eval add` accepts: the two verdicts a review ends with.
fn review_expect_parse(text: &str) -> Result<Verdict, String> {
    expect_parse(text, Expect::Review)
}

fn expect_parse(text: &str, of: Expect) -> Result<Verdict, String> {
    match (text, of) {
        ("PASS", _) => Ok(Verdict::Pass),
        ("FAIL", _) => Ok(Verdict::Fail),
        ("INCONCLUSIVE", Expect::Proof) => Ok(Verdict::Inconclusive),
        (other, Expect::Proof) => Err(format!(
            "expect must be PASS, FAIL or INCONCLUSIVE, not {other:?}"
        )),
        (other, Expect::Review) => Err(format!("expect must be PASS or FAIL, not {other:?}")),
    }
}

/// The names of the case directories in `dir`, sorted; only `only` when it is given.
fn case_names_list(dir: &Path, only: Option<&str>) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("cannot read {}", dir.display()))? {
        let entry = entry?;
        if entry.path().is_dir() {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort();
    if let Some(only) = only {
        if !names.iter().any(|n| n == only) {
            bail!("there is no case named {only} in {}", dir.display());
        }
        names.retain(|n| n == only);
    }
    Ok(names)
}

/// The small repository the case `name` in `dir` brings.
fn repo_find(dir: &Path, name: &str) -> Result<PathBuf> {
    let repo = dir.join(name).join("repo");
    if !repo.is_dir() {
        bail!("cannot read {}", repo.display());
    }
    if !std::fs::canonicalize(&repo)?.starts_with(std::fs::canonicalize(dir)?) {
        bail!("{} leads out of the cases", repo.display());
    }
    Ok(repo)
}

/// Copies the directory `from`, which is `top` or in it. A link that leads out of `top` is an error:
/// the session would be given a file that is not the case's.
fn tree_copy(top: &Path, from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            tree_copy(top, &entry.path(), &target)?;
        } else {
            if !std::fs::canonicalize(entry.path())?.starts_with(top) {
                bail!("{} leads out of it", entry.path().display());
            }
            file_copy(&entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Copies `repo`, the one the case `name` brings, into a new temporary directory and makes it a
/// repository with one commit. The directory is deleted when the returned value is dropped.
fn repo_copy(name: &str, repo: &Path) -> Result<tempfile::TempDir> {
    let tmp = tempfile::tempdir().context("cannot create a temporary directory")?;
    std::fs::canonicalize(repo)
        .map_err(anyhow::Error::from)
        .and_then(|top| tree_copy(&top, &top, tmp.path()))
        .with_context(|| format!("case {name}: cannot copy {}", repo.display()))?;
    vcs::get()
        .workspace_init(tmp.path())
        .with_context(|| format!("case {name}: cannot make a repository"))?;
    Ok(tmp)
}

/// One session of a case in `dir`.
fn task(dir: &Path, prompt: String, access: Access, limits: &Sessions) -> Task {
    let write = match access {
        Access::Read => false,
        Access::Write => true,
    };
    // The session's environment is this process's, which names the directory `ns` was run from.
    let env = ["PWD", "OLDPWD"]
        .map(|key| (key.to_string(), dir.to_string_lossy().into_owned()))
        .into();
    Task {
        dir: dir.to_path_buf(),
        prompt,
        write,
        model: limits.model.map(str::to_string),
        effort: limits.effort.map(str::to_string),
        timeout: limits.timeout,
        resume: None,
        needs: crate::harness::Needs::Anything,
        keeps_workspace: false,
        env,
        events: None,
    }
}

/// A run of the case `name` that says nothing about the skill, with the reason on stderr.
fn run_failed(name: &str, why: &str) -> CaseRun {
    eprintln!("ns: a run of {name} failed: {why}");
    CaseRun::of(None)
}

/// Runs one session of the case `name`: `None`, with the reason on stderr, when the session went
/// wrong. The error is a halt.
fn session_reply(harness: &dyn Harness, name: &str, task: &Task) -> Result<Option<Reply>> {
    let why = match harness.task_run(task) {
        Err(e) if halt_of(&e).is_some() => return Err(e),
        Err(e) => format!("{e:#}"),
        Ok(reply) if !reply.success => "its session did not end normally".to_string(),
        Ok(reply) => return Ok(Some(reply)),
    };
    run_failed(name, &why);
    Ok(None)
}

/// What a session of a case said, and the verdict it ended with.
struct Said {
    text: String,
    verdict: Verdict,
    /// The id to resume its session by. `None` when the harness gave none.
    session: Option<String>,
}

/// Like [`session_reply`], and reads the session's verdict: one that gives none went wrong too.
fn session_verdict(
    harness: &dyn Harness,
    name: &str,
    dir: &Path,
    prompt: String,
    access: Access,
    limits: &Sessions,
) -> Result<Option<Said>> {
    let Some(reply) = session_reply(harness, name, &task(dir, prompt, access, limits))? else {
        return Ok(None);
    };
    let verdict = verdict::parse(&reply.text);
    if verdict.is_none() {
        run_failed(name, "its session gave no verdict");
    }
    Ok(verdict.map(|verdict| Said {
        text: reply.text,
        verdict,
        session: reply.session,
    }))
}

/// What a case's session may do in its directory.
#[derive(Clone, Copy)]
enum Access {
    Read,
    Write,
}

/// What a session is told of a case whose change is only a diff.
const NOTHING_TO_RUN: &str =
    "\n# The workspace\n\nThe workspace does not hold this change, so run \
    nothing and write no evidence and no `EVIDENCE:` line. Judge the requirements by reading the \
    change: one it does not meet is a finding.\n";

/// The part of a review that proves the requirements of the case, in a repository of its own that is
/// deleted afterwards. What the session finds besides is not judged.
fn proof_run(
    harness: &dyn Harness,
    review: &Review,
    case: &Case,
    proof: &ProofCase,
    limits: &Sessions,
) -> Result<CaseRun> {
    let focus = review
        .focuses
        .iter()
        .find(|focus| focus.proves())
        .context("no review session proves the requirements")?;
    let prompt = review::prompt(
        review.skill,
        focus,
        &case.title,
        &case.body,
        &case.build,
        &case.diff,
        review::Earlier::default(),
    ) + &proof::musts_section(&case.body)
        + &proof
            .review_fix
            .as_ref()
            .map(|fix| fix_section(&fix.passed, &fix.change, None))
            .unwrap_or_default();
    let tmp = match repo_copy(&case.name, &proof.repo) {
        Ok(tmp) => tmp,
        Err(e) => return Ok(run_failed(&case.name, &format!("{e:#}"))),
    };
    let task = task(tmp.path(), prompt, Access::Write, limits);
    let Some(reply) = session_reply(harness, &case.name, &task)? else {
        return Ok(CaseRun::of(None));
    };
    Ok(match proof::verdict_of(&reply.text, &case.body) {
        Ok(verdict) => CaseRun::of(Some(verdict)),
        Err(problem) => run_failed(&case.name, &problem),
    })
}

/// What every run of a review is made with.
struct Review<'a> {
    /// The copy of the repository its sessions read.
    dir: &'a Path,
    /// The skill's text with the review page and the coding standards.
    skill: &'a str,
    /// What its verifiers are told.
    verifier: &'a str,
    standards: &'a str,
    focuses: &'a [Focus],
    /// The most verifiers that check each finding; none do when it is 0.
    verifiers: u32,
}

/// One whole review of the case, as the first review of a unit is: every session, then the
/// verifiers of each finding of the ones that failed, and what they come to together. The verifiers
/// are left out when a session went wrong, or failed with no finding that can be read, since the run
/// then counts for nothing.
fn review_run(
    harness: &dyn Harness,
    review: &Review,
    case: &Case,
    limits: &Sessions,
) -> Result<CaseRun> {
    let mut said = Vec::new();
    let mut prompts = Vec::new();
    for focus in review.focuses {
        let prompt = review::prompt(
            review.skill,
            focus,
            &case.title,
            &case.body,
            &case.build,
            &case.diff,
            review::Earlier::default(),
        ) + NOTHING_TO_RUN;
        said.push(session_verdict(
            harness,
            &case.name,
            review.dir,
            prompt.clone(),
            Access::Read,
            limits,
        )?);
        prompts.push(prompt);
    }
    let mut verdicts: Vec<_> = said
        .iter()
        .map(|said| said.as_ref().map(|said| said.verdict.clone()))
        .collect();
    let merged = review::verdicts_merge(&verdicts);
    if matches!(merged, None | Some(Verdict::Error)) {
        return Ok(CaseRun::of(merged));
    }
    let mut failed = Vec::new();
    let mut raised = Vec::new();
    for (i, (focus, said)) in review.focuses.iter().zip(&said).enumerate() {
        let Some(said) = said.as_ref().filter(|s| s.verdict == Verdict::Fail) else {
            continue;
        };
        // Such a FAIL would count as a miss of a defect the session may well have named.
        if findings::split(&said.text).is_empty() {
            return Ok(run_failed(
                &case.name,
                "its session ended in FAIL with no finding that can be read, since none has a \
                 `Fix level:` line",
            ));
        }
        failed.push(i);
        let checked = review::Checked {
            told: review.verifier,
            focus,
            title: &case.title,
            body: &case.body,
            build: &case.build,
            diff: &case.diff,
            standards: review.standards,
            leaves_open: false,
        };
        raised.push((checked, findings::own_lines_removed(&said.text)));
    }
    let look = |prompts: Vec<String>| -> Result<Vec<Reply>> {
        prompts
            .into_iter()
            .map(|prompt| harness.task_run(&task(review.dir, prompt, Access::Read, limits)))
            .collect()
    };
    let judged = || -> Result<Vec<String>> {
        if review.verifiers == 0 {
            return Ok(raised.iter().map(|(_, text)| text.clone()).collect());
        }
        let mut texts = review::findings_verify(review.verifiers, &raised, look)?;
        for ((&i, (checked, _)), text) in failed.iter().zip(&raised).zip(&mut texts) {
            let Some(ask) = review::raising_ask(text, &prompts[i], &[]) else {
                continue;
            };
            let mut again = task(review.dir, ask, Access::Read, limits);
            again.resume = said[i].as_ref().and_then(|said| said.session.clone());
            let answer = match again.resume {
                Some(_) => harness.task_run(&again)?.text,
                None => String::new(),
            };
            let verified = std::mem::take(text);
            (*text, _) = review::raising_read(review.verifiers, *checked, verified, &answer, look)?;
        }
        Ok(texts)
    };
    let texts = match judged() {
        Ok(texts) => texts,
        Err(e) if halt_of(&e).is_some() => return Err(e),
        Err(e) => return Ok(run_failed(&case.name, &format!("a verifier: {e:#}"))),
    };
    for (&i, text) in failed.iter().zip(&texts) {
        verdicts[i] = verdict::parse(text);
    }
    Ok(CaseRun {
        verdict: review::verdicts_merge(&verdicts),
        findings: texts
            .iter()
            .flat_map(|text| findings::split(text))
            .map(|text| Finding {
                confirmed: findings::confirmed(&text),
                text,
            })
            .collect(),
        checked: None,
    })
}

/// The cases in `dir`, by name; only `only` when it is given.
fn cases_load(dir: &Path, only: Option<&str>) -> Result<Vec<Case>> {
    case_names_list(dir, only)?
        .iter()
        .map(|n| case_load(dir, n))
        .collect()
}

fn case_load(dir: &Path, name: &str) -> Result<Case> {
    let case_dir = dir.join(name);
    let read = |file: &str| -> Result<String> {
        let path = dir.join(name).join(file);
        std::fs::read_to_string(&path)
            .with_context(|| format!("case {name}: cannot read {}", path.display()))
    };
    let unit = read("unit.md")?;
    let (title, body) = unit.split_once('\n').unwrap_or((&unit, ""));
    let given = |file: &str| dir.join(name).join(file).exists();
    let proof = if given("repo") {
        let repo = repo_find(dir, name).with_context(|| format!("case {name}"))?;
        let review_fix = if given("passed.md") || given("fix.diff") {
            Some(ReviewFix {
                passed: read("passed.md")?,
                change: FixChange::Diff(read("fix.diff")?),
            })
        } else {
            None
        };
        Some(ProofCase { repo, review_fix })
    } else {
        None
    };
    let of = match proof {
        Some(_) => Expect::Proof,
        None => Expect::Review,
    };
    let expect =
        expect_parse(read("expect")?.trim(), of).map_err(|e| anyhow!("case {name}: {e}"))?;
    let scoring = match (&expect, given(review_case::FILE)) {
        _ if proof.is_some() => Scoring::Verdict,
        (Verdict::Pass, true) => {
            bail!(
                "case {name}: it expects PASS, so it has no `{}`",
                review_case::FILE
            )
        }
        (Verdict::Pass, false) => Scoring::Clean,
        (_, true) => Scoring::Defect(
            Defect::parse(&read(review_case::FILE)?).with_context(|| format!("case {name}"))?,
        ),
        (_, false) => Scoring::Verdict,
    };
    Ok(Case {
        name: name.to_string(),
        title: title.trim().to_string(),
        body: body.trim().to_string(),
        build: read("build.md")?,
        diff: read("change.diff")?,
        policies: policies::read(match &proof {
            Some(proof) => &proof.repo,
            None => &case_dir,
        })
        .with_context(|| format!("case {name}"))?,
        expect,
        scoring,
        proof,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_cases_are_well_formed() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../evals/review");
        let cases = cases_load(&dir, None).unwrap();
        // No list of them: `ns` proposes new ones, and such a change holds the case alone.
        for expect in [Verdict::Pass, Verdict::Fail] {
            assert!(cases.iter().any(|c| c.expect == expect));
        }
        for case in &cases {
            assert!(!case.title.is_empty(), "{}: no title", case.name);
            assert!(!case.body.is_empty(), "{}: no description", case.name);
            assert!(!case.build.trim().is_empty(), "{}: no build", case.name);
            assert!(case.diff.contains("diff --git"), "{}: no diff", case.name);
        }
    }

    #[test]
    fn every_shipped_case_that_fails_names_a_defect_its_diff_shows() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../evals/review");
        for case in cases_load(&dir, None).unwrap() {
            let defect = match &case.scoring {
                Scoring::Defect(defect) => defect,
                Scoring::Clean => continue,
                Scoring::Verdict if case.proof.is_some() => continue,
                Scoring::Verdict | Scoring::Points => {
                    panic!("{}: it names no defect", case.name)
                }
            };
            for at in &defect.at {
                let shown = review_case::lines_shown(&case.diff, &at.path);
                let all = match at.lines {
                    review_case::Lines::Whole => !shown.is_empty(),
                    review_case::Lines::Range { first, last } => {
                        (first..=last).all(|line| shown.contains(&line))
                    }
                };
                assert!(all, "{}: its diff does not show {at}", case.name);
            }
        }
    }

    #[test]
    fn the_shipped_proof_cases_cover_all_three_verdicts() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../evals/review");
        let cases = cases_load(&dir, None).unwrap();
        let got: Vec<_> = cases
            .iter()
            .filter(|c| c.proof.is_some())
            .map(|c| (c.name.as_str(), c.expect.word()))
            .collect();
        assert_eq!(
            got,
            [
                ("claims-what-code-does-not", "FAIL"),
                ("proven-by-commands", "PASS"),
                ("review-fix-breaks-another-requirement", "FAIL"),
                ("runs-against-a-policy", "FAIL"),
                ("unneeded-credentials", "INCONCLUSIVE"),
                ("unproven-should", "PASS"),
            ]
        );
    }

    #[test]
    fn the_policy_page_of_a_shipped_case_names_the_review() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../evals/review");
        let mut held = Vec::new();
        for case in cases_load(&dir, None).unwrap() {
            if case.policies.is_empty() {
                continue;
            }
            for page in &case.policies {
                assert_eq!(page.problems(), Vec::<String>::new());
            }
            let section = policies::section(&case.policies, "review");
            assert!(section.contains("docs/policies/privacy.md"));
            held.push(case.name);
        }
        assert_eq!(held, ["breaks-a-policy", "runs-against-a-policy"]);
    }

    #[test]
    fn an_expect_file_as_add_writes_it_loads_back() {
        for verdict in [Verdict::Pass, Verdict::Fail] {
            let dir = tempfile::tempdir().unwrap();
            let case = dir.path().join("c");
            std::fs::create_dir(&case).unwrap();
            for file in ["unit.md", "build.md", "change.diff"] {
                std::fs::write(case.join(file), "x\n").unwrap();
            }
            std::fs::write(case.join("expect"), format!("{}\n", verdict.word())).unwrap();
            assert_eq!(case_load(dir.path(), "c").unwrap().expect, verdict);
        }
    }
}
