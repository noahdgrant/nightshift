//! A repository is pinned to a version of `ns`. Whichever `ns` is run hands over to the pinned
//! one, so one install on the machine serves repositories on different versions.

use std::ffi::OsString;
use std::process::Command as Process;

use anyhow::{bail, Result};

use crate::containment::Place;
use crate::{containment, manifest, os, vcs, versions};

/// They run under whichever `ns` was started. `--version` is not one of them: inside a pinned
/// repository it names the version that will run there.
const UNPINNED: [&[&str]; 5] = [
    &["init"],
    &["doctor"],
    &["pin", "set"],
    &["self", "install"],
    &["forge", "set"],
];

/// The commands that run under the `ns` that was started where the pin cannot be found.
const REFUSED: [&[&str]; 2] = [
    &["hook", "run", "pre-tool"],
    &["hook", "run", "session-start"],
];

const NOUN_VERB: &str = "0.12.0";

const CONTAINED: &str = "0.19.0";

/// Every command of the versions before [`NOUN_VERB`].
const OLD: [&str; 33] = [
    "auto",
    "check",
    "config forge",
    "define",
    "doctor",
    "eval review",
    "eval verify",
    "eval replay",
    "eval add review",
    "eval add replay",
    "eval suggest",
    "grades",
    "hook session-start",
    "hook pre-tool",
    "improve",
    "init",
    "log",
    "plan",
    "retro",
    "run",
    "runner install",
    "runner remove",
    "self install",
    "status",
    "sync",
    "triage",
    "troubleshoot",
    "upgrade",
    "wait",
    "workspace new",
    "workspace remove",
    "help",
    "--help",
];

/// Returns when this `ns` is the one to run the command. It looks at the arguments before they are
/// parsed, because the pinned version may have commands and flags this one has not.
pub fn run(args: &[OsString]) -> Result<()> {
    let words: Vec<&str> = args.iter().skip(1).map_while(|arg| arg.to_str()).collect();
    let skipped = UNPINNED.iter().any(|unpinned| words.starts_with(unpinned))
        || std::env::var_os("NS_DISPATCHED").is_some()
        || std::env::var_os("NS_DEV").is_some();
    if skipped {
        return Ok(());
    }
    let top = match vcs::get().workspace_find(&std::env::current_dir()?) {
        Ok(top) => top,
        Err(e) if e.is::<vcs::NoCheckout>() || not_installed(&e) => return Ok(()),
        // The harness takes a hook that stops for one with nothing to say: a merge would go on, and a
        // session that starts would not be told what is wrong.
        Err(_) if REFUSED.iter().any(|hook| words.starts_with(hook)) => return Ok(()),
        Err(e) => return Err(e.context("cannot tell which ns this repository is pinned to")),
    };
    let Some(pinned) = manifest::pin_read(&top)?.version else {
        return Ok(());
    };
    let own = env!("CARGO_PKG_VERSION");
    if pinned == own {
        return Ok(());
    }
    // A session can write the pin, and the evals an older version starts have no containment.
    if containment::place_find() == Place::Session
        && words.starts_with(&["eval", "run"])
        && version_before(&pinned, CONTAINED)
    {
        bail!(
            "this repository is pinned to ns {pinned}, whose sessions are not contained as they \
             are from {CONTAINED} on, so a session cannot start its evals. Run them yourself."
        );
    }
    let binary = versions::binary(&versions::home()?, &pinned)?;
    if !binary.is_file() {
        bail!(
            "this repository is pinned to ns {pinned}, which is not installed (this is ns {own}). \
             Run `ns self install {pinned}`, or `ns pin set` to pin this version."
        );
    }
    if spelled_old(&pinned) {
        if let Some(command) = spelling_new(&words) {
            bail!(
                "this repository is pinned to ns {pinned}, which does not know `ns {command}`: \
                 its commands are spelled the old way. Nothing was changed. Run `ns pin set` to \
                 pin this version, then run the command again."
            );
        }
    }
    let mut next = Process::new(binary);
    next.args(args.iter().skip(1)).env("NS_DISPATCHED", "1");
    Err(os::get().process_replace(next))
}

fn not_installed(e: &anyhow::Error) -> bool {
    e.downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

pub fn spelled_old(version: &str) -> bool {
    version != env!("CARGO_PKG_VERSION") && version_before(version, NOUN_VERB)
}

fn version_before(version: &str, other: &str) -> bool {
    let numbers = |v: &str| -> Vec<u64> {
        v.split(['-', '+'])
            .next()
            .unwrap_or_default()
            .split('.')
            .map(|part| part.parse().unwrap_or(0))
            .collect()
    };
    numbers(version) < numbers(other)
}

fn spelling_new(words: &[&str]) -> Option<String> {
    use clap::CommandFactory;
    let old = OLD.iter().any(|command| {
        let command: Vec<&str> = command.split(' ').collect();
        words.starts_with(&command)
    });
    if old {
        return None;
    }
    let (noun, verb) = (words.first()?, words.get(1)?);
    crate::Cli::command()
        .find_subcommand(noun)?
        .find_subcommand(verb)
        .map(|_| format!("{noun} {verb}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_only_this_version_has_is_a_new_spelling() {
        assert_eq!(
            spelling_new(&["unit", "run", "5"]).as_deref(),
            Some("unit run")
        );
        assert_eq!(
            spelling_new(&["runner", "start"]).as_deref(),
            Some("runner start")
        );
        assert_eq!(
            spelling_new(&["eval", "add", "abc", "5", "x"]).as_deref(),
            Some("eval add")
        );
        assert_eq!(
            spelling_new(&["pin", "set", "--help"]).as_deref(),
            Some("pin set")
        );
    }

    #[test]
    fn a_command_an_old_version_has_or_neither_has_is_not_a_new_spelling() {
        for words in [
            &["run", "5"][..],
            &["workspace", "new", "5"],
            &["runner", "install"],
            &["eval", "suggest"],
            &["eval", "add", "review", "abc"],
            &["--version"],
            &["--help"],
            &["help"],
            &["frobnicate"],
            &["unit"],
            &["unit", "frobnicate"],
            &[],
        ] {
            assert_eq!(spelling_new(words), None, "{words:?}");
        }
    }

    #[test]
    fn versions_compare_by_their_numbers() {
        assert!(version_before("0.11.0", "0.12.0"));
        assert!(version_before("0.9.3", "0.12.0"));
        assert!(!version_before("0.12.0", "0.12.0"));
        assert!(!version_before("0.12.0-rc.1", "0.12.0"));
        assert!(!version_before("1.0.0", "0.12.0"));
    }
}
