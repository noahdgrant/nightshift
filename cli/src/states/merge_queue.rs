//! A unit that lost its merge to a rebase conflict holds a reservation, so that it merges next. It
//! is written under the merge lock and looked for under it too, so no unit merges past a
//! reservation it did not see.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::Context;
use crate::forge::ChangeState;
use crate::lock::{self, Lock};
use crate::loose::{self, plain};
use crate::notify::{self, Move};
use crate::runlog::{self, RunLog};
use crate::workspace;

const MERGE_LOCK: &str = "merge.lock";

/// Each look reads only local files; the forge is asked as often as `ship` looks at checks.
const LOOK: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reservation {
    pub unit: u64,
    order: u64,
    /// The change request of the unit's branch that had already ended when the reservation was
    /// made, as an earlier run of the unit leaves one. It does not end the reservation.
    ended_before: Option<u64>,
}

pub struct Reservations {
    state_dir: PathBuf,
}

impl Reservations {
    pub fn of(state_dir: &Path) -> Reservations {
        Reservations {
            state_dir: state_dir.to_path_buf(),
        }
    }

    fn dir(&self) -> PathBuf {
        self.state_dir.join("merge-reservations")
    }

    fn path(&self, unit: u64) -> PathBuf {
        self.dir().join(format!("{unit}.json"))
    }

    /// The caller holds the merge lock.
    fn add(&self, unit: u64, ended_before: Option<u64>) -> Result<()> {
        let held = self.list()?;
        if held.iter().any(|r| r.unit == unit) {
            return Ok(());
        }
        let last = held.iter().map(|r| r.order).max().unwrap_or(0);
        let order = last
            .checked_add(1)
            .with_context(|| format!("no reservation can come after number {last}"))?;
        std::fs::create_dir_all(self.dir())?;
        let path = self.path(unit);
        // Renamed into place, so a unit that looks at the same moment never reads half of it.
        let tmp = path.with_extension("tmp");
        let kept = ReservationKept {
            order,
            ended_before,
        };
        std::fs::write(&tmp, serde_json::to_string(&kept)?)
            .with_context(|| format!("cannot write {}", tmp.display()))?;
        std::fs::rename(&tmp, &path).with_context(|| format!("cannot write {}", path.display()))
    }

    pub fn remove(&self, unit: u64) -> Result<()> {
        let path = self.path(unit);
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(e).with_context(|| format!("cannot remove {}", path.display()))
            }
            Ok(()) | Err(_) => Ok(()),
        }
    }

    fn list(&self) -> Result<Vec<Reservation>> {
        let entries = match std::fs::read_dir(self.dir()) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => {
                return Err(e).with_context(|| format!("cannot read {}", self.dir().display()))
            }
        };
        Ok(entries
            .filter_map(|entry| reservation_read(&entry.ok()?.path()))
            .collect())
    }

    fn ahead_of(&self, unit: u64) -> Result<Option<Reservation>> {
        let place = |r: &Reservation| (r.order, r.unit);
        let all = self.list()?;
        let own = all.iter().find(|r| r.unit == unit).map(place);
        let mut ahead: Vec<Reservation> = all
            .into_iter()
            .filter(|r| r.unit != unit && own.is_none_or(|own| place(r) < own))
            .collect();
        ahead.sort_by_key(place);
        Ok(ahead.into_iter().find(|r| {
            let name = lock::unit_lock_name(&r.unit.to_string());
            lock::lock_holder(&self.state_dir, &name).is_some()
        }))
    }
}

/// What the file of a reservation holds. Its name is the unit.
#[derive(Serialize, Deserialize)]
struct ReservationKept {
    order: u64,
    #[serde(default, deserialize_with = "plain")]
    ended_before: Option<u64>,
}

fn reservation_read(path: &Path) -> Option<Reservation> {
    if path.extension()? != "json" {
        return None;
    }
    let kept: ReservationKept = loose::parse(std::fs::read(path).ok()?)?;
    Some(Reservation {
        unit: path.file_stem()?.to_str()?.parse().ok()?,
        order: kept.order,
        ended_before: kept.ended_before,
    })
}

/// A failure is not raised: the conflict is to be resolved either way.
pub(super) fn reserve(ctx: &Context, root: &Path) {
    let reserved = || -> Result<()> {
        let branch = workspace::locate(root, &ctx.unit.to_string())?.branch;
        let ended_before = match ctx.forge.change_request_get(root, &branch)? {
            Some(cr) if cr.state != ChangeState::Open => Some(cr.number),
            Some(_) | None => None,
        };
        Reservations::of(&ctx.vcs.state_dir_find(root)?).add(ctx.unit, ended_before)
    };
    if let Err(e) = reserved() {
        eprintln!("ns: cannot reserve the next merge for the unit: {e:#}");
    }
}

/// A failure is not raised, for the merge is made; the end of the run tries again.
pub(super) fn release(ctx: &Context, root: &Path) {
    let released = || Reservations::of(&ctx.vcs.state_dir_find(root)?).remove(ctx.unit);
    if let Err(e) = released() {
        eprintln!("ns: {e:#}");
    }
}

pub(super) fn lock_take(ctx: &Context, root: &Path) -> Result<Lock> {
    let state_dir = ctx.vcs.state_dir_find(root)?;
    if !ctx.ship.reserve_after_conflict {
        return lock::lock_wait(&state_dir, MERGE_LOCK);
    }
    let reservations = Reservations::of(&state_dir);
    let mut waits_for = None;
    let mut asked: Option<Instant> = None;
    loop {
        let Some(ahead) = reservations.ahead_of(ctx.unit)? else {
            let lock = lock::lock_wait(&state_dir, MERGE_LOCK)?;
            if reservations.ahead_of(ctx.unit)?.is_some() {
                continue;
            }
            if waits_for.is_some() {
                waits_for_note(ctx, root, None)?;
            }
            return Ok(lock);
        };
        if waits_for != Some(ahead.unit) {
            waits_for = Some(ahead.unit);
            asked = None;
            waits_for_note(ctx, root, waits_for)?;
            waits_for_tell(ctx, root, ahead.unit)?;
        }
        if asked.is_none_or(|at| at.elapsed() >= ctx.ship.poll) {
            asked = Some(Instant::now());
            match closed(ctx, root, &ahead) {
                Ok(true) => {
                    reservations.remove(ahead.unit)?;
                    continue;
                }
                Ok(false) => {}
                Err(e) => eprintln!(
                    "ns: cannot see whether unit {} was closed, so it is still waited for: {e:#}",
                    ahead.unit
                ),
            }
        }
        ctx.os.sleep(LOOK)?;
    }
}

fn closed(ctx: &Context, root: &Path, reservation: &Reservation) -> Result<bool> {
    if ctx.forge.unit_get(root, reservation.unit)?.closed {
        return Ok(true);
    }
    let branch = workspace::locate(root, &reservation.unit.to_string())?.branch;
    Ok(ctx
        .forge
        .change_request_get(root, &branch)?
        .is_some_and(|cr| {
            cr.state != ChangeState::Open && Some(cr.number) != reservation.ended_before
        }))
}

fn waits_for_note(ctx: &Context, root: &Path, other: Option<u64>) -> Result<()> {
    let event = json!({
        "unit": ctx.unit.to_string(),
        "state": "ship",
        "waits_for": other,
    });
    println!("{}", runlog::event_printed(&event));
    RunLog::open(ctx.vcs.as_ref(), root)?.append(&event)
}

fn waits_for_tell(ctx: &Context, root: &Path, other: u64) -> Result<()> {
    let log = RunLog::open(ctx.vcs.as_ref(), root)?;
    let found = notify::unit_find(ctx.forge.as_ref(), root, ctx.unit);
    let reason = format!(
        "unit {other} merges next: it passed review and a rebase conflict sent it back to build"
    );
    let facts = notify::Facts::Unit {
        unit: ctx.unit,
        title: &found.title,
        state: "ship",
        reason: &reason,
        url: &found.url,
    };
    notify::notify(ctx.os.as_ref(), &log, None, Move::WaitsForUnit, &facts);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Running {
        tmp: tempfile::TempDir,
        _locks: Vec<Lock>,
    }

    fn running(units: &[u64]) -> Running {
        let tmp = tempfile::tempdir().unwrap();
        let locks = units
            .iter()
            .map(|u| {
                let name = lock::unit_lock_name(&u.to_string());
                lock::lock_take(tmp.path(), &name, "busy").unwrap()
            })
            .collect();
        Running { tmp, _locks: locks }
    }

    fn waited_for(reservations: &Reservations, unit: u64) -> Option<u64> {
        reservations.ahead_of(unit).unwrap().map(|r| r.unit)
    }

    #[test]
    fn with_no_reservation_no_unit_waits() {
        let state = running(&[5]);
        assert_eq!(waited_for(&Reservations::of(state.tmp.path()), 5), None);
    }

    #[test]
    fn every_unit_but_the_one_that_reserved_waits_until_it_is_removed() {
        let state = running(&[5]);
        let reservations = Reservations::of(state.tmp.path());
        reservations.add(5, None).unwrap();
        assert_eq!(waited_for(&reservations, 6), Some(5));
        assert_eq!(waited_for(&reservations, 5), None);
        reservations.remove(5).unwrap();
        assert_eq!(waited_for(&reservations, 6), None);
        reservations.remove(5).unwrap();
    }

    #[test]
    fn units_that_all_reserved_merge_in_the_order_they_did_and_never_wait_for_each_other() {
        let state = running(&[5, 9]);
        let reservations = Reservations::of(state.tmp.path());
        reservations.add(9, None).unwrap();
        reservations.add(5, None).unwrap();
        // A second conflict keeps the place the first one earned.
        reservations.add(9, None).unwrap();
        assert_eq!(waited_for(&reservations, 9), None);
        assert_eq!(waited_for(&reservations, 5), Some(9));
        assert_eq!(waited_for(&reservations, 7), Some(9));
    }

    #[test]
    fn a_reservation_with_the_highest_number_has_none_after_it() {
        let state = running(&[5, 9]);
        let reservations = Reservations::of(state.tmp.path());
        reservations.add(9, None).unwrap();
        let last = json!({"order": u64::MAX, "ended_before": null}).to_string();
        std::fs::write(reservations.path(9), last).unwrap();
        let error = reservations.add(5, None).unwrap_err().to_string();
        assert!(error.contains("no reservation can come after"), "{error}");
        assert_eq!(waited_for(&reservations, 5), Some(9));
    }

    #[test]
    fn a_reservation_of_a_unit_no_process_runs_stops_no_one_until_it_runs_again() {
        let state = running(&[6]);
        let reservations = Reservations::of(state.tmp.path());
        reservations.add(5, None).unwrap();
        reservations.add(6, None).unwrap();
        assert_eq!(waited_for(&reservations, 7), Some(6));
        assert_eq!(waited_for(&reservations, 6), None);
        let _resumed = lock::lock_take(state.tmp.path(), "unit-5.lock", "busy").unwrap();
        assert_eq!(waited_for(&reservations, 7), Some(5));
        assert_eq!(waited_for(&reservations, 6), Some(5));
    }

    #[test]
    fn a_file_that_is_no_reservation_stops_no_one() {
        let state = running(&[5, 6]);
        let dir = state.tmp.path().join("merge-reservations");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("5.json"), "{\"ord").unwrap();
        std::fs::write(dir.join("6.tmp"), "{\"order\":1}").unwrap();
        std::fs::write(dir.join("notes.json"), "{\"order\":1}").unwrap();
        assert_eq!(waited_for(&Reservations::of(state.tmp.path()), 7), None);
    }
}
