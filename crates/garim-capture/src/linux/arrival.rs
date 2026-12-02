// SPDX-License-Identifier: GPL-3.0-or-later
//! Cameras that arrive ([`Capture::on_arrival`](crate::Capture::on_arrival)):
//! one watcher for the process, on udev's persistent names for video
//! devices, `/dev/v4l/by-path/`, read with inotify, as Firefox's copy of
//! libwebrtc does (`third_party/libwebrtc/modules/video_capture/linux/
//! device_info_v4l2.cc` at mozilla-firefox/firefox f8af3e0: a watch on
//! `/dev/v4l/by-path/`, and one on `/dev` to see `v4l` appear). No udev
//! socket and no udev library are used.
//!
//! udev writes each link under a temporary name beginning `.#` and renames
//! it to its final name (`symlinkat_atomic_full`, systemd
//! `src/udev/udev-node.c` at a366433); a final name that appears, moved in
//! or created, is an arrival candidate. Libwebrtc takes `IN_CREATE` only,
//! which today's udev raises for the temporary name; Garim also takes
//! `IN_MOVED_TO` and acts on final names alone. The link is READ, never
//! opened: its target must be exactly `../../video<digits>`, the relative
//! form udev writes, and `/dev/video<digits>` must be among the nodes the
//! listing reads. Then the listing's own rule decides (`nodes::probe`),
//! which opens the node only to ask `QUERYCAP` and closes it before the
//! callback runs. A node that is no camera (metadata, output, `vbi`) never
//! notifies; a camera whose two capture nodes arrive notifies twice, which
//! the keeper takes as one.
//!
//! udev makes the link after the node's group and mode but before the
//! seat's ACL (the rules, `udev-worker.c`; the ACL is a `RUN` builtin,
//! `rules.d/73-seat-late.rules.in`), so a user outside group `video` can
//! be refused at the link's first appearance. Such a node is held by name
//! and probed again at each attribute change of it, until it opens,
//! proves no camera, or is removed. The changes are seen through the
//! watch on `/dev` (`IN_ATTRIB`, `IN_DELETE`), which reports its entries'
//! changes by name: a node that refuses access cannot itself be watched
//! (`inotify_add_watch(2)`: `EACCES`, "Read access to the given file is
//! not permitted"). PipeWire watches the node itself
//! (`spa/plugins/v4l2/v4l2-udev.c` L96-103 at b7779e8), which fails for a
//! node the user cannot read. The kernel has at most 256 video
//! nodes (`VIDEO_NUM_DEVICES`, `drivers/media/v4l2-core/v4l2-dev.c` at
//! 693c2e0), which bounds what is held; nothing is dropped. A node whose
//! ACL never comes (another seat's camera) costs one failed open per
//! attribute change and no log line.
//!
//! udev removes `by-path` and `v4l` with the last link; while they are
//! missing the watcher waits on `/dev` and `/dev/v4l` for them, and reads
//! a directory it has just started watching once (udev can rename a link
//! into it before the watch lands; libwebrtc reports a change after
//! re-adding its watch for the same reason). Only losing the watch on
//! `/dev` ends the thread. An overflow of the queue announces once, since
//! the contract allows a notice for a camera that was there all along.
//!
//! Not reported: cameras present when the watch is placed; devices udev
//! gives no by-path name (another program's loopback device); a node that
//! was present when the watch was placed, or whose link was not seen, and
//! only becomes openable later (an access list moved on a switch of the
//! active session); in a container with a private `/dev`, nothing.
//!
//! Invariants: the watches are placed before `on_arrival` returns, and the
//! thread (`garim-arrival`, never joined, for the life of the process)
//! handles no frame and starts no stream. What is read: the names in
//! `/dev`, `/dev/v4l` and `/dev/v4l/by-path`, which `/dev` entries changed
//! attributes or were removed, the link targets, a node's sysfs name and
//! its `QUERYCAP`. Logged: "a camera arrived" at debug
//! (no path, no name), and one warning each for a watch that cannot be
//! made, a read error and a panic. Each event's handling and the callback
//! run inside `catch_unwind`; the callback runs with no lock held.

#![forbid(unsafe_code)]

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once, PoisonError};

use super::DEV;
use super::calls::{Calls, Errno, Inotify, Real};
use super::nodes::{self, Probe, video_nodes};
use crate::capture::OnArrival;

const V4L: &str = "/dev/v4l";
const BY_PATH: &str = "/dev/v4l/by-path";

const CANNOT_WATCH: &str = "cannot watch for cameras that arrive";
const READ_FAILED: &str =
    "reading the camera-arrival watch failed; arrivals are no longer reported";
const PANICKED: &str = "the camera-arrival watcher panicked";

/// One of the three directories the watcher watches.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Dir {
    Dev,
    V4l,
    ByPath,
}

impl Dir {
    const ALL: [Dir; 3] = [Dir::Dev, Dir::V4l, Dir::ByPath];

    fn index(self) -> usize {
        match self {
            Dir::Dev => 0,
            Dir::V4l => 1,
            Dir::ByPath => 2,
        }
    }

    fn path(self) -> &'static Path {
        Path::new(match self {
            Dir::Dev => DEV,
            Dir::V4l => V4L,
            Dir::ByPath => BY_PATH,
        })
    }

    /// `IN_ONLYDIR`, and no `IN_DELETE_SELF`: `IN_IGNORED` follows every
    /// removal and is the one signal. `/dev` also reports its nodes'
    /// attribute changes and removals ([`Tracker`]'s held nodes).
    fn mask(self) -> u32 {
        let more = match self {
            Dir::Dev => libc::IN_ATTRIB | libc::IN_DELETE,
            Dir::V4l => 0,
            Dir::ByPath => libc::IN_MOVED_TO,
        };
        libc::IN_ONLYDIR | libc::IN_CREATE | more
    }
}

/// One event, as the tracker needs it.
#[derive(Debug)]
pub(crate) enum Event {
    /// `IN_CREATE` or `IN_MOVED_TO` of `name` in `dir`.
    Appeared { dir: Dir, name: OsString },
    /// `IN_ATTRIB` of a `/dev` entry named `video<digits>`.
    Attribute { name: OsString },
    /// `IN_DELETE` of a `/dev` entry named `video<digits>`.
    Removed { name: OsString },
    /// The current watch on the directory is gone (`IN_IGNORED`; for
    /// `/dev`, also `IN_UNMOUNT`).
    DirGone(Dir),
    /// `IN_Q_OVERFLOW`: events were lost.
    Overflow,
}

/// What placing a directory watch found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Placed {
    /// The directory does not exist or cannot be watched.
    No,
    /// The watch descriptor is the one already mapped to the directory.
    Same,
    /// A new watch descriptor: the directory is new to the watcher.
    New,
}

impl Placed {
    fn watched(self) -> bool {
        self != Placed::No
    }
}

/// What the arrival watcher needs of the system.
pub(crate) trait ArrivalSystem {
    /// Places a watch on `dir` and says whether its descriptor is new.
    fn watch_dir(&mut self, dir: Dir) -> Placed;
    /// Blocks for the next events; `None` on a read error (the thread
    /// ends).
    fn next(&mut self) -> Option<Vec<Event>>;
    /// The final names now in `/dev/v4l/by-path`.
    fn links(&mut self) -> Vec<OsString>;
    /// `readlink` of `/dev/v4l/by-path/<name>`; `None` on any error.
    fn target(&mut self, name: &OsStr) -> Option<PathBuf>;
    /// What the listing would say of `node`, a `/dev/video<digits>` path:
    /// `NotACamera`, with nothing opened, when it is not among the
    /// listing's nodes.
    fn probe(&mut self, node: &Path) -> Probe;
}

/// The decision over events: whether `/dev/v4l` is watched, and the
/// `/dev/video<digits>` nodes held after a refusal for access. Whether
/// `by-path` is watched needs no flag: its watch is placed again at every
/// sign of it, and [`Placed`] says whether that watch is new.
///
/// A held node is only one whose probe answered `RefusedForAccess`, which
/// needs it among the listing's nodes, and a removed node is forgotten, so
/// at most the kernel's 256 video nodes are held (`VIDEO_NUM_DEVICES`,
/// `drivers/media/v4l2-core/v4l2-dev.c` at 693c2e0); nothing is dropped.
#[derive(Debug)]
pub(crate) struct Tracker {
    v4l: bool,
    held: Vec<PathBuf>,
}

/// Places the first watches, which `start` does on the caller's thread
/// before the loop goes to its own; `None` when `/dev` cannot be watched.
/// Links present now are not read.
fn place<S: ArrivalSystem>(sys: &mut S) -> Option<Tracker> {
    if !sys.watch_dir(Dir::Dev).watched() {
        return None;
    }
    let v4l = sys.watch_dir(Dir::V4l).watched();
    sys.watch_dir(Dir::ByPath);
    Some(Tracker {
        v4l,
        held: Vec::new(),
    })
}

impl Tracker {
    /// One event; whether to announce an arrival (a scan or an overflow
    /// that finds several is one announcement). `DirGone(Dev)` is the
    /// loop's to handle.
    pub(crate) fn on(&mut self, event: Event, sys: &mut impl ArrivalSystem) -> bool {
        match event {
            Event::Appeared { dir, name } => self.on_dir(dir, &name, sys),
            Event::Attribute { name } => self.on_attribute(&name, sys),
            Event::Removed { name } => {
                let node = Path::new(DEV).join(name);
                self.held.retain(|held| *held != node);
                false
            }
            Event::DirGone(dir) => self.dir_gone(dir, sys),
            Event::Overflow => self.overflow(sys),
        }
    }

    fn on_dir(&mut self, dir: Dir, name: &OsStr, sys: &mut impl ArrivalSystem) -> bool {
        match dir {
            Dir::ByPath => self.consider(name, sys),
            Dir::Dev if name == "v4l" => {
                self.v4l = sys.watch_dir(Dir::V4l).watched();
                self.watch_by_path(sys)
            }
            Dir::V4l if name == "by-path" => self.watch_by_path(sys),
            Dir::Dev | Dir::V4l => false,
        }
    }

    /// Places the `by-path` watch, and reads the directory once when the
    /// watch is a new one: udev can rename a link into a new directory
    /// before the watch lands. Placed even when a watch exists: a
    /// directory removed while a process holds it open sends its
    /// `IN_IGNORED` late, after the new one has appeared.
    fn watch_by_path(&mut self, sys: &mut impl ArrivalSystem) -> bool {
        sys.watch_dir(Dir::ByPath) == Placed::New && self.scan(sys)
    }

    /// A directory's watch is gone: watch for it again at once, since it
    /// can be back already.
    fn dir_gone(&mut self, dir: Dir, sys: &mut impl ArrivalSystem) -> bool {
        match dir {
            Dir::Dev => return false,
            Dir::V4l => self.v4l = false,
            Dir::ByPath => {}
        }
        if !self.v4l {
            self.v4l = sys.watch_dir(Dir::V4l).watched();
        }
        self.watch_by_path(sys)
    }

    /// Events were lost: the watches are placed again, the held nodes
    /// probed again, and an arrival announced.
    fn overflow(&mut self, sys: &mut impl ArrivalSystem) -> bool {
        sys.watch_dir(Dir::Dev);
        self.v4l = sys.watch_dir(Dir::V4l).watched();
        sys.watch_dir(Dir::ByPath);
        for node in self.held.clone() {
            let probe = sys.probe(&node);
            self.settle(node, probe);
        }
        true
    }

    fn scan(&mut self, sys: &mut impl ArrivalSystem) -> bool {
        let mut arrived = false;
        for name in sys.links() {
            arrived |= self.consider(&name, sys);
        }
        arrived
    }

    /// A final name in `by-path`: its link is read, never opened.
    fn consider(&mut self, name: &OsStr, sys: &mut impl ArrivalSystem) -> bool {
        if name.as_bytes().starts_with(b".#") {
            return false;
        }
        let Some(node) = sys.target(name).as_deref().and_then(node_of) else {
            return false;
        };
        let probe = sys.probe(&node);
        self.settle(node, probe)
    }

    /// A `/dev` node's attributes changed (the seat's ACL, among others):
    /// a held node is probed again. The change is seen through the watch
    /// on `/dev`, which reports its entries' attribute changes by name,
    /// because a node that refuses access cannot itself be watched
    /// (`inotify_add_watch(2)`: `EACCES`, "Read access to the given file is
    /// not permitted"). PipeWire watches the node itself
    /// (`spa/plugins/v4l2/v4l2-udev.c` L96-103 at b7779e8), which fails for
    /// a node the user cannot read.
    ///
    /// No second probe right after a refusal is needed: the `/dev` watch
    /// is placed before any link event can be read, so an ACL is either
    /// applied before the link's probe runs, or its event is queued after
    /// the link's and is read once the node is held.
    fn on_attribute(&mut self, name: &OsStr, sys: &mut impl ArrivalSystem) -> bool {
        // Every held node is `/dev/<name>`: matched by its file name.
        let held = self.held.iter().find(|held| held.file_name() == Some(name));
        let Some(node) = held.cloned() else {
            return false;
        };
        let probe = sys.probe(&node);
        self.settle(node, probe)
    }

    /// What a probe of `node` means for the held nodes; whether it is an
    /// arrival. A refusal for access holds the node, a camera or a node
    /// that is no camera is settled, and a failure changes nothing.
    fn settle(&mut self, node: PathBuf, probe: Probe) -> bool {
        match probe {
            Probe::RefusedForAccess if !self.held.contains(&node) => self.held.push(node),
            Probe::Camera | Probe::NotACamera => self.held.retain(|held| *held != node),
            Probe::RefusedForAccess | Probe::Failed => {}
        }
        probe == Probe::Camera
    }
}

/// Whether a file name is `video<digits>`, with digits as [`video_nodes`]
/// reads them.
fn is_video_name(name: &[u8]) -> bool {
    let Some(digits) = name.strip_prefix(b"video") else {
        return false;
    };
    let digits = std::str::from_utf8(digits).unwrap_or_default();
    let all_digits = digits.bytes().all(|b| b.is_ascii_digit());
    all_digits && digits.parse::<u32>().is_ok()
}

/// The node a link's target names: `/dev/` and the target's last
/// component as written, when the target is exactly `../../video<digits>`
/// with digits as [`video_nodes`] reads them.
fn node_of(target: &Path) -> Option<PathBuf> {
    let name = target.as_os_str().as_bytes().strip_prefix(b"../../")?;
    is_video_name(name).then(|| Path::new(DEV).join(OsStr::from_bytes(name)))
}

/// `readlink` of `<by_path>/<name>`: the link is read, never followed.
fn read_target(by_path: &Path, name: &OsStr) -> Option<PathBuf> {
    std::fs::read_link(by_path.join(name)).ok()
}

/// [`nodes::probe`] for a node among the `video*` entries of `dev`;
/// `NotACamera`, with nothing opened, for any other.
fn probe_under(calls: &impl Calls, dev: &Path, node: &Path) -> Probe {
    probe_listed(calls, &video_nodes(dev), node)
}

/// [`nodes::probe`] for a node among `listed`; `NotACamera`, with nothing
/// opened, for any other.
fn probe_listed(calls: &impl Calls, listed: &[PathBuf], node: &Path) -> Probe {
    if listed.iter().any(|listed| listed == node) {
        nodes::probe(calls, node)
    } else {
        Probe::NotACamera
    }
}

/// The watcher's loop: until a read error (one warning) or the loss of the
/// `/dev` watch (quietly). A panic in an event's handling is one warning
/// and the loop goes on.
fn watch(sys: &mut impl ArrivalSystem, tracker: &mut Tracker, announce: impl Fn()) {
    loop {
        let Some(events) = sys.next() else {
            tracing::warn!("{READ_FAILED}");
            return;
        };
        for event in events {
            if matches!(event, Event::DirGone(Dir::Dev)) {
                return;
            }
            match catch_unwind(AssertUnwindSafe(|| tracker.on(event, sys))) {
                Ok(true) => announce(),
                Ok(false) => {}
                Err(_) => tracing::warn!("{PANICKED}"),
            }
        }
    }
}

/// Which watch descriptor is each directory's now, and the reading of the
/// kernel's events by it.
#[derive(Default, Debug)]
struct DirWatches([Option<i32>; 3]);

impl DirWatches {
    /// Maps `dir` to `wd`; `New` when that is not its current watch.
    fn placed(&mut self, dir: Dir, wd: i32) -> Placed {
        let old = self.0[dir.index()].replace(wd);
        if old == Some(wd) {
            Placed::Same
        } else {
            Placed::New
        }
    }

    /// Appends the events in `bytes` (whole `struct inotify_event`s) to
    /// `events`; a truncated tail is dropped.
    fn parse(&mut self, mut bytes: &[u8], events: &mut Vec<Event>) {
        while let Some((header, rest)) = bytes.split_first_chunk::<16>() {
            let [w0, w1, w2, w3, m0, m1, m2, m3, _, _, _, _, l0, l1, l2, l3] = *header;
            let len = usize::try_from(u32::from_ne_bytes([l0, l1, l2, l3]));
            let Some((name, rest)) = len.ok().and_then(|len| rest.split_at_checked(len)) else {
                return;
            };
            let name = name.split(|&b| b == 0).next().unwrap_or_default();
            let wd = i32::from_ne_bytes([w0, w1, w2, w3]);
            events.extend(self.event(wd, u32::from_ne_bytes([m0, m1, m2, m3]), name));
            bytes = rest;
        }
    }

    /// One event of watch `wd`. A directory's `IN_IGNORED` is `DirGone`
    /// only while `wd` is its current watch, which it then stops being,
    /// so a late `IN_IGNORED` of a replaced watch changes nothing.
    fn event(&mut self, wd: i32, mask: u32, name: &[u8]) -> Option<Event> {
        if mask & libc::IN_Q_OVERFLOW != 0 {
            return Some(Event::Overflow);
        }
        let dir = Dir::ALL
            .into_iter()
            .find(|d| self.0[d.index()] == Some(wd))?;
        let unmounted = dir == Dir::Dev && mask & libc::IN_UNMOUNT != 0;
        if mask & libc::IN_IGNORED != 0 || unmounted {
            self.0[dir.index()] = None;
            return Some(Event::DirGone(dir));
        }
        if dir == Dir::Dev && mask & (libc::IN_ATTRIB | libc::IN_DELETE) != 0 {
            // `/dev` sees many nodes change: only video nodes are kept.
            let node = is_video_name(name).then(|| OsString::from_vec(name.to_vec()))?;
            return Some(if mask & libc::IN_DELETE != 0 {
                Event::Removed { name: node }
            } else {
                Event::Attribute { name: node }
            });
        }
        // Of the names created in `/dev`, only `v4l` matters: nothing is
        // allocated for the others.
        if dir == Dir::Dev && name != b"v4l" {
            return None;
        }
        let name = OsString::from_vec(name.to_vec());
        (mask & (libc::IN_CREATE | libc::IN_MOVED_TO) != 0).then_some(Event::Appeared { dir, name })
    }
}

/// The system on the running kernel.
struct RealSystem {
    inotify: Inotify,
    watches: DirWatches,
    warned: bool,
}

impl RealSystem {
    /// One warning for this watcher, however many watches fail.
    fn cannot_watch(&mut self) {
        if !self.warned {
            self.warned = true;
            tracing::warn!("{CANNOT_WATCH}");
        }
    }
}

impl ArrivalSystem for RealSystem {
    fn watch_dir(&mut self, dir: Dir) -> Placed {
        match self.inotify.add_watch(dir.path(), dir.mask()) {
            Ok(wd) => self.watches.placed(dir, wd),
            Err(Errno(libc::ENOENT | libc::ENOTDIR)) => Placed::No,
            Err(_) => {
                self.cannot_watch();
                Placed::No
            }
        }
    }

    fn next(&mut self) -> Option<Vec<Event>> {
        let mut buffer = [0; 4096];
        let read = self
            .inotify
            .read(&mut buffer)
            .ok()
            .filter(|&read| read > 0)?;
        let mut events = Vec::new();
        self.watches.parse(buffer.get(..read)?, &mut events);
        Some(events)
    }

    fn links(&mut self) -> Vec<OsString> {
        let Ok(entries) = std::fs::read_dir(BY_PATH) else {
            return Vec::new();
        };
        (entries.filter_map(|entry| entry.ok().map(|entry| entry.file_name())))
            .filter(|name| !name.as_bytes().starts_with(b".#"))
            .collect()
    }

    fn target(&mut self, name: &OsStr) -> Option<PathBuf> {
        read_target(Path::new(BY_PATH), name)
    }

    fn probe(&mut self, node: &Path) -> Probe {
        probe_under(&Real, Path::new(DEV), node)
    }
}

type Callback = Arc<dyn Fn() + Send + Sync>;

/// Where the callback is kept; the lock is never held while it runs.
struct Slot(Mutex<Option<Callback>>);

impl Slot {
    const fn new() -> Slot {
        Slot(Mutex::new(None))
    }

    /// Keeps `callback`, replacing an earlier one.
    fn set(&self, callback: Callback) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(callback);
    }

    /// Calls the callback, if any, with the lock released; a panic of it
    /// is one warning.
    fn announce(&self) {
        let callback = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Some(callback) = callback else {
            return;
        };
        tracing::debug!("a camera arrived");
        if catch_unwind(AssertUnwindSafe(|| callback())).is_err() {
            tracing::warn!("{PANICKED}");
        }
    }
}

/// The callback the watcher wakes.
static SLOT: Slot = Slot::new();
static STARTED: Once = Once::new();

/// Keeps `notify` and, at the first call, places the watches and starts
/// the watcher's thread. The callback is stored first, so no arrival after
/// the watches are placed finds the slot empty.
pub(super) fn listen(notify: OnArrival) {
    SLOT.set(Arc::from(notify));
    // `force`: a panic inside `start` must not poison every later call.
    STARTED.call_once_force(|_| start());
}

/// Places the watches on this thread, so a camera plugged before the
/// thread first runs is in its queue, then hands the loop to the thread.
/// A watch or thread that cannot be made is one warning, and nothing is
/// ever reported.
fn start() {
    let Ok(inotify) = Inotify::new() else {
        tracing::warn!("{CANNOT_WATCH}");
        return;
    };
    let mut sys = RealSystem {
        inotify,
        watches: DirWatches::default(),
        warned: false,
    };
    let Some(mut tracker) = place(&mut sys) else {
        sys.cannot_watch();
        return;
    };
    let warned = sys.warned;
    let thread = std::thread::Builder::new().name("garim-arrival".to_owned());
    let spawned = thread.spawn(move || watch(&mut sys, &mut tracker, || SLOT.announce()));
    if spawned.is_err() && !warned {
        tracing::warn!("{CANNOT_WATCH}");
    }
}

#[cfg(test)]
mod tests {
    //! The tracker and the loop over a scripted system: a queue of event
    //! batches, tables for links, targets and probe answers, and a log of
    //! calls. No test starts the real watcher thread.

    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    use self::warnings::warnings_of;
    use super::*;
    use crate::linux::scripted::{Answer, Call, Scripted};
    use crate::linux::sys::{
        CAP_META_CAPTURE, CAP_STREAMING, CAP_VIDEO_CAPTURE, CAP_VIDEO_OUTPUT, Capability, Zeroed,
    };

    #[derive(Clone, PartialEq, Debug)]
    enum Logged {
        WatchDir(Dir),
        Links,
        Target(OsString),
        Probe(PathBuf),
    }

    #[derive(Clone, Debug)]
    enum Reply {
        Is(Probe),
        Panic,
        /// The listing's rule over the scripted calls.
        Rule,
    }

    /// A change to the system made just before a batch is read.
    type Change = Box<dyn FnOnce(&mut System)>;

    struct System {
        batches: VecDeque<(Change, Vec<Event>)>,
        /// The directories that exist now.
        dirs: Vec<Dir>,
        /// The directories whose current watch the system has mapped.
        watched: Vec<Dir>,
        /// The links that exist now, with their targets.
        targets: Vec<(OsString, PathBuf)>,
        /// Per node, its answers in order; the last one repeats. A node
        /// with none answers by [`Reply::Rule`].
        replies: Vec<(PathBuf, VecDeque<Reply>)>,
        /// The listing's nodes.
        listed: Vec<PathBuf>,
        calls: Scripted,
        log: Vec<Logged>,
    }

    impl System {
        /// The three directories exist; `video0` to `video9` are listed.
        fn new() -> System {
            System {
                batches: VecDeque::new(),
                dirs: Dir::ALL.to_vec(),
                watched: Vec::new(),
                targets: Vec::new(),
                replies: Vec::new(),
                listed: (0..10).map(node).collect(),
                calls: Scripted::new(),
                log: Vec::new(),
            }
        }

        fn link(&mut self, name: &str, target: &str) {
            self.targets.push((name.into(), target.into()));
        }

        fn answers(&mut self, n: u32, replies: impl IntoIterator<Item = Reply>) {
            self.replies.push((node(n), replies.into_iter().collect()));
        }

        fn events(&mut self, events: impl IntoIterator<Item = Event>) {
            self.after(|_| {}, events);
        }

        /// A batch read after `change` was made.
        fn after(
            &mut self,
            change: impl FnOnce(&mut System) + 'static,
            events: impl IntoIterator<Item = Event>,
        ) {
            let events = events.into_iter().collect();
            self.batches.push_back((Box::new(change), events));
        }

        /// `dir` was removed and made again: its next watch is a new one.
        fn remade(&mut self, dir: Dir) {
            self.watched.retain(|watched| *watched != dir);
        }

        fn probes(&self) -> Vec<PathBuf> {
            (self.log.iter())
                .filter_map(|logged| match logged {
                    Logged::Probe(node) => Some(node.clone()),
                    _ => None,
                })
                .collect()
        }

        fn reply(&mut self, node: &Path) -> Reply {
            let replies = self.replies.iter_mut().find(|(at, _)| at == node);
            let reply = match replies {
                Some((_, replies)) if replies.len() > 1 => replies.pop_front(),
                Some((_, replies)) => replies.front().cloned(),
                None => None,
            };
            reply.unwrap_or(Reply::Rule)
        }
    }

    impl ArrivalSystem for System {
        fn watch_dir(&mut self, dir: Dir) -> Placed {
            self.log.push(Logged::WatchDir(dir));
            if !self.dirs.contains(&dir) {
                self.remade(dir);
                Placed::No
            } else if self.watched.contains(&dir) {
                Placed::Same
            } else {
                self.watched.push(dir);
                Placed::New
            }
        }

        fn next(&mut self) -> Option<Vec<Event>> {
            let (change, events) = self.batches.pop_front()?;
            change(self);
            Some(events)
        }

        fn links(&mut self) -> Vec<OsString> {
            self.log.push(Logged::Links);
            self.targets.iter().map(|(name, _)| name.clone()).collect()
        }

        fn target(&mut self, name: &OsStr) -> Option<PathBuf> {
            self.log.push(Logged::Target(name.to_os_string()));
            let found = self.targets.iter().find(|(at, _)| at == name);
            found.map(|(_, target)| target.clone())
        }

        fn probe(&mut self, node: &Path) -> Probe {
            self.log.push(Logged::Probe(node.to_path_buf()));
            match self.reply(node) {
                Reply::Is(probe) => probe,
                Reply::Panic => panic!("planted in the probe"),
                Reply::Rule => probe_listed(&self.calls, &self.listed, node),
            }
        }
    }

    fn node(n: u32) -> PathBuf {
        PathBuf::from(format!("/dev/video{n}"))
    }

    fn appeared(dir: Dir, name: &str) -> Event {
        Event::Appeared {
            dir,
            name: name.into(),
        }
    }

    fn moved_in(name: &str) -> Event {
        appeared(Dir::ByPath, name)
    }

    /// `IN_ATTRIB` of `/dev/<name>`, as the `/dev` watch reports it.
    fn attribute(name: &str) -> Event {
        Event::Attribute { name: name.into() }
    }

    fn removed(name: &str) -> Event {
        Event::Removed { name: name.into() }
    }

    /// Runs the loop to its end, which the script ends with the loss of
    /// `/dev`; how many arrivals were announced.
    fn run(sys: &mut System) -> usize {
        sys.events([Event::DirGone(Dir::Dev)]);
        run_as_scripted(sys)
    }

    fn run_as_scripted(sys: &mut System) -> usize {
        let Some(mut tracker) = place(sys) else {
            return 0;
        };
        let announced = Cell::new(0);
        watch(sys, &mut tracker, || announced.set(announced.get() + 1));
        announced.get()
    }

    const CAMERA: u32 = CAP_VIDEO_CAPTURE | CAP_STREAMING;
    const USB: &str = "pci-0000:00:14.0-usb-0:1:1.0-video-index0";
    const BUILT_IN: &str = "pci-0000:00:14.0-usb-0:5:1.0-video-index0";

    fn capability(driver: &[u8], card: &[u8], device_caps: u32) -> Capability {
        let mut capability = Capability::zeroed();
        capability.driver[..driver.len()].copy_from_slice(driver);
        capability.card[..card.len()].copy_from_slice(card);
        capability.device_caps = device_caps;
        capability
    }

    /// Scripts one node that opens and answers `QUERYCAP`.
    fn opens(calls: &Scripted, device_caps: u32) {
        calls.push(Answer::Open(Ok(())));
        let answer = capability(b"uvcvideo", b"Webcam", device_caps);
        calls.push(Answer::QueryCapability(Ok(answer)));
    }

    /// One camera present before the watch and one that arrives after.
    fn present_and_new() -> System {
        let mut sys = System::new();
        sys.link(BUILT_IN, "../../video0");
        sys.link(USB, "../../video2");
        sys.answers(0, [Reply::Is(Probe::Camera)]);
        sys.answers(2, [Reply::Is(Probe::Camera)]);
        sys.events([moved_in(USB)]);
        sys
    }

    #[test]
    fn a_new_cameras_link_notifies_once() {
        let mut sys = present_and_new();
        assert_eq!(run(&mut sys), 1);
        assert_eq!(sys.probes(), [node(2)]);
    }

    #[test]
    fn a_link_present_before_the_watch_never_notifies() {
        let mut sys = present_and_new();
        run(&mut sys);
        assert!(!sys.log.contains(&Logged::Links), "{:?}", sys.log);
        assert!(!sys.log.contains(&Logged::Target(BUILT_IN.into())));
        assert!(!sys.probes().contains(&node(0)));
    }

    #[test]
    fn the_temporary_name_does_not_notify_and_is_not_probed() {
        let mut sys = System::new();
        let temporary = ".#pci-0000:00:14.0-usb-0:1:1.0-video-index0a1b2c3";
        sys.link(temporary, "../../video2");
        sys.answers(2, [Reply::Is(Probe::Camera)]);
        sys.events([moved_in(temporary)]);
        assert_eq!(run(&mut sys), 0);
        let read = |logged: &Logged| matches!(logged, Logged::Target(_) | Logged::Probe(_));
        assert!(!sys.log.iter().any(read), "{:?}", sys.log);
    }

    #[test]
    fn the_probe_closes_the_node_before_the_callback_runs() {
        let mut sys = System::new();
        sys.link(USB, "../../video2");
        opens(&sys.calls, CAMERA);
        sys.events([moved_in(USB), Event::DirGone(Dir::Dev)]);
        let calls = sys.calls.clone();
        let mut tracker = place(&mut sys).unwrap();
        let last = RefCell::new(Vec::new());
        watch(&mut sys, &mut tracker, || {
            last.borrow_mut().push(calls.log().last().cloned());
        });
        let open = calls.log()[0].clone();
        assert_eq!(open, Call::Open(node(2)));
        assert!(
            matches!(last.into_inner()[..], [Some(Call::Close(_))]),
            "{:?}",
            calls.log()
        );
    }

    #[test]
    fn garims_own_camera_never_notifies() {
        let mut sys = System::new();
        sys.link(USB, "../../video2");
        sys.calls.name(&node(2), "Garim Camera\n");
        sys.events([moved_in(USB)]);
        assert_eq!(run(&mut sys), 0);
        assert_eq!(sys.calls.log(), [], "Garim Camera was opened");
    }

    #[test]
    fn garims_camera_whose_name_cannot_be_read_is_refused_after_querycap() {
        let mut sys = System::new();
        sys.link(USB, "../../video2");
        sys.calls.push(Answer::Open(Ok(())));
        let garim = capability(b"v4l2 loopback", b"Garim Camera", CAMERA);
        sys.calls.push(Answer::QueryCapability(Ok(garim)));
        sys.events([moved_in(USB)]);
        assert_eq!(run(&mut sys), 0);
        let log = sys.calls.log();
        assert!(
            matches!(
                log[..],
                [Call::Open(_), Call::QueryCapability(_), Call::Close(_)]
            ),
            "{log:?}"
        );
    }

    #[test]
    fn a_metadata_an_output_and_a_vbi_node_never_notify() {
        let mut sys = System::new();
        sys.link("meta", "../../video2");
        sys.link("output", "../../video3");
        sys.link("vbi", "../../vbi0");
        opens(&sys.calls, CAP_META_CAPTURE | CAP_STREAMING);
        opens(&sys.calls, CAP_VIDEO_OUTPUT | CAP_STREAMING);
        sys.events([moved_in("meta"), moved_in("output"), moved_in("vbi")]);
        // Neither is held: their attribute changes probe nothing.
        sys.events([attribute("video2"), attribute("video3")]);
        assert_eq!(run(&mut sys), 0);
        assert_eq!(sys.probes(), [node(2), node(3)]);
    }

    #[test]
    fn two_capture_nodes_of_one_device_notify_twice() {
        let mut sys = System::new();
        sys.link("index0", "../../video2");
        sys.link("index2", "../../video4");
        sys.answers(2, [Reply::Is(Probe::Camera)]);
        sys.answers(4, [Reply::Is(Probe::Camera)]);
        sys.events([moved_in("index0"), moved_in("index2")]);
        assert_eq!(run(&mut sys), 2);
    }

    #[test]
    fn a_link_whose_node_is_refused_for_access_is_probed_again_at_its_next_attribute_event() {
        let mut sys = System::new();
        sys.link(USB, "../../video2");
        sys.calls.push(Answer::Open(Err(Errno(libc::EACCES))));
        sys.calls.push(Answer::Open(Err(Errno(libc::EPERM))));
        opens(&sys.calls, CAMERA);
        sys.events([moved_in(USB)]);
        sys.events([attribute("video2")]);
        sys.events([attribute("video2")]);
        // Settled: a later change of its attributes probes nothing.
        sys.events([attribute("video2")]);
        assert_eq!(run(&mut sys), 1);
        assert_eq!(sys.probes(), [node(2), node(2), node(2)]);
    }

    #[test]
    fn an_acl_event_read_before_the_link_is_harmless() {
        let mut sys = System::new();
        sys.link(USB, "../../video2");
        sys.answers(2, [Reply::Is(Probe::Camera)]);
        // The ACL was applied before the link's event was read: the node is
        // not held yet, so its attribute change probes nothing, and the
        // link's probe finds the access already there.
        sys.events([attribute("video2"), moved_in(USB)]);
        assert_eq!(run(&mut sys), 1);
        assert_eq!(sys.probes(), [node(2)]);
    }

    #[test]
    fn an_acl_event_after_the_link_announces() {
        let mut sys = System::new();
        sys.link(USB, "../../video2");
        let refused = Reply::Is(Probe::RefusedForAccess);
        sys.answers(2, [refused, Reply::Is(Probe::Camera)]);
        sys.events([moved_in(USB), attribute("video2")]);
        assert_eq!(run(&mut sys), 1);
        assert_eq!(sys.probes(), [node(2), node(2)]);
    }

    #[test]
    fn a_held_node_that_fails_once_is_still_asked_again() {
        let mut sys = System::new();
        sys.link(USB, "../../video2");
        let refused = Reply::Is(Probe::RefusedForAccess);
        let failed = Reply::Is(Probe::Failed);
        sys.answers(2, [refused, failed, Reply::Is(Probe::Camera)]);
        sys.events([moved_in(USB)]);
        sys.events([attribute("video2")]);
        sys.events([attribute("video2")]);
        assert_eq!(run(&mut sys), 1);
        assert_eq!(sys.probes(), [node(2), node(2), node(2)]);
    }

    #[test]
    fn a_busy_node_is_probed_once() {
        let mut sys = System::new();
        sys.link(USB, "../../video2");
        sys.calls.push(Answer::Open(Err(Errno(libc::EBUSY))));
        sys.events([moved_in(USB), attribute("video2")]);
        assert_eq!(run(&mut sys), 0);
        assert_eq!(sys.probes(), [node(2)]);
    }

    #[test]
    fn a_refused_node_that_is_removed_or_is_no_camera_is_dropped() {
        let mut sys = System::new();
        sys.link("removed", "../../video2");
        sys.link("no-camera", "../../video3");
        let refused = Reply::Is(Probe::RefusedForAccess);
        sys.answers(2, [refused.clone()]);
        sys.answers(3, [refused, Reply::Is(Probe::NotACamera)]);
        sys.events([moved_in("removed"), moved_in("no-camera")]);
        sys.events([removed("video2"), attribute("video2")]);
        sys.events([attribute("video3"), attribute("video3")]);
        assert_eq!(run(&mut sys), 0);
        let probes = sys.probes();
        assert_eq!(probes.iter().filter(|n| **n == node(2)).count(), 1);
        assert_eq!(probes.iter().filter(|n| **n == node(3)).count(), 2);
    }

    #[test]
    fn a_link_that_leads_outside_dev_video_is_not_opened() {
        let mut sys = System::new();
        let targets = [
            "/etc/passwd",
            "../../sda",
            "../../video1x",
            "/dev/video0",
            "../video0",
            "../../video",
            "../../../dev/video0",
            "../../v4l/video0",
            "../../video99999999999",
            "../../video01",
        ];
        for (index, target) in targets.into_iter().enumerate() {
            let name = format!("link{index}");
            sys.link(&name, target);
            sys.events([moved_in(&name)]);
        }
        // Rebuilding the path from the number would reach these.
        sys.answers(0, [Reply::Is(Probe::Camera)]);
        sys.answers(1, [Reply::Is(Probe::Camera)]);
        assert_eq!(run(&mut sys), 0);
        // `video01` has the form but is not among the listing's nodes.
        assert_eq!(sys.probes(), [PathBuf::from("/dev/video01")]);
        assert_eq!(sys.calls.log(), [], "a node was opened");
    }

    /// One `struct inotify_event` as the kernel writes it, the name padded
    /// with NULs.
    fn raw(wd: i32, mask: u32, name: &str) -> Vec<u8> {
        let padded = if name.is_empty() { 0 } else { 16 };
        let mut bytes = Vec::new();
        bytes.extend(wd.to_ne_bytes());
        bytes.extend(mask.to_ne_bytes());
        bytes.extend(0u32.to_ne_bytes());
        bytes.extend(u32::try_from(padded).unwrap().to_ne_bytes());
        bytes.extend(name.as_bytes());
        bytes.resize(bytes.len() + padded - name.len(), 0);
        bytes
    }

    /// The tracker's events for the kernel's `raw` on `by-path` (watch 3).
    fn read_on_by_path(raw: &[u8]) -> Vec<Event> {
        let mut watches = DirWatches::default();
        watches.placed(Dir::ByPath, 3);
        let mut events = Vec::new();
        watches.parse(raw, &mut events);
        events
    }

    #[test]
    fn a_final_name_that_only_moves_in_notifies() {
        let mut sys = System::new();
        sys.link("cam", "../../video2");
        sys.link(".#cama1b2", "../../video2");
        sys.answers(2, [Reply::Is(Probe::Camera)]);
        let mut bytes = raw(3, libc::IN_CREATE, ".#cama1b2");
        bytes.extend(raw(3, libc::IN_MOVED_FROM, ".#cama1b2"));
        bytes.extend(raw(3, libc::IN_MOVED_TO, "cam"));
        sys.events(read_on_by_path(&bytes));
        assert_eq!(run(&mut sys), 1);
        assert_eq!(sys.probes(), [node(2)]);
    }

    #[test]
    fn a_final_name_created_directly_notifies() {
        let mut sys = System::new();
        sys.link("cam", "../../video2");
        sys.answers(2, [Reply::Is(Probe::Camera)]);
        sys.events(read_on_by_path(&raw(3, libc::IN_CREATE, "cam")));
        assert_eq!(run(&mut sys), 1);
    }

    #[test]
    fn a_camera_removed_and_plugged_again_notifies_again() {
        let mut sys = System::new();
        sys.link(USB, "../../video2");
        sys.answers(2, [Reply::Is(Probe::Camera)]);
        // Another camera keeps `by-path`, so only the link comes and goes.
        sys.events([moved_in(USB)]);
        sys.events([moved_in(USB)]);
        assert_eq!(run(&mut sys), 2);
    }

    /// A tracker started with the three directories present.
    fn started(sys: &mut System) -> Tracker {
        place(sys).unwrap()
    }

    #[test]
    fn the_last_camera_unplugged_and_plugged_again_notifies_again() {
        let mut sys = System::new();
        sys.answers(2, [Reply::Is(Probe::Camera)]);
        let mut tracker = started(&mut sys);
        sys.link(USB, "../../video2");
        assert!(tracker.on(moved_in(USB), &mut sys));
        // Unplugged: udev removes the link, `by-path`, then `v4l`.
        sys.targets.clear();
        sys.dirs = vec![Dir::Dev];
        assert!(!tracker.on(Event::DirGone(Dir::ByPath), &mut sys));
        assert!(!tracker.on(Event::DirGone(Dir::V4l), &mut sys));
        // Plugged again: the directories come back, then the link.
        sys.dirs = Dir::ALL.to_vec();
        assert!(!tracker.on(appeared(Dir::Dev, "v4l"), &mut sys));
        sys.link(USB, "../../video2");
        assert!(tracker.on(moved_in(USB), &mut sys));
    }

    #[test]
    fn a_link_made_before_the_new_watch_landed_is_found_by_the_scan() {
        let mut sys = System::new();
        sys.dirs = vec![Dir::Dev];
        sys.answers(2, [Reply::Is(Probe::Camera)]);
        let mut tracker = place(&mut sys).unwrap();
        // udev made `v4l`, `by-path` and the link before the watch landed.
        sys.dirs = Dir::ALL.to_vec();
        sys.link(USB, "../../video2");
        assert!(tracker.on(appeared(Dir::Dev, "v4l"), &mut sys));
        assert_eq!(sys.probes(), [node(2)]);
    }

    #[test]
    fn the_directory_appearing_later_is_watched_from_then_on() {
        let mut sys = System::new();
        sys.dirs = vec![Dir::Dev];
        sys.answers(2, [Reply::Is(Probe::Camera)]);
        let mut tracker = place(&mut sys).unwrap();
        sys.dirs.push(Dir::V4l);
        assert!(!tracker.on(appeared(Dir::Dev, "v4l"), &mut sys));
        sys.dirs.push(Dir::ByPath);
        assert!(!tracker.on(appeared(Dir::V4l, "by-path"), &mut sys));
        sys.link(USB, "../../video2");
        assert!(tracker.on(moved_in(USB), &mut sys));
        // A second appearance of the same directory reads nothing.
        let before = sys.log.len();
        assert!(!tracker.on(appeared(Dir::V4l, "by-path"), &mut sys));
        assert_eq!(sys.log[before..], [Logged::WatchDir(Dir::ByPath)]);
    }

    #[test]
    fn losing_the_watch_on_dev_ends_the_thread_quietly() {
        let mut sys = System::new();
        sys.link("before", "../../video2");
        sys.link("after", "../../video3");
        sys.answers(2, [Reply::Is(Probe::Camera)]);
        sys.answers(3, [Reply::Is(Probe::Camera)]);
        sys.events([moved_in("before")]);
        sys.events([Event::DirGone(Dir::Dev), moved_in("after")]);
        sys.events([moved_in("after")]);
        let (announced, warnings) = warnings_of(|| run_as_scripted(&mut sys));
        assert_eq!(announced, 1);
        assert_eq!(warnings, [] as [String; 0]);
        assert_eq!(sys.probes(), [node(2)]);
        assert_eq!(sys.batches.len(), 1, "the loop read on after losing /dev");
    }

    #[test]
    fn an_overflow_of_the_watch_notifies_once() {
        let mut sys = System::new();
        sys.events([Event::Overflow]);
        assert_eq!(run(&mut sys), 1);
    }

    #[test]
    fn an_overflow_re_places_the_watches_and_probes_the_held_nodes() {
        let mut sys = System::new();
        sys.link(USB, "../../video2");
        let refused = Reply::Is(Probe::RefusedForAccess);
        sys.answers(2, [refused, Reply::Is(Probe::Camera)]);
        sys.events([moved_in(USB)]);
        sys.events([Event::Overflow]);
        assert_eq!(run(&mut sys), 1);
        let at = sys
            .log
            .iter()
            .rposition(|l| *l == Logged::WatchDir(Dir::Dev));
        let expected = [
            Logged::WatchDir(Dir::Dev),
            Logged::WatchDir(Dir::V4l),
            Logged::WatchDir(Dir::ByPath),
            Logged::Probe(node(2)),
        ];
        assert_eq!(sys.log[at.unwrap()..], expected);
    }

    fn counting(calls: &Arc<Mutex<u32>>) -> Callback {
        let calls = Arc::clone(calls);
        Arc::new(move || *calls.lock().unwrap() += 1)
    }

    fn calls() -> Arc<Mutex<u32>> {
        Arc::new(Mutex::new(0))
    }

    #[test]
    fn a_later_registration_replaces_the_callback() {
        let slot = Slot::new();
        let (first, second) = (calls(), calls());
        slot.set(counting(&first));
        slot.set(counting(&second));
        slot.announce();
        assert_eq!((*first.lock().unwrap(), *second.lock().unwrap()), (0, 1));
    }

    #[test]
    fn a_callback_that_registers_again_does_not_deadlock() {
        static REGISTERING: Slot = Slot::new();
        let later = calls();
        let next = counting(&later);
        REGISTERING.set(Arc::new(move || REGISTERING.set(Arc::clone(&next))));
        REGISTERING.announce();
        REGISTERING.announce();
        assert_eq!(*later.lock().unwrap(), 1);
    }

    #[test]
    fn a_panicking_callback_or_probe_does_not_end_the_watcher() {
        let mut sys = System::new();
        sys.link("panics", "../../video2");
        sys.link(USB, "../../video3");
        sys.answers(2, [Reply::Panic]);
        sys.answers(3, [Reply::Is(Probe::Camera)]);
        sys.events([moved_in("panics")]);
        sys.events([moved_in(USB)]);
        sys.events([moved_in(USB), Event::DirGone(Dir::Dev)]);
        let slot = Slot::new();
        let called = calls();
        let counted = counting(&called);
        slot.set(Arc::new(move || {
            counted();
            panic!("planted in the callback");
        }));
        let mut tracker = started(&mut sys);
        let ((), warnings) = warnings_of(|| watch(&mut sys, &mut tracker, || slot.announce()));
        assert_eq!(*called.lock().unwrap(), 2);
        assert_eq!(warnings, [PANICKED; 3], "one per panic");
        assert!(sys.batches.is_empty());
    }

    /// The thread half (`inotify_init1` or the spawn failing) has no seam
    /// and is not tested here.
    #[test]
    fn a_watch_that_cannot_be_made_reports_nothing() {
        let mut sys = System::new();
        sys.dirs.clear();
        assert!(place(&mut sys).is_none());
        assert_eq!(sys.log, [Logged::WatchDir(Dir::Dev)]);
    }

    #[test]
    fn a_stale_ignored_of_a_replaced_directory_watch_changes_nothing() {
        let mut watches = DirWatches::default();
        watches.placed(Dir::Dev, 1);
        watches.placed(Dir::ByPath, 3);
        watches.placed(Dir::ByPath, 7);
        let mut bytes = raw(3, libc::IN_IGNORED, "");
        bytes.extend(raw(7, libc::IN_IGNORED, ""));
        bytes.extend(raw(7, libc::IN_IGNORED, ""));
        let mut events = Vec::new();
        watches.parse(&bytes, &mut events);
        assert!(
            matches!(events[..], [Event::DirGone(Dir::ByPath)]),
            "{events:?}"
        );
    }

    #[test]
    fn the_kernels_events_are_read_by_their_watch() {
        let mut watches = DirWatches::default();
        watches.placed(Dir::Dev, 1);
        watches.placed(Dir::V4l, 2);
        let mut bytes = raw(1, libc::IN_CREATE | libc::IN_ISDIR, "v4l");
        bytes.extend(raw(2, libc::IN_CREATE, "by-path"));
        bytes.extend(raw(1, libc::IN_ATTRIB, "video3"));
        bytes.extend(raw(1, libc::IN_DELETE, "video3"));
        // Other `/dev` entries, and a watch that is no longer mapped, give
        // nothing.
        bytes.extend(raw(1, libc::IN_ATTRIB, "tty1"));
        bytes.extend(raw(1, libc::IN_CREATE, "tty1"));
        bytes.extend(raw(1, libc::IN_CREATE, "video3"));
        bytes.extend(raw(1, libc::IN_DELETE, "video1x"));
        bytes.extend(raw(9, libc::IN_ATTRIB, "video3"));
        bytes.extend(raw(9, libc::IN_IGNORED, ""));
        bytes.extend(raw(-1, libc::IN_Q_OVERFLOW, ""));
        bytes.extend(raw(1, libc::IN_UNMOUNT, ""));
        // A truncated event at the end is dropped.
        bytes.extend(&raw(2, libc::IN_CREATE, "cut")[..20]);
        let mut events = Vec::new();
        watches.parse(&bytes, &mut events);
        let named = |event: &Event, at: Dir, expected: &str| matches!(event, Event::Appeared { dir, name } if *dir == at && name == expected);
        assert_eq!(events.len(), 6, "{events:?}");
        assert!(named(&events[0], Dir::Dev, "v4l"));
        assert!(named(&events[1], Dir::V4l, "by-path"));
        let video3 = |name: &OsString| name == "video3";
        assert!(
            matches!(&events[2..], [
                Event::Attribute { name: attributed },
                Event::Removed { name: removed },
                Event::Overflow,
                Event::DirGone(Dir::Dev)
            ] if video3(attributed) && video3(removed)),
            "{events:?}"
        );
    }

    #[test]
    fn a_new_node_at_a_held_number_is_still_probed() {
        let mut sys = System::new();
        sys.link(USB, "../../video2");
        let refused = Reply::Is(Probe::RefusedForAccess);
        // The first device stays refused, and held; a new one at its
        // number, whose removal was not read yet, opens.
        sys.answers(2, [refused, Reply::Is(Probe::Camera)]);
        sys.events([moved_in(USB)]);
        sys.events([moved_in(USB)]);
        assert_eq!(run(&mut sys), 1);
        assert_eq!(sys.probes().len(), 2);
    }

    #[test]
    fn a_camera_plugged_before_the_thread_first_runs_is_announced() {
        let mut sys = System::new();
        sys.answers(2, [Reply::Is(Probe::Camera)]);
        // Plugged right after the watches land: the kernel queues it.
        let plugged = |sys: &mut System| sys.link(USB, "../../video2");
        sys.after(plugged, [moved_in(USB), Event::DirGone(Dir::Dev)]);
        // `place` is what `start` runs on `on_arrival`'s thread before the
        // spawn: it places every watch and reads no event.
        let mut tracker = place(&mut sys).unwrap();
        let placed: Vec<_> = Dir::ALL.into_iter().map(Logged::WatchDir).collect();
        assert_eq!(sys.log, placed);
        assert_eq!(sys.batches.len(), 1, "placing the watches read events");
        // The thread's half.
        let announced = Cell::new(0);
        watch(&mut sys, &mut tracker, || {
            announced.set(announced.get() + 1)
        });
        assert_eq!(announced.get(), 1);
    }

    #[test]
    fn a_read_error_ends_the_thread_with_one_warning() {
        let mut sys = System::new();
        sys.link(USB, "../../video2");
        sys.answers(2, [Reply::Is(Probe::Camera)]);
        sys.events([moved_in(USB)]);
        let (announced, warnings) = warnings_of(|| run_as_scripted(&mut sys));
        assert_eq!(announced, 1);
        assert_eq!(warnings, [READ_FAILED]);
    }

    #[test]
    fn the_by_path_watch_takes_renamed_links() {
        let has = |dir: Dir, bits: u32| dir.mask() & bits == bits;
        let created = libc::IN_CREATE | libc::IN_ONLYDIR;
        assert!(has(Dir::ByPath, created | libc::IN_MOVED_TO));
        assert!(has(Dir::Dev, created | libc::IN_ATTRIB | libc::IN_DELETE));
        assert!(has(Dir::V4l, created));
    }

    /// A fresh, empty directory for one test, removed by the caller.
    fn scratch_dir(name: &str) -> PathBuf {
        let name = format!("garim-arrival-{}-{name}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn a_link_is_read_and_never_followed() {
        let dir = scratch_dir("links");
        std::os::unix::fs::symlink("../../video7", dir.join("cam")).unwrap();
        let target = read_target(&dir, OsStr::new("cam"));
        let missing = read_target(&dir, OsStr::new("none"));
        std::fs::remove_dir_all(&dir).unwrap();
        // The target does not exist: following the link would fail.
        assert_eq!(target, Some(PathBuf::from("../../video7")));
        assert_eq!(missing, None);
    }

    #[test]
    fn a_node_not_among_the_roots_video_entries_is_not_opened() {
        let dir = scratch_dir("nodes");
        std::fs::write(dir.join("video0"), b"").unwrap();
        let calls = Scripted::new();
        let absent = probe_under(&calls, &dir, &dir.join("video1"));
        let unlisted = probe_under(&calls, &dir, Path::new("/dev/video0"));
        assert_eq!((absent, unlisted), (Probe::NotACamera, Probe::NotACamera));
        assert_eq!(calls.log(), [], "a node was opened");
        // A node among the entries goes to the listing's rule.
        calls.push(Answer::Open(Err(Errno(libc::EBUSY))));
        let listed = probe_under(&calls, &dir, &dir.join("video0"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(listed, Probe::Failed);
        assert_eq!(calls.log(), [Call::Open(dir.join("video0"))]);
    }

    #[test]
    fn a_directory_replaced_before_its_ignored_arrives_is_watched() {
        let mut sys = System::new();
        sys.answers(2, [Reply::Is(Probe::Camera)]);
        let mut tracker = started(&mut sys);
        // `by-path` is removed while another process holds it open, so its
        // `IN_IGNORED` comes late, and is made again with a link in it.
        sys.remade(Dir::ByPath);
        sys.link(USB, "../../video2");
        assert!(tracker.on(appeared(Dir::V4l, "by-path"), &mut sys));
        assert_eq!(sys.probes(), [node(2)]);
        // The same for `v4l`, and the `by-path` inside it.
        sys.targets.clear();
        sys.remade(Dir::V4l);
        sys.remade(Dir::ByPath);
        sys.link(BUILT_IN, "../../video2");
        assert!(tracker.on(appeared(Dir::Dev, "v4l"), &mut sys));
    }

    #[test]
    fn the_loop_goes_on_after_by_path_goes() {
        let mut sys = System::new();
        sys.answers(2, [Reply::Is(Probe::Camera)]);
        let gone = |sys: &mut System| sys.dirs = vec![Dir::Dev, Dir::V4l];
        sys.after(gone, [Event::DirGone(Dir::ByPath)]);
        let back = |sys: &mut System| sys.dirs = Dir::ALL.to_vec();
        sys.after(back, [appeared(Dir::V4l, "by-path")]);
        let plugged = |sys: &mut System| sys.link(USB, "../../video2");
        sys.after(plugged, [moved_in(USB)]);
        assert_eq!(run(&mut sys), 1);
    }

    #[test]
    fn by_path_already_back_when_its_watch_goes_is_scanned_at_once() {
        let mut sys = System::new();
        sys.answers(2, [Reply::Is(Probe::Camera)]);
        let mut tracker = started(&mut sys);
        sys.remade(Dir::ByPath);
        sys.link(USB, "../../video2");
        assert!(tracker.on(Event::DirGone(Dir::ByPath), &mut sys));
        assert_eq!(sys.probes(), [node(2)]);
    }

    /// The WARN messages the code under test logs, for tests that assert
    /// which warnings it gives. One subscriber serves the whole test
    /// process, installed as the global default on first use, and each
    /// thread keeps its own list: `tracing-core` caches per callsite whether
    /// it is enabled, and a subscriber scoped to one thread can leave a
    /// callsite cached as "never" when another thread reaches it first
    /// (tokio-rs/tracing issues 3611 and 2874). Being always interested at
    /// WARN keeps every callsite enabled.
    mod warnings {
        use std::cell::RefCell;
        use std::fmt::Debug;
        use std::sync::OnceLock;

        use tracing::field::{Field, Visit};
        use tracing::level_filters::LevelFilter;
        use tracing::{Event, Level, Metadata, Subscriber, span};

        thread_local! {
            /// `Some` while `warnings_of` runs on this thread.
            static CAUGHT: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
        }

        static INSTALLED: OnceLock<bool> = OnceLock::new();

        /// Runs `body` and returns its result with the messages of the WARN
        /// events logged on THIS thread while it ran.
        pub(super) fn warnings_of<T>(body: impl FnOnce() -> T) -> (T, Vec<String>) {
            let installed =
                *INSTALLED.get_or_init(|| tracing::subscriber::set_global_default(Catch).is_ok());
            assert!(installed, "another global tracing subscriber was installed");
            tracing::callsite::rebuild_interest_cache();
            CAUGHT.with(|caught| *caught.borrow_mut() = Some(Vec::new()));
            let result = body();
            let caught = CAUGHT.with(|caught| caught.borrow_mut().take());
            (result, caught.unwrap_or_default())
        }

        struct Catch;

        struct Message(String);

        impl Visit for Message {
            fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
                if field.name() == "message" {
                    self.0 = format!("{value:?}");
                }
            }
        }

        impl Subscriber for Catch {
            fn enabled(&self, metadata: &Metadata<'_>) -> bool {
                *metadata.level() <= Level::WARN
            }
            fn max_level_hint(&self) -> Option<LevelFilter> {
                Some(LevelFilter::WARN)
            }
            fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
                span::Id::from_u64(1)
            }
            fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
            fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
            fn event(&self, event: &Event<'_>) {
                if *event.metadata().level() != Level::WARN {
                    return;
                }
                let mut message = Message(String::new());
                event.record(&mut message);
                let _ = CAUGHT.try_with(|caught| {
                    if let Some(caught) = caught.borrow_mut().as_mut() {
                        caught.push(message.0);
                    }
                });
            }
            fn enter(&self, _: &span::Id) {}
            fn exit(&self, _: &span::Id) {}
        }
    }
}
