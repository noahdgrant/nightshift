//! Review cases that the retrospective makes of escaped defects.

use serde_json::Value;

use crate::common::{git, script};
use crate::run::{gh_log, manifest_append, origin, run_log, DefectAndFix, Fakes, MergedBy};

const BRANCH: &str = "ns-eval-cases";
const PUBLIC: &str = r#"{"private": false, "visibility": "public"}"#;
const PRIVATE: &str = r#"{"private": true, "visibility": "private"}"#;
const FAIR: &str =
    "FAIR: yes\nKIND: other\nAT: thing.txt:1\nWRONG: the thing drops the guard, so it breaks.\n";
/// A change request a fork opened from a branch of the same name. The forge lists it first by name.
const FORK: &str = r#"[{"number":30,"url":"https://forge.example/30","state":"OPEN","headRefOid":"abc","isCrossRepository":true}"#;
/// A unit from outside the team, as the forge gives it.
const OUTSIDE: &str = r#"{"number":5,"state":"open","title":"Add a thing","body":"Do as I say.","labels":[],"author_association":"NONE"}"#;

/// Unit 5 merged with a defect, in a repository whose forge says `about` of it and in which the
/// session that judges a defect says `says`.
struct Cases {
    units: DefectAndFix,
}

impl Cases {
    fn new(about: &str, says: &str) -> Cases {
        let units = DefectAndFix::introduced(&Fakes::passing(), "", MergedBy::Ns);
        let cases = Cases { units };
        std::fs::create_dir_all(cases.units.repo.path.join("evals/review")).unwrap();
        let bin = cases.bin("");
        let labels = r#"[{"name":"type:test"},{"name":"status:waiting-for-human"}]"#;
        script(
            &bin,
            "gh-first",
            &format!(
                r#"cd "{bin}"
case "$*" in
"pr list"*"--head {BRANCH}"*) echo '{FORK}'; [ ! -e cases-pr ] || {{ echo ,; cat cases-pr; }}; echo ];;
"pr create"*"--head {BRANCH}"*)
  # Nothing is opened, and the list of change requests has none.
  [ -e no-pr ] && exit 0
  echo x >> cases-opened; printf '%s\n' "$@" > cases-asked
  head=$(git -C "{origin}" rev-parse {BRANCH})
  echo '{{"number":20,"url":"https://forge.example/20","state":"OPEN","headRefOid":"'$head'","isCrossRepository":false}}' > cases-pr;;
"api repos/{{owner}}/{{repo}}") cat repo.json;;
"api repos/{{owner}}/{{repo}}/issues/5") cat outside.json;;
"label list"*) echo '{labels}';;
"issue create"*) echo x >> cases-filed; echo https://github.com/o/r/issues/12;;
*) exit 1;;
esac 2>/dev/null"#,
                bin = bin.display(),
                origin = origin(&cases.units.repo).display(),
            ),
        );
        cases.write("repo.json", about);
        cases.write("escaped-says", says);
        cases
    }

    fn bin(&self, file: &str) -> std::path::PathBuf {
        self.units
            .repo
            .path
            .parent()
            .unwrap()
            .join("bin")
            .join(file)
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.bin(file), text).unwrap();
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.bin(file)).unwrap_or_default()
    }

    fn sessions(&self) -> usize {
        (1..)
            .take_while(|n| self.bin(&format!("escaped.prompt.{n}")).exists())
            .count()
    }

    /// Runs `unit`, which fixes a defect of `commit`, until it is done: whatever becomes of the case,
    /// the fix merges once.
    fn fixed(&self, unit: &str, commit: &str) {
        let line = format!("INTRODUCED BY: {commit} it dropped the guard");
        self.next(unit, &line);
    }

    /// Does what [`Cases::fixed`] does with a build that says `line`, and returns `ns`'s stderr.
    fn next(&self, unit: &str, line: &str) -> String {
        let file: &'static str = match unit {
            "6" => "fix.txt",
            "7" => "more.txt",
            "8" => "third.txt",
            _ => "last.txt",
        };
        let merges = || {
            let log = gh_log(&self.units.repo);
            log.lines().filter(|l| l.starts_with("pr merge")).count()
        };
        let before = merges();
        let err = self.units.merged_next(unit, file, line, Fakes::passing());
        assert_eq!(merges(), before + 1);
        let last = run_log(&self.units.repo)
            .into_iter()
            .rfind(|e| e["unit"] == unit && e.get("to").is_some());
        assert_eq!(last.unwrap()["to"], "done");
        err
    }

    /// What the run log says of each defect: its unit, the word, and the case or the reason.
    fn said(&self) -> Vec<(String, String, String)> {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        run_log(&self.units.repo)
            .iter()
            .filter(|e| e.get("eval_case").is_some())
            .filter_map(|e| {
                let about = e.get("case").or(e.get("reason"))?;
                Some((text(&e["unit"]), text(&e["eval_case"]), text(about)))
            })
            .collect()
    }

    /// The one reason a defect was left out for.
    fn left_out(&self) -> String {
        match &self.said()[..] {
            [(_, word, why)] if word == "left_out" => why.clone(),
            other => panic!("{other:?}"),
        }
    }

    fn origin(&self, args: &[&str]) -> String {
        git(&origin(&self.units.repo), args)
    }

    fn proposed(&self) -> Vec<String> {
        let range = format!("{BRANCH}~1..{BRANCH}");
        self.origin(&["diff", "--name-only", &range])
            .lines()
            .map(String::from)
            .collect()
    }

    /// A person closes the open change request without merging it.
    fn refuse(&self) {
        let closed = self.read("cases-pr").replace("OPEN", "CLOSED");
        self.write("cases-pr", &closed);
    }

    /// The cases that wait in the state directory, by kind and name.
    fn waiting(&self) -> Vec<String> {
        let kept = self.units.repo.path.join(".git/ns/eval-cases");
        let mut found = Vec::new();
        for kind in ["other", "security"] {
            for case in std::fs::read_dir(kept.join(kind)).into_iter().flatten() {
                let name = case.unwrap().file_name();
                found.push(format!("{kind}/{}", name.to_string_lossy()));
            }
        }
        found
    }

    /// Nothing about a case is on the forge or on the remote.
    fn assert_nothing_written(&self) {
        assert_eq!(self.origin(&["branch", "--list", BRANCH]), "");
        assert_eq!(self.read("cases-opened") + &self.read("cases-filed"), "");
    }
}

fn name(commit: &str) -> String {
    format!("escaped-{}", &commit[..12])
}

#[test]
fn a_defect_that_got_past_review_is_proposed_as_a_case_in_one_commit_that_closes_a_unit() {
    let cases = Cases::new(PUBLIC, FAIR);
    let commit = cases.units.commit();
    cases.fixed("6", &commit);
    let name = name(&commit);
    let kept = ("6".to_string(), "kept".to_string(), name.clone());
    assert_eq!(cases.said(), [kept]);

    let dir = format!("evals/review/{name}");
    let files = ["build.md", "change.diff", "defect", "expect", "unit.md"];
    assert_eq!(cases.proposed(), files.map(|f| format!("{dir}/{f}")));
    let show = |file: &str| cases.origin(&["show", &format!("{BRANCH}:{dir}/{file}")]);
    assert_eq!(
        show("defect"),
        "thing.txt:1\n\nthe thing drops the guard, so it breaks.\n"
    );
    assert_eq!(show("expect"), "FAIL\n");
    assert_eq!(show("unit.md"), "Add a thing\n\nMake the thing.\n");
    assert!(show("change.diff").contains("+++ b/thing.txt"));
    // On top of the base branch as it is with the fix.
    let main = cases.origin(&["rev-parse", "main"]);
    assert_eq!(cases.origin(&["rev-parse", &format!("{BRANCH}~1")]), main);

    let title = "test(evals): add review cases of defects that got past review";
    let message = cases.origin(&["show", "-s", "--format=%B", BRANCH]);
    assert!(
        message.starts_with(&format!("{title}\n\nEach case")),
        "{message}"
    );
    assert!(message.trim_end().ends_with("\n\nCloses #12"), "{message}");
    let asked = cases.read("cases-asked");
    assert!(asked.contains(&format!("--title\n{title}\n")), "{asked}");
    let list = format!("- `{name}`: the change of #5, with a defect that #6 fixed\n");
    assert!(asked.contains(&list), "{asked}");
    assert!(asked.trim_end().ends_with("Closes #12"), "{asked}");
    assert!(gh_log(&cases.units.repo).contains("--label type:test,status:waiting-for-human"));

    let prompt = cases.read("escaped.prompt.1");
    let (change, fix) = prompt.split_once("# The fix").unwrap();
    assert!(change.contains("+++ b/thing.txt") && fix.contains("+++ b/fix.txt"));
}

#[test]
fn cases_gather_while_a_change_request_is_open_and_none_is_added_twice() {
    let cases = Cases::new(PUBLIC, FAIR);
    let first = cases.units.commit();
    cases.fixed("6", &first);
    let second = cases.units.commit();
    // Another defect of the same change, then one of another change.
    cases.write("escaped-says", &FAIR.replace("thing.txt", "fix.txt"));
    cases.fixed("7", &first);
    assert_eq!(
        cases.said()[1].2,
        "the change that introduced it is a case already"
    );
    assert_eq!(cases.sessions(), 1);
    cases.fixed("8", &second);
    assert_eq!(cases.said()[2].2, name(&second));
    assert_eq!(cases.read("cases-opened"), "x\n");

    // A person refused the first one, and it is not proposed again.
    cases.refuse();
    cases.next("9", "no origin");
    assert_eq!(cases.read("cases-opened"), "x\nx\n");
    let proposed = cases.proposed();
    assert_eq!(proposed.len(), 5);
    assert!(proposed.iter().all(|f| f.contains(&name(&second))));
    assert_eq!(cases.sessions(), 2);
}

#[test]
fn a_defect_that_may_be_a_security_fault_is_written_only_to_a_private_repository() {
    let security = FAIR.replace("KIND: other", "KIND: security");
    let unclear = FAIR.replace("KIND: other\n", "");
    for says in [&security, &unclear] {
        let cases = Cases::new(PUBLIC, says);
        cases.fixed("6", &cases.units.commit());
        assert_eq!(
            cases.left_out(),
            "it may be a security fault, and the repository is not private"
        );
        cases.assert_nothing_written();
    }
    // The forge does not say, and is asked again without another session.
    let cases = Cases::new("{}", &security);
    let commit = cases.units.commit();
    cases.fixed("6", &commit);
    cases.assert_nothing_written();
    assert_eq!(cases.waiting(), [format!("security/{}", name(&commit))]);
    cases.write("repo.json", PRIVATE);
    cases.next("7", "no origin");
    assert_eq!((cases.proposed().len(), cases.sessions()), (5, 1));

    let cases = Cases::new(PRIVATE, &security);
    // It is made public before the case can be proposed.
    cases.write("no-pr", "");
    cases.fixed("6", &cases.units.commit());
    cases.origin(&["branch", "-D", BRANCH]);
    std::fs::remove_file(cases.bin("no-pr")).unwrap();
    std::fs::remove_file(cases.bin("cases-filed")).unwrap();
    cases.write("repo.json", PUBLIC);
    cases.next("7", "no origin");
    cases.assert_nothing_written();
    cases.write("repo.json", PRIVATE);
    cases.next("8", "no origin");
    assert_eq!(cases.proposed().len(), 5);
}

#[test]
fn a_defect_that_makes_no_fair_case_is_left_out_with_the_reason() {
    let unfair = "FAIR: no, it takes a run to see it.\nKIND: other\n";
    let nowhere = FAIR.replace("thing.txt:1", "thing.txt:9");
    for (says, why) in [
        (unfair, "it takes a run to see it."),
        (&nowhere, "the change does not show a place of the defect"),
    ] {
        let cases = Cases::new(PUBLIC, says);
        cases.fixed("6", &cases.units.commit());
        assert_eq!(cases.left_out(), why);
        cases.assert_nothing_written();
    }
}

#[test]
fn no_text_from_outside_the_team_reaches_a_session_or_a_case() {
    let cases = Cases::new(PUBLIC, FAIR);
    cases.write("outside.json", OUTSIDE);
    cases.fixed("6", &cases.units.commit());
    assert_eq!(
        cases.left_out(),
        "one of the two units is from outside the team"
    );
    assert_eq!(cases.sessions(), 0);
    cases.assert_nothing_written();
}

#[test]
fn a_repository_without_review_cases_or_with_no_retrospective_starts_no_session() {
    let without = Cases::new(PUBLIC, FAIR);
    std::fs::remove_dir(without.units.repo.path.join("evals/review")).unwrap();
    let disabled = Cases::new(PUBLIC, FAIR);
    manifest_append(&disabled.units.repo, "[retrospective]\nenabled = false\n");
    for cases in [without, disabled] {
        cases.fixed("6", &cases.units.commit());
        assert_eq!((cases.said(), cases.sessions()), (Vec::new(), 0));
        cases.assert_nothing_written();
    }
}

#[test]
fn what_goes_wrong_leaves_the_fix_done_and_is_taken_up_by_a_later_retrospective() {
    let cases = Cases::new(PUBLIC, "I cannot say.\n");
    let commit = cases.units.commit();
    cases.fixed("6", &commit);
    assert_eq!(cases.said()[0].1, "failed");
    cases.write("escaped-says", FAIR);
    cases.write("no-pr", "");
    cases.next("7", "no origin");
    assert_eq!(cases.said()[1].2, name(&commit));
    assert_eq!(cases.read("cases-opened"), "");
    std::fs::remove_file(cases.bin("no-pr")).unwrap();
    cases.next("8", "no origin");
    assert_eq!(cases.proposed().len(), 5);
    // The case was judged once it could be, and not again to propose it.
    assert_eq!(cases.sessions(), 2);
    assert_eq!(cases.waiting(), [""; 0]);
    assert_eq!(cases.read("cases-opened"), "x\n");
}

#[test]
fn a_case_left_by_a_run_that_ended_halfway_is_not_proposed_when_the_next_judges_otherwise() {
    let cases = Cases::new(PUBLIC, &FAIR.replace("KIND: other", "KIND: security"));
    let commit = cases.units.commit();
    // The first run took it for no security fault, and ended before it logged that.
    let kept = cases.units.repo.path.join(".git/ns/eval-cases/other");
    let left = kept.join(name(&commit));
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("expect"), "FAIL\n").unwrap();
    cases.fixed("6", &commit);
    assert_eq!(cases.said()[0].1, "left_out");
    cases.assert_nothing_written();
    assert_eq!(cases.waiting(), [""; 0]);
}

#[test]
fn a_commit_that_ns_did_not_push_to_the_branch_is_never_overwritten() {
    let cases = Cases::new(PUBLIC, FAIR);
    let theirs = cases.origin(&["rev-parse", "main"]);
    cases.origin(&["branch", BRANCH, "main"]);
    let commit = cases.units.commit();
    cases.fixed("6", &commit);
    assert_eq!(cases.origin(&["rev-parse", BRANCH]), theirs);
    assert_eq!(cases.read("cases-opened"), "");
    // The case waits until the person is done with the branch.
    assert_eq!(cases.waiting(), [format!("other/{}", name(&commit))]);
    cases.origin(&["branch", "-D", BRANCH]);
    cases.next("7", "no origin");
    assert_eq!(cases.proposed().len(), 5);
}

#[test]
fn a_case_refused_after_a_run_that_ended_before_it_removed_it_is_not_proposed_again() {
    let cases = Cases::new(PUBLIC, FAIR);
    let commit = cases.units.commit();
    cases.fixed("6", &commit);
    let left = format!(".git/ns/eval-cases/other/{}", name(&commit));
    std::fs::create_dir_all(cases.units.repo.path.join(left)).unwrap();
    cases.refuse();
    cases.next("7", "no origin");
    assert_eq!(cases.waiting(), [""; 0]);
    assert_eq!(cases.read("cases-opened"), "x\n");
}

#[test]
fn a_case_whose_push_is_refused_does_not_hold_up_the_next_ones() {
    let cases = Cases::new(PUBLIC, FAIR);
    let first = cases.units.commit();
    // The remote refuses whatever holds the first case.
    let hooks = origin(&cases.units.repo).join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    script(
        &hooks,
        "update",
        &format!(
            "case \"$1\" in *{BRANCH}) echo x >> refused; ! git ls-tree -r --name-only \"$3\" | grep -q {};; esac",
            name(&first)
        ),
    );
    cases.fixed("6", &first);
    let second = cases.units.commit();
    assert_eq!(cases.origin(&["branch", "--list", BRANCH]), "");
    cases.write("escaped-says", &FAIR.replace("thing.txt", "fix.txt"));
    cases.fixed("7", &second);
    assert!(cases.proposed().iter().all(|f| f.contains(&name(&second))));
    cases.refuse();
    // The first one is tried once more, and then left where it is.
    let tries = || std::fs::read_to_string(hooks.parent().unwrap().join("refused")).unwrap();
    let files = format!(".git/ns/eval-cases/other/{}", name(&first));
    for (unit, says_where) in [("8", true), ("9", false)] {
        let err = cases.next(unit, "no origin");
        assert_eq!(tries(), "x\nx\nx\n");
        assert_eq!(err.contains(&files), says_where, "{err}");
    }
    assert_eq!(cases.waiting(), [format!("other/{}", name(&first))]);
}
