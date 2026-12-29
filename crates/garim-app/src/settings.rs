// SPDX-License-Identifier: GPL-3.0-or-later
//! The user's settings and the file that keeps them between launches.
//!
//! The file is `settings.toml` in [`default_path`]'s directory. It holds the
//! user's choices and one thing Garim saw: that an application read Garim
//! Camera once (`guide`; no name of it, no time). Never a frame, a crop or a
//! landmark (privacy invariants, "no persistence"). No key may ever hold a path, an
//! application name or a device id either: an older build carries unknown
//! keys forward unread, so such a value would outlive the build that wrote
//! it. Every key is optional and, but for `camera`, its value is a name.
//!
//! One exception, the maintainer's decision recorded in ADR-0013's
//! "Amendment, 2026-12-03: the chosen camera is kept in the settings file as
//! its id and its listed name": the key `camera` holds the camera the user
//! chose in Settings, as a table of its `id` and its `name` as the system
//! listed it, so that it is opened again only when both still match. It is
//! written only when the user chooses a camera and removed when they choose
//! the default camera, so a file of the default camera holds no id. On
//! Linux the id is the device's path (`/dev/videoN`), so this key is the one
//! exception to "no path" as well as to "no device id". What it costs,
//! stated: the id is kept in clear and can carry the port the camera is
//! plugged into, or a serial number; the listed name can carry its owner's
//! name (a phone used as a camera is listed under the name its owner gave
//! it); the file is created with the
//! system's default mode, which on macOS and Windows leaves it in the user's
//! own profile (readable by administrators, as everything there), while on
//! Linux other local users may read it unless a directory above it is
//! private (many systems create home directories private). And a build that
//! does not know the key carries it forward on every save: after a downgrade
//! the id stays in the file until a build that knows the key chooses the
//! default camera, or the file is deleted. [`load`] does not read it;
//! [`load_camera`] does, and [`save`] writes it.
//!
//! | Key | Values (default first) |
//! | --- | --- |
//! | `style` | `mask`, `mosaic`, `emoji` |
//! | `colour` | `white`, `beige`, `pink`, `blue`, `sky`, `black` |
//! | `mask-shape` | `first`, `second` |
//! | `mosaic` | `medium`, `fine`, `coarse` |
//! | `emoji` | `grinning`, `joy`, `sunglasses`, `cat`, `dog`, `panda`, `own` (the user's own picture; its copy is a file of its own, ADR-0030) |
//! | `face-lost` | `blur`, `cover`, `freeze`, `as-is` |
//! | `margin` | `generous`, `snug`, `very-generous` |
//! | `background` | `none`, `blur`, `image` |
//! | `background-picture` | `warm-living`, `cool-living`, `warm-desk`, `blue-desk`, `warm-cafe`, `arch-cafe`, `forest-window`, `misty-lake`, `hanok-day`, `hanok-dusk`, `cream-wall`, `green-wall`, `blush-room`, `lilac-lake`, `flat-coral`, `flat-blue`, `night-amber`, `night-violet`, `pastel-glow`, `layered-waves`, `low-poly-room`, `pixel-room`, `space-window`, `underwater-window` |
//! | `language` | `system`, `id`, `de`, `en`, `es`, `fr`, `pl`, `pt-BR`, `vi`, `tr`, `ru`, `uk`, `ko`; a value this version does not know reads as `system` and is written back as `system` by the next [`save`] (written after any choice the user makes in the window); [`save_guide_done`] and [`save_update_tried`] leave it as it is |
//! | `auto-update` | `on`, `off`; a missing key reads as `on`, any other value (another string, or not a string) as `off`; read and written on every system; shown and in effect on macOS only |
//! | `guide` | `pending`, `done`; written only by [`save_guide_done`], read by [`load_guide`] |
//! | `camera` | absent (the default camera); written as a `[camera]` section holding `id = "…"` and `name = "…"`, the id non-empty, the name possibly empty, each at most 512 bytes; read from that section or from an inline table `camera = { id = "…", name = "…" }` alike |
//!
//! `language` is read once, at start, to choose the window's locale; a
//! change is used from the next start and is not part of
//! [`UserSettings::pipeline`].
//!
//! The colour is stored by name, not value, so a hand-edited file cannot
//! pick a colour the settings screen could not show as selected.
//!
//! Reading never fails. The file is parsed into a table and each key is
//! looked up on its own: a missing key gives its default silently (an older
//! file lacks newer keys, as LinuxBroadcast's `#[serde(default)]` allows);
//! a value of the wrong type or an unknown name gives the default and one
//! warning naming the key, never the value (Ruffle: "Default values are used
//! wherever an unknown or invalid value is found"). Two keys are
//! exceptions. `style = "whole-face"`, a cover style Garim does not have,
//! reads as `mosaic`, with one warning naming the key (`read_style`). Any
//! value of `auto-update` that is not `on` or `off` (another string, or not
//! a string) reads as `off`, not as its default `on`, with one warning
//! naming the key (`read_auto_update`), because an off-like hand edit must
//! not let Garim connect. A file that is not TOML, not UTF-8, or longer
//! than 64 KiB gives every default but `auto-update`, which reads as
//! `off`, and one warning. A
//! named pipe at the settings path would block
//! `load`; that is not handled.
//!
//! Writing is atomic (cargo's `write_atomic`, Zed's `atomic_write`): the
//! table goes to `settings.toml.<pid>.tmp` beside the target, opened with
//! `create_new` after removing a file of that exact name a crashed run of
//! this process id left, is synced and renamed over the target, so a crash
//! never leaves a partial file. Keys this build does not know are kept:
//! `save` re-reads the file's table and overwrites only its own keys, so an
//! older build does not drop what a newer one wrote; the one exception is
//! `face-lost-fill`, a retired key that nothing reads, which `save` removes
//! (loading writes nothing, so it stays until the next save). `camera`, a
//! key this build reads, is removed when the default camera is chosen.
//! Comments and key order are not kept; the file is not meant for hand
//! editing. The file is read
//! once, at start, and every save writes
//! the stored value back, so an edit made while Garim runs is overwritten
//! by the next save: edit it while Garim is not running. `rename` replaces a
//! symbolic link at the target, not what it points to. `load` removes temp
//! files other processes left behind; if it removes the temp file of another
//! instance saving at that moment, that save fails cleanly. Two processes
//! saving at once: the last rename wins.
//!
//! Permissions: an existing target's permissions are copied onto the new
//! file before the rename, so a file the user made read-only or private
//! stays so. That is cargo's choice (`crates/cargo-util/src/paths.rs`,
//! `write_atomic`: "get the permissions of the original file", then
//! `set_permissions` on the temp file before `persist`). Zed's
//! `atomic_write` (`crates/fs/src/fs.rs`) copies nothing: its `tempfile`
//! leaves the new file at mode 0600. Garim follows cargo, the closer case
//! (replacing a user's file in place). A first file gets the system's
//! default for a new file rather than cargo's 0600 (which comes from the
//! `tempfile` crate): setting a mode needs Unix-only code, which this module
//! does not have, and the file holds only the choices above.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::num::NonZeroU8;
use std::path::{Path, PathBuf};

use garim_capture::DeviceId;
use garim_core::{CoverMargin, CoverStyle, Covering, FaceLostSetting};
use garim_render::{
    BackgroundEffect, Bgr, EmojiChoice, MaskKind, MosaicSize, OwnPick, RenderSettings,
};
use toml::{Table, Value};

use crate::artwork::BackgroundPicture;
use crate::i18n::LanguageChoice;
use crate::keeper::CameraChoice;
use crate::pipeline;

/// The longest file read; anything longer is not a settings file.
const MAX_FILE_BYTES: u64 = 64 * 1024;

/// The key that holds the chosen camera.
const CAMERA_KEY: &str = "camera";

/// The key that says whether the guide's sentence may still be shown.
const GUIDE_KEY: &str = "guide";

/// The most bytes the stored camera's `id`, and its `name`, may each hold.
pub const MAX_CAMERA_BYTES: usize = 512;

/// What the user chose, as the application uses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserSettings {
    /// 가리는 방식; default 마스크.
    pub style: CoverStyle,
    /// 마스크 색상; the same colour is also the background effect's backdrop
    /// when its picture cannot be drawn.
    pub colour: Swatch,
    /// 모자이크 크기.
    pub mosaic: MosaicSize,
    /// 이모지.
    pub emoji: EmojiChoice,
    /// 영상에서 얼굴을 못 찾을 때.
    pub face_lost: FaceLost,
    /// 가리는 범위.
    pub margin: CoverMargin,
    /// 배경: what is drawn behind the person (ADR-0028). Stored and sent as
    /// chosen, in the main view's 배경 row or in the settings file.
    pub background: BackgroundEffect,
    /// 배경 이미지: which bundled picture the 이미지 background draws, and
    /// nothing else. Chosen on the window's picker,
    /// which the 배경 row's link 이미지 바꾸기 opens under 이미지.
    pub background_picture: BackgroundPicture,
    /// 언어: the locale of the next start.
    pub language: LanguageChoice,
    /// 자동 업데이트: whether Garim asks about a newer version by itself.
    /// Read and written on every system; shown and in effect on macOS only
    /// (`platform::auto_update`). Not part of [`UserSettings::pipeline`].
    /// A file without the key reads as on; a value that is not `on` or
    /// `off` (any other string, or not a string) reads as off.
    pub auto_update: AutoUpdate,
    /// Which of the two mask designs the health-mask style draws (ADR-0025,
    /// amendment of 2026-12-13). Read by the 마스크 style only; kept under
    /// the others.
    pub mask_shape: MaskKind,
}

impl Default for UserSettings {
    fn default() -> UserSettings {
        UserSettings {
            style: CoverStyle::Mask,
            colour: Swatch::White,
            mosaic: MosaicSize::default(),
            emoji: EmojiChoice::default(),
            face_lost: FaceLost::Blur,
            margin: CoverMargin::default(),
            background: BackgroundEffect::None,
            background_picture: BackgroundPicture::default(),
            language: LanguageChoice::default(),
            auto_update: AutoUpdate::default(),
            mask_shape: MaskKind::Dental,
        }
    }
}

impl UserSettings {
    /// What the pipeline takes. `whole_frame_picture` says whether the
    /// covers can draw the background picture
    /// (`Source::has_whole_frame_picture`). 영상을 끄기 is the whole-frame
    /// cover, a solid black frame, which draws no picture. The background is sent as
    /// stored, a picture or not: the effect has no solid choice, "none"
    /// would send the room, and the cover draws the mask colour for a
    /// picture it does not have (ADR-0028, item 5). The picture itself is
    /// decoded by the source at start. With a picture, the stored
    /// [`UserSettings::background_picture`] is the one named:
    /// [`UserSettings::pipeline_with`] its id.
    pub fn pipeline(&self, whole_frame_picture: bool) -> pipeline::Settings {
        self.pipeline_with(
            whole_frame_picture.then(|| self.background_picture.id()),
            None,
        )
    }

    /// [`UserSettings::pipeline`] with `ready`, the id of the picture the
    /// covers can draw (`None`: none). `RenderSettings::picture` names it
    /// while a picture is in use (the background effect is 이미지), and is
    /// `None` otherwise, so a change of picture while none is drawn leaves the
    /// settings equal and the loop builds nothing. `own` is the pick of the
    /// user's own picture the covers hold (`OwnCovers::current`): when the
    /// choice is the own picture the render settings name that pick, so a
    /// new pick is a change of settings and the loop builds a cover that
    /// holds it; with none held they name `OwnPick::STORED`, and the cover
    /// blurs the face. Never fails.
    pub fn pipeline_with(
        &self,
        ready: Option<NonZeroU8>,
        own: Option<OwnPick>,
    ) -> pipeline::Settings {
        let in_use = self.background == BackgroundEffect::Picture;
        let face_lost = match self.face_lost {
            FaceLost::Blur => FaceLostSetting::StrongBlur,
            FaceLost::Cover => FaceLostSetting::WholeFrameCover,
            FaceLost::Freeze => FaceLostSetting::Freeze,
            FaceLost::AsIs => FaceLostSetting::ShowAsIs,
        };
        pipeline::Settings {
            face_lost,
            margin: self.margin,
            render: RenderSettings {
                style: self.style,
                colour: self.colour.bgr(),
                mosaic: self.mosaic,
                emoji: match self.emoji {
                    EmojiChoice::Own(_) => EmojiChoice::Own(own.unwrap_or(OwnPick::STORED)),
                    bundled => bundled,
                },
                // The cover holds a frame-sized copy only for the freeze.
                keep_covered: self.face_lost == FaceLost::Freeze,
                // The health-mask hold (ADR-0004's amendment of 2026-12-05,
                // ADR-0024, ADR-0025) is on under the Mask style and no
                // other, so no other style builds a landmarker or keeps the
                // frame-sized buffer a stand needs.
                mask_hold: self.style == CoverStyle::Mask,
                background: self.background,
                picture: if in_use { ready } else { None },
                mask_kind: self.mask_shape,
            },
            covering: Covering::On,
        }
    }
}

/// The four choices of 영상에서 얼굴을 못 찾을 때 (ADR-0004).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceLost {
    /// 영상 전체를 흐리게 하기, the default.
    Blur,
    /// 영상을 끄기.
    Cover,
    /// 마지막 장면에서 멈추기: the last covered frame, for at most
    /// `garim_core::FREEZE_BOUND`, then the solid cover.
    Freeze,
    /// 그대로 보여주기.
    AsIs,
}

/// The two choices of 자동 업데이트 (ADR-0029): whether Garim asks about a
/// newer version by itself, about once a day. A press of the button on
/// 버전 asks under either.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AutoUpdate {
    /// 켜기, the default.
    #[default]
    On,
    /// 끄기: nothing is asked without a press.
    Off,
}

/// The six cover colours of ui-spec section 4, by name; their values are
/// `design/tokens.json`'s `mask-*` tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Swatch {
    /// 흰색, the default.
    White,
    /// 베이지.
    Beige,
    /// 핑크.
    Pink,
    /// 블루.
    Blue,
    /// 하늘색.
    Sky,
    /// 블랙.
    Black,
}

impl Swatch {
    /// The colour in the output's byte order.
    pub const fn bgr(self) -> Bgr {
        let [red, green, blue] = match self {
            Swatch::White => [0xf7, 0xf8, 0xf9],
            Swatch::Beige => [0xe2, 0xcf, 0xb5],
            Swatch::Pink => [0xf3, 0xbf, 0xcb],
            Swatch::Blue => [0x4c, 0x7f, 0xd6],
            Swatch::Sky => [0xa7, 0xd4, 0xf2],
            Swatch::Black => [0x26, 0x28, 0x2b],
        };
        Bgr { blue, green, red }
    }

    /// Whether the tick that marks this colour as chosen is white rather
    /// than dark: on 블루 and 블랙 only (`docs/ui-spec.md` section 4). A
    /// fixed table, not a brightness formula, so the spec's six answers
    /// cannot drift.
    pub const fn tick_is_white(self) -> bool {
        matches!(self, Swatch::Blue | Swatch::Black)
    }
}

/// `garim` under the system's local configuration directory
/// (`dirs::config_local_dir`, as Ruffle does): what Garim keeps describes
/// this machine, so it does not roam. `None` when the system names no such
/// directory.
pub fn config_dir() -> Option<PathBuf> {
    dirs::config_local_dir().map(|dir| dir.join("garim"))
}

/// `settings.toml` in [`config_dir`]. `None` when the system names no
/// configuration directory.
pub fn default_path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("settings.toml"))
}

/// The settings in the file at `path`. Never fails: see the module doc for
/// what a missing, invalid or oversized file or value gives. Also removes,
/// best effort, temp files other processes left beside it. A file that
/// exists but cannot be read as a table gives the defaults with
/// [`AutoUpdate::Off`]: it may be the user's own off-like edit
/// (`auto-update = off` without quotes is not TOML), which must not let
/// Garim connect.
pub fn load(path: &Path) -> UserSettings {
    remove_stale_temp_files(path);
    match read_table(path) {
        Ok(Some(table)) => settings_from(&table),
        Ok(None) => UserSettings::default(),
        Err(()) => {
            tracing::warn!(
                "the settings file could not be read; using the defaults, \
                 with the automatic update check off"
            );
            UserSettings {
                auto_update: AutoUpdate::Off,
                ..UserSettings::default()
            }
        }
    }
}

/// The camera chosen in the file at `path` (the key `camera`). Never fails:
/// a missing or unreadable file, or no key, gives
/// [`CameraChoice::Automatic`] silently ([`load`] has already said what is
/// wrong with a file it could not read); a value that is not a table with a
/// non-empty `id` and a `name` (which may be empty: a device's name can be),
/// each a string of at most [`MAX_CAMERA_BYTES`] bytes, gives it with one
/// warning naming only the key. Removes no temp files:
/// [`load`] does that once.
pub fn load_camera(path: &Path) -> CameraChoice {
    match read_table(path) {
        Ok(Some(table)) => camera_from(&table),
        Ok(None) | Err(()) => CameraChoice::Automatic,
    }
}

/// The `camera` key of `table`, as [`load_camera`] reads it.
fn camera_from(table: &Table) -> CameraChoice {
    let Some(value) = table.get(CAMERA_KEY) else {
        return CameraChoice::Automatic;
    };
    let read = value.as_table().and_then(|stored| {
        let text = |key: &str| {
            stored
                .get(key)
                .and_then(Value::as_str)
                .filter(|text| text.len() <= MAX_CAMERA_BYTES)
        };
        Some(CameraChoice::Chosen {
            // An id identifies the device; an empty one identifies none.
            id: DeviceId(text("id").filter(|id| !id.is_empty())?.to_owned()),
            // A name is what the system called the device, and may be empty.
            name: text("name")?.to_owned(),
        })
    });
    read.unwrap_or_else(|| {
        // The key only: the value holds a device's id and name.
        tracing::warn!(
            key = CAMERA_KEY,
            "a settings value was not recognised; using the default"
        );
        CameraChoice::Automatic
    })
}

/// Writes `settings` and `camera` to `path` atomically, creating its
/// directory (`camera` as the key `camera`, removed for
/// [`CameraChoice::Automatic`]), and keeps the keys of the existing file
/// this build does not know, but for the retired `face-lost-fill`, which it
/// removes, and the existing file's permissions. On any error the old file
/// is left as it was, no temp file is left, and the error is returned for
/// the caller to report.
pub fn save(path: &Path, settings: &UserSettings, camera: &CameraChoice) -> io::Result<()> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    };
    fs::create_dir_all(dir)?;
    let mut table = read_table(path).ok().flatten().unwrap_or_default();
    write_keys(&mut table, settings, camera);
    replace_table(path, dir, name, &table)
}

/// Replaces the file at `path` (named `name`, in the existing directory
/// `dir`) by `table` atomically, with the existing file's permissions. On
/// any error the old file is left as it was and no temp file is left.
fn replace_table(path: &Path, dir: &Path, name: &OsStr, table: &Table) -> io::Result<()> {
    let permissions = fs::metadata(path).ok().map(|it| it.permissions());
    let temp = dir.join(format!(
        "{}.{}.tmp",
        name.to_string_lossy(),
        std::process::id()
    ));
    // Only this process writes this name; a file there is from a crashed
    // run with the same process id.
    let _ = fs::remove_file(&temp);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let written = file
        .write_all(table.to_string().as_bytes())
        .and_then(|()| match permissions {
            Some(permissions) => file.set_permissions(permissions),
            None => Ok(()),
        })
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&temp, path));
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

/// Whether the guide's sentence may still be shown (key `guide`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Guide {
    /// No application has been seen reading Garim Camera yet (also: key
    /// absent, or an unknown value).
    #[default]
    Pending,
    /// One was seen once.
    Done,
}

/// The key `guide` of the file at `path`. Never fails: a missing or
/// unreadable file, or no key, gives [`Guide::Pending`] silently ([`load`]
/// has already said what is wrong with a file it could not read); a value
/// of the wrong type or an unknown name gives it with one warning naming
/// the key, never the value. Removes no temp files.
pub fn load_guide(path: &Path) -> Guide {
    match read_table(path) {
        Ok(Some(table)) => read_key(&table, GUIDE_KEY, &ALL_GUIDES, guide_name, Guide::Pending),
        Ok(None) | Err(()) => Guide::Pending,
    }
}

/// Writes `guide = "done"` into the file at `path` and nothing else: re-reads
/// the file's table, sets that one key, and replaces the file atomically as
/// [`save`] does (creating its directory, keeping the existing file's
/// permissions); with no file, the new file holds that key alone. The other
/// keys' defaults are not written, so a user who chose nothing keeps
/// following the defaults of later builds.
///
/// # Errors
///
/// As [`save`]; and [`io::ErrorKind::InvalidData`], with nothing written,
/// when the file exists but cannot be read, is longer than 64 KiB, or is
/// not UTF-8 TOML. This write happens with no action by the user, so it
/// never replaces a file the user could still repair; the user's own
/// choice in Settings does ([`save`]). On any error the old file is left
/// as it was and no temp file is left.
pub fn save_guide_done(path: &Path) -> io::Result<()> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    };
    let Ok(table) = read_table(path) else {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    };
    let mut table = table.unwrap_or_default();
    table.insert(
        GUIDE_KEY.to_owned(),
        Value::String(guide_name(Guide::Done).to_owned()),
    );
    fs::create_dir_all(dir)?;
    replace_table(path, dir, name, &table)
}

/// The key that holds the version Garim last tried to install on Windows,
/// by a press of Install or by itself. Written and read only by
/// [`save_update_tried`] and
/// [`load_update_tried`]; [`save`] keeps it as a key it does not write.
const UPDATE_TRIED_KEY: &str = "update-tried";

/// The version last tried, or skipped, on Windows (key `update-tried`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tried {
    /// No file, or no such key.
    No,
    /// The version stored.
    Version(crate::updater::Version),
    /// The key holds something that is not a version, or the file cannot
    /// be read as a settings file.
    Unreadable,
}

/// The key `update-tried` of the file at `path`. Never fails and logs
/// nothing; see [`Tried`] for what each answer means. On Windows Garim's
/// own download and start read it at start and after every store: the very
/// version stored, or an answer that cannot be read, is left to a press.
pub fn load_update_tried(path: &Path) -> Tried {
    let table = match read_table(path) {
        Ok(Some(table)) => table,
        Ok(None) => return Tried::No,
        Err(()) => return Tried::Unreadable,
    };
    match table.get(UPDATE_TRIED_KEY) {
        None => Tried::No,
        Some(Value::String(text)) => {
            crate::updater::Version::parse(text).map_or(Tried::Unreadable, Tried::Version)
        }
        Some(_) => Tried::Unreadable,
    }
}

/// Writes `update-tried = "<version>"` into the file at `path` and nothing
/// else, in [`save_guide_done`]'s way: re-reads the table, sets that one
/// key, replaces the file atomically. Written on Windows by a press of
/// Install, by Garim's own start of Setup (before it starts, then read back
/// with [`load_update_tried`]) and by a press of "Skip this version".
///
/// # Errors
///
/// As [`save_guide_done`]: [`io::ErrorKind::InvalidData`], with nothing
/// written, when the file exists but cannot be read as a settings file;
/// otherwise the error of creating the directory or replacing the file,
/// with the old file left as it was.
pub fn save_update_tried(path: &Path, version: &crate::updater::Version) -> io::Result<()> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    };
    let Ok(table) = read_table(path) else {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    };
    let mut table = table.unwrap_or_default();
    table.insert(
        UPDATE_TRIED_KEY.to_owned(),
        Value::String(version.to_string()),
    );
    fs::create_dir_all(dir)?;
    replace_table(path, dir, name, &table)
}

/// `Ok(None)` for a missing file, `Err` for one that cannot be read, is
/// longer than [`MAX_FILE_BYTES`], or is not UTF-8 TOML.
fn read_table(path: &Path) -> Result<Option<Table>, ()> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    let mut text = String::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(|_| ())?;
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(());
    }
    text.parse().map(Some).map_err(|_| ())
}

/// Each known key of `table` read on its own (`read_key`).
fn settings_from(table: &Table) -> UserSettings {
    let defaults = UserSettings::default();
    UserSettings {
        style: read_style(table, defaults.style),
        colour: read_key(table, "colour", &ALL_SWATCHES, swatch_name, defaults.colour),
        mosaic: read_key(table, "mosaic", &ALL_MOSAICS, mosaic_name, defaults.mosaic),
        emoji: read_key(table, "emoji", &ALL_EMOJI, emoji_name, defaults.emoji),
        face_lost: read_key(
            table,
            "face-lost",
            &ALL_FACE_LOST,
            face_lost_name,
            defaults.face_lost,
        ),
        margin: read_key(table, "margin", &ALL_MARGINS, margin_name, defaults.margin),
        background: read_key(
            table,
            "background",
            &ALL_BACKGROUNDS,
            background_name,
            defaults.background,
        ),
        background_picture: read_key(
            table,
            "background-picture",
            &BackgroundPicture::ALL,
            BackgroundPicture::name,
            defaults.background_picture,
        ),
        language: read_key(
            table,
            "language",
            &ALL_LANGUAGES,
            language_name,
            defaults.language,
        ),
        auto_update: read_auto_update(table, defaults.auto_update),
        mask_shape: read_key(
            table,
            "mask-shape",
            &ALL_MASK_SHAPES,
            mask_shape_name,
            defaults.mask_shape,
        ),
    }
}

/// 자동 업데이트 of `table`: `default` when the key is missing, and off,
/// with one warning naming the key, when its value is not `on` or `off`.
/// An unreadable value is off rather than the default because a hand-typed
/// `false` or `no` must not let Garim connect.
fn read_auto_update(table: &Table, default: AutoUpdate) -> AutoUpdate {
    const KEY: &str = "auto-update";
    let Some(value) = table.get(KEY) else {
        return default;
    };
    let found = value.as_str().and_then(|text| {
        ALL_AUTO_UPDATES
            .into_iter()
            .find(|it| auto_update_name(*it) == text)
    });
    found.unwrap_or_else(|| {
        tracing::warn!(
            key = KEY,
            "a settings value was not recognised; the automatic update check is off"
        );
        AutoUpdate::Off
    })
}

/// The cover style of `table`. A file that names [`WHOLE_FACE`] reads as the
/// mosaic, with one warning naming the key: its user chose a cover of the
/// whole region, and the mosaic is the offered style that covers the whole
/// region (the default, the mask, leaves the eyes and forehead visible).
/// Every other value goes by `read_key`'s rule.
fn read_style(table: &Table, default: CoverStyle) -> CoverStyle {
    if table.get("style").and_then(Value::as_str) == Some(WHOLE_FACE) {
        tracing::warn!(
            key = "style",
            "a settings value names a cover style Garim does not have; using the mosaic"
        );
        return CoverStyle::Mosaic;
    }
    read_key(table, "style", &OFFERED_STYLES, style_name, default)
}

/// The value of `key`: the one of `all` whose `name` it is; `default` when
/// the key is missing, and with one warning naming the key when its value
/// is not such a name.
fn read_key<T: Copy>(
    table: &Table,
    key: &'static str,
    all: &[T],
    name: fn(T) -> &'static str,
    default: T,
) -> T {
    let Some(value) = table.get(key) else {
        return default;
    };
    let found = value
        .as_str()
        .and_then(|text| all.iter().copied().find(|it| name(*it) == text));
    match found {
        Some(read) => read,
        None => {
            tracing::warn!(
                key,
                "a settings value was not recognised; using the default"
            );
            default
        }
    }
}

fn write_keys(table: &mut Table, settings: &UserSettings, camera: &CameraChoice) {
    match camera {
        // The default holds no id: a file of the default camera has none.
        CameraChoice::Automatic => {
            table.remove(CAMERA_KEY);
        }
        CameraChoice::Chosen { id, name } => {
            let mut stored = Table::new();
            stored.insert("id".to_owned(), Value::String(id.0.clone()));
            stored.insert("name".to_owned(), Value::String(name.clone()));
            table.insert(CAMERA_KEY.to_owned(), Value::Table(stored));
        }
    }
    // A retired key that nothing reads; as an unknown key it would otherwise
    // be carried forward for ever.
    table.remove("face-lost-fill");
    for (key, name) in [
        ("style", style_name(settings.style)),
        ("colour", swatch_name(settings.colour)),
        ("mask-shape", mask_shape_name(settings.mask_shape)),
        ("mosaic", mosaic_name(settings.mosaic)),
        ("emoji", emoji_name(settings.emoji)),
        ("face-lost", face_lost_name(settings.face_lost)),
        ("margin", margin_name(settings.margin)),
        ("background", background_name(settings.background)),
        ("background-picture", settings.background_picture.name()),
        ("language", language_name(settings.language)),
        ("auto-update", auto_update_name(settings.auto_update)),
    ] {
        table.insert(key.to_owned(), Value::String(name.to_owned()));
    }
}

/// Removes `<file name>.<pid>.tmp` files beside `path` that are not this
/// process's own; errors are ignored, as the files are only clutter.
fn remove_stale_temp_files(path: &Path) {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let prefix = format!("{}.", name.to_string_lossy());
    let own = std::process::id().to_string();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(pid) = file_name
            .to_str()
            .and_then(|it| it.strip_prefix(&prefix))
            .and_then(|it| it.strip_suffix(".tmp"))
        else {
            continue;
        };
        if pid != own && !pid.is_empty() && pid.bytes().all(|byte| byte.is_ascii_digit()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

// Each stored type's values and names. A name is read back by searching
// `ALL_*` (for the style, `OFFERED_STYLES`) through the exhaustive `*_name`
// function, so a new variant does not compile until it has a name. The test
// `every_type_lists_all_its_variants` pins each `ALL_*` array's length with
// an exhaustive match, so a variant missing from its array fails that test
// instead of loading as the default.

/// The cover styles the window offers, in its order, and the ones a
/// settings file may name.
pub(crate) const OFFERED_STYLES: [CoverStyle; 3] =
    [CoverStyle::Mask, CoverStyle::Mosaic, CoverStyle::Emoji];

/// The stored word of a cover style Garim does not have: a cover of the
/// whole face region in one colour. `read_style` reads it as the mosaic.
const WHOLE_FACE: &str = "whole-face";

/// Every variant of the style, for the tests' exhaustive count.
#[cfg(test)]
const ALL_STYLES: [CoverStyle; 3] = [CoverStyle::Mask, CoverStyle::Mosaic, CoverStyle::Emoji];

const fn style_name(style: CoverStyle) -> &'static str {
    match style {
        CoverStyle::Mask => "mask",
        CoverStyle::Mosaic => "mosaic",
        CoverStyle::Emoji => "emoji",
    }
}

const ALL_SWATCHES: [Swatch; 6] = [
    Swatch::White,
    Swatch::Beige,
    Swatch::Pink,
    Swatch::Blue,
    Swatch::Sky,
    Swatch::Black,
];

const fn swatch_name(swatch: Swatch) -> &'static str {
    match swatch {
        Swatch::White => "white",
        Swatch::Beige => "beige",
        Swatch::Pink => "pink",
        Swatch::Blue => "blue",
        Swatch::Sky => "sky",
        Swatch::Black => "black",
    }
}

const ALL_MOSAICS: [MosaicSize; 3] = [MosaicSize::Fine, MosaicSize::Medium, MosaicSize::Coarse];

const fn mosaic_name(mosaic: MosaicSize) -> &'static str {
    match mosaic {
        MosaicSize::Fine => "fine",
        MosaicSize::Medium => "medium",
        MosaicSize::Coarse => "coarse",
    }
}

// The six bundled choices and the user's own picture. The own choice is
// stored by name only (`own`), never the pick or a path: it reads back as
// `OwnPick::STORED`, and the pipeline's settings name the slot's pick
// (`pipeline_with`).
const ALL_EMOJI: [EmojiChoice; 7] = [
    EmojiChoice::Grinning,
    EmojiChoice::Joy,
    EmojiChoice::Sunglasses,
    EmojiChoice::Cat,
    EmojiChoice::Dog,
    EmojiChoice::Panda,
    EmojiChoice::Own(OwnPick::STORED),
];

const fn emoji_name(emoji: EmojiChoice) -> &'static str {
    match emoji {
        EmojiChoice::Grinning => "grinning",
        EmojiChoice::Joy => "joy",
        EmojiChoice::Sunglasses => "sunglasses",
        EmojiChoice::Cat => "cat",
        EmojiChoice::Dog => "dog",
        EmojiChoice::Panda => "panda",
        EmojiChoice::Own(_) => "own",
    }
}

const ALL_FACE_LOST: [FaceLost; 4] = [
    FaceLost::Blur,
    FaceLost::Cover,
    FaceLost::Freeze,
    FaceLost::AsIs,
];

const fn face_lost_name(face_lost: FaceLost) -> &'static str {
    match face_lost {
        FaceLost::Blur => "blur",
        FaceLost::Cover => "cover",
        FaceLost::Freeze => "freeze",
        FaceLost::AsIs => "as-is",
    }
}

const ALL_MARGINS: [CoverMargin; 3] = [
    CoverMargin::Snug,
    CoverMargin::Generous,
    CoverMargin::VeryGenerous,
];

const fn margin_name(margin: CoverMargin) -> &'static str {
    match margin {
        CoverMargin::Snug => "snug",
        CoverMargin::Generous => "generous",
        CoverMargin::VeryGenerous => "very-generous",
    }
}

const ALL_BACKGROUNDS: [BackgroundEffect; 3] = [
    BackgroundEffect::None,
    BackgroundEffect::Blur,
    BackgroundEffect::Picture,
];

const fn background_name(background: BackgroundEffect) -> &'static str {
    match background {
        BackgroundEffect::None => "none",
        BackgroundEffect::Blur => "blur",
        BackgroundEffect::Picture => "image",
    }
}

/// `System`, then [`crate::i18n::Locale::SHIPPED`]'s languages in its
/// order (a test holds the two together).
const ALL_LANGUAGES: [LanguageChoice; 13] = [
    LanguageChoice::System,
    LanguageChoice::Id,
    LanguageChoice::De,
    LanguageChoice::En,
    LanguageChoice::Es,
    LanguageChoice::Fr,
    LanguageChoice::Pl,
    LanguageChoice::PtBr,
    LanguageChoice::Vi,
    LanguageChoice::Tr,
    LanguageChoice::Ru,
    LanguageChoice::Uk,
    LanguageChoice::Ko,
];

/// A fixed language is stored by its tag.
const fn language_name(language: LanguageChoice) -> &'static str {
    match language.locale() {
        None => "system",
        Some(locale) => locale.tag(),
    }
}

const ALL_AUTO_UPDATES: [AutoUpdate; 2] = [AutoUpdate::On, AutoUpdate::Off];

const fn auto_update_name(auto_update: AutoUpdate) -> &'static str {
    match auto_update {
        AutoUpdate::On => "on",
        AutoUpdate::Off => "off",
    }
}

/// The two mask designs in the order the window shows them: the first, the
/// second. The first is [`MaskKind`]'s default, what a file without the
/// key `mask-shape` reads as.
pub const ALL_MASK_SHAPES: [MaskKind; 2] = [MaskKind::Dental, MaskKind::ThreePanel];

/// The file's word for `shape`: its position in the window, since the file
/// is text the user opens and the designs have no name. The words are
/// positions, so a new shape is appended to [`ALL_MASK_SHAPES`] and given
/// the next word here, never inserted: an installed user's `first` must
/// stay the shape drawn today.
const fn mask_shape_name(shape: MaskKind) -> &'static str {
    match shape {
        MaskKind::Dental => "first",
        MaskKind::ThreePanel => "second",
    }
}

const ALL_GUIDES: [Guide; 2] = [Guide::Pending, Guide::Done];

const fn guide_name(guide: Guide) -> &'static str {
    match guide {
        Guide::Pending => "pending",
        Guide::Done => "done",
    }
}

#[cfg(test)]
mod tests;
