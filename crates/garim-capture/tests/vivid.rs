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
//! Frames stay in the pool; only counts, sizes and stamps are printed.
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
    reason = "a manual test on a test machine; a failed step fails the test"
)]

use std::num::{NonZeroU8, NonZeroU32};
use std::time::{Duration, Instant};

use garim_capture::{Capture, CaptureRequest, DeviceId, SystemCapture, camera_diagnostics};
use garim_core::FrameSize;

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

/// Whether this process holds a descriptor on `node` (`/proc/self/fd`).
fn holds(node: &str) -> bool {
    std::fs::read_dir("/proc/self/fd")
        .unwrap()
        .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
        .any(|target| target.as_os_str() == node)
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
    let diagnostics = camera_diagnostics(&camera).unwrap();
    report(&format!("diagnostics={diagnostics:?} frames={frames}"));
    assert_eq!(diagnostics.active.code, *b"YUYV");
    assert_eq!(diagnostics.active.size, request().output_size);
    assert_eq!(diagnostics.last_buffer_code, Some(*b"YUYV"));
    assert_eq!(diagnostics.out_of_bounds, 0, "frames were skipped");
    assert_eq!(diagnostics.flagged, 0, "flagged frames were skipped");
    assert_eq!(diagnostics.undecoded, 0, "undecoded frames were skipped");
    drop(camera);
    assert!(!holds(&device.0), "the descriptor outlived the camera");
    frames
}

#[test]
#[ignore = "needs the vivid kernel module; run by name in a Linux test machine"]
fn vivid_lists_opens_streams_and_closes() {
    let node = std::env::var("GARIM_VIVID_NODE").expect("GARIM_VIVID_NODE names the vivid node");
    let devices = SystemCapture.devices().unwrap();
    report(&format!("listed={}", devices.len()));
    let device = devices
        .iter()
        .find(|device| device.id.0 == node)
        .expect("the vivid node is listed");
    assert_eq!(
        device.name, "vivid",
        "not a vivid node: refusing to open it"
    );
    for round in 0..2 {
        let frames = stream(&device.id);
        report(&format!("round={round} frames={frames}"));
        assert!(frames >= 10, "too few frames in two seconds");
    }
}
