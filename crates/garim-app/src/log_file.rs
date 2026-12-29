// SPDX-License-Identifier: GPL-3.0-or-later
//! Where Garim's own log records also go, on Windows, while this process
//! holds the one-instance lock: `<directory>/garim.log`, rotated at
//! [`LIMIT`] to `garim.1.log` and `garim.2.log`. A Garim started from
//! Explorer has no standard error, so without the file its log is lost.
//! The code is the same on every system and tested on every system;
//! whether it writes is decided by the value `main` builds the slot with.
//!
//! Invariants:
//! - One writer: only the holder of the one-instance lock fills the slot,
//!   and it empties it before it lets the lock go, so two Garims never
//!   write the same file.
//! - Bound: at most three files of [`LIMIT`] bytes each, header included;
//!   a record larger than a file is cut so that it fits one file under
//!   its header. For up to a minute after a deletion the deleted file's
//!   space (at most one file's) stays on disk until its handle is dropped
//!   at the reopen.
//! - The writer never logs (it runs inside the logger), never sleeps,
//!   never panics, and holds the slot's lock for one record: at most one
//!   reopen, one rotation and one write.
//! - Every file the module opens empty begins with one header line that
//!   says which Garim wrote it: its version, its architecture and how
//!   many start-up protection steps failed. Fixed words and numbers, no
//!   time.
//!
//! Found again: while the slot is this process's (from a fill until an
//! empty), a record that is about to be written opens `garim.log` by name
//! again when the last open attempt (the fill's or a reopen's) is
//! [`REOPEN_AFTER`] old, whether the slot has a file or not. So a file
//! another program held without sharing at the fill, a file deleted while
//! Garim runs, and the end left by a rotation that could not open a file
//! are all found again within a minute of the next record. The reopen is
//! blind (it does not ask whether the file it has is still the one under
//! the name): the standard library offers no stable, safe file identity on
//! Windows, the `same-file` crate would be a new direct dependency, and a
//! check that the name is missing would not see a file that was replaced.
//! The new handle is opened before the old one is dropped, so a failed try
//! keeps the file the slot had.
//!
//! What the file may hold: what Garim's log lines hold, the same rule as
//! for standard error (`rust.md`): fixed words, numbers and kinds; never a
//! pixel, a landmark, a name or a path under the user's folder. Other
//! libraries' records are not written to it (`start::logging`).
//!
//! Stated limits:
//! - The file is written only between taking and releasing the lock: what
//!   is logged before (the start-up protection, the start environment, a
//!   refused second start, `--self-check`) and after (a failed restart's
//!   last lines) reaches standard error alone. A panic's own message is
//!   not in the file. After the restart seam has emptied the slot, a
//!   release that fails leaves this process holding the lock and writing
//!   no file until a retake.
//! - A record is cut at [`LIMIT`] less the header (the cut may split a
//!   character: the file is bytes); a record whose write fails is lost.
//! - While the file cannot be opened no record is written to a file;
//!   after a deletion up to a minute's records go to the unlinked file. On
//!   a file system where a deleted name stays pending until every handle
//!   closes, each reopen fails (the new handle is opened before the old
//!   one is dropped) and the next rotation, which closes first, heals it.
//! - The reopen runs under the slot's lock on whichever thread logs: an
//!   open the system delays (a scanner that reads every opened file)
//!   delays every thread that logs at that moment, about once a minute
//!   while something is logged.
//! - A `logs` folder (or the configuration folder above it) deleted while
//!   Garim runs is made again within a minute, holding only the log.
//! - The file is opened with the standard library's default sharing, so
//!   any program may read the live log, and another program that appends
//!   to it, or replaces it, makes the bound approximate (the size is taken
//!   from the file at each open). A program that holds it open without
//!   sharing can make a rotation truncate instead of rename.
//! - The slot's lock is taken when the logger makes its writer, so it is
//!   also held while the same record goes to standard error (whose lock
//!   never asks for the slot's).
//! - The files stay after Garim is removed; removing the folder removes
//!   them.
//! - That `%LOCALAPPDATA%` is machine-local (never a network share) was
//!   not read at a Microsoft source.
//!
//! Precedent: spdlog's `rotating_file_sink` (close, rename the chain,
//! reopen; truncate when a rename fails) and `tracing-subscriber`'s
//! `MakeWriter`; syslog-ng's `time_reopen` (a destination that could not
//! be opened is tried again at a later message, after sixty seconds by
//! default) and `time_reap` (an idle file is closed and opened again when
//! next written). The reopen of a file in use is Garim's own.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tracing_subscriber::fmt::MakeWriter;

/// The size at which the current file is rotated, and the most one record
/// may take.
const LIMIT: u64 = 1 << 20;
/// The file records are written to.
const CURRENT: &str = "garim.log";
/// The older files, newest first.
const OLDER: [&str; 2] = ["garim.1.log", "garim.2.log"];
/// How long after an open attempt the next record tries again.
const REOPEN_AFTER: Duration = Duration::from_secs(60);

/// The folder of the log file on every system: `logs` under the
/// configuration directory. Only Windows writes there; the slot and the
/// Version screen's folder row both take it from here. `None` when the
/// system names no configuration directory.
pub fn directory() -> Option<PathBuf> {
    crate::settings::config_dir().map(|dir| dir.join("logs"))
}

/// Where Garim's own log records also go while this process holds the
/// one-instance lock. Cheap to clone; every clone is the same slot. As a
/// [`MakeWriter`] it accepts every record and writes it to the file while
/// the slot is filled, and nowhere while it is empty or off.
#[derive(Clone)]
pub struct LogSlot {
    inner: Arc<Inner>,
}

struct Inner {
    /// `None`: this run never writes a file (not Windows, or the system
    /// names no configuration directory).
    directory: Option<PathBuf>,
    /// How many start-up protection steps failed, for the line that says
    /// the file was opened.
    failed_steps: usize,
    /// The line at the top of every file opened empty (built once).
    header: Vec<u8>,
    /// Read when a fill or a record may open the file.
    clock: Box<dyn Fn() -> Instant + Send + Sync>,
    state: Mutex<State>,
}

/// What the slot's lock guards.
struct State {
    /// This Garim holds the one-instance lock: from a fill until an empty.
    wanted: bool,
    /// The last open attempt of the fill or of a reopen.
    last_try: Instant,
    sink: Option<Sink>,
}

/// The open file and how many bytes it holds.
struct Sink {
    directory: PathBuf,
    file: File,
    size: u64,
}

/// What [`LogSlot::fill`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filled {
    /// The slot is off: it never writes a file.
    Off,
    /// The file is open.
    Open,
}

impl LogSlot {
    /// A slot that writes under `directory` when it is `Some`;
    /// `failed_steps` is how many start-up protection steps failed, said
    /// when the file is opened. Opens nothing. Never fails.
    pub fn new(directory: Option<PathBuf>, failed_steps: usize) -> LogSlot {
        LogSlot::clocked(directory, failed_steps, Instant::now)
    }

    /// [`new`] with the clock the minute rule reads.
    ///
    /// [`new`]: LogSlot::new
    pub(crate) fn clocked(
        directory: Option<PathBuf>,
        failed_steps: usize,
        clock: impl Fn() -> Instant + Send + Sync + 'static,
    ) -> LogSlot {
        let state = State {
            wanted: false,
            last_try: clock(),
            sink: None,
        };
        LogSlot {
            inner: Arc::new(Inner {
                directory,
                failed_steps,
                header: format!(
                    "garim log header version={} arch={} failed_steps={failed_steps}\n",
                    env!("CARGO_PKG_VERSION"),
                    std::env::consts::ARCH,
                )
                .into_bytes(),
                clock: Box::new(clock),
                state: Mutex::new(state),
            }),
        }
    }

    /// A slot that never writes. Never fails.
    pub fn off() -> LogSlot {
        LogSlot::new(None, 0)
    }

    /// How many start-up protection steps failed, as given to [`new`].
    ///
    /// [`new`]: LogSlot::new
    pub(crate) fn failed_steps(&self) -> usize {
        self.inner.failed_steps
    }

    /// The line every file this slot opens empty begins with: which Garim
    /// wrote it, in fixed words and numbers.
    pub(crate) fn header(&self) -> &[u8] {
        &self.inner.header
    }

    /// Makes the slot this process's to write, and opens the file: the
    /// directory is made when missing, the file is opened to append (with
    /// the header when it is empty), and its size is counted from its
    /// length. A slot that has a file stays as it is. Logs nothing: the
    /// caller logs the outcome.
    ///
    /// # Errors
    ///
    /// The kind of the error when the directory cannot be made or the file
    /// cannot be opened. The slot then has no file but stays this
    /// process's: a later record tries again, at most once a minute,
    /// until [`empty`].
    ///
    /// [`empty`]: LogSlot::empty
    pub fn fill(&self) -> Result<Filled, io::ErrorKind> {
        let Some(directory) = &self.inner.directory else {
            return Ok(Filled::Off);
        };
        let mut state = self.lock();
        state.wanted = true;
        if state.sink.is_none() {
            state.last_try = (self.inner.clock)();
            let opened = Sink::open(directory, self.header());
            state.sink = Some(opened.map_err(|error| error.kind())?);
        }
        Ok(Filled::Open)
    }

    /// Closes the file; records go to standard error alone from here, and
    /// no record opens a file again until the next fill. Never fails.
    pub fn empty(&self) {
        let mut state = self.lock();
        state.wanted = false;
        drop(state.sink.take());
    }

    /// The slot's lock, recovered when a thread panicked holding it.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Empties its slot when dropped: on return and on unwind.
pub struct Emptied(pub(crate) LogSlot);

impl Drop for Emptied {
    fn drop(&mut self) {
        self.0.empty();
    }
}

impl<'a> MakeWriter<'a> for LogSlot {
    type Writer = SlotWriter<'a>;

    fn make_writer(&'a self) -> SlotWriter<'a> {
        SlotWriter {
            inner: &self.inner,
            state: self.lock(),
        }
    }
}

/// The writer of one record, holding the slot's lock while it lives. One
/// record is one write (`write_all` is a single `write`); every write
/// reports the whole length it was given, whether the record was written,
/// cut or dropped, and never fails. It never logs, never sleeps and never
/// panics.
pub struct SlotWriter<'a> {
    inner: &'a Inner,
    state: MutexGuard<'a, State>,
}

impl Write for SlotWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.reopen_when_due();
        if let Some(sink) = self.state.sink.take() {
            self.state.sink = sink.record(buf, &self.inner.header);
        }
        // Always the whole length: a short count would make `write_all`
        // send the rest as a second record.
        Ok(buf.len())
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        self.write(buf).map(drop)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl SlotWriter<'_> {
    /// Opens `garim.log` by name again when the last attempt is a minute
    /// old, whether the slot has a file or not: a new handle first, which
    /// replaces the old one only when it opened, so a failed try keeps
    /// what the slot had. Never while the slot is not this process's: the
    /// one-writer rule.
    fn reopen_when_due(&mut self) {
        let Some(directory) = &self.inner.directory else {
            return;
        };
        if !self.state.wanted {
            return;
        }
        let now = (self.inner.clock)();
        if now.saturating_duration_since(self.state.last_try) < REOPEN_AFTER {
            return;
        }
        self.state.last_try = now;
        if let Ok(found) = Sink::open(directory, &self.inner.header) {
            self.state.sink = Some(found);
        }
    }
}

impl Sink {
    /// The current file under `directory`, made with the directory when
    /// missing, opened to append, with `header` written when it is empty.
    fn open(directory: &Path, header: &[u8]) -> io::Result<Sink> {
        fs::create_dir_all(directory)?;
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(directory.join(CURRENT))?;
        Sink::headed(directory.to_path_buf(), file, header)
    }

    /// The sink of a file just opened: one that is empty gets `header`
    /// first. The size is read from the file after that write, so a
    /// header that failed to write is counted as what the file holds; when
    /// that second read fails the header's length is assumed.
    ///
    /// # Errors
    ///
    /// When the file's length cannot be read before the header.
    fn headed(directory: PathBuf, mut file: File, header: &[u8]) -> io::Result<Sink> {
        let mut size = file.metadata()?.len();
        if size == 0 {
            let _ = file.write_all(header);
            let header_len = u64::try_from(header.len()).unwrap_or(LIMIT);
            size = file.metadata().map_or(header_len, |meta| meta.len());
        }
        Ok(Sink {
            directory,
            file,
            size,
        })
    }

    /// Writes `buf`, cut to [`LIMIT`] less the header's length (so a fresh
    /// file, which holds the header, always takes one cut record), rotating
    /// first when it would pass the bound. `None` when the rotation left no
    /// file; a failed write loses the record and keeps the file for the
    /// next (a full disk may recover). After a write that succeeded the
    /// record's length is counted; after one that failed the size is the
    /// file's own length, or [`LIMIT`] when that cannot be read.
    fn record(mut self, buf: &[u8], header: &[u8]) -> Option<Sink> {
        let room = usize::try_from(LIMIT)
            .unwrap_or(usize::MAX)
            .saturating_sub(header.len());
        let buf = &buf[..buf.len().min(room)];
        let len = u64::try_from(buf.len()).unwrap_or(LIMIT);
        if self.size.saturating_add(len) > LIMIT {
            self = self.rotate(header)?;
        }
        // A failed write may have written part of the record or nothing:
        // the file's own length is the truth. A write that wrote nothing
        // counts nothing, so a full disk does not rotate older logs away;
        // if the length cannot be read the size is the limit, so the next
        // record rotates.
        match self.file.write_all(buf) {
            Ok(()) => self.size = self.size.saturating_add(len),
            Err(_) => self.size = self.file.metadata().map_or(LIMIT, |m| m.len()),
        }
        Some(self)
    }

    /// Closes the file, drops the oldest, moves each file one name down and
    /// opens a new current file. Consumes the sink, so no handle of ours is
    /// open while names change. The new file, being empty, gets `header`.
    /// `None` when no file could be opened.
    fn rotate(self, header: &[u8]) -> Option<Sink> {
        let Sink {
            directory, file, ..
        } = self;
        drop(file);
        let [first, second] = OLDER.map(|name| directory.join(name));
        let current = directory.join(CURRENT);
        // Each step goes on whatever the one before did: a name that
        // cannot be removed or moved only keeps an older file longer.
        let _ = fs::remove_file(&second);
        let _ = fs::rename(&first, &second);
        let mut options = OpenOptions::new();
        match fs::rename(&current, &first) {
            Ok(()) => options.create(true).append(true),
            // The current file could not be moved: its records are given
            // up so that the bound is kept.
            Err(_) => options.create(true).write(true).truncate(true),
        };
        let file = options.open(&current).ok()?;
        Sink::headed(directory, file, header).ok()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    use proptest::prelude::*;
    use tracing_subscriber::fmt::MakeWriter;

    use super::*;
    use crate::instance::tests::Scratch;

    /// [`LIMIT`] as a length.
    const ONE: usize = 1 << 20;

    /// Writes `bytes` as one record through the slot's writer; what the
    /// writer said it wrote.
    fn record(slot: &LogSlot, bytes: &[u8]) -> usize {
        slot.make_writer().write(bytes).unwrap()
    }

    /// The length of `name` in `dir`, 0 when it does not exist.
    fn size(dir: &Path, name: &str) -> u64 {
        fs::metadata(dir.join(name)).map_or(0, |meta| meta.len())
    }

    /// The bytes of `name` in `dir`, empty when it does not exist.
    fn read(dir: &Path, name: &str) -> Vec<u8> {
        fs::read(dir.join(name)).unwrap_or_default()
    }

    /// A slot on `dir`, filled.
    fn opened(dir: &Path) -> LogSlot {
        let slot = LogSlot::new(Some(dir.to_path_buf()), 0);
        assert_eq!(slot.fill(), Ok(Filled::Open));
        slot
    }

    /// The slot's header followed by `parts`: what a file opened empty
    /// holds after those records.
    fn headed(slot: &LogSlot, parts: &[&[u8]]) -> Vec<u8> {
        let mut bytes = slot.header().to_vec();
        for part in parts {
            bytes.extend_from_slice(part);
        }
        bytes
    }

    /// The slot's state, recovered when poisoned.
    fn state(slot: &LogSlot) -> MutexGuard<'_, State> {
        slot.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the slot holds no file.
    fn holds_none(slot: &LogSlot) -> bool {
        state(slot).sink.is_none()
    }

    /// A slot on `dir` whose clock is a counter of milliseconds, read as
    /// that many after one fixed origin. The origin is the one reading of
    /// the system's clock; no assertion rests on its value.
    fn clocked_on(dir: Option<PathBuf>) -> (LogSlot, Arc<AtomicU64>) {
        // The counter's origin only (`Instant` has no other constructor); no assertion rests on it.
        let origin = Instant::now();
        let millis = Arc::new(AtomicU64::new(0));
        let read = Arc::clone(&millis);
        let slot = LogSlot::clocked(dir, 0, move || {
            origin + Duration::from_millis(read.load(Ordering::Relaxed))
        });
        (slot, millis)
    }

    /// Sets the test clock to `seconds` after its origin.
    fn set(clock: &AtomicU64, seconds: u64) {
        clock.store(seconds * 1000, Ordering::Relaxed);
    }

    /// The fill fails on a directory under the file's name; a failed
    /// retry also waits a minute before the next.
    #[test]
    fn a_file_that_could_not_be_opened_is_opened_within_a_minute_of_being_free() {
        let scratch = Scratch::new("log-found-free");
        let dir = scratch.dir();
        fs::create_dir_all(dir.join(CURRENT)).unwrap();
        let (slot, clock) = clocked_on(Some(dir.clone()));
        assert!(slot.fill().is_err());
        set(&clock, 60);
        assert_eq!(record(&slot, b"blocked\n"), 8);
        assert!(dir.join(CURRENT).is_dir());
        fs::remove_dir(dir.join(CURRENT)).unwrap();
        set(&clock, 90);
        assert_eq!(record(&slot, b"waiting\n"), 8);
        assert!(!dir.join(CURRENT).exists());
        set(&clock, 120);
        assert_eq!(record(&slot, b"found\n"), 6);
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[b"found\n"]));
    }

    /// The deleted name is kept in sight by a hard link to the same file.
    #[cfg(unix)]
    #[test]
    fn a_deleted_file_is_made_again_after_a_minute() {
        let scratch = Scratch::new("log-found-deleted");
        let dir = scratch.dir();
        let (slot, clock) = clocked_on(Some(dir.clone()));
        assert_eq!(slot.fill(), Ok(Filled::Open));
        assert_eq!(record(&slot, b"first\n"), 6);
        set(&clock, 10);
        fs::hard_link(dir.join(CURRENT), dir.join("held")).unwrap();
        fs::remove_file(dir.join(CURRENT)).unwrap();
        set(&clock, 50);
        assert_eq!(record(&slot, b"unlinked\n"), 9);
        assert_eq!(
            read(&dir, "held"),
            headed(&slot, &[b"first\n", b"unlinked\n"])
        );
        assert!(!dir.join(CURRENT).exists());
        set(&clock, 61);
        assert_eq!(record(&slot, b"again\n"), 6);
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[b"again\n"]));
        assert_eq!(
            read(&dir, "held"),
            headed(&slot, &[b"first\n", b"unlinked\n"])
        );
    }

    #[test]
    fn a_healthy_file_reopened_keeps_every_record_once_and_in_order() {
        let scratch = Scratch::new("log-found-healthy");
        let dir = scratch.dir();
        let (slot, clock) = clocked_on(Some(dir.clone()));
        assert_eq!(slot.fill(), Ok(Filled::Open));
        for (seconds, line) in [(0, b"r0\n"), (61, b"r1\n"), (122, b"r2\n"), (183, b"r3\n")] {
            set(&clock, seconds);
            assert_eq!(record(&slot, line), 3);
        }
        let expected = headed(&slot, &[b"r0\n", b"r1\n", b"r2\n", b"r3\n"]);
        assert_eq!(read(&dir, CURRENT), expected);
        let held = state(&slot).sink.as_ref().map(|sink| sink.size);
        assert_eq!(held, Some(size(&dir, CURRENT)));
    }

    /// A directory stands under the file's name, so every reopen fails;
    /// the hard link shows the file the slot still has.
    #[cfg(unix)]
    #[test]
    fn a_reopen_that_fails_keeps_the_file_it_had() {
        let scratch = Scratch::new("log-found-fails");
        let dir = scratch.dir();
        let (slot, clock) = clocked_on(Some(dir.clone()));
        assert_eq!(slot.fill(), Ok(Filled::Open));
        assert_eq!(record(&slot, b"first\n"), 6);
        fs::hard_link(dir.join(CURRENT), dir.join("held")).unwrap();
        fs::remove_file(dir.join(CURRENT)).unwrap();
        fs::create_dir(dir.join(CURRENT)).unwrap();
        set(&clock, 61);
        assert_eq!(record(&slot, b"kept\n"), 5);
        set(&clock, 130);
        assert_eq!(record(&slot, b"later\n"), 6);
        assert_eq!(
            read(&dir, "held"),
            headed(&slot, &[b"first\n", b"kept\n", b"later\n"])
        );
        assert_eq!(fs::read_dir(dir.join(CURRENT)).unwrap().count(), 0);
    }

    /// The reopen that fails, on every system: beside the unix-only tests
    /// it runs on Windows, the one system that writes this file, where a
    /// file held open can still be renamed because the standard library
    /// opens it with delete sharing.
    #[test]
    fn a_file_moved_away_is_kept_while_its_name_cannot_be_opened_and_found_again_after() {
        let scratch = Scratch::new("log-found-moved");
        let dir = scratch.dir();
        let (slot, clock) = clocked_on(Some(dir.clone()));
        assert_eq!(slot.fill(), Ok(Filled::Open));
        assert_eq!(record(&slot, b"first\n"), 6);
        fs::rename(dir.join(CURRENT), dir.join("moved")).unwrap();
        fs::create_dir(dir.join(CURRENT)).unwrap();
        set(&clock, 61);
        assert_eq!(record(&slot, b"kept\n"), 5);
        let moved = headed(&slot, &[b"first\n", b"kept\n"]);
        assert_eq!(read(&dir, "moved"), moved);
        fs::remove_dir(dir.join(CURRENT)).unwrap();
        set(&clock, 122);
        assert_eq!(record(&slot, b"again\n"), 6);
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[b"again\n"]));
        assert_eq!(read(&dir, "moved"), moved);
    }

    #[test]
    fn nothing_is_opened_once_the_slot_is_emptied() {
        let scratch = Scratch::new("log-found-emptied");
        let dir = scratch.dir();
        let (slot, clock) = clocked_on(Some(dir.clone()));
        assert_eq!(slot.fill(), Ok(Filled::Open));
        slot.empty();
        fs::remove_file(dir.join(CURRENT)).unwrap();
        set(&clock, 600);
        assert_eq!(record(&slot, b"not ours\n"), 9);
        assert!(!dir.join(CURRENT).exists());
    }

    #[test]
    fn nothing_is_opened_before_the_fill() {
        let scratch = Scratch::new("log-found-unfilled");
        let dir = scratch.dir();
        let (slot, clock) = clocked_on(Some(dir.clone()));
        set(&clock, 61);
        assert_eq!(record(&slot, b"not yet\n"), 8);
        assert!(!dir.exists());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(16))]
        #[test]
        fn the_files_never_pass_the_bound(
            records in proptest::collection::vec(
                (prop_oneof![6 => 0usize..400, 1 => 0usize..=3 * ONE], 0u64..=120),
                0..=8,
            ),
        ) {
            let scratch = Scratch::new("log-bound");
            let dir = scratch.dir();
            let (slot, clock) = clocked_on(Some(dir.clone()));
            prop_assert_eq!(slot.fill(), Ok(Filled::Open));
            let mut seconds = 0;
            for (len, advance) in records {
                seconds += advance;
                set(&clock, seconds);
                prop_assert_eq!(record(&slot, &vec![b'x'; len]), len);
                let sizes = [CURRENT, OLDER[0], OLDER[1]].map(|name| size(&dir, name));
                for each in sizes {
                    prop_assert!(each <= LIMIT, "{:?}", sizes);
                }
                prop_assert!(sizes.iter().sum::<u64>() <= 3 * LIMIT, "{:?}", sizes);
            }
        }
    }

    /// Each batch is longer than half a file, so every batch after the
    /// first rotates.
    #[test]
    fn a_full_file_is_rotated_and_the_oldest_is_dropped() {
        let scratch = Scratch::new("log-rotated");
        let dir = scratch.dir();
        let slot = opened(&dir);
        let batch = |marker: u8| vec![marker; ONE / 2 + 1];
        for marker in *b"0123" {
            assert_eq!(record(&slot, &batch(marker)), ONE / 2 + 1);
        }
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[&batch(b'3')]));
        assert_eq!(read(&dir, OLDER[0]), headed(&slot, &[&batch(b'2')]));
        assert_eq!(read(&dir, OLDER[1]), headed(&slot, &[&batch(b'1')]));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
    }

    #[test]
    fn every_file_opened_empty_begins_with_the_header() {
        let scratch = Scratch::new("log-header");
        let dir = scratch.dir();
        let slot = LogSlot::new(Some(dir.clone()), 2);
        assert_eq!(slot.fill(), Ok(Filled::Open));
        assert!(slot.header().starts_with(b"garim log header version="));
        assert!(slot.header().ends_with(b" failed_steps=2\n"));
        assert_eq!(read(&dir, CURRENT), slot.header());
        let batch = |marker: u8| vec![marker; ONE / 2 + 1];
        assert_eq!(record(&slot, &batch(b'a')), ONE / 2 + 1);
        assert_eq!(record(&slot, &batch(b'b')), ONE / 2 + 1);
        assert_eq!(read(&dir, OLDER[0]), headed(&slot, &[&batch(b'a')]));
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[&batch(b'b')]));
        slot.empty();
        assert_eq!(slot.fill(), Ok(Filled::Open));
        assert_eq!(record(&slot, b"x\n"), 2);
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[&batch(b'b'), b"x\n"]));
    }

    #[test]
    fn a_record_as_large_as_a_file_fits_under_the_header() {
        let scratch = Scratch::new("log-header-cut");
        let dir = scratch.dir();
        let slot = opened(&dir);
        let room = ONE - slot.header().len();
        assert_eq!(record(&slot, &vec![b'l'; ONE]), ONE);
        assert_eq!(size(&dir, CURRENT), LIMIT);
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[&vec![b'l'; room]]));
        assert!(!dir.join(OLDER[0]).exists());
    }

    /// Both older names are non-empty directories: removing the oldest,
    /// moving the first older one and moving the current file all fail.
    #[cfg(unix)]
    #[test]
    fn a_rotation_whose_rename_fails_truncates_and_goes_on() {
        let scratch = Scratch::new("log-truncated");
        let dir = scratch.dir();
        let slot = opened(&dir);
        for name in OLDER {
            fs::create_dir_all(dir.join(name).join("kept")).unwrap();
        }
        let old = vec![b'o'; ONE / 2 + 1];
        let new = vec![b'n'; ONE / 2 + 1];
        assert_eq!(record(&slot, &old), old.len());
        assert_eq!(record(&slot, &new), new.len());
        assert_eq!(record(&slot, b"later\n"), 6);
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[&new, b"later\n"]));
        for name in OLDER {
            assert!(dir.join(name).join("kept").is_dir(), "{name}");
        }
    }

    /// The current name becomes a directory under the open file (unlinked
    /// first, our handle stays valid on unix, and a hard link keeps its
    /// bytes in sight): every rename fails and the truncating open of a
    /// directory fails. The rotation fails at 30 s and its own open does
    /// not count as an attempt of the minute rule: the file is found again
    /// a minute after the fill's attempt, not a minute after the rotation.
    #[cfg(unix)]
    #[test]
    fn a_rotation_that_cannot_reopen_ends_the_file_until_a_minute_after_the_last_attempt() {
        let scratch = Scratch::new("log-no-reopen");
        let dir = scratch.dir();
        let (slot, clock) = clocked_on(Some(dir.clone()));
        assert_eq!(slot.fill(), Ok(Filled::Open));
        assert_eq!(record(&slot, b"first\n"), 6);
        fs::hard_link(dir.join(CURRENT), dir.join("held")).unwrap();
        fs::remove_file(dir.join(CURRENT)).unwrap();
        fs::create_dir(dir.join(CURRENT)).unwrap();
        for name in OLDER {
            fs::create_dir_all(dir.join(name).join("kept")).unwrap();
        }
        set(&clock, 30);
        assert_eq!(record(&slot, &vec![b'b'; ONE]), ONE);
        assert!(holds_none(&slot));
        assert_eq!(record(&slot, b"after\n"), 6);
        assert_eq!(read(&dir, "held"), headed(&slot, &[b"first\n"]));
        assert_eq!(fs::read_dir(dir.join(CURRENT)).unwrap().count(), 0);
        fs::remove_dir(dir.join(CURRENT)).unwrap();
        assert_eq!(record(&slot, b"no retry\n"), 9);
        assert!(!dir.join(CURRENT).exists());
        set(&clock, 59);
        assert_eq!(record(&slot, b"not yet\n"), 8);
        assert!(!dir.join(CURRENT).exists());
        set(&clock, 60);
        assert_eq!(record(&slot, b"found\n"), 6);
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[b"found\n"]));
    }

    #[test]
    fn an_unusable_directory_gives_no_file_and_its_kind() {
        let scratch = Scratch::new("log-unusable");
        let parent = scratch.dir();
        fs::create_dir_all(&parent).unwrap();
        let path = parent.join("logs");
        fs::write(&path, b"a file").unwrap();
        let slot = LogSlot::new(Some(path.clone()), 0);
        assert!(slot.fill().is_err());
        assert!(holds_none(&slot));
        assert_eq!(record(&slot, b"lost\n"), 5);
        assert_eq!(fs::read(&path).unwrap(), b"a file");
        assert_eq!(fs::read_dir(&parent).unwrap().count(), 1);
    }

    #[test]
    fn a_poisoned_lock_does_not_panic() {
        let scratch = Scratch::new("log-poisoned");
        let dir = scratch.dir();
        let slot = opened(&dir);
        let other = slot.clone();
        let joined = std::thread::spawn(move || {
            let _writer = other.make_writer();
            panic!("the holder of the writer fails");
        })
        .join();
        assert!(joined.is_err());
        assert!(slot.inner.state.is_poisoned());
        assert_eq!(record(&slot, b"after\n"), 6);
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[b"after\n"]));
        slot.empty();
        assert_eq!(record(&slot, b"gone\n"), 5);
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[b"after\n"]));
    }

    /// A short count would make `write_all` send the rest as a second
    /// record, which would rotate the cut record out of the first older
    /// file.
    #[test]
    fn one_record_is_one_write_and_reports_its_whole_length() {
        let scratch = Scratch::new("log-one-write");
        let dir = scratch.dir();
        let slot = opened(&dir);
        let room = ONE - slot.header().len();
        assert_eq!(record(&slot, b"kept\n"), 5);
        let cut = vec![b'c'; ONE + 10];
        assert_eq!(record(&slot, &cut), cut.len());
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[&vec![b'c'; room]]));
        assert_eq!(read(&dir, OLDER[0]), headed(&slot, &[b"kept\n"]));
        slot.make_writer().write_all(&vec![b'w'; 2 * ONE]).unwrap();
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[&vec![b'w'; room]]));
        assert_eq!(read(&dir, OLDER[0]), headed(&slot, &[&vec![b'c'; room]]));
        assert_eq!(read(&dir, OLDER[1]), headed(&slot, &[b"kept\n"]));
        slot.empty();
        assert_eq!(record(&slot, b"dropped\n"), 8);
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[&vec![b'w'; room]]));
    }

    #[test]
    fn the_size_count_starts_at_the_files_length() {
        let scratch = Scratch::new("log-size");
        let dir = scratch.dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(CURRENT), vec![b'e'; ONE - 10]).unwrap();
        let slot = opened(&dir);
        assert_eq!(record(&slot, &[b'r'; 100]), 100);
        assert_eq!(read(&dir, OLDER[0]), vec![b'e'; ONE - 10]);
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[&[b'r'; 100]]));
    }

    /// A handle opened read-only stands for a disk that stays full: every
    /// write fails and writes nothing, so nothing may be rotated away.
    #[test]
    fn a_write_that_fails_counts_what_the_file_holds_and_rotates_nothing() {
        let scratch = Scratch::new("log-write-fails");
        let dir = scratch.dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(CURRENT), b"known\n").unwrap();
        let file = File::open(dir.join(CURRENT)).unwrap();
        let held = file.metadata().unwrap().len();
        let mut sink = Sink {
            directory: dir.clone(),
            file,
            size: held,
        };
        let header = LogSlot::off().header().to_vec();
        // Sixteen records of 100 KiB: about 1.5 MiB in all.
        for _ in 0..16 {
            sink = sink.record(&[b'f'; 100 << 10], &header).unwrap();
        }
        assert!(!dir.join(OLDER[0]).exists());
        assert_eq!(read(&dir, CURRENT), b"known\n");
        assert_eq!(sink.size, size(&dir, CURRENT));
    }

    #[test]
    fn the_directory_is_logs_under_the_configuration_directory() {
        assert_eq!(
            directory(),
            crate::settings::config_dir().map(|dir| dir.join("logs"))
        );
    }

    #[test]
    fn an_off_slot_writes_nothing() {
        for slot in [LogSlot::off(), LogSlot::new(None, 3)] {
            assert_eq!(slot.fill(), Ok(Filled::Off));
            assert!(holds_none(&slot));
            assert_eq!(record(&slot, b"nowhere\n"), 8);
        }
    }

    #[test]
    fn fill_is_idempotent() {
        let scratch = Scratch::new("log-idempotent");
        let dir = scratch.dir();
        let slot = opened(&dir);
        assert_eq!(record(&slot, b"a\n"), 2);
        assert_eq!(slot.fill(), Ok(Filled::Open));
        assert_eq!(record(&slot, b"b\n"), 2);
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[b"a\nb\n"]));
    }

    #[test]
    fn empty_closes_and_a_refill_appends() {
        let scratch = Scratch::new("log-refill");
        let dir = scratch.dir();
        let slot = opened(&dir);
        assert_eq!(record(&slot, b"a\n"), 2);
        slot.empty();
        assert!(holds_none(&slot));
        assert_eq!(record(&slot, b"lost\n"), 5);
        assert_eq!(slot.fill(), Ok(Filled::Open));
        assert_eq!(record(&slot, b"b\n"), 2);
        assert_eq!(read(&dir, CURRENT), headed(&slot, &[b"a\nb\n"]));
    }
}
