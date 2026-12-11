// SPDX-License-Identifier: GPL-3.0-or-later
//! The bundled pictures of 마스크 and 이모지 (`assets/covers/`, ADR-0015)
//! and the whole-frame cover's background picture (issue #50), built into
//! the binary and decoded once, and the cover factory that shares them with
//! every cover it builds.
//!
//! A mask or emoji picture that does not decode is a fault of the build,
//! which retrying cannot fix: it is `Fatal`, and every cover build then
//! fails with it, so the loop sends the neutral frame (ADR-0004), never a
//! plain fill that the user did not choose. The background picture is
//! different: the whole-frame cover has an honest fallback, the solid
//! fill, which sends no camera pixel either. So a background that does not
//! decode leaves no picture, and `UserSettings::pipeline` then asks for
//! the solid fill, so what is reported is what is drawn.

use std::sync::Arc;

use garim_core::{CoverStyle, FrameSize, Recovery, Stage, StageError};
use garim_render::{
    Artwork, CoverArtwork, CoverPicture, EmojiChoice, FittedPicture, FrameCover, MaskShape,
    RenderSettings,
};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

/// What [`load`] returns for a picture that does not decode.
const LOAD_FAILED: StageError = StageError {
    stage: Stage::Render,
    recovery: Recovery::Fatal,
};

/// A bundled PNG and the fixed name logs call it by.
struct Png {
    name: &'static str,
    bytes: &'static [u8],
}

const MASK: Png = Png {
    name: "mask",
    bytes: include_bytes!("../../../assets/covers/mask/mask.png"),
};

/// The first default of 배경 이미지 (CC0, `assets/backgrounds/photos/SOURCES.md`):
/// the whole-frame cover's picture until the user can choose one.
const FIRST_DEFAULT_BACKGROUND: &[u8] =
    include_bytes!("../../../assets/backgrounds/photos/living-room.jpg");

/// In the order of `garim_render::EmojiChoice`.
const EMOJI: [Png; 6] = [
    Png {
        name: "emoji_u1f600",
        bytes: include_bytes!("../../../assets/covers/emoji/emoji_u1f600.png"),
    },
    Png {
        name: "emoji_u1f602",
        bytes: include_bytes!("../../../assets/covers/emoji/emoji_u1f602.png"),
    },
    Png {
        name: "emoji_u1f60e",
        bytes: include_bytes!("../../../assets/covers/emoji/emoji_u1f60e.png"),
    },
    Png {
        name: "emoji_u1f431",
        bytes: include_bytes!("../../../assets/covers/emoji/emoji_u1f431.png"),
    },
    Png {
        name: "emoji_u1f436",
        bytes: include_bytes!("../../../assets/covers/emoji/emoji_u1f436.png"),
    },
    Png {
        name: "emoji_u1f43c",
        bytes: include_bytes!("../../../assets/covers/emoji/emoji_u1f43c.png"),
    },
];

/// The bundled PNG of `choice`: the file the cover draws, so the window's
/// emoji tiles show the same pictures. The match is exhaustive, so a new
/// choice does not compile until it has a picture.
pub(crate) fn emoji_png(choice: EmojiChoice) -> &'static [u8] {
    let index = match choice {
        EmojiChoice::Grinning => 0,
        EmojiChoice::Joy => 1,
        EmojiChoice::Sunglasses => 2,
        EmojiChoice::Cat => 3,
        EmojiChoice::Dog => 4,
        EmojiChoice::Panda => 5,
    };
    EMOJI[index].bytes
}

/// What [`load`] decodes: the cover pictures, and the whole-frame cover's
/// background at its own size, fitted to a frame size by
/// [`cover_factory`].
#[derive(Clone, Debug)]
pub struct BundledArtwork {
    /// The mask and emoji, with no whole-frame picture (it is fitted per
    /// frame size).
    pub covers: CoverArtwork,
    /// `None` when the background did not decode: the whole-frame cover
    /// then draws, and asks for, the solid fill.
    pub background: Option<Arc<CoverPicture>>,
}

impl BundledArtwork {
    /// Whether a cover built from this artwork can draw the background
    /// picture: the value to hand `UserSettings::pipeline`.
    pub fn has_background(&self) -> bool {
        self.background.is_some()
    }
}

/// Decodes the bundled mask, six emoji and background. Call it once per
/// process and hand the result to [`cover_factory`]. Decoding the mask and
/// emoji allocates about 7 MB and took 5 to 6 ms in a release build on an
/// Apple M-series laptop (2026-12-01); an unoptimised build took about
/// 0.4 s. The background (1920x1080) adds 8.3 MB, held for the process,
/// and took 24 ms to decode in a release build on an Apple M-series laptop
/// (2026-12-02).
///
/// Fails with stage `Render`, `Fatal`, when a mask or emoji picture does
/// not decode or is not a square [`Artwork::new`] accepts, after logging
/// which one by its file name. A background that does not decode is not
/// an error: it logs a warning and leaves [`BundledArtwork::background`]
/// `None`.
pub fn load() -> Result<BundledArtwork, StageError> {
    Ok(BundledArtwork {
        covers: load_from(&MASK, &EMOJI)?,
        background: decode_background(FIRST_DEFAULT_BACKGROUND).map(Arc::new),
    })
}

/// `jpeg` decoded to BGRA, or `None` after one warning that says so. The
/// bytes are compiled in, so a failure is a build fault the tests catch;
/// the decoder's text is not logged.
fn decode_background(jpeg: &[u8]) -> Option<CoverPicture> {
    // Strict: a file cut short fails instead of decoding grey rows.
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::BGRA)
        .set_strict_mode(true);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
    let bgra = decoder
        .decode()
        .inspect_err(|_| tracing::warn!("the first default background picture does not decode"))
        .ok()?;
    let (width, height) = decoder.dimensions()?;
    let picture = CoverPicture::new(
        u32::try_from(width).ok()?,
        u32::try_from(height).ok()?,
        bgra.into(),
    );
    if picture.is_none() {
        tracing::warn!("the background picture decodes to an unusable size");
    }
    picture
}

fn load_from(mask: &Png, emoji: &[Png; 6]) -> Result<CoverArtwork, StageError> {
    let [a, b, c, d, e, f] = emoji;
    Ok(CoverArtwork {
        mask: decode(mask)?,
        emoji: [
            decode(a)?,
            decode(b)?,
            decode(c)?,
            decode(d)?,
            decode(e)?,
            decode(f)?,
        ],
        whole_frame: None,
    })
}

fn decode(png: &Png) -> Result<Arc<Artwork>, StageError> {
    let icon = eframe::icon_data::from_png_bytes(png.bytes).map_err(|_| {
        // The bundled name only: the decoder's text is another library's.
        tracing::error!(
            picture = png.name,
            "a bundled cover picture does not decode"
        );
        LOAD_FAILED
    })?;
    let artwork = (icon.width == icon.height)
        .then(|| Artwork::new(icon.width, icon.rgba))
        .flatten();
    artwork.map(Arc::new).ok_or_else(|| {
        tracing::error!(
            picture = png.name,
            width = icon.width,
            height = icon.height,
            "a bundled cover picture is not a square the renderer accepts"
        );
        LOAD_FAILED
    })
}

/// The `make_cover` for `garim_app::pipeline::Pipeline::start`: builds a
/// [`FrameCover`] of `size` with the render settings it is given, sharing
/// `artwork`'s pictures (no decode and no copy per build). The background
/// is fitted to `size` once, here, off the frame path; every cover shares
/// the fitted pixels. The fit is paid at every loop start (the source
/// calls this on the keeper's thread), whatever the face-lost setting:
/// 1920x1080 to 1280x720 took 5.4 ms in `garim-render`'s bench
/// `cover/fit_1080p_picture_to_720p` (one run on a loaded Apple M-series
/// laptop, 2026-12-02) and allocates 3.7 MB.
///
/// A cover built while the hold's switch is on (`mask_hold` under the
/// health-mask style, the condition under which the landmark stage runs)
/// gets the dental mask's shape, whose slots and strip it allocates at
/// build (about 2.25 MB at 1280x720), never per frame; any other cover gets
/// none, so the other styles pay nothing for it. The loop builds a
/// new cover whenever the render settings change, so turning the hold on
/// builds one with the shape. Should the compiled shape fail its own checks
/// (`MaskShape::dental` is `None`), every `Mask` region is blurred and
/// reported; the gate, built from the same statics, then refuses every
/// face anyway.
///
/// When `artwork` is an error (what [`load`] returned), or the fit fails
/// (only for a size whose byte count overflows), every build fails with
/// that error, so the loop sends the neutral frame. Otherwise a build
/// fails only as [`FrameCover::new`] and [`FrameCover::with_mask`] do
/// (the latter, `Fatal`, only when the mask's buffers' size overflows).
pub fn cover_factory(
    artwork: Result<BundledArtwork, StageError>,
    size: FrameSize,
) -> impl FnMut(RenderSettings) -> Result<FrameCover, StageError> + Send + 'static {
    let covers = artwork.and_then(|artwork| {
        let whole_frame = artwork
            .background
            .map(|picture| FittedPicture::fit(&picture, size))
            .transpose()?;
        Ok(CoverArtwork {
            whole_frame,
            ..artwork.covers
        })
    });
    move |render| {
        let shape = if render.mask_hold && render.style == CoverStyle::Mask {
            MaskShape::dental()
        } else {
            None
        };
        FrameCover::new(size, render, covers.clone()?)?.with_mask(shape)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use garim_core::test_support::{fake_plan, fixed_generation, run_cover};
    use garim_core::{
        CaptureTime, CoverStyle, FaceLostSetting, FrameBuffer, PixelFormat, PixelRect,
        PolicyOutput, WholeFrameFill,
    };
    use garim_render::{BackgroundEffect, Bgr, EmojiChoice, MosaicSize};

    use super::*;

    fn pictures() -> impl Iterator<Item = &'static Png> {
        std::iter::once(&MASK).chain(&EMOJI)
    }

    #[test]
    fn every_bundled_picture_decodes_to_512_square() {
        for png in pictures() {
            let icon = eframe::icon_data::from_png_bytes(png.bytes).unwrap();
            assert_eq!((icon.width, icon.height), (512, 512), "{}", png.name);
        }
        assert!(load().is_ok());
    }

    /// `garim-render` keeps a mask's shading only when every pixel's red,
    /// green and blue are equal (`Artwork`'s doc); otherwise it draws the
    /// silhouette in one flat colour. So the decoded mask is checked to be
    /// grey, and to hold more than one grey where it is opaque.
    #[test]
    fn the_bundled_mask_is_grey_and_keeps_its_shading() {
        let icon = eframe::icon_data::from_png_bytes(MASK.bytes).unwrap();
        let pixels = icon.rgba.as_chunks::<4>().0;
        assert!(pixels.iter().all(|&[r, g, b, _]| r == g && g == b));
        let greys: BTreeSet<u8> = pixels
            .iter()
            .filter(|&&[.., a]| a == 0xFF)
            .map(|&[g, ..]| g)
            .collect();
        assert!(greys.len() >= 3, "{greys:?}");
    }

    #[test]
    fn a_picture_that_does_not_decode_is_fatal() {
        let truncated = Png {
            name: "truncated",
            bytes: &EMOJI[3].bytes[..EMOJI[3].bytes.len() / 2],
        };
        let empty = Png {
            name: "empty",
            bytes: &[],
        };
        let [a, b, c, _, e, f] = EMOJI;
        let emoji = [a, b, c, truncated, e, f];
        assert_eq!(load_from(&MASK, &emoji).err(), Some(LOAD_FAILED));
        assert_eq!(load_from(&empty, &EMOJI).err(), Some(LOAD_FAILED));
    }

    #[test]
    fn a_failed_load_fails_every_build_fatally() {
        let size = FrameSize::new(64, 36).unwrap();
        let mut make = cover_factory(Err(LOAD_FAILED), size);
        for style in [CoverStyle::WholeFace, CoverStyle::Mask, CoverStyle::Emoji] {
            assert_eq!(make(render(style)).err(), Some(LOAD_FAILED));
        }
    }

    /// Each build holds clones of the one decode's `Arc`s, so a settings
    /// change decodes nothing and copies no picture.
    #[test]
    fn covers_share_the_one_decode() {
        let artwork = load().unwrap();
        let mask = Arc::clone(&artwork.covers.mask);
        let before = Arc::strong_count(&mask);
        let mut make = cover_factory(Ok(artwork), FrameSize::new(64, 36).unwrap());
        let _first = make(render(CoverStyle::Mask)).unwrap();
        let _second = make(render(CoverStyle::Emoji)).unwrap();
        assert_eq!(Arc::strong_count(&mask), before + 2);
    }

    #[test]
    fn the_bundled_background_decodes() {
        let picture = decode_background(FIRST_DEFAULT_BACKGROUND).unwrap();
        // `CoverPicture` shows its size only through `Debug`.
        assert_eq!(
            format!("{picture:?}"),
            "CoverPicture { width: 1920, height: 1080, .. }"
        );
        assert!(load().unwrap().has_background());
    }

    #[test]
    fn a_picture_that_does_not_decode_means_no_picture() {
        let cut = &FIRST_DEFAULT_BACKGROUND[..FIRST_DEFAULT_BACKGROUND.len() / 2];
        for bytes in [&b""[..], b"not a jpeg", cut] {
            assert!(decode_background(bytes).is_none());
        }
    }

    /// A one-colour picture fits to that colour at every size; a picture
    /// fitted to another size than the cover's is not drawn (the solid
    /// fill is), so this fails unless the factory fits at its own size.
    #[test]
    fn the_factory_fits_every_size_it_is_given() {
        let picture = CoverPicture::new(3, 2, [0x0A, 0x0B, 0x0C, 0xFF].repeat(6).into());
        let artwork = BundledArtwork {
            background: picture.map(Arc::new),
            ..load().unwrap()
        };
        for (width, height) in [(64, 36), (128, 72), (1280, 720), (7, 5)] {
            let size = FrameSize::new(width, height).unwrap();
            let mut make = cover_factory(Ok(artwork.clone()), size);
            let mut cover = make(render(CoverStyle::WholeFace)).unwrap();
            let out = whole_frame_cover(&mut cover, size);
            assert!(
                out.as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| *p == [0x0A, 0x0B, 0x0C, 0xFF]),
                "{width}x{height}"
            );
        }
    }

    /// The frame `cover` draws when no face is found under the image fill.
    fn whole_frame_cover(cover: &mut FrameCover, size: FrameSize) -> Vec<u8> {
        let input = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        let frame = input.frame(
            fixed_generation(1),
            0,
            CaptureTime::from_duration(std::time::Duration::ZERO),
        );
        let policy =
            PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover(WholeFrameFill::Image));
        let plan = fake_plan(frame.stamp(), policy, &[]);
        let mut out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        run_cover(cover, frame, &plan, out.frame_mut()).unwrap();
        out.frame_mut().plane_mut().0.to_vec()
    }

    /// The camera colour of [`drawn_with_a_pose`]: neither the cover's fill
    /// nor a grey of the mask artwork.
    const CAMERA: [u8; 4] = [0x01, 0xFE, 0x01, 0xFF];

    /// What `cover` (of 128x72) draws for a camera picture of [`CAMERA`]
    /// under a `Covered` plan with one `Mask(First)` region over a frontal
    /// generated face and the pose fitted to its points: the sealed frame's
    /// policy, the cover's report that it blurred the mask, the output
    /// pixels and the region.
    fn drawn_with_a_pose(cover: &mut FrameCover) -> (PolicyOutput, bool, Vec<[u8; 4]>, PixelRect) {
        use garim_core::test_support::{region_drawn, set_mask_pose};
        use garim_core::{OutputLoan, RegionDraw, Slot, compose};
        let size = FrameSize::new(128, 72).unwrap();
        let spec = garim_vision::hooks::FaceSpec {
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            centre: [64.0, 36.0],
            eye_distance: 20.0,
        };
        let (points, track) = garim_vision::hooks::plausible_face(spec, size).unwrap();
        let pose = garim_vision::face_pose(&points, size).unwrap();
        let mut camera = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        for pixel in camera.frame_mut().plane_mut().0.as_chunks_mut::<4>().0 {
            *pixel = CAMERA;
        }
        let time = CaptureTime::from_duration(std::time::Duration::ZERO);
        let frame = camera.frame(fixed_generation(1), 0, time);
        let draw = RegionDraw::Mask(Slot::First);
        let region = region_drawn(track.rect(), Some(track.id()), None, draw).unwrap();
        let mut plan = fake_plan(frame.stamp(), PolicyOutput::Covered, &[region]);
        set_mask_pose(&mut plan, Slot::First, pose);
        let mut out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        let mut view = out.frame_mut();
        let config = garim_core::PolicyConfig::default();
        let sealed = compose(
            frame,
            &plan,
            &config,
            cover,
            OutputLoan::new(view.reborrow()),
        );
        let (policy, blurred) = (sealed.policy(), sealed.blurred_instead_of_mask());
        let pixels = view.plane_mut().0.as_chunks::<4>().0.to_vec();
        (policy, blurred, pixels, track.rect())
    }

    /// The camera pixels left in `rect` of a 128-wide frame's `pixels`.
    fn camera_pixels_in(pixels: &[[u8; 4]], rect: PixelRect) -> usize {
        let (x0, y0) = (rect.x as usize, rect.y as usize);
        (y0..y0 + rect.height as usize)
            .flat_map(|y| (x0..x0 + rect.width as usize).map(move |x| y * 128 + x))
            .filter(|&i| pixels[i] == CAMERA)
            .count()
    }

    /// With the hold on under the health-mask style the factory's cover
    /// draws the mask: the face is not blurred (no report) and the eyes
    /// stay visible, so some camera pixels remain in the face's box.
    #[test]
    fn cover_factory_builds_a_cover_that_draws_masks() {
        let size = FrameSize::new(128, 72).unwrap();
        let mut make = cover_factory(load(), size);
        let mut cover = make(RenderSettings {
            mask_hold: true,
            ..render(CoverStyle::Mask)
        })
        .unwrap();
        let (policy, blurred, pixels, rect) = drawn_with_a_pose(&mut cover);
        assert_eq!(policy, PolicyOutput::Covered);
        assert!(!blurred, "the mask was blurred: the cover has no shape");
        assert!(
            camera_pixels_in(&pixels, rect) > 0,
            "premise: a mask, not a fill"
        );
    }

    /// With the hold off the factory's cover draws a `Mask` region (which
    /// the policy never plans then) as the style's own cover: a fill and
    /// the artwork over the whole region, nothing reported, not neutral.
    #[test]
    fn a_mask_region_under_a_cover_built_with_the_hold_off_is_drawn_as_the_styles_cover() {
        let size = FrameSize::new(128, 72).unwrap();
        let mut make = cover_factory(load(), size);
        let mut cover = make(render(CoverStyle::Mask)).unwrap();
        let (policy, blurred, pixels, rect) = drawn_with_a_pose(&mut cover);
        assert_eq!(policy, PolicyOutput::Covered);
        assert!(!blurred);
        assert_eq!(
            camera_pixels_in(&pixels, rect),
            0,
            "the region is not covered"
        );
    }

    fn render(style: CoverStyle) -> RenderSettings {
        RenderSettings {
            style,
            colour: Bgr {
                blue: 0x20,
                green: 0x40,
                red: 0x60,
            },
            mosaic: MosaicSize::Medium,
            emoji: EmojiChoice::Dog,
            keep_covered: false,
            mask_hold: false,
            background: BackgroundEffect::None,
        }
    }
}
