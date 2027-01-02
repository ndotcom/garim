// SPDX-License-Identifier: GPL-3.0-or-later
//! The backend object: the product's value carries no hook, its log lines,
//! its policy, and real starts. A start here runs this test binary as the
//! child, which refuses the token's argument and exits at once: enough to
//! look at the handles, the job and the ring a start makes, never a
//! capture. Then the product's capture: its look-up before the process's
//! open, over the shared fake backend and listing, and two rows on its
//! source text.

use std::num::{NonZeroU8, NonZeroU32};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use garim_core::{CaptureErrorKind, FrameSize, StageError};

use super::super::super::owner::OPEN_BOUND;
use super::super::backend::{CHILD_START_ALLOWANCE, READY_BOUND, WindowsBackend, open_through};
use super::super::spawn::{Hooks, job};
use super::super::sys;
use crate::capture::{CaptureRequest, Device, DeviceId, EndState, Ends, Haste, WhenGone};
use crate::convert::Layout;
use crate::fake::FakePicture;
use crate::process::fake::{FakeBackend, FakeClock, FakeListing};
use crate::process::host::{ProcessCamera, ProcessCapture};
use crate::process::ring::words_for;
use crate::process::seams::{Backend, Region, StartError};

fn size() -> FrameSize {
    FrameSize::new(64, 48).unwrap()
}

#[test]
fn the_products_backend_carries_no_hook() {
    let backend = WindowsBackend::new();
    assert_eq!(backend.hooks(), Hooks::NONE);
    assert!(backend.arguments().is_empty());
}

#[test]
fn the_backend_knows_its_three_log_lines_and_no_other() {
    let backend = WindowsBackend::new();
    assert_eq!(
        backend.log_line(0x0100),
        Some("the camera did not open within the bound")
    );
    assert_eq!(
        backend.log_line(0x0101),
        Some("the camera did not close within a second")
    );
    assert_eq!(
        backend.log_line(0x0102),
        Some("the camera did not flush in time; its objects are leaked")
    );
    for unknown in [0x0001, 0x00FF, 0x0103, 0xFFFF] {
        assert_eq!(backend.log_line(unknown), None, "{unknown:#06x}");
    }
}

#[test]
fn the_policy_opens_the_device_asked_for() {
    let device = DeviceId(String::from("camera-a"));
    let mut policy = WindowsBackend::new().policy(&device, WhenGone::NotFound);
    assert_eq!(policy.device_rule().device, device);
}

#[test]
fn the_start_initialises_the_ring_and_puts_the_child_in_our_job() {
    let initialised = AtomicU64::new(0);
    let started = WindowsBackend::new()
        .start(
            size(),
            &|words| {
                initialised.store(words.len() as u64, Ordering::SeqCst);
                words[0].store(0xA5, Ordering::SeqCst);
            },
            &|| true,
        )
        .unwrap();
    assert_eq!(
        initialised.load(Ordering::SeqCst),
        words_for(size()).unwrap() as u64
    );
    assert_eq!(started.region.words()[0].load(Ordering::SeqCst), 0xA5);
    let job = job(&Hooks::NONE).unwrap();
    let child = started.receiver.peer().process();
    assert!(sys::in_job(child, &job).unwrap());
    // The child refuses the unknown argument and ends by itself.
    assert!(started.child.wait(Duration::from_secs(30)));
}

#[test]
fn no_handle_is_inheritable() {
    let started = WindowsBackend::new()
        .start(size(), &|_| {}, &|| true)
        .unwrap();
    let job = job(&Hooks::NONE).unwrap();
    let mut handles = vec![
        &*job,
        started.wake.ask_event(),
        started.receiver.peer().process(),
    ];
    handles.extend(started.region.kept().iter().map(|kept| &**kept));
    // The section and the three shared events, the host's ask, the job and
    // the child's process.
    assert_eq!(handles.len(), 7);
    for handle in handles {
        assert!(!handle.inheritable().unwrap());
    }
    started.child.terminate();
}

#[test]
fn a_child_found_outside_the_job_is_a_start_error() {
    // That the child is also terminated is not asserted here: the start
    // drops its handle on the error, so the test has no handle to read its
    // exit code through; `start_child` terminates it before it returns.
    let hooks = Hooks {
        in_job_says: Some(false),
        ..Hooks::NONE
    };
    let backend = WindowsBackend::with(Vec::new(), hooks);
    assert!(matches!(
        backend.start(size(), &|_| {}, &|| true),
        Err(StartError)
    ));
}

#[test]
fn a_size_no_ring_holds_is_a_start_error() {
    // A row of 4 * 3 bytes is not a multiple of eight.
    let odd = FrameSize::new(3, 2).unwrap();
    let called = AtomicU64::new(0);
    let result = WindowsBackend::new().start(
        odd,
        &|_| {
            called.fetch_add(1, Ordering::SeqCst);
        },
        &|| true,
    );
    assert!(matches!(result, Err(StartError)));
    assert_eq!(called.load(Ordering::SeqCst), 0);
}

#[test]
fn the_ready_bound_is_the_childs_start_allowance_plus_its_open_bound() {
    assert_eq!(READY_BOUND, CHILD_START_ALLOWANCE + OPEN_BOUND);
    assert_eq!(CHILD_START_ALLOWANCE, Duration::from_secs(10));
}

fn kind(error: StageError) -> CaptureErrorKind {
    match error.stage {
        garim_core::Stage::Capture(kind) => kind,
        _ => CaptureErrorKind::Other,
    }
}

fn listed(id: &str) -> Device {
    Device {
        id: DeviceId(id.to_owned()),
        name: id.to_owned(),
    }
}

/// A process capture over the fake backend and a fake listing.
struct Rig {
    clock: FakeClock,
    backend: FakeBackend,
    listing: FakeListing,
    capture: ProcessCapture<FakeBackend, FakeListing>,
}

impl Rig {
    fn new() -> Rig {
        let clock = FakeClock::new(Duration::from_secs(100));
        let backend = FakeBackend::new(&clock, 64);
        let listing = FakeListing::new();
        let capture = ProcessCapture::new(
            backend.clone(),
            listing.clone(),
            clock.as_clock(),
            READY_BOUND,
        );
        Rig {
            clock,
            backend,
            listing,
            capture,
        }
    }

    /// Ends `camera` in haste, waits for `Ended`, and joins every child.
    fn finish(&self, camera: ProcessCamera<FakeBackend>) {
        let start = Instant::now();
        let mut ending = Box::new(camera).end(Haste::Leaving, start);
        for child in self.backend.children() {
            child.release();
        }
        loop {
            match ending.state(start) {
                EndState::Ending => thread::yield_now(),
                other => {
                    assert!(matches!(other, EndState::Ended(_)));
                    break;
                }
            }
        }
        self.backend.join_children();
    }

    fn request(&self) -> CaptureRequest {
        CaptureRequest {
            output_size: FrameSize::new(4, 2).unwrap(),
            fps: NonZeroU32::MIN,
            consumers: NonZeroU8::MIN,
            when_gone: WhenGone::NotFound,
        }
    }
}

#[test]
fn a_device_that_is_not_listed_is_not_found_and_starts_no_child() {
    let rig = Rig::new();
    // One character off the asked id: the comparison is exact.
    rig.listing.set(Ok(vec![listed("camera-b")]));
    let asked = DeviceId(String::from("camera-a"));
    let result = open_through(&rig.capture, &asked, rig.request(), &|| true);
    assert_eq!(result.err().map(kind), Some(CaptureErrorKind::NotFound));
    assert_eq!(rig.backend.starts(), 0);
}

#[test]
fn a_listing_error_at_open_is_returned_and_starts_no_child() {
    let rig = Rig::new();
    rig.listing
        .set(Err(StageError::capture(CaptureErrorKind::Permission)));
    let asked = DeviceId(String::from("camera-a"));
    let result = open_through(&rig.capture, &asked, rig.request(), &|| true);
    assert_eq!(result.err().map(kind), Some(CaptureErrorKind::Permission));
    assert_eq!(rig.backend.starts(), 0);
}

#[test]
fn a_listed_device_is_opened_through_the_process() {
    let rig = Rig::new();
    rig.listing
        .set(Ok(vec![listed("camera-first"), listed("camera-second")]));
    let second = DeviceId(String::from("camera-second"));
    let (camera, mut receivers) =
        open_through(&rig.capture, &second, rig.request(), &|| true).unwrap();
    assert_eq!(rig.backend.starts(), 1);
    let child = rig.backend.child(0);
    assert_eq!(child.system.opened_device(), Some(second));
    let picture = FakePicture::marker(Layout::Bgra, rig.request().output_size);
    child.system.deliver(&picture.picture(), rig.clock.now());
    assert!(receivers[0].next_frame(Duration::from_secs(3600)).is_ok());
    rig.finish(camera);
}

#[test]
fn a_second_open_while_a_camera_is_open_is_process_not_started() {
    let rig = Rig::new();
    rig.listing.set(Ok(vec![listed("camera-a")]));
    let device = DeviceId(String::from("camera-a"));
    let (camera, _receivers) =
        open_through(&rig.capture, &device, rig.request(), &|| true).unwrap();
    // The first child lives and was not terminated: the gate refuses at
    // once, without waiting on the clock.
    let second = open_through(&rig.capture, &device, rig.request(), &|| true);
    assert_eq!(
        second.err().map(kind),
        Some(CaptureErrorKind::ProcessNotStarted)
    );
    assert_eq!(rig.backend.starts(), 1);
    rig.finish(camera);
}

#[test]
fn open_through_hands_the_question_on() {
    let rig = Rig::new();
    rig.listing.set(Ok(vec![listed("camera-a")]));
    let device = DeviceId(String::from("camera-a"));
    let asked = AtomicUsize::new(0);
    let wanted = || asked.fetch_add(1, Ordering::SeqCst) == 0;
    let result = open_through(&rig.capture, &device, rig.request(), &wanted);
    // Two asks: the process capture's `unstarted_while` asks once before
    // anything and once after its reservation, before it starts a child,
    // where this question's no ends the open. A body here that asked the
    // question once itself and then opened without it would ask once and
    // start a child; so the count follows the process capture's ask sites.
    assert_eq!(result.err().map(kind), Some(CaptureErrorKind::Other));
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    assert_eq!(rig.backend.starts(), 0);
}

/// `text` with LF line ends, and the same with CRLF: a checkout may have
/// either.
fn both_line_ends(text: &str) -> [String; 2] {
    let lf = text.replace("\r\n", "\n");
    let crlf = lf.replace('\n', "\r\n");
    [lf, crlf]
}

/// The lines of `impl Capture for WindowsCapture`, read by lines after
/// normalising the line ends, up to its closing brace.
fn windows_capture_impl(text: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n");
    let lines = text
        .lines()
        .skip_while(|line| !line.starts_with("impl Capture for WindowsCapture {"))
        .take_while(|line| *line != "}");
    let block: Vec<String> = lines.map(str::to_owned).collect();
    assert!(!block.is_empty(), "no `impl Capture for WindowsCapture`");
    block
}

/// The code of each method of the impl, by its name; comments left out,
/// so a method's doc is not read as the code of the one before it.
fn methods(block: &[String]) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for line in block {
        if line.trim_start().starts_with("//") {
            continue;
        }
        if let Some(rest) = line.trim_start().strip_prefix("fn ") {
            let name = rest.split('(').next().unwrap_or("").to_owned();
            found.push((name, String::new()));
        }
        if let Some((_, body)) = found.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    found
}

const SOURCE: &str = include_str!("../backend.rs");

#[test]
fn the_windows_capture_lists_without_making_the_host_value() {
    for text in both_line_ends(SOURCE) {
        let methods = methods(&windows_capture_impl(&text));
        for name in [
            "devices",
            "formats",
            "default_device",
            "access_status",
            "request_access",
            "on_arrival",
        ] {
            let (_, body) = methods
                .iter()
                .find(|(found, _)| found == name)
                .unwrap_or_else(|| panic!("`{name}` is not written out"));
            assert!(body.contains("MediaFoundation"), "{name}: {body}");
            assert!(!body.contains("process()"), "{name}: {body}");
        }
    }
}

#[test]
fn the_windows_capture_hands_out_the_process_reopener() {
    for text in both_line_ends(SOURCE) {
        let methods = methods(&windows_capture_impl(&text));
        let (_, body) = methods
            .iter()
            .find(|(found, _)| found == "reopener")
            .expect("`reopener` is not written out");
        assert!(body.contains("process().reopener("), "{body}");
        let (_, open) = methods
            .iter()
            .find(|(found, _)| found == "open")
            .expect("`open` is not written out");
        assert!(open.contains("open_through(process(),"), "{open}");
    }
}

#[test]
fn the_windows_capture_hands_the_question_to_the_process() {
    for text in both_line_ends(SOURCE) {
        let methods = methods(&windows_capture_impl(&text));
        let body = |name: &str| {
            methods
                .iter()
                .find(|(found, _)| found == name)
                .map(|(_, body)| body.clone())
                .unwrap_or_else(|| panic!("`{name}` is not written out"))
        };
        let open_while = body("open_while");
        assert!(
            open_while.contains("open_through(process(),"),
            "{open_while}"
        );
        assert!(open_while.contains("wanted)"), "{open_while}");
        let open = body("open");
        assert!(open.contains("open_through(process(),"), "{open}");
        assert!(open.contains("&|| true)"), "{open}");
    }
}

#[test]
fn the_windows_capture_asks_what_was_left_behind_without_making_the_host_value() {
    for text in both_line_ends(SOURCE) {
        let methods = methods(&windows_capture_impl(&text));
        let (_, body) = methods
            .iter()
            .find(|(found, _)| found == "left_behind")
            .expect("`left_behind` is not written out");
        assert!(body.contains("PROCESS.get()"), "{body}");
        assert!(!body.contains("process()"), "{body}");
    }
}
