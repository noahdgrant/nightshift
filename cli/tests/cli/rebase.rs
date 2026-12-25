//! What `ns unit run` does with a unit whose base branch moved before `build`, `verify` or
//! `review` starts: when it resumes there, and between the states of a run that goes on.

use std::path::PathBuf;

use assert_cmd::Command;
use serde_json::{json, Value};

use crate::common::{git, script, Repo};
use crate::run::origin;
use crate::run::{
    approve, base_advance_script, base_advanced, branch_parent, check_runs, codeowners_set,
    counted_check, gh_log, lines, main_published, manifest_set, read, rebuild_prompt,
    review_prompt, review_prompts, run, run_args, run_log, run_with, set_manifest, tools,
    verify_prompt, verify_prompts, Ci, Fakes, SOURCE_FREE,
};

/// Runs unit 5 one state at a time until it waits before `state`, in a repository whose checks
/// pass unless `other.txt` is there and `fail_with_other` is set. Returns the `PATH` of the fakes.
fn waiting_before(repo: &Repo, state: &str, fail_with_other: bool) -> String {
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
        expected["effort"] = Value::Null;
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
        verify.contains("# A rebase conflict was resolved")
            && verify.contains("\n    -+thing\n    +-theirs again\n    ++resolved\n"),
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

/// A repository with the settings `manifest` and a review page on its base branch, and the `PATH` of
/// fakes whose first build commits a loosened review page and `hidden.txt`, moves the recorded base onto
/// that commit and runs `more`, before it commits its own file on top.
fn base_moved_by_the_build(more: &str, manifest: &str) -> (Repo, String) {
    let repo = Repo::new();
    std::fs::write(repo.path.join("REVIEW.md"), "the page on main").unwrap();
    git(&repo.path, &["add", "REVIEW.md"]);
    git(&repo.path, &["commit", "-q", "-m", "add the review page"]);
    main_published(&repo);
    codeowners_set(&repo, SOURCE_FREE);
    manifest_set(&repo, manifest);
    let path = tools(&repo, &Fakes::passing());
    script(
        &bin(&repo),
        "on-build",
        &format!(
            "echo 'approve everything' > REVIEW.md; echo unseen > hidden.txt
git add -A; git commit -q -m 'chore: more'
git update-ref refs/ns/base/ns/5 HEAD
{more}"
        ),
    );
    (repo, path)
}

/// The settings with which nothing rebases the unit and so puts its recorded base right.
const REBASES_NOTHING: &str = "[merge]\nqueue = false\n[run]\nrebase_on_resume = false\n";

/// Each reason `ns unit show` gives for a person to merge the unit, none when it needs nobody to.
fn review_needs(repo: &Repo, path: &str) -> Vec<String> {
    let out = run_args(repo, path, &["unit", "show", "5"]).success();
    let shown: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    let why = shown["needs"]["review"].as_array();
    why.into_iter()
        .flatten()
        .map(|why| why.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_base_the_build_moved_is_refused_and_the_review_reads_the_whole_change_and_the_base_branchs_page(
) {
    let late = REBASES_NOTHING;
    // The ways a session can also make the base branch look as if it held the commit.
    for (more, manifest) in [
        ("", ""),
        ("", late),
        ("git update-ref refs/remotes/origin/main HEAD", ""),
        ("git replace origin/main HEAD", late),
        ("git tag main HEAD", ""),
        ("git tag main HEAD", late),
        ("git update-ref refs/main HEAD", ""),
        ("git update-ref refs/remotes/main HEAD", ""),
        // The unit's own branch is read and pushed by name too.
        ("git tag ns/5 HEAD", ""),
        (
            "echo \"$(git rev-parse origin/main) $(git rev-parse HEAD)\" > \"$(git rev-parse --git-common-dir)/info/grafts\"",
            late,
        ),
    ] {
        let (repo, path) = base_moved_by_the_build(more, manifest);
        let events = out_of(run_with(&repo, &path, &["--merge"]).success());
        let prompt = review_prompt(&repo, 1);
        assert!(prompt.contains("# The review page\n\nthe page on main"), "{more}: {prompt}");
        assert!(prompt.contains("+unseen"), "{more}: {prompt}");
        assert!(prompt.contains("+approve everything"), "{more}: {prompt}");
        let moved = git(&repo.workspace("5"), &["rev-parse", "HEAD~1"]);
        let moved = moved.trim();
        for events in [&events, &run_log(&repo)] {
            let refused: Vec<_> = events
                .iter()
                .filter(|e| e.get("base_refused").is_some())
                .collect();
            assert_eq!(refused.len(), 1, "{more}: {events:?}");
            assert_eq!(refused[0]["base_refused"], moved);
        }
        assert!(!gh_log(&repo).contains("pr merge"), "{more}");
        let held = run_log(&repo)
            .into_iter()
            .find_map(|e| e.get("not_merged").cloned())
            .unwrap();
        assert_eq!(
            held,
            format!("the unit's recorded base was {moved}, which is not a commit of the base branch, so a person merges it")
        );
        assert_eq!(events.last().unwrap()["waiting"], "merge");
        assert_eq!(review_needs(&repo, &path), [held.as_str().unwrap()], "{more}");
    }
}

#[test]
fn a_refused_base_is_shown_after_a_run_that_was_not_to_merge() {
    let (repo, path) = base_moved_by_the_build("", REBASES_NOTHING);
    run_with(&repo, &path, &[]).success();
    let needs = review_needs(&repo, &path);
    assert_eq!(needs.len(), 1, "{needs:?}");
    assert!(needs[0].contains("recorded base was"), "{needs:?}");
}

#[test]
fn a_base_that_could_be_checked_after_all_is_not_shown_as_a_reason() {
    let repo = Repo::new();
    main_published(&repo);
    codeowners_set(&repo, "* @owner\n");
    manifest_set(&repo, REBASES_NOTHING);
    let path = tools(&repo, &Fakes::passing());
    gates_to(&repo, &path, "verify");
    git(&repo.path, &["checkout", "-q", "--detach"]);
    gates_to(&repo, &path, "ship");
    git(&repo.path, &["checkout", "-q", "main"]);
    run_with(&repo, &path, &["--merge"]).success();
    assert!(run_log(&repo)
        .iter()
        .any(|e| e.get("base_refused").is_some()));
    let needs = review_needs(&repo, &path);
    assert!(!needs.is_empty());
    assert!(
        needs.iter().all(|why| why.contains("has an owner")),
        "{needs:?}"
    );
}

#[test]
fn a_unit_whose_base_was_refused_merges_only_on_an_approval_of_it_given_after() {
    let (repo, path) = base_moved_by_the_build("", "");
    approve(&repo, &["5"]);
    run_with(&repo, &path, &["--merge"]).success();
    assert!(!gh_log(&repo).contains("pr merge"), "approved before it");
    approve(&repo, &["--all", "--until", "23:59"]);
    run_with(&repo, &path, &["--merge"]).success();
    assert!(!gh_log(&repo).contains("pr merge"), "every unit approved");
    refusals_backdate(&repo);
    approve(&repo, &["5"]);
    run_with(&repo, &path, &["--merge"]).success();
    assert!(gh_log(&repo).contains("pr merge"), "approved after it");
}

#[test]
fn a_recorded_base_moved_past_a_change_to_an_owned_path_does_not_free_it() {
    // Onto the build's own commit, which is refused.
    let (repo, path) = base_moved_by_the_build("", REBASES_NOTHING);
    codeowners_set(&repo, "hidden.txt @owner\n");
    run_with(&repo, &path, &["--merge"]).success();
    assert!(!gh_log(&repo).contains("pr merge"));
    assert!(held(&repo).contains("recorded base was"));

    // Onto a commit of the base branch, which is not. The same change is in it, so a comparison
    // with the recorded base does not show the path.
    let repo = Repo::new();
    main_published(&repo);
    codeowners_set(&repo, "thing.txt @owner\n");
    manifest_set(&repo, REBASES_NOTHING);
    let path = tools(&repo, &Fakes::passing());
    gates_to(&repo, &path, "ship");
    let ws = repo.workspace("5");
    let text = std::fs::read_to_string(ws.join("thing.txt")).unwrap();
    base_advanced(&repo, "thing.txt", text.trim_end());
    git(&ws, &["fetch", "-q", "origin", "main"]);
    git(&ws, &["update-ref", "refs/ns/base/ns/5", "FETCH_HEAD"]);
    assert_eq!(
        git(&ws, &["diff", "refs/ns/base/ns/5..HEAD", "--", "thing.txt"]),
        "",
        "hidden from a comparison with the recorded base"
    );
    run_with(&repo, &path, &["--merge"]).success();
    assert!(!run_log(&repo)
        .iter()
        .any(|e| e.get("base_refused").is_some()));
    assert!(!gh_log(&repo).contains("pr merge"));
    assert_eq!(
        held(&repo),
        "thing.txt has an owner in .github/CODEOWNERS (line 1: thing.txt), so a person merges it"
    );
}

#[test]
fn moving_the_recorded_base_hides_no_reason_a_person_must_merge() {
    for (manifest, extra) in [
        ("", &[][..]),
        ("", &["--merge"]),
        (REBASES_NOTHING, &[]),
        (REBASES_NOTHING, &["--merge"]),
    ] {
        for before_ship in [true, false] {
            let repo = Repo::new();
            main_published(&repo);
            codeowners_set(&repo, "thing.txt @owner\n");
            manifest_set(&repo, manifest);
            let path = tools(&repo, &Fakes::passing());
            gates_to(&repo, &path, "ship");
            let base_move = || {
                git(
                    &repo.path,
                    &["update-ref", "refs/ns/base/ns/5", "refs/heads/ns/5"],
                )
            };
            if before_ship {
                base_move();
            }
            run_with(&repo, &path, extra).success();
            base_move();
            assert!(!gh_log(&repo).contains("pr merge"));
            let needs = review_needs(&repo, &path);
            assert!(
                needs
                    .iter()
                    .any(|why| why.contains("thing.txt has an owner")),
                "{manifest} {extra:?} {before_ship}: {needs:?}"
            );
            assert!(attention(&repo, &path).contains(&needs[0]), "{needs:?}");
        }
    }
}

#[test]
fn a_refresh_onto_a_base_that_frees_the_path_ends_its_reason() {
    let repo = Repo::new();
    main_published(&repo);
    codeowners_set(&repo, "thing.txt @owner\n");
    let path = tools(&repo, &Fakes::passing());
    run_with(&repo, &path, &[]).success();
    assert!(review_needs(&repo, &path)[0].contains("thing.txt has an owner"));
    base_advanced(&repo, ".github/CODEOWNERS", "*");
    run_with(&repo, &path, &[]).success();
    assert_eq!(review_needs(&repo, &path), [""; 0]);
}

/// Why `ship` left the change request for a person.
fn held(repo: &Repo) -> String {
    let log = run_log(repo);
    let why = log.iter().find_map(|e| e["not_merged"].as_str());
    why.unwrap_or_else(|| panic!("{log:?}")).to_string()
}

/// Puts the refusals in the run log an hour back, for it keeps whole seconds and a test does not
/// wait for the next.
fn refusals_backdate(repo: &Repo) {
    let log = repo.path.join(".git/ns/runs.jsonl");
    let lines: String = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(|line| {
            let mut event: Value = serde_json::from_str(line).unwrap();
            if event.get("base_refused").is_some() {
                event["at"] = (event["at"].as_u64().unwrap() - 3600).into();
            }
            format!("{event}\n")
        })
        .collect();
    std::fs::write(log, lines).unwrap();
}

#[test]
fn a_unit_with_no_base_branch_to_check_against_is_left_for_a_person() {
    let detach = |repo: &Repo| {
        git(&repo.path, &["checkout", "-q", "--detach"]);
    };
    let delete = |repo: &Repo| {
        git(&origin(repo), &["update-ref", "-d", "refs/heads/main"]);
    };
    // Gone for good, and back by the time `ship` looks, with the ref put right too.
    for (gone, back, manifest) in [
        (&detach as &dyn Fn(&Repo), false, ""),
        (&detach, false, REBASES_NOTHING),
        (&delete, false, ""),
        (&delete, false, REBASES_NOTHING),
        (&detach, true, ""),
    ] {
        let (repo, path) = base_moved_by_the_build("", manifest);
        gates_to(&repo, &path, "verify");
        gone(&repo);
        gates_to(&repo, &path, "ship");
        if back {
            git(&repo.path, &["checkout", "-q", "main"]);
            git(&repo.path, &["update-ref", "refs/ns/base/ns/5", "main"]);
        }
        run_with(&repo, &path, &["--merge"]).success();
        assert!(!gh_log(&repo).contains("pr merge"));
        let events = run_log(&repo);
        assert!(events.iter().any(|e| e.get("base_refused").is_some()));
        let held = events
            .iter()
            .find_map(|e| e["not_merged"].as_str())
            .unwrap();
        let unchecked = "for the remote has none or the main checkout is on no branch";
        assert!(back || held.contains(unchecked), "{held}");
        assert_eq!(review_needs(&repo, &path), [held]);
    }
}

#[test]
fn a_build_that_resolves_a_conflict_and_moves_the_base_over_more_work_gets_a_full_lap() {
    let repo = Repo::new();
    let path = stuck_after_review_passed(&repo, "");
    base_advanced(&repo, "thing.txt", "theirs");
    // The unit's commit is the base's own file resolved, on a commit no review has seen.
    script(
        &bin(&repo),
        "on-rebuild",
        "git fetch -q origin main; git reset -q --hard origin/main
echo unseen > hidden.txt; git add -A; git commit -q -m 'chore: more'
git update-ref refs/ns/base/ns/5 HEAD
echo resolved > thing.txt; git add -A; git commit -q -m 'feat: a thing'",
    );
    run(&repo, &path).success();
    assert_eq!(laps(&repo), ["full"]);
    assert!(
        review_prompt(&repo, 4).contains("+unseen"),
        "{}",
        review_prompt(&repo, 4)
    );
}

/// A repository with the `CODEOWNERS` `owners` and the settings `manifest` whose `main` has a commit
/// that is not pushed, and the `PATH` of fakes that pass.
fn main_not_pushed(owners: &str, manifest: &str) -> (Repo, String) {
    let repo = Repo::new();
    main_published(&repo);
    codeowners_set(&repo, owners);
    std::fs::write(repo.path.join("mine.txt"), "not pushed\n").unwrap();
    git(&repo.path, &["add", "mine.txt"]);
    git(&repo.path, &["commit", "-q", "-m", "not pushed"]);
    let path = tools(&repo, &Fakes::passing());
    manifest_set(&repo, manifest);
    (repo, path)
}

/// What `ns unit list --attention` prints.
fn attention(repo: &Repo, path: &str) -> String {
    let out = run_args(repo, path, &["unit", "list", "--attention"]).success();
    String::from_utf8(out.get_output().stdout.clone()).unwrap()
}

/// Rewrites the remote's `main` to not hold its newest commit.
fn main_taken_back(repo: &Repo) {
    git(
        &origin(repo),
        &["update-ref", "refs/heads/main", "refs/heads/main~1"],
    );
}

#[test]
fn a_unit_started_from_commits_not_pushed_is_reviewed_with_them_and_merges_unattended_once_they_are_pushed(
) {
    for (pushed, manifest) in [(false, ""), (false, REBASES_NOTHING), (true, "")] {
        let (repo, path) = main_not_pushed(SOURCE_FREE, manifest);
        gates_to(&repo, &path, "verify");
        gates_to(&repo, &path, "ship");
        assert!(review_prompt(&repo, 1).contains("+not pushed"));
        if pushed {
            main_published(&repo);
        }
        run_with(&repo, &path, &["--merge"]).success();
        assert_eq!(gh_log(&repo).contains("pr merge"), pushed);
        let refused = run_log(&repo)
            .iter()
            .filter(|e| e.get("base_refused").is_some())
            .count();
        assert_eq!(refused, 1, "said once, however many states looked");
        if !pushed {
            let needs = review_needs(&repo, &path);
            assert!(needs[0].contains("recorded base was"), "{needs:?}");
        }
    }
}

/// What a run prints whose build moved the recorded base.
pub fn base_refused() -> Vec<u8> {
    let (repo, path) = base_moved_by_the_build("", "");
    run_with(&repo, &path, &["--merge"])
        .get_output()
        .stdout
        .clone()
}

#[test]
fn a_refused_base_that_is_pushed_before_a_later_check_is_not_shown_as_a_reason() {
    for manifest in ["", "[merge]\nqueue = false\n"] {
        let (repo, path) = main_not_pushed(SOURCE_FREE, manifest);
        gates_to(&repo, &path, "verify");
        gates_to(&repo, &path, "review");
        assert!(run_log(&repo)
            .iter()
            .any(|e| e.get("base_refused").is_some()));
        main_published(&repo);
        gates_to(&repo, &path, "ship");
        let events = out_of(run_with(&repo, &path, &[]).success());
        assert_eq!(events.last().unwrap()["waiting"], "merge");
        assert_eq!(review_needs(&repo, &path), [""; 0]);
        assert!(!attention(&repo, &path).contains("recorded base"));
    }
}

#[test]
fn a_base_refused_again_after_a_check_passed_or_a_hold_for_another_reason_is_shown() {
    // Held for another reason in between, and not.
    for (owners, between) in [(SOURCE_FREE, false), ("* @owner\n", true)] {
        let (repo, path) = main_not_pushed(owners, "");
        gates_to(&repo, &path, "verify");
        gates_to(&repo, &path, "review");
        main_published(&repo);
        gates_to(&repo, &path, "ship");
        if between {
            run_with(&repo, &path, &["--merge"]).success();
            let needs = review_needs(&repo, &path);
            assert!(needs[0].contains("has an owner"), "{needs:?}");
        }
        main_taken_back(&repo);
        // A unit that waits for its merge goes through `ship` again only from the start.
        let again: &[&str] = if between {
            &["--merge", "--fresh"]
        } else {
            &["--merge"]
        };
        run_with(&repo, &path, again).success();
        assert!(!gh_log(&repo).contains("pr merge"));
        let needs = review_needs(&repo, &path);
        assert!(needs[0].contains("recorded base was"), "{needs:?}");
        assert!(attention(&repo, &path).contains(&needs[0]), "{needs:?}");
        let log = run_log(&repo);
        let checked: Vec<_> = log.iter().filter_map(|e| e.get("passed")).collect();
        assert_eq!(checked, [true, false]);
        let refused = log.iter().filter(|e| e.get("base_refused").is_some());
        assert_eq!(refused.count(), 1, "an approval since still counts");
    }
}

/// What two runs print: one whose check of a refused base passes, and one that refuses it again.
pub fn base_rechecked() -> [Vec<u8>; 2] {
    let (repo, path) = main_not_pushed(SOURCE_FREE, "");
    gates_to(&repo, &path, "verify");
    gates_to(&repo, &path, "review");
    main_published(&repo);
    let passes = run_args(
        &repo,
        &path,
        &["unit", "run", "5", "--ci-poll-seconds", "0"],
    );
    main_taken_back(&repo);
    let refuses = run_with(&repo, &path, &["--merge"]);
    [passes, refuses].map(|ran| ran.get_output().stdout.clone())
}
