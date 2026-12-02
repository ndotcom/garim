// SPDX-License-Identifier: GPL-3.0-or-later
//! The [`VirtualCamera`] trait, what a send reports, the reader and session
//! signals, and the private staging buffer every transport composes into.
//!
//! Invariant: the staging bytes leave [`Staging`] only as the bytes of a
//! [`Published`] proof that was made from them; no other method reads them,
//! so a transport in a sibling module cannot send them after a dropped proof,
//! on [`SendOutcome::NothingToSend`], or after a panic left a cover's
//! intermediate pixels in them.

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
    /// as is") up to its own freshness limit, then its own placeholder.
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
/// [`Staging::lend_and_check`]; it has no other method and no `Deref`.
pub(crate) struct Staging {
    buffer: FrameBuffer,
}

impl Staging {
    /// Fails as [`FrameBuffer::new`] does; each transport's constructor maps
    /// the error.
    pub(crate) fn new(size: FrameSize) -> Result<Staging, FrameError> {
        Ok(Staging {
            buffer: FrameBuffer::new(PixelFormat::Bgra8, size)?,
        })
    }

    /// Steps 1 to 4 of [`VirtualCamera::send_with`], shared by every
    /// transport: lends the whole buffer, runs `make` once, and returns its
    /// proof only if it was made from that buffer. The `for<'a>` bound keeps
    /// the proof inside `make`, as `std::thread::scope` keeps its scope.
    pub(crate) fn lend_and_check<F>(&mut self, make: F) -> Result<Option<Published<'_>>, StageError>
    where
        F: for<'a> FnOnce(OutputLoan<'a>) -> Option<Published<'a>>,
    {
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
