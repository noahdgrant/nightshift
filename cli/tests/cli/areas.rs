//! Units that share an `area:` label, which do not run at once.

use serde_json::{json, Value};

use crate::common::Repo;
use crate::places::{building, builds, builds_gate, go, night as night_spawn};
use crate::run::{lines, manifest_set, run_args, run_log, tools, Fakes};

const CLI: &str = r#"[{"name":"status:ready-for-agent"},{"name":"area:cli"}]"#;
const WEB: &str = r#"[{"name":"status:ready-for-agent"},{"name":"area:web"}]"#;
const NONE: &str = r#"[{"name":"status:ready-for-agent"}]"#;
const MERGES: &str = "[merge]\nhuman_review = []\n";

/// Tools for the ready units 5 and 6 of `area:cli`, 7 of `area:web` and 8 of no area.
fn four(repo: &Repo) -> String {
    tools(
        repo,
        &Fakes {
            labels: CLI,
            labels_of: &[(7, WEB), (8, NONE)],
            labels_follow_edits: false,
            builds: "thing-UNIT.txt",
            units: &[5, 6, 7, 8],
            ..Fakes::passing()
        },
    )
}

/// Runs `unit` to its first gate, where it stops.
fn unit_run(repo: &Repo, path: &str, unit: &str, extra: &[&str]) -> assert_cmd::assert::Assert {
    run_args(repo, path, &[&["unit", "run", unit], extra].concat())
}

/// Runs a whole night.
fn night(repo: &Repo, path: &str, extra: &[&str]) -> (Vec<Value>, String) {
    let args = ["runner", "start", "--ci-poll-seconds", "0"];
    let out = run_args(repo, path, &[&args[..], extra].concat()).success();
    let out = out.get_output();
    (
        lines(&out.stdout),
        String::from_utf8(out.stderr.clone()).unwrap(),
    )
}

/// The units a night ran, in the order they ended.
fn ran(seen: &[Value]) -> Vec<u64> {
    seen.iter()
        .filter(|l| l.get("ok").is_some())
        .map(|l| l["unit"].as_u64().unwrap())
        .collect()
}

fn waits(unit: u64) -> Value {
    json!({"unit": unit, "waits_for_areas": [{"unit": 5, "area": "area:cli"}]})
}

fn gh_edits(repo: &Repo, unit: u64) -> bool {
    let log = repo.path.parent().unwrap().join("bin/gh.log");
    let log = std::fs::read_to_string(log).unwrap();
    log.contains(&format!("issue edit {unit} "))
}

/// Stops unit 5 at a gate, then runs unit 6, which shares its area, and a night. Returns what each
/// of those two printed.
pub fn refused_and_passed_over() -> (Vec<Value>, Vec<Value>) {
    let repo = Repo::new();
    let path = four(&repo);
    unit_run(&repo, &path, "5", &[]).success();
    let refused = unit_run(&repo, &path, "6", &[]).code(1);
    let refused = lines(&refused.get_output().stdout);
    (refused, night(&repo, &path, &[]).0)
}

#[test]
fn a_unit_that_shares_an_area_with_a_stopped_one_is_refused_and_named_and_the_others_run() {
    let repo = Repo::new();
    let path = four(&repo);
    unit_run(&repo, &path, "5", &[]).success();
    let out = unit_run(&repo, &path, "6", &[]).code(1);
    assert_eq!(lines(&out.get_output().stdout), [waits(6)]);
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
    assert!(
        stderr.contains("unit 6 waits for area:cli, which #5 has taken")
            && stderr.contains("--same-area"),
        "{stderr}"
    );
    assert!(!repo.workspace("6").exists());
    assert!(!gh_edits(&repo, 6));
    let logged: Vec<Value> = run_log(&repo)
        .into_iter()
        .filter(|e| e["unit"] == "6")
        .collect();
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert_eq!(logged[0]["waits_for_areas"], waits(6)["waits_for_areas"]);
    // Another area, no area, and the unit that has it.
    for unit in ["7", "8", "5"] {
        unit_run(&repo, &path, unit, &[]).success();
    }
}

#[test]
fn same_area_starts_a_unit_anyway_and_it_is_not_refused_again() {
    let repo = Repo::new();
    let path = four(&repo);
    unit_run(&repo, &path, "5", &[]).success();
    unit_run(&repo, &path, "6", &["--same-area"]).success();
    assert!(repo.workspace("6").exists());
    // Resumed, and started over.
    unit_run(&repo, &path, "6", &[]).success();
    unit_run(&repo, &path, "5", &["--fresh"]).success();
}

#[test]
fn a_unit_starts_once_the_change_of_the_one_it_waited_for_has_merged() {
    let repo = Repo::new();
    manifest_set(&repo, MERGES);
    let path = four(&repo);
    let auto = ["--gates", "auto", "--ci-poll-seconds", "0"];
    unit_run(&repo, &path, "5", &auto).success();
    // The change request of unit 5 waits for a person.
    unit_run(&repo, &path, "6", &[]).code(1);
    unit_run(&repo, &path, "7", &[&auto[..], &["--merge"]].concat()).success();
    let bin = repo.path.parent().unwrap().join("bin");
    std::fs::write(bin.join("merged"), "ns/5\nns/7\n").unwrap();
    unit_run(&repo, &path, "5", &auto).success();
    unit_run(&repo, &path, "6", &[]).success();
}

#[test]
fn with_the_rule_off_units_of_one_area_run_and_nothing_is_recorded() {
    let repo = Repo::new();
    manifest_set(&repo, "[run]\none_unit_per_area = false\n");
    let path = four(&repo);
    unit_run(&repo, &path, "5", &[]).success();
    unit_run(&repo, &path, "6", &[]).success();
    let (seen, stderr) = night(&repo, &path, &["--dry-run"]);
    assert_eq!(seen[0]["skipped"], json!([]), "{stderr}");
    assert!(run_log(&repo).iter().all(|e| e.get("areas").is_none()));
    let list = run_args(&repo, &path, &["unit", "list"]).success();
    let list = String::from_utf8_lossy(&list.get_output().stdout).into_owned();
    assert!(!list.contains("waits_for_areas"), "{list}");
}

#[test]
fn a_bad_value_of_the_rule_stops_ns_before_it_runs_anything() {
    for args in [&["unit", "run", "5"][..], &["runner", "start"]] {
        let repo = Repo::new();
        manifest_set(&repo, "[run]\none_unit_per_area = \"no\"\n");
        let path = four(&repo);
        let out = run_args(&repo, &path, args).code(1);
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).into_owned();
        assert!(stderr.contains("run.one_unit_per_area"), "{stderr}");
        assert!(!repo.workspace("5").exists());
        assert!(run_log(&repo).iter().all(|e| e.get("unit").is_none()));
    }
}

#[test]
fn a_night_passes_over_a_unit_that_shares_an_area_says_so_once_and_runs_the_others() {
    let repo = Repo::new();
    let path = four(&repo);
    unit_run(&repo, &path, "5", &[]).success();
    // Unit 5 is labeled as a run leaves it at a gate, so the night does not resume it.
    let path_held = tools(
        &repo,
        &Fakes {
            labels: CLI,
            labels_of: &[
                (
                    5,
                    r#"[{"name":"status:waiting-for-human"},{"name":"area:cli"}]"#,
                ),
                (7, WEB),
                (8, NONE),
            ],
            labels_follow_edits: false,
            builds: "thing-UNIT.txt",
            units: &[5, 6, 7, 8],
            ..Fakes::passing()
        },
    );
    let (plan, _) = night(&repo, &path_held, &["--dry-run"]);
    let queue: Vec<&Value> = plan[0]["queue"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| &u["unit"])
        .collect();
    assert_eq!(queue, [7, 8]);
    assert_eq!(
        plan[0]["skipped"],
        json!([{"unit": 6, "why": "passed over for area:cli, which #5 has taken"}])
    );
    let (seen, stderr) = night(&repo, &path_held, &[]);
    assert_eq!(ran(&seen), [7, 8]);
    assert_eq!(seen.iter().filter(|l| **l == waits(6)).count(), 1);
    let said = "ns: passed over #6 for area:cli, which #5 has taken";
    assert_eq!(stderr.matches(said).count(), 1, "{stderr}");
    // It is still ready: nothing changed its labels, and it never ran.
    assert!(!gh_edits(&repo, 6));
    assert!(!repo.workspace("6").exists());
}

#[test]
fn a_night_with_room_for_three_does_not_start_two_units_of_one_area() {
    let repo = Repo::new();
    manifest_set(&repo, "[run]\nmax_running = 3\n");
    let path = four(&repo);
    builds_gate(&repo);
    let night = night_spawn(&repo, &path, &[]);
    for unit in [5, 7, 8] {
        building(&repo, unit);
    }
    assert!(!builds(&repo, 6));
    for unit in [5, 7, 8] {
        go(&repo, unit);
    }
    let (seen, stderr, status) = night.ended();
    assert!(status.success(), "{stderr}");
    let mut ended = ran(&seen);
    ended.sort();
    // The change of unit 5 waits for a person, so unit 6 still waits when the night ends.
    assert_eq!(ended, [5, 7, 8]);
    assert!(seen.contains(&waits(6)), "{seen:?}");
}

#[test]
fn a_night_that_merges_one_unit_at_a_time_runs_every_unit_in_its_usual_order() {
    let repo = Repo::new();
    manifest_set(&repo, MERGES);
    let path = four(&repo);
    let (seen, stderr) = night(&repo, &path, &["--merge"]);
    assert_eq!(ran(&seen), [5, 6, 7, 8], "{stderr}");
    assert!(seen.iter().all(|l| l.get("waits_for_areas").is_none()));
}

#[test]
fn list_and_show_give_what_a_ready_unit_waits_for() {
    let repo = Repo::new();
    let path = four(&repo);
    unit_run(&repo, &path, "5", &[]).success();
    let read = |args: &[&str]| -> Value {
        let out = run_args(&repo, &path, args).success();
        serde_json::from_slice(&out.get_output().stdout).unwrap()
    };
    let list = read(&["unit", "list"]);
    for unit in list["units"].as_array().unwrap() {
        let number = unit["unit"].as_u64().unwrap();
        let shown = read(&["unit", "show", &number.to_string()]);
        let waits = (number == 6).then(|| waits(6)["waits_for_areas"].clone());
        assert_eq!(unit.get("waits_for_areas"), waits.as_ref(), "{unit}");
        assert_eq!(shown.get("waits_for_areas"), waits.as_ref(), "{shown}");
    }
}
