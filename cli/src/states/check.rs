use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context as _, Result};

use super::verdict::{self, Verdict, ERROR_LINE};
use super::{sessions_run, Context, BUILT_SNAPSHOT};
use crate::artifact;
use crate::harness::{Needs, Reply, Task};
use crate::manifest::Place;
use crate::state::{Outcome, State};

/// What a state that checks the build does with its prompt: the harness runs it, and whatever it
/// says is kept as `evidence.md`. A check must leave the workspace as the build left it.
///
/// - The build passes, fails or is inconclusive by the last line of the evidence.
/// - A reply that does not end with a verdict line is followed, once, by its own session resumed
///   and told to end with one; that costs no attempt, and the evidence is both replies.
/// - A check that goes wrong (the harness did not finish, the workspace changed, no verdict) says
///   nothing about the build: the evidence ends in an error verdict, the state goes wrong, and the
///   state's next run is told what happened and must put it right.
///
/// `state` is the checking state, which names the session's transcript, and `place` is where its model and effort come from. `write` is whether the harness may change files, which running the build needs.
pub fn run(
    ctx: &mut Context,
    state: State,
    place: Place,
    write: bool,
    prompt: String,
) -> Result<Outcome> {
    let dir = workspace(ctx)?;
    let id = ctx.unit.to_string();
    let text = batch(ctx, state, place, write, vec![prompt])?
        .remove(0)
        .text;
    artifact::write(&dir, &id, "evidence.md", &text)?;
    Ok(match verdict::parse(&text) {
        Some(Verdict::Pass) => Outcome::Pass,
        Some(Verdict::Inconclusive) => Outcome::Inconclusive,
        _ => Outcome::Fail,
    })
}

/// What one check of a [`batch`] said, verdict included.
pub struct Evidence {
    pub text: String,
    /// The id to resume its session by. `None` when the harness gave none.
    pub session: Option<String>,
}

/// [`run`] for several checks at once, which the harness may run side by side: the evidence of
/// each, in the order of `prompts`, whatever order they ended in. Each is judged on its own reply
/// as it would be alone; the first that went wrong, in that order, is the error and its evidence
/// is kept. The workspace is compared with the build once all of them have ended.
pub fn batch(
    ctx: &mut Context,
    state: State,
    place: Place,
    write: bool,
    prompts: Vec<String>,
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
    let replies = looks(ctx, state, place, write, prompts, Needs::Verdict)?;
    let mut evidence = Vec::new();
    for mut reply in replies {
        if reply.success && verdict::parse(&reply.text).is_none() {
            if let Some(session) = reply.session.clone() {
                let told = look(
                    ctx,
                    state,
                    place,
                    write,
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

/// Why a check whose session did not finish went wrong, with the last line the session said: a
/// refusal, such as of a prompt too long for the model, is then in the reason itself.
fn unfinished_problem(said: &str) -> String {
    let problem = "the harness did not finish the check";
    match said.lines().map(str::trim).rev().find(|l| !l.is_empty()) {
        // A session that died has only its raw stream, whose lines can be very long.
        Some(line) => format!("{problem}: {}", line.chars().take(200).collect::<String>()),
        None => problem.to_string(),
    }
}

/// What a check's own session, resumed, is told when its reply did not end with a verdict line.
const TELL_VERDICT: &str = "Your reply did not end with a verdict line. Answer with only the \
     verdict you reached, as one plain line with no other marks: `VERDICT: PASS`, \
     `VERDICT: FAIL`, `VERDICT: INCONCLUSIVE` or `VERDICT: ERROR`. Change no file.";

/// Runs a session that must leave the workspace as the build left it, and returns its reply. When
/// the workspace changed, the check went wrong: the evidence is the reply ending in an error
/// verdict, and the error says so. `write` is whether the harness may change files while it runs.
pub fn session_look(
    ctx: &mut Context,
    state: State,
    place: Place,
    write: bool,
    prompt: String,
) -> Result<Reply> {
    look(ctx, state, place, write, prompt, None, Needs::Anything)
}

/// [`session_look`] in the session `resume` names.
pub fn session_resume_look(
    ctx: &mut Context,
    state: State,
    place: Place,
    write: bool,
    prompt: String,
    resume: String,
) -> Result<Reply> {
    look(
        ctx,
        state,
        place,
        write,
        prompt,
        Some(resume),
        Needs::Anything,
    )
}

/// [`session_look`] for several sessions at once, in the order of `prompts`.
pub fn sessions_look(
    ctx: &mut Context,
    state: State,
    place: Place,
    write: bool,
    prompts: Vec<String>,
) -> Result<Vec<Reply>> {
    looks(ctx, state, place, write, prompts, Needs::Anything)
}

/// [`session_look`], in the session `resume` names when there is one, for a reply that `needs`.
fn look(
    ctx: &mut Context,
    state: State,
    place: Place,
    write: bool,
    prompt: String,
    resume: Option<String>,
    needs: Needs,
) -> Result<Reply> {
    let task = task_of(ctx, place, write, prompt, resume, needs)?;
    let mut replies = looks_run(ctx, state, vec![task])?;
    Ok(replies.remove(0))
}

fn looks(
    ctx: &mut Context,
    state: State,
    place: Place,
    write: bool,
    prompts: Vec<String>,
    needs: Needs,
) -> Result<Vec<Reply>> {
    let tasks = prompts
        .into_iter()
        .map(|prompt| task_of(ctx, place, write, prompt, None, needs))
        .collect::<Result<Vec<_>>>()?;
    looks_run(ctx, state, tasks)
}

fn task_of(
    ctx: &Context,
    place: Place,
    write: bool,
    prompt: String,
    resume: Option<String>,
    needs: Needs,
) -> Result<Task> {
    Ok(Task {
        dir: workspace(ctx)?,
        prompt,
        write,
        model: ctx.model_find(place)?,
        effort: ctx.effort_find(place)?,
        timeout: ctx.harness_timeout,
        resume,
        needs,
        keeps_workspace: true,
        env: Default::default(),
        events: None,
    })
}

/// Runs `tasks` and returns the replies in order. A harness that runs them side by side gets them
/// as one batch, and a workspace that is not as the build left it is noticed once all have ended;
/// any other runs them one at a time and notices it after each, before the next starts. Either
/// way, such a workspace makes the check go wrong, with the reply that ended just before as its
/// evidence. A session that did not end is the error, and a check session that did not finish is
/// the last reply, for the caller to judge.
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
            unfinished |= task.needs == Needs::Verdict && !reply.success;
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

/// Keeps `text` as the evidence of a check that went wrong for `problem`, ending in an error
/// verdict, and returns the error that says so.
pub(super) fn went_wrong(dir: &Path, id: &str, text: &str, problem: &str) -> Result<anyhow::Error> {
    let evidence = format!(
        "{}\n\nThe check itself went wrong: {problem}.\n{ERROR_LINE}\n",
        text.trim_end()
    );
    artifact::write(dir, id, "evidence.md", &evidence)?;
    Ok(anyhow!("{problem}"))
}

/// The unit's workspace, which setup made before any check runs.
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
