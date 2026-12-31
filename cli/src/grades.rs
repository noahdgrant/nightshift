use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Datelike, Duration};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::escapes::{self, Defect};
use crate::finding_outcomes;
use crate::forge::EpochSeconds;
use crate::harness::{Harness, Tokens, Usage};
use crate::loose::{object, objects, plain, Field};
use crate::numbers::{float, percent, ratio};
use crate::review_rounds;
use crate::rubric::Grade;
use crate::runlog;
use crate::stages;
use crate::state::State;
use crate::transcripts::Session;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionUse {
    pub state: String,
    pub usage: Usage,
    /// `None` is the harness's own, or not known, as in a line written before it was recorded.
    pub effort: Option<String>,
}

impl SessionUse {
    fn to_json(&self) -> Value {
        json!({
            "state": self.state,
            "model": self.usage.model,
            "effort": self.effort,
            "tokens": self.usage.tokens,
        })
    }

    fn of(line: &SessionLine) -> Option<SessionUse> {
        Some(SessionUse {
            state: line.state.clone()?,
            usage: Usage {
                model: line.model.clone(),
                tokens: line.tokens,
            },
            effort: line.effort.clone(),
        })
    }
}

/// One line of `grades.jsonl`, which is a grade, or says where the defect a unit fixed came from.
/// Another version of `ns` may have written it, so every field may be missing.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Line {
    #[serde(deserialize_with = "plain")]
    pub unit: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub at: Option<EpochSeconds>,
    #[serde(deserialize_with = "plain")]
    pub version: Option<String>,

    // Of a grade.
    pub rubric: Field<String>,
    #[serde(deserialize_with = "plain")]
    pub score: Option<f64>,
    #[serde(deserialize_with = "plain")]
    pub pass: Option<bool>,
    #[serde(deserialize_with = "plain")]
    pub reason: Option<String>,
    #[serde(deserialize_with = "objects")]
    sessions: Vec<SessionLine>,

    // Of a defect.
    pub origin: Field<String>,
    #[serde(deserialize_with = "plain")]
    pub why: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub commit: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub introduced_in: Option<String>,
    #[serde(deserialize_with = "plain")]
    pub forge_silent: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SessionLine {
    #[serde(deserialize_with = "plain")]
    state: Option<String>,
    #[serde(deserialize_with = "plain")]
    model: Option<String>,
    #[serde(deserialize_with = "object")]
    tokens: Option<Tokens>,
    #[serde(deserialize_with = "plain")]
    effort: Option<String>,
}

/// A transcript that cannot be read has no data: the grading session has already run by now, and a
/// grade is worth more than the tokens beside it. A supervised session has an empty transcript, and
/// its model is kept beside it.
pub fn sessions_use(sessions: &[Session], harness: &dyn Harness) -> Vec<SessionUse> {
    sessions
        .iter()
        .map(|session| SessionUse {
            state: session.state.to_string(),
            usage: match std::fs::read(&session.path) {
                Ok(raw) if raw.is_empty() => Usage {
                    model: session.model.clone(),
                    tokens: None,
                },
                Ok(raw) => harness.transcript_usage(&String::from_utf8_lossy(&raw)),
                Err(_) => Usage::default(),
            },
            effort: session.effort.clone(),
        })
        .collect()
}

/// The grade lines of a retrospective are written before anything else could say what it used.
pub fn with_retrospective(mut sessions: Vec<SessionUse>) -> Vec<SessionUse> {
    if !sessions.iter().any(|s| s.state == "retrospective") {
        sessions.push(SessionUse {
            state: "retrospective".into(),
            usage: Usage::default(),
            effort: None,
        });
    }
    sessions
}

#[derive(Debug, PartialEq)]
pub struct Entry {
    pub unit: String,
    pub rubric: String,
    pub pass: bool,
    pub at: EpochSeconds,
    pub version: String,
    pub sessions: Vec<SessionUse>,
}

impl Entry {
    fn built_on(&self) -> Option<BuiltOn> {
        let build = self.sessions.iter().rfind(|s| s.state == "build")?;
        Some(BuiltOn {
            model: build.usage.model.clone()?,
            effort: build.effort.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct BuiltOn {
    model: String,
    effort: Option<String>,
}

impl BuiltOn {
    fn label(&self) -> String {
        match &self.effort {
            Some(effort) => format!("{} ({effort})", self.model),
            None => self.model.clone(),
        }
    }
}

/// The run log adds `at` when it appends the line.
pub fn line(unit: &str, grade: &Grade, pass: bool, base: &str, sessions: &[SessionUse]) -> Value {
    json!({
        "unit": unit,
        "rubric": grade.rubric,
        "score": grade.score,
        "pass": pass,
        "reason": grade.reason,
        "version": env!("CARGO_PKG_VERSION"),
        "base": base,
        "sessions": sessions.iter().map(SessionUse::to_json).collect::<Vec<_>>(),
    })
}

pub fn parse(lines: &[Line]) -> Vec<Entry> {
    lines
        .iter()
        .filter_map(|line| {
            Some(Entry {
                unit: line.unit.clone()?,
                rubric: line.rubric.read().cloned()?,
                pass: line.pass?,
                at: line.at?,
                version: line.version.clone()?,
                sessions: line.sessions.iter().filter_map(SessionUse::of).collect(),
            })
        })
        .collect()
}

pub fn week_of(at: i64) -> Option<String> {
    let week = DateTime::from_timestamp(at, 0)?.iso_week();
    Some(format!("{}-W{:02}", week.year(), week.week()))
}

pub fn weeks_back(now: i64, weeks: u32) -> Vec<String> {
    let Some(today) = DateTime::from_timestamp(now, 0).map(|t| t.date_naive()) else {
        return Vec::new();
    };
    // No week is before the first date there is.
    let mut keys: Vec<String> = (0..weeks)
        .map_while(|back| today.checked_sub_signed(Duration::weeks(back.into())))
        .map(|day| {
            let week = day.iso_week();
            format!("{}-W{:02}", week.year(), week.week())
        })
        .collect();
    keys.reverse();
    keys
}

fn version_key(version: &str) -> Vec<u64> {
    version
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|n| n.parse().ok())
        .collect()
}

#[derive(Debug, PartialEq)]
pub struct Cell {
    pub period: String,
    pub rubric: String,
    pub grades: usize,
    pub passed: usize,
}

struct Kept<'a> {
    entry: &'a Entry,
    week: String,
}

#[derive(Default)]
struct Tally {
    grades: usize,
    passed: usize,
}

/// By the week the waits ended in.
#[derive(Debug, PartialEq)]
pub struct WaitRow {
    pub period: String,
    /// `spec`, `plan` or `merge`.
    pub waited: &'static str,
    pub units: usize,
    pub median_hours: f64,
    pub p90_hours: f64,
}

#[derive(Serialize)]
struct WaitLine<'a> {
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    approval_of: Option<&'static str>,
    period: &'a str,
    units: usize,
    median_hours: f64,
    p90_hours: f64,
}

#[derive(Serialize)]
struct ModelLine<'a> {
    #[serde(flatten)]
    line: Value,
    /// Last, so it takes the place of the one in `line`.
    period: &'a str,
    effort: Option<&'a str>,
}

/// By the week the units merged in. The hours run from a unit's first move to its merge.
#[derive(Debug, PartialEq)]
pub struct CycleRow {
    pub period: String,
    pub units: usize,
    pub median_hours: f64,
    pub p90_hours: f64,
    pub median_tokens: Option<f64>,
    pub p90_tokens: Option<f64>,
    pub no_tokens: usize,
    /// In percent, over the units with token data.
    pub retro_share: Option<f64>,
    pub above_level: bool,
}

/// By the week of the units' last move.
#[derive(Debug, PartialEq)]
pub struct UnmergedRow {
    pub period: String,
    pub units: usize,
    pub tokens: u64,
}

pub struct Report {
    pub weeks: Vec<Cell>,
    pub stages: Vec<stages::Row>,
    pub waits: Vec<WaitRow>,
    pub cycles: Vec<CycleRow>,
    pub unmerged: Vec<UnmergedRow>,
    pub reviews: Vec<review_rounds::Row>,
    /// The units and the fixes that the escaped defects of `reviews` do not count.
    pub left_out: review_rounds::LeftOut,
    pub findings: Vec<finding_outcomes::Row>,
    /// In percent.
    pub retro_level: f64,
    pub versions: Vec<Cell>,
    /// The `period` is the model and the effort of the unit's `build`.
    pub models: Vec<Cell>,
    pub unmodelled: usize,
    week_keys: Vec<String>,
    version_keys: Vec<String>,
    model_keys: Vec<BuiltOn>,
    rubrics: Vec<String>,
}

fn labels(built: &[BuiltOn]) -> Vec<String> {
    built.iter().map(BuiltOn::label).collect()
}

pub fn report(entries: &[Entry], now: i64, weeks: u32) -> Report {
    let week_keys = weeks_back(now, weeks);
    let kept: Vec<Kept> = entries
        .iter()
        .filter_map(|entry| {
            Some(Kept {
                entry,
                week: week_of(entry.at)?,
            })
        })
        .filter(|k| week_keys.contains(&k.week))
        .collect();
    let rubrics: Vec<String> = kept
        .iter()
        .map(|k| k.entry.rubric.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut version_keys: Vec<String> = kept
        .iter()
        .map(|k| k.entry.version.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    version_keys.sort_by_key(|v| version_key(v));
    let model_keys: Vec<BuiltOn> = kept
        .iter()
        .filter_map(|k| k.entry.built_on())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let unmodelled = kept
        .iter()
        .filter(|k| k.entry.built_on().is_none())
        .map(|k| k.entry.unit.as_str())
        .collect::<BTreeSet<_>>()
        .len();
    let count = |period_of: &dyn Fn(&Kept) -> Option<String>| {
        let mut tally: BTreeMap<(String, String), Tally> = BTreeMap::new();
        for k in &kept {
            let Some(period) = period_of(k) else { continue };
            let t = tally.entry((period, k.entry.rubric.clone())).or_default();
            t.grades = t.grades.saturating_add(1);
            t.passed = t.passed.saturating_add(usize::from(k.entry.pass));
        }
        tally
    };
    let cells = |keys: &[String], tally: BTreeMap<(String, String), Tally>| {
        keys.iter()
            .flat_map(|k| rubrics.iter().map(move |r| (k, r)))
            .filter_map(|(k, r)| {
                let t = tally.get(&(k.clone(), r.clone()))?;
                Some(Cell {
                    period: k.clone(),
                    rubric: r.clone(),
                    grades: t.grades,
                    passed: t.passed,
                })
            })
            .collect()
    };
    Report {
        weeks: cells(&week_keys, count(&|k| Some(k.week.clone()))),
        stages: Vec::new(),
        waits: Vec::new(),
        cycles: Vec::new(),
        unmerged: Vec::new(),
        reviews: Vec::new(),
        left_out: review_rounds::LeftOut::default(),
        findings: Vec::new(),
        retro_level: 0.0,
        versions: cells(&version_keys, count(&|k| Some(k.entry.version.clone()))),
        models: cells(
            &labels(&model_keys),
            count(&|k| k.entry.built_on().map(|b| b.label())),
        ),
        unmodelled,
        week_keys,
        version_keys,
        model_keys,
        rubrics,
    }
}

const MERGE: &str = "merge";

/// `values` are sorted. `None` when there are none.
pub fn quantile(values: &[f64], q: f64) -> Option<f64> {
    let at = q * float(values.len().saturating_sub(1) as u64);
    let placed = || values.iter().zip((0_u32..).map(f64::from));
    let (low, _) = placed().take_while(|(_, place)| *place <= at).last()?;
    let (high, _) = placed().find(|(_, place)| *place >= at)?;
    Some(low + (high - low) * at.fract())
}

/// Zero for a time that ends before it starts.
fn hours(seconds: i64) -> f64 {
    float(u64::try_from(seconds).unwrap_or(0)) / 3600.0
}

fn waits(events: &[runlog::Entry], now: i64, weeks: u32) -> Vec<WaitRow> {
    let mut first: BTreeMap<&str, i64> = BTreeMap::new();
    let mut merged: BTreeMap<&str, i64> = BTreeMap::new();
    for e in events {
        let (Some(unit), Some(at)) = (e.unit.as_deref(), e.at) else {
            continue;
        };
        if e.not_merged.is_there() {
            first.entry(unit).or_insert(at);
        }
        if let Some(m) = e.merged_at {
            merged.insert(unit, m);
        }
    }
    let mut by_week: BTreeMap<(String, &'static str), Vec<f64>> = BTreeMap::new();
    let mut wait = |waited, ended: i64, seconds: i64| {
        if let Some(week) = week_of(ended) {
            by_week
                .entry((week, waited))
                .or_default()
                .push(hours(seconds));
        }
    };
    for approved in stages::approvals(events) {
        wait(approved.record, approved.at, approved.seconds);
    }
    for (unit, merged_at) in merged {
        if let Some(from) = first.get(unit) {
            wait(MERGE, merged_at, merged_at.saturating_sub(*from));
        }
    }
    weeks_back(now, weeks)
        .into_iter()
        .flat_map(|week| ["spec", "plan", MERGE].map(|waited| (week.clone(), waited)))
        .filter_map(|(period, waited)| {
            let mut hours = by_week.remove(&(period.clone(), waited))?;
            hours.sort_by(f64::total_cmp);
            Some(WaitRow {
                period,
                waited,
                units: hours.len(),
                median_hours: quantile(&hours, 0.5)?,
                p90_hours: quantile(&hours, 0.9)?,
            })
        })
        .collect()
}

fn entry_tokens(sessions: &[SessionUse]) -> Option<u64> {
    sessions
        .iter()
        .filter_map(|s| s.usage.tokens)
        .map(|t| t.billable())
        .reduce(u64::saturating_add)
}

pub fn unit_tokens(entries: &[Entry], unit: &str) -> Option<u64> {
    let latest = entries
        .iter()
        .filter(|e| e.unit == unit)
        .max_by_key(|e| e.at)?;
    entry_tokens(&latest.sessions)
}

fn retro_tokens(sessions: &[SessionUse]) -> u64 {
    sessions
        .iter()
        .filter(|s| s.state == "retrospective")
        .filter_map(|s| s.usage.tokens)
        .map(|t| t.billable())
        .fold(0, u64::saturating_add)
}

pub fn kept_tokens(harness: &dyn Harness, transcripts: &[String]) -> Option<u64> {
    let sessions: Vec<SessionUse> = transcripts
        .iter()
        .map(|t| SessionUse {
            state: String::new(),
            usage: harness.transcript_usage(t),
            effort: None,
        })
        .collect();
    entry_tokens(&sessions)
}

/// A unit that never merged is one whose last move is into `stuck`, where a closed change request
/// ends too. `kept` gives its tokens from the transcripts still kept.
fn cycles(
    events: &[runlog::Entry],
    entries: &[Entry],
    kept: &dyn Fn(&str) -> Option<u64>,
    now: i64,
    weeks: u32,
    level: f64,
) -> (Vec<CycleRow>, Vec<UnmergedRow>) {
    let mut first: BTreeMap<&str, i64> = BTreeMap::new();
    let mut last: BTreeMap<&str, (i64, bool)> = BTreeMap::new();
    let merged = escapes::merges(events);
    for e in events {
        let (Some(unit), Some(at)) = (e.unit.as_deref(), e.at) else {
            continue;
        };
        if e.to.text().is_some() {
            first.entry(unit).or_insert(at);
            last.insert(unit, (at, e.is_to(State::Stuck)));
        }
    }
    struct GradedUnit {
        at: i64,
        tokens: Option<u64>,
        retro_tokens: u64,
    }
    struct MergedUnit {
        hours: f64,
        tokens: Option<u64>,
        retro_tokens: u64,
    }
    let mut graded: BTreeMap<&str, GradedUnit> = BTreeMap::new();
    for entry in entries {
        let latest = graded.entry(entry.unit.as_str()).or_insert(GradedUnit {
            at: i64::MIN,
            tokens: None,
            retro_tokens: 0,
        });
        if entry.at >= latest.at {
            *latest = GradedUnit {
                at: entry.at,
                tokens: entry_tokens(&entry.sessions),
                retro_tokens: retro_tokens(&entry.sessions),
            };
        }
    }
    let keys = weeks_back(now, weeks);
    let mut by_week: BTreeMap<String, Vec<MergedUnit>> = BTreeMap::new();
    for (unit, merge) in &merged {
        let merged_at = merge.at;
        let (Some(from), Some(week)) = (first.get(unit), week_of(merged_at)) else {
            continue;
        };
        let (tokens, retro_tokens) = graded
            .get(unit)
            .map_or((None, 0), |g| (g.tokens, g.retro_tokens));
        by_week.entry(week).or_default().push(MergedUnit {
            hours: hours(merged_at.saturating_sub(*from)),
            tokens,
            retro_tokens,
        });
    }
    let rows = keys
        .iter()
        .filter_map(|period| {
            let units = by_week.remove(period)?;
            let mut hours: Vec<f64> = units.iter().map(|u| u.hours).collect();
            let mut tokens: Vec<f64> = units.iter().filter_map(|u| u.tokens).map(float).collect();
            hours.sort_by(f64::total_cmp);
            tokens.sort_by(f64::total_cmp);
            let all: u64 = units
                .iter()
                .filter_map(|u| u.tokens)
                .fold(0, u64::saturating_add);
            let retro: u64 = units
                .iter()
                .filter(|u| u.tokens.is_some())
                .map(|u| u.retro_tokens)
                .fold(0, u64::saturating_add);
            let retro_share = (all > 0).then(|| 100.0 * float(retro) / float(all));
            Some(CycleRow {
                period: period.clone(),
                units: units.len(),
                median_hours: quantile(&hours, 0.5)?,
                p90_hours: quantile(&hours, 0.9)?,
                median_tokens: quantile(&tokens, 0.5),
                p90_tokens: quantile(&tokens, 0.9),
                no_tokens: units.len().saturating_sub(tokens.len()),
                retro_share,
                above_level: retro_share.is_some_and(|s| s > level),
            })
        })
        .collect();
    let mut unmerged_by_week: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    for (unit, (at, stuck)) in &last {
        if !stuck || merged.contains_key(unit) {
            continue;
        }
        let (Some(week), Some(tokens)) = (week_of(*at), kept(unit)) else {
            continue;
        };
        let t = unmerged_by_week.entry(week).or_default();
        t.0 = t.0.saturating_add(1);
        t.1 = t.1.saturating_add(tokens);
    }
    let unmerged = keys
        .into_iter()
        .filter_map(|period| {
            let (units, tokens) = unmerged_by_week.remove(&period)?;
            Some(UnmergedRow {
                period,
                units,
                tokens,
            })
        })
        .collect();
    (rows, unmerged)
}

impl Report {
    pub fn with_stages(mut self, rows: Vec<stages::Row>) -> Report {
        self.stages = rows;
        self
    }

    pub fn with_waits(mut self, events: &[runlog::Entry], now: i64, weeks: u32) -> Report {
        self.waits = waits(events, now, weeks);
        self
    }

    pub fn with_cycles(
        mut self,
        events: &[runlog::Entry],
        entries: &[Entry],
        kept: &dyn Fn(&str) -> Option<u64>,
        now: i64,
        weeks: u32,
        retro_level: f64,
    ) -> Report {
        self.retro_level = retro_level;
        (self.cycles, self.unmerged) = cycles(events, entries, kept, now, weeks, retro_level);
        self
    }

    pub fn with_reviews(
        mut self,
        events: &[runlog::Entry],
        defects: &[Defect],
        now: i64,
        weeks: u32,
    ) -> Report {
        self.reviews = review_rounds::rows(events, defects, now, weeks);
        self.left_out = review_rounds::left_out(events, defects, now, weeks);
        self
    }

    pub fn with_findings(mut self, rows: Vec<finding_outcomes::Row>) -> Report {
        self.findings = rows;
        self
    }

    /// The run log may still fill the other tables.
    pub fn has_no_grades(&self) -> bool {
        self.weeks.is_empty()
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        if !self.has_no_grades() {
            out.push_str(&table("week", &self.week_keys, &self.rubrics, &self.weeks));
            out.push('\n');
            out.push_str(&table(
                "version",
                &self.version_keys,
                &self.rubrics,
                &self.versions,
            ));
        }
        if !self.models.is_empty() {
            out.push('\n');
            out.push_str(&table(
                "model",
                &labels(&self.model_keys),
                &self.rubrics,
                &self.models,
            ));
            if self.unmodelled > 0 {
                out.push_str(&format!(
                    "{} units left out: their build session names no model\n",
                    self.unmodelled
                ));
            }
        }
        if !self.stages.is_empty() {
            out.push_str("\nStages\n");
            out.push_str(&stages::table(&self.stages));
        }
        if !self.reviews.is_empty() {
            out.push_str("\nReview rounds\n");
            out.push_str(&review_rounds::table(&self.reviews));
        }
        out.push_str(&self.left_out.note());
        if !self.findings.is_empty() {
            out.push_str("\nReview findings\n");
            out.push_str(&finding_outcomes::table(&self.findings));
        }
        if !self.waits.is_empty() {
            out.push_str("\nHuman wait\n");
            out.push_str(&grid(
                std::iter::once(
                    ["week", "approval of", "units", "median hours", "p90 hours"]
                        .map(String::from)
                        .to_vec(),
                )
                .chain(self.waits.iter().map(|w| {
                    vec![
                        w.period.clone(),
                        w.waited.to_string(),
                        w.units.to_string(),
                        format!("{:.1}", w.median_hours),
                        format!("{:.1}", w.p90_hours),
                    ]
                }))
                .collect(),
            ));
        }
        if !self.cycles.is_empty() {
            let count = |v: Option<f64>| v.map_or("-".to_string(), |v| format!("{v:.0}"));
            out.push_str("\nCycle time and tokens\n");
            out.push_str(&grid(
                std::iter::once(
                    [
                        "week",
                        "units",
                        "median hours",
                        "p90 hours",
                        "median tokens",
                        "p90 tokens",
                        "retro share",
                    ]
                    .map(String::from)
                    .to_vec(),
                )
                .chain(self.cycles.iter().map(|c| {
                    vec![
                        c.period.clone(),
                        c.units.to_string(),
                        format!("{:.1}", c.median_hours),
                        format!("{:.1}", c.p90_hours),
                        count(c.median_tokens),
                        count(c.p90_tokens),
                        c.retro_share.map_or("-".to_string(), |s| {
                            format!("{s:.0}%{}", if c.above_level { " *" } else { "" })
                        }),
                    ]
                }))
                .collect(),
            ));
            out.push_str(&format!(
                "* the retrospective's share of tokens is above the level of {}%\n",
                self.retro_level
            ));
            let no_tokens: usize = self.cycles.iter().map(|c| c.no_tokens).sum();
            if no_tokens > 0 {
                out.push_str(&format!(
                    "{no_tokens} units left out of the token figures: no token data\n"
                ));
            }
        }
        for u in &self.unmerged {
            out.push_str(&format!(
                "{}  never merged: {} units, {} tokens (kept transcripts only)\n",
                u.period, u.units, u.tokens
            ));
        }
        out
    }

    pub fn json_lines(&self) -> Vec<String> {
        let line = |kind: &str, c: &Cell| {
            json!({
                "kind": kind,
                "period": c.period,
                "rubric": c.rubric,
                "grades": c.grades,
                "passed": c.passed,
                "pass_rate": ratio(c.passed, c.grades),
            })
        };
        let weeks = self.weeks.iter().map(|c| line("week", c));
        let versions = self.versions.iter().map(|c| line("version", c));
        let models = self.model_keys.iter().flat_map(|built| {
            let cells = self.models.iter().filter(|c| c.period == built.label());
            cells.map(|c| {
                json!(ModelLine {
                    line: line("model", c),
                    period: &built.model,
                    effort: built.effort.as_deref(),
                })
            })
        });
        let left_out = (!self.models.is_empty())
            .then(|| json!({"kind": "model_left_out", "units": self.unmodelled}).to_string());
        let waits = self.waits.iter().map(|w| {
            // `human_wait` has always been the wait for a merge alone, one line for each week.
            let (kind, approval_of) = match w.waited {
                MERGE => ("human_wait", None),
                waited => ("approval_wait", Some(waited)),
            };
            json!(WaitLine {
                kind,
                approval_of,
                period: &w.period,
                units: w.units,
                median_hours: w.median_hours,
                p90_hours: w.p90_hours,
            })
            .to_string()
        });
        let cycles = self.cycles.iter().map(|c| {
            json!({
                "kind": "cycle",
                "period": c.period,
                "units": c.units,
                "median_hours": c.median_hours,
                "p90_hours": c.p90_hours,
                "median_tokens": c.median_tokens,
                "p90_tokens": c.p90_tokens,
                "no_tokens_units": c.no_tokens,
                "retro_share": c.retro_share,
                "retro_level": self.retro_level,
                "above_level": c.above_level,
            })
            .to_string()
        });
        let unmerged = self.unmerged.iter().map(|u| {
            json!({
                "kind": "unmerged_tokens",
                "period": u.period,
                "units": u.units,
                "tokens": u.tokens,
            })
            .to_string()
        });
        weeks
            .chain(versions)
            .chain(models)
            .map(|line| line.to_string())
            .chain(left_out)
            .chain(
                self.stages
                    .iter()
                    .flat_map(|r| r.to_json())
                    .map(|line| line.to_string()),
            )
            .chain(self.reviews.iter().map(|r| r.to_json().to_string()))
            .chain((!self.left_out.is_empty()).then(|| self.left_out.to_json().to_string()))
            .chain(self.findings.iter().map(|r| r.to_json().to_string()))
            .chain(waits)
            .chain(cycles)
            .chain(unmerged)
            .collect()
    }
}

fn table(title: &str, keys: &[String], rubrics: &[String], cells: &[Cell]) -> String {
    let mut rows = vec![std::iter::once(title.to_string())
        .chain(rubrics.iter().cloned())
        .collect::<Vec<_>>()];
    for key in keys {
        let mut row = vec![key.clone()];
        for rubric in rubrics {
            row.push(
                cells
                    .iter()
                    .find(|c| &c.period == key && &c.rubric == rubric)
                    .map_or("-".to_string(), |c| {
                        format!("{:.0}% ({})", percent(c.passed, c.grades), c.grades)
                    }),
            );
        }
        rows.push(row);
    }
    grid(rows)
}

pub fn grid(rows: Vec<Vec<String>>) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let width = |cell: &String| cell.chars().count();
    let widths: Vec<usize> = (0..columns)
        .map(|i| rows.iter().filter_map(|r| r.get(i)).map(width).max())
        .map(Option::unwrap_or_default)
        .collect();
    let mut out = String::new();
    for row in rows {
        let line: Vec<String> = row
            .iter()
            .zip(&widths)
            .map(|(cell, w)| format!("{cell:<w$}"))
            .collect();
        out.push_str(line.join("  ").trim_end());
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loose::{self, lines};

    // Friday 2026-11-06, in ISO week 45.
    const NOW: i64 = 1_794_000_000;

    fn entry(rubric: &str, pass: bool, days_ago: i64, version: &str) -> Entry {
        Entry {
            unit: "1".into(),
            rubric: rubric.into(),
            pass,
            at: NOW.strict_sub(days_ago.strict_mul(86_400)),
            version: version.into(),
            sessions: Vec::new(),
        }
    }

    fn used(state: &str, model: Option<&str>, tokens: Option<Tokens>) -> SessionUse {
        SessionUse {
            state: state.into(),
            usage: Usage {
                model: model.map(String::from),
                tokens,
            },
            effort: None,
        }
    }

    fn at_effort(effort: &str, session: SessionUse) -> SessionUse {
        SessionUse {
            effort: Some(effort.into()),
            ..session
        }
    }

    #[test]
    fn a_tokens_object_missing_a_total_reads_as_no_tokens() {
        let v: Value =
            serde_json::from_str(r#"{"state":"build","model":"opus","tokens":{"input":1}}"#)
                .unwrap();
        assert_eq!(
            SessionUse::of(&loose::object_read(v).unwrap()),
            Some(used("build", Some("opus"), None))
        );
    }

    fn built_by(unit: &str, pass: bool, sessions: Vec<SessionUse>) -> Entry {
        Entry {
            unit: unit.into(),
            sessions,
            ..entry("a", pass, 0, "1.0.0")
        }
    }

    fn waits(events: &[Value], now: i64, weeks: u32) -> Vec<WaitRow> {
        super::waits(&lines(events), now, weeks)
    }

    fn log(unit: &str, at: i64, extra: Value) -> Value {
        let mut e = json!({"unit": unit, "at": at});
        for (k, v) in extra.as_object().unwrap() {
            e[k] = v.clone();
        }
        e
    }

    fn not_merged(unit: &str, at: i64) -> Value {
        log(
            unit,
            at,
            json!({"state": "ship", "not_merged": "a person merges it"}),
        )
    }

    fn took_over(unit: &str, at: i64, merged_at: i64) -> Value {
        log(unit, at, json!({"took_over": 9, "merged_at": merged_at}))
    }

    const H: i64 = 3600;

    #[test]
    fn a_unit_waits_from_its_not_merged_line_to_its_merged_at() {
        let events = [
            not_merged("1", NOW - 10 * H),
            took_over("1", NOW, NOW - 4 * H),
        ];
        assert_eq!(
            waits(&events, NOW, 2),
            [WaitRow {
                period: "2026-W45".into(),
                waited: "merge",
                units: 1,
                median_hours: 6.0,
                p90_hours: 6.0
            }]
        );
    }

    #[test]
    fn the_first_not_merged_line_starts_the_wait() {
        let events = [
            not_merged("1", NOW - 20 * H),
            not_merged("1", NOW - 10 * H),
            took_over("1", NOW, NOW - 5 * H),
        ];
        assert_eq!(waits(&events, NOW, 1)[0].median_hours, 15.0);
    }

    #[test]
    fn a_unit_with_no_merged_at_is_not_counted() {
        let events = [
            not_merged("1", NOW - 10 * H),
            log("1", NOW, json!({"took_over": 9})),
            not_merged("2", NOW - 10 * H),
        ];
        assert_eq!(waits(&events, NOW, 1), []);
    }

    #[test]
    fn the_median_and_90th_percentile_run_over_the_units_of_a_week() {
        let events: Vec<Value> = [1, 2, 3, 4, 10]
            .iter()
            .enumerate()
            .flat_map(|(i, h)| {
                let unit = i.to_string();
                [
                    not_merged(&unit, NOW - 100 * H),
                    took_over(&unit, NOW, NOW - 100 * H + h * H),
                ]
            })
            .collect();
        let w = &waits(&events, NOW, 1)[0];
        assert_eq!((w.units, w.median_hours), (5, 3.0));
        assert!((w.p90_hours - 7.6).abs() < 1e-9, "{}", w.p90_hours);
    }

    #[test]
    fn no_values_have_no_quantile() {
        assert_eq!(quantile(&[], 0.5), None);
        assert_eq!(quantile(&[2.0], 0.9), Some(2.0));
    }

    #[test]
    fn a_grid_may_be_empty_or_have_rows_of_different_lengths() {
        let rows = [vec!["a"], vec!["bcd", "e", "f"], vec!["g", "hi"]];
        let rows = rows.map(|row| row.into_iter().map(String::from).collect());
        assert_eq!(grid(rows.to_vec()), "a\nbcd  e   f\ng    hi\n");
        assert_eq!(grid(Vec::new()), "");
    }

    #[test]
    fn a_unit_is_counted_in_the_week_it_merged() {
        let events = [
            not_merged("1", NOW - 20 * 86_400),
            took_over("1", NOW, NOW - 7 * 86_400),
        ];
        let rows = waits(&events, NOW, 3);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].period, "2026-W44");
        assert_eq!(rows[0].median_hours, 13.0 * 24.0);
    }

    #[test]
    fn the_human_wait_table_is_printed_and_carried_in_json() {
        let entries = [entry("a", true, 0, "1.0.0")];
        let events = [
            not_merged("1", NOW - 10 * H),
            took_over("1", NOW, NOW - 4 * H),
        ];
        let r = report(&entries, NOW, 1).with_waits(&lines(&events), NOW, 1);
        assert!(
            r.render()
                .ends_with("\nHuman wait\nweek      approval of  units  median hours  p90 hours\n2026-W45  merge        1      6.0           6.0\n"),
            "{}",
            r.render()
        );
        assert_eq!(
            r.json_lines().last().unwrap(),
            r#"{"kind":"human_wait","median_hours":6.0,"p90_hours":6.0,"period":"2026-W45","units":1}"#
        );
    }

    #[test]
    fn the_wait_for_a_spec_and_a_plan_is_shown_beside_the_one_for_a_merge() {
        let approved = |hours_ago: i64, hours: i64| json!({"written": NOW - (hours_ago + hours) * H, "approved": NOW - hours_ago * H});
        let events = [
            log(
                "1",
                NOW,
                json!({"records": {"spec": approved(6, 2), "plan": approved(5, 0)}}),
            ),
            log(
                "2",
                NOW,
                json!({"records": {"spec": approved(6, 4), "plan": null}}),
            ),
            not_merged("1", NOW - 10 * H),
            took_over("1", NOW, NOW - 4 * H),
        ];
        let r = report(&[], NOW, 1).with_waits(&lines(&events), NOW, 1);
        assert_eq!(
            r.render(),
            "\nHuman wait\n\
             week      approval of  units  median hours  p90 hours\n\
             2026-W45  spec         2      3.0           3.8\n\
             2026-W45  plan         1      0.0           0.0\n\
             2026-W45  merge        1      6.0           6.0\n"
        );
        assert_eq!(
            r.json_lines()[1],
            r#"{"approval_of":"plan","kind":"approval_wait","median_hours":0.0,"p90_hours":0.0,"period":"2026-W45","units":1}"#
        );
    }

    fn moved(unit: &str, at: i64, to: &str) -> Value {
        log(unit, at, json!({"from": "build", "to": to}))
    }

    fn with_tokens(unit: &str, input: u64, output: u64) -> Entry {
        built_by(
            unit,
            true,
            vec![SessionUse {
                state: "build".into(),
                usage: Usage {
                    model: None,
                    tokens: Some(Tokens {
                        input,
                        output,
                        cache_read: 9_999,
                        cache_write: 9_999,
                    }),
                },
                effort: None,
            }],
        )
    }

    fn no_kept(_: &str) -> Option<u64> {
        None
    }

    fn cycle_report(
        events: &[Value],
        entries: &[Entry],
        kept: &dyn Fn(&str) -> Option<u64>,
    ) -> Report {
        report(&[entry("a", true, 0, "1.0.0")], NOW, 1).with_cycles(
            &lines(events),
            entries,
            kept,
            NOW,
            1,
            25.0,
        )
    }

    #[test]
    fn cycle_time_and_tokens_run_from_the_first_move_to_merged_at_over_the_units_of_a_week() {
        let mut events = Vec::new();
        let mut entries = Vec::new();
        for (unit, hours, tokens) in [
            ("1", 2, 100),
            ("2", 4, 200),
            ("3", 6, 300),
            ("4", 8, 400),
            ("5", 10, 500),
        ] {
            events.push(moved(unit, NOW - 20 * H, "build"));
            events.push(moved(unit, NOW - 19 * H, "review"));
            events.push(took_over(unit, NOW, NOW - 20 * H + hours * H));
            entries.push(with_tokens(unit, tokens - 10, 10));
        }
        let r = cycle_report(&events, &entries, &no_kept);
        assert_eq!(
            r.cycles,
            vec![CycleRow {
                period: "2026-W45".into(),
                units: 5,
                median_hours: 6.0,
                p90_hours: 9.2,
                median_tokens: Some(300.0),
                p90_tokens: Some(460.0),
                no_tokens: 0,
                retro_share: Some(0.0),
                above_level: false,
            }]
        );
        assert!(
            r.render().ends_with("\nCycle time and tokens\nweek      units  median hours  p90 hours  median tokens  p90 tokens  retro share\n2026-W45  5      6.0           9.2        300            460         0%\n* the retrospective's share of tokens is above the level of 25%\n"),
            "{}",
            r.render()
        );
        assert_eq!(
            r.json_lines().last().unwrap(),
            r#"{"above_level":false,"kind":"cycle","median_hours":6.0,"median_tokens":300.0,"no_tokens_units":0,"p90_hours":9.2,"p90_tokens":460.0,"period":"2026-W45","retro_level":25.0,"retro_share":0.0,"units":5}"#
        );
    }

    fn tok(input: u64, output: u64) -> Option<Tokens> {
        Some(Tokens {
            input,
            output,
            cache_read: 9_999,
            cache_write: 9_999,
        })
    }

    fn graded_unit(unit: &str, build: u64, retro: u64) -> (Vec<Value>, Entry) {
        (
            vec![
                moved(unit, NOW - 5 * H, "build"),
                took_over(unit, NOW, NOW - H),
            ],
            built_by(
                unit,
                true,
                vec![
                    used("build", None, tok(build, 0)),
                    used("retrospective", None, tok(retro, 0)),
                ],
            ),
        )
    }

    #[test]
    fn the_retrospective_share_is_one_share_for_the_week_over_its_units() {
        // 10 of 100, 40 of 200 and 50 of 100: 100 of 400 is 25%, not the mean of 10, 20 and 50.
        let (mut events, mut entries) = (Vec::new(), Vec::new());
        for (unit, build, retro) in [("1", 90, 10), ("2", 160, 40), ("3", 50, 50)] {
            let (e, g) = graded_unit(unit, build, retro);
            events.extend(e);
            entries.push(g);
        }
        let r = cycle_report(&events, &entries, &no_kept);
        assert_eq!(r.cycles[0].retro_share, Some(25.0));
        assert!(!r.cycles[0].above_level, "25% is not above 25%");
    }

    #[test]
    fn a_week_above_the_level_is_marked_and_one_below_is_not() {
        let w = 7 * 24 * H;
        let (mut events, mut entries) = (Vec::new(), Vec::new());
        for (unit, ago, build, retro) in [("1", 0, 70, 30), ("2", w, 80, 20)] {
            events.push(moved(unit, NOW - ago - 5 * H, "build"));
            events.push(took_over(unit, NOW - ago, NOW - ago - H));
            entries.push(built_by(
                unit,
                true,
                vec![
                    used("build", None, tok(build, 0)),
                    used("retrospective", None, tok(retro, 0)),
                ],
            ));
        }
        let r = report(&[entry("a", true, 0, "1.0.0")], NOW, 2).with_cycles(
            &lines(&events),
            &entries,
            &no_kept,
            NOW,
            2,
            25.0,
        );
        assert_eq!(r.cycles[0].retro_share, Some(20.0));
        assert!(!r.cycles[0].above_level);
        assert_eq!(r.cycles[1].retro_share, Some(30.0));
        assert!(r.cycles[1].above_level);
        let out = r.render();
        assert!(out.contains("100            100         20%\n"), "{out}");
        assert!(out.contains("100            100         30% *\n"), "{out}");
        assert!(
            out.contains("* the retrospective's share of tokens is above the level of 25%\n"),
            "{out}"
        );
        let json = r.json_lines();
        assert!(
            json[json.len() - 1].contains(r#""above_level":true"#)
                && json[json.len() - 1].contains(r#""retro_level":25.0"#)
                && json[json.len() - 1].contains(r#""retro_share":30.0"#),
            "{json:?}"
        );
    }

    #[test]
    fn a_unit_with_no_token_data_is_left_out_of_the_retrospective_share() {
        let (mut events, mut entries) = (Vec::new(), Vec::new());
        let (e, g) = graded_unit("1", 90, 10);
        events.extend(e);
        entries.push(g);
        events.extend([
            moved("2", NOW - 5 * H, "build"),
            took_over("2", NOW, NOW - H),
        ]);
        entries.push(built_by(
            "2",
            true,
            vec![used("build", None, None), used("retrospective", None, None)],
        ));
        let r = cycle_report(&events, &entries, &no_kept);
        assert_eq!(r.cycles[0].retro_share, Some(10.0));
    }

    #[test]
    fn a_unit_whose_retrospective_has_no_tokens_counts_none_of_them_as_retrospective() {
        let (events, g) = graded_unit("1", 100, 0);
        let g = Entry {
            sessions: vec![
                used("build", None, tok(100, 0)),
                used("retrospective", None, None),
            ],
            ..g
        };
        let r = cycle_report(&events, &[g], &no_kept);
        assert_eq!(r.cycles[0].retro_share, Some(0.0));
    }

    #[test]
    fn a_unit_with_no_merged_at_is_not_in_the_cycle_table() {
        let events = [
            moved("1", NOW - 5 * H, "build"),
            moved("1", NOW - H, "ship"),
        ];
        let r = cycle_report(&events, &[with_tokens("1", 1, 1)], &no_kept);
        assert_eq!(r.cycles, vec![]);
        assert!(!r.render().contains("Cycle time"));
    }

    #[test]
    fn a_unit_with_no_token_data_is_left_out_of_the_token_figures_only_and_counted() {
        let events = [
            moved("1", NOW - 5 * H, "build"),
            took_over("1", NOW, NOW - H),
            moved("2", NOW - 9 * H, "build"),
            took_over("2", NOW, NOW - H),
            moved("3", NOW - 9 * H, "build"),
            took_over("3", NOW, NOW - H),
        ];
        let silent = built_by("2", true, vec![used("build", None, None)]);
        let entries = [with_tokens("1", 70, 30), silent];
        let r = cycle_report(&events, &entries, &no_kept);
        assert_eq!(r.cycles[0].units, 3);
        assert_eq!(r.cycles[0].median_hours, 8.0);
        assert_eq!(r.cycles[0].median_tokens, Some(100.0));
        assert_eq!(r.cycles[0].no_tokens, 2);
        assert!(
            r.render()
                .contains("2 units left out of the token figures: no token data\n"),
            "{}",
            r.render()
        );
    }

    #[test]
    fn units_that_never_merged_are_a_separate_line_of_kept_tokens() {
        let events = [
            moved("1", NOW - 5 * H, "build"),
            moved("1", NOW - H, "stuck"),
            moved("2", NOW - 5 * H, "build"),
            moved("2", NOW - 2 * H, "stuck"),
            moved("3", NOW - 5 * H, "build"),
            moved("3", NOW - 2 * H, "stuck"),
            took_over("3", NOW - H, NOW - H),
            moved("4", NOW - 5 * H, "build"),
            moved("5", NOW - 5 * H, "build"),
            moved("5", NOW - H, "stuck"),
        ];
        let kept = |unit: &str| match unit {
            "1" => Some(40),
            "2" => Some(2),
            "3" => Some(1_000),
            "4" => Some(1_000),
            _ => None,
        };
        let r = cycle_report(&events, &[], &kept);
        assert_eq!(
            r.unmerged,
            vec![UnmergedRow {
                period: "2026-W45".into(),
                units: 2,
                tokens: 42
            }]
        );
        assert_eq!(r.cycles.iter().map(|c| c.units).sum::<usize>(), 1);
        assert!(
            r.render()
                .ends_with("2026-W45  never merged: 2 units, 42 tokens (kept transcripts only)\n"),
            "{}",
            r.render()
        );
        assert_eq!(
            r.json_lines().last().unwrap(),
            r#"{"kind":"unmerged_tokens","period":"2026-W45","tokens":42,"units":2}"#
        );
    }

    #[test]
    fn a_session_whose_transcript_cannot_be_read_has_no_usage_and_the_others_keep_theirs() {
        let tmp = tempfile::tempdir().unwrap();
        let kept = tmp.path().join("build-1.jsonl");
        std::fs::write(&kept, "1 2 3 4").unwrap();
        let empty = tmp.path().join("verify-1.jsonl");
        std::fs::write(&empty, "").unwrap();
        let sessions = [
            crate::transcripts::Session {
                state: crate::state::State::Build,
                n: 1,
                path: kept,
                model: None,
                effort: None,
            },
            crate::transcripts::Session {
                state: crate::state::State::Review,
                n: 1,
                path: tmp.path().join("review-1.jsonl"),
                model: Some("unread".into()),
                effort: None,
            },
            crate::transcripts::Session {
                state: crate::state::State::Review,
                n: 1,
                path: empty,
                model: Some("named".into()),
                effort: None,
            },
        ];
        let got = sessions_use(&sessions, &Fake);
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].state, "build");
        assert_eq!(
            got[0].usage.tokens,
            Some(Tokens {
                input: 1,
                output: 2,
                cache_read: 3,
                cache_write: 4
            })
        );
        assert_eq!(got[1].state, "review");
        assert_eq!(got[1].usage, Usage::default());
        assert_eq!(
            got[2].usage,
            Usage {
                model: Some("named".into()),
                tokens: None
            }
        );
    }

    /// Reads a transcript that is "<input> <output> <cache_read> <cache_write>", or "none".
    struct Fake;

    impl Harness for Fake {
        fn effort_check(&self, _: &str, _: Option<&str>) -> anyhow::Result<()> {
            unreachable!()
        }
        fn containment_get(&self) -> String {
            unreachable!()
        }
        fn session_probe(&self, _: &std::path::Path) -> anyhow::Result<crate::harness::Start> {
            unreachable!()
        }
        fn version_get(&self) -> anyhow::Result<String> {
            unreachable!()
        }
        fn skills_dir(&self) -> &'static str {
            unreachable!()
        }
        fn user_skills_dir(&self) -> anyhow::Result<std::path::PathBuf> {
            unreachable!()
        }
        fn skill_prompt(&self, _: &str, _: &str) -> String {
            unreachable!()
        }
        fn skill_refusal(&self, _: &str) -> Option<String> {
            unreachable!()
        }
        fn skill_started(&self, _: &str, _: &str) -> Option<bool> {
            unreachable!()
        }
        fn instructions_read(&self, _: &std::path::Path, _: &std::path::Path) -> bool {
            unreachable!()
        }
        fn instructions_link(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
        ) -> anyhow::Result<crate::harness::Link> {
            unreachable!()
        }
        fn session_start_hook_install(&self, _: &std::path::Path, _: &str) -> anyhow::Result<bool> {
            unreachable!()
        }
        fn session_start_hook_replace(
            &self,
            _: &std::path::Path,
            _: &str,
            _: &str,
        ) -> anyhow::Result<bool> {
            unreachable!()
        }
        fn repository_files(&self) -> Vec<&'static str> {
            unreachable!()
        }
        fn hooks_set(
            &self,
            _: &std::path::Path,
            _: &[crate::harness::Hook],
            _: &str,
        ) -> anyhow::Result<bool> {
            unreachable!()
        }
        fn hooks_current(
            &self,
            _: &std::path::Path,
            _: &[crate::harness::Hook],
            _: &str,
        ) -> anyhow::Result<bool> {
            unreachable!()
        }
        fn hook_shell_command_read(
            &self,
            _: &str,
        ) -> anyhow::Result<Option<crate::harness::ShellCommand>> {
            unreachable!()
        }
        fn hook_post_read(&self, _: &str) -> Option<crate::forge::Posted> {
            unreachable!()
        }
        fn hook_merge_read(&self, _: &str) -> Option<crate::harness::ToolMerge> {
            unreachable!()
        }
        fn hook_session_read(&self, _: &str) -> Option<crate::harness::SavedSession> {
            unreachable!()
        }
        fn transcript_skill_loaded(&self, _: &str, _: &str) -> Option<bool> {
            unreachable!()
        }
        fn hook_decision_write(&self, _: &crate::harness::Decision) -> String {
            unreachable!()
        }
        fn hook_prompt_read(&self, _: &str) -> anyhow::Result<Option<crate::harness::Prompt>> {
            unreachable!()
        }
        fn hook_finish_read(&self, _: &str) -> anyhow::Result<Option<crate::harness::Finish>> {
            unreachable!()
        }
        fn hook_ending_write(&self, _: &crate::harness::Ending) -> String {
            unreachable!()
        }
        fn hook_tool_texts_read(&self, _: &str) -> Vec<String> {
            unreachable!()
        }
        fn hook_prompt_note_write(&self, _: &str) -> String {
            unreachable!()
        }
        fn transcript_interrupted(&self, _: &str) -> bool {
            unreachable!()
        }
        fn task_run(&self, _: &crate::harness::Task) -> anyhow::Result<crate::harness::Reply> {
            unreachable!()
        }
        fn transcript_find(
            &self,
            _: &str,
            _: std::time::SystemTime,
        ) -> anyhow::Result<crate::harness::Found> {
            unreachable!()
        }
        fn transcript_render(&self, _: &str) -> String {
            unreachable!()
        }
        fn transcript_said_list(&self, _: &str) -> Vec<String> {
            Vec::new()
        }
        fn transcript_messages(&self, _: &str) -> Vec<crate::harness::Message> {
            unreachable!()
        }
        fn transcript_usage(&self, t: &str) -> Usage {
            let n: Vec<u64> = t.split(' ').filter_map(|x| x.parse().ok()).collect();
            Usage {
                model: None,
                tokens: (n.len() == 4).then(|| Tokens {
                    input: n[0],
                    output: n[1],
                    cache_read: n[2],
                    cache_write: n[3],
                }),
            }
        }
        fn session_interact(&self, _: &std::path::Path, _: &str) -> anyhow::Result<bool> {
            unreachable!()
        }
    }

    #[test]
    fn kept_tokens_sum_input_and_output_over_the_kept_sessions() {
        let two = ["10 5 900 900".to_string(), "20 7 800 800".to_string()];
        assert_eq!(kept_tokens(&Fake, &two), Some(42));
        let one_silent = ["10 5 0 0".to_string(), "none".to_string()];
        assert_eq!(kept_tokens(&Fake, &one_silent), Some(15));
        assert_eq!(kept_tokens(&Fake, &["none".to_string()]), None);
        assert_eq!(kept_tokens(&Fake, &[]), None);
    }

    #[test]
    fn cycle_rows_and_never_merged_lines_are_one_for_each_week_in_the_window() {
        let w = 7 * 24 * H;
        let mut events = Vec::new();
        for (unit, ago) in [("1", 0), ("2", 3 * w), ("3", 8 * w)] {
            events.push(moved(unit, NOW - ago - 5 * H, "build"));
            events.push(took_over(unit, NOW - ago, NOW - ago - H));
        }
        for (unit, ago) in [("4", 0), ("5", 2 * w)] {
            events.push(moved(unit, NOW - ago - 5 * H, "build"));
            events.push(moved(unit, NOW - ago - H, "stuck"));
        }
        let kept = |_: &str| Some(7);
        let r = report(&[entry("a", true, 0, "1.0.0")], NOW, 4).with_cycles(
            &lines(&events),
            &[],
            &kept,
            NOW,
            4,
            25.0,
        );
        let periods = |v: Vec<&str>| v.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        assert_eq!(
            r.cycles
                .iter()
                .map(|c| c.period.clone())
                .collect::<Vec<_>>(),
            periods(vec!["2026-W42", "2026-W45"])
        );
        assert_eq!(
            r.unmerged
                .iter()
                .map(|c| c.period.clone())
                .collect::<Vec<_>>(),
            periods(vec!["2026-W43", "2026-W45"])
        );
    }

    #[test]
    fn with_no_unit_counted_the_human_wait_table_is_left_out() {
        let entries = [entry("a", true, 0, "1.0.0")];
        let r = report(&entries, NOW, 1).with_waits(&[], NOW, 1);
        assert!(!r.render().contains("Human wait"));
        assert!(r.json_lines().iter().all(|l| !l.contains("human_wait")));
    }

    #[test]
    fn the_weeks_end_with_the_week_of_now() {
        assert_eq!(week_of(NOW).unwrap(), "2026-W45");
        assert_eq!(weeks_back(NOW, 3), ["2026-W43", "2026-W44", "2026-W45"]);
    }

    #[test]
    fn the_weeks_stop_at_the_first_date_there_is() {
        let first = DateTime::<chrono::Utc>::MIN_UTC.timestamp();
        assert_eq!(weeks_back(first, 3).len(), 1);
    }

    #[test]
    fn a_wrong_token_count_ends_no_report() {
        let tokens = Tokens {
            input: u64::MAX,
            output: 1,
            ..Tokens::default()
        };
        let mut graded = entry("spec-followed", true, 0, "1");
        graded.sessions = vec![used("build", None, Some(tokens)); 2];
        assert_eq!(unit_tokens(&[graded], "1"), Some(u64::MAX));
    }

    #[test]
    fn the_weeks_cross_the_new_year() {
        // Friday 2027-01-01 is in week 53 of 2026.
        assert_eq!(
            weeks_back(1_798_800_000, 3),
            ["2026-W51", "2026-W52", "2026-W53"]
        );
    }

    #[test]
    fn versions_sort_by_number() {
        let entries = [entry("a", true, 0, "0.10.0"), entry("a", true, 0, "0.9.0")];
        assert_eq!(report(&entries, NOW, 1).version_keys, ["0.9.0", "0.10.0"]);
    }

    #[test]
    fn a_line_the_retrospective_writes_is_read_back() {
        let grade = Grade {
            rubric: "tests".into(),
            score: 4.0,
            reason: "ok".into(),
        };
        let tokens = Tokens {
            input: 1,
            output: 2,
            cache_read: 3,
            cache_write: 4,
        };
        let sessions = vec![
            at_effort("high", used("build", Some("claude-opus-5-5"), Some(tokens))),
            used("retrospective", None, None),
        ];
        let mut written = line("u1", &grade, true, "abc", &sessions);
        assert_eq!(
            written["sessions"],
            json!([
                {"state": "build", "model": "claude-opus-5-5", "effort": "high",
                 "tokens": {"input": 1, "output": 2, "cache_read": 3, "cache_write": 4}},
                {"state": "retrospective", "model": null, "effort": null, "tokens": null},
            ])
        );
        written["at"] = 100.into();
        assert_eq!(
            parse(&lines(&[written])),
            [Entry {
                unit: "u1".into(),
                rubric: "tests".into(),
                pass: true,
                at: 100,
                version: env!("CARGO_PKG_VERSION").into(),
                sessions,
            }]
        );
    }

    #[test]
    fn a_line_written_before_sessions_were_recorded_reads_with_none() {
        let old = json!({"unit": "u", "rubric": "a", "pass": true, "at": 5, "version": "1"});
        assert_eq!(parse(&lines(&[old]))[0].sessions, []);
    }

    #[test]
    fn the_retrospective_gets_an_entry_with_no_data_when_its_transcript_is_not_kept() {
        let build = used("build", Some("m"), None);
        assert_eq!(
            with_retrospective(vec![build.clone()]),
            [build.clone(), used("retrospective", None, None)]
        );
        let own = used("retrospective", Some("m"), None);
        assert_eq!(
            with_retrospective(vec![build.clone(), own.clone()]),
            [build, own]
        );
    }

    #[test]
    fn grades_split_by_the_last_build_session_model_and_count_the_units_left_out() {
        let entries = [
            built_by("1", true, vec![used("build", Some("opus"), None)]),
            built_by("1", false, vec![used("build", Some("opus"), None)]),
            built_by(
                "2",
                true,
                vec![
                    used("build", Some("opus"), None),
                    used("build", Some("sonnet"), None),
                    used("review", Some("haiku"), None),
                ],
            ),
            built_by("3", true, vec![used("build", None, None)]),
            built_by("4", true, vec![used("review", Some("opus"), None)]),
            built_by("5", true, Vec::new()),
        ];
        let r = report(&entries, NOW, 1);
        let got: Vec<(&str, usize, usize)> = r
            .models
            .iter()
            .map(|c| (c.period.as_str(), c.grades, c.passed))
            .collect();
        assert_eq!(got, [("opus", 2, 1), ("sonnet", 1, 1)]);
        assert_eq!(r.unmodelled, 3);
        assert!(r
            .render()
            .ends_with("model   a\nopus    50% (2)\nsonnet  100% (1)\n3 units left out: their build session names no model\n"));
    }

    #[test]
    fn grades_of_one_model_split_by_the_effort_of_its_build_and_older_ones_stand_alone() {
        let opus = || used("build", Some("opus"), None);
        let entries = [
            built_by("1", true, vec![opus()]),
            built_by("2", false, vec![at_effort("high", opus())]),
            built_by("3", true, vec![at_effort("low", opus())]),
        ];
        let r = report(&entries, NOW, 1);
        assert!(r.render().ends_with(
            "model        a\nopus         100% (1)\nopus (high)  0% (1)\nopus (low)   100% (1)\n"
        ));
        let lines: Vec<Value> = r
            .json_lines()
            .iter()
            .map(|l| serde_json::from_str(l).unwrap())
            .filter(|l: &Value| l["kind"] == "model")
            .collect();
        let got: Vec<_> = lines
            .iter()
            .map(|l| {
                (
                    l["period"].as_str(),
                    l["effort"].as_str(),
                    l["passed"].as_u64(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                (Some("opus"), None, Some(1)),
                (Some("opus"), Some("high"), Some(0)),
                (Some("opus"), Some("low"), Some(1)),
            ]
        );
    }

    #[test]
    fn no_model_data_shows_no_model_table() {
        let r = report(&[entry("a", true, 0, "1.0.0")], NOW, 1);
        assert!(r.models.is_empty());
        assert!(!r.render().contains("model"));
        assert!(r.json_lines().iter().all(|l| !l.contains("model")));
    }

    #[test]
    fn a_line_that_is_not_a_grade_is_left_out() {
        let events = [
            json!("nonsense"),
            json!({"rubric": "a"}),
            json!({"unit": "u", "rubric": "a", "pass": true, "at": 5, "version": "1"}),
        ];
        assert_eq!(parse(&lines(&events)).len(), 1);
    }

    #[test]
    fn a_grade_older_than_the_window_is_left_out() {
        let entries = [entry("a", true, 30, "1.0.0"), entry("a", false, 0, "1.0.0")];
        let r = report(&entries, NOW, 2);
        assert_eq!(r.weeks.len(), 1);
        assert_eq!(r.weeks[0].grades, 1);
    }
}
