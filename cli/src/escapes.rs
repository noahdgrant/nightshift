//! Which change introduced the defect a unit fixes. The session that builds the fix names the
//! commit, or the one that diagnosed it does, and `ns` checks it and finds its unit. The answer is
//! kept in `grades.jsonl`, for the workspace is soon gone.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Result;
use serde::Serialize;
use serde_json::{json, Value};

use crate::forge::{ChangeRequest, ChangeState, EpochSeconds, Unit};
use crate::grades::Line;
use crate::runlog::{Entry, RunLog};
use crate::state::State;
use crate::states::build_summary::BuildSummary;
use crate::states::retrospective::{change_base_find, GRADES_FILE};
use crate::states::Context;
use crate::{brief, closing_line, labels, workspace};

const MARKER: &str = "INTRODUCED BY:";

const COMMIT_DIGITS: usize = 7;

const ASKED_AGAIN_MAX: usize = 5;

#[derive(Debug, PartialEq, Eq)]
struct Stated {
    origin: Named,
    why: String,
}

#[derive(Debug, PartialEq, Eq)]
enum Named {
    Commit(String),
    NoChange,
    NotKnown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    Commit {
        commit: String,
        made_for: MadeFor,
    },
    /// No change that merged broke it, so nothing escaped.
    NoChange,
    NotKnown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MadeFor {
    Unit(String),
    NoUnit,
    /// The forge did not answer when it was asked.
    NotSaid,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Defect {
    pub fixed_by: String,
    pub origin: Origin,
    /// When `ns` kept it, just after the fix merged.
    pub at: EpochSeconds,
}

fn stated(text: &str) -> Option<Stated> {
    let said = text.lines().rev().find_map(|line| {
        line.trim_start_matches(|c: char| c.is_whitespace() || "-*_`".contains(c))
            .strip_prefix(MARKER)
    })?;
    let edge = |c: char| c.is_whitespace() || "*_`:,.;-—()".contains(c);
    let said = said.trim_matches(|c: char| c.is_whitespace() || "*_".contains(c));
    let stated = |origin, why: &str| Stated {
        origin,
        why: match why.trim_start_matches(edge) {
            "" => "no reason given".to_string(),
            why => why.to_string(),
        },
    };
    if let Some(why) = said.strip_prefix("NOT KNOWN") {
        return Some(stated(Named::NotKnown, why));
    }
    if let Some(why) = said.strip_prefix("NONE") {
        return Some(stated(Named::NoChange, why));
    }
    let said = said.trim_start_matches(edge);
    let said = match said.split_once(' ') {
        Some((word, rest)) if word.eq_ignore_ascii_case("commit") => rest.trim_start_matches(edge),
        Some(_) | None => said,
    };
    let end = said
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(said.len());
    let (word, why) = said.split_at(end);
    if word.len() >= COMMIT_DIGITS && word.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(stated(Named::Commit(word.to_string()), why));
    }
    Some(Stated {
        origin: Named::NotKnown,
        why: format!("the line names no commit: {said}"),
    })
}

fn made_for_find(ctx: &Context, root: &Path, commit: &str) -> Result<MadeFor> {
    let entries = RunLog::open(ctx.vcs.as_ref(), root)?.entries()?;
    let recorded = entries
        .into_iter()
        .find(|e| e.merged_as.as_deref() == Some(commit))
        .and_then(|e| e.unit);
    if let Some(unit) = recorded {
        return Ok(MadeFor::Unit(unit));
    }
    let closed = |message: &str| closing_line::unit_find(message).map(|unit| unit.to_string());
    let (unit, without) = match ctx.forge.change_request_by_commit(root, commit) {
        Ok(Some(from)) => {
            let own = from
                .branch
                .as_deref()
                .and_then(|branch| branch.strip_prefix(workspace::BRANCH_PREFIX))
                .filter(|unit| unit.parse::<u64>().is_ok())
                .map(String::from);
            (own.or_else(|| closed(&from.body)), MadeFor::NoUnit)
        }
        Ok(None) => (None, MadeFor::NoUnit),
        Err(e) => {
            eprintln!("ns: the forge does not say which unit commit {commit} is of: {e:#}");
            (None, MadeFor::NotSaid)
        }
    };
    let unit = match unit {
        Some(unit) => Some(unit),
        None => match ctx.vcs.commit_show(root, commit) {
            Ok(shown) => closed(&shown.body),
            // The forge can still say it later, also of a commit the repository does not have.
            Err(_) if without == MadeFor::NotSaid => None,
            Err(e) => return Err(e),
        },
    };
    Ok(unit.map_or(without, MadeFor::Unit))
}

pub fn merge_keep(ctx: &Context, root: &Path, id: &str) -> Result<()> {
    let branch = workspace::locate(root, id)?.branch;
    match ctx.forge.change_request_get(root, &branch)? {
        Some(cr) if cr.state == ChangeState::Merged => merged_keep(ctx, root, id, &cr),
        Some(_) | None => Ok(()),
    }
}

#[derive(Serialize)]
struct MergedEvent<'a> {
    unit: &'a str,
    change_request: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    merged_at: Option<EpochSeconds>,
    #[serde(skip_serializing_if = "Option::is_none")]
    merged_as: Option<&'a str>,
}

fn merged_keep(ctx: &Context, root: &Path, id: &str, cr: &ChangeRequest) -> Result<()> {
    let log = RunLog::open(ctx.vcs.as_ref(), root)?;
    let kept = match (&cr.merged_as, cr.merged_at) {
        (None, None) => true,
        (commit, at) => log.entries_of(id)?.iter().any(|e| match commit {
            Some(_) => e.merged_as == *commit,
            None => e.merged_at == at,
        }),
    };
    if kept {
        return Ok(());
    }
    log.append(&json!(MergedEvent {
        unit: id,
        change_request: cr.number,
        merged_at: cr.merged_at,
        merged_as: cr.merged_as.as_deref(),
    }))
}

fn is_fix(unit: &Unit) -> bool {
    labels::types_of(unit).contains(&"fix")
        || labels::title_type(&unit.title).is_some_and(|t| t.name == "fix")
}

/// Called before the workspace `dir` is removed, which a failure does not stop.
pub fn last_keep(ctx: &Context, root: &Path, id: &str, cr: &ChangeRequest, dir: &Path) {
    if let Err(e) = merged_keep(ctx, root, id, cr) {
        eprintln!("ns: cannot keep the commit unit {id} merged as: {e:#}");
    }
    // A workspace removed by hand took the build summary with it.
    if dir.exists() {
        if let Err(e) = keep(ctx, root, id, dir) {
            eprintln!("ns: cannot keep which change introduced the defect unit {id} fixed: {e:#}");
        }
    }
}

/// The least recently tried goes first. One that is still not known gets the same line again, which
/// records that it was tried. It stops when the forge or the remote does not answer, so an outage
/// costs one question.
pub fn ask_again(ctx: &Context, root: &Path) -> Result<()> {
    let store = RunLog::sibling_open(&*ctx.vcs, root, GRADES_FILE)?;
    for silent in silent_lines(&store.read::<Line>()?)
        .into_iter()
        .take(ASKED_AGAIN_MAX)
    {
        let commit = &silent.commit;
        let found = made_for_find(ctx, root, commit);
        let mut unanswered = matches!(found, Ok(MadeFor::NotSaid));
        let (origin, why) = match found {
            Ok(made_for) => origin_find(&silent.fixed_by, commit, made_for, silent.why),
            Err(e) => match ctx.vcs.commit_gone(root, commit) {
                Ok(true) => (
                    Origin::NotKnown,
                    format!(
                        "commit {commit} is no longer in the repository; the session said: {}",
                        silent.why
                    ),
                ),
                // It may have been fetched just now, and a later try reads it.
                said @ (Ok(false) | Err(_)) => {
                    unanswered = said.is_err();
                    eprintln!("ns: cannot find the unit of commit {commit}: {e:#}");
                    origin_find(&silent.fixed_by, commit, MadeFor::NotSaid, silent.why)
                }
            },
        };
        store.append(&line(&silent.fixed_by, &origin, &why))?;
        if unanswered {
            break;
        }
    }
    Ok(())
}

struct Silent {
    /// The place of its last line, which was written when the forge was last asked.
    tried: usize,
    fixed_by: String,
    commit: String,
    why: String,
}

fn silent_lines(lines: &[Line]) -> Vec<Silent> {
    let mut silent: Vec<Silent> = parse(lines)
        .into_iter()
        .filter_map(|defect| {
            let Origin::Commit {
                commit,
                made_for: MadeFor::NotSaid,
            } = defect.origin
            else {
                return None;
            };
            let fixed_by = defect.fixed_by;
            let (tried, line) = lines.iter().enumerate().rfind(|(_, line)| {
                line.unit.as_ref() == Some(&fixed_by) && line.commit.as_ref() == Some(&commit)
            })?;
            Some(Silent {
                tried,
                fixed_by,
                commit,
                why: line.why.clone().unwrap_or_default(),
            })
        })
        .collect();
    silent.sort_by_key(|s| s.tried);
    silent
}

/// A commit made for unit `id` itself never merged with the defect. `why` is what the session said.
fn origin_find(id: &str, commit: &str, made_for: MadeFor, why: String) -> (Origin, String) {
    match made_for {
        MadeFor::Unit(unit) if unit == id => (Origin::NoChange, own_say(commit)),
        MadeFor::Unit(_) | MadeFor::NoUnit | MadeFor::NotSaid => {
            let commit = commit.to_string();
            (Origin::Commit { commit, made_for }, why)
        }
    }
}

fn own_say(commit: &str) -> String {
    format!("commit {commit} is the unit's own")
}

/// As [`origin_of`] reads it.
fn line(unit: &str, origin: &Origin, why: &str) -> Value {
    let version = env!("CARGO_PKG_VERSION");
    match origin {
        Origin::Commit { commit, made_for } => match made_for {
            MadeFor::Unit(introduced_in) => json!({
                "unit": unit, "origin": "commit", "why": why, "version": version,
                "commit": commit, "introduced_in": introduced_in,
            }),
            MadeFor::NoUnit => json!({
                "unit": unit, "origin": "commit", "why": why, "version": version,
                "commit": commit, "introduced_in": null,
            }),
            MadeFor::NotSaid => json!({
                "unit": unit, "origin": "commit", "why": why, "version": version,
                "commit": commit, "forge_silent": true,
            }),
        },
        Origin::NoChange => {
            json!({ "unit": unit, "origin": "no_change", "why": why, "version": version })
        }
        Origin::NotKnown => {
            json!({ "unit": unit, "origin": "not_known", "why": why, "version": version })
        }
    }
}

pub fn keep(ctx: &Context, root: &Path, id: &str, dir: &Path) -> Result<()> {
    let store = RunLog::sibling_open(&*ctx.vcs, root, GRADES_FILE)?;
    let kept: Vec<Line> = store.read()?;
    if kept
        .iter()
        .any(|line| line.unit.as_deref() == Some(id) && line.origin.is_there())
    {
        return Ok(());
    }
    let summary = BuildSummary::read(dir, id).ok();
    let stated = match summary.and_then(|s| stated(s.as_str())) {
        Some(stated) => stated,
        None => {
            let unit = crate::forge::unit_recorded_get(ctx.forge.as_ref(), root, ctx.unit)?;
            match brief::diagnosis(&unit.body).as_deref().and_then(stated) {
                Some(stated) => stated,
                None if is_fix(&unit) => Stated {
                    origin: Named::NotKnown,
                    why: "the build did not say".to_string(),
                },
                None => return Ok(()),
            }
        }
    };
    let (origin, why) = match stated.origin {
        Named::NoChange => (Origin::NoChange, stated.why),
        Named::NotKnown => (Origin::NotKnown, stated.why),
        Named::Commit(named) => match commit_check(ctx, root, dir, id, &named)? {
            Checked::Refused(why) => (
                Origin::NotKnown,
                format!("{why}; the session said: {}", stated.why),
            ),
            Checked::Own(commit) => (Origin::NoChange, own_say(&commit)),
            Checked::Commit(commit) => {
                let made_for = made_for_find(ctx, root, &commit)?;
                origin_find(id, &commit, made_for, stated.why)
            }
        },
    };
    store.append(&line(id, &origin, &why))
}

enum Checked {
    Commit(String),
    Own(String),
    Refused(String),
}

fn commit_check(ctx: &Context, root: &Path, dir: &Path, id: &str, named: &str) -> Result<Checked> {
    let found = ctx.vcs.commit_find(root, named).ok();
    // A branch or a tag can have a name of digits too.
    let Some(commit) = found.filter(|id| id.starts_with(&named.to_ascii_lowercase())) else {
        return Ok(Checked::Refused(format!("there is no commit {named}")));
    };
    let made_on = match change_base_find(ctx.vcs.as_ref(), ctx.forge.as_ref(), root, id) {
        Ok(base) => base,
        Err(_) => ctx.vcs.workspace_base_find(dir)?,
    };
    if !ctx.vcs.commit_contains(root, &made_on, &commit)? {
        if ctx.vcs.workspace_contains(dir, &commit)? {
            return Ok(Checked::Own(commit));
        }
        return Ok(Checked::Refused(format!(
            "commit {commit} is not on the base branch before the fix"
        )));
    }
    Ok(Checked::Commit(commit))
}

pub fn parse(lines: &[Line]) -> Vec<Defect> {
    let mut defects: Vec<Defect> = Vec::new();
    for line in lines {
        let (Some(unit), Some(at), Some(origin)) = (&line.unit, line.at, origin_of(line)) else {
            continue;
        };
        match defects.iter_mut().find(|d| d.fixed_by == *unit) {
            Some(defect) => defect.origin = origin,
            None => defects.push(Defect {
                fixed_by: unit.clone(),
                origin,
                at,
            }),
        }
    }
    defects
}

fn origin_of(line: &Line) -> Option<Origin> {
    match line.origin.text()? {
        "commit" => Some(Origin::Commit {
            commit: line.commit.clone()?,
            made_for: match &line.introduced_in {
                Some(unit) => MadeFor::Unit(unit.clone()),
                None if line.forge_silent == Some(true) => MadeFor::NotSaid,
                None => MadeFor::NoUnit,
            },
        }),
        "no_change" => Some(Origin::NoChange),
        "not_known" => Some(Origin::NotKnown),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Merge<'a> {
    pub at: EpochSeconds,
    pub commit: Option<&'a str>,
}

/// Only a merge leads to `retrospective`.
pub fn merges(entries: &[Entry]) -> BTreeMap<&str, Merge<'_>> {
    let mut merges: BTreeMap<&str, Merge> = BTreeMap::new();
    let mut said: BTreeMap<&str, i64> = BTreeMap::new();
    for e in entries {
        let (Some(unit), Some(at)) = (e.unit.as_deref(), e.at) else {
            continue;
        };
        if e.is_to(State::Retrospective) || e.merged_at.is_some() || e.merged_as.is_some() {
            let merge = merges.entry(unit).or_insert(Merge { at, commit: None });
            merge.commit = e.merged_as.as_deref().or(merge.commit);
        }
        if let Some(merged_at) = e.merged_at {
            said.insert(unit, merged_at);
        }
    }
    for (unit, at) in said {
        if let Some(merge) = merges.get_mut(unit) {
            merge.at = at;
        }
    }
    merges
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loose::lines;

    fn read(text: &str) -> (Named, String) {
        let stated = stated(text).unwrap();
        (stated.origin, stated.why)
    }

    #[test]
    fn the_line_names_a_commit_no_change_or_that_it_is_not_known() {
        let commit = |id: &str| Named::Commit(id.to_string());
        for (text, origin, why) in [
            (
                "INTRODUCED BY: 1a2b3c4 it dropped the guard",
                commit("1a2b3c4"),
                "it dropped the guard",
            ),
            (
                "INTRODUCED BY: Commit `1a2b3c4` it dropped the guard",
                commit("1a2b3c4"),
                "it dropped the guard",
            ),
            (
                "- **INTRODUCED BY:** `1a2b3c4d`: bisected",
                commit("1a2b3c4d"),
                "bisected",
            ),
            (
                "INTRODUCED BY: NONE the forge changed its answer",
                Named::NoChange,
                "the forge changed its answer",
            ),
            (
                "INTRODUCED BY: NOT KNOWN - two commits fit",
                Named::NotKnown,
                "two commits fit",
            ),
            (
                "INTRODUCED BY: NOT KNOWN",
                Named::NotKnown,
                "no reason given",
            ),
        ] {
            assert_eq!(read(text), (origin, why.to_string()), "{text}");
        }
    }

    #[test]
    fn the_rules_of_the_build_and_the_diagnosis_ask_for_every_form_of_the_line() {
        for name in [crate::skill::BUILD, crate::skill::TROUBLESHOOT] {
            let told = crate::skill::load_for_unit(name).unwrap();
            for form in ["<commit>", "NONE", "NOT KNOWN"] {
                let line = format!("`{MARKER} {form} <why>`");
                assert!(told.contains(&line), "{name}: {line}");
            }
            assert!(told.contains("never guess"), "{name}");
        }
    }

    #[test]
    fn a_name_that_can_move_is_no_commit() {
        for named in ["HEAD~3", "main", "v1.0.0", "abc", "<commit> <why>"] {
            let (origin, why) = read(&format!("INTRODUCED BY: {named}"));
            assert_eq!(origin, Named::NotKnown, "{named}");
            assert!(why.starts_with("the line names no commit"), "{why}");
        }
    }

    #[test]
    fn the_last_line_counts_and_a_mention_in_a_sentence_does_not() {
        let text = "INTRODUCED BY: 1111111 a\nINTRODUCED BY: 2222222 b\nWe wrote INTRODUCED BY: x";
        assert_eq!(read(text).0, Named::Commit("2222222".into()));
        assert_eq!(stated("Changed the INTRODUCED BY: line."), None);
    }

    #[test]
    fn a_line_with_no_origin_is_no_defect() {
        let kept = [
            json!({"unit": "1", "rubric": "a", "pass": true, "at": 5}),
            json!({"unit": "2", "origin": "commit", "commit": "abc", "introduced_in": null, "at": 6}),
            json!({"unit": "3", "origin": "later", "at": 7}),
        ];
        assert_eq!(
            parse(&lines(&kept)),
            [Defect {
                fixed_by: "2".into(),
                origin: Origin::Commit {
                    commit: "abc".into(),
                    made_for: MadeFor::NoUnit
                },
                at: 6
            }]
        );
    }

    #[test]
    fn the_last_line_of_a_unit_says_the_origin_and_the_first_when_it_was_fixed() {
        let silent = |unit: &str, at: i64| json!({"unit": unit, "origin": "commit", "commit": "abc", "why": "a", "forge_silent": true, "at": at});
        let mut kept = vec![silent("2", 6), silent("3", 7)];
        let waiting = |kept: &[Value]| -> Vec<String> {
            silent_lines(&lines(kept))
                .into_iter()
                .map(|s| s.fixed_by)
                .collect()
        };
        assert_eq!(waiting(&kept), ["2", "3"]);
        let answered = |fixed_by: &str, made_for| {
            let why = silent_lines(&lines(&kept)).remove(0).why;
            let (origin, why) = origin_find(fixed_by, "abc", made_for, why);
            line(fixed_by, &origin, &why)
        };
        let version = env!("CARGO_PKG_VERSION");
        let mut said = answered("2", MadeFor::Unit("1".into()));
        assert_eq!(
            said,
            json!({"unit": "2", "origin": "commit", "commit": "abc", "why": "a", "introduced_in": "1", "version": version})
        );
        assert_eq!(
            answered("2", MadeFor::NoUnit),
            json!({"unit": "2", "origin": "commit", "commit": "abc", "why": "a", "introduced_in": null, "version": version})
        );
        assert_eq!(
            answered("2", MadeFor::NotSaid),
            json!({"unit": "2", "origin": "commit", "commit": "abc", "why": "a", "forge_silent": true, "version": version})
        );
        let own = answered("3", MadeFor::Unit("3".into()));
        assert_eq!(own["origin"], "no_change");
        assert!(own.get("commit").is_none());
        said["at"] = 90.into();
        kept.push(said);
        assert_eq!(waiting(&kept), ["3"]);
        let defects = parse(&lines(&kept));
        assert_eq!(defects.len(), 2);
        assert_eq!(defects[0].at, 6);
        assert_eq!(
            defects[0].origin,
            Origin::Commit {
                commit: "abc".into(),
                made_for: MadeFor::Unit("1".into())
            }
        );
    }

    #[test]
    fn a_merge_is_when_the_forge_says_or_when_the_unit_reached_the_retrospective() {
        let events = [
            json!({"unit": "1", "from": "ship", "to": "retrospective", "at": 10}),
            json!({"unit": "2", "merged": 9, "merged_at": 5, "at": 20}),
            json!({"unit": "2", "from": "clean_up", "to": "retrospective", "at": 21}),
            json!({"unit": "2", "change_request": 9, "merged_at": 5, "merged_as": "abc", "at": 22}),
            json!({"unit": "3", "from": "ship", "to": "clean_up", "at": 30}),
        ];
        let merge = |at, commit| Merge { at, commit };
        assert_eq!(
            merges(&lines(&events)),
            BTreeMap::from([("1", merge(10, None)), ("2", merge(5, Some("abc")))])
        );
    }
}
