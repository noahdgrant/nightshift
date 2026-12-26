//! The hooks that hold a session a person drives to the checks: `ns hook run prompt` as a prompt
//! comes in and `ns hook run finish` as the session is about to finish.

use std::path::{Path, PathBuf};

use crate::common::{git, Repo};

use assert_cmd::Command;
use serde_json::{json, Value};

fn ns(dir: &Path, args: &[&str], input: &Value) -> Command {
    let mut cmd = Command::cargo_bin("ns").unwrap();
    cmd.args(args)
        .env_remove("NS_SESSION")
        .current_dir(dir)
        .write_stdin(input.to_string());
    cmd
}

/// Where the harness of [`prompt`] saves the session.
fn transcript(repo: &Repo) -> PathBuf {
    repo.path.parent().unwrap().join("transcript.jsonl")
}

/// A prompt comes in to the session in `dir`.
fn prompt(repo: &Repo, dir: &Path) {
    let input = json!({ "session_id": "s-1", "cwd": dir, "transcript_path": transcript(repo) });
    ns(dir, &["hook", "run", "prompt"], &input)
        .assert()
        .success()
        .stdout("");
}

/// What the hook prints as the session in `dir` is about to finish with `background` at work, and
/// null when it prints nothing.
fn finish_with(dir: &Path, background: Value) -> Value {
    let input = json!({ "session_id": "s-1", "cwd": dir, "background_tasks": background });
    let out = ns(dir, &["hook", "run", "finish"], &input)
        .assert()
        .success();
    match out.get_output().stdout.as_slice() {
        b"" => Value::Null,
        printed => serde_json::from_slice(printed).unwrap(),
    }
}

fn finish(dir: &Path) -> Value {
    finish_with(dir, json!([]))
}

#[track_caller]
fn held(ending: Value) {
    assert_eq!(ending["decision"], "block", "{ending}");
    let reason = ending["reason"].as_str().unwrap();
    assert!(reason.contains("run `ns check`"), "{reason}");
}

#[track_caller]
fn told(ending: Value) {
    assert_eq!(ending.get("decision"), None, "{ending}");
    let text = ending["systemMessage"].as_str().unwrap();
    assert!(text.contains("the checks have not passed"), "{text}");
}

/// A repository with only the framework, whose checks pass until a file `bad` is there.
fn repo() -> Repo {
    let repo = Repo::bare();
    std::fs::create_dir(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "layer = \"framework\"\n",
    )
    .unwrap();
    git(&repo.path, &["add", "--all"]);
    repo.set_check("test ! -e bad");
    repo
}

fn write(dir: &Path, file: &str) {
    write_text(dir, file, file);
}

/// Writes the file until its time is past now: a file system's clock ticks in steps, and a session
/// is never so quick after a hook.
fn write_text(dir: &Path, file: &str, text: &str) {
    use std::os::unix::fs::MetadataExt;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos() as i64;
    let path = dir.join(file);
    loop {
        std::fs::write(&path, text).unwrap();
        let m = path.metadata().unwrap();
        if m.ctime() * 1_000_000_000 + m.ctime_nsec() > now {
            break;
        }
    }
}

fn commit(dir: &Path, message: &str) {
    git(dir, &["add", "--all"]);
    git(dir, &["commit", "-q", "-m", message]);
}

fn check(dir: &Path) -> assert_cmd::assert::Assert {
    ns(dir, &["check"], &Value::Null).assert()
}

#[test]
fn a_session_that_changed_a_file_is_held_until_the_checks_pass() {
    let repo = repo();
    prompt(&repo, &repo.path);
    write(&repo.path, "new");
    held(finish(&repo.path));
    check(&repo.path).success();
    assert_eq!(finish(&repo.path), Value::Null);
}

#[test]
fn a_session_that_ran_the_checks_itself_is_not_held_and_committing_what_passed_changes_nothing() {
    let repo = repo();
    prompt(&repo, &repo.path);
    write(&repo.path, "new");
    check(&repo.path).success();
    commit(&repo.path, "new");
    assert_eq!(finish(&repo.path), Value::Null);
}

#[test]
fn work_that_was_committed_unchecked_holds_the_session() {
    let repo = repo();
    prompt(&repo, &repo.path);
    write(&repo.path, "new");
    commit(&repo.path, "new");
    held(finish(&repo.path));
}

#[test]
fn a_file_removed_or_changed_again_holds_the_session() {
    let repo = repo();
    write(&repo.path, "old");
    commit(&repo.path, "old");
    write(&repo.path, "open work");
    prompt(&repo, &repo.path);
    std::fs::remove_file(repo.path.join("old")).unwrap();
    held(finish(&repo.path));
    told(finish(&repo.path));
    prompt(&repo, &repo.path);
    write_text(&repo.path, "open work", "longer than it was");
    held(finish(&repo.path));
}

#[test]
fn a_session_that_only_answered_is_not_held_whatever_was_changed_before() {
    let repo = repo();
    write(&repo.path, "a person's");
    prompt(&repo, &repo.path);
    assert_eq!(finish(&repo.path), Value::Null);
    write(&repo.path, "a person's, between two prompts");
    prompt(&repo, &repo.path);
    git(&repo.path, &["add", "--all"]);
    assert_eq!(finish(&repo.path), Value::Null, "staged, and nothing more");
}

/// A repository with a remote that another clone, `theirs`, pushes to, and an untracked file and a
/// changed one of the person's.
fn with_remote() -> (Repo, PathBuf) {
    let repo = repo();
    write(&repo.path, "tracked");
    commit(&repo.path, "tracked");
    git(&repo.path, &["push", "-q", "-u", "origin", "main"]);
    let tmp = repo.path.parent().unwrap();
    git(tmp, &["clone", "-q", "origin.git", "theirs"]);
    let theirs = tmp.join("theirs");
    write(&repo.path, "untracked");
    write_text(&repo.path, "tracked", "a person's");
    (repo, theirs)
}

#[test]
fn a_pull_of_commits_made_before_or_after_the_prompt_holds_nobody() {
    let (repo, theirs) = with_remote();
    write(&theirs, "one");
    commit(&theirs, "one");
    prompt(&repo, &repo.path);
    write(&theirs, "two");
    commit(&theirs, "two");
    git(&theirs, &["push", "-q"]);
    // Git puts the changed file aside and writes it again.
    git(&repo.path, &["pull", "-q", "--ff-only", "--autostash"]);
    assert!(repo.path.join("two").exists());
    assert_eq!(finish(&repo.path), Value::Null);
}

#[test]
fn a_fast_forward_or_a_switch_of_branch_holds_nobody() {
    let (repo, _) = with_remote();
    git(&repo.path, &["branch", "other"]);
    let linked = repo.path.parent().unwrap().join("linked");
    git(
        &repo.path,
        &["worktree", "add", "-q", &linked.to_string_lossy(), "other"],
    );
    write(&linked, "other");
    commit(&linked, "other");
    git(
        &repo.path,
        &["worktree", "remove", &linked.to_string_lossy()],
    );
    prompt(&repo, &repo.path);
    git(&repo.path, &["checkout", "-q", "other"]);
    assert_eq!(finish(&repo.path), Value::Null);
    prompt(&repo, &repo.path);
    git(&repo.path, &["checkout", "-q", "main"]);
    git(&repo.path, &["merge", "-q", "--ff-only", "other"]);
    assert_eq!(finish(&repo.path), Value::Null);
}

#[test]
fn a_commit_that_changes_no_file_of_the_sessions_holds_nobody() {
    let (repo, _) = with_remote();
    prompt(&repo, &repo.path);
    git(&repo.path, &["commit", "-q", "--amend", "-m", "reworded"]);
    assert_eq!(finish(&repo.path), Value::Null, "a new message");
    prompt(&repo, &repo.path);
    git(
        &repo.path,
        &["commit", "-q", "--allow-empty", "-m", "empty"],
    );
    assert_eq!(finish(&repo.path), Value::Null, "an empty commit");
    prompt(&repo, &repo.path);
    commit(&repo.path, "the person's own work");
    assert_eq!(finish(&repo.path), Value::Null, "what was there before");
}

#[test]
fn a_rebase_that_leaves_every_file_as_it_was_at_the_prompt_holds_nobody() {
    let (repo, _) = with_remote();
    for file in ["one", "two"] {
        write(&repo.path, file);
        git(&repo.path, &["add", file]);
        git(&repo.path, &["commit", "-q", "-m", file]);
    }
    let rebase = |exec: &str| {
        let args = ["rebase", "-q", "--autostash", "--exec", exec, "HEAD~2"];
        git(&repo.path, &args);
    };
    prompt(&repo, &repo.path);
    rebase("git commit -q --amend -m reworded");
    assert_eq!(finish(&repo.path), Value::Null, "reworded");

    prompt(&repo, &repo.path);
    rebase("echo more >> one && git commit -q -a --amend -m changed");
    held(finish(&repo.path));
    told(finish(&repo.path));

    prompt(&repo, &repo.path);
    git(&repo.path, &["reset", "-q", "--soft", "HEAD~2"]);
    git(&repo.path, &["commit", "-q", "-m", "squashed"]);
    rebase("git commit -q --amend -m again");
    assert_eq!(finish(&repo.path), Value::Null, "squashed");

    prompt(&repo, &repo.path);
    rebase("git commit -q --amend -m reworded");
    write(&repo.path, "new");
    held(finish(&repo.path));
}

#[test]
fn work_that_passed_and_is_rebased_with_no_change_or_had_a_file_moved_holds_nobody() {
    let repo = repo();
    std::fs::create_dir(repo.path.join("src")).unwrap();
    write(&repo.path, "src/old");
    write(&repo.path, "src/other");
    write_text(&repo.path, ".gitignore", "ignored\n");
    commit(&repo.path, "old");
    prompt(&repo, &repo.path);
    git(&repo.path, &["mv", "src/old", "src/new"]);
    check(&repo.path).success();
    commit(&repo.path, "moved");
    write(&repo.path, "src/ignored");
    assert_eq!(finish(&repo.path), Value::Null, "an ignored file beside it");

    prompt(&repo, &repo.path);
    write(&repo.path, "src/more");
    commit(&repo.path, "more");
    check(&repo.path).success();
    let reword = "git commit -q --amend -m reworded";
    git(&repo.path, &["rebase", "-q", "--exec", reword, "HEAD~2"]);
    assert_eq!(finish(&repo.path), Value::Null, "rebased");

    prompt(&repo, &repo.path);
    std::fs::remove_file(repo.path.join("src/other")).unwrap();
    held(finish(&repo.path));
    told(finish(&repo.path));

    prompt(&repo, &repo.path);
    git(&repo.path, &["mv", "src/more", "src/most"]);
    check(&repo.path).success();
    write(&repo.path, "src/unchecked");
    held(finish(&repo.path));
}

#[test]
fn a_worktree_inside_the_checkout_does_not_hold_the_session_of_the_checkout() {
    let repo = repo();
    prompt(&repo, &repo.path);
    let inside = repo.path.join(".claude/worktrees/x");
    git(
        &repo.path,
        &["worktree", "add", "-q", &inside.to_string_lossy()],
    );
    write(&inside, "new");
    check(&inside).success();
    commit(&inside, "new");
    assert_eq!(finish(&repo.path), Value::Null);

    prompt(&repo, &repo.path);
    write(&inside, "newer");
    held(finish(&inside));
    told(finish(&inside));

    prompt(&repo, &repo.path);
    write(&repo.path, ".claude/worktrees/beside");
    held(finish(&repo.path));
}

#[test]
fn work_in_a_repository_made_inside_the_checkout_holds_the_session_until_the_checks_pass() {
    let repo = repo();
    let web = repo.path.join("web");
    prompt(&repo, &repo.path);
    git(&repo.path, &["init", "-q", "web"]);
    assert_eq!(finish(&repo.path), Value::Null, "it holds nothing yet");

    prompt(&repo, &repo.path);
    write(&web, "new");
    held(finish(&repo.path));
    check(&repo.path).success();
    assert_eq!(finish(&repo.path), Value::Null);

    prompt(&repo, &repo.path);
    assert_eq!(finish(&repo.path), Value::Null, "it was there before");

    // The checks have not passed on this, though they passed before.
    prompt(&repo, &repo.path);
    write_text(&web, "new", "other");
    held(finish(&repo.path));
    check(&repo.path).success();
    commit(&web, "the first");
    assert_eq!(finish(&repo.path), Value::Null, "it is as it passed");

    prompt(&repo, &repo.path);
    write(&web, "newer");
    commit(&web, "the second");
    held(finish(&repo.path));
}

#[test]
fn the_checks_run_where_a_repository_takes_the_place_of_a_directory_that_was_committed() {
    for (remove, make) in [
        (&["rm", "-rq", "web"][..], &["clone", "-q", ".", "web"][..]),
        (&["rm", "-rq", "--cached", "web"], &["init", "-q", "web"]),
    ] {
        let repo = repo();
        write(&repo.path, "new");
        std::fs::create_dir(repo.path.join("web")).unwrap();
        write(&repo.path, "web/w");
        commit(&repo.path, "web");
        prompt(&repo, &repo.path);
        git(&repo.path, remove);
        git(&repo.path, make);
        check(&repo.path).success();
        assert_eq!(finish(&repo.path), Value::Null, "{make:?}");
        prompt(&repo, &repo.path);
        write_text(&repo.path, "web/w", "other");
        held(finish(&repo.path));
        check(&repo.path).success();
        assert_eq!(finish(&repo.path), Value::Null, "{make:?}");
    }
}

#[test]
fn a_repository_that_was_cloned_into_the_checkout_holds_nobody() {
    let (repo, _) = with_remote();
    prompt(&repo, &repo.path);
    git(&repo.path, &["clone", "-q", ".", "vendor"]);
    assert_eq!(finish(&repo.path), Value::Null);
}

#[test]
fn a_status_that_shows_the_stash_holds_nobody() {
    let repo = repo();
    git(&repo.path, &["config", "status.showStash", "true"]);
    write(&repo.path, "work");
    prompt(&repo, &repo.path);
    git(&repo.path, &["stash", "-q", "-u"]);
    assert_eq!(finish(&repo.path), Value::Null);

    prompt(&repo, &repo.path);
    write(&repo.path, "new");
    held(finish(&repo.path));
}

#[test]
fn a_file_too_large_to_read_goes_by_its_size() {
    let repo = repo();
    let large = |size: u64| {
        let file = std::fs::File::create(repo.path.join("large")).unwrap();
        file.set_len(size).unwrap();
    };
    large(1 << 40);
    prompt(&repo, &repo.path);
    large(1 << 40);
    assert_eq!(finish(&repo.path), Value::Null);
    prompt(&repo, &repo.path);
    large((1 << 40) + 1);
    write(&repo.path, "new");
    held(finish(&repo.path));
}

#[test]
fn undoing_the_work_holds_nobody() {
    let repo = repo();
    prompt(&repo, &repo.path);
    write(&repo.path, "new");
    std::fs::remove_file(repo.path.join("new")).unwrap();
    assert_eq!(finish(&repo.path), Value::Null);
}

#[test]
fn a_file_a_person_removed_before_the_prompt_holds_nobody() {
    let (repo, _) = with_remote();
    std::fs::remove_file(repo.path.join("tracked")).unwrap();
    prompt(&repo, &repo.path);
    // Something comes and goes beside it.
    write(&repo.path, "scratch");
    std::fs::remove_file(repo.path.join("scratch")).unwrap();
    assert_eq!(finish(&repo.path), Value::Null);
}

#[test]
fn unchecked_work_that_was_committed_and_pushed_or_rebased_or_picked_still_holds() {
    let (repo, theirs) = with_remote();
    git(&repo.path, &["checkout", "-q", "tracked"]);
    std::fs::remove_file(repo.path.join("untracked")).unwrap();
    prompt(&repo, &repo.path);
    write(&repo.path, "pushed");
    commit(&repo.path, "pushed");
    git(&repo.path, &["push", "-q"]);
    held(finish(&repo.path));
    told(finish(&repo.path));

    git(&repo.path, &["checkout", "-q", "-b", "feature"]);
    write(&repo.path, "feature");
    commit(&repo.path, "feature");
    git(&theirs, &["pull", "-q"]);
    write(&theirs, "theirs");
    commit(&theirs, "theirs");
    git(&theirs, &["push", "-q"]);
    git(&repo.path, &["fetch", "-q"]);
    prompt(&repo, &repo.path);
    git(&repo.path, &["rebase", "-q", "origin/main"]);
    held(finish(&repo.path));
    told(finish(&repo.path));

    git(&repo.path, &["checkout", "-q", "main"]);
    prompt(&repo, &repo.path);
    git(&repo.path, &["cherry-pick", "feature"]);
    held(finish(&repo.path));
}

#[test]
fn checks_that_write_a_file_do_not_hold_the_session_that_passed_them() {
    let repo = repo();
    repo.set_check("date +%s%N > report");
    prompt(&repo, &repo.path);
    write(&repo.path, "new");
    check(&repo.path).success();
    assert_eq!(finish(&repo.path), Value::Null);
    prompt(&repo, &repo.path);
    write(&repo.path, "newer");
    held(finish(&repo.path));
}

#[test]
fn a_session_that_does_not_run_the_checks_is_held_once_after_a_prompt_whatever_is_written() {
    let repo = repo();
    prompt(&repo, &repo.path);
    write(&repo.path, "new");
    held(finish(&repo.path));
    write(&repo.path, "someone else's");
    told(finish(&repo.path));
    // Nothing is written after this one, and what is there is committed.
    prompt(&repo, &repo.path);
    assert_eq!(finish(&repo.path), Value::Null);
    prompt(&repo, &repo.path);
    commit(&repo.path, "new");
    assert_eq!(finish(&repo.path), Value::Null);
}

#[test]
fn a_session_that_ran_the_checks_and_gives_up_finishes_the_second_time() {
    let repo = repo();
    prompt(&repo, &repo.path);
    write(&repo.path, "bad");
    held(finish(&repo.path));
    check(&repo.path).failure();
    told(finish(&repo.path));
}

#[test]
fn a_session_whose_checks_keep_failing_finishes_after_three_holds() {
    let repo = repo();
    prompt(&repo, &repo.path);
    write(&repo.path, "bad");
    for attempt in ["one", "two", "three"] {
        write(&repo.path, attempt);
        check(&repo.path).failure();
        held(finish(&repo.path));
    }
    write(&repo.path, "four");
    check(&repo.path).failure();
    told(finish(&repo.path));
}

/// Adds what the harness saves of the session.
fn save(repo: &Repo, event: Value) {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(transcript(repo))
        .unwrap();
    writeln!(file, "{event}").unwrap();
}

#[test]
fn after_a_person_interrupted_the_work_a_question_holds_nobody() {
    let repo = repo();
    prompt(&repo, &repo.path);
    write(&repo.path, "new");
    let mark = "[Request interrupted by user for tool use]";
    save(
        &repo,
        json!({ "type": "user", "message": { "content": [{ "type": "text", "text": mark }] } }),
    );
    prompt(&repo, &repo.path);
    assert_eq!(finish(&repo.path), Value::Null);
    // The mark is of the prompt before.
    prompt(&repo, &repo.path);
    write(&repo.path, "newer");
    prompt(&repo, &repo.path);
    held(finish(&repo.path));
}

#[test]
fn work_that_a_prompt_found_unfinished_still_counts_when_nobody_interrupted_it() {
    let repo = repo();
    prompt(&repo, &repo.path);
    write(&repo.path, "new");
    let quoted = "it says \"[Request interrupted by user]\"";
    save(
        &repo,
        json!({ "type": "user", "message": { "content": [{ "type": "text", "text": quoted }] } }),
    );
    prompt(&repo, &repo.path);
    held(finish(&repo.path));
}

#[test]
fn a_session_that_waits_for_its_checks_or_a_subagent_is_held_only_once_they_ended() {
    let repo = repo();
    prompt(&repo, &repo.path);
    write(&repo.path, "new");
    for waited in [
        json!({ "type": "subagent", "status": "running" }),
        json!({ "type": "shell", "command": "cd x && ns check" }),
    ] {
        assert_eq!(finish_with(&repo.path, json!([waited])), Value::Null);
        // It is woken by a prompt of the harness's own.
        prompt(&repo, &repo.path);
    }
    let server = json!([{ "type": "shell", "command": "npm start" }]);
    held(finish_with(&repo.path, server));
}

#[test]
fn it_works_in_a_subdirectory_and_in_a_linked_worktree() {
    let repo = repo();
    let sub = repo.path.join("sub");
    std::fs::create_dir(&sub).unwrap();
    prompt(&repo, &sub);
    write(&sub, "new");
    held(finish(&sub));
    check(&sub).success();
    assert_eq!(finish(&sub), Value::Null);

    // The session makes a worktree and goes on there.
    prompt(&repo, &repo.path);
    let linked = repo.path.parent().unwrap().join("linked");
    git(
        &repo.path,
        &["worktree", "add", "-q", &linked.to_string_lossy()],
    );
    assert_eq!(finish(&linked), Value::Null);
    prompt(&repo, &repo.path);
    write(&linked, "new");
    held(finish(&linked));
    check(&linked).success();
    assert_eq!(finish(&linked), Value::Null);

    // It changes the main checkout and ends in the worktree.
    prompt(&repo, &repo.path);
    write(&repo.path, "main");
    held(finish(&linked));
}

#[test]
fn a_repository_with_no_commit_or_no_checks_or_that_turned_it_off_holds_nobody_for_ever() {
    let repo = Repo::bare();
    prompt(&repo, &repo.path);
    write(&repo.path, "new");
    assert_eq!(finish(&repo.path), Value::Null, "it has no checks");

    repo.set_check("exit 1");
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "layer = \"framework\"\n[check]\nbefore_finish = false\n",
    )
    .unwrap();
    prompt(&repo, &repo.path);
    write(&repo.path, "newer");
    assert_eq!(finish(&repo.path), Value::Null, "it is turned off");

    let empty = repo.path.parent().unwrap().join("empty");
    std::fs::create_dir_all(empty.join(".nightshift")).unwrap();
    git(&empty, &["init", "-q", "-b", "main"]);
    std::fs::write(empty.join(".nightshift/check"), "exit 0").unwrap();
    prompt(&repo, &empty);
    write(&empty, "new");
    commit(&empty, "the first");
    held(finish(&empty));
}

#[test]
fn a_session_ns_started_or_that_no_prompt_was_kept_of_is_left_alone() {
    let repo = repo();
    write(&repo.path, "new");
    assert_eq!(finish(&repo.path), Value::Null, "nothing was kept");
    prompt(&repo, &repo.path);
    write(&repo.path, "newer");
    let input = json!({ "session_id": "s-1", "cwd": repo.path });
    ns(&repo.path, &["hook", "run", "finish"], &input)
        .env("NS_SESSION", "1")
        .assert()
        .success()
        .stdout("");
}

/// Runs the hook of the harness's settings as the harness does, with `path` as `PATH`.
fn hook_command(repo: &Repo, event: &str, path: &str) -> std::process::Output {
    let settings: Value = serde_json::from_str(
        &std::fs::read_to_string(repo.path.join(".claude/settings.json")).unwrap(),
    )
    .unwrap();
    let command = settings["hooks"][event][0]["hooks"][0]["command"].clone();
    std::process::Command::new("/bin/sh")
        .args(["-c", command.as_str().unwrap()])
        .env("PATH", path)
        .env_remove("NS_SESSION")
        .current_dir(&repo.path)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn without_ns_with_an_old_one_or_with_a_pin_it_does_not_have_the_hooks_say_nothing_and_pass() {
    let repo = repo();
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir(&bin).unwrap();
    ns(&repo.path, &["repository", "sync"], &Value::Null)
        .assert()
        .success();
    let quiet = |path: &str| {
        for event in ["UserPromptSubmit", "Stop"] {
            let out = hook_command(&repo, event, path);
            assert_eq!(out.status.code(), Some(0), "{event}");
            assert_eq!(out.stdout, b"", "{event}");
        }
    };
    quiet(&bin.to_string_lossy());

    crate::common::script(&bin, "ns", "echo \"invalid value 'finish'\" >&2; exit 2");
    quiet(&bin.to_string_lossy());

    std::fs::remove_file(bin.join("ns")).unwrap();
    std::os::unix::fs::symlink(assert_cmd::cargo::cargo_bin("ns"), bin.join("ns")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "version = \"0.0.1\"\nlayer = \"framework\"\n",
    )
    .unwrap();
    quiet(&format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap()
    ));
}
