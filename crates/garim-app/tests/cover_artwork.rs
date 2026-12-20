// SPDX-License-Identifier: GPL-3.0-or-later
//! The bundled cover pictures (`garim_app::artwork`): each emoji choice
//! draws the file its name says, the emoji sources are the recorded
//! files, and in the loop the pictures are drawn over the fill, or, when
//! they cannot be loaded, every frame is neutral. The whole-frame cover
//! draws black while no face is found, whatever background picture is
//! stored, and reports it; the background effect 이미지 draws the stored
//! picture, and a picked one replaces it.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

#[path = "pipeline/support.rs"]
#[expect(dead_code, reason = "this binary uses only part of the harness")]
mod support;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

use std::num::NonZeroU8;

use garim_app::artwork::{
    BackgroundPicture, Backgrounds, BundledArtwork, Installed, cover_factory, decode_for_pick,
    load, load_with,
};
use garim_app::pipeline::{InferenceState, Limits, Settings};
use garim_app::settings::{FaceLost, UserSettings};
use garim_core::test_support::{fake_plan, fixed_generation, run_cover};
use garim_core::{
    CoverRegion, CoverStyle, FaceLostSetting, FrameBuffer, LandmarkPoint, PixelFormat,
    PolicyOutput, Recovery, Stage, StageError,
};
use garim_render::{
    Artwork, BackgroundEffect, Bgr, CoverArtwork, CoverPicture, EmojiChoice, FittedPicture,
    FrameCover, RenderSettings,
};
use support::*;

/// The whole-frame solid cover and the freeze's fall-back: pure black,
/// whatever the mask colour (ADR-0004, amendment of 2026-12-14). Written
/// out here, not taken from the renderer.
const WHOLE_FRAME_BLACK: Bgr = Bgr {
    blue: 0,
    green: 0,
    red: 0,
};

const CHOICES: [(EmojiChoice, &str); 6] = [
    (EmojiChoice::Grinning, "emoji_u1f600"),
    (EmojiChoice::Joy, "emoji_u1f602"),
    (EmojiChoice::Sunglasses, "emoji_u1f60e"),
    (EmojiChoice::Cat, "emoji_u1f431"),
    (EmojiChoice::Dog, "emoji_u1f436"),
    (EmojiChoice::Panda, "emoji_u1f43c"),
];

fn covers_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/covers")
}

/// `name`'s PNG read from the repository, not from the binary.
fn decoded_from_disk(name: &str) -> Arc<Artwork> {
    let bytes = std::fs::read(covers_dir().join(format!("emoji/{name}.png"))).unwrap();
    let icon = eframe::icon_data::from_png_bytes(&bytes).unwrap();
    Arc::new(Artwork::new(icon.width, icon.rgba).unwrap())
}

fn emoji_settings(emoji: EmojiChoice) -> RenderSettings {
    RenderSettings {
        style: CoverStyle::Emoji,
        emoji,
        ..render(COLOUR)
    }
}

/// One frame of `size()` with one region over most of it, drawn with
/// `artwork` and `settings`.
fn draw(artwork: CoverArtwork, settings: RenderSettings) -> Vec<u8> {
    let input = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let frame = input.frame(fixed_generation(1), 0, at(0));
    let region = CoverRegion::new(rect(32, 4, 64), None, None).unwrap();
    let plan = fake_plan(frame.stamp(), PolicyOutput::Covered, &[region]);
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let mut cover = FrameCover::new(size(), settings, artwork).unwrap();
    run_cover(&mut cover, frame, &plan, out.frame_mut()).unwrap();
    out.frame_mut().plane_mut().0.to_vec()
}

#[test]
fn each_emoji_choice_is_its_own_picture() {
    let bundled = load().unwrap().covers;
    let mut drawn = Vec::new();
    for (choice, name) in CHOICES {
        let only = decoded_from_disk(name);
        let expected = CoverArtwork {
            mask: Arc::clone(&bundled.mask),
            emoji: std::array::from_fn(|_| Arc::clone(&only)),
            own: None,
            whole_frame: None,
        };
        let got = draw(bundled.clone(), emoji_settings(choice));
        assert!(got == draw(expected, emoji_settings(choice)), "{name}");
        drawn.push(got);
    }
    // Six different pictures, so the comparison above could fail.
    for (i, a) in drawn.iter().enumerate() {
        assert!(drawn[i + 1..].iter().all(|b| a != b));
    }
}

/// The `(path, SHA-256)` rows of a `SOURCES.md`: table rows whose first
/// cell is a path in backticks and whose last backticked value is 64 hex
/// digits.
fn recorded_hashes(sources: &str) -> Vec<(String, String)> {
    sources
        .lines()
        .filter_map(|line| {
            let mut quoted = line.strip_prefix("| `")?.split('`').step_by(2);
            let path = quoted.next()?;
            let hash = quoted.last()?;
            let is_hash = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
            is_hash.then(|| (path.to_owned(), hash.to_ascii_lowercase()))
        })
        .collect()
}

/// What is wrong in `dir` against its `SOURCES.md`: a recorded file that
/// is missing or whose SHA-256 differs, and a file under `emoji/` or
/// `mask/` with no row.
fn hash_mismatches(dir: &Path) -> Vec<String> {
    let sources = std::fs::read_to_string(dir.join("SOURCES.md")).unwrap();
    let rows = recorded_hashes(&sources);
    let mut wrong = Vec::new();
    for (path, hash) in &rows {
        match std::fs::read(dir.join(path)) {
            Ok(bytes) => {
                let actual: String = Sha256::digest(&bytes)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                if actual != *hash {
                    wrong.push(format!("{path}: hash differs"));
                }
            }
            Err(_) => wrong.push(format!("{path}: missing")),
        }
    }
    for folder in ["emoji", "mask"] {
        for entry in std::fs::read_dir(dir.join(folder)).unwrap() {
            let path = format!("{folder}/{}", entry.unwrap().file_name().to_string_lossy());
            if !rows.iter().any(|(recorded, _)| *recorded == path) {
                wrong.push(format!("{path}: no row"));
            }
        }
    }
    wrong
}

#[test]
fn every_bundled_file_matches_its_recorded_hash() {
    let rows = recorded_hashes(&std::fs::read_to_string(covers_dir().join("SOURCES.md")).unwrap());
    // Six SVGs and six PNGs of the emoji, two licence files, the mask's
    // SVG and PNG.
    assert_eq!(rows.len(), 16, "{rows:?}");
    assert_eq!(hash_mismatches(&covers_dir()), Vec::<String>::new());
}

#[test]
fn a_changed_byte_a_missing_file_or_a_missing_row_is_caught() {
    let copy = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("covers-hash-check");
    let _ = std::fs::remove_dir_all(&copy);
    for folder in ["emoji", "mask"] {
        std::fs::create_dir_all(copy.join(folder)).unwrap();
        for entry in std::fs::read_dir(covers_dir().join(folder)).unwrap() {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), copy.join(folder).join(entry.file_name())).unwrap();
        }
    }
    let sources = std::fs::read_to_string(covers_dir().join("SOURCES.md")).unwrap();
    let without_row: String = sources
        .lines()
        .filter(|line| !line.starts_with("| `emoji/emoji_u1f60e.png`"))
        .map(|line| format!("{line}\n"))
        .collect();
    std::fs::write(copy.join("SOURCES.md"), without_row).unwrap();
    let changed = copy.join("emoji/emoji_u1f431.png");
    let mut bytes = std::fs::read(&changed).unwrap();
    bytes[100] ^= 1;
    std::fs::write(&changed, bytes).unwrap();
    std::fs::remove_file(copy.join("mask/mask.svg")).unwrap();
    let mut wrong = hash_mismatches(&copy);
    wrong.sort();
    assert_eq!(
        wrong,
        [
            "emoji/emoji_u1f431.png: hash differs",
            "emoji/emoji_u1f60e.png: no row",
            "mask/mask.svg: missing",
        ]
    );
}

/// Frame 1 with face A, drawn in the loop with the bundled pictures and
/// `render`.
fn sent_with_bundled_artwork(render: RenderSettings) -> garim_vcam::fake::Sent {
    let mut harness = Setup {
        settings: Settings {
            render,
            ..settings(FaceLostSetting::StrongBlur)
        },
        ..Setup::default()
    }
    .start_with_cover(cover_factory(load(), size()));
    harness.next();
    harness.send(1, 0)
}

/// The emoji alone covers (ADR-0015, amended 2026-12-11): the 12x12 box of
/// face A lies inside the grinning emoji's opaque disc, so none of its
/// pixels is the camera's, and none is the cover colour (no fill); the
/// region's corner, outside the disc, is the camera's. Face A's box
/// (56, 30, 12) grown by 0.3 of 12 on each side and rounded outward is the
/// region (52, 26, 20, 20); frame 1 is the track's first, so the emoji is
/// placed raw on that region.
#[test]
fn the_bundled_emoji_is_drawn_with_no_fill_in_the_loop() {
    let sent = sent_with_bundled_artwork(emoji_settings(EmojiChoice::Grinning));
    assert_eq!(sent.policy, PolicyOutput::Covered);
    assert_eq!(sent.fallback, None);
    assert_eq!(bare_pixels(&sent, 1, face_a()), 0);
    let area = face_a();
    let colour = [COLOUR.blue, COLOUR.green, COLOUR.red, 0xFF];
    for y in area.y..area.y + area.height as i32 {
        for x in area.x..area.x + area.width as i32 {
            assert_ne!(
                pixel_at(&sent, LandmarkPoint { x, y }),
                colour,
                "({x}, {y})"
            );
        }
    }
    let corner = LandmarkPoint { x: 52, y: 26 };
    assert_eq!(pixel_at(&sent, corner), camera_pixel(1, 52, 26));
}

#[test]
fn the_bundled_mask_is_drawn_over_the_fill_in_the_loop() {
    let sent = sent_with_bundled_artwork(RenderSettings {
        style: CoverStyle::Mask,
        ..render(COLOUR)
    });
    assert_eq!(sent.policy, PolicyOutput::Covered);
    assert_eq!(sent.fallback, None);
    assert_eq!(bare_pixels(&sent, 1, face_a()), 0);
    assert!(!filled(&sent, face_a(), COLOUR));
}

/// What `load` returns for a picture that does not decode; the truncated
/// picture itself is fed to the loader in `artwork.rs`'s own test, which
/// a test outside the crate cannot reach.
const LOAD_FAILED: StageError = StageError {
    stage: Stage::Render,
    recovery: Recovery::Fatal,
};

#[test]
fn a_picture_that_does_not_decode_ends_in_neutral() {
    let builds = Arc::new(AtomicU64::new(0));
    let mut harness = Setup {
        settings: Settings {
            render: emoji_settings(EmojiChoice::Grinning),
            ..settings(FaceLostSetting::StrongBlur)
        },
        ..Setup::default()
    }
    .start_with_cover(counted(&builds, cover_factory(Err(LOAD_FAILED), size())));
    harness.next();
    for n in 1..=3 {
        let sent = harness.send(n, 100 * u64::from(n));
        assert!(is_neutral(&sent), "frame {n}: {sent:?}");
    }
    // Built once for these settings, then not retried: the error is the
    // factory's `Fatal`, not the pipeline's own stand-in for it.
    assert_eq!(builds.load(Ordering::SeqCst), 1);
    // Another style is tried once, and fails the same way.
    harness
        .pipeline()
        .set_settings(settings(FaceLostSetting::StrongBlur));
    for n in 4..=5 {
        let sent = harness.send(n, 100 * u64::from(n));
        assert!(is_neutral(&sent), "frame {n}: {sent:?}");
    }
    assert_eq!(builds.load(Ordering::SeqCst), 2);
    let status = harness.status_now();
    assert_eq!(status.output, Some(LOAD_FAILED));
}

/// `make_cover`, counting its calls in `builds`.
fn counted<C>(
    builds: &Arc<AtomicU64>,
    mut make_cover: impl FnMut(RenderSettings) -> Result<C, StageError> + Send + 'static,
) -> impl FnMut(RenderSettings) -> Result<C, StageError> + Send + 'static {
    let builds = Arc::clone(builds);
    move |render| {
        builds.fetch_add(1, Ordering::SeqCst);
        make_cover(render)
    }
}

/// The mask in a mid-grey cover colour: a flat silhouette would draw one
/// colour over the region; the mask's shading draws several.
#[test]
fn the_bundled_mask_is_drawn_with_its_shading() {
    let grey = Bgr {
        blue: 128,
        green: 128,
        red: 128,
    };
    let settings = RenderSettings {
        style: CoverStyle::Mask,
        ..render(grey)
    };
    let out = draw(load().unwrap().covers, settings);
    let region = rect(32, 4, 64);
    let colours: BTreeSet<&[u8]> = (region.y as u32..region.y as u32 + region.height)
        .flat_map(|y| (region.x as u32..region.x as u32 + region.width).map(move |x| (x, y)))
        .map(|(x, y)| {
            let at = 4 * (y * WIDTH + x) as usize;
            &out[at..at + 4]
        })
        .collect();
    assert!(colours.len() > 2, "{}", colours.len());
}

/// The four quadrants of [`quadrants`], top left, top right, bottom left,
/// bottom right; none is a camera pixel, the neutral grey or [`COLOUR`].
const QUADRANTS: [[u8; 3]; 4] = [
    [0x01, 0x02, 0x03],
    [0x40, 0x50, 0x60],
    [0x90, 0xA0, 0xB0],
    [0xF1, 0xF2, 0xF3],
];

/// The pixel of [`quadrants`] at (`x`, `y`), alpha 0xFF as the cover draws
/// it whatever the picture holds.
fn quadrant_pixel(x: u32, y: u32) -> [u8; 4] {
    let [b, g, r] = QUADRANTS[usize::from(x >= WIDTH / 2) + 2 * usize::from(y >= HEIGHT / 2)];
    [b, g, r, 0xFF]
}

/// A picture of exactly the frame's size, so its fit is the picture itself
/// (the fit's own scaling is `garim-render`'s to test); alpha 0x40, which
/// the cover must not send.
fn quadrants() -> CoverPicture {
    let bgra: Vec<u8> = (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| quadrant_pixel(x, y)))
        .flat_map(|[b, g, r, _]| [b, g, r, 0x40])
        .collect();
    CoverPicture::new(WIDTH, HEIGHT, bgra.into()).unwrap()
}

fn whole_frame() -> garim_core::PixelRect {
    garim_core::PixelRect {
        x: 0,
        y: 0,
        width: WIDTH,
        height: HEIGHT,
    }
}

/// The bundled covers with `background`.
fn with_background(background: Option<CoverPicture>) -> BundledArtwork {
    BundledArtwork {
        backgrounds: Backgrounds::of(BackgroundPicture::default().id(), background),
        ..load().unwrap()
    }
}

/// A loop on `artwork` under `face_lost` whose model finds nothing and does
/// `failure` on the frames `fails` names, under `limits`; its start-up
/// frame read.
fn cover_loop_with(
    artwork: BundledArtwork,
    face_lost: FaceLostSetting,
    fails: fn(u32) -> bool,
    failure: Step,
    limits: Limits,
) -> Harness {
    let mut harness = Setup {
        detect: script(move |n| if fails(n) { failure } else { NOTHING }),
        settings: settings(face_lost),
        limits,
        ..Setup::default()
    }
    .start_with_cover(cover_factory(Ok(artwork), size()));
    harness.next();
    assert!(is_neutral(&harness.send(1, 0)), "start-up");
    harness
}

/// 영상을 끄기 as the window asks for it, with a background picture that
/// decodes: the whole frame is the solid fill, and that is what is
/// reported.
#[test]
fn the_cover_option_sends_and_reports_the_solid_fill() {
    let user = UserSettings {
        face_lost: FaceLost::Cover,
        ..UserSettings::default()
    };
    let face_lost = user.pipeline(true).face_lost;
    let mut harness = Setup {
        detect: script(|_| NOTHING),
        settings: settings(face_lost),
        limits: PACED,
        ..Setup::default()
    }
    .start_with_cover(cover_factory(
        Ok(with_background(Some(quadrants()))),
        size(),
    ));
    harness.next();
    assert!(is_neutral(&harness.send(1, 0)), "start-up");
    let sent = harness.send(2, 600);
    let solid = FaceLostSetting::WholeFrameCover;
    assert_eq!(sent.policy, PolicyOutput::FaceNotFound(solid));
    assert!(filled(&sent, whole_frame(), WHOLE_FRAME_BLACK));
    let status = harness.wait_status(|status| status.sent == 3);
    assert_eq!(status.published, Some(PolicyOutput::FaceNotFound(solid)));
}

/// Under 영상을 끄기 with a background picture that decodes, a model error
/// or time-out sends the neutral frame, not the black frame.
#[test]
fn whole_frame_cover_sends_neutral_frame_when_model_errors_or_times_out() {
    let solid = FaceLostSetting::WholeFrameCover;
    let mut harness = cover_loop_with(
        with_background(Some(quadrants())),
        solid,
        |n| n == 2,
        Step::Fail(DETECT_RETRY),
        PACED,
    );
    let sent = harness.send(2, 600);
    assert!(is_neutral(&sent), "{sent:?}");
    let status = harness.wait_status(|status| status.sent == 3);
    assert_eq!(status.published, Some(PolicyOutput::Neutral));
    drop(harness);
    // The time-out: the model hangs on frame 2; the watchdog's neutral
    // frames are sent in its place.
    let mut harness = cover_loop_with(
        with_background(Some(quadrants())),
        solid,
        |n| n == 2,
        Step::Hold([None, None]),
        WATCHDOG,
    );
    harness.deliver(2, 600);
    harness.detector.wait_held(1);
    harness.skip_sent();
    for _ in 0..2 {
        let sent = harness.next();
        assert!(is_neutral(&sent), "{sent:?}");
    }
    let status = harness.wait_status(|status| status.inference == InferenceState::Unavailable);
    assert_eq!(status.published, Some(PolicyOutput::Neutral));
    harness.detector.release();
}

/// The frame under 배경 이미지 drawn from `artwork` while the segmenter
/// yields no matte (every build fails), so the picture stands alone
/// outside face A's cover.
fn no_matte_background_frame(
    artwork: Result<BundledArtwork, StageError>,
) -> garim_vcam::fake::Sent {
    let mut setup = Setup {
        segmenter_builds: script(|_| SegmentBuild::Fail(SEGMENT_FATAL)),
        ..Setup::default()
    };
    setup.settings.render.background = BackgroundEffect::Picture;
    let mut harness = setup.start_with_cover(cover_factory(artwork, size()));
    assert!(is_neutral(&harness.next()), "start-up");
    harness.deliver(1, 100);
    let sent = harness.next_composed();
    assert!(
        matches!(sent.policy, PolicyOutput::Covered | PolicyOutput::Holding),
        "{:?}",
        sent.policy
    );
    sent
}

/// How far a BGRA pixel's green and blue both stand above its red, the
/// colour of open water: `min(G - R, B - R)`.
fn blue_green([blue, green, red, _]: [u8; 4]) -> i32 {
    let red = i32::from(red);
    (i32::from(green) - red).min(i32::from(blue) - red)
}

/// A point on `underwater-window.jpg`'s open water at the harness's
/// 128x72: outside [`FACE_A_REGION`], off the frame's first and last two
/// rows and columns.
const ON_THE_WATER: LandmarkPoint = LandmarkPoint { x: 64, y: 20 };

/// The line between the water and everything else at [`ON_THE_WATER`]:
/// the midpoint of [`blue_green`] in the composed output under
/// `underwater-window` (153) and under the first default (-48), measured
/// through this harness, `(153 - 48) / 2`. A JPEG's decoded bytes are not
/// promised equal across decoders, so the tests assert a side of this line,
/// with room on each, not exact colours. It stands above 34, the value of
/// the camera's second marker ([`MARKER_TWO`]), the bluest-green colour
/// that could show there instead of the picture; the first marker, a grey
/// or the default mask's white is at or below zero.
const WATER_LINE: i32 = (153 - 48) / 2;

/// Whether `blue_green` lies on the water's side of [`WATER_LINE`].
fn on_the_water(blue_green: i32) -> bool {
    blue_green > WATER_LINE
}

/// The picture the source decodes (the stored `background-picture`) is the
/// one the 이미지 background draws: the underwater window's water shows at
/// its point, and the first default's wall does not.
#[test]
fn the_stored_background_picture_is_the_one_the_background_draws() {
    let picture = BackgroundPicture::UnderwaterWindow;
    let water = no_matte_background_frame(load_with(picture, None));
    let drawn = blue_green(pixel_at(&water, ON_THE_WATER));
    assert!(on_the_water(drawn), "{drawn}");
    let first = no_matte_background_frame(load());
    let control = blue_green(pixel_at(&first, ON_THE_WATER));
    assert!(control < WATER_LINE, "{control}");
}

/// 마지막 장면에서 멈추기 as the settings send it: the freeze, and the cover
/// told to keep its last covered frame.
fn freeze_settings() -> Settings {
    let user = UserSettings {
        face_lost: FaceLost::Freeze,
        ..UserSettings::default()
    };
    let asked = user.pipeline(false);
    assert!(asked.render.keep_covered);
    Settings {
        face_lost: asked.face_lost,
        render: RenderSettings {
            keep_covered: asked.render.keep_covered,
            ..render(COLOUR)
        },
        ..settings(asked.face_lost)
    }
}

/// A loop with the bundled covers under the freeze whose model finds face
/// A on frames 1 and 2 when `face` and nothing after.
fn freeze_loop(face: bool) -> Harness {
    freeze_loop_finding(move |n| face && n <= 2)
}

/// A loop with the bundled covers under the freeze whose model finds face
/// A on the frames `found` names and nothing on the others.
fn freeze_loop_finding(found: impl Fn(u32) -> bool + Send + Sync + 'static) -> Harness {
    let step = move |n: u32| if found(n) { one(face_a()) } else { NOTHING };
    let mut harness = Setup {
        detect: script(step),
        settings: freeze_settings(),
        ..Setup::default()
    }
    .start_with_cover(cover_factory(load(), size()));
    harness.next();
    harness
}

const FREEZE: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
const SOLID: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover);

/// No face ever found, so nothing was kept: the cover draws the solid fill
/// and says so through the output thread's wrapper, and the frame is sent
/// and published as the solid cover, never as the freeze.
#[test]
fn a_freeze_without_a_kept_frame_is_published_as_solid_through_the_output_thread() {
    let mut harness = freeze_loop(false);
    assert!(is_neutral(&harness.send(1, 0)), "start-up");
    let sent = harness.send(2, 600);
    assert_eq!((sent.policy, sent.fallback), (SOLID, None));
    assert!(filled(&sent, whole_frame(), WHOLE_FRAME_BLACK));
    let status = harness.wait_status(|status| status.sent == 3);
    assert_eq!(status.published, Some(SOLID));
}

/// Frames 1 and 2 covered, frame 3 held, then the face stays lost: the
/// frames sent are frame 2's covered output, published as the freeze,
/// while it is at most `FREEZE_BOUND` old by capture time; then the solid
/// cover, published as such.
#[test]
fn a_frozen_frame_is_published_as_the_freeze() {
    let mut harness = freeze_loop(true);
    assert_eq!(harness.send(1, 0).policy, PolicyOutput::Covered);
    let covered = harness.send(2, 33);
    assert_eq!(covered.policy, PolicyOutput::Covered);
    assert_eq!(bare_pixels(&covered, 2, face_a()), 0);
    assert_eq!(harness.send(3, 66).policy, PolicyOutput::Holding);
    let bound = garim_core::FREEZE_BOUND.as_millis() as u64;
    for (n, millis) in [(4, 700), (5, 30_000), (6, 33 + bound)] {
        let sent = harness.send(n, millis);
        assert_eq!((sent.policy, sent.fallback), (FREEZE, None), "{millis}");
        assert!(sent.bytes == covered.bytes, "{millis}: not frame 2");
        let status = harness.wait_status(|status| status.sent == u64::from(n) + 1);
        assert_eq!(status.published, Some(FREEZE), "{millis}");
    }
    let sent = harness.send(7, 34 + bound);
    assert_eq!((sent.policy, sent.fallback), (SOLID, None));
    assert!(filled(&sent, whole_frame(), WHOLE_FRAME_BLACK));
    let status = harness.wait_status(|status| status.sent == 8);
    assert_eq!(status.published, Some(SOLID));
}

/// A render setting changed while frozen (the mosaic size, the freeze still
/// chosen) rebuilds the cover, which keeps nothing: the next frame (5) is
/// the solid black cover, published as the solid cover. That the new size
/// reached the rebuilt cover is proven by frame 6, the next covered frame:
/// it is byte for byte frame 6 of a second run of the same loop, fed the
/// same six frames at the same times with the new size set before frame 1,
/// so the tracker's history is the same in both; a rebuilt cover that kept
/// the old size draws another mosaic there. The next covered frame with
/// every face detected is kept, and the freeze holds it.
#[test]
fn a_render_setting_changed_while_frozen_sends_solid() {
    let found = |n: u32| matches!(n, 1 | 2 | 6);
    let resized = Settings {
        render: RenderSettings {
            mosaic: garim_render::MosaicSize::Coarse,
            ..freeze_settings().render
        },
        ..freeze_settings()
    };
    assert_ne!(resized.render.mosaic, freeze_settings().render.mosaic);
    let mut harness = freeze_loop_finding(found);
    assert_eq!(harness.send(1, 0).policy, PolicyOutput::Covered);
    let covered = harness.send(2, 33);
    assert_eq!(harness.send(3, 66).policy, PolicyOutput::Holding);
    let frozen = harness.send(4, 700);
    assert_eq!(frozen.policy, FREEZE);
    assert!(frozen.bytes == covered.bytes, "not frame 2");

    harness.pipeline().set_settings(resized);
    let sent = harness.send(5, 733);
    assert_eq!((sent.policy, sent.fallback), (SOLID, None));
    assert!(filled(&sent, whole_frame(), WHOLE_FRAME_BLACK));
    let status = harness.wait_status(|status| status.sent == 6);
    assert_eq!(status.published, Some(SOLID));

    let covered = harness.send(6, 766);
    assert_eq!(covered.policy, PolicyOutput::Covered);
    assert_eq!(bare_pixels(&covered, 6, face_a()), 0);
    let mut resized_from_the_start = freeze_loop_finding(found);
    resized_from_the_start.pipeline().set_settings(resized);
    for (n, millis) in [(1, 0), (2, 33), (3, 66), (4, 700), (5, 733)] {
        resized_from_the_start.send(n, millis);
    }
    let expected = resized_from_the_start.send(6, 766);
    assert_eq!(expected.policy, PolicyOutput::Covered);
    assert!(
        covered.bytes == expected.bytes,
        "frame 6 is not drawn with the new mosaic size"
    );
    assert_eq!(harness.send(7, 800).policy, PolicyOutput::Holding);
    let sent = harness.send(8, 1400);
    assert_eq!((sent.policy, sent.fallback), (FREEZE, None));
    assert!(sent.bytes == covered.bytes, "not frame 6");
    let status = harness.wait_status(|status| status.sent == 9);
    assert_eq!(status.published, Some(FREEZE));
}

// A picture picked in the window while the loop runs: the window decodes
// and fits it off the loop, installs it in the shared slot, then hands the
// loop settings naming it. These drive the real factory and slot directly,
// in that order, as the window does.

/// Three one-colour pictures, none the neutral grey nor [`COLOUR`].
const PIC_A: [u8; 4] = [0x12, 0x34, 0x56, 0xFF];
const PIC_B: [u8; 4] = [0x65, 0x43, 0x21, 0xFF];
const PIC_C: [u8; 4] = [0x2A, 0x7B, 0x3C, 0xFF];

fn id(n: u8) -> NonZeroU8 {
    NonZeroU8::new(n).unwrap()
}

/// A one-colour picture, whose fit to any size is that colour.
fn plain(colour: [u8; 4]) -> CoverPicture {
    CoverPicture::new(1, 1, Arc::from(colour.as_slice())).unwrap()
}

/// `plain(colour)` fitted to the harness's size, as the window's worker
/// hands it to `Backgrounds::install`.
fn fitted(colour: [u8; 4]) -> Option<(garim_core::FrameSize, FittedPicture)> {
    Some((size(), FittedPicture::fit(&plain(colour), size()).unwrap()))
}

/// The bundled covers sharing `backgrounds`' slot.
fn artwork_on(backgrounds: &Backgrounds) -> BundledArtwork {
    BundledArtwork {
        backgrounds: backgrounds.clone(),
        ..load().unwrap()
    }
}

/// The pipeline's settings, as the window sends them, with the background
/// effect 이미지 and picture `id` named: a picture in use. Under
/// [`picture_loop`], which yields no matte, every frame after the start-up
/// wait is that picture alone (ADR-0028, item 4), where these tests can
/// read it.
fn image_fill(id: NonZeroU8) -> Settings {
    let user = UserSettings {
        background: BackgroundEffect::Picture,
        ..UserSettings::default()
    };
    let settings = user.pipeline_with(Some(id), None);
    assert_eq!(settings.render.picture, Some(id), "premise");
    settings
}

/// What the loops of [`image_fill`] publish once the start-up wait is over
/// and no face is found: the default face-lost setting.
const LOST: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);

/// The default settings' mask colour as a BGRA pixel: what 이미지 draws
/// when the cover holds no picture (ADR-0028, item 5).
fn mask_colour() -> [u8; 4] {
    let colour = UserSettings::default().colour.bgr();
    [colour.blue, colour.green, colour.red, 0xFF]
}

/// A loop on the real factory over `backgrounds`, started with `settings`,
/// whose model finds nothing and whose segmenter never builds, so no frame
/// has a matte; its start-up frame read.
fn picture_loop(backgrounds: &Backgrounds, settings: Settings) -> Harness {
    let mut harness = Setup {
        detect: script(|_| NOTHING),
        segmenter_builds: script(|_| SegmentBuild::Fail(SEGMENT_FATAL)),
        settings,
        ..Setup::default()
    }
    .start_with_cover(cover_factory(Ok(artwork_on(backgrounds)), size()));
    harness.next();
    harness
}

/// Delivers frame `n` and returns the next sent frame, asserting that it
/// was composed for its send, not sent again: after a settings change a
/// frame sent again would still show the old picture. Under `PACED` the
/// output thread sends a frame again only after `Limits::refresh()` (27 s
/// of real time) without a pair (`pipeline/output.rs`, its run loop), and
/// these tests deliver every frame at once, so none is sent again and the
/// closing counts of sends hold.
fn send_composed(harness: &mut Harness, n: u32, millis: u64) -> garim_vcam::fake::Sent {
    harness.deliver(n, millis);
    let (sent, resent) = harness.next_resent();
    assert!(!resent, "frame {n} was sent again: {sent:?}");
    sent
}

/// The picture in use stays while the new one is installed; the settings
/// naming the new one rebuild the cover, which draws it. No frame is
/// neutral and every delivered frame is sent.
#[test]
fn a_pick_while_streaming_swaps_the_picture_without_a_neutral_frame() {
    let backgrounds = with_background(Some(plain(PIC_A))).backgrounds;
    let first = BackgroundPicture::default().id();
    let mut harness = picture_loop(&backgrounds, image_fill(first));
    assert!(is_neutral(&harness.send(1, 0)), "start-up");
    let sent = harness.send(2, 600);
    assert!(
        sent.policy == LOST && picture_alone(&sent, PIC_A),
        "{sent:?}"
    );

    let underwater_window = BackgroundPicture::UnderwaterWindow;
    let (decoded, fit) = decode_for_pick(underwater_window, backgrounds.size()).unwrap();
    assert_eq!(
        backgrounds.install(underwater_window.id(), decoded, fit),
        Installed::Fitted
    );
    for (n, millis) in [(3, 633), (4, 666)] {
        let sent = harness.send(n, millis);
        assert!(picture_alone(&sent, PIC_A), "frame {n}: {sent:?}");
    }
    harness
        .pipeline()
        .set_settings(image_fill(underwater_window.id()));
    for (n, millis) in [(5, 700), (6, 733)] {
        let sent = send_composed(&mut harness, n, millis);
        assert!(!is_neutral(&sent) && sent.policy == LOST, "frame {n}");
        let drawn = blue_green(pixel_at(&sent, ON_THE_WATER));
        assert!(on_the_water(drawn), "frame {n}: {drawn}");
    }
    harness.wait_status(|status| status.sent == 7);
}

/// A loop that starts after the window installed a new picture but before
/// it handed over the settings naming it draws the old picture, which the
/// factory that drew it left fitted in the slot; the settings then bring
/// the new one.
#[test]
fn a_loop_started_between_the_slot_and_the_settings_draws_the_old_picture() {
    let backgrounds = Backgrounds::of(id(1), Some(plain(PIC_A)));
    drop(cover_factory(Ok(artwork_on(&backgrounds)), size()));
    assert_eq!(
        backgrounds.install(id(2), plain(PIC_B), fitted(PIC_B)),
        Installed::Fitted
    );
    let mut harness = picture_loop(&backgrounds, image_fill(id(1)));
    assert!(is_neutral(&harness.send(1, 0)), "start-up");
    for (n, millis) in [(2, 600), (3, 633)] {
        let sent = harness.send(n, millis);
        assert!(picture_alone(&sent, PIC_A), "frame {n}: {sent:?}");
    }
    harness.pipeline().set_settings(image_fill(id(2)));
    let sent = send_composed(&mut harness, 4, 666);
    assert!(picture_alone(&sent, PIC_B), "{sent:?}");
}

/// A pick while no picture is drawn (the defaults: blur when the face is
/// lost, no background effect) gives settings equal to those in use, so
/// the loop builds no new cover.
#[test]
fn equal_settings_build_no_new_cover() {
    let builds = Arc::new(AtomicU64::new(0));
    let backgrounds = Backgrounds::of(id(1), Some(plain(PIC_A)));
    let user = UserSettings::default();
    let make = cover_factory(Ok(artwork_on(&backgrounds)), size());
    let mut harness = Setup {
        settings: user.pipeline_with(Some(id(1)), None),
        ..Setup::default()
    }
    .start_with_cover(counted(&builds, make));
    harness.next();
    harness.send(1, 0);
    assert_eq!(builds.load(Ordering::SeqCst), 1, "premise");
    let cool_living = BackgroundPicture::CoolLiving;
    assert_eq!(
        backgrounds.install(cool_living.id(), plain(PIC_B), fitted(PIC_B)),
        Installed::Fitted
    );
    let picked = UserSettings {
        background_picture: cool_living,
        ..user
    };
    harness
        .pipeline()
        .set_settings(picked.pipeline_with(Some(cool_living.id()), None));
    for (n, millis) in [(2, 33), (3, 66)] {
        assert!(!is_neutral(&harness.send(n, millis)), "frame {n}");
    }
    assert_eq!(builds.load(Ordering::SeqCst), 1);
}

/// A loop started with settings naming a picture the slot holds no more
/// (two picks made while it started) draws 이미지's backdrop in the mask
/// colour (a missing picture under 이미지, ADR-0028, item 5), never the
/// neutral frame and never another picture; the newest settings, which the
/// keeper hands over at the end of that start's turn, bring their picture
/// on the next frame.
#[test]
fn a_loop_started_with_a_picture_the_slot_no_longer_holds_recovers_on_the_next_settings() {
    let backgrounds = Backgrounds::of(id(1), Some(plain(PIC_A)));
    drop(cover_factory(Ok(artwork_on(&backgrounds)), size()));
    backgrounds.install(id(2), plain(PIC_B), fitted(PIC_B));
    backgrounds.install(id(3), plain(PIC_C), fitted(PIC_C));
    let mut harness = picture_loop(&backgrounds, image_fill(id(1)));
    assert!(is_neutral(&harness.send(1, 0)), "start-up");
    for (n, millis) in [(2, 600), (3, 633)] {
        let sent = harness.send(n, millis);
        assert!(!is_neutral(&sent), "frame {n}");
        assert!(picture_alone(&sent, mask_colour()), "frame {n}: {sent:?}");
    }
    harness.pipeline().set_settings(image_fill(id(3)));
    let sent = send_composed(&mut harness, 4, 666);
    assert!(picture_alone(&sent, PIC_C), "{sent:?}");
}

/// A loop that starts at a size the old picture was never fitted for,
/// after the window installed a new picture but before it handed over the
/// settings naming it: the old picture is not fitted to the loop's size, so
/// 이미지's backdrop is the mask colour (a missing picture under 이미지,
/// ADR-0028, item 5; never the neutral frame, never the new picture
/// unasked); the settings naming the new picture bring it on the next
/// frame. This is the stated limit of about one frame of the solid colour
/// for a starting loop.
#[test]
fn a_loop_started_at_another_size_between_the_slot_and_the_settings_draws_the_solid_colour_then_the_new_picture()
 {
    let earlier = garim_core::FrameSize::new(32, 18).unwrap();
    assert_ne!(earlier, size(), "premise");
    let backgrounds = Backgrounds::of(id(1), Some(plain(PIC_A)));
    drop(cover_factory(Ok(artwork_on(&backgrounds)), earlier));
    let fit = FittedPicture::fit(&plain(PIC_B), earlier).unwrap();
    assert_eq!(
        backgrounds.install(id(2), plain(PIC_B), Some((earlier, fit))),
        Installed::Fitted
    );
    let mut harness = picture_loop(&backgrounds, image_fill(id(1)));
    assert!(is_neutral(&harness.send(1, 0)), "start-up");
    for (n, millis) in [(2, 600), (3, 633)] {
        let sent = harness.send(n, millis);
        assert!(!is_neutral(&sent), "frame {n}");
        assert!(picture_alone(&sent, mask_colour()), "frame {n}: {sent:?}");
    }
    harness.pipeline().set_settings(image_fill(id(2)));
    let sent = send_composed(&mut harness, 4, 666);
    assert!(picture_alone(&sent, PIC_B), "{sent:?}");
    harness.wait_status(|status| status.sent == 5);
}

/// 마지막 장면에서 멈추기 under 모자이크 (whose hold keeps the covered frames
/// the freeze may send) with `background`, picture 1 ready.
fn freeze_user(background: BackgroundEffect) -> UserSettings {
    UserSettings {
        style: CoverStyle::Mosaic,
        face_lost: FaceLost::Freeze,
        background,
        ..UserSettings::default()
    }
}

/// A loop under the freeze: whether a background effect is on, so each
/// frame's detection waits for its matte run.
struct FreezeLoop {
    harness: Harness,
    ordered: bool,
}

impl FreezeLoop {
    /// Delivers frame `n` captured at `millis` and returns the frame
    /// composed for it. Under a background effect a live frame drawn
    /// without a matte is never kept for the freeze, and nothing orders the
    /// matte thread before a frame; so, as `pipeline_background.rs` does,
    /// detection is held until the matte thread has entered frame `n`'s run,
    /// which comes after the previous run's matte was stored: from frame 2
    /// on, a matte exists when the frame is composed.
    fn step(&mut self, n: u32, millis: u64) -> garim_vcam::fake::Sent {
        self.harness.deliver(n, millis);
        if self.ordered {
            if n >= 2 {
                self.harness.segmenter.wait_frame(n);
            }
            self.harness.detector.release();
        }
        let sent = self.harness.next_composed();
        if self.ordered && n == 1 {
            // The build takes the waiting input unrun: frame 2 after it.
            self.harness.segmenter.wait_built(1);
        }
        sent
    }
}

/// A loop on the real factory over a slot holding picture 1 under
/// `user`'s settings, whose model finds face A on frames 1 to 3 and 7;
/// frames 1 to 5 sent, the last the freeze of frame 3. Returns the slot,
/// the loop and frame 3.
fn frozen_with_a_picture(user: UserSettings) -> (Backgrounds, FreezeLoop, Vec<u8>) {
    let backgrounds = Backgrounds::of(id(1), Some(plain(PIC_A)));
    let ordered = user.background != BackgroundEffect::None;
    let harness = Setup {
        detect: script(move |n| {
            let faces = [matches!(n, 1..=3 | 7).then(face_a), None];
            if ordered {
                Step::Hold(faces)
            } else {
                Step::Faces(faces)
            }
        }),
        settings: user.pipeline_with(Some(id(1)), None),
        ..Setup::default()
    }
    .start_with_cover(cover_factory(Ok(artwork_on(&backgrounds)), size()));
    let mut run = FreezeLoop { harness, ordered };
    run.harness.next();
    for (n, millis) in [(1, 0), (2, 33)] {
        assert_eq!(run.step(n, millis).policy, PolicyOutput::Covered);
    }
    let covered = run.step(3, 66);
    assert_eq!(covered.policy, PolicyOutput::Covered);
    assert_eq!(run.step(4, 100).policy, PolicyOutput::Holding);
    let frozen = run.step(5, 700);
    assert_eq!(frozen.policy, FREEZE);
    assert!(frozen.bytes == covered.bytes, "not frame 3");
    (backgrounds, run, covered.bytes)
}

/// Picks picture 2 for `user`: installed, then the settings handed over.
fn pick_second(backgrounds: &Backgrounds, harness: &Harness, user: UserSettings) {
    let cool_living = BackgroundPicture::CoolLiving;
    assert_eq!(cool_living.id(), id(2), "premise");
    backgrounds.install(id(2), plain(PIC_B), fitted(PIC_B));
    let picked = UserSettings {
        background_picture: cool_living,
        ..user
    };
    harness
        .pipeline()
        .set_settings(picked.pipeline_with(Some(id(2)), None));
}

/// With 배경 이미지 the pick changes the render settings: the new cover
/// keeps no frame, so the freeze falls to the solid cover until a face is
/// found again, whose covered frame the freeze then holds.
#[test]
fn a_pick_under_the_freeze_sends_the_solid_cover_until_a_face_returns() {
    let user = freeze_user(BackgroundEffect::Picture);
    let (backgrounds, mut run, _) = frozen_with_a_picture(user);
    pick_second(&backgrounds, &run.harness, user);
    let sent = run.step(6, 733);
    assert_eq!((sent.policy, sent.fallback), (SOLID, None));
    assert!(filled(&sent, whole_frame(), WHOLE_FRAME_BLACK), "{sent:?}");
    run.harness
        .wait_status(|status| status.published == Some(SOLID));

    let covered = run.step(7, 766);
    assert_eq!(covered.policy, PolicyOutput::Covered);
    assert_eq!(run.step(8, 800).policy, PolicyOutput::Holding);
    let sent = run.step(9, 1400);
    assert_eq!((sent.policy, sent.fallback), (FREEZE, None));
    assert!(sent.bytes == covered.bytes, "not frame 7");
}

/// With no picture in use the pick leaves the settings equal: no new cover,
/// and the freeze keeps sending the frozen frame.
#[test]
fn a_pick_under_the_freeze_without_the_picture_effect_keeps_the_frozen_frame() {
    let user = freeze_user(BackgroundEffect::None);
    let (backgrounds, mut run, covered) = frozen_with_a_picture(user);
    pick_second(&backgrounds, &run.harness, user);
    let sent = run.step(6, 733);
    assert_eq!((sent.policy, sent.fallback), (FREEZE, None));
    assert!(sent.bytes == covered, "not frame 3");
}
