use anyhow::{Context, Result};
use clap::Args as ClapArgs;
use serde_json::json;

use crate::checks::COMMAND_FILE;
use crate::layer::{self, Layer, Recorded};
use crate::{forge, labels, manifest, settings, skill, status, supervise, sync, vcs};

/// The check that fails a change request which closes no unit.
const CLOSES_UNIT: &str = include_str!("../../../.github/workflows/closes-unit.yml");
pub(crate) const CLOSES_UNIT_PATH: &str = ".github/workflows/closes-unit.yml";
/// The check that fails a change request whose title is not a Conventional Commit.
const PR_TITLE: &str = include_str!("../../../.github/workflows/pr-title.yml");
const PR_TITLE_PATH: &str = ".github/workflows/pr-title.yml";
/// The workflows of the factory: path from the repository root, and text.
const WORKFLOWS: [(&str, &str); 2] = [(CLOSES_UNIT_PATH, CLOSES_UNIT), (PR_TITLE_PATH, PR_TITLE)];
/// The name the workflow's check reports, which the branch protection must require.
pub(crate) const CLOSES_UNIT_CHECK: &str = "Closes a unit";

/// The pages of `docs/agents/` in the framework: path from the repository root, and text. Each is
/// a fixed template for a person to fill in.
const FRAMEWORK_PAGES: [(&str, &str); 3] = [
    (
        "docs/agents/stack.md",
        "# Stack\n\nWhat the repository is built with. Read by `ns-triage` and `ns-design-doc`.\n\nReplace this with the languages, frameworks and tools the repository uses.\n",
    ),
    (
        "docs/agents/how-to-run.md",
        "# How to run\n\nHow to run and verify the repository. Read by `ns-verify`.\n\nThe checks are in `.nightshift/check`.\n\nReplace this with how to start the app and use it the way a user would.\n",
    ),
    (
        crate::states::review_page::PATH,
        "# Review\n\nWhat review reads hardest and leaves out. Read by `ns-review`.\n\n## Where review looks hardest\n\n<!-- Paths or kinds of change that need the closest read, and why. -->\n\n## What to leave out\n\n<!-- Kinds of finding the repository does not want, such as style a linter already owns. -->\n",
    ),
];

/// The page the factory adds, for its labels.
const FACTORY_PAGES: [(&str, &str); 1] = [(
    "docs/agents/labels.md",
    "# Labels\n\nWhat the repository's labels mean. Read by `ns-triage` and `ns-idea-to-units`.\n\nReplace this with the labels the repository uses and when each applies.\n",
)];

/// Writes each of `files`, a path from the repository root and its text, that is missing, and
/// returns how many it wrote. An existing file is the repository's and is left alone.
fn files_write(root: &std::path::Path, files: &[(&str, &str)]) -> Result<usize> {
    let mut written = 0;
    for (rel, text) in files {
        let path = root.join(rel);
        if path.symlink_metadata().is_ok() {
            continue;
        }
        std::fs::create_dir_all(path.parent().context("a file has no directory")?)?;
        std::fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))?;
        written += 1;
    }
    Ok(written)
}

#[derive(ClapArgs)]
pub struct Args {
    /// The command that runs the repository's checks, written to `.nightshift/check` without asking.
    #[arg(long, value_name = "COMMAND")]
    check: Option<String>,
    /// Also set up the factory, which takes a unit from the forge to a merged change: its labels,
    /// workflows, hooks and settings. A repository with only the framework gets what is missing.
    #[arg(long)]
    factory: bool,
}

/// The layer to set the repository up with. `--factory` adds the factory; without it the
/// repository keeps the layer it has, so running `ns init` again never takes the factory away.
fn layer_choose(recorded: Recorded, factory: bool) -> Result<Layer> {
    match recorded {
        _ if factory => Ok(Layer::Factory),
        Recorded::NotSetUp => Ok(Layer::Framework),
        Recorded::Named(layer) => Ok(layer),
        Recorded::Unnamed => anyhow::bail!(
            "nightshift.toml names no layer, so an ns from before the layers wrote it; run `ns init --factory` to keep the factory, or add `layer = \"framework\"` above its first table and run `ns init` again. Nothing was changed"
        ),
    }
}

/// Sets the repository up with the framework, and with the factory too when `--factory` asks for it
/// or the repository has it. Run again, it changes only what is missing.
///
/// The framework pins the repository to this `ns` in `.nightshift/nightshift.toml`, which also
/// records the layer, the harnesses and every setting the layer reads with its default. It writes
/// the skills and the hook that keeps them current, `.nightshift/check` (given by `--check`, or
/// else proposed from what the repository holds and confirmed by the user), `AGENTS.md` and
/// `CLAUDE.md` when the repository has neither, a pointer to the coding standards, and the pages of
/// `docs/agents/`. It never asks the forge for anything, so it needs none.
///
/// The factory adds its page and workflows, the hooks that hold a session that supervises `ns` to
/// the rules of `ns-supervise` (unless `[supervise] hooks` turns that off), and the labels the
/// forge lacks.
pub fn run(args: Args) -> Result<()> {
    let root = vcs::get().workspace_find(&std::env::current_dir()?)?;
    let layer = layer_choose(layer::read(&root)?, args.factory)?;
    check_write(&root, args.check, &mut prompt_terminal)?;
    // Before the layer is saved: a forge that refuses leaves the repository with the layer it had,
    // so plain `ns init` still works.
    let ensured = match layer {
        Layer::Framework => labels::Ensured::default(),
        Layer::Factory => labels::ensure(forge::get().as_ref(), &root).context(
            "the labels were not created, so the factory was not set up; run `ns init --factory` again",
        )?,
    };
    let mut pin = manifest::pin_read(&root)?;
    pin.version = Some(env!("CARGO_PKG_VERSION").to_string());
    manifest::pin_write(&root, &pin)?;
    layer::write(&root, layer)?;
    settings::file_complete(&root, layer)?;
    let synced = sync::run(&root, &pin.harness)?;
    let instruction_files = sync::instruction_files_write(&root)?;
    agents_point(&root)?;
    files_write(&root, &FRAMEWORK_PAGES)?;
    let synced_hooks = sync::hook_install(&root, &pin.harness)?;
    // After the `ns repository sync` hook, so a session syncs before it is told where the units stand.
    let supervised = supervise::install(&root, &pin.harness)?;
    let hooks: Vec<_> = supervised
        .iter()
        .zip(synced_hooks)
        .map(|(s, wrote)| json!({ "harness": s.harness.name(), "written": wrote || s.written }))
        .collect();
    let workflows_written = match layer {
        Layer::Framework => 0,
        Layer::Factory => {
            files_write(&root, &FACTORY_PAGES)?;
            files_write(&root, &WORKFLOWS)?
        }
    };
    if ensured.both_left {
        eprintln!(
            "ns: the repository has both {} and {}; left both alone. Move the units from the old one and delete it",
            status::LEGACY_READY_FOR_HUMAN,
            status::WAITING_FOR_HUMAN
        );
    }
    println!(
        "{}",
        json!({
            "checkout": root,
            "version": pin.version,
            "layer": layer.name(),
            "harness": pin.harness.iter().map(|k| k.name()).collect::<Vec<_>>(),
            "skills_written": synced.iter().map(|s| s.written).sum::<usize>(),
            "hooks": hooks,
            "workflows_written": workflows_written,
            "instruction_files": instruction_files,
            "labels_created": ensured.created,
            "labels_described": ensured.described.len(),
            "labels_renamed": ensured.renamed,
        })
    );
    Ok(())
}

/// The repository's usual checks command, by the first of its files that names one.
fn check_detect(root: &std::path::Path) -> Option<&'static str> {
    let has = |name: &str| root.join(name).is_file();
    let makefile_check = std::fs::read_to_string(root.join("Makefile")).is_ok_and(|text| {
        text.lines().any(|l| {
            l.strip_prefix("check")
                .is_some_and(|r| r.trim_start().starts_with(':'))
        })
    });
    let npm_test = std::fs::read_to_string(root.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .is_some_and(|v| v["scripts"]["test"].is_string());
    if makefile_check {
        Some("make check")
    } else if has("Cargo.toml") {
        Some("cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test")
    } else if npm_test {
        Some("npm test")
    } else if has("go.mod") {
        Some("go vet ./... && go test ./...")
    } else if has("pyproject.toml") {
        Some("pytest")
    } else {
        None
    }
}

/// Asks on the terminal for the checks command, offering `proposal`. An empty answer accepts the
/// proposal. `None` when there is no terminal to ask.
fn prompt_terminal(proposal: Option<&str>) -> Result<Option<String>> {
    use std::io::{BufRead, IsTerminal, Write};
    if !std::io::stdin().is_terminal() {
        return Ok(None);
    }
    match proposal {
        Some(p) => eprint!("Command that runs the checks [{p}]: "),
        None => eprint!("Command that runs the checks: "),
    }
    std::io::stderr().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    let answer = line.trim();
    Ok(Some(
        if answer.is_empty() {
            proposal.unwrap_or("")
        } else {
            answer
        }
        .to_string(),
    ))
}

/// Writes `.nightshift/check` unless it exists. The command is `given`, else what `ask` returns
/// when offered what the repository's files suggest; `ask` returns `None` with no terminal.
fn check_write(
    root: &std::path::Path,
    given: Option<String>,
    ask: &mut dyn FnMut(Option<&str>) -> Result<Option<String>>,
) -> Result<()> {
    let path = root.join(COMMAND_FILE);
    if path.symlink_metadata().is_ok() {
        return Ok(());
    }
    let command = match given {
        Some(c) => c,
        None => {
            let found = check_detect(root);
            match ask(found)? {
                Some(c) => c,
                None => match found {
                    Some(c) => c.to_string(),
                    None => anyhow::bail!(
                        "no checks command found and no terminal to ask on; pass `--check '<command>'` or create {COMMAND_FILE}"
                    ),
                },
            }
        }
    };
    let command = command.trim();
    anyhow::ensure!(
        !command.is_empty(),
        "the checks command is empty; pass `--check '<command>'` or create {COMMAND_FILE}"
    );
    std::fs::create_dir_all(path.parent().context("the check file has no directory")?)?;
    std::fs::write(&path, format!("{command}\n"))
        .with_context(|| format!("cannot write {}", path.display()))
}

/// Makes sure the repository's `AGENTS.md`, or its `CLAUDE.md` when that is all it has, points to
/// the coding standards that `ns repository sync` writes, and leaves the rest of the file as it is.
/// It creates nothing: a repository with neither file is given both by `instruction_files_write`.
fn agents_point(root: &std::path::Path) -> Result<()> {
    let file = skill::STANDARDS_PATH;
    let Some(path) = ["AGENTS.md", "CLAUDE.md"]
        .map(|name| root.join(name))
        .into_iter()
        .find(|p| p.symlink_metadata().is_ok())
    else {
        return Ok(());
    };
    let have = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        // A link to nothing is the owner's; writing would create what it points to.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
    };
    if have.contains(file) {
        return Ok(());
    }
    let line = format!("- **Coding standards**: `{file}`, which holds in any language.\n");
    let text = format!("{}\n\n{line}", have.trim_end());
    std::fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARGO: &str =
        "cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test";

    fn dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn written(d: &std::path::Path) -> String {
        std::fs::read_to_string(d.join(COMMAND_FILE)).unwrap()
    }

    #[test]
    fn a_detected_command_that_is_accepted_is_written() {
        let d = dir();
        std::fs::write(d.path().join("go.mod"), "").unwrap();
        let mut offered = None;
        check_write(d.path(), None, &mut |p| {
            offered = p.map(String::from);
            Ok(Some(p.unwrap().to_string()))
        })
        .unwrap();
        assert_eq!(offered.as_deref(), Some("go vet ./... && go test ./..."));
        assert_eq!(written(d.path()), "go vet ./... && go test ./...\n");
    }

    #[test]
    fn a_detected_command_that_is_edited_is_written_as_edited() {
        let d = dir();
        std::fs::write(d.path().join("pyproject.toml"), "").unwrap();
        check_write(d.path(), None, &mut |_| Ok(Some("pytest -x".into()))).unwrap();
        assert_eq!(written(d.path()), "pytest -x\n");
    }

    #[test]
    fn with_nothing_detected_the_user_is_asked_with_no_proposal_and_types_one() {
        let d = dir();
        let mut offered = Some("unset".to_string());
        check_write(d.path(), None, &mut |p| {
            offered = p.map(String::from);
            Ok(Some("./verify.sh".into()))
        })
        .unwrap();
        assert_eq!(offered, None);
        assert_eq!(written(d.path()), "./verify.sh\n");
    }

    #[test]
    fn an_existing_file_is_left_alone_and_nothing_is_asked() {
        let d = dir();
        std::fs::create_dir_all(d.path().join(".nightshift")).unwrap();
        std::fs::write(d.path().join(COMMAND_FILE), "mine\n").unwrap();
        check_write(d.path(), Some("other".into()), &mut |_| panic!("asked")).unwrap();
        assert_eq!(written(d.path()), "mine\n");
    }

    #[test]
    fn the_given_command_skips_the_question() {
        let d = dir();
        check_write(d.path(), Some("just test".into()), &mut |_| panic!("asked")).unwrap();
        assert_eq!(written(d.path()), "just test\n");
    }

    #[test]
    fn no_terminal_and_nothing_detected_fails_and_says_what_to_do() {
        let d = dir();
        let e = check_write(d.path(), None, &mut |_| Ok(None)).unwrap_err();
        let msg = format!("{e:#}");
        assert!(msg.contains("--check '<command>'") && msg.contains(".nightshift/check"));
        assert!(!d.path().join(COMMAND_FILE).exists());
    }

    #[test]
    fn no_terminal_with_a_detected_command_writes_it() {
        let d = dir();
        std::fs::write(
            d.path().join("package.json"),
            r#"{"scripts":{"test":"jest"}}"#,
        )
        .unwrap();
        check_write(d.path(), None, &mut |_| Ok(None)).unwrap();
        assert_eq!(written(d.path()), "npm test\n");
    }

    #[test]
    fn an_empty_answer_with_no_proposal_fails() {
        let d = dir();
        assert!(check_write(d.path(), None, &mut |_| Ok(Some(String::new()))).is_err());
    }

    #[test]
    fn a_makefile_check_target_is_offered_before_cargo() {
        let d = dir();
        std::fs::write(d.path().join("Makefile"), "build:\n\tx\ncheck:\n\ty\n").unwrap();
        std::fs::write(d.path().join("Cargo.toml"), "").unwrap();
        assert_eq!(check_detect(d.path()), Some("make check"));
    }

    #[test]
    fn cargo_is_offered_when_the_makefile_has_no_check_target() {
        let d = dir();
        std::fs::write(d.path().join("Makefile"), "build:\n\tx\n").unwrap();
        std::fs::write(d.path().join("Cargo.toml"), "").unwrap();
        assert_eq!(check_detect(d.path()), Some(CARGO));
    }

    #[test]
    fn npm_needs_a_test_script() {
        let d = dir();
        std::fs::write(d.path().join("package.json"), r#"{"scripts":{}}"#).unwrap();
        assert_eq!(check_detect(d.path()), None);
    }

    #[test]
    fn the_agent_pages_are_written_and_an_existing_one_is_left_alone() {
        let d = dir();
        std::fs::create_dir_all(d.path().join("docs/agents")).unwrap();
        std::fs::write(d.path().join("docs/agents/stack.md"), "mine\n").unwrap();
        assert_eq!(files_write(d.path(), &FRAMEWORK_PAGES).unwrap(), 2);
        let read = |n: &str| std::fs::read_to_string(d.path().join("docs/agents").join(n)).unwrap();
        assert_eq!(read("stack.md"), "mine\n");
        assert!(read("how-to-run.md").contains("`.nightshift/check`"));
    }

    #[test]
    fn a_layer_is_added_and_never_taken_away_or_guessed() {
        let named = Recorded::Named;
        for (recorded, factory, layer) in [
            (Recorded::NotSetUp, false, Layer::Framework),
            (Recorded::NotSetUp, true, Layer::Factory),
            (named(Layer::Framework), false, Layer::Framework),
            (named(Layer::Framework), true, Layer::Factory),
            (named(Layer::Factory), false, Layer::Factory),
            (Recorded::Unnamed, true, Layer::Factory),
        ] {
            assert_eq!(layer_choose(recorded, factory).unwrap(), layer);
        }
        let error = layer_choose(Recorded::Unnamed, false).unwrap_err();
        assert!(error.to_string().contains("`ns init --factory`"), "{error}");
    }

    #[test]
    fn the_workflow_reports_the_check_the_protection_requires() {
        assert!(CLOSES_UNIT.contains(&format!("name: {CLOSES_UNIT_CHECK}\n")));
    }

    #[test]
    fn the_title_workflow_pins_its_action_to_a_commit_and_never_cancels_a_run() {
        assert!(!PR_TITLE.contains("concurrency"));
        assert!(!PR_TITLE.contains("cancel-in-progress"));
        for line in PR_TITLE.lines().filter(|l| l.contains("uses:")) {
            let (_, version) = line.split_once('@').unwrap();
            let sha = version.split_whitespace().next().unwrap();
            assert!(
                sha.len() == 40 && sha.chars().all(|c| c.is_ascii_hexdigit()),
                "{line}"
            );
        }
    }

    #[test]
    fn the_workflow_never_cancels_a_run_and_ignores_label_changes() {
        assert!(!CLOSES_UNIT.contains("labeled"));
        assert!(!CLOSES_UNIT.contains("cancel-in-progress"));
        assert!(!CLOSES_UNIT.contains("concurrency"));
        assert!(CLOSES_UNIT.contains("types: [opened, synchronize, reopened, edited]"));
    }
}
