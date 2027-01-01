use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{anyhow, bail, Context as _, Result};
use serde::Serialize;
use serde_json::{json, Value};

use super::build_summary::{BuildSummary, REVIEWED};
use super::left::LEFT_SNAPSHOT;
use super::{after_merge, escaped_case, session_run, Context, BUILT_SNAPSHOT};
use crate::approvals::{Approvals, FileApprovals};
use crate::artifact::{self, DIR};
use crate::escapes;
use crate::forge::{ChangeRequest, ChangeState, EpochSeconds, Forge};
use crate::grades;
use crate::harness::{halt_of, unclaimed_of, Task, Writes};
use crate::manifest::{self, Retrospective};
use crate::os;
use crate::rubric::{self, Rubric};
use crate::runlog::{self, RunLog};
use crate::state::{Outcome, State};
use crate::transcripts::Transcripts;
use crate::vcs::Vcs;
use crate::workspace;

const SESSION_BYTES_MAX: usize = 40_000;

pub const GRADES_FILE: &str = "grades.jsonl";

const INSTRUCTIONS: &str = "You grade how one unit went. Its change has merged, and what follows \
is what happened: the unit, the build summary, the change, the notes the states left and the \
sessions that worked on it. You only read; change nothing in the workspace.\n\nGrade the unit by \
each rubric below. Judge each rubric on its own terms, from the evidence, and pick the value on \
its scale that fits best.\n\nEnd your reply with one line for each rubric, and nothing after \
them:\n\nGRADE: <rubric> <score> <reason>\n\n`<rubric>` is the rubric's name, `<score>` a number \
from 0 to 1, and `<reason>` one line.";

/// Never fails the unit, for the change has merged: a unit that gets no grade is logged as
/// `skipped`.
///
/// What the forge does not say here, `clean_up` or a later retrospective asks it again.
pub fn run(ctx: &mut Context) -> Result<Outcome> {
    let root = ctx.vcs.root_find(&ctx.from)?;
    let id = ctx.unit.to_string();
    if let Err(e) = escapes::merge_keep(ctx, &root, &id) {
        eprintln!("ns: cannot keep the commit unit {id} merged as: {e:#}");
    }
    if let Err(e) = after_merge::run(ctx, &root) {
        if halt_of(&e).is_some() || unclaimed_of(&e).is_some() {
            return Err(e);
        }
        eprintln!("ns: cannot check what only the merge shows of unit {id}: {e:#}");
    }
    // The stop is the run's to report, and a grading started now would only be stopped too.
    if os::stop_requested().is_some() {
        return Ok(Outcome::Pass);
    }
    // Before this unit's own line, so that the forge is not asked about it twice in a row.
    if let Err(e) = escapes::ask_again(ctx, &root) {
        eprintln!("ns: cannot ask again which units introduced earlier defects: {e:#}");
    }
    let origin = match &ctx.workspace {
        Some(wt) => escapes::keep(ctx, &root, &id, &wt.path),
        None => Err(anyhow!(
            "there is no workspace to read the build summary from"
        )),
    };
    if let Err(e) = origin {
        eprintln!("ns: cannot keep which change introduced the defect unit {id} fixed: {e:#}");
    }
    if !graded(ctx, &root, &id)? {
        grade_or_skip(ctx, &root, &id)?;
    }
    if os::stop_requested().is_none() {
        if let Err(e) = escaped_case::run(ctx, &root) {
            eprintln!("ns: cannot turn escaped defects into review cases: {e:#}");
        }
    }
    Ok(Outcome::Pass)
}

/// The error is a halt or an offer no one claimed.
fn grade_or_skip(ctx: &mut Context, root: &Path, id: &str) -> Result<()> {
    let setting = manifest::retrospective_read(root)?;
    let log = RunLog::open(ctx.vcs.as_ref(), root)?;
    let mut skips = Vec::new();
    if !setting.enabled {
        skips.push("disabled".to_string());
    } else if let Err(e) = grade(ctx, root, &setting, &mut skips) {
        // The run stops and the grading runs again once sessions can, for the grades cannot be had
        // later.
        if halt_of(&e).is_some() || unclaimed_of(&e).is_some() {
            return Err(e);
        }
        // Nothing is skipped: a unit stopped here is graded when it runs again.
        if os::stop_requested().is_some() {
            return Ok(());
        }
        skips.push(format!("{e:#}"));
    }
    for reason in skips {
        let reason = reason.replace('\n', " ");
        let event = json!({ "unit": id, "retrospective": "skipped", "reason": reason });
        log.append(&event)?;
    }
    Ok(())
}

fn graded(ctx: &Context, root: &Path, unit: &str) -> Result<bool> {
    let store = RunLog::sibling_open(&*ctx.vcs, root, GRADES_FILE)?;
    // The file also says where the defect a unit fixed came from, which is no grade.
    Ok(store
        .read::<grades::Line>()?
        .iter()
        .any(|line| line.unit.as_deref() == Some(unit) && line.rubric.is_there()))
}

#[derive(Debug, PartialEq)]
pub enum Late {
    Graded,
    Skipped,
    AlreadyGraded,
    NotMerged,
    NoWorkspace,
}

pub fn merged_grade(ctx: &mut Context) -> Result<Late> {
    let root = ctx.vcs.root_find(&ctx.from)?;
    let id = ctx.unit.to_string();
    if graded(ctx, &root, &id)? {
        return Ok(Late::AlreadyGraded);
    }
    let wanted = workspace::locate(&root, &id)?;
    let cr = match ctx.forge.change_request_get(&root, &wanted.branch)? {
        Some(cr) if cr.state == ChangeState::Merged => cr,
        Some(_) | None => return Ok(Late::NotMerged),
    };
    if !wanted.path.exists() {
        return Ok(Late::NoWorkspace);
    }
    let log = RunLog::open(ctx.vcs.as_ref(), &root)?;
    let approvals = FileApprovals::open(ctx.vcs.as_ref(), &root)?;
    merged_note(&log, &approvals, &id, &cr)?;
    ctx.workspace = Some(wanted);
    run(ctx)?;
    if let Some(stop) = os::stop_requested() {
        // The retrospective passes when it is stopped. Failing here, and not in each caller, means
        // none of them cleans up the workspace the grading still needs.
        let event = json!({ "unit": id, "stopped": stop.name(), "state": State::Retrospective.to_string() });
        println!("{}", runlog::event_printed(&event));
        log.append(&event)?;
        let by = match stop {
            os::Stop::ByRequest => "by request",
            os::Stop::RunnerStop => "with the runner",
        };
        return Err(anyhow::Error::new(os::Stopped(stop)).context(format!(
            "stopped: grading unit {id} was stopped {by}; `ns unit grade {id}` grades it again"
        )));
    }
    Ok(if graded(ctx, &root, &id)? {
        Late::Graded
    } else {
        Late::Skipped
    })
}

#[derive(Serialize)]
struct MergedEvent<'a> {
    unit: &'a str,
    merged: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    merged_at: Option<EpochSeconds>,
}

/// `ns grade list` counts a unit as merged by the `merged_at` logged here.
pub fn merged_note(
    log: &RunLog,
    approvals: &dyn Approvals,
    unit: &str,
    cr: &ChangeRequest,
) -> Result<()> {
    if let Ok(number) = unit.parse() {
        approvals.approval_unit_revoke(number)?;
    }
    let event = json!(MergedEvent {
        unit,
        merged: cr.number,
        merged_at: cr.merged_at,
    });
    println!("{}", runlog::event_printed(&event));
    log.append(&event)
}

#[derive(Serialize)]
struct GradeLine<'a> {
    #[serde(flatten)]
    line: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
}

fn grade(
    ctx: &mut Context,
    root: &Path,
    setting: &Retrospective,
    skips: &mut Vec<String>,
) -> Result<()> {
    let dir = ctx
        .workspace
        .as_ref()
        .context("retrospective ran before setup made a workspace")?
        .path
        .clone();
    let id = ctx.unit.to_string();
    let (rubrics, invalid) = rubric::in_force(&dir)?;
    skips.extend(invalid);
    let unit = crate::forge::unit_recorded_get(ctx.forge.as_ref(), &dir, ctx.unit)?;
    let build = BuildSummary::read(&dir, &id).ok();
    let base = ctx.vcs.workspace_base_find(&dir)?;
    let diff = ctx.vcs.change_diff(&dir, &base, "HEAD")?;
    let kept = Transcripts::open(ctx.vcs.as_ref(), root)?;
    let mut sessions = Vec::new();
    for session in kept.sessions(&id)? {
        let raw = std::fs::read(&session.path)?;
        let text = ctx
            .harness
            .transcript_render(&String::from_utf8_lossy(&raw));
        sessions.push((
            format!("{} {}", session.state, session.n),
            cut_middle(&text, SESSION_BYTES_MAX),
        ));
    }
    let prompt = prompt(
        &rubrics,
        &unit.title,
        &unit.body,
        build.as_ref(),
        &diff,
        &notes_read(&dir, &id),
        &sessions,
    );
    let model = ctx.model.clone().or_else(|| setting.model.clone());
    let reply = session_run(
        ctx,
        State::Retrospective,
        &Task {
            dir: dir.clone(),
            prompt,
            writes: Writes::Nothing,
            model: model.clone(),
            effort: None,
            timeout: ctx.harness_timeout,
            resume: None,
            needs: crate::harness::Needs::Anything,
            keeps_workspace: false,
            env: BTreeMap::new(),
            events: None,
        },
    )?;
    if !reply.success {
        bail!("the harness did not finish the retrospective");
    }
    let (grades, missing) = rubric::grades_parse(&reply.text, &rubrics);
    if grades.is_empty() {
        bail!(
            "the reply has no valid `GRADE: <rubric> <score> <reason>` line for {}",
            missing.join(", ")
        );
    }
    for name in missing {
        skips.push(format!(
            "the reply has no valid `GRADE: <rubric> <score> <reason>` line for {name}"
        ));
    }
    // The forge can have moved the branch onto a newer commit than the workspace is on, so what
    // merged says it best. The workspace's own base never holds the change either.
    let base =
        change_base_find(ctx.vcs.as_ref(), ctx.forge.as_ref(), root, &id).unwrap_or_else(|e| {
            eprintln!("ns: unit {id} is graded with the base its workspace records: {e:#}");
            base
        });
    // Read again: the retrospective's own session is kept only now.
    let used = grades::with_retrospective(grades::sessions_use(
        &kept.sessions(&id).unwrap_or_default(),
        ctx.harness.as_ref(),
    ));
    let store = RunLog::sibling_open(&*ctx.vcs, root, GRADES_FILE)?;
    for grade in grades {
        let pass = rubrics
            .iter()
            .find(|r| r.name == grade.rubric)
            .is_some_and(|r| grade.score >= r.pass);
        store.append(&json!(GradeLine {
            line: grades::line(&id, &grade, pass, &base, &used),
            model: model.as_deref(),
        }))?;
    }
    Ok(())
}

/// Read from the change request on the forge, so it does not matter what happened to the base
/// branch since.
pub fn change_base_find(
    vcs: &dyn Vcs,
    forge: &dyn Forge,
    root: &Path,
    unit: &str,
) -> Result<String> {
    let branch = workspace::locate(root, unit)?.branch;
    let Some(cr) = forge.change_request_get(root, &branch)? else {
        bail!("unit {unit} has no change request");
    };
    if cr.state != ChangeState::Merged {
        bail!("change request {} has not merged", cr.number);
    }
    let merged_as = cr.merged_as.with_context(|| {
        format!(
            "the forge does not say which commit change request {} merged as",
            cr.number
        )
    })?;
    vcs.change_base_find(root, &cr.head, &merged_as)
        .with_context(|| format!("cannot find the commit the change of unit {unit} was made on"))
}

fn notes_read(dir: &Path, unit: &str) -> Vec<(String, String)> {
    let Ok(entries) = std::fs::read_dir(dir.join(DIR).join(unit)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != "build.md" && n != REVIEWED && n != BUILT_SNAPSHOT && n != LEFT_SNAPSHOT)
        .collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|name| Some((name.clone(), artifact::read(dir, unit, &name).ok()?)))
        .collect()
}

pub(super) fn cut_middle(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let (head, rest) = text.split_at(text.floor_char_boundary(limit / 2));
    let tail_at = rest.len().saturating_sub(limit.div_ceil(2));
    let (cut, tail) = rest.split_at(rest.ceil_char_boundary(tail_at));
    format!(
        "{head}\n[... {} bytes cut from the middle ...]\n{tail}",
        cut.len()
    )
}

pub(crate) fn prompt(
    rubrics: &[Rubric],
    title: &str,
    body: &str,
    build: Option<&BuildSummary>,
    diff: &str,
    notes: &[(String, String)],
    sessions: &[(String, String)],
) -> String {
    let build = build.map_or("(the unit has no build summary)", BuildSummary::as_str);
    let mut text = format!("{INSTRUCTIONS}\n\n# The rubrics\n\n");
    for rubric in rubrics {
        text.push_str(&format!(
            "## {}\n\nIt passes at {}.\n\n{}\n\n",
            rubric.name, rubric.pass, rubric.body
        ));
    }
    text.push_str(&format!(
        "# The unit\n\n## {title}\n\n{body}\n\n# The build summary\n\n{build}\n\n# The change\n\n{diff}\n\n# The notes\n\n"
    ));
    for (name, note) in notes {
        text.push_str(&format!("## {name}\n\n{note}\n\n"));
    }
    text.push_str("# The sessions\n\n");
    for (name, session) in sessions {
        text.push_str(&format!("## {name}\n\n{session}\n\n"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approvals::tests::{at, store};

    #[test]
    fn a_merge_ends_the_approval_of_its_unit_and_no_other() {
        let tmp = tempfile::tempdir().unwrap();
        let approvals = store(tmp.path());
        approvals
            .approval_unit_add(7, Some("ok"), at(1, 8))
            .unwrap();
        approvals.approval_unit_add(8, None, at(1, 8)).unwrap();
        let log = RunLog::at(tmp.path().join("runs.jsonl"));
        let cr = ChangeRequest {
            number: 9,
            url: "https://forge.example/9".into(),
            title: "t".into(),
            body: String::new(),
            state: ChangeState::Merged,
            head: "abc".into(),
            base: Some("main".into()),
            merged_at: Some(100),
            merged_as: None,
        };
        merged_note(&log, &approvals, "7", &cr).unwrap();
        assert_eq!(approvals.approval_find(7, at(1, 9)).unwrap(), None);
        assert!(approvals.approval_find(8, at(1, 9)).unwrap().is_some());
    }

    #[test]
    fn a_short_text_is_not_cut() {
        assert_eq!(cut_middle("abcdef", 6), "abcdef");
    }

    #[test]
    fn a_long_text_keeps_its_start_and_end_and_marks_the_cut() {
        assert_eq!(
            cut_middle("0123456789", 4),
            "01\n[... 6 bytes cut from the middle ...]\n89"
        );
    }

    #[test]
    fn a_cut_never_splits_a_character() {
        assert_eq!(
            cut_middle("ééééééé", 5),
            "é\n[... 10 bytes cut from the middle ...]\né"
        );
    }

    #[test]
    fn the_prompt_has_the_rubrics_the_unit_the_change_the_notes_and_the_sessions() {
        let rubrics = [Rubric {
            name: "efficiency".into(),
            pass: 0.6,
            body: "Judge.".into(),
        }];
        let tmp = tempfile::tempdir().unwrap();
        artifact::write(tmp.path(), "1", "build.md", "built").unwrap();
        let build = BuildSummary::read(tmp.path(), "1").unwrap();
        let got = prompt(
            &rubrics,
            "T",
            "B",
            Some(&build),
            "diff",
            &[("evidence.md".into(), "ok".into())],
            &[("build 1".into(), "said".into())],
        );
        assert!(got.starts_with("You grade how one unit went."));
        assert!(got.contains("# The rubrics\n\n## efficiency\n\nIt passes at 0.6.\n\nJudge.\n\n"));
        assert!(got.contains("# The unit\n\n## T\n\nB\n\n# The build summary\n\nbuilt\n\n"));
        assert!(got.contains("# The change\n\ndiff\n\n# The notes\n\n## evidence.md\n\nok\n\n"));
        assert!(got.ends_with("# The sessions\n\n## build 1\n\nsaid\n\n"));
    }
}
