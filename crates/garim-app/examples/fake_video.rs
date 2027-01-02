// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim's real window on synthetic video, for looking at the window and
//! for smoke runs: `cargo run -p garim-app --example fake_video`, or with
//! the cover style it starts with, `cargo run -p garim-app --example
//! fake_video -- emoji` (`mask`, the default, `mosaic` or `emoji`). So
//! that the badge shows on something other than the first item, `emoji`
//! starts with the cat.
//!
//! Options may stand beside the style word, in any order, each at
//! most once. `--language id`, `de`, `en`, `es`, `fr`, `pl`, `pt-BR`, `tr`,
//! `ru`, `uk`, `ja` or `ko` sets the language the window starts in, as Settings' 언어 would; without it the window
//! follows the system. `--setup <screen>` starts the window on one setup
//! screen (the screens are macOS's; on other systems the example draws
//! them all the same), its seams built from fakes fixed in that state, the
//! fake driver holding the camera system back so the screen stands: `access`
//! (the camera access step: camera access waits for the system's answer,
//! with Garim Camera already set up and listed and the camera system free to
//! open, so it reads "Step 2 of 2"), `checking` (the camera
//! extension's state is not known yet), `install`, `switch-on`,
//! `restart-garim`, `still-missing` (the same state in a process that
//! Garim's restart started: the screen's first step on macOS 15 and later;
//! its second step is not offered), `restart-mac`, `move` (not run from
//! `/Applications`), `blocked` (a policy forbids it), `failed`, `finding`
//! (the extension came into place and Garim is finding the camera) and
//! `unreadable` (the extension's state could not be read). No
//! loop runs behind a setup screen, so the picture stands still. A click
//! there changes no state: the fakes count a request and stay as they
//! are; "Open System Settings" opens the real pane; "Quit Garim" quits
//! the example. `--update <look>` draws 버전's update check row, which
//! the product shows only once a key is compiled in, over a seam that
//! answers without a network (`UpdateSeam::answering`): `idle`, `checking`
//! (shown at once), and `uptodate`, `newer` (0.2.0, released 2026-12-31)
//! and `failed` (shown after a click on the row's button). `--install
//! <state>` (with `--update` only) has 버전 show that state of a newer
//! version's install, about 0.2.0: `nothing`, `not-this-mac`,
//! `not-applications`, `camera-off`, `cannot-change`, `not-this-copy`,
//! `offered`, `downloading`, `ready`, `ready-held`, `installing`,
//! `failed-again`, `failed-by-hand`, `fetch-failed-again` (a download that
//! failed in passing: the line that says to press 지금 설치, and the
//! button) or `fetch-failed-by-hand`. Nothing is downloaded or installed,
//! and a press of 지금 설치 changes nothing. Where a state has two lines, the window
//! chooses as the product does: on macOS the line that says Garim tries by
//! itself while Settings' 자동 업데이트 is on (the default), the other once
//! it is turned off there; on Windows and Linux always the other.
//! `--background none | blur | image` sets the stored background effect
//! (default `none`), and `--model present | missing` decides whether the
//! window is told the background model is usable (default `missing`).
//! With `--model missing` a stored effect cannot run: the 배경 row refuses
//! 흐림 and 이미지 and the strip says what is sent, and the loop's
//! segmenter fails to build, as the product's does without its file. With
//! `--model present` the scripted segmenter calls every pixel the person,
//! so no background shows. The bundled background pictures are offered:
//! the main screen's link 이미지 바꾸기 shows with `--background image
//! --model present`. A picture picked
//! is stored for the run and shown as chosen, but the demo's synthetic
//! preview does not draw it, except with `--face picture` (below).
//! `--colour white | beige | pink | blue | sky | black` sets the stored
//! mask colour, and `--picture <name>` the stored background picture by
//! the bundled picture's own name (`warm-living` to `underwater-window`),
//! beside every face.
//!
//! `--screen main | settings | picker | story | maker | version | licences
//! | licence-text | help` opens the window on that screen, entered as the
//! user's own way there enters it: the picker as from the main screen's
//! link (its Back returns there), `story`, `maker`, `version` and
//! `licences` (가림을 만든 이유, 만든이, 버전, 오픈소스 라이선스) as from
//! Settings (their Back returns to Settings), `licence-text` (the GPL's
//! full text) as from 오픈소스 라이선스' link (its Back returns there),
//! and `language` as Settings
//! scrolled to the language group with its select's list open, for pictures of
//! the list (`--language` and `--theme` choose which), and `language-row` as
//! Settings scrolled so that the language group's heading and field show,
//! with the list closed and nothing focused; `settings-end` as Settings
//! scrolled to its end (the information rows, the licence note and the
//! copyright line), nothing focused; `camera` as Settings with the
//! camera group's list open, and `camera-row` with the group's heading and
//! field shown, its list closed and nothing focused (both are refused
//! without `--cameras`, under which no group shows). `--cameras long |
//! absent | short` makes the fake list cameras with invented names, for pictures of
//! that group: `long` lists four (a short name, two of one name, one of 64
//! characters of Hangul and spaces) and
//! stores the 64-character one; `absent` lists two and stores a camera it
//! does not hold, which the group shows as not connected; `short` lists
//! two with short names that read like real devices and name no maker, in
//! the window's starting language ("USB 카메라" and "내장 카메라" in Korean,
//! "USB Camera" and "Built-in Camera" in every other), and stores the first (a change of
//! language in Settings while it runs does not rename them). The harness's
//! feed starts the loop whatever is chosen. `--screen picker` needs
//! `--background image --model present`, where the main screen draws the
//! link; a `--screen` other than `main` is refused beside `--setup`, whose
//! screen stands in place of the main screen and the picker. `--theme
//! light | dark` draws the window in that theme whatever the system's is;
//! the tray keeps the system's look. `--face square | generated |
//! picture <file.png>` chooses what the detector sees (below). `--mask-shape first | second` sets
//! the stored mask shape, the first or the second of the window's two
//! (default `first`). `--own held | little | missing | refused`, beside
//! `emoji`, stores the user's own picture as the chosen cover and gives the
//! window a synthetic picture made here (no file is read, as everywhere
//! except with `--face picture`): `held` one that
//! covers, `little` one drawn only at its centre (the strip says it covers
//! little), `missing` none (the strip says it cannot be found), `refused`
//! one held and the note of a pick refused as too large. `--shot
//! <file.png>` saves one picture of the window's own drawing (`Shot`) as
//! a PNG file and then quits: the window asks for it at its
//! `--shot-after <frames>`-th drawn frame (1 to 600, default 120, drawn at
//! the display's rate; only beside `--shot`) and the frame after that is
//! pictured, in physical
//! pixels. The window must be on screen, neither covered nor on another
//! Space: a picture of a window not seen is dropped, and a window that
//! draws no frames never asks, so the run then does not end by itself.
//! The file's presence is the result. Its directory must exist and lie
//! outside any git work tree (checked before the window opens, as
//! `replay_measure`'s `--export-dir`), and the file is never
//! overwritten; no path is ever printed. Any other
//! argument, a repeat or a missing value prints
//! one usage line to standard error and exits with 2 before anything is
//! started.
//!
//! It opens no camera, and loads no model except with `--face picture`.
//! With `--face picture <file.png>` the camera's frames are that one still
//! (an 8-bit RGB or RGBA PNG of exactly 1280 x 720, read and checked before
//! the window opens) and the loop is the product's own, with the product's
//! limits: the real face detector, landmark model and mask gate, the
//! landscape segmenter for `--background blur | image` and the real cover.
//! The landscape model is what the product runs on Windows and Linux, and
//! on macOS when the multiclass model is absent; on macOS the product
//! otherwise uses the multiclass model, so a background composite made
//! here can differ from the one a Mac user sees. The multiclass model is
//! not used here because preparing it writes a cache. Only the capture and the virtual
//! camera are fakes, and a feeder thread delivers the still about 30
//! times a second to each loop the keeper starts. It needs
//! `--onnxruntime <absolute path>`; `--detector`, `--landmarks` and
//! `--segmenter` default to the bundled models of this source tree, and
//! each is built once before the window opens, so a missing or wrong
//! file is refused there. It sets no environment variable:
//! `ORT_DISABLE_TELEMETRY=1` and `ORT_RUNNING_UNIT_TESTS=1` must be set
//! (`cargo run` sets both; a binary started directly needs them
//! exported). It is refused beside `--cameras`, `--model missing`,
//! `--setup` and `--own`. Under `mask`, once the mask hold has drawn its
//! first mask, a face whose mask is not drawn is left as the frame is
//! (ADR-0004), so a frame of the still can show the face bare: every
//! picture taken with `--shot` is looked at for a covered face before it
//! leaves scratch; nothing here prevents a bare one.
//!
//! Otherwise the frame loop is the pipeline
//! tests' harness (`tests/pipeline/support.rs`): the fake capture camera,
//! a scripted detector, the real cover drawn over its faces, and the fake
//! virtual camera. With `--face square` (the default) the detector
//! reports a "face" where a coloured square moves across a checkerboard;
//! under `mask` that face is shown blurred, with the note that it is not
//! masked yet: the mask is drawn only on a real face's points, and the
//! scripted landmarks are not a real face's. With `--face generated` the
//! detector and the landmarker report a generated face's points (built
//! once at start, one set per pixel of the face's centre across the
//! frame, each kept only where the product's mask gate says, under each
//! mask kind, that it may start a mask), at the set nearest to the square's
//! centre, under the
//! product's own gate: under `mask` the real mask is drawn by the pose
//! fitted to those points and moves with the square, stopping near the
//! frame's edges where the square runs on. The picture still shows the
//! square, not a face, so this shows the mask's shape, colour, shading
//! and movement, not how it sits on a person. About every 36 minutes the
//! frame counter wraps and the face jumps once; while its new track
//! settles it is covered for a moment by what the hold falls back to (a
//! blur, or the picture standing). A feeder thread delivers about 30
//! synthetic frames a
//! second to whichever loop the keeper started; the loop stops and starts
//! with the window as the real one does.
//!
//! `--row <value>` makes the real keeper and window show one state row of
//! the main screen, through what the loop's source does; nothing is planted
//! in the window. Seven values are starts that fail, every one of them the
//! same way, so the row's button (try again, or choose a camera) fails
//! again the same way: `no-camera` (no camera at all; refused beside
//! `--cameras`), `cannot-open` (the camera is busy), `stopped` (the start
//! timed out), `not-started` (Garim could not start its capture process,
//! ADR-0032), `cover-not-started` (the detector could not be made),
//! `chosen-camera-absent` (the stored camera is not found; needs
//! `--cameras`, of which `absent` fits the row's words) and `camera-format`
//! (the camera offers no usable format; needs `--cameras`, and its button
//! shows once the listing is in). Two values end a loop that ran, on
//! purpose, by a panic of the example's output thread (the scripted clock
//! of the harness, about two seconds into the loop), whose default panic
//! line shows on standard error: `last-sent` stores "show as is" and has
//! the detector report nothing, so an as-is frame is the last one sent
//! (the row that says a reader may still show it); on Windows it shows only
//! once the tray's icon is there, since "show as is" is replaced while it is
//! not; its retry button keeps the row, since a new loop ends at once.
//! `not-released` ends the loop and holds its camera, whose end never comes
//! (the feeder goes on feeding a capture nobody reads, which is harmless
//! because the keeper refuses every start while that end is pending); a
//! quit then takes the keeper's three seconds. These two are for looking at
//! the main screen only: changing the background effect or the face-lost
//! setting in Settings during such a run changes what is shown. `--row`
//! is refused beside `--setup`, a `--screen` other than `main` and `--face
//! picture`; `last-sent` refuses any `--face`, and both refuse `--background
//! blur | image` and `--own`.
//!
//! Not product code: start-up failures end it with `expect` and a message
//! (the harness itself uses `unwrap`). It sets no environment
//! variable; without `--face picture` no runtime is loaded, so the ONNX
//! Runtime switches of `main` do not matter there. Where the system reports no theme and none is
//! forced, the window is light. It is the real window, so on macOS and
//! Windows a click on an address in 만든이 hands it to the system's browser
//! or mail client.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "an example on the tests' harness: a failed start-up ends it with a message"
)]

#[path = "../tests/pipeline/support.rs"]
#[expect(dead_code, reason = "the example uses only part of the harness")]
mod support;

#[path = "replay_measure/export.rs"]
#[expect(dead_code, reason = "the example uses only the directory checks")]
mod export;

#[path = "fake_video/picture.rs"]
mod picture;

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use garim_app::artwork::{BackgroundPicture, Backgrounds, Installed, OwnCovers, OwnPicture};
use garim_app::i18n::{self, LanguageChoice, Locale, Strings};
use garim_app::keeper::{CameraChoice, Listing, LoopSource, RetryHandle, Started};
use garim_app::own_cover::{Refused, Square};
use garim_app::pipeline::Settings;
use garim_app::pipeline::{MaskGate as _, MaskReady};
use garim_app::platform::{self, StartEnvironment};
use garim_app::settings::{ALL_MASK_SHAPES, Swatch, UserSettings};
use garim_app::source::Source;
use garim_app::updater::{
    FailureKind, InstallNotHere, InstallRetry, InstallShown, UpdateState, Version,
};
use garim_app::view_model::OwnFailure;
use garim_app::window::{CameraAccess, DriverSetupSeam, Shot, StartScreen, UpdateSeam};
use garim_capture::fake::FakeCapture;
use garim_capture::{Access, Device, DeviceId, EndState, Ending, Ends, Haste, capture_now};
use garim_core::{CaptureErrorKind, CoverStyle, FaceTrack, FrameSize, Recovery, Stage, StageError};
use garim_render::{BackgroundEffect, EmojiChoice, OwnPick};
use garim_vcam::{DriverSetup, ReaderCount, SetupFailure};
use garim_vision::hooks::{FaceSpec, plausible_face};
use support::{
    Feed, FeedSource, GateStep, LandmarkStep, PointSets, SEGMENT_FATAL, SegmentBuild, Setup,
    detected, moving_face, one, script,
};

/// About 30 frames a second.
const FRAME: Duration = Duration::from_millis(33);

/// How far into its first loop's capture time `--row last-sent` and `--row
/// not-released` poison the harness's scripted clock, which ends the loop
/// by a panic of its output thread: after the as-is frame, which goes out
/// about 600 ms after the loop's first frame on the same clock, and inside
/// `--shot`'s frame budget.
const POISON_AFTER_MS: u64 = 2000;

const USAGE: &str = "usage: fake_video [mask | mosaic | emoji] \
    [--setup access | checking | install | switch-on | restart-garim | still-missing | restart-mac | move | blocked | failed | finding | unreadable] \
    [--language id | de | en | es | fr | pl | pt-BR | tr | ru | uk | ja | ko] [--update idle | checking | uptodate | newer | failed] \
    [--install nothing | not-this-mac | not-applications | camera-off | cannot-change | not-this-copy | offered | downloading | ready | ready-held | installing | failed-again | failed-by-hand | fetch-failed-again | fetch-failed-by-hand] \
    [--background none | blur | image] [--model present | missing] \
    [--screen main | settings | settings-end | picker | story | maker | version | licences | licence-text | help | language | language-row | camera | camera-row] \
    [--theme light | dark] [--face square | generated | picture <file.png>] \
    [--onnxruntime <absolute library path>] [--detector <file>] [--landmarks <file>] \
    [--segmenter <file>] [--mask-shape first | second] \
    [--colour white | beige | pink | blue | sky | black] [--picture <bundled picture name>] \
    [--cameras long | absent | short] [--own held | little | missing | refused] \
    [--row no-camera | cannot-open | stopped | not-started | cover-not-started | chosen-camera-absent | camera-format | last-sent | not-released] \
    [--shot <file.png> [--shot-after <frames, 1 to 600>]] \
    (--row: one state row of the main screen; not beside --setup, a --screen other \
    than main or --face picture; chosen-camera-absent and camera-format need --cameras \
    (absent fits the first), no-camera refuses it; last-sent refuses any --face; \
    last-sent and not-released refuse --background blur | image and --own, and end \
    the loop on purpose by a panic of its output thread, whose line shows on standard \
    error) \
    (--shot: the window must be on screen, not covered, not on another Space; \
    the file's presence is the result; its directory must exist and be outside \
    any git work tree; the file is never overwritten) \
    (--face picture: a 1280 x 720 8-bit RGB or RGBA PNG, with --onnxruntime; \
    the models default to the bundled files of this source tree, so a binary \
    moved elsewhere names them; ORT_DISABLE_TELEMETRY=1 and \
    ORT_RUNNING_UNIT_TESTS=1 must be exported, as cargo run does; not beside \
    --cameras, --model missing, --setup or --own)";

/// The drawn frame at which `--shot` asks for the picture without
/// `--shot-after`. Each counted frame asks for the next at once, so frames
/// come at the display's rate: 120 is about two seconds at 60 Hz and one
/// at 120 Hz. A first value, seen to be enough on the development Mac's
/// display; `--shot-after` sets another.
const SHOT_AFTER_DEFAULT: u32 = 120;

/// The most `--shot-after` takes: at the display's rate, as above, about
/// ten seconds at 60 Hz and five at 120 Hz.
const SHOT_AFTER_MOST: u32 = 600;

/// What the detector reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Face {
    /// The moving square's box, with the harness's scripted landmarks.
    Square,
    /// A generated face's detection and points, following the square.
    Generated,
    /// A still picture as the camera's frames, with the real models
    /// ([`picture`]).
    Picture,
}

/// `--face picture`'s file and its runtime and models, as given; `main`
/// checks them before any window opens.
#[derive(Debug, PartialEq)]
struct Still {
    /// The PNG file, unchecked.
    file: String,
    /// `--onnxruntime`: the ONNX Runtime library (absolute).
    runtime: PathBuf,
    /// `--detector`, `--landmarks`, `--segmenter`: the model files, by
    /// default the bundled ones.
    detector: PathBuf,
    landmarks: PathBuf,
    segmenter: PathBuf,
}

/// `--face picture`'s file and the four options that go with it, as
/// [`parse`] collects them.
#[derive(Default)]
struct StillArguments {
    file: Option<String>,
    runtime: Option<String>,
    detector: Option<String>,
    landmarks: Option<String>,
    segmenter: Option<String>,
}

impl StillArguments {
    /// The value `option` sets.
    fn named(&mut self, option: &str) -> Option<&mut Option<String>> {
        Some(match option {
            "--onnxruntime" => &mut self.runtime,
            "--detector" => &mut self.detector,
            "--landmarks" => &mut self.landmarks,
            "--segmenter" => &mut self.segmenter,
            _ => return None,
        })
    }

    /// With `picture`, the still: the file and the runtime are required,
    /// the models default to the bundled files. Without it, none of these
    /// options may be given: they would be silently unused. `None` when
    /// refused.
    fn checked(self, picture: bool) -> Option<Option<Still>> {
        if !picture {
            let given = [self.runtime, self.detector, self.landmarks, self.segmenter];
            return given.iter().all(Option::is_none).then_some(None);
        }
        let path = |given: Option<String>, dir: &str, file: &str| {
            given.map_or_else(|| picture::bundled(dir, file), PathBuf::from)
        };
        Some(Some(Still {
            file: self.file?,
            runtime: PathBuf::from(self.runtime?),
            detector: path(self.detector, "yunet", garim_app::install::YUNET_FILE),
            landmarks: path(
                self.landmarks,
                "face_landmarks_detector",
                garim_app::install::LANDMARKS_FILE,
            ),
            segmenter: path(
                self.segmenter,
                "selfie_segmenter_landscape",
                garim_app::install::SEGMENTER_FILE,
            ),
        }))
    }
}

/// `--colour`'s words, the settings file's names for the six swatches
/// (`swatch_name` in `settings.rs` is private).
const SWATCHES: [(&str, Swatch); 6] = [
    ("white", Swatch::White),
    ("beige", Swatch::Beige),
    ("pink", Swatch::Pink),
    ("blue", Swatch::Blue),
    ("sky", Swatch::Sky),
    ("black", Swatch::Black),
];

/// The swatch `--colour` names.
fn swatch_named(word: &str) -> Option<Swatch> {
    SWATCHES
        .into_iter()
        .find_map(|(name, swatch)| (name == word).then_some(swatch))
}

/// The bundled background picture `--picture` names, by its own name.
fn picture_named(word: &str) -> Option<BackgroundPicture> {
    BackgroundPicture::ALL
        .into_iter()
        .find(|picture| picture.name() == word)
}

/// The generated face's centre takes one position per whole pixel from
/// here to [`LAST_CENTRE`] of the frame's 128: the face then moves one
/// pixel a frame with the square, its box inside the frame.
const FIRST_CENTRE: u32 = 27;
const LAST_CENTRE: u32 = 101;

/// The generated face at one centre.
struct Position {
    /// The centre's x the face was generated at.
    x: i32,
    /// Its detection, which the detector reports.
    track: FaceTrack,
}

/// Every kept position, and their points for the scripted landmarker in
/// the same order.
struct GeneratedFaces {
    positions: Vec<Position>,
    points: PointSets,
}

impl GeneratedFaces {
    /// The position shown in frame `n`: the one nearest to the centre of
    /// the moving square, so the face walks with it and stands at the
    /// ends of the kept range while the square runs on.
    fn nearest(&self, n: u32) -> usize {
        let square = moving_face(n);
        let centre = square.x + i32::try_from(square.width / 2).unwrap_or(0);
        let distance = |position: &Position| (position.x - centre).abs();
        let nearest = self
            .positions
            .iter()
            .enumerate()
            .min_by_key(|(_, p)| distance(p));
        nearest.map_or(0, |(k, _)| k)
    }
}

/// The generated face at every centre from [`FIRST_CENTRE`] to
/// [`LAST_CENTRE`], at the frame's vertical middle, looking at the camera
/// with eyes 20 pixels apart; a position is kept only where the generator
/// gives a face and the product's mask gate says, under each mask kind,
/// that it may keep and start a mask. Empty when none is kept.
fn generated_faces() -> GeneratedFaces {
    let size = support::size();
    let (mut positions, mut points) = (Vec::new(), Vec::new());
    for x in FIRST_CENTRE..=LAST_CENTRE {
        let spec = FaceSpec {
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            centre: [x as f32, (support::HEIGHT / 2) as f32],
            eye_distance: 20.0,
        };
        let Some((set, track)) = plausible_face(spec, size) else {
            continue;
        };
        // Under both kinds, so a click on the other shape in the window
        // keeps the face masked.
        let ready = ALL_MASK_SHAPES.iter().all(|kind| {
            let readiness = MaskReady::new().readiness(*kind, &track, &set, size);
            readiness.ready && readiness.ready_to_start
        });
        if !ready {
            continue;
        }
        let x = i32::try_from(x).expect("a centre inside the frame");
        positions.push(Position { x, track });
        points.push(set);
    }
    GeneratedFaces {
        positions,
        points: Arc::new(points),
    }
}

/// A loop's setup for the moving square.
fn square_setup(model: Model) -> Setup {
    Setup {
        detect: script(|n| one(moving_face(n))),
        segmenter_builds: script(move |_| segmenter_build(model)),
        ..Setup::default()
    }
}

/// A loop's setup for the generated face: frame `n` shows
/// [`GeneratedFaces::nearest`]'s position to the detector and the
/// landmarker, and the product's gate judges it.
fn generated_setup(faces: &Arc<GeneratedFaces>, model: Model) -> Setup {
    let (detect, landmarks) = (Arc::clone(faces), Arc::clone(faces));
    Setup {
        detect: script(move |n| detected(&detect.positions[detect.nearest(n)].track)),
        landmarks: script(move |n| LandmarkStep::Generated(landmarks.nearest(n))),
        generated: Arc::clone(&faces.points),
        verdicts: script(|_| [GateStep::Real; 2]),
        segmenter_builds: script(move |_| segmenter_build(model)),
        ..Setup::default()
    }
}

/// The setup every loop the keeper starts is given for `face`; `None` when
/// `--face generated` keeps no position, which `main` reports instead of
/// showing a blur under an option that promises a mask. Loop `k` (from 0,
/// as the harness counts) has its scripted clock panic at `poison(k)`, a
/// rule evaluated when the loop starts; under `--row last-sent` its
/// detector reports nothing, so the face-lost setting decides each frame.
fn loop_setups(
    face: Face,
    model: Model,
    row: Option<RowMode>,
    poison: impl Fn(u64) -> Option<u64> + Send + Sync + 'static,
) -> Option<Arc<dyn Fn(u64) -> Setup + Send + Sync>> {
    let base: Arc<dyn Fn(u64) -> Setup + Send + Sync> = match face {
        Face::Square => Arc::new(move |_| square_setup(model)),
        Face::Generated => {
            let faces = Arc::new(generated_faces());
            if faces.positions.is_empty() {
                return None;
            }
            Arc::new(move |_| generated_setup(&faces, model))
        }
        // The still runs the product's loop, not the harness's.
        Face::Picture => return None,
    };
    let nothing = row == Some(RowMode::LastSent);
    Some(Arc::new(move |k| {
        let setup = Setup {
            clock_panics_at: poison(k),
            ..base(k)
        };
        if nothing {
            Setup {
                detect: script(|_| support::NOTHING),
                ..setup
            }
        } else {
            setup
        }
    }))
}

/// The binary's poison rule for `row`, on the feeder's capture time, which
/// counts from `start`. Under the two values that end a loop by itself,
/// loop one's clock panics [`POISON_AFTER_MS`] after that loop starts, and
/// every later loop's at its first read: that read is the start-up frame's,
/// which comes before any send, so a restarted loop ends before it sends
/// and the row stands. Other values poison nothing.
fn poison_rule(
    row: Option<RowMode>,
    start: Instant,
) -> impl Fn(u64) -> Option<u64> + Send + Sync + 'static {
    let ends = matches!(row, Some(RowMode::LastSent | RowMode::NotReleased));
    move |k| {
        if !ends {
            return None;
        }
        if k > 0 {
            return Some(0);
        }
        let elapsed = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        Some(elapsed.saturating_add(POISON_AFTER_MS))
    }
}

/// The bundled background pictures, as the product decodes them; `None`
/// if they do not decode.
fn demo_backgrounds() -> Option<Backgrounds> {
    garim_app::artwork::load()
        .ok()
        .map(|artwork| artwork.backgrounds)
}

/// What `--own` shows of the user's own picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OwnMode {
    /// A picture held that covers a face.
    Held,
    /// A picture held whose drawn part lies under the line: it covers
    /// little of a face.
    Little,
    /// The own picture chosen with none held.
    Missing,
    /// A picture held, and a refused pick's note.
    Refused,
}

/// A synthetic square of side 64, made here (no file is read): opaque
/// blue throughout, or with `little` only its centre 16 by 16 drawn and
/// the rest transparent.
fn demo_square(little: bool) -> Option<Square> {
    const SIDE: u32 = 64;
    let mut rgba = Vec::new();
    for y in 0..SIDE {
        for x in 0..SIDE {
            let drawn = !little || ((24..40).contains(&x) && (24..40).contains(&y));
            rgba.extend(if drawn {
                [0x2F, 0x6F, 0xD8, 0xFF]
            } else {
                [0; 4]
            });
        }
    }
    Square::new(SIDE, rgba)
}

/// The window's own picture slot and refused note for `--own`'s `mode`:
/// none of either without it.
fn demo_own(mode: Option<OwnMode>) -> (Option<OwnCovers>, Option<OwnFailure>) {
    let Some(mode) = mode else {
        return (None, None);
    };
    let slot = OwnCovers::default();
    let square = match mode {
        OwnMode::Held | OwnMode::Refused => demo_square(false),
        OwnMode::Little => demo_square(true),
        OwnMode::Missing => None,
    };
    if let Some(picture) = square.as_ref().and_then(OwnPicture::new) {
        slot.install(picture);
    }
    let note = (mode == OwnMode::Refused).then_some(OwnFailure::Refused(Refused::TooLarge));
    (Some(slot), note)
}

/// Whether the window is told the background model is usable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Model {
    Present,
    Missing,
}

/// What the loop's segmenter build does for `model`: a failed build for a
/// missing model, as the product's factory fails without its file.
fn segmenter_build(model: Model) -> SegmentBuild {
    match model {
        Model::Present => SegmentBuild::Ok,
        Model::Missing => SegmentBuild::Fail(SEGMENT_FATAL),
    }
}

/// Whether the window is told the background model is usable for `model`:
/// it offers the background effects then, and refuses them otherwise.
fn has_segmenter(model: Model) -> bool {
    model == Model::Present
}

/// The newer release `--update newer` answers with.
const NEWER: (&str, &str) = ("0.2.0", "2026-12-31");

/// What `--update` makes the update check answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Idle,
    Checking,
    UpToDate,
    Newer,
    Failed,
}

/// The settings the window starts with for the command line's one optional
/// `argument`; `None` when it names no cover style.
fn starting_settings(argument: Option<&str>) -> Option<UserSettings> {
    let defaults = UserSettings::default();
    let (style, settings) = match argument.unwrap_or("mask") {
        "mask" => (CoverStyle::Mask, defaults),
        "mosaic" => (CoverStyle::Mosaic, defaults),
        "emoji" => (
            CoverStyle::Emoji,
            UserSettings {
                emoji: EmojiChoice::Cat,
                ..defaults
            },
        ),
        _ => return None,
    };
    Some(UserSettings { style, ..settings })
}

/// The setup screen `--setup` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Access,
    Checking,
    Install,
    SwitchOn,
    RestartGarim,
    StillMissing,
    RestartMac,
    Move,
    Blocked,
    Failed,
    Finding,
    Unreadable,
}

/// The cameras `--cameras` lists, for pictures of Settings' camera group.
/// The names are invented.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cameras {
    /// Four cameras: a short name, two of one name, and one of 64
    /// characters of Hangul and spaces, which is stored.
    Long,
    /// Two cameras, and a stored one the listing does not hold.
    Absent,
    /// Two cameras with short names that read like real devices and name
    /// no maker, in the window's language; the first is stored.
    Short,
}

/// A name of 64 characters, the most a label keeps, in Hangul and spaces.
fn long_name() -> String {
    format!("{}회의실 카메라들", "회의실 카메라 ".repeat(7))
}

/// `short`'s two names in `locale`: development tool text, not the
/// product's strings, so not in the translations. Korean has its own
/// names; every other language (German, French, Spanish, Brazilian
/// Portuguese, Polish, Turkish, Indonesian, Russian, Ukrainian and
/// Japanese included) shows the English ones.
fn short_names(locale: Locale) -> [&'static str; 2] {
    match locale {
        Locale::Ko => ["USB 카메라", "내장 카메라"],
        Locale::En
        | Locale::De
        | Locale::Fr
        | Locale::Es
        | Locale::PtBr
        | Locale::Pl
        | Locale::Tr
        | Locale::Id
        | Locale::Ru
        | Locale::Uk
        | Locale::Ja
        | Locale::Pseudo => ["USB Camera", "Built-in Camera"],
    }
}

/// The listing for `cameras`, its first camera the default, and the stored
/// choice beside it; `short`'s names in `locale`.
fn demo_cameras(cameras: Cameras, locale: Locale) -> (Listing, CameraChoice) {
    let device = |id: &str, name: &str| Device {
        id: DeviceId(id.to_owned()),
        name: name.to_owned(),
    };
    let chosen = |id: &str, name: &str| CameraChoice::Chosen {
        id: DeviceId(id.to_owned()),
        name: name.to_owned(),
    };
    let long = long_name();
    let (entries, stored) = match cameras {
        Cameras::Long => (
            vec![
                device("demo-side", "Side Camera"),
                device("demo-desk-1", "Desk Camera"),
                device("demo-desk-2", "Desk Camera"),
                device("demo-long", &long),
            ],
            chosen("demo-long", &long),
        ),
        Cameras::Absent => (
            vec![
                device("demo-desk", "Desk Camera"),
                device("demo-side", "Side Camera"),
            ],
            chosen("demo-gone", "Hallway Camera"),
        ),
        Cameras::Short => {
            let [usb, built_in] = short_names(locale);
            (
                vec![device("demo-usb", usb), device("demo-built-in", built_in)],
                chosen("demo-usb", usb),
            )
        }
    };
    let default = entries.first().map(|device| device.id.clone());
    (Listing { entries, default }, stored)
}

/// The harness's source, listing `cameras`; everything else passes through.
/// The harness's feed opens whatever is chosen, so a stored camera the
/// listing does not hold still starts the demo's loop.
/// The names are those of the window's starting language: a change of
/// language in Settings while it runs does not rename them.
struct ListedSource {
    inner: FeedSource,
    cameras: Cameras,
    locale: Locale,
}

impl ListedSource {
    fn new(inner: FeedSource, cameras: Cameras, locale: Locale) -> ListedSource {
        ListedSource {
            inner,
            cameras,
            locale,
        }
    }
}

// Keeps the defaults of `start_while` and `left_behind`, as its inner source does.
impl LoopSource for ListedSource {
    fn start(&mut self, settings: Settings) -> Result<Started, StageError> {
        self.inner.start(settings)
    }

    fn attach(&mut self, retry: RetryHandle) {
        self.inner.attach(retry);
    }

    fn access(&self) -> Option<Access> {
        self.inner.access()
    }

    fn readers(&self) -> Option<ReaderCount> {
        self.inner.readers()
    }

    fn set_camera(&mut self, camera: &CameraChoice) {
        self.inner.set_camera(camera);
    }

    fn cameras(&self) -> Option<Listing> {
        Some(demo_cameras(self.cameras, self.locale).0)
    }
}

/// The example's loop source for `--row`: the outer wrapper around the
/// source the example uses without it, so that every row comes from what
/// the keeper is handed, never from a value planted in the window.
struct RowSource<S> {
    inner: S,
    mode: RowMode,
}

impl<S: LoopSource> LoopSource for RowSource<S> {
    fn start(&mut self, settings: Settings) -> Result<Started, StageError> {
        self.start_while(settings, &|| true)
    }

    /// A failed-start value fails without starting the inner source: no
    /// loop and no feed, so the feeder waits on feeds that never come.
    fn start_while(
        &mut self,
        settings: Settings,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Started, StageError> {
        if let Some(error) = self.mode.start_error() {
            return Err(error);
        }
        let mut started = self.inner.start_while(settings, wanted)?;
        if self.mode == RowMode::NotReleased {
            started.camera = Box::new(Held {
                _camera: started.camera,
            });
        }
        Ok(started)
    }

    fn left_behind(&mut self, now: Instant) -> Option<Box<dyn Ending>> {
        self.inner.left_behind(now)
    }

    fn attach(&mut self, retry: RetryHandle) {
        self.inner.attach(retry);
    }

    fn access(&self) -> Option<Access> {
        self.inner.access()
    }

    fn readers(&self) -> Option<ReaderCount> {
        self.inner.readers()
    }

    fn set_camera(&mut self, camera: &CameraChoice) {
        self.inner.set_camera(camera);
    }

    fn cameras(&self) -> Option<Listing> {
        self.inner.cameras()
    }
}

/// Holds the harness's camera so the fake capture stays open: its end
/// never comes, which is `--row not-released`'s row. It never calls the
/// inner camera's end and never drops it while the keeper holds the
/// ending. Known limit: the feeder goes on feeding a capture nobody reads;
/// harmless, because the keeper refuses every start while that end is
/// pending.
struct Held {
    _camera: Box<dyn Ends>,
}

impl Ends for Held {
    fn end(self: Box<Self>, _haste: Haste, _now: Instant) -> Box<dyn Ending> {
        self
    }
}

impl Ending for Held {
    /// At once, as the capture trait allows of a close the backend knows
    /// never comes.
    fn state(&mut self, _now: Instant) -> EndState {
        EndState::NotEnded
    }
}

/// `inner`, wrapped for `row` when one is given.
fn for_row<S: LoopSource + 'static>(inner: S, row: Option<RowMode>) -> Box<dyn LoopSource> {
    match row {
        Some(mode) => Box::new(RowSource { inner, mode }),
        None => Box::new(inner),
    }
}

/// The scripted loop's source and the stored camera beside it: the
/// harness's source, listing `cameras` when given ([`ListedSource`]), with
/// [`RowSource`] outermost for `row`. Without `--cameras` the fake lists no
/// camera and the default is stored, so Settings shows no camera group.
fn scripted_source(
    inner: FeedSource,
    cameras: Option<Cameras>,
    locale: Locale,
    row: Option<RowMode>,
) -> (Box<dyn LoopSource>, CameraChoice) {
    match cameras {
        Some(cameras) => (
            for_row(ListedSource::new(inner, cameras, locale), row),
            demo_cameras(cameras, locale).1,
        ),
        None => (for_row(inner, row), CameraChoice::Automatic),
    }
}

/// The state row `--row` asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowMode {
    NoCamera,
    CannotOpen,
    Stopped,
    NotStarted,
    CoverNotStarted,
    ChosenCameraAbsent,
    CameraFormat,
    LastSent,
    NotReleased,
}

/// What else the command line gave, as far as `--row` judges it.
#[derive(Clone, Copy)]
struct RowGiven {
    setup: bool,
    start: StartScreen,
    /// `--face` as given; `None` without it.
    face: Option<Face>,
    background: BackgroundEffect,
    own: bool,
    cameras: bool,
}

impl RowMode {
    /// `Some(error)` for the seven failed-start values: every start fails
    /// with it, so the keeper records a failed start of that kind; `None`
    /// for the two values whose loop runs and ends by itself.
    fn start_error(self) -> Option<StageError> {
        let capture = |kind| Some(StageError::capture(kind));
        match self {
            RowMode::NoCamera => capture(CaptureErrorKind::NoCamera),
            RowMode::CannotOpen => capture(CaptureErrorKind::Busy),
            // A timeout is a kind the window names no failure for: the
            // stopped row with its own strip.
            RowMode::Stopped => capture(CaptureErrorKind::Timeout),
            RowMode::NotStarted => capture(CaptureErrorKind::ProcessNotStarted),
            // Only the stage is read for this row.
            RowMode::CoverNotStarted => Some(StageError {
                stage: Stage::Detect,
                recovery: Recovery::Fatal,
            }),
            RowMode::ChosenCameraAbsent => capture(CaptureErrorKind::NotFound),
            RowMode::CameraFormat => capture(CaptureErrorKind::FormatNotOffered),
            RowMode::LastSent | RowMode::NotReleased => None,
        }
    }

    /// Whether this row can be shown beside `given`. Every row is the main
    /// screen's and comes from the harness's loop, which the still does not
    /// run. `last-sent` needs the detector that reports nothing. The two
    /// values that end the loop by the scripted clock refuse a background
    /// effect: the matte thread reads that clock inside its own catch, so
    /// the picture could show the no-matte look first. `no-camera` is a
    /// start with no camera at all, which a listing contradicts; the two
    /// camera rows need `--cameras` for the stored camera and the button.
    fn stands_with(self, given: RowGiven) -> bool {
        let ends_by_itself = matches!(self, RowMode::LastSent | RowMode::NotReleased);
        let face = match self {
            RowMode::LastSent => given.face.is_none(),
            _ => given.face != Some(Face::Picture),
        };
        let background = given.background == BackgroundEffect::None;
        let cameras = match self {
            RowMode::NoCamera => !given.cameras,
            RowMode::ChosenCameraAbsent | RowMode::CameraFormat => given.cameras,
            _ => true,
        };
        let main = !given.setup && given.start == StartScreen::Main;
        main && face && cameras && !(ends_by_itself && (!background || given.own))
    }
}

/// The row `--row`'s value names.
fn row_named(name: &str) -> Option<RowMode> {
    Some(match name {
        "no-camera" => RowMode::NoCamera,
        "cannot-open" => RowMode::CannotOpen,
        "stopped" => RowMode::Stopped,
        "not-started" => RowMode::NotStarted,
        "cover-not-started" => RowMode::CoverNotStarted,
        "chosen-camera-absent" => RowMode::ChosenCameraAbsent,
        "camera-format" => RowMode::CameraFormat,
        "last-sent" => RowMode::LastSent,
        "not-released" => RowMode::NotReleased,
        _ => return None,
    })
}

/// The command line, checked.
#[derive(Debug, PartialEq)]
struct Options {
    /// The cameras listed; `None` lists none, as the fake capture.
    cameras: Option<Cameras>,
    user: UserSettings,
    setup: Option<Screen>,
    /// What the update check answers; `None` draws no row, as the product
    /// without a key.
    update: Option<Answer>,
    /// What 버전 shows of an install; nothing without `--install`.
    install: InstallShown,
    model: Model,
    /// The screen the window opens on.
    start: StartScreen,
    /// The theme the window is drawn in; `None` follows the system.
    theme: Option<egui::Theme>,
    face: Face,
    /// `--face picture`'s file, runtime and models; `None` for the other
    /// faces.
    still: Option<Still>,
    /// What the window shows of the own picture; `None` leaves it alone.
    own: Option<OwnMode>,
    /// `--shot`'s file as given, unchecked ([`shot_target`] checks it),
    /// and the drawn frame at which the picture is asked.
    shot: Option<(String, NonZeroU32)>,
    /// The state row the keeper is made to show; `None` runs the loop as
    /// usual.
    row: Option<RowMode>,
}

/// The command line's options, in any order, each at most once; `None`
/// for anything else, which `main` answers with [`USAGE`].
fn parse(mut arguments: impl Iterator<Item = String>) -> Option<Options> {
    let (mut style, mut setup, mut language, mut update) = (None, None, None, None);
    let (mut background, mut model) = (None, None);
    let (mut start, mut theme, mut face, mut mask_shape) = (None, None, None, None);
    let (mut cameras, mut own, mut install) = (None, None, None);
    let (mut shot, mut shot_after, mut colour, mut picture) = (None, None, None, None);
    let mut row = None;
    let mut still = StillArguments::default();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--onnxruntime" | "--detector" | "--landmarks" | "--segmenter" => {
                let given = still.named(&argument)?;
                if given.is_some() {
                    return None;
                }
                *given = Some(arguments.next()?);
            }
            "--colour" if colour.is_none() => colour = Some(swatch_named(&arguments.next()?)?),
            "--picture" if picture.is_none() => {
                picture = Some(picture_named(&arguments.next()?)?);
            }
            "--row" if row.is_none() => row = Some(row_named(&arguments.next()?)?),
            "--shot" if shot.is_none() => shot = Some(arguments.next()?),
            "--shot-after" if shot_after.is_none() => {
                shot_after = Some(shot_after_named(&arguments.next()?)?);
            }
            "--install" if install.is_none() => {
                install = Some(install_named(&arguments.next()?)?);
            }
            "--own" if own.is_none() => {
                own = Some(match arguments.next()?.as_str() {
                    "held" => OwnMode::Held,
                    "little" => OwnMode::Little,
                    "missing" => OwnMode::Missing,
                    "refused" => OwnMode::Refused,
                    _ => return None,
                });
            }
            "--cameras" if cameras.is_none() => {
                cameras = Some(match arguments.next()?.as_str() {
                    "long" => Cameras::Long,
                    "absent" => Cameras::Absent,
                    "short" => Cameras::Short,
                    _ => return None,
                });
            }
            "--mask-shape" if mask_shape.is_none() => {
                mask_shape = Some(match arguments.next()?.as_str() {
                    "first" => ALL_MASK_SHAPES[0],
                    "second" => ALL_MASK_SHAPES[1],
                    _ => return None,
                });
            }
            "--setup" if setup.is_none() => setup = Some(screen_named(&arguments.next()?)?),
            "--screen" if start.is_none() => start = Some(start_named(&arguments.next()?)?),
            "--theme" if theme.is_none() => theme = Some(theme_named(&arguments.next()?)?),
            "--face" if face.is_none() => {
                let named = face_named(&arguments.next()?)?;
                if named == Face::Picture {
                    still.file = Some(arguments.next()?);
                }
                face = Some(named);
            }
            "--update" if update.is_none() => update = Some(answer_named(&arguments.next()?)?),
            "--language" if language.is_none() => {
                let locale = Locale::from_tag(&arguments.next()?)?;
                language = Some(LanguageChoice::fixed(locale)?);
            }
            "--background" if background.is_none() => {
                background = Some(match arguments.next()?.as_str() {
                    "none" => BackgroundEffect::None,
                    "blur" => BackgroundEffect::Blur,
                    "image" => BackgroundEffect::Picture,
                    _ => return None,
                });
            }
            "--model" if model.is_none() => {
                model = Some(match arguments.next()?.as_str() {
                    "present" => Model::Present,
                    "missing" => Model::Missing,
                    _ => return None,
                });
            }
            "--setup" | "--language" | "--update" | "--background" | "--model" | "--screen"
            | "--theme" | "--face" | "--mask-shape" | "--cameras" | "--own" | "--install"
            | "--shot" | "--shot-after" | "--colour" | "--picture" | "--row" => {
                return None;
            }
            _ if style.is_none() => style = Some(argument),
            _ => return None,
        }
    }
    // A word that is not one of the options is taken as the style word
    // and judged by `starting_settings`, the one judge of it; a second such
    // word was refused in the loop above.
    let user = starting_settings(style.as_deref())?;
    let still = still.checked(face == Some(Face::Picture))?;
    // The still's loop runs without the harness: the camera-list wrapper
    // holds the harness's source, no loop runs behind a setup screen, the
    // own picture here is a scripted one, and the real segmenter is what a
    // present model means.
    let scripted_only = cameras.is_some() || setup.is_some() || own.is_some();
    if still.is_some() && (scripted_only || model == Some(Model::Missing)) {
        return None;
    }
    let model = match &still {
        Some(_) => Model::Present,
        None => model.unwrap_or(Model::Missing),
    };
    let background = background.unwrap_or_default();
    let start = start.unwrap_or(StartScreen::Main);
    // A setup step draws its own screen in place of the main screen and
    // the picker, so another start screen would be lost under it.
    if setup.is_some() && start != StartScreen::Main {
        return None;
    }
    // The product reaches the picker only by the main screen's link, which
    // is drawn for a stored 이미지 with the background model usable.
    let link_drawn = background == BackgroundEffect::Picture && model == Model::Present;
    if start == StartScreen::Picker && !link_drawn {
        return None;
    }
    // Settings shows its camera group only for a listing: without
    // `--cameras` the fake lists none, and these screens would show no group.
    let camera_screen = matches!(start, StartScreen::CameraList | StartScreen::CameraRow);
    if camera_screen && cameras.is_none() {
        return None;
    }
    // The own picture's row and notes show only under 이모지, where the
    // own picture is then the stored choice.
    if own.is_some() && user.style != CoverStyle::Emoji {
        return None;
    }
    // An install's line stands in the update row, drawn only over a check.
    if install.is_some() && update.is_none() {
        return None;
    }
    // A frame count says when to take a picture, so it needs one.
    if shot_after.is_some() && shot.is_none() {
        return None;
    }
    let shot_after = shot_after.or(NonZeroU32::new(SHOT_AFTER_DEFAULT))?;
    if let Some(row) = row {
        let given = RowGiven {
            setup: setup.is_some(),
            start,
            face,
            background,
            own: own.is_some(),
            cameras: cameras.is_some(),
        };
        if !row.stands_with(given) {
            return None;
        }
    }
    // `last-sent` sends an as-is frame, which only this setting gives; the
    // example's own path carries it into the keeper's settings.
    let face_lost = match row {
        Some(RowMode::LastSent) => garim_app::settings::FaceLost::AsIs,
        _ => user.face_lost,
    };
    let emoji = if own.is_some() {
        EmojiChoice::Own(OwnPick::STORED)
    } else {
        user.emoji
    };
    Some(Options {
        cameras,
        user: UserSettings {
            language: language.unwrap_or_default(),
            background,
            mask_shape: mask_shape.unwrap_or(user.mask_shape),
            emoji,
            colour: colour.unwrap_or(user.colour),
            background_picture: picture.unwrap_or(user.background_picture),
            face_lost,
            ..user
        },
        setup,
        update,
        install: install.unwrap_or(InstallShown::Nothing),
        model,
        start,
        theme,
        face: face.unwrap_or(Face::Square),
        still,
        own,
        shot: shot.map(|file| (file, shot_after)),
        row,
    })
}

/// `--shot-after`'s value: a whole number of drawn frames from 1 to
/// [`SHOT_AFTER_MOST`].
fn shot_after_named(text: &str) -> Option<NonZeroU32> {
    let frames: u32 = text.parse().ok()?;
    if frames > SHOT_AFTER_MOST {
        return None;
    }
    NonZeroU32::new(frames)
}

/// Why `--shot`'s file is refused: its directory's refusal, as
/// `replay_measure`'s export words it, or one of the file's own. Nothing
/// here can hold a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShotRefusal {
    Directory(export::Refusal),
    /// The name is missing or does not end in `.png`.
    NotPng,
    /// The directory's path is not valid Unicode, which the directory
    /// checks take.
    NotText,
    /// Something is at the file's path already: it is never overwritten.
    Exists,
    /// The file's path could not be probed.
    Unreadable(io::ErrorKind),
}

impl ShotRefusal {
    /// Fixed words; an unreadable path prints its error kind only.
    fn words(self) -> String {
        match self {
            ShotRefusal::Directory(refusal) => refusal.words(),
            ShotRefusal::NotPng => "the file's name must end in .png".to_owned(),
            ShotRefusal::NotText => "the directory's path is not valid Unicode".to_owned(),
            ShotRefusal::Exists => "the file exists already; it is never overwritten".to_owned(),
            ShotRefusal::Unreadable(kind) => format!("the file's path could not be read ({kind})"),
        }
    }
}

/// `--shot`'s file checked before any window opens: no git environment
/// variable set (the caller reads them as `var_os(..).is_some()`, so no
/// test touches the environment), a name ending in `.png`, a directory
/// (the current one for a bare name) that exists, resolved to its
/// canonical path and outside every work tree `probe` can see, and
/// nothing at the file's path. `probe` answers whether an entry is at a
/// path, as for [`export::outside_work_trees`]: it is asked about every
/// ancestor's `.git` and then about the file itself. Returns the resolved
/// directory joined with the name, the only path used after. As in
/// `replay_measure`, the directory can be swapped between this check and
/// the write; the write itself never overwrites.
fn shot_target(
    given: &str,
    git_dir_set: bool,
    git_work_tree_set: bool,
    mut probe: impl FnMut(&Path) -> io::Result<()>,
) -> Result<PathBuf, ShotRefusal> {
    if git_dir_set || git_work_tree_set {
        return Err(ShotRefusal::Directory(export::Refusal::GitEnvironment));
    }
    let path = Path::new(given);
    let name = path.file_name().ok_or(ShotRefusal::NotPng)?;
    if Path::new(name).extension().is_none_or(|ext| ext != "png") {
        return Err(ShotRefusal::NotPng);
    }
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let parent = parent.to_str().ok_or(ShotRefusal::NotText)?;
    let dir = export::resolved(parent).map_err(ShotRefusal::Directory)?;
    export::outside_work_trees(&dir, &mut probe).map_err(ShotRefusal::Directory)?;
    let target = dir.join(name);
    match probe(&target) {
        Ok(()) => Err(ShotRefusal::Exists),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(target),
        Err(error) => Err(ShotRefusal::Unreadable(error.kind())),
    }
}

/// [`shot_target`] over this process's environment and the file system;
/// a dangling link counts as an entry.
fn checked_shot(given: &str) -> Result<PathBuf, ShotRefusal> {
    shot_target(
        given,
        std::env::var_os("GIT_DIR").is_some(),
        std::env::var_os("GIT_WORK_TREE").is_some(),
        |entry| fs::symlink_metadata(entry).map(drop),
    )
}

/// Writes `image` to `path` as an 8-bit RGBA PNG, created new: an
/// existing file is an error and is left as it is. egui's pixels are
/// premultiplied; the file's are not. A size that does not fit the format
/// is `InvalidInput` and creates no file. Any failure after the file was
/// made removes it, so a file at the path is a whole picture: its presence
/// is the run's result. Nothing is synced, as in `replay_measure`'s export.
fn write_png(path: &Path, image: &egui::ColorImage) -> io::Result<()> {
    let too_large = |_| io::Error::from(io::ErrorKind::InvalidInput);
    let width = u32::try_from(image.size[0]).map_err(too_large)?;
    let height = u32::try_from(image.size[1]).map_err(too_large)?;
    let file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let written = encode_png(file, width, height, image);
    if written.is_err() {
        // The path is the one this call created its file at, in a
        // directory the user named for this picture.
        let _ = fs::remove_file(path);
    }
    written
}

/// `image` encoded into `file` as an 8-bit RGBA PNG of `width` by
/// `height`, unmultiplied; the file is closed when this returns.
fn encode_png(file: fs::File, width: u32, height: u32, image: &egui::ColorImage) -> io::Result<()> {
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    let bytes: Vec<u8> = image
        .pixels
        .iter()
        .flat_map(|pixel| pixel.to_srgba_unmultiplied())
        .collect();
    writer.write_image_data(&bytes)?;
    // Writes the last chunk and flushes; a failure is reported, not lost
    // in a drop.
    writer.finish()?;
    Ok(())
}

/// The window's start screen for `--screen`'s value.
fn start_named(name: &str) -> Option<StartScreen> {
    Some(match name {
        "main" => StartScreen::Main,
        "settings" => StartScreen::Settings,
        "picker" => StartScreen::Picker,
        "story" => StartScreen::Story,
        "maker" => StartScreen::Maker,
        "version" => StartScreen::Version,
        "licences" => StartScreen::Licences,
        "licence-text" => StartScreen::LicenceText,
        "help" => StartScreen::Help,
        "language" => StartScreen::LanguageList,
        "language-row" => StartScreen::LanguageRow,
        "settings-end" => StartScreen::SettingsEnd,
        "camera" => StartScreen::CameraList,
        "camera-row" => StartScreen::CameraRow,
        _ => return None,
    })
}

/// The forced theme for `--theme`'s value.
fn theme_named(name: &str) -> Option<egui::Theme> {
    Some(match name {
        "light" => egui::Theme::Light,
        "dark" => egui::Theme::Dark,
        _ => return None,
    })
}

/// What the detector reports for `--face`'s value.
fn face_named(name: &str) -> Option<Face> {
    Some(match name {
        "square" => Face::Square,
        "generated" => Face::Generated,
        "picture" => Face::Picture,
        _ => return None,
    })
}

/// What the update check answers for `--update`'s value.
fn answer_named(name: &str) -> Option<Answer> {
    Some(match name {
        "idle" => Answer::Idle,
        "checking" => Answer::Checking,
        "uptodate" => Answer::UpToDate,
        "newer" => Answer::Newer,
        "failed" => Answer::Failed,
        _ => return None,
    })
}

/// What 버전 shows of an install for `--install`'s value, about
/// [`NEWER`]'s version; `None` for any other value, or if that version
/// does not parse, a fault of this example.
fn install_named(name: &str) -> Option<InstallShown> {
    let version = Version::parse(NEWER.0)?;
    let not_here = |reason| InstallShown::NotHere(reason, version);
    Some(match name {
        "nothing" => InstallShown::Nothing,
        "not-this-mac" => not_here(InstallNotHere::NotThisMac),
        "not-applications" => not_here(InstallNotHere::NotInApplications),
        "camera-off" => not_here(InstallNotHere::CameraOff),
        "cannot-change" => not_here(InstallNotHere::CannotChange),
        "not-this-copy" => not_here(InstallNotHere::NotThisCopy),
        "offered" => InstallShown::Offered(version),
        "downloading" => InstallShown::Downloading(version),
        "ready" => InstallShown::Ready(version),
        "ready-held" => InstallShown::ReadyHeld(version),
        "installing" => InstallShown::Installing(version),
        "failed-again" => InstallShown::Failed(InstallRetry::Again, version),
        "failed-by-hand" => InstallShown::Failed(InstallRetry::ByHand, version),
        "fetch-failed-again" => InstallShown::FetchFailed(InstallRetry::Again, version),
        "fetch-failed-by-hand" => InstallShown::FetchFailed(InstallRetry::ByHand, version),
        _ => return None,
    })
}

/// The window's update seam for `answer`: unavailable (no row) without
/// one. `None` only if [`NEWER`]'s version does not parse, a fault of
/// this example that `main` reports as a usage error.
fn update_seam(answer: Option<Answer>) -> Option<UpdateSeam> {
    let state = match answer {
        None => return Some(UpdateSeam::unavailable()),
        Some(Answer::Newer) => return UpdateSeam::answering_newer(NEWER.0, NEWER.1),
        Some(Answer::Idle) => UpdateState::Idle,
        Some(Answer::Checking) => UpdateState::Checking,
        Some(Answer::UpToDate) => UpdateState::UpToDate,
        Some(Answer::Failed) => UpdateState::Failed(FailureKind::Connect),
    };
    Some(UpdateSeam::answering(state))
}

fn screen_named(name: &str) -> Option<Screen> {
    Some(match name {
        "access" => Screen::Access,
        "checking" => Screen::Checking,
        "install" => Screen::Install,
        "switch-on" => Screen::SwitchOn,
        "restart-garim" => Screen::RestartGarim,
        "still-missing" => Screen::StillMissing,
        "restart-mac" => Screen::RestartMac,
        "move" => Screen::Move,
        "blocked" => Screen::Blocked,
        "failed" => Screen::Failed,
        "finding" => Screen::Finding,
        "unreadable" => Screen::Unreadable,
        _ => return None,
    })
}

/// The state and listing the fake driver setup is fixed in for `screen`;
/// `None` leaves the fake's own (`Unknown`, not looked for yet), which the
/// window draws as "checking". The camera access screen comes only once
/// Garim Camera is set up and listed.
fn driver_state(screen: Screen) -> Option<(DriverSetup, Option<bool>)> {
    let state = match screen {
        Screen::Access => return Some((DriverSetup::Approved, Some(true))),
        Screen::Checking => return None,
        Screen::Install => DriverSetup::NotRequested,
        Screen::SwitchOn => DriverSetup::AwaitingApproval,
        Screen::RestartGarim | Screen::StillMissing => DriverSetup::ApprovedNotVisible,
        Screen::RestartMac => DriverSetup::AfterRestart,
        Screen::Move => DriverSetup::Failed(SetupFailure::NotInstalledBundle),
        Screen::Blocked => DriverSetup::Failed(SetupFailure::BlockedByPolicy),
        Screen::Failed => DriverSetup::Failed(SetupFailure::Other),
        Screen::Finding => DriverSetup::Finding,
        Screen::Unreadable => DriverSetup::Failed(SetupFailure::StateUnreadable),
    };
    Some((state, Some(false)))
}

/// The fake driver setup for `screen`: fixed in [`driver_state`]'s state,
/// with the camera system held back (`may_open` false) for every screen
/// but the camera access step, which needs it open. Under a held gate no
/// clock runs, so the screen stands for as long as the example runs; with
/// it open, checking and the finding frame would give way to the main view
/// after their waits.
fn fake_driver(screen: Screen) -> garim_vcam::DriverSetupHandle {
    // The handle holds the fake's state; the control may go.
    let (handle, control) = garim_vcam::fake::driver_setup();
    if let Some((state, listed)) = driver_state(screen) {
        control.set(state, listed);
    }
    control.set_may_open(screen == Screen::Access);
    handle
}

/// Whether the window runs as a process that Garim's restart started:
/// only for `still-missing`, which is screen 3's state seen by such a
/// process. Its first step only; the second follows a switch-off the
/// window itself reads, which no fixed fake gives.
fn runs_as_successor(setup: Option<Screen>) -> bool {
    setup == Some(Screen::StillMissing)
}

/// The window's camera access and driver setup seams for `setup`: granted
/// and not applicable without one, fakes fixed in its state with one
/// ([`fake_driver`]).
fn seams(setup: Option<Screen>) -> (CameraAccess, DriverSetupSeam) {
    let Some(screen) = setup else {
        // The fake camera system never asks.
        return (CameraAccess::granted(), DriverSetupSeam::not_applicable());
    };
    let handle = fake_driver(screen);
    let access = if screen == Screen::Access {
        let capture = FakeCapture::new();
        capture.access().set(Access::Pending);
        let none = StageError::capture(CaptureErrorKind::Other);
        CameraAccess::of(Source::from_parts(capture, Err(none), Err(none), ()).access_handle())
    } else {
        CameraAccess::granted()
    };
    (access, DriverSetupSeam::of(handle))
}

/// What the window's loop runs on, once checked.
enum LoopFace {
    /// The harness's scripted faces, and the instant the feeder's capture
    /// times count from.
    Scripted(Arc<dyn Fn(u64) -> Setup + Send + Sync>, Instant),
    /// The still, with its picture read.
    Still((Still, Vec<u8>)),
}

/// The window's loop and what the window is told of it.
struct DemoLoop {
    source: Box<dyn LoopSource>,
    camera: CameraChoice,
    backgrounds: Option<Backgrounds>,
    whole_frame_picture: bool,
    has_segmenter: bool,
}

/// The still's picture, after ONNX Runtime's switches: fixed words when
/// either is refused.
fn still_read(still: &Still) -> Result<Vec<u8>, String> {
    let telemetry = std::env::var_os("ORT_DISABLE_TELEMETRY");
    let unit_tests = std::env::var_os("ORT_RUNNING_UNIT_TESTS");
    if !picture::ort_switches_ok(telemetry.as_deref(), unit_tests.as_deref()) {
        return Err(
            "ORT_DISABLE_TELEMETRY=1 and ORT_RUNNING_UNIT_TESTS=1 must both be exported".to_owned(),
        );
    }
    picture::read_still(Path::new(&still.file))
}

/// The harness's loop for the scripted faces, its feeder thread started,
/// with capture times counted from `fed_from`.
fn scripted_loop(
    setups: Arc<dyn Fn(u64) -> Setup + Send + Sync>,
    model: Model,
    cameras: Option<Cameras>,
    locale: Locale,
    row: Option<RowMode>,
    fed_from: Instant,
) -> DemoLoop {
    let (feeds, received) = mpsc::channel();
    let source = FeedSource {
        setups,
        feeds,
        started: 0,
    };
    let (source, camera) = scripted_source(source, cameras, locale, row);
    std::thread::Builder::new()
        .name("fake-video-feeder".to_owned())
        .spawn(move || feed(&received, fed_from))
        .expect("the feeder thread starts");
    DemoLoop {
        source,
        camera,
        // The scripted covers (`pipeline/support.rs`) hold no picture.
        whole_frame_picture: false,
        // Offered so the link, Settings' line and the picker show; a pick
        // is installed here, which the scripted covers never read.
        backgrounds: demo_backgrounds(),
        // `--model` decides whether the window offers the background
        // effects or refuses them.
        has_segmenter: has_segmenter(model),
    }
}

/// The still's loop over the real models and covers: each model is built
/// once here, so a missing or wrong file is refused before the window
/// opens; the artwork is decoded once, and `chosen`, when it is not the
/// default, installed before the first cover factory (once a factory has
/// recorded a size, an install without a fit is refused). The window
/// shares the artwork's background slot, so a pick there reaches the
/// loop's covers.
fn still_loop(
    still: &Still,
    frame: Vec<u8>,
    chosen: BackgroundPicture,
) -> Result<DemoLoop, String> {
    let models = picture::Models::new(
        &still.runtime,
        still.detector.clone(),
        still.landmarks.clone(),
        still.segmenter.clone(),
    );
    models.check()?;
    let artwork = garim_app::artwork::load()
        .map_err(|error| format!("the bundled artwork did not decode ({error})"))?;
    if chosen != BackgroundPicture::default() {
        let refused = || "the chosen background picture did not decode".to_owned();
        let (decoded, _) =
            garim_app::artwork::decode_for_pick(chosen, None).map_err(|_| refused())?;
        if artwork.backgrounds.install(chosen.id(), decoded, None) != Installed::Fitted {
            return Err(refused());
        }
    }
    let backgrounds = artwork.backgrounds.clone();
    let size = FrameSize::new(picture::WIDTH, picture::HEIGHT)
        .map_err(|_| "the frame size was refused".to_owned())?;
    let source = picture::PictureSource::new(
        Arc::new(frame),
        size,
        models,
        artwork,
        picture::LIMITS,
        Arc::new(capture_now),
        // One sent frame kept: the window reads the preview, not the
        // fake camera's ring, and each slot is a whole 1280 x 720 frame.
        1,
        picture::Pace::Paced(FRAME),
    );
    Ok(DemoLoop {
        source: Box::new(source),
        camera: CameraChoice::Automatic,
        backgrounds: Some(backgrounds),
        whole_frame_picture: true,
        has_segmenter: true,
    })
}

fn main() -> ExitCode {
    let parsed = parse(std::env::args().skip(1))
        .and_then(|options| Some((update_seam(options.update)?, options)));
    let (
        updates,
        Options {
            user,
            setup,
            model,
            start,
            theme,
            face,
            still,
            cameras,
            own,
            install,
            shot,
            row,
            ..
        },
    ) = match parsed {
        Some(parsed) => parsed,
        None => {
            // As `main` writes its start lines: to standard error, with
            // nothing to do if even that fails.
            let _ = writeln!(std::io::stderr(), "{USAGE}");
            return ExitCode::from(2);
        }
    };
    // Before anything starts, so a refused file opens no window.
    let shot = match shot.map(|(given, after)| (checked_shot(&given), after)) {
        None => None,
        Some((Ok(path), after)) => Some((path, after)),
        Some((Err(refusal), _)) => {
            let _ = writeln!(std::io::stderr(), "fake_video: --shot: {}", refusal.words());
            return ExitCode::from(2);
        }
    };
    // The feeder's capture times count from here, and so does the poison
    // rule's; making an instant starts no thread, so the settling below
    // still runs before any thread exists.
    let fed_from = Instant::now();
    // The still and its runtime switches are checked before anything
    // starts; reading the file starts no thread.
    let face = match still.map(|still| still_read(&still).map(|frame| (still, frame))) {
        Some(Ok(read)) => LoopFace::Still(read),
        Some(Err(words)) => {
            let _ = writeln!(std::io::stderr(), "fake_video: --face picture: {words}");
            return ExitCode::from(2);
        }
        None => match loop_setups(face, model, row, poison_rule(row, fed_from)) {
            Some(setups) => LoopFace::Scripted(setups, fed_from),
            None => {
                let _ = writeln!(
                    std::io::stderr(),
                    "fake_video: no generated face passes the mask gate; {USAGE}"
                );
                return ExitCode::from(2);
            }
        },
    };
    // The logger starts no thread, so the settling below still runs before
    // any thread exists, as ADR-0010 needs on Linux.
    garim_app::start::logging(garim_app::log_file::LogSlot::off());
    let settled = match platform::settle_start_environment() {
        StartEnvironment::Settled(settled) => settled,
        other => {
            tracing::error!(?other, "no window can open here");
            return ExitCode::FAILURE;
        }
    };
    let system_languages = i18n::system_languages();
    // As `main` resolves it, so Settings' language row agrees with the text
    // and `--cameras short` names its cameras in that language.
    let locale = i18n::resolve(user.language, &system_languages);
    let demo = match face {
        LoopFace::Scripted(setups, fed_from) => {
            scripted_loop(setups, model, cameras, locale, row, fed_from)
        }
        // The models load after the settling (ONNX Runtime may start
        // threads) and before the window opens.
        LoopFace::Still((still, frame)) => match still_loop(&still, frame, user.background_picture)
        {
            Ok(demo) => demo,
            Err(words) => {
                let _ = writeln!(std::io::stderr(), "fake_video: --face picture: {words}");
                return ExitCode::from(2);
            }
        },
    };
    let (access, driver) = seams(setup);
    let (own, own_refused) = demo_own(own);
    let parts = garim_app::window::Parts {
        strings: Strings::new(locale),
        system_languages,
        source: demo.source,
        user,
        // Nothing is read from a file: the stored camera is the default,
        // or `--cameras`' choice.
        camera: demo.camera,
        // The example writes nothing: its choices last for the run.
        save_path: None,
        fallback_theme: egui::Theme::Light,
        forced_theme: theme,
        start,
        whole_frame_picture: demo.whole_frame_picture,
        backgrounds: demo.backgrounds,
        // `--own`'s slot and note, for pictures of the row and the strip;
        // the scripted covers never read the slot. A pick in the window
        // is read and kept as in the product but, with no save path, is
        // refused as not kept.
        own,
        own_refused,
        has_segmenter: demo.has_segmenter,
        // A development window shows no first-run sentence.
        guide: garim_app::settings::Guide::Done,
        access,
        driver,
        updates,
        // A development window is never an installed copy.
        in_place: false,
        // `--install`'s state, planted so that it is shown as given:
        // nothing here changes it, and these seams carry no found version
        // the window could compute from.
        install_shown: Some(install),
        // A development window never restarts itself.
        restart: if runs_as_successor(setup) {
            garim_app::window::RestartSeam::never_as_successor()
        } else {
            garim_app::window::RestartSeam::never()
        },
        event_loop_hook: None,
        silent_successor: false,
        update_start: None,
        // A development window was not started by the installer.
        outcome: None,
        // A development window sweeps nothing.
        sweep: garim_app::platform::SweepHandle::none(),
        // A development window is never started by a camera reader, so
        // the sweep below is never called; it sweeps nothing either.
        camera_start: false,
        clear_leftovers: garim_app::platform::SweepHandle::none,
        // `--shot`: the window hands its picture here once, on its own
        // thread, and quits; this writes it. Its failure is said by kind.
        shot: shot.map(|(path, after)| Shot {
            after,
            take: Box::new(move |image| {
                if let Err(error) = write_png(&path, &image) {
                    let _ = writeln!(
                        std::io::stderr(),
                        "fake_video: the picture could not be written: {:?}",
                        error.kind()
                    );
                }
            }),
        }),
    };
    match garim_app::window::run(&settled, parts) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failed) => {
            // eframe reports window-system and GL errors: they carry no user
            // data, and may name a system library. The example shows no
            // message box: the line is its whole report.
            tracing::error!(
                error = %failed.error,
                opened = failed.opened,
                "the window could not be opened"
            );
            ExitCode::FAILURE
        }
    }
}

/// Feeds each loop the keeper starts until its capture is closed, then
/// waits for the next. Frame numbers wrap at 2^16, the most the harness's
/// frame tag holds, so the detector's script always reads the number the
/// picture was drawn with. Capture times count from `start`, the instant
/// [`poison_rule`] counts from too.
fn feed(received: &mpsc::Receiver<Feed>, start: Instant) {
    let mut n: u32 = 0;
    while let Ok(mut loop_feed) = received.recv() {
        loop {
            let millis = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
            if !loop_feed.deliver_moving(n, millis) {
                break;
            }
            n = (n + 1) % (1 << 16);
            std::thread::sleep(FRAME);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use garim_app::keeper::{CameraEnd, Keeper, LoopView, NeedsShown, Phase, RetryCause, Timing};
    use garim_app::view_model::{
        Action, Message, Row, StateView, camera_group, window_row, window_view,
    };
    use garim_app::window::pass::{facts, shown_liveness};
    use garim_core::{FaceLostSetting, PixelRect, PolicyOutput};
    use garim_render::MaskKind;
    use garim_vcam::fake::SentObserver;

    /// How many centres the generated face is tried at.
    const POSITIONS: u32 = LAST_CENTRE - FIRST_CENTRE + 1;

    /// The most the generated face's centre may move between two frames.
    /// The tracker keeps a track only while consecutive boxes overlap by an
    /// IoU of 0.3 or more (`garim-vision`'s tracker), and a new track is
    /// masked only after its warm-up: for a box at least 38 pixels wide, a
    /// move of 20 keeps the IoU above 0.3.
    const MOST_STEP: i32 = 20;

    fn parsed(arguments: &[&str]) -> Option<Options> {
        parse(arguments.iter().map(|&a| a.to_owned()))
    }

    #[test]
    fn no_arguments_is_the_default_style_with_no_setup_and_the_system_language() {
        let options = parsed(&[]).unwrap();
        assert_eq!(options.user.style, CoverStyle::Mask);
        assert_eq!(options.user.language, LanguageChoice::System);
        assert_eq!(options.setup, None);
    }

    /// Every shipped language is taken by its tag, and the usage text lists
    /// those tags, in the Language select's order.
    #[test]
    fn the_language_option_takes_each_shipped_tag_and_the_usage_lists_them() {
        for locale in Locale::SHIPPED {
            let options = parsed(&["--language", locale.tag()]).unwrap();
            assert_eq!(
                options.user.language,
                LanguageChoice::fixed(locale).unwrap()
            );
        }
        let tags: Vec<&str> = Locale::SHIPPED.iter().map(|l| l.tag()).collect();
        // The group stands apart from the next option.
        let listed = format!("[--language {}] ", tags.join(" | "));
        assert!(USAGE.contains(&listed), "{listed}");
    }

    #[test]
    fn a_style_and_options_in_any_order() {
        let orders: [&[&str]; 3] = [
            &["emoji", "--setup", "switch-on", "--language", "ko"],
            &["--language", "ko", "emoji", "--setup", "switch-on"],
            &["--setup", "switch-on", "--language", "ko", "emoji"],
        ];
        for order in orders {
            let options = parsed(order).unwrap();
            assert_eq!(options.user.style, CoverStyle::Emoji, "{order:?}");
            assert_eq!(options.user.emoji, EmojiChoice::Cat, "{order:?}");
            assert_eq!(options.user.language, LanguageChoice::Ko, "{order:?}");
            assert_eq!(options.setup, Some(Screen::SwitchOn), "{order:?}");
        }
        let english = parsed(&["--language", "en", "--setup", "restart-mac"]).unwrap();
        assert_eq!(english.user.style, CoverStyle::Mask);
        assert_eq!(english.user.language, LanguageChoice::En);
        assert_eq!(english.setup, Some(Screen::RestartMac));
        let mixed = parsed(&[
            "--model",
            "present",
            "mosaic",
            "--background",
            "blur",
            "--language",
            "en",
        ])
        .unwrap();
        assert_eq!(mixed.user.style, CoverStyle::Mosaic);
        assert_eq!(mixed.user.language, LanguageChoice::En);
        assert_eq!(mixed.user.background, BackgroundEffect::Blur);
        assert_eq!(mixed.model, Model::Present);
    }

    #[test]
    fn the_background_option_sets_the_stored_effect() {
        assert_eq!(parsed(&[]).unwrap().user.background, BackgroundEffect::None);
        let names = [
            ("none", BackgroundEffect::None),
            ("blur", BackgroundEffect::Blur),
            ("image", BackgroundEffect::Picture),
        ];
        for (name, effect) in names {
            let options = parsed(&["--background", name]).unwrap();
            assert_eq!(options.user.background, effect, "{name}");
        }
    }

    #[test]
    fn the_mask_shape_option_takes_first_and_second() {
        assert_eq!(parsed(&[]).unwrap().user.mask_shape, MaskKind::Dental);
        for (word, kind) in [
            ("first", MaskKind::Dental),
            ("second", MaskKind::ThreePanel),
        ] {
            let options = parsed(&["mosaic", "--mask-shape", word]).unwrap();
            assert_eq!(options.user.mask_shape, kind, "{word}");
            assert_eq!(options.user.style, CoverStyle::Mosaic, "{word}");
        }
        let refused: [&[&str]; 5] = [
            &["--mask-shape"],
            &["--mask-shape", "first", "--mask-shape", "second"],
            &["--mask-shape", "third"],
            &["--mask-shape", "three-panel"],
            &["--mask-shape=second"],
        ];
        for arguments in refused {
            assert_eq!(parsed(arguments), None, "{arguments:?}");
        }
    }

    #[test]
    fn the_model_option_tells_the_window() {
        assert_eq!(parsed(&[]).unwrap().model, Model::Missing);
        let names = [("present", Model::Present), ("missing", Model::Missing)];
        for (name, model) in names {
            assert_eq!(parsed(&["--model", name]).unwrap().model, model, "{name}");
        }
    }

    #[test]
    fn a_missing_model_fails_the_segmenters_build_and_a_present_one_does_not() {
        assert!(matches!(
            segmenter_build(Model::Missing),
            support::SegmentBuild::Fail(error) if error == support::SEGMENT_FATAL
        ));
        assert!(matches!(
            segmenter_build(Model::Present),
            support::SegmentBuild::Ok
        ));
        assert!(has_segmenter(Model::Present) && !has_segmenter(Model::Missing));
    }

    #[test]
    fn each_screen_maps_to_its_fake_state() {
        let names = [
            ("access", Screen::Access),
            ("checking", Screen::Checking),
            ("install", Screen::Install),
            ("switch-on", Screen::SwitchOn),
            ("restart-garim", Screen::RestartGarim),
            ("still-missing", Screen::StillMissing),
            ("restart-mac", Screen::RestartMac),
            ("move", Screen::Move),
            ("blocked", Screen::Blocked),
            ("failed", Screen::Failed),
            ("finding", Screen::Finding),
            ("unreadable", Screen::Unreadable),
        ];
        let mut states = Vec::new();
        for (name, screen) in names {
            assert_eq!(parsed(&["--setup", name]).unwrap().setup, Some(screen));
            // Every screen but the access step stands under a held gate.
            let snapshot = fake_driver(screen).snapshot();
            assert_eq!(snapshot.may_open, screen == Screen::Access, "{name}");
            let fixed = driver_state(screen);
            let state = fixed.map_or(DriverSetup::Unknown, |(state, _)| state);
            assert_eq!(snapshot.state, state, "{name}");
            match screen {
                Screen::Access => {
                    let done = Some((DriverSetup::Approved, Some(true)));
                    assert_eq!(driver_state(screen), done, "{name}");
                }
                Screen::Checking => {
                    assert_eq!(driver_state(screen), None, "{name}");
                }
                // Screen 3's state, in a process started by a restart.
                Screen::StillMissing => {
                    let restart = driver_state(Screen::RestartGarim);
                    assert_eq!(driver_state(screen), restart, "{name}");
                }
                _ => {
                    let (state, listed) = driver_state(screen).unwrap();
                    assert_eq!(listed, Some(false), "{name}");
                    assert!(!states.contains(&state), "{name} repeats {state:?}");
                    states.push(state);
                }
            }
        }
        assert_eq!(states.len(), 9);
    }

    /// Only `--setup still-missing` runs as a process a restart started.
    #[test]
    fn only_the_still_missing_screen_runs_as_a_successor() {
        assert!(!runs_as_successor(None));
        for name in ["checking", "install", "restart-garim", "restart-mac"] {
            let setup = parsed(&["--setup", name]).unwrap().setup;
            assert!(!runs_as_successor(setup), "{name}");
        }
        let setup = parsed(&["--setup", "still-missing"]).unwrap().setup;
        assert!(runs_as_successor(setup));
    }

    #[test]
    fn the_own_option_names_each_mode_and_chooses_the_own_picture() {
        assert_eq!(parsed(&["emoji"]).unwrap().own, None);
        let modes = [
            ("held", OwnMode::Held),
            ("little", OwnMode::Little),
            ("missing", OwnMode::Missing),
            ("refused", OwnMode::Refused),
        ];
        for (name, mode) in modes {
            let options = parsed(&["--own", name, "emoji"]).unwrap();
            assert_eq!(options.own, Some(mode), "{name}");
            let own = EmojiChoice::Own(OwnPick::STORED);
            assert_eq!(options.user.emoji, own, "{name}");
        }
    }

    #[test]
    fn the_own_option_needs_the_emoji_style_and_a_known_mode() {
        let refused: [&[&str]; 6] = [
            &["--own", "held"],
            &["mask", "--own", "held"],
            &["emoji", "--own"],
            &["emoji", "--own", "nope"],
            &["emoji", "--own", "held", "--own", "little"],
            &["emoji", "--own", "--model", "present"],
        ];
        for arguments in refused {
            assert_eq!(parsed(arguments), None, "{arguments:?}");
        }
    }

    #[test]
    fn each_own_mode_gives_its_slot_and_note() {
        let (slot, note) = demo_own(Some(OwnMode::Held));
        let slot = slot.unwrap();
        assert!(slot.tile().is_some());
        assert!(!slot.covers_little());
        assert_eq!(note, None);
        let (slot, _) = demo_own(Some(OwnMode::Little));
        assert!(slot.unwrap().covers_little());
        let (slot, note) = demo_own(Some(OwnMode::Missing));
        assert!(slot.unwrap().tile().is_none());
        assert_eq!(note, None);
        let (slot, note) = demo_own(Some(OwnMode::Refused));
        assert!(slot.unwrap().tile().is_some());
        assert_eq!(note, Some(OwnFailure::Refused(Refused::TooLarge)));
        let (slot, note) = demo_own(None);
        assert!(slot.is_none() && note.is_none());
    }

    #[test]
    fn the_usage_line_names_the_picture_face_and_its_exports() {
        for words in [
            "[--face square | generated | picture <file.png>]",
            "[--onnxruntime <absolute library path>]",
            "[--colour white | beige | pink | blue | sky | black]",
            "[--picture <bundled picture name>]",
            "[--cameras long | absent | short]",
            "ORT_DISABLE_TELEMETRY=1 and ORT_RUNNING_UNIT_TESTS=1 must be exported",
        ] {
            assert!(USAGE.contains(words), "{words}");
        }
    }

    #[test]
    fn the_usage_line_names_the_own_option() {
        assert!(USAGE.contains("[--own held | little | missing | refused]"));
    }

    /// Each of `--row`'s nine words, its mode, and what else its line
    /// needs: the two values that require `--cameras` are given one.
    const ROW_WORDS: [(&str, RowMode, &[&str]); 9] = [
        ("no-camera", RowMode::NoCamera, &[]),
        ("cannot-open", RowMode::CannotOpen, &[]),
        ("stopped", RowMode::Stopped, &[]),
        ("not-started", RowMode::NotStarted, &[]),
        ("cover-not-started", RowMode::CoverNotStarted, &[]),
        (
            "chosen-camera-absent",
            RowMode::ChosenCameraAbsent,
            &["--cameras", "absent"],
        ),
        (
            "camera-format",
            RowMode::CameraFormat,
            &["--cameras", "long"],
        ),
        ("last-sent", RowMode::LastSent, &[]),
        ("not-released", RowMode::NotReleased, &[]),
    ];

    #[test]
    fn row_takes_one_of_its_values() {
        assert_eq!(parsed(&[]).unwrap().row, None);
        for (word, mode, more) in ROW_WORDS {
            let mut arguments = vec!["--row", word];
            arguments.extend(more);
            let options = parsed(&arguments).unwrap();
            assert_eq!(options.row, Some(mode), "{word}");
            // Only `last-sent` sends an as-is frame, which needs the
            // setting; the others keep the default.
            let face_lost = if mode == RowMode::LastSent {
                garim_app::settings::FaceLost::AsIs
            } else {
                garim_app::settings::FaceLost::Blur
            };
            assert_eq!(options.user.face_lost, face_lost, "{word}");
        }
        let refused: [&[&str]; 5] = [
            &["--row"],
            &["--row", "nope"],
            &["--row", "stopped", "--row", "stopped"],
            &["--row", "stopped", "--row", "no-camera"],
            &["--row=stopped"],
        ];
        for arguments in refused {
            assert_eq!(parsed(arguments), None, "{arguments:?}");
        }
    }

    #[test]
    fn row_is_refused_beside_what_it_cannot_stand_with() {
        const STILL: [&str; 5] = ["--face", "picture", "a.png", "--onnxruntime", "/r"];
        let refused: [&[&str]; 22] = [
            &["--row", "stopped", "--setup", "install"],
            &["--row", "not-started", "--setup", "install"],
            &["--row", "last-sent", "--setup", "access"],
            &["--row", "stopped", "--screen", "settings"],
            &["--row", "not-started", "--screen", "settings"],
            &["--row", "no-camera", "--screen", "help"],
            &[
                "--row",
                "stopped",
                "--face",
                "picture",
                "a.png",
                "--onnxruntime",
                "/r",
            ],
            &[
                "--row",
                "not-started",
                "--face",
                "picture",
                "a.png",
                "--onnxruntime",
                "/r",
            ],
            &[
                "--row",
                "not-released",
                "--face",
                "picture",
                "a.png",
                "--onnxruntime",
                "/r",
            ],
            &["--row", "last-sent", "--face", "square"],
            &["--row", "last-sent", "--face", "generated"],
            &["--row", "last-sent", "--background", "blur"],
            &["--row", "last-sent", "--background", "image"],
            &["--row", "not-released", "--background", "blur"],
            &["--row", "not-released", "--background", "image"],
            &["emoji", "--row", "last-sent", "--own", "held"],
            &["emoji", "--row", "not-released", "--own", "held"],
            &["--row", "no-camera", "--cameras", "long"],
            &["--row", "no-camera", "--cameras", "absent"],
            &["--row", "chosen-camera-absent"],
            &["--row", "camera-format"],
            &["--row", "camera-format", "--screen", "camera"],
        ];
        // `is_none`: an accepted line with the still holds the bundled
        // models' paths, which a failure would otherwise print.
        for arguments in refused {
            assert!(parsed(arguments).is_none(), "{arguments:?}");
        }
        assert!(parsed(&STILL).is_some());
        let allowed: [&[&str]; 14] = [
            &["--row", "stopped", "--screen", "main"],
            &["--row", "not-started", "--cameras", "absent"],
            &["--row", "cannot-open", "--cameras", "absent"],
            &["--row", "chosen-camera-absent", "--cameras", "absent"],
            &["--row", "camera-format", "--cameras", "short"],
            &["--row", "stopped", "--face", "generated"],
            &["--row", "not-released", "--face", "square"],
            &[
                "--row",
                "stopped",
                "--background",
                "blur",
                "--model",
                "present",
            ],
            &["--row", "last-sent", "--background", "none"],
            &["emoji", "--row", "stopped", "--own", "held"],
            &["--row", "last-sent", "--cameras", "long"],
            &["--row", "not-released", "--cameras", "short"],
            &["--row", "cover-not-started", "--model", "missing"],
            &["mosaic", "--row", "last-sent", "--language", "uk"],
        ];
        for arguments in allowed {
            assert!(parsed(arguments).is_some(), "{arguments:?}");
        }
    }

    #[test]
    fn the_usage_line_names_the_row_option_and_its_nine_values() {
        let words: Vec<&str> = ROW_WORDS.iter().map(|(word, ..)| *word).collect();
        let group = format!("[--row {}]", words.join(" | "));
        assert!(USAGE.contains(&group), "{group}");
    }

    #[test]
    fn an_unknown_option_value_or_a_repeat_is_refused() {
        let refused: [&[&str]; 43] = [
            &["--screen", "camera"],
            &["--screen", "camera-row", "--language", "ko"],
            &["--screen", "nope"],
            &["--screen"],
            &["--screen", "settings", "--screen", "help"],
            &["--screen=about"],
            &["--screen", "about"],
            &["--theme", "blue"],
            &["--theme"],
            &["--theme", "dark", "--theme", "light"],
            &["--theme", "system"],
            &["--model", "--background", "blur"],
            &["--background", "green"],
            &["--background"],
            &["--background", "blur", "--background", "image"],
            &["--model", "maybe"],
            &["--model"],
            &["--model", "present", "--model", "missing"],
            &["--background", "--model", "present"],
            &["blur"],
            &["whole-face"],
            &["--setup", "nope"],
            &["--colour", "red"],
            &["--setup", "install", "--setup", "failed"],
            &["--language", "qaa"],
            &["--language", "system"],
            &["--language", "en-XA"],
            &["--language", "EN"],
            &["--setup"],
            &["mask", "emoji"],
            &["bogus"],
            &["--setup=install"],
            &[""],
            &["--colour"],
            &["--language", "en", "--language", "ko"],
            &["--language", "ko", "--setup"],
            &["--shot", "a.png", "--shot", "b.png"],
            &["--shot"],
            &["--shot-after", "5"],
            &["--shot", "a.png", "--shot-after", "0"],
            &["--shot", "a.png", "--shot-after", "601"],
            &["--shot", "a.png", "--shot-after", "x"],
            &["--shot", "a.png", "--shot-after", "5", "--shot-after", "6"],
        ];
        for arguments in refused {
            assert_eq!(parsed(arguments), None, "{arguments:?}");
        }
    }

    #[test]
    fn the_cameras_option_names_each_listing_and_defaults_to_none() {
        assert_eq!(parsed(&[]).unwrap().cameras, None);
        for (name, cameras) in [("long", Cameras::Long), ("absent", Cameras::Absent)] {
            let options = parsed(&["--cameras", name, "--screen", "camera"]).unwrap();
            assert_eq!(options.cameras, Some(cameras), "{name}");
            assert_eq!(options.start, StartScreen::CameraList, "{name}");
            let options = parsed(&["--screen", "camera-row", "--cameras", name]).unwrap();
            assert_eq!(options.start, StartScreen::CameraRow, "{name}");
        }
        let refused: [&[&str]; 4] = [
            &["--cameras", "nope"],
            &["--cameras"],
            &["--cameras", "long", "--cameras", "absent"],
            &["--cameras=long"],
        ];
        for arguments in refused {
            assert_eq!(parsed(arguments), None, "{arguments:?}");
        }
    }

    /// `long`: four cameras, one named with 64 characters of Hangul and
    /// spaces (the most a label keeps), two of one Latin name, one short; the 64-character
    /// one stored and listed.
    #[test]
    fn the_long_listing_holds_a_64_character_name_twins_and_a_short_one() {
        let (listing, stored) = demo_cameras(Cameras::Long, Locale::En);
        let names: Vec<&str> = listing.entries.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names.len(), 4, "{names:?}");
        let long = names
            .iter()
            .find(|name| name.chars().count() == 64)
            .expect("no 64-character name");
        assert!(long.chars().all(|c| !c.is_ascii_alphabetic()), "{long}");
        assert_eq!(names[1], names[2], "no two cameras of one name");
        assert!(names.iter().any(|name| name.chars().count() < 16));
        let CameraChoice::Chosen { id, name } = stored else {
            panic!("the default is stored");
        };
        assert_eq!(name, *long);
        assert!(listing.entries.iter().any(|d| d.id == id && d.name == name));
    }

    /// `absent`: two cameras listed, the stored one not among them.
    #[test]
    fn the_absent_listing_stores_a_camera_it_does_not_hold() {
        let (listing, stored) = demo_cameras(Cameras::Absent, Locale::En);
        assert_eq!(listing.entries.len(), 2);
        let CameraChoice::Chosen { id, .. } = stored else {
            panic!("the default is stored");
        };
        assert!(listing.entries.iter().all(|d| d.id != id));
    }

    /// `short`: two short names in the window's language, the first
    /// stored, so Settings shows it as present and chosen.
    #[test]
    fn the_short_listing_names_two_cameras_in_the_windows_language() {
        let wanted = [
            (Locale::En, ["USB Camera", "Built-in Camera"]),
            (Locale::Ko, ["USB 카메라", "내장 카메라"]),
            (Locale::De, ["USB Camera", "Built-in Camera"]),
            (Locale::Fr, ["USB Camera", "Built-in Camera"]),
            (Locale::Es, ["USB Camera", "Built-in Camera"]),
            (Locale::PtBr, ["USB Camera", "Built-in Camera"]),
            (Locale::Pl, ["USB Camera", "Built-in Camera"]),
            (Locale::Tr, ["USB Camera", "Built-in Camera"]),
            (Locale::Id, ["USB Camera", "Built-in Camera"]),
            (Locale::Ru, ["USB Camera", "Built-in Camera"]),
            (Locale::Uk, ["USB Camera", "Built-in Camera"]),
            (Locale::Ja, ["USB Camera", "Built-in Camera"]),
            (Locale::Pseudo, ["USB Camera", "Built-in Camera"]),
        ];
        for (locale, names) in wanted {
            let (listing, stored) = demo_cameras(Cameras::Short, locale);
            let listed: Vec<&str> = listing.entries.iter().map(|d| d.name.as_str()).collect();
            assert_eq!(listed, names, "{locale:?}");
            let first = &listing.entries[0];
            let chosen = CameraChoice::Chosen {
                id: first.id.clone(),
                name: first.name.clone(),
            };
            assert_eq!(stored, chosen, "{locale:?}");
            assert_eq!(listing.default, Some(first.id.clone()), "{locale:?}");
        }
        let options = parsed(&["--cameras", "short", "--screen", "settings"]).unwrap();
        assert_eq!(options.cameras, Some(Cameras::Short));
    }

    /// `--face picture` with only the file and the runtime: the three
    /// models are the bundled ones; each given path replaces its own.
    #[test]
    fn the_picture_face_takes_a_file_and_the_runtime() {
        let options = parsed(&["--face", "picture", "a.png", "--onnxruntime", "/r.dylib"]).unwrap();
        assert_eq!(options.face, Face::Picture);
        let bundled = Still {
            file: "a.png".to_owned(),
            runtime: PathBuf::from("/r.dylib"),
            detector: picture::bundled("yunet", garim_app::install::YUNET_FILE),
            landmarks: picture::bundled(
                "face_landmarks_detector",
                garim_app::install::LANDMARKS_FILE,
            ),
            segmenter: picture::bundled(
                "selfie_segmenter_landscape",
                garim_app::install::SEGMENTER_FILE,
            ),
        };
        // Compared, never printed: a failure's log holds no path.
        assert!(options.still.as_ref() == Some(&bundled));
        // Covering on, the strong blur when lost: no flag reaches "show as
        // is" or 비활성 at start.
        assert_eq!(options.user.face_lost, garim_app::settings::FaceLost::Blur);
        let given = parsed(&[
            "--segmenter",
            "/s.onnx",
            "--face",
            "picture",
            "b.png",
            "--detector",
            "/d.onnx",
            "--onnxruntime",
            "/r.dylib",
            "--landmarks",
            "/l.onnx",
            "--mask-shape",
            "second",
            "--background",
            "image",
        ])
        .unwrap();
        let still = given.still.unwrap();
        assert_eq!(still.file, "b.png");
        assert!(still.detector == Path::new("/d.onnx"));
        assert!(still.landmarks == Path::new("/l.onnx"));
        assert!(still.segmenter == Path::new("/s.onnx"));
        assert_eq!(given.user.mask_shape, MaskKind::ThreePanel);
        assert_eq!(given.user.background, BackgroundEffect::Picture);
        // The real segmenter is what "present" means here.
        assert_eq!(given.model, Model::Present);
        assert!(parsed(&[]).unwrap().still.is_none());
    }

    #[test]
    fn the_picture_face_refuses_what_it_cannot_run() {
        const STILL: [&str; 5] = ["--face", "picture", "a.png", "--onnxruntime", "/r"];
        let with = |more: &[&'static str]| {
            let mut arguments = STILL.to_vec();
            arguments.extend(more);
            arguments
        };
        let refused: [Vec<&str>; 13] = [
            vec!["--face", "picture"],
            vec!["--face", "picture", "a.png"],
            with(&["--cameras", "long"]),
            with(&["--cameras", "short"]),
            with(&["--model", "missing"]),
            with(&["--setup", "access"]),
            with(&["emoji", "--own", "held"]),
            with(&["--onnxruntime", "/again"]),
            with(&["--detector"]),
            vec!["--onnxruntime", "/r"],
            vec!["--detector", "/d.onnx"],
            vec!["--landmarks", "/l.onnx", "--face", "square"],
            vec!["--segmenter", "/s.onnx", "--face", "generated"],
        ];
        // `is_none`: an accepted line's options hold the bundled models'
        // paths, which a failure would otherwise print.
        for arguments in refused {
            assert!(parsed(&arguments).is_none(), "{arguments:?}");
        }
        assert!(parsed(&with(&["--model", "present"])).is_some());
    }

    #[test]
    fn the_colour_and_picture_options_take_one_known_word() {
        assert_eq!(parsed(&[]).unwrap().user.colour, Swatch::White);
        let options = parsed(&["--colour", "sky", "--picture", "underwater-window"]).unwrap();
        assert_eq!(options.user.colour, Swatch::Sky);
        let underwater = BackgroundPicture::ALL[23];
        assert_eq!(options.user.background_picture, underwater);
        let refused: [&[&str]; 6] = [
            &["--colour", "white", "--colour", "black"],
            &["--colour", "White"],
            &["--colour"],
            &["--picture", "warm-living", "--picture", "warm-living"],
            &["--picture", "beach"],
            &["--picture"],
        ];
        for arguments in refused {
            assert_eq!(parsed(arguments), None, "{arguments:?}");
        }
    }

    /// Held to `Swatch` by an exhaustive match: a new swatch fails to
    /// build here until it has its word.
    #[test]
    fn every_swatch_has_its_colour_word() {
        let word_of = |swatch| match swatch {
            Swatch::White => "white",
            Swatch::Beige => "beige",
            Swatch::Pink => "pink",
            Swatch::Blue => "blue",
            Swatch::Sky => "sky",
            Swatch::Black => "black",
        };
        let mut seen = Vec::new();
        for (word, swatch) in SWATCHES {
            assert_eq!(word_of(swatch), word);
            assert_eq!(swatch_named(word), Some(swatch), "{word}");
            assert!(!seen.contains(&swatch), "{word} repeats");
            seen.push(swatch);
        }
        assert_eq!(seen.len(), 6);
    }

    #[test]
    fn every_bundled_picture_is_named() {
        for picture in BackgroundPicture::ALL {
            assert_eq!(picture_named(picture.name()), Some(picture), "{picture:?}");
        }
        assert_eq!(picture_named(""), None);
    }

    /// The wrapper lists the demo's cameras and passes the rest through.
    #[test]
    fn the_listed_source_lists_the_demo_cameras() {
        let (feeds, _received) = mpsc::channel();
        let inner = FeedSource {
            setups: loop_setups(Face::Square, Model::Missing, None, |_| None).unwrap(),
            feeds,
            started: 0,
        };
        let source = ListedSource::new(inner, Cameras::Long, Locale::En);
        let listing = source.cameras().expect("no listing");
        assert_eq!(listing.entries.len(), 4);
        assert_eq!(listing.default, Some(listing.entries[0].id.clone()));
        assert!(source.access().is_none());
        assert!(source.readers().is_none());
    }

    /// Looks a wait for the keeper may take, each at most the keeper's
    /// `TICK` long, as the keeper's own tests bound theirs.
    const LOOKS: u64 = 100;

    /// The real keeper over the example's own source for `row`, as the
    /// binary composes it ([`scripted_source`], `RowSource` outermost),
    /// with the loops `setups` gives. Its clock stands still at `fixed`,
    /// and the window is marked shown by a pass dated an hour after it, so
    /// no lease lapses; the tray's word comes first, as the window gives it.
    /// Returns the keeper, the receiver of each loop's feed and the stored
    /// camera.
    fn row_keeper(
        row: RowMode,
        cameras: Option<Cameras>,
        setups: Arc<dyn Fn(u64) -> Setup + Send + Sync>,
        rule: (Settings, NeedsShown, bool),
        fixed: Instant,
    ) -> (Keeper, mpsc::Receiver<Feed>, CameraChoice) {
        let (settings, needs_shown, tray) = rule;
        let (feeds, received) = mpsc::channel();
        let inner = FeedSource {
            setups,
            feeds,
            started: 0,
        };
        let (source, stored) = scripted_source(inner, cameras, Locale::En, Some(row));
        let timing = Timing {
            now: Arc::new(move || fixed),
            needs_shown,
            ..Timing::default()
        };
        let keeper = Keeper::spawn_with(source, settings, stored.clone(), timing).unwrap();
        keeper.set_tray_present(tray);
        keeper.shown(fixed + Duration::from_secs(3600));
        (keeper, received, stored)
    }

    /// What the window shows for the keeper's `view`, the camera group
    /// computed as the window computes it from the keeper's listing.
    fn shown_for(keeper: &Keeper, view: &LoopView, stored: &CameraChoice) -> StateView {
        let listing = keeper.cameras();
        let group = camera_group(listing.as_deref(), view.cameras_listed > 0, stored);
        let facts = facts(view, shown_liveness(view, Duration::ZERO), None, false);
        let shown = window_view(&facts, group);
        assert_eq!(window_row(&facts), shown.row);
        shown
    }

    #[test]
    fn each_failed_start_value_makes_the_keeper_show_its_row() {
        use Action::{ChooseCamera, TryAgain};
        // One reading, as the keeper's own rig takes one for its fixed
        // start (`rig_faulty` in `tests/keeper.rs`): every keeper's clock
        // stands still at it.
        let fixed = Instant::now();
        let absent = Some(Cameras::Absent);
        // `cannot-open` runs with a stored chosen camera: a wrong
        // "not found" would then show the chosen camera's row. The two
        // strips tell `not-started` and `stopped` apart.
        let wanted = [
            (RowMode::NoCamera, None, Row::NoCamera, TryAgain, None),
            (
                RowMode::CannotOpen,
                absent,
                Row::CameraCannotOpen,
                TryAgain,
                None,
            ),
            (
                RowMode::Stopped,
                None,
                Row::Stopped,
                TryAgain,
                Some("state-strip-stopped"),
            ),
            (
                RowMode::NotStarted,
                None,
                Row::Stopped,
                TryAgain,
                Some("state-strip-stopped-not-started"),
            ),
            (
                RowMode::CoverNotStarted,
                None,
                Row::CoverNotStarted,
                TryAgain,
                None,
            ),
            (
                RowMode::ChosenCameraAbsent,
                absent,
                Row::ChosenCameraAbsent,
                ChooseCamera,
                None,
            ),
            (
                RowMode::CameraFormat,
                absent,
                Row::CameraFormatUnusable,
                ChooseCamera,
                None,
            ),
        ];
        let rule = (
            support::settings(FaceLostSetting::StrongBlur),
            NeedsShown::default(),
            true,
        );
        for (mode, cameras, row, action, strip) in wanted {
            let setups = loop_setups(Face::Square, Model::Missing, Some(mode), |_| None).unwrap();
            let (keeper, feeds, stored) = row_keeper(mode, cameras, setups, rule, fixed);
            let failed = |view: &LoopView| view.start_error.is_some();
            let mut view = keeper
                .wait_for_view(failed, LOOKS)
                .expect("no start failed");
            if cameras.is_some() {
                keeper.list_cameras();
                let listed = |view: &LoopView| failed(view) && view.cameras_listed > 0;
                view = keeper.wait_for_view(listed, LOOKS).expect("no listing");
            }
            let shown = shown_for(&keeper, &view, &stored);
            assert_eq!(shown.row, row, "{mode:?}");
            assert_eq!(shown.action, Some(action), "{mode:?}");
            if let Some(id) = strip {
                assert_eq!(shown.strip().map(Message::id), Some(id), "{mode:?}");
            }
            // A failed start never starts the inner source: no loop, so no
            // feed was handed out.
            let fed = feeds.try_recv().err();
            assert_eq!(fed, Some(mpsc::TryRecvError::Empty), "{mode:?}");
        }
    }

    /// A test's poison rule: loop one's clock panics at
    /// [`POISON_AFTER_MS`], every later loop's at its first read.
    fn test_poison(k: u64) -> Option<u64> {
        Some(if k == 0 { POISON_AFTER_MS } else { 0 })
    }

    /// The binary's own rule poisons only under the two values that end a
    /// loop by itself: loop one some time after the feeder's start, every
    /// later loop at its first read.
    #[test]
    fn the_binary_poison_rule_ends_only_the_two_ending_values() {
        // One reading, an origin for the rule's elapsed time only: no
        // assertion rests on how much time passed, only on the lower bound
        // the rule adds.
        let start = Instant::now();
        for (word, mode, _) in ROW_WORDS {
            let rule = poison_rule(Some(mode), start);
            let ends = matches!(mode, RowMode::LastSent | RowMode::NotReleased);
            let later = ends.then_some(0);
            assert_eq!(rule(1), later, "{word}");
            assert_eq!(rule(7), later, "{word}");
            let first = rule(0);
            assert_eq!(first.is_some(), ends, "{word}");
            assert!(first.is_none_or(|ms| ms >= POISON_AFTER_MS), "{word}");
        }
        assert_eq!(poison_rule(None, start)(0), None);
    }

    /// The keeper over `--row last-sent`'s source and loops, with the
    /// settings the example's own path gives the keeper for that line.
    fn last_sent_keeper(
        needs_shown: NeedsShown,
        tray: bool,
        fixed: Instant,
    ) -> (Keeper, mpsc::Receiver<Feed>, CameraChoice) {
        let options = parsed(&["--row", "last-sent"]).unwrap();
        let settings = options.user.pipeline(false);
        let setups = loop_setups(options.face, options.model, options.row, test_poison);
        let rule = (settings, needs_shown, tray);
        row_keeper(RowMode::LastSent, None, setups.unwrap(), rule, fixed)
    }

    /// Takes loop one's feed and has it send three frames: the start-up
    /// frame, then frames 1 and 2 at 0 and 600 ms, the third being the
    /// face-lost setting's. The poison is not delivered here: a poison
    /// delivered earlier would end the thread before that frame is sent.
    fn three_frames_sent(keeper: &Keeper, feeds: &mpsc::Receiver<Feed>) -> (Feed, SentObserver) {
        let mut feed = feeds.recv_timeout(support::GUARD).expect("no loop");
        let published = |view: &LoopView| view.published.is_some();
        keeper
            .wait_for_view(published, LOOKS)
            .expect("nothing published");
        let observer = feed.observer();
        feed.deliver(1, 0);
        observer.wait_for(2, support::GUARD).unwrap();
        feed.deliver(2, 600);
        observer.wait_for(3, support::GUARD).unwrap();
        (feed, observer)
    }

    /// A loop that ended by itself and was stopped.
    fn ended_by_itself(view: &LoopView) -> bool {
        view.phase == Phase::Idle && view.start_error.is_some_and(|start| start.ended_by_itself)
    }

    /// `--row last-sent` under the system's own needs-shown rule, the tray
    /// present, run until its first loop sent the as-is frame and ended by
    /// itself. Returns the keeper, the feeds' receiver, the stored camera,
    /// loop one's feed and the view after the end.
    fn last_sent_ended(
        fixed: Instant,
    ) -> (Keeper, mpsc::Receiver<Feed>, CameraChoice, Feed, LoopView) {
        let needs = platform::needs_shown(platform::SYSTEM);
        let (keeper, feeds, stored) = last_sent_keeper(needs, true, fixed);
        let (mut feed, observer) = three_frames_sent(&keeper, &feeds);
        let as_is = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
        assert_eq!(observer.record(2).unwrap().policy, as_is);
        feed.deliver(3, POISON_AFTER_MS);
        let view = keeper
            .wait_for_view(ended_by_itself, LOOKS)
            .expect("never ended");
        (keeper, feeds, stored, feed, view)
    }

    #[test]
    fn the_last_sent_value_ends_in_bare_face_last_sent() {
        let (keeper, _feeds, stored, _feed, view) = last_sent_ended(Instant::now());
        let shown = shown_for(&keeper, &view, &stored);
        assert_eq!(shown.row, Row::BareFaceLastSent);
        assert_eq!(shown.action, Some(Action::TryAgain));
    }

    /// `--row not-released` under the system's own needs-shown rule, run
    /// until its first loop ended by itself and its camera's end is
    /// overdue. Returns the keeper, the feeds' receiver, the stored camera,
    /// loop one's feed and the overdue view.
    fn not_released_overdue(
        fixed: Instant,
    ) -> (Keeper, mpsc::Receiver<Feed>, CameraChoice, Feed, LoopView) {
        let options = parsed(&["--row", "not-released"]).unwrap();
        let settings = options.user.pipeline(false);
        let setups = loop_setups(options.face, options.model, options.row, test_poison);
        let rule = (settings, platform::needs_shown(platform::SYSTEM), true);
        let (keeper, feeds, stored) =
            row_keeper(RowMode::NotReleased, None, setups.unwrap(), rule, fixed);
        let (mut feed, _observer) = three_frames_sent(&keeper, &feeds);
        feed.deliver(3, POISON_AFTER_MS);
        // Only the end and the phase: the keeper's thread is inside the
        // pipeline's join until the next delivery.
        let overdue = |view: &LoopView| {
            view.phase == Phase::Stopping && view.camera_end == CameraEnd::Overdue
        };
        let view = keeper.wait_for_view(overdue, LOOKS).expect("never overdue");
        (keeper, feeds, stored, feed, view)
    }

    /// Closes loop one's feed, so that no thread stays in a frame wait, and
    /// asks the keeper to quit: its camera's end never comes, so the quit
    /// is still waiting for it after one keeper turn. The keeper's own
    /// thread goes on polling that end until the test's process exits
    /// (nextest gives each test its own process).
    fn close_with_the_end_pending(keeper: &Keeper, feed: &Feed) {
        feed.closer().close();
        let quit = keeper.quit_and_wait(garim_app::keeper::TICK);
        assert_eq!(quit, garim_app::keeper::QuitOutcome::StillStopping);
    }

    #[test]
    fn the_not_released_value_ends_in_camera_not_released() {
        let (keeper, _feeds, stored, mut feed, view) = not_released_overdue(Instant::now());
        let shown = shown_for(&keeper, &view, &stored);
        assert_eq!(shown.row, Row::CameraNotReleased);
        assert_eq!(shown.action, None);
        // The capture is still open: a wrapper that had called the inner
        // end would have closed it. The delivery also releases the join.
        assert!(feed.deliver_moving(4, POISON_AFTER_MS + 33));
        close_with_the_end_pending(&keeper, &feed);
    }

    /// The user's retry while the camera's end is pending starts nothing:
    /// no second feed is handed out over two of the keeper's turns, the
    /// form of `a_users_retry_during_a_died_loops_pending_end_restarts_when_it_ends`
    /// in `tests/keeper.rs` (each turn waited for within the harness's
    /// guard, no sleep).
    #[test]
    fn a_start_under_not_released_is_refused_while_its_end_is_pending() {
        let (keeper, feeds, _stored, mut feed, _view) = not_released_overdue(Instant::now());
        // Releases the join, so the keeper takes turns again.
        assert!(feed.deliver_moving(4, POISON_AFTER_MS + 33));
        keeper.retry(RetryCause::User);
        for _ in 0..2 {
            assert!(
                keeper.wait_for_turn(support::GUARD),
                "the keeper did not turn"
            );
        }
        let fed = feeds.try_recv().err();
        assert_eq!(fed, Some(mpsc::TryRecvError::Empty), "a loop started");
        assert_eq!(keeper.view().phase, Phase::Stopping);
        close_with_the_end_pending(&keeper, &feed);
    }

    #[test]
    fn a_restart_keeps_the_last_sent_row() {
        let (keeper, feeds, stored, _first, _) = last_sent_ended(Instant::now());
        keeper.retry(RetryCause::User);
        // Loop two's feed: a start happened.
        let _second = feeds.recv_timeout(support::GUARD).expect("no second loop");
        let again = |view: &LoopView| view.generation >= 2 && ended_by_itself(view);
        let view = keeper
            .wait_for_view(again, LOOKS)
            .expect("loop two never ended");
        let shown = shown_for(&keeper, &view, &stored);
        assert_eq!(shown.row, Row::BareFaceLastSent);
        assert_eq!(shown.action, Some(Action::TryAgain));
    }

    #[test]
    fn under_windows_rule_without_the_tray_the_last_sent_value_shows_stopped() {
        let fixed = Instant::now();
        let needs = platform::needs_shown(platform::System::Windows);
        let (keeper, feeds, stored) = last_sent_keeper(needs, false, fixed);
        let (mut feed, observer) = three_frames_sent(&keeper, &feeds);
        let blur = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
        assert_eq!(observer.record(2).unwrap().policy, blur);
        let replaced = |view: &LoopView| view.phase == Phase::Running && view.replaced.show_as_is;
        keeper
            .wait_for_view(replaced, LOOKS)
            .expect("never replaced");
        feed.deliver(3, POISON_AFTER_MS);
        let view = keeper
            .wait_for_view(ended_by_itself, LOOKS)
            .expect("never ended");
        assert_eq!(view.published, Some(blur));
        assert_eq!(shown_for(&keeper, &view, &stored).row, Row::Stopped);
    }

    /// The arguments under which the picker may be opened at start: where
    /// the main screen draws the link to it.
    const PICKER: [&str; 6] = [
        "--screen",
        "picker",
        "--background",
        "image",
        "--model",
        "present",
    ];

    #[test]
    fn the_screen_option_names_each_screen_and_defaults_to_main() {
        assert_eq!(parsed(&[]).unwrap().start, StartScreen::Main);
        let names = [
            ("main", StartScreen::Main),
            ("settings", StartScreen::Settings),
            ("story", StartScreen::Story),
            ("maker", StartScreen::Maker),
            ("version", StartScreen::Version),
            ("licences", StartScreen::Licences),
            ("licence-text", StartScreen::LicenceText),
            ("help", StartScreen::Help),
            ("language", StartScreen::LanguageList),
            ("language-row", StartScreen::LanguageRow),
            ("settings-end", StartScreen::SettingsEnd),
        ];
        for (name, start) in names {
            let options = parsed(&["emoji", "--screen", name]).unwrap();
            assert_eq!(options.start, start, "{name}");
            assert_eq!(options.user.style, CoverStyle::Emoji, "{name}");
        }
        assert_eq!(parsed(&PICKER).unwrap().start, StartScreen::Picker);
    }

    #[test]
    fn the_picker_is_opened_only_where_the_main_screen_draws_its_link() {
        let options = parsed(&PICKER).unwrap();
        assert_eq!(options.user.background, BackgroundEffect::Picture);
        assert_eq!(options.model, Model::Present);
        let refused: [&[&str]; 3] = [
            &["--screen", "picker"],
            &["--screen", "picker", "--background", "image"],
            &["--screen", "picker", "--model", "present"],
        ];
        for arguments in refused {
            assert_eq!(parsed(arguments), None, "{arguments:?}");
        }
    }

    #[test]
    fn a_setup_screen_is_refused_beside_another_start_screen() {
        let setup = parsed(&["--setup", "install", "--screen", "main"]).unwrap();
        assert_eq!(setup.setup, Some(Screen::Install));
        assert_eq!(setup.start, StartScreen::Main);
        let starts = [
            "settings",
            "story",
            "maker",
            "version",
            "licences",
            "licence-text",
            "help",
        ];
        for start in starts {
            let arguments = ["--setup", "install", "--screen", start];
            assert_eq!(parsed(&arguments), None, "{start}");
        }
        let mut picker = PICKER.to_vec();
        picker.extend(["--setup", "install"]);
        assert_eq!(parsed(&picker), None);
    }

    #[test]
    fn the_theme_option_forces_a_theme_and_defaults_to_the_systems() {
        assert_eq!(parsed(&[]).unwrap().theme, None);
        let names = [("light", egui::Theme::Light), ("dark", egui::Theme::Dark)];
        for (name, theme) in names {
            let options = parsed(&["--theme", name, "mosaic"]).unwrap();
            assert_eq!(options.theme, Some(theme), "{name}");
            assert_eq!(options.user.style, CoverStyle::Mosaic, "{name}");
        }
    }

    #[test]
    fn the_face_option_names_each_face_and_defaults_to_the_square() {
        assert_eq!(parsed(&[]).unwrap().face, Face::Square);
        for (name, face) in [("square", Face::Square), ("generated", Face::Generated)] {
            assert_eq!(parsed(&["--face", name]).unwrap().face, face, "{name}");
        }
        let refused: [&[&str]; 4] = [
            &["--face", "round"],
            &["--face"],
            &["--face", "square", "--face", "generated"],
            &["--face=generated"],
        ];
        for arguments in refused {
            assert_eq!(parsed(arguments), None, "{arguments:?}");
        }
    }

    /// The centre of a box, in whole pixels.
    fn centre_x(rect: PixelRect) -> i32 {
        rect.x + i32::try_from(rect.width / 2).unwrap()
    }

    #[test]
    fn the_generated_face_gives_a_ready_setup_at_every_kept_position() {
        let faces = generated_faces();
        let kept = faces.positions.len();
        assert!(kept >= 3, "{kept} positions kept");
        assert_eq!(faces.points.len(), kept);
        let mut widest = 0;
        for pair in faces.positions.windows(2) {
            widest = widest.max(pair[1].x - pair[0].x);
        }
        assert!(widest <= MOST_STEP, "widest gap {widest}");
        for (position, points) in faces.positions.iter().zip(faces.points.iter()) {
            let at = position.x;
            // Under both kinds, so the shape chosen in the window keeps it masked.
            for kind in ALL_MASK_SHAPES {
                let readiness =
                    MaskReady::new().readiness(kind, &position.track, points, support::size());
                assert!(
                    readiness.ready && readiness.ready_to_start,
                    "x {at} {kind:?}"
                );
            }
            assert!(position.track.rect().width >= 38, "x {at}");
        }
        // Reported by the run that shows the positions.
        println!("kept {kept} of {POSITIONS} positions; widest gap {widest} px");
    }

    #[test]
    fn between_two_frames_the_generated_face_moves_at_most_its_bound() {
        let faces = generated_faces();
        let centre = |n| centre_x(faces.positions[faces.nearest(n)].track.rect());
        // Two whole walks of the square, both reversals among them.
        for n in 0..2 * 2 * (support::WIDTH - 16) {
            let step = (centre(n + 1) - centre(n)).abs();
            assert!(step <= MOST_STEP, "frame {n}: {step} px");
        }
    }

    /// The first frame whose generated face stands elsewhere than the
    /// frame's before it: where the face leaves the clamp at the walk's
    /// left end.
    fn first_move(faces: &GeneratedFaces) -> u32 {
        (1..support::WIDTH)
            .find(|&n| faces.nearest(n) != faces.nearest(n - 1))
            .unwrap()
    }

    /// The demo's generated setup run through the harness under 마스크 (the
    /// window's settings with the mask's hold on), under each mask kind:
    /// over 30 frames in which the face moves, each is published masked,
    /// never blurred instead.
    #[test]
    fn a_generated_face_is_published_masked_not_blurred() {
        for kind in ALL_MASK_SHAPES {
            a_generated_face_is_published_masked_under(kind);
        }
    }

    fn a_generated_face_is_published_masked_under(kind: MaskKind) {
        let faces = Arc::new(generated_faces());
        let from = first_move(&faces);
        // `mask_hold_settings` leaves the kind at its default: set it here.
        let mut settings = support::mask_hold_settings();
        settings.render.mask_kind = kind;
        let mut harness = Setup {
            settings,
            ..generated_setup(&faces, Model::Missing)
        }
        .start();
        // The start-up frame.
        harness.next();
        let mut moves = 0;
        for n in 1..from + 30 {
            let sent = harness.send(n, 100 * u64::from(n));
            let status = harness.wait_status(|status| status.sent > u64::from(n));
            assert_eq!(status.sent, u64::from(n) + 1, "frame {n}: another frame");
            if n < from {
                continue;
            }
            let track = &faces.positions[faces.nearest(n)].track;
            assert!(support::masked(&sent, n, track), "frame {n}: {sent:?}");
            assert!(!status.published_mask_blurred, "frame {n}: blurred");
            let previous = faces.positions[faces.nearest(n - 1)].track.rect();
            moves += usize::from(centre_x(track.rect()) != centre_x(previous));
        }
        assert!(moves >= 20, "the face moved in {moves} frames");
    }

    #[test]
    fn the_demo_offers_the_bundled_pictures() {
        assert!(demo_backgrounds().is_some());
    }

    #[test]
    fn the_update_option_names_each_answer_and_draws_no_row_without_it() {
        assert_eq!(parsed(&[]).unwrap().update, None);
        assert!(update_seam(None).is_some());
        let names = [
            ("idle", Answer::Idle),
            ("checking", Answer::Checking),
            ("uptodate", Answer::UpToDate),
            ("newer", Answer::Newer),
            ("failed", Answer::Failed),
        ];
        for (name, answer) in names {
            let options = parsed(&["emoji", "--update", name, "--language", "ko"]).unwrap();
            assert_eq!(options.update, Some(answer), "{name}");
            assert_eq!(options.user.style, CoverStyle::Emoji, "{name}");
            // `newer`'s fixed version parses: the seam is built.
            assert!(update_seam(Some(answer)).is_some(), "{name}");
        }
        let refused: [&[&str]; 4] = [
            &["--update", "later"],
            &["--update"],
            &["--update", "idle", "--update", "failed"],
            &["--update=idle"],
        ];
        for arguments in refused {
            assert_eq!(parsed(arguments), None, "{arguments:?}");
        }
    }

    /// `--install` names each of the fifteen states, all about the demo's
    /// newer version, only beside `--update`; without it nothing is shown.
    #[test]
    fn the_install_option_names_each_state_and_needs_the_update_row() {
        let version = Version::parse(NEWER.0).unwrap();
        let not_here = |reason| InstallShown::NotHere(reason, version);
        let names = [
            ("nothing", InstallShown::Nothing),
            ("not-this-mac", not_here(InstallNotHere::NotThisMac)),
            (
                "not-applications",
                not_here(InstallNotHere::NotInApplications),
            ),
            ("camera-off", not_here(InstallNotHere::CameraOff)),
            ("cannot-change", not_here(InstallNotHere::CannotChange)),
            ("not-this-copy", not_here(InstallNotHere::NotThisCopy)),
            ("offered", InstallShown::Offered(version)),
            ("downloading", InstallShown::Downloading(version)),
            ("ready", InstallShown::Ready(version)),
            ("ready-held", InstallShown::ReadyHeld(version)),
            ("installing", InstallShown::Installing(version)),
            (
                "failed-again",
                InstallShown::Failed(InstallRetry::Again, version),
            ),
            (
                "failed-by-hand",
                InstallShown::Failed(InstallRetry::ByHand, version),
            ),
            (
                "fetch-failed-again",
                InstallShown::FetchFailed(InstallRetry::Again, version),
            ),
            (
                "fetch-failed-by-hand",
                InstallShown::FetchFailed(InstallRetry::ByHand, version),
            ),
        ];
        assert_eq!(parsed(&[]).unwrap().install, InstallShown::Nothing);
        for (name, shown) in names {
            let options = parsed(&["--update", "newer", "--install", name]).unwrap();
            assert_eq!(options.install, shown, "{name}");
        }
        let refused: [&[&str]; 5] = [
            &["--install", "offered"],
            &["--update", "newer", "--install", "later"],
            &["--update", "newer", "--install"],
            &[
                "--update",
                "newer",
                "--install",
                "ready",
                "--install",
                "ready",
            ],
            &["--update", "newer", "--install=ready"],
        ];
        for arguments in refused {
            assert_eq!(parsed(arguments), None, "{arguments:?}");
        }
    }

    #[test]
    fn the_shot_option_takes_a_file_and_a_frame_count() {
        assert_eq!(parsed(&[]).unwrap().shot, None);
        let frames = |n| NonZeroU32::new(n).unwrap();
        let options = parsed(&["--shot", "out.png", "emoji"]).unwrap();
        let default = frames(SHOT_AFTER_DEFAULT);
        assert_eq!(options.shot, Some(("out.png".to_owned(), default)));
        for n in [1, 37, 600] {
            let text = n.to_string();
            let options = parsed(&["--shot-after", &text, "--shot", "out.png"]).unwrap();
            assert_eq!(options.shot, Some(("out.png".to_owned(), frames(n))));
        }
        assert!(USAGE.contains("[--shot <file.png> [--shot-after <frames, 1 to 600>]]"));
    }

    use export::Refusal;
    use export::tests::Scratch;

    /// A probe that finds an entry only at `at`.
    fn entry_only_at(at: PathBuf) -> impl FnMut(&Path) -> io::Result<()> {
        move |path| {
            if path == at {
                Ok(())
            } else {
                Err(io::ErrorKind::NotFound.into())
            }
        }
    }

    /// The real probe, as `checked_shot` uses.
    fn on_disk(path: &Path) -> io::Result<()> {
        fs::symlink_metadata(path).map(drop)
    }

    #[test]
    fn a_shot_is_refused_with_a_git_variable_set() {
        let scratch = Scratch::new();
        let file = scratch.text(&["out.png"]);
        for (git_dir, work_tree) in [(true, false), (false, true), (true, true)] {
            let refusal = shot_target(&file, git_dir, work_tree, on_disk).err();
            let git = Some(ShotRefusal::Directory(Refusal::GitEnvironment));
            assert_eq!(refusal, git, "{git_dir} {work_tree}");
        }
    }

    #[test]
    fn a_shot_inside_a_work_tree_is_refused() {
        let scratch = Scratch::new();
        let file = scratch.text(&["out.png"]);
        let dir = fs::canonicalize(scratch.path()).unwrap();
        let above = dir.parent().unwrap().join(".git");
        let refusal = shot_target(&file, false, false, entry_only_at(above)).err();
        assert_eq!(refusal, Some(ShotRefusal::Directory(Refusal::WorkTree)));
    }

    #[test]
    fn a_shot_in_a_missing_directory_is_refused() {
        let scratch = Scratch::new();
        let file = scratch.text(&["missing", "out.png"]);
        let refusal = shot_target(&file, false, false, on_disk).err();
        assert_eq!(refusal, Some(ShotRefusal::Directory(Refusal::Missing)));
    }

    #[test]
    fn a_shot_whose_name_is_not_a_png_is_refused() {
        let scratch = Scratch::new();
        for name in ["out.jpg", "out", "out.PNG", ".png"] {
            let file = scratch.text(&[name]);
            let refusal = shot_target(&file, false, false, on_disk).err();
            assert_eq!(refusal, Some(ShotRefusal::NotPng), "{name}");
        }
        for given in ["", "/"] {
            let refusal = shot_target(given, false, false, on_disk).err();
            assert_eq!(refusal, Some(ShotRefusal::NotPng), "{given:?}");
        }
    }

    #[test]
    fn a_shot_over_an_existing_file_is_refused_and_leaves_it() {
        let scratch = Scratch::new();
        fs::write(scratch.path().join("out.png"), b"kept").unwrap();
        let file = scratch.text(&["out.png"]);
        let refusal = shot_target(&file, false, false, on_disk).err();
        assert_eq!(refusal, Some(ShotRefusal::Exists));
        assert_eq!(fs::read(scratch.path().join("out.png")).unwrap(), b"kept");
    }

    #[test]
    fn a_good_shot_is_the_canonical_directory_joined_with_the_name() {
        let scratch = Scratch::new();
        fs::create_dir(scratch.path().join("x")).unwrap();
        let file = scratch.text(&["x", "..", "out.png"]);
        let wanted = fs::canonicalize(scratch.path()).unwrap().join("out.png");
        let probed = shot_target(&file, false, false, |_| Err(io::ErrorKind::NotFound.into()));
        // Compared, never printed: a failure's log must not hold the path.
        assert!(probed == Ok(wanted.clone()));
        assert!(shot_target(&file, false, false, on_disk) == Ok(wanted));
    }

    #[test]
    fn a_picture_is_written_as_an_unmultiplied_png_and_never_over_a_file() {
        let scratch = Scratch::new();
        let path = scratch.path().join("out.png");
        let pixels = vec![
            egui::Color32::RED,
            egui::Color32::from_rgba_unmultiplied(255, 0, 0, 128),
            egui::Color32::from_rgb(0, 255, 0),
            egui::Color32::from_rgb(0, 0, 255),
        ];
        let image = egui::ColorImage::new([2, 2], pixels);
        write_png(&path, &image).unwrap();
        let file = io::BufReader::new(fs::File::open(&path).unwrap());
        let mut reader = png::Decoder::new(file).read_info().unwrap();
        let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut bytes).unwrap();
        assert_eq!((info.width, info.height), (2, 2));
        assert_eq!(info.color_type, png::ColorType::Rgba);
        assert_eq!(info.bit_depth, png::BitDepth::Eight);
        let wanted: [u8; 16] = [
            255, 0, 0, 255, 255, 0, 0, 128, 0, 255, 0, 255, 0, 0, 255, 255,
        ];
        assert_eq!(bytes[..info.buffer_size()], wanted);
        let first = fs::read(&path).unwrap();
        let again = write_png(&path, &image).unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), first);
    }

    /// Whether anything is at `path` (a dangling link counts).
    fn entry_at(path: &Path) -> bool {
        match fs::symlink_metadata(path) {
            Ok(_) => true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => panic!("the probe failed: {:?}", error.kind()),
        }
    }

    #[test]
    fn a_failed_write_leaves_no_file() {
        let scratch = Scratch::new();
        let path = scratch.path().join("out.png");
        // Its pixels do not fill its size, which the encoder refuses after
        // the file was made.
        let short = egui::ColorImage {
            size: [2, 2],
            source_size: egui::Vec2::splat(2.0),
            pixels: vec![egui::Color32::RED],
        };
        assert!(write_png(&path, &short).is_err());
        assert!(!entry_at(&path));
    }

    #[test]
    fn write_png_refuses_a_size_past_u32_and_creates_nothing() {
        let scratch = Scratch::new();
        let path = scratch.path().join("out.png");
        // No pixels: nothing is allocated for the size.
        let huge = egui::ColorImage {
            size: [1 << 33, 1],
            source_size: egui::Vec2::ZERO,
            pixels: Vec::new(),
        };
        let refused = write_png(&path, &huge).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
        assert!(!entry_at(&path));
    }

    /// What [`Asking`] returns when its question said no, and when it said
    /// yes: two kinds, so a test tells which answer the start saw.
    const GIVEN_UP: StageError = StageError::capture(CaptureErrorKind::Other);
    const ASKED_YES: StageError = StageError::capture(CaptureErrorKind::Timeout);

    /// An inner source whose start asks the question once and fails with
    /// what it answered; it counts its starts and leaves behind an ending
    /// scripted to `left`.
    struct Asking {
        starts: usize,
        left: Option<EndState>,
    }

    impl LoopSource for Asking {
        fn start(&mut self, settings: Settings) -> Result<Started, StageError> {
            self.start_while(settings, &|| true)
        }

        fn start_while(
            &mut self,
            _: Settings,
            wanted: &dyn Fn() -> bool,
        ) -> Result<Started, StageError> {
            self.starts += 1;
            Err(if wanted() { ASKED_YES } else { GIVEN_UP })
        }

        fn left_behind(&mut self, _: Instant) -> Option<Box<dyn Ending>> {
            self.left
                .map(|state| Box::new(ScriptedEnding(state)) as Box<dyn Ending>)
        }
    }

    struct ScriptedEnding(EndState);

    impl Ending for ScriptedEnding {
        fn state(&mut self, _: Instant) -> EndState {
            self.0
        }
    }

    fn asking(mode: RowMode) -> RowSource<Asking> {
        RowSource {
            inner: Asking {
                starts: 0,
                left: None,
            },
            mode,
        }
    }

    #[test]
    fn a_row_source_hands_the_question_to_its_inner_source() {
        let mut source = asking(RowMode::LastSent);
        let asked = std::cell::Cell::new(0_usize);
        let no = || {
            asked.set(asked.get() + 1);
            false
        };
        let settings = UserSettings::default().pipeline(false);
        let result = source.start_while(settings, &no);
        assert_eq!(
            asked.get(),
            1,
            "the inner source asked the caller's question"
        );
        assert_eq!(result.err(), Some(GIVEN_UP));
        assert_eq!(source.inner.starts, 1);
    }

    #[test]
    fn a_failed_start_row_asks_nothing_and_starts_nothing() {
        let mut source = asking(RowMode::CannotOpen);
        let asked = std::cell::Cell::new(0_usize);
        let no = || {
            asked.set(asked.get() + 1);
            false
        };
        let settings = UserSettings::default().pipeline(false);
        let result = source.start_while(settings, &no);
        assert_eq!(result.err(), RowMode::CannotOpen.start_error());
        assert_eq!(source.inner.starts, 0);
        assert_eq!(asked.get(), 0);
    }

    #[test]
    fn a_row_source_hands_on_what_its_inner_source_left_behind() {
        let mut source = asking(RowMode::LastSent);
        source.inner.left = Some(EndState::NotEnded);
        // An origin only: the scripted ending ignores the time.
        let origin = Instant::now();
        let mut left = source
            .left_behind(origin)
            .expect("the inner source's ending comes through");
        assert_eq!(left.state(origin), EndState::NotEnded);
    }
}
