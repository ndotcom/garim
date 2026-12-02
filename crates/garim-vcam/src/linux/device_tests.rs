// SPDX-License-Identifier: GPL-3.0-or-later
//! The writer's stream start against a real v4l2loopback module, with a
//! reader made of raw calls (`RealNode`'s test-only capture calls), which
//! no command-line client can play: a reader that tries to stream at each
//! step of a take, and one that waits in `DQBUF` across a hand-over.
//!
//! Ignored in an ordinary run; run in the Linux test guest, one at a time,
//! as a user in group `video`, with v4l2loopback 0.15 or later loaded and
//! `v4l2loopback-ctl` installed, and no other device labelled "Garim
//! Camera":
//!
//! ```text
//! cargo test --release -p garim-vcam --lib -- --ignored --test-threads=1 linux::device_tests
//! ```
//!
//! Each test makes its own device, with `v4l2loopback-ctl add` or, in the
//! two tests of `ensure_device`, through it, and deletes it at the end with
//! `v4l2loopback-ctl delete`. Every wait is bounded: commands run under coreutils'
//! `timeout`; the reader's descriptor is non-blocking except in the row
//! that needs a blocked `DQBUF`, where the reader runs on its own thread
//! and the test waits with `recv_timeout`. Frames are reduced to counts of
//! their pixel pairs; failure messages give counts, never bytes.

#![forbid(unsafe_code)]

use std::fs::OpenOptions;
use std::io::Write;
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use super::device::{Errno, Node, NodeNumbers, Nodes, RealNode, RealNodes, field_is};
use super::sys::CID_KEEP_FORMAT;
use super::take::{ASKED, LABEL};
use super::tests::{converted, picture, send_picture};
use super::{Camera, State};
use super::{EnsureError, Ensured, ensure_device};
use crate::camera::SendOutcome;
use crate::yuyv::YUYV_LEN;

/// How long a frame or a step may take.
const PATIENCE: Duration = Duration::from_secs(5);
/// The most time allowed between two frames a reader gets after the take,
/// the bound `tests/loopback.rs` gives for a virtual machine's lateness
/// (`PLACEHOLDER_WITHIN`), against the module's 333 ms timeout.
const WITHIN: Duration = Duration::from_millis(1500);
/// The placeholder's pixel pair: the neutral frame's YUYV.
const NEUTRAL: [u8; 4] = [126, 128, 126, 128];
/// The pixel pair the test writer fills its buffers with.
const BLUE: [u8; 4] = [41, 239, 41, 110];

/// A device labelled Garim Camera, deleted when dropped.
struct Device {
    number: u32,
}

impl Device {
    fn add(exclusive: bool) -> Device {
        let caps = if exclusive { "1" } else { "0" };
        let output = bounded("v4l2loopback-ctl")
            .args(["add", "-n", "Garim Camera", "-x", caps])
            .output()
            .unwrap();
        assert!(output.status.success(), "v4l2loopback-ctl add: {output:?}");
        let text = String::from_utf8(output.stdout).unwrap();
        let number = text.trim().strip_prefix("/dev/video").unwrap();
        let device = Device {
            number: number.parse().unwrap(),
        };
        Device::wait_until_usable(device.number);
        device
    }

    /// A node just created is root's until udev has applied its rule for
    /// group `video`. `udevadm settle` alone is not enough: it can return
    /// before the new node's event is queued, and an open then failed with
    /// `EACCES` in the guest (`tests/loopback.rs`). `udevadm wait --settle`
    /// returns once udev has initialised this node; then the node must open
    /// read-write. An open with no flag set has no effect on the device.
    fn wait_until_usable(number: u32) {
        let path = format!("/dev/video{number}");
        let settled = bounded("udevadm")
            .args(["wait", "--settle", &path])
            .status();
        assert!(settled.is_ok_and(|status| status.success()), "udevadm wait");
        let opened = OpenOptions::new().read(true).write(true).open(&path);
        assert!(opened.is_ok(), "{path} after udevadm wait: {opened:?}");
    }

    /// The device `ensure_device` created, to be deleted when dropped.
    fn adopt(ensured: &Result<Ensured, EnsureError>) -> Option<Device> {
        match ensured {
            Ok(Ensured::Created(number)) => Some(Device { number: *number }),
            _ => None,
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        let number = self.number.to_string();
        for _ in 0..2 {
            let _ = bounded("udevadm").arg("settle").status();
            let deleted = bounded("v4l2loopback-ctl")
                .args(["delete", &number])
                .status();
            if deleted.is_ok_and(|status| status.success()) {
                return;
            }
        }
    }
}

/// `program` run under coreutils' `timeout`, so its end is bounded.
fn bounded(program: &str) -> Command {
    let mut command = Command::new("timeout");
    command.args(["10", program]);
    command
}

/// What one frame holds: its pixel pairs by kind. Never the bytes.
#[derive(Clone, Copy, Debug, Default)]
struct Counts {
    placeholder: usize,
    known: usize,
    zero: usize,
    other: usize,
}

impl Counts {
    /// The pairs of `frame`: the placeholder's, `known`'s, zeros, others.
    fn of(frame: &[u8], known: [u8; 4]) -> Counts {
        let mut counts = Counts::default();
        for pair in frame.as_chunks::<4>().0 {
            match *pair {
                NEUTRAL => counts.placeholder += 1,
                pair if pair == known => counts.known += 1,
                [0, 0, 0, 0] => counts.zero += 1,
                _ => counts.other += 1,
            }
        }
        counts
    }

    fn whole_placeholder(&self) -> bool {
        self.placeholder == YUYV_LEN / 4
    }
}

/// A test writer, as the take writes but stopping where told: the format
/// set and granted, `keep_format` 0, every output buffer mapped and filled
/// with blue, all queued but the last. The count of buffers.
fn writer_before_its_start(device: &Device) -> (RealNode, u32) {
    let mut writer = RealNodes::new(None).open(device.number).unwrap();
    assert_eq!(writer.set_output_format(&ASKED), Ok(ASKED));
    writer.set_control(CID_KEEP_FORMAT, 0).unwrap();
    let buffers = writer.map_buffers().unwrap().get();
    let blue = BLUE.repeat(YUYV_LEN / 4);
    for index in 0..buffers {
        writer.fill(index, &blue).unwrap();
    }
    for index in 0..buffers - 1 {
        writer.queue(index).unwrap();
    }
    (writer, buffers)
}

/// What a reader that has requested buffers gets from `DQBUF` without a
/// stream, printed (a residue ADR-0022 states, recorded here); asserted
/// only to be bytes the test writer wrote, or zeros.
fn dequeue_without_a_stream(reader: &RealNode, exclusive: bool) {
    let mut frame = vec![0; YUYV_LEN];
    let dequeued = reader.dequeue_capture(&mut frame);
    let counts = dequeued.map(|_| Counts::of(&frame, BLUE));
    let _ = writeln!(
        std::io::stderr(),
        "dequeue_without_stream exclusive={exclusive} result={counts:?}"
    );
    if let Ok(counts) = counts {
        assert_eq!(counts.other + counts.placeholder, 0, "{counts:?}");
    }
}

/// A reader's `STREAMON` is refused with exactly `EIO` while the writer has
/// filled and queued but not started; once the writer has, it succeeds.
fn no_reader_streams_before_the_start(exclusive: bool) {
    let device = Device::add(exclusive);
    let (writer, buffers) = writer_before_its_start(&device);
    let mut reader = RealNodes::new(None).open(device.number).unwrap();
    let granted = reader.map_capture_buffers(buffers);
    assert!(granted.is_ok_and(|count| count > 0), "{granted:?}");
    assert_eq!(
        reader.start_capture(),
        Err(Errno(libc::EIO)),
        "exclusive={exclusive}"
    );
    dequeue_without_a_stream(&reader, exclusive);
    writer.start_stream().unwrap();
    writer.queue(buffers - 1).unwrap();
    assert_eq!(reader.start_capture(), Ok(()), "exclusive={exclusive}");
    drop(reader);
    drop(writer);
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn no_reader_streams_before_the_writers_stream_starts() {
    no_reader_streams_before_the_start(true);
    no_reader_streams_before_the_start(false);
}

/// One frame the blocked reader got, with its arrival.
type Got = Result<(Counts, Instant), Errno>;

/// A reader that blocks in `DQBUF` on its own thread and sends what each
/// frame holds; it ends when the receiver is gone or a call fails, and then
/// says so on `done` once its descriptor is closed.
fn blocked_reader(number: u32, known: [u8; 4]) -> (Receiver<Got>, Receiver<()>) {
    let (frames, received) = channel();
    let (done, finished) = channel();
    std::thread::spawn(move || {
        let read = || -> Result<(), Errno> {
            let mut reader = RealNode::open_blocking(number)?;
            let buffers = reader.map_capture_buffers(4)?;
            for index in 0..buffers {
                reader.queue_capture(index)?;
            }
            reader.start_capture()?;
            let mut frame = vec![0; YUYV_LEN];
            loop {
                let index = reader.dequeue_capture(&mut frame)?;
                let got = (Counts::of(&frame, known), Instant::now());
                if frames.send(Ok(got)).is_err() {
                    return Ok(());
                }
                reader.queue_capture(index)?;
            }
        };
        if let Err(errno) = read() {
            let _ = frames.send(Err(errno));
        }
        let _ = done.send(());
    });
    (received, finished)
}

/// The grant of the camera's take.
fn buffers_of(camera: &Camera<RealNodes>) -> u32 {
    match &camera.state {
        State::Feeding { buffers, .. } => buffers.get(),
        State::Stopped | State::Resting => panic!("not feeding"),
    }
}

/// A reader blocked in `DQBUF` across a take, with nothing sent after it,
/// gets the placeholder at the pace of the module's timeout: the grant
/// plus two frames, all the placeholder, each within `WITHIN` of the one
/// before. It does not pin the take's order (last queue after `STREAMON`):
/// a waiting reader runs the module's `check_timers` itself (`can_read`,
/// v4l2loopback `v4l2loopback.c` L1929-1938 at v0.15.4), so the timer may
/// start either way; the scripted take-order tests pin the order.
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_reader_blocked_in_dqbuf_across_a_take_gets_the_placeholder() {
    let device = Device::add(true);
    let red = [0, 0, 255, 255];
    let known: [u8; 4] = converted(red)[..4].try_into().unwrap();
    let mut first = Camera::new(RealNodes::new(None)).unwrap();
    first.start().unwrap();
    let mut frame = picture(red);
    assert_eq!(send_picture(&mut first, &mut frame), Ok(SendOutcome::Sent));
    let (frames, finished) = blocked_reader(device.number, known);
    let mut got = vec![frames.recv_timeout(PATIENCE).unwrap()];
    drop(first);
    let mut second = Camera::new(RealNodes::new(None)).unwrap();
    second.start().unwrap();
    let taken = Instant::now();
    let wanted = buffers_of(&second) as usize + 2;
    let mut after = Vec::new();
    let mut last = taken;
    while after.len() < wanted {
        let Ok(frame) = frames.recv_timeout(WITHIN.saturating_sub(last.elapsed())) else {
            break;
        };
        got.push(frame);
        if let Ok((counts, at)) = frame
            && at >= taken
        {
            after.push(counts);
            last = at;
        }
    }
    let _ = writeln!(std::io::stderr(), "blocked_reader frames={got:?}");
    assert!(
        got.iter()
            .all(|frame| frame.is_ok_and(|(c, _)| c.other + c.zero == 0)),
        "only the first writer's colour or the placeholder: {got:?}"
    );
    assert_eq!(after.len(), wanted, "frames after the take: {after:?}");
    assert!(after.iter().all(Counts::whole_placeholder), "{after:?}");
    drop(second);
    drop(frames);
    let _ = finished.recv_timeout(PATIENCE);
}

/// The value `v4l2loopback-ctl query` prints for `field` (its lines read
/// `<tab><field><spaces>: <value>`).
fn queried(text: &str, field: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        (name.trim() == field).then(|| value.trim().to_owned())
    })
}

/// `ensure_device` creates the device once with Garim's values, finds it
/// on the second call, and the take feeds it at its 4 buffers.
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn ensure_creates_garims_device_once() {
    let created = ensure_device();
    let device = Device::adopt(&created);
    let Ok(Ensured::Created(number)) = created else {
        panic!("{created:?}");
    };
    Device::wait_until_usable(number);
    let again = ensure_device();
    let _again = Device::adopt(&again);
    assert_eq!(again, Ok(Ensured::Found(number)));
    let caps = RealNodes::new(None)
        .open(number)
        .unwrap()
        .capabilities()
        .unwrap();
    assert!(field_is(&caps.driver, "v4l2 loopback"), "driver");
    assert!(field_is(&caps.card, LABEL), "card");
    assert!(caps.output && !caps.capture, "output only: {caps:?}");
    let query = bounded("v4l2loopback-ctl")
        .args(["query", &number.to_string()])
        .output()
        .unwrap();
    assert!(query.status.success(), "query: {query:?}");
    let text = String::from_utf8(query.stdout).unwrap();
    for (field, wanted) in [
        ("max_buffers", "4"),
        ("max_openers", "10"),
        ("max_width", "8192"),
        ("max_height", "8192"),
    ] {
        assert_eq!(
            queried(&text, field).as_deref(),
            Some(wanted),
            "{field}: {text}"
        );
    }
    let mut camera = Camera::new(RealNodes::new(None)).unwrap();
    camera.start().unwrap();
    assert_eq!(buffers_of(&camera), 4);
    drop(camera);
    drop(device);
}

/// Another open file description of the control device holding a shared
/// lock makes `ensure_device` answer `Contended` without waiting and
/// create nothing; once it lets go, `ensure_device` creates. A shared
/// try-lock would create in the first half; a waiting lock would time out.
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_shared_lock_held_elsewhere_makes_ensure_contended() {
    let control = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/v4l2loopback")
        .unwrap();
    control.lock_shared().unwrap();
    let (sender, results) = channel();
    std::thread::spawn(move || {
        let _ = sender.send(ensure_device());
    });
    let mut devices = Vec::new();
    let first = results.recv_timeout(PATIENCE);
    if let Ok(ensured) = &first {
        devices.extend(Device::adopt(ensured));
    }
    drop(control);
    let Ok(first) = first else {
        let late = results.recv_timeout(PATIENCE);
        if let Ok(ensured) = &late {
            devices.extend(Device::adopt(ensured));
        }
        panic!("ensure_device waited for the lock; then: {late:?}");
    };
    assert_eq!(first, Err(EnsureError::Contended));
    let mut found = NodeNumbers::default();
    RealNodes::new(None).labelled(LABEL, &mut found).unwrap();
    assert_eq!(found.found(), 0, "nothing created under the held lock");
    let second = ensure_device();
    devices.extend(Device::adopt(&second));
    assert!(matches!(second, Ok(Ensured::Created(_))), "{second:?}");
}
