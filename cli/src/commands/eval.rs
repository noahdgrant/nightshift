mod case;
mod files;
mod points;
mod replay;
mod runs;
mod score;

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context as _, Result};
use clap::builder::NonEmptyStringValueParser;
use clap::Args as ClapArgs;
use serde::Serialize;
use serde_json::{json, Value};

use crate::harness::{halt_of, Given, Harness, Sessions};
use crate::manifest::{self, Place};
use crate::vcs::Vcs;
use crate::{harness, improve, os, skill, vcs};

use case::Case;
use files::Laid;
use points::Point;
pub use replay::{AddReplayArgs, ReplayArgs};
use runs::{Bench, Subject, Version};
use score::{points_told, Change, Score};

const EVALS: &str = "evals";
/// Of the cases of `ns eval replay`, which are no eval.
const REPLAY: &str = "replay";

#[derive(ClapArgs)]
#[command(after_long_help = include_str!("eval/help.md"))]
pub struct RunArgs {
    /// The directory in evals/, which has the name of the skill it measures, or any name when it
    /// holds a `command`.
    name: String,
    /// How many times to run each case.
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u32).range(1..))]
    runs: u32,
    /// Run only this case.
    #[arg(long)]
    case: Option<String>,
    /// How long one session, one command or one `check` may take before it is killed and its run
    /// counts under `errors`.
    #[arg(long, default_value_t = 1800)]
    harness_timeout_seconds: u64,
    /// The model to run a skill with, instead of the one `[model]` in `.nightshift/nightshift.toml`
    /// names under `default`. A command picks its own model.
    #[arg(long, value_parser = NonEmptyStringValueParser::new())]
    model: Option<String>,
    /// The effort to run a skill with, instead of the one `[effort]` names under `default`.
    #[arg(long, value_parser = NonEmptyStringValueParser::new())]
    effort: Option<String>,
    /// The model that answers the questions of a case, instead of the one the skill runs with or,
    /// for a command, the one `[model]` names under `default`.
    #[arg(long, value_parser = NonEmptyStringValueParser::new())]
    judge_model: Option<String>,
    /// Run each case also with the project as it was at this commit, and print the counts of both.
    /// The other one is the project as its files are now, committed or not. The cases are those of
    /// now for both. The long help says when a case is `better` or `worse`.
    #[arg(long, value_name = "COMMIT", value_parser = NonEmptyStringValueParser::new())]
    against: Option<String>,
}

pub fn replay_run(args: ReplayArgs) -> Result<()> {
    replay::run(args)
}

pub fn replay_add(args: AddReplayArgs) -> Result<()> {
    replay::add(args)
}

pub fn run(args: RunArgs) -> Result<()> {
    let vcs = vcs::get();
    let root = vcs.workspace_find(&std::env::current_dir()?)?;
    let hidden = hidden_list(&*vcs, &root)?;
    let harness = harness::confined(Given::ShellAndSkills, hidden.clone());
    let judge = harness::confined(Given::FilesOnly, hidden);
    let dir = root.join(EVALS).join(&args.name);
    let subject = subject_find(&root, harness.skills_dir(), &args.name)?;
    let kind = match &subject {
        Subject::Skill(_) => "skill",
        Subject::Command(_) => "command",
    };
    if matches!(subject, Subject::Command(_)) && (args.model.is_some() || args.effort.is_some()) {
        bail!(
            "`--model` and `--effort` are for a skill: evals/{} measures a command, which picks its \
             own model. `--judge-model` names the one that answers the questions of the cases",
            args.name
        );
    }
    let cases = case::cases_load(&*vcs, &root, &dir, args.case.as_deref())?;
    if matches!(subject, Subject::Command(_)) {
        if let Some(case) = cases
            .iter()
            .find(|c| matches!(c.talks, case::Talks::With(_)))
        {
            bail!(
                "case {}: it has `answers`, and a command has nobody to answer",
                case.name
            );
        }
    }
    let model = manifest::model_read(&root, Place::Other, args.model.as_deref())?;
    let effort = manifest::effort_read(
        &root,
        Place::Other,
        args.effort.as_deref(),
        &*harness,
        model.as_deref(),
    )?;
    let is_asked = cases
        .iter()
        .flat_map(|case| &case.points)
        .any(Point::is_asked);
    if args.judge_model.is_some() && !is_asked {
        eprintln!("ns: no case asks a question, so `--judge-model` changes nothing");
    }
    let judge_model = args.judge_model.or_else(|| model.clone());
    let timeout = Duration::from_secs(args.harness_timeout_seconds);
    let versions = Versions::read(&*vcs, &*harness, &root, &args.name, &subject, args.against)?;

    let sessions: usize = cases
        .iter()
        .map(|case| runs::sessions_max(&subject, case))
        .sum::<usize>()
        .saturating_mul(args.runs as usize)
        .saturating_mul(versions.count());
    let more = match &subject {
        Subject::Skill(_) => {
            ". A session makes as many model calls as its work needs, and can start agents"
        }
        Subject::Command(_) => ". What the command itself calls is not in this number",
    };
    eprintln!("ns: this starts or resumes a session at most {sessions} times{more}");

    let bench = Bench {
        vcs: &*vcs,
        os: &*os::get(),
        harness: &*harness,
        judge: &*judge,
        root: &root,
        subject: &subject,
        limits: Sessions {
            timeout,
            model: model.as_deref(),
            effort: effort.as_deref(),
        },
        judge_limits: Sessions {
            timeout,
            model: judge_model.as_deref(),
            // Another model may not have it.
            effort: effort.as_deref().filter(|_| judge_model == model),
        },
    };
    let measured = measure(&bench, &versions, &cases, args.runs);
    let ok = measured.ok;
    let (model, effort) = match subject {
        Subject::Skill(_) => (model, effort),
        Subject::Command(_) => (None, None),
    };
    let report = json!(Report {
        name: args.name,
        kind,
        runs: args.runs,
        model,
        effort,
        judge_model: judge_model.filter(|_| is_asked),
        measured,
    });
    println!("{report}");
    if !ok {
        std::process::exit(1);
    }
    Ok(())
}

/// Each workspace of the project has the answers of the cases. The copies the runs work in may be
/// in it, when it holds the temporary directory; then only the cases are closed by name.
fn hidden_list(vcs: &dyn Vcs, root: &Path) -> Result<Vec<PathBuf>> {
    let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
    let mut tops = vcs.workspaces_list(root)?;
    tops.push(root.to_path_buf());
    let hidden = tops.into_iter().map(|top| {
        if temp.starts_with(&top) {
            top.join(EVALS)
        } else {
            top
        }
    });
    Ok(hidden.collect())
}

fn subject_find(root: &Path, skills_dir: &str, name: &str) -> Result<Subject> {
    let evals = root.join(EVALS);
    let dir = evals.join(name);
    if !improve::is_word(name) || name == REPLAY || !dir.is_dir() {
        let mut names = case_names_list(&evals, None).unwrap_or_default();
        names.retain(|name| name != REPLAY);
        let there = if names.is_empty() {
            "there is none".to_string()
        } else {
            format!("there are {}", names.join(", "))
        };
        bail!(
            "there is no eval named {name}. Its cases would be in {}, and {there}. \
             `ns eval run --help` says how to write one",
            dir.display()
        );
    }
    let skill = files::skill_find(root, skills_dir, name);
    let command = dir.join("command");
    match (skill, command.exists()) {
        (Some(skill), true) => bail!(
            "evals/{name} has a `command`, and {} is a skill of the same name: rename the eval, or \
             delete `command` to measure the skill",
            skill.display()
        ),
        (Some(_), false) => Ok(Subject::Skill(name.to_string())),
        (None, true) => {
            let text = std::fs::read_to_string(&command)
                .with_context(|| format!("cannot read {}", command.display()))?;
            let command =
                case::command_parse(&text).with_context(|| format!("evals/{name}/command"))?;
            Ok(Subject::Command(command))
        }
        (None, false) => {
            let skills = files::skills_list(root, skills_dir);
            let there = if skills.is_empty() {
                "no skill".to_string()
            } else {
                skills.join(", ")
            };
            bail!(
                "evals/{name} has no `command`, and the project has no skill named {name}: skills/ \
                 and {skills_dir}/ have {there}"
            )
        }
    }
}

/// Whether `ns` put the skill there and git ignores it, so that a commit that lacks it says nothing of its text.
fn skill_is_synced(vcs: &dyn Vcs, root: &Path, skills_dir: &str, skill: &str) -> Result<bool> {
    let Some(file) = files::skill_find(root, skills_dir, skill) else {
        return Ok(false);
    };
    let is_ours = skill::embedded().iter().any(|(name, _)| *name == skill);
    Ok(is_ours && file.starts_with(skills_dir) && vcs.path_is_ignored(root, &root.join(file))?)
}

fn skill_check(harness: &dyn Harness, project: &Path, skill: &str) -> Result<()> {
    let Some(file) = files::skill_find(project, harness.skills_dir(), skill) else {
        return Ok(());
    };
    let text = std::fs::read_to_string(project.join(&file))
        .with_context(|| format!("cannot read {}", file.display()))?;
    if let Some(why) = harness.skill_refusal(&text) {
        bail!("the skill {skill} cannot be measured: {why}");
    }
    Ok(())
}

enum Versions {
    Now(Version),
    Against {
        commit: String,
        before: Version,
        now: Version,
        /// The measured skill, when the commit lacks it and both sides get it as it is now.
        not_compared: Option<String>,
        _checkout: tempfile::TempDir,
    },
}

impl Versions {
    fn count(&self) -> usize {
        match self {
            Versions::Now(_) => 1,
            Versions::Against { .. } => 2,
        }
    }

    fn read(
        vcs: &dyn Vcs,
        harness: &dyn Harness,
        root: &Path,
        name: &str,
        subject: &Subject,
        against: Option<String>,
    ) -> Result<Versions> {
        let list = root.join(EVALS).join(name).join("from-project");
        let named = if list.exists() {
            std::fs::read_to_string(&list)
                .with_context(|| format!("cannot read {}", list.display()))?
        } else {
            String::new()
        };
        let read = |project: &Path| -> Result<Laid> {
            let mut laid = Laid::default();
            if let Subject::Skill(skill) = subject {
                laid.skills_add(project, harness.skills_dir(), skill)?;
                skill_check(harness, project, skill)?;
            }
            laid.named_add(project, &named)
                .with_context(|| format!("evals/{name}/from-project"))?;
            Ok(laid)
        };
        let laid = read(root)?;
        if let Some(missing) = laid.missing_list().first() {
            bail!(
                "evals/{name}/from-project names {}, which the project does not have",
                missing.display()
            );
        }
        let now = Version {
            laid,
            project: root.to_path_buf(),
        };
        let Some(rev) = against else {
            return Ok(Versions::Now(now));
        };
        let commit = vcs.commit_find(root, &rev)?;
        let checkout = tempfile::tempdir().context("cannot create a temporary directory")?;
        vcs.commit_files_write(root, &commit, checkout.path())?;
        let mut laid = read(checkout.path()).with_context(|| format!("at {rev}"))?;
        for missing in laid.missing_list() {
            eprintln!(
                "ns: the commit {rev} has no {}, so its runs go without it",
                missing.display()
            );
        }
        let mut filled_skill = None;
        let is_same = match subject {
            Subject::Skill(skill) => {
                let skills_dir = harness.skills_dir();
                if files::skill_find(checkout.path(), skills_dir, skill).is_none() {
                    if !skill_is_synced(vcs, root, skills_dir, skill)? {
                        bail!(
                            "the commit {rev} has no skill {skill}, so there is nothing to compare"
                        );
                    }
                    filled_skill = Some(skill);
                }
                let mut filled = laid.skills_fill(&now.laid, skills_dir);
                filled.retain(|name| name != skill);
                if !filled.is_empty() {
                    eprintln!(
                        "ns: the commit {rev} has no {}, so its runs get it as it is now",
                        filled.join(", ")
                    );
                }
                // It has the answers of the cases, and what the runs need of it is read.
                files::remove(checkout.path())?;
                laid == now.laid
            }
            Subject::Command(_) => {
                vcs.commit_snapshot(root, &commit)? == vcs.workspace_snapshot(root)?
            }
        };
        if is_same {
            let what = match subject {
                Subject::Skill(skill) => format!("the files a run of {skill} gets"),
                Subject::Command(_) => "the files of the project".to_string(),
            };
            let why = filled_skill.map_or(String::new(), |skill| {
                format!(
                    ". The commit lacks {skill}, which ns put there and git ignores, so both sides \
                     get it as it is now"
                )
            });
            bail!("{what} are the same now as at {rev}, so there is nothing to compare{why}");
        }
        if let Some(skill) = filled_skill {
            eprintln!("ns: {skill} itself is not compared: both sides get it as it is now");
        }
        Ok(Versions::Against {
            commit,
            before: Version {
                laid,
                project: checkout.path().to_path_buf(),
            },
            now,
            not_compared: filled_skill.cloned(),
            _checkout: checkout,
        })
    }
}

#[derive(Serialize)]
struct Report {
    name: String,
    kind: &'static str,
    runs: u32,
    model: Option<String>,
    effort: Option<String>,
    judge_model: Option<String>,
    #[serde(flatten)]
    measured: Measured,
}

#[derive(Serialize)]
struct Measured {
    ok: bool,
    cases: Vec<Value>,
    #[serde(flatten)]
    against: Option<Against>,
    #[serde(flatten)]
    stopped: Option<Stopped>,
}

#[derive(Serialize)]
struct Against {
    against: String,
    not_compared: Option<String>,
}

#[derive(Serialize)]
struct Stopped {
    stopped: &'static str,
    reason: String,
}

#[derive(Serialize)]
struct CaseNow<'a> {
    case: &'a str,
    #[serde(flatten)]
    now: Value,
}

#[derive(Serialize)]
struct CaseCompared<'a> {
    case: &'a str,
    against: Value,
    now: Value,
    change: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    why: Option<String>,
}

fn measure(bench: &Bench, versions: &Versions, cases: &[Case], runs: u32) -> Measured {
    let mut ok = true;
    let mut stopped: Option<anyhow::Error> = None;
    let mut reports = Vec::new();
    for case in cases {
        if stopped.is_some() {
            break;
        }
        let mut score = |version: &Version| {
            let mut score = Score::default();
            while stopped.is_none() && score.runs.len() < runs as usize {
                match bench.case_run(version, case) {
                    Ok(done) => score.runs.push(done),
                    Err(e) => stopped = Some(e),
                }
            }
            score
        };
        let (report, told) = match versions {
            Versions::Now(version) => {
                let now = score(version);
                ok &= now.right() == runs as usize;
                eprintln!("ns: {}", now.told(case));
                let report = json!(CaseNow {
                    case: &case.name,
                    now: now.report(case),
                });
                (report, points_told(case, None, &now))
            }
            Versions::Against {
                commit,
                before,
                now,
                ..
            } => {
                let (before, now) = (score(before), score(now));
                let change = Change::of(&before, &now, runs);
                ok &= matches!(change, Change::Better | Change::NoneShown);
                let why = match change {
                    Change::Better | Change::Worse => None,
                    Change::NoneShown if before.right() == now.right() => None,
                    Change::NoneShown => Some(format!(
                        "chance can do that; with {runs} runs it takes {} right runs between them",
                        score::apart_min(runs)
                    )),
                    Change::Unclear => {
                        Some("a run went wrong, was unsure or was not made".to_string())
                    }
                };
                eprintln!(
                    "ns: {}: {} of {} right at {commit:.7}, {} of {} now: {}{}",
                    case.name,
                    before.right(),
                    before.runs.len(),
                    now.right(),
                    now.runs.len(),
                    change.word(),
                    why.as_ref()
                        .map_or(String::new(), |why| format!(" ({why})"))
                );
                let report = json!(CaseCompared {
                    case: &case.name,
                    against: before.report(case),
                    now: now.report(case),
                    change: change.word(),
                    why,
                });
                (report, points_told(case, Some(&before), &now))
            }
        };
        for line in told {
            eprintln!("ns:   {line}");
        }
        reports.push(report);
    }
    if let Some(e) = &stopped {
        eprintln!("ns: the eval stopped: {e:#}");
    }
    Measured {
        ok: ok && stopped.is_none(),
        cases: reports,
        against: match versions {
            Versions::Now(_) => None,
            Versions::Against {
                commit,
                not_compared,
                ..
            } => Some(Against {
                against: commit.clone(),
                not_compared: not_compared.clone(),
            }),
        },
        stopped: stopped.map(|e| Stopped {
            stopped: halt_of(&e).map_or("usage_limit", |halt| halt.name),
            reason: format!("{e:#}"),
        }),
    }
}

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
