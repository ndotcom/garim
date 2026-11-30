// SPDX-License-Identifier: GPL-3.0-or-later
//! [`SystemUsage`], the macOS [`CameraUsageMonitor`] (ADR-0012 rule 4):
//! which video devices other than Garim Camera are in use, read through
//! Core Media I/O's "running somewhere" property.
//!
//! Every [`CameraUsageMonitor::snapshot`] reads the device list and every
//! device afresh; nothing is cached and no listener is kept, because the
//! trait is poll-only. `timrogers/litra-autotoggle` (`src/macos_camera.rs`)
//! polls every device the same way and keeps the previous state on a failed
//! read; `objective-see/OverSight` (`AVMonitor.m`) and
//! `Hammerspoon/hammerspoon` use listeners but read again in each callback.
//! Recorded in `docs/roadmap.md`, section 9, A5.3.
//!
//! Invariants: a state that could not be read is [`CameraUse::Unknown`],
//! never [`CameraUse::NotInUse`]; a device whose UID cannot be read, is
//! over the length bound or is not valid Unicode is left out, which also
//! gives no notice; Garim Camera is never reported and its
//! state never read; no UID, name or object id is logged. All FFI stays in
//! `device.rs`.

use garim_core::{Recovery, Stage, StageError};
use objc2_core_media_io::{
    kCMIODevicePropertyDeviceIsRunningSomewhere, kCMIOHardwarePropertyDevices,
    kCMIOObjectSystemObject,
};

use super::{GARIM_CAMERA_UID, device};
use crate::sealed::Sealed;
use crate::usage::{CameraUsageMonitor, CameraUse, DeviceUid, DeviceUse};

const LIST_UNREADABLE: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Retry,
};

/// The macOS [`CameraUsageMonitor`]: reads every Core Media I/O device on
/// each [`CameraUsageMonitor::snapshot`].
///
/// The system updates its device list on the main run loop, so the list
/// follows plug and unplug only while the main thread of the process that
/// owns this monitor runs its run loop; a host that runs headless without a
/// main event loop sees a stale list. The monitor never runs that loop
/// itself. Holds no Core Foundation object, so it is `Send`.
pub struct SystemUsage(Monitor<System>);

impl SystemUsage {
    /// A monitor that has read nothing yet. Never fails.
    pub fn new() -> SystemUsage {
        SystemUsage(Monitor::new(System))
    }
}

impl Default for SystemUsage {
    fn default() -> SystemUsage {
        SystemUsage::new()
    }
}

impl Sealed for SystemUsage {}

impl CameraUsageMonitor for SystemUsage {
    /// As the trait says; every call is a fresh read of every device.
    fn snapshot(&mut self) -> Result<&[DeviceUse], StageError> {
        self.0.snapshot()
    }

    fn set_held(&mut self, held: Option<&DeviceUid>) {
        self.0.held = held.cloned();
    }
}

/// What the monitor reads from the system: [`System`], or a script in tests.
trait Reads {
    /// The listed device ids, or the status of the failed read.
    fn devices(&mut self) -> Result<Vec<u32>, i32>;
    fn uid(&mut self, device: u32) -> Option<String>;
    fn alive(&mut self, device: u32) -> bool;
    /// The 4-byte value, `None` when the read failed or was not 4 bytes.
    fn running_somewhere(&mut self, device: u32) -> Option<u32>;
}

/// The real reads. Only the hands-on rows check them: no automated test can
/// tell a wrong selector from a right one.
struct System;

impl Reads for System {
    fn devices(&mut self) -> Result<Vec<u32>, i32> {
        device::read_ids(kCMIOObjectSystemObject, kCMIOHardwarePropertyDevices)
    }

    fn uid(&mut self, device: u32) -> Option<String> {
        device::read_uid(device)
    }

    fn alive(&mut self, device: u32) -> bool {
        device::is_alive(device)
    }

    fn running_somewhere(&mut self, device: u32) -> Option<u32> {
        device::read_u32(device, kCMIODevicePropertyDeviceIsRunningSomewhere)
    }
}

struct Monitor<R> {
    reads: R,
    /// Garim Camera's UID, compared ignoring ASCII case as `find_device` does.
    own: &'static str,
    held: Option<DeviceUid>,
    /// Cleared and refilled on every call; its capacity is reused. The UID
    /// strings are allocated per device per poll, which is acceptable on the
    /// control thread, off the frame path.
    uses: Vec<DeviceUse>,
}

impl<R: Reads> Monitor<R> {
    fn new(reads: R) -> Monitor<R> {
        Monitor {
            reads,
            own: GARIM_CAMERA_UID,
            held: None,
            uses: Vec::new(),
        }
    }

    fn snapshot(&mut self) -> Result<&[DeviceUse], StageError> {
        self.uses.clear();
        let devices = self.reads.devices().map_err(|status| {
            tracing::warn!(status, "the Core Media I/O device list could not be read");
            LIST_UNREADABLE
        })?;
        for device in devices {
            // A device whose UID cannot be read cannot be named to the app,
            // and one that vanished mid-read looks the same: left out.
            let Some(uid) = self.reads.uid(device) else {
                continue;
            };
            if uid.eq_ignore_ascii_case(self.own) {
                continue;
            }
            let state = self.state_of(device, &uid);
            self.uses.push(DeviceUse {
                id: DeviceUid(uid),
                state,
            });
        }
        Ok(&self.uses)
    }

    fn state_of(&mut self, device: u32, uid: &str) -> CameraUse {
        // Held comes first, even before the alive check: the trait says the
        // held device reads `InUseByGarim`. The host's own use hides
        // everyone else's, so the held device is not read. The capture
        // side's id equals the Core Media I/O UID for a built-in camera and
        // one USB webcam (spike S3); other kinds are a hands-on check.
        if self
            .held
            .as_ref()
            .is_some_and(|held| held.0.eq_ignore_ascii_case(uid))
        {
            return CameraUse::InUseByGarim;
        }
        if !self.reads.alive(device) {
            return CameraUse::Unknown;
        }
        // Any non-zero value is in use, as `is-camera-on` and
        // `scripts/camera_in_use.swift` treat it. OverSight reports the
        // value sometimes staying "on" on Apple Silicon; that is a hands-on
        // check, not handled here.
        match self.reads.running_somewhere(device) {
            Some(0) => CameraUse::NotInUse,
            Some(_) => CameraUse::InUse,
            None => CameraUse::Unknown,
        }
    }

    #[cfg(test)]
    fn stored(&self) -> &[DeviceUse] {
        &self.uses
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use objc2_core_foundation::{CFRetained, CFString, CFType};
    use proptest::prelude::*;

    use super::super::device::uid_from;
    use super::*;

    const CAMERA: &str = "camera-a";
    const OTHER: &str = "camera-b";

    /// A scripted system. Devices are alive unless listed in `dead`; the
    /// "running somewhere" reads are counted per device.
    struct Script {
        list: Result<Vec<u32>, i32>,
        uids: HashMap<u32, &'static str>,
        dead: Vec<u32>,
        running: HashMap<u32, Option<u32>>,
        running_reads: HashMap<u32, usize>,
    }

    impl Default for Script {
        fn default() -> Script {
            Script {
                list: Ok(Vec::new()),
                uids: HashMap::new(),
                dead: Vec::new(),
                running: HashMap::new(),
                running_reads: HashMap::new(),
            }
        }
    }

    impl Script {
        fn device(&mut self, id: u32, uid: &'static str, running: Option<u32>) {
            if let Ok(list) = &mut self.list {
                list.push(id);
            }
            self.uids.insert(id, uid);
            self.running.insert(id, running);
        }

        fn reads_of(&self, id: u32) -> usize {
            self.running_reads.get(&id).copied().unwrap_or(0)
        }
    }

    impl Reads for Script {
        fn devices(&mut self) -> Result<Vec<u32>, i32> {
            self.list.clone()
        }

        fn uid(&mut self, device: u32) -> Option<String> {
            self.uids.get(&device).map(|uid| (*uid).to_owned())
        }

        fn alive(&mut self, device: u32) -> bool {
            !self.dead.contains(&device)
        }

        fn running_somewhere(&mut self, device: u32) -> Option<u32> {
            *self.running_reads.entry(device).or_default() += 1;
            self.running.get(&device).copied().flatten()
        }
    }

    fn monitor(script: Script) -> Monitor<Script> {
        Monitor::new(script)
    }

    fn states(monitor: &mut Monitor<Script>) -> Vec<(String, CameraUse)> {
        let uses = monitor.snapshot().expect("the list is readable");
        uses.iter().map(|u| (u.id.0.clone(), u.state)).collect()
    }

    fn uid(id: &str) -> DeviceUid {
        DeviceUid(id.to_owned())
    }

    #[test]
    fn an_unreadable_camera_state_is_unknown() {
        // `None` stands for both a failed read and a read of the wrong size.
        let mut script = Script::default();
        script.device(1, CAMERA, None);
        let mut monitor = monitor(script);
        assert_eq!(
            states(&mut monitor),
            vec![(CAMERA.to_owned(), CameraUse::Unknown)]
        );
    }

    #[test]
    fn a_running_device_is_in_use_and_an_idle_one_is_not() {
        let mut script = Script::default();
        script.device(1, "idle", Some(0));
        script.device(2, "one", Some(1));
        script.device(3, "seven", Some(7));
        let mut monitor = monitor(script);
        assert_eq!(
            states(&mut monitor),
            vec![
                ("idle".to_owned(), CameraUse::NotInUse),
                ("one".to_owned(), CameraUse::InUse),
                ("seven".to_owned(), CameraUse::InUse),
            ]
        );
    }

    #[test]
    fn garim_camera_is_never_watched() {
        let lower: &'static str = GARIM_CAMERA_UID.to_ascii_lowercase().leak();
        let mut script = Script::default();
        script.device(1, GARIM_CAMERA_UID, Some(1));
        script.device(2, lower, Some(1));
        script.device(3, CAMERA, Some(0));
        let mut monitor = monitor(script);
        assert_eq!(
            states(&mut monitor),
            vec![(CAMERA.to_owned(), CameraUse::NotInUse)]
        );
        assert_eq!(monitor.reads.reads_of(1), 0);
        assert_eq!(monitor.reads.reads_of(2), 0);
    }

    #[test]
    fn the_held_device_is_in_use_by_garim_and_is_not_read() {
        let mut script = Script::default();
        script.device(1, CAMERA, Some(1));
        script.device(2, OTHER, Some(0));
        let mut monitor = monitor(script);
        monitor.held = Some(uid(CAMERA));
        assert_eq!(
            states(&mut monitor),
            vec![
                (CAMERA.to_owned(), CameraUse::InUseByGarim),
                (OTHER.to_owned(), CameraUse::NotInUse),
            ]
        );
        assert_eq!(monitor.reads.reads_of(1), 0);
    }

    #[test]
    fn the_held_device_is_matched_regardless_of_case() {
        let mut script = Script::default();
        script.device(1, CAMERA, Some(1));
        let mut monitor = monitor(script);
        monitor.held = Some(uid(&CAMERA.to_ascii_uppercase()));
        assert_eq!(
            states(&mut monitor),
            vec![(CAMERA.to_owned(), CameraUse::InUseByGarim)]
        );
    }

    #[test]
    fn a_held_dead_device_is_in_use_by_garim() {
        let mut script = Script::default();
        script.device(1, CAMERA, Some(1));
        script.dead.push(1);
        let mut monitor = monitor(script);
        monitor.held = Some(uid(CAMERA));
        assert_eq!(
            states(&mut monitor),
            vec![(CAMERA.to_owned(), CameraUse::InUseByGarim)]
        );
    }

    proptest! {
        #[test]
        // Small values are drawn often: a wrong mapping is most likely there.
        fn every_non_zero_value_is_in_use_and_zero_is_not(
            value in prop_oneof![0..=16_u32, any::<u32>()]
        ) {
            let mut script = Script::default();
            script.device(1, CAMERA, Some(value));
            script.device(2, OTHER, Some(0));
            let mut monitor = monitor(script);
            let expected = if value == 0 { CameraUse::NotInUse } else { CameraUse::InUse };
            prop_assert_eq!(
                states(&mut monitor),
                vec![(CAMERA.to_owned(), expected), (OTHER.to_owned(), CameraUse::NotInUse)]
            );
        }
    }

    fn cf_string(text: &str) -> Option<CFRetained<CFType>> {
        Some(CFRetained::<CFType>::from(CFString::from_str(text)))
    }

    #[test]
    fn a_long_or_non_bmp_uid_is_read_whole() {
        let long = "a".repeat(200);
        assert!(
            uid_from(cf_string(&long)) == Some(long),
            "a long UID was cut"
        );
        let wide = "camera-\u{1F600}-uid";
        assert!(
            uid_from(cf_string(wide)).as_deref() == Some(wide),
            "a non-BMP UID was changed"
        );
    }

    #[test]
    fn a_uid_over_1024_units_is_left_out() {
        let at_bound = "a".repeat(1024);
        assert!(
            uid_from(cf_string(&at_bound)) == Some(at_bound),
            "a UID at the bound was refused"
        );
        assert!(
            uid_from(cf_string(&"a".repeat(1025))).is_none(),
            "a UID over the bound was read"
        );
    }

    #[test]
    fn a_uid_with_a_lone_surrogate_is_left_out() {
        let units: [u16; 3] = [0x61, 0xD800, 0x62];
        // SAFETY: `units` is a live array of the 3 UTF-16 units passed;
        // the default allocator is requested with `None`.
        let string = unsafe { CFString::with_characters(None, units.as_ptr(), 3) };
        let value = string.map(CFRetained::<CFType>::from);
        assert!(value.is_some(), "the string could not be built");
        assert!(uid_from(value).is_none(), "a lone surrogate was read");
    }

    #[test]
    fn usage_is_reread_after_the_host_releases_its_camera() {
        let mut script = Script::default();
        script.device(1, CAMERA, Some(1));
        let mut monitor = monitor(script);
        monitor.held = Some(uid(CAMERA));
        assert_eq!(states(&mut monitor)[0].1, CameraUse::InUseByGarim);
        monitor.held = None;
        assert_eq!(states(&mut monitor)[0].1, CameraUse::InUse);
    }

    #[test]
    fn a_device_list_change_rereads_every_device() {
        let mut script = Script::default();
        script.device(1, CAMERA, Some(0));
        script.device(2, OTHER, Some(0));
        let mut monitor = monitor(script);
        assert_eq!(states(&mut monitor).len(), 2);
        monitor.reads.list = Ok(vec![1, 3]);
        monitor.reads.uids.insert(3, "added");
        monitor.reads.running.insert(1, Some(1));
        monitor.reads.running.insert(3, Some(0));
        assert_eq!(
            states(&mut monitor),
            vec![
                (CAMERA.to_owned(), CameraUse::InUse),
                ("added".to_owned(), CameraUse::NotInUse),
            ]
        );
    }

    #[test]
    fn a_device_without_a_uid_is_left_out() {
        let mut script = Script::default();
        script.device(1, CAMERA, Some(0));
        script.uids.remove(&1);
        script.device(2, OTHER, Some(0));
        let mut monitor = monitor(script);
        assert_eq!(
            states(&mut monitor),
            vec![(OTHER.to_owned(), CameraUse::NotInUse)]
        );
    }

    #[test]
    fn a_device_whose_uid_fails_is_never_read_for_its_state() {
        let mut script = Script::default();
        script.device(1, CAMERA, Some(1));
        script.uids.remove(&1);
        let mut monitor = monitor(script);
        assert!(states(&mut monitor).is_empty());
        assert_eq!(monitor.reads.reads_of(1), 0);
    }

    #[test]
    fn duplicate_uids_are_both_reported_in_list_order() {
        let mut script = Script::default();
        script.device(1, CAMERA, Some(1));
        script.device(2, CAMERA, Some(0));
        let mut monitor = monitor(script);
        assert_eq!(
            states(&mut monitor),
            vec![
                (CAMERA.to_owned(), CameraUse::InUse),
                (CAMERA.to_owned(), CameraUse::NotInUse),
            ]
        );
    }

    #[test]
    fn a_dead_device_is_unknown_and_its_state_is_not_read() {
        let mut script = Script::default();
        script.device(1, CAMERA, Some(0));
        script.dead.push(1);
        let mut monitor = monitor(script);
        assert_eq!(
            states(&mut monitor),
            vec![(CAMERA.to_owned(), CameraUse::Unknown)]
        );
        assert_eq!(monitor.reads.reads_of(1), 0);
    }

    #[test]
    fn an_unreadable_device_list_is_an_error_and_serves_nothing_old() {
        let mut script = Script::default();
        script.device(1, CAMERA, Some(1));
        let mut monitor = monitor(script);
        assert_eq!(states(&mut monitor).len(), 1);

        monitor.reads.list = Err(-1);
        assert_eq!(
            monitor.snapshot(),
            Err(StageError {
                stage: Stage::Output,
                recovery: Recovery::Retry,
            })
        );
        assert!(monitor.stored().is_empty());

        monitor.reads.list = Ok(vec![2]);
        monitor.reads.uids.insert(2, OTHER);
        monitor.reads.running.insert(2, Some(0));
        assert_eq!(
            states(&mut monitor),
            vec![(OTHER.to_owned(), CameraUse::NotInUse)]
        );
    }

    /// Proves only that the calls work on this machine (which need not have
    /// Garim Camera installed): reads properties, opens no camera, and
    /// asserts with fixed messages so no device data is printed.
    #[test]
    fn the_real_system_can_be_read() {
        let mut usage = SystemUsage::new();
        let result = usage.snapshot();
        assert!(result.is_ok(), "the device list could not be read");
        let uses = result.unwrap_or_default();
        assert!(
            !uses
                .iter()
                .any(|u| u.id.0.eq_ignore_ascii_case(GARIM_CAMERA_UID)),
            "Garim Camera was reported"
        );
    }

    #[test]
    fn system_usage_is_send() {
        fn send<T: Send>() {}
        send::<SystemUsage>();
    }
}
