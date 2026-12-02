// SPDX-License-Identifier: GPL-3.0-or-later
//! `LoopbackCamera` against a real v4l2loopback module (ADR-0022's
//! confirmation), in the Linux test guest until the hosted CI job exists.
//!
//! Every test is ignored in an ordinary run. Run them in a release build,
//! one at a time, as a user in group `video`, with v4l2loopback 0.15 or
//! later loaded (`sudo modprobe v4l2loopback devices=0`),
//! `v4l2loopback-ctl` and `v4l2-ctl` installed, and no other device
//! labelled "Garim Camera" (a device already there makes every row fail:
//! the take and the helper then find two and refuse them as ambiguous;
//! `v4l2loopback-ctl list` shows it). The helper's rows also need `flock`
//! (util-linux):
//!
//! ```text
//! cargo build --release -p garim-vcam --example loopback_feed
//! cargo build --release -p garim-camera-helper
//! cargo test --release -p garim-vcam --test loopback -- --ignored --test-threads=1
//! ```
//!
//! The first two lines build the children, `examples/loopback_feed.rs` and
//! the camera helper (the rows named after the helper's design, below),
//! which `--test loopback` alone does not. Release, because a debug build of the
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
use std::os::unix::process::CommandExt;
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
    fresh(
        "examples/loopback_feed",
        "rebuild the example: cargo build --release -p garim-vcam --example loopback_feed",
    )
}

/// The built camera helper, found and refused as [`example`] is.
fn helper_binary() -> PathBuf {
    fresh(
        "garim-camera-helper",
        "rebuild the helper: cargo build --release -p garim-camera-helper",
    )
}

/// `relative` in the first directory above this test's binary that has it,
/// refused unless every source its dep-info file lists is no newer.
fn fresh(relative: &str, rebuild: &str) -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let child = exe
        .ancestors()
        .map(|dir| dir.join(relative))
        .find(|candidate| candidate.is_file())
        .expect(rebuild);
    let built = modified(&child);
    let info = std::fs::read_to_string(child.with_extension("d")).unwrap_or_else(|error| {
        panic!(
            "{}: {error}; {rebuild}",
            child.with_extension("d").display()
        )
    });
    for source in dep_info_sources(&info) {
        let time = std::fs::metadata(&source)
            .and_then(|meta| meta.modified())
            .unwrap_or_else(|error| panic!("{source}: {error}; {rebuild}"));
        assert!(time <= built, "{source} is newer than the child; {rebuild}");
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
    /// The child's own configuration directory, when the feeder made one:
    /// its camera reads the helper's holding lock there, so no lock of
    /// the machine's own configuration directory is read.
    _home: Option<Home>,
}

impl Feeder {
    /// `loopback_feed` with a scratch configuration directory of its own,
    /// where no helper holds a lock.
    fn start(colour: &str, extra: &[&str]) -> Feeder {
        let home = Home::new();
        let mut command = Command::new(example());
        command
            .arg(colour)
            .args(extra)
            .env("XDG_CONFIG_HOME", &home.path);
        Feeder::spawn(&mut command, Some(home))
    }

    /// `loopback_feed red` as a host the user starts beside the helper of
    /// `home`: it reads that directory's holding lock, and holds that
    /// directory's host lock (`garim.lock`) while it runs. The shell opens
    /// the file on descriptor 9 for appending (made if missing, never
    /// truncated, never closed before the feeder ends), `flock` locks that
    /// descriptor exclusively, and the shell becomes `loopback_feed`,
    /// which inherits it, as `flock(1)` describes for its descriptor form.
    /// The child's id is the feeder's own, so killing it frees the lock.
    fn start_as_host(home: &Home) -> Feeder {
        let script = format!(
            "exec 9>>'{}' && flock -n 9 && exec '{}' red",
            home.host_lock().display(),
            example().display()
        );
        let mut command = Command::new("sh");
        command
            .args(["-c", &script])
            .env("XDG_CONFIG_HOME", &home.path);
        Feeder::spawn(&mut command, None)
    }

    fn spawn(command: &mut Command, home: Option<Home>) -> Feeder {
        let mut child = command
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
            _home: home,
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

    /// Waits for a line equal to `wanted`; every line before it. Fails on
    /// `PATIENCE` or exit.
    fn lines_until(&self, wanted: &str) -> Vec<String> {
        let deadline = Instant::now() + PATIENCE;
        let mut before = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) if line == wanted => return before,
                Ok(line) => before.push(line),
                Err(RecvTimeoutError::Timeout) => panic!("no line {wanted:?}: {before:?}"),
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("the child ended before {wanted:?}: {before:?}")
                }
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
        std::mem::take(&mut self.got)
    }

    /// Every frame of the stream, until it ends or none comes for
    /// `PATIENCE`.
    fn finish(mut self) -> Vec<Timed> {
        while let Ok(frame) = self.frames.recv_timeout(PATIENCE) {
            self.got.push(frame);
        }
        let _ = self.child.kill();
        self.child.wait().unwrap();
        std::mem::take(&mut self.got)
    }
}

impl Drop for Reader {
    /// Kills the reader and waits for it, so a row that fails while it
    /// streams does not leave the device open for the next row.
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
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

// --- the camera helper ---------------------------------------------------
//
// The helper binary runs as a child in its own process group, which a
// drop guard kills as a group, so a failed assertion leaves neither the
// helper nor a host it started. Its configuration directory is a fresh
// one under the system's temporary directory (`XDG_CONFIG_HOME`), where
// the test holds the host's lock to play "a host runs". The stand-in host
// is `loopback_feed`, started by the helper through `sh`: it prints its
// process id, reads its standard input from a FIFO the test holds open
// (closing it ends the host as a host that quits), and writes its lines to
// standard error, which the helper passes on to the test with its own log.

/// The start allowance the helper is given here; short, so a row waits
/// for its end in seconds.
const ALLOWANCE_MS: u64 = 1500;
/// The helper's own figure for a failed take's retry (`TAKE_RETRY`).
const TAKE_RETRY: Duration = Duration::from_secs(2);
/// The helper's log line when it holds the device with the placeholder.
/// These three are pinned against the helper's source text by
/// `the_helper_log_lines_these_rows_match_are_its_own`, so a change of
/// its wording fails there, not in a device row.
const HELD: &str = "Garim Camera's device is held with the placeholder";
/// Its line when it lets the device go to a host.
const LET_GO: &str = "Garim Camera's device is let go to the host";
/// Its line when another writer streams to the device.
const WAITING: &str = "another writer feeds Garim Camera's device";
/// Its line when its autostart entry is gone and it ends.
const ENDED: &str = "the camera helper's autostart entry is gone; the helper ends";
/// The line the stand-in host's shell prints first.
const HOST_STARTED: &str = "host-started pid=";

#[test]
fn the_helper_log_lines_these_rows_match_are_its_own() {
    let helper = include_str!("../src/linux/helper.rs");
    for line in [HELD, LET_GO, WAITING, ENDED] {
        assert!(helper.contains(&format!("\"{line}")), "{line:?}");
    }
}

/// A configuration directory of the test's own, removed when dropped.
struct Home {
    path: PathBuf,
}

impl Home {
    fn new() -> Home {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("garim-helper-test-{}-{unique}", std::process::id()));
        // `dirs` ignores a relative `XDG_CONFIG_HOME` and falls back to
        // `$HOME/.config`, the machine's own.
        assert!(path.is_absolute(), "{}", path.display());
        std::fs::create_dir_all(path.join("garim")).unwrap();
        Home { path }
    }

    /// The helper's autostart entry in this configuration home.
    fn entry(&self) -> PathBuf {
        self.path.join("autostart/garim-camera-helper.desktop")
    }

    /// Writes the entry as the host does when the setting is turned on
    /// (its text does not matter to the helper: only its existence).
    fn write_entry(&self) {
        std::fs::create_dir_all(self.path.join("autostart")).unwrap();
        std::fs::write(self.entry(), "[Desktop Entry]\n").unwrap();
    }

    /// The host's one-instance lock file in this directory.
    fn host_lock(&self) -> PathBuf {
        self.path.join("garim/garim.lock")
    }

    /// Takes the host's one-instance lock as a running host does.
    fn hold_host_lock(&self) -> std::fs::File {
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(self.host_lock())
            .unwrap();
        file.try_lock().unwrap();
        file
    }

    /// A FIFO the stand-in host reads, held open for writing by the test:
    /// dropping the returned file ends the host's input.
    fn host_input(&self) -> (PathBuf, std::fs::File) {
        let fifo = self.path.join("host-input");
        run(bounded("mkfifo").arg(&fifo));
        let held = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&fifo)
            .unwrap();
        (fifo, held)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// A host command that only says it was started.
fn idle_host() -> Vec<String> {
    vec![
        "sh".into(),
        "-c".into(),
        format!("echo {HOST_STARTED}$$ >&2"),
    ]
}

/// The stand-in host: `loopback_feed red`, its input `fifo`.
fn feeding_host(fifo: &Path) -> Vec<String> {
    let script = format!(
        "echo {HOST_STARTED}$$ >&2; exec '{}' red <'{}' >&2",
        example().display(),
        fifo.display()
    );
    vec!["sh".into(), "-c".into(), script]
}

/// A running helper in its own process group, killed with the group when
/// dropped; every line of its standard error (its log and its hosts'
/// lines) arrives on `lines` and is kept in `seen`. The lines come from
/// two processes (the helper and the host), so their order says nothing:
/// each text is searched in the whole record, from just after its own
/// last match (`searched`).
struct HelperRun {
    child: Child,
    lines: Receiver<String>,
    seen: Vec<String>,
    /// For each text waited for, the index in `seen` after its last match.
    searched: Vec<(&'static str, usize)>,
}

impl HelperRun {
    fn start(home: &Home, host: &[String]) -> HelperRun {
        HelperRun::start_with(home, ALLOWANCE_MS, host)
    }

    /// As [`HelperRun::start`], with a start allowance of `allowance_ms`.
    fn start_with(home: &Home, allowance_ms: u64, host: &[String]) -> HelperRun {
        HelperRun::spawn(home, allowance_ms, None, true, host)
    }

    /// The helper with `--config-home config_home` when given (then it
    /// compares that directory with its own and watches its entry), and
    /// with `DISPLAY` set when `display` (a helper with no display variable
    /// starts no host). `WAYLAND_DISPLAY` is never passed on.
    fn spawn(
        home: &Home,
        allowance_ms: u64,
        config_home: Option<&Path>,
        display: bool,
        host: &[String],
    ) -> HelperRun {
        let mut command = Command::new(helper_binary());
        command
            .env("XDG_CONFIG_HOME", &home.path)
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY");
        if display {
            command.env("DISPLAY", ":garim-test");
        }
        command.args(["--start-allowance-ms", &allowance_ms.to_string()]);
        if let Some(dir) = config_home {
            command.arg("--config-home").arg(dir);
        }
        let mut child = command
            .arg("--")
            .args(host)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let stderr = child.stderr.take().unwrap();
        let (send, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        HelperRun {
            child,
            lines,
            seen: Vec::new(),
            searched: Vec::new(),
        }
    }

    /// Where the next search for `text` starts in `seen`.
    fn cursor(&self, text: &str) -> usize {
        self.searched
            .iter()
            .find(|(searched, _)| *searched == text)
            .map_or(0, |(_, from)| *from)
    }

    /// The first line containing `text` at or after its cursor in `seen`;
    /// the cursor moves just past it.
    fn next_seen(&mut self, text: &'static str) -> Option<String> {
        let from = self.cursor(text);
        let found = self.seen[from..]
            .iter()
            .position(|line| line.contains(text))?;
        let index = from + found;
        self.searched.retain(|(searched, _)| *searched != text);
        self.searched.push((text, index + 1));
        Some(self.seen[index].clone())
    }

    /// Waits for a line, seen already or arriving, that contains `wanted`
    /// and comes after the line the last wait for `wanted` matched; the
    /// line. Fails on `PATIENCE` or exit.
    fn wait_for(&mut self, wanted: &'static str) -> String {
        let deadline = Instant::now() + PATIENCE;
        loop {
            self.seen.extend(self.lines.try_iter());
            if let Some(line) = self.next_seen(wanted) {
                return line;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => self.seen.push(line),
                Err(error) => panic!("no line with {wanted:?} ({error:?}): {:?}", self.seen),
            }
        }
    }

    /// Fails if a line that contains `unwanted`, past its last match, is
    /// seen already or arrives within `within`.
    fn assert_no_line(&mut self, unwanted: &'static str, within: Duration) {
        let deadline = Instant::now() + within;
        loop {
            self.seen.extend(self.lines.try_iter());
            if let Some(line) = self.next_seen(unwanted) {
                panic!("{line:?} within {within:?}: {:?}", self.seen);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => self.seen.push(line),
                Err(_) => return,
            }
        }
    }

    /// How many lines so far, in the whole record, contain `text`.
    fn count(&mut self, text: &str) -> usize {
        self.seen.extend(self.lines.try_iter());
        self.seen.iter().filter(|line| line.contains(text)).count()
    }

    /// Waits, at most `PATIENCE`, for the helper to exit by itself; its
    /// exit code. Its standard error closes when it exits (the rows that
    /// call this start no host to share it), which ends `lines`; the exit
    /// is then collected with `try_wait`, which may need a few tries while
    /// the kernel finishes the exit. Fails after `PATIENCE` in either part.
    fn exit_code(&mut self) -> Option<i32> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => self.seen.push(line),
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    panic!(
                        "the helper did not exit within {PATIENCE:?}: {:?}",
                        self.seen
                    )
                }
            }
        }
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code();
            }
            assert!(
                Instant::now() < deadline,
                "the helper closed its output but did not exit within {PATIENCE:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Ends the helper alone with `SIGTERM` and waits for it.
    fn terminate(&mut self) {
        signal(self.child.id(), libc::SIGTERM);
        self.child.wait().unwrap();
    }
}

impl Drop for HelperRun {
    /// Kills the whole group (the helper and every host it started, which
    /// `Child::wait` cannot reap), reaps the helper, and returns only when
    /// the group is gone, so the device can be deleted next. No polling:
    /// every member holds the write end of the standard error pipe the
    /// reader thread reads, so that thread meets the end of the file, and
    /// `lines` disconnects, exactly when the last member has exited. Bounded
    /// by `PATIENCE`; a drop cannot fail the row, so a group still there
    /// then shows as the device's delete failing.
    fn drop(&mut self) {
        // The group's id is the helper's own (`process_group(0)`).
        if let Ok(group) = libc::pid_t::try_from(self.child.id()) {
            // SAFETY: no pointer is passed; a group already gone answers
            // `ESRCH`, ignored.
            let _ = unsafe { libc::kill(-group, libc::SIGKILL) };
        }
        let _ = self.child.wait();
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(_) => {}
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    let _ = writeln!(
                        std::io::stderr(),
                        "the helper's process group was still there after {PATIENCE:?}"
                    );
                    return;
                }
            }
        }
    }
}

/// Sends `signal` to process `pid`.
fn signal(pid: u32, signal: libc::c_int) {
    let pid = libc::pid_t::try_from(pid).unwrap();
    // SAFETY: no pointer is passed.
    let sent = unsafe { libc::kill(pid, signal) };
    assert_eq!(sent, 0, "kill({pid}, {signal})");
}

/// The stand-in host's process id, from its first line.
fn host_pid(line: &str) -> u32 {
    let (_, pid) = line.split_once(HOST_STARTED).unwrap();
    pid.trim().parse().unwrap()
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_reader_gets_the_placeholder_from_the_helper_alone() {
    let device = Device::add(true, Some(4));
    let home = Home::new();
    let mut helper = HelperRun::start(&home, &idle_host());
    helper.wait_for(HELD);
    let frames = read_frames(&device, 30, &[]);
    assert!(
        frames.iter().all(|frame| frame.whole(NEUTRAL)),
        "{frames:?}"
    );
}

/// The helper holds, a reader arrives, the helper starts the stand-in
/// host once and lets go, and the host feeds; every byte the reader got is
/// the placeholder's or the host's. Returned for the rows after it.
fn the_host_feeds(device: &Device, home: &Home, fifo: &Path) -> (HelperRun, Reader, u32) {
    let mut helper = HelperRun::start(home, &feeding_host(fifo));
    helper.wait_for(HELD);
    let mut reader = Reader::start(device, 150);
    let started = helper.wait_for(HOST_STARTED);
    helper.wait_for(LET_GO);
    reader.wait_for_picture(RED);
    assert_only_garims_bytes(&reader.got);
    (helper, reader, host_pid(&started))
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_readers_arrival_runs_the_host_command_once_and_the_host_feeds() {
    let device = Device::add(true, Some(4));
    let home = Home::new();
    let (fifo, _input) = home.host_input();
    let (mut helper, reader, _) = the_host_feeds(&device, &home, &fifo);
    let frames = reader.until(Instant::now() + Duration::from_millis(3 * ALLOWANCE_MS));
    assert_only_garims_bytes(&frames);
    assert!(frames.iter().any(|frame| frame.counts.whole(RED)));
    assert_eq!(helper.count(HOST_STARTED), 1, "{:?}", helper.seen);
}

/// How the stand-in host is ended in a row.
enum HostEnd {
    Exit,
    Kill,
    Stop,
}

/// The host feeds a streaming reader, is ended as `end` says, and the
/// reader has the placeholder again within `PLACEHOLDER_WITHIN`; after an
/// exit or a kill the helper takes the device back.
fn placeholder_after_the_host(end: HostEnd, row: &str) {
    let device = Device::add(true, Some(4));
    let home = Home::new();
    let (fifo, input) = home.host_input();
    let (mut helper, reader, pid) = the_host_feeds(&device, &home, &fifo);
    let anchor = reader.anchor.expect("a red frame");
    let takes_back = !matches!(end, HostEnd::Stop);
    match end {
        HostEnd::Exit => drop(input),
        HostEnd::Kill => signal(pid, libc::SIGKILL),
        HostEnd::Stop => signal(pid, libc::SIGSTOP),
    }
    let ended = Instant::now();
    let frames = reader.finish();
    assert_placeholder_follows(&frames[anchor..], ended, RED, row);
    if takes_back {
        helper.wait_for(HELD);
    }
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn after_the_host_exits_the_reader_has_the_placeholder_again() {
    placeholder_after_the_host(
        HostEnd::Exit,
        "after_the_host_exits_the_reader_has_the_placeholder_again",
    );
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn after_the_host_is_killed_the_reader_has_the_placeholder_again() {
    placeholder_after_the_host(
        HostEnd::Kill,
        "after_the_host_is_killed_the_reader_has_the_placeholder_again",
    );
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn after_the_host_stops_writing_the_reader_has_the_placeholder_again() {
    placeholder_after_the_host(
        HostEnd::Stop,
        "after_the_host_stops_writing_the_reader_has_the_placeholder_again",
    );
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn with_the_host_lock_held_and_no_writer_the_helper_stays_out_past_the_allowance() {
    let device = Device::add(true, Some(4));
    let home = Home::new();
    let _host = home.hold_host_lock();
    let mut helper = HelperRun::start(&home, &idle_host());
    helper.wait_for(HELD);
    let reader = Reader::start(&device, 300);
    helper.wait_for(LET_GO);
    helper.assert_no_line(HELD, Duration::from_millis(3 * ALLOWANCE_MS));
    let _ = reader.until(Instant::now());
    assert_eq!(helper.count(HOST_STARTED), 0, "{:?}", helper.seen);
}

/// The control set with `v4l2-ctl` after an earlier writer, as in
/// `keep_format_left_set_does_not_stop_the_take`, and no writer: the
/// helper takes the device, and a reader then gets the placeholder.
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_device_left_with_keep_format_is_taken_by_the_helper() {
    let device = Device::add(true, Some(4));
    write_and_close(&device, 3);
    run(bounded("v4l2-ctl").args(["-d", &device.path(), "-c", "keep_format=1"]));
    let home = Home::new();
    let mut helper = HelperRun::start(&home, &idle_host());
    helper.wait_for(HELD);
    let frames = read_frames(&device, 10, &[]);
    assert!(
        frames.iter().all(|frame| frame.whole(NEUTRAL)),
        "{frames:?}"
    );
}

/// Opens of one node, seen by an inotify watch of the test's own.
struct Opens {
    inotify: std::os::fd::OwnedFd,
}

impl Opens {
    fn watch(path: &str) -> Opens {
        use std::os::fd::FromRawFd;
        // SAFETY: no pointer; the call makes a new descriptor.
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
        assert!(fd >= 0, "inotify_init1");
        // SAFETY: `fd` was just made and nothing else owns it.
        let inotify = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
        let path = std::ffi::CString::new(path).unwrap();
        // SAFETY: an open inotify descriptor and a live C string.
        let wd = unsafe { libc::inotify_add_watch(fd, path.as_ptr(), libc::IN_OPEN) };
        assert!(wd >= 0, "inotify_add_watch");
        Opens { inotify }
    }

    /// How many opens arrive within `within` (a bounded `poll`, no sleep).
    fn count_within(&self, within: Duration) -> usize {
        use std::os::fd::AsRawFd;
        let deadline = Instant::now() + within;
        let mut opens = 0;
        let mut buffer = [0u8; 4096];
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return opens;
            }
            let mut entry = libc::pollfd {
                fd: self.inotify.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let ms = libc::c_int::try_from(left.as_millis().max(1)).unwrap_or(libc::c_int::MAX);
            // SAFETY: one live `pollfd` naming an open descriptor.
            let ready = unsafe { libc::poll(&mut entry, 1, ms) };
            if ready <= 0 {
                continue;
            }
            // SAFETY: `buffer` is live and writable for its whole length.
            let read = unsafe {
                libc::read(
                    self.inotify.as_raw_fd(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                )
            };
            opens += records(&buffer[..usize::try_from(read).unwrap_or(0)]);
        }
    }
}

/// The number of whole `inotify_event` records in `bytes`.
fn records(bytes: &[u8]) -> usize {
    let mut count = 0;
    let mut rest = bytes;
    while let Some((header, after)) = rest.split_first_chunk::<16>() {
        let len = u32::from_ne_bytes([header[12], header[13], header[14], header[15]]);
        let len = usize::try_from(len).unwrap();
        count += 1;
        rest = after.get(len..).unwrap_or_default();
    }
    count
}

/// A stand-in feeds with no reader; the helper wants the device and must
/// not open it while that writer streams. It is woken meanwhile by the
/// host's lock file being written and closed, which makes it evaluate.
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_writer_holding_the_device_is_not_opened_by_the_helper() {
    let device = Device::add(true, Some(4));
    let feeder = Feeder::start("red", &[]);
    feeder.wait_for("sent");
    let home = Home::new();
    let mut helper = HelperRun::start(&home, &idle_host());
    helper.wait_for(WAITING);
    let opens = Opens::watch(&device.path());
    for _ in 0..3 {
        drop(home.hold_host_lock());
    }
    let span = Duration::from_millis(ALLOWANCE_MS) + 2 * TAKE_RETRY;
    assert_eq!(opens.count_within(span), 0, "{:?}", helper.seen);
    assert_eq!(helper.count(HELD), 0, "{:?}", helper.seen);
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_second_helper_exits_at_once() {
    let _device = Device::add(true, Some(4));
    let home = Home::new();
    let mut first = HelperRun::start(&home, &idle_host());
    first.wait_for(HELD);
    let second = bounded(&helper_binary().to_string_lossy())
        .env("XDG_CONFIG_HOME", &home.path)
        .args(["--"])
        .args(idle_host())
        .output()
        .unwrap();
    assert_eq!(second.status.code(), Some(0), "{second:?}");
    assert_eq!(first.count(HOST_STARTED), 0);
}

#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn ending_the_helper_leaves_the_device_removable() {
    let device = Device::add(true, Some(4));
    let home = Home::new();
    let mut helper = HelperRun::start(&home, &idle_host());
    helper.wait_for(HELD);
    helper.terminate();
    run(bounded("udevadm").arg("settle"));
    run(bounded("v4l2loopback-ctl").args(["delete", &device.number.to_string()]));
}

/// The stand-in host as a real host starts: it takes the host's lock (a
/// `flock`, the kind the app's lock is) and then the device, through
/// util-linux's `flock`, which holds the lock while `loopback_feed` runs.
fn locking_host(home: &Home, fifo: &Path) -> Vec<String> {
    let script = format!(
        "echo {HOST_STARTED}$$ >&2; exec flock '{}' '{}' red <'{}' >&2",
        home.host_lock().display(),
        example().display(),
        fifo.display()
    );
    vec!["sh".into(), "-c".into(), script]
}

/// The helper's allowance is 1 ms, so it is due to take the device back
/// while the host it started is still taking its lock and the device: the
/// helper's own take and the host's race. Whatever wins, every byte a
/// streaming reader gets is the placeholder's or the host's, and the host
/// feeds in the end (once it holds its lock the helper stays out).
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_host_taking_while_the_helper_retries_feeds_and_no_other_byte_is_seen() {
    let device = Device::add(true, Some(4));
    let home = Home::new();
    let (fifo, _input) = home.host_input();
    let mut helper = HelperRun::start_with(&home, 1, &locking_host(&home, &fifo));
    helper.wait_for(HELD);
    let mut reader = Reader::start(&device, 150);
    helper.wait_for(HOST_STARTED);
    reader.wait_for_picture(RED);
    let frames = reader.until(Instant::now() + Duration::from_millis(ALLOWANCE_MS));
    assert_only_garims_bytes(&frames);
    assert_eq!(helper.count(HOST_STARTED), 1, "{:?}", helper.seen);
}

// --- a host beside the helper: resting ---------------------------------------
//
// The host is `loopback_feed` started by the test as the user starts Garim
// (`Feeder::start_as_host`), holding the host lock of the helper's
// directory; the helper's own host command is inert, so a started host
// would show as `HOST_STARTED` and none may.

/// The helper holds the device and nobody reads: a host started now rests
/// instead of reporting the device held; a reader's arrival makes the
/// helper let go (a host runs), and the host's next pass takes the device
/// and feeds.
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_host_started_while_the_helper_holds_rests_and_feeds_when_a_reader_comes() {
    let device = Device::add(true, Some(4));
    let home = Home::new();
    let mut helper = HelperRun::start(&home, &idle_host());
    helper.wait_for(HELD);
    let host = Feeder::start_as_host(&home);
    // Rest, not a refusal first: no start reported the device held.
    let before = host.lines_until("resting");
    assert!(
        before.iter().all(|line| !line.starts_with("start_error")),
        "{before:?}"
    );
    let mut reader = Reader::start(&device, 300);
    helper.wait_for(LET_GO);
    host.wait_for_prefix("started ");
    reader.wait_for_picture(RED);
    let frames = reader.until(Instant::now() + Duration::from_millis(ALLOWANCE_MS));
    assert_only_garims_bytes(&frames);
    assert_eq!(helper.count(HOST_STARTED), 0, "{:?}", helper.seen);
}

/// A hand-over row: a reader already streams the helper's placeholder
/// when the host starts, and the host lock's file exists, so opening it
/// gives the helper no event; the host's first take, refused, opens and
/// closes the node, which wakes the helper to let go, and the host feeds.
/// It does not tell rest from waiting: a transport without rest, which
/// tries again on every pass, passes it too.
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_reader_that_came_before_the_host_is_fed_once_the_host_starts() {
    let device = Device::add(true, Some(4));
    let home = Home::new();
    drop(std::fs::File::create(home.host_lock()).unwrap());
    let mut helper = HelperRun::start(&home, &idle_host());
    helper.wait_for(HELD);
    let mut reader = Reader::start(&device, 600);
    helper.wait_for(HOST_STARTED);
    helper.wait_for(LET_GO);
    // No host took its lock within the allowance: the helper takes back.
    helper.wait_for(HELD);
    let host = Feeder::start_as_host(&home);
    host.wait_for_prefix("started ");
    reader.wait_for_picture(RED);
    let frames = reader.until(Instant::now() + Duration::from_millis(ALLOWANCE_MS));
    assert_only_garims_bytes(&frames);
    assert_eq!(helper.count(HOST_STARTED), 1, "{:?}", helper.seen);
}

/// Another program writes the device and the helper waits for it: the
/// holding lock is free, so a host started now reads the device held, not
/// resting.
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_host_beside_a_foreign_writer_does_not_rest() {
    let _device = Device::add(true, Some(4));
    let foreign = Feeder::start("green", &[]);
    foreign.wait_for("sent");
    let home = Home::new();
    let mut helper = HelperRun::start(&home, &idle_host());
    helper.wait_for(WAITING);
    let host = Feeder::start_as_host(&home);
    host.wait_for("start_error=WaitForDevice");
    host.assert_no_line("resting", Duration::from_millis(ALLOWANCE_MS));
    assert_eq!(helper.count(HELD), 0, "{:?}", helper.seen);
}

// --- the start by a reader: the autostart entry and the display -------------

/// The module's sysfs `state` of `device`: `capture` while a writer
/// streams (or `keep_format` is set, which the helper's take clears),
/// `output` with no writer.
fn device_state(device: &Device) -> String {
    let state = format!("/sys/class/video4linux/video{}/state", device.number);
    std::fs::read_to_string(state).unwrap().trim().to_string()
}

/// The helper started as its entry starts it, with its own configuration
/// home: it holds the device; removing the entry lets the device go and
/// the helper exits 0. The state is read after the `ENDED` line and before
/// the exit is collected; the helper says that line only after it has let
/// the device go (`Helper::end`), so the order "let go, then the line" is
/// proven by the scripted test
/// `a_helper_whose_entry_is_gone_lets_the_device_go_and_ends` and this row
/// shows the device free while the process may still be there.
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn removing_the_entry_lets_the_device_go_and_ends_the_helper() {
    let device = Device::add(true, Some(4));
    let home = Home::new();
    home.write_entry();
    let mut helper = HelperRun::spawn(&home, ALLOWANCE_MS, Some(&home.path), true, &idle_host());
    helper.wait_for(HELD);
    std::fs::remove_file(home.entry()).unwrap();
    helper.wait_for(ENDED);
    assert_eq!(device_state(&device), "output", "a writer is left");
    assert_eq!(helper.exit_code(), Some(0), "{:?}", helper.seen);
    assert_eq!(helper.count(HOST_STARTED), 0, "{:?}", helper.seen);
}

/// The host's own rewrite: a sibling renamed over the entry. The entry
/// exists at every instant, so the helper goes on holding the device.
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn an_entry_rewritten_by_rename_does_not_end_the_helper() {
    let device = Device::add(true, Some(4));
    let home = Home::new();
    home.write_entry();
    let mut helper = HelperRun::spawn(&home, ALLOWANCE_MS, Some(&home.path), true, &idle_host());
    helper.wait_for(HELD);
    let sibling = home.path.join("autostart/garim-camera-helper.desktop.123");
    std::fs::write(&sibling, "[Desktop Entry]\nHidden=false\n").unwrap();
    std::fs::rename(&sibling, home.entry()).unwrap();
    helper.assert_no_line(ENDED, Duration::from_millis(ALLOWANCE_MS));
    assert_eq!(device_state(&device), "capture", "the device is not held");
    assert_eq!(helper.count(LET_GO), 0, "{:?}", helper.seen);
}

/// The `autostart` directory removed with the entry in it: the helper's
/// watch on it is lost, the entry is checked, and the helper ends.
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn a_removed_autostart_directory_ends_the_helper() {
    let device = Device::add(true, Some(4));
    let home = Home::new();
    home.write_entry();
    let mut helper = HelperRun::spawn(&home, ALLOWANCE_MS, Some(&home.path), true, &idle_host());
    helper.wait_for(HELD);
    std::fs::remove_dir_all(home.path.join("autostart")).unwrap();
    helper.wait_for(ENDED);
    assert_eq!(device_state(&device), "output", "a writer is left");
    assert_eq!(helper.exit_code(), Some(0), "{:?}", helper.seen);
}

/// With no display variable the helper holds the device for a reader and
/// starts no host: the reader gets the placeholder for longer than the
/// allowance.
#[test]
#[ignore = "needs a loaded v4l2loopback module; run in the Linux test guest (module comment)"]
fn with_no_display_a_reader_gets_the_placeholder_and_no_host_is_started() {
    let device = Device::add(true, Some(4));
    let home = Home::new();
    let mut helper = HelperRun::spawn(&home, ALLOWANCE_MS, None, false, &idle_host());
    helper.wait_for(HELD);
    let reader = Reader::start(&device, 90);
    let frames = reader.until(Instant::now() + Duration::from_millis(2 * ALLOWANCE_MS));
    assert!(
        frames.iter().all(|frame| frame.counts.whole(NEUTRAL)),
        "{}",
        timeline(&frames, NEUTRAL)
    );
    assert!(!frames.is_empty());
    assert_eq!(helper.count(HOST_STARTED), 0, "{:?}", helper.seen);
    assert_eq!(helper.count(LET_GO), 0, "{:?}", helper.seen);
}
