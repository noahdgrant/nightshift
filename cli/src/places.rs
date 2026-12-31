//! A unit has a place while a process holds its lock. One that waits holds a ticket, a lock in the
//! same directory, so a process that dies gives up its place and its turn.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use crate::lock::{self, Holder, UnitHold, UnitLock};
use crate::numbers::float;
use crate::os::{self, Os};
use crate::{leftover, manifest, workspace};

/// Held while places are counted and taken, so two units never take the last.
const PLACES_LOCK: &str = "places.lock";

pub const POLL: Duration = Duration::from_secs(1);

pub struct Places {
    state_dir: PathBuf,
    max_running: usize,
    floor: Option<DiskFloor>,
}

struct DiskFloor {
    bytes: u64,
    workspaces: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wait {
    /// Every place is taken by `running`, or kept for `ahead`, the units that began to wait
    /// earlier.
    Place {
        running: Vec<u64>,
        ahead: Vec<u64>,
    },
    Disk {
        free: u64,
        needed: u64,
    },
}

impl Wait {
    pub fn event(&self) -> Value {
        match self {
            Wait::Place { running, ahead } => {
                json!({ "waits_for_place": running, "ahead": ahead })
            }
            Wait::Disk { free, needed } => json!({ "waits_for_disk": needed, "free": free }),
        }
    }

    pub fn describe(&self) -> String {
        let units = |units: &[u64]| {
            let named: Vec<String> = units.iter().map(|u| format!("unit {u}")).collect();
            named.join(", ")
        };
        match self {
            Wait::Place { running, ahead } => {
                let mut text = "`[run] max_running` units run in this repository".to_string();
                if !running.is_empty() {
                    text = format!("{text}: {}", units(running));
                }
                if !ahead.is_empty() {
                    text = format!("{text}; first in line: {}", units(ahead));
                }
                text
            }
            Wait::Disk { free, needed } => format!(
                "the disk has {:.1}G free, below the {:.1}G of `[run] min_free_disk`",
                gigabytes(*free),
                gigabytes(*needed)
            ),
        }
    }

    /// The free space changes all the time, and only that it is too low is news.
    pub fn same_news(&self, other: &Wait) -> bool {
        match (self, other) {
            (Wait::Disk { .. }, Wait::Disk { .. }) => true,
            (Wait::Place { .. }, Wait::Place { .. }) => self == other,
            (Wait::Place { .. }, Wait::Disk { .. }) | (Wait::Disk { .. }, Wait::Place { .. }) => {
                false
            }
        }
    }
}

fn gigabytes(bytes: u64) -> f64 {
    float(bytes) / 1024_f64.powi(3)
}

pub enum Asked {
    Taken(UnitHold),
    Waits(Wait),
    /// Some process already runs the unit, or waits to run it.
    Busy,
}

struct Ticket {
    n: u64,
    unit: u64,
    holder: Holder,
}

/// Its lock lets a stop asked of the unit reach it as it does a running one.
struct OwnTicket {
    n: u64,
    lock: UnitLock,
}

impl Places {
    pub fn read(root: &Path, state_dir: &Path) -> Result<Places> {
        let floor = manifest::min_free_disk_read(root)?
            .map(|bytes| {
                Ok::<_, anyhow::Error>(DiskFloor {
                    bytes,
                    workspaces: workspace::dir_find(root)?,
                })
            })
            .transpose()?;
        Ok(Places {
            state_dir: state_dir.to_path_buf(),
            max_running: manifest::max_running_read(root)?,
            floor,
        })
    }

    /// Each unit of `kept` counts as running, also once it let go of its lock.
    pub fn wait_find(&self, os: &dyn Os, kept: &HashSet<u64>) -> Result<Option<Wait>> {
        let _lock = lock::lock_wait(&self.state_dir, PLACES_LOCK)?;
        self.wait_for(os, None, kept)
    }

    pub fn units_busy(&self) -> Result<Vec<u64>> {
        let running = lock::units_running(&self.state_dir)?;
        let waiting = tickets_list(&self.state_dir)?;
        Ok(running
            .iter()
            .map(|(unit, _)| *unit)
            .chain(waiting.iter().map(|t| t.unit))
            .collect())
    }

    pub fn place_take(&self, os: &dyn Os, unit: u64) -> Result<Asked> {
        let _lock = lock::lock_wait(&self.state_dir, PLACES_LOCK)?;
        if self.units_busy()?.contains(&unit) {
            return Ok(Asked::Busy);
        }
        self.place_ask(os, unit, None)
    }

    pub fn place_wait(
        &self,
        os: &dyn Os,
        unit: u64,
        say: &mut dyn FnMut(&Wait) -> Result<()>,
    ) -> Result<UnitLock> {
        let mut ticket = None;
        let mut said: Option<Wait> = None;
        loop {
            let wait = match self.place_or_ticket(os, unit, &mut ticket)? {
                Asked::Taken(hold) => return place_start(hold, ticket),
                Asked::Waits(wait) => wait,
                Asked::Busy if self.running(unit) => bail!("unit {unit} is already being run"),
                Asked::Busy => bail!("unit {unit} already waits for a place"),
            };
            if !said.as_ref().is_some_and(|s| s.same_news(&wait)) {
                say(&wait)?;
                said = Some(wait);
            }
            os.sleep(POLL)?;
        }
    }

    /// Both under one hold of the lock, so no unit that asks later gets ahead of it.
    fn place_or_ticket(
        &self,
        os: &dyn Os,
        unit: u64,
        ticket: &mut Option<OwnTicket>,
    ) -> Result<Asked> {
        let _lock = lock::lock_wait(&self.state_dir, PLACES_LOCK)?;
        if ticket.is_none() && self.units_busy()?.contains(&unit) {
            return Ok(Asked::Busy);
        }
        let asked = self.place_ask(os, unit, ticket.as_ref().map(|t| t.n))?;
        if ticket.is_none() && matches!(asked, Asked::Waits(_)) {
            *ticket = Some(self.ticket_take(os, unit)?);
        }
        Ok(asked)
    }

    /// The caller holds the lock on the places.
    fn place_ask(&self, os: &dyn Os, unit: u64, ticket: Option<u64>) -> Result<Asked> {
        if let Some(wait) = self.wait_for(os, ticket, &HashSet::new())? {
            return Ok(Asked::Waits(wait));
        }
        let id = unit.to_string();
        match lock::unit_hold_take(os, &self.state_dir, &id) {
            Ok(hold) => Ok(Asked::Taken(hold)),
            // `ns unit grade` and `ns workspace prune` take the unit's lock and no place first.
            Err(_) if self.running(unit) => Ok(Asked::Busy),
            Err(e) => Err(e),
        }
    }

    fn running(&self, unit: u64) -> bool {
        let name = lock::unit_lock_name(&unit.to_string());
        lock::lock_holder(&self.state_dir, &name).is_some()
    }

    fn wait_for(&self, os: &dyn Os, own: Option<u64>, kept: &HashSet<u64>) -> Result<Option<Wait>> {
        let mut running: BTreeSet<u64> = kept.iter().copied().collect();
        let locked = lock::units_running(&self.state_dir)?;
        running.extend(locked.iter().map(|(unit, _)| unit));
        let ahead: Vec<u64> = tickets_list(&self.state_dir)?
            .iter()
            .filter(|t| own.is_none_or(|own| t.n < own))
            .map(|t| t.unit)
            .collect();
        if running.len().saturating_add(ahead.len()) >= self.max_running {
            return Ok(Some(Wait::Place {
                running: running.into_iter().collect(),
                ahead,
            }));
        }
        let Some(floor) = &self.floor else {
            return Ok(None);
        };
        let free = os.disk_free(&floor.workspaces)?;
        Ok((free < floor.bytes).then_some(Wait::Disk {
            free,
            needed: floor.bytes,
        }))
    }

    /// The caller holds the lock on the places.
    fn ticket_take(&self, os: &dyn Os, unit: u64) -> Result<OwnTicket> {
        for name in lock::names_list(&self.state_dir)? {
            // These are what a process killed while it waited left: tickets are only made under the
            // lock.
            if ticket_parse(&name).is_some() && lock::lock_holder(&self.state_dir, &name).is_none()
            {
                leftover::file_sweep(&self.state_dir.join(&name));
            }
        }
        let last = tickets_list(&self.state_dir)?.last().map_or(0, |t| t.n);
        let n = last
            .checked_add(1)
            .with_context(|| format!("no ticket can come after place {last}"))?;
        let name = format!("place-{n}-{unit}.ticket");
        let id = unit.to_string();
        let hold = lock::stoppable_take(os, &self.state_dir, &name, &id, "the ticket is taken")?;
        Ok(OwnTicket {
            n,
            lock: hold.work(),
        })
    }
}

/// A stop asked at any instant since the unit took the ticket ends the start or reaches the lock.
fn place_start(hold: UnitHold, ticket: Option<OwnTicket>) -> Result<UnitLock> {
    let lock = match ticket {
        Some(ticket) => ticket.lock.hand_over(hold),
        None => hold.work(),
    };
    if let Some(stop) = os::stop_requested() {
        return Err(os::Stopped(stop).into());
    }
    Ok(lock)
}

pub fn waiting_holder(state_dir: &Path, unit: u64) -> Result<Option<Holder>> {
    Ok(units_waiting(state_dir)?
        .into_iter()
        .find(|(waiting, _)| *waiting == unit)
        .map(|(_, holder)| holder))
}

pub fn units_waiting(state_dir: &Path) -> Result<Vec<(u64, Holder)>> {
    Ok(tickets_list(state_dir)?
        .into_iter()
        .map(|t| (t.unit, t.holder))
        .collect())
}

fn tickets_list(state_dir: &Path) -> Result<Vec<Ticket>> {
    let mut tickets: Vec<Ticket> = lock::names_list(state_dir)?
        .iter()
        .filter_map(|name| {
            let (n, unit) = ticket_parse(name)?;
            Some(Ticket {
                n,
                unit,
                holder: lock::lock_holder(state_dir, name)?,
            })
        })
        .collect();
    tickets.sort_by_key(|t| t.n);
    Ok(tickets)
}

fn ticket_parse(name: &str) -> Option<(u64, u64)> {
    let (n, unit) = name
        .strip_prefix("place-")?
        .strip_suffix(".ticket")?
        .split_once('-')?;
    Some((n.parse().ok()?, unit.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::process::{Child, Command, Stdio};
    use std::rc::Rc;

    use chrono::{DateTime, Local};

    use super::*;
    use crate::os::{Finished, Installed, Runner, RunnerState, RunnerStop, Streamed};

    /// Its sleep returns at once, after it did what a test has happen during the wait: `during`
    /// gets how many waits there were before.
    struct Steps<'a> {
        free: Rc<Cell<u64>>,
        disk_reads: Cell<usize>,
        sleeps: Cell<usize>,
        during: RefCell<Box<dyn FnMut(usize) + 'a>>,
    }

    impl<'a> Steps<'a> {
        fn new(during: impl FnMut(usize) + 'a) -> Steps<'a> {
            Steps {
                free: Rc::default(),
                disk_reads: Cell::new(0),
                sleeps: Cell::new(0),
                during: RefCell::new(Box::new(during)),
            }
        }
    }

    impl Os for Steps<'_> {
        fn script_commands(&self, _: &str) -> Vec<Vec<String>> {
            unreachable!()
        }
        fn disk_free(&self, path: &Path) -> Result<u64> {
            assert_eq!(path, Path::new("/repo.workspaces"));
            self.disk_reads.set(self.disk_reads.get().strict_add(1));
            Ok(self.free.get())
        }
        fn interrupt_catch(&self) -> Result<crate::os::Interrupts> {
            unreachable!()
        }
        fn stop_catch(&self) -> Result<()> {
            os::get().stop_catch()
        }
        fn process_kill(&self, _: u32) -> Result<()> {
            unreachable!()
        }
        fn runner_stop_catch(&self) -> Result<()> {
            unreachable!()
        }
        fn runner_stop(&self, _: u32, _: RunnerStop) -> Result<()> {
            unreachable!()
        }
        fn group_run(
            &self,
            _: std::process::Command,
            _: &[u8],
            _: std::time::Duration,
        ) -> anyhow::Result<crate::os::Finished> {
            unreachable!()
        }
        fn process_stream(
            &self,
            _: Command,
            _: &[u8],
            _: Duration,
            _: Duration,
            _: &mut dyn FnMut(Streamed) -> std::ops::ControlFlow<()>,
        ) -> Result<Finished> {
            unreachable!()
        }
        fn process_interact(&self, _: Command) -> Result<bool> {
            unreachable!()
        }
        fn process_replace(&self, _: Command) -> anyhow::Error {
            unreachable!()
        }
        fn shell_command(&self, _: &str) -> Command {
            unreachable!()
        }
        fn time_now(&self) -> DateTime<Local> {
            unreachable!()
        }
        fn sleep(&self, _: Duration) -> Result<()> {
            let before = self.sleeps.get();
            self.sleeps.set(before.strict_add(1));
            (self.during.borrow_mut())(before);
            match os::stop_requested() {
                Some(stop) => Err(os::Stopped(stop).into()),
                None => Ok(()),
            }
        }
        fn runner_install(&self, _: &Runner) -> Result<Installed> {
            unreachable!()
        }
        fn runner_remove(&self, _: &Path) -> Result<bool> {
            unreachable!()
        }
        fn runner_check(&self, _: &Runner) -> Result<RunnerState> {
            unreachable!()
        }
    }

    fn places(dir: &Path, max_running: usize, floor: Option<u64>) -> Places {
        Places {
            state_dir: dir.to_path_buf(),
            max_running,
            floor: floor.map(|bytes| DiskFloor {
                bytes,
                workspaces: PathBuf::from("/repo.workspaces"),
            }),
        }
    }

    fn held(dir: &Path, unit: &str) -> UnitHold {
        lock::unit_hold_take(os::get().as_ref(), dir, unit).unwrap()
    }

    fn place(running: &[u64], ahead: &[u64]) -> Wait {
        Wait::Place {
            running: running.to_vec(),
            ahead: ahead.to_vec(),
        }
    }

    fn waited(places: &Places, os: &dyn Os, unit: u64) -> (Result<UnitLock>, Vec<Wait>) {
        let mut said = Vec::new();
        let lock = places.place_wait(os, unit, &mut |wait| {
            said.push(wait.clone());
            Ok(())
        });
        (lock, said)
    }

    #[test]
    fn a_free_place_is_taken_at_once_and_the_disk_is_not_looked_at() {
        let tmp = tempfile::tempdir().unwrap();
        let os = Steps::new(|_| panic!("waited"));
        let (lock, said) = waited(&places(tmp.path(), 1, None), &os, 1);
        assert!(said.is_empty());
        assert_eq!(os.disk_reads.get(), 0);
        assert!(lock::lock_holder(tmp.path(), "unit-1.lock").is_some());
        drop(lock);
    }

    #[test]
    fn a_unit_past_the_limit_names_those_that_run_and_starts_when_one_ends() {
        let tmp = tempfile::tempdir().unwrap();
        let mut five = Some(held(tmp.path(), "5"));
        let _six = held(tmp.path(), "6");
        let os = Steps::new(move |waits| {
            if waits == 2 {
                drop(five.take());
            }
        });
        let (lock, said) = waited(&places(tmp.path(), 2, None), &os, 7);
        assert_eq!(said, [place(&[5, 6], &[])]);
        assert_eq!(os.sleeps.get(), 3);
        assert_eq!(
            lock::units_running(tmp.path())
                .unwrap()
                .iter()
                .map(|(unit, _)| *unit)
                .collect::<Vec<_>>(),
            [6, 7]
        );
        assert!(tickets_list(tmp.path()).unwrap().is_empty());
        drop(lock);
    }

    fn process_holding(dir: &Path, name: &str) -> Child {
        // The shell becomes `cat`, which keeps the descriptor and so the lock until it dies.
        let mut child = Command::new("sh")
            .args(["-c", "exec 9>\"$0\"; flock 9; echo held; exec cat"])
            .arg(dir.join(name))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(
            &mut std::io::BufReader::new(child.stdout.as_mut().unwrap()),
            &mut line,
        )
        .unwrap();
        std::fs::write(dir.join(name), format!("{} 100\n", child.id())).unwrap();
        child
    }

    #[test]
    fn a_process_that_is_killed_frees_its_place_and_its_turn() {
        let tmp = tempfile::tempdir().unwrap();
        let mut holders = [
            process_holding(tmp.path(), "unit-5.lock"),
            process_holding(tmp.path(), "place-1-6.ticket"),
        ]
        .into_iter();
        let os = Steps::new(move |_| {
            let mut killed = holders.next().unwrap();
            killed.kill().unwrap();
            killed.wait().unwrap();
        });
        let (lock, said) = waited(&places(tmp.path(), 1, None), &os, 7);
        assert!(lock.is_ok());
        assert_eq!(said, [place(&[5], &[6]), place(&[], &[6])]);
    }

    #[test]
    fn units_that_wait_start_in_the_order_they_began_to() {
        let tmp = tempfile::tempdir().unwrap();
        let places = places(tmp.path(), 1, None);
        let real = os::get();
        let mut five = Some(held(tmp.path(), "5"));
        let mut first = None;
        let taken = places
            .place_or_ticket(real.as_ref(), 9, &mut first)
            .unwrap();
        assert!(matches!(taken, Asked::Waits(ref w) if *w == place(&[5], &[])));
        let mut second = None;
        let taken = places
            .place_or_ticket(real.as_ref(), 7, &mut second)
            .unwrap();
        assert!(matches!(taken, Asked::Waits(ref w) if *w == place(&[5], &[9])));
        five.take();
        let taken = places
            .place_or_ticket(real.as_ref(), 7, &mut second)
            .unwrap();
        assert!(matches!(taken, Asked::Waits(ref w) if *w == place(&[], &[9])));
        let taken = places.place_take(real.as_ref(), 3).unwrap();
        assert!(matches!(taken, Asked::Waits(ref w) if *w == place(&[], &[9, 7])));
        let taken = places
            .place_or_ticket(real.as_ref(), 9, &mut first)
            .unwrap();
        assert!(matches!(taken, Asked::Taken(_)));
    }

    #[test]
    fn a_unit_waits_while_the_disk_is_below_the_floor_and_starts_once_it_is_not() {
        const G: u64 = 1 << 30;
        let tmp = tempfile::tempdir().unwrap();
        let free = Rc::new(Cell::new(5 * G));
        let changed = free.clone();
        // The free space moves a little, which is no news, and then enough.
        let mut os = Steps::new(move |before| changed.set([6 * G, 20 * G][before]));
        os.free = free;
        let (lock, said) = waited(&places(tmp.path(), 1, Some(20 * G)), &os, 1);
        assert!(lock.is_ok());
        assert_eq!(
            said,
            [Wait::Disk {
                free: 5 * G,
                needed: 20 * G
            }]
        );
        assert_eq!(
            said[0].describe(),
            "the disk has 5.0G free, below the 20.0G of `[run] min_free_disk`"
        );
        assert_eq!(os.disk_reads.get(), 3);
    }

    #[test]
    fn a_unit_that_already_runs_or_waits_is_refused_at_once() {
        let tmp = tempfile::tempdir().unwrap();
        let places = places(tmp.path(), 1, None);
        let os = Steps::new(|_| panic!("waited"));
        let _five = held(tmp.path(), "5");
        let (lock, _) = waited(&places, &os, 5);
        assert_eq!(
            lock.err().unwrap().to_string(),
            "unit 5 is already being run"
        );
        let mut ticket = None;
        places.place_or_ticket(&os, 6, &mut ticket).unwrap();
        let (lock, _) = waited(&places, &os, 6);
        assert_eq!(
            lock.err().unwrap().to_string(),
            "unit 6 already waits for a place"
        );
        assert!(matches!(places.place_take(&os, 6).unwrap(), Asked::Busy));
        assert_eq!(places.units_busy().unwrap(), [5, 6]);
    }

    #[test]
    fn a_stop_of_a_unit_that_waits_ends_the_wait_and_gives_up_its_turn() {
        let tmp = tempfile::tempdir().unwrap();
        let _five = held(tmp.path(), "5");
        let os = Steps::new(|_| {
            let holder = waiting_holder(tmp.path(), 7).unwrap().unwrap();
            lock::unit_stop_ask(os::get().as_ref(), tmp.path(), "7", holder).unwrap();
            while os::stop_requested().is_none() {
                std::thread::yield_now();
            }
        });
        let (lock, _) = waited(&places(tmp.path(), 1, None), &os, 7);
        assert_eq!(
            os::stopped_of(&lock.err().unwrap()),
            Some(os::Stop::ByRequest)
        );
        assert_eq!(waiting_holder(tmp.path(), 7).unwrap(), None);
        assert_eq!(os::stop_requested(), None);
    }

    /// Leaves this thread disarmed, as one that has not looked at the stop yet.
    fn stop_signal_wait() {
        os::stop_arm(|| true);
        while os::stop_requested().is_none() {
            std::thread::yield_now();
        }
        os::stop_disarm();
    }

    #[test]
    fn a_stop_asked_once_the_waiter_holds_the_unit_lock_ends_its_start() {
        let tmp = tempfile::tempdir().unwrap();
        let real = os::get();
        let ticket = places(tmp.path(), 1, None)
            .ticket_take(real.as_ref(), 7)
            .unwrap();
        let hold = held(tmp.path(), "7");
        // What `ns unit stop 7` does once it finds the unit's lock.
        let holder = lock::lock_holder(tmp.path(), "unit-7.lock").unwrap();
        lock::unit_stop_ask(real.as_ref(), tmp.path(), "7", holder).unwrap();
        stop_signal_wait();
        let lock = place_start(hold, Some(ticket));
        assert_eq!(
            os::stopped_of(&lock.err().unwrap()),
            Some(os::Stop::ByRequest)
        );
        assert!(!tmp.path().join("unit-7.stop").exists());
        assert!(!tmp.path().join("unit-7.lock").exists());
        assert!(tickets_list(tmp.path()).unwrap().is_empty());
        assert_eq!(os::stop_requested(), None);
    }

    #[test]
    fn a_stop_asked_of_the_ticket_as_the_waiter_starts_reaches_its_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let real = os::get();
        let ticket = places(tmp.path(), 1, None)
            .ticket_take(real.as_ref(), 7)
            .unwrap();
        let ticket_holder = waiting_holder(tmp.path(), 7).unwrap().unwrap();
        // A waiter waits for a while: its unit lock names a later second than its ticket.
        let hold = loop {
            let hold = held(tmp.path(), "7");
            let holder = lock::lock_holder(tmp.path(), "unit-7.lock").unwrap();
            if holder.since > ticket_holder.since {
                break hold;
            }
            drop(hold);
            std::thread::yield_now();
        };
        // What `ns unit stop 7` does when it found the unit only waiting, whose signal is handled
        // after the waiter's first look at the stop.
        lock::unit_stop_ask(real.as_ref(), tmp.path(), "7", ticket_holder).unwrap();
        stop_signal_wait();
        let lock = place_start(hold, Some(ticket));
        assert_eq!(
            os::stopped_of(&lock.err().unwrap()),
            Some(os::Stop::ByRequest)
        );
        assert!(!tmp.path().join("unit-7.stop").exists());
        assert!(!tmp.path().join("unit-7.lock").exists());
        assert!(tickets_list(tmp.path()).unwrap().is_empty());
        assert_eq!(os::stop_requested(), None);
    }

    #[test]
    fn a_stop_asked_once_a_waiter_started_reaches_its_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let real = os::get();
        let ticket = places(tmp.path(), 1, None)
            .ticket_take(real.as_ref(), 7)
            .unwrap();
        let lock = place_start(held(tmp.path(), "7"), Some(ticket)).unwrap();
        assert!(tickets_list(tmp.path()).unwrap().is_empty());
        let holder = lock::lock_holder(tmp.path(), "unit-7.lock").unwrap();
        lock::unit_stop_ask(real.as_ref(), tmp.path(), "7", holder).unwrap();
        while os::stop_requested().is_none() {
            std::thread::yield_now();
        }
        drop(lock);
        assert!(!tmp.path().join("unit-7.stop").exists());
        assert_eq!(os::stop_requested(), None);
    }

    #[test]
    fn a_ticket_with_the_highest_number_has_none_after_it() {
        let tmp = tempfile::tempdir().unwrap();
        let name = format!("place-{}-8.ticket", u64::MAX);
        let _last = lock::lock_take(tmp.path(), &name, "busy").unwrap();
        let taken = places(tmp.path(), 1, None).ticket_take(os::get().as_ref(), 6);
        let error = taken.err().unwrap().to_string();
        assert!(error.contains("no ticket can come after"), "{error}");
    }

    #[test]
    fn a_ticket_left_by_a_killed_process_is_cleared_by_the_next() {
        let tmp = tempfile::tempdir().unwrap();
        let left = tmp.path().join("place-4-8.ticket");
        std::fs::write(&left, "4242 100\n").unwrap();
        let _five = held(tmp.path(), "5");
        let mut ticket = None;
        places(tmp.path(), 1, None)
            .place_or_ticket(os::get().as_ref(), 6, &mut ticket)
            .unwrap();
        assert!(!left.exists());
        assert!(tmp.path().join("place-1-6.ticket").exists());
    }
}
