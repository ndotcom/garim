// SPDX-License-Identifier: GPL-3.0-or-later
//! Captures what the code under test logs, for unit tests that assert on
//! log lines (`start`'s and `settings`' tests).
//!
//! The capture uses one subscriber for the whole test process, installed as
//! the global default on first use, rather than a subscriber scoped to the
//! test's thread. `tracing-core` caches, per callsite and per process,
//! whether the callsite is ever enabled; it decides at the callsite's first
//! hit (`DefaultCallsite::register` and `rebuild_callsite_interest` in its
//! `src/callsite.rs`), and while only one dispatcher exists it asks only the
//! current dispatcher of the thread that hits it (the `JustOne` rebuilder,
//! which calls `get_default` in `src/dispatcher.rs`). With scoped capture,
//! a test on another thread that reaches the same `warn!` first, with
//! nothing set on its thread, caches "never", and the capturing test then
//! sees nothing (tokio-rs/tracing issue 3611; issue 2874 describes the same
//! "never" cached on the v0.1 line and never invalidated). With one global
//! subscriber that is always interested at INFO, every callsite caches
//! "enabled" and each thread keeps its own lines in its own buffer.
//!
//! Precedents: `tracing-test` (dbrgn/tracing-test, the macro's `lib.rs` and
//! `internal.rs`) installs one subscriber for the process and ties events
//! to a test by a span named after it; `test-log` installs one `fmt`
//! subscriber with `try_init`, writing through
//! `tracing_subscriber::fmt::TestWriter`, which prints so that libtest
//! captures output per test thread. Garim uses `test-log`'s form with its
//! own per-thread buffer. Where it differs: libtest hands a test's output
//! capture on to the threads the test spawns, with a spawn hook
//! (`library/test/src/lib.rs` in the Rust 1.100 sources, lines 142-150:
//! `std::thread::add_spawn_hook` with `io::set_output_capture`); this
//! helper captures the calling thread only, so lines logged on threads the
//! test starts (the keeper's, the loop's) are not captured.
//!
//! What remains: a thread inside `register()` for a callsite, that read "no
//! dispatcher" before the first install and stores "never" after the
//! installer's rebuild, leaves that callsite disabled. Only a capture that
//! overlaps the process's first install is exposed, for the length of one
//! `register()` call. Every entry calls `rebuild_interest_cache`, which
//! repairs it for every later capture. No test can pin that rebuild (the
//! install's own `Dispatch::new` already rebuilds every callsite, and the
//! window cannot be forced), so it is not dead code.
//!
//! Under `cargo nextest` each test is its own process and none of this
//! arises; the shared subscriber is for `cargo test`.

use std::cell::RefCell;
use std::io::Write;
use std::sync::OnceLock;

thread_local! {
    /// This thread's capture: `Some` while `captured` runs on it.
    static BUFFER: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

/// Whether this process's global subscriber is the one installed here.
static INSTALLED: OnceLock<bool> = OnceLock::new();

/// Runs `body` and returns what was logged at INFO and above on THIS thread
/// while it ran, as `tracing_subscriber::fmt` lines without colour (the
/// layout `start::logging` uses).
///
/// Panics if another global subscriber was installed first, and if this
/// thread is already capturing.
pub(crate) fn captured(body: impl FnOnce()) -> String {
    let installed = *INSTALLED.get_or_init(|| {
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .with_writer(|| ThreadBuffer)
            .finish();
        tracing::subscriber::set_global_default(subscriber).is_ok()
    });
    assert!(
        installed,
        "another global tracing subscriber was installed first; captures would see nothing"
    );
    tracing::callsite::rebuild_interest_cache();
    let nested = BUFFER.with(|buffer| buffer.borrow().is_some());
    assert!(!nested, "this thread is already capturing logs");
    let guard = Capture::start();
    body();
    String::from_utf8_lossy(&guard.take()).into_owned()
}

/// The text of every warning logged on this thread while `run` runs, one
/// formatted line each.
pub(crate) fn warnings_during<T>(run: impl FnOnce() -> T) -> (T, Vec<String>) {
    let mut result = None;
    let text = crate::test_log::captured(|| result = Some(run()));
    let warnings = text
        .lines()
        .filter(|line| line.contains(" WARN "))
        .map(str::to_owned)
        .collect();
    (result.expect("`captured` runs the body"), warnings)
}

/// Ends this thread's capture when dropped, a panic in the body included.
struct Capture;

impl Capture {
    fn start() -> Capture {
        BUFFER.with(|buffer| *buffer.borrow_mut() = Some(Vec::new()));
        Capture
    }

    fn take(self) -> Vec<u8> {
        BUFFER.with(|buffer| buffer.borrow_mut().take().unwrap_or_default())
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = BUFFER.try_with(|buffer| buffer.borrow_mut().take());
    }
}

/// Appends to the emitting thread's capture, or discards when it has none.
struct ThreadBuffer;

impl Write for ThreadBuffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let _ = BUFFER.try_with(|buffer| {
            if let Some(kept) = buffer.borrow_mut().as_mut() {
                kept.extend_from_slice(bytes);
            }
        });
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::{Arc, Barrier};

    use super::*;

    /// The one callsite of `a_capture_sees_a_warning_another_thread_hit_first`;
    /// no other test reaches it.
    fn warn_once() {
        tracing::warn!("seen from the capturing thread");
    }

    /// Another thread hits the callsite first with nothing capturing there;
    /// the capturing thread must still see its own hit. Under `cargo test`
    /// this guards against a return to scoped capture only when no other
    /// dispatcher is alive at that moment; under `cargo nextest` always.
    #[test]
    fn a_capture_sees_a_warning_another_thread_hit_first() {
        let text = captured(|| {
            std::thread::spawn(warn_once).join().unwrap();
            warn_once();
        });
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 1, "{text}");
        assert!(
            lines[0].contains("seen from the capturing thread"),
            "{text}"
        );
    }

    /// Both captures are forced to overlap. A panic inside one capture
    /// before a `wait` would show as a hang, not a failure; with the helper
    /// as written the only panics before the body are the install check (no
    /// other global subscriber exists in this binary) and the nesting check
    /// (a fresh thread is never capturing), and `warn!` does not panic.
    #[test]
    fn a_capture_sees_only_its_own_threads_events() {
        let barrier = Arc::new(Barrier::new(2));
        let capture = |name: &'static str| {
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                captured(|| {
                    barrier.wait();
                    tracing::warn!("{name}");
                    barrier.wait();
                })
            })
        };
        let (first, second) = (capture("from-first"), capture("from-second"));
        let (first, second) = (first.join().unwrap(), second.join().unwrap());
        assert_eq!(first.lines().count(), 1, "{first}");
        assert!(first.contains("from-first"), "{first}");
        assert_eq!(second.lines().count(), 1, "{second}");
        assert!(second.contains("from-second"), "{second}");
    }

    #[test]
    fn nothing_is_captured_below_info() {
        let text = captured(|| {
            tracing::info!("kept");
            tracing::debug!("dropped");
        });
        assert!(text.contains("kept"), "{text}");
        assert!(!text.contains("dropped"), "{text}");
    }

    #[test]
    fn a_panicking_body_ends_the_capture() {
        let failed = catch_unwind(|| {
            captured(|| {
                tracing::warn!("before-the-panic");
                panic!("the body fails");
            })
        });
        assert!(failed.is_err());
        let text = captured(|| tracing::warn!("after-the-panic"));
        assert!(text.contains("after-the-panic"), "{text}");
        assert!(!text.contains("before-the-panic"), "{text}");
    }

    #[test]
    #[should_panic(expected = "this thread is already capturing logs")]
    fn a_nested_capture_is_refused() {
        captured(|| {
            captured(|| {});
        });
    }

    #[test]
    fn a_refused_nested_capture_leaves_the_outer_one_intact() {
        let text = captured(|| {
            let inner = catch_unwind(AssertUnwindSafe(|| captured(|| {})));
            assert!(inner.is_err());
            tracing::warn!("outer-still-captures");
        });
        assert!(text.contains("outer-still-captures"), "{text}");
    }
}
