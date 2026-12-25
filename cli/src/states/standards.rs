//! The coding standards every session that writes or judges code is given: `build`, `review` and
//! the review's verifiers, so a rule the review enforces is a rule the build has read.

use crate::instructions;

/// The coding standards a session works to, all of them files of the repository: its `AGENTS.md`
/// (or its `CLAUDE.md`), then each file that names in backticks and that exists in `root`. A
/// session `ns` starts so works to what a session started by hand reads.
pub fn read(root: &std::path::Path) -> String {
    let Ok(Some((file, pointers))) = instructions::read(root) else {
        return "The repository has no `AGENTS.md`, so it names none.\n".to_string();
    };
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let mut text = format!("## {name}\n\n{}\n\n", pointers.trim_end());
    let mut seen = vec![name.as_ref()];
    for path in pointers.split('`').skip(1).step_by(2) {
        let skip = !path.ends_with(".md")
            || std::path::Path::new(path).is_absolute()
            || path.contains("..")
            || seen.contains(&path);
        if skip {
            continue;
        }
        if let Ok(file) = std::fs::read_to_string(root.join(path)) {
            text.push_str(&format!("## {path}\n\n{}\n\n", file.trim_end()));
            seen.push(path);
        }
    }
    text
}

/// What a session starts with: its `skill`, then the coding `standards` it works to.
pub fn instructions(skill: &str, standards: &str) -> String {
    format!("{skill}\n\n# The coding standards\n\n{standards}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_instructions_are_the_skill_then_the_standards() {
        assert_eq!(
            instructions("SKILL", "STD"),
            "SKILL\n\n# The coding standards\n\nSTD"
        );
    }

    #[test]
    fn the_standards_are_agents_md_then_the_files_it_points_to() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(
            read(root),
            "The repository has no `AGENTS.md`, so it names none.\n"
        );
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/RULES.md"), "rules text").unwrap();
        let agents = "- **Rules**: `docs/RULES.md`, and `docs/GONE.md`, `src/main.rs`, \
             `AGENTS.md`, `docs/RULES.md`.";
        std::fs::write(root.join("AGENTS.md"), format!("{agents}\n")).unwrap();
        assert_eq!(
            read(root),
            format!("## AGENTS.md\n\n{agents}\n\n## docs/RULES.md\n\nrules text\n\n")
        );
    }

    #[test]
    fn a_claude_md_is_read_for_pointers_when_there_is_no_agents_md() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("RULES.md"), "rules text").unwrap();
        std::fs::write(root.join("CLAUDE.md"), "Read `RULES.md`.\n").unwrap();
        assert!(read(root).ends_with("## RULES.md\n\nrules text\n\n"));
    }

    #[test]
    fn a_pointer_out_of_the_repository_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(dir.path().join("secret.md"), "secret").unwrap();
        let outside = dir.path().join("secret.md");
        std::fs::write(
            root.join("AGENTS.md"),
            format!("`../secret.md` `{}`\n", outside.display()),
        )
        .unwrap();
        assert!(!read(&root).contains("## ../secret.md") && !read(&root).contains("\n\nsecret\n"));
    }

    #[test]
    fn a_file_named_twice_is_read_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("RULES.md"), "rules text").unwrap();
        std::fs::write(root.join("AGENTS.md"), "`RULES.md` and again `RULES.md`\n").unwrap();
        assert_eq!(read(root).matches("rules text").count(), 1);
    }
}
