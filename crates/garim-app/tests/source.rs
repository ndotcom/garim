// SPDX-License-Identifier: GPL-3.0-or-later
//! The real loop source on fakes: the file check and the detector check
//! before any camera opens, that camera access is asked before any device
//! is listed and how its answer is passed on, which camera it opens and
//! how, that frames reach the loop, that it closes what it opened when a
//! start fails, and what its signals say before and after the virtual
//! camera exists, with and without the process's reader watch.
//!
//! The runtime library here is a file that is not a library, so no test of
//! this binary loads ONNX Runtime: a load is tried and fails, and a failed
//! load is not remembered for the process. The real detector's test is in
//! `source_yunet.rs`, since `onnx_runtime` keeps a loaded runtime for the
//! process whatever path is asked next.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

#[path = "source/support.rs"]
mod support;

use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use garim_app::keeper::{CameraChoice, Keeper, LoopSource, LoopView, Phase, RetryCause, Started};
use garim_app::pipeline::{InferenceState, Limits};
use garim_app::settings::UserSettings;
use garim_capture::fake::{FakeAccess, FakeCapture};
use garim_capture::{
    Access, Capture, CaptureRequest, Device, DeviceId, Ending, Ends, Haste, ReopenCause, WhenGone,
};
use garim_core::{CaptureErrorKind, FrameSize, PolicyOutput, Recovery, Stage, StageError};
use garim_vcam::fake::FakeReaders;
use garim_vcam::{ReaderCount, ReaderWatch, SessionState};
use support::*;

const DETECT_FATAL: StageError = StageError {
    stage: Stage::Detect,
    recovery: Recovery::Fatal,
};

const OUTPUT_FATAL: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};

/// How many status changes a wait on the output may look at: at least
/// 50 s at the minimum tick of 167 ms (the capture timeout, which changes
/// the status with no frame delivered), longer under load. Chosen to stay
/// inside nextest's kills (180 s by default, 240 s in the `ci` profile), so
/// a hung loop fails with the test's own message. It only catches a loop
/// that hangs; what a test expects is bounded in output passes
/// (`composed_frames`), which load does not change.
const HANG_LOOKS: u64 = 300;

/// Both paths are files, so the file check passes; the runtime library is
/// the model file, which does not load as a library.
fn files_that_do_not_load() -> garim_app::pipeline::DetectorSource {
    detector(bundled_model(), bundled_model())
}

fn plain_transport()
-> impl Fn(FrameSize) -> Result<garim_vcam::fake::FakeCamera, StageError> + Send + Clone + 'static {
    transport(|_| {})
}

/// Started with a working camera and the detector files that pass the
/// check, with `make` for the transport.
fn started<M>(make: M) -> (Started, Record)
where
    M: Fn(FrameSize) -> Result<garim_vcam::fake::FakeCamera, StageError> + Send + Clone + 'static,
{
    let capture = capture();
    let record = capture.record.clone();
    let mut source = source(capture, Ok(files_that_do_not_load()), make);
    let started = start(&mut source).expect("the source started");
    (started, record)
}

/// A fake reader watch kept until the process exits, as `RealSource::new`
/// keeps the system's; one small allocation per test.
fn leaked_watch() -> (&'static ReaderWatch, FakeReaders) {
    let (watch, readers) = garim_vcam::fake::reader_watch();
    (Box::leak(Box::new(watch)), readers)
}

/// [`started`], with `watch` given to the source.
fn started_with_watch<M>(make: M, watch: &'static ReaderWatch) -> Started
where
    M: Fn(FrameSize) -> Result<garim_vcam::fake::FakeCamera, StageError> + Send + Clone + 'static,
{
    let mut source = source(capture(), Ok(files_that_do_not_load()), make).with_reader_watch(watch);
    start(&mut source).expect("the source started")
}

#[test]
fn frames_reach_the_loop_without_a_detector() {
    let capture = capture();
    let record = capture.record.clone();
    // Under the product's limits a starved machine lets a capture timeout
    // come between deliveries and write an error into the newest status
    // again and again; with `UNHURRIED` none comes within the test, and
    // nothing asserted here depends on the limits.
    let mut source =
        source(capture, Ok(files_that_do_not_load()), plain_transport()).with_limits(UNHURRIED);
    let started = start(&mut source).expect("the source started");
    let picture = camera_picture();
    let mut seen = None;
    // The only composes are the start-up neutral frame and pairs, so two
    // composes with the detector failed mean a pair was composed; the
    // condition is read on one status. A starved run stays a slow pass;
    // only the wall-time bound, just under the runner's limit, ends it,
    // with the counts that explain it.
    let mut deliveries = 0;
    let mut misses = 0;
    let began = Instant::now();
    for _ in 0..50 {
        assert!(record.deliver(&picture), "the camera was closed");
        deliveries += 1;
        seen = wait(
            &started,
            |status| {
                status.inference == InferenceState::Failed(DETECT_FATAL)
                    && status.capture.is_none()
                    && status.composed_frames >= 2
            },
            3,
        );
        if seen.is_some() {
            break;
        }
        misses += 1;
        assert!(
            began.elapsed() < Duration::from_secs(150),
            "no frame reached the loop after {:?}: {deliveries} deliveries, {misses} waits ran \
             out, {:?} deliveries dropped by the camera, status {:?}",
            began.elapsed(),
            record.dropped_deliveries(),
            started.pipeline.status()
        );
    }
    let status = seen.unwrap_or_else(|| {
        panic!(
            "no frame reached the loop: {deliveries} deliveries, {misses} waits ran out, {:?} \
             deliveries dropped by the camera, status {:?}",
            record.dropped_deliveries(),
            started.pipeline.status()
        )
    });
    assert_eq!(status.inference, InferenceState::Failed(DETECT_FATAL));
    // The model errors, so what is composed is the neutral frame.
    assert_eq!(status.composed, Some(PolicyOutput::Neutral));
    assert!(status.running);
}

/// 200 ms / 200 ms lies between the product's two values: wired through,
/// the pipeline refuses them (the capture timeout is not below the output
/// limit); with either field still the product's, the start succeeds.
#[test]
fn a_source_starts_its_loop_with_the_limits_it_was_given() {
    let capture = capture();
    let record = capture.record.clone();
    let mut source =
        source(capture, Ok(files_that_do_not_load()), plain_transport()).with_limits(Limits {
            capture_timeout: Duration::from_millis(200),
            output_limit: Duration::from_millis(200),
        });
    assert_eq!(start(&mut source).err(), Some(OUTPUT_FATAL));
    assert_eq!((record.opens(), record.closes()), (1, 1));
}

/// The bundled model, a file that exists, by a path relative to the
/// test's working directory (the crate's directory under cargo).
fn relative_library() -> std::path::PathBuf {
    let relative = std::path::PathBuf::from("../../models/yunet/face_detection_yunet_2023mar.onnx");
    assert!(relative.is_file(), "the relative path must name a file");
    relative
}

#[test]
fn a_missing_library_or_model_fails_the_start_before_any_camera_opens() {
    let missing = repository_file("models/yunet/no_such_file");
    let directory = repository_file("models/yunet");
    for files in [
        detector(missing.clone(), bundled_model()),
        detector(bundled_model(), missing.clone()),
        detector(directory.clone(), bundled_model()),
        detector(bundled_model(), directory.clone()),
        // ADR-0019: the library is loaded by absolute path only.
        detector(relative_library(), bundled_model()),
    ] {
        let capture = capture();
        let record = capture.record.clone();
        let mut source = source(capture, Ok(files), plain_transport());
        assert_eq!(start(&mut source).err(), Some(DETECT_FATAL));
        assert_eq!(record.opens(), 0);
    }
}

#[test]
fn an_installation_that_cannot_be_read_fails_the_start_before_any_camera_opens() {
    let capture = capture();
    let record = capture.record.clone();
    let mut source = source(capture, Err(DETECT_FATAL), plain_transport());
    assert_eq!(start(&mut source).err(), Some(DETECT_FATAL));
    assert_eq!(record.opens(), 0);
}

/// What the device list answers in the order tests: a start that returns it
/// asked for a camera.
const DEVICE_LIST_ASKED: StageError = StageError::capture(CaptureErrorKind::Permission);

/// A capture whose device list answers [`DEVICE_LIST_ASKED`].
fn capture_that_reports_the_device_list() -> TestCapture {
    TestCapture {
        devices: devices(Err(DEVICE_LIST_ASKED)),
        ..capture()
    }
}

fn detector_does_not_build(_: &garim_app::pipeline::DetectorSource) -> Result<(), StageError> {
    Err(DETECT_FATAL)
}

/// Calls of [`counted_check`]; only the order test installs it.
static CHECKS: AtomicUsize = AtomicUsize::new(0);

fn counted_check(_: &garim_app::pipeline::DetectorSource) -> Result<(), StageError> {
    CHECKS.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

#[test]
fn a_detector_that_cannot_be_built_fails_the_start_before_a_camera_opens() {
    let capture = capture_that_reports_the_device_list();
    let record = capture.record.clone();
    let mut source = source(capture, Ok(files_that_do_not_load()), plain_transport())
        .with_detector_check(detector_does_not_build);
    // The check's error, not the device list's: no camera was asked for.
    assert_eq!(start(&mut source).err(), Some(DETECT_FATAL));
    assert_eq!(record.opens(), 0);
}

#[test]
fn the_detector_is_checked_after_the_files_and_before_the_camera() {
    let missing = repository_file("models/yunet/no_such_file");
    let mut missing_file = source(
        capture_that_reports_the_device_list(),
        Ok(detector(missing, bundled_model())),
        plain_transport(),
    )
    .with_detector_check(counted_check);
    assert_eq!(start(&mut missing_file).err(), Some(DETECT_FATAL));
    assert_eq!(CHECKS.load(Ordering::SeqCst), 0, "checked before the files");
    let mut files = source(
        capture_that_reports_the_device_list(),
        Ok(files_that_do_not_load()),
        plain_transport(),
    )
    .with_detector_check(counted_check);
    assert_eq!(start(&mut files).err(), Some(DEVICE_LIST_ASKED));
    assert_eq!(CHECKS.load(Ordering::SeqCst), 1);
}

/// Built without the helper, so the check is the one `from_parts`
/// installs: the library does not load, so the start fails before the
/// device list is asked for.
#[test]
fn a_source_from_parts_checks_the_real_detector() {
    let capture = capture_that_reports_the_device_list();
    let record = capture.record.clone();
    let mut source = garim_app::source::Source::from_parts(
        capture,
        Ok(files_that_do_not_load()),
        garim_app::artwork::load(),
        plain_transport(),
    );
    assert_eq!(start(&mut source).err(), Some(DETECT_FATAL));
    assert_eq!(record.opens(), 0);
}

/// The helpers' sources have no check, so files that do not load reach
/// the camera and the pipeline's lazy build.
#[test]
fn a_source_without_a_check_starts_as_before() {
    let capture = capture();
    let record = capture.record.clone();
    let mut source = source(capture, Ok(files_that_do_not_load()), plain_transport());
    let started = start(&mut source).expect("the source started");
    assert_eq!(record.opens(), 1);
    drop(started);
    assert_eq!(record.closes(), 1);
}

#[test]
fn no_camera_is_no_camera_and_nothing_is_opened() {
    let capture = TestCapture {
        devices: devices(Ok(Vec::new())),
        ..capture()
    };
    let record = capture.record.clone();
    let mut source = source(capture, Ok(files_that_do_not_load()), plain_transport());
    let error = start(&mut source).err();
    assert_eq!(error, Some(StageError::capture(CaptureErrorKind::NoCamera)));
    assert_eq!(error.unwrap().recovery, Recovery::WaitForDevice);
    assert_eq!(record.opens(), 0);
}

/// "No camera" is decided from the list: a camera that is listed and gone
/// by `open` keeps the backend's "not found".
#[test]
fn a_listed_camera_that_cannot_be_found_at_open_is_not_found() {
    let not_found = StageError::capture(CaptureErrorKind::NotFound);
    let capture = TestCapture {
        inner: FakeCapture::failing_open(not_found),
        ..capture()
    };
    let record = capture.record.clone();
    let mut source = source(capture, Ok(files_that_do_not_load()), plain_transport());
    assert_eq!(start(&mut source).err(), Some(not_found));
    assert_eq!(record.opens(), 1);
}

#[test]
fn the_device_list_error_is_returned() {
    let refused = StageError::capture(CaptureErrorKind::Permission);
    let capture = TestCapture {
        devices: devices(Err(refused)),
        ..capture()
    };
    let record = capture.record.clone();
    let mut source = source(capture, Ok(files_that_do_not_load()), plain_transport());
    assert_eq!(start(&mut source).err(), Some(refused));
    assert_eq!(record.opens(), 0);
}

#[test]
fn a_camera_that_refuses_to_open_gives_its_error() {
    let busy = StageError::capture(CaptureErrorKind::Busy);
    let capture = TestCapture {
        inner: FakeCapture::failing_open(busy),
        ..capture()
    };
    let record = capture.record.clone();
    let mut source = source(capture, Ok(files_that_do_not_load()), plain_transport());
    assert_eq!(start(&mut source).err(), Some(busy));
    assert_eq!((record.opens(), record.closes()), (1, 0));
}

#[test]
fn a_backend_that_returns_no_receiver_fails_and_closes_the_camera() {
    let capture = TestCapture {
        no_receiver: true,
        ..capture()
    };
    let record = capture.record.clone();
    let mut source = source(capture, Ok(files_that_do_not_load()), plain_transport());
    let error = start(&mut source)
        .err()
        .expect("a start without a receiver");
    assert_eq!(error.recovery, Recovery::Fatal);
    assert!(matches!(error.stage, Stage::Capture(_)), "{error:?}");
    assert_eq!((record.opens(), record.closes()), (1, 1));
}

// --- a start its caller may stop wanting (`LoopSource::start_while`) and
// what its starts left behind (`LoopSource::left_behind`) ------------------

/// What every no of a start returns: an ordinary capture `Other`.
const GIVEN_UP: StageError = StageError::capture(CaptureErrorKind::Other);

/// A question that counts its asks in `asks` and says no from the
/// `no_at`-th ask on, yes before it: the count says which step asked last.
fn says_no_at(no_at: usize, asks: &Cell<usize>) -> impl Fn() -> bool + '_ {
    move || {
        asks.set(asks.get() + 1);
        asks.get() < no_at
    }
}

fn start_asking(
    source: &mut impl LoopSource,
    wanted: &dyn Fn() -> bool,
) -> Result<Started, StageError> {
    source.start_while(UserSettings::default().pipeline(false), wanted)
}

/// A source over the fake capture itself, whose own `open_while` (which
/// counts the asks) and `left_behind` are what a row reads. No start of it
/// that a row makes reaches the loop, so it needs no artwork.
type FakeSource = garim_app::source::Source<
    FakeCapture,
    fn(FrameSize) -> Result<garim_vcam::fake::FakeCamera, StageError>,
>;

fn source_over_the_fake(capture: FakeCapture) -> FakeSource {
    let make: fn(FrameSize) -> Result<garim_vcam::fake::FakeCamera, StageError> =
        plain_transport_fn;
    garim_app::source::Source::from_parts(
        capture,
        Ok(files_that_do_not_load()),
        Err(DETECT_FATAL),
        make,
    )
    .without_detector_check()
}

/// An ending that has ended, for a leftover a row only hands on.
fn an_ending(now: Instant) -> Box<dyn Ending> {
    Box::new(()).end(Haste::Ordinary, now)
}

#[test]
fn source_passes_the_question_to_open_while() {
    let capture = FakeCapture::new();
    let mut source = source_over_the_fake(capture.clone());
    let asks = Cell::new(0);
    // The source's own three asks say yes; the capture's, the fourth, no.
    let error = start_asking(&mut source, &says_no_at(4, &asks)).err();
    assert_eq!(error, Some(GIVEN_UP));
    assert_eq!((asks.get(), capture.questions()), (4, 1));
}

#[test]
fn a_start_not_wanted_before_the_access_ask_asks_nothing() {
    // Pending: an ask would be the system's prompt.
    let (mut source, script, record) = source_with_access(Access::Pending);
    let asks = Cell::new(0);
    let error = start_asking(&mut source, &says_no_at(1, &asks)).err();
    assert_eq!(error, Some(GIVEN_UP));
    assert_eq!(asks.get(), 1);
    assert_eq!(script.requests(), 0, "no access question");
    assert_eq!(
        (record.defaults(), record.lists(), record.opens()),
        (0, 0, 0)
    );
}

#[test]
fn a_start_not_wanted_before_the_listing_lists_nothing() {
    let (mut source, script, record) = source_with_access(Access::Granted);
    let asks = Cell::new(0);
    let error = start_asking(&mut source, &says_no_at(2, &asks)).err();
    assert_eq!(error, Some(GIVEN_UP));
    assert_eq!((asks.get(), script.requests()), (2, 1));
    assert_eq!(
        (record.defaults(), record.lists(), record.opens()),
        (0, 0, 0)
    );
}

#[test]
fn the_source_hands_on_what_the_capture_left_behind() {
    let made = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&made);
    let capture = FakeCapture::new().leaving_behind(move |now| {
        counter.fetch_add(1, Ordering::SeqCst);
        Some(an_ending(now))
    });
    let mut source = source_over_the_fake(capture);
    // An arbitrary origin; no assertion rests on the clock.
    let now = Instant::now();
    assert!(source.left_behind(now).is_some());
    assert_eq!(made.load(Ordering::SeqCst), 1);
}

/// The test's camera system, whose `left_behind` reports a capture process
/// once a camera it opened was closed: what a dropped camera's child is.
struct LeavesItsChild(TestCapture);

impl Capture for LeavesItsChild {
    type Camera = Held;

    fn devices(&self) -> Result<Vec<Device>, StageError> {
        self.0.devices()
    }

    fn formats(&self, device: &DeviceId) -> Result<Vec<garim_capture::DeviceFormat>, StageError> {
        self.0.formats(device)
    }

    fn open(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(Held, Vec<garim_capture::FrameReceiver>), StageError> {
        self.0.open(device, request)
    }

    fn access_status(&self) -> Access {
        self.0.access_status()
    }

    fn request_access(&self, on_answer: Box<dyn FnOnce(bool) + Send>) -> Access {
        self.0.request_access(on_answer)
    }

    fn left_behind(&self, now: Instant) -> Option<Box<dyn Ending>> {
        (self.0.record.closes() > 0).then(|| an_ending(now))
    }
}

#[test]
fn a_start_that_fails_after_its_open_leaves_its_camera_s_child_behind() {
    let capture = TestCapture {
        no_receiver: true,
        ..capture()
    };
    let record = capture.record.clone();
    let mut source = garim_app::source::Source::from_parts(
        LeavesItsChild(capture),
        Ok(files_that_do_not_load()),
        Err(DETECT_FATAL),
        plain_transport(),
    )
    .without_detector_check();
    let asks = Cell::new(0);
    let error = start_asking(&mut source, &says_no_at(usize::MAX, &asks))
        .err()
        .expect("a start without a receiver");
    assert_eq!(error.recovery, Recovery::Fatal, "{error:?}");
    assert_eq!(asks.get(), 3, "nothing is asked after the open returned");
    assert_eq!(
        (record.opens(), record.closes()),
        (1, 1),
        "the camera dropped"
    );
    // An arbitrary origin; no assertion rests on the clock.
    let now = Instant::now();
    assert!(
        source.left_behind(now).is_some(),
        "its child is left behind"
    );
}

#[test]
fn the_source_opens_one_consumer_at_1280x720_30() {
    let capture = TestCapture {
        devices: devices(Ok(vec![
            Device {
                id: FakeCapture::device(),
                name: String::from("First"),
            },
            Device {
                id: DeviceId(String::from("second")),
                name: String::from("Second"),
            },
        ])),
        ..capture()
    };
    let record = capture.record.clone();
    let mut source = source(capture, Ok(files_that_do_not_load()), plain_transport());
    let started = start(&mut source).expect("the source started");
    let expected = CaptureRequest {
        output_size: FrameSize::new(1280, 720).unwrap(),
        fps: std::num::NonZeroU32::new(30).unwrap(),
        consumers: std::num::NonZeroU8::MIN,
        when_gone: WhenGone::OpenDefault,
    };
    assert_eq!(
        *record.requests.lock().unwrap(),
        [(FakeCapture::device(), expected)]
    );
    drop(started);
    assert_eq!(record.closes(), 1);
}

#[test]
fn signals_read_unknown_and_not_started_before_the_transport_exists() {
    let (entered, made_waits) = mpsc::channel::<()>();
    let (release, gate) = mpsc::channel::<()>();
    let make = {
        let gate = Arc::new(Mutex::new(gate));
        let entered = Arc::new(Mutex::new(entered));
        move |size| {
            let _ = entered.lock().unwrap().send(());
            // Opened by a send, or by the sender's drop.
            let _ = gate.lock().unwrap().recv();
            garim_vcam::fake::FakeCamera::new(size).map_err(|_| OUTPUT_FATAL)
        }
    };
    let (started, _record) = started(make);
    // Declared after `started`, so it drops first: a failed assertion
    // opens the gate before the loop's drop joins the output thread.
    let release = release;
    made_waits.recv_timeout(GUARD).expect("make was not called");
    let signals = &started.signals;
    assert_eq!(signals.readers(), ReaderCount::Unknown);
    assert_eq!(signals.session(), SessionState::NotStarted);
    assert!(!signals.keeps_loop());
    release.send(()).unwrap();
}

#[test]
fn signals_follow_the_transport_once_it_exists() {
    let (started, _record) = started(transport(|camera| {
        camera.set_readers(ReaderCount::Known(2));
        camera.set_session(SessionState::Owner);
    }));
    // The session is judged on a send; the loop's first frame is sent at
    // its start.
    let status = wait(
        &started,
        |status| status.sent >= 1 || status.composed_frames >= 1,
        HANG_LOOKS,
    )
    .expect("the loop made no pass");
    assert!(status.sent >= 1, "nothing was sent");
    assert_eq!(started.signals.readers(), ReaderCount::Known(2));
    assert_eq!(started.signals.session(), SessionState::Owner);
}

#[test]
fn keeps_loop_is_true_only_for_a_known_count_above_zero() {
    for (readers, kept) in [
        (ReaderCount::Unknown, false),
        (ReaderCount::Known(0), false),
        (ReaderCount::Known(1), true),
        (ReaderCount::Known(3), true),
    ] {
        let (started, _record) = started(transport(move |camera| camera.set_readers(readers)));
        let status = wait(
            &started,
            |status| status.sent >= 1 || status.composed_frames >= 1,
            HANG_LOOKS,
        )
        .expect("the loop made no pass");
        assert!(status.sent >= 1, "nothing was sent");
        assert_eq!(started.signals.readers(), readers);
        assert_eq!(started.signals.keeps_loop(), kept, "{readers:?}");
    }
}

#[test]
fn a_transport_that_cannot_be_made_stops_the_loop() {
    let (started, record) =
        started(|_| -> Result<garim_vcam::fake::FakeCamera, StageError> { Err(OUTPUT_FATAL) });
    let status = wait(&started, |status| !status.running, 20).expect("the loop kept running");
    assert_eq!(status.output, Some(OUTPUT_FATAL));
    assert_eq!(started.signals.session(), SessionState::NotStarted);
    assert!(!started.signals.keeps_loop());
    drop(started);
    assert_eq!(record.closes(), 1);
}

#[test]
fn a_panicking_make_stops_the_loop() {
    let (started, record) = started(|_| -> Result<garim_vcam::fake::FakeCamera, StageError> {
        panic!("scripted transport panic")
    });
    wait(&started, |status| !status.running, 20).expect("the loop kept running");
    assert_eq!(started.signals.readers(), ReaderCount::Unknown);
    assert!(!started.signals.keeps_loop());
    drop(started);
    assert_eq!(record.closes(), 1);
}

#[test]
fn a_second_start_after_a_stop_opens_the_camera_again_with_fresh_signals() {
    let (entered, second_waits) = mpsc::channel::<()>();
    let (release, gate) = mpsc::channel::<()>();
    let make = {
        let calls = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let gate = Arc::new(Mutex::new(gate));
        let entered = Arc::new(Mutex::new(entered));
        move |size| {
            let camera = garim_vcam::fake::FakeCamera::new(size).map_err(|_| OUTPUT_FATAL)?;
            if calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                camera.set_readers(ReaderCount::Known(2));
            } else {
                let _ = entered.lock().unwrap().send(());
                // Opened by a send, or by the sender's drop.
                let _ = gate.lock().unwrap().recv();
            }
            Ok(camera)
        }
    };
    let capture = capture();
    let record = capture.record.clone();
    let mut source = source(capture, Ok(files_that_do_not_load()), make);
    let first = start(&mut source).expect("the first start");
    let status = wait(
        &first,
        |status| status.sent >= 1 || status.composed_frames >= 1,
        HANG_LOOKS,
    )
    .expect("the loop made no pass");
    assert!(status.sent >= 1, "nothing was sent");
    assert_eq!(first.signals.readers(), ReaderCount::Known(2));
    drop(first);
    let second = start(&mut source).expect("the second start");
    // Declared after `second`, so it drops first and opens the gate.
    let release = release;
    second_waits
        .recv_timeout(GUARD)
        .expect("make was not called again");
    assert_eq!((record.opens(), record.closes()), (2, 1));
    assert_eq!(second.signals.readers(), ReaderCount::Unknown);
    assert_eq!(second.signals.session(), SessionState::NotStarted);
    release.send(()).unwrap();
}

#[test]
fn each_start_asks_for_the_default_device_again() {
    let capture = capture();
    let list = Arc::clone(&capture.devices);
    let record = capture.record.clone();
    let mut source = source(capture, Ok(files_that_do_not_load()), plain_transport());
    *list.lock().unwrap() = Ok(vec![device("first"), device("other")]);
    drop(start(&mut source).expect("the first start"));
    *list.lock().unwrap() = Ok(vec![device("plugged-in"), device("first")]);
    drop(start(&mut source).expect("the second start"));
    let asked: Vec<DeviceId> = record
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|(id, _)| id.clone())
        .collect();
    assert_eq!(asked, [device("first").id, device("plugged-in").id]);
}

#[test]
fn before_the_transport_exists_the_count_is_unknown_even_with_a_watch() {
    let (watch, readers) = leaked_watch();
    readers.set(ReaderCount::Known(1));
    let (entered, made_waits) = mpsc::channel::<()>();
    let (release, gate) = mpsc::channel::<()>();
    let make = {
        let gate = Arc::new(Mutex::new(gate));
        let entered = Arc::new(Mutex::new(entered));
        move |size| {
            let _ = entered.lock().unwrap().send(());
            // Opened by a send, or by the sender's drop.
            let _ = gate.lock().unwrap().recv();
            garim_vcam::fake::FakeCamera::new(size).map_err(|_| OUTPUT_FATAL)
        }
    };
    let started = started_with_watch(make, watch);
    // Declared after `started`, so it drops first and opens the gate.
    let release = release;
    made_waits.recv_timeout(GUARD).expect("make was not called");
    assert_eq!(started.signals.readers(), ReaderCount::Unknown);
    assert_eq!(started.signals.session(), SessionState::NotStarted);
    assert!(!started.signals.keeps_loop());
    release.send(()).unwrap();
}

#[test]
fn a_loops_reader_count_is_the_watchs_where_one_exists() {
    let (watch, readers) = leaked_watch();
    readers.set(ReaderCount::Known(3));
    let started = started_with_watch(
        transport(|camera| {
            camera.set_readers(ReaderCount::Known(0));
            camera.set_session(SessionState::Owner);
        }),
        watch,
    );
    let status = wait(
        &started,
        |status| status.sent >= 1 || status.composed_frames >= 1,
        HANG_LOOKS,
    )
    .expect("the loop made no pass");
    assert!(status.sent >= 1, "nothing was sent");
    assert_eq!(started.signals.readers(), ReaderCount::Known(3));
    readers.set(ReaderCount::Known(1));
    assert_eq!(started.signals.readers(), ReaderCount::Known(1));
}

#[test]
fn an_unknown_watch_reads_unknown_whatever_the_transport_says() {
    let (watch, _readers) = leaked_watch();
    let started = started_with_watch(
        transport(|camera| {
            camera.set_readers(ReaderCount::Known(2));
            camera.set_session(SessionState::Owner);
        }),
        watch,
    );
    let status = wait(
        &started,
        |status| status.sent >= 1 || status.composed_frames >= 1,
        HANG_LOOKS,
    )
    .expect("the loop made no pass");
    assert!(status.sent >= 1, "nothing was sent");
    assert_eq!(started.signals.readers(), ReaderCount::Unknown);
}

#[test]
fn a_missing_driver_reads_zero_readers_whatever_the_watch_says() {
    let (watch, readers) = leaked_watch();
    let started = started_with_watch(
        transport(|camera| camera.set_session(SessionState::DriverAbsent)),
        watch,
    );
    // The fake's session is what a send judges.
    let status = wait(
        &started,
        |status| status.sent >= 1 || status.composed_frames >= 1,
        HANG_LOOKS,
    )
    .expect("the loop made no pass");
    assert!(status.sent >= 1, "nothing was sent");
    assert_eq!(started.signals.session(), SessionState::DriverAbsent);
    assert_eq!(started.signals.readers(), ReaderCount::Known(0));
    readers.set(ReaderCount::Known(2));
    assert_eq!(started.signals.readers(), ReaderCount::Known(0));
    assert!(!started.signals.keeps_loop());
}

#[test]
fn with_no_watch_the_transports_count_is_read() {
    let (started, _record) = started(transport(|camera| {
        camera.set_readers(ReaderCount::Known(4));
    }));
    let status = wait(
        &started,
        |status| status.sent >= 1 || status.composed_frames >= 1,
        HANG_LOOKS,
    )
    .expect("the loop made no pass");
    assert!(status.sent >= 1, "nothing was sent");
    assert_eq!(started.signals.readers(), ReaderCount::Known(4));
}

#[test]
fn keeps_loop_follows_the_watch() {
    let (watch, readers) = leaked_watch();
    // A transport count that would keep the loop, so only the watch decides.
    let started = started_with_watch(
        transport(|camera| {
            camera.set_readers(ReaderCount::Known(5));
            camera.set_session(SessionState::Owner);
        }),
        watch,
    );
    let status = wait(
        &started,
        |status| status.sent >= 1 || status.composed_frames >= 1,
        HANG_LOOKS,
    )
    .expect("the loop made no pass");
    assert!(status.sent >= 1, "nothing was sent");
    for (count, kept) in [
        (ReaderCount::Known(1), true),
        (ReaderCount::Known(0), false),
        (ReaderCount::Unknown, false),
    ] {
        readers.set(count);
        assert_eq!(started.signals.keeps_loop(), kept, "{count:?}");
    }
}

#[test]
fn a_transport_that_is_not_feeding_reads_unknown_whatever_the_watch_says() {
    const RESTART: StageError = StageError {
        stage: Stage::Output,
        recovery: Recovery::Restart,
    };
    let (watch, readers) = leaked_watch();
    readers.set(ReaderCount::Known(2));
    let (give_driver, driver) = mpsc::channel();
    let give_driver = Arc::new(Mutex::new(give_driver));
    let make = transport(move |camera| {
        camera.set_session(SessionState::Owner);
        // Every start fails until cleared: the session stays `NotFeeding`.
        camera.driver().set_start_fails(Some(RESTART));
        let _ = give_driver.lock().unwrap().send(camera.driver());
    });
    let started = started_with_watch(make, watch);
    let driver = driver.recv_timeout(GUARD).expect("make was not called");
    let status = wait(
        &started,
        |status| status.output == Some(RESTART) || status.composed_frames >= 1,
        HANG_LOOKS,
    )
    .expect("the loop made no pass");
    assert_eq!(status.output, Some(RESTART), "no start failed");
    assert_eq!(started.signals.session(), SessionState::NotFeeding);
    assert_eq!(started.signals.readers(), ReaderCount::Unknown);
    assert!(!started.signals.keeps_loop());
    // Read after the clear: at most one pass in flight that already
    // failed its start is counted after it; the next starts and sends; a
    // third pass with nothing sent breaks the contract.
    driver.set_start_fails(None);
    let before = started.pipeline.status().composed_frames;
    let status = wait(
        &started,
        |status| status.sent >= 1 || status.composed_frames >= before + 3,
        HANG_LOOKS,
    )
    .expect("the loop made no pass");
    assert!(status.sent >= 1, "nothing was sent");
    assert_eq!(started.signals.session(), SessionState::Owner);
    assert_eq!(started.signals.readers(), ReaderCount::Known(2));
    assert!(started.signals.keeps_loop());
}

/// The keeper's count with no loop: `Some` exactly when the source was
/// given reader demand and a watch, and then the watch's count, before any
/// start and whatever a loop's transport says.
#[test]
fn readers_is_some_exactly_with_reader_demand_and_a_watch() {
    let (watch, readers) = leaked_watch();
    readers.set(ReaderCount::Known(2));
    let plain = || source(capture(), Ok(files_that_do_not_load()), plain_transport());
    assert_eq!(plain().readers(), None, "no watch, no demand");
    assert_eq!(plain().with_reader_demand(true).readers(), None, "no watch");
    assert_eq!(
        plain().with_reader_watch(watch).readers(),
        None,
        "no demand"
    );
    let both = plain().with_reader_watch(watch).with_reader_demand(true);
    assert_eq!(both.readers(), Some(ReaderCount::Known(2)));
    readers.set(ReaderCount::Unknown);
    assert_eq!(both.readers(), Some(ReaderCount::Unknown));
    let off = plain()
        .with_reader_watch(watch)
        .with_reader_demand(true)
        .with_reader_demand(false);
    assert_eq!(off.readers(), None, "turned off again");
}

/// Reader demand is off unless the builder turns it on: a source made as
/// `RealSource::new` makes it, with a watch and no
/// `with_reader_demand` call, answers `None` whatever the watch says.
#[test]
fn readers_is_none_without_the_builder() {
    let (watch, readers) = leaked_watch();
    let source =
        source(capture(), Ok(files_that_do_not_load()), plain_transport()).with_reader_watch(watch);
    for count in [
        ReaderCount::Known(0),
        ReaderCount::Known(3),
        ReaderCount::Unknown,
    ] {
        readers.set(count);
        assert_eq!(source.readers(), None, "{count:?}");
    }
}

#[test]
fn the_session_is_still_the_transports() {
    let (watch, readers) = leaked_watch();
    readers.set(ReaderCount::Known(1));
    let started = started_with_watch(
        transport(|camera| camera.set_session(SessionState::Owner)),
        watch,
    );
    let status = wait(
        &started,
        |status| status.sent >= 1 || status.composed_frames >= 1,
        HANG_LOOKS,
    )
    .expect("the loop made no pass");
    assert!(status.sent >= 1, "nothing was sent");
    assert_eq!(started.signals.session(), SessionState::Owner);
}

const PERMISSION: StageError = StageError::capture(CaptureErrorKind::Permission);

/// The source of the access tests: its transport maker is a plain function.
type AccessSource = garim_app::source::Source<
    TestCapture,
    fn(FrameSize) -> Result<garim_vcam::fake::FakeCamera, StageError>,
>;

fn plain_transport_fn(size: FrameSize) -> Result<garim_vcam::fake::FakeCamera, StageError> {
    plain_transport()(size)
}

/// A source whose camera system says `access`, the handle that scripts
/// it, and the record of the camera system.
fn source_with_access(access: Access) -> (AccessSource, FakeAccess, Record) {
    let capture = capture();
    let script = capture.inner.access();
    script.set(access);
    let record = capture.record.clone();
    let make: fn(FrameSize) -> Result<garim_vcam::fake::FakeCamera, StageError> =
        plain_transport_fn;
    let source = source(capture, Ok(files_that_do_not_load()), make);
    (source, script, record)
}

/// A hook for `on_access_answered` and the count of its calls.
fn counted_hook() -> (Arc<dyn Fn() + Send + Sync>, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let hook = Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    (hook, calls)
}

#[test]
fn access_is_asked_before_devices_are_listed() {
    let (mut source, script, record) = source_with_access(Access::Refused);
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    assert_eq!(script.requests(), 1);
    assert_eq!((record.lists(), record.opens()), (0, 0));
}

#[test]
fn a_pending_answer_fails_the_start_and_the_answer_arrives_once() {
    let (mut source, script, record) = source_with_access(Access::Pending);
    let (hook, calls) = counted_hook();
    source.on_access_answered(hook);
    let error = start(&mut source).err().expect("a pending start fails");
    assert_eq!(error, PERMISSION);
    assert_eq!(error.recovery, Recovery::WaitForUser);
    assert_eq!(source.access_state(), Some(Access::Pending));
    assert_eq!(record.lists(), 0);
    script.answer(true);
    assert_eq!(source.access_state(), Some(Access::Granted));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    script.answer(true);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn a_refused_answer_never_calls_back() {
    let (mut source, script, _) = source_with_access(Access::Refused);
    let (hook, calls) = counted_hook();
    source.on_access_answered(hook);
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    assert_eq!(source.access_state(), Some(Access::Refused));
    // Nothing was kept for an answer to reach.
    script.answer(true);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(source.access_state(), Some(Access::Refused));
}

#[test]
fn every_start_asks_again() {
    let (mut source, script, record) = source_with_access(Access::Pending);
    let (hook, calls) = counted_hook();
    source.on_access_answered(hook);
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    assert_eq!(script.requests(), 2);
    // Both waiters are called; the answer is one, so the hook runs once.
    script.answer(true);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(source.access_state(), Some(Access::Granted));
    script.answer(true);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(record.opens(), 0);
}

#[test]
fn two_pending_starts_give_one_hook_call() {
    let (mut source, script, _) = source_with_access(Access::Pending);
    let (hook, calls) = counted_hook();
    source.on_access_answered(hook);
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    script.answer(false);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(source.access_state(), Some(Access::Refused));
}

#[test]
fn a_granted_access_goes_on_to_the_camera() {
    let (mut source, script, record) = source_with_access(Access::Granted);
    let started = start(&mut source).expect("the source started");
    assert_eq!(script.requests(), 1);
    assert_eq!(record.opens(), 1);
    assert_eq!(source.access_state(), Some(Access::Granted));
    drop(started);
}

#[test]
fn access_state_is_none_before_the_first_start() {
    let (source, script, _) = source_with_access(Access::Pending);
    assert_eq!(source.access_state(), None);
    assert_eq!(script.requests(), 0);
}

#[test]
fn an_answer_fired_inside_the_request_is_not_overwritten() {
    let (mut source, script, record) = source_with_access(Access::Pending);
    script.answer_inside_the_request(true);
    // The call still returned `Pending`, so this start fails.
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    assert_eq!(source.access_state(), Some(Access::Granted));
    assert_eq!(record.opens(), 0);
}

#[test]
fn a_grant_while_pending_is_seen_by_the_next_start() {
    let (mut source, script, record) = source_with_access(Access::Pending);
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    // Granted in the system's settings; the prompt's handler never ran.
    script.set(Access::Granted);
    let started = start(&mut source).expect("the source started");
    assert_eq!(record.opens(), 1);
    assert_eq!(source.access_state(), Some(Access::Granted));
    drop(started);
}

#[test]
fn an_answer_opens_no_camera() {
    let (mut source, script, record) = source_with_access(Access::Pending);
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    script.answer(true);
    assert_eq!((record.lists(), record.opens()), (0, 0));
}

#[test]
fn a_refused_then_granted_start_opens() {
    let (mut source, script, record) = source_with_access(Access::Refused);
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    script.set(Access::Granted);
    let started = start(&mut source).expect("the source started");
    assert_eq!(record.opens(), 1);
    drop(started);
}

#[test]
fn the_answered_hook_is_called_once_per_answer_and_not_for_a_refusal() {
    let (mut source, script, _) = source_with_access(Access::Refused);
    let (hook, calls) = counted_hook();
    source.on_access_answered(hook);
    // A refusal read at the start is no answer: the state did not change.
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    // A pending question answered `false` is an answer.
    script.set(Access::Pending);
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    script.answer(false);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(source.access_state(), Some(Access::Refused));
    // The refusal it left is read at the next start, with no call.
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    script.set(Access::Pending);
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    script.answer(true);
    script.answer(true);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

/// A source with reader demand on and a watch, whose camera system says
/// `access`: the source, the watch's count, the access script and the
/// record of the camera system.
fn demanding_source(access: Access) -> (AccessSource, FakeReaders, FakeAccess, Record) {
    let (watch, readers) = leaked_watch();
    let (source, script, record) = source_with_access(access);
    let source = source.with_reader_watch(watch).with_reader_demand(true);
    (source, readers, script, record)
}

#[test]
fn a_reader_before_access_is_granted_is_an_unknown_count_and_nothing_is_asked() {
    let (source, readers, script, _) = demanding_source(Access::Pending);
    readers.set(ReaderCount::Known(1));
    for _ in 0..20 {
        assert_eq!(source.readers(), Some(ReaderCount::Unknown));
    }
    assert_eq!(script.requests(), 0);
    assert_eq!(script.status_reads(), 1, "one read per arrival, no poll");
}

#[test]
fn a_refused_access_keeps_a_readers_count_unknown() {
    let (source, readers, script, _) = demanding_source(Access::Refused);
    readers.set(ReaderCount::Known(1));
    assert_eq!(source.readers(), Some(ReaderCount::Unknown));
    // Nothing waits on a refusal, so this answer reaches no callback.
    script.answer(false);
    assert_eq!(source.readers(), Some(ReaderCount::Unknown));
    assert_eq!((script.requests(), script.status_reads()), (0, 1));
}

#[test]
fn a_zero_count_is_not_guarded_and_reads_no_status() {
    let (source, readers, script, _) = demanding_source(Access::Pending);
    readers.set(ReaderCount::Known(0));
    for _ in 0..5 {
        assert_eq!(source.readers(), Some(ReaderCount::Known(0)));
    }
    readers.set(ReaderCount::Unknown);
    assert_eq!(source.readers(), Some(ReaderCount::Unknown));
    assert_eq!(script.status_reads(), 0);
}

#[test]
fn access_granted_at_a_readers_arrival_answers_the_count() {
    let (source, readers, script, _) = demanding_source(Access::Granted);
    readers.set(ReaderCount::Known(2));
    assert_eq!(source.readers(), Some(ReaderCount::Known(2)));
    assert_eq!(source.readers(), Some(ReaderCount::Known(2)));
    assert_eq!((script.requests(), script.status_reads()), (0, 1));
}

#[test]
fn a_grant_answered_after_the_request_makes_the_count_known() {
    let (mut source, readers, script, record) = demanding_source(Access::Pending);
    readers.set(ReaderCount::Known(1));
    assert_eq!(source.readers(), Some(ReaderCount::Unknown));
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    script.answer(true);
    assert_eq!(source.readers(), Some(ReaderCount::Known(1)));
    assert_eq!(script.status_reads(), 1);
    assert_eq!((script.requests(), record.opens()), (1, 0));
}

#[test]
fn a_grant_answered_inside_the_request_makes_the_count_known() {
    let (mut source, readers, script, record) = demanding_source(Access::Pending);
    script.answer_inside_the_request(true);
    readers.set(ReaderCount::Known(1));
    assert_eq!(source.readers(), Some(ReaderCount::Unknown));
    // The request still returned `Pending`, so this start fails.
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    assert_eq!(source.readers(), Some(ReaderCount::Known(1)));
    assert_eq!(script.status_reads(), 1);
    assert_eq!(record.opens(), 0);
}

#[test]
fn each_arrival_reads_the_status_once() {
    let (source, readers, script, _) = demanding_source(Access::Granted);
    readers.set(ReaderCount::Known(1));
    assert_eq!(source.readers(), Some(ReaderCount::Known(1)));
    readers.set(ReaderCount::Known(0));
    assert_eq!(source.readers(), Some(ReaderCount::Known(0)));
    readers.set(ReaderCount::Known(1));
    assert_eq!(source.readers(), Some(ReaderCount::Known(1)));
    assert_eq!(script.status_reads(), 2);
    // Refused between two arrivals: the next arrival sees it.
    script.set(Access::Refused);
    readers.set(ReaderCount::Known(0));
    assert_eq!(source.readers(), Some(ReaderCount::Known(0)));
    readers.set(ReaderCount::Known(1));
    assert_eq!(source.readers(), Some(ReaderCount::Unknown));
    assert_eq!((script.requests(), script.status_reads()), (0, 3));
}

#[test]
fn a_grant_from_before_a_reset_does_not_pass_a_new_arrival() {
    let (mut source, readers, script, _) = demanding_source(Access::Pending);
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    script.answer(true);
    assert_eq!(source.access_state(), Some(Access::Granted));
    // The permission is reset while Garim runs.
    script.set(Access::Pending);
    readers.set(ReaderCount::Known(0));
    assert_eq!(source.readers(), Some(ReaderCount::Known(0)));
    readers.set(ReaderCount::Known(1));
    assert_eq!(source.readers(), Some(ReaderCount::Unknown));
    assert_eq!(script.requests(), 1);
}

#[test]
fn a_grant_answered_while_a_reader_stands_passes_the_count() {
    let (mut source, readers, script, record) = demanding_source(Access::Pending);
    // The window's request is in flight when the reader arrives.
    assert_eq!(start(&mut source).err(), Some(PERMISSION));
    readers.set(ReaderCount::Known(1));
    assert_eq!(source.readers(), Some(ReaderCount::Unknown));
    script.answer(true);
    assert_eq!(source.readers(), Some(ReaderCount::Known(1)));
    assert_eq!(script.status_reads(), 1);
    assert_eq!((script.requests(), record.opens()), (1, 0));
}

#[test]
fn a_start_granted_while_a_reader_stands_passes_the_count() {
    let (mut source, readers, script, _) = demanding_source(Access::Pending);
    readers.set(ReaderCount::Known(1));
    assert_eq!(source.readers(), Some(ReaderCount::Unknown));
    // Decided outside the source; the window's start then finds it granted.
    script.set(Access::Granted);
    let started = start(&mut source).expect("the source started");
    assert_eq!(source.readers(), Some(ReaderCount::Known(1)));
    assert_eq!((script.requests(), script.status_reads()), (1, 1));
    drop(started);
}

#[test]
fn an_unknown_count_between_two_arrivals_rereads_the_status() {
    let (source, readers, script, _) = demanding_source(Access::Granted);
    readers.set(ReaderCount::Known(1));
    assert_eq!(source.readers(), Some(ReaderCount::Known(1)));
    readers.set(ReaderCount::Unknown);
    assert_eq!(source.readers(), Some(ReaderCount::Unknown));
    script.set(Access::Pending);
    readers.set(ReaderCount::Known(1));
    assert_eq!(source.readers(), Some(ReaderCount::Unknown));
    assert_eq!((script.requests(), script.status_reads()), (0, 2));
}

#[test]
fn reader_demand_off_reads_no_status() {
    let (watch, readers) = leaked_watch();
    let (source, script, _) = source_with_access(Access::Pending);
    let source = source.with_reader_watch(watch);
    readers.set(ReaderCount::Known(1));
    assert_eq!(source.readers(), None);
    let source = source.with_reader_demand(true).with_reader_demand(false);
    assert_eq!(source.readers(), None);
    assert_eq!(script.status_reads(), 0);
}

/// A keeper over `source`, under the default settings.
fn keeper_over(source: AccessSource) -> Keeper {
    Keeper::spawn(Box::new(source), UserSettings::default().pipeline(false)).unwrap()
}

/// A pass dated an hour ahead, as the keeper tests' `show`: the window
/// counts as shown however long the keeper thread stalls.
fn show(keeper: &Keeper) {
    keeper.shown(Instant::now() + Duration::from_secs(3600));
}

/// One full turn of the keeper with the window shown.
fn turn(keeper: &Keeper) {
    show(keeper);
    let began = Instant::now();
    assert!(
        keeper.wait_for_turn(GUARD),
        "the keeper took no turn in {:?}: {:?}",
        began.elapsed(),
        keeper.view()
    );
}

/// How many looks a wait takes before it gives up: at least `LOOKS` x the
/// keeper's tick (100 ms) with no change, so about 10 s; the keeper tests'
/// own bound (`tests/keeper.rs`). Not a 5 s guard: a wait for a start to
/// reach a state holds a whole start, which a loaded machine stretches.
const LOOKS: u64 = 100;

/// Shows the window and waits until `until` holds for the keeper's view,
/// looking again after every change or tick; panics with the view when it
/// gives up, so a failure names its state. One `show` is enough: its pass
/// is dated an hour ahead.
fn wait_until(keeper: &Keeper, what: &str, until: impl FnMut(&LoopView) -> bool) -> LoopView {
    show(keeper);
    let began = Instant::now();
    keeper.wait_for_view(until, LOOKS).unwrap_or_else(|| {
        panic!(
            "{what} never held in {:?}: {:?}",
            began.elapsed(),
            keeper.view()
        )
    })
}

/// Turns until the first start asked for access.
fn first_start(keeper: &Keeper, script: &FakeAccess) {
    for _ in 0..20 {
        if script.requests() == 1 {
            return;
        }
        turn(keeper);
    }
    panic!("the keeper never started");
}

#[test]
fn an_answered_access_question_starts_again() {
    let (source, script, record) = source_with_access(Access::Pending);
    let keeper = keeper_over(source);
    first_start(&keeper, &script);
    show(&keeper);
    script.answer(true);
    wait_until(&keeper, "running", |view| view.phase == Phase::Running);
    assert_eq!(script.requests(), 2);
    assert_eq!(record.opens(), 1);
    assert_eq!(keeper.view().phase, Phase::Running);
}

#[test]
fn a_refused_answer_starts_once_more_and_stops() {
    let (source, script, record) = source_with_access(Access::Pending);
    let keeper = keeper_over(source);
    first_start(&keeper, &script);
    show(&keeper);
    script.answer(false);
    for _ in 0..3 {
        turn(&keeper);
    }
    assert_eq!(script.requests(), 2);
    assert_eq!(record.opens(), 0);
}

#[test]
fn an_answer_inside_the_request_starts_again() {
    let (source, script, record) = source_with_access(Access::Pending);
    script.answer_inside_the_request(true);
    let keeper = keeper_over(source);
    wait_until(&keeper, "running", |view| view.phase == Phase::Running);
    assert_eq!(script.requests(), 2, "the answer started nothing");
    assert_eq!(record.opens(), 1);
    assert_eq!(keeper.view().phase, Phase::Running);
}

/// A refusal read at the start is no answer, so nothing retries it. (A
/// start that reads `Granted` is left out: its loop runs, and a retry
/// while a loop runs starts nothing, so that case could not fail.)
#[test]
fn a_start_that_needs_no_question_raises_no_retry() {
    let (source, script, _) = source_with_access(Access::Refused);
    let keeper = keeper_over(source);
    first_start(&keeper, &script);
    for _ in 0..3 {
        turn(&keeper);
    }
    assert_eq!(script.requests(), 1);
}

#[test]
fn a_started_loop_can_ask_its_camera_to_reopen() {
    let (mut started, record) = started(plain_transport());
    let reopen = started
        .reopen
        .as_mut()
        .expect("the fake backend can reopen");
    reopen(RetryCause::Permission);
    reopen(RetryCause::Device);
    reopen(RetryCause::User);
    assert_eq!(
        record.take_reopens(),
        [
            ReopenCause::Permission,
            ReopenCause::Device,
            ReopenCause::User
        ]
    );
}

#[test]
fn a_backend_that_cannot_reopen_gives_the_keeper_none() {
    let capture = TestCapture {
        inner: FakeCapture::new().without_reopener(),
        ..capture()
    };
    let mut source = source(capture, Ok(files_that_do_not_load()), plain_transport());
    let started = start(&mut source).expect("the source started");
    assert!(started.reopen.is_none());
    assert!(started.reopening.is_none());
}

#[test]
fn the_started_loop_carries_the_cameras_reopening_fact() {
    let (started, record) = started(plain_transport());
    let reopening = started
        .reopening
        .clone()
        .expect("the fake backend says whether it reopens");
    assert!(!reopening());
    record.set_reopening(true);
    assert!(reopening());
    record.set_reopening(false);
    assert!(!reopening());
}

#[test]
fn a_user_retry_on_a_standing_camera_error_reaches_the_camera_once() {
    let (source, _script, record) = source_with_access(Access::Granted);
    let keeper = keeper_over(source);
    wait_until(&keeper, "running", |view| view.phase == Phase::Running);
    assert!(record.fail(StageError::capture(CaptureErrorKind::NotFound)));
    // The status comes from the loop's thread, not from a turn.
    wait_until(&keeper, "a standing \"not found\"", |view| {
        view.status
            .is_some_and(|status| status.capture_standing == Some(CaptureErrorKind::NotFound))
    });
    assert_eq!(record.take_reopens(), [], "a reopen before any retry");
    keeper.retry(RetryCause::User);
    turn(&keeper);
    assert_eq!(record.take_reopens(), [ReopenCause::User]);
    turn(&keeper);
    assert_eq!(record.take_reopens(), []);
}

/// A source over `capture` with access granted, the handle that makes a
/// camera arrive, its device list and its record.
fn source_with_arrivals(capture: TestCapture) -> (AccessSource, FakeCapture, Devices, Record) {
    let (arrivals, list, record) = (
        capture.inner.clone(),
        Arc::clone(&capture.devices),
        capture.record.clone(),
    );
    let make: fn(FrameSize) -> Result<garim_vcam::fake::FakeCamera, StageError> =
        plain_transport_fn;
    let source = source(capture, Ok(files_that_do_not_load()), make);
    (source, arrivals, list, record)
}

/// Whether the last start failed with capture `kind`.
fn start_failed_with(view: &LoopView, kind: CaptureErrorKind) -> bool {
    view.start_error
        .is_some_and(|failed| failed.error.stage == Stage::Capture(kind))
}

#[test]
fn a_camera_that_arrives_restarts_a_start_that_found_none() {
    let (source, arrivals, list, record) = source_with_arrivals(TestCapture {
        devices: devices(Ok(Vec::new())),
        ..capture()
    });
    let keeper = keeper_over(source);
    wait_until(&keeper, "a start that found no camera", |view| {
        start_failed_with(view, CaptureErrorKind::NoCamera)
    });
    assert_eq!(record.opens(), 0);
    *list.lock().unwrap() = Ok(vec![Device {
        id: FakeCapture::device(),
        name: String::from("Fake camera"),
    }]);
    arrivals.arrive();
    wait_until(&keeper, "running", |view| view.phase == Phase::Running);
    assert_eq!(record.opens(), 1);
}

#[test]
fn an_arrival_while_running_normally_starts_nothing() {
    let (source, arrivals, _, record) = source_with_arrivals(capture());
    let keeper = keeper_over(source);
    wait_until(&keeper, "running", |view| view.phase == Phase::Running);
    let generation = keeper.view().generation;
    arrivals.arrive();
    // The retry is taken on the next turn; one turn is enough to see it
    // ignored, and a second shows nothing was deferred.
    turn(&keeper);
    turn(&keeper);
    assert_eq!(keeper.view().phase, Phase::Running);
    assert_eq!(keeper.view().generation, generation);
    assert_eq!(record.opens(), 1);
    assert_eq!(record.take_reopens(), []);
}

#[test]
fn an_arrival_reaches_a_loop_standing_on_not_found_as_a_device_reopen() {
    let (source, arrivals, _, record) = source_with_arrivals(capture());
    let keeper = keeper_over(source);
    wait_until(&keeper, "running", |view| view.phase == Phase::Running);
    assert!(record.fail(StageError::capture(CaptureErrorKind::NotFound)));
    wait_until(&keeper, "a standing \"not found\"", |view| {
        view.status
            .is_some_and(|status| status.capture_standing == Some(CaptureErrorKind::NotFound))
    });
    assert_eq!(record.take_reopens(), [], "a reopen before any arrival");
    arrivals.arrive();
    turn(&keeper);
    assert_eq!(record.take_reopens(), [ReopenCause::Device]);
}

/// The fake announces nothing at registration, so this passes on any
/// source that does not raise a retry itself while attaching or starting:
/// a "not found" from the open stands, with a device listed, through a
/// turn after it failed.
#[test]
fn devices_present_at_registration_raise_no_retry() {
    let (source, _, _, record) = source_with_arrivals(TestCapture {
        inner: FakeCapture::failing_open(StageError::capture(CaptureErrorKind::NotFound)),
        ..capture()
    });
    let keeper = keeper_over(source);
    wait_until(&keeper, "a start that failed with \"not found\"", |view| {
        start_failed_with(view, CaptureErrorKind::NotFound)
    });
    turn(&keeper);
    assert_eq!(record.opens(), 1);
}

/// A source over `capture` with the fake transport, and its record.
fn source_over(capture: TestCapture) -> (AccessSource, Record) {
    let record = capture.record.clone();
    let make: fn(FrameSize) -> Result<garim_vcam::fake::FakeCamera, StageError> =
        plain_transport_fn;
    (source(capture, Ok(files_that_do_not_load()), make), record)
}

/// A camera system that lists `entries`.
fn listing(entries: Vec<Device>) -> TestCapture {
    TestCapture {
        devices: devices(Ok(entries)),
        ..capture()
    }
}

/// [`listing`], with `default` as the system's preferred camera.
fn listing_with_default(entries: Vec<Device>, default: &Device) -> TestCapture {
    let capture = listing(entries);
    *capture.default.lock().unwrap() = Some(Ok(Some(default.id.clone())));
    capture
}

fn chosen(device: &Device) -> CameraChoice {
    CameraChoice::Chosen {
        id: device.id.clone(),
        name: device.name.clone(),
    }
}

/// Each camera opened so far and what its reopen does when it is gone.
fn opened(record: &Record) -> Vec<(DeviceId, WhenGone)> {
    record
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|(id, request)| (id.clone(), request.when_gone))
        .collect()
}

const NOT_FOUND: StageError = StageError::capture(CaptureErrorKind::NotFound);

/// A start with `choice` over a system that lists `entries`.
fn start_chosen(
    entries: Vec<Device>,
    choice: &CameraChoice,
) -> (Result<Started, StageError>, Record) {
    let (mut source, record) = source_over(listing(entries));
    source.set_camera(choice);
    (start(&mut source), record)
}

/// The system's preferred camera is the second listed, so a source that
/// took the first entry would fail here.
#[test]
fn automatic_opens_the_default_with_open_default() {
    let (first, second) = (named("cam-a", "Desk camera"), named("cam-b", "Room camera"));
    let capture = listing_with_default(vec![first, second.clone()], &second);
    let (mut source, record) = source_over(capture);
    source.set_camera(&CameraChoice::Automatic);
    drop(start(&mut source).expect("the source started"));
    assert_eq!(opened(&record), [(second.id, WhenGone::OpenDefault)]);
    assert_eq!((record.defaults(), record.lists()), (1, 0));
}

#[test]
fn chosen_opens_only_when_id_and_name_both_match_the_listing() {
    let entries = || vec![named("cam-a", "Desk camera"), named("cam-b", "Room camera")];

    let (started, record) = start_chosen(entries(), &chosen(&named("cam-b", "Room camera")));
    drop(started.expect("both match"));
    assert_eq!(
        opened(&record),
        [(named("cam-b", "").id, WhenGone::NotFound)]
    );
    assert_eq!((record.lists(), record.defaults()), (1, 0));

    let renamed = chosen(&named("cam-b", "Old name"));
    let (started, record) = start_chosen(entries(), &renamed);
    assert_eq!(started.err(), Some(NOT_FOUND), "the name changed");
    assert_eq!(record.opens(), 0);

    let other_id = chosen(&named("cam-c", "Room camera"));
    let (started, record) = start_chosen(entries(), &other_id);
    assert_eq!(started.err(), Some(NOT_FOUND), "the id differs");
    assert_eq!(record.opens(), 0);

    let twins = vec![named("cam-a", "Camera"), named("cam-b", "Camera")];
    let (started, record) = start_chosen(twins, &chosen(&named("cam-b", "Camera")));
    drop(started.expect("one of two same-named cameras"));
    assert_eq!(
        opened(&record),
        [(named("cam-b", "").id, WhenGone::NotFound)]
    );
}

#[test]
fn chosen_and_absent_opens_nothing_else() {
    let entries = vec![named("cam-a", "Desk camera"), named("cam-b", "Room camera")];
    let (started, record) = start_chosen(entries, &chosen(&named("gone", "Gone")));
    assert_eq!(started.err(), Some(NOT_FOUND));
    assert_eq!((record.opens(), record.defaults()), (0, 0));
}

#[test]
fn chosen_with_an_empty_listing_is_not_found() {
    let (started, record) = start_chosen(Vec::new(), &chosen(&named("gone", "Gone")));
    assert_eq!(started.err(), Some(NOT_FOUND));
    assert_eq!(record.opens(), 0);
}

#[test]
fn chosen_with_a_failing_listing_returns_the_listing_error_and_opens_nothing() {
    let busy = StageError::capture(CaptureErrorKind::Busy);
    let (mut source, record) = source_over(TestCapture {
        devices: devices(Err(busy)),
        ..capture()
    });
    source.set_camera(&chosen(&named("cam-a", "Desk camera")));
    assert_eq!(start(&mut source).err(), Some(busy));
    assert_eq!(record.opens(), 0);
}

#[test]
fn chosen_with_access_pending_or_refused_lists_and_opens_nothing() {
    for access in [Access::Pending, Access::Refused] {
        let (mut source, script, record) = source_with_access(access);
        source.set_camera(&chosen(&named("cam-a", "Desk camera")));
        assert_eq!(start(&mut source).err(), Some(PERMISSION), "{access:?}");
        assert_eq!(script.requests(), 1);
        assert_eq!((record.lists(), record.opens()), (0, 0), "{access:?}");
    }
}

#[test]
fn automatic_after_a_chosen_camera_opens_the_default_with_open_default() {
    let (first, second) = (named("cam-a", "Desk camera"), named("cam-b", "Room camera"));
    let capture = listing_with_default(vec![first.clone(), second.clone()], &second);
    let (mut source, record) = source_over(capture);
    source.set_camera(&chosen(&first));
    drop(start(&mut source).expect("the chosen start"));
    source.set_camera(&CameraChoice::Automatic);
    drop(start(&mut source).expect("the automatic start"));
    assert_eq!(
        opened(&record),
        [
            (first.id, WhenGone::NotFound),
            (second.id, WhenGone::OpenDefault)
        ]
    );
    assert_eq!((record.defaults(), record.lists()), (1, 1));
}

#[test]
fn set_camera_alone_opens_and_lists_nothing() {
    let (mut source, script, record) = source_with_access(Access::Granted);
    source.set_camera(&chosen(&named("cam-a", "Desk camera")));
    assert_eq!(
        (record.lists(), record.defaults(), record.opens()),
        (0, 0, 0)
    );
    assert_eq!(script.requests(), 0);
}

#[test]
fn no_access_gives_no_list() {
    for access in [Access::Pending, Access::Refused] {
        let (source, script, record) = source_with_access(access);
        assert!(source.cameras().is_none(), "{access:?}");
        assert_eq!((record.lists(), record.defaults()), (0, 0), "{access:?}");
        assert_eq!(script.requests(), 0, "{access:?}");
        assert!(script.status_reads() >= 1, "{access:?}");
    }
}

#[test]
fn granted_with_no_start_yet_gives_a_list() {
    let camera = named("cam-a", "Desk camera");
    let (source, script, record) = listed_source(listing(vec![camera.clone()]));
    let listed = source.cameras().expect("a list");
    assert_eq!(listed.entries, [camera]);
    assert_eq!(listed.default, None);
    assert_eq!(source.access_state(), None, "no start asked");
    assert_eq!((record.opens(), script.requests()), (0, 0));
}

/// A source over `capture` with access `Granted`, the handle that scripts
/// access, and the record.
fn listed_source(capture: TestCapture) -> (AccessSource, FakeAccess, Record) {
    let script = capture.inner.access();
    script.set(Access::Granted);
    let (source, record) = source_over(capture);
    (source, script, record)
}

#[test]
fn granted_and_an_empty_listing_gives_an_empty_list() {
    let (source, _, record) = listed_source(listing(Vec::new()));
    let listed = source.cameras().expect("a list");
    assert!(listed.entries.is_empty());
    assert_eq!(listed.default, None);
    assert_eq!(record.defaults(), 0);
}

/// The scripted default is not the first entry, so a source that put the
/// first entry as the default would fail here.
#[test]
fn the_default_is_resolved_only_with_two_or_more_cameras() {
    let (first, second) = (named("cam-a", "Desk camera"), named("cam-b", "Room camera"));
    let (alone, _, record) = listed_source(listing_with_default(vec![first.clone()], &second));
    let listed = alone.cameras().expect("a list of one");
    assert_eq!(listed.default, None);
    assert_eq!(record.defaults(), 0);

    let both = vec![first, second.clone()];
    let (source, _, record) = listed_source(listing_with_default(both, &second));
    let listed = source.cameras().expect("a list of two");
    assert_eq!(listed.default, Some(second.id));
    assert_eq!(record.defaults(), 1);
}

#[test]
fn a_failing_default_still_gives_the_entries() {
    let entries = vec![named("cam-a", "Desk camera"), named("cam-b", "Room camera")];
    let capture = listing(entries.clone());
    *capture.default.lock().unwrap() = Some(Err(StageError::capture(CaptureErrorKind::Busy)));
    let (source, _, _) = listed_source(capture);
    let listed = source.cameras().expect("a list");
    assert_eq!(listed.entries, entries);
    assert_eq!(listed.default, None);
}

#[test]
fn a_failing_listing_gives_no_list() {
    let (source, _, record) = listed_source(TestCapture {
        devices: devices(Err(StageError::capture(CaptureErrorKind::Busy))),
        ..capture()
    });
    assert!(source.cameras().is_none());
    assert_eq!(record.lists(), 1);
}

/// The live status is read, not the source's own word from its last
/// start: access withdrawn after a granted start gives no list.
#[test]
fn a_refusal_after_a_granted_start_gives_no_list() {
    let (mut source, script, record) = source_with_access(Access::Granted);
    drop(start(&mut source).expect("the source started"));
    script.set(Access::Refused);
    let (lists, requests) = (record.lists(), script.requests());
    assert!(source.cameras().is_none());
    assert_eq!((record.lists(), script.requests()), (lists, requests));
}

/// A match that looked for the id on any entry and the name on any entry
/// would open `cam-a` here.
#[test]
fn chosen_with_the_id_of_one_entry_and_the_name_of_another_is_not_found() {
    let entries = vec![named("cam-a", "Desk camera"), named("cam-b", "Room camera")];
    let (started, record) = start_chosen(entries, &chosen(&named("cam-a", "Room camera")));
    assert_eq!(started.err(), Some(NOT_FOUND));
    assert_eq!(record.opens(), 0);
}

#[test]
fn chosen_name_is_matched_exactly() {
    for name in ["room camera", "Room camera ", "Room  camera"] {
        let entries = vec![named("cam-b", "Room camera")];
        let (started, record) = start_chosen(entries, &chosen(&named("cam-b", name)));
        assert_eq!(started.err(), Some(NOT_FOUND), "{name:?}");
        assert_eq!(record.opens(), 0, "{name:?}");
    }
}

/// The choice reaches the source through the keeper: an arrival that does
/// not bring the chosen camera opens nothing, and the one that does opens
/// that camera alone.
#[test]
fn a_chosen_camera_that_arrives_is_opened_and_no_other() {
    let desk = named("cam-a", "Desk camera");
    let room = named("cam-b", "Room camera");
    let (source, arrivals, list, record) = source_with_arrivals(listing(vec![desk.clone()]));
    let keeper = Keeper::spawn_choosing(
        Box::new(source),
        UserSettings::default().pipeline(false),
        chosen(&room),
    )
    .unwrap();
    wait_until(&keeper, "a start that found the camera gone", |view| {
        start_failed_with(view, CaptureErrorKind::NotFound)
    });
    assert_eq!(record.opens(), 0);

    let lists = record.lists();
    arrivals.arrive();
    // The retry's start lists again; a turn with no start would prove nothing.
    for _ in 0..20 {
        if record.lists() > lists {
            break;
        }
        turn(&keeper);
    }
    assert!(record.lists() > lists, "the arrival started nothing");
    assert_eq!(record.opens(), 0);

    *list.lock().unwrap() = Ok(vec![desk, room.clone()]);
    arrivals.arrive();
    wait_until(&keeper, "running", |view| view.phase == Phase::Running);
    assert_eq!(opened(&record), [(room.id, WhenGone::NotFound)]);
    assert_eq!(record.defaults(), 0);
}

/// The status an access handle said at each call of its wake.
type Seen = Arc<Mutex<Vec<Access>>>;

/// A wake for `AccessHandle::set_wake`, and the status `handle` said at
/// each of its calls.
fn counted_wake(handle: &garim_app::source::AccessHandle) -> (Arc<dyn Fn() + Send + Sync>, Seen) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (reader, record) = (handle.clone(), Arc::clone(&seen));
    let wake = Arc::new(move || record.lock().unwrap().push(reader.status()));
    (wake, seen)
}

#[test]
fn the_access_handle_reads_the_status_without_prompting() {
    for access in [Access::Pending, Access::Refused, Access::Granted] {
        let (source, script, record) = source_with_access(access);
        let handle = source.access_handle();
        assert_eq!(handle.status(), access);
        assert_eq!((script.requests(), script.status_reads()), (0, 1));
        assert_eq!((record.lists(), record.opens()), (0, 0));
    }
}

#[test]
fn a_request_on_a_pending_question_asks_once_and_a_second_asks_nothing_new() {
    let (source, script, record) = source_with_access(Access::Pending);
    let handle = source.access_handle();
    let (wake, seen) = counted_wake(&handle);
    handle.set_wake(wake);
    handle.request();
    handle.clone().request();
    assert_eq!(
        script.requests(),
        1,
        "the prompt is up: nothing new is asked"
    );
    script.answer(true);
    // One kept answer, so one grant counted and one wake.
    assert_eq!(*seen.lock().unwrap(), [Access::Granted]);
    // Decided now: a further request asks nothing.
    handle.request();
    assert_eq!(script.requests(), 1);
    assert_eq!((record.lists(), record.opens()), (0, 0));
}

#[test]
fn a_request_on_a_decided_status_asks_nothing() {
    for access in [Access::Granted, Access::Refused] {
        let (source, script, _) = source_with_access(access);
        let handle = source.access_handle();
        let (wake, seen) = counted_wake(&handle);
        handle.set_wake(wake);
        handle.request();
        assert_eq!(script.requests(), 0);
        assert!(seen.lock().unwrap().is_empty(), "nothing was answered");
    }
}

#[test]
fn a_grant_through_the_access_handle_releases_a_standing_reader_count() {
    let (source, readers, script, record) = demanding_source(Access::Pending);
    let handle = source.access_handle();
    readers.set(ReaderCount::Known(1));
    assert_eq!(source.readers(), Some(ReaderCount::Unknown));
    handle.request();
    assert_eq!(
        source.readers(),
        Some(ReaderCount::Unknown),
        "not answered yet"
    );
    script.answer(true);
    assert_eq!(source.readers(), Some(ReaderCount::Known(1)));
    assert_eq!(
        script.status_reads(),
        2,
        "the arrival's read and the request's"
    );
    assert_eq!((script.requests(), record.opens()), (1, 0));
}

#[test]
fn a_refusal_through_the_access_handle_releases_nothing() {
    let (source, readers, script, _) = demanding_source(Access::Pending);
    let handle = source.access_handle();
    readers.set(ReaderCount::Known(1));
    assert_eq!(source.readers(), Some(ReaderCount::Unknown));
    handle.request();
    script.answer(false);
    assert_eq!(handle.status(), Access::Refused);
    assert_eq!(source.readers(), Some(ReaderCount::Unknown));
}

#[test]
fn the_wake_is_called_after_the_answer_and_never_the_retry_hook() {
    let (source, script, _) = source_with_access(Access::Pending);
    let (hook, retries) = counted_hook();
    source.on_access_answered(hook);
    let handle = source.access_handle();
    let (wake, seen) = counted_wake(&handle);
    handle.set_wake(wake);
    handle.request();
    assert!(seen.lock().unwrap().is_empty(), "no answer yet");
    script.answer(false);
    // The wake ran once, and the status it read was already the answer.
    assert_eq!(*seen.lock().unwrap(), [Access::Refused]);
    assert_eq!(retries.load(Ordering::SeqCst), 0);
}

#[test]
fn the_handle_does_not_write_the_sources_access_state() {
    for granted in [true, false] {
        let (source, script, _) = source_with_access(Access::Pending);
        let handle = source.access_handle();
        handle.request();
        script.answer(granted);
        assert_eq!(source.access_state(), None, "no start asked");
    }
}

/// A camera system that says `Pending` when read and `Granted` when
/// asked, as one whose question was answered between the two calls; it
/// lists and opens nothing.
#[derive(Clone)]
struct AnsweredMeanwhile {
    requests: Arc<AtomicUsize>,
}

impl garim_capture::Capture for AnsweredMeanwhile {
    type Camera = ();

    fn devices(&self) -> Result<Vec<Device>, StageError> {
        Ok(Vec::new())
    }

    fn formats(&self, _: &DeviceId) -> Result<Vec<garim_capture::DeviceFormat>, StageError> {
        Ok(Vec::new())
    }

    fn open(
        &self,
        _: &DeviceId,
        _: CaptureRequest,
    ) -> Result<((), Vec<garim_capture::FrameReceiver>), StageError> {
        Err(StageError::capture(CaptureErrorKind::Other))
    }

    fn access_status(&self) -> Access {
        Access::Pending
    }

    /// Answered already: the callback is dropped unused, as the trait says.
    fn request_access(&self, on_answer: Box<dyn FnOnce(bool) + Send>) -> Access {
        drop(on_answer);
        self.requests.fetch_add(1, Ordering::SeqCst);
        Access::Granted
    }
}

#[test]
fn a_request_answered_at_once_counts_one_grant_and_wakes() {
    // Answered inside the request: the callback runs, and counts.
    let (source, readers, script, _) = demanding_source(Access::Pending);
    script.answer_inside_the_request(true);
    let handle = source.access_handle();
    let (wake, seen) = counted_wake(&handle);
    handle.set_wake(wake);
    readers.set(ReaderCount::Known(1));
    assert_eq!(source.readers(), Some(ReaderCount::Unknown));
    handle.request();
    assert_eq!(*seen.lock().unwrap(), [Access::Granted]);
    assert_eq!(source.readers(), Some(ReaderCount::Known(1)));
    // Answered before the request: no callback, the return counts.
    let asked = Arc::new(AtomicUsize::new(0));
    let capture = AnsweredMeanwhile {
        requests: Arc::clone(&asked),
    };
    let make: fn(FrameSize) -> Result<garim_vcam::fake::FakeCamera, StageError> =
        plain_transport_fn;
    let (watch, readers) = leaked_watch();
    let source =
        garim_app::source::Source::from_parts(capture, Err(DETECT_FATAL), Err(DETECT_FATAL), make)
            .with_reader_watch(watch)
            .with_reader_demand(true);
    let handle = source.access_handle();
    let (hook, woken) = counted_hook();
    handle.set_wake(hook);
    readers.set(ReaderCount::Known(1));
    assert_eq!(source.readers(), Some(ReaderCount::Unknown));
    handle.request();
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(woken.load(Ordering::SeqCst), 1);
    assert_eq!(
        source.readers(),
        Some(ReaderCount::Known(1)),
        "the grant counted"
    );
    // Not in flight after a decided return: the next request asks again.
    handle.request();
    assert_eq!(asked.load(Ordering::SeqCst), 2);
}

// --- the gate (ADR-0012, amendment of 2026-12-08, "No device call before
// the answer") -------------------------------------------------------------

/// The error the recording source's `start` returns: what a source made
/// after the gate opened fails with, handed on as `start`'s error.
const MADE_SOURCE_FAILS: StageError = StageError {
    stage: Stage::Capture(CaptureErrorKind::Other),
    recovery: Recovery::Restart,
};

/// What the gate did to the source it made, in order.
type Calls = Arc<Mutex<Vec<String>>>;

/// A source that records every call; its `start` fails with
/// [`MADE_SOURCE_FAILS`], so no loop and no camera exist.
struct Recording {
    calls: Calls,
}

impl Recording {
    fn note(&self, call: impl Into<String>) {
        self.calls.lock().unwrap().push(call.into());
    }
}

/// What the recording source's `start_while` returns when its question
/// says no: not [`MADE_SOURCE_FAILS`], so a row tells the two apart.
const RECORDING_TOLD_NO: StageError = StageError {
    stage: Stage::Capture(CaptureErrorKind::Busy),
    recovery: Recovery::Restart,
};

impl LoopSource for Recording {
    fn start(&mut self, _: garim_app::pipeline::Settings) -> Result<Started, StageError> {
        self.note("start");
        Err(MADE_SOURCE_FAILS)
    }

    /// Notes "start", as `start` does, and asks `wanted` once:
    /// [`MADE_SOURCE_FAILS`] on a yes, [`RECORDING_TOLD_NO`] on a no.
    fn start_while(
        &mut self,
        _: garim_app::pipeline::Settings,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Started, StageError> {
        self.note("start");
        Err(if wanted() {
            MADE_SOURCE_FAILS
        } else {
            RECORDING_TOLD_NO
        })
    }

    /// Notes "left behind" and hands back an ending.
    fn left_behind(&mut self, now: Instant) -> Option<Box<dyn Ending>> {
        self.note("left behind");
        Some(an_ending(now))
    }

    fn attach(&mut self, _: garim_app::keeper::RetryHandle) {
        self.note("attach");
    }

    fn access(&self) -> Option<Access> {
        Some(Access::Granted)
    }

    fn readers(&self) -> Option<ReaderCount> {
        Some(ReaderCount::Known(3))
    }

    fn set_camera(&mut self, camera: &CameraChoice) {
        let what = match camera {
            CameraChoice::Automatic => "camera automatic",
            CameraChoice::Chosen { .. } => "camera chosen",
        };
        self.note(what);
    }

    fn cameras(&self) -> Option<garim_app::keeper::Listing> {
        Some(garim_app::keeper::Listing {
            entries: Vec::new(),
            default: None,
        })
    }
}

fn record_demand(source: &mut Recording, on: bool) {
    source.note(format!("demand {on}"));
}

type Gate = garim_app::source::Gate<Recording>;

/// The fake driver setup's control set to a held gate: the extension not in
/// place, so the camera system may not be made. The fake starts with both
/// `true`, so every test of a held gate says so here, explicitly.
fn hold(control: &garim_vcam::fake::FakeDriverSetup) {
    control.set_in_place(false);
    control.set_may_open(false);
}

/// The control set to an open gate: the step ended and the extension in
/// place, as the real driver reports it then.
fn open(control: &garim_vcam::fake::FakeDriverSetup) {
    control.end_step();
    control.set_in_place(true);
    control.set_may_open(true);
}

/// A fake driver setup that holds the gate, and its control.
fn held_setup() -> (
    garim_vcam::DriverSetupHandle,
    Arc<garim_vcam::fake::FakeDriverSetup>,
) {
    let (handle, control) = garim_vcam::fake::driver_setup();
    hold(&control);
    (handle, Arc::new(control))
}

/// A gate over a [`Recording`]: the gate, the fake driver setup's control,
/// the calls (each `make` notes "make" with the setup's waits so far), and
/// the access script of its handle. With `ended` the step has ended and
/// the gate is open from the start; otherwise the gate is held.
struct Gated {
    gate: Gate,
    setup: Arc<garim_vcam::fake::FakeDriverSetup>,
    calls: Calls,
    access: FakeAccess,
    record: Record,
}

fn gated(ended: bool, access: Access) -> Gated {
    let (handle, control) = held_setup();
    if ended {
        open(&control);
    }
    let (source, script, record) = source_with_access(access);
    let calls = Calls::default();
    let (for_make, waits) = (Arc::clone(&calls), Arc::clone(&control));
    let make = move || {
        for_make
            .lock()
            .unwrap()
            .push(format!("make after {} waits", waits.waits()));
        Recording { calls: for_make }
    };
    let gate = Gate::from_parts(handle, true, source.access_handle(), make, record_demand);
    Gated {
        gate,
        setup: control,
        calls,
        access: script,
        record,
    }
}

fn calls(gated: &Gated) -> Vec<String> {
    gated.calls.lock().unwrap().clone()
}

#[test]
fn the_gate_makes_no_source_before_the_step_has_ended() {
    let mut gated = gated(false, Access::Granted);
    gated.gate.set_camera(&CameraChoice::Automatic);
    let _ = gated.gate.readers();
    let _ = gated.gate.cameras();
    let _ = gated.gate.access();
    gated.gate.access_handle().request();
    assert_eq!(calls(&gated), [] as [String; 0]);
    assert_eq!(gated.setup.waits(), 0, "only start waits");
    assert_eq!((gated.record.lists(), gated.record.opens()), (0, 0));
}

#[test]
fn before_the_step_ends_cameras_readers_and_access_answer_none() {
    let gated = gated(false, Access::Granted);
    assert_eq!(gated.gate.readers(), None);
    assert!(gated.gate.cameras().is_none());
    assert_eq!(gated.gate.access(), None);
}

#[test]
fn start_waits_for_the_step_then_makes_the_source_once_and_hands_on_one_start() {
    let mut gated = gated(false, Access::Granted);
    // What the driver says once the step it waits for has ended with the
    // extension in place; the fake's wait cannot change it by itself.
    gated.setup.set_may_open(true);
    assert_eq!(start(&mut gated.gate).err(), Some(MADE_SOURCE_FAILS));
    assert_eq!(gated.setup.waits(), 1);
    assert_eq!(
        calls(&gated),
        [
            "make after 1 waits",
            "demand false",
            "camera automatic",
            "start"
        ]
    );
}

#[test]
fn a_gate_whose_step_never_ends_opens_at_the_bound() {
    // The fake's wait answers at once that the step has not ended: the
    // bound passed, and the driver's snapshot then says the camera system
    // may be made (its clock exit). The source is made and started.
    let mut gated = gated(false, Access::Granted);
    gated.setup.set_may_open(true);
    assert_eq!(start(&mut gated.gate).err(), Some(MADE_SOURCE_FAILS));
    assert_eq!(gated.setup.waits(), 1);
    assert!(calls(&gated).contains(&"start".to_owned()));
    assert_eq!(gated.gate.readers(), Some(ReaderCount::Known(3)));
}

#[test]
fn a_made_sources_failing_start_is_the_gates_error_every_time() {
    let mut gated = gated(true, Access::Granted);
    for _ in 0..2 {
        assert_eq!(start(&mut gated.gate).err(), Some(MADE_SOURCE_FAILS));
    }
}

#[test]
fn a_second_start_makes_nothing_again() {
    let mut gated = gated(false, Access::Granted);
    gated.setup.set_may_open(true);
    let _ = start(&mut gated.gate);
    let _ = start(&mut gated.gate);
    let makes = calls(&gated)
        .iter()
        .filter(|c| c.starts_with("make"))
        .count();
    assert_eq!(makes, 1);
    assert_eq!(gated.setup.waits(), 1, "a made source is not waited for");
}

#[test]
fn gate_hands_the_question_to_the_made_source() {
    let mut gated = gated(true, Access::Granted);
    let asks = Cell::new(0);
    let error = start_asking(&mut gated.gate, &says_no_at(1, &asks)).err();
    assert_eq!(error, Some(RECORDING_TOLD_NO));
    // One ask: the made source's; the gate asks nothing itself.
    assert_eq!(asks.get(), 1);
    assert!(calls(&gated).contains(&"start".to_owned()));
}

#[test]
fn gate_hands_on_what_was_left_behind() {
    let mut gated = gated(false, Access::Granted);
    // An arbitrary origin; no assertion rests on the clock.
    let now = Instant::now();
    assert!(gated.gate.left_behind(now).is_none());
    assert!(
        calls(&gated).is_empty(),
        "nothing made: {:?}",
        calls(&gated)
    );
    open(&gated.setup);
    let _ = start(&mut gated.gate);
    assert!(gated.gate.left_behind(now).is_some());
    assert!(calls(&gated).contains(&"left behind".to_owned()));
}

#[test]
fn a_make_that_panicked_fails_every_later_start_output_fatal() {
    let (handle, control) = held_setup();
    let (source, _, _) = source_with_access(Access::Granted);
    let make = || -> Recording { panic!("a make that panics") };
    let mut gate = Gate::from_parts(handle, false, source.access_handle(), make, record_demand);
    control.set_may_open(true);
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| start(&mut gate)));
    assert!(panicked.is_err(), "the panic reaches the keeper");
    assert_eq!(start(&mut gate).err(), Some(OUTPUT_FATAL));
    assert_eq!(gate.readers(), None);
}

#[test]
fn the_keepers_retry_handle_reaches_the_made_source() {
    let gated = gated(false, Access::Granted);
    gated.setup.set_may_open(true);
    let calls = Arc::clone(&gated.calls);
    let keeper = Keeper::spawn(
        Box::new(gated.gate),
        UserSettings::default().pipeline(false),
    )
    .unwrap();
    wait_until(&keeper, "the made source's start failed", |view| {
        view.start_error.is_some()
    });
    let calls = calls.lock().unwrap().clone();
    let attach = calls.iter().position(|c| c == "attach");
    let start = calls.iter().position(|c| c == "start");
    assert!(attach.is_some() && attach < start, "{calls:?}");
}

#[test]
fn the_cover_picture_answer_is_there_before_the_gate_opens() {
    let gated = gated(false, Access::Granted);
    assert!(gated.gate.has_whole_frame_picture());
    assert_eq!(calls(&gated), [] as [String; 0]);
}

#[test]
fn once_the_step_has_ended_readers_makes_the_source_without_a_start() {
    let gated = gated(false, Access::Granted);
    assert_eq!(gated.gate.readers(), None);
    open(&gated.setup);
    assert_eq!(gated.gate.readers(), Some(ReaderCount::Known(3)));
    assert_eq!(
        calls(&gated),
        ["make after 0 waits", "demand false", "camera automatic"]
    );
}

#[test]
fn the_camera_choice_and_reader_demand_reach_the_made_source() {
    let gated = gated(false, Access::Granted);
    let mut gate = gated.gate.with_reader_demand(true);
    gate.set_camera(&CameraChoice::Chosen {
        id: FakeCapture::device(),
        name: "Desk".to_owned(),
    });
    open(&gated.setup);
    let _ = gate.cameras();
    assert_eq!(
        gated.calls.lock().unwrap().clone(),
        ["make after 0 waits", "demand true", "camera chosen"]
    );
}

#[test]
fn a_gate_whose_step_has_already_ended_makes_the_source_at_construction() {
    let gated = gated(true, Access::Granted);
    assert_eq!(
        calls(&gated),
        ["make after 0 waits", "demand false", "camera automatic"]
    );
    assert_eq!(gated.setup.waits(), 0);
}

#[test]
fn reader_demand_given_after_construction_reaches_a_source_made_at_construction() {
    let gated = gated(true, Access::Granted);
    let gate = gated.gate.with_reader_demand(true);
    assert_eq!(gated.calls.lock().unwrap().last().unwrap(), "demand true");
    drop(gate);
}

#[test]
fn the_access_status_is_read_before_and_after_the_gate_opens_without_making_the_source() {
    let gated = gated(false, Access::Refused);
    let handle = gated.gate.access_handle();
    assert_eq!(handle.status(), Access::Refused);
    assert_eq!(calls(&gated), [] as [String; 0]);
    open(&gated.setup);
    let _ = gated.gate.readers();
    gated.access.set(Access::Granted);
    assert_eq!(handle.status(), Access::Granted);
    assert_eq!((gated.record.lists(), gated.record.opens()), (0, 0));
}

#[test]
fn an_access_request_before_the_gate_opens_is_issued_once_when_it_opens() {
    let gated = gated(false, Access::Pending);
    let handle = gated.gate.access_handle();
    handle.request();
    handle.clone().request();
    assert_eq!(gated.access.requests(), 0, "remembered, not made");
    open(&gated.setup);
    let _ = gated.gate.readers();
    assert_eq!(gated.access.requests(), 1);
    let _ = gated.gate.readers();
    assert_eq!(gated.access.requests(), 1);
}

#[test]
fn no_access_request_is_issued_when_the_gate_opens_if_none_was_made() {
    let gated = gated(false, Access::Pending);
    open(&gated.setup);
    let _ = gated.gate.readers();
    assert_eq!(gated.access.requests(), 0);
}

#[test]
fn an_access_request_after_the_gate_opened_is_issued_at_once() {
    let gated = gated(true, Access::Pending);
    gated.gate.access_handle().request();
    assert_eq!(gated.access.requests(), 1);
}

#[test]
fn a_grant_through_the_handle_before_the_gate_opened_counts_for_the_made_sources_guard() {
    let (handle, control) = held_setup();
    let (watch, readers) = leaked_watch();
    // The handle exists before the source and asks through its own copy of
    // the camera system; the source made later has its own counter until
    // it shares the handle's.
    let (first, asked, _) = source_with_access(Access::Pending);
    let access = first.access_handle();
    let (made, _, _) = source_with_access(Access::Pending);
    let make = {
        let access = access.clone();
        move || {
            made.with_reader_watch(watch)
                .with_reader_demand(true)
                .sharing_grants_with(&access)
        }
    };
    let gate = garim_app::source::Gate::from_parts(handle, false, access, make, |_, _| {});
    gate.access_handle().request();
    readers.set(ReaderCount::Known(1));
    open(&control);
    // The gate opens: the remembered request is made, and the source,
    // made now, reads the reader's arrival before any grant.
    assert_eq!(gate.readers(), Some(ReaderCount::Unknown));
    assert_eq!(asked.requests(), 1);
    asked.answer(true);
    assert_eq!(gate.readers(), Some(ReaderCount::Known(1)));
}

/// A held gate whose `make` panics, over a camera system whose access says
/// `access`: the gate, the setup's control and the access script.
fn gate_whose_make_panics(
    access: Access,
) -> (Gate, Arc<garim_vcam::fake::FakeDriverSetup>, FakeAccess) {
    let (handle, control) = held_setup();
    let (source, script, _) = source_with_access(access);
    let make = || -> Recording { panic!("a make that panics") };
    let gate = Gate::from_parts(handle, false, source.access_handle(), make, record_demand);
    (gate, control, script)
}

#[test]
fn a_request_remembered_before_a_make_that_panicked_is_still_made() {
    let (gate, control, script) = gate_whose_make_panics(Access::Pending);
    gate.access_handle().request();
    open(&control);
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| gate.readers()));
    assert!(made.is_err(), "the panic reaches the keeper");
    assert_eq!(script.requests(), 1);
}

#[test]
fn a_start_after_a_make_that_panicked_waits_no_more() {
    let (mut gate, control, _) = gate_whose_make_panics(Access::Granted);
    control.set_may_open(true);
    let first = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| start(&mut gate)));
    assert!(first.is_err());
    assert_eq!(start(&mut gate).err(), Some(OUTPUT_FATAL));
    assert_eq!(control.waits(), 1, "only the first start waited");
}

#[test]
fn the_remembered_access_request_is_made_when_the_gate_opens() {
    let (handle, control) = held_setup();
    control.end_step();
    let (source, script, _) = source_with_access(Access::Pending);
    let at_make = Arc::new(Mutex::new(None));
    let (seen, asked) = (Arc::clone(&at_make), script.clone());
    let calls = Calls::default();
    let make = move || {
        *seen.lock().unwrap() = Some(asked.requests());
        Recording { calls }
    };
    let mut gate = Gate::from_parts(handle, false, source.access_handle(), make, record_demand);
    gate.access_handle().request();
    assert_eq!(start(&mut gate).err(), Some(HELD));
    assert_eq!(script.requests(), 0, "held: remembered, not made");
    control.set_in_place(true);
    control.set_may_open(true);
    assert_eq!(start(&mut gate).err(), Some(MADE_SOURCE_FAILS));
    assert_eq!(script.requests(), 1);
    // The gate opens the handle before it makes the source, so the request
    // is made before the made source's start.
    assert_eq!(*at_make.lock().unwrap(), Some(1));
}

// --- the gate held until the extension is in place (ADR-0012) -------------

/// A start while the gate is held: the gate's own error, `Output`,
/// `WaitForDevice`.
const HELD: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::WaitForDevice,
};

/// A keeper's own source that only counts its starts, each of which fails
/// `HELD`: an `Output` error, which only a `User` retry re-arms (the
/// keeper's `rearms`). Its retry handle is handed out through `handle`.
struct Probe {
    starts: Arc<AtomicUsize>,
    handle: mpsc::Sender<garim_app::keeper::RetryHandle>,
}

impl LoopSource for Probe {
    fn start(&mut self, _: garim_app::pipeline::Settings) -> Result<Started, StageError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        Err(HELD)
    }

    fn attach(&mut self, retry: garim_app::keeper::RetryHandle) {
        let _ = self.handle.send(retry);
    }

    fn access(&self) -> Option<Access> {
        None
    }

    fn readers(&self) -> Option<ReaderCount> {
        None
    }

    fn set_camera(&mut self, _: &CameraChoice) {}

    fn cameras(&self) -> Option<garim_app::keeper::Listing> {
        None
    }
}

/// A real keeper's retry handle and a count of the `User` retries made
/// through it: the keeper stands on its probe's failed start, so each
/// `User` retry taken on a turn starts the probe once more, and nothing
/// else does.
struct UserRetries {
    keeper: Keeper,
    starts: Arc<AtomicUsize>,
    handle: garim_app::keeper::RetryHandle,
}

impl UserRetries {
    fn new() -> UserRetries {
        let starts = Arc::new(AtomicUsize::new(0));
        let (send, handle) = mpsc::channel();
        let probe = Probe {
            starts: Arc::clone(&starts),
            handle: send,
        };
        let keeper =
            Keeper::spawn(Box::new(probe), UserSettings::default().pipeline(false)).unwrap();
        wait_until(&keeper, "the probe's first start failed", |view| {
            view.start_error.is_some()
        });
        let handle = handle.recv_timeout(GUARD).unwrap();
        UserRetries {
            keeper,
            starts,
            handle,
        }
    }

    /// The `User` retries taken so far. Two turns: the first takes a retry
    /// made before it, the second shows that nothing more was deferred.
    fn count(&self) -> usize {
        turn(&self.keeper);
        turn(&self.keeper);
        self.starts.load(Ordering::SeqCst) - 1
    }
}

#[test]
fn nothing_is_made_while_the_extension_is_not_in_place() {
    let mut gated = gated(false, Access::Pending);
    gated.setup.end_step();
    let snapshot = gated.gate.driver_setup().snapshot();
    assert!(!snapshot.may_open && !snapshot.in_place);
    gated.gate.access_handle().request();
    assert_eq!(start(&mut gated.gate).err(), Some(HELD));
    assert_eq!(gated.gate.readers(), None);
    assert!(gated.gate.cameras().is_none());
    assert_eq!(start(&mut gated.gate).err(), Some(HELD));
    assert_eq!(calls(&gated), [] as [String; 0], "the make never ran");
    assert_eq!(gated.access.requests(), 0, "the remembered request waits");
    assert_eq!((gated.record.lists(), gated.record.opens()), (0, 0));
}

#[test]
fn a_held_start_fails_held_and_does_not_wait_for_in_place() {
    let mut gated = gated(false, Access::Granted);
    // The step has not ended: the start waits for it (the fake answers at
    // once that it did not end) and then fails, with no wait for "in place".
    assert_eq!(start(&mut gated.gate).err(), Some(HELD));
    assert_eq!(gated.setup.waits(), 1, "the launch step's wait only");
    gated.setup.end_step();
    assert_eq!(start(&mut gated.gate).err(), Some(HELD));
    assert_eq!(gated.setup.waits(), 1, "an ended step is not waited for");
    assert_eq!(calls(&gated), [] as [String; 0]);
}

#[test]
fn the_gate_opens_when_may_open_turns_true_and_asks_for_the_start_it_refused() {
    let retries = UserRetries::new();
    let mut gated = gated(false, Access::Granted);
    gated.setup.end_step();
    gated.gate.attach(retries.handle.clone());
    assert_eq!(start(&mut gated.gate).err(), Some(HELD));
    assert_eq!(gated.gate.readers(), None);
    assert_eq!(retries.count(), 0, "held: nothing asked yet");
    gated.setup.set_in_place(true);
    gated.setup.set_may_open(true);
    assert_eq!(gated.gate.readers(), Some(ReaderCount::Known(3)));
    let _ = gated.gate.readers();
    let _ = gated.gate.cameras();
    let makes = calls(&gated)
        .iter()
        .filter(|c| c.starts_with("make"))
        .count();
    assert_eq!(makes, 1);
    assert_eq!(retries.count(), 1, "one User retry for the refused start");
}

#[test]
fn a_make_with_no_refused_start_counts_no_retry() {
    let retries = UserRetries::new();
    let mut gated = gated(false, Access::Granted);
    gated.gate.attach(retries.handle.clone());
    open(&gated.setup);
    assert_eq!(gated.gate.readers(), Some(ReaderCount::Known(3)));
    assert_eq!(retries.count(), 0);
}

#[test]
fn a_start_that_succeeds_after_a_held_one_counts_no_retry() {
    let retries = UserRetries::new();
    let mut gated = gated(false, Access::Granted);
    gated.setup.end_step();
    gated.gate.attach(retries.handle.clone());
    assert_eq!(start(&mut gated.gate).err(), Some(HELD));
    gated.setup.set_in_place(true);
    gated.setup.set_may_open(true);
    assert_eq!(start(&mut gated.gate).err(), Some(MADE_SOURCE_FAILS));
    assert!(calls(&gated).contains(&"start".to_owned()), "made, started");
    let _ = gated.gate.readers();
    assert_eq!(retries.count(), 0);
}

#[test]
fn an_ordinary_launch_first_start_is_not_held() {
    let retries = UserRetries::new();
    let mut gated = gated(false, Access::Granted);
    gated.gate.attach(retries.handle.clone());
    // The launch step ends with the extension in place before the first
    // start, as on a Mac whose extension is already approved.
    open(&gated.setup);
    assert_eq!(start(&mut gated.gate).err(), Some(MADE_SOURCE_FAILS));
    assert!(calls(&gated).contains(&"start".to_owned()), "made, started");
    assert_eq!(retries.count(), 0);
}

#[test]
fn the_gate_follows_may_open() {
    let gated = gated(false, Access::Granted);
    gated.setup.end_step();
    assert_eq!(gated.gate.readers(), None, "may not open: nothing");
    gated.setup.set_may_open(true);
    assert_eq!(gated.gate.readers(), Some(ReaderCount::Known(3)), "made");
    gated.setup.set_may_open(false);
    gated.setup.set_in_place(false);
    assert_eq!(
        gated.gate.readers(),
        Some(ReaderCount::Known(3)),
        "an open gate stays open"
    );
    assert!(gated.gate.cameras().is_some());
}

/// The lines of the function whose signature line starts with `signature`
/// in `text`, up to the first line that is `closing` (its brace at the
/// signature's indentation), with every comment line dropped, joined with
/// LF.
fn body_of(text: &str, signature: &str, closing: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|line| line.starts_with(signature))
        .unwrap_or_else(|| panic!("source.rs has a line starting with `{signature}`"));
    let length = lines[start..]
        .iter()
        .position(|line| *line == closing)
        .unwrap_or_else(|| panic!("`{signature}` has no closing `{closing}`"));
    lines[start..start + length]
        .iter()
        .filter(|line| !line.trim_start().starts_with("//"))
        .copied()
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn real_source_shares_its_handles_grants_and_follows_its_watch() {
    let text = include_str!("../src/source.rs").replace("\r\n", "\n");
    for text in [text.clone(), text.replace('\n', "\r\n")] {
        let open_real = body_of(&text, "fn open_real(", "}");
        assert!(
            open_real.contains(".sharing_grants_with(access)"),
            "{open_real}"
        );
        assert!(open_real.contains("follow_watch(watch)"), "{open_real}");
        // The gate's handle and the one `open_real` shares are clones of
        // the one `access` that `gated` is given.
        let gated = body_of(&text, "fn gated(", "}");
        let lines: Vec<&str> = gated.lines().map(str::trim).collect();
        for line in [
            "let (follow, shared) = (setup.clone(), access.clone());",
            "move || open_real(paths, artwork, &follow, &shared),",
        ] {
            assert!(lines.contains(&line), "{line} not in {gated}");
        }
        let handed = lines
            .windows(2)
            .any(|pair| pair == ["whole_frame_picture,", "access,"]);
        assert!(handed, "the gate is not given `access`: {gated}");
        // `gated` makes no handle, and `shared` is bound once: no other
        // handle can stand in for either.
        assert_eq!(gated.matches("access_handle_for(").count(), 0, "{gated}");
        let bindings = lines
            .iter()
            .filter(|line| line.starts_with("let") && line.contains("shared"))
            .count();
        assert_eq!(bindings, 1, "{gated}");
        // Each constructor makes one handle over the unit `SystemCapture`
        // and hands that one to `gated`.
        for signature in ["    pub fn new(", "    pub fn for_camera_start("] {
            let body = body_of(&text, signature, "    }");
            let lines: Vec<&str> = body.lines().map(str::trim).collect();
            assert_eq!(body.matches("access_handle_for(").count(), 1, "{body}");
            assert_eq!(body.matches("let access").count(), 1, "{body}");
            assert!(lines.contains(&"SystemCapture,"), "{body}");
            let to_gated = lines
                .iter()
                .any(|line| line.starts_with("gated(") && line.contains("access,"))
                || lines.windows(3).any(|w| {
                    w[0] == "gated(" && w[1].ends_with("_driver_setup(),") && w[2] == "access,"
                });
            assert!(to_gated, "`gated` is not given `access`: {body}");
            // A fresh grants counter, and asking on before any builder
            // (`for_camera_start` turns it off after, on the shared flag).
            for line in ["Arc::default(),", "Arc::new(AtomicBool::new(true)),"] {
                let count = lines.iter().filter(|l| **l == line).count();
                assert_eq!(count, 1, "{line} in {body}");
            }
        }
    }
}

/// A camera system whose access is pending and whose request panics: the
/// prompt's call failing inside the system's own code.
#[derive(Clone)]
struct AskingPanics;

impl garim_capture::Capture for AskingPanics {
    type Camera = ();

    fn devices(&self) -> Result<Vec<Device>, StageError> {
        Ok(Vec::new())
    }

    fn formats(&self, _: &DeviceId) -> Result<Vec<garim_capture::DeviceFormat>, StageError> {
        Ok(Vec::new())
    }

    fn open(
        &self,
        _: &DeviceId,
        _: CaptureRequest,
    ) -> Result<((), Vec<garim_capture::FrameReceiver>), StageError> {
        Err(StageError::capture(CaptureErrorKind::Other))
    }

    fn access_status(&self) -> Access {
        Access::Pending
    }

    fn request_access(&self, _: Box<dyn FnOnce(bool) + Send>) -> Access {
        panic!("a request that panics");
    }
}

#[test]
fn a_remembered_request_that_panics_as_the_gate_opens_leaves_the_make_in_place() {
    let (handle, control) = held_setup();
    let make: fn(FrameSize) -> Result<garim_vcam::fake::FakeCamera, StageError> =
        plain_transport_fn;
    let asking = garim_app::source::Source::from_parts(
        AskingPanics,
        Err(DETECT_FATAL),
        Err(DETECT_FATAL),
        make,
    );
    let calls = Calls::default();
    let for_make = Arc::clone(&calls);
    let gate = Gate::from_parts(
        handle,
        false,
        asking.access_handle(),
        move || Recording { calls: for_make },
        record_demand,
    );
    gate.access_handle().request();
    open(&control);
    let opened = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| gate.readers()));
    assert!(opened.is_err(), "the request's panic reaches the keeper");
    assert_eq!(
        gate.readers(),
        Some(ReaderCount::Known(3)),
        "the source is still made"
    );
}
