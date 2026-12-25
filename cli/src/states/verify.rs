use anyhow::{Context as _, Result};

use std::path::Path;

use super::resolution::{self, Lap};
use super::rounds::Rounds;
use super::scope::{self, Record, Scope};
use super::verdict::{self, RequirementVerdict, Verdict};
use super::{base, check, findings, passed, Context, Done};
use crate::artifact;
use crate::checks;
use crate::manifest::{self, Place};
use crate::policies;
use crate::runlog::RunLog;
use crate::skill;
use crate::state::{Outcome, State};
use crate::ui::{self, Ui};
use crate::vcs::Before;

/// Has the harness check the build against the unit's description by running it. See
/// [`check::run`] for how it ends. Every verification is kept as `verify-<n>.md`, and each one after
/// the first is shown the last one with a verdict, whatever it was, under the commit it judged, so
/// a verification after any rework can carry forward a PASS the rework did not touch, unless the
/// [`Lap`] asks for a full one. The run log says whether each was full or narrowed, and why. A
/// verification that is inconclusive
/// right after an inconclusive one leaves the unit unprovable, so it is stuck. A requirement only
/// the merge can show does not count against the verdict: it is left outstanding, and
/// [`after_merge`](super::after_merge) checks it once the change has merged.
pub fn run(ctx: &mut Context) -> Result<Done> {
    let dir = ctx
        .workspace
        .as_ref()
        .context("verify ran before setup made a workspace")?
        .path
        .clone();
    let id = ctx.unit.to_string();
    let unit = crate::forge::unit_described_get(ctx.forge.as_ref(), &dir, ctx.unit)?;
    let build = artifact::read(&dir, &id, "build.md")?;
    let skill = skill::load_for_unit(skill::VERIFY)?;
    let verifications = Rounds::new(&dir, &id, "verify");
    let previous = verifications.last_unmet();
    let judged = ctx.vcs.workspace_head_find(&dir)?;
    let root = ctx.vcs.root_find(&ctx.from)?;
    let checked = base::judged(ctx, State::Verify, &judged)?;
    let refused = base::refused(ctx, &root, &dir, &id, &checked)?;
    let base = checked.commit();
    // From the base, not the workspace, whose pages the unit may have changed.
    let policies = policies::read_at(ctx.vcs.as_ref(), &dir, &base)?;
    let skill = format!("{skill}\n\n{}", policies::section(&policies, "verify"));
    let touched = match manifest::ui_read(&root)? {
        Some(ui) => {
            let files = ctx.vcs.files_changed(&dir, &base, &judged)?;
            let touched = ui.touched(&files)?;
            (!touched.is_empty()).then_some((ui, touched))
        }
        None => None,
    };
    // Whatever the change, the screenshots left are this verification's, so `review` and `ship`
    // never show an earlier one's of a page the build has changed since, or of a UI it no longer touches.
    ui::screenshots_clear(&dir, &id)?;
    let shown = touched
        .as_ref()
        .map(|(ui, files)| ui_section(ui, files, &id))
        .unwrap_or_default();
    let lap = resolution::lap_read(ctx.vcs.as_ref(), &dir, &id, &base);
    // A session that moved the base may have moved it for what a narrowed verification leaves out.
    let whole = (refused && verifications.so_far() > 0).then(|| Lap::FixFull {
        why: "the unit's recorded base was refused, so nothing is carried forward".into(),
    });
    let asked = asked(whole.as_ref().or(lap.as_ref()), &dir, &id, &judged);
    passed::as_built_check(ctx, &dir, &id, &judged)?;
    let outcome = check::run(
        ctx,
        State::Verify,
        Place::Verify,
        true,
        prompt(
            &skill,
            &unit.title,
            &unit.body,
            &build,
            asked.earlier.as_deref(),
        ) + &checks_section(&dir, &id, &judged)?
            + &asked.section
            + &shown,
    )?;
    let mut outcome = outcome;
    let mut text = artifact::read(&dir, &id, "evidence.md")?;
    if let Some(problem) = asked.carried_wrongly(&text) {
        return Err(check::went_wrong(&dir, &id, &unjudged(&text), &problem)?);
    }
    if let (Outcome::Pass, Some(failed)) = (&outcome, pass_refused(&text)) {
        text = failed;
        artifact::write(&dir, &id, "evidence.md", &text)?;
        outcome = Outcome::Fail;
    }
    if let (Outcome::Pass, Some((_, files))) = (&outcome, &touched) {
        if ui::screenshots_list(&dir, &id)?.images.is_empty() && !verdict::declares_no_page(&text) {
            // The build may be right: it is the verification that did not look at the pages.
            return Err(check::went_wrong(
                &dir,
                &id,
                &unjudged(&text),
                &format!(
                    "the change touches the UI in {}, but the verification passed with no screenshot in `{}/` and no `{}` line",
                    files.join(", "),
                    ui::screenshots_dir(&id).display(),
                    verdict::NO_PAGE_FORMAT
                ),
            )?);
        }
    }
    if let (
        Outcome::Inconclusive,
        Some((
            Ui {
                tests: Some(tests), ..
            },
            _,
        )),
    ) = (&outcome, &touched)
    {
        if let Some(back) = screenshots_missing(&text, tests) {
            text = back;
            artifact::write(&dir, &id, "evidence.md", &text)?;
            outcome = Outcome::Fail;
        }
    }
    // The full verification a review asked for goes on to `ship`, unless the commit changed since
    // that review.
    let log = RunLog::open(ctx.vcs.as_ref(), &root)?;
    let reviewed = matches!(lap, Some(Lap::BeforeShip { .. }))
        && log.judged(&id)?.reviewed.as_ref() == Some(&judged);
    let kept = verifications.keep(&judged_named(&judged, &text))?;
    let round = verifications.so_far();
    let (scope, why) = asked.done(&text);
    let record = Record {
        judged: Before {
            base,
            head: judged.clone(),
        },
        scope,
    };
    scope::keep(&dir, &id, round, &record)?;
    log.append(&serde_json::json!({
        "unit": id, "state": "verify", "round": round, "scope": scope.name(), "why": why,
        "judged": judged, "base": record.judged.base, "verdict": verdict::parse(&text).as_ref().map(Verdict::word),
    }))?;
    let stop = stops(previous.as_deref());
    let mut facts = super::Facts::check(
        verdict::parse(&text),
        findings::verification(&text).len(),
        &kept,
    );
    let left: Vec<String> = outstanding(&text).into_iter().map(|o| o.id).collect();
    facts.outstanding = (!left.is_empty()).then_some(left);
    Ok(Done {
        outcome: match outcome {
            Outcome::Inconclusive if stop => Outcome::Unprovable,
            Outcome::Pass if reviewed => Outcome::Unchanged,
            other => other,
        },
        facts,
    })
}

/// What a verification is asked to prove, and what it is shown of those before it.
struct Asked {
    scope: Scope,
    why: String,
    /// The last verification, shown for its findings.
    earlier: Option<String>,
    section: String,
    /// The verifications it may carry a requirement forward from, the last first.
    from: Vec<String>,
}

/// What the verification of the commit `judged` on `lap` is asked to prove.
fn asked(lap: Option<&Lap>, dir: &Path, id: &str, judged: &str) -> Asked {
    let verifications = Rounds::new(dir, id, "verify");
    let last = verifications
        .last()
        .filter(|text| verdict::parse(text).is_some());
    let full = |why: &str| Asked {
        scope: Scope::Full,
        why: why.to_string(),
        earlier: verifications.last_unmet(),
        section: resolution::whole_section(why),
        from: Vec::new(),
    };
    // The verification that passed is shown once, in its own section. A run since that did not
    // pass, such as an inconclusive one, is still shown above for its findings.
    let narrowed = |why: &str, verified: usize, section: &dyn Fn(&str) -> String| {
        verifications.nth(verified).map(|text| {
            let earlier = last.clone().filter(|e| *e != text);
            Asked {
                scope: Scope::Narrowed,
                why: why.to_string(),
                section: section(&text),
                from: earlier.iter().cloned().chain([text]).collect(),
                earlier,
            }
        })
    };
    let unread = "ns could not read the verification that passed";
    match lap {
        Some(Lap::Short {
            why,
            comparison,
            brought,
            passed,
            ..
        }) => narrowed(why, passed.verified, &|text| {
            resolution::verify_section(text, comparison, brought)
        })
        .unwrap_or_else(|| full(unread)),
        Some(Lap::Fix {
            why,
            change,
            verified,
        }) => narrowed(why, *verified, &|text| {
            resolution::fix_section(text, change)
        })
        .unwrap_or_else(|| full(unread)),
        Some(Lap::Full { why } | Lap::FixFull { why } | Lap::BeforeShip { why }) => full(why),
        None => {
            let before = scope::read(dir, id, verifications.so_far());
            let (scope, why) = match (&last, before) {
                (None, _) => (Scope::Full, "no earlier verification to carry forward from"),
                (Some(_), Some(before)) if before.judged.head == judged => (
                    before.scope,
                    "it judges the commit the last verification judged",
                ),
                (Some(_), _) => (
                    Scope::Narrowed,
                    "it may carry forward what the last verification proved and the change since \
                     does not reach",
                ),
            };
            Asked {
                scope,
                why: why.to_string(),
                from: last.iter().cloned().collect(),
                earlier: last,
                section: String::new(),
            }
        }
    }
}

impl Asked {
    /// What is wrong with what `text` carries forward: a requirement that did not pass in the last
    /// verification of `from` that judged it, or that none of them judged, or one without the
    /// CHECK or AFTER MERGE lines it had there, which `ship` and the checks after the merge read
    /// from the last verification alone. `None` when nothing is.
    fn carried_wrongly(&self, text: &str) -> Option<String> {
        let judged: Vec<_> = self
            .from
            .iter()
            .flat_map(|text| verdict::requirements(text))
            .collect();
        let (mut unproven, mut lost) = (Vec::new(), Vec::new());
        for r in verdict::requirements(text) {
            if !r.carried_forward() {
                continue;
            }
            let earlier = judged.iter().find(|e| e.id() == r.id());
            match earlier.filter(|e| e.met()) {
                None => unproven.push(r.id().to_string()),
                Some(e) if e.after_merge().is_some() && r.after_merge().is_none() => {
                    lost.push(r.id().to_string())
                }
                Some(e) if e.checks().iter().any(|c| !r.checks().contains(c)) => {
                    lost.push(r.id().to_string())
                }
                Some(_) => {}
            }
        }
        if !unproven.is_empty() {
            return Some(format!(
                "it carried forward {}, which the verification it carries from did not prove, or \
                 which this one was to prove again",
                unproven.join(", ")
            ));
        }
        (!lost.is_empty()).then(|| {
            format!(
                "it carried forward {} without the CHECK or AFTER MERGE lines it had, which must \
                 be written again",
                lost.join(", ")
            )
        })
    }

    /// Whether the verification that said `text` was full or narrowed, and why. One asked to be
    /// narrowed is full when it says it proved every requirement and carried none forward.
    fn done(&self, text: &str) -> (Scope, String) {
        let carried = || {
            verdict::requirements(text)
                .iter()
                .any(|r| r.carried_forward())
        };
        match (self.scope, verdict::proved_all(text)) {
            (Scope::Narrowed, Some(why)) if !carried() => (
                Scope::Full,
                format!("the verification proved every requirement again: {why}"),
            ),
            (scope, _) => (scope, self.why.clone()),
        }
    }
}

/// `text` without its verdict lines.
fn unjudged(text: &str) -> String {
    let said: Vec<&str> = text
        .lines()
        .filter(|l| !verdict::is_verdict_line(l))
        .collect();
    said.join("\n")
}

/// What a verification of `commit` is told of the repository's checks: when their last run
/// passed on it, not to run them again. Nothing when they did not, or ran on another commit.
fn checks_section(dir: &Path, unit: &str, commit: &str) -> Result<String> {
    if !checks::passed_on(dir, unit, commit)? {
        return Ok(String::new());
    }
    Ok(format!(
        "\n# The repository's checks\n\nns ran the repository's checks on `{commit}`, the commit \
         you judge, and they passed. Do not run the repository's check parts again, in the \
         workspace or in a copy of it: run only what a requirement's proof needs, such as a named \
         test or a live run.\n"
    ))
}

/// The evidence kept as `verify-<n>.md`: the evidence under a first line naming the commit it
/// judged, so the next verification can diff against it to see what the rework touched.
fn judged_named(commit: &str, text: &str) -> String {
    format!("Judged commit: {commit}\n\n{text}")
}

/// Whether an inconclusive verification sticks the unit now rather than running `verify` again:
/// the previous verification was inconclusive too.
fn stops(previous: Option<&str>) -> bool {
    previous.is_some_and(|p| verdict::parse(p) == Some(Verdict::Inconclusive))
}

/// The failing evidence a passing verification becomes when ns cannot read the verdict of one
/// of its requirements, Must, Should or Could, that mentions a check, so `ship` would not know a
/// check to wait on. The same requirements `deferred` reads. None when it can read them all.
fn pass_refused(text: &str) -> Option<String> {
    let unreadable: Vec<String> = verdict::requirements(text)
        .into_iter()
        .filter(|r| r.verdict == Some(RequirementVerdict::Unreadable))
        .map(|r| r.section)
        .collect();
    if unreadable.is_empty() {
        return None;
    }
    let kept: Vec<&str> = text
        .lines()
        .filter(|l| !verdict::is_verdict_line(l))
        .collect();
    Some(format!(
        "{}\n\nThe verification passed, but ns cannot read the verdict of these requirements. \
         A requirement left to a check has the line {} alone, after a PASS line or none. Reword \
         any other line that has the word CHECK, a PASS line included, and drop a CHECK line that \
         follows a FAIL or INCONCLUSIVE line.\n\n{}\n{}\n",
        kept.join("\n").trim_end(),
        verdict::CHECK_FORMAT,
        unreadable.join("\n\n"),
        Verdict::Fail.line()
    ))
}

/// The failing evidence an inconclusive verification becomes when the repository's browser tests,
/// run with `tests`, are the only reason: every Must requirement it left unproven says, on a
/// `MISSING SCREENSHOT:` line, which step they take no screenshot of. Nothing in the workspace
/// could change that but the tests, so the unit goes back to `build` with the steps named, which
/// is where a screenshot is added. None when any requirement is unproven for another reason.
fn screenshots_missing(text: &str, tests: &str) -> Option<String> {
    let mut steps = Vec::new();
    for r in verdict::requirements(text)
        .into_iter()
        .filter(|r| !r.should_or_could)
    {
        match r.verdict {
            Some(RequirementVerdict::Inconclusive) => {
                let found = verdict::missing_screenshots(&r.section);
                if found.is_empty() {
                    return None;
                }
                steps.extend(found);
            }
            Some(RequirementVerdict::Unreadable) => return None,
            Some(
                RequirementVerdict::Pass
                | RequirementVerdict::Fail
                | RequirementVerdict::AfterMerge
                | RequirementVerdict::Check(_),
            )
            | None => {}
        }
    }
    if steps.is_empty() {
        return None;
    }
    let kept: Vec<&str> = text
        .lines()
        .filter(|l| !verdict::is_verdict_line(l))
        .collect();
    let listed: String = steps.iter().map(|s| format!("- {s}\n")).collect();
    Some(format!(
        "{}\n\nThe repository's browser tests, run with `{tests}`, take no screenshot of these steps, \
         so the requirements about them could not be proven. Add the screenshots to the browser \
         tests, so verification can copy them:\n\n{listed}\n{}\n",
        kept.join("\n").trim_end(),
        Verdict::Fail.line()
    ))
}

/// What a human needs to unstick a unit verify could not prove: the sections of the last
/// verification that are inconclusive (leaving out those under `Not proven (Should, Could)`), each with what would make it checkable. The whole
/// verification when none can be told apart.
pub fn unproven_note(dir: &Path, unit: &str) -> Result<String> {
    let text = last_read(dir, unit)?;
    let unproven = unproven_sections(&text);
    let body = if unproven.is_empty() {
        text.trim().to_string()
    } else {
        unproven.join("\n\n")
    };
    Ok(format!(
        "Verification could not prove these Must requirements, so this unit is stuck and a person looks first. \
         Each says what would make it checkable.\n\n{body}\n"
    ))
}

/// The Must requirements the last verification left unproven, one section each, as
/// `unproven_note` words them. An empty list when none can be told apart; an error when the unit has no verification to read.
pub fn unproven_list(dir: &Path, unit: &str) -> Result<Vec<String>> {
    Ok(unproven_sections(&last_read(dir, unit)?))
}

/// A requirement the last verification left to a check of the change request: the check's name
/// and the requirement's section of the verification.
#[derive(Debug, PartialEq, Eq)]
pub struct Deferred {
    pub check: String,
    pub section: String,
}

/// The requirements the last verification of the unit left to a check of the change request,
/// one for each ``CHECK `<name>`: <why>`` line of a requirement's section. None when the unit has
/// no verification, as a unit taken over from a person has.
pub fn deferred_list(dir: &Path, unit: &str) -> Result<Vec<Deferred>> {
    if Rounds::new(dir, unit, "verify").so_far() == 0 {
        return Ok(Vec::new());
    }
    Ok(deferred(&last_read(dir, unit)?))
}

fn deferred(text: &str) -> Vec<Deferred> {
    verdict::requirements(text)
        .into_iter()
        .flat_map(|r| match r.verdict {
            Some(RequirementVerdict::Check(checks)) => checks
                .into_iter()
                .map(|check| Deferred {
                    check,
                    section: r.section.clone(),
                })
                .collect(),
            Some(
                RequirementVerdict::Pass
                | RequirementVerdict::Fail
                | RequirementVerdict::Inconclusive
                | RequirementVerdict::AfterMerge
                | RequirementVerdict::Unreadable,
            )
            | None => Vec::new(),
        })
        .collect()
}

/// A requirement with a part only the merge can show, which the verification left to be checked
/// once the change has merged: what its heading calls it, its `AFTER MERGE` line and its section.
#[derive(Debug, PartialEq, Eq)]
pub struct Outstanding {
    pub id: String,
    pub line: String,
    pub section: String,
}

/// The requirements the last verification of the unit left outstanding. None when the unit has no
/// verification, as a unit taken over from a person has.
pub fn outstanding_list(dir: &Path, unit: &str) -> Result<Vec<Outstanding>> {
    if Rounds::new(dir, unit, "verify").so_far() == 0 {
        return Ok(Vec::new());
    }
    Ok(outstanding(&last_read(dir, unit)?))
}

fn outstanding(text: &str) -> Vec<Outstanding> {
    verdict::requirements(text)
        .into_iter()
        .filter_map(|r| {
            Some(Outstanding {
                id: r.id().to_string(),
                line: r.after_merge()?.to_string(),
                section: r.section.clone(),
            })
        })
        .collect()
}

fn last_read(dir: &Path, unit: &str) -> Result<String> {
    let n = Rounds::new(dir, unit, "verify").so_far();
    artifact::read(dir, unit, &format!("verify-{n}.md"))
}

/// The Must sections the verification left INCONCLUSIVE, or whose CHECK line ns
/// could not read, each of those saying so. Nothing under `Not proven (Should, Could)` goes in:
/// a Should or Could does not stick the unit.
fn unproven_sections(text: &str) -> Vec<String> {
    verdict::requirements(text)
        .into_iter()
        .filter(|r| !r.should_or_could)
        .filter_map(|r| match r.verdict {
            Some(RequirementVerdict::Inconclusive) => Some(r.section),
            Some(RequirementVerdict::Unreadable) => Some(format!(
                "{}\n\nns could not read this requirement's CHECK line. A requirement left to a \
                 check has the line {} alone, after a PASS line or none.",
                r.section,
                verdict::CHECK_FORMAT
            )),
            Some(
                RequirementVerdict::Pass
                | RequirementVerdict::Fail
                | RequirementVerdict::AfterMerge
                | RequirementVerdict::Check(_),
            )
            | None => None,
        })
        .collect()
}

/// What a verification of a change that touches the UI in `files` is told: which files, how to
/// show their pages, and where to keep what it saw.
fn ui_section(ui: &Ui, files: &[String], unit: &str) -> String {
    let dir = ui::screenshots_dir(unit).display().to_string();
    let listed: String = files.iter().map(|f| format!("- `{f}`\n")).collect();
    let app = ui.app.as_ref().map(|app| {
        let setup = app
            .setup
            .as_ref()
            .map(|setup| format!(", then make it ready with `{setup}`"))
            .unwrap_or_default();
        format!(
            "Start the app in the background with `{}` and wait until `{}` answers{setup}. Stop it \
             when you are done, and remove what it wrote into the workspace that git does not \
             ignore.",
            app.start, app.url
        )
    });
    let drive = match (&ui.tests, app) {
        (Some(tests), app) => format!(
            "{}Run the repository's own browser tests with `{tests}`, and copy the screenshots \
             they take of these pages into `{dir}/`. Do not drive a browser yourself: when the \
             tests take no screenshot of a page the change touches, the requirement about it is \
             INCONCLUSIVE, and says that a test that takes one would prove it. Give each such step \
             its own line, `{missing}`, in that requirement's section.",
            app.map(|a| format!("{a} ")).unwrap_or_default(),
            missing = verdict::MISSING_SCREENSHOT_FORMAT
        ),
        (None, Some(app)) => format!(
            "{app} Drive the pages with Playwright {pin}, installed in a temporary directory \
             outside the workspace (`npm install --prefix \"$tmp\" playwright@{pin}`, then \
             `\"$tmp/node_modules/.bin/playwright\" install chromium`), headless, from a script \
             you write there too.",
            pin = ui::PLAYWRIGHT
        ),
        // `manifest::ui_read` gives a UI one way or the other to show its pages.
        (None, None) => String::new(),
    };
    format!(
        "\n# The UI\n\nThis change touches the repository's UI in these files:\n\n{listed}\n\
         Open each page these files change, as a person would, and go through the actions the \
         requirements name. {drive}\n\n\
         When a file changes no page of its own, such as a deleted page, take a screenshot of a \
         page that shows the effect, such as the one that linked to it. Only when no page shows \
         what any of these files change, such as a README or a test among them, take no screenshot \
         and write the line `{no_page}` alone in your reply, saying why.\n\n\
         Save a screenshot of each page, and of each step that changes what it shows, as a PNG in \
         `{dir}/`, named for the page and the step, such as `login-submitted.png`. Write the \
         browser console's errors, each with the page it came from, to `{dir}/{console}`, or the \
         word `None` when there were none.\n\n\
         A requirement about the UI is proven by the page as you saw it, not by reading the code. \
         A page that does not load, answers with an error or throws in the console is a FAIL, \
         and its section names the page's address. `ns` shows the screenshots to the review and \
         in the change request; a verification that passes with no screenshot and no \
         `{no_page}` line goes wrong and runs again.\n",
        console = ui::CONSOLE,
        no_page = verdict::NO_PAGE_FORMAT
    )
}

pub(crate) fn prompt(
    skill: &str,
    title: &str,
    body: &str,
    build: &str,
    previous: Option<&str>,
) -> String {
    let previous = previous
        .map(|text| format!("\n# Findings from the previous verification\n\n{text}"))
        .unwrap_or_default();
    format!(
        "{}\n\n# The unit\n\n## {title}\n\n{body}\n\n# The build summary\n\n{build}\n{previous}",
        skill
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checks_ran(dir: &Path, commit: &str, passed: bool) {
        let report = checks::Report {
            passed,
            cached: false,
            output: String::new(),
        };
        checks::last_run_keep(dir, "7", commit, Some(&report)).unwrap();
    }

    #[test]
    fn a_verification_of_the_commit_the_checks_passed_on_is_told_not_to_run_them() {
        let tmp = tempfile::tempdir().unwrap();
        checks_ran(tmp.path(), "abc", true);
        let section = checks_section(tmp.path(), "7", "abc").unwrap();
        assert!(
            section.starts_with("\n# The repository's checks\n\n"),
            "{section}"
        );
        assert!(
            section.contains(
                "ns ran the repository's checks on `abc`, the commit you judge, and they passed."
            ),
            "{section}"
        );
        assert!(
            section.contains(
                "Do not run the repository's check parts again, in the workspace or in a copy of \
                 it: run only what a requirement's proof needs, such as a named test or a live run."
            ),
            "{section}"
        );
    }

    #[test]
    fn a_verification_is_told_nothing_of_checks_that_failed_or_passed_on_another_commit() {
        let tmp = tempfile::tempdir().unwrap();
        checks_ran(tmp.path(), "abc", false);
        assert_eq!(checks_section(tmp.path(), "7", "abc").unwrap(), "");
        checks_ran(tmp.path(), "def", true);
        assert_eq!(checks_section(tmp.path(), "7", "abc").unwrap(), "");
    }

    #[test]
    fn a_requirement_left_to_a_check_names_the_check() {
        let text = "### R1\nPASS: ran it\n\n### R2\n- **CHECK** `Check`: the job only runs on the forge\n\n### R3\nCHECK `release / build`\n\n## Workarounds\nNone\nVERDICT: PASS\n";
        assert_eq!(
            deferred(text),
            [
                Deferred {
                    check: "Check".to_string(),
                    section: "### R2\n- **CHECK** `Check`: the job only runs on the forge"
                        .to_string(),
                },
                Deferred {
                    check: "release / build".to_string(),
                    section: "### R3\nCHECK `release / build`".to_string(),
                },
            ]
        );
    }

    #[test]
    fn a_requirement_left_to_two_checks_is_left_to_each() {
        let text = "### R1\nCHECK `lint`: forge\nCHECK `e2e`: forge\nVERDICT: PASS\n";
        let section = "### R1\nCHECK `lint`: forge\nCHECK `e2e`: forge".to_string();
        assert_eq!(
            deferred(text),
            [
                Deferred {
                    check: "lint".to_string(),
                    section: section.clone(),
                },
                Deferred {
                    check: "e2e".to_string(),
                    section,
                },
            ]
        );
    }

    #[test]
    fn a_check_line_with_no_name_leaves_nothing_to_a_check() {
        let text = "### R1\nCHECK: the forge\n\n### R4\nCHECKED by hand in `ci`\n\n### R2\nCHECK ``: empty\n\n### R3\nPASS: `ci` ran\nVERDICT: PASS\n";
        assert_eq!(deferred(text), []);
    }

    #[test]
    fn an_unreadable_check_under_not_proven_is_refused_like_a_must() {
        let should = "### R1\nPASS: ran it\n\n## Not proven (Should, Could)\n\n### R2\nCHECK: forge\n\n## Workarounds\nNone\nVERDICT: PASS\n";
        assert_eq!(
            pass_refused(should).unwrap(),
            "### R1\nPASS: ran it\n\n## Not proven (Should, Could)\n\n### R2\nCHECK: forge\n\n## Workarounds\nNone\n\n\
             The verification passed, but ns cannot read the verdict of these requirements. \
             A requirement left to a check has the line CHECK `<name>`: <why> alone, after a \
             PASS line or none. Reword any other line that has the word CHECK, a PASS line \
             included, and drop a CHECK line that follows a FAIL or INCONCLUSIVE \
             line.\n\n\
             ### R2\nCHECK: forge\nVERDICT: FAIL\n"
        );
        let must =
            "### R1\nPASS: ran it\n\n### R2\nCHECK: forge\n\n## Workarounds\nNone\nVERDICT: PASS\n";
        assert!(pass_refused(must).is_some());
        assert_eq!(pass_refused("### R1\nPASS: ran it\nVERDICT: PASS\n"), None);
    }

    #[test]
    fn a_pass_with_a_check_line_and_a_name_holding_check_in_its_proof_is_not_refused() {
        let text = "### R3\nPASS: `env -u IOF_CHECK_SKIP scripts/check.sh zephyr` exited 0, with \
                    `PASS build_sample_freertos_serial`.\nCHECK `Zephyr`: only the change \
                    request's own run shows that CI builds the sample.\n\n### R4\nPASS: ran it\n\n\
                    ## Workarounds\nNone\nVERDICT: PASS\n";
        assert_eq!(pass_refused(text), None);
        assert_eq!(deferred(text)[0].check, "Zephyr");
    }

    #[test]
    fn a_check_after_an_inconclusive_under_not_proven_is_refused() {
        for section in [
            "INCONCLUSIVE: CHECK e2e would show it",
            "INCONCLUSIVE: no runner here\nCHECK `e2e`: only the forge runs the job",
        ] {
            let text = format!(
                "### R1\nPASS: ran it\n\n## Not proven (Should, Could)\n\n### R2\n{section}\n\n\
                 ## Workarounds\nNone\nVERDICT: PASS\n"
            );
            assert!(
                pass_refused(&text)
                    .is_some_and(|t| t.ends_with(&format!("### R2\n{section}\nVERDICT: FAIL\n"))),
                "{section}"
            );
        }
    }

    #[test]
    fn a_unit_with_no_verification_leaves_nothing_to_a_check() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(deferred_list(tmp.path(), "7").unwrap(), []);
    }

    #[test]
    fn the_last_verification_says_what_is_left_to_a_check() {
        let tmp = tempfile::tempdir().unwrap();
        let rounds = Rounds::new(tmp.path(), "7", "verify");
        rounds.keep("### R1\nCHECK `old`\nVERDICT: PASS\n").unwrap();
        rounds.keep("### R1\nCHECK `new`\nVERDICT: PASS\n").unwrap();
        let checks: Vec<String> = deferred_list(tmp.path(), "7")
            .unwrap()
            .into_iter()
            .map(|d| d.check)
            .collect();
        assert_eq!(checks, ["new"]);
    }

    #[test]
    fn the_note_keeps_only_the_unproven_sections() {
        let tmp = tempfile::tempdir().unwrap();
        Rounds::new(tmp.path(), "7", "verify")
            .keep("### R1\nPASS\n\n### R2\nINCONCLUSIVE: needs staging\nVERDICT: INCONCLUSIVE\n")
            .unwrap();
        let note = unproven_note(tmp.path(), "7").unwrap();
        assert!(
            note.contains("### R2\nINCONCLUSIVE: needs staging"),
            "{note}"
        );
        assert!(!note.contains("R1"), "{note}");
        assert!(!note.contains("VERDICT"), "{note}");
    }

    #[test]
    fn the_note_lists_a_must_ns_cannot_read_beside_the_unproven_ones() {
        let tmp = tempfile::tempdir().unwrap();
        Rounds::new(tmp.path(), "7", "verify")
            .keep("### R1\nINCONCLUSIVE: no runner\nCHECK `e2e`: only the forge runs it\n\n### R2\nINCONCLUSIVE: needs staging\nVERDICT: INCONCLUSIVE\n")
            .unwrap();
        let r1 = "### R1\nINCONCLUSIVE: no runner\nCHECK `e2e`: only the forge runs it\n\n\
                  ns could not read this requirement's CHECK line. A requirement left to a check \
                  has the line CHECK `<name>`: <why> alone, after a PASS line or none.";
        let r2 = "### R2\nINCONCLUSIVE: needs staging";
        assert_eq!(unproven_list(tmp.path(), "7").unwrap(), [r1, r2]);
        let note = unproven_note(tmp.path(), "7").unwrap();
        assert!(note.ends_with(&format!("{r1}\n\n{r2}\n")), "{note}");
    }

    #[test]
    fn only_a_second_inconclusive_verification_in_a_row_stops_the_unit() {
        let inconclusive = "### R1\nINCONCLUSIVE: needs staging\nVERDICT: INCONCLUSIVE\n";
        assert!(!stops(None));
        assert!(stops(Some(inconclusive)));
        assert!(!stops(Some("### R1\nFAIL\nVERDICT: FAIL\n")));
    }

    #[test]
    fn the_requirements_only_a_merge_can_show_are_left_outstanding() {
        let text = "### R1\nPASS: ran it\n\n### R2\nPASS: the file is there\nAFTER MERGE: the forge lists it\n\n## Not proven (Should, Could)\n### R3\nAFTER MERGE: the cache\nVERDICT: PASS\n";
        assert_eq!(
            outstanding(text),
            [
                Outstanding {
                    id: "R2".into(),
                    line: "AFTER MERGE: the forge lists it".into(),
                    section: "### R2\nPASS: the file is there\nAFTER MERGE: the forge lists it"
                        .into(),
                },
                Outstanding {
                    id: "R3".into(),
                    line: "AFTER MERGE: the cache".into(),
                    section: "### R3\nAFTER MERGE: the cache".into(),
                },
            ]
        );
    }

    #[test]
    fn the_note_judges_a_section_by_its_verdict_line_not_a_word_in_it() {
        let tmp = tempfile::tempdir().unwrap();
        Rounds::new(tmp.path(), "7", "verify")
            .keep("### R1\nPASS: was INCONCLUSIVE last time\n\n### R2\nINCONCLUSIVE: needs staging\nVERDICT: INCONCLUSIVE\n")
            .unwrap();
        let note = unproven_note(tmp.path(), "7").unwrap();
        assert!(!note.contains("R1"), "{note}");
        assert!(
            note.contains("### R2\nINCONCLUSIVE: needs staging"),
            "{note}"
        );
    }

    #[test]
    fn the_note_leaves_out_the_unproven_should_and_could() {
        let tmp = tempfile::tempdir().unwrap();
        Rounds::new(tmp.path(), "7", "verify")
            .keep("### R1\nINCONCLUSIVE: needs staging\n\n## Not proven (Should, Could)\n\n### R2\nINCONCLUSIVE: costly run\n\n## Workarounds\nNone\nVERDICT: INCONCLUSIVE\n")
            .unwrap();
        let note = unproven_note(tmp.path(), "7").unwrap();
        assert!(
            note.contains("### R1\nINCONCLUSIVE: needs staging"),
            "{note}"
        );
        assert!(!note.contains("R2"), "{note}");
        assert!(!note.contains("costly run"), "{note}");
    }

    #[test]
    fn the_note_keeps_a_must_written_before_the_not_proven_heading() {
        let tmp = tempfile::tempdir().unwrap();
        Rounds::new(tmp.path(), "7", "verify")
            .keep("### R1\nINCONCLUSIVE: needs staging\n\n### R2\nPASS\n\n## Not proven (Should, Could)\n### R3\nINCONCLUSIVE: costly run\n### R4\nINCONCLUSIVE: slow\nVERDICT: INCONCLUSIVE\n")
            .unwrap();
        let note = unproven_note(tmp.path(), "7").unwrap();
        assert!(
            note.contains("### R1\nINCONCLUSIVE: needs staging"),
            "{note}"
        );
        assert!(!note.contains("R3") && !note.contains("R4"), "{note}");
    }

    #[test]
    fn a_requirement_is_carried_from_the_last_verification_that_judged_it_with_all_its_lines() {
        let asked = Asked {
            scope: Scope::Narrowed,
            why: String::new(),
            earlier: None,
            section: String::new(),
            from: vec![
                "### R1\nFAIL: broke\nVERDICT: FAIL\n".into(),
                "### R1\nPASS: ran\n### R2\nPASS: ran\nAFTER MERGE: the cache\n\
                 ### R3\nPASS: ran\nCHECK `e2e`: forge\nVERDICT: PASS\n"
                    .into(),
            ],
        };
        let problem = |id: &str, lines: &str| {
            asked.carried_wrongly(&format!(
                "### {id}\nPASS (carried forward from the verification of abc): no{lines}\n"
            ))
        };
        for id in ["R1", "R4"] {
            let said = problem(id, "").unwrap();
            assert!(
                said.starts_with(&format!("it carried forward {id}, which")),
                "{said}"
            );
        }
        for (id, line) in [
            ("R2", "\nAFTER MERGE: the cache"),
            ("R3", "\nCHECK `e2e`: forge"),
        ] {
            let said = problem(id, "").unwrap();
            assert!(
                said.contains(&format!("{id} without the CHECK or AFTER MERGE")),
                "{said}"
            );
            assert_eq!(problem(id, line), None);
        }
    }

    #[test]
    fn the_verify_skill_answers_the_sections_that_say_what_to_carry_forward() {
        let skill = skill::load_for_unit(skill::VERIFY).unwrap();
        for words in [
            resolution::FIXED_HEADING,
            resolution::RESOLVED_HEADING,
            resolution::WHOLE_HEADING,
            verdict::PROVED_ALL_FORMAT,
        ] {
            assert!(skill.contains(&format!("`{words}`")), "{words}");
        }
        for rule in [
            "`PASS (carried forward from the verification of <sha>): <command>",
            "Write the mark in exactly that form, right after PASS",
            "keep the commit that line names",
            "FAIL or INCONCLUSIVE is never carried forward",
            "write its CHECK and AFTER MERGE lines again",
            "unless the prompt has a section `# The UI`: its screenshots are taken in every \
             verification",
        ] {
            assert!(skill.contains(rule), "{rule}");
        }
    }

    #[test]
    fn the_verify_skill_ends_pass_when_only_a_should_is_unproven() {
        let skill = skill::load_for_unit(skill::VERIFY).unwrap();
        assert!(skill.contains(
            "when no requirement is FAIL and at least one **Must** requirement is INCONCLUSIVE"
        ));
        assert!(skill.contains(&format!("`## {}`", verdict::NOT_PROVEN_HEADING)));
        assert!(skill.contains("with every Must PASS, the verdict is PASS"));
        assert!(skill.contains("A Should or Could that is FAIL still makes the verdict FAIL"));
        assert!(skill.contains("counts as a Must"));
    }

    #[test]
    fn the_requirements_skill_says_when_to_leave_a_requirement_to_the_merge() {
        let skill = skill::load_for_unit(skill::SPEC).unwrap();
        // The mark `ns-sdlc-verify` reads in a requirement.
        assert!(skill.contains("ends with `Proven by: after merge`"));
        assert!(skill.contains("can only be seen once the change has merged"));
    }

    #[test]
    fn the_verify_skill_says_when_to_leave_a_requirement_to_a_check_or_the_merge() {
        let skill = skill::load_for_unit(skill::VERIFY).unwrap();
        // The words `ns` reads from the evidence.
        assert!(skill.contains(&format!("``{}``", verdict::CHECK_FORMAT)));
        assert!(skill.contains(&format!("`{}: <why>`", verdict::AFTER_MERGE_WORDS)));
        assert!(skill.contains("`Proven by: after merge`"));
        assert!(skill.contains("does not count against the verdict"));
        // When each applies, and that neither excuses proof the workspace can give.
        assert!(skill.contains("`Proven by: check <name>`"));
        assert!(skill.contains("say why the workspace cannot give the proof"));
        assert!(skill.contains("\"I could not run it here\" is not a reason"));
        assert!(skill.contains("counts as PASS for the verdict"));
    }

    #[test]
    fn a_repository_with_browser_tests_has_them_take_the_screenshots() {
        let ui = Ui {
            paths: vec!["web/**".into()],
            app: None,
            tests: Some("npx playwright test".into()),
        };
        let text = ui_section(&ui, &["web/home.tsx".into()], "7");
        assert!(text.contains("- `web/home.tsx`\n"), "{text}");
        assert!(
            text.contains(
                "Run the repository's own browser tests with `npx playwright test`, and copy the \
                 screenshots they take of these pages into `.ns/7/screenshots/`. Do not drive a \
                 browser yourself"
            ),
            "{text}"
        );
        assert!(!text.contains("playwright@"), "{text}");
        assert!(!text.contains("Start the app"), "{text}");
        assert!(text.contains("`.ns/7/screenshots/console.txt`"), "{text}");
    }

    fn app(setup: Option<&str>) -> ui::App {
        ui::App {
            start: "npm start".into(),
            url: "http://localhost:3000".into(),
            setup: setup.map(String::from),
        }
    }

    #[test]
    fn a_repository_with_an_app_and_browser_tests_starts_the_app_then_runs_them() {
        let ui = Ui {
            paths: vec!["web/**".into()],
            app: Some(app(Some("npm run seed"))),
            tests: Some("npx playwright test".into()),
        };
        let text = ui_section(&ui, &["web/home.tsx".into()], "7");
        assert!(
            text.contains(
                "Start the app in the background with `npm start` and wait until \
                 `http://localhost:3000` answers, then make it ready with `npm run seed`. Stop it \
                 when you are done, and remove what it wrote into the workspace that git does not \
                 ignore. Run the repository's own browser tests with `npx playwright test`"
            ),
            "{text}"
        );
        assert!(!text.contains("playwright@"), "{text}");
    }

    #[test]
    fn an_app_with_no_setup_is_only_started() {
        let ui = Ui {
            paths: vec!["web/**".into()],
            app: Some(app(None)),
            tests: None,
        };
        let text = ui_section(&ui, &["web/home.tsx".into()], "7");
        assert!(
            text.contains(
                "Start the app in the background with `npm start` and wait until \
                 `http://localhost:3000` answers. Stop it when you are done"
            ),
            "{text}"
        );
        assert!(!text.contains("make it ready"), "{text}");
        assert!(text.contains("playwright@1.49.1"), "{text}");
    }

    #[test]
    fn a_verification_of_a_ui_change_is_told_what_to_show_and_what_to_write_when_no_page_does() {
        let ui = Ui {
            paths: vec!["w".into()],
            app: None,
            tests: Some("t".into()),
        };
        let text = ui_section(&ui, &["w".into()], "7");
        assert!(text.starts_with("\n# The UI\n"), "{text}");
        for rule in [
            "Save a screenshot of each page",
            "Write the browser console's errors",
            "its section names the page's address",
            "such as a deleted page, take a screenshot of a page that shows the effect",
            "such as a README or a test among them, take no screenshot and write the line \
             `NO PAGE: <why>` alone in your reply",
        ] {
            assert!(text.contains(rule), "{rule}");
        }
    }

    #[test]
    fn a_verification_that_carries_everything_forward_is_not_told_to_start_the_project() {
        let skill = skill::load_for_unit(skill::VERIFY).unwrap();
        let told = prompt(&skill, "T", "B", "b", Some("VERDICT: PASS"));
        // `run` clears the screenshots and refuses a pass without new ones, so a unit that touches
        // the UI is the exception.
        let rule = "When you carry every requirement forward, start and run nothing, unless the \
                    prompt has a section `# The UI`: its screenshots are taken in every \
                    verification.";
        assert!(told.contains(rule));
        assert!(!told.contains("\n# The UI\n"));
        let ui = Ui {
            paths: vec!["w".into()],
            app: Some(app(None)),
            tests: None,
        };
        let told = told + &ui_section(&ui, &["w".into()], "7");
        let (before, section) = told.split_once("\n# The UI\n").unwrap();
        assert!(before.contains(rule));
        assert!(section.contains("Start the app in the background with `npm start`"));
    }

    #[test]
    fn the_note_holds_the_whole_verification_when_no_section_is_marked() {
        let tmp = tempfile::tempdir().unwrap();
        Rounds::new(tmp.path(), "7", "verify")
            .keep("could not run it\nVERDICT: INCONCLUSIVE\n")
            .unwrap();
        let note = unproven_note(tmp.path(), "7").unwrap();
        assert!(note.contains("could not run it"), "{note}");
    }
}
