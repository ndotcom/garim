// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture trait every per-system backend implements, and the types it
//! lists devices and formats with.
//!
//! A backend converts each camera picture once, on its capture thread, into
//! a pooled BGRA frame at the requested output size (ADR-0013, ADR-0017),
//! and hands consumers a [`PooledFrame`](crate::PooledFrame) through their
//! [`FrameReceiver`]. No platform type and no camera buffer crosses the
//! trait.

use std::num::{NonZeroU8, NonZeroU32};
use std::sync::Arc;
use std::time::{Duration, Instant};

use garim_core::{FrameSize, StageError};

use crate::convert::Matrix;
use crate::handoff::FrameReceiver;

/// A camera system: lists devices and formats, and opens one device.
///
/// Errors follow the W3C vocabulary of [`garim_core::CaptureErrorKind`]:
/// `Permission` when access is refused or not yet granted, `NotFound` for an
/// unknown or unplugged device, `Busy` when the device is held elsewhere
/// (including by a second `open` here), `FormatNotOffered` when no size
/// has one side equal to the output's (or the output size has an odd side),
/// and `Other` for the rest, each with the kind's own recovery. A system
/// without a backend returns `Fatal` (`NoBackend`). No backend returns
/// `NoCamera`: the caller decides it from the device list.
///
/// The host calls every method from its control thread; for
/// `default_device` and `open` that thread is the host's keeper thread.
/// A system used as a capture process's listing is also called by that
/// camera's reader thread (`garim-capture-ring`): `devices` and
/// `default_device`, with no lock of Garim's held, while the keeper may
/// call any method at the same time; such a system must be `Send + Sync`.
/// The handle
/// [`Capture::reopener`] returns may be called from any thread, and the
/// callback given to [`Capture::on_arrival`] is called from any thread.
pub trait Capture {
    /// An open camera. Dropping it closes it: when the drop returns,
    /// capture has stopped, no further frame is published, every receiver
    /// has been woken and from then on returns `capture(Other)`, and the
    /// device is released, or, on the Windows backend, which cannot keep
    /// that while a reopen's call is in flight or its thread cannot finish
    /// (ADR-0016), released when its thread finishes. Handles still held
    /// stay valid; their memory is freed when the last one drops. A drop
    /// never panics. [`Ends::end`] closes it without waiting and says
    /// whether the close has returned (ADR-0032).
    type Camera: Ends;

    /// The cameras present now. Allocates; not for the frame path.
    fn devices(&self) -> Result<Vec<Device>, StageError>;

    /// The formats `device` offers, reported as the device states them,
    /// without configuring it. Fails with `NotFound` for an unknown id.
    fn formats(&self, device: &DeviceId) -> Result<Vec<DeviceFormat>, StageError>;

    /// The camera to open when the user has chosen none: by default the
    /// first of [`Capture::devices`], in the system's listing order. A
    /// backend may return the system's own choice instead, where the system
    /// names one and the backend's listing contains it, and the first
    /// listed otherwise; it never returns a camera its listing leaves out.
    /// Every backend's reopen, when a user's request finds the camera gone,
    /// opens this same camera ([`Capture::reopener`]; ADR-0013: "the one a
    /// fresh start would open") under [`WhenGone::OpenDefault`]; under
    /// [`WhenGone::NotFound`] it opens none. `Ok(None)` when
    /// no camera is listed; an error of `devices` is returned as it is (a
    /// system without a backend returns `Fatal`). Garim's own camera is
    /// never returned, because no backend's listing contains it: macOS's
    /// listing leaves Garim Camera out, Linux's leaves Garim's v4l2loopback
    /// device out (`linux/nodes.rs`), and on Windows Garim Camera is a
    /// DirectShow filter, which Media Foundation does not list (measured
    /// for an ARM64 process on Windows 11 on ARM; the limits are stated at
    /// `windows/owner.rs`'s `listed` and `choose`). Which
    /// backends return the system's choice is stated on each backend; on
    /// Windows and Linux it is a later task. Allocates; not for the frame
    /// path.
    fn default_device(&self) -> Result<Option<DeviceId>, StageError> {
        Ok(self.devices()?.into_iter().next().map(|device| device.id))
    }

    /// Opens `device` and starts capture at `request.output_size`. Returns
    /// the camera and exactly `request.consumers` receivers, one per
    /// consumer thread; none can be added later. The pool is allocated
    /// here, once.
    fn open(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(Self::Camera, Vec<FrameReceiver>), StageError>;

    /// As [`Capture::open`]; while the open waits for something it can
    /// leave, it asks `wanted` and gives the open up when the answer is no:
    /// an error then, of no particular kind (the caller that made `wanted`
    /// knows it said no). `wanted` is asked on the calling thread only.
    /// Default: asks nothing; an open that runs in this process cannot be
    /// left once begun (ADR-0032).
    fn open_while(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
        wanted: &dyn Fn() -> bool,
    ) -> Result<(Self::Camera, Vec<FrameReceiver>), StageError> {
        let _ = wanted;
        self.open(device, request)
    }

    /// The end of every capture process this capture started that has not
    /// exited. To be asked only when no camera of this capture is alive:
    /// after an open, or a start around it, that did not give the caller a
    /// camera (the answer covers every capture process, so a live camera's
    /// child would be in it too). `None` when there is none (always, for a
    /// capture that opens in this process). The caller watches it as it
    /// watches a camera's ending, so that it says nothing is held only when
    /// no capture process it started is alive (ADR-0032, decision 2).
    fn left_behind(&self, now: Instant) -> Option<Box<dyn Ending>> {
        let _ = now;
        None
    }

    /// Whether this process may use cameras, as the system says now. Never
    /// asks the user and never raises a prompt; opens and lists nothing;
    /// never fails. Default, for a system with no such question (where a
    /// refusal surfaces at `open`): `Granted`.
    fn access_status(&self) -> Access {
        Access::Granted
    }

    /// As [`Capture::access_status`], and when the system is undecided it
    /// asks the user. `on_answer` is called exactly once, with `true` for a
    /// grant, from any thread and possibly before this call returns, if and
    /// only if this call returns `Pending`; otherwise it is dropped unused.
    /// It must not block. Opens and lists nothing; never fails. Default:
    /// `Granted`.
    fn request_access(&self, on_answer: Box<dyn FnOnce(bool) + Send>) -> Access {
        drop(on_answer);
        Access::Granted
    }

    /// A handle that asks `camera` to release its device and open it again
    /// inside the same hand-off: the receivers stay, and the next frame
    /// starts a new capture generation (ADR-0017), so no frame of the old
    /// stream follows the reopen. A reopen that fails reports its error
    /// through those receivers, as any capture error, never to the caller.
    /// See [`Reopener`] for what its two halves may do: one asks, the
    /// other says whether a reopen is under way. `None` when this backend
    /// cannot reopen, the default. Opens nothing by itself; never fails.
    ///
    /// The open's [`CaptureRequest::when_gone`] decides what a reopen
    /// acting for [`ReopenCause::User`] (also when that cause is merged
    /// into a reopen asked for another before that reopen's look-up
    /// decides) does when it finds the camera gone: under
    /// [`WhenGone::OpenDefault`] it opens [`Capture::default_device`];
    /// under [`WhenGone::NotFound`] it opens no other camera and reports an
    /// error through the receivers (`NotFound`, or the loss already
    /// reported). A reopen that finds the camera
    /// present, reopens for `Device` or `Permission`, and this method and
    /// [`Reopener::ask`] themselves, are the same under both. A backend
    /// that cannot reopen ignores the field.
    fn reopener(&self, camera: &Self::Camera) -> Option<Reopener> {
        let _ = camera;
        None
    }

    /// Asks to be told of cameras that arrive: `notify` is called for a
    /// camera that becomes available after this call, never for Garim
    /// Camera and never for a device [`Capture::devices`] would leave out.
    /// Whether a system also announces cameras that were already present
    /// when it first looks is the backend's to state, so a caller must
    /// take a call for a camera that was there all along. The call carries
    /// no device: whoever is woken lists the devices afresh. `notify` runs
    /// on any thread and must not block. The registration is for the life
    /// of the process; a later call replaces `notify`. Opens and lists
    /// nothing; never fails. Default, for a backend that cannot tell:
    /// `notify` is dropped and nothing is ever reported.
    fn on_arrival(&self, notify: OnArrival) {
        drop(notify);
    }
}

/// What is known of an ending ([`Ending::state`]) at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndState {
    /// The close is under way and [`END_FINAL_BOUND`] has not passed.
    Ending,
    /// The close has returned on the system that owns the device: the
    /// camera's hold on it is gone, in the way [`How`] says.
    Ended(How),
    /// The close has not returned within [`END_FINAL_BOUND`], or the
    /// backend knows it never will (a panic, a leak). It can still become
    /// `Ended` unless the backend knows it never will.
    NotEnded,
}

/// How an ended camera let go of its device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// Its close returned by itself: the in-process cameras, and a
    /// process camera whose child exited when asked.
    ByItself,
    /// A child process had to be terminated (ADR-0032).
    Terminated,
}

/// How hard an end may push ([`Ends::end`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Haste {
    /// The camera is asked to close and given [`END_ASK_BOUND`] before
    /// anything is terminated; [`END_FINAL_BOUND`] counts as usual.
    Ordinary,
    /// Garim is leaving: what can be terminated is terminated at the first
    /// look. The in-process cameras ignore the difference.
    Leaving,
}

/// A camera that can be ended with an outcome (ADR-0032). Dropping it
/// instead is still safe, and is never evidence that the device was
/// released.
///
/// On Windows an `open` that timed out returns an error and no camera,
/// while its owner thread goes on and may still open the device, then
/// close it, leak it or hang: nothing holds an [`Ending`] for it, so no
/// outcome is reported for that device. An [`Ending`] also comes from
/// [`Capture::left_behind`], for the capture processes an open or a
/// camera's drop left behind.
pub trait Ends: Send + 'static {
    /// Starts ending the camera and returns at once, without waiting for
    /// the close. When publishing stops depends on the system: the
    /// Windows camera and the fake stop at the call; the macOS camera
    /// publishes until its close runs on the thread that drops it; the
    /// Linux camera can still publish a frame it dequeued before its wake.
    /// `now` is the moment [`END_FINAL_BOUND`] (and [`END_ASK_BOUND`]) is
    /// counted from; `haste` matters only where something can be
    /// terminated (a capture process).
    fn end(self: Box<Self>, haste: Haste, now: Instant) -> Box<dyn Ending>;
}

/// An ending under way. `state` never blocks and may be asked for as long
/// as the caller likes: `NotEnded` can later become `Ended`, unless the
/// backend knows it never will. Dropping it stops the watching and
/// nothing else.
pub trait Ending: Send {
    /// What is known at `now`: `Ending` before [`END_FINAL_BOUND`] has
    /// passed since the `now` given to [`Ends::end`], `NotEnded` from then
    /// on, `Ended` as soon as the close is known to have returned.
    fn state(&mut self, now: Instant) -> EndState;
}

/// ADR-0032: after this long from the `now` given to [`Ends::end`], an
/// ending that has not ended is said to be [`EndState::NotEnded`].
pub const END_FINAL_BOUND: Duration = Duration::from_secs(5);

/// ADR-0032: how long an [`Haste::Ordinary`] end of a capture process
/// waits for the child to exit when asked, before it terminates it.
pub const END_ASK_BOUND: Duration = Duration::from_secs(2);

/// The camera of a system that opens nothing real (a test's listing): it
/// holds no device, so it is ended at once.
impl Ends for () {
    fn end(self: Box<Self>, _haste: Haste, _now: Instant) -> Box<dyn Ending> {
        Box::new(AlreadyEnded)
    }
}

/// Never made, so never ended.
impl Ends for std::convert::Infallible {
    fn end(self: Box<Self>, _haste: Haste, _now: Instant) -> Box<dyn Ending> {
        match *self {}
    }
}

/// An ending that is over before it is watched.
struct AlreadyEnded;

impl Ending for AlreadyEnded {
    fn state(&mut self, _now: Instant) -> EndState {
        EndState::Ended(How::ByItself)
    }
}

/// Called when a camera arrives ([`Capture::on_arrival`]). Any thread;
/// must not block.
pub type OnArrival = Box<dyn Fn() + Send + Sync>;

/// Why a reopen is asked. The capture crate's own type: it names no
/// caller's.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReopenCause {
    /// The system's answer to the camera-access question changed.
    Permission,
    /// A camera arrived.
    Device,
    /// The user asked to try again.
    User,
}

/// What a backend that can reopen a camera gives for it
/// ([`Capture::reopener`]). Both halves hold the camera weakly: neither
/// keeps its device open, and once the camera's drop has begun `ask` does
/// nothing and `reopening` answers `false`.
pub struct Reopener {
    /// Asks for a reopen. A call only queues the request and returns: it
    /// looks nothing up and makes no system call that can block. It may be
    /// called from any thread, any number of times; calls made while a
    /// reopen is in flight count as that one request. It returns nothing:
    /// a failure arrives through the camera's receivers.
    pub ask: Box<dyn Fn(ReopenCause) + Send>,
    /// Whether a reopen is under way: `true` from a request until its run
    /// decides it is not needed, or, once it has acted, until the stream
    /// answers (a frame handed over, or an error the backend posts), the
    /// backend's warm-up bound passes with neither, or the camera closes.
    /// A receiver's own check of a silence (its plain timeout, or the
    /// not-found its backend names for it) is no answer: a receiver can be
    /// handed such an error while this still reads `true`, for at most the
    /// warm-up bound once the reopen has acted, and while a request is
    /// queued or running for as long as that takes. While a request is
    /// queued or its run is starting the device, there is no bound: that
    /// takes as long as the system takes. Once the bound has passed a
    /// further request acts again: a camera silent that long after a start
    /// is taken as not coming. Called from any thread, often (the keeper's
    /// and the window's); it reads a few atomics, copies a small value
    /// under a lock no reopen holds across a system call, and reads the
    /// capture clock: it never blocks on a running reopen and never fails.
    pub reopening: Arc<dyn Fn() -> bool + Send + Sync>,
}

/// Whether this process may use cameras.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Access {
    /// Cameras may be opened; also the answer of a system that never asks.
    Granted,
    /// The system is asking the user now.
    Pending,
    /// The user or a policy said no; only a change in the system's
    /// settings helps.
    Refused,
}

/// A device's stable identifier on its system: the AVFoundation `uniqueID`,
/// the Media Foundation symbolic link, or the V4L2 device path.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct DeviceId(pub String);

/// A camera as the system lists it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Device {
    /// How to open it.
    pub id: DeviceId,
    /// The name the system shows the user.
    pub name: String,
}

/// One format a device offers.
#[derive(Clone, PartialEq, Debug)]
pub struct DeviceFormat {
    /// The picture size.
    pub size: FrameSize,
    /// The device's own four-character pixel format code, as it reports it.
    pub code: [u8; 4],
    /// The frame rates offered at this size and code.
    pub rates: Vec<RateRange>,
}

/// A range of frame rates; `min_fps == max_fps` for a single rate.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RateRange {
    /// Lowest rate, in frames per second.
    pub min_fps: f64,
    /// Highest rate, in frames per second.
    pub max_fps: f64,
}

/// What [`Capture::open`] is asked for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CaptureRequest {
    /// The size of every delivered frame. Fixed while the camera is open;
    /// both sides must be even.
    pub output_size: FrameSize,
    /// The frame rate to ask the device for.
    pub fps: NonZeroU32,
    /// How many consumer threads receive frames (inference, output).
    pub consumers: NonZeroU8,
    /// What a user's reopen does when this camera is gone; fixed for the
    /// camera's life.
    pub when_gone: WhenGone,
}

/// What a reopen for the user's request does when it finds the opened
/// camera gone. Fixed at [`Capture::open`] for the life of that camera.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WhenGone {
    /// Open the camera a fresh start would open
    /// ([`Capture::default_device`]): the behaviour when the user has
    /// chosen no camera.
    OpenDefault,
    /// Open no other camera: the reopen reports an error through the
    /// receivers (`NotFound`, or the loss already reported), as a reopen
    /// for a device's or a permission's cause does.
    /// For a camera the user chose.
    NotFound,
}

/// A device format, as the device runs it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ActiveFormat {
    /// The picture size.
    pub size: FrameSize,
    /// The device's own four-character code.
    pub code: [u8; 4],
    /// The lowest frame rate set.
    pub min_fps: f64,
    /// The highest frame rate set.
    pub max_fps: f64,
}

/// What an open camera has seen, for a person checking a backend
/// (`camera_diagnostics`). Holds no pixel and no buffer.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Diagnostics {
    /// The device's format and rate, read back after start.
    pub active: ActiveFormat,
    /// The pixel format asked of the system.
    pub requested_code: [u8; 4],
    /// The pixel format of the last buffer that arrived, if any.
    pub last_buffer_code: Option<[u8; 4]>,
    /// The last buffer's matrix attachment, if it had a known one.
    pub last_matrix: Option<Matrix>,
    /// Pictures dropped because every pool slot was held.
    pub pool_drops: u64,
    /// Frames the system dropped because the capture thread was busy.
    pub late_drops: u64,
    /// Buffers refused because their pixel format has no layout.
    pub unknown_code: u64,
    /// Buffers of a known code refused: a plane outside the buffer's data,
    /// a plane count unlike the layout's, or a buffer that would not lock;
    /// on Linux also a buffer whose length is zero or beyond its mapping,
    /// or a YUYV frame shorter than its picture.
    pub out_of_bounds: u64,
    /// Buffers the system marked as damaged.
    pub flagged: u64,
    /// Compressed frames the decoder refused: unreadable, cut short where
    /// it can tell, larger than its marker buffer, or stating another size.
    pub undecoded: u64,
}

#[cfg(test)]
pub(crate) mod tests {
    use garim_core::{CaptureErrorKind, Recovery, Stage};

    use super::*;

    /// A camera system that lists what it was given and opens nothing.
    pub(crate) struct Listing(pub(crate) Result<Vec<Device>, StageError>);

    impl Capture for Listing {
        type Camera = ();

        fn devices(&self) -> Result<Vec<Device>, StageError> {
            self.0.clone()
        }

        fn formats(&self, _: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
            Ok(Vec::new())
        }

        fn open(
            &self,
            _: &DeviceId,
            _: CaptureRequest,
        ) -> Result<((), Vec<FrameReceiver>), StageError> {
            Err(LISTING_FAILED)
        }
    }

    const LISTING_FAILED: StageError = StageError {
        stage: Stage::Capture(CaptureErrorKind::Other),
        recovery: Recovery::Restart,
    };

    fn device(id: &str) -> Device {
        Device {
            id: DeviceId(id.to_owned()),
            name: id.to_owned(),
        }
    }

    #[test]
    fn the_default_device_is_the_first_listed() {
        let listing = Listing(Ok(vec![device("a"), device("b")]));
        assert_eq!(listing.default_device(), Ok(Some(DeviceId("a".to_owned()))));
    }

    #[test]
    fn no_device_gives_none() {
        assert_eq!(Listing(Ok(Vec::new())).default_device(), Ok(None));
    }

    #[test]
    fn the_default_access_is_granted_and_never_calls_back() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let listing = Listing(Ok(Vec::new()));
        let called = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&called);
        let answer = listing.request_access(Box::new(move |_| flag.store(true, Ordering::SeqCst)));
        assert_eq!(answer, Access::Granted);
        assert_eq!(listing.access_status(), Access::Granted);
        assert!(!called.load(Ordering::SeqCst));
        // The callback was dropped, not kept: only the test holds the flag.
        assert_eq!(Arc::strong_count(&called), 1);
    }

    #[test]
    fn the_default_backend_cannot_reopen() {
        assert!(Listing(Ok(Vec::new())).reopener(&()).is_none());
    }

    #[test]
    fn the_default_backend_reports_no_arrival() {
        use std::sync::Arc;

        let kept = Arc::new(());
        let held = Arc::clone(&kept);
        Listing(Ok(Vec::new())).on_arrival(Box::new(move || drop(Arc::clone(&held))));
        // The callback was dropped, not kept: only the test holds `kept`.
        assert_eq!(Arc::strong_count(&kept), 1);
    }

    #[test]
    fn the_unit_camera_is_ended_at_once() {
        // An arbitrary origin; no assertion rests on the clock.
        let now = Instant::now();
        let mut ending = Box::new(()).end(Haste::Ordinary, now);
        assert_eq!(ending.state(now), EndState::Ended(How::ByItself));
        assert_eq!(
            ending.state(now + END_FINAL_BOUND),
            EndState::Ended(How::ByItself)
        );
    }

    #[test]
    fn the_default_open_while_calls_open() {
        use std::cell::Cell;

        let asks = Cell::new(0_u32);
        let no = || {
            asks.set(asks.get() + 1);
            false
        };
        let request = CaptureRequest {
            output_size: FrameSize::new(4, 2).unwrap(),
            fps: NonZeroU32::MIN,
            consumers: NonZeroU8::MIN,
            when_gone: WhenGone::NotFound,
        };
        let opened = Listing(Ok(Vec::new())).open_while(&DeviceId(String::new()), request, &no);
        // `Listing::open`'s own error, not a give-up: the default asks nothing.
        assert_eq!(opened.map(|_| ()), Err(LISTING_FAILED));
        assert_eq!(asks.get(), 0);
    }

    #[test]
    fn the_default_capture_leaves_nothing_behind() {
        // An arbitrary origin; no assertion rests on the clock.
        assert!(
            Listing(Ok(Vec::new()))
                .left_behind(Instant::now())
                .is_none()
        );
    }

    #[test]
    fn a_listing_error_is_returned() {
        assert_eq!(
            Listing(Err(LISTING_FAILED)).default_device(),
            Err(LISTING_FAILED)
        );
    }
}
