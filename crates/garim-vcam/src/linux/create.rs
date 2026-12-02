// SPDX-License-Identifier: GPL-3.0-or-later
//! Finding or creating Garim Camera's v4l2loopback device through the
//! module's control device (ADR-0022, "Who creates the device"): one call
//! at the helper's start, not on any frame's path.
//!
//! Invariants: a device is created only when a scan under the control
//! device's exclusive lock finds none labelled "Garim Camera", so two
//! Garim processes cannot both create one; no video node is opened or
//! written here, and nothing is ever removed; the log carries the node's
//! number, a call's name, an `errno` and the module's version, nothing
//! else.

#![forbid(unsafe_code)]

use std::fmt;

use super::device::{ControlDevice, Creator, Errno, NodeNumbers, RealCreator};
use super::sys::LoopbackConfig;
use super::take::LABEL;

/// Garim Camera's device, by its node number (`/dev/video<n>`).
///
/// `Found` promises only that exactly one node carries the label: it may be
/// another program's device with Garim's label, or one made without
/// exclusive caps; the take checks both. After `Created` the node can
/// refuse `open` with `EACCES` for some milliseconds, until udev has
/// applied its rules; this function does not wait for that.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ensured {
    /// One device with the label was there already.
    Found(u32),
    /// This call created the device.
    Created(u32),
}

/// Why [`ensure_device`] has no device to give. Nothing was created in
/// any of these cases.
#[derive(Clone, Copy, PartialEq, Eq, Debug, thiserror::Error)]
pub enum EnsureError {
    /// More than one node carries the label; Garim does not choose.
    #[error("{count} devices are labelled \"Garim Camera\"")]
    Ambiguous {
        /// How many nodes carry the label.
        count: usize,
    },
    /// The module is not loaded; loading it is the user's action.
    #[error("the v4l2loopback module is not loaded")]
    ModuleAbsent,
    /// The control device refused this user (`EACCES` or `EPERM`): the user
    /// is outside its group, or udev has not yet applied its rule right
    /// after the module was loaded, so it can pass on its own.
    #[error("no access to the v4l2loopback control device")]
    NotPermitted,
    /// Another open of the control device (another process, or another
    /// thread of this one) holds its lock while it creates the device: call
    /// again.
    #[error("another process is creating the device")]
    Contended,
    /// A step failed with `errno`. `Failed { call: EnsureStep::Open, .. }`
    /// can, like `NotPermitted`, pass right after the module was loaded,
    /// before its control node exists.
    #[error("{call} failed with errno {errno}")]
    Failed {
        /// The step that failed.
        call: EnsureStep,
        /// Its `errno`.
        errno: i32,
    },
}

/// The step of [`ensure_device`] that failed, so a caller can retry `Open`
/// after the module is loaded without matching on text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EnsureStep {
    /// Reading `/sys/class/video4linux`.
    Scan,
    /// Opening `/dev/v4l2loopback`.
    Open,
    /// Locking the control device.
    Lock,
    /// `V4L2LOOPBACK_CTL_ADD`.
    Add,
}

impl fmt::Display for EnsureStep {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            EnsureStep::Scan => "scan",
            EnsureStep::Open => "open",
            EnsureStep::Lock => "lock",
            EnsureStep::Add => "add",
        })
    }
}

/// The one node labelled "Garim Camera", created through the module's
/// control device when there is none. Needs the module loaded and write
/// access to `/dev/v4l2loopback` (group `video`), no root. Does not wait
/// for the lock: a lock held elsewhere is [`EnsureError::Contended`]. The
/// add itself can wait on the module's control mutex while another add,
/// remove or query runs. Removes
/// nothing, ever. Allocates (the scan); call it at start-up, from any
/// thread.
pub fn ensure_device() -> Result<Ensured, EnsureError> {
    ensure(&mut RealCreator)
}

/// [`ensure_device`] over any [`Creator`], with its outcome logged.
fn ensure<C: Creator>(creator: &mut C) -> Result<Ensured, EnsureError> {
    let outcome = find_or_create(creator);
    match outcome {
        Ok(Ensured::Created(number)) => {
            tracing::info!(number, "Garim Camera's device was created");
        }
        Ok(Ensured::Found(number)) => tracing::debug!(number, "Garim Camera's device was found"),
        Err(EnsureError::Contended) => tracing::debug!("another process is creating the device"),
        Err(EnsureError::Failed { call, errno }) => match creator.module_version() {
            Ok(version) => tracing::warn!(%call, errno, %version, "creating the device failed"),
            Err(Errno(version_errno)) => {
                tracing::warn!(%call, errno, version_errno, "creating the device failed");
            }
        },
        Err(error) => tracing::warn!(%error, "no device"),
    }
    outcome
}

/// The flow of [`ensure_device`]: a scan; with nothing found and the module
/// loaded, the control device opened and locked, a second scan under the
/// lock (another process may have created the device meanwhile), then the
/// add. The control device closes on every way out, after the add.
fn find_or_create<C: Creator>(creator: &mut C) -> Result<Ensured, EnsureError> {
    if let Some(number) = found(creator)? {
        return Ok(Ensured::Found(number));
    }
    if !creator.module_loaded() {
        return Err(EnsureError::ModuleAbsent);
    }
    let mut control = creator.open_control().map_err(|Errno(errno)| match errno {
        libc::EACCES | libc::EPERM => EnsureError::NotPermitted,
        errno => failed(EnsureStep::Open, errno),
    })?;
    match control.try_lock() {
        Ok(true) => {}
        Ok(false) => return Err(EnsureError::Contended),
        Err(Errno(errno)) => return Err(failed(EnsureStep::Lock, errno)),
    }
    if let Some(number) = found(creator)? {
        return Ok(Ensured::Found(number));
    }
    let number = control
        .add(&garim_config())
        .map_err(|Errno(errno)| failed(EnsureStep::Add, errno))?;
    Ok(Ensured::Created(number))
}

/// One scan: the one labelled node, none, or `Ambiguous`.
fn found<C: Creator>(creator: &mut C) -> Result<Option<u32>, EnsureError> {
    let mut numbers = NodeNumbers::default();
    creator
        .labelled(&mut numbers)
        .map_err(|Errno(errno)| failed(EnsureStep::Scan, errno))?;
    match numbers.found() {
        0 | 1 => Ok(numbers.single()),
        count => Err(EnsureError::Ambiguous { count }),
    }
}

fn failed(call: EnsureStep, errno: i32) -> EnsureError {
    EnsureError::Failed { call, errno }
}

/// The device's buffer count: 4, what libwebrtc (Firefox's V4L2 capture,
/// `modules/video_capture/linux/video_capture_v4l2.h` L37) maps at most.
/// The module hands a reader the device's whole count, so a larger one
/// would give libwebrtc indexes it never mapped; fewer tear more. Never
/// above the module's array of 32, which modules before v0.15.4 do not
/// check (the clamp is at `v4l2loopback.c` v0.15.4 L2806).
const BUFFERS: i32 = 4;
/// The module's own default for openers (`v4l2loopback.c` at v0.15.4,
/// L201): enough for the take's two descriptors, the helper and readers.
const OPENERS: i32 = 10;
/// The module's own default largest size (`v4l2loopback.c` at v0.15.4,
/// L240, L245); the take sets and checks its format every time.
const MAX_SIZE: u32 = 8192;

const _: () = assert!(LABEL.len() < 32, "the label and its NUL fit the field");

/// The values Garim's device is made with. `max_buffers`, `max_openers`,
/// `max_width` and `max_height` are given because a zero in any of them
/// takes the module's load option instead (`DEFAULT_FROM_CONF`,
/// `v4l2loopback.c` at v0.15.4, L2771-2775 (the macro), applied to these
/// four fields at L2793-2800). A load option of 1 opener refuses the take's
/// second descriptor (`EBUSY`), one of 1 buffer leaves the device at one
/// buffer, and a smaller maximum size refuses the take's format.
/// `announce_all_caps` 0 is exclusive
/// caps (ADR-0022); -1 for both numbers lets the module pick the node.
fn garim_config() -> LoopbackConfig {
    let mut card_label = [0; 32];
    card_label[..LABEL.len()].copy_from_slice(LABEL.as_bytes());
    LoopbackConfig {
        output_nr: -1,
        capture_nr: -1,
        card_label,
        min_width: 0,
        max_width: MAX_SIZE,
        min_height: 0,
        max_height: MAX_SIZE,
        max_buffers: BUFFERS,
        max_openers: OPENERS,
        debug: 0,
        announce_all_caps: 0,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    use super::super::device::{ControlDevice, Creator, Errno, ModuleVersion, NodeNumbers};
    use super::super::sys::LoopbackConfig;
    use super::{EnsureError, EnsureStep, Ensured, ensure};

    /// One call the double saw, in order; `Closed` is the control device's
    /// drop.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Step {
        Scan,
        Loaded,
        Version,
        Open,
        Lock,
        Add,
        Closed,
    }

    #[derive(Default)]
    struct Record {
        steps: Vec<Step>,
        config: Option<LoopbackConfig>,
    }

    /// A scripted system: each scan's numbers in order (a scan beyond them
    /// fails the test), and one answer for every other call.
    struct Script {
        scans: VecDeque<Result<&'static [u32], Errno>>,
        loaded: bool,
        open: Result<(), Errno>,
        lock: Result<bool, Errno>,
        add: Result<u32, Errno>,
        record: Rc<RefCell<Record>>,
    }

    struct Control {
        lock: Result<bool, Errno>,
        add: Result<u32, Errno>,
        record: Rc<RefCell<Record>>,
    }

    impl Script {
        /// Module loaded, every call succeeding, `add` giving node 7.
        fn new(scans: &[Result<&'static [u32], Errno>]) -> Script {
            Script {
                scans: scans.iter().copied().collect(),
                loaded: true,
                open: Ok(()),
                lock: Ok(true),
                add: Ok(7),
                record: Rc::default(),
            }
        }

        fn note(&self, step: Step) {
            self.record.borrow_mut().steps.push(step);
        }

        fn steps(&self) -> Vec<Step> {
            self.record.borrow().steps.clone()
        }
    }

    impl Creator for Script {
        type Control = Control;

        fn labelled(&mut self, found: &mut NodeNumbers) -> Result<(), Errno> {
            self.note(Step::Scan);
            let numbers = self.scans.pop_front().expect("a scan the script has")?;
            numbers.iter().for_each(|&number| found.push(number));
            Ok(())
        }

        fn module_loaded(&mut self) -> bool {
            self.note(Step::Loaded);
            self.loaded
        }

        fn module_version(&mut self) -> Result<ModuleVersion, Errno> {
            self.note(Step::Version);
            let mut bytes = [0; 64];
            bytes[..7].copy_from_slice(b"0.15.4\n");
            Ok(ModuleVersion::new(bytes, 7))
        }

        fn open_control(&mut self) -> Result<Control, Errno> {
            self.note(Step::Open);
            self.open.map(|()| Control {
                lock: self.lock,
                add: self.add,
                record: Rc::clone(&self.record),
            })
        }
    }

    impl ControlDevice for Control {
        fn try_lock(&mut self) -> Result<bool, Errno> {
            self.record.borrow_mut().steps.push(Step::Lock);
            self.lock
        }

        fn add(&mut self, config: &LoopbackConfig) -> Result<u32, Errno> {
            let mut record = self.record.borrow_mut();
            record.steps.push(Step::Add);
            record.config = Some(*config);
            self.add
        }
    }

    impl Drop for Control {
        fn drop(&mut self) {
            self.record.borrow_mut().steps.push(Step::Closed);
        }
    }

    const NONE: Result<&[u32], Errno> = Ok(&[]);
    const UNDER_LOCK: [Step; 4] = [Step::Scan, Step::Loaded, Step::Open, Step::Lock];

    #[test]
    fn one_labelled_device_is_found_without_opening_the_control_device() {
        let mut script = Script::new(&[Ok(&[3])]);
        assert_eq!(ensure(&mut script), Ok(Ensured::Found(3)));
        assert_eq!(script.steps(), [Step::Scan]);
    }

    #[test]
    fn two_labelled_devices_are_ambiguous_and_nothing_is_created() {
        let mut script = Script::new(&[Ok(&[3, 5])]);
        assert_eq!(
            ensure(&mut script),
            Err(EnsureError::Ambiguous { count: 2 })
        );
        assert_eq!(script.steps(), [Step::Scan]);
    }

    #[test]
    fn no_device_and_no_module_is_module_absent() {
        let mut script = Script::new(&[NONE]);
        script.loaded = false;
        assert_eq!(ensure(&mut script), Err(EnsureError::ModuleAbsent));
        assert_eq!(script.steps(), [Step::Scan, Step::Loaded]);
    }

    #[test]
    fn a_control_device_refused_for_access_is_not_permitted() {
        for errno in [libc::EACCES, libc::EPERM] {
            let mut script = Script::new(&[NONE]);
            script.open = Err(Errno(errno));
            assert_eq!(
                ensure(&mut script),
                Err(EnsureError::NotPermitted),
                "{errno}"
            );
            assert_eq!(script.steps(), [Step::Scan, Step::Loaded, Step::Open]);
        }
    }

    #[test]
    fn a_control_device_missing_under_a_loaded_module_is_a_failed_open() {
        let mut script = Script::new(&[NONE]);
        script.open = Err(Errno(libc::ENOENT));
        assert_eq!(
            ensure(&mut script),
            Err(EnsureError::Failed {
                call: EnsureStep::Open,
                errno: libc::ENOENT
            })
        );
        assert!(!script.steps().contains(&Step::Add));
    }

    #[test]
    fn a_held_lock_is_contended_and_nothing_is_created() {
        let mut script = Script::new(&[NONE]);
        script.lock = Ok(false);
        assert_eq!(ensure(&mut script), Err(EnsureError::Contended));
        assert!(!script.steps().contains(&Step::Add));
        assert_eq!(
            script.steps().iter().filter(|&&s| s == Step::Scan).count(),
            1
        );
    }

    #[test]
    fn the_lock_is_taken_before_the_second_scan_and_before_the_add() {
        let mut script = Script::new(&[NONE, NONE]);
        assert_eq!(ensure(&mut script), Ok(Ensured::Created(7)));
        let mut wanted = UNDER_LOCK.to_vec();
        wanted.extend([Step::Scan, Step::Add, Step::Closed]);
        assert_eq!(script.steps(), wanted);
    }

    #[test]
    fn a_device_that_appears_before_the_lock_is_found_and_nothing_is_created() {
        let mut script = Script::new(&[NONE, Ok(&[4])]);
        assert_eq!(ensure(&mut script), Ok(Ensured::Found(4)));
        assert!(!script.steps().contains(&Step::Add));
    }

    #[test]
    fn two_devices_under_the_lock_are_ambiguous_and_nothing_is_created() {
        let mut script = Script::new(&[NONE, Ok(&[4, 6])]);
        assert_eq!(
            ensure(&mut script),
            Err(EnsureError::Ambiguous { count: 2 })
        );
        assert!(!script.steps().contains(&Step::Add));
    }

    #[test]
    fn the_device_is_created_with_exactly_these_values() {
        let mut script = Script::new(&[NONE, NONE]);
        assert_eq!(ensure(&mut script), Ok(Ensured::Created(7)));
        let mut card_label = [0; 32];
        card_label[..12].copy_from_slice(b"Garim Camera");
        let wanted = LoopbackConfig {
            output_nr: -1,
            capture_nr: -1,
            card_label,
            min_width: 0,
            max_width: 8192,
            min_height: 0,
            max_height: 8192,
            max_buffers: 4,
            max_openers: 10,
            debug: 0,
            announce_all_caps: 0,
        };
        assert_eq!(script.record.borrow().config, Some(wanted));
    }

    #[test]
    fn a_device_created_as_number_zero_is_created() {
        let mut script = Script::new(&[NONE, NONE]);
        script.add = Ok(0);
        assert_eq!(ensure(&mut script), Ok(Ensured::Created(0)));
    }

    #[test]
    fn a_failed_add_reports_its_errno_and_reads_the_version() {
        let mut script = Script::new(&[NONE, NONE]);
        script.add = Err(Errno(libc::EINVAL));
        assert_eq!(
            ensure(&mut script),
            Err(EnsureError::Failed {
                call: EnsureStep::Add,
                errno: libc::EINVAL
            })
        );
        assert!(script.steps().contains(&Step::Version));
    }

    #[test]
    fn a_failed_scan_and_a_failed_lock_report_their_errno() {
        let failed = |call, errno| Err(EnsureError::Failed { call, errno });
        let mut first = Script::new(&[Err(Errno(libc::EIO))]);
        assert_eq!(ensure(&mut first), failed(EnsureStep::Scan, libc::EIO));
        let mut second = Script::new(&[NONE, Err(Errno(libc::ENOMEM))]);
        assert_eq!(ensure(&mut second), failed(EnsureStep::Scan, libc::ENOMEM));
        assert!(!second.steps().contains(&Step::Add));
        let mut lock = Script::new(&[NONE]);
        lock.lock = Err(Errno(libc::ENOLCK));
        assert_eq!(ensure(&mut lock), failed(EnsureStep::Lock, libc::ENOLCK));
        assert!(!lock.steps().contains(&Step::Add));
    }

    /// The steps after the lock, for a script whose lock is held or free.
    fn after_the_lock(
        scans: &[Result<&'static [u32], Errno>],
        configure: fn(&mut Script),
    ) -> Vec<Step> {
        let mut script = Script::new(scans);
        configure(&mut script);
        let _ = ensure(&mut script);
        let steps = script.steps();
        assert_eq!(steps[..4], UNDER_LOCK, "{steps:?}");
        steps[4..].to_vec()
    }

    #[test]
    fn the_control_device_is_closed_after_the_add_and_on_every_way_out() {
        let created = after_the_lock(&[NONE, NONE], |_| {});
        assert_eq!(created, [Step::Scan, Step::Add, Step::Closed]);
        let failed = after_the_lock(&[NONE, NONE], |s| s.add = Err(Errno(libc::EINVAL)));
        assert_eq!(failed, [Step::Scan, Step::Add, Step::Closed, Step::Version]);
        let contended = after_the_lock(&[NONE], |s| s.lock = Ok(false));
        assert_eq!(contended, [Step::Closed]);
        let found = after_the_lock(&[NONE, Ok(&[4])], |_| {});
        assert_eq!(found, [Step::Scan, Step::Closed]);
    }
}
