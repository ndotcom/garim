// SPDX-License-Identifier: GPL-3.0-or-later
//! The hand-off on its own, on one thread unless a test says otherwise.
//! Output frames are made by `compose` with a cover that fills every byte
//! with one value, so each picture says which frame it came from.

use std::sync::mpsc;
use std::time::Duration;

use garim_core::test_support::{fake_plan, fixed_generation};
use garim_core::{
    CaptureTime, Cover, CoverInput, CoverRegion, FaceLostSetting, FrameBuffer, FrameMut, FrameSize,
    OutputFrame, OutputLoan, PixelFormat, PixelRect, PolicyConfig, PolicyOutput, StageError,
    compose,
};

use super::{MaskHint, PreviewImage, PreviewReader, PreviewTap, Shared, lock, pair};

/// Bounds the one cross-thread wait; reaching it fails the test.
const GUARD: Duration = Duration::from_secs(5);

fn size() -> FrameSize {
    FrameSize::new(6, 4).unwrap()
}

/// Writes `self.0` over every byte, padding included, and opaque alpha.
struct Fill(u8);

impl Cover for Fill {
    fn cover(&mut self, _: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
        let (bytes, _) = out.plane_mut();
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = if index % 4 == 3 { 0xFF } else { self.0 };
        }
        Ok(())
    }
}

/// Writes a byte that depends on its position into every pixel byte, opaque
/// alpha, and [`PADDING`] into the stride padding, so a copy that misreads
/// the stride or repeats a row differs from the frame.
struct Pattern;

/// Never a pixel byte of [`Pattern`]'s frames, which stay below 251.
const PADDING: u8 = 0xEE;

impl Cover for Pattern {
    fn cover(&mut self, _: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
        let row = out.size().width() as usize * 4;
        let (bytes, stride) = out.plane_mut();
        for (index, byte) in bytes.iter_mut().enumerate() {
            let column = index % stride;
            *byte = match column {
                _ if column >= row => PADDING,
                _ if column % 4 == 3 => 0xFF,
                _ => (index % 251) as u8,
            };
        }
        Ok(())
    }
}

/// Calls `body` with a covered output frame filled with `value`, written
/// into a buffer whose stride is wider than its rows.
fn with_frame(value: u8, body: impl FnOnce(&OutputFrame<'_>)) {
    with_cover(size(), &mut Fill(value), body);
}

/// Calls `body` with a covered output frame of `size` drawn by `cover`, in
/// a buffer whose stride is eight bytes wider than its rows.
fn with_cover(size: FrameSize, cover: &mut dyn Cover, body: impl FnOnce(&OutputFrame<'_>)) {
    with_policy(size, PolicyOutput::Covered, cover, body);
}

/// Calls `body` with an output frame composed under a plan of `policy`.
fn with_policy(
    size: FrameSize,
    policy: PolicyOutput,
    cover: &mut dyn Cover,
    body: impl FnOnce(&OutputFrame<'_>),
) {
    let input = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let frame = input.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    );
    let whole = PixelRect {
        x: 0,
        y: 0,
        width: size.width(),
        height: size.height(),
    };
    let region = CoverRegion::new(whole, None, None).unwrap();
    let plan = fake_plan(frame.stamp(), policy, &[region]);
    let stride = size.width() as usize * 4 + 8;
    let mut out = FrameBuffer::with_strides(PixelFormat::Bgra8, size, stride).unwrap();
    let config = PolicyConfig::default();
    let output = compose(
        frame,
        &plan,
        &config,
        cover,
        OutputLoan::new(out.frame_mut()),
    );
    assert_eq!(output.policy(), policy);
    body(&output);
}

fn offer(tap: &mut PreviewTap, value: u8) {
    with_frame(value, |frame| tap.offer(frame, MaskHint::NoBlur, false));
}

/// The first byte of the picture `take` returns, which says its frame.
fn taken(reader: &mut PreviewReader) -> Option<u8> {
    reader.take().map(|image| image.bytes[0])
}

fn wanted_pair() -> (PreviewTap, PreviewReader) {
    let (tap, reader) = pair(size()).unwrap();
    reader.want(true);
    (tap, reader)
}

#[test]
fn a_preview_is_the_output_frame_byte_for_byte() {
    let (mut tap, mut reader) = wanted_pair();
    let mut expected = Vec::new();
    with_cover(size(), &mut Pattern, |frame| {
        let (plane, stride) = frame.plane();
        for row in plane.chunks(stride).take(4) {
            expected.extend_from_slice(&row[..6 * 4]);
        }
        tap.offer(frame, MaskHint::NoBlur, false);
    });
    assert!(!expected.contains(&PADDING));
    let image = reader.take().unwrap();
    assert_eq!(image.size(), size());
    let rows: Vec<u8> = image.rows().flatten().copied().collect();
    assert_eq!(rows, expected);
}

#[test]
fn a_frame_of_another_size_is_skipped() {
    let (mut tap, mut reader) = wanted_pair();
    let other = FrameSize::new(4, 4).unwrap();
    with_cover(other, &mut Fill(1), |frame| {
        tap.offer(frame, MaskHint::NoBlur, false)
    });
    assert_eq!(taken(&mut reader), None);
}

#[test]
fn a_stopped_loop_hands_over_no_picture() {
    let (mut tap, mut reader) = wanted_pair();
    offer(&mut tap, 1);
    drop(tap);
    assert_eq!(taken(&mut reader), None);
}

#[test]
fn nothing_is_copied_while_not_wanted() {
    let (mut tap, mut reader) = pair(size()).unwrap();
    offer(&mut tap, 1);
    reader.want(true);
    assert_eq!(taken(&mut reader), None);
}

#[test]
fn the_newest_picture_wins() {
    let (mut tap, mut reader) = wanted_pair();
    for value in 1..=3 {
        offer(&mut tap, value);
    }
    assert_eq!(taken(&mut reader), Some(3));
}

#[test]
fn take_returns_each_picture_once() {
    let (mut tap, mut reader) = wanted_pair();
    offer(&mut tap, 1);
    assert_eq!(taken(&mut reader), Some(1));
    assert_eq!(taken(&mut reader), None);
    offer(&mut tap, 2);
    assert_eq!(taken(&mut reader), Some(2));
}

#[test]
fn the_tap_never_waits_for_the_reader() {
    let (mut tap, mut reader) = wanted_pair();
    let held = lock(&reader.shared.slot);
    let (done, offered) = mpsc::channel();
    let offering = std::thread::spawn(move || {
        offer(&mut tap, 1);
        done.send(()).unwrap();
        tap
    });
    let returned = offered.recv_timeout(GUARD);
    drop(held);
    let _tap = offering.join().unwrap();
    assert!(returned.is_ok(), "offer waited for the reader's lock");
    assert_eq!(taken(&mut reader), None, "a skipped frame was handed over");
}

#[test]
fn a_frame_copied_before_want_false_is_never_taken() {
    let (mut tap, mut reader) = wanted_pair();
    offer(&mut tap, 1);
    reader.want(false);
    reader.want(true);
    assert_eq!(taken(&mut reader), None);
    offer(&mut tap, 2);
    assert_eq!(taken(&mut reader), Some(2));
}

#[test]
fn a_picture_carries_the_policy_of_its_frame() {
    let (mut tap, mut reader) = wanted_pair();
    let as_is = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
    // Each frame's own policy, with the three buffers cycling, so a picture
    // that kept a recycled buffer's old policy would show here.
    for policy in [
        as_is,
        PolicyOutput::Covered,
        PolicyOutput::Neutral,
        as_is,
        PolicyOutput::Neutral,
        PolicyOutput::Covered,
    ] {
        with_policy(size(), policy, &mut Fill(1), |frame| {
            tap.offer(frame, MaskHint::NoBlur, false)
        });
        assert_eq!(reader.take().map(PreviewImage::policy), Some(policy));
    }
}

/// Seven offers, so each of the three rotating buffers carries the flag
/// more than twice: a buffer that kept an older copy's flag would show.
#[test]
fn a_picture_carries_the_matte_flag_it_was_offered_with_through_every_buffer() {
    let (mut tap, mut reader) = wanted_pair();
    for matte in [true, false, true, false, true, false, true] {
        with_frame(1, |frame| tap.offer(frame, MaskHint::NoBlur, matte));
        assert_eq!(reader.take().map(PreviewImage::matte), Some(matte));
    }
}

#[test]
fn a_blank_picture_says_neutral() {
    assert_eq!(
        PreviewImage::blank(size()).unwrap().policy(),
        PolicyOutput::Neutral
    );
}

/// The window's facts of a picture copy `stood`, the mask hint and the
/// matte fact, each into its own field, through `PictureFacts::of` and
/// through `PreviewTexture::show` (an egui context with no painter is
/// enough for an upload).
#[test]
fn picture_facts_copy_stood_the_mask_hint_and_the_matte_from_the_image() {
    use crate::window::picture::{PictureFacts, PreviewTexture};
    let ctx = egui::Context::default();
    for (stood, mask_hint, matte) in [
        (true, MaskHint::NoBlur, false),
        (false, MaskHint::Blurred, true),
        (false, MaskHint::Unavailable, false),
        (false, MaskHint::NoBlur, true),
    ] {
        let mut image = PreviewImage::blank(size()).unwrap();
        image.policy = PolicyOutput::Covered;
        image.stood = stood;
        image.mask_hint = mask_hint;
        image.matte = matte;
        let facts = PictureFacts::of(&image);
        let expected = PictureFacts {
            policy: PolicyOutput::Covered,
            stood,
            mask_hint,
            matte,
        };
        assert_eq!(facts, expected);
        let mut texture = PreviewTexture::new();
        texture.show(&ctx, &image);
        assert_eq!(texture.facts(), Some(expected));
    }
    let mut painted = ctx.run_ui(egui::RawInput::default(), |_| {});
    painted.textures_delta.clear();
}

#[test]
fn the_stopper_ends_copies_while_the_reader_is_held() {
    let (mut tap, mut reader) = wanted_pair();
    let stopper = reader.stopper();
    std::thread::spawn(move || stopper.stop()).join().unwrap();
    offer(&mut tap, 1);
    let slot = lock(&tap.shared.slot);
    assert!(slot.ready.is_none(), "a picture was copied after the stop");
    drop(slot);
    assert_eq!(taken(&mut reader), None);
}

#[test]
fn a_picture_from_before_the_stopper_is_never_taken() {
    let (mut tap, mut reader) = wanted_pair();
    offer(&mut tap, 1);
    reader.stopper().stop();
    reader.want(true);
    assert_eq!(taken(&mut reader), None);
    offer(&mut tap, 2);
    assert_eq!(taken(&mut reader), Some(2));
}

/// The keeper's stop can land after the window's `want(true)`: the keeper
/// acts on a "not shown" it read before the window came back. Only the
/// reader's next `want(true)` lets a picture be taken again, which is why
/// the window asks on every drawn pass that may show the preview, not once
/// when it is shown.
#[test]
fn a_stop_after_a_want_leaves_the_next_frame_untaken_until_asked_again() {
    let (mut tap, mut reader) = pair(size()).unwrap();
    let stopper = reader.stopper();
    reader.want(true);
    stopper.stop();
    offer(&mut tap, 1);
    assert_eq!(taken(&mut reader), None);
    reader.want(true);
    offer(&mut tap, 2);
    assert_eq!(taken(&mut reader), Some(2));
}

#[test]
fn a_stopper_prints_nothing_of_the_picture() {
    let (_tap, reader) = wanted_pair();
    assert_eq!(format!("{:?}", reader.stopper()), "PreviewStop { .. }");
}

/// Where the whole pictures in the slot, the tap and the reader live,
/// sorted: the same three places mean the same three buffers, so nothing
/// was allocated in place of one.
fn buffers(tap: &PreviewTap, reader: &PreviewReader) -> Vec<usize> {
    let slot = lock(&tap.shared.slot);
    let all = [slot.ready.as_ref(), slot.spare.as_ref()]
        .into_iter()
        .flatten()
        .chain([&tap.own, &reader.own]);
    let mut places: Vec<usize> = all
        .filter(|image: &&PreviewImage| image.bytes.len() == 6 * 4 * 4)
        .map(|image| image.bytes.as_ptr() as usize)
        .collect();
    places.sort_unstable();
    places
}

#[test]
fn three_buffers_survive_want_cycles() {
    let (mut tap, mut reader) = wanted_pair();
    let made = buffers(&tap, &reader);
    assert_eq!(made.len(), 3);
    for round in 0..4u8 {
        offer(&mut tap, round);
        if round % 2 == 0 {
            reader.want(false);
            reader.want(true);
        }
        let _ = reader.take();
        offer(&mut tap, round);
        let _ = reader.take();
        let _ = reader.take();
        assert_eq!(buffers(&tap, &reader), made, "round {round}");
    }
}

#[test]
fn dropping_the_reader_stops_copies() {
    let (mut tap, reader) = wanted_pair();
    drop(reader);
    offer(&mut tap, 1);
    let slot = lock(&tap.shared.slot);
    assert!(slot.ready.is_none(), "a picture was copied with no reader");
}

#[test]
fn a_poisoned_slot_still_passes_pictures() {
    let (mut tap, mut reader) = wanted_pair();
    let shared: std::sync::Arc<Shared> = std::sync::Arc::clone(&reader.shared);
    let poisoner = std::thread::spawn(move || {
        let _held = lock(&shared.slot);
        panic!("poisons the slot");
    });
    assert!(poisoner.join().is_err());
    assert!(reader.shared.slot.is_poisoned());
    offer(&mut tap, 7);
    assert_eq!(taken(&mut reader), Some(7));
}
