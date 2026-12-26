//! Which instruction files a Claude Code session a person starts reads, as its documentation of
//! `CLAUDE.md` and `AGENTS.md` says: `AGENTS.md` only when there is no `CLAUDE.md`, and otherwise
//! only what a `CLAUDE.md` imports.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::harness::Link;

/// The files a repository shares that Claude Code reads in place of `AGENTS.md`, with the import
/// that leads from each to a file at the top of the repository.
pub(super) const SHARED: [(&str, &str); 2] = [("CLAUDE.md", "@"), (".claude/CLAUDE.md", "@../")];
/// The file a person keeps to themselves, which also stops Claude Code from reading `AGENTS.md`.
const OWN: &str = "CLAUDE.local.md";
/// How many imports Claude Code follows from one file to the next.
const HOPS: u32 = 4;

/// Whether a session started at `root` reads `file`, a file at the top of the repository.
pub(super) fn read(root: &Path, file: &Path) -> bool {
    let present = |path: &PathBuf| path.symlink_metadata().is_ok();
    let shared = |dir: &Path| SHARED.map(|(name, _)| dir.join(name));
    let mut files: Vec<PathBuf> = shared(root).into_iter().filter(present).collect();
    // A person's own file, or one above the repository, leads only them to it, so it counts only when
    // it is all there is.
    if files.is_empty() {
        // The one a person has for every project keeps no session from `AGENTS.md`.
        let config = super::config_dir(
            std::env::var_os("CLAUDE_CONFIG_DIR"),
            std::env::var_os("HOME"),
        );
        let everywhere = config.map(|dir| dir.join("CLAUDE.md"));
        let above = root.ancestors().skip(1).flat_map(shared);
        files = root
            .ancestors()
            .map(|dir| dir.join(OWN))
            .chain(above)
            .filter(|path| present(path) && Some(path) != everywhere.as_ref())
            .collect();
    }
    files.is_empty() || files.iter().any(|path| leads(path, file, HOPS))
}

/// Makes a session started at `root` read `file`, by an import at the end of the `CLAUDE.md` the
/// repository has, or in a new one when it has none.
pub(super) fn link(root: &Path, file: &Path) -> Result<Link> {
    if read(root, file) {
        return Ok(Link::Already);
    }
    let (name, prefix) = SHARED
        .into_iter()
        .find(|(name, _)| root.join(name).symlink_metadata().is_ok())
        .unwrap_or(SHARED[0]);
    let path = root.join(name);
    let import = format!(
        "{prefix}{}",
        file.file_name().unwrap_or_default().to_string_lossy()
    );
    // What a link points to may be outside the repository, or missing.
    if path.is_symlink() {
        return Ok(Link::ByHand { path, import });
    }
    let have = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
    };
    let text = crate::instructions::appended(&have, "\n\n", &import);
    std::fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))?;
    // The end of the file may be inside a code block or a comment, where an import is only text.
    if read(root, file) {
        Ok(Link::Added { path, import })
    } else {
        std::fs::write(&path, have).with_context(|| format!("cannot write {}", path.display()))?;
        Ok(Link::ByHand { path, import })
    }
}

/// Whether `from` is `to`, or imports it within `hops` imports.
fn leads(from: &Path, to: &Path, hops: u32) -> bool {
    let (Ok(real), Ok(wanted)) = (from.canonicalize(), to.canonicalize()) else {
        return false;
    };
    if real == wanted {
        return true;
    }
    let Some(hops) = hops.checked_sub(1) else {
        return false;
    };
    let Ok(text) = std::fs::read_to_string(from) else {
        return false;
    };
    // An import is relative to the file that holds it, which a link gives two places.
    let mut dirs: Vec<PathBuf> = [from, &real]
        .iter()
        .filter_map(|p| p.parent().map(Path::to_path_buf))
        .collect();
    dirs.dedup();
    imports(&text)
        .iter()
        .any(|path| dirs.iter().any(|dir| leads(&dir.join(path), to, hops)))
}

/// The paths `text` imports: each word that starts with `@`, outside code and comments.
fn imports(text: &str) -> Vec<String> {
    let mut shown = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("<!--") {
        shown.push_str(before);
        rest = after.split_once("-->").map_or("", |(_, after)| after);
    }
    shown.push_str(rest);
    let mut fence: Option<&str> = None;
    let mut found = Vec::new();
    for line in shown.lines() {
        let marker = ["```", "~~~"]
            .into_iter()
            .find(|m| line.trim_start().starts_with(m));
        match (fence, marker) {
            (None, Some(open)) => fence = Some(open),
            (Some(open), Some(close)) if open == close => fence = None,
            (Some(_), _) => {}
            (None, None) => found.extend(
                line.split('`')
                    .step_by(2)
                    .flat_map(str::split_whitespace)
                    .filter_map(|word| word.strip_prefix('@'))
                    .map(str::to_string),
            ),
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository that holds `files`, each a path and its text.
    fn repository(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    fn agents_read(root: &Path) -> bool {
        read(root, &root.join("AGENTS.md"))
    }

    #[test]
    fn agents_md_is_read_alone_or_through_an_import() {
        for (files, reads) in [
            (&[][..], true),
            (&[("CLAUDE.md", "mine\n")][..], false),
            (
                &[("CLAUDE.md", "mine, see @AGENTS.md for more\n")][..],
                true,
            ),
            (&[("CLAUDE.md", "@./AGENTS.md\n")][..], true),
            (&[("CLAUDE.md", "see `@AGENTS.md`\n")][..], false),
            (&[("CLAUDE.md", "```\n@AGENTS.md\n```\n")][..], false),
            (&[("CLAUDE.md", "<!-- @AGENTS.md -->\n")][..], false),
            (&[("CLAUDE.md", "read AGENTS.md\n")][..], false),
            (
                &[
                    ("CLAUDE.md", "@docs/a.md\n"),
                    ("docs/a.md", "@../AGENTS.md\n"),
                ][..],
                true,
            ),
            // An import that goes round ends.
            (
                &[("CLAUDE.md", "@CLAUDE.md @b.md"), ("b.md", "@CLAUDE.md")][..],
                false,
            ),
            (&[(".claude/CLAUDE.md", "mine\n")][..], false),
            (&[(".claude/CLAUDE.md", "@../AGENTS.md\n")][..], true),
            (
                &[
                    ("CLAUDE.md", "mine\n"),
                    (".claude/CLAUDE.md", "@../AGENTS.md\n"),
                ][..],
                true,
            ),
            (&[("CLAUDE.local.md", "mine\n")][..], false),
            // One person's own file does not lead the others there.
            (
                &[("CLAUDE.md", "mine\n"), ("CLAUDE.local.md", "@AGENTS.md\n")][..],
                false,
            ),
        ] {
            let dir = repository(files);
            std::fs::write(dir.path().join("AGENTS.md"), "rules\n").unwrap();
            assert_eq!(agents_read(dir.path()), reads, "{files:?}");
        }
    }

    #[test]
    fn a_link_either_way_reads_the_same_file() {
        for (link, to) in [("CLAUDE.md", "AGENTS.md"), ("AGENTS.md", "CLAUDE.md")] {
            let dir = repository(&[(to, "rules\n")]);
            std::os::unix::fs::symlink(to, dir.path().join(link)).unwrap();
            assert!(agents_read(dir.path()), "{link} -> {to}");
            let agents = dir.path().join("AGENTS.md");
            assert_eq!(super::link(dir.path(), &agents).unwrap(), Link::Already);
        }
    }

    #[test]
    fn an_import_is_added_once_and_the_text_is_kept() {
        for (file, have, want) in [
            ("CLAUDE.md", "mine\n", "mine\n\n@AGENTS.md\n"),
            ("CLAUDE.md", "a\r\n", "a\r\n\r\n@AGENTS.md\r\n"),
            ("CLAUDE.md", "", "@AGENTS.md\n"),
            (".claude/CLAUDE.md", "mine", "mine\n\n@../AGENTS.md\n"),
        ] {
            let dir = repository(&[("AGENTS.md", "rules\n"), (file, have)]);
            let agents = dir.path().join("AGENTS.md");
            assert!(matches!(
                link(dir.path(), &agents).unwrap(),
                Link::Added { path, .. } if path == dir.path().join(file)
            ));
            assert_eq!(
                std::fs::read_to_string(dir.path().join(file)).unwrap(),
                want
            );
            assert_eq!(link(dir.path(), &agents).unwrap(), Link::Already);
        }
    }

    #[test]
    fn a_persons_own_file_gets_a_shared_one_beside_it() {
        let dir = repository(&[("AGENTS.md", "rules\n"), ("CLAUDE.local.md", "mine\n")]);
        link(dir.path(), &dir.path().join("AGENTS.md")).unwrap();
        let text = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
        assert_eq!(text("CLAUDE.md"), "@AGENTS.md\n");
        assert_eq!(text("CLAUDE.local.md"), "mine\n");
    }

    #[test]
    fn a_file_above_the_repository_keeps_a_session_from_agents_md() {
        for above in ["CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md"] {
            let dir = repository(&[(above, "mine\n"), ("repo/AGENTS.md", "rules\n")]);
            let root = dir.path().join("repo");
            assert!(!agents_read(&root), "{above}");
            link(&root, &root.join("AGENTS.md")).unwrap();
            let shared = std::fs::read_to_string(root.join("CLAUDE.md")).unwrap();
            assert_eq!(shared, "@AGENTS.md\n");
        }
    }

    #[test]
    fn a_link_elsewhere_or_an_open_code_block_is_left_for_a_person() {
        let outside = repository(&[("mine.md", "mine\n")]);
        let dir = repository(&[("AGENTS.md", "rules\n")]);
        let claude = dir.path().join("CLAUDE.md");
        std::os::unix::fs::symlink(outside.path().join("mine.md"), &claude).unwrap();
        let agents = dir.path().join("AGENTS.md");
        let by_hand = Link::ByHand {
            path: claude.clone(),
            import: "@AGENTS.md".to_string(),
        };
        assert_eq!(link(dir.path(), &agents).unwrap(), by_hand);
        std::fs::remove_file(&claude).unwrap();
        let open = "mine\n```\nnever closed\n";
        std::fs::write(&claude, open).unwrap();
        assert_eq!(link(dir.path(), &agents).unwrap(), by_hand);
        assert_eq!(std::fs::read_to_string(&claude).unwrap(), open);
        assert_eq!(
            std::fs::read_to_string(outside.path().join("mine.md")).unwrap(),
            "mine\n"
        );
    }
}
