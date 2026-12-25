use std::path::{Path, PathBuf};

use crate::common::{script, Repo};

use assert_cmd::Command;

const OWN: &str = env!("CARGO_PKG_VERSION");

fn ns(repo: &Repo, home: &Path, args: &[&str]) -> assert_cmd::assert::Assert {
    Command::cargo_bin("ns")
        .unwrap()
        .args(args)
        .env("NS_HOME", home)
        .env_remove("NS_DISPATCHED")
        .env_remove("NS_DEV")
        .current_dir(&repo.path)
        .assert()
}

fn pin(repo: &Repo, version: &str) {
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        format!("version = \"{version}\"\n"),
    )
    .unwrap();
}

/// A fake installed `ns` of `version` that says it ran, and what it was run with.
fn installed(home: &Path, version: &str) {
    let dir = home.join("versions").join(version);
    std::fs::create_dir_all(&dir).unwrap();
    script(
        &dir,
        "ns",
        &format!("echo \"ns $NS_DISPATCHED {version} $@\""),
    );
}

fn stdout(assert: assert_cmd::assert::Assert) -> String {
    String::from_utf8(assert.get_output().stdout.clone()).unwrap()
}

#[test]
fn a_repository_pinned_to_another_version_runs_under_that_version() {
    let repo = Repo::bare();
    let home = tempfile::tempdir().unwrap();
    pin(&repo, "9.9.9");
    installed(home.path(), "9.9.9");
    let out = stdout(ns(&repo, home.path(), &["unit", "triage", "--help"]).success());
    assert_eq!(out, "ns 1 9.9.9 unit triage --help\n");
}

#[test]
fn a_pinned_version_that_is_not_installed_says_how_to_install_it() {
    let repo = Repo::bare();
    let home = tempfile::tempdir().unwrap();
    pin(&repo, "9.9.9");
    let assert = ns(&repo, home.path(), &["unit", "triage", "--help"]).failure();
    let err = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
    assert!(
        err.contains("pinned to ns 9.9.9") && err.contains("ns self install 9.9.9"),
        "{err}"
    );
}

#[test]
fn a_session_does_not_start_the_evals_of_a_version_whose_sessions_were_not_contained() {
    let repo = Repo::bare();
    let home = tempfile::tempdir().unwrap();
    let eval = |version: &str, mark: &str| {
        pin(&repo, version);
        installed(home.path(), version);
        Command::cargo_bin("ns")
            .unwrap()
            .args(["eval", "run", "verify"])
            .env("NS_HOME", home.path())
            .env("NS_SESSION", mark)
            .env_remove("NS_DISPATCHED")
            .env_remove("NS_DEV")
            .current_dir(&repo.path)
            .assert()
    };
    let assert = eval("0.17.0", "1").failure();
    let err = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
    assert!(
        err.contains("ns 0.17.0") && err.contains("contained"),
        "{err}"
    );
    assert_eq!(stdout(assert), "");
    assert_eq!(
        stdout(eval("0.17.0", "").success()),
        "ns 1 0.17.0 eval run verify\n"
    );
    assert_eq!(
        stdout(eval("9.9.9", "1").success()),
        "ns 1 9.9.9 eval run verify\n"
    );
}

#[test]
fn the_version_the_repository_is_pinned_to_runs_without_handing_over() {
    let repo = Repo::bare();
    let home = tempfile::tempdir().unwrap();
    pin(&repo, OWN);
    ns(&repo, home.path(), &["--version"]).success();
    ns(&repo, home.path(), &["unit", "plan", "--help"]).success();
}

#[test]
fn the_commands_that_set_the_pin_run_under_any_version() {
    let repo = Repo::bare();
    let home = tempfile::tempdir().unwrap();
    pin(&repo, "9.9.9");
    ns(&repo, home.path(), &["pin", "set"]).success();
    assert!(
        std::fs::read_to_string(repo.path.join(".nightshift/nightshift.toml"))
            .unwrap()
            .contains(OWN)
    );
}

#[test]
fn doctor_init_and_self_install_run_under_any_version() {
    let repo = Repo::bare();
    let home = tempfile::tempdir().unwrap();
    pin(&repo, "9.9.9");
    installed(home.path(), "9.9.9");
    let out = stdout(ns(&repo, home.path(), &["doctor", "--help"]).success());
    assert!(
        out.starts_with("Check that the repository and this machine are set up for ns\n"),
        "{out}"
    );
    let out = stdout(ns(&repo, home.path(), &["init", "--help"]).success());
    assert!(out.starts_with("Set the repository up"), "{out}");
    let out = stdout(ns(&repo, home.path(), &["self", "install", "--help"]).success());
    assert!(
        out.starts_with("Download a version of ns from its release"),
        "{out}"
    );
}

#[test]
fn the_spellings_check_doctor_init_and_self_install_replaced_are_gone() {
    let repo = Repo::bare();
    let home = tempfile::tempdir().unwrap();
    for words in [
        &["workspace", "check"][..],
        &["repository", "check"],
        &["repository", "init"],
        &["release", "install", "9.9.9"],
    ] {
        let assert = ns(&repo, home.path(), words).failure();
        let err = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
        assert!(err.contains("unrecognized subcommand"), "{words:?}: {err}");
    }
}

#[test]
fn a_new_spelling_for_a_version_from_before_noun_verb_stops_and_says_to_move_the_pin() {
    let repo = Repo::bare();
    let home = tempfile::tempdir().unwrap();
    pin(&repo, "0.10.0");
    installed(home.path(), "0.10.0");
    let assert = ns(&repo, home.path(), &["unit", "triage", "4"]).failure();
    assert!(assert.get_output().stdout.is_empty());
    let err = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
    assert_eq!(
        err,
        "ns: this repository is pinned to ns 0.10.0, which does not know `ns unit triage`: \
         its commands are spelled the old way. Nothing was changed. Run `ns pin set` to pin \
         this version, then run the command again.\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.path.join(".nightshift/nightshift.toml")).unwrap(),
        "version = \"0.10.0\"\n"
    );
}

#[test]
fn an_old_spelling_for_a_version_from_before_noun_verb_runs_under_that_version() {
    let repo = Repo::bare();
    let home = tempfile::tempdir().unwrap();
    pin(&repo, "0.10.0");
    installed(home.path(), "0.10.0");
    let out = stdout(ns(&repo, home.path(), &["triage", "4"]).success());
    assert_eq!(out, "ns 1 0.10.0 triage 4\n");
    let out = stdout(ns(&repo, home.path(), &["workspace", "new", "4"]).success());
    assert_eq!(out, "ns 1 0.10.0 workspace new 4\n");
    let out = stdout(ns(&repo, home.path(), &["check"]).success());
    assert_eq!(out, "ns 1 0.10.0 check\n");
}

#[test]
fn version_inside_a_pinned_repository_is_the_version_that_runs_there() {
    let repo = Repo::bare();
    let home = tempfile::tempdir().unwrap();
    pin(&repo, "9.9.9");
    installed(home.path(), "9.9.9");
    let out = stdout(ns(&repo, home.path(), &["--version"]).success());
    assert_eq!(out, "ns 1 9.9.9 --version\n");
}

#[test]
fn version_in_a_repository_pinned_to_a_version_not_installed_says_how_to_install_it() {
    let repo = Repo::bare();
    let home = tempfile::tempdir().unwrap();
    pin(&repo, "9.9.9");
    let assert = ns(&repo, home.path(), &["--version"]).failure();
    let err = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
    assert!(err.contains("ns self install 9.9.9"), "{err}");
}

#[test]
fn version_in_a_repository_that_is_not_pinned_is_this_version() {
    let repo = Repo::bare();
    let home = tempfile::tempdir().unwrap();
    let out = stdout(ns(&repo, home.path(), &["--version"]).success());
    assert_eq!(out, format!("ns {OWN}\n"));
}

#[test]
fn ns_dev_runs_this_version_whatever_the_pin() {
    let repo = Repo::bare();
    let home = tempfile::tempdir().unwrap();
    pin(&repo, "9.9.9");
    Command::cargo_bin("ns")
        .unwrap()
        .args(["unit", "plan", "--help"])
        .env("NS_HOME", home.path())
        .env("NS_DEV", "1")
        .current_dir(&repo.path)
        .assert()
        .success();
}

#[test]
fn outside_a_repository_there_is_no_pin() {
    let tmp = tempfile::tempdir().unwrap();
    Command::cargo_bin("ns")
        .unwrap()
        .args(["unit", "plan", "--help"])
        .env("NS_HOME", tmp.path())
        .env_remove("NS_DISPATCHED")
        .current_dir(tmp.path())
        .assert()
        .success();
}

/// A `bin` with a `gh` that serves release 9.9.9: a tarball holding a fake `ns`, and the checksum
/// it is published with, which `checksum` can spoil. It logs its arguments.
fn gh_serving_release(bin: &Path, checksum: &str) -> PathBuf {
    std::fs::create_dir_all(bin).unwrap();
    let stage = bin.parent().unwrap().join("stage");
    let name = "ns-9.9.9-x86_64-unknown-linux-gnu";
    std::fs::create_dir_all(stage.join(name)).unwrap();
    script(&stage.join(name), "ns", "echo installed");
    let tarball = format!("{name}.tar.gz");
    let tar = std::process::Command::new("tar")
        .args(["-czf", &tarball, name])
        .current_dir(&stage)
        .status()
        .unwrap();
    assert!(tar.success());
    let hash = match checksum {
        "right" => {
            let out = std::process::Command::new("sha256sum")
                .arg(&tarball)
                .current_dir(&stage)
                .output()
                .unwrap();
            String::from_utf8(out.stdout)
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
                .to_string()
        }
        other => other.to_string(),
    };
    std::fs::write(
        stage.join(format!("{tarball}.sha256")),
        format!("{hash}  {tarball}\n"),
    )
    .unwrap();
    script(
        bin,
        "gh",
        &format!(
            "echo \"$@\" >> \"{log}\"\ncp \"{stage}/{tarball}\" \"{stage}/{tarball}.sha256\" .",
            log = bin.join("gh.log").display(),
            stage = stage.display(),
        ),
    );
    bin.join("gh.log")
}

fn self_install(repo: &Repo, home: &Path, bin: &Path) -> assert_cmd::assert::Assert {
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    Command::cargo_bin("ns")
        .unwrap()
        .args(["self", "install", "9.9.9"])
        .env("NS_HOME", home)
        .env("CLAUDE_CONFIG_DIR", home.join("claude"))
        .env("PATH", path)
        .current_dir(&repo.path)
        .assert()
}

#[test]
fn self_install_downloads_checks_and_installs_a_version() {
    let repo = Repo::bare();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let log = gh_serving_release(&tmp.path().join("bin"), "right");
    self_install(&repo, &home, &tmp.path().join("bin")).success();
    let asked = std::fs::read_to_string(log).unwrap();
    assert!(
        asked.contains("release download v9.9.9 --repo noahdgrant/nightshift"),
        "{asked}"
    );
    let binary = home.join("versions/9.9.9/ns");
    let ran = std::process::Command::new(&binary).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "installed\n");
    assert!(!std::fs::read_dir(&home).unwrap().any(|e| e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with("tmp-")));
}

#[test]
fn a_download_that_does_not_match_its_checksum_is_not_installed() {
    let repo = Repo::bare();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    gh_serving_release(&tmp.path().join("bin"), &"0".repeat(64));
    let assert = self_install(&repo, &home, &tmp.path().join("bin")).failure();
    let err = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
    assert!(err.contains("does not match its checksum"), "{err}");
    assert!(!home.join("versions/9.9.9/ns").exists());
}

#[test]
fn a_version_that_is_installed_is_not_downloaded_again() {
    let repo = Repo::bare();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    installed(&home, "9.9.9");
    let log = gh_serving_release(&tmp.path().join("bin"), "right");
    self_install(&repo, &home, &tmp.path().join("bin")).success();
    assert!(!log.exists());
}

/// Runs `ns self install` with no version for a user whose home is `user`.
fn skill_install(user: &Path) -> serde_json::Value {
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["self", "install"])
        .env("HOME", user)
        .env_remove("CLAUDE_CONFIG_DIR")
        .current_dir(user)
        .assert()
        .success();
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

#[test]
fn self_install_puts_the_setup_skill_with_the_users_own_and_leaves_theirs_alone() {
    let user = tempfile::tempdir().unwrap();
    let file = user.path().join(".claude/skills/ns-setup/SKILL.md");
    let said = skill_install(user.path());
    assert_eq!(said["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(said["skills"][0]["harness"], "claude");
    assert_eq!(said["skills"][0]["path"], file.to_str().unwrap());
    assert_eq!(said["skills"][0]["result"], "written");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\nname: ns-setup\n"), "{text}");
    assert_eq!(skill_install(user.path())["skills"][0]["result"], "current");

    let theirs = "---\nname: ns-setup\n---\nmine\n";
    std::fs::write(&file, theirs).unwrap();
    let said = skill_install(user.path());
    assert_eq!(said["skills"][0]["result"], "left_alone");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs);
}

#[test]
fn installing_a_version_puts_the_setup_skill_there_too() {
    let repo = Repo::bare();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    installed(&home, "9.9.9");
    self_install(&repo, &home, &tmp.path().join("bin")).success();
    assert!(home.join("claude/skills/ns-setup/SKILL.md").is_file());
}

#[test]
fn a_skill_that_cannot_be_written_fails_only_an_install_of_the_skill_alone() {
    let repo = Repo::bare();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    installed(&home, "9.9.9");
    // A file where the directory should be.
    std::fs::write(home.join("claude"), "").unwrap();
    let out = self_install(&repo, &home, &tmp.path().join("bin")).success();
    let said: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(said["version"], "9.9.9");
    assert_eq!(said["skills"][0]["result"], "failed");
    let err = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
    assert!(
        err.contains("the `ns-setup` skill was not installed"),
        "{err}"
    );
    Command::cargo_bin("ns")
        .unwrap()
        .args(["self", "install"])
        .env("CLAUDE_CONFIG_DIR", home.join("claude"))
        .current_dir(&repo.path)
        .assert()
        .failure();
}

#[test]
fn a_version_that_is_a_path_is_refused() {
    let repo = Repo::bare();
    let tmp = tempfile::tempdir().unwrap();
    Command::cargo_bin("ns")
        .unwrap()
        .args(["self", "install", "../evil"])
        .env("NS_HOME", tmp.path())
        .current_dir(&repo.path)
        .assert()
        .failure();
}
