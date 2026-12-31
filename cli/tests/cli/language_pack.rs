//! These run the real cargo and clippy, on crates with no dependencies.

use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};

use crate::common::{git, output_wait, script, wait_until, Repo};
use crate::init::{framework_cmd, framework_command};

struct Ran {
    ok: bool,
    report: serde_json::Value,
    said: String,
}

fn init(repo: &Repo, args: &[&str]) -> Ran {
    let out = framework_cmd(repo).args(args).output().unwrap();
    Ran {
        ok: out.status.success(),
        report: serde_json::from_slice(&out.stdout).unwrap_or_default(),
        said: String::from_utf8(out.stderr).unwrap(),
    }
}

fn files_commit(repo: &Repo, files: &[(&str, &str)]) {
    for (file, text) in files.iter().chain(&[(".gitignore", "target/\n")]) {
        let path = repo.path.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    git(&repo.path, &["add", "."]);
    git(&repo.path, &["commit", "-q", "-m", "code"]);
}

fn read(repo: &Repo, file: &str) -> String {
    std::fs::read_to_string(repo.path.join(file)).unwrap()
}

fn package(name: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n")
}

fn clippy(repo: &Repo, dir: &str) -> (bool, String) {
    let out = Command::new("cargo")
        .args(["clippy", "--workspace", "--all-targets"])
        .args(["--", "-D", "warnings"])
        .current_dir(repo.path.join(dir))
        .output()
        .unwrap();
    (out.status.success(), String::from_utf8(out.stderr).unwrap())
}

fn status(repo: &Repo) -> String {
    git(&repo.path, &["status", "--porcelain", "-uall"])
}

/// The lib is compiled twice, once for its tests, so clippy reports the slice twice.
const BREAKS_TWO: &str = "/// Cuts.
#[must_use]
pub fn cut(text: &str) -> &str {
    &text[1..]
}

pub fn id(text: &str) -> &str {
    text
}

#[cfg(test)]
mod tests {
    #[test]
    fn it_cuts() {
        let parts = [Some(super::cut(\"ab\"))];
        assert_eq!(parts[0].unwrap(), \"b\");
        assert_eq!(super::id(\"a\"), \"a\");
    }
}
";

const EXEMPTIONS: &str = "allow-unwrap-in-tests = true
allow-expect-in-tests = true
allow-panic-in-tests = true
allow-dbg-in-tests = true
allow-indexing-slicing-in-tests = true
";

#[test]
fn a_single_crate_gets_the_lints_with_those_it_breaks_off_and_a_second_run_changes_nothing() {
    let repo = Repo::bare();
    let before = format!("# Mine\n{}\n[dependencies] # none\n", package("one"));
    files_commit(
        &repo,
        &[("Cargo.toml", &before), ("src/lib.rs", BREAKS_TWO)],
    );
    let ran = init(&repo, &["--language-pack", "rust=."]);
    assert!(ran.ok, "{}", ran.said);
    assert_eq!(
        read(&repo, "Cargo.toml"),
        format!(
            "{before}
[lints.clippy]
pedantic = {{ level = \"warn\", priority = -1 }}
must_use_candidate = \"allow\"  # 1 finding
# Only about speed, and clippy's fix drops an error unseen
format_collect = \"allow\"
format_push_string = \"allow\"
# Can crash
indexing_slicing = \"warn\"
string_slice = \"allow\"  # 1 finding
unwrap_used = \"warn\"
expect_used = \"warn\"
panic = \"warn\"
arithmetic_side_effects = \"warn\"
# Hides an error or a missed case
let_underscore_must_use = \"warn\"
unused_result_ok = \"warn\"
map_err_ignore = \"warn\"
wildcard_enum_match_arm = \"warn\"
# Unfinished or unexplained
todo = \"warn\"
unimplemented = \"warn\"
dbg_macro = \"warn\"
undocumented_unsafe_blocks = \"warn\"
allow_attributes = \"warn\"
allow_attributes_without_reason = \"warn\"

[profile.release]
overflow-checks = true
"
        )
    );
    assert_eq!(read(&repo, "clippy.toml"), EXEMPTIONS);
    assert_eq!(
        ran.report["language_packs"],
        serde_json::json!([{
            "language": "rust",
            "directory": ".",
            "lints_off": { "must_use_candidate": 1, "string_slice": 1 },
            "settings_kept": [],
            "left_alone": [],
        }])
    );
    let written = ran.report["files_written"].as_array().unwrap();
    for file in ["Cargo.toml", "clippy.toml"] {
        assert!(written.iter().any(|w| w == file), "{written:?}");
    }
    for says in [
        "must_use_candidate (1), string_slice (1). To turn one on, fix what it finds and set it from \"allow\" to \"warn\"",
        "a release build now panics when integer math overflows",
        "no `rust-toolchain.toml` pins a version of Rust",
        "must run clippy on every member and make warnings errors, with `-- -D warnings`",
    ] {
        assert!(ran.said.contains(says), "{says}: {}", ran.said);
    }
    assert!(!repo.path.join("Cargo.lock").exists());

    let (ok, said) = clippy(&repo, ".");
    assert!(ok, "{said}");
    std::fs::write(
        repo.path.join("src/lib.rs"),
        "pub fn later() {
    std::fs::remove_file(\"a\").ok();
    todo!()
}
",
    )
    .unwrap();
    let (ok, said) = clippy(&repo, ".");
    assert!(!ok, "{said}");
    for finds in [
        "ignoring a result with `.ok()`",
        "`todo` should not be present",
    ] {
        assert!(said.contains(finds), "{finds}: {said}");
    }

    git(&repo.path, &["add", "."]);
    let again = init(&repo, &["--language-pack", "rust=."]);
    assert!(again.ok, "{}", again.said);
    assert_eq!(again.report["files_written"], serde_json::json!([]));
    assert_eq!(git(&repo.path, &["diff", "--name-only"]), "");
    assert!(!again.said.contains("now panics"), "{}", again.said);
}

#[test]
fn each_member_of_a_workspace_takes_the_lints_and_one_with_its_own_is_left_alone() {
    let repo = Repo::bare();
    let own = format!("{}\n[lints.rust]\nunused = \"warn\"\n", package("own"));
    files_commit(
        &repo,
        &[
            (
                "cli/Cargo.toml",
                "[workspace]\nmembers = [\"a\", \"b\", \"own\"]\nresolver = \"2\"\n",
            ),
            ("cli/a/Cargo.toml", &package("a")),
            ("cli/a/src/lib.rs", BREAKS_TWO),
            ("cli/b/Cargo.toml", &package("b")),
            ("cli/b/src/lib.rs", "pub mod inner {}\n"),
            ("cli/own/Cargo.toml", &own),
            ("cli/own/src/lib.rs", BREAKS_TWO),
        ],
    );
    let ran = init(&repo, &["--language-pack", "rust=cli"]);
    assert!(ran.ok, "{}", ran.said);
    assert!(read(&repo, "cli/Cargo.toml").contains(
        "resolver = \"2\"\n\n[workspace.lints.clippy]\npedantic = { level = \"warn\", priority = -1 }\nmust_use_candidate = \"allow\"  # 1 finding\n"
    ));
    for name in ["a", "b"] {
        assert_eq!(
            read(&repo, &format!("cli/{name}/Cargo.toml")),
            format!("{}\n[lints]\nworkspace = true\n", package(name))
        );
    }
    assert_eq!(read(&repo, "cli/own/Cargo.toml"), own);
    assert_eq!(
        ran.report["language_packs"][0]["left_alone"],
        serde_json::json!(["cli/own/Cargo.toml"])
    );
    assert!(
        ran.said.contains("cli/own/Cargo.toml was left alone"),
        "{}",
        ran.said
    );
    let (ok, said) = clippy(&repo, "cli");
    assert!(ok, "{said}");

    let refused = init(&repo, &["--language-pack", "rust=cli/a"]);
    assert!(!refused.ok);
    assert!(
        refused.said.contains("use `--language-pack rust=cli`"),
        "{}",
        refused.said
    );
}

#[test]
fn settings_that_are_there_are_kept_and_those_that_differ_are_named() {
    let repo = Repo::bare();
    let manifest = format!(
        "{}
[profile.release]
overflow-checks = false # it is slow

# As the team agreed.
[lints.clippy]
pedantic = \"warn\"
must_use_candidate = {{ level = \"allow\", priority = 1 }} # noise
unwrap_used = {{ level = \"deny\", priority = 1 }}
",
        package("kept")
    );
    let shared = "# For every crate.\nallow-dbg-in-tests = false\n";
    files_commit(
        &repo,
        &[
            ("clippy.toml", shared),
            ("cli/Cargo.toml", &manifest),
            (
                "cli/src/lib.rs",
                &format!("#![deny(warnings)]\n{BREAKS_TWO}"),
            ),
        ],
    );
    let ran = init(&repo, &["--language-pack", "rust=cli"]);
    assert!(ran.ok, "{}", ran.said);
    let now = read(&repo, "cli/Cargo.toml");
    assert!(now.starts_with(&manifest), "{now}");
    assert!(
        now.contains("string_slice = { level = \"allow\", priority = 1 }  # 1 finding\n"),
        "{now}"
    );
    assert!(!repo.path.join("cli/clippy.toml").exists());
    let exemptions = read(&repo, "clippy.toml");
    assert!(exemptions.starts_with(shared), "{exemptions}");
    assert!(exemptions.contains("allow-unwrap-in-tests = true\n"));
    let pack = &ran.report["language_packs"][0];
    assert_eq!(pack["lints_off"], serde_json::json!({ "string_slice": 1 }));
    assert_eq!(
        pack["settings_kept"],
        serde_json::json!([
            { "file": "cli/Cargo.toml", "setting": "unwrap_used", "value": "deny", "pack_value": "warn" },
            { "file": "cli/Cargo.toml", "setting": "overflow-checks", "value": "false", "pack_value": "true" },
            { "file": "clippy.toml", "setting": "allow-dbg-in-tests", "value": "false", "pack_value": "true" },
        ])
    );
    assert!(
        ran.said
            .contains("`unwrap_used` is deny and not warn in cli/Cargo.toml"),
        "{}",
        ran.said
    );
    let (ok, said) = clippy(&repo, "cli");
    assert!(ok, "{said}");
}

#[test]
fn the_lints_whose_fix_the_pack_forbids_are_off_with_no_count_unless_the_repository_set_them() {
    let code = "/// Lists.
#[must_use]
pub fn list(names: &[&str]) -> String {
    let mut text: String = names.iter().map(|name| format!(\"{name},\")).collect();
    text.push_str(&format!(\"{} in all\", names.len()));
    text
}
";
    let repo = Repo::bare();
    let own = format!(
        "{}\n[lints.clippy]\nformat_push_string = \"warn\" # we want it\n",
        package("own")
    );
    files_commit(
        &repo,
        &[
            ("none/Cargo.toml", &package("none")),
            ("none/src/lib.rs", code),
            ("own/Cargo.toml", &own),
            ("own/src/lib.rs", "pub mod inner {}\n"),
        ],
    );
    let ran = init(
        &repo,
        &[
            "--language-pack",
            "rust=none",
            "--language-pack",
            "rust=own",
        ],
    );
    assert!(ran.ok, "{}", ran.said);
    let packs = &ran.report["language_packs"];
    assert_eq!(packs[0]["lints_off"], serde_json::json!({}));
    assert_eq!(packs[0]["settings_kept"], serde_json::json!([]));
    let now = read(&repo, "none/Cargo.toml");
    assert!(
        now.contains("\nformat_collect = \"allow\"\nformat_push_string = \"allow\"\n"),
        "{now}"
    );
    let (ok, said) = clippy(&repo, "none");
    assert!(ok, "{said}");

    let now = read(&repo, "own/Cargo.toml");
    assert!(
        now.starts_with(&own) && now.contains("\nformat_collect = \"allow\"\n"),
        "{now}"
    );
    assert_eq!(
        packs[1]["settings_kept"],
        serde_json::json!([
            { "file": "own/Cargo.toml", "setting": "format_push_string", "value": "warn", "pack_value": "allow" },
        ])
    );
}

#[test]
fn code_clippy_cannot_run_on_changes_no_file_and_says_why() {
    let repo = Repo::bare();
    files_commit(
        &repo,
        &[
            ("Cargo.toml", &package("broken")),
            ("src/lib.rs", "pub fn f() -> u8 {\n    \"text\"\n}\n"),
        ],
    );
    let ran = init(&repo, &["--language-pack", "rust=."]);
    assert!(!ran.ok);
    assert!(
        ran.said.contains("Nothing was changed")
            && ran.said.contains("mismatched types")
            && ran.said.contains("--clippy-args '.=<arguments>'"),
        "{}",
        ran.said
    );
    assert_eq!(status(&repo), "");
}

#[test]
fn with_no_terminal_and_no_flag_the_flag_is_named_until_the_pack_is_there() {
    let repo = Repo::bare();
    files_commit(
        &repo,
        &[
            ("cli/Cargo.toml", &package("one")),
            ("cli/src/lib.rs", "pub mod inner {}\n"),
            ("template/Cargo.toml", "[package]\n"),
        ],
    );
    let ran = init(&repo, &[]);
    assert!(ran.ok, "{}", ran.said);
    assert!(
        ran.said.contains("with `--language-pack rust=cli`"),
        "{}",
        ran.said
    );
    assert!(
        ran.said
            .contains("not offered for `template`: cargo cannot read it"),
        "{}",
        ran.said
    );
    assert_eq!(ran.report["language_packs"], serde_json::json!([]));
    assert!(!status(&repo).contains("cli/"), "{}", status(&repo));

    assert!(init(&repo, &["--language-pack", "rust=cli"]).ok);
    let after = init(&repo, &[]);
    assert!(
        after.ok && !after.said.contains("--language-pack"),
        "{}",
        after.said
    );
}

#[test]
fn the_arguments_of_clippy_can_differ_by_crate_and_must_reach_each_one() {
    let repo = Repo::bare();
    let gated = |name: &str| {
        format!(
            "{}\n[features]\ndefault = [\"stop\"]\nstop = []\ngo = []\n",
            package(name)
        )
    };
    let code = |feature: &str| {
        format!(
            "#[cfg(not(feature = \"{feature}\"))]\ncompile_error!(\"needs other arguments\");\n{BREAKS_TWO}"
        )
    };
    files_commit(
        &repo,
        &[
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"a\", \"b\"]\nresolver = \"2\"\n",
            ),
            ("a/Cargo.toml", &package("a")),
            ("a/src/lib.rs", BREAKS_TWO),
            ("b/Cargo.toml", &gated("b")),
            ("b/src/lib.rs", &code("go")),
        ],
    );
    let pack = ["--language-pack", "rust=."];
    let one = [&pack[..], &["--clippy-args", ".=-p a"]].concat();
    let ran = init(&repo, &one);
    assert!(!ran.ok);
    assert!(
        ran.said.contains("clippy did not look at b/Cargo.toml"),
        "{}",
        ran.said
    );
    assert_eq!(status(&repo), "");
    let both = [&one[..], &["--clippy-args", ".=-p b --lib --features 'go'"]].concat();
    let ran = init(&repo, &both);
    assert!(ran.ok, "{}", ran.said);
    assert_eq!(
        ran.report["language_packs"][0]["lints_off"],
        serde_json::json!({ "must_use_candidate": 2, "string_slice": 2 })
    );
}

#[test]
fn a_flag_that_cannot_be_followed_changes_nothing() {
    let repo = Repo::bare();
    files_commit(
        &repo,
        &[
            ("Cargo.toml", &package("one")),
            ("src/lib.rs", "pub mod inner {}\n"),
            ("docs/a.md", ""),
        ],
    );
    let pack = "--language-pack";
    let args = "--clippy-args";
    for (flags, says) in [
        (&[pack, "rust=gone"][..], "no directory gone"),
        (&[pack, "rust=.."], ".. is not in the repository"),
        (&[pack, "rust=docs"], "use `--language-pack rust=.`"),
        (&[args, ".=--lib"], "add `--language-pack rust=.`"),
        (
            &[pack, "rust=.", args, ".=--lib -- -D x"],
            "cannot hold `--`",
        ),
        (
            &[pack, "rust=.", args, ".=--lib --fix"],
            "cannot hold `--fix`",
        ),
        (
            &[pack, "rust=.", args, ".=--lib; ls"],
            "something else than arguments",
        ),
    ] {
        let ran = init(&repo, flags);
        assert!(!ran.ok, "{flags:?}");
        assert!(ran.said.contains(says), "{flags:?}: {}", ran.said);
        assert_eq!(status(&repo), "", "{flags:?}");
    }
}

#[test]
fn a_member_added_later_takes_the_lints_and_is_said_not_to_be_counted() {
    let repo = Repo::bare();
    files_commit(
        &repo,
        &[
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"2\"\n",
            ),
            ("crates/a/Cargo.toml", &package("a")),
            ("crates/a/src/lib.rs", "pub mod inner {}\n"),
        ],
    );
    assert!(init(&repo, &["--language-pack", "rust=."]).ok);
    files_commit(
        &repo,
        &[
            ("crates/b/Cargo.toml", &package("b")),
            ("crates/b/src/lib.rs", BREAKS_TWO),
        ],
    );
    let ran = init(&repo, &["--language-pack", "rust=."]);
    assert!(ran.ok, "{}", ran.said);
    assert_eq!(
        git(&repo.path, &["diff", "--name-only"]),
        "crates/b/Cargo.toml\n"
    );
    assert!(
        ran.said.contains("crates/b/Cargo.toml now also take")
            && ran.said.contains("which ns did not count"),
        "{}",
        ran.said
    );
}

#[test]
fn a_lint_the_repository_set_with_hyphens_keeps_its_line() {
    let repo = Repo::bare();
    let own = "[lints.clippy]\nmust-use-candidate = \"allow\"\nstring-slice = \"allow\"\n";
    let manifest = format!("{}\n{own}", package("one"));
    files_commit(
        &repo,
        &[("Cargo.toml", &manifest), ("src/lib.rs", BREAKS_TWO)],
    );
    let ran = init(&repo, &["--language-pack", "rust=."]);
    assert!(ran.ok, "{}", ran.said);
    let now = read(&repo, "Cargo.toml");
    assert!(
        now.starts_with(&manifest) && !now.contains("_candidate") && !now.contains("string_slice"),
        "{now}"
    );
    assert_eq!(
        ran.report["language_packs"][0]["lints_off"],
        serde_json::json!({})
    );
    let (ok, said) = clippy(&repo, ".");
    assert!(ok, "{said}");
}

#[test]
fn a_vendored_crate_is_offered_no_pack_but_one_that_is_named_gets_it() {
    let repo = Repo::bare();
    files_commit(
        &repo,
        &[
            ("app/Cargo.toml", &package("app")),
            ("app/src/lib.rs", "pub mod inner {}\n"),
            ("vendor/small/Cargo.toml", &package("small")),
            ("vendor/small/.cargo-checksum.json", "{\"files\":{}}"),
            ("vendor/small/src/lib.rs", "pub mod inner {}\n"),
        ],
    );
    let ran = init(&repo, &[]);
    assert!(ran.ok, "{}", ran.said);
    assert!(
        ran.said.contains("--language-pack rust=app") && !ran.said.contains("vendor"),
        "{}",
        ran.said
    );
    let named = init(&repo, &["--language-pack", "rust=vendor/small"]);
    assert!(named.ok, "{}", named.said);
    assert!(read(&repo, "vendor/small/Cargo.toml").contains("[lints.clippy]"));
}

#[test]
fn a_file_that_cannot_be_written_is_the_only_one_the_output_blames() {
    let repo = Repo::bare();
    files_commit(
        &repo,
        &[
            ("Cargo.toml", &package("one")),
            ("clippy.toml", "# Mine.\n"),
            ("src/lib.rs", "pub mod inner {}\n"),
        ],
    );
    let read_only = Command::new("chmod")
        .arg("a-w")
        .arg(repo.path.join("clippy.toml"))
        .status()
        .unwrap();
    assert!(read_only.success());
    let ran = init(&repo, &["--language-pack", "rust=."]);
    assert!(!ran.ok);
    assert!(
        ran.said.contains("cannot write clippy.toml") && !ran.said.contains("cannot undo"),
        "{}",
        ran.said
    );
    assert_eq!(git(&repo.path, &["diff", "--name-only"]), "");
}

fn interrupt(ns: &Child) {
    let sent = Command::new("kill")
        .args(["-INT", &ns.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
}

/// A build script that says who it is in `file` and then never ends.
fn hangs(file: &Path) -> String {
    format!(
        "fn main() {{
    std::fs::write({file:?}, std::process::id().to_string()).unwrap();
    loop {{
        std::thread::park();
    }}
}}
"
    )
}

#[test]
fn an_interrupt_ends_clippy_and_leaves_nothing_behind() {
    let lock = "version = 3\n\n[[package]]\nname = \"slow\"\nversion = \"0.0.9\"\n";
    for committed in [None, Some(lock)] {
        let repo = Repo::bare();
        let started = repo.path.parent().unwrap().join("started");
        let (slow, build) = (package("slow"), hangs(&started));
        let mut files = vec![
            ("fast/Cargo.toml", package("fast")),
            ("fast/src/lib.rs", "pub mod inner {}\n".to_string()),
            ("slow/Cargo.toml", slow),
            ("slow/build.rs", build),
            ("slow/src/lib.rs", "pub mod inner {}\n".to_string()),
        ];
        files.extend(committed.map(|text| ("slow/Cargo.lock", text.to_string())));
        let files: Vec<(&str, &str)> = files.iter().map(|(f, t)| (*f, t.as_str())).collect();
        files_commit(&repo, &files);
        let temporary = repo.path.parent().unwrap().join("temporary");
        std::fs::create_dir(&temporary).unwrap();
        let mut ns = framework_command(&repo)
            // The first one ends well, so the signals are caught a second time.
            .args(["--language-pack", "rust=fast"])
            .args(["--language-pack", "rust=slow"])
            .env("TMPDIR", &temporary)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = || {
            std::fs::read_to_string(&started)
                .ok()
                .filter(|pid| !pid.is_empty())
        };
        wait_until(&mut [&mut ns], "the build script ran", || pid().is_some());
        let now = std::fs::read_to_string(repo.path.join("slow/Cargo.lock")).unwrap();
        assert_ne!(Some(now.as_str()), committed);
        interrupt(&ns);
        let out = output_wait(ns);
        let said = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(1), "{said}");
        assert!(
            said.contains("Nothing was changed: it was interrupted")
                && !said.contains("--clippy-args"),
            "{said}"
        );
        assert_eq!(status(&repo), "");
        assert_eq!(std::fs::read_dir(&temporary).unwrap().count(), 0);
        // Whoever takes over an orphan may take a while to reap it.
        let ended = Command::new("sh")
            .args([
                "-c",
                "while grep -qs '^State:[[:space:]]*[^ZX]' /proc/$0/status; do sleep 0.05; done",
            ])
            .arg(pid().unwrap())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        assert!(output_wait(ended).status.success());
    }
}

#[test]
fn after_clippy_has_run_an_interrupt_ends_ns_as_before() {
    let repo = Repo::bare();
    files_commit(
        &repo,
        &[
            ("Cargo.toml", &package("one")),
            ("src/lib.rs", "pub mod inner {}\n"),
        ],
    );
    let beside = repo.path.parent().unwrap();
    let (bin, there) = (beside.join("bin"), beside.join("waits"));
    let mut command = framework_command(&repo);
    let path = std::env::var_os("PATH").unwrap();
    let git = std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|file| file.is_file())
        .unwrap();
    // The first `git` after clippy waits until it is told to go on.
    script(
        &bin,
        "git",
        &format!(
            "if [ -d target ] && mkdir '{there}.once' 2>/dev/null; then touch '{there}'; while [ -e '{there}' ]; do sleep 0.05; done; fi\nexec '{git}' \"$@\"",
            there = there.display(),
            git = git.display()
        ),
    );
    let mut ns = command
        .args(["--language-pack", "rust=."])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wait_until(&mut [&mut ns], "ns went on after clippy", || there.exists());
    interrupt(&ns);
    std::fs::remove_file(&there).unwrap();
    let out = output_wait(ns);
    let said = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.signal(), Some(2), "{said}");
}

#[test]
fn the_command_a_move_prints_adds_the_lints_and_the_next_move_lists_nothing() {
    let repo = Repo::bare();
    files_commit(
        &repo,
        &[
            (
                "it's my cli/Cargo.toml",
                "[workspace]\nmembers = [\"a\", \"own\"]\nresolver = \"2\"\n",
            ),
            ("it's my cli/a/Cargo.toml", &package("a")),
            ("it's my cli/a/src/lib.rs", "pub mod inner {}\n"),
            ("it's my cli/own/Cargo.toml", &package("own")),
            ("it's my cli/own/src/lib.rs", "pub mod inner {}\n"),
        ],
    );
    let main = "it's my cli/Cargo.toml";
    assert!(init(&repo, &["--language-pack", "rust=it's my cli"]).ok);
    let lacks = read(&repo, main).replace("dbg_macro = \"warn\"\n", "");
    let (_, lints) = lacks.split_once("[workspace.lints.clippy]\n").unwrap();
    let (lints, _) = lints.split_once("\n[profile.release]").unwrap();
    let own = format!("{}\n[lints.clippy]\n{lints}", package("own"));
    files_commit(
        &repo,
        &[(main, &lacks), ("it's my cli/own/Cargo.toml", &own)],
    );
    let ns = framework_command(&repo);
    let bin = Path::new(ns.get_program()).parent().unwrap().to_path_buf();
    let (_, path) = ns.get_envs().find(|(name, _)| *name == "PATH").unwrap();
    let path = format!("{}:{}", bin.display(), path.unwrap().to_str().unwrap());
    let run = |script: &str| {
        let out = Command::new("sh")
            .args(["-c", script])
            .env("PATH", &path)
            .current_dir(&repo.path)
            .output()
            .unwrap();
        let said = String::from_utf8(out.stderr).unwrap();
        assert!(out.status.success(), "{script}: {said}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        (report["language_pack_lints_lacking"].clone(), said)
    };
    let (listed, said) = run("ns pin set");
    assert_eq!(
        listed,
        serde_json::json!([{
            "language": "rust",
            "directory": "it's my cli",
            "lints": ["dbg_macro"],
        }])
    );
    let (_, command) = said.split_once("To add them, run `").unwrap();
    let (command, _) = command.split_once('`').unwrap();
    run(command);
    assert_eq!(read(&repo, "it's my cli/own/Cargo.toml"), own);
    let (listed, said) = run("ns pin set");
    assert_eq!(listed, serde_json::json!([]), "{said}");
}
