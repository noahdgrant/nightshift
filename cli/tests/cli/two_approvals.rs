//! `[merge] two_approvals`: `ship` merges a change to a path it names only once two people have
//! approved, on the forge, the commit it merges.

use std::path::PathBuf;

use serde_json::{json, Value};

use crate::common::{git, script, Repo};
use crate::risk::tools_kept;
use crate::run::{
    approve, approved_merges, base_advanced, codeowners_set, gh_log, lines, manifest_set,
    models_used, origin, run_with, Fakes,
};

const NAMED: &str = "[merge]\ntwo_approvals = [\"*.txt\"]\n";

fn bin(repo: &Repo) -> PathBuf {
    repo.path.parent().unwrap().join("bin")
}

/// A repository in which no path the unit changes has an owner, with `manifest` as its settings on the
/// base branch, and its tools: a forge that `ns` acts on as `me`, where `people` may write besides.
fn repository(manifest: &str, people: &[&str]) -> (Repo, String) {
    let repo = Repo::new();
    codeowners_set(&repo, "/.github/ @owner\n");
    manifest_set(&repo, manifest);
    git(&repo.path, &["add", "-A"]);
    git(
        &repo.path,
        &["commit", "-q", "--allow-empty", "-m", "settings"],
    );
    let path = tools_kept(&repo, &Fakes::passing());
    let bin = bin(&repo);
    writers_set(&repo, people);
    std::fs::rename(bin.join("gh"), bin.join("gh.kept")).unwrap();
    script(
        &bin,
        "gh",
        &format!(
            r#"for a in "$@"; do last=$a; done
case "$last" in
  user) echo '{{"login":"me"}}'; exit 0;;
  *pullRequest*) echo "$@" >> "{bin}/asked"
    echo '[{{"data":{{"repository":{{"pullRequest":{{"author":{{"login":"me"}},"commits":{{"nodes":[]}}}}}}}}}}]'; exit 0;;
  */pulls/9/reviews*) cat "{bin}/reviews" 2>/dev/null || echo '[[]]'
    [ -e "{bin}/reviews-next" ] && mv "{bin}/reviews-next" "{bin}/reviews"; exit 0;;
  */collaborators*) cat "{bin}/writers"; exit 0;;
esac
exec "{bin}/gh.kept" "$@""#,
            bin = bin.display(),
        ),
    );
    (repo, path)
}

/// Gives `people`, and `ns` itself, write access.
fn writers_set(repo: &Repo, people: &[&str]) {
    let mut writers = vec!["me"];
    writers.extend(people);
    let writers: Vec<Value> = writers
        .iter()
        .map(|w| json!({"login": w, "type": "User", "permissions": {"push": true}}))
        .collect();
    std::fs::write(bin(repo).join("writers"), json!([writers]).to_string()).unwrap();
}

/// The commit the unit's change request is at on the forge.
fn head(repo: &Repo) -> String {
    let head = git(&origin(repo), &["rev-parse", "ns/5"]);
    head.trim().to_string()
}

/// Has the forge hold these approvals, each by a login of a commit.
fn reviewed(repo: &Repo, by: &[(&str, &str)]) {
    let reviews: Vec<Value> = by
        .iter()
        .map(|(by, at)| json!({"user": {"login": by}, "state": "APPROVED", "commit_id": at}))
        .collect();
    std::fs::write(bin(repo).join("reviews"), json!([reviews]).to_string()).unwrap();
}

/// Runs the unit with `--merge` and returns what the run says of the approvals it waits for.
fn waits(repo: &Repo, path: &str) -> Option<String> {
    let out = run_with(repo, path, &["--merge"]).success();
    lines(&out.get_output().stdout)
        .iter()
        .find_map(|e| e["approvals"].as_str().map(String::from))
}

fn merges(repo: &Repo) -> usize {
    gh_log(repo).matches("pr merge 9 --squash").count()
}

/// Asserts that the description says `said` of the approvals, and nothing before or after it.
fn shows(repo: &Repo, said: &str) {
    let body = body(repo);
    // The body is kept as JSON, and the paragraph ends there: an older one may go on.
    let whole = format!("looked, {said}.\\u000a");
    assert!(body.contains(&whole), "{said}: {body}");
    assert_eq!(body.matches("it waits for").count(), 1, "{body}");
}

fn body(repo: &Repo) -> String {
    std::fs::read_to_string(bin(repo).join("pr-body")).unwrap()
}

/// What two runs print of a unit whose merge is approved and that two people have not approved: the
/// run that opens its change request, and the next.
pub fn waited() -> Vec<u8> {
    let (repo, path) = repository(NAMED, &["ann", "bob"]);
    approve(&repo, &["5"]);
    let run = || run_with(&repo, &path, &["--merge"]).success();
    let out = [run(), run()].map(|r| r.get_output().stdout.clone());
    out.concat()
}

#[test]
fn a_change_waits_for_two_people_and_one_who_approves_the_merge_does_not_stand_in_for_them() {
    let (repo, path) = repository(NAMED, &["ann", "bob"]);
    approve(&repo, &["5"]);
    let said = waits(&repo, &path).unwrap();
    let at = head(&repo);
    assert_eq!(
        said,
        format!("it waits for 2 more of 2 approvals of commit {at}: 0 counted so far")
    );
    assert_eq!(merges(&repo), 0);
    // Nothing is asked of the risk classifier about a change that waits for a person anyway.
    assert!(models_used(&repo, "risk").is_empty());
    let body = body(&repo);
    assert!(body.contains("## Two people must approve this"), "{body}");
    assert!(
        body.contains("matches '*.txt' in '[merge] two_approvals'"),
        "{body}"
    );
    assert!(body.contains("waits for 2 more of 2 approvals"), "{body}");
    assert!(bin(&repo).join("label-needs-human-merge").exists());

    // The account `ns` works as is no second person.
    reviewed(&repo, &[("ann", &at), ("me", &at)]);
    let said = waits(&repo, &path).unwrap();
    assert!(said.ends_with("1 counted so far (ann)"), "{said}");
    shows(&repo, &said);
    assert_eq!(merges(&repo), 0);

    reviewed(&repo, &[("ann", &at), ("bob", &at)]);
    assert_eq!(waits(&repo, &path), None);
    assert_eq!(merges(&repo), 1);
    assert!(!self::body(&repo).contains("ns-approvals"));
    assert_eq!(approved_merges(&repo).len(), 1);
}

#[test]
fn two_approvals_without_an_approval_of_the_merge_leave_it_for_a_person() {
    let (repo, path) = repository(NAMED, &["ann", "bob"]);
    assert!(waits(&repo, &path).is_some());
    let at = head(&repo);
    reviewed(&repo, &[("ann", &at), ("bob", &at)]);
    assert_eq!(waits(&repo, &path), None);
    assert_eq!(merges(&repo), 0);
}

#[test]
fn a_push_after_the_first_approval_asks_for_both_again() {
    let (repo, path) = repository(NAMED, &["ann", "bob"]);
    approve(&repo, &["5"]);
    waits(&repo, &path).unwrap();
    let first = head(&repo);
    reviewed(&repo, &[("ann", &first)]);
    // A moved base alone pushes nothing while an approval is missing, so the one given still counts.
    base_advanced(&repo, "other", "x");
    let said = waits(&repo, &path).unwrap();
    assert!(said.ends_with("1 counted so far (ann)"), "{said}");
    assert_eq!(head(&repo), first);

    // Without `--merge` a person has the change brought up to date, which pushes another commit.
    let summary = repo.workspace("5").join(".ns/5/build.md");
    std::fs::write(summary, "built anew").unwrap();
    run_with(&repo, &path, &[]).success();
    let second = head(&repo);
    assert_ne!(second, first);
    let built = |body: String| {
        (
            body.contains("built the thing"),
            body.contains("built anew"),
        )
    };
    assert_eq!(built(body(&repo)), (false, true));
    shows(
        &repo,
        &format!("it waits for 2 more of 2 approvals of commit {second}: 0 counted so far"),
    );
    reviewed(&repo, &[("ann", &first), ("bob", &second)]);
    let said = waits(&repo, &path).unwrap();
    assert!(said.ends_with("1 counted so far (bob)"), "{said}");
    assert_eq!(merges(&repo), 0);

    reviewed(&repo, &[("ann", &second), ("bob", &second)]);
    assert_eq!(waits(&repo, &path), None);
    assert_eq!(merges(&repo), 1);
    let merged = body(&repo);
    assert!(!merged.contains("ns-approvals"), "{merged}");
    assert_eq!(built(merged), (false, true));
    let log = gh_log(&repo);
    assert!(
        log.contains(&format!("--match-head-commit {second}")),
        "{log}"
    );
}

#[test]
fn a_rebase_before_the_merge_asks_for_both_again() {
    let (repo, path) = repository(NAMED, &["ann", "bob"]);
    approve(&repo, &["5"]);
    waits(&repo, &path).unwrap();
    let at = head(&repo);
    reviewed(&repo, &[("ann", &at), ("bob", &at)]);
    base_advanced(&repo, "other", "x");
    let said = waits(&repo, &path).unwrap();
    assert!(said.ends_with("0 counted so far"), "{said}");
    assert!(said.contains(&head(&repo)) && head(&repo) != at, "{said}");
    shows(&repo, &said);
    assert_eq!(merges(&repo), 0);
}

#[test]
fn a_repository_with_one_person_is_told_that_nobody_else_can_approve() {
    let (repo, path) = repository(NAMED, &[]);
    approve(&repo, &["5"]);
    let said = waits(&repo, &path).unwrap();
    let why = "Only 0 people in this repository can give one that counts, so `ns` cannot merge it";
    assert!(said.contains(why), "{said}");
    shows(&repo, &said);

    writers_set(&repo, &["ann", "bob"]);
    let said = waits(&repo, &path).unwrap();
    assert!(said.ends_with("0 counted so far"), "{said}");
    shows(&repo, &said);
    assert!(!body(&repo).contains("Only 0 people"), "{}", body(&repo));
}

#[test]
fn a_push_whose_checks_then_fail_leaves_a_description_that_names_the_new_commit() {
    let (repo, path) = repository(NAMED, &["ann", "bob"]);
    run_with(&repo, &path, &[]).success();
    let first = head(&repo);
    base_advanced(&repo, "other", "x");
    // The unit goes back to `build`, so nothing counts the approvals after the push.
    script(
        &bin(&repo),
        "checks-answer",
        r#"echo '[{"name":"lint","bucket":"fail","state":"FAILURE","link":"https://github.com/o/r/actions/runs/7/job/1"}]'"#,
    );
    let out = run_with(&repo, &path, &[]).success();
    let printed = lines(&out.get_output().stdout);
    assert_eq!(printed.last().unwrap()["to"], "build", "{printed:?}");
    let second = head(&repo);
    assert_ne!(second, first);
    shows(
        &repo,
        &format!("it waits for 2 more of 2 approvals of commit {second}: 0 counted so far"),
    );
}

#[test]
fn a_section_the_forge_does_not_let_go_of_holds_up_only_a_merge_that_lacks_an_approval() {
    let (repo, path) = repository(NAMED, &["ann", "bob"]);
    approve(&repo, &["5"]);
    waits(&repo, &path).unwrap();
    let at = head(&repo);
    let gh = std::fs::read_to_string(bin(&repo).join("gh")).unwrap();
    let refusing = gh.replacen(
        "case \"$last\" in",
        "case \"$*\" in \"pr edit\"*--body*) echo 'no edits' >&2; exit 1;; esac\ncase \"$last\" in",
        1,
    );
    assert_ne!(gh, refusing);
    script(&bin(&repo), "gh", &refusing);

    reviewed(&repo, &[("ann", &at)]);
    run_with(&repo, &path, &["--merge"]).failure();
    assert_eq!(merges(&repo), 0);

    reviewed(&repo, &[("ann", &at), ("bob", &at)]);
    let out = run_with(&repo, &path, &["--merge"]).success();
    let said = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(said.contains("take that section out by hand"), "{said}");
    assert_eq!(merges(&repo), 1);
}

#[test]
fn without_the_queue_an_approval_is_counted_before_the_merge_is_approved() {
    let (repo, path) = repository(&format!("{NAMED}queue = false\n"), &["ann", "bob"]);
    waits(&repo, &path).unwrap();
    let at = head(&repo);
    reviewed(&repo, &[("ann", &at)]);
    let said = waits(&repo, &path).unwrap();
    assert!(said.ends_with("1 counted so far (ann)"), "{said}");
    shows(&repo, &said);

    reviewed(&repo, &[("ann", &at), ("bob", &at)]);
    assert_eq!(waits(&repo, &path), None);
    assert!(!body(&repo).contains("ns-approvals"));
    assert_eq!(merges(&repo), 0, "nobody approved the merge");
    approve(&repo, &["5"]);
    assert_eq!(waits(&repo, &path), None);
    assert_eq!(merges(&repo), 1);
}

#[test]
fn an_approval_withdrawn_while_the_unit_waits_for_the_merge_lock_does_not_count() {
    let (repo, path) = repository(NAMED, &["ann", "bob"]);
    // While the checks run, two people approve the change and a person its merge. The first count
    // finds both, and the one after the lock is taken finds that `bob` withdrew.
    let approval =
        |by: &str| json!({"user": {"login": by}, "state": "APPROVED", "commit_id": "AT"});
    let (ann, bob) = (approval("ann"), approval("bob"));
    script(
        &bin(&repo),
        "on-pr-checks",
        &format!(
            r#"at=$(git --git-dir "{origin}" rev-parse ns/5)
echo '[[{ann},{bob}]]' | sed "s/AT/$at/g" > "{bin}/reviews"
echo '[[{ann}]]' | sed "s/AT/$at/g" > "{bin}/reviews-next"
cd "{repo}" && "{ns}" unit approve 5 >/dev/null"#,
            origin = origin(&repo).display(),
            bin = bin(&repo).display(),
            repo = repo.path.display(),
            ns = assert_cmd::cargo::cargo_bin("ns").display(),
        ),
    );
    let said = waits(&repo, &path).unwrap();
    assert!(said.ends_with("1 counted so far (ann)"), "{said}");
    shows(&repo, &said);
    assert_eq!(merges(&repo), 0);
}

#[test]
fn a_change_that_no_named_path_holds_merges_and_nobody_is_asked() {
    for manifest in ["", "[merge]\ntwo_approvals = [\"/billing/\"]\n"] {
        let (repo, path) = repository(manifest, &["ann"]);
        assert_eq!(waits(&repo, &path), None);
        assert_eq!(merges(&repo), 1);
        let log = gh_log(&repo);
        assert!(!log.contains("needs-human-merge"), "{log}");
        assert!(!log.contains("ns-approvals"), "{log}");
        assert!(!bin(&repo).join("asked").exists());
    }
}

#[test]
fn the_setting_is_the_base_branchs_and_not_the_main_checkouts() {
    let (repo, path) = repository(NAMED, &["ann", "bob"]);
    crate::run::set_manifest(&repo, "");
    approve(&repo, &["5"]);
    assert!(waits(&repo, &path).is_some());
    assert_eq!(merges(&repo), 0);
}

#[test]
fn a_run_without_merge_says_it_on_the_change_request_too() {
    let (repo, path) = repository(NAMED, &["ann", "bob"]);
    run_with(&repo, &path, &[]).success();
    assert!(body(&repo).contains("waits for 2 more of 2 approvals"));
}
