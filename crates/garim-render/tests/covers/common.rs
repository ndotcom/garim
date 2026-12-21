// SPDX-License-Identifier: GPL-3.0-or-later
//! Frames, plans and pixel access shared by the cover tests.

use std::sync::Arc;
use std::time::Duration;

use garim_core::test_support::{fake_plan, fixed_generation, run_cover};
use garim_core::{
    CaptureTime, CoverPlan, CoverRegion, CoverStyle, Frame, FrameBuffer, FrameSize, PixelFormat,
    PixelRect, PolicyOutput, StageError,
};
use garim_render::{
    Artwork, Bgr, CoverArtwork, CoverPicture, EmojiChoice, FittedPicture, FrameCover, MosaicSize,
    OwnPick, RenderSettings,
};

/// The cover colour of every test, and the dental mask's under the hold;
/// no test picture uses it.
pub const COLOUR: Bgr = Bgr {
    blue: 0x21,
    green: 0x43,
    red: 0x65,
};
pub const COLOUR_PIXEL: [u8; 4] = [0x21, 0x43, 0x65, 0xFF];

/// The whole-frame solid cover and the freeze's fall-back: pure black,
/// opaque, whatever the mask colour (ADR-0004, amendment of 2026-12-14).
/// Written out here, not taken from the renderer, so a wrong value there
/// is not copied into the expectation.
pub const WHOLE_FRAME_BLACK: [u8; 4] = [0x00, 0x00, 0x00, 0xFF];

/// Bytes of stride padding past every row of the test buffers.
const PADDING: usize = 12;
/// What the test buffers hold in their padding before a cover writes it.
const PADDING_BYTE: u8 = 0xEE;

pub fn size(width: u32, height: u32) -> FrameSize {
    FrameSize::new(width, height).unwrap()
}

pub fn at(millis: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_millis(millis))
}

pub fn settings(style: CoverStyle) -> RenderSettings {
    RenderSettings {
        style,
        colour: COLOUR,
        mosaic: MosaicSize::Medium,
        emoji: EmojiChoice::default(),
        keep_covered: false,
        mask_hold: false,
        background: garim_render::BackgroundEffect::None,
        picture: None,
        mask_kind: garim_render::MaskKind::Dental,
    }
}

/// `settings(style)` with the frame kept for 마지막 장면에서 멈추기.
pub fn keeping(style: CoverStyle) -> RenderSettings {
    RenderSettings {
        keep_covered: true,
        ..settings(style)
    }
}

pub fn mosaic(size: MosaicSize) -> RenderSettings {
    RenderSettings {
        mosaic: size,
        ..settings(CoverStyle::Mosaic)
    }
}

pub fn cover(size: FrameSize, settings: RenderSettings) -> FrameCover {
    cover_with(size, settings, artwork())
}

pub fn cover_with(size: FrameSize, settings: RenderSettings, artwork: CoverArtwork) -> FrameCover {
    FrameCover::new(size, settings, artwork).unwrap()
}

/// A picture `side` pixels a side, each pixel straight-alpha RGBA from
/// `pixel(x, y)`.
pub fn picture(side: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Arc<Artwork> {
    let rgba = (0..side)
        .flat_map(|y| (0..side).map(move |x| (x, y)))
        .flat_map(|(x, y)| pixel(x, y))
        .collect();
    Arc::new(Artwork::new(side, rgba).unwrap())
}

/// One straight-alpha RGBA value over a whole picture of 8x8.
pub fn solid(rgba: [u8; 4]) -> Arc<Artwork> {
    picture(8, |_, _| rgba)
}

/// The synthetic emoji: 16x16, red below the diagonal and blue above it,
/// with a transparent 4x4 top-left corner, so a mirrored, flipped or
/// unrotated drawing differs.
pub fn two_colour() -> Arc<Artwork> {
    picture(16, |x, y| match (x, y) {
        (0..4, 0..4) => [0, 0, 0, 0],
        _ if x < y => [0xD0, 0x20, 0x20, 0xFF],
        _ => [0x20, 0x40, 0xD0, 0xFF],
    })
}

/// The synthetic mask: 16x16 greys from dark at the left to light at the
/// right, darker toward the bottom, with a transparent 4x4 top-left corner.
pub fn grey_ramp() -> Arc<Artwork> {
    picture(16, |x, y| match (x, y) {
        (0..4, 0..4) => [0, 0, 0, 0],
        _ => {
            let grey = (16 * x + 15).saturating_sub(4 * y) as u8;
            [grey, grey, grey, 0xFF]
        }
    })
}

/// The synthetic artwork of every test: the grey ramp as the mask, the
/// two-colour picture as every emoji.
pub fn artwork() -> CoverArtwork {
    let emoji = two_colour();
    CoverArtwork {
        mask: grey_ramp(),
        emoji: std::array::from_fn(|_| Arc::clone(&emoji)),
        own: None,
        whole_frame: None,
    }
}

/// 이모지 with the user's own picture chosen.
pub fn own_choice() -> RenderSettings {
    RenderSettings {
        emoji: EmojiChoice::Own(OwnPick::STORED),
        ..settings(CoverStyle::Emoji)
    }
}

/// The synthetic own picture: 24x24, yellow left of the middle and purple
/// right of it, with a transparent 6x6 bottom-right corner, so it differs
/// from `two_colour()` and a mirrored or flipped drawing shows.
pub fn own_picture() -> Arc<Artwork> {
    picture(24, |x, y| match (x, y) {
        (18.., 18..) => [0, 0, 0, 0],
        _ if x < 12 => [0xF0, 0xD0, 0x10, 0xFF],
        _ => [0x70, 0x10, 0xA0, 0xFF],
    })
}

/// The test artwork holding `own` as the user's picture.
pub fn artwork_with_own(own: Option<Arc<Artwork>>) -> CoverArtwork {
    CoverArtwork { own, ..artwork() }
}

/// Fully transparent artwork, so 마스크 shows its fill alone and 이모지 the
/// picture under it.
pub fn clear_artwork() -> CoverArtwork {
    artwork_of(solid([0; 4]))
}

/// `picture` as the mask and as every emoji.
pub fn artwork_of(picture: Arc<Artwork>) -> CoverArtwork {
    CoverArtwork {
        mask: Arc::clone(&picture),
        emoji: std::array::from_fn(|_| Arc::clone(&picture)),
        own: None,
        whole_frame: None,
    }
}

/// A whole-frame picture `width` by `height`, each pixel BGRA from
/// `pixel(x, y)`.
pub fn cover_picture(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> CoverPicture {
    let bgra: Vec<u8> = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .flat_map(|(x, y)| pixel(x, y))
        .collect();
    CoverPicture::new(width, height, bgra.into()).unwrap()
}

/// The test artwork with `picture` fitted to `size` as the whole-frame
/// picture.
pub fn artwork_with_picture(picture: &CoverPicture, size: FrameSize) -> CoverArtwork {
    CoverArtwork {
        whole_frame: Some(FittedPicture::fit(picture, size).unwrap()),
        ..artwork()
    }
}

pub fn rect(x: i32, y: i32, width: u32, height: u32) -> PixelRect {
    PixelRect {
        x,
        y,
        width,
        height,
    }
}

pub fn region(rect: PixelRect) -> CoverRegion {
    CoverRegion::new(rect, None, None).unwrap()
}

/// A buffer with padded rows, every pixel from `pixel(x, y)`, padding bytes
/// set to a value no cover writes there.
pub fn filled(size: FrameSize, pixel: impl Fn(u32, u32) -> [u8; 4]) -> FrameBuffer {
    let stride = 4 * size.width() as usize + PADDING;
    let mut buffer = FrameBuffer::with_strides(PixelFormat::Bgra8, size, stride).unwrap();
    let mut view = buffer.frame_mut();
    view.plane_mut().0.fill(PADDING_BYTE);
    for y in 0..size.height() {
        let row = view.row_mut(y).unwrap();
        for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *px = pixel(x as u32, y);
        }
    }
    buffer
}

pub fn uniform(size: FrameSize, pixel: [u8; 4]) -> FrameBuffer {
    filled(size, |_, _| pixel)
}

/// A deterministic hash of a pixel position and channel, in 0..=255.
fn noise(x: u32, y: u32, channel: u32) -> u8 {
    let mut h = x.wrapping_mul(0x9E37_79B1)
        ^ y.wrapping_mul(0x85EB_CA77)
        ^ channel.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h >> 24) as u8
}

/// The "pattern": a per-pixel gradient xor a fixed pseudo-random sequence,
/// so every pixel differs from its neighbours. Alpha is 0x80, so a cover
/// that copies alpha instead of writing 0xFF shows.
pub fn pattern(size: FrameSize) -> FrameBuffer {
    filled(size, |x, y| {
        let channel = |c: u32| (x + 2 * y + 40 * c) as u8 ^ noise(x, y, c);
        [channel(0), channel(1), channel(2), 0x80]
    })
}

pub fn frame(buffer: &FrameBuffer) -> Frame<'_> {
    buffer.frame(fixed_generation(1), 0, at(0))
}

pub fn plan(input: &FrameBuffer, policy: PolicyOutput, regions: &[PixelRect]) -> CoverPlan {
    let regions: Vec<CoverRegion> = regions.iter().copied().map(region).collect();
    fake_plan(frame(input).stamp(), policy, &regions)
}

/// What `cover` draws for `input` under `policy` and `regions`, into a
/// padded output buffer of `out_size`.
pub fn try_draw_into(
    cover: &mut FrameCover,
    input: &FrameBuffer,
    out_size: FrameSize,
    policy: PolicyOutput,
    regions: &[PixelRect],
) -> Result<FrameBuffer, StageError> {
    let plan = plan(input, policy, regions);
    let mut out = filled(out_size, |_, _| [0xEE; 4]);
    run_cover(cover, frame(input), &plan, out.frame_mut())?;
    Ok(out)
}

pub fn draw(
    cover: &mut FrameCover,
    input: &FrameBuffer,
    policy: PolicyOutput,
    regions: &[PixelRect],
) -> FrameBuffer {
    try_draw_into(cover, input, input.size(), policy, regions).unwrap()
}

/// `draw` with a cover made for the input's size.
pub fn draw_with(
    settings: RenderSettings,
    input: &FrameBuffer,
    policy: PolicyOutput,
    regions: &[PixelRect],
) -> FrameBuffer {
    draw(&mut cover(input.size(), settings), input, policy, regions)
}

pub fn pixel(buffer: &FrameBuffer, x: u32, y: u32) -> [u8; 4] {
    let row = frame(buffer).row(y).unwrap();
    let start = 4 * x as usize;
    row[start..start + 4].try_into().unwrap()
}

/// The camera pixel as a copy writes it: its colour, alpha opaque.
pub fn opaque(pixel: [u8; 4]) -> [u8; 4] {
    [pixel[0], pixel[1], pixel[2], 0xFF]
}

/// Every (x, y) of `rect`.
pub fn positions(rect: PixelRect) -> impl Iterator<Item = (u32, u32)> {
    let (x0, y0) = (rect.x as u32, rect.y as u32);
    (y0..y0 + rect.height).flat_map(move |y| (x0..x0 + rect.width).map(move |x| (x, y)))
}

pub fn whole(buffer: &FrameBuffer) -> PixelRect {
    rect(0, 0, buffer.size().width(), buffer.size().height())
}

pub fn assert_all(buffer: &FrameBuffer, area: PixelRect, expected: [u8; 4]) {
    for (x, y) in positions(area) {
        assert_eq!(pixel(buffer, x, y), expected, "pixel ({x}, {y})");
    }
}

/// The camera picture, alpha opaque, at every pixel of `area`.
pub fn assert_camera(out: &FrameBuffer, camera: &FrameBuffer, area: PixelRect) {
    for (x, y) in positions(area) {
        let expected = opaque(pixel(camera, x, y));
        assert_eq!(pixel(out, x, y), expected, "pixel ({x}, {y})");
    }
}

/// Per channel, the largest minus the smallest value over `area`.
pub fn channel_range(buffer: &FrameBuffer, area: PixelRect) -> [u8; 3] {
    let mut low = [u8::MAX; 3];
    let mut high = [0_u8; 3];
    for (x, y) in positions(area) {
        let px = pixel(buffer, x, y);
        for c in 0..3 {
            low[c] = low[c].min(px[c]);
            high[c] = high[c].max(px[c]);
        }
    }
    [0, 1, 2].map(|c| high[c] - low[c])
}

/// The per-channel mean of `area`, rounded to nearest, as the mosaic takes
/// it.
pub fn mean(buffer: &FrameBuffer, area: PixelRect) -> [u8; 4] {
    let mut sums = [0_u64; 3];
    for (x, y) in positions(area) {
        let px = pixel(buffer, x, y);
        for c in 0..3 {
            sums[c] += u64::from(px[c]);
        }
    }
    let count = u64::from(area.width) * u64::from(area.height);
    let channel = |c: usize| ((sums[c] + count / 2) / count) as u8;
    [channel(0), channel(1), channel(2), 0xFF]
}

/// The whole-frame and per-face policies, every face-lost setting and
/// covering switched off included.
pub fn every_policy() -> [PolicyOutput; 8] {
    use garim_core::FaceLostSetting::{Freeze, ShowAsIs, StrongBlur, WholeFrameCover};
    [
        PolicyOutput::Covered,
        PolicyOutput::Holding,
        PolicyOutput::FaceNotFound(StrongBlur),
        PolicyOutput::FaceNotFound(WholeFrameCover),
        PolicyOutput::FaceNotFound(ShowAsIs),
        PolicyOutput::FaceNotFound(Freeze),
        PolicyOutput::NoPerson,
        PolicyOutput::NotCovering,
    ]
}

pub const EVERY_STYLE: [CoverStyle; 3] = [CoverStyle::Mosaic, CoverStyle::Mask, CoverStyle::Emoji];
