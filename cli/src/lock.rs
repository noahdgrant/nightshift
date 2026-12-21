//! A lock on a file in the repository's `ns` state directory, held until the process ends. The
//! operating system lets go of it when the process dies, so a crash leaves no lock behind. The
//! file is removed when the lock is let go, so finished units leave nothing in the directory.
//! The holder writes its process id and start time into the file, so `lock_holder` can say who
//! holds a lock without taking it.

use std::fs::{File, OpenOptions, TryLockError};
use std::marker::PhantomData;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::os::{self, Os};

/// Held for as long as it lives.
pub struct Lock {
    file: File,
    path: PathBuf,
    /// What the file says of who holds it.
    holder: Holder,
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Removed while still locked, so no one can take it between the two.
        let _ = std::fs::remove_file(&self.path);
        // Let go explicitly: a process another thread is starting may hold a copy of the
        // descriptor until it execs, and the lock lasts until every copy is closed.
        let _ = self.file.unlock();
    }
}

/// Takes the lock called `name` in `dir`, or fails at once when another process holds it.
/// `busy` is what the error says in that case.
pub fn lock_take(dir: &Path, name: &str, busy: &str) -> Result<Lock> {
    lock_open(dir, name, Some(busy))
}

/// The name of the lock held while a unit is worked on, by `ns unit run` or `ns unit grade`.
pub fn unit_lock_name(unit: &str) -> String {
    format!("unit-{unit}.lock")
}

/// A unit's lock, taken and not yet worked under, so the thread that takes it can hand it to the
/// one that does the work.
pub struct UnitHold {
    lock: Lock,
    stop: PathBuf,
}

/// The lock held while a unit is worked on. Holding it means catching `ns unit stop`, which finds
/// the holder through it: a stop asked of the unit kills the child it runs, with its group, and
/// none outlives the hold.
pub struct UnitLock {
    /// `None` once handed over, when the stop is left to the next hold of the unit.
    hold: Option<UnitHold>,
    /// The stop reaches the thread that armed it, so the lock stays on that thread.
    _on_this_thread: PhantomData<*const ()>,
}

impl UnitHold {
    /// Makes this thread the one that works on the unit and that a stop of it reaches.
    pub fn work(self) -> UnitLock {
        self.arm(&[])
    }

    /// Arms the stop of this hold, which also answers a stop that names one of `earlier`: holds of
    /// the unit this process let go of to work under this one.
    fn arm(self, earlier: &[Holder]) -> UnitLock {
        let stop = self.stop.clone();
        let mut asked: Vec<Holder> = earlier.to_vec();
        asked.push(self.lock.holder);
        // The record tells a stop asked of this hold from one left by an earlier hold.
        os::stop_arm(move || {
            std::fs::read_to_string(&stop)
                .is_ok_and(|text| holder_parse(&text).is_some_and(|h| asked.contains(&h)))
        });
        UnitLock {
            hold: Some(self),
            _on_this_thread: PhantomData,
        }
    }
}

impl UnitLock {
    /// Lets go of the lock and works under `next`, a hold of the same unit, which reads the same
    /// stop file. A stop asked of either, before or after, reaches the lock this returns: `ns unit
    /// stop` may have found the unit through this lock and have yet to write the file.
    pub fn hand_over(mut self, next: UnitHold) -> UnitLock {
        // Disarmed first, so this lock's drop never undoes the arm of `next`.
        os::stop_disarm();
        let earlier = self.hold.take().map(|hold| hold.lock.holder);
        next.arm(earlier.as_slice())
    }
}

impl Drop for UnitLock {
    // Runs before the lock is let go, so a stop that arrives after this changes nothing.
    fn drop(&mut self) {
        if let Some(hold) = &self.hold {
            os::stop_disarm();
            let _ = std::fs::remove_file(&hold.stop);
        }
    }
}

/// Takes the lock held while `unit` is worked on, or fails at once when another process holds it.
pub fn unit_lock_take(dir: &Path, unit: &str) -> Result<UnitLock> {
    Ok(unit_hold_take(os::get().as_ref(), dir, unit)?.work())
}

/// Takes the lock of `unit` for the thread that will work on it, or fails at once when another
/// process, or another thread of this one, holds it.
pub fn unit_hold_take(os: &dyn Os, dir: &Path, unit: &str) -> Result<UnitHold> {
    stoppable_take(
        os,
        dir,
        &unit_lock_name(unit),
        unit,
        &format!("unit {unit} is already being run"),
    )
}

/// Takes the lock called `name`, under which a stop asked of `unit` is caught.
pub fn stoppable_take(
    os: &dyn Os,
    dir: &Path,
    name: &str,
    unit: &str,
    busy: &str,
) -> Result<UnitHold> {
    // Caught before the lock's record names this process, so no stop meets the default action of
    // its signal, which would end `ns` and leave the child it runs alive in its own group.
    os.stop_catch()?;
    Ok(UnitHold {
        lock: lock_take(dir, name, busy)?,
        stop: dir.join(format!("unit-{unit}.stop")),
    })
}

/// Asks `holder`, found through a lock of `unit`, to stop the unit and nothing else it runs.
pub fn unit_stop_ask(os: &dyn Os, dir: &Path, unit: &str, holder: Holder) -> Result<()> {
    let path = dir.join(format!("unit-{unit}.stop"));
    // Written first: the signal makes the holder look.
    std::fs::write(&path, holder.record())
        .with_context(|| format!("cannot write {}", path.display()))?;
    os.process_kill(holder.pid)
}

/// Each unit whose lock some process holds, with its holder, lowest first.
pub fn units_running(dir: &Path) -> Result<Vec<(u64, Holder)>> {
    let mut running: Vec<(u64, Holder)> = names_list(dir)?
        .iter()
        .filter_map(|name| {
            let unit = name.strip_prefix("unit-")?.strip_suffix(".lock")?;
            Some((unit.parse().ok()?, lock_holder(dir, name)?))
        })
        .collect();
    running.sort_by_key(|(unit, _)| *unit);
    Ok(running)
}

/// The names of the files in `dir`, none when it does not exist.
pub fn names_list(dir: &Path) -> Result<Vec<String>> {
    match std::fs::read_dir(dir) {
        Ok(entries) => Ok(entries
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", dir.display())),
    }
}

/// Takes the lock called `name` in `dir`, waiting for as long as another process holds it.
pub fn lock_wait(dir: &Path, name: &str) -> Result<Lock> {
    lock_open(dir, name, None)
}

/// The process that holds a lock: its id and when it took the lock, in seconds since the epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Holder {
    pub pid: u32,
    pub since: u64,
}

impl Holder {
    /// The holder as the lock's file says it.
    fn record(self) -> String {
        format!("{} {}\n", self.pid, self.since)
    }
}

/// Who holds the lock called `name` in `dir`, or `None` when no process does. It takes nothing for
/// good and removes nothing, so a leftover file whose holder died reads as `None`: the operating
/// system's lock decides, never the pid in the file.
pub fn lock_holder(dir: &Path, name: &str) -> Option<Holder> {
    let path = dir.join(name);
    holder_probe(File::open(&path).ok()?, &path)
}

/// Who holds the lock on `file`, opened from `path`, as `lock_holder` says.
fn holder_probe(file: File, path: &Path) -> Option<Holder> {
    match file.try_lock_shared() {
        // Nobody holds it. Let go at once, not when `file` drops: a process another thread is
        // starting may hold a copy of the descriptor until it execs, and the shared lock lasts
        // until every copy is closed. `lock_take` steps past the instant it is held.
        Ok(()) => {
            let _ = file.unlock();
            None
        }
        Err(TryLockError::WouldBlock) => {
            // The holder writes its record just after it locks; give it a moment. A plain loop, not
            // `retry::retry`: this is a local read of an instant's gap, and that helper prints each
            // wait and doubles it, which would make a probe slow and noisy.
            for _ in 0..20 {
                if let Some(holder) = std::fs::read_to_string(path)
                    .ok()
                    .and_then(|text| holder_parse(&text))
                {
                    return Some(holder);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            None
        }
        Err(TryLockError::Error(_)) => None,
    }
}

fn holder_parse(text: &str) -> Option<Holder> {
    let (pid, since) = text.trim().split_once(' ')?;
    Some(Holder {
        pid: pid.parse().ok()?,
        since: since.parse().ok()?,
    })
}

/// Records this process as the holder of the lock on `file`.
fn holder_write(file: &File) -> Result<Holder> {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let holder = Holder {
        pid: std::process::id(),
        since,
    };
    file.set_len(0)?;
    file.write_all_at(holder.record().as_bytes(), 0)?;
    Ok(holder)
}

/// Takes the lock; when `busy` is set, a lock that is held fails with it instead of waiting.
fn lock_open(dir: &Path, name: &str, busy: Option<&str>) -> Result<Lock> {
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let path = dir.join(name);
    loop {
        // Not truncated: a refused attempt must leave the holder's record alone.
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .with_context(|| format!("cannot open {}", path.display()))?;
        match busy {
            Some(busy) => {
                // A `lock_holder` probe holds the lock for an instant; a few tries step past it. A
                // plain loop, not `retry::retry`, for the reason given in `lock_holder`.
                let mut tries = 0;
                loop {
                    match file.try_lock() {
                        Ok(()) => break,
                        Err(TryLockError::WouldBlock) if tries < 5 => {
                            tries += 1;
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        Err(TryLockError::WouldBlock) => bail!("{busy}"),
                        Err(TryLockError::Error(e)) => {
                            return Err(e)
                                .with_context(|| format!("cannot lock {}", path.display()))
                        }
                    }
                }
            }
            None => file
                .lock()
                .with_context(|| format!("cannot lock {}", path.display()))?,
        }
        // The holder before us removed the file we opened; what we hold is no lock. Try again.
        let same = std::fs::metadata(&path)
            .is_ok_and(|m| m.ino() == file.metadata().map_or(0, |f| f.ino()));
        if same {
            let holder =
                holder_write(&file).with_context(|| format!("cannot write {}", path.display()))?;
            return Ok(Lock { file, path, holder });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_is_held_until_it_is_dropped() {
        let tmp = tempfile::tempdir().unwrap();
        let first = lock_take(tmp.path(), "x.lock", "busy").unwrap();
        let err = lock_take(tmp.path(), "x.lock", "busy").err().unwrap();
        assert_eq!(err.to_string(), "busy");
        lock_take(tmp.path(), "y.lock", "busy").unwrap();
        drop(first);
        lock_take(tmp.path(), "x.lock", "busy").unwrap();
    }

    #[test]
    fn waiting_for_a_lock_takes_it_once_the_holder_lets_go() {
        let tmp = tempfile::tempdir().unwrap();
        let first = lock_take(tmp.path(), "x.lock", "busy").unwrap();
        let dir = tmp.path().to_path_buf();
        let waiter = std::thread::spawn(move || lock_wait(&dir, "x.lock").map(|_| ()));
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!waiter.is_finished());
        drop(first);
        waiter.join().unwrap().unwrap();
    }

    #[test]
    fn a_lock_let_go_leaves_no_file() {
        let tmp = tempfile::tempdir().unwrap();
        let lock = lock_take(tmp.path(), "x.lock", "busy").unwrap();
        assert!(tmp.path().join("x.lock").exists());
        drop(lock);
        assert!(!tmp.path().join("x.lock").exists());
    }

    fn since_now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    #[test]
    fn a_held_lock_reports_its_own_pid_and_when_it_was_taken() {
        let tmp = tempfile::tempdir().unwrap();
        let before = since_now();
        let _lock = lock_take(tmp.path(), "x.lock", "busy").unwrap();
        let holder = lock_holder(tmp.path(), "x.lock").unwrap();
        assert_eq!(holder.pid, std::process::id());
        assert!(holder.since >= before && holder.since <= since_now());
    }

    #[test]
    fn a_missing_or_released_lock_has_no_holder() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(lock_holder(tmp.path(), "x.lock"), None);
        drop(lock_take(tmp.path(), "x.lock", "busy").unwrap());
        assert_eq!(lock_holder(tmp.path(), "x.lock"), None);
    }

    #[test]
    fn a_leftover_file_with_a_record_but_no_holder_reads_as_none_and_stays() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("x.lock");
        std::fs::write(&path, "4242 100\n").unwrap();
        assert_eq!(lock_holder(tmp.path(), "x.lock"), None);
        assert!(path.exists());
    }

    #[test]
    fn probing_never_stops_a_take_and_never_blocks_the_holder() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let prober = {
            let (dir, stop) = (dir.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    lock_holder(&dir, "x.lock");
                }
            })
        };
        for _ in 0..200 {
            drop(lock_take(&dir, "x.lock", "busy").unwrap());
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        prober.join().unwrap();
    }

    #[test]
    fn a_refused_take_leaves_the_holders_record() {
        let tmp = tempfile::tempdir().unwrap();
        let _lock = lock_take(tmp.path(), "x.lock", "busy").unwrap();
        let before = std::fs::read_to_string(tmp.path().join("x.lock")).unwrap();
        assert!(lock_take(tmp.path(), "x.lock", "busy").is_err());
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("x.lock")).unwrap(),
            before
        );
        assert!(before.starts_with(&std::process::id().to_string()));
    }

    #[test]
    fn a_held_lock_with_a_junk_or_empty_record_reads_as_none() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("x.lock");
        let file = File::create(&path).unwrap();
        file.lock().unwrap();
        assert_eq!(lock_holder(tmp.path(), "x.lock"), None);
        file.write_all_at(b"junk", 0).unwrap();
        assert_eq!(lock_holder(tmp.path(), "x.lock"), None);
    }

    #[test]
    fn a_take_steps_past_a_probe_that_holds_the_lock_for_an_instant() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("x.lock");
        let probe = File::create(&path).unwrap();
        probe.lock_shared().unwrap();
        let dir = tmp.path().to_path_buf();
        let (started, wait) = std::sync::mpsc::channel();
        let taker = std::thread::spawn(move || {
            started.send(()).unwrap();
            lock_take(&dir, "x.lock", "busy").map(|_| ())
        });
        wait.recv().unwrap();
        probe.unlock().unwrap();
        taker.join().unwrap().unwrap();
    }

    #[test]
    fn a_stop_reaches_only_the_unit_it_names_of_those_a_process_runs() {
        use std::sync::mpsc;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (armed, wait_armed) = mpsc::channel();
        std::thread::scope(|scope| {
            // Each thread says it is armed, then says after a go whether it was stopped.
            let worker = |unit: &'static str| {
                let hold = unit_hold_take(os::get().as_ref(), dir, unit).unwrap();
                let (go, wait_go) = mpsc::channel::<()>();
                let armed = armed.clone();
                let thread = scope.spawn(move || {
                    let _lock = hold.work();
                    armed.send(()).unwrap();
                    wait_go.recv().unwrap();
                    os::stop_requested()
                });
                (go, thread)
            };
            let (go_one, one) = worker("1");
            let (go_two, two) = worker("2");
            wait_armed.recv().unwrap();
            wait_armed.recv().unwrap();
            let holder = lock_holder(dir, &unit_lock_name("2")).unwrap();
            unit_stop_ask(os::get().as_ref(), dir, "2", holder).unwrap();
            // The signal is handled at some instant after it is sent; unit 2 is asked until then.
            os::stop_arm(|| true);
            while os::stop_requested().is_none() {
                std::thread::yield_now();
            }
            os::stop_disarm();
            go_one.send(()).unwrap();
            go_two.send(()).unwrap();
            assert_eq!(one.join().unwrap(), None);
            assert_eq!(two.join().unwrap(), Some(os::Stop::ByRequest));
        });
        // Nothing of the stop is left for the next run of the unit.
        assert!(!dir.join("unit-2.stop").exists());
    }

    #[test]
    fn a_stop_left_for_an_earlier_hold_does_not_stop_a_later_one() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("unit-1.stop"), "4242 100\n").unwrap();
        let holder = Holder {
            pid: std::process::id(),
            since: 0,
        };
        let lock = unit_lock_take(tmp.path(), "1").unwrap();
        // For another unit, which only makes this process look.
        unit_stop_ask(os::get().as_ref(), tmp.path(), "9", holder).unwrap();
        assert_eq!(os::stop_requested(), None);
        drop(lock);
    }

    #[test]
    fn a_lock_handed_over_leaves_a_stop_of_the_unit_for_its_next_hold() {
        let tmp = tempfile::tempdir().unwrap();
        let real = os::get();
        let first = stoppable_take(real.as_ref(), tmp.path(), "first.lock", "1", "busy")
            .unwrap()
            .work();
        let next = unit_hold_take(real.as_ref(), tmp.path(), "1").unwrap();
        let holder = lock_holder(tmp.path(), &unit_lock_name("1")).unwrap();
        unit_stop_ask(real.as_ref(), tmp.path(), "1", holder).unwrap();
        let lock = first.hand_over(next);
        assert!(!tmp.path().join("first.lock").exists());
        assert!(tmp.path().join("unit-1.stop").exists());
        // The signal is handled at some instant after it is sent.
        while os::stop_requested().is_none() {
            std::thread::yield_now();
        }
        drop(lock);
        assert!(!tmp.path().join("unit-1.stop").exists());
        assert_eq!(os::stop_requested(), None);
    }

    #[test]
    fn the_units_running_are_those_whose_lock_is_held() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(units_running(&tmp.path().join("none")).unwrap().is_empty());
        std::fs::write(tmp.path().join("unit-4.lock"), "4242 100\n").unwrap();
        let _ten = lock_take(tmp.path(), "unit-10.lock", "busy").unwrap();
        let _two = lock_take(tmp.path(), "unit-2.lock", "busy").unwrap();
        let _other = lock_take(tmp.path(), "merge.lock", "busy").unwrap();
        let units: Vec<u64> = units_running(tmp.path())
            .unwrap()
            .iter()
            .map(|(unit, _)| *unit)
            .collect();
        assert_eq!(units, [2, 10]);
    }

    #[test]
    fn a_dropped_lock_is_free_while_a_copy_of_its_descriptor_lives() {
        let tmp = tempfile::tempdir().unwrap();
        let lock = lock_take(tmp.path(), "x.lock", "busy").unwrap();
        // A clone shares the lock, as a copy a forked child inherits does.
        let copy = lock.file.try_clone().unwrap();
        // Opened before the drop removes the file, so it names the file the lock was on.
        let other = File::open(tmp.path().join("x.lock")).unwrap();
        drop(lock);
        other.try_lock().unwrap();
        drop(copy);
    }

    #[test]
    fn a_probe_lets_go_while_a_copy_of_its_descriptor_lives() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("x.lock");
        std::fs::write(&path, "").unwrap();
        let probe = File::open(&path).unwrap();
        let copy = probe.try_clone().unwrap();
        assert_eq!(holder_probe(probe, &path), None);
        File::open(&path).unwrap().try_lock().unwrap();
        drop(copy);
    }

    #[test]
    fn a_take_refused_by_a_real_holder_says_busy_after_its_tries() {
        let tmp = tempfile::tempdir().unwrap();
        let _lock = lock_take(tmp.path(), "x.lock", "already being run").unwrap();
        let err = lock_take(tmp.path(), "x.lock", "already being run")
            .err()
            .unwrap();
        assert_eq!(err.to_string(), "already being run");
    }
}
