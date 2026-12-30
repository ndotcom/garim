// SPDX-License-Identifier: GPL-3.0-or-later
//! Tear-down, observers, the delegate through the Objective-C runtime, the
//! plane bound's edges and the matrix through the frame path.

use objc2_av_foundation::AVCaptureSessionInterruptionEndedNotification;

use super::log_count::count_warnings;
use super::*;

/// A pixel buffer of `code` whose data pointer is non-null and lies
/// `header` bytes before plane 0, with planes 0 and 1 back to back after
/// it and `data_size` counted from the data pointer.
fn planar_after_header(
    picture: &SourcePicture<'_>,
    code: [u8; 4],
    header: usize,
    data_size: usize,
) -> TestBuffer {
    let planes = planes_of(picture);
    let (width, height) = (
        picture.size.width() as usize,
        picture.size.height() as usize,
    );
    let mut backing = vec![0_u8; header];
    backing.extend_from_slice(&planes[0].0);
    backing.extend_from_slice(&planes[1].0);
    let base = backing.as_mut_ptr();
    let plane0 = base.wrapping_add(header);
    let mut bases = [
        plane0.cast::<c_void>(),
        plane0.wrapping_add(planes[0].0.len()).cast(),
    ];
    let mut widths = [width, width / 2];
    let mut heights = [height, height / 2];
    let mut strides = [planes[0].1, planes[1].1];
    let mut out = ptr::null_mut();
    // SAFETY: every array has two entries; the data pointer and both
    // planes lie in `backing`, which outlives the buffer; no callback.
    let status = unsafe {
        CVPixelBufferCreateWithPlanarBytes(
            None,
            width,
            height,
            u32::from_be_bytes(code),
            base.cast(),
            data_size,
            2,
            NonNull::from(&mut bases).cast(),
            NonNull::from(&mut widths).cast(),
            NonNull::from(&mut heights).cast(),
            NonNull::from(&mut strides).cast(),
            None,
            ptr::null_mut(),
            None,
            NonNull::from(&mut out),
        )
    };
    let buffer = adopt(status, out);
    TestBuffer { buffer, backing }
}

#[test]
fn last_row_padding_outside_data_is_accepted() {
    let picture = bars(Layout::Nv12, size(64, 32), ColourRange::Limited);
    let planes = planes_of(&picture.picture());
    // The data ends at the last byte of plane 1's last row; its padding
    // (24 bytes) lies outside.
    let uv_rows = 16;
    let exact = planes[0].0.len() + planes[1].1 * (uv_rows - 1) + 64;
    let test = planar_buffer(&picture.picture(), *b"420v", Some(exact));
    let locked = LockedPixelBuffer::read_only(&test.buffer).unwrap();
    assert!(locked.plane(0).is_ok());
    assert!(locked.plane(1).is_ok());
}

#[test]
fn planar_descriptor_before_plane0_shortens_bound() {
    let picture = bars(Layout::Nv12, size(64, 32), ColourRange::Limited);
    let planes = planes_of(&picture.picture());
    let header = 64;
    // Counted from the data pointer the size ends one byte before the last
    // byte of plane 1's last row; counted from plane 0 it would reach
    // `header - 1` bytes past it.
    let plane1_read = planes[1].1 * 15 + 64;
    let size_from_base = header + planes[0].0.len() + plane1_read - 1;
    let test = planar_after_header(&picture.picture(), *b"420v", header, size_from_base);
    let locked = LockedPixelBuffer::read_only(&test.buffer).unwrap();
    assert!(locked.plane(0).is_ok());
    assert_eq!(locked.plane(1).err(), Some(other()));
}

#[test]
fn refused_buffers_leave_no_lock_held() {
    test_seams::LOCKS.with(|locks| locks.set(0));
    let picture = bars(Layout::Nv12, size(64, 32), ColourRange::Limited);
    let planes = planes_of(&picture.picture());
    let short = planes[0].0.len() + 8;
    let test = planar_buffer(&picture.picture(), *b"420v", Some(short));
    let marker = FakePicture::marker(Layout::Bgra, size(64, 32));
    let unreadable = packed_buffer(&marker.picture(), 0x18_u32.to_be_bytes());
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    on_pixel_buffer(&shared, &test.buffer, at(1));
    on_pixel_buffer(&shared, &unreadable.buffer, at(2));
    assert_eq!(shared.out_of_bounds.load(Ordering::Relaxed), 1);
    assert_eq!(test_seams::LOCKS.with(Cell::get), 0);
}

/// Posts `name` from `object` with no user info.
fn post(name: &NSNotificationName, object: &AnyObject) {
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: a live name and object.
    unsafe { center.postNotificationName_object_userInfo(name, Some(object), None) };
}

#[test]
fn tear_down_removes_every_observer() {
    let session = new_session();
    let device = NSObject::new();
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    let mut parts = SessionParts::new(session.clone(), Arc::clone(&shared), None);
    autoreleasepool(|_| parts.observers = observe(&session, Some(&device), &shared));
    assert!(Arc::strong_count(&shared) > 2);
    autoreleasepool(|_| parts.tear_down());
    // The test's and `parts`'s own: no observer block holds one any more.
    assert_eq!(Arc::strong_count(&shared), 2);
}

#[test]
fn dropping_running_parts_stops_the_session_and_removes_observers() {
    let session = new_session();
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    let mut parts = SessionParts::new(session.clone(), Arc::clone(&shared), None);
    // SAFETY: methods on a live session with no input; no device is used.
    unsafe { session.startRunning() };
    autoreleasepool(|_| parts.observers = observe(&session, None, &shared));
    parts.running = true;
    drop(parts);
    // SAFETY: a getter on a live session.
    assert!(!unsafe { session.isRunning() });
    assert_eq!(Arc::strong_count(&shared), 1);
}

/// Parts as a running reopen leaves them: a started session (no input, no
/// device), observers and a delegate on an output.
fn running_parts(shared: &Arc<Shared>) -> (Retained<AVCaptureSession>, SessionParts) {
    let session = new_session();
    let mut parts = SessionParts::new(session.clone(), Arc::clone(shared), None);
    // SAFETY: methods on a live session with no input; no device is used.
    unsafe { session.startRunning() };
    parts.running = true;
    autoreleasepool(|_| parts.observers = observe(&session, None, shared));
    // SAFETY: a plain constructor.
    let output = unsafe { AVCaptureVideoDataOutput::new() };
    parts.delegate = Some(set_delegate(&output, shared));
    (session, parts)
}

#[test]
fn stop_session_twice_is_safe() {
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    let (session, mut parts) = running_parts(&shared);
    autoreleasepool(|_| parts.stop_session());
    autoreleasepool(|_| parts.stop_session());
    assert_eq!(parts.caught, 0);
    // SAFETY: a getter on a live session.
    assert!(!unsafe { session.isRunning() });
    assert!(parts.observers.is_empty() && parts.delegate.is_none());
}

#[test]
fn the_publisher_outlives_a_stop() {
    let _flag = open_flag();
    let (shared, mut receivers) = new_shared(size(64, 32), 2);
    let guard = OpenGuard::acquire().unwrap();
    let (_session, mut parts) = running_parts(&shared);
    parts.open_guard = Some(guard);
    autoreleasepool(|_| parts.stop_session());
    // The one-camera guard is still held, and frames still reach every
    // receiver.
    assert!(OpenGuard::acquire().is_err());
    let picture = bars(Layout::Bgra, size(64, 32), ColourRange::Full);
    let test = packed_buffer(&picture.picture(), *b"BGRA");
    on_pixel_buffer(&shared, &test.buffer, at(1));
    for next in take_all(&mut receivers) {
        assert!(next.is_ok());
    }
    drop(parts);
    assert!(OpenGuard::acquire().is_ok());
}

#[test]
fn tear_down_releases_the_one_camera_guard() {
    let _flag = open_flag();
    let session = new_session();
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    let guard = OpenGuard::acquire().unwrap();
    let mut parts = SessionParts::new(session, shared, Some(guard));
    parts.tear_down();
    assert!(OpenGuard::acquire().is_ok());
}

#[test]
fn tear_down_clears_the_output_delegate() {
    let session = new_session();
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    // SAFETY: a plain constructor.
    let output = unsafe { AVCaptureVideoDataOutput::new() };
    let mut parts = SessionParts::new(session, Arc::clone(&shared), None);
    parts.delegate = Some(set_delegate(&output, &shared));
    // SAFETY: a getter on a live output.
    assert!(unsafe { output.sampleBufferDelegate() }.is_some());
    parts.tear_down();
    // SAFETY: a getter on a live output.
    assert!(unsafe { output.sampleBufferDelegate() }.is_none());
    assert_eq!(parts.caught, 0);
}

#[test]
fn disconnect_notification_reaches_every_receiver_and_sets_the_flag() {
    let session = new_session();
    let device = NSObject::new();
    let (shared, mut receivers) = new_shared(size(64, 32), 2);
    let mut parts = SessionParts::new(session.clone(), Arc::clone(&shared), None);
    parts.observers = observe(&session, Some(&device), &shared);
    // SAFETY: AVFoundation's constant string.
    post(
        unsafe { AVCaptureDeviceWasDisconnectedNotification },
        &device,
    );
    let not_found = StageError::capture(CaptureErrorKind::NotFound);
    for next in take_all(&mut receivers) {
        assert_eq!(next.err(), Some(not_found));
    }
    assert!(shared.disconnected.load(Ordering::Relaxed));
    assert_eq!(check_silence(&shared, shared.serial()), Some(not_found));
}

#[test]
fn interruption_notification_is_busy() {
    let session = new_session();
    let (shared, mut receivers) = new_shared(size(64, 32), 2);
    let mut parts = SessionParts::new(session.clone(), Arc::clone(&shared), None);
    parts.observers = observe(&session, None, &shared);
    // SAFETY: AVFoundation's constant string.
    post(
        unsafe { AVCaptureSessionWasInterruptedNotification },
        &session,
    );
    for next in take_all(&mut receivers) {
        assert_eq!(
            next.err(),
            Some(StageError::capture(CaptureErrorKind::Busy))
        );
    }
}

// --- a camera opened in a capture child: its interruption is reported ------

/// The states a report was given, in order.
type Reported = Arc<Mutex<Vec<ChildState>>>;

/// A report that keeps every state it is given.
fn recording_report() -> (StateReport, Reported) {
    let kept: Reported = Arc::default();
    let into = Arc::clone(&kept);
    let report: StateReport = Arc::new(move |what| into.lock().unwrap().push(what));
    (report, kept)
}

fn reported(kept: &Reported) -> Vec<ChildState> {
    kept.lock().unwrap().clone()
}

/// A child's camera: two receivers, a `Shared` with `report`, observing a
/// fresh session and, when given, `device`.
fn child_camera(
    report: StateReport,
    device: Option<&AnyObject>,
) -> (
    Retained<AVCaptureSession>,
    Arc<Shared>,
    Vec<FrameReceiver>,
    SessionParts,
) {
    let session = new_session();
    let (shared, receivers) = new_reporting_shared(size(64, 32), 2, Some(report));
    let mut parts = SessionParts::new(session.clone(), Arc::clone(&shared), None);
    parts.observers = observe(&session, device, &shared);
    (session, shared, receivers, parts)
}

fn post_interrupted(session: &AVCaptureSession) {
    // SAFETY: AVFoundation's constant string.
    post(
        unsafe { AVCaptureSessionWasInterruptedNotification },
        session,
    );
}

fn post_interruption_ended(session: &AVCaptureSession) {
    // SAFETY: AVFoundation's constant string.
    post(
        unsafe { AVCaptureSessionInterruptionEndedNotification },
        session,
    );
}

fn timeout() -> StageError {
    StageError::capture(CaptureErrorKind::Timeout)
}

/// Every receiver's look finds nothing: no error was put in a mailbox.
fn assert_no_receiver_failed(receivers: &mut [FrameReceiver]) {
    for next in take_all(receivers) {
        assert_eq!(next.err(), Some(timeout()));
    }
}

/// Publishes one bar picture at `millis`.
fn deliver(shared: &Shared, millis: u64) {
    let picture = bars(Layout::Bgra, size(64, 32), ColourRange::Full);
    let test = packed_buffer(&picture.picture(), *b"BGRA");
    on_pixel_buffer(shared, &test.buffer, at(millis));
}

#[test]
fn in_a_child_an_interruption_is_reported_and_no_receiver_fails() {
    let (report, kept) = recording_report();
    let (session, shared, mut receivers, _parts) = child_camera(report, None);
    post_interrupted(&session);
    assert_eq!(reported(&kept), [ChildState::InterruptedBegan]);
    assert_no_receiver_failed(&mut receivers);
    // The note a reopen in the host's process reads is still made.
    assert!(shared.interrupted());
}

#[test]
fn in_a_child_the_end_of_an_interruption_is_reported() {
    let (report, kept) = recording_report();
    let (session, shared, mut receivers, _parts) = child_camera(report, None);
    post_interrupted(&session);
    post_interruption_ended(&session);
    assert_eq!(
        reported(&kept),
        [ChildState::InterruptedBegan, ChildState::InterruptedEnded]
    );
    assert_no_receiver_failed(&mut receivers);
    assert!(!shared.interrupted());
}

#[test]
fn in_a_child_two_interruptions_are_two_reports() {
    let (report, kept) = recording_report();
    let (session, _shared, mut receivers, _parts) = child_camera(report, None);
    post_interrupted(&session);
    post_interrupted(&session);
    assert_eq!(
        reported(&kept),
        [ChildState::InterruptedBegan, ChildState::InterruptedBegan]
    );
    assert_no_receiver_failed(&mut receivers);
}

/// The mailbox keeps one frame, so the first is taken before the
/// notification and the second after it: a child that started a generation
/// of its own would give the second another one.
#[test]
fn in_a_child_a_frame_after_an_interruption_keeps_its_generation() {
    let (report, _kept) = recording_report();
    let (session, shared, mut receivers, _parts) = child_camera(report, None);
    deliver(&shared, 1);
    let before = receivers[0].next_frame(Duration::ZERO).unwrap().stamp();
    post_interrupted(&session);
    deliver(&shared, 2);
    let after = receivers[0].next_frame(Duration::ZERO).unwrap().stamp();
    assert_eq!(after.generation(), before.generation());
    assert_eq!(after.sequence(), before.sequence() + 1);
}

/// The host's own process, the twin of the child's test above: the
/// interruption fails the receivers and the next frame starts a new
/// generation.
#[test]
fn in_the_host_a_frame_after_an_interruption_starts_a_generation() {
    let session = new_session();
    let (shared, mut receivers) = new_shared(size(64, 32), 1);
    let mut parts = SessionParts::new(session.clone(), Arc::clone(&shared), None);
    parts.observers = observe(&session, None, &shared);
    deliver(&shared, 1);
    let before = receivers[0].next_frame(Duration::ZERO).unwrap().stamp();
    post_interrupted(&session);
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).err(),
        Some(StageError::capture(CaptureErrorKind::Busy))
    );
    deliver(&shared, 2);
    let after = receivers[0].next_frame(Duration::ZERO).unwrap().stamp();
    assert_ne!(after.generation(), before.generation());
    assert_eq!(after.sequence(), 0);
}

#[test]
fn in_a_child_a_frame_after_an_interruption_clears_the_note() {
    let (report, _kept) = recording_report();
    let (session, shared, _receivers, _parts) = child_camera(report, None);
    post_interrupted(&session);
    assert!(shared.interrupted());
    deliver(&shared, 1);
    assert!(!shared.interrupted());
}

/// The observers' guard catches the panic: nothing unwinds into the
/// notification centre, and the receivers fail with `Other` (in a real
/// child the neutral loop then ends it with 4).
#[test]
fn in_a_child_a_report_that_panics_fails_the_receivers_with_other() {
    fn panicking(_: ChildState) {
        panic!("planted in the report");
    }
    let report: StateReport = Arc::new(panicking);
    let (session, _shared, mut receivers, _parts) = child_camera(report, None);
    post_interrupted(&session);
    for next in take_all(&mut receivers) {
        assert_eq!(next.err(), Some(other()));
    }
}

#[test]
fn in_a_child_a_disconnect_still_fails_with_not_found() {
    let device = NSObject::new();
    let (report, kept) = recording_report();
    let (_session, shared, mut receivers, _parts) = child_camera(report, Some(&device));
    // SAFETY: AVFoundation's constant string.
    post(
        unsafe { AVCaptureDeviceWasDisconnectedNotification },
        &device,
    );
    for next in take_all(&mut receivers) {
        assert_eq!(
            next.err(),
            Some(StageError::capture(CaptureErrorKind::NotFound))
        );
    }
    assert!(shared.disconnected.load(Ordering::Relaxed));
    assert_eq!(reported(&kept), Vec::<ChildState>::new());
}

#[test]
fn in_a_child_a_runtime_error_still_fails() {
    let (report, kept) = recording_report();
    let (session, _shared, mut receivers, _parts) = child_camera(report, None);
    post_runtime_error(&session, -11808);
    for next in take_all(&mut receivers) {
        assert_eq!(
            next.err(),
            Some(StageError::capture(CaptureErrorKind::NotFound))
        );
    }
    assert_eq!(reported(&kept), Vec::<ChildState>::new());
}

/// Task 1's conversion of `picture` with `matrix`, as rows.
fn oracle(picture: &FakePicture, matrix: Option<Matrix>) -> Vec<Vec<u8>> {
    let mut picture = picture.clone();
    picture.matrix = matrix;
    let capture = FakeCapture::new();
    let (mut camera, mut receivers) =
        open_fake(&capture, picture.picture().size, NonZeroU8::MIN).unwrap();
    camera.deliver(&picture.picture(), at(1));
    rows_of(&receivers[0].next_frame(Duration::ZERO).unwrap())
}

#[test]
fn matrix_attachment_reaches_the_conversion() {
    // At 720 lines the height rule alone would give BT.709, so a BT.601
    // attachment shows whether the attachment is used at all.
    let picture = bars(Layout::Nv12, size(1280, 720), ColourRange::Limited);
    let test = planar_buffer(&picture.picture(), *b"420v", None);
    // SAFETY: CoreVideo's constant strings and a live buffer.
    unsafe {
        test.buffer.set_attachment(
            kCVImageBufferYCbCrMatrixKey,
            kCVImageBufferYCbCrMatrix_ITU_R_601_4,
            CVAttachmentMode::ShouldPropagate,
        );
    }
    let (shared, mut receivers) = new_shared(size(1280, 720), 1);
    on_pixel_buffer(&shared, &test.buffer, at(1));
    let ours = rows_of(&receivers[0].next_frame(Duration::ZERO).unwrap());
    assert!(ours == oracle(&picture, Some(Matrix::Bt601)));
    assert!(ours != oracle(&picture, Some(Matrix::Bt709)));
}

/// Calls the delegate's frame method through the Objective-C runtime, as
/// AVFoundation does, with no connection.
fn call_delegate(shared: &Arc<Shared>, sample: &CMSampleBuffer) {
    // SAFETY: a plain constructor.
    let output = unsafe { AVCaptureVideoDataOutput::new() };
    let set = set_delegate(&output, shared);
    let as_output: &AVCaptureOutput = &output;
    let connection: Option<&AVCaptureConnection> = None;
    // SAFETY: the selector is the delegate's own, with the argument types
    // its method declares; the sample buffer is live for the call.
    let () = unsafe {
        msg_send![
            &*set.delegate,
            captureOutput: as_output,
            didOutputSampleBuffer: sample,
            fromConnection: connection
        ]
    };
}

#[test]
fn sample_delegate_publishes_through_the_objective_c_runtime() {
    let picture = bars(Layout::Nv12, size(64, 32), ColourRange::Limited);
    let test = planar_buffer(&picture.picture(), *b"420v", None);
    let sample = sample_of(&test.buffer);
    let (shared, mut receivers) = new_shared(size(64, 32), 2);
    call_delegate(&shared, &sample);
    for next in take_all(&mut receivers) {
        assert_eq!(next.unwrap().stamp().sequence(), 0);
    }
}

#[test]
fn panic_in_the_delegate_is_other_and_does_not_unwind() {
    let picture = bars(Layout::Nv12, size(64, 32), ColourRange::Limited);
    let test = planar_buffer(&picture.picture(), *b"420v", None);
    let sample = sample_of(&test.buffer);
    let (shared, mut receivers) = new_shared(size(64, 32), 2);
    test_seams::PANIC.with(|panic| panic.set(true));
    call_delegate(&shared, &sample);
    for next in take_all(&mut receivers) {
        assert_eq!(next.err(), Some(other()));
    }
}

#[test]
fn unknown_pixel_code_is_logged_once_per_change() {
    let marker = FakePicture::marker(Layout::Bgra, size(64, 32));
    // `kCVPixelFormatType_24RGB` and `kCVPixelFormatType_32ARGB`.
    let rgb = packed_buffer(&marker.picture(), 0x18_u32.to_be_bytes());
    let argb = packed_buffer(&marker.picture(), 0x20_u32.to_be_bytes());
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    let ((), warnings) = count_warnings(|| {
        for buffer in [&rgb, &rgb, &rgb, &argb, &argb] {
            on_pixel_buffer(&shared, &buffer.buffer, at(1));
        }
    });
    assert_eq!(shared.unknown_code.load(Ordering::Relaxed), 5);
    assert_eq!(warnings, 2);
}

/// Another thread reaches the warning first, uncounted, inside the count;
/// the counting thread's own hit is still counted. Under `cargo nextest`
/// (one process per test) a subscriber scoped to the test's thread fails
/// this; under `cargo test` an earlier test may already have registered
/// the callsite, so there the guarantee is only nextest's. Each thread has
/// its own `Shared`, because the warning is logged once per code change
/// per `Shared`.
#[test]
fn a_warning_is_counted_after_another_thread_logged_it_uncaptured() {
    let unknown_code = || {
        let marker = FakePicture::marker(Layout::Bgra, size(64, 32));
        let rgb = packed_buffer(&marker.picture(), 0x18_u32.to_be_bytes());
        let (shared, _receivers) = new_shared(size(64, 32), 1);
        on_pixel_buffer(&shared, &rgb.buffer, at(1));
    };
    let ((), warnings) = count_warnings(|| {
        std::thread::spawn(unknown_code).join().unwrap();
        unknown_code();
    });
    assert_eq!(warnings, 1);
}

/// A block held on the capture queue stands for a frame callback in
/// flight; tear-down must not return before it does. Not flaky: the only
/// timing is a bounded wait (100 ms) for something a correct tear-down
/// never does, return while the block is held; a slow machine can only
/// make that wait pass, never fail. `SessionParts` is not `Send`, so the
/// tear-down runs on the test's thread and a helper thread holds and
/// releases the block.
#[test]
fn clear_delegate_waits_for_a_callback_in_flight() {
    use std::sync::mpsc;
    let session = new_session();
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    // SAFETY: a plain constructor.
    let output = unsafe { AVCaptureVideoDataOutput::new() };
    let mut parts = SessionParts::new(session, Arc::clone(&shared), None);
    let set = set_delegate(&output, &shared);
    let (started, started_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    set.queue.exec_async(move || {
        let _ = started.send(());
        let _ = release_rx.recv();
    });
    parts.delegate = Some(set);
    let (done, done_rx) = mpsc::channel();
    let helper = std::thread::spawn(move || {
        started_rx.recv().unwrap();
        let early = done_rx.recv_timeout(Duration::from_millis(100)).is_ok();
        release.send(()).unwrap();
        // An early "done" was the only one; waiting again would hang.
        let late = early || done_rx.recv().is_ok();
        (early, late)
    });
    parts.tear_down();
    done.send(()).unwrap();
    let (early, late) = helper.join().unwrap();
    assert!(!early, "tear-down returned while a callback was in flight");
    assert!(late);
}
