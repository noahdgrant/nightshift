//! `ship` pushes and merges only the commit the last review passed, whatever becomes of the unit's
//! branch, which any session in the repository can move.

use serde_json::{json, Value};

use crate::common::{git, script, Repo};
use crate::risk::{tools_kept, BARE};
use crate::run::{
    base_advance_script, base_advanced, base_advanced_for_ship, base_moves_on_checks,
    codeowners_set, conflict_resolved, forge_mark, gh_log, lines, main_published, manifest_set,
    moves, origin, out_of_rounds, proof_prompts, read, review_prompt, review_prompts, run_args,
    run_log, run_with, stuck_in, tools, Ci, Fakes, Summary, FAIL, INCONCLUSIVE, SOURCE_FREE,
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

/// How many sessions have proven the requirements, and how many have only read the change.
fn judged(repo: &Repo) -> (usize, usize) {
    (proof_prompts(repo), review_prompts(repo))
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
        "on-prove",
        &format!(
            "git ls-remote origin refs/heads/ns/5 > '{0}/pushed-at-proof'; cp '{0}/gh.log' '{0}/gh-at-proof'
ls > '{0}/files-at-proof'",
            bin(&repo).display()
        ),
    );
    let events = out_of(run_with(&repo, &path, &["--merge"]).success());
    let said = unreviewed(&events);
    assert_eq!(said.len(), 1, "{events:?}");
    assert_eq!(said[0]["unreviewed"], moved);
    assert_eq!(said[0]["reviewed"], passed);
    let at_proof = |file: &str| std::fs::read_to_string(bin(&repo).join(file)).unwrap();
    assert_eq!(at_proof("pushed-at-proof"), "");
    assert!(!at_proof("gh-at-proof").contains("pr create"));
    assert!(at_proof("files-at-proof").contains("unseen.txt"));
    assert!(review_prompt(&repo, 4).contains("+unseen"));
    let back = events.iter().find(|e| e["from"] == "ship").unwrap();
    assert_eq!(
        (&back["to"], &back["reason"]),
        (&json!("review"), &json!("unreviewed"))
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
        "on-prove",
        &format!(
            "git ls-remote origin refs/heads/ns/5 > '{}/pushed-at-proof'",
            bin(&repo).display()
        ),
    );
    let events = out_of(run_with(&repo, &path, &["--merge"]).success());
    assert_eq!(unreviewed(&events)[0]["unreviewed"], unseen(&repo));
    let at_proof = std::fs::read_to_string(bin(&repo).join("pushed-at-proof")).unwrap();
    assert!(at_proof.starts_with(&passed), "{at_proof}");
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
    let (proven, reviewed) = judged(repo);
    base_advanced_for_ship(repo, name, text);
    let events = out_of(run_with(repo, path, &["--merge"]).success());
    let said = unreviewed(&events);
    assert_eq!(said.len(), 1, "{events:?}");
    let why = said[0]["why"].as_str().unwrap();
    assert!(why.contains("after its rebase"), "{why}");
    assert!(why.contains(because), "{why}");
    assert!(proof_prompts(repo) > proven);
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
            if e["state"] == "review" {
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
    assert_eq!(proof_prompts(&repo), 2);
    assert_eq!(merged(&repo), [passed]);
}

#[test]
fn a_unit_whose_review_passed_with_no_proof_of_its_requirements_is_judged_again_before_it_ships() {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "ship");
    let passed = commit_of(&repo, "ns/5");
    let log = repo.path.join(".git/ns/runs.jsonl");
    let before = lines(&std::fs::read(&log).unwrap());
    let kept: Vec<_> = before
        .iter()
        .filter(|e| e.get("proved").is_none())
        .collect();
    assert_eq!(before.len() - kept.len(), 1);
    assert!(kept
        .iter()
        .any(|e| e["judged"] == passed.as_str() && e["verdict"] == "PASS"));
    let kept: String = kept.iter().map(|e| format!("{e}\n")).collect();
    std::fs::write(&log, kept).unwrap();
    let events = out_of(run_with(&repo, &path, &["--merge"]).success());
    let said = unreviewed(&events);
    assert_eq!(said.len(), 1, "{events:?}");
    assert_eq!(said[0]["reviewed"], passed.as_str());
    assert_eq!(proof_prompts(&repo), 2);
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
    assert_eq!(removed, 1);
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
/// one has seen, stuck in the review with `verdict`: its branch is rebased, and the change request is
/// still at the commit the person opened it with, which is returned with the `PATH` of fakes that pass.
fn taken_over_unproven(verdict: &'static str) -> (Repo, String, String) {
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
        (&json!("review"), &json!("stuck"))
    );
    assert_ne!(commit_of(&repo, "ns/5"), opened);
    assert_eq!(pushed(&repo), opened);
    let path = tools(&repo, &Fakes::passing());
    (repo, path, opened)
}

#[test]
fn a_unit_taken_over_and_unproven_after_a_rebase_resumes_and_is_judged_before_it_ships() {
    for (verdict, resumes_in) in [(FAIL, "build"), (INCONCLUSIVE, "review")] {
        let (repo, path, opened) = taken_over_unproven(verdict);
        let (proven, reviewed) = judged(&repo);
        let events = out_of(run_with(&repo, &path, &["--merge"]).success());
        assert!(
            events.iter().all(|e| e.get("took_over").is_none()),
            "{events:?}"
        );
        let first = events.iter().find(|e| e.get("state").is_some()).unwrap();
        assert_eq!(first["state"], resumes_in, "{events:?}");
        assert!(proof_prompts(&repo) > proven, "{verdict}");
        assert!(review_prompts(&repo) > reviewed, "{verdict}");
        assert!(review_prompt(&repo, reviewed + 1).contains("+unseen"));
        let head = pushed(&repo);
        assert_ne!(head, opened);
        assert_eq!(merged(&repo), std::slice::from_ref(&head));
        let files = git(&repo.path, &["ls-tree", "--name-only", &head]);
        assert!(files.contains("unseen.txt"), "{files}");
    }
}

#[test]
fn a_persons_commit_on_a_unit_taken_over_and_unproven_is_kept_and_not_shipped_unjudged() {
    let (repo, path, opened) = taken_over_unproven(INCONCLUSIVE);
    let (_, reviewed) = judged(&repo);
    let mine = person_commits(&repo);
    // The review refuses a branch the build did not leave, for this unit as for any other.
    run_with(&repo, &path, &["--merge"]).failure();
    assert_eq!(commit_of(&repo, "ns/5"), mine);
    assert_eq!(pushed(&repo), opened);
    // A build leaves one commit.
    let squash = "git reset -q --soft HEAD~1 && \
                  git -c user.name=t -c user.email=t@t commit -q --amend --no-edit";
    script(&bin(&repo), "on-rebuild", squash);
    let decided = ["--merge", "--decide", "build", "--note", "keep my commit"];
    run_with(&repo, &path, &decided).success();
    assert_eq!(review_prompts(&repo), reviewed + 3);
    assert!(review_prompt(&repo, reviewed + 1).contains("+a person's edit"));
    let head = pushed(&repo);
    assert_eq!(merged(&repo), std::slice::from_ref(&head));
    let files = git(&repo.path, &["ls-tree", "--name-only", &head]);
    assert!(files.contains("person.txt"), "{files}");
}

#[test]
fn a_unit_taken_over_and_unproven_is_not_resumed_over_what_a_person_pushed_since() {
    let (repo, path, opened) = taken_over_unproven(FAIL);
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
    for part in [
        "not the head of the change request",
        "Put both at the commit you want",
        "without `review`",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
    assert_eq!(run_log(&repo).len(), before);
    assert_eq!(commit_of(&repo, "ns/5"), ours);
    assert_eq!(pushed(&repo), theirs);
    assert!(merged(&repo).is_empty());
}

/// A shell script that adds a commit with `theirs.txt` to `ns/5` on the origin, as a person does from
/// another clone, and then has this clone fetch it, as `ns` does when another unit is cleaned up. The
/// branch starts at the unit's own, or at `main`, when it is not on the origin yet. It does so only the
/// first time it runs, and writes the commit's id to `bin/theirs`.
fn person_pushes_script(repo: &Repo) -> String {
    format!(
        r#"[ -e "{bin}/theirs" ] && exit 0
cd "{origin}" || exit 1
git rev-parse -q --verify refs/heads/ns/5 >/dev/null || git fetch -q "{repo}" refs/heads/ns/5:refs/heads/ns/5 2>/dev/null || git branch ns/5 main
export GIT_INDEX_FILE="{bin}/theirs-index" GIT_AUTHOR_NAME=p GIT_AUTHOR_EMAIL=p@p GIT_COMMITTER_NAME=p GIT_COMMITTER_EMAIL=p@p
git read-tree refs/heads/ns/5
blob=$(echo theirs | git hash-object -w --stdin)
git update-index --add --cacheinfo "100644,$blob,theirs.txt"
commit=$(git commit-tree "$(git write-tree)" -p refs/heads/ns/5 -m 'fix: by a person elsewhere')
git update-ref refs/heads/ns/5 "$commit"
echo "$commit" > "{bin}/theirs"
unset GIT_INDEX_FILE
cd "{repo}" && git fetch -q origin"#,
        bin = bin(repo).display(),
        origin = origin(repo).display(),
        repo = repo.path.display(),
    )
}

/// The commit [`person_pushes_script`] added.
fn theirs(repo: &Repo) -> String {
    let commit = std::fs::read_to_string(bin(repo).join("theirs")).unwrap();
    commit.trim().to_string()
}

/// Checks that `ran` stopped at the commit a person pushed, said so, and pushed and merged nothing.
fn refused_for_theirs(repo: &Repo, ran: assert_cmd::assert::Assert) {
    let ran = ran.failure();
    let said = String::from_utf8_lossy(&ran.get_output().stderr).to_string();
    let theirs = theirs(repo);
    for part in [
        format!("the branch ns/5 on the remote is at {theirs}, which ns has no record of pushing"),
        format!("\n- {theirs} by p: "),
        "Nothing was pushed or merged".to_string(),
    ] {
        assert!(said.contains(&part), "{part}: {said}");
    }
    assert_eq!(pushed(repo), theirs);
    assert!(merged(repo).is_empty());
}

/// Has a person push to `ns/5` now, from another clone.
fn person_pushes(repo: &Repo) -> String {
    script(&bin(repo), "person-pushes", &person_pushes_script(repo));
    let ran = std::process::Command::new(bin(repo).join("person-pushes")).status();
    assert!(ran.unwrap().success());
    theirs(repo)
}

fn said_by(ran: &assert_cmd::assert::Assert) -> String {
    String::from_utf8_lossy(&ran.get_output().stderr).to_string()
}

/// A unit stuck in `ship`, which pushed it, that goes through the review again for a commit made in its
/// workspace. While it does, a person pushes to its branch and this clone fetches.
fn pushed_to_during_review() -> (Repo, String) {
    let cancelled = Fakes {
        ci: Ci::Cancelled,
        ..Fakes::passing()
    };
    let (repo, path) = mergeable(&cancelled);
    run_with(&repo, &path, &["--merge"]).failure();
    person_commits(&repo);
    let path = tools(&repo, &Fakes::passing());
    script(&bin(&repo), "on-prove", &person_pushes_script(&repo));
    (repo, path)
}

/// A unit stuck in the review, on `verdict`, that never shipped, and the `PATH` of fakes that pass.
fn unproven(verdict: &'static str) -> (Repo, String) {
    let failing = Fakes {
        first_verdict: verdict,
        verdict,
        ..Fakes::passing()
    };
    let (repo, path) = mergeable(&failing);
    run_with(&repo, &path, &["--merge"]).failure();
    assert_eq!(run_log(&repo).last().unwrap()["from"], "review");
    let path = tools(&repo, &Fakes::passing());
    (repo, path)
}

#[test]
fn a_run_stops_before_any_session_or_rewrite_when_the_remote_holds_a_persons_commit() {
    for fresh in [false, true] {
        let (repo, path) = unproven(FAIL);
        git(&repo.workspace("5"), &["push", "-q", "origin", "ns/5"]);
        person_pushes(&repo);
        base_advanced(&repo, "other.txt", "other");
        let (before, sessions) = (commit_of(&repo, "ns/5"), judged(&repo));
        let options: &[&str] = if fresh { &["--fresh"] } else { &["--merge"] };
        refused_for_theirs(&repo, run_with(&repo, &path, options));
        assert_eq!(commit_of(&repo, "ns/5"), before);
        assert_eq!(judged(&repo), sessions);
        assert!(run_log(&repo).last().unwrap().get("put_back").is_some());
        assert!(repo.workspace("5").exists());
    }
}

/// Runs `command` with the shell as a person does, in a folder that is no repository. Git knows who they
/// are whatever the machine is set to, and opens no editor.
fn person_runs(repo: &Repo, path: &str, command: &str) -> std::process::Output {
    let dir = repo.path.parent().unwrap().join("person");
    std::fs::create_dir_all(&dir).unwrap();
    std::process::Command::new("sh")
        .args(["-c", command])
        .env("PATH", format!("{}:{path}", dir.display()))
        .env("GIT_AUTHOR_NAME", "p")
        .env("GIT_AUTHOR_EMAIL", "p@example.com")
        .env("GIT_COMMITTER_NAME", "p")
        .env("GIT_COMMITTER_EMAIL", "p@example.com")
        .env("GIT_EDITOR", "true")
        .current_dir(&dir)
        .output()
        .unwrap()
}

/// Runs what a message gives a person to run, each line as it is printed, with the shell in a folder
/// that is no repository. `ns` there is this one, told only how to get past gates and to merge.
fn followed(repo: &Repo, path: &str, steps: &[String]) {
    assert!(!steps.is_empty());
    let dir = repo.path.parent().unwrap().join("person");
    std::fs::create_dir_all(&dir).unwrap();
    let ns = assert_cmd::cargo::cargo_bin("ns");
    let options = "--merge --gates auto --ci-poll-seconds 0 --max-attempts 2";
    let run = format!(
        "cd '{}' && exec '{}' \"$@\" {options}",
        repo.path.display(),
        ns.display()
    );
    script(&dir, "ns", &run);
    for step in steps {
        let ran = person_runs(repo, path, step);
        let said = String::from_utf8_lossy(&ran.stderr);
        assert!(ran.status.success(), "{step}: {said}");
    }
}

/// The commands of a refusal: those that drop the commit on the remote, and those that keep it.
///
/// An attempt that goes wrong is made again, so the message may be there more than once: this is the last.
fn ways_out(said: &str) -> (Vec<String>, Vec<String>) {
    let last = said
        .rfind("the branch ns/5 on the remote is at ")
        .expect(said);
    let said = &said[last..];
    let (drop, keep) = said.split_once("\nTo keep ").expect(said);
    assert!(keep.contains("the remote no longer has "), "{said}");
    let commands = |text: &str| -> Vec<String> {
        let lines = text.lines().filter_map(|l| l.strip_prefix("  "));
        lines.map(String::from).collect()
    };
    assert!(drop.contains("\nTo drop "), "{said}");
    assert!(!said.contains("delete"), "{said}");
    (commands(drop), commands(keep))
}

/// Has a build leave one commit, whatever a person merged into the workspace, as its session is told to.
fn builds_squash(repo: &Repo) {
    let squash = "git reset -q --soft $(git merge-base HEAD origin/main) && \
                  git -c user.name=t -c user.email=t@t commit -q -m 'feat: both'";
    script(&bin(repo), "on-rebuild", squash);
    script(&bin(repo), "on-build", squash);
}

/// Has the forge say that the change request is at what the origin has, not at the workspace's branch.
fn forge_at_origin(repo: &Repo) {
    let head = format!(
        "now=$(git -C '{}' rev-parse -q --verify refs/heads/ns/5) && echo \"$now\" > '{}/pr-head'",
        origin(repo).display(),
        bin(repo).display()
    );
    script(&bin(repo), "on-pr-list", &head);
}

/// Checks that the unit merged the commit it pushed last, and whether that has the person's work.
fn merged_with(repo: &Repo, kept: bool) {
    let head = pushed(repo);
    assert_eq!(merged(repo), std::slice::from_ref(&head));
    let files = git(&repo.path, &["ls-tree", "--name-only", &head]);
    assert_eq!(files.contains("theirs.txt"), kept, "{files}");
    assert!(files.contains("thing.txt"), "{files}");
}

/// Approves the merge of unit 5, as a person does.
fn approved(repo: &Repo, path: &str) {
    run_args(repo, path, &["unit", "approve", "5"]).success();
}

/// Follows to the letter each way out of the refusal that a run of the unit `made` leaves ends on, to the
/// merge. `made` also gives the options of that run.
fn each_way_out(made: impl Fn() -> (Repo, String, &'static [&'static str])) {
    for keeps in [false, true] {
        let (repo, path, options) = made();
        let ran = run_with(&repo, &path, options);
        let said = said_by(&ran);
        refused_for_theirs(&repo, ran);
        // It says the same when nothing was done about it.
        let again = run_with(&repo, &path, options);
        assert_eq!(ways_out(&said_by(&again)), ways_out(&said));
        let (drop, keep) = ways_out(&said);
        assert!(keep
            .last()
            .unwrap()
            .starts_with("ns unit run 5 --decide build"));
        if keeps {
            builds_squash(&repo);
            followed(&repo, &path, &keep);
        } else {
            followed(&repo, &path, &drop);
            run_with(&repo, &path, options).success();
            if !options.contains(&"--merge") {
                // It waits for a person again, who merges it, and is then done.
                assert!(merged(&repo).is_empty());
                assert_ne!(pushed(&repo), theirs(&repo));
                approved(&repo, &path);
                run_with(&repo, &path, &["--merge"]).success();
            }
        }
        merged_with(&repo, keeps);
    }
}

#[test]
fn each_way_out_works_when_a_person_opened_the_change_request_during_the_first_review() {
    each_way_out(|| {
        let (repo, path) = mergeable(&Fakes::passing());
        forge_at_origin(&repo);
        let push = format!(
            "touch '{}/opened'\n{}",
            bin(&repo).display(),
            person_pushes_script(&repo)
        );
        script(&bin(&repo), "on-prove", &push);
        (repo, path, &["--merge"])
    });
}

#[test]
fn each_way_out_works_when_a_person_pushed_during_a_later_review() {
    each_way_out(|| {
        let (repo, path) = pushed_to_during_review();
        (repo, path, &["--merge"])
    });
}

#[test]
fn each_way_out_works_for_a_unit_taken_over_that_was_pushed_to_during_review() {
    each_way_out(|| {
        let (repo, path, _) = taken_over_unproven(INCONCLUSIVE);
        script(&bin(&repo), "on-prove", &person_pushes_script(&repo));
        (repo, path, &["--merge"])
    });
}

#[test]
fn each_way_out_works_for_a_unit_that_waits_for_a_merge() {
    each_way_out(|| {
        let (repo, path) = mergeable(&Fakes::passing());
        run_with(&repo, &path, &[]).success();
        base_advanced(&repo, "other.txt", "other");
        person_pushes(&repo);
        (repo, path, &[])
    });
}

#[test]
fn each_way_out_works_for_a_unit_with_no_build_summary() {
    each_way_out(|| {
        let (repo, path) = opened_with_no_summary();
        run_with(&repo, &path, &[]).success();
        base_advanced(&repo, "other.txt", "other");
        person_pushes(&repo);
        (repo, path, &[])
    });
}

#[test]
fn each_way_out_works_for_a_unit_unproven() {
    for verdict in [FAIL, INCONCLUSIVE] {
        for opened in [false, true] {
            each_way_out(|| {
                let (repo, path) = unproven(verdict);
                person_pushes(&repo);
                forge_at_origin(&repo);
                if opened {
                    // Seen by `ns` as its own, for a person's is a take-over, which says its own.
                    let url = "https://forge.example/9";
                    std::fs::write(repo.workspace("5").join(".ns/5/ship.md"), url).unwrap();
                    forge_mark(&repo, "opened", "");
                }
                (repo, path, &["--merge"])
            });
        }
    }
}

#[test]
fn each_way_out_works_for_a_unit_stuck_in_review() {
    each_way_out(|| {
        let repo = Repo::new();
        main_published(&repo);
        codeowners_set(&repo, SOURCE_FREE);
        let path = stuck_in(&repo, "review");
        person_pushes(&repo);
        (repo, path, &["--merge"])
    });
}

#[test]
fn each_way_out_works_for_a_unit_whose_review_ran_out_of_rounds() {
    let stuck = || {
        let repo = Repo::new();
        main_published(&repo);
        codeowners_set(&repo, SOURCE_FREE);
        out_of_rounds(&repo);
        person_pushes(&repo);
        let path = tools(&repo, &Fakes::passing());
        (repo, path)
    };
    each_way_out(|| {
        let (repo, path) = stuck();
        (
            repo,
            path,
            &["--merge", "--decide", "build", "--note", "fix it"],
        )
    });
    each_way_out(|| {
        let (repo, path) = stuck();
        let accepted = run_with(&repo, &path, &["--merge", "--decide", "accept"]);
        refused_for_theirs(&repo, accepted);
        (repo, path, &["--merge"])
    });
}

#[test]
fn each_way_out_works_for_a_unit_stuck_in_build() {
    each_way_out(|| {
        let never = Fakes {
            summary: Summary::Never,
            ..Fakes::passing()
        };
        let (repo, path) = mergeable(&never);
        run_with(&repo, &path, &["--merge"]).failure();
        assert_eq!(run_log(&repo).last().unwrap()["from"], "build");
        person_pushes(&repo);
        let path = tools(&repo, &Fakes::passing());
        (repo, path, &["--merge"])
    });
}

#[test]
fn each_way_out_works_for_a_unit_that_waits_at_a_gate() {
    for state in ["review", "ship"] {
        each_way_out(|| {
            let (repo, path) = mergeable(&Fakes::passing());
            gates_to(&repo, &path, state);
            person_pushes(&repo);
            (repo, path, &["--merge"])
        });
    }
}

#[test]
fn a_unit_whose_branch_the_forge_updated_from_the_base_ships_once_it_is_put_back() {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "ship");
    git(&repo.workspace("5"), &["push", "-q", "origin", "ns/5"]);
    base_advanced(&repo, "other.txt", "other");
    // What "Update branch" on the change request does.
    let other = repo.path.parent().unwrap().join("other");
    git(&other, &["fetch", "-q", "origin"]);
    git(&other, &["checkout", "-q", "ns/5"]);
    git(&other, &["merge", "-q", "--no-edit", "origin/main"]);
    git(&other, &["push", "-q", "origin", "ns/5"]);
    let updated = pushed(&repo);
    let said = said_by(&run_with(&repo, &path, &["--merge"]).failure());
    let listed = format!("\n- {updated} by t: Merge ");
    assert!(said.contains(&listed), "{said}");
    assert!(said.contains(UPDATED), "{said}");
    followed(&repo, &path, &ways_out(&said).0);
    run_with(&repo, &path, &["--merge"]).success();
    merged_with(&repo, false);
}

/// What a refusal adds to "To drop it" when only the base branch was merged there.
const UPDATED: &str = "as after \"Update branch\" on the change request";

/// The commit `name` is on the origin.
fn commit_at(repo: &Repo, name: &str) -> String {
    let id = git(&origin(repo), &["rev-parse", name]);
    id.trim().to_string()
}

#[test]
fn a_refusal_lists_every_commit_a_put_back_would_lose() {
    let merge = "git merge -q --no-commit --no-ff origin/main";
    let alice = "GIT_AUTHOR_NAME=Alice git commit -q -m 'Merge main'";
    let bob = "echo bob > bob.txt; git add -A; GIT_AUTHOR_NAME=Bob git commit -q -m 'fix: bob'";
    for (does, commits, hinted) in [
        (format!("{merge}; {alice}"), 1, true),
        (format!("{bob}; {merge}; {alice}"), 2, false),
        // Her merge changes something itself.
        (
            format!("{merge}; echo more > alice.txt; git add -A; {alice}"),
            1,
            false,
        ),
    ] {
        let (repo, path) = mergeable(&Fakes::passing());
        run_with(&repo, &path, &[]).success();
        base_advanced(&repo, "other.txt", "other");
        script(&bin(&repo), "pushes", &person_in_clone(&repo, &does));
        let ran = std::process::Command::new(bin(&repo).join("pushes")).status();
        assert!(ran.unwrap().success());
        let said = said_by(&run_with(&repo, &path, &[]).failure());
        let mut listed = format!("\n- {} by Alice: Merge main\n", theirs(&repo));
        if commits == 2 {
            let commit = commit_at(&repo, "ns/5^1");
            listed += &format!("- {commit} by Bob: fix: bob\n");
        }
        // Those, and neither what `ns` made nor what came with `main`.
        listed += if commits == 2 {
            "To drop them"
        } else {
            "To drop it"
        };
        assert!(said.contains(&listed), "{said}");
        assert_eq!(said.contains(UPDATED), hinted, "{said}");
    }
}

#[test]
fn a_refusal_before_there_is_a_workspace_never_has_the_main_checkouts_own_work_pushed() {
    let (repo, path) = mergeable(&Fakes::passing());
    person_pushes(&repo);
    let published = commit_at(&repo, "main");
    std::fs::write(repo.path.join("private.txt"), "private\n").unwrap();
    git(&repo.path, &["add", "-A"]);
    git(&repo.path, &["commit", "-q", "-m", "private"]);
    let ran = run_with(&repo, &path, &["--merge"]);
    let (drop, _) = ways_out(&said_by(&ran));
    refused_for_theirs(&repo, ran);
    followed(&repo, &path, &drop);
    assert_eq!(pushed(&repo), published);
}

#[test]
fn a_unit_left_done_with_its_change_request_open_is_kept_as_told() {
    let (repo, path) = mergeable(&Fakes::passing());
    run_with(&repo, &path, &[]).success();
    let file = repo.path.join(".git/ns/runs.jsonl");
    let log = std::fs::read_to_string(&file).unwrap();
    let done = r#"{"unit":"5","from":"clean_up","to":"done"}"#;
    std::fs::write(&file, format!("{log}{done}\n")).unwrap();
    base_advanced(&repo, "other.txt", "other");
    person_pushes(&repo);
    let ran = run_with(&repo, &path, &[]);
    let (_, keep) = ways_out(&said_by(&ran));
    refused_for_theirs(&repo, ran);
    builds_squash(&repo);
    followed(&repo, &path, &keep);
    merged_with(&repo, true);
}

/// Takes out of the run log what an older `ns` did not write.
fn log_of_an_older_ns(repo: &Repo) {
    let file = repo.path.join(".git/ns/runs.jsonl");
    let log = std::fs::read_to_string(&file).unwrap();
    let new = |l: &&str| {
        let entry: Value = serde_json::from_str(l).unwrap();
        ["pushing", "pushed"]
            .iter()
            .any(|key| entry.get(key).is_some())
    };
    let old: Vec<&str> = log.lines().filter(|l| !new(l)).collect();
    assert!(old.len() < log.lines().count());
    std::fs::write(&file, old.join("\n") + "\n").unwrap();
}

/// A unit that an older `ns` shipped, and whose build then reworked what it shipped, stuck in the review.
fn shipped_by_an_older_ns() -> (Repo, String) {
    let cancelled = Fakes {
        ci: Ci::Cancelled,
        ..Fakes::passing()
    };
    let (repo, path) = mergeable(&cancelled);
    run_with(&repo, &path, &["--merge"]).failure();
    forge_at_origin(&repo);
    let failing = Fakes {
        first_verdict: FAIL,
        verdict: FAIL,
        content: "another thing\n",
        ..Fakes::passing()
    };
    let _ = std::fs::remove_file(bin(&repo).join("verified"));
    let path = tools(&repo, &failing);
    let amend = "echo reworked > thing.txt; git add -A; \
                 git -c user.name=t -c user.email=t@t commit -q --amend --no-edit";
    script(&bin(&repo), "on-build", amend);
    script(&bin(&repo), "on-rebuild", amend);
    let decided = [
        "--merge",
        "--decide",
        "build",
        "--note",
        "do it another way",
    ];
    run_with(&repo, &path, &decided).failure();
    assert_eq!(run_log(&repo).last().unwrap()["from"], "review");
    log_of_an_older_ns(&repo);
    let path = tools(&repo, &Fakes::passing());
    (repo, path)
}

#[test]
fn a_unit_an_older_ns_shipped_and_a_build_reworked_ships_once_the_remote_is_put_back() {
    let (repo, path) = shipped_by_an_older_ns();
    let old = pushed(&repo);
    let said = said_by(&run_with(&repo, &path, &["--merge"]).failure());
    assert!(said.contains(&format!("\n- {old} by t: ")), "{said}");
    followed(&repo, &path, &ways_out(&said).0);
    run_with(&repo, &path, &["--merge"]).success();
    merged_with(&repo, false);
}

#[test]
fn a_unit_with_no_workspace_ships_after_either_way_out() {
    for fresh in [false, true] {
        for opened in [false, true] {
            for keeps in [false, true] {
                let (repo, path) = if fresh {
                    unproven(FAIL)
                } else {
                    mergeable(&Fakes::passing())
                };
                let theirs = person_pushes(&repo);
                forge_at_origin(&repo);
                if opened {
                    forge_mark(&repo, "opened", "");
                }
                let options: &[&str] = if fresh {
                    &["--merge", "--fresh"]
                } else {
                    &["--merge"]
                };
                let ran = run_with(&repo, &path, options);
                let said = said_by(&ran);
                refused_for_theirs(&repo, ran);
                let (drop, keep) = ways_out(&said);
                if keeps {
                    followed(&repo, &path, &keep);
                }
                followed(&repo, &path, &drop);
                run_with(&repo, &path, options).success();
                merged_with(&repo, false);
                let aside = format!("refs/heads/ns-5-kept-{}", &theirs[..12]);
                let kept = git(&repo.path, &["ls-remote", "origin", &aside]);
                assert_eq!(kept.starts_with(&theirs), keeps, "{kept}");
            }
        }
    }
}

#[test]
fn a_commit_made_on_one_ns_does_not_know_is_kept_by_hand_with_the_diff() {
    let (repo, path) = shipped_by_an_older_ns();
    let theirs = person_pushes(&repo);
    let said = said_by(&run_with(&repo, &path, &["--merge"]).failure());
    assert!(
        said.contains("ns cannot tell which commit of its own they were made on"),
        "{said}"
    );
    let (_, keep) = ways_out(&said);
    let shown = person_runs(&repo, &path, &keep[0]);
    let shown = String::from_utf8(shown.stdout).unwrap();
    // What it adds, and what the build made anew since.
    assert!(
        shown.contains("+theirs") && shown.contains("-reworked"),
        "{shown}"
    );
    git(
        &repo.workspace("5"),
        &["checkout", "-q", &theirs, "--", "theirs.txt"],
    );
    git(&repo.workspace("5"), &["commit", "-q", "-m", "fix: theirs"]);
    builds_squash(&repo);
    followed(&repo, &path, &keep);
    merged_with(&repo, true);
}

#[test]
fn a_kept_commit_that_conflicts_with_a_later_build_ships_as_the_person_resolved_it() {
    let (repo, path) = mergeable(&Fakes::passing());
    run_with(&repo, &path, &[]).success();
    let amends = |text: &str| {
        format!(
            "echo {text} > thing.txt; git add -A; \
             git -c user.name=t -c user.email=t@t commit -q --amend --no-edit"
        )
    };
    for name in ["on-build", "on-rebuild"] {
        script(&bin(&repo), name, &amends("reworked"));
    }
    let fakes = Fakes {
        content: "reworked\n",
        ..Fakes::passing()
    };
    let path = tools(&repo, &fakes);
    let does = "echo mine > thing.txt; git commit -q -a -m mine";
    script(&bin(&repo), "on-prove", &person_in_clone(&repo, does));
    let decided = ["--merge", "--decide", "build", "--note", "rework it"];
    let ran = run_with(&repo, &path, &decided);
    let (_, keep) = ways_out(&said_by(&ran));
    refused_for_theirs(&repo, ran);
    // The command as printed stops at the conflict, which the person resolves.
    assert!(!person_runs(&repo, &path, &keep[0]).status.success());
    let ws = repo.workspace("5");
    std::fs::write(ws.join("thing.txt"), "both\n").unwrap();
    git(&ws, &["add", "thing.txt"]);
    git(
        &ws,
        &["-c", "core.editor=true", "cherry-pick", "--continue"],
    );
    let shown = missing(&repo, &path, &keep);
    assert!(
        shown.contains("-both") && shown.contains("+mine"),
        "{shown}"
    );
    builds_squash(&repo);
    // The build of these fakes writes the file anew, which would undo what the person made of it.
    let kept = Fakes {
        content: "both\n",
        ..Fakes::passing()
    };
    let path = tools(&repo, &kept);
    followed(&repo, &path, &keep[1..]);
    let head = pushed(&repo);
    assert_eq!(merged(&repo), std::slice::from_ref(&head));
    assert_eq!(
        git(&repo.path, &["show", &format!("{head}:thing.txt")]),
        "both\n"
    );
}

#[test]
fn a_commit_a_person_was_told_to_put_the_branch_back_at_is_not_taken_over_unjudged() {
    let (repo, path) = unproven(INCONCLUSIVE);
    person_pushes(&repo);
    forge_at_origin(&repo);
    let said = said_by(&run_with(&repo, &path, &["--merge"]).failure());
    followed(&repo, &path, &ways_out(&said).0);
    // Opened by a person, at the commit the review could not prove.
    forge_mark(&repo, "opened", "");
    let (proven, reviewed) = judged(&repo);
    let ran = run_with(&repo, &path, &["--merge"]).success();
    let said = said_by(&ran);
    assert!(
        said.contains("https://forge.example/9 is not taken over"),
        "{said}"
    );
    let events = out_of(ran);
    assert!(
        events.iter().all(|e| e.get("took_over").is_none()),
        "{events:?}"
    );
    assert!(proof_prompts(&repo) > proven && review_prompts(&repo) > reviewed);
    merged_with(&repo, false);
}

/// As [`person_pushes_script`], with a commit that removes `file` from the unit's change and adds nothing.
fn person_removes_script(repo: &Repo, file: &str) -> String {
    let pushes = person_pushes_script(repo);
    let add = r#"git update-index --add --cacheinfo "100644,$blob,theirs.txt""#;
    assert!(pushes.contains(add));
    // The mode that says a file goes, for a repository with no files checked out.
    let gone = format!("printf '0 %040d\\t{file}\\n' 0 | git update-index --index-info");
    pushes.replace(add, &gone)
}

/// Checks that what the person pushed removes `file` and does nothing else.
fn is_removal(repo: &Repo, file: &str) {
    let shown = ["show", "--format=", "--name-status", &theirs(repo)];
    assert_eq!(git(&repo.path, &shown).trim(), format!("D\t{file}"));
}

/// Has a person push the removal of `file` now, from another clone.
fn person_removes(repo: &Repo, file: &str) {
    script(
        &bin(repo),
        "person-removes",
        &person_removes_script(repo, file),
    );
    let ran = std::process::Command::new(bin(repo).join("person-removes")).status();
    assert!(ran.unwrap().success());
    is_removal(repo, file);
}

/// Has the builds of the unit add `extra.txt` too.
fn builds_extra(repo: &Repo) {
    script(&bin(repo), "on-build", "echo extra > extra.txt");
}

fn files_of(repo: &Repo, commit: &str) -> String {
    git(&repo.path, &["ls-tree", "--name-only", commit])
}

/// A build that amends the unit's commit with one more file.
const AMENDS: &str = "echo more > more.txt; git add -A; \
                      git -c user.name=t -c user.email=t@t commit -q --amend --no-edit";

#[test]
fn a_removal_pushed_while_a_rebased_unit_is_reviewed_is_not_overwritten() {
    let cancelled = Fakes {
        ci: Ci::Cancelled,
        ..Fakes::passing()
    };
    let (repo, path) = mergeable(&cancelled);
    builds_extra(&repo);
    run_with(&repo, &path, &["--merge"]).failure();
    assert!(files_of(&repo, &pushed(&repo)).contains("extra.txt"));
    base_advanced(&repo, "other.txt", "other");
    person_commits(&repo);
    let path = tools(&repo, &Fakes::passing());
    let removes = person_removes_script(&repo, "extra.txt");
    script(&bin(&repo), "on-prove", &removes);
    refused_for_theirs(&repo, run_with(&repo, &path, &["--merge"]));
    is_removal(&repo, "extra.txt");
}

#[test]
fn a_removal_pushed_while_a_reworked_unit_is_reviewed_is_not_overwritten() {
    let (repo, path) = mergeable(&Fakes::passing());
    builds_extra(&repo);
    run_with(&repo, &path, &[]).success();
    for name in ["on-build", "on-rebuild"] {
        script(&bin(&repo), name, AMENDS);
    }
    let removes = person_removes_script(&repo, "extra.txt");
    script(&bin(&repo), "on-prove", &removes);
    let decided = ["--merge", "--decide", "build", "--note", "add more"];
    refused_for_theirs(&repo, run_with(&repo, &path, &decided));
    is_removal(&repo, "extra.txt");
}

#[test]
fn a_removal_pushed_to_a_unit_an_older_ns_shipped_is_not_overwritten() {
    let (repo, path) = shipped_by_an_older_ns();
    person_removes(&repo, "thing.txt");
    let before = judged(&repo);
    refused_for_theirs(&repo, run_with(&repo, &path, &["--merge"]));
    assert_eq!(judged(&repo), before);
}

#[test]
fn a_removal_of_all_a_unit_adds_stops_a_fresh_run_before_its_workspace_is_deleted() {
    let (repo, path) = unproven(FAIL);
    person_removes(&repo, "thing.txt");
    let (before, calls) = (commit_of(&repo, "ns/5"), read_calls(&repo));
    let ran = run_with(&repo, &path, &["--merge", "--fresh"]);
    refused_for_theirs(&repo, ran);
    assert_eq!(commit_of(&repo, "ns/5"), before);
    assert_eq!(
        git(&repo.workspace("5"), &["rev-parse", "HEAD"]).trim(),
        before
    );
    assert_eq!(read_calls(&repo), calls);
}

/// The sessions of the harness so far.
fn read_calls(repo: &Repo) -> String {
    std::fs::read_to_string(bin(repo).join("claude.calls")).unwrap()
}

/// The output of the one command of `keep` that shows what the workspace lacks of the person's commit.
fn missing(repo: &Repo, path: &str, keep: &[String]) -> String {
    let ran = person_runs(repo, path, &keep[1]);
    assert!(ran.status.success(), "{}", keep[1]);
    String::from_utf8(ran.stdout).unwrap()
}

/// A shell script that has a person run `does` in a clone of the origin with `ns/5` checked out, and push what they made.
fn person_in_clone(repo: &Repo, does: &str) -> String {
    format!(
        r#"[ -e "{bin}/theirs" ] && exit 0
set -e
export GIT_AUTHOR_NAME=p GIT_AUTHOR_EMAIL=p@p GIT_COMMITTER_NAME=p GIT_COMMITTER_EMAIL=p@p
git clone -q "{origin}" "{bin}/clone" && cd "{bin}/clone" && git checkout -q ns/5
{does}
git push -q origin ns/5
git rev-parse HEAD > "{bin}/theirs""#,
        bin = bin(repo).display(),
        origin = origin(repo).display(),
    )
}

#[test]
fn what_a_person_did_to_the_change_ships_when_they_keep_it_as_told() {
    let commit = "git add -A; git commit -q -m";
    let edit = format!("echo edited > extra.txt; {commit} edit");
    let removal = "git rm -q extra.txt; git commit -q -m removal".to_string();
    let mode = "git update-index --chmod=+x extra.txt; git commit -q -m mode; git reset -q --hard"
        .to_string();
    let merge =
        "git merge -q --no-commit --no-ff origin/main; git rm -q extra.txt; git commit -q -m merge"
            .to_string();
    let several = format!(
        "echo one > one.txt; {commit} one; echo two > one.txt; {commit} two; git mv extra.txt 'the extra'; {commit} three"
    );
    // The entry of each file they touched, as it must ship.
    let extra = "100644 extra.txt=edited";
    for (does, there, gone) in [
        (&edit, vec![extra], vec![]),
        (&removal, vec![], vec!["extra.txt"]),
        (&mode, vec!["100755 extra.txt=extra"], vec![]),
        (&merge, vec!["100644 other.txt=other"], vec!["extra.txt"]),
        (
            &several,
            vec!["100644 one.txt=two", "100644 the extra=extra"],
            vec!["extra.txt"],
        ),
    ] {
        for (amended, base_moves) in [(false, false), (true, false), (false, true), (true, true)] {
            let case = format!("{does}, amended: {amended}, base moves: {base_moves}");
            let (repo, path) = mergeable(&Fakes::passing());
            builds_extra(&repo);
            run_with(&repo, &path, &[]).success();
            base_advanced(&repo, "other.txt", "other");
            let pushes = person_in_clone(&repo, does);
            let ran = if amended {
                for name in ["on-build", "on-rebuild"] {
                    script(&bin(&repo), name, AMENDS);
                }
                script(&bin(&repo), "on-prove", &pushes);
                let decided = ["--merge", "--decide", "build", "--note", "add more"];
                run_with(&repo, &path, &decided)
            } else {
                script(&bin(&repo), "person-pushes", &pushes);
                let ran = std::process::Command::new(bin(&repo).join("person-pushes")).status();
                assert!(ran.unwrap().success(), "{case}");
                run_with(&repo, &path, &[])
            };
            let (_, keep) = ways_out(&said_by(&ran));
            refused_for_theirs(&repo, ran);
            assert!(!missing(&repo, &path, &keep).is_empty(), "{case}");
            followed(&repo, &path, &keep[..1]);
            assert_eq!(missing(&repo, &path, &keep), "", "{case}");
            if base_moves {
                base_advanced(&repo, "later.txt", "later");
            }
            builds_squash(&repo);
            followed(&repo, &path, &keep[1..]);
            let head = pushed(&repo);
            assert_eq!(merged(&repo), std::slice::from_ref(&head), "{case}");
            let files = git(&repo.path, &["ls-tree", &head]);
            for entry in &there {
                let (mode, file) = entry.split_once(' ').unwrap();
                let (name, text) = file.split_once('=').unwrap();
                let listed = files.lines().find(|l| l.ends_with(&format!("\t{name}")));
                assert!(
                    listed.is_some_and(|l| l.starts_with(mode)),
                    "{case}: {files}"
                );
                let held = git(&repo.path, &["show", &format!("{head}:{name}")]);
                assert_eq!(held.trim(), text, "{case}");
            }
            for name in &gone {
                assert!(!files.contains(&format!("\t{name}\n")), "{case}: {files}");
            }
            assert!(files.contains("thing.txt"), "{case}: {files}");
            assert_eq!(files.contains("more.txt"), amended, "{case}: {files}");
        }
    }
}

#[test]
fn a_kept_commit_whose_file_a_later_build_fixes_ships_with_no_second_refusal() {
    let (repo, path) = mergeable(&Fakes::passing());
    run_with(&repo, &path, &[]).success();
    person_pushes(&repo);
    base_advanced(&repo, "other.txt", "other");
    let ran = run_with(&repo, &path, &[]);
    let (_, keep) = ways_out(&said_by(&ran));
    refused_for_theirs(&repo, ran);
    // The review finds a fault once, and the build it goes back to fixes the person's file.
    let _ = std::fs::remove_file(bin(&repo).join("reviewed"));
    let fails_once = Fakes {
        first_review: FAIL,
        ..Fakes::passing()
    };
    let path = tools(&repo, &fails_once);
    builds_squash(&repo);
    let squash = std::fs::read_to_string(bin(&repo).join("on-rebuild")).unwrap();
    let fixes = format!(
        "{squash}\n[ -e '{}/reviewed' ] && echo fixed > theirs.txt && git add -A && \
         git -c user.name=t -c user.email=t@t commit -q --amend --no-edit",
        bin(&repo).display()
    );
    script(&bin(&repo), "on-rebuild", &fixes);
    followed(&repo, &path, &keep);
    let head = pushed(&repo);
    assert_eq!(merged(&repo), std::slice::from_ref(&head));
    let text = git(&repo.path, &["show", &format!("{head}:theirs.txt")]);
    assert_eq!(text, "fixed\n");
    assert!(
        review_prompts(&repo) > 2 * 3,
        "the review that failed, and the one after the fix"
    );
}

#[test]
fn a_unit_is_not_built_again_before_the_person_puts_the_branch_back() {
    let (repo, path) = pushed_to_during_review();
    let said = said_by(&run_with(&repo, &path, &["--merge"]).failure());
    followed(&repo, &path, &ways_out(&said).1[..1]);
    // Its work is in the workspace, but nothing says that this is all they want of it.
    let calls = read_calls(&repo);
    let decided = ["--merge", "--decide", "build", "--note", "keep it"];
    refused_for_theirs(&repo, run_with(&repo, &path, &decided));
    assert_eq!(read_calls(&repo), calls);
}

#[test]
fn a_commit_pushed_after_the_branch_was_put_back_is_refused_again() {
    let (repo, path) = pushed_to_during_review();
    let said = said_by(&run_with(&repo, &path, &["--merge"]).failure());
    followed(&repo, &path, &ways_out(&said).1[..3]);
    std::fs::remove_file(bin(&repo).join("theirs")).unwrap();
    std::fs::remove_file(bin(&repo).join("on-prove")).unwrap();
    person_pushes(&repo);
    refused_for_theirs(&repo, run_with(&repo, &path, &["--merge"]));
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
    // Another change merges during the review, and two more while `ship` waits.
    let during = base_advance_script(&repo, "during.txt", "during $$");
    script(&bin(&repo), "on-prove", &during);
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
    // What is not committed would be left out, so it is refused before anything ships.
    let edit = repo.workspace("5").join("edit.txt");
    std::fs::write(&edit, "an edit\n").unwrap();
    let out = run_with(&repo, &path, &["--decide", "accept"]).failure();
    let err = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
    assert!(err.contains("--decide build --note"), "{err}");
    std::fs::remove_file(&edit).unwrap();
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
fn a_branch_moved_before_the_review_is_not_judged_from_the_files_it_left() {
    let (repo, path) = mergeable(&Fakes::passing());
    gates_to(&repo, &path, "review");
    branch_moved(&repo);
    let before = judged(&repo);
    let args = ["--merge", "--max-attempts", "1"];
    let events = out_of(run_with(&repo, &path, &args).failure());
    let stuck = events.iter().find(|e| e["to"] == "stuck").unwrap();
    assert_eq!(
        (&stuck["from"], &stuck["reason"]),
        (&json!("review"), &json!("went_wrong"))
    );
    assert!(read(&repo, "evidence.md").contains("not as the build left it"));
    assert_eq!(judged(&repo), before);
    assert_eq!(pushed(&repo), "");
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
        (&json!("clean_up"), &json!("review"), &json!("unreviewed"))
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
