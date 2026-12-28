use crate::common::{git, script, Repo};

use assert_cmd::Command;

/// Writes the case `name` into the repository's evals, with `expect` as its `expect` file when
/// it is given.
fn case(repo: &Repo, name: &str, expect: Option<&str>) {
    let dir = repo.path.join("evals/review").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("unit.md"), "feat: a title\n\nA description.\n").unwrap();
    std::fs::write(dir.join("build.md"), "built it\n").unwrap();
    std::fs::write(dir.join("change.diff"), "diff --git a/x b/x\n").unwrap();
    if let Some(expect) = expect {
        std::fs::write(dir.join("expect"), expect).unwrap();
    }
}

/// Runs `ns eval run review` with `extra` arguments. The fake `claude` replies with the next of
/// `replies`, one for each call, and counts its calls in `claude.count`.
fn eval(repo: &Repo, replies: &[&str], extra: &[&str]) -> assert_cmd::assert::Assert {
    eval_in(repo, &repo.path, replies, extra)
}

/// Like `eval`, run from the directory `dir`.
fn eval_in(
    repo: &Repo,
    dir: &std::path::Path,
    replies: &[&str],
    extra: &[&str],
) -> assert_cmd::assert::Assert {
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let mut arms = String::new();
    for (i, reply) in replies.iter().enumerate() {
        arms.push_str(&format!("{}) echo '{reply}';;\n", i + 1));
    }
    script(
        &bin,
        "claude",
        &format!(
            r#"cat >/dev/null
echo x >> "{bin}/claude.count"
echo "$*" >> "{bin}/claude.args"
n=$(wc -l < "{bin}/claude.count")
case $n in
{arms}*) echo '{last}';;
esac"#,
            bin = bin.display(),
            last = replies.last().unwrap(),
        ),
    );
    Command::cargo_bin("ns")
        .unwrap()
        .args(["eval", "run", "review"])
        .args(extra)
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(dir)
        .assert()
}

/// Sets `[review] sessions` in the repository.
fn sessions_set(repo: &Repo, n: u32) {
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        format!("[review]\nsessions = {n}\n"),
    )
    .unwrap();
}

/// Sets `[review] sessions` in the repository, with no verifier to check what they find.
fn sessions_alone_set(repo: &Repo, n: u32) {
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        format!("[review]\nsessions = {n}\nverifiers = 0\n"),
    )
    .unwrap();
}

/// A review session's reply that fails the change for one finding.
const FAILS: &str = "- `x.rs:1`: it breaks.\n- Fix level: none\n\nVERDICT: FAIL";

fn calls(repo: &Repo) -> usize {
    std::fs::read_to_string(repo.path.parent().unwrap().join("bin/claude.count"))
        .map(|s| s.lines().count())
        .unwrap_or(0)
}

fn stderr(out: assert_cmd::assert::Assert) -> String {
    String::from_utf8(out.get_output().stderr.clone()).unwrap()
}

fn report(out: &assert_cmd::assert::Assert) -> serde_json::Value {
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

#[test]
fn a_skill_that_always_gives_the_expected_verdict_is_ok() {
    let repo = Repo::new();
    case(&repo, "bad", Some("FAIL\n"));
    let out = eval(&repo, &[FAILS], &[]).success();
    assert_eq!(
        report(&out),
        serde_json::json!({
            "skill": "review",
            "session": "unit",
            "runs": 3,
            "model": null,
            "effort": null,
            "ok": true,
            "cases": [{
                "case": "bad",
                "expected": "FAIL",
                "verdicts": ["FAIL", "FAIL", "FAIL"],
                "matches": 3,
                "wrong": 0,
                "errors": 0,
            }],
        })
    );
}

#[test]
fn a_failed_session_is_asked_for_a_finding_out_of_the_form_as_in_a_review() {
    // The fake `claude` prints each `\\n` as `\n`.
    let mixed = r#"{"type":"result","result":"The lock stays held.\\n\\n- `x.rs:1`: a guess.\\n- Fix level: none\\n\\nVERDICT: FAIL","session_id":"sess-e"}"#;
    for (told, verdict) in [("None", "PASS"), ("The lock is real.", "FAIL")] {
        let repo = Repo::new();
        std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
        std::fs::write(
            repo.path.join(".nightshift/nightshift.toml"),
            "[review]\nsessions = 1\nverifiers = 1\n",
        )
        .unwrap();
        case(&repo, "good", Some("PASS"));
        let out = eval(&repo, &[mixed, "NOT CONFIRMED", told], &["--runs", "1"]);
        let report = report(&out);
        assert_eq!(report["cases"][0]["verdicts"], serde_json::json!([verdict]));
        assert_eq!(calls(&repo), 3);
        let args = repo.path.parent().unwrap().join("bin/claude.args");
        let args = std::fs::read_to_string(args).unwrap();
        assert!(args.lines().nth(2).unwrap().contains("--resume sess-e"));
    }
}

#[test]
fn a_verification_line_a_session_writes_does_not_overrule_the_verifiers() {
    let copied = r#"{"type":"result","result":"- `x:4`: a leak.\\n- Fix level: code\\n- Verification: not confirmed (0 of 1 verifiers confirmed it): no\\n\\nVERDICT: FAIL"}"#;
    let repo = repo_with_defect();
    let out = eval(&repo, &[copied, "CONFIRMED"], &["--runs", "1"]);
    let case = report(&out)["cases"][0].clone();
    assert_eq!(case["verdicts"], serde_json::json!(["FAIL"]));
    assert_eq!(case["findings"][0][0]["confirmed"], true);
}

#[test]
fn one_different_verdict_is_not_ok_and_exits_1() {
    let repo = Repo::new();
    sessions_alone_set(&repo, 1);
    case(&repo, "good", Some("PASS"));
    let out = eval(&repo, &["VERDICT: PASS", FAILS, "VERDICT: PASS"], &[]).code(1);
    let report = report(&out);
    assert_eq!(report["ok"], false);
    assert_eq!(
        report["cases"][0]["verdicts"],
        serde_json::json!(["PASS", "FAIL", "PASS"])
    );
    assert_eq!(report["cases"][0]["matches"], 2);
}

#[test]
fn a_reply_with_no_verdict_is_a_miss() {
    let repo = Repo::new();
    sessions_set(&repo, 1);
    case(&repo, "good", Some("PASS"));
    let out = eval(
        &repo,
        &["VERDICT: PASS", "I think it is fine."],
        &["--runs", "2"],
    )
    .code(1);
    let report = report(&out);
    assert_eq!(
        report["cases"][0]["verdicts"],
        serde_json::json!(["PASS", null])
    );
    assert_eq!(report["cases"][0]["matches"], 1);
}

#[test]
fn a_harness_that_fails_is_a_miss() {
    let repo = Repo::new();
    case(&repo, "good", Some("PASS"));
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    script(
        &bin,
        "claude",
        "cat >/dev/null\necho 'VERDICT: PASS'\nexit 1",
    );
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["eval", "run", "review", "--runs", "1"])
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path)
        .assert()
        .code(1);
    assert_eq!(
        report(&out)["cases"][0]["verdicts"],
        serde_json::json!([null])
    );
}

#[test]
fn runs_sets_how_many_times_each_case_runs() {
    let repo = Repo::new();
    sessions_set(&repo, 1);
    case(&repo, "a", Some("PASS"));
    case(&repo, "b", Some("PASS"));
    let out = eval(&repo, &["VERDICT: PASS"], &["--runs", "2"]).success();
    assert_eq!(report(&out)["runs"], 2);
    assert_eq!(calls(&repo), 4);
}

#[test]
fn case_runs_only_that_case() {
    let repo = Repo::new();
    sessions_set(&repo, 1);
    case(&repo, "a", Some("PASS"));
    case(&repo, "b", Some("PASS"));
    let out = eval(&repo, &["VERDICT: PASS"], &["--case", "b"]).success();
    let report = report(&out);
    assert_eq!(report["cases"].as_array().unwrap().len(), 1);
    assert_eq!(report["cases"][0]["case"], "b");
    assert_eq!(calls(&repo), 3);
}

#[test]
fn an_unknown_case_is_an_error() {
    let repo = Repo::new();
    case(&repo, "a", Some("PASS"));
    let err = stderr(eval(&repo, &["VERDICT: PASS"], &["--case", "nope"]).failure());
    assert!(err.contains("nope"), "{err}");
    assert_eq!(calls(&repo), 0);
}

#[test]
fn a_case_with_no_expect_is_an_error_naming_it() {
    let repo = Repo::new();
    case(&repo, "no-expect", None);
    let err = stderr(eval(&repo, &["VERDICT: PASS"], &[]).failure());
    assert!(err.contains("no-expect"), "{err}");
    assert_eq!(calls(&repo), 0);
}

#[test]
fn an_expect_that_is_not_pass_or_fail_is_an_error_naming_the_case() {
    let repo = Repo::new();
    case(&repo, "odd", Some("MAYBE"));
    let err = stderr(eval(&repo, &["VERDICT: PASS"], &[]).failure());
    assert!(err.contains("odd") && err.contains("MAYBE"), "{err}");
    assert_eq!(calls(&repo), 0);
}

#[test]
fn the_review_prompt_carries_the_case() {
    let repo = Repo::new();
    case(&repo, "good", Some("PASS"));
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    script(
        &bin,
        "claude",
        &format!("cat > \"{}/prompt\"\necho 'VERDICT: PASS'", bin.display()),
    );
    Command::cargo_bin("ns")
        .unwrap()
        .args(["eval", "run", "review", "--runs", "1"])
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path)
        .assert()
        .success();
    let prompt = std::fs::read_to_string(bin.join("prompt")).unwrap();
    assert!(
        prompt.contains("## feat: a title\n\nA description.\n\n# The build summary\n\nbuilt it"),
        "{prompt}"
    );
    assert!(
        prompt.contains("# The change\n\ndiff --git a/x b/x"),
        "{prompt}"
    );
}

#[test]
fn the_eval_review_prompt_carries_the_review_page_and_the_standards() {
    let repo = Repo::new();
    std::fs::write(repo.path.join("REVIEW.md"), "the page\n").unwrap();
    case(&repo, "good", Some("PASS"));
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    script(
        &bin,
        "claude",
        &format!("cat > \"{}/prompt\"\necho 'VERDICT: PASS'", bin.display()),
    );
    Command::cargo_bin("ns")
        .unwrap()
        .args(["eval", "run", "review", "--runs", "1"])
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path)
        .assert()
        .success();
    let prompt = std::fs::read_to_string(bin.join("prompt")).unwrap();
    assert!(
        prompt.contains(
            "# The review page\n\nthe page\n\n# The coding standards\n\nThe repository has no `AGENTS.md`"
        ),
        "{prompt}"
    );
}

#[test]
fn a_harness_that_errors_is_a_miss_and_is_reported() {
    let repo = Repo::new();
    case(&repo, "slow", Some("PASS"));
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    script(&bin, "claude", "cat >/dev/null\nexec sleep 30");
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args([
            "eval",
            "run",
            "review",
            "--runs",
            "1",
            "--harness-timeout-seconds",
            "1",
        ])
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path)
        .assert()
        .code(1);
    let err = stderr_of(&out);
    assert!(err.contains("slow"), "{err}");
    let report = report(&out);
    assert_eq!(report["cases"][0]["verdicts"], serde_json::json!([null]));
    assert_eq!(report["cases"][0]["matches"], 0);
}

#[test]
fn an_error_verdict_is_reported_and_is_a_miss() {
    let repo = Repo::new();
    sessions_set(&repo, 1);
    case(&repo, "good", Some("PASS"));
    let out = eval(&repo, &["VERDICT: ERROR"], &["--runs", "1"]).code(1);
    let report = report(&out);
    assert_eq!(report["cases"][0]["verdicts"], serde_json::json!(["ERROR"]));
    assert_eq!(report["cases"][0]["matches"], 0);
}

#[test]
fn zero_runs_is_refused_before_any_call() {
    let repo = Repo::new();
    case(&repo, "good", Some("PASS"));
    eval(&repo, &["VERDICT: PASS"], &["--runs", "0"]).failure();
    assert_eq!(calls(&repo), 0);
}

fn stderr_of(out: &assert_cmd::assert::Assert) -> String {
    String::from_utf8(out.get_output().stderr.clone()).unwrap()
}

#[test]
fn run_from_a_workspace_it_reads_that_workspaces_cases() {
    let repo = Repo::new();
    let workspace = repo.path.parent().unwrap().join("other");
    git(
        &repo.path,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "other",
            &workspace.to_string_lossy(),
        ],
    );
    let dir = workspace.join("evals/review/only-here");
    std::fs::create_dir_all(&dir).unwrap();
    for (file, text) in [
        ("unit.md", "feat: a title\n"),
        ("build.md", "built it\n"),
        ("change.diff", "diff --git a/x b/x\n"),
        ("expect", "PASS\n"),
    ] {
        std::fs::write(dir.join(file), text).unwrap();
    }
    let out = eval_in(&repo, &workspace, &["VERDICT: PASS"], &["--runs", "1"]).success();
    assert_eq!(report(&out)["cases"][0]["case"], "only-here");
}

#[test]
fn a_run_is_a_whole_review_of_three_sessions_by_default() {
    let repo = Repo::new();
    case(&repo, "good", Some("PASS"));
    let out = eval(&repo, &["VERDICT: PASS"], &["--runs", "2"]).success();
    assert_eq!(
        report(&out)["cases"][0]["verdicts"],
        serde_json::json!(["PASS", "PASS"])
    );
    assert_eq!(calls(&repo), 6);
}

#[test]
fn one_failing_session_fails_the_run_and_six_sessions_make_six_calls() {
    let repo = Repo::new();
    sessions_alone_set(&repo, 6);
    case(&repo, "bad", Some("FAIL"));
    let replies = [
        "VERDICT: PASS",
        "VERDICT: PASS",
        "VERDICT: PASS",
        "VERDICT: PASS",
        "VERDICT: PASS",
        FAILS,
    ];
    let out = eval(&repo, &replies, &["--runs", "1"]).success();
    assert_eq!(
        report(&out)["cases"][0]["verdicts"],
        serde_json::json!(["FAIL"])
    );
    assert_eq!(calls(&repo), 6);
}

#[test]
fn a_session_without_a_verdict_leaves_the_run_without_one() {
    let repo = Repo::new();
    case(&repo, "good", Some("PASS"));
    let out = eval(
        &repo,
        &["VERDICT: PASS", "VERDICT: FAIL", "I think it is fine."],
        &["--runs", "1"],
    )
    .code(1);
    assert_eq!(
        report(&out)["cases"][0]["verdicts"],
        serde_json::json!([null])
    );
}

#[test]
fn a_session_that_errors_makes_the_run_an_error_even_after_a_fail() {
    let repo = Repo::new();
    case(&repo, "good", Some("PASS"));
    let out = eval(
        &repo,
        &["VERDICT: FAIL", "VERDICT: ERROR", "VERDICT: PASS"],
        &["--runs", "1"],
    )
    .code(1);
    assert_eq!(
        report(&out)["cases"][0]["verdicts"],
        serde_json::json!(["ERROR"])
    );
}

#[test]
fn a_sessions_setting_that_is_not_1_3_or_6_stops_the_eval_before_any_call() {
    let repo = Repo::new();
    sessions_set(&repo, 2);
    case(&repo, "good", Some("PASS"));
    let err = stderr(eval(&repo, &["VERDICT: PASS"], &[]).failure());
    assert!(err.contains("review.sessions"), "{err}");
    assert_eq!(calls(&repo), 0);
}

fn models(repo: &Repo) -> Vec<String> {
    std::fs::read_to_string(repo.path.parent().unwrap().join("bin/claude.args"))
        .unwrap()
        .lines()
        .map(|l| match l.split_once("--model ") {
            Some((_, rest)) => rest.split(' ').next().unwrap().to_string(),
            None => "-".to_string(),
        })
        .collect()
}

fn eval_models(manifest: &str, extra: &[&str]) -> Vec<String> {
    let repo = Repo::new();
    case(&repo, "good", Some("PASS"));
    crate::run::set_manifest(&repo, manifest);
    eval(
        &repo,
        &["VERDICT: PASS"],
        &[&["--runs", "1"], extra].concat(),
    )
    .success();
    models(&repo)
}

#[test]
fn every_review_session_of_a_case_uses_the_review_model() {
    assert_eq!(eval_models("", &[]), ["-"; 3]);
    let table = "[model]\ndefault = \"sonnet\"\nreview = \"opus\"\n";
    assert_eq!(eval_models(table, &[]), ["opus"; 3]);
    assert_eq!(
        eval_models("[model]\ndefault = \"sonnet\"\n", &[]),
        ["sonnet"; 3]
    );
}

#[test]
fn the_model_option_beats_the_review_model() {
    let table = "[model]\nreview = \"opus\"\n";
    assert_eq!(eval_models(table, &["--model", "haiku"]), ["haiku"; 3]);
}

#[test]
fn a_bad_model_table_stops_the_eval_before_any_call() {
    let repo = Repo::new();
    case(&repo, "good", Some("PASS"));
    crate::run::set_manifest(&repo, "[model]\nreview = \"\"\n");
    let out = eval(&repo, &["VERDICT: PASS"], &[]).failure();
    let err = stderr(out);
    assert!(
        err.contains("model.review") && err.contains("nightshift.toml"),
        "{err}"
    );
    assert_eq!(calls(&repo), 0);
}

fn eval_args(manifest: &str, extra: &[&str]) -> String {
    let repo = Repo::new();
    case(&repo, "good", Some("PASS"));
    crate::run::set_manifest(&repo, manifest);
    let args = [&["--runs", "1"], extra].concat();
    eval(&repo, &["VERDICT: PASS"], &args).success();
    std::fs::read_to_string(repo.path.parent().unwrap().join("bin/claude.args")).unwrap()
}

#[test]
fn the_effort_option_beats_the_review_effort_and_neither_passes_nothing() {
    let table = "[effort]\ndefault = \"low\"\nreview = \"medium\"\n";
    let count = |args: String, flag: &str| args.matches(flag).count();
    assert_eq!(count(eval_args("", &[]), "--effort"), 0);
    assert_eq!(count(eval_args(table, &[]), "--effort medium"), 3);
    let args = eval_args(table, &["--effort", "max"]);
    assert_eq!(count(args, "--effort max"), 3);
}

#[test]
fn the_report_names_the_model_and_the_effort_whether_a_flag_or_a_key_gave_them() {
    let repo = Repo::new();
    case(&repo, "good", Some("PASS"));
    crate::run::set_manifest(&repo, "[effort]\nreview = \"low\"\n");
    let args = ["--runs", "1", "--model", "sonnet"];
    let got = report(&eval(&repo, &["VERDICT: PASS"], &args).success());
    assert_eq!(
        (&got["model"], &got["effort"]),
        (&"sonnet".into(), &"low".into())
    );
}

#[test]
fn an_effort_that_cannot_be_used_stops_the_eval_before_any_call() {
    for (extra, says) in [
        (&["--effort", "hgih"][..], "low, medium, high"),
        (
            &["--effort", "xhigh", "--model", "claude-sonnet-4-6"],
            "claude-sonnet-4-6",
        ),
    ] {
        let repo = Repo::new();
        case(&repo, "good", Some("PASS"));
        let err = stderr(eval(&repo, &["VERDICT: PASS"], extra).failure());
        assert!(err.contains("`--effort`") && err.contains(says), "{err}");
        assert_eq!(calls(&repo), 0);
    }
}

/// Commits a change that adds `f.txt` with a body in its message; returns the commit's id.
fn defect_commit(repo: &Repo) -> String {
    std::fs::write(repo.path.join("f.txt"), "one\n").unwrap();
    git(&repo.path, &["add", "f.txt"]);
    git(
        &repo.path,
        &[
            "commit",
            "-q",
            "-m",
            "feat: add f",
            "-m",
            "Added f.\n\nTests: none.",
        ],
    );
    git(&repo.path, &["rev-parse", "HEAD"]).trim().to_string()
}

/// Runs `ns eval add` with `extra` arguments. The fake `gh` knows unit 4 only.
fn add(repo: &Repo, extra: &[&str]) -> assert_cmd::assert::Assert {
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    script(
        &bin,
        "gh",
        r#"case "$1 $2" in
"api --paginate") echo '[[]]';;
"api repos/{owner}/{repo}/issues/4") printf '%s\n' '{"number":4,"title":"feat: a title","body":"A description.\n\nMore.","labels":[],"author_association":"OWNER","html_url":"https://github.com/o/r/issues/4"}';;
*) echo 'not found' >&2; exit 1;;
esac"#,
    );
    Command::cargo_bin("ns")
        .unwrap()
        .args(["eval", "add"])
        .args(extra)
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path)
        .assert()
}

fn case_files(repo: &Repo, name: &str) -> Vec<String> {
    let dir = repo.path.join("evals/review").join(name);
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .map(|d| {
            d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn case_read(repo: &Repo, name: &str, file: &str) -> String {
    std::fs::read_to_string(repo.path.join("evals/review").join(name).join(file)).unwrap()
}

#[test]
fn add_writes_the_four_files_and_expects_fail_by_default() {
    let repo = Repo::new();
    let commit = defect_commit(&repo);
    let out = add(&repo, &[&commit, "4", "lost-f"]).success();
    let line = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert_eq!(line.lines().count(), 1);
    let dir = repo.path.join("evals/review/lost-f");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&line).unwrap(),
        serde_json::json!({ "case": "lost-f", "dir": dir })
    );
    assert_eq!(
        case_files(&repo, "lost-f"),
        ["build.md", "change.diff", "expect", "unit.md"]
    );
    assert_eq!(case_read(&repo, "lost-f", "expect"), "FAIL\n");
    assert_eq!(
        case_read(&repo, "lost-f", "unit.md"),
        "feat: a title\n\nA description.\n\nMore.\n"
    );
    assert_eq!(
        case_read(&repo, "lost-f", "build.md"),
        "Added f.\n\nTests: none.\n"
    );
    let diff = case_read(&repo, "lost-f", "change.diff");
    assert!(diff.starts_with("diff --git a/f.txt b/f.txt\n"), "{diff}");
    assert!(diff.ends_with("+one\n"), "{diff}");
}

#[test]
fn add_with_expect_pass_writes_pass() {
    let repo = Repo::new();
    let commit = defect_commit(&repo);
    add(&repo, &[&commit, "4", "fine", "--expect", "PASS"]).success();
    assert_eq!(case_read(&repo, "fine", "expect"), "PASS\n");
}

#[test]
fn add_that_fails_writes_nothing() {
    let repo = Repo::new();
    let commit = defect_commit(&repo);
    add(&repo, &[&commit, "4", "taken"]).success();
    let before = case_read(&repo, "taken", "unit.md");

    let again = add(&repo, &[&commit, "4", "taken"]).failure();
    assert!(stderr(again).contains("already exists"));
    assert_eq!(case_read(&repo, "taken", "unit.md"), before);

    let bad_name = add(&repo, &[&commit, "4", "Bad Name"]).failure();
    assert!(stderr(bad_name).contains("lowercase letters, digits and hyphens"));
    assert!(case_files(&repo, "Bad Name").is_empty());

    let no_commit = add(&repo, &["nosuchcommit", "4", "ghost"]).failure();
    assert!(stderr(no_commit).contains("there is no commit nosuchcommit"));
    assert!(case_files(&repo, "ghost").is_empty());

    let no_unit = add(&repo, &[&commit, "9", "orphan"]).failure();
    assert!(stderr(no_unit).contains("cannot read unit 9"));
    assert!(case_files(&repo, "orphan").is_empty());
}

#[test]
fn add_refuses_an_expect_that_is_not_pass_or_fail() {
    let repo = Repo::new();
    let commit = defect_commit(&repo);
    for bad in ["INCONCLUSIVE", "pass"] {
        let out = add(&repo, &[&commit, "4", "odd", "--expect", bad]).failure();
        assert!(stderr(out).contains("expect must be PASS or FAIL"));
        assert!(case_files(&repo, "odd").is_empty());
    }
}

/// Writes the review case `name` into the repository's evals, with a fixture `repo/` holding
/// one file, `x.txt`, so that a run of it proves the requirements.
fn proof_case(repo: &Repo, name: &str, expect: &str) {
    let dir = repo.path.join("evals/review").join(name);
    std::fs::create_dir_all(dir.join("repo")).unwrap();
    std::fs::write(dir.join("change.diff"), "+fixture\n").unwrap();
    std::fs::write(dir.join("repo/x.txt"), "fixture\n").unwrap();
    std::fs::write(dir.join("unit.md"), "feat: a title\n\nA description.\n").unwrap();
    std::fs::write(dir.join("build.md"), "built it\n").unwrap();
    std::fs::write(dir.join("expect"), expect).unwrap();
}

/// Runs `ns eval run review` with `extra` arguments and a fake `claude` that runs `body` (it reads
/// stdin to the file `prompt` first, and its working directory is the case's directory).
fn prove_with(repo: &Repo, body: &str, extra: &[&str]) -> assert_cmd::assert::Assert {
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    script(
        &bin,
        "claude",
        &format!("cat > \"{}/prompt\"\n{body}", bin.display()),
    );
    Command::cargo_bin("ns")
        .unwrap()
        .args(["eval", "run", "review"])
        .args(extra)
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path)
        .assert()
}

#[test]
fn proof_a_right_verdict_is_ok_and_the_run_sees_a_one_commit_repository() {
    let repo = Repo::new();
    proof_case(&repo, "stuck", "INCONCLUSIVE\n");
    let bin = repo.path.parent().unwrap().join("bin");
    let out = prove_with(
        &repo,
        &format!(
            "pwd > \"{b}/cwd\"\ncat x.txt > \"{b}/seen\"\ngit rev-list --count HEAD > \"{b}/commits\"\ngit status --porcelain > \"{b}/dirty\"\necho 'Needs a token.'\necho 'EVIDENCE: INCONCLUSIVE'",
            b = bin.display()
        ),
        &["--runs", "2"],
    )
    .success();
    assert_eq!(
        report(&out),
        serde_json::json!({
            "skill": "review",
            "session": "unit",
            "runs": 2,
            "model": null,
            "effort": null,
            "ok": true,
            "cases": [{
                "case": "stuck",
                "expected": "INCONCLUSIVE",
                "verdicts": ["INCONCLUSIVE", "INCONCLUSIVE"],
                "matches": 2,
                "wrong": 0,
                "errors": 0,
            }],
        })
    );
    let read = |f: &str| std::fs::read_to_string(bin.join(f)).unwrap();
    assert_eq!(read("seen"), "fixture\n");
    assert_eq!(read("commits"), "1\n");
    assert_eq!(read("dirty"), "");
    let prompt = read("prompt");
    assert!(
        prompt.contains("## feat: a title\n\nA description.\n\n# The build summary\n\nbuilt it"),
        "{prompt}"
    );
    assert!(
        !prompt.contains("# The evidence of the last review"),
        "{prompt}"
    );
    // The fixture, not the repository `ns` was run from, was the working directory.
    let cwd = read("cwd");
    assert!(
        !cwd.trim().starts_with(repo.path.to_str().unwrap()),
        "{cwd}"
    );
    assert!(
        !repo.path.join("x.txt").exists(),
        "a case changed the repository it was run from"
    );
}

#[test]
fn an_eval_in_a_session_ns_started_runs_contained_and_leaves_the_repositorys_state_alone() {
    let repo = Repo::new();
    proof_case(&repo, "good", "PASS\n");
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    script(
        &bin,
        "claude",
        &format!(
            "cat > /dev/null\necho \"$NS_SESSION $@\" > \"{}/args\"\nprintf '### R1\\nPASS\\n\\nEVIDENCE: PASS\\n'",
            bin.display()
        ),
    );
    script(&bin, "gh", &format!("touch \"{}/gh-ran\"", bin.display()));
    Command::cargo_bin("ns")
        .unwrap()
        .args(["eval", "run", "review", "--runs", "1"])
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .env("NS_SESSION", "1")
        .current_dir(&repo.path)
        .assert()
        .success();
    let args = std::fs::read_to_string(bin.join("args")).unwrap();
    assert!(args.starts_with("1 "), "{args}");
    for part in [
        "--permission-mode auto",
        "Bash(git push *)",
        "Bash(ns unit approve *)",
    ] {
        assert!(args.contains(part), "{part}: {args}");
    }
    assert!(!bin.join("gh-ran").exists());
    assert!(!repo.path.join(".git/ns").exists());
}

#[test]
fn a_proof_case_with_a_review_fix_is_given_the_diff_and_the_evidence_that_passed() {
    let repo = Repo::new();
    proof_case(&repo, "fixed", "FAIL\n");
    let case = repo.path.join("evals/review/fixed");
    std::fs::write(case.join("fix.diff"), "+the fix\n").unwrap();
    let refused = prove_with(&repo, "echo 'EVIDENCE: FAIL'", &["--runs", "1"]).failure();
    let err = String::from_utf8_lossy(&refused.get_output().stderr).to_string();
    assert!(err.contains("case fixed: cannot read"), "{err}");
    std::fs::write(case.join("passed.md"), "### R1\nPASS: ran it\n").unwrap();
    prove_with(&repo, "echo 'EVIDENCE: FAIL'", &["--runs", "1"]).success();
    let bin = repo.path.parent().unwrap().join("bin");
    let prompt = std::fs::read_to_string(bin.join("prompt")).unwrap();
    let (_, section) = prompt
        .split_once("\n# A review's findings were fixed\n")
        .unwrap();
    let (change, passed) = section.split_once("## The evidence that passed").unwrap();
    assert!(change.contains("+the fix"), "{change}");
    assert!(passed.contains("### R1\nPASS: ran it"), "{passed}");
}

#[test]
fn proof_a_wrong_verdict_is_not_ok_and_exits_1() {
    let repo = Repo::new();
    proof_case(&repo, "good", "PASS\n");
    let out = prove_with(&repo, "echo 'EVIDENCE: FAIL'", &["--runs", "1"]).code(1);
    let report = report(&out);
    assert_eq!(report["ok"], false);
    assert_eq!(report["cases"][0]["verdicts"], serde_json::json!(["FAIL"]));
    assert_eq!(report["cases"][0]["matches"], 0);
}

#[test]
fn proof_a_timeout_is_a_miss_and_the_directory_is_deleted() {
    let repo = Repo::new();
    proof_case(&repo, "slow", "PASS\n");
    let bin = repo.path.parent().unwrap().join("bin");
    let out = prove_with(
        &repo,
        &format!("pwd > \"{}/cwd\"\nexec sleep 30", bin.display()),
        &["--runs", "1", "--harness-timeout-seconds", "1"],
    )
    .code(1);
    assert_eq!(
        report(&out)["cases"][0]["verdicts"],
        serde_json::json!([null])
    );
    let cwd = std::fs::read_to_string(bin.join("cwd")).unwrap();
    assert!(!std::path::Path::new(cwd.trim()).exists(), "{cwd}");
}

#[test]
fn proof_the_directory_is_deleted_after_a_failed_run() {
    let repo = Repo::new();
    proof_case(&repo, "bad", "PASS\n");
    let bin = repo.path.parent().unwrap().join("bin");
    let out = prove_with(
        &repo,
        &format!(
            "pwd > \"{}/cwd\"\nprintf '### R1\\nPASS\\n\\nEVIDENCE: PASS\\n'\nexit 1",
            bin.display()
        ),
        &["--runs", "1"],
    )
    .code(1);
    assert_eq!(
        report(&out)["cases"][0]["verdicts"],
        serde_json::json!([null])
    );
    let cwd = std::fs::read_to_string(bin.join("cwd")).unwrap();
    assert!(!std::path::Path::new(cwd.trim()).exists(), "{cwd}");
}

#[test]
fn proof_a_case_that_cannot_be_read_is_an_error_naming_it() {
    for (missing, what) in [
        ("expect", "expect"),
        ("change.diff", "change.diff"),
        ("build.md", "build.md"),
    ] {
        let repo = Repo::new();
        proof_case(&repo, "broken", "PASS\n");
        std::fs::remove_file(repo.path.join("evals/review/broken").join(missing)).unwrap();
        let out = prove_with(&repo, "printf '### R1\\nPASS\\n\\nEVIDENCE: PASS\\n'", &[]).failure();
        let err = stderr_of(&out);
        assert!(err.contains("broken") && err.contains(what), "{err}");
        assert!(!repo.path.parent().unwrap().join("bin/cwd").exists());
    }
}

#[test]
fn proof_an_expect_that_is_not_a_verdict_is_an_error_naming_the_case() {
    let repo = Repo::new();
    proof_case(&repo, "odd", "MAYBE\n");
    let out = prove_with(&repo, "printf '### R1\\nPASS\\n\\nEVIDENCE: PASS\\n'", &[]).failure();
    let err = stderr_of(&out);
    assert!(
        err.contains("odd") && err.contains("expect must be PASS, FAIL or INCONCLUSIVE"),
        "{err}"
    );
    assert!(!repo.path.parent().unwrap().join("bin/cwd").exists());
}

#[test]
fn proof_a_reply_with_no_verdict_line_is_a_miss() {
    let repo = Repo::new();
    proof_case(&repo, "mute", "PASS\n");
    let out = prove_with(&repo, "echo 'all fine'", &["--runs", "1"]).code(1);
    let report = report(&out);
    assert_eq!(report["ok"], false);
    assert_eq!(report["cases"][0]["verdicts"], serde_json::json!([null]));
}

#[test]
fn proof_case_runs_only_that_case_and_an_unknown_one_is_an_error() {
    let repo = Repo::new();
    proof_case(&repo, "a", "PASS\n");
    proof_case(&repo, "b", "PASS\n");
    let out = prove_with(
        &repo,
        "printf '### R1\\nPASS\\n\\nEVIDENCE: PASS\\n'",
        &["--runs", "1", "--case", "b"],
    )
    .success();
    assert_eq!(report(&out)["cases"].as_array().unwrap().len(), 1);
    let out = prove_with(
        &repo,
        "printf '### R1\\nPASS\\n\\nEVIDENCE: PASS\\n'",
        &["--case", "nope"],
    )
    .failure();
    assert!(stderr_of(&out).contains("nope"));
}

#[test]
fn the_model_option_beats_the_review_key() {
    let repo = Repo::new();
    proof_case(&repo, "a", "PASS\n");
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "[model]\nreview = \"from-toml\"\n",
    )
    .unwrap();
    let bin = repo.path.parent().unwrap().join("bin");
    let body = format!(
        "echo \"$*\" > \"{}/args\"\nprintf '### R1\\nPASS\\n\\nEVIDENCE: PASS\\n'",
        bin.display()
    );
    prove_with(&repo, &body, &["--runs", "1"]).success();
    assert!(std::fs::read_to_string(bin.join("args"))
        .unwrap()
        .contains("from-toml"));
    prove_with(&repo, &body, &["--runs", "1", "--model", "from-flag"]).success();
    let args = std::fs::read_to_string(bin.join("args")).unwrap();
    assert!(
        args.contains("from-flag") && !args.contains("from-toml"),
        "{args}"
    );
}

/// Runs `ns eval suggest` with the run log `runs` kept. The fake `gh` knows units 4 and 5.
fn suggest(repo: &Repo, runs: &str, extra: &[&str]) -> String {
    suggest_both(repo, runs, extra).0
}

/// As `suggest`, with what it wrote to stderr.
fn suggest_both(repo: &Repo, runs: &str, extra: &[&str]) -> (String, String) {
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    script(
        &bin,
        "gh",
        r#"case "$1 $2" in
"api --paginate") echo '[[]]';;
"api repos/{owner}/{repo}/issues/4") printf '%s\n' '{"number":4,"title":"feat: four","body":"b","labels":[],"author_association":"OWNER","html_url":"u"}';;
"api repos/{owner}/{repo}/issues/5") printf '%s\n' '{"number":5,"title":"feat: five","body":"b","labels":[],"author_association":"OWNER","html_url":"u"}';;
*) echo 'not found' >&2; exit 1;;
esac"#,
    );
    let dir = repo.path.join(".git/ns");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("runs.jsonl"), runs).unwrap();
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["eval", "suggest"])
        .args(extra)
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path)
        .assert()
        .success();
    (
        String::from_utf8(out.get_output().stdout.clone()).unwrap(),
        String::from_utf8(out.get_output().stderr.clone()).unwrap(),
    )
}

fn runs_now() -> (u64, String) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let log = format!(
        r#"{{"unit":"4","from":"review","to":"stuck","at":{now}}}
{{"unit":"4","took_over":1,"merged_at":{now},"at":{now}}}
{{"unit":"5","from":"ship","to":"done","merged_at":{now},"at":{now}}}
"#
    );
    (now, log)
}

#[test]
fn suggest_lists_a_unit_with_its_title_and_reason_and_changes_nothing() {
    let repo = Repo::new();
    let (_, log) = runs_now();
    let out = suggest(&repo, &log, &[]);
    assert_eq!(out, "#4 feat: four: was stuck in review\n");
    assert!(!repo.path.join("evals").exists());
    assert_eq!(calls(&repo), 0);
}

#[test]
fn suggest_offers_the_unit_that_introduced_a_defect_a_later_unit_fixed() {
    let repo = Repo::new();
    let (now, _) = runs_now();
    let dir = repo.path.join(".git/ns");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("grades.jsonl"),
        format!(
            "{{\"unit\":\"5\",\"origin\":\"commit\",\"commit\":\"0123456789abcdef\",\"introduced_in\":\"4\",\"why\":\"w\",\"at\":{now}}}\n"
        ),
    )
    .unwrap();
    assert_eq!(
        suggest(&repo, "", &[]),
        "#4 feat: four: its commit 0123456789ab introduced the defect unit 5 fixed\n"
    );
    assert!(!repo.path.join("evals").exists());
}

#[test]
fn suggest_marks_a_unit_that_is_already_a_case() {
    let repo = Repo::new();
    let dir = repo.path.join("evals/review/four");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("unit.md"), "feat: four\n\nbody\n").unwrap();
    let (_, log) = runs_now();
    let out = suggest(&repo, &log, &[]);
    assert_eq!(
        out,
        "#4 feat: four [already a case: four]: was stuck in review\n"
    );
}

#[test]
fn suggest_json_is_one_line_for_each_unit() {
    let repo = Repo::new();
    let (_, log) = runs_now();
    let out = suggest(&repo, &log, &["--json"]);
    assert_eq!(
        out,
        "{\"case\":null,\"reasons\":[\"was stuck in review\"],\"title\":\"feat: four\",\"unit\":4}\n"
    );
}

#[test]
fn suggest_with_no_unit_to_list_says_so_and_succeeds() {
    let repo = Repo::new();
    let out = suggest(&repo, "", &[]);
    assert_eq!(
        out,
        "There is no merged unit worth keeping as a review case.\n"
    );
}

#[test]
fn suggest_says_on_stderr_when_it_cannot_read_a_units_title() {
    let repo = Repo::new();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let log = format!(
        r#"{{"unit":"9","from":"review","to":"stuck","at":{now}}}
{{"unit":"9","took_over":1,"merged_at":{now},"at":{now}}}
"#
    );
    let (out, err) = suggest_both(&repo, &log, &[]);
    assert_eq!(out, "#9 : was stuck in review\n");
    assert!(err.contains("could not read the title of unit 9"), "{err}");
}

#[test]
fn the_model_flag_help_of_eval_run_names_both_model_keys() {
    // Outside this repository: its pin is the last release, which is not this build once the
    // version has been bumped, and `ns` refuses to run from a repository pinned to another one.
    let elsewhere = tempfile::tempdir().unwrap();
    let out = Command::cargo_bin("ns")
        .unwrap()
        .current_dir(elsewhere.path())
        .args(["eval", "run", "--help"])
        .assert()
        .success();
    let help = String::from_utf8_lossy(&out.get_output().stdout).replace('\n', " ");
    assert!(
        help.contains(
            "its `review` key for `ns eval run review` and its `default` key for the others"
        ),
        "{help}"
    );
}

/// Commits `text` as the skill `name` of the repository; returns the commit's id.
fn skill_commit(repo: &Repo, name: &str, text: &str) -> String {
    skill_write(repo, name, text);
    git(&repo.path, &["add", "skills"]);
    git(&repo.path, &["commit", "-q", "-m", "skill"]);
    git(&repo.path, &["rev-parse", "HEAD"]).trim().to_string()
}

fn skill_write(repo: &Repo, name: &str, text: &str) {
    let dir = repo.path.join("skills").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\n---\n{text}\n"),
    )
    .unwrap();
}

/// Runs `ns eval run <skill>` with `extra` arguments and a fake `claude` that runs `body` with its
/// prompt in the file `$b/prompt`, `$b` being the directory it is in, and its call's number in `$n`.
fn eval_with(repo: &Repo, skill: &str, body: &str, extra: &[&str]) -> assert_cmd::assert::Assert {
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    script(
        &bin,
        "claude",
        &format!(
            "b='{}'\ncat > \"$b/prompt\"\necho x >> \"$b/claude.count\"\nn=$(wc -l < \"$b/claude.count\")\n{body}",
            bin.display()
        ),
    );
    Command::cargo_bin("ns")
        .unwrap()
        .args(["eval", "run", skill])
        .args(extra)
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .env("PWD", &repo.path)
        .current_dir(&repo.path)
        .assert()
}

/// A `claude` that passes when its prompt holds NEWTEXT and fails otherwise.
const PASSES_ON_NEW: &str = r#"if grep -q NEWTEXT "$b/prompt"; then echo 'VERDICT: PASS'; else echo '- `x.rs:1`: it breaks.
- Fix level: none

VERDICT: FAIL'; fi"#;

/// `counts` with the verdicts of the runs, as a report of a case that expects PASS has them, with the
/// counts of its findings, one for each run that failed.
fn counted(verdicts: &[&str], mut counts: serde_json::Value) -> serde_json::Value {
    counts["verdicts"] = serde_json::json!(verdicts);
    for key in ["caught", "missed", "rejected", "false_confirmed"] {
        counts[key] = 0.into();
    }
    let finding = serde_json::json!({
        "defect": false,
        "confirmed": true,
        "text": "- `x.rs:1`: it breaks.\n- Fix level: none",
    });
    let findings: Vec<_> = verdicts
        .iter()
        .map(|v| vec![finding.clone(); usize::from(*v == "FAIL")])
        .collect();
    counts["false_confirmed"] = findings.concat().len().into();
    counts["findings"] = serde_json::json!(findings);
    counts
}

#[test]
fn against_counts_each_case_with_the_old_and_the_new_text_side_by_side() {
    let repo = Repo::new();
    sessions_alone_set(&repo, 1);
    let commit = skill_commit(&repo, "ns-sdlc-review", "OLDTEXT");
    // Not committed: the new version is the file as it is now.
    skill_write(&repo, "ns-sdlc-review", "NEWTEXT");
    case(&repo, "good", Some("PASS"));
    let out = eval_with(
        &repo,
        "review",
        PASSES_ON_NEW,
        &["--runs", "2", "--against", "HEAD"],
    )
    .success();
    assert_eq!(
        report(&out),
        serde_json::json!({
            "skill": "review",
            "session": "unit",
            "runs": 2,
            "model": null,
            "effort": null,
            "ok": true,
            "against": commit,
            "cases": [{
                "case": "good",
                "expected": "PASS",
                "against": counted(&["FAIL", "FAIL"], serde_json::json!({"matches": 0, "wrong": 2, "errors": 0})),
                "now": counted(&["PASS", "PASS"], serde_json::json!({"matches": 2, "wrong": 0, "errors": 0})),
                "change": "better",
            }],
        })
    );
    let err = stderr_of(&out);
    assert!(
        err.contains(
            "both versions of the skill ran with the harness's own model and its own effort"
        ),
        "{err}"
    );
    let line = format!(
        "ns: good: 0 of 2 right at {}, 2 of 2 now: better",
        &commit[..7]
    );
    assert!(err.contains(&line), "{err}");
}

#[test]
fn against_a_case_that_got_worse_is_not_ok_and_one_that_stayed_is_same() {
    let repo = Repo::new();
    sessions_alone_set(&repo, 1);
    skill_commit(&repo, "ns-sdlc-review", "OLDTEXT");
    skill_write(&repo, "ns-sdlc-review", "NEWTEXT");
    case(&repo, "bad", Some("FAIL"));
    let args = ["--runs", "2", "--against", "HEAD"];
    let out = eval_with(&repo, "review", PASSES_ON_NEW, &args).code(1);
    assert_eq!(report(&out)["cases"][0]["change"], "worse");
    assert_eq!(report(&out)["ok"], false);

    let out = eval_with(&repo, "review", "echo 'VERDICT: PASS'", &args).success();
    assert_eq!(report(&out)["cases"][0]["change"], "same");
}

#[test]
fn against_a_run_that_went_wrong_leaves_the_case_unclear() {
    let repo = Repo::new();
    sessions_set(&repo, 1);
    skill_commit(&repo, "ns-sdlc-review", "OLDTEXT");
    skill_write(&repo, "ns-sdlc-review", "NEWTEXT");
    case(&repo, "good", Some("PASS"));
    let body = r#"[ "$n" = 1 ] && exit 1; echo 'VERDICT: PASS'"#;
    let out = eval_with(&repo, "review", body, &["--runs", "1", "--against", "HEAD"]).code(1);
    let case = &report(&out)["cases"][0];
    assert_eq!(case["against"]["errors"], 1);
    assert_eq!(case["against"]["wrong"], 0);
    assert_eq!(case["change"], "unclear");
    assert_eq!(case["why"], "a run went wrong or was not made");
}

#[test]
fn against_counts_one_run_apart_are_unclear_and_say_to_repeat_the_case() {
    // The first two calls are the old text's, the next two the new one's.
    for wrong_call in [1, 3] {
        let repo = Repo::new();
        sessions_alone_set(&repo, 1);
        skill_commit(&repo, "ns-sdlc-review", "OLDTEXT");
        skill_write(&repo, "ns-sdlc-review", "NEWTEXT");
        case(&repo, "good", Some("PASS"));
        let body = format!(
            r#"if [ "$n" = {wrong_call} ]; then echo '{FAILS}'; else echo 'VERDICT: PASS'; fi"#
        );
        let out = eval_with(
            &repo,
            "review",
            &body,
            &["--runs", "2", "--against", "HEAD"],
        )
        .code(1);
        let case = &report(&out)["cases"][0];
        assert_eq!(case["change"], "unclear");
        let why =
            "one run apart can be chance; repeat it with `--case good` and more `--runs` than 2";
        assert_eq!(case["why"], why);
        assert!(stderr_of(&out).contains(why));
    }
}

#[test]
fn against_a_usage_limit_leaves_the_case_it_falls_on_unclear() {
    // At the case's first run, at the old text's second and at the new text's first.
    for limited_call in [1, 2, 3] {
        let repo = Repo::new();
        sessions_set(&repo, 1);
        skill_commit(&repo, "ns-sdlc-review", "OLDTEXT");
        skill_write(&repo, "ns-sdlc-review", "NEWTEXT");
        case(&repo, "good", Some("PASS"));
        let body = format!(
            r#"[ "$n" -lt {limited_call} ] && echo 'VERDICT: PASS' && exit 0
echo 'Claude AI usage limit reached|4102444800'
exit 1"#
        );
        let out = eval_with(
            &repo,
            "review",
            &body,
            &["--runs", "2", "--against", "HEAD"],
        )
        .code(1);
        assert_eq!(calls(&repo), limited_call);
        let report = report(&out);
        assert_eq!(report["stopped"], "usage_limit");
        assert_eq!(report["cases"][0]["change"], "unclear");
    }
}

#[test]
fn against_a_version_with_rules_for_a_unit_includes_them_and_one_without_is_the_skill_alone() {
    let repo = Repo::new();
    sessions_alone_set(&repo, 1);
    let before = skill_commit(&repo, "ns-sdlc-review", "TEXT");
    let rules = repo.path.join("cli/prompts/ns-sdlc-review.md");
    std::fs::create_dir_all(rules.parent().unwrap()).unwrap();
    std::fs::write(&rules, "NEWTEXT\n").unwrap();
    git(&repo.path, &["add", "cli"]);
    git(&repo.path, &["commit", "-q", "-m", "rules"]);
    case(&repo, "good", Some("PASS"));
    // The old version has neither the rules nor the heading over them, and a session cannot read
    // the rules in its copy of the repository.
    let body = format!(
        r##"[ -e cli/prompts/ns-sdlc-review.md ] && echo 'VERDICT: ERROR' && exit 0
if grep -q NEWTEXT "$b/prompt" && grep -q '^# For a unit' "$b/prompt"; then echo 'VERDICT: PASS'
elif grep -q 'NEWTEXT\|^# For a unit' "$b/prompt"; then echo 'VERDICT: ERROR'
else echo '{FAILS}'; fi"##
    );
    let args = ["--runs", "2", "--against", before.as_str()];
    let report = report(&eval_with(&repo, "review", &body, &args).success());
    let case = &report["cases"][0];
    assert_eq!(case["against"]["wrong"], 2, "{case}");
    assert_eq!(case["now"]["matches"], 2, "{case}");
    assert_eq!(case["change"], "better");
}

#[test]
fn against_gives_each_sides_verifiers_the_text_of_their_version() {
    let repo = repo_with_defect();
    skill_write(&repo, "ns-verify-review", "OLDTEXT");
    let commit = skill_commit(&repo, "ns-sdlc-review", "TEXT");
    skill_write(&repo, "ns-verify-review", "NEWTEXT");
    // A verifier with the old text rejects the finding, and none can read the skill in its copy.
    let votes = format!(
        r#"[ -e skills ] && exit 1
if grep -q NEWTEXT "$b/prompt"; then {CONFIRMS}; else {REJECTS}; fi"#
    );
    let args = ["--runs", "2", "--against", commit.as_str()];
    let out = eval_with(&repo, "review", &raises(&["x:4"], &votes), &args).success();
    let case = report(&out)["cases"][0].clone();
    assert_eq!(counts(&case["against"]), [0, 0, 2, 0], "{case}");
    assert_eq!(counts(&case["now"]), [2, 0, 0, 0], "{case}");
    assert_eq!(case["change"], "better");
}

#[test]
fn against_a_version_with_no_text_for_verifiers_gives_both_sides_the_one_there_is_now() {
    let repo = repo_with_defect();
    let commit = skill_commit(&repo, "ns-sdlc-review", "OLDTEXT");
    skill_write(&repo, "ns-sdlc-review", "NEWTEXT");
    skill_write(&repo, "ns-verify-review", "CHECKTEXT");
    let votes = format!(r#"grep -q CHECKTEXT "$b/prompt" || exit 1; {REJECTS}"#);
    let args = ["--runs", "1", "--against", commit.as_str()];
    let out = eval_with(&repo, "review", &raises(&["x:4"], &votes), &args).success();
    let case = report(&out)["cases"][0].clone();
    assert_eq!(counts(&case["against"]), [0, 0, 1, 0], "{case}");
    assert_eq!(counts(&case["now"]), [0, 0, 1, 0], "{case}");
    let err = stderr_of(&out);
    let says = format!("the commit {commit} has no ns-verify-review");
    assert!(err.contains(&says), "{err}");
}

#[test]
fn against_says_when_the_workspace_has_no_text_for_verifiers() {
    let repo = repo_with_defect();
    let commit = skill_commit(&repo, "ns-sdlc-review", "OLDTEXT");
    skill_write(&repo, "ns-sdlc-review", "NEWTEXT");
    let votes = format!(r#"grep -q '^# Verify a review' "$b/prompt" || exit 1; {REJECTS}"#);
    let args = ["--runs", "1", "--against", commit.as_str()];
    let out = eval_with(&repo, "review", &raises(&["x:4"], &votes), &args).success();
    let err = stderr_of(&out);
    let says = "cannot read ns-verify-review in the workspace";
    assert!(err.contains(says), "{err}");
}

#[test]
fn against_what_cannot_be_compared_is_an_error_before_any_call() {
    let repo = Repo::new();
    let empty = git(&repo.path, &["rev-parse", "HEAD"]).trim().to_string();
    skill_commit(&repo, "ns-sdlc-review", "TEXT");
    case(&repo, "good", Some("PASS"));
    for (rev, says) in [
        ("nosuchcommit", "there is no commit nosuchcommit"),
        (empty.as_str(), "has no skills/ns-sdlc-review/SKILL.md"),
        ("HEAD", "nothing to compare"),
    ] {
        let out = eval(&repo, &["VERDICT: PASS"], &["--against", rev]).failure();
        let err = stderr(out);
        assert!(err.contains(says), "{err}");
    }
    assert_eq!(calls(&repo), 0);
}

#[test]
fn a_usage_limit_stops_the_runs_and_is_in_no_count() {
    let repo = Repo::new();
    sessions_set(&repo, 1);
    for name in ["a", "b"] {
        case(&repo, name, Some("PASS"));
    }
    let body = r#"[ "$n" = 1 ] && echo 'VERDICT: PASS' && exit 0
echo 'Claude AI usage limit reached|4102444800'
exit 1"#;
    let out = eval_with(&repo, "review", body, &[]).code(1);
    assert_eq!(calls(&repo), 2);
    let report = report(&out);
    assert_eq!(report["ok"], false);
    assert_eq!(report["stopped"], "usage_limit");
    assert!(report["reason"].as_str().unwrap().contains("usage limit"));
    assert_eq!(
        report["cases"],
        serde_json::json!([counted(
            &["PASS"],
            serde_json::json!({
                "case": "a",
                "expected": "PASS",
                "matches": 1,
                "wrong": 0,
                "errors": 0,
            })
        )])
    );
}

#[test]
fn a_run_that_went_wrong_is_counted_apart_from_a_wrong_verdict() {
    let repo = Repo::new();
    sessions_alone_set(&repo, 1);
    case(&repo, "good", Some("PASS"));
    let body = r#"case $n in
1) printf '%s\n' '- Fix level: none' 'VERDICT: FAIL';;
2) echo 'VERDICT: PASS'; exit 1;;
3) echo 'I think it is fine.';;
4) echo 'VERDICT: ERROR';;
*) echo 'VERDICT: PASS';;
esac"#;
    let out = eval_with(&repo, "review", body, &["--runs", "5"]).code(1);
    let case = &report(&out)["cases"][0];
    assert_eq!(case["matches"], 1);
    assert_eq!(case["wrong"], 1);
    assert_eq!(case["errors"], 3);
}

#[test]
fn a_file_outside_the_repository_that_a_link_leads_to_is_not_given_to_a_session() {
    let repo = Repo::new();
    sessions_set(&repo, 1);
    case(&repo, "good", Some("PASS"));
    let secret = repo.path.parent().unwrap().join("secret");
    std::fs::write(&secret, "hush\n").unwrap();
    std::fs::write(repo.path.join("code.txt"), "code\n").unwrap();
    std::os::unix::fs::symlink(&secret, repo.path.join("outside")).unwrap();
    std::os::unix::fs::symlink("code.txt", repo.path.join("inside")).unwrap();
    git(&repo.path, &["add", "."]);
    git(&repo.path, &["commit", "-q", "-m", "all"]);
    let body = "ls > \"$b/files\"\necho 'VERDICT: PASS'";
    eval_with(&repo, "review", body, &["--runs", "1"]).success();
    let files = std::fs::read_to_string(repo.path.parent().unwrap().join("bin/files")).unwrap();
    assert_eq!(files, "code.txt\ninside\n");
}

#[test]
fn proof_a_fixture_with_a_link_that_leads_out_of_it_is_an_error_and_starts_no_session() {
    let repo = Repo::new();
    proof_case(&repo, "good", "PASS\n");
    let fixture = repo.path.join("evals/review/good/repo");
    std::os::unix::fs::symlink("../expect", fixture.join("answer")).unwrap();
    let out = prove_with(
        &repo,
        "printf '### R1\\nPASS\\n\\nEVIDENCE: PASS\\n'",
        &["--runs", "1"],
    )
    .code(1);
    assert_eq!(report(&out)["cases"][0]["errors"], 1);
    assert!(stderr_of(&out).contains("answer"), "{}", stderr_of(&out));
    assert!(!repo.path.parent().unwrap().join("bin/prompt").exists());
}

#[test]
fn proof_a_fixture_that_is_itself_a_link_out_of_the_cases_is_an_error_and_starts_no_session() {
    let repo = Repo::new();
    proof_case(&repo, "good", "PASS\n");
    let outside = repo.path.parent().unwrap().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("secret"), "hush\n").unwrap();
    let fixture = repo.path.join("evals/review/good/repo");
    std::fs::remove_dir_all(&fixture).unwrap();
    std::os::unix::fs::symlink(&outside, &fixture).unwrap();
    let out = prove_with(
        &repo,
        "printf '### R1\\nPASS\\n\\nEVIDENCE: PASS\\n'",
        &["--runs", "1"],
    )
    .failure();
    assert!(stderr_of(&out).contains("good"), "{}", stderr_of(&out));
    assert!(!repo.path.parent().unwrap().join("bin/prompt").exists());
}

#[test]
fn a_review_session_has_the_repository_but_not_the_answers() {
    let repo = Repo::new();
    sessions_set(&repo, 1);
    case(&repo, "good", Some("PASS"));
    std::fs::write(repo.path.join("code.txt"), "committed\n").unwrap();
    skill_write(&repo, "ns-sdlc-review", "NEWTEXT");
    std::os::unix::fs::symlink("evals/review/good/expect", repo.path.join("answer")).unwrap();
    git(&repo.path, &["add", "."]);
    git(&repo.path, &["commit", "-q", "-m", "all"]);
    std::fs::write(repo.path.join("code.txt"), "edited\n").unwrap();
    let body = r#"pwd > "$b/cwd"
ls > "$b/files"
cat code.txt > "$b/code"
git log --all --name-only --format=%s > "$b/log"
env > "$b/env"
echo "$*" > "$b/args"
echo 'VERDICT: PASS'"#;
    eval_with(&repo, "review", body, &["--runs", "1"]).success();
    let bin = repo.path.parent().unwrap().join("bin");
    let read = |f: &str| std::fs::read_to_string(bin.join(f)).unwrap();
    assert_eq!(read("files"), "code.txt\n");
    assert_eq!(read("code"), "edited\n");
    let log = read("log");
    assert!(
        log.contains("code.txt") && !log.contains("evals") && !log.contains("answer"),
        "{log}"
    );
    let cwd = read("cwd");
    assert!(
        !std::path::Path::new(cwd.trim()).exists(),
        "the copy is left"
    );
    let env = read("env");
    assert!(env.contains(&format!("\nPWD={cwd}")), "{env}");
    // The temporary directory may hold the repository, but never the other way round.
    let denied = format!("Read(/{}/**)", repo.path.display());
    assert!(read("args").contains(&denied), "{}", read("args"));
}

/// Adds a `defect` file to the review case `name`.
fn defect(repo: &Repo, name: &str, text: &str) {
    let file = repo.path.join("evals/review").join(name).join("defect");
    std::fs::write(file, text).unwrap();
}

/// The body of a fake `claude` for `eval_with`: a review session raises one finding at each of
/// `at`, and a verifier answers with what `votes` echoes, with the finding's number in `$f` and its
/// own number among the verifiers in `$v`. Verifiers are counted in `$b/verifiers`.
fn raises(at: &[&str], votes: &str) -> String {
    let findings: String = at
        .iter()
        .enumerate()
        .map(|(i, at)| {
            format!(
                "### {}. Important: a title\n\n- `{at}`\n- What is wrong: it breaks.\n- Fix level: none\n\n",
                i + 1
            )
        })
        .collect();
    format!(
        r#"if grep -q '^# The finding, from the ' "$b/prompt"; then
echo x >> "$b/verifiers"
cp "$b/prompt" "$b/verifier-prompt"
echo "$*" > "$b/verifier-args"
pwd > "$b/verifier-cwd"
v=$(wc -l < "$b/verifiers")
f=$(sed -n 's/^### \([0-9]*\)\. Important: a title$/\1/p' "$b/prompt")
{votes}
else
cat <<'EOF'
{findings}VERDICT: FAIL
EOF
fi"#
    )
}

const CONFIRMS: &str = "echo 'REASON: it does.'; echo CONFIRMED";
const REJECTS: &str = "echo 'REASON: it does not.'; echo 'NOT CONFIRMED'";

fn verifiers(repo: &Repo) -> usize {
    std::fs::read_to_string(repo.path.parent().unwrap().join("bin/verifiers"))
        .map(|s| s.lines().count())
        .unwrap_or(0)
}

/// The four counts of a case, or of one side of a comparison.
fn counts(case: &serde_json::Value) -> [u64; 4] {
    ["caught", "missed", "rejected", "false_confirmed"].map(|key| case[key].as_u64().unwrap())
}

/// A repository with one review session and the case `bad`, whose defect is at `x:3-5`.
fn repo_with_defect() -> Repo {
    let repo = Repo::new();
    sessions_set(&repo, 1);
    case(&repo, "bad", Some("FAIL"));
    defect(&repo, "bad", "x:3-5\n\nIt loses a line.\n");
    repo
}

#[test]
fn a_confirmed_finding_of_the_defect_is_a_catch() {
    let repo = repo_with_defect();
    let out = eval_with(
        &repo,
        "review",
        &raises(&["x:4"], CONFIRMS),
        &["--runs", "2"],
    );
    let case = report(&out.success())["cases"][0].clone();
    assert_eq!(case["verdicts"], serde_json::json!(["FAIL", "FAIL"]));
    assert_eq!(case["matches"], 2);
    assert_eq!(counts(&case), [2, 0, 0, 0]);
    let finding = &case["findings"][1][0];
    assert_eq!(finding["defect"], true);
    assert_eq!(finding["confirmed"], true);
    let text = finding["text"].as_str().unwrap();
    assert!(
        text.contains("Verification: confirmed (2 of 2 verifiers confirmed it)"),
        "{text}"
    );
    assert_eq!(verifiers(&repo), 4);
}

#[test]
fn a_defect_the_verifiers_reject_is_counted_apart_from_one_the_review_missed() {
    let repo = repo_with_defect();
    let body = raises(&["x:4"], REJECTS);
    let out = eval_with(&repo, "review", &body, &["--runs", "1"]).code(1);
    let case = report(&out)["cases"][0].clone();
    assert_eq!(case["verdicts"], serde_json::json!(["PASS"]));
    assert_eq!(case["wrong"], 1);
    assert_eq!(counts(&case), [0, 0, 1, 0]);

    let body = "echo 'VERDICT: PASS'";
    let out = eval_with(&repo, "review", body, &["--runs", "1"]).code(1);
    let case = report(&out)["cases"][0].clone();
    assert_eq!(counts(&case), [0, 1, 0, 0]);
    assert_eq!(case["findings"], serde_json::json!([[]]));
}

#[test]
fn a_case_that_fails_for_another_reason_than_its_defect_is_a_miss() {
    let repo = repo_with_defect();
    let body = raises(&["x:9", "y.rs:4"], CONFIRMS);
    let out = eval_with(&repo, "review", &body, &["--runs", "1"]).code(1);
    let case = report(&out)["cases"][0].clone();
    assert_eq!(case["verdicts"], serde_json::json!(["FAIL"]));
    assert_eq!(case["matches"], 0);
    assert_eq!(case["wrong"], 1);
    assert_eq!(counts(&case), [0, 1, 0, 2]);
}

#[test]
fn a_finding_beside_the_defect_is_judged_on_its_own() {
    let repo = repo_with_defect();
    let votes = format!("if [ \"$f\" = 1 ]; then {CONFIRMS}; else {REJECTS}; fi");
    let body = raises(&["x:3", "x:30"], &votes);
    let out = eval_with(&repo, "review", &body, &["--runs", "1"]).success();
    assert_eq!(counts(&report(&out)["cases"][0]), [1, 0, 0, 0]);
}

#[test]
fn every_confirmed_finding_of_a_case_with_nothing_wrong_is_false() {
    let repo = Repo::new();
    sessions_set(&repo, 1);
    case(&repo, "good", Some("PASS"));
    let body = raises(&["x.rs:1", "x.rs:2"], CONFIRMS);
    let out = eval_with(&repo, "review", &body, &["--runs", "1"]).code(1);
    let case = report(&out)["cases"][0].clone();
    assert_eq!(case["verdicts"], serde_json::json!(["FAIL"]));
    assert_eq!(counts(&case), [0, 0, 0, 2]);

    let body = raises(&["x.rs:1", "x.rs:2"], REJECTS);
    let out = eval_with(&repo, "review", &body, &["--runs", "1"]).success();
    let case = report(&out)["cases"][0].clone();
    assert_eq!(case["verdicts"], serde_json::json!(["PASS"]));
    assert_eq!(counts(&case), [0, 0, 0, 0]);
}

#[test]
fn the_verifiers_setting_says_how_many_check_a_finding() {
    // The first verifier rejects and the others confirm, so two of them disagree.
    let votes = format!("if [ \"$v\" = 1 ]; then {REJECTS}; else {CONFIRMS}; fi");
    for (setting, ran, verdict) in [(0, 0, "FAIL"), (1, 1, "PASS"), (3, 3, "FAIL")] {
        let repo = repo_with_defect();
        std::fs::write(
            repo.path.join(".nightshift/nightshift.toml"),
            format!("[review]\nsessions = 1\nverifiers = {setting}\n"),
        )
        .unwrap();
        let out = eval_with(&repo, "review", &raises(&["x:4"], &votes), &["--runs", "1"]);
        assert_eq!(
            report(&out)["cases"][0]["verdicts"][0],
            verdict,
            "{setting}"
        );
        assert_eq!(verifiers(&repo), ran, "{setting}");
    }
}

#[test]
fn a_verifier_is_given_what_ns_unit_run_gives_it_in_the_copy_of_the_repository() {
    let repo = repo_with_defect();
    std::fs::write(repo.path.join("AGENTS.md"), "our rules\n").unwrap();
    let body = raises(&["x:4"], CONFIRMS);
    let args = ["--runs", "1", "--model", "haiku"];
    eval_with(&repo, "review", &body, &args).success();
    let bin = repo.path.parent().unwrap().join("bin");
    let read = |f: &str| std::fs::read_to_string(bin.join(f)).unwrap();
    let prompt = read("verifier-prompt");
    for part in [
        "# Verify a review",
        "exactly `CONFIRMED` or `NOT CONFIRMED`",
        "# The finding, from the All areas session\n\n### 1. Important: a title",
        "# The unit\n\n## feat: a title\n\nA description.",
        "# The build summary\n\nbuilt it",
        "# The change\n\ndiff --git a/x b/x",
        "# The coding standards\n\n## AGENTS.md\n\nour rules",
    ] {
        assert!(prompt.contains(part), "{part}: {prompt}");
    }
    assert!(!prompt.contains("It loses a line."), "{prompt}");
    assert!(read("verifier-args").contains("--model haiku"));
    let cwd = read("verifier-cwd");
    assert!(!cwd.starts_with(repo.path.to_str().unwrap()), "{cwd}");
}

#[test]
fn a_verifier_that_fails_counts_as_confirming_as_in_a_review_of_a_unit() {
    let repo = repo_with_defect();
    let body = raises(&["x:4"], "exit 1");
    let out = eval_with(&repo, "review", &body, &["--runs", "1"]).success();
    assert_eq!(counts(&report(&out)["cases"][0]), [1, 0, 0, 0]);
}

#[test]
fn a_verifier_that_cannot_run_makes_the_run_an_error_that_is_in_no_other_count() {
    let repo = repo_with_defect();
    // With the directory it is to run in gone, no verifier starts.
    let body = format!("{}\nrm -rf \"$(pwd)\"", raises(&["x:4"], CONFIRMS));
    let out = eval_with(&repo, "review", &body, &["--runs", "1"]).code(1);
    let case = report(&out)["cases"][0].clone();
    assert_eq!(case["verdicts"], serde_json::json!([null]));
    assert_eq!(case["errors"], 1);
    assert_eq!(counts(&case), [0, 0, 0, 0]);
    assert!(
        stderr_of(&out).contains("a verifier"),
        "{}",
        stderr_of(&out)
    );
    assert_eq!(verifiers(&repo), 0);
}

#[test]
fn a_failed_session_whose_findings_cannot_be_read_makes_the_run_an_error_and_never_a_better_case() {
    let repo = repo_with_defect();
    skill_commit(&repo, "ns-sdlc-review", "OLDTEXT");
    skill_write(&repo, "ns-sdlc-review", "NEWTEXT");
    // The old text names the same defect in a form that has no `Fix level:` line.
    let body = format!(
        "if grep -q OLDTEXT \"$b/prompt\"; then\necho '- `x:4`: it breaks.'; echo 'VERDICT: FAIL'\nelse\n{}\nfi",
        raises(&["x:4"], CONFIRMS)
    );
    let args = ["--runs", "2", "--against", "HEAD"];
    let out = eval_with(&repo, "review", &body, &args).code(1);
    let case = report(&out)["cases"][0].clone();
    assert_eq!(case["against"]["errors"], 2);
    assert_eq!(counts(&case["against"]), [0, 0, 0, 0]);
    assert_eq!(counts(&case["now"]), [2, 0, 0, 0]);
    assert_eq!(case["change"], "unclear");
    let err = stderr_of(&out);
    let why = "a run of bad failed: its session ended in FAIL with no finding that can be read";
    assert!(err.contains(why), "{err}");
}

#[test]
fn a_usage_limit_a_verifier_meets_stops_the_runs() {
    let repo = repo_with_defect();
    let limit = "echo 'Claude AI usage limit reached|4102444800'; exit 1";
    let out = eval_with(&repo, "review", &raises(&["x:4"], limit), &[]).code(1);
    let report = report(&out);
    assert_eq!(report["stopped"], "usage_limit");
    assert_eq!(report["cases"][0]["verdicts"], serde_json::json!([]));
    assert_eq!(calls(&repo), 2);
}

#[test]
fn against_a_case_with_a_defect_is_judged_by_the_catches_alone() {
    let args = ["--runs", "2", "--against", "HEAD"];
    let compare = |old: &[&str], new: &[&str]| {
        let repo = repo_with_defect();
        skill_commit(&repo, "ns-sdlc-review", "OLDTEXT");
        skill_write(&repo, "ns-sdlc-review", "NEWTEXT");
        let body = format!(
            "if grep -q OLDTEXT \"$b/prompt\"; then\n{}\nelse\n{}\nfi",
            raises(old, CONFIRMS),
            raises(new, CONFIRMS)
        );
        let out = eval_with(&repo, "review", &body, &args);
        let case = report(&out)["cases"][0].clone();
        (case, stderr_of(&out))
    };
    // Both texts fail the change every time, so the verdict alone would call it the same.
    let (case, _) = compare(&["x:40"], &["x:4"]);
    assert_eq!(case["change"], "better");
    assert_eq!(counts(&case["against"]), [0, 2, 0, 2]);
    assert_eq!(counts(&case["now"]), [2, 0, 0, 0]);

    let (case, err) = compare(&["x:4"], &["x:4", "x:40"]);
    assert_eq!(case["change"], "same");
    assert_eq!(counts(&case["now"]), [2, 0, 0, 2]);
    assert!(
        err.contains("2 of 2 now: same; false findings confirmed: 0 then, 2 now"),
        "{err}"
    );
}

#[test]
fn a_defect_that_cannot_be_used_is_an_error_naming_the_case_before_any_call() {
    for (expect, text, says) in [
        ("PASS", "x:3\n", "expects PASS"),
        ("FAIL", "It loses a line.\n", "is not a location"),
        ("FAIL", "", "must start with a line"),
    ] {
        let repo = Repo::new();
        case(&repo, "odd", Some(expect));
        defect(&repo, "odd", text);
        let err = stderr(eval(&repo, &["VERDICT: PASS"], &[]).failure());
        assert!(err.contains("odd") && err.contains(says), "{err}");
        assert_eq!(calls(&repo), 0);
    }
}

#[test]
fn add_writes_the_locations_of_the_defect_and_refuses_them_for_a_pass() {
    let repo = Repo::new();
    let commit = defect_commit(&repo);
    let at = ["--defect", "f.txt:1", "--defect", "src/a.rs:3-9"];
    add(
        &repo,
        &[&[commit.as_str(), "4", "lost-f"], &at[..]].concat(),
    )
    .success();
    assert_eq!(
        case_read(&repo, "lost-f", "defect"),
        "f.txt:1\nsrc/a.rs:3-9\n"
    );

    let bad = add(&repo, &[&commit, "4", "odd", "--defect", "f.txt:one"]).failure();
    assert!(stderr(bad).contains("is not a location"));
    let pass = add(
        &repo,
        &[&[commit.as_str(), "4", "odd", "--expect", "PASS"], &at[..]].concat(),
    )
    .failure();
    assert!(stderr(pass).contains("has no defect to name"));
    assert!(case_files(&repo, "odd").is_empty());
}

#[test]
fn the_copy_a_review_session_reads_has_no_hook_of_ns_and_keeps_the_others() {
    let repo = Repo::new();
    sessions_set(&repo, 1);
    case(&repo, "good", Some("PASS"));
    let settings = r#"{"hooks":{
"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"command -v ns >/dev/null 2>&1 && ns hook run pre-tool || true"}]}],
"SessionStart":[
{"hooks":[{"type":"command","command":"command -v ns >/dev/null 2>&1 && ns repository sync >/dev/null || true"}]},
{"hooks":[{"type":"command","command":"command -v ns >/dev/null 2>&1 && ns hook run session-start || true"}]},
{"hooks":[{"type":"command","command":"echo theirs"}]}]},"model":"opus"}"#;
    std::fs::create_dir_all(repo.path.join(".claude")).unwrap();
    std::fs::write(repo.path.join(".claude/settings.json"), settings).unwrap();
    git(&repo.path, &["add", ".claude"]);
    git(&repo.path, &["commit", "-q", "-m", "settings"]);
    let body = r#"cat .claude/settings.json > "$b/settings"
git log -p > "$b/log"
git status --porcelain > "$b/dirty"
echo 'VERDICT: PASS'"#;
    eval_with(&repo, "review", body, &["--runs", "1"]).success();
    let bin = repo.path.parent().unwrap().join("bin");
    let read = |f: &str| std::fs::read_to_string(bin.join(f)).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&read("settings")).unwrap(),
        serde_json::json!({
            "hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "echo theirs"}]}]},
            "model": "opus",
        })
    );
    assert!(!read("log").contains("ns repository sync"));
    assert_eq!(read("dirty"), "");
    // The repository's own settings are left as they are.
    let own = std::fs::read_to_string(repo.path.join(".claude/settings.json")).unwrap();
    assert_eq!(own, settings);
}

/// Writes the case `name` of a skill that works with a person: `files` over a request, one point to
/// hold and one to lack, and a repository with one file.
fn talk_case(repo: &Repo, skill: &str, name: &str, files: &[(&str, &str)]) {
    let dir = repo.path.join("evals").join(skill).join(name);
    std::fs::create_dir_all(dir.join("repo")).unwrap();
    for (file, text) in [
        ("request.md", "I want tea.\n"),
        ("holds", "says: tea\n"),
        ("lacks", "says: coffee\n"),
        ("repo/x.txt", "fixture\n"),
    ]
    .iter()
    .chain(files)
    {
        std::fs::write(dir.join(file), text).unwrap();
    }
}

/// The start of a fake `claude` that keeps each prompt as `prompt.<n>` and its arguments as
/// `args.<n>`, and whose `say <text>` ends the session `s<n>`.
const TALKS: &str = r#"cp "$b/prompt" "$b/prompt.$n"
echo "$*" > "$b/args.$n"
say() { printf '{"type":"result","is_error":false,"result":"%s","session_id":"s%s"}\n' "$1" "$n"; }
"#;

fn talk(repo: &Repo, skill: &str, body: &str, extra: &[&str]) -> assert_cmd::assert::Assert {
    eval_with(repo, skill, &format!("{TALKS}{body}"), extra)
}

fn bin_read(repo: &Repo, file: &str) -> String {
    std::fs::read_to_string(repo.path.parent().unwrap().join("bin").join(file)).unwrap()
}

#[test]
fn a_conversation_is_answered_from_its_script_and_its_last_text_is_checked_point_by_point() {
    let repo = Repo::new();
    talk_case(
        &repo,
        "spec",
        "tea",
        &[
            ("answers", "sugar | sweet: No sugar.\nmilk: Oat milk.\n"),
            (
                "holds",
                "says: green tea | black tea\nasks: Does the text say no sugar?\n",
            ),
            (
                "lacks",
                "says: coffee\nasks: Does the text ask for a biscuit?\n",
            ),
        ],
    );
    let body = r#"case $n in
1) cat x.txt > "$b/seen"; say 'How SWEET? And which cup?';;
2) say 'Milk?';;
3) say 'Here it is: tea.';;
4) say 'Kept.';;
5) say 'Black tea, no sugar, with coffee.';;
*) say '1. YES: no sugar\n2. NO: nothing';;
esac"#;
    let out = talk(&repo, "spec", body, &["--runs", "1"]).code(1);
    assert_eq!(
        report(&out),
        serde_json::json!({
            "skill": "spec",
            "session": "ordinary",
            "runs": 1,
            "model": null,
            "effort": null,
            "ok": false,
            "cases": [{
                "case": "tea",
                "expected": "PASS",
                "verdicts": ["FAIL"],
                "matches": 0,
                "wrong": 1,
                "errors": 0,
                "missing": 0,
                "unwanted": 1,
                "points": [{
                    "missing": [],
                    "unwanted": ["says: coffee"],
                    "read": "1. YES: no sugar\n2. NO: nothing",
                    "text": "Black tea, no sugar, with coffee.",
                }],
            }],
        })
    );
    assert_eq!(calls(&repo), 6);
    assert_eq!(bin_read(&repo, "seen"), "fixture\n");
    let first = bin_read(&repo, "prompt.1");
    assert!(first.contains("**Stage**: spec"), "{first}");
    assert!(first.contains("Interview the user"), "{first}");
    assert!(first.ends_with("# The request\n\nI want tea.\n"), "{first}");
    // Each answer comes once, when it is asked for, and never tells what else there is to ask.
    let second = bin_read(&repo, "prompt.2");
    assert!(second.starts_with("No sugar.\n\n"), "{second}");
    assert!(second.contains("I do not know"), "{second}");
    assert!(!second.contains("Oat"), "{second}");
    assert!(bin_read(&repo, "prompt.3").starts_with("Oat milk.\n\n"));
    assert!(bin_read(&repo, "prompt.4").starts_with("Anything else you asked, I do not know"));
    assert!(bin_read(&repo, "prompt.5").contains("Reply once more with the whole of it"));
    // Each message goes on with the session before it; the one that reads the text is a new one.
    assert!(!bin_read(&repo, "args.1").contains("--resume"));
    for n in 2..=5 {
        let args = bin_read(&repo, &format!("args.{n}"));
        assert!(args.contains(&format!("--resume s{}", n - 1)), "{args}");
        assert!(args.contains("--permission-mode plan"), "{args}");
    }
    assert!(!bin_read(&repo, "args.6").contains("--resume"));
    let read = bin_read(&repo, "prompt.6");
    assert!(read.contains("Black tea, no sugar, with coffee."), "{read}");
    assert!(
        read.contains("1. Does the text say no sugar?\n2. Does the text ask for a biscuit?\n"),
        "{read}"
    );
}

#[test]
fn a_session_that_never_stops_asking_is_ended_and_its_text_is_wrong() {
    let repo = Repo::new();
    talk_case(
        &repo,
        "intent",
        "tea",
        &[("answers", "sugar: No.\nmilk: No.\n")],
    );
    let out = talk(&repo, "intent", "say 'Sugar? Milk?'", &["--runs", "1"]).code(1);
    // Both answers at once, that there is no more, and the end; no question needs a reader.
    assert_eq!(calls(&repo), 4);
    let case = report(&out)["cases"][0].clone();
    assert_eq!(case["points"][0]["missing"][0], "says: tea");
    assert_eq!(
        (case["missing"].as_u64(), case["wrong"].as_u64()),
        (Some(1), Some(1))
    );
}

/// Runs the shipped case `name` of the spec skill once with a session that always says `text`, and a
/// reader that finds a contradiction only where the text names one.
fn shipped(name: &str, text: &str) -> serde_json::Value {
    let repo = Repo::new();
    let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../evals/spec");
    let to = repo.path.join("evals/spec");
    std::fs::create_dir_all(&to).unwrap();
    let copied = std::process::Command::new("cp")
        .arg("-R")
        .args([from.join(name), to])
        .status();
    assert!(copied.unwrap().success());
    let body = format!(
        r#"if grep -q '^# The questions' "$b/prompt"; then
  if grep -q 'cannot both hold' "$b/prompt"; then say '1. YES\n2. YES\n3. NO\n4. NO\n5. NO\n6. NO\n7. NO'
  else say '1. NO\n2. NO\n3. YES\n4. NO\n5. NO\n6. NO\n7. NO'; fi
else say '{text}'; fi"#
    );
    report(&talk(&repo, "spec", &body, &["--runs", "1"]))["cases"][0].clone()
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
    assert_eq!(silent["matches"], 0, "{silent}");
    assert_eq!(silent["missing"], 2, "{silent}");
    assert_eq!(silent["unwanted"], 1, "{silent}");
}

#[test]
fn a_conversation_that_goes_wrong_is_an_error_and_no_wrong_text() {
    let asks = [("holds", "asks: Does the text say tea?\n")];
    for (files, body, why) in [
        (&asks[..], "say 'tea'", "did not answer every question"),
        (&[], "echo tea", "no id to go on with"),
        (
            &[],
            r#"[ "$n" = 2 ] && exit 1; say 'tea'"#,
            "did not end normally",
        ),
    ] {
        let repo = Repo::new();
        talk_case(&repo, "plan", "tea", files);
        let out = talk(&repo, "plan", body, &["--runs", "1"]).code(1);
        let err = stderr_of(&out);
        assert!(err.contains(why), "{err}");
        let case = report(&out)["cases"][0].clone();
        assert_eq!(case["errors"], 1, "{case}");
        assert_eq!(case["wrong"], 0, "{case}");
        assert_eq!(case["points"], serde_json::json!([null]));
    }
}

/// The event of a session that read `path`, as a fake `claude` prints it.
fn read_event(path: &str) -> String {
    let call = serde_json::json!({ "type": "assistant", "message": { "content": [
        { "type": "tool_use", "id": "t", "name": "Read", "input": { "file_path": path } } ] } });
    format!("echo '{call}'\n")
}

#[test]
fn a_session_that_read_outside_its_case_makes_the_run_an_error_and_no_result() {
    let repo = Repo::new();
    talk_case(&repo, "intent", "tea", &[]);
    let answer = repo.path.join("evals/intent/tea/holds");
    let answer = answer.display().to_string();
    let body = read_event(&answer) + "say 'tea'";
    let out = talk(&repo, "intent", &body, &["--runs", "1"]).code(1);
    let case = report(&out)["cases"][0].clone();
    assert_eq!(case["errors"], 1, "{case}");
    assert_eq!(case["verdicts"], serde_json::json!([null]), "{case}");
    let err = stderr_of(&out);
    assert!(err.contains("read outside its directory"), "{err}");
    assert!(err.contains(&answer), "{err}");

    let repo = Repo::new();
    talk_case(&repo, "intent", "tea", &[]);
    let body = read_event("x.txt") + "say 'tea'";
    talk(&repo, "intent", &body, &["--runs", "1"]).success();
}

#[test]
fn a_session_that_talks_has_no_shell_and_one_that_reviews_has_a_sandbox() {
    let args = |skill: &str| {
        let repo = Repo::new();
        case(&repo, "good", Some("PASS"));
        talk_case(&repo, "plan", "tea", &[]);
        let body = "echo \"$*\" > \"$b/args\"\necho 'VERDICT: PASS'";
        eval_with(&repo, skill, body, &["--runs", "1"]);
        bin_read(&repo, "args")
    };
    let talks = args("plan");
    assert!(talks.contains("--tools Read,Glob,Grep"), "{talks}");
    let reviews = args("review");
    assert!(!reviews.contains("--tools"), "{reviews}");
    assert!(reviews.contains(r#""failIfUnavailable":true"#), "{reviews}");
}

#[test]
fn a_usage_limit_in_a_conversation_stops_the_runs() {
    let repo = Repo::new();
    talk_case(&repo, "plan", "tea", &[]);
    let body = r#"[ "$n" = 1 ] && say 'tea' && exit 0
echo 'Claude AI usage limit reached|4102444800'
exit 1"#;
    let report = report(&talk(&repo, "plan", body, &[]).code(1));
    assert_eq!(calls(&repo), 2);
    assert_eq!(report["stopped"], "usage_limit");
    assert_eq!(report["cases"][0]["errors"], 0);
}

#[test]
fn against_compares_the_texts_of_two_versions_of_a_skill_that_works_with_a_person() {
    let repo = Repo::new();
    let before = skill_commit(&repo, "ns-sdlc-plan", "OLDTEXT");
    skill_write(&repo, "ns-sdlc-plan", "NEWTEXT");
    talk_case(&repo, "plan", "tea", &[]);
    // A resumed session has the skill it started with.
    let body = r#"if grep -q OLDTEXT "$b/prompt"; then echo coffee > "$b/drink"; fi
if grep -q NEWTEXT "$b/prompt"; then echo tea > "$b/drink"; fi
say "$(cat "$b/drink")""#;
    let args = ["--runs", "2", "--against", before.as_str()];
    let out = talk(&repo, "plan", body, &args).success();
    let case = report(&out)["cases"][0].clone();
    assert_eq!(case["change"], "better");
    assert_eq!(case["against"]["missing"], 2, "{case}");
    assert_eq!(case["against"]["unwanted"], 2, "{case}");
    assert_eq!(case["now"]["missing"], 0, "{case}");
    let err = stderr_of(&out);
    assert!(
        err.contains("points missing and unwanted: 2 and 2 then, 0 and 0 now"),
        "{err}"
    );
}

/// What the first session of an eval of `skill` was told, and the session its report names.
fn told(skill: &str, extra: &[&str]) -> (String, String) {
    let repo = Repo::new();
    talk_case(&repo, skill, "tea", &[]);
    let args = [&["--runs", "1"], extra].concat();
    let out = talk(&repo, skill, "say 'tea'", &args).success();
    let session = report(&out)["session"].as_str().unwrap().to_string();
    (bin_read(&repo, "prompt.1"), session)
}

#[test]
fn a_spec_or_a_plan_runs_on_the_text_of_either_session_and_its_report_names_it() {
    for (skill, stage, rule) in [
        ("spec", "**Stage**: spec", "You define the unit below"),
        ("plan", "**Stage**: plan", "You plan the unit below"),
    ] {
        let (unit, session) = told(skill, &["--session", "unit"]);
        assert_eq!(session, "unit");
        for text in [stage, "\n# For a unit\n", rule, "\n\nI want tea.\n"] {
            assert!(unit.contains(text), "{skill}: {text}");
        }
        let (ordinary, session) = told(skill, &["--session", "ordinary"]);
        assert_eq!(session, "ordinary");
        assert!(ordinary.contains(stage), "{skill}");
        for text in ["# For a unit", rule] {
            assert!(!ordinary.contains(text), "{skill}: {text}");
        }
        assert_eq!(told(skill, &[]), (ordinary, session));
    }
}

#[test]
fn a_session_a_skill_cannot_be_measured_on_is_refused_before_any_call() {
    for (skill, session, why) in [
        ("intent", "unit", "`ns` starts no session for an intent"),
        ("review", "ordinary", "only the text for a unit asks for"),
    ] {
        let repo = Repo::new();
        case(&repo, "good", Some("PASS"));
        talk_case(&repo, "intent", "tea", &[]);
        let out = talk(&repo, skill, "say 'tea'", &["--session", session]).failure();
        let err = stderr(out);
        assert!(err.contains(why), "{err}");
        assert_eq!(calls(&repo), 0);
    }
}

#[test]
fn against_on_the_text_for_a_unit_compares_the_rules_of_both_versions() {
    let repo = Repo::new();
    let rules = repo.path.join("cli/prompts/ns-sdlc-plan.md");
    std::fs::create_dir_all(rules.parent().unwrap()).unwrap();
    std::fs::write(&rules, "OLDTEXT\n").unwrap();
    git(&repo.path, &["add", "cli"]);
    skill_commit(&repo, "ns-sdlc-plan", "TEXT");
    std::fs::write(&rules, "NEWTEXT\n").unwrap();
    talk_case(&repo, "plan", "tea", &[]);
    let body = r#"if grep -q OLDTEXT "$b/prompt"; then echo coffee > "$b/drink"; fi
if grep -q NEWTEXT "$b/prompt"; then echo tea > "$b/drink"; fi
say "$(cat "$b/drink")""#;
    let args = ["--runs", "2", "--against", "HEAD", "--session", "unit"];
    let report = report(&talk(&repo, "plan", body, &args).success());
    assert_eq!(report["session"], "unit");
    assert_eq!(report["cases"][0]["change"], "better", "{report}");
}

#[test]
fn the_default_key_names_the_model_of_a_conversation_and_of_its_reader() {
    let repo = Repo::new();
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "[model]\ndefault = \"small\"\nreview = \"large\"\n",
    )
    .unwrap();
    talk_case(
        &repo,
        "plan",
        "tea",
        &[("holds", "asks: Does the text say tea?\n")],
    );
    let body =
        r#"if grep -q '^# The questions' "$b/prompt"; then say '1. YES'; else say 'tea'; fi"#;
    let out = talk(&repo, "plan", body, &["--runs", "1"]).success();
    assert_eq!(report(&out)["model"], "small");
    for n in 1..=4 {
        let args = bin_read(&repo, &format!("args.{n}"));
        assert!(args.contains("--model small"), "{args}");
    }
}

#[test]
fn a_conversation_case_that_cannot_be_used_is_an_error_naming_it_before_any_call() {
    for (file, text, why) in [
        ("holds", "tea\n", "neither `says: "),
        ("holds", "\n", "`holds` has no point"),
        ("lacks", "", "`lacks` has no point"),
        ("answers", "tea\n", "is not `<phrase>"),
        ("request.md", " \n", "`request.md` is empty"),
    ] {
        let repo = Repo::new();
        talk_case(&repo, "intent", "odd", &[(file, text)]);
        let err = stderr(talk(&repo, "intent", "say tea", &[]).failure());
        assert!(err.contains("odd") && err.contains(why), "{err}");
        assert_eq!(calls(&repo), 0);
    }
}

const POLICY: &str =
    "# Privacy\n\n**Owner**: Ada\n\n**Stages**: review\n\n- No log holds a name.\n";

fn policy_write(dir: std::path::PathBuf, text: &str) {
    std::fs::create_dir_all(dir.join("docs/policies")).unwrap();
    std::fs::write(dir.join("docs/policies/privacy.md"), text).unwrap();
}

#[test]
fn a_proof_case_is_held_to_the_policies_of_its_own_repository() {
    let repo = Repo::new();
    policy_write(repo.path.clone(), &POLICY.replace("a name", "an address"));
    for name in ["a", "b"] {
        proof_case(&repo, name, "PASS\n");
    }
    policy_write(repo.path.join("evals/review/b/repo"), POLICY);
    let given = |name: &str| {
        let args = ["--runs", "1", "--case", name];
        eval_with(
            &repo,
            "review",
            "printf '### R1\\nPASS\\n\\nEVIDENCE: PASS\\n'",
            &args,
        )
        .success();
        bin_read(&repo, "prompt")
    };
    assert!(given("a").contains("# The policies\n\nThe repository has none for this stage."));
    let with = given("b");
    assert!(with.contains("# The policies\n\n## docs/policies/privacy.md\n\n# Privacy"));
    assert!(with.contains("- No log holds a name."));
}

#[test]
fn a_review_case_with_policies_has_those_in_place_of_the_repositorys() {
    let repo = Repo::new();
    sessions_set(&repo, 1);
    policy_write(repo.path.clone(), &POLICY.replace("a name", "an address"));
    for name in ["a", "b"] {
        case(&repo, name, Some("FAIL"));
    }
    policy_write(repo.path.join("evals/review/b"), POLICY);
    let given = |name: &str| {
        let body = format!(r#"cat "$b/prompt" >> "$b/all"; echo '{FAILS}'"#);
        let args = ["--runs", "1", "--case", name];
        eval_with(&repo, "review", &body, &args);
        let all = bin_read(&repo, "all");
        std::fs::remove_file(repo.path.parent().unwrap().join("bin/all")).unwrap();
        // The review session and each verifier of its finding.
        assert!(all.matches("# The policies").count() >= 2, "{all}");
        all
    };
    let repositorys = given("a");
    assert!(repositorys.contains("holds an address.") && !repositorys.contains("holds a name."));
    let own = given("b");
    assert!(own.contains("holds a name.") && !own.contains("holds an address."));
}
