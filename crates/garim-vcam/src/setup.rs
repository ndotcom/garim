// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether this system's camera driver is set up for Garim Camera, and the
//! user's one step to set it up where the system has one: on macOS the
//! activation of the camera extension the app carries (ADR-0012). Other
//! systems report a missing driver through `SessionState` as before; here
//! they answer `NotApplicable`.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// What the setup guide draws. `Copy`; read with [`DriverSetupHandle::state`]
/// or, with the other facts of the same publication, with
/// [`DriverSetupHandle::snapshot`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverSetup {
    /// Windows, Linux and others: this step does not exist there. Not "ready":
    /// those systems report a missing driver through `SessionState`.
    NotApplicable,
    /// macOS: not known yet. Lasts until the launch step has ended (at most
    /// the read's 5 s plus the request's cap); while the extension's state
    /// could not be read and fewer than three reads in a row have failed;
    /// and while a switched-on copy is known but the camera is not listed,
    /// until the settle time has passed and a read made during it has
    /// confirmed the copy (this includes the time before the reader watch's
    /// first look when the launch found the copy on). Drawn as "checking".
    Unknown,
    /// The system knows no usable copy, and the camera is not listed.
    NotRequested,
    /// The system knows a copy that is not switched on (never approved, or
    /// switched off by the user), or this run's request waits for the user's
    /// approval: the user's step is in System Settings.
    AwaitingApproval,
    /// Garim Camera's device is listed in this process.
    Approved,
    /// A copy is switched on, but this process cannot see the camera after
    /// the settle time: Garim must be restarted.
    ApprovedNotVisible,
    /// This run's request was answered "completes after a restart of the
    /// Mac". Not rebuilt by a later process (that one reads `AwaitingApproval`).
    AfterRestart,
    /// This run's request failed or gave no answer within its cap, or no
    /// request can succeed from here, or the extension's state could not be
    /// read ([`SetupFailure::StateUnreadable`]).
    Failed(SetupFailure),
    /// macOS: the extension came into place in this process after its
    /// launch step had ended and before the reader watch first looked (a
    /// first approval; a copy switched on in System Settings while Garim
    /// waited): the camera is being found. Followed by `Approved`, or by
    /// `ApprovedNotVisible` when the settle time passes; it also ends when
    /// the copy turns out to be off again, or at its own bound of twice the
    /// settle time, after which the state is whatever is then known
    /// (`Unknown`, or `Failed(StateUnreadable)`). Never begins when the launch
    /// itself found the copy on, nor once the watch has looked.
    Finding,
}

/// Why setting up failed. The system's error number is logged; no text of
/// the system's reaches this value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupFailure {
    /// Garim does not run from an installed bundle in `/Applications`.
    NotInstalledBundle,
    /// The system's policy (an administrator's profile) forbids it.
    BlockedByPolicy,
    /// The bundle or its extension is broken: entitlement, signature,
    /// identifier, validation.
    InvalidBundle,
    /// Anything else, including an error from another domain and a request
    /// the system did not answer within its cap.
    Other,
    /// The system did not answer about the extension's state, three times
    /// running (reads about 5 s apart). The camera system has been allowed
    /// to start without knowing it ([`SetupSnapshot::may_open`]). Not final:
    /// the caller may retry with [`DriverSetupHandle::refresh`], and the
    /// first read that answers replaces this value.
    StateUnreadable,
}

/// The driver's facts as one published value, read at once, so a reader
/// never pairs a state from one publication with a flag from another.
/// `requests_at_rest` also takes in the calls of
/// [`DriverSetupHandle::request`] not yet stepped, read beside that value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetupSnapshot {
    /// As [`DriverSetupHandle::state`].
    pub state: DriverSetup,
    /// As [`DriverSetupHandle::camera_listed`].
    pub listed: Option<bool>,
    /// A switched-on copy of the extension is known: the last read that
    /// answered found one, or this run's own request completed (trusted over
    /// a read that still shows the copy off, for up to the settle time after
    /// the completion). Turns `false` again when a read shows the copy off.
    /// `true` where the step does not exist.
    pub in_place: bool,
    /// The camera system may be made: the launch step has ended and the
    /// extension is in place, or the driver cannot say (not an installed
    /// bundle; its state unreadable three times running; the driver broken
    /// by a panic after the launch step, or not answering for longer than
    /// the launch step's limit). Once `true` it stays `true` for the process. A change made by
    /// the clock alone (that limit passing) is seen only when the snapshot is
    /// next read: it wakes nobody. `true` where the step does not exist.
    pub may_open: bool,
    /// This run replaced the installed extension, and Garim Camera has not
    /// yet stayed listed for one period of the reader watch. Always `false`
    /// where there is no camera extension.
    pub replacing: bool,
    /// Garim Camera is listed to this process, and the copy of the camera
    /// extension that the system runs is the one this bundle carries, with
    /// nothing this run asked of the system still able to replace it. True
    /// exactly when all of these hold: the launch step has ended and every
    /// activation request of this run has had its last answer (a request
    /// given up at its 5 s cap counts until its last answer comes, which
    /// may be never); the last read of the extension's state that answered
    /// was submitted after that, and shows a switched-on copy, not being
    /// uninstalled, with both of the bundled extension's version strings,
    /// no switched-on copy of other or unknown versions (not even one being
    /// uninstalled), and no copy of other or unknown versions awaiting
    /// approval; since the first of the reads in a row that showed this,
    /// the reader watch has listed the camera at two looks in a row (the
    /// second began after that read had answered); this process never took
    /// in a look that listed the camera while the last read showed a
    /// switched-on copy of other or unknown versions (such a process cannot
    /// see a replaced device: false for the rest of the process); no request
    /// of this run answered "after a restart of the Mac"; and the bundled
    /// extension's versions could be read at start. Turns `false` when a
    /// look does not list the camera, when the button asks for a request
    /// (whether or not the system takes it), when a
    /// read answers that shows otherwise, and, for the rest of the process,
    /// when the driver is broken by a panic; a read that fails leaves it as
    /// it was, and so does a read that shows the same again. A change wakes
    /// as any other does. A read that lags and still shows the old version
    /// when the new device is listed keeps it `false` until a later read.
    /// What the system does to a request given up at its cap when the
    /// button submits a new one is not measured (it is `false` while either
    /// is outstanding). The condition about a look that listed the camera
    /// beside a switched-on copy of other versions sees only a read that has
    /// answered: a look that lists the old device while no read has answered
    /// (the launch read pending or failed) is not recorded. Since a failed
    /// read leaves it as it was, it can stay `true` after the system reports
    /// a change of the extension if every read after that fails; a caller
    /// that needs "true and the state readable" looks at both. Always
    /// `false` where there is no camera extension, and in a Garim that does
    /// not run from an installed bundle.
    pub listed_stays: bool,
    /// No activation request of this run is outstanding, and the driver
    /// will submit none by itself. On macOS, true exactly when all of these
    /// hold: the launch step has ended (by its own end, not by its limit
    /// passing); no activation request of this run is alive (one the system
    /// answered "needs approval" stays alive until it ends, which may be
    /// never); none that was given up at its 5 s cap is still without its
    /// last answer (which may never come); every call of
    /// [`DriverSetupHandle::request`] so far has been stepped by the driver
    /// (so it is `false` from the moment such a call returns until the
    /// driver has dealt with it, whether or not a request is submitted);
    /// and the driver has not been broken by a panic (then `false` for the
    /// rest of the process). It holds for the moment it is read: while it
    /// is `true`, an activation is submitted only if `request` is called,
    /// so a caller that acts on it must not call `request` in between. It
    /// speaks of this process's requests only: what the system still holds
    /// from an earlier run of Garim (an entry awaiting approval, seen only
    /// in a read of the extension's state) is not in it. A change wakes as
    /// any other does, except that its turning `false` by a call of
    /// `request` wakes nobody before that call is stepped. `true` where
    /// there is no camera extension, and, in a Garim that does not run from
    /// an installed bundle, once the launch step has ended. The fake's
    /// value is whatever its setter last said.
    pub requests_at_rest: bool,
}

/// Asked for a repaint after a change of [`DriverSetupHandle::snapshot`]
/// (other than one made by the clock alone, or by a call of
/// [`DriverSetupHandle::request`] before the driver has stepped it). Runs on
/// any thread with no lock of the handle held; it must only ask for a
/// repaint.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// The process's one driver setup, from [`system_driver_setup`]. Cheap to
/// clone (one `Arc`); `Send + Sync`, because the window's thread reads it
/// while the keeper's thread waits on it and the system's queue writes it.
#[derive(Clone)]
pub struct DriverSetupHandle {
    inner: Arc<Inner>,
}

const _: () = {
    const fn shared<T: Send + Sync + Clone>() {}
    shared::<DriverSetupHandle>();
};

enum Inner {
    #[cfg(not(target_os = "macos"))]
    NotApplicable,
    #[cfg(target_os = "macos")]
    System(crate::macos::setup::Driver),
    #[cfg(any(test, feature = "fake"))]
    Fake(FakeState),
}

static SETUP: OnceLock<DriverSetupHandle> = OnceLock::new();

/// This process's driver setup, for a start WITH a window. The first call
/// makes it and, on macOS, starts the launch step; every later call returns
/// the same handle, so no second driver can read or submit. A start without
/// a window must not call it: at launch it may replace an extension that a
/// meeting app is reading.
///
/// On macOS it returns at once, having queued the launch step on a private
/// queue. From an installed bundle in `/Applications` the step is one read
/// of the extension's state (never prompts), bounded at 5 s; then, only when
/// the system already has a switched-on copy, one activation request (the
/// update path), whose first answer, or its 5 s cap, ends the step. Outside
/// an installed bundle nothing is ever submitted to the system, not even the
/// read, and the step ends at once. Elsewhere: `NotApplicable`; no thread
/// and no queue; one allocation, the handle's; its step has already ended.
pub fn system_driver_setup() -> DriverSetupHandle {
    SETUP
        .get_or_init(|| DriverSetupHandle {
            inner: Arc::new(system_inner()),
        })
        .clone()
}

#[cfg(target_os = "macos")]
fn system_inner() -> Inner {
    Inner::System(crate::macos::setup::Driver::system())
}

#[cfg(not(target_os = "macos"))]
fn system_inner() -> Inner {
    Inner::NotApplicable
}

impl DriverSetupHandle {
    /// The folded value. Any thread; one atomic load; never blocks or prompts.
    pub fn state(&self) -> DriverSetup {
        match *self.inner {
            #[cfg(not(target_os = "macos"))]
            Inner::NotApplicable => DriverSetup::NotApplicable,
            #[cfg(target_os = "macos")]
            Inner::System(ref driver) => driver.state(),
            #[cfg(any(test, feature = "fake"))]
            Inner::Fake(ref fake) => fake.snapshot().state,
        }
    }

    /// Whether Garim Camera's device was listed and alive at the reader
    /// watch's last look in this process (a look whose system call failed
    /// also reads `Some(false)`). `None` until the watch has looked once,
    /// and always `None` where the system has no such step. One load.
    pub fn camera_listed(&self) -> Option<bool> {
        match *self.inner {
            #[cfg(not(target_os = "macos"))]
            Inner::NotApplicable => None,
            #[cfg(target_os = "macos")]
            Inner::System(ref driver) => driver.camera_listed(),
            #[cfg(any(test, feature = "fake"))]
            Inner::Fake(ref fake) => fake.snapshot().listed,
        }
    }

    /// The state, "camera listed", "in place" and "may open" of one
    /// publication. Any thread; never blocks or prompts. On macOS two atomic
    /// loads once `may_open` is `true` (the count of calls of
    /// [`Self::request`] not yet stepped, then the published value); before
    /// that a few more loads and a clock read, and, once the launch step's
    /// limit has passed, the short lock of [`Self::launch_step_ended`].
    /// Elsewhere a constant: `NotApplicable`, not listed, in place, may
    /// open, not `listed_stays`, and its requests at rest.
    pub fn snapshot(&self) -> SetupSnapshot {
        match *self.inner {
            #[cfg(not(target_os = "macos"))]
            Inner::NotApplicable => SetupSnapshot {
                state: DriverSetup::NotApplicable,
                listed: None,
                in_place: true,
                may_open: true,
                replacing: false,
                listed_stays: false,
                requests_at_rest: true,
            },
            #[cfg(target_os = "macos")]
            Inner::System(ref driver) => driver.snapshot(),
            #[cfg(any(test, feature = "fake"))]
            Inner::Fake(ref fake) => fake.snapshot(),
        }
    }

    /// The user's button: one activation request. Returns at once. Does
    /// nothing while a request is in flight, before the launch step has
    /// ended, outside an installed bundle, and where the step does not exist.
    /// A request with no answer of any kind within 5 s is given up:
    /// `Failed(Other)`, and the button works again. A request given up is
    /// still kept until its last answer, which asks one more read of the
    /// extension's state. On macOS, from its return until the driver has
    /// stepped it, the snapshot does not say the requests are at rest, also
    /// where the call then does nothing.
    pub fn request(&self) {
        match *self.inner {
            #[cfg(not(target_os = "macos"))]
            Inner::NotApplicable => {}
            #[cfg(target_os = "macos")]
            Inner::System(ref driver) => driver.request(),
            #[cfg(any(test, feature = "fake"))]
            Inner::Fake(ref fake) => FakeState::count(&fake.requests),
        }
    }

    /// A new read of the extension's state, bounded at 5 s. Never prompts and
    /// never submits an activation; does nothing while a read is in flight,
    /// outside an installed bundle, and where the step does not exist.
    /// Meanwhile the value keeps its last state. The guide calls it while it
    /// is shown.
    pub fn refresh(&self) {
        match *self.inner {
            #[cfg(not(target_os = "macos"))]
            Inner::NotApplicable => {}
            #[cfg(target_os = "macos")]
            Inner::System(ref driver) => driver.refresh(),
            #[cfg(any(test, feature = "fake"))]
            Inner::Fake(ref fake) => FakeState::count(&fake.refreshes),
        }
    }

    /// Replaces the repaint hook ([`Wake`]). Until it is set, changes wake
    /// nobody.
    pub fn set_wake(&self, wake: Wake) {
        match *self.inner {
            #[cfg(not(target_os = "macos"))]
            Inner::NotApplicable => drop(wake),
            #[cfg(target_os = "macos")]
            Inner::System(ref driver) => driver.set_wake(wake),
            #[cfg(any(test, feature = "fake"))]
            Inner::Fake(ref fake) => *fake.lock().wake_mut() = Some(wake),
        }
    }

    /// Whether the launch step has ended, or [`LAUNCH_STEP_LIMIT`] has passed
    /// since the process's driver was made (macOS: a step that hangs must not
    /// hold the camera system back for ever). Any thread; a short lock and a
    /// clock read; never waits.
    pub fn launch_step_ended(&self) -> bool {
        match *self.inner {
            #[cfg(not(target_os = "macos"))]
            Inner::NotApplicable => true,
            #[cfg(target_os = "macos")]
            Inner::System(ref driver) => driver.launch_step_ended(),
            #[cfg(any(test, feature = "fake"))]
            Inner::Fake(ref fake) => fake.lock().ended,
        }
    }

    /// Waits until the launch step has ended, at most [`LAUNCH_STEP_LIMIT`].
    /// Waits at most what is left of that limit; returns whether the step
    /// itself ended, so it can be `false` where `launch_step_ended` is `true`.
    /// For the keeper's thread only (a start may block, `LoopSource::start`);
    /// never call it from the window's thread. Returns at once where the step
    /// does not exist.
    pub fn wait_launch_step(&self) -> bool {
        match *self.inner {
            #[cfg(not(target_os = "macos"))]
            Inner::NotApplicable => true,
            #[cfg(target_os = "macos")]
            Inner::System(ref driver) => driver.wait_launch_step(),
            #[cfg(any(test, feature = "fake"))]
            Inner::Fake(ref fake) => {
                FakeState::count(&fake.waits);
                fake.lock().ended
            }
        }
    }

    /// Takes "camera listed" from `watch`, the process's reader watch, after
    /// each of its looks. Call it once (`listed_stays` relies on it: its two
    /// looks must come from one watch), with the watch made once
    /// [`Self::snapshot`]'s `may_open` is true (when that came from a clock
    /// exit, the driver may never see the camera listed, which is true of
    /// that process). A
    /// watch that is not this system's (a fake) and systems without the step:
    /// nothing.
    pub fn follow_watch(&self, watch: &crate::ReaderWatch) {
        match *self.inner {
            #[cfg(not(target_os = "macos"))]
            Inner::NotApplicable => {}
            #[cfg(target_os = "macos")]
            Inner::System(ref driver) => {
                if let Some(supervisor) = watch.supervisor() {
                    driver.follow(supervisor);
                }
            }
            #[cfg(any(test, feature = "fake"))]
            Inner::Fake(ref fake) => FakeState::count(&fake.follows),
        }
        #[cfg(not(target_os = "macos"))]
        let _ = watch;
    }
}

/// The longest [`DriverSetupHandle::wait_launch_step`] waits: the read's
/// bound plus the request's cap plus 1 s for the queue's latency.
#[cfg(target_os = "macos")]
pub const LAUNCH_STEP_LIMIT: Duration = crate::macos::setup::LAUNCH_STEP_LIMIT;

/// The longest [`DriverSetupHandle::wait_launch_step`] waits: the read's
/// bound plus the request's cap plus 1 s for the queue's latency.
#[cfg(not(target_os = "macos"))]
pub const LAUNCH_STEP_LIMIT: Duration = Duration::ZERO;

/// The longest the set-up takes to first say
/// [`DriverSetup::ApprovedNotVisible`], counted from the answer of the
/// reader watch's first look that says "not listed", when all of these
/// hold:
///
/// 1. The launch step ended by its own flag before the watch was made
///    ([`DriverSetupHandle::wait_launch_step`] returned `true`), in one of
///    three ways: this run's request completed (with or without a
///    replacement); this run's replacement was cancelled by Garim itself
///    because the versions are equal; or the request reached its cap.
/// 2. Reads: every read answers strictly before its bound. For a completed
///    request: a read submitted at or after the completion, and no later
///    than one settle time after it, shows the copy switched on, and no
///    read submitted after that one shows it off (the launch's own read,
///    made before the completion, does not count). For a cancelled
///    replacement and for the cap: every read submitted after the launch's
///    own read shows the copy switched on.
/// 3. Looks: every look says "not listed", and no stretch of 10 s (the
///    settle time less a read's bound) passes without a look.
/// 4. The set-up's queue delivers its timers on time: any lateness of that
///    queue adds to the value one for one.
///
/// Not covered, each named: the time before the first look's answer; a
/// launch step that ended by "needs approval", "after restart" or a
/// failure; a read that fails or does not answer before its bound; no read
/// showing the copy on by one settle time after the completion; a read
/// that shows the copy off after one showed it on; a camera listed and then
/// lost; a read asked from outside (a refresh of the window, a change the
/// system reports), which can put the set-up's own read off and bring the
/// verdict later than this value; no look ever made; a second request by
/// this run.
///
/// Not enforced by any timer: it is what the set-up's timers add up to.
#[cfg(target_os = "macos")]
pub const NOT_LISTED_VERDICT_WITHIN: Option<Duration> =
    Some(crate::macos::setup::NOT_LISTED_VERDICT_WITHIN);

/// `None`: this system has no set-up step, and the set-up never says
/// [`DriverSetup::ApprovedNotVisible`], so there is nothing to wait for (a
/// caller's hold for it is zero). It does not mean "no bound". On macOS
/// this is the longest the set-up takes to say it, counted from the reader
/// watch's first look that says "not listed".
#[cfg(not(target_os = "macos"))]
pub const NOT_LISTED_VERDICT_WITHIN: Option<Duration> = None;

#[cfg(any(test, feature = "fake"))]
use fake::FakeState;
#[cfg(any(test, feature = "fake"))]
pub use fake::{FakeDriverSetup, fake_driver_setup};

#[cfg(any(test, feature = "fake"))]
mod fake {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

    use super::{DriverSetup, DriverSetupHandle, Inner, SetupSnapshot, Wake};

    /// The fake's state, behind the handle's `Arc`.
    pub(super) struct FakeState {
        face: Mutex<Face>,
        pub(super) requests: AtomicUsize,
        pub(super) refreshes: AtomicUsize,
        pub(super) follows: AtomicUsize,
        pub(super) waits: AtomicUsize,
    }

    pub(super) struct Face {
        snapshot: SetupSnapshot,
        pub(super) ended: bool,
        wake: Option<Wake>,
    }

    impl Face {
        pub(super) fn wake_mut(&mut self) -> &mut Option<Wake> {
            &mut self.wake
        }
    }

    impl FakeState {
        pub(super) fn lock(&self) -> MutexGuard<'_, Face> {
            self.face.lock().unwrap_or_else(PoisonError::into_inner)
        }

        pub(super) fn snapshot(&self) -> SetupSnapshot {
            self.lock().snapshot
        }

        pub(super) fn count(counter: &AtomicUsize) {
            counter.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// A handle and its control, for tests. The fake does NOT model the
    /// launch-step limit: `launch_step_ended` answers only whether the test has
    /// ended the step. `wait_launch_step` never blocks and answers the same, so
    /// a step that never ends is modelled by it returning `false` at once.
    /// Its snapshot starts `Unknown`, not listed, in place and may open, and
    /// neither `listed_stays` nor `requests_at_rest`; the last four change
    /// only through the control's setters.
    pub fn fake_driver_setup() -> (DriverSetupHandle, FakeDriverSetup) {
        let inner = Arc::new(Inner::Fake(FakeState {
            face: Mutex::new(Face {
                snapshot: SetupSnapshot {
                    state: DriverSetup::Unknown,
                    listed: None,
                    in_place: true,
                    may_open: true,
                    replacing: false,
                    listed_stays: false,
                    requests_at_rest: false,
                },
                ended: false,
                wake: None,
            }),
            requests: AtomicUsize::new(0),
            refreshes: AtomicUsize::new(0),
            follows: AtomicUsize::new(0),
            waits: AtomicUsize::new(0),
        }));
        let control = FakeDriverSetup {
            inner: Arc::clone(&inner),
        };
        (DriverSetupHandle { inner }, control)
    }

    /// The control of a handle from [`fake_driver_setup`]: what the handle
    /// answers, and how often it was called. Usable from any thread.
    pub struct FakeDriverSetup {
        inner: Arc<Inner>,
    }

    impl FakeDriverSetup {
        fn fake(&self) -> Option<&FakeState> {
            match *self.inner {
                Inner::Fake(ref fake) => Some(fake),
                // Never reached: only `fake_driver_setup` makes a control.
                _ => None,
            }
        }

        /// Ends the launch step: from now on `launch_step_ended` and
        /// `wait_launch_step` answer `true`.
        pub fn end_step(&self) {
            if let Some(fake) = self.fake() {
                fake.lock().ended = true;
            }
        }

        /// What `state` and `camera_listed` (and the snapshot's same two
        /// fields) answer from now on; then calls the wake set with
        /// `set_wake`, if any, with no lock held.
        pub fn set(&self, state: DriverSetup, listed: Option<bool>) {
            self.update(|snapshot| {
                snapshot.state = state;
                snapshot.listed = listed;
            });
        }

        /// What the snapshot's `in_place` answers from now on; then wakes
        /// as [`Self::set`] does.
        pub fn set_in_place(&self, in_place: bool) {
            self.update(|snapshot| snapshot.in_place = in_place);
        }

        /// What the snapshot's `may_open` answers from now on; then wakes
        /// as [`Self::set`] does. Unlike the system's driver, the fake lets
        /// a test turn it back to `false`.
        pub fn set_may_open(&self, may_open: bool) {
            self.update(|snapshot| snapshot.may_open = may_open);
        }

        /// What the snapshot's `replacing` answers from now on; then wakes
        /// as [`Self::set`] does.
        pub fn set_replacing(&self, replacing: bool) {
            self.update(|snapshot| snapshot.replacing = replacing);
        }

        /// What the snapshot's `listed_stays` answers from now on; then
        /// wakes as [`Self::set`] does.
        pub fn set_listed_stays(&self, listed_stays: bool) {
            self.update(|snapshot| snapshot.listed_stays = listed_stays);
        }

        /// What the snapshot's `requests_at_rest` answers from now on; then
        /// wakes as [`Self::set`] does. Independent of the fake's launch
        /// step: a test may say "at rest" without `end_step`, and the fake's
        /// `request` only counts the call and does not change it.
        pub fn set_requests_at_rest(&self, requests_at_rest: bool) {
            self.update(|snapshot| snapshot.requests_at_rest = requests_at_rest);
        }

        fn update(&self, change: impl FnOnce(&mut SetupSnapshot)) {
            let Some(fake) = self.fake() else { return };
            let wake = {
                let mut face = fake.lock();
                change(&mut face.snapshot);
                face.wake.clone()
            };
            if let Some(wake) = wake {
                wake();
            }
        }

        /// How often `request` was called.
        pub fn requests(&self) -> usize {
            self.read(|f| &f.requests)
        }

        /// How often `refresh` was called.
        pub fn refreshes(&self) -> usize {
            self.read(|f| &f.refreshes)
        }

        /// How often `follow_watch` was called.
        pub fn follows(&self) -> usize {
            self.read(|f| &f.follows)
        }

        /// How often `wait_launch_step` was called.
        pub fn waits(&self) -> usize {
            self.read(|f| &f.waits)
        }

        fn read(&self, counter: fn(&FakeState) -> &AtomicUsize) -> usize {
            self.fake()
                .map_or(0, |fake| counter(fake).load(Ordering::Relaxed))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn other_systems_answer_not_applicable_and_request_does_nothing() {
        let setup = system_driver_setup();
        setup.request();
        setup.refresh();
        assert_eq!(setup.state(), DriverSetup::NotApplicable);
        assert_eq!(setup.camera_listed(), None);
        assert!(setup.launch_step_ended());
        assert!(setup.wait_launch_step());
        assert_eq!(LAUNCH_STEP_LIMIT, Duration::ZERO);
        assert_eq!(NOT_LISTED_VERDICT_WITHIN, None);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn elsewhere_the_snapshot_may_open() {
        assert_eq!(
            system_driver_setup().snapshot(),
            SetupSnapshot {
                state: DriverSetup::NotApplicable,
                listed: None,
                in_place: true,
                may_open: true,
                replacing: false,
                listed_stays: false,
                requests_at_rest: true,
            }
        );
    }

    #[test]
    fn the_fake_snapshot_follows_its_setters() {
        let (setup, control) = fake_driver_setup();
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&wakes);
        setup.set_wake(Arc::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
        }));
        let start = SetupSnapshot {
            state: DriverSetup::Unknown,
            listed: None,
            in_place: true,
            may_open: true,
            replacing: false,
            listed_stays: false,
            requests_at_rest: false,
        };
        assert_eq!(setup.snapshot(), start);
        control.set_in_place(false);
        control.set_may_open(false);
        control.set_replacing(true);
        control.set_listed_stays(true);
        control.set_requests_at_rest(true);
        control.set(DriverSetup::Finding, Some(false));
        assert_eq!(
            setup.snapshot(),
            SetupSnapshot {
                state: DriverSetup::Finding,
                listed: Some(false),
                in_place: false,
                may_open: false,
                replacing: true,
                listed_stays: true,
                requests_at_rest: true,
            }
        );
        assert_eq!(setup.state(), DriverSetup::Finding);
        assert_eq!(setup.camera_listed(), Some(false));
        assert_eq!(wakes.load(Ordering::Relaxed), 6);
        control.set_may_open(true);
        assert!(setup.snapshot().may_open);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn system_driver_setup_gives_one_handle_per_process() {
        let first = system_driver_setup();
        let second = system_driver_setup();
        assert!(Arc::ptr_eq(&first.inner, &second.inner));
    }

    #[test]
    fn the_fake_ends_its_step_only_when_told() {
        let (setup, control) = fake_driver_setup();
        assert!(!setup.launch_step_ended());
        assert!(!setup.wait_launch_step());
        control.end_step();
        assert!(setup.launch_step_ended());
        assert!(setup.wait_launch_step());
        assert_eq!(control.waits(), 2);
    }

    #[test]
    fn the_fake_answers_what_it_is_set_to_counts_its_calls_and_wakes() {
        let (setup, control) = fake_driver_setup();
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&wakes);
        setup.set_wake(Arc::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
        }));
        assert_eq!(setup.state(), DriverSetup::Unknown);
        assert_eq!(setup.camera_listed(), None);
        control.set(DriverSetup::Approved, Some(true));
        assert_eq!(setup.state(), DriverSetup::Approved);
        assert_eq!(setup.camera_listed(), Some(true));
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
        setup.request();
        setup.refresh();
        setup.refresh();
        let (watch, _readers) = crate::fake::reader_watch();
        setup.follow_watch(&watch);
        assert_eq!(
            (control.requests(), control.refreshes(), control.follows()),
            (1, 2, 1)
        );
    }
}
