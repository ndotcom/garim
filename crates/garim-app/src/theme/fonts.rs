// SPDX-License-Identifier: GPL-3.0-or-later
//! The window's typeface: the three bundled Pretendard faces, registered
//! with egui, and the font of each text token.
//!
//! Invariants:
//! - The faces are `assets/fonts/pretendard/Pretendard-{Regular,Medium,Bold}.otf`,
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

const REGULAR: &str = "Pretendard-Regular";
const MEDIUM: &str = "Pretendard-Medium";
const BOLD: &str = "Pretendard-Bold";

const FACES: [(&str, &[u8]); 3] = [
    (
        REGULAR,
        include_bytes!("../../../../assets/fonts/pretendard/Pretendard-Regular.otf"),
    ),
    (
        MEDIUM,
        include_bytes!("../../../../assets/fonts/pretendard/Pretendard-Medium.otf"),
    ),
    (
        BOLD,
        include_bytes!("../../../../assets/fonts/pretendard/Pretendard-Bold.otf"),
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
    use crate::i18n::{Locale, Strings};
    use crate::theme::tokens::TEXT;
    use crate::view_model::{
        AppName, Picture, PipelineStatus, Readers, STATE_IDS, StateView, state_view,
    };
    use garim_core::{CaptureErrorKind, FaceLostSetting, PolicyOutput, WholeFrameFill};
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
            // Control: a script Pretendard does not cover reads as missing,
            // so the glyph checks here and below can fail.
            assert!(!has_glyphs(&ctx, weight, "क"), "{weight:?}");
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
        let text = egui::WidgetText::from(rich("마스크 색", &T4_MEDIUM));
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

    fn status(policy: PolicyOutput, app: Option<&str>) -> PipelineStatus {
        PipelineStatus {
            policy,
            capture_error: None,
            readers: Readers::Reading,
            normal_camera_in_use: false,
            garim_camera_app: app.map(|name| AppName(name.to_owned())),
            normal_camera_app: None,
        }
    }

    /// Views for every decided row, with and without an app's name, built as
    /// `i18n`'s own tests build them.
    fn every_view() -> Vec<StateView> {
        let lost = PolicyOutput::FaceNotFound;
        let mut statuses = Vec::new();
        for app in [None, Some("Zoom")] {
            let base = status(PolicyOutput::Covered, app);
            statuses.extend([
                PipelineStatus {
                    readers: Readers::NoReader,
                    ..base.clone()
                },
                PipelineStatus {
                    capture_error: Some(CaptureErrorKind::Permission),
                    ..base.clone()
                },
                PipelineStatus {
                    normal_camera_in_use: true,
                    normal_camera_app: base.garim_camera_app.clone(),
                    ..base.clone()
                },
            ]);
            statuses.extend(
                [
                    PolicyOutput::Covered,
                    lost(FaceLostSetting::StrongBlur),
                    lost(FaceLostSetting::WholeFrameCover(WholeFrameFill::Solid)),
                    lost(FaceLostSetting::WholeFrameCover(WholeFrameFill::Image)),
                    lost(FaceLostSetting::ShowAsIs),
                ]
                .map(|policy| status(policy, app)),
            );
        }
        statuses.iter().filter_map(state_view).collect()
    }

    /// Every state message formatted as the window formats it, with its id.
    fn every_text(strings: &Strings) -> Vec<(&'static str, String)> {
        let mut texts = Vec::new();
        for view in every_view() {
            texts.push((view.badge.id(), strings.text(&view.badge)));
            match view.picture {
                Picture::Preview { strip: Some(strip) } => {
                    texts.push((strip.id(), strings.text(&strip)));
                }
                Picture::Preview { strip: None } => {}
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
        // The pseudo texts must really be transformed, or the glyph check
        // below would only repeat English's.
        let english = every_text(&Strings::new(Locale::En));
        let pseudo = every_text(&Strings::new(Locale::Pseudo));
        for ((id, source), (_, text)) in english.iter().zip(&pseudo) {
            assert_ne!(text, source, "{id}: pseudo text not transformed");
            if source.chars().any(char::is_alphabetic) {
                assert!(!text.is_ascii(), "{id}: no accented letter: {text}");
            }
        }
        for locale in [Locale::En, Locale::Ko, Locale::Pseudo] {
            let texts = every_text(&Strings::new(locale));
            let seen: BTreeSet<_> = texts.iter().map(|(id, _)| *id).collect();
            assert_eq!(seen, STATE_IDS.iter().copied().collect(), "{locale:?}");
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
