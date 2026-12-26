//! What a session that runs unattended is kept from: the commands whose effect cannot be undone
//! or that let a change out, those of `ns` that decide what merges or runs, and the files that
//! hold a person's credentials. The forge and the version control say theirs; the rest is here. A
//! harness turns the list into its own rules.
//!
//! The rules match a command as it is written, so another way to write it gets past them. They are
//! not a boundary, and `ns` does not try to make them one by reading shell scripts itself.

use std::ffi::OsString;

use anyhow::{bail, Result};

use crate::harness::SESSION_ENV;
use crate::{forge, vcs};

/// What one tool has that a session is kept from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guarded {
    /// The commands, each by the words it starts with.
    pub commands: &'static [&'static str],
    /// The files it may not read. A path starts with `~/` or `/` and may hold `**`; one that ends
    /// in `/` is a whole directory.
    pub files: &'static [&'static str],
    /// The files it may not write, as paths of the same shape.
    pub kept: &'static [&'static str],
}

/// The commands of `ns` a session it started may run: they read, or change only the workspace.
/// `eval run` starts sessions, each in a temporary directory and with the rules this one has.
const NS_ALLOWED: [&str; 19] = [
    "check",
    "doctor",
    "eval add",
    "eval run",
    "eval suggest",
    "event list",
    "grade list",
    "hook run",
    "replay add",
    "repository sync",
    "scan list",
    "session list",
    "session show",
    "unit list",
    "unit log",
    "unit show",
    "unit wait",
    "help",
    "--help",
];

/// Those that can lead to a merge, or to a review less strict than this version's: they approve,
/// start a run, answer for the session of a supervised one, or make an older `ns` run. The last
/// three are how the versions before 0.12.0 spell `runner start`, `unit run` and `pin set`.
///
/// `ns` refuses them and so does a rule of the harness, which holds when a session takes away its
/// mark. Such a rule holds in every repository, a scratch one included, so a command belongs here
/// only when it leads to a merge; `docs/agents/how-to-run.md` names these.
pub const NS_MERGING: &[&str] = &[
    "ns pin set",
    "ns runner install",
    "ns runner start",
    "ns self install",
    "ns session end",
    "ns session start",
    "ns unit approve",
    "ns unit run",
    "ns auto",
    "ns run",
    "ns upgrade",
];

/// The rest a session may not run: they file, hold, stop or hand on a unit or a session, or change
/// what `ns` does. Only `ns` refuses them, so a session can try a change to one in a scratch
/// repository.
const NS_REFUSED: &[&str] = &[
    "ns forge set",
    "ns grade improve",
    "ns init",
    "ns replay run",
    "ns runner remove",
    "ns runner stop",
    "ns scan run",
    "ns session stop",
    "ns signal run",
    "ns unit define",
    "ns unit grade",
    "ns unit hold",
    "ns unit new",
    "ns unit plan",
    "ns unit release",
    "ns unit stop",
    "ns unit triage",
    "ns unit troubleshoot",
    "ns workspace new",
    "ns workspace prune",
    "ns workspace remove",
];

/// What `ns` itself has: the commands, and where it keeps its settings of this machine and the
/// versions it hands over to.
const NS: Guarded = Guarded {
    commands: NS_MERGING,
    files: &[],
    kept: &["~/.config/nightshift/", "~/.local/share/nightshift/"],
};

/// Refuses the command `args` give `ns` when a session that `ns` started runs it and it is not
/// one such a session may run. A command nobody has listed is refused. It looks at the words
/// before they are parsed, so it comes before the hand-over to a pinned version that may not look.
pub fn command_check(args: &[OsString], place: Place) -> Result<()> {
    let words: Vec<_> = args.iter().skip(1).map(|a| a.to_string_lossy()).collect();
    // A noun with no verb only lists its verbs. `ns init` has none and does its work, so a word
    // counts as a noun only when a command is listed under it.
    let is_noun = |word: &str| {
        let refused = NS_REFUSED.iter().chain(NS_MERGING);
        let refused = refused.filter_map(|c| c.strip_prefix("ns "));
        let mut listed = NS_ALLOWED.iter().copied().chain(refused);
        listed.any(|c| c.split_once(' ').is_some_and(|(noun, _)| noun == word))
    };
    let help = words.get(1).is_none_or(|w| w == "--help" || w == "-h");
    let noun_only = help && words.first().is_some_and(|w| is_noun(w));
    let allowed = match place {
        Place::Outside => true,
        Place::Session => {
            words.first().is_none_or(|w| w.starts_with('-'))
                || noun_only
                || NS_ALLOWED.iter().any(|command| {
                    command
                        .split(' ')
                        .eq(words.iter().take(command.split(' ').count()))
                })
        }
    };
    if !allowed {
        bail!(
            "`ns {}` is not for a session that ns started: a unit's session does its own work, and \
             ns or a person decides what is approved, merged, started or set. Nothing was changed.",
            words.iter().take(2).map(AsRef::as_ref).collect::<Vec<&str>>().join(" ")
        );
    }
    Ok(())
}

/// Where a command of `ns` was started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// By a person, or by a session a person drives.
    Outside,
    /// In a session `ns` started, which it marks with [`SESSION_ENV`].
    Session,
}

/// Where this process was started. The mark set to nothing is no mark.
pub fn place_find() -> Place {
    match std::env::var_os(SESSION_ENV) {
        Some(mark) if !mark.is_empty() => Place::Session,
        Some(_) | None => Place::Outside,
    }
}

/// What no seam of `ns` stands for.
const OTHER_TOOLS: Guarded = Guarded {
    commands: &[
        "cargo publish",
        "npm publish",
        "pnpm publish",
        "yarn publish",
        "yarn npm publish",
        "twine upload",
        "uv publish",
        "poetry publish",
        "gem push",
        "docker push",
        "podman push",
    ],
    files: &[
        "~/.ssh/",
        "~/.gnupg/",
        "~/.aws/",
        "~/.azure/",
        "~/.config/gcloud/",
        "~/.kube/",
        "~/.docker/config.json",
        "~/.local/share/keyrings/",
        "~/.password-store/",
        "~/.netrc",
        "~/.npmrc",
        "~/.pypirc",
        "~/.cargo/credentials.toml",
        "~/.cargo/credentials",
    ],
    kept: &[],
};

/// Everything a session that runs unattended is kept from, whatever the harness.
pub fn guarded_list() -> Vec<Guarded> {
    vec![
        vcs::get().guarded_get(),
        forge::get().guarded_get(),
        NS,
        OTHER_TOOLS,
    ]
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    fn check(command: &str, place: Place) -> Result<()> {
        let args: Vec<OsString> = command.split(' ').map(OsString::from).collect();
        command_check(&args, place)
    }

    /// Every command of `ns`, as `ns <noun> <verb>`.
    fn commands_list() -> Vec<String> {
        let cli = crate::Cli::command();
        let mut list = Vec::new();
        for noun in cli.get_subcommands() {
            let verbs: Vec<_> = noun.get_subcommands().map(|v| v.get_name()).collect();
            if verbs.is_empty() {
                list.push(format!("ns {}", noun.get_name()));
            }
            list.extend(verbs.iter().map(|v| format!("ns {} {v}", noun.get_name())));
        }
        list
    }

    #[test]
    fn every_command_is_either_allowed_or_refused_in_a_session_and_nothing_else_is_listed() {
        let commands = commands_list();
        for command in &commands {
            let allowed = NS_ALLOWED.contains(&&command[3..]);
            let refused = NS_REFUSED.contains(&command.as_str());
            let merging = NS_MERGING.contains(&command.as_str());
            let lists = [allowed, refused, merging].iter().filter(|l| **l).count();
            assert_eq!(lists, 1, "{command}: {allowed} {refused} {merging}");
            assert_eq!(check(command, Place::Session).is_ok(), allowed, "{command}");
            assert!(check(command, Place::Outside).is_ok(), "{command}");
        }
        let old = NS_MERGING.iter().filter(|c| c.split(' ').count() == 2);
        assert_eq!(
            commands.len() + old.count(),
            NS_ALLOWED.len() - 2 + NS_REFUSED.len() + NS_MERGING.len()
        );
    }

    #[test]
    fn what_can_forge_a_review_or_run_an_older_ns_is_among_the_commands_that_lead_to_a_merge() {
        for command in [
            "ns session start",
            "ns session end",
            "ns pin set",
            "ns self install",
            "ns run",
            "ns auto",
            "ns upgrade",
        ] {
            assert!(NS_MERGING.contains(&command), "{command}");
            assert!(check(command, Place::Session).is_err(), "{command}");
        }
    }

    #[test]
    fn a_session_may_ask_for_help_and_not_run_a_command_nobody_listed() {
        for command in ["ns", "ns --version", "ns unit", "ns unit --help"] {
            assert!(check(command, Place::Session).is_ok(), "{command}");
        }
        for command in ["ns unit merge 5", "ns new", "ns init", "ns init --factory"] {
            assert!(check(command, Place::Session).is_err(), "{command}");
        }
    }
}
