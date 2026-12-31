//! Has a session say, in what it posts on the forge under a person's name, that an agent wrote it.
//! It reads a command as [`crate::deploy_guard`] does, and misses what that misses.

use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use crate::deploy_guard::commands_find;
use crate::forge::{Forge, Posted, DISCLOSURE};
use crate::harness::Decision;
use crate::loose::{object_read, plain};
use crate::manifest::SuperviseHooks;
use crate::os::Os;
use crate::supervise;

/// Where `rules` have a person asked about an approval of a spec or a plan, a script that may post
/// one is let through: with the line it would not count as theirs.
pub fn decide(
    os: &dyn Os,
    forge: &dyn Forge,
    rules: SuperviseHooks,
    script: &str,
    dir: &Path,
) -> Option<Decision> {
    let undisclosed = commands_find(os, script)
        .iter()
        .filter_map(|words| forge.post_read(words))
        .any(|posted| !disclosed(&posted, script, dir));
    let asked = || {
        rules == SuperviseHooks::On
            && supervise::approves(forge, script, &os.script_commands(script))
    };
    (undisclosed && !asked()).then(refusal)
}

pub fn tool_decide(posted: &Posted) -> Option<Decision> {
    (!disclosed(posted, "", Path::new(""))).then(refusal)
}

/// What a file holds that a request to the forge is made of.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Given {
    #[serde(deserialize_with = "plain")]
    body: Option<String>,
    comments: Option<Value>,
}

/// The script may write the file, or build the text, only once it runs. Then the line has to be
/// somewhere in the script.
fn disclosed(posted: &Posted, script: &str, dir: &Path) -> bool {
    let opens = |text: &str| text.trim_start().starts_with(DISCLOSURE);
    let read = |file: &Path| {
        let file = dir.join(file);
        // Another kind of file, such as a pipe, may never end.
        file.is_file().then(|| std::fs::read_to_string(file).ok())?
    };
    let seen = match posted {
        Posted::Text(text) => return opens(text),
        Posted::File(file) => read(file).is_some_and(|text| opens(&text)),
        Posted::JsonFile(file) => read(file)
            .and_then(|text| serde_json::from_str(&text).ok())
            .is_some_and(|given| {
                let given: Given = object_read(given).unwrap_or_default();
                match given.body {
                    Some(text) => opens(&text),
                    None => given.comments.is_none(),
                }
            }),
        Posted::Unseen => false,
    };
    seen || script.contains(DISCLOSURE)
}

fn refusal() -> Decision {
    Decision::Refuse(format!(
        "What a session posts on the forge says that an agent wrote it. Start this text with exactly this line and an empty line after it, then post it again:\n\n{DISCLOSURE}\n\nWhen the text has the line and this command only does not show it, write the text to a file first, with a command of its own, and give the full path of that file with `--body-file`, or to `gh api` with `-F body=@<file>`."
    ))
}
