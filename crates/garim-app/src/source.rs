// SPDX-License-Identifier: GPL-3.0-or-later
//! The real loop source: composes the system's camera, the YuNet detector,
//! the bundled cover pictures and the system's virtual camera
//! (`garim_vcam::SystemCamera`) into the loop the keeper starts while the
//! window is shown (ADR-0023 decision 5).
//!
//! Its items are public for the crate's integration tests only
//! (ADR-0023): `main` uses [`RealSource`], the tests build a [`Source`]
//! from fakes with [`Source::from_parts`].
//!
//! Invariants:
//! - what a file check shows fails [`LoopSource::start`] before any camera
//!   opens: no detector source, or a runtime library or model path that is
//!   not a file. What only loading shows (a wrong digest, a library that
//!   will not load) is the pipeline's: the camera opens and the loop sends
//!   neutral frames with the detector reported `Failed` (issue #133);
//! - on every `Err` of `start` the camera, if it was opened, is closed
//!   before `start` returns: it is a local until it moves into
//!   [`Started::camera`];
//! - no frame is touched here; every frame goes through the loop's cover
//!   policy, so no path of this module reaches the raw frame;
//! - a loop's reader count comes from the process's reader watch where
//!   this system has one (ADR-0012, amendment of 2026-12-02), and from the
//!   virtual camera's own signals elsewhere, and is `Unknown` while the
//!   virtual camera feeds nothing, so no reader keeps such a loop; the
//!   session is always the virtual camera's.

use std::num::{NonZeroU8, NonZeroU32};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use garim_capture::{Capture, CaptureRequest, SystemCapture};
use garim_core::{CaptureErrorKind, FrameSize, PolicyConfig, Recovery, Stage, StageError};
use garim_render::CoverArtwork;
use garim_vcam::{ReaderCount, ReaderWatch, SessionState, Signals, SystemCamera, VirtualCamera};

use crate::artwork::{self, cover_factory};
use crate::install::{self, DETECT_FATAL, Paths};
use crate::keeper::{LoopSignals, LoopSource, Started};
use crate::pipeline::{self, DetectorSource, Limits, Pipeline, Preview, yunet_factory};

/// The size every frame is captured, composed and sent at: Garim Camera's
/// one stream size (ADR-0011). Provisional with [`FPS`]: a camera's own
/// choice of size is a later task.
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;

/// The frame rate asked of the camera (ADR-0011). Provisional.
const FPS: NonZeroU32 = match NonZeroU32::new(30) {
    Some(fps) => fps,
    None => NonZeroU32::MIN,
};

/// The loop's time limits. PROVISIONAL: the final values come from the
/// start-up and latency measurements on real cameras.
///
/// `capture_timeout` is five frame periods at 30 fps, as OBS's V4L2 input
/// waits five periods of the negotiated rate
/// (`plugins/linux-v4l2/v4l2-input.c:305` at 6b658101); Blink mutes a
/// track after 25 frame intervals and Chromium's capture delegates poll at
/// one second, so the precedents disagree. Garim takes the short end
/// because `Pipeline::start` requires `capture_timeout < output_limit`, a
/// constraint none of them has. `output_limit` is the driver's freshness
/// limit (ADR-0011).
///
/// Known limit: OBS counts periods of the negotiated rate and only logs;
/// here the value is fixed and each timeout sends a neutral frame, so a
/// camera that falls to 6 fps or lower in dim light mixes neutral frames
/// into the picture. Every start also meets the timeout while the camera
/// warms up (cameras measured on 2026-12-02 took 0.13 to 0.82 s to their
/// first frame); the frames then are neutral, as they should be.
const LIMITS: Limits = Limits {
    capture_timeout: Duration::from_millis(167),
    output_limit: Duration::from_millis(333),
};

/// The error for a camera system that opened the camera but handed back no
/// receiver: a backend bug, which retrying does not fix.
const NO_RECEIVER: StageError = StageError {
    stage: Stage::Capture(CaptureErrorKind::Other),
    recovery: Recovery::Fatal,
};

/// The error for a frame size the loop cannot use; [`WIDTH`] and
/// [`HEIGHT`] are fixed, so this is never returned in practice.
const SIZE_REFUSED: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};

/// Where a loop comes from: a camera system, the detector's files, the
/// cover pictures and a maker of the virtual camera.
pub struct Source<C: Capture, M> {
    capture: C,
    /// From the paths given, or the installation's (`install::installed`).
    detector: Result<DetectorSource, StageError>,
    /// Decoded once (`artwork::load`'s doc: once per process).
    artwork: Result<CoverArtwork, StageError>,
    make_camera: M,
    /// The process's reader watch, where this system has one.
    watch: Option<&'static ReaderWatch>,
}

impl<C: Capture, M> Source<C, M> {
    /// A source of these parts; opens nothing and loads nothing.
    /// `make_camera` is called with the loop's frame size on the loop's
    /// output thread, once per loop. An `Err` detector fails every start
    /// before a camera opens; an `Err` artwork does not fail a start, and
    /// the loop then sends neutral frames (`artwork::cover_factory`).
    pub fn from_parts(
        capture: C,
        detector: Result<DetectorSource, StageError>,
        artwork: Result<CoverArtwork, StageError>,
        make_camera: M,
    ) -> Self {
        Source {
            capture,
            detector,
            artwork,
            make_camera,
            watch: None,
        }
    }

    /// This source with `watch` as the reader count of every loop it
    /// starts. A loop's count is then, in this order: `Unknown` until the
    /// loop's virtual camera is made; `Known(0)` while that camera's
    /// session is `DriverAbsent` (no driver, so nobody reads); `Unknown`
    /// while that session is `NotFeeding` or `NotStarted` (a loop that
    /// feeds nothing is not kept by a reader); otherwise the watch's
    /// count, whatever the virtual camera's own signals say.
    /// A source without a watch reads the virtual camera's count in that
    /// last case. Cannot fail.
    pub fn with_reader_watch(self, watch: &'static ReaderWatch) -> Self {
        Source {
            watch: Some(watch),
            ..self
        }
    }
}

/// The source `main` gives the window: this system's camera and virtual
/// camera.
pub type RealSource = Source<SystemCapture, fn(FrameSize) -> Result<SystemCamera, StageError>>;

impl RealSource {
    /// The source for the runtime library and model at `paths`, or, with
    /// `None`, those of the installation (ADR-0019). Cannot fail: opens no
    /// device and loads no library. Decodes the bundled cover pictures
    /// once. A failure to find the installation or to decode the pictures
    /// is kept and met by each start as [`LoopSource::start`] describes.
    /// Makes the process's reader watch where this system has one
    /// (`garim_vcam::system_reader_watch`); its loops then read their
    /// count from it ([`Source::with_reader_watch`]). Call it once per
    /// process: each call makes, and keeps, another watch.
    pub fn new(paths: Option<Paths>) -> RealSource {
        let detector = paths
            .map_or_else(install::installed, Ok)
            .map(install::detector_source);
        let source: RealSource = Source::from_parts(
            SystemCapture,
            detector,
            artwork::load(),
            garim_vcam::system_camera,
        );
        match garim_vcam::system_reader_watch() {
            // One per process, and kept until exit by the watch's own
            // contract, so leaking loses nothing; it also means the
            // watch's drop, which can block behind a look, never runs on
            // the window's or the keeper's thread.
            Some(watch) => source.with_reader_watch(Box::leak(Box::new(watch))),
            None => source,
        }
    }
}

impl<C, V, M> LoopSource for Source<C, M>
where
    C: Capture + Send,
    C::Camera: Send + 'static,
    V: VirtualCamera + 'static,
    M: Fn(FrameSize) -> Result<V, StageError> + Send + Clone + 'static,
{
    /// Checks the detector's files, opens the default camera with one
    /// consumer at 1280x720 and 30 fps, and starts the loop with the
    /// preview on.
    ///
    /// # Errors
    ///
    /// Before any camera opens: the detector source's error, or stage
    /// `Detect`, `Fatal`, when the runtime library or the model is not a
    /// file or the library's path is not absolute; the device list's error; capture `NotFound` when no camera is
    /// listed. After: the camera's `open` error; capture `Other`, `Fatal`,
    /// when the backend hands back no receiver; `Pipeline::start`'s error.
    /// The camera opened is closed before an error is returned.
    fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError> {
        let detector = self.detector.clone()?;
        check_files(&detector)?;
        let size = FrameSize::new(WIDTH, HEIGHT).map_err(|_| SIZE_REFUSED)?;
        let device = self
            .capture
            .default_device()?
            .ok_or(StageError::capture(CaptureErrorKind::NotFound))?;
        let request = CaptureRequest {
            output_size: size,
            fps: FPS,
            consumers: NonZeroU8::MIN,
        };
        // A local until it moves into `Started`: every return below drops,
        // and so closes, it.
        let (camera, receivers) = self.capture.open(&device, request)?;
        let receiver = receivers.into_iter().next().ok_or(NO_RECEIVER)?;
        let slot = Arc::new(OnceLock::new());
        let pipeline = Pipeline::start(
            receiver,
            size,
            camera_maker(self.make_camera.clone(), size, Arc::clone(&slot)),
            yunet_factory(detector),
            cover_factory(self.artwork.clone(), size),
            settings,
            LIMITS,
            PolicyConfig::default(),
            Arc::new(garim_capture::capture_now),
            Preview::On,
        )?;
        Ok(Started {
            pipeline,
            signals: Arc::new(SlotSignals {
                slot,
                watch: self.watch,
            }),
            camera: Box::new(camera),
        })
    }
}

/// Both of the detector's paths are files, and the library's is absolute
/// (ADR-0019 loads it by absolute path only; the model's path may be
/// relative). A file check only: what the files hold is checked when the
/// loop loads them.
fn check_files(detector: &DetectorSource) -> Result<(), StageError> {
    let library = &detector.runtime_library;
    if library.is_absolute() && library.is_file() && detector.model.is_file() {
        Ok(())
    } else {
        // No path is logged: under a home directory it holds the user's name.
        tracing::error!("the ONNX Runtime library or the face model is not a file");
        Err(DETECT_FATAL)
    }
}

/// The loop's `make_camera`: runs on the output thread, makes the transport
/// and puts its signals in `slot` for [`SlotSignals`].
fn camera_maker<V, M>(
    make: M,
    size: FrameSize,
    slot: Arc<OnceLock<Signals>>,
) -> impl FnOnce() -> Result<V, StageError> + Send + 'static
where
    V: VirtualCamera,
    M: Fn(FrameSize) -> Result<V, StageError> + Send + 'static,
{
    move || {
        let camera = make(size)?;
        // One loop, one call: the slot is empty here.
        let _ = slot.set(camera.signals());
        Ok(camera)
    }
}

/// The loop's signals. Before the output thread made the transport (and
/// when it was never made): `Unknown` readers and the session
/// `NotStarted`. After: the transport's session; `Known(0)` readers while
/// the driver is absent, `Unknown` while the transport feeds nothing, and
/// otherwise the count from the process's reader watch where one was
/// given, the one source of the count for the host's decisions (ADR-0012,
/// amendment of 2026-12-02), else the transport's.
struct SlotSignals {
    slot: Arc<OnceLock<Signals>>,
    watch: Option<&'static ReaderWatch>,
}

impl LoopSignals for SlotSignals {
    fn readers(&self) -> ReaderCount {
        let Some(signals) = self.slot.get() else {
            // A loop still starting is not kept by a reader.
            return ReaderCount::Unknown;
        };
        if signals.session() == SessionState::DriverAbsent {
            // No driver, so nobody reads; this keeps the window's "Garim
            // Camera missing" row rather than reading the watch's `Unknown`.
            return ReaderCount::Known(0);
        }
        if matches!(
            signals.session(),
            SessionState::NotFeeding | SessionState::NotStarted
        ) {
            // A loop that feeds nothing is not kept by a reader, as the
            // transports report `Unknown` here themselves; whether a
            // waiting reader should keep it is the keeper's design
            // (ADR-0012: "Not decided here").
            return ReaderCount::Unknown;
        }
        self.watch
            .map_or_else(|| signals.readers(), ReaderWatch::readers)
    }

    fn session(&self) -> SessionState {
        self.slot
            .get()
            .map_or(SessionState::NotStarted, Signals::session)
    }

    /// True only for a known count above zero. False on `Unknown` is
    /// PROVISIONAL until phase 3 decides what an unknown count means
    /// (`ReaderCount::Unknown`'s doc in `garim-vcam`; ADR-0012 rule 3).
    /// Consequence: with the window hidden, one `Unknown` reading stops the
    /// loop, and nothing starts it again until the window is shown, since a
    /// stopped loop has no signals and `garim-app` does not watch the
    /// camera's use yet. On macOS the count comes from the reader watch, so
    /// it also turns `Unknown` when the watch's queue stalls (two looks
    /// missed, 10 s) or a look runs past 5 s; a hidden-window loop then
    /// stops while a meeting may still read, until the keeper reads the
    /// watch itself (ADR-0012: "Not decided here").
    fn keeps_loop(&self) -> bool {
        matches!(self.readers(), ReaderCount::Known(count) if count > 0)
    }
}
