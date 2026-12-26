use anyhow::{Context as _, Result};

use super::build_summary::{self, BuildSummary, Missing};
use super::resolution::{self, Lap};
use super::rounds::Rounds;
use super::verdict::{self, Verdict, FAIL_LINE, PASS_LINE};
use super::{
    base, check, findings, passed, review_page, standards, Context, Done, Facts, SessionVerdict,
};
use crate::artifact;
use crate::harness::Reply;
use crate::manifest::{self, Place};
use crate::policies;
use crate::runlog::RunLog;
use crate::skill;
use crate::state::{Outcome, State};
use crate::ui::{self, Screenshots};

/// One part of the change a review judges. The skill has a section for each.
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
    /// The area's name, as the skill's section for it and a session's prompt call it.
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

    /// Whether a change to a doc, and not only to code, is something the area judges.
    fn judges_docs(self) -> bool {
        match self {
            Area::Spec | Area::DocsAndComments => true,
            Area::Correctness | Area::Security | Area::Tests | Area::Architecture => false,
        }
    }
}

/// What one review session looks at: a name for it, and the review areas it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Focus {
    pub name: &'static str,
    pub areas: &'static [Area],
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

/// The sessions a review of `sessions` (1, 3 or 6, as `[review] sessions` allows) runs, in order.
pub fn focuses(sessions: u32) -> &'static [Focus] {
    match sessions {
        1 => &ALL,
        3 => &GROUPS,
        _ => &EACH,
    }
}

/// What one session of a review said: its whole section, verdict included.
#[derive(Clone)]
struct Section<'a> {
    focus: &'a Focus,
    text: String,
}

/// A session of a failed review whose findings that stand are all fixed only in the build summary,
/// and those findings.
struct Raised<'a> {
    focus: &'a Focus,
    findings: Vec<String>,
}

/// The heading that starts a session's section in the kept review.
pub(super) const SECTION: &str = "# Review session: ";

/// Has the harness review the unit's changes, in one, three or six sessions one after another. They
/// read the change and change nothing. See [`check::run`] for how a session ends; a review fails
/// when any session fails, and goes wrong when any session does. When every finding that stands is
/// fixed only in the build summary (see [`summary_fixable`]), the summary is rewritten and the
/// sessions that raised the findings judge it again, so the review can still pass.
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
    let base = base::judged(ctx, State::Review, &head)?.commit();
    let diff = ctx.vcs.change_diff(&dir, &base, &head)?;
    let skill = skill::load_for_unit(skill::REVIEW)?;
    // From the base, not the workspace, whose copy the unit may have changed.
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
    let id = ctx.unit.to_string();
    let reviews = Rounds::new(&dir, &id, "review");
    let last = reviews.last();
    let previous = reviews.last_unmet();
    let round = reviews.so_far() + 1;
    let seen = Seen {
        head: &head,
        base: &base,
    };
    // After a build that only resolved a rebase conflict, one session reads the resolution alone.
    let lap = resolution::lap_read(ctx.vcs.as_ref(), &dir, &id, &base);
    let resolved = match &lap {
        Some(Lap::Short {
            comparison, passed, ..
        }) => reviews
            .nth(passed.reviewed)
            .map(|passed| (comparison, passed)),
        Some(Lap::Full { .. } | Lap::Fix { .. } | Lap::FixFull { .. } | Lap::BeforeShip { .. })
        | None => None,
    };
    let (since, focuses, change) = match &resolved {
        Some((comparison, _)) => (None, &ALL[..], comparison.as_str()),
        None => (
            since_read(ctx, &dir, &id, round, &base)?,
            focuses(sessions),
            diff.as_str(),
        ),
    };
    let path = lap.as_ref().map(Lap::path_line).unwrap_or_default();
    let plan: Vec<_> = focuses
        .iter()
        .map(|focus| (focus, kept(last.as_deref(), since.as_deref(), focus)))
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
    let shown = screenshots_section(&ui::screenshots_list(&dir, &id)?);
    // Every session of the round runs in one batch, which a supervised run offers at once.
    let mut prompts = Vec::new();
    for (focus, held) in &plan {
        if held.is_some() {
            continue;
        }
        let earlier = previous
            .as_deref()
            .and_then(|text| earlier_findings(text, focus));
        prompts.push(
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
                + &shown,
        );
    }
    let held: Vec<bool> = plan.iter().map(|(_, held)| held.is_some()).collect();
    passed::as_built_check(ctx, &dir, &id, &head)?;
    let mut said = check::batch(ctx, State::Review, Place::Review, false, prompts)?.into_iter();
    let mut kept: Vec<Section> = plan
        .into_iter()
        .map(|(focus, held)| Section {
            focus,
            text: match held {
                Some(section) => section.to_string(),
                None => said.next().unwrap_or_default(),
            },
        })
        .collect();
    let ran: Vec<usize> = (0..kept.len()).filter(|&i| !held[i]).collect();
    // Only a FAIL is checked: an ERROR or any other verdict stays as it is.
    if verifiers > 0 {
        let checked_with = |focus| Checked {
            focus,
            title: &unit.title,
            body: &unit.body,
            build: &build,
            diff: change,
            standards: &standards,
        };
        let failed: Vec<usize> = ran
            .iter()
            .copied()
            .filter(|&i| verdict::parse(&kept[i].text) == Some(Verdict::Fail))
            .collect();
        let texts = findings_verify(
            verifiers,
            &failed
                .iter()
                .map(|&i| (checked_with(kept[i].focus), kept[i].text.clone()))
                .collect::<Vec<_>>(),
            |prompts| check::sessions_look(ctx, State::Review, Place::Review, false, prompts),
        )?;
        for (i, text) in failed.into_iter().zip(texts) {
            kept[i].text = text;
        }
    }
    // A review asks for only PASS and FAIL; any other verdict does not let the unit ship.
    let passed = kept
        .iter()
        .all(|s| verdict::parse(&s.text) == Some(Verdict::Pass));
    let done = conclude(
        &dir, &id, &log, &reviews, seen, &path, &kept, passed, max_rounds,
    )?;
    let Some(raised) = summary_fixable(&kept).filter(|_| !passed) else {
        return full_verify_asked(&dir, &id, done);
    };
    // Only the build summary is wrong, so it is rewritten here: no build attempt is spent, and
    // `verify` and the sessions that passed are not run again on code that has not changed.
    let summary = summary_rewrite(ctx, &dir, &id, &raised, &build, &diff)?;
    log.append(&serde_json::json!({
        "unit": id, "state": "review", "round": round + 1,
        "summary_fix": "rewritten",
        "rechecked": raised.iter().map(|r| r.focus.name).collect::<Vec<_>>(),
    }))?;
    let prompts = raised
        .iter()
        .map(|r| recheck_prompt(r, summary.as_str(), &diff))
        .collect();
    let again = check::batch(ctx, State::Review, Place::Review, false, prompts)?;
    for (raised, again) in raised.iter().zip(again) {
        if let Some(section) = kept.iter_mut().find(|s| s.focus.name == raised.focus.name) {
            section.text = again;
        }
    }
    let passed = kept
        .iter()
        .all(|s| verdict::parse(&s.text) == Some(Verdict::Pass));
    let done = conclude(
        &dir, &id, &log, &reviews, seen, &path, &kept, passed, max_rounds,
    )?;
    full_verify_asked(&dir, &id, done)
}

/// `done` as the review ended, or, when it passed and only narrowed verifications have run for a
/// while, asking for a full one before `ship`.
fn full_verify_asked(dir: &std::path::Path, id: &str, mut done: Done) -> Result<Done> {
    if matches!(done.outcome, Outcome::Pass) && resolution::before_ship_decide(dir, id)? {
        done.outcome = Outcome::VerifyFull;
    }
    Ok(done)
}

/// What every review session is told of the screenshots the last verification took of the pages
/// the change touches, so a session judges what a person will see as well as the diff. Nothing
/// when it took none.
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
        "\n# Screenshots\n\nThe verification opened the pages this change touches and saved \
         what a person sees. Open each image with your tool for reading files, and judge the \
         pages as well as the diff: a page that renders wrong, lacks what the unit asks for or \
         shows an error is a finding, with the image as its place.\n\n{images}{console}"
    )
}

/// Keeps the review that merges `kept`, what each session said, as the next round, after `path`,
/// the line that says which path a review after a rebase conflict took. Tells the build the
/// findings that stand, notes what the review saw, and returns how it ended.
#[allow(clippy::too_many_arguments)]
fn conclude(
    dir: &std::path::Path,
    id: &str,
    log: &RunLog,
    reviews: &Rounds,
    seen: Seen,
    path: &str,
    kept: &[Section],
    passed: bool,
    max_rounds: u32,
) -> Result<Done> {
    let text = format!("{path}{}", merge(kept, passed));
    // A review that rewrote the build summary kept a round of its own, so it counts toward the cap.
    let round = reviews.so_far() + 1;
    // The build is told only the findings that stand; the kept review has them all.
    artifact::write(
        dir,
        id,
        "evidence.md",
        &findings::unconfirmed_removed(&text),
    )?;
    let path = reviews.keep(&text)?;
    seen.keep(dir, id)?;
    let verdict = if passed { Verdict::Pass } else { Verdict::Fail };
    let mut entry = serde_json::json!({
        "unit": id, "state": "review", "round": round,
        "judged": seen.head, "base": seen.base, "verdict": verdict.word(),
    });
    let said: Vec<bool> = kept.iter().filter_map(|s| departed(&s.text)).collect();
    if !said.is_empty() {
        entry["departed"] = said.contains(&true).into();
    }
    log.append(&entry)?;
    Ok(Done {
        outcome: outcome(verdict, round, max_rounds),
        facts: facts(kept, &text, &path),
    })
}

/// The line under which a review lists where the change departs from the plan, as its prompt says.
const DEPARTURES: &str = "Departures from the plan";

/// Whether the review `text` lists a departure from the plan under [`DEPARTURES`], or says that there
/// is none. `None` when it says neither.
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
    // Alone or before punctuation, for "Nothing in slice 2 was built" is a departure.
    let nothing = ["there is none", "there are none", "nothing"]
        .iter()
        .filter_map(|word| said.strip_prefix(word))
        .any(|after| !after.starts_with(|c: char| c.is_alphanumeric() || c.is_whitespace()));
    Some(!none && !nothing && !said.starts_with("no departure"))
}

/// How a review in `round` with the merged `verdict` ends: it passes, or it fails and the unit
/// goes back to `build`, or it fails in round `max_rounds` or later and the unit stops for a person
/// to decide on the findings. Only a pass lets the unit ship.
fn outcome(verdict: Verdict, round: usize, max_rounds: u32) -> Outcome {
    match verdict {
        Verdict::Pass => Outcome::Pass,
        Verdict::Fail | Verdict::Inconclusive | Verdict::Error if round >= max_rounds as usize => {
            Outcome::MaxRounds
        }
        Verdict::Fail | Verdict::Inconclusive | Verdict::Error => Outcome::Fail,
    }
}

/// What the session that rewrites the build summary is told, before the findings, the summary and
/// the change.
pub(super) const SUMMARY_RULES: &str = "# Rewrite the build summary\n\n\
    A review of this change found the build summary below wrong, and nothing else: the code, the \
    tests and the docs passed. Rewrite the summary so that each finding below is fixed and every \
    claim it makes is true to the change. Keep its sections, `## Defend this` and `## Workarounds` \
    among them, and change only what the findings need. Read the code in the workspace if you need \
    to, and change no file: a session that changes one makes the review go wrong.\n\n\
    Your whole reply is the new build summary, in full, and nothing else, after a first line that \
    is exactly `<!-- ns:summary -->`.";

/// Has a session rewrite the build summary `build` to fix the findings of each session that
/// `raised` them, keeps the summary it marks as `build.md` and returns it. A session that marks none
/// is asked for it once. The session must leave the workspace as the build left it; when it does
/// not, it does not finish or it writes no summary, the review goes wrong.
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
    let reply = check::session_look(ctx, State::Review, Place::Review, false, prompt.clone())?;
    if !reply.success {
        anyhow::bail!("the harness did not finish rewriting the build summary");
    }
    let mut summary = BuildSummary::find(ctx.harness.as_ref(), &reply);
    if let (None, Some(session)) = (&summary, reply.session) {
        let ask = build_summary::ask(Missing::Rewrite { told: &prompt }, &reply.text);
        let asked =
            check::session_resume_look(ctx, State::Review, Place::Review, false, ask, session)?;
        if asked.success {
            summary = BuildSummary::find(ctx.harness.as_ref(), &asked);
        }
    }
    let summary = summary.context("the session wrote no rewritten build summary")?;
    summary.write(dir, id)?;
    Ok(summary)
}

/// What a session that raised findings against the build summary is told when it is asked again.
const RECHECK_RULES: &str = "# Check the rewritten build summary\n\n\
    You reviewed this change and raised the findings below against its build summary. The \
    summary has been rewritten to fix them, and the change has not. Judge only whether the \
    summary below is now true to the change, for each finding: give it **Fixed** or **Still \
    open** and a reason. Read the code in the workspace if you need to, and change nothing. Raise \
    nothing new. A finding whose defect is in the code, the tests or the docs, and not only in \
    the summary, is **Still open** however the summary now describes it: a summary that admits a \
    defect does not fix it.\n\n\
    Write each finding still open again in full, as you were given it, its `Fix level:` and \
    `Fix in:` lines included. End with a last line that is exactly `VERDICT: FAIL` when any \
    finding is still open, and exactly `VERDICT: PASS` when none is.";

/// The prompt that asks the session that `raised` findings whether the rewritten `summary` fixes
/// them.
fn recheck_prompt(raised: &Raised, summary: &str, diff: &str) -> String {
    format!(
        "{RECHECK_RULES}\n\n# Your findings, from the {} session\n\n{}\n\n\
         # The build summary\n\n{summary}\n\n# The change\n\n{diff}\n",
        raised.focus.name,
        raised.findings.join("\n\n")
    )
}

/// The facts of a review: the merged `verdict`, the `findings` of every session that stand added
/// up, those its verifiers did not confirm as `not_confirmed`, the `artifact` and a `sessions`
/// entry with the name and verdict of each session.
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

/// What a person is told when the unit's review failed in its last round: the findings of the last
/// review that stand, under the name of the session that raised them, and the three ways to go
/// on. The whole review when no finding can be told apart; an error when the unit has no review.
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
    let unproven = match super::scope::narrowed_since_full(dir, unit) {
        0 => String::new(),
        _ => {
            " No full verification has run since the last review fix: each one since proved again \
              only what its fix could affect, and `accept` runs none."
                .to_string()
        }
    };
    Ok(format!(
        "Review still found the work wanting after its last round, as `[review] max_rounds` \
         counts them, so this unit stops here for a person to decide. These findings are open:\n\n\
         {body}\n\n\
         Decide with one of:\n\n\
         - `ns unit run {unit} --decide accept`: ship the change as it is. Its change request is labeled \
         `{ACCEPTED}`.{unproven}\n\
         - `ns unit run {unit} --decide build --note \"<what to do>\"`: send it back to `build`, which is \
         told your note with the findings.\n\
         - `ns unit run {unit} --decide close`: close the unit.\n",
        ACCEPTED = crate::labels::ACCEPTED_WITH_FINDINGS,
    ))
}

/// What a verifier is shown besides the finding: the session that raised it, the unit, the build
/// summary, the change and the coding standards.
pub struct Checked<'a> {
    pub focus: &'a Focus,
    pub title: &'a str,
    pub body: &'a str,
    pub build: &'a str,
    pub diff: &'a str,
    pub standards: &'a str,
}

/// Has up to `verifiers` sessions, none of them the one that raised it, check each finding of each
/// of `failed`, what a review session said with the `Checked` it raised it under, and returns each
/// marked. `ask` runs one read-only session for each prompt it is given and returns their replies in
/// that order. `ns eval run review` checks its findings with this too. See [`votes_collect`] and
/// [`verified`].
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
        Ok(ask(batch.iter().map(|&i| prompts[i].clone()).collect())?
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
        .map(|((_, found), findings)| {
            let votes: Vec<Vec<Vote>> = votes.by_ref().take(findings.len()).collect();
            verified(found, &votes)
        })
        .collect())
}

/// The votes on each of `findings` findings, by up to `verifiers` verifiers each. `ask` is given
/// the finding of each verifier to run, by its index, and returns their votes in that order. It is
/// called with the next verifiers of every finding at once, until no finding needs another.
fn votes_collect(
    findings: usize,
    verifiers: u32,
    mut ask: impl FnMut(&[usize]) -> Result<Vec<Vote>>,
) -> Result<Vec<Vec<Vote>>> {
    let mut votes = vec![Vec::new(); findings];
    loop {
        let batch: Vec<usize> = votes
            .iter()
            .enumerate()
            .flat_map(|(i, votes)| std::iter::repeat_n(i, verifiers_next(votes, verifiers)))
            .collect();
        if batch.is_empty() {
            return Ok(votes);
        }
        for (&i, vote) in batch.iter().zip(ask(&batch)?) {
            votes[i].push(vote);
        }
    }
}

/// How many more of `verifiers` verifiers to run on a finding with these `votes`: the fewest that
/// could settle it, and none once the votes left cannot change what the majority of all
/// `verifiers` says. A verifier that gave no answer settles nothing, so another runs in its place
/// while there is one.
fn verifiers_next(votes: &[Vote], verifiers: u32) -> usize {
    let all = verifiers as usize;
    let confirming = votes.iter().filter(|v| matches!(v, Vote::Confirmed(_)));
    let rejecting = votes.iter().filter(|v| matches!(v, Vote::NotConfirmed(_)));
    let to_confirm = (all / 2 + 1).saturating_sub(confirming.count());
    // A tie does not confirm, so half is enough.
    let to_reject = all.div_ceil(2).saturating_sub(rejecting.count());
    to_confirm
        .min(to_reject)
        .min(all.saturating_sub(votes.len()))
}

/// What a verifier is told: what to judge and how to answer, then the finding and what it needs to
/// judge it.
const VERIFIER_RULES: &str = "# Check one review finding\n\n\
    A review session raised the finding below against this change. You did not raise it: judge it \
    on its merits. Read the change, the build summary and the code in the workspace, and change \
    nothing.\n\n\
    Confirm it only when the defect is in the change as the finding says, and it is Critical (the \
    change breaks, loses data or opens a hole) or Important (it misses a requirement of the unit or \
    a test the change needs). Do not confirm a finding that is only style or preference, a guess \
    about what a run would do that the code does not bear out, or a disagreement with a choice the \
    build summary defends with a sound reason.";

/// How a verifier is told to answer, which [`vote_parse`] reads.
pub const VERIFIER_ANSWER: &str =
    "End with two lines: `REASON: <one sentence>`, then exactly `CONFIRMED` or `NOT CONFIRMED`.";

/// The prompt that has a verifier check one finding.
fn verifier_prompt(checked: &Checked, finding: &str) -> String {
    format!(
        "{VERIFIER_RULES}\n\n{VERIFIER_ANSWER}\n\n# The finding, from the {} session\n\n{finding}\n\n\
         # The unit\n\n## {}\n\n{}\n\n# The build summary\n\n{}\n\n# The change\n\n{}\n\n\
         # The coding standards\n\n{}",
        checked.focus.name,
        checked.title,
        checked.body,
        checked.build,
        checked.diff,
        checked.standards
    )
}

/// How one verifier answered, with its reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Vote {
    Confirmed(String),
    NotConfirmed(String),
    /// It gave no answer, so it counts as confirming: the finding stands, as it would with no
    /// check.
    Unanswered,
}

impl Vote {
    fn confirms(&self) -> bool {
        match self {
            Vote::Confirmed(_) | Vote::Unanswered => true,
            Vote::NotConfirmed(_) => false,
        }
    }
}

impl std::fmt::Display for Vote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Vote::Confirmed(reason) => write!(f, "confirmed, {reason}"),
            Vote::NotConfirmed(reason) => write!(f, "not confirmed, {reason}"),
            Vote::Unanswered => write!(f, "no answer, so it counts as confirmed"),
        }
    }
}

/// The vote in a verifier's `reply`: its last line `CONFIRMED` or `NOT CONFIRMED`, and its reason
/// on one line. A reply that ends in neither is [`Vote::Unanswered`].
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
    let reason = reply
        .lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix("REASON:"))
        .map(|r| r.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| "no reason given".to_string());
    vote(reason)
}

/// Whether a majority of `votes` confirms the finding; a tie does not. The votes
/// [`verifiers_next`] stops at give the same answer as those of every verifier would.
fn majority_confirms(votes: &[Vote]) -> bool {
    votes.iter().filter(|v| v.confirms()).count() * 2 > votes.len()
}

/// `found`, what one review session said, with a `Verification:` line under each finding that
/// says whether a majority of its `votes` confirmed it, and how each verifier voted and why. A
/// session that failed and none of whose findings were confirmed passes, unless it holds an earlier
/// finding still open, which its verifiers do not judge. Any other verdict, such as ERROR, stays.
fn verified(found: &str, votes: &[Vec<Vote>]) -> String {
    let mut marks = Vec::new();
    let mut any = false;
    for each in votes {
        let yes = each.iter().filter(|v| v.confirms()).count();
        let confirmed = majority_confirms(each);
        any |= confirmed;
        let said: Vec<String> = each.iter().map(Vote::to_string).collect();
        marks.push(findings::verification_line(confirmed, yes, &said));
    }
    let text = findings::mark(found, &marks);
    let failed = verdict::parse(found) == Some(Verdict::Fail);
    if votes.is_empty() || any || !failed || findings::still_open(found) {
        return text;
    }
    let body = text
        .trim_end()
        .rsplit_once('\n')
        .map_or("", |(body, _)| body.trim_end());
    format!("{body}\n\nNo finding of this session was confirmed, so it passes.\n{PASS_LINE}\n")
}

/// The sessions of a failed review, `kept`, that raised its findings, each with the findings that
/// stand, when every one of them is fixed only in the build summary. `None` when a session that did
/// not pass ended in anything but FAIL, holds a finding fixed in the repository, an earlier finding
/// still open, or no finding at all: the unit goes back to build, as for any failed review.
fn summary_fixable<'a>(kept: &[Section<'a>]) -> Option<Vec<Raised<'a>>> {
    let mut raised = Vec::new();
    for section in kept {
        match verdict::parse(&section.text) {
            Some(Verdict::Pass) => continue,
            Some(Verdict::Fail) => {}
            _ => return None,
        }
        let findings = findings::standing(&section.text);
        if findings.is_empty()
            || findings::still_open(&section.text)
            || !findings.iter().all(|f| findings::summary_only(f))
        {
            return None;
        }
        raised.push(Raised {
            focus: section.focus,
            findings,
        });
    }
    (!raised.is_empty()).then_some(raised)
}

/// The commit the last review saw, kept with the unit's other notes.
const HEAD_FILE: &str = "review.head";

/// The base the unit's branch was on when the last review saw [`HEAD_FILE`].
const BASE_FILE: &str = "review.base";

/// What a review saw: the head of the unit's branch, and the base under it.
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

/// The diff from the commit the previous review saw to the head, for a review after the first.
/// `None` for the first review, when no commit was kept, when the head is no longer on the base
/// that commit was on, for the diff between them then holds everything merged in between, and when the diff to that commit cannot
/// be made (any `git diff` error, such as a commit that is gone); the review then reads the whole
/// change.
fn since_read(
    ctx: &Context,
    dir: &std::path::Path,
    id: &str,
    round: usize,
    base: &str,
) -> Result<Option<String>> {
    if round == 1 {
        return Ok(None);
    }
    let Ok(seen) = artifact::read(dir, id, HEAD_FILE) else {
        return Ok(None);
    };
    // A review that kept no base is not known to be on this one.
    if artifact::read(dir, id, BASE_FILE).map_or(true, |kept| kept.trim() != base) {
        return Ok(None);
    }
    let seen = seen.trim();
    // The rework rewrites the unit's one commit, so `seen` is rarely an ancestor of the head; the
    // diff still reads between any two commits. Any failure to make it falls back to `whole`.
    Ok(ctx.vcs.change_diff(dir, seen, "HEAD").ok())
}

/// The commit the last review saw, when that review passed and the code at the head is still the
/// code it passed: the diff from that commit reaches no review area. `None` when the last review
/// did not pass, when no review or no commit was kept, and when the diff cannot be made.
pub(crate) fn passed_unchanged(
    ctx: &Context,
    dir: &std::path::Path,
    id: &str,
) -> Result<Option<String>> {
    let last = Rounds::new(dir, id, "review").last();
    if last.as_deref().and_then(verdict::parse) != Some(Verdict::Pass) {
        return Ok(None);
    }
    let Ok(seen) = artifact::read(dir, id, HEAD_FILE) else {
        return Ok(None);
    };
    let seen = seen.trim();
    let Ok(diff) = ctx.vcs.change_diff(dir, seen, "HEAD") else {
        return Ok(None);
    };
    Ok((!AREAS.iter().any(|&area| reaches(&diff, area))).then(|| seen.to_string()))
}

/// Where the unit's branch was when the last review saw it, when that review passed and kept it.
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

/// Whether `head` is the commit the last review saw.
pub(crate) fn saw(dir: &std::path::Path, id: &str, head: &str) -> bool {
    artifact::read(dir, id, HEAD_FILE).is_ok_and(|seen| seen.trim() == head)
}

/// Moves what the last review saw to `head` and the base under it, after a clean rebase that left
/// the unit's own change as the review saw it. Nothing when no review kept a commit.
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

/// The review that merges what each session found: a section for each session, then the verdict
/// line the CLI reads.
fn merge(sessions: &[Section], passed: bool) -> String {
    let mut text = String::new();
    for s in sessions {
        text.push_str(&format!(
            "{SECTION}{}\n\n{}\n\n",
            s.focus.name,
            s.text.trim()
        ));
    }
    text.push_str(if passed { PASS_LINE } else { FAIL_LINE });
    text.push('\n');
    text
}

/// What the session of `focus` found in the kept review `text`, when its verdict was not a pass,
/// without the findings its verifiers did not confirm. When `text` has no section for `focus`, as
/// after the one session of a short lap or a change to `[review] sessions`, every session of it
/// that did not pass is this one's to check.
fn earlier_findings(text: &str, focus: &Focus) -> Option<String> {
    let unmet = |section: &str| {
        matches!(
            verdict::parse(section),
            Some(Verdict::Fail | Verdict::Inconclusive)
        )
        .then(|| findings::unconfirmed_removed(section))
    };
    if let Some(own) = section(text, focus) {
        return unmet(own);
    }
    let all: Vec<String> = text
        .lines()
        .filter_map(|line| line.strip_prefix(SECTION))
        .filter_map(|name| section_named(text, name))
        .filter_map(unmet)
        .collect();
    (!all.is_empty()).then(|| all.join("\n\n"))
}

/// Whether the session of `focus` judged the change in the last review `last`: its section ended
/// PASS, FAIL or INCONCLUSIVE. Only such a session is given the diff since that review; one that
/// ended ERROR, or had no section, never read the change, so it reads the whole of it.
fn judged(last: Option<&str>, focus: &Focus) -> bool {
    matches!(
        last.and_then(|text| section(text, focus))
            .and_then(verdict::parse),
        Some(Verdict::Pass | Verdict::Fail | Verdict::Inconclusive)
    )
}

/// The section the session of `focus` keeps from the last review `last`, instead of running again:
/// only when that section passed, and `since`, the diff since that review, reaches none of the
/// session's areas. `None` when the session runs: on a first review, when the whole change is
/// read, or when the last review has no section for it.
fn kept<'a>(last: Option<&'a str>, since: Option<&str>, focus: &Focus) -> Option<&'a str> {
    let since = since?;
    let section = section(last?, focus)?;
    let passed = verdict::parse(section) == Some(Verdict::Pass);
    (passed && !focus.areas.iter().any(|&area| reaches(since, area))).then_some(section)
}

/// The extensions of files that are docs, not code. A `.txt` file is left out: it is as often a
/// build file (`CMakeLists.txt`), a dependency list (`requirements.txt`) or test data.
const DOCS: [&str; 4] = ["md", "markdown", "rst", "adoc"];

/// Whether the file at `path` is a doc, by its extension.
pub fn is_doc(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| DOCS.contains(&e))
}

/// Whether `diff`, a unified diff as `git diff` makes it, changes anything `area` judges. Every
/// area judges a change to code, any file that is not a doc under its old or new name, and spec
/// and docs and comments a change to a doc as well. A diff with text but no file header it can read (coloured, say)
/// reaches every area, so a session runs rather than keeps a verdict on a guess.
fn reaches(diff: &str, area: Area) -> bool {
    let mut files = diff
        .lines()
        .filter_map(|line| line.strip_prefix("diff --git "))
        // Both names, so a rename from code to a doc still counts as a change to code.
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

/// The section the session of `focus` wrote in the kept review `text`, without its heading.
fn section<'a>(text: &'a str, focus: &Focus) -> Option<&'a str> {
    section_named(text, focus.name)
}

/// The section the session named `name` wrote in the kept review `text`, without its heading.
fn section_named<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let heading = format!("{SECTION}{name}\n");
    let from = if text.starts_with(&heading) {
        0
    } else {
        text.find(&format!("\n{heading}"))? + 1
    };
    let section = &text[from + heading.len()..];
    // The last section is followed by the review's own verdict line, which is not its.
    let section = match section.find(&format!("\n{SECTION}")) {
        Some(end) => &section[..end],
        None => section
            .trim_end()
            .rsplit_once('\n')
            .map_or("", |(own, _)| own),
    };
    Some(section.trim())
}

/// The one verdict a set of sessions comes to, when each gave `verdicts`: `None` when a session
/// gave none, ERROR when one said so, FAIL when any gave anything else but PASS, PASS otherwise.
pub fn verdicts_merge(verdicts: &[Option<Verdict>]) -> Option<Verdict> {
    let mut merged = Verdict::Pass;
    for verdict in verdicts {
        match verdict {
            None => return None,
            Some(Verdict::Pass) => {}
            Some(Verdict::Error) => merged = Verdict::Error,
            Some(_) if merged == Verdict::Pass => merged = Verdict::Fail,
            Some(_) => {}
        }
    }
    Some(merged)
}

/// What a review session is told about the reviews before it: its own findings that were not met,
/// and the diff since the commit the last review saw.
#[derive(Default, Clone, Copy)]
pub struct Earlier<'a> {
    pub findings: Option<&'a str>,
    pub since: Option<&'a str>,
}

/// What a review after the first is told about the diff since the last review.
const SINCE_RULES: &str = "# Changed since the last review\n\n\
    Review this diff. The change above is for reference. Raise a new Important finding only for a \
    defect this diff introduced: a defect that was already there when the last review read that \
    code is not raised, even in code this diff touches. A Critical finding is raised wherever it \
    is. Do not raise again a finding the previous review marked Fixed or Withdrawn, unless this \
    diff undid the fix. An earlier finding still open stays open.";

/// The prompt that has the harness review a change with one session. `ns eval run review` builds the
/// same one.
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
        let text = merge(&kept, false);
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

    #[test]
    fn a_review_that_fails_in_its_last_round_stops_for_a_person() {
        use Verdict::*;
        assert!(matches!(outcome(Pass, 5, 5), Outcome::Pass));
        assert!(matches!(outcome(Fail, 4, 5), Outcome::Fail));
        assert!(matches!(outcome(Fail, 5, 5), Outcome::MaxRounds));
        // A person sent it back to `build` after the last round: each round after it stops again.
        assert!(matches!(outcome(Fail, 6, 5), Outcome::MaxRounds));
        assert!(matches!(outcome(Fail, 1, 1), Outcome::MaxRounds));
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
            false,
        );
        let last = Some(last.as_str());
        // A diff of a doc reaches neither security nor anything else that judges code only.
        assert_eq!(
            kept(last, Some(DOC_EDIT), &EACH[1]),
            Some("safe\nVERDICT: PASS")
        );
        // A session whose areas the diff reaches runs, even after a pass.
        assert_eq!(kept(last, Some(DOC_EDIT), &EACH[2]), None);
        assert_eq!(kept(last, Some(CODE_EDIT), &EACH[1]), None);
        // A session that failed runs, whatever the diff reaches.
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
            false,
        );
        assert!(!judged(Some(&last), &GROUPS[0]));
        assert!(judged(Some(&last), &GROUPS[1]));
        assert!(judged(Some(&last), &GROUPS[2]));
        // A session with no section in the last review, or with no last review, never read it.
        assert!(!judged(Some(&last), &EACH[0]));
        assert!(!judged(None, &GROUPS[1]));
        let passed = merge(
            &[Section {
                focus: &GROUPS[0],
                text: found("fine\nVERDICT: PASS\n"),
            }],
            true,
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
            true,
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
            merge(&[a.clone(), b.clone()], false),
            "# Review session: Behavior\n\nall good\nVERDICT: PASS\n\n\
             # Review session: Requirements and tests\n\nbad\nVERDICT: FAIL\n\nVERDICT: FAIL\n"
        );
        assert_eq!(
            merge(&[a], true),
            "# Review session: Behavior\n\nall good\nVERDICT: PASS\n\nVERDICT: PASS\n"
        );
    }

    #[test]
    fn a_session_is_shown_only_its_own_unmet_findings() {
        let text = merge(
            &[
                Section {
                    focus: &GROUPS[0],
                    text: found("hole\nVERDICT: FAIL\n"),
                },
                Section {
                    focus: &GROUPS[1],
                    text: found("fine\nVERDICT: PASS\n"),
                },
                Section {
                    focus: &GROUPS[2],
                    text: found("hm\nVERDICT: INCONCLUSIVE\n"),
                },
            ],
            false,
        );
        assert_eq!(
            earlier_findings(&text, &GROUPS[0]).as_deref(),
            Some("hole\nVERDICT: FAIL")
        );
        assert_eq!(earlier_findings(&text, &GROUPS[1]), None);
        assert_eq!(
            earlier_findings(&text, &GROUPS[2]).as_deref(),
            Some("hm\nVERDICT: INCONCLUSIVE")
        );
        // A focus the review had no session for checks every session's findings that were not met.
        assert_eq!(
            earlier_findings(&text, &EACH[0]).as_deref(),
            Some("hole\nVERDICT: FAIL\n\nhm\nVERDICT: INCONCLUSIVE")
        );
        assert_eq!(
            earlier_findings("no sections\nVERDICT: FAIL\n", &GROUPS[0]),
            None
        );
    }

    #[test]
    fn a_finding_with_a_fix_level_is_passed_on_whole() {
        let finding = "src/a.rs:3 a path built from a string\nFix level: code\nDurable fix: a `RepoPath` type\nVERDICT: FAIL\n";
        let text = merge(
            &[Section {
                focus: &GROUPS[0],
                text: found(finding),
            }],
            false,
        );
        assert_eq!(
            earlier_findings(&text, &GROUPS[0]).as_deref(),
            Some(finding.trim_end())
        );
    }

    #[test]
    fn the_last_section_does_not_take_the_reviews_own_verdict() {
        let text = merge(
            &[
                Section {
                    focus: &GROUPS[0],
                    text: found("hole\nVERDICT: FAIL\n"),
                },
                Section {
                    focus: &GROUPS[1],
                    text: found("fine\nVERDICT: PASS\n"),
                },
            ],
            false,
        );
        assert_eq!(earlier_findings(&text, &GROUPS[1]), None);
    }

    #[test]
    fn any_session_that_is_not_a_pass_fails_the_review_and_one_without_a_verdict_leaves_none() {
        use Verdict::*;
        assert_eq!(verdicts_merge(&[Some(Pass), Some(Pass)]), Some(Pass));
        assert_eq!(verdicts_merge(&[Some(Pass), Some(Fail)]), Some(Fail));
        assert_eq!(
            verdicts_merge(&[Some(Inconclusive), Some(Pass)]),
            Some(Fail)
        );
        assert_eq!(verdicts_merge(&[Some(Fail), Some(Error)]), Some(Error));
        assert_eq!(verdicts_merge(&[Some(Error), Some(Fail)]), Some(Error));
        assert_eq!(verdicts_merge(&[Some(Fail), None]), None);
        assert_eq!(verdicts_merge(&[None]), None);
    }

    const SUMMARY: &str =
        "- `build.md` the defence is wrong\n- Fix level: prose\n- Fix in: summary";
    const CODE: &str = "- `a.rs:3` wrong\n- Fix level: code\n- Fix in: repository";

    /// What the session of `focus` said: `findings`, one after another, then `verdict`.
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
        let open = [said(
            &GROUPS[2],
            &["1. **Still open**: the leak.", SUMMARY],
            "VERDICT: FAIL",
        )];
        assert_eq!(fixable(&open), None);
        let inconclusive = [said(&GROUPS[2], &[SUMMARY], "VERDICT: INCONCLUSIVE")];
        assert_eq!(fixable(&inconclusive), None);
    }

    fn vote(confirmed: bool, reason: &str) -> Vote {
        let reason = reason.to_string();
        if confirmed {
            Vote::Confirmed(reason)
        } else {
            Vote::NotConfirmed(reason)
        }
    }

    #[test]
    fn a_verifier_votes_by_its_last_line_and_gives_its_reason_on_one_line() {
        assert_eq!(
            vote_parse("Read it.\nREASON: the loop\n  skips the last item\nCONFIRMED\n"),
            vote(true, "the loop")
        );
        assert_eq!(
            vote_parse("REASON:  the test   covers it\n\nNOT CONFIRMED\n"),
            vote(false, "the test covers it")
        );
        assert_eq!(vote_parse("NOT CONFIRMED"), vote(false, "no reason given"));
    }

    #[test]
    fn a_verifier_that_gives_no_answer_counts_as_confirming() {
        for reply in ["", "REASON: unsure\nMAYBE\n", "CONFIRMED.\n"] {
            let vote = vote_parse(reply);
            assert_eq!(vote, Vote::Unanswered, "{reply}");
            assert!(vote.confirms());
            assert_eq!(vote.to_string(), "no answer, so it counts as confirmed");
        }
    }

    /// The votes on one finding when its verifiers would answer `answers`, in order, and how many
    /// verifiers ran in each batch.
    fn asked(answers: &[Vote]) -> (Vec<Vote>, Vec<usize>) {
        let mut answers_left = answers.iter().cloned();
        let mut batches = Vec::new();
        let votes = votes_collect(1, answers.len() as u32, |batch| {
            batches.push(batch.len());
            Ok(answers_left.by_ref().take(batch.len()).collect())
        })
        .unwrap();
        (votes.into_iter().next().unwrap(), batches)
    }

    #[test]
    fn a_verifier_is_left_out_only_when_every_verifier_would_give_the_same_result() {
        let kinds = [vote(true, "y"), vote(false, "n"), Vote::Unanswered];
        for verifiers in 1..=5 {
            for pattern in 0..3_usize.pow(verifiers) {
                let answers: Vec<Vote> = (0..verifiers)
                    .map(|i| kinds[pattern / 3_usize.pow(i) % 3].clone())
                    .collect();
                let (votes, _) = asked(&answers);
                // What the votes of every verifier say, counted here on its own.
                let yes = answers.iter().filter(|v| **v != kinds[1]).count();
                assert_eq!(
                    majority_confirms(&votes),
                    yes * 2 > answers.len(),
                    "{answers:?} stopped at {votes:?}"
                );
            }
        }
    }

    #[test]
    fn a_third_verifier_runs_only_when_the_first_two_disagree_or_one_gives_no_answer() {
        let (y, n, none) = (vote(true, "y"), vote(false, "n"), Vote::Unanswered);
        for (first, second, batches) in [
            (&y, &y, vec![2]),
            (&n, &n, vec![2]),
            (&y, &n, vec![2, 1]),
            (&n, &y, vec![2, 1]),
            (&none, &y, vec![2, 1]),
            (&n, &none, vec![2, 1]),
            (&none, &none, vec![2, 1]),
        ] {
            for third in [&y, &n, &none] {
                let answers = [first.clone(), second.clone(), third.clone()];
                assert_eq!(asked(&answers).1, batches, "{answers:?}");
            }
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
             confirmed, r1 | confirmed, r2 | not confirmed, r3\n\n\
             - `b.rs:9` a guess\n- Fix level: none\n\
             - Verification: not confirmed (1 of 3 verifiers confirmed it): \
             confirmed, s1 | not confirmed, s2 | not confirmed, s3\n\n\
             VERDICT: FAIL\n"
        );
    }

    #[test]
    fn a_session_none_of_whose_findings_is_confirmed_passes_and_keeps_them_marked() {
        let got = verified(
            TWO,
            &[vec![vote(false, "no")], vec![vote(false, "nor this")]],
        );
        assert_eq!(
            got,
            "Looked hard.\n\n- `a.rs:3` wrong\n- Fix level: code\n\
             - Verification: not confirmed (0 of 1 verifiers confirmed it): not confirmed, no\n\n\
             - `b.rs:9` a guess\n- Fix level: none\n\
             - Verification: not confirmed (0 of 1 verifiers confirmed it): not confirmed, nor this\n\n\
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
        let got = verified(one, &[vec![vote(true, "y"), vote(false, "n")]]);
        assert!(got.contains("not confirmed (1 of 2 verifiers confirmed it)"));
        assert!(got.ends_with(PASS_LINE_END));
    }

    const PASS_LINE_END: &str = "VERDICT: PASS\n";

    #[test]
    fn a_session_with_an_earlier_finding_still_open_or_no_finding_keeps_its_fail() {
        let open = "## Earlier findings\n\n1. **Still open**: the leak.\n\n\
                    - `a.rs:3` wrong\n- Fix level: code\n\nVERDICT: FAIL\n";
        let got = verified(open, &[vec![vote(false, "no")]]);
        assert!(got.contains("- Verification: not confirmed"), "{got}");
        assert!(got.ends_with("VERDICT: FAIL\n"), "{got}");
        assert_eq!(
            verified("bad\nVERDICT: FAIL\n", &[]),
            "bad\nVERDICT: FAIL\n"
        );
    }

    #[test]
    fn a_session_that_ends_in_error_is_not_turned_into_a_pass() {
        let broke = "- `a.rs:3` wrong\n- Fix level: code\n\nbroke\nVERDICT: ERROR\n";
        let got = verified(broke, &[vec![vote(false, "no")]]);
        assert_eq!(
            got,
            "- `a.rs:3` wrong\n- Fix level: code\n\
             - Verification: not confirmed (0 of 1 verifiers confirmed it): not confirmed, no\n\n\
             broke\nVERDICT: ERROR\n"
        );
    }

    #[test]
    fn a_finding_that_says_still_open_in_plain_text_can_be_passed() {
        let plain =
            "- Still open: the handle is never closed\n- Fix level: code\n\nVERDICT: FAIL\n";
        let got = verified(plain, &[vec![vote(false, "no")]]);
        assert!(got.ends_with(PASS_LINE_END), "{got}");
    }

    #[test]
    fn findings_that_read_the_same_are_each_marked_so_none_confirmed_passes() {
        let twins =
            "### 1. one\n\n**Fix level:** `code`\n\n### 1. one\n\n**Fix level:** `code`\n\n\
                     VERDICT: FAIL\n";
        let got = verified(twins, &[vec![vote(false, "a")], vec![vote(false, "b")]]);
        assert_eq!(
            got,
            "### 1. one\n\n**Fix level:** `code`\n\
             - Verification: not confirmed (0 of 1 verifiers confirmed it): not confirmed, a\n\n\
             ### 1. one\n\n**Fix level:** `code`\n\
             - Verification: not confirmed (0 of 1 verifiers confirmed it): not confirmed, b\n\n\
             No finding of this session was confirmed, so it passes.\nVERDICT: PASS\n"
        );
        let kept = [Section {
            focus: &GROUPS[0],
            text: got,
        }];
        let text = merge(&kept, true);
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
            false,
        );
        Rounds::new(tmp.path(), "7", "review").keep(&text).unwrap();
        assert_eq!(
            open_findings_note(tmp.path(), "7").unwrap(),
            "Review still found the work wanting after its last round, as `[review] max_rounds` \
             counts them, so this unit stops here for a person to decide. These findings are open:\n\n\
             ## Behavior\n\nLooked hard.\n\n\
             - `a.rs:3` wrong\n- Fix level: code\n\
             - Verification: confirmed (1 of 1 verifiers confirmed it): confirmed, y\n\n\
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
        Rounds::new(tmp.path(), "7", "verify").keep("x").unwrap();
        crate::states::scope::keep(tmp.path(), "7", 1, &narrowed).unwrap();
        let note = open_findings_note(tmp.path(), "7").unwrap();
        assert!(
            note.contains("`accepted-with-findings`. No full verification has run since"),
            "{note}"
        );
    }

    #[test]
    fn a_review_whose_findings_cannot_be_told_apart_is_given_whole() {
        let tmp = tempfile::tempdir().unwrap();
        let text = merge(
            &[Section {
                focus: &GROUPS[0],
                text: found("no list\nVERDICT: FAIL\n"),
            }],
            false,
        );
        Rounds::new(tmp.path(), "7", "review").keep(&text).unwrap();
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
        let text = merge(&kept, false);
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
            false,
        );
        let earlier = earlier_findings(&text, &GROUPS[0]).unwrap();
        assert!(earlier.contains("`a.rs:3` wrong"), "{earlier}");
        assert!(!earlier.contains("`b.rs:9`"), "{earlier}");
    }

    #[test]
    fn a_verifier_is_shown_the_rules_the_finding_the_unit_the_build_the_change_and_the_standards() {
        let checked = Checked {
            focus: &GROUPS[1],
            title: "T",
            body: "B",
            build: "built",
            diff: "DIFF",
            standards: "STD",
        };
        let got = verifier_prompt(&checked, "- `a.rs:3` wrong\n- Fix level: code");
        assert!(got.starts_with("# Check one review finding\n\n"), "{got}");
        assert!(got.contains("You did not raise it"));
        assert!(got.contains("exactly `CONFIRMED` or `NOT CONFIRMED`"));
        assert!(got.ends_with(
            "# The finding, from the Requirements and tests session\n\n\
             - `a.rs:3` wrong\n- Fix level: code\n\n# The unit\n\n## T\n\nB\n\n\
             # The build summary\n\nbuilt\n\n# The change\n\nDIFF\n\n\
             # The coding standards\n\nSTD"
        ));
    }
}
