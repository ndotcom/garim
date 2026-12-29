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
//! - Bound: at most three files of [`LIMIT`] bytes each; a record larger
//!   than a file is cut to one file.
//! - The writer never logs (it runs inside the logger), never sleeps,
//!   never panics, and holds the slot's lock for one write or one rotation.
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
//!   not in the file.
//! - A record is cut at [`LIMIT`] (the cut may split a character: the file
//!   is bytes); a record whose write fails is lost; after a rotation that
//!   could not open a file again no file is written until the next fill.
//! - The file is opened with the standard library's default sharing, so
//!   any program may read the live log, and another program that appends
//!   to it makes the bound approximate. A program that holds it open
//!   without sharing can make a rotation truncate instead of rename.
//! - The slot's lock is taken when the logger makes its writer, so it is
//!   also held while the same record goes to standard error (whose lock
//!   never asks for the slot's).
//! - The files stay after Garim is removed; removing the folder removes
//!   them.
//!
//! Precedent: spdlog's `rotating_file_sink` (close, rename the chain,
//! reopen; truncate when a rename fails) and `tracing-subscriber`'s
//! `MakeWriter`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tracing_subscriber::fmt::MakeWriter;

/// The size at which the current file is rotated, and the most one record
/// may take.
const LIMIT: u64 = 1 << 20;
/// The file records are written to.
const CURRENT: &str = "garim.log";
/// The older files, newest first.
const OLDER: [&str; 2] = ["garim.1.log", "garim.2.log"];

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
    sink: Mutex<Option<Sink>>,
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
        LogSlot {
            inner: Arc::new(Inner {
                directory,
                failed_steps,
                sink: Mutex::new(None),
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

    /// Opens the file: the directory is made when missing, the file is
    /// opened to append, and its size is counted from its length. A filled
    /// slot stays as it is. Logs nothing: the caller logs the outcome.
    ///
    /// # Errors
    ///
    /// The kind of the error when the directory cannot be made or the file
    /// cannot be opened; the slot then stays empty.
    pub fn fill(&self) -> Result<Filled, io::ErrorKind> {
        let Some(directory) = &self.inner.directory else {
            return Ok(Filled::Off);
        };
        let mut sink = self.lock();
        if sink.is_none() {
            *sink = Some(Sink::open(directory).map_err(|error| error.kind())?);
        }
        Ok(Filled::Open)
    }

    /// Closes the file; records go to standard error alone from here.
    /// Never fails.
    pub fn empty(&self) {
        drop(self.lock().take());
    }

    /// The slot's lock, recovered when a thread panicked holding it.
    fn lock(&self) -> MutexGuard<'_, Option<Sink>> {
        self.inner
            .sink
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
        SlotWriter(self.lock())
    }
}

/// The writer of one record, holding the slot's lock while it lives. One
/// record is one write (`write_all` is a single `write`); every write
/// reports the whole length it was given, whether the record was written,
/// cut or dropped, and never fails. It never logs, never sleeps and never
/// panics.
pub struct SlotWriter<'a>(MutexGuard<'a, Option<Sink>>);

impl Write for SlotWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(sink) = self.0.take() {
            *self.0 = sink.record(buf);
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

impl Sink {
    /// The current file under `directory`, made with the directory when
    /// missing, opened to append.
    fn open(directory: &std::path::Path) -> io::Result<Sink> {
        fs::create_dir_all(directory)?;
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(directory.join(CURRENT))?;
        let size = file.metadata()?.len();
        Ok(Sink {
            directory: directory.to_path_buf(),
            file,
            size,
        })
    }

    /// Writes `buf`, cut to [`LIMIT`], rotating first when it would pass
    /// the bound. `None` when the rotation left no file; a failed write
    /// loses the record and keeps the file for the next (a full disk may
    /// recover). After a write that succeeded the record's length is
    /// counted; after one that failed the size is the file's own length,
    /// or [`LIMIT`] when that cannot be read.
    fn record(mut self, buf: &[u8]) -> Option<Sink> {
        let cut = usize::try_from(LIMIT).unwrap_or(usize::MAX);
        let buf = &buf[..buf.len().min(cut)];
        let len = u64::try_from(buf.len()).unwrap_or(LIMIT);
        if self.size.saturating_add(len) > LIMIT {
            self = self.rotate()?;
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
    /// open while names change. `None` when no file could be opened: the
    /// slot holds none until the next fill, and no record tries again.
    fn rotate(self) -> Option<Sink> {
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
        options.open(&current).ok().map(|file| Sink {
            directory,
            file,
            size: 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;
    use std::path::Path;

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

    /// Whether the slot holds no file.
    fn holds_none(slot: &LogSlot) -> bool {
        slot.inner
            .sink
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_none()
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(16))]
        #[test]
        fn the_files_never_pass_the_bound(
            sizes in proptest::collection::vec(
                prop_oneof![6 => 0usize..400, 1 => 0usize..=3 * ONE],
                0..=8,
            ),
        ) {
            let scratch = Scratch::new("log-bound");
            let dir = scratch.dir();
            let slot = opened(&dir);
            for len in sizes {
                prop_assert_eq!(record(&slot, &vec![b'x'; len]), len);
            }
            let current = size(&dir, CURRENT);
            let total = current + size(&dir, OLDER[0]) + size(&dir, OLDER[1]);
            prop_assert!(current <= LIMIT, "{}", current);
            prop_assert!(total <= 3 * LIMIT, "{}", total);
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
        assert_eq!(read(&dir, CURRENT), batch(b'3'));
        assert_eq!(read(&dir, OLDER[0]), batch(b'2'));
        assert_eq!(read(&dir, OLDER[1]), batch(b'1'));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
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
        let mut expected = new.clone();
        expected.extend_from_slice(b"later\n");
        assert_eq!(read(&dir, CURRENT), expected);
        for name in OLDER {
            assert!(dir.join(name).join("kept").is_dir(), "{name}");
        }
    }

    /// The current name becomes a directory under the open file (unlinked
    /// first, our handle stays valid on unix, and a hard link keeps its
    /// bytes in sight): every rename fails and the truncating open of a
    /// directory fails.
    #[cfg(unix)]
    #[test]
    fn a_rotation_that_cannot_reopen_ends_the_file_without_a_retry() {
        let scratch = Scratch::new("log-no-reopen");
        let dir = scratch.dir();
        let slot = opened(&dir);
        assert_eq!(record(&slot, b"first\n"), 6);
        fs::hard_link(dir.join(CURRENT), dir.join("held")).unwrap();
        fs::remove_file(dir.join(CURRENT)).unwrap();
        fs::create_dir(dir.join(CURRENT)).unwrap();
        for name in OLDER {
            fs::create_dir_all(dir.join(name).join("kept")).unwrap();
        }
        assert_eq!(record(&slot, &vec![b'b'; ONE]), ONE);
        assert!(holds_none(&slot));
        assert_eq!(record(&slot, b"after\n"), 6);
        assert_eq!(size(&dir, "held"), 6);
        assert_eq!(fs::read_dir(dir.join(CURRENT)).unwrap().count(), 0);
        fs::remove_dir(dir.join(CURRENT)).unwrap();
        assert_eq!(record(&slot, b"no retry\n"), 9);
        assert!(!dir.join(CURRENT).exists());
        assert_eq!(slot.fill(), Ok(Filled::Open));
        assert_eq!(record(&slot, b"refilled\n"), 9);
        assert_eq!(read(&dir, CURRENT), b"refilled\n");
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
        assert!(slot.inner.sink.is_poisoned());
        assert_eq!(record(&slot, b"after\n"), 6);
        assert_eq!(read(&dir, CURRENT), b"after\n");
        slot.empty();
        assert_eq!(record(&slot, b"gone\n"), 5);
        assert_eq!(read(&dir, CURRENT), b"after\n");
    }

    /// A short count would make `write_all` send the rest as a second
    /// record, which would rotate the cut record out of the first older
    /// file.
    #[test]
    fn one_record_is_one_write_and_reports_its_whole_length() {
        let scratch = Scratch::new("log-one-write");
        let dir = scratch.dir();
        let slot = opened(&dir);
        assert_eq!(record(&slot, b"kept\n"), 5);
        let cut = vec![b'c'; ONE + 10];
        assert_eq!(record(&slot, &cut), cut.len());
        assert_eq!(read(&dir, CURRENT), vec![b'c'; ONE]);
        assert_eq!(read(&dir, OLDER[0]), b"kept\n");
        slot.make_writer().write_all(&vec![b'w'; 2 * ONE]).unwrap();
        assert_eq!(read(&dir, CURRENT), vec![b'w'; ONE]);
        assert_eq!(read(&dir, OLDER[0]), vec![b'c'; ONE]);
        assert_eq!(read(&dir, OLDER[1]), b"kept\n");
        slot.empty();
        assert_eq!(record(&slot, b"dropped\n"), 8);
        assert_eq!(read(&dir, CURRENT), vec![b'w'; ONE]);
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
        assert_eq!(read(&dir, CURRENT), vec![b'r'; 100]);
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
        // Sixteen records of 100 KiB: about 1.5 MiB in all.
        for _ in 0..16 {
            sink = sink.record(&[b'f'; 100 << 10]).unwrap();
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
        assert_eq!(read(&dir, CURRENT), b"a\nb\n");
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
        assert_eq!(read(&dir, CURRENT), b"a\nb\n");
    }
}
