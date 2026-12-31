//! What a session changed is the files that were written since the person's last prompt came in and
//! that are not committed, or that a commit made here since then changed. A file that someone else
//! writes while the session works cannot be told from the session's own. In doubt the session is
//! let go: a missed hold costs a check that the forge runs too, and a wrong one costs the person a
//! wait each time.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use crate::conventions::{self, Ask, Choice, Source};
use crate::harness::{Background, Ending, Finish, Harness, Hook, HookEvent, Prompt};
use crate::manifest::{self, CheckBeforeFinish};
use crate::os::Os;
use crate::vcs::{EpochNanos, Vcs};
use crate::{checks, settings};

pub const HOOKS: [Hook; 2] = [
    Hook {
        event: HookEvent::Prompt,
        command: "command -v ns >/dev/null 2>&1 && ns hook run prompt || true",
    },
    Hook {
        event: HookEvent::Finish,
        command: "command -v ns >/dev/null 2>&1 && ns hook run finish || true",
    },
];

const TABLE: &str = "check";
const KEY: &str = "before_finish";

const QUESTION: &str = "Is a session that changed files told to run the checks before it finishes?";

pub const NOTE: &str = "a session that changed files is told to run `ns check` before it finishes, and only a run of `ns check` counts: when AGENTS.md names another command for the checks, have it name `ns check`, or set `before_finish = false` in `[check]` of .nightshift/nightshift.toml and run `ns repository sync`";

const MAX_HOLDS: u64 = 3;

/// As a prompt comes in. A file past it goes by its size, so a person never waits for a large one.
const MAX_READ_BYTES: u64 = 16 * 1024 * 1024;

/// How long what is kept of a session stays once no prompt comes in.
const KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);

pub fn settle(root: &Path, given: Option<Choice>, ask: Ask) -> Result<(Choice, Source)> {
    let saved = manifest::document_read(root)?
        .get(TABLE)
        .is_some_and(|table| table.get(KEY).is_some());
    match given {
        Some(choice) => Ok((choice, Source::Flag)),
        None if saved => Ok(match manifest::check_before_finish_read(root)? {
            CheckBeforeFinish::On => (Choice::Yes, Source::Saved),
            CheckBeforeFinish::Off => (Choice::No, Source::Saved),
        }),
        None => conventions::choice_ask(QUESTION, Choice::Yes, ask),
    }
}

pub fn write(root: &Path, choice: Choice) -> Result<()> {
    settings::flag_write(root, TABLE, KEY, choice == Choice::Yes)
}

struct Kept {
    workspace: PathBuf,
    /// What each file that was not committed held at the prompt, by [`Held::mark`].
    held: BTreeMap<String, String>,
    /// What the workspace's commit held at the prompt, by [`Vcs::commit_snapshot`].
    committed: Option<String>,
    /// When the prompt came in.
    at: EpochNanos,
    transcript_from: u64,
    /// The session has not finished since.
    open: bool,
    holds: u64,
    held_at: EpochNanos,
}

impl Kept {
    fn read(file: &Path) -> Option<Kept> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
        let held = v["held"].as_object()?.iter();
        Some(Kept {
            workspace: PathBuf::from(v["workspace"].as_str()?),
            held: held
                .map(|(file, mark)| Some((file.clone(), mark.as_str()?.to_string())))
                .collect::<Option<_>>()?,
            committed: v["committed"].as_str().map(String::from),
            at: v["at"].as_i64()?,
            transcript_from: v["transcript_from"].as_u64()?,
            open: v["open"].as_bool()?,
            holds: v["holds"].as_u64()?,
            held_at: v["held_at"].as_i64()?,
        })
    }

    /// Renamed into place, so that a hook reading at the same moment never sees half.
    fn write(&self, file: &Path) -> Result<()> {
        let dir = file.parent().context("the file has no directory")?;
        std::fs::create_dir_all(dir)?;
        let text = json!({
            "workspace": self.workspace,
            "held": self.held,
            "committed": self.committed,
            "at": self.at,
            "transcript_from": self.transcript_from,
            "open": self.open,
            "holds": self.holds,
            "held_at": self.held_at,
        });
        let new = tempfile::NamedTempFile::new_in(dir)?;
        std::fs::write(new.path(), text.to_string())?;
        new.persist(file)
            .with_context(|| format!("cannot write {}", file.display()))?;
        Ok(())
    }
}

/// One for every workspace of the repository: a session can move from one to another.
fn file_find(vcs: &dyn Vcs, dir: &Path, session: &str) -> Result<PathBuf> {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if session.is_empty() || !session.chars().all(plain) {
        bail!("{session:?} is not the id of a session");
    }
    let root = vcs.root_find(dir)?;
    Ok(vcs
        .state_dir_find(&root)?
        .join("sessions-held")
        .join(format!("{session}.json")))
}

/// Also keeps that it was asked. `what` is a file extension.
pub fn first_time(vcs: &dyn Vcs, dir: &Path, session: &str, what: &str) -> Result<bool> {
    let file = file_find(vcs, dir, session)?.with_extension(what);
    std::fs::create_dir_all(file.parent().context("the state has no directory")?)?;
    match std::fs::File::create_new(&file) {
        Ok(_) => {
            old_remove(&file);
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e).with_context(|| format!("cannot write {}", file.display())),
    }
}

fn wanted(top: &Path) -> Result<bool> {
    Ok(match manifest::check_before_finish_read(top)? {
        CheckBeforeFinish::On => checks::command_find(top)?.is_some(),
        CheckBeforeFinish::Off => false,
    })
}

/// A prompt can find the session still at work on the one before, such as the report of a subagent
/// it waited for. What is kept then stays as it is, unless a person interrupted that work: then
/// they said to stop.
pub fn prompt_keep(
    os: &dyn Os,
    vcs: &dyn Vcs,
    harness: &dyn Harness,
    prompt: &Prompt,
    dir: &Path,
) -> Result<()> {
    let now = now(os);
    let top = vcs.workspace_find(dir)?;
    if !wanted(&top)? {
        return Ok(());
    }
    let file = file_find(vcs, &top, &prompt.session)?;
    if let Some(before) = Kept::read(&file).filter(|b| b.open) {
        let since = prompt
            .transcript
            .as_deref()
            .map(|t| text_from(t, before.transcript_from))
            .unwrap_or_default();
        if !harness.transcript_interrupted(&since) {
            return Ok(());
        }
    }
    let transcript = prompt.transcript.as_deref();
    let mut read = 0;
    let held = vcs
        .workspace_uncommitted_list(&top)?
        .into_iter()
        .map(|name| {
            let file = top.join(&name);
            let mut held = Held::look(&file);
            if let Held::Text(size) = held {
                read += size;
                if read > MAX_READ_BYTES {
                    held = Held::Size(size);
                }
            }
            (name.to_string_lossy().into_owned(), held.mark(&file))
        });
    let kept = Kept {
        held: held.collect(),
        committed: vcs.commit_snapshot(&top, "HEAD").ok(),
        workspace: top,
        at: now,
        transcript_from: transcript
            .and_then(|t| std::fs::metadata(t).ok())
            .map_or(0, |m| m.len()),
        open: true,
        holds: 0,
        held_at: 0,
    };
    kept.write(&file)?;
    old_remove(&file);
    Ok(())
}

enum Held {
    Gone,
    Size(u64),
    Text(u64),
}

impl Held {
    fn look(file: &Path) -> Held {
        match file.symlink_metadata() {
            Ok(m) if m.is_file() => Held::Text(m.len()),
            Ok(m) => Held::Size(m.len()),
            Err(_) => Held::Gone,
        }
    }

    fn mark(&self, file: &Path) -> String {
        match self {
            Held::Gone => "gone".to_string(),
            Held::Size(size) => format!("size {size}"),
            Held::Text(_) => match std::fs::read(file) {
                Ok(text) => format!("text {}", checks::digest(&text)),
                Err(_) => "unread".to_string(),
            },
        }
    }
}

fn holds_still(file: &Path, mark: &str) -> bool {
    let held = match (Held::look(file), mark.starts_with("size ")) {
        (Held::Text(size), true) => Held::Size(size),
        (Held::Text(size), false) if size > MAX_READ_BYTES => Held::Size(size),
        (held, _) => held,
    };
    held.mark(file) == mark
}

/// A hook takes the time before it looks at anything.
fn now(os: &dyn Os) -> EpochNanos {
    os.time_now().timestamp_nanos_opt().unwrap_or_default()
}

fn text_from(file: &Path, from: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let mut bytes = Vec::new();
    let read = std::fs::File::open(file).and_then(|mut f| {
        f.seek(SeekFrom::Start(from))?;
        f.read_to_end(&mut bytes)
    });
    match read {
        Ok(_) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(_) => String::new(),
    }
}

/// What cannot be removed is left for the next time.
fn old_remove(file: &Path) {
    let beside = file.parent().and_then(|dir| std::fs::read_dir(dir).ok());
    for entry in beside.into_iter().flatten().flatten() {
        let age = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok());
        if age.is_some_and(|age| age > KEPT) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// A session is held again only when it ran the checks and changed files since the last hold: one
/// that ran none has given its answer. Nothing is known of a session that no prompt was kept of, as
/// one that was running when the hooks were installed, so it is let through.
pub fn decide(os: &dyn Os, vcs: &dyn Vcs, finish: &Finish, dir: &Path) -> Result<Option<Ending>> {
    let now = now(os);
    let file = file_find(vcs, dir, &finish.session)?;
    let Some(mut kept) = Kept::read(&file).filter(|k| k.open) else {
        return Ok(None);
    };
    match finish.background {
        Background::Working => return Ok(None),
        Background::Nothing => {}
    }
    let top = vcs.workspace_find(dir)?;
    let has_other = kept.workspace != top && kept.workspace.is_dir();
    let other = has_other.then(|| kept.workspace.clone());
    for top in std::iter::once(top).chain(other) {
        let Some(unchecked) = unchecked_find(vcs, &kept, &top)? else {
            continue;
        };
        let shown = top.display();
        let tried = unchecked.ran_at.is_some_and(|ran| ran > kept.held_at)
            && unchecked.written_at > kept.held_at;
        if kept.holds == 0 || (kept.holds < MAX_HOLDS && tried) {
            kept.holds += 1;
            kept.held_at = now;
            // Before the session is held: a hold that is not kept could come again for ever.
            kept.write(&file)?;
            return Ok(Some(Ending::Hold(format!(
                "Files in {shown} changed, and the repository's checks have not passed on them. Before you finish, run `ns check` there and fix what it reports. When the person said to stop or not to run the checks, when the changes are not yours, when the checks cannot run, or when they still fail after a few tries, finish instead, and say in your last message that the checks have not passed and why."
            ))));
        }
        kept.open = false;
        kept.write(&file)?;
        return Ok(Some(Ending::Tell(format!(
            "ns: the session finished with changes in {shown} that the checks have not passed. `ns check` runs them."
        ))));
    }
    kept.open = false;
    kept.write(&file)?;
    Ok(None)
}

struct Unchecked {
    written_at: EpochNanos,
    ran_at: Option<EpochNanos>,
}

fn unchecked_find(vcs: &dyn Vcs, kept: &Kept, top: &Path) -> Result<Option<Unchecked>> {
    if !wanted(top)? {
        return Ok(None);
    }
    let mut written = vcs.workspace_writes_list(top, kept.at)?;
    if top == kept.workspace {
        // Git itself writes such a file again when it puts it aside for a pull.
        written.retain(|w| {
            let mark = kept.held.get(w.file.to_string_lossy().as_ref());
            !mark.is_some_and(|mark| holds_still(&top.join(&w.file), mark))
        });
        // The commits made since, as by a rebase, add up to no change.
        if !written.is_empty()
            && kept.committed.is_some()
            && kept.committed == vcs.commit_snapshot(top, "HEAD").ok()
        {
            written.retain(|w| !w.committed);
        }
    }
    let Some(written_at) = written.iter().map(|w| w.at).max() else {
        return Ok(None);
    };
    let root = vcs.root_find(top)?;
    let last = checks::last_run_find(vcs, &root, top)?;
    if let Some(last) = last.filter(|last| last.passed) {
        // Git writes files again, and a removed one goes by the time of its directory. Only after a
        // pass, which read all of it once, is reading it here worth the wait.
        if written_at <= last.ended || checks::passed_already(vcs, &root, top).unwrap_or(false) {
            return Ok(None);
        }
    }
    Ok(Some(Unchecked {
        written_at,
        ran_at: last.map(|last| last.ended),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settled(manifest: &str, given: Option<Choice>, typed: Option<&str>) -> (Choice, Source) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".nightshift")).unwrap();
        std::fs::write(manifest::file_find(dir.path()), manifest).unwrap();
        settle(dir.path(), given, &mut |_| Ok(typed.map(String::from))).unwrap()
    }

    #[test]
    fn a_flag_wins_over_the_settings_and_those_over_a_question_whose_default_is_yes() {
        const OFF: &str = "[check]\nbefore_finish = false\n";
        for (manifest, given, typed, answer) in [
            ("", None, None, (Choice::Yes, Source::Default)),
            ("", None, Some(""), (Choice::Yes, Source::Terminal)),
            ("", None, Some("n"), (Choice::No, Source::Terminal)),
            (OFF, None, Some("y"), (Choice::No, Source::Saved)),
            (OFF, Some(Choice::Yes), None, (Choice::Yes, Source::Flag)),
        ] {
            assert_eq!(settled(manifest, given, typed), answer, "{manifest:?}");
        }
    }

    #[test]
    fn the_id_of_a_session_names_no_other_file() {
        let vcs = crate::vcs::get();
        for bad in ["", "../x", "a/b", "a.b"] {
            assert!(
                file_find(vcs.as_ref(), Path::new("."), bad).is_err(),
                "{bad}"
            );
        }
    }
}
