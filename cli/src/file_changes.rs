//! Which files of the repository a command changed, so that it can name them.

use std::path::{Path, PathBuf};

/// What some files of a repository held before a command wrote any.
pub struct Before {
    root: PathBuf,
    files: Vec<(String, Option<Vec<u8>>)>,
}

impl Before {
    /// Reads `files`, paths from `root`: every file the command may write.
    pub fn read<'a>(root: &Path, files: impl IntoIterator<Item = &'a str>) -> Before {
        let mut names: Vec<String> = files.into_iter().map(String::from).collect();
        names.sort();
        names.dedup();
        let files = names
            .into_iter()
            .map(|name| {
                let held = std::fs::read(root.join(&name)).ok();
                (name, held)
            })
            .collect();
        Before {
            root: root.to_path_buf(),
            files,
        }
    }

    /// Those that now hold something else, sorted. One written with what it held is not among them.
    pub fn changed(&self) -> Vec<&str> {
        self.files
            .iter()
            .filter(|(name, held)| std::fs::read(self.root.join(name)).ok() != *held)
            .map(|(name, _)| name.as_str())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_file_that_is_new_gone_or_holds_something_else_is_named() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["same", "edited", "gone"] {
            std::fs::write(dir.path().join(name), "a").unwrap();
        }
        let before = Before::read(
            dir.path(),
            ["same", "new", "never", "gone", "edited", "new"],
        );
        assert_eq!(before.changed(), Vec::<&str>::new());
        std::fs::write(dir.path().join("same"), "a").unwrap();
        std::fs::write(dir.path().join("edited"), "b").unwrap();
        std::fs::write(dir.path().join("new"), "").unwrap();
        std::fs::remove_file(dir.path().join("gone")).unwrap();
        assert_eq!(before.changed(), ["edited", "gone", "new"]);
    }
}
