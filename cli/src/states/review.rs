use anyhow::{Context as _, Result};
use serde::Serialize;

use super::build_summary::{self, BuildSummary, Missing};
use super::findings::{self, Names, Said, Status};
use super::proof::Proof;
use super::resolution::{self, Lap};
use super::rounds::Rounds;
use super::verdict::{self, Verdict, FAIL_LINE, PASS_LINE};
use super::{
    base, check, passed, proof, review_page, standards, Context, Done, Facts, SessionVerdict,
};
use crate::artifact;
use crate::harness::{Needs, Reply, Writes};
use crate::manifest::{self, Place};
use crate::policies;
use crate::runlog::RunLog;
use crate::skill;
use crate::state::{Outcome, State};
use crate::ui::{self, Screenshots};
use crate::vcs::Before;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Correctness,
    Security,
    Spec,
    Tests,
    Architecture,
    DocsAndComments,
}

impl Area {
    pub fn name(self) -> &'static str {
        match self {
            Area::Correctness => "correctness",
            Area::Security => "security",
            Area::Spec => "spec",
            Area::Tests => "tests",
            Area::Architecture => "architecture",
            Area::DocsAndComments => "docs and comments",
        }
    }

    fn judges_docs(self) -> bool {
        match self {
            Area::Spec | Area::DocsAndComments => true,
            Area::Correctness | Area::Security | Area::Tests | Area::Architecture => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Focus {
    pub name: &'static str,
    pub areas: &'static [Area],
}

impl Focus {
    /// Its session runs the change and proves the requirements, which are what the area spec
    /// judges.
    pub fn proves(&self) -> bool {
        self.areas.contains(&Area::Spec)
    }
}

const AREAS: [Area; 6] = [
    Area::Correctness,
    Area::Security,
    Area::Spec,
    Area::Tests,
    Area::Architecture,
    Area::DocsAndComments,
];

const ALL: [Focus; 1] = [Focus {
    name: "All areas",
    areas: &AREAS,
}];

const GROUPS: [Focus; 3] = [
    Focus {
        name: "Behavior",
        areas: &[Area::Correctness, Area::Security],
    },
    Focus {
        name: "Requirements and tests",
        areas: &[Area::Spec, Area::Tests],
    },
    Focus {
        name: "Maintainability",
        areas: &[Area::Architecture, Area::DocsAndComments],
    },
];

const EACH: [Focus; 6] = [
    Focus {
        name: "Correctness",
        areas: &[Area::Correctness],
    },
    Focus {
        name: "Security",
        areas: &[Area::Security],
    },
    Focus {
        name: "Spec",
        areas: &[Area::Spec],
    },
    Focus {
        name: "Tests",
        areas: &[Area::Tests],
    },
    Focus {
        name: "Architecture",
        areas: &[Area::Architecture],
    },
    Focus {
        name: "Docs and comments",
        areas: &[Area::DocsAndComments],
    },
];

/// `[review] sessions` allows 1, 3 or 6.
pub fn focuses(sessions: u32) -> &'static [Focus] {
    match sessions {
        1 => &ALL,
        3 => &GROUPS,
        _ => &EACH,
    }
}

#[derive(Clone)]
struct Section<'a> {
    focus: &'a Focus,
    text: String,
}

/// A session of a failed review whose findings that stand are all fixed only in the build summary.
struct Raised<'a> {
    focus: &'a Focus,
    findings: Vec<String>,
}

impl Raised<'_> {
    fn open(&self) -> Vec<Open> {
        self.findings
            .iter()
            .filter_map(|text| {
                Some(Open {
                    session: self.focus.name.to_string(),
                    name: findings::name(text)?.to_string(),
                    text: text.clone(),
                    part: Part::Finding,
                })
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    pub session: String,
    pub name: String,
    pub text: String,
    part: Part,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Finding,
    /// The whole of a section, for what it leaves open and no finding of it holds.
    Whole,
}

/// The last review, which did not pass.
pub struct Previous {
    /// With a name under each finding.
    pub text: String,
    pub open: Vec<Open>,
}

impl Previous {
    pub fn read(text: &str, mut names: Names) -> Previous {
        let with_names = findings::named(text, &mut names);
        let mut open = Vec::new();
        // Before there were names, a status could be in any words, and a session could pass with one
        // still open.
        let is_later = names.round() > 1;
        let unnamed = |said: &str| {
            is_later && !findings::has_names(text) && said.to_lowercase().contains("still open")
        };
        for session in text.lines().filter_map(|line| line.strip_prefix(SECTION)) {
            let (Some(before), Some(section)) = (
                section_named(text, session),
                section_named(&with_names, session),
            ) else {
                continue;
            };
            let verdict = verdict::parse(section);
            if verdict == Some(Verdict::Pass) && !unnamed(before) {
                continue;
            }
            let failed = matches!(verdict, Some(Verdict::Fail | Verdict::Inconclusive));
            let mut found: Vec<Open> = findings::standing(section)
                .into_iter()
                .filter_map(|text| {
                    Some(Open {
                        session: session.to_string(),
                        name: findings::name(&text)?.to_string(),
                        text,
                        part: Part::Finding,
                    })
                })
                // What a session that did not fail raised is not open.
                .filter(|open| failed || !names.is_own(&open.name))
                .collect();
            if (failed && found.is_empty()) || unnamed(before) {
                let name = names.next();
                found.push(Open {
                    session: session.to_string(),
                    text: format!(
                        "{}\n{}",
                        findings::whole(before),
                        findings::name_line(&name)
                    ),
                    name,
                    part: Part::Whole,
                });
            }
            open.append(&mut found);
        }
        Previous {
            text: with_names,
            open,
        }
    }

    fn shared_out(&self, focuses: &[Focus]) -> Vec<Vec<&Open>> {
        let taken_by = |open: &Open| {
            let areas = areas_of(&open.session);
            focuses
                .iter()
                .position(|f| f.name == open.session)
                .or_else(|| {
                    let shares = |f: &Focus| f.areas.iter().any(|a| areas.contains(a));
                    focuses.iter().position(shares)
                })
                .unwrap_or(0)
        };
        (0..focuses.len())
            .map(|at| self.open.iter().filter(|o| taken_by(o) == at).collect())
            .collect()
    }

    fn shown(&self, focus: &Focus, asked: &[&Open]) -> Option<String> {
        if asked.is_empty() {
            return None;
        }
        let own = section(&self.text, focus)
            .filter(|own| {
                matches!(
                    verdict::parse(own),
                    Some(Verdict::Fail | Verdict::Inconclusive)
                )
            })
            .map(findings::unconfirmed_removed);
        let is_in_own = |open: &Open| own.is_some() && open.session == focus.name;
        let others = asked
            .iter()
            .filter(|open| !is_in_own(open))
            .map(|open| open.text.clone());
        let text: Vec<String> = own.iter().cloned().chain(others).collect();
        let list: String = asked
            .iter()
            .map(|open| match open.part {
                Part::Whole if is_in_own(open) => format!(
                    "- `{}`: all that the review above leaves open and gives no name\n",
                    open.name
                ),
                Part::Finding | Part::Whole => format!("- `{}`\n", open.name),
            })
            .collect();
        Some(format!(
            "{}\n\n{STATUS_RULES}\n\n{}",
            text.join("\n\n"),
            list.trim_end()
        ))
    }
}

pub fn areas_of(name: &str) -> &'static [Area] {
    ALL.iter()
        .chain(&GROUPS)
        .chain(&EACH)
        .find(|focus| focus.name == name)
        .map_or(&[], |focus| focus.areas)
}

/// [`findings::status_said`] reads the lines this asks for.
const STATUS_RULES: &str =
    "Give each finding named below its status on a line of its own, exactly \
    `<name>: Fixed`, `<name>: Still open` or `<name>: Withdrawn`, with the reason under it. Only \
    these lines are read, and a finding without one stays open. Do not write the finding again.";

fn status_ask(names: &[&str], told: &str, said: &str) -> String {
    let list: String = names.iter().map(|name| format!("- `{name}`\n")).collect();
    format!(
        "# Give the missing statuses\n\n\
         A review session ended with no line that gives the status, and nothing else, of each earlier \
         finding named here:\n\n{list}\n\
         You are that session resumed, or a new one that did none of its work. Do not review the \
         change again and change no file. Below are what the session ended on and what it was told. \
         Answer with only one line for each name, exactly `<name>: Fixed`, `<name>: Still open` or \
         `<name>: Withdrawn`: what the session found or, when it does not say, what the change \
         shows. When neither tells, the finding is still open.\n\n\
         # What the session ended on\n\n{said}\n\n\
         # What the session was told\n\n{told}\n"
    )
}

fn finding_ask(unread: &[&str], told: &str, said: &str) -> String {
    let lines: String = unread.iter().map(|line| format!("> {line}\n")).collect();
    format!(
        "# Write the findings that miss the form\n\n\
         A review session ended in `VERDICT: FAIL`. Only a finding with its own `Fix level:` line is \
         read, and these lines are in none, or in one that may hold two:\n\n{lines}\n\
         You are that session resumed, or a new one that did none of its work. Do not review the \
         change again and change no file. Below are what the session ended on and what it was told. \
         When these lines raise a finding that is not in the form, answer with only that finding, or \
         each of them, in the form the session was told, with its `Fix level:` line. When they raise \
         none, answer with only `None`.\n\n\
         # What the session ended on\n\n{said}\n\n\
         # What the session was told\n\n{told}\n"
    )
}

/// `None` also when the answer cannot change how the review ends: only when every finding was
/// rejected or is fixed in the build summary would the code not go back to the build.
pub fn raising_ask(text: &str, told: &str, still_open: &[&str]) -> Option<String> {
    let unread = findings::unread(text);
    let has_finding = !still_open.is_empty() || !findings::split(text).is_empty();
    let stands_in_code = findings::standing(text)
        .iter()
        .map(String::as_str)
        .chain(still_open.iter().copied())
        .any(|finding| !findings::summary_only(finding));
    let is_asked = verdict::parse(text) == Some(Verdict::Fail)
        && !unread.is_empty()
        && has_finding
        && !stands_in_code;
    is_asked.then(|| finding_ask(&unread, told, text))
}

/// Also returns the lines that still may raise a finding no verifier was shown.
pub fn raising_read(
    verifiers: u32,
    checked: Checked,
    text: String,
    answer: &str,
    ask: impl FnMut(Vec<String>) -> Result<Vec<Reply>>,
) -> Result<(String, Vec<String>)> {
    let mut answer = findings::answer_read(&findings::own_lines_removed(answer));
    let judged = findings::split(&findings::own_lines_removed(&text));
    answer.found.retain(|finding| !judged.contains(finding));
    let mut left = Vec::new();
    if !answer.is_settled {
        left.extend(findings::unread(&text).into_iter().map(str::to_string));
        left.extend(answer.rest);
    }
    let mut text = text;
    if !answer.found.is_empty() {
        let mut found = answer.found.join("\n\n");
        if verifiers > 0 {
            found = findings_verify(verifiers, &[(checked, found)], ask)?
                .pop()
                .context("the verifiers left out the finding")?;
        }
        text = before_verdict(&text, &found);
    }
    let is_rejected = !findings::split(&text).is_empty() && findings::standing(&text).is_empty();
    if is_rejected && left.is_empty() && !checked.leaves_open {
        text = passed_unconfirmed(&text);
    }
    Ok((text, left))
}

fn before_verdict(text: &str, more: &str) -> String {
    let (body, line) = text.trim_end().rsplit_once('\n').unwrap_or(("", text));
    format!("{}\n\n{more}\n\n{line}\n", body.trim_end())
}

struct Settled {
    open: Open,
    status: Status,
}

impl Settled {
    fn is_open(&self) -> bool {
        match self.status {
            Status::StillOpen => true,
            Status::Fixed | Status::Withdrawn => false,
        }
    }
}

/// What one session of the round answers.
struct SessionAnswer<'a> {
    focus: &'static Focus,
    answered: Answered,
    /// Whether it ran in this round. If not, its section of the last one is kept.
    ran: bool,
    /// The session to ask again, with what it was told.
    session: Option<(String, &'a str)>,
}

struct Answered {
    text: String,
    settled: Vec<Settled>,
    /// The lines that leave something open which has no name and no verifier judges.
    left: Vec<String>,
}

impl Answered {
    fn leaves_open(&self) -> bool {
        !self.left.is_empty() || self.settled.iter().any(Settled::is_open)
    }

    /// Leaves open what may raise a finding and is only in one the verifiers rejected, for the
    /// build and the next review are not shown that one. They read all else of a session that
    /// failed.
    fn unread_keep(&mut self) {
        let shown = findings::unconfirmed_removed(&self.text);
        let lost = findings::unread(&self.text)
            .into_iter()
            .filter(|line| !shown.lines().any(|shown| shown == *line));
        self.left.extend(lost.map(str::to_string));
    }

    fn kept(&self) -> String {
        let lines: Vec<String> = self
            .settled
            .iter()
            .map(|s| findings::status_line(&s.open.name, s.status))
            .collect();
        let open = self
            .settled
            .iter()
            .filter(|s| s.is_open())
            .map(|s| s.open.text.clone());
        let left = (!self.left.is_empty()).then(|| findings::whole(&self.left.join("\n")));
        let parts: Vec<String> = std::iter::once(lines.join("\n"))
            .filter(|lines| !lines.is_empty())
            .chain(open)
            .chain(left)
            .chain([self.text.clone()])
            .collect();
        parts.join("\n\n")
    }
}

fn statuses_settle(
    ctx: &mut Context,
    told: &str,
    evidence: check::Evidence,
    asked: &[&Open],
) -> Result<Answered> {
    let text = findings::own_lines_removed(&evidence.text);
    let missing: Vec<&str> = asked
        .iter()
        .map(|open| open.name.as_str())
        .filter(|name| findings::status_said(&text, name) == Said::Missing)
        .collect();
    let mut answer = String::new();
    if let (Some(session), false) = (evidence.session, missing.is_empty()) {
        let ask = status_ask(&missing, told, &evidence.text);
        let reply = check::session_resume_look(
            ctx,
            State::Review,
            Place::Review,
            Writes::Nothing,
            ask,
            session,
        )?;
        if reply.success {
            answer = findings::own_lines_removed(&reply.text);
        }
    }
    Ok(settle(text, &answer, asked))
}

fn settle(text: String, answer: &str, asked: &[&Open]) -> Answered {
    let settled: Vec<Settled> = asked
        .iter()
        .map(|open| {
            let said = match findings::status_said(&text, &open.name) {
                Said::Missing => findings::status_said(answer, &open.name),
                said @ (Said::One(_) | Said::Differs) => said,
            };
            let status = match said {
                Said::One(status) => status,
                Said::Missing | Said::Differs => Status::StillOpen,
            };
            Settled {
                open: (*open).clone(),
                status,
            }
        })
        .collect();
    let names: Vec<&str> = asked.iter().map(|open| open.name.as_str()).collect();
    let mut left: Vec<String> = [&text, answer]
        .iter()
        .flat_map(|said| findings::open_unasked(said, &names))
        .map(str::to_string)
        .collect();
    let is_open = !left.is_empty() || settled.iter().any(Settled::is_open);
    let text = match verdict::parse(&text) {
        Some(Verdict::Pass) if is_open => {
            let why = "An earlier finding is still open, so this session fails.";
            verdict_replace(&text, why, FAIL_LINE)
        }
        Some(Verdict::Fail) => {
            for line in findings::open_in_bold(&text, &names) {
                if !left.iter().any(|said| said == line) {
                    left.push(line.to_string());
                }
            }
            // With no finding in the form, all that the session said is one, as in [`Previous::read`].
            if !left.is_empty() && findings::split(&text).is_empty() {
                let said = text.lines().filter(|line| !left.iter().any(|l| l == line));
                left = said.map(str::to_string).chain(left.clone()).collect();
            }
            text
        }
        Some(_) | None => text,
    };
    Answered {
        text,
        settled,
        left,
    }
}

fn verdict_replace(text: &str, why: &str, line: &str) -> String {
    let body = text
        .trim_end()
        .rsplit_once('\n')
        .map_or("", |(body, _)| body.trim_end());
    format!("{body}\n\n{why}\n{line}\n")
}

fn names_give(kept: &mut [Section], round: usize, before: &str) {
    let said: Vec<&str> = kept.iter().map(|section| section.text.as_str()).collect();
    let mut names = Names::new(round, format!("{before}\n{}", said.join("\n")));
    for section in kept {
        section.text = findings::named(&section.text, &mut names);
    }
}

fn said_before(reviews: &Rounds) -> String {
    let texts: Vec<String> = (1..=reviews.so_far())
        .filter_map(|n| reviews.nth(n))
        .collect();
    texts.join("\n")
}

pub(super) const SECTION: &str = "# Review session: ";

pub fn run(ctx: &mut Context) -> Result<Done> {
    let dir = ctx
        .workspace
        .as_ref()
        .context("review ran before setup made a workspace")?
        .path
        .clone();
    let root = ctx.vcs.root_find(&ctx.from)?;
    let sessions = manifest::review_sessions_read(&root)?;
    let verifiers = manifest::review_verifiers_read(&root)?;
    let max_rounds = manifest::review_max_rounds_read(&root)?;
    let unit = super::unit_described_get(ctx)?;
    let build = artifact::read(&dir, &ctx.unit.to_string(), "build.md")?;
    let head = ctx.vcs.workspace_head_find(&dir)?;
    let checked = base::judged(ctx, State::Review, &head)?;
    let id = ctx.unit.to_string();
    let base_refused = base::refused(ctx, &root, &dir, &id, &checked)?;
    let base = checked.commit();
    let diff = ctx.vcs.change_diff(&dir, &base, &head)?;
    let skill = skill::load_for_unit(skill::REVIEW)?;
    let verifier = skill::load_for_unit(skill::VERIFY_REVIEW)?;
    let page = ctx
        .vcs
        .workspace_file_read(&dir, &base, review_page::PATH)?;
    let skill = format!("{skill}\n\n{}", review_page::section(page.as_deref()));
    // With the standards, so a verifier can judge a finding that a policy is broken.
    let policies = policies::read_at(ctx.vcs.as_ref(), &dir, &base)?;
    let standards = format!(
        "{}\n\n{}",
        standards::read(&root).trim_end(),
        policies::section(&policies, "review")
    );
    let skill = standards::instructions(&skill, &standards);
    let reviews = Rounds::new(&dir, &id, "review");
    let last = reviews.last();
    let round = reviews.next();
    let seen = Seen {
        head: &head,
        base: &base,
    };
    let lap = resolution::lap_read(ctx.vcs.as_ref(), &dir, &id, &base);
    let resolved = match &lap {
        Some(Lap::Short {
            comparison, passed, ..
        }) => reviews
            .nth(passed.reviewed)
            .map(|passed| (comparison, passed)),
        Some(Lap::Full { .. } | Lap::Fix { .. } | Lap::FixFull { .. }) | None => None,
    };
    let (since, focuses, change) = match &resolved {
        Some((comparison, _)) => (None, &ALL[..], comparison.as_str()),
        None => (
            since_read(ctx, &dir, &id, round, &base),
            focuses(sessions),
            diff.as_str(),
        ),
    };
    let path_line = lap.as_ref().map(Lap::path_line).unwrap_or_default();
    let previous = reviews
        .last_unmet()
        .map(|text| Previous::read(&text, Names::new(reviews.so_far(), said_before(&reviews))));
    let asked: Vec<Vec<&Open>> = previous.as_ref().map_or_else(
        || vec![Vec::new(); focuses.len()],
        |p| p.shared_out(focuses),
    );
    let plan: Vec<_> = focuses
        .iter()
        .zip(&asked)
        .map(|(focus, asked)| {
            let section = kept(last.as_deref(), since.as_deref(), focus);
            (
                focus,
                section.filter(|_| asked.is_empty() && !focus.proves()),
            )
        })
        .collect();
    let names = |keeps: bool| -> Vec<&str> {
        plan.iter()
            .filter(|(_, held)| held.is_some() == keeps)
            .map(|(focus, _)| focus.name)
            .collect()
    };
    let log = RunLog::open(ctx.vcs.as_ref(), &root)?;
    log.append(&serde_json::json!({
        "unit": id, "state": "review", "round": round,
        "read": match (&resolved, &since) {
            (Some(_), _) => "resolution",
            (None, Some(_)) => "since_last",
            (None, None) => "whole",
        },
        "ran": names(false), "kept": names(true),
    }))?;
    let told = |focus: &Focus, asked: &[&Open]| {
        let earlier = previous.as_ref().and_then(|p| p.shown(focus, asked));
        prompt(
            &skill,
            focus,
            &unit.title,
            &unit.body,
            &build,
            change,
            Earlier {
                findings: earlier.as_deref(),
                since: since.as_deref().filter(|_| judged(last.as_deref(), focus)),
            },
        ) + &resolved
            .as_ref()
            .map(|(_, passed)| resolution::review_section(passed))
            .unwrap_or_default()
    };
    let at = Before {
        base: base.clone(),
        head: head.clone(),
    };
    let (spec_focus, spec_asked) = focuses
        .iter()
        .zip(&asked)
        .find(|(focus, _)| focus.proves())
        .context("no review session covers the area spec")?;
    let to_prove = proof::Change {
        dir: &dir,
        root: &root,
        id: &id,
        body: &unit.body,
        at: &at,
        lap: lap.as_ref(),
        since_last_review: since
            .as_deref()
            .filter(|_| judged(last.as_deref(), spec_focus)),
        base_refused,
    };
    let wanted = proof::want(ctx, &to_prove)?;
    let prover_told = told(spec_focus, spec_asked) + &wanted.section;
    passed::as_built_check(ctx, &dir, &id, &head)?;
    let mut prover = check::batch(
        ctx,
        State::Review,
        Place::Review,
        Writes::Workspace,
        vec![prover_told.clone()],
        Needs::Evidence,
    )?
    .pop()
    .context("the review session that proves the change gave no evidence")?;
    let ask = proof::ask(&to_prove, &wanted, &prover_told, &prover.text);
    if let (Some(ask), Some(session)) = (ask, prover.session.clone()) {
        let reply = check::session_resume_look(
            ctx,
            State::Review,
            Place::Review,
            Writes::Workspace,
            ask,
            session,
        )?;
        if reply.success {
            prover.text = proof::answered(&prover.text, &reply.text);
        }
    }
    let (proof, rest) = proof::keep(&log, &to_prove, &wanted, &prover.text)?;
    prover.text = rest;
    // What an earlier session did wrong is put right, and is not told to the next ones.
    artifact::remove(&dir, &id, "evidence.md")?;
    let shown = screenshots_section(&ui::screenshots_list(&dir, &id)?);
    // The other sessions of the round run in one batch, which a supervised run offers at once.
    let prompts: Vec<String> = plan
        .iter()
        .zip(&asked)
        .filter(|((focus, held), _)| held.is_none() && !focus.proves())
        .map(|((focus, _), asked)| told(focus, asked) + COPY_RULES + &shown)
        .collect();
    let others = if prompts.is_empty() {
        Vec::new()
    } else {
        check::batch(
            ctx,
            State::Review,
            Place::Review,
            Writes::Workspace,
            prompts.clone(),
            Needs::Verdict,
        )?
    };
    let mut said = others.into_iter().zip(&prompts);
    let mut prover = Some((prover, &prover_told));
    let mut answers: Vec<SessionAnswer> = Vec::new();
    for ((focus, held), asked) in plan.into_iter().zip(&asked) {
        let answer = if let Some(section) = held {
            SessionAnswer {
                focus,
                answered: Answered {
                    text: section.to_string(),
                    settled: Vec::new(),
                    left: Vec::new(),
                },
                ran: false,
                session: None,
            }
        } else {
            let next = if focus.proves() {
                prover.take()
            } else {
                said.next()
            };
            let (evidence, told) = next.context("a review session gave no evidence")?;
            let session = evidence.session.clone().map(|id| (id, told.as_str()));
            SessionAnswer {
                focus,
                answered: statuses_settle(ctx, told, evidence, asked)?,
                ran: true,
                session,
            }
        };
        answers.push(answer);
    }
    let checked_with = |answer: &SessionAnswer| Checked {
        told: &verifier,
        focus: answer.focus,
        title: &unit.title,
        body: &unit.body,
        build: &build,
        diff: change,
        standards: &standards,
        leaves_open: answer.answered.leaves_open(),
    };
    let mut failed: Vec<&mut SessionAnswer> = answers
        .iter_mut()
        .filter(|a| a.ran && verdict::parse(&a.answered.text) == Some(Verdict::Fail))
        .collect();
    if verifiers > 0 {
        let texts = findings_verify(
            verifiers,
            &failed
                .iter()
                .map(|answer| (checked_with(answer), answer.answered.text.clone()))
                .collect::<Vec<_>>(),
            |prompts| verifiers_look(ctx, prompts),
        )?;
        for (answer, text) in failed.iter_mut().zip(texts) {
            answer.answered.text = text;
        }
    }
    for answer in failed {
        let checked = checked_with(answer);
        let SessionAnswer {
            answered, session, ..
        } = answer;
        let still_open: Vec<&str> = answered
            .settled
            .iter()
            .filter(|s| s.is_open())
            .map(|s| s.open.text.as_str())
            .collect();
        let told = session.as_ref().map_or("", |(_, told)| *told);
        let ask = raising_ask(&answered.text, told, &still_open);
        let Some(ask) = ask.filter(|_| answered.left.is_empty()) else {
            answered.unread_keep();
            continue;
        };
        let mut answer = String::new();
        if let Some((session, _)) = session.clone() {
            let reply = check::session_resume_look(
                ctx,
                State::Review,
                Place::Review,
                Writes::Nothing,
                ask,
                session,
            )?;
            if reply.success {
                answer = reply.text;
            }
        }
        let text = std::mem::take(&mut answered.text);
        (answered.text, answered.left) =
            raising_read(verifiers, checked, text, &answer, |prompts| {
                verifiers_look(ctx, prompts)
            })?;
    }
    let mut kept: Vec<Section> = answers
        .iter()
        .map(|answer| Section {
            focus: answer.focus,
            text: answer.answered.kept(),
        })
        .collect();
    names_give(&mut kept, round, &said_before(&reviews));
    // A review asks for only PASS and FAIL; any other verdict does not let the unit ship.
    let passed = kept
        .iter()
        .all(|s| verdict::parse(&s.text) == Some(Verdict::Pass));
    // Before the round is kept, for the kept round is what says that the review passed.
    if passed && proof.verdict == Verdict::Pass {
        BuildSummary::reviewed_keep(&dir, &id, &build)?;
    }
    let done = conclude(
        &dir, &id, &log, &reviews, seen, &path_line, &kept, &proof, max_rounds,
    )?;
    let raised = summary_fixable(&kept).filter(|_| !passed && proof.verdict != Verdict::Fail);
    let Some(raised) = raised else {
        return Ok(done);
    };
    // Only the build summary is wrong, so it is rewritten here: no build attempt is spent, and
    // nothing is proven or read again of code that has not changed.
    let summary = summary_rewrite(ctx, &dir, &id, &raised, &build, &diff)?;
    log.append(&serde_json::json!({
        "unit": id, "state": "review", "round": round.saturating_add(1),
        "summary_fix": "rewritten",
        "rechecked": raised.iter().map(|r| r.focus.name).collect::<Vec<_>>(),
    }))?;
    let prompts: Vec<String> = raised
        .iter()
        .map(|r| recheck_prompt(r, summary.as_str(), &diff))
        .collect();
    let again = check::batch(
        ctx,
        State::Review,
        Place::Review,
        Writes::Nothing,
        prompts.clone(),
        Needs::Verdict,
    )?;
    for ((raised, again), told) in raised.iter().zip(again).zip(&prompts) {
        let open = raised.open();
        let again = statuses_settle(ctx, told, again, &open.iter().collect::<Vec<_>>())?;
        if let Some(section) = kept.iter_mut().find(|s| s.focus.name == raised.focus.name) {
            section.text = again.kept();
        }
    }
    names_give(&mut kept, round.saturating_add(1), &said_before(&reviews));
    let passed = kept
        .iter()
        .all(|s| verdict::parse(&s.text) == Some(Verdict::Pass));
    if passed && proof.verdict == Verdict::Pass {
        BuildSummary::reviewed_keep(&dir, &id, summary.as_str())?;
    }
    conclude(
        &dir, &id, &log, &reviews, seen, &path_line, &kept, &proof, max_rounds,
    )
}

const COPY_RULES: &str = "\n# Running code\n\nAnother session has proven the requirements, so write \
    no evidence and no `EVIDENCE:` line. Other sessions read this workspace at the same moment: run \
    code only in a temporary copy of the repository, with the build's output inside the copy, and \
    remove the copy after.\n";

fn screenshots_section(shots: &Screenshots) -> String {
    if shots.is_empty() {
        return String::new();
    }
    let images: String = shots
        .images
        .iter()
        .map(|p| format!("- `{}`\n", p.display()))
        .collect();
    let console = shots
        .console
        .as_ref()
        .map(|p| {
            format!(
                "\nRead the browser console's errors, page by page, in `{}`.\n",
                p.display()
            )
        })
        .unwrap_or_default();
    format!(
        "\n# Screenshots\n\nThe first session opened the pages this change touches and saved \
         what a person sees. Open each image with your tool for reading files, and judge the \
         pages as well as the diff: a page that renders wrong, lacks what the unit asks for or \
         shows an error is a finding, with the image as its place. One whose name starts with \
         `before-` shows the code before the change, to compare with.\n\n{images}{console}"
    )
}

#[derive(Serialize)]
struct JudgedEvent<'a> {
    unit: &'a str,
    state: &'static str,
    round: usize,
    judged: &'a str,
    base: &'a str,
    verdict: &'static str,
    /// Not there when no session said whether the change departs from the plan.
    #[serde(skip_serializing_if = "Option::is_none")]
    departed: Option<bool>,
}

#[expect(
    clippy::too_many_arguments,
    reason = "its one caller has each as a value of its own, and a struct would only list them again"
)]
fn conclude(
    dir: &std::path::Path,
    id: &str,
    log: &RunLog,
    reviews: &Rounds,
    seen: Seen,
    path_line: &str,
    kept: &[Section],
    proof: &Proof,
    max_rounds: u32,
) -> Result<Done> {
    let found = if kept
        .iter()
        .all(|s| verdict::parse(&s.text) == Some(Verdict::Pass))
    {
        Verdict::Pass
    } else {
        Verdict::Fail
    };
    let verdict = match (&found, &proof.verdict) {
        (Verdict::Pass, proven) => proven.clone(),
        (Verdict::Fail | Verdict::Inconclusive | Verdict::Error, _) => Verdict::Fail,
    };
    let text = format!("{path_line}{}", merge(kept, &verdict));
    // A review that rewrote the build summary kept a round of its own, so it counts toward the cap.
    let round = reviews.next();
    // The build is told only the findings that stand; the kept review has them all.
    let unproven = match proof.verdict {
        Verdict::Pass => String::new(),
        Verdict::Fail | Verdict::Inconclusive | Verdict::Error => {
            format!(
                "# The evidence for the requirements\n\n{}\n\n",
                proof.text.trim()
            )
        }
    };
    artifact::write(
        dir,
        id,
        "evidence.md",
        &(unproven + &findings::unconfirmed_removed(&text)),
    )?;
    let path = reviews.keep(&text)?;
    seen.keep(dir, id)?;
    let said: Vec<bool> = kept.iter().filter_map(|s| departed(&s.text)).collect();
    log.append(&serde_json::json!(JudgedEvent {
        unit: id,
        state: "review",
        round,
        judged: seen.head,
        base: seen.base,
        verdict: verdict.word(),
        departed: (!said.is_empty()).then(|| said.contains(&true)),
    }))?;
    let mut facts = facts(kept, &text, &path);
    facts.requirements = Some(proof.verdict.clone());
    facts.outstanding = (!proof.outstanding.is_empty()).then(|| proof.outstanding.clone());
    Ok(Done {
        outcome: outcome(&found, proof, round, max_rounds),
        facts,
    })
}

pub(super) const DEPARTURES: &str = "Departures from the plan";

fn departed(text: &str) -> Option<bool> {
    let markup = |c: char| c.is_whitespace() || "*_#`:.-".contains(c);
    let mut lines = text.lines();
    let rest = lines.find_map(|line| line.trim_start_matches(markup).strip_prefix(DEPARTURES))?;
    let said = std::iter::once(rest)
        .chain(lines)
        .map(|line| line.trim_matches(markup))
        .find(|line| !line.is_empty())?;
    if said.starts_with("VERDICT") {
        return None;
    }
    let said = said.to_lowercase();
    let none = said.strip_prefix("none").is_some_and(|after| {
        !after.starts_with(char::is_alphanumeric) && !after.trim_start().starts_with("of ")
    });
    // Alone, for "There is none, but slice 3 was dropped" lists a departure.
    let nothing = ["there is none", "there are none", "nothing"].contains(&said.as_str());
    Some(!none && !nothing && !said.starts_with("no departure"))
}

/// No person may accept a requirement that failed.
fn outcome(found: &Verdict, proof: &Proof, round: usize, max_rounds: u32) -> Outcome {
    match (&proof.verdict, found) {
        (Verdict::Fail | Verdict::Error, _) => Outcome::Unmet,
        (
            Verdict::Pass | Verdict::Inconclusive,
            Verdict::Fail | Verdict::Inconclusive | Verdict::Error,
        ) if round >= max_rounds as usize => Outcome::MaxRounds,
        (
            Verdict::Pass | Verdict::Inconclusive,
            Verdict::Fail | Verdict::Inconclusive | Verdict::Error,
        ) => Outcome::Fail,
        (Verdict::Pass, Verdict::Pass) => Outcome::Pass,
        (Verdict::Inconclusive, Verdict::Pass) if proof.is_second_inconclusive => {
            Outcome::Unprovable
        }
        (Verdict::Inconclusive, Verdict::Pass) => Outcome::Inconclusive,
    }
}

pub(super) const SUMMARY_RULES: &str = "# Rewrite the build summary\n\n\
    A review of this change found the build summary below wrong, and nothing else: the code, the \
    tests and the docs passed. Rewrite the summary so that each finding below is fixed and every \
    claim it makes is true to the change. Keep its sections, `## Defend this` and `## Workarounds` \
    among them, and change only what the findings need. Never make up output: for \
    evidence nobody has, say under `## Evidence` what was not proven. Read the code in the \
    workspace if you need to, and change no file: a session that changes one makes the review go wrong.\n\n\
    Your whole reply is the new build summary, in full, and nothing else, after a first line that \
    is exactly `<!-- ns:summary -->`.";

fn summary_rewrite(
    ctx: &mut Context,
    dir: &std::path::Path,
    id: &str,
    raised: &[Raised],
    build: &str,
    diff: &str,
) -> Result<BuildSummary> {
    let found: String = raised
        .iter()
        .map(|r| {
            format!(
                "## From the {} session\n\n{}\n\n",
                r.focus.name,
                r.findings.join("\n\n")
            )
        })
        .collect();
    let prompt = format!(
        "{SUMMARY_RULES}\n\n# The findings\n\n{found}# The build summary\n\n{build}\n\n\
         # The change\n\n{diff}\n"
    );
    let reply = check::session_look(
        ctx,
        State::Review,
        Place::Review,
        Writes::Nothing,
        prompt.clone(),
    )?;
    if !reply.success {
        anyhow::bail!("the harness did not finish rewriting the build summary");
    }
    let mut summary = BuildSummary::find(ctx.harness.as_ref(), &reply);
    if let (None, Some(session)) = (&summary, reply.session) {
        let ask = build_summary::ask(Missing::Rewrite { told: &prompt }, &reply.text);
        let asked = check::session_resume_look(
            ctx,
            State::Review,
            Place::Review,
            Writes::Nothing,
            ask,
            session,
        )?;
        if asked.success {
            summary = BuildSummary::find(ctx.harness.as_ref(), &asked);
        }
    }
    let summary = summary.context("the session wrote no rewritten build summary")?;
    summary.write(dir, id)?;
    Ok(summary)
}

const RECHECK_RULES: &str = "# Check the rewritten build summary\n\n\
    You reviewed this change and raised the findings below against its build summary. The \
    summary has been rewritten to fix them, and the change has not. Judge only whether the \
    summary below is now true to the change, for each finding. Read the code in the workspace if you need to, and change nothing. Raise \
    nothing new. A finding whose defect is in the code, the tests or the docs, and not only in \
    the summary, is still open however the summary now describes it: a summary that admits a \
    defect does not fix it.\n\n\
    End with a last line that is exactly `VERDICT: FAIL` when any \
    finding is still open, and exactly `VERDICT: PASS` when none is.";

fn recheck_prompt(raised: &Raised, summary: &str, diff: &str) -> String {
    let names: String = raised
        .open()
        .iter()
        .map(|open| format!("- `{}`\n", open.name))
        .collect();
    format!(
        "{RECHECK_RULES}\n\n# Your findings, from the {} session\n\n{}\n\n{STATUS_RULES}\n\n{names}\n\
         # The build summary\n\n{summary}\n\n# The change\n\n{diff}\n",
        raised.focus.name,
        raised.findings.join("\n\n")
    )
}

fn facts(sessions: &[Section], merged: &str, artifact: &std::path::Path) -> Facts {
    let each = findings::review(merged);
    let found = each.iter().map(|s| s.findings.len()).sum();
    let mut facts = Facts::check(verdict::parse(merged), found, artifact);
    facts.not_confirmed = Some(each.iter().map(|s| s.not_confirmed.len()).sum());
    facts.sessions = Some(
        sessions
            .iter()
            .map(|s| SessionVerdict {
                name: s.focus.name.to_string(),
                verdict: super::reported(verdict::parse(&s.text)),
            })
            .collect(),
    );
    facts
}

pub fn open_findings_note(dir: &std::path::Path, unit: &str) -> Result<String> {
    let text = Rounds::new(dir, unit, "review")
        .last()
        .with_context(|| format!("unit {unit} has no review to read the findings of"))?;
    let open: Vec<String> = findings::review(&text)
        .into_iter()
        .filter(|s| !s.findings.is_empty())
        .map(|s| format!("## {}\n\n{}", s.name, s.findings.join("\n\n")))
        .collect();
    let body = if open.is_empty() {
        text.trim().to_string()
    } else {
        open.join("\n\n")
    };
    let is_proven = proof::is_proven(dir, unit);
    let (unproven, accept) = if is_proven {
        let narrowed = if proof::is_narrowed(dir, unit) {
            " The last review proved again only what the change since the one before it could \
             affect, and `accept` proves nothing."
        } else {
            ""
        };
        let accept = format!(
            "- `ns unit run {unit} --decide accept`: ship the change as it is. Its change request is \
             labeled `{}`.{narrowed}\n",
            crate::labels::ACCEPTED_WITH_FINDINGS
        );
        (String::new(), accept)
    } else {
        let left = proof::unproven_list(dir, unit)?.join("\n\n");
        let note = format!(
            "It could not prove these Must requirements either, so `--decide accept` is refused:\n\n\
             {left}\n\n"
        );
        (note, String::new())
    };
    Ok(format!(
        "Review still found the work wanting after its last round, as `[review] max_rounds` \
         counts them, so this unit stops here for a person to decide. These findings are open:\n\n\
         {body}\n\n{unproven}\
         Decide with one of:\n\n{accept}\
         - `ns unit run {unit} --decide build --note \"<what to do>\"`: send it back to `build`, which is \
         told your note with the findings.\n\
         - `ns unit run {unit} --decide close`: close the unit.\n"
    ))
}

#[derive(Clone, Copy)]
pub struct Checked<'a> {
    /// The text of the skill that checks findings, with what holds only for a unit.
    pub told: &'a str,
    pub focus: &'a Focus,
    pub title: &'a str,
    pub body: &'a str,
    pub build: &'a str,
    pub diff: &'a str,
    pub standards: &'a str,
    /// The session leaves something open that no verifier judges.
    pub leaves_open: bool,
}

fn verifiers_look(ctx: &mut Context, prompts: Vec<String>) -> Result<Vec<Reply>> {
    check::sessions_look(ctx, State::Review, Place::Review, Writes::Copy, prompts)
}

/// No verifier is the session that raised the finding.
pub fn findings_verify(
    verifiers: u32,
    failed: &[(Checked, String)],
    mut ask: impl FnMut(Vec<String>) -> Result<Vec<Reply>>,
) -> Result<Vec<String>> {
    let each: Vec<Vec<String>> = failed
        .iter()
        .map(|(_, found)| findings::split(found))
        .collect();
    let prompts: Vec<String> = failed
        .iter()
        .zip(&each)
        .flat_map(|((checked, _), findings)| findings.iter().map(|f| verifier_prompt(checked, f)))
        .collect();
    let votes = votes_collect(prompts.len(), verifiers, |batch| {
        let batch: Option<Vec<String>> = batch.iter().map(|&i| prompts.get(i).cloned()).collect();
        Ok(ask(batch.context("there is no such finding to verify")?)?
            .into_iter()
            .map(|reply| {
                if reply.success {
                    vote_parse(&reply.text)
                } else {
                    Vote::Unanswered
                }
            })
            .collect())
    })?;
    let mut votes = votes.into_iter();
    Ok(failed
        .iter()
        .zip(&each)
        .map(|((checked, found), findings)| {
            let votes: Vec<Vec<Vote>> = votes.by_ref().take(findings.len()).collect();
            let text = verified(found, &votes);
            // What may raise another finding is asked about first, see [`raising_ask`].
            if checked.leaves_open || !findings::unread(found).is_empty() {
                text
            } else {
                unconfirmed_passed(text, &votes)
            }
        })
        .collect())
}

/// `ask` is given the finding of each verifier to run, by its index, and returns their votes in
/// that order.
fn votes_collect(
    findings: usize,
    verifiers: u32,
    mut ask: impl FnMut(&[usize]) -> Result<Vec<Vote>>,
) -> Result<Vec<Vec<Vote>>> {
    let mut votes = vec![Vec::new(); findings];
    loop {
        let next: Vec<i64> = votes.iter().map(|v| verifiers_next(v, verifiers)).collect();
        let batch: Vec<usize> = next
            .iter()
            .enumerate()
            .flat_map(|(i, more)| (0..*more).map(move |_| i))
            .collect();
        if batch.is_empty() {
            return Ok(votes);
        }
        let mut given = ask(&batch)?.into_iter();
        for (votes, more) in votes.iter_mut().zip(next) {
            votes.extend((0..more).map_while(|_| given.next()));
        }
    }
}

/// The fewest more that can settle the finding, whatever the others would answer.
fn verifiers_next(votes: &[Vote], verifiers: u32) -> i64 {
    let left = i64::from(verifiers).saturating_sub_unsigned(votes.len() as u64);
    let Lead { evidence, opinion } = Lead::of(votes);
    let confirms = |evidence: i64| Lead { evidence, opinion }.confirms();
    let is_settled = |lead: i64, left: i64| {
        confirms(lead.saturating_sub(left)) == confirms(lead.saturating_add(left))
    };
    (0..left)
        .find(|more| {
            [
                evidence.saturating_add(*more),
                evidence.saturating_sub(*more),
            ]
            .iter()
            .any(|lead| is_settled(*lead, left.saturating_sub(*more)))
        })
        .unwrap_or(left)
}

/// [`vote_parse`] reads the lines this asks for.
pub const VERIFIER_ANSWER: &str =
    "End with two lines: `REASON: <one sentence>`, then exactly `CONFIRMED` or `NOT CONFIRMED`.";

fn verifier_prompt(checked: &Checked, finding: &str) -> String {
    format!(
        "{}\n\n# The finding, from the {} session\n\n{finding}\n\n\
         # The unit\n\n## {}\n\n{}\n\n# The build summary\n\n{}\n\n# The change\n\n{}\n\n\
         # The coding standards\n\n{}",
        checked.told.trim_end(),
        checked.focus.name,
        checked.title,
        checked.body,
        checked.build,
        checked.diff,
        checked.standards
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    Run,
    Trace,
    None,
    Unreadable,
}

impl std::fmt::Display for Evidence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Evidence::Run => "by a run",
            Evidence::Trace => "by a trace",
            Evidence::None => "with no evidence",
            Evidence::Unreadable => "with no evidence line",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Vote {
    Confirmed(Evidence, String),
    NotConfirmed(Evidence, String),
    Unanswered,
}

impl Vote {
    fn confirms(&self) -> bool {
        match self {
            Vote::Confirmed(..) | Vote::Unanswered => true,
            Vote::NotConfirmed(..) => false,
        }
    }

    /// What cannot be read never lets a review pass more easily than what it may have said.
    fn has_evidence(&self) -> bool {
        match self {
            Vote::Confirmed(evidence, _) | Vote::NotConfirmed(evidence, _) => match evidence {
                Evidence::Run | Evidence::Trace => true,
                Evidence::None => false,
                Evidence::Unreadable => self.confirms(),
            },
            Vote::Unanswered => true,
        }
    }
}

impl std::fmt::Display for Vote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Vote::Confirmed(evidence, reason) => write!(f, "confirmed {evidence}, {reason}"),
            Vote::NotConfirmed(evidence, reason) => write!(f, "not confirmed {evidence}, {reason}"),
            Vote::Unanswered => write!(f, "no answer, so it counts as confirmed with evidence"),
        }
    }
}

pub fn vote_parse(reply: &str) -> Vote {
    let vote = match reply
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .map(str::trim)
    {
        Some("CONFIRMED") => Vote::Confirmed,
        Some("NOT CONFIRMED") => Vote::NotConfirmed,
        _ => return Vote::Unanswered,
    };
    let said = |label: &str| {
        reply
            .lines()
            .rev()
            .find_map(|l| l.trim().strip_prefix(label))
            .map(str::trim)
    };
    let evidence = match said("EVIDENCE:") {
        Some("RUN") => Evidence::Run,
        Some("TRACE") => Evidence::Trace,
        Some("NONE") => Evidence::None,
        _ => Evidence::Unreadable,
    };
    let reason = said("REASON:")
        .map(|r| r.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| "no reason given".to_string());
    vote(evidence, reason)
}

/// By how many the verifiers that confirm a finding outnumber those that do not.
struct Lead {
    evidence: i64,
    opinion: i64,
}

impl Lead {
    fn of(votes: &[Vote]) -> Lead {
        let lead = |has_evidence: bool| {
            let counted = votes.iter().filter(|v| v.has_evidence() == has_evidence);
            counted.map(|v| if v.confirms() { 1 } else { -1 }).sum()
        };
        Lead {
            evidence: lead(true),
            opinion: lead(false),
        }
    }

    fn confirms(&self) -> bool {
        self.evidence > 0 || (self.evidence == 0 && self.opinion > 0)
    }
}

fn verified(found: &str, votes: &[Vec<Vote>]) -> String {
    let mut marks = Vec::new();
    for each in votes {
        let yes = each.iter().filter(|v| v.confirms()).count();
        let confirmed = Lead::of(each).confirms();
        let said: Vec<String> = each.iter().map(Vote::to_string).collect();
        marks.push(findings::verification_line(confirmed, yes, &said));
    }
    findings::mark(found, &marks)
}

fn unconfirmed_passed(text: String, votes: &[Vec<Vote>]) -> String {
    let any = votes.iter().any(|each| Lead::of(each).confirms());
    if votes.is_empty() || any || verdict::parse(&text) != Some(Verdict::Fail) {
        return text;
    }
    passed_unconfirmed(&text)
}

fn passed_unconfirmed(text: &str) -> String {
    verdict_replace(
        text,
        "No finding of this session was confirmed, so it passes.",
        PASS_LINE,
    )
}

/// An earlier finding still open counts as any other, for its section holds it in full.
fn summary_fixable<'a>(kept: &[Section<'a>]) -> Option<Vec<Raised<'a>>> {
    let mut raised = Vec::new();
    for section in kept {
        match verdict::parse(&section.text) {
            Some(Verdict::Pass) => continue,
            Some(Verdict::Fail) => {}
            Some(Verdict::Inconclusive | Verdict::Error) | None => return None,
        }
        let findings = findings::standing(&section.text);
        if findings.is_empty() || !findings.iter().all(|f| findings::summary_only(f)) {
            return None;
        }
        raised.push(Raised {
            focus: section.focus,
            findings,
        });
    }
    (!raised.is_empty()).then_some(raised)
}

const HEAD_FILE: &str = "review.head";

const BASE_FILE: &str = "review.base";

#[derive(Clone, Copy)]
struct Seen<'a> {
    head: &'a str,
    base: &'a str,
}

impl Seen<'_> {
    fn keep(self, dir: &std::path::Path, id: &str) -> Result<()> {
        artifact::write(dir, id, HEAD_FILE, self.head)?;
        artifact::write(dir, id, BASE_FILE, self.base)?;
        Ok(())
    }
}

/// `None` when the review is to read the whole change, as when the head is no longer on the base
/// the last review saw, for the diff would then hold everything merged in between.
fn since_read(
    ctx: &Context,
    dir: &std::path::Path,
    id: &str,
    round: usize,
    base: &str,
) -> Option<String> {
    if round == 1 {
        return None;
    }
    let seen = artifact::read(dir, id, HEAD_FILE).ok()?;
    // A review that kept no base is not known to be on this one.
    if artifact::read(dir, id, BASE_FILE).map_or(true, |kept| kept.trim() != base) {
        return None;
    }
    let seen = seen.trim();
    // The rework rewrites the unit's one commit, so `seen` is rarely an ancestor of the head; the
    // diff still reads between any two commits.
    ctx.vcs.change_diff(dir, seen, "HEAD").ok()
}

/// The commit the last review passed, when the code at the head is still the code it passed.
pub(crate) fn passed_unchanged(ctx: &Context, dir: &std::path::Path, id: &str) -> Option<String> {
    let last = Rounds::new(dir, id, "review").last();
    if last.as_deref().and_then(verdict::parse) != Some(Verdict::Pass) {
        return None;
    }
    let seen = artifact::read(dir, id, HEAD_FILE).ok()?;
    let seen = seen.trim();
    let diff = ctx.vcs.change_diff(dir, seen, "HEAD").ok()?;
    (!AREAS.iter().any(|&area| reaches(&diff, area))).then(|| seen.to_string())
}

pub(crate) fn passed_seen(dir: &std::path::Path, id: &str) -> Option<crate::vcs::Before> {
    let last = Rounds::new(dir, id, "review").last()?;
    if verdict::parse(&last) != Some(Verdict::Pass) {
        return None;
    }
    let kept = |file| Some(artifact::read(dir, id, file).ok()?.trim().to_string());
    Some(crate::vcs::Before {
        base: kept(BASE_FILE)?,
        head: kept(HEAD_FILE)?,
    })
}

pub(crate) fn saw(dir: &std::path::Path, id: &str, head: &str) -> bool {
    artifact::read(dir, id, HEAD_FILE).is_ok_and(|seen| seen.trim() == head)
}

/// Called after a clean rebase that left the unit's own change as the review saw it.
pub(crate) fn seen_rebased(
    vcs: &dyn crate::vcs::Vcs,
    dir: &std::path::Path,
    id: &str,
    head: &str,
) -> Result<()> {
    if artifact::read(dir, id, HEAD_FILE).is_ok() {
        Seen {
            head,
            base: &vcs.workspace_base_find(dir)?,
        }
        .keep(dir, id)?;
    }
    Ok(())
}

fn merge(sessions: &[Section], verdict: &Verdict) -> String {
    let mut text = String::new();
    for s in sessions {
        text.push_str(&format!(
            "{SECTION}{}\n\n{}\n\n",
            s.focus.name,
            s.text.trim()
        ));
    }
    text.push_str(verdict.line());
    text.push('\n');
    text
}

fn judged(last: Option<&str>, focus: &Focus) -> bool {
    matches!(
        last.and_then(|text| section(text, focus))
            .and_then(verdict::parse),
        Some(Verdict::Pass | Verdict::Fail | Verdict::Inconclusive)
    )
}

fn kept<'a>(last: Option<&'a str>, since: Option<&str>, focus: &Focus) -> Option<&'a str> {
    let since = since?;
    let section = section(last?, focus)?;
    let passed = verdict::parse(section) == Some(Verdict::Pass);
    (passed && !focus.areas.iter().any(|&area| reaches(since, area))).then_some(section)
}

/// A `.txt` file is left out: it is as often a build file (`CMakeLists.txt`), a dependency list
/// (`requirements.txt`) or test data.
const DOCS: [&str; 4] = ["md", "markdown", "rst", "adoc"];

pub fn is_doc(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| DOCS.contains(&e))
}

fn reaches(diff: &str, area: Area) -> bool {
    let mut files = diff
        .lines()
        .filter_map(|line| line.strip_prefix("diff --git "))
        .flat_map(|names| match names.rsplit_once(" b/") {
            Some((a, b)) => [a, b],
            None => [names, names],
        })
        .peekable();
    if files.peek().is_none() {
        return !diff.trim().is_empty();
    }
    files.any(|file| !is_doc(file) || area.judges_docs())
}

fn section<'a>(text: &'a str, focus: &Focus) -> Option<&'a str> {
    section_named(text, focus.name)
}

fn section_named<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let heading = format!("{SECTION}{name}\n");
    let section = match text.strip_prefix(&heading) {
        Some(section) => section,
        None => text.split_once(&format!("\n{heading}"))?.1,
    };
    // The last section is followed by the review's own verdict line, which is not its.
    let section = match section.split_once(&format!("\n{SECTION}")) {
        Some((own, _)) => own,
        None => section
            .trim_end()
            .rsplit_once('\n')
            .map_or("", |(own, _)| own),
    };
    Some(section.trim())
}

#[derive(Debug)]
pub struct SessionText {
    pub session: String,
    pub text: String,
}

pub fn sections(text: &str) -> Vec<SessionText> {
    text.lines()
        .filter_map(|line| line.strip_prefix(SECTION))
        .filter_map(|session| {
            Some(SessionText {
                session: session.to_string(),
                text: section_named(text, session)?.to_string(),
            })
        })
        .collect()
}

#[derive(Default, Clone, Copy)]
pub struct Earlier<'a> {
    pub findings: Option<&'a str>,
    pub since: Option<&'a str>,
}

const SINCE_RULES: &str = "# Changed since the last review\n\n\
    Review this diff. The change above is for reference. Raise a new Important finding only for a \
    defect this diff introduced: a defect that was already there when the last review read that \
    code is not raised, even in code this diff touches. A Critical finding is raised wherever it \
    is. Do not raise again a finding the previous review marked Fixed or Withdrawn, unless this \
    diff undid the fix. An earlier finding still open stays open.";

pub fn prompt(
    skill: &str,
    focus: &Focus,
    title: &str,
    body: &str,
    build: &str,
    diff: &str,
    earlier: Earlier,
) -> String {
    let previous = earlier
        .findings
        .map(|text| format!("# Findings from the previous review\n\n{text}\n\n"))
        .unwrap_or_default();
    let since = earlier
        .since
        .map(|diff| {
            let diff = if diff.trim().is_empty() {
                "Nothing changed since the last review."
            } else {
                diff
            };
            format!("\n{SINCE_RULES}\n\n{diff}\n")
        })
        .unwrap_or_default();
    format!(
        "{skill}\n\n# Your focus\n\n{}: review only these areas: {}. Leave the others out.\n\n\
         # The unit\n\n## {title}\n\n{body}\n\n# The build summary\n\n{build}\n\n\
         {previous}# The change\n\n{diff}\n{since}",
        focus.name,
        focus
            .areas
            .iter()
            .map(|area| area.name())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(sessions: u32) -> Vec<&'static str> {
        focuses(sessions).iter().map(|f| f.name).collect()
    }

    #[test]
    fn a_review_says_whether_the_change_departs_from_its_plan_or_does_not_say() {
        let prompt = skill::load_for_unit(skill::REVIEW).unwrap();
        assert!(prompt.contains(&format!("**{DEPARTURES}**")));
        for (list, expected) in [
            (
                "**Departures from the plan**\n\n- Slice 2 came first.\n",
                Some(true),
            ),
            (
                "## Departures from the plan\n\n1. None of the slices is there.\n",
                Some(true),
            ),
            ("**Departures from the plan**\n\nNone\n", Some(false)),
            ("**Departures from the plan**: None.\n", Some(false)),
            (
                "- **Departures from the plan:**\n  - None, it follows the order.\n",
                Some(false),
            ),
            (
                "**Departures from the plan**\nNo departures.\n",
                Some(false),
            ),
            (
                "**Departures from the plan**\n\nThere is none.\n",
                Some(false),
            ),
            (
                "**Departures from the plan**\n\nThere are none.\n",
                Some(false),
            ),
            ("**Departures from the plan**\n\n- Nothing.\n", Some(false)),
            (
                "**Departures from the plan**\n\n- Nothing in slice 2 was built.\n",
                Some(true),
            ),
            (
                "**Departures from the plan**\n\nThere is none, but slice 3 was dropped.\n",
                Some(true),
            ),
            (
                "**Departures from the plan**\n\n- Nothing: slice 2 is missing.\n",
                Some(true),
            ),
            ("**Departures from the plan**\n\n", None),
            ("It says nothing of departures from the plan.\n", None),
        ] {
            let text = format!("Read it all.\n\n{list}\nVERDICT: PASS\n");
            assert_eq!(departed(&text), expected, "{list}");
        }
    }

    #[test]
    fn the_sessions_are_shown_the_screenshots_and_the_console_errors_or_nothing() {
        assert_eq!(screenshots_section(&Screenshots::default()), "");
        let shots = Screenshots {
            images: vec![
                std::path::PathBuf::from(".ns/7/screenshots/home.png"),
                std::path::PathBuf::from(".ns/7/screenshots/login.png"),
            ],
            console: Some(std::path::PathBuf::from(".ns/7/screenshots/console.txt")),
        };
        let text = screenshots_section(&shots);
        assert!(text.starts_with("\n# Screenshots\n\n"), "{text}");
        assert!(
            text.contains(
                "Open each image with your tool for reading files, and judge the pages as well as \
                 the diff: a page that renders wrong, lacks what the unit asks for or shows an \
                 error is a finding, with the image as its place."
            ),
            "{text}"
        );
        assert!(
            text.ends_with(
                "\n\n- `.ns/7/screenshots/home.png`\n- `.ns/7/screenshots/login.png`\n\n\
                 Read the browser console's errors, page by page, in \
                 `.ns/7/screenshots/console.txt`.\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn a_clean_rebase_moves_both_the_commit_and_the_base_the_last_review_saw() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .current_dir(dir)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "base"]);
        let base = git(&["rev-parse", "HEAD"]);
        git(&["commit", "-q", "--allow-empty", "-m", "unit"]);
        let head = git(&["rev-parse", "HEAD"]);
        let vcs = crate::vcs::get();
        vcs.workspace_base_set(dir, &base).unwrap();
        artifact::write(dir, "7", HEAD_FILE, "old").unwrap();

        seen_rebased(vcs.as_ref(), dir, "7", &head).unwrap();

        assert_eq!(artifact::read(dir, "7", HEAD_FILE).unwrap(), head);
        assert_eq!(artifact::read(dir, "7", BASE_FILE).unwrap(), base);
    }

    #[test]
    fn a_review_reports_the_merged_verdict_the_findings_and_each_sessions_verdict() {
        let found = "- a.rs:1\n- Fix level: code\n- Durable fix: a type\n\n- b.rs:2\n- Fix level: prose\nVERDICT: FAIL";
        let kept = [
            said(&GROUPS[0], &[found], ""),
            said(&GROUPS[1], &["fine\nVERDICT: PASS"], ""),
            said(&GROUPS[2], &["fine\nVERDICT: PASS"], ""),
        ];
        let text = merge(&kept, &Verdict::Fail);
        let facts = facts(&kept, &text, std::path::Path::new("/w/.ns/7/review-1.md"));
        assert_eq!(
            {
                let mut event = serde_json::json!({});
                facts.onto(&mut event);
                event
            },
            serde_json::json!({
                "verdict": "FAIL",
                "findings": 2,
                "not_confirmed": 0,
                "artifact": "/w/.ns/7/review-1.md",
                "sessions": [
                    {"name": "Behavior", "verdict": "FAIL"},
                    {"name": "Requirements and tests", "verdict": "PASS"},
                    {"name": "Maintainability", "verdict": "PASS"},
                ],
            })
        );
    }

    fn proof(verdict: Verdict, is_second_inconclusive: bool) -> Proof {
        Proof {
            verdict,
            text: String::new(),
            is_second_inconclusive,
            outstanding: Vec::new(),
        }
    }

    #[test]
    fn a_review_whose_findings_stand_in_its_last_round_stops_for_a_person() {
        use Verdict::*;
        let proven = proof(Pass, false);
        assert!(matches!(outcome(&Pass, &proven, 5, 5), Outcome::Pass));
        assert!(matches!(outcome(&Fail, &proven, 4, 5), Outcome::Fail));
        assert!(matches!(outcome(&Fail, &proven, 5, 5), Outcome::MaxRounds));
        // A person sent it back to `build` after the last round: each round after it stops again.
        assert!(matches!(outcome(&Fail, &proven, 6, 5), Outcome::MaxRounds));
        assert!(matches!(outcome(&Fail, &proven, 1, 1), Outcome::MaxRounds));
    }

    #[test]
    fn a_requirement_that_failed_goes_to_build_whatever_the_findings_and_the_round() {
        use Verdict::*;
        for found in [Pass, Fail] {
            for round in [1, 5, 6] {
                assert!(matches!(
                    outcome(&found, &proof(Fail, false), round, 5),
                    Outcome::Unmet
                ));
            }
        }
    }

    #[test]
    fn a_must_nobody_could_prove_never_ships_and_stops_the_unit_the_second_time_in_a_row() {
        use Verdict::*;
        let first = proof(Inconclusive, false);
        let second = proof(Inconclusive, true);
        assert!(matches!(
            outcome(&Pass, &first, 1, 5),
            Outcome::Inconclusive
        ));
        assert!(matches!(outcome(&Pass, &second, 1, 5), Outcome::Unprovable));
        // Findings can be fixed, so the build has them first.
        assert!(matches!(outcome(&Fail, &second, 1, 5), Outcome::Fail));
        assert!(matches!(outcome(&Fail, &first, 5, 5), Outcome::MaxRounds));
    }

    #[test]
    fn a_session_that_ends_in_error_has_no_verdict_in_its_entry() {
        let kept = [said(&GROUPS[0], &["broke"], "VERDICT: ERROR")];
        let facts = facts(
            &kept,
            "VERDICT: FAIL",
            std::path::Path::new("/w/.ns/7/review-1.md"),
        );
        let mut event = serde_json::json!({});
        facts.onto(&mut event);
        assert_eq!(event["sessions"], serde_json::json!([{"name": "Behavior"}]));
    }

    #[test]
    fn one_session_has_every_area_three_have_groups_and_six_have_one_each() {
        assert_eq!(focuses(1)[0].areas, AREAS);
        assert_eq!(
            names(3),
            ["Behavior", "Requirements and tests", "Maintainability"]
        );
        assert_eq!(focuses(3)[0].areas, [Area::Correctness, Area::Security]);
        assert_eq!(focuses(3)[1].areas, [Area::Spec, Area::Tests]);
        assert_eq!(
            focuses(3)[2].areas,
            [Area::Architecture, Area::DocsAndComments]
        );
        assert_eq!(focuses(6).len(), 6);
        let each: Vec<_> = focuses(6).iter().flat_map(|f| f.areas.to_vec()).collect();
        assert_eq!(each, AREAS);
        assert!(focuses(6).iter().all(|f| f.areas.len() == 1));
    }

    #[test]
    fn the_prompt_names_the_focus_and_only_the_focus() {
        let got = prompt(
            "SKILL",
            &GROUPS[0],
            "T",
            "B",
            "built",
            "diff",
            Earlier::default(),
        );
        assert_eq!(
            got,
            "SKILL\n\n# Your focus\n\nBehavior: review only these areas: correctness, security. \
             Leave the others out.\n\n# The unit\n\n## T\n\nB\n\n# The build summary\n\nbuilt\n\n\
             # The change\n\ndiff\n"
        );
        let got = prompt(
            "S",
            &EACH[5],
            "T",
            "B",
            "b",
            "d",
            Earlier {
                findings: Some("old\nVERDICT: FAIL"),
                since: None,
            },
        );
        assert!(got.contains("Docs and comments: review only these areas: docs and comments."));
        assert!(got
            .contains("# Findings from the previous review\n\nold\nVERDICT: FAIL\n\n# The change"));
    }

    #[test]
    fn a_later_review_is_given_the_diff_since_the_last_one_and_the_rule_for_code_it_leaves_out() {
        let first = prompt("S", &ALL[0], "T", "B", "b", "WHOLE", Earlier::default());
        assert!(!first.contains("Changed since the last review"));
        let later = prompt(
            "S",
            &ALL[0],
            "T",
            "B",
            "b",
            "WHOLE",
            Earlier {
                since: Some("SINCE"),
                ..Earlier::default()
            },
        );
        assert!(later.contains("# The change\n\nWHOLE\n\n# Changed since the last review\n\n"));
        assert!(later.ends_with("\nSINCE\n"));
        assert!(later.contains("Review this diff."));
        assert!(
            later.contains("Raise a new Important finding only for a defect this diff introduced")
        );
        assert!(later.contains(
            "a defect that was already there when the last review read that code is not raised, \
             even in code this diff touches"
        ));
        assert!(later.contains("A Critical finding is raised wherever it is."));
        assert!(later.contains(
            "Do not raise again a finding the previous review marked Fixed or Withdrawn, unless \
             this diff undid the fix."
        ));
    }

    #[test]
    fn a_later_review_with_an_empty_diff_says_nothing_changed() {
        let got = prompt(
            "S",
            &ALL[0],
            "T",
            "B",
            "b",
            "WHOLE",
            Earlier {
                since: Some(""),
                ..Earlier::default()
            },
        );
        assert!(got.ends_with("\nNothing changed since the last review.\n"));
    }

    #[test]
    fn the_skill_asks_for_one_finding_per_class() {
        let skill = crate::skill::load_for_unit(crate::skill::REVIEW).unwrap();
        assert!(skill.contains("report one finding that names the class and lists every instance"));
    }

    const CODE_EDIT: &str = "diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n\
        --- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-let a = 1;\n+let a = 2;\n";
    const DOC_EDIT: &str = "diff --git a/README.md b/README.md\nindex 1..2 100644\n\
        --- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-old\n+new\n";
    fn edit_of(file: &str) -> String {
        format!(
            "diff --git a/{file} b/{file}\nindex 1..2 100644\n--- a/{file}\n+++ b/{file}\n\
             @@ -1 +1 @@\n-old\n+new\n"
        )
    }

    fn reached_by(diff: &str) -> Vec<&'static str> {
        AREAS
            .into_iter()
            .filter(|&area| reaches(diff, area))
            .map(Area::name)
            .collect()
    }

    const EVERY_AREA: [&str; 6] = [
        "correctness",
        "security",
        "spec",
        "tests",
        "architecture",
        "docs and comments",
    ];

    #[test]
    fn a_change_to_code_reaches_every_area() {
        assert_eq!(reached_by(CODE_EDIT), EVERY_AREA);
    }

    #[test]
    fn a_change_to_a_doc_reaches_spec_and_docs_only() {
        assert_eq!(reached_by(DOC_EDIT), ["spec", "docs and comments"]);
        let added = "diff --git a/docs/b.md b/docs/b.md\nnew file mode 100644\n";
        assert_eq!(reached_by(added), ["spec", "docs and comments"]);
    }

    #[test]
    fn a_change_to_a_build_file_or_test_data_reaches_every_area() {
        for file in ["CMakeLists.txt", "requirements.txt", "tests/vectors.txt"] {
            assert_eq!(reached_by(&edit_of(file)), EVERY_AREA, "{file}");
        }
    }

    #[test]
    fn a_diff_of_a_doc_and_code_reaches_every_area() {
        let diff = format!("{DOC_EDIT}{CODE_EDIT}");
        assert_eq!(reached_by(&diff), EVERY_AREA);
    }

    #[test]
    fn a_rename_from_code_to_a_doc_reaches_every_area() {
        let diff = "diff --git a/src/a.rs b/docs/a.md\nsimilarity index 100%\n\
            rename from src/a.rs\nrename to docs/a.md\n";
        assert_eq!(reached_by(diff), EVERY_AREA);
    }

    #[test]
    fn a_rename_between_docs_reaches_spec_and_docs_only() {
        let diff = "diff --git a/docs/a.md b/docs/b.rst\nsimilarity index 100%\n\
            rename from docs/a.md\nrename to docs/b.rst\n";
        assert_eq!(reached_by(diff), ["spec", "docs and comments"]);
    }

    #[test]
    fn a_changed_binary_file_reaches_every_area() {
        let diff = "diff --git a/logo.png b/logo.png\nindex 1..2 100644\n\
            Binary files a/logo.png and b/logo.png differ\n";
        assert_eq!(reached_by(diff), EVERY_AREA);
    }

    #[test]
    fn a_diff_it_cannot_read_reaches_every_area() {
        let coloured = "\x1b[1mdiff --git a/README.md b/README.md\x1b[m\n\
            \x1b[31m-old\x1b[m\n\x1b[32m+new\x1b[m\n";
        assert_eq!(reached_by(coloured), EVERY_AREA);
    }

    #[test]
    fn an_empty_diff_reaches_nothing() {
        assert!(reached_by("").is_empty());
        assert!(reached_by("\n").is_empty());
    }

    #[test]
    fn a_session_that_passed_and_is_not_reached_keeps_its_pass() {
        let last = merge(
            &[
                Section {
                    focus: &EACH[0],
                    text: found("hole\nVERDICT: FAIL\n"),
                },
                Section {
                    focus: &EACH[1],
                    text: found("safe\nVERDICT: PASS\n"),
                },
                Section {
                    focus: &EACH[2],
                    text: found("met\nVERDICT: PASS\n"),
                },
            ],
            &Verdict::Fail,
        );
        let last = Some(last.as_str());
        assert_eq!(
            kept(last, Some(DOC_EDIT), &EACH[1]),
            Some("safe\nVERDICT: PASS")
        );
        assert_eq!(kept(last, Some(DOC_EDIT), &EACH[2]), None);
        assert_eq!(kept(last, Some(CODE_EDIT), &EACH[1]), None);
        assert_eq!(kept(last, Some(""), &EACH[0]), None);
        assert_eq!(kept(last, Some(""), &EACH[2]), Some("met\nVERDICT: PASS"));
    }

    #[test]
    fn only_a_session_that_judged_the_change_last_review_is_given_the_diff_since() {
        let last = merge(
            &[
                Section {
                    focus: &GROUPS[0],
                    text: found("broke\nVERDICT: ERROR\n"),
                },
                Section {
                    focus: &GROUPS[1],
                    text: found("bad\nVERDICT: FAIL\n"),
                },
                Section {
                    focus: &GROUPS[2],
                    text: found("hm\nVERDICT: INCONCLUSIVE\n"),
                },
            ],
            &Verdict::Fail,
        );
        assert!(!judged(Some(&last), &GROUPS[0]));
        assert!(judged(Some(&last), &GROUPS[1]));
        assert!(judged(Some(&last), &GROUPS[2]));
        assert!(!judged(Some(&last), &EACH[0]));
        assert!(!judged(None, &GROUPS[1]));
        let passed = merge(
            &[Section {
                focus: &GROUPS[0],
                text: found("fine\nVERDICT: PASS\n"),
            }],
            &Verdict::Pass,
        );
        assert!(judged(Some(&passed), &GROUPS[0]));
    }

    #[test]
    fn every_session_runs_without_a_diff_since_the_last_review_or_its_section() {
        let last = merge(
            &[Section {
                focus: &GROUPS[2],
                text: found("tidy\nVERDICT: PASS\n"),
            }],
            &Verdict::Pass,
        );
        assert_eq!(kept(Some(&last), None, &GROUPS[2]), None);
        assert_eq!(kept(None, Some(""), &GROUPS[2]), None);
        assert_eq!(kept(Some(&last), Some(""), &EACH[4]), None);
        assert_eq!(
            kept(Some(&last), Some(""), &GROUPS[2]),
            Some("tidy\nVERDICT: PASS")
        );
    }

    fn found(text: &str) -> String {
        text.to_string()
    }

    #[test]
    fn the_kept_review_has_a_section_per_session_and_ends_in_the_verdict() {
        let a = Section {
            focus: &GROUPS[0],
            text: found("all good\nVERDICT: PASS\n"),
        };
        let b = Section {
            focus: &GROUPS[1],
            text: found("bad\nVERDICT: FAIL\n"),
        };
        assert_eq!(
            merge(&[a.clone(), b.clone()], &Verdict::Fail),
            "# Review session: Behavior\n\nall good\nVERDICT: PASS\n\n\
             # Review session: Requirements and tests\n\nbad\nVERDICT: FAIL\n\nVERDICT: FAIL\n"
        );
        assert_eq!(
            merge(&[a], &Verdict::Pass),
            "# Review session: Behavior\n\nall good\nVERDICT: PASS\n\nVERDICT: PASS\n"
        );
    }

    fn first_round(sections: &[(&'static Focus, &str)]) -> String {
        let kept: Vec<Section> = sections
            .iter()
            .map(|&(focus, text)| Section {
                focus,
                text: found(text),
            })
            .collect();
        merge(&kept, &Verdict::Fail)
    }

    fn previous_read(text: &str, round: usize) -> Previous {
        Previous::read(text, Names::new(round, text.to_string()))
    }

    fn asked_of(text: &str, round: usize, focuses: &[Focus]) -> Vec<Vec<String>> {
        previous_read(text, round)
            .shared_out(focuses)
            .iter()
            .map(|asked| asked.iter().map(|open| open.name.clone()).collect())
            .collect()
    }

    fn shown(text: &str, focuses: &[Focus], i: usize) -> Option<String> {
        let previous = previous_read(text, 1);
        previous.shown(&focuses[i], &previous.shared_out(focuses)[i])
    }

    const LEAK: &str = "- `a.rs:3` leak\n- Fix level: code";
    const RACE: &str = "- `b.rs:9` race\n- Fix level: code";

    #[test]
    fn a_session_is_shown_its_own_findings_with_their_names_and_asked_for_a_status_of_each() {
        let text = first_round(&[
            (&GROUPS[0], &format!("{LEAK}\n\n{RACE}\n\nVERDICT: FAIL")),
            (&GROUPS[1], "fine\nVERDICT: PASS"),
            (&GROUPS[2], &format!("{RACE}\n\nVERDICT: INCONCLUSIVE")),
        ]);
        assert_eq!(
            asked_of(&text, 1, &GROUPS),
            [vec!["F1-shs", "F1-mgt"], vec![], vec!["F1-tdd"]]
        );
        assert_eq!(
            shown(&text, &GROUPS, 0).unwrap(),
            format!(
                "{LEAK}\n- Finding name: F1-shs\n\n{RACE}\n- Finding name: F1-mgt\n\nVERDICT: FAIL\n\n\
                 {STATUS_RULES}\n\n- `F1-shs`\n- `F1-mgt`"
            )
        );
        assert_eq!(shown(&text, &GROUPS, 1), None);
    }

    #[test]
    fn a_failed_session_with_no_finding_that_can_be_read_is_asked_about_all_it_said() {
        let text = first_round(&[(&GROUPS[0], "hole\nVERDICT: FAIL")]);
        assert_eq!(
            shown(&text, &GROUPS, 0).unwrap(),
            format!(
                "hole\nVERDICT: FAIL\n\n{STATUS_RULES}\n\n\
                 - `F1-shs`: all that the review above leaves open and gives no name"
            )
        );
        assert!(previous_read("no sections\nVERDICT: FAIL\n", 1)
            .open
            .is_empty());
    }

    #[test]
    fn one_session_answers_for_a_finding_of_a_session_that_does_not_run() {
        let text = first_round(&[
            (&GROUPS[0], &format!("{LEAK}\n\nVERDICT: FAIL")),
            (&GROUPS[2], "hm\nVERDICT: FAIL"),
        ]);
        assert_eq!(
            asked_of(&text, 1, &EACH),
            [
                vec!["F1-shs"],
                vec![],
                vec![],
                vec![],
                vec!["F1-mgt"],
                vec![]
            ]
        );
        assert!(shown(&text, &EACH, 0)
            .unwrap()
            .starts_with(&format!("{LEAK}\n- Finding name: F1-shs\n\nGive each")));
        assert!(shown(&text, &EACH, 4).unwrap().contains("\n> hm\n"));
        let whole = first_round(&[(&ALL[0], &format!("{LEAK}\n\nVERDICT: FAIL"))]);
        assert_eq!(
            asked_of(&whole, 1, &GROUPS),
            [vec!["F1-shs"], vec![], vec![]]
        );
    }

    #[test]
    fn a_review_kept_before_there_were_names_is_asked_about_what_it_left_open_in_words() {
        let text = first_round(&[(
            &GROUPS[0],
            &format!("**Finding 1: Still open.** Half.\n\n{RACE}\n\nVERDICT: FAIL"),
        )]);
        assert_eq!(asked_of(&text, 2, &GROUPS)[0], ["F2-xpc", "F2-kbx"]);
        // An older `ns` passed a session that left a finding open.
        let passed = first_round(&[
            (
                &GROUPS[0],
                &format!("**Finding 1: Still open.**\n\n{RACE}\n\nVERDICT: PASS"),
            ),
            (&GROUPS[1], "hole\nVERDICT: FAIL"),
        ]);
        assert_eq!(
            asked_of(&passed, 2, &GROUPS),
            [vec!["F2-kbx"], vec!["F2-kwj"], vec![]]
        );
        // No earlier finding can be open in a first review.
        assert_eq!(asked_of(&passed, 1, &GROUPS)[0], Vec::<String>::new());
        // The same names when the review goes wrong and is run again.
        assert_eq!(asked_of(&text, 2, &GROUPS), asked_of(&text, 2, &GROUPS));
    }

    /// `told` is what the session says when it is asked again.
    fn next(text: &str, round: usize, reply: &str, told: &str) -> String {
        let previous = previous_read(text, round.strict_sub(1));
        let asked = &previous.shared_out(&ALL)[0];
        let answered = settle(findings::own_lines_removed(reply), told, asked);
        let mut kept = [Section {
            focus: &ALL[0],
            text: answered.kept(),
        }];
        names_give(&mut kept, round, text);
        merge(&kept, &Verdict::Fail)
    }

    #[test]
    fn a_finding_keeps_its_name_over_every_round_until_it_is_settled() {
        let first = first_round(&[(&ALL[0], &format!("{LEAK}\n\n{RACE}\n\nVERDICT: FAIL"))]);
        // The order of the lines and a list of the session's own say nothing.
        let second = next(
            &first,
            2,
            &format!("1. The race\nF1-mgt: Still open\nHalf.\n\n2. The leak\nF1-shs: Fixed\n\n{LEAK}\n\nVERDICT: FAIL"),
            "",
        );
        assert_eq!(asked_of(&second, 2, &ALL), [["F1-mgt", "F2-xpc"]]);
        let open = previous_read(&second, 2).open;
        assert_eq!(open[0].text, format!("{RACE}\n- Finding name: F1-mgt"));
        let third = next(
            &second,
            3,
            "F1-mgt: Still open\nF2-xpc: Withdrawn\nVERDICT: FAIL",
            "",
        );
        assert_eq!(asked_of(&third, 3, &ALL), [["F1-mgt"]]);
        assert_eq!(previous_read(&third, 3).open[0].text, open[0].text);
        let fourth = next(&third, 4, "F1-mgt: Fixed\nVERDICT: PASS", "");
        assert!(fourth.contains("- Finding status: F1-mgt Fixed\n"));
        assert!(previous_read(&fourth, 4).open.is_empty());
    }

    #[test]
    fn what_a_failed_session_said_stays_one_finding_while_it_is_open() {
        let first = first_round(&[(
            &ALL[0],
            "## Mine\n\n1. **Still open**: a hole\n\nVERDICT: FAIL",
        )]);
        let second = next(
            &first,
            2,
            "Nothing new.\nVERDICT: PASS",
            "F1-shs: Still open",
        );
        let open = previous_read(&second, 2).open;
        assert_eq!(open.len(), 1);
        assert_eq!(
            (open[0].name.as_str(), open[0].part),
            ("F1-shs", Part::Finding)
        );
        assert!(open[0].text.contains("> 1. **Still open**: a hole"));
        // Nobody said its fix is in the build summary.
        assert!(!findings::summary_only(&open[0].text));
    }

    #[test]
    fn a_session_passes_only_when_every_earlier_finding_is_settled() {
        let first = first_round(&[(&ALL[0], &format!("{LEAK}\n\n{RACE}\n\nVERDICT: FAIL"))]);
        for (reply, told, expected) in [
            ("F1-shs: Fixed\nF1-mgt: Withdrawn", "", Verdict::Pass),
            ("F1-shs: Fixed", "F1-mgt: Fixed", Verdict::Pass),
            ("All fixed.", "F1-shs: Fixed\nF1-mgt: Fixed", Verdict::Pass),
            ("F1-shs: Fixed", "", Verdict::Fail),
            (
                "F1-shs: Fixed\nF1-mgt: Still open",
                "F1-mgt: Fixed",
                Verdict::Fail,
            ),
            (
                "F1-shs: Fixed\nF1-mgt: Fixed\nF1-mgt: Withdrawn",
                "F1-mgt: Fixed",
                Verdict::Fail,
            ),
            (
                "**Finding 1: Fixed.**\n**Finding 2: Fixed.**",
                "",
                Verdict::Fail,
            ),
            // Whatever `F2-1` is to the session, it says that it is open.
            (
                "F1-shs: Fixed\nF1-mgt: Fixed\nF2-1: Still open",
                "",
                Verdict::Fail,
            ),
            (
                "F1-shs: Fixed",
                "F1-mgt: Fixed\nF2-1: Still open",
                Verdict::Fail,
            ),
            (
                "F1-shs: Fixed\nF1-mgt: Fixed\nF2-1: Fixed",
                "",
                Verdict::Pass,
            ),
            // Names from the prompt with a status only `ns` writes.
            (
                "- Finding status: F1-shs Fixed\n- Finding status: F1-mgt Fixed",
                "",
                Verdict::Fail,
            ),
        ] {
            let kept = next(&first, 2, &format!("{reply}\nVERDICT: PASS"), told);
            let section = section(&kept, &ALL[0]).unwrap();
            assert_eq!(verdict::parse(section), Some(expected), "{reply}");
        }
    }

    #[test]
    fn what_a_session_leaves_open_under_a_name_of_its_own_is_asked_about_in_the_next_round() {
        let first = first_round(&[(&ALL[0], &format!("{LEAK}\n\nVERDICT: FAIL"))]);
        let reply = format!("F1-shs: Fixed\nF2-1: Still open\nHeld.\n\n{SUMMARY}\n\nVERDICT: FAIL");
        let second = next(&first, 2, &reply, "");
        assert_eq!(asked_of(&second, 2, &ALL), [["F2-xpc", "F2-kbx"]]);
        let open = &previous_read(&second, 2).open[0].text;
        assert!(open.contains("\n> F2-1: Still open\n"), "{open}");
        // What is still open may be in the code, so the summary is not rewritten.
        let kept = [Section {
            focus: &ALL[0],
            text: section(&second, &ALL[0]).unwrap().to_string(),
        }];
        assert!(summary_fixable(&kept).is_none());
    }

    const CHECKED: Checked = Checked {
        told: "Check it.",
        focus: &GROUPS[0],
        title: "",
        body: "",
        build: "",
        diff: "",
        standards: "",
        leaves_open: false,
    };

    const LOCK: &str = "### 1. lock\nHeld.";
    const GUESS: &str = "### 2. guess\n- `b.rs:9` it\n- Fix level: none";

    #[test]
    fn a_session_is_asked_only_when_the_answer_can_change_how_the_review_ends() {
        let marked = |said: &str, confirmed: bool| {
            format!("{said}\n{}", findings::verification_line(confirmed, 0, &[]))
        };
        let guess = marked(GUESS, false);
        let real = marked("### 3. real\n- Fix level: code", true);
        let summary = "### 3. text\n- Fix level: prose\n- Fix in: summary";
        let in_code = "- Fix level: code";
        for (said, still_open, expected) in [
            (format!("{LOCK}\n\n{guess}"), vec![], true),
            (format!("{LOCK}\n\n{summary}"), vec![], true),
            (format!("{LOCK}\n\n{guess}"), vec![summary], true),
            (format!("{LOCK}\n\n{guess}"), vec![in_code], false),
            (format!("{LOCK}\n\n{guess}\n\n{real}"), vec![], false),
            (LOCK.to_string(), vec![], false),
            (format!("# Review\n\n{guess}"), vec![], false),
        ] {
            let ask = raising_ask(&format!("{said}\n\nVERDICT: FAIL\n"), "told", &still_open);
            assert_eq!(ask.is_some(), expected, "{said}");
            if let Some(ask) = ask {
                assert!(ask.contains("\n\n> ### 1. lock\n> Held.\n\n"), "{ask}");
                assert!(ask.ends_with("\n\ntold\n"), "{ask}");
            }
        }
    }

    #[test]
    fn a_session_passes_when_its_answer_leaves_no_finding_that_nobody_rejected() {
        let guess = format!("{GUESS}\n{}", findings::verification_line(false, 0, &[]));
        let read = |answer: &str| {
            let said = format!("{LOCK}\n\n{guess}\n\nVERDICT: FAIL\n");
            let (text, left) = raising_read(1, CHECKED, said, answer, |prompts| {
                assert_eq!(prompts.len(), 1, "{answer}");
                Ok(prompts.iter().map(|_| rejects()).collect())
            })
            .unwrap();
            (verdict::parse(&text).unwrap(), left)
        };
        for answer in [
            "None",
            "**None.**\n\nVERDICT: FAIL",
            "None, those were remarks.",
            "None\n\nThose lines are a heading and a summary.",
            "```\nNone\n```",
            // Findings, whatever it says before them. The first names two places.
            "- `a.rs:3` lock\n- `a.rs:7` lock\n- Fix level: code",
            "None.\n\n### 1. lock\nHeld.\n- Fix level: code",
        ] {
            assert_eq!(read(answer), (Verdict::Pass, Vec::new()), "{answer}");
        }
        for answer in [
            "",
            "Those lines raise nothing.",
            "None\n- the lock stays held",
            "None\n### 1. lock",
            "### 1. lock\n- Fix level: code\n\n### 3. leak\nIt leaks.",
        ] {
            let (verdict, left) = read(answer);
            assert_eq!(verdict, Verdict::Fail, "{answer}");
            assert_eq!(left[..2], ["### 1. lock", "Held."], "{answer}");
        }
    }

    fn rejects() -> Reply {
        Reply {
            text: "REASON: no\nNOT CONFIRMED".into(),
            success: true,
            session: None,
            transcript: Vec::new(),
            earlier: Vec::new(),
            model: crate::harness::KeptModel::Asked,
        }
    }

    #[test]
    fn a_review_that_passed_leaves_nothing_open() {
        let text = first_round(&[(&GROUPS[0], &format!("{LEAK}\n\nVERDICT: PASS"))]);
        assert!(previous_read(&text, 1).open.is_empty());
    }

    #[test]
    fn a_session_that_ended_in_error_still_has_the_earlier_findings_it_was_asked_about() {
        let first = first_round(&[(&ALL[0], &format!("{LEAK}\n\nVERDICT: FAIL"))]);
        let second = next(&first, 2, &format!("{RACE}\n\nVERDICT: ERROR"), "");
        assert_eq!(asked_of(&second, 2, &ALL), [["F1-shs"]]);
        let previous = previous_read(&second, 2);
        let told = previous.shown(&ALL[0], &previous.shared_out(&ALL)[0]);
        assert!(told.unwrap().starts_with(LEAK));
    }

    const SUMMARY: &str =
        "- `build.md` the defence is wrong\n- Fix level: prose\n- Fix in: summary";
    const CODE: &str = "- `a.rs:3` wrong\n- Fix level: code\n- Fix in: repository";

    fn said(focus: &'static Focus, findings: &[&str], verdict: &str) -> Section<'static> {
        Section {
            focus,
            text: format!("{}\n\n{verdict}\n", findings.join("\n\n")),
        }
    }

    fn fixable(kept: &[Section<'static>]) -> Option<Vec<&'static str>> {
        summary_fixable(kept).map(|raised| raised.iter().map(|r| r.focus.name).collect())
    }

    #[test]
    fn a_review_whose_open_findings_are_all_in_the_summary_names_the_sessions_that_raised_them() {
        let kept = [
            said(&GROUPS[0], &["fine"], "VERDICT: PASS"),
            said(&GROUPS[1], &[SUMMARY], "VERDICT: FAIL"),
            said(&GROUPS[2], &[SUMMARY, SUMMARY], "VERDICT: FAIL"),
        ];
        assert_eq!(
            fixable(&kept),
            Some(vec!["Requirements and tests", "Maintainability"])
        );
    }

    #[test]
    fn a_summary_finding_raised_with_one_in_the_repository_goes_to_build() {
        let same = [said(&GROUPS[2], &[SUMMARY, CODE], "VERDICT: FAIL")];
        assert_eq!(fixable(&same), None);
        let apart = [
            said(&GROUPS[0], &[CODE], "VERDICT: FAIL"),
            said(&GROUPS[2], &[SUMMARY], "VERDICT: FAIL"),
        ];
        assert_eq!(fixable(&apart), None);
    }

    #[test]
    fn a_finding_at_fix_level_code_is_never_fixed_in_the_summary() {
        for level in ["code", "check"] {
            let finding = format!("- a.rs:3 wrong\n- Fix level: {level}\n- Fix in: summary");
            let kept = [said(&GROUPS[2], &[&finding], "VERDICT: FAIL")];
            assert_eq!(fixable(&kept), None, "{level}");
        }
    }

    #[test]
    fn a_finding_its_verifiers_did_not_confirm_does_not_count() {
        let unconfirmed =
            format!("{CODE}\n- Verification: not confirmed (0 of 1 verifiers confirmed it): no");
        let kept = [said(&GROUPS[2], &[SUMMARY, &unconfirmed], "VERDICT: FAIL")];
        assert_eq!(fixable(&kept), Some(vec!["Maintainability"]));
    }

    #[test]
    fn a_review_that_passed_or_has_a_failure_with_no_summary_finding_is_not_fixed_in_the_summary() {
        let passed = [said(&GROUPS[0], &["fine"], "VERDICT: PASS")];
        assert_eq!(fixable(&passed), None);
        let bare = [said(&GROUPS[0], &["bad"], "VERDICT: FAIL")];
        assert_eq!(fixable(&bare), None);
        let inconclusive = [said(&GROUPS[2], &[SUMMARY], "VERDICT: INCONCLUSIVE")];
        assert_eq!(fixable(&inconclusive), None);
    }

    fn vote(confirmed: bool, reason: &str) -> Vote {
        let reason = reason.to_string();
        if confirmed {
            Vote::Confirmed(Evidence::Run, reason)
        } else {
            Vote::NotConfirmed(Evidence::Run, reason)
        }
    }

    #[test]
    fn a_verifier_votes_by_its_last_line_with_its_evidence_and_its_reason_on_one_line() {
        assert_eq!(
            vote_parse(
                "Ran it.\nEVIDENCE: RUN\nREASON: the loop\n  skips the last item\nCONFIRMED\n"
            ),
            Vote::Confirmed(Evidence::Run, "the loop".to_string())
        );
        assert_eq!(
            vote_parse("EVIDENCE: TRACE\n\nREASON:  the test   covers it\n\nNOT CONFIRMED\n"),
            Vote::NotConfirmed(Evidence::Trace, "the test covers it".to_string())
        );
        assert_eq!(
            vote_parse("EVIDENCE: NONE\nNOT CONFIRMED"),
            Vote::NotConfirmed(Evidence::None, "no reason given".to_string())
        );
        for unreadable in ["", "EVIDENCE:\n", "EVIDENCE: SOME\n"] {
            assert_eq!(
                vote_parse(&format!("{unreadable}REASON: r\nCONFIRMED")),
                Vote::Confirmed(Evidence::Unreadable, "r".to_string())
            );
        }
    }

    #[test]
    fn a_verifier_that_gives_no_answer_counts_as_confirming() {
        for reply in ["", "REASON: unsure\nMAYBE\n", "CONFIRMED.\n"] {
            let vote = vote_parse(reply);
            assert_eq!(vote, Vote::Unanswered, "{reply}");
            assert!(vote.confirms());
            assert_eq!(
                vote.to_string(),
                "no answer, so it counts as confirmed with evidence"
            );
        }
    }

    /// `C` confirms and `N` does not, each with evidence; `c` and `n` give an opinion; `?` and `!`
    /// confirm and do not, with an evidence line `ns` cannot read; `x` gives no answer.
    fn votes_of(letters: &str) -> Vec<Vote> {
        let vote = |letter| match letter {
            'C' => Vote::Confirmed(Evidence::Run, String::new()),
            'N' => Vote::NotConfirmed(Evidence::Trace, String::new()),
            'c' => Vote::Confirmed(Evidence::None, String::new()),
            'n' => Vote::NotConfirmed(Evidence::None, String::new()),
            '?' => Vote::Confirmed(Evidence::Unreadable, String::new()),
            '!' => Vote::NotConfirmed(Evidence::Unreadable, String::new()),
            'x' => Vote::Unanswered,
            _ => panic!("no vote {letter}"),
        };
        letters.chars().map(vote).collect()
    }

    fn all_answers(verifiers: u32) -> Vec<String> {
        (0..verifiers).fold(vec![String::new()], |all, _| {
            all.iter()
                .flat_map(|said| {
                    "CNcn?!x"
                        .chars()
                        .map(move |letter| format!("{said}{letter}"))
                })
                .collect()
        })
    }

    fn is_confirmed(letters: &str) -> bool {
        Lead::of(&votes_of(letters)).confirms()
    }

    #[test]
    fn the_majority_of_the_answers_with_evidence_decides_and_opinions_only_where_those_are_level() {
        for confirmed in [
            "C", "c", "?", "x", "CC", "cc", "Cn", "xn", "CCN", "Cnn", "CNc", "Nxx", "Ncx", "ccn",
            "xnn", "?nn", "CCNnn", "CNccn",
        ] {
            assert!(is_confirmed(confirmed), "{confirmed}");
        }
        for not in [
            "N", "n", "!", "CN", "cn", "Nc", "Nx", "CNN", "Ncc", "CNn", "cnn", "NNx", "!cn",
            "CNNcc", "CNcnn", "CCNN",
        ] {
            assert!(!is_confirmed(not), "{not}");
        }
    }

    #[test]
    fn an_answer_ns_cannot_read_never_rejects_what_the_answer_would_have_confirmed() {
        for verifiers in 1..=4 {
            for said in all_answers(verifiers)
                .iter()
                .filter(|said| is_confirmed(said))
            {
                for (at, letter) in said.char_indices() {
                    let unread = if "Cc?".contains(letter) {
                        "?x"
                    } else if letter == 'x' {
                        "x"
                    } else {
                        "!x"
                    };
                    for unread in unread.chars() {
                        let mut heard = said.clone();
                        heard.replace_range(at..=at, &unread.to_string());
                        assert!(is_confirmed(&heard), "{said} read as {heard}");
                    }
                }
            }
        }
    }

    /// Also returns how many verifiers ran in each batch.
    fn asked(letters: &str) -> (Vec<Vote>, Vec<usize>) {
        let mut answers = votes_of(letters).into_iter();
        let mut batches = Vec::new();
        let votes = votes_collect(1, letters.len().try_into().unwrap(), |batch| {
            batches.push(batch.len());
            Ok(answers.by_ref().take(batch.len()).collect())
        })
        .unwrap();
        (votes.into_iter().next().unwrap(), batches)
    }

    #[test]
    fn a_verifier_is_left_out_only_when_every_verifier_would_give_the_same_result() {
        for verifiers in 1..=5 {
            for said in all_answers(verifiers) {
                let (votes, _) = asked(&said);
                assert_eq!(
                    Lead::of(&votes).confirms(),
                    is_confirmed(&said),
                    "{said} stopped after {}",
                    votes.len()
                );
            }
        }
    }

    #[test]
    fn another_verifier_runs_only_while_its_answer_could_change_the_result() {
        for (said, batches) in [
            ("C", vec![1]),
            ("NC", vec![1]),
            ("nC", vec![1, 1]),
            ("CN", vec![1, 1]),
            ("CCN", vec![2]),
            ("NNC", vec![2]),
            ("CcN", vec![2]),
            ("NnC", vec![2]),
            ("CNC", vec![2, 1]),
            ("NcC", vec![2, 1]),
            ("CnN", vec![2, 1]),
            ("ccN", vec![2, 1]),
            ("nnC", vec![2, 1]),
            ("xCN", vec![2]),
            ("NxC", vec![2, 1]),
            ("NNCC", vec![2]),
            ("CCCNN", vec![3]),
        ] {
            assert_eq!(asked(said).1, batches, "{said}");
        }
    }

    #[test]
    fn the_next_verifiers_of_every_finding_run_at_once_and_each_vote_goes_to_its_finding() {
        let mut batches = Vec::new();
        let votes = votes_collect(3, 3, |batch| {
            batches.push(batch.to_vec());
            // The first finding is confirmed at once; the verifiers of the others disagree.
            Ok(batch
                .iter()
                .enumerate()
                .map(|(at, &i)| vote(i == 0 || at % 2 == 0, &format!("{i}")))
                .collect())
        })
        .unwrap();
        assert_eq!(batches, [vec![0, 0, 1, 1, 2, 2], vec![1, 2]]);
        assert_eq!(
            votes,
            [
                vec![vote(true, "0"), vote(true, "0")],
                vec![vote(true, "1"), vote(false, "1"), vote(true, "1")],
                vec![vote(true, "2"), vote(false, "2"), vote(false, "2")],
            ]
        );
    }

    fn judged_by(found: &str, votes: &[Vec<Vote>]) -> String {
        unconfirmed_passed(verified(found, votes), votes)
    }

    const TWO: &str = "Looked hard.\n\n- `a.rs:3` wrong\n- Fix level: code\n\n\
                       - `b.rs:9` a guess\n- Fix level: none\n\nVERDICT: FAIL\n";

    #[test]
    fn a_majority_confirms_a_finding_and_the_session_still_fails() {
        let got = verified(
            TWO,
            &[
                vec![vote(true, "r1"), vote(true, "r2"), vote(false, "r3")],
                vec![vote(true, "s1"), vote(false, "s2"), vote(false, "s3")],
            ],
        );
        assert_eq!(
            got,
            "Looked hard.\n\n- `a.rs:3` wrong\n- Fix level: code\n\
             - Verification: confirmed (2 of 3 verifiers confirmed it): \
             confirmed by a run, r1 | confirmed by a run, r2 | not confirmed by a run, r3\n\n\
             - `b.rs:9` a guess\n- Fix level: none\n\
             - Verification: not confirmed (1 of 3 verifiers confirmed it): \
             confirmed by a run, s1 | not confirmed by a run, s2 | not confirmed by a run, s3\n\n\
             VERDICT: FAIL\n"
        );
    }

    #[test]
    fn a_session_none_of_whose_findings_is_confirmed_passes_and_keeps_them_marked() {
        let got = judged_by(
            TWO,
            &[vec![vote(false, "no")], vec![vote(false, "nor this")]],
        );
        assert_eq!(
            got,
            "Looked hard.\n\n- `a.rs:3` wrong\n- Fix level: code\n\
             - Verification: not confirmed (0 of 1 verifiers confirmed it): not confirmed by a run, no\n\n\
             - `b.rs:9` a guess\n- Fix level: none\n\
             - Verification: not confirmed (0 of 1 verifiers confirmed it): not confirmed by a run, nor this\n\n\
             No finding of this session was confirmed, so it passes.\nVERDICT: PASS\n"
        );
        let sessions = findings::review(&format!("{SECTION}Behavior\n\n{got}"));
        assert_eq!(
            (sessions[0].findings.len(), sessions[0].not_confirmed.len()),
            (0, 2)
        );
    }

    #[test]
    fn a_tie_does_not_confirm() {
        let one = "- `a.rs:3` wrong\n- Fix level: code\nVERDICT: FAIL\n";
        let got = judged_by(one, &[vec![vote(true, "y"), vote(false, "n")]]);
        assert!(got.contains("not confirmed (1 of 2 verifiers confirmed it)"));
        assert!(got.ends_with(PASS_LINE_END));
    }

    const PASS_LINE_END: &str = "VERDICT: PASS\n";

    #[test]
    fn a_session_with_an_earlier_finding_still_open_or_no_finding_keeps_its_fail() {
        let open = "F1-shs: Still open\n\n- `a.rs:3` wrong\n- Fix level: code\n\nVERDICT: FAIL\n";
        let checked = Checked {
            leaves_open: true,
            ..CHECKED
        };
        let got = findings_verify(1, &[(checked, open.to_string())], |prompts| {
            Ok(prompts.iter().map(|_| rejects()).collect())
        })
        .unwrap()
        .remove(0);
        assert!(got.contains("- Verification: not confirmed"), "{got}");
        assert!(got.ends_with("VERDICT: FAIL\n"), "{got}");
        assert_eq!(
            judged_by("bad\nVERDICT: FAIL\n", &[]),
            "bad\nVERDICT: FAIL\n"
        );
    }

    #[test]
    fn a_session_that_ends_in_error_is_not_turned_into_a_pass() {
        let broke = "- `a.rs:3` wrong\n- Fix level: code\n\nbroke\nVERDICT: ERROR\n";
        let got = judged_by(broke, &[vec![vote(false, "no")]]);
        assert_eq!(
            got,
            "- `a.rs:3` wrong\n- Fix level: code\n\
             - Verification: not confirmed (0 of 1 verifiers confirmed it): not confirmed by a run, no\n\n\
             broke\nVERDICT: ERROR\n"
        );
    }

    #[test]
    fn a_finding_that_says_still_open_in_plain_text_can_be_passed() {
        let plain =
            "- Still open: the handle is never closed\n- Fix level: code\n\nVERDICT: FAIL\n";
        let got = judged_by(plain, &[vec![vote(false, "no")]]);
        assert!(got.ends_with(PASS_LINE_END), "{got}");
    }

    #[test]
    fn findings_that_read_the_same_are_each_marked_so_none_confirmed_passes() {
        let twins =
            "### 1. one\n\n**Fix level:** `code`\n\n### 1. one\n\n**Fix level:** `code`\n\n\
                     VERDICT: FAIL\n";
        let got = judged_by(twins, &[vec![vote(false, "a")], vec![vote(false, "b")]]);
        assert_eq!(
            got,
            "### 1. one\n\n**Fix level:** `code`\n\
             - Verification: not confirmed (0 of 1 verifiers confirmed it): not confirmed by a run, a\n\n\
             ### 1. one\n\n**Fix level:** `code`\n\
             - Verification: not confirmed (0 of 1 verifiers confirmed it): not confirmed by a run, b\n\n\
             No finding of this session was confirmed, so it passes.\nVERDICT: PASS\n"
        );
        let kept = [Section {
            focus: &GROUPS[0],
            text: got,
        }];
        let text = merge(&kept, &Verdict::Pass);
        let facts = facts(&kept, &text, std::path::Path::new("/w/.ns/7/review-1.md"));
        let mut event = serde_json::json!({});
        facts.onto(&mut event);
        assert_eq!(
            (&event["findings"], &event["not_confirmed"]),
            (&0.into(), &2.into())
        );
    }

    #[test]
    fn the_note_for_a_person_lists_the_findings_that_stand_by_session_and_the_three_decisions() {
        let tmp = tempfile::tempdir().unwrap();
        let checked = verified(TWO, &[vec![vote(true, "y")], vec![vote(false, "n")]]);
        let text = merge(
            &[
                Section {
                    focus: &GROUPS[0],
                    text: checked,
                },
                Section {
                    focus: &GROUPS[1],
                    text: found("fine\nVERDICT: PASS\n"),
                },
            ],
            &Verdict::Fail,
        );
        Rounds::new(tmp.path(), "7", "review").keep(&text).unwrap();
        let proofs = Rounds::new(tmp.path(), "7", proof::KIND);
        proofs.keep("### R1\nPASS: ran\nVERDICT: PASS\n").unwrap();
        assert_eq!(
            open_findings_note(tmp.path(), "7").unwrap(),
            "Review still found the work wanting after its last round, as `[review] max_rounds` \
             counts them, so this unit stops here for a person to decide. These findings are open:\n\n\
             ## Behavior\n\nLooked hard.\n\n\
             - `a.rs:3` wrong\n- Fix level: code\n\
             - Verification: confirmed (1 of 1 verifiers confirmed it): confirmed by a run, y\n\n\
             Decide with one of:\n\n\
             - `ns unit run 7 --decide accept`: ship the change as it is. Its change request is labeled \
             `accepted-with-findings`.\n\
             - `ns unit run 7 --decide build --note \"<what to do>\"`: send it back to `build`, which is \
             told your note with the findings.\n\
             - `ns unit run 7 --decide close`: close the unit.\n"
        );
        let narrowed = crate::states::scope::Record {
            judged: crate::vcs::Before {
                base: "b".into(),
                head: "h".into(),
            },
            scope: crate::states::scope::Scope::Narrowed,
        };
        crate::states::scope::keep(tmp.path(), "7", 1, &narrowed).unwrap();
        let note = open_findings_note(tmp.path(), "7").unwrap();
        assert!(
            note.contains("`accepted-with-findings`. The last review proved again only what"),
            "{note}"
        );
        proofs
            .keep("### R1\nINCONCLUSIVE: needs staging\nVERDICT: INCONCLUSIVE\n")
            .unwrap();
        let note = open_findings_note(tmp.path(), "7").unwrap();
        assert!(
            note.contains("### R1\nINCONCLUSIVE: needs staging"),
            "{note}"
        );
        assert!(note.contains("`--decide accept` is refused"), "{note}");
        assert!(!note.contains("ship the change as it is"), "{note}");
    }

    #[test]
    fn a_review_whose_findings_cannot_be_told_apart_is_given_whole() {
        let tmp = tempfile::tempdir().unwrap();
        let text = merge(
            &[Section {
                focus: &GROUPS[0],
                text: found("no list\nVERDICT: FAIL\n"),
            }],
            &Verdict::Fail,
        );
        Rounds::new(tmp.path(), "7", "review").keep(&text).unwrap();
        Rounds::new(tmp.path(), "7", proof::KIND)
            .keep("### R1\nPASS: ran\nVERDICT: PASS\n")
            .unwrap();
        let note = open_findings_note(tmp.path(), "7").unwrap();
        assert!(
            note.contains(
                "These findings are open:\n\n# Review session: Behavior\n\nno list\nVERDICT: FAIL\n\n\
                 VERDICT: FAIL\n\nDecide with one of:"
            ),
            "{note}"
        );
        assert!(open_findings_note(tempfile::tempdir().unwrap().path(), "7").is_err());
    }

    #[test]
    fn a_review_counts_the_findings_its_verifiers_did_not_confirm_apart() {
        let found = verified(TWO, &[vec![vote(true, "y")], vec![vote(false, "n")]]);
        let kept = [Section {
            focus: &GROUPS[0],
            text: found,
        }];
        let text = merge(&kept, &Verdict::Fail);
        let facts = facts(&kept, &text, std::path::Path::new("/w/.ns/7/review-1.md"));
        let mut event = serde_json::json!({});
        facts.onto(&mut event);
        assert_eq!(
            (&event["findings"], &event["not_confirmed"]),
            (&1.into(), &1.into())
        );
    }

    #[test]
    fn the_next_review_is_not_shown_the_findings_its_verifiers_did_not_confirm() {
        let found = verified(TWO, &[vec![vote(true, "y")], vec![vote(false, "n")]]);
        let text = merge(
            &[Section {
                focus: &GROUPS[0],
                text: found,
            }],
            &Verdict::Fail,
        );
        let earlier = shown(&text, &GROUPS, 0).unwrap();
        assert!(earlier.contains("`a.rs:3` wrong"), "{earlier}");
        assert!(!earlier.contains("`b.rs:9`"), "{earlier}");
    }

    #[test]
    fn a_verifier_is_shown_the_rules_the_finding_the_unit_the_build_the_change_and_the_standards() {
        let checked = Checked {
            told: "Check it.",
            focus: &GROUPS[1],
            title: "T",
            body: "B",
            build: "built",
            diff: "DIFF",
            standards: "STD",
            leaves_open: false,
        };
        let got = verifier_prompt(&checked, "- `a.rs:3` wrong\n- Fix level: code");
        assert!(
            got.starts_with("Check it.\n\n# The finding, from the"),
            "{got}"
        );
        assert!(got.ends_with(
            "# The finding, from the Requirements and tests session\n\n\
             - `a.rs:3` wrong\n- Fix level: code\n\n# The unit\n\n## T\n\nB\n\n\
             # The build summary\n\nbuilt\n\n# The change\n\nDIFF\n\n\
             # The coding standards\n\nSTD"
        ));
    }
}
