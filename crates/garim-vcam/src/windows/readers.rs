// SPDX-License-Identifier: GPL-3.0-or-later
//! The readers table on the host's side: its header, a copy of it made
//! with atomic loads, freeing stale records, and the worker thread that
//! turns the table into the reader count.
//!
//! The worker is a thread of the transport, as `garim-capture`'s Windows
//! backend has its owner thread; it carries no frame. It waits on a private
//! stop event and `Wake` with a one-second timeout (ADR-0021), the stop
//! event first, so a stream of `Wake` cannot starve it
//! (`WaitForMultipleObjects` reports the lowest signalled index). A
//! private event rather than a flag plus `Wake`, as Firefox's
//! notification helper waits on two events (`lifecycle.rs` L200-215 at
//! `5d22f867`), because any process of the user can set or consume `Wake`.
//! The thread never outlives the handles and the view it waits on: it holds
//! them through an `Arc`. It publishes a count only; tokens are never
//! logged.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::layout::{
    READERS_HEADER_SIZE, READERS_SECTION_SIZE, RECORD_COUNT, RECORD_OFFSET_TOKEN, RECORD_SIZE,
    ReaderMemory, scan_readers, write_readers_header,
};
use super::sys::{self, Handle, SysError, TABLE_WORDS, TableView, Waited};
use crate::camera::{ReaderCount, Signals};

/// How long the worker waits for `Wake` before it scans anyway (ADR-0021:
/// "the host waits on `Wake` with a one-second timeout").
const WAKE_TIMEOUT_MS: u32 = 1000;

/// What the output thread and the worker share: the readers table, its
/// section, `Wake`, and the private stop event.
#[derive(Debug)]
pub(super) struct Shared {
    pub(super) table: TableView,
    /// Kept open while feeding, beside its view.
    pub(super) _readers: Handle,
    pub(super) wake: Handle,
    pub(super) stop: Handle,
}

/// Stores the readers header: every word but the magic, then the magic.
/// `None` when the view lacks a header word, which a mapping of the
/// layout's size never does.
pub(super) fn init_table(table: &TableView) -> Option<()> {
    let mut header = [0_u8; READERS_HEADER_SIZE as usize];
    write_readers_header(&mut header).ok()?;
    let words = header.as_chunks::<4>().0;
    for (index, &word) in words.iter().enumerate().skip(1) {
        table
            .word(index)?
            .store(u32::from_le_bytes(word), Ordering::SeqCst);
    }
    let magic = u32::from_le_bytes(*words.first()?);
    table.word(0)?.store(magic, Ordering::SeqCst);
    Some(())
}

/// Copies the whole section into `out`, word by word with atomic loads.
pub(super) fn snapshot(table: &TableView, out: &mut [u8; READERS_SECTION_SIZE as usize]) {
    for (index, bytes) in out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
        .take(TABLE_WORDS)
    {
        let value = table
            .word(index)
            .map_or(0, |word| word.load(Ordering::SeqCst));
        bytes.copy_from_slice(&value.to_le_bytes());
    }
}

/// Frees record `record` if it still holds `token`, by compare-and-swap on
/// the token alone (ADR-0021): a reader that claimed it anew in between
/// keeps it.
pub(super) fn free(table: &TableView, record: u32, token: u32) {
    let at = READERS_HEADER_SIZE + record * RECORD_SIZE + RECORD_OFFSET_TOKEN;
    if let Some(word) = table.word(at as usize / 4) {
        let _ = word.compare_exchange(token, 0, Ordering::SeqCst, Ordering::SeqCst);
    }
}

/// One scan at `now` on the worker's own monotonic clock: a copy of the
/// table, `scan_readers`, the stale records freed, and the count
/// published. A damaged header gives `Unknown`; the next scan tries again,
/// and only a new `start` writes the header anew.
pub(super) fn step(table: &TableView, memory: &mut ReaderMemory, signals: &Signals, now: Duration) {
    let mut copy = [0_u8; READERS_SECTION_SIZE as usize];
    snapshot(table, &mut copy);
    match scan_readers(&copy, now, memory) {
        Ok(scan) => {
            for record in 0..RECORD_COUNT {
                if scan.free & (1 << record) != 0 {
                    free(table, record, scan.tokens[record as usize]);
                }
            }
            signals.set_readers(ReaderCount::Known(scan.count));
        }
        Err(_) => {
            tracing::debug!(stage = "output", "the readers header is damaged");
            signals.set_readers(ReaderCount::Unknown);
        }
    }
}

/// Run after every scan of the worker: nothing in the product; the tests'
/// seam to learn that a scan happened, or to make the worker fail.
pub(super) type Hook = Arc<dyn Fn() + Send + Sync>;

/// How a worker is started: [`Worker::spawn`], or in tests one that fails.
pub(super) type SpawnWorker = fn(Arc<Shared>, Signals, Hook) -> Result<Worker, SysError>;

/// The worker thread.
#[derive(Debug)]
pub(super) struct Worker {
    thread: JoinHandle<()>,
}

impl Worker {
    /// Starts a worker that scans at once, then on every `Wake` or second,
    /// until the stop event is set. A panic, or a wait that fails, sets
    /// the readers `Unknown` and ends the thread.
    pub(super) fn spawn(
        shared: Arc<Shared>,
        signals: Signals,
        hook: Hook,
    ) -> Result<Worker, SysError> {
        let thread = std::thread::Builder::new()
            .name(String::from("garim-vcam-readers"))
            .spawn(move || {
                let run = catch_unwind(AssertUnwindSafe(|| run(&shared, &signals, &*hook)));
                if run.is_err() {
                    tracing::warn!(stage = "output", "the readers worker panicked");
                    signals.set_readers(ReaderCount::Unknown);
                }
            })
            .map_err(|error| SysError(error.raw_os_error().map_or(0, i32::cast_unsigned)))?;
        Ok(Worker { thread })
    }

    /// Whether the thread has ended.
    pub(super) fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }

    /// Sets the stop event and joins the thread. Its handles and view stay
    /// open until the caller drops `shared`, after the join.
    pub(super) fn stop_and_join(self, shared: &Shared) {
        if let Err(error) = sys::set(&shared.stop) {
            // Not reached for a private event. If it were, the join below
            // would not return: the worker ends only on its stop event, so
            // say so before blocking.
            tracing::warn!(
                stage = "output",
                code = error.0,
                "setting the stop event failed"
            );
        }
        let _ = self.thread.join();
    }

    /// Joins a thread that has ended.
    pub(super) fn reap(self) {
        let _ = self.thread.join();
    }
}

fn run(shared: &Shared, signals: &Signals, hook: &(dyn Fn() + Send + Sync)) {
    let born = Instant::now();
    let mut memory = ReaderMemory::default();
    loop {
        step(&shared.table, &mut memory, signals, born.elapsed());
        hook();
        // `WAIT_ABANDONED` cannot occur: no mutex is among the handles; any
        // other result is a failure.
        match sys::wait_two(&shared.stop, &shared.wake, WAKE_TIMEOUT_MS) {
            Waited::First => return,
            Waited::Second | Waited::TimedOut => {}
            Waited::Failed(code) => {
                tracing::warn!(stage = "output", code, "the readers wait failed");
                signals.set_readers(ReaderCount::Unknown);
                return;
            }
        }
    }
}
