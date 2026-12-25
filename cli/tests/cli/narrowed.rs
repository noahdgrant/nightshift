//! How much of a unit `verify` proves again once a review has failed, and when a full verification
//! runs before `ship`.

use serde_json::Value;

use crate::common::{git, script, Repo};
use crate::run::{
    base_advance_script, base_advanced, lines, main_published, manifest_set, moves, read,
    review_prompts, run, run_args, run_log, run_with, tools, ui_set, verify_prompt, verify_prompts,
    Fakes, FAIL,
};

const FIXED: &str = "\n# A review's findings were fixed";
const WHOLE: &str = "\n# Prove every requirement again";
const PREVIOUS: &str = "\n# Findings from the previous verification";

/// Has each build after the first run `edit` and amend the unit's commit.
fn rebuild_with(repo: &Repo, edit: &str) {
    script(
        &repo.path.parent().unwrap().join("bin"),
        "on-rebuild",
        &format!(
            "{edit}\ngit add -A\ngit -c user.name=t -c user.email=t@t commit -q --amend --no-edit"
        ),
    );
}

/// What each verification says of its requirements before its verdict, one command for each.
fn verify_says(repo: &Repo, said: &[&str]) {
    let bin = repo.path.parent().unwrap().join("bin");
    let cases: String = said
        .iter()
        .enumerate()
        .map(|(i, text)| format!("{}) printf '{text}';;\n", i + 1))
        .collect();
    script(
        &bin,
        "on-verify",
        &format!(
            "case $(ls \"{}\"/verify.prompt.* | wc -l) in\n{cases}esac",
            bin.display()
        ),
    );
}

/// The reviews of the first `rounds` builds fail with one finding.
fn review_fails(rounds: usize) -> Fakes {
    Fakes {
        review_fails_in: "Maintainability",
        review_fails_rounds: rounds,
        finding: true,
        ..Fakes::passing()
    }
}

/// The scope the run log gives each verification, with why.
fn scopes(repo: &Repo) -> Vec<(String, String)> {
    run_log(repo)
        .iter()
        .filter(|e| e["state"] == "verify" && e.get("scope").is_some())
        .map(|e| {
            let text = |v: &Value| v.as_str().unwrap().to_string();
            (text(&e["scope"]), text(&e["why"]))
        })
        .collect()
}

fn scope_names(repo: &Repo) -> Vec<String> {
    scopes(repo).into_iter().map(|(scope, _)| scope).collect()
}

/// Runs unit 5 to its end and returns its moves between `verify`, `review`, `build` and `ship`.
fn moves_of(repo: &Repo, path: &str) -> Vec<String> {
    let out = run(repo, path).success().get_output().stdout.clone();
    moves(out)
}

#[test]
fn a_verification_after_a_review_fix_is_given_the_diff_since_the_one_that_passed() {
    let repo = Repo::new();
    let path = tools(&repo, &review_fails(1));
    rebuild_with(&repo, "echo fixed >> thing.txt");
    let moves = moves_of(&repo, &path);
    let prompt = verify_prompt(&repo, 2);
    let (before, section) = prompt.split_once(FIXED).expect(&prompt);
    assert!(!before.contains(PREVIOUS), "{before}");
    assert!(section.contains("\n thing\n+fixed\n"), "{section}");
    let first = read(&repo, "verify-1.md");
    let (_, passed) = section
        .split_once("## The verification that passed\n\n")
        .unwrap();
    assert!(passed.starts_with(first.trim_end()), "{passed}");
    assert_eq!(
        scopes(&repo),
        [
            (
                "full".to_string(),
                "no earlier verification to carry forward from".to_string()
            ),
            (
                "narrowed".to_string(),
                "since the last verification passed, the unit changed only files it had already changed".to_string()
            ),
        ]
    );
    // One narrowed verification is not followed by a full one.
    assert_eq!(verify_prompts(&repo), 2);
    assert!(moves.contains(&"review>ship".to_string()), "{moves:?}");
}

#[test]
fn a_review_fix_outside_the_files_the_unit_changed_gets_a_full_verification() {
    let repo = Repo::new();
    let path = tools(&repo, &review_fails(1));
    rebuild_with(&repo, "echo x > second.txt");
    run(&repo, &path).success();
    let prompt = verify_prompt(&repo, 2);
    assert!(prompt.contains(WHOLE), "{prompt}");
    assert!(!prompt.contains(FIXED), "{prompt}");
    assert!(!prompt.contains(PREVIOUS), "{prompt}");
    assert_eq!(
        scopes(&repo)[1],
        (
            "full".to_string(),
            "since the last verification passed, the unit also changed second.txt, which it had not \
             changed before"
                .to_string()
        )
    );
}

#[test]
fn a_review_fix_made_on_a_moved_base_is_judged_by_what_the_unit_changed() {
    let repo = Repo::new();
    main_published(&repo);
    let path = tools(&repo, &review_fails(1));
    rebuild_with(
        &repo,
        &format!(
            "( {} )\ngit fetch -q origin main && git rebase -q origin/main\necho fixed >> thing.txt",
            base_advance_script(&repo, "merged.txt", "merged by another unit")
        ),
    );
    run(&repo, &path).success();
    let prompt = verify_prompt(&repo, 2);
    let (_, section) = prompt.split_once(FIXED).expect(&prompt);
    assert!(
        section.contains("The base branch has moved too"),
        "{section}"
    );
    assert!(section.contains("+fixed"), "{section}");
    assert!(section.contains("\n- `merged.txt`\n"), "{section}");
    assert!(!section.contains("merged by another unit"), "{section}");
    assert_eq!(scope_names(&repo), ["full", "narrowed"]);
}

#[test]
fn two_narrowed_verifications_are_followed_by_a_full_one_before_ship() {
    let repo = Repo::new();
    let path = tools(&repo, &review_fails(2));
    rebuild_with(&repo, "echo fixed >> thing.txt");
    let moves = moves_of(&repo, &path);
    let from = moves.iter().rposition(|m| m == "build>verify").unwrap();
    assert_eq!(
        moves[from..from + 4],
        [
            "build>verify",
            "verify>review",
            "review>verify",
            "verify>ship"
        ]
    );
    assert_eq!(scope_names(&repo), ["full", "narrowed", "narrowed", "full"]);
    assert_eq!(
        scopes(&repo)[3].1,
        "the review passed, and 2 narrowed verifications ran since the last full one"
    );
    let prompt = verify_prompt(&repo, 4);
    assert!(prompt.contains(WHOLE), "{prompt}");
    assert!(
        !prompt.contains("## The verification that passed"),
        "{prompt}"
    );
    assert!(!prompt.contains(PREVIOUS), "{prompt}");
    // It judged the commit the review passed.
    let judged = |n: usize| {
        read(&repo, &format!("verify-{n}.md"))
            .lines()
            .next()
            .map(String::from)
    };
    assert_eq!(judged(4), judged(3));
}

#[test]
fn a_full_verification_before_ship_that_fails_sends_the_unit_back_to_build() {
    let repo = Repo::new();
    let path = tools(&repo, &review_fails(2));
    rebuild_with(&repo, "echo fixed >> thing.txt");
    verification_ends(&repo, 4, FAIL);
    let moves = moves_of(&repo, &path);
    let from = moves.iter().position(|m| m == "review>verify").unwrap();
    assert_eq!(
        moves[from..from + 5],
        [
            "review>verify",
            "verify>build",
            "build>verify",
            "verify>review",
            "review>ship"
        ]
    );
    assert_eq!(
        scope_names(&repo),
        ["full", "narrowed", "narrowed", "full", "narrowed"]
    );
}

#[test]
fn a_build_that_changes_nothing_after_a_failed_full_verification_does_not_skip_it() {
    let repo = Repo::new();
    let path = tools(&repo, &review_fails(2));
    // The third rebuild is the one after the full verification.
    let bin = repo.path.parent().unwrap().join("bin");
    rebuild_with(
        &repo,
        &format!(
            "[ $(ls \"{}\"/verify.prompt.* | wc -l) -ge 4 ] && exit 0\necho fixed >> thing.txt",
            bin.display()
        ),
    );
    verification_ends(&repo, 4, FAIL);
    let moves = moves_of(&repo, &path);
    let from = moves.iter().position(|m| m == "review>verify").unwrap();
    assert_eq!(
        moves[from..from + 4],
        [
            "review>verify",
            "verify>build",
            "build>verify",
            "verify>ship"
        ]
    );
    assert_eq!(scope_names(&repo)[3..], ["full", "full"]);
}

#[test]
fn a_requirement_that_did_not_pass_is_not_carried_forward() {
    let repo = Repo::new();
    let path = tools(&repo, &review_fails(1));
    rebuild_with(&repo, "echo fixed >> thing.txt");
    let first =
        "### R1\\nPASS: ran it\\n\\n## Not proven (Should, Could)\\n### R2\\nINCONCLUSIVE: slow\\n";
    let carried = "(carried forward from the verification of abc): the fix is elsewhere";
    let wrong = format!("### R1\\nPASS {carried}\\n### R2\\nPASS {carried}\\n");
    let right = format!("### R1\\nPASS {carried}\\n### R2\\nPASS: ran it\\n");
    verify_says(&repo, &[first, &wrong, &right]);
    let moves = moves_of(&repo, &path);
    assert!(moves.contains(&"verify>verify".to_string()), "{moves:?}");
    let again = verify_prompt(&repo, 3);
    assert!(
        again.contains(
            "it carried forward R2, which the verification it carries from did not prove"
        ),
        "{again}"
    );
    assert!(again.contains(FIXED), "{again}");
    assert!(read(&repo, "verify-2.md").contains("### R2\nPASS: ran it"));
    assert_eq!(scope_names(&repo), ["full", "narrowed"]);
}

#[test]
fn a_narrowed_verification_of_a_ui_change_takes_its_screenshots_again() {
    let repo = Repo::new();
    ui_set(&repo, "[\"thing.txt\"]");
    let path = tools(&repo, &review_fails(1));
    rebuild_with(&repo, "echo fixed >> thing.txt");
    let shot = "mkdir -p .ns/5/screenshots; printf png > .ns/5/screenshots/home.png";
    let bin = repo.path.parent().unwrap().join("bin");
    // The second verification, the first narrowed one, takes none.
    script(
        &bin,
        "on-verify",
        &format!(
            "[ $(ls \"{}\"/verify.prompt.* | wc -l) -eq 2 ] || {{ {shot}; }}",
            bin.display()
        ),
    );
    let moves = moves_of(&repo, &path);
    assert!(moves.contains(&"verify>verify".to_string()), "{moves:?}");
    let prompt = verify_prompt(&repo, 2);
    let (_, section) = prompt.split_once(FIXED).expect(&prompt);
    assert!(
        section.contains("do what it says about screenshots though"),
        "{section}"
    );
    assert!(section.contains("\n# The UI\n"), "{section}");
    assert!(verify_prompt(&repo, 3).contains("passed with no screenshot"));
    assert_eq!(scope_names(&repo), ["full", "narrowed"]);
    assert!(repo
        .workspace("5")
        .join(".ns/5/screenshots/home.png")
        .is_file());
}

#[test]
fn a_verification_that_cannot_tell_what_the_fix_affects_is_recorded_as_full() {
    let repo = Repo::new();
    let path = tools(&repo, &review_fails(1));
    rebuild_with(&repo, "echo fixed >> thing.txt");
    let all = "### R1\\nPASS: ran it\\n\\nPROVED ALL: every command loads thing.txt\\n";
    verify_says(&repo, &["", all]);
    run(&repo, &path).success();
    assert!(verify_prompt(&repo, 2).contains("`PROVED ALL: <why>`"));
    assert_eq!(
        scopes(&repo)[1],
        (
            "full".to_string(),
            "the verification proved every requirement again: every command loads thing.txt"
                .to_string()
        )
    );
}

#[test]
fn a_verification_after_one_that_failed_is_narrowed_and_shown_it_as_before() {
    let repo = Repo::new();
    let fakes = Fakes {
        first_verdict: FAIL,
        ..Fakes::passing()
    };
    let path = tools(&repo, &fakes);
    rebuild_with(&repo, "echo fixed >> thing.txt");
    run(&repo, &path).success();
    let prompt = verify_prompt(&repo, 2);
    assert!(prompt.contains(PREVIOUS), "{prompt}");
    assert!(
        !prompt.contains(FIXED) && !prompt.contains(WHOLE),
        "{prompt}"
    );
    assert_eq!(scope_names(&repo), ["full", "narrowed"]);
    assert_eq!(git(&repo.workspace("5"), &["status", "--porcelain"]), "");
}

/// Has the `n`th verification, and no other, end in `verdict`.
fn verification_ends(repo: &Repo, n: usize, verdict: &str) {
    let bin = repo.path.parent().unwrap().join("bin");
    let text = std::fs::read_to_string(bin.join("claude")).unwrap();
    let (_, text) = text.split_once('\n').unwrap();
    let says = "  echo checked it\n";
    assert_eq!(text.matches(says).count(), 1);
    let ends = format!(
        "  [ $n = {} ] && {{ echo looked; echo '{verdict}'; exit 0; }}\n{says}",
        n - 1
    );
    script(&bin, "claude", &text.replace(says, &ends));
}

/// What a person does to a stuck unit: puts it on the newest base and adds a line to `file`.
fn person_edits(repo: &Repo, file: &str) {
    let workspace = repo.workspace("5");
    git(&workspace, &["fetch", "-q", "origin", "main"]);
    git(&workspace, &["rebase", "-q", "origin/main"]);
    let file = workspace.join(file);
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    std::fs::write(&file, format!("{text}a person's edit\n")).unwrap();
    git(&workspace, &["add", "-A"]);
    let amend = ["commit", "-q", "--amend", "--no-edit"];
    git(
        &workspace,
        &[&["-c", "user.name=t", "-c", "user.email=t@t"], &amend[..]].concat(),
    );
}

#[test]
fn a_base_that_moves_after_the_fix_is_built_is_in_what_the_narrowed_verification_is_shown() {
    let repo = Repo::new();
    main_published(&repo);
    let path = tools(&repo, &review_fails(1));
    // The base moves once the build has committed, and `ns` rebases the branch before `verify`.
    let bin = repo.path.parent().unwrap().join("bin");
    script(
        &bin,
        "on-rebuild",
        &format!(
            "echo fixed >> thing.txt\ngit add -A\n\
             git -c user.name=t -c user.email=t@t commit -q --amend --no-edit\n( {} )",
            base_advance_script(&repo, "merged.txt", "merged by another unit")
        ),
    );
    run(&repo, &path).success();
    let rebased = run_log(&repo)
        .into_iter()
        .find(|e| e.get("rebase").is_some())
        .expect("the branch is rebased before a state");
    assert_eq!(rebased["state"], "verify");
    let prompt = verify_prompt(&repo, 2);
    let (_, section) = prompt.split_once(FIXED).expect(&prompt);
    assert!(
        section.contains("The base branch has moved too"),
        "{section}"
    );
    assert!(section.contains("\n- `merged.txt`\n"), "{section}");
    assert!(section.contains("+fixed"), "{section}");
    assert_eq!(scope_names(&repo), ["full", "narrowed"]);
}

#[test]
fn a_persons_edit_while_verify_is_stuck_is_in_what_the_narrowed_verification_is_shown() {
    let repo = Repo::new();
    main_published(&repo);
    let path = tools(&repo, &review_fails(1));
    rebuild_with(&repo, "echo fixed >> thing.txt");
    // Every verification after the first goes wrong, until the person has looked.
    verification_ends(&repo, 2, "VERDICT: ERROR");
    run_with(&repo, &path, &["--max-attempts", "1"]).failure();
    base_advanced(&repo, "merged.txt", "merged by another unit");
    person_edits(&repo, "thing.txt");
    run(&repo, &path).success();
    let prompt = verify_prompt(&repo, 3);
    let (_, section) = prompt.split_once(FIXED).expect(&prompt);
    assert!(section.contains("+a person's edit"), "{section}");
    assert!(section.contains("\n- `merged.txt`\n"), "{section}");
}

/// The scope of the verification of the last review fix, with why.
fn scope_last(repo: &Repo) -> (String, String) {
    scopes(repo).pop().unwrap()
}

/// Runs unit 5 up to the gate before the verification of its review fix.
fn fix_waits_for_verify(repo: &Repo, path: &str) {
    for _ in 0..4 {
        let args = ["unit", "run", "5", "--ci-poll-seconds", "0"];
        let out = run_args(repo, path, &args).success();
        let events = lines(&out.get_output().stdout);
        if events.last().unwrap()["waiting"] == "verify" && review_prompts(repo) > 0 {
            return;
        }
    }
    panic!("the unit never waited before the verification of the fix");
}

const REFUSED: &str = "the unit's recorded base was refused, so nothing is carried forward";

#[test]
fn a_recorded_base_moved_between_a_review_fix_and_verify_narrows_nothing() {
    // By the build, over a commit of the fix.
    let repo = Repo::new();
    let path = tools(&repo, &review_fails(1));
    script(
        &repo.path.parent().unwrap().join("bin"),
        "on-rebuild",
        "ci() { git add -A; git -c user.name=t -c user.email=t@t commit -q -m \"$1\"; }
echo unseen > hidden.txt; ci 'chore: more'
git update-ref refs/ns/base/ns/5 HEAD
echo fixed >> thing.txt; ci 'feat: a thing'",
    );
    run(&repo, &path).success();
    let prompt = verify_prompt(&repo, 2);
    assert!(prompt.contains(WHOLE), "{prompt}");
    assert!(!prompt.contains(FIXED), "{prompt}");
    assert_eq!(scope_last(&repo), ("full".into(), REFUSED.into()));

    // Once the build has ended, onto the fix itself.
    let repo = Repo::new();
    let path = tools(&repo, &review_fails(1));
    rebuild_with(&repo, "echo fixed >> thing.txt");
    fix_waits_for_verify(&repo, &path);
    git(
        &repo.path,
        &["update-ref", "refs/ns/base/ns/5", "refs/heads/ns/5"],
    );
    run(&repo, &path).success();
    let prompt = verify_prompt(&repo, 2);
    assert!(prompt.contains(WHOLE), "{prompt}");
    assert!(!prompt.contains(FIXED), "{prompt}");
    assert_eq!(scope_last(&repo), ("full".into(), REFUSED.into()));
}

#[test]
fn a_recorded_base_moved_along_the_base_branch_is_not_what_a_narrowed_verification_is_shown() {
    let repo = Repo::new();
    main_published(&repo);
    manifest_set(&repo, "[run]\nrebase_on_resume = false\n");
    let path = tools(&repo, &review_fails(1));
    rebuild_with(&repo, "echo fixed >> thing.txt");
    fix_waits_for_verify(&repo, &path);
    base_advanced(&repo, "merged.txt", "merged by another unit");
    let ws = repo.workspace("5");
    git(&ws, &["fetch", "-q", "origin", "main"]);
    git(&ws, &["update-ref", "refs/ns/base/ns/5", "FETCH_HEAD"]);
    run(&repo, &path).success();
    let prompt = verify_prompt(&repo, 2);
    let (_, section) = prompt.split_once(FIXED).expect(&prompt);
    assert!(section.contains("+fixed"), "{section}");
    assert!(!section.contains("merged.txt"), "{section}");
    assert_eq!(scope_last(&repo).0, "narrowed");
}

#[test]
fn a_persons_edit_in_another_file_while_verify_is_stuck_makes_the_verification_full() {
    let repo = Repo::new();
    main_published(&repo);
    let path = tools(&repo, &review_fails(1));
    rebuild_with(&repo, "echo fixed >> thing.txt");
    verification_ends(&repo, 2, "VERDICT: ERROR");
    run_with(&repo, &path, &["--max-attempts", "1"]).failure();
    base_advanced(&repo, "merged.txt", "merged by another unit");
    person_edits(&repo, "second.txt");
    run(&repo, &path).success();
    let prompt = verify_prompt(&repo, 3);
    assert!(
        prompt.contains(WHOLE) && !prompt.contains(FIXED),
        "{prompt}"
    );
}

#[test]
fn a_persons_edit_while_the_full_verification_is_stuck_is_reviewed_before_ship() {
    let repo = Repo::new();
    main_published(&repo);
    let path = tools(&repo, &review_fails(2));
    rebuild_with(&repo, "echo fixed >> thing.txt");
    verification_ends(&repo, 4, "VERDICT: ERROR");
    run_with(&repo, &path, &["--max-attempts", "1"]).failure();
    assert_eq!(verify_prompts(&repo), 4);
    base_advanced(&repo, "merged.txt", "merged by another unit");
    person_edits(&repo, "thing.txt");
    let reviews = review_prompts(&repo);
    let moves = moves_of(&repo, &path);
    let from = moves.iter().position(|m| m.starts_with("verify>")).unwrap();
    assert_eq!(
        moves[from..from + 2],
        ["verify>review", "review>ship"],
        "{moves:?}"
    );
    assert!(review_prompts(&repo) > reviews);
    assert!(verify_prompt(&repo, 5).contains(WHOLE));
}

#[test]
fn a_first_verification_that_says_carried_forward_in_its_proof_is_not_refused() {
    let repo = Repo::new();
    let path = tools(&repo, &Fakes::passing());
    let said = "### R1\\nPASS: it prints 40, carried forward from the previous month\\n";
    verify_says(&repo, &[said]);
    let moves = moves_of(&repo, &path);
    assert!(moves.contains(&"verify>review".to_string()), "{moves:?}");
    assert_eq!(verify_prompts(&repo), 1);
}

#[test]
fn a_full_verification_that_says_it_carried_nothing_forward_is_not_refused() {
    let repo = Repo::new();
    let path = tools(&repo, &review_fails(2));
    rebuild_with(&repo, "echo fixed >> thing.txt");
    let said = "### R1\\nPASS: ran it again, not carried forward from the last verification\\n";
    verify_says(&repo, &["", "", "", said]);
    let moves = moves_of(&repo, &path);
    assert!(moves.contains(&"verify>ship".to_string()), "{moves:?}");
    assert_eq!(verify_prompts(&repo), 4);
}
