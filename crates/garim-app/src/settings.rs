// SPDX-License-Identifier: GPL-3.0-or-later
//! The user's settings and the file that keeps them between launches.
//!
//! The file is `settings.toml` in [`default_path`]'s directory. It holds the
//! user's choices and nothing else: never a frame, a crop, a landmark, an
//! application name or a device id (privacy invariants, "no persistence").
//! Every key is optional and its value is a name:
//!
//! | Key | Values (default first) |
//! | --- | --- |
//! | `style` | `mask`, `whole-face`, `mosaic`, `emoji` |
//! | `colour` | `white`, `beige`, `pink`, `blue`, `sky`, `black` |
//! | `mosaic` | `medium`, `fine`, `coarse` |
//! | `emoji` | `grinning`, `joy`, `sunglasses`, `cat`, `dog`, `panda` |
//! | `face-lost` | `blur`, `cover`, `as-is` |
//! | `face-lost-fill` | `solid`, `image` |
//! | `margin` | `generous`, `snug`, `very-generous` |
//!
//! The colour is stored by name, not value, so a hand-edited file cannot
//! pick a colour the settings screen could not show as selected.
//!
//! Reading never fails. The file is parsed into a table and each key is
//! looked up on its own: a missing key gives its default silently (an older
//! file lacks newer keys, as LinuxBroadcast's `#[serde(default)]` allows);
//! a value of the wrong type or an unknown name gives the default and one
//! warning naming the key, never the value (Ruffle: "Default values are used
//! wherever an unknown or invalid value is found"). A file that is not TOML,
//! not UTF-8, or longer than 64 KiB gives every default and one warning.
//!
//! Writing is atomic (cargo's `write_atomic`, Zed's `atomic_write`): the
//! table goes to `settings.toml.<pid>.tmp` beside the target, opened with
//! `create_new`, is synced and renamed over the target, so a crash never
//! leaves a partial file. Keys this build does not know are kept: `save`
//! re-reads the file's table and overwrites only its own keys, so an older
//! build does not drop what a newer one wrote. Comments and key order are
//! not kept; the file is not meant for hand editing. `rename` replaces a
//! symbolic link at the target, not what it points to. `load` removes
//! temp files other processes left behind; if it removes the temp file of
//! another instance saving at that moment, that save fails cleanly.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use garim_core::{CoverMargin, CoverStyle, FaceLostSetting, WholeFrameFill};
use garim_render::{Bgr, EmojiChoice, MosaicSize, RenderSettings};
use toml::{Table, Value};

use crate::pipeline;

/// The longest file read; anything longer is not a settings file.
const MAX_FILE_BYTES: u64 = 64 * 1024;

/// What the user chose, as the application uses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserSettings {
    /// 가리는 방식; default 마스크.
    pub style: CoverStyle,
    /// 마스크 색 and 가림 색 (one choice for both, ui-spec section 4).
    pub colour: Swatch,
    /// 모자이크 크기.
    pub mosaic: MosaicSize,
    /// 이모지.
    pub emoji: EmojiChoice,
    /// 영상에서 얼굴을 못 찾을 때. For a whole-frame cover only the choice
    /// counts: its fill is always [`UserSettings::face_lost_fill`].
    pub face_lost: FaceLostSetting,
    /// 가릴 화면: the whole-frame cover's fill, kept while another
    /// face-lost setting is chosen so it survives a switch away and back.
    pub face_lost_fill: WholeFrameFill,
    /// 가리는 범위.
    pub margin: CoverMargin,
}

impl Default for UserSettings {
    fn default() -> UserSettings {
        UserSettings {
            style: CoverStyle::Mask,
            colour: Swatch::White,
            mosaic: MosaicSize::default(),
            emoji: EmojiChoice::default(),
            face_lost: FaceLostSetting::default(),
            face_lost_fill: WholeFrameFill::default(),
            margin: CoverMargin::default(),
        }
    }
}

impl UserSettings {
    /// What the pipeline takes. A whole-frame cover gets
    /// [`UserSettings::face_lost_fill`].
    pub fn pipeline(&self) -> pipeline::Settings {
        pipeline::Settings {
            face_lost: self.face_lost_with_fill(),
            margin: self.margin,
            render: RenderSettings {
                style: self.style,
                colour: self.colour.bgr(),
                mosaic: self.mosaic,
                emoji: self.emoji,
            },
        }
    }

    fn face_lost_with_fill(&self) -> FaceLostSetting {
        match self.face_lost {
            FaceLostSetting::WholeFrameCover(_) => {
                FaceLostSetting::WholeFrameCover(self.face_lost_fill)
            }
            other => other,
        }
    }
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
}

/// `settings.toml` in `garim` under the system's local configuration
/// directory (`dirs::config_local_dir`, as Ruffle does): the settings
/// describe this machine, so they do not roam. `None` when the system
/// names no such directory.
pub fn default_path() -> Option<PathBuf> {
    dirs::config_local_dir().map(|dir| dir.join("garim").join("settings.toml"))
}

/// The settings in the file at `path`. Never fails: see the module doc for
/// what a missing, invalid or oversized file or value gives. Also removes,
/// best effort, temp files other processes left beside it.
pub fn load(path: &Path) -> UserSettings {
    remove_stale_temp_files(path);
    let table = match read_table(path) {
        Ok(Some(table)) => table,
        Ok(None) => return UserSettings::default(),
        Err(()) => {
            tracing::warn!("the settings file could not be read; using the defaults");
            return UserSettings::default();
        }
    };
    settings_from(&table)
}

/// Each known key of `table` read on its own (`read_key`).
fn settings_from(table: &Table) -> UserSettings {
    let defaults = UserSettings::default();
    let face_lost_fill = read_key(table, "face-lost-fill", fill_from, defaults.face_lost_fill);
    let face_lost = match read_key(table, "face-lost", face_lost_from, FaceLostKind::Blur) {
        FaceLostKind::Blur => FaceLostSetting::StrongBlur,
        FaceLostKind::Cover => FaceLostSetting::WholeFrameCover(face_lost_fill),
        FaceLostKind::AsIs => FaceLostSetting::ShowAsIs,
    };
    UserSettings {
        style: read_key(table, "style", style_from, defaults.style),
        colour: read_key(table, "colour", swatch_from, defaults.colour),
        mosaic: read_key(table, "mosaic", mosaic_from, defaults.mosaic),
        emoji: read_key(table, "emoji", emoji_from, defaults.emoji),
        face_lost,
        face_lost_fill,
        margin: read_key(table, "margin", margin_from, defaults.margin),
    }
}

/// Writes `settings` to `path` atomically, creating its directory, and
/// keeps the keys of the existing file this build does not know. On any
/// error the old file is left as it was, no temp file is left, and the
/// error is returned for the caller to report.
pub fn save(path: &Path, settings: &UserSettings) -> io::Result<()> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    };
    fs::create_dir_all(dir)?;
    let mut table = read_table(path).ok().flatten().unwrap_or_default();
    write_keys(&mut table, settings);
    let temp = dir.join(format!(
        "{}.{}.tmp",
        name.to_string_lossy(),
        std::process::id()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let written = file
        .write_all(table.to_string().as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&temp, path));
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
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

/// The value of `key` mapped by `from`; `default` when the key is missing,
/// and with one warning naming the key when its value is not a known name.
fn read_key<T>(table: &Table, key: &'static str, from: fn(&str) -> Option<T>, default: T) -> T {
    let Some(value) = table.get(key) else {
        return default;
    };
    match value.as_str().and_then(from) {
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

fn write_keys(table: &mut Table, settings: &UserSettings) {
    let face_lost = match settings.face_lost {
        FaceLostSetting::StrongBlur => "blur",
        FaceLostSetting::WholeFrameCover(_) => "cover",
        FaceLostSetting::ShowAsIs => "as-is",
    };
    for (key, name) in [
        ("style", style_name(settings.style)),
        ("colour", swatch_name(settings.colour)),
        ("mosaic", mosaic_name(settings.mosaic)),
        ("emoji", emoji_name(settings.emoji)),
        ("face-lost", face_lost),
        ("face-lost-fill", fill_name(settings.face_lost_fill)),
        ("margin", margin_name(settings.margin)),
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

/// The three choices of 영상에서 얼굴을 못 찾을 때, without the fill.
enum FaceLostKind {
    Blur,
    Cover,
    AsIs,
}

// Each type's names, one function each way. The `*_name` functions match
// exhaustively, so a new variant does not compile until it has a name.

const fn style_name(style: CoverStyle) -> &'static str {
    match style {
        CoverStyle::Mask => "mask",
        CoverStyle::WholeFace => "whole-face",
        CoverStyle::Mosaic => "mosaic",
        CoverStyle::Emoji => "emoji",
    }
}

fn style_from(name: &str) -> Option<CoverStyle> {
    Some(match name {
        "mask" => CoverStyle::Mask,
        "whole-face" => CoverStyle::WholeFace,
        "mosaic" => CoverStyle::Mosaic,
        "emoji" => CoverStyle::Emoji,
        _ => return None,
    })
}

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

fn swatch_from(name: &str) -> Option<Swatch> {
    Some(match name {
        "white" => Swatch::White,
        "beige" => Swatch::Beige,
        "pink" => Swatch::Pink,
        "blue" => Swatch::Blue,
        "sky" => Swatch::Sky,
        "black" => Swatch::Black,
        _ => return None,
    })
}

const fn mosaic_name(mosaic: MosaicSize) -> &'static str {
    match mosaic {
        MosaicSize::Fine => "fine",
        MosaicSize::Medium => "medium",
        MosaicSize::Coarse => "coarse",
    }
}

fn mosaic_from(name: &str) -> Option<MosaicSize> {
    Some(match name {
        "fine" => MosaicSize::Fine,
        "medium" => MosaicSize::Medium,
        "coarse" => MosaicSize::Coarse,
        _ => return None,
    })
}

const fn emoji_name(emoji: EmojiChoice) -> &'static str {
    match emoji {
        EmojiChoice::Grinning => "grinning",
        EmojiChoice::Joy => "joy",
        EmojiChoice::Sunglasses => "sunglasses",
        EmojiChoice::Cat => "cat",
        EmojiChoice::Dog => "dog",
        EmojiChoice::Panda => "panda",
    }
}

fn emoji_from(name: &str) -> Option<EmojiChoice> {
    Some(match name {
        "grinning" => EmojiChoice::Grinning,
        "joy" => EmojiChoice::Joy,
        "sunglasses" => EmojiChoice::Sunglasses,
        "cat" => EmojiChoice::Cat,
        "dog" => EmojiChoice::Dog,
        "panda" => EmojiChoice::Panda,
        _ => return None,
    })
}

fn face_lost_from(name: &str) -> Option<FaceLostKind> {
    Some(match name {
        "blur" => FaceLostKind::Blur,
        "cover" => FaceLostKind::Cover,
        "as-is" => FaceLostKind::AsIs,
        _ => return None,
    })
}

const fn fill_name(fill: WholeFrameFill) -> &'static str {
    match fill {
        WholeFrameFill::Solid => "solid",
        WholeFrameFill::Image => "image",
    }
}

fn fill_from(name: &str) -> Option<WholeFrameFill> {
    Some(match name {
        "solid" => WholeFrameFill::Solid,
        "image" => WholeFrameFill::Image,
        _ => return None,
    })
}

const fn margin_name(margin: CoverMargin) -> &'static str {
    match margin {
        CoverMargin::Snug => "snug",
        CoverMargin::Generous => "generous",
        CoverMargin::VeryGenerous => "very-generous",
    }
}

fn margin_from(name: &str) -> Option<CoverMargin> {
    Some(match name {
        "snug" => CoverMargin::Snug,
        "generous" => CoverMargin::Generous,
        "very-generous" => CoverMargin::VeryGenerous,
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
