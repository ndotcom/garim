// SPDX-License-Identifier: GPL-3.0-or-later
//! The bundled cover pictures (`garim_app::artwork`): each emoji choice
//! draws the file its name says, the emoji sources are the recorded
//! files, and in the loop the pictures are drawn over the fill, or, when
//! they cannot be loaded, every frame is neutral.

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

use garim_app::artwork::{cover_factory, load};
use garim_app::pipeline::Settings;
use garim_core::test_support::{fake_plan, fixed_generation, run_cover};
use garim_core::{
    CoverRegion, CoverStyle, FaceLostSetting, FrameBuffer, PixelFormat, PolicyOutput, Recovery,
    Stage, StageError,
};
use garim_render::{Artwork, Bgr, CoverArtwork, EmojiChoice, FrameCover, RenderSettings};
use support::*;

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
    let bundled = load().unwrap();
    let mut drawn = Vec::new();
    for (choice, name) in CHOICES {
        let only = decoded_from_disk(name);
        let expected = CoverArtwork {
            mask: Arc::clone(&bundled.mask),
            emoji: std::array::from_fn(|_| Arc::clone(&only)),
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

#[test]
fn the_bundled_emoji_is_drawn_over_the_fill_in_the_loop() {
    let sent = sent_with_bundled_artwork(emoji_settings(EmojiChoice::Grinning));
    assert_eq!(sent.policy, PolicyOutput::Covered);
    assert_eq!(sent.fallback, None);
    assert_eq!(bare_pixels(&sent, 1, face_a()), 0);
    assert!(!filled(&sent, face_a(), COLOUR));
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
    let out = draw(load().unwrap(), settings);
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
