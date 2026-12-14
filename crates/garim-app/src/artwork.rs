// SPDX-License-Identifier: GPL-3.0-or-later
//! The bundled pictures of 마스크 and 이모지 (`assets/covers/`, ADR-0015)
//! and the nine background pictures (issue #50; three photos and six drawn
//! scenes, `assets/backgrounds/`), built into the binary, and the cover
//! factory that shares them with every cover it builds. The covers and one
//! background, the one [`load_with`] is given, are decoded once.
//!
//! A mask or emoji picture that does not decode is a fault of the build,
//! which retrying cannot fix: it is `Fatal`, and every cover build then
//! fails with it, so the loop sends the neutral frame (ADR-0004), never a
//! plain fill that the user did not choose. The background picture is
//! different: the 이미지 background effect has an honest fallback, a
//! backdrop in the mask colour, which sends no camera pixel either. So a
//! background that does not decode leaves no picture, and the effect draws
//! that colour. The face-lost cover (영상을 끄기) draws no picture.

use std::fmt;
use std::num::{NonZeroU8, NonZeroU32};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use garim_core::{FrameSize, Recovery, Stage, StageError};
use garim_render::{
    Artwork, CoverArtwork, CoverPicture, EmojiChoice, FittedPicture, FrameCover, OwnPick,
    RenderSettings,
};

use crate::own_cover::{self, Square};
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
/// 이미지 background alone. The first is the
/// one used until another is chosen. The photos are CC0
/// (`assets/backgrounds/photos/SOURCES.md`); the drawn scenes are Garim's
/// own (`assets/backgrounds/README.md`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackgroundPicture {
    /// 거실, the photo `living-room.jpg`; the first default.
    #[default]
    LivingRoom,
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
    pub const ALL: [BackgroundPicture; 9] = [
        BackgroundPicture::LivingRoom,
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

    /// The number `RenderSettings::picture` names this picture by: its
    /// place in [`BackgroundPicture::ALL`], from 1.
    pub fn id(self) -> NonZeroU8 {
        let place = Self::ALL.iter().take_while(|&&it| it != self).count();
        // `ALL` holds nine pictures, so the place fits a `u8`.
        NonZeroU8::MIN.saturating_add(u8::try_from(place).unwrap_or(u8::MAX))
    }

    /// The picture [`BackgroundPicture::id`] gives `id`; `None` for a number
    /// no picture of this build has.
    pub fn from_id(id: NonZeroU8) -> Option<BackgroundPicture> {
        Self::ALL.get(usize::from(id.get()) - 1).copied()
    }
}

/// A background picture's compiled-in bytes, by their format.
#[derive(Clone, Copy)]
pub(crate) enum Encoded {
    Jpeg(&'static [u8]),
    Png(&'static [u8]),
}

/// The bytes of `picture`. Exhaustive, so a new picture does not compile
/// until it has a file.
pub(crate) fn encoded(picture: BackgroundPicture) -> Encoded {
    use Encoded::{Jpeg, Png};
    match picture {
        BackgroundPicture::LivingRoom => Jpeg(include_bytes!(
            "../../../assets/backgrounds/photos/living-room.jpg"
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

/// The six bundled emoji PNGs, in the order of the six bundled choices
/// (Grinning to Panda): total for them, so the window's six tiles take
/// their files with no `Option` to unwrap.
pub(crate) fn bundled_emoji_pngs() -> [&'static [u8]; 6] {
    EMOJI.map(|png| png.bytes)
}

/// The bundled PNG of `choice`: the file the cover draws, so the window's
/// emoji tiles show the same pictures; `None` for the user's own picture,
/// which has no bundled file. The match is exhaustive, so a new choice
/// does not compile until it has a picture or says it has none.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the tiles take `bundled_emoji_pngs`; the window's own-picture tile is the first caller outside tests"
    )
)]
pub(crate) fn emoji_png(choice: EmojiChoice) -> Option<&'static [u8]> {
    let index = match choice {
        EmojiChoice::Grinning => 0,
        EmojiChoice::Joy => 1,
        EmojiChoice::Sunglasses => 2,
        EmojiChoice::Cat => 3,
        EmojiChoice::Dog => 4,
        EmojiChoice::Panda => 5,
        EmojiChoice::Own(_) => return None,
    };
    bundled_emoji_pngs().get(index).copied()
}

/// What [`load`] decodes: the cover pictures, and the background effect's
/// picture at its own size, fitted to a frame size by [`cover_factory`].
#[derive(Clone, Debug)]
pub struct BundledArtwork {
    /// The mask and emoji, with no whole-frame picture (it is fitted per
    /// frame size).
    pub covers: CoverArtwork,
    /// The background pictures, shared by every clone of this artwork: a
    /// picture installed through one clone is the one the next factory made
    /// from any clone draws. Holds none when the background did not decode:
    /// the background effect then draws its backdrop in the mask colour.
    pub backgrounds: Backgrounds,
    /// The user's own picture, shared by every clone of this artwork as
    /// the backgrounds are; read by each cover build.
    pub own: OwnCovers,
}

impl BundledArtwork {
    /// Whether a cover built from this artwork can draw the background
    /// picture: the value to hand `UserSettings::pipeline`. Read at the
    /// call, so it reflects the pictures installed until then.
    pub fn has_background(&self) -> bool {
        self.backgrounds.has_picture()
    }
}

/// One background picture held in [`Backgrounds`]: its id, its decoded
/// pixels while it is the current picture, and its fit for one frame size.
struct Entry {
    id: NonZeroU8,
    decoded: Option<Arc<CoverPicture>>,
    fitted: Option<(FrameSize, FittedPicture)>,
}

/// Prints the id and the sizes, never pixels.
impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Entry")
            .field("id", &self.id)
            .field("decoded", &self.decoded)
            .field("fitted", &self.fitted.as_ref().map(|(size, _)| size))
            .finish()
    }
}

/// What the lock of [`Backgrounds`] guards.
#[derive(Debug, Default)]
struct Slot {
    current: Option<Entry>,
    previous: Option<Entry>,
    /// The frame size the last cover factory was made for.
    size: Option<FrameSize>,
}

/// The background pictures the window and the loop share: the current one
/// (decoded, and fitted to a frame size once a factory has fitted it or the
/// window installed it fitted) and the one before it (fitted only), so that
/// a loop started while settings still name the earlier picture draws it.
/// Clones share one slot. Its lock is taken when a cover factory is made,
/// when a cover is built (on a change of settings, never per frame) and by
/// the window's install; under it only moves and `Arc` clones happen, so a
/// lock poisoned by a panic elsewhere is read as it is. Nothing here fails
/// or panics.
#[derive(Clone, Debug, Default)]
pub struct Backgrounds(Arc<Mutex<Slot>>);

/// What [`Backgrounds::install`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installed {
    /// The picture is the current one.
    Fitted,
    /// Nothing was stored: a loop has been started at this size and the
    /// picture was not fitted to it. Fit it to this size and install again.
    NeedsFit(FrameSize),
}

impl Backgrounds {
    /// A slot whose current picture is `decoded`, numbered `id`; holds none
    /// when `decoded` is `None`.
    pub fn of(id: NonZeroU8, decoded: Option<CoverPicture>) -> Backgrounds {
        let current = decoded.map(|picture| Entry {
            id,
            decoded: Some(Arc::new(picture)),
            fitted: None,
        });
        Backgrounds(Arc::new(Mutex::new(Slot {
            current,
            ..Slot::default()
        })))
    }

    /// A slot that holds no picture: the background effect draws its
    /// backdrop in the mask colour and no factory fits anything.
    pub fn none() -> Backgrounds {
        Backgrounds::default()
    }

    /// Whether a current picture is held.
    pub fn has_picture(&self) -> bool {
        self.slot().current.is_some()
    }

    /// The frame size the last cover factory was made for; `None` before
    /// any.
    pub fn size(&self) -> Option<FrameSize> {
        self.slot().size
    }

    /// Makes `decoded`, numbered `id`, the current picture, with `fitted`
    /// as its fit. When a factory has recorded a size and `fitted` is not
    /// for that size, nothing is stored and [`Installed::NeedsFit`] names
    /// the size. Installing the current id again replaces it in place;
    /// another id moves the current picture to `previous`, keeping its fit
    /// and dropping its decoded pixels (after the lock is released).
    pub fn install(
        &self,
        id: NonZeroU8,
        decoded: CoverPicture,
        fitted: Option<(FrameSize, FittedPicture)>,
    ) -> Installed {
        let entry = Entry {
            id,
            decoded: Some(Arc::new(decoded)),
            fitted,
        };
        let mut slot = self.slot();
        if let Some(size) = slot.size
            && entry.fitted.as_ref().map(|(at, _)| *at) != Some(size)
        {
            return Installed::NeedsFit(size);
        }
        let replaced = slot.current.replace(entry);
        let dropped = match replaced {
            Some(old) if old.id == id => (Some(old), None),
            Some(mut old) => {
                let decoded = old.decoded.take();
                (slot.previous.replace(old), decoded)
            }
            None => (None, None),
        };
        drop(slot);
        drop(dropped);
        Installed::Fitted
    }

    /// Records `size` and returns the current picture fitted to it: the
    /// entry's fit when it has one for `size`, else a fit made here, outside
    /// the lock, and stored in the entry if it is still current.
    fn fit_for(&self, size: FrameSize) -> Result<Option<(NonZeroU8, FittedPicture)>, StageError> {
        let (id, decoded) = {
            let mut slot = self.slot();
            slot.size = Some(size);
            let Some(current) = &slot.current else {
                return Ok(None);
            };
            if let Some((at, fitted)) = &current.fitted
                && *at == size
            {
                return Ok(Some((current.id, fitted.clone())));
            }
            let Some(decoded) = &current.decoded else {
                return Ok(None);
            };
            (current.id, Arc::clone(decoded))
        };
        let fitted = FittedPicture::fit(&decoded, size)?;
        if let Some(current) = self.slot().current.as_mut()
            && current.id == id
        {
            current.fitted = Some((size, fitted.clone()));
        }
        Ok(Some((id, fitted)))
    }

    /// The picture numbered `id`, current or previous, fitted to `size`.
    fn fitted(&self, id: NonZeroU8, size: FrameSize) -> Option<FittedPicture> {
        let slot = self.slot();
        [&slot.current, &slot.previous]
            .into_iter()
            .flatten()
            .filter(|entry| entry.id == id)
            .find_map(|entry| match &entry.fitted {
                Some((at, fitted)) if *at == size => Some(fitted.clone()),
                _ => None,
            })
    }

    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The current entry as its `Debug` prints it (id and sizes, no
    /// pixels), read under the slot's lock; `None` when no picture is held.
    /// Tests read it here rather than through the derived `Debug` of
    /// `Backgrounds`, which prints `<locked>` and no fields while another
    /// thread holds the lock.
    #[cfg(test)]
    pub(crate) fn current_entry_text(&self) -> String {
        format!("{:?}", self.slot().current)
    }
}

/// The least centred opaque disc of the six bundled emoji, the cat's as
/// [`Artwork::centred_opaque_disc`] measures it: 300 of its 512 pixels
/// (ADR-0015's amendment of 2026-12-15 gives 0.588, measured before that
/// function existed; the test
/// `the_line_is_the_least_centred_opaque_disc_of_the_six_bundled_emoji`
/// pins this value to the function the status uses). An own picture under
/// it covers less of a face than any bundled one, and the status says so.
pub const OWN_LINE: f32 = 0.585_937_5;

/// The user's own picture as the covers use it (ADR-0030), shared by the
/// window and each loop's cover factory as [`Backgrounds`] is: clones
/// share one slot. Its lock is taken at an install, a clear and each
/// cover build (on a change of settings, never per frame); under it only
/// moves and `Arc` clones happen, so a lock poisoned by a panic elsewhere
/// is read as it is. Nothing here fails or panics.
#[derive(Clone, Debug, Default)]
pub struct OwnCovers(Arc<Mutex<OwnSlot>>);

/// What the lock of [`OwnCovers`] guards: the picture held, and the last
/// pick given, from which the next is counted (1 is `OwnPick::STORED`, so
/// the first install is 2).
#[derive(Debug)]
struct OwnSlot {
    held: Option<Held>,
    last: u32,
}

impl Default for OwnSlot {
    fn default() -> OwnSlot {
        OwnSlot {
            held: None,
            last: OwnPick::STORED.0.get(),
        }
    }
}

/// One installed picture and its pick.
#[derive(Debug)]
struct Held {
    pick: OwnPick,
    picture: OwnPicture,
}

/// A picture made ready for [`OwnCovers::install`]: the renderer's
/// picture, the straight RGBA for the window's tile, and the centred
/// opaque disc. Made before anything is saved or installed, so that the
/// install itself cannot fail after the copy on disk was replaced.
pub struct OwnPicture {
    side: u32,
    artwork: Arc<Artwork>,
    rgba: Arc<[u8]>,
    disc: f32,
}

impl OwnPicture {
    /// `square` made ready: `None` when [`Artwork::new`] refuses it (a
    /// side outside 1 to 1024, or a length that is not `side * side * 4`)
    /// or when no pixel of it has alpha above 0; the caller reports that
    /// as `own_cover::Refused::Empty`. Allocates the renderer's copy and
    /// visits every pixel; not for the frame path.
    pub fn new(square: Square) -> Option<OwnPicture> {
        let Square { side, rgba } = square;
        let artwork = Artwork::new(side, rgba.clone())?;
        if !artwork.draws_anything() {
            return None;
        }
        let disc = artwork.centred_opaque_disc();
        Some(OwnPicture {
            side,
            artwork: Arc::new(artwork),
            rgba: rgba.into(),
            disc,
        })
    }
}

/// Prints the side, never pixels.
impl fmt::Debug for OwnPicture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OwnPicture")
            .field("side", &self.side)
            .finish_non_exhaustive()
    }
}

impl OwnCovers {
    /// Makes `picture` the picture held, under a new pick (never one given
    /// before in this process: a `u32` counted once per pick does not run
    /// out). Cannot fail: what can fail is [`OwnPicture::new`], made
    /// before. Install first, then send the settings naming the pick, so
    /// the loop that rebuilds finds the picture.
    pub fn install(&self, picture: OwnPicture) -> OwnPick {
        let mut slot = self.slot();
        let pick = OwnPick(NonZeroU32::MIN.saturating_add(slot.last));
        slot.last = pick.0.get();
        let replaced = slot.held.replace(Held { pick, picture });
        drop(slot);
        drop(replaced);
        pick
    }

    /// Drops the picture held; a cover built afterwards for the own
    /// choice blurs the face.
    pub fn clear(&self) {
        let dropped = self.slot().held.take();
        drop(dropped);
    }

    /// The pick and picture held, for a cover build.
    pub fn current(&self) -> Option<(OwnPick, Arc<Artwork>)> {
        let slot = self.slot();
        let held = slot.held.as_ref()?;
        Some((held.pick, Arc::clone(&held.picture.artwork)))
    }

    /// The pick, side and straight RGBA held, for the window's tile: no
    /// second decode.
    pub fn tile(&self) -> Option<(OwnPick, u32, Arc<[u8]>)> {
        let slot = self.slot();
        let held = slot.held.as_ref()?;
        Some((held.pick, held.picture.side, Arc::clone(&held.picture.rgba)))
    }

    /// Whether the picture held has a centred opaque disc under
    /// [`OWN_LINE`]; `false` when none is held.
    pub fn covers_little(&self) -> bool {
        self.slot()
            .held
            .as_ref()
            .is_some_and(|held| held.picture.disc < OWN_LINE)
    }

    fn slot(&self) -> MutexGuard<'_, OwnSlot> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// [`load_with`] the first default, [`BackgroundPicture::LivingRoom`],
/// and no stored own picture (so no test or example reads the
/// developer's own copy).
pub fn load() -> Result<BundledArtwork, StageError> {
    load_with(BackgroundPicture::default(), None)
}

/// Decodes the bundled mask, six emoji and `picture`, the background (one
/// of the nine compiled in; the others are not decoded). Call it once per
/// process and hand the result to [`cover_factory`]. Decoding the mask and
/// emoji allocates about 7 MB and took 5 to 6 ms in a release build on an
/// Apple M-series laptop (2026-12-01); an unoptimised build took about
/// 0.4 s. A photo (1920x1080) adds 8.3 MB, a drawn scene (1280x720)
/// 3.7 MB, held for the process. The whole call, covers included, took 21
/// to 26 ms with a photo and 6 ms with the drawn scene `studio` in a release
/// build on an Apple M1 (2026-12-12, one run each).
///
/// Fails with stage `Render`, `Fatal`, when a mask or emoji picture does
/// not decode or is not a square [`Artwork::new`] accepts, after logging
/// which one by its file name. A background that does not decode is not
/// an error: it logs a warning naming the picture and leaves
/// [`BundledArtwork::backgrounds`] holding none.
///
/// With `own_dir`, the configuration directory, the stored copy of the
/// user's own picture is loaded from it (`own_cover::load`) into
/// [`BundledArtwork::own`]; a missing or refused copy leaves the slot
/// empty, and a cover for the own choice then blurs the face.
pub fn load_with(
    picture: BackgroundPicture,
    own_dir: Option<&Path>,
) -> Result<BundledArtwork, StageError> {
    let own = OwnCovers::default();
    if let Some(picture) = own_dir.and_then(own_cover::load).and_then(OwnPicture::new) {
        own.install(picture);
    }
    Ok(BundledArtwork {
        covers: load_from(&MASK, &EMOJI)?,
        backgrounds: Backgrounds::of(picture.id(), background(picture)),
        own,
    })
}

/// Why a picture picked in the window could not be prepared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickFailed {
    /// The compiled-in bytes did not decode (a fault of the build).
    Decode,
    /// The fit to the frame size failed (only for a size whose byte count
    /// overflows).
    Fit,
}

/// A picture decoded for [`Backgrounds::install`], with its fit.
pub type Decoded = (CoverPicture, Option<(FrameSize, FittedPicture)>);

/// Decodes `picture` and, when `size` is given (the size the last loop
/// started at, [`Backgrounds::size`]), fits it to that size, ready for
/// [`Backgrounds::install`]. Run off the window's and the loop's threads: a
/// photograph's decode took 21 to 26 ms in a release build on an Apple M1.
/// Fails as [`PickFailed`] says; a failed decode has logged one warning
/// naming the picture.
pub fn decode_for_pick(
    picture: BackgroundPicture,
    size: Option<FrameSize>,
) -> Result<Decoded, PickFailed> {
    let decoded = background(picture).ok_or(PickFailed::Decode)?;
    let fitted = size
        .map(|size| FittedPicture::fit(&decoded, size).map(|fitted| (size, fitted)))
        .transpose()
        .map_err(|_| PickFailed::Fit)?;
    Ok((decoded, fitted))
}

/// `picture` decoded into a [`CoverPicture`], or `None` after one warning
/// naming it.
fn background(picture: BackgroundPicture) -> Option<CoverPicture> {
    let name = picture.name();
    let (width, height, pixels) = bgra_pixels(name, encoded(picture))?;
    let decoded = CoverPicture::new(width, height, pixels.into());
    if decoded.is_none() {
        tracing::warn!(
            picture = name,
            "a bundled background picture decodes to an unusable size"
        );
    }
    decoded
}

/// `encoded` as its width, height and BGRA pixels, or `None` after one
/// warning naming the picture `name` (the decoders' own text is not
/// logged). The window's thumbnails decode with it, as the covers do.
pub(crate) fn bgra_pixels(name: &'static str, encoded: Encoded) -> Option<(u32, u32, Vec<u8>)> {
    match encoded {
        Encoded::Jpeg(bytes) => jpeg_pixels(name, bytes),
        Encoded::Png(bytes) => png_pixels(name, bytes),
    }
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
        own: None,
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
/// `artwork`'s pictures (no decode and no copy per build). Made, it records
/// `size` in [`BundledArtwork::backgrounds`] and takes the current picture
/// fitted to `size` as its own: the slot's fit for that size if there is
/// one, else a fit made here, off the frame path, at every loop start (the
/// source calls this on the keeper's thread), whatever the face-lost
/// setting: 1920x1080 to 1280x720 took 5.4 ms in `garim-render`'s bench
/// `cover/fit_1080p_picture_to_720p` (one run on a loaded Apple M-series
/// laptop, 2026-12-02) and allocates 3.7 MB. Every cover shares the fitted
/// pixels.
///
/// Which picture a build draws follows `RenderSettings::picture`: `None`
/// or the own picture's id, the own picture; another id, that picture from
/// the slot (current or previous) if it is fitted to `size`, and it becomes
/// the own picture; otherwise no picture, so the background effect draws
/// its backdrop in the mask colour: a named picture that is not available
/// is never answered with another one, and never with an error.
///
/// Each build for the own choice also takes the user's own picture that
/// [`BundledArtwork::own`] holds at that moment, whatever pick the
/// settings name: the newest picture, or none, and then a cover for the
/// own choice blurs the face (ADR-0030). A new pick is a change of
/// settings, so the loop builds a cover that holds it.
///
/// A cover built while the hold's switch is on (`mask_hold` under the
/// health-mask style, the condition under which the landmark stage runs)
/// gets the shape of its settings' mask kind
/// ([`FrameCover::with_own_mask`]), whose slots and strip it allocates at
/// build (about 1.1 MB for the dental shape and about 1.2 MB for the
/// three-panel one at 1280x720), never per frame; any other cover gets
/// none, so the other styles pay nothing for it. The loop builds a
/// new cover whenever the render settings change, so turning the hold on
/// builds one with the shape. Should the compiled shape fail its own checks
/// (`MaskShape::of` is `None`), every `Mask` region is blurred and
/// reported; the gate, built from the same statics, then refuses every
/// face of that kind anyway.
///
/// When `artwork` is an error (what [`load`] returned), or the fit fails
/// (only for a size whose byte count overflows), every build fails with
/// that error, so the loop sends the neutral frame. Otherwise a build
/// fails only as [`FrameCover::new`] and [`FrameCover::with_own_mask`] do
/// (the latter, `Fatal`, only when the mask's buffers' size overflows).
pub fn cover_factory(
    artwork: Result<BundledArtwork, StageError>,
    size: FrameSize,
) -> impl FnMut(RenderSettings) -> Result<FrameCover, StageError> + Send + 'static {
    let mut made = artwork.and_then(|artwork| {
        let own = artwork.backgrounds.fit_for(size)?;
        Ok((artwork.covers, artwork.backgrounds, own, artwork.own))
    });
    move |render| {
        let (covers, backgrounds, own, own_covers) = made.as_mut().map_err(|error| *error)?;
        let whole_frame = picture_for(render.picture, own, backgrounds, size);
        let covers = CoverArtwork {
            whole_frame,
            // Asked only for the own choice: the first lock of a mutex
            // allocates on macOS, and a build for another choice draws
            // no own picture.
            own: matches!(render.emoji, EmojiChoice::Own(_))
                .then(|| own_covers.current().map(|(_, artwork)| artwork))
                .flatten(),
            ..covers.clone()
        };
        FrameCover::new(size, render, covers)?.with_own_mask()
    }
}

/// The fitted picture a cover built for settings naming `asked` draws (see
/// [`cover_factory`]); a picture found in `backgrounds` becomes `own`.
fn picture_for(
    asked: Option<NonZeroU8>,
    own: &mut Option<(NonZeroU8, FittedPicture)>,
    backgrounds: &Backgrounds,
    size: FrameSize,
) -> Option<FittedPicture> {
    match asked {
        Some(id) if own.as_ref().is_none_or(|(held, _)| *held != id) => {
            let found = backgrounds.fitted(id, size)?;
            *own = Some((id, found.clone()));
            Some(found)
        }
        _ => own.as_ref().map(|(_, fitted)| fitted.clone()),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use garim_core::test_support::{fake_plan, fixed_generation, run_cover};
    use garim_core::{CaptureTime, CoverStyle, FrameBuffer, PixelFormat, PixelRect, PolicyOutput};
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

    /// `living-room`'s relations ([`photo_relations`]).
    const LIVING_ROOM: Relations = [
        ((250, 850), |[b, _, r]| b > r + 40.0),
        ((1500, 200), |[b, g, r]| b > 160.0 && g > 160.0 && r > 160.0),
    ];

    /// Written from looking at each photo, not from decoded values: the
    /// relations show that the right picture decoded with the right channel
    /// order, not exact colours. `living-room`: the blue sofa at the lower
    /// left, the bright window at the upper right. `sea`: the water at the
    /// lower left and the pale sky. `lake`: the lake's water and the green
    /// shore.
    fn photo_relations() -> [(BackgroundPicture, Relations); 3] {
        [
            (BackgroundPicture::LivingRoom, LIVING_ROOM),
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

    /// `load` decodes `living-room`: its pixels, read back through a cover
    /// of the picture's own size (whose fit is the picture itself), show
    /// that photo's two relations, which every other photo fails.
    #[test]
    fn load_is_the_first_default() {
        // `CoverPicture` shows its size only through `Debug`.
        let size = |artwork: BundledArtwork| format!("{:?}", artwork.backgrounds);
        let photo = "id: 1, decoded: Some(CoverPicture { width: 1920, height: 1080, .. })";
        assert!(size(load().unwrap()).contains(photo));
        assert!(size(load_with(BackgroundPicture::default(), None).unwrap()).contains(photo));
        let frame = FrameSize::new(1920, 1080).unwrap();
        let mut make = cover_factory(load(), frame);
        let mut cover = make(picture_effect()).unwrap();
        let pixels = background_alone(&mut cover, frame);
        for (point, holds) in LIVING_ROOM {
            let mean = block_mean(&pixels, 1920, point);
            assert!(holds(mean), "{point:?}: {mean:?}");
        }
    }

    /// The drawn frame carries the stored picture: `studio.svg`'s floor
    /// `#ddd6cb` at (640, 700), a colour the first default's photo does not
    /// have there.
    #[test]
    fn a_drawn_scene_carries_its_source_colour() {
        let size = FrameSize::new(1280, 720).unwrap();
        let drawn = |artwork| {
            let mut make = cover_factory(artwork, size);
            let mut cover = make(picture_effect()).unwrap();
            let out = background_alone(&mut cover, size);
            pixel_at(&out, 1280, 640, 700)
        };
        let floor = [0xcb, 0xd6, 0xdd, 0xff];
        assert_eq!(drawn(load_with(BackgroundPicture::Studio, None)), floor);
        assert_ne!(drawn(load()), floor);
    }

    /// Prints how long [`load_with`] takes for each photo and one scene; it
    /// asserts only that each call succeeds with a background, not any
    /// time. Run in a release build:
    /// `cargo test --release -p garim-app --lib the_background_decode_times -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn the_background_decode_times() {
        for picture in [
            BackgroundPicture::LivingRoom,
            BackgroundPicture::Sea,
            BackgroundPicture::Lake,
            BackgroundPicture::Studio,
        ] {
            let start = std::time::Instant::now();
            let artwork = load_with(picture, None).unwrap();
            let took = start.elapsed();
            assert!(artwork.has_background());
            println!("{}: {took:?}", picture.name());
        }
    }

    /// A one-colour picture fits to that colour at every size; a picture
    /// fitted to another size than the cover's is not drawn (the mask
    /// colour is), so this fails unless the factory fits at its own size.
    #[test]
    fn the_factory_fits_every_size_it_is_given() {
        let picture = CoverPicture::new(3, 2, [0x0A, 0x0B, 0x0C, 0xFF].repeat(6).into());
        let artwork = BundledArtwork {
            backgrounds: Backgrounds::of(BackgroundPicture::default().id(), picture),
            ..load().unwrap()
        };
        for (width, height) in [(64, 36), (128, 72), (1280, 720), (7, 5)] {
            let size = FrameSize::new(width, height).unwrap();
            let mut make = cover_factory(Ok(artwork.clone()), size);
            let mut cover = make(picture_effect()).unwrap();
            let out = background_alone(&mut cover, size);
            assert!(
                out.as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| *p == [0x0A, 0x0B, 0x0C, 0xFF]),
                "{width}x{height}"
            );
        }
    }

    /// The frame `cover` draws under `NoPerson` with no matte: built with
    /// the background effect 이미지 ([`picture_effect`]), the picture alone
    /// (ADR-0028, item 4), or the mask colour when the cover holds none.
    fn background_alone(cover: &mut FrameCover, size: FrameSize) -> Vec<u8> {
        let input = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        let frame = input.frame(
            fixed_generation(1),
            0,
            CaptureTime::from_duration(std::time::Duration::ZERO),
        );
        let plan = fake_plan(frame.stamp(), PolicyOutput::NoPerson, &[]);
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

    /// The factory's cover draws the mask of its settings' kind: the same
    /// pose drawn under each kind gives different pixels, each a mask (not
    /// blurred).
    #[test]
    fn cover_factory_draws_the_settings_mask_kind() {
        let size = FrameSize::new(128, 72).unwrap();
        let mut make = cover_factory(load(), size);
        let mut drawn = |mask_kind| {
            let mut cover = make(RenderSettings {
                mask_hold: true,
                mask_kind,
                ..render(CoverStyle::Mask)
            })
            .unwrap();
            let (policy, blurred, pixels, _) = drawn_with_a_pose(&mut cover);
            assert_eq!(policy, PolicyOutput::Covered, "{mask_kind:?}");
            assert!(!blurred, "{mask_kind:?}: the mask was blurred");
            pixels
        };
        let dental = drawn(garim_render::MaskKind::Dental);
        let three_panel = drawn(garim_render::MaskKind::ThreePanel);
        assert!(dental != three_panel, "the kind changed nothing drawn");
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

    /// Each picture's place in `ALL`, from 1, and back.
    #[test]
    fn picture_ids_are_places_in_all_from_one_and_round_trip() {
        for (place, picture) in BackgroundPicture::ALL.into_iter().enumerate() {
            assert_eq!(usize::from(picture.id().get()), place + 1);
            assert_eq!(BackgroundPicture::from_id(picture.id()), Some(picture));
        }
        assert_eq!(BackgroundPicture::from_id(id(10)), None);
    }

    const A: [u8; 4] = [0x0A, 0x0B, 0x0C, 0xFF];
    const B: [u8; 4] = [0x1A, 0x1B, 0x1C, 0xFF];
    const C: [u8; 4] = [0x2A, 0x2B, 0x2C, 0xFF];
    const D: [u8; 4] = [0x3A, 0x3B, 0x3C, 0xFF];
    /// What the background effect 이미지 draws with no picture: its backdrop
    /// in [`render`]'s mask colour (ADR-0028, item 5), never another
    /// picture. The whole-frame cover takes no picture, so a missing picture
    /// is seen through this backdrop. Written out here, not taken from the
    /// renderer.
    const MASK_COLOUR_PIXEL: [u8; 4] = [0x20, 0x40, 0x60, 0xFF];

    fn id(n: u8) -> NonZeroU8 {
        NonZeroU8::new(n).unwrap()
    }

    fn small() -> FrameSize {
        FrameSize::new(16, 9).unwrap()
    }

    fn other_size() -> FrameSize {
        FrameSize::new(8, 6).unwrap()
    }

    /// A one-colour picture.
    fn plain(colour: [u8; 4]) -> CoverPicture {
        CoverPicture::new(3, 2, colour.repeat(6).into()).unwrap()
    }

    /// `plain(colour)` fitted to `size`, as the window's worker hands it over.
    fn fitted(colour: [u8; 4], size: FrameSize) -> Option<(FrameSize, FittedPicture)> {
        Some((size, FittedPicture::fit(&plain(colour), size).unwrap()))
    }

    /// The bundled covers (without decoding a background) with `backgrounds`.
    fn artwork_with(backgrounds: &Backgrounds) -> Result<BundledArtwork, StageError> {
        Ok(BundledArtwork {
            covers: load_from(&MASK, &EMOJI).unwrap(),
            backgrounds: backgrounds.clone(),
            own: OwnCovers::default(),
        })
    }

    /// The one colour of the frame the cover `make` builds under 이미지 for
    /// settings naming `picture` draws alone, at `size`.
    fn drawn(
        make: &mut impl FnMut(RenderSettings) -> Result<FrameCover, StageError>,
        picture: Option<u8>,
        size: FrameSize,
    ) -> [u8; 4] {
        let settings = RenderSettings {
            picture: picture.and_then(NonZeroU8::new),
            ..picture_effect()
        };
        let mut cover = make(settings).unwrap();
        let out = background_alone(&mut cover, size);
        let pixels = out.as_chunks::<4>().0;
        assert!(pixels.iter().all(|p| *p == pixels[0]), "not one colour");
        pixels[0]
    }

    #[test]
    fn no_picture_named_draws_the_factorys_own() {
        let backgrounds = Backgrounds::of(id(1), Some(plain(A)));
        let mut make = cover_factory(artwork_with(&backgrounds), small());
        assert_eq!(drawn(&mut make, None, small()), A);
        assert_eq!(drawn(&mut make, Some(1), small()), A);
    }

    /// A picture found in the slot is the factory's own from then on: when
    /// it has left the slot, settings naming it still draw it.
    #[test]
    fn a_named_picture_in_the_slot_is_drawn_and_becomes_own() {
        let backgrounds = Backgrounds::of(id(1), Some(plain(A)));
        let mut make = cover_factory(artwork_with(&backgrounds), small());
        let installed = backgrounds.install(id(2), plain(B), fitted(B, small()));
        assert_eq!(installed, Installed::Fitted);
        assert_eq!(drawn(&mut make, Some(2), small()), B);
        backgrounds.install(id(3), plain(C), fitted(C, small()));
        backgrounds.install(id(4), plain(D), fitted(D, small()));
        assert_eq!(drawn(&mut make, Some(2), small()), B);
        assert_eq!(drawn(&mut make, None, small()), B);
    }

    /// A named picture that is not available is answered with no picture
    /// (the backdrop in the mask colour), never another picture and never an `Err`.
    #[test]
    fn a_named_picture_the_slot_does_not_hold_draws_the_solid_colour() {
        let backgrounds = Backgrounds::of(id(1), Some(plain(A)));
        let mut make = cover_factory(artwork_with(&backgrounds), small());
        assert_eq!(drawn(&mut make, Some(5), small()), MASK_COLOUR_PIXEL);
        // Held but not fitted for this size: not drawn either.
        backgrounds.install(id(2), plain(B), fitted(B, other_size()));
        assert_eq!(drawn(&mut make, Some(2), small()), MASK_COLOUR_PIXEL);
        assert_eq!(drawn(&mut make, None, small()), A);
    }

    /// A factory made later for another size does not take the earlier
    /// factory's picture away from it.
    #[test]
    fn a_factory_made_for_another_size_keeps_its_own_fit() {
        let backgrounds = Backgrounds::of(id(1), Some(plain(A)));
        let mut first = cover_factory(artwork_with(&backgrounds), small());
        let mut second = cover_factory(artwork_with(&backgrounds), other_size());
        assert_eq!(drawn(&mut first, Some(1), small()), A);
        assert_eq!(drawn(&mut second, Some(1), other_size()), A);
        assert_eq!(drawn(&mut first, None, small()), A);
    }

    /// The picture in use before an install stays in the slot, fitted by
    /// the factory that drew it, so a loop started after the install whose
    /// settings still name it draws it.
    #[test]
    fn after_an_install_the_previous_picture_is_still_found_fitted() {
        let backgrounds = Backgrounds::of(id(1), Some(plain(A)));
        let _first = cover_factory(artwork_with(&backgrounds), small());
        backgrounds.install(id(2), plain(B), fitted(B, small()));
        let mut second = cover_factory(artwork_with(&backgrounds), small());
        assert_eq!(drawn(&mut second, None, small()), B);
        assert_eq!(drawn(&mut second, Some(1), small()), A);
        assert_eq!(drawn(&mut second, Some(2), small()), B);
    }

    #[test]
    fn installing_the_current_picture_again_replaces_it_in_place() {
        let backgrounds = Backgrounds::of(id(1), Some(plain(A)));
        let _first = cover_factory(artwork_with(&backgrounds), small());
        backgrounds.install(id(2), plain(B), fitted(B, small()));
        backgrounds.install(id(2), plain(C), fitted(C, small()));
        let mut second = cover_factory(artwork_with(&backgrounds), small());
        assert_eq!(drawn(&mut second, Some(2), small()), C);
        assert_eq!(drawn(&mut second, Some(1), small()), A);
    }

    /// With a size recorded, an install whose fit is missing or for another
    /// size stores nothing: the old picture stays current and a factory made
    /// at a new size fits it.
    #[test]
    fn install_reports_a_missing_fit_for_the_recorded_size_and_stores_nothing() {
        let backgrounds = Backgrounds::of(id(1), Some(plain(A)));
        let _first = cover_factory(artwork_with(&backgrounds), small());
        assert_eq!(
            backgrounds.install(id(2), plain(B), None),
            Installed::NeedsFit(small())
        );
        assert_eq!(
            backgrounds.install(id(2), plain(B), fitted(B, other_size())),
            Installed::NeedsFit(small())
        );
        let mut second = cover_factory(artwork_with(&backgrounds), other_size());
        assert_eq!(drawn(&mut second, None, other_size()), A);
        assert_eq!(drawn(&mut second, Some(2), other_size()), MASK_COLOUR_PIXEL);
        assert_eq!(backgrounds.size(), Some(other_size()));
    }

    /// Before any loop has started no size is recorded: a picture without a
    /// fit is stored, and the first factory fits it.
    #[test]
    fn before_any_loop_an_install_without_a_fit_is_fitted_by_the_first_factory() {
        let backgrounds = Backgrounds::of(id(1), Some(plain(A)));
        assert_eq!(backgrounds.size(), None);
        assert_eq!(
            backgrounds.install(id(2), plain(B), None),
            Installed::Fitted
        );
        let mut make = cover_factory(artwork_with(&backgrounds), small());
        assert_eq!(drawn(&mut make, Some(2), small()), B);
    }

    #[test]
    fn install_drops_the_old_decoded_picture() {
        let bytes: Arc<[u8]> = A.repeat(6).into();
        let weak = Arc::downgrade(&bytes);
        let backgrounds = Backgrounds::of(id(1), CoverPicture::new(3, 2, bytes));
        let _make = cover_factory(artwork_with(&backgrounds), small());
        assert!(weak.upgrade().is_some(), "premise");
        backgrounds.install(id(2), plain(B), fitted(B, small()));
        assert!(weak.upgrade().is_none(), "the old decoded picture is held");
    }

    #[test]
    fn a_poisoned_slot_still_finds_its_pictures() {
        let backgrounds = Backgrounds::of(id(1), Some(plain(A)));
        let held = backgrounds.clone();
        let panicked = std::thread::spawn(move || {
            let _guard = held.0.lock();
            panic!("poisons the slot");
        })
        .join();
        assert!(panicked.is_err() && backgrounds.0.is_poisoned(), "premise");
        let mut make = cover_factory(artwork_with(&backgrounds), small());
        assert_eq!(drawn(&mut make, None, small()), A);
        backgrounds.install(id(2), plain(B), fitted(B, small()));
        assert_eq!(drawn(&mut make, Some(2), small()), B);
        assert!(backgrounds.has_picture());
    }

    /// The window's tests read the current entry while the window's pick
    /// worker may hold the slot's lock; the derived `Debug` of a held
    /// `Mutex` prints `<locked>` and no fields, so those tests read through
    /// [`Backgrounds::current_entry_text`]. The lock can be held only from
    /// inside this module, which is why this test lives here.
    #[test]
    fn the_current_entry_is_read_through_the_lock() {
        let backgrounds = Backgrounds::of(id(3), Some(plain(A)));
        let guard = backgrounds.slot();
        assert!(!format!("{backgrounds:?}").contains("current:"), "premise");
        drop(guard);
        let text = backgrounds.current_entry_text();
        assert!(
            text.starts_with("Some(Entry { id: 3, decoded: Some(CoverPicture { width: "),
            "{text}"
        );
        assert_eq!(Backgrounds::none().current_entry_text(), "None");
    }

    /// A start with no picture (the tests' source builds its artwork so)
    /// draws the mask colour and fits nothing.
    #[test]
    fn a_factory_made_from_no_pictures_fits_nothing() {
        let backgrounds = Backgrounds::none();
        assert!(!backgrounds.has_picture());
        let mut make = cover_factory(artwork_with(&backgrounds), small());
        assert_eq!(drawn(&mut make, None, small()), MASK_COLOUR_PIXEL);
        assert_eq!(drawn(&mut make, Some(1), small()), MASK_COLOUR_PIXEL);
        assert_eq!(backgrounds.current_entry_text(), "None");
    }

    /// The window's worker decodes a picked picture and fits it to the size
    /// the last loop started at; before any loop it fits nothing.
    #[test]
    fn a_picked_picture_is_decoded_and_fitted_to_the_size_it_is_given() {
        let (decoded, fitted) = decode_for_pick(BackgroundPicture::Studio, Some(small())).unwrap();
        assert!(format!("{decoded:?}").contains("width: 1280, height: 720"));
        assert_eq!(fitted.map(|(size, _)| size), Some(small()));
        let (_, fitted) = decode_for_pick(BackgroundPicture::Studio, None).unwrap();
        assert!(fitted.is_none());
    }

    /// [`render`] of 모자이크 with the background effect 이미지.
    fn picture_effect() -> RenderSettings {
        RenderSettings {
            background: BackgroundEffect::Picture,
            ..render(CoverStyle::Mosaic)
        }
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
            picture: None,
            mask_kind: garim_render::MaskKind::Dental,
        }
    }

    /// A bundled emoji as the square the reader would give.
    fn bundled_square(png: &Png) -> Square {
        let icon = eframe::icon_data::from_png_bytes(png.bytes).unwrap();
        assert_eq!(icon.width, icon.height, "{}", png.name);
        Square {
            side: icon.width,
            rgba: icon.rgba,
        }
    }

    /// A square of `side` (odd) transparent but for its centre pixel.
    fn centre_only(side: u32) -> Square {
        let mut rgba = vec![0; (side * side * 4) as usize];
        let centre = (4 * (side * side / 2)) as usize;
        rgba[centre..centre + 4].copy_from_slice(&[1, 2, 3, 255]);
        Square { side, rgba }
    }

    #[test]
    fn the_line_is_the_least_centred_opaque_disc_of_the_six_bundled_emoji() {
        let discs: Vec<f32> = EMOJI
            .iter()
            .map(|png| {
                let Square { side, rgba } = bundled_square(png);
                Artwork::new(side, rgba).unwrap().centred_opaque_disc()
            })
            .collect();
        let least = discs.iter().copied().fold(f32::INFINITY, f32::min);
        assert!((OWN_LINE - least).abs() <= 1.0 / 512.0, "{discs:?}");
        // The cat is the least, and the line is not above it.
        assert_eq!(least, discs[3], "{discs:?}");
        assert!(OWN_LINE <= least, "{discs:?}");
    }

    /// `square` made ready for an install.
    fn prepared(square: Square) -> OwnPicture {
        OwnPicture::new(square).unwrap()
    }

    #[test]
    fn the_bundled_cat_itself_does_not_cover_little() {
        let own = OwnCovers::default();
        own.install(prepared(bundled_square(&EMOJI[3])));
        assert!(!own.covers_little());
    }

    #[test]
    fn covers_little_is_true_under_the_line_and_false_at_it() {
        let own = OwnCovers::default();
        assert!(!own.covers_little(), "nothing held");
        own.install(prepared(centre_only(9)));
        assert!(own.covers_little());
        own.install(prepared(Square {
            side: 4,
            rgba: vec![255; 64],
        }));
        assert!(!own.covers_little());
    }

    #[test]
    fn each_install_is_a_new_pick_from_two_up_and_clear_empties_the_slot() {
        let own = OwnCovers::default();
        assert!(own.current().is_none() && own.tile().is_none());
        let first = own.install(prepared(centre_only(3)));
        assert_eq!(first.0.get(), 2);
        let second = own.install(prepared(centre_only(5)));
        assert_eq!(second.0.get(), 3);
        let shared = own.clone();
        let (pick, artwork) = shared.current().unwrap();
        assert_eq!(pick, second);
        assert!(artwork.draws_anything());
        let (pick, side, rgba) = shared.tile().unwrap();
        assert_eq!((pick, side), (second, 5));
        assert_eq!(&*rgba, centre_only(5).rgba.as_slice());
        shared.clear();
        assert!(own.current().is_none() && own.tile().is_none());
        assert!(!own.covers_little());
        // A pick after a clear is still new.
        assert_eq!(own.install(prepared(centre_only(3))).0.get(), 4);
    }

    /// The fallible step comes before anything is saved or installed; the
    /// install itself has no failure to report (its type says so).
    #[test]
    fn install_cannot_refuse_a_prepared_picture() {
        let own = OwnCovers::default();
        let pick: OwnPick = own.install(prepared(centre_only(3)));
        assert_eq!(own.current().map(|(held, _)| held), Some(pick));
    }

    #[test]
    fn a_square_the_renderer_refuses_is_not_a_picture() {
        let wrong = Square {
            side: 3,
            rgba: vec![255; 8],
        };
        assert!(OwnPicture::new(wrong).is_none());
        let too_large = Square {
            side: 1025,
            rgba: vec![255; 1025 * 1025 * 4],
        };
        assert!(OwnPicture::new(too_large).is_none());
    }

    /// A wholly transparent square is refused before anything is
    /// installed: the slot keeps what it held.
    #[test]
    fn a_wholly_transparent_square_is_not_a_picture() {
        let own = OwnCovers::default();
        let held = own.install(prepared(centre_only(3)));
        let clear = Square {
            side: 3,
            rgba: vec![0; 36],
        };
        assert!(OwnPicture::new(clear).is_none());
        assert_eq!(own.current().map(|(pick, _)| pick), Some(held));
        assert_eq!(own.tile().map(|(_, side, _)| side), Some(3));
    }
}
