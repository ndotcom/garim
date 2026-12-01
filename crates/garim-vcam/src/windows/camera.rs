// SPDX-License-Identifier: GPL-3.0-or-later
//! [`SectionCamera`]: the [`VirtualCamera`] of Windows over the three named
//! objects of ADR-0021.

use std::sync::Arc;
use std::time::{Duration, Instant};

use garim_core::{FrameSize, OutputLoan, Published, Recovery, Stage, StageError};

use super::layout::{HEIGHT, HOST_RUNNING, HOST_STOPPING, WIDTH};
use super::objects::{CreateError, Descriptors, Names, Objects};
use super::readers::{self, Hook, Shared, SpawnWorker, Worker};
use super::sys::{self, FramesView, Handle, MEDIUM_RID, SysError, TableView};
use super::tries::{Held, TRY_INTERVAL_MS, Tries};
use super::writer::FramesWriter;
use crate::camera::{ReaderCount, SendOutcome, SessionState, Signals, Staging, VirtualCamera};
use crate::sealed::Sealed;

const FATAL: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};

const RESTART: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Restart,
};

const WAIT_FOR_DEVICE: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::WaitForDevice,
};

/// The [`VirtualCamera`] of Windows: creates `Local\GarimCamera.1.Frames`,
/// `...Readers` and `...Wake` (ADR-0021) when it starts and writes each
/// frame into the slot after the newest; a worker thread of its own turns
/// the readers table into the reader count.
///
/// Built and owned by the output thread, like every transport; not
/// `Send`. [`VirtualCamera::start`] creates the objects at most once a
/// second, however often it is called; that cadence lives in this value,
/// so a host that built a new transport on every pass would try on every
/// pass. A name held by another program gives `WaitForDevice` from
/// `start`, and the session reads `NotFeeding` for the first two seconds
/// of refusals and `NotOwner` after them (ADR-0021). Until the filter's
/// registration is checked (<https://github.com/ndotcom/garim/issues/158>)
/// the session is never `Owner` or `DriverAbsent`: a start that succeeds
/// leaves `NotFeeding`, and the first frame sent makes it `Unknown`
/// (feeding, not judged). A send never
/// gives `Dropped`: three overwriting slots always have room. A send
/// allocates nothing, except when it replaces a worker thread that ended
/// (at most once a second; a thread and its name). A host in an
/// AppContainer or with a restricted token (not supported, ADR-0021)
/// would read the namespace's access-denied as a held name. No frame
/// byte, address, SID or table content is logged; events carry the stage,
/// a Win32 error code and counts.
pub struct SectionCamera {
    staging: Staging,
    names: Names,
    descriptors: Descriptors,
    signals: Signals,
    /// The transport's monotonic clock starts here; read once per call and
    /// passed to the pure rules.
    born: Instant,
    /// A time the tests set in place of the clock.
    #[cfg(test)]
    fixed_now: Option<Duration>,
    tries: Tries,
    /// What a `start` that is not due returns: the last real try's error.
    last_error: StageError,
    feeding: Option<Feeding>,
    hook: Hook,
    /// Starts a worker: `Worker::spawn`, or a failing one in tests.
    spawn: SpawnWorker,
    /// Real tries made: the tests' count of the create seam.
    #[cfg(test)]
    creates: usize,
}

impl SectionCamera {
    /// A stopped transport for 1280x720 BGRA under the product's names;
    /// nothing is created until [`VirtualCamera::start`]. Fails with stage
    /// `Output`: `Fatal` for any other size, when the staging buffer cannot
    /// be allocated, or when this process, or the thread while it
    /// impersonates (whose token the creates are checked against), runs
    /// below medium integrity, since such a host could be refused by
    /// the session's namespace itself and would then report the names as
    /// held by another program (ADR-0021 has it leave at start);
    /// `Restart` when the token cannot be read.
    pub fn new(size: FrameSize) -> Result<SectionCamera, StageError> {
        SectionCamera::build(size, Names::product())
    }

    /// As [`SectionCamera::new`], with `.tag` appended to the three names,
    /// for tests and benchmarks that run beside a host. `Fatal` for an
    /// empty tag, a tag longer than 32 characters or one with a backslash.
    #[cfg(any(test, feature = "fake"))]
    pub fn with_tag(size: FrameSize, tag: &str) -> Result<SectionCamera, StageError> {
        if tag.is_empty() || tag.chars().count() > 32 || tag.contains('\\') {
            return Err(FATAL);
        }
        SectionCamera::build(size, Names::tagged(tag))
    }

    fn build(size: FrameSize, names: Names) -> Result<SectionCamera, StageError> {
        if (size.width(), size.height()) != (WIDTH, HEIGHT) {
            return Err(FATAL);
        }
        let level = sys::integrity_rid().map_err(|error| system_failure("integrity", error))?;
        if level < MEDIUM_RID {
            tracing::warn!(stage = "output", "below medium integrity: no transport");
            return Err(FATAL);
        }
        let user = sys::user_sid().map_err(|error| system_failure("user", error))?;
        Ok(SectionCamera {
            staging: Staging::new(size).map_err(|_| FATAL)?,
            names,
            descriptors: Descriptors::for_user(&user),
            signals: Signals::new(),
            born: Instant::now(),
            #[cfg(test)]
            fixed_now: None,
            tries: Tries::default(),
            last_error: RESTART,
            feeding: None,
            hook: Arc::new(|| {}),
            spawn: Worker::spawn,
            #[cfg(test)]
            creates: 0,
        })
    }

    /// Now on the transport's clock.
    fn now(&self) -> Duration {
        #[cfg(test)]
        if let Some(fixed) = self.fixed_now {
            return fixed;
        }
        self.born.elapsed()
    }

    /// The session a held name reads as, or after another failure.
    fn report_held(&self, now: Duration) {
        let session = match self.tries.held(now) {
            Some(Held::NotOwner) => SessionState::NotOwner,
            Some(Held::Waiting) | None => SessionState::NotFeeding,
        };
        self.signals.set_session(session);
    }

    /// One real try: the objects, both headers and the worker.
    fn open(&mut self) -> Result<Feeding, CreateError> {
        #[cfg(test)]
        {
            self.creates += 1;
        }
        let objects = Objects::create(&self.names, &self.descriptors)?;
        Feeding::begin(objects, &self.signals, &self.hook, self.spawn, self.now())
    }
}

/// This system's transport for frames of `size`: [`SectionCamera::new`],
/// which fails as it does (`Fatal` for any size but 1280x720).
pub fn system_camera(size: FrameSize) -> Result<SectionCamera, StageError> {
    SectionCamera::new(size)
}

fn system_failure(call: &'static str, error: SysError) -> StageError {
    tracing::warn!(
        stage = "output",
        call,
        code = error.0,
        "a system call failed"
    );
    RESTART
}

impl Sealed for SectionCamera {}

impl VirtualCamera for SectionCamera {
    /// As the trait says, never `Dropped`. While feeding, a worker thread
    /// that has ended is replaced at most once a second, and the frame is
    /// sent all the same; the readers read `Unknown` until the new worker's
    /// first scan. Only that replacement allocates (a thread and its name);
    /// every other send allocates nothing.
    fn send_with<F>(&mut self, make: F) -> Result<SendOutcome, StageError>
    where
        F: for<'a> FnOnce(OutputLoan<'a>) -> Option<Published<'a>>,
    {
        // Read before `make`, which borrows the staging buffer until the
        // proof is written; nothing a driver can see happens here.
        let now = self.now();
        let Some(proof) = self.staging.lend_and_check(make)? else {
            return Ok(SendOutcome::NothingToSend);
        };
        let Some(feeding) = &mut self.feeding else {
            return Ok(SendOutcome::NotFeeding);
        };
        feeding.replace_ended_worker(&self.signals, &self.hook, self.spawn, now);
        if !feeding
            .writer
            .write(&mut feeding.view, proof.bytes(), sys::counter)
        {
            return Err(FATAL);
        }
        if !feeding.running {
            FramesWriter::set_state(&feeding.view, HOST_RUNNING);
            feeding.running = true;
            // A frame is handed on and nothing judges whose frames the
            // filter shows until its registration is checked.
            self.signals.set_session(SessionState::Unknown);
        }
        Ok(SendOutcome::Sent)
    }

    /// Creates the three objects with the descriptors of ADR-0021, writes
    /// both headers (state starting) and starts the worker, which scans at
    /// once. A no-op while feeding. A real try is made at most once a
    /// second; between real tries `start` touches nothing in the system
    /// and returns the last real try's error. `WaitForDevice` when a name
    /// is held (whatever was created is closed); `Restart` when a system
    /// call fails, with its code logged. A real try writes the session
    /// `NotFeeding` first and leaves it there on a success or a failed
    /// call; a held name reads as [`SectionCamera`] says. The readers read
    /// `Unknown` after any failure.
    fn start(&mut self) -> Result<(), StageError> {
        if self.feeding.is_some() {
            return Ok(());
        }
        let now = self.now();
        if !self.tries.due(now) {
            if self.last_error == WAIT_FOR_DEVICE {
                self.report_held(now);
            }
            return Err(self.last_error);
        }
        self.tries.tried(now);
        self.signals.set_session(SessionState::NotFeeding);
        let error = match self.open() {
            Ok(feeding) => {
                self.feeding = Some(feeding);
                self.tries.succeeded();
                return Ok(());
            }
            Err(CreateError::Taken) => {
                self.tries.refused(now);
                self.report_held(now);
                WAIT_FOR_DEVICE
            }
            Err(CreateError::System(error)) => system_failure("create", error),
        };
        self.signals.set_readers(ReaderCount::Unknown);
        self.last_error = error;
        Err(error)
    }

    /// Writes the state stopping, sets the worker's stop event and joins
    /// it, then unmaps and closes everything; the session reads
    /// `NotFeeding` and the readers `Unknown` (an application may still
    /// read the filter). The next `start` tries at once.
    fn stop(&mut self) {
        self.feeding = None;
        self.tries.forget();
        self.signals.set_session(SessionState::NotFeeding);
        self.signals.set_readers(ReaderCount::Unknown);
    }

    fn signals(&self) -> Signals {
        self.signals.clone()
    }
}

impl Drop for SectionCamera {
    fn drop(&mut self) {
        self.stop();
    }
}

/// One feeding session: the `Frames` handle and view, owned by the output
/// thread, and what it shares with the worker.
#[derive(Debug)]
struct Feeding {
    view: FramesView,
    writer: FramesWriter,
    /// Kept open while feeding; the view alone would keep the section.
    _frames: Handle,
    shared: Arc<Shared>,
    /// `None` only inside `drop`.
    worker: Option<Worker>,
    /// When the worker was last started, on the transport's clock.
    spawned_at: Duration,
    /// Whether `HOST_RUNNING` has been written.
    running: bool,
    /// Workers started: the tests' count.
    #[cfg(test)]
    spawns: usize,
}

impl Feeding {
    /// The headers, the shared part and the worker. When anything after the
    /// frames header fails, the header says stopping before the objects
    /// close, so a filter that opened them in that window does not wait on
    /// "starting" until its own allowance ends.
    fn begin(
        objects: Objects,
        signals: &Signals,
        hook: &Hook,
        spawn: SpawnWorker,
        now: Duration,
    ) -> Result<Feeding, CreateError> {
        let Objects {
            frames,
            frames_view,
            readers,
            table,
            wake,
        } = objects;
        // Not reached with views of the layout's size; code 0 says "no
        // system error" in the log.
        let writer = FramesWriter::init(&frames_view).ok_or(CreateError::System(SysError(0)))?;
        let started = Feeding::share(table, readers, wake, signals, hook, spawn);
        let (shared, worker) = started.inspect_err(|_| {
            FramesWriter::set_state(&frames_view, HOST_STOPPING);
        })?;
        Ok(Feeding {
            view: frames_view,
            writer,
            _frames: frames,
            shared,
            worker: Some(worker),
            spawned_at: now,
            running: false,
            #[cfg(test)]
            spawns: 1,
        })
    }

    /// The readers header, the stop event and the worker.
    fn share(
        table: TableView,
        readers: Handle,
        wake: Handle,
        signals: &Signals,
        hook: &Hook,
        spawn: SpawnWorker,
    ) -> Result<(Arc<Shared>, Worker), CreateError> {
        readers::init_table(&table).ok_or(CreateError::System(SysError(0)))?;
        let shared = Arc::new(Shared {
            table,
            _readers: readers,
            wake,
            stop: sys::private_event()?,
        });
        let worker = spawn(Arc::clone(&shared), signals.clone(), Arc::clone(hook))?;
        Ok((shared, worker))
    }

    /// Starts a new worker when the last one has ended, at most once a
    /// `TRY_INTERVAL_MS`. A failed start is logged and tried again later.
    fn replace_ended_worker(
        &mut self,
        signals: &Signals,
        hook: &Hook,
        spawn: SpawnWorker,
        now: Duration,
    ) {
        if !self.worker.as_ref().is_some_and(Worker::is_finished) {
            return;
        }
        if now.saturating_sub(self.spawned_at) < Duration::from_millis(u64::from(TRY_INTERVAL_MS)) {
            return;
        }
        self.spawned_at = now;
        signals.set_readers(ReaderCount::Unknown);
        match spawn(Arc::clone(&self.shared), signals.clone(), Arc::clone(hook)) {
            Ok(worker) => {
                #[cfg(test)]
                {
                    self.spawns += 1;
                }
                if let Some(ended) = self.worker.replace(worker) {
                    ended.reap();
                }
            }
            Err(error) => {
                tracing::warn!(
                    stage = "output",
                    code = error.0,
                    "the readers worker did not start"
                );
            }
        }
    }
}

impl Drop for Feeding {
    /// Stopping first, then the worker stopped and joined, and only then
    /// (as the fields drop) the views unmapped and the handles closed: a
    /// handle is never closed while the worker waits on it.
    fn drop(&mut self) {
        FramesWriter::set_state(&self.view, HOST_STOPPING);
        if let Some(worker) = self.worker.take() {
            worker.stop_and_join(&self.shared);
        }
    }
}

#[cfg(test)]
impl SectionCamera {
    pub(super) fn set_now(&mut self, now: Duration) {
        self.fixed_now = Some(now);
    }

    /// A transport under `names`, past `with_tag`'s check of the tag.
    pub(super) fn with_names(size: FrameSize, names: Names) -> Result<SectionCamera, StageError> {
        SectionCamera::build(size, names)
    }

    pub(super) fn set_spawn(&mut self, spawn: SpawnWorker) {
        self.spawn = spawn;
    }

    pub(super) fn set_hook(&mut self, hook: Hook) {
        self.hook = hook;
    }

    pub(super) fn creates(&self) -> usize {
        self.creates
    }

    pub(super) fn names(&self) -> &Names {
        &self.names
    }

    pub(super) fn spawns(&self) -> Option<usize> {
        self.feeding.as_ref().map(|feeding| feeding.spawns)
    }

    pub(super) fn shared(&self) -> Option<std::sync::Weak<Shared>> {
        self.feeding
            .as_ref()
            .map(|feeding| Arc::downgrade(&feeding.shared))
    }

    pub(super) fn worker_finished(&self) -> Option<bool> {
        let feeding = self.feeding.as_ref()?;
        Some(feeding.worker.as_ref().is_none_or(Worker::is_finished))
    }
}
