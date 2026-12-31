use std::io::IsTerminal;
use std::path::Component;

use anyhow::{Context, Result};
use clap::Args as ClapArgs;
use serde::Deserialize;
use serde_json::json;

use crate::checks::{self, COMMAND_FILE};
use crate::conventions::{Ask, Choice, Source};
use crate::deploy_page::Page;
use crate::enforcement::Hosting;
use crate::file_changes::Before;
use crate::forge::{change_request_template, codeowners, issue_forms};
use crate::harness::Link;
use crate::layer::{self, Layer, Recorded};
use crate::loose::{self, object, plain};
use crate::manifest::InitTemplates;
use crate::{
    conventions, deploy_page, enforcement, finish, forge, harness, instructions, labels,
    language_pack, manifest, os, settings, status, supervise, sync, vcs,
};

const FRAMEWORK_PAGES: [(&str, &str); 4] = [
    (instructions::STANDARDS_PATH, instructions::STANDARDS),
    (
        "docs/agents/stack.md",
        "# Stack\n\nWhat the repository is built with. Read by `ns-triage` and `ns-sdlc-plan`.\n\nReplace this with the languages, frameworks and tools the repository uses.\n",
    ),
    (
        "docs/agents/how-to-run.md",
        "# How to run\n\nHow to run and verify the repository. Read by `ns-sdlc-review`.\n\nThe checks are in `.nightshift/check`.\n\nReplace this with how to start the app and use it the way a user would.\n",
    ),
    (
        crate::states::review_page::PATH,
        crate::states::review_page::TEMPLATE,
    ),
];

const FACTORY_PAGES: [(&str, &str); 1] = [(
    "docs/agents/labels.md",
    "# Labels\n\nWhat the repository's labels mean. Read by `ns-triage` and `ns-sdlc-intent`.\n\nReplace this with the labels the repository uses and when each applies.\n",
)];

pub fn pages_written() -> impl Iterator<Item = &'static str> {
    let texts = FRAMEWORK_PAGES.into_iter().chain(FACTORY_PAGES);
    ["AGENTS.md", "CLAUDE.md", deploy_page::PATH]
        .into_iter()
        .chain(texts.map(|(path, _)| path))
}

pub const PLACEHOLDERS: [&str; 3] = [
    "Replace this with ",
    "<!-- Say ",
    "<!-- Make this specific ",
];

fn placeholders(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .filter(|line| PLACEHOLDERS.iter().any(|start| line.starts_with(start)))
}

pub fn pages_unfilled(
    root: &std::path::Path,
    layer: Layer,
) -> Result<Vec<(&'static str, Vec<usize>)>> {
    let factory: &[_] = match layer {
        Layer::Framework => &[],
        Layer::Factory => &FACTORY_PAGES,
    };
    let deploy = [(deploy_page::PATH, deploy_page::TEMPLATE)];
    let mut unfilled = Vec::new();
    for (rel, template) in FRAMEWORK_PAGES.iter().chain(factory).chain(&deploy) {
        let have = match std::fs::read(root.join(rel)) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| format!("cannot read {rel}")),
        };
        let lines: Vec<usize> = have
            .lines()
            .zip(1..)
            .filter(|(line, _)| placeholders(template).any(|asks| asks == line.trim()))
            .map(|(_, number)| number)
            .collect();
        if !lines.is_empty() {
            unfilled.push((*rel, lines));
        }
    }
    Ok(unfilled)
}

fn files_write(root: &std::path::Path, files: &[(&str, &str)]) -> Result<usize> {
    let mut written = 0_usize;
    for (rel, text) in files {
        let path = root.join(rel);
        if path.symlink_metadata().is_ok() {
            continue;
        }
        std::fs::create_dir_all(path.parent().context("a file has no directory")?)?;
        std::fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))?;
        written = written.saturating_add(1);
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
    #[command(flatten)]
    conventions: conventions::Flags,
    /// Whether a session you drive that changed files is told to run the checks before it finishes,
    /// by hooks in the harness's settings. Without it a terminal is asked, and the answer is yes
    /// when nobody gives one.
    #[arg(long, value_name = "ANSWER")]
    check_before_finish: Option<Choice>,
    /// Whether `ns init` writes a change request template and issue forms in a repository that has
    /// none. The answer is kept in the settings, so one `no` leaves them out for good, also in a
    /// repository that deleted them. It deletes none that are there. Without it they are written,
    /// also where an organization shares its own, which GitHub then stops showing.
    #[arg(long, value_name = "ANSWER")]
    templates: Option<Choice>,
    /// Whether the project deploys or publishes anything. `yes` writes `docs/agents/deploy.md`, a
    /// page to fill in, and links it from `AGENTS.md`; a page that is there is left alone.
    #[arg(long, value_name = "ANSWER")]
    deploys: Option<Choice>,
    /// Whether the forge requires the checks of those conventions before a change merges into the
    /// default branch. `yes` adds them to the branch's rule, or makes one; without it a terminal is
    /// asked. `yes` changes nothing when the forge takes the repository for another than `origin`.
    #[arg(long, value_name = "ANSWER")]
    require_checks: Option<Choice>,
    #[command(flatten)]
    language_packs: language_pack::PackFlags,
}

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

fn instructions_link(root: &std::path::Path, kinds: &[harness::Kind]) -> Result<Vec<String>> {
    let Some((file, _)) = instructions::read(root)? else {
        return Ok(Vec::new());
    };
    let shown = |path: &std::path::Path| {
        path.strip_prefix(root)
            .unwrap_or(path)
            .display()
            .to_string()
    };
    let mut linked = Vec::new();
    for kind in kinds {
        let (name, file) = (kind.name(), shown(&file));
        match harness::of(*kind).instructions_link(root, &root.join(&file))? {
            Link::Already => {}
            Link::Added { path, import } => {
                let path = shown(&path);
                eprintln!("ns: a {name} session would not have read {file}, so the line `{import}` was added at the end of {path}");
                linked.push(path);
            }
            Link::ByHand { path, import } => eprintln!(
                "ns: a {name} session does not read {file}, and ns cannot safely change {}; add the line `{import}` to it",
                shown(&path)
            ),
        }
    }
    Ok(linked)
}

/// The page goes first, so the same command run again finishes one that failed in between.
fn deploy_page_write(root: &std::path::Path, page: Page) -> Result<()> {
    match page {
        Page::Written => {
            files_write(root, &[(deploy_page::PATH, deploy_page::TEMPLATE)])?;
            deploy_page::link(root)
        }
        Page::Linked => deploy_page::link(root),
        Page::There | Page::Declined => Ok(()),
        Page::NotAsked => {
            eprintln!(
                "ns: {} was not written; if the project deploys or publishes anything, run `ns init --deploys yes`",
                deploy_page::PATH
            );
            Ok(())
        }
    }
}

fn templates_settle(root: &std::path::Path, given: Option<Choice>) -> Result<(Choice, Source)> {
    let saved = match manifest::init_templates_read(root)? {
        InitTemplates::On => Choice::Yes,
        InitTemplates::Off => Choice::No,
    };
    let kept = manifest::document_read(root)?
        .get("init")
        .is_some_and(|table| table.get("templates").is_some());
    Ok(match given {
        Some(choice) => (choice, Source::Flag),
        None if kept => (saved, Source::Saved),
        None => (saved, Source::Default),
    })
}

fn language_packs_settle(
    root: &std::path::Path,
    flags: &language_pack::PackFlags,
) -> Result<language_pack::Packs> {
    let vcs = vcs::get();
    // The second list holds the files of a repository that has committed none yet.
    let mut files: Vec<std::path::PathBuf> = vcs
        .workspace_files_list(root)?
        .into_iter()
        .map(std::path::PathBuf::from)
        .collect();
    files.extend(vcs.workspace_uncommitted_list(root)?);
    language_pack::settle(root, os::get().as_ref(), &files, flags, &mut line_ask)
}

/// The skills are left out, for they are no part of the repository's changes.
fn files_possible(kinds: &[harness::Kind]) -> Vec<&'static str> {
    let mut files = vec![
        COMMAND_FILE,
        manifest::PATH,
        "AGENTS.md",
        "CLAUDE.md",
        deploy_page::PATH,
        codeowners::PLACES[0],
        change_request_template::GITHUB,
        change_request_template::GITLAB,
    ];
    files.extend(FRAMEWORK_PAGES.iter().chain(&FACTORY_PAGES).map(|(p, _)| p));
    files.extend(enforcement::paths());
    files.extend(issue_forms::paths());
    files.extend(
        kinds
            .iter()
            .flat_map(|k| harness::of(*k).repository_files()),
    );
    files
}

fn labels_failed(recorded: Recorded) -> &'static str {
    match recorded {
        Recorded::NotSetUp | Recorded::Named(Layer::Framework) => "the labels were not created, so the factory was not set up; run `ns init --factory` again",
        Recorded::Unnamed | Recorded::Named(Layer::Factory) => "the labels were not created, so the factory the repository has was not brought up to date; run `ns init --factory` again",
    }
}

pub fn run(args: Args) -> Result<()> {
    let root = vcs::get().workspace_find(&std::env::current_dir()?)?;
    let recorded = layer::read(&root)?;
    let layer = layer_choose(recorded, args.factory)?;
    if layer == Layer::Factory {
        manifest::human_review_refuse(&root)?;
    }
    let packs = language_packs_settle(&root, &args.language_packs)?;
    let possible = files_possible(&manifest::harness_read(&root)?);
    let before = Before::read(&root, possible.into_iter().chain(packs.files()));
    let (templates, templates_source) = templates_settle(&root, args.templates)?;
    check_write(&root, args.check, &mut check_ask)?;
    let hosting = enforcement::hosting(vcs::get().as_ref(), forge::get().as_ref(), &root, layer)?;
    let remote = match hosting {
        Hosting::NoRemote => conventions::Remote::Absent,
        Hosting::Elsewhere | Hosting::Served => conventions::Remote::Present,
    };
    let answers = conventions::settle(&root, layer, remote, &args.conventions, &mut line_ask)?;
    let workflows = enforcement::workflows(&root, &answers.chosen())?;
    let deploy_page = deploy_page::settle(&root, answers.first, args.deploys, &mut line_ask)?;
    let (before_finish, before_finish_source) =
        finish::settle(&root, args.check_before_finish, &mut line_ask)?;
    let ensured = match layer {
        Layer::Framework => labels::Ensured::default(),
        Layer::Factory => {
            labels::ensure(forge::get().as_ref(), &root).with_context(|| labels_failed(recorded))?
        }
    };
    if layer == Layer::Factory {
        let tracked = vcs::get().workspace_files_list(&root)?;
        codeowners_write(&root, &tracked, &|| forge::get().login_get(&root))?;
    }
    let mut pin = manifest::pin_read(&root)?;
    pin.version = Some(env!("CARGO_PKG_VERSION").to_string());
    manifest::pin_write(&root, &pin)?;
    layer::write(&root, layer)?;
    settings::file_complete(&root, layer)?;
    finish::write(&root, before_finish)?;
    settings::flag_write(&root, "init", "templates", templates == Choice::Yes)?;
    packs.write()?;
    let instruction_files = instructions::files_write(&root)?;
    answers.write(&root, !instruction_files.is_empty())?;
    // Before the skills and the hooks, which a repository with the page gets one more of.
    deploy_page_write(&root, deploy_page)?;
    let synced = sync::run(&root, &pin.harness)?;
    let instructions_linked = instructions_link(&root, &pin.harness)?;
    files_write(&root, &FRAMEWORK_PAGES)?;
    let synced_hooks = sync::hook_install(&root, &pin.harness)?;
    // After the `ns repository sync` hook, so a session syncs before it is told where the units stand.
    let supervised = supervise::install(&root, &pin.harness)?;
    let hooks: Vec<_> = supervised
        .iter()
        .zip(synced_hooks)
        .map(|(s, wrote)| json!({ "harness": s.harness.name(), "written": wrote || s.written }))
        .collect();
    let workflows_written = match (layer, hosting) {
        (Layer::Framework, Hosting::NoRemote | Hosting::Elsewhere) => 0,
        (Layer::Framework, Hosting::Served) | (Layer::Factory, _) => {
            for other in workflows.iter().filter_map(|w| w.other(&root)) {
                eprintln!("ns: {other}");
            }
            files_write(&root, &enforcement::files(&root, &workflows))?
        }
    };
    let issue_forms_written = match (templates, hosting) {
        (Choice::No, _) | (_, Hosting::NoRemote | Hosting::Elsewhere) => 0,
        (Choice::Yes, Hosting::Served) => {
            issue_forms_write(forge::get().as_ref(), &root, &ensured.created)?
        }
    };
    let template_written = match templates {
        Choice::No => false,
        Choice::Yes => change_request_template_write(&root, hosting)?,
    };
    if issue_forms_written > 0 || template_written {
        eprintln!("ns: wrote templates for change requests or issues, which `files_written` names; to go without them, delete them and run `ns init --templates no`");
    }
    // The `AGENTS.md` that `ns` writes names `ns check`.
    let rules_theirs = instruction_files.is_empty();
    if rules_theirs && before_finish == Choice::Yes && before_finish_source != Source::Saved {
        eprintln!("ns: from now on {}", finish::NOTE);
    }
    match layer {
        Layer::Framework => {}
        Layer::Factory => {
            files_write(&root, &FACTORY_PAGES)?;
        }
    }
    let mut line_ask = line_ask;
    let ask: Option<Ask> = std::io::stdin().is_terminal().then_some(&mut line_ask);
    let offer = enforcement::offer(
        vcs::get().as_ref(),
        forge::get().as_ref(),
        &root,
        hosting,
        &workflows,
        args.require_checks,
        ask,
    );
    let conventions: serde_json::Map<_, _> = answers
        .conventions
        .iter()
        .map(|a| {
            let chosen = a.choice == Choice::Yes;
            (
                a.convention.key().to_string(),
                json!({ "chosen": chosen, "source": a.source.name() }),
            )
        })
        .collect();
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
            "files_written": before.changed(),
            "skill_files_written": synced.iter().flat_map(|s| &s.written).collect::<Vec<_>>(),
            "skills_removed": synced.iter().flat_map(|s| &s.removed).collect::<Vec<_>>(),
            "version": pin.version,
            "layer": layer.name(),
            "harness": pin.harness.iter().map(|k| k.name()).collect::<Vec<_>>(),
            "skills_written": synced.iter().map(|s| s.written.len()).sum::<usize>(),
            "hooks": hooks,
            "workflows_written": workflows_written,
            "issue_forms_written": issue_forms_written,
            "change_request_template_written": template_written,
            "instruction_files": instruction_files,
            "instructions_linked": instructions_linked,
            "conventions": conventions,
            "check_before_finish": {
                "chosen": before_finish == Choice::Yes,
                "source": before_finish_source.name(),
            },
            "templates": {
                "chosen": templates == Choice::Yes,
                "source": templates_source.name(),
            },
            "language_packs": packs.report(),
            "deploy_page": deploy_page.name(),
            "checks_required": offer.name(),
            "labels_created": ensured.created,
            "labels_described": ensured.described.len(),
            "labels_renamed": ensured.renamed,
        })
    );
    Ok(())
}

/// A form the repository once committed and has since deleted is not written again. The forge's
/// list may not show the labels `created` yet.
fn issue_forms_write(
    forge: &dyn forge::Forge,
    root: &std::path::Path,
    created: &[String],
) -> Result<usize> {
    if issue_forms::exist(root)? {
        return Ok(0);
    }
    for path in issue_forms::paths() {
        if vcs::get().workspace_file_known(root, path)? {
            return Ok(0);
        }
    }
    let mut have = created.to_vec();
    let native = match forge.labels_list(root) {
        Ok(labels) => {
            have.extend(labels.into_iter().map(|l| l.name));
            forge::unit_types_get(forge, root)
        }
        Err(e) => {
            eprintln!("ns: the issue forms may lack labels, for those of the repository cannot be read: {e:#}");
            Vec::new()
        }
    };
    let forms = issue_forms::files(&have, &native);
    let files: Vec<(&str, &str)> = forms.iter().map(|f| (f.path, f.text.as_str())).collect();
    files_write(root, &files)
}

fn change_request_template_write(root: &std::path::Path, hosting: Hosting) -> Result<bool> {
    let path = match hosting {
        Hosting::NoRemote => None,
        Hosting::Served => Some(change_request_template::GITHUB),
        Hosting::Elsewhere => {
            let addresses = vcs::get().remote_addresses_list(root)?;
            change_request_template::on_gitlab(root, &addresses)
                .then_some(change_request_template::GITLAB)
        }
    };
    let Some(path) = path else {
        return Ok(false);
    };
    if change_request_template::exists(root)? || vcs::get().workspace_file_known(root, path)? {
        return Ok(false);
    }
    Ok(files_write(root, &[(path, change_request_template::TEXT)])? == 1)
}

/// `package.json`, which npm reads.
#[derive(Deserialize)]
struct NpmPackage {
    #[serde(default, deserialize_with = "object")]
    scripts: Option<NpmScripts>,
}

#[derive(Deserialize)]
struct NpmScripts {
    #[serde(default, deserialize_with = "plain")]
    test: Option<String>,
}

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
        .and_then(loose::parse::<NpmPackage>)
        .is_some_and(|package| {
            package
                .scripts
                .is_some_and(|scripts| scripts.test.is_some())
        });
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

/// `None` when there is no terminal, or when the input ended, which is not an answer.
fn line_ask(question: &str) -> Result<Option<String>> {
    use std::io::{BufRead, Write};
    if !std::io::stdin().is_terminal() {
        return Ok(None);
    }
    eprint!("{question}");
    std::io::stderr().flush()?;
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line)? == 0 {
        eprintln!();
        return Ok(None);
    }
    Ok(Some(line.trim().to_string()))
}

fn check_ask(proposal: Option<&str>) -> Result<Option<String>> {
    let question = match proposal {
        Some(p) => format!("Command that runs the checks [{p}]: "),
        None => "Command that runs the checks: ".to_string(),
    };
    Ok(
        line_ask(&question)?.map(|answer| match (answer.is_empty(), proposal) {
            (true, Some(p)) => p.to_string(),
            (true, None) | (false, _) => answer,
        }),
    )
}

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

fn codeowners_write(
    root: &std::path::Path,
    tracked: &[String],
    login: &dyn Fn() -> Result<String>,
) -> Result<()> {
    let command = checks::command_find(root)?.unwrap_or_default();
    let CheckScripts { found, not_found } = check_scripts_find(root, &command);
    let there = codeowners::PLACES
        .into_iter()
        .find(|place| root.join(place).symlink_metadata().is_ok());
    let place = match there {
        Some(place) => {
            let text =
                std::fs::read(root.join(place)).with_context(|| format!("cannot read {place}"))?;
            let text = String::from_utf8_lossy(&text);
            let free = codeowners::first_unowned(place, &text, &found, tracked);
            if !free.is_empty() {
                eprintln!(
                    "ns: {place} does not give an owner to all of {}, so `ns` may merge a change there with no person; give each an owner",
                    free.join(", ")
                );
            }
            place
        }
        None => {
            let place = codeowners::PLACES[0];
            let owner = login().with_context(|| {
                format!(
                    "the first {place} needs an owner; run `ns init --factory` again, or write the file yourself"
                )
            })?;
            files_write(root, &[(place, &codeowners::first_version(&owner, &found))])?;
            let scripts = if found.is_empty() {
                format!("no script of {COMMAND_FILE}, for it found none")
            } else {
                format!(
                    "what {COMMAND_FILE} runs: {}. Add the scripts these call",
                    found.join(", ")
                )
            };
            eprintln!("ns: wrote {place}, which says what a person must merge. It holds {scripts}");
            place
        }
    };
    if !not_found.is_empty() {
        eprintln!(
            "ns: {COMMAND_FILE} names {}, which ns did not find; give each script it runs an owner in {place}, or a unit can loosen its own checks",
            not_found.join(", ")
        );
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
struct CheckScripts {
    found: Vec<String>,
    not_found: Vec<String>,
}

fn looks_like_script(word: &str) -> bool {
    const ENDS: [&str; 9] = [
        ".sh", ".bash", ".zsh", ".py", ".js", ".mjs", ".ts", ".rb", ".pl",
    ];
    ENDS.iter().any(|end| word.ends_with(end))
        || (word.contains('/')
            && !word.starts_with(['-', '@'])
            && !word.starts_with("/dev/")
            && !word.contains("://")
            // `go test ./...` names packages.
            && !word.ends_with("..."))
}

fn check_scripts_find(root: &std::path::Path, command: &str) -> CheckScripts {
    const TASKS: [(&str, &str); 6] = [
        ("make", "Makefile"),
        ("npm", "package.json"),
        ("pnpm", "package.json"),
        ("yarn", "package.json"),
        ("bun", "package.json"),
        ("just", "justfile"),
    ];
    let words: Vec<&str> = command
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .flat_map(|line| line.split(|c: char| c.is_whitespace() || ";&|()<>=\"'`".contains(c)))
        .filter(|word| !word.is_empty())
        .collect();
    let mut dirs = vec![""];
    dirs.extend(words.windows(2).filter_map(|w| match w {
        ["cd", dir] => Some(*dir),
        _ => None,
    }));
    let tasks = TASKS
        .iter()
        .filter(|(runner, _)| words.contains(runner))
        .map(|(_, file)| *file);
    let mut found = Vec::new();
    let mut not_found: Vec<String> = Vec::new();
    for word in words.iter().copied().chain(tasks) {
        let mut exists = false;
        for dir in &dirs {
            let path = std::path::Path::new(dir).join(word);
            let names: Option<Vec<&str>> = path
                .components()
                .filter(|part| *part != Component::CurDir)
                .map(|part| match part {
                    Component::Normal(name) => name.to_str(),
                    Component::Prefix(_)
                    | Component::RootDir
                    | Component::CurDir
                    | Component::ParentDir => None,
                })
                .collect();
            let Some(names) = names else { continue };
            let file = names.join("/");
            exists |= root.join(&file).exists();
            if root.join(&file).is_file() && !found.contains(&file) {
                found.push(file);
            }
        }
        let missing = looks_like_script(word) || TASKS.iter().any(|(_, file)| *file == word);
        if !exists && missing && !not_found.iter().any(|w| w == word) {
            not_found.push(word.to_string());
        }
    }
    CheckScripts { found, not_found }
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
        assert_eq!(files_write(d.path(), &FRAMEWORK_PAGES).unwrap(), 3);
        let read = |n: &str| std::fs::read_to_string(d.path().join("docs/agents").join(n)).unwrap();
        assert_eq!(read("stack.md"), "mine\n");
        assert!(read("how-to-run.md").contains("`.nightshift/check`"));
    }

    #[test]
    fn a_page_is_unfilled_until_each_line_that_asks_to_be_replaced_is_gone() {
        let d = dir();
        let unfilled = |layer| pages_unfilled(d.path(), layer).unwrap();
        assert!(unfilled(Layer::Factory).is_empty());
        let deploy = [(deploy_page::PATH, deploy_page::TEMPLATE)];
        for pages in [&FRAMEWORK_PAGES[..], &FACTORY_PAGES, &deploy] {
            files_write(d.path(), pages).unwrap();
        }
        let framework = [
            ("docs/agents/stack.md", vec![5]),
            ("docs/agents/how-to-run.md", vec![7]),
            ("REVIEW.md", vec![7, 11, 15, 19]),
        ];
        let labels = [("docs/agents/labels.md", vec![5])];
        let deploys = [("docs/agents/deploy.md", vec![13, 17, 22, 27, 37])];
        assert_eq!(
            unfilled(Layer::Framework),
            [&framework[..], &deploys].concat()
        );
        assert_eq!(
            unfilled(Layer::Factory),
            [&framework[..], &labels, &deploys].concat()
        );
        for (page, _) in FRAMEWORK_PAGES.iter().chain(&FACTORY_PAGES).chain(&deploy) {
            let path = d.path().join(page);
            let text = std::fs::read_to_string(&path).unwrap();
            let filled: Vec<&str> = text
                .lines()
                .map(|line| match placeholders(line).next() {
                    Some(_) => "`make it`",
                    None => line,
                })
                .collect();
            std::fs::write(&path, filled.join("\n")).unwrap();
        }
        assert!(unfilled(Layer::Factory).is_empty());
        let page = std::fs::read_to_string(d.path().join(deploy_page::PATH)).unwrap();
        assert_eq!(page.matches("\n`make it`\n(not proven)").count(), 3);
    }

    #[test]
    fn the_first_codeowners_holds_the_scripts_the_checks_command_runs() {
        let d = dir();
        for file in ["scripts/ci.sh", "cli/lint.sh", "package.json", "other.sh"] {
            let path = d.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        assert_eq!(
            check_scripts_find(
                d.path(),
                "#!/usr/bin/env bash\n  # as docs/foo says\n./scripts/ci.sh --fast && (cd cli; bash lint.sh) && npm test && ls scripts/ ./... 2>/dev/null"
            ),
            CheckScripts {
                found: ["scripts/ci.sh", "cli/lint.sh", "package.json"]
                    .map(String::from)
                    .to_vec(),
                not_found: Vec::new(),
            }
        );
        // The script is there, and the command says where in a way that is not read.
        assert_eq!(
            check_scripts_find(
                d.path(),
                "bash \"$(git rev-parse --show-toplevel)/scripts/ci.sh\" && gone.sh && ../x && make a"
            ),
            CheckScripts {
                found: Vec::new(),
                not_found: ["/scripts/ci.sh", "gone.sh", "../x", "Makefile"]
                    .map(String::from)
                    .to_vec(),
            }
        );
        let none = check_scripts_find(d.path(), CARGO);
        assert!(none.found.is_empty() && none.not_found.is_empty());

        check_write(d.path(), Some("scripts/ci.sh".into()), &mut |_| Ok(None)).unwrap();
        codeowners_write(d.path(), &[], &|| Ok("me".into())).unwrap();
        let text = std::fs::read_to_string(d.path().join(".github/CODEOWNERS")).unwrap();
        assert!(text.contains("\n/scripts/ci.sh @me\n"), "{text}");
        assert!(text.contains("\n/.nightshift/ @me\n"), "{text}");
    }

    #[test]
    fn a_codeowners_in_any_of_its_places_is_left_alone_and_no_owner_is_asked_for() {
        for place in codeowners::PLACES {
            let d = dir();
            let path = d.path().join(place);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "* @team\n").unwrap();
            codeowners_write(d.path(), &[], &|| panic!("asked")).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "* @team\n");
            let there = codeowners::PLACES
                .iter()
                .filter(|p| d.path().join(p).exists());
            assert_eq!(there.count(), 1);
        }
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
    fn a_failure_on_the_labels_says_whether_the_factory_was_there_already() {
        for (recorded, said) in [
            (Recorded::NotSetUp, "the factory was not set up"),
            (
                Recorded::Named(Layer::Framework),
                "the factory was not set up",
            ),
            (Recorded::Unnamed, "was not brought up to date"),
            (
                Recorded::Named(Layer::Factory),
                "was not brought up to date",
            ),
        ] {
            let text = labels_failed(recorded);
            assert!(text.contains(said), "{recorded:?}: {text}");
        }
    }
}
