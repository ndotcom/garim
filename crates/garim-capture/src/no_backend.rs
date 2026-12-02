// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture backend of a system that has none yet: every call fails with
//! `Fatal`, which the pipeline turns into the neutral frame and a message
//! to the user (ADR-0016: until a system's backend lands, opening a camera
//! there is an error).

use std::convert::Infallible;

use garim_core::{CaptureErrorKind, CaptureTime, Recovery, Stage, StageError};

use crate::capture::{Capture, CaptureRequest, Device, DeviceFormat, DeviceId, Diagnostics};
use crate::handoff::FrameReceiver;

/// What every [`NoBackend`] call returns: a capture failure nothing but a
/// new build can mend.
const NO_BACKEND: StageError = StageError {
    stage: Stage::Capture(CaptureErrorKind::Other),
    recovery: Recovery::Fatal,
};

/// A [`Capture`] for a system without a backend. Lists nothing and opens
/// nothing: every method fails with `Stage::Capture(Other)` and
/// `Recovery::Fatal`.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoBackend;

impl Capture for NoBackend {
    /// Never made.
    type Camera = Infallible;

    fn devices(&self) -> Result<Vec<Device>, StageError> {
        Err(NO_BACKEND)
    }

    fn formats(&self, _: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
        Err(NO_BACKEND)
    }

    fn open(
        &self,
        _: &DeviceId,
        _: CaptureRequest,
    ) -> Result<(Infallible, Vec<FrameReceiver>), StageError> {
        Err(NO_BACKEND)
    }
}

/// Now, on this system's capture clock: always zero, since no frame is
/// stamped on a system without a backend. Never fails, never allocates.
pub fn capture_now() -> CaptureTime {
    CaptureTime::from_duration(std::time::Duration::ZERO)
}

/// What a camera has seen: always `None`, since no camera is ever made.
pub fn camera_diagnostics(camera: &Infallible) -> Option<Diagnostics> {
    match *camera {}
}

/// Sleeps in slices of 250 ms until `done` returns `true` between two
/// slices: this system's backend needs no run loop on the main thread.
/// Never fails.
pub fn serve_main_thread_until(mut done: impl FnMut() -> bool) {
    while !done() {
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    use std::num::{NonZeroU8, NonZeroU32};

    use garim_core::FrameSize;

    use super::*;
    use crate::capture::WhenGone;

    #[test]
    fn opening_a_camera_without_a_backend_is_fatal() {
        let request = CaptureRequest {
            output_size: FrameSize::new(1280, 720).unwrap(),
            fps: NonZeroU32::new(30).unwrap(),
            consumers: NonZeroU8::MIN,
            when_gone: WhenGone::OpenDefault,
        };
        let id = DeviceId(String::from("any"));
        assert_eq!(NoBackend.devices(), Err(NO_BACKEND));
        assert_eq!(NoBackend.formats(&id), Err(NO_BACKEND));
        assert_eq!(NoBackend.open(&id, request).err(), Some(NO_BACKEND));
        assert_eq!(NO_BACKEND.recovery, Recovery::Fatal);
    }
}
