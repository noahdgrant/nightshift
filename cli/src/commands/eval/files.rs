//! What a run takes from the project, so that it is measured as it is now or as it was at a commit:
//! the skills, and the files `from-project` names.

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};

use super::EVALS;

/// Where a project has the skills it writes itself, when that is not where its harness reads them.
const SKILLS: &str = "skills";

#[derive(Clone, PartialEq)]
struct File {
    text: Vec<u8>,
    is_executable: bool,
}

impl File {
    #[expect(
        clippy::disallowed_methods,
        reason = "the file is closed before its mode is set, and only the `ns` process does this, never a test thread"
    )]
    fn write(&self, to: &Path) -> std::io::Result<()> {
        std::fs::write(to, &self.text)?;
        if self.is_executable {
            let mut permissions = std::fs::metadata(to)?.permissions();
            permissions.set_mode(permissions.mode() | 0o111);
            std::fs::set_permissions(to, permissions)?;
        }
        Ok(())
    }
}

/// Files by their path in the directory that is laid.
type Files = BTreeMap<PathBuf, File>;

/// What is laid over the copy of a case, by its path there. `None` takes away what the case has.
#[derive(Clone, Default, PartialEq)]
pub struct Laid(BTreeMap<PathBuf, Option<Files>>);

impl Laid {
    pub fn lay(&self, dir: &Path) -> Result<()> {
        for (path, files) in &self.0 {
            let to = dir.join(path);
            if files.is_none() && std::fs::symlink_metadata(&to).is_err() {
                continue;
            }
            parent_make(dir, path)?;
            remove(&to)?;
            for (name, file) in files.iter().flatten() {
                // A file is laid under an empty name, and joining that would end the path in a slash.
                let to = if name.as_os_str().is_empty() {
                    to.clone()
                } else {
                    to.join(name)
                };
                std::fs::create_dir_all(to.parent().context("the file has no directory")?)?;
                file.write(&to)
                    .with_context(|| format!("cannot write {}", path.join(name).display()))?;
            }
        }
        Ok(())
    }

    /// Adds the project's skills, to go where the harness reads them, which is `harness_dir`.
    /// One that cannot be read is left out, but for `measured`.
    pub fn skills_add(&mut self, root: &Path, harness_dir: &str, measured: &str) -> Result<()> {
        for from in [harness_dir, SKILLS] {
            for name in skills_in(&root.join(from)) {
                match read(root, &Path::new(from).join(&name)) {
                    Ok(files) => {
                        self.0.insert(Path::new(harness_dir).join(name), files);
                    }
                    Err(e) if name == measured => return Err(e),
                    Err(e) => eprintln!("ns: the sessions do not get the skill {name}: {e:#}"),
                }
            }
        }
        Ok(())
    }

    /// Adds the files and directories the lines of `text` name.
    pub fn named_add(&mut self, root: &Path, text: &str) -> Result<()> {
        for line in super::points::lines(text) {
            let path = Path::new(line);
            let is_inside = path
                .components()
                .all(|part| matches!(part, Component::Normal(_)));
            if !is_inside || path.starts_with(EVALS) || path.starts_with(".git") {
                bail!(
                    "{line:?} is not the path of a file or a directory of the project, from its top \
                     and outside `{EVALS}`"
                );
            }
            self.0.insert(path.to_path_buf(), read(root, path)?);
        }
        Ok(())
    }

    pub fn missing_list(&self) -> Vec<&Path> {
        let missing = self.0.iter().filter(|(_, files)| files.is_none());
        missing.map(|(path, _)| path.as_path()).collect()
    }

    /// Takes each skill it has not from `now`, and returns their names.
    pub fn skills_fill(&mut self, now: &Laid, harness_dir: &str) -> Vec<String> {
        let mut filled = Vec::new();
        for (path, files) in &now.0 {
            if path.parent() != Some(Path::new(harness_dir)) || self.0.contains_key(path) {
                continue;
            }
            self.0.insert(path.clone(), files.clone());
            let name = path.file_name().unwrap_or_default();
            filled.push(name.to_string_lossy().into_owned());
        }
        filled
    }
}

/// Where `root` has the skill, from its top.
pub fn skill_find(root: &Path, harness_dir: &str, name: &str) -> Option<PathBuf> {
    [SKILLS, harness_dir]
        .map(|dir| Path::new(dir).join(name).join("SKILL.md"))
        .into_iter()
        .find(|file| root.join(file).is_file())
}

fn skills_in(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries
        .filter(|entry| entry.path().join("SKILL.md").is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

pub fn skills_list(root: &Path, harness_dir: &str) -> Vec<String> {
    let mut names = [SKILLS, harness_dir]
        .map(|dir| skills_in(&root.join(dir)))
        .concat();
    names.sort();
    names.dedup();
    names
}

/// `None` when there is no such file or directory. A link is followed, but not out of `root`.
fn read(root: &Path, path: &Path) -> Result<Option<Files>> {
    let top = std::fs::canonicalize(root)?;
    let Ok(from) = std::fs::canonicalize(root.join(path)) else {
        return Ok(None);
    };
    let mut files = Files::new();
    files_add(&top, &from, Path::new(""), &mut files)
        .with_context(|| format!("cannot read {}", path.display()))?;
    Ok(Some(files))
}

fn files_add(top: &Path, from: &Path, name: &Path, files: &mut Files) -> Result<()> {
    if !from.starts_with(top) {
        bail!("it leads out of the project, to {}", from.display());
    }
    if from.starts_with(top.join(EVALS)) {
        bail!("it leads to the cases, at {}", from.display());
    }
    if from.is_dir() {
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let inside = std::fs::canonicalize(entry.path())
                .with_context(|| format!("{} leads nowhere", entry.path().display()))?;
            if entry.file_type()?.is_symlink() && from.starts_with(&inside) {
                bail!(
                    "{} leads back to a directory it is in",
                    entry.path().display()
                );
            }
            files_add(top, &inside, &name.join(entry.file_name()), files)?;
        }
        return Ok(());
    }
    let file = File {
        text: std::fs::read(from)?,
        is_executable: std::fs::metadata(from)?.permissions().mode() & 0o111 != 0,
    };
    files.insert(name.to_path_buf(), file);
    Ok(())
}

/// Makes the directory `path` goes in. A link or a file in its place is replaced, for what is laid
/// must not land where a link of the case leads.
fn parent_make(dir: &Path, path: &Path) -> Result<()> {
    let mut at = dir.to_path_buf();
    for part in path.parent().into_iter().flat_map(Path::components) {
        at.push(part);
        if !std::fs::symlink_metadata(&at).is_ok_and(|is| is.is_dir()) {
            remove(&at)?;
            std::fs::create_dir(&at)?;
        }
    }
    Ok(())
}

/// Nothing there is fine too. A link is removed, and not what it leads to.
pub fn remove(path: &Path) -> Result<()> {
    let removed = match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => Err(e),
        Ok(is) if is.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
    };
    removed.with_context(|| format!("cannot remove {}", path.display()))
}

/// Removes each link in `dir` that leads out of it, for a write through one would land there, and
/// returns their paths.
pub fn links_out_remove(dir: &Path) -> Result<Vec<PathBuf>> {
    let top = std::fs::canonicalize(dir)?;
    let mut removed = Vec::new();
    let mut left = vec![top.clone()];
    while let Some(at) = left.pop() {
        for entry in std::fs::read_dir(&at)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            // Git made it, and lets no file of a commit or a diff into it.
            if path == top.join(".git") {
                continue;
            }
            if kind.is_dir() {
                left.push(path);
            } else if kind.is_symlink() && leads_out(&top, &at, &std::fs::read_link(&path)?) {
                remove(&path)?;
                removed.push(path.strip_prefix(&top)?.to_path_buf());
            }
        }
    }
    removed.sort();
    Ok(removed)
}

/// Also for a link to nothing: a write would make the file.
fn leads_out(top: &Path, from: &Path, target: &Path) -> bool {
    let mut at = from.to_path_buf();
    for part in target.components() {
        match part {
            Component::RootDir | Component::Prefix(_) => return true,
            Component::CurDir => {}
            Component::ParentDir => {
                at.pop();
            }
            Component::Normal(name) => at.push(name),
        }
        at = std::fs::canonicalize(&at).unwrap_or(at);
        if !at.starts_with(top) {
            return true;
        }
    }
    false
}

pub fn tree_copy(top: &Path, from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_name() == ".git" {
            bail!(
                "{} is a repository of its own, whose settings can run programs",
                entry.path().display()
            );
        }
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            tree_copy(top, &entry.path(), &target)?;
        } else {
            let inside = std::fs::canonicalize(entry.path())
                .with_context(|| format!("{} leads nowhere", entry.path().display()))?;
            if !inside.starts_with(top) {
                bail!("{} leads out of it", entry.path().display());
            }
            file_copy(&entry.path(), &target)?;
        }
    }
    Ok(())
}

fn file_copy(from: &Path, to: &Path) -> std::io::Result<u64> {
    #[expect(
        clippy::disallowed_methods,
        reason = "only the `ns` process runs this on a program, never a test thread, so no other test's child can inherit the open file"
    )]
    std::fs::copy(from, to)
}
