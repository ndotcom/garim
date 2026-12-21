// SPDX-License-Identifier: GPL-3.0-or-later
//! The reader count of Garim Camera for a host with no loop (ADR-0012,
//! amendment of 2026-12-02): one watch per host process, made at start-up
//! and kept until exit, that keeps the count current with no feed and no
//! stream. It handles no frame and opens no camera.
//!
//! Invariant: a count that cannot be read is [`ReaderCount::Unknown`],
//! never zero, so the host never opens the camera on it (ADR-0012 rule 2).

use crate::camera::ReaderCount;
#[cfg(any(test, feature = "fake"))]
use crate::camera::Signals;

/// The reader count of Garim Camera for a host with no loop (ADR-0012 rule 2).
/// Made by [`system_reader_watch`](crate::system_reader_watch) where this
/// system has a watch, or by `fake::reader_watch` in tests; it exists on every
/// system so the host can name it without `cfg`. `Send` and `Sync`.
///
/// A second call of [`system_reader_watch`](crate::system_reader_watch) in one
/// process answers, on macOS, another watch; on Windows `None`, since the
/// process's one watch owns the names it watches (ADR-0021, amendment of
/// 2026-12-02); elsewhere `None`, as every call does.
pub struct ReaderWatch {
    inner: Inner,
}

const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<ReaderWatch>();
};

/// Where the count comes from. With neither variant compiled (a system
/// with no watch, outside tests) no `ReaderWatch` can be made.
enum Inner {
    #[cfg(target_os = "macos")]
    System(crate::macos::Supervisor),
    #[cfg(windows)]
    Windows(crate::windows::Watch),
    #[cfg(any(test, feature = "fake"))]
    Fixed(Signals),
}

impl ReaderWatch {
    #[cfg(target_os = "macos")]
    pub(crate) fn system(supervisor: crate::macos::Supervisor) -> ReaderWatch {
        ReaderWatch {
            inner: Inner::System(supervisor),
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn supervisor(&self) -> Option<&crate::macos::Supervisor> {
        match self.inner {
            Inner::System(ref s) => Some(s),
            #[cfg(any(test, feature = "fake"))]
            Inner::Fixed(_) => None,
        }
    }

    #[cfg(windows)]
    pub(crate) fn windows(watch: crate::windows::Watch) -> ReaderWatch {
        ReaderWatch {
            inner: Inner::Windows(watch),
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub(crate) fn fixed(signals: Signals) -> ReaderWatch {
        ReaderWatch {
            inner: Inner::Fixed(signals),
        }
    }

    /// `Known(n)` as the driver last published it; `Unknown` while Garim
    /// Camera is absent (on Windows only for a count above zero while no
    /// transport is started; see below), not alive, or its count could not be
    /// read, and until the watch's first look has run. A count was read by
    /// a look (macOS) or a scan (Windows) of the watch that began at most
    /// [`reader_count_stale_after`] before the call. A fake watch applies
    /// no bound.
    /// Any thread; never blocks.
    ///
    /// On macOS: 5 s between looks, and unknown once two looks were
    /// missed: that bound, 10 s, is [`reader_count_stale_after`], which
    /// says what it is a bound of. On macOS it counts the time the computer
    /// is awake: the count from before a sleep stands until the first look
    /// after wake. A look that takes longer than 5 s makes the count `Unknown`
    /// for that gap, so the camera is not opened on it.
    ///
    /// On Windows: the watch scans the readers table at once, whenever a
    /// reader sets `Wake`, and about once a second. The count is `Unknown`
    /// once the last completed scan began more than two seconds ago; after
    /// a step of the watch failed or the table's header was found damaged,
    /// until the next scan; and while another program holds the table's
    /// names ([`ReaderWatch::held`]). A scan that counts a reader while this
    /// process has no started transport under the watch's names (for the
    /// system's watch: no started `SectionCamera` under the product's
    /// names) withholds the count (`Unknown`) when the last answer on the
    /// registration of Garim Camera's filter, read at most about a second
    /// before, said not registered or could not be read, or when the name
    /// of the frames' section exists or cannot be looked at: such a reader
    /// may not be one this host can feed (ADR-0012; ADR-0021). A scan that
    /// counts none gives `Known(0)` whatever the registration or the name
    /// says, also while Garim Camera is absent, where `Unknown` is what a
    /// count above zero reads unless such a transport is started: nobody
    /// reads, and a zero opens no camera. While such a transport is started
    /// a scan counts the table and asks neither. Apart from a withheld
    /// count (below), a count from a scan stands until the next scan, so a
    /// change of the frames' name reaches it up to about a second later,
    /// and the transport's stop ends what it exempts up to about a second
    /// later; a change of the registration while no such transport is
    /// started reaches it up to about two seconds later, and one made while
    /// such a transport is started is not seen until that transport stops,
    /// then up to about two seconds after the stop. A withheld count reads
    /// as `Known` while such a transport is started at the moment of the
    /// read, so after a start a withheld count does not wait for the next
    /// scan; a read that finds the list of started transports locked at
    /// that instant reads `Unknown` for that read alone, and from the first
    /// scan that begins after the start the count is read without the lock.
    /// The clock counts time asleep while the watch's wait does not, so on
    /// resume the count is `Unknown` until the first scan, at most a second
    /// later (ADR-0021, amendment of 2026-12-02). The clock is `Instant`,
    /// which Rust's standard library takes from `QueryPerformanceCounter`
    /// on Windows (`std::time::Instant`, "Platform-specific behavior"; it
    /// says the call may change), and that counter includes "the time when
    /// the machine was in a sleep state such as standby, hibernate, or
    /// connected standby" (Microsoft, "Acquiring high-resolution time
    /// stamps"). Of the wait, Microsoft says (`WaitForSingleObject`, for
    /// Windows 8 and newer): "The *dwMilliseconds* value does not include
    /// time spent in low-power states. For example, the timeout does not
    /// keep counting down while the computer is asleep."
    pub fn readers(&self) -> ReaderCount {
        match self.inner {
            #[cfg(target_os = "macos")]
            Inner::System(ref supervisor) => supervisor.readers(),
            #[cfg(windows)]
            Inner::Windows(ref watch) => watch.readers(),
            #[cfg(any(test, feature = "fake"))]
            Inner::Fixed(ref signals) => signals.readers(),
        }
    }

    /// Whether another program holds what the watch needs: on Windows the
    /// names of the readers table or the wake event, refused for two
    /// seconds (ADR-0021); the watch goes on trying once a second and this
    /// turns false once it has them. False on macOS and for the fake. True
    /// implies [`ReaderWatch::readers`] is `Unknown`. A notice built on it
    /// may clear itself: a host restarted right after a crash can be
    /// refused until the dead host's readers have let go (about two
    /// seconds at worst). Any thread; never blocks.
    pub fn held(&self) -> bool {
        match self.inner {
            #[cfg(target_os = "macos")]
            Inner::System(_) => false,
            #[cfg(windows)]
            Inner::Windows(ref watch) => watch.held(),
            #[cfg(any(test, feature = "fake"))]
            Inner::Fixed(_) => false,
        }
    }
}

impl ReaderWatch {
    /// The records the watch's scans have freed: `Some` for the Windows
    /// watch, `None` for the others and for a fake. For tests and the test
    /// host's printout (`fake::reader_watch_frees`).
    #[cfg(any(test, feature = "fake"))]
    pub(crate) fn frees(&self) -> Option<u64> {
        match self.inner {
            #[cfg(target_os = "macos")]
            Inner::System(_) => None,
            #[cfg(windows)]
            Inner::Windows(ref watch) => Some(watch.frees()),
            Inner::Fixed(_) => None,
        }
    }
}

/// How long ago the reader watch's last completed look may have begun
/// before [`ReaderWatch::readers`] answers [`ReaderCount::Unknown`]: `Some`
/// on macOS and Windows, `None` where there is no watch. A caller that gets
/// `None` relies on no bound and does not proceed on one; it never
/// substitutes zero.
///
/// What the bound gives: a known count was read at most this long before
/// the call. Every read of the count runs on the watch's one queue (macOS)
/// or its one worker (Windows), each look reads it, and a look is dated by
/// its beginning. A look that began exactly this long ago is still fresh
/// (on Windows to the microsecond: the watch stores a scan's time in
/// microseconds, which can only make a count read `Unknown` earlier), so a
/// caller that needs a count read after some instant waits strictly
/// longer.
///
/// The age is counted in [`std::time::Instant`], which on macOS does not
/// advance while the Mac sleeps: the count from before a sleep stands until
/// the first look after wake. A caller measures its wait in `Instant` only.
/// On macOS a wake neither shortens nor completes it; on Windows see
/// [`ReaderWatch::readers`].
///
/// A fake watch applies no bound.
#[must_use]
pub fn reader_count_stale_after() -> Option<std::time::Duration> {
    #[cfg(target_os = "macos")]
    {
        Some(crate::macos::STALE_AFTER)
    }
    #[cfg(windows)]
    {
        Some(crate::windows::STALE_AFTER)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        None
    }
}

/// This system's reader watch: `None` here, since this system has no
/// watch yet (Linux gets its own with its host-start task, ADR-0012); the
/// host then behaves as it did without one.
#[cfg(not(any(target_os = "macos", windows)))]
pub fn system_reader_watch() -> Option<ReaderWatch> {
    None
}

#[cfg(all(test, not(any(target_os = "macos", windows))))]
mod tests {
    use super::*;

    #[test]
    fn system_reader_watch_is_none_here() {
        assert!(system_reader_watch().is_none());
    }

    /// Where there is no watch the crate publishes no staleness bound, so
    /// no caller can rest on one.
    #[test]
    fn no_bound_is_published_here() {
        assert_eq!(reader_count_stale_after(), None);
    }
}
