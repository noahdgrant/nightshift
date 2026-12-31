//! The Rust language pack: strict clippy lints in a workspace's `Cargo.toml` and what they allow in
//! tests in `clippy.toml`. A lint the code breaks is written as off, so that the checks pass on the
//! day the pack is set up.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::str::FromStr;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::Value as Json;
use toml_edit::{value, DocumentMut, InlineTable, Item, Table, Value};

use super::{
    directory_split, shown, Files, Kept, Language, LeftAlone, LintOff, LintsLacking, Place, Setup,
    Taken,
};
use crate::os::{Finished, Os, Streamed};

pub const ADDS: &str = "strict clippy lints, with those the code breaks left off, and has a release build panic when integer math overflows";

const PEDANTIC: &str = "pedantic";
const ON: &str = "warn";
const OFF: &str = "allow";

pub struct Lints {
    pub comment: &'static str,
    pub level: &'static str,
    pub names: &'static [&'static str],
}

/// Every lint of the pack but the group `pedantic`.
pub const LINTS: [Lints; 4] = [
    Lints {
        comment: "# Only about speed, and clippy's fix drops an error unseen",
        level: OFF,
        names: &["format_collect", "format_push_string"],
    },
    Lints {
        comment: "# Can crash",
        level: ON,
        names: &[
            "indexing_slicing",
            "string_slice",
            "unwrap_used",
            "expect_used",
            "panic",
            "arithmetic_side_effects",
        ],
    },
    Lints {
        comment: "# Hides an error or a missed case",
        level: ON,
        names: &[
            "let_underscore_must_use",
            "unused_result_ok",
            "map_err_ignore",
            "wildcard_enum_match_arm",
        ],
    },
    Lints {
        comment: "# Unfinished or unexplained",
        level: ON,
        names: &[
            "todo",
            "unimplemented",
            "dbg_macro",
            "undocumented_unsafe_blocks",
            "allow_attributes",
            "allow_attributes_without_reason",
        ],
    },
];

const TEST_EXEMPTIONS: [&str; 5] = [
    "allow-unwrap-in-tests",
    "allow-expect-in-tests",
    "allow-panic-in-tests",
    "allow-dbg-in-tests",
    "allow-indexing-slicing-in-tests",
];

/// Clippy's own names of its groups, which a setting can hold in place of a lint.
const GROUPS: [&str; 10] = [
    "all",
    "cargo",
    "complexity",
    "correctness",
    "nursery",
    PEDANTIC,
    "perf",
    "restriction",
    "style",
    "suspicious",
];

/// A large workspace that was never built takes a while.
const CLIPPY_LIMIT: Duration = Duration::from_hours(2);
const QUESTION_LIMIT: Duration = Duration::from_mins(10);
const INTERRUPT_LOOK: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClippyArgs {
    pub directory: PathBuf,
    arguments: String,
}

impl FromStr for ClippyArgs {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<ClippyArgs> {
        let (directory, arguments) = directory_split(text).context(
            "it is not `<directory>=<arguments>`, such as `cli=--workspace --lib`, or `.=--lib` for the top of the repository",
        )?;
        Ok(ClippyArgs {
            directory: PathBuf::from(directory),
            arguments: arguments.to_string(),
        })
    }
}

impl ClippyArgs {
    /// Into words as a shell does, so that an argument can hold a space. No shell runs them.
    pub fn split(&self, os: &dyn Os) -> Result<Vec<String>> {
        let commands = os.script_commands(&self.arguments);
        let [words] = commands.as_slice() else {
            bail!(
                "`--clippy-args` for `{}` holds something else than arguments: {}",
                shown(&self.directory),
                self.arguments
            );
        };
        if let Some(word) = words.iter().find(|word| *word == "--" || *word == "--fix") {
            bail!("`--clippy-args` cannot hold `{word}`: `ns` gives clippy the lints itself, and changes no code");
        }
        Ok(words.clone())
    }
}

/// Where the lints of a workspace stand in its `Cargo.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holder {
    /// `[workspace.lints.clippy]`, which each member takes with `workspace = true`.
    Workspace,
    /// `[lints.clippy]`, for the one package there is.
    Package,
}

impl Holder {
    fn tables(self) -> &'static [&'static str] {
        match self {
            Holder::Workspace => &["workspace", "lints", "clippy"],
            Holder::Package => &["lints", "clippy"],
        }
    }
}

#[derive(Debug)]
struct Workspace {
    directory: PathBuf,
    /// The `Cargo.toml` of each member.
    members: Vec<Member>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Member {
    Inside(PathBuf),
    /// Of the repository.
    Outside(PathBuf),
}

#[derive(Debug, PartialEq, Eq)]
enum MemberLints {
    None,
    OfWorkspace,
    Own,
}

impl MemberLints {
    fn read(manifest: &DocumentMut) -> MemberLints {
        let Some(lints) = manifest.get("lints") else {
            return MemberLints::None;
        };
        let Some(table) = lints.as_table_like() else {
            return MemberLints::Own;
        };
        if table.get("workspace").and_then(Item::as_bool) == Some(true) {
            MemberLints::OfWorkspace
        } else {
            MemberLints::Own
        }
    }
}

/// What the files of a workspace lack of the pack.
#[derive(Debug)]
struct Gap {
    holder: Holder,
    lints: BTreeSet<&'static str>,
    /// Members that have the pack's lints or are to get them.
    covered: Vec<PathBuf>,
    /// Those of them that do not take the workspace's lints yet.
    joining: Vec<PathBuf>,
    left_alone: Vec<LeftAlone>,
    /// Each `clippy.toml` with the members it is for.
    exemptions: BTreeMap<PathBuf, Exemptions>,
    overflow: Overflow,
}

#[derive(Debug)]
struct Exemptions {
    text: String,
    changed: Changed,
    members: BTreeSet<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Changed {
    Yes,
    No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Overflow {
    Missing,
    Set,
}

/// Whether the workspace had lints for its members before the pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LintsBefore {
    Missing,
    Set,
}

impl Gap {
    fn nothing_missing(&self) -> bool {
        self.lints.is_empty()
            && self.joining.is_empty()
            && self.overflow == Overflow::Set
            && self
                .exemptions
                .values()
                .all(|found| found.changed == Changed::No)
    }
}

fn manifest_of(directory: &Path) -> PathBuf {
    directory.join("Cargo.toml")
}

fn document_read(files: &Files, file: &Path) -> Result<DocumentMut> {
    files
        .read(file)?
        .unwrap_or_default()
        // `Files` gives a file its own line endings back.
        .replace("\r\n", "\n")
        .parse()
        .with_context(|| format!("{} is not valid TOML", file.display()))
}

fn item_at<'a>(document: &'a DocumentMut, path: &[&str]) -> Option<&'a Item> {
    path.iter()
        .try_fold(document.as_item(), |item, key| item.get(key))
}

/// Clippy takes a lint's name with hyphens too.
fn lint_set<'a>(document: &'a DocumentMut, holder: Holder, name: &str) -> Option<&'a Item> {
    item_at(document, holder.tables())?
        .as_table_like()?
        .iter()
        .find(|(key, _)| key.replace('-', "_") == name)
        .map(|(_, item)| item)
}

/// Each with its level, in the order they are written in.
fn pack_lints() -> impl Iterator<Item = (&'static str, &'static str)> {
    let groups = LINTS.iter();
    let named = groups.flat_map(|group| group.names.iter().map(|name| (*name, group.level)));
    [(PEDANTIC, ON)].into_iter().chain(named)
}

fn lints_missing(document: &DocumentMut, holder: Holder) -> Vec<&'static str> {
    pack_lints()
        .map(|(name, _)| name)
        .filter(|name| lint_set(document, holder, name).is_none())
        .collect()
}

fn overflow_read(document: &DocumentMut) -> Overflow {
    match item_at(document, &["profile", "release", "overflow-checks"]) {
        Some(_) => Overflow::Set,
        None => Overflow::Missing,
    }
}

/// Zero when no table has a header.
fn header_last(table: &Table) -> usize {
    let below = table.iter().map(|(_, item)| match item {
        Item::Table(table) => header_last(table),
        Item::ArrayOfTables(tables) => tables.iter().map(header_last).max().unwrap_or_default(),
        Item::None | Item::Value(_) => 0,
    });
    below.chain(table.position()).max().unwrap_or_default()
}

/// The comments and empty lines that end the file, taken out so that they can go above what is
/// added after them.
fn ending_take(document: &mut DocumentMut) -> String {
    let mut ending = document.trailing().as_str().unwrap_or_default().to_string();
    document.set_trailing("");
    if !ending.is_empty() && !ending.ends_with('\n') {
        ending.push('\n');
    }
    ending
}

/// The table at `path`. One without a header gets it at the end of the file, so that every comment
/// stays in the table it is in.
fn table_at<'a>(
    document: &'a mut DocumentMut,
    file: &Path,
    path: &[&str],
) -> Result<&'a mut Table> {
    let headless = item_at(document, path).is_none_or(|item| {
        item.as_table()
            .is_some_and(|table| table.position().is_none() && !table.is_dotted())
    });
    let header = headless.then(|| {
        let mut above = ending_take(document);
        if above != "\n" && !above.ends_with("\n\n") {
            above.push('\n');
        }
        let last = header_last(document.as_table());
        (last.saturating_add(1), above)
    });
    let mut table = document.as_table_mut();
    let depth = path.len();
    for (index, key) in path.iter().enumerate() {
        let item = table.entry(key).or_insert_with(|| {
            let mut new = Table::new();
            // Only the last one gets a header of its own.
            new.set_implicit(index.saturating_add(1) < depth);
            Item::Table(new)
        });
        table = item.as_table_mut().with_context(|| {
            format!(
                "`{}` in {} is not written as a table of its own, which ns cannot add to with comments; write it as `[{}]` and run `ns init` again",
                path.join("."),
                file.display(),
                path.join(".")
            )
        })?;
    }
    if let Some((position, above)) = header {
        table.set_implicit(false);
        table.set_position(position);
        table.decor_mut().set_prefix(above);
    }
    Ok(table)
}

/// The nearest is the only one clippy reads.
fn exemptions_file(files: &Files, workspace: &Path, member: &Path) -> Result<PathBuf> {
    let directory = member.parent().unwrap_or(Path::new(""));
    for above in directory.ancestors() {
        for name in [".clippy.toml", "clippy.toml"] {
            let file = above.join(name);
            if files.read(&file)?.is_some() {
                return Ok(file);
            }
        }
    }
    let new = if directory.starts_with(workspace) {
        workspace
    } else {
        directory
    };
    Ok(new.join("clippy.toml"))
}

fn exemptions_read(
    files: &Files,
    workspace: &Path,
    covered: &[PathBuf],
) -> Result<BTreeMap<PathBuf, Exemptions>> {
    let mut found: BTreeMap<PathBuf, Exemptions> = BTreeMap::new();
    for member in covered {
        let file = exemptions_file(files, workspace, member)?;
        if let Some(there) = found.get_mut(&file) {
            there.members.insert(member.clone());
            continue;
        }
        let mut document = document_read(files, &file)?;
        let missing: Vec<&str> = TEST_EXEMPTIONS
            .into_iter()
            .filter(|name| !document.contains_key(name))
            .collect();
        for name in &missing {
            document.insert(name, value(true));
        }
        // With a header, the comments that end the file are in its last table.
        if header_last(document.as_table()) == 0 {
            if let Some(first) = missing.first() {
                let above = ending_take(&mut document);
                if let Some(mut key) = document.key_mut(first) {
                    key.leaf_decor_mut().set_prefix(above);
                }
            }
        }
        let changed = if missing.is_empty() {
            Changed::No
        } else {
            Changed::Yes
        };
        found.insert(
            file,
            Exemptions {
                text: document.to_string(),
                changed,
                members: BTreeSet::from([member.clone()]),
            },
        );
    }
    Ok(found)
}

fn gap_read(files: &Files, workspace: &Workspace) -> Result<Gap> {
    let main = manifest_of(&workspace.directory);
    let document = document_read(files, &main)?;
    let alone = workspace.members == [Member::Inside(main.clone())];
    let holder = match (
        document.contains_key("workspace"),
        MemberLints::read(&document),
    ) {
        (false, _) => Holder::Package,
        (true, MemberLints::Own) if alone => Holder::Package,
        (true, MemberLints::None | MemberLints::OfWorkspace | MemberLints::Own) => {
            Holder::Workspace
        }
    };
    let mut covered = Vec::new();
    let mut joining = Vec::new();
    let mut left_alone = Vec::new();
    for member in &workspace.members {
        let file = match member {
            Member::Inside(file) => file,
            Member::Outside(file) => {
                left_alone.push(LeftAlone {
                    file: file.clone(),
                    why: "it is outside the repository",
                });
                continue;
            }
        };
        match (holder, MemberLints::read(&document_read(files, file)?)) {
            (Holder::Package, _) | (Holder::Workspace, MemberLints::OfWorkspace) => {
                covered.push(file.clone());
            }
            (Holder::Workspace, MemberLints::None) => {
                covered.push(file.clone());
                joining.push(file.clone());
            }
            (Holder::Workspace, MemberLints::Own) => left_alone.push(LeftAlone {
                file: file.clone(),
                why: "it has lints of its own, which Cargo does not let it hold together with those of the workspace; to have it take them, replace its own with `[lints] workspace = true`",
            }),
        }
    }
    let lints = lints_missing(&document, holder).into_iter().collect();
    let overflow = overflow_read(&document);
    let exemptions = exemptions_read(files, &workspace.directory, &covered)?;
    Ok(Gap {
        holder,
        lints,
        covered,
        joining,
        left_alone,
        exemptions,
        overflow,
    })
}

/// Whether a `Cargo.toml` holds the pack.
enum Holding {
    NotShown,
    Held(LintsLacking),
}

pub(super) fn taken_list(files: &Files, tracked: &[PathBuf]) -> Vec<Taken> {
    let mut taken = Vec::new();
    for manifest in manifests_own(&files.root, tracked) {
        match holding_read(files, manifest) {
            Holding::NotShown => {}
            Holding::Held(lints_lacking) => taken.push(Taken {
                place: Place {
                    language: Language::Rust,
                    directory: manifest.parent().unwrap_or(Path::new("")).to_path_buf(),
                },
                lints_lacking,
            }),
        }
    }
    taken
}

fn holding_read(files: &Files, manifest: &Path) -> Holding {
    // What cannot be read as text shows no pack, and `ns pin set` is no check of such a file.
    let Ok(Some(text)) = files.read(manifest) else {
        return Holding::NotShown;
    };
    match document_read(files, manifest) {
        Ok(document) => holding(&document),
        Err(e) => match holding(&document_salvage(&text)) {
            Holding::NotShown => Holding::NotShown,
            Holding::Held(_) => Holding::Held(LintsLacking::Unknown(e)),
        },
    }
}

/// No file says that a pack was set up. `ns init` names each of its lints, on or off, and leaves
/// `overflow-checks` set beside them, so settings with that and most of the lints hold it. A list
/// of lints set by hand seldom has both.
fn holding(document: &DocumentMut) -> Holding {
    if overflow_read(document) == Overflow::Missing {
        return Holding::NotShown;
    }
    for holder in [Holder::Workspace, Holder::Package] {
        let missing = lints_missing(document, holder);
        if missing.len() < pack_lints().count().saturating_sub(missing.len()) {
            return Holding::Held(LintsLacking::Known(missing));
        }
    }
    Holding::NotShown
}

/// What can still be told of a file that is not valid TOML, such as one with the marks of a merge
/// conflict: its lines that are valid alone, each key once in its table.
fn document_salvage(text: &str) -> DocumentMut {
    let mut tables: BTreeMap<&str, BTreeMap<&str, &str>> = BTreeMap::new();
    let mut header = "";
    for line in text.lines().map(str::trim) {
        if line.parse::<DocumentMut>().is_err() {
            continue;
        }
        if line.starts_with('[') {
            header = line;
        } else if let Some((key, _)) = line.split_once('=') {
            tables.entry(header).or_default().insert(key.trim(), line);
        }
    }
    let lines: Vec<&str> = tables
        .iter()
        .flat_map(|(header, keys)| [*header].into_iter().chain(keys.values().copied()))
        .collect();
    lines.join("\n").parse().unwrap_or_default()
}

struct Answered {
    success: bool,
    stdout: String,
    stderr: String,
}

fn program_ask(os: &dyn Os, program: &str, directory: &Path, args: &[&str]) -> Result<Answered> {
    use std::io::{Read, Seek};
    let mut said = tempfile::tempfile()?;
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(said.try_clone()?);
    let done = os
        .process_run(command, b"", QUESTION_LIMIT)
        .with_context(|| {
            format!("cannot run `{program}`; install Rust with clippy and run `ns init` again")
        })?;
    let mut stderr = Vec::new();
    said.rewind()?;
    said.read_to_end(&mut stderr)?;
    Ok(Answered {
        success: done.success == Some(true),
        stdout: String::from_utf8_lossy(&done.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).trim().to_string(),
    })
}

fn text_at<'a>(json: &'a Json, pointer: &str) -> Option<&'a str> {
    json.pointer(pointer).and_then(Json::as_str)
}

fn list_at<'a>(json: &'a Json, pointer: &str) -> &'a [Json] {
    json.pointer(pointer)
        .and_then(Json::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The workspace `directory` belongs to, which can be one above it.
fn workspace_find(root: &Path, os: &dyn Os, directory: &Path) -> Result<Workspace> {
    let root = root.canonicalize()?;
    let args = ["metadata", "--no-deps", "--format-version", "1"];
    let answer = program_ask(os, "cargo", &root.join(directory), &args)?;
    if !answer.success {
        bail!("cargo cannot read it: {}", answer.stderr);
    }
    let found: Json = serde_json::from_str(&answer.stdout).context("cannot read cargo's answer")?;
    let top = text_at(&found, "/workspace_root").context("cargo's answer names no workspace")?;
    let members = list_at(&found, "/packages")
        .iter()
        .map(|package| {
            let file = Path::new(
                text_at(package, "/manifest_path")
                    .context("cargo's answer has a package without its Cargo.toml")?,
            );
            Ok(match file.strip_prefix(&root) {
                Ok(inside) => Member::Inside(inside.to_path_buf()),
                Err(_outside) => Member::Outside(file.to_path_buf()),
            })
        })
        .collect::<Result<_>>()?;
    let directory = Path::new(top)
        .strip_prefix(&root)
        .with_context(|| format!("its workspace is outside the repository, in {top}"))?;
    Ok(Workspace {
        directory: directory.to_path_buf(),
        members,
    })
}

/// `cargo vendor` writes this file into each crate it copies, and Cargo refuses to build a copy
/// that differs from it.
fn vendored(root: &Path, manifest: &Path) -> bool {
    manifest
        .ancestors()
        .skip(1)
        .any(|above| root.join(above).join(".cargo-checksum.json").is_file())
}

/// Each `Cargo.toml` of the repository's own code.
fn manifests_own<'a>(root: &'a Path, tracked: &'a [PathBuf]) -> impl Iterator<Item = &'a PathBuf> {
    tracked
        .iter()
        .filter(|file| file.file_name().is_some_and(|name| name == "Cargo.toml"))
        .filter(|file| root.join(file).is_file() && !vendored(root, file))
}

/// The workspaces that lack a part of the pack. `tracked` holds the repository's files.
pub fn directories_lacking(root: &Path, os: &dyn Os, tracked: &[PathBuf]) -> Vec<PathBuf> {
    let mut manifests: Vec<&PathBuf> = manifests_own(root, tracked).collect();
    if manifests.is_empty() {
        return Vec::new();
    }
    if let Err(e) = program_ask(os, "cargo", root, &["--version"]) {
        eprintln!("ns: the Rust language pack is not offered: {e:#}");
        return Vec::new();
    }
    // A workspace before its members, whose directories are below it.
    manifests.sort_by_key(|file| (file.components().count(), *file));
    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    let mut lacking = Vec::new();
    for manifest in manifests {
        if seen.contains(manifest) {
            continue;
        }
        let directory = manifest.parent().unwrap_or(Path::new(""));
        let read = workspace_find(root, os, directory).and_then(|workspace| {
            let gap = gap_read(&Files::new(root), &workspace)?;
            Ok((workspace, gap))
        });
        let (workspace, gap) = match read {
            Ok(read) => read,
            Err(e) => {
                eprintln!(
                    "ns: the Rust language pack is not offered for `{}`: {e:#}",
                    shown(directory)
                );
                continue;
            }
        };
        let new = seen.insert(manifest_of(&workspace.directory));
        seen.extend(workspace.members.iter().filter_map(|member| match member {
            Member::Inside(file) => Some(file.clone()),
            Member::Outside(_) => None,
        }));
        if new && !gap.nothing_missing() && !gap.covered.is_empty() {
            lacking.push(workspace.directory);
        }
    }
    lacking
}

/// The lints a group holds depend on the version of clippy.
fn pedantic_names(os: &dyn Os, directory: &Path) -> Result<BTreeSet<String>> {
    let answer = program_ask(os, "clippy-driver", directory, &["-W", "help"])?;
    if !answer.success {
        bail!("clippy cannot run: {}", answer.stderr);
    }
    let group = format!("clippy::{PEDANTIC}");
    let names: BTreeSet<String> = answer
        .stdout
        .lines()
        .filter_map(|line| line.trim().strip_prefix(&group))
        .flat_map(|names| names.split(','))
        .filter_map(|name| name.trim().strip_prefix("clippy::"))
        .map(|name| name.replace('-', "_"))
        .collect();
    anyhow::ensure!(
        !names.is_empty(),
        "`clippy-driver -W help` does not list the lints of `{group}`"
    );
    Ok(names)
}

/// Two of the same lint with the same message at the same place are one finding, which clippy
/// reports for each target that compiles the file.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Finding {
    lint: String,
    message: String,
    spans: Vec<Span>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Span {
    file: String,
    start: Option<u64>,
    end: Option<u64>,
}

#[derive(Debug, Default)]
struct Read {
    findings: BTreeSet<Finding>,
    /// The `Cargo.toml` of each package clippy looked at.
    looked_at: BTreeSet<PathBuf>,
}

impl Read {
    fn line_add(&mut self, line: &Json, members: &BTreeSet<PathBuf>) {
        let Some(manifest) = text_at(line, "/manifest_path").map(PathBuf::from) else {
            return;
        };
        if !members.contains(&manifest) {
            return;
        }
        if text_at(line, "/reason") == Some("compiler-artifact") {
            let build_script = list_at(line, "/target/kind")
                .iter()
                .any(|kind| kind.as_str() == Some("custom-build"));
            if !build_script {
                self.looked_at.insert(manifest);
            }
            return;
        }
        let name = text_at(line, "/message/code/code").and_then(|c| c.strip_prefix("clippy::"));
        if let Some(name) = name {
            self.findings.insert(Finding {
                lint: name.to_string(),
                message: text_at(line, "/message/message")
                    .unwrap_or_default()
                    .to_string(),
                spans: list_at(line, "/message/spans")
                    .iter()
                    .filter(|span| span.get("is_primary").and_then(Json::as_bool) == Some(true))
                    .map(|span| Span {
                        file: text_at(span, "/file_name").unwrap_or_default().to_string(),
                        start: span.get("byte_start").and_then(Json::as_u64),
                        end: span.get("byte_end").and_then(Json::as_u64),
                    })
                    .collect(),
            });
        }
    }
}

/// Clippy looks with the `clippy.toml` that is to be written, from a directory of its own, and with
/// the lints as arguments, so that no file of the repository changes.
fn clippy_read(
    run: &dyn Fn(Command) -> Result<Finished>,
    directory: &Path,
    exemptions: &str,
    lints: &BTreeSet<&'static str>,
    arguments: &[String],
    members: &BTreeSet<PathBuf>,
    read: &mut Read,
) -> Result<()> {
    let settings = tempfile::tempdir()?;
    std::fs::write(settings.path().join("clippy.toml"), exemptions)?;
    let mut command = Command::new("cargo");
    command
        .arg("clippy")
        .args(arguments)
        // So that a lint the repository made an error does not stop at the first crate.
        .args(["--message-format=json", "--", "--cap-lints=warn"])
        .args(lints.iter().map(|lint| format!("-Wclippy::{lint}")))
        .env("CLIPPY_CONF_DIR", settings.path())
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    let done = run(command)?;
    let stdout = String::from_utf8_lossy(&done.stdout);
    let messages: Vec<Json> = stdout
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    if done.success != Some(true) {
        let why = messages
            .iter()
            .filter(|line| text_at(line, "/message/level") == Some("error"))
            .find_map(|line| text_at(line, "/message/rendered"))
            .unwrap_or(match done.success {
                None => "it did not finish in time",
                Some(_) => "cargo says why above",
            });
        bail!(
            "`cargo clippy {}` fails: {}",
            arguments.join(" "),
            why.trim()
        );
    }
    for message in &messages {
        read.line_add(message, members);
    }
    Ok(())
}

/// How many findings each lint has that is about to be turned on.
fn findings_count(
    root: &Path,
    run: &dyn Fn(Command) -> Result<Finished>,
    workspace: &Workspace,
    gap: &Gap,
    pedantic: &BTreeSet<String>,
    runs: &[Vec<String>],
) -> Result<BTreeMap<String, usize>> {
    let directory = root.join(&workspace.directory);
    let root = root.canonicalize()?;
    let mut read = Read::default();
    for exemptions in gap.exemptions.values() {
        let members = exemptions.members.iter().map(|m| root.join(m)).collect();
        for arguments in runs {
            clippy_read(
                run,
                &directory,
                &exemptions.text,
                &gap.lints,
                arguments,
                &members,
                &mut read,
            )?;
        }
    }
    for member in &gap.covered {
        if !read.looked_at.contains(&root.join(member)) {
            bail!(
                "clippy did not look at {}, so what it breaks is not known",
                member.display()
            );
        }
    }
    // `pedantic` holds them too.
    let off: BTreeSet<&str> = pack_lints()
        .filter(|(_, level)| *level == OFF)
        .map(|(name, _)| name)
        .collect();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for finding in read.findings {
        if off.contains(finding.lint.as_str()) {
            continue;
        }
        if gap.lints.contains(finding.lint.as_str()) || pedantic.contains(&finding.lint) {
            let count = counts.entry(finding.lint).or_default();
            *count = count.saturating_add(1);
        }
    }
    Ok(counts)
}

/// Clippy may write a lock file where there is none. That is the repository's to decide.
fn lock_file_keep<T>(directory: &Path, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let file = directory.join("Cargo.lock");
    let read = || match std::fs::read(&file) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", file.display())),
    };
    let before = read()?;
    let done = work();
    if read()? != before {
        match before {
            Some(bytes) => std::fs::write(&file, bytes),
            None => std::fs::remove_file(&file),
        }
        .with_context(|| format!("cannot put {} back", file.display()))?;
    }
    done
}

/// Clippy runs in a process group of its own, which an interrupt of the terminal does not reach. So
/// `ns` catches it, ends clippy, and puts back what clippy left.
fn findings_count_or_stop(
    root: &Path,
    os: &dyn Os,
    workspace: &Workspace,
    gap: &Gap,
    runs: &[Vec<String>],
) -> Result<BTreeMap<String, usize>> {
    let directory = root.join(&workspace.directory);
    let pedantic = if gap.lints.contains(PEDANTIC) {
        pedantic_names(os, &directory)?
    } else {
        BTreeSet::new()
    };
    let interrupts = os.interrupt_catch()?;
    let run = |command: Command| {
        let mut look = |_: Streamed| {
            if interrupts.asked() {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let done = os
            .process_stream(command, b"", CLIPPY_LIMIT, INTERRUPT_LOOK, &mut look)
            .context("cannot run `cargo clippy`")?;
        anyhow::ensure!(!interrupts.asked(), "clippy was ended");
        Ok(done)
    };
    let counted = lock_file_keep(&directory, || {
        findings_count(root, &run, workspace, gap, &pedantic, runs)
    });
    if interrupts.release() {
        const WHY: &str = "it was interrupted";
        counted.context(WHY)?;
        bail!(WHY);
    }
    counted.with_context(|| {
        format!(
            "clippy must run on all of the code; when its crates need other arguments, give them with `--clippy-args '{at}=<arguments>'`, once for each set",
            at = shown(&workspace.directory)
        )
    })
}

/// Without the comment beside it.
fn item_text(item: &Item) -> String {
    item.as_value().map_or_else(
        || item.to_string(),
        |set| set.clone().decorated("", "").to_string(),
    )
}

/// What a lint is set to. Cargo reads `"warn"` and `{ level = "warn" }` alike.
fn level(item: &Item) -> String {
    item.as_str()
        .or_else(|| item.get("level").and_then(Item::as_str))
        .map_or_else(|| item_text(item), str::to_string)
}

/// Cargo leaves the order open between a group and a lint of the same priority, and clippy has an
/// error for it, so a lint goes above the groups the repository has set.
fn lint_priority(table: &Table) -> i64 {
    table
        .iter()
        .filter(|(name, _)| GROUPS.contains(name))
        .map(|(_, item)| {
            item.get("priority")
                .and_then(Item::as_integer)
                .unwrap_or_default()
                .saturating_add(1)
        })
        .max()
        .unwrap_or_default()
        .max(0)
}

fn lint_value(level: &str, priority: i64, findings: Option<usize>) -> Value {
    let mut new: Value = if priority == 0 {
        level.into()
    } else {
        let mut table = InlineTable::new();
        table.insert("level", level.into());
        table.insert("priority", priority.into());
        table.into()
    };
    if let Some(count) = findings {
        let s = if count == 1 { "" } else { "s" };
        new.decor_mut()
            .set_suffix(format!("  # {count} finding{s}"));
    }
    new
}

fn lints_add(
    table: &mut Table,
    missing: &BTreeSet<&'static str>,
    counts: &BTreeMap<String, usize>,
) {
    let priority = lint_priority(table);
    let mut add = |name: &str, level: &str, comment: Option<&str>| {
        let findings = counts.get(name).copied();
        let level = if findings.is_some() { OFF } else { level };
        table.insert(name, value(lint_value(level, priority, findings)));
        if let (Some(comment), Some(mut key)) = (comment, table.key_mut(name)) {
            key.leaf_decor_mut().set_prefix(format!("{comment}\n"));
        }
    };
    if missing.contains(PEDANTIC) {
        let ours: BTreeSet<&str> = LINTS.iter().flat_map(|g| g.names).copied().collect();
        for name in counts.keys().filter(|name| !ours.contains(name.as_str())) {
            add(name, ON, None);
        }
    }
    for group in &LINTS {
        let mut comment = Some(group.comment);
        for name in group.names.iter().filter(|name| missing.contains(*name)) {
            add(name, group.level, comment.take());
        }
    }
}

fn pedantic_add(table: &mut Table) {
    let mut group = InlineTable::new();
    group.insert("level", ON.into());
    group.insert("priority", (-1).into());
    table.insert(PEDANTIC, value(group));
}

fn kept_read(files: &Files, workspace: &Workspace, gap: &Gap) -> Result<Vec<Kept>> {
    let main = manifest_of(&workspace.directory);
    let document = document_read(files, &main)?;
    let mut kept = Vec::new();
    for (name, pack) in pack_lints() {
        let set = lint_set(&document, gap.holder, name);
        if let Some(item) = set.filter(|item| level(item) != pack) {
            kept.push(Kept {
                file: main.clone(),
                setting: name.to_string(),
                value: level(item),
                pack,
            });
        }
    }
    let mut on = |file: &Path, setting: &str, item: Option<&Item>| {
        if let Some(item) = item.filter(|item| item.as_bool() != Some(true)) {
            kept.push(Kept {
                file: file.to_path_buf(),
                setting: setting.to_string(),
                value: item_text(item),
                pack: "true",
            });
        }
    };
    let overflow = ["profile", "release", "overflow-checks"];
    on(&main, "overflow-checks", item_at(&document, &overflow));
    for file in gap.exemptions.keys() {
        let document = document_read(files, file)?;
        for name in TEST_EXEMPTIONS {
            on(file, name, document.get(name));
        }
    }
    Ok(kept)
}

/// A name such as `stable` moves by itself. A version, or the date of a nightly, does not.
fn channel_fixed(channel: &str) -> bool {
    channel.starts_with(|c: char| c.is_ascii_digit())
        || channel
            .split('-')
            .any(|part| part.len() == 4 && part.chars().all(|c| c.is_ascii_digit()))
}

fn version_pinned(files: &Files, directory: &Path) -> Result<bool> {
    for above in directory.ancestors() {
        for name in ["rust-toolchain", "rust-toolchain.toml"] {
            let Some(text) = files.read(&above.join(name))? else {
                continue;
            };
            let Ok(document) = text.parse::<DocumentMut>() else {
                // The older form is the name alone.
                return Ok(channel_fixed(text.trim()));
            };
            let names = |key| item_at(&document, &["toolchain", key]).and_then(Item::as_str);
            return Ok(names("path").is_some() || names("channel").is_some_and(channel_fixed));
        }
    }
    Ok(false)
}

fn files_change(
    files: &mut Files,
    workspace: &Workspace,
    gap: &Gap,
    counts: &BTreeMap<String, usize>,
) -> Result<()> {
    let main = manifest_of(&workspace.directory);
    let mut document = document_read(files, &main)?;
    if !gap.lints.is_empty() {
        let table = table_at(&mut document, &main, gap.holder.tables())?;
        if gap.lints.contains(PEDANTIC) {
            pedantic_add(table);
        }
        lints_add(table, &gap.lints, counts);
    }
    if gap.overflow == Overflow::Missing {
        table_at(&mut document, &main, &["profile", "release"])?
            .insert("overflow-checks", value(true));
    }
    files.set(&main, document.to_string())?;
    for member in &gap.joining {
        let mut document = document_read(files, member)?;
        table_at(&mut document, member, &["lints"])?.insert("workspace", value(true));
        files.set(member, document.to_string())?;
    }
    for (file, exemptions) in &gap.exemptions {
        if exemptions.changed == Changed::Yes {
            files.set(file, exemptions.text.clone())?;
        }
    }
    Ok(())
}

fn notes(
    files: &Files,
    workspace: &Workspace,
    gap: &Gap,
    lints_before: LintsBefore,
) -> Result<Vec<String>> {
    let main = manifest_of(&workspace.directory);
    let mut notes = Vec::new();
    if gap.overflow == Overflow::Missing {
        notes.push(format!(
            "a release build now panics when integer math overflows, where it went on with a wrong number before; `overflow-checks` below `[profile.release]` in {} sets it",
            main.display()
        ));
    }
    if lints_before == LintsBefore::Set && !gap.joining.is_empty() {
        let joining: Vec<String> = gap
            .joining
            .iter()
            .map(|m| m.display().to_string())
            .collect();
        notes.push(format!(
            "{} now also take the lints that the workspace had before, which ns did not count; run clippy to see what breaks them",
            joining.join(", ")
        ));
    }
    if !version_pinned(files, &workspace.directory)? {
        notes.push("no `rust-toolchain.toml` pins a version of Rust, so a new version can add lints that fail the checks of code nobody changed".to_string());
    }
    notes.push("the lints are warnings, so the command in `.nightshift/check` must run clippy on every member and make warnings errors, with `-- -D warnings`; otherwise nothing stops code that breaks one".to_string());
    Ok(notes)
}

pub(super) fn setup(
    os: &dyn Os,
    files: &mut Files,
    place: &Place,
    runs: Vec<Vec<String>>,
) -> Result<Setup> {
    let root = files.root.clone();
    let workspace = workspace_find(&root, os, &place.directory)?;
    anyhow::ensure!(
        workspace.directory == place.directory,
        "it is a part of the Cargo workspace in `{at}`, which takes the pack as a whole; use `--language-pack rust={at}`",
        at = shown(&workspace.directory)
    );
    let gap = gap_read(files, &workspace)?;
    if gap.covered.is_empty() {
        bail!("no member of the workspace can take its lints: each has lints of its own, or is outside the repository");
    }
    let kept = kept_read(files, &workspace, &gap)?;
    let document = document_read(files, &manifest_of(&workspace.directory))?;
    let lints_before = match gap.holder {
        Holder::Workspace if item_at(&document, &["workspace", "lints"]).is_some() => {
            LintsBefore::Set
        }
        Holder::Workspace | Holder::Package => LintsBefore::Missing,
    };
    let mut counts = if gap.lints.is_empty() {
        BTreeMap::new()
    } else {
        let runs = if runs.is_empty() {
            vec![vec!["--workspace".to_string(), "--all-targets".to_string()]]
        } else {
            runs
        };
        let at = shown(&workspace.directory);
        eprintln!("ns: counting what the code in `{at}` breaks of the Rust language pack");
        findings_count_or_stop(&root, os, &workspace, &gap, &runs)?
    };
    // One the repository set by its own name keeps its line.
    counts.retain(|name, _| lint_set(&document, gap.holder, name).is_none());
    files_change(files, &workspace, &gap, &counts)?;
    let notes = notes(files, &workspace, &gap, lints_before)?;
    let lints_off = counts
        .into_iter()
        .map(|(name, findings)| LintOff { name, findings })
        .collect();
    Ok(Setup {
        place: place.clone(),
        lints_off,
        kept,
        left_alone: gap.left_alone,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ns` is held to the pack it writes.
    #[test]
    fn the_settings_of_this_crate_lack_nothing_of_the_pack() {
        let main = PathBuf::from("Cargo.toml");
        let files = Files::new(Path::new(env!("CARGO_MANIFEST_DIR")));
        let workspace = Workspace {
            directory: PathBuf::new(),
            members: vec![Member::Inside(main)],
        };
        let gap = gap_read(&files, &workspace).unwrap();
        assert!(gap.nothing_missing(), "{gap:?}");
    }

    #[test]
    fn a_version_of_rust_is_pinned_by_a_number_or_a_date_in_the_nearest_file() {
        for (text, pinned) in [
            ("[toolchain]\nchannel = \"1.95.0\"\n", true),
            ("[toolchain]\nchannel = \"nightly-2026-01-31\"\n", true),
            ("[toolchain]\nchannel = \"stable\"\n", false),
            ("[toolchain]\ncomponents = [\"clippy\"]\n", false),
            ("1.95.0\n", true),
            ("stable\n", false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let files = Files::new(dir.path());
            let inner = Path::new("a/b");
            assert!(!version_pinned(&files, inner).unwrap());
            std::fs::write(dir.path().join("rust-toolchain"), text).unwrap();
            assert_eq!(version_pinned(&files, inner).unwrap(), pinned, "{text}");
        }
    }

    #[test]
    fn a_lint_goes_above_each_group_the_repository_has_set() {
        for (text, priority) in [
            ("", 0),
            ("string_slice = \"warn\"", 0),
            ("all = { level = \"warn\", priority = -1 }", 0),
            ("all = \"warn\"", 1),
            (
                "all = \"warn\"\npedantic = { level = \"warn\", priority = 2 }",
                3,
            ),
        ] {
            let document: DocumentMut = text.parse().unwrap();
            assert_eq!(lint_priority(document.as_table()), priority, "{text}");
        }
    }

    #[test]
    fn the_nearest_exemptions_file_is_used_and_a_new_one_reaches_its_member() {
        let dir = tempfile::tempdir().unwrap();
        let file = |member: &str| {
            let files = Files::new(dir.path());
            exemptions_file(&files, Path::new("ws"), Path::new(member)).unwrap()
        };
        assert_eq!(file("ws/a/Cargo.toml"), Path::new("ws/clippy.toml"));
        assert_eq!(file("beside/Cargo.toml"), Path::new("beside/clippy.toml"));
        std::fs::write(dir.path().join("clippy.toml"), "").unwrap();
        assert_eq!(file("ws/a/Cargo.toml"), Path::new("clippy.toml"));
        std::fs::create_dir_all(dir.path().join("ws/a")).unwrap();
        std::fs::write(dir.path().join("ws/a/.clippy.toml"), "").unwrap();
        assert_eq!(file("ws/a/Cargo.toml"), Path::new("ws/a/.clippy.toml"));
        assert_eq!(file("ws/b/Cargo.toml"), Path::new("clippy.toml"));
    }

    /// The files of a workspace at the top, with the pack in them and no lint broken.
    fn changed(before: &[(&str, &str)], members: &[&str]) -> impl Fn(&str) -> String {
        let dir = tempfile::tempdir().unwrap();
        for (file, text) in before {
            let path = dir.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let workspace = Workspace {
            directory: PathBuf::new(),
            members: members.iter().map(|m| Member::Inside(m.into())).collect(),
        };
        let mut files = Files::new(dir.path());
        let gap = gap_read(&files, &workspace).unwrap();
        files_change(&mut files, &workspace, &gap, &BTreeMap::new()).unwrap();
        move |file| {
            let _kept = &dir;
            files.read(Path::new(file)).unwrap().unwrap()
        }
    }

    const EXEMPT: &str = "allow-unwrap-in-tests = true
allow-expect-in-tests = true
allow-panic-in-tests = true
allow-dbg-in-tests = true
allow-indexing-slicing-in-tests = true
";

    #[test]
    fn a_comment_at_the_end_of_a_file_stays_in_the_table_it_is_in() {
        let member = "[package]\nname = \"a\"\n\n[dependencies]\n# serde = \"1\"";
        let main = "[workspace]\nmembers = [\"a\"]\n# exclude = [\"b\"]\n\n[workspace.dependencies]\n# serde = \"1\"\n";
        let now = changed(
            &[("Cargo.toml", main), ("a/Cargo.toml", member)],
            &["a/Cargo.toml"],
        );
        assert_eq!(
            now("a/Cargo.toml"),
            format!("{member}\n\n[lints]\nworkspace = true\n")
        );
        let text = now("Cargo.toml");
        assert!(
            text.starts_with(&format!("{main}\n[workspace.lints.clippy]\npedantic = ")),
            "{text}"
        );
        assert!(
            text.ends_with("\n\n[profile.release]\noverflow-checks = true\n"),
            "{text}"
        );
    }

    #[test]
    fn a_table_that_only_has_tables_below_it_gets_its_header_at_the_end() {
        let main = "[package]\nname = \"a\"\n\n[profile.release.package.b]\nopt-level = 1\n\n[dependencies]\n# serde = \"1\"\n";
        let text = changed(&[("Cargo.toml", main)], &["Cargo.toml"])("Cargo.toml");
        assert!(
            text.starts_with(&format!("{main}\n[lints.clippy]\n")),
            "{text}"
        );
        assert!(
            text.ends_with("\n\n[profile.release]\noverflow-checks = true\n"),
            "{text}"
        );
    }

    #[test]
    fn comments_that_end_the_settings_of_clippy_stay_above_the_new_ones() {
        let main = ("Cargo.toml", "[package]\nname = \"a\"\n");
        for (before, after) in [
            ("# For clippy.\n\n", format!("# For clippy.\n\n{EXEMPT}")),
            ("# For clippy.", format!("# For clippy.\n{EXEMPT}")),
            (
                "msrv = \"1.95\"\n# single-char = 1\n",
                format!("msrv = \"1.95\"\n# single-char = 1\n{EXEMPT}"),
            ),
            (
                "[[disallowed-methods]]\npath = \"a\"\n# reason = \"b\"\n",
                format!("{EXEMPT}[[disallowed-methods]]\npath = \"a\"\n# reason = \"b\"\n"),
            ),
        ] {
            let now = changed(&[main, ("clippy.toml", before)], &["Cargo.toml"]);
            assert_eq!(now("clippy.toml"), after, "{before}");
        }
    }

    #[test]
    fn a_file_keeps_its_line_endings() {
        let main = "[package]\r\nname = \"a\"\r\n# None.\r\n";
        let files = [("Cargo.toml", main), ("clippy.toml", "# Mine.\r\n")];
        let now = changed(&files, &["Cargo.toml"]);
        let text = now("Cargo.toml");
        assert!(
            text.starts_with(&format!("{main}\r\n[lints.clippy]\r\n")),
            "{text:?}"
        );
        assert_eq!(text.matches('\n').count(), text.matches("\r\n").count());
        assert_eq!(
            now("clippy.toml"),
            format!("# Mine.\r\n{}", EXEMPT.replace('\n', "\r\n"))
        );
    }

    #[test]
    fn a_lint_written_with_hyphens_is_set() {
        let main = "[package]\nname = \"a\"\n\n[lints.clippy]\n\"string-slice\" = \"deny\"\n";
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), main).unwrap();
        let files = Files::new(dir.path());
        let workspace = Workspace {
            directory: PathBuf::new(),
            members: vec![Member::Inside("Cargo.toml".into())],
        };
        let gap = gap_read(&files, &workspace).unwrap();
        assert!(!gap.lints.contains("string_slice"), "{gap:?}");
        let kept = kept_read(&files, &workspace, &gap).unwrap();
        assert_eq!(
            kept,
            [Kept {
                file: "Cargo.toml".into(),
                setting: "string_slice".to_string(),
                value: "deny".to_string(),
                pack: "warn",
            }]
        );
    }
}
