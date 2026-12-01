// SPDX-License-Identifier: GPL-3.0-or-later
//! Counts the WARN events the code under test logs, for tests that assert
//! a warning is logged a given number of times.
//!
//! One subscriber serves the whole test process, installed as the global
//! default on first use, rather than a subscriber scoped to the test's
//! thread. `tracing-core` caches per callsite and per process whether the
//! callsite is ever enabled, deciding at its first hit and, while one
//! dispatcher exists, asking only the thread that hits it; with scoped
//! capture, another thread that reaches the same `warn!` first with no
//! subscriber of its own caches "never", and the counting test sees
//! nothing (tokio-rs/tracing issues 3611 and 2874). The global subscriber
//! is always interested at WARN and above, so every callsite caches
//! "enabled", and each thread counts into its own thread-local counter.
//! The full account, with the precedents (`tracing-test`, `test-log`), is
//! in `crates/garim-app/src/test_log.rs`.
//!
//! This is a copy of that design with a counter instead of a text buffer:
//! a `#[cfg(test)]` helper of another crate cannot be imported, and this is
//! its second user. As there, a capture that overlaps the process's first
//! install is not guaranteed to count; under `cargo nextest` each test is
//! its own process and none of this arises.

use std::cell::Cell;
use std::sync::OnceLock;

use tracing::level_filters::LevelFilter;
use tracing::{Event, Level, Metadata, Subscriber, span};

thread_local! {
    /// Whether `count_warnings` runs on this thread.
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    /// WARN events logged on this thread while it was counting.
    static WARNINGS: Cell<usize> = const { Cell::new(0) };
}

/// Whether this process's global subscriber is the one installed here.
static INSTALLED: OnceLock<bool> = OnceLock::new();
/// Runs `body` and returns its result with the number of WARN events
/// logged on THIS thread while it ran; events of other threads are not
/// counted.
///
/// Panics if another global subscriber was installed first, and if this
/// thread is already counting.
pub(super) fn count_warnings<T>(body: impl FnOnce() -> T) -> (T, usize) {
    let installed =
        *INSTALLED.get_or_init(|| tracing::subscriber::set_global_default(CountOnThread).is_ok());
    assert!(
        installed,
        "another global tracing subscriber was installed first; nothing would be counted"
    );
    // Repairs a callsite left "never" by a `register()` that overlapped the
    // first install. No test can pin this (the install's own dispatch
    // already rebuilds every callsite, and the window cannot be forced);
    // `garim-app/src/test_log.rs` says the same of its call.
    tracing::callsite::rebuild_interest_cache();
    assert!(
        !COUNTING.with(Cell::get),
        "this thread is already counting warnings"
    );
    let _counting = Counting::start();
    let result = body();
    (result, WARNINGS.with(Cell::get))
}

/// Ends this thread's count when dropped, a panic in the body included.
struct Counting;

impl Counting {
    fn start() -> Counting {
        WARNINGS.with(|warnings| warnings.set(0));
        COUNTING.with(|counting| counting.set(true));
        Counting
    }
}

impl Drop for Counting {
    fn drop(&mut self) {
        let _ = COUNTING.try_with(|counting| counting.set(false));
    }
}

/// Interested in WARN and above on every thread; counts on counting threads.
struct CountOnThread;

impl Subscriber for CountOnThread {
    // Answers from the level alone: `register_callsite` defaults to this,
    // and an answer that depended on the thread would cache "never" for
    // the first thread that is not counting, the fault this module avoids.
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
        // `try_with`: an event logged while the thread's locals are torn
        // down is dropped, not a panic.
        if COUNTING.try_with(Cell::get).unwrap_or(false) {
            let _ = WARNINGS.try_with(|warnings| warnings.set(warnings.get() + 1));
        }
    }
    fn enter(&self, _: &span::Id) {}
    fn exit(&self, _: &span::Id) {}
}

#[test]
fn events_of_other_threads_are_not_counted() {
    let ((), counted) = count_warnings(|| {
        std::thread::spawn(|| tracing::warn!("from another thread"))
            .join()
            .unwrap();
    });
    assert_eq!(counted, 0);
}

#[test]
fn a_panicking_body_ends_the_count() {
    let failed = std::panic::catch_unwind(|| {
        count_warnings(|| {
            tracing::warn!("before the panic");
            panic!("the body fails");
        })
    });
    assert!(failed.is_err());
    assert!(!COUNTING.with(Cell::get));
    let ((), counted) = count_warnings(|| tracing::warn!("after the panic"));
    assert_eq!(counted, 1);
}
