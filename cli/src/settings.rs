use std::path::Path;

use anyhow::{Context, Result};
use toml_edit::{DocumentMut, Item, Table};

use crate::layer::Layer;

pub enum DefaultValue {
    Value(&'static str),
    Unset {
        example: &'static str,
        meaning: &'static str,
    },
}

pub struct Setting {
    /// `""` is the top of the file, before every table.
    pub table: &'static str,
    pub key: &'static str,
    pub default: DefaultValue,
    pub comment: &'static str,
}

impl Setting {
    pub fn name(&self) -> String {
        if self.table.is_empty() {
            self.key.to_string()
        } else {
            format!("{}.{}", self.table, self.key)
        }
    }

    fn unset_line(&self) -> Option<String> {
        match self.default {
            DefaultValue::Value(_) => None,
            DefaultValue::Unset { example, meaning } => {
                Some(format!("# {} = {example}  # unset: {meaning}", self.key))
            }
        }
    }
}

const fn set(
    table: &'static str,
    key: &'static str,
    default: &'static str,
    comment: &'static str,
) -> Setting {
    Setting {
        table,
        key,
        default: DefaultValue::Value(default),
        comment,
    }
}

const fn unset(
    table: &'static str,
    key: &'static str,
    example: &'static str,
    meaning: &'static str,
    comment: &'static str,
) -> Setting {
    Setting {
        table,
        key,
        default: DefaultValue::Unset { example, meaning },
        comment,
    }
}

/// In the order the file shows them. Within a table, the keys with no default come first, because
/// they are written just under the table's header.
pub const SETTINGS: &[Setting] = &[
    set("", "harness", "[\"claude\"]", "The harnesses that run the sessions: a list of harness names; only \"claude\" is supported."),
    unset("run", "env", "{ SCCACHE_BASEDIRS = \"{workspace}\" }", "they get only ns's own environment", "Variables each unit's sessions and checks get in its workspace, read from the main checkout: a table of strings that may name {unit}, {workspace} and {env:NAME}, NAME's value in ns's own environment."),
    unset("run", "min_free_disk", "\"20G\"", "the disk is not looked at", "Free space the filesystem of the workspaces must have before a unit starts: a size such as \"20G\", a whole number and K, M, G or T; a unit below it waits."),
    set("run", "max_attempts", "3", "Attempts a state may spend before its unit is stuck: a whole number of at least 1. `--max-attempts` wins over it."),
    set("run", "max_running", "1", "Units that run at once in the repository, however they are started: a whole number of at least 1. A unit past it waits for one to end."),
    set("run", "one_unit_per_area", "true", "Whether a unit waits to start while another unit that shares one of its `area:` labels has started and not merged: true or false."),
    set("run", "rebase_on_resume", "true", "Whether a unit is rebased onto a base branch that moved when it resumes in build or review and before each review: true or false; false leaves the new base to ship."),
    set("run", "transcript_days", "7", "Days a session's transcript is kept: a whole number; 0 keeps them for ever."),
    set("review", "sessions", "1", "Reviewers that share the six review areas, for a unit and in a session you start: 1, 3 or 6. What you ask for in that session wins."),
    set("review", "verifiers", "1", "The most agents that check each finding of a review, for a unit and in a session you start: a whole number; 0 turns the check off. What you ask for in that session wins."),
    set("review", "max_rounds", "5", "Rounds a unit's review gets before its open findings go to a person: a whole number of at least 1."),
    unset("merge", "two_approvals", "[\"/billing/\"]", "no change needs two people", "Paths whose changes `ns` merges only once two people have approved them on the forge: a list of patterns as `CODEOWNERS` writes them, read on the base branch."),
    set("merge", "queue", "true", "Whether ship serializes merges, one unit at a time under a lock; a conflicting change request is rebased either way: true or false."),
    set("merge", "reserve_after_conflict", "true", "Whether a unit that a rebase conflict in ship sent back to build merges next, while the others wait for it in ship: true or false; false lets units merge in the order they are ready. Needs `queue = true`."),
    set("merge", "max_base_moves", "3", "Times the base branch may move while one change request is merged before the unit is stuck: a whole number of at least 1."),
    set("merge", "risk", "\"record\"", "What the risk classifier's answer on a change `ns` is about to merge does: \"off\" asks no session, \"record\" writes the answer to the run log, \"hold\" also leaves a change it holds for a person. It is read on the base branch. `ns replay run --risk` shows what it would have held."),
    set("ship", "ci_timeout_seconds", "1800", "Seconds ship waits for the change request's checks: a whole number above 0. `--ci-timeout-seconds` wins over it."),
    set("ship", "recheck_locally", "true", "Whether ship runs the checks itself on a branch it rebased before it pushes: true or false; false leaves it to the change request's checks. false can spend CI time on a change that fails; true holds the merge lock for two runs."),
    unset("conventions", "conventional_titles", "true", "nobody has answered, and `ns init` asks", "Whether the title of each commit and change request is a Conventional Commit: true or false. `AGENTS.md` says what each convention asks, and the factory needs all of them."),
    unset("conventions", "conventional_titles_check", "{ workflow = \".github/workflows/titles.yml\", name = \"Titles\" }", "the workflow `ns init` writes checks it", "A workflow of the repository's own that checks the titles, in place of the one `ns init` writes: its path and the name its check reports."),
    unset("conventions", "closes_issue", "true", "nobody has answered, and `ns init` asks", "Whether each change closes an issue: true or false."),
    unset("conventions", "closes_issue_check", "{ workflow = \".github/workflows/closes-issue.yml\", name = \"Closes an issue\" }", "the workflow `ns init` writes checks it", "A workflow of the repository's own that checks that each change closes an issue, in place of the one `ns init` writes: its path and the name its check reports."),
    unset("conventions", "one_commit", "true", "nobody has answered, and `ns init` asks", "Whether a change request holds exactly one commit: true or false."),
    unset("conventions", "one_commit_check", "{ workflow = \".github/workflows/commits.yml\", name = \"Commits\" }", "the workflow `ns init` writes checks it", "A workflow of the repository's own that checks that a change request holds one commit, in place of the one `ns init` writes: its path and the name its check reports."),
    unset("check", "tools", "[\"cargo\"]", "no tool is checked", "Commands the checks need, which `ns doctor` runs with `--version`: a list of command names."),
    set("check", "before_finish", "true", "Whether a session a person drives that changed files is told to run the checks before it finishes, by hooks `ns init` and `ns repository sync` install: true or false."),
    set("check", "before_merge", "true", "Whether a session is kept from merging a change request while a check on it, required or not, is unfinished, failed or cancelled, and told once to load `ns-sdlc-ship` first, by a hook `ns init` and `ns repository sync` install: true or false; with false a session can merge what CI has not passed, unless the forge requires the check. The hook also asks a person before a session merges a change to a path with an owner; with false it does so only where the hooks of `[supervise]` are on."),
    set("check", "tools_timeout_seconds", "30", "Seconds `ns doctor` waits for each tool's `--version`: a whole number above 0."),
    set("init", "templates", "true", "Whether `ns init` writes a change request template and issue forms in a repository that has none: true or false; false leaves them out for good."),
    unset("ui", "paths", "[\"web/**\"]", "no file is UI, and the review takes no screenshots", "Globs of the files of the repository's web UI, whose change the review shows in screenshots: a list of globs."),
    unset("ui", "start", "\"npm start\"", "the browser tests start the app", "The command that starts the app for the review to look at: a command line, set with `url`."),
    unset("ui", "url", "\"http://localhost:3000\"", "the browser tests reach the app", "The address of the started app: a URL, set with `start`."),
    unset("ui", "setup", "\"npm run seed\"", "nothing is run", "The command that makes the started app ready to look at, such as seeding an account: a command line."),
    unset("ui", "tests", "\"npx playwright test\"", "the review drives a browser itself", "The command that runs the repository's own browser tests, which take the screenshots: a command line."),
    set("grades", "retrospective_share", "25.0", "Share of a week's tokens spent in retrospectives above which `ns grade list` marks the week: a percentage from 0 to 100."),
    unset("model", "default", "\"<model>\"", "the harness's default model", "The model of every session without a key of its own: the harness's model name or alias."),
    unset("model", "triage", "\"<model>\"", "`default`, else the harness's default model", "The model of triage sessions: the harness's model name or alias."),
    unset("model", "troubleshoot", "\"<model>\"", "`default`, else the harness's default model", "The model of troubleshoot sessions: the harness's model name or alias."),
    unset("model", "build", "\"<model>\"", "`default`, else the harness's default model", "The model of build sessions: the harness's model name or alias."),
    unset("model", "review", "\"<model>\"", "`default`, else the harness's default model", "The model of review sessions: the harness's model name or alias."),
    unset("model", "risk", "\"<model>\"", "`default`, else the harness's default model", "The model of the risk classifier, one short session for each unit that `ns` may merge: the harness's model name or alias; the cheapest one that answers well."),
    unset("effort", "default", "\"<effort>\"", "the harness's default effort", "The effort of every session without a key of its own: a level the harness has, for Claude Code low, medium, high, xhigh or max."),
    unset("effort", "triage", "\"<effort>\"", "`default`, else the harness's default effort", "The effort of triage sessions: a level the harness has, for Claude Code low, medium, high, xhigh or max."),
    unset("effort", "troubleshoot", "\"<effort>\"", "`default`, else the harness's default effort", "The effort of troubleshoot sessions: a level the harness has, for Claude Code low, medium, high, xhigh or max."),
    unset("effort", "build", "\"<effort>\"", "`default`, else the harness's default effort", "The effort of build sessions: a level the harness has, for Claude Code low, medium, high, xhigh or max."),
    unset("effort", "review", "\"<effort>\"", "`default`, else the harness's default effort", "The effort of review sessions: a level the harness has, for Claude Code low, medium, high, xhigh or max."),
    unset("effort", "risk", "\"<effort>\"", "`default`, else the harness's default effort", "The effort of the risk classifier: a level the harness has, for Claude Code low, medium, high, xhigh or max."),
    unset("retrospective", "model", "\"<model>\"", "the harness's default model", "The model of the retrospective's session: the harness's model name or alias."),
    set("retrospective", "enabled", "true", "Whether a merged unit is graded by the retrospective: true or false."),
    set("supervise", "hooks", "true", "Whether `ns init --factory` and `ns repository sync` install the hooks that hold a supervising session to ns-supervise: true or false."),
    set("runner", "start", "\"22:00\"", "Time of day the runner starts working through the units: like \"22:00\"."),
    set("runner", "until", "\"06:00\"", "Time of day `ns runner start` stops starting units: like \"06:00\"."),
];

/// Every setting `ns` no longer reads. A setting taken out of `SETTINGS` moves here as it was, so a
/// sync removes the lines `ns` wrote for it. One whose value a person must
/// move elsewhere is refused instead, as `manifest::human_review_refuse` does.
#[rustfmt::skip]
pub const RETIRED: &[Setting] = &[
    unset("model", "verify", "\"<model>\"", "`default`, else the harness's default model", "The model of verify sessions: the harness's model name or alias."),
    unset("effort", "verify", "\"<effort>\"", "`default`, else the harness's default effort", "The effort of verify sessions: a level the harness has, for Claude Code low, medium, high, xhigh or max."),
];

const FRAMEWORK_TABLES: [&str; 5] = ["", "review", crate::conventions::TABLE, "check", "init"];

fn is_read(setting: &Setting, layer: Layer) -> bool {
    match layer {
        Layer::Framework => {
            FRAMEWORK_TABLES.contains(&setting.table) && setting.name() != "review.max_rounds"
        }
        Layer::Factory => true,
    }
}

fn tables(layer: Layer) -> Vec<&'static str> {
    let mut tables: Vec<&str> = Vec::new();
    for s in SETTINGS.iter().filter(|s| is_read(s, layer)) {
        if !tables.contains(&s.table) {
            tables.push(s.table);
        }
    }
    tables
}

fn known(table: &str, key: &str) -> bool {
    SETTINGS.iter().any(|s| s.table == table && s.key == key)
}

#[expect(
    clippy::expect_used,
    reason = "each default is a constant in SETTINGS, and the tests write them all"
)]
fn default_parse(default: &'static str) -> toml_edit::Value {
    default
        .parse()
        .expect("a default in SETTINGS is a TOML value")
}

/// The top of the file also holds keys that are not settings, like `version`, so no key there is
/// removed.
fn top_complete(document: &mut DocumentMut, done: &mut Completed) {
    for setting in SETTINGS.iter().filter(|s| s.table.is_empty()) {
        let DefaultValue::Value(default) = setting.default else {
            continue;
        };
        if !document.contains_key(setting.key) {
            document.insert(setting.key, Item::Value(default_parse(default)));
            done.added.push(setting.name());
        }
        if let Some(key) = document.key_mut(setting.key) {
            give_comment(key, setting.comment);
        }
    }
}

fn give_comment(mut key: toml_edit::KeyMut<'_>, comment: &str) {
    let prefix = key
        .leaf_decor()
        .prefix()
        .and_then(|p| p.as_str())
        .unwrap_or("")
        .to_string();
    if !prefix.contains('#') {
        key.leaf_decor_mut()
            .set_prefix(format!("{prefix}# {comment}\n"));
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Completed {
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

fn commented(text: &str, table: &str, key: &str) -> bool {
    let mut current = "";
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') && !line.starts_with("[[") {
            current = line
                .trim_start_matches('[')
                .split(']')
                .next()
                .unwrap_or("")
                .trim();
        } else if current == table {
            let Some(rest) = line.strip_prefix('#') else {
                continue;
            };
            let rest = rest.trim_start();
            if rest
                .strip_prefix(key)
                .is_some_and(|after| after.trim_start().starts_with('='))
            {
                return true;
            }
        }
    }
    false
}

/// `toml_edit` holds the comment lines above a key as part of it. They go to the next key kept, or
/// under the table's header when none follows, but for the comment `ns` wrote for a retired key.
fn stale_remove(name: &str, table: &mut Table, retired: &[Setting], done: &mut Completed) {
    let keys: Vec<String> = table.iter().map(|(key, _)| key.to_string()).collect();
    let mut carried = String::new();
    for key in &keys {
        let Some(mut decorated) = table.key_mut(key) else {
            continue;
        };
        let prefix = decorated
            .leaf_decor()
            .prefix()
            .and_then(|p| p.as_str())
            .unwrap_or("")
            .to_string();
        if !known(name, key) {
            let own = retired
                .iter()
                .find(|r| r.table == name && r.key == key)
                .map(|r| format!("# {}", r.comment));
            let prefix: String = prefix
                .split_inclusive('\n')
                .filter(|line| Some(line.trim_end()) != own.as_deref())
                .collect();
            if prefix.contains('#') {
                carried.push_str(&prefix);
            }
            table.remove(key);
            done.removed.push(format!("{name}.{key}"));
        } else if !carried.is_empty() {
            decorated
                .leaf_decor_mut()
                .set_prefix(format!("{}{prefix}", std::mem::take(&mut carried)));
        }
    }
    if !carried.is_empty() {
        let suffix = table
            .decor()
            .suffix()
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string();
        let carried = carried.trim_end_matches('\n');
        table.decor_mut().set_suffix(format!("{suffix}\n{carried}"));
    }
}

pub fn complete(document: &mut DocumentMut, layer: Layer) -> Completed {
    complete_retiring(document, layer, RETIRED)
}

/// Lines that a person changed stay.
fn unset_lines_remove(document: &mut DocumentMut, setting: &Setting) {
    if let Some(line) = setting.unset_line() {
        let own = format!("# {}\n{line}\n", setting.comment);
        // A comment that a person moved behind a value ends that value's line, so the file cannot be
        // read without it.
        if let Ok(without) = document.to_string().replace(&own, "").parse() {
            *document = without;
        }
    }
}

fn complete_retiring(document: &mut DocumentMut, layer: Layer, retired: &[Setting]) -> Completed {
    let mut done = Completed::default();
    for setting in retired.iter().filter(|r| tables(layer).contains(&r.table)) {
        unset_lines_remove(document, setting);
    }
    top_complete(document, &mut done);
    for name in tables(layer).into_iter().filter(|t| !t.is_empty()) {
        if let Some(table) = document.get_mut(name).and_then(Item::as_table_mut) {
            stale_remove(name, table, retired, &mut done);
        }
    }
    // Read after the removals, which may have moved commented-out lines.
    let text = document.to_string();
    for name in tables(layer).into_iter().filter(|t| !t.is_empty()) {
        let created = !document.contains_key(name);
        if created {
            let mut table = Table::new();
            if !document.to_string().is_empty() {
                // `toml_edit` keeps the text after the last key at the end of the document, so it
                // goes in front of the new table to stay in the table it was written in.
                let trailing = document.trailing().as_str().unwrap_or("").to_string();
                document.set_trailing("");
                table.decor_mut().set_prefix(format!("{trailing}\n"));
            }
            document.insert(name, Item::Table(table));
        }
        let Some(table) = document.get_mut(name).and_then(Item::as_table_mut) else {
            continue;
        };
        let mut under_header = String::new();
        let read = SETTINGS.iter().filter(|s| is_read(s, layer));
        for setting in read.filter(|s| s.table == name) {
            if table.contains_key(setting.key) {
                // A key written as a table of its own, like `[run.env]`, has its name in that
                // table's header, where a comment would break it.
                let own_table = table.get(setting.key).is_some_and(Item::is_table);
                if let Some(key) = table.key_mut(setting.key).filter(|_| !own_table) {
                    give_comment(key, setting.comment);
                }
                continue;
            }
            match setting.default {
                DefaultValue::Value(default) => {
                    table.insert(setting.key, Item::Value(default_parse(default)));
                    if let Some(mut key) = table.key_mut(setting.key) {
                        key.leaf_decor_mut()
                            .set_prefix(format!("# {}\n", setting.comment));
                    }
                }
                DefaultValue::Unset { .. } => {
                    if !created && commented(&text, name, setting.key) {
                        continue;
                    }
                    let line = setting.unset_line().unwrap_or_default();
                    under_header.push_str(&format!("\n# {}\n{line}", setting.comment));
                }
            }
            done.added.push(setting.name());
        }
        if !under_header.is_empty() {
            let suffix = table
                .decor()
                .suffix()
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string();
            table
                .decor_mut()
                .set_suffix(format!("{suffix}{under_header}"));
        }
    }
    done
}

pub fn audit(document: &DocumentMut, layer: Layer) -> Completed {
    let mut found = Completed::default();
    for name in tables(layer) {
        let table = if name.is_empty() {
            Some(document.as_table() as &dyn toml_edit::TableLike)
        } else {
            document.get(name).and_then(Item::as_table_like)
        };
        let read = SETTINGS.iter().filter(|s| is_read(s, layer));
        for setting in read.filter(|s| s.table == name) {
            let present = table.is_some_and(|t| t.contains_key(setting.key));
            if !present && matches!(setting.default, DefaultValue::Value(_)) {
                found.added.push(setting.name());
            }
        }
        if let Some(table) = table.filter(|_| !name.is_empty()) {
            for (key, _) in table.iter() {
                if !known(name, key) {
                    found.removed.push(format!("{name}.{key}"));
                }
            }
        }
    }
    found
}

pub fn flag_set(document: &mut DocumentMut, table: &str, key: &str, on: bool) -> Result<()> {
    if document
        .get(table)
        .and_then(|t| t.get(key))
        .and_then(Item::as_bool)
        == Some(on)
    {
        return Ok(());
    }
    let setting = SETTINGS
        .iter()
        .find(|s| s.table == table && s.key == key)
        .with_context(|| format!("ns has no setting `{table}.{key}`"))?;
    unset_lines_remove(document, setting);
    let table = document
        .entry(table)
        .or_insert(Item::Table(Table::new()))
        .as_table_like_mut()
        .with_context(|| format!("`{table}` in nightshift.toml is not a table"))?;
    match table.get_mut(key) {
        Some(item) => *item = toml_edit::value(on),
        None => {
            table.insert(key, toml_edit::value(on));
        }
    }
    if let Some(key) = table.key_mut(key) {
        give_comment(key, setting.comment);
    }
    Ok(())
}

pub fn flag_write(root: &Path, table: &str, key: &str, on: bool) -> Result<()> {
    let mut document = crate::manifest::document_read(root)?;
    flag_set(&mut document, table, key, on)?;
    let file = crate::manifest::file_find(root);
    std::fs::write(&file, document.to_string())
        .with_context(|| format!("cannot write {}", file.display()))
}

pub struct DefaultChange {
    /// The first version with the new default.
    pub version: &'static str,
    pub table: &'static str,
    pub key: &'static str,
    pub old: &'static str,
    pub new: &'static str,
}

/// Oldest first. A change to a default in [`SETTINGS`] adds a line here, so `ns pin set` can tell a
/// person about it.
pub const DEFAULT_CHANGES: &[DefaultChange] = &[
    DefaultChange {
        version: "0.24.0",
        table: "review",
        key: "sessions",
        old: "3",
        new: "1",
    },
    DefaultChange {
        version: "0.24.0",
        table: "review",
        key: "verifiers",
        old: "3",
        new: "1",
    },
];

fn version_order(version: &str) -> Vec<u64> {
    version
        .split(['-', '+'])
        .next()
        .unwrap_or("")
        .split('.')
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

/// `value` is what the file holds for the key.
#[derive(Debug, PartialEq, Eq)]
pub struct Changed {
    pub key: String,
    pub old: String,
    pub new: String,
    pub value: Option<String>,
}

pub fn defaults_changed(
    changes: &[DefaultChange],
    document: &DocumentMut,
    from: &str,
    to: &str,
) -> Vec<Changed> {
    let (from, to) = (version_order(from), version_order(to));
    changes
        .iter()
        .filter(|c| {
            let at = version_order(c.version);
            from < at && at <= to
        })
        .map(|c| Changed {
            key: format!("{}.{}", c.table, c.key),
            old: c.old.to_string(),
            new: c.new.to_string(),
            value: document
                .get(c.table)
                .and_then(|t| t.get(c.key))
                .and_then(Item::as_value)
                .map(|v| v.clone().decorated("", "").to_string()),
        })
        .collect()
}

/// The factory's settings are not completed while a key that must be moved by hand is among them,
/// for completing them would remove it.
pub fn file_complete(root: &Path, layer: Layer) -> Result<Completed> {
    if layer == Layer::Factory {
        crate::manifest::human_review_refuse(root)?;
    }
    let mut document = crate::manifest::document_read(root)?;
    let before = document.to_string();
    let done = complete(&mut document, layer);
    if document.to_string() != before {
        let file = crate::manifest::file_find(root);
        std::fs::create_dir_all(file.parent().context("the manifest has no directory")?)?;
        std::fs::write(&file, document.to_string())
            .with_context(|| format!("cannot write {}", file.display()))?;
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{self, Keep, Place};

    fn reference() -> String {
        let mut document = DocumentMut::new();
        complete(&mut document, Layer::Factory);
        document.to_string()
    }

    fn completed(text: &str) -> (Completed, String) {
        let mut document: DocumentMut = text.parse().unwrap();
        let done = complete(&mut document, Layer::Factory);
        (done, document.to_string())
    }

    #[test]
    fn an_empty_file_gets_every_key_with_its_default_and_comment_grouped_by_table() {
        let text = reference();
        assert!(text.contains(
            "\n\n[run]\n# Variables each unit's sessions and checks get in its workspace, read from the main checkout: a table of strings that may name {unit}, {workspace} and {env:NAME}, NAME's value in ns's own environment.\n# env = { SCCACHE_BASEDIRS = \"{workspace}\" }  # unset: they get only ns's own environment\n# Free space the filesystem of the workspaces must have before a unit starts: a size such as \"20G\", a whole number and K, M, G or T; a unit below it waits.\n# min_free_disk = \"20G\"  # unset: the disk is not looked at\n# Attempts a state may spend before its unit is stuck: a whole number of at least 1. `--max-attempts` wins over it.\nmax_attempts = 3\n# Units that run at once in the repository, however they are started: a whole number of at least 1. A unit past it waits for one to end.\nmax_running = 1\n# Whether a unit waits to start while another unit that shares one of its `area:` labels has started and not merged: true or false.\none_unit_per_area = true\n# Whether a unit is rebased onto a base branch that moved when it resumes in build or review and before each review: true or false; false leaves the new base to ship.\nrebase_on_resume = true\n# Days a session's transcript is kept: a whole number; 0 keeps them for ever.\ntranscript_days = 7\n\n[review]\n"
        ), "{text}");
        assert!(
            text.contains("\n[merge]\n# Paths whose changes `ns` merges only once two people have approved them on the forge: a list of patterns as `CODEOWNERS` writes them, read on the base branch.\n# two_approvals = [\"/billing/\"]  # unset: no change needs two people\n# Whether ship serializes merges, one unit at a time under a lock; a conflicting change request is rebased either way: true or false.\nqueue = true\n"),
            "{text}"
        );
        assert!(
            text.ends_with("[runner]\n# Time of day the runner starts working through the units: like \"22:00\".\nstart = \"22:00\"\n# Time of day `ns runner start` stops starting units: like \"06:00\".\nuntil = \"06:00\"\n"),
            "{text}"
        );
        for table in [
            "run",
            "review",
            "merge",
            "ship",
            "check",
            "grades",
            "model",
            "effort",
            "retrospective",
            "supervise",
            "runner",
        ] {
            assert_eq!(text.matches(&format!("[{table}]\n")).count(), 1, "{table}");
        }
    }

    #[test]
    fn the_framework_gets_only_its_own_settings_and_leaves_the_factorys_alone() {
        let mut document = DocumentMut::new();
        complete(&mut document, Layer::Framework);
        let text = document.to_string();
        let tables: Vec<&str> = text.lines().filter(|l| l.starts_with('[')).collect();
        assert_eq!(
            tables,
            ["[review]", "[conventions]", "[check]", "[init]"],
            "{text}"
        );
        assert!(
            text.contains("\nsessions = 1\n") && text.contains("\nverifiers = 1\n"),
            "{text}"
        );
        assert!(!text.contains("max_rounds"), "{text}");
        assert!(text.contains("\nharness = [\"claude\"]\n"), "{text}");
        assert_eq!(audit(&document, Layer::Framework), Completed::default());
        assert!(audit(&document, Layer::Factory)
            .added
            .contains(&"run.max_attempts".to_string()));

        let mine = "[run]\nold_knob = 1\n[review]\nmax_rounds = 2\n[check]\nold_knob = 1\n";
        let mut document: DocumentMut = mine.parse().unwrap();
        assert_eq!(
            audit(&document, Layer::Framework).removed,
            ["check.old_knob"]
        );
        let done = complete(&mut document, Layer::Framework);
        assert_eq!(done.removed, ["check.old_knob"]);
        assert!(document["run"]["old_knob"].is_integer(), "{document}");
        assert_eq!(document["review"]["max_rounds"].as_integer(), Some(2));
    }

    #[test]
    fn a_key_with_no_default_is_a_commented_out_line_saying_what_unset_means() {
        let text = reference();
        assert!(
            text.contains("[model]\n# The model of every session without a key of its own: the harness's model name or alias.\n# default = \"<model>\"  # unset: the harness's default model\n"),
            "{text}"
        );
        assert!(
            text.contains("\n# The model of build sessions: the harness's model name or alias.\n# build = \"<model>\"  # unset: `default`, else the harness's default model\n"),
            "{text}"
        );
        assert!(
            text.contains("[check]\n# Commands the checks need, which `ns doctor` runs with `--version`: a list of command names.\n# tools = [\"cargo\"]  # unset: no tool is checked\n"),
            "{text}"
        );
        let document: DocumentMut = text.parse().unwrap();
        assert!(document["model"].as_table().unwrap().is_empty());
    }

    #[test]
    fn every_setting_has_a_one_line_comment() {
        for setting in SETTINGS {
            assert!(
                !setting.comment.is_empty() && !setting.comment.contains('\n'),
                "{}",
                setting.name()
            );
        }
    }

    #[test]
    fn a_value_in_the_file_and_a_persons_comments_and_order_are_kept() {
        let (done, text) = completed(
            "version = \"1\"\n# mine\n[run]\ntranscript_days = 7 # same as the default, kept\nmax_attempts = 9 # why\n\n[queue]\nx = 1\n",
        );
        assert!(
            text.starts_with("version = \"1\"\n# The harnesses that run the sessions: a list of harness names; only \"claude\" is supported.\nharness = [\"claude\"]\n# mine\n[run]\n# Variables each unit's sessions and checks get in its workspace, read from the main checkout: a table of strings that may name {unit}, {workspace} and {env:NAME}, NAME's value in ns's own environment.\n# env = { SCCACHE_BASEDIRS = \"{workspace}\" }  # unset: they get only ns's own environment\n# Free space the filesystem of the workspaces must have before a unit starts: a size such as \"20G\", a whole number and K, M, G or T; a unit below it waits.\n# min_free_disk = \"20G\"  # unset: the disk is not looked at\n# Days a session's transcript is kept: a whole number; 0 keeps them for ever.\ntranscript_days = 7 # same as the default, kept\n# Attempts a state may spend before its unit is stuck: a whole number of at least 1. `--max-attempts` wins over it.\nmax_attempts = 9 # why\n# Units that run at once in the repository, however they are started: a whole number of at least 1. A unit past it waits for one to end.\nmax_running = 1\n# Whether a unit waits to start while another unit that shares one of its `area:` labels has started and not merged: true or false.\none_unit_per_area = true\n# Whether a unit is rebased onto a base branch that moved when it resumes in build or review and before each review: true or false; false leaves the new base to ship.\nrebase_on_resume = true\n\n[queue]\nx = 1\n\n[review]\n"),
            "{text}"
        );
        assert!(!done.added.contains(&"run.max_attempts".to_string()));
        assert!(done.added.contains(&"review.sessions".to_string()));
        assert_eq!(done.removed, Vec::<String>::new());
    }

    #[test]
    fn a_run_env_table_is_kept_as_written_and_is_not_missing_or_stale() {
        let written = "[run]\nmax_attempts = 2\n\n[run.env]\nA = \"{workspace}\"\n";
        let (done, text) = completed(written);
        assert!(
            text.contains("\n[run.env]\nA = \"{workspace}\"\n"),
            "{text}"
        );
        assert!(!text.contains("# env = "), "{text}");
        assert!(!done.added.contains(&"run.env".to_string()));
        assert_eq!(done.removed, Vec::<String>::new());
        assert_eq!(
            audit(&text.parse().unwrap(), Layer::Factory),
            Completed::default()
        );
    }

    #[test]
    fn a_key_ns_no_longer_reads_is_removed_from_its_table() {
        let (done, text) =
            completed("[run]\nmax_attempts = 2\nold_knob = 1\n[model]\nbuidl = \"x\"\n");
        assert_eq!(done.removed, ["run.old_knob", "model.buidl"]);
        assert!(
            !text.contains("old_knob") && !text.contains("buidl"),
            "{text}"
        );
        assert!(text.contains("max_attempts = 2\n"), "{text}");
    }

    #[test]
    fn a_removed_key_leaves_the_comments_above_it() {
        let (done, text) = completed("[model]\n# mine\n# build = \"x\"\nbuidl = \"o\"\n");
        assert_eq!(done.removed, ["model.buidl"]);
        assert!(
            text.contains("[model]\n# mine\n# build = \"x\"\n"),
            "{text}"
        );
        assert!(!text.contains("buidl"), "{text}");
        assert!(!done.added.contains(&"model.build".to_string()));
        let (done, text) =
            completed("[run]\nold = 1\n# on attempts\nold_too = 2\n# kept\nmax_attempts = 2\n");
        assert_eq!(done.removed, ["run.old", "run.old_too"]);
        assert!(
            text.contains("[run]\n# Variables each unit's sessions and checks get in its workspace, read from the main checkout: a table of strings that may name {unit}, {workspace} and {env:NAME}, NAME's value in ns's own environment.\n# env = { SCCACHE_BASEDIRS = \"{workspace}\" }  # unset: they get only ns's own environment\n# Free space the filesystem of the workspaces must have before a unit starts: a size such as \"20G\", a whole number and K, M, G or T; a unit below it waits.\n# min_free_disk = \"20G\"  # unset: the disk is not looked at\n# on attempts\n# kept\nmax_attempts = 2\n"),
            "{text}"
        );
    }

    #[test]
    fn a_removed_setting_takes_its_own_comment_with_it() {
        const COMMENT: &str = "What old_knob did: a whole number.";
        const OLD: &[Setting] = &[set("run", "old_knob", "1", COMMENT)];
        let text = reference().replace(
            "max_attempts = 3\n",
            "max_attempts = 3\n# mine\n# What old_knob did: a whole number.\nold_knob = 1\n",
        );
        let mut document: DocumentMut = text.parse().unwrap();
        let done = complete_retiring(&mut document, Layer::Factory, OLD);
        let text = document.to_string();
        assert_eq!(done.removed, ["run.old_knob"]);
        assert!(!text.contains("old_knob"), "{text}");
        assert!(
            text.contains("max_attempts = 3\n# mine\n# Units that run at once in the repository, however they are started: a whole number of at least 1. A unit past it waits for one to end.\nmax_running = 1\n# Whether a unit waits to start while another unit that shares one of its `area:` labels has started and not merged: true or false.\none_unit_per_area = true\n# Whether a unit is rebased onto a base branch that moved when it resumes in build or review and before each review: true or false; false leaves the new base to ship.\nrebase_on_resume = true\n# Days a session's transcript is kept: a whole number; 0 keeps them for ever.\ntranscript_days = 7\n"),
            "{text}"
        );
        let text = reference().replace(
            "[runner]\n",
            "[runner]\n# What old_knob did: a whole number.\nold_knob = 1\n",
        );
        assert!(text.contains("[runner]\n# What old_knob did"), "{text}");
        let mut document: DocumentMut = text.parse().unwrap();
        complete_retiring(
            &mut document,
            Layer::Factory,
            &[set("runner", "old_knob", "1", COMMENT)],
        );
        assert_eq!(document.to_string(), reference());
    }

    #[test]
    fn the_lines_ns_wrote_for_an_unset_key_it_no_longer_reads_are_removed() {
        let mut text = reference();
        for retired in RETIRED {
            let header = format!("[{}]\n", retired.table);
            let line = retired.unset_line().unwrap();
            let own = format!("{header}# {}\n{line}\n", retired.comment);
            text = text.replace(&header, &own);
        }
        assert!(text.contains("# verify = \"<model>\""), "{text}");
        assert!(text.contains("# verify = \"<effort>\""), "{text}");
        assert_eq!(completed(&text), (Completed::default(), reference()));
    }

    #[test]
    fn a_comment_of_a_retired_key_that_ends_the_line_of_a_value_stays() {
        for retired in RETIRED {
            let (comment, line) = (retired.comment, retired.unset_line().unwrap());
            let (_, text) = completed(&format!(
                "[{}]\nbuild = \"opus\" # {comment}\n{line}\nrisk = \"fable\"\n",
                retired.table
            ));
            let kept = format!("build = \"opus\" # {comment}\n");
            assert!(text.contains(&kept) && text.contains(&line), "{text}");
            assert!(text.contains("\nrisk = \"fable\"\n"), "{text}");
        }
    }

    #[test]
    fn completing_twice_after_a_removal_changes_nothing() {
        let (_, first) = completed("[model]\n# mine\n# build = \"x\"\nbuidl = \"o\"\n");
        let (done, again) = completed(&first);
        assert_eq!(done, Completed::default());
        assert_eq!(again, first);
    }

    #[test]
    fn a_commented_out_line_ending_the_last_table_stays_in_it() {
        let (done, text) = completed("[model]\nbuild = \"opus\"\n# triage = \"sonnet\"\n");
        assert!(!done.added.contains(&"model.triage".to_string()));
        assert!(
            text.contains("build = \"opus\"\n# triage = \"sonnet\"\n\n[run]\n"),
            "{text}"
        );
        let (done, again) = completed(&text);
        assert_eq!(done, Completed::default());
        assert_eq!(again, text);
    }

    #[test]
    fn a_key_with_no_default_that_is_set_stays_set_and_gets_no_commented_line() {
        let (done, text) = completed("[model]\nbuild = \"opus\"\n");
        assert!(text.contains("build = \"opus\"\n"), "{text}");
        assert!(!text.contains("# build = \"<model>\""), "{text}");
        assert!(!done.added.contains(&"model.build".to_string()));
        assert!(done.added.contains(&"model.review".to_string()));
    }

    #[test]
    fn a_flag_replaces_its_commented_out_line_and_changing_it_keeps_a_persons_comment() {
        let mut document: DocumentMut = reference().parse().unwrap();
        for key in ["conventional_titles", "closes_issue", "one_commit"] {
            flag_set(&mut document, "conventions", key, true).unwrap();
        }
        let text = document.to_string();
        assert!(
            text.contains("\n\n[conventions]\n# Whether the title of each commit and change request is a Conventional Commit: true or false. `AGENTS.md` says what each convention asks, and the factory needs all of them.\nconventional_titles = true\n# Whether each change closes an issue: true or false.\ncloses_issue = true\n# Whether a change request holds exactly one commit: true or false.\none_commit = true\n"),
            "{text}"
        );
        let (done, again) = completed(&text);
        assert_eq!((done, again), (Completed::default(), text));
        let mut document: DocumentMut = "[conventions]\n# mine\none_commit = true\n"
            .parse()
            .unwrap();
        flag_set(&mut document, "conventions", "one_commit", false).unwrap();
        assert_eq!(
            document.to_string(),
            "[conventions]\n# mine\none_commit = false\n"
        );
    }

    #[test]
    fn completing_a_complete_file_changes_nothing() {
        let first = reference();
        let (done, again) = completed(&first);
        assert_eq!(done, Completed::default());
        assert_eq!(again, first);
    }

    #[test]
    fn a_commented_out_line_in_another_table_does_not_count() {
        let (done, _) = completed("[run]\n# model = \"x\"\n[retrospective]\nenabled = true\n");
        assert!(done.added.contains(&"retrospective.model".to_string()));
    }

    #[test]
    fn a_table_that_is_not_a_plain_table_is_left_alone() {
        let (done, text) = completed("run = 3\n");
        assert!(text.starts_with("run = 3\n"), "{text}");
        assert!(!done.added.iter().any(|k| k.starts_with("run.")));
    }

    #[test]
    fn the_written_defaults_are_the_defaults_ns_uses_for_a_missing_key() {
        let empty = tempfile::tempdir().unwrap();
        let full = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(full.path().join(".nightshift")).unwrap();
        std::fs::write(manifest::file_find(full.path()), reference()).unwrap();
        let (e, f) = (empty.path(), full.path());
        assert_eq!(
            manifest::max_attempts_read(e).unwrap(),
            manifest::max_attempts_read(f).unwrap()
        );
        assert_eq!(
            manifest::max_running_read(e).unwrap(),
            manifest::max_running_read(f).unwrap()
        );
        assert_eq!(
            manifest::one_unit_per_area_read(e).unwrap(),
            manifest::one_unit_per_area_read(f).unwrap()
        );
        assert_eq!(manifest::min_free_disk_read(f).unwrap(), None);
        assert_eq!(
            manifest::rebase_on_resume_read(e).unwrap(),
            manifest::rebase_on_resume_read(f).unwrap()
        );
        assert_eq!(manifest::transcript_days_read(f).unwrap(), Keep::Days(7));
        assert_eq!(
            manifest::transcript_days_read(e).unwrap(),
            manifest::transcript_days_read(f).unwrap()
        );
        assert_eq!(
            manifest::review_sessions_read(e).unwrap(),
            manifest::review_sessions_read(f).unwrap()
        );
        assert_eq!(
            manifest::review_verifiers_read(e).unwrap(),
            manifest::review_verifiers_read(f).unwrap()
        );
        assert_eq!(
            manifest::review_max_rounds_read(e).unwrap(),
            manifest::review_max_rounds_read(f).unwrap()
        );
        assert_eq!(
            manifest::merge_queue_read(e).unwrap(),
            manifest::merge_queue_read(f).unwrap()
        );
        assert_eq!(
            manifest::reserve_after_conflict_read(e).unwrap(),
            manifest::reserve_after_conflict_read(f).unwrap()
        );
        assert_eq!(
            manifest::max_base_moves_read(e).unwrap(),
            manifest::max_base_moves_read(f).unwrap()
        );
        assert_eq!(
            manifest::ci_timeout_read(e).unwrap(),
            manifest::ci_timeout_read(f).unwrap()
        );
        assert_eq!(
            manifest::recheck_locally_read(e).unwrap(),
            manifest::recheck_locally_read(f).unwrap()
        );
        assert_eq!(
            manifest::check_tools_read(e).unwrap(),
            manifest::check_tools_read(f).unwrap()
        );
        assert_eq!(
            manifest::check_tools_timeout_read(e).unwrap(),
            manifest::check_tools_timeout_read(f).unwrap()
        );
        assert_eq!(
            manifest::retrospective_share_read(e).unwrap(),
            manifest::retrospective_share_read(f).unwrap()
        );
        for place in [
            Place::Triage,
            Place::Troubleshoot,
            Place::Build,
            Place::Review,
            Place::Risk,
        ] {
            assert_eq!(manifest::model_read(f, place, None).unwrap(), None);
            let effort =
                manifest::effort_read(f, place, None, &*crate::harness::get(), None).unwrap();
            assert_eq!(effort, None);
        }
        assert_eq!(
            manifest::retrospective_read(e).unwrap(),
            manifest::retrospective_read(f).unwrap()
        );
        assert_eq!(
            manifest::risk_mode_read(e).unwrap(),
            manifest::risk_mode_read(f).unwrap()
        );
        assert_eq!(
            manifest::init_templates_read(e).unwrap(),
            manifest::init_templates_read(f).unwrap()
        );
        assert_eq!(
            manifest::supervise_hooks_read(e).unwrap(),
            manifest::supervise_hooks_read(f).unwrap()
        );
        assert_eq!(
            manifest::runner_read(e).unwrap(),
            manifest::runner_read(f).unwrap()
        );
    }

    #[test]
    fn the_file_shows_every_setting_below_its_comment() {
        let text = reference();
        let mut tables = text.split("\n[");
        let top = tables.next().unwrap();
        let tables: std::collections::HashMap<&str, &str> =
            tables.map(|t| t.split_once("]\n").unwrap()).collect();
        for setting in SETTINGS {
            let shown = match setting.default {
                DefaultValue::Value(default) => format!("{} = {default}", setting.key),
                DefaultValue::Unset { .. } => setting.unset_line().unwrap(),
            };
            let entry = format!("# {}\n{shown}\n", setting.comment);
            let table = match setting.table {
                "" => top,
                name => tables[name],
            };
            assert!(format!("{table}\n").contains(&entry), "{entry}{text}");
        }
    }

    #[test]
    fn audit_names_the_missing_keys_and_the_ones_no_longer_read() {
        let document: DocumentMut = reference()
            .replace("max_attempts = 3\n", "")
            .parse()
            .unwrap();
        assert_eq!(
            audit(&document, Layer::Factory),
            Completed {
                added: vec!["run.max_attempts".into()],
                removed: vec![]
            }
        );
        let document: DocumentMut = reference()
            .replace("[ship]\n", "[ship]\nold = 1\n")
            .parse()
            .unwrap();
        assert_eq!(
            audit(&document, Layer::Factory),
            Completed {
                added: vec![],
                removed: vec!["ship.old".into()]
            }
        );
    }

    #[test]
    fn the_last_change_of_a_default_says_the_default_of_now() {
        for setting in SETTINGS {
            let mut changes = DEFAULT_CHANGES.iter().rev();
            let last = changes.find(|c| c.table == setting.table && c.key == setting.key);
            if let (Some(change), DefaultValue::Value(default)) = (last, &setting.default) {
                assert_eq!(change.new, *default, "{}", setting.name());
            }
        }
    }

    #[test]
    fn a_repository_that_names_three_reviewers_and_verifiers_keeps_them_and_is_told_of_the_new_defaults(
    ) {
        let mut document: DocumentMut = "[review]\nsessions = 3\nverifiers = 3\n".parse().unwrap();
        let told: Vec<(String, String, Option<String>)> =
            defaults_changed(DEFAULT_CHANGES, &document, "0.23.1", "0.24.0")
                .into_iter()
                .map(|c| (c.key, c.new, c.value))
                .collect();
        assert_eq!(
            told,
            [
                ("review.sessions".into(), "1".into(), Some("3".into())),
                ("review.verifiers".into(), "1".into(), Some("3".into())),
            ]
        );
        complete(&mut document, Layer::Factory);
        assert_eq!(document["review"]["sessions"].as_integer(), Some(3));
        assert_eq!(document["review"]["verifiers"].as_integer(), Some(3));
    }

    const CHANGES: &[DefaultChange] = &[
        DefaultChange {
            version: "0.12.0",
            table: "run",
            key: "max_attempts",
            old: "3",
            new: "4",
        },
        DefaultChange {
            version: "0.14.0",
            table: "review",
            key: "sessions",
            old: "3",
            new: "6",
        },
    ];

    #[test]
    fn the_harness_key_at_the_top_is_written_with_its_comment() {
        assert!(reference().starts_with(
            "# The harnesses that run the sessions: a list of harness names; only \"claude\" is supported.\nharness = [\"claude\"]\n\n[run]\n"
        ), "{}", reference());
        let (done, text) = completed("version = \"1\"\nharness = [\"claude\"]\n");
        assert!(text.starts_with(
            "version = \"1\"\n# The harnesses that run the sessions: a list of harness names; only \"claude\" is supported.\nharness = [\"claude\"]\n\n[run]\n"
        ), "{text}");
        assert!(!done.added.contains(&"harness".to_string()));
        let (_, kept) = completed("# mine\nharness = [\"claude\"]\n");
        assert!(
            kept.starts_with("# mine\nharness = [\"claude\"]\n\n[run]"),
            "{kept}"
        );
    }

    #[test]
    fn a_key_already_set_in_a_table_gets_its_comment_unless_a_comment_is_there() {
        let (done, text) =
            completed("[run]\nmax_attempts = 2\n[review]\n# my note on rounds\nmax_rounds = 9\n");
        assert!(
            text.contains("\n[run]\n# Variables each unit's sessions and checks get in its workspace, read from the main checkout: a table of strings that may name {unit}, {workspace} and {env:NAME}, NAME's value in ns's own environment.\n# env = { SCCACHE_BASEDIRS = \"{workspace}\" }  # unset: they get only ns's own environment\n# Free space the filesystem of the workspaces must have before a unit starts: a size such as \"20G\", a whole number and K, M, G or T; a unit below it waits.\n# min_free_disk = \"20G\"  # unset: the disk is not looked at\n# Attempts a state may spend before its unit is stuck: a whole number of at least 1. `--max-attempts` wins over it.\nmax_attempts = 2\n"),
            "{text}"
        );
        assert!(
            text.contains("[review]\n# my note on rounds\nmax_rounds = 9\n"),
            "{text}"
        );
        assert!(!done.added.contains(&"run.max_attempts".to_string()));
    }

    #[test]
    fn a_changed_default_is_reported_with_the_bare_value_without_its_comment() {
        let document: DocumentMut = "[run]\nmax_attempts = 3  # I like 3\n".parse().unwrap();
        assert_eq!(
            defaults_changed(CHANGES, &document, "0.11.0", "0.12.0")[0].value,
            Some("3".into())
        );
    }

    #[test]
    fn an_upgrade_reports_the_defaults_that_changed_with_the_files_value() {
        let document: DocumentMut = "[run]\nmax_attempts = 3\n".parse().unwrap();
        assert_eq!(
            defaults_changed(CHANGES, &document, "0.11.0", "0.13.1"),
            [Changed {
                key: "run.max_attempts".into(),
                old: "3".into(),
                new: "4".into(),
                value: Some("3".into())
            }]
        );
        let both = defaults_changed(CHANGES, &document, "0.9.0", "0.14.0");
        assert_eq!(both.len(), 2);
        assert_eq!(both[1].value, None);
        assert_eq!(defaults_changed(CHANGES, &document, "0.12.0", "0.13.0"), []);
        assert_eq!(defaults_changed(CHANGES, &document, "0.10.0", "0.11.0"), []);
    }
}
