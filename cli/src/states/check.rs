use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context as _, Result};

use super::verdict::{self, Verdict, ERROR_LINE};
use super::{sessions_run, Context, BUILT_SNAPSHOT};
use crate::artifact;
use crate::harness::{Needs, Reply, Task, Writes};
use crate::manifest::Place;
use crate::state::State;

pub struct Evidence {
    pub text: String,
    pub session: Option<String>,
}

pub fn batch(
    ctx: &mut Context,
    state: State,
    place: Place,
    writes: Writes,
    prompts: Vec<String>,
    needs: Needs,
) -> Result<Vec<Evidence>> {
    let dir = workspace(ctx)?;
    let id = ctx.unit.to_string();
    let amend = verdict::evidence_ending_in(&dir, &id, Verdict::Error).map(|error| {
        format!(
            "\n# Your last check went wrong\n\nPut the workspace back as the build left it \
             (undo any change you made to files), then check again.\n\n{error}\n"
        )
    });
    let prompts: Vec<String> = prompts
        .into_iter()
        .map(|p| p + amend.as_deref().unwrap_or(""))
        .collect();
    let replies = looks(ctx, state, place, writes, prompts, needs)?;
    let mut evidence = Vec::new();
    for mut reply in replies {
        if reply.success && verdict::parse(&reply.text).is_none() {
            if let Some(session) = reply.session.clone() {
                let told = look(
                    ctx,
                    state,
                    place,
                    writes,
                    TELL_VERDICT.to_string(),
                    Some(session),
                    Needs::Verdict,
                )?;
                reply.success = told.success;
                reply.text = format!("{}\n{}", reply.text.trim_end(), told.text.trim_start());
            }
        }
        let problem = if !reply.success {
            unfinished_problem(&reply.text)
        } else if verdict::parse(&reply.text).is_none() {
            "the evidence does not end with a verdict".to_string()
        } else {
            evidence.push(Evidence {
                text: reply.text,
                session: reply.session,
            });
            continue;
        };
        return Err(went_wrong(&dir, &id, &reply.text, &problem)?);
    }
    Ok(evidence)
}

/// Names the last line the session said, which holds a refusal, such as of a prompt too long for
/// the model.
fn unfinished_problem(said: &str) -> String {
    let problem = "the harness did not finish the check";
    match said.lines().map(str::trim).rev().find(|l| !l.is_empty()) {
        // A session that died has only its raw stream, whose lines can be very long.
        Some(line) => format!("{problem}: {}", line.chars().take(200).collect::<String>()),
        None => problem.to_string(),
    }
}

const TELL_VERDICT: &str = "Your reply did not end with a verdict line. Answer with only the \
     verdict you reached, as one plain line with no other marks: `VERDICT: PASS`, \
     `VERDICT: FAIL`, `VERDICT: INCONCLUSIVE` or `VERDICT: ERROR`. Change no file.";

/// Whatever `writes` lets the session do while it runs, it must leave the workspace as the build
/// left it.
pub fn session_look(
    ctx: &mut Context,
    state: State,
    place: Place,
    writes: Writes,
    prompt: String,
) -> Result<Reply> {
    look(ctx, state, place, writes, prompt, None, Needs::Anything)
}

pub fn session_resume_look(
    ctx: &mut Context,
    state: State,
    place: Place,
    writes: Writes,
    prompt: String,
    resume: String,
) -> Result<Reply> {
    look(
        ctx,
        state,
        place,
        writes,
        prompt,
        Some(resume),
        Needs::Anything,
    )
}

pub fn sessions_look(
    ctx: &mut Context,
    state: State,
    place: Place,
    writes: Writes,
    prompts: Vec<String>,
) -> Result<Vec<Reply>> {
    looks(ctx, state, place, writes, prompts, Needs::Anything)
}

fn look(
    ctx: &mut Context,
    state: State,
    place: Place,
    writes: Writes,
    prompt: String,
    resume: Option<String>,
    needs: Needs,
) -> Result<Reply> {
    let task = task_of(ctx, place, writes, prompt, resume, needs)?;
    looks_run(ctx, state, vec![task])?
        .pop()
        .context("the check has no reply")
}

fn looks(
    ctx: &mut Context,
    state: State,
    place: Place,
    writes: Writes,
    prompts: Vec<String>,
    needs: Needs,
) -> Result<Vec<Reply>> {
    let tasks = prompts
        .into_iter()
        .map(|prompt| task_of(ctx, place, writes, prompt, None, needs))
        .collect::<Result<Vec<_>>>()?;
    looks_run(ctx, state, tasks)
}

fn task_of(
    ctx: &Context,
    place: Place,
    writes: Writes,
    prompt: String,
    resume: Option<String>,
    needs: Needs,
) -> Result<Task> {
    Ok(Task {
        dir: workspace(ctx)?,
        prompt,
        writes,
        model: ctx.model_find(place)?,
        effort: ctx.effort_find(place)?,
        timeout: ctx.harness_timeout,
        resume,
        needs,
        keeps_workspace: true,
        env: BTreeMap::new(),
        events: None,
    })
}

/// A harness that runs sessions side by side gets them as one batch, so a changed workspace is
/// noticed only once all have ended; any other starts none on a changed one. A check session that
/// did not finish is the last reply, for the caller to judge.
fn looks_run(ctx: &mut Context, state: State, tasks: Vec<Task>) -> Result<Vec<Reply>> {
    let dir = workspace(ctx)?;
    let id = ctx.unit.to_string();
    let built = artifact::read(&dir, &id, BUILT_SNAPSHOT)?;
    let batches: Vec<&[Task]> = if ctx.harness.runs_side_by_side() {
        vec![&tasks]
    } else {
        tasks.chunks(1).collect()
    };
    let mut replies = Vec::new();
    for batch in batches {
        let mut unfinished = false;
        for (task, result) in batch.iter().zip(sessions_run(ctx, state, batch)?) {
            let reply = result?;
            unfinished |= task.needs.is_check() && !reply.success;
            replies.push(reply);
        }
        if ctx.vcs.workspace_snapshot(&dir)? != built {
            let problem = "the workspace is not as the build left it; a check must only look";
            let said = replies.last().map_or("", |r| r.text.as_str());
            return Err(went_wrong(&dir, &id, said, problem)?);
        }
        if unfinished {
            break;
        }
    }
    Ok(replies)
}

pub(super) fn went_wrong(dir: &Path, id: &str, text: &str, problem: &str) -> Result<anyhow::Error> {
    let evidence = format!(
        "{}\n\nThe check itself went wrong: {problem}.\n{ERROR_LINE}\n",
        text.trim_end()
    );
    artifact::write(dir, id, "evidence.md", &evidence)?;
    Ok(anyhow!("{problem}"))
}

fn workspace(ctx: &Context) -> Result<PathBuf> {
    Ok(ctx
        .workspace
        .as_ref()
        .context("a check ran before setup made a workspace")?
        .path
        .clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unfinished_check_names_the_last_thing_its_session_said_cut_short() {
        assert_eq!(
            unfinished_problem(" \n"),
            "the harness did not finish the check"
        );
        assert_eq!(
            unfinished_problem("reading\nPrompt is too long\n\n"),
            "the harness did not finish the check: Prompt is too long"
        );
        assert_eq!(
            unfinished_problem(&"x".repeat(500)),
            format!("the harness did not finish the check: {}", "x".repeat(200))
        );
    }
}
