//! A unit a rebase conflict sends from `ship` back to `build` reserves the next merge, and the
//! others wait for it in `ship`.

use std::path::PathBuf;
use std::process::Child;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::common::{git, script, Repo};
use crate::run::{
    base_advanced_for_ship, gh_log, main_published, manifest_set, origin, run_args, tools, Ci,
    Fakes, FAIL,
};
use crate::stop::{gone, spawn};

const MERGES: &str = "[run]\nmax_running = 3\n[merge]\nhuman_review = []\n";
const OFF: &str =
    "[run]\nmax_running = 3\n[merge]\nhuman_review = []\nreserve_after_conflict = false\n";

fn bin(repo: &Repo) -> PathBuf {
    repo.path.parent().unwrap().join("bin")
}

fn ns_dir(repo: &Repo) -> PathBuf {
    repo.path.join(".git/ns")
}

/// The whole lines of the run log so far.
fn log(repo: &Repo) -> Vec<Value> {
    std::fs::read_to_string(ns_dir(repo).join("runs.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// Waits until `there`, failing once every one of `running` has ended without it. The time limit
/// is only a hang guard.
fn wait_until(running: &mut [&mut Child], what: &str, mut there: impl FnMut() -> bool) {
    let started = Instant::now();
    while !there() {
        let ended = running.iter_mut().all(|c| c.try_wait().unwrap().is_some());
        assert!(!ended || there(), "ns ended before {what}");
        assert!(started.elapsed() < Duration::from_secs(120), "never {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn unit_args(unit: &str) -> Vec<&str> {
    // A wait that spent an attempt would leave the unit stuck.
    let mut args = vec!["unit", "run", unit, "--gates", "auto", "--merge"];
    args.extend(["--ci-poll-seconds", "0", "--max-attempts", "1"]);
    args
}

/// Starts `ns unit run <unit> --merge`.
fn start(repo: &Repo, path: &str, unit: &str) -> Child {
    spawn(repo, path, &unit_args(unit))
}

/// What the run `child` printed, which must have ended well.
fn succeeded(child: Child) -> Vec<Value> {
    let out = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    crate::run::lines(&out.stdout)
}

fn waits(repo: &Repo, unit: &str) -> Vec<Value> {
    log(repo)
        .into_iter()
        .filter(|e| e["unit"] == unit && e.get("waits_for").is_some())
        .map(|e| e["waits_for"].clone())
        .collect()
}

fn waits_for(repo: &Repo, unit: &str, other: u64) -> bool {
    waits(repo, unit).last() == Some(&json!(other))
}

/// The units whose change is on the origin's `main`, in the order they merged.
fn merged(repo: &Repo) -> Vec<String> {
    git(
        &origin(repo),
        &["log", "--reverse", "--format=", "--name-only", "main"],
    )
    .lines()
    .filter_map(|l| l.strip_prefix("thing-")?.strip_suffix(".txt"))
    .map(String::from)
    .collect()
}

fn shown(repo: &Repo, path: &str, unit: &str) -> Value {
    let out = run_args(repo, path, &["unit", "show", unit]).success();
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

fn reservation(repo: &Repo, unit: &str) -> PathBuf {
    ns_dir(repo).join(format!("merge-reservations/{unit}.json"))
}

/// Tools for units 5, 6 and 7, whose merges reach the origin's `main`. Units 5 and 6 both write
/// `shared.txt`, so the second of them to merge conflicts. Its build of the resolution writes
/// its process id to `rebuilding`, waits for `go`, and resolves the conflict unless `gives-up` is there.
fn three_units(repo: &Repo, fakes: Fakes) -> String {
    manifest_set(repo, MERGES);
    main_published(repo);
    let fakes = Fakes {
        builds: "thing-UNIT.txt",
        labels_follow_edits: false,
        ..fakes
    };
    let path = tools(repo, &fakes);
    let bin = bin(repo);
    script(
        &bin,
        "on-build",
        r#"u=$(basename "$PWD"); [ "$u" = 7 ] || echo "$u" > shared.txt"#,
    );
    script(&bin, "on-pr-merge", "git push -q origin HEAD:main");
    script(
        &bin,
        "on-rebuild",
        &format!(
            r#"echo $$ > "{bin}/rebuilding.new"; mv "{bin}/rebuilding.new" "{bin}/rebuilding"
while [ ! -e "{bin}/go" ] && [ -d "{bin}" ]; do sleep 0.05; done
[ -e "{bin}/gives-up" ] && exit 0
git fetch -q origin main
git rebase origin/main >/dev/null 2>&1
echo resolved > shared.txt
git add -A
GIT_EDITOR=true git -c user.name=t -c user.email=t@t rebase --continue >/dev/null"#,
            bin = bin.display()
        ),
    );
    path
}

fn mark(repo: &Repo, name: &str) {
    std::fs::write(bin(repo).join(name), "").unwrap();
}

/// Takes unit 5 through its review, merges unit 6 over it, and runs unit 5 on into the conflict
/// and the build that resolves it, which waits for `go`. Then starts unit 7, which passes its
/// review and waits for unit 5. Returns the runs of units 5 and 7.
fn overtaken(repo: &Repo, path: &str) -> (Child, Child) {
    // Four gates: before build, verify, review and ship.
    for _ in 0..4 {
        run_args(repo, path, &["unit", "run", "5", "--ci-poll-seconds", "0"]).success();
    }
    run_args(repo, path, &unit_args("6")).success();
    assert_eq!(merged(repo), ["6"]);
    let mut args = unit_args("5");
    *args.last_mut().unwrap() = "2";
    let mut five = spawn(repo, path, &args);
    let rebuilding = bin(repo).join("rebuilding");
    wait_until(&mut [&mut five], "unit 5 was sent back to build", || {
        rebuilding.exists()
    });
    let mut seven = start(repo, path, "7");
    wait_until(&mut [&mut seven], "unit 7 waited", || {
        waits_for(repo, "7", 5)
    });
    (five, seven)
}

#[test]
fn a_unit_that_passed_review_and_met_a_conflict_merges_before_one_that_came_to_ship_later() {
    let repo = Repo::new();
    let path = three_units(&repo, Fakes::passing());
    let (five, seven) = overtaken(&repo, &path);
    assert_eq!(merged(&repo), ["6"]);

    // Anyone who asks is told which unit is waited for.
    let show = shown(&repo, &path, "7");
    assert_eq!(show["waits_for"], 5);
    assert_eq!(show["state"], "ship");
    assert_eq!(show["conflict_returns"], 0);
    let show = shown(&repo, &path, "5");
    assert!(show.get("waits_for").is_none(), "{show}");
    assert_eq!(show["conflict_returns"], 1);
    let args = ["--unit", "7", "--since", "0", "--timeout", "60"];
    let told = crate::wait::wait(&repo, &args).success();
    let told: Value = serde_json::from_slice(&told.get_output().stdout).unwrap();
    assert_eq!(told["move"], "waits_for_unit");
    assert_eq!(told["unit"], 7);
    assert_eq!(told["title"], "Add a thing");
    assert_eq!(told["state"], "ship");
    assert_eq!(told["url"], "https://forge.example/9");
    assert_eq!(
        told["reason"],
        "unit 5 merges next: it passed review and a rebase conflict sent it back to build"
    );
    // The unit that waits holds no lock another unit needs.
    let lock = std::fs::File::create(ns_dir(&repo).join("merge.lock")).unwrap();
    lock.lock().unwrap();
    lock.unlock().unwrap();

    // Unit 7 merges while unit 5 is still looked back at.
    script(
        &bin(&repo),
        "on-retro",
        &format!(
            r#"until grep -qx ns/7 "{bin}/merged" || [ ! -d "{bin}" ]; do sleep 0.05; done"#,
            bin = bin(&repo).display()
        ),
    );
    mark(&repo, "go");
    let five = succeeded(five);
    let seven = succeeded(seven);
    assert_eq!(merged(&repo), ["6", "5", "7"]);
    assert!(five.iter().all(|e| e.get("waits_for").is_none()));
    let printed: Vec<&Value> = seven
        .iter()
        .filter(|e| e.get("waits_for").is_some())
        .collect();
    assert_eq!(
        printed,
        [
            &json!({"unit": 7, "state": "ship", "waits_for": 5}),
            &json!({"unit": 7, "state": "ship", "waits_for": null}),
        ]
    );
    // It went through `ship` once.
    let ships = seven.iter().filter(|e| e["from"] == "ship").count();
    assert_eq!(ships, 1);
    assert!(!reservation(&repo, "5").exists());
}

#[test]
fn a_reserving_unit_that_gets_stuck_lets_the_others_merge() {
    let repo = Repo::new();
    let path = three_units(&repo, Fakes::passing());
    let (five, seven) = overtaken(&repo, &path);
    mark(&repo, "gives-up");
    mark(&repo, "go");
    assert!(!five.wait_with_output().unwrap().status.success());
    succeeded(seven);
    assert_eq!(merged(&repo), ["6", "7"]);
    let last = log(&repo)
        .into_iter()
        .rfind(|e| e["unit"] == "5" && e.get("to").is_some())
        .unwrap();
    assert_eq!(last["to"], "stuck");
    assert!(!reservation(&repo, "5").exists());
}

#[test]
fn a_reserving_unit_that_is_stopped_lets_the_others_merge() {
    let repo = Repo::new();
    let path = three_units(&repo, Fakes::passing());
    let (five, seven) = overtaken(&repo, &path);
    run_args(&repo, &path, &["unit", "stop", "5"]).success();
    five.wait_with_output().unwrap();
    succeeded(seven);
    assert_eq!(merged(&repo), ["6", "7"]);
    assert!(!reservation(&repo, "5").exists());
}

/// Kills the run `five` of unit 5, and the build it would leave behind to work beside the next one.
fn killed(repo: &Repo, five: &mut Child) {
    five.kill().unwrap();
    five.wait().unwrap();
    let rebuilding = bin(repo).join("rebuilding");
    let left = std::fs::read_to_string(&rebuilding).unwrap();
    let killed = std::process::Command::new("kill")
        .args(["-9", left.trim()])
        .status()
        .unwrap();
    assert!(killed.success());
    while !gone(left.trim().parse().unwrap()) {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::fs::remove_file(rebuilding).unwrap();
}

#[test]
fn a_reserving_unit_whose_process_is_killed_lets_the_others_merge_and_merges_when_resumed() {
    let repo = Repo::new();
    let path = three_units(&repo, Fakes::passing());
    let (mut five, seven) = overtaken(&repo, &path);
    killed(&repo, &mut five);
    succeeded(seven);
    assert_eq!(merged(&repo), ["6", "7"]);
    assert!(reservation(&repo, "5").exists());
    mark(&repo, "go");
    succeeded(start(&repo, &path, "5"));
    assert_eq!(merged(&repo), ["6", "7", "5"]);
    assert!(!reservation(&repo, "5").exists());
}

/// The last rebase on resume of unit 5, as the run log says it went.
fn rebase_on_resume(repo: &Repo) -> Option<Value> {
    log(repo)
        .into_iter()
        .filter(|e| e["unit"] == "5")
        .rfind(|e| e.get("rebase").is_some())
        .map(|e| e["rebase"].clone())
}

#[test]
fn a_conflict_on_resume_keeps_the_reservation_the_unit_holds() {
    let repo = Repo::new();
    let path = three_units(&repo, Fakes::passing());
    let (mut five, seven) = overtaken(&repo, &path);
    killed(&repo, &mut five);
    succeeded(seven);

    let mut five = start(&repo, &path, "5");
    let rebuilding = bin(&repo).join("rebuilding");
    wait_until(&mut [&mut five], "unit 5 was rebuilt", || {
        rebuilding.exists()
    });
    assert_eq!(rebase_on_resume(&repo), Some(json!("conflict")));
    assert!(reservation(&repo, "5").exists());
    assert_eq!(shown(&repo, &path, "5")["conflict_returns"], 2);
    mark(&repo, "go");
    succeeded(five);
    assert_eq!(merged(&repo), ["6", "7", "5"]);
}

#[test]
fn a_conflict_on_resume_before_the_review_passed_is_counted_and_reserves_nothing() {
    let repo = Repo::new();
    let path = three_units(&repo, Fakes::passing());
    // Three gates: before build, verify and review.
    for _ in 0..3 {
        run_args(
            &repo,
            &path,
            &["unit", "run", "5", "--ci-poll-seconds", "0"],
        )
        .success();
    }
    run_args(&repo, &path, &unit_args("6")).success();

    let mut five = start(&repo, &path, "5");
    let rebuilding = bin(&repo).join("rebuilding");
    wait_until(&mut [&mut five], "unit 5 was rebuilt", || {
        rebuilding.exists()
    });
    assert_eq!(rebase_on_resume(&repo), Some(json!("conflict")));
    assert!(!reservation(&repo, "5").exists());
    assert_eq!(shown(&repo, &path, "5")["conflict_returns"], 1);
    mark(&repo, "go");
    succeeded(five);
    assert_eq!(merged(&repo), ["6", "5"]);
}

#[test]
fn a_reserving_unit_closed_on_the_forge_lets_the_others_merge_while_it_still_runs() {
    let repo = Repo::new();
    let path = three_units(&repo, Fakes::passing());
    let (mut five, seven) = overtaken(&repo, &path);
    mark(&repo, "issue-closed-5");
    succeeded(seven);
    assert_eq!(merged(&repo), ["6", "7"]);
    assert!(five.try_wait().unwrap().is_none());
    five.kill().unwrap();
    five.wait().unwrap();
}

#[test]
fn a_reservation_outlives_a_failed_verification_after_the_conflict() {
    let repo = Repo::new();
    let fakes = Fakes {
        first_verdict: FAIL,
        ..Fakes::passing()
    };
    let path = three_units(&repo, fakes);
    // The fake's first verdict is only for a check that does not find this file.
    mark(&repo, "checked");
    let (mut five, seven) = overtaken(&repo, &path);
    let bin = bin(&repo);
    script(
        &bin,
        "on-verify",
        &format!(
            r#"[ -e "{bin}/failed" ] && exit 0
touch "{bin}/failed"
rm "{bin}/checked" "{bin}/go" "{bin}/rebuilding""#,
            bin = bin.display()
        ),
    );
    mark(&repo, "go");
    let again = || bin.join("failed").exists() && bin.join("rebuilding").exists();
    wait_until(&mut [&mut five], "unit 5 failed its verification", again);
    assert!(reservation(&repo, "5").exists());
    assert_eq!(merged(&repo), ["6"]);
    mark(&repo, "go");
    succeeded(five);
    succeeded(seven);
    assert_eq!(merged(&repo), ["6", "5", "7"]);
}

#[test]
fn a_unit_alone_merges_after_its_conflict_without_waiting_and_lets_go_once_merged() {
    let repo = Repo::new();
    let path = three_units(&repo, Fakes::passing());
    base_advanced_for_ship(&repo, "shared.txt", "theirs");
    mark(&repo, "go");
    script(
        &bin(&repo),
        "on-retro",
        &format!(
            r#"touch "{bin}/retro"; [ -e "{kept}" ] && touch "{bin}/kept"; exit 0"#,
            bin = bin(&repo).display(),
            kept = reservation(&repo, "5").display()
        ),
    );
    let printed = succeeded(start(&repo, &path, "5"));
    let moves: Vec<String> = printed
        .iter()
        .filter(|e| e.get("to").is_some())
        .map(|e| format!("{}>{}", e["from"], e["to"]).replace('"', ""))
        .collect();
    assert_eq!(
        moves,
        [
            "setup>build",
            "build>verify",
            "verify>review",
            "review>ship",
            "ship>build",
            "build>verify",
            "verify>review",
            "review>ship",
            "ship>retrospective",
            "retrospective>clean_up",
            "clean_up>done",
        ]
    );
    assert!(printed.iter().all(|e| e.get("waits_for").is_none()));
    assert!(bin(&repo).join("retro").exists());
    assert!(!bin(&repo).join("kept").exists(), "still reserved");
}

/// Unit 6 as a process runs it that holds the reservation `kept`, for as long as it lives.
struct Reserving {
    _lock: std::fs::File,
}

fn reserving(repo: &Repo, kept: &Value) -> Reserving {
    let file = reservation(repo, "6");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, kept.to_string()).unwrap();
    let lock = ns_dir(repo).join("unit-6.lock");
    std::fs::write(&lock, format!("{} 1700000000\n", std::process::id())).unwrap();
    let lock = std::fs::File::open(&lock).unwrap();
    lock.lock().unwrap();
    Reserving { _lock: lock }
}

fn plain(repo: &Repo, fakes: &Fakes) -> String {
    manifest_set(repo, MERGES);
    main_published(repo);
    tools(repo, fakes)
}

#[test]
fn a_reserving_unit_whose_change_request_was_closed_lets_the_others_merge() {
    let repo = Repo::new();
    let path = plain(&repo, &Fakes::passing());
    mark(&repo, "opened");
    mark(&repo, "closed");
    let _six = reserving(&repo, &json!({"order": 1, "ended_before": null}));
    succeeded(start(&repo, &path, "5"));
    assert_eq!(waits(&repo, "5"), [json!(6), Value::Null]);
    assert!(gh_log(&repo).contains("pr merge"));
    assert!(!reservation(&repo, "6").exists());
}

#[test]
fn a_change_request_closed_before_the_reservation_does_not_end_it() {
    let repo = Repo::new();
    let path = plain(&repo, &Fakes::passing());
    mark(&repo, "opened");
    mark(&repo, "closed");
    let six = reserving(&repo, &json!({"order": 1, "ended_before": 9}));
    let mut five = start(&repo, &path, "5");
    // The forge is asked once to tell of the wait, and then each time it looks.
    wait_until(&mut [&mut five], "the forge was asked twice", || {
        gh_log(&repo).matches("pr list --head ns/6 ").count() >= 2
    });
    assert!(reservation(&repo, "6").exists());
    drop(six);
    succeeded(five);
}

#[test]
fn a_forge_that_cannot_say_whether_the_unit_was_closed_keeps_the_reservation() {
    let repo = Repo::new();
    let path = plain(&repo, &Fakes::passing());
    let gone = bin(&repo).join("fails-api-repos/{owner}/{repo}/issues/6");
    std::fs::create_dir_all(gone.parent().unwrap()).unwrap();
    std::fs::write(&gone, "").unwrap();
    let six = reserving(&repo, &json!({"order": 1}));
    let mut five = start(&repo, &path, "5");
    wait_until(&mut [&mut five], "the forge was asked twice", || {
        gh_log(&repo).matches("issues/6\n").count() >= 2
    });
    assert!(reservation(&repo, "6").exists());
    assert!(!gh_log(&repo).contains("pr merge"));
    drop(six);
    let out = five.wait_with_output().unwrap();
    assert!(out.status.success());
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(
        err.contains("ns: cannot see whether unit 6 was closed, so it is still waited for"),
        "{err}"
    );
}

#[test]
fn a_reservation_made_while_a_unit_waits_for_the_lock_is_seen_before_it_merges() {
    let repo = Repo::new();
    let path = plain(&repo, &Fakes::passing());
    std::fs::create_dir_all(ns_dir(&repo)).unwrap();
    let held = std::fs::File::create(ns_dir(&repo).join("merge.lock")).unwrap();
    held.lock().unwrap();
    let mut five = start(&repo, &path, "5");
    let pid = format!(" {} ", five.id());
    // The kernel lists a process that waits for a lock after an arrow.
    wait_until(&mut [&mut five], "unit 5 waited for the lock", || {
        std::fs::read_to_string("/proc/locks")
            .unwrap()
            .lines()
            .any(|l| l.contains("->") && l.contains(&pid))
    });
    let six = reserving(&repo, &json!({"order": 1}));
    drop(held);
    wait_until(&mut [&mut five], "unit 5 waited for unit 6", || {
        waits_for(&repo, "5", 6)
    });
    assert!(!gh_log(&repo).contains("pr merge"));
    drop(six);
    succeeded(five);
    assert!(gh_log(&repo).contains("pr merge"));
}

#[test]
fn a_merge_approved_while_the_checks_ran_waits_for_the_reservation_too() {
    let repo = Repo::new();
    let fakes = Fakes {
        ci: Ci::PendingOnce,
        ..Fakes::passing()
    };
    let path = plain(&repo, &fakes);
    manifest_set(
        &repo,
        "[run]\nmax_running = 3\n[merge]\nhuman_review = [\"*.txt\"]\n",
    );
    crate::run::approve_while_checks_pending(&repo, "5");
    let six = reserving(&repo, &json!({"order": 1}));
    let mut five = start(&repo, &path, "5");
    wait_until(&mut [&mut five], "unit 5 waited for unit 6", || {
        waits_for(&repo, "5", 6)
    });
    assert!(gh_log(&repo).contains("pr create"));
    assert!(!gh_log(&repo).contains("pr merge"));
    drop(six);
    succeeded(five);
    assert!(gh_log(&repo).contains("pr merge"));
}

#[test]
fn a_unit_stopped_while_it_waits_ends_at_once_and_stays_in_ship() {
    let repo = Repo::new();
    let path = plain(&repo, &Fakes::passing());
    let _six = reserving(&repo, &json!({"order": 1}));
    let mut five = start(&repo, &path, "5");
    wait_until(&mut [&mut five], "unit 5 waited for unit 6", || {
        waits_for(&repo, "5", 6)
    });
    run_args(&repo, &path, &["unit", "stop", "5"]).success();
    let out = five.wait_with_output().unwrap();
    let printed = crate::run::lines(&out.stdout);
    assert_eq!(
        printed.last().unwrap(),
        &json!({"unit": 5, "stopped": "by_request", "state": "ship"})
    );
    // It waits no longer, for no process runs it.
    assert!(shown(&repo, &path, "5").get("waits_for").is_none());
    assert!(reservation(&repo, "6").exists());
}

#[test]
fn a_unit_waits_for_no_reservation_when_this_run_does_not_merge_it_or_they_are_off() {
    for (manifest, merge) in [
        (
            "[run]\nmax_running = 3\n[merge]\nhuman_review = []\nqueue = false\n",
            true,
        ),
        (OFF, true),
        (MERGES, false),
        (
            "[run]\nmax_running = 3\n[merge]\nhuman_review = [\"*.txt\"]\n",
            true,
        ),
    ] {
        let repo = Repo::new();
        let path = plain(&repo, &Fakes::passing());
        manifest_set(&repo, manifest);
        let _six = reserving(&repo, &json!({"order": 1}));
        let mut args = unit_args("5");
        args.retain(|a| *a != "--merge" || merge);
        run_args(&repo, &path, &args).success();
        assert!(waits(&repo, "5").is_empty(), "{manifest}");
    }
}

#[test]
fn a_conflict_reserves_nothing_when_ns_was_not_about_to_merge_the_unit_or_reservations_are_off() {
    for (manifest, merge) in [
        (OFF, true),
        (MERGES, false),
        ("[merge]\nhuman_review = [\"*.txt\"]\n", true),
    ] {
        let repo = Repo::new();
        let path = plain(&repo, &Fakes::passing());
        manifest_set(&repo, manifest);
        base_advanced_for_ship(&repo, "thing.txt", "theirs");
        script(
            &bin(&repo),
            "on-rebuild",
            &format!(
                "ls '{}' > '{}/reserved' 2>/dev/null",
                ns_dir(&repo).join("merge-reservations").display(),
                bin(&repo).display()
            ),
        );
        let mut args = unit_args("5");
        args.retain(|a| *a != "--merge" || merge);
        run_args(&repo, &path, &args).failure();
        let reserved = std::fs::read_to_string(bin(&repo).join("reserved")).unwrap();
        assert_eq!(reserved, "", "{manifest}");
    }
}

#[test]
fn a_reservation_left_by_a_crash_ends_when_the_unit_is_run_without_merging() {
    let repo = Repo::new();
    let path = plain(&repo, &Fakes::passing());
    run_args(&repo, &path, &["unit", "run", "5"]).success();
    let file = reservation(&repo, "5");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{\"order\":1}").unwrap();
    // At a gate the unit may still merge next.
    run_args(&repo, &path, &["unit", "run", "5", "--merge"]).success();
    assert!(file.exists());
    run_args(&repo, &path, &["unit", "run", "5"]).success();
    assert!(!file.exists());
}

#[test]
fn a_reservation_left_by_a_crash_ends_when_the_unit_is_run_with_reservations_off() {
    let repo = Repo::new();
    let path = plain(&repo, &Fakes::passing());
    run_args(&repo, &path, &["unit", "run", "5"]).success();
    let file = reservation(&repo, "5");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{\"order\":1}").unwrap();
    manifest_set(&repo, OFF);
    run_args(&repo, &path, &["unit", "run", "5", "--merge"]).success();
    assert!(!file.exists());
}

#[test]
fn a_bad_reserve_after_conflict_stops_ns_run_before_anything_runs() {
    let repo = Repo::new();
    let path = plain(&repo, &Fakes::passing());
    manifest_set(&repo, "[merge]\nreserve_after_conflict = \"no\"\n");
    let ran = run_args(&repo, &path, &unit_args("5")).failure();
    let err = String::from_utf8_lossy(&ran.get_output().stderr).into_owned();
    assert!(err.contains("merge.reserve_after_conflict"), "{err}");
    assert!(log(&repo).is_empty());
}

/// What a run prints of a wait for another unit, and what `ns unit wait` prints of it.
pub fn waited() -> (Vec<u8>, Vec<u8>) {
    let repo = Repo::new();
    let path = plain(&repo, &Fakes::passing());
    let six = reserving(&repo, &json!({"order": 1}));
    let mut five = start(&repo, &path, "5");
    wait_until(&mut [&mut five], "unit 5 waited for unit 6", || {
        waits_for(&repo, "5", 6)
    });
    let args = ["--since", "0", "--timeout", "60", "--on", "waits_for_unit"];
    let told = crate::wait::wait(&repo, &args).success();
    drop(six);
    let run = five.wait_with_output().unwrap();
    (run.stdout, told.get_output().stdout.clone())
}
