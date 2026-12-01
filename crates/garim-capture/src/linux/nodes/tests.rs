// SPDX-License-Identifier: GPL-3.0-or-later
//! Listing against the scripted calls, and two checks on the real ones that
//! need no camera.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::*;
use crate::linux::calls::{Real, read_name};
use crate::linux::scripted::{Answer, Call, Scripted};
use crate::linux::sys::{
    BUF_TYPE_VIDEO_CAPTURE, CAP_DEVICE_CAPS, CAP_META_CAPTURE, CAP_STREAMING, CAP_VIDEO_CAPTURE,
    CAP_VIDEO_CAPTURE_MPLANE, CAP_VIDEO_OUTPUT, FRMIVAL_TYPE_DISCRETE, FRMSIZE_TYPE_DISCRETE,
    FmtDesc, FrmIvalEnum, FrmSizeEnum, PIX_FMT_MJPEG, PIX_FMT_YUYV, Zeroed,
};

/// What a UVC driver puts in `capabilities` of both its nodes.
const UVC_CAPABILITIES: u32 =
    CAP_VIDEO_CAPTURE | CAP_META_CAPTURE | CAP_STREAMING | CAP_DEVICE_CAPS;
const CAMERA: u32 = CAP_VIDEO_CAPTURE | CAP_STREAMING;
const EINVAL: Errno = Errno(libc::EINVAL);

fn node(n: u32) -> PathBuf {
    PathBuf::from(format!("/dev/video{n}"))
}

fn capability(card: &[u8], device_caps: u32) -> Capability {
    let mut capability = Capability::zeroed();
    capability.card[..card.len()].copy_from_slice(card);
    capability.capabilities = UVC_CAPABILITIES;
    capability.device_caps = device_caps;
    capability
}

/// Pushes one node that opens and answers `QUERYCAP` with `device_caps`.
fn push_node(calls: &Scripted, card: &[u8], device_caps: u32) {
    calls.push(Answer::Open(Ok(())));
    calls.push(Answer::QueryCapability(Ok(capability(card, device_caps))));
}

fn listed(calls: &Scripted, count: u32) -> Vec<String> {
    let nodes: Vec<PathBuf> = (0..count).map(node).collect();
    let cameras = list_cameras(calls, &nodes).unwrap();
    cameras.into_iter().map(|device| device.id.0).collect()
}

fn format(index: u32, pixel_format: u32) -> FmtDesc {
    let mut desc = FmtDesc::zeroed();
    desc.index = index;
    desc.pixelformat = pixel_format;
    desc
}

fn size(index: u32, width: u32, height: u32) -> FrmSizeEnum {
    let mut size = FrmSizeEnum::zeroed();
    size.index = index;
    size.type_ = FRMSIZE_TYPE_DISCRETE;
    size.discrete = [width, height];
    size
}

fn interval(index: u32, numerator: u32, denominator: u32) -> FrmIvalEnum {
    let mut interval = FrmIvalEnum::zeroed();
    interval.index = index;
    interval.type_ = FRMIVAL_TYPE_DISCRETE;
    interval.discrete = Fract {
        numerator,
        denominator,
    };
    interval
}

fn count(calls: &Scripted, matches: impl Fn(&Call) -> bool) -> usize {
    calls.log().iter().filter(|call| matches(call)).count()
}

#[test]
fn a_metadata_node_is_not_listed() {
    let calls = Scripted::new();
    push_node(&calls, b"Webcam", CAMERA);
    push_node(&calls, b"Webcam", CAP_META_CAPTURE | CAP_STREAMING);
    assert_eq!(listed(&calls, 2), ["/dev/video0"]);
}

#[test]
fn a_node_with_capture_and_metadata_is_not_listed() {
    // The metadata check on its own: UVC's metadata node lacks capture
    // already, but a driver may report both on one node.
    let calls = Scripted::new();
    push_node(&calls, b"Webcam", CAMERA | CAP_META_CAPTURE);
    assert!(listed(&calls, 1).is_empty());
}

#[test]
fn a_multiplanar_only_node_is_not_listed() {
    let calls = Scripted::new();
    push_node(&calls, b"Codec", CAP_VIDEO_CAPTURE_MPLANE | CAP_STREAMING);
    assert!(listed(&calls, 1).is_empty());
}

#[test]
fn a_node_without_streaming_is_not_listed() {
    let calls = Scripted::new();
    push_node(&calls, b"Grabber", CAP_VIDEO_CAPTURE);
    assert!(listed(&calls, 1).is_empty());
}

#[test]
fn an_output_capable_capture_node_is_listed() {
    let calls = Scripted::new();
    push_node(&calls, b"Loopback", CAMERA | CAP_VIDEO_OUTPUT);
    assert_eq!(listed(&calls, 1), ["/dev/video0"]);
}

#[test]
fn the_name_is_the_card_up_to_its_first_nul() {
    let calls = Scripted::new();
    push_node(&calls, b"HD Webcam\0junk", CAMERA);
    let cameras = list_cameras(&calls, &[node(0)]).unwrap();
    assert_eq!(cameras[0].name, "HD Webcam");
}

#[test]
fn a_name_that_is_not_utf8_is_empty() {
    let calls = Scripted::new();
    push_node(&calls, b"Cam\xff\xfe", CAMERA);
    let cameras = list_cameras(&calls, &[node(0)]).unwrap();
    assert_eq!(cameras.len(), 1);
    assert_eq!(cameras[0].name, "");
}

#[test]
fn a_card_without_a_nul_is_read_to_its_end() {
    let calls = Scripted::new();
    push_node(&calls, &[b'A'; 32], CAMERA);
    let cameras = list_cameras(&calls, &[node(0)]).unwrap();
    assert_eq!(cameras[0].name, "A".repeat(32));
}

#[test]
fn modes_are_the_discrete_sizes_with_their_intervals() {
    let calls = Scripted::new();
    push_node(&calls, b"Webcam", CAMERA);
    calls.push(Answer::EnumFormat(Ok(format(0, PIX_FMT_YUYV))));
    calls.push(Answer::EnumFormat(Ok(format(1, PIX_FMT_MJPEG))));
    calls.push(Answer::EnumFormat(Err(EINVAL)));
    // YUYV: 640x480 at 30 and 15, then the end of the sizes.
    calls.push(Answer::EnumFrameSizes(Ok(size(0, 640, 480))));
    calls.push(Answer::EnumFrameIntervals(Ok(interval(0, 1, 30))));
    calls.push(Answer::EnumFrameIntervals(Ok(interval(1, 1, 15))));
    calls.push(Answer::EnumFrameIntervals(Err(EINVAL)));
    calls.push(Answer::EnumFrameSizes(Err(EINVAL)));
    // MJPG: 1280x720 with a zero interval left out, then the end.
    calls.push(Answer::EnumFrameSizes(Ok(size(0, 1280, 720))));
    calls.push(Answer::EnumFrameIntervals(Ok(interval(0, 0, 30))));
    calls.push(Answer::EnumFrameIntervals(Ok(interval(1, 1, 60))));
    calls.push(Answer::EnumFrameIntervals(Err(EINVAL)));
    calls.push(Answer::EnumFrameSizes(Err(EINVAL)));

    let modes = camera_modes(&calls, &node(0)).unwrap();
    let fract = |numerator, denominator| Fract {
        numerator,
        denominator,
    };
    let expected = [
        Mode {
            pixel_format: PIX_FMT_YUYV,
            size: FrameSize::new(640, 480).unwrap(),
            intervals: vec![fract(1, 30), fract(1, 15)],
        },
        Mode {
            pixel_format: PIX_FMT_MJPEG,
            size: FrameSize::new(1280, 720).unwrap(),
            intervals: vec![fract(1, 60)],
        },
    ];
    assert_eq!(modes, expected);
    // Every query asked with its own arguments, in order.
    assert_eq!(calls.log(), modes_log());
}

/// The calls `modes_are_the_discrete_sizes_with_their_intervals` expects.
fn modes_log() -> Vec<Call> {
    let fd = Fd(101);
    let buffer_type = BUF_TYPE_VIDEO_CAPTURE;
    let format = |index| Call::EnumFormat {
        fd,
        buffer_type,
        index,
    };
    let size = |pixel_format, index| Call::EnumFrameSizes {
        fd,
        pixel_format,
        index,
    };
    let interval = |pixel_format, size, index| Call::EnumFrameIntervals {
        fd,
        pixel_format,
        size,
        index,
    };
    // Each list is read to its end before the next level is asked.
    vec![
        Call::Open(node(0)),
        Call::QueryCapability(fd),
        format(0),
        format(1),
        format(2),
        size(PIX_FMT_YUYV, 0),
        size(PIX_FMT_YUYV, 1),
        interval(PIX_FMT_YUYV, [640, 480], 0),
        interval(PIX_FMT_YUYV, [640, 480], 1),
        interval(PIX_FMT_YUYV, [640, 480], 2),
        size(PIX_FMT_MJPEG, 0),
        size(PIX_FMT_MJPEG, 1),
        interval(PIX_FMT_MJPEG, [1280, 720], 0),
        interval(PIX_FMT_MJPEG, [1280, 720], 1),
        interval(PIX_FMT_MJPEG, [1280, 720], 2),
        Call::Close(fd),
    ]
}

#[test]
fn a_zero_size_is_skipped_and_the_list_goes_on() {
    let calls = Scripted::new();
    push_node(&calls, b"Webcam", CAMERA);
    calls.push(Answer::EnumFormat(Ok(format(0, PIX_FMT_YUYV))));
    calls.push(Answer::EnumFormat(Err(EINVAL)));
    calls.push(Answer::EnumFrameSizes(Ok(size(0, 0, 0))));
    calls.push(Answer::EnumFrameSizes(Ok(size(1, 640, 480))));
    calls.push(Answer::EnumFrameIntervals(Err(EINVAL)));
    calls.push(Answer::EnumFrameSizes(Err(EINVAL)));
    let modes = camera_modes(&calls, &node(0)).unwrap();
    let sizes: Vec<FrameSize> = modes.iter().map(|mode| mode.size).collect();
    assert_eq!(sizes, [FrameSize::new(640, 480).unwrap()]);
}

#[test]
fn stepwise_sizes_are_not_listed() {
    let calls = Scripted::new();
    push_node(&calls, b"Webcam", CAMERA);
    calls.push(Answer::EnumFormat(Ok(format(0, PIX_FMT_YUYV))));
    calls.push(Answer::EnumFormat(Err(EINVAL)));
    let mut stepwise = size(0, 640, 480);
    stepwise.type_ = 3;
    calls.push(Answer::EnumFrameSizes(Ok(stepwise)));
    assert_eq!(camera_modes(&calls, &node(0)), Ok(Vec::new()));
}

#[test]
fn a_driver_that_never_ends_its_format_list_is_cut_off() {
    let calls = Scripted::new();
    push_node(&calls, b"Webcam", CAMERA);
    for index in 0..=MAX_FORMATS {
        calls.push(Answer::EnumFormat(Ok(format(index, PIX_FMT_YUYV))));
        calls.push(Answer::EnumFrameSizes(Err(EINVAL)));
    }
    assert_eq!(camera_modes(&calls, &node(0)), Ok(Vec::new()));
    let formats = count(&calls, |call| matches!(call, Call::EnumFormat { .. }));
    assert_eq!(formats, MAX_FORMATS as usize);
}

#[test]
fn a_driver_that_never_ends_its_size_list_is_cut_off() {
    let calls = Scripted::new();
    push_node(&calls, b"Webcam", CAMERA);
    calls.push(Answer::EnumFormat(Ok(format(0, PIX_FMT_YUYV))));
    calls.push(Answer::EnumFormat(Err(EINVAL)));
    for index in 0..=MAX_SIZES {
        calls.push(Answer::EnumFrameSizes(Ok(size(index, 640, 480))));
        calls.push(Answer::EnumFrameIntervals(Err(EINVAL)));
    }
    let modes = camera_modes(&calls, &node(0)).unwrap();
    assert_eq!(modes.len(), MAX_SIZES as usize);
}

#[test]
fn a_driver_that_never_ends_its_interval_list_is_cut_off() {
    let calls = Scripted::new();
    push_node(&calls, b"Webcam", CAMERA);
    calls.push(Answer::EnumFormat(Ok(format(0, PIX_FMT_YUYV))));
    calls.push(Answer::EnumFormat(Err(EINVAL)));
    calls.push(Answer::EnumFrameSizes(Ok(size(0, 640, 480))));
    calls.push(Answer::EnumFrameSizes(Err(EINVAL)));
    for index in 0..=MAX_INTERVALS {
        calls.push(Answer::EnumFrameIntervals(Ok(interval(index, 1, 30))));
    }
    let modes = camera_modes(&calls, &node(0)).unwrap();
    assert_eq!(modes[0].intervals.len(), MAX_INTERVALS as usize);
}

/// The descriptors handed out (101, 102, ...) against those closed: each
/// exactly once.
fn assert_every_descriptor_closed_once(calls: &Scripted) {
    let log = calls.log();
    let opened = log.iter().filter(|call| matches!(call, Call::Open(_)));
    let closed: Vec<Fd> = (log.iter())
        .filter_map(|call| match call {
            Call::Close(fd) => Some(*fd),
            _ => None,
        })
        .collect();
    let unique: BTreeSet<i32> = closed.iter().map(|fd| fd.0).collect();
    assert_eq!(unique.len(), closed.len(), "closed twice: {log:?}");
    // Every close follows the open that handed its descriptor out.
    assert!(opened.count() >= closed.len());
    for fd in &closed {
        let used = log.iter().rposition(|call| match call {
            Call::QueryCapability(used) | Call::EnumFormat { fd: used, .. } => used == fd,
            Call::EnumFrameSizes { fd: used, .. } => used == fd,
            Call::EnumFrameIntervals { fd: used, .. } => used == fd,
            _ => false,
        });
        let close = log.iter().position(|call| *call == Call::Close(*fd));
        assert!(used < close, "used after close: {log:?}");
    }
}

#[test]
fn every_descriptor_is_closed_after_listing() {
    let calls = Scripted::new();
    // video0: QUERYCAP fails; video1: does not open; video2: metadata;
    // video3: a camera.
    calls.push(Answer::Open(Ok(())));
    calls.push(Answer::QueryCapability(Err(Errno(libc::EIO))));
    calls.push(Answer::Open(Err(Errno(libc::EACCES))));
    push_node(&calls, b"Webcam", CAP_META_CAPTURE | CAP_STREAMING);
    push_node(&calls, b"Webcam", CAMERA);
    assert_eq!(listed(&calls, 4), ["/dev/video3"]);
    // Three descriptors were handed out (101 to 103), and each is closed.
    let closes = count(&calls, |call| matches!(call, Call::Close(_)));
    assert_eq!(closes, 3);
    assert_every_descriptor_closed_once(&calls);
}

#[test]
fn every_descriptor_is_closed_when_listing_modes_fails() {
    let not_found = Err(StageError::capture(CaptureErrorKind::NotFound));
    let calls = Scripted::new();
    // Unplugged while its sizes are listed: `NotFound`, not a partial list.
    push_node(&calls, b"Webcam", CAMERA);
    calls.push(Answer::EnumFormat(Ok(format(0, PIX_FMT_YUYV))));
    calls.push(Answer::EnumFormat(Err(EINVAL)));
    calls.push(Answer::EnumFrameSizes(Err(Errno(libc::ENODEV))));
    assert_eq!(camera_modes(&calls, &node(0)), not_found);
    // Unplugged while its formats are listed.
    push_node(&calls, b"Webcam", CAMERA);
    calls.push(Answer::EnumFormat(Err(Errno(libc::ENODEV))));
    assert_eq!(camera_modes(&calls, &node(1)), not_found);
    // A node that is no camera: closed too, and no format is asked.
    push_node(&calls, b"Webcam", CAP_META_CAPTURE | CAP_STREAMING);
    assert_eq!(camera_modes(&calls, &node(2)), not_found);
    let closes = count(&calls, |call| matches!(call, Call::Close(_)));
    assert_eq!(closes, 3);
    assert_every_descriptor_closed_once(&calls);
}

#[test]
fn modes_of_a_node_that_refuses_access_is_permission() {
    let calls = Scripted::new();
    calls.push(Answer::Open(Err(Errno(libc::EACCES))));
    let permission = StageError::capture(CaptureErrorKind::Permission);
    assert_eq!(camera_modes(&calls, &node(0)), Err(permission));
}

#[test]
fn listing_when_every_node_refuses_access_is_permission() {
    let calls = Scripted::new();
    calls.push(Answer::Open(Err(Errno(libc::EACCES))));
    calls.push(Answer::Open(Err(Errno(libc::EPERM))));
    let permission = StageError::capture(CaptureErrorKind::Permission);
    assert_eq!(list_cameras(&calls, &[node(0), node(1)]), Err(permission));
}

#[test]
fn a_refused_node_beside_a_working_camera_is_skipped() {
    let calls = Scripted::new();
    calls.push(Answer::Open(Err(Errno(libc::EACCES))));
    push_node(&calls, b"Webcam", CAMERA);
    assert_eq!(listed(&calls, 2), ["/dev/video1"]);
}

#[test]
fn a_node_that_fails_to_open_otherwise_is_skipped_without_an_error() {
    let calls = Scripted::new();
    calls.push(Answer::Open(Err(Errno(libc::EBUSY))));
    assert!(listed(&calls, 1).is_empty());
}

/// A fresh, empty directory for one test, removed by the caller.
fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("garim-v4l2-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn video_nodes_are_the_video_entries_in_number_order() {
    let dir = scratch_dir("order");
    for name in [
        "video10", "video2", "vbi0", "video", "videox", "media0", "video0",
    ] {
        std::fs::write(dir.join(name), b"").unwrap();
    }
    let found = video_nodes(&dir);
    std::fs::remove_dir_all(&dir).unwrap();
    let names: Vec<_> = found.iter().map(|path| path.file_name().unwrap()).collect();
    assert_eq!(names, ["video0", "video2", "video10"]);
}

#[test]
fn listing_with_no_video_nodes_is_empty() {
    let dir = scratch_dir("empty");
    let cameras = list_cameras(&Real, &video_nodes(&dir));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(cameras, Ok(Vec::new()));
    assert!(video_nodes(Path::new("/no/such/directory")).is_empty());
}

#[test]
fn a_file_that_is_not_a_v4l2_node_is_not_listed_on_the_real_calls() {
    // `QUERYCAP` on a regular file fails with `ENOTTY`: the real open,
    // ioctl and close run without a camera.
    // A number no host has, so `Real` finds no sysfs name for it.
    let dir = scratch_dir("file");
    std::fs::write(dir.join("video999999"), b"").unwrap();
    let nodes = video_nodes(&dir);
    let cameras = list_cameras(&Real, &nodes);
    let modes = camera_modes(&Real, &nodes[0]);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(cameras, Ok(Vec::new()));
    let not_found = StageError::capture(CaptureErrorKind::NotFound);
    assert_eq!(modes, Err(not_found));
}

/// `capability` with `driver` set, as a v4l2loopback device answers.
fn with_driver(driver: &[u8], card: &[u8]) -> Capability {
    let mut capability = capability(card, CAMERA | CAP_VIDEO_OUTPUT);
    capability.driver[..driver.len()].copy_from_slice(driver);
    capability
}

fn opened(calls: &Scripted, at: &Path) -> bool {
    calls.log().contains(&Call::Open(at.to_path_buf()))
}

#[test]
fn garims_node_is_not_listed_and_not_opened() {
    let calls = Scripted::new();
    calls.name(&node(1), "Garim Camera\n");
    push_node(&calls, b"Webcam", CAMERA);
    push_node(&calls, b"Webcam", CAMERA);
    assert_eq!(listed(&calls, 3), ["/dev/video0", "/dev/video2"]);
    assert!(!opened(&calls, &node(1)), "{:?}", calls.log());
}

#[test]
fn garims_node_cannot_be_opened_by_id() {
    let calls = Scripted::new();
    calls.name(&node(0), "Garim Camera\n");
    let refused = open_camera(&calls, &node(0)).err();
    assert_eq!(
        refused,
        Some(StageError::capture(CaptureErrorKind::NotFound))
    );
    assert_eq!(calls.log(), []);
}

#[test]
fn garims_node_cannot_be_opened_by_id_through_camera_modes() {
    let calls = Scripted::new();
    calls.name(&node(0), "Garim Camera\n");
    let not_found = StageError::capture(CaptureErrorKind::NotFound);
    assert_eq!(camera_modes(&calls, &node(0)), Err(not_found));
    assert_eq!(calls.log(), []);
}

#[test]
fn the_published_name_is_matched_exactly() {
    for name in ["Garim Camera", "Garim Camera\n"] {
        assert!(is_garims_name(name), "{name:?}");
    }
    for name in [
        "Garim Camera 2\n",
        "garim camera",
        "Garim Camera \n",
        "Garim Camera\n\n",
        "",
    ] {
        assert!(!is_garims_name(name), "{name:?}");
    }
}

#[test]
fn a_node_whose_name_cannot_be_read_is_judged_by_driver_and_card() {
    // No name is set, so the scripted `node_name` answers `None` for all.
    let calls = Scripted::new();
    calls.push(Answer::Open(Ok(())));
    let garims = with_driver(b"v4l2 loopback", b"Garim Camera");
    calls.push(Answer::QueryCapability(Ok(garims)));
    calls.push(Answer::Open(Ok(())));
    let obs = with_driver(b"v4l2 loopback", b"OBS Virtual Camera");
    calls.push(Answer::QueryCapability(Ok(obs)));
    calls.push(Answer::Open(Ok(())));
    let same_card = with_driver(b"uvcvideo", b"Garim Camera");
    calls.push(Answer::QueryCapability(Ok(same_card)));
    assert_eq!(listed(&calls, 3), ["/dev/video1", "/dev/video2"]);
    // Garim's node was opened once, and that descriptor closed.
    assert!(opened(&calls, &node(0)));
    assert!(calls.log().contains(&Call::Close(Fd(101))));
    assert_every_descriptor_closed_once(&calls);
}

#[test]
fn another_loopback_device_stays_listed() {
    let calls = Scripted::new();
    calls.name(&node(0), "OBS Virtual Camera\n");
    calls.push(Answer::Open(Ok(())));
    let obs = with_driver(b"v4l2 loopback", b"OBS Virtual Camera");
    calls.push(Answer::QueryCapability(Ok(obs)));
    assert_eq!(listed(&calls, 1), ["/dev/video0"]);
}

#[test]
fn the_real_name_is_read_from_the_sysfs_entry_of_the_nodes_file_name() {
    let root = scratch_dir("sysfs");
    std::fs::create_dir(root.join("video3")).unwrap();
    std::fs::write(root.join("video3/name"), "Garim Camera\n").unwrap();
    let found = read_name(&root, Path::new("/dev/video3"));
    let missing = read_name(&root, Path::new("/dev/video4"));
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(found.as_deref(), Some("Garim Camera\n"));
    assert_eq!(missing, None);
}
