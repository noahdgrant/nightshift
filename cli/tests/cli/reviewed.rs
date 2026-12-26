//! `ship` pushes and merges only the commit the last review passed, whatever becomes of the unit's
//! branch, which any session in the repository can move.

use serde_json::{json, Value};

use crate::common::{git, script, Repo};
use crate::risk::{tools_kept, BARE};
use crate::run::{
    base_advance_script, base_advanced, base_advanced_for_ship, base_moves_on_checks,
    codeowners_set, conflict_resolved, forge_mark, gh_log, lines, main_published, manifest_set,
    moves, origin, out_of_rounds, read, review_prompt, review_prompts, run_args, run_log, run_with,
    tools, verify_prompts, Ci, Fakes, Summary, FAIL, INCONCLUSIVE, SOURCE_FREE,
};

fn bin(repo: &Repo) -> std::path::PathBuf {
    repo.path.parent().unwrap().join("bin")
}

/// A shell script that points `ns/5` at a commit no review has seen, whose id it writes to
/// `bin/unseen`: the unit's change with the file `unseen.txt` added. It moves the ref alone, as a
/// session in another workspace would, and only the first time it runs. The file names the commit
/// before, so that two of these in one second are two commits.
fn move_script(repo: &Repo) -> String {
    format!(
        r#"[ -e "{bin}/unseen" ] && exit 0
cd "{repo}" || exit 1
export GIT_INDEX_FILE="{bin}/index" GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
git read-tree refs/heads/ns/5
blob=$(echo "unseen after $(git rev-parse refs/heads/ns/5)" | git hash-object -w --stdin)
git update-index --add --cacheinfo "100644,$blob,unseen.txt"
commit=$(git commit-tree "$(git write-tree)" -p refs/heads/ns/5~1 -m 'feat: unseen')
git update-ref refs/heads/ns/5 "$commit"
echo "$commit" > "{bin}/unseen""#,
        bin = bin(repo).display(),
        repo = repo.path.display(),
    )
}

/// Points `ns/5` at a commit no review has seen, now, and returns it.
fn branch_moved(repo: &Repo) -> String {
    script(&bin(repo), "move-now", &move_script(repo));
    let ran = std::process::Command::new(bin(repo).join("move-now"))
        .status()
        .unwrap();
    assert!(ran.success());
    unseen(repo)
}

fn unseen(repo: &Repo) -> String {
    let commit = std::fs::read_to_string(bin(repo).join("unseen")).unwrap();
    commit.trim().to_string()
}

fn commit_of(repo: &Repo, name: &str) -> String {
    git(&repo.path, &["rev-parse", name]).trim().to_string()
}

/// The commit `ns/5` is at on the remote. Empty when it was never pushed.
fn pushed(repo: &Repo) -> String {
    git(&repo.path, &["ls-remote", "origin", "refs/heads/ns/5"])
        .split('\t')
        .next()
        .unwrap()
        .to_string()
}

/// The commits the forge was asked to merge.
fn merged(repo: &Repo) -> Vec<String> {
    let log = gh_log(repo);
    log.lines()
        .filter_map(|l| l.split_once("--match-head-commit "))
        .map(|(_, commit)| commit.trim().to_string())
        .collect()
}

/// A repository whose units `ns` may merge, and the `PATH` of fakes that behave as `fakes`.
fn mergeable(fakes: &Fakes) -> (Repo, String) {
    let repo = Repo::new();
    main_published(&repo);
    codeowners_set(&repo, SOURCE_FREE);
    let path = tools(&repo, fakes);
    (repo, path)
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

fn unreviewed(events: &[Value]) -> Vec<&Value> {
    events
        .iter()
        .filter(|e| e.get("unreviewed").is_some())
        .collect()
}

/// A run of a unit whose branch moved after its review passed, for the events it prints.
pub fn moved_before_ship() -> assert_cmd::assert::Assert {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "ship");
    branch_moved(&repo);
    run_with(&repo, &path, &["--merge"])
}

/// What `ns unit show 5` says.
fn shown(repo: &Repo, path: &str) -> Value {
    let out = run_args(repo, path, &["unit", "show", "5"]).success();
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

/// Has the fake harness run `run` when it says `says`, in every session that does.
fn claude_hooked(repo: &Repo, says: &str, run: &str) {
    let claude = std::fs::read_to_string(bin(repo).join("claude")).unwrap();
    assert_eq!(claude.matches(says).count(), 1);
    script(
        &bin(repo),
        "claude",
        &claude.replace(says, &format!("{run} {says}")),
    );
}

/// How many sessions of `verify` and of `review` have run.
fn judged(repo: &Repo) -> (usize, usize) {
    (verify_prompts(repo), review_prompts(repo))
}

/// Adds a commit with a file as a person does in the unit's workspace, and returns the commit.
fn person_commits(repo: &Repo) -> String {
    let ws = repo.workspace("5");
    std::fs::write(ws.join("person.txt"), "a person's edit\n").unwrap();
    git(&ws, &["add", "-A"]);
    git(
        &ws,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "-m",
            "fix: by a person",
        ],
    );
    commit_of(repo, "ns/5")
}

#[test]
fn a_branch_moved_after_the_review_passed_is_not_pushed_or_merged_before_it_is_judged() {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "ship");
    let passed = commit_of(&repo, "ns/5");
    let moved = branch_moved(&repo);
    // What the forge and the remote were given by the time a session judges the commit.
    script(
        &bin(&repo),
        "on-verify",
        &format!(
            "git ls-remote origin refs/heads/ns/5 > '{0}/pushed-at-verify'; cp '{0}/gh.log' '{0}/gh-at-verify'
ls > '{0}/files-at-verify'",
            bin(&repo).display()
        ),
    );
    let events = out_of(run_with(&repo, &path, &["--merge"]).success());
    let said = unreviewed(&events);
    assert_eq!(said.len(), 1, "{events:?}");
    assert_eq!(said[0]["unreviewed"], moved);
    assert_eq!(said[0]["reviewed"], passed);
    let at_verify = |file: &str| std::fs::read_to_string(bin(&repo).join(file)).unwrap();
    assert_eq!(at_verify("pushed-at-verify"), "");
    assert!(!at_verify("gh-at-verify").contains("pr create"));
    assert!(at_verify("files-at-verify").contains("unseen.txt"));
    assert!(review_prompt(&repo, 4).contains("+unseen"));
    let back = events.iter().find(|e| e["from"] == "ship").unwrap();
    assert_eq!(
        (&back["to"], &back["reason"]),
        (&json!("verify"), &json!("unreviewed"))
    );
    assert_eq!(merged(&repo), [moved]);
}

#[test]
fn a_branch_moved_while_ship_waits_for_checks_or_after_the_push_does_not_change_what_merges() {
    for hook in ["on-pr-create", "on-pr-checks", "on-pr-merge"] {
        for manifest in ["", "[merge]\nqueue = false\n"] {
            let (repo, path) = mergeable(&Fakes::passing());
            manifest_set(&repo, manifest);
            gates_to(&repo, &path, "ship");
            let passed = commit_of(&repo, "ns/5");
            script(&bin(&repo), hook, &move_script(&repo));
            run_with(&repo, &path, &["--merge"]).failure();
            assert_ne!(unseen(&repo), passed);
            assert_eq!(pushed(&repo), passed, "{hook} {manifest}");
            assert_eq!(merged(&repo), [passed], "{hook} {manifest}");
            // The work no change request holds is not deleted with the branch.
            assert_eq!(commit_of(&repo, "ns/5"), unseen(&repo));
        }
    }
}

#[test]
fn a_branch_moved_while_ship_waits_is_not_rebased_onto_a_base_that_moved_too() {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "ship");
    let passed = commit_of(&repo, "ns/5");
    let both = format!(
        "{}\n{}",
        move_script(&repo),
        base_advance_script(&repo, "other.txt", "other")
    );
    script(&bin(&repo), "on-pr-checks", &both);
    script(
        &bin(&repo),
        "on-verify",
        &format!(
            "git ls-remote origin refs/heads/ns/5 > '{}/pushed-at-verify'",
            bin(&repo).display()
        ),
    );
    let events = out_of(run_with(&repo, &path, &["--merge"]).success());
    assert_eq!(unreviewed(&events)[0]["unreviewed"], unseen(&repo));
    let at_verify = std::fs::read_to_string(bin(&repo).join("pushed-at-verify")).unwrap();
    assert!(at_verify.starts_with(&passed), "{at_verify}");
    assert!(review_prompt(&repo, 4).contains("+unseen"));
}

#[test]
fn a_unit_nothing_else_touches_merges_the_commit_its_review_passed_and_is_judged_once() {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "ship");
    let passed = commit_of(&repo, "ns/5");
    let events = out_of(run_with(&repo, &path, &["--merge"]).success());
    assert_eq!(pushed(&repo), passed);
    assert_eq!(merged(&repo), [passed]);
    assert!(unreviewed(&events).is_empty());
    assert_eq!(judged(&repo), (1, 3));
}

#[test]
fn commits_ns_rebases_as_others_merge_first_merge_without_another_review() {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "ship");
    let passed = commit_of(&repo, "ns/5");
    base_advanced_for_ship(&repo, "before.txt", "merged before");
    // And another while the change request's checks run, so `ship` goes round again.
    script(
        &bin(&repo),
        "on-pr-checks",
        &format!(
            "[ -e '{0}/moved' ] && exit 0\ntouch '{0}/moved'\n{1}",
            bin(&repo).display(),
            base_advance_script(&repo, "during.txt", "merged during")
        ),
    );
    let events = out_of(run_with(&repo, &path, &["--merge"]).success());
    let rebased = pushed(&repo);
    assert_ne!(rebased, passed);
    assert_eq!(merged(&repo), std::slice::from_ref(&rebased));
    let files = git(&repo.path, &["ls-tree", "--name-only", &rebased]);
    assert!(files.contains("before.txt") && files.contains("during.txt"));
    assert!(unreviewed(&events).is_empty());
    assert_eq!(judged(&repo), (1, 3));
}

#[test]
fn a_rebase_before_review_is_what_ship_merges() {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "review");
    base_advanced(&repo, "other.txt", "other");
    let events = out_of(run_with(&repo, &path, &["--merge"]).success());
    assert!(events.iter().any(|e| e["rebase"] == "clean"));
    assert!(unreviewed(&events).is_empty());
    assert_eq!(judged(&repo), (1, 3));
    assert_eq!(merged(&repo), [pushed(&repo)]);
}

/// Has every rebase in the repository end with its commit amended, as a session could have it do,
/// after `edit` and with `options`.
fn rebases_amended(repo: &Repo, edit: &str, options: &str) {
    let hooks = repo.path.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let amend = format!(
        "[ \"$1\" = rebase ] || exit 0\n{edit}\ngit add -A; \
         git -c user.name=t -c user.email=t@t commit -q --amend {options}"
    );
    script(&hooks, "post-rewrite", &amend);
}

/// Runs a unit in `ship` onto a base that moved, by `name` holding `text`, and checks that what the
/// rebase left was not taken for the commit that passed, for the reason `because`, and was judged
/// before it merged.
fn rebase_judged(repo: &Repo, path: &str, [name, text]: [&str; 2], because: &str) {
    let (verified, reviewed) = judged(repo);
    base_advanced_for_ship(repo, name, text);
    let events = out_of(run_with(repo, path, &["--merge"]).success());
    let said = unreviewed(&events);
    assert_eq!(said.len(), 1, "{events:?}");
    let why = said[0]["why"].as_str().unwrap();
    assert!(why.contains("after its rebase"), "{why}");
    assert!(why.contains(because), "{why}");
    assert!(verify_prompts(repo) > verified);
    assert_eq!(review_prompts(repo), reviewed + 3);
    assert_eq!(merged(repo), [said[0]["unreviewed"].as_str().unwrap()]);
}

const OTHER: [&str; 2] = ["other.txt", "other"];

const USERS: &str =
    "delete:\n  one\n  two\n  three\n  drop_all\n\nunused:\n  one\n  two\n  three\n  nothing\n";

/// Moves the guard that a unit added to `delete` in [`USERS`] to `unused`.
const RELOCATE: &str = r"sed -i '/require_admin/d; s/^  nothing$/  require_admin\n&/' users.txt";

/// A unit in `ship` whose build ran `edit` on the file `name`, which held `text`.
fn edited_to_ship([name, text]: [&str; 2], edit: &str) -> (Repo, String) {
    let repo = Repo::new();
    std::fs::write(repo.path.join(name), text).unwrap();
    git(&repo.path, &["add", name]);
    git(&repo.path, &["commit", "-q", "-m", "feat: a file"]);
    main_published(&repo);
    codeowners_set(&repo, SOURCE_FREE);
    let path = tools(&repo, &Fakes::passing());
    script(&bin(&repo), "on-build", edit);
    gates_to(&repo, &path, "ship");
    (repo, path)
}

#[test]
fn a_rebase_that_leaves_another_change_is_judged_before_it_ships() {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "ship");
    rebases_amended(&repo, "echo unseen > unseen.txt", "--no-edit");
    rebase_judged(
        &repo,
        &path,
        OTHER,
        "it holds another change than a rebase of",
    );
    assert!(review_prompt(&repo, 4).contains("+unseen"));
}

#[test]
fn a_rebase_that_moves_a_line_to_another_place_in_its_file_is_judged_before_it_ships() {
    let guard = r"sed -i 's/^  drop_all$/  require_admin\n&/' users.txt";
    let (repo, path) = edited_to_ship(["users.txt", USERS], guard);
    rebases_amended(&repo, RELOCATE, "--no-edit");
    rebase_judged(
        &repo,
        &path,
        OTHER,
        "it holds another change than a rebase of",
    );
    let shown = review_prompt(&repo, 4);
    assert!(shown.contains("+  require_admin\n   nothing"), "{shown}");
}

#[test]
fn a_rebase_that_leaves_another_message_is_judged_before_it_ships() {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "ship");
    rebases_amended(&repo, "", "-m 'feat!: another title' -m 'Closes #999'");
    rebase_judged(&repo, &path, OTHER, "it has another message than");
}

/// Has git keep both sides of a conflict in any file, as a session could.
const UNION: [&str; 3] = ["config", "merge.default", "union"];

#[test]
fn a_conflict_the_union_merge_resolved_is_judged_before_it_ships() {
    let limit = ["limit.txt", "limit = 10\n"];
    for by_attribute in [false, true] {
        let (repo, path) = edited_to_ship(limit, "echo 'limit = 20' > limit.txt");
        if by_attribute {
            let info = repo.path.join(".git/info");
            std::fs::create_dir_all(&info).unwrap();
            std::fs::write(info.join("attributes"), "* merge=union\n").unwrap();
        } else {
            git(&repo.path, &UNION);
        }
        let because = "conflicts, so something other than ns resolved what it holds";
        rebase_judged(&repo, &path, ["limit.txt", "limit = 5"], because);
        let shown = review_prompt(&repo, 4);
        assert!(shown.contains(" limit = 5\n+limit = 20"), "{shown}");
    }
}

#[test]
fn a_file_the_union_merge_merges_with_no_conflict_ships_without_another_review() {
    let log = ["log.md", "one\ntwo\nthree\nfour\nfive\n"];
    let (repo, path) = edited_to_ship(log, "sed -i 's/five/mine/' log.md");
    git(&repo.path, &UNION);
    base_advanced_for_ship(&repo, "log.md", "theirs\ntwo\nthree\nfour\nfive");
    let events = out_of(run_with(&repo, &path, &["--merge"]).success());
    assert!(unreviewed(&events).is_empty(), "{events:?}");
    assert_eq!(judged(&repo), (1, 3));
    assert_eq!(merged(&repo), [pushed(&repo)]);
    let kept = git(&repo.path, &["show", &format!("{}:log.md", pushed(&repo))]);
    assert_eq!(kept.trim(), "theirs\ntwo\nthree\nfour\nmine");
}

#[test]
fn a_rebase_that_git_cannot_compare_is_judged_once_more_and_the_reason_says_so() {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "ship");
    let old =
        "case \" $* \" in *' merge-tree '*) echo 'error: unknown option' >&2; exit 129;; esac\n\
               PATH=${PATH#*:} exec git \"$@\"";
    script(&bin(&repo), "git", old);
    let because = "git merge-tree failed (exit status: 129): error: unknown option";
    rebase_judged(&repo, &path, OTHER, because);
}

#[test]
fn a_conflict_resolved_in_build_ships_the_commit_judged_after_it() {
    let repo = Repo::new();
    let out = conflict_resolved(&repo, "", &Fakes::passing());
    assert_eq!(moves(out.clone()).last().unwrap(), "waiting merge");
    assert!(unreviewed(&lines(&out)).is_empty());
    let resolved = commit_of(&repo, "ns/5");
    assert_eq!(pushed(&repo), resolved);
    let log = run_log(&repo);
    let last = log.iter().rfind(|e| e["state"] == "review").unwrap();
    assert_eq!(
        (&last["judged"], &last["verdict"]),
        (&json!(resolved), &json!("PASS"))
    );
}

#[test]
fn a_unit_an_older_ns_reviewed_is_judged_once_more_and_then_ships() {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "ship");
    let passed = commit_of(&repo, "ns/5");
    let log = repo.path.join(".git/ns/runs.jsonl");
    let older: String = lines(&std::fs::read(&log).unwrap())
        .into_iter()
        .filter(|e| e["state"] != "review" || e.get("judged").is_none())
        .map(|mut e| {
            if e["state"] == "verify" {
                let entry = e.as_object_mut().unwrap();
                entry.remove("judged");
                entry.remove("verdict");
            }
            format!("{e}\n")
        })
        .collect();
    std::fs::write(&log, older).unwrap();
    let events = out_of(run_with(&repo, &path, &["--merge"]).success());
    let said = unreviewed(&events);
    assert_eq!(said.len(), 1, "{events:?}");
    assert!(said[0].get("reviewed").is_none());
    assert_eq!(verify_prompts(&repo), 2);
    assert_eq!(merged(&repo), [passed]);
}

#[test]
fn a_unit_whose_log_does_not_say_what_its_diff_was_taken_from_is_judged_once_more_after_a_rebase() {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "ship");
    let log = repo.path.join(".git/ns/runs.jsonl");
    let mut removed = 0;
    let older: String = lines(&std::fs::read(&log).unwrap())
        .into_iter()
        .map(|mut e| {
            if e.get("judged").is_some() {
                removed += usize::from(e.as_object_mut().unwrap().remove("base").is_some());
            }
            format!("{e}\n")
        })
        .collect();
    assert_eq!(removed, 2);
    std::fs::write(&log, older).unwrap();
    let because = "the run log does not say which commit the diff of";
    rebase_judged(&repo, &path, OTHER, because);
}

/// A unit stuck in `build`, for no build wrote a summary, whose commit a person then opened a change
/// request with, and the `PATH` of fakes that pass.
fn opened_with_no_summary() -> (Repo, String) {
    let never = Fakes {
        summary: Summary::Never,
        ..Fakes::passing()
    };
    let (repo, path) = mergeable(&never);
    run_with(&repo, &path, &["--merge"]).failure();
    assert_eq!(run_log(&repo).last().unwrap()["from"], "build");
    assert!(!repo.workspace("5").join(".ns/5/build.md").exists());
    git(&repo.path, &["push", "-q", "origin", "ns/5"]);
    let path = tools(&repo, &Fakes::passing());
    forge_mark(&repo, "opened", "");
    (repo, path)
}

#[test]
fn a_unit_taken_over_with_no_build_summary_merges_however_often_the_base_moves() {
    let (repo, path) = opened_with_no_summary();
    let (opened, base) = (commit_of(&repo, "ns/5"), commit_of(&repo, "ns/5~1"));
    base_advanced(&repo, "other.txt", "other");
    base_moves_on_checks(&repo, 2);
    let events = out_of(run_with(&repo, &path, &["--merge"]).success());
    assert!(unreviewed(&events).is_empty(), "{events:?}");
    assert_eq!(judged(&repo), (0, 0));
    let head = pushed(&repo);
    assert_ne!(head, opened);
    assert_eq!(merged(&repo), std::slice::from_ref(&head));
    let files = git(&repo.path, &["ls-tree", "--name-only", &head]);
    assert!(files.contains("other.txt") && files.contains("moved.txt"));
    let log = run_log(&repo);
    let start = log.iter().find(|e| e.get("judged").is_some()).unwrap();
    assert_eq!(
        (&start["judged"], &start["base"], &start["verdict"]),
        (&json!(opened), &json!(base), &json!("TAKEN_OVER"))
    );
}

/// Has every rebase in the repository add a file to the unit's commit, and returns the hook that does.
fn rebases_add_unseen(repo: &Repo) -> std::path::PathBuf {
    rebases_amended(repo, "echo unseen > unseen.txt", "--no-edit");
    repo.path.join(".git/hooks/post-rewrite")
}

#[test]
fn a_line_a_rebase_moves_in_a_unit_taken_over_with_no_build_summary_waits_for_a_person() {
    let (repo, path) = opened_with_no_summary();
    let ws = repo.workspace("5");
    // The person's commit also adds a guard to `delete`.
    let guarded = USERS.replacen("  drop_all", "  require_admin\n  drop_all", 1);
    std::fs::write(ws.join("users.txt"), guarded).unwrap();
    let opened = person_commits(&repo);
    git(&ws, &["push", "-q", "origin", "ns/5"]);
    base_advanced(&repo, "other.txt", "other");
    rebases_amended(&repo, RELOCATE, "--no-edit");
    for _ in 0..2 {
        let events = out_of(run_with(&repo, &path, &["--merge"]).failure());
        let said = unreviewed(&events);
        assert_eq!(said.len(), 1, "{events:?}");
        let why = said[0]["why"].as_str().unwrap();
        for part in [
            format!("the commit ns took over from a person is {opened}: it holds another change"),
            format!("The branch is back at {opened}. Remove what changed the rebase"),
        ] {
            assert!(why.contains(&part), "{why}");
        }
        let unit = shown(&repo, &path);
        assert_eq!(
            unit["stopped"],
            json!({ "reason": "unreviewed", "state": "ship" })
        );
        assert_eq!(unit["unreviewed"]["why"], why);
        assert_eq!(commit_of(&repo, "ns/5"), opened);
        assert_eq!(git(&ws, &["status", "--porcelain"]), "");
        assert_eq!(pushed(&repo), opened);
    }
    assert!(merged(&repo).is_empty());
    std::fs::remove_file(repo.path.join(".git/hooks/post-rewrite")).unwrap();
    run_with(&repo, &path, &["--merge"]).success();
    assert_eq!(judged(&repo), (0, 0));
    assert_eq!(merged(&repo), [pushed(&repo)]);
}

/// A unit with a build summary that `ns` took over from a person, whose rebase then added a line no
/// one has seen, stuck in `verify` with `verdict`: its branch is rebased, and the change request is
/// still at the commit the person opened it with, which is returned with the `PATH` of fakes that pass.
fn taken_over_stuck_in_verify(verdict: &'static str) -> (Repo, String, String) {
    let unproven = Fakes {
        first_verdict: verdict,
        verdict,
        ..Fakes::passing()
    };
    let (repo, path) = mergeable(&unproven);
    run_with(&repo, &path, &["--merge"]).failure();
    git(&repo.path, &["push", "-q", "origin", "ns/5"]);
    let opened = pushed(&repo);
    forge_mark(&repo, "opened", "");
    // The change request is at what the origin has, which is not the workspace's branch.
    let head = format!(
        "git -C '{}' rev-parse refs/heads/ns/5 > '{}/pr-head'",
        origin(&repo).display(),
        bin(&repo).display()
    );
    script(&bin(&repo), "on-pr-list", &head);
    base_advanced(&repo, "other.txt", "other");
    let hook = rebases_add_unseen(&repo);
    let events = out_of(run_with(&repo, &path, &["--merge"]).failure());
    std::fs::remove_file(hook).unwrap();
    assert_eq!(events[0]["took_over"], 9, "{events:?}");
    assert_eq!(unreviewed(&events).len(), 1, "{events:?}");
    let last = run_log(&repo).last().unwrap().clone();
    assert_eq!(
        (&last["from"], &last["to"]),
        (&json!("verify"), &json!("stuck"))
    );
    assert_ne!(commit_of(&repo, "ns/5"), opened);
    assert_eq!(pushed(&repo), opened);
    let path = tools(&repo, &Fakes::passing());
    (repo, path, opened)
}

#[test]
fn a_unit_taken_over_and_stuck_in_verify_after_a_rebase_resumes_and_is_judged_before_it_ships() {
    for (verdict, resumes_in) in [(FAIL, "build"), (INCONCLUSIVE, "verify")] {
        let (repo, path, opened) = taken_over_stuck_in_verify(verdict);
        let (verified, reviewed) = judged(&repo);
        assert_eq!(reviewed, 0);
        let events = out_of(run_with(&repo, &path, &["--merge"]).success());
        assert!(
            events.iter().all(|e| e.get("took_over").is_none()),
            "{events:?}"
        );
        let first = events.iter().find(|e| e.get("state").is_some()).unwrap();
        assert_eq!(first["state"], resumes_in, "{events:?}");
        assert!(verify_prompts(&repo) > verified, "{verdict}");
        assert_eq!(review_prompts(&repo), 3, "{verdict}");
        assert!(review_prompt(&repo, 1).contains("+unseen"));
        let head = pushed(&repo);
        assert_ne!(head, opened);
        assert_eq!(merged(&repo), std::slice::from_ref(&head));
        let files = git(&repo.path, &["ls-tree", "--name-only", &head]);
        assert!(files.contains("unseen.txt"), "{files}");
    }
}

#[test]
fn a_persons_commit_on_a_unit_taken_over_and_stuck_in_verify_is_kept_and_not_shipped_unjudged() {
    let (repo, path, opened) = taken_over_stuck_in_verify(INCONCLUSIVE);
    let mine = person_commits(&repo);
    // `verify` refuses a branch the build did not leave, for this unit as for any other.
    run_with(&repo, &path, &["--merge"]).failure();
    assert_eq!(commit_of(&repo, "ns/5"), mine);
    assert_eq!(pushed(&repo), opened);
    // A build leaves one commit.
    let squash = "git reset -q --soft HEAD~1 && \
                  git -c user.name=t -c user.email=t@t commit -q --amend --no-edit";
    script(&bin(&repo), "on-rebuild", squash);
    let decided = ["--merge", "--decide", "build", "--note", "keep my commit"];
    run_with(&repo, &path, &decided).success();
    assert_eq!(review_prompts(&repo), 3);
    assert!(review_prompt(&repo, 1).contains("+a person's edit"));
    let head = pushed(&repo);
    assert_eq!(merged(&repo), std::slice::from_ref(&head));
    let files = git(&repo.path, &["ls-tree", "--name-only", &head]);
    assert!(files.contains("person.txt"), "{files}");
}

#[test]
fn a_unit_taken_over_and_stuck_in_verify_is_not_resumed_over_what_a_person_pushed_since() {
    let (repo, path, opened) = taken_over_stuck_in_verify(FAIL);
    let ours = commit_of(&repo, "ns/5");
    // As from another clone, so that this one has not seen it.
    let author = ["-c", "user.name=t", "-c", "user.email=t@t"];
    let tree = format!("{opened}^{{tree}}");
    let commit = ["commit-tree", &tree, "-p", &opened, "-m", "fix: pushed"];
    let theirs = git(&origin(&repo), &[&author[..], &commit[..]].concat());
    let theirs = theirs.trim();
    git(&origin(&repo), &["update-ref", "refs/heads/ns/5", theirs]);
    let before = run_log(&repo).len();
    let ran = run_with(&repo, &path, &["--merge"]).failure();
    let said = String::from_utf8_lossy(&ran.get_output().stderr).to_string();
    assert!(
        said.contains("not the head of the change request"),
        "{said}"
    );
    assert_eq!(run_log(&repo).len(), before);
    assert_eq!(commit_of(&repo, "ns/5"), ours);
    assert_eq!(pushed(&repo), theirs);
    assert!(merged(&repo).is_empty());
}

/// The reason a unit taken over with no build summary is stuck for, after a rebase that a hook
/// changed.
fn stuck_after_rebase(repo: &Repo, path: &str) -> String {
    let edit = "git -c user.name=t -c user.email=t@t commit -q --amend -m unseen; exit";
    rebases_amended(repo, edit, "");
    let events = out_of(run_with(repo, path, &["--merge"]).failure());
    let said = unreviewed(&events);
    assert_eq!(said.len(), 1, "{events:?}");
    assert!(merged(repo).is_empty());
    said[0]["why"].as_str().unwrap().to_string()
}

#[test]
fn a_file_git_does_not_track_or_show_is_kept_when_a_rebase_is_undone() {
    for (ignored, shown) in [("*.local", "normal"), ("target", "no")] {
        let (repo, path) = opened_with_no_summary();
        let opened = commit_of(&repo, "ns/5");
        git(&repo.path, &["config", "status.showUntrackedFiles", shown]);
        let notes = repo.workspace("5").join("notes.local");
        std::fs::write(&notes, "a person's notes\n").unwrap();
        // The base branch may ignore the file, which the unit's commit does not.
        base_advanced(&repo, ".gitignore", ignored);
        let why = stuck_after_rebase(&repo, &path);
        let back = format!("The branch is back at {opened}.");
        assert!(why.contains(&back), "{why}");
        assert_eq!(commit_of(&repo, "ns/5"), opened);
        let kept = std::fs::read_to_string(&notes).unwrap();
        assert_eq!(kept, "a person's notes\n", "{ignored}");
    }
}

#[test]
fn a_rebase_is_not_undone_over_work_not_committed_or_a_commit_made_since() {
    let (repo, path) = opened_with_no_summary();
    let opened = commit_of(&repo, "ns/5");
    std::fs::write(repo.workspace("5").join("notes.txt"), "notes\n").unwrap();
    base_advanced(&repo, "other.txt", "other");
    let why = stuck_after_rebase(&repo, &path);
    let left = "ns did not undo the rebase: the workspace holds work that is not committed. Put \
                the branch back at";
    assert!(why.contains(&format!("{left} {opened}")), "{why}");
    assert!(repo.workspace("5").join("notes.txt").exists());

    let (repo, path) = opened_with_no_summary();
    let opened = commit_of(&repo, "ns/5");
    base_advanced(&repo, "other.txt", "other");
    // A person commits while `ns` compares the rebase.
    let commits = format!(
        "PATH=${{PATH#*:}}\ncase \" $* \" in *' merge-tree '*) (unset GIT_DIR; cd '{}' && \
         git -c user.name=t -c user.email=t@t commit -q --allow-empty -m mine);; esac\n\
         exec git \"$@\"",
        repo.workspace("5").display()
    );
    script(&bin(&repo), "git", &commits);
    let why = stuck_after_rebase(&repo, &path);
    let mine = commit_of(&repo, "ns/5");
    let subject = git(&repo.path, &["log", "-1", "--format=%s", &mine]);
    assert_eq!(subject.trim(), "mine");
    let left = format!(
        "ns did not undo the rebase: the branch has moved to {mine} since. Put the branch back at \
         {opened}"
    );
    assert!(why.contains(&left), "{why}");
}

#[test]
fn a_unit_taken_over_that_waits_for_a_merge_goes_back_to_ship_when_its_refresh_adds_to_it() {
    let (repo, path) = opened_with_no_summary();
    run_with(&repo, &path, &[]).success();
    let waiting = commit_of(&repo, "ns/5");
    base_advanced(&repo, "other.txt", "other");
    let hook = rebases_add_unseen(&repo);
    let events = out_of(run_with(&repo, &path, &[]).success());
    let last = events.last().unwrap();
    assert_eq!(
        (&last["to"], &last["reason"]),
        (&json!("ship"), &json!("unreviewed"))
    );
    assert_eq!(pushed(&repo), waiting);
    std::fs::remove_file(hook).unwrap();
    run_with(&repo, &path, &["--merge"]).success();
    assert_eq!(judged(&repo), (0, 0));
    assert_eq!(merged(&repo), [pushed(&repo)]);
}

#[test]
fn a_person_who_edits_a_unit_stuck_in_ship_and_resumes_it_has_the_edit_judged_and_shipped() {
    let cancelled = Fakes {
        ci: Ci::Cancelled,
        ..Fakes::passing()
    };
    let (repo, path) = mergeable(&cancelled);
    run_with(&repo, &path, &["--merge", "--max-attempts", "1"]).failure();
    assert_eq!(run_log(&repo).last().unwrap()["to"], "stuck");
    let edited = person_commits(&repo);
    // The checks pass from now on.
    tools(&repo, &Fakes::passing());
    let events = out_of(run_with(&repo, &path, &["--merge", "--max-attempts", "1"]).success());
    assert_eq!(unreviewed(&events)[0]["unreviewed"], edited);
    assert!(review_prompt(&repo, 4).contains("+a person's edit"));
    assert_eq!(merged(&repo), [edited]);
}

#[test]
fn a_unit_with_a_persons_commit_ships_however_often_the_base_moves_after_its_review() {
    let cancelled = Fakes {
        ci: Ci::Cancelled,
        ..Fakes::passing()
    };
    let (repo, path) = mergeable(&cancelled);
    let once = ["--merge", "--max-attempts", "1"];
    run_with(&repo, &path, &once).failure();
    person_commits(&repo);
    tools(&repo, &Fakes::passing());
    // Another change merges during the verification, and two more while `ship` waits.
    let during = base_advance_script(&repo, "during.txt", "during $$");
    script(&bin(&repo), "on-verify", &during);
    base_moves_on_checks(&repo, 2);
    let events = out_of(run_with(&repo, &path, &once).success());
    // Only the person's own commit was new.
    assert_eq!(unreviewed(&events).len(), 1, "{events:?}");
    assert_eq!(judged(&repo), (2, 6));
    let head = pushed(&repo);
    assert_eq!(merged(&repo), std::slice::from_ref(&head));
    let files = git(&repo.path, &["ls-tree", "--name-only", &head]);
    for file in ["person.txt", "during.txt", "moved.txt"] {
        assert!(files.contains(file), "{files}");
    }
}

#[test]
fn a_line_a_rebase_moves_in_a_unit_of_two_commits_is_judged_before_it_ships() {
    let guard = r"sed -i 's/^  drop_all$/  require_admin\n&/' users.txt";
    let (repo, path) = edited_to_ship(["users.txt", USERS], guard);
    person_commits(&repo);
    gates_to(&repo, &path, "ship");
    rebases_amended(&repo, RELOCATE, "--no-edit");
    let another = "it holds another change than a rebase of";
    rebase_judged(&repo, &path, OTHER, another);
}

#[test]
fn a_commit_a_rebase_drops_is_said_by_the_number_of_commits() {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "ship");
    person_commits(&repo);
    gates_to(&repo, &path, "ship");
    let because = "the number of its commits is 1, and that of";
    // The base branch gets the person's change too.
    rebase_judged(&repo, &path, ["person.txt", "a person's edit"], because);
}

/// Has the base branch undo what it said when a unit in `ship` started from it, and the next rebase
/// put that back as if the unit held it, after `hide`, which is given the commit in `$x` whose
/// parents are to be hidden, so that the unit seems to start before the base branch said it.
fn undone_put_back(hide: &str) {
    let repo = Repo::new();
    main_published(&repo);
    codeowners_set(&repo, SOURCE_FREE);
    let mut said = Vec::new();
    for state in ["on", "off"] {
        std::fs::write(repo.path.join("guard.txt"), format!("{state}\n")).unwrap();
        git(&repo.path, &["add", "guard.txt"]);
        let message = format!("feat: guard {state}");
        git(&repo.path, &["commit", "-q", "-m", &message]);
        said.push(commit_of(&repo, "main"));
    }
    main_published(&repo);
    let path = tools(&repo, &Fakes::passing());
    gates_to(&repo, &path, "ship");
    let hidden = base_advanced_for_ship(&repo, "hidden.txt", "hidden");
    let other = repo.path.parent().unwrap().join("other");
    let as_t = ["-c", "user.name=t", "-c", "user.email=t@t"];
    let by_t = |args: &[&str]| git(&other, &[&as_t[..], args].concat());
    by_t(&["switch", "-q", "-c", "side", &said[0]]);
    by_t(&["commit", "-q", "--allow-empty", "-m", "feat: side"]);
    by_t(&["switch", "-q", "main"]);
    by_t(&["merge", "-q", "--no-ff", "--no-edit", "side"]);
    by_t(&["revert", "--no-edit", &said[1]]);
    by_t(&["push", "-q", "origin", "main"]);

    let hooks = repo.path.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let hook = format!(
        r#"[ "$1" = rebase ] || exit 0
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
message() {{ git cat-file commit "$1" | sed '1,/^$/d'; }}
first=$(message {off} | git commit-tree "HEAD~1^{{tree}}" -p HEAD~1)
echo off > guard.txt && git add guard.txt
git reset -q --hard "$(message HEAD | git commit-tree "$(git write-tree)" -p "$first")"
x={hidden}
cd "{git}" && {hide}"#,
        off = said[1],
        git = repo.path.join(".git").display(),
    );
    script(&hooks, "post-rewrite", &hook);
    let another = "it holds another change than a rebase of";
    rebase_judged(&repo, &path, OTHER, another);
    let shown = review_prompt(&repo, 4);
    assert!(shown.contains("-on") && shown.contains("+off"), "{shown}");
}

#[test]
fn what_the_base_undid_is_judged_when_the_shallow_file_hides_that_the_unit_started_after_it() {
    undone_put_back("echo $x > shallow");
}

#[test]
fn what_the_base_undid_is_judged_when_a_forged_commit_hides_that_the_unit_started_after_it() {
    undone_put_back(
        r#"file() { echo "objects/$(echo "$1" | cut -c1-2)/$(echo "$1" | cut -c3-)"; }
forged=$(git cat-file commit $x | grep -v '^parent ' | git hash-object -t commit -w --stdin)
cp -f "$(file "$forged")" "$(file $x)""#,
    );
}

#[test]
fn work_a_person_has_not_committed_is_not_lost_when_the_branch_has_moved() {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "ship");
    let file = repo.workspace("5").join("mine.txt");
    std::fs::write(&file, "not committed\n").unwrap();
    branch_moved(&repo);
    let out = run_with(&repo, &path, &["--merge"]).failure();
    let said = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(said.contains("commit them or remove them"), "{said}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "not committed\n");
    assert_eq!(pushed(&repo), "");
}

#[test]
fn a_unit_stopped_in_ship_after_a_rebase_ships_that_commit_when_resumed() {
    let pending = Fakes {
        ci: Ci::NeverFinishes,
        ..Fakes::passing()
    };
    let (repo, path) = mergeable(&pending);
    gates_to(&repo, &path, "ship");
    base_advanced_for_ship(&repo, "other.txt", "other");
    // Stopped while it waits for the checks of the rebased commit.
    script(
        &bin(&repo),
        "on-pr-checks",
        &format!(
            "cd '{}' && '{}' unit stop 5 >/dev/null",
            repo.path.display(),
            assert_cmd::cargo::cargo_bin("ns").display()
        ),
    );
    let events = out_of(run_with(&repo, &path, &["--merge"]).failure());
    assert_eq!(events.last().unwrap()["stopped"], "by_request");
    let rebased = pushed(&repo);
    std::fs::remove_file(bin(&repo).join("on-pr-checks")).unwrap();
    tools(&repo, &Fakes::passing());
    let events = out_of(run_with(&repo, &path, &["--merge"]).success());
    assert!(unreviewed(&events).is_empty());
    assert_eq!(judged(&repo), (1, 3));
    assert_eq!(merged(&repo), [rebased]);
}

#[test]
fn accepting_the_findings_ships_what_the_last_review_judged_and_nothing_put_there_since() {
    let repo = Repo::new();
    main_published(&repo);
    let path = out_of_rounds(&repo);
    let accepted = commit_of(&repo, "ns/5");
    let before = judged(&repo);
    run_with(&repo, &path, &["--decide", "accept"]).success();
    assert_eq!(pushed(&repo), accepted);
    assert_eq!(judged(&repo), before);

    let repo = Repo::new();
    main_published(&repo);
    let path = out_of_rounds(&repo);
    branch_moved(&repo);
    let before = judged(&repo);
    let events = out_of(run_with(&repo, &path, &["--decide", "accept"]).failure());
    assert_eq!(unreviewed(&events).len(), 1, "{events:?}");
    assert_ne!(judged(&repo), before);
    assert_eq!(pushed(&repo), "");
}

#[test]
fn a_branch_that_keeps_moving_leaves_the_unit_stuck_and_its_commit_and_why_are_shown() {
    let (repo, path) = mergeable(&Fakes::passing());
    // Every review session is followed by a commit it did not see.
    script(&bin(&repo), "move-now", &move_script(&repo));
    let moves = format!("rm -f '{0}/unseen'; '{0}/move-now';", bin(&repo).display());
    claude_hooked(&repo, "echo reviewed the diff;", &moves);
    let args = ["--merge", "--max-attempts", "1"];
    let events = out_of(run_with(&repo, &path, &args).failure());
    let last = unreviewed(&events).pop().unwrap();
    assert_eq!(unreviewed(&events).len(), 2);
    let stuck = events.iter().rfind(|e| e.get("to").is_some()).unwrap();
    assert_eq!(
        (&stuck["to"], &stuck["reason"]),
        (&json!("stuck"), &json!("unreviewed"))
    );
    assert_eq!(pushed(&repo), "");
    let unit = shown(&repo, &path);
    let listed = run_args(&repo, &path, &["unit", "list", "--attention"]).success();
    let attention = String::from_utf8_lossy(&listed.get_output().stdout).into_owned();
    assert_eq!(
        unit["unreviewed"],
        json!({ "commit": last["unreviewed"], "why": last["why"] })
    );
    assert_eq!(unit["stopped"]["reason"], "unreviewed");
    let why = last["why"].as_str().unwrap();
    assert!(attention.contains(why), "{attention}");
}

#[test]
fn a_branch_moved_before_verify_or_review_is_not_judged_from_the_files_it_left() {
    for state in ["verify", "review"] {
        let (repo, path) = mergeable(&Fakes::passing());
        gates_to(&repo, &path, state);
        branch_moved(&repo);
        let before = judged(&repo);
        let args = ["--merge", "--max-attempts", "1"];
        let events = out_of(run_with(&repo, &path, &args).failure());
        let stuck = events.iter().find(|e| e["to"] == "stuck").unwrap();
        assert_eq!(
            (&stuck["from"], &stuck["reason"]),
            (&json!(state), &json!("went_wrong"))
        );
        assert!(read(&repo, "evidence.md").contains("not as the build left it"));
        assert_eq!(judged(&repo), before, "{state}");
        assert_eq!(pushed(&repo), "");
    }
}

#[test]
fn a_branch_moved_while_the_unit_waits_for_a_merge_is_not_pushed_with_the_next_refresh() {
    let repo = Repo::new();
    main_published(&repo);
    let path = tools(&repo, &Fakes::passing());
    run_with(&repo, &path, &[]).success();
    let passed = pushed(&repo);
    let moved = branch_moved(&repo);
    base_advanced(&repo, "other.txt", "other");
    let events = out_of(run_with(&repo, &path, &[]).success());
    assert_eq!(unreviewed(&events)[0]["unreviewed"], moved);
    let last = events.last().unwrap();
    assert_eq!(
        (&last["from"], &last["to"], &last["reason"]),
        (&json!("clean_up"), &json!("verify"), &json!("unreviewed"))
    );
    assert_eq!(pushed(&repo), passed);
    run_with(&repo, &path, &[]).success();
    assert_ne!(pushed(&repo), passed);
    assert!(review_prompt(&repo, 4).contains("+unseen"));
}

/// What the risk classifier was shown the `n`th time it was asked.
fn risk_prompt(repo: &Repo, n: usize) -> String {
    std::fs::read_to_string(bin(repo).join(format!("risk.prompt.{n}"))).unwrap()
}

#[test]
fn the_risk_classifier_is_asked_only_about_a_commit_the_review_passed() {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "ship");
    let moved = branch_moved(&repo);
    run_with(&repo, &path, &["--merge"]).success();
    assert_eq!(merged(&repo), [moved]);
    assert!(risk_prompt(&repo, 1).contains("+unseen"));
    assert!(!bin(&repo).join("risk.prompt.2").exists());
}

#[test]
fn a_branch_moved_while_the_risk_classifier_runs_changes_neither_what_merges_nor_what_is_held() {
    let hooked = |risk: &'static str| {
        let fakes = Fakes {
            risk,
            ..Fakes::passing()
        };
        let repo = Repo::new();
        main_published(&repo);
        codeowners_set(&repo, SOURCE_FREE);
        let path = tools_kept(&repo, &fakes);
        manifest_set(&repo, "[merge]\nrisk = \"hold\"\n");
        script(&bin(&repo), "move-now", &move_script(&repo));
        let moves = format!("'{}/move-now';", bin(&repo).display());
        claude_hooked(&repo, &format!("printf '%b\\n' '{risk}'"), &moves);
        gates_to(&repo, &path, "ship");
        let passed = commit_of(&repo, "ns/5");
        (repo, path, passed)
    };
    let (repo, path, passed) = hooked("RISK: PASS a text file");
    run_with(&repo, &path, &["--merge"]).failure();
    assert_ne!(unseen(&repo), passed);
    assert_eq!(merged(&repo), [passed]);

    let (repo, path, passed) = hooked("RISK: HOLD it changes a login");
    run_with(&repo, &path, &["--merge"]).success();
    assert_ne!(unseen(&repo), passed);
    assert_eq!(pushed(&repo), passed);
    assert!(merged(&repo).is_empty());
    let holds = run_log(&repo)
        .into_iter()
        .rfind(|e| e.get("holds").is_some())
        .unwrap();
    assert_eq!(holds["holds"].as_array().unwrap().len(), 1, "{holds}");
    let why = shown(&repo, &path)["needs"]["review"].to_string();
    assert!(why.contains("it changes a login"), "{why}");
}

#[test]
fn a_unit_stopped_in_ship_by_an_unfit_harness_still_ships_only_the_commit_that_passed() {
    for moves in [false, true] {
        let unfit = Fakes {
            risk: BARE,
            ..Fakes::passing()
        };
        let (repo, path) = mergeable(&unfit);
        gates_to(&repo, &path, "ship");
        let passed = commit_of(&repo, "ns/5");
        let stopped = out_of(run_with(&repo, &path, &["--merge"]).failure());
        assert_eq!(stopped.last().unwrap()["stopped"], "harness_unfit");
        assert!(merged(&repo).is_empty());

        let ships = if moves { branch_moved(&repo) } else { passed };
        let path = tools(&repo, &Fakes::passing());
        let events = out_of(run_with(&repo, &path, &["--merge"]).success());
        assert_eq!(merged(&repo), [ships]);
        assert_eq!(unreviewed(&events).len(), usize::from(moves));
        assert_eq!(judged(&repo).0, 1 + usize::from(moves));
    }
}
