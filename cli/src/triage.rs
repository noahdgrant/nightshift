use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};

use crate::auto::STATE_PREFIX;
use crate::forge::{self, Comment, Forge, Unit, DISCLOSURE};
use crate::harness::{self, Harness, Sessions, Task, Writes};
use crate::record::Records;
use crate::states::risk::Risk;
use crate::vcs::Vcs;
use crate::{labels, plan_risk, record, record_approval, skill};

pub const CHOSEN_PREFIXES: [&str; 3] = ["type:", "priority:", "area:"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Build,
    Define,
    Repro,
    Info,
    Human,
    Wontfix,
}

impl Route {
    #[cfg(test)]
    pub const ALL: [Route; 6] = [
        Route::Build,
        Route::Define,
        Route::Repro,
        Route::Info,
        Route::Human,
        Route::Wontfix,
    ];

    pub fn parse(text: &str) -> Option<Route> {
        Some(match text {
            "build" => Route::Build,
            "define" => Route::Define,
            "repro" => Route::Repro,
            "info" => Route::Info,
            "human" => Route::Human,
            "wontfix" => Route::Wontfix,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Route::Build => "build",
            Route::Define => "define",
            Route::Repro => "repro",
            Route::Info => "info",
            Route::Human => "human",
            Route::Wontfix => "wontfix",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Route::Build => crate::auto::READY,
            Route::Define => crate::status::NEEDS_DEFINE,
            Route::Repro => crate::status::NEEDS_REPRO,
            Route::Info => crate::status::NEEDS_INFO,
            Route::Human => crate::status::WAITING_FOR_HUMAN,
            Route::Wontfix => crate::status::WONTFIX,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Triaged {
    pub route: Route,
    pub labels: Vec<String>,
    pub why: String,
    /// After [`run`], only those recorded.
    pub blocked_by: Vec<u64>,
    /// As the session wrote them. Empty when it named none.
    pub touches: String,
}

pub fn parse(reply: &str) -> Result<Triaged> {
    let mut route = None;
    let mut labels = Vec::new();
    let mut blocked_by = Vec::new();
    let mut touches = Vec::new();
    let mut why = Vec::new();
    for line in reply.lines() {
        if let Some(r) = line.trim().strip_prefix("ROUTE:") {
            route = Some(r.trim().to_string());
        } else if let Some(l) = line.trim().strip_prefix("LABELS:") {
            labels = l
                .split(',')
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
        } else if let Some(t) = line.trim().strip_prefix("TOUCHES:") {
            touches.push(t.trim());
        } else if let Some(b) = line.trim().strip_prefix("BLOCKED_BY:") {
            blocked_by = b
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|n| n.parse().ok())
                .collect();
            blocked_by.dedup();
        } else {
            why.push(line);
        }
    }
    let route = route.context("the answer has no ROUTE line")?;
    let route = Route::parse(&route).with_context(|| format!("unknown route {route:?}"))?;
    if let Some(bad) = labels
        .iter()
        .find(|l| !CHOSEN_PREFIXES.iter().any(|p| l.starts_with(p)))
    {
        bail!(
            "triage asked for the label {bad:?}, which only type, priority and area labels may be"
        );
    }
    let why = why.join("\n").trim().to_string();
    if why.is_empty() {
        bail!("the answer gives no reason");
    }
    Ok(Triaged {
        route,
        labels,
        why,
        blocked_by,
        touches: touches.join(","),
    })
}

pub fn run(
    forge: &dyn Forge,
    harness: &dyn Harness,
    vcs: &dyn Vcs,
    root: &Path,
    number: u64,
    limits: &Sessions,
) -> Result<Triaged> {
    let mut unit = forge.unit_get(root, number)?;
    if !unit.from_team {
        bail!("the author of unit {number} is not on the team");
    }
    let comments = forge.unit_comments_list(root, number)?;
    let records = Records::of(&comments);
    let said = Said::since_question(&unit, &comments);
    // Of the description alone, for the clearance is for the text the session is given.
    let intent_line = record_approval::intent_cleared_line(&unit);
    unit.body = records.after(&unit.body);
    unit.body.push_str(&forge::thread(&unit.url, &said.team));
    let reply = harness
        .task_run(&Task {
            dir: root.to_path_buf(),
            prompt: prompt(&skill::load_for_unit(skill::TRIAGE)?, &unit),
            writes: Writes::Nothing,
            model: limits.model.map(str::to_string),
            effort: limits.effort.map(str::to_string),
            timeout: limits.timeout,
            resume: None,
            needs: crate::harness::Needs::Anything,
            keeps_workspace: false,
            env: BTreeMap::new(),
            events: None,
        })
        .map_err(harness::session_failed)?;
    if !reply.success {
        return Err(harness::session_failed(anyhow!(
            "the harness did not finish triaging unit {number}"
        )));
    }
    let mut triaged = parse(&reply.text)?;
    if triaged.route == Route::Info && !said.outside.is_empty() {
        triaged.why.push_str(&outside_note(&said.outside, number));
    }
    let mut skips_spec = None;
    if triaged.route == Route::Build && records.spec.is_none() {
        let named = plan_risk::Named::by_triage(&triaged.touches);
        let whole = format!("# {}\n\n{}", unit.title, unit.body);
        // An error leaves the unit as it was, to be triaged again.
        match plan_risk::judge(vcs, harness, root, named, &whole, limits.timeout)
            .map_err(harness::session_failed)?
        {
            Risk::Pass(reason) => skips_spec = Some(record_approval::quoted(&reason)),
            Risk::Hold(why) => {
                triaged.route = Route::Define;
                triaged.why.push_str(&format!(
                    "\n\nIt cannot skip the spec, because the change is risky: {}",
                    record_approval::quoted(&why)
                ));
            }
        }
    }
    let remove: Vec<String> = unit
        .labels
        .iter()
        // A label that is added and removed in one call can end up gone.
        .filter(|l| l.starts_with(STATE_PREFIX) && *l != triaged.route.label())
        .cloned()
        .collect();
    let split = labels::types_split(&forge::unit_types_get(forge, root), &triaged.labels);
    let mut add = split.labels;
    add.push(triaged.route.label().to_string());
    if let Some(name) = &split.native {
        forge.unit_type_set(root, number, name)?;
    }
    forge.unit_labels_set(root, number, &add, &remove)?;
    let mut body = comment(&triaged, split.native.as_deref(), &add);
    if let Some(reason) = skips_spec {
        let answered = if said.team.iter().all(|c| is_question(c)) {
            ""
        } else {
            ", with the team's answers,"
        };
        body = format!(
            "{intent_line}\n{body}\nThe spec is skipped: the intent itself{answered} says what passes or fails, no \
             path it names has an owner in `CODEOWNERS`, and the risk classifier passed it. \
             Its reason: {reason}\n"
        );
    }
    if let Err(e) = forge::unit_comment_post(forge, root, number, &body) {
        eprintln!("ns: unit {number} got no comment with the reason: {e:#}");
    }
    if triaged.route == Route::Wontfix {
        forge.unit_close(root, number)?;
    }
    triaged.blocked_by = blockers_record(forge, root, number, &triaged.blocked_by);
    Ok(triaged)
}

#[derive(Default)]
struct Said<'a> {
    /// The team's comments, and each question of `ns` among them, for an answer such as "the second
    /// one" means nothing without it.
    team: Vec<&'a Comment>,
    outside: Vec<&'a Comment>,
}

impl<'a> Said<'a> {
    fn since_question(unit: &Unit, comments: &'a [Comment]) -> Said<'a> {
        let asked = comments.iter().filter(|c| is_question(c)).map(|c| c.at);
        let since = match asked.min() {
            Some(at) => at,
            None if unit.labels.iter().any(|l| l == Route::Info.label()) => 0,
            None => return Said::default(),
        };
        let (team, outside): (Vec<_>, Vec<_>) = comments
            .iter()
            .filter(|c| c.changed_at >= since)
            .partition(|c| c.from_team);
        Said {
            team: team
                .into_iter()
                .filter(|c| is_question(c) || !c.by_ns() && !record::is_record(c))
                .collect(),
            outside,
        }
    }
}

fn is_question(comment: &Comment) -> bool {
    comment.from_team
        && comment.body.starts_with(DISCLOSURE)
        && record::opened(&comment.body)
            .lines()
            .next()
            .is_some_and(|first| {
                first.starts_with(COMMENT_OPENS) && first.contains(&routed(Route::Info))
            })
}

/// It holds none of their words, for later sessions take this comment for the team's.
fn outside_note(outside: &[&Comment], number: u64) -> String {
    let mut by: Vec<String> = outside
        .iter()
        .map(|c| match c.author.as_str() {
            "" => "a deleted account".to_string(),
            author => format!("`{author}`"),
        })
        .collect();
    by.sort();
    by.dedup();
    format!(
        "\n\nFrom outside the team, since the question, came comments by: {}. See whether they settle \
         it. If so, give the answer in a comment of your own, then run `ns unit triage {number}`.",
        by.join(", ")
    )
}

/// A failure of the forge is only said: the route is already decided.
fn blockers_record(forge: &dyn Forge, root: &Path, number: u64, wanted: &[u64]) -> Vec<u64> {
    if wanted.is_empty() {
        return Vec::new();
    }
    let open: Vec<u64> = match forge.unit_list(root) {
        Ok(units) => units.iter().map(|u| u.number).collect(),
        Err(e) => {
            eprintln!("ns: unit {number} was not recorded as blocked: {e:#}");
            return Vec::new();
        }
    };
    let mut recorded = Vec::new();
    for &blocker in wanted {
        if blocker == number {
            eprintln!("ns: unit {number} cannot be blocked by itself, ignoring it");
        } else if !open.contains(&blocker) {
            eprintln!("ns: unit {blocker} is not an open unit, so it does not block unit {number}");
        } else if let Err(e) = forge.unit_blocker_add(root, number, blocker) {
            eprintln!("ns: unit {number} was not recorded as blocked by {blocker}: {e:#}");
        } else {
            recorded.push(blocker);
        }
    }
    recorded
}

const COMMENT_OPENS: &str = "`ns unit triage` ";

fn routed(route: Route) -> String {
    format!("routed this unit to **{}**", route.name())
}

fn comment(triaged: &Triaged, native: Option<&str>, labels: &[String]) -> String {
    let mut set: Vec<String> = native.map(|t| format!("type {t}")).into_iter().collect();
    set.push(
        labels
            .iter()
            .map(|l| format!("`{l}`"))
            .collect::<Vec<_>>()
            .join(", "),
    );
    format!(
        "{COMMENT_OPENS}{} {} and set {}.\n\n{}\n",
        env!("CARGO_PKG_VERSION"),
        routed(triaged.route),
        set.join(" and "),
        triaged.why
    )
}

fn prompt(skill: &str, unit: &Unit) -> String {
    format!(
        "{skill}\n\n# The unit\n\n## {}\n\n{}\n\nIts labels: {}\n",
        unit.title,
        unit.body,
        unit.labels.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_comes_before_the_two_closing_lines() {
        let t =
            parse("Clear and small.\n\nLABELS: type:feat, priority:high\nROUTE: build\n").unwrap();
        assert_eq!(t.route, Route::Build);
        assert_eq!(t.labels, ["type:feat", "priority:high"]);
        assert_eq!(t.why, "Clear and small.");
    }

    #[test]
    fn a_blocked_by_line_lists_unit_numbers_once_each() {
        let t = parse("Text.\nBLOCKED_BY: 3, 4, 4\nROUTE: build").unwrap();
        assert_eq!(t.blocked_by, [3, 4]);
        let t = parse("Text.\nBLOCKED_BY: [7]\nROUTE: build").unwrap();
        assert_eq!(t.blocked_by, [7]);
        assert!(parse("Text.\nROUTE: build").unwrap().blocked_by.is_empty());
    }

    #[test]
    fn an_answer_without_a_route_or_with_an_unknown_one_is_refused() {
        assert!(parse("Text.\nLABELS: type:fix").is_err());
        assert!(parse("Text.\nROUTE: ship").is_err());
    }

    #[test]
    fn a_harness_may_not_choose_a_state() {
        let err = parse("Text.\nLABELS: status:ready-for-agent\nROUTE: build").unwrap_err();
        assert!(err.to_string().contains("status:ready-for-agent"));
    }

    #[test]
    fn an_answer_with_no_reason_is_refused() {
        assert!(parse("ROUTE: build").is_err());
    }
}
