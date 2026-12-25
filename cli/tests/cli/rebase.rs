//! What `ns unit run` does with a unit whose base branch moved before `build`, `verify` or
//! `review` starts: when it resumes there, and between the states of a run that goes on.

use std::path::PathBuf;

use assert_cmd::Command;
use serde_json::{json, Value};

use crate::common::{git, script, Repo};
use crate::run::origin;
use crate::run::{
    base_advance_script, base_advanced, branch_parent, check_runs, counted_check, lines,
    main_published, read, rebuild_prompt, review_prompts, run, run_args, run_log, run_with,
    set_manifest, tools, verify_prompt, verify_prompts, Ci, Fakes,
};

/// Runs unit 5 one state at a time until it waits before `state`, in a repository whose checks
/// pass unless `other.txt` is there and `fail_with_other` is set. Returns the `PATH` of the fakes.
fn waiting_before(repo: &Repo, state: &str, fail_with_other: bool) -> String {
    repo.standards_commit();
    counted_check(repo, fail_with_other);
    main_published(repo);
    let path = tools(repo, &Fakes::passing());
    gates_to(repo, &path, state);
    path
}

/// Runs unit 5 one gate at a time until it waits before `state`.
fn gates_to(repo: &Repo, path: &str, state: &str) {
    for _ in 0..4 {
        let out = run_args(repo, path, &["unit", "run", "5", "--ci-poll-seconds", "0"]).success();
        if lines(&out.get_output().stdout).last().unwrap()["waiting"] == state {
            return;
        }
    }
    panic!("the unit never waited before {state}");
}

fn out_of(ran: assert_cmd::assert::Assert) -> Vec<Value> {
    lines(&ran.get_output().stdout)
}

fn rebases(events: &[Value]) -> Vec<&Value> {
    events
        .iter()
        .filter(|e| e.get("rebase").is_some())
        .collect()
}

/// The first move in `events`.
fn first_move(events: &[Value]) -> &Value {
    events.iter().find(|e| e.get("to").is_some()).unwrap()
}

fn recorded_base(repo: &Repo) -> String {
    git(&repo.path, &["rev-parse", "refs/ns/base/ns/5"])
        .trim()
        .to_string()
}

fn bin(repo: &Repo) -> PathBuf {
    repo.path.parent().unwrap().join("bin")
}

/// What a build runs to resolve a conflict in `thing.txt` by hand.
const RESOLVE: &str = r#"git fetch -q origin main
git rebase origin/main >/dev/null 2>&1
echo resolved > thing.txt
git add -A
GIT_EDITOR=true git -c user.name=t -c user.email=t@t rebase --continue >/dev/null"#;

#[test]
fn a_unit_resumed_in_verify_or_review_on_a_base_that_moved_is_rebased_and_checked_first() {
    for state in ["verify", "review"] {
        let repo = Repo::new();
        let path = waiting_before(&repo, state, false);
        let before = recorded_base(&repo);
        let tip = base_advanced(&repo, "other.txt", "other");
        // Without a local recheck in `ship` too: no CI has seen the branch yet.
        set_manifest(&repo, "[ship]\nrecheck_locally = false\n");
        let events = out_of(run(&repo, &path).success());
        assert_eq!(
            rebases(&events),
            [&json!({"unit": 5, "state": state, "rebase": "clean", "onto": tip, "base": before})]
        );
        assert_eq!(first_move(&events)["from"], state);
        assert_eq!(first_move(&events)["verdict"], "PASS", "{state}");
        assert_eq!(events.last().unwrap()["waiting"], "merge");
        assert_eq!(branch_parent(&repo), tip);
        assert_eq!(recorded_base(&repo), tip);
        assert_eq!(check_runs(&repo), 2, "the build's and the rebased head's");
        assert_eq!(verify_prompts(&repo), 1);
        if state == "verify" {
            let prompt = verify_prompt(&repo, 1);
            assert!(
                prompt.contains("ns ran the repository's checks on"),
                "{prompt}"
            );
        }
        let logged = run_log(&repo);
        let at = |found: &dyn Fn(&Value) -> bool| logged.iter().position(found).unwrap();
        let rebased = at(&|e| e["onto"] == tip.as_str());
        assert!(rebased < at(&|e| e["from"] == state), "{logged:?}");
    }
}

/// Leaves unit 5 stuck in `build` with a commit on its branch and, when `left` is not empty, after
/// the shell commands `left`. Returns the `PATH` of fakes that pass.
fn stuck_in_build(repo: &Repo, left: &str) -> String {
    repo.standards_commit();
    counted_check(repo, false);
    main_published(repo);
    let dies = Fakes {
        exit: 1,
        ..Fakes::passing()
    };
    let path = tools(repo, &dies);
    run_with(repo, &path, &["--max-attempts", "1"]).failure();
    if !left.is_empty() {
        let out = std::process::Command::new("sh")
            .args(["-c", left])
            .current_dir(repo.workspace("5"))
            .output()
            .unwrap();
        assert!(out.status.success());
    }
    tools(repo, &Fakes::passing())
}

#[test]
fn a_unit_resumed_in_build_on_a_base_that_moved_is_rebased_before_its_session() {
    let repo = Repo::new();
    let path = stuck_in_build(&repo, "");
    let before = recorded_base(&repo);
    let tip = base_advanced(&repo, "other.txt", "other");
    // The session finds the new base's file in its workspace, and writes a change to commit.
    script(
        &bin(&repo),
        "on-build",
        &format!(
            "ls > '{}/seen'; echo more > more.txt; git reset -q --soft HEAD~1",
            bin(&repo).display()
        ),
    );
    let events = out_of(run(&repo, &path).success());
    assert_eq!(
        rebases(&events),
        [&json!({"unit": 5, "state": "build", "rebase": "clean", "onto": tip, "base": before})]
    );
    let seen = std::fs::read_to_string(bin(&repo).join("seen")).unwrap();
    assert!(
        seen.contains("other.txt") && seen.contains("thing.txt"),
        "{seen}"
    );
    let prompt = std::fs::read_to_string(bin(&repo).join("build.prompt")).unwrap();
    assert!(
        prompt.contains(&format!("The branch started at commit {tip}")),
        "{prompt}"
    );
    assert_eq!(check_runs(&repo), 1, "the build's alone, on what it left");
    assert_eq!(branch_parent(&repo), tip);
}

#[test]
fn a_change_that_breaks_only_on_the_new_base_goes_back_to_build_before_it_is_judged() {
    for state in ["verify", "review"] {
        let repo = Repo::new();
        let path = waiting_before(&repo, state, true);
        let tip = base_advanced(&repo, "other.txt", "other");
        // The base's file is what breaks the checks; the build puts it right.
        script(
            &bin(&repo),
            "on-rebuild",
            "git rm -q other.txt; git commit -q --amend --no-edit",
        );
        let events = out_of(run(&repo, &path).success());
        assert_eq!(rebases(&events)[0]["rebase"], "clean");
        let back = first_move(&events);
        assert_eq!(
            (&back["from"], &back["to"], &back["reason"]),
            (&state.into(), &"build".into(), &"failed".into()),
            "{back}"
        );
        assert!(back.get("verdict").is_none(), "nothing judged it: {back}");
        assert!(rebuild_prompt(&repo).contains("other file present"));
        let judged = if state == "verify" { 1 } else { 2 };
        assert_eq!(verify_prompts(&repo), judged, "{state}");
        assert_eq!(review_prompts(&repo), 3, "{state}");
        assert_eq!(events.last().unwrap()["waiting"], "merge");
        assert_eq!(branch_parent(&repo), tip);
        let grades = Command::cargo_bin("ns")
            .unwrap()
            .args(["grade", "list", "--json"])
            .current_dir(&repo.path)
            .output()
            .unwrap();
        let rounds = String::from_utf8(grades.stdout)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .find(|l| l["kind"] == "review_rounds")
            .unwrap();
        assert_eq!(
            (&rounds["passed_first"], &rounds["median_rounds"]),
            (&1.into(), &1.0.into()),
            "a review that never started is no round, {state}: {rounds}"
        );
    }
}

#[test]
fn a_conflict_on_resume_goes_to_build_as_ships_does_and_spends_no_attempt() {
    for state in ["build", "verify", "review"] {
        let repo = Repo::new();
        let path = if state == "build" {
            stuck_in_build(&repo, "")
        } else {
            waiting_before(&repo, state, false)
        };
        let before = recorded_base(&repo);
        let tip = base_advanced(&repo, "thing.txt", "theirs");
        script(&bin(&repo), "on-rebuild", RESOLVE);
        // One attempt a state: a conflict that spent one would leave the unit stuck.
        let events = out_of(run_with(&repo, &path, &["--max-attempts", "1"]).success());
        assert_eq!(
            rebases(&events),
            [
                &json!({"unit": 5, "state": state, "rebase": "conflict", "onto": tip, "base": before})
            ]
        );
        let back = first_move(&events);
        let mut expected = json!({
            "unit": 5, "from": state, "to": "build", "attempt": 1, "to_attempt": 1,
            "reason": "conflict", "conflicts": [{"file": "thing.txt", "commit": tip}],
        });
        expected["model"] = Value::Null;
        assert_eq!(back, &expected);
        let logged = run_log(&repo);
        assert!(
            logged
                .iter()
                .any(|e| e["reason"] == "conflict" && e["conflicts"][0]["commit"] == tip),
            "{logged:?}"
        );
        let told = rebuild_prompt(&repo);
        assert!(
            told.contains(&format!("thing.txt (changed by {tip})")),
            "{told}"
        );
        assert_eq!(events.last().unwrap()["waiting"], "merge");
        assert_eq!(branch_parent(&repo), tip);
    }
}

/// How the last build's lap was decided: `short` or `full`.
fn laps(repo: &Repo) -> Vec<Value> {
    run_log(repo)
        .into_iter()
        .filter_map(|e| e.get("lap").cloned())
        .collect()
}

/// Takes unit 5 through `verify` and `review` and into a failed check of its change request, and
/// leaves it stuck in the build that follows, whose session runs `work` and dies. Returns the
/// `PATH` of fakes that pass.
fn stuck_after_review_passed(repo: &Repo, work: &str) -> String {
    repo.standards_commit();
    counted_check(repo, false);
    main_published(repo);
    let failing = Fakes {
        ci: Ci::FailsOnce,
        ..Fakes::passing()
    };
    let path = tools(repo, &failing);
    // `exit` in the hook would end the hook alone, so it ends the session that called it.
    script(&bin(repo), "on-rebuild", &format!("{work}\nkill $PPID"));
    run(repo, &path).failure();
    let last = run_log(repo)
        .into_iter()
        .rfind(|e| e.get("to").is_some())
        .unwrap();
    assert_eq!(
        (&last["from"], &last["to"]),
        (&"build".into(), &"stuck".into())
    );
    tools(repo, &Fakes::passing())
}

#[test]
fn a_build_that_only_resolves_a_conflict_met_on_resume_gets_the_short_lap() {
    let repo = Repo::new();
    let path = stuck_after_review_passed(&repo, "");
    base_advanced(&repo, "thing.txt", "theirs");
    script(&bin(&repo), "on-rebuild", RESOLVE);
    let events = out_of(run(&repo, &path).success());
    assert_eq!(first_move(&events)["reason"], "conflict");
    // What the build was told before the conflict is not lost to it.
    let told = rebuild_prompt(&repo);
    assert!(told.contains("conflicts with it in: thing.txt"), "{told}");
    assert!(told.contains("# What the build was already told"), "{told}");
    assert!(
        told.contains("failed, and again when they ran again: lint"),
        "{told}"
    );
    assert_eq!(laps(&repo), ["short"]);
    assert_eq!(
        review_prompts(&repo),
        4,
        "three sessions, then the one of the short lap"
    );
    assert_eq!(events.last().unwrap()["waiting"], "merge");
}

#[test]
fn a_conflict_on_resume_over_work_no_review_has_seen_gets_a_full_lap() {
    let repo = Repo::new();
    // The build adds a file and commits it, and dies before anything judges it.
    let path = stuck_after_review_passed(
        &repo,
        "echo unseen > unseen.txt; git add -A; git commit -q --amend --no-edit",
    );
    base_advanced(&repo, "thing.txt", "theirs");
    script(&bin(&repo), "on-rebuild", RESOLVE);
    run(&repo, &path).success();
    assert_eq!(laps(&repo), ["full"]);
    assert_eq!(review_prompts(&repo), 6);
    assert!(
        read(&repo, "review-2.md").contains("the build also changed unseen.txt"),
        "{}",
        read(&repo, "review-2.md")
    );
}

#[test]
fn a_clean_rebase_on_resume_over_work_no_review_has_seen_leaves_the_next_review_the_whole_change() {
    let repo = Repo::new();
    let path = stuck_after_review_passed(
        &repo,
        "echo unseen > unseen.txt; git add -A; git commit -q --amend --no-edit",
    );
    base_advanced(&repo, "other.txt", "other");
    script(&bin(&repo), "on-rebuild", "true");
    run(&repo, &path).success();
    let reads: Vec<Value> = run_log(&repo)
        .into_iter()
        .filter_map(|e| e.get("read").cloned())
        .collect();
    assert_eq!(reads, ["whole", "whole"]);
}

#[test]
fn a_clean_rebase_on_resume_of_the_change_the_review_passed_is_not_judged_again() {
    let repo = Repo::new();
    let path = stuck_after_review_passed(&repo, "");
    let tip = base_advanced(&repo, "other.txt", "other");
    script(&bin(&repo), "on-rebuild", "true");
    let events = out_of(run(&repo, &path).success());
    assert_eq!(first_move(&events)["reason"], "unchanged");
    assert_eq!(review_prompts(&repo), 3);
    assert_eq!(branch_parent(&repo), tip);
}

#[test]
fn a_base_that_has_not_moved_changes_nothing_on_resume() {
    let repo = Repo::new();
    let path = waiting_before(&repo, "verify", false);
    let base = recorded_base(&repo);
    // A commit only the main checkout has is not a move of the base branch.
    git(
        &repo.path,
        &["commit", "-q", "--allow-empty", "-m", "not pushed"],
    );
    let events = out_of(run(&repo, &path).success());
    assert!(rebases(&events).is_empty(), "{events:?}");
    assert_eq!(recorded_base(&repo), base);
    assert_eq!(check_runs(&repo), 1, "only the build's");
}

#[test]
fn a_unit_whose_base_is_ahead_of_the_remotes_is_not_moved_back_on_resume() {
    let repo = Repo::new();
    main_published(&repo);
    repo.standards_commit();
    counted_check(&repo, false);
    let path = tools(&repo, &Fakes::passing());
    gates_to(&repo, &path, "verify");
    let base = recorded_base(&repo);
    let out = run_args(&repo, &path, &["unit", "run", "5"]).success();
    assert!(rebases(&out_of(out)).is_empty());
    assert_eq!(recorded_base(&repo), base);
}

#[test]
fn with_rebase_on_resume_off_the_unit_meets_the_new_base_in_ship() {
    let repo = Repo::new();
    let path = waiting_before(&repo, "verify", false);
    let tip = base_advanced(&repo, "other.txt", "other");
    set_manifest(&repo, "[run]\nrebase_on_resume = false\n");
    let events = out_of(run(&repo, &path).success());
    assert!(rebases(&events).is_empty(), "{events:?}");
    assert!(!verify_prompt(&repo, 1).contains(&tip));
    assert_eq!(branch_parent(&repo), tip, "`ship` rebased it");
}

#[test]
fn a_bad_rebase_on_resume_stops_ns_run_before_anything_runs() {
    let repo = Repo::new();
    set_manifest(&repo, "[run]\nrebase_on_resume = \"no\"\n");
    let out = run(&repo, &tools(&repo, &Fakes::passing())).failure();
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert!(err.contains("run.rebase_on_resume"), "{err}");
    assert!(!repo.workspace("5").exists());
}

/// Runs unit 5 from the start in a repository whose checks are counted, with the base branch
/// moved by `file` in the first session of `state` (`build` or `verify`). Returns what the run
/// printed, whether it passed, and the base branch before and after.
fn moved_during(repo: &Repo, state: &str, file: &str) -> Moved {
    repo.standards_commit();
    counted_check(repo, false);
    main_published(repo);
    let start = git(&repo.path, &["rev-parse", "main"]).trim().to_string();
    let path = tools(repo, &Fakes::passing());
    let once = bin(repo).join("moved");
    script(
        &bin(repo),
        &format!("on-{state}"),
        &format!(
            "[ -e '{}' ] && exit 0; touch '{}'\n{}",
            once.display(),
            once.display(),
            base_advance_script(repo, file, "theirs")
        ),
    );
    script(&bin(repo), "on-rebuild", RESOLVE);
    let ran = run_with(repo, &path, &["--max-attempts", "1"]);
    let passed = ran.get_output().status.success();
    let tip = git(&origin(repo), &["rev-parse", "main"])
        .trim()
        .to_string();
    Moved {
        events: out_of(ran),
        passed,
        start,
        tip,
    }
}

/// What a run whose base branch moved while it ran printed, whether it passed, and the base
/// branch's commit before and after.
struct Moved {
    events: Vec<Value>,
    passed: bool,
    start: String,
    tip: String,
}

#[test]
fn a_base_that_moves_while_the_unit_runs_is_met_before_the_next_verify_or_review() {
    // The state the base moves in, and the one it is met before.
    for (during, before) in [("build", "verify"), ("verify", "review")] {
        let repo = Repo::new();
        let Moved {
            events,
            passed,
            start,
            tip,
        } = moved_during(&repo, during, "other.txt");
        assert!(passed, "{events:?}");
        assert_eq!(
            rebases(&events),
            [&json!({"unit": 5, "state": before, "rebase": "clean", "onto": tip, "base": start})],
            "{during}"
        );
        let out_of_it = events.iter().find(|e| e["from"] == before).unwrap();
        assert_eq!(out_of_it["verdict"], "PASS", "{during}");
        assert_eq!(check_runs(&repo), 2, "the build's and the rebased head's");
        assert_eq!(branch_parent(&repo), tip);
        assert_eq!(recorded_base(&repo), tip);
        assert_eq!(events.last().unwrap()["waiting"], "merge");
    }
}

#[test]
fn a_conflict_with_a_base_that_moved_while_the_unit_ran_goes_to_build_and_spends_no_attempt() {
    for (during, before) in [("build", "verify"), ("verify", "review")] {
        let repo = Repo::new();
        // One attempt a state: a conflict that spent one would leave the unit stuck.
        let Moved {
            events,
            passed,
            start,
            tip,
        } = moved_during(&repo, during, "thing.txt");
        assert!(passed, "{events:?}");
        assert_eq!(
            rebases(&events),
            [
                &json!({"unit": 5, "state": before, "rebase": "conflict", "onto": tip, "base": start})
            ],
            "{during}"
        );
        let back = events.iter().find(|e| e["from"] == before).unwrap();
        assert_eq!(
            (&back["to"], &back["reason"], &back["to_attempt"]),
            (&"build".into(), &"conflict".into(), &1.into()),
            "{back}"
        );
        assert!(rebuild_prompt(&repo).contains(&format!("thing.txt (changed by {tip})")));
        assert_eq!(branch_parent(&repo), tip);
        assert_eq!(events.last().unwrap()["waiting"], "merge");
    }
}

#[test]
fn with_rebase_on_resume_off_a_base_that_moves_while_the_unit_runs_is_left_to_ship() {
    let repo = Repo::new();
    set_manifest(&repo, "[run]\nrebase_on_resume = false\n");
    let Moved {
        events,
        passed,
        tip,
        ..
    } = moved_during(&repo, "build", "other.txt");
    assert!(passed, "{events:?}");
    assert!(rebases(&events).is_empty(), "{events:?}");
    assert_eq!(branch_parent(&repo), tip, "`ship` rebased it");
}

/// Work a session that died leaves in the workspace: a change staged, one not, a new file and an
/// ignored build directory.
const LEFT: &str = "echo staged > staged.txt; git add staged.txt; echo edited > thing.txt
echo new > new.txt; mkdir -p target; echo built > target/out
echo target/ >> \"$(git rev-parse --git-common-dir)/info/exclude\"";

/// What the runs print that resume unit 5 on a base that moved: with its work committed, not
/// committed, and not committed in the middle of a merge, which `ns` does not touch.
pub fn resumed_on_a_moved_base() -> Vec<Vec<u8>> {
    let merging =
        format!("{LEFT}\ngit rev-parse HEAD > \"$(git rev-parse --git-path MERGE_HEAD)\"");
    ["", LEFT, &merging]
        .iter()
        .map(|left| {
            let repo = Repo::new();
            let path = stuck_in_build(&repo, left);
            base_advanced(&repo, "other.txt", "other");
            run(&repo, &path).get_output().stdout.clone()
        })
        .collect()
}

#[test]
fn uncommitted_work_is_rebased_with_the_branch_and_left_uncommitted_as_it_was() {
    let repo = Repo::new();
    let path = stuck_in_build(&repo, LEFT);
    let before = recorded_base(&repo);
    let tip = base_advanced(&repo, "other.txt", "other");
    // The session finds the work as it was left, on the new base, and commits it with the commit
    // there is.
    script(
        &bin(&repo),
        "on-build",
        &format!(
            "git status --porcelain > '{0}/left'; cat staged.txt thing.txt new.txt other.txt >> '{0}/left'
git log --format=%s > '{0}/log'; git reset -q --soft HEAD~1",
            bin(&repo).display()
        ),
    );
    let events = out_of(run(&repo, &path).success());
    assert_eq!(
        rebases(&events),
        [&json!({"unit": 5, "state": "build", "rebase": "clean", "onto": tip, "base": before})]
    );
    assert_eq!(
        std::fs::read_to_string(bin(&repo).join("left")).unwrap(),
        "A  staged.txt\n M thing.txt\n?? new.txt\nstaged\nedited\nnew\nother\n"
    );
    let log = std::fs::read_to_string(bin(&repo).join("log")).unwrap();
    assert!(!log.contains("ns:"), "{log}");
    let ws = repo.workspace("5");
    assert_eq!(
        std::fs::read_to_string(ws.join("target/out")).unwrap(),
        "built\n"
    );
    assert_eq!(
        git(&ws, &["ls-files", "target", "staged.txt"]).trim(),
        "staged.txt"
    );
    assert_eq!(branch_parent(&repo), tip);
    assert_eq!(events.last().unwrap()["waiting"], "merge");
}

#[test]
fn uncommitted_work_in_the_middle_of_a_merge_is_left_as_it_is_and_the_new_base_to_ship() {
    let repo = Repo::new();
    let merging =
        format!("{LEFT}\ngit rev-parse HEAD > \"$(git rev-parse --git-path MERGE_HEAD)\"");
    let path = stuck_in_build(&repo, &merging);
    let before = recorded_base(&repo);
    let tip = base_advanced(&repo, "other.txt", "other");
    script(
        &bin(&repo),
        "on-build",
        "git status --porcelain > \"$(dirname \"$0\")/left\"",
    );
    let events = out_of(run_with(&repo, &path, &["--max-attempts", "1"]));
    assert_eq!(
        rebases(&events)[0],
        &json!({
            "unit": 5, "state": "build", "rebase": "skipped", "onto": tip, "base": before,
            "why": "uncommitted",
        })
    );
    let left = std::fs::read_to_string(bin(&repo).join("left")).unwrap();
    assert_eq!(left, "A  staged.txt\n M thing.txt\n?? new.txt\n");
}

/// Uncommitted work that collides with the base, and a session that resolves each conflict the
/// rebase stops at and squashes the branch into one commit.
const COLLIDES: &str = "echo mine > thing.txt";
const RESOLVE_ALL: &str = r#"git -c user.name=t -c user.email=t@t status --porcelain > "$(dirname "$0")/found"
for i in 1 2 3 4; do
  [ -d "$(git rev-parse --git-path rebase-merge)" ] || break
  echo resolved > thing.txt; git add -A
  GIT_EDITOR=true git -c user.name=t -c user.email=t@t rebase --continue >/dev/null 2>&1
done
git reset -q --soft "$(git merge-base HEAD origin/main)"
git -c user.name=t -c user.email=t@t commit -q -m "feat: add a thing""#;

#[test]
fn uncommitted_work_that_conflicts_with_the_new_base_is_left_in_the_rebase_for_build() {
    let repo = Repo::new();
    let path = stuck_in_build(&repo, COLLIDES);
    let before = recorded_base(&repo);
    let tip = base_advanced(&repo, "thing.txt", "theirs");
    script(&bin(&repo), "on-rebuild", RESOLVE_ALL);
    let events = out_of(run_with(&repo, &path, &["--max-attempts", "1"]).success());
    assert_eq!(
        rebases(&events),
        [&json!({"unit": 5, "state": "build", "rebase": "conflict", "onto": tip, "base": before})]
    );
    let back = first_move(&events);
    assert_eq!(
        (
            &back["from"],
            &back["to"],
            &back["reason"],
            &back["to_attempt"]
        ),
        (
            &"build".into(),
            &"build".into(),
            &"conflict".into(),
            &1.into()
        ),
        "{back}"
    );
    let told = rebuild_prompt(&repo);
    assert!(
        told.contains(&format!("thing.txt (changed by {tip})"))
            && told.contains("git rebase --continue")
            && told.contains("squash the branch into one commit"),
        "{told}"
    );
    let found = std::fs::read_to_string(bin(&repo).join("found")).unwrap();
    assert!(found.contains("AA thing.txt"), "{found}");
    assert_eq!(events.last().unwrap()["waiting"], "merge");
    assert_eq!(branch_parent(&repo), tip);
    let ws = repo.workspace("5");
    assert_eq!(
        git(&ws, &["rev-list", "--count", &format!("{tip}..HEAD")]).trim(),
        "1"
    );
}

#[test]
fn a_build_that_leaves_the_rebase_unfinished_does_not_finish() {
    let repo = Repo::new();
    let path = stuck_in_build(&repo, COLLIDES);
    base_advanced(&repo, "thing.txt", "theirs");
    script(&bin(&repo), "on-rebuild", "true");
    let events = out_of(run_with(&repo, &path, &["--max-attempts", "1"]).failure());
    let last = events.iter().rfind(|e| e.get("to").is_some()).unwrap();
    assert_eq!(
        (&last["from"], &last["to"]),
        (&"build".into(), &"stuck".into())
    );
    let ws = repo.workspace("5");
    let problem = std::fs::read_to_string(ws.join(".ns/5/build.problem")).unwrap();
    assert!(problem.contains("rebase unfinished"), "{problem}");
}

/// Leaves unit 5 stuck in a build that was to resolve a conflict in `thing.txt`, whose session ran
/// `work` and died. Returns the `PATH` of fakes that pass, and the base's commit it conflicts with.
fn stuck_resolving(repo: &Repo, work: &str) -> (String, String) {
    repo.standards_commit();
    counted_check(repo, false);
    main_published(repo);
    let path = tools(repo, &Fakes::passing());
    // Met in `ship`, after a review passed, and not before `verify`.
    set_manifest(repo, "[run]\nrebase_on_resume = false\n");
    let theirs = base_advanced(repo, "thing.txt", "theirs");
    script(&bin(repo), "on-rebuild", &format!("{work}\nkill $PPID"));
    run_with(repo, &path, &["--max-attempts", "1"]).failure();
    set_manifest(repo, "");
    assert_eq!(recorded_base(repo), theirs, "`ship` moved it for the build");
    (path, theirs)
}

const STARTED: &str = "git rebase origin/main >/dev/null 2>&1; echo half > thing.txt";

#[test]
fn a_rebase_a_stopped_build_left_unfinished_goes_back_to_build_with_its_conflicts() {
    let finish = format!(
        "cat thing.txt > \"$(dirname \"$0\")/half\"\n{}",
        RESOLVE.split_once("2>&1\n").unwrap().1
    );
    // The base has not moved since the conflict, and then it has.
    for moves_again in [false, true] {
        let repo = Repo::new();
        let (path, theirs) = stuck_resolving(&repo, STARTED);
        let tip = if moves_again {
            base_advanced(&repo, "other.txt", "other")
        } else {
            theirs.clone()
        };
        script(&bin(&repo), "on-rebuild", &finish);
        let events = out_of(run(&repo, &path).success());
        // The build finishes the rebase onto the base it was started onto, and `verify` meets the
        // newer one.
        let mut expected = vec![json!({
            "unit": 5, "state": "build", "rebase": "conflict", "onto": theirs, "base": theirs,
        })];
        if moves_again {
            expected.push(json!({
                "unit": 5, "state": "verify", "rebase": "clean", "onto": tip, "base": theirs,
            }));
        }
        assert_eq!(rebases(&events), expected.iter().collect::<Vec<_>>());
        assert_eq!(
            first_move(&events)["conflicts"],
            json!([{"file": "thing.txt", "commit": theirs}])
        );
        let half = std::fs::read_to_string(bin(&repo).join("half")).unwrap();
        assert_eq!(half, "half\n", "the half-done resolution was still there");
        assert_eq!(laps(&repo), ["short"]);
        assert_eq!(branch_parent(&repo), tip);
        assert_eq!(events.last().unwrap()["waiting"], "merge");
    }
}

#[test]
fn a_rebase_a_stopped_build_left_resolved_and_staged_is_finished_by_ns() {
    let repo = Repo::new();
    let (path, theirs) = stuck_resolving(
        &repo,
        "git rebase origin/main >/dev/null 2>&1; echo resolved > thing.txt; git add -A",
    );
    script(&bin(&repo), "on-rebuild", "true");
    let events = out_of(run(&repo, &path).success());
    assert_eq!(
        rebases(&events),
        [&json!({"unit": 5, "state": "build", "rebase": "clean", "onto": theirs, "base": theirs})]
    );
    let told = rebuild_prompt(&repo);
    assert!(told.contains("so there is none left to resolve"), "{told}");
    let ws = repo.workspace("5");
    assert_eq!(
        std::fs::read_to_string(ws.join("thing.txt")).unwrap(),
        "resolved\n"
    );
    assert_eq!(laps(&repo), ["short"]);
    assert_eq!(branch_parent(&repo), theirs);
    assert_eq!(events.last().unwrap()["waiting"], "merge");
}

#[test]
fn a_base_that_conflicts_again_before_the_first_conflict_is_resolved_still_gets_the_short_lap() {
    let repo = Repo::new();
    let (path, _) = stuck_resolving(&repo, "");
    let tip = base_advanced(&repo, "thing.txt", "theirs again");
    script(&bin(&repo), "on-rebuild", RESOLVE);
    let events = out_of(run(&repo, &path).success());
    assert_eq!(rebases(&events)[0]["rebase"], "conflict");
    assert!(rebuild_prompt(&repo).contains(&format!("thing.txt (changed by {tip})")));
    // The lap compares the resolution with the change as it was before the first conflict.
    assert_eq!(laps(&repo), ["short"]);
    let verify = verify_prompt(&repo, 2);
    assert!(
        verify.contains("# A rebase conflict was resolved") && !verify.contains("theirs"),
        "{verify}"
    );
    assert_eq!(branch_parent(&repo), tip);
}

#[test]
fn a_conflict_the_base_took_back_is_rebased_cleanly_and_the_build_is_told_it_is_gone() {
    let repo = Repo::new();
    let (path, _) = stuck_resolving(&repo, "");
    let other = repo.path.parent().unwrap().join("other");
    git(&other, &["rm", "-q", "thing.txt"]);
    git(&other, &["commit", "-q", "-m", "take it back"]);
    git(&other, &["push", "-q", "origin", "main"]);
    script(&bin(&repo), "on-rebuild", "true");
    let events = out_of(run(&repo, &path).success());
    assert_eq!(rebases(&events)[0]["rebase"], "clean");
    let told = rebuild_prompt(&repo);
    assert!(told.contains("so there is none left to resolve"), "{told}");
    assert_eq!(events.last().unwrap()["waiting"], "merge");
}

#[test]
fn a_rebase_a_stopped_run_did_not_finish_checking_is_checked_on_the_next_resume() {
    let repo = Repo::new();
    let path = waiting_before(&repo, "verify", false);
    let before = recorded_base(&repo);
    let tip = base_advanced(&repo, "other.txt", "other");
    // As a run killed right after its rebase leaves the unit: the branch moved, its base did not.
    let ws = repo.workspace("5");
    git(&ws, &["fetch", "-q", "origin", "main"]);
    git(&ws, &["rebase", "-q", "origin/main"]);
    let events = out_of(run(&repo, &path).success());
    assert_eq!(
        rebases(&events),
        [&json!({"unit": 5, "state": "verify", "rebase": "clean", "onto": tip, "base": before})]
    );
    assert_eq!(check_runs(&repo), 2);
    assert_eq!(first_move(&events)["to"], "review", "{events:?}");
    assert_eq!(recorded_base(&repo), tip);
}

#[test]
fn a_workspace_a_check_left_changed_does_not_pass_for_the_builds_after_a_rebase() {
    let repo = Repo::new();
    let path = waiting_before(&repo, "verify", false);
    let ws = repo.workspace("5");
    std::fs::write(ws.join("stray.txt"), "stray\n").unwrap();
    git(&ws, &["add", "-A"]);
    git(&ws, &["commit", "-q", "--amend", "--no-edit"]);
    base_advanced(&repo, "other.txt", "other");
    let events = out_of(run_with(&repo, &path, &["--max-attempts", "1"]).failure());
    assert_eq!(rebases(&events)[0]["rebase"], "clean");
    assert_eq!(first_move(&events)["reason"], "went_wrong");
    assert!(read(&repo, "evidence.md").contains("not as the build left it"));
}

#[test]
fn uncommitted_work_in_a_unit_resumed_in_verify_or_review_is_rebased_and_held_to_the_rebased_commit(
) {
    for state in ["verify", "review"] {
        let repo = Repo::new();
        let path = waiting_before(&repo, state, false);
        let before = recorded_base(&repo);
        let ws = repo.workspace("5");
        std::fs::write(ws.join("stray.txt"), "stray\n").unwrap();
        let tip = base_advanced(&repo, "other.txt", "other");
        let events = out_of(run_with(&repo, &path, &["--max-attempts", "1"]).failure());
        assert_eq!(
            rebases(&events),
            [&json!({"unit": 5, "state": state, "rebase": "clean", "onto": tip, "base": before})]
        );
        // A check must only look, and the stray file is not the build's.
        assert_eq!(first_move(&events)["reason"], "went_wrong", "{state}");
        assert_eq!(git(&ws, &["status", "--porcelain"]), "?? stray.txt\n");
        assert_eq!(
            std::fs::read_to_string(ws.join("stray.txt")).unwrap(),
            "stray\n"
        );
        assert_eq!(branch_parent(&repo), tip);

        // Held to the rebased commit: without the stray file the workspace is as the build left
        // it, so the failed check has nothing new to judge.
        std::fs::remove_file(ws.join("stray.txt")).unwrap();
        let events = out_of(run_with(&repo, &path, &["--max-attempts", "1"]));
        assert_eq!(
            first_move(&events)["reason"],
            format!("nothing changed since {state} failed"),
            "{events:?}"
        );
    }
}

#[test]
fn uncommitted_work_over_a_commit_the_build_did_not_leave_does_not_pass_after_a_rebase() {
    let repo = Repo::new();
    let path = waiting_before(&repo, "verify", false);
    let ws = repo.workspace("5");
    std::fs::write(ws.join("committed.txt"), "committed\n").unwrap();
    git(&ws, &["add", "-A"]);
    git(&ws, &["commit", "-q", "--amend", "--no-edit"]);
    std::fs::write(ws.join("stray.txt"), "stray\n").unwrap();
    base_advanced(&repo, "other.txt", "other");
    let events = out_of(run_with(&repo, &path, &["--max-attempts", "1"]).failure());
    assert_eq!(rebases(&events)[0]["rebase"], "clean");
    assert_eq!(first_move(&events)["reason"], "went_wrong");
    assert!(read(&repo, "evidence.md").contains("not as the build left it"));
    assert_eq!(git(&ws, &["status", "--porcelain"]), "?? stray.txt\n");

    // Not even the commit is the build's, so the check goes wrong again without the stray file.
    std::fs::remove_file(ws.join("stray.txt")).unwrap();
    let events = out_of(run_with(&repo, &path, &["--max-attempts", "1"]).failure());
    assert_eq!(first_move(&events)["reason"], "went_wrong", "{events:?}");
}
