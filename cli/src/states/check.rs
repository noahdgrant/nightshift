use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context as _, Result};

use super::verdict::{self, Verdict, ERROR_LINE};
use super::{session_run, Context, BUILT_SNAPSHOT};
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
/// `state` is the checking state, which names the session's transcript, and `place` is where its model comes from. `write` is whether the harness may change files, which running the build needs.
pub fn run(
    ctx: &mut Context,
    state: State,
    place: Place,
    write: bool,
    prompt: String,
) -> Result<Outcome> {
    let dir = workspace(ctx)?;
    let id = ctx.unit.to_string();
    let mut prompt = prompt;
    if let Some(error) = verdict::evidence_ending_in(&dir, &id, Verdict::Error) {
        prompt.push_str(&format!(
            "\n# Your last check went wrong\n\nPut the workspace back as the build left it \
             (undo any change you made to files), then check again.\n\n{error}\n"
        ));
    }
    let mut reply = look(ctx, state, place, write, prompt, None, Needs::Verdict)?;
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
        "the harness did not finish the check"
    } else if verdict::parse(&reply.text).is_none() {
        "the evidence does not end with a verdict"
    } else {
        artifact::write(&dir, &id, "evidence.md", &reply.text)?;
        return Ok(match verdict::parse(&reply.text) {
            Some(Verdict::Pass) => Outcome::Pass,
            Some(Verdict::Inconclusive) => Outcome::Inconclusive,
            _ => Outcome::Fail,
        });
    };
    Err(went_wrong(&dir, &id, &reply.text, problem)?)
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
    let dir = workspace(ctx)?;
    let id = ctx.unit.to_string();
    let built = artifact::read(&dir, &id, BUILT_SNAPSHOT)?;
    let reply = session_run(
        ctx,
        state,
        &Task {
            dir: dir.clone(),
            prompt,
            write,
            model: ctx.model_find(place)?,
            timeout: ctx.harness_timeout,
            resume,
            needs,
            keeps_workspace: true,
            events: None,
        },
    )?;
    if ctx.vcs.workspace_snapshot(&dir)? != built {
        let problem = "the workspace is not as the build left it; a check must only look";
        return Err(went_wrong(&dir, &id, &reply.text, problem)?);
    }
    Ok(reply)
}

/// Keeps `text` as the evidence of a check that went wrong for `problem`, ending in an error
/// verdict, and returns the error that says so.
fn went_wrong(dir: &Path, id: &str, text: &str, problem: &str) -> Result<anyhow::Error> {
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
