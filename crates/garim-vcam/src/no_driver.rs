// SPDX-License-Identifier: GPL-3.0-or-later
//! The transport of a system that has no driver transport (ADR-0023).
//!
//! Invariant: nothing leaves the process. It lends its staging buffer so
//! the host composes each frame (the preview is made from it) and hands
//! nothing to anyone; it has no hand-off at all.

use garim_core::{FrameSize, OutputLoan, Published, Recovery, Stage, StageError};

use crate::camera::{ReaderCount, SendOutcome, SessionState, Signals, Staging, VirtualCamera};
use crate::sealed::Sealed;

/// No driver can be fed: there is none.
const NO_DRIVER: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::WaitForDevice,
};

/// A [`VirtualCamera`] with no driver behind it: every send composes and
/// answers [`SendOutcome::NotFeeding`]; [`VirtualCamera::start`] always
/// fails with `WaitForDevice`; the signals say `DriverAbsent` and no
/// reader, since no reader of a driver that does not exist can be.
pub struct NoDriver {
    staging: Staging,
    signals: Signals,
}

impl NoDriver {
    /// A transport with a BGRA staging buffer of `size`. Fails with stage
    /// `Output`, `Fatal`, when the buffer cannot be allocated.
    pub fn new(size: FrameSize) -> Result<NoDriver, StageError> {
        let staging = Staging::new(size).map_err(|_| StageError {
            stage: Stage::Output,
            recovery: Recovery::Fatal,
        })?;
        let signals = Signals::new();
        signals.set_session(SessionState::DriverAbsent);
        signals.set_readers(ReaderCount::Known(0));
        Ok(NoDriver { staging, signals })
    }
}

impl Sealed for NoDriver {}

impl VirtualCamera for NoDriver {
    /// Runs `make` once through the same check as every transport; a proof
    /// from other memory is `Err(Output, Fatal)`, no proof is
    /// `NothingToSend`, anything else `NotFeeding`.
    fn send_with<F>(&mut self, make: F) -> Result<SendOutcome, StageError>
    where
        F: for<'a> FnOnce(OutputLoan<'a>) -> Option<Published<'a>>,
    {
        match self.staging.lend_and_check(make)? {
            None => Ok(SendOutcome::NothingToSend),
            Some(_) => Ok(SendOutcome::NotFeeding),
        }
    }

    /// Always `Ok(NothingToSend)`: no send ever ends `Sent`.
    fn resend(&mut self) -> Result<SendOutcome, StageError> {
        Ok(SendOutcome::NothingToSend)
    }

    /// Always `Err(Output, WaitForDevice)`, at the cost of a constant: the
    /// caller's try on each pass costs nothing here.
    fn start(&mut self) -> Result<(), StageError> {
        Err(NO_DRIVER)
    }

    /// Nothing to stop; the signals keep `DriverAbsent` and no reader.
    fn stop(&mut self) {}

    fn signals(&self) -> Signals {
        self.signals.clone()
    }
}

/// This system's transport for frames of `size`: [`NoDriver::new`], which
/// fails as it does.
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn system_camera(size: FrameSize) -> Result<NoDriver, StageError> {
    NoDriver::new(size)
}

#[cfg(test)]
mod tests {
    use garim_core::{FrameBuffer, OutputFrame, PixelFormat};

    use super::*;
    use crate::camera::Written;

    fn camera() -> NoDriver {
        NoDriver::new(FrameSize::new(6, 4).unwrap()).unwrap()
    }

    #[test]
    fn no_driver_runs_make_once_and_feeds_nothing() {
        let mut camera = camera();
        camera.start().unwrap_err();
        let mut calls = 0;
        let outcome = camera.send_with(|loan| {
            calls += 1;
            let id = loan.id();
            OutputFrame::neutral(loan).publish(id).ok()
        });
        assert_eq!(outcome, Ok(SendOutcome::NotFeeding));
        assert_eq!(calls, 1);
        assert_eq!(camera.send_with(|_| None), Ok(SendOutcome::NothingToSend));
    }

    #[test]
    fn no_driver_refuses_a_proof_from_other_memory() {
        let mut camera = camera();
        let other: &'static mut FrameBuffer = Box::leak(Box::new(
            FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(6, 4).unwrap()).unwrap(),
        ));
        let outcome = camera.send_with(move |_| {
            let foreign = OutputLoan::new(other.frame_mut());
            let id = foreign.id();
            OutputFrame::neutral(foreign).publish(id).ok()
        });
        assert_eq!(
            outcome,
            Err(StageError {
                stage: Stage::Output,
                recovery: Recovery::Fatal,
            })
        );
    }

    #[test]
    fn no_driver_says_driver_absent_and_zero_readers() {
        let mut camera = camera();
        let signals = camera.signals();
        assert_eq!(
            signals.take_written(),
            [
                Written::Session(SessionState::DriverAbsent),
                Written::Readers(ReaderCount::Known(0)),
            ]
        );
        for _ in 0..2 {
            assert_eq!(signals.session(), SessionState::DriverAbsent);
            assert_eq!(signals.readers(), ReaderCount::Known(0));
            let _ = camera.start();
            camera.stop();
        }
        // Neither start nor stop writes anything.
        assert_eq!(signals.take_written(), []);
    }

    #[test]
    fn no_driver_never_resends() {
        let mut camera = camera();
        let _ = camera.start();
        let outcome = camera.send_with(|loan| {
            let id = loan.id();
            OutputFrame::neutral(loan).publish(id).ok()
        });
        assert_eq!(outcome, Ok(SendOutcome::NotFeeding));
        assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    }

    #[test]
    fn no_driver_start_waits_for_a_device() {
        let mut camera = camera();
        for _ in 0..3 {
            assert_eq!(camera.start(), Err(NO_DRIVER));
        }
    }
}
