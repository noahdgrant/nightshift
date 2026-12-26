//! Whether a change that is not built yet is risky: it touches a path that has an owner in
//! `CODEOWNERS`, or the risk classifier says that it does what `REVIEW.md` calls a risk. The same two
//! judge a change before it merges. A change whose paths are not named, or cannot be read, is risky.

use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Result};

use crate::brief;
use crate::forge::codeowners;
use crate::harness::{Harness, Sessions};
use crate::manifest::{self, Place};
use crate::policies;
use crate::states::review_page;
use crate::states::risk::{self, Risk};
use crate::vcs::{FileKind, Vcs};

/// A file that a change is said to touch, by its path from the top of the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Touched {
    path: String,
    /// Whether the change is said to add it.
    new: bool,
}

/// What a text says of the files a change touches.
pub struct Named {
    /// The files it lists. An error says why they cannot be read.
    files: Result<Vec<Touched>, String>,
    /// The words of its whole text, any of which may be a file.
    words: Vec<String>,
}

impl Named {
    /// What `plan` says: the files it lists under `## What changes`, and the words of all it says.
    pub fn by_plan(plan: &str) -> Named {
        Named {
            files: plan_files(plan),
            words: words(plan),
        }
    }

    /// What `list` says, the files on the `TOUCHES:` lines of triage.
    pub fn by_triage(list: &str) -> Named {
        Named {
            files: files_parse(list),
            words: Vec::new(),
        }
    }
}

/// What ends the name of a file the change adds.
const NEW: &str = "(new)";

/// The files `plan` says it changes: those each item under `## What changes` names before its first
/// colon. An error says why they cannot be read.
fn plan_files(plan: &str) -> Result<Vec<Touched>, String> {
    let mut files = Vec::new();
    for line in brief::changes_section(plan) {
        let text = line.trim();
        if text.is_empty() || line.starts_with("###") {
            continue;
        }
        let Some(item) = text.strip_prefix("- ").or(text.strip_prefix("* ")) else {
            // What goes on with an item above it is indented.
            if line.starts_with(char::is_whitespace) && !files.is_empty() {
                continue;
            }
            return Err(format!("the plan does not name a file in {text:?}"));
        };
        let Some((names, _)) = item.split_once(':') else {
            return Err(format!("the plan does not name a file in {item:?}"));
        };
        files.extend(files_parse(names)?);
    }
    if files.is_empty() {
        return Err("the plan names no file that it changes".into());
    }
    Ok(files)
}

/// The words of `plan` that may be paths, each once: its text split at every character that no path
/// has. The policy pages where it says which ones it applied are left out, for it changes none of
/// them by that.
fn words(plan: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let (mut applied, mut after_blank) = (false, false);
    for line in plan.lines() {
        if line.trim().is_empty() {
            after_blank = true;
            continue;
        }
        // It goes on to the end of its paragraph, or of the list below it.
        let in_list = line.starts_with(char::is_whitespace) || line.starts_with(['-', '*', '+']);
        applied = line.starts_with(policies::APPLIED)
            || (applied && !line.starts_with('#') && (in_list || !after_blank));
        after_blank = false;
        for word in line.split(|c: char| !c.is_alphanumeric() && !"/._-+@%".contains(c)) {
            // What stands around a word, as emphasis or the sign of a line of a diff, can also be a
            // part of its name.
            let word = word.trim_end_matches('.');
            for word in [word, word.trim_matches(['_', '+', '-', '@', '%'])] {
                let word = word.trim_end_matches('.').trim_start_matches("./");
                let word = word.trim_start_matches('/');
                let left_out = word.is_empty() || (applied && is_policy_page(word));
                if !left_out && !found.iter().any(|f| f == word) {
                    found.push(word.to_string());
                }
            }
        }
    }
    found
}

/// Whether `path` is under the directory of the policies, and does not lead out of it.
fn is_policy_page(path: &str) -> bool {
    path.strip_prefix(policies::DIR)
        .is_some_and(|rest| rest.starts_with('/') && !rest.split('/').any(|part| part == ".."))
}

/// The files in `list`, paths separated by commas or `and`, each as code or as plain text and with
/// `(new)` after one that the change adds.
fn files_parse(list: &str) -> Result<Vec<Touched>, String> {
    list.replace(", and ", ",")
        .replace(" and ", ",")
        .split(',')
        .map(|name| {
            let name = name.trim();
            let (path, new) = match name.strip_suffix(NEW) {
                Some(path) => (path.trim_end(), true),
                None => (name, false),
            };
            let path = path
                .strip_prefix('`')
                .and_then(|p| p.strip_suffix('`'))
                .unwrap_or(path);
            let plain =
                |c: char| !c.is_whitespace() && !c.is_control() && !"`*?[]{}<>\\\"'".contains(c);
            let parts = path.split('/').all(|p| !["", ".", ".."].contains(&p));
            if !parts || !path.chars().all(plain) {
                return Err(format!("{name:?} is not the path of a file"));
            }
            Ok(Touched {
                path: path.to_string(),
                new,
            })
        })
        .collect()
}

/// Whether a person must read `text`, which a change to the files `named` is to be built from, before
/// it goes on. A file with an owner that is only mentioned holds it too, since a plan can name what it
/// changes in more ways than can be told apart. It holds the change whatever `[merge] risk` says,
/// which is about merges. An error is one of the forge, the version control or the harness, and no
/// answer.
pub fn judge(
    vcs: &dyn Vcs,
    harness: &dyn Harness,
    root: &Path,
    named: Named,
    text: &str,
    timeout: Duration,
) -> Result<Risk> {
    let files = match named.files {
        Ok(files) => files,
        Err(why) => return Ok(Risk::Hold(why)),
    };
    // As the remote has the base branch, which is what the change will be built on and judged by.
    let tip = match vcs.base_fetch(root)? {
        Some(tip) => tip,
        None => vcs.commit_find(root, "HEAD")?,
    };
    for Touched { path, new } in &files {
        match (vcs.workspace_file_kind(root, &tip, path)?, new) {
            (FileKind::Plain, _) | (FileKind::Missing, true) => {}
            (FileKind::Missing, false) => {
                return Ok(Risk::Hold(format!(
                    "the base branch has no file {path}, and it is not said to be new"
                )))
            }
            (FileKind::Other, _) => return Ok(Risk::Hold(format!("{path} is not a plain file"))),
        }
    }
    let paths: Vec<String> = files.into_iter().map(|f| f.path).collect();
    let owners = codeowners::read(vcs, root, &tip)?;
    let owned = owners.reasons(&paths);
    if !owned.is_empty() {
        return Ok(Risk::Hold(owned.join("; ")));
    }
    let is_file = |path: &str| {
        // The version control takes such a path for a directory, or for one outside the repository.
        if path.split('/').any(|part| ["", ".", ".."].contains(&part)) {
            return Ok(false);
        }
        let kind = vcs.workspace_file_kind(root, &tip, path)?;
        Ok::<_, anyhow::Error>(kind == FileKind::Plain)
    };
    let mentioned = |why: Vec<String>| {
        let why = why.join("; ");
        Ok(Risk::Hold(format!("the plan mentions a file: {why}")))
    };
    for word in named.words {
        let why = owners.reasons(std::slice::from_ref(&word));
        // A word with no slash is any word, unless it is a file there.
        if !why.is_empty() && (word.contains('/') || is_file(&word)?) {
            return mentioned(why);
        }
        // A link or a variable can stand before the path of a file there. Not in a word that is
        // the path of another file.
        for (slash, _) in word.match_indices('/') {
            let end = &word[slash + 1..];
            let why = owners.reasons(&[end.to_string()]);
            if !why.is_empty() && is_file(end)? && !paths.contains(&word) && !is_file(&word)? {
                return mentioned(why);
            }
        }
    }
    let page = vcs.workspace_file_read(root, &tip, review_page::PATH)?;
    let model = manifest::model_read(root, Place::Risk, None)?;
    let effort = manifest::effort_read(root, Place::Risk, None, harness, model.as_deref())?;
    let limits = Sessions {
        timeout,
        model: model.as_deref(),
        effort: effort.as_deref(),
    };
    let room = risk::room_make(vcs)?;
    let prompt = risk::prompt_not_built(page.as_deref(), text);
    let reply = harness.task_run(&risk::task(room.path(), prompt, &limits))?;
    if !reply.success {
        bail!("the harness did not finish judging the risk of the change");
    }
    Ok(risk::answer_read(&reply.text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(changes: &str) -> Result<Vec<(String, bool)>, String> {
        let plan = format!(
            "## Slices\n\n1. `z.rs`: z.\n\n## What changes\n\n{changes}\n\n## Risks\n\n- `y.rs`: y"
        );
        plan_files(&plan).map(|files| files.into_iter().map(|f| (f.path, f.new)).collect())
    }

    #[test]
    fn the_files_of_a_plan_are_those_its_items_name() {
        let old = |path: &str| (path.to_string(), false);
        assert_eq!(read("- `a.rs`: a: b"), Ok(vec![old("a.rs")]));
        assert_eq!(
            read("- `a.rs`, b/c.rs and `d.rs` (new): all\n  of `e.rs` too.\n\n* f.rs: f"),
            Ok(vec![
                old("a.rs"),
                old("b/c.rs"),
                ("d.rs".into(), true),
                old("f.rs")
            ])
        );
        assert_eq!(
            read("- `a.rs`, `b.rs`, and `c.rs`: a\n\n### Tests\n\n- d.rs: d\n  - e.rs: e"),
            Ok(["a.rs", "b.rs", "c.rs", "d.rs", "e.rs"].map(old).to_vec())
        );
    }

    #[test]
    fn a_plan_whose_files_are_not_named_or_cannot_be_read_says_so() {
        for changes in [
            "",
            "None.",
            "Many files change.\n\n- `a.rs`: a",
            "- the parser: it reads more",
            "- `a.rs` it reads more",
            "- `src/*.rs`: all",
            "- `src/`: all",
            "- `/etc/passwd`: a",
            "- `../a.rs`: a",
            "- `a.rs`: a\n  - the others: b",
            "- : a",
            "- `a.rs`, : a",
            "- **`a.rs`**: a",
        ] {
            assert!(read(changes).is_err(), "{changes}");
        }
        assert!(plan_files("## Slices\n\n1. A.").is_err());
    }
}
