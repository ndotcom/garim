// SPDX-License-Identifier: GPL-3.0-or-later
//! `--export-dir`: the sent frames, numbered below `--export-max-frames`,
//! written as raw BGRA files into a directory the user named, and nothing
//! else. The privacy rules allow a development tool this and no more: off
//! unless a directory is given, the directory empty and outside any git
//! work tree, files created and never overwritten.
//!
//! The directory is checked before the pipeline starts ([`checked_dir`]),
//! and only the path it resolves to is used after. One writer thread
//! ([`start`]) is the only code that touches the disk; the reader hands it
//! each sent frame's bytes through a bounded queue and never waits on it.
//! The first error ends all writing, and nothing is ever removed, truncated
//! or renamed: a file this run did not create is never touched, and at most
//! one partial file is left, the highest-numbered one it wrote.
//!
//! No path is ever printed, formatted into an error or kept in a type that
//! can print itself: a directory's name can carry a person's name. Errors
//! carry an [`io::ErrorKind`] only.

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::{self, JoinHandle};

/// Why a directory is refused. Fieldless but for an error kind: nothing
/// here can hold a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// `GIT_DIR` or `GIT_WORK_TREE` is set: git may treat any directory as
    /// part of a work tree.
    GitEnvironment,
    /// The path does not resolve: it does not exist.
    Missing,
    NotADirectory,
    /// It holds an entry, hidden ones counted.
    NotEmpty,
    /// The walk was handed a path that is not absolute.
    Relative,
    /// A `.git` entry is at the directory or above it.
    WorkTree,
    /// Any other error while resolving, listing or probing.
    Unreadable(io::ErrorKind),
}

impl Refusal {
    /// Fixed words; an unreadable path prints its error kind only.
    pub(crate) fn words(self) -> String {
        match self {
            Refusal::GitEnvironment => {
                "GIT_DIR or GIT_WORK_TREE is set (as inside a git hook): unset them".to_owned()
            }
            Refusal::Missing => "the directory does not exist".to_owned(),
            Refusal::NotADirectory => "the path is not a directory".to_owned(),
            Refusal::NotEmpty => "the directory is not empty (hidden entries count)".to_owned(),
            Refusal::Relative => "the path did not resolve to an absolute one".to_owned(),
            Refusal::WorkTree => {
                "the directory is inside a git work tree (a .git entry at it or above)".to_owned()
            }
            Refusal::Unreadable(kind) => {
                format!("the directory or one above it could not be read ({kind})")
            }
        }
    }
}

/// Refuses `path` when `probe(<ancestor>/.git)` finds an entry at `path` or
/// any ancestor up to the root. The probe's `Ok` is an entry of any kind (a
/// dangling link too); `NotFound` goes on to the next ancestor; any other
/// error refuses, since an ancestor that cannot be read could hold the
/// entry. A path that is not absolute is refused unwalked: its ancestors
/// would stop short of the root.
pub(crate) fn outside_work_trees(
    path: &Path,
    mut probe: impl FnMut(&Path) -> io::Result<()>,
) -> Result<(), Refusal> {
    if !path.is_absolute() {
        return Err(Refusal::Relative);
    }
    for ancestor in path.ancestors() {
        match probe(&ancestor.join(".git")) {
            Ok(()) => return Err(Refusal::WorkTree),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(Refusal::Unreadable(error.kind())),
        }
    }
    Ok(())
}

/// The canonical path of `given`, which must be a directory. Every later
/// step uses this path, never `given`, so a `..` or a link is resolved
/// once, here.
pub(crate) fn resolved(given: &str) -> Result<PathBuf, Refusal> {
    let path = fs::canonicalize(given).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => Refusal::Missing,
        kind => Refusal::Unreadable(kind),
    })?;
    let metadata = fs::metadata(&path).map_err(|error| Refusal::Unreadable(error.kind()))?;
    if !metadata.is_dir() {
        return Err(Refusal::NotADirectory);
    }
    Ok(path)
}

/// The directory holds no entry; an error while listing refuses.
fn empty(dir: &Path) -> Result<(), Refusal> {
    let mut entries = fs::read_dir(dir).map_err(|error| Refusal::Unreadable(error.kind()))?;
    match entries.next() {
        None => Ok(()),
        Some(Ok(_)) => Err(Refusal::NotEmpty),
        Some(Err(error)) => Err(Refusal::Unreadable(error.kind())),
    }
}

/// The whole check, before any file exists: the git environment first (the
/// caller reads it as `var_os(..).is_some()`, so no test touches the
/// environment), then the directory resolved, empty, and outside every work
/// tree the walk can see. Returns the resolved path, the only one anything
/// later uses. `Path::exists` is not used: it turns an error into "absent".
pub(crate) fn checked_dir(
    given: &str,
    git_dir_set: bool,
    git_work_tree_set: bool,
) -> Result<PathBuf, Refusal> {
    if git_dir_set || git_work_tree_set {
        return Err(Refusal::GitEnvironment);
    }
    let dir = resolved(given)?;
    empty(&dir)?;
    outside_work_trees(&dir, |entry| fs::symlink_metadata(entry).map(drop))?;
    Ok(dir)
}

/// Frames the reader may have waiting for the writer: OBS's default cache
/// (`vi->cache_size = 6`); about 22 MB at 1280x720. A write was measured at
/// 5.2 ms at most against a 33 ms send period.
pub(crate) const EXPORT_QUEUE: usize = 6;

/// A send number and the bytes sent under it.
type Queued = (u64, Vec<u8>);

/// The reader's end of the queue. Never blocks, never touches the disk.
pub(crate) struct Exporter {
    queue: SyncSender<Queued>,
    max_frames: u64,
}

/// What became of one offer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Offered {
    Queued,
    /// The writer is behind: the frame is dropped, not written.
    Full,
    /// The writer stopped (a failure or a panic).
    Closed,
    /// The send number is at or past the limit: nothing is queued.
    PastLimit,
}

impl Exporter {
    /// Queues send `n`'s bytes without waiting; past the limit the bytes
    /// are dropped and nothing is queued.
    pub(crate) fn offer(&self, n: u64, bytes: Vec<u8>) -> Offered {
        if self.past_limit(n) {
            return Offered::PastLimit;
        }
        match self.queue.try_send((n, bytes)) {
            Ok(()) => Offered::Queued,
            Err(TrySendError::Full(_)) => Offered::Full,
            Err(TrySendError::Disconnected(_)) => Offered::Closed,
        }
    }

    /// Whether send `n` is at or past the limit, for a record the ring lost
    /// before it was read.
    pub(crate) fn past_limit(&self, n: u64) -> bool {
        n >= self.max_frames
    }
}

/// The writer thread and its count of files completely written, counted as
/// each is finished, so the count survives a panic of the writer.
pub(crate) struct Writer {
    handle: JoinHandle<Option<io::ErrorKind>>,
    written: Arc<AtomicU64>,
}

/// How the writer ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum WriterEnd {
    /// The queue closed and every frame in it was written.
    Drained,
    /// The first error, which ended all writing.
    Failed(io::ErrorKind),
    Panicked,
}

/// What the writer did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Finished {
    pub(crate) written: u64,
    pub(crate) end: WriterEnd,
}

/// Starts the writer thread ("replay-export") over the resolved directory,
/// which is moved into the thread and kept nowhere else. Fails only when
/// the thread cannot start; no file exists then.
pub(crate) fn start(dir: PathBuf, max_frames: u64) -> io::Result<(Exporter, Writer)> {
    let (queue, frames) = sync_channel(EXPORT_QUEUE);
    let written = Arc::new(AtomicU64::new(0));
    let count = Arc::clone(&written);
    let handle = thread::Builder::new()
        .name("replay-export".to_owned())
        .spawn(move || write_frames(&dir, frames, &count))?;
    Ok((Exporter { queue, max_frames }, Writer { handle, written }))
}

/// Writes each queued frame until the queue closes, or until the first
/// error, which is returned as its kind: the receiver is dropped with it,
/// so every later offer is `Closed`. No retry.
fn write_frames(
    dir: &Path,
    frames: Receiver<Queued>,
    written: &AtomicU64,
) -> Option<io::ErrorKind> {
    for (n, bytes) in frames {
        match write_one(dir, n, &bytes) {
            Ok(()) => {
                written.fetch_add(1, Ordering::Relaxed);
            }
            Err(error) => return Some(error.kind()),
        }
    }
    None
}

/// `<dir>/<n as six digits>.bgra` (wider numbers print wider), created new:
/// an existing file is an error and is left as it is. A failed write leaves
/// the partial file; nothing is synced (110 MB a second synced would make
/// the disk the thing measured) and the close is not checked (std has no
/// checked close short of a sync).
fn write_one(dir: &Path, n: u64, bytes: &[u8]) -> io::Result<()> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(format!("{n:06}.bgra")))?
        .write_all(bytes)
}

impl Writer {
    /// Waits until every `Exporter` is dropped and the write in progress
    /// returns (a stalled disk stalls it: not bounded), then says what the
    /// writer did. A panic of the writer is reported, never passed on.
    pub(crate) fn finish(self) -> Finished {
        let end = match self.handle.join() {
            Ok(None) => WriterEnd::Drained,
            Ok(Some(kind)) => WriterEnd::Failed(kind),
            Err(_) => WriterEnd::Panicked,
        };
        Finished {
            written: self.written.load(Ordering::Relaxed),
            end,
        }
    }
}

/// What the reader saw of the export; all zero without the flag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ExportSeen {
    /// Sends at or past the limit, read or lost.
    pub(crate) past_limit: u64,
    /// Sends below the limit that found the queue full.
    pub(crate) full: u64,
    /// Sends below the limit whose record the ring lost before the read.
    pub(crate) lost: u64,
}

/// What the report says of the export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ExportResult {
    pub(crate) written: u64,
    pub(crate) past_limit: u64,
    pub(crate) full: u64,
    pub(crate) lost: u64,
    pub(crate) end: WriterEnd,
}

impl ExportResult {
    /// The rows neither written nor past the limit, so that written, not
    /// written and past the limit add up to the rows. Saturates for the
    /// printed count; counts that exceed the rows are named by [`cause`].
    ///
    /// [`cause`]: ExportResult::cause
    pub(crate) fn not_written(&self, rows: u64) -> u64 {
        rows.saturating_sub(self.past_limit)
            .saturating_sub(self.written)
    }

    /// `None` when nothing is missing and the writer drained; else the first
    /// of these that holds, in fixed words. The last two cannot happen by
    /// the design (an offer that was queued is written unless the writer
    /// failed, and each row is counted once); they are printed rather than
    /// hidden if they do.
    pub(crate) fn cause(&self, rows: u64) -> Option<String> {
        match self.end {
            WriterEnd::Panicked => return Some("the writer panicked".to_owned()),
            WriterEnd::Failed(kind) => return Some(format!("a write failed ({kind})")),
            WriterEnd::Drained => {}
        }
        if self.full > 0 {
            return Some(format!("{} frames found the queue full", self.full));
        }
        if self.lost > 0 {
            return Some(format!("{} records were lost before the read", self.lost));
        }
        let Some(not_written) = rows
            .checked_sub(self.past_limit)
            .and_then(|rows| rows.checked_sub(self.written))
        else {
            return Some("the counts do not add up".to_owned());
        };
        (not_written > 0).then(|| "frames were not written".to_owned())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// A directory of its own under the system's temporary directory,
    /// removed on drop; a leftover of the same name is removed first.
    pub(crate) struct Scratch(PathBuf);

    static SCRATCHES: AtomicU64 = AtomicU64::new(0);

    impl Scratch {
        pub(crate) fn new() -> Scratch {
            let counter = SCRATCHES.fetch_add(1, Ordering::Relaxed);
            let name = format!("garim-replay-export-{}-{counter}", std::process::id());
            let path = std::env::temp_dir().join(name);
            let _ = fs::remove_dir_all(&path);
            fs::create_dir(&path).unwrap();
            Scratch(path)
        }

        pub(crate) fn path(&self) -> &Path {
            &self.0
        }

        /// The scratch's own name, unique to it: what no output may hold.
        pub(crate) fn name(&self) -> String {
            self.0.file_name().unwrap().to_str().unwrap().to_owned()
        }

        pub(crate) fn text(&self, parts: &[&str]) -> String {
            let mut path = self.0.clone();
            for part in parts {
                path.push(part);
            }
            path.to_str().unwrap().to_owned()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Every entry under `dir`, as paths relative to it.
    fn tree(dir: &Path) -> BTreeSet<PathBuf> {
        let mut found = BTreeSet::new();
        let mut pending = vec![dir.to_path_buf()];
        while let Some(at) = pending.pop() {
            for entry in fs::read_dir(&at).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path.clone());
                }
                found.insert(path.strip_prefix(dir).unwrap().to_path_buf());
            }
        }
        found
    }

    /// An absolute path on every system, never touched on disk.
    fn deep() -> PathBuf {
        std::env::temp_dir().join("a").join("b").join("c")
    }

    /// The pure walk over `path` with a probe that finds `.git` at
    /// `depth` ancestors above it; returns the result and what was probed.
    fn walk_with_git_at(path: &Path, depth: Option<usize>) -> (Result<(), Refusal>, Vec<PathBuf>) {
        let target = depth.map(|depth| path.ancestors().nth(depth).unwrap().join(".git"));
        let mut probed = Vec::new();
        let result = outside_work_trees(path, |entry| {
            probed.push(entry.to_path_buf());
            if Some(entry) == target.as_deref() {
                Ok(())
            } else {
                Err(io::ErrorKind::NotFound.into())
            }
        });
        (result, probed)
    }

    #[test]
    fn a_git_entry_at_the_directory_or_an_ancestor_is_refused() {
        let path = deep();
        for depth in [0, 1, 3] {
            let (result, probed) = walk_with_git_at(&path, Some(depth));
            assert_eq!(result, Err(Refusal::WorkTree), "depth {depth}");
            assert_eq!(probed.len(), depth + 1, "depth {depth}");
        }
    }

    #[test]
    fn an_unreadable_ancestor_is_refused() {
        let result = outside_work_trees(&deep(), |_| Err(io::ErrorKind::PermissionDenied.into()));
        assert_eq!(
            result,
            Err(Refusal::Unreadable(io::ErrorKind::PermissionDenied))
        );
    }

    #[test]
    fn a_relative_path_is_never_walked() {
        let mut called = false;
        let result = outside_work_trees(Path::new("out"), |_| {
            called = true;
            Ok(())
        });
        assert_eq!(result, Err(Refusal::Relative));
        assert!(!called);
    }

    #[test]
    fn a_path_with_no_git_entry_passes_and_probes_every_ancestor() {
        let path = deep();
        let (result, probed) = walk_with_git_at(&path, None);
        assert_eq!(result, Ok(()));
        // Paths under the temporary directory are compared, never printed:
        // a failure's log must not hold them.
        assert!(probed.first() == Some(&path.join(".git")));
        let last = probed.last().unwrap();
        // The last probe is `<root>/.git`: its parent is the root.
        assert!(last.parent().and_then(Path::parent).is_none());
        assert_eq!(probed.len(), path.ancestors().count());
    }

    #[test]
    fn git_dir_or_git_work_tree_in_the_environment_is_refused() {
        let scratch = Scratch::new();
        let missing = scratch.text(&["missing"]);
        for (git_dir, work_tree) in [(true, false), (false, true), (true, true)] {
            assert_eq!(
                checked_dir(&missing, git_dir, work_tree).err(),
                Some(Refusal::GitEnvironment)
            );
        }
    }

    #[test]
    fn a_directory_that_does_not_exist_is_refused() {
        let scratch = Scratch::new();
        let missing = scratch.text(&["missing"]);
        assert_eq!(
            checked_dir(&missing, false, false).err(),
            Some(Refusal::Missing)
        );
    }

    #[test]
    fn a_path_that_is_a_file_is_refused() {
        let scratch = Scratch::new();
        fs::write(scratch.path().join("plain"), b"x").unwrap();
        let file = scratch.text(&["plain"]);
        assert_eq!(
            checked_dir(&file, false, false).err(),
            Some(Refusal::NotADirectory)
        );
    }

    #[test]
    fn a_directory_that_is_not_empty_is_refused() {
        let scratch = Scratch::new();
        fs::write(scratch.path().join(".x"), b"x").unwrap();
        let dir = scratch.text(&[]);
        assert_eq!(
            checked_dir(&dir, false, false).err(),
            Some(Refusal::NotEmpty)
        );
    }

    #[test]
    fn the_resolved_path_is_the_canonical_one() {
        let scratch = Scratch::new();
        fs::create_dir(scratch.path().join("x")).unwrap();
        fs::create_dir(scratch.path().join("plain")).unwrap();
        let dotted = scratch.text(&["x", "..", "plain"]);
        let canonical = fs::canonicalize(scratch.path().join("plain")).unwrap();
        // Compared, never printed: a failure's log must not hold the path.
        assert!(resolved(&dotted) == Ok(canonical));
    }

    #[test]
    fn the_whole_check_refuses_a_directory_under_a_git_entry_by_its_reason() {
        let scratch = Scratch::new();
        fs::create_dir_all(scratch.path().join("repo").join(".git")).unwrap();
        fs::create_dir(scratch.path().join("repo").join("out")).unwrap();
        let out = scratch.text(&["repo", "out"]);
        assert_eq!(
            checked_dir(&out, false, false).err(),
            Some(Refusal::WorkTree)
        );
        // The dotted form: the reason comes through the whole wiring, on
        // the resolved path.
        let dotted = scratch.text(&["repo", ".", "out", "..", "out"]);
        assert_eq!(
            checked_dir(&dotted, false, false).err(),
            Some(Refusal::WorkTree)
        );
    }

    #[test]
    fn a_refusal_creates_no_file() {
        let scratch = Scratch::new();
        fs::write(scratch.path().join("plain"), b"x").unwrap();
        fs::create_dir(scratch.path().join("full")).unwrap();
        fs::write(scratch.path().join("full").join(".x"), b"x").unwrap();
        fs::create_dir_all(scratch.path().join("repo").join(".git")).unwrap();
        fs::create_dir(scratch.path().join("repo").join("out")).unwrap();
        let before = tree(scratch.path());
        let cases = [
            (scratch.text(&["missing"]), true),
            (scratch.text(&["missing"]), false),
            (scratch.text(&["plain"]), false),
            (scratch.text(&["full"]), false),
            (scratch.text(&["repo", "out"]), false),
        ];
        for (given, git_dir) in cases {
            assert!(checked_dir(&given, git_dir, false).is_err());
        }
        assert_eq!(tree(scratch.path()), before);
    }

    /// A queue the test fills and closes.
    fn queued(frames: Vec<Queued>) -> Receiver<Queued> {
        let (queue, receiver) = sync_channel(frames.len());
        for frame in frames {
            queue.try_send(frame).unwrap();
        }
        receiver
    }

    #[test]
    fn the_writer_writes_exactly_the_sent_bytes_under_the_send_number() {
        let scratch = Scratch::new();
        let frames = vec![
            (0, vec![1, 2, 3]),
            (7, vec![4, 5]),
            (1_000_000, vec![6, 7, 8, 9]),
        ];
        let written = AtomicU64::new(0);
        let end = write_frames(scratch.path(), queued(frames.clone()), &written);
        assert_eq!(end, None);
        assert_eq!(written.load(Ordering::Relaxed), 3);
        let names: BTreeSet<PathBuf> = ["000000.bgra", "000007.bgra", "1000000.bgra"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(tree(scratch.path()), names);
        for ((_, bytes), name) in frames
            .iter()
            .zip(["000000.bgra", "000007.bgra", "1000000.bgra"])
        {
            assert_eq!(&fs::read(scratch.path().join(name)).unwrap(), bytes);
        }
    }

    #[test]
    fn a_file_that_already_exists_is_neither_overwritten_nor_removed() {
        let scratch = Scratch::new();
        fs::write(scratch.path().join("000001.bgra"), [9, 9]).unwrap();
        let frames = vec![(0, vec![1]), (1, vec![2]), (2, vec![3])];
        let written = AtomicU64::new(0);
        let end = write_frames(scratch.path(), queued(frames), &written);
        assert_eq!(end, Some(io::ErrorKind::AlreadyExists));
        assert_eq!(written.load(Ordering::Relaxed), 1);
        assert_eq!(fs::read(scratch.path().join("000000.bgra")).unwrap(), [1]);
        assert_eq!(
            fs::read(scratch.path().join("000001.bgra")).unwrap(),
            [9, 9]
        );
        assert!(
            fs::symlink_metadata(scratch.path().join("000002.bgra"))
                .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        );
    }

    fn exporter(max_frames: u64) -> (Exporter, Receiver<Queued>) {
        let (queue, receiver) = sync_channel(EXPORT_QUEUE);
        (Exporter { queue, max_frames }, receiver)
    }

    #[test]
    fn a_full_queue_is_reported_without_blocking() {
        let (exporter, _receiver) = exporter(100);
        for n in 0..EXPORT_QUEUE as u64 {
            assert_eq!(exporter.offer(n, vec![1]), Offered::Queued);
        }
        assert_eq!(exporter.offer(EXPORT_QUEUE as u64, vec![1]), Offered::Full);
    }

    #[test]
    fn an_offer_past_the_limit_sends_nothing() {
        let (exporter, receiver) = exporter(3);
        assert_eq!(exporter.offer(3, vec![1]), Offered::PastLimit);
        assert_eq!(exporter.offer(4, vec![1]), Offered::PastLimit);
        assert!(receiver.try_recv().is_err());
        assert!(exporter.past_limit(3));
        assert!(!exporter.past_limit(2));
        assert_eq!(exporter.offer(2, vec![1]), Offered::Queued);
    }

    #[test]
    fn an_offer_after_the_writer_ended_is_closed() {
        let (exporter, receiver) = exporter(3);
        drop(receiver);
        assert_eq!(exporter.offer(0, vec![1]), Offered::Closed);
    }

    #[test]
    fn a_writer_panic_is_reported_with_the_count_written() {
        let written = Arc::new(AtomicU64::new(0));
        let count = Arc::clone(&written);
        let handle = thread::spawn(move || -> Option<io::ErrorKind> {
            count.fetch_add(1, Ordering::Relaxed);
            panic!("a deliberate panic of the writer");
        });
        let finished = Writer { handle, written }.finish();
        assert_eq!(
            finished,
            Finished {
                written: 1,
                end: WriterEnd::Panicked
            }
        );
    }

    #[test]
    fn the_writer_drains_every_queued_frame_before_finish_returns() {
        let scratch = Scratch::new();
        let dir = fs::canonicalize(scratch.path()).unwrap();
        let (exporter, writer) = start(dir, 10).unwrap();
        for n in 0..6 {
            assert_eq!(exporter.offer(n, vec![n as u8]), Offered::Queued);
        }
        drop(exporter);
        assert_eq!(
            writer.finish(),
            Finished {
                written: 6,
                end: WriterEnd::Drained
            }
        );
        assert_eq!(tree(scratch.path()).len(), 6);
    }

    fn result(written: u64, past_limit: u64, end: WriterEnd) -> ExportResult {
        ExportResult {
            written,
            past_limit,
            full: 0,
            lost: 0,
            end,
        }
    }

    #[test]
    fn not_written_is_what_neither_was_written_nor_past_the_limit() {
        let export = result(6, 2, WriterEnd::Drained);
        assert_eq!(export.not_written(10), 2);
        assert_eq!(export.not_written(8), 0);
        // Never below zero.
        assert_eq!(export.not_written(3), 0);
    }

    #[test]
    fn the_cause_names_the_first_failure_in_order() {
        let mut export = ExportResult {
            full: 2,
            lost: 3,
            ..result(1, 0, WriterEnd::Panicked)
        };
        assert_eq!(export.cause(9).as_deref(), Some("the writer panicked"));
        export.end = WriterEnd::Failed(io::ErrorKind::StorageFull);
        assert_eq!(
            export.cause(9).as_deref(),
            Some("a write failed (no storage space)")
        );
        export.end = WriterEnd::Drained;
        assert_eq!(
            export.cause(9).as_deref(),
            Some("2 frames found the queue full")
        );
        export.full = 0;
        assert_eq!(
            export.cause(9).as_deref(),
            Some("3 records were lost before the read")
        );
        export.lost = 0;
        assert_eq!(export.cause(9).as_deref(), Some("frames were not written"));
        assert_eq!(export.cause(1), None);
        // More written than the rows can hold is named, not hidden.
        assert_eq!(
            result(5, 0, WriterEnd::Drained).cause(3).as_deref(),
            Some("the counts do not add up")
        );
        assert_eq!(
            result(1, 3, WriterEnd::Drained).cause(3).as_deref(),
            Some("the counts do not add up")
        );
    }
}
