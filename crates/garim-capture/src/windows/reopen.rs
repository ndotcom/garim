// SPDX-License-Identifier: GPL-3.0-or-later
//! Reopening the camera inside a running hand-off: the request, the rule,
//! the fact and the handle. The run itself is the owner thread's
//! (`owner.rs`, `run_reopen`), so it never overlaps an open, a listing
//! check or a close.
//!
//! A handle only merges a cause into an atomic and tries to wake the owner
//! through its command channel; the channel holds one command and may be
//! full, so the owner looks at the request after every command it serves,
//! and a request is never lost. A run takes the strongest cause asked;
//! requests made while it runs join it, and only a stronger cause asked
//! during a pass that did nothing gets one more pass. The merge and the
//! fact follow the macOS half (`macos/reopen.rs`); both end a pass that
//! acted with a plain store and a pass that did nothing with a
//! compare-and-swap, so a stronger cause merged after the run's last read
//! is not cleared unrun. Here a failed swap runs that cause in the same
//! run; on macOS it is left for the block queued behind.
//!
//! A reopen that acts rebuilds the whole device, as Chromium
//! (`media/capture/video/win/video_capture_device_mf_win.cc` L2647-2685 and
//! `RecreateMFSource` L2758-2796 at 7d89ae6), Qt (`reactivate()` in
//! `qwindowsmediadevicesession.cpp` L82-90 at 9bb9307) and OBS
//! (`libdshowcapture` `source/dshowcapture.cpp` L47-52 at c13d4b7) do; none
//! keeps the source or the reader, and Microsoft asks for the source to be
//! shut down ("Audio/Video Capture in Media Foundation"). In order: the old
//! session is stopped (so its cancelled reads post no error) and drained
//! (its flush has come and none of its callbacks runs); its reader, source
//! and activation are released; under the publisher's lock the session
//! number advances and `capture(Timeout)` goes in every mailbox, which
//! makes the next frame start a new capture generation (ADR-0017); the
//! device is looked up; a new session is built with fresh cells and its
//! first sample requested. A drain that does not end within the flush
//! bound leaks what it holds, drops the publisher (every receiver returns
//! `capture(Other)` for good) and ends the owner, as a close whose flush
//! never comes does. No project read waits for a flush at all (Chromium's
//! `StopAndDeAllocate`, L1657-1678, does not; Qt and OpenCV never flush).
//!
//! The device: the same symbolic link; when it is not listed, under
//! `WhenGone::OpenDefault` a `User` request opens what a fresh start would
//! open (`Capture::default_device`, the first listed) and the others fail
//! with `NotFound` (ADR-0013's amendment); under `WhenGone::NotFound` no
//! other camera is opened for anyone and every cause fails with `NotFound`
//! (`CaptureRequest::when_gone`). Chromium and GStreamer fail when the link is gone
//! (`video_capture_device_factory_win.cc` L658-660 at 7d89ae6;
//! `gstmfsourcereader.cpp` L808-817 at f81c681); OBS falls back to a device
//! of the same name (`libdshowcapture` `source/dshow-base.cpp` L110-123 at
//! c13d4b7). Garim follows a fresh start, so "try again" opens what
//! stopping and starting would.
//!
//! A reopen that fails after the look-up releases what it built at once
//! and reports its error once through the receivers. When the listing, the
//! look-up or the builder failed, the lost word holds nothing for the new
//! session, so receivers then get their own timeouts; when the first
//! request was refused, the new session is lost as `Other` and the timeout
//! hook keeps answering `Other`.
//! The camera's drop keeps its one-second bound (ADR-0016): the owner reads
//! the drop's flag before every step that takes time, so a step not begun
//! is never begun after the drop; a call already in flight finishes and is
//! released when it returns.

use std::sync::atomic::Ordering::SeqCst;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use garim_core::CaptureTime;

use super::clock::capture_now;
use super::owner::Command;
use crate::capture::{ReopenCause, Reopener};
use crate::handoff::Publisher;

/// How long after a reopen's first sample request "no frame and no error
/// yet" still counts as starting: the bound ADR-0013's amendment gives the
/// fact, so "try again" answers in the same time on every system. It is
/// libwebrtc's Android capturer's freeze report time
/// (`CAMERA_FREEZE_REPORT_TIMOUT_MS`,
/// `sdk/android/api/org/webrtc/CameraVideoCapturer.java` L112 at webrtc
/// db2fab0). Others wait longer for a first frame: Chromium 10 s
/// (`kCaptureStartTimeout`,
/// `third_party/blink/renderer/platform/video_capture/video_capture_impl.h`
/// L134 at 7d89ae6), OpenCV's Media Foundation backend 10 s per grab
/// (`modules/videoio/src/cap_msmf.cpp` L1835 at 8b5e515), and this
/// backend's own open (`OPEN_BOUND`). A first frame slower than this is
/// taken as not coming; a further press then tears the start down. The
/// first-frame time of a Windows camera is not measured yet.
pub(crate) const WARM_UP: Duration = Duration::from_secs(4);

/// The counts a reopen that acted took at its reset, and when its first
/// sample was requested.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Acted {
    pub(crate) published: u64,
    pub(crate) failed: u64,
    pub(crate) began: CaptureTime,
}

/// Whether a reopen is under way at `now`: one is `requested` (queued or
/// running, with no bound), or one `acted` and neither count has moved
/// since and the warm-up has not passed. A clock read earlier than
/// `began` counts as inside the warm-up. Pure.
pub(crate) fn reopening(
    requested: bool,
    acted: Option<Acted>,
    published: u64,
    failed: u64,
    now: CaptureTime,
) -> bool {
    requested
        || acted.is_some_and(|acted| {
            published == acted.published
                && failed == acted.failed
                && now
                    .checked_duration_since(acted.began)
                    .is_none_or(|since| since < WARM_UP)
        })
}

/// Whether a pass acts: never while frames arrive (`delivering`), and
/// never inside the warm-up of a reopen that acted and is unanswered
/// (`warming`) unless the device is known gone. The macOS half's rule
/// without its interruption term: a source reader does not forward such
/// an event to `OnEvent` (`IMFSourceReaderCallback::OnEvent`).
pub(crate) fn reopen_acts(delivering: bool, gone: bool, warming: bool) -> bool {
    !delivering && (!warming || gone)
}

/// A cause's strength when requests are merged: the user's beats a
/// device's, which beats a permission change. 0 is "none".
pub(crate) fn rank(cause: ReopenCause) -> u8 {
    match cause {
        ReopenCause::Permission => 1,
        ReopenCause::Device => 2,
        ReopenCause::User => 3,
    }
}

/// The cause of `rank`, `None` for 0 or an unknown rank.
pub(crate) fn cause_of(rank: u8) -> Option<ReopenCause> {
    match rank {
        1 => Some(ReopenCause::Permission),
        2 => Some(ReopenCause::Device),
        3 => Some(ReopenCause::User),
        _ => None,
    }
}

/// The publisher's three counters, cloned once at open; they survive every
/// reopen, since the publisher does.
#[derive(Clone)]
pub(crate) struct Counts {
    published: Arc<AtomicU64>,
    failed: Arc<AtomicU64>,
    mark: Arc<AtomicU64>,
}

impl Counts {
    pub(crate) fn of(publisher: &Publisher) -> Counts {
        Counts {
            published: publisher.published(),
            failed: publisher.failed(),
            mark: publisher.mark(),
        }
    }

    /// `(published, failed)`.
    pub(crate) fn now(&self) -> (u64, u64) {
        (self.published.load(SeqCst), self.failed.load(SeqCst))
    }

    /// A frame was handed over since the last error, timeout or reopen.
    pub(crate) fn delivering(&self) -> bool {
        self.published.load(SeqCst) > self.mark.load(SeqCst)
    }

    /// Moves the mark up to the frames handed over, never back: a plain
    /// store could put back a newer mark `Publisher::fail` stored
    /// meanwhile (as `macos/delegate.rs` `mark_at`).
    pub(crate) fn mark_not_delivering(&self) {
        self.mark.fetch_max(self.published.load(SeqCst), SeqCst);
    }
}

/// What the handle and the owner thread share about reopening.
pub(crate) struct Reopen {
    /// The strongest cause asked since the last run ended ([`rank`]); 0:
    /// none. Its being non-zero is "a reopen is requested".
    asked: AtomicU8,
    /// The last reopen that acted and whose first sample was requested;
    /// held only for a copy or a store, never across a call.
    acted: Mutex<Option<Acted>>,
    /// The owner thread serves no more requests: its serving ended (closed,
    /// a panic) or a drain leaked.
    ended: AtomicBool,
    /// The camera's drop has begun: the owner's `close_asked`.
    closed: Arc<AtomicBool>,
    pub(crate) counts: Counts,
}

impl Reopen {
    pub(crate) fn new(closed: Arc<AtomicBool>, counts: Counts) -> Reopen {
        Reopen {
            asked: AtomicU8::new(0),
            acted: Mutex::new(None),
            ended: AtomicBool::new(false),
            closed,
            counts,
        }
    }

    fn acted_lock(&self) -> MutexGuard<'_, Option<Acted>> {
        self.acted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Merges `cause` into the request; false, merging nothing, once the
    /// camera's drop has begun or the owner has ended.
    pub(crate) fn ask(&self, cause: ReopenCause) -> bool {
        if self.closed.load(SeqCst) || self.ended.load(SeqCst) {
            return false;
        }
        self.asked.fetch_max(rank(cause), SeqCst);
        true
    }

    /// The strongest cause's rank asked since the last run ended.
    pub(crate) fn asked(&self) -> u8 {
        self.asked.load(SeqCst)
    }

    pub(crate) fn requested(&self) -> bool {
        self.asked() != 0
    }

    /// Ends a run whose last pass acted: the requests made during it joined
    /// it.
    pub(crate) fn end_run(&self) {
        self.asked.store(0, SeqCst);
    }

    /// Ends a run whose last pass ran for `ran` and did nothing, unless a
    /// stronger cause was merged since; whether it ended.
    pub(crate) fn end_run_unless_stronger(&self, ran: u8) -> bool {
        self.asked.compare_exchange(ran, 0, SeqCst, SeqCst).is_ok()
    }

    /// The owner has ended: no request is served from now on.
    pub(crate) fn end(&self) {
        self.ended.store(true, SeqCst);
    }

    /// Records that a reopen acted with the counts its reset read and that
    /// its first sample was requested at `began`.
    pub(crate) fn note_acted(&self, (published, failed): (u64, u64), began: CaptureTime) {
        *self.acted_lock() = Some(Acted {
            published,
            failed,
            began,
        });
    }

    /// Moves the acted record's start (tests step past or inside the
    /// warm-up without waiting on a clock).
    #[cfg(test)]
    pub(crate) fn set_acted_began(&self, began: CaptureTime) {
        if let Some(acted) = self.acted_lock().as_mut() {
            acted.began = began;
        }
    }

    /// A reopen acted and the stream has not answered it by `now`, inside
    /// the warm-up ([`reopening`] with nothing requested).
    pub(crate) fn acted_unanswered(&self, now: CaptureTime) -> bool {
        let acted = *self.acted_lock();
        let (published, failed) = self.counts.now();
        reopening(false, acted, published, failed, now)
    }

    /// The fact of [`Reopener::reopening`] at `now`. The request is read
    /// before the acted record: the owner records `acted` before it clears
    /// the request. The lock is held for a copy only.
    pub(crate) fn reopening_at(&self, now: CaptureTime) -> bool {
        if self.closed.load(SeqCst) || self.ended.load(SeqCst) {
            return false;
        }
        let requested = self.requested();
        let acted = *self.acted_lock();
        let (published, failed) = self.counts.now();
        reopening(requested, acted, published, failed, now)
    }
}

/// The halves [`crate::Capture::reopener`] returns for `reopen`. Both hold
/// it weakly; `ask` also holds a sender of the owner's channel, which keeps
/// the channel connected as the timeout hook's sender does. Neither holds
/// a Media Foundation object: the device lives on the owner thread.
pub(super) fn handle(reopen: &Arc<Reopen>, wake: SyncSender<Command>) -> Reopener {
    let weak = Arc::downgrade(reopen);
    let read = Weak::clone(&weak);
    Reopener {
        ask: Box::new(move |cause| {
            if weak.upgrade().is_some_and(|reopen| reopen.ask(cause)) {
                // A full channel is fine: the owner reads the request after
                // every command it serves.
                let _ = wake.try_send(Command::Reopen);
            }
        }),
        reopening: Arc::new(move || {
            read.upgrade()
                .is_some_and(|reopen| reopen.reopening_at(capture_now()))
        }),
    }
}
