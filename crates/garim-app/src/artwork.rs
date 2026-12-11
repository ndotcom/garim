// SPDX-License-Identifier: GPL-3.0-or-later
//! The bundled pictures of 마스크 and 이모지 (`assets/covers/`, ADR-0015)
//! and the ten background pictures (issue #50; four photos and six drawn
//! scenes, `assets/backgrounds/`), built into the binary, and the cover
//! factory that shares them with every cover it builds. The covers and one
//! background, the one [`load_with`] is given, are decoded once.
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

/// A bundled background picture: the defaults of 배경 이미지, drawn by the
/// 이미지 background and the face-lost cover's 이미지 fill. The first is the
/// one used until another is chosen. The photos are CC0
/// (`assets/backgrounds/photos/SOURCES.md`); the drawn scenes are Garim's
/// own (`assets/backgrounds/README.md`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackgroundPicture {
    /// 거실, the photo `living-room.jpg`; the first default.
    #[default]
    LivingRoom,
    /// 라운지, the photo `lounge.jpg`.
    Lounge,
    /// 바다, the photo `sea.jpg`.
    Sea,
    /// 호수, the photo `lake.jpg`.
    Lake,
    /// 거실, the drawn scene `living.png`.
    Living,
    /// 서재, the drawn scene `study.png`.
    Study,
    /// 카페, the drawn scene `cafe.png`.
    Cafe,
    /// 언덕, the drawn scene `hills.png`.
    Hills,
    /// 하늘, the drawn scene `sky.png`.
    Sky,
    /// 스튜디오, the drawn scene `studio.png`.
    Studio,
}

impl BackgroundPicture {
    /// Every bundled picture, the first default first.
    pub const ALL: [BackgroundPicture; 10] = [
        BackgroundPicture::LivingRoom,
        BackgroundPicture::Lounge,
        BackgroundPicture::Sea,
        BackgroundPicture::Lake,
        BackgroundPicture::Living,
        BackgroundPicture::Study,
        BackgroundPicture::Cafe,
        BackgroundPicture::Hills,
        BackgroundPicture::Sky,
        BackgroundPicture::Studio,
    ];

    /// The stable name the settings file and the logs use: the file's stem.
    pub const fn name(self) -> &'static str {
        match self {
            BackgroundPicture::LivingRoom => "living-room",
            BackgroundPicture::Lounge => "lounge",
            BackgroundPicture::Sea => "sea",
            BackgroundPicture::Lake => "lake",
            BackgroundPicture::Living => "living",
            BackgroundPicture::Study => "study",
            BackgroundPicture::Cafe => "cafe",
            BackgroundPicture::Hills => "hills",
            BackgroundPicture::Sky => "sky",
            BackgroundPicture::Studio => "studio",
        }
    }
}

/// A background picture's compiled-in bytes, by their format.
enum Encoded {
    Jpeg(&'static [u8]),
    Png(&'static [u8]),
}

/// The bytes of `picture`. Exhaustive, so a new picture does not compile
/// until it has a file.
fn encoded(picture: BackgroundPicture) -> Encoded {
    use Encoded::{Jpeg, Png};
    match picture {
        BackgroundPicture::LivingRoom => Jpeg(include_bytes!(
            "../../../assets/backgrounds/photos/living-room.jpg"
        )),
        BackgroundPicture::Lounge => Jpeg(include_bytes!(
            "../../../assets/backgrounds/photos/lounge.jpg"
        )),
        BackgroundPicture::Sea => {
            Jpeg(include_bytes!("../../../assets/backgrounds/photos/sea.jpg"))
        }
        BackgroundPicture::Lake => Jpeg(include_bytes!(
            "../../../assets/backgrounds/photos/lake.jpg"
        )),
        BackgroundPicture::Living => Png(include_bytes!("../../../assets/backgrounds/living.png")),
        BackgroundPicture::Study => Png(include_bytes!("../../../assets/backgrounds/study.png")),
        BackgroundPicture::Cafe => Png(include_bytes!("../../../assets/backgrounds/cafe.png")),
        BackgroundPicture::Hills => Png(include_bytes!("../../../assets/backgrounds/hills.png")),
        BackgroundPicture::Sky => Png(include_bytes!("../../../assets/backgrounds/sky.png")),
        BackgroundPicture::Studio => Png(include_bytes!("../../../assets/backgrounds/studio.png")),
    }
}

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

/// [`load_with`] the first default, [`BackgroundPicture::LivingRoom`].
pub fn load() -> Result<BundledArtwork, StageError> {
    load_with(BackgroundPicture::default())
}

/// Decodes the bundled mask, six emoji and `picture`, the background (one
/// of the ten compiled in; the others are not decoded). Call it once per
/// process and hand the result to [`cover_factory`]. Decoding the mask and
/// emoji allocates about 7 MB and took 5 to 6 ms in a release build on an
/// Apple M-series laptop (2026-12-01); an unoptimised build took about
/// 0.4 s. A photo (1920x1080) adds 8.3 MB, a drawn scene (1280x720)
/// 3.7 MB, held for the process. The whole call, covers included, took 21
/// to 27 ms with a photo and 6 ms with the drawn scene `studio` in a release
/// build on an Apple M1 (2026-12-12, one run each).
///
/// Fails with stage `Render`, `Fatal`, when a mask or emoji picture does
/// not decode or is not a square [`Artwork::new`] accepts, after logging
/// which one by its file name. A background that does not decode is not
/// an error: it logs a warning naming the picture and leaves
/// [`BundledArtwork::background`] `None`.
pub fn load_with(picture: BackgroundPicture) -> Result<BundledArtwork, StageError> {
    Ok(BundledArtwork {
        covers: load_from(&MASK, &EMOJI)?,
        background: background(picture).map(Arc::new),
    })
}

/// `picture` decoded into a [`CoverPicture`], or `None` after one warning
/// naming it.
fn background(picture: BackgroundPicture) -> Option<CoverPicture> {
    let name = picture.name();
    let (width, height, pixels) = match encoded(picture) {
        Encoded::Jpeg(bytes) => jpeg_pixels(name, bytes)?,
        Encoded::Png(bytes) => png_pixels(name, bytes)?,
    };
    let decoded = CoverPicture::new(width, height, pixels.into());
    if decoded.is_none() {
        tracing::warn!(
            picture = name,
            "a bundled background picture decodes to an unusable size"
        );
    }
    decoded
}

/// `bytes`, a JPEG, as its width, height and BGRA pixels, or `None` after
/// one warning naming the picture `name`. The bytes are compiled in, so a
/// failure is a build fault the tests catch; the decoder's text is not
/// logged.
fn jpeg_pixels(name: &'static str, bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    // Strict: a file cut short fails instead of decoding grey rows.
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::BGRA)
        .set_strict_mode(true);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    let decoded = decoder.decode().ok().and_then(|bgra| {
        let (width, height) = decoder.dimensions()?;
        Some((
            u32::try_from(width).ok()?,
            u32::try_from(height).ok()?,
            bgra,
        ))
    });
    if decoded.is_none() {
        tracing::warn!(
            picture = name,
            "a bundled background picture does not decode"
        );
    }
    decoded
}

/// `bytes`, a PNG, as its width, height and BGRA pixels, or `None` after
/// one warning naming the picture `name`; the decoder's text is not
/// logged.
fn png_pixels(name: &'static str, bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let Ok(icon) = eframe::icon_data::from_png_bytes(bytes) else {
        tracing::warn!(
            picture = name,
            "a bundled background picture does not decode"
        );
        return None;
    };
    // The decoder gives RGBA; the cover draws BGRA.
    let mut pixels = icon.rgba;
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some((icon.width, icon.height, pixels))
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
        for style in [CoverStyle::Mask, CoverStyle::Mosaic, CoverStyle::Emoji] {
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
    fn every_background_picture_has_a_distinct_stable_name() {
        let names: Vec<&str> = BackgroundPicture::ALL.iter().map(|it| it.name()).collect();
        assert_eq!(
            names,
            [
                "living-room",
                "lounge",
                "sea",
                "lake",
                "living",
                "study",
                "cafe",
                "hills",
                "sky",
                "studio",
            ]
        );
        assert_eq!(BackgroundPicture::ALL[0], BackgroundPicture::default());
        assert_eq!(BackgroundPicture::default(), BackgroundPicture::LivingRoom);
    }

    /// The compiled-in bytes of `picture`, whichever format they are in.
    fn bytes_of(picture: BackgroundPicture) -> &'static [u8] {
        match encoded(picture) {
            Encoded::Jpeg(bytes) | Encoded::Png(bytes) => bytes,
        }
    }

    /// The BGRA pixel at (`x`, `y`) of a `width`-wide picture.
    fn pixel_at(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * width + x) * 4) as usize;
        [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
    }

    /// Each drawn scene's PNG, decoded, holds at one point the fill its SVG
    /// source gives that place, in BGRA order. The expected colours are read
    /// from the `.svg` files under `assets/backgrounds/`, never from the
    /// decoder; a point lies inside one flat shape, away from every edge:
    /// `studio.svg`'s floor `rect y=168` `#ddd6cb`; `hills.svg`'s sky
    /// `rect` `#cfe6f7` above the sun and the hills; `sky.svg`'s sky `rect`
    /// `#bcdcf6` above the clouds; `cafe.svg`'s wall `rect` `#ead9c5`
    /// between the two lamp cords; `living.svg`'s floor `rect y=176`
    /// `#d9cfc3`; `study.svg`'s wall `rect` `#efe8dc` above the books.
    #[test]
    fn every_drawn_scene_decodes_to_its_source_colours() {
        for (picture, (x, y), [red, green, blue]) in [
            (BackgroundPicture::Studio, (640, 700), [0xdd, 0xd6, 0xcb]),
            (BackgroundPicture::Hills, (640, 100), [0xcf, 0xe6, 0xf7]),
            (BackgroundPicture::Sky, (640, 20), [0xbc, 0xdc, 0xf6]),
            (BackgroundPicture::Cafe, (640, 20), [0xea, 0xd9, 0xc5]),
            (BackgroundPicture::Living, (20, 700), [0xd9, 0xcf, 0xc3]),
            (BackgroundPicture::Study, (640, 5), [0xef, 0xe8, 0xdc]),
        ] {
            let name = picture.name();
            let (width, height, pixels) = png_pixels(name, bytes_of(picture)).unwrap();
            assert_eq!((width, height), (1280, 720), "{name}");
            assert_eq!(
                pixel_at(&pixels, width, x, y),
                [blue, green, red, 0xFF],
                "{name}"
            );
        }
    }

    /// The mean blue, green and red of the 9x9 block centred at (`x`, `y`).
    fn block_mean(pixels: &[u8], width: u32, (x, y): (u32, u32)) -> [f64; 3] {
        let mut sum = [0.0; 3];
        for row in y - 4..=y + 4 {
            for column in x - 4..=x + 4 {
                let [b, g, r, _] = pixel_at(pixels, width, column, row);
                sum = [
                    sum[0] + f64::from(b),
                    sum[1] + f64::from(g),
                    sum[2] + f64::from(r),
                ];
            }
        }
        sum.map(|it| it / 81.0)
    }

    /// A photo's two relations: a point and what its block mean
    /// (`[blue, green, red]`) shows there.
    type Relations = [((u32, u32), fn([f64; 3]) -> bool); 2];

    /// Written from looking at each photo, not from decoded values: the
    /// relations show that the right picture decoded with the right channel
    /// order, not exact colours. `living-room`: the blue sofa at the lower
    /// left, the bright window at the upper right. `lounge`: the warm wall
    /// at the upper left and the wooden floor. `sea`: the water at the lower
    /// left and the pale sky. `lake`: the lake's water and the green shore.
    fn photo_relations() -> [(BackgroundPicture, Relations); 4] {
        [
            (
                BackgroundPicture::LivingRoom,
                [
                    ((250, 850), |[b, _, r]| b > r + 40.0),
                    ((1500, 200), |[b, g, r]| b > 160.0 && g > 160.0 && r > 160.0),
                ],
            ),
            (
                BackgroundPicture::Lounge,
                [
                    ((300, 250), |[b, _, r]| r > b + 15.0),
                    ((250, 850), |[b, _, r]| r > b),
                ],
            ),
            (
                BackgroundPicture::Sea,
                [
                    ((200, 950), |[b, _, r]| b > r),
                    ((1000, 150), |[b, g, r]| b > 170.0 && g > 170.0 && r > 170.0),
                ],
            ),
            (
                BackgroundPicture::Lake,
                [
                    ((900, 650), |[b, _, r]| b > r),
                    ((1500, 950), |[b, g, _]| g > b),
                ],
            ),
        ]
    }

    #[test]
    fn every_photo_decodes_to_its_size_and_looks_like_itself() {
        let photos = photo_relations();
        let decoded: Vec<(u32, Vec<u8>)> = photos
            .iter()
            .map(|(picture, _)| {
                let name = picture.name();
                let (width, height, pixels) = jpeg_pixels(name, bytes_of(*picture)).unwrap();
                assert_eq!((width, height), (1920, 1080), "{name}");
                (width, pixels)
            })
            .collect();
        for ((picture, relations), (width, pixels)) in photos.iter().zip(&decoded) {
            for (point, holds) in relations {
                let mean = block_mean(pixels, *width, *point);
                println!("{} {point:?} {mean:.1?}", picture.name());
                assert!(holds(mean), "{} at {point:?}: {mean:?}", picture.name());
            }
        }
        // Two swapped photos fail: on each photo's pixels, every other
        // photo's pair of relations does not hold.
        for (index, (width, pixels)) in decoded.iter().enumerate() {
            for (other, (picture, relations)) in photos.iter().enumerate() {
                if other == index {
                    continue;
                }
                let both = relations
                    .iter()
                    .all(|(point, holds)| holds(block_mean(pixels, *width, *point)));
                assert!(
                    !both,
                    "{}'s relations hold on {}",
                    picture.name(),
                    photos[index].0.name()
                );
            }
        }
    }

    #[test]
    fn junk_bytes_decode_to_no_picture_with_one_warning_naming_it() {
        let cut_jpeg = bytes_of(BackgroundPicture::LivingRoom);
        let cut_jpeg = &cut_jpeg[..cut_jpeg.len() / 2];
        for junk in [&b""[..], b"not a jpeg", cut_jpeg] {
            let (pixels, warnings) = crate::test_log::warnings_during(|| jpeg_pixels("x", junk));
            assert!(pixels.is_none());
            assert_eq!(warnings.len(), 1, "{warnings:?}");
            assert!(warnings[0].contains("picture=\"x\""), "{warnings:?}");
        }
        let cut_png = bytes_of(BackgroundPicture::Studio);
        let cut_png = &cut_png[..cut_png.len() / 2];
        for junk in [&b""[..], b"not a png", cut_png] {
            let (pixels, warnings) = crate::test_log::warnings_during(|| png_pixels("x", junk));
            assert!(pixels.is_none());
            assert_eq!(warnings.len(), 1, "{warnings:?}");
            assert!(warnings[0].contains("picture=\"x\""), "{warnings:?}");
        }
    }

    #[test]
    fn load_is_the_first_default() {
        // `CoverPicture` shows its size only through `Debug`.
        let size = |artwork: BundledArtwork| format!("{:?}", artwork.background.unwrap());
        let photo = "CoverPicture { width: 1920, height: 1080, .. }";
        assert_eq!(size(load().unwrap()), photo);
        assert_eq!(
            size(load_with(BackgroundPicture::default()).unwrap()),
            photo
        );
        assert!(load().unwrap().has_background());
    }

    /// The drawn frame carries the stored picture: `studio.svg`'s floor
    /// `#ddd6cb` at (640, 700), a colour the first default's photo does not
    /// have there.
    #[test]
    fn a_drawn_scene_carries_its_source_colour() {
        let size = FrameSize::new(1280, 720).unwrap();
        let drawn = |artwork| {
            let mut make = cover_factory(artwork, size);
            let mut cover = make(render(CoverStyle::Mosaic)).unwrap();
            let out = whole_frame_cover(&mut cover, size);
            pixel_at(&out, 1280, 640, 700)
        };
        let floor = [0xcb, 0xd6, 0xdd, 0xff];
        assert_eq!(drawn(load_with(BackgroundPicture::Studio)), floor);
        assert_ne!(drawn(load()), floor);
    }

    /// Prints how long [`load_with`] takes for each photo and one scene;
    /// asserts nothing. Run in a release build:
    /// `cargo test --release -p garim-app --lib the_background_decode_times -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn the_background_decode_times() {
        for picture in [
            BackgroundPicture::LivingRoom,
            BackgroundPicture::Lounge,
            BackgroundPicture::Sea,
            BackgroundPicture::Lake,
            BackgroundPicture::Studio,
        ] {
            let start = std::time::Instant::now();
            let artwork = load_with(picture).unwrap();
            let took = start.elapsed();
            assert!(artwork.has_background());
            println!("{}: {took:?}", picture.name());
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
            let mut cover = make(render(CoverStyle::Mosaic)).unwrap();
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
