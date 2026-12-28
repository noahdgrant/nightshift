//! Keeps a session from merging a change request that is not ready: while a check on it is
//! unfinished, failed or cancelled, required or not, and once when the session has not loaded the
//! skill that says what a change needs before it merges. `[check] before_merge` turns that off.
//!
//! It reads a command as [`crate::deploy_guard`] does, and misses what that misses.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::containment::Place;
use crate::deploy_guard::{command_find, commands_find, file_name, person_ask};
use crate::finish;
use crate::forge::{ChangeRequestName, ChecksStand, Forge, MergeAsked, MergeTarget, MergeWhen};
use crate::harness::{Decision, Harness, Prompts, SavedSession};
use crate::layer::{self, Recorded};
use crate::manifest::{self, CheckBeforeMerge};
use crate::os::{assigns, compound_strip, shell_named, Os, COMPOUND_WORDS, RUNNERS};
use crate::skill::SHIP;
use crate::vcs::Vcs;

/// The harness lets a command run when its hook takes too long, so the hook answers before that.
const LIMIT: Duration = Duration::from_secs(60);

const NAMES_SHOWN: usize = 12;
const NAME_LENGTH: usize = 80;
const REASON_LENGTH: usize = 300;

pub const YES: &str = "Say yes only if you have seen that its checks passed and want it merged.";

pub const UNKNOWN: &str = "It cannot be told which change request this merges, so neither whether its checks have passed nor whether a person must merge it. Written as `gh pr merge <number>`, one command for each and with no variable, or asked of a tool with the number and the repository of one change request, it can be looked up.";

/// Commands that change neither a change request nor what a later command does, but for where it runs.
const READS: [&str; 32] = [
    ":", "[", "[[", "break", "cat", "cd", "continue", "cut", "date", "echo", "exit", "false",
    "grep", "head", "jq", "ls", "popd", "printf", "pushd", "pwd", "rg", "seq", "set", "sleep",
    "sort", "tail", "test", "tr", "true", "uniq", "wc", "yes",
];

/// Words that start or end a part of a script and run nothing themselves.
const PARTS: [&str; 8] = ["case", "done", "esac", "fi", "for", "in", "select", "}"];

const NOT_ALONE: &str = "This command does more than read before it merges. That may change what is merged or start its checks again, and the checks can only be judged as they are now. Do it first, wait until every check of the change request has finished, and then run the merge on its own.";

const AWAITED: &str = "The change request changed minutes ago and no check on it is reported yet, though this repository has checks. Wait until they are reported and have finished, and merge with a later command. When no check runs for a change like this, the merge goes through five minutes after the last change to the change request.";

/// Whether merges are held in the checkout at `root`. Settings that cannot be read turn nothing off.
pub fn wanted(root: &Path) -> bool {
    !matches!(layer::read(root), Ok(Recorded::NotSetUp))
        && manifest::check_before_merge_read(root).unwrap_or(CheckBeforeMerge::On)
            == CheckBeforeMerge::On
}

/// Whether a command of `script` merges a change request. Asks nobody.
pub fn merges(os: &dyn Os, forge: &dyn Forge, script: &str) -> bool {
    commands_find(os, script)
        .iter()
        .any(|words| forge.change_request_merge_read(words).is_some())
}

/// [`LIMIT`], or in a debug build the seconds in `NS_MERGE_GUARD_LIMIT_SECONDS`, which only a test
/// sets.
pub fn limit() -> Duration {
    let set = std::env::var("NS_MERGE_GUARD_LIMIT_SECONDS")
        .ok()
        .filter(|_| cfg!(debug_assertions));
    set.and_then(|s| s.parse().ok())
        .map_or(LIMIT, Duration::from_secs)
}

/// What is said of a merge when the forge gave no answer within [`limit`].
pub fn unanswered(place: Place, prompts: Prompts) -> Decision {
    let found = "The forge did not say in time whether the checks of this change request passed and whether a person must merge it.";
    person_ask(place, prompts, found, YES)
}

/// A merge in a script, and where it runs when that is known.
pub struct Merge {
    pub asked: MergeAsked,
    pub at: Option<PathBuf>,
}

/// A session that is about to merge.
pub struct Merging<'a> {
    pub os: &'a dyn Os,
    pub vcs: &'a dyn Vcs,
    pub forge: &'a dyn Forge,
    pub harness: &'a dyn Harness,
    pub session: Option<&'a SavedSession>,
    pub prompts: Prompts,
    pub place: Place,
    /// The top of its checkout.
    pub root: &'a Path,
    pub dir: &'a Path,
}

impl Merging<'_> {
    /// What is said of the merges in `script`, `None` when they may go ahead.
    pub fn script_decide(&self, script: &str) -> Option<Decision> {
        if let Some(refused) = self.skill_decide() {
            return Some(refused);
        }
        if !self.merges_alone(script) {
            return Some(Decision::Refuse(NOT_ALONE.to_string()));
        }
        let mut ask = None;
        for merge in self.merges_find(script) {
            match self.checks_decide(&merge.asked, merge.at.as_deref()) {
                Some(Decision::Refuse(why)) => return Some(Decision::Refuse(why)),
                Some(decision) => ask = Some(decision),
                None => {}
            }
        }
        ask
    }

    /// The merges in `script`, in their order. Asks nobody.
    pub fn merges_find(&self, script: &str) -> Vec<Merge> {
        let commands = commands_find(self.os, script);
        let fed = commands
            .iter()
            .any(|words| words.first().is_some_and(|w| file_name(w) == "xargs"));
        let elsewhere = script.contains(self.forge.repository_variable());
        let mut at = Some(self.dir.to_path_buf());
        let mut merges = Vec::new();
        for words in &commands {
            if matches!(words[0].as_str(), "cd" | "pushd" | "popd") {
                at = at.and_then(|at| directory_find(&at, words));
            }
            if let Some(mut asked) = self.forge.change_request_merge_read(words) {
                let unsure = matches!(&asked.target, MergeTarget::Known(place)
                    if ((fed || !merges.is_empty()) && place.name == ChangeRequestName::CurrentBranch)
                        || (elsewhere && !place.anywhere()));
                if unsure {
                    asked.target = MergeTarget::Unknown;
                }
                // It may delete its branch and leave the checkout on another.
                merges.push(Merge {
                    asked,
                    at: at.clone(),
                });
            }
        }
        merges
    }

    /// Whether `script` does nothing but read and merge before each merge in it.
    fn merges_alone(&self, script: &str) -> bool {
        let mut other = false;
        // In a loop, what comes after a merge also comes before the next.
        let loops = self.os.script_commands(script).iter().any(|words| {
            words
                .iter()
                .take_while(|w| COMPOUND_WORDS.contains(&w.as_str()) || *w == "for")
                .any(|w| matches!(w.as_str(), "for" | "while" | "until"))
        });
        self.alone_after(script, &mut other) && (!loops || self.alone_after(script, &mut other))
    }

    /// The same when `other` says whether something else ran before, and keeps that for what follows.
    fn alone_after(&self, script: &str, other: &mut bool) -> bool {
        self.os.script_commands(script).into_iter().all(|words| {
            let found = command_find(self.os, words.clone(), script.len());
            let merges =
                |words: &Vec<String>| self.forge.change_request_merge_read(words).is_some();
            if !found.iter().any(merges) {
                *other |= !self.only_reads(&words);
                return true;
            }
            // Those a shell is given as one word have an order of their own.
            let given = words
                .iter()
                .skip_while(|word| !shell_named(word))
                .find(|word| word.contains(char::is_whitespace) && word.len() < script.len());
            match given {
                Some(inner) => self.alone_after(inner, other),
                None => !*other,
            }
        })
    }

    /// Whether the command in `words` is known to change nothing.
    fn only_reads(&self, words: &[String]) -> bool {
        let mut words = compound_strip(words);
        while let Some((_, rest)) = words
            .split_first()
            .filter(|(first, _)| RUNNERS.contains(&file_name(first)) && !shell_named(first))
        {
            // Its options and their values.
            let own = rest.iter().take_while(|word| {
                word.starts_with(|c: char| c == '-' || c.is_ascii_digit()) || assigns(word)
            });
            words = &rest[own.count()..];
        }
        words.first().is_none_or(|first| {
            READS.contains(&file_name(first)) || PARTS.contains(&first.as_str())
        }) || self.vcs.command_only_reads(words)
            || self.forge.command_only_reads(words)
    }

    /// What is said of a merge a tool that is no shell is asked for.
    pub fn tool_decide(&self, asked: &MergeAsked) -> Option<Decision> {
        self.skill_decide()
            .or_else(|| self.checks_decide(asked, Some(self.dir)))
    }

    /// Refuses the first merge of a session that has not loaded [`SHIP`], where it is installed.
    /// When that or whether it was refused before cannot be told, it is not.
    fn skill_decide(&self) -> Option<Decision> {
        let file = Path::new(self.harness.skills_dir())
            .join(SHIP)
            .join("SKILL.md");
        if self.place == Place::Session || !self.root.join(file).is_file() {
            return None;
        }
        let session = self.session?;
        let (main, own) = session.transcripts.split_first()?;
        let main = std::fs::read(main).ok()?;
        let loaded = |raw: &[u8]| {
            self.harness
                .transcript_skill_loaded(&String::from_utf8_lossy(raw), SHIP)
        };
        if loaded(&main)? {
            return None;
        }
        for transcript in own {
            if loaded(&std::fs::read(transcript).ok()?)? {
                return None;
            }
        }
        match finish::first_time(self.vcs, self.dir, &session.id, "merge-refused") {
            Ok(true) => Some(Decision::Refuse(format!(
                "This session has not loaded the skill `{SHIP}`, which says what a change needs before it merges, a review among it. Load `{SHIP}` now and follow it from its start; it says when to merge."
            ))),
            Ok(false) => None,
            Err(e) => {
                eprintln!("ns: cannot keep that a merge was refused, so it is not: {e:#}");
                None
            }
        }
    }

    /// `at` is where the command runs, when that is known.
    fn checks_decide(&self, asked: &MergeAsked, at: Option<&Path>) -> Option<Decision> {
        let ask = |found: &str| Some(person_ask(self.place, self.prompts, found, YES));
        let MergeTarget::Known(place) = &asked.target else {
            return ask(UNKNOWN);
        };
        let at = match at {
            Some(at) => at,
            None if place.anywhere() => self.dir,
            None => return ask(UNKNOWN),
        };
        let checks = self
            .forge
            .change_request_checks_list(at, place, self.os.time_now());
        let (mut unfinished, failed, unapproved) = match checks {
            Err(e) => return ask(&unreadable(&e)),
            Ok(ChecksStand::None) => return None,
            Ok(ChecksStand::Awaited) => return Some(Decision::Refuse(AWAITED.to_string())),
            Ok(ChecksStand::Listed {
                unfinished,
                failed,
                unapproved,
            }) => (unfinished, failed, unapproved),
        };
        let mut auto = "";
        if asked.when == MergeWhen::RequirementsMet
            && failed.is_empty()
            && unapproved.is_empty()
            && !unfinished.is_empty()
        {
            match self.forge.change_request_checks_required(at, place) {
                Err(e) => return ask(&unreadable(&e)),
                Ok(required) => unfinished.retain(|name| !required.contains(name)),
            }
            auto =
                " The forge does not require these, so an automatic merge would not wait for them.";
        }
        if unfinished.is_empty() && failed.is_empty() && unapproved.is_empty() {
            return None;
        }
        let mut stands = Vec::new();
        if !unfinished.is_empty() {
            stands.push(format!("Not finished: {}.", names_show(&unfinished)));
        }
        if !failed.is_empty() {
            stands.push(format!("Failed or cancelled: {}.", names_show(&failed)));
        }
        if !unapproved.is_empty() {
            stands.push(format!(
                "A person must approve the run of: {}.",
                names_show(&unapproved)
            ));
        }
        Some(Decision::Refuse(format!(
            "Not every check on {} has passed, and a merge waits for all of them, required or not. {}{auto} Wait for the unfinished ones, see how each ended, and merge with a later command. Fix what failed, and run a cancelled check again. When a check cannot finish or pass, do not look for another way to merge: say so in your reply and leave the merge to a person. Only a person decides to turn this off, with `before_merge` under `[check]` in .nightshift/nightshift.toml.",
            match &place.name {
                ChangeRequestName::Given(name) => format!("`{}`", name_show(name)),
                ChangeRequestName::CurrentBranch => "this branch's change request".to_string(),
            },
            stands.join(" "),
        )))
    }
}

fn unreadable(e: &anyhow::Error) -> String {
    format!(
        "The forge cannot be asked whether the checks of this change request passed ({}).",
        reason_show(&format!("{e:#}"))
    )
}

/// `why` on one line and cut short, for it can hold text of a change request from outside the team.
pub fn reason_show(why: &str) -> String {
    let line = why.split_whitespace().collect::<Vec<_>>().join(" ");
    let shown = line.chars().filter(|c| !c.is_control());
    shown.take(REASON_LENGTH).collect()
}

/// Where a shell in `at` is after the `cd` in `words`, `None` when the text does not say.
fn directory_find(at: &Path, words: &[String]) -> Option<PathBuf> {
    let [_, to] = words else { return None };
    if to.starts_with(['-', '~', '+']) || to.contains(['$', '`', '*', '?', '[', '{']) {
        return None;
    }
    Some(at.join(to)).filter(|dir| dir.is_dir())
}

/// `names`, in backticks. A change request from outside the team can name its checks as it likes.
fn names_show(names: &[String]) -> String {
    let shown: Vec<String> = names
        .iter()
        .take(NAMES_SHOWN)
        .map(|name| format!("`{}`", name_show(name)))
        .collect();
    let more = match names.len().saturating_sub(NAMES_SHOWN) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    shown.join(", ") + &more
}

fn name_show(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control() && *c != '`')
        .take(NAME_LENGTH)
        .collect()
}
