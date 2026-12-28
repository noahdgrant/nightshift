//! `[merge] two_approvals`: the paths whose changes two people approve on the forge before `ns`
//! merges them. It is one more hold on a change request that waits for a person, beside
//! `CODEOWNERS`: the approval of a merge (`approvals`) still lets `ns` merge it, and only once the
//! two are there. A repository that does not set it has none of this.

use std::path::Path;

use anyhow::Result;
use toml_edit::DocumentMut;

use crate::forge::codeowners::{self, Pattern};
use crate::forge::ApprovalsGiven;
use crate::marker::{APPROVALS_END, APPROVALS_START};
use crate::vcs::{Committed, Vcs};

/// How many people approve such a change.
pub const NEEDED: usize = 2;

/// Where the setting is, relative to the repository's top.
pub const FILE: &str = ".nightshift/nightshift.toml";

/// How each hold ends, by which [`is_hold`] knows it in the run log.
const SO: &str = "so two people approve it on the forge before a person lets it merge";

/// What the repository says needs two people.
#[derive(Debug, PartialEq, Eq)]
pub enum Paths {
    /// The setting is not there or is empty: no change needs two.
    Unset,
    /// The setting cannot be read, so every change needs two.
    Unreadable {
        why: String,
    },
    Named(Vec<Named>),
}

/// One path of the setting.
#[derive(Debug, PartialEq, Eq)]
pub struct Named {
    /// The pattern as it is written.
    text: String,
    pattern: Pattern,
}

/// The paths `commit` names, which the workspace or checkout at `dir` can read. `ship` asks for the
/// base branch's newest commit, so a change cannot free itself.
pub fn read(vcs: &dyn Vcs, dir: &Path, commit: &str) -> Result<Paths> {
    Ok(of(codeowners::committed_get(vcs, dir, commit, FILE)?))
}

/// The paths a commit names when it has `found` at [`FILE`].
pub fn of(found: Committed) -> Paths {
    match found {
        Committed::Missing => Paths::Unset,
        Committed::Plain(text) => parse(&text),
        Committed::Other => Paths::Unreadable {
            why: format!("{FILE} is not a plain file"),
        },
    }
}

/// The paths in `text`, a settings file.
pub fn parse(text: &str) -> Paths {
    let unreadable = |why: String| Paths::Unreadable { why };
    let document = match text.parse::<DocumentMut>() {
        Ok(document) => document,
        Err(_) => return unreadable(format!("{FILE} is not valid TOML")),
    };
    let Some(item) = document.get("merge").and_then(|m| m.get("two_approvals")) else {
        return Paths::Unset;
    };
    let Some(list) = item.as_array() else {
        return unreadable(format!("`merge.two_approvals` in {FILE} is not a list"));
    };
    let mut named = Vec::new();
    for value in list {
        let Some(text) = value.as_str() else {
            return unreadable(format!(
                "`merge.two_approvals` in {FILE} holds something that is not a path"
            ));
        };
        match codeowners::pattern_read(text) {
            Ok(pattern) => named.push(Named {
                text: text.to_string(),
                pattern,
            }),
            Err(why) => {
                return unreadable(format!(
                    "`{text}` of `merge.two_approvals` in {FILE} cannot be read: {why}"
                ))
            }
        }
    }
    if named.is_empty() {
        return Paths::Unset;
    }
    Paths::Named(named)
}

impl Paths {
    /// Why two people must approve a change to `files`, whose paths are relative to the
    /// repository's top: one sentence for each that is named, or one for all of them when the
    /// setting cannot be read. Empty when nobody has to.
    pub fn holds(&self, files: &[String]) -> Vec<String> {
        match self {
            Paths::Unset => Vec::new(),
            Paths::Unreadable { why } => vec![format!("{why}, {SO}")],
            Paths::Named(named) => files.iter().filter_map(|f| hold_find(named, f)).collect(),
        }
    }

    /// The patterns that match none of `files`, as a misspelled one does.
    pub fn unmatched(&self, files: &[String]) -> Vec<&str> {
        let Paths::Named(named) = self else {
            return Vec::new();
        };
        named
            .iter()
            .filter(|n| !files.iter().any(|f| n.pattern.matches(f)))
            .map(|n| n.text.as_str())
            .collect()
    }

    /// The hold of a change whose files cannot be told, for there is no base branch to compare it
    /// with.
    pub fn hold_unchecked(&self) -> Option<String> {
        match self {
            Paths::Unset => None,
            Paths::Unreadable { .. } | Paths::Named(_) => Some(format!(
                "there is no base branch to tell from whether the change touches a path of \
                 `[merge] two_approvals`, {SO}"
            )),
        }
    }
}

fn hold_find(named: &[Named], file: &str) -> Option<String> {
    if let Some(found) = named.iter().find(|n| n.pattern.matches(file)) {
        let text = &found.text;
        return Some(format!(
            "{file} matches `{text}` in `[merge] two_approvals`, {SO}"
        ));
    }
    // Whatever the paths are: one person could otherwise free every path.
    (file == FILE).then(|| format!("{FILE} says which changes two people approve, {SO}"))
}

/// Whether `hold`, a reason `ship` gave, is one of these.
pub fn is_hold(hold: &str) -> bool {
    hold.ends_with(SO)
}

/// A change that not enough people have approved.
#[derive(Debug, PartialEq, Eq)]
pub struct Short {
    /// Why it needs two.
    pub hold: String,
    /// The commit they approve.
    commit: String,
    given: ApprovalsGiven,
}

impl Short {
    /// What `hold` still asks of `commit`, which `given` approved, or `None` when enough have.
    pub fn find(hold: String, commit: &str, given: ApprovalsGiven) -> Option<Short> {
        (given.by.len() < NEEDED).then(|| Short {
            hold,
            commit: commit.to_string(),
            given,
        })
    }

    /// How many approvals the change waits for, and what a person can do when they cannot come.
    pub fn waits_say(&self) -> String {
        let given = self.given.by.len();
        let by = match self.given.by.as_slice() {
            [] => String::new(),
            by => format!(" ({})", by.join(", ")),
        };
        let mut said = format!(
            "it waits for {} more of {NEEDED} approvals of commit {}: {given} counted so far{by}",
            NEEDED - given,
            self.commit
        );
        if self.given.able < NEEDED {
            said.push_str(&format!(
                ". Only {} in this repository can give one that counts, so `ns` cannot merge it: \
                 give more people write access, or merge it by hand",
                people(self.given.able)
            ));
        }
        said
    }

    /// The section of the description of `unit`'s change request that says so. The hold can name a
    /// file of the change, so it is shown as text and not as markdown.
    pub fn section(&self, unit: u64) -> String {
        format!(
            "{APPROVALS_START}\n## Two people must approve this\n\n```text\n{}\n```\n\nWhen `ns` last \
             looked, {}.\n\nAn approval of the change's author, of `ns` or of a bot does not count, \
             and after a push both are asked for again. Once they are there, `ns unit approve \
             {unit}` lets `ns` merge it.\n{APPROVALS_END}",
            self.hold.replace('`', "'").replace("<!--", "&lt;!--"),
            self.waits_say()
        )
    }
}

/// `count` people, in words.
pub fn people(count: usize) -> String {
    match count {
        1 => "1 person".to_string(),
        n => format!("{n} people"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holds(text: &str, files: &[&str]) -> Vec<String> {
        let files: Vec<String> = files.iter().map(|f| f.to_string()).collect();
        parse(text).holds(&files)
    }

    #[test]
    fn nothing_needs_two_people_unless_the_setting_names_a_path() {
        for text in [
            "",
            "[merge]\nrisk = \"hold\"\n",
            "[merge]\ntwo_approvals = []\n",
        ] {
            assert_eq!(parse(text), Paths::Unset, "{text}");
            assert!(holds(text, &["a.rs", FILE]).is_empty());
            assert_eq!(parse(text).hold_unchecked(), None);
        }
    }

    #[test]
    fn a_path_is_matched_as_codeowners_does_and_the_settings_need_two_as_well() {
        let text = "[merge]\ntwo_approvals = [\"/billing/\", \"*.sql\"]\n";
        assert_eq!(
            holds(text, &["billing/a.rs", "src/billing/a.rs", "db/x.sql", FILE]),
            [
                "billing/a.rs matches `/billing/` in `[merge] two_approvals`, so two people approve it on the forge before a person lets it merge",
                "db/x.sql matches `*.sql` in `[merge] two_approvals`, so two people approve it on the forge before a person lets it merge",
                ".nightshift/nightshift.toml says which changes two people approve, so two people approve it on the forge before a person lets it merge",
            ]
        );
        assert!(holds(text, &["src/a.rs"]).is_empty());
        assert!(parse(text).hold_unchecked().is_some_and(|h| is_hold(&h)));
    }

    #[test]
    fn a_setting_that_cannot_be_read_asks_two_people_of_every_change() {
        for (text, why) in [
            ("[merge", "is not valid TOML"),
            ("[merge]\ntwo_approvals = true\n", "is not a list"),
            ("[merge]\ntwo_approvals = [1]\n", "is not a path"),
            ("[merge]\ntwo_approvals = [\"\"]\n", "names no path"),
            ("[merge]\ntwo_approvals = [\"!a\"]\n", "`!` is not allowed"),
            ("[merge]\ntwo_approvals = [\"/a @me\"]\n", "holds no owner"),
        ] {
            let found = holds(text, &["src/a.rs"]);
            assert_eq!(found.len(), 1, "{text}");
            assert!(found[0].contains(why) && is_hold(&found[0]), "{found:?}");
        }
    }

    #[test]
    fn a_change_says_how_many_approvals_it_waits_for_and_when_they_cannot_come() {
        let short = |by: &[&str], able| {
            let by = by.iter().map(|b| b.to_string()).collect();
            Short::find("why".into(), "abc", ApprovalsGiven { by, able })
        };
        assert_eq!(short(&["ann", "bob"], 2), None);
        assert_eq!(
            short(&["ann"], 3).unwrap().waits_say(),
            "it waits for 1 more of 2 approvals of commit abc: 1 counted so far (ann)"
        );
        assert_eq!(
            short(&[], 0).unwrap().waits_say(),
            "it waits for 2 more of 2 approvals of commit abc: 0 counted so far. Only 0 people in this repository can give one that counts, so `ns` cannot merge it: give more people write access, or merge it by hand"
        );
    }

    #[test]
    fn a_file_name_cannot_close_the_section_or_its_block() {
        let hold = format!("a```{APPROVALS_END} matches");
        let given = ApprovalsGiven {
            by: vec![],
            able: 2,
        };
        let shown = Short::find(hold, "abc", given).unwrap().section(5);
        assert_eq!(shown.matches(APPROVALS_END).count(), 1);
        assert_eq!(shown.matches("```").count(), 2);
    }
}
