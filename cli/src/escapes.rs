//! Which change introduced the defect a unit fixes. The session that builds the fix names the
//! commit, or the one that diagnosed it does, and `ns` checks it and finds its unit. The answer is
//! kept in `grades.jsonl`, for the workspace is soon gone.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Result;
use serde_json::{json, Value};

use crate::forge::{ChangeRequest, ChangeState, EpochSeconds, Unit};
use crate::runlog::RunLog;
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
    let events = RunLog::open(ctx.vcs.as_ref(), root)?.events()?;
    let recorded = events
        .iter()
        .find(|e| e["merged_as"] == commit)
        .and_then(|e| e["unit"].as_str());
    if let Some(unit) = recorded {
        return Ok(MadeFor::Unit(unit.to_string()));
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

fn merged_keep(ctx: &Context, root: &Path, id: &str, cr: &ChangeRequest) -> Result<()> {
    let log = RunLog::open(ctx.vcs.as_ref(), root)?;
    let known = |key: &str, value: Value| {
        log.events()
            .map(|all| all.iter().any(|e| e["unit"] == id && e[key] == value))
    };
    let kept = match (&cr.merged_as, cr.merged_at) {
        (Some(commit), _) => known("merged_as", commit.as_str().into())?,
        (None, Some(at)) => known("merged_at", at.into())?,
        (None, None) => true,
    };
    if kept {
        return Ok(());
    }
    let mut event = json!({ "unit": id, "change_request": cr.number });
    if let Some(at) = cr.merged_at {
        event["merged_at"] = at.into();
    }
    if let Some(commit) = &cr.merged_as {
        event["merged_as"] = commit.as_str().into();
    }
    log.append(&event)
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
    for silent in silent_lines(&store.events()?)
        .into_iter()
        .take(ASKED_AGAIN_MAX)
    {
        let mut line = silent.line;
        let commit = &silent.commit;
        let found = made_for_find(ctx, root, commit);
        let mut unanswered = matches!(found, Ok(MadeFor::NotSaid));
        match found {
            Ok(made_for) => made_for_put(&mut line, &silent.fixed_by, commit, made_for),
            Err(e) => match ctx.vcs.commit_gone(root, commit) {
                Ok(true) => gone_put(&mut line, commit),
                // It may have been fetched just now, and a later try reads it.
                said @ (Ok(false) | Err(_)) => {
                    unanswered = said.is_err();
                    eprintln!("ns: cannot find the unit of commit {commit}: {e:#}");
                    made_for_put(&mut line, &silent.fixed_by, commit, MadeFor::NotSaid);
                }
            },
        }
        line["version"] = env!("CARGO_PKG_VERSION").into();
        store.append(&line)?;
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
    line: Value,
}

fn silent_lines(events: &[Value]) -> Vec<Silent> {
    let mut silent: Vec<Silent> = parse(events)
        .into_iter()
        .filter_map(|defect| {
            let Origin::Commit {
                commit,
                made_for: MadeFor::NotSaid,
            } = defect.origin
            else {
                return None;
            };
            let said = |e: &Value| e["unit"] == defect.fixed_by.as_str() && e["commit"] == commit;
            let (tried, line) = events.iter().enumerate().rfind(|(_, e)| said(e))?;
            let mut line = line.clone();
            line.as_object_mut()?.remove("forge_silent");
            let fixed_by = defect.fixed_by;
            Some(Silent {
                tried,
                fixed_by,
                commit,
                line,
            })
        })
        .collect();
    silent.sort_by_key(|s| s.tried);
    silent
}

/// A commit made for unit `id` itself never merged with the defect.
fn made_for_put(line: &mut Value, id: &str, commit: &str, made_for: MadeFor) {
    line["origin"] = "commit".into();
    line["commit"] = commit.into();
    match made_for {
        MadeFor::Unit(unit) if unit == id => own_put(line, commit),
        MadeFor::Unit(unit) => line["introduced_in"] = unit.into(),
        MadeFor::NoUnit => line["introduced_in"] = Value::Null,
        MadeFor::NotSaid => line["forge_silent"] = true.into(),
    }
}

fn own_put(line: &mut Value, commit: &str) {
    line["origin"] = "no_change".into();
    line["why"] = format!("commit {commit} is the unit's own").into();
    if let Some(fields) = line.as_object_mut() {
        fields.remove("commit");
    }
}

fn gone_put(line: &mut Value, commit: &str) {
    let said = line["why"].as_str().unwrap_or_default();
    let why = format!("commit {commit} is no longer in the repository; the session said: {said}");
    line["origin"] = "not_known".into();
    line["why"] = why.into();
    if let Some(fields) = line.as_object_mut() {
        fields.remove("commit");
    }
}

pub fn keep(ctx: &Context, root: &Path, id: &str, dir: &Path) -> Result<()> {
    let store = RunLog::sibling_open(&*ctx.vcs, root, GRADES_FILE)?;
    let kept = store.events()?;
    if kept
        .iter()
        .any(|e| e["unit"] == id && e.get("origin").is_some())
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
    let mut line = json!({ "unit": id, "why": stated.why, "version": env!("CARGO_PKG_VERSION") });
    match stated.origin {
        Named::NoChange => line["origin"] = "no_change".into(),
        Named::NotKnown => line["origin"] = "not_known".into(),
        Named::Commit(named) => match commit_check(ctx, root, dir, id, &named)? {
            Checked::Refused(why) => {
                line["origin"] = "not_known".into();
                line["why"] = format!("{why}; the session said: {}", stated.why).into();
            }
            Checked::Own(commit) => own_put(&mut line, &commit),
            Checked::Commit(commit) => {
                let made_for = made_for_find(ctx, root, &commit)?;
                made_for_put(&mut line, id, &commit, made_for);
            }
        },
    }
    store.append(&line)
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

pub fn parse(events: &[Value]) -> Vec<Defect> {
    let mut defects: Vec<Defect> = Vec::new();
    for e in events {
        let (Some(unit), Some(at), Some(origin)) =
            (e["unit"].as_str(), e["at"].as_i64(), origin_of(e))
        else {
            continue;
        };
        match defects.iter_mut().find(|d| d.fixed_by == unit) {
            Some(defect) => defect.origin = origin,
            None => defects.push(Defect {
                fixed_by: unit.to_string(),
                origin,
                at,
            }),
        }
    }
    defects
}

fn origin_of(line: &Value) -> Option<Origin> {
    match line["origin"].as_str()? {
        "commit" => Some(Origin::Commit {
            commit: line["commit"].as_str()?.to_string(),
            made_for: match line["introduced_in"].as_str() {
                Some(unit) => MadeFor::Unit(unit.to_string()),
                None if line["forge_silent"] == true => MadeFor::NotSaid,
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
pub fn merges(events: &[Value]) -> BTreeMap<&str, Merge<'_>> {
    let mut merges: BTreeMap<&str, Merge> = BTreeMap::new();
    let mut said: BTreeMap<&str, i64> = BTreeMap::new();
    for e in events {
        let (Some(unit), Some(at)) = (e["unit"].as_str(), e["at"].as_i64()) else {
            continue;
        };
        if e["to"] == "retrospective" || e["merged_at"].is_i64() || e["merged_as"].is_string() {
            let merge = merges.entry(unit).or_insert(Merge { at, commit: None });
            merge.commit = e["merged_as"].as_str().or(merge.commit);
        }
        if let Some(merged_at) = e["merged_at"].as_i64() {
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
        let lines = [
            json!({"unit": "1", "rubric": "a", "pass": true, "at": 5}),
            json!({"unit": "2", "origin": "commit", "commit": "abc", "introduced_in": null, "at": 6}),
            json!({"unit": "3", "origin": "later", "at": 7}),
        ];
        assert_eq!(
            parse(&lines),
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
        let mut lines = vec![silent("2", 6), silent("3", 7)];
        let waiting = |lines: &[Value]| -> Vec<String> {
            silent_lines(lines)
                .into_iter()
                .map(|s| s.fixed_by)
                .collect()
        };
        assert_eq!(waiting(&lines), ["2", "3"]);
        let mut said = silent_lines(&lines).remove(0).line;
        made_for_put(&mut said, "2", "abc", MadeFor::Unit("1".into()));
        said["at"] = 90.into();
        assert_eq!(
            said,
            json!({"unit": "2", "origin": "commit", "commit": "abc", "why": "a", "introduced_in": "1", "at": 90})
        );
        lines.push(said);
        assert_eq!(waiting(&lines), ["3"]);
        let defects = parse(&lines);
        assert_eq!(defects.len(), 2);
        assert_eq!(defects[0].at, 6);
        assert_eq!(
            defects[0].origin,
            Origin::Commit {
                commit: "abc".into(),
                made_for: MadeFor::Unit("1".into())
            }
        );
        let mut own = silent_lines(&lines).remove(0).line;
        made_for_put(&mut own, "3", "abc", MadeFor::Unit("3".into()));
        assert_eq!(own["origin"], "no_change");
        assert!(own.get("commit").is_none());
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
            merges(&events),
            BTreeMap::from([("1", merge(10, None)), ("2", merge(5, Some("abc")))])
        );
    }
}
