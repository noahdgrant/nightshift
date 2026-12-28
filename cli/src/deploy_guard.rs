//! Asks a person before a session runs a command that the deploy page guards. The harness's own
//! question is the authorization: the session cannot answer it, and needs nothing kept that it
//! could write itself.
//!
//! It reads the text of a shell command, and what a tool that merges a change request is given, and
//! no more. It cannot see what a script or an alias runs, what a variable or a substitution stands
//! for, another spelling of the same command, or any other tool that is no shell. A session can also edit the page or the harness's settings. So it catches a
//! mistake, and is no replacement for branch rules and for keeping credentials from sessions.

use std::path::Path;

use globset::GlobBuilder;

use crate::containment::Place;
use crate::deploy_page;
use crate::forge::{
    ChangeRequestName, ChangeRequestVerb, Forge, MergeAsked, MergeRead, MergeTarget,
};
use crate::harness::{Decision, Prompts, ShellCommand};
use crate::os::{shell_named, Os, COMPOUND_WORDS, RUNNERS};

/// How a line of the page starts that guards the merge of a change request, not a command.
const MERGE: &str = "merge:";

/// What one line of the page guards.
#[derive(Debug, PartialEq, Eq)]
enum Guarded {
    /// A command that starts with these words.
    Command(Vec<String>),
    /// The merge of a change request from a branch like this.
    Merge(String),
}

/// Reads `line` as a session's command is read, so without its comment, its quoting and the
/// variables set before it. `None` when it is not one command, or not one branch.
fn guarded_read(os: &dyn Os, line: &str) -> Option<Guarded> {
    let (merge, rest) = match line.strip_prefix(MERGE) {
        Some(rest) => (true, rest),
        None => (false, line),
    };
    let mut commands = os.script_commands(rest);
    let mut words = commands.pop()?;
    if !commands.is_empty() {
        return None;
    }
    if merge {
        let branch = words.pop()?;
        return words.is_empty().then_some(Guarded::Merge(branch));
    }
    // What follows the guarded words is free, and may be nothing.
    while words.last().is_some_and(|word| word == "*") {
        words.pop();
    }
    (!words.is_empty()).then_some(Guarded::Command(words))
}

/// What is wrong with a line of the page, which would then guard nothing, or `None`.
pub fn line_fault(os: &dyn Os, line: &str) -> Option<&'static str> {
    const PLAIN: &str = "is not the plain words of one command, or `merge: <branch>`; write `*` for a part that changes";
    if line.contains(['<', '>', '$', '&', '|', ';', '(', ')', '`']) {
        return Some(PLAIN);
    }
    match guarded_read(os, line) {
        None => Some(PLAIN),
        Some(Guarded::Merge(_)) => None,
        Some(Guarded::Command(words)) => {
            let program = &words[0];
            // The mark or number of a list, another word than `merge:`, or a line quoted whole.
            let number = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
            let no_program = program == "*"
                || program.starts_with('-')
                || program.ends_with(':')
                || program.strip_suffix('.').is_some_and(number)
                || program.contains(char::is_whitespace);
            no_program.then_some(PLAIN)
        }
    }
}

/// What the page of the checkout at `root` says about a session running `call` in `dir`: `None`
/// when it guards none of its commands, or there is no page to read.
pub fn decide(
    os: &dyn Os,
    forge: &dyn Forge,
    call: &ShellCommand,
    dir: &Path,
    root: &Path,
    place: Place,
) -> Option<Decision> {
    let guards = guards_read(os, root);
    let mut merges = Merges::default();
    let found = commands_find(os, &call.script).iter().find_map(|words| {
        let found = guard_find(forge, dir, &guards, words, &mut merges);
        merges.branch_moved |= words.iter().skip(1).any(|w| MOVES.contains(&w.as_str()));
        found
    })?;
    Some(person_ask(place, call.prompts, &found, YES))
}

const YES: &str = "Say yes only if that page lets you authorize it and you know what goes out.";

/// The page of the checkout at `root`, when there is one that can be read.
fn page_read(root: &Path) -> Option<String> {
    match std::fs::read(root.join(deploy_page::PATH)) {
        Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!(
                    "ns: cannot read {}, so it guards no command: {e}",
                    deploy_page::PATH
                );
            }
            None
        }
    }
}

/// The guards of the page of the checkout at `root`, each with its line, or none.
fn guards_read(os: &dyn Os, root: &Path) -> Vec<(String, Guarded)> {
    let page = page_read(root).unwrap_or_default();
    let lines = deploy_page::guarded_lines(&page).unwrap_or_default();
    lines
        .into_iter()
        .filter_map(|line| Some((line.to_string(), guarded_read(os, line)?)))
        .collect()
}

/// The branches whose merge `guards` hold.
fn branches_guarded(guards: &[(String, Guarded)]) -> Vec<&str> {
    guards
        .iter()
        .filter_map(|(_, guard)| match guard {
            Guarded::Merge(branch) => Some(branch.as_str()),
            Guarded::Command(_) => None,
        })
        .collect()
}

/// What the page of the checkout at `root` says about a merge a session in `dir` has `asked` of a
/// tool that is no shell: `None` when it does not guard that. It asks the forge only when the page
/// guards a merge.
pub fn tool_decide(
    os: &dyn Os,
    forge: &dyn Forge,
    asked: &MergeAsked,
    dir: &Path,
    root: &Path,
    place: Place,
    prompts: Prompts,
) -> Option<Decision> {
    let guards = guards_read(os, root);
    let branches = branches_guarded(&guards);
    if branches.is_empty() {
        return None;
    }
    let seen = match &asked.target {
        MergeTarget::Known(at) => forge.change_request_see(dir, at).ok().map(|seen| {
            // The tool may look from another directory than this hook does.
            let same = at.anywhere() || asked.commit.as_ref() == Some(&seen.commit);
            (seen.head.branch, same && asked.read == MergeRead::Whole)
        }),
        MergeTarget::Unknown => None,
    };
    let found = match seen {
        Some((branch, sure)) => match merge_found(&branches, &branch) {
            Some(found) => found,
            None if sure => return None,
            None => merge_unknown(&branches, TOOL_FORM),
        },
        None => merge_unknown(&branches, TOOL_FORM),
    };
    Some(person_ask(place, prompts, &found, YES))
}

/// What is said of a merge by a tool when the forge gave no answer in time.
pub fn unanswered(place: Place, prompts: Prompts) -> Decision {
    let found = format!(
        "{} guards a merge, and the forge did not say in time which branch this merges.",
        deploy_page::PATH
    );
    person_ask(place, prompts, &found, YES)
}

const COMMAND_FORM: &str = "Written as `gh pr merge <number>`, with no option but `--squash`, `--merge`, `--rebase`, `--delete-branch` or `--match-head-commit <commit>`, it can be looked up.";

const TOOL_FORM: &str = "Asked with the number and the repository of one change request, and nothing else but how to merge it and its newest commit, it can be looked up.";

/// What is said of the merge of `branch` when one of `branches` guards it.
fn merge_found(branches: &[&str], branch: &str) -> Option<String> {
    let guard = branches.iter().find(|guard| like(guard, branch))?;
    Some(format!(
        "{} guards `{MERGE} {guard}`, and this merges the change request of `{branch}`.",
        deploy_page::PATH
    ))
}

/// What is said of a merge of which the branch cannot be told. `form` says how it could be.
fn merge_unknown(branches: &[&str], form: &str) -> String {
    format!(
        "{} guards `{MERGE} {}`, and it is not known which branch this merges. {form}",
        deploy_page::PATH,
        branches.join("`, `")
    )
}

/// Has a person asked about what was `found` in a command, or refuses it where the question would
/// not reach one. `yes` says when to say yes.
pub fn person_ask(place: Place, prompts: Prompts, found: &str, yes: &str) -> Decision {
    match (place, prompts) {
        (Place::Outside, Prompts::Shown) => Decision::Ask(format!(
            "{found} {yes} (To the session: a person answers this. If nobody can, do not look for another way to run it: stop, and leave the command to a person.)"
        )),
        (Place::Outside, Prompts::Skipped) => Decision::Refuse(format!(
            "{found} A person must be asked first, and this session's permission mode may skip the question. Do not look for another way to run it: a person runs it, or changes the mode so that they are asked."
        )),
        (Place::Session, _) => Decision::Refuse(format!(
            "{found} A person must be asked first, and nobody is there in a session ns started. Do not look for another way to run it: say in your reply that a person must."
        )),
    }
}

/// Each command of `script` that a guard is compared with: its simple commands, and for one that
/// runs another, such as `sudo` or `if`, each command that may start in its words, those a shell is
/// given as one word included.
pub fn commands_find(os: &dyn Os, script: &str) -> Vec<Vec<String>> {
    let commands = os.script_commands(script).into_iter();
    commands
        .flat_map(|words| command_find(os, words, script.len()))
        .collect()
}

/// [`commands_find`] for `words`, one command of a script of `length` bytes.
pub fn command_find(os: &dyn Os, words: Vec<String>, length: usize) -> Vec<Vec<String>> {
    let mut found = Vec::new();
    if words
        .first()
        .is_some_and(|w| RUNNERS.contains(&file_name(w)) || COMPOUND_WORDS.contains(&w.as_str()))
    {
        for (at, word) in words.iter().enumerate().skip(1) {
            found.push(words[at..].to_vec());
            // Shorter than the script, so this ends.
            if words[..at].iter().any(|w| shell_named(w))
                && word.contains(char::is_whitespace)
                && word.len() < length
            {
                found.extend(commands_find(os, word));
            }
        }
    }
    found.push(words);
    found
}

/// Words of a command that may leave the checkout on another branch.
const MOVES: [&str; 3] = ["checkout", "co", "switch"];

/// What is known of the merges of a script, from its commands so far.
#[derive(Default)]
struct Merges {
    /// The change requests the forge was asked about, with their branches when it said.
    looked_up: Vec<(ChangeRequestName, Option<String>)>,
    /// A command before may have moved the checkout to another branch, so what the forge says now
    /// of the change request of the current one is not what will be merged.
    branch_moved: bool,
}

/// Says which of `guards` the command `words` meets.
fn guard_find(
    forge: &dyn Forge,
    dir: &Path,
    guards: &[(String, Guarded)],
    words: &[String],
    merges: &mut Merges,
) -> Option<String> {
    let page = deploy_page::PATH;
    for (line, guard) in guards {
        match guard {
            Guarded::Command(guard) if command_meets(guard, words) => {
                return Some(format!("{page} guards `{line}`, and this runs it."));
            }
            Guarded::Command(_) | Guarded::Merge(_) => {}
        }
    }
    let branches = branches_guarded(guards);
    if branches.is_empty() {
        return None;
    }
    let action = forge.change_request_action_read(words)?;
    match action.verb {
        ChangeRequestVerb::Merge => {}
        ChangeRequestVerb::Close => return None,
    }
    let known = merges
        .looked_up
        .iter()
        .find(|(name, _)| *name == action.name);
    let branch = match known {
        _ if merges.branch_moved && action.name == ChangeRequestName::CurrentBranch => None,
        Some((_, branch)) => branch.clone(),
        None => {
            let found = forge.change_request_find(dir, &action.name).ok();
            let branch = found.map(|found| found.branch);
            merges.looked_up.push((action.name, branch.clone()));
            branch
        }
    };
    if let Some(branch) = &branch {
        if let Some(found) = merge_found(&branches, branch) {
            return Some(found);
        }
        // One that is not read whole may merge another than the one that was looked up.
        if forge.change_request_action_sure(dir, words) {
            return None;
        }
    }
    Some(merge_unknown(&branches, COMMAND_FORM))
}

/// Whether `words` start with the words of `guard`: the same program, wherever it is, then each word
/// in its order. Options of the command may stand between them, each with a value of its own.
fn command_meets(guard: &[String], words: &[String]) -> bool {
    let (Some((program, guard)), Some((first, words))) = (guard.split_first(), words.split_first())
    else {
        return false;
    };
    if !like(file_name(program), file_name(first)) {
        return false;
    }
    let mut words = words.iter();
    guard.iter().all(|wanted| {
        let mut value_may_follow = false;
        for word in words.by_ref() {
            if like(wanted, word) {
                return true;
            }
            // `+` starts the toolchain of `cargo`.
            let option = word.starts_with(['-', '+']);
            if !option && !value_may_follow {
                return false;
            }
            value_may_follow = option && !word.contains('=');
        }
        false
    })
}

pub fn file_name(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

/// Whether `text` is `pattern`, in which `*` stands for any text and nothing else is special.
fn like(pattern: &str, text: &str) -> bool {
    let parts: Vec<String> = pattern.split('*').map(globset::escape).collect();
    GlobBuilder::new(&parts.join("*"))
        .build()
        .is_ok_and(|glob| glob.compile_matcher().is_match(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::os;

    fn meets(guard: &str, command: &str) -> bool {
        let words: Vec<String> = command.split(' ').map(String::from).collect();
        let Some(Guarded::Command(guard)) = guarded_read(os::get().as_ref(), guard) else {
            panic!("{guard} is no command")
        };
        command_meets(&guard, &words)
    }

    #[test]
    fn a_command_meets_a_guard_whose_words_it_starts_with_options_between_them_aside() {
        for (guard, command) in [
            ("cargo publish", "cargo publish"),
            ("cargo publish", "cargo publish -p a --locked"),
            ("cargo publish", "cargo +nightly --locked publish"),
            ("cargo publish", "/usr/bin/cargo --config x publish"),
            (
                "./scripts/deploy.sh production",
                "scripts/deploy.sh --fast production",
            ),
            ("git push origin v*", "git -C cli push -f origin v1.2.0"),
            ("kubectl -n prod apply", "kubectl -n prod apply -f x"),
            (
                "gh workflow run release[1].yml",
                "gh workflow run release[1].yml",
            ),
            ("NODE_ENV=production npm run deploy", "npm run deploy"),
            ("AWS_PROFILE=prod ./deploy.sh", "./deploy.sh"),
            ("cargo publish # crates.io", "cargo publish"),
            ("cargo publish *", "cargo publish"),
            ("cargo publish *", "cargo publish -p a"),
            ("make 'ship'", "make ship"),
        ] {
            assert!(meets(guard, command), "{guard}: {command}");
        }
        for (guard, command) in [
            ("cargo publish", "cargo test publish"),
            ("cargo publish", "cargo"),
            ("cargo publish", "echo cargo publish"),
            ("cargo publish", "cargo --config=x test publish"),
            ("cargo publish", "cargo publisher"),
            (
                "./scripts/deploy.sh production",
                "scripts/deploy.sh staging",
            ),
            ("git push origin v*", "git push origin main"),
        ] {
            assert!(!meets(guard, command), "{guard}: {command}");
        }
    }

    #[test]
    fn a_line_that_could_guard_nothing_has_a_fault() {
        let os = os::get();
        for line in [
            "cargo publish # crates.io",
            "AWS_PROFILE=prod ./deploy.sh",
            "merge: release-please--*",
            "merge: release # of each week",
            "git push origin v*",
        ] {
            assert_eq!(line_fault(os.as_ref(), line), None, "{line}");
        }
        for line in [
            "merge:",
            "merge: a b",
            "Merge: release",
            "- cargo publish",
            "* cargo publish",
            "1. cargo publish",
            "'cargo publish'",
            "\"cargo publish\"",
            "*",
            "X=1",
            "git push origin v<version>",
            "make a && make b",
            "`cargo publish`",
        ] {
            assert!(line_fault(os.as_ref(), line).is_some(), "{line}");
        }
    }
}
