//! What a session read outside the directories it was given, by the tool calls in its transcript. It
//! is the second line behind what the harness refuses its own tools. A shell command is not among
//! them: the sandbox holds it, and its text does not tell a path it reads from any other word.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

/// The tools that read what is in no directory of the session, wherever they are pointed.
const ELSEWHERE: [&str; 3] = ["Skill", "WebFetch", "WebSearch"];

/// The tools that show what is in a file or a directory.
const READERS: [&str; 7] = [
    "Edit",
    "Glob",
    "Grep",
    "LSP",
    "NotebookEdit",
    "NotebookRead",
    "Read",
];

/// What a session was given.
pub struct Bounds<'a> {
    /// Where it started.
    pub dir: &'a Path,
    /// The other directories it may read with any tool.
    pub given: Vec<PathBuf>,
    pub home: Option<PathBuf>,
}

/// Each read of the stream `raw` that went outside `bounds`, as the tool and what it read. A call that
/// failed or was refused read nothing.
pub fn reads(raw: &str, bounds: &Bounds) -> Vec<String> {
    let events: Vec<Value> = raw
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let blocks = || {
        events
            .iter()
            .filter_map(|event| event["message"]["content"].as_array())
            .flatten()
    };
    let results: HashMap<&str, &Value> = blocks()
        .filter(|block| block["type"] == "tool_result")
        .filter_map(|block| Some((block["tool_use_id"].as_str()?, block)))
        .collect();
    let mut found = Vec::new();
    for call in blocks().filter(|block| block["type"] == "tool_use") {
        let tool = call["name"].as_str().unwrap_or_default();
        let input = &call["input"];
        let result = call["id"].as_str().and_then(|id| results.get(id).copied());
        let failed = result.is_some_and(|result| result["is_error"] == true);
        if failed {
            continue;
        } else if ELSEWHERE.contains(&tool) || tool.starts_with("mcp__") {
            found.push(format!("{tool}: {input}"));
        } else if READERS.contains(&tool) {
            let read = file_reads(tool, input, bounds);
            found.extend(read.map(|path| format!("{tool}: {}", path.display())));
        }
    }
    found
}

fn file_reads<'a>(
    tool: &str,
    input: &'a Value,
    bounds: &'a Bounds,
) -> impl Iterator<Item = PathBuf> + 'a {
    let base = input["path"].as_str().unwrap_or_default();
    // The part of a pattern before its first wildcard is a directory it looks in.
    let pattern = (tool == "Glob")
        .then(|| input["pattern"].as_str())
        .flatten()
        .map(|pattern| {
            let fixed = pattern.split(['*', '?', '[', '{']).next();
            Path::new(base).join(fixed.unwrap_or_default())
        });
    ["file_path", "filePath", "notebook_path", "path"]
        .iter()
        .filter_map(|key| input[key].as_str().map(PathBuf::from))
        .chain(pattern)
        .map(|path| resolved(&home_expanded(&path.to_string_lossy(), bounds), bounds.dir))
        .filter(|path| !within(path, &bounds.given) && !path.starts_with(real(bounds.dir)))
}

fn home_expanded(path: &str, bounds: &Bounds) -> PathBuf {
    match (path.strip_prefix('~'), &bounds.home) {
        (Some(""), Some(home)) => home.clone(),
        (Some(rest), Some(home)) if rest.starts_with('/') => home.join(&rest[1..]),
        (Some(_) | None, _) => PathBuf::from(path),
    }
}

fn within(path: &Path, dirs: &[PathBuf]) -> bool {
    dirs.iter().any(|dir| path.starts_with(real(dir)))
}

/// `path` with its links followed, as it is when it cannot be.
fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Where `path` leads from `cwd`, links followed. Of one that is not there, as far as it is.
fn resolved(path: &Path, cwd: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in cwd.join(path).components() {
        match part {
            Component::ParentDir => {
                plain = real(&plain);
                plain.pop();
            }
            Component::CurDir => {}
            Component::Normal(_) | Component::RootDir | Component::Prefix(_) => plain.push(part),
        }
    }
    let there = plain.ancestors().find(|dir| dir.exists());
    let Some(there) = there else { return plain };
    match plain.strip_prefix(there) {
        // Joining nothing would end the path in a slash.
        Ok(rest) if rest.as_os_str().is_empty() => real(there),
        Ok(rest) => real(there).join(rest),
        Err(_) => plain,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A machine with a session's directory `case`, its temporary directory `scratch`, and `home`
    /// with a skill in it.
    struct Machine {
        tmp: tempfile::TempDir,
    }

    impl Machine {
        fn new() -> Machine {
            let tmp = tempfile::tempdir().unwrap();
            for file in ["case/src/a.rs", "scratch/out", "home/skills/s.md"] {
                let file = tmp.path().join(file);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, "").unwrap();
            }
            Machine { tmp }
        }

        /// How many reads outside there are in a session that made the calls in `text`, one event a
        /// line, with `$M` for the machine's directory.
        fn count(&self, text: &str) -> usize {
            let at = |name: &str| self.tmp.path().join(name);
            let bounds = Bounds {
                dir: &at("case"),
                given: vec![at("scratch")],
                home: Some(at("home")),
            };
            let text = text.replace("$M", &self.tmp.path().to_string_lossy());
            reads(&text, &bounds).len()
        }
    }

    /// The two events of one call and its result.
    fn called(tool: &str, input: Value, failed: bool, said: &str) -> String {
        let call = json!({ "type": "assistant", "message": { "content": [
            { "type": "tool_use", "id": "t", "name": tool, "input": input } ] } });
        let result = json!({ "type": "user", "message": { "content": [
            { "type": "tool_result", "tool_use_id": "t", "is_error": failed, "content": said } ] } });
        format!("{call}\n{result}\n")
    }

    #[test]
    fn a_file_tool_reads_outside_only_when_it_leaves_what_was_given_and_was_not_refused() {
        let machine = Machine::new();
        let count = |tool: &str, input: Value| machine.count(&called(tool, input, false, "x"));
        for (tool, input) in [
            ("Read", json!({ "file_path": "$M/case/src/a.rs" })),
            ("Read", json!({ "file_path": "$M/scratch/out" })),
            ("Read", json!({ "file_path": "src/../src/a.rs" })),
            ("Grep", json!({ "pattern": "/etc/passwd" })),
            ("Glob", json!({ "pattern": "**/*.rs" })),
            ("Glob", json!({ "pattern": "*.rs", "path": "$M/case/src" })),
            ("Write", json!({ "file_path": "$M/home/plan.md" })),
            (
                "Bash",
                json!({ "command": "cd /; rm -rf $d; grep -n '//' ~/x" }),
            ),
        ] {
            assert_eq!(count(tool, input.clone()), 0, "{tool} {input}");
        }
        for (tool, input) in [
            ("Read", json!({ "file_path": "$M/home/skills/s.md" })),
            ("Read", json!({ "file_path": "~/skills/s.md" })),
            ("Read", json!({ "file_path": "../home/skills/s.md" })),
            ("Read", json!({ "file_path": "/etc/hosts" })),
            ("Grep", json!({ "pattern": "a", "path": "$M/home" })),
            ("Glob", json!({ "pattern": "$M/home/**/*.md" })),
            ("Skill", json!({ "skill": "ns-setup" })),
            ("WebFetch", json!({ "url": "https://example.net" })),
            ("mcp__files__read", json!({ "name": "a" })),
        ] {
            assert_eq!(count(tool, input.clone()), 1, "{tool} {input}");
            let refused = called(tool, input.clone(), true, "denied");
            assert_eq!(machine.count(&refused), 0, "{tool} {input}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_directory_leads_where_it_points() {
        let machine = Machine::new();
        let at = |name: &str| machine.tmp.path().join(name);
        std::os::unix::fs::symlink(at("home/skills"), at("case/link")).unwrap();
        let read = json!({ "file_path": "$M/case/link/s.md" });
        assert_eq!(machine.count(&called("Read", read, false, "x")), 1);
    }
}
