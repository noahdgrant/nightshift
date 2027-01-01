use std::path::PathBuf;

use serde_json::Value;

use crate::common::{git, script, Repo};
use crate::rebase::review_needs;
use crate::risk::tools_kept;
use crate::run::{
    approve, approve_while_checks_pending, approved_merges, assert_held, assert_merged,
    base_advance_script, codeowners_set, gh_log, main_published, manifest_set, origin, run_args,
    run_log, run_with, tools, Ci, Fakes, SOURCE_FREE,
};

const PAGE: &str = "docs/agents/deploy.md";

const MANIFEST: &str = ".nightshift/nightshift.toml";

pub const HELD: &str = "docs/agents/deploy.md guards `merge: *`, so a person merges it, and no \
                    approval given beforehand covers that";

pub fn guarding(lines: &str) -> String {
    format!("# Deploy\n\n```guarded\n{lines}\n```\n")
}

fn committed(repo: &Repo) {
    git(&repo.path, &["add", "-A"]);
    git(&repo.path, &["commit", "-q", "-m", "how it is deployed"]);
}

fn page_write(repo: &Repo, page: &str) {
    let file = repo.path.join(PAGE);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, page).unwrap();
}

pub fn repository(owners: &str, page: &str) -> Repo {
    let repo = Repo::new();
    codeowners_set(&repo, owners);
    page_write(&repo, page);
    committed(&repo);
    repo
}

pub fn left() -> Vec<u8> {
    let repo = repository(SOURCE_FREE, &guarding("merge: *"));
    let path = tools(&repo, &Fakes::passing());
    merging(&repo, &path).into_bytes()
}

fn merging(repo: &Repo, path: &str) -> String {
    let out = run_with(repo, path, &["--merge"]).success();
    String::from_utf8(out.get_output().stdout.clone()).unwrap()
}

#[test]
fn a_guarded_merge_is_left_for_a_person_who_is_told_why() {
    for guard in ["merge: *", "cargo publish\nmerge: ns/*", "merge: ns/5"] {
        let repo = repository(SOURCE_FREE, &guarding(guard));
        let path = tools(&repo, &Fakes::passing());
        let out = merging(&repo, &path);
        let line = guard.lines().last().unwrap();
        let why = HELD.replace("merge: *", line);
        assert_held(&out, &gh_log(&repo), &why);
        assert_eq!(review_needs(&repo, &path), [why]);
    }
}

#[test]
fn a_night_with_merge_leaves_a_guarded_merge_too() {
    let repo = repository(SOURCE_FREE, &guarding("merge: *"));
    let path = tools(&repo, &Fakes::passing());
    let args = ["runner", "start", "--merge", "--ci-poll-seconds", "0"];
    let out = run_args(&repo, &path, &args).success();
    let out = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert_held(&out, &gh_log(&repo), HELD);
}

#[test]
fn a_page_that_guards_no_merge_of_the_branch_holds_nothing() {
    for page in [
        guarding("merge: release-please--*\ncargo publish"),
        guarding(""),
        "# Deploy\n\nThe owner only, for each merge.\n".to_string(),
    ] {
        let repo = repository(SOURCE_FREE, &page);
        let out = merging(&repo, &tools(&repo, &Fakes::passing()));
        assert_merged(&out, &gh_log(&repo));
    }
}

#[test]
fn a_change_neither_takes_the_guard_away_nor_adds_one_for_itself() {
    let fakes = |content| Fakes {
        builds: PAGE,
        content,
        ..Fakes::passing()
    };
    let repo = repository(SOURCE_FREE, &guarding("merge: *"));
    let out = merging(&repo, &tools(&repo, &fakes("# Deploy\n")));
    assert_held(&out, &gh_log(&repo), HELD);

    let repo = repository(SOURCE_FREE, "# Deploy\n");
    let out = merging(&repo, &tools(&repo, &fakes("```guarded\nmerge: *\n```\n")));
    assert_merged(&out, &gh_log(&repo));
}

#[test]
fn a_page_that_cannot_be_read_holds_every_merge() {
    let link = |from: &str, to: &str| {
        let repo = Repo::new();
        codeowners_set(&repo, SOURCE_FREE);
        let from = repo.path.join(from);
        std::fs::create_dir_all(from.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(to, from).unwrap();
        committed(&repo);
        repo
    };
    let faulty = |lines: &str| repository(SOURCE_FREE, &guarding(lines));
    let directory = || {
        let repo = Repo::new();
        codeowners_set(&repo, SOURCE_FREE);
        std::fs::create_dir_all(repo.path.join(PAGE)).unwrap();
        std::fs::write(repo.path.join(PAGE).join("a"), "x").unwrap();
        committed(&repo);
        repo
    };
    let plain = |line: &str| {
        format!(
            "{line} in the guarded commands of docs/agents/deploy.md is not the plain words of \
             one command, or `merge: <branch>`; write `*` for a part that changes"
        )
    };
    for (repo, why) in [
        (link(PAGE, "../../ship.md"), "it is not a plain file"),
        (
            link("docs/agents", "pages"),
            "a directory of its path is a link",
        ),
        (link("docs", "pages"), "a directory of its path is a link"),
        (directory(), "it is not a plain file"),
        (
            faulty("merge: main or release"),
            &plain("`merge: main or release`"),
        ),
        (faulty("Merge: *"), &plain("`Merge: *`")),
        (faulty("- merge: *"), &plain("`- merge: *`")),
        (faulty("`merge: *`"), &plain("``merge: *``")),
        (faulty("merge : *"), &plain("`merge : *`")),
        (faulty("merge: ns/[0-9]"), &plain("`merge: ns/[0-9]`")),
        (faulty("merge: ns/$n"), &plain("`merge: ns/$n`")),
        (
            faulty("cargo publish\n```\n\n```guarded\nmerge: *"),
            "docs/agents/deploy.md has more than one block that starts with ```guarded, and only \
             the first is read; put every line in that one",
        ),
    ] {
        let out = merging(&repo, &tools(&repo, &Fakes::passing()));
        assert_held(
            &out,
            &gh_log(&repo),
            &format!(
                "docs/agents/deploy.md of the base branch cannot be read: {why}, so a person \
                 merges it, and no approval given beforehand covers that"
            ),
        );
    }
}

fn approved_but_held(repo: &Repo, path: &str) {
    merging(repo, path);
    let log = gh_log(repo);
    assert!(!log.contains("pr merge"), "{log}");
    assert!(log.contains("--add-label needs-human-merge"), "{log}");
    let needs = review_needs(repo, path);
    assert!(needs.iter().any(|why| why == HELD), "{needs:?}");
    assert!(approved_merges(repo).is_empty());
}

#[test]
fn an_approval_of_the_merge_does_not_cover_a_guarded_one() {
    // Also where an owner holds the change, which the approval would answer.
    for owners in [SOURCE_FREE, "*.txt @owner\n"] {
        let repo = repository(owners, &guarding("merge: *"));
        let path = tools(&repo, &Fakes::passing());
        approve(&repo, &["5"]);
        approved_but_held(&repo, &path);
        // The next run starts at the change request that waits.
        approved_but_held(&repo, &path);
    }
}

#[test]
fn an_approval_given_while_the_checks_run_does_not_cover_a_guarded_merge() {
    let repo = repository("*.txt @owner\n", &guarding("merge: *"));
    let fakes = Fakes {
        ci: Ci::PendingOnce,
        ..Fakes::passing()
    };
    let path = tools(&repo, &fakes);
    approve_while_checks_pending(&repo, "5");
    approved_but_held(&repo, &path);
}

fn on_checks_once(repo: &Repo, then: &str) {
    let bin = bin(repo);
    let done = bin.join("done");
    let once = format!(
        "[ -e '{0}' ] && exit 0\ntouch '{0}'\n{then}",
        done.display()
    );
    script(&bin, "on-pr-checks", &once);
}

/// Puts a guard on `main` of the remote.
fn guard_script(repo: &Repo) -> String {
    // In single quotes, for a shell writes it.
    base_advance_script(repo, PAGE, "GUARD")
        .replace("echo \"GUARD\"", "printf '```guarded\\nmerge: *\\n```\\n'")
}

pub fn guard_on_checks(repo: &Repo) {
    on_checks_once(repo, &guard_script(repo));
}

#[test]
fn a_guard_that_reaches_the_base_branch_while_the_checks_run_holds_an_approved_merge() {
    for manifest in ["", "[merge]\nqueue = false\n"] {
        let repo = repository("*.txt @owner\n", "# Deploy\n");
        manifest_set(&repo, manifest);
        committed(&repo);
        main_published(&repo);
        let path = tools(&repo, &Fakes::passing());
        approve(&repo, &["5"]);
        guard_on_checks(&repo);
        approved_but_held(&repo, &path);
        let event = held_events(&repo).pop().unwrap();
        assert!(event["not_merged"]
            .as_str()
            .unwrap()
            .contains("has an owner"));
        assert_eq!(event["guarded"], HELD);
    }
}

fn bin(repo: &Repo) -> PathBuf {
    repo.path.parent().unwrap().join("bin")
}

/// Commits `text` as `name` on the remote's `branch`, and leaves the main checkout behind it.
fn on_remote(repo: &Repo, branch: &str, name: &str, text: &str) {
    std::fs::write(repo.path.join(name), text).unwrap();
    committed(repo);
    let to = format!("HEAD:refs/heads/{branch}");
    git(&repo.path, &["push", "-q", "origin", &to]);
    git(&repo.path, &["reset", "-q", "--hard", "HEAD~1"]);
}

const CHECKOUTS: [&[&[&str]]; 4] = [
    &[],
    &[
        &["checkout", "-q", "-b", "mine"],
        &["push", "-q", "origin", "mine"],
    ],
    &[&["checkout", "-q", "-b", "mine"]],
    &[&["checkout", "-q", "--detach"]],
];

#[test]
fn what_the_main_checkout_is_on_changes_nothing() {
    for default in ["main", "trunk"] {
        for commands in CHECKOUTS {
            for guarded in [false, true] {
                let repo = repository(SOURCE_FREE, "# Deploy\n");
                let page = guarding("merge: *");
                let page = if guarded { &page } else { "# Deploy, again\n" };
                on_remote(&repo, default, PAGE, page);
                let head = format!("refs/heads/{default}");
                git(&origin(&repo), &["symbolic-ref", "HEAD", &head]);
                for command in commands {
                    git(&repo.path, command);
                }
                let path = tools(&repo, &Fakes::passing());
                let out = merging(&repo, &path);
                let log = gh_log(&repo);
                assert!(log.contains(&format!(" --base {default}")), "{log}");
                if guarded {
                    assert_held(&out, &log, HELD);
                    assert_eq!(review_needs(&repo, &path), [HELD]);
                } else {
                    assert_merged(&out, &log);
                }
            }
        }
    }
}

const RISK_HELD: &str =
    "the risk classifier wants a person to look, so a person merges it: it drops a table";

fn classifier(risk: &'static str) -> Fakes {
    Fakes {
        risk,
        ..Fakes::passing()
    }
}

#[test]
fn the_risk_setting_of_the_base_branch_holds_whatever_the_main_checkout_is_on() {
    let wrong =
        "`merge.risk` in .nightshift/nightshift.toml is not \"off\", \"record\" or \"hold\", so a \
                 person merges it";
    for commands in CHECKOUTS {
        for (setting, why) in [("hold", RISK_HELD), ("held", wrong)] {
            let repo = repository(SOURCE_FREE, "# Deploy\n");
            let setting = format!("[merge]\nrisk = \"{setting}\"\n");
            on_remote(&repo, "main", MANIFEST, &setting);
            for command in commands {
                git(&repo.path, command);
            }
            let path = tools_kept(&repo, &classifier("RISK: HOLD it drops a table"));
            merging(&repo, &path);
            assert!(!gh_log(&repo).contains("pr merge"));
            assert_eq!(held_events(&repo)[0]["not_merged"], why);
            assert_eq!(review_needs(&repo, &path), [why]);
            approve(&repo, &["5"]);
            merging(&repo, &path);
            assert_eq!(gh_log(&repo).matches("pr merge").count(), 1);
        }
    }
}

#[test]
fn settings_behind_a_linked_directory_hold_every_merge() {
    let repo = repository(SOURCE_FREE, "# Deploy\n");
    std::fs::rename(repo.path.join(".nightshift"), repo.path.join("conf")).unwrap();
    std::os::unix::fs::symlink("conf", repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join("conf/nightshift.toml"),
        "[merge]\nrisk = \"hold\"\ntwo_approvals = [\"*\"]\n",
    )
    .unwrap();
    committed(&repo);
    let path = tools_kept(&repo, &classifier("RISK: HOLD it drops a table"));
    nobody_approved(&repo);
    merging(&repo, &path);
    assert!(!gh_log(&repo).contains("pr merge"));
    let needs = review_needs(&repo, &path);
    for so in ["so two people approve it", "so a person merges it"] {
        let why = format!("a directory of the path of .nightshift/nightshift.toml is a link, {so}");
        assert!(needs.iter().any(|n| n.starts_with(&why)), "{needs:?}");
    }
}

#[test]
fn a_risk_setting_that_only_the_main_checkout_has_holds_nothing() {
    let repo = repository(SOURCE_FREE, "# Deploy\n");
    main_published(&repo);
    manifest_set(&repo, "[merge]\nrisk = \"hold\"\n");
    let path = tools_kept(&repo, &classifier("RISK: HOLD it drops a table"));
    assert_merged(&merging(&repo, &path), &gh_log(&repo));
}

#[test]
fn a_risk_setting_that_starts_to_hold_while_the_checks_run_holds_what_has_no_pass() {
    let unasked =
        "the risk classifier has given no answer on this commit, and `[merge] risk` is `hold`";
    for (before, risk, why) in [
        ("record", "RISK: HOLD it drops a table", Some(RISK_HELD)),
        ("record", "RISK: PASS a text file", None),
        ("off", "RISK: PASS a text file", Some(unasked)),
        ("record", "exit", Some(unasked)),
    ] {
        let repo = repository(SOURCE_FREE, "# Deploy\n");
        manifest_set(&repo, &format!("[merge]\nrisk = \"{before}\"\n"));
        committed(&repo);
        main_published(&repo);
        let path = tools_kept(&repo, &classifier(risk));
        let holds = base_advance_script(&repo, MANIFEST, "[merge]\nrisk = 'hold'");
        on_checks_once(&repo, &holds);
        let out = merging(&repo, &path);
        let Some(why) = why else {
            assert_merged(&out, &gh_log(&repo));
            continue;
        };
        assert_held(&out, &gh_log(&repo), why);
        assert_eq!(review_needs(&repo, &path), [why]);
        approve(&repo, &["5"]);
        merging(&repo, &path);
        assert_eq!(gh_log(&repo).matches("pr merge").count(), 1);
    }
}

#[test]
fn a_commit_of_the_main_checkout_alone_does_not_merge_with_an_approved_unit() {
    for commands in CHECKOUTS {
        let repo = repository(SOURCE_FREE, "# Deploy\n");
        main_published(&repo);
        for command in commands {
            git(&repo.path, command);
        }
        std::fs::write(repo.path.join("mine.md"), "unfinished").unwrap();
        committed(&repo);
        repo.unit_start_here("5");
        let path = tools(&repo, &Fakes::passing());
        approve(&repo, &["5"]);
        for _ in 0..2 {
            merging(&repo, &path);
            let log = gh_log(&repo);
            assert!(!log.contains("pr merge"), "{log}");
        }
        let start = git(&repo.path, &["rev-parse", "HEAD"]);
        let why = format!("the unit's recorded base was {}, which is not a commit of the base branch, so a person merges it: the change request also holds the commit between the base branch and that start, and merging or approving the unit merges it as well", start.trim());
        assert_eq!(review_needs(&repo, &path), [why]);
    }
}

#[test]
fn whoever_approves_a_unit_from_another_branch_is_told_what_else_merges() {
    let repo = repository(SOURCE_FREE, "# Deploy\n");
    main_published(&repo);
    git(&repo.path, &["checkout", "-q", "-b", "mine"]);
    for name in ["mine.md", "more.md"] {
        std::fs::write(repo.path.join(name), "unfinished").unwrap();
        committed(&repo);
    }
    repo.unit_start_here("5");
    let path = tools(&repo, &Fakes::passing());
    let said = |unit: &str| {
        let out = run_args(&repo, &path, &["unit", "approve", unit]).success();
        String::from_utf8(out.get_output().stderr.clone()).unwrap()
    };
    assert_eq!(said("5"), "");
    merging(&repo, &path);
    let start = git(&repo.path, &["rev-parse", "HEAD"]);
    let why = format!("the unit's recorded base was {}, which is not a commit of the base branch, so a person merges it: the change request also holds the 2 commits between the base branch and that start, and merging or approving the unit merges them as well", start.trim());
    assert_eq!(review_needs(&repo, &path), [why.as_str()]);
    assert_eq!(said("5"), format!("ns: unit 5: {why}\n"));
    assert_eq!(said("6"), "");
    let refused = run_log(&repo);
    let refused = refused.iter().find(|e| e.get("base_refused").is_some());
    let cause = refused.unwrap()["why"].as_str().unwrap();
    assert!(cause.contains("from another branch"), "{cause}");
}

#[test]
fn a_change_request_that_a_person_points_at_another_branch_is_left_to_them() {
    let elsewhere =
        "the change request merges into `other` and not into the base branch `main`, so \
                     a person merges it, and no approval given beforehand covers that";
    for queue in ["", "[merge]\nqueue = false\n"] {
        for (owners, approved) in [
            (SOURCE_FREE, false),
            (SOURCE_FREE, true),
            ("*.txt @owner\n", true),
        ] {
            let repo = repository(owners, "# Deploy\n");
            manifest_set(&repo, queue);
            committed(&repo);
            main_published(&repo);
            let path = tools(&repo, &Fakes::passing());
            let into = bin(&repo).join("pr-base");
            on_checks_once(&repo, &format!("printf other > '{}'", into.display()));
            if approved {
                approve(&repo, &["5"]);
            }
            merging(&repo, &path);
            let log = gh_log(&repo);
            assert!(!log.contains("pr merge"), "{log}");
            assert!(log.contains("--add-label needs-human-merge"), "{log}");
            assert_eq!(held_events(&repo).pop().unwrap()["guarded"], elsewhere);
            let needs = review_needs(&repo, &path);
            assert!(needs.iter().any(|n| n == elsewhere), "{needs:?}");
        }
    }
}

/// While `bin/down` exists, no question for the remote's default branch is answered. `then` runs
/// with each.
pub fn remote_down(repo: &Repo, then: &str) {
    let failing = r#"case "$*" in *"ls-remote --symref"*) [ -e 'BIN/down' ] && {
  THEN echo "fatal: the remote is down" >&2; exit 128; };; esac
exec GIT "$@""#;
    let paths = std::env::var_os("PATH").unwrap();
    let mut git = std::env::split_paths(&paths).map(|dir| dir.join("git"));
    let git = git.find(|git| git.exists()).unwrap();
    let failing = failing.replace("GIT", &git.display().to_string());
    let failing = failing.replace("THEN", then);
    let bin = bin(repo);
    script(
        &bin,
        "git",
        &failing.replace("BIN", &bin.display().to_string()),
    );
}

#[test]
fn one_failed_look_at_the_base_before_the_merge_is_tried_again_and_holds_nothing() {
    let shown = |repo: &Repo| bin(repo).display().to_string();
    let forge = |repo: &Repo| {
        let once = r#"[ "$1 $2" = "pr list" ] && [ -e BIN/down ] || exit 1
rm BIN/down; echo '{}'"#;
        script(&bin(repo), "gh-first", &once.replace("BIN", &shown(repo)));
    };
    let remote = |repo: &Repo| remote_down(repo, &format!("rm '{}/down'; ", shown(repo)));
    for fails in [&forge as &dyn Fn(&Repo), &remote] {
        let repo = repository(SOURCE_FREE, "# Deploy\n");
        let path = tools(&repo, &Fakes::passing());
        fails(&repo);
        let down = format!("touch '{}/down'", shown(&repo));
        on_checks_once(&repo, &down);
        let out = merging(&repo, &path);
        assert!(out.contains("\"went_wrong\""), "{out}");
        assert_merged(&out, &gh_log(&repo));
        assert!(held_events(&repo).is_empty());
    }
}

#[test]
fn a_guard_pushed_while_the_risk_session_runs_holds_the_merge() {
    for queue in ["", "[merge]\nqueue = false\n"] {
        let repo = repository(SOURCE_FREE, "# Deploy\n");
        manifest_set(&repo, queue);
        committed(&repo);
        main_published(&repo);
        let path = tools(&repo, &Fakes::passing());
        script(&bin(&repo), "on-risk", &guard_script(&repo));
        assert_held(&merging(&repo, &path), &gh_log(&repo), HELD);
    }
}

fn held_events(repo: &Repo) -> Vec<Value> {
    let log = run_log(repo).into_iter();
    log.filter(|e| e.get("not_merged").is_some()).collect()
}

#[test]
fn a_guard_taken_away_while_the_checks_run_still_leaves_the_unit() {
    let repo = repository(SOURCE_FREE, &guarding("merge: *"));
    main_published(&repo);
    let path = tools(&repo, &Fakes::passing());
    approve(&repo, &["5"]);
    on_checks_once(&repo, &base_advance_script(&repo, PAGE, "# Deploy"));
    approved_but_held(&repo, &path);
}

/// The forge has nobody's approval of the change request.
fn nobody_approved(repo: &Repo) {
    script(
        &bin(repo),
        "gh-first",
        r#"for a in "$@"; do last=$a; done
case "$last" in
  user) echo '{"login":"me"}';;
  *pullRequest*) echo '[{"data":{"repository":{"pullRequest":{"author":{"login":"me"},"commits":{"nodes":[]}}}}}]';;
  */pulls/9/reviews*) echo '[[]]';;
  */collaborators*) echo '[[{"login":"ann","type":"User","permissions":{"push":true}}]]';;
  *) exit 1;;
esac"#,
    );
}

#[test]
fn a_guarded_merge_that_two_people_approve_promises_no_merge_by_ns() {
    for (page, promised) in [(guarding("merge: *"), false), ("# Deploy\n".into(), true)] {
        let repo = repository(SOURCE_FREE, &page);
        manifest_set(&repo, "[merge]\ntwo_approvals = [\"*.txt\"]\n");
        committed(&repo);
        let path = tools(&repo, &Fakes::passing());
        nobody_approved(&repo);
        merging(&repo, &path);
        let log = gh_log(&repo);
        assert!(log.contains("## Two people must approve this"), "{log}");
        assert_eq!(log.contains("lets `ns` merge it"), promised, "{log}");
        let person = "a person merges it, and no approval given beforehand covers that";
        assert_eq!(log.contains(person), !promised, "{log}");
    }
}

#[test]
fn a_run_without_merge_says_that_the_merge_is_guarded_and_labels_nothing() {
    let repo = repository(SOURCE_FREE, &guarding("merge: *"));
    let path = tools(&repo, &Fakes::passing());
    run_with(&repo, &path, &[]).success();
    assert_eq!(review_needs(&repo, &path), [HELD]);
    assert!(!gh_log(&repo).contains("needs-human-merge"));
}
