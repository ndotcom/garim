// SPDX-License-Identifier: GPL-3.0-or-later
//! The reader watch of Windows (ADR-0012 and ADR-0021, amendments of
//! 2026-12-02): `Readers` and `Wake`, created once on the caller's thread
//! and kept for the life of the process, and one worker thread that beats
//! and scans them. The transport creates only `Frames`; the count comes
//! from here alone. The watch creates and adopts nothing under the
//! `Frames` name; it only looks at whether that name exists.
//!
//! The worker waits on a private stop event and `Wake`, the stop event
//! first, so a stream of `Wake` cannot starve it (`WaitForMultipleObjects`
//! reports the lowest signalled index); a private event rather than a flag
//! plus `Wake`, as Firefox's notification helper waits on two events
//! (`lifecycle.rs` L200-215 at `5d22f867`), because any process of the user
//! can set or consume `Wake`. When and what it does on each wake-up is
//! `watch_plan`'s. It never resets `Wake`: the event is auto-reset and only
//! this wait consumes it, so a claim made during a scan ends the next wait
//! at once.
//!
//! Like the macOS watch (`macos/reader_watch.rs`, `Shared::look`), the
//! worker is never replaced: every step runs under `catch_unwind`; a panic
//! or a failed wait makes the count `Unknown`, beats once (a reader must
//! not take a failed step for a dead host), backs off for
//! `HOST_BEAT_PERIOD_MS` on the stop event and goes on. A stopping flag,
//! set before the stop event, is checked before every step, so a worker
//! whose waits fail still ends.
//!
//! A scan that finds a record asks whether Garim Camera's filter is
//! registered, in either registry view, as the transport does at a start
//! (`registered::decide`): a filter that was unregistered can stay loaded
//! in a process that streams (a browser's video capture service outlives
//! the tab) and keep its record beating, and its count must not read as a
//! reader of Garim Camera (ADR-0012). It asks only while no transport of
//! the same names is started (holds `Frames`) in this process
//! (`objects::transport_started`): a transport starts only after its
//! start's check found the filter registered (or this transport does not
//! check), and a filter unregistered while the host feeds is noticed at
//! its next start (ADR-0021), so a started host's count is what the table
//! says. A transport that is not started (the filter absent, its
//! registration unreadable, `Frames` held by another program) leaves the
//! watch asking. An answer is reused while it is younger than a claimed
//! scan interval, so a storm of `Wake` reads the registry about once a
//! second at most, also when the registry cannot be read.
//!
//! The same scan, under the same condition, looks at whether the `Frames`
//! name exists (`sys::section_exists`: an open for query, closed at
//! once): while it does, another holder has it (another program, an
//! earlier Garim that is stuck, a consumer still holding the section
//! after a host closed it; ADR-0021: the host cannot tell them apart), so
//! a record claimed in this host's table is not a reader this host can
//! feed (ADR-0012). The look is made on every such scan, never reused:
//! it is one kernel call (an open and its close) beside a scan of the
//! table, and it is not bounded apart from the scan, which already runs
//! on every `Wake`; the registry is read less often because a view's
//! answer takes two to four key opens. Its warning is logged once per
//! change to present, and only when no transport of these names started
//! while the scan asked (that `Frames` is this host's own).
//!
//! A count withheld for either reason is kept as `Withheld(n)` and read
//! as `Known(n)` only while a transport of these names is started at the
//! moment of the read, so a transport that starts just after a scan
//! withheld (a consumer still holding this host's earlier section) has
//! its count at once instead of up to a scan later, which could stop a
//! loop that only a reader keeps (ADR-0012). It counts a record only
//! while a transport is started, and a transport starts only after its
//! own check found the filter registered; a filter unregistered after
//! that start is counted until the transport stops and is noticed at its
//! next start (ADR-0021), as for any count while a transport is started.
//!
//! Invariant: no path gives `Known` without a scan of a table this watch
//! created; a scan that found records gives `Known(n)` with `n > 0` only
//! when the last registration answer, read at most one claimed scan
//! interval before, said registered and the `Frames` name was absent at
//! that scan, or when it did not ask (a transport of its names started);
//! a withheld count reads `Known(n)` only while such a transport is
//! started; and a count older than two scan intervals on the watch's own
//! clock reads `Unknown`. Every store of the published state goes through
//! one word, so a failed step or a damaged header clears a withheld count
//! too. Nothing is zeroed on drop: readers judge a host by its beat. Only
//! fixed text and Win32 codes are logged, never a SID, a name, a registry
//! path or a token.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::camera::product_registration;
use super::layout::{HOST_BEAT_PERIOD_MS, ReaderMemory};
use super::objects::{
    CreateError, Descriptors, Names, TableObjects, transport_started, transport_started_now,
};
use super::readers;
use super::registered::{Registered, decide};
use super::sys::{self, Handle, RegistrationKeys, SysError, View, Waited};
use super::tries::{Held, TRY_INTERVAL_MS, Tries};
use super::watch_plan::{self, Exists, ScanCount, Turn, WatchPlan, Woke};
use crate::camera::{ReaderCount, Signals};
use crate::reader_watch::ReaderWatch;

/// `WatchShared::last_scan` before the first scan.
const NEVER: u64 = u64::MAX;

/// Whether this process has made its watch; set once, never reset.
pub(super) static PROCESS_WATCH: AtomicBool = AtomicBool::new(false);

/// This system's reader watch: `None` when this process made one already,
/// when the process runs below medium integrity, or when the calling
/// thread impersonates (ADR-0021: the objects' owner and every retry come
/// from the process's token). Otherwise it creates `Readers` and `Wake` on
/// the calling thread (two kernel calls and two security descriptors,
/// well under a millisecond) and starts the worker, which scans at once.
/// When a name is held or a call fails it still returns a watch, which
/// reads `Unknown` and whose worker tries again once a second; after two
/// seconds of held names [`ReaderWatch::held`] is true. A scan that finds
/// a record while Garim Camera's filter is not registered, or while its
/// registration cannot be read, or while another holder has the
/// `Frames` name, gives `Unknown` instead of the count, except while a
/// transport of this process is started (its start's check covers it
/// and the `Frames` is its own, ADR-0021). `None` too when
/// the token, the stop event or the thread cannot be had; the process has
/// then used its one watch. With `None` the host has no reader count on
/// Windows: the transport reports none.
pub fn system_reader_watch() -> Option<ReaderWatch> {
    Watch::system().map(ReaderWatch::windows)
}

/// Takes the one watch of a process: true the first time only.
pub(super) fn take_the_one(flag: &AtomicBool) -> bool {
    flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}

/// Called after every turn of the worker, inside its `catch_unwind`, with
/// the wait in milliseconds the worker makes next (decided after the
/// turn's scan): nothing in the product; the tests' seam to follow the
/// turns, hold the worker still, or make a step panic.
pub(super) type Hook = Arc<dyn Fn(Woke, Turn, u32) + Send + Sync>;

/// How the watch asks whether Garim Camera's filter is registered.
pub(super) enum RegistrationCheck {
    /// It does not ask: every scan's count is published (the tagged test
    /// watches, which have no filter).
    #[cfg(test)]
    None,
    /// It reads these keys in both registry views.
    Keys(RegistrationKeys),
    /// The tests' answer in place of the two reads; a watch with one asks
    /// even without keys, as the transport's scripted check does.
    #[cfg(test)]
    Scripted(Arc<dyn Fn() -> Registered + Send + Sync>),
}

/// The product watch's names and the keys its check reads: what
/// [`Watch::system`] builds from.
pub(super) fn product_watch_parts() -> (Names, RegistrationKeys) {
    (Names::product(), product_registration())
}

/// What a test sets before the worker starts.
pub(super) struct Seams {
    pub(super) hook: Hook,
    /// The watch's clock, fixed from creation on.
    #[cfg(test)]
    pub(super) now: Option<Duration>,
    /// The stop event set before the worker starts.
    #[cfg(test)]
    pub(super) stopped: bool,
    /// Every wait and sleep of the worker cut to at most a millisecond, so
    /// a test that advanced the fixed clock sees the turn or try the new
    /// time makes due without waiting out the real interval. The waits
    /// still end through the system call's own timeout.
    #[cfg(test)]
    pub(super) quick_waits: bool,
}

impl Default for Seams {
    fn default() -> Seams {
        Seams {
            hook: Arc::new(|_, _, _| {}),
            #[cfg(test)]
            now: None,
            #[cfg(test)]
            stopped: false,
            #[cfg(test)]
            quick_waits: false,
        }
    }
}

/// The reader watch of one process: what [`ReaderWatch`] holds on
/// Windows. Dropping it stops and joins the worker, which closes the
/// objects.
pub(crate) struct Watch {
    shared: Arc<WatchShared>,
    /// The names it watches, for `readers()`'s question whether a
    /// transport of them is started.
    names: Names,
    /// `None` only inside `drop`.
    worker: Option<JoinHandle<()>>,
}

/// What the worker and the watch's readers share.
struct WatchShared {
    /// The watch's own: never a transport's.
    signals: Signals,
    held: AtomicBool,
    stopping: AtomicBool,
    stop: Handle,
    /// Microseconds from `born` to the last successful scan, or `NEVER`.
    last_scan: AtomicU64,
    /// The published state ([`ScanCount::to_bits`]); every store goes
    /// through [`WatchShared::publish`].
    published: AtomicU64,
    born: Instant,
    hook: Hook,
    /// Microseconds the tests fix the clock at, or `NEVER`.
    #[cfg(test)]
    fixed_now: AtomicU64,
    /// Makes every wait of the worker fail.
    #[cfg(test)]
    fail_waits: AtomicBool,
    /// `Seams::quick_waits`.
    #[cfg(test)]
    quick_waits: bool,
    /// Records the scans freed, for the tests and the test host's printout
    /// (`fake::reader_watch_frees`): one relaxed add per scan that freed
    /// one, read by nothing in the product.
    frees: AtomicU64,
    /// Real tries at creating the objects made.
    #[cfg(test)]
    creates: AtomicU64,
    /// Looks made at whether the `Frames` name exists.
    #[cfg(test)]
    looks: AtomicU64,
}

fn micros(time: Duration) -> u64 {
    u64::try_from(time.as_micros()).unwrap_or(NEVER - 1)
}

impl WatchShared {
    /// Now on the watch's monotonic clock.
    fn now(&self) -> Duration {
        #[cfg(test)]
        match self.fixed_now.load(Ordering::Acquire) {
            NEVER => {}
            fixed => return Duration::from_micros(fixed),
        }
        self.born.elapsed()
    }

    /// Stores `published`, and what the outside sees of it into the
    /// signals (a withheld count is `Unknown` there). `readers()` reads
    /// the word alone; the signals are kept written as the tests' record
    /// of what the outside sees at each store.
    fn publish(&self, published: ScanCount) {
        self.published.store(published.to_bits(), Ordering::Release);
        self.signals.set_readers(published.seen());
    }

    fn last_scan(&self) -> Option<Duration> {
        match self.last_scan.load(Ordering::Acquire) {
            NEVER => None,
            at => Some(Duration::from_micros(at)),
        }
    }

    /// `ms`, or at most one under `Seams::quick_waits`.
    fn wait_ms(&self, ms: u32) -> u32 {
        #[cfg(test)]
        if self.quick_waits {
            return ms.min(1);
        }
        ms
    }

    fn wait_two(&self, wake: &Handle, ms: u32) -> Waited {
        #[cfg(test)]
        if self.fail_waits.load(Ordering::Acquire) {
            return Waited::Failed(6);
        }
        sys::wait_two(&self.stop, wake, self.wait_ms(ms))
    }

    fn wait_stop(&self, ms: u32) -> Waited {
        #[cfg(test)]
        if self.fail_waits.load(Ordering::Acquire) {
            return Waited::Failed(6);
        }
        sys::wait_one(&self.stop, self.wait_ms(ms))
    }
}

impl Watch {
    /// [`system_reader_watch`]'s watch.
    fn system() -> Option<Watch> {
        let process = sys::process_integrity_rid();
        let impersonating = sys::impersonating();
        let (Ok(process), Ok(impersonating)) = (process, impersonating) else {
            tracing::warn!(
                stage = "output",
                "the token could not be read: no reader watch"
            );
            return None;
        };
        if !watch_plan::admit(process, impersonating) {
            tracing::warn!(
                stage = "output",
                "below medium integrity or impersonating: no reader watch"
            );
            return None;
        }
        if !take_the_one(&PROCESS_WATCH) {
            return None;
        }
        let (names, keys) = product_watch_parts();
        Watch::build(names, RegistrationCheck::Keys(keys), Seams::default())
    }

    /// A watch over `names`, made on this thread without the admission
    /// checks of [`system_reader_watch`]; the tests call it under a
    /// lowered token.
    pub(super) fn build(names: Names, check: RegistrationCheck, seams: Seams) -> Option<Watch> {
        let user = sys::user_sid()
            .map_err(|error| logged("user", error))
            .ok()?;
        let stop = sys::private_event()
            .map_err(|error| logged("stop event", error))
            .ok()?;
        #[cfg(test)]
        if seams.stopped {
            sys::set(&stop).ok()?;
        }
        let shared = Arc::new(WatchShared {
            signals: Signals::new(),
            held: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            stop,
            last_scan: AtomicU64::new(NEVER),
            published: AtomicU64::new(ScanCount::Unknown.to_bits()),
            born: Instant::now(),
            hook: seams.hook,
            #[cfg(test)]
            fixed_now: AtomicU64::new(seams.now.map_or(NEVER, micros)),
            #[cfg(test)]
            fail_waits: AtomicBool::new(false),
            #[cfg(test)]
            quick_waits: seams.quick_waits,
            frees: AtomicU64::new(0),
            #[cfg(test)]
            creates: AtomicU64::new(0),
            #[cfg(test)]
            looks: AtomicU64::new(0),
        });
        let mut worker = Worker::new(
            Arc::clone(&shared),
            names.clone(),
            Descriptors::for_user(&user),
            Check::new(check),
        );
        worker.try_create();
        let thread = std::thread::Builder::new()
            .name(String::from("garim-vcam-reader-watch"))
            .spawn(move || worker.run())
            .map_err(|error| SysError(error.raw_os_error().map_or(0, i32::cast_unsigned)))
            .map_err(|error| logged("thread", error))
            .ok()?;
        Some(Watch {
            shared,
            names,
            worker: Some(thread),
        })
    }

    /// `Known(n)` from the last scan; `Unknown` while the names are held,
    /// before the first scan, after a failed step until the next scan,
    /// when the last scan is more than two seconds old, and when the last
    /// scan withheld its count (it found a record while no transport of
    /// these names was started, and the last registration answer, read at
    /// most one claimed scan interval before, said not registered or could
    /// not be read, or the `Frames` name was present) unless a transport
    /// of these names is started now. Three atomic loads and a clock read,
    /// and for a withheld count one try of the marks' lock that does not
    /// wait (a lock busy at that instant reads as not started); any
    /// thread; never blocks.
    pub(crate) fn readers(&self) -> ReaderCount {
        let shared = &self.shared;
        let held = shared.held.load(Ordering::Acquire);
        let stale = watch_plan::stale(shared.last_scan(), shared.now());
        let published = ScanCount::from_bits(shared.published.load(Ordering::Acquire));
        watch_plan::read(published, stale, held, || {
            transport_started_now(&self.names)
        })
    }

    /// Whether `Readers` or `Wake` has been held by another object for two
    /// seconds of refusals; false again once both are created.
    pub(crate) fn held(&self) -> bool {
        self.shared.held.load(Ordering::Acquire)
    }
}

impl Drop for Watch {
    /// The stopping flag, then the stop event, then the join; the worker
    /// closes the objects as it ends.
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::Release);
        if let Err(error) = sys::set(&self.shared.stop) {
            // Not reached for a private event. The worker still sees the
            // flag at its next step, at most a wait later.
            tracing::warn!(
                stage = "output",
                code = error.0,
                "setting the stop event failed"
            );
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn logged(call: &'static str, error: SysError) -> SysError {
    tracing::warn!(
        stage = "output",
        call,
        code = error.0,
        "the reader watch's call failed"
    );
    error
}

/// What the worker does after a step.
enum Next {
    Go,
    Stop,
}

/// The worker's own state, moved into its thread.
struct Worker {
    shared: Arc<WatchShared>,
    names: Names,
    descriptors: Descriptors,
    /// `None` until a create succeeds.
    objects: Option<TableObjects>,
    tries: Tries,
    plan: WatchPlan,
    memory: ReaderMemory,
    /// What ended the last wait: the next turn's cause.
    woke: Woke,
    check: Check,
}

impl Worker {
    fn new(
        shared: Arc<WatchShared>,
        names: Names,
        descriptors: Descriptors,
        check: Check,
    ) -> Worker {
        Worker {
            shared,
            names,
            descriptors,
            check,
            objects: None,
            tries: Tries::default(),
            plan: WatchPlan::default(),
            memory: ReaderMemory::default(),
            woke: Woke::Start,
        }
    }

    /// One real try at `Readers` and `Wake`. Success writes the header and
    /// makes the next turn `Start`; a held name opens or extends the run of
    /// refusals that becomes "held" after `HOST_RETRY_MS`; a failed call is
    /// logged and is not a refusal.
    fn try_create(&mut self) {
        let now = self.shared.now();
        self.tries.tried(now);
        let made = TableObjects::create(&self.names, &self.descriptors).and_then(|objects| {
            // Not reached with a view of the layout's size.
            readers::init_table(&objects.table).ok_or(CreateError::System(SysError(0)))?;
            Ok(objects)
        });
        match made {
            Ok(objects) => {
                self.objects = Some(objects);
                self.tries.succeeded();
                self.shared.held.store(false, Ordering::Release);
                self.woke = Woke::Start;
            }
            Err(CreateError::Taken) => {
                self.tries.refused(now);
                let held = self.tries.held(now) == Some(Held::NotOwner);
                self.shared.held.store(held, Ordering::Release);
            }
            Err(CreateError::System(error)) => {
                logged("create", error);
            }
        }
        // Counted once the try's result is stored, so a test that waits
        // for the count reads that result.
        #[cfg(test)]
        self.shared.creates.fetch_add(1, Ordering::AcqRel);
    }

    fn run(mut self) {
        while !self.shared.stopping.load(Ordering::Acquire) {
            match catch_unwind(AssertUnwindSafe(|| self.step())) {
                Ok(Ok(Next::Go)) => {}
                Ok(Ok(Next::Stop)) => return,
                Ok(Err(code)) => {
                    tracing::warn!(stage = "output", code, "the reader watch's wait failed");
                    self.recover();
                }
                Err(_) => {
                    tracing::warn!(stage = "output", "a step of the reader watch panicked");
                    self.recover();
                }
            }
        }
    }

    /// One turn and the wait after it, or, before the objects exist, a try
    /// when one is due and the wait until the next. `Err` is a failed
    /// wait's code.
    fn step(&mut self) -> Result<Next, u32> {
        let Some(objects) = &self.objects else {
            return self.retry();
        };
        let now = self.shared.now();
        let turn = self.plan.turn(self.woke, now);
        if turn.beat {
            readers::beat(&objects.table);
        }
        if turn.scan {
            scan(
                &objects.table,
                &mut self.memory,
                &mut self.plan,
                &mut self.check,
                &self.names,
                &self.shared,
                now,
            );
        }
        let wait = self.plan.wait_ms();
        (self.shared.hook)(self.woke, turn, wait);
        self.woke = match self.shared.wait_two(&objects.wake, wait) {
            Waited::First => return Ok(Next::Stop),
            Waited::Second => Woke::Wake,
            Waited::TimedOut => Woke::Timeout,
            Waited::Failed(code) => return Err(code),
        };
        Ok(Next::Go)
    }

    fn retry(&mut self) -> Result<Next, u32> {
        if self.tries.due(self.shared.now()) {
            self.try_create();
            if self.objects.is_some() {
                return Ok(Next::Go);
            }
        }
        let until = self.tries.until_due(self.shared.now());
        // Rounded up, so a wait does not end just before the try is due.
        let ms = u32::try_from(until.as_micros().div_ceil(1000)).unwrap_or(TRY_INTERVAL_MS);
        match self.shared.wait_stop(ms) {
            Waited::First => Ok(Next::Stop),
            Waited::Second | Waited::TimedOut => Ok(Next::Go),
            Waited::Failed(code) => Err(code),
        }
    }

    /// After a panic or a failed wait: the count `Unknown`, one beat, and
    /// a back-off of `HOST_BEAT_PERIOD_MS` on the stop event, or asleep
    /// when that wait fails too. The next turn is a timeout's. The scan
    /// time is left as it is: the count is one atomic, so a `readers()`
    /// that begins after this store cannot read a `Known` from before it
    /// (a later `Known` comes only from a later scan).
    fn recover(&mut self) {
        self.shared.publish(ScanCount::Unknown);
        if let Some(objects) = &self.objects {
            readers::beat(&objects.table);
        }
        self.woke = Woke::Timeout;
        if let Waited::Failed(_) = self.shared.wait_stop(HOST_BEAT_PERIOD_MS) {
            let ms = self.shared.wait_ms(HOST_BEAT_PERIOD_MS);
            std::thread::sleep(Duration::from_millis(u64::from(ms)));
        }
    }
}

/// The worker's check of the filter's registration and its last answer.
struct Check {
    how: RegistrationCheck,
    /// The last answer read, with the time it was read on the watch's
    /// clock.
    answered: Option<(Duration, Registered)>,
    /// The last look at the `Frames` name, kept only so its warning is
    /// logged once per change, never reused as an answer.
    frames: Option<Exists>,
}

impl Check {
    fn new(how: RegistrationCheck) -> Check {
        Check {
            how,
            answered: None,
            frames: None,
        }
    }

    /// Whether an object has the `Frames` name of `names` now: looked at on
    /// every call, since a remembered answer would be up to a scan
    /// interval stale both ways (a stale "absent" right after this host's
    /// own stop). A transport of `names` that started after the scan's
    /// own check (while the registration was read) may be what the look
    /// met: then nothing is warned or remembered, so the first look after
    /// that transport stops warns about a holder present then.
    fn frames(&mut self, names: &Names) -> Exists {
        let exists = sys::section_exists(names.frames());
        if exists == Exists::Present && transport_started(names) {
            self.frames = None;
            return exists;
        }
        if exists == Exists::Present && self.frames != Some(Exists::Present) {
            tracing::warn!(
                stage = "output",
                "another holder has the camera's frames name: its readers are not counted"
            );
        }
        self.frames = Some(exists);
        exists
    }

    /// Whether the filter is registered at `now`: the last answer while
    /// it is fresh, else read again; `None` when this watch does not ask.
    /// An answer that cannot be read is remembered like any other, so a
    /// failing registry is not read on every `Wake`.
    fn answer(&mut self, now: Duration) -> Option<Registered> {
        if let Some((_, answer)) = self
            .answered
            .filter(|&(at, _)| watch_plan::answer_fresh(at, now))
        {
            return Some(answer);
        }
        let answer = self.read()?;
        if self.answered.map(|(_, last)| last) != Some(answer) {
            log_registration(answer);
        }
        self.answered = Some((now, answer));
        Some(answer)
    }

    fn read(&self) -> Option<Registered> {
        match &self.how {
            #[cfg(test)]
            RegistrationCheck::None => None,
            RegistrationCheck::Keys(keys) => Some(decide(
                sys::camera_registration(View::Native64, keys),
                sys::camera_registration(View::Wow32, keys),
            )),
            #[cfg(test)]
            RegistrationCheck::Scripted(answer) => Some(answer()),
        }
    }
}

/// One warning when the answer turns to not registered or unreadable,
/// none per scan.
fn log_registration(answer: Registered) {
    match answer {
        Registered::Yes => {}
        Registered::No => tracing::warn!(
            stage = "output",
            "Garim Camera is not registered: its readers are not counted"
        ),
        Registered::Undecided(code) => tracing::warn!(
            stage = "output",
            code,
            "the camera's registration could not be read: its readers are not counted"
        ),
    }
}

/// One scan at `now`, its result published. A scan that found records
/// asks `check` and looks at the `Frames` name first unless a transport
/// of `names` is started, and its count is stored only with those
/// answers, withheld when either is in doubt. A damaged header makes the
/// count `Unknown`, has its identity words written again (the beat kept)
/// and the next turn scan again.
fn scan(
    table: &sys::TableView,
    memory: &mut ReaderMemory,
    plan: &mut WatchPlan,
    check: &mut Check,
    names: &Names,
    shared: &WatchShared,
    now: Duration,
) {
    match readers::scan(table, memory, now) {
        Ok(found) => {
            if found.freed != 0 {
                shared
                    .frees
                    .fetch_add(u64::from(found.freed), Ordering::Relaxed);
            }
            // The count is published before the scan time, so a fresh time
            // never comes with an older count (`readers` loads the time
            // with `Acquire`, then the count).
            let (registered, frames) = if found.count == 0 {
                (None, None)
            } else if transport_started(names) {
                // Not looked at while started: the last look is forgotten,
                // so a holder found after this transport stops is warned
                // about again.
                check.frames = None;
                (None, None)
            } else {
                #[cfg(test)]
                shared.looks.fetch_add(1, Ordering::AcqRel);
                (check.answer(now), Some(check.frames(names)))
            };
            shared.publish(watch_plan::publishable(found.count, registered, frames));
            shared.last_scan.store(micros(now), Ordering::Release);
            plan.scanned(now, found.any_claimed);
        }
        Err(_) => {
            tracing::debug!(
                stage = "output",
                "the readers header is damaged; written again"
            );
            shared.publish(ScanCount::Unknown);
            plan.scan_failed();
            let _ = readers::init_table(table);
        }
    }
}

#[cfg(any(test, feature = "fake"))]
impl Watch {
    /// The records this watch's scans have freed.
    pub(crate) fn frees(&self) -> u64 {
        self.shared.frees.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
impl Watch {
    pub(super) fn set_now(&self, now: Duration) {
        self.shared.fixed_now.store(micros(now), Ordering::Release);
    }

    pub(super) fn fail_waits(&self, fail: bool) {
        self.shared.fail_waits.store(fail, Ordering::Release);
    }

    pub(super) fn creates(&self) -> u64 {
        self.shared.creates.load(Ordering::Acquire)
    }

    pub(super) fn looks(&self) -> u64 {
        self.shared.looks.load(Ordering::Acquire)
    }

    pub(super) fn signals(&self) -> Signals {
        self.shared.signals.clone()
    }
}
