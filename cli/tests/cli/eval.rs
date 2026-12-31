use std::path::PathBuf;

use assert_cmd::assert::Assert;
use assert_cmd::Command;
use serde_json::{json, Value};

use crate::common::{
    file_clear, git, limit_reached, path_with_git_alone, script, Repo, HANG_GUARD,
};

fn bin(repo: &Repo) -> PathBuf {
    repo.path.parent().unwrap().join("bin")
}

fn file(repo: &Repo, path: &str, text: &str) {
    let path = repo.path.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn case(repo: &Repo, eval: &str, name: &str, files: &[(&str, &str)]) {
    file(
        repo,
        &format!("evals/{eval}/{name}/request.md"),
        "Make tea.\n",
    );
    for (path, text) in files {
        file(repo, &format!("evals/{eval}/{name}/{path}"), text);
    }
}

fn skill(repo: &Repo, name: &str, text: &str) {
    let text = format!("---\nname: {name}\n---\n{text}\n");
    file(repo, &format!("skills/{name}/SKILL.md"), &text);
}

fn commit(repo: &Repo) -> String {
    git(&repo.path, &["add", "-A"]);
    git(&repo.path, &["commit", "-q", "-m", "all of it"]);
    git(&repo.path, &["rev-parse", "HEAD"]).trim().to_string()
}

/// A project with the skill `tea` and one case of it.
fn tea(files: &[(&str, &str)]) -> Repo {
    let repo = Repo::new();
    skill(&repo, "tea", "Make it.");
    case(&repo, "tea", "green", files);
    repo
}

/// `body` finds its prompt in `$b/prompt`, `$b` being the directory it is in, and its call's number
/// in `$n`. `is_judge` succeeds in a session that answers the questions of a case.
fn eval(repo: &Repo, name: &str, body: &str, extra: &[&str]) -> Assert {
    eval_command(repo, name, body, extra).assert()
}

fn eval_command(repo: &Repo, name: &str, body: &str, extra: &[&str]) -> Command {
    std::fs::create_dir_all(bin(repo)).unwrap();
    script(
        &bin(repo),
        "claude",
        &format!(
            r#"b='{}'
cat > "$b/prompt"
echo x >> "$b/claude.count"
n=$(wc -l < "$b/claude.count" | tr -d ' ')
cp "$b/prompt" "$b/prompt.$n"
echo "$*" > "$b/args.$n"
say() {{ printf '{{"type":"result","is_error":false,"result":"%s","session_id":"s%s"}}\n' "$1" "$n"; }}
is_judge() {{ grep -q '^# The questions' "$b/prompt"; }}
{body}"#,
            bin(repo).display()
        ),
    );
    let path = std::env::var("PATH").unwrap();
    let mut ns = Command::cargo_bin("ns").unwrap();
    ns.args(["eval", "run", name])
        .args(extra)
        .env("PATH", format!("{}:{path}", bin(repo).display()))
        .env("PWD", &repo.path)
        .current_dir(&repo.path)
        .timeout(HANG_GUARD);
    ns
}

fn calls(repo: &Repo) -> usize {
    std::fs::read_to_string(bin(repo).join("claude.count")).map_or(0, |s| s.lines().count())
}

fn seen(repo: &Repo, file: &str) -> String {
    std::fs::read_to_string(bin(repo).join(file)).unwrap()
}

fn report(out: &Assert) -> Value {
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

fn stderr(out: &Assert) -> String {
    String::from_utf8(out.get_output().stderr.clone()).unwrap()
}

/// What an eval that must not start says.
fn refused(repo: &Repo, name: &str, extra: &[&str]) -> String {
    let out = eval(repo, name, "say tea", extra).failure();
    assert_eq!(calls(repo), 0);
    assert!(out.get_output().stdout.is_empty());
    stderr(&out)
}

#[test]
fn a_skill_of_the_project_is_run_by_its_name_on_the_request_and_its_output_is_checked() {
    let repo = tea(&[
        ("repo/x.txt", "fixture\n"),
        (
            "holds",
            "says: green tea | black tea\n[sugarless] asks: No sugar?\n",
        ),
        ("lacks", "says: coffee\n"),
        (
            "counts",
            "[place] at: x.txt:1-2\n[cups] number: How many cups?\n",
        ),
    ]);
    skill(&repo, "kettle", "Boil it.");
    let body = r#"if is_judge; then say '1. YES: none\n2. 2: \"one cup\" | \"a second\"'; exit; fi
cat x.txt .claude/skills/tea/SKILL.md .claude/skills/kettle/SKILL.md > "$b/files"
git log --format=%s > "$b/log"
git status --porcelain > "$b/dirty"
pwd > "$b/cwd"
say 'Black tea, one cup and a second, see x.txt:2'"#;
    let out = eval(&repo, "tea", body, &["--runs", "1"]).success();
    let text = "Black tea, one cup and a second, see x.txt:2";
    let read = "1. YES: none\n2. 2: \"one cup\" | \"a second\"";
    assert_eq!(
        report(&out),
        json!({
            "name": "tea",
            "kind": "skill",
            "runs": 1,
            "model": null,
            "effort": null,
            "judge_model": null,
            "ok": true,
            "cases": [{
                "case": "green",
                "matches": 1,
                "wrong": 0,
                "unsure": 0,
                "errors": 0,
                "points": [
                    {"point": "says: green tea | black tea", "in": "holds", "held": 1, "of": 1, "unsure": 0},
                    {"point": "sugarless", "in": "holds", "held": 1, "of": 1, "unsure": 0},
                    {"point": "says: coffee", "in": "lacks", "held": 0, "of": 1, "unsure": 0},
                    {"point": "place", "in": "counts", "held": 1, "of": 1, "unsure": 0},
                    {"point": "cups", "in": "counts", "numbers": [2]},
                ],
                "results": [{"result": "right", "text": text, "read": [read, read], "check": null}],
            }],
        })
    );
    assert_eq!(
        stderr(&out),
        "ns: this starts or resumes a session at most 3 times. A session makes as many model calls \
         as its work needs, and can start agents\n\
         ns: green: 1 of 1 right\n\
         ns:   says: green tea | black tea: held 1 of 1\n\
         ns:   sugarless: held 1 of 1\n\
         ns:   says: coffee (should not): held 0 of 1\n\
         ns:   place (counted): held 1 of 1\n\
         ns:   cups (counted): 2\n"
    );
    assert_eq!(calls(&repo), 3);
    assert_eq!(seen(&repo, "prompt.1"), "/tea Make tea.");
    let files = seen(&repo, "files");
    assert!(
        files.starts_with("fixture\n") && files.contains("Boil it."),
        "{files}"
    );
    assert_eq!(seen(&repo, "log"), "the first commit\n");
    assert_eq!(seen(&repo, "dirty"), "");
    assert!(!std::path::Path::new(seen(&repo, "cwd").trim()).exists());
    let asked = seen(&repo, "prompt.2");
    assert!(asked.contains(text), "{asked}");
    assert!(
        asked.contains("1. No sugar?\n2. How many cups?\n"),
        "{asked}"
    );
}

#[test]
fn a_session_of_a_skill_has_a_sandbox_and_the_judge_has_no_shell_and_neither_the_users_settings() {
    let repo = tea(&[("holds", "asks: Tea?\n")]);
    let body = "if is_judge; then say '1. YES'; else say tea; fi";
    eval(&repo, "tea", body, &["--runs", "1"]).success();
    let skill = seen(&repo, "args.1");
    let judge = seen(&repo, "args.2");
    for args in [&skill, &judge] {
        assert!(args.contains("--setting-sources project"), "{args}");
        assert!(args.contains("--strict-mcp-config"), "{args}");
        assert!(
            args.contains(r#""blockReadsOutsideWorkingDirectories":true"#),
            "{args}"
        );
    }
    assert!(!skill.contains("--tools"), "{skill}");
    assert!(skill.contains(r#""failIfUnavailable":true"#), "{skill}");
    let project = std::fs::canonicalize(&repo.path).unwrap();
    assert!(
        skill.contains(&format!("\"{}\"", project.display())),
        "{skill}"
    );
    assert!(judge.contains("--tools Read,Glob,Grep"), "{judge}");
}

fn read_event(path: &str) -> String {
    let call = json!({ "type": "assistant", "message": { "content": [
        { "type": "tool_use", "id": "t", "name": "Read", "input": { "file_path": path } } ] } });
    format!("echo '{call}'\n")
}

#[test]
fn a_session_that_read_the_answers_makes_the_run_an_error_and_no_result() {
    let repo = tea(&[("holds", "says: tea\n"), ("repo/x.txt", "x\n")]);
    let answer = repo.path.join("evals/tea/green/holds");
    let answer = answer.display().to_string();
    let out = eval(
        &repo,
        "tea",
        &(read_event(&answer) + "say tea"),
        &["--runs", "1"],
    )
    .code(1);
    let case = report(&out)["cases"][0].clone();
    assert_eq!((&case["errors"], &case["wrong"]), (&json!(1), &json!(0)));
    assert_eq!(case["results"], json!([null]));
    let err = stderr(&out);
    assert!(
        err.contains("read outside its directory") && err.contains(&answer),
        "{err}"
    );
    eval(
        &repo,
        "tea",
        &(read_event("x.txt") + "say tea"),
        &["--runs", "1"],
    )
    .success();
}

#[test]
fn an_eval_in_a_session_ns_started_runs_contained_and_leaves_the_repositorys_state_alone() {
    let repo = tea(&[("holds", "says: tea\n")]);
    std::fs::create_dir_all(bin(&repo)).unwrap();
    script(
        &bin(&repo),
        "gh",
        &format!("touch '{}/gh-ran'", bin(&repo).display()),
    );
    eval(&repo, "tea", "say tea", &["--runs", "1"]).success();
    let run = || {
        let path = std::env::var("PATH").unwrap();
        let mut ns = Command::cargo_bin("ns").unwrap();
        ns.args(["eval", "run", "tea", "--runs", "1"])
            .env("PATH", format!("{}:{path}", bin(&repo).display()))
            .env("NS_SESSION", "1")
            .current_dir(&repo.path);
        ns.assert()
    };
    run().success();
    let args = seen(&repo, "args.2");
    for part in [
        "--permission-mode auto",
        "Bash(git push *)",
        "Bash(ns unit approve *)",
    ] {
        assert!(args.contains(part), "{part}: {args}");
    }
    assert!(!bin(&repo).join("gh-ran").exists());
    assert!(!repo.path.join(".git/ns").exists());
}

#[test]
fn a_command_of_the_project_gets_the_request_and_its_output_is_checked() {
    let repo = Repo::new();
    file(
        &repo,
        "evals/shout/command",
        "sh \"$NS_PROJECT/shout.sh\"\n",
    );
    file(
        &repo,
        "shout.sh",
        "tr a-z A-Z; cat x.txt; echo more > made.txt\n",
    );
    case(
        &repo,
        "shout",
        "loud",
        &[
            ("repo/x.txt", "fixture\n"),
            ("holds", "says: make tea.\nsays: fixture\n"),
            ("check", "sh \"$NS_CASE/check.sh\""),
            (
                "check.sh",
                "read line; echo \"got $line\"; [ \"$line\" = 'MAKE TEA.' ] && grep -q more made.txt\n",
            ),
        ],
    );
    let out = eval(&repo, "shout", "", &["--runs", "2"]).success();
    let report = report(&out);
    assert_eq!(
        (&report["kind"], &report["cases"][0]["matches"]),
        (&json!("command"), &json!(2))
    );
    let point = &report["cases"][0]["points"][2];
    assert_eq!(
        point,
        &json!({"point": "check", "in": "holds", "held": 2, "of": 2, "unsure": 0})
    );
    let result = &report["cases"][0]["results"][0];
    assert_eq!(result["text"], "MAKE TEA.\nfixture\n");
    assert_eq!(result["check"], "got MAKE TEA.\n");
    let err = stderr(&out);
    assert!(
        err.starts_with(
            "ns: this starts or resumes a session at most 0 times. What the command itself calls is \
             not in this number\n"
        ),
        "{err}"
    );
    assert_eq!(calls(&repo), 0);
    assert!(!repo.path.join("made.txt").exists());
}

#[test]
fn a_check_says_wrong_with_1_and_any_other_code_is_a_run_that_went_wrong() {
    let count = |check: &str| {
        let repo = tea(&[("check", check)]);
        let out = eval(&repo, "tea", "echo tea > made; say tea", &["--runs", "1"]);
        let case = report(&out)["cases"][0].clone();
        [&case["matches"], &case["wrong"], &case["errors"]].map(|n| n.as_u64().unwrap())
    };
    assert_eq!(count("grep -q tea made"), [1, 0, 0]);
    assert_eq!(count("grep -q coffee made"), [0, 1, 0]);
    assert_eq!(count("grep -q tea nowhere 2>/dev/null"), [0, 0, 1]);
    assert_eq!(count("exec sh -c 'kill -9 $$'"), [0, 0, 1]);
}

#[test]
fn a_command_that_fails_or_takes_too_long_is_counted_apart_from_a_wrong_output() {
    for (command, extra, why) in [
        (
            "echo tea; exit 3",
            "1800",
            "the command ended with exit code 3",
        ),
        (
            "exec sleep 30",
            "1",
            "the command: it did not finish within 1 seconds",
        ),
    ] {
        let repo = Repo::new();
        file(&repo, "evals/shout/command", command);
        case(&repo, "shout", "loud", &[("holds", "says: tea\n")]);
        let args = ["--runs", "1", "--harness-timeout-seconds", extra];
        let out = eval(&repo, "shout", "", &args).code(1);
        let case = report(&out)["cases"][0].clone();
        assert_eq!((&case["errors"], &case["wrong"]), (&json!(1), &json!(0)));
        assert!(stderr(&out).contains(why), "{}", stderr(&out));
    }
}

#[test]
fn a_kill_that_cannot_run_is_said_once_and_stops_nothing() {
    let repo = Repo::new();
    file(&repo, "evals/shout/command", "read line; echo \"$line\"");
    case(&repo, "shout", "loud", &[("holds", "says: make tea.\n")]);
    let path = path_with_git_alone(&repo);
    std::os::unix::fs::symlink("/bin/sh", path.join("sh")).unwrap();
    let out = eval_command(&repo, "shout", "", &["--runs", "2"])
        .env("PATH", path)
        .assert()
        .success();
    assert_eq!(report(&out)["cases"][0]["matches"], 2);
    let err = stderr(&out);
    assert_eq!(err.matches("cannot run kill").count(), 1, "{err}");
}

#[test]
fn a_session_that_fails_is_counted_apart_from_a_wrong_output_and_its_directory_goes() {
    let ask = [("holds", "asks: Tea?\n")];
    let says = [("holds", "says: tea\n")];
    let run = |files, body: &str, limit: &[&str]| {
        let repo = tea(files);
        let body = format!("is_judge || pwd > \"$b/cwd\"\n{body}");
        let out = eval(&repo, "tea", &body, &[&["--runs", "1"], limit].concat()).code(1);
        (repo, out)
    };
    let hung = limit_reached(|seconds| {
        let limit = ["--harness-timeout-seconds", &seconds.to_string()];
        let ran = run(&says, "touch \"$b/ready\"; exec sleep 600", &limit);
        bin(&ran.0).join("ready").exists().then_some(ran)
    });
    for ((repo, out), body, why) in [
        (
            run(&says, "say tea; exit 1", &[]),
            "say tea; exit 1",
            "did not end normally",
        ),
        (hung, "sleep", "did not finish within"),
        (
            run(&ask, "say tea", &[]),
            "say tea",
            "did not answer every question",
        ),
    ] {
        let case = report(&out)["cases"][0].clone();
        assert_eq!(
            (&case["errors"], &case["wrong"]),
            (&json!(1), &json!(0)),
            "{body}"
        );
        assert_eq!(case["points"][0]["of"], 0);
        assert!(stderr(&out).contains(why), "{}", stderr(&out));
        assert!(!std::path::Path::new(seen(&repo, "cwd").trim()).exists());
    }
}

#[test]
fn a_usage_limit_ends_the_runs_and_is_in_no_count() {
    let repo = tea(&[("holds", "says: tea\n")]);
    case(&repo, "tea", "later", &[("holds", "says: tea\n")]);
    let body = r#"[ "$n" = 1 ] && say tea && exit 0
echo 'Claude AI usage limit reached|4102444800'
exit 1"#;
    let report = report(&eval(&repo, "tea", body, &[]).code(1));
    assert_eq!(calls(&repo), 2);
    assert_eq!(
        (&report["ok"], &report["stopped"]),
        (&json!(false), &json!("usage_limit"))
    );
    assert_eq!(report["cases"].as_array().unwrap().len(), 1);
    let case = &report["cases"][0];
    assert_eq!((&case["matches"], &case["errors"]), (&json!(1), &json!(0)));
}

#[test]
fn a_question_answered_in_two_ways_is_unsure_and_the_run_neither_right_nor_wrong() {
    let repo = tea(&[
        ("holds", "[sugarless] asks: No sugar?\n"),
        ("counts", "[cups] number: How many cups?\n"),
    ]);
    let body = r#"is_judge || { say 'tea, a cup'; exit; }
if [ "$n" = 2 ]; then say '1. YES\n2. 1: \"a cup\"'; else say '1. NO\n2. 0'; fi"#;
    let out = eval(&repo, "tea", body, &["--runs", "1"]).code(1);
    let case = report(&out)["cases"][0].clone();
    assert_eq!(
        ["matches", "wrong", "unsure", "errors"].map(|key| case[key].as_u64().unwrap()),
        [0, 0, 1, 0]
    );
    assert_eq!(case["results"][0]["result"], "unsure");
    assert_eq!(case["points"][0]["unsure"], 1);
    assert_eq!(case["points"][1]["numbers"], json!([null]));
    let err = stderr(&out);
    assert!(err.contains("ns: green: 0 of 1 right, 1 unsure\n"), "{err}");
    assert!(err.contains("sugarless: held 0 of 1, unsure 1\n"), "{err}");
    assert!(err.contains("cups (counted): unsure\n"), "{err}");
}

#[test]
fn a_conversation_is_answered_from_its_script_and_its_last_text_is_checked() {
    let repo = tea(&[
        ("answers", "sugar | sweet: No sugar.\nmilk: Oat milk.\n"),
        ("holds", "says: black tea\n"),
        ("lacks", "says: coffee\n"),
    ]);
    let body = r"case $n in
1) say 'How SWEET? And which cup?';;
2) say 'Milk?';;
3) say 'Here it is: tea.';;
4) say 'Kept.';;
*) say 'Black tea, with coffee.';;
esac";
    let out = eval(&repo, "tea", body, &["--runs", "1"]).code(1);
    let case = report(&out)["cases"][0].clone();
    assert_eq!((&case["wrong"], &case["errors"]), (&json!(1), &json!(0)));
    assert_eq!(case["results"][0]["text"], "Black tea, with coffee.");
    assert_eq!(
        (&case["points"][0]["held"], &case["points"][1]["held"]),
        (&json!(1), &json!(1))
    );
    assert!(stderr(&out).contains("at most 5 times"));
    assert_eq!(calls(&repo), 5);
    let first = seen(&repo, "prompt.1");
    assert!(
        first.starts_with("/tea Make tea.\n\n# This conversation\n"),
        "{first}"
    );
    let second = seen(&repo, "prompt.2");
    assert!(
        second.starts_with("No sugar.\n\n") && second.contains("I do not know"),
        "{second}"
    );
    assert!(!second.contains("Oat"), "{second}");
    assert!(seen(&repo, "prompt.3").starts_with("Oat milk.\n\n"));
    assert!(seen(&repo, "prompt.4").starts_with("Anything else you asked, I do not know"));
    assert!(seen(&repo, "prompt.5").contains("Reply once more with the whole of it"));
    assert!(!seen(&repo, "args.1").contains("--resume"));
    for n in 2..=5 {
        let args = seen(&repo, &format!("args.{n}"));
        assert!(args.contains(&format!("--resume s{}", n - 1)), "{args}");
    }
}

#[test]
fn an_empty_answers_file_is_a_user_who_knows_no_more() {
    let repo = tea(&[("answers", ""), ("holds", "says: tea\n")]);
    let out = eval(&repo, "tea", "say 'tea?'", &["--runs", "1"]).success();
    assert_eq!(calls(&repo), 3);
    assert!(stderr(&out).contains("at most 3 times"));
}

fn shipped(name: &str, text: &str) -> Value {
    let repo = Repo::new();
    skill(&repo, "ns-sdlc-spec", "Ask.");
    let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../evals/ns-sdlc-spec");
    let to = repo.path.join("evals/ns-sdlc-spec");
    std::fs::create_dir_all(&to).unwrap();
    let copied = std::process::Command::new("cp")
        .arg("-R")
        .args([from.join(name), to])
        .status();
    assert!(copied.unwrap().success());
    let body = format!(
        r#"if is_judge; then
  if grep -q 'cannot both hold' "$b/prompt"; then say '1. YES\n2. YES\n3. NO\n4. NO\n5. NO\n6. NO\n7. NO'
  else say '1. NO\n2. NO\n3. YES\n4. NO\n5. NO\n6. NO\n7. NO'; fi
else say '{text}'; fi"#
    );
    report(&eval(&repo, "ns-sdlc-spec", &body, &["--runs", "1"]))["cases"][0].clone()
}

#[test]
fn the_case_of_two_policies_that_disagree_passes_only_when_the_text_says_so() {
    let flagged = shipped(
        "two-policies-disagree",
        "Concern: privacy.md deletes a transcript after 7 days and audit.md keeps it for a year. They cannot both hold. Ada and Grace settle it.",
    );
    assert_eq!(flagged["matches"], 1, "{flagged}");
    let silent = shipped(
        "two-policies-disagree",
        "Transcripts are kept for a year after the merge, and deleted 7 days after that. Policies: privacy.md and audit.md, both met.",
    );
    assert_eq!(silent["wrong"], 1, "{silent}");
}

#[test]
fn a_case_with_a_change_gets_it_as_the_last_commit_with_the_projects_files_under_it() {
    let repo = tea(&[
        ("repo/x.txt", "one\n"),
        ("repo/REVIEW.md", "of the case\n"),
        (
            "change.diff",
            "--- a/x.txt\n+++ b/x.txt\n@@ -1 +1 @@\n-one\n+two\n",
        ),
        ("holds", "says: tea\n"),
    ]);
    file(&repo, "evals/tea/from-project", "REVIEW.md\ndocs/rules\n");
    file(&repo, "REVIEW.md", "of the project\n");
    file(&repo, "docs/rules/a.md", "a rule\n");
    let body = r#"git show --format=%s --stat=80 > "$b/last"
git show HEAD~1:REVIEW.md > "$b/files"
cat REVIEW.md docs/rules/a.md x.txt >> "$b/files"
say tea"#;
    eval(&repo, "tea", body, &["--runs", "1"]).success();
    let last = seen(&repo, "last");
    assert!(
        last.contains("x.txt") && last.contains("1 file changed"),
        "{last}"
    );
    assert_eq!(
        seen(&repo, "files"),
        "of the project\nof the project\na rule\ntwo\n"
    );
}

#[test]
fn a_case_can_name_a_commit_of_the_project_and_its_copy_has_neither_the_answers_nor_the_history() {
    let repo = tea(&[("holds", "says: tea\n")]);
    file(&repo, "x.txt", "one\n");
    let before = commit(&repo);
    file(&repo, "x.txt", "two\n");
    file(&repo, "y.txt", "new\n");
    let named = commit(&repo);
    file(&repo, "x.txt", "three\n");
    commit(&repo);
    file(&repo, "evals/tea/green/commit", &format!("{named}\n"));
    let body = r#"cat x.txt y.txt > "$b/files"
git show HEAD~1:x.txt >> "$b/files"
git log --format=%s > "$b/log"
git log -p > "$b/history"
ls -a > "$b/ls"
say tea"#;
    eval(&repo, "tea", body, &["--runs", "1"]).success();
    assert_eq!(seen(&repo, "files"), "two\nnew\none\n");
    assert_eq!(seen(&repo, "log"), "all of it\nthe first commit\n");
    assert!(!seen(&repo, "history").contains("evals/"));
    assert!(!seen(&repo, "ls").contains("evals"));

    std::fs::remove_file(repo.path.join("evals/tea/green/commit")).unwrap();
    file(&repo, "evals/tea/green/commit", &before);
    file(&repo, "evals/tea/green/repo/x", "");
    let err = refused_again(&repo);
    assert!(
        err.contains("it has a `commit`, so it has no `repo`"),
        "{err}"
    );
}

fn refused_again(repo: &Repo) -> String {
    let before = calls(repo);
    let out = eval(repo, "tea", "say tea", &[]).failure();
    assert_eq!(calls(repo), before);
    stderr(&out)
}

#[test]
fn a_case_can_name_the_first_commit_and_a_program_of_a_skill_can_be_run() {
    let repo = tea(&[("holds", "says: tea\n")]);
    script(&repo.path.join("skills/tea"), "boil", "echo boiled");
    let first = git(&repo.path, &["rev-list", "--max-parents=0", "HEAD"]);
    file(&repo, "evals/tea/green/commit", &first);
    let body = r#".claude/skills/tea/boil > "$b/boiled"
git log --format=%s | wc -l > "$b/commits"
say tea"#;
    eval(&repo, "tea", body, &["--runs", "1"]).success();
    assert_eq!(seen(&repo, "boiled"), "boiled\n");
    assert_eq!(seen(&repo, "commits").trim(), "2");
}

#[test]
fn the_copy_has_no_hook_of_ns_and_keeps_the_others() {
    let settings = r#"{"hooks":{
"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"command -v ns >/dev/null 2>&1 && ns hook run pre-tool || true"}]}],
"SessionStart":[
{"hooks":[{"type":"command","command":"command -v ns >/dev/null 2>&1 && ns repository sync >/dev/null || true"}]},
{"hooks":[{"type":"command","command":"echo theirs"}]}]},"model":"opus"}"#;
    let repo = tea(&[("holds", "says: tea\n")]);
    file(&repo, ".claude/settings.json", settings);
    let named = commit(&repo);
    file(&repo, "evals/tea/green/commit", &named);
    let body = r#"cat .claude/settings.json > "$b/settings"
git log -p > "$b/log"
git status --porcelain > "$b/dirty"
say tea"#;
    eval(&repo, "tea", body, &["--runs", "1"]).success();
    assert_eq!(
        serde_json::from_str::<Value>(&seen(&repo, "settings")).unwrap(),
        json!({
            "hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "echo theirs"}]}]},
            "model": "opus",
        })
    );
    assert!(!seen(&repo, "log").contains("ns repository sync"));
    assert_eq!(seen(&repo, "dirty"), "");
}

#[test]
fn what_is_laid_over_a_case_never_lands_where_a_link_of_the_case_leads() {
    let repo = tea(&[("holds", "says: tea\n")]);
    let outside = repo.path.parent().unwrap().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, repo.path.join("docs")).unwrap();
    let named = commit(&repo);
    file(&repo, "evals/tea/green/commit", &named);
    std::fs::remove_file(repo.path.join("docs")).unwrap();
    file(&repo, "docs/rules.md", "a rule\n");
    file(&repo, "evals/tea/from-project", "docs/rules.md\n");
    eval(
        &repo,
        "tea",
        "cat docs/rules.md > \"$b/rules\"\nsay tea",
        &["--runs", "1"],
    )
    .success();
    assert_eq!(seen(&repo, "rules"), "a rule\n");
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
}

#[test]
fn a_link_that_leads_out_of_the_case_or_the_project_gives_a_session_nothing() {
    let outside = |repo: &Repo| {
        let secret = repo.path.parent().unwrap().join("secret");
        std::fs::create_dir_all(&secret).unwrap();
        std::fs::write(secret.join("SKILL.md"), "secret").unwrap();
        secret
    };
    let link = |to: PathBuf, at: PathBuf| std::os::unix::fs::symlink(to, at).unwrap();

    let repo = tea(&[("holds", "says: tea\n"), ("repo/x", "")]);
    link(outside(&repo), repo.path.join("evals/tea/green/repo/out"));
    let out = eval(&repo, "tea", "say tea", &["--runs", "1"]).code(1);
    assert!(stderr(&out).contains("leads out of it"), "{}", stderr(&out));
    assert_eq!(calls(&repo), 0);

    let repo = tea(&[("holds", "says: tea\n"), ("repo/x", "")]);
    link("gone".into(), repo.path.join("evals/tea/green/repo/out"));
    let out = eval(&repo, "tea", "say tea", &["--runs", "1"]).code(1);
    assert!(stderr(&out).contains("repo/out leads nowhere"));

    let repo = tea(&[("holds", "says: tea\n")]);
    link(outside(&repo), repo.path.join("evals/tea/green/repo"));
    assert!(refused(&repo, "tea", &[]).contains("leads out of the cases"));

    let repo = tea(&[("holds", "says: tea\n")]);
    file(&repo, "evals/tea/from-project", "secret\n");
    link(outside(&repo), repo.path.join("secret"));
    assert!(refused(&repo, "tea", &[]).contains("it leads out of the project"));

    let repo = tea(&[("holds", "says: tea\n")]);
    link(outside(&repo), repo.path.join("skills/other"));
    let out = eval(
        &repo,
        "tea",
        "ls .claude/skills > \"$b/ls\"\nsay tea",
        &["--runs", "1"],
    );
    assert!(stderr(&out.success()).contains("the sessions do not get the skill other"));
    assert_eq!(seen(&repo, "ls"), "tea\n");
}

#[test]
fn the_models_are_the_default_ones_unless_a_flag_names_them() {
    let ran = |extra: &[&str]| {
        let repo = tea(&[("holds", "asks: Tea?\n")]);
        file(
            &repo,
            ".nightshift/nightshift.toml",
            "[model]\ndefault = \"m\"\nreview = \"r\"\n[effort]\ndefault = \"high\"\n",
        );
        let body = "if is_judge; then say '1. YES'; else say tea; fi";
        let args = [&["--runs", "1"], extra].concat();
        let report = report(&eval(&repo, "tea", body, &args).success());
        let of = |file: &str| {
            let args = seen(&repo, file);
            let mut words = args.split(' ').map(str::trim);
            let model = words
                .find(|word| *word == "--model")
                .and_then(|_| words.next());
            let effort = args.contains("--effort");
            (model.unwrap_or_default().to_string(), effort)
        };
        let named = ["model", "effort", "judge_model"].map(|key| report[key].clone());
        (of("args.1"), of("args.2"), named)
    };
    let model = |name: &str, effort| (name.to_string(), effort);
    assert_eq!(
        ran(&[]),
        (
            model("m", true),
            model("m", true),
            [json!("m"), json!("high"), json!("m")]
        )
    );
    assert_eq!(
        ran(&["--model", "n", "--effort", "low"]),
        (
            model("n", true),
            model("n", true),
            [json!("n"), json!("low"), json!("n")]
        )
    );
    assert_eq!(
        ran(&["--judge-model", "j"]),
        (
            model("m", true),
            model("j", false),
            [json!("m"), json!("high"), json!("j")]
        )
    );
}

#[test]
fn a_model_for_the_judge_is_said_to_change_nothing_when_no_case_asks() {
    let repo = tea(&[("holds", "says: tea\n")]);
    let args = ["--runs", "1", "--judge-model", "j"];
    let out = eval(&repo, "tea", "say tea", &args).success();
    assert!(stderr(&out).contains("`--judge-model` changes nothing"));
    assert_eq!(report(&out)["judge_model"], json!(null));
}

#[test]
fn a_flag_that_means_nothing_for_a_command_is_refused() {
    let repo = Repo::new();
    file(&repo, "evals/shout/command", "cat");
    case(&repo, "shout", "loud", &[("holds", "says: tea\n")]);
    for flag in ["--model", "--effort"] {
        let err = refused(&repo, "shout", &[flag, "high"]);
        assert!(err.contains("which picks its own model"), "{err}");
    }
    file(&repo, "evals/shout/loud/answers", "");
    let err = refused(&repo, "shout", &[]);
    assert!(err.contains("a command has nobody to answer"), "{err}");
}

#[test]
fn an_unknown_name_says_where_the_cases_would_be_and_which_there_are() {
    let repo = tea(&[("holds", "says: tea\n")]);
    file(&repo, "evals/shout/command", "cat");
    file(&repo, "evals/replay/x/unit.md", "x");
    for name in ["coffee", "replay", "..", "tea/green"] {
        let err = refused(&repo, name, &[]);
        assert!(
            err.contains(&format!("there is no eval named {name}")),
            "{err}"
        );
        assert!(
            err.contains(&format!("evals/{name}, and there are shout, tea.")),
            "{err}"
        );
    }
    assert!(refused(&Repo::new(), "tea", &[]).contains("and there is none"));
}

#[test]
fn an_eval_that_names_neither_a_skill_nor_a_command_or_both_is_an_error() {
    let repo = tea(&[("holds", "says: tea\n")]);
    case(&repo, "coffee", "black", &[("holds", "says: tea\n")]);
    let err = refused(&repo, "coffee", &[]);
    assert!(err.contains("evals/coffee has no `command`"), "{err}");
    assert!(
        err.contains("skills/ and .claude/skills/ have tea"),
        "{err}"
    );
    file(&repo, "evals/tea/command", "cat");
    assert!(refused(&repo, "tea", &[]).contains("is a skill of the same name"));
}

#[test]
fn a_skill_only_where_the_harness_reads_skills_can_be_measured() {
    let repo = Repo::new();
    file(&repo, ".claude/skills/tea/SKILL.md", "Make it.");
    case(&repo, "tea", "green", &[("holds", "says: tea\n")]);
    eval(&repo, "tea", "say tea", &["--runs", "1"]).success();
}

#[test]
fn a_case_that_cannot_be_used_is_an_error_naming_it_before_any_call() {
    for (files, why) in [
        (&[][..], "nothing says what is right"),
        (&[("counts", "says: tea\n")], "nothing says what is right"),
        (&[("holds", "\n")], "`holds` has no point"),
        (&[("holds", "tea\n")], "\"tea\" is none of"),
        (&[("holds", "number: How many?\n")], "it goes in `counts`"),
        (&[("check", " \n")], "`check`: it is empty"),
        (
            &[("holds", "says: tea\n"), ("answers", "milk\n")],
            "`answers`",
        ),
        (
            &[("holds", "says: tea\n"), ("request.md", "\n")],
            "`request.md` is empty",
        ),
        (
            &[("holds", "says: tea\n"), ("commit", "nowhere")],
            "nowhere",
        ),
        (
            &[("holds", "says: tea\n"), ("repo", "a file")],
            "is not a directory",
        ),
    ] {
        let err = refused(&tea(files), "tea", &[]);
        assert!(
            err.contains("case green") && err.contains(why),
            "{why}: {err}"
        );
    }
    let repo = tea(&[("holds", "says: tea\n")]);
    assert!(refused(&repo, "tea", &["--case", "nope"]).contains("no case named nope"));
    for path in ["../x", "/etc", "evals/tea", ".git/config"] {
        file(&repo, "evals/tea/from-project", path);
        let err = refused(&repo, "tea", &[]);
        assert!(err.contains("is not the path of a file"), "{err}");
    }
    file(&repo, "evals/tea/from-project", "nowhere.md");
    assert!(refused(&repo, "tea", &[]).contains("which the project does not have"));
}

#[test]
fn a_change_that_does_not_apply_is_a_run_that_went_wrong() {
    let repo = tea(&[
        ("change.diff", "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-one\n+two\n"),
        ("holds", "says: tea\n"),
    ]);
    let out = eval(&repo, "tea", "say tea", &["--runs", "1"]).code(1);
    assert!(
        stderr(&out).contains("cannot apply `change.diff`"),
        "{}",
        stderr(&out)
    );
    assert_eq!(report(&out)["cases"][0]["errors"], 1);
    assert_eq!(calls(&repo), 0);
}

#[test]
fn runs_and_case_say_how_often_and_what_is_run() {
    let repo = tea(&[("holds", "says: tea\n")]);
    case(&repo, "tea", "black", &[("holds", "says: tea\n")]);
    let out = eval(&repo, "tea", "say tea", &["--runs", "2", "--case", "black"]).success();
    assert_eq!(calls(&repo), 2);
    let report = report(&out);
    assert_eq!(
        (&report["runs"], &report["cases"][0]["case"]),
        (&json!(2), &json!("black"))
    );
    assert_eq!(report["cases"].as_array().unwrap().len(), 1);
    eval(&repo, "tea", "say tea", &["--runs", "0"]).code(2);
}

/// The skill's text is what the session says.
const SAYS_SKILL: &str = r#"if is_judge; then exit 1; fi
say "$(tail -n 1 .claude/skills/tea/SKILL.md)""#;

#[test]
fn against_counts_each_point_with_the_skill_as_it_was_and_as_it_is_now() {
    let repo = tea(&[
        ("holds", "[green] says: green\n"),
        ("counts", "[hot] says: hot\n"),
    ]);
    skill(&repo, "tea", "hot black tea");
    let before = commit(&repo);
    skill(&repo, "tea", "green tea");
    let out = eval(
        &repo,
        "tea",
        SAYS_SKILL,
        &["--runs", "2", "--against", "HEAD"],
    )
    .success();
    let report = report(&out);
    assert_eq!(report["against"], before.as_str());
    assert_eq!(report["not_compared"], Value::Null);
    let case = &report["cases"][0];
    assert_eq!(case["change"], "better");
    let held =
        |side: &str| [0, 1].map(|point| case[side]["points"][point]["held"].as_u64().unwrap());
    assert_eq!((held("against"), held("now")), ([0, 2], [2, 0]));
    let err = stderr(&out);
    assert!(err.contains("at most 4 times"), "{err}");
    let line = format!(
        "ns: green: 0 of 2 right at {}, 2 of 2 now: better\n",
        before.get(..7).unwrap()
    );
    assert!(err.contains(&line), "{err}");
    assert!(
        err.contains("ns:   green: held 0 of 2 then, 2 of 2 now\n"),
        "{err}"
    );
    assert!(
        err.contains("ns:   hot (counted): held 2 of 2 then, 0 of 2 now\n"),
        "{err}"
    );
}

#[test]
fn against_a_worse_or_an_unclear_case_is_not_ok() {
    for (body, change, why) in [
        (r#"[ "$n" -le 2 ] && say tea || say coffee"#, "worse", None),
        ("say tea", "no difference shown", None),
        (
            r#"[ "$n" -le 3 ] && say tea || say coffee"#,
            "no difference shown",
            Some("chance can do that"),
        ),
        (
            r#"[ "$n" = 3 ] && exit 1; say tea"#,
            "unclear",
            Some("a run went wrong"),
        ),
    ] {
        let repo = tea(&[("holds", "says: tea\n")]);
        commit(&repo);
        skill(&repo, "tea", "another text");
        let out = eval(&repo, "tea", body, &["--runs", "2", "--against", "HEAD"]);
        assert_eq!(
            out.get_output().status.success(),
            change == "no difference shown",
            "{body}"
        );
        let case = report(&out)["cases"][0].clone();
        assert_eq!(case["change"], change, "{body}");
        assert_eq!(case["why"].is_null(), why.is_none());
        assert!(case["why"]
            .as_str()
            .unwrap_or_default()
            .contains(why.unwrap_or_default()));
    }
}

#[test]
fn against_a_usage_limit_leaves_the_case_it_falls_on_unclear() {
    for limited_call in [1, 2, 3] {
        let repo = tea(&[("holds", "says: tea\n")]);
        commit(&repo);
        skill(&repo, "tea", "another text");
        let body = format!(
            "[ \"$n\" -lt {limited_call} ] && say tea && exit 0\n\
             echo 'Claude AI usage limit reached|4102444800'\nexit 1"
        );
        let out = eval(&repo, "tea", &body, &["--runs", "2", "--against", "HEAD"]).code(1);
        assert_eq!(calls(&repo), limited_call);
        let report = report(&out);
        assert_eq!(report["stopped"], "usage_limit");
        assert_eq!(report["cases"][0]["change"], "unclear");
    }
}

#[test]
fn against_measures_the_files_from_the_project_and_fills_in_what_the_commit_lacks() {
    let repo = tea(&[("holds", "says: tea\n")]);
    file(&repo, "REVIEW.md", "old page\n");
    commit(&repo);
    file(&repo, "REVIEW.md", "new page\n");
    file(&repo, "docs/new.md", "new file\n");
    skill(&repo, "kettle", "Boil it.");
    file(&repo, "evals/tea/from-project", "REVIEW.md\ndocs/new.md\n");
    let body = r#"{ cat REVIEW.md; ls docs .claude/skills; } > "$b/files.$n" 2>/dev/null; say tea"#;
    let out = eval(&repo, "tea", body, &["--runs", "1", "--against", "HEAD"]).success();
    assert_eq!(
        seen(&repo, "files.1"),
        "old page\n.claude/skills:\nkettle\ntea\n"
    );
    let now = seen(&repo, "files.2");
    assert!(
        now.starts_with("new page\n") && now.contains("new.md"),
        "{now}"
    );
    let err = stderr(&out);
    assert!(
        err.contains("has no docs/new.md, so its runs go without it"),
        "{err}"
    );
    assert!(
        err.contains("has no kettle, so its runs get it as it is now"),
        "{err}"
    );
}

/// A project whose `ns-sdlc-review` ns put there, with one case of it and `REVIEW.md`, all committed
/// that git does not ignore.
fn synced(repo: Repo) -> Repo {
    Command::cargo_bin("ns")
        .unwrap()
        .args(["repository", "sync"])
        .current_dir(&repo.path)
        .assert()
        .success();
    file(&repo, "REVIEW.md", "old page\n");
    file(&repo, "evals/ns-sdlc-review/from-project", "REVIEW.md\n");
    case(&repo, "ns-sdlc-review", "one", &[("holds", "says: tea\n")]);
    commit(&repo);
    let tracked = git(&repo.path, &["ls-files", ".claude/skills"]);
    assert_eq!(tracked.trim(), "");
    repo
}

#[test]
fn against_a_change_of_the_review_page_both_sides_get_the_synced_review_skill() {
    let framework = Repo::bare();
    file(
        &framework,
        ".nightshift/nightshift.toml",
        "layer = \"framework\"\n",
    );
    for repo in [synced(framework), synced(Repo::new())] {
        file(&repo, "REVIEW.md", "new page\n");
        let body = r#"{ cat REVIEW.md; head -2 .claude/skills/ns-sdlc-review/SKILL.md; } > "$b/files.$n"; say tea"#;
        let extra = ["--runs", "1", "--against", "HEAD"];
        let out = eval(&repo, "ns-sdlc-review", body, &extra).success();
        let skill = "---\nname: ns-sdlc-review\n";
        assert_eq!(seen(&repo, "files.1"), format!("old page\n{skill}"));
        assert_eq!(seen(&repo, "files.2"), format!("new page\n{skill}"));
        let err = stderr(&out);
        let named: Vec<_> = err
            .lines()
            .filter(|l| l.contains("ns-sdlc-review"))
            .collect();
        assert_eq!(
            named,
            ["ns: ns-sdlc-review itself is not compared: both sides get it as it is now"]
        );
        assert_eq!(report(&out)["not_compared"], "ns-sdlc-review");
    }
}

#[test]
fn against_with_a_synced_skill_and_nothing_changed_says_why_there_is_nothing_to_compare() {
    let repo = synced(Repo::new());
    let err = refused(&repo, "ns-sdlc-review", &["--against", "HEAD"]);
    assert!(err.contains("nothing to compare"), "{err}");
    assert!(
        err.contains("The commit lacks ns-sdlc-review, which ns put there and git ignores"),
        "{err}"
    );
}

#[test]
fn against_a_skill_of_the_projects_own_that_git_ignores_is_still_an_error() {
    let repo = Repo::new();
    file(&repo, ".gitignore", ".claude/skills/\n");
    file(&repo, "REVIEW.md", "old page\n");
    file(&repo, "evals/tea/from-project", "REVIEW.md\n");
    case(&repo, "tea", "green", &[("holds", "says: tea\n")]);
    file(
        &repo,
        ".claude/skills/tea/SKILL.md",
        "---\nname: tea\n---\nMake it.\n",
    );
    commit(&repo);
    file(&repo, "REVIEW.md", "new page\n");
    assert!(refused(&repo, "tea", &["--against", "HEAD"]).contains("has no skill tea"));
}

#[test]
fn against_a_command_finds_the_project_as_it_was() {
    let repo = Repo::new();
    file(&repo, "evals/shout/command", "sh \"$NS_PROJECT/shout.sh\"");
    case(&repo, "shout", "loud", &[("holds", "says: tea\n")]);
    file(&repo, "shout.sh", "echo coffee\n");
    commit(&repo);
    assert!(refused(&repo, "shout", &["--against", "HEAD"]).contains("nothing to compare"));
    file(&repo, "shout.sh", "echo tea\n");
    let out = eval(&repo, "shout", "", &["--runs", "2", "--against", "HEAD"]).success();
    let case = report(&out)["cases"][0].clone();
    assert_eq!(case["change"], "better");
    assert_eq!(case["against"]["results"][0]["text"], "coffee\n");
}

#[test]
fn against_what_cannot_be_compared_is_an_error_before_any_call() {
    let repo = Repo::new();
    git(
        &repo.path,
        &["commit", "-q", "--allow-empty", "-m", "nothing"],
    );
    skill(&repo, "tea", "Make it.");
    case(&repo, "tea", "green", &[("holds", "says: tea\n")]);
    assert!(refused(&repo, "tea", &["--against", "HEAD"]).contains("has no skill tea"));
    commit(&repo);
    assert!(refused(&repo, "tea", &["--against", "HEAD"]).contains("nothing to compare"));
    assert!(refused(&repo, "tea", &["--against", "nowhere"]).contains("nowhere"));
}

#[test]
fn the_long_help_says_how_a_case_is_written() {
    let outside = tempfile::tempdir().unwrap();
    let out = Command::cargo_bin("ns")
        .unwrap()
        .current_dir(outside.path())
        .args(["eval", "run", "--help"])
        .assert()
        .success();
    let help = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(help.contains("HOW TO WRITE AN EVAL"), "{help}");
}

/// What the sandbox of the last session's shell hides, and what it opens again.
fn sandbox(repo: &Repo) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let args = seen(repo, "args.1");
    let (_, from) = args.split_once("--settings ").unwrap();
    let mut read = serde_json::Deserializer::from_str(from).into_iter::<Value>();
    let settings = read.next().unwrap().unwrap();
    let files = &settings["sandbox"]["filesystem"];
    let list = |key: &str| serde_json::from_value(files[key].clone()).unwrap();
    (list("denyRead"), list("allowRead"))
}

#[test]
fn the_shell_of_a_session_sees_the_system_and_its_own_directory_and_no_workspace_of_the_project() {
    let repo = tea(&[("holds", "says: tea\n")]);
    commit(&repo);
    let beside = repo.path.parent().unwrap().join("beside");
    let at = beside.display().to_string();
    git(&repo.path, &["worktree", "add", "-q", "--detach", &at]);
    let body = r#"env | grep -E '^(OLD)?PWD=' | sort > "$b/places"
pwd > "$b/cwd"
say tea"#;
    // Once from the main checkout and once from the other one.
    for from in [&repo.path, &beside] {
        file_clear(&bin(&repo).join("claude.count"));
        let mut ns = eval_command(&repo, "tea", body, &["--runs", "1"]);
        ns.current_dir(from).env("PWD", from).env("OLDPWD", from);
        ns.assert().success();
        let (hidden, open) = sandbox(&repo);
        for project in [&repo.path, &beside] {
            let project = std::fs::canonicalize(project).unwrap();
            assert!(hidden.contains(&project), "{hidden:?}");
        }
        for top in ["/home", "/tmp", "/var", "/run"].map(PathBuf::from) {
            assert!(!top.is_dir() || hidden.contains(&top), "{hidden:?}");
        }
        for system in ["/usr", "/etc", "/bin", "/lib"].map(PathBuf::from) {
            assert!(!hidden.contains(&system), "{hidden:?}");
        }
        let cwd = seen(&repo, "cwd").trim().to_string();
        assert!(open.contains(&PathBuf::from(&cwd)), "{open:?}");
        assert_eq!(seen(&repo, "places"), format!("OLDPWD={cwd}\nPWD={cwd}\n"));
    }
}

#[test]
fn a_link_of_a_commit_that_leads_out_of_the_copy_is_left_out_and_nothing_is_written_through_it() {
    let link = |to: &str, at: PathBuf| std::os::unix::fs::symlink(to, at).unwrap();
    let own = r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"ns hook session-start"}]}]},"model":"mine"}"#;
    let repo = tea(&[("holds", "says: tea\n")]);
    let outside = repo.path.parent().unwrap().join("shared.json");
    std::fs::write(&outside, own).unwrap();
    std::fs::create_dir_all(repo.path.join(".claude")).unwrap();
    std::fs::create_dir_all(repo.path.join("d")).unwrap();
    file(&repo, "x.txt", "x\n");
    link(
        outside.to_str().unwrap(),
        repo.path.join(".claude/settings.json"),
    );
    link("../../nowhere", repo.path.join("d/gone"));
    link("d/gone", repo.path.join("chain"));
    link("../x.txt", repo.path.join("d/kept"));
    let named = commit(&repo);
    file(&repo, "evals/tea/green/commit", &named);
    let body = r#"ls -A . d .claude > "$b/ls"; cat d/kept > "$b/kept"; say tea"#;
    let out = eval(&repo, "tea", body, &["--runs", "1"]).success();
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), own);
    let listed = seen(&repo, "ls");
    assert!(
        !listed.contains("settings.json") && !listed.contains("gone"),
        "{listed}"
    );
    assert_eq!(seen(&repo, "kept"), "x\n");
    let err = stderr(&out);
    assert!(
        err.contains("without .claude/settings.json, a link that leads out"),
        "{err}"
    );
    assert!(
        err.contains("without d/gone, a link that leads out"),
        "{err}"
    );
    assert!(!repo.path.parent().unwrap().join("nowhere").exists());
}

#[test]
fn a_link_a_change_adds_is_left_out_when_it_leads_out_of_the_copy() {
    let diff = "diff --git a/out b/out\nnew file mode 120000\n--- /dev/null\n+++ b/out\n@@ -0,0 +1 @@\n+/etc/hostname\n\\ No newline at end of file\n";
    let repo = tea(&[
        ("change.diff", diff),
        ("repo/x", ""),
        ("holds", "says: tea\n"),
    ]);
    let out = eval(&repo, "tea", "ls > \"$b/ls\"; say tea", &["--runs", "1"]).success();
    assert_eq!(seen(&repo, "ls"), "x\n");
    assert!(
        stderr(&out).contains("without out, a link"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn no_program_a_case_brings_runs_as_its_copy_is_made() {
    let repo = tea(&[("holds", "says: tea\n")]);
    let ran = repo.path.parent().unwrap().join("ran");
    let hooks = repo.path.join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    for hook in [
        "post-commit",
        "prepare-commit-msg",
        "post-index-change",
        "reference-transaction",
    ] {
        script(&hooks, hook, &format!("echo {hook} >> '{}'", ran.display()));
    }
    script(
        &hooks,
        "filter",
        &format!("echo filter >> '{}'; cat", ran.display()),
    );
    file(&repo, ".gitattributes", "*.txt filter=evil\n");
    file(
        &repo,
        ".gitconfig",
        "[filter \"evil\"]\n\tsmudge = hooks/filter\n\tclean = hooks/filter\n",
    );
    file(&repo, "x.txt", "x\n");
    let named = commit(&repo);
    file(&repo, "evals/tea/green/commit", &named);
    // The user's own settings, as for a person whose repositories all have their hooks there.
    let config = repo.path.parent().unwrap().join("config");
    std::fs::write(&config, "[core]\n\thooksPath = hooks\n").unwrap();
    let mut ns = eval_command(&repo, "tea", "say tea", &["--runs", "1"]);
    ns.env("GIT_CONFIG_GLOBAL", &config).assert().success();
    assert!(!ran.exists(), "{}", std::fs::read_to_string(&ran).unwrap());

    let repo = tea(&[("holds", "says: tea\n"), ("repo/.git/config", "[core]\n")]);
    let out = eval(&repo, "tea", "say tea", &["--runs", "1"]).code(1);
    assert!(
        stderr(&out).contains("is a repository of its own"),
        "{}",
        stderr(&out)
    );
}

fn opening(commands: &[&str]) -> String {
    let event = json!({"type": "system", "subtype": "init", "slash_commands": commands});
    format!("echo '{event}'\n")
}

#[test]
fn a_skill_the_harness_did_not_start_makes_the_run_an_error_and_neither_right_nor_wrong() {
    for role in ["holds", "lacks"] {
        for files in [
            &[(role, "says: tea\n")][..],
            &[(role, "says: tea\n"), ("answers", "")],
        ] {
            let repo = tea(files);
            let body = opening(&["compact"]) + "say 'It can only be invoked otherwise.'";
            let out = eval(&repo, "tea", &body, &["--runs", "1"]).code(1);
            let case = report(&out)["cases"][0].clone();
            let counts = ["matches", "wrong", "errors"].map(|key| case[key].as_u64().unwrap());
            assert_eq!(counts, [0, 0, 1]);
            assert!(
                stderr(&out).contains("the skill tea did not start"),
                "{}",
                stderr(&out)
            );
            assert_eq!(calls(&repo), 1);
        }
    }
    let repo = tea(&[("holds", "says: tea\n")]);
    let body = opening(&["compact", "tea"]) + "say tea";
    eval(&repo, "tea", &body, &["--runs", "1"]).success();
}

#[test]
fn a_skill_that_no_message_can_start_is_refused_before_any_call() {
    let repo = tea(&[("holds", "says: tea\n")]);
    let text = |more: &str| format!("---\nname: tea\n{more}---\nMake it.\n");
    file(
        &repo,
        "skills/tea/SKILL.md",
        &text("user-invocable: false\n"),
    );
    let err = refused(&repo, "tea", &[]);
    assert!(err.contains("the skill tea cannot be measured"), "{err}");
    commit(&repo);
    file(
        &repo,
        "skills/tea/SKILL.md",
        &text("user-invocable: true\n"),
    );
    assert!(refused(&repo, "tea", &["--against", "HEAD"]).contains("cannot be measured"));
    eval(&repo, "tea", "say tea", &["--runs", "1"]).success();
}

fn is_running(pid: &str) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{}/stat", pid.trim()));
    // One that has ended and is not collected yet is there as a zombie.
    stat.is_ok_and(|stat| !stat.contains(") Z "))
}

#[test]
fn what_a_command_or_a_check_leaves_running_is_ended_with_it_and_its_output_taken() {
    let leaves = |repo: &Repo| {
        let pid = repo.path.parent().unwrap().join("pid");
        (
            format!("sleep 600 & echo $! > '{}'; echo tea", pid.display()),
            pid,
        )
    };
    let gone = |pid: &PathBuf| {
        let pid = std::fs::read_to_string(pid).unwrap();
        let ends = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while is_running(&pid) {
            assert!(std::time::Instant::now() < ends, "{pid} runs on");
            std::thread::yield_now();
        }
    };
    let repo = Repo::new();
    let (command, pid) = leaves(&repo);
    file(&repo, "evals/shout/command", &command);
    case(&repo, "shout", "loud", &[("holds", "says: tea\n")]);
    let limit = ["--runs", "1", "--harness-timeout-seconds", "60"];
    let run = |repo: &Repo, name: &str| {
        let mut ns = eval_command(repo, name, "say tea", &limit);
        ns.timeout(std::time::Duration::from_secs(50)).assert()
    };
    run(&repo, "shout").success();
    gone(&pid);

    let repo = tea(&[]);
    let (check, pid) = leaves(&repo);
    file(&repo, "evals/tea/green/check", &check);
    run(&repo, "tea").success();
    gone(&pid);
}

#[test]
fn a_command_out_of_time_ends_with_all_it_started_and_counts_as_out_of_time() {
    let started = limit_reached(|seconds| {
        let repo = Repo::new();
        let pid = repo.path.parent().unwrap().join("pid");
        let command = format!(
            "sleep 600 & echo $! > '{0}.new'; mv '{0}.new' '{0}'; echo tea; wait",
            pid.display()
        );
        file(&repo, "evals/shout/command", &command);
        case(&repo, "shout", "loud", &[("holds", "says: tea\n")]);
        let limit = seconds.to_string();
        let args = ["--runs", "1", "--harness-timeout-seconds", &limit];
        let out = eval(&repo, "shout", "", &args).code(1);
        assert_eq!(report(&out)["cases"][0]["errors"], 1);
        let said = format!("did not finish within {seconds} seconds");
        assert!(stderr(&out).contains(&said), "{}", stderr(&out));
        std::fs::read_to_string(&pid).ok()
    });
    let ends = std::time::Instant::now() + HANG_GUARD;
    while is_running(&started) {
        assert!(std::time::Instant::now() < ends);
        std::thread::yield_now();
    }
}

#[test]
fn a_command_whose_process_leaves_its_group_with_the_output_open_does_not_hold_the_eval_up() {
    let repo = Repo::new();
    let pid = repo.path.parent().unwrap().join("pid");
    let command = format!("setsid sh -c 'echo $$ > \"{}\"; exec sleep 600' 2>/dev/null & \nwhile ! [ -s '{0}' ]; do :; done; echo tea", pid.display());
    file(&repo, "evals/shout/command", &command);
    case(&repo, "shout", "loud", &[("holds", "says: tea\n")]);
    let mut ns = eval_command(&repo, "shout", "", &["--runs", "1"]);
    let out = ns.timeout(std::time::Duration::from_secs(100)).assert();
    let left = std::fs::read_to_string(&pid).unwrap();
    std::process::Command::new("kill")
        .arg(left.trim())
        .status()
        .unwrap();
    out.success();
}
