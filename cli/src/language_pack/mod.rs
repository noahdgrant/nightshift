//! A language pack is settings for the tools of one language, which `ns init` writes. Afterwards
//! `ns` only reads them, when `ns pin set` lists the lints they lack. This module chooses where a
//! pack goes and writes files; a language's own module says what goes into them.

pub mod rust;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{bail, Context, Result};
use clap::Args;
use serde_json::json;

use crate::conventions::{self, Ask, Choice, Source};
use crate::os::Os;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Rust,
}

impl Language {
    const ALL: [Language; 1] = [Language::Rust];

    /// As the flag and the report spell it.
    pub fn key(self) -> &'static str {
        match self {
            Language::Rust => "rust",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Language::Rust => "Rust",
        }
    }

    fn adds(self) -> &'static str {
        match self {
            Language::Rust => rust::ADDS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    language: Language,
    directory: PathBuf,
}

impl FromStr for Place {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Place> {
        let (name, directory) = directory_split(text)
            .context("it is not `<language>=<directory>`, such as `rust=cli`, or `rust=.` for the top of the repository")?;
        let language = Language::ALL
            .into_iter()
            .find(|language| language.key() == name)
            .with_context(|| {
                let names = Language::ALL.map(Language::key).join(", ");
                format!("no language pack is named `{name}`; there is {names}")
            })?;
        Ok(Place {
            language,
            directory: PathBuf::from(directory),
        })
    }
}

fn directory_split(text: &str) -> Option<(&str, &str)> {
    text.split_once('=')
        .filter(|(before, after)| !before.trim().is_empty() && !after.trim().is_empty())
}

#[derive(Debug, Default, Args)]
pub struct PackFlags {
    /// Set up a language pack in a directory, as seen from the top of the repository: `rust=cli`,
    /// or `rust=.` for the top. `rust` is strict clippy lints in a Cargo workspace. Can be given
    /// more than once. Without it a terminal is asked about each workspace that lacks the pack.
    #[arg(long = "language-pack", value_name = "LANGUAGE=DIRECTORY")]
    places: Vec<Place>,
    /// The arguments of `cargo clippy` with which the `rust` pack counts what the code of a
    /// workspace breaks, `--workspace --all-targets` without it: `'.=-p app --target <target>'`.
    /// Give it again for each set of arguments the crates of a workspace need.
    #[arg(long = "clippy-args", value_name = "DIRECTORY=ARGUMENTS")]
    clippy_args: Vec<rust::ClippyArgs>,
}

/// What a pack is to write, held back until all of it is known.
#[derive(Debug)]
pub struct Files {
    root: PathBuf,
    held: BTreeMap<PathBuf, Held>,
}

#[derive(Debug)]
struct Held {
    before: Option<String>,
    now: String,
}

impl Files {
    fn new(root: &Path) -> Files {
        Files {
            root: root.to_path_buf(),
            held: BTreeMap::new(),
        }
    }

    fn on_disk(&self, file: &Path) -> Result<Option<String>> {
        match std::fs::read_to_string(self.root.join(file)) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", file.display())),
        }
    }

    fn read(&self, file: &Path) -> Result<Option<String>> {
        match self.held.get(file) {
            Some(held) => Ok(Some(held.now.clone())),
            None => self.on_disk(file),
        }
    }

    fn set(&mut self, file: &Path, now: String) -> Result<()> {
        let before = match self.held.remove(file) {
            Some(held) => held.before,
            None => self.on_disk(file)?,
        };
        let now = match &before {
            Some(text) if ends_lines_with_crlf(text) => {
                now.replace("\r\n", "\n").replace('\n', "\r\n")
            }
            Some(_) | None => now,
        };
        if before.as_ref() != Some(&now) {
            self.held.insert(file.to_path_buf(), Held { before, now });
        }
        Ok(())
    }

    /// All of them or none.
    fn write(&self) -> Result<()> {
        for (file, held) in &self.held {
            anyhow::ensure!(
                self.on_disk(file)? == held.before,
                "{} changed while ns read the code, so no language pack was written; run `ns init` again",
                file.display()
            );
        }
        let mut written = Vec::new();
        for (file, held) in &self.held {
            written.push((file, held));
            let Err(error) = std::fs::write(self.root.join(file), &held.now) else {
                continue;
            };
            for (file, held) in written {
                // Such as the file that could not be written.
                if self.on_disk(file).is_ok_and(|now| now == held.before) {
                    continue;
                }
                let path = self.root.join(file);
                let undone = match &held.before {
                    Some(text) => std::fs::write(&path, text),
                    None => std::fs::remove_file(&path),
                };
                if let Err(e) = undone {
                    eprintln!("ns: cannot undo the change to {}: {e}", file.display());
                }
            }
            return Err(error).with_context(|| {
                format!(
                    "cannot write {}, so no language pack was written",
                    file.display()
                )
            });
        }
        Ok(())
    }
}

/// As the first line does.
fn ends_lines_with_crlf(text: &str) -> bool {
    text.split_once('\n')
        .is_some_and(|(first, _)| first.ends_with('\r'))
}

#[derive(Debug, PartialEq, Eq)]
struct LintOff {
    name: String,
    findings: usize,
}

/// A setting of the repository that says something else than the pack.
#[derive(Debug, PartialEq, Eq)]
struct Kept {
    file: PathBuf,
    setting: String,
    value: String,
    pack: &'static str,
}

#[derive(Debug, PartialEq, Eq)]
struct LeftAlone {
    file: PathBuf,
    why: &'static str,
}

/// What a pack did in one directory.
#[derive(Debug)]
struct Setup {
    place: Place,
    lints_off: Vec<LintOff>,
    kept: Vec<Kept>,
    left_alone: Vec<LeftAlone>,
    notes: Vec<String>,
}

#[derive(Debug)]
pub struct Packs {
    files: Files,
    setups: Vec<Setup>,
}

impl Packs {
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.files.held.keys().filter_map(|file| file.to_str())
    }

    pub fn write(&self) -> Result<()> {
        self.files.write()?;
        for setup in &self.setups {
            setup.tell();
        }
        Ok(())
    }

    pub fn report(&self) -> serde_json::Value {
        self.setups.iter().map(Setup::report).collect()
    }
}

impl Setup {
    fn tell(&self) {
        let at = format!(
            "ns: {} language pack in `{}`",
            self.place.language.label(),
            shown(&self.place.directory)
        );
        if !self.lints_off.is_empty() {
            let lints: Vec<String> = self
                .lints_off
                .iter()
                .map(|lint| format!("{} ({})", lint.name, lint.findings))
                .collect();
            eprintln!(
                "{at}: the code breaks these lints, so they are off, each with its number of findings: {}. To turn one on, fix what it finds and set it from \"allow\" to \"warn\"",
                lints.join(", ")
            );
        }
        if !self.kept.is_empty() {
            let kept: Vec<String> = self
                .kept
                .iter()
                .map(|k| {
                    format!(
                        "`{}` is {} and not {} in {}",
                        k.setting,
                        k.value,
                        k.pack,
                        k.file.display()
                    )
                })
                .collect();
            eprintln!(
                "{at}: these settings differ from the pack and were kept: {}",
                kept.join("; ")
            );
        }
        for left in &self.left_alone {
            eprintln!(
                "{at}: {} was left alone, for {}",
                left.file.display(),
                left.why
            );
        }
        for note in &self.notes {
            eprintln!("{at}: {note}");
        }
    }

    fn report(&self) -> serde_json::Value {
        let lints_off: serde_json::Map<_, _> = self
            .lints_off
            .iter()
            .map(|lint| (lint.name.clone(), json!(lint.findings)))
            .collect();
        let kept: Vec<_> = self
            .kept
            .iter()
            .map(|k| {
                json!({
                    "file": shown(&k.file),
                    "setting": k.setting,
                    "value": k.value,
                    "pack_value": k.pack,
                })
            })
            .collect();
        json!({
            "language": self.place.language.key(),
            "directory": shown(&self.place.directory),
            "lints_off": lints_off,
            "settings_kept": kept,
            "left_alone": self.left_alone.iter().map(|l| shown(&l.file)).collect::<Vec<_>>(),
        })
    }
}

/// The top of the repository is the empty path.
fn shown(directory: &Path) -> String {
    if directory.as_os_str().is_empty() {
        ".".to_string()
    } else {
        directory.display().to_string()
    }
}

fn directory_find(root: &Path, given: &Path) -> Result<PathBuf> {
    let root = root.canonicalize()?;
    let full = root
        .join(given)
        .canonicalize()
        .with_context(|| format!("the repository has no directory {}", given.display()))?;
    let directory = full
        .strip_prefix(&root)
        .with_context(|| format!("{} is not in the repository", given.display()))?;
    anyhow::ensure!(full.is_dir(), "{} is not a directory", given.display());
    Ok(directory.to_path_buf())
}

/// Asks about each place where the repository could take a pack and has not. Says which flag to
/// give when nobody can answer.
fn places_ask(root: &Path, os: &dyn Os, tracked: &[PathBuf], ask: Ask) -> Result<Vec<Place>> {
    let mut chosen = Vec::new();
    let mut unanswered = Vec::new();
    for language in Language::ALL {
        let directories = match language {
            Language::Rust => rust::directories_lacking(root, os, tracked),
        };
        for directory in directories {
            let question = format!(
                "Set up the {} language pack in `{}`? It adds {}.",
                language.label(),
                shown(&directory),
                language.adds()
            );
            match conventions::choice_ask(&question, Choice::No, ask)? {
                (_, Source::Default) => {
                    unanswered.push(format!(
                        "`--language-pack {}={}`",
                        language.key(),
                        shown(&directory)
                    ));
                }
                (Choice::Yes, _) => chosen.push(Place {
                    language,
                    directory,
                }),
                (Choice::No, _) => {}
            }
        }
    }
    if !unanswered.is_empty() {
        eprintln!(
            "ns: a language pack, strict lint settings for the language's own tools, can be set up here; run `ns init` again with {}",
            unanswered.join(" or ")
        );
    }
    Ok(chosen)
}

/// Writes nothing: a pack that cannot be set up fails here, before `ns init` has changed a file.
pub fn settle(
    root: &Path,
    os: &dyn Os,
    tracked: &[PathBuf],
    flags: &PackFlags,
    ask: Ask,
) -> Result<Packs> {
    let mut places: Vec<Place> = Vec::new();
    for given in &flags.places {
        let place = Place {
            language: given.language,
            directory: directory_find(root, &given.directory)?,
        };
        if !places.contains(&place) {
            places.push(place);
        }
    }
    if places.is_empty() {
        places = places_ask(root, os, tracked, ask)?;
    }
    let mut clippy_args: BTreeMap<PathBuf, Vec<Vec<String>>> = BTreeMap::new();
    for given in &flags.clippy_args {
        let directory = directory_find(root, &given.directory)?;
        let chosen = Place {
            language: Language::Rust,
            directory: directory.clone(),
        };
        if !places.contains(&chosen) {
            let at = shown(&directory);
            bail!("`--clippy-args` names `{at}`, where no pack is to be set up; add `--language-pack rust={at}`. Nothing was changed");
        }
        let split = given.split(os)?;
        clippy_args.entry(directory).or_default().push(split);
    }
    let mut files = Files::new(root);
    let mut setups = Vec::new();
    for place in places {
        let setup = match place.language {
            Language::Rust => {
                let runs = clippy_args.remove(&place.directory).unwrap_or_default();
                rust::setup(os, &mut files, &place, runs)
            }
        };
        setups.push(setup.with_context(|| {
            format!(
                "the {} language pack cannot be set up in `{}`. Nothing was changed",
                place.language.label(),
                shown(&place.directory)
            )
        })?);
    }
    Ok(Packs { files, setups })
}

/// A place that holds a pack.
pub struct Taken {
    place: Place,
    lints_lacking: LintsLacking,
}

/// The lints of this `ns`'s pack that the settings of a place do not name.
enum LintsLacking {
    Known(Vec<&'static str>),
    /// Why the settings cannot be read.
    Unknown(anyhow::Error),
}

/// `tracked` holds the repository's files.
pub fn taken_list(root: &Path, tracked: &[PathBuf]) -> Vec<Taken> {
    let files = Files::new(root);
    Language::ALL
        .into_iter()
        .flat_map(|language| match language {
            Language::Rust => rust::taken_list(&files, tracked),
        })
        .collect()
}

/// One word for a shell, bare where that is safe.
fn word_quoted(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-=+,@".contains(c);
    if word.chars().all(plain) {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

impl Taken {
    pub fn complete(&self) -> bool {
        match &self.lints_lacking {
            LintsLacking::Known(lints) => lints.is_empty(),
            LintsLacking::Unknown(_) => false,
        }
    }

    pub fn tell(&self) {
        let label = self.place.language.label();
        let directory = shown(&self.place.directory);
        match &self.lints_lacking {
            LintsLacking::Known(lints) => eprintln!(
                "ns: the {label} language pack has lints that the settings in `{directory}` lack, and none was added: {}. To add them, run `ns init --language-pack {}`, which leaves those the code breaks off. One set to \"allow\" is not listed again",
                lints.join(", "),
                word_quoted(&format!("{}={directory}", self.place.language.key())),
            ),
            LintsLacking::Unknown(why) => eprintln!(
                "ns: the lints the {label} language pack has and the settings in `{directory}` lack cannot be told: {why:#}"
            ),
        }
    }

    pub fn report(&self) -> serde_json::Value {
        let lints = match &self.lints_lacking {
            LintsLacking::Known(lints) => json!(lints),
            LintsLacking::Unknown(_) => json!(null),
        };
        json!({
            "language": self.place.language.key(),
            "directory": shown(&self.place.directory),
            "lints": lints,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_names_a_language_there_is_a_pack_for_and_a_directory() {
        assert_eq!(
            "rust=cli".parse::<Place>().unwrap(),
            Place {
                language: Language::Rust,
                directory: PathBuf::from("cli"),
            }
        );
        for (text, says) in [
            ("cli", "`rust=cli`"),
            ("rust=", "`rust=cli`"),
            ("cobol=cli", "named `cobol`; there is rust"),
        ] {
            let error = text.parse::<Place>().unwrap_err().to_string();
            assert!(error.contains(says), "{text}: {error}");
        }
    }

    #[test]
    fn when_one_file_cannot_be_written_the_others_are_put_back() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a"), "before").unwrap();
        let mut files = Files::new(dir.path());
        files.set(Path::new("a"), "after".into()).unwrap();
        files.set(Path::new("b"), "new".into()).unwrap();
        files.set(Path::new("no/c"), "new".into()).unwrap();
        let error = format!("{:#}", files.write().unwrap_err());
        assert!(error.contains("cannot write no/c"), "{error}");
        let have = std::fs::read_to_string(dir.path().join("a")).unwrap();
        assert_eq!(have, "before");
        assert!(!dir.path().join("b").exists());
    }

    #[test]
    fn a_file_that_changed_since_it_was_read_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a"), "before").unwrap();
        let mut files = Files::new(dir.path());
        files.set(Path::new("a"), "after".into()).unwrap();
        std::fs::write(dir.path().join("a"), "somebody's").unwrap();
        let error = files.write().unwrap_err().to_string();
        assert!(error.contains("a changed while ns read"), "{error}");
        let have = std::fs::read_to_string(dir.path().join("a")).unwrap();
        assert_eq!(have, "somebody's");
    }

    fn crate_make(dir: &Path) {
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let manifest = "[package]\nname = \"small\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
        std::fs::write(dir.join("Cargo.toml"), manifest).unwrap();
        std::fs::write(dir.join("src/lib.rs"), "pub mod inner {}\n").unwrap();
    }

    fn asked(root: &Path, answer: Option<&str>) -> (Packs, Vec<String>) {
        let tracked = ["one/Cargo.toml", "two/Cargo.toml"].map(PathBuf::from);
        let mut questions = Vec::new();
        let os = crate::os::get();
        let packs = settle(
            root,
            os.as_ref(),
            &tracked,
            &PackFlags::default(),
            &mut |question| {
                questions.push(question.to_string());
                Ok(answer.map(|text| match questions.len() {
                    1 => text.to_string(),
                    _ => "no".to_string(),
                }))
            },
        );
        (packs.unwrap(), questions)
    }

    #[test]
    fn a_person_is_asked_about_each_workspace_that_lacks_the_pack_and_enter_means_no() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["one", "two"] {
            crate_make(&dir.path().join(name));
        }
        for answer in [None, Some("")] {
            let (packs, questions) = asked(dir.path(), answer);
            assert_eq!(questions.len(), 2);
            assert!(questions[0].contains("in `one`?"), "{questions:?}");
            assert_eq!(packs.files().count(), 0);
        }
        let (packs, _) = asked(dir.path(), Some("y"));
        let files: Vec<&str> = packs.files().collect();
        assert_eq!(files, ["one/Cargo.toml", "one/clippy.toml"]);
        assert!(!dir.path().join("one/clippy.toml").exists());
        packs.write().unwrap();
        let (_, questions) = asked(dir.path(), None);
        assert_eq!(questions.len(), 1);
        assert!(questions[0].contains("in `two`?"), "{questions:?}");
    }
}
