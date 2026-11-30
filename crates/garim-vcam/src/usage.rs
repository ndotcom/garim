// SPDX-License-Identifier: GPL-3.0-or-later
//! The [`CameraUsageMonitor`] trait (ADR-0012 rule 4): which other cameras
//! are in use, so the app can tell the user when a program reads a physical
//! camera directly instead of Garim Camera.
//!
//! Invariant: a state that could not be read is [`CameraUse::Unknown`],
//! never [`CameraUse::NotInUse`], and an unknown state gives no notice.

use garim_core::StageError;

use crate::sealed::Sealed;

/// Watches whether the system's video devices, other than Garim Camera
/// itself, are in use.
///
/// Owned and polled by the app's control thread; a platform monitor may
/// cache between polls. No `Send` bound, for the reason
/// [`crate::VirtualCamera`] gives. Sealed.
pub trait CameraUsageMonitor: Sealed {
    /// Every video device except Garim Camera, with its state. The device
    /// named in [`CameraUsageMonitor::set_held`] reads
    /// [`CameraUse::InUseByGarim`]. After any change of the held device the
    /// next call reflects a fresh read of every device.
    ///
    /// Fails with `StageError { stage: Output, recovery: Retry }` only when
    /// the device list itself cannot be read; the app then shows no notice.
    /// Nothing read before the error is served again: the cache is emptied
    /// and the next successful call reads every device afresh. The slice is
    /// the monitor's own storage, reused between calls.
    fn snapshot(&mut self) -> Result<&[DeviceUse], StageError>;

    /// The physical camera the host now holds, or `None` when it released
    /// it. The host calls it on every open and release; a release makes the
    /// next [`CameraUsageMonitor::snapshot`] read every device again, since
    /// the host's own use may have hidden another program's.
    fn set_held(&mut self, held: Option<&DeviceUid>);
}

/// A video device's unique identifier: the same string as the capture
/// side's device id (on macOS the AVFoundation unique id, which equals the
/// Core Media I/O one), which the host converts into this type.
///
/// `Debug` prints `DeviceUid(..)` and no part of the id, so a `?value` in a
/// log line never writes a device UID.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct DeviceUid(pub String);

impl std::fmt::Debug for DeviceUid {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("DeviceUid(..)")
    }
}

/// One device and its state in a [`CameraUsageMonitor::snapshot`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DeviceUse {
    /// The device.
    pub id: DeviceUid,
    /// Whether it is in use.
    pub state: CameraUse,
}

/// Whether a video device is in use.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CameraUse {
    /// Some program other than Garim's host reads it.
    InUse,
    /// Nothing reads it.
    NotInUse,
    /// The host holds it, so its "in use" says nothing about other programs.
    InUseByGarim,
    /// Its state could not be read; no notice is given.
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_uid_debug_prints_no_part_of_the_id() {
        let uses = DeviceUse {
            id: DeviceUid("uid-sentinel".to_owned()),
            state: CameraUse::InUse,
        };
        let printed = format!("{uses:?}");
        assert!(!printed.contains("sentinel"), "the id was printed");
        assert!(printed.contains("InUse"), "the state was not printed");
    }
}
