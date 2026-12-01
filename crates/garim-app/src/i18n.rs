// SPDX-License-Identifier: GPL-3.0-or-later
//! The window's strings: the Fluent files under `i18n/<locale>/`, embedded
//! in the binary, the choice of locale, and the pseudo-locale that shows
//! text the files do not hold (ui-spec section 8).
//!
//! Invariants:
//! - `en` is the source and the fallback: a message missing or failing in
//!   the chosen locale is taken from `en`, and failing there the identifier
//!   itself is shown, never an empty string (Ruffle shows the id, P5).
//! - No directional isolation marks: egui's shaping draws them as boxes
//!   (plan H6).
//! - An application's name is a value, never part of the transformed text.
//! - Called by the UI thread, never on the frame path; it allocates.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashSet;

use fluent_bundle::{FluentArgs, FluentBundle, FluentResource};
use fluent_langneg::{NegotiationStrategy, negotiate_languages};
use unic_langid::LanguageIdentifier;

use crate::view_model::Message;

const EN_STATE: &str = include_str!("../../../i18n/en/state.ftl");
const KO_STATE: &str = include_str!("../../../i18n/ko/state.ftl");

/// The locales Garim ships. [`Locale::En`] is the source and the fallback.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Locale {
    /// English.
    En,
    /// Korean.
    Ko,
    /// `en` through the pseudo transform (accents, longer text, brackets);
    /// for tests and debug builds only.
    Pseudo,
}

/// What the user chose under 언어 in Settings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LanguageChoice {
    /// Follow the system's languages.
    System,
    /// English, whatever the system says.
    En,
    /// Korean, whatever the system says.
    Ko,
}

/// The locale for `choice`: the choice itself unless it is
/// [`LanguageChoice::System`]; otherwise the first of `system` (most
/// preferred first) that negotiates to a shipped locale; otherwise `En`.
/// A tag that does not parse is skipped. Pure; never fails.
pub fn resolve(choice: LanguageChoice, system: &[String]) -> Locale {
    match choice {
        LanguageChoice::En => return Locale::En,
        LanguageChoice::Ko => return Locale::Ko,
        LanguageChoice::System => {}
    }
    let requested: Vec<LanguageIdentifier> = system
        .iter()
        .filter_map(|tag| normalised(tag).parse().ok())
        .collect();
    let shipped = [langid("en"), langid("ko")];
    // Filtering, as i18n-embed negotiates (P5); the result keeps the order
    // of `requested`, so its first entry is the most preferred.
    let negotiated = negotiate_languages(
        &requested,
        &shipped,
        Some(&shipped[0]),
        NegotiationStrategy::Filtering,
    );
    match negotiated.first() {
        Some(id) if id.language.as_str() == "ko" => Locale::Ko,
        _ => Locale::En,
    }
}

/// A POSIX locale name as a BCP 47 tag: `ko_KR.UTF-8@euro` becomes `ko-KR`.
/// `C` and `POSIX` stay as they are and match no shipped locale.
fn normalised(tag: &str) -> String {
    let end = tag.find(['.', '@']).unwrap_or(tag.len());
    tag[..end].replace('_', "-")
}

/// A language identifier from a constant tag; the default identifier if the
/// tag does not parse.
fn langid(tag: &str) -> LanguageIdentifier {
    tag.parse().unwrap_or_default()
}

/// The system's preferred languages, most preferred first, as the system
/// writes them (BCP 47 or POSIX tags); empty when it reports none.
pub fn system_languages() -> Vec<String> {
    sys_locale::get_locales().collect()
}

/// The formatted strings of one locale, with `en` behind it.
pub struct Strings {
    pseudo: bool,
    chosen: FluentBundle<FluentResource>,
    english: FluentBundle<FluentResource>,
    /// The ids already logged as missing.
    missed: RefCell<HashSet<String>>,
}

impl Strings {
    /// The strings of `locale`. Never fails: the embedded files are checked
    /// by this module's tests; at run time whatever parsed is kept and the
    /// errors are logged.
    pub fn new(locale: Locale) -> Strings {
        let source = match locale {
            Locale::En | Locale::Pseudo => EN_STATE,
            Locale::Ko => KO_STATE,
        };
        Strings::from_sources(locale, source, EN_STATE)
    }

    /// The text of a view-model message, its application name as `$app`.
    /// A message that is missing or fails to format (an argument missing)
    /// in the locale is taken from `en`; failing there too, the identifier
    /// is returned.
    pub fn text(&self, message: &Message) -> String {
        self.format(message.id(), message.app().map(|app| app.0.as_str()))
    }

    /// The text of the message `id`, which takes no argument (an action's
    /// label, a panel's title or sentence). Falls back as [`Strings::text`]
    /// does.
    pub fn label(&self, id: &str) -> String {
        self.format(id, None)
    }

    fn from_sources(locale: Locale, chosen: &str, english: &str) -> Strings {
        let (tag, pseudo) = match locale {
            Locale::En => ("en", false),
            Locale::Ko => ("ko", false),
            Locale::Pseudo => ("en-XA", true),
        };
        Strings {
            pseudo,
            chosen: bundle_for(tag, chosen, pseudo),
            english: bundle_for("en", english, false),
            missed: RefCell::default(),
        }
    }

    fn format(&self, id: &str, app: Option<&str>) -> String {
        let text = format_in(&self.chosen, id, app)
            .or_else(|| format_in(&self.english, id, app))
            .unwrap_or_else(|| {
                // Once per id: the window formats every frame it repaints.
                if self.missed.borrow_mut().insert(id.to_owned()) {
                    tracing::debug!(id, "message missing; showing its identifier");
                }
                id.to_owned()
            });
        // The transform sees one text element at a time, so the brackets
        // that mark one message as one unit are added here (P5, Android).
        if self.pseudo {
            format!("[{text}]")
        } else {
            text
        }
    }
}

/// `id` formatted in `bundle`, or `None` when it is missing or any error
/// occurred (a missing argument would otherwise show as `{$app}`).
fn format_in(bundle: &FluentBundle<FluentResource>, id: &str, app: Option<&str>) -> Option<String> {
    let pattern = bundle.get_message(id)?.value()?;
    let mut args = FluentArgs::new();
    if let Some(app) = app {
        args.set("app", app);
    }
    let mut errors = Vec::new();
    let text = bundle.format_pattern(pattern, Some(&args), &mut errors);
    errors.is_empty().then(|| text.into_owned())
}

fn bundle_for(tag: &str, source: &str, pseudo: bool) -> FluentBundle<FluentResource> {
    let mut bundle = FluentBundle::new(vec![langid(tag)]);
    // Directional isolation marks are drawn as boxes by egui (plan H6).
    bundle.set_use_isolating(false);
    if pseudo {
        bundle.set_transform(Some(pseudo_transform));
    }
    let resource =
        FluentResource::try_new(source.to_owned()).unwrap_or_else(|(partial, errors)| {
            tracing::error!(tag, count = errors.len(), "string file has syntax errors");
            partial
        });
    if let Err(errors) = bundle.add_resource(resource) {
        tracing::error!(
            tag,
            count = errors.len(),
            "string file has duplicate messages"
        );
    }
    bundle
}

// The look-alike letters follow fluent-pseudo 0.3.3's `TRANSFORM_SMALL_MAP`
// and `TRANSFORM_CAPS_MAP` (`fluent-pseudo/src/lib.rs`,
// https://github.com/projectfluent/fluent-rs @
// 0f87afbbc3fe7d20c61a3fc75cb5d0e123aefdda; Apache-2.0 OR MIT, Copyright
// 2017 Mozilla), with accented vowels and `ż`/`Ż` in place of `ẑ`/`Ẑ`.
// Listed in `THIRD_PARTY.md`.
const ACCENTED_LOWER: [char; 26] = [
    'ȧ', 'ƀ', 'ƈ', 'ḓ', 'ḗ', 'ƒ', 'ɠ', 'ħ', 'ī', 'ĵ', 'ķ', 'ŀ', 'ḿ', 'ƞ', 'ǿ', 'ƥ', 'ɋ', 'ř', 'ş',
    'ŧ', 'ŭ', 'ṽ', 'ẇ', 'ẋ', 'ẏ', 'ż',
];
const ACCENTED_UPPER: [char; 26] = [
    'Ȧ', 'Ɓ', 'Ƈ', 'Ḓ', 'Ḗ', 'Ƒ', 'Ɠ', 'Ħ', 'Ī', 'Ĵ', 'Ķ', 'Ŀ', 'Ḿ', 'Ƞ', 'Ǿ', 'Ƥ', 'Ɋ', 'Ř', 'Ş',
    'Ŧ', 'Ŭ', 'Ṽ', 'Ẇ', 'Ẋ', 'Ẏ', 'Ż',
];

fn accented(c: char) -> char {
    let table = match c {
        'a'..='z' => &ACCENTED_LOWER,
        'A'..='Z' => &ACCENTED_UPPER,
        _ => return c,
    };
    let index = usize::from(c.to_ascii_lowercase() as u8 - b'a');
    table.get(index).copied().unwrap_or(c)
}

/// The pseudo-locale's transform of one text element: every ASCII letter
/// accented, and the vowels repeated so the text grows by about 40 %
/// (ui-spec section 8; Firefox aims at 30 %, P5). Placeables' values, such
/// as an application's name, never pass through here.
fn pseudo_transform(text: &str) -> Cow<'_, str> {
    let is_vowel = |c: char| "aeiouAEIOU".contains(c);
    let vowels = text.chars().filter(|&c| is_vowel(c)).count();
    let extra = (text.chars().count() * 2).div_ceil(5);
    let mut out = String::with_capacity(text.len() * 3);
    let mut seen = 0;
    for c in text.chars() {
        let accented = accented(c);
        out.push(accented);
        if is_vowel(c) {
            // This vowel's share of `extra`, spread evenly over the vowels.
            let repeats = extra * (seen + 1) / vowels - extra * seen / vowels;
            out.extend(std::iter::repeat_n(accented, repeats));
            seen += 1;
        }
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_model::{
        AppName, Picture, PipelineStatus, Readers, STATE_IDS, StateView, state_view,
    };
    use garim_core::PolicyOutput;
    use proptest::prelude::*;
    use std::collections::{BTreeMap, BTreeSet};

    const FILES: [(&str, &str); 2] = [("en", EN_STATE), ("ko", KO_STATE)];

    fn takes_app(id: &str) -> bool {
        id.ends_with("-with-app") || id == "state-strip-normal-camera"
    }

    /// A file's message identifiers: lines `id = ...` (Fluent also allows
    /// `id=...`); the files use no terms and no attributes.
    fn ids_in(source: &str) -> BTreeSet<&str> {
        source.lines().filter_map(scanned_id).collect()
    }

    /// The id a line defines, if it is `^[a-z][a-z0-9-]*\s*=`.
    fn scanned_id(line: &str) -> Option<&str> {
        let (head, _) = line.split_once('=')?;
        let id = head.trim_end();
        let well_formed = id.starts_with(|c: char| c.is_ascii_lowercase())
            && id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        well_formed.then_some(id)
    }

    fn listed() -> BTreeSet<&'static str> {
        STATE_IDS.iter().copied().collect()
    }

    /// Formats `id` straight from `source`'s bundle, with errors.
    fn format_raw(source: &str, id: &str, app: Option<&str>) -> (String, usize) {
        let bundle = bundle_for("en", source, false);
        let message = bundle.get_message(id).expect("message exists");
        let pattern = message.value().expect("message has a value");
        let mut args = FluentArgs::new();
        if let Some(app) = app {
            args.set("app", app);
        }
        let mut errors = Vec::new();
        let text = bundle.format_pattern(pattern, Some(&args), &mut errors);
        (text.into_owned(), errors.len())
    }

    fn status_with_app(policy: PolicyOutput, app: Option<&str>) -> PipelineStatus {
        PipelineStatus {
            policy,
            capture_error: None,
            readers: Readers::Reading,
            normal_camera_in_use: false,
            garim_camera_app: app.map(|name| AppName(name.to_owned())),
            normal_camera_app: None,
        }
    }

    fn view_with_app(app: Option<&str>) -> StateView {
        state_view(&status_with_app(PolicyOutput::Covered, app)).expect("a decided row")
    }

    fn system(tags: &[&str]) -> Vec<String> {
        tags.iter().map(|tag| (*tag).to_owned()).collect()
    }

    // The files.

    #[test]
    fn every_ftl_file_parses_and_loads_without_error() {
        for (name, source) in FILES {
            let resource = FluentResource::try_new(source.to_owned());
            assert!(resource.is_ok(), "{name}: parse errors");
            let mut bundle = FluentBundle::<FluentResource>::new(Vec::new());
            let loaded = bundle.add_resource(resource.expect("checked above"));
            assert!(loaded.is_ok(), "{name}: load errors");
        }
    }

    #[test]
    fn every_state_id_exists_in_en_and_ko() {
        for (name, source) in FILES {
            let ids = ids_in(source);
            for id in STATE_IDS {
                assert!(ids.contains(id), "{name} lacks {id}");
            }
        }
    }

    #[test]
    fn en_and_ko_define_the_same_ids() {
        assert_eq!(ids_in(EN_STATE), ids_in(KO_STATE));
    }

    #[test]
    fn no_file_has_an_id_the_lists_do_not_name() {
        for (name, source) in FILES {
            assert!(ids_in(source).is_subset(&listed()), "{name}");
            // The line scan above would miss terms and attributes.
            for line in source.lines() {
                assert!(!line.starts_with(['-', '.']), "{name}: {line}");
            }
        }
    }

    /// Every line that starts an entry is one the id scan reads, so an id
    /// spelt `stateBadge` or `state_badge` cannot hide from the checks.
    #[test]
    fn every_entry_line_is_matched_by_the_id_scan() {
        for (name, source) in FILES {
            for line in source.lines() {
                let starts_entry = !line.trim().is_empty() && !line.starts_with(['#', ' ', '\t']);
                if starts_entry {
                    assert!(scanned_id(line).is_some(), "{name}: {line}");
                }
            }
        }
    }

    #[test]
    fn messages_with_app_use_the_app_argument_and_others_do_not() {
        for (name, source) in FILES {
            for id in ids_in(source) {
                let (with, errors) = format_raw(source, id, Some("Zoom"));
                assert_eq!(errors, 0, "{name} {id}");
                assert_eq!(with.contains("Zoom"), takes_app(id), "{name} {id}");
                let (_, errors) = format_raw(source, id, None);
                assert_eq!(errors > 0, takes_app(id), "{name} {id}");
            }
        }
    }

    /// No Korean particle that depends on the name's final consonant
    /// (이/가, 은/는, 을/를, 과/와, 으로/로, 이랑/랑, 이나/나, 이야/야,
    /// 이에요/예요, 아) follows `{ $app }` directly.
    #[test]
    fn no_korean_particle_follows_the_app_name() {
        let particles = [
            "이",
            "가",
            "은",
            "는",
            "을",
            "를",
            "과",
            "와",
            "으로",
            "로",
            "랑",
            "이랑",
            "나",
            "이나",
            "야",
            "이야",
            "예요",
            "이에요",
            "아",
        ];
        for line in KO_STATE.lines() {
            let mut rest = line;
            while let Some(start) = rest.find('{') {
                let Some(end) = rest[start..].find('}') else {
                    break;
                };
                let inside = rest[start + 1..start + end].trim();
                rest = &rest[start + end + 1..];
                if inside == "$app" {
                    assert!(!particles.iter().any(|p| rest.starts_with(p)), "{line}");
                }
            }
        }
    }

    /// Three rows of ui-spec section 4's table, copied from the spec.
    #[test]
    fn a_korean_string_of_the_spec_is_exact() {
        let korean = Strings::new(Locale::Ko);
        assert_eq!(
            korean.text(&view_with_app(Some("Zoom")).badge),
            "얼굴 가리는 중 · Zoom"
        );
        let resting = PipelineStatus {
            readers: Readers::NoReader,
            ..status_with_app(PolicyOutput::Covered, None)
        };
        let resting = state_view(&resting).expect("a decided row");
        assert_eq!(korean.text(&resting.badge), "쉬는 중");
        assert_eq!(
            korean.label("state-panel-permission-body"),
            "시스템 설정에서 가림의 카메라 사용을 켜 주세요"
        );
    }

    // Choosing the locale.

    #[test]
    fn the_choice_wins_over_the_system() {
        assert_eq!(resolve(LanguageChoice::En, &system(&["ko-KR"])), Locale::En);
        assert_eq!(resolve(LanguageChoice::Ko, &system(&["en-US"])), Locale::Ko);
    }

    #[test]
    fn a_korean_system_gets_korean() {
        assert_eq!(
            resolve(LanguageChoice::System, &system(&["ko-KR"])),
            Locale::Ko
        );
    }

    #[test]
    fn an_unshipped_first_language_falls_to_the_next() {
        let tags = system(&["fr-FR", "ko"]);
        assert_eq!(resolve(LanguageChoice::System, &tags), Locale::Ko);
    }

    #[test]
    fn the_most_preferred_match_wins() {
        let tags = system(&["ko-KR", "en-US"]);
        assert_eq!(resolve(LanguageChoice::System, &tags), Locale::Ko);
    }

    #[test]
    fn an_unshipped_language_falls_back_to_english() {
        assert_eq!(
            resolve(LanguageChoice::System, &system(&["fr"])),
            Locale::En
        );
        assert_eq!(resolve(LanguageChoice::System, &[]), Locale::En);
    }

    #[test]
    fn an_unparsable_tag_is_skipped() {
        let tags = system(&["@@not a tag", "ko"]);
        assert_eq!(resolve(LanguageChoice::System, &tags), Locale::Ko);
    }

    #[test]
    fn posix_tags_are_normalised() {
        for tag in ["ko_KR.UTF-8", "ko_KR@euro", "ko_KR.UTF-8@euro"] {
            assert_eq!(
                resolve(LanguageChoice::System, &system(&[tag])),
                Locale::Ko,
                "{tag}"
            );
        }
        for tag in ["C", "POSIX", "C.UTF-8"] {
            assert_eq!(
                resolve(LanguageChoice::System, &system(&[tag])),
                Locale::En,
                "{tag}"
            );
        }
    }

    proptest! {
        #[test]
        fn resolve_never_panics(tags in proptest::collection::vec(".{0,24}", 0..4)) {
            let _ = resolve(LanguageChoice::System, &tags);
        }
    }

    // Formatting and fallback.

    #[test]
    fn a_missing_id_shows_the_id() {
        let strings = Strings::new(Locale::En);
        assert_eq!(strings.label("no-such-id"), "no-such-id");
        assert_eq!(strings.label("no-such-id"), "no-such-id");
        assert_eq!(strings.missed.borrow().len(), 1, "logged once per id");
    }

    #[test]
    fn korean_strings_fall_back_to_the_english_file() {
        let korean = Strings::new(Locale::Ko);
        let fallback = format_in(&korean.english, "state-badge-resting", None);
        assert_eq!(fallback.as_deref(), Some("Resting"));
    }

    #[test]
    fn an_id_missing_in_korean_falls_back_to_english() {
        let strings =
            Strings::from_sources(Locale::Ko, "only-here = 한국어\n", "missing = English\n");
        assert_eq!(strings.label("missing"), "English");
        assert_eq!(strings.label("only-here"), "한국어");
    }

    #[test]
    fn a_message_without_its_app_shows_the_id_not_a_placeholder() {
        let id = "state-badge-face-covered-with-app";
        assert_eq!(Strings::new(Locale::En).label(id), id);
    }

    #[test]
    fn no_text_carries_directional_isolation_marks() {
        let marks = ['\u{2068}', '\u{2069}'];
        for locale in [Locale::En, Locale::Ko] {
            let text = Strings::new(locale).text(&view_with_app(Some("Zoom")).badge);
            assert!(!text.contains(marks), "{locale:?}: {text:?}");
        }
    }

    // The pseudo-locale (Android's checks, P5).

    /// Views for every decided row, with and without an app's name (`Zoom`).
    fn every_view() -> Vec<StateView> {
        use garim_core::{CaptureErrorKind, FaceLostSetting, WholeFrameFill};
        let lost = |setting| PolicyOutput::FaceNotFound(setting);
        let policies = [
            PolicyOutput::Covered,
            lost(FaceLostSetting::StrongBlur),
            lost(FaceLostSetting::WholeFrameCover(WholeFrameFill::Solid)),
            lost(FaceLostSetting::WholeFrameCover(WholeFrameFill::Image)),
            lost(FaceLostSetting::ShowAsIs),
        ];
        let mut views = Vec::new();
        for app in [None, Some("Zoom")] {
            let base = status_with_app(PolicyOutput::Covered, app);
            let mut extra = vec![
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
            ];
            extra.extend(policies.map(|policy| status_with_app(policy, app)));
            views.extend(extra.iter().filter_map(state_view));
        }
        views
    }

    /// Every state message as the window formats it, through `text` and
    /// `label`, keyed by id; panics unless every id of `STATE_IDS` is seen.
    fn every_state_text(strings: &Strings) -> BTreeMap<&'static str, String> {
        let mut texts = BTreeMap::new();
        for view in every_view() {
            texts.insert(view.badge.id(), strings.text(&view.badge));
            match view.picture {
                Picture::Preview { strip } => {
                    if let Some(strip) = strip {
                        texts.insert(strip.id(), strings.text(&strip));
                    }
                }
                Picture::Panel { title, body } => {
                    texts.insert(title, strings.label(title));
                    texts.insert(body, strings.label(body));
                }
            }
            if let Some(action) = view.action {
                texts.insert(action.label_id(), strings.label(action.label_id()));
            }
        }
        assert_eq!(texts.keys().copied().collect::<BTreeSet<_>>(), listed());
        texts
    }

    #[test]
    fn every_state_string_is_pseudo_localised_as_one_unit() {
        let pseudo = every_state_text(&Strings::new(Locale::Pseudo));
        let english = every_state_text(&Strings::new(Locale::En));
        for ((id, text), (_, source)) in pseudo.iter().zip(&english) {
            let inner = text
                .strip_prefix('[')
                .and_then(|t| t.strip_suffix(']'))
                .unwrap_or_else(|| panic!("{id}: not one bracketed unit: {text}"));
            assert!(!inner.contains(['[', ']']), "{id}: {text}");
            let outside_app = inner.replace("Zoom", "");
            assert!(
                !outside_app.contains(|c: char| c.is_ascii_alphabetic()),
                "{id}: unaccented text: {text}"
            );
            let letters = source.chars().filter(|c| c.is_alphabetic()).count();
            if letters >= 10 {
                let (long, short) = (inner.chars().count(), source.chars().count());
                assert!(long * 10 >= short * 13, "{id}: {long} vs {short}");
            }
        }
    }

    #[test]
    fn the_app_name_is_not_transformed() {
        let pseudo = Strings::new(Locale::Pseudo);
        let text = pseudo.text(&view_with_app(Some("Zoom")).badge);
        assert!(text.contains("Zoom"), "{text}");
        assert!(text.starts_with('[') && text.ends_with(']'), "{text}");
        assert_eq!(text.matches(['[', ']']).count(), 2, "{text}");
        assert_eq!(
            text.chars().filter(|c| c.is_ascii_alphabetic()).count(),
            4,
            "{text}"
        );
    }
}
