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

use std::path::PathBuf;
use std::sync::Arc;

use garim_app::artwork::{cover_factory, load};
use garim_app::pipeline::Settings;
use garim_core::test_support::{fake_plan, fixed_generation, run_cover};
use garim_core::{
    CoverRegion, CoverStyle, FaceLostSetting, FrameBuffer, PixelFormat, PolicyOutput, Recovery,
    Stage, StageError,
};
use garim_render::{Artwork, CoverArtwork, EmojiChoice, FrameCover, RenderSettings};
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

/// The byte length of each Noto Emoji source as recorded when it was
/// fetched (its SHA-256 is in `assets/covers/SOURCES.md`). No SHA-256
/// implementation is in the dependency tree yet, so this checks the
/// length and that `SOURCES.md` records a hash for the file; the hash
/// itself is checked once a SHA-256 crate is a dependency (#78).
#[test]
fn every_bundled_emoji_svg_has_its_recorded_length_and_a_recorded_hash() {
    let lengths = [3153, 7425, 2416, 3625, 56726, 57652];
    let sources = std::fs::read_to_string(covers_dir().join("SOURCES.md")).unwrap();
    for ((_, name), length) in CHOICES.into_iter().zip(lengths) {
        let file = format!("emoji/{name}.svg");
        let bytes = std::fs::read(covers_dir().join(&file)).unwrap();
        assert_eq!(bytes.len(), length, "{file}");
        let row = sources
            .lines()
            .find(|line| line.starts_with(&format!("| `{file}` |")))
            .unwrap_or_else(|| panic!("no row for {file}"));
        let hash = row.trim_end_matches(['|', ' ', '`']).rsplit('`').next();
        assert!(
            hash.is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())),
            "{row}"
        );
    }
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
    let mut harness = Setup {
        settings: Settings {
            render: emoji_settings(EmojiChoice::Grinning),
            ..settings(FaceLostSetting::StrongBlur)
        },
        ..Setup::default()
    }
    .start_with_cover(cover_factory(Err(LOAD_FAILED), size()));
    harness.next();
    for n in 1..=3 {
        let sent = harness.send(n, 100 * u64::from(n));
        assert!(is_neutral(&sent), "frame {n}: {sent:?}");
    }
    // Another style is tried, and fails the same way.
    harness
        .pipeline()
        .set_settings(settings(FaceLostSetting::StrongBlur));
    let sent = harness.send(4, 400);
    assert!(is_neutral(&sent), "{sent:?}");
    let status = harness.status_now();
    assert_eq!(status.output, Some(LOAD_FAILED));
}
