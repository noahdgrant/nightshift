//! A repository's web UI, as `[ui]` in `.nightshift/nightshift.toml` declares it, and the
//! screenshots `verify` takes of the pages a change touches. `verify` saves them under
//! `.ns/<unit>/screenshots/`, the review sessions are shown them, and `ship` puts them in the
//! change request's description.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use globset::Glob;

use crate::artifact;

/// The version of Playwright a verification drives the browser with when the repository has no
/// browser tests of its own. Pinned, so two verifications of one page drive the same browser.
pub const PLAYWRIGHT: &str = "1.49.1";

/// The directory of the unit's artifacts that holds the screenshots and console errors.
pub const SCREENSHOTS: &str = "screenshots";

/// The file of the screenshots' directory that holds the browser console's errors.
pub const CONSOLE: &str = "console.txt";

/// What the repository says about its UI.
#[derive(Debug, PartialEq, Eq)]
pub struct Ui {
    /// The globs of the files that are UI. A change to one of them is a change to the UI.
    pub paths: Vec<String>,
    /// How to start the app and reach it. `None` when the repository's browser tests start it
    /// themselves.
    pub app: Option<App>,
    /// The command that runs the repository's own browser tests, which take the screenshots.
    /// `None` when verify drives the browser itself.
    pub tests: Option<String>,
}

/// How to start the app and reach it.
#[derive(Debug, PartialEq, Eq)]
pub struct App {
    /// The command that starts the app.
    pub start: String,
    /// The address the app is reached at once started.
    pub url: String,
    /// The command that makes the app ready to look at once it is up, such as seeding an account.
    pub setup: Option<String>,
}

impl Ui {
    /// The files of `files` that match a glob of `paths`, in their order. Paths are relative to the
    /// repository's top.
    pub fn touched(&self, files: &[String]) -> Result<Vec<String>> {
        let globs = self
            .paths
            .iter()
            .map(|g| {
                Ok(Glob::new(g)
                    .with_context(|| format!("{g:?} in `ui.paths` is not a glob"))?
                    .compile_matcher())
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(files
            .iter()
            .filter(|f| globs.iter().any(|g| g.is_match(f)))
            .cloned()
            .collect())
    }
}

/// The directory the unit's screenshots are saved in, relative to the workspace.
pub fn screenshots_dir(unit: &str) -> PathBuf {
    Path::new(artifact::DIR).join(unit).join(SCREENSHOTS)
}

/// Removes the unit's screenshots, so a verification starts with none and those it leaves are its
/// own, not an earlier one's of pages the build has changed since.
pub fn screenshots_clear(workspace: &Path, unit: &str) -> Result<()> {
    let dir = workspace.join(screenshots_dir(unit));
    match std::fs::remove_dir_all(&dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("cannot remove {}", dir.display()))
        }
        _ => Ok(()),
    }
}

/// What the unit's screenshots' directory holds: the images, and the console's errors when the
/// verification wrote them.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Screenshots {
    /// The images, relative to the workspace, sorted by name.
    pub images: Vec<PathBuf>,
    /// The file of the console's errors, relative to the workspace.
    pub console: Option<PathBuf>,
}

impl Screenshots {
    pub fn is_empty(&self) -> bool {
        self.images.is_empty() && self.console.is_none()
    }
}

/// The extensions of the images a browser saves.
const IMAGES: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// The unit's screenshots. None when the directory is missing. Files that are neither an image nor
/// the console's errors, and directories, are left out.
pub fn screenshots_list(workspace: &Path, unit: &str) -> Result<Screenshots> {
    let relative = screenshots_dir(unit);
    let dir = workspace.join(&relative);
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Screenshots::default()),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", dir.display())),
    };
    let mut found = Screenshots::default();
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let image = Path::new(&name)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| IMAGES.contains(&e.to_ascii_lowercase().as_str()));
        if image {
            found.images.push(relative.join(&name));
        } else if name == CONSOLE {
            found.console = Some(relative.join(&name));
        }
    }
    found.images.sort();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ui(paths: &[&str]) -> Ui {
        Ui {
            paths: paths.iter().map(|p| p.to_string()).collect(),
            app: None,
            tests: Some("npm test".into()),
        }
    }

    fn files(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_change_touches_the_ui_through_the_files_that_match_its_paths() {
        let ui = ui(&["web/**", "*.html"]);
        assert_eq!(
            ui.touched(&files(&["src/lib.rs", "web/pages/home.tsx", "index.html"]))
                .unwrap(),
            ["web/pages/home.tsx", "index.html"]
        );
        assert!(ui.touched(&files(&["src/lib.rs"])).unwrap().is_empty());
    }

    #[test]
    fn a_path_that_is_not_a_glob_is_an_error_naming_it() {
        let err = ui(&["web/[x"]).touched(&files(&["a"])).unwrap_err();
        assert!(err.to_string().contains("\"web/[x\""), "{err}");
    }

    #[test]
    fn the_screenshots_are_the_images_and_the_console_errors_in_order() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            screenshots_list(tmp.path(), "7").unwrap(),
            Screenshots::default()
        );
        let dir = tmp.path().join(".ns/7/screenshots");
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        for name in ["login.png", "home.PNG", "console.txt", "notes.md", "a.webp"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        // A link could name a file outside the workspace, which `ship` would then publish.
        let outside = tmp.path().join("secret.png");
        std::fs::write(&outside, "x").unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("linked.png")).unwrap();
        let found = screenshots_list(tmp.path(), "7").unwrap();
        assert_eq!(
            found,
            Screenshots {
                images: vec![
                    PathBuf::from(".ns/7/screenshots/a.webp"),
                    PathBuf::from(".ns/7/screenshots/home.PNG"),
                    PathBuf::from(".ns/7/screenshots/login.png"),
                ],
                console: Some(PathBuf::from(".ns/7/screenshots/console.txt")),
            }
        );
    }

    #[test]
    fn clearing_removes_the_screenshots_and_a_missing_directory_is_no_error() {
        let tmp = tempfile::tempdir().unwrap();
        screenshots_clear(tmp.path(), "7").unwrap();
        let dir = tmp.path().join(".ns/7/screenshots");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("home.png"), "x").unwrap();
        std::fs::write(tmp.path().join(".ns/7/build.md"), "b").unwrap();
        screenshots_clear(tmp.path(), "7").unwrap();
        assert!(screenshots_list(tmp.path(), "7").unwrap().is_empty());
        assert!(tmp.path().join(".ns/7/build.md").exists());
    }
}
