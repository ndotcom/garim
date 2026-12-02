// SPDX-License-Identifier: GPL-3.0-or-later
//! [`SectionCamera`]: the [`VirtualCamera`] of Windows over `Frames`, the
//! one named object of ADR-0021 the transport owns (`Readers` and `Wake`
//! are the reader watch's, ADR-0021's amendment of 2026-12-02).

use std::time::{Duration, Instant};

use garim_core::{FrameSize, OutputLoan, Published, Recovery, Stage, StageError};

use super::layout::{
    CAMERA_CLSID, HEIGHT, HOST_RUNNING, HOST_STOPPING, VIDEO_INPUT_CATEGORY, WIDTH,
};
use super::objects::{CreateError, Descriptors, FramesObject, Names, TransportMark};
use super::registered::{Registered, decide};
use super::sys::{
    self, FramesView, Handle, MEDIUM_RID, RegistrationKeys, RegistryRoot, SysError, View,
};
use super::tries::{Held, Tries};
use super::writer::FramesWriter;
use crate::camera::{SendOutcome, SessionState, Signals, Staging, VirtualCamera};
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

/// The [`VirtualCamera`] of Windows: creates `Local\GarimCamera.2.Frames`
/// (ADR-0021) when it starts and writes each frame into the slot after the
/// newest. It reports no reader count of its own: its signals' readers stay
/// `Unknown`, and the count comes from the process's reader watch
/// (`system_reader_watch`), the one source of it (ADR-0012 and ADR-0021,
/// amendments of 2026-12-02).
///
/// Built and owned by the output thread, like every transport; not
/// `Send`. [`VirtualCamera::start`] creates the objects at most once a
/// second, however often it is called; that cadence lives in this value,
/// so a host that built a new transport on every pass would try on every
/// pass. Each real try first checks that Garim Camera's filter is
/// registered, in either registry view (ADR-0021): when it is not, `start`
/// gives `WaitForDevice`, the session reads `DriverAbsent` until a try
/// finds it, and nothing is created. A name held by another program gives
/// `WaitForDevice` too, and the session reads `NotFeeding` for the first
/// two seconds of refusals and `NotOwner` after them (ADR-0021). A try
/// whose read of the registration fails gives `Restart` with `NotFeeding`
/// and logs the Win32 code when it differs from the last one logged (a
/// check that decided, in between, makes the next failure log again);
/// like a try that found the filter absent, it ends a run of refusals. A start
/// that succeeds leaves `NotFeeding`, and the first frame sent makes it
/// `Owner`. The registration is checked when a start is tried, not while
/// feeding: a filter removed while the host feeds leaves `Owner` until the
/// next stop. A send or a resend never
/// gives `Dropped`: three overwriting slots always have room. A send or a
/// resend allocates nothing. A host in an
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
    /// Why the last real try did not start: what a `start` that is not due
    /// returns and writes.
    waiting: Waiting,
    /// The keys of the product's registration; `None` for a tagged
    /// transport, which feeds without a filter and does not check.
    registration: Option<RegistrationKeys>,
    /// The code of the last undecided check, so a code that repeats every
    /// second is logged once.
    undecided: Option<u32>,
    feeding: Option<Feeding>,
    /// Real tries made: the tests' count of the create seam.
    #[cfg(test)]
    creates: usize,
    /// A failure every real try returns instead of creating: the tests'
    /// way to a failed call on a free name.
    #[cfg(test)]
    fail_open: Option<SysError>,
    /// An answer every check gives instead of reading the registry; with
    /// one, a tagged transport checks too.
    #[cfg(test)]
    registered: Option<Registered>,
    /// Checks made.
    #[cfg(test)]
    checks: usize,
}

/// Why the transport is not feeding, as the last real try found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Waiting {
    /// No real try has failed since the last start or stop.
    No,
    /// The filter is not registered.
    Absent,
    /// The names are held by another program.
    Held,
    /// A system call failed, or the registration could not be read.
    Failed,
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
        SectionCamera::build(size, Names::product(), Some(product_registration()))
    }

    /// As [`SectionCamera::new`], with `.tag` appended to the three names,
    /// for tests and benchmarks that run beside a host. It does not check
    /// the filter's registration, and the first frame sent makes the
    /// session `Owner`. `Fatal` for an empty tag, a tag longer than 32
    /// characters or one with a backslash.
    #[cfg(any(test, feature = "fake"))]
    pub fn with_tag(size: FrameSize, tag: &str) -> Result<SectionCamera, StageError> {
        if tag.is_empty() || tag.chars().count() > 32 || tag.contains('\\') {
            return Err(FATAL);
        }
        SectionCamera::build(size, Names::tagged(tag), None)
    }

    fn build(
        size: FrameSize,
        names: Names,
        registration: Option<RegistrationKeys>,
    ) -> Result<SectionCamera, StageError> {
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
            waiting: Waiting::No,
            registration,
            undecided: None,
            feeding: None,
            #[cfg(test)]
            creates: 0,
            #[cfg(test)]
            fail_open: None,
            #[cfg(test)]
            registered: None,
            #[cfg(test)]
            checks: 0,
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

    /// Whether the filter is registered; `None` when this transport does
    /// not check.
    fn registered(&mut self) -> Option<Registered> {
        #[cfg(test)]
        if let Some(answer) = self.registered {
            self.checks += 1;
            return Some(answer);
        }
        let keys = self.registration.as_ref()?;
        #[cfg(test)]
        {
            self.checks += 1;
        }
        Some(decide(
            sys::camera_registration(View::Native64, keys),
            sys::camera_registration(View::Wow32, keys),
        ))
    }

    /// The not-due answer: the last real try's, with its session written
    /// again, since a held name turns `NotOwner` with time.
    fn repeat(&self, now: Duration) -> Result<(), StageError> {
        match self.waiting {
            Waiting::Absent => {
                self.signals.set_session(SessionState::DriverAbsent);
                Err(WAIT_FOR_DEVICE)
            }
            Waiting::Held => {
                self.report_held(now);
                Err(WAIT_FOR_DEVICE)
            }
            // `No` is not reached: a try is due after a start or a stop.
            Waiting::Failed | Waiting::No => {
                self.signals.set_session(SessionState::NotFeeding);
                Err(RESTART)
            }
        }
    }

    /// A real try's check: `Err` with the result of the try when the filter
    /// is not registered or the registration cannot be read.
    fn check(&mut self) -> Result<(), StageError> {
        let answer = self.registered();
        if !matches!(answer, Some(Registered::Undecided(_))) {
            self.undecided = None;
        }
        match answer {
            Some(Registered::No) => {
                self.tries.end_refusals();
                self.waiting = Waiting::Absent;
                self.signals.set_session(SessionState::DriverAbsent);
                Err(WAIT_FOR_DEVICE)
            }
            Some(Registered::Undecided(code)) => {
                if self.undecided != Some(code) {
                    tracing::warn!(
                        stage = "output",
                        code,
                        "the camera's registration could not be read"
                    );
                    self.undecided = Some(code);
                }
                self.tries.end_refusals();
                self.waiting = Waiting::Failed;
                self.signals.set_session(SessionState::NotFeeding);
                Err(RESTART)
            }
            Some(Registered::Yes) | None => Ok(()),
        }
    }

    /// One real try: `Frames` and its header.
    fn open(&mut self) -> Result<Feeding, CreateError> {
        #[cfg(test)]
        {
            self.creates += 1;
            if let Some(error) = self.fail_open {
                return Err(CreateError::System(error));
            }
        }
        let frames = FramesObject::create(&self.names, &self.descriptors)?;
        Feeding::begin(frames, &self.names)
    }
}

/// The keys of the product's registration: Garim Camera's CLSID under the
/// video input category, in the merged classes root. The one place they
/// are made, for the transport's check and the reader watch's.
pub(super) fn product_registration() -> RegistrationKeys {
    RegistrationKeys::new(
        RegistryRoot::ClassesRoot,
        VIDEO_INPUT_CATEGORY,
        CAMERA_CLSID,
    )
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
    /// As the trait says, never `Dropped`. Allocates nothing.
    fn send_with<F>(&mut self, make: F) -> Result<SendOutcome, StageError>
    where
        F: for<'a> FnOnce(OutputLoan<'a>) -> Option<Published<'a>>,
    {
        let (feeding, signals) = (&mut self.feeding, &self.signals);
        self.staging
            .send(make, |proof| deliver(feeding, signals, proof.bytes()))
    }

    /// As the trait says; never `Dropped`. Allocates nothing. The bytes
    /// are written into the slot after the newest with a new sequence and
    /// stamp, as a send writes them: the slot `published` names is never
    /// written, since a reader may be copying it.
    fn resend(&mut self) -> Result<SendOutcome, StageError> {
        let (feeding, signals) = (&mut self.feeding, &self.signals);
        self.staging
            .resend(|bytes| deliver(feeding, signals, bytes))
    }

    /// Checks the filter's registration, then creates `Frames` with the
    /// descriptor of ADR-0021 and writes its header (state starting). A
    /// no-op while feeding. A real try is made at most once a second;
    /// between real tries `start` touches nothing in the system and returns
    /// the last real try's error, allocating nothing.
    /// `WaitForDevice` with the session `DriverAbsent` when the filter is
    /// registered in neither registry view, and nothing created;
    /// `Restart` with `NotFeeding` when a view cannot be read and the
    /// other does not have it, with the Win32 code logged as
    /// [`SectionCamera`] says.
    /// `WaitForDevice` when the name is held; `Restart` when a system call
    /// fails, with its code logged.
    /// The check reads two registry keys per view and opens no file; it
    /// runs on the caller's thread, at most once a second, never on the
    /// frame path. A registered try writes the session `NotFeeding` and
    /// leaves it there on a success or a failed call; a held name reads as
    /// [`SectionCamera`] says.
    fn start(&mut self) -> Result<(), StageError> {
        if self.feeding.is_some() {
            return Ok(());
        }
        let now = self.now();
        if !self.tries.due(now) {
            return self.repeat(now);
        }
        self.tries.tried(now);
        self.check()?;
        self.signals.set_session(SessionState::NotFeeding);
        let (waiting, error) = match self.open() {
            Ok(feeding) => {
                // A frame sent to an earlier session is not this one's to
                // send again.
                self.staging.forget();
                self.feeding = Some(feeding);
                self.tries.succeeded();
                self.waiting = Waiting::No;
                return Ok(());
            }
            Err(CreateError::Taken) => {
                self.tries.refused(now);
                self.report_held(now);
                (Waiting::Held, WAIT_FOR_DEVICE)
            }
            Err(CreateError::System(error)) => (Waiting::Failed, system_failure("create", error)),
        };
        self.waiting = waiting;
        Err(error)
    }

    /// Writes the state stopping, then unmaps and closes `Frames`; the
    /// session reads `NotFeeding`. `Readers` and `Wake`, the reader
    /// watch's, are not touched. The next `start` tries at once.
    fn stop(&mut self) {
        self.staging.forget();
        self.feeding = None;
        self.tries.forget();
        self.waiting = Waiting::No;
        self.signals.set_session(SessionState::NotFeeding);
    }

    fn signals(&self) -> Signals {
        self.signals.clone()
    }
}

/// Hands `bytes` to the feeding session, for a send and a resend alike:
/// `NotFeeding` with none; otherwise the bytes written into the slot after
/// the newest with a new stamp, `Err(FATAL)` when the view refuses the
/// write. The first frame of a session writes `HOST_RUNNING` and makes the
/// session `Owner`.
fn deliver(
    feeding: &mut Option<Feeding>,
    signals: &Signals,
    bytes: &[u8],
) -> Result<SendOutcome, StageError> {
    let Some(feeding) = feeding else {
        return Ok(SendOutcome::NotFeeding);
    };
    #[cfg(test)]
    if feeding.refuse_write {
        return Err(FATAL);
    }
    if !feeding.writer.write(&mut feeding.view, bytes, sys::counter) {
        return Err(FATAL);
    }
    if !feeding.running {
        FramesWriter::set_state(&feeding.view, HOST_RUNNING);
        feeding.running = true;
        // The start that led here found the filter registered (or this
        // transport does not check), and a frame is handed on to it.
        signals.set_session(SessionState::Owner);
    }
    Ok(SendOutcome::Sent)
}

impl Drop for SectionCamera {
    fn drop(&mut self) {
        self.stop();
    }
}

/// One feeding session: the `Frames` handle and view, owned by the output
/// thread.
#[derive(Debug)]
struct Feeding {
    view: FramesView,
    writer: FramesWriter,
    /// Kept open while feeding; the view alone would keep the section.
    _frames: Handle,
    /// Whether `HOST_RUNNING` has been written.
    running: bool,
    /// Stands while this session exists: the transport is started (holds
    /// `Frames`), which it is only after the start's check found the filter
    /// registered (or this transport does not check). The reader watch of
    /// these names then leaves the registration to that check (ADR-0021: a
    /// filter unregistered while the host feeds is noticed at its next
    /// start), and does not look at whether the `Frames` name exists, since
    /// that `Frames` is this session's. A transport that is not started has
    /// no mark, and the watch asks and looks.
    _mark: TransportMark,
    /// Every write refused, as a view that refuses it would: the tests'
    /// way to a failed send and a failed resend.
    #[cfg(test)]
    refuse_write: bool,
}

impl Feeding {
    /// The frames header, written with the magic last.
    fn begin(frames: FramesObject, names: &Names) -> Result<Feeding, CreateError> {
        let FramesObject { frames, view } = frames;
        // Not reached with views of the layout's size; code 0 says "no
        // system error" in the log.
        let writer = FramesWriter::init(&view).ok_or(CreateError::System(SysError(0)))?;
        Ok(Feeding {
            view,
            writer,
            _frames: frames,
            running: false,
            _mark: TransportMark::new(names),
            #[cfg(test)]
            refuse_write: false,
        })
    }
}

impl Drop for Feeding {
    /// Stopping first, and only then (as the fields drop) the view unmapped
    /// and the handle closed.
    fn drop(&mut self) {
        FramesWriter::set_state(&self.view, HOST_STOPPING);
    }
}

#[cfg(test)]
impl SectionCamera {
    pub(super) fn set_now(&mut self, now: Duration) {
        self.fixed_now = Some(now);
    }

    /// A transport under `names`, past `with_tag`'s check of the tag.
    pub(super) fn with_names(size: FrameSize, names: Names) -> Result<SectionCamera, StageError> {
        SectionCamera::build(size, names, None)
    }

    /// Makes every check answer `answer` (`None`: as built).
    pub(super) fn script_registration(&mut self, answer: Option<Registered>) {
        self.registered = answer;
    }

    pub(super) fn checks(&self) -> usize {
        self.checks
    }

    pub(super) fn fail_open(&mut self, error: Option<SysError>) {
        self.fail_open = error;
    }

    pub(super) fn creates(&self) -> usize {
        self.creates
    }

    pub(super) fn names(&self) -> &Names {
        &self.names
    }

    /// Makes the current session's writes fail (or succeed again).
    pub(super) fn refuse_writes(&mut self, refuse: bool) {
        let Some(feeding) = &mut self.feeding else {
            panic!("no session");
        };
        feeding.refuse_write = refuse;
    }
}
