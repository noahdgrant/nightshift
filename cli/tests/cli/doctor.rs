use crate::common::{labels_json, script, Repo};

use assert_cmd::Command;
use serde_json::Value;

const ALL_LABELS: [&str; 28] = [
    "status:needs-triage",
    "status:needs-define",
    "status:needs-repro",
    "status:needs-info",
    "status:ready-for-agent",
    "status:wait",
    "status:in-progress",
    "status:stuck",
    "status:waiting-for-human",
    "status:split",
    "status:wontfix",
    "type:feat",
    "type:fix",
    "type:docs",
    "type:refactor",
    "type:test",
    "type:perf",
    "type:ci",
    "type:build",
    "type:chore",
    "type:style",
    "type:revert",
    "priority:critical",
    "priority:high",
    "priority:medium",
    "priority:low",
    "accepted-with-findings",
    "needs-human-merge",
];

/// The check of each convention, which the factory has.
const CHECKS: [&str; 3] = ["Conventional Commit title", "Closes a unit", "One commit"];

/// Every setting at its default, as `ns repository sync` writes it.
fn every_setting() -> &'static str {
    static WRITTEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    WRITTEN.get_or_init(|| {
        let repo = Repo::bare();
        let file = repo.path.join(".nightshift/nightshift.toml");
        let pin = format!(
            "version = \"{}\"\nlayer = \"factory\"\n",
            env!("CARGO_PKG_VERSION")
        );
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, &pin).unwrap();
        assert_cmd::Command::cargo_bin("ns")
            .unwrap()
            .args(["repository", "sync"])
            .current_dir(&repo.path)
            .assert()
            .success();
        let text = std::fs::read_to_string(file).unwrap();
        text.strip_prefix(&pin).unwrap().to_string()
    })
}

/// A repository whose setup is complete, with a `gh` that is logged in as `octo`, a `claude` that
/// starts, and a config that names no account. Each test breaks one thing.
struct Setup {
    repo: Repo,
}

impl Setup {
    fn new() -> Setup {
        let repo = Repo::bare();
        let setup = Setup { repo };
        std::fs::create_dir_all(setup.repo.path.join(".nightshift")).unwrap();
        setup.pin(env!("CARGO_PKG_VERSION"));
        setup.repo.set_check("scripts/ci-local.sh");
        setup.labels(&ALL_LABELS);
        setup.protection(Some(&CHECKS));
        setup.workflow(true);
        setup.standards();
        setup.instructions("the rules\n");
        setup.repo.hooks_commit();
        crate::run::codeowners_set(&setup.repo, "* @octo\n");
        setup.gh_login("octo");
        setup.claude("echo 2.0.0");
        setup
    }

    /// The hooks a repository with only the framework has, and no other.
    fn framework_hooks(&self) {
        let hook = |name: &str| {
            let command = format!("command -v ns >/dev/null 2>&1 && ns hook run {name} || true");
            serde_json::json!([{ "hooks": [{ "type": "command", "command": command }] }])
        };
        let merges = |matcher: &str| {
            let mut group = hook("pre-tool")[0].clone();
            group["matcher"] = matcher.into();
            group
        };
        let hooks = serde_json::json!({
            "PreToolUse": [merges("Bash"), merges("mcp__.*[Mm]erge.*")],
            "UserPromptSubmit": hook("prompt"),
            "Stop": hook("finish"),
        });
        std::fs::write(
            self.repo.path.join(".claude/settings.json"),
            serde_json::json!({ "hooks": hooks }).to_string(),
        )
        .unwrap();
    }

    fn tmp(&self) -> &std::path::Path {
        self.repo.path.parent().unwrap()
    }

    fn bin(&self) -> std::path::PathBuf {
        let bin = self.tmp().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        bin
    }

    /// The pin, with every setting at its default.
    fn pin(&self, version: &str) {
        std::fs::write(
            self.repo.path.join(".nightshift/nightshift.toml"),
            format!(
                "version = \"{version}\"\nlayer = \"factory\"\n{}",
                every_setting()
            ),
        )
        .unwrap();
    }

    /// Replaces `from` with `to` in `.nightshift/nightshift.toml`, which must hold `from`.
    fn manifest_edit(&self, from: &str, to: &str) {
        let file = self.repo.path.join(".nightshift/nightshift.toml");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains(from), "{text}");
        std::fs::write(file, text.replace(from, to)).unwrap();
    }

    fn labels(&self, names: &[&str]) {
        std::fs::write(self.tmp().join("labels.json"), labels_json(names)).unwrap();
    }

    /// The default branch's protection: none, or the status checks it requires.
    fn protection(&self, required: Option<&[&str]>) {
        let path = self.tmp().join("protection.json");
        match required {
            None => {
                let _ = std::fs::remove_file(path);
            }
            Some(names) => {
                let json: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
                std::fs::write(
                    path,
                    format!(
                        r#"{{"required_status_checks":{{"contexts":[{}]}}}}"#,
                        json.join(",")
                    ),
                )
                .unwrap();
            }
        }
    }

    /// The active rules that apply to the default branch: none, or a rule requiring these checks.
    fn ruleset(&self, required: Option<&[&str]>) {
        let path = self.tmp().join("rules.json");
        match required {
            None => {
                let _ = std::fs::remove_file(path);
            }
            Some(names) => {
                let json: Vec<String> = names
                    .iter()
                    .map(|n| format!(r#"{{"context":"{n}"}}"#))
                    .collect();
                std::fs::write(
                    path,
                    format!(
                        r#"[{{"type":"pull_request","parameters":{{}}}},{{"type":"required_status_checks","parameters":{{"required_status_checks":[{}]}}}}]"#,
                        json.join(",")
                    ),
                )
                .unwrap();
            }
        }
    }

    /// The workflow of each convention, or none.
    fn workflow(&self, present: bool) {
        let dir = self.repo.path.join(".github/workflows");
        for (file, check) in ["pr-title", "closes-unit", "one-commit"].iter().zip(CHECKS) {
            let path = dir.join(format!("{file}.yml"));
            if present {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(path, format!("on: [pull_request, merge_group]\njobs:\n  a:\n    name: {check}\n    runs-on: x\n    steps: [{{ run: a }}]\n")).unwrap();
            } else {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    fn standards(&self) {
        std::fs::create_dir_all(self.repo.path.join("docs")).unwrap();
        std::fs::write(
            self.repo.path.join("docs/CODING_STANDARDS.md"),
            "the repository's own\n",
        )
        .unwrap();
    }

    fn instructions(&self, text: &str) {
        std::fs::write(self.repo.path.join("AGENTS.md"), text).unwrap();
    }

    fn gh_login(&self, login: &str) {
        script(
            &self.bin(),
            "gh",
            &format!(
                "case \"$1 $2\" in\n  \"label list\") cat \"{}\";;\n  \"api orgs/{{owner}}/issue-types\") cat \"{}\";;\n  \"api user\") echo '{{\"login\":\"{login}\"}}';;\n  \"api repos/{{owner}}/{{repo}}\") echo '{{\"default_branch\":\"main\"}}';;\n  \"api repos/{{owner}}/{{repo}}/branches/main/protection\") if [ -f \"{p}\" ]; then cat \"{p}\"; else echo 'gh: Branch not protected (HTTP 404)' >&2; exit 1; fi;;\n  \"api --paginate\") if [ -f \"{r}\" ]; then echo \"[$(cat \"{r}\")]\"; else echo '[[]]'; fi;;\n  \"api graphql\") echo '{{\"data\":{{\"repository\":{{\"mergeQueue\":{{\"id\":\"q\"}}}}}}}}';;\nesac",
                self.tmp().join("labels.json").display(),
                self.tmp().join("types.json").display(),
                p = self.tmp().join("protection.json").display(),
                r = self.tmp().join("rules.json").display()
            ),
        );
    }

    fn native_types(&self) {
        std::fs::write(
            self.tmp().join("types.json"),
            r#"[{"name":"Task"},{"name":"Bug"},{"name":"Feature"}]"#,
        )
        .unwrap();
    }

    fn gh_down(&self) {
        script(&self.bin(), "gh", "echo 'bad credentials' >&2; exit 1");
    }

    fn claude(&self, body: &str) {
        script(&self.bin(), "claude", body);
    }

    fn account(&self, name: &str) {
        std::fs::write(
            self.tmp().join("config.toml"),
            format!("[forge.github]\naccount = \"{name}\"\n"),
        )
        .unwrap();
    }

    /// Commits the whole setup and checks it out a second time, on a branch of its own.
    fn checkout_add(&self) -> std::path::PathBuf {
        let (main, dir) = (&self.repo.path, self.tmp().join("elsewhere"));
        crate::common::git(main, &["add", "-A"]);
        crate::common::git(main, &["commit", "-q", "-m", "set up"]);
        let at = dir.to_string_lossy();
        crate::common::git(main, &["worktree", "add", "-q", "-b", "other", &at]);
        dir
    }

    fn doctor(&self) -> (bool, Value) {
        self.doctor_in(&self.repo.path)
    }

    fn doctor_in(&self, dir: &std::path::Path) -> (bool, Value) {
        let out = Command::cargo_bin("ns")
            .unwrap()
            .args(["doctor"])
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    self.bin().display(),
                    std::env::var("PATH").unwrap()
                ),
            )
            .env("NS_CONFIG", self.tmp().join("config.toml"))
            .env("XDG_CONFIG_HOME", self.tmp().join("xdg"))
            .env_remove("GH_TOKEN")
            .current_dir(dir)
            .output()
            .unwrap();
        let ok = out.status.success();
        (ok, serde_json::from_slice(&out.stdout).unwrap())
    }
}

fn check<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap()
}

/// The names of the checks that failed.
fn failed(report: &Value) -> Vec<&str> {
    let checks = report["checks"].as_array().unwrap().iter();
    checks
        .filter(|c| c["ok"] == false)
        .map(|c| c["name"].as_str().unwrap())
        .collect()
}

/// Asserts that only the check `name` failed, and that its detail contains `fix`.
fn only_fails(setup: &Setup, name: &str, fix: &str) {
    let (ok, report) = setup.doctor();
    assert!(!ok, "{report}");
    assert_eq!(report["ok"], false);
    for c in report["checks"].as_array().unwrap() {
        assert_eq!(c["ok"], c["name"] != name, "{report}");
    }
    let detail = check(&report, name)["detail"].as_str().unwrap();
    assert!(detail.contains(fix), "{detail}");
}

#[test]
fn a_complete_setup_passes_every_check() {
    let setup = Setup::new();
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    assert_eq!(report["ok"], true);
    let names: Vec<_> = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "pin",
            "layer",
            "harness",
            "checks",
            "instructions",
            "standards",
            "review",
            "pages",
            "tools",
            "settings",
            "hooks",
            "containment",
            "sessions",
            "forge",
            "labels",
            "protection",
            "workflow",
            "codeowners",
            "runner",
            "notify",
            "env"
        ]
    );
    assert_eq!(check(&report, "runner")["detail"], "not installed");
    assert_eq!(check(&report, "notify")["detail"], "not set");
    let containment = check(&report, "containment")["detail"].as_str().unwrap();
    assert!(containment.contains("auto mode"), "{containment}");
    assert!(containment.contains("No sandbox"), "{containment}");
    assert_eq!(
        check(&report, "tools")["detail"],
        "`check.tools` in nightshift.toml is not set, so no tool is checked"
    );
    assert_eq!(check(&report, "pin")["detail"], env!("CARGO_PKG_VERSION"));
    assert_eq!(check(&report, "hooks")["detail"], "claude: installed");
    assert_eq!(
        check(&report, "settings")["detail"],
        "every setting ns reads is in .nightshift/nightshift.toml"
    );
}

#[test]
fn a_page_that_still_holds_its_placeholder_text_fails_the_pages_check() {
    let setup = Setup::new();
    let page = setup.repo.path.join("docs/agents/stack.md");
    std::fs::create_dir_all(page.parent().unwrap()).unwrap();
    std::fs::write(
        &page,
        "# Stack\n\nReplace this with the languages, frameworks and tools the repository uses.\n",
    )
    .unwrap();
    only_fails(&setup, "pages", "docs/agents/stack.md on line 3;");
    std::fs::write(&page, "# Stack\n\nRust.\n").unwrap();
    assert!(setup.doctor().0);
}

#[test]
fn a_repository_with_only_the_framework_is_checked_for_nothing_of_the_factory() {
    let setup = Setup::new();
    let file = setup.repo.path.join(".nightshift/nightshift.toml");
    std::fs::write(
        &file,
        format!(
            "version = \"{}\"\nlayer = \"framework\"\nharness = [\"claude\"]\n[check]\nbefore_finish = true\nbefore_merge = true\ntools_timeout_seconds = 30\n[init]\ntemplates = true\n",
            env!("CARGO_PKG_VERSION")
        ),
    )
    .unwrap();
    setup.framework_hooks();
    setup.workflow(false);
    setup.gh_down();
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    let names: Vec<_> = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "pin",
            "layer",
            "harness",
            "checks",
            "instructions",
            "standards",
            "review",
            "pages",
            "tools",
            "settings",
            "hooks"
        ]
    );
    assert_eq!(check(&report, "layer")["detail"], "framework");
}

#[test]
fn a_manifest_that_names_no_layer_is_checked_as_the_factory_and_told_to_name_it() {
    let setup = Setup::new();
    setup.manifest_edit("layer = \"factory\"\n", "");
    only_fails(&setup, "layer", "run `ns init --factory` to record that");
    let (_, report) = setup.doctor();
    assert_eq!(check(&report, "labels")["ok"], true, "{report}");
}

#[test]
fn a_layer_ns_does_not_know_fails_the_layer() {
    let setup = Setup::new();
    setup.manifest_edit("layer = \"factory\"", "layer = \"all\"");
    only_fails(&setup, "layer", "is not \"framework\" or \"factory\"");
}

#[test]
fn a_repository_never_set_up_is_told_both_ways_to_set_it_up() {
    let setup = Setup::new();
    std::fs::remove_file(setup.repo.path.join(".nightshift/nightshift.toml")).unwrap();
    let (ok, report) = setup.doctor();
    assert!(!ok);
    let detail = check(&report, "layer")["detail"].as_str().unwrap();
    assert!(
        detail.contains("run `ns init`") && detail.contains("`ns init --factory`"),
        "{detail}"
    );
}

#[test]
fn a_settings_file_missing_a_key_or_holding_one_no_longer_read_fails_the_settings_check() {
    let setup = Setup::new();
    let file = setup.repo.path.join(".nightshift/nightshift.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let text = text
        .replace("max_attempts = 3\n", "")
        .replace("[ship]\n", "[ship]\nold_knob = 1\n");
    std::fs::write(&file, text).unwrap();
    only_fails(
        &setup,
        "settings",
        "missing: run.max_attempts; no longer read: ship.old_knob; run `ns repository sync`, then commit .nightshift/nightshift.toml",
    );
}

#[test]
fn a_run_env_value_naming_an_unknown_placeholder_fails_the_env_check() {
    let setup = Setup::new();
    let file = setup.repo.path.join(".nightshift/nightshift.toml");
    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str("\n[run.env]\nSCCACHE_BASEDIRS = \"{workspace}\"\nIOF_UNIT = \"{units}\"\n");
    std::fs::write(&file, text).unwrap();
    only_fails(
        &setup,
        "env",
        "`run.env.IOF_UNIT` names `{units}`, which is not `{unit}`, `{workspace}` or `{env:NAME}`",
    );
}

fn notify_set(setup: &Setup, command: &str) {
    let file = setup.tmp().join("config.toml");
    let mut text = std::fs::read_to_string(&file).unwrap_or_default();
    text.push_str(&format!("[notify]\ncommand = \"{command}\"\n"));
    std::fs::write(file, text).unwrap();
}

#[test]
fn a_notify_command_whose_program_exists_passes() {
    let setup = Setup::new();
    script(&setup.bin(), "tell-me", "exit 0");
    notify_set(&setup, "tell-me --loud");
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    assert_eq!(check(&report, "notify")["detail"], "tell-me");
}

#[test]
fn a_notify_command_given_as_a_path_that_exists_passes() {
    let setup = Setup::new();
    notify_set(&setup, "/bin/sh -c true");
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
}

#[test]
fn a_notify_command_whose_program_is_missing_fails_and_names_it() {
    let setup = Setup::new();
    notify_set(&setup, "no-such-notifier --loud");
    only_fails(&setup, "notify", "no-such-notifier");
}

#[test]
fn missing_supervise_hooks_fail_and_say_to_sync() {
    let setup = Setup::new();
    std::fs::remove_file(setup.repo.path.join(".claude/settings.json")).unwrap();
    only_fails(&setup, "hooks", "run `ns repository sync`, then commit");
}

#[test]
fn supervise_hooks_an_older_ns_wrote_fail_and_say_to_sync() {
    let setup = Setup::new();
    std::fs::write(
        setup.repo.path.join(".claude/settings.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"ns hook orient"}]}]}}"#,
    )
    .unwrap();
    only_fails(&setup, "hooks", "differ from this version's");
}

fn hooks_off(setup: &Setup) {
    let file = setup.repo.path.join(".nightshift/nightshift.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(file, text.replace("\nhooks = true\n", "\nhooks = false\n")).unwrap();
}

fn before_finish_off(setup: &Setup) {
    let file = setup.repo.path.join(".nightshift/nightshift.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let off = text.replace("\nbefore_finish = true\n", "\nbefore_finish = false\n");
    assert_ne!(off, text);
    std::fs::write(file, off).unwrap();
}

fn before_merge_off(setup: &Setup) {
    setup.manifest_edit("\nbefore_merge = true\n", "\nbefore_merge = false\n");
}

#[test]
fn a_missing_hook_that_holds_merges_fails_and_says_so() {
    let setup = Setup::new();
    hooks_off(&setup);
    before_finish_off(&setup);
    std::fs::remove_file(setup.repo.path.join(".claude/settings.json")).unwrap();
    only_fails(
        &setup,
        "hooks",
        "the hooks of claude that hold a merge that must wait are missing",
    );
}

#[test]
fn a_missing_hook_for_the_deploy_page_fails_and_says_so() {
    let setup = Setup::new();
    hooks_off(&setup);
    before_finish_off(&setup);
    before_merge_off(&setup);
    let page = setup.repo.path.join("docs/agents/deploy.md");
    std::fs::create_dir_all(page.parent().unwrap()).unwrap();
    std::fs::write(page, "# Deploy\n\n```guarded\nmerge: release\n```\n").unwrap();
    std::fs::remove_file(setup.repo.path.join(".claude/settings.json")).unwrap();
    let (_, report) = setup.doctor();
    let detail = check(&report, "hooks")["detail"].as_str().unwrap();
    assert!(
        detail.contains("ask before what the deploy page guards are missing"),
        "{detail}"
    );
}

#[test]
fn a_missing_hook_that_holds_a_session_to_the_checks_fails_and_says_so() {
    let setup = Setup::new();
    hooks_off(&setup);
    before_merge_off(&setup);
    std::fs::remove_file(setup.repo.path.join(".claude/settings.json")).unwrap();
    only_fails(
        &setup,
        "hooks",
        "the hooks of claude that tell a session to run the checks before it finishes are missing",
    );
}

#[test]
fn a_hooks_setting_that_is_not_true_or_false_fails_the_hooks() {
    let setup = Setup::new();
    let file = setup.repo.path.join(".nightshift/nightshift.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(file, text.replace("\nhooks = true\n", "\nhooks = 1\n")).unwrap();
    only_fails(&setup, "hooks", "`supervise.hooks`");
}

#[test]
fn settings_that_are_not_json_fail_the_hooks() {
    let setup = Setup::new();
    std::fs::write(setup.repo.path.join(".claude/settings.json"), "{").unwrap();
    only_fails(&setup, "hooks", "is not valid JSON");
}

#[test]
fn hooks_turned_off_and_absent_pass() {
    let setup = Setup::new();
    hooks_off(&setup);
    before_merge_off(&setup);
    before_finish_off(&setup);
    std::fs::remove_file(setup.repo.path.join(".claude/settings.json")).unwrap();
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    assert_eq!(check(&report, "hooks")["detail"], "turned off");
}

#[test]
fn hooks_turned_off_but_still_installed_fail() {
    let setup = Setup::new();
    hooks_off(&setup);
    before_finish_off(&setup);
    only_fails(&setup, "hooks", "run `ns repository sync`, then commit");
}

#[test]
fn a_pin_to_another_version_fails_and_says_to_upgrade() {
    let setup = Setup::new();
    setup.pin("9.9.9");
    only_fails(&setup, "pin", "ns pin set");
}

#[test]
fn a_repository_that_is_not_pinned_fails_the_pin_and_says_to_init() {
    let setup = Setup::new();
    setup.manifest_edit(
        &format!("version = \"{}\"\n", env!("CARGO_PKG_VERSION")),
        "",
    );
    only_fails(&setup, "pin", "ns init");
}

#[test]
fn a_harness_that_cannot_be_started_fails() {
    let setup = Setup::new();
    setup.claude("exit 1");
    only_fails(&setup, "harness", "claude cannot be started");
}

/// A `claude` that opens each session with `tools` and `memory`.
fn claude_opening(setup: &Setup, tools: &str, memory: &str) {
    setup.claude(&format!(
        r#"[ "$1" = --version ] && echo 2.0.0 && exit
cat >/dev/null
echo '{{"type":"system","subtype":"init","tools":{tools},"memory_paths":{memory},"permissionMode":"plan"}}'"#
    ));
}

#[test]
fn a_claude_whose_headless_sessions_are_bare_fails_and_says_what_to_do() {
    let setup = Setup::new();
    claude_opening(&setup, r#"["Bash","Edit","Read"]"#, "null");
    only_fails(&setup, "sessions", "Unset CLAUDE_CODE_SIMPLE");
}

#[test]
fn a_claude_that_starts_sessions_in_full_or_does_not_say_passes() {
    let setup = Setup::new();
    for (tools, detail) in [
        (
            r#"["Bash","Edit","Read","Skill","Write"]"#,
            "claude: a headless session gets",
        ),
        ("null", "claude: not checked: "),
        // A full session whose `agent` setting names an agent with these tools.
        (r#"["Read","Edit","Bash"]"#, "claude: not checked: "),
    ] {
        claude_opening(&setup, tools, r#"{"auto":"/m/"}"#);
        let (ok, report) = setup.doctor();
        assert!(ok, "{report}");
        let said = check(&report, "sessions")["detail"].as_str().unwrap();
        assert!(said.starts_with(detail), "{said}");
    }
}

#[test]
fn a_harness_the_manifest_names_wrongly_fails_only_the_harness() {
    let setup = Setup::new();
    setup.manifest_edit("harness = [\"claude\"]", "harness = [\"vim\"]");
    only_fails(&setup, "harness", "no harness named vim");
}

#[test]
fn a_forge_that_does_not_answer_fails_and_says_how_to_name_the_account() {
    let setup = Setup::new();
    setup.gh_down();
    let (ok, report) = setup.doctor();
    assert!(!ok);
    let forge = check(&report, "forge");
    assert_eq!(forge["ok"], false);
    assert!(forge["detail"]
        .as_str()
        .unwrap()
        .contains("ns forge set github"));
}

#[test]
fn the_forge_login_must_be_the_account_the_config_names() {
    let setup = Setup::new();
    setup.account("someone-else");
    // `gh auth token` is answered by the fake as an api call that is not `api user`.
    only_fails(&setup, "forge", "ns forge set github");
}

#[test]
fn the_forge_passes_when_the_login_is_the_account_the_config_names() {
    let setup = Setup::new();
    setup.account("octo");
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    assert_eq!(check(&report, "forge")["detail"], "octo");
}

#[test]
fn an_empty_checks_file_fails_and_says_where_to_put_the_command() {
    let setup = Setup::new();
    std::fs::write(setup.repo.path.join(".nightshift/check"), "\n").unwrap();
    only_fails(&setup, "checks", ".nightshift/check");
}

#[test]
fn a_missing_label_fails_and_says_to_init() {
    let setup = Setup::new();
    setup.labels(&ALL_LABELS[1..]);
    only_fails(&setup, "labels", "status:needs-triage");
    let (_, report) = setup.doctor();
    assert!(check(&report, "labels")["detail"]
        .as_str()
        .unwrap()
        .contains("ns init --factory"));
}

#[test]
fn on_a_repository_with_native_types_the_feat_and_fix_labels_are_not_expected() {
    let setup = Setup::new();
    setup.native_types();
    let without: Vec<&str> = ALL_LABELS
        .iter()
        .copied()
        .filter(|l| *l != "type:feat" && *l != "type:fix")
        .collect();
    setup.labels(&without);
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    assert_eq!(check(&report, "labels")["ok"], true, "{report}");
}

#[test]
fn on_a_repository_with_native_types_the_other_type_labels_are_still_expected() {
    let setup = Setup::new();
    setup.native_types();
    let without: Vec<&str> = ALL_LABELS
        .iter()
        .copied()
        .filter(|l| *l != "type:feat" && *l != "type:refactor")
        .collect();
    setup.labels(&without);
    only_fails(&setup, "labels", "type:refactor");
}

#[test]
fn without_native_types_the_feat_label_is_expected() {
    let setup = Setup::new();
    let without: Vec<&str> = ALL_LABELS
        .iter()
        .copied()
        .filter(|l| *l != "type:feat")
        .collect();
    setup.labels(&without);
    only_fails(&setup, "labels", "type:feat");
}

#[test]
fn a_missing_needs_human_merge_label_fails() {
    let setup = Setup::new();
    setup.labels(&ALL_LABELS[..ALL_LABELS.len() - 1]);
    only_fails(&setup, "labels", "needs-human-merge");
}

#[test]
fn doctor_changes_nothing() {
    let setup = Setup::new();
    setup.pin("9.9.9");
    setup.doctor();
    let status = crate::common::git(&setup.repo.path, &["status", "--porcelain", "-uall"]);
    assert_eq!(
        status.trim(),
        "?? .github/workflows/closes-unit.yml\n?? .github/workflows/one-commit.yml\n?? .github/workflows/pr-title.yml\n?? .nightshift/nightshift.toml\n?? AGENTS.md\n?? docs/CODING_STANDARDS.md"
    );
}

#[test]
fn a_setup_only_a_linked_worktree_has_passes_there_and_not_in_the_main_checkout() {
    let setup = Setup::new();
    let dir = setup.checkout_add();
    let main = &setup.repo.path;
    crate::common::git(main, &["rm", "-q", "-r", "."]);
    crate::common::git(main, &["commit", "-q", "-m", "drop the setup"]);
    let (ok, report) = setup.doctor_in(&dir);
    assert!(ok, "{report}");
    assert_eq!(check(&report, "layer")["detail"], "factory");
    let (ok, report) = setup.doctor();
    assert!(!ok, "{report}");
    assert_eq!(
        failed(&report),
        [
            "pin",
            "layer",
            "checks",
            "instructions",
            "standards",
            "settings"
        ]
    );
}

#[test]
fn a_setup_broken_only_in_a_linked_worktree_fails_there_and_not_in_the_main_checkout() {
    let setup = Setup::new();
    let dir = setup.checkout_add();
    let file = dir.join(".nightshift/nightshift.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let broken = text
        .replace(env!("CARGO_PKG_VERSION"), "9.9.9")
        .replace("start = \"22:00\"", "start = \"late\"")
        + "\n[run.env]\nA = \"{unknown}\"\n";
    std::fs::write(&file, broken).unwrap();
    std::fs::write(dir.join(".nightshift/check"), "").unwrap();
    std::fs::write(dir.join(".claude/settings.json"), "{}").unwrap();
    std::fs::remove_file(dir.join("AGENTS.md")).unwrap();
    std::fs::remove_file(dir.join("docs/CODING_STANDARDS.md")).unwrap();
    std::fs::remove_file(dir.join(".github/workflows/pr-title.yml")).unwrap();
    crate::common::git(&dir, &["rm", "-q", ".github/CODEOWNERS"]);
    crate::common::git(&dir, &["commit", "-q", "-m", "drop the owners"]);
    let (ok, report) = setup.doctor_in(&dir);
    assert!(!ok, "{report}");
    assert_eq!(
        failed(&report),
        [
            "pin",
            "checks",
            "instructions",
            "standards",
            "hooks",
            "workflow",
            "codeowners",
            "runner",
            "env"
        ],
        "{report}"
    );
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
}

#[test]
fn an_installed_runner_is_compared_with_the_main_checkout_from_a_linked_worktree() {
    let setup = Setup::new();
    let dir = setup.checkout_add();
    setup.manifest_edit("start = \"22:00\"", "start = \"late\"");
    let (ok, report) = setup.doctor_in(&dir);
    assert!(ok, "{report}");
    assert_eq!(check(&report, "runner")["detail"], "not installed");
    setup.manifest_edit("start = \"late\"", "start = \"22:00\"");
    script(&setup.bin(), "systemctl", "exit 0");
    let path = std::env::var("PATH").unwrap();
    Command::cargo_bin("ns")
        .unwrap()
        .args(["runner", "install"])
        .env("PATH", format!("{}:{path}", setup.bin().display()))
        .env("XDG_CONFIG_HOME", setup.tmp().join("xdg"))
        .env("NS_DEV", "1")
        .current_dir(&setup.repo.path)
        .assert()
        .success();
    let (ok, report) = setup.doctor_in(&dir);
    assert!(ok, "{report}");
    assert_eq!(check(&report, "runner")["detail"], "installed");
    setup.manifest_edit("start = \"22:00\"", "start = \"23:00\"");
    let (_, report) = setup.doctor_in(&dir);
    assert_eq!(failed(&report), ["runner"], "{report}");
    setup.manifest_edit("start = \"23:00\"", "start = \"late\"");
    let (_, report) = setup.doctor_in(&dir);
    assert_eq!(failed(&report), ["runner"], "{report}");
}

#[test]
fn an_unreadable_manifest_fails_the_pin_and_the_harness_and_says_to_init() {
    let setup = Setup::new();
    std::fs::write(
        setup.repo.path.join(".nightshift/nightshift.toml"),
        "= not toml",
    )
    .unwrap();
    let (ok, report) = setup.doctor();
    assert!(!ok);
    for name in ["pin", "harness"] {
        let c = check(&report, name);
        assert_eq!(c["ok"], false, "{report}");
        assert!(
            c["detail"].as_str().unwrap().contains("ns init"),
            "{report}"
        );
    }
}

#[test]
fn an_unreadable_config_fails_the_forge_and_the_labels_and_says_how_to_fix_it() {
    let setup = Setup::new();
    std::fs::write(setup.tmp().join("config.toml"), "= not toml").unwrap();
    let (ok, report) = setup.doctor();
    assert!(!ok);
    let forge = check(&report, "forge");
    assert_eq!(forge["ok"], false, "{report}");
    assert!(forge["detail"]
        .as_str()
        .unwrap()
        .contains("ns forge set github"));
    let labels = check(&report, "labels");
    assert_eq!(labels["ok"], false, "{report}");
    assert!(labels["detail"]
        .as_str()
        .unwrap()
        .contains("ns init --factory"));
}

#[test]
fn an_unreadable_checks_file_fails_and_says_what_to_put_there() {
    let setup = Setup::new();
    let path = setup.repo.path.join(".nightshift/check");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    only_fails(&setup, "checks", "make .nightshift/check a file");
}

#[test]
fn a_forge_that_names_no_login_fails_and_says_how_to_name_the_account() {
    let setup = Setup::new();
    script(&setup.bin(), "gh", "echo '{}'");
    let (ok, report) = setup.doctor();
    assert!(!ok);
    let forge = check(&report, "forge");
    assert_eq!(forge["ok"], false);
    let detail = forge["detail"].as_str().unwrap();
    assert!(detail.contains("did not name the login"), "{detail}");
    assert!(detail.contains("ns forge set github"), "{detail}");
}

#[test]
fn a_forge_that_prints_invalid_json_fails_the_forge() {
    let setup = Setup::new();
    script(&setup.bin(), "gh", "echo 'nope'");
    let (_, report) = setup.doctor();
    let detail = check(&report, "forge")["detail"].as_str().unwrap();
    assert_eq!(check(&report, "forge")["ok"], false);
    assert!(detail.contains("invalid JSON"), "{detail}");
}

#[test]
fn labels_that_cannot_be_listed_fail_and_say_to_fix_the_forge_first() {
    let setup = Setup::new();
    script(
        &setup.bin(),
        "gh",
        "case \"$1 $2\" in\n  \"api user\") echo '{\"login\":\"octo\"}';;\n  \"label list\") echo 'boom' >&2; exit 1;;\n  \"api repos/{owner}/{repo}\") echo '{\"default_branch\":\"main\"}';;\n  \"api repos/{owner}/{repo}/branches/main/protection\") echo '{\"required_status_checks\":{\"contexts\":[\"Closes a unit\",\"One commit\",\"Conventional Commit title\"]}}';;\n  \"api --paginate\") echo '[[]]';;\n  *) echo 'boom' >&2; exit 1;;\nesac",
    );
    only_fails(
        &setup,
        "labels",
        "fix the forge check first, then run `ns init --factory`",
    );
}

#[test]
fn rules_that_cannot_be_read_fail_the_protection_and_say_to_fix_the_forge_first() {
    let setup = Setup::new();
    script(
        &setup.bin(),
        "gh",
        "case \"$1 $2\" in\n  \"api user\") echo '{\"login\":\"octo\"}';;\n  \"api repos/{owner}/{repo}\") echo '{\"default_branch\":\"main\"}';;\n  \"api repos/{owner}/{repo}/branches/main/protection\") echo '{\"required_status_checks\":{\"contexts\":[\"Closes a unit\",\"One commit\",\"Conventional Commit title\"]}}';;\n  *) echo 'boom' >&2; exit 1;;\nesac",
    );
    let (_, report) = setup.doctor();
    let detail = check(&report, "protection")["detail"].as_str().unwrap();
    assert_eq!(check(&report, "protection")["ok"], false);
    assert!(
        detail.contains("the rules of main cannot be read"),
        "{detail}"
    );
    assert!(detail.contains("reach the forge first"), "{detail}");
}

#[test]
fn every_harness_is_checked_and_the_first_that_fails_is_named() {
    let setup = Setup::new();
    setup.manifest_edit(
        "harness = [\"claude\"]",
        "harness = [\"claude\", \"claude\"]",
    );
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    assert_eq!(
        check(&report, "harness")["detail"],
        "claude 2.0.0, claude 2.0.0"
    );
    setup.claude("exit 1");
    only_fails(&setup, "harness", "claude cannot be started");
}

#[test]
fn a_default_branch_that_does_not_require_each_check_fails_naming_those_it_lacks() {
    type Required<'a> = Option<&'a [&'a str]>;
    let cases: [(Required, Required, &str); 4] = [
        (
            None,
            None,
            "Conventional Commit title, Closes a unit, One commit",
        ),
        (
            Some(&["build"]),
            Some(&["lint"]),
            "Conventional Commit title, Closes a unit, One commit",
        ),
        (
            Some(&["Closes a unit"]),
            None,
            "Conventional Commit title, One commit",
        ),
        (Some(&CHECKS[..1]), Some(&CHECKS[1..2]), "One commit"),
    ];
    for (protection, ruleset, missing) in cases {
        let setup = Setup::new();
        setup.protection(protection);
        setup.ruleset(ruleset);
        only_fails(
            &setup,
            "protection",
            &format!("main does not require the checks {missing}, so a change that breaks those conventions can merge; run `ns init --require-checks yes`"),
        );
    }
}

#[test]
fn the_checks_may_be_required_by_a_ruleset_the_classic_protection_or_both() {
    let with_others = [&["build"][..], &CHECKS].concat();
    for (protection, ruleset) in [
        (Some(&with_others[..]), None),
        (None, Some(&with_others[..])),
        (Some(&with_others[..2]), Some(&with_others[2..])),
    ] {
        let setup = Setup::new();
        setup.protection(protection);
        setup.ruleset(ruleset);
        let (ok, report) = setup.doctor();
        assert!(ok, "{report}");
        assert_eq!(check(&report, "protection")["detail"], "main");
    }
}

#[test]
fn a_required_check_that_does_not_report_in_the_merge_queue_fails_the_protection() {
    let setup = Setup::new();
    let path = setup.repo.path.join(".github/workflows/one-commit.yml");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(path, text.replace(", merge_group", "")).unwrap();
    only_fails(&setup, "protection", "main has a merge queue");
}

#[test]
fn the_framework_alone_is_checked_for_the_conventions_it_chose() {
    let setup = Setup::new();
    let manifest = |conventions: &str| {
        let text = format!(
            "version = \"{}\"\nlayer = \"framework\"\nharness = [\"claude\"]\n[conventions]\n{conventions}[check]\nbefore_finish = true\nbefore_merge = true\ntools_timeout_seconds = 30\n[init]\ntemplates = true\n",
            env!("CARGO_PKG_VERSION")
        );
        std::fs::write(setup.repo.path.join(".nightshift/nightshift.toml"), text).unwrap();
    };
    manifest("conventional_titles = false\ncloses_issue = false\none_commit = true\n");
    setup.framework_hooks();
    setup.instructions("- **One commit**: one\n");
    setup.protection(Some(&["One commit"]));
    let one = ".github/workflows/one-commit.yml";
    let remote = |address: &str| {
        let args = ["remote", "set-url", "origin", address];
        crate::common::git(&setup.repo.path, &args);
    };
    remote("git@github.com:o/r.git");
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    let detail = check(&report, "workflow")["detail"].as_str().unwrap();
    assert!(detail.contains("one-commit.yml does not call"), "{detail}");
    std::fs::remove_file(setup.repo.path.join(one)).unwrap();
    only_fails(&setup, "workflow", "one-commit.yml is missing");
    setup.workflow(true);
    setup.protection(None);
    only_fails(&setup, "protection", "the checks One commit, so");
    // A machine that cannot call the forge is no fault of the repository's; a forge that fails is.
    script(&setup.bin(), "gh", "echo 'run gh auth login' >&2; exit 4");
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    let detail = check(&report, "protection")["detail"].as_str().unwrap();
    assert!(detail.contains("run gh auth login"), "{detail}");
    setup.gh_down();
    only_fails(&setup, "protection", "reach the forge first");
    // With no forge there is nothing to require them, and it is not called.
    let called = setup.tmp().join("called");
    script(
        &setup.bin(),
        "gh",
        &format!("touch '{}'; exit 1", called.display()),
    );
    remote("https://gitlab.com/o/r.git");
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    let detail = check(&report, "protection")["detail"].as_str().unwrap();
    assert!(detail.contains("nothing enforces"), "{detail}");
    assert!(!called.exists());
    crate::common::git(&setup.repo.path, &["remote", "remove", "origin"]);
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    let detail = check(&report, "protection")["detail"].as_str().unwrap();
    assert!(detail.contains("nothing enforces"), "{detail}");
}

#[test]
fn a_protection_the_forge_cannot_read_fails_and_says_to_fix_the_forge_first() {
    let setup = Setup::new();
    setup.gh_down();
    let (_, report) = setup.doctor();
    let c = check(&report, "protection");
    assert_eq!(c["ok"], false, "{report}");
    assert!(c["detail"]
        .as_str()
        .unwrap()
        .contains("reach the forge first"));
}

#[test]
fn a_repository_without_the_workflows_fails_and_says_to_init() {
    let setup = Setup::new();
    setup.workflow(false);
    only_fails(
        &setup,
        "workflow",
        ".github/workflows/closes-unit.yml is missing",
    );
    let (_, report) = setup.doctor();
    assert!(check(&report, "workflow")["detail"]
        .as_str()
        .unwrap()
        .contains("run `ns init`"));
}

#[test]
fn a_check_of_the_repositorys_own_takes_the_place_of_the_one_init_writes() {
    let setup = Setup::new();
    let dir = setup.repo.path.join(".github/workflows");
    std::fs::remove_file(dir.join("closes-unit.yml")).unwrap();
    let example = "# closes_issue_check = { workflow = \".github/workflows/closes-issue.yml\", name = \"Closes an issue\" }";
    setup.manifest_edit(example, &example[2..]);
    setup.protection(Some(&[
        "Conventional Commit title",
        "Closes an issue",
        "One commit",
    ]));
    only_fails(
        &setup,
        "workflow",
        "closes-issue.yml, which `conventions.closes_issue_check` names, is missing",
    );
    let own = |name: &str| {
        let text = format!("on: [pull_request, merge_group]\njobs:\n  a:\n    name: {name}\n    runs-on: x\n    steps: [{{ run: a }}]\n");
        std::fs::write(dir.join("closes-issue.yml"), text).unwrap();
    };
    own("Another");
    only_fails(
        &setup,
        "workflow",
        "correct it, or name another in `conventions.closes_issue_check`",
    );
    own("Closes an issue");
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    let detail = check(&report, "workflow")["detail"].as_str().unwrap();
    assert!(
        detail.contains("closes-issue.yml") && !detail.contains("closes-issue.yml does not call"),
        "{detail}"
    );
    setup.protection(Some(&CHECKS));
    only_fails(&setup, "protection", "the checks Closes an issue, so");
    setup.manifest_edit("name = \"Closes an issue\"", "job = \"a\"");
    only_fails(&setup, "workflow", "`conventions.closes_issue_check`");
}

#[test]
fn a_workflow_that_still_cancels_or_runs_on_labels_fails_and_says_what_to_remove() {
    for old in [
        "on:\n  pull_request:\n    types: [opened, labeled]\n",
        "concurrency:\n  cancel-in-progress: true\n",
    ] {
        let setup = Setup::new();
        let path = setup.repo.path.join(".github/workflows/closes-unit.yml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("name: PR closes a unit\n{old}")).unwrap();
        only_fails(&setup, "workflow", "remove");
        let (_, report) = setup.doctor();
        let detail = check(&report, "workflow")["detail"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(
            detail.contains("labeled") && detail.contains("cancel-in-progress"),
            "{detail}"
        );
    }
}

#[test]
fn the_standards_file_an_older_ns_kept_fails_says_what_to_do_and_is_not_deleted() {
    let setup = Setup::new();
    let old = setup.repo.path.join(".nightshift/coding-standards.md");
    std::fs::write(&old, "old\n").unwrap();
    only_fails(
        &setup,
        "standards",
        "move what you want to keep there, point AGENTS.md to it instead of .nightshift/coding-standards.md, then delete",
    );
    assert!(old.exists());
}

#[test]
fn instructions_a_session_does_not_read_fail_and_say_to_init() {
    let setup = Setup::new();
    let claude = setup.repo.path.join("CLAUDE.md");
    std::fs::write(&claude, "mine\n").unwrap();
    only_fails(
        &setup,
        "instructions",
        "a claude session does not read AGENTS.md, so it follows none of the repository's rules; run `ns init`",
    );
    std::fs::write(&claude, "mine\n\n@AGENTS.md\n").unwrap();
    assert!(setup.doctor().0);
    std::fs::remove_file(setup.repo.path.join("AGENTS.md")).unwrap();
    std::os::unix::fs::symlink("gone.md", setup.repo.path.join("AGENTS.md")).unwrap();
    only_fails(&setup, "instructions", "repair the link");
}

#[test]
fn instructions_linked_out_of_the_repository_fail_when_init_wrote_no_convention() {
    let setup = Setup::new();
    let theirs = setup.tmp().join("shared.md");
    std::fs::write(&theirs, "theirs\n").unwrap();
    for name in ["AGENTS.md", "CLAUDE.md"] {
        let _ = std::fs::remove_file(setup.repo.path.join(name));
    }
    std::os::unix::fs::symlink(&theirs, setup.repo.path.join("CLAUDE.md")).unwrap();
    only_fails(&setup, "instructions", "outside the repository");
    // One who answered has decided what holds here.
    setup.manifest_edit("# one_commit = true", "one_commit = false");
    assert!(setup.doctor().0);
}

#[test]
fn a_chosen_convention_with_no_line_fails_and_a_reworded_line_passes() {
    let setup = Setup::new();
    setup.manifest_edit("# one_commit = true", "one_commit = true");
    only_fails(
        &setup,
        "instructions",
        "AGENTS.md has no line for `conventions.one_commit` (a line that starts `- **One commit**`)",
    );
    setup.instructions("- **One commit**: squash it, please.\n");
    assert!(setup.doctor().0);
}

#[test]
fn missing_standards_fail_and_say_to_init() {
    let setup = Setup::new();
    std::fs::remove_file(setup.repo.path.join("docs/CODING_STANDARDS.md")).unwrap();
    only_fails(&setup, "standards", "run `ns init`");
}

#[test]
fn a_review_page_at_the_old_path_fails_and_names_the_new_one() {
    let setup = Setup::new();
    let old = setup.repo.path.join("docs/agents/review.md");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, "# Review\n").unwrap();
    only_fails(&setup, "review", "move what it says to REVIEW.md");
    only_fails(&setup, "review", "give REVIEW.md an owner in `CODEOWNERS`");
    std::fs::write(setup.repo.path.join("REVIEW.md"), "# Review\n").unwrap();
    only_fails(&setup, "review", "delete docs/agents/review.md");
    std::fs::remove_file(&old).unwrap();
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    assert_eq!(check(&report, "review")["detail"], "REVIEW.md");
}

#[test]
fn a_deploy_page_fails_only_while_it_has_text_to_fill_in() {
    let setup = Setup::new();
    let (_, report) = setup.doctor();
    let none = check(&report, "pages")["detail"].as_str().unwrap();
    assert!(none.contains("`ns init --deploys yes`"), "{none}");
    let page = setup.repo.path.join("docs/agents/deploy.md");
    std::fs::create_dir_all(page.parent().unwrap()).unwrap();
    let asks = "Replace this with the command that deploys to each, or what starts it, such as a tag or a merge.";
    std::fs::write(&page, format!("# Deploy\n\n{asks}\n\n{asks}\n")).unwrap();
    only_fails(&setup, "pages", "docs/agents/deploy.md on line 3, 5;");
    std::fs::write(&page, "# Deploy\n\n`make ship`\n").unwrap();
    only_fails(
        &setup,
        "pages",
        "does not list the commands a person must authorize",
    );
    let guarded = |line: &str| format!("# Deploy\n\n```guarded\n{line}\n```\n");
    std::fs::write(&page, guarded("git push origin v<version>")).unwrap();
    only_fails(&setup, "pages", "write `*` for a part that changes");
    std::fs::write(&page, guarded("make a") + &guarded("make b")).unwrap();
    only_fails(&setup, "pages", "only the first is read");
    // A command that nobody has run is no fault.
    std::fs::write(&page, guarded("make ship") + "`make ship` (not proven)\n").unwrap();
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    assert_eq!(check(&report, "pages")["detail"], "each is filled in");
}

#[test]
fn a_tracked_review_page_named_in_another_case_fails_and_says_to_rename_it() {
    let setup = Setup::new();
    std::fs::write(setup.repo.path.join("review.md"), "# Review\n").unwrap();
    crate::common::git(&setup.repo.path, &["add", "review.md"]);
    only_fails(&setup, "review", "rename it to REVIEW.md");
    // With both there is nothing to rename it to.
    std::fs::write(setup.repo.path.join("REVIEW.md"), "# Review\n").unwrap();
    crate::common::git(&setup.repo.path, &["add", "REVIEW.md"]);
    only_fails(
        &setup,
        "review",
        "move what it says to REVIEW.md, delete review.md, then commit",
    );
}

#[test]
fn the_old_ready_for_human_label_fails_and_says_to_init() {
    let setup = Setup::new();
    let mut have = ALL_LABELS.to_vec();
    have.push("status:ready-for-human");
    setup.labels(&have);
    only_fails(&setup, "labels", "status:ready-for-human");
    let (_, report) = setup.doctor();
    assert!(check(&report, "labels")["detail"]
        .as_str()
        .unwrap()
        .contains("ns init --factory"));
}

#[test]
fn a_missing_stuck_or_waiting_label_fails() {
    for gone in ["status:stuck", "status:waiting-for-human"] {
        let setup = Setup::new();
        let have: Vec<&str> = ALL_LABELS.iter().copied().filter(|l| *l != gone).collect();
        setup.labels(&have);
        only_fails(&setup, "labels", gone);
    }
}

#[test]
fn a_label_with_another_description_fails_naming_it_and_says_to_init() {
    let setup = Setup::new();
    std::fs::write(
        setup.tmp().join("labels.json"),
        labels_json(&ALL_LABELS).replace(
            "Waiting for a person: a merge, hardware, credentials or a decision",
            "Needs a person: hardware, credentials, a judgement call, or a stuck run",
        ),
    )
    .unwrap();
    only_fails(&setup, "labels", "status:waiting-for-human");
    let (_, report) = setup.doctor();
    let detail = check(&report, "labels")["detail"].as_str().unwrap();
    assert!(detail.contains("description"), "{detail}");
    assert!(detail.contains("ns init --factory"), "{detail}");
    assert!(!detail.contains("status:wontfix"), "{detail}");
}

const TOOLS_UNSET: &str = "# tools = [\"cargo\"]  # unset: no tool is checked";

fn tools_set(setup: &Setup, tools: &str) {
    setup.manifest_edit(TOOLS_UNSET, &format!("tools = {tools}"));
}

#[test]
fn tools_that_are_found_and_run_pass_and_are_named() {
    let setup = Setup::new();
    script(&setup.bin(), "cargo", "echo 'cargo 1.80.0'");
    script(
        &setup.bin(),
        "ctest",
        "[ \"$1\" = --version ] || exit 2; echo 'ctest 3.28'",
    );
    tools_set(&setup, r#"["cargo", "ctest"]"#);
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    assert_eq!(check(&report, "tools")["detail"], "cargo, ctest");
}

#[test]
fn a_tool_that_is_not_on_the_path_fails_and_is_named() {
    let setup = Setup::new();
    script(&setup.bin(), "cargo", "echo 'cargo 1.80.0'");
    tools_set(&setup, r#"["cargo", "no-such-tool"]"#);
    only_fails(&setup, "tools", "no-such-tool is not found on PATH");
    let (_, report) = setup.doctor();
    let detail = check(&report, "tools")["detail"].as_str().unwrap();
    assert!(!detail.contains("cargo"), "{detail}");
}

#[test]
fn a_tool_whose_version_fails_fails_and_says_what_it_printed() {
    let setup = Setup::new();
    script(
        &setup.bin(),
        "ctest",
        "echo \"ModuleNotFoundError: No module named 'cmake'\" >&2; exit 1",
    );
    tools_set(&setup, r#"["ctest"]"#);
    only_fails(
        &setup,
        "tools",
        "`ctest --version` fails: ModuleNotFoundError: No module named 'cmake'",
    );
}

#[test]
fn every_missing_or_failing_tool_is_named_with_the_fix() {
    let setup = Setup::new();
    script(&setup.bin(), "ctest", "exit 3");
    tools_set(&setup, r#"["no-such-tool", "ctest"]"#);
    let (ok, report) = setup.doctor();
    assert!(!ok);
    assert_eq!(
        check(&report, "tools")["detail"],
        "no-such-tool is not found on PATH; `ctest --version` fails: it exits with failure and prints nothing; \
         harness sessions get the PATH ns runs with, so put each tool on it or fix it"
    );
}

#[test]
fn a_tools_list_that_is_not_a_list_of_names_fails_naming_the_key() {
    for (tools, says) in [
        (r#""cargo""#, "is not a list"),
        ("[1]", "holds something that is not a command name"),
        (r#"[""]"#, "holds something that is not a command name"),
        (r#"["  "]"#, "holds something that is not a command name"),
    ] {
        let setup = Setup::new();
        tools_set(&setup, tools);
        let file = setup.repo.path.join(".nightshift/nightshift.toml");
        only_fails(
            &setup,
            "tools",
            &format!("`check.tools` in {} {says}", file.display()),
        );
        let (_, report) = setup.doctor();
        assert_eq!(
            check(&report, "tools")["detail"],
            format!("`check.tools` in {} {says}", file.display()),
            "{tools}"
        );
    }
}

#[test]
fn a_tool_that_fails_printing_only_on_stdout_is_quoted() {
    let setup = Setup::new();
    script(&setup.bin(), "tool", "printf '\\n  \\nboom\\n'; exit 1");
    tools_set(&setup, r#"["tool"]"#);
    let (ok, report) = setup.doctor();
    assert!(!ok, "{report}");
    assert_eq!(
        check(&report, "tools")["detail"],
        "`tool --version` fails: boom; \
         harness sessions get the PATH ns runs with, so put each tool on it or fix it"
    );
}

#[test]
fn a_tool_named_relative_to_the_root_is_found_from_a_subdirectory() {
    let setup = Setup::new();
    std::fs::create_dir_all(setup.repo.path.join("cli")).unwrap();
    script(&setup.repo.path, "gradlew", "echo 'Gradle 8.5'");
    tools_set(&setup, r#"["./gradlew"]"#);
    let (ok, report) = setup.doctor_in(&setup.repo.path.join("cli"));
    assert!(ok, "{report}");
    assert_eq!(check(&report, "tools")["detail"], "./gradlew");
}

#[test]
fn a_tool_whose_version_never_finishes_fails_and_is_named() {
    let setup = Setup::new();
    script(&setup.bin(), "cargo", "echo 'cargo 1.80.0'");
    script(&setup.bin(), "stuck", "sleep 600");
    tools_set(&setup, "[\"stuck\", \"cargo\"]");
    setup.manifest_edit("tools_timeout_seconds = 30", "tools_timeout_seconds = 1");
    let (ok, report) = setup.doctor();
    assert!(!ok, "{report}");
    assert_eq!(
        check(&report, "tools")["detail"],
        "`stuck --version` did not finish within 1 seconds; \
         harness sessions get the PATH ns runs with, so put each tool on it or fix it"
    );
}

#[test]
fn an_empty_tools_list_checks_no_tool() {
    let setup = Setup::new();
    tools_set(&setup, "[]");
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    assert_eq!(
        check(&report, "tools")["detail"],
        "`check.tools` in nightshift.toml is not set, so no tool is checked"
    );
}

#[test]
fn a_tool_that_cannot_be_started_fails_and_is_named() {
    let setup = Setup::new();
    std::fs::write(setup.bin().join("stale-shim"), "not a program").unwrap();
    tools_set(&setup, r#"["stale-shim"]"#);
    only_fails(&setup, "tools", "`stale-shim --version` cannot start");
}

#[test]
fn a_tools_timeout_that_is_not_a_whole_number_above_0_fails_naming_the_key() {
    let setup = Setup::new();
    script(
        &setup.bin(),
        "cargo",
        &format!("touch '{}'", setup.tmp().join("cargo-ran").display()),
    );
    let file = setup.repo.path.join(".nightshift/nightshift.toml");
    tools_set(&setup, "[\"cargo\"]");
    setup.manifest_edit("tools_timeout_seconds = 30", "tools_timeout_seconds = 0");
    let says = format!(
        "`check.tools_timeout_seconds` in {} is not a whole number above 0",
        file.display()
    );
    only_fails(&setup, "tools", &says);
    let (_, report) = setup.doctor();
    assert_eq!(check(&report, "tools")["detail"], says);
    assert!(!setup.tmp().join("cargo-ran").exists());
}

#[test]
fn a_failing_tool_that_leaves_a_process_running_is_still_reported() {
    let setup = Setup::new();
    let pid = setup.tmp().join("left-running.pid");
    // The background sleep inherits the pipe the tool writes to and keeps it open.
    script(
        &setup.bin(),
        "tool",
        &format!(
            "sleep 600 & echo $! > '{}'; echo broken; exit 1",
            pid.display()
        ),
    );
    tools_set(&setup, r#"["tool"]"#);
    let (ok, report) = setup.doctor();
    let left = std::fs::read_to_string(&pid).unwrap();
    let _ = std::process::Command::new("kill").arg(left.trim()).status();
    assert!(!ok, "{report}");
    assert_eq!(
        check(&report, "tools")["detail"],
        "`tool --version` fails: it exits with failure and prints nothing; \
         harness sessions get the PATH ns runs with, so put each tool on it or fix it"
    );
}

#[test]
fn a_missing_or_unreadable_codeowners_fails_and_says_that_every_change_waits() {
    let setup = Setup::new();
    crate::run::codeowners_set(&setup.repo, "* octo\n");
    only_fails(
        &setup,
        "codeowners",
        "line 1 of .github/CODEOWNERS cannot be read",
    );
    crate::common::git(
        &setup.repo.path,
        &["rm", "-q", "--cached", ".github/CODEOWNERS"],
    );
    crate::common::git(&setup.repo.path, &["commit", "-q", "-m", "drop the owners"]);
    // The file is still there, but nothing reads one that is not committed.
    only_fails(&setup, "codeowners", "run `ns init --factory`");
}

#[test]
fn a_signal_is_checked_only_when_there_is_one_and_is_not_run() {
    let setup = Setup::new();
    let (_, report) = setup.doctor();
    let checks = report["checks"].as_array().unwrap();
    assert!(checks.iter().all(|c| c["name"] != "signals"), "{report}");
    let file = setup.repo.path.join(".nightshift/nightshift.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        format!("{text}\n[signals]\nerrors = \"touch ran\"\n"),
    )
    .unwrap();
    let (_, report) = setup.doctor();
    assert_eq!(check(&report, "signals")["ok"], true);
    assert_eq!(check(&report, "signals")["detail"], "errors");
    assert!(!setup.repo.path.join("ran").exists());
    setup.manifest_edit("\"touch ran\"", "1");
    let (ok, report) = setup.doctor();
    assert!(!ok);
    let detail = check(&report, "signals")["detail"].as_str().unwrap();
    assert!(detail.contains("`signals.errors` in "), "{detail}");
}

#[test]
fn the_scan_is_checked_only_when_a_night_is_asked_for() {
    let setup = Setup::new();
    let (_, report) = setup.doctor();
    let checks = report["checks"].as_array().unwrap();
    assert!(checks.iter().all(|c| c["name"] != "scan"), "{report}");
    let file = setup.repo.path.join(".nightshift/nightshift.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, format!("{text}\n[scan]\nnights = [\"sun\"]\n")).unwrap();
    let (_, report) = setup.doctor();
    assert_eq!(check(&report, "scan")["ok"], true);
    assert_eq!(check(&report, "scan")["detail"], "Sun");
    setup.manifest_edit("\"sun\"", "\"someday\"");
    let (ok, report) = setup.doctor();
    assert!(!ok);
    let detail = check(&report, "scan")["detail"].as_str().unwrap();
    assert!(detail.contains("`scan.nights` in "), "{detail}");
}

#[test]
fn a_policy_page_fails_until_it_is_filled_in_and_names_only_stages_that_exist() {
    let setup = Setup::new();
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    let checks = report["checks"].as_array().unwrap();
    assert!(checks.iter().all(|c| c["name"] != "policies"), "{report}");

    let page = setup.repo.path.join("docs/policies/privacy.md");
    std::fs::create_dir_all(page.parent().unwrap()).unwrap();
    let text = "# Privacy\n\n**Owner**: Replace this with a person\n\n**Stages**: spec, reveiw\n\n- No personal data in logs.\n";
    std::fs::write(&page, text).unwrap();
    only_fails(
        &setup,
        "policies",
        "docs/policies/privacy.md: `reveiw` is not a stage; the stages are ",
    );
    only_fails(&setup, "policies", "text to replace is left on line 3");
    let filled = text
        .replace("Replace this with a person", "the maintainer")
        .replace("reveiw", "review");
    std::fs::write(&page, filled).unwrap();
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    assert_eq!(
        check(&report, "policies")["detail"],
        "docs/policies/privacy.md"
    );

    let link = setup.repo.path.join("docs/policies/brand.md");
    std::os::unix::fs::symlink(&page, &link).unwrap();
    only_fails(
        &setup,
        "policies",
        "docs/policies/brand.md is a directory or a link",
    );
    std::fs::remove_file(&link).unwrap();

    // `review` finds no page behind a link to the directory.
    let policies = page.parent().unwrap();
    let elsewhere = setup.repo.path.join("docs/rules");
    std::fs::rename(policies, &elsewhere).unwrap();
    std::os::unix::fs::symlink("rules", policies).unwrap();
    only_fails(&setup, "policies", "docs/policies is a link or a file");
    std::fs::remove_dir_all(&elsewhere).unwrap();
    only_fails(&setup, "policies", "docs/policies is a link or a file");
}

#[test]
fn a_policy_page_that_names_verify_fails_and_is_told_what_to_write_instead() {
    let setup = Setup::new();
    let page = setup.repo.path.join("docs/policies/privacy.md");
    std::fs::create_dir_all(page.parent().unwrap()).unwrap();
    for (stages, fix) in [
        (
            "spec, verify",
            "`verify` is no stage any more; write `review`, which does its work",
        ),
        (
            "Verify, review",
            "`verify` is no stage any more; delete it, for `review` does its work",
        ),
    ] {
        let text = format!("# Privacy\n\n**Owner**: me\n\n**Stages**: {stages}\n\n- No names in logs. **Always**: nothing enforces it yet.\n");
        std::fs::write(&page, text).unwrap();
        only_fails(&setup, "policies", fix);
    }
}

#[test]
fn a_page_ns_wrote_that_names_a_skill_that_is_gone_fails_with_the_new_name() {
    let setup = Setup::new();
    let page = |name: &str| setup.repo.path.join(name);
    std::fs::create_dir_all(page("docs/agents")).unwrap();
    let run = "# How to run\n\nRead by `ns-sdlc-verify`.\n";
    std::fs::write(page("docs/agents/how-to-run.md"), run).unwrap();
    only_fails(
        &setup,
        "skill names",
        "docs/agents/how-to-run.md names `ns-sdlc-verify`, which is `ns-sdlc-review` now",
    );
    std::fs::remove_file(page("docs/agents/how-to-run.md")).unwrap();
    for stages in [
        "a change goes from spec to plan, build, verify, review and ship.",
        "build, verify and ship",
        "from build to verify to review",
        "`spec`, `build`, `verify`",
    ] {
        std::fs::write(page("AGENTS.md"), format!("- **Stages**: {stages}\n")).unwrap();
        only_fails(
            &setup,
            "skill names",
            "AGENTS.md names a stage `verify`, which is part of `ns-sdlc-review` now",
        );
    }
    for prose in [
        "spec, build and ship. Before you merge, verify, by hand, that it starts.",
        "build and verify the change, then review it.",
    ] {
        std::fs::write(page("AGENTS.md"), format!("- **Stages**: {prose}\n")).unwrap();
        let (_, report) = setup.doctor();
        let checks = report["checks"].as_array().unwrap();
        assert!(
            checks.iter().all(|c| c["name"] != "skill names"),
            "{report}"
        );
    }
}

#[test]
fn two_approvals_are_checked_only_when_set_and_against_the_people_who_can_give_them() {
    let setup = Setup::new();
    let (_, report) = setup.doctor();
    let checks = report["checks"].as_array().unwrap();
    assert!(
        checks.iter().all(|c| c["name"] != "two_approvals"),
        "{report}"
    );
    setup.manifest_edit("[merge]\n", "[merge]\ntwo_approvals = [\"/billing/\"]\n");
    // The forge lists the account `ns` works as, one other person and a bot.
    let writer = |login: &str, kind: &str| serde_json::json!({"login": login, "type": kind, "permissions": {"push": true}});
    let people = |others: &[&str]| {
        let mut all = vec![writer("octo", "User"), writer("robot[bot]", "Bot")];
        all.extend(others.iter().map(|o| writer(o, "User")));
        let gh = setup.bin().join("gh");
        let plain = setup.bin().join("gh.plain");
        if !plain.exists() {
            std::fs::rename(&gh, &plain).unwrap();
        }
        let list = serde_json::Value::from(all);
        script(
            &setup.bin(),
            "gh",
            &format!(
                "case \"$*\" in *collaborators*) echo '[{list}]'; exit 0;; esac\nexec \"{}\" \"$@\"",
                plain.display()
            ),
        );
    };
    people(&["ann"]);
    only_fails(
        &setup,
        "two_approvals",
        "asks for the approval of 2 people, and only 1 person in this repository can give one",
    );
    people(&["ann", "bob"]);
    let (ok, report) = setup.doctor();
    assert!(ok, "{report}");
    // No file is there yet, which may be meant or be a mistake.
    assert_eq!(
        check(&report, "two_approvals")["detail"],
        "2 people can approve; `/billing/` in `merge.two_approvals` matches no file, so it holds no change of one that is there; correct it if it is misspelled"
    );
    std::fs::create_dir(setup.repo.path.join("billing")).unwrap();
    std::fs::write(setup.repo.path.join("billing/a.rs"), "").unwrap();
    crate::common::git(&setup.repo.path, &["add", "billing/a.rs"]);
    let (_, report) = setup.doctor();
    assert_eq!(
        check(&report, "two_approvals")["detail"],
        "2 people can approve"
    );
    setup.manifest_edit("[\"/billing/\"]", "true");
    only_fails(&setup, "two_approvals", "is not a list, so every change");
}
