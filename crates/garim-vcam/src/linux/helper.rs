// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim's Linux camera helper (ADR-0022, "The helper"): a small per-user
//! program that holds Garim Camera's v4l2loopback device with the
//! placeholder while no host feeds it, starts the host when a reader
//! arrives, and lets the device go to it.
//!
//! The decisions are a state machine over the seam `HelperSystem`
//! (`device`), which makes every system call; time comes from the seam,
//! so the tests script it. The rule: the helper wants the device unless a
//! reader is there and either a host runs (its one-instance lock is held,
//! ADR-0010) or the start allowance is running. A reader's arrival (the
//! count going from 0 to above 0) starts the host when none runs and
//! starts the allowance. While the helper wants the device and does not
//! hold it, it takes it unless a writer streams to it; a take that fails
//! is not tried again before `TAKE_RETRY`.
//!
//! Invariants: the helper sends no frame of its own and opens no camera;
//! the only picture is the take's placeholder. The log carries only
//! states, the node's number, counts, call names and `errno` values, each
//! when it changes; never a path, never the host command.

#![forbid(unsafe_code)]

use std::convert::Infallible;
use std::time::{Duration, Instant};

use super::create::{EnsureError, Ensured};
use super::device::{Errno, HelperSystem, LockTry, Probe, RealHelper, Taken, Wake};
use crate::helper::{Config, HelperError};

/// [`crate::helper::run`] on Linux.
pub(crate) fn run(config: Config) -> Result<Infallible, HelperError> {
    let camera = super::LoopbackCamera::for_helper().map_err(|_| HelperError::Placeholder)?;
    let mut system = RealHelper::new(camera, config.host, config.host_lock, config.holding_lock)
        .map_err(|Errno(errno)| HelperError::Watches { errno })?;
    let mut helper = Helper::new(config.start_allowance);
    helper.start(&mut system);
    loop {
        let wake = system.wait(helper.until());
        helper.step(wake, &mut system);
    }
}

/// How long after a take that failed the helper tries again. The take's
/// own try closes the node, which wakes the helper; without this bound a
/// device it cannot take would be tried in a loop. nvidia-broadcast-linux
/// reopens its watching descriptor every 2.0 s after losing its device
/// (`video/vcam_monitor.py` L40, L177); a try costs milliseconds and a
/// placeholder-sized fill, so not every wake.
const TAKE_RETRY: Duration = Duration::from_secs(2);

/// How long after finding its holding lock contended the helper tries the
/// take again. A host's probe holds the lock (shared) for the length of
/// two system calls; this is the pause the app itself makes between two
/// tries of a lock found held (`garim-app`'s `instance::PAUSE`, whose
/// module comment gives Firefox's and qBittorrent's handling).
const LOCK_RETRY: Duration = Duration::from_millis(50);

/// Why the helper has no device, as last logged.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Trouble {
    Ensure(EnsureError),
    Watch(Errno),
}

/// What was last logged, so a line is written only when it changes.
#[derive(Default)]
struct Said {
    trouble: Option<Trouble>,
    waiting: bool,
    take: Option<Taken>,
    probe: Option<Errno>,
    start: Option<Errno>,
    /// The last lost watch's `errno`, while losses keep coming.
    lost: Option<Errno>,
    /// Whether the start of a host still running was declined.
    still_starting: bool,
    /// The `errno` of the holding lock that could not be tried.
    lock: Option<Errno>,
}

/// The helper's state.
struct Helper {
    allowance: Duration,
    /// The node ensured and watched.
    device: Option<u32>,
    /// The newest reader count.
    readers: u32,
    holding: bool,
    /// The end of the start allowance, while it runs.
    away_until: Option<Instant>,
    /// The earliest next take after one that failed.
    retry_at: Option<Instant>,
    /// When the last watch was lost.
    lost_at: Option<Instant>,
    /// When to look for the device again after a second loss inside
    /// `TAKE_RETRY`, instead of at once.
    look_at: Option<Instant>,
    said: Said,
}

impl Helper {
    fn new(allowance: Duration) -> Helper {
        Helper {
            allowance,
            device: None,
            readers: 0,
            holding: false,
            away_until: None,
            retry_at: None,
            lost_at: None,
            look_at: None,
            said: Said::default(),
        }
    }

    /// The first look for the device, and the rule.
    fn start(&mut self, system: &mut impl HelperSystem) {
        self.find(system);
        self.evaluate(system);
    }

    /// One wake. A change of `/dev` is looked at before anything else: a
    /// device that lost its label is let go before the rule reads it.
    /// Without a device, only a change of `/dev` (or a lost watch) looks
    /// for it again: a module loaded, a node made or its group set, and
    /// another creator's close of the control node all show there.
    fn step(&mut self, wake: Wake, system: &mut impl HelperSystem) {
        let mut look = false;
        match wake {
            Wake::Count(count) if self.device.is_some() => self.count(count, system),
            Wake::Count(_) | Wake::Deadline => {}
            Wake::Changed(changes) => {
                // While a look is delayed after lost watches, a change of
                // `/dev` waits for it too: the helper's own release closes
                // the node, which shows there.
                look = changes.dev && self.look_at.is_none();
                if changes.dev
                    && let Some(number) = self.device
                    && !system.labelled(number)
                {
                    tracing::info!(number, "Garim Camera's device went");
                    self.forget(system);
                }
            }
            Wake::WatchLost(errno) => look = self.lost(errno, system),
        }
        let now = system.now();
        look |= self.device.is_none() && self.look_at.is_some_and(|at| now >= at);
        if look && self.device.is_none() {
            self.look_at = None;
            self.find(system);
        }
        self.evaluate(system);
    }

    /// A lost watch: the device is let go and looked for again at once,
    /// unless another loss came within `TAKE_RETRY`, when the look waits
    /// for `look_at`; a watch lost on every wait (a `poll` that keeps
    /// failing) would otherwise be an `ensure`, a watch and a take on
    /// every pass. Warned when losses begin or their `errno` changes.
    /// Whether to look now.
    fn lost(&mut self, errno: Errno, system: &mut impl HelperSystem) -> bool {
        let now = system.now();
        let recent = self.lost_at.is_some_and(|at| now < at + TAKE_RETRY);
        if recent && self.said.lost == Some(errno) {
            tracing::debug!(errno = errno.0, "the watch was lost again");
        } else {
            tracing::warn!(
                errno = errno.0,
                "the watch on Garim Camera's device was lost"
            );
            self.said.lost = Some(errno);
        }
        self.lost_at = Some(now);
        self.forget(system);
        if !recent {
            return true;
        }
        self.look_at.get_or_insert(now + TAKE_RETRY);
        false
    }

    /// When the next wait must end: the earliest of the allowance's end
    /// and the next take; without a device, the delayed look after lost
    /// watches; or no bound.
    fn until(&self) -> Option<Instant> {
        if self.device.is_none() {
            return self.look_at;
        }
        match (self.away_until, self.retry_at) {
            (Some(away), Some(retry)) => Some(away.min(retry)),
            (away, retry) => away.or(retry),
        }
    }

    /// `ensure`, then the watch; the initial count is a count like any
    /// other, so a reader already there is an arrival.
    fn find(&mut self, system: &mut impl HelperSystem) {
        let number = match system.ensure() {
            Ok(Ensured::Found(number) | Ensured::Created(number)) => number,
            Err(error) => return self.say_trouble(Trouble::Ensure(error)),
        };
        match system.watch(number) {
            Ok(count) => {
                self.device = Some(number);
                self.readers = 0;
                self.said.trouble = None;
                tracing::info!(number, readers = count, "Garim Camera's device is watched");
                self.count(count, system);
            }
            Err(errno) => self.say_trouble(Trouble::Watch(errno)),
        }
    }

    /// Lets the device go and drops its watch; the next look starts over.
    fn forget(&mut self, system: &mut impl HelperSystem) {
        if self.holding {
            system.stop();
            system.release_lock();
            self.holding = false;
        }
        system.unwatch();
        self.device = None;
        self.readers = 0;
        self.retry_at = None;
        self.said.waiting = false;
    }

    /// A new reader count. An arrival (0 to above 0) outside the
    /// allowance starts the host unless one runs, and starts the
    /// allowance; a reader that leaves and comes back inside it starts
    /// nothing more, since the host may still be on its way to its lock.
    fn count(&mut self, count: u32, system: &mut impl HelperSystem) {
        let arrival = self.readers == 0 && count > 0;
        self.readers = count;
        let now = system.now();
        if !arrival || self.away_until.is_some_and(|until| now < until) {
            return;
        }
        if !self.host_runs(system) {
            self.start_host(system);
        }
        self.away_until = Some(now + self.allowance);
    }

    /// Whether a host holds its lock; a lock that cannot be probed counts
    /// as none (its own one-instance lock fails closed there, so no host
    /// runs), logged once.
    fn host_runs(&mut self, system: &mut impl HelperSystem) -> bool {
        match system.host_running() {
            Probe::Yes => true,
            Probe::No => false,
            Probe::Unknown(errno) => {
                if self.said.probe != Some(errno) {
                    tracing::warn!(
                        errno = errno.0,
                        "the host's lock cannot be probed; counted as no host"
                    );
                    self.said.probe = Some(errno);
                }
                false
            }
        }
    }

    /// Starts the host, unless one this helper started has not ended: a
    /// host that hangs before it takes its lock gets no second copy at
    /// each arrival.
    fn start_host(&mut self, system: &mut impl HelperSystem) {
        if system.started_host_running() {
            if !self.said.still_starting {
                tracing::info!("a reader arrived; the host started earlier is still running");
                self.said.still_starting = true;
            }
            return;
        }
        self.said.still_starting = false;
        match system.start_host() {
            Ok(()) => {
                self.said.start = None;
                tracing::info!(
                    readers = self.readers,
                    "a reader arrived; the host is started"
                );
            }
            Err(errno) if self.said.start == Some(errno) => {
                tracing::debug!(errno = errno.0, "starting the host failed again");
            }
            Err(errno) => {
                tracing::warn!(errno = errno.0, "starting the host failed");
                self.said.start = Some(errno);
            }
        }
    }

    /// The rule: let go while a reader is there and a host runs or the
    /// allowance runs; otherwise hold, taking the device when no writer
    /// streams to it and no failed take is too recent.
    fn evaluate(&mut self, system: &mut impl HelperSystem) {
        let Some(number) = self.device else {
            return;
        };
        let now = system.now();
        if self.away_until.is_some_and(|until| now >= until) {
            self.away_until = None;
        }
        if self.retry_at.is_some_and(|at| now >= at) {
            self.retry_at = None;
        }
        let stay_out = self.readers > 0 && (self.away_until.is_some() || self.host_runs(system));
        if stay_out && self.holding {
            system.stop();
            system.release_lock();
            self.holding = false;
            tracing::info!(number, "Garim Camera's device is let go to the host");
        } else if !stay_out && !self.holding && self.retry_at.is_none() {
            self.take(number, now, system);
        }
    }

    /// Takes the device unless a writer streams to it (its close is a
    /// node event); a failed take waits `TAKE_RETRY`. The holding lock is
    /// taken just before the take and released after a failed one (and
    /// after every stop): a host never sees the helper holding the device
    /// without the lock, nor the lock free while the helper's descriptor
    /// and maps remain. dpkg takes its locks before it touches its
    /// database and gives them back last (`lib/dpkg/dbmodify.c` at
    /// d840dfd: `modstatdb_open` calls `modstatdb_lock`, and
    /// `modstatdb_shutdown` ends with `modstatdb_unlock`).
    fn take(&mut self, number: u32, now: Instant, system: &mut impl HelperSystem) {
        match system.writer_holds(number) {
            Ok(true) => return self.say_waiting(number, true),
            Ok(false) => {}
            Err(Errno(errno)) => {
                tracing::debug!(
                    errno,
                    "reading the device's state failed; the take is tried"
                );
            }
        }
        self.say_waiting(number, false);
        if !self.hold_lock(now, system) {
            return;
        }
        match system.take() {
            Ok(()) => {
                self.holding = true;
                self.said.take = None;
                tracing::info!(number, "Garim Camera's device is held with the placeholder");
            }
            Err(taken) => {
                system.release_lock();
                self.retry_at = Some(now + TAKE_RETRY);
                if self.said.take == Some(taken) {
                    tracing::debug!(?taken, "Garim Camera's device was not taken again");
                } else {
                    tracing::warn!(
                        ?taken,
                        "Garim Camera's device was not taken; tried again later"
                    );
                    self.said.take = Some(taken);
                }
            }
        }
    }

    /// Whether to take now. Contended (a host's probe holds the lock for
    /// an instant): not now, again after `LOCK_RETRY`, unwarned. Not
    /// triable: warned once, and the take goes on without the lock; hosts
    /// then read the helper as another writer.
    fn hold_lock(&mut self, now: Instant, system: &mut impl HelperSystem) -> bool {
        match system.hold_lock() {
            LockTry::Held => self.said.lock = None,
            LockTry::WouldBlock => {
                self.retry_at = Some(now + LOCK_RETRY);
                return false;
            }
            LockTry::Unavailable(errno) => {
                if self.said.lock != Some(errno) {
                    tracing::warn!(
                        errno = errno.0,
                        "the camera helper's holding lock cannot be taken; the device is held without it"
                    );
                    self.said.lock = Some(errno);
                }
            }
        }
        true
    }

    fn say_waiting(&mut self, number: u32, waiting: bool) {
        if waiting && !self.said.waiting {
            tracing::info!(
                number,
                "another writer feeds Garim Camera's device; waiting for its close"
            );
        }
        self.said.waiting = waiting;
    }

    fn say_trouble(&mut self, trouble: Trouble) {
        if self.said.trouble == Some(trouble) {
            return tracing::debug!(?trouble, "still no device");
        }
        match trouble {
            Trouble::Ensure(error) => {
                tracing::warn!(%error, "no device; waiting for a device node to change");
            }
            Trouble::Watch(Errno(errno)) => {
                tracing::warn!(
                    errno,
                    "watching the device failed; waiting for a device node to change"
                );
            }
        }
        self.said.trouble = Some(trouble);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::ffi::OsString;

    use super::super::create::EnsureStep;
    use super::super::device::{Changes, LockTry, Watches, writer_holds_from};
    use super::super::sys;
    use super::super::tests::log_count::count_logs;
    use super::*;

    const NODE: u32 = 7;
    const ALLOWANCE: Duration = Duration::from_secs(10);

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn secs(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    /// One call on the seam.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Call {
        Ensure,
        Watch(u32),
        Unwatch,
        Labelled(u32),
        WriterHolds(u32),
        Take,
        Stop,
        HostRunning,
        StartHost,
    }

    /// A call on the holding lock, recorded apart from `Call` so the
    /// exact-order tests of the other calls read as before.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum LockCall {
        Hold,
        Release,
    }

    /// Something that happens at a time of the script: a wake returned to
    /// the helper, or a change of what the system answers.
    #[derive(Clone, Copy, Debug)]
    enum Entry {
        Wake(Wake),
        Host(Probe),
        Writer(bool),
        /// The node's sysfs entry no longer carries the label.
        Unlabelled(u32),
        /// The host this helper started has ended.
        HostEnded,
    }

    /// A scripted system: times are offsets from the script's start.
    struct Script {
        start: Instant,
        now: Instant,
        /// In order of time; equal times in the order queued.
        pending: Vec<(Duration, Entry)>,
        ensure: VecDeque<Result<Ensured, EnsureError>>,
        watch: VecDeque<Result<u32, Errno>>,
        takes: VecDeque<Result<(), Taken>>,
        /// What `take` answers once `takes` is empty.
        take_default: Result<(), Taken>,
        host: Probe,
        writer: bool,
        /// What `writer_holds` answers instead of `writer`, when set.
        state_unreadable: Option<Errno>,
        unlabelled: Vec<u32>,
        start_fails: bool,
        /// Whether a started host keeps running (until `HostEnded`)
        /// rather than ending at once.
        hosts_hang: bool,
        host_alive: bool,
        calls: Vec<(Duration, Call)>,
        /// What `hold_lock` answers in turn; past them, `Held`.
        locks: VecDeque<LockTry>,
        /// Each lock call with the length of `calls` when it was made, so
        /// its place among the other calls is known.
        lock_calls: Vec<(usize, LockCall)>,
    }

    impl Script {
        fn new() -> Script {
            let start = Instant::now();
            Script {
                start,
                now: start,
                pending: Vec::new(),
                ensure: VecDeque::new(),
                watch: VecDeque::new(),
                takes: VecDeque::new(),
                take_default: Ok(()),
                host: Probe::No,
                writer: false,
                state_unreadable: None,
                unlabelled: Vec::new(),
                start_fails: false,
                hosts_hang: false,
                host_alive: false,
                calls: Vec::new(),
                locks: VecDeque::new(),
                lock_calls: Vec::new(),
            }
        }

        fn at(&mut self, at: Duration, entry: Entry) -> &mut Script {
            let index = self.pending.partition_point(|(time, _)| *time <= at);
            self.pending.insert(index, (at, entry));
            self
        }

        fn wake(&mut self, at: Duration, wake: Wake) -> &mut Script {
            self.at(at, Entry::Wake(wake))
        }

        fn count(&mut self, at: Duration, count: u32) -> &mut Script {
            self.wake(at, Wake::Count(count))
        }

        fn changed(&mut self, at: Duration, changes: Changes) -> &mut Script {
            self.wake(at, Wake::Changed(changes))
        }

        fn elapsed(&self) -> Duration {
            self.now.duration_since(self.start)
        }

        fn call(&mut self, call: Call) {
            let at = self.elapsed();
            self.calls.push((at, call));
        }

        /// The close a real take or release causes: the node's own watch
        /// and `/dev`'s (a close after writing) both see it.
        fn closes_the_node(&mut self) {
            let at = self.elapsed();
            self.changed(at, NODE_CLOSED);
        }

        fn times(&self, call: Call) -> Vec<Duration> {
            self.calls
                .iter()
                .filter(|(_, made)| *made == call)
                .map(|(at, _)| *at)
                .collect()
        }

        fn count_of(&self, call: Call) -> usize {
            self.times(call).len()
        }

        /// The index in `calls` of each call equal to `call`.
        fn places(&self, call: Call) -> Vec<usize> {
            let calls = self.calls.iter().enumerate();
            calls
                .filter(|(_, (_, made))| *made == call)
                .map(|(index, _)| index)
                .collect()
        }

        /// The place of each lock call `call`: the number of other calls
        /// made before it.
        fn lock_places(&self, call: LockCall) -> Vec<usize> {
            let calls = self.lock_calls.iter();
            calls
                .filter(|(_, made)| *made == call)
                .map(|(place, _)| *place)
                .collect()
        }

        /// The calls made after `from`, in order.
        fn calls_after(&self, from: Duration) -> Vec<Call> {
            self.calls
                .iter()
                .filter(|(at, _)| *at > from)
                .map(|(_, call)| *call)
                .collect()
        }
    }

    const NODE_CLOSED: Changes = Changes {
        dev: true,
        node: true,
        host_lock: false,
    };
    const DEV: Changes = Changes {
        dev: true,
        node: false,
        host_lock: false,
    };
    const LOCK: Changes = Changes {
        dev: false,
        node: false,
        host_lock: true,
    };

    impl HelperSystem for Script {
        fn ensure(&mut self) -> Result<Ensured, EnsureError> {
            self.call(Call::Ensure);
            self.ensure.pop_front().unwrap_or(Ok(Ensured::Found(NODE)))
        }

        fn watch(&mut self, number: u32) -> Result<u32, Errno> {
            self.call(Call::Watch(number));
            self.watch.pop_front().unwrap_or(Ok(0))
        }

        fn unwatch(&mut self) {
            self.call(Call::Unwatch);
        }

        fn labelled(&mut self, number: u32) -> bool {
            self.call(Call::Labelled(number));
            !self.unlabelled.contains(&number)
        }

        fn writer_holds(&mut self, number: u32) -> Result<bool, Errno> {
            self.call(Call::WriterHolds(number));
            self.state_unreadable.map_or(Ok(self.writer), Err)
        }

        fn take(&mut self) -> Result<(), Taken> {
            self.call(Call::Take);
            self.closes_the_node();
            self.takes.pop_front().unwrap_or(self.take_default)
        }

        fn stop(&mut self) {
            self.call(Call::Stop);
            self.closes_the_node();
        }

        fn hold_lock(&mut self) -> LockTry {
            self.lock_calls.push((self.calls.len(), LockCall::Hold));
            self.locks.pop_front().unwrap_or(LockTry::Held)
        }

        fn release_lock(&mut self) {
            self.lock_calls.push((self.calls.len(), LockCall::Release));
        }

        fn host_running(&mut self) -> Probe {
            self.call(Call::HostRunning);
            self.host
        }

        fn started_host_running(&mut self) -> bool {
            self.host_alive
        }

        fn start_host(&mut self) -> Result<(), Errno> {
            self.call(Call::StartHost);
            if self.start_fails {
                return Err(Errno(libc::ENOENT));
            }
            self.host_alive = self.hosts_hang;
            Ok(())
        }

        /// The next entry at or before `until`, applying changes of the
        /// answers on the way; `Deadline` at `until` when none comes first.
        fn wait(&mut self, until: Option<Instant>) -> Wake {
            loop {
                let next = self.pending.first().map(|(at, _)| self.start + *at);
                let deadline = match (next, until) {
                    (Some(next), Some(until)) if until < next => Some(until),
                    (None, Some(until)) => Some(until),
                    _ => None,
                };
                if let Some(deadline) = deadline {
                    self.now = self.now.max(deadline);
                    return Wake::Deadline;
                }
                let (at, entry) = self.pending.remove(0);
                self.now = self.now.max(self.start + at);
                match entry {
                    Entry::Wake(wake) => return wake,
                    Entry::Host(probe) => self.host = probe,
                    Entry::Writer(holds) => self.writer = holds,
                    Entry::Unlabelled(number) => self.unlabelled.push(number),
                    Entry::HostEnded => self.host_alive = false,
                }
            }
        }

        fn now(&mut self) -> Instant {
            self.now
        }
    }

    /// Runs the helper on `script` until nothing is left to happen before
    /// `end`.
    fn run_until(script: &mut Script, end: Duration) -> Helper {
        let mut helper = Helper::new(ALLOWANCE);
        helper.start(script);
        for _ in 0..10_000 {
            let next = script.pending.first().map(|(at, _)| script.start + *at);
            let until = helper.until();
            let soonest = match (next, until) {
                (Some(next), Some(until)) => Some(next.min(until)),
                (next, until) => next.or(until),
            };
            match soonest {
                Some(soonest) if soonest <= script.start + end => {}
                _ => return helper,
            }
            let wake = script.wait(until);
            helper.step(wake, script);
        }
        panic!("the helper never settled");
    }

    /// At most one take per `TAKE_RETRY` of script time.
    fn assert_takes_spaced(script: &Script) {
        let takes = script.times(Call::Take);
        for pair in takes.windows(2) {
            assert!(pair[1] - pair[0] >= TAKE_RETRY, "{takes:?}");
        }
    }

    #[test]
    fn with_no_reader_the_helper_takes_the_device() {
        let mut script = Script::new();
        let helper = run_until(&mut script, secs(30));
        assert_eq!(script.times(Call::Take), [Duration::ZERO]);
        assert!(helper.holding);
        assert_eq!(script.count_of(Call::StartHost), 0);
    }

    #[test]
    fn a_reader_arriving_with_no_host_starts_it_once_and_lets_go() {
        let mut script = Script::new();
        script.count(secs(1), 1);
        let helper = run_until(&mut script, secs(5));
        assert_eq!(script.times(Call::StartHost), [secs(1)]);
        assert_eq!(script.times(Call::Stop), [secs(1)]);
        assert!(!helper.holding);
    }

    #[test]
    fn a_reader_arriving_while_a_host_runs_lets_go_and_starts_nothing() {
        let mut script = Script::new();
        script.host = Probe::Yes;
        script.count(secs(1), 1);
        // The host goes inside the allowance: the allowance still holds
        // the helper off, though no host was started by it.
        script.at(secs(5), Entry::Host(Probe::No));
        script.changed(secs(5), LOCK);
        let helper = run_until(&mut script, secs(30));
        assert_eq!(script.count_of(Call::StartHost), 0);
        assert_eq!(script.times(Call::Stop), [secs(1)]);
        assert_eq!(script.times(Call::Take), [Duration::ZERO, secs(11)]);
        assert!(helper.holding);
    }

    #[test]
    fn a_count_that_stays_above_zero_starts_nothing_more() {
        let mut script = Script::new();
        for at in [1, 2, 3, 15, 20] {
            script.count(secs(at), 1);
        }
        run_until(&mut script, secs(30));
        assert_eq!(script.times(Call::StartHost), [secs(1)]);
    }

    #[test]
    fn a_reader_flapping_inside_the_allowance_starts_the_host_once() {
        let mut script = Script::new();
        for (at, count) in [(1, 1), (2, 0), (3, 1), (4, 0), (5, 1)] {
            script.count(secs(at), count);
        }
        run_until(&mut script, secs(10));
        assert_eq!(script.times(Call::StartHost), [secs(1)]);
    }

    #[test]
    fn a_reader_coming_back_after_the_allowance_starts_the_host_again() {
        let mut script = Script::new();
        for (at, count) in [(1, 1), (2, 0), (13, 1)] {
            script.count(secs(at), count);
        }
        run_until(&mut script, secs(20));
        assert_eq!(script.times(Call::StartHost), [secs(1), secs(13)]);
    }

    #[test]
    fn a_reader_already_there_at_start_up_is_an_arrival() {
        let mut script = Script::new();
        script.watch.push_back(Ok(1));
        run_until(&mut script, secs(5));
        assert_eq!(script.times(Call::StartHost), [Duration::ZERO]);
        assert_eq!(script.count_of(Call::Take), 0);
    }

    #[test]
    fn during_the_allowance_nothing_takes_back() {
        let mut script = Script::new();
        script.count(secs(1), 1);
        for at in [2, 3, 4, 10] {
            script.changed(secs(at), NODE_CLOSED);
        }
        script.changed(secs(5), Changes::ALL_FOR_TESTS);
        let helper = run_until(&mut script, ms(10_999));
        assert_eq!(script.times(Call::Take), [Duration::ZERO]);
        assert!(!helper.holding);
    }

    #[test]
    fn at_the_allowances_end_with_no_host_the_helper_takes_back() {
        let mut script = Script::new();
        script.count(secs(1), 1);
        let helper = run_until(&mut script, secs(12));
        assert_eq!(script.times(Call::Take), [Duration::ZERO, secs(11)]);
        assert_eq!(script.count_of(Call::StartHost), 1);
        assert!(helper.holding);
    }

    #[test]
    fn at_the_allowances_end_with_a_host_running_the_helper_stays_out() {
        let mut script = Script::new();
        script.count(secs(1), 1);
        script.at(secs(2), Entry::Host(Probe::Yes));
        let helper = run_until(&mut script, secs(30));
        assert_eq!(script.times(Call::Take), [Duration::ZERO]);
        assert!(!helper.holding);
    }

    #[test]
    fn a_host_that_came_and_went_inside_the_allowance_is_followed_by_a_take() {
        let mut script = Script::new();
        script.count(secs(1), 1);
        script.at(secs(2), Entry::Host(Probe::Yes));
        script.at(secs(3), Entry::Writer(true));
        script.at(secs(5), Entry::Writer(false));
        script.at(secs(5), Entry::Host(Probe::No));
        script.changed(secs(5), NODE_CLOSED);
        script.changed(secs(5), LOCK);
        run_until(&mut script, secs(12));
        assert_eq!(script.times(Call::Take), [Duration::ZERO, secs(11)]);
        assert_eq!(script.count_of(Call::StartHost), 1);
    }

    #[test]
    fn the_hosts_lock_closing_while_a_reader_waits_takes_back() {
        let mut script = Script::new();
        script.count(secs(1), 1);
        script.at(secs(2), Entry::Host(Probe::Yes));
        script.at(secs(20), Entry::Host(Probe::No));
        script.changed(secs(20), LOCK);
        let helper = run_until(&mut script, secs(21));
        assert_eq!(script.times(Call::Take), [Duration::ZERO, secs(20)]);
        assert!(helper.holding);
    }

    #[test]
    fn readers_gone_and_the_host_still_writing_opens_nothing_until_its_close() {
        let mut script = Script::new();
        script.count(secs(1), 1);
        script.at(secs(2), Entry::Host(Probe::Yes));
        script.at(secs(2), Entry::Writer(true));
        script.count(secs(4), 0);
        for at in [5, 6, 12] {
            script.changed(secs(at), NODE_CLOSED);
        }
        script.at(secs(20), Entry::Writer(false));
        script.at(secs(20), Entry::Host(Probe::No));
        script.changed(secs(20), NODE_CLOSED);
        run_until(&mut script, secs(21));
        assert_eq!(script.times(Call::Take), [Duration::ZERO, secs(20)]);
        assert!(script.count_of(Call::WriterHolds(NODE)) >= 4);
    }

    #[test]
    fn a_held_take_does_not_wake_the_helper_into_another_take() {
        let mut script = Script::new();
        script.take_default = Err(Taken::Held);
        let helper = run_until(&mut script, secs(10));
        assert_takes_spaced(&script);
        assert_eq!(script.count_of(Call::Take), 6);
        assert!(!helper.holding);
    }

    #[test]
    fn a_device_left_with_keep_format_and_no_writer_is_taken() {
        let keep_format_set = || Ok(1);
        assert_eq!(writer_holds_from(b"capture\n", keep_format_set), Ok(false));
        assert_eq!(writer_holds_from(b"capture\n", || Ok(0)), Ok(true));
        assert_eq!(writer_holds_from(b"output\n", || Ok(0)), Ok(false));
        let unread = || Err(Errno(libc::EBADF));
        assert_eq!(writer_holds_from(b"output\n", unread), Ok(false));
        assert_eq!(
            writer_holds_from(b"capture\n", unread),
            Err(Errno(libc::EBADF))
        );
        let mut script = Script::new();
        script.writer = false;
        let helper = run_until(&mut script, secs(5));
        assert_eq!(script.times(Call::Take), [Duration::ZERO]);
        assert!(helper.holding);
    }

    #[test]
    fn a_close_inside_a_hosts_take_costs_one_refused_try_and_no_more() {
        let mut script = Script::new();
        script.count(secs(1), 1);
        // The host has taken the device but not yet started its stream
        // when the reader leaves: its image descriptor's close wakes the
        // helper, the state still reads `output`, and the take is held.
        script.takes.push_back(Ok(()));
        script.takes.push_back(Err(Taken::Held));
        script.count(secs(5), 0);
        script.at(ms(5_001), Entry::Writer(true));
        script.changed(ms(5_001), NODE_CLOSED);
        script.changed(secs(8), NODE_CLOSED);
        run_until(&mut script, secs(20));
        assert_eq!(script.times(Call::Take), [Duration::ZERO, secs(5)]);
    }

    #[test]
    fn a_lost_watch_on_the_configuration_directory_is_made_again_and_the_device_is_kept() {
        let watches = Watches {
            dev: 1,
            node: Some(2),
            dir: Some(3),
            lock_name: OsString::from("garim.lock"),
        };
        // Removed (the watch dropped), renamed (the watch kept on the
        // moved directory, no `IN_IGNORED`) or deleted: each is a lost
        // directory watch, made again on the path.
        for mask in [sys::IN_IGNORED, sys::IN_MOVE_SELF, sys::IN_DELETE_SELF] {
            let read = watches.read(&inotify_event(3, mask, b""));
            assert!(read.dir_lost, "{mask:#x}");
            assert!(!read.node_lost, "{mask:#x}");
            assert_eq!(read.changes, LOCK, "{mask:#x}");
        }
        let read = watches.read(&inotify_event(3, sys::IN_IGNORED, b""));
        let mut script = Script::new();
        script.changed(secs(1), read.changes);
        let helper = run_until(&mut script, secs(5));
        assert_eq!(script.count_of(Call::Unwatch), 0);
        assert_eq!(script.count_of(Call::Stop), 0);
        assert_eq!(script.count_of(Call::Ensure), 1);
        assert!(helper.holding);
    }

    #[test]
    fn a_writer_with_keep_format_set_is_tried_once_per_retry_and_no_more() {
        let mut script = Script::new();
        // Another program's writer feeds with `keep_format` 1: the state
        // reads `capture`, so "held" cannot be told; every take is held.
        script.writer = false;
        script.take_default = Err(Taken::Held);
        for tenth in 1..100 {
            script.changed(ms(tenth * 100), NODE_CLOSED);
        }
        run_until(&mut script, secs(10));
        assert_takes_spaced(&script);
        assert_eq!(script.count_of(Call::Take), 6);
    }

    #[test]
    fn a_device_that_always_refuses_is_tried_once_per_retry() {
        let mut script = Script::new();
        script.take_default = Err(Taken::Refused);
        for at in [1, 3, 5, 7] {
            script.changed(secs(at), DEV);
        }
        run_until(&mut script, secs(10));
        assert_takes_spaced(&script);
        assert_eq!(script.count_of(Call::Take), 6);
    }

    #[test]
    fn the_helpers_own_release_changes_nothing() {
        let mut script = Script::new();
        script.count(secs(1), 1);
        run_until(&mut script, ms(10_999));
        assert_eq!(script.times(Call::Stop), [secs(1)]);
        // Its release closes the node, which wakes it at once: nothing but
        // looks may follow until the allowance ends.
        let stop = script
            .calls
            .iter()
            .position(|(_, call)| *call == Call::Stop);
        let after = &script.calls[stop.expect("a stop") + 1..];
        let looks = |call: &Call| {
            matches!(
                call,
                Call::Labelled(_) | Call::HostRunning | Call::WriterHolds(_)
            )
        };
        assert!(
            after.iter().any(|(_, call)| *call == Call::Labelled(NODE)),
            "{after:?}"
        );
        assert!(after.iter().all(|(_, call)| looks(call)), "{after:?}");
    }

    #[test]
    fn an_overflow_of_the_watches_evaluates_everything() {
        let watches = Watches {
            dev: 1,
            node: Some(2),
            dir: Some(3),
            lock_name: OsString::from("garim.lock"),
        };
        let read = watches.read(&inotify_event(-1, sys::IN_Q_OVERFLOW, b""));
        assert_eq!(read.changes, Changes::ALL_FOR_TESTS);
        // A lost event may have been the directory's own removal or rename.
        assert!(read.dir_lost);
        let mut script = Script::new();
        script.count(secs(1), 1);
        script.at(secs(2), Entry::Host(Probe::Yes));
        script.at(secs(20), Entry::Host(Probe::No));
        script.at(secs(20), Entry::Unlabelled(NODE));
        script.ensure.push_back(Ok(Ensured::Found(NODE)));
        script.ensure.push_back(Ok(Ensured::Found(8)));
        script.changed(secs(20), read.changes);
        run_until(&mut script, secs(21));
        let after = script.calls_after(secs(19));
        assert_eq!(after[0], Call::Labelled(NODE), "{after:?}");
        assert!(after.contains(&Call::Ensure), "{after:?}");
        assert_eq!(script.times(Call::Take), [Duration::ZERO, secs(20)]);
    }

    #[test]
    fn changes_of_dev_are_looked_at_before_the_node() {
        let mut script = Script::new();
        script.writer = true;
        script.ensure.push_back(Ok(Ensured::Found(NODE)));
        script.ensure.push_back(Ok(Ensured::Found(8)));
        script.at(secs(5), Entry::Unlabelled(NODE));
        script.changed(secs(5), NODE_CLOSED);
        run_until(&mut script, secs(6));
        let after = script.calls_after(secs(4));
        assert_eq!(
            after[..4],
            [
                Call::Labelled(NODE),
                Call::Unwatch,
                Call::Ensure,
                Call::Watch(8)
            ],
            "{after:?}"
        );
        assert!(!after.contains(&Call::WriterHolds(NODE)), "{after:?}");
        assert!(after.contains(&Call::WriterHolds(8)), "{after:?}");
    }

    #[test]
    fn each_outcome_of_ensure_waits_for_dev_and_tries_again() {
        let outcomes = [
            Err(EnsureError::Ambiguous { count: 2 }),
            Err(EnsureError::ModuleAbsent),
            Err(EnsureError::NotPermitted),
            Err(EnsureError::Contended),
            Err(EnsureError::Failed {
                call: EnsureStep::Add,
                errno: libc::EIO,
            }),
        ];
        for outcome in outcomes {
            let mut script = Script::new();
            script.ensure.push_back(outcome);
            script.changed(secs(1), LOCK);
            script.changed(secs(2), DEV);
            let helper = run_until(&mut script, secs(5));
            assert_eq!(
                script.times(Call::Ensure),
                [Duration::ZERO, secs(2)],
                "{outcome:?}"
            );
            assert_eq!(script.times(Call::Take), [secs(2)], "{outcome:?}");
            assert!(helper.holding, "{outcome:?}");
        }
        let mut script = Script::new();
        script.watch.push_back(Err(Errno(libc::EACCES)));
        script.changed(secs(1), LOCK);
        script.changed(secs(2), DEV);
        run_until(&mut script, secs(5));
        assert_eq!(script.times(Call::Watch(NODE)), [Duration::ZERO, secs(2)]);
        assert_eq!(script.times(Call::Take), [secs(2)]);
    }

    #[test]
    fn a_lost_watch_or_a_vanished_device_starts_over() {
        for (vanished, wake, again) in [
            (false, Wake::WatchLost(Errno(libc::ENODEV)), NODE),
            (true, Wake::Changed(DEV), 8),
        ] {
            let mut script = Script::new();
            script.ensure.push_back(Ok(Ensured::Found(NODE)));
            script.ensure.push_back(Ok(Ensured::Found(again)));
            if vanished {
                script.at(secs(3), Entry::Unlabelled(NODE));
            }
            script.wake(secs(3), wake);
            let helper = run_until(&mut script, secs(5));
            let after = script.calls_after(secs(2));
            let expected = [Call::Stop, Call::Unwatch, Call::Ensure, Call::Watch(again)];
            let start = after
                .iter()
                .position(|call| *call == Call::Stop)
                .expect("a stop");
            assert_eq!(after[start..start + 4], expected, "{wake:?}: {after:?}");
            assert_eq!(script.count_of(Call::Take), 2, "{wake:?}");
            assert!(helper.holding, "{wake:?}");
        }
    }

    #[test]
    fn an_unreadable_host_lock_counts_as_no_host() {
        let mut script = Script::new();
        script.host = Probe::Unknown(Errno(libc::ENOLCK));
        script.count(secs(1), 1);
        let helper = run_until(&mut script, secs(12));
        assert_eq!(script.times(Call::StartHost), [secs(1)]);
        assert_eq!(script.times(Call::Take), [Duration::ZERO, secs(11)]);
        assert!(helper.holding);
    }

    #[test]
    fn a_failed_start_of_the_host_still_lets_go_for_the_allowance() {
        let mut script = Script::new();
        script.start_fails = true;
        script.count(secs(1), 1);
        run_until(&mut script, secs(12));
        assert_eq!(script.times(Call::StartHost), [secs(1)]);
        assert_eq!(script.times(Call::Stop), [secs(1)]);
        assert_eq!(script.times(Call::Take), [Duration::ZERO, secs(11)]);
    }

    #[test]
    fn a_watch_lost_on_every_wait_is_looked_at_once_per_retry() {
        let (script, logged) = count_logs(|| {
            let mut script = Script::new();
            for tick in 1..=1000 {
                script.wake(ms(tick * 10), Wake::WatchLost(Errno(libc::ENOMEM)));
            }
            run_until(&mut script, secs(10));
            script
        });
        assert!(
            script.count_of(Call::Ensure) <= 6,
            "{:?}",
            script.times(Call::Ensure)
        );
        assert!(
            script.count_of(Call::Take) <= 6,
            "{:?}",
            script.times(Call::Take)
        );
        assert_eq!(logged.warnings, 1, "{logged:?}");
    }

    #[test]
    fn a_started_host_that_has_not_ended_is_not_started_again() {
        let mut script = Script::new();
        script.hosts_hang = true;
        // Two arrivals more than an allowance apart; the host never takes
        // its lock and has not ended.
        for (at, count) in [(1, 1), (2, 0), (13, 1), (14, 0)] {
            script.count(secs(at), count);
        }
        script.at(secs(20), Entry::HostEnded);
        // After the allowance the second arrival started (to 23 s).
        script.count(secs(24), 1);
        run_until(&mut script, secs(30));
        assert_eq!(script.times(Call::StartHost), [secs(1), secs(24)]);
    }

    #[test]
    fn an_unreadable_device_state_still_tries_the_take() {
        let mut script = Script::new();
        script.state_unreadable = Some(Errno(libc::ENOENT));
        let helper = run_until(&mut script, secs(5));
        assert_eq!(script.times(Call::Take), [Duration::ZERO]);
        assert!(helper.holding);
    }

    #[test]
    fn the_log_speaks_only_on_change() {
        // A take refused on every try: one warning.
        let (_, refused) = count_logs(|| {
            let mut script = Script::new();
            script.take_default = Err(Taken::Refused);
            run_until(&mut script, secs(20));
        });
        assert_eq!(refused.warnings, 1, "{refused:?}");
        // No module, `/dev` changing again and again: one warning.
        let (_, absent) = count_logs(|| {
            let mut script = Script::new();
            for _ in 0..6 {
                script.ensure.push_back(Err(EnsureError::ModuleAbsent));
            }
            for at in 1..6 {
                script.changed(secs(at), DEV);
            }
            run_until(&mut script, secs(10));
        });
        assert_eq!(absent.warnings, 1, "{absent:?}");
        // Another writer feeding through many closes: the device watched,
        // then the wait for that writer, once each.
        let (_, waiting) = count_logs(|| {
            let mut script = Script::new();
            script.writer = true;
            for at in 1..10 {
                script.changed(secs(at), NODE_CLOSED);
            }
            run_until(&mut script, secs(10));
        });
        assert_eq!((waiting.warnings, waiting.infos), (0, 2), "{waiting:?}");
        // An unreadable host lock over two arrivals: one warning.
        let (_, unknown) = count_logs(|| {
            let mut script = Script::new();
            script.host = Probe::Unknown(Errno(libc::ENOLCK));
            for (at, count) in [(1, 1), (2, 0), (13, 1)] {
                script.count(secs(at), count);
            }
            run_until(&mut script, secs(20));
        });
        assert_eq!(unknown.warnings, 1, "{unknown:?}");
    }

    // --- the holding lock -------------------------------------------------

    /// Taken just before each take, after `writer_holds`; released only
    /// after the stop that lets the device go, and after a lost watch's.
    #[test]
    fn the_holding_lock_is_taken_before_the_take_and_released_after_the_stop() {
        let mut script = Script::new();
        // Let go to a reader at 1 s, taken back when it leaves at 2 s, and
        // let go with the watch at 3 s (then found and taken again).
        script.count(secs(1), 1);
        script.count(secs(2), 0);
        script.wake(secs(3), Wake::WatchLost(Errno(libc::ENODEV)));
        let helper = run_until(&mut script, secs(5));
        let takes = script.places(Call::Take);
        let stops = script.places(Call::Stop);
        assert_eq!(
            script.lock_places(LockCall::Hold),
            takes,
            "{:?}",
            script.calls
        );
        let writer_holds = script.places(Call::WriterHolds(NODE));
        for take in &takes {
            assert!(writer_holds.contains(&(take - 1)), "{:?}", script.calls);
        }
        // Released after each stop's call, before any later call.
        let after_stops: Vec<usize> = stops.iter().map(|stop| stop + 1).collect();
        assert_eq!(script.lock_places(LockCall::Release), after_stops);
        assert!(stops.len() >= 2, "a let-go and a lost watch: {stops:?}");
        assert!(helper.holding);
    }

    #[test]
    fn a_contended_holding_lock_is_retried_not_skipped() {
        let mut script = Script::new();
        script
            .locks
            .extend([LockTry::WouldBlock, LockTry::WouldBlock]);
        let helper = run_until(&mut script, secs(5));
        assert_eq!(script.lock_places(LockCall::Hold).len(), 3);
        assert_eq!(script.times(Call::Take), [2 * LOCK_RETRY]);
        assert!(helper.holding);
    }

    #[test]
    fn a_contended_lock_is_not_warned() {
        let (script, logged) = count_logs(|| {
            let mut script = Script::new();
            script.locks.extend([LockTry::WouldBlock; 5]);
            run_until(&mut script, secs(5));
            script
        });
        assert_eq!(script.count_of(Call::Take), 1);
        assert_eq!(logged.warnings, 0, "{logged:?}");
    }

    #[test]
    fn an_unavailable_holding_lock_does_not_stop_the_hold() {
        let (script, logged) = count_logs(|| {
            let mut script = Script::new();
            script
                .locks
                .push_back(LockTry::Unavailable(Errno(libc::EACCES)));
            script
                .locks
                .push_back(LockTry::Unavailable(Errno(libc::EACCES)));
            script.count(secs(1), 1);
            let helper = run_until(&mut script, secs(12));
            assert!(helper.holding);
            script
        });
        assert_eq!(script.times(Call::Take), [Duration::ZERO, secs(11)]);
        assert_eq!(logged.warnings, 1, "{logged:?}");
    }

    #[test]
    fn a_take_that_fails_releases_the_holding_lock() {
        let mut script = Script::new();
        script.takes.push_back(Err(Taken::Held));
        let helper = run_until(&mut script, secs(5));
        let takes = script.places(Call::Take);
        assert_eq!(takes.len(), 2, "{:?}", script.calls);
        assert_eq!(script.lock_places(LockCall::Release), [takes[0] + 1]);
        assert!(helper.holding);
    }

    #[test]
    fn a_streaming_writer_leaves_the_holding_lock_free() {
        let mut script = Script::new();
        script.writer = true;
        for at in 1..5 {
            script.changed(secs(at), NODE_CLOSED);
        }
        run_until(&mut script, secs(5));
        assert!(script.count_of(Call::WriterHolds(NODE)) >= 4);
        assert_eq!(script.lock_calls, []);
    }

    /// One `inotify_event` record with `name` padded to 16 bytes.
    fn inotify_event(wd: i32, mask: u32, name: &[u8]) -> Vec<u8> {
        let mut padded = name.to_vec();
        padded.resize(16, 0);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&wd.to_ne_bytes());
        bytes.extend_from_slice(&mask.to_ne_bytes());
        bytes.extend_from_slice(&0u32.to_ne_bytes());
        bytes.extend_from_slice(&(padded.len() as u32).to_ne_bytes());
        bytes.extend_from_slice(&padded);
        bytes
    }

    #[test]
    fn the_watches_read_names_and_closes() {
        let watches = Watches {
            dev: 1,
            node: Some(2),
            dir: Some(3),
            lock_name: OsString::from("garim.lock"),
        };
        let mut bytes = inotify_event(1, sys::IN_ATTRIB, b"video7");
        bytes.extend(inotify_event(1, sys::IN_CREATE, b"sda1"));
        bytes.extend(inotify_event(3, sys::IN_CLOSE_WRITE, b"settings.toml"));
        let read = watches.read(&bytes);
        assert_eq!(read.changes, DEV);
        let read = watches.read(&inotify_event(3, sys::IN_CLOSE_WRITE, b"garim.lock"));
        assert_eq!(read.changes, LOCK);
        let read = watches.read(&inotify_event(2, sys::IN_CLOSE_NOWRITE, b""));
        assert!(read.changes.node);
        assert!(!read.node_lost);
        let read = watches.read(&inotify_event(2, sys::IN_IGNORED, b""));
        assert!(read.node_lost);
        let read = watches.read(&inotify_event(1, sys::IN_CLOSE_WRITE, b"v4l2loopback"));
        assert_eq!(read.changes, DEV);
    }

    /// The helper's own camera carries no holding lock, or its probe would
    /// read the helper's own lock as "the helper holds" and the helper's
    /// take would answer `Ok` from rest while holding nothing.
    #[test]
    fn the_helpers_run_builds_its_camera_without_the_holding_lock() {
        let source = include_str!("helper.rs");
        let run = &source[..source.find("const TAKE_RETRY").unwrap()];
        assert!(run.contains("LoopbackCamera::for_helper()"));
        assert!(!run.contains(concat!("LoopbackCamera::", "new()")));
    }

    impl Changes {
        const ALL_FOR_TESTS: Changes = Changes {
            dev: true,
            node: true,
            host_lock: true,
        };
    }
}
