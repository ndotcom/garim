// SPDX-License-Identifier: GPL-3.0-or-later
//! The loop keeper: the one thread that starts and stops the frame loop
//! for the window, so the user interface thread never waits for a camera
//! (at quit only, and for a bounded time: [`Keeper::quit_and_wait`]).
//!
//! The camera runs while the window is shown, for its preview, and stops
//! when the window is closed, hidden or minimised, unless a reader of Garim
//! Camera keeps the loop, or was keeping it until a moment ago (ADR-0012
//! rule 3 and its amendment, the reader's wait below). The window
//! only reports: [`Keeper::alive`] at the start of every pass of its user
//! interface thread, drawn or not, [`Keeper::shown`] on every full (drawn)
//! pass, [`Keeper::not_shown`] when it knows it is not visible. The keeper thread
//! owns the [`Pipeline`]; the window reads a copy of what it needs with
//! [`Keeper::view`] and takes the preview's reader with
//! [`Keeper::take_preview`]. Where the source answers the reader count
//! ([`LoopSource::readers`]), a known count above zero also asks for a loop
//! while the window is not shown, and the keeper starts it (ADR-0012 rule
//! 2 and its amendment on a reader's demand): an unknown count never does,
//! starts for a new demand made while the window is not shown are spaced
//! by [`READER_START_SPACING`], and a loop a reader keeps that feeds Garim
//! Camera nothing is released after [`START_ALLOWANCE`]. Starting the host
//! process itself is not this module's.
//!
//! The reader's wait (ADR-0012, rule 3's amendment): with the window not
//! shown, a running loop no reader is known to keep on a turn is still kept
//! when a reader was known for it less than a bound before, the bound for
//! what the count reads: [`Timing::reader_gone_after`] for a known zero,
//! [`Timing::reader_unknown_after`] for an unknown count (on a source that
//! answers no count, the loop's signals' count, a panic read as unknown).
//! The stamp is the keeper's clock at the last turn a reader was known to
//! keep the loop, whether the window was shown or not, or the return of a
//! start made for a reader; a loop no reader was ever known for has none
//! and is not waited for. A reader that reconnects reads as a known zero
//! for a moment, and a watch that fails one read answers unknown; without
//! the wait one such turn would take a meeting's picture. The cost: the
//! camera stays on, and the loop goes on sending under the cover policy,
//! to a reader that may or may not be there, until the first turn at or
//! after the bound (up to a turn later); for a loop started for a reader
//! the bound runs from that start's return. Both bounds are zero by default and
//! the app takes them from `platform` by system. Precedents: Chromium's
//! capture manager, Apple's camera extension template, OBS's drivers and
//! v4l2-relayd release at once on an exact count fed by events (Garim's
//! zero can be the reader reconnecting); WirePlumber waits 5 s for an idle
//! or errored node. A loop only the wait keeps is wanted as a reader's
//! loop is (its preview's copies end), but gets no reopen and uses up no
//! retry, and the outdated choice's wait reads only a known reader; the
//! wait never starts a loop, and ends at once at Quit. Meanwhile
//! [`LoopView::reader_lately`] lets the window and the tray say what is
//! being sent rather than "resting", as GNOME Shell holds its "in use"
//! indicator 500 ms after the camera stops and Firefox keeps it until the
//! hardware is off (Chromium's hides at once, with the capture ended).
//!
//! The keeper starts no loop for a reader while the app has not allowed it
//! ([`Keeper::allow_reader_starts`]), which the app does only while its
//! tray is present, so a reader never starts a loop with no surface on
//! screen to say what it sends; that a tray was built does not mean the
//! user can see it. Whether a Garim with no tray may start a loop for a
//! reader is left open by ADR-0012's amendment on a reader's demand;
//! removing this guard needs that decision.
//!
//! Only a START for a reader needs reader starts to be allowed. A loop that
//! runs is kept for a counted reader after the window is hidden, with or
//! without a tray (`kept_by_a_reader`, `reader_keeps`), while it feeds or
//! is within its start allowance, because taking it away at the hide would
//! cut an application's video in a call (ADR-0012's amendment of
//! 2026-12-31); one that has fed nothing for longer than the allowance
//! while the window is not shown is released (`release`). A start under way
//! follows the same rule (`give_up_rule`): it is not given up while a
//! reader was counted at its turn. What is sent meanwhile is bounded by the
//! rules for a window that is not shown.
//!
//! The lock: when the screen locks ([`Keeper::set_locked`], the word of
//! the app's platform watcher; a watcher that cannot tell for three looks
//! in a row reports "not locked", and fewer keep what was last reported),
//! the window's demand ends at once: the window does not count as shown
//! while locked, whatever passes it reports (Windows goes on drawing it
//! behind its lock screen), so a loop only the window keeps is stopped
//! within a turn, and the demand's epoch steps once if the window counted
//! as shown, as when the window is hidden. A loop a reader keeps runs on,
//! and so does one the reader's wait keeps, for the rest of its bound, as
//! behind a hidden window. A reader starts nothing while
//! locked; a standing count starts a loop at the unlock by the rule for a
//! hidden window. This is its own condition in the turn, not
//! [`Keeper::allow_reader_starts`], which stays the app's switch. The
//! unlock forgets the window's passes (`Passes::not_shown`, under both the
//! lease and the stall rule), so the window counts as shown again only from
//! its next drawn pass: a drawn pass is the keeper's only proof that the
//! window is on screen, and an unlock notice may come before the lock
//! screen is gone. A failed start from before the lock is then tried
//! again, and a loop that died by itself while the window was not shown is
//! not, as when a window that was shown opens again after its demand
//! ended; on a source that does not answer the count, a window that goes
//! on calling [`Keeper::not_shown`] re-arms it as it does today. Only a lock counts, not a session
//! switched out or disconnected (ADR-0012's amendment on the lock).
//!
//! The settings a loop holds: where the system says that a setting which
//! sends a bare face applies only while the window counts as shown
//! ([`Timing::needs_shown`], [`NeedsShown`]; Windows), a running loop holds
//! the default in its place while the window does not count as shown, by
//! the same rule as everything above (the lease, the stall rule, the lock),
//! and while the tray's icon is not there ([`Keeper::set_tray_present`];
//! until the window first says it is, too), whether the window is shown or
//! not. The tray does not decide whether the window wants a loop.
//! One function writes a running loop's settings, under the keeper's lock:
//! from the calls that change the answer ([`Keeper::shown`],
//! [`Keeper::not_shown`], [`Keeper::set_locked`],
//! [`Keeper::set_tray_present`], [`Keeper::set_settings`]),
//! at once and whatever the keeper's thread is doing, and from every turn,
//! which sees what no call announces (a lapse of the lease or of the stall
//! bound). A start is given what the window's state says when it begins,
//! and what changed during the start right after it returns. With no switch
//! on, every loop holds the user's settings.
//!
//! Why a lease: the toolkit cannot always say that the window was
//! minimised. egui-winit 0.37 refreshes its `minimized` field on every
//! system but macOS (`src/lib.rs`, the `viewport_info.minimized` refresh
//! skipped there because asking deadlocks), and winit 0.30 never knows it
//! on Wayland (`platform_impl/linux/wayland/window/mod.rs`, `is_minimized`
//! returns `None`: "clients don't know whether they are minimized or not").
//! What every system does is stop running full passes of a window that is
//! not visible. So a drawn pass counts as the window being shown for
//! [`PASS_LEASE`], and the demand lapses when no drawn pass renews it. With
//! no stall bound the lapse is detection latency of at most
//! `PASS_LEASE + TICK` (under one, see the next paragraph); no release
//! debounce is added on top (ADR-0012 rule 3). The lease works only if the
//! window runs a full pass at least once per `PASS_LEASE` while it is
//! shown; the window asks for a repaint at least every 500 ms while shown
//! (the tray's poll, which every pass asks for; about every 33 ms while
//! the camera's pace is needed), half the lease. A
//! visible window that went idle without passes would stop the camera, and
//! each pass after that would re-arm a failed start.
//!
//! Where the system's own loops can stall the interface thread while the
//! window stays in view (on Windows a menu's modal loop runs no pass at
//! all), the keeper is given a stall bound ([`Timing::stall_bound`]; the
//! app takes it from `platform::stall_bound`) and tells two silences apart.
//! Passes that keep coming, less than a lease apart, with none drawn for a
//! lease mean the thread is alive and the window is not drawn: the window
//! is released, as by the lease (a gap of a lease or more between passes is
//! a stall and starts that span again). No pass of any kind means the
//! thread is stalled: the window stays shown. Neither keeps it shown for
//! longer than the bound without a drawn pass: no drawn pass for the bound
//! ends it, whatever else arrived. After any of these releases only a
//! drawn pass shows the window again. So a hung interface thread releases
//! the camera after the stall bound on Windows, and after the lease
//! elsewhere, and passes that draw nothing and come a lease or more apart
//! are released after the bound; without a stall bound
//! a user interface that runs no pass for a second for its own reasons (a
//! modal move or resize loop, a menu, a file dialog) ends the demand, and
//! the loop starts again on the next drawn pass. To the rest of the keeper
//! a release by the stall rule is the lease's lapse: the same end of the
//! window's demand and the same stop.
//!
//! Who ends the camera: the loop's owner holds the camera handle by value
//! ([`Started::camera`]) and ENDS it through the capture trait
//! ([`garim_capture::Ends::end`], ADR-0032), which returns at once with an
//! ending the keeper polls ([`garim_capture::Ending::state`]): `Ending`
//! while the close is under way, `NotEnded` once the backend's own bound
//! ([`garim_capture::END_FINAL_BOUND`]) has passed or it knows the end will
//! not come, `Ended` once the close has returned on the system that owns
//! the device. The keeper has no bound of its own: [`CameraEnd`] is what
//! the ending last said. LinuxBroadcast
//! (<https://github.com/Pedrojok01/linux-broadcast>,
//! `crates/pipeline/src/lazy.rs`) does the same: its feeder thread owns its
//! source, starts it itself when it engages (`start_source`) and takes it
//! down itself (`stop_source`, `self.source.take()`). The keeper first asks
//! the loop to stop ([`Pipeline::request_stop`]), then asks the camera to
//! end and polls the ending once, and joins the loop ([`Pipeline::stop`])
//! only after that, so the camera goes off at once (ADR-0012 rule 3) while
//! the loop's threads may take longer; after the join it polls once more.
//! An ending that has said `Ended` by then finishes the stop (`Idle`). One
//! that has not becomes a pending end that the keeper's thread keeps: the
//! phase stays [`Phase::Stopping`], every turn polls it (the reader count,
//! the settings and the listing go on), and NO LOOP STARTS while it lasts,
//! whatever asks for one, also on another camera; when it says `Ended` the
//! stop is finished and what was to follow happens (a loop that died by
//! itself is recorded only then, with the counts of the turn it died in).
//! The same pending end follows a start that gave no loop (it failed, it
//! panicked, or it was given up, below) and left a capture process behind
//! that had not exited ([`LoopSource::left_behind`], polled once when the
//! start returned): the phase is `Stopping` from the start's own
//! announcement, so no announcement says `Idle` while that process may
//! still hold the camera, and an end is pending exactly while the phase is
//! `Stopping` after a start as after a stop. A failed start's record is
//! written in that same announcement and stands through the end; nothing
//! more is recorded when it ends. With nothing left behind, or a leftover
//! already ended at that poll, the phase is `Idle` at once.
//!
//! A start that is no longer wanted is given up: the keeper hands the
//! source a question ([`LoopSource::start_while`]) that the source asks at
//! each step it can leave the start at (on Windows also while the first
//! open waits for its child's answer). The answer is no once Garim is
//! quitting, or when no reader was counted at the start's turn (a known
//! count that asks for a loop, whatever the reader-starts switch says) and
//! the window does not count as shown (hidden, minimised, locked, or the
//! lease or the stall bound lapsed without a drawn pass); once no, no for
//! the rest of that start. A start the source then gives up records no
//! failure and no retry: its phase is `Idle` (or `Stopping` while what it
//! left behind lives, above), with the access it read and an earlier
//! failure's record left as they were, and one line in the log. A start
//! that returns a loop is kept whatever the question said, and one that
//! panics is a failure whatever it said. What is not cut: an open that
//! runs in this process once begun, a device listing, a permission
//! question once asked, and the capture's own wait for an earlier capture
//! process to exit (a start that reaches it is not left there). Stated
//! limits: a reader that arrives after the
//! start's count does not protect it (the next turn starts again); a
//! source that answers no count (`LoopSource::readers` is `None`) counts
//! no reader, so a hide gives up a start whose loop, once running, its
//! signals would have kept; a window whose interface thread runs no drawn
//! pass for a lease during a start (one second on macOS and Linux; on
//! Windows passes with none drawn for a lease, or none drawn for the stall
//! bound) gives that start up, as the same lapse stops a running loop.
//!
//! A quit waits for a pending end with no bound of its own; the interface
//! thread's wait ([`Keeper::quit_and_wait`]) has one. So it reads as
//! Microsoft's service states ("Service State Transitions": a service that
//! reports `STOP_PENDING` is sent no further control request, and its next
//! state is `STOPPED`). The flag
//! comes before the close so that what the loop reads
//! from the closed feed is taken for the stop, not for a fault: it is
//! dropped at the loop's check before the hand-over and reaches neither
//! the output, the status nor the log. Between the flag and the join at
//! most one attempt to send completes: one whose check of the flag came
//! before the flag was set (a pair's frame under its own plan, the neutral
//! frame, or one resend of the last sent frame), or, if the output thread
//! has not reached its loop yet, the start's neutral frame; never the raw
//! picture outside the cover policy's two allowed cases. The output thread
//! ends at the flag, and its virtual camera with it, so that end may come
//! before or while the camera closes; the inference thread ends when the
//! feed's close wakes its read, or at the flag when it was not inside a
//! read (a pause after a capture error, a detection). In the log, `loop
//! stopped` normally comes before the camera's close has finished, and
//! the inference thread's `Stopped` follows the feed's close only when it
//! was inside its read; lines of different threads may reach the log out
//! of order, so nothing more is to be read from their order. Nothing
//! is sent after the stop returns, since it joins the output thread. The
//! driver then replaces the
//! last frame within its freshness limit; on Windows a host that stops in
//! order says "stopping" first (ADR-0011, ADR-0021, ADR-0022). Settings set
//! while a loop is being stopped, or in the turn that decides the stop, go
//! to the next loop; the frames still inside the stopping loop (at most the
//! one in inference and the one in the mailbox) are composed under the
//! settings they were planned with.
//!
//! Stated limits of the camera's end (ADR-0032):
//! - while an end is pending every start is refused, also of another
//!   device, and for good where the end never comes (a panic in `end` is
//!   such an end); the cure is quitting Garim. An open that failed with a
//!   timeout is not retried by itself;
//! - closes the keeper does not see: a source's own drops on an open's
//!   error paths that close in this process (a capture process a start
//!   left behind is awaited, above, through `left_behind`), and on Windows
//!   an `open` that timed out whose owner thread still holds the device (a
//!   later `Busy` is then still worded as another application's);
//! - a leftover that never exits refuses every start until Garim is quit,
//!   and the window says "not released";
//! - `Overdue` is published at a turn's poll: within one [`TICK`] of the
//!   backend's bound, later behind a listing under way (on Windows a
//!   listing can take about 20 seconds); on Windows the clock counts
//!   sleep, so an end pending across a sleep can read overdue at the first
//!   poll after the wake;
//! - a loop that died by itself and whose camera then does not end shows
//!   the camera closing, then not released; its own failure is named only
//!   when the end comes, and never if it never comes (a failed start's is
//!   named at once, above);
//! - after an end that never comes the update install stays blocked by the
//!   loop, the camera extension's restart holds and then gives up (its
//!   screen says the loop did not stop in time; nothing is launched), and a
//!   quit takes the interface thread's bound and reports
//!   [`QuitOutcome::StillStopping`];
//! - during a pending end the view keeps what it keeps between a join and
//!   `Idle`: the last published policy, so a bare-face warning can stand
//!   above "not released" until a quit (a reader may still hold that
//!   frame); if the keeper's thread is dead, the published end is stale,
//!   as everything it publishes is.
//!
//! Retries: [`Keeper::retry`] and the source's [`RetryHandle`] count a
//! [`RetryCause`] and wake the keeper; they open nothing and make no
//! demand. A failed start, or a loop released for feeding nothing, is
//! tried again when the window's demand ended and returned, for a new
//! reader demand (a count known to be zero, then known above zero), or
//! when a cause that fits its error counted up since the counts copied
//! before that start (`may_start`, `rearms`); a loop that ended by itself
//! only for the user's retry, or for the window's demand ending and
//! returning, never for a reader's demand or the window's first return
//! after it died while the window was not shown. A standing count re-arms
//! nothing. A running loop that is wanted and whose status shows a capture
//! error standing (`Status::capture_standing`), or whose camera has been
//! silent for long with none standing (`Status::capture_silent_run` at
//! [`pipeline::SILENT_RUN`], met as a standing timeout, which only the
//! user's retry fits), gets a retry that fits
//! that error as one call of [`Started::reopen`]
//! (the user's fits any error, a permission answer a permission error, a
//! camera that arrived a "not found" only): the turn compares the counts copied in its look with those the loop last
//! saw a reopen at (or was started at), calls once with the cause it picks,
//! and remembers those counts. A device or permission event that meets a
//! healthy loop is kept, so an event that arrives before its error reaches
//! the status still reopens once when the error stands; a user's press that
//! meets a healthy loop is used up, so a press made as the camera recovers
//! cannot reopen it at some later error. A loop the turn stops gets no
//! reopen, and the keeper never stops a loop for a capture error, except
//! for the camera choice below.
//!
//! The camera choice: [`Keeper::set_camera`] stores a [`CameraChoice`] and,
//! when it differs from the stored one, counts a user's retry in the same
//! critical section, so a failed start is re-armed as by the user's press.
//! Each start copies the choice in the critical section that copies the
//! settings and the retry counts, hands it to [`LoopSource::set_camera`],
//! then calls [`LoopSource::start_while`]; the loop, or the failed start's record,
//! remembers that copy. A running loop whose copy differs from the stored
//! choice and that stands on a capture error gets no reopen at all: while
//! the window is not shown nothing reaches it, and the counts it saw stay;
//! once the window is shown and the user's count grew since it last saw it,
//! the turn stops it (recording no failure) and starts a fresh loop on the
//! stored choice. So no event reopens the camera of an outdated choice, and
//! only the user, with the window on screen, replaces it. A healthy loop on
//! an outdated choice runs on while a reader may read it, so a pick never
//! takes a meeting's picture; once only the shown window keeps it, and the
//! reader count has been known to be zero on every turn for
//! [`Timing::outdated_replace_after`] (`OUTDATED_REPLACE_AFTER`, longer
//! than a reader's reconnect as far as it was measured), the turn stops
//! it (recording no failure) and starts a fresh loop on the stored choice,
//! so the preview shows the picked camera. The count is the source's own
//! where it answers one, else the loop's signals'; an unknown count, a
//! panic, a reader, a standing capture error, the window not shown, or the
//! choice no longer outdated on any turn ends the wait, which begins again
//! from the next turn that meets it all. It is the user's pick taking
//! effect late, so it stays under ADR-0013's "only a user's request opens
//! another camera". A loop on the stored choice is treated as before.
//! Listing the cameras ([`Keeper::list_cameras`]) runs on the keeper's
//! thread, never on a turn that starts a loop. With [`CameraChoice::Automatic`] and a source that
//! implements neither [`LoopSource::set_camera`] nor
//! [`LoopSource::cameras`], nothing differs from a keeper without a choice.
//!
//! Invariants:
//! - the window's calls ([`Keeper::alive`], [`Keeper::shown`], [`Keeper::not_shown`],
//!   [`Keeper::set_settings`], [`Keeper::retry`],
//!   [`Keeper::allow_reader_starts`], [`Keeper::set_locked`], [`Keeper::set_camera`],
//!   [`Keeper::list_cameras`], [`Keeper::cameras`], [`Keeper::view`],
//!   [`Keeper::take_preview`] and dropping the keeper) never wait behind a
//!   start, a stop or a join: the state's one lock is held only to copy or
//!   move small values, never across [`LoopSource::start_while`] (whose
//!   question takes it for one read per ask, from inside the start),
//!   [`LoopSource::left_behind`], [`LoopSource::set_camera`], [`LoopSource::cameras`],
//!   [`LoopSource::attach`], [`LoopSource::access`], [`Pipeline::stop`],
//!   the camera's `end` and its ending's `state`,
//!   a status read, a [`LoopSignals`] call, the call of [`Started::reopen`],
//!   the call of [`Started::reopening`], [`PreviewStop::stop`], or the drop
//!   of a reader or of the signals; a store into the running loop's
//!   settings ([`pipeline::SettingsHandle::set`], a copy under the loop's
//!   own short lock, which no thread holds while it takes this one) is
//!   made with it held, so stores from any thread keep their order;
//! - a start that failed is not tried again until the window's demand ended
//!   and returned, a reader's count went from a known zero to a known count
//!   above zero, or a retry that fits it was made (`may_start`); the keeper
//!   never retries on a timer or for a count that stands;
//! - no loop is started on an unknown reader count, and a loop that only a
//!   reader wants stops on the first turn the count has read unknown and no
//!   reader was known for [`Timing::reader_unknown_after`], or a known zero
//!   for [`Timing::reader_gone_after`] (with zero bounds, the first such
//!   turn);
//! - the policy of the last frame the transport accepted (handed to the
//!   driver, which a reader may still hold) stays known after its loop is
//!   gone, until a newer loop sends a frame ([`LoopView::published`]), so
//!   the window can keep saying that a bare "show as is" frame may be shown
//!   (ADR-0004); it is not proof that a reader exists;
//! - nothing here logs a pixel, a rect, a device id, a camera's name, a
//!   choice, a listing or a path.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use garim_capture::{Access, Device, DeviceId, EndState, Ending, Ends, Haste, How};
use garim_core::{CaptureErrorKind, PolicyOutput, Recovery, Stage, StageError};
use garim_vcam::{ReaderCount, SessionState};

use crate::pipeline::{
    self, InferenceState, Pipeline, PreviewReader, PreviewStop, SILENT_RUN, Status, StatusHandle,
};

/// How long one full (drawn) user interface pass keeps the window counting
/// as shown, with no stall bound; under one, how long passes with none
/// drawn may span before the window is released (see the module doc).
/// Equal to `view_model::STALE_AFTER` (one second), the same "silence means
/// gone" bound.
pub const PASS_LEASE: Duration = Duration::from_secs(1);

/// How often the keeper thread looks when nothing wakes it: eframe's own
/// interval for running a window that is not visible
/// (`INVISIBLE_WINDOW_REPAINT_INTERVAL`, eframe 0.37 `src/native/run.rs`).
pub const TICK: Duration = Duration::from_millis(100);

/// The error for a keeper thread that cannot be spawned, a loop that ended
/// without saying why, and a start that panicked.
const KEEPER_FATAL: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};

/// How long a loop whose detector was given up may run on, from the turn
/// that first saw it, while no reader has taken the neutral frame. Reused
/// by analogy, not a new threshold: `pipeline::HOLD_BOUND` limits how old
/// a frame sent late or again may be, after which the output loop has sent
/// the neutral frame or nothing; here it bounds the wait for a neutral
/// frame to be taken.
const GONE_STOP_AFTER: Duration = pipeline::HOLD_BOUND;

/// How long a loop started or kept for a reader may feed Garim Camera
/// nothing before it is released: from the start's return, or from the
/// first turn that found it not feeding after it fed. A STAND-IN: the one
/// figure in the repository for "a host has started and has not fed yet"
/// is the Windows filter's start-up allowance (`kStartAllowanceMs`,
/// `platform/windows/src/frame_source.h`), which is not measured and
/// covers a host's whole start-up, so it bounds what is bounded here from
/// above. ADR-0012 rule 1 sets that allowance from the start-up time phase
/// 2 measures; this value follows it.
pub const START_ALLOWANCE: Duration = Duration::from_secs(10);

/// The least time between the beginnings of two starts made while the
/// window is not shown for a new demand: ADR-0021's filter starts the host
/// at most once in ten seconds, after launchd's `ThrottleInterval`. A
/// start a retry cause re-armed, and a start for the shown window, are not
/// held by it.
pub const READER_START_SPACING: Duration = Duration::from_secs(10);

/// The error a loop released for feeding Garim Camera nothing is recorded
/// with: the transport's own "not feeding" error is of this stage and
/// recovery (`garim-vcam`'s macOS transport).
const NOT_FED: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Restart,
};

/// How long a healthy loop on an outdated camera choice that only the shown
/// window keeps waits, with a known count of no reader on every turn,
/// before the keeper replaces it by a loop on the stored choice (the module
/// doc's paragraph on the camera choice).
///
/// Waiting costs only that the user's own preview shows the old camera that
/// much longer: the window keeps the camera on anyway. Acting too early
/// costs a meeting its picture: a reader that reconnects would meet a start
/// in progress, or no picture at all if the stored camera is absent.
/// (Chrome on macOS, one scripted run: the count reads zero for as long as
/// the page keeps its camera off, plus under 0.1 s; 80 to 86 ms for an
/// immediate reopen. On Windows, by the reader watch's code and not
/// measured: about one scan, about a second. Native apps were not
/// measured.) So the bound exceeds every zero seen or read from the code
/// by a wide margin. Precedents for "a short absence is a blip; act
/// once it lasted": WirePlumber's and PulseAudio's suspend-on-idle (5 s),
/// USB autosuspend (2 s).
///
/// Accepted for now on 2026-12-03; the maintainer confirms.
pub(crate) const OUTDATED_REPLACE_AFTER: Duration = Duration::from_secs(5);

/// The keeper's durations, its clock and its gate of settings. [`Keeper::spawn`]
/// uses the default; the app sets [`Timing::stall_bound`],
/// [`Timing::reader_gone_after`], [`Timing::reader_unknown_after`] and
/// [`Timing::needs_shown`] from `platform`, and tests set the rest.
#[doc(hidden)]
#[derive(Clone)]
pub struct Timing {
    /// [`START_ALLOWANCE`] by default.
    pub start_allowance: Duration,
    /// [`READER_START_SPACING`] by default.
    pub reader_start_spacing: Duration,
    /// How long after a pass the window counts as shown; [`PASS_LEASE`] by
    /// default. A test whose passes may come more than that apart in wall
    /// time (a loaded machine) gives a long one; a test of the lapse itself
    /// keeps the default and dates its passes.
    pub pass_lease: Duration,
    /// How long after its last drawn pass a window can count as shown at
    /// most, while its interface thread is stalled (makes no pass of any
    /// kind, [`Keeper::alive`]) or makes passes a lease or more apart that
    /// draw nothing; `None` by default: the lease alone decides. A bound shorter than
    /// `pass_lease` is taken as `pass_lease`. The app sets it from
    /// `platform::stall_bound` (Windows only).
    pub stall_bound: Option<Duration>,
    /// How long a healthy loop on an outdated camera choice that only the
    /// shown window keeps must have had a known count of no reader, on
    /// every turn, before it is replaced by a loop on the stored choice
    /// (see the module doc); `OUTDATED_REPLACE_AFTER` by default. Zero
    /// replaces it on the first turn that meets the conditions.
    pub outdated_replace_after: Duration,
    /// How long a loop a reader was keeping runs on, with the window not
    /// shown, while the count reads a known zero: it is stopped on the first
    /// such turn at least this long after the last turn a reader was known
    /// (see the module doc, the reader's wait). Zero by default: stopped on
    /// the first such turn. The app sets it from
    /// `platform::reader_gone_after`.
    pub reader_gone_after: Duration,
    /// The same for a count that reads unknown (the source's, or the loop's
    /// signals' where the source answers none, a panic included). Zero by
    /// default. The app sets it from `platform::reader_unknown_after`.
    pub reader_unknown_after: Duration,
    /// Which settings that send a bare face a running loop holds only while
    /// the window counts as shown and the tray's icon is there
    /// ([`NeedsShown`], [`Keeper::set_tray_present`]); both off
    /// by default, so every loop holds the user's settings. The app sets it
    /// from `platform::needs_shown`.
    pub needs_shown: NeedsShown,
    /// The one place the keeper takes its time from; `Instant::now` outside
    /// tests. The pure rules (`feed`, `reader_start_due`, `may_start`,
    /// `new_reader_demand`) take time or durations as arguments and read no
    /// clock. A test passes a clock that only it moves (a fixed instant plus
    /// an offset, or an instant it sets), so it can show which instant the
    /// keeper stores (a start's beginning for the spacing; the return of
    /// `start` for the allowance; the first turn that found a loop not
    /// feeding) without sleeping. A test that moves this
    /// clock forward must not also rely on the real pass lease: a pass's
    /// time comes from the window ([`Keeper::shown`]), not from here, so an
    /// offset larger than the keeper's lease ([`Timing::pass_lease`],
    /// [`PASS_LEASE`] by default) makes a pass dated by the real clock lapse
    /// at once.
    pub now: Arc<dyn Fn() -> Instant + Send + Sync>,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            start_allowance: START_ALLOWANCE,
            reader_start_spacing: READER_START_SPACING,
            pass_lease: PASS_LEASE,
            stall_bound: None,
            outdated_replace_after: OUTDATED_REPLACE_AFTER,
            reader_gone_after: Duration::ZERO,
            reader_unknown_after: Duration::ZERO,
            needs_shown: NeedsShown::default(),
            now: Arc::new(Instant::now),
        }
    }
}

impl std::fmt::Debug for Timing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Timing")
            .field("start_allowance", &self.start_allowance)
            .field("reader_start_spacing", &self.reader_start_spacing)
            .field("pass_lease", &self.pass_lease)
            .field("stall_bound", &self.stall_bound)
            .field("outdated_replace_after", &self.outdated_replace_after)
            .field("reader_gone_after", &self.reader_gone_after)
            .field("reader_unknown_after", &self.reader_unknown_after)
            .field("needs_shown", &self.needs_shown)
            .finish_non_exhaustive()
    }
}

/// Which camera a start opens.
#[derive(Clone, PartialEq, Eq)]
pub enum CameraChoice {
    /// What the backend opens by default.
    Automatic,
    /// One camera: the id a listing gave and the name it had then.
    Chosen {
        /// How the source opens it.
        id: DeviceId,
        /// The name it was listed with: [`CameraEntry::name`], exactly as
        /// listed (possibly empty), which the source compares exactly with
        /// the listing at each start. Never a label (cut, numbered, or the
        /// window's word for a camera with no name): a choice built from one
        /// would never be found for a long name, the second of two equal
        /// names or a camera whose name is empty.
        name: String,
    },
}

/// Prints `Chosen(..)` for a chosen camera: never its id or its name.
impl std::fmt::Debug for CameraChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CameraChoice::Automatic => f.write_str("Automatic"),
            CameraChoice::Chosen { .. } => f.write_str("Chosen(..)"),
        }
    }
}

/// What a source lists: the cameras, and which of them a default start
/// would open when it could tell. No `Debug`: it holds ids and names.
pub struct Listing {
    /// The cameras, in the order the system gave them.
    pub entries: Vec<Device>,
    /// The id of the camera a start with [`CameraChoice::Automatic`] would
    /// open; `None` when the source cannot tell.
    pub default: Option<DeviceId>,
}

/// One camera of the list. No `Debug`: it holds an id and a name.
#[derive(Clone, PartialEq, Eq)]
pub struct CameraEntry {
    /// How the source opens it.
    pub id: DeviceId,
    /// The name exactly as the system listed it (possibly empty). The
    /// window's label for it is made from it by `view_model::camera_items`.
    pub name: String,
}

/// The list as last made ([`Keeper::cameras`]). No `Debug`.
pub struct CameraList {
    /// The cameras, in the listing's order.
    pub entries: Box<[CameraEntry]>,
    /// The index of the entry a default start would open, if known and
    /// listed.
    pub default: Option<usize>,
}

/// The list from a source's listing: every device in order with its id and
/// its name as listed, and the index of the entry the default resolves to
/// where its id is listed. Labels are the window's
/// (`view_model::camera_items`).
pub(crate) fn camera_list(listing: Listing) -> CameraList {
    let default = listing
        .default
        .and_then(|id| listing.entries.iter().position(|device| device.id == id));
    let entries = listing
        .entries
        .into_iter()
        .map(|device| CameraEntry {
            id: device.id,
            name: device.name,
        })
        .collect();
    CameraList { entries, default }
}

/// Where a frame loop comes from.
///
/// A transport is made by `make_camera` on the loop's output thread
/// (`VirtualCamera` has no `Send` bound), so its `Signals` exist only after
/// [`Pipeline::start`] returned. An implementation hands them out of
/// `make_camera` through a shared slot (for example an
/// `Arc<OnceLock<Signals>>`) and, until the slot is set, its
/// [`LoopSignals`] answer `ReaderCount::Unknown`,
/// `SessionState::NotStarted` and `keeps_loop() == false`. With no loop there are no signals at all.
pub trait LoopSource: Send {
    /// Opens the camera and starts a loop with the preview on. May block (a
    /// permission prompt); the keeper calls it on its own thread only. An
    /// `Err` is reported in [`LoopView::start_error`]; a panic is caught and
    /// reported as stage `Output`, `Fatal`. An error of stage `Detect` is
    /// returned only before any camera is opened: the window says "the
    /// camera was not turned on" from it.
    ///
    /// On `Err`, and when it unwinds, it has closed anything it opened:
    /// holding the camera in a local until it is moved into
    /// [`Started::camera`] gives that for free. A start that may wait
    /// without bound must not hold the camera open while it waits (a
    /// permission prompt is the system's, before the device opens).
    ///
    /// It returns promptly once [`Pipeline::start`] has returned: the loop
    /// already sends frames under the settings read before the start, and
    /// newer settings reach it only when `start` returns.
    fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError>;

    /// As [`LoopSource::start`], for a start the caller may stop wanting.
    /// A source that can leave a start asks `wanted` at its steps and gives
    /// the start up when the answer is no: an `Err` then, of no particular
    /// kind (the caller that made `wanted` knows it said no), with whatever
    /// it opened closed as `start`'s contract says. `wanted` is asked on the
    /// calling thread only. A source
    /// that wraps another hands `wanted` on to the inner source's
    /// `start_while`, or the question is lost. The default asks nothing and
    /// runs `start`: a start that cannot be left once begun.
    fn start_while(
        &mut self,
        settings: pipeline::Settings,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Started, StageError> {
        let _ = wanted;
        self.start(settings)
    }

    /// The end of every capture process this source's starts left behind
    /// that has not exited, watched as a stopped camera's [`Ending`] is.
    /// To be asked only after a start that did not give the caller a loop
    /// (an `Err` or a panic), when no camera of this source is alive.
    /// `None` when there is none; always, by default (a source whose
    /// cameras open in this process). It must not block. A source that
    /// wraps another hands this on, or a leftover is not awaited.
    fn left_behind(&mut self, now: Instant) -> Option<Box<dyn Ending>> {
        let _ = now;
        None
    }

    /// Hands the source the handle its callbacks (the system's answer to a
    /// camera-access question, a camera that arrived) wake the keeper with.
    /// Called once, on the keeper's thread, before the first start; a panic
    /// is caught and logged. The default does nothing.
    ///
    /// Contract, so that a failed start cannot by itself cause the event
    /// that re-arms it:
    /// - `retry(Permission)` only when the system's answer changed (a
    ///   question that was pending got its answer); never for the answer to
    ///   a request made while the answer was already decided, and never
    ///   from inside [`LoopSource::start`] for a state `start` itself
    ///   reports;
    /// - `retry(Device)` for a camera the source's camera system reports as
    ///   arrived; a system may also report one that was already present, at
    ///   most once per camera for as long as the source listens (from
    ///   `attach`), and never because of a call of `start`.
    ///
    /// The worst case of a source that keeps it: its device events re-arm
    /// a failed "not found" or "no camera" start at most once per camera
    /// present when it began listening, besides once per arrival (a camera
    /// that leaves and returns is two); the same reported camera also
    /// becomes one reopen of a running loop standing on "not found" or "no
    /// camera". A device event re-arms only a start that failed "not found"
    /// or "no camera", never one that failed for another reason. Repeating
    /// `retry(Device)` for the same camera breaks the contract.
    ///
    /// The worst case of a source that breaks it: no camera opens (a device
    /// event re-arms only a start that failed "not found" or "no camera", a
    /// permission answer only one that failed for permission, "not found"
    /// or "no camera": starts that opened none), but the starts run
    /// back to back, as fast as one start runs, not at the keeper's tick;
    /// each costs a detector build, an access question, a device listing
    /// and one warning line in the log. And while a capture error stands on
    /// a wanted loop, each retry that fits it becomes one call of
    /// [`Started::reopen`]: a source that repeats `retry(Device)` while a
    /// loop stands on "not found" (or `retry(Permission)` while one stands
    /// on a permission error) gets a reopen per turn, so the reopen side
    /// must take repeated calls as one request in flight.
    fn attach(&mut self, _retry: RetryHandle) {}

    /// What the source knows of camera access as its last start left it;
    /// `None` before any start asked, and from a source that cannot tell
    /// (the default). The keeper calls it on its own thread each time
    /// [`LoopSource::start`] returns, `Ok`, `Err` or by a panic, with no
    /// lock held, and copies the answer into [`LoopView::access`]; a panic
    /// is caught and logged, and the view then gets `None`, as from a
    /// source that cannot tell, so a permission error reads as refused.
    ///
    /// Contract: it never asks the user, never blocks, and is cheap: it
    /// reads what the last start learned.
    fn access(&self) -> Option<Access> {
        None
    }

    /// The count of applications reading Garim Camera, from the one watch
    /// of this process, readable with or without a loop; `None` when this
    /// source lets no reader start a loop (no watch, or a system where that
    /// is not turned on). Called once per turn on the keeper's thread with
    /// no lock held; it must not block. A panic is caught and logged once;
    /// once the source has answered `Some`, it reads as
    /// `Some(ReaderCount::Unknown)`; before that, as `None`, so a source
    /// that never answered stays off the reader's path. The default is
    /// `None`. Two separate conditions stand before a reader's start, and
    /// neither stands in for the other: the real source lets a count that
    /// asks for a loop through only once camera access is known to be
    /// granted (its one stated exception is in `crate::source::Source`'s
    /// `readers`), and the app allows a reader's start only while its tray
    /// icon is present ([`Keeper::allow_reader_starts`]).
    fn readers(&self) -> Option<ReaderCount> {
        None
    }

    /// The camera the next [`LoopSource::start`] is to open. Called on the
    /// keeper's thread just before each `start`, with the choice the keeper
    /// copied for that start; a panic is caught and read as `start`
    /// panicking. The default does nothing (a source that opens what it
    /// opens).
    fn set_camera(&mut self, _camera: &CameraChoice) {}

    /// The cameras a start could open, or `None` when this source lists
    /// none (it cannot, access is not granted, or the listing failed).
    /// Called on the keeper's thread, with no lock held, only when a list
    /// was asked for ([`Keeper::list_cameras`]); it may take as long as a
    /// start. A panic is caught and reads as `None`. The default is `None`.
    fn cameras(&self) -> Option<Listing> {
        None
    }
}

/// Why a failed start, or a running camera standing on a capture error, may
/// now work.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RetryCause {
    /// The system's answer to the camera-access question changed.
    Permission,
    /// A camera arrived.
    Device,
    /// The user asked to try again.
    User,
}

/// Wakes the keeper for a retry from a callback of the source's (see
/// [`LoopSource::attach`] for when each cause may be used). It holds the
/// keeper's shared state, not the keeper: a retry after the keeper was
/// dropped counts and wakes nobody, and does nothing else.
#[derive(Clone)]
pub struct RetryHandle {
    shared: Arc<Shared>,
}

impl RetryHandle {
    /// As [`Keeper::retry`].
    pub fn retry(&self, cause: RetryCause) {
        self.shared.retry(cause);
    }
}

impl std::fmt::Debug for RetryHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RetryHandle").finish_non_exhaustive()
    }
}

/// Sets the keeper's lock state from another owner (the platform's lock
/// watch) without keeping the keeper alive, as [`RetryHandle`] does for
/// retries: it holds the keeper's shared state, not the keeper, so
/// dropping the keeper still stops its thread, after which a call here
/// changes nothing that anyone reads. A watch whose look has not returned
/// at quit keeps that shared state in memory until the look returns; the
/// camera is not in it.
#[derive(Clone)]
pub struct LockHandle {
    shared: Arc<Shared>,
}

impl LockHandle {
    /// As [`Keeper::set_locked`].
    pub fn set_locked(&self, locked: bool) {
        self.shared.set_locked(locked);
    }
}

impl std::fmt::Debug for LockHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LockHandle").finish_non_exhaustive()
    }
}

/// A loop a [`LoopSource`] started.
pub struct Started {
    /// Whatever keeps the physical camera open. The keeper's stop ENDS it
    /// ([`Ends::end`], ADR-0032) and watches the ending until it says the
    /// close has returned; it does not drop it. The source moves its
    /// `Capture::Camera` here and keeps no other handle on it; the keeper
    /// cannot check that, so a source's own tests assert the close.
    /// Declared first because fields drop in declaration order and
    /// `Pipeline`'s drop joins its threads: a plain drop of a `Started`
    /// (still safe, the capture trait's contract) closes the camera at once.
    /// Such a drop has no stop flag before the close, so the loop may read
    /// the closed feed as a capture error; the keeper's own stop asks the
    /// loop to stop first, and the keeper drops a loop plainly only on an
    /// unwind.
    pub camera: Box<dyn Ends>,
    /// The running loop, started with the preview on.
    pub pipeline: Pipeline,
    /// What the loop's transport reports.
    pub signals: Arc<dyn LoopSignals>,
    /// Asks the capture side to reopen the camera inside the running loop,
    /// for a retry that reaches the loop while its status shows a capture
    /// error standing (`Status::capture_standing`). Called on the keeper's
    /// thread, with the keeper's lock released, while the camera is open;
    /// dropped after the camera is closed.
    ///
    /// Contract: it only queues the request with something that cannot
    /// wait (an atomic, a `try_send`, a send on an unbounded channel) and
    /// returns; it looks nothing up and opens nothing. It may be called
    /// again, once per turn, while an earlier request is still in flight
    /// (see [`LoopSource::attach`]'s worst case): the reopen side takes
    /// repeated calls as that one request. The keeper's turns
    /// wait for it, so a call that blocks stalls every start and stop. A
    /// panic is caught and logged once per loop. `None` from a source that
    /// cannot reopen: a retry then does not reach the running loop.
    pub reopen: Option<Box<dyn FnMut(RetryCause) + Send>>,
    /// Whether a reopen asked through [`Started::reopen`] is still
    /// unanswered: true from the request until the stream answers (a frame
    /// handed over, an error), and withdrawn at once when the request was
    /// unneeded; true without a bound while a reopen is queued or running
    /// (a start on a camera another program holds takes as long as the
    /// system takes); false within the source's warm-up bound once a
    /// session has begun; false once the camera is closed.
    ///
    /// Contract: it never blocks (it reads values the source keeps), and it
    /// may be called from the window's thread as well as the keeper's, with
    /// the keeper's lock released. It is cheap to drop: the window's thread
    /// may drop the last reference. A panic reads as false and is logged
    /// once per loop. `None` exactly when `reopen` is `None`; a source that
    /// gives a reopen and no `reopening` reads as false, and one given
    /// without a reopen is ignored. Read by [`Keeper::view`] into
    /// [`LoopView::reopening`].
    pub reopening: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
}

/// What the running loop's transport reports. None of the three blocks, and
/// an implementation is cheap to drop: the window's thread may drop the last
/// reference.
pub trait LoopSignals: Send + Sync {
    /// How many programs read Garim Camera, for the window's warnings.
    fn readers(&self) -> ReaderCount;
    /// Whether this host's frames are the ones Garim Camera shows.
    fn session(&self) -> SessionState;
    /// Whether a reader needs this loop to keep running while the window is
    /// not shown. Asked only of a loop whose source answers `None` to
    /// [`LoopSource::readers`]; where the source answers the count, the
    /// keeper decides from that count and the loop's session instead. The
    /// real source answers false on an unknown count.
    fn keeps_loop(&self) -> bool;
}

/// Where the keeper is with the loop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// No loop.
    Idle,
    /// A start is running ([`LoopSource::start_while`]).
    Starting,
    /// A loop runs.
    Running,
    /// A loop is being stopped and joined, or a stop's camera, or a capture
    /// process a start that gave no loop left behind, has not ended: an end
    /// is pending exactly while the phase is this, and no loop starts.
    Stopping,
}

/// Whether a stop still waits for its camera to be ended, or a start that
/// gave no loop for the capture process it left behind
/// ([`LoopSource::left_behind`]), as the keeper's thread last read that
/// ending ([`garim_capture::Ending::state`]): published at the stop, in
/// the announcement of such a start's outcome, and at each poll of the
/// ending, never computed from a clock by the keeper itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CameraEnd {
    /// No end is awaited: no loop, a loop that runs or starts, a stop
    /// whose camera has ended (it may still be joining its threads), or a
    /// start that left nothing behind that had not exited.
    NotAwaited,
    /// A stop, or what a start left behind, is under way and the backend
    /// says the close is still going on (`EndState::Ending`).
    Awaited,
    /// A stop, or what a start left behind, is under way and the backend
    /// says the close has not returned ([`garim_capture::END_FINAL_BOUND`]
    /// has passed, or it knows the end will not come: `EndState::NotEnded`).
    /// It can still become `NotAwaited` when the close returns after all.
    Overdue,
}

/// What the window needs for one pass, read by [`Keeper::view`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LoopView {
    /// Where the keeper is.
    pub phase: Phase,
    /// One more for every loop started; 0 before the first.
    pub generation: u64,
    /// The status of the current or the stopping loop, read now; `None`
    /// with no loop.
    pub status: Option<Status>,
    /// How many applications read Garim Camera. From a source that answers
    /// [`LoopSource::readers`]: the keeper's copy of that count, with or
    /// without a loop, as of its last turn; while a loop runs, `Known(0)`
    /// when its session is `DriverAbsent` and `Unknown` while it is
    /// `NotFeeding` or `NotStarted`. Otherwise the loop's own count
    /// ([`LoopSignals::readers`]), `Unknown` without a loop.
    pub readers: ReaderCount,
    /// The loop's session state; `Unknown` without a loop.
    pub session: SessionState,
    /// The policy of the last frame the transport accepted
    /// (`SendOutcome::Sent`, handed to the driver), of this loop or an
    /// earlier one: what a reader may hold. Not proof that a reader exists.
    /// `None` before any frame was accepted.
    pub published: Option<PolicyOutput>,
    /// Why the last start failed or the last loop ended by itself; cleared
    /// when a start begins.
    pub start_error: Option<StartError>,
    /// The running loop can be asked to reopen its camera (its source gave
    /// [`Started::reopen`]); false with no loop and from the moment a loop
    /// is stopping. A retry button on a standing capture error relies on
    /// the source's side of it: a source that gives a reopen must not leave
    /// a capture error standing while it delivers frames, or a retry on that
    /// state would do nothing.
    pub can_reopen: bool,
    /// A reopen the keeper asked for is still unanswered
    /// ([`Started::reopening`], read now); false with no loop and from the
    /// moment a loop is stopping.
    pub reopening: bool,
    /// What the source said about camera access when its last start
    /// returned ([`LoopSource::access`]), written in the same critical
    /// section as that start's outcome, so no view pairs a start's outcome
    /// with another start's access. `None` before any start, from a source
    /// that cannot tell, and after a start whose read panicked (the safe
    /// side: a permission error then reads as refused, never as asking).
    /// It is not read between starts (the system's answer raises a retry,
    /// whose start reads it again), and a stop or a loop that ended by
    /// itself keeps it.
    pub access: Option<Access>,
    /// The loop that runs, or the failed start that stands, was started on
    /// a [`CameraChoice::Chosen`] camera that is still the stored choice.
    /// False for [`CameraChoice::Automatic`], with no loop and no failed
    /// start, for a loop that ended by itself or was released, and while a
    /// start runs.
    pub camera_chosen: bool,
    /// The loop that runs, or the failed start that stands, was started on
    /// a choice that is no longer the stored one (either way between
    /// [`CameraChoice::Automatic`] and a chosen camera, or from one chosen
    /// camera to another). False with no loop and no failed start, for a
    /// loop that ended by itself or was released, and while a start runs.
    /// Read under the same lock as `camera_chosen`.
    pub camera_outdated: bool,
    /// One more for every list of cameras made ([`Keeper::list_cameras`]),
    /// whatever it held; 0 before the first.
    pub cameras_listed: u64,
    /// A loop runs, the window does not count as shown, `readers` is not
    /// known above zero, and a reader was known for this loop less than the
    /// bound for what `readers` reads ([`Timing::reader_gone_after`] for a
    /// known zero, [`Timing::reader_unknown_after`] for unknown) before
    /// the keeper's clock now: the loop is kept for the reader's wait, and
    /// still sends what it sent while the reader was there. Computed here
    /// from the stamp the keeper's turns write, by the rule its turns use,
    /// so it holds from the first view whose `readers` stopped saying a
    /// reader; false with zero bounds. At the end it ends when the bound
    /// passes, and the turn that stops the loop comes up to a [`TICK`]
    /// later. A second, separate limit: on a source that answers the count,
    /// `readers` is the window's copy where the turn reads the source's
    /// own count, so the two can apply different bounds for the whole
    /// wait. A raw unknown count with the driver absent reads as a known
    /// zero in the copy: the view applies the zero's bound while the turn
    /// waits the unknown's. A raw zero while the loop feeds nothing reads
    /// as unknown: the view applies the unknown's bound while the turn
    /// stops at the zero's. No row is wrong then: the rows for a missing
    /// Garim Camera and for a loop that feeds nothing sit above every rule
    /// that reads this fact except the bare-face rule, and that one errs to
    /// the safe side (with the driver absent no frame reaches a reader; a
    /// loop that feeds nothing keeps the warning for the longer bound).
    pub reader_lately: bool,
    /// Which of the user's settings the loop holds in replaced form.
    pub replaced: Replaced,
    /// Whether the stop under way still waits for its camera to be ended,
    /// or a start that gave no loop for what it left behind, as the
    /// keeper's thread last published it; while an end is pending the
    /// phase is [`Phase::Stopping`].
    pub camera_end: CameraEnd,
}

/// Which of the user's settings the loop holds in replaced form
/// ([`effective`]), compared field by field with the user's settings: for
/// a loop that runs or is being stopped, what it was handed; for a loop
/// being started, what it will be handed when the start returns. Both
/// false with no loop and on a system with no switch ([`NeedsShown`]). It
/// says what the loop holds, not what a reader was last sent: frames made
/// under the earlier settings can still be in flight.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Replaced {
    /// The user's covering off is replaced: the loop covers.
    pub covering_off: bool,
    /// The user's show-as-is is replaced: the loop was handed another
    /// face-lost setting than the user's (the strong blur).
    pub show_as_is: bool,
}

/// Why no loop runs after the last try: a start that failed, or a loop
/// that ended by itself. Copied from the keeper's one record of it in the
/// same critical section that writes that record, so the error and the
/// flag never disagree.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct StartError {
    /// The error the start returned, or the one the loop ended with.
    pub error: StageError,
    /// A loop that ended by itself, or one the keeper released because it
    /// fed Garim Camera nothing, so its camera had been opened; `false` for
    /// a start that failed, which may have opened no camera at all.
    pub ended_by_itself: bool,
}

/// The window's handle on the keeper thread. Owned by the window on the
/// user interface thread; dropping it never waits (the thread's join
/// handle, kept for [`Keeper::quit_and_wait`], is dropped unjoined).
pub struct Keeper {
    shared: Arc<Shared>,
    /// Taken and joined by [`Keeper::quit_and_wait`] once the thread ended.
    thread: Mutex<Option<JoinHandle<()>>>,
}

/// What [`Keeper::quit_and_wait`] found at its return.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum QuitOutcome {
    /// The keeper thread ended: a running loop was stopped (its camera
    /// ENDED, as its backend's ending said, and its pipeline joined or left
    /// after its own bound), an end still pending from an earlier stop
    /// ended too, and the source was dropped.
    Stopped,
    /// The bound ran out with the thread still inside a start or a stop, or
    /// waiting for a camera's end that has not come; it goes on alone, and
    /// the process may end with it (the driver's "not running" picture
    /// covers that, ADR-0012 rule 1).
    StillStopping,
}

/// Marks the keeper thread's end when dropped. Made in the thread's closure
/// before `run` is called, so it drops after `run` and the source it owns
/// have dropped, also when `run` unwinds.
struct ThreadEnd(Arc<Shared>);

impl Drop for ThreadEnd {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.thread_ended = true;
        self.0.announce(state);
    }
}

struct Shared {
    state: Mutex<State>,
    /// How long after a pass the window counts as shown ([`Timing::pass_lease`]);
    /// fixed for the keeper's life.
    pass_lease: Duration,
    /// [`Timing::stall_bound`], at least `pass_lease`; fixed for the
    /// keeper's life.
    stall_bound: Option<Duration>,
    /// [`Timing::needs_shown`]; fixed for the keeper's life.
    needs_shown: NeedsShown,
    /// [`Timing::now`], for [`Keeper::view`]'s reading of the reader's
    /// wait, and for the calls that hand a loop its settings: they read
    /// the keeper's clock, never the system's.
    now: Arc<dyn Fn() -> Instant + Send + Sync>,
    /// [`Timing::reader_gone_after`] and [`Timing::reader_unknown_after`];
    /// fixed for the keeper's life.
    reader_waits: ReaderWaits,
    /// Wakes the keeper thread, and whoever waits for its turns.
    changed: Condvar,
    /// Whether a panic of the current loop's signals was logged, so a
    /// signals object that panics on every call logs once per loop.
    signals_panic_logged: AtomicBool,
    /// The same for the current loop's `reopen`.
    reopen_panic_logged: AtomicBool,
    /// The same for the current loop's `reopening`.
    reopening_panic_logged: AtomicBool,
    /// Whether a panic of the source's `readers` was logged: once for the
    /// keeper's life, since the source outlives every loop.
    readers_panic_logged: AtomicBool,
    /// Called after every write of the phase, with no lock of the keeper
    /// held ([`Keeper::set_wake`]); `None` until set.
    wake: Mutex<Option<Wake>>,
}

/// The window's wake: it only asks for a repaint.
type Wake = Arc<dyn Fn() + Send + Sync>;

/// A loop's [`Started::reopening`].
type Reopening = Arc<dyn Fn() -> bool + Send + Sync>;

struct State {
    phase: Phase,
    generation: u64,
    /// Of the current or the stopping loop.
    status: Option<StatusHandle>,
    /// Until the window takes it.
    reader: Option<PreviewReader>,
    stopper: Option<PreviewStop>,
    signals: Option<Arc<dyn LoopSignals>>,
    /// Of the running loop; both taken when it begins to stop.
    reopening: Option<Reopening>,
    can_reopen: bool,
    /// The window's passes: written by `shown`, `alive` and `not_shown`.
    passes: Passes,
    /// One more whenever the window stops counting as shown, and on every
    /// `not_shown` while `source_answers` is false; on a source that
    /// answers the count, also when the window starts to count as shown
    /// and for each new reader demand, except while a loop that ended by
    /// itself stands (see `reader_demand`).
    demand_epoch: u64,
    /// The source has answered `Some` to [`LoopSource::readers`] at least
    /// once; written by the keeper's thread on that first answer and never
    /// reset: a source that answered once is a source with reader demand
    /// for the life of the process (`Keeper::not_shown`).
    source_answers: bool,
    /// [`Keeper::allow_reader_starts`]; false until the app allows it.
    reader_starts_allowed: bool,
    /// [`Keeper::set_locked`]; false until a watcher says otherwise.
    locked: bool,
    /// [`Keeper::set_tray_present`]; false until the window says the
    /// tray's icon is there, so a loop started before that is given the
    /// replaced settings under the system's switches.
    tray_present: bool,
    failed: Option<Failed>,
    retries: Retries,
    /// The user's settings, as the window last set them.
    settings: pipeline::Settings,
    /// What the running loop holds: the settings ([`effective`]) last
    /// stored into it through `loop_settings`, or given to the start that
    /// made it. Written only by `hand`, together with a store, and by
    /// `start`, with the value it gives the source; meaningless while
    /// `loop_settings` is `None`.
    handed: Option<pipeline::Settings>,
    /// The running loop's settings ([`Pipeline::settings_handle`]): set
    /// right after a start returned a loop, cleared in `stop`'s last
    /// critical section; `None` with no loop and while a start runs.
    loop_settings: Option<pipeline::SettingsHandle>,
    last_published: Option<PolicyOutput>,
    start_error: Option<StartError>,
    /// The count the source's `readers` last answered, as the view shows
    /// it (`copy_readers`); `None` on a source that answers `None`, whose
    /// view asks the loop's signals.
    readers_copy: Option<ReaderCount>,
    /// The keeper's clock at the turn that wrote `readers_copy`, written
    /// with it in one critical section (`copy_readers`).
    readers_copy_at: Option<Instant>,
    /// The keeper's clock at the last turn on which a reader was known to
    /// keep the running loop, or at the return of a start made for a
    /// reader; `None` with no loop and for a loop no reader was known for.
    /// Written by the keeper's thread only: on such a turn, in `publish`,
    /// and cleared in `stop`'s first critical section, so it never outlives
    /// its loop. The turn and [`Keeper::view`] read the reader's wait from
    /// it (`waits_for_a_reader`).
    reader_last_known: Option<Instant>,
    /// Written only inside `write_failure` (from `failed` and
    /// `not_started`), `not_started` and `publish`, in the critical section
    /// that publishes a start's outcome, so a view never pairs one start's
    /// outcome with another's access. Kept that way by this rule rather than
    /// by a test: no test can observe a split between two adjacent critical
    /// sections.
    access: Option<Access>,
    /// The stored choice ([`Keeper::set_camera`]); copied by each start.
    camera: CameraChoice,
    /// The choice the running loop, or the failed start that stands, was
    /// started on; `None` while a start runs, with no loop, and for a loop
    /// that ended by itself or was released. Written with the outcome it
    /// belongs to: kept here beside `failed`, which is `Copy`.
    started_on: Option<CameraChoice>,
    /// A list was asked for and no listing has begun since.
    list_asked: bool,
    /// A list was asked for at least once: an arrival then lists again.
    list_ever_asked: bool,
    /// The device-arrival count copied by the turn that made the last list.
    listed_at_device: u64,
    /// The last list made; `None` before, and when the source listed none.
    cameras: Option<Arc<CameraList>>,
    /// Lists made.
    cameras_listed: u64,
    /// What the keeper's thread last published of the pending end: a stop's
    /// camera (`Awaited` in `stop`'s first critical section with
    /// `Phase::Stopping`), or what a start that gave no loop left behind
    /// (its first poll, in the start's last critical section with the
    /// phase, `not_started`); then what each poll of the ending says
    /// (`camera_end_of`), written only when it differs (`publish_end`),
    /// except where the stop, the start or the settle writes it with the
    /// phase. [`Keeper::view`] copies it.
    camera_end: CameraEnd,
    quit: bool,
    /// The keeper thread has returned from `run` and dropped its source
    /// ([`ThreadEnd`]).
    thread_ended: bool,
    /// Something changed that the keeper thread should look at now.
    poked: bool,
    /// Turns the keeper thread finished.
    turns: u64,
    /// One more on every change a waiter may want to see.
    changes: u64,
}

/// Whether the window counts as shown at `now`: a pass happened at most
/// `lease` before, the keeper's lease ([`PASS_LEASE`] unless
/// [`Timing::pass_lease`] says otherwise). A `now` earlier than the pass
/// counts as shown.
pub fn window_shown(last_pass: Option<Instant>, now: Instant, lease: Duration) -> bool {
    last_pass.is_some_and(|pass| now.saturating_duration_since(pass) <= lease)
}

/// What the keeper remembers of the window's passes: the time of the last
/// drawn pass and of the last pass of any kind, since when passes have come
/// with none drawn, and whether the window was released by the stall rule
/// (only a drawn pass ends that). Dates are kept as the window gave them,
/// except that `last_any` only goes forward and a span never starts before
/// the last drawn pass.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Passes {
    /// Set by a drawn pass ([`Keeper::shown`]); cleared by
    /// [`Keeper::not_shown`]. The stall bound is measured from it.
    pub(crate) last_drawn: Option<Instant>,
    /// The latest pass of any kind, drawn or not: the gap since it tells a
    /// stall from passes that keep coming.
    pub(crate) last_any: Option<Instant>,
    /// The first of the passes since the last drawn one that came less than
    /// a lease apart; `None` after a drawn pass and after `not_shown`.
    pub(crate) alive_since: Option<Instant>,
    /// The stall rule released the window: passes with none drawn spanned a
    /// lease, or a pass came more than the stall bound after the last drawn
    /// one.
    pub(crate) released: bool,
}

impl Passes {
    /// A pass of the interface thread, drawn or not, began at `t`. Passes
    /// that come less than `lease` apart with none drawn release the window
    /// once they span `lease` (a gap of `lease` or more since the last pass
    /// of any kind starts the span again: the thread was stalled, not
    /// idle); a pass more than `bound` after the last drawn one releases it
    /// whatever came between. Never changes `last_drawn`.
    pub(crate) fn alive(self, t: Instant, lease: Duration, bound: Duration) -> Passes {
        let mut next = Passes {
            last_any: Some(later(self.last_any, t)),
            ..self
        };
        if self.released {
            return next;
        }
        let undrawn = self
            .last_drawn
            .map(|drawn| t.saturating_duration_since(drawn));
        if undrawn.is_some_and(|undrawn| undrawn > bound) {
            next.released = true;
            return next;
        }
        let gap = self.last_any.map(|last| t.saturating_duration_since(last));
        let span_start = later(self.last_drawn, t);
        let since = match self.alive_since {
            Some(since) if gap.is_none_or(|gap| gap < lease) => since,
            _ => span_start,
        };
        next.alive_since = Some(since);
        next.released = t.saturating_duration_since(since) >= lease;
        next
    }

    /// A drawn pass at `t`: the window is shown, whatever was released.
    pub(crate) fn drawn(self, t: Instant) -> Passes {
        Passes {
            last_drawn: Some(t),
            last_any: Some(later(self.last_any, t)),
            alive_since: None,
            released: false,
        }
    }

    /// The window knows it is not visible. `last_any` stays: it is only the
    /// time of the last pass.
    pub(crate) fn not_shown(self) -> Passes {
        Passes {
            last_drawn: None,
            alive_since: None,
            released: false,
            ..self
        }
    }
}

/// The later of `t` and `earlier`, `t` when there is none.
fn later(earlier: Option<Instant>, t: Instant) -> Instant {
    earlier.map_or(t, |earlier| earlier.max(t))
}

/// Whether the window counts as shown at `now` under a stall bound: a drawn
/// pass since the window was last not shown, at most `bound` before `now`,
/// and no release since it. Passes that draw nothing never extend it. A
/// `now` earlier than the drawn pass counts as zero elapsed.
pub(crate) fn window_shown_through_stalls(passes: Passes, now: Instant, bound: Duration) -> bool {
    !passes.released
        && passes
            .last_drawn
            .is_some_and(|drawn| now.saturating_duration_since(drawn) <= bound)
}

/// Whether the window counts as shown at `now`, by the keeper's rule: the
/// lease alone with no stall bound, the stall rule with one. The one place
/// that decides it, for [`Keeper::shown`] and for each turn's look.
fn shown_now(state: &State, shared: &Shared, now: Instant) -> bool {
    // Windows goes on drawing the window behind its lock screen.
    if state.locked {
        return false;
    }
    match shared.stall_bound {
        None => window_shown(state.passes.last_drawn, now, shared.pass_lease),
        Some(bound) => window_shown_through_stalls(state.passes, now, bound),
    }
}

/// Whether the user's settings may be in force: the window shown and the
/// tray's icon there. Only what a loop is handed reads the tray; whether
/// the window wants a loop is [`shown_now`]'s alone, so the window's own
/// loop runs on while the tray is lost.
fn settings_in_force(state: &State, shared: &Shared, now: Instant) -> bool {
    state.tray_present && shown_now(state, shared, now)
}

/// Which settings that send a bare face apply only while the window counts
/// as shown and the tray's icon is there ([`Keeper::set_tray_present`]),
/// on this system: otherwise a running loop is given the
/// default in their place (`effective`). The app takes it from
/// `platform::needs_shown` by system; both off by default, which leaves
/// every setting as the user chose it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NeedsShown {
    /// "Show as is" (`FaceLostSetting::ShowAsIs`) becomes the strong blur.
    pub as_is: bool,
    /// Covering off (`Covering::Off`) becomes covering on.
    pub covering_off: bool,
}

/// The settings a loop is given: `settings` as the user chose them while
/// the window is `shown` or no switch of `needs` is on; else a copy with
/// "show as is" replaced by the strong blur under `needs.as_is` and
/// covering off by covering on under `needs.covering_off`. No other field
/// is read or written. `shown` is false also while the tray's icon is not
/// there ([`Keeper::set_tray_present`]). Pure. [`bare_may_be_sent`] is
/// defined by this function, so widening what it replaces widens that
/// answer, and with it the window's pace, too.
pub(crate) fn effective(
    settings: pipeline::Settings,
    shown: bool,
    needs: NeedsShown,
) -> pipeline::Settings {
    use garim_core::{Covering, FaceLostSetting};
    if shown {
        return settings;
    }
    let mut given = settings;
    if needs.as_is && given.face_lost == FaceLostSetting::ShowAsIs {
        given.face_lost = FaceLostSetting::StrongBlur;
    }
    if needs.covering_off && given.covering == Covering::Off {
        given.covering = Covering::On;
    }
    given
}

/// Whether a bare face may be sent under these settings: "show as is" as
/// the face-lost setting, or covering off. On every system, with or without
/// a loop. Defined through [`effective`] (true when it would replace a
/// setting for a window not shown, with both switches on), so that the
/// two cannot name different settings.
pub(crate) fn bare_may_be_sent(settings: &pipeline::Settings) -> bool {
    let both = NeedsShown {
        as_is: true,
        covering_off: true,
    };
    effective(*settings, false, both) != *settings
}

/// The one place that writes a running loop's settings: the user's, or the
/// default in place of a setting the window must be shown for, by whether
/// the window counts as shown at `now` with the tray's icon there
/// ([`settings_in_force`], [`effective`]), stored into the
/// loop when they differ from what it holds (`State::handed`). With no
/// loop's handle (no loop, or a start still inside the source) it does
/// nothing. Called with the keeper's lock held, so stores made from any
/// thread are ordered by that lock; the loop's settings lock is a leaf
/// (no thread takes it and then the keeper's lock).
fn hand(state: &mut State, shared: &Shared, now: Instant) {
    let want = effective(
        state.settings,
        settings_in_force(state, shared, now),
        shared.needs_shown,
    );
    if let Some(handle) = &state.loop_settings
        && state.handed != Some(want)
    {
        handle.set(want);
        state.handed = Some(want);
    }
}

/// [`LoopView::replaced`] at `now`, read under the keeper's lock; changes
/// nothing.
fn replaced_in(state: &State, shared: &Shared, now: Instant) -> Replaced {
    let held = if state.loop_settings.is_some() {
        // `handed` outlives its loop, so only a loop with a handle reads it.
        state.handed
    } else if state.phase == Phase::Starting {
        // The start's own copy is not what the loop will hold once it
        // returns: a change of the user's choice during the start is stored
        // into it then (`hand`), under the window and the tray as they are.
        let in_force = settings_in_force(state, shared, now);
        Some(effective(state.settings, in_force, shared.needs_shown))
    } else {
        None
    };
    held.map_or_else(Replaced::default, |held| Replaced {
        covering_off: held.covering != state.settings.covering,
        show_as_is: held.face_lost != state.settings.face_lost,
    })
}

/// Whether a loop should run: the window is shown, or a reader keeps it.
pub fn loop_wanted(shown: bool, kept_by_a_reader: bool) -> bool {
    shown || kept_by_a_reader
}

/// How many retries of each cause were made since the keeper began. The
/// counts only grow.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Retries {
    pub(crate) permission: u64,
    pub(crate) device: u64,
    pub(crate) user: u64,
}

impl Retries {
    pub(crate) fn count(self, cause: RetryCause) -> u64 {
        match cause {
            RetryCause::Permission => self.permission,
            RetryCause::Device => self.device,
            RetryCause::User => self.user,
        }
    }

    fn add(&mut self, cause: RetryCause) {
        let count = match cause {
            RetryCause::Permission => &mut self.permission,
            RetryCause::Device => &mut self.device,
            RetryCause::User => &mut self.user,
        };
        *count = count.saturating_add(1);
    }

    /// Whether `cause` counted up since `earlier`.
    fn grew_since(self, earlier: Retries, cause: RetryCause) -> bool {
        self.count(cause) > earlier.count(cause)
    }
}

/// A start that failed, a loop that ended by itself, or a loop the keeper
/// released because it fed nothing ([`Ended`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Failed {
    /// The demand epoch it happened in.
    pub(crate) epoch: u64,
    /// The counts a retry must exceed: for a start, those copied before
    /// [`LoopSource::start`] was called (a retry made during the start is
    /// not lost); for a loop that ended, those of the turn that saw it end
    /// (a retry made while it ran does not restart it).
    pub(crate) retries: Retries,
    pub(crate) error: StageError,
    /// How it came about.
    pub(crate) ended: Ended,
}

/// How a [`Failed`] came about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Ended {
    /// A start that failed, which may have opened no camera.
    Start,
    /// A loop that ended by itself: its camera had been opened.
    ByItself,
    /// A loop the keeper released because it fed Garim Camera nothing for
    /// longer than the start allowance while only a reader wanted it: its
    /// camera had been opened. Marked here, not told apart by its error,
    /// since a loop that dies of the transport's own failure carries the
    /// same error as [`NOT_FED`].
    Released,
}

/// Why a start may be tried, if it may.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum StartLeave {
    /// It may not.
    No,
    /// Nothing failed, or the demand's epoch changed since it failed.
    Demand,
    /// A retry cause counted up since the failure and re-arms it: the
    /// cause that does, the user's first, then a permission answer, then a
    /// camera that arrived.
    Retry(RetryCause),
}

/// Whether a start may be tried, and why: nothing failed, or the demand's
/// epoch changed since it failed (the window was not shown, then shown
/// again; a new reader demand), gives [`StartLeave::Demand`]; a cause that
/// re-arms that failure (`rearms`) counted up since the counts kept in it
/// gives [`StartLeave::Retry`], which wins when both hold, so a start an
/// event re-armed is never held by the spacing of reader starts. A loop
/// that ended by itself is re-armed by the user only, whatever its error:
/// it opened the camera, so a device or permission event says nothing about
/// why it ended. The keeper never retries by itself for any `Recovery`
/// value, and is asked only while a loop is wanted: a retry never makes a
/// demand.
pub(crate) fn may_start(failed: Option<&Failed>, epoch: u64, retries: Retries) -> StartLeave {
    let Some(failed) = failed else {
        return StartLeave::Demand;
    };
    let grew = |cause| retries.grew_since(failed.retries, cause);
    let rearming = [RetryCause::User, RetryCause::Permission, RetryCause::Device]
        .into_iter()
        .find(|&cause| {
            grew(cause)
                && match failed.ended {
                    Ended::ByItself => cause == RetryCause::User,
                    Ended::Start | Ended::Released => rearms(&failed.error, cause),
                }
        });
    match rearming {
        Some(cause) => StartLeave::Retry(cause),
        None if failed.epoch != epoch => StartLeave::Demand,
        None => StartLeave::No,
    }
}

/// Whether a reader's count asks for a loop: known and above zero. An
/// unknown count never does (ADR-0012: it never opens the camera).
pub(crate) fn reader_wants(count: ReaderCount) -> bool {
    matches!(count, ReaderCount::Known(n) if n > 0)
}

/// What a count says of a reader, for the reader's wait.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ReaderFact {
    /// Known above zero.
    Known,
    /// Known to be zero.
    Zero,
    /// Not known (a panic of the read included).
    Unknown,
}

impl ReaderFact {
    fn of(count: ReaderCount) -> ReaderFact {
        match count {
            ReaderCount::Known(0) => ReaderFact::Zero,
            ReaderCount::Known(_) => ReaderFact::Known,
            ReaderCount::Unknown => ReaderFact::Unknown,
        }
    }
}

/// The reader's wait's two bounds ([`Timing::reader_gone_after`],
/// [`Timing::reader_unknown_after`]); zero for both by default.
#[derive(Clone, Copy, Default, Debug)]
struct ReaderWaits {
    gone: Duration,
    unknown: Duration,
}

impl ReaderWaits {
    fn of(timing: &Timing) -> ReaderWaits {
        ReaderWaits {
            gone: timing.reader_gone_after,
            unknown: timing.reader_unknown_after,
        }
    }
}

/// Whether a loop no reader is known for is still kept for one: a reader
/// was known `since` ago, and the bound for what the count reads now has
/// not passed. Never for a loop no reader was known for (`since` is
/// `None`), and never with a bound of zero. A count known above zero is
/// never a wait: the count itself says a reader (the view's case; the
/// turn's own reading of it is `waits_now`'s). The one rule for the
/// keeper's turn and for [`Keeper::view`].
fn waits_for_a_reader(fact: ReaderFact, since: Option<Duration>, waits: ReaderWaits) -> bool {
    match (fact, since) {
        (ReaderFact::Zero, Some(since)) => since < waits.gone,
        (ReaderFact::Unknown, Some(since)) => since < waits.unknown,
        _ => false,
    }
}

/// Whether `count` is a new reader demand after `last_known`, the last
/// count that was known: from a known zero to a known count above zero.
/// Unknown turns between them are skipped, so `Unknown → Known(n)` is new
/// only when the count known before was zero.
pub(crate) fn new_reader_demand(last_known: Option<u32>, count: ReaderCount) -> bool {
    last_known == Some(0) && reader_wants(count)
}

/// What a running loop's session means for a reader's demand.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Feed {
    /// The driver takes frames, from this host or another.
    Feeds,
    /// Not feeding, within the start allowance.
    Starting,
    /// Not feeding, for longer than the start allowance.
    Stalled,
}

/// What `session` means for a reader's demand, `not_feeding_for` after the
/// loop last fed (or started), `None` when no such timer runs.
pub(crate) fn feed(
    session: SessionState,
    not_feeding_for: Option<Duration>,
    allowance: Duration,
) -> Feed {
    let timed = |since: Duration| {
        if since <= allowance {
            Feed::Starting
        } else {
            Feed::Stalled
        }
    };
    match session {
        SessionState::Owner | SessionState::NotOwner => Feed::Feeds,
        // Says nothing either way: it follows the timer that runs. A start
        // and a reopen read it for two seconds inside their allowance.
        SessionState::Unknown => not_feeding_for.map_or(Feed::Feeds, timed),
        // `DriverAbsent` too: the transport also answers it for a Garim
        // Camera that is listed and alive but has no sink, while the watch
        // goes on counting, so a stop of its own would be undone by the
        // standing count at every spacing.
        SessionState::NotFeeding | SessionState::NotStarted | SessionState::DriverAbsent => {
            timed(not_feeding_for.unwrap_or_default())
        }
    }
}

/// Whether a start for a new demand made while the window is not shown may
/// begin at `now`: none began before, or the last began at least `spacing`
/// earlier.
pub(crate) fn reader_start_due(last: Option<Instant>, now: Instant, spacing: Duration) -> bool {
    last.is_none_or(|last| now.saturating_duration_since(last) >= spacing)
}

/// Whether `cause` re-arms a start that failed with `error`. The user
/// re-arms every failure; a permission answer re-arms a permission error
/// and a "not found" or "no camera" (a system that hides cameras until
/// access is granted answers "no camera" first); a camera that arrived
/// re-arms a "not found" or "no camera" only. Nothing else re-arms: a busy
/// camera, a model that cannot be built and an output that failed are not
/// changed by either event.
pub(crate) fn rearms(error: &StageError, cause: RetryCause) -> bool {
    let by_event = match error.stage {
        Stage::Capture(kind) => match kind {
            CaptureErrorKind::Permission => cause == RetryCause::Permission,
            CaptureErrorKind::NoCamera | CaptureErrorKind::NotFound => true,
            CaptureErrorKind::Busy
            | CaptureErrorKind::FormatNotOffered
            | CaptureErrorKind::Timeout
            | CaptureErrorKind::Other
            | CaptureErrorKind::ProcessNotStarted => false,
        },
        Stage::Detect
        | Stage::Track
        | Stage::Segment
        | Stage::Pose
        | Stage::Render
        | Stage::Output => false,
    };
    cause == RetryCause::User || by_event
}

/// The cause a retry reaches a loop standing on a capture error of `kind`
/// with, if one counted up since `seen`: `User` fits any kind, `Permission`
/// only a permission error, `Device` only a "not found" or "no camera" (as
/// for a failed start, `rearms`: a camera that arrived says nothing about a
/// busy one, and reopening on it at every event could make the camera's
/// light blink).
/// When several fit, `User` first (the capture side acts on the user's
/// request where it ignores an event).
fn reopen_cause(kind: CaptureErrorKind, seen: Retries, now: Retries) -> Option<RetryCause> {
    let fits = |cause| match cause {
        RetryCause::User => true,
        RetryCause::Permission => kind == CaptureErrorKind::Permission,
        // `NoCamera` is a failed start's kind (only `Source::start` makes
        // it); it stands here beside `NotFound` so that the two rules do not
        // part if a running loop ever gets it. With no loop there is nothing
        // to reopen: a device event then re-arms the start through `rearms`.
        RetryCause::Device => matches!(
            kind,
            CaptureErrorKind::NotFound | CaptureErrorKind::NoCamera
        ),
    };
    [RetryCause::User, RetryCause::Permission, RetryCause::Device]
        .into_iter()
        .find(|&cause| fits(cause) && now.grew_since(seen, cause))
}

/// What the keeper does on one turn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    /// Nothing changes.
    Nothing,
    /// Start a loop.
    Start,
    /// Stop the loop.
    Stop,
    /// A reader keeps the loop but nobody looks: end the preview's copies,
    /// so none is made and no picture from before can be taken later. The
    /// window asks for pictures again on its next pass.
    EndPreviewDemand,
}

/// The keeper's decision. `running` is "a loop exists and its status says it
/// runs". Not running, wanted and allowed to start: `Start`; running and
/// not wanted: `Stop`; running, wanted and not shown: `EndPreviewDemand`;
/// otherwise `Nothing`.
pub fn step(wanted: bool, shown: bool, running: bool, may_start: bool) -> Step {
    match (running, wanted) {
        (false, true) if may_start => Step::Start,
        (true, false) => Step::Stop,
        (true, true) if !shown => Step::EndPreviewDemand,
        _ => Step::Nothing,
    }
}

impl Keeper {
    /// Spawns the keeper thread, which starts a loop from `source` with
    /// `settings` once the window counts as shown, or a reader asks for one
    /// ([`LoopSource::readers`]), on [`CameraChoice::Automatic`]. Fails with
    /// stage `Output`, `Fatal`, when the thread cannot be spawned.
    pub fn spawn(
        source: Box<dyn LoopSource>,
        settings: pipeline::Settings,
    ) -> Result<Keeper, StageError> {
        Keeper::spawn_choosing(source, settings, CameraChoice::Automatic)
    }

    /// [`Keeper::spawn`] with `camera` as the stored choice from the first
    /// start on. Fails as [`Keeper::spawn`] does.
    pub fn spawn_choosing(
        source: Box<dyn LoopSource>,
        settings: pipeline::Settings,
        camera: CameraChoice,
    ) -> Result<Keeper, StageError> {
        Keeper::spawn_with(source, settings, camera, Timing::default())
    }

    /// [`Keeper::spawn_choosing`] with `timing` in place of the default: the
    /// app gives its system's stall bound and reader-wait bounds this way,
    /// tests the rest. A stall
    /// bound shorter than the pass lease has no meaning (the lease would
    /// release first) and is taken as the lease. Fails as [`Keeper::spawn`]
    /// does.
    #[doc(hidden)]
    pub fn spawn_with(
        source: Box<dyn LoopSource>,
        settings: pipeline::Settings,
        camera: CameraChoice,
        timing: Timing,
    ) -> Result<Keeper, StageError> {
        let shared = Arc::new(Shared {
            pass_lease: timing.pass_lease,
            stall_bound: timing.stall_bound.map(|bound| bound.max(timing.pass_lease)),
            needs_shown: timing.needs_shown,
            now: Arc::clone(&timing.now),
            reader_waits: ReaderWaits::of(&timing),
            ..Shared::new(settings)
        });
        shared.lock().camera = camera;
        let thread = Arc::clone(&shared);
        let handle = std::thread::Builder::new()
            .name("garim-keeper".to_owned())
            .spawn(move || {
                let _end = ThreadEnd(Arc::clone(&thread));
                run(&thread, source, &timing);
            })
            .map_err(|_| KEEPER_FATAL)?;
        Ok(Keeper {
            shared,
            thread: Mutex::new(Some(handle)),
        })
    }

    /// Asks the keeper thread to stop the loop and end: sets the quit flag
    /// and wakes it, and returns at once. Idempotent; nothing undoes it, so
    /// no loop starts afterwards. A start under way is told at its next
    /// step that it is no longer wanted ([`LoopSource::start_while`]): a
    /// source that can leave it gives it up there, one that cannot finishes
    /// it; a stop under way finishes first, and a loop a start returned is
    /// stopped. The thread then waits, with no bound of its own, until the
    /// camera of the last stop, or what the last start left behind, has
    /// ended (its ending says so): after a failed or given-up start whose
    /// capture process never exits, a quit takes [`Keeper::quit_and_wait`]'s
    /// whole bound.
    pub fn begin_quit(&self) {
        let mut state = self.shared.lock();
        state.quit = true;
        self.shared.poke(state);
    }

    /// [`Keeper::begin_quit`], then waits at most `bound` for the keeper
    /// thread to end. Ended: joins it (a panic of the thread is logged,
    /// without its payload) and returns [`QuitOutcome::Stopped`], as every
    /// later call does at once. Not ended at the bound: returns
    /// [`QuitOutcome::StillStopping`] and leaves the thread to finish
    /// alone. Never panics.
    pub fn quit_and_wait(&self, bound: Duration) -> QuitOutcome {
        self.begin_quit();
        let (state, _) = self
            .shared
            .changed
            .wait_timeout_while(self.shared.lock(), bound, |state| !state.thread_ended)
            .unwrap_or_else(PoisonError::into_inner);
        let ended = state.thread_ended;
        drop(state);
        if !ended {
            return QuitOutcome::StillStopping;
        }
        let handle = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        // The thread has passed its last statement: the join is immediate.
        if handle.is_some_and(|handle| handle.join().is_err()) {
            tracing::error!("the keeper thread panicked");
        }
        QuitOutcome::Stopped
    }

    /// A full pass of the window's user interface happened at `now`: the
    /// window is being painted, and counts as shown for the keeper's lease
    /// ([`PASS_LEASE`] unless [`Timing::pass_lease`] says otherwise), or,
    /// under a stall bound, until the stall rule of the module doc releases
    /// it. Ends a release by that rule. A running loop is handed the
    /// user's settings in this call when the window now counts as shown
    /// and the tray's icon is there ([`Timing::needs_shown`],
    /// [`Keeper::set_tray_present`]); behind a lock it does not.
    pub fn shown(&self, now: Instant) {
        let mut state = self.shared.lock();
        let was_shown = shown_now(&state, &self.shared, now);
        state.passes = state.passes.drawn(now);
        hand(&mut state, &self.shared, now);
        // Passes drawn behind a lock show nothing: they wake nobody.
        if !was_shown && !state.locked {
            self.shared.poke(state);
        }
    }

    /// Replaces the hook called after every write of the loop's phase
    /// (a start begins, runs or fails; a stop begins or ends), from the
    /// keeper's thread, with no lock of the keeper held, whether or not the
    /// phase differs from the one before: the announcement after a failed
    /// start carries the error the window shows, with `Idle`, or with
    /// `Stopping` while a capture process that start left behind has not
    /// exited. It must only ask for a repaint, so that a
    /// window drawn at the tray's poll shows the new phase at once. Until
    /// set, a phase change wakes nobody.
    pub fn set_wake(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        *self
            .shared
            .wake
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(wake);
    }

    /// A pass of the window's user interface thread began at `now`, drawn
    /// or not; the window calls it at the top of every pass, before
    /// [`Keeper::shown`] or [`Keeper::not_shown`]. Under a stall bound
    /// ([`Timing::stall_bound`]) it tells a stalled thread (no pass at
    /// all: the window stays shown for up to the bound after its last drawn
    /// pass) from a window that
    /// is not drawn (passes with none drawn for a lease: released). It only
    /// records the time: it never wakes the keeper, never makes or ends a
    /// demand, and never shows a window by itself. With no stall bound it
    /// returns at once and changes nothing. Never waits behind a start, a
    /// stop or a join (a short lock, as [`Keeper::not_shown`]).
    pub fn alive(&self, now: Instant) {
        let Some(bound) = self.shared.stall_bound else {
            return;
        };
        let mut state = self.shared.lock();
        state.passes = state.passes.alive(now, self.shared.pass_lease, bound);
    }

    /// The window knows it is not visible: ends its demand at once, without
    /// waiting for the lease. A window that is not visible calls this on
    /// every pass. On a source that has answered the reader count
    /// ([`LoopSource::readers`]), only a call made while the window counted
    /// as shown ends a demand, and another call before the next
    /// [`Keeper::shown`] does nothing, since each call would re-arm a
    /// reader's failed start. On a source that never has, every call ends a
    /// demand: those calls are how a loop that died unseen is tried again
    /// when the window returns (ADR-0012, the amendment on a reader's
    /// demand, "A source that does not answer the count"). A
    /// [`Keeper::shown`] before the keeper's next turn coalesces with it: a
    /// running loop keeps running and its camera stays open, while a failed
    /// start is still re-armed. Behind a lock ([`Keeper::set_locked`]) a
    /// call on a source that has answered the count ends no demand, even
    /// after a pass drawn there: the lock already ended it, and a window
    /// that is drawn and hidden again behind the lock must not re-arm a
    /// loop that died there. Once this returns, a start the keeper decided
    /// but has not begun does not begin on the window's demand: the start
    /// asks again, under the lock this call takes, whether the window is
    /// shown (a reader the turn counted may still carry it); and a start
    /// under way that no reader was counted for is told at its next step
    /// that it is no longer wanted, and given up where the source can leave
    /// it (the module doc). A running
    /// loop is handed its settings for a window not shown in this call
    /// ([`Timing::needs_shown`]), whatever the keeper's thread is doing.
    pub fn not_shown(&self) {
        let mut state = self.shared.lock();
        if (state.passes.last_drawn.is_some() && !state.locked) || !state.source_answers {
            state.demand_epoch = state.demand_epoch.wrapping_add(1);
        }
        state.passes = state.passes.not_shown();
        hand(&mut state, &self.shared, (self.shared.now)());
        self.shared.poke(state);
    }

    /// The screen's lock state, as the app's platform watcher reads it; a
    /// watcher that cannot tell for three looks in a row reports "not
    /// locked", and fewer keep what was last reported. Idempotent: a call that
    /// repeats the state changes nothing. While locked the window never
    /// counts as shown, whatever passes it reports, so a loop only the
    /// window keeps is stopped by the keeper's next turn; a loop a reader
    /// keeps runs on, and one the reader's wait keeps runs on for the rest
    /// of its bound (the module doc); no loop is started, for the window or
    /// for a reader (a
    /// start already running that no reader was counted for is told at its
    /// next step that it is no longer wanted and given up where the source
    /// can leave it; one that finishes keeps its loop only if a reader
    /// keeps it). An unlock after a lock forgets the window's passes:
    /// it counts as shown again from the next drawn pass the window reports
    /// after the unlock ([`Keeper::shown`]), never from one it reported
    /// before or during the lock; a reader's count that stands at the unlock starts a loop by
    /// the rule for a hidden window. A caller must also read the lock
    /// state when it registers, and again on a path that does not depend
    /// on the system's lock notice (a wake from sleep, a periodic check):
    /// a lock whose unlock is missed leaves the window never shown, and its
    /// preview dead. The Windows lock watch looks at the session every
    /// second and calls this when the answer changes
    /// (`platform::watch_lock`, through a [`LockHandle`]); with no call
    /// the keeper is never locked. Never waits behind a start, a stop or a
    /// join (a short lock, as [`Keeper::not_shown`]). Once a call with
    /// `true` returns, a start the keeper decided but has not begun does
    /// not begin: the start asks again, under the lock this call takes. A
    /// call that changes the state hands a running loop its settings in the
    /// call ([`Timing::needs_shown`]); one that repeats it stores nothing.
    pub fn set_locked(&self, locked: bool) {
        self.shared.set_locked(locked);
    }

    /// Tells the keeper whether the tray's icon is there. While it is not,
    /// a loop is handed the replaced settings under the system's switches
    /// ([`Timing::needs_shown`]), also for a window that is shown. A running
    /// loop is handed them in this call; one still being started, when its
    /// start returns. Not there until the window calls this. Never waits
    /// behind a start, a stop or a join (a short lock, as
    /// [`Keeper::not_shown`]); a call that repeats the state stores nothing.
    pub fn set_tray_present(&self, present: bool) {
        let mut state = self.shared.lock();
        if state.tray_present == present {
            return;
        }
        state.tray_present = present;
        hand(&mut state, &self.shared, (self.shared.now)());
        self.shared.poke(state);
    }

    /// A handle that sets the lock state ([`Keeper::set_locked`]) without
    /// keeping the keeper; for the platform's lock watch.
    pub fn lock_handle(&self) -> LockHandle {
        LockHandle {
            shared: Arc::clone(&self.shared),
        }
    }

    /// Something happened that may let a failed start, or a camera standing
    /// on a capture error, work now: counts one `cause` and wakes the
    /// keeper. Callable from any thread; never waits behind a start, a stop
    /// or a join (a short lock, as [`Keeper::not_shown`]). Opens nothing by
    /// itself and makes no demand: with the window hidden and no reader
    /// asking for a loop (a known count above zero), nothing starts. Which
    /// cause re-arms which failure is `may_start`'s; how a running loop gets
    /// it, the module doc's.
    pub fn retry(&self, cause: RetryCause) {
        self.shared.retry(cause);
    }

    /// Whether a loop may be *started* for a reader while the window is not
    /// shown; off until the app calls this. The app turns it on only while
    /// its tray is present, since the tray is then the surface that says
    /// what the loop sends. Off: a known reader count starts nothing, the
    /// restart of a loop that died or was released included; a loop that
    /// runs is kept or stopped by the count exactly as with the switch on.
    /// Never waits behind a start, a stop or a join (a short lock, as
    /// [`Keeper::not_shown`]); wakes the keeper only when the value
    /// changes, so a switch turned on with a reader already counted starts
    /// the loop on the next turn. Once a call with `false` returns, a start
    /// the keeper decided for a reader but has not begun does not begin:
    /// the start asks again, under the lock this call takes.
    pub fn allow_reader_starts(&self, allowed: bool) {
        let mut state = self.shared.lock();
        if state.reader_starts_allowed != allowed {
            state.reader_starts_allowed = allowed;
            self.shared.poke(state);
        }
    }

    /// New settings for the running loop and for loops started later. A
    /// running loop gets them in this call, with the default in place of
    /// a setting the window must be shown for while it is not, or while
    /// the tray's icon is not there ([`Timing::needs_shown`],
    /// [`Keeper::set_tray_present`]); a loop still being started gets them
    /// when its start returns.
    pub fn set_settings(&self, settings: pipeline::Settings) {
        let mut state = self.shared.lock();
        state.settings = settings;
        hand(&mut state, &self.shared, (self.shared.now)());
        self.shared.poke(state);
    }

    /// The camera later starts are to open. When it differs from the stored
    /// choice, stores it and counts a user's retry in the same critical
    /// section (as [`Keeper::retry`] with [`RetryCause::User`]), then wakes
    /// the keeper: a failed start is re-armed, and a running loop on another
    /// choice that stands on a capture error is replaced once the window is
    /// shown (the module doc). A healthy loop keeps running on the camera it
    /// has (a loop whose camera has been silent for long is met as one
    /// standing on an error); the choice reaches the next start. An equal
    /// choice does nothing.
    /// Opens nothing by itself and makes no demand; never waits behind a
    /// start, a stop or a join (a short lock).
    pub fn set_camera(&self, camera: CameraChoice) {
        let mut state = self.shared.lock();
        if state.camera != camera {
            state.camera = camera;
            state.retries.add(RetryCause::User);
            self.shared.poke(state);
        }
    }

    /// Asks the keeper's thread for a list of the cameras: the next turn
    /// that starts no loop asks the source once ([`LoopSource::cameras`])
    /// and stores it for [`Keeper::cameras`], counting it in
    /// [`LoopView::cameras_listed`]. From the first call on, a camera that
    /// arrived ([`RetryCause::Device`]) lists again by itself. Never waits
    /// behind a start, a stop, a join or a listing (a short lock).
    pub fn list_cameras(&self) {
        let mut state = self.shared.lock();
        state.list_asked = true;
        state.list_ever_asked = true;
        self.shared.poke(state);
    }

    /// The last list of cameras made; `None` before any, and when the
    /// source listed none or its listing panicked. A short lock.
    pub fn cameras(&self) -> Option<Arc<CameraList>> {
        self.shared.lock().cameras.clone()
    }

    /// The keeper's copy of the reader count and the keeper's clock at the
    /// turn that COPIED it (not when the system measured it; ADR-0029, the
    /// update's install asks how old the count is). `(Unknown, None)` when
    /// there is no copy: before the first turn, and on a source that has
    /// never answered a count. Never asks the loop's signals. A short lock.
    ///
    /// The clock is `Instant`. On macOS it does not advance while the Mac
    /// sleeps, so in the first turn after a wake the pair can be a count
    /// from before the sleep with a small age; a caller that must not act
    /// on that counts its own time from the wake. On Windows it counts time
    /// asleep, so such a count reads old after a wake, and the watch itself
    /// answers `Unknown` until its first scan after the wake
    /// (`garim_vcam::ReaderWatch::readers`).
    pub fn readers_taken(&self) -> (ReaderCount, Option<Instant>) {
        let state = self.shared.lock();
        match (state.readers_copy, state.readers_copy_at) {
            (Some(count), at) => (count, at),
            (None, _) => (ReaderCount::Unknown, None),
        }
    }

    /// How many turns the keeper thread has finished: 0 until the first
    /// one is done. A turn that blocks (making the source, opening or
    /// closing a camera, listing cameras) does not count until it returns,
    /// so a caller that sees the same number twice knows the view it reads
    /// is no newer than at its last look. A short lock, as
    /// [`Keeper::readers_taken`]; never waits behind a start, a stop or a
    /// join.
    pub fn turns_finished(&self) -> u64 {
        self.shared.lock().turns
    }

    /// True once the keeper thread has returned or unwound: no turn
    /// follows, and what that thread wrote (the phase, the copied reader
    /// count) stays as it left it. A short lock, as
    /// [`Keeper::turns_finished`]; never waits.
    pub fn thread_ended(&self) -> bool {
        self.shared.lock().thread_ended
    }

    /// The lock state [`Keeper::set_locked`] last stored; `false` when no
    /// call came (macOS and Linux, which do not watch the lock). A short
    /// lock, as [`Keeper::readers_taken`]; never waits behind a start, a
    /// stop or a join.
    pub fn locked(&self) -> bool {
        self.shared.lock().locked
    }

    /// What the window needs for one pass. Never waits behind a start, a
    /// stop or a join: the status, the signals and the loop's `reopening`
    /// are read after the lock is released.
    pub fn view(&self) -> LoopView {
        let now = (self.shared.now)();
        let state = self.shared.lock();
        let waiting = (state.phase == Phase::Running && !shown_now(&state, &self.shared, now))
            .then_some(state.reader_last_known)
            .flatten();
        let (phase, generation) = (state.phase, state.generation);
        let (handle, signals) = (state.status.clone(), state.signals.clone());
        let (last_published, start_error) = (state.last_published, state.start_error);
        let (can_reopen, reopening) = (state.can_reopen, state.reopening.clone());
        let (access, readers_copy) = (state.access, state.readers_copy);
        let camera_chosen = state.started_on.as_ref().is_some_and(|started_on| {
            matches!(started_on, CameraChoice::Chosen { .. }) && *started_on == state.camera
        });
        let camera_outdated = state
            .started_on
            .as_ref()
            .is_some_and(|started_on| *started_on != state.camera);
        let cameras_listed = state.cameras_listed;
        let replaced = replaced_in(&state, &self.shared, now);
        let camera_end = state.camera_end;
        drop(state);
        let reopening = reopening.is_some_and(|reopening| self.shared.ask_reopening(&reopening));
        let status = handle.as_ref().map(StatusHandle::status);
        // One writer for a source that answers the count: the keeper.
        let readers = readers_copy.unwrap_or_else(|| {
            signals.as_ref().map_or(ReaderCount::Unknown, |signals| {
                self.shared
                    .ask(|| signals.readers())
                    .unwrap_or(ReaderCount::Unknown)
            })
        });
        let session = signals.as_ref().map_or(SessionState::Unknown, |signals| {
            self.shared
                .ask(|| signals.session())
                .unwrap_or(SessionState::Unknown)
        });
        LoopView {
            phase,
            generation,
            status,
            readers,
            session,
            published: status
                .and_then(|status| status.published)
                .or(last_published),
            start_error,
            can_reopen,
            reopening,
            access,
            camera_chosen,
            camera_outdated,
            cameras_listed,
            reader_lately: waiting.is_some_and(|at| {
                let since = now.saturating_duration_since(at);
                waits_for_a_reader(
                    ReaderFact::of(readers),
                    Some(since),
                    self.shared.reader_waits,
                )
            }),
            replaced,
            camera_end,
        }
    }

    /// The preview reader of the current loop with that loop's generation;
    /// `Some` once per loop, `None` with no loop or once taken. The reader
    /// copies nothing until the window calls `want(true)`.
    pub fn take_preview(&self) -> Option<(u64, PreviewReader)> {
        let mut state = self.shared.lock();
        let generation = state.generation;
        state.reader.take().map(|reader| (generation, reader))
    }

    /// Blocks until `until` holds for a view, and returns that view; `None`
    /// after `looks` looks with `until` still false. Each look waits for a
    /// change of the keeper's state, or [`TICK`] at most, since a view's
    /// status is read from the loop and its changes wake nobody (also while
    /// the keeper thread is inside a stop and takes no turns). For tests.
    #[doc(hidden)]
    pub fn wait_for_view(
        &self,
        mut until: impl FnMut(&LoopView) -> bool,
        looks: u64,
    ) -> Option<LoopView> {
        for _ in 0..looks {
            let seen = self.shared.lock().changes;
            let view = self.view();
            if until(&view) {
                return Some(view);
            }
            let (state, _) = self
                .shared
                .changed
                .wait_timeout_while(self.shared.lock(), TICK, |state| state.changes == seen)
                .unwrap_or_else(PoisonError::into_inner);
            drop(state);
        }
        None
    }

    /// Waits until the keeper thread finished a turn that began after this
    /// call, at most `guard`; `false` when the guard ran out. For tests,
    /// which have no other way to know that the keeper has looked.
    #[doc(hidden)]
    pub fn wait_for_turn(&self, guard: Duration) -> bool {
        let mut state = self.shared.lock();
        let until = state.turns.wrapping_add(2);
        state.poked = true;
        self.shared.changed.notify_all();
        let (state, wait) = self
            .shared
            .changed
            .wait_timeout_while(state, guard, |state| state.turns < until)
            .unwrap_or_else(PoisonError::into_inner);
        drop(state);
        !wait.timed_out()
    }
}

/// Sets the quit flag and wakes the keeper thread; does not join it. The
/// thread stops the loop if it can and ends. A loop stuck mid-frame keeps
/// the thread, never the caller: the process may end with it, and the
/// driver's own "not running" picture covers that (ADR-0012 rule 1).
impl Drop for Keeper {
    fn drop(&mut self) {
        self.begin_quit();
    }
}

impl std::fmt::Debug for Keeper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keeper").finish_non_exhaustive()
    }
}

impl State {
    fn new(settings: pipeline::Settings) -> State {
        State {
            phase: Phase::Idle,
            generation: 0,
            status: None,
            reader: None,
            stopper: None,
            signals: None,
            reopening: None,
            can_reopen: false,
            passes: Passes::default(),
            demand_epoch: 0,
            source_answers: false,
            reader_starts_allowed: false,
            locked: false,
            tray_present: false,
            failed: None,
            retries: Retries::default(),
            settings,
            handed: None,
            loop_settings: None,
            last_published: None,
            start_error: None,
            readers_copy: None,
            readers_copy_at: None,
            reader_last_known: None,
            access: None,
            camera: CameraChoice::Automatic,
            started_on: None,
            list_asked: false,
            list_ever_asked: false,
            listed_at_device: 0,
            cameras: None,
            cameras_listed: 0,
            camera_end: CameraEnd::NotAwaited,
            quit: false,
            thread_ended: false,
            poked: false,
            turns: 0,
            changes: 0,
        }
    }
}

impl Shared {
    fn new(settings: pipeline::Settings) -> Shared {
        Shared {
            state: Mutex::new(State::new(settings)),
            pass_lease: PASS_LEASE,
            stall_bound: None,
            needs_shown: NeedsShown::default(),
            now: Arc::new(Instant::now),
            reader_waits: ReaderWaits::default(),
            changed: Condvar::new(),
            signals_panic_logged: AtomicBool::new(false),
            reopen_panic_logged: AtomicBool::new(false),
            reopening_panic_logged: AtomicBool::new(false),
            readers_panic_logged: AtomicBool::new(false),
            wake: Mutex::new(None),
        }
    }

    /// Asks the source for the reader count, with no lock held; a panic
    /// reads as `Some(Unknown)` when the source has `answered` `Some`
    /// before, else as `None`, and the first one is logged, without its
    /// payload.
    fn ask_readers(&self, source: &dyn LoopSource, answered: bool) -> Option<ReaderCount> {
        catch_unwind(AssertUnwindSafe(|| source.readers())).unwrap_or_else(|_| {
            if !self.readers_panic_logged.swap(true, Ordering::Relaxed) {
                tracing::error!("asking the reader count panicked");
            }
            // Only a source that has answered `Some` reads a panic as an
            // unknown count; one that never has stays on today's path.
            answered.then_some(ReaderCount::Unknown)
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Marks the state for a look now, releases the lock, wakes the thread.
    fn poke(&self, mut state: MutexGuard<'_, State>) {
        state.poked = true;
        self.announce(state);
    }

    /// [`Keeper::set_locked`]'s body, shared with [`LockHandle`].
    fn set_locked(&self, locked: bool) {
        let mut state = self.lock();
        if state.locked == locked {
            return;
        }
        state.locked = locked;
        if locked {
            tracing::debug!("locked");
        } else {
            state.passes = state.passes.not_shown();
            tracing::debug!("unlocked");
        }
        hand(&mut state, self, (self.now)());
        self.poke(state);
    }

    /// Counts one `cause` and wakes the keeper thread.
    fn retry(&self, cause: RetryCause) {
        let mut state = self.lock();
        state.retries.add(cause);
        self.poke(state);
    }

    /// Runs a call of the loop's signals, turning a panic into `None` and
    /// logging the first one of each loop. The payload is not logged.
    fn ask<T>(&self, call: impl FnOnce() -> T) -> Option<T> {
        let answer = catch_unwind(AssertUnwindSafe(call)).ok();
        if answer.is_none() && !self.signals_panic_logged.swap(true, Ordering::Relaxed) {
            tracing::error!("the loop's signals panicked");
        }
        answer
    }

    /// Calls a loop's `reopening` with the lock released; a panic reads as
    /// false and the first one of each loop is logged, without its payload.
    fn ask_reopening(&self, reopening: &Reopening) -> bool {
        let answer = catch_unwind(AssertUnwindSafe(|| reopening())).ok();
        if answer.is_none() && !self.reopening_panic_logged.swap(true, Ordering::Relaxed) {
            tracing::error!("asking whether the camera is reopening panicked");
        }
        answer.unwrap_or(false)
    }

    /// Counts a change, releases the lock, and wakes whoever waits.
    fn announce(&self, mut state: MutexGuard<'_, State>) {
        state.changes = state.changes.wrapping_add(1);
        drop(state);
        self.changed.notify_all();
    }

    /// [`Shared::announce`] for a write of the phase, then the window's
    /// wake, if set, with no lock of the keeper held (the wake is copied out
    /// under its own lock, which is released before the call).
    fn announce_phase(&self, state: MutexGuard<'_, State>) {
        self.announce(state);
        let wake = self
            .wake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(wake) = wake {
            wake();
        }
    }
}

/// The loop the keeper thread owns, with its thread's own handles.
struct Current {
    // Fields drop in declaration order and `Pipeline`'s drop joins: if this
    // thread ever unwinds, the camera must close before the join.
    camera: Box<dyn Ends>,
    reopen: Option<Box<dyn FnMut(RetryCause) + Send>>,
    pipeline: Pipeline,
    handle: StatusHandle,
    stopper: Option<PreviewStop>,
    signals: Arc<dyn LoopSignals>,
    /// The counts a retry must exceed to reach this loop as a reopen: those
    /// copied for its start, then those of the turn that last called
    /// `reopen`; the user's count also that of each turn that found the
    /// loop wanted and healthy. So a device or permission event that meets
    /// a healthy loop is kept (an event that arrives before its error still
    /// reopens once), and a user's press that meets one is used up.
    reopen_seen: Retries,
    /// Since when the loop has not had a session the driver took frames
    /// from (this host's or another's): the clock read after its start
    /// returned, so a start that waited on a prompt is not counted, then
    /// the first turn that found it not feeding after it fed. `None` while
    /// it feeds. An unknown session leaves it as it is.
    not_feeding_since: Option<Instant>,
    /// The choice its start copied.
    started_on: CameraChoice,
    /// Since when, on every turn, the loop has been healthy, on an
    /// outdated choice, wanted by the shown window only, with a known count
    /// of no reader (`outdated_wait_over`); `None` otherwise.
    no_reader_since: Option<Instant>,
    /// The first turn that read `Status::detector_gone` on this loop.
    detector_gone_since: Option<Instant>,
}

/// What one turn read under the lock.
struct Look {
    /// The running loop's start-time choice differs from the stored one;
    /// false with no loop.
    camera_outdated: bool,
    shown: bool,
    /// The window began to count as shown at this look.
    appeared: bool,
    /// The keeper's clock at the look.
    now: Instant,
    demand_epoch: u64,
    failed: Option<Failed>,
    retries: Retries,
    reader_starts_allowed: bool,
    locked: bool,
    quit: bool,
    /// `State::reader_last_known` as the look found it: from the turns
    /// before this one.
    reader_last_known: Option<Instant>,
}

/// What the keeper's thread keeps of a reader's demand between turns.
#[derive(Default)]
struct ReaderState {
    /// The last KNOWN count; an unknown turn leaves it as it is.
    last_known: Option<u32>,
    /// When the last start made while the window was not shown BEGAN (the
    /// clock read before `LoopSource::start`), for the spacing.
    last_reader_start: Option<Instant>,
    /// The source has answered `Some` at least once; copied once into
    /// `State::source_answers`, for the window's thread.
    answered: bool,
}

/// The keeper thread.
fn run(shared: &Arc<Shared>, mut source: Box<dyn LoopSource>, timing: &Timing) {
    let handle = RetryHandle {
        shared: Arc::clone(shared),
    };
    if catch_unwind(AssertUnwindSafe(|| source.attach(handle))).is_err() {
        tracing::error!("attaching the loop's source panicked");
    }
    let mut current: Option<Current> = None;
    let mut pending: Option<Pending> = None;
    let mut was_shown = false;
    let mut readers = ReaderState::default();
    loop {
        let running_on = current.as_ref().map(|running| &running.started_on);
        let mut look = look(shared, &mut was_shown, (timing.now)(), running_on);
        if look.quit {
            // A pending end from an earlier turn, or this stop's.
            let pending = pending.take().or_else(|| {
                current
                    .take()
                    .and_then(|running| stop(shared, running, After::Idle, Haste::Leaving))
            });
            end_at_quit(shared, pending, timing.now.as_ref());
            return;
        }
        let mut turn_state = Turn {
            current: &mut current,
            pending: &mut pending,
            readers: &mut readers,
            timing,
        };
        turn(shared, source.as_mut(), &mut turn_state, &mut look);
        let mut state = shared.lock();
        state.turns = state.turns.wrapping_add(1);
        shared.announce(state);
        let (mut state, _) = shared
            .changed
            .wait_timeout_while(shared.lock(), TICK, |state| !state.poked && !state.quit)
            .unwrap_or_else(PoisonError::into_inner);
        state.poked = false;
    }
}

/// Copies what the turn needs at `now`, and counts the end of the window's
/// demand. Its return is counted by `reader_demand`, on a source that
/// answers the count only. `running_on` is the running loop's start-time
/// choice, compared with the stored one in the critical section that copies
/// the retry counts.
fn look(
    shared: &Shared,
    was_shown: &mut bool,
    now: Instant,
    running_on: Option<&CameraChoice>,
) -> Look {
    let mut state = shared.lock();
    state.poked = false;
    let shown = shown_now(&state, shared, now);
    if *was_shown && !shown {
        state.demand_epoch = state.demand_epoch.wrapping_add(1);
    }
    let appeared = !*was_shown && shown;
    *was_shown = shown;
    Look {
        camera_outdated: running_on.is_some_and(|camera| *camera != state.camera),
        shown,
        appeared,
        now,
        demand_epoch: state.demand_epoch,
        failed: state.failed,
        retries: state.retries,
        reader_starts_allowed: state.reader_starts_allowed,
        locked: state.locked,
        quit: state.quit,
        reader_last_known: state.reader_last_known,
    }
}

/// What the keeper's thread owns across turns.
struct Turn<'a> {
    current: &'a mut Option<Current>,
    /// A stop whose camera, or a start's leftover, has not ended; never
    /// beside a `current` loop.
    pending: &'a mut Option<Pending>,
    readers: &'a mut ReaderState,
    timing: &'a Timing,
}

fn turn(shared: &Shared, source: &mut dyn LoopSource, turn: &mut Turn<'_>, look: &mut Look) {
    debug_assert!(turn.current.is_none() || turn.pending.is_none());
    // First, so that a died loop's record settled here is this turn's.
    let settled = poll_pending(shared, turn.pending, (turn.timing.now)());
    look.failed = settled.or(look.failed);
    let died_pending = turn.pending.as_ref().is_some_and(Pending::died);
    let count = shared.ask_readers(source, turn.readers.answered);
    if let Some(count) = count {
        if !turn.readers.answered {
            turn.readers.answered = true;
            // A `not_shown` landing before this write counts as before the first answer.
            shared.lock().source_answers = true;
        }
        reader_demand(shared, turn.readers, count, look, died_pending);
    }
    let (kept, failed) = look_at_running(shared, turn, look, count);
    let pending = turn.pending.is_some();
    let allowed = start_allowed(look, failed.as_ref(), turn.readers, turn.timing, pending);
    // With no loop a reader keeps nothing: a known count asks for one, if
    // the app allows reader starts (`Keeper::allow_reader_starts`) and the
    // screen is not locked.
    let by_a_reader = kept
        || (turn.current.is_none()
            && look.reader_starts_allowed
            && !look.locked
            && count.is_some_and(reader_wants));
    let wanted = loop_wanted(look.shown, by_a_reader);
    let next = step(wanted, look.shown, turn.current.is_some(), allowed);
    match next {
        Step::Start => {
            let now = turn.timing.now.as_ref();
            let last_reader_start = &mut turn.readers.last_reader_start;
            // Not `by_a_reader`: a reader counted keeps the start whatever
            // the reader-starts switch says, as it keeps a running loop.
            let reader_counted = count.is_some_and(reader_wants);
            let outcome = start(
                shared,
                source,
                look,
                by_a_reader,
                reader_counted,
                now,
                last_reader_start,
            );
            *turn.current = match outcome {
                StartOutcome::Running(running) => Some(running),
                StartOutcome::Left(left) => {
                    *turn.pending = Some(left);
                    None
                }
                StartOutcome::Nothing => None,
            };
        }
        Step::Stop => {
            if let Some(running) = turn.current.take() {
                *turn.pending = stop(shared, running, After::Idle, Haste::Ordinary);
            }
        }
        Step::EndPreviewDemand => {
            if let Some(stopper) = turn.current.as_ref().and_then(|c| c.stopper.as_ref()) {
                stopper.stop();
            }
        }
        Step::Nothing => {}
    }
    apply_pending_settings(shared, (turn.timing.now)());
    // A turn that started a loop already took as long as a start may.
    if next != Step::Start {
        list_if_due(shared, source, look.retries.device);
        // So that a slow listing does not hide an end for its whole length;
        // a record settled here stands for the next turn's look.
        let _ = poll_pending(shared, turn.pending, (turn.timing.now)());
    }
}

/// Whether this turn may start a loop: the start's leave (`may_start`),
/// held for a reader by the spacing and by the rule that a loop that died
/// by itself is re-armed by the user only; and never while a stop's camera,
/// or a capture process a start left behind, has not ended (`pending`,
/// ADR-0032), whatever asks for the loop.
fn start_allowed(
    look: &Look,
    failed: Option<&Failed>,
    readers: &ReaderState,
    timing: &Timing,
    pending: bool,
) -> bool {
    let allowed = match may_start(failed, look.demand_epoch, look.retries) {
        StartLeave::No => false,
        // An event re-armed it: never held by the spacing.
        StartLeave::Retry(_) => true,
        // A loop that died by itself is re-armed by the user only: a demand
        // the window's hiding re-armed starts nothing for a reader.
        StartLeave::Demand if !look.shown => {
            let died = failed.is_some_and(|failed| failed.ended == Ended::ByItself);
            let spacing = timing.reader_start_spacing;
            !died && reader_start_due(readers.last_reader_start, look.now, spacing)
        }
        StartLeave::Demand => true,
    };
    allowed && !pending
}

/// Makes a list of the cameras when one was asked for, or, once one ever
/// was, when a camera arrived since the last list (`device` is this turn's
/// copy of that count): asks the source with no lock held (a panic reads
/// as `None`), then stores the list and counts it in one critical section.
/// The request is cleared where it is found due, before the source is
/// asked, so a request made during the listing is served by another one.
fn list_if_due(shared: &Shared, source: &dyn LoopSource, device: u64) {
    let due = {
        let mut state = shared.lock();
        let due = state.list_asked || (state.list_ever_asked && device > state.listed_at_device);
        state.list_asked = false;
        due
    };
    if !due {
        return;
    }
    let listing = catch_unwind(AssertUnwindSafe(|| source.cameras())).unwrap_or_else(|_| {
        tracing::error!("asking the source for its list panicked");
        None
    });
    let list = listing.map(|listing| Arc::new(camera_list(listing)));
    let mut state = shared.lock();
    let old = std::mem::replace(&mut state.cameras, list);
    state.cameras_listed = state.cameras_listed.wrapping_add(1);
    state.listed_at_device = device;
    shared.announce(state);
    drop(old);
}

/// On a source that answers the count: the window's demand returning
/// (`Look::appeared`) grows the demand's epoch, so a reader's start that
/// failed while the window was not shown is tried once more when it is
/// shown; and a new reader demand (a known zero, then a known count above
/// zero) grows it, so a failed start or a release is tried again. Neither
/// re-arms a loop that ended by itself, which opened the camera and died,
/// so a count that flickers cannot reopen the camera on every edge while
/// such loops keep dying, and the window's return just after such a loop
/// died while it was not shown restarts nothing. The user's retry re-arms
/// it, and so does the window's demand ending and returning afterwards
/// (`look` grows the epoch when the window stops counting as shown, for
/// every failure). This turn uses the grown epoch. Then the last known
/// count follows `count`. On a source that answers `None` neither grows
/// it, as before reader demand existed. `died_pending`: a loop that ended
/// by itself is stopped and its camera's end is pending, so its record is
/// not written yet (`settle` writes it); it counts as died all the same,
/// or the edge would re-arm it at the end. A pending end of a released
/// loop, or of a stop made on purpose, does not count, as their records
/// do not.
fn reader_demand(
    shared: &Shared,
    readers: &mut ReaderState,
    count: ReaderCount,
    look: &mut Look,
    died_pending: bool,
) {
    let died = died_pending
        || look
            .failed
            .is_some_and(|failed| failed.ended == Ended::ByItself);
    if (look.appeared || new_reader_demand(readers.last_known, count)) && !died {
        let mut state = shared.lock();
        state.demand_epoch = state.demand_epoch.wrapping_add(1);
        look.demand_epoch = state.demand_epoch;
    }
    if let ReaderCount::Known(known) = count {
        readers.last_known = Some(known);
    }
}

/// Reads the running loop's status: a loop that ended by itself is stopped
/// and recorded as failed with the counts of this turn's look; a loop that
/// runs is asked whether a reader keeps it (on a source that answers the
/// count, by `reader_keeps`, which may release it; else by its signals),
/// and gets a retry as a reopen if it is wanted on this turn. Writes the
/// view's copy of a count the source answered. Returns whether a reader
/// keeps it, or the reader's wait does (`waits_now`), and what failed as
/// this turn knows it. Only a known reader counts for the outdated
/// choice's wait and for a reopen: a loop only the wait keeps gets no
/// reopen, and its retries are kept for the next turn a reader is known.
fn look_at_running(
    shared: &Shared,
    turn: &mut Turn<'_>,
    look: &Look,
    count: Option<ReaderCount>,
) -> (bool, Option<Failed>) {
    let Some(running) = turn.current.take() else {
        copy_readers(shared, count, None, None, look.now);
        return (false, look.failed);
    };
    let status = running.handle.status();
    remember_published(shared, &status);
    let running = match end_if_over(shared, running, &status, look, count, turn.pending) {
        Ok(running) => running,
        Err(ended) => return (false, ended.or(look.failed)),
    };
    let kept = kept_by_a_reader(shared, running, look, count, turn.timing, turn.pending);
    let (mut running, kept) = match kept {
        Ok(kept) => kept,
        Err(released) => {
            let gone = status.detector_gone;
            let ended = released_or_gone(shared, released, gone, look, turn.pending);
            return (false, ended.or(look.failed));
        }
    };
    let waits = !kept && waits_now(shared, running.signals.as_ref(), look, count);
    let waited = outdated_wait_over(
        shared,
        &mut running,
        &status,
        look,
        count,
        kept,
        turn.timing,
    );
    // A loop that is not wanted is stopped by this same turn: no reopen.
    if waited
        || (loop_wanted(look.shown, kept) && !meet_retries(shared, &mut running, &status, look))
    {
        // Not a failure: this turn's step starts the stored choice, unless
        // the camera's end is pending (`start_allowed`).
        *turn.pending = stop(shared, running, After::Idle, Haste::Ordinary);
        copy_readers(shared, count, None, None, look.now);
        return (false, look.failed);
    }
    *turn.current = Some(running);
    (kept || waits, look.failed)
}

/// Whether a reader keeps the running loop on this turn: on a source that
/// answers `count`, by `reader_keeps`; else by the loop's signals. `Err`
/// when `reader_keeps` has it released (stopped and recorded as fed
/// nothing), with the record, or `None` while its camera's end is pending
/// in `pending` (`release`).
fn kept_by_a_reader(
    shared: &Shared,
    mut running: Current,
    look: &Look,
    count: Option<ReaderCount>,
    timing: &Timing,
    pending: &mut Option<Pending>,
) -> Result<(Current, bool), Option<Failed>> {
    let kept = match count {
        None => signals_keep(shared, running.signals.as_ref(), look.now),
        Some(count) => match reader_keeps(shared, &mut running, count, look, timing) {
            Some(kept) => kept,
            None => return Err(release(shared, running, look, count, pending)),
        },
    };
    Ok((running, kept))
}

/// Whether the reader's wait keeps a running loop no reader keeps on this
/// turn: the window is not shown (hidden, or behind the lock) and
/// `waits_for_a_reader` holds for the count the turn reads (the source's
/// `count`, else the loop's signals', a panic read as unknown) since the
/// last turn a reader was known. With the window shown the window keeps
/// the loop, and the wait is not asked; with both bounds zero nothing is
/// asked either. A count known above zero here is a reader the turn's
/// first read missed (on the path with no count, one that reconnected
/// between `keeps_loop` and this read): it keeps the loop, within the
/// unknown count's bound from the stamp.
fn waits_now(
    shared: &Shared,
    signals: &dyn LoopSignals,
    look: &Look,
    count: Option<ReaderCount>,
) -> bool {
    let waits = shared.reader_waits;
    let no_wait = waits.gone.is_zero() && waits.unknown.is_zero();
    if look.shown || no_wait || look.reader_last_known.is_none() {
        return false;
    }
    let count = count
        .or_else(|| shared.ask(|| signals.readers()))
        .unwrap_or(ReaderCount::Unknown);
    let since = look
        .reader_last_known
        .map(|at| look.now.saturating_duration_since(at));
    match ReaderFact::of(count) {
        // Bounded too: `LoopSignals` does not require `keeps_loop` to equal
        // "readers known above zero", so signals whose two answers keep
        // disagreeing would otherwise keep the loop for ever, and "the wait
        // never outlives its bound" would rest on each implementation. A
        // real reader is not cut by it: its next `keeps_loop` renews the
        // stamp.
        ReaderFact::Known => since.is_some_and(|since| since < waits.unknown),
        fact => waits_for_a_reader(fact, since, waits),
    }
}

/// `Err` with the record when `running` is over on this turn, stopped and
/// recorded as ended by itself: its output thread ended (why: the
/// detector's error when the detector was given up, else
/// [`died_because`]), or its detector was given up and the stop is due
/// ([`gone_stop_due`], timed from the first turn that saw it); the record
/// is `None` while its camera's end is pending in `pending`
/// (`ended_by_itself`). Else the loop, which runs on.
fn end_if_over(
    shared: &Shared,
    mut running: Current,
    status: &Status,
    look: &Look,
    count: Option<ReaderCount>,
    pending: &mut Option<Pending>,
) -> Result<Current, Option<Failed>> {
    let error = if !status.running {
        tracing::warn!("the frame loop ended by itself");
        match status.detector_gone {
            Some(error) => error,
            None => died_because(status),
        }
    } else if let Some(error) = status.detector_gone {
        let since = *running.detector_gone_since.get_or_insert(look.now);
        if !gone_stop_due(status.published, since, look.now) {
            return Ok(running);
        }
        tracing::warn!("the detector failed for good; the frame loop is stopped");
        error
    } else {
        return Ok(running);
    };
    Err(ended_by_itself(
        shared, running, error, look, count, pending,
    ))
}

/// Whether a loop whose detector was given up, first seen so at `since`,
/// is stopped at `now`: once the last frame a reader took is the neutral
/// frame (so no reader is left on a frame from before the failure; with
/// the detector gone every later plan is neutral), or, when nothing is
/// being taken, [`GONE_STOP_AFTER`] after `since`. Pure.
pub(crate) fn gone_stop_due(published: Option<PolicyOutput>, since: Instant, now: Instant) -> bool {
    published == Some(PolicyOutput::Neutral)
        || now.saturating_duration_since(since) >= GONE_STOP_AFTER
}

/// The record of a loop `reader_keeps` released (already stopped): as it
/// is, unless its detector was given up, which is then recorded in its
/// place as a loop that ended by itself with the detector's error, so no
/// reader re-arms a loop whose detector is dead and the window names it.
/// `released` is `None` when the release left its camera's end pending in
/// `pending`: the detector's record then replaces what that end will
/// record, so one record is kept, as one is when the end came at once.
fn released_or_gone(
    shared: &Shared,
    released: Option<Failed>,
    gone: Option<StageError>,
    look: &Look,
    pending: &mut Option<Pending>,
) -> Option<Failed> {
    let Some(error) = gone else {
        return released;
    };
    tracing::warn!("the detector failed for good; the frame loop is stopped");
    let after = After::failed(error, look, Ended::ByItself);
    match (released, pending.as_mut()) {
        (None, Some(stopped)) => {
            stopped.after = after;
            None
        }
        _ => record(shared, after),
    }
}

/// Stops a loop that ended by itself (or whose detector was given up) and
/// records it as failed with `error` and the counts of this turn's look
/// (`stop_and_record`); writes the view's copy of a count the source
/// answered. Returns the failure, or `None` while its camera's end is
/// pending.
fn ended_by_itself(
    shared: &Shared,
    running: Current,
    error: StageError,
    look: &Look,
    count: Option<ReaderCount>,
    pending: &mut Option<Pending>,
) -> Option<Failed> {
    let after = After::failed(error, look, Ended::ByItself);
    let failed = stop_and_record(shared, running, after, pending);
    copy_readers(shared, count, None, None, look.now);
    failed
}

/// Stops `running` for a failure `after` names: recorded at once when its
/// camera ended within the stop; else the end is kept in `pending` with
/// the record, which `settle` writes when it has ended. No start returned,
/// so the access the last one read stands.
fn stop_and_record(
    shared: &Shared,
    running: Current,
    after: After,
    pending: &mut Option<Pending>,
) -> Option<Failed> {
    match stop(shared, running, after, Haste::Ordinary) {
        Some(stopped) => {
            *pending = Some(stopped);
            None
        }
        None => record(shared, after),
    }
}

/// Writes the failure `after` names (`failed`), and returns it; nothing for
/// a stop made on purpose.
fn record(shared: &Shared, after: After) -> Option<Failed> {
    match after {
        After::Idle => None,
        After::Failed {
            error,
            epoch,
            ended,
            retries,
        } => Some(failed(shared, error, epoch, ended, retries, None, None)),
    }
}

/// Moves the wait of a healthy loop on an outdated choice that only the
/// shown window keeps, on every turn: it begins at the first turn on which
/// all of that holds with a known count of no reader, and ends on any turn
/// on which one of them does not (an unknown count, a reader, a standing
/// capture error, the window not shown, the choice no longer outdated).
/// True, logged once, when it has lasted `timing.outdated_replace_after`:
/// the loop is to be replaced as `OnError::Replace` replaces one.
fn outdated_wait_over(
    shared: &Shared,
    running: &mut Current,
    status: &Status,
    look: &Look,
    count: Option<ReaderCount>,
    kept: bool,
    timing: &Timing,
) -> bool {
    let alone = look.camera_outdated
        && look.shown
        && status.capture_standing.is_none()
        && !kept
        && known_no_reader(shared, running, count);
    running.no_reader_since = alone.then(|| running.no_reader_since.unwrap_or(look.now));
    let over = running.no_reader_since.is_some_and(|since| {
        look.now.saturating_duration_since(since) >= timing.outdated_replace_after
    });
    if over {
        tracing::info!("the loop on an outdated camera choice is replaced");
    }
    over
}

/// Whether nobody reads Garim Camera, by a known count: the source's own
/// `count` when it answers one (never the window's copy, which a loop that
/// feeds nothing turns into unknown), else the loop's signals. An unknown
/// count, or a panic, is not a zero.
fn known_no_reader(shared: &Shared, running: &Current, count: Option<ReaderCount>) -> bool {
    let count = count.or_else(|| shared.ask(|| running.signals.readers()));
    count == Some(ReaderCount::Known(0))
}

/// Gives a wanted loop what this turn's retries mean for it: a healthy one
/// uses up the user's press (events are kept); one standing on a capture
/// error, or silent for long ([`pipeline::SILENT_RUN`]), gets what
/// `on_standing_error` says. False when it is to be replaced.
fn meet_retries(shared: &Shared, running: &mut Current, status: &Status, look: &Look) -> bool {
    // A camera silent for long, with no error standing, is met as one
    // standing on a timeout: a kind only the user's retry fits.
    let silent = status.capture_silent_run >= SILENT_RUN;
    let standing = status
        .capture_standing
        .or(silent.then_some(CaptureErrorKind::Timeout));
    match standing {
        Some(kind) => match on_standing_error(look, running.reopen_seen) {
            OnError::Forward => forward_retry(shared, running, kind, look.retries),
            OnError::Leave => {}
            OnError::Replace => return false,
        },
        None => running.reopen_seen.user = look.retries.user,
    }
    true
}

/// What a wanted loop standing on a capture error gets on this turn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OnError {
    /// A retry that fits the error, as a reopen (`forward_retry`).
    Forward,
    /// Nothing, and the counts it saw stay as they are.
    Leave,
    /// It is stopped, with no failure recorded, for a fresh start.
    Replace,
}

/// The camera-choice rule for a loop standing on a capture error that last
/// saw the counts `seen`: on the stored choice, retries are forwarded as
/// before; on an outdated one, nothing reaches it, except that the user's
/// retry made since it last saw one, with the window shown, replaces it.
/// So no event reopens the camera of a choice the user left, and the
/// replacement happens only with the window on screen.
fn on_standing_error(look: &Look, seen: Retries) -> OnError {
    if !look.camera_outdated {
        OnError::Forward
    } else if look.shown && look.retries.grew_since(seen, RetryCause::User) {
        OnError::Replace
    } else {
        OnError::Leave
    }
}

/// Whether a reader keeps `running`, on a source that answers `count`:
/// while it feeds or is within the start allowance, exactly when the count
/// asks for a loop (an unknown one does not, so the turn stops it
/// plainly unless the reader's wait keeps it). `None` when it is to be
/// released: it fed nothing for longer than the allowance, the window is
/// not shown and only the count asks for it. Moves its not-feeding timer by
/// the session, and writes the view's copy with the session's overrides,
/// and, when the count keeps it, this turn as the last a reader was known.
fn reader_keeps(
    shared: &Shared,
    running: &mut Current,
    count: ReaderCount,
    look: &Look,
    timing: &Timing,
) -> Option<bool> {
    let session = shared
        .ask(|| running.signals.session())
        .unwrap_or(SessionState::Unknown);
    match session {
        SessionState::Owner | SessionState::NotOwner => running.not_feeding_since = None,
        SessionState::NotFeeding | SessionState::NotStarted | SessionState::DriverAbsent => {
            running.not_feeding_since.get_or_insert(look.now);
        }
        SessionState::Unknown => {}
    }
    let not_feeding_for = running
        .not_feeding_since
        .map(|since| look.now.saturating_duration_since(since));
    let wants = reader_wants(count);
    let stalled = feed(session, not_feeding_for, timing.start_allowance) == Feed::Stalled;
    if stalled && wants && !look.shown {
        return None;
    }
    copy_readers(
        shared,
        Some(count),
        Some(session),
        wants.then_some(look.now),
        look.now,
    );
    Some(wants)
}

/// Stops a loop a reader kept that fed nothing, and records it as a failed
/// start of this turn's epoch, so the standing count does not open the
/// camera again; it is re-armed as a failed start is. No access is read: a
/// release passes none, and the stored one stands. `None` while its
/// camera's end is pending (`stop_and_record`).
fn release(
    shared: &Shared,
    running: Current,
    look: &Look,
    count: ReaderCount,
    pending: &mut Option<Pending>,
) -> Option<Failed> {
    tracing::warn!("the frame loop fed Garim Camera nothing and was released");
    let after = After::failed(NOT_FED, look, Ended::Released);
    let failed = stop_and_record(shared, running, after, pending);
    copy_readers(shared, Some(count), None, None, look.now);
    failed
}

/// Writes the view's copy of the count a source answered; nothing for a
/// source that answers `None`, whose view asks the loop's signals. With a
/// running loop's `session`, the two values the loop's signals give the
/// window: no driver reads as nobody reading, which keeps the "Garim Camera
/// missing" row; a loop that feeds nothing reads as unknown. With
/// `reader_known_at` (a running loop a reader keeps on this turn), writes
/// it as the last turn a reader was known, in the same critical section.
/// `now` is the turn's clock, kept with the copy as the time it was taken.
fn copy_readers(
    shared: &Shared,
    count: Option<ReaderCount>,
    session: Option<SessionState>,
    reader_known_at: Option<Instant>,
    now: Instant,
) {
    let Some(count) = count else {
        return;
    };
    let shown = match session {
        Some(SessionState::DriverAbsent) => ReaderCount::Known(0),
        Some(SessionState::NotFeeding | SessionState::NotStarted) => ReaderCount::Unknown,
        _ => count,
    };
    let mut state = shared.lock();
    state.readers_copy = Some(shown);
    state.readers_copy_at = Some(now);
    if reader_known_at.is_some() {
        state.reader_last_known = reader_known_at;
    }
}

/// Calls the loop's `reopen` once, with the lock released, when a retry
/// that fits a standing capture error of `kind` counted up since the loop
/// last saw one. A panic is logged once per loop (no payload); the keeper
/// goes on. The keeper never stops a loop for a capture error.
fn forward_retry(shared: &Shared, running: &mut Current, kind: CaptureErrorKind, retries: Retries) {
    let Some(reopen) = running.reopen.as_mut() else {
        return;
    };
    let Some(cause) = reopen_cause(kind, running.reopen_seen, retries) else {
        return;
    };
    running.reopen_seen = retries;
    let called = catch_unwind(AssertUnwindSafe(|| reopen(cause)));
    if called.is_err() && !shared.reopen_panic_logged.swap(true, Ordering::Relaxed) {
        tracing::error!("asking the camera to reopen panicked");
    }
}

/// Every turn hands the running loop its settings by the turn's fresh
/// reading `now` (`hand`): this catches what no call announces, the
/// lapse of the lease and of the stall bound. The calls that change the
/// answer (`Keeper::shown`, `Keeper::not_shown`, `Keeper::set_locked`,
/// `Keeper::set_tray_present`, `Keeper::set_settings`) hand it themselves;
/// all of them do it under the keeper's lock, so an older value never
/// follows a newer one.
fn apply_pending_settings(shared: &Shared, now: Instant) {
    let mut state = shared.lock();
    hand(&mut state, shared, now);
}

/// Whose demand a start still answers when it begins.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Carrier {
    Window,
    Reader,
}

/// The turn's decision to start, asked again under the lock at `now`: the
/// window carries it if the turn saw it shown (`shown`) and it is shown
/// still (`shown_now`, the look's own rule); else a reader carries it if
/// the turn counted one (`by_a_reader`) and reader starts are still
/// allowed and the screen not locked, the conditions the turn read.
/// A start a reader carries because the window hid is not held again by
/// the reader starts' spacing or by the rule that a reader does not
/// restart a loop that ended by itself: the turn decided it under the
/// window's leave, and without this check it would have begun anyway. It
/// is stamped as a reader's start, so the spacing runs from it.
fn still_wanted(
    state: &State,
    shared: &Shared,
    now: Instant,
    shown: bool,
    by_a_reader: bool,
) -> Option<Carrier> {
    if shown && shown_now(state, shared, now) {
        Some(Carrier::Window)
    } else if by_a_reader && state.reader_starts_allowed && !state.locked {
        Some(Carrier::Reader)
    } else {
        None
    }
}

/// Whether a start under way is to be given up, asked under the lock at
/// `now` at each step the source can leave it at (`LoopSource::start_while`):
/// always once Garim is quitting; never otherwise when the start's turn
/// counted a reader (`reader_counted`), also with reader starts not allowed,
/// since a running loop is kept for a counted reader whatever that switch
/// says, and a start is not taken from a reader that a loop would not be;
/// else when the window does not count as shown (`shown_now`: also while
/// locked). True means give up.
fn give_up_rule(state: &State, shared: &Shared, now: Instant, reader_counted: bool) -> bool {
    if state.quit {
        return true;
    }
    if reader_counted {
        return false;
    }
    !shown_now(state, shared, now)
}

/// Starts a loop with the current settings and publishes it to the window
/// in one critical section (`Running`); after a start that gave no loop,
/// records why it failed, or that it was given up, with what it left
/// behind (`not_started`: `Left` while that has not ended, else
/// `Nothing`). The retry counts and the camera choice are copied in the
/// same critical section as the settings, before the source is called, so
/// a retry or a choice made during the start re-arms it once it failed.
/// The source is told the choice (`LoopSource::set_camera`) right before
/// `start_while`; a panic of either is the start panicking. A start a
/// reader carries is stamped in `last_reader_start` (the clock read before
/// the source is called, for the spacing) and by `publish`.
///
/// The turn decided the start on `look`, a copy taken earlier, and
/// `by_a_reader`, so the same critical section that sets `Phase::Starting`
/// first asks again whether the start is still wanted (`still_wanted`).
/// If not, it returns `Nothing` and changes nothing: no failure, no
/// spacing, no phase. Since `Keeper::not_shown`, `Keeper::allow_reader_starts`
/// and `Keeper::set_locked` take the same lock, a caller that ended the
/// demand and then reads `Idle` knows that no start follows on that demand.
/// While the source runs, it may ask whether the start is still wanted:
/// each ask takes the lock for one read (`give_up_rule`, with
/// `reader_counted`, the turn's count, at the keeper's clock), and once
/// the answer was no it stays no. An `Err` returned after a no is the
/// give-up, not a failure; an `Err` before any no, and a panic, are. The
/// keeper decides by its own latch alone, never by the error's kind or by
/// what is shown when the start returns, so a real failure that the source
/// returns after it was answered no is taken as the give-up (the keeper
/// cannot tell the two apart), and the next start meets that failure again.
fn start(
    shared: &Shared,
    source: &mut dyn LoopSource,
    look: &Look,
    by_a_reader: bool,
    reader_counted: bool,
    now: &dyn Fn() -> Instant,
    last_reader_start: &mut Option<Instant>,
) -> StartOutcome {
    let epoch = look.demand_epoch;
    let (settings, retries, camera, carrier) = {
        let mut state = shared.lock();
        let at = now();
        let Some(carrier) = still_wanted(&state, shared, at, look.shown, by_a_reader) else {
            tracing::debug!("a start whose demand ended before it began was dropped");
            return StartOutcome::Nothing;
        };
        state.phase = Phase::Starting;
        state.start_error = None;
        state.started_on = None;
        // The same reading as the check above: a start the window carries
        // is given the user's settings while the tray's icon is there, one
        // a reader carries while the window is not shown the default where
        // a switch is on.
        let given = effective(
            state.settings,
            settings_in_force(&state, shared, at),
            shared.needs_shown,
        );
        debug_assert!(
            state.loop_settings.is_none(),
            "a start begins only with no loop running"
        );
        state.handed = Some(given);
        state.loop_settings = None;
        let copied = (given, state.retries, state.camera.clone(), carrier);
        shared.announce_phase(state);
        copied
    };
    let for_a_reader = carrier == Carrier::Reader;
    if for_a_reader {
        *last_reader_start = Some(now());
    }
    // Once no, no for the rest of the start: a source may ask again after
    // its answer, and a start given up halfway must not be taken up again.
    let said_no = Cell::new(false);
    let wanted = || {
        if said_no.get() {
            return false;
        }
        let give_up = {
            let state = shared.lock();
            give_up_rule(&state, shared, now(), reader_counted)
        };
        if give_up {
            said_no.set(true);
        }
        !give_up
    };
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        source.set_camera(&camera);
        source.start_while(settings, &wanted)
    }));
    // After the start: a start that waited on a prompt does not spend the
    // loop's allowance.
    let returned = now();
    // The loop already sends under what it was given: before anything else
    // (the access read runs without the lock and may take long), it gets
    // what changed during the start, the window gone, the lock, the user's
    // settings, in a short critical section of its own. `handed` still
    // holds what the start was given: nothing could store without a handle.
    if let Ok(Ok(started)) = &outcome {
        let mut state = shared.lock();
        state.loop_settings = Some(started.pipeline.settings_handle());
        hand(&mut state, shared, returned);
    }
    // Read once the start has returned, never before: a source stores
    // "pending" while it asks, so an earlier read would say the system is
    // asking on every start.
    let access = read_access(source);
    let started = match outcome {
        Ok(Ok(started)) => started,
        // A panic is a failure whatever the question said: it was not the
        // source's answer to a no.
        Ok(Err(_)) if said_no.get() => {
            tracing::info!("a start was given up: no longer wanted");
            return not_started(shared, source, None, access, now);
        }
        Ok(Err(error)) => {
            tracing::warn!(?error, "the frame loop could not be started");
            let failure = StartFailure {
                error,
                epoch,
                retries,
                camera,
            };
            return not_started(shared, source, Some(failure), access, now);
        }
        Err(_) => {
            tracing::error!("starting the frame loop panicked");
            let failure = StartFailure {
                error: KEEPER_FATAL,
                epoch,
                retries,
                camera,
            };
            return not_started(shared, source, Some(failure), access, now);
        }
    };
    let reader_known_at = for_a_reader.then_some(returned);
    StartOutcome::Running(publish(
        shared,
        started,
        retries,
        access,
        returned,
        camera,
        reader_known_at,
    ))
}

/// What a start leaves the keeper's thread: a loop, or the end of a
/// capture process it left behind that had not exited (never both), or
/// nothing.
#[expect(
    clippy::large_enum_variant,
    reason = "made once per start and moved at once into the keeper's own slot; \
              a box would add an allocation per start for nothing"
)]
enum StartOutcome {
    Running(Current),
    Left(Pending),
    Nothing,
}

/// What a failed start records ([`write_failure`]).
struct StartFailure {
    error: StageError,
    epoch: u64,
    retries: Retries,
    /// The choice the start copied.
    camera: CameraChoice,
}

/// After a start that gave no loop, failed (`failure`) or given up
/// (`None`): asks the source what it left behind and polls that once
/// (`left_behind_by`), then in ONE critical section writes the failure,
/// the leftover's end, the phase and `access`, announced once, so that no
/// announcement says `Idle` while a capture process may still hold the
/// camera. The phase is `Stopping` while a leftover lives (an end is
/// pending; `settle` brings it to `Idle` and leaves the failure's record
/// as written), else `Idle`. Neither `begin_stopping` (it would clear the
/// failure's `started_on`) nor `finish_stop` (no loop's status exists):
/// a given-up start's `start_error` and `started_on` were cleared when it
/// began, `handed` stays as after a stop, and an earlier failure's record
/// (`State::failed`) stays across a give-up.
fn not_started(
    shared: &Shared,
    source: &mut dyn LoopSource,
    failure: Option<StartFailure>,
    access: Option<Access>,
    now: &dyn Fn() -> Instant,
) -> StartOutcome {
    let left = left_behind_by(source, now());
    let mut state = shared.lock();
    match failure {
        Some(failure) => {
            write_failure(
                &mut state,
                failure.error,
                failure.epoch,
                Ended::Start,
                failure.retries,
                Some(access),
                Some(failure.camera),
            );
        }
        None => state.access = access,
    }
    state.camera_end = left.as_ref().map_or(CameraEnd::NotAwaited, |(_, end)| *end);
    state.phase = if left.is_some() {
        Phase::Stopping
    } else {
        Phase::Idle
    };
    shared.announce_phase(state);
    match left {
        Some((pending, _)) => StartOutcome::Left(pending),
        None => StartOutcome::Nothing,
    }
}

/// What the source's start left behind ([`LoopSource::left_behind`],
/// asked at `asked_at`, with no lock held), polled once at the same
/// reading: `None` when nothing was left or it has already ended; else
/// the pending end, to be settled as a stop made on purpose (the
/// failure, if any, is already recorded), with what its poll says. A
/// panic inside `left_behind` is taken as `end_of` takes one inside
/// `end`: an ending of which nothing is known, never released.
fn left_behind_by(source: &mut dyn LoopSource, asked_at: Instant) -> Option<(Pending, CameraEnd)> {
    let left =
        catch_unwind(AssertUnwindSafe(|| source.left_behind(asked_at))).unwrap_or_else(|_| {
            tracing::error!("asking what a start left behind panicked");
            let unknown: Box<dyn Ending> = Box::new(Unknown);
            Some(unknown)
        });
    let mut ending = left?;
    let first = state_of(&mut ending, asked_at);
    if matches!(first, EndState::Ended(_)) {
        return None;
    }
    let pending = Pending {
        ending,
        after: After::Idle,
        asked_at,
    };
    Some((pending, camera_end_of(first)))
}

/// What the source says of camera access, with no lock held. A read that
/// panics (logged, without its payload) reads as `None`, "cannot tell",
/// never as the value from before: a stale `Pending` would say "it starts
/// as soon as you allow" over what may be a refusal.
fn read_access(source: &dyn LoopSource) -> Option<Access> {
    let read = catch_unwind(AssertUnwindSafe(|| source.access()));
    read.unwrap_or_else(|_| {
        tracing::error!("reading the camera access panicked");
        None
    })
}

/// Hands a started loop's reader, status and signals to the window in one
/// critical section, with the access its start read, and keeps the rest on
/// the keeper's thread, its not-feeding timer begun at `returned`, and
/// `started_on`, the choice its start copied. `reader_known_at` is the last
/// turn a reader was known for the new loop: the start's return for a
/// start made for a reader (a start that waited on a prompt still gets its
/// whole wait), `None` for one made for the window.
fn publish(
    shared: &Shared,
    started: Started,
    retries: Retries,
    access: Option<Access>,
    returned: Instant,
    started_on: CameraChoice,
    reader_known_at: Option<Instant>,
) -> Current {
    let Started {
        mut pipeline,
        signals,
        camera,
        reopen,
        reopening,
    } = started;
    shared.signals_panic_logged.store(false, Ordering::Relaxed);
    shared.reopen_panic_logged.store(false, Ordering::Relaxed);
    shared
        .reopening_panic_logged
        .store(false, Ordering::Relaxed);
    let reader = pipeline.take_preview();
    let stopper = reader.as_ref().map(PreviewReader::stopper);
    let handle = pipeline.status_handle();
    let mut state = shared.lock();
    state.generation = state.generation.wrapping_add(1);
    state.status = Some(handle.clone());
    state.signals = Some(Arc::clone(&signals));
    state.reader = reader;
    state.stopper = stopper.clone();
    state.can_reopen = reopen.is_some();
    // Nothing can be unanswered where nothing could have asked.
    state.reopening = reopening.filter(|_| reopen.is_some());
    state.access = access;
    // A start that succeeded has no failure standing: a later loop's end
    // writes its own record, and an old one's retry counts must not let a
    // later reader start skip the spacing.
    state.failed = None;
    state.started_on = Some(started_on.clone());
    state.reader_last_known = reader_known_at;
    state.phase = Phase::Running;
    shared.announce_phase(state);
    Current {
        camera,
        reopen,
        pipeline,
        handle,
        stopper,
        signals,
        reopen_seen: retries,
        not_feeding_since: Some(returned),
        started_on,
        no_reader_since: None,
        detector_gone_since: None,
    }
}

/// Stops `running` on this thread. The window sees `Stopping` with the
/// camera's end awaited first; then the preview's copies end, the loop is
/// asked to stop, the camera is asked to END ([`Ends::end`], which returns
/// at once) and its ending is polled once, and only then is the loop
/// joined, so the camera goes off without waiting for the loop's threads,
/// and the loop takes the closed feed for the stop rather than a capture
/// error. The status stays readable while the join runs. After the join
/// the ending is polled once more (a close handed to another thread, as on
/// macOS, has often returned by then): ended at either poll, the stop ends
/// `Idle` and returns `None`; not ended, the phase stays `Stopping` and the
/// ending is returned as a [`Pending`] end with `after`, which the keeper's
/// thread polls on every turn and which refuses every start while it lasts.
#[must_use]
fn stop(shared: &Shared, running: Current, after: After, haste: Haste) -> Option<Pending> {
    let asked_at = (shared.now)();
    let Current {
        camera,
        reopen,
        pipeline,
        handle,
        stopper,
        signals,
        reopen_seen: _,
        not_feeding_since: _,
        started_on: _,
        no_reader_since: _,
        detector_gone_since: _,
    } = running;
    let (reader, kept_stopper, kept_signals, reopening) = begin_stopping(shared);
    if let Some(stopper) = &stopper {
        stopper.stop();
    }
    pipeline.request_stop();
    let mut ending = end_of(camera, haste, asked_at);
    tracing::info!("loop stop: the camera's end was asked");
    let first = state_of(&mut ending, (shared.now)());
    if matches!(first, EndState::Ended(_)) {
        ended_now(shared, asked_at);
    } else {
        publish_end(shared, camera_end_of(first));
    }
    drop((reader, kept_stopper, kept_signals, stopper, signals));
    drop((reopening, reopen));
    let join_ms = timed_ms(shared, || pipeline.stop());
    tracing::info!(join_ms, "loop stop: pipeline joined");
    let second = poll_after_join(shared, &mut ending, first, asked_at);
    let (kept_handle, kept_settings) = finish_stop(shared, &handle.status(), second);
    drop((kept_handle, kept_settings, handle));
    (!matches!(second, EndState::Ended(_))).then_some(Pending {
        ending,
        after,
        asked_at,
    })
}

/// `stop`'s second poll, after the join, with a fresh reading of the clock;
/// none when the first already said `Ended`.
fn poll_after_join(
    shared: &Shared,
    ending: &mut Box<dyn Ending>,
    first: EndState,
    asked_at: Instant,
) -> EndState {
    match first {
        EndState::Ended(how @ (How::ByItself | How::Terminated)) => EndState::Ended(how),
        EndState::Ending | EndState::NotEnded => {
            let now = (shared.now)();
            let second = state_of(ending, now);
            if matches!(second, EndState::Ended(_)) {
                tracing::info!(end_ms = since_ms(asked_at, now), "the camera ended");
            }
            second
        }
    }
}

/// `stop`'s last critical section, after the join, whatever the ending
/// says: keeps what a reader last took, and takes the status and the
/// settings' handle (only here, after the join: a window that goes during
/// a slow stop still reaches the loop's last pairs). With the camera ended
/// (`second`) the phase goes `Idle`, its end published with it; else the
/// phase stays `Stopping` with the ending's word, announced all the same so
/// that the window re-reads a status that is gone.
fn finish_stop(
    shared: &Shared,
    last: &Status,
    second: EndState,
) -> (Option<StatusHandle>, Option<pipeline::SettingsHandle>) {
    let mut state = shared.lock();
    if last.published.is_some() {
        state.last_published = last.published;
    }
    let taken = (state.status.take(), state.loop_settings.take());
    state.camera_end = camera_end_of(second);
    if matches!(second, EndState::Ended(_)) {
        state.phase = Phase::Idle;
    }
    shared.announce_phase(state);
    taken
}

/// What a stop takes out of the state for the window's side: the preview's
/// reader and stopper, the loop's signals and its `reopening`.
type TakenAtStop = (
    Option<PreviewReader>,
    Option<PreviewStop>,
    Option<Arc<dyn LoopSignals>>,
    Option<Reopening>,
);

/// `stop`'s first critical section: the window sees `Stopping` with the
/// camera's end awaited from now, can no longer reopen, and the state's
/// copies of the loop's handles are taken.
fn begin_stopping(shared: &Shared) -> TakenAtStop {
    let mut state = shared.lock();
    state.phase = Phase::Stopping;
    state.camera_end = CameraEnd::Awaited;
    state.can_reopen = false;
    state.started_on = None;
    state.reader_last_known = None;
    let taken = (
        state.reader.take(),
        state.stopper.take(),
        state.signals.take(),
        state.reopening.take(),
    );
    shared.announce_phase(state);
    taken
}

/// The camera ended at `stop`'s first poll: the window stops seeing its end
/// awaited, with the phase still `Stopping` while the loop is joined.
fn ended_now(shared: &Shared, asked_at: Instant) {
    let mut state = shared.lock();
    state.camera_end = CameraEnd::NotAwaited;
    shared.announce_phase(state);
    tracing::info!(
        end_ms = since_ms(asked_at, (shared.now)()),
        "the camera ended"
    );
}

/// What the surfaces say of an ending's state. Exhaustive, with no
/// wildcard arm: a state added to the capture trait must be placed here.
fn camera_end_of(state: EndState) -> CameraEnd {
    match state {
        EndState::Ending => CameraEnd::Awaited,
        EndState::NotEnded => CameraEnd::Overdue,
        EndState::Ended(How::ByItself | How::Terminated) => CameraEnd::NotAwaited,
    }
}

/// Publishes `value` as the pending end (a stop's camera, or what a start
/// left behind) when it differs from the one
/// stored: written and announced as a write of the phase (the window
/// re-reads its facts and the tray is told); otherwise nothing.
fn publish_end(shared: &Shared, value: CameraEnd) {
    let mut state = shared.lock();
    if state.camera_end != value {
        state.camera_end = value;
        shared.announce_phase(state);
    }
}

/// A stop whose camera has not ended, or a capture process a start that
/// gave no loop left behind that has not exited (with `After::Idle`: the
/// failure, if any, was recorded when the start returned): kept by the
/// keeper's thread across turns, polled on each, and no loop starts while
/// it lasts (ADR-0032).
struct Pending {
    ending: Box<dyn Ending>,
    /// What is recorded when it has ended.
    after: After,
    /// The keeper's clock at the call of `end`, for the log's `end_ms`.
    asked_at: Instant,
}

impl Pending {
    /// The stopped loop ended by itself: its record waits for the end.
    fn died(&self) -> bool {
        matches!(
            self.after,
            After::Failed {
                ended: Ended::ByItself,
                ..
            }
        )
    }
}

/// What follows a camera's end.
#[derive(Clone, Copy)]
enum After {
    /// Nothing: the loop was stopped on purpose (a stop, a replaced loop, a
    /// quit).
    Idle,
    /// The loop's failure, recorded with the counts of the turn it ended
    /// in.
    Failed {
        error: StageError,
        epoch: u64,
        ended: Ended,
        retries: Retries,
    },
}

impl After {
    /// A failure with `error` and the counts of this turn's `look`.
    fn failed(error: StageError, look: &Look, ended: Ended) -> After {
        After::Failed {
            error,
            epoch: look.demand_epoch,
            ended,
            retries: look.retries,
        }
    }
}

/// Polls the pending end at `now`, if any: not ended, its word is published
/// (`publish_end`) and it stays; ended, it is taken and settled (`settle`),
/// and the record it wrote, if any, is returned.
fn poll_pending(shared: &Shared, pending: &mut Option<Pending>, now: Instant) -> Option<Failed> {
    let mut stopped = pending.take()?;
    let state = state_of(&mut stopped.ending, now);
    if !matches!(state, EndState::Ended(_)) {
        publish_end(shared, camera_end_of(state));
        *pending = Some(stopped);
        return None;
    }
    settle(shared, stopped, now)
}

/// Finishes a stop whose camera has ended at `now`. A stop made on purpose,
/// and what a start left behind: `Idle` with the end published, in one
/// critical section, touching no record (a failed start's stands as it was
/// written). A loop's
/// failure: the end is written with no announcement of its own, and the
/// record's (`failed`) announces both, so it is one publication.
fn settle(shared: &Shared, stopped: Pending, now: Instant) -> Option<Failed> {
    tracing::info!(end_ms = since_ms(stopped.asked_at, now), "the camera ended");
    let mut state = shared.lock();
    state.camera_end = CameraEnd::NotAwaited;
    if let After::Idle = stopped.after {
        state.phase = Phase::Idle;
        shared.announce_phase(state);
        return None;
    }
    drop(state);
    record(shared, stopped.after)
}

/// The quit's end of a pending stop: polls it until the ending says
/// `Ended`, then settles it as a stop made on purpose (a failure record
/// still pending at a quit is dropped), waiting [`TICK`] between polls. No
/// bound of its own: the interface thread's [`Keeper::quit_and_wait`]
/// gives up at its own and the process may exit.
fn end_at_quit(shared: &Shared, mut pending: Option<Pending>, now: &dyn Fn() -> Instant) {
    if let Some(stopped) = pending.as_mut() {
        stopped.after = After::Idle;
    }
    while pending.is_some() {
        let _ = poll_pending(shared, &mut pending, now());
        if pending.is_some() {
            quit_wait(shared);
        }
    }
}

/// A plain timed wait, with no predicate: the main loop's wait returns at
/// once while the quit flag is set, and would spin here. A wake only
/// shortens it.
fn quit_wait(shared: &Shared) {
    let waited = shared.changed.wait_timeout(shared.lock(), TICK);
    drop(waited.unwrap_or_else(PoisonError::into_inner));
}

/// Runs `step` and returns how long it took, in whole milliseconds on the
/// keeper's clock.
fn timed_ms(shared: &Shared, step: impl FnOnce()) -> u64 {
    let began = (shared.now)();
    step();
    since_ms(began, (shared.now)())
}

/// Whole milliseconds from `began` to `now`.
fn since_ms(began: Instant, now: Instant) -> u64 {
    u64::try_from(now.saturating_duration_since(began).as_millis()).unwrap_or(u64::MAX)
}

/// Asks `camera` to end at `now` with `haste` ([`Ends::end`], which
/// returns at once). A
/// panic in that call is logged (no payload) and gives an ending of which
/// nothing is known ([`Unknown`]): the stop goes on, and the device is
/// taken as not released.
fn end_of(camera: Box<dyn Ends>, haste: Haste, now: Instant) -> Box<dyn Ending> {
    catch_unwind(AssertUnwindSafe(move || camera.end(haste, now))).unwrap_or_else(|_| {
        tracing::error!("ending the camera panicked");
        Box::new(Unknown)
    })
}

/// Asks `ending` for its state at `now`. The capture trait promises only
/// that `state` never blocks, not that it never panics, and the keeper's
/// thread must outlive a backend's fault: a panic is logged (no payload),
/// the ending is replaced by [`Unknown`] so that it is not asked again, and
/// the answer is `NotEnded`, now and for good, since a device whose close
/// is unknown is never taken as released and nothing may be opened on it.
fn state_of(ending: &mut Box<dyn Ending>, now: Instant) -> EndState {
    catch_unwind(AssertUnwindSafe(|| ending.state(now))).unwrap_or_else(|_| {
        tracing::error!("asking the camera's ending for its state panicked");
        *ending = Box::new(Unknown);
        EndState::NotEnded
    })
}

/// An ending of which nothing is known: `end` itself, or an earlier
/// `state`, panicked, so the backend's word on its close is lost. It says
/// `NotEnded` from its first poll and for good, as the capture trait says
/// of a close that panicked: the device is never taken as released.
struct Unknown;

impl Ending for Unknown {
    fn state(&mut self, _now: Instant) -> EndState {
        EndState::NotEnded
    }
}

/// Records a failed start, or a loop that ended by itself, in `epoch` with
/// the retry counts a retry must exceed to re-arm it, and with `access` in
/// the same critical section (`Some`: the access the failed start read;
/// `None`: keep the state's), and `started_on`, the choice a failed start
/// copied (`None` for a loop that ended); returns the record.
fn failed(
    shared: &Shared,
    error: StageError,
    epoch: u64,
    ended: Ended,
    retries: Retries,
    access: Option<Option<Access>>,
    started_on: Option<CameraChoice>,
) -> Failed {
    let mut state = shared.lock();
    state.phase = Phase::Idle;
    let failed = write_failure(&mut state, error, epoch, ended, retries, access, started_on);
    shared.announce_phase(state);
    failed
}

/// `failed`'s writes, with no phase and no announcement, for the caller's
/// own critical section: the record, the view's error, `started_on`, and
/// `access` as `failed` says.
fn write_failure(
    state: &mut State,
    error: StageError,
    epoch: u64,
    ended: Ended,
    retries: Retries,
    access: Option<Option<Access>>,
    started_on: Option<CameraChoice>,
) -> Failed {
    let failed = Failed {
        epoch,
        retries,
        error,
        ended,
    };
    state.start_error = Some(StartError {
        error,
        ended_by_itself: ended != Ended::Start,
    });
    state.failed = Some(failed);
    state.started_on = started_on;
    if let Some(access) = access {
        state.access = access;
    }
    failed
}

/// Keeps what a reader last took, so a loop's `None` never erases it.
fn remember_published(shared: &Shared, status: &Status) {
    if status.published.is_some() {
        shared.lock().last_published = status.published;
    }
}

/// Asks the signals whether a reader keeps the loop; a panic counts as no
/// and is logged once. It is not a start error: the loop itself runs.
/// When a reader keeps it, `now` is the last turn a reader was known.
fn signals_keep(shared: &Shared, signals: &dyn LoopSignals, now: Instant) -> bool {
    let kept = shared.ask(|| signals.keeps_loop()).unwrap_or(false);
    if kept {
        shared.lock().reader_last_known = Some(now);
    }
    kept
}

/// Why a loop that ended by itself ended: its output error, else its
/// detector's, else a fatal output error.
fn died_because(status: &Status) -> StageError {
    match (status.output, status.inference) {
        (Some(error), _) | (None, InferenceState::Failed(error)) => error,
        _ => KEEPER_FATAL,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn base() -> Instant {
        Instant::now()
    }

    /// A neutral frame taken: due at once. Any other policy, or none: due
    /// only once `GONE_STOP_AFTER` has passed since the keeper first saw
    /// the detector gone.
    #[test]
    fn gone_stop_due_table() {
        let since = base();
        let just_short = since + GONE_STOP_AFTER - Duration::from_millis(1);
        let at_bound = since + GONE_STOP_AFTER;
        assert_eq!(GONE_STOP_AFTER, Duration::from_secs(1));
        assert!(gone_stop_due(Some(PolicyOutput::Neutral), since, since));
        let others = [
            None,
            Some(PolicyOutput::Covered),
            Some(PolicyOutput::Holding),
            Some(PolicyOutput::NoPerson),
        ];
        for published in others {
            assert!(!gone_stop_due(published, since, since), "{published:?}");
            assert!(
                !gone_stop_due(published, since, just_short),
                "{published:?}"
            );
            assert!(gone_stop_due(published, since, at_bound), "{published:?}");
        }
    }

    /// The keeper holds no number for the reader's wait: a keeper built with
    /// the default timing stops a reader's loop on the first turn with no
    /// known reader; the app gives the system's bounds.
    #[test]
    fn the_default_timing_waits_for_no_reader() {
        let timing = Timing::default();
        assert_eq!(timing.reader_gone_after, Duration::ZERO);
        assert_eq!(timing.reader_unknown_after, Duration::ZERO);
    }

    /// Signals that say no reader keeps the loop, and then count one: a
    /// reader that reconnected between the two reads of a turn on the path
    /// with no count. Counts the `readers` calls.
    #[derive(Default)]
    struct Reconnected {
        readers_asked: std::sync::atomic::AtomicU64,
    }

    impl LoopSignals for Reconnected {
        fn readers(&self) -> ReaderCount {
            self.readers_asked.fetch_add(1, Ordering::SeqCst);
            ReaderCount::Known(1)
        }
        fn session(&self) -> SessionState {
            SessionState::Owner
        }
        fn keeps_loop(&self) -> bool {
            false
        }
    }

    /// A turn's look with the window not shown, at `now`, with `stamp` as
    /// the last turn a reader was known.
    fn hidden_look(now: Instant, stamp: Option<Instant>) -> Look {
        Look {
            camera_outdated: false,
            shown: false,
            appeared: false,
            now,
            demand_epoch: 0,
            failed: None,
            retries: Retries::default(),
            reader_starts_allowed: true,
            locked: false,
            quit: false,
            reader_last_known: stamp,
        }
    }

    fn shared_with(waits: ReaderWaits) -> Shared {
        Shared {
            reader_waits: waits,
            ..Shared::new(crate::settings::UserSettings::default().pipeline(false))
        }
    }

    const WAITS: ReaderWaits = ReaderWaits {
        gone: Duration::from_secs(2),
        unknown: Duration::from_secs(6),
    };

    /// `look_at_running` keeps the loop when `signals_keep || waits_now`:
    /// here the first read says no reader and the second counts one, which
    /// is a reader, so the turn keeps the loop; but only within the unknown
    /// bound from the stamp, since signals whose two answers keep
    /// disagreeing must not keep it for ever.
    #[test]
    fn a_reader_counted_between_the_two_reads_on_the_path_with_no_count_keeps_the_loop() {
        let shared = shared_with(WAITS);
        let signals = Reconnected::default();
        let now = base();
        assert!(!signals_keep(&shared, &signals, now));
        let ago = |by: Duration| now.checked_sub(by).expect("a stamp in the past");
        let recent = hidden_look(now, Some(ago(Duration::from_secs(1))));
        assert!(waits_now(&shared, &signals, &recent, None), "recent");
        let old = hidden_look(now, Some(ago(WAITS.unknown)));
        assert!(!waits_now(&shared, &signals, &old, None), "past the bound");
    }

    /// With both bounds zero the wait asks the signals nothing: the turn's
    /// calls are as with no wait at all.
    #[test]
    fn zero_bounds_ask_the_signals_nothing_for_the_wait() {
        let shared = shared_with(ReaderWaits::default());
        let signals = Reconnected::default();
        let now = base();
        assert!(!waits_now(
            &shared,
            &signals,
            &hidden_look(now, Some(now)),
            None
        ));
        assert_eq!(signals.readers_asked.load(Ordering::SeqCst), 0);
    }

    /// Each count has its own bound, the bound itself is past it, a known
    /// reader or no reader ever known is never a wait, and zero bounds wait
    /// for nothing.
    #[test]
    fn the_wait_holds_strictly_within_the_bound_for_what_the_count_reads() {
        let waits = ReaderWaits {
            gone: Duration::from_secs(2),
            unknown: Duration::from_secs(6),
        };
        let at = |secs: u64| Some(Duration::from_secs(secs));
        let nanos = Duration::from_nanos(1);
        for (fact, bound) in [
            (ReaderFact::Zero, waits.gone),
            (ReaderFact::Unknown, waits.unknown),
        ] {
            assert!(
                waits_for_a_reader(fact, Some(bound - nanos), waits),
                "{fact:?}"
            );
            assert!(!waits_for_a_reader(fact, Some(bound), waits), "{fact:?}");
            assert!(!waits_for_a_reader(fact, None, waits), "{fact:?}");
            assert!(
                !waits_for_a_reader(fact, at(0), ReaderWaits::default()),
                "{fact:?}"
            );
        }
        assert!(waits_for_a_reader(ReaderFact::Unknown, at(3), waits));
        assert!(!waits_for_a_reader(ReaderFact::Zero, at(3), waits));
        assert!(!waits_for_a_reader(ReaderFact::Known, at(0), waits));
    }

    #[test]
    fn the_window_counts_as_shown_only_within_the_lease() {
        let pass = base();
        assert!(window_shown(Some(pass), pass, PASS_LEASE));
        assert!(window_shown(Some(pass), pass + PASS_LEASE, PASS_LEASE));
        assert!(!window_shown(
            Some(pass),
            pass + PASS_LEASE + Duration::from_nanos(1),
            PASS_LEASE
        ));
        assert!(!window_shown(None, pass, PASS_LEASE));
        let later = pass + Duration::from_secs(5);
        assert!(
            window_shown(Some(later), pass, PASS_LEASE),
            "a now before the pass"
        );
    }

    /// One step of a sequence the stall rule is driven through; times are
    /// milliseconds after one base instant.
    #[derive(Clone, Copy, Debug)]
    enum PassEvent {
        Alive(u64),
        Drawn(u64),
        NotShown,
        /// A look at this time, and whether the window must count as shown.
        Look(u64, bool),
    }

    const LEASE_MS: u64 = 1_000;
    const BOUND_MS: u64 = 60_000;

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    /// `Alive` then `Drawn` at each time, as a full pass reports them.
    fn full_passes(times: impl IntoIterator<Item = u64>) -> Vec<PassEvent> {
        times
            .into_iter()
            .flat_map(|t| [PassEvent::Alive(t), PassEvent::Drawn(t)])
            .collect()
    }

    fn logic_passes(times: impl IntoIterator<Item = u64>) -> Vec<PassEvent> {
        times.into_iter().map(PassEvent::Alive).collect()
    }

    fn pass_rows() -> Vec<(&'static str, Vec<PassEvent>)> {
        use PassEvent::{Alive, Drawn, Look, NotShown};
        let steady: Vec<PassEvent> = (0..40)
            .flat_map(|k| [Alive(k * 33), Drawn(k * 33 + 1), Look(k * 33 + 2, true)])
            .collect();
        let mut alive_only = vec![Drawn(0)];
        for t in [250, 500, 750, 1_000, 1_249] {
            alive_only.extend([Alive(t), Look(t, true)]);
        }
        alive_only.extend([Alive(1_250), Look(1_250, false)]);
        let mut resumed = vec![Drawn(0)];
        resumed.extend(logic_passes([16_000, 16_250, 16_500, 16_750]));
        resumed.extend([Look(16_750, true), Alive(17_000), Look(17_000, false)]);
        resumed.extend([Drawn(17_010), Look(17_010, true)]);
        let mut released_then_stall = vec![Drawn(0)];
        released_then_stall.extend(logic_passes([250, 500, 750, 1_000, 1_250]));
        released_then_stall.extend([Look(1_250, false), Alive(20_000), Look(20_000, false)]);
        released_then_stall.extend([Alive(20_250), Look(20_250, false)]);
        let mut exact_gap = vec![Drawn(0), Alive(100), Alive(1_100), Look(1_100, true)];
        exact_gap.extend([Alive(1_600), Alive(2_099), Look(2_099, true)]);
        exact_gap.extend([Alive(2_100), Look(2_100, false)]);
        let mut nine_tenths = vec![Drawn(0)];
        nine_tenths.extend(logic_passes([100, 400, 700, 1_000]));
        nine_tenths.extend([Look(10_000, true), Alive(10_000), Look(10_001, true)]);
        let mut after_drawn_stall = full_passes([0]);
        after_drawn_stall.extend([Look(16_000, true), Look(60_000, true)]);
        after_drawn_stall.push(Look(60_001, false));
        let mut past_bound = full_passes([0]);
        past_bound.extend([Look(60_001, false), Alive(60_001), Look(60_001, false)]);
        past_bound.extend([Alive(60_250), Look(60_250, false), Drawn(60_300)]);
        past_bound.push(Look(60_300, true));
        // Passes that draw nothing, a lease or more apart: each gap starts
        // the span again, so only the bound since the drawn pass ends it.
        let mut sparse = vec![Drawn(0)];
        sparse.extend(logic_passes([500, 1_500, 2_000, 3_000]));
        sparse.push(Look(3_000, true));
        sparse.extend(logic_passes((4..=60).map(|s| s * 1_000)));
        // A look past the bound before the next pass: not shown by the
        // predicate alone, with no pass to latch it.
        sparse.extend([Look(60_000, true), Look(60_999, false)]);
        sparse.extend([Alive(61_000), Look(61_000, false)]);
        let mut after_sparse = sparse.clone();
        after_sparse.extend([Alive(61_500), Look(61_500, false)]);
        after_sparse.extend([Alive(63_000), Look(63_000, false)]);
        vec![
            ("steady drawing", steady),
            ("alive, not drawn, every 0.25 s", alive_only),
            ("a stall after a drawn pass", after_drawn_stall),
            (
                "a stall after one logic pass",
                vec![
                    Drawn(0),
                    Alive(30),
                    Look(16_030, true),
                    Alive(16_030),
                    Look(16_031, true),
                    Drawn(16_040),
                    Look(16_041, true),
                ],
            ),
            ("0.9 s alive, a stall, a logic pass", nine_tenths),
            (
                "resume with three logic passes 0.25 s apart",
                vec![
                    Drawn(0),
                    Alive(16_000),
                    Alive(16_250),
                    Alive(16_500),
                    Look(16_500, true),
                    Drawn(16_510),
                    Look(16_510, true),
                ],
            ),
            ("logic passes for over a lease after a resume", resumed),
            ("released, a stall, logic passes", released_then_stall),
            ("nothing for longer than the bound", past_bound),
            ("a gap of exactly the lease resets the span", exact_gap),
            (
                "not shown, then alive",
                vec![
                    Drawn(0),
                    NotShown,
                    Look(0, false),
                    Alive(10),
                    Look(10, false),
                    Drawn(20),
                    Look(20, true),
                ],
            ),
            (
                "a now before the drawn pass counts as zero elapsed",
                vec![Drawn(5_000), Look(1_000, true)],
            ),
            (
                "nothing recorded",
                vec![Look(0, false), Alive(0), Look(0, false)],
            ),
            ("sparse passes that draw nothing, past the bound", sparse),
            ("a pass after the sparse passes' release", after_sparse),
            (
                "a release by the bound holds for a look dated before its pass",
                vec![Drawn(0), Alive(30_000), Alive(61_000), Look(30_000, false)],
            ),
        ]
    }

    fn apply(passes: Passes, event: PassEvent, base: Instant) -> Passes {
        let (lease, bound) = (
            Duration::from_millis(LEASE_MS),
            Duration::from_millis(BOUND_MS),
        );
        match event {
            PassEvent::Alive(t) => passes.alive(at(base, t), lease, bound),
            PassEvent::Drawn(t) => passes.drawn(at(base, t)),
            PassEvent::NotShown => passes.not_shown(),
            PassEvent::Look(..) => passes,
        }
    }

    #[test]
    fn passes_table() {
        let base = base();
        let bound = Duration::from_millis(BOUND_MS);
        for (row, events) in pass_rows() {
            let mut passes = Passes::default();
            for (index, event) in events.iter().enumerate() {
                if let PassEvent::Look(t, expected) = *event {
                    let shown = window_shown_through_stalls(passes, at(base, t), bound);
                    assert_eq!(
                        shown, expected,
                        "{row}: event {index} {event:?}, {passes:?}"
                    );
                }
                passes = apply(passes, *event, base);
            }
        }
    }

    /// `not_shown` forgets the drawn pass, the span and the release, and
    /// keeps the time of the last pass. Not observable through the
    /// predicate (only `drawn` shows the window again, and it clears both
    /// too), so pinned on the value.
    #[test]
    fn not_shown_forgets_the_span_and_the_release() {
        let base = base();
        let released = Passes {
            last_drawn: Some(base),
            last_any: Some(at(base, 1_250)),
            alive_since: Some(at(base, 250)),
            released: true,
        };
        let expected = Passes {
            last_any: Some(at(base, 1_250)),
            ..Passes::default()
        };
        assert_eq!(released.not_shown(), expected);
    }

    /// The window's own reports in a random order, with gaps from none to
    /// past the bound, and sometimes dated before the latest one.
    #[derive(Clone, Copy, Debug)]
    enum Report {
        Alive,
        Drawn,
        NotShown,
        Look,
    }

    fn report() -> impl Strategy<Value = Report> {
        prop_oneof![
            Just(Report::Alive),
            Just(Report::Drawn),
            Just(Report::NotShown),
            Just(Report::Look),
        ]
    }

    /// A gap in milliseconds for `choice`, with `raw` picking inside a range.
    fn gap_ms(choice: u8, raw: u64, lease: u64, bound: u64) -> u64 {
        match choice {
            0 => 0,
            1 => 1 + raw % lease,
            2 => lease,
            3 => lease + 1 + raw % (bound - lease + 1),
            4 => bound,
            5 => bound + 1,
            _ => bound + 1 + raw % bound,
        }
    }

    type Steps = Vec<(Report, u8, u64, bool)>;

    fn steps() -> impl Strategy<Value = Steps> {
        proptest::collection::vec(
            (
                report(),
                0u8..7,
                any::<u64>(),
                proptest::bool::weighted(0.1),
            ),
            0..60,
        )
    }

    proptest! {
        /// Where the stall rule says not shown after a drawn pass, the lease
        /// says so too: the drawn pass is at least a lease old. Dates only
        /// go forward, as the keeper's clock does.
        #[test]
        fn the_stall_rule_never_releases_where_the_lease_keeps(
            steps in steps(),
            bound_ms in LEASE_MS..=4 * BOUND_MS,
        ) {
            let base = base();
            let (lease, bound) = (Duration::from_millis(LEASE_MS), Duration::from_millis(bound_ms));
            let (mut passes, mut clock) = (Passes::default(), 0u64);
            for (report, choice, raw, _) in steps {
                clock += gap_ms(choice, raw, LEASE_MS, bound_ms);
                let now = at(base, clock);
                passes = match report {
                    Report::Alive => passes.alive(now, lease, bound),
                    Report::Drawn => passes.drawn(now),
                    Report::NotShown => passes.not_shown(),
                    Report::Look => passes,
                };
                if let Some(drawn) = passes.last_drawn
                    && !window_shown_through_stalls(passes, now, bound)
                {
                    prop_assert!(now.saturating_duration_since(drawn) >= lease, "{passes:?}");
                }
            }
        }

        #[test]
        fn the_stall_rules_invariants(
            steps in steps(),
            bound_ms in LEASE_MS..=4 * BOUND_MS,
        ) {
            let base = base();
            let (lease, bound) = (Duration::from_millis(LEASE_MS), Duration::from_millis(bound_ms));
            let (mut passes, mut clock) = (Passes::default(), 0u64);
            // Whether a drawn pass came since the last `not_shown` and since
            // the state was last released.
            let (mut drawn_since_hidden, mut drawn_since_released) = (false, true);
            for (report, choice, raw, backwards) in steps {
                let gap = gap_ms(choice, raw, LEASE_MS, bound_ms);
                let date = if backwards { clock.saturating_sub(gap) } else { clock + gap };
                clock = clock.max(date);
                let now = at(base, date);
                let before = passes;
                passes = match report {
                    Report::Alive => passes.alive(now, lease, bound),
                    Report::Drawn => passes.drawn(now),
                    Report::NotShown => passes.not_shown(),
                    Report::Look => passes,
                };
                match report {
                    Report::Alive => prop_assert_eq!(passes.last_drawn, before.last_drawn),
                    Report::Drawn => {
                        (drawn_since_hidden, drawn_since_released) = (true, true);
                        prop_assert!(window_shown_through_stalls(passes, now, bound));
                    }
                    Report::NotShown => drawn_since_hidden = false,
                    Report::Look => {}
                }
                if passes.released {
                    drawn_since_released = false;
                }
                let shown = window_shown_through_stalls(passes, now, bound);
                if shown {
                    prop_assert!(drawn_since_hidden && drawn_since_released, "{passes:?}");
                    let undrawn = passes.last_drawn.map(|d| now.saturating_duration_since(d));
                    prop_assert!(undrawn.is_some_and(|gap| gap <= bound), "{passes:?}");
                }
            }
        }
    }

    #[test]
    fn the_camera_runs_only_while_shown_or_kept_by_a_reader() {
        for (shown, kept, wanted) in [
            (false, false, false),
            (false, true, true),
            (true, false, true),
            (true, true, true),
        ] {
            assert_eq!(loop_wanted(shown, kept), wanted, "{shown} {kept}");
        }
    }

    #[test]
    fn the_camera_stops_when_no_pass_renews_the_lease() {
        let pass = base();
        let shown = window_shown(Some(pass), pass + PASS_LEASE + TICK, PASS_LEASE);
        assert!(!shown);
        let wanted = loop_wanted(shown, false);
        assert_eq!(step(wanted, shown, true, true), Step::Stop);
    }

    #[test]
    fn a_reader_keeps_the_loop_but_ends_the_preview_demand() {
        let wanted = loop_wanted(false, true);
        assert_eq!(step(wanted, false, true, true), Step::EndPreviewDemand);
    }

    fn failed_in(epoch: u64, error: StageError, ended: Ended) -> Failed {
        Failed {
            epoch,
            retries: Retries::default(),
            error,
            ended,
        }
    }

    fn one_more(cause: RetryCause) -> Retries {
        let mut retries = Retries::default();
        retries.add(cause);
        retries
    }

    fn allows(leave: StartLeave) -> bool {
        leave != StartLeave::No
    }

    #[test]
    fn a_failed_start_is_not_tried_again_until_the_demand_returns() {
        let none = Retries::default();
        let failed = failed_in(3, KEEPER_FATAL, Ended::Start);
        assert_eq!(may_start(Some(&failed), 3, none), StartLeave::No);
        assert_eq!(may_start(Some(&failed), 4, none), StartLeave::Demand);
        assert_eq!(may_start(None, 3, none), StartLeave::Demand);
        assert_eq!(
            step(true, true, false, allows(may_start(Some(&failed), 3, none))),
            Step::Nothing
        );
        assert_eq!(
            step(true, true, false, allows(may_start(Some(&failed), 4, none))),
            Step::Start
        );
    }

    const CAUSES: [RetryCause; 3] = [RetryCause::Permission, RetryCause::Device, RetryCause::User];

    const KINDS: [CaptureErrorKind; 8] = [
        CaptureErrorKind::Permission,
        CaptureErrorKind::NoCamera,
        CaptureErrorKind::NotFound,
        CaptureErrorKind::Busy,
        CaptureErrorKind::FormatNotOffered,
        CaptureErrorKind::Timeout,
        CaptureErrorKind::Other,
        CaptureErrorKind::ProcessNotStarted,
    ];

    const OTHER_STAGES: [Stage; 6] = [
        Stage::Detect,
        Stage::Track,
        Stage::Segment,
        Stage::Pose,
        Stage::Render,
        Stage::Output,
    ];

    const RECOVERIES: [Recovery; 5] = [
        Recovery::Retry,
        Recovery::Restart,
        Recovery::WaitForUser,
        Recovery::WaitForDevice,
        Recovery::Fatal,
    ];

    /// The table of the design, row by row: (permission, device, user).
    fn expected_row(stage: Stage) -> (bool, bool, bool) {
        match stage {
            Stage::Capture(CaptureErrorKind::Permission) => (true, false, true),
            Stage::Capture(CaptureErrorKind::NoCamera | CaptureErrorKind::NotFound) => {
                (true, true, true)
            }
            Stage::Capture(
                CaptureErrorKind::Busy
                | CaptureErrorKind::FormatNotOffered
                | CaptureErrorKind::Timeout
                | CaptureErrorKind::Other
                | CaptureErrorKind::ProcessNotStarted,
            ) => (false, false, true),
            Stage::Detect
            | Stage::Track
            | Stage::Segment
            | Stage::Pose
            | Stage::Render
            | Stage::Output => (false, false, true),
        }
    }

    fn every_error() -> impl Iterator<Item = StageError> {
        let stages = KINDS.map(Stage::Capture).into_iter().chain(OTHER_STAGES);
        stages.flat_map(|stage| RECOVERIES.map(|recovery| StageError { stage, recovery }))
    }

    #[test]
    fn rearms_table() {
        for error in every_error() {
            let row = (
                rearms(&error, RetryCause::Permission),
                rearms(&error, RetryCause::Device),
                rearms(&error, RetryCause::User),
            );
            assert_eq!(row, expected_row(error.stage), "{error:?}");
        }
        // A start that panicked is recorded as this error: the user only.
        assert_eq!(
            CAUSES.map(|cause| rearms(&KEEPER_FATAL, cause)),
            [false, false, true]
        );
    }

    const ENDINGS: [Ended; 3] = [Ended::Start, Ended::ByItself, Ended::Released];

    #[test]
    fn a_failed_start_may_start_again_for_a_new_demand_or_a_cause_that_rearms_it() {
        let none = Retries::default();
        for error in every_error() {
            for ended in ENDINGS {
                let failed = failed_in(3, error, ended);
                let case = format!("{error:?}, {ended:?}");
                assert_eq!(may_start(Some(&failed), 3, none), StartLeave::No, "{case}");
                assert_eq!(
                    may_start(Some(&failed), 4, none),
                    StartLeave::Demand,
                    "{case}"
                );
                for cause in CAUSES {
                    let expected = if ended == Ended::ByItself {
                        cause == RetryCause::User
                    } else {
                        rearms(&error, cause)
                    };
                    let grown = one_more(cause);
                    assert_eq!(
                        allows(may_start(Some(&failed), 3, grown)),
                        expected,
                        "{case}, {cause:?}"
                    );
                    // Counts equal to those kept re-arm nothing.
                    let seen = Failed {
                        retries: grown,
                        ..failed
                    };
                    assert_eq!(
                        may_start(Some(&seen), 3, grown),
                        StartLeave::No,
                        "{case}, {cause:?}"
                    );
                }
            }
        }
    }

    /// Every combination of grown causes, with and without a new epoch:
    /// the cause that re-arms is named, the user's first, then a
    /// permission answer, then a camera that arrived; a re-arming cause
    /// wins over a new epoch.
    #[test]
    fn start_leave_table() {
        // A "no camera" start is re-armed by all three causes.
        let failed = failed_in(
            3,
            StageError::capture(CaptureErrorKind::NoCamera),
            Ended::Start,
        );
        for mask in 0..8_u8 {
            let retries = Retries {
                user: u64::from(mask & 1),
                permission: u64::from(mask >> 1 & 1),
                device: u64::from(mask >> 2 & 1),
            };
            let named = if retries.user > 0 {
                Some(RetryCause::User)
            } else if retries.permission > 0 {
                Some(RetryCause::Permission)
            } else if retries.device > 0 {
                Some(RetryCause::Device)
            } else {
                None
            };
            for epoch in [3, 4] {
                let expected = match (named, epoch) {
                    (Some(cause), _) => StartLeave::Retry(cause),
                    (None, 4) => StartLeave::Demand,
                    (None, _) => StartLeave::No,
                };
                assert_eq!(
                    may_start(Some(&failed), epoch, retries),
                    expected,
                    "{retries:?}, epoch {epoch}"
                );
            }
        }
        // A cause that does not re-arm the failure leaves the epoch's word.
        let busy = failed_in(3, StageError::capture(CaptureErrorKind::Busy), Ended::Start);
        let device = one_more(RetryCause::Device);
        assert_eq!(may_start(Some(&busy), 4, device), StartLeave::Demand);
        assert_eq!(may_start(Some(&busy), 3, device), StartLeave::No);
        // A loop that ended by itself: the user only.
        let died = failed_in(
            3,
            StageError::capture(CaptureErrorKind::NoCamera),
            Ended::ByItself,
        );
        let all = Retries {
            user: 1,
            permission: 1,
            device: 1,
        };
        assert_eq!(
            may_start(Some(&died), 3, all),
            StartLeave::Retry(RetryCause::User)
        );
        let events = Retries { user: 0, ..all };
        assert_eq!(may_start(Some(&died), 3, events), StartLeave::No);
        // A release: an output error, so the user only, or a new epoch.
        let released = failed_in(3, NOT_FED, Ended::Released);
        assert_eq!(may_start(Some(&released), 3, events), StartLeave::No);
        assert_eq!(may_start(Some(&released), 4, events), StartLeave::Demand);
        assert_eq!(
            may_start(Some(&released), 3, all),
            StartLeave::Retry(RetryCause::User)
        );
    }

    #[test]
    fn reader_wants_table() {
        for (count, wants) in [
            (ReaderCount::Unknown, false),
            (ReaderCount::Known(0), false),
            (ReaderCount::Known(1), true),
            (ReaderCount::Known(7), true),
        ] {
            assert_eq!(reader_wants(count), wants, "{count:?}");
        }
    }

    #[test]
    fn new_reader_demand_table() {
        use ReaderCount::{Known, Unknown};
        for (last_known, count, new) in [
            (None, Known(1), false),
            (None, Known(0), false),
            (None, Unknown, false),
            (Some(0), Known(1), true),
            (Some(0), Known(3), true),
            (Some(0), Known(0), false),
            (Some(0), Unknown, false),
            (Some(1), Known(2), false),
            (Some(1), Known(1), false),
            (Some(1), Known(0), false),
            (Some(2), Unknown, false),
        ] {
            assert_eq!(
                new_reader_demand(last_known, count),
                new,
                "{last_known:?} then {count:?}"
            );
        }
        // Across an unknown turn the last KNOWN count decides: the keeper
        // keeps it, so these are the rows above.
        assert!(new_reader_demand(Some(0), Known(1)), "0, unknown, 1");
        assert!(!new_reader_demand(Some(1), Known(1)), "1, unknown, 1");
    }

    const SESSIONS: [SessionState; 6] = [
        SessionState::Owner,
        SessionState::NotOwner,
        SessionState::DriverAbsent,
        SessionState::Unknown,
        SessionState::NotStarted,
        SessionState::NotFeeding,
    ];

    #[test]
    fn feed_table() {
        use Feed::{Feeds, Stalled, Starting};
        let allowance = Duration::from_secs(10);
        let under = Some(allowance);
        let over = Some(allowance + Duration::from_nanos(1));
        for session in SESSIONS {
            // (no timer, at the allowance, just over it)
            let expected = match session {
                SessionState::Owner | SessionState::NotOwner => (Feeds, Feeds, Feeds),
                SessionState::Unknown => (Feeds, Starting, Stalled),
                SessionState::DriverAbsent
                | SessionState::NotStarted
                | SessionState::NotFeeding => (Starting, Starting, Stalled),
            };
            let row = (
                feed(session, None, allowance),
                feed(session, under, allowance),
                feed(session, over, allowance),
            );
            assert_eq!(row, expected, "{session:?}");
        }
    }

    #[test]
    fn reader_start_due_table() {
        let spacing = Duration::from_secs(10);
        let last = base();
        assert!(reader_start_due(None, last, spacing), "no start before");
        assert!(!reader_start_due(Some(last), last, spacing));
        let nine = last + Duration::from_secs(9);
        assert!(!reader_start_due(Some(last), nine, spacing));
        assert!(reader_start_due(Some(last), last + spacing, spacing));
        let eleven = last + Duration::from_secs(11);
        assert!(reader_start_due(Some(last), eleven, spacing));
        assert!(reader_start_due(Some(last), last, Duration::ZERO));
    }

    #[test]
    fn a_retry_reaches_a_standing_error_with_the_first_cause_that_fits() {
        let none = Retries::default();
        for kind in KINDS {
            assert_eq!(reopen_cause(kind, none, none), None, "{kind:?}");
            let all = Retries {
                permission: 1,
                device: 1,
                user: 1,
            };
            assert_eq!(reopen_cause(kind, none, all), Some(RetryCause::User));
            assert_eq!(reopen_cause(kind, all, all), None, "{kind:?}");
            let permission_fits = kind == CaptureErrorKind::Permission;
            let device_fits = matches!(
                kind,
                CaptureErrorKind::NotFound | CaptureErrorKind::NoCamera
            );
            let device = one_more(RetryCause::Device);
            assert_eq!(
                reopen_cause(kind, none, device),
                device_fits.then_some(RetryCause::Device),
                "{kind:?}"
            );
            let permission = one_more(RetryCause::Permission);
            assert_eq!(
                reopen_cause(kind, none, permission),
                permission_fits.then_some(RetryCause::Permission),
                "{kind:?}"
            );
            // Both events: the one that fits, if any (no kind fits both).
            let both = Retries {
                device: 1,
                permission: 1,
                user: 0,
            };
            let expected = match (permission_fits, device_fits) {
                (true, _) => Some(RetryCause::Permission),
                (false, true) => Some(RetryCause::Device),
                (false, false) => None,
            };
            assert_eq!(reopen_cause(kind, none, both), expected, "{kind:?}");
        }
    }

    #[test]
    fn step_is_total() {
        use Step::*;
        // wanted, shown, running, may_start -> step
        let table = [
            (false, false, false, false, Nothing),
            (false, false, false, true, Nothing),
            (false, false, true, false, Stop),
            (false, false, true, true, Stop),
            (false, true, false, false, Nothing),
            (false, true, false, true, Nothing),
            (false, true, true, false, Stop),
            (false, true, true, true, Stop),
            (true, false, false, false, Nothing),
            (true, false, false, true, Start),
            (true, false, true, false, EndPreviewDemand),
            (true, false, true, true, EndPreviewDemand),
            (true, true, false, false, Nothing),
            (true, true, false, true, Start),
            (true, true, true, false, Nothing),
            (true, true, true, true, Nothing),
        ];
        for (wanted, shown, running, may, expected) in table {
            assert_eq!(
                step(wanted, shown, running, may),
                expected,
                "wanted {wanted}, shown {shown}, running {running}, may start {may}"
            );
        }
    }

    struct PanickingReaders;

    impl LoopSource for PanickingReaders {
        fn start(&mut self, _: pipeline::Settings) -> Result<Started, StageError> {
            Err(KEEPER_FATAL)
        }

        fn readers(&self) -> Option<ReaderCount> {
            panic!("scripted readers panic")
        }
    }

    /// `alive` records times and nothing else: on a quiet keeper (no window
    /// ever shown, a source that answers no reader count, so neither a look
    /// nor a reader can step the epoch) the demand's epoch is the same
    /// before and after reports of every kind of gap, a turn included.
    struct NeverStarts;

    impl LoopSource for NeverStarts {
        fn start(&mut self, _: pipeline::Settings) -> Result<Started, StageError> {
            Err(KEEPER_FATAL)
        }
    }

    /// Implements only `start`, so every other method is the trait's
    /// default; it counts its starts.
    struct OnlyStart {
        starts: usize,
    }

    impl LoopSource for OnlyStart {
        fn start(&mut self, _: pipeline::Settings) -> Result<Started, StageError> {
            self.starts += 1;
            Err(KEEPER_FATAL)
        }
    }

    #[test]
    fn the_default_start_while_calls_start() {
        let mut source = OnlyStart { starts: 0 };
        let asked = std::cell::Cell::new(0_usize);
        let no = || {
            asked.set(asked.get() + 1);
            false
        };
        let settings = crate::settings::UserSettings::default().pipeline(false);
        assert!(source.start_while(settings, &no).is_err());
        assert_eq!(source.starts, 1, "the start ran once");
        assert_eq!(asked.get(), 0, "the default asks nothing");
    }

    #[test]
    fn the_default_source_leaves_nothing_behind() {
        let mut source = OnlyStart { starts: 0 };
        assert!(source.left_behind(base()).is_none());
        assert_eq!(source.starts, 0);
    }

    #[test]
    fn alive_leaves_the_demand_epoch_alone() {
        let timing = Timing {
            stall_bound: Some(Duration::from_secs(60)),
            ..Timing::default()
        };
        let settings = crate::settings::UserSettings::default().pipeline(false);
        let keeper = Keeper::spawn_with(
            Box::new(NeverStarts),
            settings,
            CameraChoice::Automatic,
            timing,
        )
        .expect("the keeper starts");
        assert!(keeper.wait_for_turn(Duration::from_secs(5)));
        let before = keeper.shared.lock().demand_epoch;
        let base = base();
        for ms in [0, 250, 500, 1_500, 1_750, 2_000, 75_000] {
            keeper.alive(at(base, ms));
        }
        assert!(keeper.wait_for_turn(Duration::from_secs(5)));
        let state = keeper.shared.lock();
        assert_eq!(
            state.passes.last_any,
            Some(at(base, 75_000)),
            "no report was recorded"
        );
        assert_eq!(state.demand_epoch, before);
    }

    /// A source that never answered `Some` stays a `None` source: a panic
    /// must not move it onto the reader's path.
    #[test]
    fn a_panicking_readers_call_of_a_source_that_never_answered_stays_none() {
        let shared = Shared::new(crate::settings::UserSettings::default().pipeline(false));
        assert_eq!(shared.ask_readers(&PanickingReaders, false), None);
    }

    #[test]
    fn a_panicking_readers_call_is_logged_once() {
        let shared = Shared::new(crate::settings::UserSettings::default().pipeline(false));
        let lines = crate::test_log::captured(|| {
            for _ in 0..3 {
                let read = shared.ask_readers(&PanickingReaders, true);
                assert_eq!(read, Some(ReaderCount::Unknown));
            }
        });
        assert_eq!(
            lines.matches("the reader count panicked").count(),
            1,
            "{lines}"
        );
        assert!(
            !lines.contains("scripted"),
            "the payload was logged: {lines}"
        );
    }

    #[test]
    fn camera_choice_debug_prints_no_id_or_name() {
        let chosen = CameraChoice::Chosen {
            id: DeviceId("usb-0x1234".to_owned()),
            name: "Front Camera".to_owned(),
        };
        assert_eq!(format!("{chosen:?}"), "Chosen(..)");
        assert_eq!(format!("{chosen:#?}"), "Chosen(..)");
        assert_eq!(format!("{:?}", CameraChoice::Automatic), "Automatic");
    }

    fn named(id: &str, name: &str) -> Device {
        Device {
            id: DeviceId(id.to_owned()),
            name: name.to_owned(),
        }
    }

    /// The list keeps every device's id and whole name in the listing's
    /// order (a long or repeated name is not cut or numbered), and the
    /// default's index where its id is listed.
    #[test]
    fn the_list_keeps_ids_and_names_in_order_and_resolves_the_default() {
        let long = "é".repeat(80);
        // (names, default id, default index)
        let rows: [(&[&str], Option<&str>, Option<usize>); 7] = [
            (&[], None, None),
            (&["A", "B"], Some("1"), Some(1)),
            (&["A", "B", "A", "A"], None, None),
            (&["A"], Some("9"), None),
            (&[&long], Some("0"), Some(0)),
            (&[&long, &long], None, None),
            (&["Cam (2)", "", "Cam"], Some("2"), Some(2)),
        ];
        for (names, default, index) in rows {
            let entries = names
                .iter()
                .enumerate()
                .map(|(at, name)| named(&at.to_string(), name))
                .collect();
            let default = default.map(|id| DeviceId(id.to_owned()));
            let list = camera_list(Listing { entries, default });
            let kept: Vec<(String, String)> = list
                .entries
                .iter()
                .map(|entry| (entry.id.0.clone(), entry.name.clone()))
                .collect();
            let listed: Vec<(String, String)> = names
                .iter()
                .enumerate()
                .map(|(at, name)| (at.to_string(), (*name).to_owned()))
                .collect();
            assert_eq!(kept, listed, "{names:?}");
            assert_eq!(list.default, index, "{names:?}");
        }
    }

    #[test]
    fn loop_view_is_copy() {
        fn assert_copy<T: Copy>() {}
        assert_copy::<LoopView>();
    }

    /// The simplest check that would catch a `tracing` call formatting a
    /// device, a choice or a list. Every call carries the crate's path (no
    /// import of the macros; this comment must not spell the path), its text holds no `{` (no inline format
    /// argument, in a string literal or out of one), and its code outside
    /// string literals (a fixed message may say "camera") contains none of
    /// the words below, nor any of the short ones as a whole identifier.
    #[test]
    fn no_log_line_formats_a_device_or_a_choice() {
        let source = include_str!("keeper.rs");
        let import = concat!("use ", "tracing", "::");
        assert!(
            !source
                .lines()
                .any(|line| line.trim_start().starts_with(import)),
            "the tracing macros are imported: a call could lack the path"
        );
        let marker = concat!("tracing", "::");
        for call in source.split(marker).skip(1) {
            let call = call.split(';').next().unwrap_or_default();
            assert!(!call.contains('{'), "a log call formats inline: {call}");
            let code = call
                .split('"')
                .step_by(2)
                .collect::<String>()
                .to_lowercase();
            for word in ["camera", "choice", "listing", "entries", "deviceid"] {
                assert!(!code.contains(word), "a log call names `{word}`: {call}");
            }
            let identifiers = code.split(|c: char| !(c.is_alphanumeric() || c == '_'));
            for identifier in identifiers {
                let short = ["name", "label", "entry", "device", "started_on", "id"];
                assert!(
                    !short.contains(&identifier),
                    "a log call names `{identifier}`: {call}"
                );
            }
        }
    }

    /// `look` and `Keeper::shown` decide "shown" by the same rule: both
    /// predicates are called in `shown_now` and nowhere else.
    #[test]
    fn only_shown_now_decides_whether_the_window_is_shown() {
        let outside_tests = crate::window::test_support::product_compact(include_str!("keeper.rs"));
        // The sentinel: this test's own function stands only in the test
        // module, so a needle below cannot be met by test code.
        assert!(
            !outside_tests.contains("fnonly_shown_now_decides_whether_the_window_is_shown("),
            "keeper.rs's test module was read as product code"
        );
        let start = outside_tests.find("fnshown_now(").unwrap();
        let length = outside_tests[start..].find("}}").unwrap();
        let body = &outside_tests[start..start + length];
        for call in [
            concat!("window_shown", "("),
            concat!("window_shown_through", "_stalls("),
        ] {
            assert_eq!(body.matches(call).count(), 1, "{call} in {body}");
            // The other occurrence is the function's own definition.
            assert_eq!(outside_tests.matches(call).count(), 2, "{call}");
        }
    }

    #[test]
    fn the_keeper_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<Keeper>();
    }

    const BOTH: NeedsShown = NeedsShown {
        as_is: true,
        covering_off: true,
    };
    const AS_IS_ONLY: NeedsShown = NeedsShown {
        as_is: true,
        covering_off: false,
    };
    const COVERING_ONLY: NeedsShown = NeedsShown {
        as_is: false,
        covering_off: true,
    };
    const NONE: NeedsShown = NeedsShown {
        as_is: false,
        covering_off: false,
    };
    const SWITCHES: [NeedsShown; 4] = [NONE, AS_IS_ONLY, COVERING_ONLY, BOTH];

    const FACE_LOST: [garim_core::FaceLostSetting; 4] = [
        garim_core::FaceLostSetting::StrongBlur,
        garim_core::FaceLostSetting::WholeFrameCover,
        garim_core::FaceLostSetting::ShowAsIs,
        garim_core::FaceLostSetting::Freeze,
    ];

    const COVERINGS: [garim_core::Covering; 2] =
        [garim_core::Covering::On, garim_core::Covering::Off];

    /// A new variant fails to compile here until the lists and tables are updated.
    fn index_in_lists(
        face_lost: garim_core::FaceLostSetting,
        covering: garim_core::Covering,
    ) -> (usize, usize) {
        use garim_core::Covering::{Off, On};
        use garim_core::FaceLostSetting::{Freeze, ShowAsIs, StrongBlur, WholeFrameCover};
        let face_lost = match face_lost {
            StrongBlur => 0,
            WholeFrameCover => 1,
            ShowAsIs => 2,
            Freeze => 3,
        };
        let covering = match covering {
            On => 0,
            Off => 1,
        };
        (face_lost, covering)
    }

    /// Every face-lost setting with every covering value, on the default
    /// settings otherwise.
    fn every_setting() -> impl Iterator<Item = pipeline::Settings> {
        let base = crate::settings::UserSettings::default().pipeline(false);
        FACE_LOST.into_iter().flat_map(move |face_lost| {
            COVERINGS.map(move |covering| pipeline::Settings {
                face_lost,
                covering,
                ..base
            })
        })
    }

    #[test]
    fn effective_is_the_identity_while_shown_or_with_both_switches_off() {
        for settings in every_setting() {
            for needs in SWITCHES {
                assert_eq!(effective(settings, true, needs), settings, "{needs:?}");
            }
            assert_eq!(effective(settings, false, NONE), settings);
        }
    }

    #[test]
    fn effective_replaces_show_as_is_only_under_its_switch_while_not_shown() {
        use garim_core::FaceLostSetting::{ShowAsIs, StrongBlur};
        for settings in every_setting() {
            for needs in SWITCHES {
                let expected = if needs.as_is && settings.face_lost == ShowAsIs {
                    StrongBlur
                } else {
                    settings.face_lost
                };
                let got = effective(settings, false, needs).face_lost;
                assert_eq!(got, expected, "{settings:?}, {needs:?}");
            }
        }
    }

    #[test]
    fn effective_turns_covering_on_only_under_its_switch_while_not_shown() {
        use garim_core::Covering::{Off, On};
        for settings in every_setting() {
            for needs in SWITCHES {
                let expected = if needs.covering_off && settings.covering == Off {
                    On
                } else {
                    settings.covering
                };
                let got = effective(settings, false, needs).covering;
                assert_eq!(got, expected, "{settings:?}, {needs:?}");
            }
        }
    }

    #[test]
    fn bare_may_be_sent_is_show_as_is_or_covering_off() {
        use garim_core::Covering::{Off, On};
        use garim_core::FaceLostSetting::{Freeze, ShowAsIs, StrongBlur, WholeFrameCover};
        let base = crate::settings::UserSettings::default().pipeline(false);
        let table = [
            (StrongBlur, On, false),
            (StrongBlur, Off, true),
            (WholeFrameCover, On, false),
            (WholeFrameCover, Off, true),
            (ShowAsIs, On, true),
            (ShowAsIs, Off, true),
            (Freeze, On, false),
            (Freeze, Off, true),
        ];
        assert_eq!(table.len(), FACE_LOST.len() * COVERINGS.len(), "every row");
        for (face_lost, covering, expected) in table {
            let settings = pipeline::Settings {
                face_lost,
                covering,
                ..base
            };
            assert_eq!(bare_may_be_sent(&settings), expected, "{settings:?}");
        }
        for (i, face_lost) in FACE_LOST.into_iter().enumerate() {
            for (j, covering) in COVERINGS.into_iter().enumerate() {
                assert_eq!(index_in_lists(face_lost, covering), (i, j));
            }
        }
        // The answer reads only the two gated fields: other fields away
        // from their defaults change nothing.
        let mut other = base;
        other.margin = garim_core::CoverMargin::VeryGenerous;
        other.render.background = garim_render::BackgroundEffect::Blur;
        assert_ne!(other, base);
        for (face_lost, covering, expected) in [
            (ShowAsIs, On, true),
            (StrongBlur, On, false),
            (StrongBlur, Off, true),
        ] {
            let settings = pipeline::Settings {
                face_lost,
                covering,
                ..other
            };
            assert_eq!(bare_may_be_sent(&settings), expected, "{settings:?}");
        }
    }

    /// Signals that keep the loop or not, as built.
    struct Keeps(bool);

    impl LoopSignals for Keeps {
        fn readers(&self) -> ReaderCount {
            ReaderCount::Known(u32::from(self.0))
        }
        fn session(&self) -> SessionState {
            SessionState::Owner
        }
        fn keeps_loop(&self) -> bool {
            self.0
        }
    }

    /// Starts an idle loop (`pipeline::tests::idle_loop`) on every start,
    /// with signals that keep it while the window is not shown, or not.
    struct IdleLoops {
        kept: bool,
    }

    impl LoopSource for IdleLoops {
        fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError> {
            let (pipeline, camera) = crate::pipeline::tests::idle_loop(settings);
            Ok(Started {
                camera: Box::new(camera),
                pipeline,
                signals: Arc::new(Keeps(self.kept)),
                reopen: None,
                reopening: None,
            })
        }
    }

    /// How many views a test waits for: each at most a [`TICK`].
    const VIEWS: u64 = 100;

    /// A keeper on [`IdleLoops`] under `needs`, spawned with `settings`,
    /// whose window is shown until it says otherwise; loop 1 runs.
    fn running_idle(kept: bool, settings: pipeline::Settings, needs: NeedsShown) -> Keeper {
        let timing = Timing {
            needs_shown: needs,
            ..Timing::default()
        };
        let source = Box::new(IdleLoops { kept });
        let keeper = Keeper::spawn_with(source, settings, CameraChoice::Automatic, timing)
            .expect("the keeper starts");
        // As the window does: the tray's word first, then the passes.
        keeper.set_tray_present(true);
        keeper.shown(Instant::now() + Duration::from_secs(3600));
        keeper
            .wait_for_view(|view| view.phase == Phase::Running, VIEWS)
            .expect("loop 1 runs");
        keeper
    }

    /// Every end of a loop goes through `stop`, which clears the handle in
    /// its last critical section: no handle outlives its loop.
    #[test]
    fn a_stopped_loop_leaves_no_settings_handle() {
        let settings = crate::settings::UserSettings::default().pipeline(false);
        let keeper = running_idle(false, settings, NeedsShown::default());
        assert!(
            keeper.shared.lock().loop_settings.is_some(),
            "premise: the running loop's handle"
        );
        keeper.not_shown();
        keeper
            .wait_for_view(|view| view.phase == Phase::Idle, VIEWS)
            .expect("the loop stopped");
        assert!(keeper.shared.lock().loop_settings.is_none());
    }

    /// A minimised window reports "not shown" about ten times a second:
    /// after the first, what the loop was handed stays, and no store is
    /// made. A store would overwrite the marker the test writes into the
    /// loop after the first call.
    #[test]
    fn a_repeated_not_shown_hands_nothing_more() {
        let mut user = crate::settings::UserSettings::default().pipeline(false);
        user.face_lost = garim_core::FaceLostSetting::ShowAsIs;
        let keeper = running_idle(true, user, BOTH);
        keeper.not_shown();
        let (handed, handle) = {
            let state = keeper.shared.lock();
            (state.handed, state.loop_settings.clone())
        };
        let handle = handle.expect("premise: a reader keeps the loop");
        let handed = handed.expect("premise: the loop was handed its settings");
        assert_eq!(handed.face_lost, garim_core::FaceLostSetting::StrongBlur);
        let marker = pipeline::Settings {
            margin: garim_core::CoverMargin::VeryGenerous,
            ..handed
        };
        assert_ne!(marker, handed, "premise");
        handle.set(marker);
        for _ in 0..10 {
            keeper.not_shown();
        }
        assert!(keeper.wait_for_turn(Duration::from_secs(5)));
        assert_eq!(keeper.shared.lock().handed, Some(handed));
        assert_eq!(crate::pipeline::tests::settings_of(&handle), marker);
    }

    /// When `not_shown` returns, the running loop's settings say the strong
    /// blur: the call itself stores it. This test does not hold the
    /// keeper's thread; the integration tests that hold it
    /// (`tests/keeper.rs`, the gate's "in the call" tests) prove that no
    /// turn is needed.
    #[test]
    fn not_shown_stores_the_default_into_the_loop_before_it_returns() {
        let mut user = crate::settings::UserSettings::default().pipeline(false);
        user.face_lost = garim_core::FaceLostSetting::ShowAsIs;
        let keeper = running_idle(true, user, BOTH);
        let handle = keeper.shared.lock().loop_settings.clone();
        let handle = handle.expect("premise: the running loop's handle");
        let before = crate::pipeline::tests::settings_of(&handle).face_lost;
        assert_eq!(before, garim_core::FaceLostSetting::ShowAsIs, "premise");
        keeper.not_shown();
        let after = crate::pipeline::tests::settings_of(&handle).face_lost;
        assert_eq!(after, garim_core::FaceLostSetting::StrongBlur);
    }

    /// Until the window says the tray's icon is there, the gate is closed.
    #[test]
    fn the_tray_starts_not_present() {
        let settings = crate::settings::UserSettings::default().pipeline(false);
        assert!(!State::new(settings).tray_present);
    }

    /// A shown window whose tray is lost: when the call returns, the
    /// running loop's settings say the strong blur and covering on.
    #[test]
    fn a_tray_not_present_hands_the_default_to_a_shown_loop_before_the_call_returns() {
        let mut user = crate::settings::UserSettings::default().pipeline(false);
        user.face_lost = garim_core::FaceLostSetting::ShowAsIs;
        user.covering = garim_core::Covering::Off;
        let keeper = running_idle(false, user, BOTH);
        let handle = keeper.shared.lock().loop_settings.clone();
        let handle = handle.expect("premise: the running loop's handle");
        assert_eq!(
            crate::pipeline::tests::settings_of(&handle),
            user,
            "premise: shown with the tray there"
        );
        keeper.set_tray_present(false);
        let after = crate::pipeline::tests::settings_of(&handle);
        assert_eq!(after.face_lost, garim_core::FaceLostSetting::StrongBlur);
        assert_eq!(after.covering, garim_core::Covering::On);
    }

    /// The marker pattern of `a_repeated_not_shown_hands_nothing_more`: a
    /// repeated "not present" stores nothing.
    #[test]
    fn a_repeated_tray_not_present_hands_nothing_more() {
        let mut user = crate::settings::UserSettings::default().pipeline(false);
        user.face_lost = garim_core::FaceLostSetting::ShowAsIs;
        let keeper = running_idle(false, user, BOTH);
        keeper.set_tray_present(false);
        let (handed, handle) = {
            let state = keeper.shared.lock();
            (state.handed, state.loop_settings.clone())
        };
        let handle = handle.expect("premise: the running loop's handle");
        let handed = handed.expect("premise: the loop was handed its settings");
        assert_eq!(handed.face_lost, garim_core::FaceLostSetting::StrongBlur);
        let marker = pipeline::Settings {
            margin: garim_core::CoverMargin::VeryGenerous,
            ..handed
        };
        assert_ne!(marker, handed, "premise");
        handle.set(marker);
        for _ in 0..10 {
            keeper.set_tray_present(false);
        }
        assert!(keeper.wait_for_turn(Duration::from_secs(5)));
        assert_eq!(keeper.shared.lock().handed, Some(handed));
        assert_eq!(crate::pipeline::tests::settings_of(&handle), marker);
    }

    /// macOS and Linux: no switch, so a lost tray leaves the user's settings.
    #[test]
    fn without_a_switch_the_tray_changes_nothing() {
        let mut user = crate::settings::UserSettings::default().pipeline(false);
        user.face_lost = garim_core::FaceLostSetting::ShowAsIs;
        user.covering = garim_core::Covering::Off;
        let keeper = running_idle(false, user, NONE);
        let handle = keeper.shared.lock().loop_settings.clone();
        let handle = handle.expect("premise: the running loop's handle");
        keeper.set_tray_present(false);
        assert!(keeper.wait_for_turn(Duration::from_secs(5)));
        assert_eq!(keeper.shared.lock().handed, Some(user));
        assert_eq!(crate::pipeline::tests::settings_of(&handle), user);
    }

    // What the view says the loop holds in replaced form.

    /// The user's settings of the tests that must not pass on "would be
    /// replaced": both gated settings chosen, so a view that compared the
    /// user's settings with `effective` of them, and not with what the loop
    /// holds, would say both.
    fn both_bare() -> pipeline::Settings {
        let mut user = crate::settings::UserSettings::default().pipeline(false);
        user.face_lost = garim_core::FaceLostSetting::ShowAsIs;
        user.covering = garim_core::Covering::Off;
        user
    }

    const NOTHING: Replaced = Replaced {
        covering_off: false,
        show_as_is: false,
    };
    const ALL: Replaced = Replaced {
        covering_off: true,
        show_as_is: true,
    };

    #[test]
    fn a_shown_running_loop_reports_nothing_replaced() {
        let keeper = running_idle(false, both_bare(), BOTH);
        assert_eq!(keeper.view().replaced, NOTHING);
    }

    #[test]
    fn a_loop_handed_the_default_reports_which_setting_was_replaced() {
        use garim_core::Covering::{Off, On};
        use garim_core::FaceLostSetting::{ShowAsIs, StrongBlur};
        let cases = [
            (ShowAsIs, On, BOTH, (false, true)),
            (StrongBlur, Off, BOTH, (true, false)),
            (ShowAsIs, Off, BOTH, (true, true)),
            (ShowAsIs, Off, AS_IS_ONLY, (false, true)),
            (ShowAsIs, Off, COVERING_ONLY, (true, false)),
        ];
        for (face_lost, covering, needs, (want_covering_off, want_show_as_is)) in cases {
            let user = pipeline::Settings {
                face_lost,
                covering,
                ..both_bare()
            };
            let keeper = running_idle(false, user, needs);
            assert_eq!(keeper.view().replaced, NOTHING, "premise: {user:?}");
            keeper.set_tray_present(false);
            let want = Replaced {
                covering_off: want_covering_off,
                show_as_is: want_show_as_is,
            };
            assert_eq!(
                keeper.view().replaced,
                want,
                "{face_lost:?} {covering:?} {needs:?}"
            );
        }
    }

    #[test]
    fn a_loop_that_gets_the_users_settings_back_reports_nothing_in_the_next_view() {
        let keeper = running_idle(false, both_bare(), BOTH);
        keeper.set_tray_present(false);
        assert_eq!(keeper.view().replaced, ALL, "premise");
        keeper.set_tray_present(true);
        assert_eq!(keeper.view().replaced, NOTHING);
    }

    /// Starts an idle loop on each start the test allows (one message on
    /// `starts` per start); each loop's camera, when the keeper closes it,
    /// waits for one message on `closes`. A sender that is dropped lets
    /// every wait through, so a test that ends leaves no thread blocked.
    struct GatedLoops {
        starts: std::sync::mpsc::Receiver<()>,
        closes: Arc<Mutex<std::sync::mpsc::Receiver<()>>>,
    }

    /// A camera whose close waits for the test ([`GatedLoops`]).
    struct GatedClose(Arc<Mutex<std::sync::mpsc::Receiver<()>>>);

    impl Drop for GatedClose {
        fn drop(&mut self) {
            let closes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = closes.recv();
        }
    }

    /// An idle loop's camera and its [`GatedClose`]. Its `end` holds the
    /// keeper's thread inside the call until the test lets it go, which no
    /// backend does (`end` returns at once): these tests read what a loop
    /// holds before it is joined, and the keeper joins only after `end`.
    struct GatedCamera(garim_capture::fake::FakeCamera, GatedClose);

    impl Ends for GatedCamera {
        fn end(self: Box<Self>, haste: Haste, now: Instant) -> Box<dyn Ending> {
            let GatedCamera(camera, gate) = *self;
            let ending = Box::new(camera).end(haste, now);
            drop(gate);
            ending
        }
    }

    impl LoopSource for GatedLoops {
        fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError> {
            let _ = self.starts.recv();
            let (pipeline, camera) = crate::pipeline::tests::idle_loop(settings);
            Ok(Started {
                camera: Box::new(GatedCamera(camera, GatedClose(Arc::clone(&self.closes)))),
                pipeline,
                signals: Arc::new(Keeps(false)),
                reopen: None,
                reopening: None,
            })
        }
    }

    /// A keeper on [`GatedLoops`] under `needs` with `settings`, whose
    /// tray is said to be there or not (`tray`) and then whose window is
    /// shown; the senders that let a start, and a camera's close, go on.
    fn gated(
        settings: pipeline::Settings,
        needs: NeedsShown,
        tray: bool,
    ) -> (
        Keeper,
        std::sync::mpsc::Sender<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (start, starts) = std::sync::mpsc::channel();
        let (close, closes) = std::sync::mpsc::channel();
        let source = Box::new(GatedLoops {
            starts,
            closes: Arc::new(Mutex::new(closes)),
        });
        let timing = Timing {
            needs_shown: needs,
            ..Timing::default()
        };
        let keeper = Keeper::spawn_with(source, settings, CameraChoice::Automatic, timing)
            .expect("the keeper starts");
        keeper.set_tray_present(tray);
        keeper.shown(Instant::now() + Duration::from_secs(3600));
        (keeper, start, close)
    }

    /// A view of a start in progress says what the start will be handed
    /// when it returns; with the user's settings unchanged during the start,
    /// that is what it was given.
    #[test]
    fn a_start_in_progress_reports_what_it_will_be_handed() {
        let (keeper, start, _close) = gated(both_bare(), BOTH, false);
        let starting = keeper
            .wait_for_view(|view| view.phase == Phase::Starting, VIEWS)
            .expect("a start begins");
        assert_eq!(starting.replaced, ALL);
        start.send(()).expect("the source waits");
        let running = keeper
            .wait_for_view(|view| view.phase == Phase::Running, VIEWS)
            .expect("the loop runs");
        assert_eq!(running.replaced, ALL);
    }

    /// The slot reads the bits on every pass: in each phase of a restart in
    /// which a loop exists (running, being stopped, being started, running
    /// again) they say what that loop holds or will hold. A limit this test
    /// does not check: between a stop and the next start the keeper is
    /// `Idle` with no loop, both bits are false there, and a view taken in
    /// that instant says so (a camera change and a retry stop and start in
    /// one turn; a start on the following turn leaves it for up to a
    /// [`TICK`]).
    #[test]
    fn each_phase_of_a_restart_that_has_a_loop_reports_what_it_holds() {
        let (keeper, start, close) = gated(both_bare(), BOTH, false);
        start.send(()).expect("the source waits");
        let running = keeper
            .wait_for_view(|view| view.phase == Phase::Running, VIEWS)
            .expect("loop 1 runs");
        assert_eq!(running.replaced, ALL, "Running");
        keeper.not_shown();
        let stopping = keeper
            .wait_for_view(|view| view.phase == Phase::Stopping, VIEWS)
            .expect("loop 1 stops");
        assert_eq!(stopping.replaced, ALL, "Stopping");
        keeper.shown(Instant::now() + Duration::from_secs(3600));
        close.send(()).expect("the camera waits");
        let starting = keeper
            .wait_for_view(
                |view| view.phase == Phase::Starting && view.generation == 1,
                VIEWS,
            )
            .expect("loop 2 starts");
        assert_eq!(starting.replaced, ALL, "Starting");
        start.send(()).expect("the source waits");
        let again = keeper
            .wait_for_view(
                |view| view.phase == Phase::Running && view.generation == 2,
                VIEWS,
            )
            .expect("loop 2 runs");
        assert_eq!(again.replaced, ALL, "Running again");
    }

    /// A loop being stopped still sends under what it was handed until it
    /// is joined.
    #[test]
    fn a_stopping_loop_reports_what_it_still_holds() {
        let (keeper, start, _close) = gated(both_bare(), BOTH, false);
        start.send(()).expect("the source waits");
        keeper
            .wait_for_view(|view| view.phase == Phase::Running, VIEWS)
            .expect("the loop runs");
        keeper.not_shown();
        let stopping = keeper
            .wait_for_view(|view| view.phase == Phase::Stopping, VIEWS)
            .expect("the loop stops");
        assert_eq!(stopping.replaced, ALL);
    }

    /// `handed` is left over after a stop; with no loop it says nothing.
    #[test]
    fn an_idle_keeper_reports_nothing_replaced_after_a_stop() {
        let keeper = running_idle(false, both_bare(), BOTH);
        keeper.set_tray_present(false);
        assert_eq!(keeper.view().replaced, ALL, "premise");
        keeper.not_shown();
        let idle = keeper
            .wait_for_view(|view| view.phase == Phase::Idle, VIEWS)
            .expect("the loop stopped");
        assert!(keeper.shared.lock().handed.is_some(), "premise: left over");
        assert_eq!(idle.replaced, NOTHING);
    }

    /// macOS and Linux: no switch, so whatever the window and the tray say,
    /// the loop holds the user's settings.
    #[test]
    fn without_a_switch_nothing_is_ever_reported_replaced() {
        let keeper = running_idle(false, both_bare(), NONE);
        assert_eq!(keeper.view().replaced, NOTHING, "shown");
        keeper.set_tray_present(false);
        assert_eq!(keeper.view().replaced, NOTHING, "tray not there");
        keeper.not_shown();
        let idle = keeper
            .wait_for_view(|view| view.phase == Phase::Idle, VIEWS)
            .expect("the loop stopped");
        assert_eq!(idle.replaced, NOTHING, "idle");
        assert_eq!(changed_during_a_start(NONE, false), NOTHING, "a start");
    }

    /// The view of a start held in progress after the user's settings were
    /// changed from the default to both gated settings, under `needs` with
    /// the tray there or not (`tray`).
    fn changed_during_a_start(needs: NeedsShown, tray: bool) -> Replaced {
        let user = crate::settings::UserSettings::default().pipeline(false);
        assert_ne!(user.covering, both_bare().covering, "premise");
        assert_ne!(user.face_lost, both_bare().face_lost, "premise");
        let (keeper, _start, _close) = gated(user, needs, tray);
        keeper
            .wait_for_view(|view| view.phase == Phase::Starting, VIEWS)
            .expect("a start begins");
        keeper.set_settings(both_bare());
        let view = keeper.view();
        assert_eq!(view.phase, Phase::Starting, "premise: still starting");
        view.replaced
    }

    /// `start` keeps its own copy of what it gave while no handle exists,
    /// and a change of the user's choice then reaches the loop only when
    /// the start returns: the view says what it will be handed then.
    #[test]
    fn a_choice_changed_during_a_start_reports_what_the_start_will_be_handed() {
        assert_eq!(changed_during_a_start(NONE, false), NOTHING, "no switch");
        assert_eq!(changed_during_a_start(BOTH, true), NOTHING, "tray there");
        assert_eq!(changed_during_a_start(BOTH, false), ALL, "tray not there");
    }

    /// Whether a start is given up: a quit always; a reader counted at the
    /// start's turn never otherwise, also with reader starts not allowed
    /// (a running loop is kept for a reader whatever that switch says);
    /// else exactly when the window does not count as shown, a lock
    /// included.
    #[test]
    fn give_up_rule_table() {
        let shared = Shared::new(crate::settings::UserSettings::default().pipeline(false));
        let now = base();
        // (quit, drawn, locked, reader starts allowed, reader counted, given up)
        let rows = [
            ("quit while shown", true, true, false, true, false, true),
            ("quit with a reader", true, false, false, true, true, true),
            (
                "reader counted, hidden",
                false,
                false,
                false,
                true,
                true,
                false,
            ),
            ("not shown", false, false, false, true, false, true),
            ("shown", false, true, false, true, false, false),
            ("locked", false, true, true, true, false, true),
            (
                "reader, starts off, hidden",
                false,
                false,
                false,
                false,
                true,
                false,
            ),
        ];
        for (name, quit, drawn, locked, allowed, reader_counted, given_up) in rows {
            let mut state = shared.lock();
            state.quit = quit;
            state.passes = if drawn {
                Passes::default().drawn(now)
            } else {
                Passes::default()
            };
            state.locked = locked;
            state.reader_starts_allowed = allowed;
            let answer = give_up_rule(&state, &shared, now, reader_counted);
            drop(state);
            assert_eq!(answer, given_up, "{name}");
        }
    }

    // A start that is no longer wanted, and what a start left behind.

    /// What a stepped start returns once its asks are done, whatever its
    /// question said.
    #[derive(Clone, Copy)]
    enum SteppedEnd {
        /// An idle loop (`pipeline::tests::idle_loop`).
        Loop,
        Fail(StageError),
        Panic,
    }

    /// What a stepped source's `left_behind` answers.
    #[derive(Clone)]
    enum Leftover {
        Nothing,
        /// An ending whose state the test sets.
        Driven(Arc<Mutex<EndState>>),
        Panics,
    }

    /// An ending that says what its cell says.
    struct Told(Arc<Mutex<EndState>>);

    impl Ending for Told {
        fn state(&mut self, _now: Instant) -> EndState {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner)
        }
    }

    /// A source whose every start asks its question `asks` times, each
    /// when the test says "ask now" on one channel, and sends each answer
    /// back on another; then, with `hold`, it waits for one more "ask now"
    /// without asking; then it returns what `end` scripts, whatever the
    /// answers were. A sender that is dropped lets every wait through.
    struct SteppedStart {
        asks: usize,
        hold: bool,
        end: SteppedEnd,
        leftover: Leftover,
        ask_now: std::sync::mpsc::Receiver<()>,
        answers: std::sync::mpsc::Sender<bool>,
        starts: Arc<std::sync::atomic::AtomicU64>,
        left_asked: Arc<std::sync::atomic::AtomicU64>,
        readers: Option<ReaderCount>,
        access: Option<Access>,
    }

    impl LoopSource for SteppedStart {
        fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError> {
            self.start_while(settings, &|| true)
        }

        fn start_while(
            &mut self,
            settings: pipeline::Settings,
            wanted: &dyn Fn() -> bool,
        ) -> Result<Started, StageError> {
            self.starts.fetch_add(1, Ordering::SeqCst);
            for _ in 0..self.asks {
                if self.ask_now.recv().is_err() {
                    break;
                }
                let _ = self.answers.send(wanted());
            }
            if self.hold {
                let _ = self.ask_now.recv();
            }
            match self.end {
                SteppedEnd::Loop => {
                    let (pipeline, camera) = crate::pipeline::tests::idle_loop(settings);
                    Ok(Started {
                        camera: Box::new(camera),
                        pipeline,
                        signals: Arc::new(Keeps(false)),
                        reopen: None,
                        reopening: None,
                    })
                }
                SteppedEnd::Fail(error) => Err(error),
                SteppedEnd::Panic => panic!("scripted start panic"),
            }
        }

        fn left_behind(&mut self, _now: Instant) -> Option<Box<dyn Ending>> {
            self.left_asked.fetch_add(1, Ordering::SeqCst);
            match &self.leftover {
                Leftover::Nothing => None,
                Leftover::Driven(cell) => Some(Box::new(Told(Arc::clone(cell)))),
                Leftover::Panics => panic!("scripted left_behind panic"),
            }
        }

        fn readers(&self) -> Option<ReaderCount> {
            self.readers
        }

        fn access(&self) -> Option<Access> {
            self.access
        }
    }

    /// How a [`Stepped`] keeper is built.
    #[derive(Clone)]
    struct Script {
        asks: usize,
        /// The start waits for the test once more after its asks
        /// ([`Stepped::release`]) before it returns.
        hold: bool,
        end: SteppedEnd,
        leftover: Leftover,
        readers: Option<ReaderCount>,
        reader_starts: bool,
        access: Option<Access>,
        camera: CameraChoice,
    }

    fn script(asks: usize, end: SteppedEnd) -> Script {
        Script {
            asks,
            hold: false,
            end,
            leftover: Leftover::Nothing,
            readers: None,
            reader_starts: false,
            access: None,
            camera: CameraChoice::Automatic,
        }
    }

    /// What the keeper's state said at one announcement of its phase, and
    /// what the leftover's cell said then.
    #[derive(Clone, Copy, Debug)]
    struct Seen {
        phase: Phase,
        camera_end: CameraEnd,
        start_error: Option<StartError>,
        leftover: Option<EndState>,
    }

    /// A keeper on a [`SteppedStart`] whose clock stands still at `origin`,
    /// its tray there and its window shown by a pass at `origin` (shown
    /// until it says otherwise); every announcement of the phase recorded.
    struct Stepped {
        keeper: Keeper,
        ask_now: std::sync::mpsc::Sender<()>,
        answers: std::sync::mpsc::Receiver<bool>,
        starts: Arc<std::sync::atomic::AtomicU64>,
        left_asked: Arc<std::sync::atomic::AtomicU64>,
        origin: Instant,
        seen: Arc<Mutex<Vec<Seen>>>,
        /// The leftover's cell, ended when the rig drops.
        cell: Option<Arc<Mutex<EndState>>>,
    }

    /// A leftover still ending would keep the dropped keeper's thread
    /// polling until the test process exits.
    impl Drop for Stepped {
        fn drop(&mut self) {
            if let Some(cell) = &self.cell {
                tell(cell, EndState::Ended(How::Terminated));
            }
        }
    }

    /// How long a test waits for one answer of a stepped start.
    const STEP: Duration = Duration::from_secs(10);

    /// The error a scripted failed start returns.
    const REFUSED: StageError = StageError {
        stage: Stage::Output,
        recovery: Recovery::WaitForDevice,
    };

    impl Stepped {
        fn new(script: Script) -> Stepped {
            let (ask, ask_now) = std::sync::mpsc::channel();
            let (answer, answers) = std::sync::mpsc::channel();
            let starts = Arc::new(std::sync::atomic::AtomicU64::new(0));
            let left_asked = Arc::new(std::sync::atomic::AtomicU64::new(0));
            let cell = match &script.leftover {
                Leftover::Driven(cell) => Some(Arc::clone(cell)),
                Leftover::Nothing | Leftover::Panics => None,
            };
            let source = Box::new(SteppedStart {
                asks: script.asks,
                hold: script.hold,
                end: script.end,
                leftover: script.leftover,
                ask_now,
                answers: answer,
                starts: Arc::clone(&starts),
                left_asked: Arc::clone(&left_asked),
                readers: script.readers,
                access: script.access,
            });
            let origin = base();
            let timing = Timing {
                now: Arc::new(move || origin),
                ..Timing::default()
            };
            let settings = crate::settings::UserSettings::default().pipeline(false);
            let keeper = Keeper::spawn_with(source, settings, script.camera, timing)
                .expect("the keeper starts");
            let seen = Arc::new(Mutex::new(Vec::new()));
            keeper.set_wake(record_into(&keeper, &seen, cell.clone()));
            keeper.set_tray_present(true);
            keeper.allow_reader_starts(script.reader_starts);
            keeper.shown(origin);
            Stepped {
                keeper,
                ask_now: ask,
                answers,
                starts,
                left_asked,
                origin,
                seen,
                cell,
            }
        }

        /// Lets the start ask once and returns its answer.
        fn ask(&self) -> bool {
            self.ask_now.send(()).expect("the source waits");
            self.answers.recv_timeout(STEP).expect("the start answered")
        }

        /// Lets a held start ([`Script::hold`]) return.
        fn release(&self) {
            self.ask_now.send(()).expect("the source waits");
        }

        fn wait(&self, until: impl FnMut(&LoopView) -> bool) -> LoopView {
            self.keeper
                .wait_for_view(until, VIEWS)
                .unwrap_or_else(|| panic!("never got there: {:?}", self.keeper.view()))
        }

        fn starting(&self) {
            self.wait(|view| view.phase == Phase::Starting);
        }

        fn show(&self) {
            self.keeper.shown(self.origin);
        }

        fn starts(&self) -> u64 {
            self.starts.load(Ordering::SeqCst)
        }

        fn left_asked(&self) -> u64 {
            self.left_asked.load(Ordering::SeqCst)
        }

        /// The answers given and not yet taken: none is expected.
        fn no_more_answers(&self) {
            assert!(self.answers.try_recv().is_err(), "an answer too many");
        }

        /// Waits until an announcement of `phase` was recorded: the wake
        /// runs after the announcement's notify, so a view can come first.
        fn wait_seen(&self, phase: Phase) -> Vec<Seen> {
            self.wait(|_| self.seen().iter().any(|seen| seen.phase == phase));
            self.seen()
        }

        fn seen(&self) -> Vec<Seen> {
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }

        fn turns(&self, count: usize) {
            for _ in 0..count {
                assert!(self.keeper.wait_for_turn(STEP), "the keeper did not turn");
            }
        }
    }

    /// A wake that records the state at each announcement of the phase,
    /// read on the announcing thread (the keeper's, the only writer of the
    /// phase), with the leftover cell's word. Holds the state weakly, so
    /// the keeper's state is not kept alive by its own wake.
    fn record_into(
        keeper: &Keeper,
        seen: &Arc<Mutex<Vec<Seen>>>,
        cell: Option<Arc<Mutex<EndState>>>,
    ) -> Arc<dyn Fn() + Send + Sync> {
        let shared = Arc::downgrade(&keeper.shared);
        let seen = Arc::clone(seen);
        Arc::new(move || {
            let Some(shared) = shared.upgrade() else {
                return;
            };
            let (phase, camera_end, start_error) = {
                let state = shared.lock();
                (state.phase, state.camera_end, state.start_error)
            };
            let leftover = cell
                .as_ref()
                .map(|cell| *cell.lock().unwrap_or_else(PoisonError::into_inner));
            seen.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(Seen {
                    phase,
                    camera_end,
                    start_error,
                    leftover,
                });
        })
    }

    #[test]
    fn a_hide_during_a_window_start_gives_it_up_and_the_keeper_is_idle() {
        let stepped = Stepped::new(script(1, SteppedEnd::Fail(REFUSED)));
        stepped.starting();
        stepped.keeper.not_shown();
        assert!(!stepped.ask(), "the hide gives the start up");
        let idle = stepped.wait(|view| view.phase == Phase::Idle);
        assert_eq!(idle.start_error, None, "a given-up start is no failure");
        assert_eq!(idle.generation, 0);
        assert_eq!(idle.camera_end, CameraEnd::NotAwaited);
        stepped.turns(2);
        assert_eq!(stepped.starts(), 1, "no start for a hidden window");
        stepped.no_more_answers();
        assert!(stepped.keeper.shared.lock().failed.is_none());
    }

    #[test]
    fn a_hide_during_a_start_with_a_reader_counted_does_not_give_it_up() {
        let mut with_reader = script(1, SteppedEnd::Loop);
        with_reader.readers = Some(ReaderCount::Known(1));
        with_reader.reader_starts = true;
        let stepped = Stepped::new(with_reader);
        stepped.starting();
        stepped.keeper.not_shown();
        assert!(stepped.ask(), "a counted reader keeps the start");
        let running = stepped.wait(|view| view.phase == Phase::Running);
        assert_eq!(running.generation, 1);
        stepped.no_more_answers();
    }

    #[test]
    fn a_lock_during_a_window_start_gives_it_up() {
        let stepped = Stepped::new(script(1, SteppedEnd::Fail(REFUSED)));
        stepped.starting();
        stepped.keeper.set_locked(true);
        assert!(!stepped.ask(), "the lock gives the start up");
        let idle = stepped.wait(|view| view.phase == Phase::Idle);
        assert_eq!(idle.start_error, None);
        assert_eq!(idle.generation, 0);
        stepped.no_more_answers();
    }

    /// With a reader counted, which nothing else gives up.
    #[test]
    fn a_quit_during_any_start_gives_it_up() {
        let mut with_reader = script(1, SteppedEnd::Fail(REFUSED));
        with_reader.readers = Some(ReaderCount::Known(1));
        with_reader.reader_starts = true;
        let stepped = Stepped::new(with_reader);
        stepped.starting();
        stepped.keeper.begin_quit();
        assert!(!stepped.ask(), "the quit gives the start up");
        let ended = stepped.wait(|_| stepped.keeper.thread_ended());
        assert_eq!(ended.phase, Phase::Idle);
        assert_eq!(ended.start_error, None);
        assert_eq!(ended.generation, 0);
    }

    #[test]
    fn a_hide_and_show_between_two_asks_gives_nothing_up() {
        let stepped = Stepped::new(script(2, SteppedEnd::Loop));
        stepped.starting();
        assert!(stepped.ask(), "shown");
        stepped.keeper.not_shown();
        stepped.show();
        assert!(stepped.ask(), "shown again before the ask");
        let running = stepped.wait(|view| view.phase == Phase::Running);
        assert_eq!(running.generation, 1);
        stepped.no_more_answers();
    }

    #[test]
    fn once_not_shown_every_later_ask_of_a_window_start_says_no() {
        let stepped = Stepped::new(script(3, SteppedEnd::Fail(REFUSED)));
        stepped.starting();
        assert!(stepped.ask(), "shown");
        stepped.keeper.not_shown();
        assert!(!stepped.ask(), "hidden");
        assert!(!stepped.ask(), "still hidden");
        let idle = stepped.wait(|view| view.phase == Phase::Idle);
        assert_eq!(idle.start_error, None);
        assert_eq!(idle.generation, 0);
        stepped.no_more_answers();
    }

    #[test]
    fn a_no_is_latched_for_the_rest_of_the_start() {
        let stepped = Stepped::new(script(2, SteppedEnd::Fail(REFUSED)));
        stepped.starting();
        stepped.keeper.not_shown();
        assert!(!stepped.ask(), "hidden");
        stepped.show();
        assert!(!stepped.ask(), "shown again, still no");
        // The shown window starts again at once: its `Idle` can be over
        // before a view, so the recorded announcement is read.
        let seen = stepped.wait_seen(Phase::Idle);
        let idle = seen
            .iter()
            .find(|seen| seen.phase == Phase::Idle)
            .expect("premise: waited for");
        assert_eq!(idle.start_error, None, "{seen:?}");
        assert_eq!(stepped.keeper.view().generation, 0);
        stepped.no_more_answers();
    }

    #[test]
    fn a_start_that_returns_ok_is_kept_whatever_the_question_said() {
        let stepped = Stepped::new(script(1, SteppedEnd::Loop));
        stepped.starting();
        stepped.keeper.not_shown();
        assert!(!stepped.ask(), "premise: hidden");
        let kept = stepped.wait(|view| view.generation == 1);
        assert_eq!(kept.start_error, None);
        assert_ne!(kept.phase, Phase::Starting);
        stepped.no_more_answers();
        // Hidden, no reader counted, signals that keep nothing: the next
        // turn stops it, which bounds how long the camera stays open.
        let stopped = stepped.wait(|view| {
            view.generation == 1 && matches!(view.phase, Phase::Idle | Phase::Stopping)
        });
        assert_eq!(stopped.start_error, None);
    }

    #[test]
    fn an_error_after_only_yes_answers_is_a_failure_though_the_window_is_hidden_at_return() {
        let mut held = script(1, SteppedEnd::Fail(REFUSED));
        held.hold = true;
        let stepped = Stepped::new(held);
        stepped.starting();
        assert!(stepped.ask(), "shown at the ask");
        stepped.keeper.not_shown();
        stepped.release();
        let idle = stepped.wait(|view| view.phase == Phase::Idle);
        assert_eq!(idle.start_error.map(|error| error.error), Some(REFUSED));
        assert!(stepped.keeper.shared.lock().failed.is_some());
        stepped.no_more_answers();
    }

    #[test]
    fn a_capture_other_error_with_no_no_is_a_failure() {
        let other = StageError::capture(CaptureErrorKind::Other);
        let stepped = Stepped::new(script(0, SteppedEnd::Fail(other)));
        let idle = stepped.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
        assert_eq!(idle.start_error.map(|error| error.error), Some(other));
        assert!(stepped.keeper.shared.lock().failed.is_some());
    }

    #[test]
    fn a_start_that_panics_is_a_failure_whatever_the_question_said() {
        let stepped = Stepped::new(script(1, SteppedEnd::Panic));
        stepped.starting();
        stepped.keeper.not_shown();
        assert!(!stepped.ask(), "premise: hidden");
        let idle = stepped.wait(|view| view.phase == Phase::Idle);
        let error = idle.start_error.expect("a panic is a failure");
        assert_eq!(error.error, KEEPER_FATAL);
        assert!(!error.ended_by_itself);
        assert_eq!(idle.generation, 0);
    }

    #[test]
    fn a_given_up_start_stores_the_access_it_read() {
        let mut with_access = script(1, SteppedEnd::Fail(REFUSED));
        with_access.access = Some(Access::Refused);
        let stepped = Stepped::new(with_access);
        stepped.starting();
        assert_eq!(stepped.keeper.view().access, None, "premise");
        stepped.keeper.not_shown();
        assert!(!stepped.ask(), "premise: hidden");
        let idle = stepped.wait(|view| view.phase == Phase::Idle);
        assert_eq!(idle.start_error, None);
        assert_eq!(idle.access, Some(Access::Refused));
    }

    /// A leftover's cell, saying `Ending`.
    fn ending_cell() -> Arc<Mutex<EndState>> {
        Arc::new(Mutex::new(EndState::Ending))
    }

    fn tell(cell: &Mutex<EndState>, state: EndState) {
        *cell.lock().unwrap_or_else(PoisonError::into_inner) = state;
    }

    #[test]
    fn left_behind_is_not_asked_after_ok() {
        let mut ok = script(0, SteppedEnd::Loop);
        ok.leftover = Leftover::Panics;
        let stepped = Stepped::new(ok);
        stepped.wait(|view| view.phase == Phase::Running);
        stepped.turns(2);
        assert_eq!(stepped.left_asked(), 0);
        assert_eq!(stepped.keeper.view().phase, Phase::Running);
    }

    #[test]
    fn a_start_that_left_nothing_is_idle_at_once() {
        let stepped = Stepped::new(script(0, SteppedEnd::Fail(REFUSED)));
        let idle = stepped.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
        assert_eq!(idle.camera_end, CameraEnd::NotAwaited);
        assert_eq!(stepped.left_asked(), 1, "asked once, after the start");
        let seen = stepped.wait_seen(Phase::Idle);
        let phases: Vec<Phase> = seen.iter().map(|seen| seen.phase).collect();
        assert_eq!(phases, [Phase::Starting, Phase::Idle], "{seen:?}");
    }

    #[test]
    fn what_a_given_up_start_left_behind_is_awaited_like_a_stopped_camera() {
        let cell = ending_cell();
        let mut left = script(1, SteppedEnd::Fail(REFUSED));
        left.leftover = Leftover::Driven(Arc::clone(&cell));
        let stepped = Stepped::new(left);
        stepped.starting();
        stepped.keeper.not_shown();
        assert!(!stepped.ask(), "premise: hidden");
        let stopping = stepped.wait(|view| view.phase == Phase::Stopping);
        assert_eq!(stopping.camera_end, CameraEnd::Awaited);
        assert_eq!(stopping.start_error, None, "given up, not failed");
        stepped.show();
        stepped.turns(2);
        assert_eq!(stepped.starts(), 1, "no start while the leftover lives");
        tell(&cell, EndState::NotEnded);
        let overdue = stepped.wait(|view| view.camera_end == CameraEnd::Overdue);
        assert_eq!(overdue.phase, Phase::Stopping);
        assert_eq!(stepped.starts(), 1);
        tell(&cell, EndState::Ended(How::Terminated));
        stepped.wait(|_| stepped.starts() == 2);
        assert_eq!(stepped.keeper.view().camera_end, CameraEnd::NotAwaited);
    }

    #[test]
    fn what_a_failed_start_left_behind_is_awaited_too() {
        let cell = ending_cell();
        let mut left = script(0, SteppedEnd::Fail(REFUSED));
        left.leftover = Leftover::Driven(Arc::clone(&cell));
        let stepped = Stepped::new(left);
        let stopping = stepped.wait(|view| view.phase == Phase::Stopping);
        assert_eq!(stopping.camera_end, CameraEnd::Awaited);
        assert_eq!(stopping.start_error.map(|error| error.error), Some(REFUSED));
        stepped.turns(2);
        assert_eq!(stepped.keeper.view().phase, Phase::Stopping);
        tell(&cell, EndState::Ended(How::Terminated));
        let idle = stepped.wait(|view| view.phase == Phase::Idle);
        assert_eq!(idle.camera_end, CameraEnd::NotAwaited);
        // A settle that re-armed the start would start it at the next turn.
        stepped.turns(2);
        assert_eq!(stepped.starts(), 1, "a failed start waits for its re-arm");
    }

    #[test]
    fn a_failed_start_keeps_its_error_through_the_leftover_s_end() {
        let chosen = CameraChoice::Chosen {
            id: DeviceId("1".to_owned()),
            name: "A".to_owned(),
        };
        let cell = ending_cell();
        let mut left = script(0, SteppedEnd::Fail(REFUSED));
        left.leftover = Leftover::Driven(Arc::clone(&cell));
        left.camera = chosen.clone();
        left.access = Some(Access::Granted);
        let stepped = Stepped::new(left);
        let error = Some(StartError {
            error: REFUSED,
            ended_by_itself: false,
        });
        let during = stepped.wait(|view| view.phase == Phase::Stopping);
        assert_eq!(during.start_error, error, "during");
        assert_eq!(during.camera_end, CameraEnd::Awaited, "during");
        tell(&cell, EndState::Ended(How::Terminated));
        let after = stepped.wait(|view| view.phase == Phase::Idle);
        assert_eq!(after.start_error, error, "after");
        assert_eq!(after.access, Some(Access::Granted), "after");
        assert!(after.camera_chosen, "after");
        let state = stepped.keeper.shared.lock();
        assert_eq!(state.started_on, Some(chosen), "after");
        assert!(state.failed.is_some(), "after: the record stands");
    }

    #[test]
    fn no_announce_reads_idle_while_a_leftover_lives() {
        let cell = ending_cell();
        let mut left = script(0, SteppedEnd::Fail(REFUSED));
        left.leftover = Leftover::Driven(Arc::clone(&cell));
        let stepped = Stepped::new(left);
        stepped.wait(|view| view.phase == Phase::Stopping);
        stepped.turns(2);
        tell(&cell, EndState::Ended(How::Terminated));
        let seen = stepped.wait_seen(Phase::Idle);
        assert!(
            seen.iter().any(|seen| seen.phase == Phase::Stopping),
            "premise: {seen:?}"
        );
        assert!(
            !seen
                .iter()
                .any(|seen| seen.phase == Phase::Idle && seen.leftover == Some(EndState::Ending)),
            "{seen:?}"
        );
    }

    #[test]
    fn the_first_announcement_after_a_failed_start_with_a_leftover_is_not_resting() {
        let cell = ending_cell();
        let mut left = script(0, SteppedEnd::Fail(REFUSED));
        left.leftover = Leftover::Driven(Arc::clone(&cell));
        let stepped = Stepped::new(left);
        let seen = stepped.wait_seen(Phase::Stopping);
        let starting = seen
            .iter()
            .position(|seen| seen.phase == Phase::Starting)
            .expect("premise: a start");
        let first = seen.get(starting + 1).expect("an announcement after it");
        assert_eq!(first.phase, Phase::Stopping, "{seen:?}");
        assert_eq!(first.camera_end, CameraEnd::Awaited, "{seen:?}");
        assert!(first.start_error.is_some(), "{seen:?}");
    }

    #[test]
    fn a_panic_inside_left_behind_is_not_released() {
        let mut left = script(0, SteppedEnd::Fail(REFUSED));
        left.leftover = Leftover::Panics;
        let stepped = Stepped::new(left);
        let stopping = stepped.wait(|view| view.phase == Phase::Stopping);
        assert_eq!(stopping.camera_end, CameraEnd::Overdue);
        stepped.turns(2);
        let still = stepped.keeper.view();
        assert_eq!(still.phase, Phase::Stopping);
        assert_eq!(still.camera_end, CameraEnd::Overdue);
        assert_eq!(stepped.left_asked(), 1);
        assert_eq!(stepped.starts(), 1);
    }

    /// Every field but the two gated ones comes out as it went in, under
    /// every switch, shown or not: with those two put back to the user's
    /// values, the result is the user's settings.
    #[test]
    fn effective_touches_no_other_field() {
        let mut user = crate::settings::UserSettings::default().pipeline(false);
        user.margin = garim_core::CoverMargin::VeryGenerous;
        user.render.background = garim_render::BackgroundEffect::Blur;
        user.face_lost = garim_core::FaceLostSetting::ShowAsIs;
        user.covering = garim_core::Covering::Off;
        for needs in SWITCHES {
            for shown in [false, true] {
                let got = effective(user, shown, needs);
                let restored = pipeline::Settings {
                    face_lost: user.face_lost,
                    covering: user.covering,
                    ..got
                };
                assert_eq!(restored, user, "{needs:?}, {shown}");
            }
        }
    }
}
