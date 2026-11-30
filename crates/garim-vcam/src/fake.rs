// SPDX-License-Identifier: GPL-3.0-or-later
//! Scriptable fakes of [`VirtualCamera`] and [`CameraUsageMonitor`] for
//! tests, behind the `fake` feature, which only `[dev-dependencies]` enable.
//!
//! [`FakeCamera`] runs the same [`Staging::lend_and_check`] as the real
//! transports, so tests of the send convention exercise the shared check,
//! not a copy of it. The fakes allocate freely; they are never on the frame
//! path of a shipped build.

use std::sync::{Arc, Mutex, PoisonError};

use garim_core::{FrameError, FrameSize, OutputLoan, Published, StageError};

#[doc(hidden)]
pub use crate::copy::copy_rows;

use crate::camera::{ReaderCount, SendOutcome, SessionState, Signals, Staging, VirtualCamera};
use crate::sealed::Sealed;
use crate::usage::{CameraUsageMonitor, CameraUse, DeviceUid, DeviceUse};

/// A [`VirtualCamera`] whose "driver" records every byte string handed to
/// it, with scripted failures, room and signals.
pub struct FakeCamera {
    staging: Staging,
    feeding: bool,
    room: bool,
    fail_send: Option<StageError>,
    fail_start: Option<StageError>,
    sent: Vec<Vec<u8>>,
    last: Arc<Mutex<Vec<u8>>>,
    signals: Signals,
}

impl FakeCamera {
    /// A stopped camera with room, whose staging buffer has `size`. Fails as
    /// [`garim_core::FrameBuffer::new`] does.
    pub fn new(size: FrameSize) -> Result<FakeCamera, FrameError> {
        Ok(FakeCamera {
            staging: Staging::new(size)?,
            feeding: false,
            room: true,
            fail_send: None,
            fail_start: None,
            sent: Vec::new(),
            last: Arc::new(Mutex::new(Vec::new())),
            signals: Signals::new(),
        })
    }

    /// Every byte string handed to the driver, oldest first.
    pub fn sent(&self) -> &[Vec<u8>] {
        &self.sent
    }

    /// A handle on what the driver shows: a copy of the last bytes sent,
    /// as the macOS extension keeps its last frame.
    pub fn reader(&self) -> FakeReader {
        FakeReader {
            last: Arc::clone(&self.last),
        }
    }

    /// Makes the next hand-off fail with `error`, after the proof was
    /// checked; nothing is sent.
    pub fn fail_next_send(&mut self, error: StageError) {
        self.fail_send = Some(error);
    }

    /// Makes the next [`VirtualCamera::start`] fail with `error`.
    pub fn fail_next_start(&mut self, error: StageError) {
        self.fail_start = Some(error);
    }

    /// Scripts the reader count the signals report.
    pub fn set_readers(&self, readers: ReaderCount) {
        self.signals.set_readers(readers);
    }

    /// Scripts the session state the signals report.
    pub fn set_session(&self, state: SessionState) {
        self.signals.set_session(state);
    }

    /// While `false`, every send that would hand off returns
    /// [`SendOutcome::Dropped`], as a full driver queue does.
    pub fn set_room(&mut self, room: bool) {
        self.room = room;
    }

    /// Whether the camera was started and not stopped since.
    pub fn is_feeding(&self) -> bool {
        self.feeding
    }
}

impl Sealed for FakeCamera {}

impl VirtualCamera for FakeCamera {
    fn send_with<F>(&mut self, make: F) -> Result<SendOutcome, StageError>
    where
        F: for<'a> FnOnce(OutputLoan<'a>) -> Option<Published<'a>>,
    {
        // Borrows only the `staging` field, so the hand-off below can use
        // the others while the proof lives.
        let Some(published) = self.staging.lend_and_check(make)? else {
            return Ok(SendOutcome::NothingToSend);
        };
        if !self.feeding {
            return Ok(SendOutcome::NotFeeding);
        }
        if !self.room {
            return Ok(SendOutcome::Dropped);
        }
        if let Some(error) = self.fail_send.take() {
            return Err(error);
        }
        let bytes = published.bytes();
        let mut shown = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        shown.clear();
        shown.extend_from_slice(bytes);
        self.sent.push(bytes.to_vec());
        Ok(SendOutcome::Sent)
    }

    fn start(&mut self) -> Result<(), StageError> {
        if let Some(error) = self.fail_start.take() {
            return Err(error);
        }
        self.feeding = true;
        Ok(())
    }

    fn stop(&mut self) {
        self.feeding = false;
        // `SessionState::Unknown` covers a stopped transport.
        self.signals.set_session(SessionState::Unknown);
        self.signals.set_readers(ReaderCount::Unknown);
    }

    fn signals(&self) -> Signals {
        self.signals.clone()
    }
}

impl Drop for FakeCamera {
    fn drop(&mut self) {
        self.stop();
    }
}

/// What a [`FakeCamera`]'s driver shows; cloneable and readable from any
/// thread, also while the camera is inside `send_with`.
#[derive(Clone)]
pub struct FakeReader {
    last: Arc<Mutex<Vec<u8>>>,
}

impl FakeReader {
    /// A copy of the last bytes sent; empty before the first send.
    pub fn snapshot(&self) -> Vec<u8> {
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// A device's state as the fake "system" reports it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScriptedUse {
    /// Some program runs it.
    Running,
    /// Nothing runs it.
    NotRunning,
    /// Its state cannot be read.
    Unreadable,
}

/// A [`CameraUsageMonitor`] over a scripted device list. Changes made with
/// [`FakeUsageMonitor::set_device`] or [`FakeUsageMonitor::remove`] reach
/// the next snapshot, as a listener callback would deliver them; a change
/// made with [`FakeUsageMonitor::change_silently`] does not until something
/// makes the monitor read every device again.
pub struct FakeUsageMonitor {
    own: DeviceUid,
    system: Vec<(DeviceUid, ScriptedUse)>,
    cache: Vec<DeviceUse>,
    held: Option<DeviceUid>,
    stale: bool,
    list_fails: bool,
    reads: usize,
}

impl FakeUsageMonitor {
    /// A monitor with no devices that never reports `own`, Garim Camera's
    /// identifier.
    pub fn new(own: DeviceUid) -> FakeUsageMonitor {
        FakeUsageMonitor {
            own,
            system: Vec::new(),
            cache: Vec::new(),
            held: None,
            stale: true,
            list_fails: false,
            reads: 0,
        }
    }

    /// Adds `id` or changes its state, and delivers the change.
    pub fn set_device(&mut self, id: DeviceUid, state: ScriptedUse) {
        self.change_silently(id, state);
        self.stale = true;
    }

    /// Adds `id` or changes its state without delivering it: a missed
    /// callback.
    pub fn change_silently(&mut self, id: DeviceUid, state: ScriptedUse) {
        match self.system.iter_mut().find(|(known, _)| *known == id) {
            Some(entry) => entry.1 = state,
            None => self.system.push((id, state)),
        }
    }

    /// Removes `id` and delivers the change.
    pub fn remove(&mut self, id: &DeviceUid) {
        self.system.retain(|(known, _)| known != id);
        self.stale = true;
    }

    /// While `true`, the device list cannot be read.
    pub fn fail_list(&mut self, fails: bool) {
        self.list_fails = fails;
    }

    /// How many times every device was read.
    pub fn reads(&self) -> usize {
        self.reads
    }

    fn read_every_device(&mut self) {
        self.reads += 1;
        self.cache.clear();
        for (id, scripted) in &self.system {
            if *id == self.own {
                continue;
            }
            let state = if self.held.as_ref() == Some(id) {
                CameraUse::InUseByGarim
            } else {
                match scripted {
                    ScriptedUse::Running => CameraUse::InUse,
                    ScriptedUse::NotRunning => CameraUse::NotInUse,
                    ScriptedUse::Unreadable => CameraUse::Unknown,
                }
            };
            self.cache.push(DeviceUse {
                id: id.clone(),
                state,
            });
        }
        self.stale = false;
    }
}

/// The device list could not be read.
const LIST_UNREADABLE: StageError = StageError {
    stage: garim_core::Stage::Output,
    recovery: garim_core::Recovery::Retry,
};

impl Sealed for FakeUsageMonitor {}

impl CameraUsageMonitor for FakeUsageMonitor {
    fn snapshot(&mut self) -> Result<&[DeviceUse], StageError> {
        if self.list_fails {
            self.cache.clear();
            self.stale = true;
            return Err(LIST_UNREADABLE);
        }
        if self.stale {
            self.read_every_device();
        }
        Ok(&self.cache)
    }

    fn set_held(&mut self, held: Option<&DeviceUid>) {
        self.held = held.cloned();
        self.stale = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> FakeCamera {
        FakeCamera::new(FrameSize::new(6, 4).unwrap()).unwrap()
    }

    fn uid(name: &str) -> DeviceUid {
        DeviceUid(name.to_owned())
    }

    const ERROR: StageError = StageError {
        stage: garim_core::Stage::Output,
        recovery: garim_core::Recovery::Restart,
    };

    #[test]
    fn signals_start_unknown() {
        let signals = camera().signals();
        assert_eq!(signals.readers(), ReaderCount::Unknown);
        assert_eq!(signals.session(), SessionState::Unknown);
    }

    #[test]
    fn fake_reader_count_change_is_delivered_latest_wins() {
        let camera = camera();
        let signals = camera.signals();
        camera.set_readers(ReaderCount::Known(1));
        camera.set_readers(ReaderCount::Known(0));
        camera.set_readers(ReaderCount::Known(3));
        assert_eq!(signals.readers(), ReaderCount::Known(3));
    }

    #[test]
    fn an_unknown_reader_count_stays_unknown() {
        let camera = camera();
        camera.set_readers(ReaderCount::Known(2));
        camera.set_readers(ReaderCount::Unknown);
        assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
        camera.set_readers(ReaderCount::Known(u32::MAX));
        assert_eq!(camera.signals().readers(), ReaderCount::Known(u32::MAX));
    }

    #[test]
    fn session_follows_scripted_transitions() {
        let camera = camera();
        let signals = camera.signals();
        for state in [
            SessionState::Owner,
            SessionState::NotOwner,
            SessionState::DriverAbsent,
            SessionState::Owner,
            SessionState::Unknown,
        ] {
            camera.set_session(state);
            assert_eq!(signals.session(), state);
        }
    }

    #[test]
    fn signals_cross_threads() {
        let camera = camera();
        let signals = camera.signals();
        camera.set_readers(ReaderCount::Known(4));
        camera.set_session(SessionState::NotOwner);
        let seen = std::thread::spawn(move || (signals.readers(), signals.session()))
            .join()
            .unwrap();
        assert_eq!(seen, (ReaderCount::Known(4), SessionState::NotOwner));
    }

    #[test]
    fn a_failed_start_leaves_feeding_off() {
        let mut camera = camera();
        camera.fail_next_start(ERROR);
        assert_eq!(camera.start(), Err(ERROR));
        assert!(!camera.is_feeding());
        assert_eq!(camera.start(), Ok(()));
        assert!(camera.is_feeding());
    }

    #[test]
    fn stop_makes_the_session_unknown() {
        let mut camera = camera();
        camera.start().unwrap();
        camera.set_session(SessionState::Owner);
        camera.stop();
        assert_eq!(camera.signals().session(), SessionState::Unknown);
    }

    #[test]
    fn stop_makes_the_readers_unknown() {
        let mut camera = camera();
        camera.start().unwrap();
        camera.set_readers(ReaderCount::Known(2));
        camera.stop();
        assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
    }

    #[test]
    fn start_and_stop_are_idempotent() {
        let mut camera = camera();
        assert!(!camera.is_feeding());
        camera.start().unwrap();
        camera.start().unwrap();
        assert!(camera.is_feeding());
        camera.stop();
        camera.stop();
        assert!(!camera.is_feeding());
    }

    fn monitor() -> FakeUsageMonitor {
        FakeUsageMonitor::new(uid("garim"))
    }

    fn states(monitor: &mut FakeUsageMonitor) -> Vec<(String, CameraUse)> {
        let snapshot = monitor.snapshot().unwrap();
        snapshot
            .iter()
            .map(|device| (device.id.0.clone(), device.state))
            .collect()
    }

    #[test]
    fn fake_usage_monitor_reports_unknown_as_unknown() {
        let mut monitor = monitor();
        monitor.set_device(uid("a"), ScriptedUse::Unreadable);
        monitor.set_device(uid("b"), ScriptedUse::NotRunning);
        monitor.set_device(uid("c"), ScriptedUse::Running);
        assert_eq!(
            states(&mut monitor),
            [
                ("a".to_owned(), CameraUse::Unknown),
                ("b".to_owned(), CameraUse::NotInUse),
                ("c".to_owned(), CameraUse::InUse),
            ]
        );
    }

    #[test]
    fn garim_camera_is_never_reported() {
        let mut monitor = monitor();
        monitor.set_device(uid("garim"), ScriptedUse::Running);
        monitor.set_device(uid("a"), ScriptedUse::NotRunning);
        assert_eq!(
            states(&mut monitor),
            [("a".to_owned(), CameraUse::NotInUse)]
        );
    }

    #[test]
    fn the_held_device_is_in_use_by_garim() {
        let mut monitor = monitor();
        monitor.set_device(uid("a"), ScriptedUse::Running);
        monitor.set_device(uid("b"), ScriptedUse::Running);
        monitor.set_held(Some(&uid("a")));
        assert_eq!(
            states(&mut monitor),
            [
                ("a".to_owned(), CameraUse::InUseByGarim),
                ("b".to_owned(), CameraUse::InUse),
            ]
        );
    }

    #[test]
    fn a_silent_change_is_not_seen_until_a_reread() {
        let mut monitor = monitor();
        monitor.set_device(uid("a"), ScriptedUse::NotRunning);
        assert_eq!(states(&mut monitor)[0].1, CameraUse::NotInUse);
        monitor.change_silently(uid("a"), ScriptedUse::Running);
        assert_eq!(states(&mut monitor)[0].1, CameraUse::NotInUse);
        monitor.set_device(uid("b"), ScriptedUse::NotRunning);
        assert_eq!(states(&mut monitor)[0].1, CameraUse::InUse);
    }

    #[test]
    fn usage_is_reread_after_the_host_releases_its_camera() {
        let mut monitor = monitor();
        monitor.set_device(uid("a"), ScriptedUse::Running);
        monitor.set_held(Some(&uid("a")));
        assert_eq!(states(&mut monitor)[0].1, CameraUse::InUseByGarim);
        let reads = monitor.reads();
        monitor.change_silently(uid("a"), ScriptedUse::NotRunning);
        monitor.set_held(None);
        assert_eq!(states(&mut monitor)[0].1, CameraUse::NotInUse);
        assert!(monitor.reads() > reads);
    }

    #[test]
    fn an_unreadable_device_list_is_an_error_and_an_empty_snapshot() {
        let mut monitor = monitor();
        monitor.set_device(uid("a"), ScriptedUse::Running);
        assert_eq!(states(&mut monitor)[0].1, CameraUse::InUse);
        // Missed while the list is unreadable: what the caller saw before the
        // error must not come back afterwards.
        monitor.change_silently(uid("a"), ScriptedUse::NotRunning);
        monitor.fail_list(true);
        assert_eq!(monitor.snapshot(), Err(LIST_UNREADABLE));
        let reads = monitor.reads();
        monitor.fail_list(false);
        assert_eq!(
            states(&mut monitor),
            [("a".to_owned(), CameraUse::NotInUse)]
        );
        assert_eq!(monitor.reads(), reads + 1);
    }

    #[test]
    fn fakes_and_signals_are_send() {
        fn assert_send<T: Send>() {}
        fn assert_shared<T: Send + Sync + Clone>() {}
        assert_send::<FakeCamera>();
        assert_send::<FakeUsageMonitor>();
        assert_shared::<Signals>();
        assert_shared::<FakeReader>();
    }
}
