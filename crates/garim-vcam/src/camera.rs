// SPDX-License-Identifier: GPL-3.0-or-later
//! The [`VirtualCamera`] trait, what a send reports, the reader and session
//! signals, and the private staging buffer every transport composes into.
//!
//! Invariant: the staging bytes leave [`Staging`] only as the bytes of a
//! [`Published`] proof made from them, while that proof lives, or through
//! [`Staging::resend`] as those same bytes unchanged. `resend` gives them out
//! only after the proof's hand-off, or a resend of it, ended `Ok(Sent)`, and
//! only while no closure has run on the buffer since, no hand-off has ended
//! otherwise, and the transport has not stopped or opened a new feed. No
//! other method reads them. A transport in a sibling module therefore cannot
//! send them after a dropped proof, on `NothingToSend`, after a panic left a
//! cover's intermediate pixels in them, or after a frame that was composed
//! and not sent. A transport that does not support sending again always
//! returns `Ok(NothingToSend)` from [`VirtualCamera::resend`].

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use garim_core::{
    FrameBuffer, FrameError, FrameSize, OutputLoan, PixelFormat, Published, Recovery, Stage,
    StageError,
};

use crate::sealed::Sealed;

/// Publishing composed frames to one virtual-camera driver.
///
/// The output thread builds and owns the transport and calls every method;
/// another thread watches it only through [`VirtualCamera::signals`]. There
/// is no `Send` bound, so a transport over platform handles that may not
/// move between threads needs no `unsafe impl Send`. The trait is sealed
/// and cannot be used as `dyn`: the host is generic over the transport.
pub trait VirtualCamera: Sealed {
    /// Lends the transport's whole staging buffer to `make`, which composes
    /// one frame into it and returns its proof, then hands exactly the
    /// proof's bytes to the driver.
    ///
    /// `make` runs exactly once on every call, also while not feeding and
    /// before any failure, because the host derives the preview from the
    /// frame it composes there. Nothing a driver can see happens before
    /// `make` returns. Outcomes, in the order they are decided:
    ///
    /// - `make` returns `None`: `Ok(NothingToSend)`.
    /// - the proof was made from memory other than the lent buffer: nothing
    ///   is sent, `Err(StageError { stage: Output, recovery: Fatal })`, since
    ///   it is a host bug that would repeat on every frame.
    /// - not started: `Ok(NotFeeding)`.
    /// - the driver has no room: `Ok(Dropped)`; frames are dropped, never
    ///   queued. Room is checked before the driver's presence, so a full
    ///   driver gives `Dropped`, not `WaitForDevice`, even when it has gone;
    ///   [`VirtualCamera::signals`] then shows `DriverAbsent`.
    /// - the hand-off fails: `Err` with stage `Output`; recovery
    ///   `WaitForDevice` when the driver is gone, `Retry` otherwise. The
    ///   frame is not made visible to the driver.
    /// - otherwise the bytes are written in full and only then made visible:
    ///   `Ok(Sent)`.
    ///
    /// Whenever nothing is sent the driver keeps showing the last proof's
    /// frame (covered, neutral, a `NoPerson` frame, or one made under "show
    /// as is") up to its own freshness limit, then its own placeholder,
    /// unless the host sends it again with [`VirtualCamera::resend`].
    /// After an `Err` the host's next call composes the neutral frame.
    ///
    /// A panic in `make` is not caught here; it unwinds before anything is
    /// sent and leaves the transport usable. The output thread catches it.
    ///
    /// The proof cannot leave the closure:
    ///
    /// ```compile_fail
    /// use garim_core::{OutputFrame, Published};
    /// use garim_vcam::VirtualCamera;
    /// fn keep<V: VirtualCamera>(camera: &mut V) {
    ///     let mut kept: Option<Published<'_>> = None;
    ///     let _ = camera.send_with(|loan| {
    ///         let id = loan.id();
    ///         let proof = OutputFrame::neutral(loan).publish(id).ok()?;
    ///         kept = Some(proof);
    ///         None
    ///     });
    ///     let _ = kept;
    /// }
    /// ```
    ///
    /// The same code with the proof dropped inside the closure compiles:
    ///
    /// ```
    /// use garim_core::{OutputFrame, Published};
    /// use garim_vcam::VirtualCamera;
    /// fn keep<V: VirtualCamera>(camera: &mut V) {
    ///     let mut kept: Option<Published<'_>> = None;
    ///     let _ = camera.send_with(|loan| {
    ///         let id = loan.id();
    ///         let proof = OutputFrame::neutral(loan).publish(id).ok()?;
    ///         kept = None; drop(proof);
    ///         None
    ///     });
    ///     let _ = kept;
    /// }
    /// ```
    fn send_with<F>(&mut self, make: F) -> Result<SendOutcome, StageError>
    where
        F: for<'a> FnOnce(OutputLoan<'a>) -> Option<Published<'a>>;

    /// Sends again, with a new stamp, exactly the bytes of the last frame
    /// this transport sent with `Ok(Sent)` (through `send_with` or a
    /// `resend` that ended `Ok(Sent)`). Composes nothing and offers nothing
    /// to the host's preview. A transport that does not support sending
    /// again always returns `Ok(NothingToSend)`.
    ///
    /// - `Ok(NothingToSend)`: nothing is sendable, and nothing reaches the
    ///   driver. That is the case when the last `send_with` or `resend` did
    ///   not end `Ok(Sent)` (`make` returned `None` or panicked, `Dropped`,
    ///   `NotFeeding`, an `Err`), when nothing was sent yet, and after
    ///   `stop` or a `start` that opened a new feed. A `start` that changed
    ///   nothing while feeding keeps the frame sendable.
    /// - `Ok(Dropped)`: the driver had no room; the frame is no longer
    ///   sendable.
    /// - `Err` with stage `Output`, recovery as for `send_with`; the frame
    ///   is no longer sendable; the host's next call composes the neutral
    ///   frame.
    /// - `Ok(Sent)`: handed over in full, stamped now; it stays sendable.
    ///
    /// `Ok(NotFeeding)` is never returned: not feeding implies a stop or a
    /// new feed, which leaves nothing sendable.
    fn resend(&mut self) -> Result<SendOutcome, StageError>;

    /// Finds the driver and begins feeding it. Idempotent: while a present
    /// driver is fed it returns `Ok` at once and changes nothing. A
    /// transport starts stopped. Fails with stage `Output`, and feeding
    /// stays off: recovery `WaitForDevice` when the driver cannot be fed
    /// now (not installed, not approved, not alive, or the system objects
    /// the transport needs are held by another program), `Restart` when an
    /// operating-system call fails.
    ///
    /// The caller does not wait for a notification: while not feeding it
    /// calls `start` again on each pass, at least three times a second. A
    /// transport for which a real try that often would be wrong keeps its
    /// own cadence inside `start`. A try writes the session
    /// [`SessionState::NotFeeding`] before it looks, and afterwards
    /// `DriverAbsent` only when no driver is there to be fed (not
    /// installed, not approved, not alive, its device missing). A driver
    /// that exists and is held by another program leaves `NotFeeding`, and
    /// `NotOwner` once the transport knows that another program is feeding
    /// it (on Windows after two seconds of refusals, ADR-0021). A start
    /// that succeeds leaves `NotFeeding` until a send judges the session,
    /// so `Ok` while the session reads `NotFeeding` means a start just
    /// succeeded; on Linux `Ok` with the session `Owner` before any send
    /// means Garim's camera helper holds the device for this host (the
    /// transport rests, and its sends answer `NotFeeding`).
    fn start(&mut self) -> Result<(), StageError>;

    /// Ends feeding; nothing more is sent until [`VirtualCamera::start`].
    /// Cannot fail, is idempotent, and is also run when the transport drops.
    fn stop(&mut self);

    /// A handle on the reader count and session state, for any thread.
    fn signals(&self) -> Signals;
}

/// What [`VirtualCamera::send_with`] did with a frame that was not an error.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SendOutcome {
    /// The proof's bytes were handed to the driver in full.
    Sent,
    /// The closure returned no proof; nothing was sent.
    NothingToSend,
    /// The transport is stopped; the frame was composed and not sent.
    NotFeeding,
    /// The driver had no room; the frame was dropped, not queued.
    Dropped,
}

/// How many programs read the virtual camera.
///
/// Has no default and no conversion to a number or a `bool`, so `Unknown`
/// cannot silently become zero.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReaderCount {
    /// This many readers.
    Known(u32),
    /// The count could not be read. It is neither zero nor above zero: the
    /// host must not open the physical camera on it, because the camera
    /// light is the user's proof that the camera is in use (ADR-0012 rule
    /// 3). What else the host does on it is decided by phase 3.
    Unknown,
}

/// Whether this host's frames are the ones the virtual camera shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SessionState {
    /// The driver takes this host's frames. On Linux also while Garim's
    /// camera helper holds the device for this host and nobody reads: the
    /// host rests, and `readers` reads `Known(0)`. On Windows: Garim
    /// Camera's filter was registered when the transport started, and a
    /// frame was sent to it.
    Owner,
    /// The driver does not take this host's frames while it has readers:
    /// another feeder holds it, and ADR-0011's notice applies.
    NotOwner,
    /// The driver is not listed or not alive; on macOS "not installed" and
    /// "not approved" are this one value.
    DriverAbsent,
    /// Feeding, not judged yet.
    Unknown,
    /// No call of [`VirtualCamera::start`] has returned yet.
    NotStarted,
    /// No frame is handed to a driver: a start is being tried, a try failed
    /// with something other than an absent driver, or the transport was
    /// stopped.
    NotFeeding,
}

/// A shared handle on a transport's reader count and session state. The
/// transport writes it; any thread reads it without blocking, and the latest
/// write wins. The reader count starts `Unknown`, the session `NotStarted`.
#[derive(Clone, Debug)]
pub struct Signals {
    shared: Arc<SignalValues>,
}

#[derive(Debug)]
struct SignalValues {
    /// A [`ReaderCount`]: `Known(n)` as `n`, `Unknown` as
    /// `Signals::READERS_UNKNOWN`.
    readers: AtomicU64,
    /// A [`SessionState`] as its `Signals::session_code`.
    session: AtomicU8,
    /// Every write, in order, for this crate's tests.
    #[cfg(test)]
    written: std::sync::Mutex<Vec<Written>>,
}

impl Signals {
    /// The latest reader count.
    pub fn readers(&self) -> ReaderCount {
        let value = self.shared.readers.load(Ordering::Acquire);
        u32::try_from(value).map_or(ReaderCount::Unknown, ReaderCount::Known)
    }

    /// The latest session state.
    pub fn session(&self) -> SessionState {
        match self.shared.session.load(Ordering::Acquire) {
            1 => SessionState::Owner,
            2 => SessionState::NotOwner,
            3 => SessionState::DriverAbsent,
            0 => SessionState::Unknown,
            4 => SessionState::NotStarted,
            // A code no transport writes promises nothing is fed.
            _ => SessionState::NotFeeding,
        }
    }
}

/// The transport's side: only transports in this crate make and write it.
impl Signals {
    /// Above every `u32`, so no reader count can be mistaken for it.
    const READERS_UNKNOWN: u64 = u64::MAX;

    fn session_code(state: SessionState) -> u8 {
        match state {
            SessionState::Owner => 1,
            SessionState::NotOwner => 2,
            SessionState::DriverAbsent => 3,
            SessionState::Unknown => 0,
            SessionState::NotStarted => 4,
            SessionState::NotFeeding => 5,
        }
    }

    pub(crate) fn new() -> Signals {
        Signals {
            shared: Arc::new(SignalValues {
                readers: AtomicU64::new(Signals::READERS_UNKNOWN),
                session: AtomicU8::new(Signals::session_code(SessionState::NotStarted)),
                #[cfg(test)]
                written: std::sync::Mutex::default(),
            }),
        }
    }

    pub(crate) fn set_readers(&self, readers: ReaderCount) {
        let value = match readers {
            ReaderCount::Known(count) => u64::from(count),
            ReaderCount::Unknown => Signals::READERS_UNKNOWN,
        };
        self.shared.readers.store(value, Ordering::Release);
        #[cfg(test)]
        self.record(Written::Readers(readers));
    }

    pub(crate) fn set_session(&self, state: SessionState) {
        let code = Signals::session_code(state);
        self.shared.session.store(code, Ordering::Release);
        #[cfg(test)]
        self.record(Written::Session(state));
    }
}

/// One write to a [`Signals`], as this crate's tests record it.
#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Written {
    Readers(ReaderCount),
    Session(SessionState),
}

#[cfg(test)]
impl Signals {
    fn written(&self) -> std::sync::MutexGuard<'_, Vec<Written>> {
        self.shared
            .written
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn record(&self, write: Written) {
        self.written().push(write);
    }

    /// Every write since the last call, oldest first.
    pub(crate) fn take_written(&self) -> Vec<Written> {
        std::mem::take(&mut *self.written())
    }
}

/// A proof was made from memory other than the lent staging buffer.
const WRONG_SLOT: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};

/// A transport's staging buffer: BGRA, the output size, stride equal to the
/// row, allocated once. Its bytes are readable only as a proof's bytes from
/// [`Staging::lend_and_check`] or [`Staging::send`], or as those same bytes
/// from [`Staging::resend`]; it has no other method that reads or writes
/// them, and no `Deref`.
pub(crate) struct Staging {
    buffer: FrameBuffer,
    /// The buffer holds, unchanged, the bytes of the last proof whose
    /// hand-off (or a resend of them) ended `Ok(Sent)`. The only thing
    /// `resend` reads.
    sendable: bool,
}

impl Staging {
    /// Fails as [`FrameBuffer::new`] does; each transport's constructor maps
    /// the error.
    pub(crate) fn new(size: FrameSize) -> Result<Staging, FrameError> {
        Ok(Staging {
            buffer: FrameBuffer::new(PixelFormat::Bgra8, size)?,
            sendable: false,
        })
    }

    /// Steps 1 to 4 of [`VirtualCamera::send_with`], shared by every
    /// transport: lends the whole buffer, runs `make` once, and returns its
    /// proof only if it was made from that buffer. The `for<'a>` bound keeps
    /// the proof inside `make`, as `std::thread::scope` keeps its scope.
    /// Leaves nothing sendable, before `make` runs; only [`Staging::send`]
    /// makes the buffer sendable again.
    pub(crate) fn lend_and_check<F>(&mut self, make: F) -> Result<Option<Published<'_>>, StageError>
    where
        F: for<'a> FnOnce(OutputLoan<'a>) -> Option<Published<'a>>,
    {
        self.sendable = false;
        let loan = OutputLoan::new(self.buffer.frame_mut());
        let lent = loan.id();
        let Some(published) = make(loan) else {
            return Ok(None);
        };
        // A `Published<'static>` made from leaked memory coerces to the
        // closure's lifetime, so the lifetime alone does not tie the proof to
        // this buffer; the slot does.
        if published.slot() != lent {
            return Err(WRONG_SLOT);
        }
        Ok(Some(published))
    }

    /// The one call that makes the buffer sendable: runs `make` through
    /// [`Staging::lend_and_check`] (which clears the flag first), then
    /// `hand_off` with the proof while it lives, and keeps the frame
    /// sendable only when the hand-off returned `Ok(Sent)`. No proof is
    /// `Ok(NothingToSend)` without calling `hand_off`. A panic in `make` or
    /// in `hand_off` unwinds with nothing sendable.
    #[cfg_attr(
        not(any(test, feature = "fake", target_os = "macos", windows)),
        expect(dead_code, reason = "the Linux resend is not built, issue #327")
    )]
    pub(crate) fn send<F, H>(&mut self, make: F, hand_off: H) -> Result<SendOutcome, StageError>
    where
        F: for<'a> FnOnce(OutputLoan<'a>) -> Option<Published<'a>>,
        H: FnOnce(&Published<'_>) -> Result<SendOutcome, StageError>,
    {
        // The proof borrows the whole `Staging`, so the flag is set only
        // after it is gone.
        let outcome = {
            let Some(proof) = self.lend_and_check(make)? else {
                return Ok(SendOutcome::NothingToSend);
            };
            hand_off(&proof)
        };
        self.sendable = outcome == Ok(SendOutcome::Sent);
        outcome
    }

    /// Hands the bytes of the last frame sent `Ok(Sent)` to `hand_off`
    /// again, the whole plane as its proof's bytes were, and keeps them
    /// sendable only when it returned `Ok(Sent)`. While nothing is sendable
    /// it is `Ok(NothingToSend)` and `hand_off` is not called. A panic in
    /// `hand_off` unwinds with nothing sendable.
    #[cfg_attr(
        not(any(test, feature = "fake", target_os = "macos", windows)),
        expect(dead_code, reason = "the Linux resend is not built, issue #327")
    )]
    pub(crate) fn resend<H>(&mut self, hand_off: H) -> Result<SendOutcome, StageError>
    where
        H: FnOnce(&[u8]) -> Result<SendOutcome, StageError>,
    {
        if !self.sendable {
            return Ok(SendOutcome::NothingToSend);
        }
        self.sendable = false;
        let outcome = hand_off(self.buffer.frame_mut().plane_mut().0);
        self.sendable = outcome == Ok(SendOutcome::Sent);
        outcome
    }

    /// Leaves nothing sendable: for a stop, and for a start that opens a
    /// new feed.
    #[cfg_attr(
        not(any(test, feature = "fake", target_os = "macos", windows)),
        expect(dead_code, reason = "the Linux resend is not built, issue #327")
    )]
    pub(crate) fn forget(&mut self) {
        self.sendable = false;
    }
}

#[cfg(test)]
mod staging_tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::time::Duration;

    use garim_core::test_support::{fake_plan, fixed_generation};
    use garim_core::{
        CaptureTime, Cover, CoverInput, FrameMut, OutputFrame, PolicyConfig, PolicyOutput, compose,
    };

    use super::*;

    const SIZE: (u32, u32) = (6, 4);

    const ERROR: StageError = StageError {
        stage: Stage::Output,
        recovery: Recovery::Retry,
    };

    fn staging() -> Staging {
        Staging::new(FrameSize::new(SIZE.0, SIZE.1).unwrap()).unwrap()
    }

    /// Fills the whole output with one byte, so each frame can be told apart.
    struct Fill(u8);

    impl Cover for Fill {
        fn cover(&mut self, _: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
            out.plane_mut().0.fill(self.0);
            Ok(())
        }
    }

    /// Composes a `NoPerson` frame filled with `value` into the loan.
    fn filled(value: u8) -> impl for<'a> FnOnce(OutputLoan<'a>) -> Option<Published<'a>> {
        move |loan| {
            let size = FrameSize::new(SIZE.0, SIZE.1).unwrap();
            let input = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
            let zero = CaptureTime::from_duration(Duration::ZERO);
            let frame = input.frame(fixed_generation(1), 0, zero);
            let plan = fake_plan(frame.stamp(), PolicyOutput::NoPerson, &[]);
            let id = loan.id();
            compose(
                frame,
                &plan,
                &PolicyConfig::default(),
                &mut Fill(value),
                loan,
            )
            .publish(id)
            .ok()
        }
    }

    fn bytes_of(value: u8) -> Vec<u8> {
        vec![value; (SIZE.0 * SIZE.1 * 4) as usize]
    }

    /// A send of a frame filled with `value` that the driver takes.
    fn sent(staging: &mut Staging, value: u8) {
        let outcome = staging.send(filled(value), |_| Ok(SendOutcome::Sent));
        assert_eq!(outcome, Ok(SendOutcome::Sent));
    }

    /// Resends, returning the bytes the hand-off saw, or `None` when it was
    /// not called.
    fn resent(staging: &mut Staging) -> (Result<SendOutcome, StageError>, Option<Vec<u8>>) {
        let mut seen = None;
        let outcome = staging.resend(|bytes| {
            seen = Some(bytes.to_vec());
            Ok(SendOutcome::Sent)
        });
        (outcome, seen)
    }

    fn nothing_sendable(staging: &mut Staging) {
        assert_eq!(resent(staging), (Ok(SendOutcome::NothingToSend), None));
    }

    #[test]
    fn nothing_is_sendable_before_a_send() {
        nothing_sendable(&mut staging());
    }

    #[test]
    fn a_sent_frame_is_resent_with_the_same_bytes() {
        let mut staging = staging();
        let mut handed = Vec::new();
        let outcome = staging.send(filled(7), |proof| {
            handed = proof.bytes().to_vec();
            Ok(SendOutcome::Sent)
        });
        assert_eq!(outcome, Ok(SendOutcome::Sent));
        assert_eq!(handed, bytes_of(7));
        assert_eq!(resent(&mut staging), (Ok(SendOutcome::Sent), Some(handed)));
    }

    #[test]
    fn every_ending_of_a_send_but_sent_leaves_nothing_sendable() {
        for ending in [
            Ok(SendOutcome::Dropped),
            Ok(SendOutcome::NotFeeding),
            Ok(SendOutcome::NothingToSend),
            Err(ERROR),
        ] {
            let mut staging = staging();
            sent(&mut staging, 1);
            assert_eq!(staging.send(filled(2), |_| ending), ending);
            nothing_sendable(&mut staging);
        }
        let mut staging = staging();
        sent(&mut staging, 1);
        assert_eq!(
            staging.send(|_| None, |_| Ok(SendOutcome::Sent)),
            Ok(SendOutcome::NothingToSend)
        );
        nothing_sendable(&mut staging);
        sent(&mut staging, 1);
        let panicked = catch_unwind(AssertUnwindSafe(|| {
            let _ = staging.send(|_| panic!("make"), |_| Ok(SendOutcome::Sent));
        }));
        assert!(panicked.is_err());
        nothing_sendable(&mut staging);
    }

    #[test]
    fn a_closure_that_writes_then_panics_leaves_nothing_sendable() {
        let mut staging = staging();
        sent(&mut staging, 1);
        let panicked = catch_unwind(AssertUnwindSafe(|| {
            let _ = staging.send(
                |loan| {
                    let _written = OutputFrame::neutral(loan);
                    panic!("cover")
                },
                |_| Ok(SendOutcome::Sent),
            );
        }));
        assert!(panicked.is_err());
        nothing_sendable(&mut staging);
    }

    #[test]
    fn a_hand_off_that_panics_leaves_nothing_sendable() {
        let mut staging = staging();
        sent(&mut staging, 1);
        let panicked = catch_unwind(AssertUnwindSafe(|| {
            let _ = staging.send(filled(2), |_| panic!("hand-off"));
        }));
        assert!(panicked.is_err());
        nothing_sendable(&mut staging);
        sent(&mut staging, 3);
        let panicked = catch_unwind(AssertUnwindSafe(|| {
            let _ = staging.resend(|_| panic!("hand-off"));
        }));
        assert!(panicked.is_err());
        nothing_sendable(&mut staging);
    }

    #[test]
    fn a_resend_that_does_not_end_sent_leaves_nothing_sendable() {
        for ending in [Ok(SendOutcome::Dropped), Err(ERROR)] {
            let mut staging = staging();
            sent(&mut staging, 1);
            assert_eq!(staging.resend(|_| ending), ending);
            nothing_sendable(&mut staging);
        }
    }

    #[test]
    fn a_resend_that_ends_sent_stays_sendable() {
        let mut staging = staging();
        sent(&mut staging, 5);
        for _ in 0..3 {
            assert_eq!(
                resent(&mut staging),
                (Ok(SendOutcome::Sent), Some(bytes_of(5)))
            );
        }
    }

    #[test]
    fn forget_leaves_nothing_sendable() {
        let mut staging = staging();
        sent(&mut staging, 1);
        staging.forget();
        nothing_sendable(&mut staging);
    }

    #[test]
    fn lend_and_check_leaves_nothing_sendable() {
        let mut staging = staging();
        sent(&mut staging, 1);
        let proof = staging.lend_and_check(filled(2)).unwrap();
        assert!(proof.is_some());
        nothing_sendable(&mut staging);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVERY_SESSION: [SessionState; 6] = [
        SessionState::Owner,
        SessionState::NotOwner,
        SessionState::DriverAbsent,
        SessionState::Unknown,
        SessionState::NotStarted,
        SessionState::NotFeeding,
    ];

    #[test]
    fn every_session_state_round_trips() {
        let signals = Signals::new();
        for state in EVERY_SESSION {
            signals.set_session(state);
            assert_eq!(signals.session(), state);
        }
    }

    #[test]
    fn signals_begin_not_started_with_readers_unknown() {
        let signals = Signals::new();
        assert_eq!(signals.session(), SessionState::NotStarted);
        assert_eq!(signals.readers(), ReaderCount::Unknown);
    }

    #[test]
    fn an_unknown_session_code_decodes_as_not_feeding() {
        let signals = Signals::new();
        let written = EVERY_SESSION.map(Signals::session_code);
        for code in (0..=u8::MAX).filter(|code| !written.contains(code)) {
            signals.shared.session.store(code, Ordering::Release);
            assert_eq!(signals.session(), SessionState::NotFeeding, "code {code}");
        }
    }
}
