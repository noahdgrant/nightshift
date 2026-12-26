//! `ns scan run`, and the scan of a night: a session reads one part of the code for security faults
//! and drift from the coding standards, another one checks each finding, and `ns` files the worst as
//! bugs' intents for a person to triage. Every session only reads. Whoever can read the repository
//! can read a unit, so a security fault is filed only where that is nobody else: in a private one.
//!
//! The date alone says which part it is, so there is no place to keep and none to lose. A file is in
//! the part its path says, whatever else is in the repository, and the number of parts is a power of
//! two: when it doubles, each part is cut in two and the round goes on. Seven has no factor in
//! common with it, so even a scan on the same day of each week reads every part in as many weeks as
//! there are parts.

use std::collections::BTreeSet;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use chrono::{Datelike, NaiveDate};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::finding::{self, Intent, DECISION};
use crate::forge::{Forge, Unit};
use crate::harness::{Harness, Reply, Sessions};
use crate::runlog::RunLog;
use crate::states::{review, review_page, standards};
use crate::token_totals::Sum;
use crate::vcs::Vcs;
use crate::withheld::Withheld;
use crate::{labels, lock, marker, os, policies, skill, withheld};

/// About how many bytes of code a part has at most, which one session can read.
const PART_BYTES: u64 = 256 * 1024;

/// The most units one scan files.
const FILED_MAX: usize = 3;

/// The most findings one scan has checked, each by one session.
const CHECKED_MAX: usize = 5;

/// What each scan so far did, one event each.
pub fn kept_open(vcs: &dyn Vcs, root: &Path) -> Result<RunLog> {
    RunLog::sibling_open(vcs, root, "scans.jsonl")
}

/// What a finding that is not filed tells its reader.
const WITHHELD: &str =
    "It may be a security fault, and the repository is not known to be private, \
     so `ns` did not file it: this file is all there is of it. While the file is here, the same \
     finding is not reported again. Delete it once the fault is fixed.";

const SCAN: &str = include_str!("../prompts/scan.md");
const CHECK: &str = include_str!("../prompts/scan-check.md");

/// The part of the code one scan reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// From 1 to `of`.
    pub number: u64,
    pub of: u64,
    /// The paths of its files, from the repository root.
    pub files: Vec<String>,
}

impl Part {
    /// The part that is read on `date` of the code at `root`: the tracked files that are neither
    /// docs, empty nor binary.
    pub fn find(vcs: &dyn Vcs, root: &Path, date: NaiveDate) -> Result<Part> {
        let mut code = Vec::new();
        let mut bytes = 0;
        for path in vcs.workspace_files_list(root)? {
            let size = match review::is_doc(&path) {
                true => 0,
                false => code_size(&root.join(&path))?,
            };
            if size > 0 {
                bytes += size;
                code.push(path);
            }
        }
        let of = parts_count(bytes);
        let day = u64::from(date.num_days_from_ce().unsigned_abs());
        code.retain(|path| hash(path) % of == day % of);
        code.sort();
        Ok(Part {
            number: day % of + 1,
            of,
            files: code,
        })
    }

    /// The fields of an event that name the part.
    fn json(&self) -> Value {
        json!({ "part": self.number, "parts": self.of, "files": self.files })
    }
}

fn parts_count(bytes: u64) -> u64 {
    bytes.div_ceil(PART_BYTES).next_power_of_two()
}

/// A number for `path` that is the same on every machine and in every version of `ns`.
fn hash(path: &str) -> u64 {
    let digest = Sha256::digest(path.as_bytes());
    digest.iter().take(8).fold(0, |n, b| n << 8 | u64::from(*b))
}

/// The size of the file at `path`, or 0 when it is no text: a binary, a link, another repository or
/// one that is tracked and not there.
fn code_size(path: &Path) -> Result<u64> {
    let read = || -> std::io::Result<u64> {
        let about = path.symlink_metadata()?;
        if !about.is_file() {
            return Ok(0);
        }
        let mut head = Vec::new();
        std::fs::File::open(path)?
            .take(8_000)
            .read_to_end(&mut head)?;
        Ok(if head.contains(&0) { 0 } else { about.len() })
    };
    match read() {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(0),
        size => size.with_context(|| format!("cannot read {}", path.display())),
    }
}

/// Whether one of `scans`, the events kept, is of a whole scan on `date`, so that another would only
/// read the same part.
pub fn is_done(date: NaiveDate, scans: &[Value]) -> bool {
    let date = date.to_string();
    scans
        .iter()
        .any(|scan| scan["date"] == date.as_str() && scan["scan"] == "scanned")
}

/// What a scan of `part` on `date` would read, as an event.
pub fn planned_line(date: NaiveDate, part: &Part) -> Value {
    let mut line = part.json();
    line["scan"] = "planned".into();
    line["date"] = date.to_string().into();
    line
}

/// Where a finding is kept for a person.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Kept {
    Unit(u64),
    /// The file of a finding that was not filed, as [`withheld`] says.
    Withheld(PathBuf),
}

/// What became of a finding.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    New(Kept),
    /// It was kept there already.
    Known(Kept),
    /// The second session did not confirm it, for this reason.
    Rejected(String),
    /// None of these, for this reason.
    LeftOut(String),
}

/// A finding once the scan is done with it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Judged {
    /// Empty when its session gave none that can be read.
    title: String,
    /// Where it is, as [`withheld::place_of`] gives it.
    place: Option<String>,
    outcome: Outcome,
}

impl Judged {
    fn left_out(title: impl Into<String>, why: impl Into<String>) -> Judged {
        Judged {
            title: title.into(),
            place: None,
            outcome: Outcome::LeftOut(why.into()),
        }
    }

    /// What the first session left out as `name`, which `kept` is, with the words `saw` beside it.
    /// Beside the name of a withheld finding only a place in one of `files` is kept.
    fn known(name: &str, saw: String, files: &[String], kept: Option<Kept>) -> Judged {
        let private = withheld::is_named_in(name) || withheld::is_named_in(&saw);
        Judged {
            place: files
                .iter()
                .filter(|file| saw.contains(file.as_str()))
                .find_map(|file| withheld::place_of(&saw, file)),
            title: if private { String::new() } else { saw },
            outcome: match kept {
                Some(kept) => Outcome::Known(kept),
                None => Outcome::LeftOut(taken_for_none(name)),
            },
        }
    }

    /// The finding in the event that is kept. One that is withheld is told by its file, and one that
    /// was taken for that by its own place too, for it may be another.
    fn json(&self) -> Value {
        let (result, more) = match &self.outcome {
            Outcome::New(Kept::Unit(unit)) => ("filed", json!({ "unit": unit })),
            Outcome::Known(Kept::Unit(unit)) => ("known", json!({ "unit": unit })),
            Outcome::New(Kept::Withheld(path)) => {
                return json!({ "result": "withheld", "withheld": path })
            }
            Outcome::Known(Kept::Withheld(path)) => {
                return json!({ "result": "known", "withheld": path, "place": self.place })
            }
            Outcome::Rejected(why) => ("rejected", json!({ "reason": why })),
            Outcome::LeftOut(why) => ("left_out", json!({ "reason": why })),
        };
        let mut line = more;
        line["result"] = result.into();
        line["title"] = self.title.as_str().into();
        line
    }
}

/// What one scan did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scan {
    pub date: NaiveDate,
    pub part: Part,
    /// Those the first session took for known, then the others, the worst first.
    findings: Vec<Judged>,
    /// The sessions and their tokens.
    cost: Sum,
    /// Whether it ended early because the runner was stopped.
    stopped: bool,
    /// Why the scan went wrong, if it did.
    failure: Option<String>,
}

impl Scan {
    /// What `of` finds in the outcome of each finding.
    fn each<'a, T: 'a>(&'a self, of: impl Fn(&'a Outcome) -> Option<T> + 'a) -> Vec<T> {
        self.findings
            .iter()
            .filter_map(|f| of(&f.outcome))
            .collect()
    }

    /// The units filed, the worst finding first.
    fn filed(&self) -> Vec<u64> {
        self.each(|o| match o {
            Outcome::New(Kept::Unit(unit)) => Some(*unit),
            _ => None,
        })
    }

    /// The files of the findings that were not filed for what they are.
    pub fn withheld(&self) -> Vec<&PathBuf> {
        self.each(|o| match o {
            Outcome::New(Kept::Withheld(path)) => Some(path),
            _ => None,
        })
    }

    /// The units that had a finding already, open or dismissed.
    fn known(&self) -> Vec<u64> {
        self.each(|o| match o {
            Outcome::Known(Kept::Unit(unit)) => Some(*unit),
            _ => None,
        })
    }

    /// The files of the findings that were withheld by an earlier scan.
    fn known_withheld(&self) -> Vec<&PathBuf> {
        self.each(|o| match o {
            Outcome::Known(Kept::Withheld(path)) => Some(path),
            _ => None,
        })
    }

    fn rejected(&self) -> usize {
        self.each(|o| matches!(o, Outcome::Rejected(_)).then_some(()))
            .len()
    }

    fn left_out(&self) -> usize {
        self.each(|o| matches!(o, Outcome::LeftOut(_)).then_some(()))
            .len()
    }

    /// How many findings it kept for a person, filed or withheld.
    fn new_count(&self) -> usize {
        self.filed().len() + self.withheld().len()
    }

    /// Whether the scan did not do its work, which a person must hear of.
    pub fn failed(&self) -> bool {
        self.failure.is_some()
    }

    /// The event of `docs/EVENTS.md`, as it is printed: with no word of what a finding is about.
    pub fn line(&self) -> Value {
        let mut line = self.part.json();
        line["scan"] = match (self.failed(), self.stopped) {
            (true, _) => "failed",
            (false, true) => "stopped",
            (false, false) => "scanned",
        }
        .into();
        line["date"] = self.date.to_string().into();
        line["filed"] = self.filed().into();
        line["withheld"] = json!(self.withheld());
        line["known"] = self.known().into();
        line["known_withheld"] = json!(self.known_withheld());
        line["rejected"] = self.rejected().into();
        line["left_out"] = self.left_out().into();
        line["tokens"] = self.cost.json();
        if let Some(why) = &self.failure {
            line["reason"] = why.as_str().into();
        }
        line
    }

    /// The event as this machine keeps it, with each finding.
    fn line_kept(&self) -> Value {
        let mut line = self.line();
        line["findings"] = self.findings.iter().map(Judged::json).collect();
        line
    }

    /// What a person reads of it.
    pub fn describe(&self) -> String {
        let list = |named: Vec<String>| match named.is_empty() {
            true => "none".to_string(),
            false => named.join(", "),
        };
        let units = |units: Vec<u64>| units.iter().map(|u| format!("#{u}")).collect::<Vec<_>>();
        let paths = |paths: Vec<&PathBuf>| -> Vec<String> {
            paths.iter().map(|p| p.display().to_string()).collect()
        };
        let ended = match &self.failure {
            Some(why) => format!(" It ended early: {why}."),
            None if self.stopped => " It ended early: the runner was stopped.".to_string(),
            None => String::new(),
        };
        let withheld = match self.withheld() {
            none if none.is_empty() => String::new(),
            some => format!(
                " Withheld, as possible security faults in a repository that is not known to be \
                 private: {}, in {}.",
                some.len(),
                paths(some).join(", ")
            ),
        };
        let mut known = units(self.known());
        known.extend(paths(self.known_withheld()));
        format!(
            "Read part {} of {} (files: {}).{ended} Findings: {}. Filed for a person to triage: {}.{withheld} \
             Known already: {}. Not confirmed: {}. Left out: {}. Sessions: {} ({}).",
            self.part.number,
            self.part.of,
            self.part.files.len(),
            self.findings.len(),
            list(units(self.filed())),
            list(known),
            self.rejected(),
            self.left_out(),
            self.cost.sessions(),
            self.cost.text(),
        )
    }
}

/// What a scan is made with.
pub struct Scanner<'a> {
    pub vcs: &'a dyn Vcs,
    pub forge: &'a dyn Forge,
    pub harness: &'a dyn Harness,
    /// The repository's main checkout, whose code is read.
    pub root: &'a Path,
    /// Where `ns` keeps its locks for the repository.
    pub state_dir: &'a Path,
    pub sessions: &'a Sessions<'a>,
}

impl Scanner<'_> {
    /// Scans the part of `date`, prints what came of it and keeps that.
    pub fn run(&self, date: NaiveDate) -> Result<Scan> {
        let scan = self.scan(date, Part::find(self.vcs, self.root, date)?);
        println!("{}", scan.line());
        for path in scan.withheld() {
            eprintln!(
                "ns: scan: a finding may be a security fault and was not filed, since the repository \
                 is not known to be private; read it in {}, and delete that file once it is fixed",
                path.display()
            );
        }
        let kept = kept_open(self.vcs, self.root)?;
        // It names findings that nobody has looked at yet.
        kept.private_ensure()?;
        kept.append(&scan.line_kept())?;
        Ok(scan)
    }

    /// Scans `part`. Whatever goes wrong is in the result, with what was done and used before it.
    fn scan(&self, date: NaiveDate, part: Part) -> Scan {
        let mut scan = Scan {
            date,
            part,
            findings: Vec::new(),
            cost: Sum::default(),
            stopped: false,
            failure: None,
        };
        if !scan.part.files.is_empty() {
            if let Err(e) = self.part_scan(&mut scan) {
                scan.failure = Some(format!("{e:#}"));
            }
        }
        scan
    }

    fn part_scan(&self, scan: &mut Scan) -> Result<()> {
        // Two at once would file the same findings twice.
        let _lock = lock::lock_take(self.state_dir, "scan.lock", "another ns is scanning")?;
        let known = self.known_read(&scan.part.files)?;
        let rules = rules(self.root)?;
        let files = scan.part.files.join("\n");
        let reply = self.session(
            scan,
            format!(
                "{}\n\n{rules}\n\n{}\n\n# The files of the part\n\n{files}\n",
                SCAN.trim_end(),
                known.section
            ),
        )?;
        if !reply.success {
            bail!("the harness did not finish reading the part");
        }
        let secrets = finding::secrets();
        let read = parse(&reply.text, &secrets)?;
        for (name, saw) in read.known {
            let kept = known.find(&name);
            scan.findings
                .push(Judged::known(&name, saw, &scan.part.files, kept));
        }
        let nothing_read = read.findings.is_empty();
        let first_fault = read.faults.first().map(|f| f.to_string());
        let start = scan.findings.len();
        for found in &read.findings {
            scan.findings.push(Judged {
                place: withheld::place_of(&found.intent.text, &found.file),
                ..Judged::left_out(&found.intent.title, "the scan ended before its turn")
            });
        }
        // One that cannot be read is no reason to lose the others.
        for fault in read.faults {
            scan.findings.push(Judged::left_out("", fault));
        }
        if let (true, Some(fault)) = (nothing_read, first_fault) {
            bail!("no finding of the session can be read: {fault}");
        }
        let mut checked = 0;
        for (at, found) in (start..).zip(&read.findings) {
            // Its own file's turn comes, with what is known of that.
            let outcome = if !scan.part.files.contains(&found.file) {
                Outcome::LeftOut(format!("{} is in another part", found.file))
            } else if let Some(kept) = known.titled(&found.intent.title) {
                Outcome::Known(kept)
            } else if scan.new_count() == FILED_MAX || checked == CHECKED_MAX {
                Outcome::LeftOut("the scan had its most without it".to_string())
            } else if os::runner_stop_requested().is_some() {
                scan.stopped = true;
                break;
            } else {
                checked += 1;
                self.check(scan, found, &known, &rules, &secrets)?
            };
            scan.findings[at].outcome = outcome;
        }
        Ok(())
    }

    /// Has a second session check `found`, and keeps it for a person when that confirms it.
    fn check(
        &self,
        scan: &mut Scan,
        found: &Finding,
        known: &Known,
        rules: &str,
        secrets: &[String],
    ) -> Result<Outcome> {
        let reply = self.session(
            scan,
            format!(
                "{}\n\n{}\n\n# The finding\n\nIt belongs to `{}`. Its title is: {}\n\n{}\n\n{rules}\n\n{}\n",
                CHECK.trim_end(),
                review::VERIFIER_ANSWER,
                found.file,
                found.intent.title,
                found.intent.text.trim(),
                known.section
            ),
        )?;
        let reason = match answer(&reply) {
            Answer::Known(name) => {
                return Ok(match known.find(&name) {
                    Some(kept) => Outcome::Known(kept),
                    // Nothing that can have it, so the answer is worth nothing.
                    None => Outcome::LeftOut(taken_for_none(&name)),
                });
            }
            Answer::None => {
                return Ok(Outcome::LeftOut(
                    "its check gave no clear answer".to_string(),
                ));
            }
            Answer::NotConfirmed(reason) => {
                return Ok(Outcome::Rejected(finding::text_clean(&reason, secrets)));
            }
            Answer::Confirmed(reason) => finding::text_clean(&reason, secrets),
        };
        // Either session's word is enough to keep it from everyone who reads the repository.
        let kind = found.kind.max(kind_of(&reply.text));
        // Nor is what says something of a withheld finding published.
        let kind = match [&found.intent.title, &found.intent.text, &reply.text]
            .iter()
            .any(|text| withheld::is_named_in(text))
        {
            true => Kind::Security,
            false => kind,
        };
        let title = &found.intent.title;
        Ok(Outcome::New(
            if kind == Kind::Security && !self.is_private() {
                let text = found.description(&reason, WITHHELD);
                Kept::Withheld(withheld::keep(self.state_dir, scan.date, title, &text)?)
            } else {
                let text = found.description(&reason, DECISION);
                Kept::Unit(finding::file(self.forge, self.root, title.clone(), text)?)
            },
        ))
    }

    /// Whether the repository is surely private.
    fn is_private(&self) -> bool {
        self.forge
            .repository_is_private(self.root)
            .unwrap_or_else(|e| {
                eprintln!(
                    "ns: scan: cannot tell whether the repository is private, so it is taken as public: {e:#}"
                );
                false
            })
    }

    /// Runs one session and adds what it used to the cost of `scan`.
    fn session(&self, scan: &mut Scan, prompt: String) -> Result<Reply> {
        let result = finding::session_run(self.harness, self.root, prompt, self.sessions);
        scan.cost.result_add(self.harness, &result);
        result
    }

    /// Reads the findings that are filed or dismissed already, for a scan of `files`.
    fn known_read(&self, files: &[String]) -> Result<Known> {
        let open = finding::open_list(self.forge, self.root)?;
        let mut dismissed = finding::dismissed_list(self.forge, self.root)?;
        dismissed.retain(|unit| file_of(unit).is_some());
        // Those of another file cannot be this part's, unless that file was moved here.
        let near = |unit: &Unit| {
            file_of(unit).is_some_and(|file| {
                files.iter().any(|f| f == file) || !self.root.join(file).exists()
            })
        };
        let (mut near_dismissed, others): (Vec<Unit>, Vec<Unit>) =
            dismissed.into_iter().partition(near);
        for unit in &mut near_dismissed {
            finding::reason_add(self.forge, self.root, unit)?;
        }
        let withheld = withheld::list(self.state_dir)?;
        Ok(Known {
            section: format!(
                "# The open units\n\n{}\n# The open findings of this part\n\n{}\n\
                 # The dismissed findings of this part\n\n{}\n\
                 # The dismissed findings of other parts\n\n{}\n\
                 # The withheld findings\n\n{}",
                finding::titles_section(&open),
                finding::bodies_section(open.iter().filter(|unit| near(unit))),
                finding::bodies_section(&near_dismissed),
                finding::titles_section(&others),
                withheld::section(&withheld),
            ),
            dismissed: near_dismissed
                .iter()
                .chain(&others)
                .map(|u| u.number)
                .collect(),
            open,
            withheld,
        })
    }
}

/// The findings a session may say it has found again.
struct Known {
    /// The part of a prompt that shows them.
    section: String,
    /// Every open unit of the team.
    open: Vec<Unit>,
    /// The dismissed findings of scans.
    dismissed: Vec<u64>,
    withheld: Vec<Withheld>,
}

impl Known {
    /// What a session calls `name`: `#12`, or a withheld finding's own.
    fn find(&self, name: &str) -> Option<Kept> {
        let called = |w: &&Withheld| w.name().eq_ignore_ascii_case(name);
        if let Some(found) = self.withheld.iter().find(called) {
            return Some(Kept::Withheld(found.path.clone()));
        }
        let unit = finding::unit_parse(name).ok()?;
        let has =
            self.dismissed.contains(&unit) || self.open.iter().any(|open| open.number == unit);
        has.then_some(Kept::Unit(unit))
    }

    /// What is open or withheld with exactly this title.
    fn titled(&self, title: &str) -> Option<Kept> {
        if let Some(found) = self.withheld.iter().find(|w| w.title() == title) {
            return Some(Kept::Withheld(found.path.clone()));
        }
        let unit = self.open.iter().find(|unit| unit.title == title)?;
        Some(Kept::Unit(unit.number))
    }
}

/// The file the finding of `unit` belongs to, when a scan filed it: its first marker names it.
fn file_of(unit: &Unit) -> Option<&str> {
    marker::scanned_file(&unit.body)
}

/// Why a finding that a session took for `name`, which nothing has, is left out. What stands where the
/// name of a withheld finding should be may be words about it, and is not kept.
fn taken_for_none(name: &str) -> String {
    match withheld::is_named_in(name) {
        true => "it was taken for a withheld finding that is not there".to_string(),
        false => format!("it was taken for {name:?}, which is none"),
    }
}

/// What the code is held to, for either session: the security part of a review, the review page, the
/// coding standards and the policies a review works to.
fn rules(root: &Path) -> Result<String> {
    let page = match std::fs::read_to_string(root.join(review_page::PATH)) {
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        page => Some(page.with_context(|| format!("cannot read {}", review_page::PATH))?),
    };
    Ok(format!(
        "# Security\n\n{}\n\n{}\n\n# The coding standards\n\n{}\n\n{}",
        skill::review_area("Security")?,
        review_page::section(page.as_deref()),
        standards::read(root).trim_end(),
        policies::section(&policies::read(root)?, "review")
    ))
}

/// How bad a finding is, the worst first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Severity {
    Critical,
    Important,
}

/// What a finding is. Of two answers the greater one holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Drift,
    Security,
}

/// The kind that the lines of `text` give. Whatever does not clearly say drift, as two that differ,
/// is security.
fn kind_of(text: &str) -> Kind {
    let mut said = text.lines().filter_map(is_drift).peekable();
    match said.peek().is_some() && said.all(|drift| drift) {
        true => Kind::Drift,
        false => Kind::Security,
    }
}

/// Whether `line` says that a finding is drift. `None` when it gives no kind: it holds no `KIND:`, and
/// is no such line in other letters or bold either. Code that is quoted can have a field `kind`.
fn is_drift(line: &str) -> Option<bool> {
    let bare = |c: char| c.is_whitespace() || matches!(c, '*' | '_' | '`' | '-' | '>');
    let is = |kind: &str| kind.trim_matches(bare).to_ascii_lowercase();
    if let Some((_, kind)) = line.split_once("KIND:") {
        return Some(is(kind) == "drift");
    }
    let (label, kind) = line.split_once(':')?;
    let kind = is(kind);
    let gives = is(label) == "kind" && (kind == "drift" || kind.starts_with("security"));
    gives.then_some(kind == "drift")
}

/// One finding of the session that read the part, as it can be filed.
#[derive(Debug, PartialEq, Eq)]
struct Finding {
    kind: Kind,
    severity: Severity,
    file: String,
    intent: Intent,
}

impl Finding {
    /// The unit's description: the intent, below the marker, the `reason` it was confirmed for and
    /// what its reader does `next`.
    fn description(&self, reason: &str, next: &str) -> String {
        format!(
            "{}{} -->\n\nA scan of the code found this, and a second session that only \
             read confirmed it: {reason}\n\n{next}\n\n{}",
            marker::SCAN_OPEN,
            self.file,
            self.intent.text.trim()
        )
    }
}

/// What the session that read the part answered.
#[derive(Debug, Default, PartialEq, Eq)]
struct Reading {
    /// What it left out as known: the name of what has it, and what it saw.
    known: Vec<(String, String)>,
    /// The worst first.
    findings: Vec<Finding>,
    /// Why each of the others cannot be read, in words that say nothing of what it is about.
    faults: Vec<String>,
}

/// What a session says after `KNOWN:`: the name of what has the finding, and what else it says.
fn known_parse(said: &str) -> (&str, &str) {
    let (name, more) = said.trim().split_once(' ').unwrap_or((said.trim(), ""));
    (name.trim_matches(['`', ':', ',', '.']), more.trim())
}

/// Reads the reply: `KNOWN:` lines, then `NOTHING` or `FINDING` blocks.
fn parse(reply: &str, secrets: &[String]) -> Result<Reading> {
    // Wherever they stand, for one after a finding would be filed with it.
    let known = |l: &&str| l.trim().starts_with("KNOWN:");
    let (known, lines): (Vec<&str>, Vec<&str>) = reply.lines().partition(known);
    let mut blocks = lines.split(|l| l.trim() == "FINDING");
    let before = blocks.next().unwrap_or_default();
    let mut read = Reading::default();
    for said in known.iter().filter_map(|l| l.trim().strip_prefix("KNOWN:")) {
        let (name, saw) = known_parse(said);
        read.known
            .push((name.to_string(), finding::text_clean(saw, secrets)));
    }
    for block in blocks {
        match finding_parse(block, secrets) {
            Ok(finding) => read.findings.push(finding),
            Err(e) => read.faults.push(format!("{e:#}")),
        }
    }
    let none = read.findings.is_empty() && read.faults.is_empty();
    if none && !before.iter().any(|l| l.trim() == "NOTHING") {
        bail!("the session's answer has neither a NOTHING line nor a FINDING");
    }
    // One said twice would be filed twice.
    let mut titles = BTreeSet::new();
    read.findings
        .retain(|f| titles.insert(f.intent.title.clone()));
    read.findings.sort_by_key(|f| f.severity);
    Ok(read)
}

/// The path in `said`, which may be in backticks and have a line after it.
fn path_parse(said: &str) -> &str {
    let said = said.trim_matches('`');
    match said.split_once(':') {
        Some((path, line)) if line.starts_with(|c: char| c.is_ascii_digit()) => path,
        _ => said,
    }
}

fn finding_parse(lines: &[&str], secrets: &[String]) -> Result<Finding> {
    let intent = Intent::parse(lines)
        .context("a finding has no INTENT: line")?
        .map_err(|_| {
            anyhow!("a finding has no TITLE: line, or not the sections of a bug's intent")
        })?
        .clean(secrets);
    if labels::title_type_known(&intent.title).is_none() {
        bail!("a finding has a title that is no Conventional Commit title");
    }
    // Not the lines below it, which may quote anything.
    let at = lines.iter().position(|l| l.trim() == "INTENT:");
    let head = &lines[..at.unwrap_or(lines.len())];
    let field = |name: &str| {
        finding::field(head, name).with_context(|| format!("a finding has no {name} line"))
    };
    let severity = match field("SEVERITY:")?.to_ascii_lowercase().as_str() {
        "critical" => Severity::Critical,
        "important" => Severity::Important,
        _ => bail!("a finding has a severity that is neither critical nor important"),
    };
    Ok(Finding {
        // The lines below the head can only make it security.
        kind: kind_of(&head.join("\n")).max(kind_of(&lines.join("\n"))),
        severity,
        file: path_parse(&field("FILE:")?).to_string(),
        intent,
    })
}

/// What the session that checked a finding says.
#[derive(Debug, PartialEq, Eq)]
enum Answer {
    /// What has this name has it.
    Known(String),
    Confirmed(String),
    NotConfirmed(String),
    /// Nothing `ns` can read. A review takes that for a confirmation, but nobody waits for a scan.
    None,
}

fn answer(reply: &Reply) -> Answer {
    if !reply.success {
        return Answer::None;
    }
    let last = reply.text.lines().rfind(|l| !l.trim().is_empty());
    if let Some(name) = last.and_then(|l| l.trim().strip_prefix("KNOWN:")) {
        return Answer::Known(known_parse(name).0.to_string());
    }
    match review::vote_parse(&reply.text) {
        review::Vote::Confirmed(reason) => Answer::Confirmed(reason),
        review::Vote::NotConfirmed(reason) => Answer::NotConfirmed(reason),
        review::Vote::Unanswered => Answer::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTENT: &str = "INTENT:\n## What happens\na\n## What should happen\nb\n## How to reproduce it\nc\n## Impact\nd\n## Evidence\ne\n## Since when\nf\n";

    fn block(severity: &str, file: &str, title: &str) -> String {
        format!("FINDING\nSEVERITY: {severity}\nFILE: {file}\nTITLE: {title}\n{INTENT}")
    }

    /// Whether the file at `path` is read when only `days` are scanned, with as many parts as `of`
    /// says for each day.
    fn is_read(path: &str, days: impl Iterator<Item = i32>, of: impl Fn(i32) -> u64) -> bool {
        days.into_iter()
            .any(|day| hash(path) % of(day) == day as u64 % of(day))
    }

    #[test]
    fn the_number_of_parts_is_a_power_of_two_that_holds_the_code() {
        let kib = 1024;
        for (bytes, parts) in [(0, 1), (1, 1), (256 * kib, 1), (256 * kib + 1, 2)] {
            assert_eq!(parts_count(bytes), parts, "{bytes}");
        }
        assert_eq!(parts_count(600 * kib), 4);
        assert_eq!(parts_count(3_500 * kib), 16);
    }

    #[test]
    fn a_path_is_in_the_same_part_on_every_machine() {
        assert_eq!(hash("src/a.rs") % 16, 13);
        assert_eq!(hash("src/b.rs") % 16, 15);
    }

    #[test]
    fn every_file_is_read_whichever_night_of_the_week_scans_and_as_the_code_grows() {
        const START: i32 = 739_000;
        for n in 0..200 {
            let path = format!("src/file-{n}.rs");
            for night in 0..7 {
                // One night a week, for as many weeks as there are parts.
                let weekly = |weeks: i32| (0..weeks).map(move |week| START + night + 7 * week);
                assert!(is_read(&path, weekly(16), |_| 16), "{path}");
                // The code is close to where the parts double, and goes over it and back.
                let of = |day: i32| if day % 3 == 0 { 16 } else { 32 };
                assert!(is_read(&path, weekly(32), of), "{path}");
            }
        }
    }

    #[test]
    fn only_a_whole_scan_on_that_date_counts_as_done() {
        let [date, other] = [739_000, 739_016].map(NaiveDate::from_num_days_from_ce_opt);
        let [date, other] = [date.unwrap(), other.unwrap()];
        let kept = |scan: &str, date: NaiveDate| json!({ "scan": scan, "date": date.to_string() });
        assert!(is_done(
            date,
            &[kept("scanned", other), kept("scanned", date)]
        ));
        assert!(!is_done(
            date,
            &[kept("failed", date), kept("scanned", other)]
        ));
    }

    #[test]
    fn the_findings_are_read_with_the_worst_first_and_each_once() {
        let reply = [
            "Read it all.\nKNOWN: `#5` one more\nKNOWN: #6\n".to_string(),
            block("important", "src/a.rs", "fix: one"),
            block("critical", "`src/b.rs:12-14`", "fix: two"),
            block("Important", "src/a.rs", "fix: one"),
        ]
        .concat();
        let read = parse(&reply, &[]).unwrap();
        let seen: Vec<_> = read
            .findings
            .iter()
            .map(|f| (f.severity, f.file.as_str(), f.intent.title.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                (Severity::Critical, "src/b.rs", "fix: two"),
                (Severity::Important, "src/a.rs", "fix: one"),
            ]
        );
        assert!(read.findings[0].intent.text.ends_with("## Since when\nf"));
        let known = [("#5", "one more"), ("#6", "")].map(|(n, s)| (n.to_string(), s.to_string()));
        assert_eq!(read.known, known);
        assert_eq!(
            parse("All is well.\nNOTHING\n", &[]).unwrap(),
            Reading::default()
        );
    }

    #[test]
    fn a_finding_that_cannot_be_read_is_told_apart_and_says_nothing_of_itself() {
        let whole = block("critical", "src/a.rs", "fix: one");
        for bad in [
            &whole.replace("critical", "minor"),
            &whole.replace("FILE: src/a.rs\n", ""),
            &whole.replace("## Impact\nd\n", ""),
            &whole.replace("INTENT:", ""),
            &whole.replace("fix: one", "Hole one"),
            &whole.replace("fix: one", "hole: one"),
        ] {
            let read = parse(&format!("{bad}{whole}"), &[]).unwrap();
            assert_eq!((read.findings.len(), read.faults.len()), (1, 1), "{bad}");
            assert!(!read.faults[0].contains("one"), "{}", read.faults[0]);
        }
        for bad in ["all is well", "", "KNOWN: #5 it"] {
            assert!(parse(bad, &[]).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_a_clear_word_makes_a_finding_drift() {
        for clear in [
            "x\nKIND: Drift\ny",
            "**KIND: drift**",
            "**KIND:** `drift`",
            "**Kind**: drift\nkind: Kind::Other,",
        ] {
            assert_eq!(kind_of(clear), Kind::Drift, "{clear}");
        }
        for unclear in [
            "",
            "drift",
            "KIND:",
            "KIND: security",
            "KIND: drift, perhaps",
            "KIND: <security|drift>",
            "KIND: drift\nKIND: security",
            "**KIND: security**\nKIND: drift",
            "- **KIND:** security\nKIND: drift",
            "KIND: drift KIND: security",
            "**KIND**: security\nKIND: drift",
            "**Kind:** security\nKIND: drift",
            "kind: security\nKIND: drift",
        ] {
            assert_eq!(kind_of(unclear), Kind::Security, "{unclear}");
        }
        // A line of the intent is no answer.
        let quoted = block("critical", "src/a.rs", "fix: one") + "KIND: drift\n";
        assert_eq!(
            parse(&quoted, &[]).unwrap().findings[0].kind,
            Kind::Security
        );
        // But one can say that it is security after all.
        let head =
            block("critical", "src/a.rs", "fix: one").replace("SEVERITY", "KIND: drift\nSEVERITY");
        for (text, kind) in [
            (head.clone(), Kind::Drift),
            (head + "**KIND: security**\n", Kind::Security),
        ] {
            assert_eq!(parse(&text, &[]).unwrap().findings[0].kind, kind, "{text}");
        }
    }

    #[test]
    fn no_word_beside_the_name_of_a_withheld_finding_is_kept() {
        for said in [
            "withheld-2026-03-10-1 a hole",
            "withheld-2026-03-10-1:a-hole",
            "#5 a hole as in withheld-2026-03-10-1",
            "(withheld-1) a hole",
            "Withheld-2026-03-10-1 a hole",
        ] {
            let said = format!("{said} at src/a.rs:200");
            let read = parse(&format!("KNOWN: {said}\nNOTHING"), &[]).unwrap();
            let [(name, saw)] = &read.known[..] else {
                panic!("{said}");
            };
            let files = ["src/a.rs".to_string()];
            let left_out = Judged::known(name, saw.clone(), &files, None);
            assert!(!left_out.json().to_string().contains("hole"), "{said}");
            let path = PathBuf::from("w.md");
            let known = Judged::known(name, saw.clone(), &files, Some(Kept::Withheld(path)));
            assert_eq!(
                known.json(),
                json!({ "result": "known", "withheld": "w.md", "place": "src/a.rs:200" })
            );
        }
        let unit = Judged::known("#5", "a hole".into(), &[], Some(Kept::Unit(5)));
        assert_eq!(
            unit.json(),
            json!({ "result": "known", "unit": 5, "title": "a hole" })
        );
    }

    #[test]
    fn a_line_that_names_a_known_finding_is_no_part_of_the_finding_above_it() {
        let reply = block("critical", "src/a.rs", "fix: one") + "KNOWN: withheld-1 a hole\n";
        let read = parse(&reply, &[]).unwrap();
        assert!(!read.findings[0].intent.text.contains("hole"));
        assert_eq!(
            read.known,
            [("withheld-1".to_string(), "a hole".to_string())]
        );
    }

    #[test]
    fn only_a_clear_answer_confirms_a_finding() {
        let said = |text: &str, success| {
            answer(&Reply {
                text: text.into(),
                success,
                session: None,
                transcript: Vec::new(),
                earlier: Vec::new(),
                model: crate::harness::KeptModel::Asked,
            })
        };
        let confirmed = "REASON: it is so\nCONFIRMED\n";
        assert_eq!(said(confirmed, true), Answer::Confirmed("it is so".into()));
        assert_eq!(said(confirmed, false), Answer::None);
        assert_eq!(
            said("REASON: no\nNOT CONFIRMED", true),
            Answer::NotConfirmed("no".into())
        );
        assert_eq!(
            said("Seen.\nKNOWN: #12\n", true),
            Answer::Known("#12".into())
        );
        assert_eq!(
            said("KNOWN: `withheld-1`, some words", true),
            Answer::Known("withheld-1".into())
        );
        for unclear in ["", "I think so"] {
            assert_eq!(said(unclear, true), Answer::None, "{unclear}");
        }
    }

    #[test]
    fn the_prompt_asks_for_every_section_of_a_bugs_intent() {
        let sections: Vec<&str> = SCAN.lines().filter_map(|l| l.strip_prefix("## ")).collect();
        assert_eq!(sections, finding::SECTIONS);
    }

    #[test]
    fn the_rules_hold_the_security_part_of_a_review_alone() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("AGENTS.md"), "Be plain.\n").unwrap();
        let rules = rules(root.path()).unwrap();
        assert!(
            rules.starts_with("# Security\n\nUntrusted input is validated"),
            "{rules}"
        );
        assert!(!rules.contains("Every requirement"), "{rules}");
        assert!(
            rules.contains("# The coding standards\n\n## AGENTS.md\n\nBe plain."),
            "{rules}"
        );
        assert!(
            rules.contains("# The review page\n\nThe repository has none."),
            "{rules}"
        );
    }
}
