//! `ns signal run`, and the signals of a night, against a fake `gh` and a fake `claude`.

use crate::auto::{auto, events};
use crate::common::{script, Repo};
use crate::night::night_summary;
use crate::run::{gh_log, set_manifest, Fakes};

use assert_cmd::assert::Assert;
use assert_cmd::Command;

const INTENT: &str = "TITLE: fix(api): the parser takes an empty body
INTENT:
## What happens

Requests with an empty body fail.

## What should happen

They are refused.

## How to reproduce it

Unknown

## Impact

Unknown

## Evidence

src/parse.rs:12 takes the first byte, seen with password=hunter2.

## Since when

Unknown";

/// A signal that crossed and prints text of an outsider with a secret.
const CROSSED: &str = "[signals]\nerrors = 'echo \"12 errors @ann\"; echo api_key=s3cr3t; echo noise >&2; exit 110'\n";

/// The part of a unit that shows what `CROSSED` prints.
const SHOWN: &str = "\n\n>     12 errors @ann\n>     api_key=[removed]\n\n";

/// A signal that crossed and prints nothing that is taken out, and the part of a unit that shows it.
const PLAIN: &str = "[signals]\nerrors = 'echo 12 errors; exit 110'\n";
const PLAIN_SHOWN: &str = "\n\n>     12 errors\n\n";

fn bin(repo: &Repo) -> std::path::PathBuf {
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    bin
}

/// A unit as the forge lists it.
fn issue(number: u64, body: &str, association: &str, reason: &str) -> serde_json::Value {
    serde_json::json!({
        "number": number, "title": format!("unit {number}"), "body": body, "labels": [],
        "author_association": association, "state_reason": reason,
    })
}

/// Sets up a `gh` with the units `open` and `closed`, whose every comment is by the owner and says
/// `not worth it`, and a `claude` that answers `reply` and keeps its prompt and its arguments.
fn fakes(repo: &Repo, reply: &str, open: &[serde_json::Value], closed: &[serde_json::Value]) {
    let bin = bin(repo);
    // An empty list is asked for again, so there is always one that has nothing to do with it.
    let mut open = open.to_vec();
    open.push(issue(5, "", "OWNER", ""));
    std::fs::write(bin.join("open.json"), serde_json::json!([open]).to_string()).unwrap();
    std::fs::write(
        bin.join("closed.json"),
        serde_json::json!([closed]).to_string(),
    )
    .unwrap();
    script(
        &bin,
        "gh",
        &format!(
            r#"echo "$@" >> "{bin}/gh.log"
case "$*" in
*"issues?state=open"*) cat "{bin}/open.json";;
*"issues?state=closed"*) cat "{bin}/closed.json";;
*/comments*) echo '[[{{"id":1,"user":{{"login":"ann"}},"created_at":"2026-01-01T00:00:00Z","body":"not worth it","author_association":"OWNER"}}]]';;
"label list"*) echo '[{{"name":"type:fix"}},{{"name":"status:waiting-for-human"}}]';;
"issue create"*) echo "https://forge.example/o/r/issues/101";;
esac"#,
            bin = bin.display()
        ),
    );
    script(
        &bin,
        "claude",
        &format!(
            "echo \"$@\" > \"{bin}/claude.args\"\ncat > \"{bin}/claude.prompt\"\ncat <<'EOF'\n{reply}\nEOF",
            bin = bin.display()
        ),
    );
}

pub fn signal(repo: &Repo, extra: &[&str]) -> Assert {
    let bin = bin(repo);
    Command::cargo_bin("ns")
        .unwrap()
        .args(["signal", "run"])
        .args(extra)
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .current_dir(&repo.path)
        .assert()
}

fn stdout(out: &Assert) -> String {
    String::from_utf8(out.get_output().stdout.clone()).unwrap()
}

fn stderr(out: &Assert) -> String {
    String::from_utf8(out.get_output().stderr.clone()).unwrap()
}

fn log(repo: &Repo) -> String {
    std::fs::read_to_string(bin(repo).join("gh.log")).unwrap_or_default()
}

fn prompt(repo: &Repo) -> Option<String> {
    std::fs::read_to_string(bin(repo).join("claude.prompt")).ok()
}

/// A repository whose signals gave every result `ns signal run` prints, with what it printed.
pub fn every_result() -> Vec<Assert> {
    let mut all = Vec::new();
    let marked = format!("<!-- ns:signal errors -->{PLAIN_SHOWN}## Since when");
    for (open, closed) in [
        (vec![], vec![]),
        (vec![issue(7, &marked, "OWNER", "")], vec![]),
        (vec![], vec![issue(8, &marked, "OWNER", "not_planned")]),
    ] {
        let repo = Repo::new();
        set_manifest(
            &repo,
            &format!("{PLAIN}ok = \"true\"\nbroken = \"exit 1\"\n"),
        );
        fakes(&repo, INTENT, &open, &closed);
        all.push(signal(&repo, &[]).code(1));
        all.push(signal(&repo, &["errors", "--dry-run"]).success());
    }
    let repo = Repo::new();
    set_manifest(&repo, CROSSED);
    fakes(&repo, "hm", &[], &[]);
    all.push(signal(&repo, &[]).code(1));
    all
}

#[test]
fn a_signal_that_crossed_files_one_bug_for_a_person_with_the_evidence_and_no_secret() {
    let repo = Repo::new();
    set_manifest(&repo, CROSSED);
    fakes(&repo, INTENT, &[], &[]);
    let out = signal(&repo, &[]).success();
    assert_eq!(
        stdout(&out),
        "{\"result\":\"filed\",\"signal\":\"errors\",\"unit\":101}\n"
    );
    assert!(stderr(&out).contains("noise"), "{}", stderr(&out));
    let log = log(&repo);
    assert_eq!(log.matches("issue create").count(), 1, "{log}");
    for held in [
        "--title fix(api): the parser takes an empty body --body 🤖 *Posted by nightshift, an AI agent.*\n\n<!-- ns:signal errors -->\n\nThe signal `errors` crossed",
        "seen with password=[removed]\n\nThis is what the signal `errors` printed",
        SHOWN,
        // Not `needs-triage`, which the runner would triage by itself.
        "--label type:fix,status:waiting-for-human\n",
    ] {
        assert!(log.contains(held), "{held}\n---\n{log}");
    }
    assert!(!log.contains("s3cr3t") && !log.contains("hunter2"), "{log}");
    let prompt = prompt(&repo).unwrap();
    assert!(prompt.contains(SHOWN), "{prompt}");
    assert!(prompt.contains("- #5: unit 5"), "{prompt}");
    let args = std::fs::read_to_string(bin(&repo).join("claude.args")).unwrap();
    assert!(args.contains("--permission-mode plan"), "{args}");
}

#[test]
fn a_signal_with_an_open_unit_starts_no_session_and_files_nothing() {
    let repo = Repo::new();
    set_manifest(&repo, CROSSED);
    let marked = "<!-- ns:signal errors -->";
    fakes(
        &repo,
        INTENT,
        &[
            // Anyone can write a marker, and only the team's counts.
            issue(6, marked, "NONE", ""),
            issue(7, marked, "MEMBER", ""),
        ],
        &[],
    );
    let out = signal(&repo, &[]).success();
    assert_eq!(
        stdout(&out),
        "{\"result\":\"open\",\"signal\":\"errors\",\"unit\":7}\n"
    );
    assert_eq!(prompt(&repo), None);
    assert!(!log(&repo).contains("issue create"));
}

#[test]
fn a_dismissed_finding_does_not_come_back_and_another_is_judged_with_the_reason() {
    let shown = |text: &str| format!("<!-- ns:signal errors -->{text}## Since when");
    // The same output: known without a session.
    let repo = Repo::new();
    set_manifest(&repo, PLAIN);
    let same = issue(8, &shown(PLAIN_SHOWN), "OWNER", "not_planned");
    fakes(&repo, INTENT, &[], &[same]);
    let out = signal(&repo, &[]).success();
    let dismissed = "{\"result\":\"dismissed\",\"signal\":\"errors\",\"unit\":8}\n";
    assert_eq!(stdout(&out), dismissed);
    assert_eq!(prompt(&repo), None);

    // Another output: the session is given the dismissal and its reason, and says it is the same.
    let other = [
        issue(8, &shown("\n\n>     9 errors\n\n"), "OWNER", "not_planned"),
        issue(9, &shown(SHOWN), "OWNER", "completed"),
    ];
    fakes(&repo, "COVERED: 8", &[], &other);
    let out = signal(&repo, &[]).success();
    assert_eq!(stdout(&out), dismissed);
    let prompt = prompt(&repo).unwrap();
    assert!(prompt.contains(">     9 errors"), "{prompt}");
    assert!(prompt.contains("not worth it"), "{prompt}");
    assert!(!prompt.contains("#9: unit 9"), "{prompt}");
    assert!(!log(&repo).contains("issue create"));

    // One that was fixed and is back is filed.
    fakes(&repo, INTENT, &[], &other);
    let out = signal(&repo, &[]).success();
    assert!(stdout(&out).contains("\"filed\""));
}

#[test]
fn what_had_a_secret_taken_out_is_not_dismissed_for_looking_the_same() {
    let repo = Repo::new();
    set_manifest(&repo, CROSSED);
    let alike = format!("<!-- ns:signal errors -->{SHOWN}## Since when");
    let alike = issue(8, &alike, "OWNER", "not_planned");
    fakes(&repo, INTENT, &[], &[alike]);
    let out = signal(&repo, &[]).success();
    assert!(stdout(&out).contains("\"filed\""), "{}", stdout(&out));
    assert!(prompt(&repo).unwrap().contains("not worth it"));
}

#[test]
fn a_session_may_name_any_open_unit_that_covers_it_and_no_other() {
    let repo = Repo::new();
    set_manifest(&repo, CROSSED);
    fakes(&repo, "COVERED: #5", &[], &[]);
    let out = signal(&repo, &[]).success();
    assert!(stdout(&out).contains("\"result\":\"open\",\"signal\":\"errors\",\"unit\":5"));
    fakes(&repo, "COVERED: 77", &[], &[]);
    let out = signal(&repo, &[]).code(1);
    assert!(stdout(&out).contains("\"not_filed\""));
    assert!(stderr(&out).contains("unit 77"), "{}", stderr(&out));
    assert!(!log(&repo).contains("issue create"));
}

#[test]
fn a_command_that_fails_to_run_is_reported_and_the_others_still_run() {
    let repo = Repo::new();
    set_manifest(
        &repo,
        "[signals]\nbroken = \"exit 1\"\nslow = \"sleep 60\"\nok = \"true\"\n",
    );
    fakes(&repo, INTENT, &[], &[]);
    let out = signal(&repo, &["--timeout-seconds", "0"]).code(1);
    let slow = "{\"reason\":\"it did not finish within 0 seconds\",\"result\":\"could_not_run\",\"signal\":\"slow\"}\n";
    assert!(stdout(&out).contains(slow), "{}", stdout(&out));
    let out = signal(&repo, &["broken", "ok"]).code(1);
    assert_eq!(
        stdout(&out),
        "{\"reason\":\"it ended with exit status 1, which is neither 0 for healthy nor 110 for crossed\",\"result\":\"could_not_run\",\"signal\":\"broken\"}\n{\"result\":\"healthy\",\"signal\":\"ok\"}\n"
    );
    assert!(
        stderr(&out).contains("broken: could not run, so nothing is known of its health"),
        "{}",
        stderr(&out)
    );
    assert_eq!((prompt(&repo), log(&repo)), (None, String::new()));
}

#[test]
fn a_dry_run_only_runs_the_command() {
    let repo = Repo::new();
    set_manifest(&repo, CROSSED);
    fakes(&repo, INTENT, &[], &[]);
    let out = signal(&repo, &["--dry-run"]).success();
    assert_eq!(
        stdout(&out),
        "{\"result\":\"crossed\",\"signal\":\"errors\"}\n"
    );
    assert_eq!((prompt(&repo), log(&repo)), (None, String::new()));
}

#[test]
fn a_signal_that_is_not_named_or_cannot_be_read_is_an_error() {
    for (manifest, name, said) in [
        ("", "errors", "names no signal"),
        (CROSSED, "other", "the repository has: errors"),
        ("[signals]\nx = 3\n", "x", "`signals.x` in "),
        ("[signals]\nx = \" \"\n", "x", "is not a command line"),
        ("signals = 1\n", "x", "is not a table"),
        ("[signals]\n\"a b\" = \"true\"\n", "x", "the signal \"a b\""),
    ] {
        let repo = Repo::new();
        set_manifest(&repo, manifest);
        let out = signal(&repo, &[name]).code(1);
        assert!(stderr(&out).contains(said), "{manifest}: {}", stderr(&out));
        assert_eq!(stdout(&out), "");
    }
}

#[test]
fn a_night_runs_the_signals_and_its_summary_says_what_came_of_them() {
    let repo = Repo::new();
    set_manifest(&repo, "[signals]\nok = \"true\"\nbroken = \"exit 1\"\n");
    let out = auto(&repo, &Fakes::passing(), &[]).code(1);
    let events = events(&out);
    assert_eq!(events[0]["signal"], "ok");
    assert_eq!(events[1]["result"], "could_not_run");
    // The night's units run all the same.
    assert!(events.iter().any(|e| e["ok"] == true), "{events:?}");
    let summary = night_summary(&repo);
    assert!(
        summary.contains("\n## Signals\n\n- `ok`: healthy\n- `broken`: could not run, so nothing is known of its health: it ended with exit status 1,"),
        "{summary}"
    );
}

#[test]
fn a_night_without_signals_says_nothing_of_them() {
    let repo = Repo::new();
    let out = auto(&repo, &Fakes::passing(), &[]).success();
    assert!(events(&out).iter().all(|e| e.get("signal").is_none()));
    assert!(!night_summary(&repo).contains("Signals"));
    assert!(!gh_log(&repo).contains("state=closed"));
}
