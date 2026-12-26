//! Who let the spec and the plan of a unit go on. A person approves every spec, and the plan of a
//! risky change; `ns` clears any other plan, and an intent that needs no spec. Each is a comment on
//! the unit, bound to the exact text by its fingerprint, so a text that changes is asked for again.
//! The approval of a merge is another thing, in `approvals`.
//!
//! Only the team's comments count, and only as they were posted: an account outside the team can
//! approve nothing, and an edit makes no approval. `ns` cannot tell a session from the person whose
//! account both use; `containment` and the hook of `supervise` keep a session from approving.

use std::path::Path;

use anyhow::{bail, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::forge::{self, Comment, Forge, Unit};
use crate::record::{self, Record, Records};
use crate::{auto, brief};

/// What a comment lets go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Subject {
    /// The unit's title and description, to be built with no spec.
    Intent,
    Record(Record),
}

/// Whose word a comment is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Word {
    /// A person approved it.
    Approved,
    /// `ns` judged that no person is needed.
    Cleared,
}

/// The start of the lines that open such a comment, whatever they let go on.
pub const MARKERS: [&str; 2] = ["<!-- ns:approved", "<!-- ns:cleared"];

/// The line that opens a comment in which somebody on the team approves `record` by hand.
pub fn by_hand(record: Record) -> String {
    format!("/approve {}", record.name())
}

impl Subject {
    fn name(self) -> &'static str {
        match self {
            Subject::Intent => "intent",
            Subject::Record(record) => record.name(),
        }
    }
}

fn marker(word: Word, subject: Subject, fingerprint: &str) -> String {
    let start = match word {
        Word::Approved => MARKERS[0],
        Word::Cleared => MARKERS[1],
    };
    format!("{start} {} {fingerprint} -->", subject.name())
}

/// The first 16 digits of the hash of `texts`, each kept apart from the next.
pub(crate) fn fingerprint(texts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for text in texts {
        // A description edited in a browser has the line ends of a form.
        let text = text.replace("\r\n", "\n");
        let text = text.trim();
        hash.update((text.len() as u64).to_be_bytes());
        hash.update(text.as_bytes());
    }
    let hash = hash.finalize();
    hash[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// The fingerprint of the intent of `unit`, whose body is its description alone.
pub fn intent_fingerprint(unit: &Unit) -> String {
    fingerprint(&[&unit.title, &unit.body])
}

/// The fingerprint of `record` among `records` of `unit`. A plan's covers what it was made from, the
/// spec or else the intent, so a new spec asks for the plan again too.
fn record_fingerprint(unit: &Unit, records: &Records, record: Record) -> Option<String> {
    match (record, &records.spec, &records.plan) {
        (Record::Spec, spec, _) => Some(fingerprint(&[spec.as_ref()?])),
        (Record::Plan, Some(spec), plan) => Some(fingerprint(&[spec, plan.as_ref()?])),
        (Record::Plan, None, plan) => Some(fingerprint(&[&unit.title, &unit.body, plan.as_ref()?])),
    }
}

/// An approval or a clearance, as its comment gives it.
#[derive(Debug, PartialEq, Eq)]
struct Given {
    /// The account that posted it.
    by: String,
    /// When, in seconds since the epoch.
    at: i64,
    /// What the comment says below its first line.
    words: String,
}

/// Whether `comment` is one with which `ns` said that an intent or a plan waits for no person.
pub fn is_clearance(comment: &Comment) -> bool {
    comment.from_team && record::opened(&comment.body).starts_with(MARKERS[1])
}

/// The first of `comments` for which `opens` accepts the first line, from the team and as it was
/// posted.
fn given_find(comments: &[Comment], opens: impl Fn(&Comment, &str) -> bool) -> Option<Given> {
    comments
        .iter()
        .filter(|c| c.from_team && c.changed_at == c.at)
        .find_map(|c| {
            let text = record::opened(&c.body);
            let (first, rest) = text.split_once('\n').unwrap_or((&text, ""));
            opens(c, first.trim_end()).then(|| Given {
                by: c.author.clone(),
                at: c.at,
                words: rest.trim().to_string(),
            })
        })
}

fn marked_find(comments: &[Comment], word: Word, subject: Subject, of: &str) -> Option<Given> {
    let line = marker(word, subject, of);
    given_find(comments, |_, first| first == line)
}

/// The approval of `record` as it is now: one `ns` recorded, or one by hand that came after the last
/// change of the text, for it names none.
fn approval_find(
    unit: &Unit,
    comments: &[Comment],
    records: &Records,
    record: Record,
) -> Option<Given> {
    let of = record_fingerprint(unit, records, record)?;
    if let Some(given) = marked_find(comments, Word::Approved, Subject::Record(record), &of) {
        return Some(given);
    }
    let from: &[Record] = match record {
        Record::Spec => &[Record::Spec],
        Record::Plan => &[Record::Spec, Record::Plan],
    };
    let changed = from
        .iter()
        .filter_map(|r| record::current(comments, *r))
        .map(|(comment, _)| comment.changed_at)
        .max()?;
    let line = by_hand(record);
    // A session says that it posted a comment; that one is not a person's.
    given_find(comments, |c, first| {
        first == line && c.at > changed && !c.body.trim_start().starts_with('🤖')
    })
}

/// Whether the unit's run has started, as the run log has it. One that has is not asked why it had no spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Begun {
    Yes,
    No,
}

/// Why a unit waits before it is planned or built, and what a person does about it. As an error, why
/// a session was not started for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waits {
    unit: u64,
    pub why: String,
    pub next: String,
}

impl std::fmt::Display for Waits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Waits { unit, why, next } = self;
        write!(f, "unit {unit} waits for an approval: {why}. Next: {next}")
    }
}

impl std::error::Error for Waits {}

/// The wait `error` is, however much context is on top of it.
pub fn waits_of(error: &anyhow::Error) -> Option<&Waits> {
    error.downcast_ref::<Waits>()
}

/// Why `unit`, whose body is its description alone, waits because no person approved its spec.
pub fn spec_waits_find(unit: &Unit, comments: &[Comment]) -> Option<Waits> {
    let records = Records::of(comments);
    records.spec.as_ref()?;
    if approval_find(unit, comments, &records, Record::Spec).is_some() {
        return None;
    }
    Some(record_waits(unit, &records, Record::Spec))
}

fn record_waits(unit: &Unit, records: &Records, record: Record) -> Waits {
    let (number, name) = (unit.number, record.name());
    let of = record_fingerprint(unit, records, record).unwrap_or_default();
    let again = match record {
        Record::Spec => String::new(),
        Record::Plan => format!("; `ns unit plan {number}` plans it again instead"),
    };
    Waits {
        unit: number,
        why: format!("no person has approved its {name} as it is now"),
        next: format!(
            "read it with `ns unit show {number}`, then `ns unit approve {number} --{name} {of}`, \
             or comment `{}` on the unit{again}",
            by_hand(record)
        ),
    }
}

/// Why `unit`, whose body is its description alone, may not be built now, or `None` when it may.
pub fn waits_find(unit: &Unit, comments: &[Comment], begun: Begun) -> Option<Waits> {
    let number = unit.number;
    let waits = |why: &str, next: String| {
        Some(Waits {
            unit: number,
            why: why.to_string(),
            next,
        })
    };
    if let Some(spec) = spec_waits_find(unit, comments) {
        return Some(spec);
    }
    let records = Records::of(comments);
    let cleared = |subject, of: Option<String>| {
        of.is_some_and(|of| marked_find(comments, Word::Cleared, subject, &of).is_some())
    };
    let plan_cleared = || {
        let of = record_fingerprint(unit, &records, Record::Plan);
        cleared(Subject::Record(Record::Plan), of)
    };
    match (&records.spec, &records.plan) {
        (_, Some(plan)) if brief::is_cut(plan) => waits(
            "its plan cuts it into child units, which a person approves",
            "approve the cut in a session with `ns-sdlc-plan`, which files the child units".into(),
        ),
        (Some(_), Some(_)) => {
            let approved = approval_find(unit, comments, &records, Record::Plan).is_some();
            (!approved && !plan_cleared()).then(|| record_waits(unit, &records, Record::Plan))
        }
        (None, Some(_)) if !plan_cleared() => waits(
            "it has a plan and no spec, and nothing says that it may skip the spec",
            format!(
                "`ns unit plan {number}` plans and judges it again, or `ns unit define {number}` \
                 gives it a spec"
            ),
        ),
        (None, None)
            if begun == Begun::No && !cleared(Subject::Intent, Some(intent_fingerprint(unit))) =>
        {
            waits(
                "it has no spec, and nothing says that it may skip it as it is now",
                format!(
                    "`ns unit triage {number}` judges whether it may, or `ns unit define {number}` \
                     gives it a spec"
                ),
            )
        }
        (None, Some(_)) | (Some(_) | None, None) => None,
    }
}

/// Whether what the unit's spec was approved for still has to be planned: an approved spec with no
/// plan that may be built from.
pub fn plan_due(unit: &Unit, comments: &[Comment]) -> bool {
    let records = Records::of(comments);
    records.spec.is_some() && spec_waits_find(unit, comments).is_none() && records.plan.is_none()
}

/// The first line of a comment that clears the intent of `unit`, whose body is its description alone.
pub fn intent_cleared_line(unit: &Unit) -> String {
    marker(Word::Cleared, Subject::Intent, &intent_fingerprint(unit))
}

/// Says on `unit` that its plan, among `records`, waits for no person, for `reason`.
pub fn plan_clear(
    forge: &dyn Forge,
    repo: &Path,
    unit: &Unit,
    records: &Records,
    reason: &str,
) -> Result<()> {
    let Some(of) = record_fingerprint(unit, records, Record::Plan) else {
        bail!("unit {} has no plan", unit.number);
    };
    let skipped = match records.spec {
        Some(_) => "",
        None => " The spec was skipped: the intent itself says what passes or fails, and the change is not risky.",
    };
    let text = format!(
        "{}\nThe plan waits for no person: no path it names has an owner in `CODEOWNERS`, and the \
         risk classifier passed it. The merge is judged by the files that did change.{skipped}\n\nIts reason: {}\n",
        marker(Word::Cleared, Subject::Record(Record::Plan), &of),
        quoted(reason)
    );
    forge::unit_comment_post(forge, repo, unit.number, &text)
}

/// `text`, a model's words, as code on one line, so that it is shown as it is.
pub fn quoted(text: &str) -> String {
    format!("`{}`", text.replace('`', "'").replace(['\n', '\r'], " "))
}

/// Records on unit `number` that a person approved its `record`, the text with the fingerprint
/// `wanted`, with their words in `note`. What it returns says what was approved and what comes next. Only for a
/// person, or a session they told to in the conversation.
pub fn approve(
    forge: &dyn Forge,
    repo: &Path,
    number: u64,
    record: Record,
    wanted: &str,
    note: Option<&str>,
) -> Result<Value> {
    let unit = forge.unit_get(repo, number)?;
    if !unit.from_team {
        bail!("the author of unit {number} is not on the team");
    }
    let comments = forge.unit_comments_list(repo, number)?;
    let records = Records::of(&comments);
    let name = record.name();
    let Some(of) = record_fingerprint(&unit, &records, record) else {
        bail!("unit {number} has no {name} to approve");
    };
    if of != wanted {
        bail!(
            "the {name} of unit {number} is {of} now, and not {wanted}: it changed, or that is \
             another text. Read it again with `ns unit show {number}`. Nothing was approved."
        );
    }
    if record == Record::Plan {
        if records.plan.as_deref().is_some_and(brief::is_cut) {
            bail!("the plan of unit {number} cuts it into child units: approve the cut in a session with `ns-sdlc-plan`, which files them");
        }
        if records.spec.is_none() {
            bail!("unit {number} has no spec, and a person approves that first: `ns unit define {number}`");
        }
        if let Some(waits) = spec_waits_find(&unit, &comments) {
            bail!("approve the spec before its plan: {waits}");
        }
    }
    let given = approval_find(&unit, &comments, &records, record);
    let by = match &given {
        Some(given) => given.by.clone(),
        None => {
            let by = forge.login_get(repo)?;
            let words = note.map_or(String::new(), |note| {
                let lines: Vec<String> = note.lines().map(|l| format!("> {l}")).collect();
                format!(" Their words:\n\n{}", lines.join("\n"))
            });
            let text = format!(
                "{}\nA person approved the {name} of this unit, `{of}`, in a session or on a terminal, \
                 and `ns` recorded it as `{by}`.{words}\n",
                marker(Word::Approved, Subject::Record(record), &of)
            );
            forge::unit_comment_post(forge, repo, number, &text)?;
            by
        }
    };
    let ready = unit.labels.iter().any(|l| l == auto::READY);
    let next = match record {
        Record::Spec if ready && records.plan.is_none() => {
            format!("`ns unit run {number}` builds it, and `ns unit plan {number}` plans it first")
        }
        Record::Spec => format!("`ns unit plan {number}` plans it"),
        Record::Plan => format!("`ns unit run {number}` builds it"),
    };
    Ok(json!({
        "unit": number, "approved": name, "fingerprint": of, "by": by, "next": next,
    }))
}

/// Like [`approve`], for the text `spec` of unit `number`, which the person just said yes to.
pub fn spec_approve(forge: &dyn Forge, repo: &Path, number: u64, spec: &str) -> Result<()> {
    approve(
        forge,
        repo,
        number,
        Record::Spec,
        &fingerprint(&[spec]),
        None,
    )
    .map(|_| ())
}

/// The run log's `records` entry for `unit`: the fingerprint of its spec and of its plan, when each
/// was last changed and when a person approved it, `null` when nobody did or had to. The times are in
/// seconds since the epoch.
pub fn entry(unit: &Unit, comments: &[Comment]) -> Value {
    let records = Records::of(comments);
    let of = |record: Record| {
        let (comment, _) = record::current(comments, record)?;
        Some(json!({
            "fingerprint": record_fingerprint(unit, &records, record),
            "written": comment.changed_at,
            "approved": approval_find(unit, comments, &records, record).map(|given| given.at),
        }))
    };
    json!({ "spec": of(Record::Spec), "plan": of(Record::Plan) })
}

/// The records of `unit` with their fingerprints, and who approved each and when, for a person to
/// read before they approve one.
pub fn describe(unit: &Unit, comments: &[Comment]) -> Value {
    let records = Records::of(comments);
    let described = |record: Record, text: &Option<String>| -> Value {
        let (Some(text), Some(of)) = (text, record_fingerprint(unit, &records, record)) else {
            return Value::Null;
        };
        let cleared = marked_find(comments, Word::Cleared, Subject::Record(record), &of);
        json!({
            "text": text,
            "fingerprint": of,
            "approved": approval_find(unit, comments, &records, record).map(given_describe),
            "cleared": cleared.map(given_describe),
        })
    };
    json!({
        "spec": described(Record::Spec, &records.spec),
        "plan": described(Record::Plan, &records.plan),
    })
}

fn given_describe(given: Given) -> Value {
    let at = chrono::DateTime::from_timestamp(given.at, 0).map(|t| t.to_rfc3339());
    json!({ "by": given.by, "at": at, "words": given.words })
}
