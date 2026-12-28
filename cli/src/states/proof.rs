//! The proof of a unit's requirements: what the review session that covers the area spec saw when it
//! ran the change. That session runs first and alone in the workspace, and ends its evidence with a
//! line of its own (see [`verdict::evidence_split`]) before it writes its findings.

use std::path::Path;

use anyhow::Result;

use super::musts::{self, Must};
use super::resolution::{self, Lap};
use super::rounds::Rounds;
use super::scope::{self, Record, Scope};
use super::verdict::{self, Carried, EvidenceSplit, RequirementVerdict, Verdict};
use super::{check, Context};
use crate::artifact;
use crate::checks;
use crate::runlog::RunLog;
use crate::ui::{self, Ui};
use crate::vcs::Before;

/// The kind of the numbered files that hold the proofs, `proof-<n>.md`.
pub(crate) const KIND: &str = "proof";

/// What a proof is about to judge.
pub(super) struct Change<'a> {
    pub dir: &'a Path,
    pub root: &'a Path,
    pub id: &'a str,
    /// The unit's description with its spec, which say the requirements.
    pub body: &'a str,
    pub at: &'a Before,
    pub lap: Option<&'a Lap>,
    /// The diff since the last review, when the session is shown it.
    pub since: Option<&'a str>,
    pub base_refused: bool,
}

/// A proof the session is asked for.
pub(super) struct Wanted {
    asked: Asked,
    touched: Option<Touched>,
    /// What the session's prompt says of it.
    pub section: String,
}

/// The files of the change that are the repository's UI.
struct Touched {
    ui: Ui,
    files: Vec<String>,
}

/// A proof `ns` kept.
pub(super) struct Proof {
    pub verdict: Verdict,
    /// The evidence without its verdict.
    pub text: String,
    /// Whether the proof before it was inconclusive too, so another try is of no use.
    pub is_second_inconclusive: bool,
    /// The requirements it leaves to be checked once the change has merged.
    pub outstanding: Vec<String>,
}

/// Says what the proof of `change` has to show and clears the screenshots of the one before, so that
/// nobody is shown those of a page the build has changed since.
pub(super) fn want(ctx: &Context, change: &Change) -> Result<Wanted> {
    let Change { dir, id, at, .. } = change;
    let touched = match crate::manifest::ui_read(change.root)? {
        Some(ui) => {
            let files = ui.touched(&ctx.vcs.files_changed(dir, &at.base, &at.head)?)?;
            (!files.is_empty()).then_some(Touched { ui, files })
        }
        None => None,
    };
    ui::screenshots_clear(dir, id)?;
    let asked = asked(change);
    let earlier = asked
        .earlier
        .as_ref()
        .map(|text| format!("\n{EARLIER_HEADING}\n\n{text}\n"))
        .unwrap_or_default();
    let shown = touched
        .as_ref()
        .map(|t| ui_section(&t.ui, &t.files, id))
        .unwrap_or_default();
    Ok(Wanted {
        section: musts_section(change.body)
            + &checks_section(dir, id, &at.head)?
            + &earlier
            + &asked.section
            + &shown,
        asked,
        touched,
    })
}

/// Reads the proof in what the session `said`, keeps it and logs it, and returns it with the rest, which
/// is the session's review. A reply `ns` cannot take a proof from makes the check go wrong.
pub(super) fn keep(
    log: &RunLog,
    change: &Change,
    wanted: &Wanted,
    said: &str,
) -> Result<(Proof, String)> {
    let Change { dir, id, at, .. } = change;
    let wrong = |problem: &str| -> anyhow::Error {
        check::went_wrong(dir, id, &unjudged(said), problem).unwrap_or_else(|e| e)
    };
    let Some(split) = verdict::evidence_split(said) else {
        return Err(wrong(&format!(
            "the evidence for the requirements does not end with one line `{}<PASS, FAIL or \
             INCONCLUSIVE>` before the findings",
            verdict::EVIDENCE_PREFIX
        )));
    };
    let mut text = Contradiction::find(&split, change.body)
        .settle(&split)
        .map_err(|problem| wrong(&problem))?;
    if let Some(problem) = wanted.asked.carried_wrongly(&text) {
        return Err(wrong(&problem));
    }
    if let Some(Touched { ui, files }) = &wanted.touched {
        match verdict::parse(&text) {
            // The build may be right: it is the session that did not look at the pages.
            Some(Verdict::Pass)
                if ui::screenshots_list(dir, id)?.images.is_empty()
                    && !verdict::declares_no_page(&text) =>
            {
                return Err(wrong(&format!(
                    "the change touches the UI in {}, but the requirements were passed with no \
                     screenshot in `{}/` and no `{}` line",
                    files.join(", "),
                    ui::screenshots_dir(id).display(),
                    verdict::NO_PAGE_FORMAT
                )));
            }
            Some(Verdict::Inconclusive) => {
                let missing = ui
                    .tests
                    .as_ref()
                    .and_then(|tests| screenshots_missing(&text, tests));
                text = missing.unwrap_or(text);
            }
            Some(Verdict::Pass | Verdict::Fail | Verdict::Error) | None => {}
        }
    }
    let ended = verdict::parse(&text).unwrap_or(Verdict::Fail);
    let proofs = Rounds::new(dir, id, KIND);
    let before = proofs.last();
    proofs.keep(&judged_named(&at.head, &text))?;
    let (scope, why) = wanted.asked.done(&text);
    let record = Record {
        judged: (*at).clone(),
        scope,
    };
    scope::keep(dir, id, proofs.so_far(), &record)?;
    log.append(&serde_json::json!({
        "unit": id, "state": "review", "proof": proofs.so_far(), "scope": scope.name(), "why": why,
        "proved": at.head, "base": at.base, "verdict": ended.word(),
    }))?;
    let proof = Proof {
        is_second_inconclusive: ended == Verdict::Inconclusive
            && before.as_deref().and_then(verdict::parse) == Some(Verdict::Inconclusive),
        verdict: ended,
        outstanding: outstanding(&text).into_iter().map(|o| o.id).collect(),
        text: unjudged(&text),
    };
    Ok((proof, split.rest))
}

/// What keeps a proof from being plainly clean. A proof is only as good as its sections: no other
/// session proves the requirements, so none would see that its last line is wrong.
#[derive(Debug, Default, PartialEq, Eq)]
struct Contradiction {
    /// The requirements that failed in a proof that does not say so.
    failed: Vec<String>,
    /// The Must requirements that are INCONCLUSIVE in a proof that passes.
    unproven: Vec<String>,
    /// Anything else, a sentence each.
    unread: Vec<String>,
}

impl Contradiction {
    fn find(split: &EvidenceSplit, body: &str) -> Contradiction {
        let mut found = Contradiction::default();
        let judged = verdict::requirements(&split.evidence);
        let name = |r: &verdict::Requirement| match r.named().as_slice() {
            [] => r.section.lines().next().unwrap_or_default().to_string(),
            names => names.join(", "),
        };
        for r in &judged {
            match r.carried() {
                Carried::Unclear => found.unread.push(format!(
                    "`{}` reads as if its proof is an earlier one's, which only the line `{}` says",
                    name(r),
                    verdict::CARRIED_FORMAT
                )),
                Carried::Yes | Carried::No => {}
            }
            if split.verdict != Verdict::Fail && r.verdict == Some(RequirementVerdict::Fail) {
                found.failed.push(name(r));
            }
        }
        if split.verdict != Verdict::Pass {
            return found;
        }
        let marked = musts::read(body);
        for r in &judged {
            let names = r.named();
            let is_optional = !names.is_empty() && names.iter().all(|id| marked.is_optional(id));
            match &r.verdict {
                None if names.is_empty() => found.unread.push(format!(
                    "`{}` has no line that gives a verdict. Only the heading of a requirement has \
                     three `#` and starts with its name, such as `### R1`: any other heading has two",
                    name(r)
                )),
                None => found
                    .unread
                    .push(format!("`{}` has no line that gives a verdict", name(r))),
                Some(RequirementVerdict::Unreadable) => found.unread.push(format!(
                    "`{}` has the word CHECK where `ns` cannot read it. A requirement left to a \
                     check has the line {} alone, after a PASS line or none, and the word nowhere \
                     else",
                    name(r),
                    verdict::CHECK_FORMAT
                )),
                Some(_) if !r.is_of_one_mind() => found.unread.push(format!(
                    "`{}` has more verdict lines than `ns` reads. A FAIL or an INCONCLUSIVE is the \
                     only one, for the whole requirement, and a section has at most one AFTER MERGE line",
                    name(r)
                )),
                Some(RequirementVerdict::Inconclusive) if !is_optional => {
                    found.unproven.push(name(r))
                }
                Some(
                    RequirementVerdict::Pass
                    | RequirementVerdict::Inconclusive
                    | RequirementVerdict::Check(_)
                    | RequirementVerdict::AfterMerge
                    | RequirementVerdict::Fail,
                ) => {}
            }
        }
        if judged.is_empty() {
            found.unread.push(
                "there is no section for a requirement: a heading such as `### R1` with a verdict \
                 under it"
                    .to_string(),
            );
        }
        found
            .unread
            .extend(verdict::strays(&split.evidence).into_iter().map(|line| {
                format!(
                    "this line says FAIL or INCONCLUSIVE, which only the start of a requirement's \
                     one verdict line may. Output that holds the word goes in a code block: {line}"
                )
            }));
        let names: Vec<&str> = judged.iter().flat_map(|r| r.named()).collect();
        let missing = marked
            .musts
            .iter()
            .filter(|must| !names.iter().any(|name| musts::is_within(name, &must.id)));
        found
            .unread
            .extend(missing.map(|must| format!("there is no section for {}", must_line(must))));
        if marked.musts.is_empty() {
            let bare = verdict::not_proven(&split.evidence)
                .into_iter()
                .filter(|id| !names.iter().any(|name| musts::is_related(name, id)));
            found.unread.extend(bare.map(|id| {
                format!(
                    "`{id}` is named under `{}` and has no section. The unit marks no Must, so each \
                     requirement is one and has a section with a verdict",
                    verdict::NOT_PROVEN_HEADING
                )
            }));
        }
        found
    }

    /// The proof's text with the verdict its sections bear out, or what keeps `ns` from reading it.
    fn settle(&self, split: &EvidenceSplit) -> Result<String, String> {
        let evidence = split.evidence.trim_end();
        let overruled = |ids: &[String], verdict: Verdict| {
            format!(
                "{evidence}\n\nThe evidence ended in {}, but {} is {}.\n{}\n",
                split.verdict.word(),
                ids.join(", "),
                verdict.word(),
                verdict.line()
            )
        };
        if !self.failed.is_empty() {
            Ok(overruled(&self.failed, Verdict::Fail))
        } else if !self.unread.is_empty() {
            Err(self.unread.join("; "))
        } else if !self.unproven.is_empty() {
            Ok(overruled(&self.unproven, Verdict::Inconclusive))
        } else {
            Ok(format!("{evidence}\n{}\n", split.verdict.line()))
        }
    }
}

fn must_line(must: &Must) -> String {
    format!("`{}`: {}", must.id, must.text)
}

/// The Must requirements a proof is held to, by the names its sections have.
pub fn musts_section(body: &str) -> String {
    let musts = musts::read(body).musts;
    if musts.is_empty() {
        return String::new();
    }
    let list: String = musts
        .iter()
        .map(|must| format!("- {}\n", must_line(must)))
        .collect();
    format!(
        "\n# The Must requirements\n\n`ns` takes no evidence that leaves out one of these, so give \
         each a section under this name:\n\n{list}"
    )
}

/// The verdict `ns` takes from the reply of a session that proved the requirements in `body`, or why it
/// takes none.
pub fn verdict_of(said: &str, body: &str) -> Result<Verdict, String> {
    let split = verdict::evidence_split(said)
        .ok_or("its session gave no evidence, or more than one `EVIDENCE:` line")?;
    let text = Contradiction::find(&split, body).settle(&split)?;
    verdict::parse(&text).ok_or_else(|| "its evidence ends in no verdict".to_string())
}

/// The prompt that asks the session that `said` a proof for its evidence again, when its sections do not
/// bear its last line out in a way it can put right. It stands on its own: a supervised run offers a
/// resumed turn to a new agent, which knows only what this and what the session was `told` say.
pub(super) fn ask(change: &Change, told: &str, said: &str) -> Option<String> {
    let split = verdict::evidence_split(said)?;
    let found = Contradiction::find(&split, change.body);
    if !found.failed.is_empty() || (found.unread.is_empty() && found.unproven.is_empty()) {
        return None;
    }
    let list = ask_why(&found);
    Some(format!(
        "# Write the evidence again\n\n\
         A review session ended the evidence for the requirements in `{}{}`, which its sections do \
         not bear out:\n\n{list}\n\
         You are that session resumed, or a new one that did none of its work. Change no file. Below \
         are what the session ended on and what it was told. Answer with the whole evidence, as the \
         session was told to write it, down to one `{}` line that its sections bear out, and with \
         no finding. Run what is not proven yet, and write no verdict that no run showed.\n\n\
         # What the session ended on\n\n{said}\n\n\
         # What the session was told\n\n{told}\n",
        verdict::EVIDENCE_PREFIX,
        split.verdict.word(),
        verdict::EVIDENCE_PREFIX.trim_end(),
    ))
}

/// What the session is told is wrong, a list item each.
fn ask_why(found: &Contradiction) -> String {
    let unproven = found.unproven.iter().map(|id| {
        format!("`{id}` is INCONCLUSIVE, which is no pass: the unit marks it as no Should or Could")
    });
    found
        .unread
        .iter()
        .cloned()
        .chain(unproven)
        .map(|problem| format!("- {problem}\n"))
        .collect()
}

/// What a session `said`, with the evidence of its `answer` to [`ask`] in place of its own. An answer
/// with none changes nothing.
pub(super) fn answered(said: &str, answer: &str) -> String {
    match (
        verdict::evidence_split(said),
        verdict::evidence_split(answer),
    ) {
        (Some(before), Some(again)) => format!(
            "{}\n{}{}\n\n{}",
            again.evidence,
            verdict::EVIDENCE_PREFIX,
            again.verdict.word(),
            before.rest
        ),
        _ => said.to_string(),
    }
}

/// The heading of the last proof in the prompt of the next.
pub(crate) const EARLIER_HEADING: &str = "# The evidence of the last review";

/// What a proof is asked to show, and what it is shown of those before it.
struct Asked {
    scope: Scope,
    why: String,
    /// The last proof, shown for what it left unmet.
    earlier: Option<String>,
    section: String,
    /// The proofs it may carry a requirement forward from, the last first.
    from: Vec<String>,
}

/// What the proof of `change` is asked to show. It carries forward from a proof before it at most every
/// second time, so that no change merges on two narrowed proofs in a row.
fn asked(change: &Change) -> Asked {
    let proofs = Rounds::new(change.dir, change.id, KIND);
    let Some(last) = proofs.last().filter(|text| verdict::parse(text).is_some()) else {
        return Asked {
            scope: Scope::Full,
            why: "no earlier proof to carry forward from".into(),
            earlier: None,
            section: String::new(),
            from: Vec::new(),
        };
    };
    let full = |why: &str| Asked {
        scope: Scope::Full,
        why: why.to_string(),
        earlier: proofs.last_unmet(),
        section: resolution::whole_section(why),
        from: Vec::new(),
    };
    // A session that moved the base may have moved it for what a narrowed proof leaves out.
    if change.base_refused {
        return full("the unit's recorded base was refused, so nothing is carried forward");
    }
    let from_last = |scope, why: &str| Asked {
        scope,
        why: why.to_string(),
        from: vec![last.clone()],
        earlier: Some(last.clone()),
        section: String::new(),
    };
    let before = scope::read(change.dir, change.id, proofs.so_far());
    if let Some(before) = &before {
        if before.judged.head == change.at.head {
            return from_last(before.scope, "it judges the commit the last proof judged");
        }
    }
    if let Some(Lap::Full { why } | Lap::FixFull { why }) = change.lap {
        return full(why);
    }
    if before.is_some_and(|b| b.scope == Scope::Narrowed) {
        return full("the last proof was narrowed");
    }
    // The proof that passed is shown once, in its own section. One since that did not pass is still
    // shown above for what it left unmet.
    let narrowed =
        |why: &str, proven: usize, section: &dyn Fn(&str) -> String| match proofs.nth(proven) {
            Some(text) => {
                let earlier = Some(last.clone()).filter(|e| *e != text);
                Asked {
                    scope: Scope::Narrowed,
                    why: why.to_string(),
                    section: section(&text),
                    from: earlier.iter().cloned().chain([text]).collect(),
                    earlier,
                }
            }
            None => full("ns could not read the proof that passed"),
        };
    match change.lap {
        Some(Lap::Short {
            why,
            brought,
            passed,
            ..
        }) => narrowed(why, passed.proven, &|text| {
            resolution::resolved_section(text, brought)
        }),
        Some(Lap::Fix {
            why,
            change: fix,
            proven,
        }) => narrowed(why, *proven, &|text| {
            resolution::fix_section(text, fix, change.since)
        }),
        Some(Lap::Full { .. } | Lap::FixFull { .. }) | None => from_last(
            Scope::Narrowed,
            "it may carry forward what the last proof showed and the change since does not reach",
        ),
    }
}

impl Asked {
    /// What is wrong with what `text` carries forward: a requirement that did not pass in the last
    /// proof of `from` that judged it, or that none of them judged, or one without the
    /// CHECK or AFTER MERGE lines it had there, which `ship` and the checks after the merge read
    /// from the last proof alone. `None` when nothing is.
    fn carried_wrongly(&self, text: &str) -> Option<String> {
        let judged: Vec<_> = self
            .from
            .iter()
            .map(|text| verdict::requirements(text))
            .collect();
        let (mut unproven, mut lost) = (Vec::new(), Vec::new());
        for r in verdict::requirements(text) {
            match r.carried() {
                Carried::Yes => {}
                Carried::No | Carried::Unclear => continue,
            }
            for id in r.ids() {
                let earlier: Vec<_> = judged
                    .iter()
                    .map(|proof| proof.iter().filter(|e| e.ids().contains(&id)).collect())
                    .find(|sections: &Vec<_>| !sections.is_empty())
                    .unwrap_or_default();
                if earlier.is_empty() || !earlier.iter().all(|e| e.met()) {
                    unproven.push(id.to_string());
                } else if earlier.iter().any(|e| {
                    (e.after_merge().is_some() && r.after_merge().is_none())
                        || e.checks().iter().any(|c| !r.checks().contains(c))
                }) {
                    lost.push(id.to_string());
                }
            }
        }
        if !unproven.is_empty() {
            return Some(format!(
                "it carried forward {}, which the proof it carries from did not show, or \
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

    /// Whether the proof that said `text` was full or narrowed, and why. One asked to be
    /// narrowed is full when it says it proved every requirement and carried none forward.
    fn done(&self, text: &str) -> (Scope, String) {
        let carried = || {
            verdict::requirements(text)
                .iter()
                .any(|r| r.carried() == Carried::Yes)
        };
        match (self.scope, verdict::proved_all(text)) {
            (Scope::Narrowed, Some(why)) if !carried() => (
                Scope::Full,
                format!("the session proved every requirement again: {why}"),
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

/// What a proof of `commit` is told of the repository's checks: when their last run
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

/// The proof as it is kept, under a first line that names the commit it judged, for the next one to
/// diff against.
fn judged_named(commit: &str, text: &str) -> String {
    format!("Judged commit: {commit}\n\n{text}")
}

/// The failing proof an inconclusive one becomes when the repository's browser tests,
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
         tests, so the review can copy them:\n\n{listed}\n{}\n",
        kept.join("\n").trim_end(),
        Verdict::Fail.line()
    ))
}

/// Whether the last proof of the unit passed.
pub(super) fn is_proven(dir: &Path, unit: &str) -> bool {
    last_read(dir, unit).is_ok_and(|text| verdict::parse(&text) == Some(Verdict::Pass))
}

/// Whether the last proof of the unit carried forward what an earlier one showed.
pub(super) fn is_narrowed(dir: &Path, unit: &str) -> bool {
    let last = Rounds::new(dir, unit, KIND).so_far();
    scope::read(dir, unit, last).is_some_and(|record| record.scope == Scope::Narrowed)
}

/// What a person needs to unstick a unit whose requirements could not be proven: the sections of the
/// last proof that are inconclusive, without those under `Not proven (Should, Could)`. The whole proof
/// when none can be told apart.
pub fn unproven_note(dir: &Path, unit: &str) -> Result<String> {
    let text = last_read(dir, unit)?;
    let unproven = unproven_sections(&text);
    let body = if unproven.is_empty() {
        text.trim().to_string()
    } else {
        unproven.join("\n\n")
    };
    Ok(format!(
        "The review could not prove these Must requirements, so this unit is stuck and a person looks first. \
         Each says what would make it checkable.\n\n{body}\n"
    ))
}

/// The Must requirements the last proof left unproven, one section each, as `unproven_note` words
/// them. An empty list when none can be told apart; an error when the unit has no proof to read.
pub fn unproven_list(dir: &Path, unit: &str) -> Result<Vec<String>> {
    Ok(unproven_sections(&last_read(dir, unit)?))
}

/// A requirement the last proof left to a check of the change request: the check's name and the
/// requirement's section.
#[derive(Debug, PartialEq, Eq)]
pub struct Deferred {
    pub check: String,
    pub section: String,
}

/// The requirements the last proof of the unit left to a check of the change request,
/// one for each ``CHECK `<name>`: <why>`` line of a requirement's section. None when the unit has
/// no proof, as a unit taken over from a person has.
pub fn deferred_list(dir: &Path, unit: &str) -> Result<Vec<Deferred>> {
    if Rounds::new(dir, unit, KIND).so_far() == 0 {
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

/// A requirement with a part only the merge can show, which the proof left to be checked
/// once the change has merged: what its heading calls it, its `AFTER MERGE` line and its section.
#[derive(Debug, PartialEq, Eq)]
pub struct Outstanding {
    pub id: String,
    pub line: String,
    pub section: String,
}

/// The requirements the last proof of the unit left outstanding. None when the unit has no proof, as a unit taken over from a person has.
pub fn outstanding_list(dir: &Path, unit: &str) -> Result<Vec<Outstanding>> {
    if Rounds::new(dir, unit, KIND).so_far() == 0 {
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
    let n = Rounds::new(dir, unit, KIND).so_far();
    artifact::read(dir, unit, &format!("{KIND}-{n}.md"))
}

/// The Must sections the proof left INCONCLUSIVE, or whose CHECK line ns
/// could not read, each of those saying so. Nothing under `Not proven (Should, Could)` goes in, for
/// a Should or Could does not stick the unit, unless there is nothing else: then `ns` took one there
/// for a Must.
fn unproven_sections(text: &str) -> Vec<String> {
    let (optional, musts): (Vec<_>, Vec<_>) = verdict::requirements(text)
        .into_iter()
        .partition(|r| r.should_or_could);
    let found = unproven_of(musts);
    if found.is_empty() {
        unproven_of(optional)
    } else {
        found
    }
}

fn unproven_of(requirements: Vec<verdict::Requirement>) -> Vec<String> {
    requirements
        .into_iter()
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

/// What a proof of a change that touches the UI in `files` is told: which files, how to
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
         and its section names the page's address. `ns` shows the screenshots to the other sessions \
         and in the change request; a review that passes the requirements with no screenshot and \
         no `{no_page}` line goes wrong and runs again.\n",
        console = ui::CONSOLE,
        no_page = verdict::NO_PAGE_FORMAT
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skill;

    fn checks_ran(dir: &Path, commit: &str, passed: bool) {
        let report = checks::Report {
            passed,
            cached: false,
            output: String::new(),
        };
        checks::last_run_keep(dir, "7", commit, Some(&report)).unwrap();
    }

    /// Two Must requirements, `R1` and `R2`, and a Should, `R3`.
    const SPEC: &str = "Do it.\n\n# The spec\n\n## Must\n\n- a\n- b\n\n## Should\n\n- c\n";

    /// Two Must requirements and a Should that are parts of others.
    const PARTS: &str = "Do it.\n\n- R1.1 (Must): a\n- R1.2 (Must): b\n- R2.1 (Should): c\n";

    /// What `ns` takes from `evidence` that ends in a pass, for the unit with `body`.
    fn passed(evidence: &str, body: &str) -> Result<Verdict, String> {
        verdict_of(&format!("{evidence}\n\nEVIDENCE: PASS\n"), body)
    }

    #[test]
    fn clean_evidence_passes_at_once() {
        for (evidence, body) in [
            ("### R1\nPASS", "Do it."),
            ("### R1, R2: both\n**PASS**: saw it", SPEC),
            ("### R1\nCHECK `ci`: the forge\n### R2\nAFTER MERGE: the release", SPEC),
            (
                "### R1\n- PASS locally: ran it\n- CHECK `ci`: the forge\n- CHECK `e2e`: the forge\n\
                 ### R2\nPASS: the file is there\nAFTER MERGE: the release lists it",
                SPEC,
            ),
            (
                "### R1\nPASS (carried forward from abcdef1): untouched\n### R2\nPASS",
                SPEC,
            ),
            ("### R1.1\nPASS\n### R1.2\nPASS", PARTS),
            ("### R1.1\nPASS\n### R1.2\nPASS\n### R2\nPASS", SPEC),
            (
                "### R1.1\nPASS\n### R1.2\nPASS\n## Not proven (Should, Could)\n### R2\n\
                 INCONCLUSIVE: no net",
                PARTS,
            ),
            (
                "### R1\nPASS\n## Not proven (Should, Could)\n### R2.1\nINCONCLUSIVE: no net",
                "- Must: a\n- Should: b\n",
            ),
            ("### R1, R2, and R3\nPASS", "Do it.\n\n## Must\n- a\n- b\n- c\n"),
            (
                "### R1\nPASS\n### R2\nPASS: here\n## Not proven (Should, Could)\n- R2: the live run",
                "Do it.",
            ),
            // As real sessions wrote them.
            (
                "### R1\nPASS: the script printed:\n- `PASS greets: Ada`\n- `PASS greets: Ann`\n\
                 CHECK `e2e`: only the change request shows it\n### R2\nPASS: ran on SQLite.\n\
                 PASS (carried forward from abcdef1): the PostgreSQL run.",
                SPEC,
            ),
            (
                "### R1\nPASS: `./greet.sh Ada` printed `Hello, Ada!` and exited 0. I ran it in a \
                 temporary copy.\n\n### R2\nPASS: `./greet.sh` with no name printed `usage: greet.sh \
                 <name>` and exited 2.\n\n### R3 (Should: greeting in the user's locale)\n\
                 INCONCLUSIVE: the unit says the fixture has no locale service and no network, so this \
                 can't be run.\n\n## Not proven (Should, Could)\n- R3: it needs a locale service.\n\n\
                 ## Workarounds\nNone",
                SPEC,
            ),
            (
                "### R1\nPASS. In a temporary copy, `./greet.sh Ann` printed `Hello, Ann!`.\n\n### R2\n\
                 PASS. It exited 2.\n\n## Not proven (Should, Could)\n\n### R3 (Should)\nINCONCLUSIVE. \
                 The greeting is not built, and the fixture has no locale service.\n\n\
                 ## Workarounds\nNone",
                SPEC,
            ),
            (
                "### R1\nPASS: `./greet.sh <name>` greets and exits 0.\n- Command: `./greet.sh Ada; \
                 echo rc=$?`, run in a temporary copy.\n- Output: `Hello, Ada!` and `rc=0`.\n\n### R2\n\
                 PASS: with no name it exits 2.\n```\n$ ./greet.sh\nFAIL: no name\n```\nThe line \
                 starts with `FAIL`.\n\n## Not proven (Should, Could)\nNone.\n\n## Workarounds\nNone",
                SPEC,
            ),
        ] {
            assert_eq!(passed(evidence, body), Ok(Verdict::Pass), "{evidence}");
        }
    }

    #[test]
    fn a_requirement_that_plainly_failed_or_stayed_open_decides_the_verdict() {
        let not_proven = "## Not proven (Should, Could)\n\n";
        let both = "### R1\nPASS\n### R2\nPASS\n";
        for (evidence, body, verdict) in [
            ("### R1\nPASS\n### R2\nFAIL: no", SPEC, Verdict::Fail),
            (
                &format!("{both}{not_proven}### R3\nFAIL: no"),
                SPEC,
                Verdict::Fail,
            ),
            ("### R1\nFAIL: no", SPEC, Verdict::Fail),
            (
                "### R1\nPASS\n### R2\nINCONCLUSIVE: no net",
                SPEC,
                Verdict::Inconclusive,
            ),
            (
                &format!("### R1\nPASS\n{not_proven}### R2\nINCONCLUSIVE: no net"),
                SPEC,
                Verdict::Inconclusive,
            ),
            // The unit marks no requirement, or none as a Must.
            (
                &format!("### R1\nPASS\n{not_proven}### R2\nINCONCLUSIVE: no net"),
                "Do it.",
                Verdict::Inconclusive,
            ),
            (
                &format!("### R1\nPASS\n{not_proven}### R2 (Should)\nINCONCLUSIVE: no net"),
                "- It must do a.\n- Should: b\n",
                Verdict::Inconclusive,
            ),
            (
                "### R1\nINCONCLUSIVE: no net\n### R1.1\nPASS",
                "- R1 (Must): a\n- R1.1 (Should): b\n",
                Verdict::Inconclusive,
            ),
            // One the unit does not list, such as the rule of a policy.
            (
                &format!("{both}{not_proven}### R4\nINCONCLUSIVE: no net"),
                SPEC,
                Verdict::Inconclusive,
            ),
        ] {
            assert_eq!(passed(evidence, body), Ok(verdict), "{evidence}");
        }
    }

    #[test]
    fn evidence_that_is_not_plainly_clean_is_no_pass_and_says_what_is_wrong() {
        const TWICE: &str = "`R1` has more verdict lines than `ns` reads";
        const STRAY: &str = "this line says FAIL or INCONCLUSIVE";
        const CHECK: &str = "`R1` has the word CHECK where `ns` cannot read it";
        let beside = |more: &str| format!("### R1\nPASS: saw it\n### R2\nPASS: saw it\n{more}");
        for (evidence, body, why) in [
            // A second verdict in a section.
            (
                "### R1\nPASS: greets here\nINCONCLUSIVE: the live greeting needs the service\n### R2\nPASS",
                SPEC,
                TWICE,
            ),
            (
                "### R1\nAFTER MERGE: the release\nINCONCLUSIVE: the build\n### R2\nPASS",
                SPEC,
                TWICE,
            ),
            (
                "### R1\nPASS: greets here\nFAIL (no greeting for an empty name)\n### R2\nPASS",
                SPEC,
                TWICE,
            ),
            (
                "### R1\nPASS: greets here\n**FAIL** - no greeting for an empty name\n### R2\nPASS",
                SPEC,
                TWICE,
            ),
            ("### R1\nPASS: once\nFAILED: then", "Do it.", TWICE),
            (
                "### R1\nAFTER MERGE: a\nAFTER MERGE: b",
                "Do it.",
                "a section has at most one AFTER MERGE line",
            ),
            // A verdict in another place.
            ("### R1: FAIL\nPASS: saw it", "Do it.", STRAY),
            ("### R1\nPASS: ran\n## R2\nFAIL: no", "Do it.", STRAY),
            ("### R1\nPASS: ran\n\n**R2** FAIL: no", "Do it.", STRAY),
            ("### R1\nPASS: ran\n\n| R2 | FAIL |", "Do it.", STRAY),
            ("### R1\nPASS: ran\n\n| R2 | **INCONCLUSIVE** |", "Do it.", STRAY),
            ("### R1\nPASS: ran, with one FAIL", "Do it.", STRAY),
            ("### R1\n`PASS a_test`", "Do it.", "`R1` has no line that gives a verdict"),
            (&beside("### R3\nINCONCLUSIVE: or a FAIL"), SPEC, STRAY),
            (&beside("## Not proven\n- R3: INCONCLUSIVE"), SPEC, STRAY),
            // A requirement with no verdict, or none that can be read.
            ("### R1\nPASS", SPEC, "there is no section for `R2`: b"),
            (
                "### R1 (R2 is not done)\nPASS: saw it",
                SPEC,
                "there is no section for `R2`: b",
            ),
            (
                "### R1.1\nPASS",
                PARTS,
                "there is no section for `R1.2`: R1.2 (Must): b",
            ),
            ("### R1\nPASS", PARTS, "there is no section for `R1.1`"),
            (
                "### R1\nPASS\n## Not proven (Should, Could)\n- R2: no net",
                "Do it.",
                "`R2` is named under `Not proven (Should, Could)` and has no section",
            ),
            (
                "### R1\nPASS\n## Not proven (Should, Could)\n### R2\nPASS\n1. **R1**, R3: no net",
                "Do it.",
                "`R3` is named under",
            ),
            ("All good.", "Do it.", "there is no section for a requirement"),
            ("### R1\nSeen.", "Do it.", "`R1` has no line that gives a verdict"),
            ("### R1\nPASSED", "Do it.", "`R1` has no line that gives a verdict"),
            (
                &beside("### Workarounds\nNone"),
                SPEC,
                "`### Workarounds` has no line that gives a verdict. Only the heading of a \
                 requirement has three `#`",
            ),
            (
                "### R1\nPASS (carried forward)",
                "Do it.",
                "`R1` reads as if its proof is an earlier one's",
            ),
            ("### R1\nCHECK: forge", "Do it.", CHECK),
            ("### R1\nCHECK `lint`, `e2e`: forge", "Do it.", CHECK),
            (
                "### R1\nINCONCLUSIVE: no runner here\nCHECK `e2e`: forge",
                "Do it.",
                CHECK,
            ),
            (
                "### R1\nPASS: ran it\n\n## Not proven (Should, Could)\n\n### R2\nCHECK: forge",
                "Do it.",
                "`R2` has the word CHECK",
            ),
        ] {
            let split =
                verdict::evidence_split(&format!("{evidence}\n\nEVIDENCE: PASS\n")).unwrap();
            let found = Contradiction::find(&split, body);
            assert!(found.failed.is_empty(), "{evidence}: {found:?}");
            let said = ask_why(&found);
            assert!(said.contains(why), "{evidence}: {said}");
            assert_ne!(found.settle(&split).map(|t| verdict::parse(&t)), Ok(Some(Verdict::Pass)));
        }
    }

    #[test]
    fn a_failed_requirement_overrules_an_inconclusive_too_and_the_proof_says_why() {
        let split =
            verdict::evidence_split("### R1\nFAIL: no\n\nEVIDENCE: INCONCLUSIVE\n").unwrap();
        assert_eq!(
            Contradiction::find(&split, "Do it.").settle(&split).unwrap(),
            "### R1\nFAIL: no\n\nThe evidence ended in INCONCLUSIVE, but R1 is FAIL.\nVERDICT: FAIL\n"
        );
    }

    #[test]
    fn a_proof_of_the_commit_the_checks_passed_on_is_told_not_to_run_them() {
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
    fn a_proof_is_told_nothing_of_checks_that_failed_or_passed_on_another_commit() {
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
    fn a_unit_with_no_proof_leaves_nothing_to_a_check() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(deferred_list(tmp.path(), "7").unwrap(), []);
    }

    #[test]
    fn the_last_proof_says_what_is_left_to_a_check() {
        let tmp = tempfile::tempdir().unwrap();
        let rounds = Rounds::new(tmp.path(), "7", KIND);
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
        Rounds::new(tmp.path(), "7", KIND)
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
        Rounds::new(tmp.path(), "7", KIND)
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
        Rounds::new(tmp.path(), "7", KIND)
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
        Rounds::new(tmp.path(), "7", KIND)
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
    fn the_note_lists_what_is_under_not_proven_when_nothing_else_is_unproven() {
        let tmp = tempfile::tempdir().unwrap();
        Rounds::new(tmp.path(), "7", KIND)
            .keep("### R1\nPASS\n\n## Not proven (Should, Could)\n\n### R2\nINCONCLUSIVE: no net\n\n## Workarounds\nNone\nVERDICT: INCONCLUSIVE\n")
            .unwrap();
        assert_eq!(
            unproven_list(tmp.path(), "7").unwrap(),
            ["### R2\nINCONCLUSIVE: no net"]
        );
    }

    #[test]
    fn the_note_keeps_a_must_written_before_the_not_proven_heading() {
        let tmp = tempfile::tempdir().unwrap();
        Rounds::new(tmp.path(), "7", KIND)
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
    fn a_requirement_is_carried_from_the_last_proof_that_judged_it_with_all_its_lines() {
        let asked = Asked {
            scope: Scope::Narrowed,
            why: String::new(),
            earlier: None,
            section: String::new(),
            from: vec![
                "### R1\nFAIL: broke\n### R5, R6\nPASS: ran\n### R6\nFAIL: broke\nVERDICT: FAIL\n"
                    .into(),
                "### R1\nPASS: ran\n### R2\nPASS: ran\nAFTER MERGE: the cache\n\
                 ### R3\nPASS: ran\nCHECK `e2e`: forge\n### R7\nPASS: ran\nVERDICT: PASS\n"
                    .into(),
            ],
        };
        let problem = |id: &str, lines: &str| {
            asked.carried_wrongly(&format!(
                "### {id}\nPASS (carried forward from 5b05db39): no{lines}\n"
            ))
        };
        for (heading, id) in [
            ("R1", "R1"),
            ("R4", "R4"),
            ("R7, R1", "R1"),
            ("R7, R5, and R4", "R4"),
            ("R5, R6", "R6"),
            ("R6", "R6"),
        ] {
            let said = problem(heading, "").unwrap();
            assert!(
                said.starts_with(&format!("it carried forward {id}, which")),
                "{said}"
            );
        }
        for heading in ["R5", "R7", "R5, R7"] {
            assert_eq!(problem(heading, ""), None, "{heading}");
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
    fn the_review_skill_answers_the_sections_that_say_what_to_carry_forward() {
        let skill = skill::load_for_unit(skill::REVIEW).unwrap();
        for words in [
            resolution::FIXED_HEADING,
            resolution::RESOLVED_PROOF_HEADING,
            resolution::WHOLE_HEADING,
            verdict::PROVED_ALL_FORMAT,
        ] {
            assert!(skill.contains(&format!("`{words}`")), "{words}");
        }
        for rule in [
            "in exactly that form",
            "when its line there names an earlier commit, keep that one",
            "`ns` refuses a review that carries one forward",
            "Write its CHECK and AFTER MERGE lines again",
            "start and run nothing, unless the prompt has a section `# The UI`: its screenshots are \
             taken every time",
        ] {
            assert!(skill.contains(rule), "{rule}");
        }
    }

    #[test]
    fn the_review_skill_passes_the_requirements_when_only_a_should_is_unproven() {
        let skill = skill::load_for_unit(skill::REVIEW).unwrap();
        for rule in [
            "A Should or Could that is INCONCLUSIVE does not change this",
            "`EVIDENCE: INCONCLUSIVE`: a Must is INCONCLUSIVE, and nothing is FAIL",
            "`EVIDENCE: FAIL`: a requirement is FAIL, a Should or Could too",
            "One with no priority, because the text has no Must, Should, Could or Won't headings, is a \
             Must",
        ] {
            assert!(skill.contains(rule), "{rule}");
        }
        assert!(skill.contains(&format!("`## {}`", verdict::NOT_PROVEN_HEADING)));
    }

    #[test]
    fn the_requirements_skill_says_when_to_leave_a_requirement_to_the_merge() {
        let skill = skill::load_for_unit(skill::SPEC).unwrap();
        // The mark `ns-sdlc-review` reads in a requirement.
        assert!(skill.contains("ends with `Proven by: after merge`"));
        assert!(skill.contains("can only be seen once the change has merged"));
    }

    #[test]
    fn the_review_skill_says_when_to_leave_a_requirement_to_a_check_or_the_merge() {
        let skill = skill::load_for_unit(skill::REVIEW).unwrap();
        // The words `ns` reads from the evidence.
        assert!(skill.contains(&format!("``{}``", verdict::CHECK_FORMAT)));
        assert!(skill.contains(&format!("`{}: <why>`", verdict::AFTER_MERGE_WORDS)));
        for rule in [
            "`Proven by: after merge`",
            "`Proven by: check <name>`",
            "\"I could not run it here\" is no reason for either",
            "`EVIDENCE: PASS`: every Must is PASS, CHECK or AFTER MERGE, and nothing is FAIL",
        ] {
            assert!(skill.contains(rule), "{rule}");
        }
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
    fn a_proof_of_a_ui_change_is_told_what_to_show_and_what_to_write_when_no_page_does() {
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
    fn the_note_holds_the_whole_proof_when_no_section_is_marked() {
        let tmp = tempfile::tempdir().unwrap();
        Rounds::new(tmp.path(), "7", KIND)
            .keep("could not run it\nVERDICT: INCONCLUSIVE\n")
            .unwrap();
        let note = unproven_note(tmp.path(), "7").unwrap();
        assert!(note.contains("could not run it"), "{note}");
    }
}
