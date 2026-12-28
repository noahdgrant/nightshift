use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use anyhow::{bail, Result};
use clap::Args as ClapArgs;
use serde_json::json;

use crate::commands::init;
use crate::conventions::Convention;
use crate::enforcement::Workflow;
use crate::forge::codeowners::{self, Owners};
use crate::forge::{Forge, NotSetUp};
use crate::harness::Start;
use crate::layer::{self, Layer, Recorded};
use crate::os::{self, Os, Runner, RunnerState};
use crate::states::review_page;
use crate::two_approvals::Paths;
use crate::{
    checks, config, conventions, deploy_page, enforcement, forge, harness, instructions, labels,
    manifest, policies, retired_skill, settings, status, supervise, two_approvals, vcs,
};

#[derive(ClapArgs)]
pub struct Args {}

pub struct Check {
    pub name: &'static str,
    ok: bool,
    pub detail: String,
}

/// What the checks may look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// The files of the repository alone.
    Repository,
    /// Also this machine, its programs and the forge.
    Everything,
}

fn pass(name: &'static str, detail: impl Into<String>) -> Check {
    Check {
        name,
        ok: true,
        detail: detail.into(),
    }
}

fn fail(name: &'static str, detail: impl Into<String>) -> Check {
    Check {
        name,
        ok: false,
        detail: detail.into(),
    }
}

/// Checks the setup in the checkout this is run in, which is where `ns init` writes it, and prints
/// what it found: the framework, and the factory only when the checkout has it. It changes nothing,
/// and fails when any check does.
pub fn run(_args: Args) -> Result<()> {
    let root = vcs::get().workspace_find(&std::env::current_dir()?)?;
    let results = checks_run(&root, Reach::Everything)?;
    let ok = results.iter().all(|c| c.ok);
    let list: Vec<_> = results
        .iter()
        .map(|c| json!({ "name": c.name, "ok": c.ok, "detail": c.detail }))
        .collect();
    println!("{}", json!({ "ok": ok, "checks": list }));
    if !ok {
        bail!("the setup has problems; each failed check says how to fix it");
    }
    Ok(())
}

/// The checks that fail in the repository at `root`, of those that read only its files.
pub fn repository_failures(root: &Path) -> Result<Vec<Check>> {
    let mut results = checks_run(root, Reach::Repository)?;
    results.retain(|c| !c.ok);
    Ok(results)
}

fn checks_run(root: &Path, reach: Reach) -> Result<Vec<Check>> {
    let everything = reach == Reach::Everything;
    let recorded = layer::read(root);
    // A layer that cannot be read fails its own check; the framework is what every repository has.
    let layer = recorded.as_ref().map_or(Layer::Framework, |r| r.layer());
    let mut results = vec![pin(root), layer_named(recorded)];
    if everything {
        results.push(harness(root));
    }
    results.extend([
        checks_command(root),
        instructions_reach(root),
        standards(root),
        review(root),
        pages(root, layer),
    ]);
    if everything {
        results.push(tools(root));
    }
    results.extend([settings_complete(root, layer), hooks(root)]);
    results.extend(skill_names(root));
    results.extend(policies(root));
    results.extend(signals(root));
    results.extend(scan(root));
    let forge = forge::get();
    // An answer that is not true or false fails the instructions check.
    let chosen = conventions::chosen(root, layer).unwrap_or_default();
    match layer {
        Layer::Framework if chosen.is_empty() => {}
        Layer::Framework => {
            let hosting = enforcement::hosting(vcs::get().as_ref(), forge.as_ref(), root, layer)?;
            match hosting.unenforced() {
                Some(why) => results.push(pass("protection", why)),
                None => results.extend(enforced(root, forge.as_ref(), &chosen, layer, reach)),
            }
        }
        Layer::Factory => {
            if everything {
                results.extend([
                    containment(root),
                    sessions(root),
                    forge_login(root, forge.as_ref()),
                    labels_present(root, forge.as_ref()),
                ]);
            }
            results.extend(enforced(root, forge.as_ref(), &chosen, layer, reach));
            results.push(owners(root));
            if everything {
                results.extend([runner(root, &vcs::get().root_find(root)?), notify()]);
            }
            results.push(unit_env(root));
            if everything {
                results.extend(two_people(root, forge.as_ref()));
            }
        }
    }
    Ok(results)
}

/// `.nightshift/nightshift.toml` must name the layer the repository has.
fn layer_named(recorded: Result<Recorded>) -> Check {
    match recorded {
        Ok(Recorded::Named(layer)) => pass("layer", layer.name()),
        Ok(Recorded::NotSetUp) => fail(
            "layer",
            "the repository is not set up; run `ns init` for the framework, or `ns init --factory` for the factory too",
        ),
        Ok(Recorded::Unnamed) => fail(
            "layer",
            "nightshift.toml names no layer, so ns takes the repository to have the factory; run `ns init --factory` to record that, or add `layer = \"framework\"` above its first table when it uses only the framework, then commit .nightshift/nightshift.toml",
        ),
        Err(e) => fail("layer", format!("{e:#}")),
    }
}

/// `.nightshift/nightshift.toml` must hold every setting `layer` reads, and none of the layer's
/// tables a key `ns` no longer reads.
fn settings_complete(root: &Path, layer: Layer) -> Check {
    const FILE: &str = ".nightshift/nightshift.toml";
    let document = match manifest::document_read(root) {
        Ok(document) => document,
        Err(e) => return fail("settings", format!("{e:#}")),
    };
    if layer == Layer::Factory {
        if let Err(e) = manifest::human_review_refuse(root) {
            return fail("settings", format!("{e:#}"));
        }
    }
    let found = settings::audit(&document, layer);
    if found == settings::Completed::default() {
        return pass("settings", format!("every setting ns reads is in {FILE}"));
    }
    let mut problems = Vec::new();
    if !found.added.is_empty() {
        problems.push(format!("missing: {}", found.added.join(", ")));
    }
    if !found.removed.is_empty() {
        problems.push(format!("no longer read: {}", found.removed.join(", ")));
    }
    fail(
        "settings",
        format!(
            "{}; run `ns repository sync`, then commit {FILE}",
            problems.join("; ")
        ),
    )
}

/// Each value of `[run.env]` must name only the placeholders `ns` fills in.
fn unit_env(root: &Path) -> Check {
    let problems = match manifest::unit_env_read(root) {
        Ok(env) => env.problems(),
        Err(e) => return fail("env", format!("{e:#}")),
    };
    if problems.is_empty() {
        pass(
            "env",
            "every value of `run.env` names only known placeholders",
        )
    } else {
        fail("env", problems.join("; "))
    }
}

/// With `[notify]` set, the program its command starts must exist.
fn notify() -> Check {
    let settings = match config::notify() {
        Ok(Some(settings)) => settings,
        Ok(None) => return pass("notify", "not set"),
        Err(e) => return fail("notify", format!("{e:#}")),
    };
    let Some(program) = settings.command.split_whitespace().next() else {
        return fail("notify", "`notify.command` names no program");
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = if program.contains('/') {
        Path::new(program).exists()
    } else {
        std::env::split_paths(&path).any(|dir| dir.join(program).is_file())
    };
    if found {
        pass("notify", program)
    } else {
        fail(
            "notify",
            format!("`notify.command` runs {program}, which is not found; install it or fix the command"),
        )
    }
}

/// Each tool `[check] tools` names must be found and must run `<tool> --version` in the
/// environment harness sessions get: this process's, from the repository's root. It does not run
/// the check itself.
fn tools(root: &Path) -> Check {
    let tools = match manifest::check_tools_read(root) {
        Ok(Some(tools)) if !tools.is_empty() => tools,
        Ok(_) => {
            return pass(
                "tools",
                "`check.tools` in nightshift.toml is not set, so no tool is checked",
            )
        }
        Err(e) => return fail("tools", format!("{e:#}")),
    };
    let timeout = match manifest::check_tools_timeout_read(root) {
        Ok(seconds) => Duration::from_secs(seconds),
        Err(e) => return fail("tools", format!("{e:#}")),
    };
    let os = os::get();
    let problems: Vec<String> = tools
        .iter()
        .filter_map(|tool| tool_problem(os.as_ref(), root, tool, timeout))
        .collect();
    if problems.is_empty() {
        pass("tools", tools.join(", "))
    } else {
        fail(
            "tools",
            format!(
                "{}; harness sessions get the PATH ns runs with, so put each tool on it or fix it",
                problems.join("; ")
            ),
        )
    }
}

/// What is wrong with `tool`, or `None` when `<tool> --version`, run from `root`, succeeds within
/// `timeout`.
fn tool_problem(os: &dyn Os, root: &Path, tool: &str, timeout: Duration) -> Option<String> {
    // One pipe for stdout and stderr, so what the tool says on either is read; no shell sees the
    // name.
    let (said, wrote) = match std::io::pipe() {
        Ok(pipe) => pipe,
        Err(e) => return Some(format!("`{tool} --version` cannot start: {e}")),
    };
    let mut cmd = Command::new(tool);
    cmd.arg("--version")
        .current_dir(root)
        .stdin(Stdio::null())
        .stderr(match wrote.try_clone() {
            Ok(wrote) => wrote,
            Err(e) => return Some(format!("`{tool} --version` cannot start: {e}")),
        })
        .stdout(wrote);
    let (lines, read) = mpsc::channel();
    // Read while the tool runs so a full pipe cannot stall it; a process the tool left running
    // may keep the pipe open, so the result is waited for only briefly below.
    thread::spawn(move || {
        let mut out = Vec::new();
        let _ = said.take(64 * 1024).read_to_end(&mut out);
        let _ = lines.send(out);
    });
    let done = match os.process_run(cmd, b"", timeout) {
        Ok(done) => done,
        Err(e) => {
            return Some(match e.root_cause().downcast_ref::<std::io::Error>() {
                Some(io) if io.kind() == std::io::ErrorKind::NotFound => {
                    format!("{tool} is not found on PATH")
                }
                _ => format!("`{tool} --version` cannot start: {:#}", e.root_cause()),
            })
        }
    };
    match done.success {
        Some(true) => None,
        None => Some(format!(
            "`{tool} --version` did not finish within {} seconds",
            timeout.as_secs()
        )),
        Some(false) => {
            let out = read
                .recv_timeout(Duration::from_secs(1))
                .unwrap_or_default();
            let said = String::from_utf8_lossy(&out)
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .map(str::to_string);
            Some(format!(
                "`{tool} --version` fails: {}",
                said.unwrap_or_else(|| "it exits with failure and prints nothing".to_string())
            ))
        }
    }
}

/// The times `[runner]` sets at `root` must be ones `ns` can read. A runner that is installed must
/// match the settings of the main checkout at `main`, the only one it runs in, and this `ns`; with
/// none installed, those settings are not looked at.
fn runner(root: &Path, main: &Path) -> Check {
    const FIX: &str = "run `ns runner install`";
    // The runner of the main checkout, with the times set at `settings`.
    let state = |settings: &Path| -> Result<RunnerState> {
        let ns = std::env::current_exe()?;
        let path = std::env::var("PATH").unwrap_or_default();
        let runner = Runner {
            root: main.to_path_buf(),
            ..crate::commands::runner::runner_build(settings, ns, path)?
        };
        os::get().runner_check(&runner)
    };
    let found = match state(root) {
        // Whether one is installed does not depend on the times.
        Ok(RunnerState::NotInstalled) => Ok(RunnerState::NotInstalled),
        Ok(RunnerState::Current | RunnerState::Differs) => state(main),
        Err(e) => Err(e),
    };
    match found {
        Ok(RunnerState::NotInstalled) => pass("runner", "not installed"),
        Ok(RunnerState::Current) => pass("runner", "installed"),
        Ok(RunnerState::Differs) => fail(
            "runner",
            format!("the installed runner does not match the settings or this ns; {FIX}"),
        ),
        Err(e) => fail("runner", format!("{e:#}")),
    }
}

fn pin(root: &Path) -> Check {
    let own = env!("CARGO_PKG_VERSION");
    match manifest::version_read(root) {
        Err(e) => fail("pin", format!("{e:#}; run `ns init`")),
        Ok(version) => match version {
            None => fail("pin", "the repository is not pinned; run `ns init`"),
            Some(version) if version == own => pass("pin", version),
            Some(version) => fail(
                "pin",
                format!("the repository is pinned to {version} but this is ns {own}; run `ns pin set`, or run the ns of {version}"),
            ),
        },
    }
}

fn harness(root: &Path) -> Check {
    let kinds = match manifest::harness_read(root) {
        Ok(kinds) => kinds,
        Err(e) => return fail("harness", format!("{e:#}; run `ns init`")),
    };
    let mut seen = Vec::new();
    for kind in kinds {
        match harness::of(kind).version_get() {
            Ok(version) => seen.push(format!("{} {version}", kind.name())),
            Err(e) => {
                return fail(
                    "harness",
                    format!("{} cannot be started: {e:#}; install it", kind.name()),
                )
            }
        }
    }
    pass("harness", seen.join(", "))
}

/// What holds the sessions that write unattended. It says so and never fails: `ns` gives each such
/// session its rules itself, so there is nothing here to set up.
fn containment(root: &Path) -> Check {
    match manifest::harness_read(root) {
        Ok(kinds) => {
            let said: Vec<_> = kinds
                .into_iter()
                .map(|kind| harness::of(kind).containment_get())
                .collect();
            pass("containment", said.join("; "))
        }
        // The harness check says so, and how to fix it.
        Err(_) => pass("containment", "not checked: the harnesses cannot be read"),
    }
}

/// A headless session must start with the repository's instructions, hooks and skills. Only one that
/// says it does not fails: a harness that says nothing `ns` can read is no proof of it.
fn sessions(root: &Path) -> Check {
    let Ok(kinds) = manifest::harness_read(root) else {
        // The harness check says so, and how to fix it.
        return pass("sessions", "not checked: the harnesses cannot be read");
    };
    let mut seen = Vec::new();
    for kind in kinds {
        let name = kind.name();
        match harness::of(kind).session_probe(root) {
            Ok(Start::Full) => seen.push(format!(
                "{name}: a headless session gets the repository's instructions, hooks and skills"
            )),
            Ok(Start::Reduced(why)) => return fail("sessions", why),
            Ok(Start::Unclear(why)) => seen.push(format!("{name}: not checked: {why}")),
            Err(e) => seen.push(format!("{name}: not checked: {e:#}")),
        }
    }
    pass("sessions", seen.join("; "))
}

fn forge_login(root: &Path, forge: &dyn Forge) -> Check {
    const FIX: &str = "run `ns forge set github <name>`";
    match forge.login_get(root) {
        Ok(login) => pass("forge", login),
        Err(e) => fail("forge", format!("{e:#}; {FIX}")),
    }
}

fn checks_command(root: &Path) -> Check {
    match checks::command_find(root) {
        Ok(Some(command)) => pass("checks", command),
        Ok(None) => fail(
            "checks",
            "put the command that runs the repository's checks in .nightshift/check",
        ),
        Err(e) => fail(
            "checks",
            format!("{e:#}; make .nightshift/check a file with the checks command in it"),
        ),
    }
}

fn labels_present(root: &Path, forge: &dyn Forge) -> Check {
    let have = match forge.labels_list(root) {
        Ok(have) => have,
        Err(e) => {
            return fail(
                "labels",
                format!(
                "the labels cannot be listed: {e:#}; fix the forge check first, then run `ns init --factory`"
            ),
            )
        }
    };
    let wanted = labels::all(&forge::unit_types_get(forge, root));
    let missing: Vec<String> = wanted
        .iter()
        .filter(|(name, _)| !have.iter().any(|l| &l.name == name))
        .map(|(name, _)| name.clone())
        .collect();
    let stale: Vec<String> = wanted
        .iter()
        .filter(|(name, description)| {
            have.iter()
                .any(|l| &l.name == name && &l.description != description)
        })
        .map(|(name, _)| name.clone())
        .collect();
    let mut problems = Vec::new();
    if have
        .iter()
        .any(|l| l.name == status::LEGACY_READY_FOR_HUMAN)
    {
        problems.push(format!(
            "{} still exists and `ns` no longer sets it",
            status::LEGACY_READY_FOR_HUMAN
        ));
    }
    if !missing.is_empty() {
        problems.push(format!("missing {}", missing.join(", ")));
    }
    if !stale.is_empty() {
        problems.push(format!(
            "the description of {} differs from this version's",
            stale.join(", ")
        ));
    }
    if problems.is_empty() {
        pass("labels", "every label is there")
    } else {
        fail(
            "labels",
            format!("{}; run `ns init --factory`", problems.join("; ")),
        )
    }
}

/// The forge must hold a change request to each convention in `chosen`. Its branch rules are looked at
/// only when `reach` has the forge.
fn enforced(
    root: &Path,
    forge: &dyn Forge,
    chosen: &[Convention],
    layer: Layer,
    reach: Reach,
) -> Vec<Check> {
    let workflows = enforcement::workflows(root, chosen);
    let protected = match (reach, &workflows) {
        (Reach::Repository, _) => None,
        (Reach::Everything, Ok(workflows)) => Some(protection(root, forge, workflows, layer)),
        (Reach::Everything, Err(_)) => Some(pass(
            "protection",
            "not checked: the settings of the workflows cannot be read",
        )),
    };
    let there = match workflows {
        Ok(workflows) => workflow(root, &workflows),
        Err(e) => fail("workflow", format!("{e:#}")),
    };
    protected.into_iter().chain([there]).collect()
}

/// The forge must require the check of each of `workflows` of a change request before it merges into
/// the default branch. The framework works on a machine that cannot call the forge, so that is no
/// fault there.
fn protection(root: &Path, forge: &dyn Forge, workflows: &[Workflow], layer: Layer) -> Check {
    const NAME: &str = "protection";
    let unread = |what: &str, e: anyhow::Error| match layer {
        Layer::Framework if e.downcast_ref::<NotSetUp>().is_some() => pass(
            NAME,
            format!("not checked, since {what} cannot be read: {e:#}"),
        ),
        Layer::Framework | Layer::Factory => fail(
            NAME,
            format!("{what} cannot be read: {e:#}; fix what ns uses to reach the forge first"),
        ),
    };
    let branch = match forge.default_branch_get(root) {
        Ok(branch) => branch,
        Err(e) => return unread("the default branch", e),
    };
    let checks = enforcement::checks_of(workflows);
    match forge.branch_checks_missing(root, &branch, &checks) {
        Ok(missing) if missing.is_empty() => {
            match enforcement::queue_problems(forge, root, &branch, workflows) {
                Ok(problems) if problems.is_empty() => pass(NAME, branch),
                Ok(problems) => {
                    let problems: Vec<String> = problems.into_iter().map(|p| p.why).collect();
                    fail(NAME, problems.join("; "))
                }
                Err(e) => unread(&format!("the merge queue of {branch}"), e),
            }
        }
        Ok(missing) => fail(
            NAME,
            format!(
                "{branch} does not require the checks {}, so a change that breaks those conventions can merge; run `ns init --require-checks yes`, which keeps every other setting, or add them to the rules of {branch} in the forge's settings",
                missing.join(", ")
            ),
        ),
        Err(e) => unread(&format!("the rules of {branch}"), e),
    }
}

/// Each of `workflows` must be there and report its check.
fn workflow(root: &Path, workflows: &[Workflow]) -> Check {
    let problems: Vec<String> = workflows.iter().filter_map(|w| w.problem(root)).collect();
    if problems.is_empty() {
        let paths: Vec<&str> = workflows.iter().map(|w| w.path.as_str()).collect();
        let others = workflows.iter().filter_map(|w| w.other(root));
        let said: Vec<String> = std::iter::once(paths.join(", ")).chain(others).collect();
        pass("workflow", said.join("; "))
    } else {
        fail("workflow", problems.join("; "))
    }
}

/// What a person must merge must be named, in a file that is committed and that `ns` can read:
/// without one, every change waits for a person.
fn owners(root: &Path) -> Check {
    match codeowners::read(vcs::get().as_ref(), root, "HEAD") {
        Ok(Owners::Read { place, .. }) => pass("codeowners", place),
        Ok(Owners::Missing) => fail(
            "codeowners",
            format!(
                "no {} is committed, so every change waits for a person; run `ns init --factory` to write a first {}, then commit it",
                codeowners::NAME,
                codeowners::PLACES[0]
            ),
        ),
        Ok(Owners::Unreadable { why }) => fail(
            "codeowners",
            format!("{why}, so every change waits for a person; fix it, then commit it"),
        ),
        Err(e) => fail("codeowners", format!("{e:#}")),
    }
}

/// `[merge] two_approvals` must be readable, and at least two people able to give an approval that
/// counts, or a change it names never merges. A path that matches no file is a warning. A repository that does not set it gets no check.
fn two_people(root: &Path, forge: &dyn Forge) -> Option<Check> {
    const NAME: &str = "two_approvals";
    let text = match manifest::document_read(root) {
        Ok(document) => document.to_string(),
        // The settings check says why.
        Err(_) => return None,
    };
    let paths = two_approvals::parse(&text);
    match &paths {
        Paths::Unset => return None,
        Paths::Unreadable { why } => {
            return Some(fail(
                NAME,
                format!(
                "{why}, so every change needs the approval of two people; fix it, then commit it"
            ),
            ))
        }
        Paths::Named(_) => {}
    }
    Some(match forge.approvers_list(root) {
        Ok(able) if able.len() < two_approvals::NEEDED => fail(
            NAME,
            format!(
                "`merge.two_approvals` asks for the approval of {}, and only {} in this repository can give one that counts: somebody with write access who is neither a bot nor the account ns works as; give more people write access, or take the setting out",
                two_approvals::people(two_approvals::NEEDED),
                two_approvals::people(able.len()),
            ),
        ),
        Ok(able) => match vcs::get().workspace_files_list(root) {
            Ok(files) => {
                let mut said = format!("{} can approve", two_approvals::people(able.len()));
                // No failure, for a team may name a path before it is there.
                for pattern in paths.unmatched(&files) {
                    let warning = format!("`{pattern}` in `merge.two_approvals` matches no file, so it holds no change of one that is there; correct it if it is misspelled");
                    eprintln!("ns: {warning}");
                    said.push_str(&format!("; {warning}"));
                }
                pass(NAME, said)
            }
            Err(e) => fail(NAME, format!("{e:#}")),
        },
        Err(e) => fail(NAME, format!("who can approve cannot be told: {e:#}")),
    })
}

/// The settings of each harness must hold exactly the hooks of this version that the repository
/// wants: those that hold a session to the checks, and with the factory those for a session that
/// supervises `ns`, each unless a setting turns them off, and the one for merges and the deploy
/// page.
fn hooks(root: &Path) -> Check {
    const FIX: &str = "run `ns repository sync`, then commit the settings it changes";
    // The harness check already fails on harnesses it cannot read.
    let Ok(kinds) = manifest::harness_read(root) else {
        return pass("hooks", "not checked: the harnesses cannot be read");
    };
    // Nor does the layer check pass on a layer it cannot read.
    if layer::read(root).is_err() {
        return pass("hooks", "not checked: the layer cannot be read");
    }
    let wanted = match supervise::hooks_wanted(root) {
        Ok(wanted) => wanted,
        Err(e) => return fail("hooks", format!("{e:#}")),
    };
    let mut stale = Vec::new();
    for kind in &kinds {
        match harness::of(*kind).hooks_current(root, &wanted, supervise::OWNED) {
            Ok(true) => {}
            Ok(false) => stale.push(kind.name()),
            Err(e) => return fail("hooks", format!("{e:#}")),
        }
    }
    let names = |kinds: &[&str]| kinds.join(", ");
    match (stale.is_empty(), wanted.is_empty()) {
        (true, true) => pass("hooks", "turned off"),
        (true, false) => pass(
            "hooks",
            format!(
                "{}: installed",
                names(&kinds.iter().map(|k| k.name()).collect::<Vec<_>>())
            ),
        ),
        (false, true) => fail(
            "hooks",
            format!(
                "the settings of {} still hold hooks of ns that the repository does not have or turned off; {FIX}",
                names(&stale)
            ),
        ),
        (false, false) => fail(
            "hooks",
            format!(
                "the hooks of {} that {} are missing or differ from this version's; {FIX}",
                names(&stale),
                supervise::hooks_describe(root, &wanted)
            ),
        ),
    }
}

/// A session a person starts must read the repository's instructions, and they must hold a line for
/// each convention the settings say is chosen.
fn instructions_reach(root: &Path) -> Check {
    const NAME: &str = "instructions";
    let (file, text) = match instructions::read(root) {
        Ok(Some(found)) => found,
        Ok(None) => return fail(NAME, "AGENTS.md is missing, or a link to a file that is; repair the link if there is one, then run `ns init`"),
        Err(e) => return fail(NAME, format!("{e:#}")),
    };
    let shown = file.strip_prefix(root).unwrap_or(&file).display();
    // The harness check already fails on harnesses it cannot read.
    for kind in manifest::harness_read(root).unwrap_or_default() {
        if !harness::of(kind).instructions_read(root, &file) {
            return fail(
                NAME,
                format!("a {} session does not read {shown}, so it follows none of the repository's rules; run `ns init`, which adds the line that leads to it or names the line to add by hand, then commit that", kind.name()),
            );
        }
    }
    // `ns init` writes and saves nothing then, so nothing below would say that it did not.
    match instructions::links_away(root, &file).and_then(|away| Ok(away && conventions::unanswered(root)?)) {
        Ok(false) => {}
        Ok(true) => return fail(NAME, format!("{shown} is a link to a file outside the repository, so `ns init` wrote no convention; repair the link and run `ns init` again")),
        Err(e) => return fail(NAME, format!("{e:#}")),
    }
    match conventions::unwritten(root, &text) {
        Ok(missing) if missing.is_empty() => pass(NAME, shown.to_string()),
        Ok(missing) => {
            let list: Vec<String> = missing
                .iter()
                .map(|(key, label)| {
                    format!(
                        "`{}.{key}` (a line that starts `{label}`)",
                        conventions::TABLE
                    )
                })
                .collect();
            fail(
                NAME,
                format!(
                    "{shown} has no line for {}; write it, or set the convention to false",
                    list.join(", ")
                ),
            )
        }
        Err(e) => fail(NAME, format!("{e:#}")),
    }
}

/// The coding standards are the repository's own, so only their place is checked: the file an
/// earlier `ns` kept is no longer written, and `ns` never deletes it.
fn standards(root: &Path) -> Check {
    const PATH: &str = instructions::STANDARDS_PATH;
    const OLD: &str = instructions::STANDARDS_RETIRED_PATH;
    if root.join(OLD).symlink_metadata().is_ok() {
        return fail(
            "standards",
            format!("ns no longer keeps {OLD}; run `ns init` for a first {PATH}, move what you want to keep there, point AGENTS.md to it instead of {OLD}, then delete {OLD} and give {PATH} an owner in `CODEOWNERS`"),
        );
    }
    if root.join(PATH).is_file() {
        pass("standards", PATH)
    } else {
        fail(
            "standards",
            format!("{PATH} is missing; run `ns init`, then commit it"),
        )
    }
}

/// The review page must not be where `ns` no longer reads it, nor be tracked under a name in another
/// case: a disk that ignores case finds that one, but the VCS, which a review reads it with, does
/// not. A repository may have none.
fn review(root: &Path) -> Check {
    const PATH: &str = review_page::PATH;
    const OLD: &str = review_page::OLD_PATH;
    let has = |path: &str| root.join(path).symlink_metadata().is_ok();
    let tracked = match vcs::get().workspace_files_list(root) {
        Ok(tracked) => tracked,
        Err(e) => return fail("review", format!("{e:#}")),
    };
    let miscased = tracked
        .iter()
        .find(|f| f.as_str() != PATH && f.eq_ignore_ascii_case(PATH));
    if let Some(name) = miscased {
        let fix = if tracked.iter().any(|f| f == PATH) {
            format!("move what it says to {PATH}, delete {name}, then commit")
        } else {
            format!("rename it to {PATH}, then commit it")
        };
        return fail(
            "review",
            format!("{name} is not read under that name; {fix}"),
        );
    }
    if has(OLD) {
        fail(
            "review",
            format!("{OLD} is no longer read; move what it says to {PATH}, delete {OLD}, give {PATH} an owner in `CODEOWNERS`, then commit"),
        )
    } else if has(PATH) {
        pass("review", PATH)
    } else {
        pass(
            "review",
            format!("there is no {PATH}, so a review has only its own rules"),
        )
    }
}

/// No page may still hold a line of its first version that asks to be replaced: a session reads the
/// page and learns nothing from it. A repository may have no page about deploys, but one it has
/// lists the commands a person must authorize.
fn pages(root: &Path, layer: Layer) -> Check {
    const NAME: &str = "pages";
    const DEPLOY: &str = deploy_page::PATH;
    let unfilled = match init::pages_unfilled(root, layer) {
        Ok(unfilled) => unfilled,
        Err(e) => return fail(NAME, format!("{e:#}")),
    };
    if !unfilled.is_empty() {
        let list: Vec<String> = unfilled
            .iter()
            .map(|(page, lines)| {
                let lines: Vec<String> = lines.iter().map(usize::to_string).collect();
                format!("{page} on line {}", lines.join(", "))
            })
            .collect();
        return fail(
            NAME,
            format!(
                "text to replace is left in {}; write there what it asks for, then commit it, or ask a session to set the repository up with the `ns-setup` skill, which `ns self install` installs",
                list.join("; ")
            ),
        );
    }
    if deploy_page::exists(root) {
        match deploy_page::guard_fault(root) {
            Ok(None) => pass(NAME, "each is filled in"),
            Ok(Some(fault)) => fail(NAME, fault),
            Err(e) => fail(NAME, format!("{e:#}")),
        }
    } else {
        pass(
            NAME,
            format!("each is filled in; there is no {DEPLOY}, so if the project deploys or publishes anything, run `ns init --deploys yes`"),
        )
    }
}

/// Each signal must be a command. It is not run: `ns signal run --dry-run` does that. A project that
/// names none gets no check, since many run nothing.
fn signals(root: &Path) -> Option<Check> {
    const NAME: &str = "signals";
    match manifest::signals_read(root) {
        Ok(signals) if signals.is_empty() => None,
        Ok(signals) => {
            let names: Vec<&str> = signals.iter().map(|s| s.name.as_str()).collect();
            Some(pass(NAME, names.join(", ")))
        }
        Err(e) => Some(fail(NAME, format!("{e:#}"))),
    }
}

/// The nights of the scan must be days of the week. A project that asks for no scan gets no check.
fn scan(root: &Path) -> Option<Check> {
    const NAME: &str = "scan";
    match manifest::scan_nights_read(root) {
        Ok(nights) if nights.is_empty() => None,
        Ok(nights) => {
            let nights: Vec<String> = nights.iter().map(|n| n.to_string()).collect();
            Some(pass(NAME, nights.join(", ")))
        }
        Err(e) => Some(fail(NAME, format!("{e:#}"))),
    }
}

/// No page `ns` wrote a first version of may send a session to a skill that is gone. No check when none
/// does.
fn skill_names(root: &Path) -> Option<Check> {
    let mut stale = Vec::new();
    for page in init::pages_written() {
        let Ok(text) = std::fs::read(root.join(page)) else {
            continue;
        };
        let text = String::from_utf8_lossy(&text);
        for old in retired_skill::named_in(&text) {
            let new = retired_skill::replacement(old).unwrap_or_default();
            stale.push(format!("{page} names `{old}`, which is `{new}` now"));
        }
        let stages = instructions::line_find(&text, "- **Stages**");
        if stages.is_some_and(lists_verify) {
            stale.push(format!(
                "{page} names a stage `verify`, which is part of `ns-sdlc-review` now"
            ));
        }
    }
    (!stale.is_empty()).then(|| {
        let stale = stale.join("; ");
        fail(
            "skill names",
            format!("{stale}; change the names, then commit"),
        )
    })
}

/// Whether the line lists `verify` next to a stage, so prose that says to verify something does not.
fn lists_verify(line: &str) -> bool {
    let line = line.replace(['`', '.', ':'], "").replace(" and ", ",");
    let items: Vec<&str> = line
        .split(',')
        .flat_map(|item| item.split(" to "))
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .collect();
    let is_stage = |item: &str| crate::skill::stages().any(|stage| stage == item);
    items.windows(2).any(|pair| {
        (pair[0] == "verify" && is_stage(pair[1])) || (is_stage(pair[0]) && pair[1] == "verify")
    })
}

/// Each policy must be filled in and name stages that exist, or no stage works to it. A project with
/// none gets no check, since most have none.
fn policies(root: &Path) -> Option<Check> {
    const NAME: &str = "policies";
    let pages = match policies::read(root) {
        Ok(pages) if pages.is_empty() => return None,
        Ok(pages) => pages,
        Err(e) => return Some(fail(NAME, format!("{e:#}"))),
    };
    let problems: Vec<String> = pages
        .iter()
        .map(|page| (&page.path, page.problems()))
        .filter(|(_, problems)| !problems.is_empty())
        .map(|(path, problems)| format!("{path}: {}", problems.join(", ")))
        .collect();
    Some(if problems.is_empty() {
        let paths: Vec<&str> = pages.iter().map(|page| page.path.as_str()).collect();
        pass(NAME, paths.join(", "))
    } else {
        fail(
            NAME,
            format!(
                "{}; correct each page with its owner, then commit it, or delete a page the project does not need",
                problems.join("; ")
            ),
        )
    })
}
