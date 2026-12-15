// SPDX-License-Identifier: GPL-3.0-or-later
//! The user's own picture in the loop (ADR-0030): the real cover factory
//! over a shared `OwnCovers` slot, driven as the window drives it (install,
//! then the settings naming the pick). A pick reaches a running loop; with
//! no picture held the own choice blurs a found face and never sends it
//! bare. Pictures are two flat synthetic colours.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

#[path = "pipeline/support.rs"]
#[expect(dead_code, reason = "this binary uses only part of the harness")]
mod support;

use garim_app::artwork::{BundledArtwork, OwnCovers, OwnPicture, cover_factory, load};
use garim_app::own_cover::Square;
use garim_app::pipeline::Settings;
use garim_app::settings::UserSettings;
use garim_core::{CoverStyle, LandmarkPoint, PolicyOutput};
use garim_render::{EmojiChoice, OwnPick};
use support::*;

/// Two opaque colours, straight RGBA, neither the camera's nor the
/// neutral grey.
const A: [u8; 4] = [0xC8, 0x14, 0x8C, 0xFF];
const B: [u8; 4] = [0x14, 0xA0, 0x3C, 0xFF];

/// The centre of face A's box (56, 30, 12).
const FACE_CENTRE: LandmarkPoint = LandmarkPoint { x: 62, y: 36 };

/// `rgba` as the output's BGRA pixel.
fn bgra([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    [b, g, r, a]
}

/// A flat 8x8 picture of `colour`.
fn flat(colour: [u8; 4]) -> Square {
    Square::new(8, colour.repeat(64)).unwrap()
}

/// The user's settings with 이모지 and the own picture chosen.
fn own_user() -> UserSettings {
    UserSettings {
        style: CoverStyle::Emoji,
        emoji: EmojiChoice::Own(OwnPick::STORED),
        ..UserSettings::default()
    }
}

/// The pipeline's settings for `user` with `pick`, the slot's current
/// pick, as the window sends them.
fn sent_settings(user: &UserSettings, pick: Option<OwnPick>) -> Settings {
    user.pipeline_with(None, pick)
}

/// A loop on the real factory over the bundled covers and `own`, whose
/// model finds face A on every frame; its start-up frame read.
fn own_loop(own: &OwnCovers, settings: Settings) -> Harness {
    let artwork = BundledArtwork {
        own: own.clone(),
        ..load().unwrap()
    };
    let mut harness = Setup {
        settings,
        ..Setup::default()
    }
    .start_with_cover(cover_factory(Ok(artwork), size()));
    harness.next();
    harness
}

/// Delivers frame `n` and returns the frame composed for it, never one
/// sent again (which would still show the cover before a settings change).
fn send_composed(harness: &mut Harness, n: u32, millis: u64) -> garim_vcam::fake::Sent {
    harness.deliver(n, millis);
    let (sent, resent) = harness.next_resent();
    assert!(!resent, "frame {n} was sent again: {sent:?}");
    sent
}

/// Whether `colour` (RGBA) is any pixel of `sent`.
fn shows(sent: &garim_vcam::fake::Sent, colour: [u8; 4]) -> bool {
    sent.bytes.as_chunks::<4>().0.contains(&bgra(colour))
}

/// Face A's box under the region blur, as BGRA: the harness's two-colour
/// checkerboard camera picture blurred, one colour all over the box
/// (read from the loop's output on 2026-12-15).
const BLURRED_CHECKERBOARD: [u8; 4] = [60, 51, 43, 255];

/// Face A covered by a blur: covered, no camera pixel in its box, neither
/// picture anywhere, not the neutral frame. That it is the region blur
/// itself, pixel for pixel, is pinned in `garim-render`
/// (`own_with_no_picture_blurs_the_region`); here the loop is checked to
/// reach it, and the tests below check it is not the default emoji. (The
/// box is not checked for more than one colour: the harness's camera
/// picture is a two-colour checkerboard, which the region blur turns into
/// one colour, [`BLURRED_CHECKERBOARD`], all over face A's box.)
fn blurred(sent: &garim_vcam::fake::Sent, n: u32) -> bool {
    sent.policy == PolicyOutput::Covered
        && !is_neutral(sent)
        && bare_pixels(sent, n, face_a()) == 0
        && !shows(sent, A)
        && !shows(sent, B)
}

/// The pixels of face A's box in `sent`, row by row.
fn face_box(sent: &garim_vcam::fake::Sent) -> Vec<[u8; 4]> {
    let area = face_a();
    (area.y..area.y + area.height as i32)
        .flat_map(|y| (area.x..area.x + area.width as i32).map(move |x| LandmarkPoint { x, y }))
        .map(|point| pixel_at(sent, point))
        .collect()
}

/// Face A's box in each of `frames` on a loop of its own over `own`,
/// started with `user`'s settings naming no pick, the same frames at the
/// same times.
fn boxes_of(own: &OwnCovers, user: &UserSettings, frames: &[(u32, u64)]) -> Vec<Vec<[u8; 4]>> {
    let mut harness = own_loop(own, sent_settings(user, None));
    frames
        .iter()
        .map(|&(n, millis)| face_box(&harness.send(n, millis)))
        .collect()
}

/// Face A's box in each of `frames` as a loop with the default emoji
/// (Grinning) draws it: what a factory that handed the own choice the
/// default emoji would send.
fn grinning_boxes(frames: &[(u32, u64)]) -> Vec<Vec<[u8; 4]>> {
    let user = UserSettings {
        emoji: EmojiChoice::Grinning,
        ..own_user()
    };
    boxes_of(&OwnCovers::default(), &user, frames)
}

#[test]
fn a_second_pick_reaches_the_running_cover() {
    let own = OwnCovers::default();
    let first = own.install(OwnPicture::new(&flat(A)).unwrap());
    let user = own_user();
    let mut harness = own_loop(&own, sent_settings(&user, Some(first)));
    let sent = harness.send(1, 0);
    assert_eq!(sent.policy, PolicyOutput::Covered);
    assert_eq!(pixel_at(&sent, FACE_CENTRE), bgra(A));

    let second = own.install(OwnPicture::new(&flat(B)).unwrap());
    assert_ne!(first, second);
    harness
        .pipeline()
        .set_settings(sent_settings(&user, Some(second)));
    let sent = send_composed(&mut harness, 2, 33);
    assert_eq!(pixel_at(&sent, FACE_CENTRE), bgra(B));
    assert!(!shows(&sent, A), "{sent:?}");
}

#[test]
fn a_first_pick_at_run_time_replaces_the_blur() {
    let own = OwnCovers::default();
    let user = own_user();
    let mut harness = own_loop(&own, sent_settings(&user, None));
    let sent = harness.send(1, 0);
    assert!(blurred(&sent, 1), "{sent:?}");

    let pick = own.install(OwnPicture::new(&flat(A)).unwrap());
    harness
        .pipeline()
        .set_settings(sent_settings(&user, Some(pick)));
    let sent = send_composed(&mut harness, 2, 33);
    assert_eq!(pixel_at(&sent, FACE_CENTRE), bgra(A));
}

/// The own choice with no picture held (a missing or refused copy): the
/// face is blurred over its region, on every frame, never sent bare and
/// never neutral.
#[test]
fn with_no_picture_held_the_own_choice_blurs_a_found_face() {
    const FRAMES: [(u32, u64); 3] = [(1, 0), (2, 33), (3, 66)];
    let grinning = grinning_boxes(&FRAMES);
    let own = OwnCovers::default();
    let mut harness = own_loop(&own, sent_settings(&own_user(), None));
    for ((n, millis), emoji) in FRAMES.into_iter().zip(grinning) {
        let sent = harness.send(n, millis);
        assert!(blurred(&sent, n), "frame {n}: {sent:?}");
        assert_ne!(pixel_at(&sent, FACE_CENTRE), camera_pixel(n, 62, 36));
        assert_ne!(face_box(&sent), emoji, "frame {n}: the default emoji");
        // Exactly the blur's colour, so a solid fill of another colour fails.
        assert!(
            face_box(&sent).iter().all(|&px| px == BLURRED_CHECKERBOARD),
            "frame {n}: {:?}",
            face_box(&sent)
        );
    }
}

/// After a clear the settings the window sends name no pick, and the
/// cover they build blurs the face as a loop whose slot never held a
/// picture does, until the choice changes to a bundled emoji, which is
/// drawn.
#[test]
fn clear_returns_the_face_to_the_blur_until_the_choice_changes() {
    let own = OwnCovers::default();
    let pick = own.install(OwnPicture::new(&flat(A)).unwrap());
    let user = own_user();
    let mut harness = own_loop(&own, sent_settings(&user, Some(pick)));
    assert_eq!(pixel_at(&harness.send(1, 0), FACE_CENTRE), bgra(A));

    own.clear();
    harness.pipeline().set_settings(sent_settings(&user, None));
    const FRAMES: [(u32, u64); 3] = [(1, 0), (2, 33), (3, 66)];
    let grinning = grinning_boxes(&FRAMES);
    let never_held = boxes_of(&OwnCovers::default(), &user, &FRAMES);
    let blur = send_composed(&mut harness, 2, 33);
    assert!(blurred(&blur, 2), "{blur:?}");
    assert_ne!(face_box(&blur), grinning[1], "frame 2: the default emoji");
    assert_eq!(face_box(&blur), never_held[1], "frame 2");
    let again = send_composed(&mut harness, 3, 66);
    assert!(blurred(&again, 3), "{again:?}");
    assert_ne!(face_box(&again), grinning[2], "frame 3: the default emoji");
    assert_eq!(face_box(&again), never_held[2], "frame 3");

    let cat = UserSettings {
        emoji: EmojiChoice::Cat,
        ..user
    };
    harness.pipeline().set_settings(sent_settings(&cat, None));
    let drawn = send_composed(&mut harness, 4, 100);
    assert_eq!(drawn.policy, PolicyOutput::Covered);
    assert!(!is_neutral(&drawn) && !shows(&drawn, A));
    assert_ne!(pixel_at(&drawn, FACE_CENTRE), pixel_at(&again, FACE_CENTRE));
}
