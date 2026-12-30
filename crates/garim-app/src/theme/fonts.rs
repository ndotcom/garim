// SPDX-License-Identifier: GPL-3.0-or-later
//! The window's typeface: the three bundled Pretendard JP faces, registered
//! with egui, and the font of each text token.
//!
//! Invariants:
//! - The faces are `assets/fonts/pretendard/PretendardJP-{Regular,Medium,Bold}.otf`,
//!   embedded byte for byte (ADR-0005: shipped unmodified, licence in
//!   `assets/fonts/pretendard/OFL.txt`). Embedding with
//!   `FontData::from_static(include_bytes!(..))` follows Rerun, which loads
//!   its bundled faces the same way into `FontDefinitions`.
//! - No other font is registered: the definitions start from
//!   `FontDefinitions::empty()`, and the workspace builds egui without its
//!   default fonts.
//! - egui's monospace text style is drawn with Regular; no monospace face is
//!   shipped.

use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily, FontId, RichText};

use super::tokens::{TextToken, Weight};

const REGULAR: &str = "PretendardJP-Regular";
const MEDIUM: &str = "PretendardJP-Medium";
const BOLD: &str = "PretendardJP-Bold";

const FACES: [(&str, &[u8]); 3] = [
    (
        REGULAR,
        include_bytes!("../../../../assets/fonts/pretendard/PretendardJP-Regular.otf"),
    ),
    (
        MEDIUM,
        include_bytes!("../../../../assets/fonts/pretendard/PretendardJP-Medium.otf"),
    ),
    (
        BOLD,
        include_bytes!("../../../../assets/fonts/pretendard/PretendardJP-Bold.otf"),
    ),
];

/// Garim's font definitions for `Context::set_fonts`: the three faces, and
/// the families [`family`] names.
pub fn definitions() -> FontDefinitions {
    let mut definitions = FontDefinitions::empty();
    for (name, bytes) in FACES {
        let data = Arc::new(FontData::from_static(bytes));
        definitions.font_data.insert(name.to_owned(), data);
    }
    for (family, face) in [
        (FontFamily::Proportional, REGULAR),
        (FontFamily::Monospace, REGULAR),
        (family(Weight::Medium), MEDIUM),
        (family(Weight::Bold), BOLD),
    ] {
        definitions.families.insert(family, vec![face.to_owned()]);
    }
    definitions
}

/// The egui family that draws `weight`. Only valid on a context that has
/// [`definitions`] installed; elsewhere no font is bound to the named
/// families and egui only logs a warning.
pub fn family(weight: Weight) -> FontFamily {
    match weight {
        Weight::Regular => FontFamily::Proportional,
        Weight::Medium => FontFamily::Name("medium".into()),
        Weight::Bold => FontFamily::Name("bold".into()),
    }
}

/// The font of `token`: its size and the family of its weight.
pub fn font_id(token: &TextToken) -> FontId {
    FontId::new(token.size, family(token.weight))
}

/// `text` in the style of `token`, line height included.
pub fn rich(text: impl Into<String>, token: &TextToken) -> RichText {
    RichText::new(text)
        .font(font_id(token))
        .line_height(Some(token.line_height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Locale, Strings, TRAY_IDS, UPDATE_NEWER_ID};
    use crate::platform::System;
    use crate::start::START_IDS;
    use crate::theme::tokens::TEXT;
    use crate::updater::Version;
    use crate::view_model::{AppName, Picture, STATE_IDS, STRIP_CLOSE_ID, one_view_per_row};
    use crate::window::chrome::WINDOW_IDS;
    use crate::window::controls::CONTROLS_IDS;
    use crate::window::help_view::HELP_IDS;

    /// The installer's outcome line that takes the running version.
    const OUTCOME_INSTALLED_ID: &str = "about-update-outcome-installed";
    use crate::window::info_view::{ABOUT_IDS, INSTALL_LINE_IDS};
    use crate::window::main_view::NOTICE_ID;
    use crate::window::settings_view::{SETTINGS_IDS, SETTINGS_NAME_IDS};
    use crate::window::setup_view::SETUP_IDS;
    use std::collections::BTreeSet;

    const WEIGHTS: [Weight; 3] = [Weight::Regular, Weight::Medium, Weight::Bold];

    /// A headless context with the fonts installed and one pass run, after
    /// which egui's font atlas answers `has_glyphs`.
    fn context() -> egui::Context {
        let ctx = egui::Context::default();
        ctx.set_fonts(definitions());
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        // No renderer takes the font atlas here; egui asserts in debug
        // builds that an unhandled texture update is cleared, not dropped.
        output.textures_delta.clear();
        ctx
    }

    fn has_glyphs(ctx: &egui::Context, weight: Weight, text: &str) -> bool {
        let font = FontId::new(14.0, family(weight));
        ctx.fonts_mut(|fonts| fonts.has_glyphs(&font, text))
    }

    #[test]
    fn pretendard_three_faces_load() {
        let ctx = context();
        for weight in WEIGHTS {
            assert!(has_glyphs(&ctx, weight, "가Aa1"), "{weight:?}");
            // Control: a script Pretendard JP does not cover reads as missing,
            // so the glyph checks here and below can fail.
            assert!(!has_glyphs(&ctx, weight, "क"), "{weight:?}");
        }
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// The `(file, SHA-256)` rows of the font directory's README: table rows
    /// whose first cell is a name in backticks ending in `.otf`. Read by
    /// lines, so LF and CRLF agree.
    fn readme_hashes() -> Vec<(String, String)> {
        include_str!("../../../../assets/fonts/pretendard/README.md")
            .lines()
            .filter_map(|line| {
                let mut quoted = line.trim_end().strip_prefix("| `")?.split('`').step_by(2);
                let name = quoted.next()?;
                let hash = quoted.last()?;
                name.ends_with(".otf")
                    .then(|| (name.to_owned(), hash.to_owned()))
            })
            .collect()
    }

    #[test]
    fn the_bundled_faces_are_the_files_the_readme_names() {
        let rows = readme_hashes();
        let names: BTreeSet<_> = rows.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert_eq!(
            names,
            BTreeSet::from([
                "PretendardJP-Bold.otf",
                "PretendardJP-Medium.otf",
                "PretendardJP-Regular.otf"
            ])
        );
        for (name, bytes) in FACES {
            let file = format!("{name}.otf");
            let row = rows.iter().find(|(row, _)| *row == file);
            let (_, pinned) = row.unwrap_or_else(|| panic!("no README row for {file}"));
            assert_eq!(&sha256_hex(bytes), pinned, "{file}");
        }
    }

    /// The characters of a table under `tests/fixtures/jis_x_0208/`: one per
    /// line, `#` lines and a trailing `\r` ignored, so a CRLF checkout reads
    /// as LF.
    fn table(text: &str) -> Vec<char> {
        text.lines()
            .map(|line| line.trim_end_matches('\r'))
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| {
                let mut chars = line.chars();
                let (Some(c), None) = (chars.next(), chars.next()) else {
                    panic!("not one character: {line:?}");
                };
                c
            })
            .collect()
    }

    #[test]
    fn the_table_reader_skips_comments_and_reads_lf_and_crlf_alike() {
        let lf = table("# a header\n亜\n唖\n");
        let crlf = table("# a header\r\n亜\r\n唖\r\n");
        assert_eq!(lf, ['亜', '唖']);
        assert_eq!(crlf, lf);
    }

    const KANJI: &str = include_str!("../../tests/fixtures/jis_x_0208/jis-x-0208-kanji.txt");
    const KANA: &str = include_str!("../../tests/fixtures/jis_x_0208/jis-x-0208-kana.txt");

    /// The two tables, checked to be what their headers say: 6,355 distinct
    /// kanji, level 1 (ending 腕, 47-51) then level 2 (from 弌, 48-01, to
    /// 熙, 84-06), all in U+4E00..U+9FFF; 83 hiragana then 86 katakana.
    fn jis_x_0208() -> (Vec<char>, Vec<char>) {
        let kanji = table(KANJI);
        assert_eq!(kanji.len(), 6_355);
        assert_eq!(kanji.iter().collect::<BTreeSet<_>>().len(), 6_355);
        assert_eq!((kanji[2_964], kanji[2_965]), ('腕', '弌'));
        assert_eq!(kanji.last(), Some(&'熙'));
        assert!(kanji.iter().all(|c| ('\u{4E00}'..='\u{9FFF}').contains(c)));
        let kana = table(KANA);
        assert_eq!(kana.len(), 169);
        let (hiragana, katakana) = kana.split_at(83);
        assert!(hiragana.iter().all(|c| ('ぁ'..='ん').contains(c)));
        assert!(katakana.iter().all(|c| ('ァ'..='ヶ').contains(c)));
        assert_eq!(kana.iter().collect::<BTreeSet<_>>().len(), 169);
        // Counts and boundaries miss a character swapped for another of
        // the same range; the hashes `SOURCES.md` states for the data pin
        // every one.
        assert_eq!(sha256_hex(&table_data(&kanji)), KANJI_SHA256, "kanji");
        assert_eq!(sha256_hex(&table_data(&kana)), KANA_SHA256, "kana");
        (kanji, kana)
    }

    const KANJI_SHA256: &str = "468cb120cbd5be73b64d896b247e61de0c4b3bb1753856f89da7768797239509";
    const KANA_SHA256: &str = "a350a29478c1aff3b5b7ac50ceebd013728e0016d6d908cf006330242acf36ca";

    /// A table's data lines as the generating script wrote them: each
    /// character followed by `\n`, in UTF-8.
    fn table_data(chars: &[char]) -> Vec<u8> {
        chars
            .iter()
            .map(|c| format!("{c}\n"))
            .collect::<String>()
            .into_bytes()
    }

    /// A headless context in which `face` alone draws the proportional
    /// family, so that the answer is that file's and no other's.
    fn context_of_one_face(name: &str, bytes: &'static [u8]) -> egui::Context {
        let mut definitions = FontDefinitions::empty();
        let data = Arc::new(FontData::from_static(bytes));
        definitions.font_data.insert(name.to_owned(), data);
        definitions
            .families
            .insert(FontFamily::Proportional, vec![name.to_owned()]);
        let ctx = egui::Context::default();
        ctx.set_fonts(definitions);
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
        ctx
    }

    #[test]
    fn each_face_holds_japanese_and_korean_and_no_devanagari() {
        let (kanji, kana) = jis_x_0208();
        let hangul: Vec<char> = ('\u{AC00}'..='\u{D7A3}').collect();
        let font = FontId::proportional(14.0);
        for (name, bytes) in FACES {
            let ctx = context_of_one_face(name, bytes);
            let missing = |chars: &[char]| {
                ctx.fonts_mut(|f| chars.iter().filter(|c| !f.has_glyph(&font, **c)).count())
            };
            assert_eq!(missing(&kanji), 0, "{name}: kanji missing of 6,355");
            assert_eq!(missing(&kana), 0, "{name}: kana missing of 169");
            assert_eq!(missing(&hangul), 0, "{name}: Hangul missing of 11,172");
            // Control: a script the face does not cover reads as missing.
            assert_eq!(missing(&['\u{0915}']), 1, "{name}: has U+0915");
        }
    }

    #[test]
    fn each_text_token_uses_the_family_of_its_weight() {
        for (name, token) in TEXT {
            let font = font_id(&token);
            assert_eq!(font.family, family(token.weight), "{name}");
            assert_eq!(font.size, token.size, "{name}");
        }
        let definitions = definitions();
        let faces: BTreeSet<_> = WEIGHTS
            .iter()
            .map(|weight| definitions.families[&family(*weight)].clone())
            .collect();
        assert_eq!(faces.len(), 3, "two weights share a face: {faces:?}");
        for face in faces.iter().flatten() {
            assert!(definitions.font_data.contains_key(face), "{face}");
        }
    }

    /// `usWeightClass` from an OpenType file's `OS/2` table: `numTables` is
    /// the big-endian u16 at byte 4, 16-byte table records (tag, checksum,
    /// offset, length) start at byte 12, and the weight class is the u16 at
    /// the table's offset + 4.
    fn weight_class(file: &[u8]) -> u16 {
        let u16_at = |at: usize| u16::from_be_bytes([file[at], file[at + 1]]);
        let u32_at = |at: usize| u32::from_be_bytes(file[at..at + 4].try_into().unwrap());
        let tables = usize::from(u16_at(4));
        let record = (0..tables)
            .map(|i| 12 + 16 * i)
            .find(|&record| &file[record..record + 4] == b"OS/2")
            .expect("an OS/2 table");
        u16_at(u32_at(record + 8) as usize + 4)
    }

    /// The weight class of the one face bound to `family`.
    fn bound_weight_class(definitions: &FontDefinitions, family: &FontFamily) -> u16 {
        let [face] = definitions.families[family].as_slice() else {
            panic!("{family:?} is not bound to exactly one face");
        };
        weight_class((*definitions.font_data[face].font).as_ref())
    }

    #[test]
    fn each_family_is_bound_to_the_face_of_its_weight() {
        let definitions = definitions();
        for (weight, class) in [
            (Weight::Regular, 400),
            (Weight::Medium, 500),
            (Weight::Bold, 700),
        ] {
            let bound = bound_weight_class(&definitions, &family(weight));
            assert_eq!(bound, class, "{weight:?}");
        }
        let monospace = bound_weight_class(&definitions, &FontFamily::Monospace);
        assert_eq!(monospace, 400, "Monospace");
    }

    #[test]
    fn rich_text_carries_the_tokens_line_height() {
        use crate::theme::tokens::T4_MEDIUM;
        let text = egui::WidgetText::from(rich("마스크 색상", &T4_MEDIUM));
        let job = text.into_layout_job(
            &egui::Style::default(),
            egui::FontSelection::Default,
            egui::Align::Center,
        );
        let format = &job.sections[0].format;
        assert_eq!(format.font_id, font_id(&T4_MEDIUM));
        assert_eq!(format.line_height, Some(T4_MEDIUM.line_height));
    }

    #[test]
    fn no_default_font_is_registered() {
        let keys: BTreeSet<_> = definitions().font_data.into_keys().collect();
        assert_eq!(
            keys,
            BTreeSet::from([REGULAR.into(), MEDIUM.into(), BOLD.into()])
        );
    }

    /// Every state message formatted as the window formats it, with its id,
    /// from views of every row with and without an app's name, every start
    /// line, every string of the window's frame, of its controls, of
    /// Settings, of its information screens (the lines that take a version
    /// formatted with one), of the setup view and of Help, the two Settings messages
    /// that take a camera's name (`Strings::with_camera_name`, with an
    /// ASCII name and a Korean one), and every tray string (the quit
    /// question's sentence as `Strings::quit_ask` formats it, with the name
    /// `Zoom` and without a name).
    fn every_text(strings: &Strings) -> Vec<(&'static str, String)> {
        let mut texts = vec![(STRIP_CLOSE_ID, strings.label(STRIP_CLOSE_ID))];
        let plain = [
            START_IDS,
            WINDOW_IDS,
            CONTROLS_IDS,
            SETTINGS_IDS,
            ABOUT_IDS,
            SETUP_IDS,
            HELP_IDS,
        ];
        for ids in plain {
            let plain_ids = ids.iter().filter(|id| {
                **id != UPDATE_NEWER_ID
                    && **id != OUTCOME_INSTALLED_ID
                    && **id != NOTICE_ID
                    && !INSTALL_LINE_IDS.contains(id)
            });
            texts.extend(plain_ids.map(|id| (*id, strings.label(id))));
        }
        // 버전's newer-version sentence and its install lines take a
        // version, so they are formatted as `Strings::update_newer` and
        // `Strings::install_line` format them; `label` would return the id.
        let version = Version::parse("0.2.0").expect("a version");
        let newer = strings.update_newer(&version, "2026-12-31");
        texts.push((UPDATE_NEWER_ID, newer));
        for id in INSTALL_LINE_IDS {
            texts.push((id, strings.install_line(id, &version)));
        }
        // The notice row's sentence names the version Garim is about to
        // install.
        texts.push((NOTICE_ID, strings.install_line(NOTICE_ID, &version)));
        // The installer's outcome line names the running version.
        texts.push((
            OUTCOME_INSTALLED_ID,
            strings.update_outcome(OUTCOME_INSTALLED_ID, "0.2.0"),
        ));
        for id in SETTINGS_NAME_IDS {
            for name in ["Desk Cam", "내장 카메라"] {
                texts.push((*id, strings.with_camera_name(id, name)));
            }
        }
        let zoom = AppName("Zoom".to_owned());
        for id in TRAY_IDS {
            let text = match *id {
                "tray-quit-ask" => strings.quit_ask(Some(&zoom)),
                "tray-quit-ask-no-app" => strings.quit_ask(None),
                _ => strings.label(id),
            };
            texts.push((*id, text));
        }
        for view in one_view_per_row() {
            texts.push((view.badge.id(), strings.text(&view.badge)));
            match view.picture {
                Picture::Preview { strip } | Picture::Nothing { strip } => {
                    if let Some(strip) = strip {
                        texts.push((strip.id(), strings.text(&strip)));
                    }
                }
                Picture::Panel { title, body } => {
                    texts.push((title, strings.label(title)));
                    texts.push((body, strings.label(body)));
                }
            }
            if let Some(action) = view.action {
                texts.push((action.label_id(), strings.label(action.label_id())));
            }
        }
        texts
    }

    #[test]
    fn every_shipped_and_pseudo_string_has_its_glyphs() {
        let ctx = context();
        let systems = [System::Macos, System::Windows, System::Linux];
        // The pseudo texts must really be transformed, or the glyph check
        // below would only repeat English's.
        for system in systems {
            let english = every_text(&Strings::for_system(Locale::En, system));
            let pseudo = every_text(&Strings::for_system(Locale::Pseudo, system));
            for ((id, source), (_, text)) in english.iter().zip(&pseudo) {
                assert_ne!(text, source, "{id}: pseudo text not transformed");
                if source.chars().any(char::is_alphabetic) {
                    assert!(!text.is_ascii(), "{id}: no accented letter: {text}");
                }
            }
        }
        let shipped: BTreeSet<_> = STATE_IDS
            .iter()
            .chain(START_IDS)
            .chain(WINDOW_IDS)
            .chain(TRAY_IDS)
            .chain(CONTROLS_IDS)
            .chain(SETTINGS_IDS)
            .chain(SETTINGS_NAME_IDS)
            .chain(ABOUT_IDS)
            .chain(SETUP_IDS)
            .chain(HELP_IDS)
            .copied()
            .collect();
        let locales: Vec<Locale> = Locale::SHIPPED
            .into_iter()
            .chain([Locale::Pseudo])
            .collect();
        let pairs = systems
            .iter()
            .flat_map(|&s| locales.iter().map(move |&locale| (locale, s)));
        for (locale, system) in pairs {
            let texts = every_text(&Strings::for_system(locale, system));
            let seen: BTreeSet<_> = texts.iter().map(|(id, _)| *id).collect();
            assert_eq!(seen, shipped, "{locale:?} {system:?}");
            for (id, text) in &texts {
                for weight in WEIGHTS {
                    let missing: String = text
                        .chars()
                        .filter(|c| !has_glyphs(&ctx, weight, &c.to_string()))
                        .collect();
                    assert!(
                        missing.is_empty(),
                        "{locale:?} {id} {weight:?}: {missing:?}"
                    );
                }
            }
        }
    }
}
