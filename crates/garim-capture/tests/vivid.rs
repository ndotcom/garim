// SPDX-License-Identifier: GPL-3.0-or-later
//! The system backend against the kernel's `vivid` test driver, in a
//! Linux test machine only. Ignored in every normal run; run by name
//! with the node in `GARIM_VIVID_NODE`:
//!
//! ```text
//! sudo modprobe vivid
//! GARIM_VIVID_NODE=/dev/video0 cargo test -p garim-capture --test vivid \
//!     -- --ignored --exact vivid_lists_opens_streams_and_closes --nocapture
//! ```
//!
//! It never opens a real camera: it refuses to run unless the named node
//! is listed under the name `vivid` drivers give their capture nodes.
//! Frames stay in the pool; only counts, sizes, stamps and generations are
//! printed or compared.
//!
//! `vivid_reopens_after_a_silence_and_not_while_frames_arrive` checks the
//! reopen (ADR-0013) through the public API, run the same way by its name.
//! It needs `v4l2-ctl` (package `v4l-utils`): it silences the stream
//! without ending it with vivid's `percentage_of_dropped_buffers` control
//! (100: every buffer dropped), and sets the control back to 0 when it
//! ends, a failed assertion included.
//!
//! vivid's "Disconnect" button control (`VIVID_CID_DISCONNECT`) would
//! unregister the node as an unplug does, but setting it needs
//! `VIDIOC_S_CTRL`, which the backend's call seam does not have; run
//! `v4l2-ctl -d <node> -c disconnect=1` by hand while a camera is open to
//! see `NotFound`.

// The Linux backend's own test (`engineering.md`: `cfg(target_os)` belongs
// to `garim-capture`'s backends); elsewhere the system camera is another
// type, or none.
#![cfg(target_os = "linux")]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a manual test on a test machine; a failed step fails the test"
)]

use std::num::{NonZeroU8, NonZeroU32};
use std::process::Command;
use std::time::{Duration, Instant};

use garim_capture::{
    Capture, CaptureRequest, DeviceId, FrameReceiver, ReopenCause, SystemCapture, V4l2Camera,
    camera_diagnostics,
};
use garim_core::{CaptureErrorKind, CaptureGeneration, CaptureTime, FrameSize, Stage};

const RUN: Duration = Duration::from_secs(2);

fn request() -> CaptureRequest {
    CaptureRequest {
        output_size: FrameSize::new(1280, 720).unwrap(),
        fps: NonZeroU32::new(30).unwrap(),
        consumers: NonZeroU8::MIN,
    }
}

/// One line for the person running the test (`--nocapture` shows it).
fn report(line: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stdout(), "{line}");
}

/// How many descriptors this process holds on `node` (`/proc/self/fd`).
fn descriptors(node: &str) -> usize {
    std::fs::read_dir("/proc/self/fd")
        .unwrap()
        .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
        .filter(|target| target.as_os_str() == node)
        .count()
}

/// Whether this process holds a descriptor on `node`.
fn holds(node: &str) -> bool {
    descriptors(node) > 0
}

/// The node `GARIM_VIVID_NODE` names, once the listing shows it is a vivid
/// capture node; the test fails before opening anything otherwise.
fn vivid_device() -> DeviceId {
    let node = std::env::var("GARIM_VIVID_NODE").expect("GARIM_VIVID_NODE names the vivid node");
    let devices = SystemCapture.devices().unwrap();
    report(&format!("listed={}", devices.len()));
    let device = devices
        .into_iter()
        .find(|device| device.id.0 == node)
        .expect("the vivid node is listed");
    assert_eq!(
        device.name, "vivid",
        "not a vivid node: refusing to open it"
    );
    device.id
}

/// The diagnostics of a camera that has streamed YUYV with no frame
/// refused.
fn check_diagnostics(camera: &V4l2Camera) {
    let diagnostics = camera_diagnostics(camera).unwrap();
    report(&format!("diagnostics={diagnostics:?}"));
    assert_eq!(diagnostics.active.code, *b"YUYV");
    assert_eq!(diagnostics.active.size, request().output_size);
    assert_eq!(diagnostics.last_buffer_code, Some(*b"YUYV"));
    assert_eq!(diagnostics.out_of_bounds, 0, "frames were skipped");
    assert_eq!(diagnostics.flagged, 0, "flagged frames were skipped");
    assert_eq!(diagnostics.undecoded, 0, "undecoded frames were skipped");
}

/// Opens `device`, takes frames for two seconds, checks the diagnostics
/// and closes; returns how many frames arrived.
fn stream(device: &DeviceId) -> usize {
    let (camera, mut receivers) = SystemCapture.open(device, request()).unwrap();
    assert!(holds(&device.0), "the device is not open");
    let started = Instant::now();
    let mut frames = 0;
    let mut last = None;
    while started.elapsed() < RUN {
        let frame = receivers[0].next_frame(Duration::from_secs(1)).unwrap();
        assert_eq!(frame.frame().size(), request().output_size);
        let stamp = frame.stamp();
        assert!(last < Some(stamp.time()), "stamps go back");
        last = Some(stamp.time());
        frames += 1;
    }
    check_diagnostics(&camera);
    drop(camera);
    assert!(!holds(&device.0), "the descriptor outlived the camera");
    frames
}

#[test]
#[ignore = "needs the vivid kernel module; run by name in a Linux test machine"]
fn vivid_lists_opens_streams_and_closes() {
    let device = vivid_device();
    for round in 0..2 {
        let frames = stream(&device);
        report(&format!("round={round} frames={frames}"));
        assert!(frames >= 10, "too few frames in two seconds");
    }
}

/// How long the reopen row takes frames at each step.
const STEP: Duration = Duration::from_secs(1);
/// How long a receiver waits for a frame before its wait ends empty.
const WAIT: Duration = Duration::from_millis(500);
/// The most frames or waits a step takes before it fails instead of hangs.
const BOUND: usize = 60;

/// vivid's `percentage_of_dropped_buffers` on a node; set back to 0 when
/// dropped, also when an assertion failed.
struct Dropping<'a>(&'a str);

impl Dropping<'_> {
    /// Sets the control to `percent` with `v4l2-ctl`; whether it did.
    fn set(&self, percent: u8) -> bool {
        let control = format!("percentage_of_dropped_buffers={percent}");
        let status = Command::new("v4l2-ctl")
            .args(["-d", self.0, "-c", &control])
            .status();
        status.is_ok_and(|status| status.success())
    }
}

impl Drop for Dropping<'_> {
    fn drop(&mut self) {
        if !self.set(0) {
            report("could not set percentage_of_dropped_buffers back to 0");
        }
    }
}

/// Frames taken for `STEP`, every one of `generation` (the first one's
/// when `None`) and each stamped later than the last: the generation and
/// how many frames arrived.
fn take_for(
    receiver: &mut FrameReceiver,
    generation: Option<CaptureGeneration>,
    last: &mut Option<CaptureTime>,
) -> (CaptureGeneration, usize) {
    let started = Instant::now();
    let mut generation = generation;
    let mut frames = 0;
    while started.elapsed() < STEP {
        let stamp = receiver.next_frame(STEP).unwrap().stamp();
        let current = *generation.get_or_insert(stamp.generation());
        assert_eq!(stamp.generation(), current, "the generation changed");
        assert!(*last < Some(stamp.time()), "stamps go back");
        *last = Some(stamp.time());
        frames += 1;
    }
    (generation.unwrap(), frames)
}

#[test]
#[ignore = "needs the vivid kernel module and v4l2-ctl; run by name in a Linux test machine"]
fn vivid_reopens_after_a_silence_and_not_while_frames_arrive() {
    let device = vivid_device();
    let node = device.0.as_str();
    let dropping = Dropping(node);
    assert!(dropping.set(0), "v4l2-ctl could not set the control");
    let (camera, mut receivers) = SystemCapture.open(&device, request()).unwrap();
    let reopener = SystemCapture
        .reopener(&camera)
        .expect("the Linux backend reopens");
    let receiver = &mut receivers[0];
    let mut last = None;
    // 1. Frames arrive in one generation.
    let (old, frames) = take_for(receiver, None, &mut last);
    report(&format!("step=1 frames={frames}"));
    assert!(frames >= 5, "too few frames in a second");

    // 2. A request while frames arrive does nothing: no error reaches the
    // receiver, the generation stays, and the fact ends within a bound.
    (reopener.ask)(ReopenCause::User);
    let settled = (0..BOUND).position(|_| {
        let stamp = receiver.next_frame(STEP).unwrap().stamp();
        assert_eq!(
            stamp.generation(),
            old,
            "a request while delivering reopened"
        );
        !(reopener.reopening)()
    });
    report(&format!("step=2 frames_until_settled={settled:?}"));
    assert!(settled.is_some(), "still reopening after {BOUND} frames");
    let (generation, frames) = take_for(receiver, Some(old), &mut last);
    assert_eq!((generation, descriptors(node)), (old, 1));
    assert!(frames >= 5, "frames stopped after the request");

    // 3. Silence: every buffer dropped, until a receiver's wait ends empty.
    assert!(dropping.set(100), "v4l2-ctl could not set the control");
    let silent = (0..BOUND).find_map(|_| receiver.next_frame(WAIT).err());
    report(&format!("step=3 silence={silent:?}"));
    let timeout = silent.expect("frames kept arriving with every buffer dropped");
    assert_eq!(timeout.stage, Stage::Capture(CaptureErrorKind::Timeout));

    // 4. A request after the silence reads as under way at once.
    assert!(dropping.set(0), "v4l2-ctl could not set the control");
    (reopener.ask)(ReopenCause::User);
    assert!(
        (reopener.reopening)(),
        "a request did not read as reopening"
    );

    // 5. The reopened stream: a new generation, frames again, the fact
    // ended, stamps that do not go back.
    let first = (0..BOUND).find_map(|_| receiver.next_frame(STEP).ok());
    let first = first.expect("no frame after the reopen").stamp();
    report(&format!(
        "step=5 first_frame_after_reopen={:?}",
        first.time()
    ));
    assert_ne!(
        first.generation(),
        old,
        "the reopen kept the old generation"
    );
    let mut last = Some(first.time());
    let (new, frames) = take_for(receiver, Some(first.generation()), &mut last);
    // Read after a later frame: the count of the first one is raised just
    // after it is handed over.
    assert!(!(reopener.reopening)(), "still reopening after frames");
    report(&format!("step=5 frames={frames}"));
    assert!(frames >= 5, "too few frames after the reopen");
    assert_eq!((new, descriptors(node)), (first.generation(), 1));
    check_diagnostics(&camera);

    // 6. The drop releases the node.
    drop(camera);
    assert_eq!(descriptors(node), 0, "a descriptor outlived the camera");
    assert!(!(reopener.reopening)());
}
