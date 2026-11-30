// SPDX-License-Identifier: GPL-3.0-or-later
//! Frames, plans and pixel access shared by the cover tests.

use std::time::Duration;

use garim_core::test_support::{fake_plan, fixed_generation, run_cover};
use garim_core::{
    CaptureTime, CoverPlan, CoverRegion, CoverStyle, Frame, FrameBuffer, FrameSize, PixelFormat,
    PixelRect, PolicyOutput, StageError,
};
use garim_render::{Bgr, FrameCover, MosaicSize, RenderSettings};

/// The cover colour of every test; no test picture uses it.
pub const COLOUR: Bgr = Bgr {
    blue: 0x21,
    green: 0x43,
    red: 0x65,
};
pub const COLOUR_PIXEL: [u8; 4] = [0x21, 0x43, 0x65, 0xFF];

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
    }
}

pub fn mosaic(size: MosaicSize) -> RenderSettings {
    RenderSettings {
        mosaic: size,
        ..settings(CoverStyle::Mosaic)
    }
}

pub fn cover(size: FrameSize, settings: RenderSettings) -> FrameCover {
    FrameCover::new(size, settings).unwrap()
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

/// The whole-frame and per-face policies, every face-lost setting included.
pub fn every_policy() -> [PolicyOutput; 7] {
    use garim_core::FaceLostSetting::{ShowAsIs, StrongBlur, WholeFrameCover};
    use garim_core::WholeFrameFill::{Image, Solid};
    [
        PolicyOutput::Covered,
        PolicyOutput::Holding,
        PolicyOutput::FaceNotFound(StrongBlur),
        PolicyOutput::FaceNotFound(WholeFrameCover(Solid)),
        PolicyOutput::FaceNotFound(WholeFrameCover(Image)),
        PolicyOutput::FaceNotFound(ShowAsIs),
        PolicyOutput::NoPerson,
    ]
}

pub const EVERY_STYLE: [CoverStyle; 4] = [
    CoverStyle::WholeFace,
    CoverStyle::Mosaic,
    CoverStyle::Mask,
    CoverStyle::Emoji,
];
