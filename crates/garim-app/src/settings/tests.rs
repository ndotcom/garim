// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the settings file. Every file lives under a unique directory in
//! the system's temp directory, removed by [`Scratch`]; no test touches the
//! real configuration directory.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use proptest::prelude::*;

use super::*;
use crate::i18n::{LanguageChoice, Locale};
use crate::test_log::warnings_during;
use garim_capture::DeviceId;

/// [`super::save`] with the default camera, which writes no `camera` key:
/// what the tests that are not about the camera save.
fn save(path: &Path, settings: &UserSettings) -> io::Result<()> {
    super::save(path, settings, &CameraChoice::Automatic)
}

/// A unique directory, removed with everything in it when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "garim-settings-test-{}-{unique}-{name}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("settings.toml")
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        #[cfg(unix)]
        make_writable(&self.0);
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(unix)]
fn make_writable(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o755));
}

fn table_of(path: &Path) -> toml::Table {
    fs::read_to_string(path).unwrap().parse().unwrap()
}

/// Settings with every key away from its default.
fn all_changed() -> UserSettings {
    UserSettings {
        style: CoverStyle::Emoji,
        colour: Swatch::Blue,
        mosaic: MosaicSize::Coarse,
        emoji: EmojiChoice::Panda,
        face_lost: FaceLost::Cover,
        margin: CoverMargin::VeryGenerous,
        background: BackgroundEffect::Blur,
        background_picture: BackgroundPicture::UnderwaterWindow,
        language: LanguageChoice::Ko,
        auto_update: AutoUpdate::Off,
        mask_shape: MaskKind::ThreePanel,
    }
}

#[test]
fn missing_file_gives_defaults() {
    let scratch = Scratch::new("missing");
    let (settings, warnings) = warnings_during(|| load(&scratch.file()));
    assert_eq!(settings, UserSettings::default());
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn an_empty_file_gives_defaults() {
    let scratch = Scratch::new("empty");
    fs::write(scratch.file(), "").unwrap();
    assert_eq!(load(&scratch.file()), UserSettings::default());
}

#[test]
fn the_defaults_are_the_ones_the_spec_names() {
    let defaults = UserSettings::default();
    assert_eq!(defaults.style, CoverStyle::Mask);
    assert_eq!(defaults.colour, Swatch::White);
    assert_eq!(defaults.mosaic, MosaicSize::Medium);
    assert_eq!(defaults.emoji, EmojiChoice::Grinning);
    assert_eq!(defaults.face_lost, FaceLost::Blur);
    assert_eq!(defaults.margin, CoverMargin::Generous);
    assert_eq!(defaults.background, BackgroundEffect::None);
    assert_eq!(defaults.language, LanguageChoice::System);
    assert_eq!(defaults.mask_shape, MaskKind::Dental);
}

#[test]
fn invalid_toml_gives_defaults_and_one_warning() {
    let scratch = Scratch::new("invalid-toml");
    fs::write(scratch.file(), "style = \"emoji\"\nthis is not toml [[").unwrap();
    let (settings, warnings) = warnings_during(|| load(&scratch.file()));
    assert_eq!(settings, unreadable_file_settings());
    assert_eq!(warnings.len(), 1, "{warnings:?}");
}

#[test]
fn an_oversized_file_gives_defaults() {
    let scratch = Scratch::new("oversized");
    // Valid TOML, a valid key first, then padding past 64 KiB.
    let text = format!("style = \"emoji\"\n# {}\n", "x".repeat(64 * 1024));
    fs::write(scratch.file(), text).unwrap();
    let (settings, warnings) = warnings_during(|| load(&scratch.file()));
    assert_eq!(settings, unreadable_file_settings());
    assert_eq!(warnings.len(), 1, "{warnings:?}");
}

#[test]
fn invalid_value_falls_back_per_key() {
    let scratch = Scratch::new("invalid-value");
    fs::write(
        scratch.file(),
        "style = \"emoji\"\ncolour = \"chartreuse\"\nmargin = \"snug\"\n",
    )
    .unwrap();
    let (settings, warnings) = warnings_during(|| load(&scratch.file()));
    assert_eq!(settings.style, CoverStyle::Emoji);
    assert_eq!(settings.colour, Swatch::White);
    assert_eq!(settings.margin, CoverMargin::Snug);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
}

#[test]
fn a_stored_whole_face_reads_as_mosaic_with_one_warning() {
    let scratch = Scratch::new("whole-face");
    fs::write(
        scratch.file(),
        "style = \"whole-face\"\ncolour = \"blue\"\nmosaic = \"coarse\"\n\
         emoji = \"panda\"\nface-lost = \"cover\"\n\
         margin = \"very-generous\"\nbackground = \"blur\"\nbackground-picture = \"underwater-window\"\n\
         language = \"ko\"\nauto-update = \"off\"\nmask-shape = \"second\"\n",
    )
    .unwrap();
    let (settings, warnings) = warnings_during(|| load(&scratch.file()));
    let expected = UserSettings {
        style: CoverStyle::Mosaic,
        ..all_changed()
    };
    assert_eq!(settings, expected);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("style"), "{warnings:?}");
    assert!(!warnings[0].contains("whole-face"), "{warnings:?}");
}

/// The named case for `whole-face` does not widen the general rule: any
/// other unknown style still reads as the default.
#[test]
fn an_unknown_style_still_reads_as_the_default_with_one_warning() {
    let scratch = Scratch::new("unknown-style");
    fs::write(scratch.file(), "style = \"full\"\nmargin = \"snug\"\n").unwrap();
    let (settings, warnings) = warnings_during(|| load(&scratch.file()));
    assert_eq!(settings.style, CoverStyle::Mask);
    assert_eq!(settings.margin, CoverMargin::Snug);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("style"), "{warnings:?}");
}

#[test]
fn wrong_type_value_falls_back_per_key() {
    let scratch = Scratch::new("wrong-type");
    fs::write(
        scratch.file(),
        "colour = 3\nstyle = {}\nmosaic = \"fine\"\nemoji = [\"cat\"]\n",
    )
    .unwrap();
    let (settings, warnings) = warnings_during(|| load(&scratch.file()));
    assert_eq!(settings.colour, Swatch::White);
    assert_eq!(settings.style, CoverStyle::Mask);
    assert_eq!(settings.emoji, EmojiChoice::Grinning);
    assert_eq!(settings.mosaic, MosaicSize::Fine);
    assert_eq!(warnings.len(), 3, "{warnings:?}");
}

#[test]
fn warning_names_key_not_value() {
    let scratch = Scratch::new("warning");
    fs::write(scratch.file(), "colour = \"secret-value-7f3a\"\n").unwrap();
    let (_, warnings) = warnings_during(|| load(&scratch.file()));
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("colour"), "{warnings:?}");
    assert!(!warnings[0].contains("secret-value-7f3a"), "{warnings:?}");
}

#[test]
fn unknown_keys_are_ignored() {
    let scratch = Scratch::new("unknown-ignored");
    fs::write(
        scratch.file(),
        "from-a-newer-build = 4\n[section]\nx = 1\nstyle = \"mosaic\"\n",
    )
    .unwrap();
    // `style` above is inside `[section]`, so it is not the top-level key.
    let (settings, warnings) = warnings_during(|| load(&scratch.file()));
    assert_eq!(settings, UserSettings::default());
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn unknown_keys_survive_a_save() {
    let scratch = Scratch::new("unknown-kept");
    fs::write(
        scratch.file(),
        "from-a-newer-build = 4\nguide = \"done\"\nstyle = \"mosaic\"\n[section]\nx = 1\n",
    )
    .unwrap();
    save(&scratch.file(), &all_changed()).unwrap();
    let table = table_of(&scratch.file());
    assert_eq!(table["from-a-newer-build"].as_integer(), Some(4));
    assert_eq!(table["guide"].as_str(), Some("done"));
    assert_eq!(table["section"]["x"].as_integer(), Some(1));
    assert_eq!(table["style"].as_str(), Some("emoji"));
    assert_eq!(table["language"].as_str(), Some("ko"));
    assert_eq!(
        table["background-picture"].as_str(),
        Some("underwater-window")
    );
    assert_eq!(load(&scratch.file()), all_changed());
}

/// `face-lost-fill` is a retired key that nothing reads, whatever its value
/// (a string, a table, an array), and loading writes nothing;
/// `save_guide_done` leaves it, and the next `save` drops it and keeps
/// every other key.
#[test]
fn an_old_face_lost_fill_key_changes_nothing_and_the_next_save_drops_it() {
    let rest = "style = \"emoji\"\ncolour = \"blue\"\nface-lost = \"cover\"\n\
                margin = \"snug\"\nbackground = \"image\"\nfuture-key = \"x\"\n";
    for value in ["\"image\"", "\"bogus\"", "{ a = 1 }", "[1]"] {
        let scratch = Scratch::new("old-fill");
        fs::write(scratch.file(), rest).unwrap();
        let without = load(&scratch.file());
        let text = format!("face-lost-fill = {value}\n{rest}");
        let stored = text.parse::<toml::Table>().unwrap()["face-lost-fill"].clone();
        fs::write(scratch.file(), &text).unwrap();
        let (loaded, warnings) = warnings_during(|| load(&scratch.file()));
        assert_eq!(loaded, without, "{value}");
        assert!(warnings.is_empty(), "{value}: {warnings:?}");
        assert_eq!(
            fs::read(scratch.file()).unwrap(),
            text.as_bytes(),
            "{value}"
        );
        save_guide_done(&scratch.file()).unwrap();
        let before = table_of(&scratch.file());
        assert_eq!(before.get("face-lost-fill"), Some(&stored), "{value}");
        save(&scratch.file(), &loaded).unwrap();
        let after = table_of(&scratch.file());
        assert!(after.get("face-lost-fill").is_none(), "{value}: {after:?}");
        for (key, kept) in before.iter().filter(|(key, _)| *key != "face-lost-fill") {
            assert_eq!(after.get(key), Some(kept), "{value}: {key}");
        }
        assert_eq!(load(&scratch.file()), loaded, "{value}");
    }
}

#[test]
fn save_over_an_unparseable_file_writes_the_known_keys() {
    let scratch = Scratch::new("unparseable");
    fs::write(scratch.file(), "not toml [[").unwrap();
    save(&scratch.file(), &all_changed()).unwrap();
    assert_eq!(table_of(&scratch.file()).len(), 11);
    assert_eq!(load(&scratch.file()), all_changed());
}

/// The number of variants of each type, pinned by exhaustive matches: a new
/// variant does not compile here until its count is raised, and then
/// `every_type_lists_all_its_variants` fails until the type's `ALL_*` array
/// in `settings.rs` lists it too, so no variant can load as the default.
fn variant_counts() -> [(usize, usize); 13] {
    let style = |it: CoverStyle| match it {
        CoverStyle::Mask | CoverStyle::Mosaic | CoverStyle::Emoji => 3,
    };
    let swatch = |it: Swatch| match it {
        Swatch::White
        | Swatch::Beige
        | Swatch::Pink
        | Swatch::Blue
        | Swatch::Sky
        | Swatch::Black => 6,
    };
    let mosaic = |it: MosaicSize| match it {
        MosaicSize::Fine | MosaicSize::Medium | MosaicSize::Coarse => 3,
    };
    let emoji = |it: EmojiChoice| match it {
        EmojiChoice::Grinning
        | EmojiChoice::Joy
        | EmojiChoice::Sunglasses
        | EmojiChoice::Cat
        | EmojiChoice::Dog
        | EmojiChoice::Panda
        | EmojiChoice::Own(_) => 7,
    };
    let face_lost = |it: FaceLost| match it {
        FaceLost::Blur | FaceLost::Cover | FaceLost::Freeze | FaceLost::AsIs => 4,
    };
    let margin = |it: CoverMargin| match it {
        CoverMargin::Snug | CoverMargin::Generous | CoverMargin::VeryGenerous => 3,
    };
    let background = |it: BackgroundEffect| match it {
        BackgroundEffect::None | BackgroundEffect::Blur | BackgroundEffect::Picture => 3,
    };
    let picture = |it: BackgroundPicture| match it {
        BackgroundPicture::WarmLiving
        | BackgroundPicture::CoolLiving
        | BackgroundPicture::WarmDesk
        | BackgroundPicture::BlueDesk
        | BackgroundPicture::WarmCafe
        | BackgroundPicture::ArchCafe
        | BackgroundPicture::ForestWindow
        | BackgroundPicture::MistyLake
        | BackgroundPicture::HanokDay
        | BackgroundPicture::HanokDusk
        | BackgroundPicture::CreamWall
        | BackgroundPicture::GreenWall
        | BackgroundPicture::BlushRoom
        | BackgroundPicture::LilacLake
        | BackgroundPicture::FlatCoral
        | BackgroundPicture::FlatBlue
        | BackgroundPicture::NightAmber
        | BackgroundPicture::NightViolet
        | BackgroundPicture::PastelGlow
        | BackgroundPicture::LayeredWaves
        | BackgroundPicture::LowPolyRoom
        | BackgroundPicture::PixelRoom
        | BackgroundPicture::SpaceWindow
        | BackgroundPicture::UnderwaterWindow => 24,
    };
    let language = |it: LanguageChoice| match it {
        LanguageChoice::System
        | LanguageChoice::En
        | LanguageChoice::Ko
        | LanguageChoice::De
        | LanguageChoice::Fr
        | LanguageChoice::Es
        | LanguageChoice::PtBr
        | LanguageChoice::Pl
        | LanguageChoice::Tr
        | LanguageChoice::Id
        | LanguageChoice::Ru
        | LanguageChoice::Uk
        | LanguageChoice::Ja => 13,
    };
    let guide = |it: Guide| match it {
        Guide::Pending | Guide::Done => 2,
    };
    let auto_update = |it: AutoUpdate| match it {
        AutoUpdate::On | AutoUpdate::Off => 2,
    };
    let mask_shape = |it: MaskKind| match it {
        MaskKind::Dental | MaskKind::ThreePanel => 2,
    };
    // `FaceLostSetting` is not stored, but `pipeline()` maps `FaceLost` onto
    // it, so a new face-lost variant in the core must be mapped there too.
    let face_lost_setting = |it: FaceLostSetting| match it {
        FaceLostSetting::StrongBlur
        | FaceLostSetting::WholeFrameCover
        | FaceLostSetting::ShowAsIs
        | FaceLostSetting::Freeze => 4,
    };
    [
        (style(ALL_STYLES[0]), ALL_STYLES.len()),
        (swatch(ALL_SWATCHES[0]), ALL_SWATCHES.len()),
        (mosaic(ALL_MOSAICS[0]), ALL_MOSAICS.len()),
        (emoji(ALL_EMOJI[0]), ALL_EMOJI.len()),
        (face_lost(ALL_FACE_LOST[0]), ALL_FACE_LOST.len()),
        (margin(ALL_MARGINS[0]), ALL_MARGINS.len()),
        (background(ALL_BACKGROUNDS[0]), ALL_BACKGROUNDS.len()),
        (
            picture(BackgroundPicture::ALL[0]),
            BackgroundPicture::ALL.len(),
        ),
        (language(ALL_LANGUAGES[0]), ALL_LANGUAGES.len()),
        (guide(ALL_GUIDES[0]), ALL_GUIDES.len()),
        (auto_update(ALL_AUTO_UPDATES[0]), ALL_AUTO_UPDATES.len()),
        (mask_shape(ALL_MASK_SHAPES[0]), ALL_MASK_SHAPES.len()),
        (
            face_lost_setting(FaceLostSetting::StrongBlur),
            ALL_FACE_LOST.len(),
        ),
    ]
}

#[test]
fn every_type_lists_all_its_variants() {
    for (index, (count, listed)) in variant_counts().into_iter().enumerate() {
        assert_eq!(count, listed, "type {index}");
    }
    // No array lists a variant twice, which would hide a missing one.
    fn distinct<T: PartialEq>(all: &[T]) -> bool {
        all.iter()
            .enumerate()
            .all(|(i, it)| all.iter().skip(i + 1).all(|other| other != it))
    }
    assert!(distinct(&ALL_STYLES));
    assert!(distinct(&ALL_SWATCHES));
    assert!(distinct(&ALL_MOSAICS));
    assert!(distinct(&ALL_EMOJI));
    assert!(distinct(&ALL_FACE_LOST));
    assert!(distinct(&ALL_MARGINS));
    assert!(distinct(&ALL_BACKGROUNDS));
    assert!(distinct(&BackgroundPicture::ALL));
    assert!(distinct(&ALL_LANGUAGES));
    assert!(distinct(&ALL_GUIDES));
    assert!(distinct(&ALL_AUTO_UPDATES));
    assert!(distinct(&ALL_MASK_SHAPES));
}

/// Every combination of every key's values (the styles a file may name),
/// with the background picture and the mask shape at their defaults: each
/// key is written and read on its own, so neither is multiplied in;
/// `every_background_picture_round_trips` and
/// `the_mask_shape_round_trips_through_the_file` take each value alone.
fn every_combination() -> Vec<UserSettings> {
    let mut all = Vec::new();
    for style in OFFERED_STYLES {
        for colour in ALL_SWATCHES {
            for mosaic in ALL_MOSAICS {
                for emoji in ALL_EMOJI {
                    for face_lost in ALL_FACE_LOST {
                        for margin in ALL_MARGINS {
                            for background in ALL_BACKGROUNDS {
                                for language in ALL_LANGUAGES {
                                    for auto_update in ALL_AUTO_UPDATES {
                                        all.push(UserSettings {
                                            style,
                                            colour,
                                            mosaic,
                                            emoji,
                                            face_lost,
                                            margin,
                                            background,
                                            background_picture: BackgroundPicture::default(),
                                            language,
                                            auto_update,
                                            mask_shape: MaskKind::default(),
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    all
}

#[test]
fn every_value_round_trips() {
    // Every combination through the file's text form, in memory: a save
    // syncs to disk, which for all of them takes minutes on macOS.
    let all = every_combination();
    assert_eq!(
        all.len(),
        3 * 6 * 3 * 7 * 4 * 3 * 3 * ALL_LANGUAGES.len() * 2
    );
    for settings in all {
        assert_eq!(settings_from(&text_form(&settings)), settings);
    }
    // And every value of every key through the file itself; the background
    // picture takes six of its values here, and every one in
    // `every_background_picture_round_trips`.
    let scratch = Scratch::new("round-trip");
    for step in 0..6 {
        let settings = UserSettings {
            style: OFFERED_STYLES[step % OFFERED_STYLES.len()],
            colour: ALL_SWATCHES[step],
            mosaic: ALL_MOSAICS[step % ALL_MOSAICS.len()],
            emoji: ALL_EMOJI[step],
            face_lost: ALL_FACE_LOST[step % ALL_FACE_LOST.len()],
            margin: ALL_MARGINS[step % ALL_MARGINS.len()],
            background: ALL_BACKGROUNDS[step % ALL_BACKGROUNDS.len()],
            background_picture: BackgroundPicture::ALL[step],
            language: ALL_LANGUAGES[step % ALL_LANGUAGES.len()],
            auto_update: ALL_AUTO_UPDATES[step % ALL_AUTO_UPDATES.len()],
            mask_shape: ALL_MASK_SHAPES[step % ALL_MASK_SHAPES.len()],
        };
        save(&scratch.file(), &settings).unwrap();
        assert_eq!(load(&scratch.file()), settings);
    }
}
/// The table `save` writes for `settings` into an empty file, after a trip
/// through its text.
fn text_form(settings: &UserSettings) -> toml::Table {
    let mut table = toml::Table::new();
    write_keys(&mut table, settings, &CameraChoice::Automatic);
    table.to_string().parse().unwrap()
}

/// With no picture the cover asks for the solid fill, which draws none, so
/// what is reported, and so the window's strip, is what is drawn.
#[test]
fn pipeline_sends_solid_for_the_cover_when_no_picture_exists() {
    let settings = UserSettings {
        face_lost: FaceLost::Cover,
        ..UserSettings::default()
    };
    assert_eq!(
        settings.pipeline(false).face_lost,
        FaceLostSetting::WholeFrameCover
    );
}

#[test]
fn pipeline_maps_each_face_lost_choice_whether_or_not_a_picture_exists() {
    for picture in [true, false] {
        let with = |face_lost| {
            UserSettings {
                face_lost,
                ..UserSettings::default()
            }
            .pipeline(picture)
            .face_lost
        };
        assert_eq!(with(FaceLost::Cover), FaceLostSetting::WholeFrameCover);
        assert_eq!(with(FaceLost::Blur), FaceLostSetting::StrongBlur);
        assert_eq!(with(FaceLost::Freeze), FaceLostSetting::Freeze);
        assert_eq!(with(FaceLost::AsIs), FaceLostSetting::ShowAsIs);
    }
}

#[test]
fn file_names_match_the_module_doc() {
    let mut seen: Vec<(String, String)> = Vec::new();
    let each_picture = BackgroundPicture::ALL.map(|background_picture| UserSettings {
        background_picture,
        ..UserSettings::default()
    });
    let each_shape = ALL_MASK_SHAPES.map(|mask_shape| UserSettings {
        mask_shape,
        ..UserSettings::default()
    });
    for settings in every_combination()
        .into_iter()
        .chain(each_picture)
        .chain(each_shape)
    {
        for (key, value) in text_form(&settings) {
            let pair = (key, value.as_str().unwrap().to_owned());
            if !seen.contains(&pair) {
                seen.push(pair);
            }
        }
    }
    seen.sort();
    let expected: Vec<(String, String)> = [
        ("auto-update", "off"),
        ("auto-update", "on"),
        ("background", "blur"),
        ("background", "image"),
        ("background", "none"),
        ("background-picture", "arch-cafe"),
        ("background-picture", "blue-desk"),
        ("background-picture", "blush-room"),
        ("background-picture", "cool-living"),
        ("background-picture", "cream-wall"),
        ("background-picture", "flat-blue"),
        ("background-picture", "flat-coral"),
        ("background-picture", "forest-window"),
        ("background-picture", "green-wall"),
        ("background-picture", "hanok-day"),
        ("background-picture", "hanok-dusk"),
        ("background-picture", "layered-waves"),
        ("background-picture", "lilac-lake"),
        ("background-picture", "low-poly-room"),
        ("background-picture", "misty-lake"),
        ("background-picture", "night-amber"),
        ("background-picture", "night-violet"),
        ("background-picture", "pastel-glow"),
        ("background-picture", "pixel-room"),
        ("background-picture", "space-window"),
        ("background-picture", "underwater-window"),
        ("background-picture", "warm-cafe"),
        ("background-picture", "warm-desk"),
        ("background-picture", "warm-living"),
        ("colour", "beige"),
        ("colour", "black"),
        ("colour", "blue"),
        ("colour", "pink"),
        ("colour", "sky"),
        ("colour", "white"),
        ("emoji", "cat"),
        ("emoji", "dog"),
        ("emoji", "grinning"),
        ("emoji", "joy"),
        ("emoji", "own"),
        ("emoji", "panda"),
        ("emoji", "sunglasses"),
        ("face-lost", "as-is"),
        ("face-lost", "blur"),
        ("face-lost", "cover"),
        ("face-lost", "freeze"),
        ("language", "de"),
        ("language", "en"),
        ("language", "es"),
        ("language", "fr"),
        ("language", "id"),
        ("language", "ja"),
        ("language", "ko"),
        ("language", "pl"),
        ("language", "pt-BR"),
        ("language", "ru"),
        ("language", "system"),
        ("language", "tr"),
        ("language", "uk"),
        ("margin", "generous"),
        ("margin", "snug"),
        ("margin", "very-generous"),
        ("mask-shape", "first"),
        ("mask-shape", "second"),
        ("mosaic", "coarse"),
        ("mosaic", "fine"),
        ("mosaic", "medium"),
        ("style", "emoji"),
        ("style", "mask"),
        ("style", "mosaic"),
    ]
    .iter()
    .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
    .collect();
    assert_eq!(seen, expected);
    // The doc's `camera` row: a table of `id` and `name` for a chosen
    // camera, and no key for the default.
    let mut table = toml::Table::new();
    let camera = CameraChoice::Chosen {
        id: DeviceId("a".to_owned()),
        name: "Desk".to_owned(),
    };
    write_keys(&mut table, &UserSettings::default(), &camera);
    let mut inner: Vec<&str> = table["camera"]
        .as_table()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    inner.sort_unstable();
    assert_eq!(inner, ["id", "name"]);
    assert!(text_form(&UserSettings::default()).get("camera").is_none());
}

proptest! {
    #[test]
    fn arbitrary_text_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
        let scratch = Scratch::new("arbitrary");
        fs::write(scratch.file(), &bytes).unwrap();
        let _ = load(&scratch.file());
    }
}

#[test]
fn write_is_atomic_and_leaves_no_temp_file() {
    let scratch = Scratch::new("atomic");
    save(&scratch.file(), &all_changed()).unwrap();
    assert_eq!(scratch.names(), ["settings.toml"]);
    save(&scratch.file(), &UserSettings::default()).unwrap();
    assert_eq!(scratch.names(), ["settings.toml"]);
}

#[cfg(unix)]
#[test]
fn a_failed_save_leaves_the_old_file_byte_identical() {
    let scratch = Scratch::new("unwritable-dir");
    save(&scratch.file(), &all_changed()).unwrap();
    let before = fs::read(scratch.file()).unwrap();
    // The file stays writable; only its directory is not, so an in-place
    // write would succeed and a temp file cannot be made.
    set_mode(&scratch.0, 0o555);
    let result = save(&scratch.file(), &UserSettings::default());
    make_writable(&scratch.0);
    assert!(result.is_err());
    assert_eq!(fs::read(scratch.file()).unwrap(), before);
    assert_eq!(scratch.names(), ["settings.toml"]);
}

#[cfg(unix)]
#[test]
fn a_read_only_target_is_replaced_and_keeps_its_mode() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("read-only-target");
    save(&scratch.file(), &UserSettings::default()).unwrap();
    for mode in [0o444, 0o640] {
        set_mode(&scratch.file(), mode);
        save(&scratch.file(), &all_changed()).unwrap();
        assert_eq!(load(&scratch.file()), all_changed());
        let kept = fs::metadata(scratch.file()).unwrap().permissions().mode() & 0o777;
        assert_eq!(kept, mode);
        save(&scratch.file(), &UserSettings::default()).unwrap();
    }
    assert_eq!(scratch.names(), ["settings.toml"]);
}

#[test]
fn a_temp_file_left_by_this_process_does_not_block_a_save() {
    let scratch = Scratch::new("own-temp");
    let own = format!("settings.toml.{}.tmp", std::process::id());
    fs::write(scratch.0.join(own), "left by a crashed run").unwrap();
    save(&scratch.file(), &all_changed()).unwrap();
    assert_eq!(scratch.names(), ["settings.toml"]);
    assert_eq!(load(&scratch.file()), all_changed());
}

#[test]
fn a_parent_that_is_a_file_fails_and_leaves_nothing_behind() {
    let scratch = Scratch::new("parent-is-file");
    fs::write(scratch.0.join("garim"), "a file, not a directory").unwrap();
    let result = save(
        &scratch.0.join("garim").join("settings.toml"),
        &all_changed(),
    );
    assert!(result.is_err());
    assert_eq!(scratch.names(), ["garim"]);
    assert_eq!(
        fs::read_to_string(scratch.0.join("garim")).unwrap(),
        "a file, not a directory"
    );
}

#[test]
fn load_removes_stale_temp_files_but_not_this_process_own() {
    let scratch = Scratch::new("stale");
    let own = format!("settings.toml.{}.tmp", std::process::id());
    fs::write(scratch.0.join("settings.toml.1.tmp"), "x").unwrap();
    fs::write(scratch.0.join(&own), "x").unwrap();
    fs::write(scratch.0.join("other.toml.1.tmp"), "x").unwrap();
    let _ = load(&scratch.file());
    let mut expected = vec!["other.toml.1.tmp".to_owned(), own];
    expected.sort();
    assert_eq!(scratch.names(), expected);
}

#[test]
fn the_default_place_ends_in_garim_settings_toml() {
    let path = default_path().unwrap();
    let mut last_two = path.iter().rev().take(2);
    assert_eq!(last_two.next().unwrap(), "settings.toml");
    assert_eq!(last_two.next().unwrap(), "garim");
}

#[test]
fn swatches_match_the_design_tokens() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../design/tokens.json");
    let tokens: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let hex_of = |name: &str| -> String {
        let token = tokens["color"]["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .find(|token| token["name"] == name)
            .unwrap();
        let value = &token["value"];
        assert_eq!(value["light"], value["dark"], "{name}");
        value["light"].as_str().unwrap().to_owned()
    };
    for (swatch, token) in [
        (Swatch::White, "mask-white"),
        (Swatch::Beige, "mask-beige"),
        (Swatch::Pink, "mask-pink"),
        (Swatch::Blue, "mask-blue"),
        (Swatch::Sky, "mask-sky"),
        (Swatch::Black, "mask-black"),
    ] {
        let bgr = swatch.bgr();
        let hex = format!("#{:02x}{:02x}{:02x}", bgr.red, bgr.green, bgr.blue);
        assert_eq!(hex, hex_of(token), "{swatch:?}");
    }
    // One literal, so a swapped byte order fails even if the reading above
    // were swapped the same way.
    assert_eq!(
        Swatch::Blue.bgr(),
        Bgr {
            blue: 0xd6,
            green: 0x7f,
            red: 0x4c
        }
    );
}

/// The dental mask draws its judged off-white at the colour
/// `garim_render::MASK_WHITE` names, and scales every other colour
/// against it: that colour must be the White swatch, the default.
#[test]
fn the_white_swatch_is_the_masks_white() {
    assert_eq!(Swatch::White.bgr(), garim_render::MASK_WHITE);
}

/// 영상을 끄기 asks for the solid fill whatever else is stored, and names a
/// picture only for the background effect: under 이미지 with one ready.
#[test]
fn the_cover_option_always_asks_for_the_solid_fill() {
    for style in ALL_STYLES {
        for background in ALL_BACKGROUNDS {
            for ready in [None, Some(BackgroundPicture::CoolLiving.id())] {
                let settings = UserSettings {
                    style,
                    background,
                    face_lost: FaceLost::Cover,
                    ..UserSettings::default()
                };
                let case = format!("{style:?} {background:?} {ready:?}");
                let asked = settings.pipeline_with(ready, None);
                assert_eq!(asked.face_lost, FaceLostSetting::WholeFrameCover, "{case}");
                let named = background == BackgroundEffect::Picture && ready.is_some();
                let expected = if named { ready } else { None };
                assert_eq!(asked.render.picture, expected, "{case}");
            }
        }
    }
}

#[test]
fn pipeline_settings_follow_the_user_settings() {
    let settings = all_changed();
    let pipeline = settings.pipeline(true);
    assert_eq!(pipeline.face_lost, FaceLostSetting::WholeFrameCover);
    assert_eq!(pipeline.margin, CoverMargin::VeryGenerous);
    assert_eq!(
        pipeline.render,
        RenderSettings {
            style: CoverStyle::Emoji,
            colour: Swatch::Blue.bgr(),
            mosaic: MosaicSize::Coarse,
            emoji: EmojiChoice::Panda,
            keep_covered: false,
            mask_hold: false,
            background: BackgroundEffect::Blur,
            // No picture is drawn under the blurred background, so none
            // is named.
            picture: None,
            mask_kind: MaskKind::ThreePanel,
        }
    );
    for (face_lost, expected) in [
        (FaceLost::Blur, FaceLostSetting::StrongBlur),
        (FaceLost::Cover, FaceLostSetting::WholeFrameCover),
        (FaceLost::AsIs, FaceLostSetting::ShowAsIs),
        (FaceLost::Freeze, FaceLostSetting::Freeze),
    ] {
        let settings = UserSettings {
            face_lost,
            ..UserSettings::default()
        };
        assert_eq!(settings.pipeline(true).face_lost, expected);
    }
}

/// The render settings name a picture only while one is drawn: the
/// background effect is 이미지 (and a picture is ready), whatever the
/// face-lost setting. Otherwise `None`, so choosing another picture then
/// leaves the settings equal.
#[test]
fn pipeline_names_the_picture_only_while_one_is_in_use() {
    let ready = Some(BackgroundPicture::CoolLiving.id());
    let effects = [
        BackgroundEffect::None,
        BackgroundEffect::Blur,
        BackgroundEffect::Picture,
    ];
    for background in effects {
        for face_lost in ALL_FACE_LOST {
            let settings = UserSettings {
                background,
                face_lost,
                background_picture: BackgroundPicture::WarmCafe,
                ..UserSettings::default()
            };
            let in_use = background == BackgroundEffect::Picture;
            let expected = if in_use { ready } else { None };
            let case = format!("{background:?} {face_lost:?}");
            assert_eq!(
                settings.pipeline_with(ready, None).render.picture,
                expected,
                "{case}"
            );
            assert_eq!(
                settings.pipeline_with(None, None).render.picture,
                None,
                "{case}"
            );
            let other = UserSettings {
                background_picture: BackgroundPicture::ForestWindow,
                ..settings
            };
            assert!(
                other.pipeline_with(ready, None) == settings.pipeline_with(ready, None),
                "{case}: the stored picture is not what is sent"
            );
        }
    }
}

/// `pipeline(true)` names the stored picture (the start's ready picture is
/// the stored one); `pipeline(false)` names none, as `pipeline_with(None, None)`;
/// the cover asks for the solid fill under both.
#[test]
fn pipeline_true_names_the_chosen_picture() {
    let settings = UserSettings {
        background: BackgroundEffect::Picture,
        face_lost: FaceLost::Cover,
        background_picture: BackgroundPicture::WarmDesk,
        ..UserSettings::default()
    };
    assert_eq!(
        settings.pipeline(true),
        settings.pipeline_with(Some(BackgroundPicture::WarmDesk.id()), None)
    );
    assert_eq!(settings.pipeline(false), settings.pipeline_with(None, None));
    assert_eq!(
        settings.pipeline(true).render.picture,
        Some(BackgroundPicture::WarmDesk.id())
    );
    assert_eq!(settings.pipeline(false).render.picture, None);
    for picture in [true, false] {
        assert_eq!(
            settings.pipeline(picture).face_lost,
            FaceLostSetting::WholeFrameCover,
            "{picture}"
        );
    }
}

/// The background is sent as stored, whether or not a picture exists: the
/// cover draws the mask colour for a missing picture itself.
#[test]
fn the_background_is_sent_as_stored_with_and_without_a_picture() {
    for background in [
        BackgroundEffect::None,
        BackgroundEffect::Blur,
        BackgroundEffect::Picture,
    ] {
        let settings = UserSettings {
            background,
            ..UserSettings::default()
        };
        for picture in [true, false] {
            assert_eq!(
                settings.pipeline(picture).render.background,
                background,
                "{background:?} {picture}"
            );
        }
    }
}

/// The product's default style is Mask, so its default settings run the
/// health-mask hold.
#[test]
fn the_default_settings_have_the_hold_on() {
    assert!(UserSettings::default().pipeline(false).render.mask_hold);
    assert!(UserSettings::default().pipeline(true).render.mask_hold);
}

/// The hold depends on the style alone: on under Mask, off under every
/// other style, whatever else is chosen; the colour reaches the render
/// settings unchanged.
#[test]
fn the_hold_is_on_exactly_under_the_mask_style() {
    for style in ALL_STYLES {
        for face_lost in ALL_FACE_LOST {
            for colour in ALL_SWATCHES {
                for margin in ALL_MARGINS {
                    for mosaic in ALL_MOSAICS {
                        for emoji in ALL_EMOJI {
                            for language in ALL_LANGUAGES {
                                let settings = UserSettings {
                                    style,
                                    colour,
                                    mosaic,
                                    emoji,
                                    face_lost,
                                    margin,
                                    background: BackgroundEffect::None,
                                    background_picture: BackgroundPicture::default(),
                                    language,
                                    auto_update: AutoUpdate::On,
                                    mask_shape: MaskKind::Dental,
                                };
                                for picture in [true, false] {
                                    let render = settings.pipeline(picture).render;
                                    assert_eq!(
                                        render.mask_hold,
                                        style == CoverStyle::Mask,
                                        "{settings:?} {picture}"
                                    );
                                    assert_eq!(render.colour, colour.bgr(), "{settings:?}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn language_round_trips_and_an_unknown_value_is_system() {
    let scratch = Scratch::new("language");
    for language in ALL_LANGUAGES {
        let settings = UserSettings {
            language,
            ..UserSettings::default()
        };
        save(&scratch.file(), &settings).unwrap();
        assert_eq!(load(&scratch.file()), settings, "{language:?}");
    }
    for unknown in [
        "\"qaa\"",
        "\"pseudo\"",
        "\"EN\"",
        "3",
        "\"de-DE\"",
        "\"en-XA\"",
        "\"pt-br\"",
        "\"es-MX\"",
        "\"in\"",
    ] {
        fs::write(
            scratch.file(),
            format!("language = {unknown}\nmargin = \"snug\"\n"),
        )
        .unwrap();
        let (settings, warnings) = warnings_during(|| load(&scratch.file()));
        assert_eq!(settings.language, LanguageChoice::System, "{unknown}");
        assert_eq!(settings.margin, CoverMargin::Snug, "{unknown}");
        assert_eq!(warnings.len(), 1, "{unknown}: {warnings:?}");
    }
}

/// A language this version does not know reads as `system`, and the next
/// [`super::save`] writes `system` back; the one-key writes
/// ([`save_guide_done`], [`save_update_tried`]) leave the unknown value as
/// it is, as the module doc says.
#[test]
fn an_unknown_language_is_written_back_as_system_by_a_save() {
    let scratch = Scratch::new("language-unknown");
    let unknown = "language = \"qaa\"\n";
    fs::write(scratch.file(), unknown).unwrap();
    let settings = load(&scratch.file());
    assert_eq!(settings.language, LanguageChoice::System);
    save(&scratch.file(), &settings).unwrap();
    let text = fs::read_to_string(scratch.file()).unwrap();
    assert!(text.contains("language = \"system\""), "{text}");
    assert!(!text.contains("qaa"), "{text}");
    fs::write(scratch.file(), unknown).unwrap();
    save_guide_done(&scratch.file()).unwrap();
    let version = crate::updater::Version::parse("0.2.0").unwrap();
    save_update_tried(&scratch.file(), &version).unwrap();
    let text = fs::read_to_string(scratch.file()).unwrap();
    assert!(text.contains("language = \"qaa\""), "{text}");
}

/// The stored values are `System` and then each shipped language, in the
/// Language select's order, each stored by its tag.
#[test]
fn the_languages_are_system_then_the_shipped_ones() {
    let shipped = Locale::SHIPPED.map(LanguageChoice::fixed);
    let mut expected = vec![Some(LanguageChoice::System)];
    expected.extend(shipped);
    let all: Vec<Option<LanguageChoice>> = ALL_LANGUAGES.into_iter().map(Some).collect();
    assert_eq!(all, expected);
    assert_eq!(language_name(LanguageChoice::System), "system");
    for locale in Locale::SHIPPED {
        let choice = LanguageChoice::fixed(locale).unwrap();
        assert_eq!(language_name(choice), locale.tag());
    }
}

/// The language takes effect at the next start only: the running loop's
/// settings do not depend on it.
#[test]
fn the_language_is_not_a_pipeline_setting() {
    for picture in [true, false] {
        let base = all_changed().pipeline(picture);
        for language in ALL_LANGUAGES {
            let settings = UserSettings {
                language,
                ..all_changed()
            };
            assert_eq!(settings.pipeline(picture), base, "{language:?}");
        }
    }
}

#[test]
fn auto_update_round_trips() {
    let scratch = Scratch::new("auto-update");
    for auto_update in [AutoUpdate::On, AutoUpdate::Off] {
        let settings = UserSettings {
            auto_update,
            ..UserSettings::default()
        };
        save(&scratch.file(), &settings).unwrap();
        assert_eq!(load(&scratch.file()), settings, "{auto_update:?}");
    }
    assert_eq!(
        table_of(&scratch.file())
            .get("auto-update")
            .and_then(|v| v.as_str()),
        Some("off")
    );
}

/// The one key whose unreadable value must not let Garim connect: anything
/// but `on` or `off`, a string or not, reads as off, with one warning.
#[test]
fn an_unreadable_auto_update_reads_as_off() {
    let scratch = Scratch::new("auto-update-unreadable");
    for unreadable in [
        "\"false\"",
        "\"0\"",
        "\"no\"",
        "\"OFF\"",
        "\"\"",
        "false",
        "0",
        "\"On\"",
        "\" on\"",
        "\"on \"",
        "{}",
        "[\"on\"]",
    ] {
        fs::write(
            scratch.file(),
            format!("auto-update = {unreadable}\nmargin = \"snug\"\n"),
        )
        .unwrap();
        let (settings, warnings) = warnings_during(|| load(&scratch.file()));
        assert_eq!(settings.auto_update, AutoUpdate::Off, "{unreadable}");
        assert_eq!(settings.margin, CoverMargin::Snug, "{unreadable}");
        assert_eq!(warnings.len(), 1, "{unreadable}: {warnings:?}");
        assert!(warnings[0].contains("auto-update"), "{warnings:?}");
        // Off is used, not the default (on): the line must not say otherwise.
        assert!(!warnings[0].contains("default"), "{warnings:?}");
    }
}

/// The settings `load` gives for a file it cannot read as a table: the
/// defaults with the automatic update check off.
fn unreadable_file_settings() -> UserSettings {
    UserSettings {
        auto_update: AutoUpdate::Off,
        ..UserSettings::default()
    }
}

/// A file that exists but cannot be read as a table may be the user's own
/// off-like edit (`auto-update = off` without quotes is not TOML), so the
/// automatic update check reads as off; every other key is its default.
#[test]
fn an_unparseable_file_reads_auto_update_as_off() {
    let scratch = Scratch::new("auto-update-unparseable");
    let oversized = "#".repeat(65 * 1024).into_bytes();
    let not_utf8 = b"margin = \"snug\"\n# \xff\xfe\n".to_vec();
    for (case, bytes) in [
        ("unquoted off", b"auto-update = off\n".to_vec()),
        ("oversized", oversized),
        ("not UTF-8", not_utf8),
    ] {
        fs::write(scratch.file(), bytes).unwrap();
        let (settings, warnings) = warnings_during(|| load(&scratch.file()));
        assert_eq!(settings, unreadable_file_settings(), "{case}");
        assert_eq!(warnings.len(), 1, "{case}: {warnings:?}");
    }
}

#[test]
fn no_file_reads_auto_update_as_on() {
    let scratch = Scratch::new("auto-update-no-file");
    assert_eq!(load(&scratch.file()).auto_update, AutoUpdate::On);
}

/// What `load` gave for an unparseable file, saved, reads back as off: the
/// user's off-like edit is not turned into `on`.
#[test]
fn a_save_after_an_unparseable_file_keeps_auto_update_off() {
    let scratch = Scratch::new("auto-update-unparseable-save");
    fs::write(scratch.file(), "auto-update = off\n").unwrap();
    let loaded = load(&scratch.file());
    save(&scratch.file(), &loaded).unwrap();
    assert_eq!(
        table_of(&scratch.file())
            .get("auto-update")
            .and_then(|v| v.as_str()),
        Some("off")
    );
    assert_eq!(load(&scratch.file()), unreadable_file_settings());
}

#[test]
fn a_file_without_the_key_reads_as_on() {
    let scratch = Scratch::new("auto-update-missing");
    fs::write(scratch.file(), "margin = \"snug\"\n").unwrap();
    let (settings, warnings) = warnings_during(|| load(&scratch.file()));
    assert_eq!(settings.auto_update, AutoUpdate::On);
    assert_eq!(settings.margin, CoverMargin::Snug);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(UserSettings::default().auto_update, AutoUpdate::On);
}

/// The automatic update check is the window's business: the running loop's
/// settings do not depend on it.
#[test]
fn auto_update_is_not_a_pipeline_setting() {
    for picture in [true, false] {
        let base = all_changed().pipeline(picture);
        for auto_update in [AutoUpdate::On, AutoUpdate::Off] {
            let settings = UserSettings {
                auto_update,
                ..all_changed()
            };
            assert_eq!(settings.pipeline(picture), base, "{auto_update:?}");
        }
    }
}

/// The cover keeps a frame (and holds the memory for it) only for the
/// freeze: `keep_covered` is true exactly for it, whether or not a picture
/// exists.
#[test]
fn keep_covered_is_set_exactly_for_the_freeze() {
    for face_lost in ALL_FACE_LOST {
        for picture in [false, true] {
            let settings = UserSettings {
                face_lost,
                ..UserSettings::default()
            };
            let keep = settings.pipeline(picture).render.keep_covered;
            assert_eq!(keep, face_lost == FaceLost::Freeze, "{face_lost:?}");
        }
    }
}

#[test]
fn the_freeze_is_stored_as_freeze_and_read_back() {
    let scratch = Scratch::new("freeze");
    let settings = UserSettings {
        face_lost: FaceLost::Freeze,
        ..UserSettings::default()
    };
    save(&scratch.file(), &settings).unwrap();
    assert_eq!(
        table_of(&scratch.file())
            .get("face-lost")
            .and_then(|v| v.as_str()),
        Some("freeze")
    );
    assert_eq!(load(&scratch.file()).face_lost, FaceLost::Freeze);
}

#[test]
fn an_unknown_face_lost_value_reads_as_blur() {
    let scratch = Scratch::new("unknown-face-lost");
    for text in ["frozen", "Freeze", "still", ""] {
        fs::write(scratch.file(), format!("face-lost = \"{text}\"\n")).unwrap();
        let (settings, warnings) = warnings_during(|| load(&scratch.file()));
        assert_eq!(settings.face_lost, FaceLost::Blur, "{text:?}");
        assert_eq!(warnings.len(), 1, "{text:?}: {warnings:?}");
    }
}

// The background's key (`background`).

#[test]
fn a_file_without_the_background_reads_none() {
    let scratch = Scratch::new("background-missing");
    fs::write(scratch.file(), "margin = \"snug\"\n").unwrap();
    let (settings, warnings) = warnings_during(|| load(&scratch.file()));
    assert_eq!(settings.background, BackgroundEffect::None);
    assert_eq!(settings.margin, CoverMargin::Snug);
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn an_unknown_background_reads_none_with_one_warning() {
    let scratch = Scratch::new("background-unknown");
    for value in ["\"green-screen\"", "3"] {
        fs::write(
            scratch.file(),
            format!("background = {value}\nmargin = \"snug\"\n"),
        )
        .unwrap();
        let (settings, warnings) = warnings_during(|| load(&scratch.file()));
        assert_eq!(settings.background, BackgroundEffect::None, "{value}");
        assert_eq!(settings.margin, CoverMargin::Snug, "{value}");
        assert_eq!(warnings.len(), 1, "{value}: {warnings:?}");
        assert!(warnings[0].contains("background"), "{value}: {warnings:?}");
        assert!(!warnings[0].contains("green-screen"), "{warnings:?}");
    }
}

/// Into a path with no file, so the key can come only from `save` itself.
#[test]
fn a_save_into_an_empty_file_writes_the_background() {
    let scratch = Scratch::new("background-written");
    assert!(!scratch.file().exists());
    let settings = UserSettings {
        background: BackgroundEffect::Blur,
        ..UserSettings::default()
    };
    save(&scratch.file(), &settings).unwrap();
    let text = fs::read_to_string(scratch.file()).unwrap();
    assert!(
        text.replace("\r\n", "\n")
            .lines()
            .any(|line| line == "background = \"blur\""),
        "{text}"
    );
    assert_eq!(load(&scratch.file()).background, BackgroundEffect::Blur);
}

/// Each word the file holds for `background` stands for its own effect, read and written.
#[test]
fn each_background_word_reads_as_its_effect() {
    for (word, effect) in [
        ("none", BackgroundEffect::None),
        ("blur", BackgroundEffect::Blur),
        ("image", BackgroundEffect::Picture),
    ] {
        let read = Scratch::new("background-word-read");
        fs::write(read.file(), format!("background = \"{word}\"\n")).unwrap();
        let (settings, warnings) = warnings_during(|| load(&read.file()));
        assert_eq!(settings.background, effect, "{word}");
        assert!(warnings.is_empty(), "{word}: {warnings:?}");

        let written = Scratch::new("background-word-written");
        let settings = UserSettings {
            background: effect,
            ..UserSettings::default()
        };
        save(&written.file(), &settings).unwrap();
        let text = fs::read_to_string(written.file()).unwrap();
        let expected = format!("background = \"{word}\"");
        assert!(
            text.replace("\r\n", "\n")
                .lines()
                .any(|line| line == expected),
            "{word}: {text}"
        );
    }
}

// The background picture's key (`background-picture`).

#[test]
fn every_background_picture_round_trips() {
    let scratch = Scratch::new("background-picture");
    for background_picture in BackgroundPicture::ALL {
        let settings = UserSettings {
            background_picture,
            ..UserSettings::default()
        };
        assert_eq!(settings_from(&text_form(&settings)), settings);
        save(&scratch.file(), &settings).unwrap();
        assert_eq!(
            table_of(&scratch.file())["background-picture"].as_str(),
            Some(background_picture.name())
        );
        let (loaded, warnings) = warnings_during(|| load(&scratch.file()));
        assert_eq!(loaded, settings, "{background_picture:?}");
        assert!(warnings.is_empty(), "{warnings:?}");
    }
}

#[test]
fn a_file_without_the_background_picture_reads_the_first_default() {
    let scratch = Scratch::new("background-picture-missing");
    fs::write(scratch.file(), "margin = \"snug\"\n").unwrap();
    let (settings, warnings) = warnings_during(|| load(&scratch.file()));
    assert_eq!(settings.background_picture, BackgroundPicture::WarmLiving);
    assert_eq!(settings.margin, CoverMargin::Snug);
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// The names of default backgrounds an earlier build had: nine a settings
/// file can hold, and `bookshelf` and `lounge`, which were never compiled
/// in. No default may take one again (ADR-0031: an old name maps to no
/// picture).
const REMOVED_BACKGROUND_NAMES: [&str; 11] = [
    "living-room",
    "sea",
    "lake",
    "living",
    "study",
    "cafe",
    "hills",
    "sky",
    "studio",
    "bookshelf",
    "lounge",
];

/// A file naming a removed default, or holding a name no build had or a
/// value that is not a string, reads as the first default with one
/// warning that does not repeat the stored value.
#[test]
fn a_removed_default_backgrounds_name_reads_the_first_default_with_one_warning() {
    let scratch = Scratch::new("background-picture-unknown");
    let removed = REMOVED_BACKGROUND_NAMES.map(|name| (format!("\"{name}\""), Some(name)));
    let others = [
        ("\"green\"".to_owned(), Some("green")),
        ("3".to_owned(), None),
    ];
    for (value, name) in removed.into_iter().chain(others) {
        fs::write(
            scratch.file(),
            format!("background-picture = {value}\nmargin = \"snug\"\n"),
        )
        .unwrap();
        let (settings, warnings) = warnings_during(|| load(&scratch.file()));
        assert_eq!(
            settings.background_picture,
            BackgroundPicture::WarmLiving,
            "{value}"
        );
        assert_eq!(settings.margin, CoverMargin::Snug, "{value}");
        assert_eq!(warnings.len(), 1, "{value}: {warnings:?}");
        assert!(
            warnings[0].contains("background-picture"),
            "{value}: {warnings:?}"
        );
        if let Some(name) = name {
            assert!(!warnings[0].contains(name), "{warnings:?}");
        }
    }
}

#[test]
fn no_default_background_reuses_a_removed_name() {
    for picture in BackgroundPicture::ALL {
        assert!(
            !REMOVED_BACKGROUND_NAMES.contains(&picture.name()),
            "{}",
            picture.name()
        );
    }
}

// The mask shape's key (`mask-shape`).

/// The file's words are positions: an installed user's `first` must stay
/// the shape drawn today, so the pairs are written out here and not taken
/// from `ALL_MASK_SHAPES`.
#[test]
fn the_files_first_is_the_shape_every_installed_garim_draws() {
    assert_eq!(MaskKind::default(), MaskKind::Dental);
    assert_eq!(mask_shape_name(MaskKind::Dental), "first");
    assert_eq!(mask_shape_name(MaskKind::ThreePanel), "second");
    assert_eq!(ALL_MASK_SHAPES[0], MaskKind::default());
    let scratch = Scratch::new("mask-shape-positions");
    for (word, kind) in [
        ("first", MaskKind::Dental),
        ("second", MaskKind::ThreePanel),
    ] {
        fs::write(scratch.file(), format!("mask-shape = \"{word}\"\n")).unwrap();
        let (settings, warnings) = warnings_during(|| load(&scratch.file()));
        assert_eq!(settings.mask_shape, kind, "{word}");
        assert!(warnings.is_empty(), "{word}: {warnings:?}");
    }
}

#[test]
fn the_mask_shape_round_trips_through_the_file() {
    let scratch = Scratch::new("mask-shape");
    for (mask_shape, word) in [
        (MaskKind::Dental, "first"),
        (MaskKind::ThreePanel, "second"),
    ] {
        let settings = UserSettings {
            mask_shape,
            ..UserSettings::default()
        };
        save(&scratch.file(), &settings).unwrap();
        assert_eq!(
            table_of(&scratch.file())["mask-shape"].as_str(),
            Some(word),
            "{mask_shape:?}"
        );
        let (loaded, warnings) = warnings_during(|| load(&scratch.file()));
        assert_eq!(loaded, settings, "{mask_shape:?}");
        assert!(warnings.is_empty(), "{warnings:?}");
    }
}

#[test]
fn an_unknown_mask_shape_reads_the_first_with_one_warning_naming_the_key() {
    let scratch = Scratch::new("mask-shape-unknown");
    for value in [
        "\"secret-shape-5d\"",
        "\"Dental\"",
        "3",
        "\"\"",
        "\"dental\"",
        "\"three-panel\"",
    ] {
        fs::write(
            scratch.file(),
            format!("mask-shape = {value}\nmargin = \"snug\"\n"),
        )
        .unwrap();
        let (settings, warnings) = warnings_during(|| load(&scratch.file()));
        assert_eq!(settings.mask_shape, MaskKind::Dental, "{value}");
        assert_eq!(settings.margin, CoverMargin::Snug, "{value}");
        assert_eq!(warnings.len(), 1, "{value}: {warnings:?}");
        assert!(warnings[0].contains("mask-shape"), "{value}: {warnings:?}");
        assert!(!warnings[0].contains("secret-shape-5d"), "{warnings:?}");
    }
}

#[test]
fn a_file_without_the_mask_shape_reads_the_first_with_no_warning() {
    let scratch = Scratch::new("mask-shape-missing");
    fs::write(scratch.file(), "margin = \"snug\"\n").unwrap();
    let (settings, warnings) = warnings_during(|| load(&scratch.file()));
    assert_eq!(settings.mask_shape, MaskKind::Dental);
    assert_eq!(settings.margin, CoverMargin::Snug);
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn the_pipeline_gets_the_stored_mask_shape() {
    for mask_shape in ALL_MASK_SHAPES {
        for style in OFFERED_STYLES {
            let settings = UserSettings {
                style,
                mask_shape,
                ..UserSettings::default()
            };
            for ready in [None, Some(BackgroundPicture::CoolLiving.id())] {
                let render = settings.pipeline_with(ready, None).render;
                assert_eq!(render.mask_kind, mask_shape, "{style:?} {ready:?}");
            }
        }
    }
}

// The guide's key (`guide`).

#[test]
fn guide_is_pending_without_a_file_and_without_the_key() {
    let scratch = Scratch::new("guide-missing");
    assert!(!scratch.file().exists());
    let (guide, warnings) = warnings_during(|| load_guide(&scratch.file()));
    assert_eq!(guide, Guide::Pending);
    assert!(warnings.is_empty(), "{warnings:?}");
    fs::write(scratch.file(), "style = \"mosaic\"\n").unwrap();
    assert!(!table_of(&scratch.file()).contains_key("guide"));
    let (guide, warnings) = warnings_during(|| load_guide(&scratch.file()));
    assert_eq!(guide, Guide::Pending);
    assert!(warnings.is_empty(), "{warnings:?}");
    // A file `load` already warned about reads as pending without a word.
    fs::write(scratch.file(), "not toml [[").unwrap();
    let (guide, warnings) = warnings_during(|| load_guide(&scratch.file()));
    assert_eq!(guide, Guide::Pending);
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn guide_done_round_trips() {
    let scratch = Scratch::new("guide-round-trip");
    save_guide_done(&scratch.file()).unwrap();
    assert_eq!(load_guide(&scratch.file()), Guide::Done);
    assert_eq!(table_of(&scratch.file())["guide"].as_str(), Some("done"));
    fs::write(scratch.file(), "guide = \"pending\"\n").unwrap();
    let (guide, warnings) = warnings_during(|| load_guide(&scratch.file()));
    assert_eq!(guide, Guide::Pending);
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn an_unknown_guide_value_is_pending_with_one_warning_naming_the_key() {
    let scratch = Scratch::new("guide-unknown");
    for value in ["\"secret-guide-77\"", "\"DONE\"", "3", "{ done = true }"] {
        fs::write(scratch.file(), format!("guide = {value}\n")).unwrap();
        let (guide, warnings) = warnings_during(|| load_guide(&scratch.file()));
        assert_eq!(guide, Guide::Pending, "{value}");
        assert_eq!(warnings.len(), 1, "{value}: {warnings:?}");
        assert!(warnings[0].contains("guide"), "{value}: {warnings:?}");
        assert!(!warnings[0].contains("secret-guide-77"), "{warnings:?}");
    }
}

#[test]
fn save_guide_done_without_a_file_writes_that_key_alone() {
    let scratch = Scratch::new("guide-alone");
    assert!(!scratch.file().exists());
    save_guide_done(&scratch.file()).unwrap();
    let table = table_of(&scratch.file());
    assert_eq!(table.len(), 1, "{table:?}");
    assert_eq!(table["guide"].as_str(), Some("done"));
    assert_eq!(scratch.names(), ["settings.toml"]);
}

#[test]
fn save_guide_done_keeps_every_other_key_and_adds_no_default() {
    let scratch = Scratch::new("guide-keeps");
    fs::write(
        scratch.file(),
        "style = \"mosaic\"\nfrom-a-newer-build = 4\n",
    )
    .unwrap();
    save_guide_done(&scratch.file()).unwrap();
    let table = table_of(&scratch.file());
    let mut keys: Vec<&str> = table.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["from-a-newer-build", "guide", "style"]);
    assert_eq!(table["style"].as_str(), Some("mosaic"));
    assert_eq!(table["from-a-newer-build"].as_integer(), Some(4));
    assert_eq!(table["guide"].as_str(), Some("done"));
}

#[test]
fn a_settings_save_carries_the_guide_forward() {
    let scratch = Scratch::new("guide-carried");
    save_guide_done(&scratch.file()).unwrap();
    assert_eq!(load_guide(&scratch.file()), Guide::Done);
    super::save(&scratch.file(), &all_changed(), &chosen("a", "Desk")).unwrap();
    assert_eq!(load_guide(&scratch.file()), Guide::Done);
    assert_eq!(load(&scratch.file()), all_changed());
}

#[cfg(unix)]
#[test]
fn save_guide_done_fails_cleanly_in_a_read_only_directory() {
    let scratch = Scratch::new("guide-unwritable-dir");
    save(&scratch.file(), &all_changed()).unwrap();
    let before = fs::read(scratch.file()).unwrap();
    // The file stays writable; only its directory is not, so an in-place
    // write would succeed and a temp file cannot be made.
    set_mode(&scratch.0, 0o555);
    let result = save_guide_done(&scratch.file());
    make_writable(&scratch.0);
    assert!(result.is_err());
    assert_eq!(fs::read(scratch.file()).unwrap(), before);
    assert_eq!(scratch.names(), ["settings.toml"]);
}

/// The guide's write happens with no action by the user, so it never
/// replaces a file Garim could not read: the user may still repair it.
#[test]
fn save_guide_done_leaves_an_unparseable_file_byte_identical() {
    let oversized = format!("style = \"emoji\"\n# {}\n", "x".repeat(64 * 1024));
    let cases: [(&str, Vec<u8>); 3] = [
        (
            "not-toml",
            b"style = \"emoji\"\nthis is not toml [[".to_vec(),
        ),
        ("not-utf8", vec![0x73, 0x74, 0xff, 0xfe, 0x0a]),
        ("oversized", oversized.into_bytes()),
    ];
    for (name, bytes) in cases {
        let scratch = Scratch::new(name);
        fs::write(scratch.file(), &bytes).unwrap();
        let result = save_guide_done(&scratch.file());
        let kind = result.as_ref().map_err(io::Error::kind).err();
        assert_eq!(kind, Some(io::ErrorKind::InvalidData), "{name}");
        assert_eq!(fs::read(scratch.file()).unwrap(), bytes, "{name}");
        assert_eq!(scratch.names(), ["settings.toml"], "{name}");
    }
}

// The version a press of Install tried (key `update-tried`).

fn tried_version() -> crate::updater::Version {
    crate::updater::Version::parse("1.0.2").unwrap()
}

#[test]
fn update_tried_round_trips() {
    let scratch = Scratch::new("tried-round-trip");
    assert_eq!(load_update_tried(&scratch.file()), Tried::No);
    fs::write(scratch.file(), "style = \"mosaic\"\n").unwrap();
    assert_eq!(load_update_tried(&scratch.file()), Tried::No);
    save_update_tried(&scratch.file(), &tried_version()).unwrap();
    assert_eq!(
        load_update_tried(&scratch.file()),
        Tried::Version(tried_version())
    );
    let table = table_of(&scratch.file());
    assert_eq!(table["update-tried"].as_str(), Some("1.0.2"));
    assert_eq!(table["style"].as_str(), Some("mosaic"));
    assert_eq!(table.len(), 2, "{table:?}");
}

#[test]
fn an_unparsable_file_is_left_alone_by_the_tried_store() {
    let bytes = b"style = \"emoji\"\nthis is not toml [[".to_vec();
    let scratch = Scratch::new("tried-unparsable");
    fs::write(scratch.file(), &bytes).unwrap();
    let result = save_update_tried(&scratch.file(), &tried_version());
    let kind = result.as_ref().map_err(io::Error::kind).err();
    assert_eq!(kind, Some(io::ErrorKind::InvalidData));
    assert_eq!(fs::read(scratch.file()).unwrap(), bytes);
    assert_eq!(scratch.names(), ["settings.toml"]);
    assert_eq!(load_update_tried(&scratch.file()), Tried::Unreadable);
}

#[test]
fn a_tried_value_that_is_not_a_version_reads_unreadable() {
    for text in [
        "update-tried = \"one\"\n",
        "update-tried = 3\n",
        "update-tried = \"1.0\"\n",
    ] {
        let scratch = Scratch::new("tried-not-a-version");
        fs::write(scratch.file(), text).unwrap();
        assert_eq!(
            load_update_tried(&scratch.file()),
            Tried::Unreadable,
            "{text}"
        );
    }
}

#[test]
fn a_save_built_from_settings_loaded_before_the_store_keeps_the_newer_tried_version() {
    let scratch = Scratch::new("tried-kept");
    super::save(&scratch.file(), &all_changed(), &CameraChoice::Automatic).unwrap();
    let loaded = load(&scratch.file());
    save_update_tried(&scratch.file(), &tried_version()).unwrap();
    super::save(&scratch.file(), &loaded, &CameraChoice::Automatic).unwrap();
    assert_eq!(
        load_update_tried(&scratch.file()),
        Tried::Version(tried_version())
    );
}

// The chosen camera (key `camera`).

fn chosen(id: &str, name: &str) -> CameraChoice {
    CameraChoice::Chosen {
        id: DeviceId(id.to_owned()),
        name: name.to_owned(),
    }
}

/// `load_camera` on a file holding `text`, with the warnings it logged.
fn camera_from_text(text: &str) -> (CameraChoice, Vec<String>) {
    let scratch = Scratch::new("camera-text");
    fs::write(scratch.file(), text).unwrap();
    warnings_during(|| load_camera(&scratch.file()))
}

#[test]
fn a_chosen_camera_round_trips() {
    let scratch = Scratch::new("camera-round-trip");
    let camera = chosen("0x1400000046d0825", "FaceTime HD Camera \"Built-in\" ·");
    super::save(&scratch.file(), &all_changed(), &camera).unwrap();
    assert_eq!(load_camera(&scratch.file()), camera);
    assert_eq!(load(&scratch.file()), all_changed());
    let table = table_of(&scratch.file());
    let stored = table["camera"].as_table().expect("a table");
    assert_eq!(stored["id"].as_str(), Some("0x1400000046d0825"));
    assert_eq!(stored.len(), 2);
}

/// `save` writes a `[camera]` section (the `toml` crate writes no inline
/// tables); a hand-written inline table reads the same.
#[test]
fn a_hand_written_inline_table_reads_as_the_written_section() {
    let scratch = Scratch::new("camera-forms");
    let camera = chosen("a", "Desk");
    super::save(&scratch.file(), &UserSettings::default(), &camera).unwrap();
    let written = fs::read_to_string(scratch.file()).unwrap();
    assert!(written.contains("[camera]"), "{written}");
    assert_eq!(load_camera(&scratch.file()), camera);
    let (inline, warnings) = camera_from_text("camera = { id = \"a\", name = \"Desk\" }\n");
    assert_eq!(inline, camera);
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// The bound the camera group offers up to is the one the reader keeps:
/// an id and a name of exactly that many bytes are written and read back.
#[test]
fn a_camera_at_the_stored_bound_round_trips() {
    let scratch = Scratch::new("camera-bound");
    let id = "i".repeat(MAX_CAMERA_BYTES);
    let name = "ö".repeat(MAX_CAMERA_BYTES / 2);
    assert_eq!(name.len(), MAX_CAMERA_BYTES);
    let camera = chosen(&id, &name);
    super::save(&scratch.file(), &UserSettings::default(), &camera).unwrap();
    let (read, warnings) = warnings_during(|| load_camera(&scratch.file()));
    assert_eq!(read, camera);
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn the_default_camera_writes_no_key() {
    let scratch = Scratch::new("camera-default");
    super::save(&scratch.file(), &all_changed(), &CameraChoice::Automatic).unwrap();
    assert!(!table_of(&scratch.file()).contains_key("camera"));
    assert_eq!(load_camera(&scratch.file()), CameraChoice::Automatic);
}

/// Choosing the default camera removes a camera stored before, so a
/// default file holds no id.
#[test]
fn choosing_the_default_removes_the_key() {
    let scratch = Scratch::new("camera-removed");
    super::save(&scratch.file(), &all_changed(), &chosen("a", "Desk")).unwrap();
    super::save(&scratch.file(), &all_changed(), &CameraChoice::Automatic).unwrap();
    assert!(!table_of(&scratch.file()).contains_key("camera"));
    assert_eq!(load_camera(&scratch.file()), CameraChoice::Automatic);
}

#[test]
fn a_missing_or_unreadable_file_reads_as_the_default_camera() {
    let scratch = Scratch::new("camera-missing");
    assert_eq!(load_camera(&scratch.file()), CameraChoice::Automatic);
    let (camera, _) = camera_from_text("not toml [[");
    assert_eq!(camera, CameraChoice::Automatic);
}

/// A device's name can be empty (a name the system could not read); the
/// choice is still the device, so it is kept as written.
#[test]
fn a_chosen_camera_with_an_empty_name_round_trips() {
    let scratch = Scratch::new("camera-unnamed");
    let camera = chosen("cam-1", "");
    super::save(&scratch.file(), &UserSettings::default(), &camera).unwrap();
    let written = table_of(&scratch.file());
    let name = written["camera"].get("name").and_then(toml::Value::as_str);
    assert_eq!(name, Some(""), "the empty name is written: {written:?}");
    let (read, warnings) = warnings_during(|| load_camera(&scratch.file()));
    assert_eq!(read, camera);
    assert!(warnings.is_empty(), "{warnings:?}");
    let (inline, warnings) = camera_from_text("camera = { id = \"a\", name = \"\" }\n");
    assert_eq!(inline, chosen("a", ""));
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn a_malformed_camera_value_reads_as_the_default_and_warns_by_key_only() {
    let text = "camera = { id = \"secret-id-91c\", name = 4 }\n";
    let (camera, warnings) = camera_from_text(text);
    assert_eq!(camera, CameraChoice::Automatic);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("camera"), "{warnings:?}");
    assert!(!warnings[0].contains("secret-id-91c"), "{warnings:?}");
    let text = "camera = { id = \"\", name = \"Secret Name 44\" }\n";
    let (_, warnings) = camera_from_text(text);
    assert!(!warnings[0].contains("Secret Name 44"), "{warnings:?}");
}

#[test]
fn a_camera_value_with_an_empty_id_or_a_missing_name_reads_as_the_default() {
    for text in [
        "camera = { id = \"\", name = \"Desk\" }\n",
        "camera = { id = \"a\" }\n",
        "camera = { name = \"Desk\" }\n",
        "camera = { id = 4, name = \"Desk\" }\n",
    ] {
        let (camera, warnings) = camera_from_text(text);
        assert_eq!(camera, CameraChoice::Automatic, "{text}");
        assert_eq!(warnings.len(), 1, "{text}: {warnings:?}");
    }
}

#[test]
fn a_camera_value_over_512_bytes_reads_as_the_default() {
    let at_most = "é".repeat(256);
    let over = format!("{at_most}x");
    let read = |id: &str, name: &str| {
        camera_from_text(&format!(
            "camera = {{ id = \"{id}\", name = \"{name}\" }}\n"
        ))
        .0
    };
    assert_eq!(read(&at_most, &at_most), chosen(&at_most, &at_most));
    assert_eq!(read(&over, "Desk"), CameraChoice::Automatic);
    assert_eq!(read("a", &over), CameraChoice::Automatic);
}

#[test]
fn a_camera_value_of_the_wrong_type_warns_once_by_key() {
    for text in [
        "camera = \"a\"\n",
        "camera = 4\n",
        "camera = [\"a\", \"b\"]\n",
    ] {
        let (camera, warnings) = camera_from_text(text);
        assert_eq!(camera, CameraChoice::Automatic, "{text}");
        assert_eq!(warnings.len(), 1, "{text}: {warnings:?}");
        assert!(warnings[0].contains("camera"), "{text}: {warnings:?}");
    }
    // `load` itself does not read the key, so it warns about nothing.
    let scratch = Scratch::new("camera-load-quiet");
    fs::write(scratch.file(), "camera = 4\n").unwrap();
    let (_, warnings) = warnings_during(|| load(&scratch.file()));
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn an_unknown_key_beside_camera_survives_a_save() {
    let scratch = Scratch::new("camera-unknown-kept");
    fs::write(
        scratch.file(),
        "from-a-newer-build = 4\ncamera = { id = \"a\", name = \"Desk\" }\n",
    )
    .unwrap();
    super::save(&scratch.file(), &all_changed(), &chosen("b", "Room")).unwrap();
    let table = table_of(&scratch.file());
    assert_eq!(table["from-a-newer-build"].as_integer(), Some(4));
    assert_eq!(load_camera(&scratch.file()), chosen("b", "Room"));
}

/// The user's own picture as their choice: one fixed value, whatever was
/// picked.
const OWN: EmojiChoice = EmojiChoice::Own(garim_render::OwnPick::STORED);

fn pick(n: u32) -> garim_render::OwnPick {
    garim_render::OwnPick(std::num::NonZeroU32::new(n).unwrap())
}

#[test]
fn the_settings_file_holds_the_name_own_and_no_path() {
    let scratch = Scratch::new("own-name");
    let settings = UserSettings {
        emoji: OWN,
        ..all_changed()
    };
    save(&scratch.file(), &settings).unwrap();
    let text = fs::read_to_string(scratch.file()).unwrap();
    assert_eq!(table_of(&scratch.file())["emoji"].as_str(), Some("own"));
    for line in text.lines() {
        assert!(!line.contains('/') && !line.contains('\\'), "{line}");
        assert!(!line.contains("own-cover"), "{line}");
    }
}

/// The own choice is written as `own` and read back as the same fixed
/// value, with no warning.
#[test]
fn the_name_own_round_trips_through_the_file() {
    let scratch = Scratch::new("own-round-trip");
    let settings = UserSettings {
        emoji: OWN,
        ..all_changed()
    };
    save(&scratch.file(), &settings).unwrap();
    let (loaded, warnings) = warnings_during(|| load(&scratch.file()));
    assert_eq!(loaded, settings);
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// A pick is the slot's, not the user's: the settings name the own choice
/// by one fixed value, and only the pipeline's settings carry the pick.
#[test]
fn a_new_pick_changes_no_user_settings() {
    let user = UserSettings {
        style: CoverStyle::Emoji,
        emoji: OWN,
        ..UserSettings::default()
    };
    let (a, b) = (
        user.pipeline_with(None, Some(pick(2))),
        user.pipeline_with(None, Some(pick(3))),
    );
    assert_eq!(a.render.emoji, EmojiChoice::Own(pick(2)));
    assert_eq!(b.render.emoji, EmojiChoice::Own(pick(3)));
    assert_ne!(a, b);
    assert_eq!(user.emoji, OWN);
    // With no picture held, and through `pipeline`, the stored value.
    assert_eq!(user.pipeline_with(None, None).render.emoji, OWN);
    assert_eq!(user.pipeline(true).render.emoji, OWN);
    // A bundled choice is sent as it is, whatever is held.
    let cat = UserSettings {
        emoji: EmojiChoice::Cat,
        ..user
    };
    let sent = cat.pipeline_with(None, Some(pick(2))).render.emoji;
    assert_eq!(sent, EmojiChoice::Cat);
}
