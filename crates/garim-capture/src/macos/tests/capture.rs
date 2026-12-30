// SPDX-License-Identifier: GPL-3.0-or-later
//! The product's capture on macOS: its look-up before the process's open,
//! over the shared fake backend and listing, and rows on its source text
//! for the wiring the fake cannot reach (which process capture, which
//! listing, which bound).

use std::num::{NonZeroU8, NonZeroU32};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use garim_core::{CaptureErrorKind, FrameSize, StageError};

use crate::capture::{Capture, CaptureRequest, Device, DeviceId, EndState, Ends, Haste, WhenGone};
use crate::convert::Layout;
use crate::fake::FakePicture;
use crate::macos::MacCapture;
use crate::macos::backend::READY_BOUND;
use crate::macos::capture::{PROCESS, open_through};
use crate::process::fake::{FakeBackend, FakeClock, FakeListing};
use crate::process::host::{ProcessCamera, ProcessCapture};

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
fn a_device_not_listed_is_not_found_and_starts_no_child() {
    let rig = Rig::new();
    // One character off the asked id: the comparison is exact.
    rig.listing.set(Ok(vec![listed("camera-b")]));
    let asked = DeviceId(String::from("camera-a"));
    let result = open_through(&rig.capture, &asked, rig.request(), &|| true);
    assert_eq!(result.err().map(kind), Some(CaptureErrorKind::NotFound));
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
fn the_question_is_handed_to_the_process() {
    let rig = Rig::new();
    rig.listing.set(Ok(vec![listed("camera-a")]));
    let device = DeviceId(String::from("camera-a"));
    let asked = AtomicUsize::new(0);
    let wanted = || {
        asked.fetch_add(1, Ordering::SeqCst);
        false
    };
    let result = open_through(&rig.capture, &device, rig.request(), &wanted);
    // One ask: the process capture's first, before anything, where the no
    // ends the open. An `open_through` that called `open` would ask none
    // and start a child; one that also asked the question itself first
    // would ask twice. That it does not ask and give up on its own is the
    // source row below.
    assert_eq!(result.err().map(kind), Some(CaptureErrorKind::Other));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(rig.backend.starts(), 0);
}

/// No test in this binary calls `process()` or opens through
/// `MacCapture`: each such call would make the real process capture, and
/// this row would then read one that a test made. The clock reading is an
/// argument only; nothing here rests on it.
#[test]
fn nothing_is_left_behind_and_no_host_value_is_made_before_any_open() {
    assert!(MacCapture.left_behind(Instant::now()).is_none());
    // A `left_behind` that made the host value would also answer `None`
    // (its gate is empty): this is what tells the two apart.
    assert!(PROCESS.get().is_none());
}

/// `text` with LF line ends, and the same with CRLF: a checkout may have
/// either.
pub(super) fn both_line_ends(text: &str) -> [String; 2] {
    let lf = text.replace("\r\n", "\n");
    let crlf = lf.replace('\n', "\r\n");
    [lf, crlf]
}

/// The code lines of the item whose first line, indentation left out,
/// starts with `header`, up to the closing brace at that line's own
/// indentation; read by lines after normalising the line ends. Comment
/// lines are left out, so a doc is never read as code.
pub(super) fn item(text: &str, header: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n");
    let mut lines = text
        .lines()
        .skip_while(|line| !line.trim_start().starts_with(header));
    let first = lines
        .next()
        .unwrap_or_else(|| panic!("no item starts with `{header}`"));
    let indent = first.len() - first.trim_start().len();
    let close = format!("{}}}", " ".repeat(indent));
    let mut block = vec![first.to_owned()];
    for line in lines {
        block.push(line.to_owned());
        if line == close {
            break;
        }
    }
    assert_eq!(block.last(), Some(&close), "`{header}` is not closed");
    block
        .into_iter()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect()
}

const SOURCE: &str = include_str!("../capture.rs");

/// The code of `name` in `impl Capture for MacCapture`, as one text.
fn method(text: &str, name: &str) -> String {
    let block = item(text, "impl Capture for MacCapture {");
    item(&block.join("\n"), &format!("fn {name}(")).join("\n")
}

#[test]
fn the_mac_capture_opens_through_the_process_capture() {
    for text in both_line_ends(SOURCE) {
        let open = method(&text, "open");
        assert!(open.contains("open_through(process(),"), "{open}");
        assert!(open.contains("&|| true)"), "{open}");
        let open_while = method(&text, "open_while");
        assert!(
            open_while.contains("open_through(process(),"),
            "{open_while}"
        );
        assert!(open_while.contains("wanted)"), "{open_while}");
    }
}

#[test]
fn the_look_up_hands_the_question_on_without_asking_it() {
    for text in both_line_ends(SOURCE) {
        let body = item(&text, "pub(super) fn open_through").join("\n");
        assert!(
            body.contains("process.open_while(device, request, wanted)"),
            "{body}"
        );
        assert!(!body.contains("wanted()"), "{body}");
    }
}

#[test]
fn the_mac_capture_asks_what_was_left_behind_without_making_the_host_value() {
    for text in both_line_ends(SOURCE) {
        let body = method(&text, "left_behind");
        assert!(body.contains("PROCESS.get()"), "{body}");
        assert!(!body.contains("process()"), "{body}");
        let made: Vec<&str> = text
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .filter(|line| line.contains("get_or_init"))
            .collect();
        assert_eq!(made.len(), 1, "{made:?}");
        let process = item(&text, "fn process()").join("\n");
        assert!(process.contains("PROCESS.get_or_init("), "{process}");
    }
}

#[test]
fn the_mac_capture_hands_out_the_process_reopener() {
    for text in both_line_ends(SOURCE) {
        let body = method(&text, "reopener");
        assert!(body.contains("process().reopener(camera)"), "{body}");
    }
}

#[test]
fn the_process_capture_is_the_products_backend_over_av_foundation() {
    for text in both_line_ends(SOURCE) {
        let process = item(&text, "fn process()").join("\n");
        for named in ["MacBackend::product()", "AvFoundation,", "READY_BOUND"] {
            assert!(process.contains(named), "{named}: {process}");
        }
    }
}

#[test]
fn the_mac_capture_lists_without_making_the_host_value() {
    for text in both_line_ends(SOURCE) {
        for name in [
            "devices",
            "formats",
            "default_device",
            "access_status",
            "request_access",
            "on_arrival",
        ] {
            let body = method(&text, name);
            assert!(body.contains("AvFoundation."), "{name}: {body}");
            assert!(!body.contains("process()"), "{name}: {body}");
        }
    }
}
