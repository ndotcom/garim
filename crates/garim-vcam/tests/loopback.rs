// SPDX-License-Identifier: GPL-3.0-or-later
//! `LoopbackCamera` against a real v4l2loopback module (ADR-0022's
//! confirmation), in the Linux test guest until the hosted CI job exists.
//!
//! Every test is ignored in an ordinary run. Run them in a release build,
//! one at a time, as a user in group `video`, with v4l2loopback 0.15 or
//! later loaded (`sudo modprobe v4l2loopback devices=0`),
//! `v4l2loopback-ctl` and `v4l2-ctl` installed, and no other device
//! labelled "Garim Camera":
//!
//! ```text
//! cargo build --release -p garim-vcam --example loopback_feed
//! cargo test --release -p garim-vcam --test loopback -- --ignored --test-threads=1
//! ```
//!
//! The first line builds the child, `examples/loopback_feed.rs`, which
//! `--test loopback` alone does not. Release, because a debug build of the
//! child writes about five frames a second in the guest (60 frames took
//! 12.9 s), with gaps past the module's 333 ms timeout, so the
//! placeholder shows while it still runs; the tests refuse a debug build.
//! One thread, because every test makes a device with the same label and
//! two at once are an error: `cargo nextest` runs tests in parallel and
//! breaks them until a nextest test group with one thread exists for this
//! binary.
//!
//! A holder that has set the format and never written (`S_FMT` answering
//! `EBUSY`) is covered by the scripted tests only: `loopback_feed --hold`
//! takes the device, and so primes it.
//!
//! Each test makes its own device with `v4l2loopback-ctl add` and deletes
//! it at the end, without `sudo`: that needs `/dev/v4l2loopback` writable by
//! group `video` (udev's rule makes it `crw-rw---- root video` once applied;
//! right after `modprobe` it can still be root's alone). Nothing here runs
//! as root. The frames are synthetic colour fields; a reader's frames are
//! reduced to counts as they arrive, and failure messages give counts and
//! arrival times, never bytes.
//!
//! No test sleeps, and every wait has a bound: a line or a frame from a
//! running child (the feeder, a streaming reader) is waited for with
//! `recv_timeout` (`PATIENCE`, 5 s); every command run to its end
//! (`v4l2-ctl`, `v4l2loopback-ctl`, `udevadm`, `kill`) runs under
//! coreutils' `timeout`, which kills it after `COMMAND_LIMIT` seconds.
//! A child older than any source its dep-info file lists is refused, so a
//! stale build of `loopback_feed` cannot pass for the code under test.

#![cfg(target_os = "linux")]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "setup helpers outside #[test] functions; a failed setup fails the test"
)]

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant, SystemTime};

const YUYV_LEN: usize = 1280 * 720 * 2;
/// The colour fields' pixel pairs, as the conversion writes them.
const RED: [u8; 4] = [82, 90, 82, 240];
const GREEN: [u8; 4] = [144, 54, 144, 34];
/// Blue's pair, written by the test itself as an earlier writer.
const BLUE: [u8; 4] = [41, 239, 41, 110];
/// The placeholder: the neutral frame's YUYV, Y 126, U 128, V 128.
const NEUTRAL: [u8; 4] = [126, 128, 126, 128];
/// How long a child may take to reach a line or a frame.
const PATIENCE: Duration = Duration::from_secs(5);
/// Seconds a command run to its end may take before `timeout` kills it.
const COMMAND_LIMIT: &str = "10";

/// `program` run under coreutils' `timeout`, so waiting for its end is
/// bounded by `COMMAND_LIMIT`.
fn bounded(program: &str) -> Command {
    let mut command = Command::new("timeout");
    command.args([COMMAND_LIMIT, program]);
    command
}

/// A device labelled Garim Camera, deleted when dropped.
struct Device {
    number: u32,
}

impl Device {
    /// A new device; `buffers` sets its frame buffer count (the module's
    /// default when `None`).
    fn add(exclusive: bool, buffers: Option<u32>) -> Device {
        if cfg!(debug_assertions) {
            panic!("run the device tests with --release (module comment)");
        }
        let caps = if exclusive { "1" } else { "0" };
        let mut add = bounded("v4l2loopback-ctl");
        add.args(["add", "-n", "Garim Camera", "-x", caps]);
        if let Some(count) = buffers {
            add.args(["-b", &count.to_string()]);
        }
        let output = run(&mut add);
        let text = String::from_utf8(output.stdout).unwrap();
        let number = text
            .trim()
            .strip_prefix("/dev/video")
            .expect(&text)
            .parse()
            .unwrap();
        let device = Device { number };
        device.wait_until_usable();
        device
    }

    /// A node just created is root's until udev has applied its rule for
    /// group `video`. `udevadm settle` alone is not enough: it can return
    /// before the new node's event is queued, and an open then failed with
    /// `EACCES` in the guest. `udevadm wait --settle` returns once udev has
    /// initialised this node, its rule applied; then the node must open
    /// read-write. An open with no flag set has no effect on the device.
    fn wait_until_usable(&self) {
        run(bounded("udevadm").args(["wait", "--settle", &self.path()]));
        let opened = OpenOptions::new().read(true).write(true).open(self.path());
        assert!(
            opened.is_ok(),
            "{} after udevadm wait: {opened:?}",
            self.path()
        );
    }

    fn path(&self) -> String {
        format!("/dev/video{}", self.number)
    }
}

impl Drop for Device {
    /// Deletes the device once udev has let go of the node: a delete while
    /// udev's rule still has it open fails, and left a device behind in
    /// the guest. Tried once more after a second settle; a drop cannot
    /// fail the test, so a device still left is visible in
    /// `v4l2loopback-ctl list`.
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

fn run(command: &mut Command) -> Output {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}: {}, stdout {} bytes, stderr {}",
        output.status,
        output.stdout.len(),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// The example binary: in `examples/` of the first directory above this
/// test's own binary that has one (`target/release/` whether the test sits
/// in `deps/` or in cargo's separate build directory). Refused unless it
/// is fresh: cargo's dep-info file beside it (`loopback_feed.d`) lists
/// every source the binary was built from, and each must still exist and
/// be no newer than the binary.
fn example() -> PathBuf {
    const REBUILD: &str =
        "rebuild the example: cargo build --release -p garim-vcam --example loopback_feed";
    let exe = std::env::current_exe().unwrap();
    let child = exe
        .ancestors()
        .map(|dir| dir.join("examples/loopback_feed"))
        .find(|candidate| candidate.is_file())
        .expect(REBUILD);
    let built = modified(&child);
    let info = std::fs::read_to_string(child.with_extension("d")).unwrap_or_else(|error| {
        panic!(
            "{}: {error}; {REBUILD}",
            child.with_extension("d").display()
        )
    });
    for source in dep_info_sources(&info) {
        let time = std::fs::metadata(&source)
            .and_then(|meta| meta.modified())
            .unwrap_or_else(|error| panic!("{source}: {error}; {REBUILD}"));
        assert!(time <= built, "{source} is newer than the child; {REBUILD}");
    }
    child
}

/// The paths a dep-info line lists after its target (`target: a b\ c`):
/// split at spaces, with an escaped space (`\ `) kept in its path.
fn dep_info_sources(info: &str) -> Vec<String> {
    let line = info.lines().next().unwrap_or_default();
    let (_, listed) = line.split_once(": ").unwrap_or(("", ""));
    let mut sources = Vec::new();
    let mut current = String::new();
    let mut chars = listed.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => current.extend(chars.next()),
            ' ' if !current.is_empty() => sources.push(std::mem::take(&mut current)),
            ' ' => {}
            other => current.push(other),
        }
    }
    if !current.is_empty() {
        sources.push(current);
    }
    sources
}

fn modified(path: &Path) -> SystemTime {
    std::fs::metadata(path).unwrap().modified().unwrap()
}

/// A running `loopback_feed`, killed when dropped.
struct Feeder {
    child: Child,
    /// Closing it ends the child cleanly.
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
}

impl Feeder {
    fn start(colour: &str, extra: &[&str]) -> Feeder {
        let mut child = Command::new(example())
            .arg(colour)
            .args(extra)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (send, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        Feeder {
            stdin: child.stdin.take(),
            child,
            lines,
        }
    }

    /// Waits for a line equal to `wanted`; fails on `PATIENCE` or exit.
    fn wait_for(&self, wanted: &str) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) if line == wanted => return,
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => panic!("no line {wanted:?}"),
                Err(RecvTimeoutError::Disconnected) => panic!("the child ended before {wanted:?}"),
            }
        }
    }

    /// Waits for a line that starts with `prefix`; the rest of it. Fails on
    /// `PATIENCE` or exit.
    fn wait_for_prefix(&self, prefix: &str) -> String {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    if let Some(rest) = line.strip_prefix(prefix) {
                        return rest.to_owned();
                    }
                }
                Err(RecvTimeoutError::Timeout) => panic!("no line {prefix:?}..."),
                Err(RecvTimeoutError::Disconnected) => panic!("the child ended before {prefix:?}"),
            }
        }
    }

    /// Fails if a line equal to `unwanted` arrives within `within`.
    fn assert_no_line(&self, unwanted: &str, within: Duration) {
        let deadline = Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => assert_ne!(line, unwanted),
                Err(_) => return,
            }
        }
    }

    fn signal(&self, name: &str) {
        run(bounded("kill").args([name, &self.child.id().to_string()]));
    }

    /// Kills the child and waits until it is gone, which closes the device.
    fn kill(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }

    /// Ends the child as a host that quits: its input closes, it drops the
    /// camera (which closes the device) and exits with 0.
    fn exit(&mut self) {
        drop(self.stdin.take());
        self.wait_for("stopped");
        let status = self.child.wait().unwrap();
        assert!(status.success(), "{status}");
    }
}

impl Drop for Feeder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `count` frames a reader gets, asking for `extra` too.
fn read_frames(device: &Device, count: usize, extra: &[&str]) -> Vec<Counts> {
    let output = run(bounded("v4l2-ctl")
        .args(["-d", &device.path()])
        .args(extra)
        .args([
            "--stream-mmap",
            &format!("--stream-count={count}"),
            "--stream-to=-",
        ]));
    assert_eq!(
        output.stdout.len(),
        count * YUYV_LEN,
        "whole frames of the fixed format"
    );
    let (frames, _) = output.stdout.as_chunks::<YUYV_LEN>();
    frames.iter().map(|frame| Counts::of(frame)).collect()
}

/// What one frame holds: how many of its pairs are red, green, the
/// placeholder or anything else, and of the others how many are zero and
/// how many equal the frame's first pair. Never the bytes.
#[derive(Clone, Copy, Debug)]
struct Counts {
    red: usize,
    green: usize,
    grey: usize,
    other: usize,
    other_zero: usize,
    same_as_first: usize,
}

impl Counts {
    fn of(frame: &[u8]) -> Counts {
        let mut counts = Counts {
            red: 0,
            green: 0,
            grey: 0,
            other: 0,
            other_zero: 0,
            same_as_first: 0,
        };
        let pairs = frame.as_chunks::<4>().0;
        let first = pairs.first().copied().unwrap_or_default();
        for pair in pairs {
            counts.same_as_first += usize::from(*pair == first);
            match *pair {
                RED => counts.red += 1,
                GREEN => counts.green += 1,
                NEUTRAL => counts.grey += 1,
                [0, 0, 0, 0] => {
                    counts.other += 1;
                    counts.other_zero += 1;
                }
                _ => counts.other += 1,
            }
        }
        counts
    }

    /// Every pair of the frame is `pair`.
    fn whole(&self, pair: [u8; 4]) -> bool {
        let all = self.red + self.green + self.grey + self.other;
        let matching = match pair {
            RED => self.red,
            GREEN => self.green,
            NEUTRAL => self.grey,
            _ => 0,
        };
        all == YUYV_LEN / 4 && matching == all
    }
}

/// Every frame is wholly `picture` or wholly the placeholder, and at least
/// one is the picture. A placeholder frame is allowed where a reader may
/// meet one while the writer runs: before the first frame it reads, or if
/// a write comes later than the module's timeout.
fn assert_shows(frames: &[Counts], picture: [u8; 4]) {
    assert!(
        frames
            .iter()
            .all(|frame| frame.whole(picture) || frame.whole(NEUTRAL)),
        "{frames:?}"
    );
    assert!(
        frames.iter().any(|frame| frame.whole(picture)),
        "{frames:?}"
    );
}

/// One frame a streaming reader got, with the moment the test had read
/// all of it from the reader's output, as an `Instant` and as
/// `CLOCK_MONOTONIC` in microseconds (the clock the child prints).
#[derive(Clone, Copy, Debug)]
struct Timed {
    counts: Counts,
    arrived: Instant,
    arrived_monotonic_us: u64,
}

/// `CLOCK_MONOTONIC` in microseconds.
fn monotonic_us() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a live, writable `timespec`, which is all
    // `clock_gettime` writes to.
    let _ = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    let seconds = u64::try_from(now.tv_sec).unwrap_or(0);
    let nanos = u64::try_from(now.tv_nsec).unwrap_or(0);
    seconds * 1_000_000 + nanos / 1_000
}

/// A `v4l2-ctl` reader streaming `count` frames to its stdout; each frame
/// is reduced to counts, and its arrival time taken, as soon as it has
/// been read whole.
struct Reader {
    child: Child,
    frames: Receiver<Timed>,
    got: Vec<Timed>,
    /// The index of the frame `wait_for_picture` returned on.
    anchor: Option<usize>,
}

impl Reader {
    fn start(device: &Device, count: usize) -> Reader {
        let mut child = Command::new("v4l2-ctl")
            .args(["-d", &device.path(), "--stream-mmap", "--stream-to=-"])
            .arg(format!("--stream-count={count}"))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (send, frames) = channel();
        std::thread::spawn(move || {
            let mut frame = vec![0; YUYV_LEN];
            while stdout.read_exact(&mut frame).is_ok() {
                let arrived = Instant::now();
                let arrived_monotonic_us = monotonic_us();
                let counts = Counts::of(&frame);
                let timed = Timed {
                    counts,
                    arrived,
                    arrived_monotonic_us,
                };
                if send.send(timed).is_err() {
                    break;
                }
            }
        });
        Reader {
            child,
            frames,
            got: Vec::new(),
            anchor: None,
        }
    }

    /// Waits until a frame of `picture` has arrived.
    fn wait_for_picture(&mut self, picture: [u8; 4]) {
        loop {
            let frame = self.frames.recv_timeout(PATIENCE).expect("no frame");
            self.got.push(frame);
            if frame.counts.whole(picture) {
                self.anchor = Some(self.got.len() - 1);
                return;
            }
        }
    }

    /// Every frame until `deadline`, or until the stream ends or none
    /// comes for `PATIENCE`; then the reader is ended.
    fn until(mut self, deadline: Instant) -> Vec<Timed> {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match self.frames.recv_timeout(left.min(PATIENCE)) {
                Ok(frame) => self.got.push(frame),
                Err(_) => break,
            }
        }
        let _ = self.child.kill();
        self.child.wait().unwrap();
        self.got
    }

    /// Every frame of the stream, until it ends or none comes for
    /// `PATIENCE`.
    fn finish(mut self) -> Vec<Timed> {
        while let Ok(frame) = self.frames.recv_timeout(PATIENCE) {
            self.got.push(frame);
        }
        let _ = self.child.kill();
        self.child.wait().unwrap();
        self.got
    }
}

/// The frames as `picture`, `placeholder` or `other`, each with its
/// arrival in milliseconds after the first frame, for a failure message.
fn timeline(frames: &[Timed], picture: [u8; 4]) -> String {
    let Some(start) = frames.first().map(|frame| frame.arrived) else {
        return "no frame".to_owned();
    };
    let mut text = String::new();
    for frame in frames {
        let kind = if frame.counts.whole(picture) {
            "picture"
        } else if frame.counts.whole(NEUTRAL) {
            "placeholder"
        } else {
            "other"
        };
        let at = frame.arrived.duration_since(start).as_millis();
        text.push_str(&format!("{kind}@{at}ms "));
    }
    text
}

/// The most time allowed, at the reader, from the last frame of the
/// picture to the first placeholder frame. Not the module's promise: its
/// timeout is 333 ms, and that value is pinned by the unit test of the
/// take's controls, `linux::tests::the_take_calls_in_order`. These rows run
/// in a virtual machine that shares its host's processors, where frames
/// have been seen to arrive up to about 750 ms late under load (this
/// suite's own runs in the Linux test guest on 2026-12-02 with the host
/// loaded), so the bound leaves room for that; 1500 ms still fails a
/// timeout wrong by an order of magnitude (3000 ms was shown failing all
/// three rows).
const PLACEHOLDER_WITHIN: Duration = Duration::from_millis(1500);

/// What a reader that spans the writer's end gets. The picture stands for
/// any frame the host published last, one made under "show as is"
/// included: the module cannot tell them apart, and this proves that no
/// published frame outlives the writer beyond the timeout.
///
/// 1. Order: once a placeholder frame has appeared, no later frame is the
///    picture. `frames` starts at the picture frame read just before the
///    writer was ended (`placeholder_after`), so a placeholder from a late
///    write while the writer still ran is not judged.
/// 2. The tail: the last 10 frames, and at least 30 in all, are the
///    placeholder, the neutral frame's YUYV (Y 126, U 128, V 128); every
///    frame is wholly one or the other.
/// 3. The bound, from arrival times at the reader (taken when the test
///    has read each whole frame from `v4l2-ctl`'s output, so the pipe's
///    latency is included): the first placeholder frame arrives at most
///    `PLACEHOLDER_WITHIN` after the last frame of the picture arrived.
///    The kernel's buffer timestamps cannot serve: a frame served on the
///    timeout keeps the timestamp of the last write, since only
///    `v4l2_loopback_write` stamps a buffer (v4l2loopback `v4l2loopback.c`
///    at v0.15.4, `get_capture_buffer`).
/// 4. The same bound from the moment the test ended the writer (`ended`,
///    taken right after the end returned) to the first placeholder
///    frame's arrival.
///
/// Both measured figures are printed on stderr, one line each per row
/// (`placeholder_gap_ms=<n> row=<row>`, `placeholder_after_end_ms=<n>
/// row=<row>`), before they are judged, so every run records them.
fn assert_placeholder_follows(frames: &[Timed], ended: Instant, picture: [u8; 4], row: &str) {
    let found = timeline(frames, picture);
    let shown = |frame: &Timed| frame.counts.whole(picture);
    let held = |frame: &Timed| frame.counts.whole(NEUTRAL);
    assert!(frames.iter().all(|f| shown(f) || held(f)), "{found}");
    let first = frames.iter().position(held).expect("no placeholder");
    assert!(first > 0, "no frame of the picture first: {found}");
    assert!(frames[first..].iter().all(held), "order: {found}");
    assert!(frames.len() - first >= 30, "30 placeholder frames: {found}");
    let gap = frames[first]
        .arrived
        .duration_since(frames[first - 1].arrived);
    let _ = writeln!(
        std::io::stderr(),
        "placeholder_gap_ms={} row={row}",
        gap.as_millis()
    );
    let after_end = frames[first].arrived.saturating_duration_since(ended);
    let _ = writeln!(
        std::io::stderr(),
        "placeholder_after_end_ms={} row={row}",
        after_end.as_millis()
    );
    assert!(
        gap <= PLACEHOLDER_WITHIN,
        "the placeholder came {gap:?} after the last picture: {found}"
    );
    assert!(
        after_end <= PLACEHOLDER_WITHIN,
        "the placeholder came {after_end:?} after the writer ended: {found}"
    );
}

/// The feeder writes red; a reader streams; once the reader has a red
/// frame (the anchor), `end` ends the writer, and the reader goes on for 60
/// frames in all. Returned: the frames from the anchor on, which are the
/// ones judged, and the moment `end` returned. The frames before the
/// anchor came while the writer ran, where a placeholder is allowed (a
/// write later than the module's timeout on a loaded machine, ADR-0022's
/// known cost; seen once in the guest), so they are not judged.
fn placeholder_after(end: impl FnOnce(&mut Feeder)) -> (Vec<Timed>, Instant) {
    let device = Device::add(true, None);
    let mut feeder = Feeder::start("red", &[]);
    feeder.wait_for("sent");
    let mut reader = Reader::start(&device, 60);
    feeder.wait_for("session=Owner readers=Known(1)");
    reader.wait_for_picture(RED);
    let anchor = reader.anchor.expect("a red frame");
    end(&mut feeder);
    let ended = Instant::now();
    let frames = reader.finish();
    (frames[anchor..].to_vec(), ended)
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_reader_gets_the_fixed_format_whatever_it_asks() {
    let device = Device::add(true, None);
    let feeder = Feeder::start("red", &[]);
    feeder.wait_for("sent");
    let frames = read_frames(
        &device,
        3,
        &["--set-fmt-video=width=640,height=480,pixelformat=YU12"],
    );
    // The claim is the format: whole frames of the fixed size.
    assert_shows(&frames, RED);
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn the_placeholder_follows_a_killed_writer() {
    let (frames, ended) = placeholder_after(Feeder::kill);
    assert_placeholder_follows(
        &frames,
        ended,
        RED,
        "the_placeholder_follows_a_killed_writer",
    );
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn the_placeholder_follows_a_stopped_writer() {
    let (frames, ended) = placeholder_after(|feeder| feeder.signal("-STOP"));
    assert_placeholder_follows(
        &frames,
        ended,
        RED,
        "the_placeholder_follows_a_stopped_writer",
    );
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn the_placeholder_follows_a_writer_that_exited() {
    let (frames, ended) = placeholder_after(Feeder::exit);
    assert_placeholder_follows(
        &frames,
        ended,
        RED,
        "the_placeholder_follows_a_writer_that_exited",
    );
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn readers_go_zero_one_zero_and_listing_is_not_reading() {
    let device = Device::add(true, None);
    let feeder = Feeder::start("red", &[]);
    feeder.wait_for("session=Owner readers=Known(0)");
    run(bounded("v4l2-ctl").args(["--list-devices"]));
    run(bounded("v4l2-ctl").args(["-d", &device.path(), "--all"]));
    feeder.assert_no_line("session=Owner readers=Known(1)", Duration::from_secs(1));
    let _ = read_frames(&device, 10, &[]);
    feeder.wait_for("session=Owner readers=Known(1)");
    feeder.wait_for("session=Owner readers=Known(0)");
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_device_held_by_another_writer_is_fed_once_released() {
    let _device = Device::add(true, None);
    let holder = Feeder::start("green", &["--hold"]);
    holder.wait_for_prefix("started ");
    let feeder = Feeder::start("red", &[]);
    feeder.wait_for("start_error=WaitForDevice");
    drop(holder);
    feeder.wait_for("sent");
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_flag_left_set_does_not_stop_the_take() {
    let device = Device::add(true, None);
    let mut flag = bounded("v4l2-ctl");
    flag.args(["-d", &device.path(), "-c", "timeout_image_io=1"]);
    run(&mut flag);
    let feeder = Feeder::start("red", &[]);
    feeder.wait_for("sent");
    assert_shows(&read_frames(&device, 3, &[]), RED);
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_device_without_exclusive_caps_is_refused_and_not_written() {
    let device = Device::add(false, None);
    let feeder = Feeder::start("red", &[]);
    feeder.wait_for("start_error=Restart");
    // Not written: a reader gets no frame within a bounded wait.
    let mut reader = Reader::start(&device, 1);
    let frame = reader.frames.recv_timeout(Duration::from_secs(2));
    assert!(frame.is_err(), "a frame was written: {frame:?}");
    let _ = reader.child.kill();
    let _ = reader.child.wait();
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_writer_that_has_written_hands_over_when_it_closes() {
    let device = Device::add(true, None);
    let first = Feeder::start("red", &[]);
    first.wait_for("sent");
    let second = Feeder::start("green", &[]);
    second.wait_for("start_error=WaitForDevice");
    drop(first);
    second.wait_for("sent");
    assert_shows(&read_frames(&device, 3, &[]), GREEN);
}

/// The test as an earlier writer that has written and closed: it sets the
/// output format with `v4l2-ctl`, writes exactly `frames` whole frames of
/// blue through a plain `write`, and closes, so the device's write
/// position is `frames` and, with every opener closed, its buffers are
/// freed (`v4l2_loopback_close`, `free_buffers`).
fn write_and_close(device: &Device, frames: usize) {
    run(bounded("v4l2-ctl").args([
        "-d",
        &device.path(),
        "--set-fmt-video-out=width=1280,height=720,pixelformat=YUYV",
    ]));
    let mut node = OpenOptions::new()
        .read(true)
        .write(true)
        .open(device.path())
        .unwrap();
    let frame = BLUE.repeat(YUYV_LEN / 4);
    for _ in 0..frames {
        assert_eq!(node.write(&frame).unwrap(), YUYV_LEN, "a whole frame");
    }
}

/// After a hand-over the module's new frame buffers are not cleared and a
/// new reader starts at a position written before the take, so a reader
/// can be handed a buffer nobody wrote since unless every buffer is written
/// before any reader can stream. With an earlier writer's 3 frames, a
/// reader that starts once the take is done gets the newest primed frame
/// and then the timeout image: three neutral frames. A take that starts its
/// stream before every buffer is filled, or queues one unfilled, leaves the
/// reader an unwritten buffer; one that does not prime leaves no stream at
/// all.
///
/// The row decides only if the reader's first frame comes soon after the
/// priming: once the module's 333 ms timeout has fired it copies the
/// timeout image into whatever buffer it hands out, which would cover an
/// unwritten one. Judged on the clock the module's timers run on: the
/// child prints `CLOCK_MONOTONIC` when its `start()` (the priming
/// included) returned, the test reads it when the first frame has arrived,
/// and the row fails as inconclusive unless that is less than
/// `INCONCLUSIVE_AFTER_US` later (the 333 ms timeout less 33 ms for the
/// frame's way to the test). A slow guest gets "inconclusive", the honest
/// result.
fn no_unwritten_frame_after_a_hand_over_with(buffers: Option<u32>) {
    const INCONCLUSIVE_AFTER_US: u64 = 300_000;
    let device = Device::add(true, buffers);
    write_and_close(&device, 3);
    let feeder = Feeder::start("red", &["--hold"]);
    let primed: u64 = feeder
        .wait_for_prefix("started primed_monotonic_us=")
        .parse()
        .unwrap();
    let frames = Reader::start(&device, 3).finish();
    let found = timeline(&frames, RED);
    assert_eq!(frames.len(), 3, "three whole frames: {found}");
    let delay_us = frames[0].arrived_monotonic_us.saturating_sub(primed);
    assert!(
        delay_us < INCONCLUSIVE_AFTER_US,
        "inconclusive: the first frame came {delay_us} us after the priming, when the module's timeout may already have filled the buffer: {found}"
    );
    assert!(
        frames.iter().all(|frame| frame.counts.whole(NEUTRAL)),
        "buffers {buffers:?}: {:?}",
        frames.iter().map(|frame| frame.counts).collect::<Vec<_>>()
    );
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn no_unwritten_frame_after_a_hand_over() {
    no_unwritten_frame_after_a_hand_over_with(Some(8));
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn no_unwritten_frame_after_a_hand_over_at_the_modules_default_buffers() {
    no_unwritten_frame_after_a_hand_over_with(None);
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn no_unwritten_frame_after_a_hand_over_at_one_buffer() {
    no_unwritten_frame_after_a_hand_over_with(Some(1));
}

/// At the 4 buffers `ensure_device` gives Garim's device.
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn no_unwritten_frame_after_a_hand_over_at_four_buffers() {
    no_unwritten_frame_after_a_hand_over_with(Some(4));
}

/// Every pair of every frame is red, green or the placeholder: a frame of
/// two of them is a tear of Garim's own pictures and passes; any other
/// byte fails, with every frame's counts printed.
fn assert_only_garims_bytes(frames: &[Timed]) {
    let counts: Vec<Counts> = frames.iter().map(|frame| frame.counts).collect();
    assert!(
        counts.iter().all(|frame| frame.other == 0),
        "a byte that is not Garim's: {counts:?}"
    );
}

/// No gap of more than `PLACEHOLDER_WITHIN` between `from`, the frames
/// that came after it, and `to`; the largest gap is printed on stderr.
fn assert_no_gap(frames: &[Timed], from: Instant, to: Instant, row: &str) {
    let mut moments: Vec<Instant> = vec![from];
    moments.extend(
        frames
            .iter()
            .map(|frame| frame.arrived)
            .filter(|at| *at >= from),
    );
    moments.push(to);
    let largest = moments
        .windows(2)
        .map(|pair| pair[1].saturating_duration_since(pair[0]))
        .max()
        .unwrap_or_default();
    let _ = writeln!(
        std::io::stderr(),
        "largest_gap_ms={} row={row}",
        largest.as_millis()
    );
    assert!(
        largest <= PLACEHOLDER_WITHIN,
        "a gap of {largest:?}: {}",
        timeline(frames, RED)
    );
}

/// The row below on a device of `buffers` (as `Device::add`'s).
fn a_reader_across_a_hand_over_with(buffers: Option<u32>) {
    let row = format!(
        "a_reader_across_a_hand_over_gets_only_garims_bytes_and_the_placeholder_in_time buffers={buffers:?}"
    );
    let device = Device::add(true, buffers);
    let mut first = Feeder::start("red", &[]);
    first.wait_for("sent");
    let mut reader = Reader::start(&device, 100_000);
    first.wait_for("session=Owner readers=Known(1)");
    reader.wait_for_picture(RED);
    let second = Feeder::start("green", &["--hold"]);
    second.wait_for("start_error=WaitForDevice");
    first.kill();
    let ended = Instant::now();
    second.wait_for_prefix("started ");
    let taken = Instant::now();
    let deadline = taken + Duration::from_secs(2);
    let frames = reader.until(deadline);
    assert_only_garims_bytes(&frames);
    assert_no_gap(&frames, ended, deadline, &row);
    assert!(
        frames
            .iter()
            .any(|frame| frame.arrived >= taken && frame.counts.whole(NEUTRAL)),
        "no placeholder after the take: {}",
        timeline(&frames, RED)
    );
}

/// A reader streams red; a second writer waits; the red writer is killed;
/// the second takes and sends nothing for 2 s. The reader gets only red,
/// green and placeholder pairs, with no gap above the suite's bound, and
/// the placeholder after the take. Run 100 times in the guest when the
/// writer changes (a frame of unknown make-up was seen once in 57 runs).
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_reader_across_a_hand_over_gets_only_garims_bytes_and_the_placeholder_in_time() {
    a_reader_across_a_hand_over_with(None);
}

/// At the 4 buffers `ensure_device` gives Garim's device.
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_reader_across_a_hand_over_at_four_buffers_gets_only_garims_bytes_and_the_placeholder_in_time()
{
    a_reader_across_a_hand_over_with(Some(4));
}

/// Another program wrote blue, closed, and left `keep_format` set: the
/// take still succeeds and feeds. What a reader got before the take
/// cleared the control is printed, not judged (ADR-0022 states that
/// residue). The control is set after the writes: set on a fresh device
/// before any format, it fixes the module's default format, and the
/// earlier writer's YUYV format is refused ("The pixelformat 'YUYV' is
/// invalid", measured in the Linux test guest on 0.15.3).
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn keep_format_left_set_does_not_stop_the_take() {
    let device = Device::add(true, None);
    write_and_close(&device, 3);
    run(bounded("v4l2-ctl").args(["-d", &device.path(), "-c", "keep_format=1"]));
    let before = bounded("v4l2-ctl")
        .args([
            "-d",
            &device.path(),
            "--stream-mmap",
            "--stream-count=3",
            "--stream-to=-",
        ])
        .output()
        .unwrap();
    let (frames, _) = before.stdout.as_chunks::<YUYV_LEN>();
    let counts: Vec<Counts> = frames.iter().map(|frame| Counts::of(frame)).collect();
    let _ = writeln!(
        std::io::stderr(),
        "before_the_take status={} frames={counts:?}",
        before.status
    );
    let feeder = Feeder::start("red", &[]);
    feeder.wait_for("sent");
    assert_shows(&read_frames(&device, 3, &[]), RED);
}
