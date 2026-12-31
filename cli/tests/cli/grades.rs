use std::time::{SystemTime, UNIX_EPOCH};

use crate::common::{script, Repo};

use assert_cmd::Command;
use chrono::Datelike;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn keep(repo: &Repo, rubric: &str, pass: bool, days: u64, version: &str) {
    use std::io::Write;
    let dir = repo.path.join(".git/ns");
    std::fs::create_dir_all(&dir).unwrap();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("grades.jsonl"))
        .unwrap();
    writeln!(
        file,
        r#"{{"unit":"1","rubric":"{rubric}","score":0.5,"pass":{pass},"reason":"r","version":"{version}","base":"b","at":{}}}"#,
        now().strict_sub(days.strict_mul(86_400))
    )
    .unwrap();
}

fn grades(repo: &Repo, args: &[&str]) -> String {
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["grade", "list"])
        .args(args)
        .current_dir(&repo.path)
        .assert()
        .success();
    String::from_utf8(out.get_output().stdout.clone()).unwrap()
}

#[test]
fn no_grades_prints_one_line_and_succeeds() {
    let repo = Repo::new();
    assert_eq!(grades(&repo, &[]), "There are no grades yet.\n");
}

#[test]
fn the_tables_show_pass_rate_and_count_per_week_and_per_version_with_dashes() {
    let repo = Repo::new();
    keep(&repo, "efficiency", true, 0, "0.9.0");
    keep(&repo, "efficiency", false, 0, "0.9.0");
    keep(&repo, "efficiency", true, 0, "0.9.0");
    keep(&repo, "verbosity", true, 0, "0.10.0");
    let out = grades(&repo, &[]);
    let tables: Vec<&str> = out.split("\n\n").collect();
    assert_eq!(tables.len(), 2, "{out}");
    let weekly: Vec<&str> = tables[0].lines().collect();
    assert_eq!(weekly.len(), 9, "a header and eight weeks: {out}");
    assert_eq!(weekly[0], "week      efficiency  verbosity");
    assert!(weekly[1].ends_with("-           -"), "{}", weekly[1]);
    assert!(weekly[8].ends_with("67% (3)     100% (1)"), "{}", weekly[8]);
    assert_eq!(
        tables[1].trim_end(),
        "version  efficiency  verbosity\n0.9.0    67% (3)     -\n0.10.0   -           100% (1)"
    );
}

#[test]
fn more_weeks_than_there_are_dates_is_an_error() {
    let repo = Repo::new();
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["grade", "list", "--weeks", "4294967295"])
        .current_dir(&repo.path)
        .assert()
        .code(1);
    let said = String::from_utf8_lossy(&out.get_output().stderr);
    assert!(said.contains("--weeks reaches back past"), "{said}");
}

#[test]
fn weeks_sets_how_far_back_the_table_goes() {
    let repo = Repo::new();
    keep(&repo, "efficiency", true, 0, "1.0.0");
    keep(&repo, "efficiency", true, 20, "1.0.0");
    let out = grades(&repo, &["--weeks", "2"]);
    let weekly = out.split("\n\n").next().unwrap();
    assert_eq!(weekly.lines().count(), 3, "{out}");
    assert!(out.contains("100% (1)"));
    assert!(!out.contains("(2)"));
    let wide = grades(&repo, &["--weeks", "4"]);
    assert!(wide.contains("100% (2)"), "{wide}");
}

#[test]
fn json_prints_one_line_for_each_rubric_and_period() {
    let repo = Repo::new();
    keep(&repo, "efficiency", true, 0, "1.0.0");
    keep(&repo, "efficiency", false, 0, "1.0.0");
    let out = grades(&repo, &["--json"]);
    let lines: Vec<serde_json::Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["kind"], "week");
    let week = chrono::Utc::now().iso_week();
    assert_eq!(
        lines[0]["period"],
        format!("{}-W{:02}", week.year(), week.week())
    );
    assert_eq!(lines[0]["grades"], 2);
    assert_eq!(lines[0]["passed"], 1);
    assert_eq!(lines[0]["pass_rate"], 0.5);
    assert_eq!(lines[1]["kind"], "version");
    assert_eq!(lines[1]["period"], "1.0.0");
    assert_eq!(lines[1]["rubric"], "efficiency");
    assert_eq!(lines[1]["grades"], 2);
    assert_eq!(lines[1]["passed"], 1);
    assert_eq!(lines[1]["pass_rate"], 0.5);
}

#[test]
fn grades_changes_nothing() {
    let repo = Repo::new();
    keep(&repo, "efficiency", true, 0, "1.0.0");
    let before = std::fs::read(repo.path.join(".git/ns/grades.jsonl")).unwrap();
    grades(&repo, &[]);
    assert_eq!(
        std::fs::read(repo.path.join(".git/ns/grades.jsonl")).unwrap(),
        before
    );
    assert!(!repo.path.join(".git/ns/runs.jsonl").exists());
}

#[test]
fn json_with_no_grades_prints_nothing_and_succeeds() {
    let repo = Repo::new();
    assert_eq!(grades(&repo, &["--json"]), "");
}

#[test]
fn grades_all_older_than_the_window_are_not_called_absent() {
    let repo = Repo::new();
    keep(&repo, "efficiency", true, 60, "1.0.0");
    assert_eq!(
        grades(&repo, &["--weeks", "1"]),
        "There are no grades in the last 1 weeks.\n"
    );
}

fn keep_sessions(repo: &Repo, unit: &str, pass: bool, sessions: &str) {
    use std::io::Write;
    let dir = repo.path.join(".git/ns");
    std::fs::create_dir_all(&dir).unwrap();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("grades.jsonl"))
        .unwrap();
    writeln!(
        file,
        r#"{{"unit":"{unit}","rubric":"efficiency","score":0.5,"pass":{pass},"reason":"r","version":"1.0.0","base":"b","at":{},"sessions":{sessions}}}"#,
        now()
    )
    .unwrap();
}

#[test]
fn the_pass_rate_is_split_by_build_model_with_the_units_left_out_counted() {
    let repo = Repo::new();
    let opus = r#"[{"state":"build","model":"opus","tokens":null}]"#;
    keep_sessions(&repo, "1", true, opus);
    keep_sessions(&repo, "2", false, opus);
    keep_sessions(
        &repo,
        "3",
        true,
        r#"[{"state":"build","model":null,"tokens":null}]"#,
    );
    keep(&repo, "efficiency", true, 0, "1.0.0");
    let out = grades(&repo, &[]);
    let model = out.split("\n\n").nth(2).expect(&out);
    assert_eq!(
        model,
        "model  efficiency\nopus   50% (2)\n2 units left out: their build session names no model\n"
    );
    let json = grades(&repo, &["--json"]);
    assert!(json.contains(r#""kind":"model","#), "{json}");
    assert!(
        json.contains(r#"{"kind":"model_left_out","units":2}"#),
        "{json}"
    );
}

#[test]
fn a_retrospective_share_outside_0_to_100_is_an_error() {
    let repo = Repo::new();
    keep(&repo, "efficiency", true, 0, "1.0.0");
    std::fs::create_dir_all(repo.path.join(".nightshift")).unwrap();
    std::fs::write(
        repo.path.join(".nightshift/nightshift.toml"),
        "[grades]\nretrospective_share = 101\n",
    )
    .unwrap();
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["grade", "list"])
        .current_dir(&repo.path)
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
    assert!(stderr.contains("grades.retrospective_share"), "{stderr}");
}

#[test]
fn review_rounds_are_shown_from_the_run_log_also_with_no_grades() {
    let repo = Repo::new();
    let dir = repo.path.join(".git/ns");
    std::fs::create_dir_all(&dir).unwrap();
    let at = now();
    std::fs::write(
        dir.join("runs.jsonl"),
        format!(
            "{{\"unit\":\"1\",\"from\":\"review\",\"to\":\"ship\",\"at\":{at}}}\n\
             {{\"unit\":\"2\",\"from\":\"review\",\"to\":\"build\",\"reason\":\"failed\",\"verdict\":\"FAIL\",\"findings\":3,\"not_confirmed\":1,\"at\":{at}}}\n"
        ),
    )
    .unwrap();
    let week = chrono::DateTime::from_timestamp(at.try_into().unwrap(), 0)
        .unwrap()
        .iso_week();
    let week = format!("{}-W{:02}", week.year(), week.week());
    let table = format!(
        "\nReview rounds\n\
         week      units  passed first  passed by second  median rounds  not confirmed  escaped defects\n\
         {week}  2      50%           50%               1.0            25% (4)        -\n\
         not confirmed: share of the findings raised (their number in brackets), only from reviews that logged their verifiers' counts; one still open in a later review counts again\n\
         escaped defects: those found so far that the units merged in the week introduced\n\
         * a recent week looks better than it is: more of its defects may not have been found yet\n"
    );
    assert_eq!(
        grades(&repo, &[]),
        format!("There are no grades yet.\n{table}")
    );
    let json = grades(&repo, &["--json"]);
    let line: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(line["kind"], "review_rounds");
    keep(&repo, "efficiency", true, 0, "1.0.0");
    let graded = grades(&repo, &[]);
    assert!(graded.starts_with("week "), "{graded}");
    assert!(graded.ends_with(&table), "{graded}");
}

#[test]
fn escaped_defects_are_counted_in_the_week_their_unit_merged_beside_older_records() {
    let repo = Repo::new();
    let dir = repo.path.join(".git/ns");
    std::fs::create_dir_all(&dir).unwrap();
    let (at, old) = (now(), now() - 42 * 86_400);
    std::fs::write(
        dir.join("runs.jsonl"),
        format!(
            "{{\"unit\":\"1\",\"change_request\":9,\"merged_at\":{old},\"merged_as\":\"c1\",\"at\":{old}}}\n\
             {{\"unit\":\"2\",\"change_request\":9,\"merged_at\":{old},\"merged_as\":\"c2\",\"at\":{old}}}\n\
             {{\"unit\":\"3\",\"change_request\":9,\"merged_at\":{at},\"merged_as\":\"c3\",\"at\":{at}}}\n"
        ),
    )
    .unwrap();
    keep(&repo, "efficiency", true, 0, "0.18.0");
    keep_sessions(
        &repo,
        "2",
        true,
        r#"[{"state":"build","model":"opus","effort":"high","tokens":null}]"#,
    );
    let mut kept = std::fs::read_to_string(dir.join("grades.jsonl")).unwrap();
    kept.push_str(&format!(
        "{{\"unit\":\"3\",\"origin\":\"commit\",\"commit\":\"abc\",\"introduced_in\":\"1\",\"why\":\"w\",\"at\":{at}}}\n\
         {{\"unit\":\"4\",\"origin\":\"not_known\",\"why\":\"w\",\"at\":{at}}}\n"
    ));
    std::fs::write(dir.join("grades.jsonl"), kept).unwrap();
    let out = grades(&repo, &[]);
    assert!(out.contains("1 in 2 units (50.0 for each 100)\n"), "{out}");
    assert!(out.contains("0 in 1 units (0.0 for each 100) *\n"), "{out}");
    assert!(
        out.contains(
            "\nleft out of escaped defects: 1 defects: which change introduced them is not known\n"
        ),
        "{out}"
    );
    assert!(out.contains("100% (2)"), "{out}");
    assert!(
        out.contains(
            "model        efficiency\nopus (high)  100% (1)\n1 units left out: their build session names no model\n"
        ),
        "{out}"
    );
    let json = grades(&repo, &["--json"]);
    assert!(
        json.contains(
            r#""kind":"escaped_left_out","no_unit":0,"not_known":1,"of_such_units":0,"units":0}"#
        ),
        "{json}"
    );
}

fn grades_with_forge(repo: &Repo, body: &str) -> (String, String) {
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = bin.join("gh.log");
    script(
        &bin,
        "gh",
        &format!("echo \"$1 $2\" >> '{}'\n{body}", log.display()),
    );
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let out = Command::cargo_bin("ns")
        .unwrap()
        .args(["grade", "list"])
        .env("PATH", path)
        .current_dir(&repo.path)
        .assert()
        .success();
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();
    let calls = std::fs::read_to_string(&log).unwrap();
    assert_eq!(calls, "api graphql\n", "one call, never repeated");
    std::fs::remove_file(&log).unwrap();
    (
        text(&out.get_output().stdout),
        text(&out.get_output().stderr),
    )
}

#[test]
fn the_stages_have_a_number_each_and_a_silent_forge_costs_only_the_intents() {
    let repo = Repo::new();
    repo.set_check("true");
    let dir = repo.path.join(".git/ns");
    std::fs::create_dir_all(&dir).unwrap();
    let at = now();
    std::fs::write(
        dir.join("runs.jsonl"),
        format!("{{\"unit\":\"1\",\"from\":\"build\",\"to\":\"verify\",\"at\":{at}}}\n"),
    )
    .unwrap();
    let time = chrono::DateTime::from_timestamp(at.try_into().unwrap(), 0).unwrap();
    let node = |reason: &str| {
        format!(
            r#"{{"createdAt":"{}","authorAssociation":"OWNER","state":"CLOSED","stateReason":"{reason}","labels":{{"nodes":[]}}}}"#,
            time.to_rfc3339()
        )
    };
    let answer = format!(
        r#"[{{"data":{{"repository":{{"issues":{{"nodes":[{},{}]}}}}}}}}]"#,
        node("COMPLETED"),
        node("NOT_PLANNED")
    );
    let week = format!("{}-W{:02}", time.iso_week().year(), time.iso_week().week());
    let (out, err) = grades_with_forge(&repo, &format!("echo '{answer}'"));
    assert!(
        out.starts_with(&format!(
            "There are no grades yet.\n\nStages\n\
             week      intent went on  spec changes  plan departed from  build passed first\n\
             {week}  50% (2)         -             -                   100% (1)\n\
             in brackets: the units a share is of; few of them say little\n"
        )),
        "{out}"
    );
    assert_eq!(err, "");
    let (out, err) = grades_with_forge(&repo, "echo 'HTTP 502' >&2; exit 1");
    assert!(
        out.contains(&format!(
            "{week}  -               -             -                   100% (1)\n"
        )),
        "{out}"
    );
    assert!(err.contains("the intent stage has no number"), "{err}");
}
