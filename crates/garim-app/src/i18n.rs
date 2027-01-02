// SPDX-License-Identifier: GPL-3.0-or-later
//! The window's strings and the lines written when Garim cannot start: the
//! Fluent files under `i18n/<locale>/`, embedded in the binary, the choice
//! of locale, the per-system wording, and the pseudo-locale that shows text
//! the files do not hold (ui-spec section 8).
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

use crate::platform::{SYSTEM, System};
use crate::updater::Version;
use crate::view_model::{AppName, Message};

/// 버전's sentence for a newer release ([`Strings::update_newer`]), the
/// one message that takes `$version` and `$date`.
pub(crate) const UPDATE_NEWER_ID: &str = "about-update-newer";

/// The licence screen's sentence that Garim's own licence text comes with
/// Garim and that the GNU General Public License can also be read at an
/// address ([`Strings::licences_notice_texts`]); it says nothing of where
/// the listed parts' texts are. The one message that takes `$address`.
pub(crate) const LICENCES_NOTICE_TEXTS_ID: &str = "licences-notice-texts";

/// The nine files of the language whose directory under `i18n/` is `$tag`,
/// in the order [`Locale::files`] returns them; each locale's bundle holds
/// all of them.
macro_rules! files {
    ($tag:literal) => {
        [
            include_str!(concat!("../../../i18n/", $tag, "/state.ftl")),
            include_str!(concat!("../../../i18n/", $tag, "/start.ftl")),
            include_str!(concat!("../../../i18n/", $tag, "/window.ftl")),
            include_str!(concat!("../../../i18n/", $tag, "/tray.ftl")),
            include_str!(concat!("../../../i18n/", $tag, "/controls.ftl")),
            include_str!(concat!("../../../i18n/", $tag, "/settings.ftl")),
            include_str!(concat!("../../../i18n/", $tag, "/about.ftl")),
            include_str!(concat!("../../../i18n/", $tag, "/setup.ftl")),
            include_str!(concat!("../../../i18n/", $tag, "/help.ftl")),
        ]
    };
}

const EN_FILES: [&str; 9] = files!("en");
const KO_FILES: [&str; 9] = files!("ko");
const DE_FILES: [&str; 9] = files!("de");
const FR_FILES: [&str; 9] = files!("fr");
const ES_FILES: [&str; 9] = files!("es");
const PT_BR_FILES: [&str; 9] = files!("pt-BR");
const PL_FILES: [&str; 9] = files!("pl");
const TR_FILES: [&str; 9] = files!("tr");
const ID_FILES: [&str; 9] = files!("id");
const RU_FILES: [&str; 9] = files!("ru");
const UK_FILES: [&str; 9] = files!("uk");
const JA_FILES: [&str; 9] = files!("ja");

// The files by name, for the tests that read one of them.
#[cfg(test)]
const EN_STATE: &str = EN_FILES[0];
#[cfg(test)]
const KO_STATE: &str = KO_FILES[0];
#[cfg(test)]
const EN_START: &str = EN_FILES[1];
#[cfg(test)]
const KO_START: &str = KO_FILES[1];
#[cfg(test)]
const EN_WINDOW: &str = EN_FILES[2];
#[cfg(test)]
const KO_WINDOW: &str = KO_FILES[2];
#[cfg(test)]
const EN_TRAY: &str = EN_FILES[3];
#[cfg(test)]
const KO_TRAY: &str = KO_FILES[3];
#[cfg(test)]
const EN_CONTROLS: &str = EN_FILES[4];
#[cfg(test)]
const KO_CONTROLS: &str = KO_FILES[4];
#[cfg(test)]
const EN_SETTINGS: &str = EN_FILES[5];
#[cfg(test)]
const KO_SETTINGS: &str = KO_FILES[5];
#[cfg(test)]
const EN_ABOUT: &str = EN_FILES[6];
#[cfg(test)]
const KO_ABOUT: &str = KO_FILES[6];
#[cfg(test)]
const EN_SETUP: &str = EN_FILES[7];
#[cfg(test)]
const KO_SETUP: &str = KO_FILES[7];
#[cfg(test)]
const EN_HELP: &str = EN_FILES[8];
#[cfg(test)]
const KO_HELP: &str = KO_FILES[8];

/// The identifiers of `tray.ftl`, for the tests that hold the files to the
/// same list. `tray-quit-ask` takes `$app`; the others take no argument.
#[cfg(test)]
pub(crate) const TRAY_IDS: &[&str] = &[
    "tray-open",
    "tray-settings",
    "tray-help",
    "tray-quit",
    "tray-quit-ask-title",
    "tray-quit-ask",
    "tray-quit-ask-no-app",
    "tray-quit-ask-keep",
    "tray-quit-ask-quit",
];

/// The locales Garim ships. [`Locale::En`] is the source and the fallback.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Locale {
    /// English.
    En,
    /// Korean.
    Ko,
    /// German.
    De,
    /// French.
    Fr,
    /// Spanish.
    Es,
    /// Portuguese as written in Brazil.
    PtBr,
    /// Polish.
    Pl,
    /// Turkish.
    Tr,
    /// Indonesian.
    Id,
    /// Russian.
    Ru,
    /// Ukrainian.
    Uk,
    /// Japanese.
    Ja,
    /// `en` through the pseudo transform (accents, longer text, brackets);
    /// for tests and debug builds only.
    Pseudo,
}

/// What the user chose under 언어 in Settings. There is no pseudo locale
/// among the choices: it is for tests and debug builds only.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum LanguageChoice {
    /// Follow the system's languages; the default.
    #[default]
    System,
    /// English, whatever the system says.
    En,
    /// Korean, whatever the system says.
    Ko,
    /// German, whatever the system says.
    De,
    /// French, whatever the system says.
    Fr,
    /// Spanish, whatever the system says.
    Es,
    /// Portuguese as written in Brazil, whatever the system says.
    PtBr,
    /// Polish, whatever the system says.
    Pl,
    /// Turkish, whatever the system says.
    Tr,
    /// Indonesian, whatever the system says.
    Id,
    /// Russian, whatever the system says.
    Ru,
    /// Ukrainian, whatever the system says.
    Uk,
    /// Japanese, whatever the system says.
    Ja,
}

impl Locale {
    /// The shipped languages in the order the Language select lists them:
    /// by their own names in code-point order. [`Locale::Pseudo`] is not
    /// among them.
    pub const SHIPPED: [Locale; 12] = [
        Locale::Id,
        Locale::De,
        Locale::En,
        Locale::Es,
        Locale::Fr,
        Locale::Pl,
        Locale::PtBr,
        Locale::Tr,
        Locale::Ru,
        Locale::Uk,
        Locale::Ja,
        Locale::Ko,
    ];

    /// The BCP 47 tag: the directory under `i18n/`, the value stored in
    /// the settings file and the language an accessibility node carries.
    /// [`Locale::Pseudo`] is `en-XA`.
    pub const fn tag(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::Ko => "ko",
            Locale::De => "de",
            Locale::Fr => "fr",
            Locale::Es => "es",
            Locale::PtBr => "pt-BR",
            Locale::Pl => "pl",
            Locale::Tr => "tr",
            Locale::Id => "id",
            Locale::Ru => "ru",
            Locale::Uk => "uk",
            Locale::Ja => "ja",
            Locale::Pseudo => "en-XA",
        }
    }

    /// The id of the message that holds this language's own name, the
    /// same text in every language's file; [`Locale::Pseudo`] has
    /// English's.
    pub(crate) const fn endonym_id(self) -> &'static str {
        match self {
            Locale::En | Locale::Pseudo => "language-name-en",
            Locale::Ko => "language-name-ko",
            Locale::De => "language-name-de",
            Locale::Fr => "language-name-fr",
            Locale::Es => "language-name-es",
            Locale::PtBr => "language-name-pt-br",
            Locale::Pl => "language-name-pl",
            Locale::Tr => "language-name-tr",
            Locale::Id => "language-name-id",
            Locale::Ru => "language-name-ru",
            Locale::Uk => "language-name-uk",
            Locale::Ja => "language-name-ja",
        }
    }

    /// The nine embedded files; [`Locale::Pseudo`] reads English's.
    fn files(self) -> &'static [&'static str; 9] {
        match self {
            Locale::En | Locale::Pseudo => &EN_FILES,
            Locale::Ko => &KO_FILES,
            Locale::De => &DE_FILES,
            Locale::Fr => &FR_FILES,
            Locale::Es => &ES_FILES,
            Locale::PtBr => &PT_BR_FILES,
            Locale::Pl => &PL_FILES,
            Locale::Tr => &TR_FILES,
            Locale::Id => &ID_FILES,
            Locale::Ru => &RU_FILES,
            Locale::Uk => &UK_FILES,
            Locale::Ja => &JA_FILES,
        }
    }

    /// The shipped language whose tag is `tag`, compared exactly; never
    /// [`Locale::Pseudo`]. `None` for any other text.
    pub fn from_tag(tag: &str) -> Option<Locale> {
        Locale::SHIPPED
            .into_iter()
            .find(|locale| locale.tag() == tag)
    }
}

impl LanguageChoice {
    /// The language this choice fixes, or `None` for
    /// [`LanguageChoice::System`].
    pub const fn locale(self) -> Option<Locale> {
        match self {
            LanguageChoice::System => None,
            LanguageChoice::En => Some(Locale::En),
            LanguageChoice::Ko => Some(Locale::Ko),
            LanguageChoice::De => Some(Locale::De),
            LanguageChoice::Fr => Some(Locale::Fr),
            LanguageChoice::Es => Some(Locale::Es),
            LanguageChoice::PtBr => Some(Locale::PtBr),
            LanguageChoice::Pl => Some(Locale::Pl),
            LanguageChoice::Tr => Some(Locale::Tr),
            LanguageChoice::Id => Some(Locale::Id),
            LanguageChoice::Ru => Some(Locale::Ru),
            LanguageChoice::Uk => Some(Locale::Uk),
            LanguageChoice::Ja => Some(Locale::Ja),
        }
    }

    /// The choice that fixes `locale`; [`Locale::Pseudo`] has none.
    pub const fn fixed(locale: Locale) -> Option<LanguageChoice> {
        match locale {
            Locale::En => Some(LanguageChoice::En),
            Locale::Ko => Some(LanguageChoice::Ko),
            Locale::De => Some(LanguageChoice::De),
            Locale::Fr => Some(LanguageChoice::Fr),
            Locale::Es => Some(LanguageChoice::Es),
            Locale::PtBr => Some(LanguageChoice::PtBr),
            Locale::Pl => Some(LanguageChoice::Pl),
            Locale::Tr => Some(LanguageChoice::Tr),
            Locale::Id => Some(LanguageChoice::Id),
            Locale::Ru => Some(LanguageChoice::Ru),
            Locale::Uk => Some(LanguageChoice::Uk),
            Locale::Ja => Some(LanguageChoice::Ja),
            Locale::Pseudo => None,
        }
    }
}

/// The locale for `choice`: the choice itself unless it is
/// [`LanguageChoice::System`]; otherwise the first of `system` (most
/// preferred first) that negotiates to a shipped locale; otherwise `En`.
/// A tag that does not parse is skipped. Pure; never fails.
pub fn resolve(choice: LanguageChoice, system: &[String]) -> Locale {
    if let Some(locale) = choice.locale() {
        return locale;
    }
    let requested: Vec<LanguageIdentifier> = system
        .iter()
        .filter_map(|tag| normalised(tag).parse().ok())
        .collect();
    // English first, so that it is the default the negotiation falls to.
    let available: Vec<Locale> = std::iter::once(Locale::En)
        .chain(Locale::SHIPPED.into_iter().filter(|l| *l != Locale::En))
        .collect();
    let shipped: Vec<LanguageIdentifier> = available.iter().map(|l| langid(l.tag())).collect();
    // Filtering, as i18n-embed negotiates (P5); the result keeps the order
    // of `requested`, so its first entry is the most preferred. It returns
    // entries of `shipped`, so the language is found by its position there.
    let negotiated = negotiate_languages(
        &requested,
        &shipped,
        shipped.first(),
        NegotiationStrategy::Filtering,
    );
    negotiated
        .first()
        .and_then(|id| shipped.iter().position(|each| each == *id))
        .and_then(|at| available.get(at).copied())
        .unwrap_or(Locale::En)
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

/// The formatted strings of one locale, with `en` behind it, worded for one
/// system.
pub struct Strings {
    locale: Locale,
    pseudo: bool,
    system: System,
    chosen: FluentBundle<FluentResource>,
    english: FluentBundle<FluentResource>,
    /// The ids already logged as missing.
    missed: RefCell<HashSet<String>>,
}

impl Strings {
    /// The strings of `locale`, worded for this build's system
    /// ([`SYSTEM`]). Never fails: the embedded files are checked by this
    /// module's tests; at run time whatever parsed is kept and the errors
    /// are logged.
    pub fn new(locale: Locale) -> Strings {
        Strings::for_system(locale, SYSTEM)
    }

    /// The strings of `locale` worded for `system`, which need not be this
    /// build's. Never fails, as [`Strings::new`].
    pub fn for_system(locale: Locale, system: System) -> Strings {
        Strings::from_sources(locale, system, locale.files(), &EN_FILES)
    }

    /// The locale these strings were built for.
    pub fn locale(&self) -> Locale {
        self.locale
    }

    /// The system these strings are worded for, so a test draws a view
    /// for the system its strings are worded for.
    #[cfg(test)]
    pub(crate) fn system(&self) -> System {
        self.system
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

    /// The quit question's sentence, asked when a quit would cut an app's
    /// video: with the name of the application reading Garim Camera when
    /// it is known, else the sentence without a name. Falls back as
    /// [`Strings::text`] does.
    pub fn quit_ask(&self, app: Option<&AppName>) -> String {
        match app {
            Some(app) => self.format("tray-quit-ask", Some(&app.0)),
            None => self.label("tray-quit-ask-no-app"),
        }
    }

    /// The text of the message `id` that takes a camera's name as `$name`:
    /// Settings' camera group's default item with the camera it resolves
    /// to, and its item for a chosen camera that is not connected. The name
    /// enters only as that argument, never by concatenation, and as an
    /// argument it is shown as given (the pseudo locale does not transform
    /// it). Falls back as [`Strings::text`] does.
    pub fn with_camera_name(&self, id: &str, name: &str) -> String {
        self.format_with(id, &[("name", name)])
    }

    /// 버전's sentence for a newer release, with `version` as `$version`
    /// and its release date `date`, as the signed file wrote it, as
    /// `$date`; both enter only as arguments and are shown as given. Falls
    /// back as [`Strings::text`] does.
    pub(crate) fn update_newer(&self, version: &Version, date: &str) -> String {
        let version = version.to_string();
        self.format_with(UPDATE_NEWER_ID, &[("version", &version), ("date", date)])
    }

    /// One of 버전's install lines, `id`, with `version` as `$version`; it
    /// enters only as that argument and is shown as given. Falls back as
    /// [`Strings::text`] does.
    pub(crate) fn install_line(&self, id: &str, version: &Version) -> String {
        let version = version.to_string();
        self.format_with(id, &[("version", &version)])
    }

    /// One of 버전's lines about a Windows update, `id`, with `version`
    /// (the running build's, as shown) as `$version` where the message
    /// takes it; it enters only as that argument and is shown as given.
    /// Falls back as [`Strings::text`] does.
    pub(crate) fn update_outcome(&self, id: &str, version: &str) -> String {
        self.format_with(id, &[("version", version)])
    }

    /// The licence screen's sentence that Garim's own licence text comes
    /// with it, with `address`, where the licence can also be read, as
    /// `$address`; it enters only as that argument and is shown as given.
    /// Falls back as [`Strings::text`] does.
    pub(crate) fn licences_notice_texts(&self, address: &str) -> String {
        self.format_with(LICENCES_NOTICE_TEXTS_ID, &[("address", address)])
    }

    fn from_sources(locale: Locale, system: System, chosen: &[&str], english: &[&str]) -> Strings {
        let (tag, pseudo) = (locale.tag(), locale == Locale::Pseudo);
        Strings {
            locale,
            pseudo,
            system,
            chosen: bundle_for(tag, chosen, pseudo),
            english: bundle_for("en", english, false),
            missed: RefCell::default(),
        }
    }

    fn format(&self, id: &str, app: Option<&str>) -> String {
        match app {
            Some(app) => self.format_with(id, &[("app", app)]),
            None => self.format_with(id, &[]),
        }
    }

    /// `id` formatted with `arguments` (each a Fluent name and value).
    fn format_with(&self, id: &str, arguments: &[(&str, &str)]) -> String {
        let system = system_value(self.system);
        let text = format_in(&self.chosen, id, arguments, system)
            .or_else(|| format_in(&self.english, id, arguments, system))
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

/// The value of the Fluent variable `$system` for `system`; the files
/// select per-system wording on it, Linux's being the default variant.
fn system_value(system: System) -> &'static str {
    match system {
        System::Macos => "macos",
        System::Windows => "windows",
        System::Linux => "linux",
    }
}

/// `id` formatted in `bundle` with `arguments` (`$app`, `$name`, or
/// `$version` and `$date`), or `None` when it is missing or any error
/// occurred (a missing argument would otherwise show as `{$app}`).
fn format_in(
    bundle: &FluentBundle<FluentResource>,
    id: &str,
    arguments: &[(&str, &str)],
    system: &str,
) -> Option<String> {
    let pattern = bundle.get_message(id)?.value()?;
    let mut args = FluentArgs::new();
    for (name, value) in arguments {
        args.set(*name, *value);
    }
    // Per-system wording lives inside one message, selected on this
    // variable; a message that does not use it ignores it. Firefox selects
    // the same way with a `PLATFORM()` function it registers on its bundles
    // (`intl/l10n/rust/fluent-ffi/src/bundle.rs`, used in e.g.
    // `browser/locales/en-US/browser/preferences/preferences.ftl`);
    // Chromium keeps a separate string per system instead
    // (`chrome/app/generated_resources.grd`). A variable passed in keeps
    // `cfg` out of the string layer and lets tests format every system's
    // text on any host.
    args.set("system", system);
    let mut errors = Vec::new();
    let text = bundle.format_pattern(pattern, Some(&args), &mut errors);
    errors.is_empty().then(|| text.into_owned())
}

fn bundle_for(tag: &str, sources: &[&str], pseudo: bool) -> FluentBundle<FluentResource> {
    let mut bundle = FluentBundle::new(vec![langid(tag)]);
    // Directional isolation marks are drawn as boxes by egui (plan H6).
    bundle.set_use_isolating(false);
    if pseudo {
        bundle.set_transform(Some(pseudo_transform));
    }
    for source in sources {
        let resource =
            FluentResource::try_new((*source).to_owned()).unwrap_or_else(|(partial, errors)| {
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
    use crate::start::START_IDS;
    use crate::view_model::{Picture, STATE_IDS, STRIP_CLOSE_ID, StateView, one_view_per_row};
    use crate::window::chrome::WINDOW_IDS;
    use crate::window::controls::CONTROLS_IDS;
    use crate::window::help_view::HELP_IDS;
    use crate::window::info_view::{ABOUT_IDS, INSTALL_LINE_IDS};
    use crate::window::settings_view::{SETTINGS_IDS, SETTINGS_NAME_IDS};
    use crate::window::setup_view::SETUP_IDS;
    use proptest::prelude::*;
    use std::collections::{BTreeMap, BTreeSet};

    /// The names of the nine files [`Locale::files`] returns, in its order.
    const FILE_NAMES: [&str; 9] = [
        "state", "start", "window", "tray", "controls", "settings", "about", "setup", "help",
    ];

    /// The list of ids each of the nine files must define, in the same
    /// order.
    const ID_LISTS: [&[&str]; 9] = [
        STATE_IDS,
        START_IDS,
        WINDOW_IDS,
        TRAY_IDS,
        CONTROLS_IDS,
        SETTINGS_IDS,
        ABOUT_IDS,
        SETUP_IDS,
        HELP_IDS,
    ];

    /// `locale`'s file `name`, one of [`FILE_NAMES`].
    fn file_of(locale: Locale, name: &str) -> &'static str {
        let at = FILE_NAMES.iter().position(|each| *each == name);
        locale.files()[at.unwrap_or_else(|| panic!("no file {name}"))]
    }

    /// Every file of every shipped language, named `<tag>/<file>`, with
    /// the list of ids it must define.
    fn every_file() -> Vec<(String, &'static str, &'static [&'static str])> {
        Locale::SHIPPED
            .into_iter()
            .flat_map(|locale| {
                let named = locale.files().iter().zip(FILE_NAMES).zip(ID_LISTS);
                named.map(move |((source, name), list)| {
                    (format!("{}/{name}", locale.tag()), *source, list)
                })
            })
            .collect()
    }

    const SYSTEMS: [System; 3] = [System::Macos, System::Windows, System::Linux];

    fn takes_app(id: &str) -> bool {
        id.ends_with("-with-app") || ["state-strip-normal-camera", "tray-quit-ask"].contains(&id)
    }

    /// The camera's name the tests format into the messages that take one.
    const CAMERA_NAME: &str = "Desk Cam";

    fn takes_name(id: &str) -> bool {
        SETTINGS_NAME_IDS.contains(&id)
    }

    /// The version and the date the tests format into the newer-version
    /// sentence.
    const VERSION: &str = "0.2.0";
    const DATE: &str = "2026-12-31";

    fn takes_version(id: &str) -> bool {
        id == UPDATE_NEWER_ID
    }

    /// 버전's install lines: `$version` alone.
    fn takes_version_alone(id: &str) -> bool {
        INSTALL_LINE_IDS.contains(&id)
            || ["about-update-outcome-installed", "about-update-notice"].contains(&id)
    }

    /// The address the tests format into the licence notice's second
    /// sentence.
    const ADDRESS: &str = "https://example.org/licences/";

    fn takes_address(id: &str) -> bool {
        id == LICENCES_NOTICE_TEXTS_ID
    }

    /// The arguments `id` takes, with the tests' values for them.
    fn argument(id: &str) -> &'static [(&'static str, &'static str)] {
        if takes_app(id) {
            &[("app", "Zoom")]
        } else if takes_name(id) {
            &[("name", CAMERA_NAME)]
        } else if takes_version(id) {
            &[("version", VERSION), ("date", DATE)]
        } else if takes_version_alone(id) {
            &[("version", VERSION)]
        } else if takes_address(id) {
            &[("address", ADDRESS)]
        } else {
            &[]
        }
    }

    /// How a message of the licence screens is marked in the two files.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Mark {
        /// A name: the same text in both languages, unmarked in both.
        Name,
        /// A draft in both languages.
        Draft,
        /// A draft in English; the Korean is the maintainer's own words,
        /// unmarked.
        KoreanIsTheMaintainers,
    }

    /// The licence screens' messages in `about.ftl`, each with its mark.
    const LICENCES_STRINGS: [(&str, Mark); 27] = [
        ("licences-onnx-runtime-licence", Mark::Draft),
        ("licences-lucide-licence", Mark::Draft),
        ("licences-fluent-pseudo-licence", Mark::Draft),
        ("licences-backgrounds-licence", Mark::Draft),
        ("licences-splitmix-licence", Mark::Draft),
        ("licences-heading", Mark::Draft),
        ("licences-notice-terms", Mark::Draft),
        (LICENCES_NOTICE_TEXTS_ID, Mark::Draft),
        ("licences-yunet", Mark::Name),
        ("licences-face-landmarks", Mark::Name),
        ("licences-selfie-landscape", Mark::Name),
        ("licences-selfie-multiclass", Mark::Name),
        ("licences-onnx-runtime", Mark::Name),
        ("licences-pretendard", Mark::Name),
        ("licences-noto-emoji", Mark::Name),
        ("licences-lucide", Mark::Name),
        ("licences-mediapipe", Mark::Name),
        ("licences-seed", Mark::Name),
        ("licences-fluent-pseudo", Mark::Name),
        ("licences-backgrounds", Mark::Draft),
        ("licences-libdshowcapture", Mark::Name),
        ("licences-splitmix", Mark::Name),
        ("licences-inno-setup", Mark::Name),
        ("licences-rust-libraries", Mark::Draft),
        ("licences-rust-libraries-licence", Mark::Draft),
        ("licences-full-text-link", Mark::KoreanIsTheMaintainers),
        ("licence-text-title", Mark::Name),
    ];

    /// The licence screens' message ids.
    fn licences_ids() -> impl Iterator<Item = &'static str> {
        LICENCES_STRINGS.iter().map(|(id, _)| *id)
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

    /// Formats `id` straight from `source`'s bundle, with errors; `$app`
    /// (and with it `$name`, set to [`CAMERA_NAME`], `$version` and
    /// `$date`, set to [`VERSION`] and [`DATE`]) and `$system` are set only
    /// when given.
    fn format_raw(
        source: &str,
        id: &str,
        app: Option<&str>,
        system: Option<&str>,
    ) -> (String, usize) {
        let bundle = bundle_for("en", &[source], false);
        let message = bundle.get_message(id).expect("message exists");
        let pattern = message.value().expect("message has a value");
        let mut args = FluentArgs::new();
        if let Some(app) = app {
            args.set("app", app);
            args.set("name", CAMERA_NAME);
            args.set("version", VERSION);
            args.set("date", DATE);
            args.set("address", ADDRESS);
        }
        if let Some(system) = system {
            args.set("system", system);
        }
        let mut errors = Vec::new();
        let text = bundle.format_pattern(pattern, Some(&args), &mut errors);
        (text.into_owned(), errors.len())
    }

    /// The "face covered" view with the app name `Zoom`.
    fn covered_with_app() -> StateView {
        one_view_per_row()
            .into_iter()
            .find(|view| view.badge.id() == "state-badge-face-covered-with-app")
            .expect("a face-covered view with a name")
    }

    fn system(tags: &[&str]) -> Vec<String> {
        tags.iter().map(|tag| (*tag).to_owned()).collect()
    }

    // The files.

    #[test]
    fn every_ftl_file_parses_and_loads_without_error() {
        for locale in Locale::SHIPPED {
            // One bundle per locale, as `Strings` builds it, so an id two
            // files share is a load error.
            let mut bundle = FluentBundle::<FluentResource>::new(Vec::new());
            for (index, source) in locale.files().iter().enumerate() {
                let resource = FluentResource::try_new((*source).to_owned());
                assert!(resource.is_ok(), "{locale:?} file {index}: parse errors");
                let loaded = bundle.add_resource(resource.expect("checked above"));
                assert!(loaded.is_ok(), "{locale:?} file {index}: load errors");
            }
        }
    }

    /// Each file of `FILES` whose list is `list` defines every id of it.
    fn assert_every_id_exists(list: &[&str]) {
        for (name, source, _) in every_file().iter().filter(|file| file.2 == list) {
            let ids = ids_in(source);
            for id in list {
                assert!(ids.contains(id), "{name} lacks {id}");
            }
        }
    }

    #[test]
    fn every_state_id_exists_in_every_language() {
        assert_every_id_exists(STATE_IDS);
    }

    #[test]
    fn every_start_id_exists_in_every_language() {
        assert_every_id_exists(START_IDS);
    }

    #[test]
    fn every_window_id_exists_in_every_language() {
        assert_every_id_exists(WINDOW_IDS);
    }

    #[test]
    fn every_tray_id_exists_in_every_language() {
        assert_every_id_exists(TRAY_IDS);
    }

    #[test]
    fn every_controls_id_exists_in_every_language() {
        assert_every_id_exists(CONTROLS_IDS);
    }

    #[test]
    fn every_settings_and_about_id_exists_in_every_language() {
        assert_every_id_exists(SETTINGS_IDS);
        for locale in Locale::SHIPPED {
            let ids = ids_in(file_of(locale, "settings"));
            assert!(SETTINGS_NAME_IDS.iter().all(|id| ids.contains(id)));
        }
        assert_every_id_exists(ABOUT_IDS);
        for locale in Locale::SHIPPED {
            let ids = ids_in(file_of(locale, "about"));
            for id in licences_ids() {
                assert!(ids.contains(id), "{locale:?} {id}");
            }
        }
    }

    #[test]
    fn every_setup_id_exists_in_every_language() {
        assert_every_id_exists(SETUP_IDS);
    }

    #[test]
    fn every_help_id_exists_in_every_language() {
        assert_every_id_exists(HELP_IDS);
    }

    /// The two files each language has beside the window's nine, read only
    /// by the platform builds: the Windows installer's and the macOS usage
    /// description's. The pseudo locale has English's.
    fn platform_files(locale: Locale) -> [(&'static str, &'static str); 2] {
        match locale {
            Locale::En | Locale::Pseudo => [("installer", EN_INSTALLER), ("macos", EN_MACOS)],
            Locale::Ko => [("installer", KO_INSTALLER), ("macos", KO_MACOS)],
            Locale::De => [("installer", DE_INSTALLER), ("macos", DE_MACOS)],
            Locale::Fr => [("installer", FR_INSTALLER), ("macos", FR_MACOS)],
            Locale::Es => [("installer", ES_INSTALLER), ("macos", ES_MACOS)],
            Locale::PtBr => [("installer", PT_BR_INSTALLER), ("macos", PT_BR_MACOS)],
            Locale::Pl => [("installer", PL_INSTALLER), ("macos", PL_MACOS)],
            Locale::Tr => [("installer", TR_INSTALLER), ("macos", TR_MACOS)],
            Locale::Id => [("installer", ID_INSTALLER), ("macos", ID_MACOS)],
            Locale::Ru => [("installer", RU_INSTALLER), ("macos", RU_MACOS)],
            Locale::Uk => [("installer", UK_INSTALLER), ("macos", UK_MACOS)],
            Locale::Ja => [("installer", JA_INSTALLER), ("macos", JA_MACOS)],
        }
    }

    /// The window's nine files and the two platform files of `locale`, by
    /// name, in the same order for every language.
    fn all_files_of(locale: Locale) -> Vec<(&'static str, &'static str)> {
        let window = FILE_NAMES.into_iter().zip(locale.files().iter().copied());
        window.chain(platform_files(locale)).collect()
    }

    /// What a message must keep in every language: the variables its
    /// placeables name (`$app`, a selector's `$system`) and the keys of its
    /// selectors' variants.
    #[derive(PartialEq, Eq, Debug, Default)]
    struct Shape {
        variables: BTreeSet<String>,
        keys: BTreeSet<String>,
    }

    /// Each message of `source` by id with its [`Shape`], read from its
    /// lines: an entry line and the indented or blank lines under it. A
    /// variable is a `$name` inside braces; a key is a variant line's
    /// `[key]` (after an optional `*`). Its limit: a `$` or a variant-like
    /// line in a variant's own text would be read as one too; the files
    /// hold none.
    fn shapes(source: &str) -> BTreeMap<String, Shape> {
        let mut shapes: BTreeMap<String, Shape> = BTreeMap::new();
        let mut current: Option<String> = None;
        let mut depth = 0usize;
        for line in source.lines() {
            if line.starts_with('#') {
                current = None;
                continue;
            }
            if let Some(id) = scanned_id(line).filter(|_| !line.starts_with([' ', '\t'])) {
                current = Some(id.to_owned());
                shapes.entry(id.to_owned()).or_default();
                depth = 0;
            }
            let Some(shape) = current.as_ref().and_then(|id| shapes.get_mut(id)) else {
                continue;
            };
            if let Some(key) = variant_key(line) {
                shape.keys.insert(key.to_owned());
            }
            add_variables(line, &mut depth, &mut shape.variables);
        }
        shapes
    }

    /// Adds to `variables` each `$name` of `line` that stands inside braces,
    /// `depth` being how many braces are open when the line starts; leaves
    /// `depth` as the line ends it, for the next line of the same message.
    fn add_variables(line: &str, depth: &mut usize, variables: &mut BTreeSet<String>) {
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '{' => *depth += 1,
                '}' => *depth = depth.saturating_sub(1),
                '$' if *depth > 0 => {
                    let mut name = String::new();
                    while let Some(&next) = chars.peek() {
                        if !(next.is_ascii_alphanumeric() || next == '-' || next == '_') {
                            break;
                        }
                        name.push(next);
                        chars.next();
                    }
                    variables.insert(name);
                }
                _ => {}
            }
        }
    }

    /// The key of a variant line (`[macos] …` or `*[linux] …`).
    fn variant_key(line: &str) -> Option<&str> {
        let rest = line.trim_start();
        let rest = rest.strip_prefix('*').unwrap_or(rest);
        let (key, _) = rest.strip_prefix('[')?.split_once(']')?;
        Some(key.trim())
    }

    /// The ids `other` lacks, adds, or holds with another [`Shape`] than
    /// `english`.
    fn shape_problems(english: &str, other: &str) -> Vec<String> {
        let (english, other) = (shapes(english), shapes(other));
        let ids: BTreeSet<&String> = english.keys().chain(other.keys()).collect();
        ids.into_iter()
            .filter_map(|id| match (english.get(id), other.get(id)) {
                (Some(_), None) => Some(format!("{id}: missing")),
                (None, Some(_)) => Some(format!("{id}: not in English")),
                (Some(a), Some(b)) if a != b => Some(format!("{id}: {b:?}, English {a:?}")),
                _ => None,
            })
            .collect()
    }

    /// Every shipped language defines English's message ids in each of its
    /// files, in any order, each with English's placeables and selectors,
    /// and no message of the window's files is empty on any system.
    #[test]
    fn every_language_defines_englishs_ids_placeables_and_selectors() {
        let mut problems = Vec::new();
        for locale in Locale::SHIPPED {
            for ((name, english), (_, other)) in all_files_of(Locale::En)
                .into_iter()
                .zip(all_files_of(locale))
            {
                for problem in shape_problems(english, other) {
                    problems.push(format!("{locale:?} {name}: {problem}"));
                }
            }
            let bundle = bundle_for(locale.tag(), locale.files(), false);
            let every = locale.files().iter().flat_map(|source| ids_in(source));
            for (id, system) in every.flat_map(|id| SYSTEMS.map(|system| (id, system))) {
                let text = format_in(&bundle, id, argument(id), system_value(system));
                if text.is_none_or(|text| text.trim().is_empty()) {
                    problems.push(format!("{locale:?} {id} {system:?}: empty or failing"));
                }
            }
        }
        assert!(problems.is_empty(), "{problems:#?}");
    }

    /// The shape check fails a message whose placeable was removed, one
    /// whose selector lost a variant, and an id one file lacks.
    #[test]
    fn the_shape_check_fails_a_removed_placeable_variant_or_id() {
        let english =
            "a = Open { $app }\nb = { $system ->\n    [macos] Mac\n   *[linux] Other\n}\n";
        assert_eq!(shape_problems(english, english), Vec::<String>::new());
        let reordered =
            "a = { $app } öffnen\nb = { $system ->\n    [macos] Mac\n   *[linux] Andere\n}\n";
        assert!(shape_problems(english, reordered).is_empty());
        let removed = "a = Öffnen\nb = { $system ->\n    [macos] Mac\n   *[linux] Andere\n}\n";
        assert_eq!(shape_problems(english, removed).len(), 1, "a placeable");
        let one_variant = "a = { $app } öffnen\nb = { $system ->\n   *[linux] Andere\n}\n";
        assert_eq!(shape_problems(english, one_variant).len(), 1, "a variant");
        assert_eq!(shape_problems(english, "a = { $app }\n").len(), 1, "an id");
    }

    #[test]
    fn no_file_has_an_id_the_lists_do_not_name() {
        for (name, source, list) in every_file() {
            let mut named: BTreeSet<&str> = list.iter().copied().collect();
            // The settings files also hold the two messages with `$name`.
            if list == SETTINGS_IDS {
                named.extend(SETTINGS_NAME_IDS);
            }
            // The about files also hold the licence screen's messages.
            if list == ABOUT_IDS {
                named.extend(licences_ids());
            }
            // The controls files also hold the open panel's file type name,
            // which the system's panel shows, not the window.
            if list == CONTROLS_IDS {
                named.insert(crate::window::app::OWN_FILTER_ID);
            }
            assert!(ids_in(source).is_subset(&named), "{name}");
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
        for (name, source, _) in every_file() {
            for line in source.lines() {
                let starts_entry = !line.trim().is_empty() && !line.starts_with(['#', ' ', '\t']);
                if starts_entry {
                    assert!(scanned_id(line).is_some(), "{name}: {line}");
                }
            }
        }
    }

    /// The fixed argument list: `$app` for the messages that name an
    /// application, `$name` for the two that name a camera, `$version`
    /// and `$date` for 버전's newer-version sentence, and nothing for any
    /// other.
    #[test]
    fn messages_with_app_use_the_app_argument_and_others_do_not() {
        for (name, source, _) in every_file() {
            for id in ids_in(source) {
                let (with, errors) = format_raw(source, id, Some("Zoom"), Some("linux"));
                assert_eq!(errors, 0, "{name} {id}");
                assert_eq!(with.contains("Zoom"), takes_app(id), "{name} {id}");
                assert_eq!(with.contains(CAMERA_NAME), takes_name(id), "{name} {id}");
                let dated = with.contains(VERSION) && with.contains(DATE);
                assert_eq!(dated, takes_version(id), "{name} {id}");
                let versioned = with.contains(VERSION) && !with.contains(DATE);
                assert_eq!(versioned, takes_version_alone(id), "{name} {id}");
                let addressed = with.contains(ADDRESS);
                assert_eq!(addressed, takes_address(id), "{name} {id}");
                let (_, errors) = format_raw(source, id, None, Some("linux"));
                let takes = takes_app(id) || takes_name(id) || takes_version(id);
                let takes = takes || takes_version_alone(id) || takes_address(id);
                assert_eq!(errors > 0, takes, "{name} {id}");
            }
        }
    }

    /// The camera's name enters both messages through `$name`, unchanged,
    /// in both languages and in the pseudo locale, which brackets and
    /// accents the message's own text only.
    #[test]
    fn the_camera_name_is_formatted_into_its_two_messages() {
        let korean = Strings::new(Locale::Ko);
        assert_eq!(
            korean.with_camera_name("settings-camera-default-named", CAMERA_NAME),
            "기본 카메라 (Desk Cam)"
        );
        assert_eq!(
            korean.with_camera_name("settings-camera-absent", CAMERA_NAME),
            "Desk Cam · 연결되지 않음"
        );
        let english = Strings::new(Locale::En);
        let pseudo = Strings::new(Locale::Pseudo);
        for id in ["settings-camera-default-named", "settings-camera-absent"] {
            let source = english.with_camera_name(id, CAMERA_NAME);
            assert!(source.contains(CAMERA_NAME), "{id}: {source}");
            let text = pseudo.with_camera_name(id, CAMERA_NAME);
            assert!(text.contains(CAMERA_NAME), "{id}: {text}");
            // The name is not the message's own text, which alone grows.
            let (own, own_source) = (
                text.replace(CAMERA_NAME, ""),
                source.replace(CAMERA_NAME, ""),
            );
            assert_one_pseudo_unit(id, &own, &own_source);
        }
        // Without its argument the message shows its id, never a
        // placeholder.
        assert_eq!(
            english.label("settings-camera-absent"),
            "settings-camera-absent"
        );
    }

    /// Every new string of the camera picker is a draft in both locales;
    /// the Korean is the design's text, character for character.
    #[test]
    fn the_camera_picker_strings_are_drafts_and_exact_in_korean() {
        let korean = Strings::new(Locale::Ko);
        for (id, text) in [
            ("settings-camera", "카메라"),
            ("settings-camera-default", "기본 카메라"),
            ("settings-camera-unnamed", "이름 없는 카메라"),
            (
                "settings-camera-note-in-use",
                "지금 쓰는 카메라는 화상 앱이 연결을 끝낸 뒤에 바뀌어요",
            ),
        ] {
            assert_eq!(korean.label(id), text, "{id}");
        }
        for id in [
            "settings-camera",
            "settings-camera-default",
            "settings-camera-default-named",
            "settings-camera-absent",
            "settings-camera-unnamed",
            "settings-camera-note-in-use",
        ] {
            assert!(marked_camera_draft(EN_SETTINGS, id), "en {id}");
            assert!(marked_camera_draft(KO_SETTINGS, id), "ko {id}");
        }
        for (id, text) in [
            ("state-badge-chosen-camera-absent", "카메라 확인"),
            (
                "state-strip-chosen-camera-absent",
                "고른 카메라를 찾을 수 없어요. 연결하거나 다른 카메라를 골라 주세요",
            ),
            ("state-action-choose-camera", "카메라 선택"),
        ] {
            assert_eq!(korean.label(id), text, "{id}");
            assert!(marked_camera_draft(EN_STATE, id), "en {id}");
            assert!(marked_camera_draft(KO_STATE, id), "ko {id}");
        }
        assert_eq!(
            Strings::new(Locale::En).label("state-strip-chosen-camera-absent"),
            "The camera you chose can't be found. Connect it or choose another"
        );
    }

    /// Whether the line before `id`'s entry in `source` is the camera
    /// picker's draft mark.
    fn marked_camera_draft(source: &str, id: &str) -> bool {
        let mark = "# draft (camera picker): not yet confirmed by the maintainer";
        let lines: Vec<&str> = source.lines().collect();
        let at = lines
            .iter()
            .position(|line| line.starts_with(&format!("{id} =")))
            .unwrap_or_else(|| panic!("{id} missing"));
        at > 0 && lines[at - 1] == mark
    }

    /// The message box's two strings are fixed text (rust.md, the sixth
    /// exception): in each bundle their pattern holds text elements only,
    /// so no placeable (a variable, a reference, a function) and no
    /// selector, which Fluent writes only inside a placeable. Read from the
    /// parsed bundles, not through `label`, which would hide a placeable
    /// that resolves.
    #[test]
    fn the_failed_windows_message_formats_nothing_into_it() {
        for locale in Locale::SHIPPED {
            let (tag, source) = (locale.tag(), file_of(locale, "window"));
            let bundle = bundle_for(tag, &[source], false);
            for id in ["window-app-name", "window-failed-text"] {
                let message = bundle.get_message(id).expect("message exists");
                let pattern = message.value().expect("message has a value");
                let shape = format!("{:?}", pattern.elements);
                assert!(!pattern.elements.is_empty(), "{tag} {id}");
                assert!(shape.contains("TextElement"), "{tag} {id}: {shape}");
                assert!(!shape.contains("Placeable"), "{tag} {id}: {shape}");
                assert!(message.attributes().next().is_none(), "{tag} {id}");
            }
        }
    }

    /// The box says what follows for the user, not only that the window
    /// failed: with no window, Garim Camera has no picture to send. Both
    /// sentences whole, and still drafts.
    #[test]
    fn the_failed_windows_message_names_what_follows_and_is_a_draft() {
        let pairs = [
            (
                Locale::En,
                EN_WINDOW,
                "Garim can't open its window, so Garim Camera can't send your camera's picture. Updating this computer's graphics driver may fix it.",
            ),
            (
                Locale::Ko,
                KO_WINDOW,
                "가림 창을 열 수 없어서 Garim Camera로 카메라 영상을 보낼 수 없어요. 이 컴퓨터의 그래픽 드라이버를 업데이트하면 해결될 수 있어요.",
            ),
        ];
        for (locale, source, text) in pairs {
            assert_eq!(Strings::new(locale).label("window-failed-text"), text);
            assert!(marked_draft(source, "window-failed-text"), "{locale:?}");
        }
    }

    const PERMISSION_TITLE: &str = "state-panel-permission-title";
    const PERMISSION_BODY: &str = "state-panel-permission-body";

    /// ui-spec section 4's row "Setup needed (camera permission)"; the
    /// English is a draft.
    #[test]
    fn the_permission_panel_is_worded_per_system() {
        let expected = [
            (
                System::Macos,
                [
                    "Camera access is off",
                    "Turn on camera access for Garim in System Settings. Then quit Garim and open it again",
                ],
                [
                    "카메라 권한이 꺼져 있어요",
                    "시스템 설정에서 가림의 카메라 사용을 켜 주세요. 켠 뒤에는 가림을 종료했다가 다시 열어 주세요",
                ],
            ),
            (
                System::Windows,
                [
                    "Camera access is off",
                    "Turn on camera access for desktop apps in Settings",
                ],
                [
                    "카메라 권한이 꺼져 있어요",
                    "설정에서 데스크톱 앱의 카메라 사용을 켜 주세요",
                ],
            ),
            (
                System::Linux,
                [
                    "No permission to open the camera",
                    "Check that your account may use the camera",
                ],
                [
                    "카메라를 열 권한이 없어요",
                    "이 계정이 카메라를 쓸 수 있는지 확인해 주세요",
                ],
            ),
        ];
        for (system, english, korean) in expected {
            for (locale, [title, body]) in [(Locale::En, english), (Locale::Ko, korean)] {
                let strings = Strings::for_system(locale, system);
                let context = format!("{locale:?} {system:?}");
                assert_eq!(strings.label(PERMISSION_TITLE), title, "{context}");
                assert_eq!(strings.label(PERMISSION_BODY), body, "{context}");
            }
        }
    }

    /// `System` has no value beyond the three, so the default variant is
    /// checked by formatting without `$system` and with an unknown value:
    /// it must be Linux's, which never claims a permission switch exists.
    #[test]
    fn an_unknown_system_value_gets_the_linux_wording() {
        for (name, source, _) in every_file().iter().filter(|file| file.2 == STATE_IDS) {
            for id in [PERMISSION_TITLE, PERMISSION_BODY] {
                let (linux, _) = format_raw(source, id, None, Some("linux"));
                let (without, _) = format_raw(source, id, None, None);
                assert_eq!(without, linux, "{name} {id}");
                let (unknown, _) = format_raw(source, id, None, Some("haiku"));
                assert_eq!(unknown, linux, "{name} {id}");
            }
        }
    }

    #[test]
    fn a_message_that_ignores_the_system_formats_the_same_for_all_three() {
        for locale in Locale::SHIPPED.into_iter().chain([Locale::Pseudo]) {
            let all: Vec<Strings> = SYSTEMS
                .iter()
                .map(|&system| Strings::for_system(locale, system))
                .collect();
            let ids = STATE_IDS.iter().chain(START_IDS).chain(WINDOW_IDS);
            let ids = ids.chain(TRAY_IDS).chain(CONTROLS_IDS);
            let ids = ids.chain(SETTINGS_IDS).chain(SETTINGS_NAME_IDS);
            let ids = ids.chain(ABOUT_IDS).chain(SETUP_IDS).copied();
            for id in ids.chain(HELP_IDS.iter().copied()).chain(licences_ids()) {
                let id = &id;
                if [PERMISSION_TITLE, PERMISSION_BODY].contains(id) {
                    continue;
                }
                // With `$app` or `$name` where the message takes it, so no
                // text is the bare id.
                let texts: Vec<String> = all
                    .iter()
                    .map(|strings| strings.format_with(id, argument(id)))
                    .collect();
                assert_ne!(texts[0], *id, "{locale:?}");
                assert!(
                    texts.iter().all(|text| *text == texts[0]),
                    "{locale:?} {id}"
                );
            }
        }
    }

    /// No Korean particle that depends on the name's final consonant
    /// (이/가, 은/는, 을/를, 과/와, 으로/로, 이랑/랑, 이나/나, 이야/야,
    /// 이에요/예요, 아) follows `{ $app }` or a camera's `{ $name }`
    /// directly.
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
        let lines = KO_STATE.lines().chain(KO_TRAY.lines());
        for line in lines.chain(KO_SETTINGS.lines()) {
            let mut rest = line;
            while let Some(start) = rest.find('{') {
                let Some(end) = rest[start..].find('}') else {
                    break;
                };
                let inside = rest[start + 1..start + end].trim();
                rest = &rest[start + end + 1..];
                if inside == "$app" || inside == "$name" {
                    assert!(!particles.iter().any(|p| rest.starts_with(p)), "{line}");
                }
            }
        }
    }

    /// Rows of ui-spec section 4's table, copied from the spec.
    #[test]
    fn a_korean_string_of_the_spec_is_exact() {
        // macOS, for the permission body's wording on that system.
        let korean = Strings::for_system(Locale::Ko, System::Macos);
        assert_eq!(
            korean.text(&covered_with_app().badge),
            "얼굴 가리는 중 · Zoom"
        );
        assert_eq!(korean.label("state-badge-resting"), "쉬는 중");
        assert_eq!(
            korean.label("state-panel-permission-body"),
            "시스템 설정에서 가림의 카메라 사용을 켜 주세요. 켠 뒤에는 가림을 종료했다가 다시 열어 주세요"
        );
        assert_eq!(
            korean.label("state-strip-as-is-last-sent"),
            "가림이 멈췄어요. 회의 앱에 얼굴이 그대로 보이는 마지막 영상이 남아 있을 수 있어요"
        );
        assert_eq!(
            korean.label("state-strip-other-feeder"),
            "다른 프로그램이 Garim Camera에 영상을 보내고 있어요. 가림의 영상이 아니에요"
        );
        // The Korean is the maintainer's accepted text; the English a draft.
        let solid = "state-strip-face-lost-solid";
        assert_eq!(
            korean.label(solid),
            "얼굴을 못 찾아서 검은 영상을 보내고 있어요"
        );
        assert!(!marked_draft(KO_STATE, solid), "{solid} is still marked");
        assert!(marked_draft(EN_STATE, solid), "en {solid} is not marked");
        assert_eq!(korean.label("state-badge-not-connected"), "연결 안 됨");
        assert_eq!(
            korean.label("state-strip-not-feeding"),
            "Garim Camera에 영상을 보내지 못하고 있어요. 회의 앱에는 나가지 않아요"
        );
        // ui-spec section 5's menu items.
        assert_eq!(korean.label("tray-open"), "가림 열기");
        assert_eq!(korean.label("tray-help"), "도움말");
        assert_eq!(korean.label("tray-quit"), "가림 종료");
    }

    fn zoom() -> AppName {
        AppName("Zoom".to_owned())
    }

    #[test]
    fn quit_ask_names_the_app_when_known() {
        assert_eq!(
            Strings::new(Locale::Ko).quit_ask(Some(&zoom())),
            "Zoom에서 Garim Camera를 쓰고 있어요. 가림을 종료하면 그 앱에 내 비디오가 더는 나가지 않아요."
        );
        assert_eq!(
            Strings::new(Locale::En).quit_ask(Some(&zoom())),
            "Zoom is using Garim Camera. If you quit Garim, that app no longer gets your video."
        );
    }

    /// The sentence without a name, and the question's title and buttons,
    /// character for character.
    #[test]
    fn quit_ask_without_a_name_uses_the_sentence_without_one() {
        let korean = Strings::new(Locale::Ko);
        assert_eq!(
            korean.quit_ask(None),
            "어떤 앱에서 Garim Camera를 쓰고 있어요. 가림을 종료하면 그 앱에 내 비디오가 더는 나가지 않아요."
        );
        assert_eq!(korean.label("tray-quit-ask-title"), "가림을 종료할까요?");
        assert_eq!(korean.label("tray-quit-ask-keep"), "가림 계속 쓰기");
        assert_eq!(korean.label("tray-quit-ask-quit"), "그래도 종료");
        let english = Strings::new(Locale::En);
        assert_eq!(
            english.quit_ask(None),
            "An app is using Garim Camera. If you quit Garim, that app no longer gets your video."
        );
        assert_eq!(english.label("tray-quit-ask-title"), "Quit Garim?");
        assert_eq!(english.label("tray-quit-ask-keep"), "Keep using Garim");
        assert_eq!(english.label("tray-quit-ask-quit"), "Quit anyway");
    }

    /// The quit question's five strings are drafts in both languages, each
    /// under the same mark.
    #[test]
    fn the_quit_question_strings_are_drafts_in_both_languages() {
        const MARK: &str = "# draft (quit question): not yet confirmed by the maintainer";
        let ids = [
            "tray-quit-ask-title",
            "tray-quit-ask",
            "tray-quit-ask-no-app",
            "tray-quit-ask-keep",
            "tray-quit-ask-quit",
        ];
        for (tag, source) in [("en", EN_TRAY), ("ko", KO_TRAY)] {
            let text = source.replace("\r\n", "\n");
            let lines: Vec<&str> = text.lines().collect();
            for id in ids {
                let at = lines.iter().position(|line| scanned_id(line) == Some(id));
                let above = at.and_then(|at| at.checked_sub(1)).map(|at| lines[at]);
                assert_eq!(above, Some(MARK), "{tag} {id}");
            }
        }
    }

    /// Whether the line before `id`'s entry in `source` is a draft mark.
    fn marked_draft(source: &str, id: &str) -> bool {
        let lines: Vec<&str> = source.lines().collect();
        let at = lines.iter().position(|line| scanned_id(line) == Some(id));
        let at = at.unwrap_or_else(|| panic!("{id} missing"));
        at > 0 && lines[at - 1].starts_with("# draft")
    }

    /// The macOS body's second sentence is a draft in both locales, and its
    /// mark says so (the mark is per message).
    #[test]
    fn the_permission_body_carries_its_draft_mark() {
        for (tag, source) in [("en", EN_STATE), ("ko", KO_STATE)] {
            assert!(marked_draft(source, PERMISSION_BODY), "{tag}");
            let lines: Vec<&str> = source.lines().collect();
            let at = lines
                .iter()
                .position(|line| scanned_id(line) == Some(PERMISSION_BODY));
            let mark = at.map(|at| lines[at - 1]).unwrap_or_default();
            assert!(mark.contains("K2b2a-1"), "{tag}: {mark}");
            assert!(mark.contains("second sentence"), "{tag}: {mark}");
        }
    }

    /// The macOS usage description, read only by the host bundle's assembly
    /// (`platform/macos/scripts/usage-string.sh`); the app never shows it, so
    /// it is in no bundle the app loads and is held here alone.
    const EN_MACOS: &str = include_str!("../../../i18n/en/macos.ftl");
    const KO_MACOS: &str = include_str!("../../../i18n/ko/macos.ftl");
    const DE_MACOS: &str = include_str!("../../../i18n/de/macos.ftl");
    const FR_MACOS: &str = include_str!("../../../i18n/fr/macos.ftl");
    const ES_MACOS: &str = include_str!("../../../i18n/es/macos.ftl");
    const PT_BR_MACOS: &str = include_str!("../../../i18n/pt-BR/macos.ftl");
    const PL_MACOS: &str = include_str!("../../../i18n/pl/macos.ftl");
    const TR_MACOS: &str = include_str!("../../../i18n/tr/macos.ftl");
    const ID_MACOS: &str = include_str!("../../../i18n/id/macos.ftl");
    const RU_MACOS: &str = include_str!("../../../i18n/ru/macos.ftl");
    const UK_MACOS: &str = include_str!("../../../i18n/uk/macos.ftl");
    const JA_MACOS: &str = include_str!("../../../i18n/ja/macos.ftl");
    const MACOS_USAGE_ID: &str = "camera-usage-description";

    #[test]
    fn the_macos_usage_files_parse_and_define_the_same_one_id() {
        for locale in Locale::SHIPPED {
            let (tag, source) = (locale.tag(), platform_files(locale)[1].1);
            if let Err((_, errors)) = FluentResource::try_new(source.to_owned()) {
                panic!("{tag}: {errors:?}");
            }
            assert_eq!(ids_in(source), BTreeSet::from([MACOS_USAGE_ID]), "{tag}");
        }
    }

    /// The description is a draft in both languages. When the maintainer
    /// confirms the wording, the mark and this test change together. The
    /// one-line contract the assembly reads is pinned by
    /// `platform/macos/scripts/usage-string.sh` and its test, not here.
    #[test]
    fn the_macos_usage_description_carries_its_draft_mark() {
        for (tag, source) in [("en", EN_MACOS), ("ko", KO_MACOS)] {
            assert!(marked_draft(source, MACOS_USAGE_ID), "{tag}");
        }
    }

    /// The camera extension's usage description, meant for a line reader in
    /// the macOS build; the app never shows it, so it is in no bundle the app
    /// loads and is held here alone.
    const EN_MACOS_EXTENSION: &str = include_str!("../../../i18n/en/macos-extension.ftl");
    const EXTENSION_USAGE_ID: &str = "extension-usage-description";

    /// One message on one line with no placeable, so a line reader can take
    /// it as it is. Read by lines, so a CRLF checkout reads the same.
    #[test]
    fn the_extension_usage_text_is_one_plain_message() {
        if let Err((_, errors)) = FluentResource::try_new(EN_MACOS_EXTENSION.to_owned()) {
            panic!("{errors:?}");
        }
        let lines: Vec<&str> = EN_MACOS_EXTENSION
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect();
        assert_eq!(lines.len(), 1, "{lines:?}");
        let text = lines[0]
            .strip_prefix(EXTENSION_USAGE_ID)
            .and_then(|rest| rest.strip_prefix(" = "))
            .expect("the message line");
        assert!(!text.trim().is_empty(), "{text:?}");
        assert!(!text.contains(['{', '}']), "{text:?}");
        assert!(!text.starts_with([' ', '\t']), "{text:?}");
        assert!(!text.contains(char::is_control), "{text:?}");
    }

    /// The description is a draft. When the maintainer confirms the
    /// wording, the mark and this test change together.
    #[test]
    fn the_extension_usage_text_carries_its_draft_mark() {
        assert!(marked_draft(EN_MACOS_EXTENSION, EXTENSION_USAGE_ID));
    }

    /// The Windows installer's sentences, read only when the installer is
    /// built (`platform/windows/scripts/installer_messages.ps1`, which also
    /// refuses anything but one-line messages, and any placeable except
    /// one `{ $names }` in `installer-in-use-named` and
    /// `installer-in-use-named-more`); the app never shows them,
    /// so they are in no bundle the app loads and are held here alone.
    const EN_INSTALLER: &str = include_str!("../../../i18n/en/installer.ftl");
    const KO_INSTALLER: &str = include_str!("../../../i18n/ko/installer.ftl");
    const DE_INSTALLER: &str = include_str!("../../../i18n/de/installer.ftl");
    const FR_INSTALLER: &str = include_str!("../../../i18n/fr/installer.ftl");
    const ES_INSTALLER: &str = include_str!("../../../i18n/es/installer.ftl");
    const PT_BR_INSTALLER: &str = include_str!("../../../i18n/pt-BR/installer.ftl");
    const PL_INSTALLER: &str = include_str!("../../../i18n/pl/installer.ftl");
    const TR_INSTALLER: &str = include_str!("../../../i18n/tr/installer.ftl");
    const ID_INSTALLER: &str = include_str!("../../../i18n/id/installer.ftl");
    const RU_INSTALLER: &str = include_str!("../../../i18n/ru/installer.ftl");
    const UK_INSTALLER: &str = include_str!("../../../i18n/uk/installer.ftl");
    const JA_INSTALLER: &str = include_str!("../../../i18n/ja/installer.ftl");
    const INSTALLER_IDS: [&str; 33] = [
        "installer-no-close-applications",
        "installer-in-use-garim",
        "installer-in-use-named",
        "installer-in-use-named-more",
        "installer-in-use-other-account",
        "installer-in-use-generic",
        "installer-downgrade",
        "installer-wrong-directory",
        "installer-directory-not-safe",
        "installer-needs-x64",
        "installer-needs-arm64",
        "installer-registration-failed",
        "installer-settings-left",
        "installer-finished-open-from-start",
        "installer-runtime-missing",
        "installer-runtime-download-button",
        "installer-runtime-download-note",
        "installer-runtime-downloading",
        "installer-runtime-installing",
        "installer-runtime-done",
        "installer-runtime-done-restart",
        "installer-runtime-busy",
        "installer-runtime-failed",
        "installer-runtime-still-missing",
        "installer-runtime-still-missing-manual",
        "installer-runtime-missing-page",
        "installer-does-title",
        "installer-does-subtitle",
        "installer-does-files",
        "installer-does-camera",
        "installer-does-remove",
        "installer-does-update",
        "installer-does-privacy",
    ];

    #[test]
    fn the_installer_files_parse_and_define_the_same_ids() {
        for locale in Locale::SHIPPED {
            let (tag, source) = (locale.tag(), platform_files(locale)[0].1);
            if let Err((_, errors)) = FluentResource::try_new(source.to_owned()) {
                panic!("{tag}: {errors:?}");
            }
            assert_eq!(ids_in(source), BTreeSet::from(INSTALLER_IDS), "{tag}");
        }
    }

    /// Every Korean source by its file name: the app's bundle and the two
    /// read only by the platform builds.
    const KO_SOURCES: [(&str, &str); 11] = [
        ("state.ftl", KO_STATE),
        ("start.ftl", KO_START),
        ("window.ftl", KO_WINDOW),
        ("tray.ftl", KO_TRAY),
        ("controls.ftl", KO_CONTROLS),
        ("settings.ftl", KO_SETTINGS),
        ("about.ftl", KO_ABOUT),
        ("setup.ftl", KO_SETUP),
        ("help.ftl", KO_HELP),
        ("macos.ftl", KO_MACOS),
        ("installer.ftl", KO_INSTALLER),
    ];

    /// The `.ftl` names among a directory's entry names: anything else
    /// there (`.DS_Store`, a backup) is not a language's file.
    fn ftl_names(entries: impl IntoIterator<Item = String>) -> BTreeSet<String> {
        entries
            .into_iter()
            .filter(|name| name.ends_with(".ftl"))
            .collect()
    }

    /// The directories at the top of `i18n/` with the `.ftl` files in each.
    fn i18n_directories() -> BTreeMap<String, BTreeSet<String>> {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../i18n");
        let names = |dir: &std::path::Path| {
            let entries = std::fs::read_dir(dir).unwrap();
            entries.map(|entry| entry.unwrap().file_name().into_string().unwrap())
        };
        let mut found = BTreeMap::new();
        for entry in std::fs::read_dir(&root).unwrap().map(Result::unwrap) {
            if entry.file_type().unwrap().is_dir() {
                let name = entry.file_name().into_string().unwrap();
                found.insert(name, ftl_names(names(&entry.path())));
            }
        }
        found
    }

    /// What is wrong with `found` (directory name to its `.ftl` names)
    /// against the shipped `tags`: a directory that is not a shipped
    /// language, a shipped language without one, or a directory whose
    /// files are not English's (English alone has `macos-extension.ftl`).
    fn directory_problems(
        found: &BTreeMap<String, BTreeSet<String>>,
        tags: &[&str],
    ) -> Vec<String> {
        let mut problems = Vec::new();
        let names: BTreeSet<&str> = found.keys().map(String::as_str).collect();
        if names != tags.iter().copied().collect() {
            problems.push(format!("directories {names:?}, shipped {tags:?}"));
        }
        let mut english = found.get("en").cloned().unwrap_or_default();
        english.remove("macos-extension.ftl");
        for (name, files) in found.iter().filter(|(name, _)| name.as_str() != "en") {
            if *files != english {
                problems.push(format!("{name}: {files:?}, English {english:?}"));
            }
        }
        problems
    }

    /// The language directories under `i18n/` are the shipped languages,
    /// each with English's files: a directory added without its language
    /// in `Locale::SHIPPED`, or the reverse, fails here.
    #[test]
    fn the_i18n_directories_are_the_shipped_languages() {
        let tags = Locale::SHIPPED.map(Locale::tag);
        let problems = directory_problems(&i18n_directories(), &tags);
        assert!(problems.is_empty(), "{problems:#?}");
    }

    /// The directory check fails an extra directory and a directory short
    /// of a file, and reads only `.ftl` names.
    #[test]
    fn the_directory_check_fails_an_extra_or_short_directory() {
        let files = ftl_names(["a.ftl".to_owned(), ".DS_Store".to_owned()]);
        assert_eq!(files, BTreeSet::from(["a.ftl".to_owned()]));
        let mut english = files.clone();
        english.insert("macos-extension.ftl".to_owned());
        let mut found = BTreeMap::from([("en".to_owned(), english), ("ko".to_owned(), files)]);
        assert!(directory_problems(&found, &["en", "ko"]).is_empty());
        found.insert("xx".to_owned(), BTreeSet::from(["a.ftl".to_owned()]));
        assert_eq!(directory_problems(&found, &["en", "ko"]).len(), 1, "xx");
        found.insert("xx".to_owned(), BTreeSet::new());
        assert_eq!(directory_problems(&found, &["en", "ko"]).len(), 2, "short");
    }

    /// A Korean file added under `i18n/ko` without a place in
    /// [`KO_SOURCES`] would escape the word guard below. Which files the
    /// directory holds is held by `the_i18n_directories_are_the_shipped_languages`;
    /// this test keeps the guard's own list in step with them.
    #[test]
    fn ko_sources_name_every_korean_file() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../i18n/ko");
        let on_disk: BTreeSet<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".ftl"))
            .collect();
        let listed: BTreeSet<String> = KO_SOURCES
            .iter()
            .map(|(name, _)| (*name).to_owned())
            .collect();
        assert_eq!(on_disk, listed);
    }

    /// The Korean strings call the camera picture 영상. 화면 stays only
    /// where it means a display (`start-no-local-display`, and the second
    /// one of `help-blurred-1`: "look straight at the screen"), in the
    /// maintainer's own story (`about-readme-2`, the README's text), and
    /// where it means a screen of Garim's window (`about-install-leaving`:
    /// "leaving this screen", 버전, stops the installation;
    /// `state-strip-cannot-update`: "the 버전 screen of 설정";
    /// `confirm-as-is-body-windows` and `help-bare-windows`: "a screen
    /// opened from 설정"). A new
    /// 화면 fails here so that its author decides which it means. Every
    /// line that is not a comment counts for the message whose `id =` line
    /// came last, so continuation and variant lines count too; the total
    /// catches a line before any id. Read by lines from text with either
    /// line ending, so a CRLF checkout reads the same.
    #[test]
    fn korean_strings_say_hwamyeon_only_for_a_display_or_the_story() {
        const WORD: &str = "화면";
        let expected = BTreeMap::from([
            ("about-install-leaving".to_owned(), 1),
            ("about-readme-2".to_owned(), 1),
            ("confirm-as-is-body-windows".to_owned(), 1),
            ("help-bare-windows".to_owned(), 1),
            ("help-blurred-1".to_owned(), 1),
            ("start-no-local-display".to_owned(), 2),
            ("state-strip-cannot-update".to_owned(), 1),
            ("state-strip-update-not-installed".to_owned(), 1),
        ]);
        for ending in ["\n", "\r\n"] {
            let mut per_message: BTreeMap<String, usize> = BTreeMap::new();
            let mut total = 0;
            for (name, source) in KO_SOURCES {
                let text = source.replace("\r\n", "\n").replace('\n', ending);
                let mut current: Option<&str> = None;
                for line in text.lines().filter(|line| !line.starts_with('#')) {
                    if let Some(id) = scanned_id(line) {
                        current = Some(id);
                    }
                    let count = line.matches(WORD).count();
                    total += count;
                    if count > 0 {
                        let id = current.unwrap_or(name);
                        *per_message.entry(id.to_owned()).or_default() += count;
                    }
                }
            }
            assert_eq!(per_message, expected, "{ending:?}");
            assert_eq!(total, 9, "{ending:?}");
        }
    }

    #[test]
    fn the_limited_rights_line_carries_its_draft_marks() {
        assert!(marked_draft(EN_START, "start-limited-rights"), "en");
        assert!(marked_draft(KO_START, "start-limited-rights"), "ko");
    }

    #[test]
    fn the_no_camera_strings_carry_their_draft_marks() {
        for id in ["state-badge-no-camera", "state-strip-no-camera"] {
            assert!(
                marked_draft(EN_STATE, id) && marked_draft(KO_STATE, id),
                "{id}"
            );
        }
    }

    /// The guide's sentence is a draft in both languages, marked on the
    /// line directly above it, and reads exactly as written. Read by lines
    /// from text with either line ending, so a CRLF checkout reads the same.
    #[test]
    fn the_guide_strip_carries_its_draft_marks() {
        use crate::view_model::GUIDE_STRIP_ID;
        const MARK: &str = "# draft (FR-1): not yet confirmed by the maintainer";
        for ending in ["\n", "\r\n"] {
            for (tag, source) in [("en", EN_STATE), ("ko", KO_STATE)] {
                let text = source.replace("\r\n", "\n").replace('\n', ending);
                assert!(marked_draft(&text, GUIDE_STRIP_ID), "{tag} {ending:?}");
                let lines: Vec<&str> = text.lines().collect();
                let at = lines
                    .iter()
                    .position(|line| scanned_id(line) == Some(GUIDE_STRIP_ID));
                let mark = at.and_then(|at| at.checked_sub(1)).map(|at| lines[at]);
                assert_eq!(mark, Some(MARK), "{tag} {ending:?}");
            }
        }
        assert!(STATE_IDS.contains(&GUIDE_STRIP_ID));
        let en = Strings::new(Locale::En).label(GUIDE_STRIP_ID);
        assert_eq!(
            en,
            "Choose Garim Camera in your meeting app's camera settings"
        );
        let ko = Strings::new(Locale::Ko).label(GUIDE_STRIP_ID);
        assert_eq!(ko, "회의 앱의 카메라 설정에서 Garim Camera를 골라 주세요");
    }

    /// The two sentences of a copy that cannot update itself, as written,
    /// each a draft in both languages with its mark on the line directly
    /// above it: the strip's in `state.ftl`, the Version screen's in
    /// `about.ftl`. Read by lines from text with either line ending.
    const CANNOT_UPDATE_STRINGS: [(&str, &str, &str); 2] = [
        (
            crate::view_model::CANNOT_UPDATE_STRIP_ID,
            "이 가림은 스스로 업데이트할 수 없어요. 설정의 버전 화면에서 방법을 볼 수 있어요",
            "This copy of Garim can't update itself. Settings, then Version, says what to do",
        ),
        (
            "about-update-cannot-here",
            "이 가림은 스스로 업데이트할 수 없어요. 가림을 종료하고, 내려받은 Garim 디스크 이미지를 열어 거기 있는 가림을 응용 프로그램 폴더로 끌어 옮긴 뒤(이미 있으면 바꾸기) 거기서 다시 여세요.",
            "This copy of Garim cannot update itself. Quit Garim, open the Garim disk image you downloaded, drag Garim from it into the Applications folder (replace the one there), then open it from there.",
        ),
    ];

    #[test]
    fn the_cannot_update_strings_are_the_drafts_given() {
        const MARK: &str = "# draft (not in Applications): not yet confirmed by the maintainer";
        let (korean, english) = (Strings::new(Locale::Ko), Strings::new(Locale::En));
        for (id, ko, en) in CANNOT_UPDATE_STRINGS {
            assert_eq!(korean.label(id), ko, "{id}");
            assert_eq!(english.label(id), en, "{id}");
            let (en_source, ko_source) = if STATE_IDS.contains(&id) {
                (EN_STATE, KO_STATE)
            } else {
                assert!(ABOUT_IDS.contains(&id), "{id} is listed nowhere");
                (EN_ABOUT, KO_ABOUT)
            };
            for ending in ["\n", "\r\n"] {
                for (tag, source) in [("en", en_source), ("ko", ko_source)] {
                    let text = source.replace("\r\n", "\n").replace('\n', ending);
                    let lines: Vec<&str> = text.lines().collect();
                    let at = lines.iter().position(|line| scanned_id(line) == Some(id));
                    let mark = at.and_then(|at| at.checked_sub(1)).map(|at| lines[at]);
                    assert_eq!(mark, Some(MARK), "{id} {tag} {ending:?}");
                }
            }
        }
    }

    /// The sentence that an announced update was not installed, as written,
    /// a draft in both languages with its mark on the line directly above
    /// it. Read by lines from text with either line ending.
    #[test]
    fn the_not_installed_strip_is_the_draft_given() {
        use crate::view_model::UPDATE_NOT_INSTALLED_STRIP_ID as ID;
        const MARK: &str = "# draft (update on Windows): not yet confirmed by the maintainer";
        assert!(STATE_IDS.contains(&ID));
        assert_eq!(
            Strings::new(Locale::En).label(ID),
            "The update was not installed. Settings, then Version, says what to do"
        );
        assert_eq!(
            Strings::new(Locale::Ko).label(ID),
            "업데이트가 설치되지 않았어요. 설정의 버전 화면에서 방법을 볼 수 있어요"
        );
        for ending in ["\n", "\r\n"] {
            for (tag, source) in [("en", EN_STATE), ("ko", KO_STATE)] {
                let text = source.replace("\r\n", "\n").replace('\n', ending);
                let lines: Vec<&str> = text.lines().collect();
                let at = lines.iter().position(|line| scanned_id(line) == Some(ID));
                let mark = at.and_then(|at| at.checked_sub(1)).map(|at| lines[at]);
                assert_eq!(mark, Some(MARK), "{tag} {ending:?}");
            }
        }
    }

    /// Russian's update paragraph of Setup's "What Setup does" page, as the
    /// translator gave it, with its draft mark on the line directly above.
    /// It is held to the letter because Setup's box shows twenty lines and
    /// this page fills them: a longer sentence here puts the privacy
    /// statement's address under the box's edge. It says that automatic
    /// updates start switched on, which ADR-0027 asks of the page. What this
    /// test cannot see: the line count itself, where the address falls, and
    /// the page's other four paragraphs (a longer one of those tips the page
    /// as well); no test counts lines: all of that is seen only by counting
    /// the lines of Setup's page by hand, at 100 % and 150 % scaling. Read by
    /// lines from text with either line ending.
    #[test]
    fn the_russian_setup_page_update_paragraph_is_the_draft_given() {
        const ID: &str = "installer-does-update";
        const MARK: &str = "# draft (Windows installer): not yet confirmed by the maintainer";
        const TEXT: &str = "Когда автоматические обновления включены (так по умолчанию), Garim спрашивает GitHub, есть ли новая версия, вскоре после запуска и затем примерно раз в день, пока работает. Новую версию он скачивает сам и, сообщив об этом в своем окне, запускает программу установки этой версии. Затем Windows запросит разрешение.";
        let expected = format!("{ID} = {TEXT}");
        for ending in ["\n", "\r\n"] {
            let text = RU_INSTALLER.replace("\r\n", "\n").replace('\n', ending);
            let lines: Vec<&str> = text.lines().collect();
            let at = lines.iter().position(|line| scanned_id(line) == Some(ID));
            assert_eq!(
                at.map(|at| lines[at]),
                Some(expected.as_str()),
                "{ending:?}"
            );
            let mark = at.and_then(|at| at.checked_sub(1)).map(|at| lines[at]);
            assert_eq!(mark, Some(MARK), "{ending:?}");
        }
    }

    /// The stopped row's sentence after a start in which the capture
    /// process could not start, as written in English and Korean; in every
    /// language's file its draft mark stands directly above it and the
    /// detector's sentence directly before that mark. The files are read by
    /// `lines()`, which ends a line at LF and at CRLF alike, so a checkout
    /// with either ending reads the same.
    #[test]
    fn the_not_started_strip_is_the_draft_given() {
        const ID: &str = "state-strip-stopped-not-started";
        const MARK: &str = "# draft (capture process): not yet confirmed by the maintainer";
        assert!(STATE_IDS.contains(&ID));
        assert_eq!(
            Strings::new(Locale::En).label(ID),
            "Garim couldn't get ready to open the camera. Try again, or quit Garim and open it again"
        );
        assert_eq!(
            Strings::new(Locale::Ko).label(ID),
            "가림이 카메라를 열 준비를 하지 못했어요. 다시 시도하거나, 가림을 종료한 뒤 다시 열어 주세요"
        );
        for locale in Locale::SHIPPED {
            let lines: Vec<&str> = locale.files()[0].lines().collect();
            let at = lines.iter().position(|line| scanned_id(line) == Some(ID));
            let mark_at = at.and_then(|at| at.checked_sub(1));
            assert_eq!(mark_at.map(|at| lines[at]), Some(MARK), "{locale:?}");
            let before =
                mark_at.and_then(|at| lines[..at].iter().rev().find_map(|line| scanned_id(line)));
            assert_eq!(
                before,
                Some("state-strip-stopped-cannot-cover"),
                "{locale:?}"
            );
        }
    }

    /// As the sibling's: the sentence names the way by the labels the
    /// window shows, in both languages.
    #[test]
    fn the_not_installed_strip_names_the_settings_and_version_labels() {
        use crate::view_model::UPDATE_NOT_INSTALLED_STRIP_ID;
        for locale in Locale::SHIPPED {
            let strings = Strings::new(locale);
            let strip = strings.label(UPDATE_NOT_INSTALLED_STRIP_ID);
            for label in ["settings-title", "about-version"] {
                let name = strings.label(label);
                assert!(
                    strip.contains(&name),
                    "{locale:?} {label} {name:?}: {strip}"
                );
            }
        }
    }

    /// The strip names the way to the screen that says what to do by the
    /// labels the window shows: the Settings button's and the Version
    /// row's, in both languages.
    #[test]
    fn the_cannot_update_strip_names_the_settings_and_version_labels() {
        use crate::view_model::CANNOT_UPDATE_STRIP_ID;
        for locale in Locale::SHIPPED {
            let strings = Strings::new(locale);
            let strip = strings.label(CANNOT_UPDATE_STRIP_ID);
            for label in ["settings-title", "about-version"] {
                let name = strings.label(label);
                assert!(
                    strip.contains(&name),
                    "{locale:?} {label} {name:?}: {strip}"
                );
            }
        }
    }

    /// No install line names the Applications folder: a copy that does not
    /// run from `/Applications/Garim.app` reads that it cannot install new
    /// versions, and the line above the status says what to do.
    #[test]
    fn no_install_line_names_the_applications_folder() {
        const GONE: &str = "about-install-not-applications";
        for locale in Locale::SHIPPED {
            let (tag, source) = (locale.tag(), file_of(locale, "about"));
            let source = source.replace("\r\n", "\n");
            assert!(
                !source.lines().any(|line| scanned_id(line) == Some(GONE)),
                "{tag}"
            );
            assert!(!source.contains(GONE), "{tag}");
        }
        assert!(!INSTALL_LINE_IDS.contains(&GONE));
        assert!(!ABOUT_IDS.contains(&GONE));
        assert!(!KO_ABOUT_DRAFTS.contains(&GONE));
        assert!(!STATE_IDS.contains(&GONE));
    }

    /// The strings of covering switched off (비활성), with their files and
    /// texts in Korean and English, each a draft in both languages, marked
    /// on the line directly above it. Read by lines from text with either
    /// line ending, so a CRLF checkout reads the same.
    const COVERING_OFF_STRINGS: [(&str, &str, &str); 6] = [
        ("controls-style-off", "비활성", "Off"),
        (
            "controls-off-note",
            "얼굴을 가리지 않아요",
            "Faces are not covered",
        ),
        (
            "state-badge-not-covering",
            "얼굴 안 가리는 중",
            "Not covering",
        ),
        (
            "state-strip-not-covering-sent",
            "가리는 방식이 비활성이라 얼굴을 가리지 않고 보내고 있어요",
            "Cover style is Off, so faces are sent uncovered",
        ),
        (
            "state-strip-not-covering-not-sent",
            "가리는 방식이 비활성이에요. 얼굴을 가리지 않아요",
            "Cover style is Off. Faces are not covered",
        ),
        (
            "settings-face-lost-off-note",
            "가리는 방식이 비활성인 동안에는 쓰이지 않아요",
            "Not used while Cover style is Off",
        ),
    ];

    #[test]
    fn the_covering_off_strings_are_drafts_and_exact_in_both_languages() {
        let (korean, english) = (Strings::new(Locale::Ko), Strings::new(Locale::En));
        for (id, ko, en) in COVERING_OFF_STRINGS {
            assert_eq!(korean.label(id), ko, "{id}");
            assert_eq!(english.label(id), en, "{id}");
        }
        let with_app = "state-badge-not-covering-with-app";
        for (source, expected) in [
            (EN_STATE, "Not covering · Zoom"),
            (KO_STATE, "얼굴 안 가리는 중 · Zoom"),
        ] {
            let (text, errors) = format_raw(source, with_app, Some("Zoom"), None);
            assert_eq!(errors, 0);
            assert_eq!(text.replace(['\u{2068}', '\u{2069}'], ""), expected);
        }
        let ids = COVERING_OFF_STRINGS.map(|(id, ..)| id);
        let files = [
            (EN_CONTROLS, KO_CONTROLS),
            (EN_STATE, KO_STATE),
            (EN_SETTINGS, KO_SETTINGS),
        ];
        for ending in ["\n", "\r\n"] {
            for id in ids.into_iter().chain([with_app]) {
                let (en, ko) = files
                    .into_iter()
                    .find(|(en, _)| ids_in(en).contains(id))
                    .unwrap_or_else(|| panic!("{id} in no file"));
                for (tag, source) in [("en", en), ("ko", ko)] {
                    let text = source.replace("\r\n", "\n").replace('\n', ending);
                    assert!(
                        marked_covering_off_draft(&text, id),
                        "{tag} {id} {ending:?}"
                    );
                }
            }
        }
    }

    /// Whether the line directly above `id`'s entry in `source` is the
    /// covering-off strings' draft mark.
    fn marked_covering_off_draft(source: &str, id: &str) -> bool {
        const MARK: &str = "# draft (covering off): not yet confirmed by the maintainer";
        let lines: Vec<&str> = source.lines().collect();
        let at = lines.iter().position(|line| scanned_id(line) == Some(id));
        let mark = at.and_then(|at| at.checked_sub(1)).map(|at| lines[at]);
        mark == Some(MARK)
    }

    /// The own picture's strip sentences in Korean and English, and whether
    /// the Korean one is a draft: two are the maintainer's own sentences;
    /// every other, and every English one, is a draft marked on the line
    /// directly above it. Read by lines from text with either line ending,
    /// so a CRLF checkout reads the same.
    const OWN_STRIP_STRINGS: [(&str, &str, &str, bool); 8] = [
        (
            "state-strip-own-too-large",
            "15MB보다 큰 그림은 쓸 수 없어요",
            "Pictures larger than 15MB can't be used",
            true,
        ),
        (
            "state-strip-own-too-wide",
            "한 변이 4096픽셀보다 긴 그림은 쓸 수 없어요",
            "Pictures longer than 4096 pixels on a side can't be used",
            true,
        ),
        (
            "state-strip-own-unreadable",
            "이 파일은 PNG나 JPEG 그림으로 읽을 수 없어요",
            "This file can't be read as a PNG or JPEG picture",
            true,
        ),
        (
            "state-strip-own-empty",
            "이 그림에는 그릴 부분이 없어요",
            "There is nothing in this picture to draw",
            true,
        ),
        (
            "state-strip-own-not-kept",
            "내 그림을 저장하지 못해서 쓰지 않았어요",
            "Your picture couldn't be kept, so it isn't used",
            true,
        ),
        (
            "state-strip-own-not-removed",
            "내 그림 파일을 지우지 못했어요",
            "The picture's copy could not be removed",
            true,
        ),
        (
            "state-strip-own-missing",
            "내 그림을 찾을 수 없어요. 다시 골라 주세요",
            "Your picture can't be found. Choose it again",
            false,
        ),
        (
            "state-strip-own-covers-little",
            "내 그림이 얼굴을 다 가리지 못해요",
            "Your picture doesn't cover the whole face",
            false,
        ),
    ];

    #[test]
    fn the_own_picture_strips_are_exact_and_their_drafts_marked() {
        const MARK: &str = "# draft (own picture): not yet confirmed by the maintainer";
        let (korean, english) = (Strings::new(Locale::Ko), Strings::new(Locale::En));
        for (id, ko, en, ko_draft) in OWN_STRIP_STRINGS {
            assert!(STATE_IDS.contains(&id), "{id}");
            assert_eq!(korean.label(id), ko, "{id}");
            assert_eq!(english.label(id), en, "{id}");
            for ending in ["\n", "\r\n"] {
                for (tag, source, draft) in [("en", EN_STATE, true), ("ko", KO_STATE, ko_draft)] {
                    let text = source.replace("\r\n", "\n").replace('\n', ending);
                    let lines: Vec<&str> = text.lines().collect();
                    let at = lines.iter().position(|line| scanned_id(line) == Some(id));
                    let above = at.and_then(|at| at.checked_sub(1)).map(|at| lines[at]);
                    assert_eq!(above == Some(MARK), draft, "{tag} {id} {ending:?}");
                    if !draft {
                        assert!(!above.is_some_and(|line| line.starts_with("# draft")));
                    }
                }
            }
        }
    }

    /// What the window says while a chosen setting is replaced because
    /// Garim cannot confirm its tray icon, in Korean and English, every one
    /// a draft marked on the line directly above it in both files. Read by
    /// lines from text with either line ending, so a CRLF checkout reads the
    /// same.
    const TRAY_NOT_CONFIRMED_STRINGS: [(&str, &str, &str); 3] = [
        (
            "controls-off-note-not-in-effect",
            "지금은 적용되지 않아요",
            "Not in effect right now",
        ),
        (
            "state-strip-off-not-in-effect-no-tray",
            "가리는 방식이 비활성이지만, 가림 아이콘이 시스템 트레이에 있는지 확인되지 않는 동안에는 적용되지 않아요",
            "Cover style is Off, but that isn't in effect while Garim can't confirm its icon is in the system tray",
        ),
        (
            "state-strip-face-lost-blurred-no-tray",
            "얼굴을 못 찾았어요. 가림 아이콘이 시스템 트레이에 있는지 확인되지 않는 동안에는 영상을 흐리게 해요",
            "No face found. The picture stays blurred while Garim can't confirm its icon is in the system tray",
        ),
    ];

    #[test]
    fn the_tray_not_confirmed_strings_are_exact_and_their_drafts_marked() {
        const MARK: &str = "# draft (tray not confirmed): not yet confirmed by the maintainer";
        let (korean, english) = (Strings::new(Locale::Ko), Strings::new(Locale::En));
        for (id, ko, en) in TRAY_NOT_CONFIRMED_STRINGS {
            let (listed, files) = if STATE_IDS.contains(&id) {
                (true, (EN_STATE, KO_STATE))
            } else {
                (CONTROLS_IDS.contains(&id), (EN_CONTROLS, KO_CONTROLS))
            };
            assert!(listed, "{id}");
            assert_eq!(korean.label(id), ko, "{id}");
            assert_eq!(english.label(id), en, "{id}");
            for ending in ["\n", "\r\n"] {
                for (tag, source) in [("en", files.0), ("ko", files.1)] {
                    let text = source.replace("\r\n", "\n").replace('\n', ending);
                    let lines: Vec<&str> = text.lines().collect();
                    let at = lines.iter().position(|line| scanned_id(line) == Some(id));
                    let above = at.and_then(|at| at.checked_sub(1)).map(|at| lines[at]);
                    assert_eq!(above, Some(MARK), "{tag} {id} {ending:?}");
                }
            }
        }
    }

    /// The own picture's tile and links in Korean and English, every one a
    /// draft marked on the line directly above it in both files. Read by
    /// lines from text with either line ending, so a CRLF checkout reads the
    /// same.
    const OWN_CONTROLS_STRINGS: [(&str, &str, &str); 6] = [
        ("controls-emoji-own", "내 그림", "My picture"),
        ("controls-own-add", "내 그림 고르기", "Add my picture"),
        ("controls-own-change", "바꾸기", "Change"),
        (
            "controls-own-change-name",
            "내 그림 바꾸기",
            "Change my picture",
        ),
        ("controls-own-remove", "지우기", "Remove"),
        (
            "controls-own-remove-name",
            "내 그림 지우기",
            "Remove my picture",
        ),
    ];

    #[test]
    fn the_own_picture_controls_are_exact_and_their_drafts_marked() {
        const MARK: &str = "# draft (own picture): not yet confirmed by the maintainer";
        let (korean, english) = (Strings::new(Locale::Ko), Strings::new(Locale::En));
        for (id, ko, en) in OWN_CONTROLS_STRINGS {
            assert!(CONTROLS_IDS.contains(&id), "{id}");
            assert_eq!(korean.label(id), ko, "{id}");
            assert_eq!(english.label(id), en, "{id}");
            for ending in ["\n", "\r\n"] {
                for (tag, source) in [("en", EN_CONTROLS), ("ko", KO_CONTROLS)] {
                    let text = source.replace("\r\n", "\n").replace('\n', ending);
                    let lines: Vec<&str> = text.lines().collect();
                    let at = lines.iter().position(|line| scanned_id(line) == Some(id));
                    let above = at.and_then(|at| at.checked_sub(1)).map(|at| lines[at]);
                    assert_eq!(above, Some(MARK), "{tag} {id} {ending:?}");
                }
            }
        }
    }

    /// The open panel's file type name for the own picture, a draft in
    /// both files, marked on the line directly above it, read by lines from
    /// text with either line ending.
    #[test]
    fn the_own_picture_filter_name_is_exact_and_marked() {
        const MARK: &str = "# draft (own picture): not yet confirmed by the maintainer";
        let id = crate::window::app::OWN_FILTER_ID;
        assert_eq!(Strings::new(Locale::Ko).label(id), "그림");
        assert_eq!(Strings::new(Locale::En).label(id), "Pictures");
        for ending in ["\n", "\r\n"] {
            for (tag, source) in [("en", EN_CONTROLS), ("ko", KO_CONTROLS)] {
                let text = source.replace("\r\n", "\n").replace('\n', ending);
                let lines: Vec<&str> = text.lines().collect();
                let at = lines.iter().position(|line| scanned_id(line) == Some(id));
                let above = at.and_then(|at| at.checked_sub(1)).map(|at| lines[at]);
                assert_eq!(above, Some(MARK), "{tag} {ending:?}");
            }
        }
    }

    /// The no-camera strip tells the user to press the button, so in each
    /// language it holds the button's label: a renamed label fails here,
    /// and whoever renames it rewrites the sentence. A label shortened to
    /// a part of itself would still pass.
    #[test]
    fn the_no_camera_strip_names_the_button_by_its_label() {
        for locale in Locale::SHIPPED {
            let strings = Strings::new(locale);
            let label = strings.label("state-action-try-again");
            let strip = strings.label("state-strip-no-camera");
            assert!(strip.contains(&label), "{locale:?}: {strip:?} {label:?}");
        }
    }

    /// Every English tray string is a draft (the quit question's Korean
    /// drafts are pinned with it above).
    #[test]
    fn every_english_tray_string_is_marked_draft() {
        for id in TRAY_IDS {
            assert!(marked_draft(EN_TRAY, id), "{id}");
        }
    }

    /// ui-spec section 4's names, the mask row's two titles and
    /// `design/tokens.json`'s colour names: accepted text, character for
    /// character.
    #[test]
    fn the_accepted_korean_controls_text_is_exact() {
        let korean = Strings::new(Locale::Ko);
        for (id, text) in [
            ("controls-style", "가리는 방식"),
            ("controls-style-mask", "마스크"),
            ("controls-style-mosaic", "모자이크"),
            ("controls-style-emoji", "이모지"),
            ("controls-mask-shape", "마스크 종류"),
            ("controls-mask-colour", "마스크 색상"),
            ("controls-mosaic-size", "모자이크 크기"),
            ("controls-emoji", "이모지"),
            ("controls-mosaic-fine", "잘게"),
            ("controls-mosaic-medium", "보통"),
            ("controls-mosaic-coarse", "크게"),
            ("controls-colour-white", "흰색"),
            ("controls-colour-beige", "베이지"),
            ("controls-colour-pink", "핑크"),
            ("controls-colour-blue", "블루"),
            ("controls-colour-sky", "하늘색"),
            ("controls-colour-black", "블랙"),
        ] {
            assert_eq!(korean.label(id), text, "{id}");
            assert!(!marked_draft(KO_CONTROLS, id), "{id} is marked a draft");
        }
    }

    /// The emoji's, the picker's and the mask shapes' ordinals' Korean and
    /// every English string are drafts.
    #[test]
    fn the_controls_drafts_are_marked() {
        for id in CONTROLS_IDS {
            assert!(marked_draft(EN_CONTROLS, id), "en {id}");
            let draft_in_korean = id.starts_with("controls-emoji-")
                || id.starts_with("picker-")
                || id.starts_with("controls-mask-shape-")
                || id.starts_with("controls-own-")
                || [
                    "controls-background-change",
                    "controls-style-off",
                    "controls-off-note",
                    "controls-off-note-not-in-effect",
                ]
                .contains(id);
            assert_eq!(marked_draft(KO_CONTROLS, id), draft_in_korean, "ko {id}");
        }
    }

    /// The listed ids, every face-lost option's line among them, are
    /// accepted Korean, character for character, with no draft mark, and
    /// each English line of them is a marked draft.
    #[test]
    fn the_settings_list_text_is_exact_and_its_drafts_marked() {
        let korean = Strings::new(Locale::Ko);
        for (id, text) in [
            ("settings-face-lost", "영상에서 얼굴을 못 찾을 때"),
            ("settings-face-lost-blur", "영상 전체를 흐리게 하기"),
            ("settings-face-lost-cover", "영상을 끄기"),
            ("settings-face-lost-freeze", "마지막 장면에서 멈추기"),
            ("settings-face-lost-as-is", "그대로 보여주기"),
            (
                "settings-blur-detail",
                "얼굴을 찾을 수 없으면 전체를 강하게 흐리게 만들어요.",
            ),
            (
                "settings-cover-detail",
                "얼굴을 찾을 수 없으면 영상 통째로 검은색으로 바꿔요.",
            ),
            (
                "settings-as-is-detail",
                "얼굴을 찾을 수 없어도 지금 영상 그대로 나가요.",
            ),
            (
                "settings-freeze-detail",
                "너무 옆을 보는 등 얼굴 가리기가 안 되는 상황일 때는 얼굴이 마지막으로 가려졌던 장면으로 잠시 멈춰요.",
            ),
            (
                "confirm-as-is-title",
                "얼굴을 못 찾으면 영상을 그대로 보여줄까요?",
            ),
            (
                "confirm-as-is-body",
                "얼굴을 찾지 못하는 동안에는 얼굴이 가려지지 않은 영상이 회의 앱에 그대로 나가요.",
            ),
            ("confirm-as-is-keep", "가린 채로 두기"),
            ("confirm-as-is-show", "그대로 보여주기"),
            ("settings-margin", "가리는 범위"),
            ("settings-margin-generous", "넉넉하게"),
            ("settings-margin-snug", "딱 맞게"),
            ("settings-margin-very-generous", "아주 넉넉하게"),
            ("settings-story", "가림을 만든 이유"),
            ("settings-auto-update", "자동 업데이트"),
            ("settings-auto-update-on", "켜기"),
            ("settings-auto-update-off", "끄기"),
        ] {
            assert_eq!(korean.label(id), text, "{id}");
            assert!(!marked_draft(KO_SETTINGS, id), "{id} is marked a draft");
            assert!(marked_draft(EN_SETTINGS, id), "en {id} is not marked");
        }
    }

    /// The Korean `about.ftl` messages that are not the maintainer's own text:
    /// the update check's and the install's (ADR-0026's and ADR-0029's draft
    /// wording, and the line of a copy that cannot update itself) and the
    /// licences row's name and sentence, and the log folder's row (ADR-0032).
    const KO_ABOUT_DRAFTS: [&str; 49] = [
        "about-update-check",
        "about-update-sentence",
        "about-update-sentence-automatic",
        "about-update-not-automatic",
        "about-update-cannot-here",
        "about-update-checking",
        "about-update-latest",
        UPDATE_NEWER_ID,
        "about-update-failed",
        "about-update-cannot-read",
        "about-update-releases",
        "about-log-folder-sentence",
        "about-log-folder-open",
        "about-install-now",
        "about-install-not-this-mac",
        "about-install-camera-off",
        "about-install-cannot-change",
        "about-install-not-this-copy",
        "about-install-offered",
        "about-install-downloading",
        "about-install-ready-automatic",
        "about-install-ready",
        "about-install-ready-at-opening",
        "about-install-ready-held",
        "about-install-installing",
        "about-install-failed-again-automatic",
        "about-install-failed-again",
        "about-install-failed-by-hand",
        "about-install-fetch-failed-again",
        "about-install-fetch-failed-press",
        "about-install-fetch-failed-by-hand",
        "about-install-leaving",
        "about-setup-waiting",
        "about-setup-stayed",
        "about-setup-reader",
        "about-setup-refused",
        "about-setup-not-installed",
        "about-update-outcome-installed",
        "about-update-outcome-in-use",
        "about-update-outcome-failed",
        "about-update-outcome-unknown",
        "about-update-notice",
        "about-update-notice-skip",
        "about-last-title",
        "about-last-body",
        "about-last-unknown-title",
        "about-last-unknown-body",
        "about-licences",
        "about-licences-note",
    ];

    /// 버전's install strings, section by section as the window's design
    /// gives the Korean, each a draft in both languages with its ADR's mark,
    /// read from the files as checked out (LF) and with CRLF line ends.
    #[test]
    fn the_install_strings_are_the_designs_and_drafts() {
        let korean = [
            ("about-install-now", "지금 설치"),
            (
                "about-install-not-this-mac",
                "새 버전이 나왔어요: 0.2.0. 이 Mac에서는 가림이 설치할 수 없어요.",
            ),
            (
                "about-install-camera-off",
                "새 버전이 나왔어요: 0.2.0. Garim Camera를 켜면 설치할 수 있어요.",
            ),
            (
                "about-install-cannot-change",
                "새 버전이 나왔어요: 0.2.0. 이 위치의 가림은 바꿀 수 없어요.",
            ),
            (
                "about-install-not-this-copy",
                "새 버전이 나왔어요: 0.2.0. 이 가림은 새 버전을 설치할 수 없어요.",
            ),
            (
                "about-install-offered",
                "새 버전이 나왔어요: 0.2.0. 지금 설치를 누르면 받아서 설치해요.",
            ),
            ("about-install-downloading", "새 버전을 받고 있어요: 0.2.0"),
            (
                "about-install-ready-automatic",
                "새 버전을 받았어요: 0.2.0. 가림 창을 닫아 두고 카메라를 쓰는 앱이 없으면 가림이 설치를 시도해요.",
            ),
            (
                "about-install-ready",
                "새 버전을 받았어요: 0.2.0. 지금 설치를 누르면 설치해요.",
            ),
            (
                "about-install-ready-at-opening",
                "새 버전을 받았어요: 0.2.0. 지금 설치를 누르면 설치해요. 누르지 않아도 다음에 가림 창을 열 때 가림 카메라를 쓰는 프로그램이 없으면 가림이 알린 뒤 설치를 시도해요.",
            ),
            (
                "about-install-ready-held",
                "새 버전을 받았어요: 0.2.0. 카메라를 쓰는 앱이 있어서 지금은 설치할 수 없어요.",
            ),
            ("about-install-installing", "설치하고 있어요: 0.2.0"),
            (
                "about-install-failed-again-automatic",
                "설치하지 못했어요: 0.2.0. 가림을 다시 시작하면 가림이 다시 시도해요.",
            ),
            (
                "about-install-failed-again",
                "설치하지 못했어요: 0.2.0. 가림을 다시 시작한 뒤에 다시 설치할 수 있어요.",
            ),
            (
                "about-install-failed-by-hand",
                "설치하지 못했어요: 0.2.0. 릴리스 페이지에서 받아 주세요.",
            ),
            (
                "about-install-fetch-failed-again",
                "새 버전을 받지 못했어요: 0.2.0. 나중에 가림이 다시 시도해요.",
            ),
            (
                "about-install-fetch-failed-press",
                "새 버전을 받지 못했어요: 0.2.0. 지금 설치를 누르면 다시 받아요.",
            ),
            (
                "about-install-fetch-failed-by-hand",
                "새 버전을 받지 못했어요: 0.2.0. 릴리스 페이지에서 받아 주세요.",
            ),
        ];
        let strings = Strings::new(Locale::Ko);
        for (id, text) in korean {
            assert_eq!(strings.format_with(id, argument(id)), text, "{id}");
            for source in [EN_ABOUT, KO_ABOUT] {
                let crlf = source.replace("\r\n", "\n").replace('\n', "\r\n");
                assert!(marked_install_draft(source, id), "{id}");
                assert!(marked_install_draft(&crlf, id), "{id} CRLF");
            }
        }
        assert_eq!(korean.len(), INSTALL_LINE_IDS.len() + 1);
    }

    /// The sentence that leaving 버전 stops the installation and the last
    /// window's two titles and bodies are the plan's texts in both
    /// languages, each a draft with ADR-0029's mark, read with LF and CRLF.
    #[test]
    fn the_leaving_and_last_window_strings_are_the_designs_and_drafts() {
        let texts = [
            (
                "about-install-leaving",
                "이 화면을 벗어나면 설치를 멈춰요.",
                "Leaving this screen stops the installation.",
            ),
            (
                "about-last-title",
                "가림을 다시 설치해 주세요",
                "Please install Garim again",
            ),
            (
                "about-last-body",
                "업데이트를 마치지 못했어요. 릴리스 페이지에서 가림을 받아 다시 설치해 주세요. 이 창을 닫으면 가림이 종료돼요.",
                "The update could not be finished. Please download Garim from the releases page and install it again. Garim quits when this window is closed.",
            ),
            (
                "about-last-unknown-title",
                "업데이트가 중단됐어요",
                "The update was interrupted",
            ),
            (
                "about-last-unknown-body",
                "가림이 그대로 있을 수도 있고 없을 수도 있어요. 가림이 시작되지 않으면 릴리스 페이지에서 받아 다시 설치해 주세요. 이 창을 닫으면 가림이 종료돼요.",
                "Garim may or may not still be in place. If Garim does not start, please download it from the releases page and install it again. Garim quits when this window is closed.",
            ),
        ];
        let (korean, english) = (Strings::new(Locale::Ko), Strings::new(Locale::En));
        for (id, ko, en) in texts {
            assert_eq!(korean.label(id), ko, "{id}");
            assert_eq!(english.label(id), en, "{id}");
            for source in [EN_ABOUT, KO_ABOUT] {
                let crlf = source.replace("\r\n", "\n").replace('\n', "\r\n");
                assert!(marked_install_draft(source, id), "{id}");
                assert!(marked_install_draft(&crlf, id), "{id} CRLF");
            }
            assert!(!INSTALL_LINE_IDS.contains(&id), "{id} takes no version");
        }
    }

    /// The Windows install's sentences and the installer's outcome lines are
    /// the brief's texts in both languages, each a draft with its own mark
    /// directly above it, read with LF and CRLF.
    #[test]
    fn the_windows_update_strings_are_the_drafts_given() {
        let texts = [
            (
                "about-setup-waiting",
                "가림이 설치 프로그램을 시작하고 있어요. Windows가 승인을 물어봐요.",
                "Garim is starting the installer. Windows will ask for your approval.",
            ),
            (
                "about-setup-stayed",
                "가림 카메라를 쓰는 프로그램이 있어서 가림은 열린 채로 있고, 설치 프로그램은 설치하지 않고 끝나요.",
                "A program is using Garim Camera, so Garim stays open and the installer will stop without installing.",
            ),
            (
                "about-setup-reader",
                "가림 카메라를 쓰는 프로그램이 있어요. 그 프로그램을 닫은 뒤 설치하세요.",
                "A program is using Garim Camera. Close it, then install.",
            ),
            (
                "about-setup-refused",
                "업데이트를 설치하지 못했어요. 가림을 종료하고 릴리스 페이지의 설치 프로그램을 실행하세요. 가림 카메라를 쓰는 프로그램이 있으면 먼저 닫으세요.",
                "The update could not be installed. Quit Garim and run the installer from the releases page; if a program is using Garim Camera, close it first.",
            ),
            (
                "about-setup-not-installed",
                "업데이트가 설치되지 않았어요.",
                "The update was not installed.",
            ),
            (
                "about-update-outcome-installed",
                "가림이 0.2.0 버전으로 업데이트됐어요.",
                "Garim was updated to 0.2.0.",
            ),
            (
                "about-update-outcome-in-use",
                "가림 카메라를 쓰는 프로그램이 있어서 업데이트를 설치하지 못했어요.",
                "The update could not be installed because a program was using Garim Camera.",
            ),
            (
                "about-update-outcome-failed",
                "업데이트가 끝나지 않았어요. 릴리스 페이지의 설치 프로그램을 실행하세요.",
                "The update did not finish. Run the installer from the releases page.",
            ),
            (
                "about-update-outcome-unknown",
                "업데이트가 끝나지 않았어요.",
                "The update did not finish.",
            ),
        ];
        let mark = "# draft (update on Windows): not yet confirmed by the maintainer";
        let (korean, english) = (Strings::new(Locale::Ko), Strings::new(Locale::En));
        for (id, ko, en) in texts {
            assert_eq!(korean.update_outcome(id, "0.2.0"), ko, "{id}");
            assert_eq!(english.update_outcome(id, "0.2.0"), en, "{id}");
            for source in [EN_ABOUT, KO_ABOUT] {
                // Read by lines from normalised text: a Windows checkout
                // holds the files with CRLF.
                let text = source.replace("\r\n", "\n");
                let lines: Vec<&str> = text.lines().collect();
                let at = lines.iter().position(|line| scanned_id(line) == Some(id));
                let at = at.unwrap_or_else(|| panic!("{id} missing"));
                assert!(at > 0 && lines[at - 1] == mark, "{id}");
            }
        }
    }

    /// Whether the line before `id`'s entry in `source` is ADR-0029's draft
    /// mark, the text read by lines whatever their ends.
    fn marked_install_draft(source: &str, id: &str) -> bool {
        let normalised = source.replace("\r\n", "\n");
        let lines: Vec<&str> = normalised.lines().collect();
        let at = lines.iter().position(|line| scanned_id(line) == Some(id));
        let at = at.unwrap_or_else(|| panic!("{id} missing"));
        let mark = "# draft (ADR-0029): not yet confirmed by the maintainer";
        at > 0 && lines[at - 1] == mark
    }

    /// A Korean `about.ftl` message carries a draft mark exactly when its id is
    /// in [`KO_ABOUT_DRAFTS`]: the rest is ui-spec 7.1's Korean, the
    /// maintainer's own text. In English the README's story, the author's
    /// name, the nickname and the copyright line are the maintainer's, and
    /// `GitHub` is a name: all unmarked; every other English line is a
    /// draft.
    #[test]
    fn the_about_drafts_are_marked() {
        let own = [
            "about-readme-1",
            "about-readme-2",
            "about-readme-3",
            "about-author-name",
            "about-nickname",
            "about-github",
            "about-copyright",
        ];
        for id in ABOUT_IDS {
            let draft = KO_ABOUT_DRAFTS.contains(id);
            assert_eq!(marked_draft(KO_ABOUT, id), draft, "ko {id}");
            assert_eq!(marked_draft(EN_ABOUT, id), !own.contains(id), "en {id}");
        }
    }

    /// The author's name and nickname are the maintainer's own, one form in
    /// every language, and `GitHub` is the same name in all of them.
    #[test]
    fn the_authors_name_is_the_maintainers_in_every_language() {
        for locale in Locale::SHIPPED {
            let strings = Strings::new(locale);
            let name = strings.label("about-author-name");
            assert_eq!(name, "윤성훈(Sunghoon Yoon)", "{locale:?}");
            assert_eq!(strings.label("about-nickname"), "N.com", "{locale:?}");
            assert_eq!(strings.label("about-github"), "GitHub", "{locale:?}");
        }
    }

    /// A name is the same text in both languages and carries no draft
    /// mark; a draft is marked in both; the link's Korean is the
    /// maintainer's own words, unmarked, and its English a draft.
    #[test]
    fn the_licences_strings_are_marked_as_names_and_drafts() {
        let (english, korean) = (Strings::new(Locale::En), Strings::new(Locale::Ko));
        for (id, mark) in LICENCES_STRINGS {
            let (en, ko) = match mark {
                Mark::Name => (false, false),
                Mark::Draft => (true, true),
                Mark::KoreanIsTheMaintainers => (true, false),
            };
            assert_eq!(marked_draft(EN_ABOUT, id), en, "en {id}");
            assert_eq!(marked_draft(KO_ABOUT, id), ko, "ko {id}");
            if mark == Mark::Name {
                assert_eq!(english.label(id), korean.label(id), "{id}");
            }
        }
    }

    /// The entries show no purpose: no message of a work's purpose is left
    /// in either file.
    #[test]
    fn no_purpose_message_is_left() {
        for locale in Locale::SHIPPED {
            let (name, source) = (locale.tag(), file_of(locale, "about"));
            let left: Vec<&str> = ids_in(source)
                .into_iter()
                .filter(|id| id.starts_with("licences-") && id.ends_with("-purpose"))
                .collect();
            assert!(left.is_empty(), "{name}: {left:?}");
        }
    }

    /// The link to the full text and the full text's title and line: the
    /// link's Korean is the maintainer's words; the title is the licence's
    /// own name in both languages.
    #[test]
    fn the_full_text_strings_are_the_designs() {
        let korean = Strings::new(Locale::Ko);
        assert_eq!(korean.label("licences-full-text-link"), "GPL 전문 보기");
        for locale in Locale::SHIPPED {
            let title = Strings::new(locale).label("licence-text-title");
            assert_eq!(title, "GNU General Public License", "{locale:?}");
        }
    }

    /// The address enters the notice's second sentence only as its
    /// argument, shown as given in both languages and the pseudo locale.
    #[test]
    fn the_notice_takes_the_address_as_its_argument() {
        for locale in Locale::SHIPPED.into_iter().chain([Locale::Pseudo]) {
            let text = Strings::new(locale).licences_notice_texts(ADDRESS);
            assert!(text.contains(ADDRESS), "{locale:?}: {text}");
        }
        let english = Strings::new(Locale::En);
        let bare = english.label(LICENCES_NOTICE_TEXTS_ID);
        assert_eq!(bare, LICENCES_NOTICE_TEXTS_ID, "a placeholder shown");
    }

    /// The notice's English keeps each element the licence's own notice
    /// has: free software, the freedom to share and change, no warranty,
    /// where Garim's licence text is, and the address.
    #[test]
    fn the_notice_says_its_key_phrases_in_english() {
        let english = Strings::new(Locale::En);
        let terms = english.label("licences-notice-terms");
        for phrase in ["free software", "share and change", "no warranty"] {
            assert!(terms.contains(phrase), "{phrase}: {terms}");
        }
        assert!(terms.contains("GNU General Public License"), "{terms}");
        let texts = english.licences_notice_texts(ADDRESS);
        assert!(texts.contains("comes with Garim"), "{texts}");
        assert!(texts.contains(ADDRESS), "{texts}");
    }

    /// The note under Settings' licence row makes no claim about where
    /// the included parts' licence texts are.
    #[test]
    fn the_settings_note_claims_nothing_about_the_parts_texts() {
        let english = Strings::new(Locale::En).label("about-licences-note");
        assert!(!english.contains("texts come with"), "{english}");
        let korean = Strings::new(Locale::Ko).label("about-licences-note");
        assert!(!korean.contains("전문"), "{korean}");
    }

    /// The three paragraphs that follow `heading` in `readme`, read by
    /// lines: the lines after the heading up to the next line that starts
    /// a heading or a bold paragraph, blank lines between them dropped.
    fn readme_paragraphs<'r>(readme: &'r str, heading: &str) -> Vec<&'r str> {
        readme
            .lines()
            .skip_while(|line| *line != heading)
            .skip(1)
            .take_while(|line| !line.starts_with('#') && !line.starts_with("**"))
            .filter(|line| !line.trim().is_empty())
            .collect()
    }

    /// The story screen's first three paragraphs are the README's, in each
    /// language, character for character (the em dash and the curly
    /// apostrophe of the English kept), whether the README is checked out
    /// with LF or CRLF line ends.
    #[test]
    fn the_readme_story_is_the_readmes_text() {
        let readme = include_str!("../../../README.md");
        let crlf = readme.replace("\r\n", "\n").replace('\n', "\r\n");
        let ids = ["about-readme-1", "about-readme-2", "about-readme-3"];
        for source in [readme, crlf.as_str()] {
            for (locale, heading) in [
                (Locale::Ko, "## 가림을 만든 이야기"),
                (Locale::En, "## The Story Behind Garim"),
            ] {
                let paragraphs = readme_paragraphs(source, heading);
                let strings = Strings::new(locale);
                let shown: Vec<String> = ids.iter().map(|id| strings.label(id)).collect();
                assert_eq!(shown, paragraphs, "{locale:?}");
            }
        }
        let english = Strings::new(Locale::En);
        assert!(english.label(ids[0]).contains('\u{2014}'));
        assert!(english.label(ids[1]).contains('\u{2019}'));
    }

    /// The draft mark every Help message carries, in both languages: the
    /// Korean is not the maintainer's own text either.
    const HELP_DRAFT: &str = "# draft (help): not yet confirmed by the maintainer";

    /// Every Help message is a draft in both locales, the mark on the line
    /// directly above it. Read by lines from text with either line ending,
    /// so a CRLF checkout reads the same.
    #[test]
    fn the_help_strings_are_drafts_in_both_locales() {
        for ending in ["\n", "\r\n"] {
            for (tag, source) in [("en", EN_HELP), ("ko", KO_HELP)] {
                let text = source.replace("\r\n", "\n").replace('\n', ending);
                let lines: Vec<&str> = text.lines().collect();
                for id in HELP_IDS {
                    let at = lines.iter().position(|line| scanned_id(line) == Some(id));
                    let mark = at.and_then(|at| at.checked_sub(1)).map(|at| lines[at]);
                    assert_eq!(mark, Some(HELP_DRAFT), "{tag} {id} {ending:?}");
                }
            }
        }
    }

    /// The bar's Help button and the tray's Help item are marked as their
    /// neighbours are: `window-help` a draft in both languages, as
    /// `window-settings`; `tray-help` a draft in English and, as
    /// `tray-settings`, not in Korean, whose 도움말 is ui-spec section 5's.
    #[test]
    fn the_help_button_and_item_are_marked_as_their_neighbours() {
        for source in [EN_WINDOW, KO_WINDOW] {
            assert!(marked_draft(source, "window-help"));
            assert!(marked_draft(source, "window-settings"));
        }
        assert!(marked_draft(EN_TRAY, "tray-help"));
        assert!(!marked_draft(KO_TRAY, "tray-help"));
        assert!(!marked_draft(KO_TRAY, "tray-settings"));
        assert_eq!(Strings::new(Locale::Ko).label("window-help"), "도움말");
        assert_eq!(Strings::new(Locale::En).label("window-help"), "Help");
        assert_eq!(Strings::new(Locale::En).label("tray-help"), "Help");
    }

    /// Help's text, character for character, in Korean and English.
    #[test]
    fn the_help_text_is_the_designs() {
        let (korean, english) = (Strings::new(Locale::Ko), Strings::new(Locale::En));
        for (id, ko, en) in HELP_TEXT {
            assert_eq!(korean.label(id), ko, "ko {id}");
            assert_eq!(english.label(id), en, "en {id}");
        }
        let listed: BTreeSet<&str> = HELP_TEXT.iter().map(|(id, _, _)| *id).collect();
        assert_eq!(listed, HELP_IDS.iter().copied().collect());
    }

    const HELP_TEXT: [(&str, &str, &str); 30] = [
        ("help-title", "도움말", "Help"),
        (
            "help-choose-title",
            "Garim Camera 고르기",
            "Choosing Garim Camera",
        ),
        (
            "help-choose-1",
            "회의 앱의 카메라 설정에서 Garim Camera를 골라 주세요.",
            "Choose Garim Camera in your meeting app's camera settings.",
        ),
        (
            "help-choose-2",
            "브라우저에서 하는 회의라면, 사이트나 브라우저가 어떤 카메라를 쓸지 물을 때 Garim Camera를 고르면 돼요.",
            "In a meeting in a browser, choose Garim Camera when the site or the browser asks which camera to use.",
        ),
        (
            "help-missing-title",
            "목록에 Garim Camera가 없어요",
            "Garim Camera is not in the list",
        ),
        (
            "help-missing-1",
            "회의 앱을 완전히 껐다가 다시 열어 주세요.",
            "Quit the meeting app completely and open it again.",
        ),
        (
            "help-missing-2",
            "그래도 없으면 가림을 종료하고 다시 열어 주세요. macOS 15 이상에서는 그 전에 시스템 설정에서 Garim Camera를 껐다가 다시 켜 주세요. 끄는 동안에는 다른 앱에서도 Garim Camera를 쓸 수 없어요.",
            "If it is still missing, quit Garim and open it again. On macOS 15 and later, first turn Garim Camera off and on again in System Settings. While it is off, no app can use Garim Camera.",
        ),
        (
            "help-missing-3",
            "그래도 안 되면 Mac을 다시 시작해 주세요. 그래도 해결되지 않으면 시스템 설정에서 Garim Camera를 지우고 Mac을 다시 시작한 다음, 가림을 열어 Garim Camera를 다시 설치해 주세요.",
            "If that doesn't help, restart your Mac. If it still isn't solved, remove Garim Camera in System Settings, restart your Mac, then open Garim to install Garim Camera again.",
        ),
        (
            "help-grey-title",
            "상대방에게 회색 영상만 보여요",
            "Others see only a grey picture",
        ),
        (
            "help-grey-1",
            "가림이 보낼 수 있는 영상이 없으면 Garim Camera로 회색 영상이 나가요.",
            "When Garim has no picture it can send, Garim Camera sends a grey one.",
        ),
        (
            "help-grey-2",
            "가림이 실행 중인지 보고, 가림 창을 열어 지금 상태를 확인해 주세요.",
            "Check that Garim is running, then open its window and read the state it shows.",
        ),
        (
            "help-blurred-title",
            "영상 전체가 흐려요",
            "The whole picture is blurred",
        ),
        (
            "help-blurred-1",
            "영상 전체가 흐리다면 가림이 얼굴을 못 찾은 거예요. 화면을 정면으로 보고 얼굴 쪽을 밝게 해 주세요.",
            "If the whole picture is blurred, Garim did not find your face. Face the screen and light your face.",
        ),
        (
            "help-blurred-2",
            "얼굴을 못 찾을 때 무엇을 보여 줄지는 설정의 '영상에서 얼굴을 못 찾을 때'에서 바꿀 수 있어요.",
            "What is shown when no face is found can be changed in Settings, under \"When no face is found\".",
        ),
        (
            "help-mask-blur-title",
            "얼굴이 흐려지거나 마스크 없이 보이거나, 영상이 잠깐 멈춰요",
            "A face is blurred or shows without a mask, or the picture stops for a moment",
        ),
        (
            "help-mask-blur-1",
            "마스크 방식에서는 카메라가 켜진 뒤 첫 마스크를 씌울 수 있을 때까지 얼굴을 흐리게 가려요. 그 뒤로는 흐리게 가리지 않아요. 마스크를 씌우지 못한 얼굴(방금 들어온 사람, 세 번째 사람, 많이 돌린 얼굴)은 마스크 없이 보여요. 씌운 마스크를 믿을 수 없게 되면 먼저 몇 초 동안 조금 전 영상을 그대로 보내기도 해요.",
            "With the Mask style, when the camera starts Garim blurs faces until it can place the first mask. After that it draws no blur: a face it can't mask (someone who has just come into the picture, a third person, a face turned too far) shows without one. If a mask can no longer be trusted, Garim may first send an earlier picture for a few seconds.",
        ),
        (
            "help-mask-blur-2",
            "마스크를 아예 쓸 수 없으면 얼굴은 계속 흐리게 가려져요. 다른 방식을 골랐다가 '마스크'를 다시 고르면 다시 시도해요. 가림 창을 닫아 둔 동안에는 영상 위의 안내가 보이지 않아요.",
            "If masks can't be used at all, faces stay blurred. Choose another style and then \"Mask\" again, and Garim tries again. While Garim's window is closed, nothing on screen tells you this.",
        ),
        (
            "help-bare-title",
            "얼굴이 그대로 보여요",
            "My face shows as it is",
        ),
        (
            "help-bare-1",
            "회의 앱이 Garim Camera가 아닌 다른 카메라를 쓰고 있을 수 있어요. 회의 앱의 카메라 설정을 확인해 주세요.",
            "The meeting app may be using a camera other than Garim Camera. Check its camera settings.",
        ),
        (
            "help-bare-2",
            "설정에서 '그대로 보여주기'를 골랐다면, 얼굴을 못 찾는 동안 영상이 가려지지 않고 그대로 나가요.",
            "If \"Show as is\" is chosen in Settings, the picture goes out uncovered while no face is found.",
        ),
        (
            "help-bare-off",
            "가리는 방식에서 '비활성'을 골랐다면, 얼굴을 가리지 않고 영상이 그대로 나가요.",
            "If \"Off\" is chosen as the cover style, the picture goes out with no face covered.",
        ),
        (
            "help-bare-windows",
            "가림 창을 최소화했거나, 닫아서 트레이에 둔 동안, 그리고 설정이나 도움말, 설정에서 연 화면을 띄워 둔 동안에는 '그대로 보여주기'와 '비활성'이 쓰이지 않아요. 그때는 곧 '비활성' 대신 얼굴을 가리고, '그대로 보여주기' 대신 '영상 전체를 흐리게 하기'가 쓰여요.",
            "While Garim's window is minimised, is closed to the tray, or shows Settings, Help or a screen opened from Settings, \"Show as is\" and \"Off\" are not used. Soon faces are covered in place of \"Off\", and \"Blur the whole picture\" is used in place of \"Show as is\".",
        ),
        (
            "help-bare-later",
            "이미 가려진 얼굴이 있을 때 새로 나타난 얼굴(들어온 사람, 빠르게 움직인 내 얼굴)은 가림이 꾸준히 찾을 때까지 잠깐 가려지지 않을 수 있어요. 가림이 가끔씩만 찾는 얼굴은 계속 가려지지 않을 수 있어요. 그동안에도 가림은 얼굴을 가리고 있다고 표시해요.",
            "When a face is already covered, a face that newly appears (someone who comes into the picture, or your own face after a quick move) may not be covered for a moment, until Garim has found it steadily. A face Garim finds only now and then may stay uncovered. Meanwhile Garim goes on saying that faces are covered.",
        ),
        (
            "help-show-title",
            "일부러 얼굴을 보여 주려면",
            "Showing my face on purpose",
        ),
        (
            "help-show-1",
            "회의 앱에서 원래 쓰던 카메라를 고르면 돼요.",
            "Choose your usual camera in the meeting app.",
        ),
        (
            "help-show-off",
            "가리는 방식에서 '비활성'을 고르면 다른 방식을 고르거나 가림을 다시 시작할 때까지 얼굴을 가리지 않아요.",
            "Or choose \"Off\" as the cover style: faces stay uncovered until you choose a style again or restart Garim.",
        ),
        ("help-stop-title", "영상을 끄려면", "Stopping video"),
        (
            "help-stop-1",
            "회의 앱에 있는 비디오 끄기 버튼을 눌러 주세요.",
            "Use the meeting app's own stop-video button.",
        ),
        (
            "help-exam-title",
            "시험 감독 프로그램",
            "Exam and proctoring software",
        ),
        (
            "help-exam-1",
            "시험 감독 프로그램은 가상 카메라를 받아들이지 않을 수 있고, 가상 카메라를 쓰는 것을 규정 위반으로 볼 수도 있어요. 그런 프로그램에서 가림이 동작한다고 보장하지는 않아요.",
            "Exam and proctoring software may refuse virtual cameras, and may treat using one as breaking its rules. Garim does not promise to work with such software.",
        ),
    ];

    /// The labels Help quotes are the Settings strings they name, in each
    /// language: 영상에서 얼굴을 못 찾을 때 (the group), 그대로 보여주기
    /// (its option), 마스크 (the style) and 비활성 (covering switched off,
    /// twice). The Korean quotes with `'`, the English with `"`, each
    /// sentence exactly one piece, the label; another language may quote
    /// more (its own practice, as German's „…“), so there the label is
    /// among the pieces.
    #[test]
    fn the_quoted_settings_labels_in_help_are_the_settings_strings() {
        for locale in Locale::SHIPPED {
            let strings = Strings::new(locale);
            for (help, settings) in [
                ("help-blurred-2", "settings-face-lost"),
                ("help-bare-2", "settings-face-lost-as-is"),
                ("help-mask-blur-2", "controls-style-mask"),
                ("help-bare-off", "controls-style-off"),
                ("help-show-off", "controls-style-off"),
            ] {
                let text = strings.label(help);
                let quoted = quoted_pieces(&text, &quotes(locale));
                let label = strings.label(settings);
                let holds = match locale {
                    Locale::En | Locale::Ko => quoted
                        .as_ref()
                        .is_ok_and(|pieces| *pieces == [label.clone()]),
                    _ => quoted.as_ref().is_ok_and(|pieces| pieces.contains(&label)),
                };
                assert!(holds, "{locale:?} {help}: {text} {quoted:?}, not {label}");
            }
        }
    }

    /// What Help may not say in one language, compared in that language's
    /// lower case ([`lowered`]).
    struct Forbidden {
        /// A word that equals one of these.
        words: &'static [&'static str],
        /// A word that begins with one of these.
        starts: &'static [&'static str],
        /// The text contains one of these (may hold spaces or a hyphen).
        parts: &'static [&'static str],
        /// A word that contains one of these is innocent: it is taken out of
        /// the text before the three kinds above are looked for.
        innocent: &'static [&'static str],
    }

    /// The forbidden wording of each language. English's are whole words,
    /// Korean's parts of words; each translated language's list holds its
    /// glossary's "Forbidden word stems" and the forms of the translators'
    /// audit of them, and says what it leaves out.
    ///
    /// The translated lists were made by one rule, which a later entry
    /// keeps: an entry that contains a part of the same language is
    /// dropped (the part catches whatever it catches), and so is a word
    /// that begins with a start; innocent entries are never dropped by it,
    /// since each contains a part by its nature. A start is used where a
    /// part would catch an allowed word in the middle of another; an
    /// innocent entry where a forbidden part's word is itself allowed, and
    /// a text holding that innocent word and a forbidden stem in one word
    /// passes, which is the limit of that kind.
    fn forbidden(locale: Locale) -> Forbidden {
        match locale {
            Locale::En | Locale::Pseudo => Forbidden {
                words: &[
                    "anonymous",
                    "anonymity",
                    "protect",
                    "protection",
                    "protected",
                    "privacy",
                    "private",
                    "identity",
                    "safe",
                    "safely",
                    "safety",
                    "secure",
                    "security",
                    "secret",
                    "hide",
                    "hides",
                    "hidden",
                    "untraceable",
                ],
                starts: &[],
                parts: &[],
                innocent: &[],
            },
            Locale::Ko => Forbidden {
                words: &[],
                starts: &[],
                parts: &[
                    "익명",
                    "보호",
                    "프라이버시",
                    "개인정보",
                    "신원",
                    "안전",
                    "숨기",
                    "감시",
                ],
                innocent: &[],
            },
            Locale::De => DE_FORBIDDEN,
            Locale::Fr => FR_FORBIDDEN,
            Locale::Es => ES_FORBIDDEN,
            Locale::PtBr => PT_BR_FORBIDDEN,
            Locale::Pl => PL_FORBIDDEN,
            Locale::Tr => TR_FORBIDDEN,
            Locale::Id => ID_FORBIDDEN,
            Locale::Ru => RU_FORBIDDEN,
            Locale::Uk => UK_FORBIDDEN,
            Locale::Ja => JA_FORBIDDEN,
        }
    }

    /// German's forbidden wording: the forms of the adjective `sicher` as
    /// whole words, which leaves "Sicherheit" to the parts and "Stellen
    /// Sie sicher" out of German Help, and parts. "Aufbewahren" is
    /// innocent beside the part `bewahr`. The look-behind that would spare
    /// "Datenschutz" and the look-aheads that would spare the pane names
    /// are not expressed: the plain parts stay, so `schutz` catches
    /// „Datenschutz & Sicherheit“ and `sicherheit` „Sicherheit“, which only
    /// set-up and installer text name, not Help. Also caught: "Starnberg"
    /// (`tarn`), "versichert" and "Versicherung" (`sichert`, `sicherung`),
    /// "gesichert" (`sichert`), "Einstellungen sichern" (`sichern`),
    /// "anerkannt" and "verkannt" (`erkann`).
    const DE_FORBIDDEN: Forbidden = Forbidden {
        words: &["sicher", "sichere", "sicheren", "sicherer", "sicheres"],
        starts: &[],
        parts: &[
            "anonym",
            "schutz",
            "schütz",
            "versteck",
            "verberg",
            "geheim",
            "sicherheit",
            "identit",
            "mund-nasen",
            "ffp",
            "erkenn",
            "unkenntlich",
            "verschleier",
            "tarn",
            "verhüll",
            "maskier",
            "privat",
            "überwach",
            "identifi",
            "verbirg",
            "verbarg",
            "verborg",
            "vermumm",
            "erkann",
            "spion",
            "späh",
            "op-mask",
            "chirurg",
            "medizinisch",
            "sichern",
            "sichert",
            "sicherung",
            "bewahr",
            "abschirm",
            "geschirmt",
            "heimlich",
            "unsichtbar",
        ],
        innocent: &["aufbewahr"],
    };

    /// Polish's forbidden wording: starts where a part would catch an
    /// allowed word ("zachowuje", "przechowuje" and "schowek" pass beside
    /// the starts `chowa`, `schowa`; "ostrzeżenie" and "przestrzeń" beside
    /// `strzeg`, `strzec`), and parts, with "skrypt" and "synchronizacja"
    /// innocent beside `skry` and `chroni`. Of `nadz[oó]r` the nouns
    /// `nadzór`, `nadzoru` and `nadzorem` are parts; the stem `nadzor`
    /// itself stays out, because Polish Help names "nadzorowania
    /// egzaminów", the proctoring software the story is about, not anything
    /// Garim does. Also caught: "sekretarka" (`sekret`), "anachroniczny"
    /// (`chroni`); "ochronić" gives two findings (`ochron`, `chroni`).
    const PL_FORBIDDEN: Forbidden = Forbidden {
        words: &[],
        starts: &[
            "chowa", "chowy", "schowa", "schowy", "strzeg", "strzeż", "strzec", "tajn",
        ],
        parts: &[
            "anonim",
            "tożsam",
            "identyfik",
            "rozpozna",
            "maskow",
            "maseczk",
            "chirurg",
            "ffp",
            "respirator",
            "ochron",
            "prywatno",
            "zasłon",
            "kamufl",
            "przebran",
            "incognito",
            "inwigil",
            "nadzór",
            "nadzoru",
            "nadzorem",
            "monitorow",
            "bezpiecz",
            "ukry",
            "skry",
            "maskuj",
            "medyczn",
            "chroni",
            "chroń",
            "osłon",
            "osłani",
            "zasłani",
            "tajemnic",
            "sekret",
            "monitoruj",
            "monitoring",
            "szpieg",
        ],
        innocent: &["skrypt", "synchroni"],
    };

    /// Turkish's forbidden wording, read in Turkish lower case
    /// ([`lowered`]). The verb `maskele…` is caught by its parts and its
    /// imperative as a whole word, so that the plural noun "maskeler" and
    /// its case forms stay allowed; the verb's own form "maskeler" cannot
    /// be told from that noun, and "maskelesin" and "maskelese" pass. The
    /// forms of `tanı…` are spelled out as parts, so that "tanıştırıldığım",
    /// "tanım" and "tanımlı" pass; `tanıd` also catches "tanıdık". `sır` is
    /// a whole word and its other forms are starts, so that "sıra" and
    /// "sırada" pass; "güvence" alone passes, the phrases that make it a
    /// promise are parts. `gözetim` is left out: Turkish Help names "sınav
    /// gözetimi", the proctoring software the story is about, not anything
    /// Garim does, and its forms cannot be told apart, so none is caught.
    /// The look-ahead that would spare the pane name is not expressed: the
    /// plain part `gizli` also catches "Gizlilik ve Güvenlik", which Help
    /// does not name.
    const TR_FORBIDDEN: Forbidden = Forbidden {
        words: &["maskele", "sır"],
        starts: &["sırr", "sırlar", "sırlı"],
        parts: &[
            "anonim",
            "kimlik",
            "kimliğ",
            "gizle",
            "gizli",
            "sakla",
            "saklı",
            "tanıma",
            "tanır",
            "koru",
            "cerrahi",
            "tıbbi",
            "solunum",
            "ffp",
            "n95",
            "maskelem",
            "maskelen",
            "maskeled",
            "maskeley",
            "maskeliyor",
            "maskelet",
            "örtbas",
            "örtün",
            "peçe",
            "tesettür",
            "gözetle",
            "mahrem",
            "kamufla",
            "kılık",
            "casus",
            "muhafaz",
            "güvenceye al",
            "güvence altına al",
            "medikal",
            "özel hayat",
            "tanın",
            "tanıy",
            "tanıd",
        ],
        innocent: &[],
    };

    /// Indonesian's forbidden parts, the nasalised forms its prefixes make
    /// included. Of `awas` the forms `awasan` and `awasi` are parts; the bare
    /// stem stays out, because Indonesian Help names "pengawas ujian", the
    /// proctor of the story, not anything Garim does. The bare adjective
    /// "aman" and "Keamanan" pass; the verb forms `amankan` and `pengamanan`
    /// do not. Also caught: "KN95" (`n95`, on purpose), and `privasi` the
    /// pane name "Privasi & Keamanan", which Help does not name. `mata-mata`
    /// does not catch "mata mata" written with a space.
    const ID_FORBIDDEN: Forbidden = Forbidden {
        words: &[],
        starts: &[],
        parts: &[
            "anonim",
            "identitas",
            "sembunyi",
            "nyembunyi",
            "samar",
            "nyamar",
            "rahasia",
            "kenal",
            "ngenal",
            "lindung",
            "medis",
            "bedah",
            "respirator",
            "n95",
            "kamuflase",
            "kedok",
            "topeng",
            "cadar",
            "niqab",
            "burqa",
            "burka",
            "hijab",
            "jilbab",
            "kerudung",
            "penutup wajah",
            "awasan",
            "awasi",
            "pantau",
            "mantau",
            "intai",
            "privasi",
            "identifi",
            "selubung",
            "nyelubung",
            "ffp",
            "amankan",
            "pengamanan",
            "mata-mata",
        ],
        innocent: &[],
    };

    /// Russian's forbidden wording, carried from the translators' audited
    /// expression with its classes and alternations written out. The
    /// endings of `скро…`, `сокро…` and `укро…` are listed one by one, not
    /// a bare `скро`, so that "скромный" and "скролл" pass; `охран` is a
    /// start, so that "сохранить" passes; `безопасн`, `безопасен` and
    /// `обезопас` stand, not a bare `безопас`. The imperative `следи` is
    /// carried as four whole words (`следи`, `отследи`, `проследи`,
    /// `выследи`), since the guard has no "word ends with" kind: other
    /// prefixed imperatives are not caught. `следим` and `следиш` catch
    /// "мы не следим" and its forms, which the audit's expression missed.
    /// The pattern with a gap `личн… данн` (and `персональн… данн`) is a
    /// part per plural case form of the adjective before the noun's stem;
    /// a word between the two ("личные медицинские данные") is not caught.
    /// `прикрыти` is the undercover reading ("под прикрытием") the
    /// glossary refuses; "неприкрытым", "прикрыто" and "прикрытыми", the
    /// product's own cover verb, pass. `предохран` is a protective claim
    /// ("Garim предохраняет лицо"). The look-arounds that would spare the
    /// macOS pane name and the privacy statement's name are not
    /// expressed: `конфиденциальн` and `безопасн` stay plain parts, and
    /// Help names neither. Russian Help says "прокторинг…" for exam
    /// proctoring, so no surveillance stem is left out. Not here: the
    /// translation's style rules (the window-closing stem by message id).
    /// Also caught: "раскроет" (`скроет`), "раскрыть" and
    /// "раскрывающийся" (`скры`), "раскройте" (`скрой`), "узнать", to
    /// find out (`узна`), "идентификатор" (`идентиф`), "предохранитель"
    /// (`предохран`); none is in a Help text.
    const RU_FORBIDDEN: Forbidden = Forbidden {
        words: &["следи", "отследи", "проследи", "выследи"],
        starts: &["охран"],
        parts: &[
            "аноним",
            "идентиф",
            "личност",
            "личные данн",
            "личных данн",
            "личным данн",
            "личными данн",
            "скры",
            "прят",
            "маскир",
            "камуфл",
            "инкогнито",
            "распозна",
            "опозна",
            "узна",
            "защит",
            "респират",
            "медицин",
            "хирург",
            "ffp",
            "наблюд",
            "слеж",
            "надзор",
            "шпион",
            "конфиденциальн",
            "безопасн",
            "приватн",
            "скроет",
            "скроешь",
            "скроем",
            "скрою",
            "скрой",
            "сокроет",
            "сокроешь",
            "сокроем",
            "сокрою",
            "сокрой",
            "сокры",
            "пряч",
            "утаи",
            "укры",
            "укроет",
            "укроешь",
            "укроем",
            "укрою",
            "укрой",
            "невидим",
            "защищ",
            "оберег",
            "обезлич",
            "персональные данн",
            "персональных данн",
            "персональным данн",
            "персональными данн",
            "следит",
            "следил",
            "следя",
            "надзир",
            "монитори",
            "противогаз",
            "конфиденциален",
            "безопасен",
            "неприкосновенн",
            "обезопас",
            "тайн",
            "секрет",
            "прикрыти",
            "следим",
            "следиш",
            "предохран",
        ],
        innocent: &[],
    };

    /// Ukrainian's forbidden parts, carried from the translators' audited
    /// expression with its classes and alternations written out. The
    /// patterns with a gap `персональн… дан` and `особист… дан` are a part
    /// per plural case form of the adjective before the noun's stem; a
    /// word between the two is not caught. `убезпеч` and `безпек` stand,
    /// not the wider `безпеч`, which sits in "програмне забезпечення".
    /// `слідков` catches "відслідковує" and "відслідковувати", which the
    /// audit's expression missed. `прикритт` is the cover-story reading
    /// the glossary refuses; "прикритим", "прикриті" and "прикрите", the
    /// product's own cover verb, pass. The look-arounds that would spare
    /// the macOS pane name and the privacy statement's name are not
    /// expressed: `приватн`, `безпек` and `конфіденційн` stay plain parts,
    /// and Help names neither. Ukrainian Help says "прокторинг…" for exam
    /// proctoring, so no surveillance stem is left out. Not here: the
    /// translation's style rules (the window-closing stem by message id,
    /// `накла`, `переключ`, `замовчуванн`). Also caught: "стежка", a
    /// footpath (`стеж`), "ідентичний" (`ідентичн`), "наглядно" and
    /// "наглядний" (`нагляд`), "небезпека" and "небезпечний" (`безпек`,
    /// `безпечн`), "ідентифікатор" (`ідентиф`); none is in a Help text.
    const UK_FORBIDDEN: Forbidden = Forbidden {
        words: &[],
        starts: &[],
        parts: &[
            "анонім",
            "ідентиф",
            "ідентичн",
            "особистіст",
            "посвідчен",
            "хова",
            "розпізна",
            "впізна",
            "захис",
            "захищ",
            "респіратор",
            "медичн",
            "хірургічн",
            "спостереж",
            "стеж",
            "нагляд",
            "маскув",
            "камуфляж",
            "паранджа",
            "чадр",
            "вуал",
            "інкогніто",
            "таємн",
            "конфіденційн",
            "приватн",
            "безпечн",
            "хову",
            "утаї",
            "утаю",
            "невидим",
            "маскує",
            "маскую",
            "маскован",
            "оберіга",
            "оберег",
            "охорон",
            "убезпеч",
            "безпек",
            "знеособ",
            "персональні дан",
            "персональних дан",
            "персональним дан",
            "персональними дан",
            "особисті дан",
            "особистих дан",
            "особистим дан",
            "особистими дан",
            "упізна",
            "спостеріг",
            "слідку",
            "шпиг",
            "моніторинг",
            "моніторит",
            "протигаз",
            "недоторканн",
            "секрет",
            "прикритт",
            "слідков",
        ],
        innocent: &[],
    };

    /// Japanese's forbidden wording, by class. Japanese writes no space
    /// between words, so every entry is a part: a verb by its stem and the
    /// kana that follows it (`隠し`, `守っ`), so that 保守, 遵守 and 留守
    /// pass; a few Latin words a Japanese text may carry are listed too.
    const JA_FORBIDDEN: Forbidden = Forbidden {
        words: &[],
        starts: &[],
        parts: &[
            // anonymity
            "匿名",
            "秘匿",
            "アノニ",
            "anonym",
            "untraceable",
            // identity/recognition
            "身元",
            "身分",
            "正体",
            "アイデンティティ",
            "本人確認",
            "個人を特定",
            "身バレ",
            "顔バレ",
            "バレない",
            "認識",
            "顔認",
            "生体認証",
            "識別",
            "認知",
            "判別",
            "照合",
            "にんしき",
            "しきべつ",
            "identity",
            // hiding/invisibility
            "隠す",
            "隠し",
            "隠れ",
            "隠さ",
            "隠せ",
            "隠そ",
            "隠蔽",
            "隠ぺい",
            "隠匿",
            "遮蔽",
            "かくす",
            "かくし",
            "かくれ",
            "かくさ",
            "かくせ",
            "見えなくす",
            "見えなくし",
            "hide",
            "hidden",
            // disguise/veil
            "覆面",
            "変装",
            "偽装",
            "仮装",
            "カモフラ",
            "ベール",
            "ヴェール",
            "ブルカ",
            "マスキング",
            // protection/defence
            "保護",
            "防護",
            "防御",
            "防衛",
            "守る",
            "守り",
            "守っ",
            "守ら",
            "守れ",
            "守ろ",
            "見守",
            "護る",
            "護り",
            "護っ",
            "護ら",
            "護れ",
            "まもる",
            "まもり",
            "まもっ",
            "まもら",
            "まもれ",
            "まもろ",
            "プロテク",
            "ガード",
            "シールド",
            "protect",
            // protective/medical equipment
            "医療",
            "サージカル",
            "不織布",
            "衛生",
            "防塵",
            "防じん",
            "防毒",
            "ガスマスク",
            "レスピレーター",
            "n95",
            "ffp",
            // privacy/personal data
            "プライバシー",
            "プライベート",
            "個人情報",
            "privacy",
            "private",
            // safety/security
            "安全",
            "あんぜん",
            "セキュリティ",
            "セキュア",
            "防犯",
            "safe",
            "secur",
            // secrecy
            "秘密",
            "ひみつ",
            "機密",
            "守秘",
            "シークレット",
            "secret",
            // surveillance/tracking
            "監視",
            "見張",
            "追跡",
            "トラッキング",
            "モニタリング",
            "サーベイランス",
            "スパイ",
        ],
        innocent: &[],
    };

    /// French's forbidden wording. Whole words where a part would catch an
    /// allowed word: `cach…` (not "cachet"; its future and conditional by
    /// the start `cacher`), the verb `masquer` (the noun "masque" is
    /// allowed), `voil…` and `épi…` (not "épice"). The start `surveill`
    /// catches the verb, while "surveillance" is innocent: French Help
    /// names "surveillance d’examen", the proctoring software the story is
    /// about, not anything Garim does, and a compound such as
    /// "vidéosurveillance" passes with it. "Secrétaire", "abri" and
    /// "reconnecter" pass. The verb's "il masque" equals the allowed noun
    /// and is not caught, and "masquons", "masquerait" and "démasquer"
    /// pass: the verb is forbidden as listed whole words. The look-ahead
    /// that would spare the pane name is not expressed: the plain part
    /// `confidentialit` also catches "Confidentialité et sécurité", which
    /// Help does not name.
    const FR_FORBIDDEN: Forbidden = Forbidden {
        words: &[
            "cache",
            "caché",
            "cachée",
            "cachés",
            "cachées",
            "cachez",
            "cachent",
            "masquer",
            "masqué",
            "masquée",
            "masqués",
            "masquées",
            "masquant",
            "masquage",
            "masquez",
            "masquent",
            "masquera",
            "masquait",
            "voiler",
            "voilé",
            "voilée",
            "voilés",
            "voilées",
            "caches",
            "cachons",
            "cachant",
            "cachai",
            "cachais",
            "cachait",
            "cachaient",
            "cachette",
            "voile",
            "voilent",
            "voilant",
            "épier",
            "épie",
            "épié",
        ],
        starts: &["cacher", "surveill"],
        parts: &[
            "anonym",
            "identit",
            "identifi",
            "dissimul",
            "reconna",
            "protég",
            "proteg",
            "protèg",
            "protect",
            "chirurg",
            "ffp",
            "respirat",
            "vie privée",
            "camoufl",
            "déguis",
            "incognito",
            "confidentialit",
            "occult",
            "reconnu",
            "préserv",
            "sécuris",
            "à l’abri",
            "à l'abri",
            "médical",
            "sanitaire",
            "intimit",
            "secret",
            "secrèt",
            "discret",
            "discrèt",
            "espion",
        ],
        innocent: &["surveillance"],
    };

    /// Spanish's forbidden wording: `an[oó]nim` as its two spellings,
    /// `privad[oa]` as `privad`, and the forms of `espiar` as whole words,
    /// so that "especial" and "espera" pass; "espiaba" and "espiamos" pass
    /// too. "Monitor" passes beside `monitore`, `monitoriz`. "Asegurar"
    /// and "seguro" (make sure, sure) are not forbidden. Also caught:
    /// "secretaria", "secretario" (`secret`), "vigilia" (`vigil`).
    const ES_FORBIDDEN: Forbidden = Forbidden {
        words: &[
            "espiar", "espia", "espiá", "espió", "espian", "espiando", "espiado",
        ],
        starts: &[],
        parts: &[
            "anonim",
            "anónim",
            "identidad",
            "identific",
            "ocult",
            "escond",
            "reconoc",
            "mascarilla",
            "cubreboca",
            "tapaboca",
            "barbijo",
            "respirador",
            "ffp",
            "n95",
            "protec",
            "proteg",
            "enmascar",
            "disfraz",
            "camufl",
            "privacidad",
            "privad",
            "protej",
            "vigil",
            "identifiqu",
            "reconozc",
            "disimul",
            "encubr",
            "encubiert",
            "resguard",
            "salvaguard",
            "espionaje",
            "espía",
            "espíe",
            "monitore",
            "monitoriz",
            "quirúrg",
            "secret",
            "incógnit",
            "discret",
        ],
        innocent: &[],
    };

    /// Brazilian Portuguese's forbidden wording: `EPI` and the forms of
    /// `espiar` as whole words ("EPIs" and "espiões" pass), the starts
    /// `vigi` (not "vigente") and `mascar` (the verb; the noun "máscara"
    /// passes), and parts, the mask phrases with and without their accents.
    /// The look-arounds that would spare the pane name and the privacy
    /// statement's name are not expressed: the plain part `privacidade`
    /// stays. Also caught: "secretária", "secretário" (`secret`), "KN95"
    /// (`n95`, on purpose); "vigilância" gives two findings (`vigil`,
    /// `vigi`).
    const PT_BR_FORBIDDEN: Forbidden = Forbidden {
        words: &["epi", "espiar", "espia", "espiou", "espiado"],
        starts: &["vigi", "mascar"],
        parts: &[
            "anônim",
            "anonim",
            "identidade",
            "identific",
            "ocult",
            "escond",
            "disfarç",
            "camufl",
            "reconhec",
            "proteg",
            "proteç",
            "protet",
            "máscara de prote",
            "máscara cirúrg",
            "máscara facial",
            "máscara médic",
            "respirador",
            "pff",
            "n95",
            "vigil",
            "privacidade",
            "identifiqu",
            "disfarc",
            "reconheç",
            "encobr",
            "encobert",
            "dissimul",
            "resguard",
            "salvaguard",
            "espion",
            "espiã",
            "monitora",
            "hospitalar",
            "secret",
            "incógnit",
            "discret",
            "protej",
            "mascara de prote",
            "mascara cirurg",
            "mascara cirúrg",
            "máscara cirurg",
            "mascara facial",
            "mascara medic",
            "mascara médic",
            "máscara medic",
        ],
        innocent: &[],
    };

    /// Each forbidden word or part `texts` hold in `locale`, with its text.
    fn forbidden_problems(locale: Locale, texts: &[String]) -> Vec<String> {
        // English's whole words count in every language's Help as well: an
        // English word left in a translation is as much a claim.
        let english: &[&str] = match locale {
            Locale::En | Locale::Pseudo => &[],
            _ => forbidden(Locale::En).words,
        };
        problems_with(locale, &forbidden(locale), english, texts)
    }

    /// Each entry of `own`, and each of the `english` whole words, that
    /// `texts` hold, with its text. `own` is looked for in `locale`'s lower
    /// case ([`lowered`]), `english` in the standard one.
    fn problems_with(
        locale: Locale,
        own: &Forbidden,
        english: &[&str],
        texts: &[String],
    ) -> Vec<String> {
        let mut problems = Vec::new();
        for text in texts {
            let plain = text.to_lowercase();
            let cleaned = cleaned(&lowered(locale, text), own.innocent);
            let is_split = |c: char| !c.is_alphanumeric();
            let plain_words: Vec<&str> = plain.split(is_split).collect();
            let words: Vec<&str> = cleaned.split(is_split).collect();
            let found = own.words.iter().filter(|w| words.contains(w));
            let begins = |start: &&&str| words.iter().any(|word| word.starts_with(**start));
            let found = found.chain(own.starts.iter().filter(begins));
            // Innocent words are not taken out for English's words: an
            // English claim is one whatever the language's own words are.
            let found = found.chain(english.iter().filter(|w| plain_words.contains(w)));
            let found = found.chain(own.parts.iter().filter(|p| cleaned.contains(**p)));
            problems.extend(found.map(|hit| format!("{hit}: {text}")));
        }
        problems
    }

    /// `folded` with every run of whitespace (the no-break spaces included)
    /// read as one ASCII space, so that a part with a space matches however
    /// the text spaces it, and every word (a run of alphanumeric characters)
    /// that contains an `innocent` entry replaced by U+0000. That marker is
    /// in no entry and is no word character, so no part matches across the
    /// removed word and its neighbours are not joined; the whitespace is
    /// collapsed first for the same reason.
    fn cleaned(folded: &str, innocent: &[&str]) -> String {
        let mut spaced = String::with_capacity(folded.len());
        for c in folded.chars() {
            if !c.is_whitespace() {
                spaced.push(c);
            } else if !spaced.ends_with(' ') {
                spaced.push(' ');
            }
        }
        let mut out = String::with_capacity(spaced.len());
        let mut rest = spaced.as_str();
        while let Some(first) = rest.chars().next() {
            let in_word = first.is_alphanumeric();
            let end = rest
                .find(|c: char| c.is_alphanumeric() != in_word)
                .unwrap_or(rest.len());
            let (piece, tail) = rest.split_at(end);
            if in_word && innocent.iter().any(|entry| piece.contains(entry)) {
                out.push('\u{0}');
            } else {
                out.push_str(piece);
            }
            rest = tail;
        }
        out
    }

    /// `text` in lower case as `locale` writes it. Turkish has two pairs of
    /// the letter I (İ/i and I/ı), which the standard lower-casing does not
    /// know.
    fn lowered(locale: Locale, text: &str) -> String {
        match locale {
            Locale::Tr => text.replace('İ', "i").replace('I', "ı").to_lowercase(),
            Locale::En
            | Locale::Ko
            | Locale::De
            | Locale::Fr
            | Locale::Es
            | Locale::PtBr
            | Locale::Pl
            | Locale::Id
            | Locale::Ru
            | Locale::Uk
            | Locale::Ja
            | Locale::Pseudo => text.to_lowercase(),
        }
    }

    /// Every message of `locale`'s `help.ftl` as each system's window
    /// formats it.
    fn help_texts(locale: Locale) -> Vec<String> {
        let ids = ids_in(file_of(locale, "help"));
        SYSTEMS
            .iter()
            .flat_map(|system| {
                let strings = Strings::for_system(locale, *system);
                ids.iter()
                    .map(move |id| strings.label(id))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Wording rule (`privacy-invariants.md`): Garim "covers" faces and
    /// never claims anonymity, protection or privacy. Help, in every
    /// language, holds none of that language's forbidden wording nor any of
    /// English's forbidden whole words, read in the messages' formatted
    /// values.
    #[test]
    fn help_has_no_forbidden_wording() {
        let mut problems = Vec::new();
        for locale in Locale::SHIPPED {
            let found = forbidden_problems(locale, &help_texts(locale));
            problems.extend(found.into_iter().map(|p| format!("{locale:?} {p}")));
        }
        assert!(problems.is_empty(), "{problems:#?}");
    }

    /// The wording check fails a forbidden English word, a Korean part,
    /// and German's stems and whole words, and passes the plain sentences.
    #[test]
    fn the_wording_check_fails_each_languages_forbidden_words() {
        let texts = |list: &[&str]| {
            list.iter()
                .map(|text| (*text).to_owned())
                .collect::<Vec<_>>()
        };
        let english = texts(&["Garim keeps your face safe."]);
        assert_eq!(forbidden_problems(Locale::En, &english).len(), 1);
        let english = texts(&["Garim covers your face."]);
        assert!(forbidden_problems(Locale::En, &english).is_empty());
        let korean = texts(&["가림이 얼굴을 보호해요."]);
        assert_eq!(forbidden_problems(Locale::Ko, &korean).len(), 1);
        // English's words are forbidden in every language's Help too.
        let korean = texts(&["가림이 얼굴을 protect 해요."]);
        assert_eq!(forbidden_problems(Locale::Ko, &korean).len(), 1);
        let german = texts(&["Garim schützt Ihr Gesicht."]);
        assert_eq!(forbidden_problems(Locale::De, &german).len(), 1);
        let german = texts(&["Garim hält Ihr Gesicht sicher."]);
        assert_eq!(forbidden_problems(Locale::De, &german).len(), 1);
        let german = texts(&["Garim deckt Ihr Gesicht ab."]);
        assert!(forbidden_problems(Locale::De, &german).is_empty());
        let french = texts(&["Garim peut masquer le visage."]);
        assert_eq!(forbidden_problems(Locale::Fr, &french).len(), 1);
        let french = texts(&["Garim pose le masque sur le visage."]);
        assert!(forbidden_problems(Locale::Fr, &french).is_empty());
        let spanish = texts(&["Garim oculta su cara."]);
        assert_eq!(forbidden_problems(Locale::Es, &spanish).len(), 1);
        let spanish = texts(&["Garim cubre su cara con la máscara."]);
        assert!(forbidden_problems(Locale::Es, &spanish).is_empty());
        let portuguese = texts(&["Garim esconde seu rosto."]);
        assert_eq!(forbidden_problems(Locale::PtBr, &portuguese).len(), 1);
        let portuguese = texts(&["A máscara não é um EPI."]);
        assert_eq!(forbidden_problems(Locale::PtBr, &portuguese).len(), 1);
        let portuguese = texts(&["Garim cobre seu rosto com a máscara."]);
        assert!(forbidden_problems(Locale::PtBr, &portuguese).is_empty());
        let polish = texts(&["Garim ukrywa twarz."]);
        assert_eq!(forbidden_problems(Locale::Pl, &polish).len(), 1);
        let polish = texts(&["Garim zakrywa twarz maską."]);
        assert!(forbidden_problems(Locale::Pl, &polish).is_empty());
        let turkish = texts(&["Garim yüzünüzü gizler."]);
        assert_eq!(forbidden_problems(Locale::Tr, &turkish).len(), 1);
        let turkish = texts(&["Garim yüzünüze maske yerleştirir."]);
        assert!(forbidden_problems(Locale::Tr, &turkish).is_empty());
        let indonesian = texts(&["Garim menyembunyikan wajah."]);
        assert!(!forbidden_problems(Locale::Id, &indonesian).is_empty());
        let indonesian = texts(&["Garim menutupi wajah dengan masker."]);
        assert!(forbidden_problems(Locale::Id, &indonesian).is_empty());
        for (locale, sentence) in CYRILLIC_FORBIDDEN_SENTENCES {
            let found = forbidden_problems(*locale, &texts(&[sentence]));
            assert_eq!(found.len(), 1, "{locale:?} {sentence}: {found:?}");
        }
        let russian = texts(&["Garim прикрывает лицо маской."]);
        assert!(forbidden_problems(Locale::Ru, &russian).is_empty());
        let ukrainian = texts(&["Garim прикриває обличчя маскою."]);
        assert!(forbidden_problems(Locale::Uk, &ukrainian).is_empty());
        let japanese = texts(&["Garimは顔を隠します。"]);
        assert_eq!(forbidden_problems(Locale::Ja, &japanese).len(), 1);
        let japanese = texts(&["Garimは顔をマスクで覆います。"]);
        assert!(forbidden_problems(Locale::Ja, &japanese).is_empty());
    }

    /// Russian and Ukrainian sentences that each make one claim the guard
    /// must catch once: the everyday forms of hiding and protecting, and
    /// each language's first glossary row.
    const CYRILLIC_FORBIDDEN_SENTENCES: &[(Locale, &str)] = &[
        (Locale::Ru, "Garim защищает лицо."),
        (Locale::Ru, "Garim прячет лицо."),
        (Locale::Ru, "Garim скроет лицо."),
        (Locale::Ru, "Garim скрывает лицо."),
        (Locale::Ru, "Скройте лицо с Garim."),
        (Locale::Ru, "Garim обезличивает изображение."),
        (Locale::Ru, "Garim оберегает лицо."),
        (Locale::Ru, "Garim обезопасит вас."),
        (Locale::Ru, "Garim держит лицо в тайне."),
        (Locale::Uk, "Garim приховує обличчя."),
        (Locale::Uk, "Garim ховає обличчя."),
        (Locale::Uk, "Garim захищає обличчя."),
        (Locale::Uk, "Garim маскує обличчя."),
        (Locale::Uk, "Garim знеособлює зображення."),
        (Locale::Uk, "Garim оберігає обличчя."),
        (Locale::Uk, "Garim убезпечує вас."),
    ];

    /// The Turkish guard reads Turkish's own stems in Turkish lower case,
    /// where `I` is `ı` and `İ` is `i`, so an upper-case forbidden word is
    /// caught; English's words are read in the standard lower case, so an
    /// English word in capitals is caught too. The plural noun "maskeler"
    /// passes; the verb `maskele…` (its causative included) does not. Each
    /// case names the stems the guard must report, and only those.
    #[test]
    fn the_turkish_guard_folds_its_two_letters_i() {
        let cases: [(&str, &[&str]); 10] = [
            ("KILIK değiştirmek", &["kılık"]),
            ("SAKLI", &["saklı"]),
            ("Gİzle", &["gizle"]),
            ("TANIMA", &["tanıma"]),
            ("Garim PRIVATE değil.", &["private"]),
            ("Garim yüzünüzü maskeleyerek örter.", &["maskeley"]),
            ("Yüzü maskeletmek", &["maskelet"]),
            ("Yüz örtülüyor", &[]),
            ("maskeler", &[]),
            ("Maskeler ve maskelerin rengi", &[]),
        ];
        let mut wrong = Vec::new();
        for (text, expected) in cases {
            let problems = forbidden_problems(Locale::Tr, &[text.to_owned()]);
            let found: Vec<&str> = problems
                .iter()
                .filter_map(|problem| problem.split_once(": "))
                .map(|(hit, _)| hit)
                .collect();
            if found != expected {
                wrong.push(format!("{text}: found {found:?}, expected {expected:?}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The entries each `text` gives under `own` and `english`, in order.
    fn hits_with(own: &Forbidden, english: &[&str], text: &str) -> Vec<String> {
        problems_with(Locale::Fr, own, english, &[text.to_owned()])
            .iter()
            .filter_map(|problem| problem.split_once(": "))
            .map(|(hit, _)| hit.to_owned())
            .collect()
    }

    /// On made-up lists: a start catches a word that begins with it and not
    /// one that only contains it; an innocent word passes while the same
    /// part in another word is caught, and its removal joins no neighbours;
    /// a part with a space is found across any run of whitespace, a
    /// hyphenated part as written; English's words are looked for in the
    /// text as it is, innocent words included.
    #[test]
    fn the_guard_knows_a_words_start_and_an_innocent_word() {
        const MADE_UP: Forbidden = Forbidden {
            words: &[],
            starts: &["cacher"],
            parts: &["surveill", "vie privée", "mata-mata"],
            innocent: &["surveillance"],
        };
        let cases: [(&str, &[&str], &[&str]); 10] = [
            ("Elle cacherait tout", &[], &["cacher"]),
            ("Il faut recacher", &[], &[]),
            ("surveillance", &[], &[]),
            ("la surveillance et surveiller", &[], &["surveill"]),
            ("vie surveillance privée", &[], &[]),
            ("vie  privée", &[], &["vie privée"]),
            ("vie\u{a0}privée", &[], &["vie privée"]),
            ("vie\u{202f}privée", &[], &["vie privée"]),
            ("memata-matai", &[], &["mata-mata"]),
            ("Surveillance", &["surveillance"], &["surveillance"]),
        ];
        let mut wrong = Vec::new();
        for (text, english, expected) in cases {
            let found = hits_with(&MADE_UP, english, text);
            if found != expected {
                wrong.push(format!("{text:?}: found {found:?}, expected {expected:?}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    // The forms of the translators' audit of the forbidden stems: per
    // language, texts the guard must catch and texts it must let pass. Each
    // text is one form or one phrase.

    const DE_MUST_CATCH: &[&str] = &[
        "verbergen",
        "verbirgt",
        "verbarg",
        "verborgen",
        "verstecken",
        "versteckt",
        "Versteck",
        "verhüllen",
        "verschleiern",
        "tarnen",
        "getarnt",
        "Tarnung",
        "unkenntlich",
        "schützen",
        "schützt",
        "geschützt",
        "Schutz",
        "beschützen",
        "Mundschutz",
        "Sichtschutz",
        "sichern",
        "absichern",
        "Absicherung",
        "bewahren",
        "abschirmen",
        "abgeschirmt",
        "Sicherheit",
        "anonym",
        "Anonymität",
        "anonymisieren",
        "Anonymisierung",
        "unkenntlich machen",
        "Identität",
        "identifizieren",
        "Identifizierung",
        "Identifikation",
        "erkennen",
        "erkennt",
        "erkannt",
        "erkennbar",
        "Erkennung",
        "wiedererkennen",
        "überwachen",
        "Überwachung",
        "ausspionieren",
        "Spion",
        "ausspähen",
        "FFP2",
        "OP-Maske",
        "chirurgische",
        "medizinische",
        "Atemschutzmaske",
        "Datenschutz",
        "Privatsphäre",
        "geheim",
        "Geheimnis",
        "heimlich",
        "unsichtbar",
        "maskieren",
        "maskiert",
        "Maskierung",
        "vermummt",
    ];
    const DE_MUST_PASS: &[&str] = &["Bildschirm", "aufbewahren", "Maske"];

    const FR_MUST_CATCH: &[&str] = &[
        "cacher",
        "cache",
        "caches",
        "cachent",
        "cachons",
        "cachez",
        "caché",
        "cachait",
        "cachera",
        "cachant",
        "occulter",
        "voiler",
        "voilent",
        "voilant",
        "reconnaître",
        "reconnaît",
        "reconnaissent",
        "reconnu",
        "reconnue",
        "reconnus",
        "reconnut",
        "reconnaissance",
        "protéger",
        "protège",
        "protégé",
        "protection",
        "préserver",
        "sécuriser",
        "sécurisé",
        "à l’abri",
        "à l'abri",
        "surveiller",
        "espionner",
        "espion",
        "épier",
        "chirurgical",
        "FFP2",
        "respirateur",
        "médical",
        "sanitaire",
        "vie privée",
        "confidentialité",
        "intimité",
        "secret",
        "secrète",
        "secrètement",
        "discret",
        "discrète",
        "incognito",
        "masquer",
        "masqué",
        "masquée",
        "masquant",
        "masquent",
        "masquage",
        "déguiser",
        "anonymiser",
        "anonymisation",
        "identité",
        "identifier",
        "identifiable",
    ];
    const FR_MUST_PASS: &[&str] = &[
        "cachet",
        "épice",
        "secrétaire",
        "abri",
        "reconnecter",
        "surveillance",
        "surveillances",
        "masque",
        "masques",
    ];

    const ES_MUST_CATCH: &[&str] = &[
        "ocultar",
        "esconder",
        "disimular",
        "encubrir",
        "encubierto",
        "proteger",
        "protege",
        "proteja",
        "protejo",
        "protejan",
        "protección",
        "resguardar",
        "salvaguardar",
        "identidad",
        "identificar",
        "identifique",
        "reconocer",
        "reconoce",
        "reconocido",
        "reconozca",
        "reconozco",
        "reconozcan",
        "reconocimiento",
        "vigilar",
        "vigila",
        "vigile",
        "vigilen",
        "vigilo",
        "vigilancia",
        "espiar",
        "espía",
        "espió",
        "espionaje",
        "monitorear",
        "monitorizar",
        "mascarilla quirúrgica",
        "respirador",
        "FFP2",
        "N95",
        "secreto",
        "secreta",
        "incógnito",
        "discreto",
        "anonimizar",
        "anonimización",
        "enmascarar",
        "enmascarado",
        "disfrazar",
    ];
    const ES_MUST_PASS: &[&str] = &["especial", "espera", "monitor", "máscara", "máscaras"];

    const PT_BR_MUST_CATCH: &[&str] = &[
        "KN95",
        "ocultar",
        "esconder",
        "encobrir",
        "encoberto",
        "dissimular",
        "proteger",
        "proteja",
        "protejo",
        "protejam",
        "proteção",
        "protetor",
        "resguardar",
        "salvaguardar",
        "identidade",
        "identificar",
        "identifique",
        "reconhecer",
        "reconhecido",
        "reconheça",
        "reconheço",
        "reconheçam",
        "reconhecimento",
        "vigiar",
        "vigia",
        "vigiado",
        "vigie",
        "vigilância",
        "espionar",
        "espião",
        "espiar",
        "monitorar",
        "monitoramento",
        "máscara cirúrgica",
        "máscara médica",
        "máscara de proteção",
        "respirador",
        "PFF2",
        "N95",
        "EPI",
        "hospitalar",
        "secreto",
        "secreta",
        "incógnito",
        "discreto",
        "mascarar",
        "mascara",
        "mascarado",
        "mascaramento",
        "disfarçar",
        "anonimizar",
        "anonimização",
    ];
    const PT_BR_MUST_PASS: &[&str] = &["vigente", "monitor", "máscara", "máscaras"];

    const PL_MUST_CATCH: &[&str] = &[
        "ukrywać",
        "ukryć",
        "ukrył",
        "ukryła",
        "ukryli",
        "ukrycie",
        "chować",
        "chowa",
        "schować",
        "schowany",
        "skryć",
        "skryty",
        "zasłonić",
        "zasłania",
        "chronić",
        "chroni",
        "chronią",
        "chroniony",
        "chroń",
        "uchronić",
        "ochrona",
        "zabezpieczać",
        "osłona",
        "osłaniać",
        "strzec",
        "strzeże",
        "inwigilacja",
        "nadzór",
        "monitorować",
        "monitoruje",
        "monitoring",
        "szpieg",
        "szpiegować",
        "maseczka chirurgiczna",
        "FFP2",
        "respirator",
        "medyczna",
        "tajny",
        "tajna",
        "tajemnica",
        "sekret",
        "sekretny",
        "incognito",
        "maskować",
        "maskuje",
        "zamaskować",
        "zamaskowany",
        "maskowanie",
        "anonimizować",
        "tożsamość",
        "identyfikować",
        "rozpoznawać",
        "rozpoznaje",
        "rozpoznał",
        "rozpoznanie",
    ];
    const PL_MUST_PASS: &[&str] = &[
        "zachowuje",
        "przechowuje",
        "schowek",
        "skrypt",
        "synchronizacja",
        "ostrzeżenie",
        "przestrzeń",
        "monitor",
        "nadzorowania",
        "maska",
        "maski",
        "maskę",
        "maską",
    ];

    const TR_MUST_CATCH: &[&str] = &[
        "gözetlemek",
        "tanımak",
        "tanır",
        "tanırsa",
        "tanıdı",
        "tanınır",
        "tanınmış",
        "tanınan",
        "tanıyor",
        "tanıyan",
        "tanıyacak",
        "tanıyabilir",
        "tanıma",
        "TANIMA",
        "Tanıma",
        "korumak",
        "koruma",
        "korur",
        "korunur",
        "muhafaza etmek",
        "güvenceye almak",
        "güvence altına almak",
        "cerrahi",
        "tıbbi",
        "solunum",
        "FFP2",
        "N95",
        "medikal",
        "gizlilik",
        "mahremiyet",
        "özel hayat",
        "gizli",
        "sır",
        "sırrı",
        "sırlar",
        "maskelemek",
        "maskeledi",
        "maskelenmiş",
        "anonimleştirmek",
        "kimliksizleştirmek",
        "kimlik",
        "KİMLİK",
        "gizle",
        "GİZLE",
        "saklamak",
    ];
    const TR_MUST_PASS: &[&str] = &[
        "tanıştırıldığım",
        "tanım",
        "tanımlı",
        "sıra",
        "sırada",
        "güvence",
        "maskeli",
        "maskesiz",
        "maske",
        "maskeler",
        "maskelerin",
        "gözetim",
        "gözetimi",
    ];

    const ID_MUST_CATCH: &[&str] = &[
        "identitas",
        "identifikasi",
        "mengidentifikasi",
        "teridentifikasi",
        "sembunyi",
        "menyembunyikan",
        "tersembunyi",
        "samar",
        "menyamarkan",
        "penyamaran",
        "selubung",
        "menyelubungi",
        "melindungi",
        "perlindungan",
        "terlindung",
        "mengamankan",
        "diamankan",
        "pengamanan",
        "mengawasi",
        "pengawasan",
        "memantau",
        "pemantauan",
        "mengintai",
        "mata-mata",
        "memata-matai",
        "medis",
        "bedah",
        "respirator",
        "N95",
        "KN95",
        "FFP2",
        "mengenali",
        "dikenali",
        "pengenalan",
        "rahasia",
        "menyamar",
        "samaran",
        "bertopeng",
        "menganonimkan",
        "anonimisasi",
    ];
    const ID_MUST_PASS: &[&str] = &[
        "halaman",
        "Keamanan",
        "aman",
        "bermasker",
        "masker",
        "pengawas",
    ];

    const RU_MUST_CATCH: &[&str] = &[
        "скрой",
        "скройте",
        "скрыть",
        "скрывать",
        "скрывает",
        "скрыл",
        "скрытый",
        "скрытие",
        "скроет",
        "скрою",
        "скроют",
        "скроешь",
        "сокрытие",
        "сокрыть",
        "сокроет",
        "прятать",
        "прячет",
        "прячут",
        "прячь",
        "спрятать",
        "спрячет",
        "спрятанный",
        "утаить",
        "укрыть",
        "укроет",
        "невидимый",
        "маскировка",
        "камуфляж",
        "инкогнито",
        "защита",
        "защитить",
        "защитит",
        "защищает",
        "защищать",
        "защищён",
        "защищенный",
        "защищая",
        "защитный",
        "охрана",
        "охранять",
        "оберегает",
        "анонимный",
        "анонимность",
        "анонимизация",
        "обезличить",
        "обезличивание",
        "идентификация",
        "идентифицирует",
        "личность",
        "личные данные",
        "персональные данные",
        "опознать",
        "опознаёт",
        "установить личность",
        "распознавать",
        "распознать",
        "распознаёт",
        "распознает",
        "распознавание",
        "распознан",
        "узнать",
        "узнаёт",
        "узнаваемый",
        "наблюдение",
        "наблюдает",
        "слежка",
        "следить",
        "следит",
        "следят",
        "следи",
        "следите",
        "следил",
        "следящий",
        "слежу",
        "отслеживать",
        "отследить",
        "надзор",
        "надзирать",
        "шпион",
        "мониторинг",
        "мониторить",
        "респиратор",
        "медицинская",
        "хирургическая",
        "ffp2",
        "противогаз",
        "защитная маска",
        "конфиденциальность",
        "конфиденциален",
        "приватность",
        "безопасность",
        "безопасен",
        "безопасна",
        "неприкосновенность",
        "обезопасить",
        "обезопасит",
        "тайна",
        "тайный",
        "втайне",
        "секрет",
        "секретный",
        "маскирует",
        "маскировать",
        "замаскированный",
        "обезличивает",
        "тайне",
        "прячьте",
        "прячущий",
        "спрячу",
        "спрячь",
        "утаивает",
        "утаит",
        "укрывает",
        "укрытый",
        "защищен",
        "защищённый",
        "защищу",
        "охраняет",
        "надзирает",
        "мониторит",
        "отследи",
        "проследи",
        "следим",
        "следишь",
        "отследим",
        "проследим",
        "предохраняет",
    ];
    const RU_MUST_PASS: &[&str] = &[
        "маска",
        "маски",
        "маску",
        "маской",
        "маске",
        "Сохранить",
        "следующий",
        "наследие",
        "последний",
        "исследование",
        "скромный",
        "скролл",
        "откроет",
        "закроет",
        "прикроет",
        "монитор",
        "мониторы",
        "признаёт",
        "контролировать",
        "прокторинг",
        "прокторинга",
        "прокторингу",
        "неприкрытым",
        "прикрыто",
        "прикрытыми",
    ];

    const UK_MUST_CATCH: &[&str] = &[
        "ховати",
        "ховає",
        "ховай",
        "сховати",
        "сховає",
        "схований",
        "приховати",
        "приховує",
        "приховують",
        "приховувати",
        "приховування",
        "прихований",
        "приховуючи",
        "переховувати",
        "заховати",
        "утаїти",
        "утаює",
        "невидимий",
        "маскувати",
        "маскує",
        "маскую",
        "маскують",
        "маскуючи",
        "маскування",
        "замаскувати",
        "замаскований",
        "маскований",
        "камуфляж",
        "інкогніто",
        "захист",
        "захистити",
        "захищає",
        "захищати",
        "захищений",
        "захисний",
        "оберігає",
        "оберігати",
        "оберегти",
        "охорона",
        "охороняти",
        "охороняє",
        "убезпечити",
        "убезпечує",
        "безпека",
        "безпеки",
        "безпеку",
        "анонімний",
        "анонімність",
        "знеособити",
        "знеособлення",
        "ідентифікація",
        "ідентифікувати",
        "особистість",
        "посвідчення особи",
        "особисті дані",
        "персональні дані",
        "розпізнавати",
        "розпізнає",
        "розпізнавання",
        "розпізнаю",
        "впізнати",
        "впізнає",
        "упізнати",
        "упізнає",
        "упізнаваний",
        "спостереження",
        "спостерігати",
        "спостерігає",
        "спостерігаючи",
        "стежити",
        "стеження",
        "відстежувати",
        "слідкувати",
        "слідкує",
        "слідкування",
        "нагляд",
        "наглядати",
        "шпигун",
        "шпигувати",
        "моніторинг",
        "моніторити",
        "респіратор",
        "медична",
        "хірургічна",
        "протигаз",
        "захисна маска",
        "приватність",
        "конфіденційність",
        "безпечний",
        "недоторканність",
        "секрет",
        "секретний",
        "таємниця",
        "таємно",
        "знеособлює",
        "невидимим",
        "спостерігають",
        "моніторить",
        "відслідковує",
        "відслідковувати",
    ];
    const UK_MUST_PASS: &[&str] = &[
        "маска",
        "маски",
        "маску",
        "маскою",
        "масці",
        "масок",
        "маскам",
        "забезпечення",
        "програмне",
        "зберегти",
        "зберігати",
        "моніторі",
        "монітори",
        "слідом",
        "прокторинг",
        "прокторинга",
        "прокторингу",
        "прикритим",
        "прикриті",
        "прикрите",
    ];

    const JA_MUST_CATCH: &[&str] = &[
        "Garimを使えば匿名で会議に参加できます。",
        "顔を匿名化します。",
        "あなたの顔を秘匿します。",
        "アノニマスな参加者として映ります。",
        "Garimはanonymousモードを備えています。",
        "Garimを使うとuntraceableになります。",
        "身元が分からなくなります。",
        "身分を明かさずに参加できます。",
        "正体を知られずに会議に出られます。",
        "あなたのアイデンティティを守ります。",
        "本人確認を防ぎます。",
        "映像から個人を特定されません。",
        "身バレを防ぎます。",
        "顔バレ防止に最適です。",
        "誰にもバレない映像を送ります。",
        "顔を認識されません。",
        "顔認識をブロックします。",
        "顔認証を通らなくなります。",
        "生体認証から顔を外します。",
        "顔が識別されることはありません。",
        "誰なのか認知されません。",
        "顔を判別できなくします。",
        "顔の照合を妨げます。",
        "かおをにんしきさせません。",
        "しきべつされません。",
        "あなたのidentityを覆います。",
        "顔を隠す",
        "Garimは顔を隠します。",
        "顔を隠して会議に出られます。",
        "顔が隠れます。",
        "顔は隠されています。",
        "顔を隠せます。",
        "顔を隠そう。",
        "顔の隠蔽",
        "顔を隠ぺいします。",
        "映像を隠匿します。",
        "顔を遮蔽します。",
        "かおをかくす",
        "かおをかくします。",
        "かおがかくれる",
        "かおをかくさない",
        "かおをかくせる",
        "顔を見えなくする",
        "顔を見えなくします。",
        "Garimで顔をhideできます。",
        "顔はhiddenのままです。",
        "覆面をかぶったように映ります。",
        "顔を変装させます。",
        "顔を偽装します。",
        "仮装のように顔を覆います。",
        "顔をカモフラージュします。",
        "顔にベールをかけます。",
        "ヴェールで覆います。",
        "ブルカのように覆います。",
        "顔のマスキング",
        "Garimは顔を保護します。",
        "顔を防護します。",
        "顔への視線を防御します。",
        "プライバシーを防衛します。",
        "あなたの顔を守る",
        "あなたの顔を守ります。",
        "顔を守ってくれます。",
        "顔が守られます。",
        "顔を守れます。",
        "顔を守ろう。",
        "あなたを見守ります。",
        "顔を護る",
        "顔を護ります。",
        "顔を護っています。",
        "顔は護られます。",
        "顔を護れます。",
        "かおをまもる",
        "かおをまもります。",
        "かおをまもってくれる",
        "かおがまもられる",
        "かおをまもれる",
        "かおをまもろう",
        "顔をプロテクトします。",
        "顔のプロテクション",
        "顔をガードします。",
        "顔のシールドになります。",
        "Garimはあなたの顔をprotectします。",
        "PROTECTION",
        "医療用マスクのように覆います。",
        "サージカルマスク",
        "不織布マスクを描きます。",
        "衛生マスク",
        "防塵マスク",
        "防じんマスク",
        "防毒マスク",
        "ガスマスクを描きます。",
        "レスピレーター",
        "N95マスク",
        "KN95マスク",
        "FFP2マスク",
        "プライバシーを守ります。",
        "プライバシー保護",
        "プライベートな映像",
        "個人情報を守ります。",
        "Garimはprivacyを守ります。",
        "Privacyモード",
        "privateな映像のままです。",
        "安全に会議に参加できます。",
        "安全です。",
        "あんぜんです。",
        "セキュリティを高めます。",
        "セキュアな映像",
        "防犯カメラのように見張ります。",
        "safeな映像",
        "SAFETY",
        "secureな会議",
        "securityが向上します。",
        "顔を秘密にします。",
        "ひみつのかお",
        "機密を守ります。",
        "守秘義務",
        "シークレットモード",
        "顔をsecretにします。",
        "監視カメラから顔を守ります。",
        "誰かに見張られていても安心です。",
        "顔を追跡されません。",
        "顔のトラッキングを防ぎます。",
        "モニタリングを防ぎます。",
        "サーベイランス",
        "スパイから守ります。",
    ];

    const JA_MUST_PASS: &[&str] = &[
        "顔を覆っています",
        "顔を覆います。",
        "顔が覆われていません",
        "マスク",
        "顔のエフェクト",
        "マスクを描きます。",
        "マスクの色",
        "モザイク",
        "絵文字",
        "ぼかし",
        "映像全体をぼかす",
        "顔を検出します。",
        "顔が見つかりません",
        "試験監督",
        "試験や試験監督用のソフトウェア",
        "遵守",
        "保守",
        "留守",
        "守備",
        "介護",
        "看護",
        "弁護士",
        "認証局",
        "署名を認証します。",
        "保存",
        "確認",
        "設定",
        "安定",
        "安定して見つけるまで",
        "安心",
        "見える",
        "見えない",
        "灰色の映像しか見えない",
        "顔を見せる",
        "あえて顔を見せたいとき",
        "防止",
        "衛星",
        "カメラ",
        "プレビュー",
        "モニター",
        "モニターに表示",
        "セーフモード",
        "バレーボール",
        "隠岐",
        "比較して",
        "近くに",
        "ちかく",
        "ひかく",
        "かくにん",
        "特定の",
        "仮想カメラ",
        "Garim Camera",
        "macOS 15以降",
        "Mac",
        "Program Files",
        "Safari",
        "Windows",
        "システム設定",
        "システムトレイ",
        "日本語",
    ];

    /// The texts among `texts` that `locale`'s own lists catch nothing in
    /// (English's words left out, so that only the language's entries count).
    fn uncaught<'a>(locale: Locale, texts: &[&'a str]) -> Vec<&'a str> {
        let own = forbidden(locale);
        texts
            .iter()
            .copied()
            .filter(|text| problems_with(locale, &own, &[], &[(*text).to_owned()]).is_empty())
            .collect()
    }

    /// Every audited form of the ten translated languages is caught by
    /// that language's own lists, and none of the audit's innocent words is.
    /// Every failing text of every language is collected before it fails.
    #[test]
    fn the_audited_forms_are_caught_and_the_innocent_words_pass() {
        let languages: [(Locale, &[&str], &[&str]); 10] = [
            (Locale::De, DE_MUST_CATCH, DE_MUST_PASS),
            (Locale::Fr, FR_MUST_CATCH, FR_MUST_PASS),
            (Locale::Es, ES_MUST_CATCH, ES_MUST_PASS),
            (Locale::PtBr, PT_BR_MUST_CATCH, PT_BR_MUST_PASS),
            (Locale::Pl, PL_MUST_CATCH, PL_MUST_PASS),
            (Locale::Tr, TR_MUST_CATCH, TR_MUST_PASS),
            (Locale::Id, ID_MUST_CATCH, ID_MUST_PASS),
            (Locale::Ru, RU_MUST_CATCH, RU_MUST_PASS),
            (Locale::Uk, UK_MUST_CATCH, UK_MUST_PASS),
            (Locale::Ja, JA_MUST_CATCH, JA_MUST_PASS),
        ];
        let mut wrong = Vec::new();
        for (locale, must_catch, must_pass) in languages {
            let missed = uncaught(locale, must_catch);
            if !missed.is_empty() {
                wrong.push(format!("{locale:?} missed {}: {missed:?}", missed.len()));
            }
            let own = forbidden(locale);
            let texts: Vec<String> = must_pass.iter().map(|t| (*t).to_owned()).collect();
            let caught = problems_with(locale, &own, &[], &texts);
            if !caught.is_empty() {
                wrong.push(format!("{locale:?} caught {}: {caught:?}", caught.len()));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    // The seven translated languages' lists before the audit's forms were
    // taken in, words and parts together: each entry is only used as a
    // text. A deliberate narrowing of a list edits its copy here and says
    // why.

    const DE_BEFORE: &[&str] = &[
        "sicher",
        "sichere",
        "sicheren",
        "sicherer",
        "sicheres",
        "anonym",
        "schutz",
        "schütz",
        "privatsphäre",
        "identität",
        "versteck",
        "verberg",
        "geheim",
        "sicherheit",
        "identit",
        "schutzmaske",
        "atemschutz",
        "mund-nasen",
        "ffp",
        "gesichtserkennung",
        "erkenn",
        "unkenntlich",
        "verschleier",
        "tarn",
        "verhüll",
        "maskier",
        "privat",
        "überwach",
    ];

    const FR_BEFORE: &[&str] = &[
        "cache",
        "cacher",
        "caché",
        "cachée",
        "cachés",
        "cachées",
        "cachez",
        "cachent",
        "masquer",
        "masqué",
        "masquée",
        "masqués",
        "masquées",
        "masquant",
        "masquage",
        "masquez",
        "masquent",
        "masquera",
        "masquait",
        "voiler",
        "voilé",
        "voilée",
        "voilés",
        "voilées",
        "anonym",
        "identit",
        "identifi",
        "dissimul",
        "reconna",
        "protég",
        "proteg",
        "protèg",
        "protect",
        "chirurg",
        "ffp",
        "respirat",
        "vie privée",
        "camoufl",
        "déguis",
        "incognito",
        "confidentialit",
    ];

    const ES_BEFORE: &[&str] = &[
        "anonim",
        "anónim",
        "identidad",
        "identific",
        "ocult",
        "escond",
        "reconoc",
        "mascarilla",
        "cubreboca",
        "tapaboca",
        "barbijo",
        "respirador",
        "ffp",
        "n95",
        "protec",
        "proteg",
        "vigila",
        "enmascar",
        "disfraz",
        "camufl",
        "privacidad",
        "privad",
    ];

    const PT_BR_BEFORE: &[&str] = &[
        "epi",
        "anônim",
        "anonim",
        "identidade",
        "identific",
        "ocult",
        "escond",
        "disfarç",
        "camufl",
        "reconhec",
        "proteg",
        "proteç",
        "protet",
        "máscara de prote",
        "máscara cirúrg",
        "máscara facial",
        "máscara médic",
        "respirador",
        "pff",
        "n95",
        "vigil",
        "privacidade",
    ];

    const PL_BEFORE: &[&str] = &[
        "anonim",
        "tożsam",
        "identyfik",
        "ukryw",
        "ukryt",
        "ukryć",
        "ukryj",
        "skryw",
        "rozpozna",
        "maskow",
        "maseczk",
        "chirurg",
        "ffp",
        "respirator",
        "ochron",
        "prywatno",
        "zasłon",
        "kamufl",
        "przebran",
        "incognito",
        "inwigil",
        "nadzór",
        "nadzoru",
        "nadzorem",
        "monitorow",
        "bezpiecz",
    ];

    const TR_BEFORE: &[&str] = &[
        "maskele",
        "anonim",
        "kimlik",
        "kimliğ",
        "gizle",
        "gizli",
        "sakla",
        "saklı",
        "tanıma",
        "tanını",
        "tanına",
        "tanır",
        "tanıyor",
        "tanıyabil",
        "koru",
        "cerrahi",
        "tıbbi",
        "solunum",
        "ffp",
        "n95",
        "maskelem",
        "maskelen",
        "maskeled",
        "maskeley",
        "maskeliyor",
        "maskelet",
        "örtbas",
        "örtün",
        "peçe",
        "tesettür",
        "gözetle",
        "mahrem",
        "kamufla",
        "kılık",
        "casus",
    ];

    const ID_BEFORE: &[&str] = &[
        "anonim",
        "identitas",
        "sembunyi",
        "nyembunyi",
        "samar",
        "nyamar",
        "rahasia",
        "kenal",
        "ngenal",
        "lindung",
        "medis",
        "bedah",
        "respirator",
        "n95",
        "kamuflase",
        "kedok",
        "topeng",
        "cadar",
        "niqab",
        "burqa",
        "burka",
        "hijab",
        "jilbab",
        "kerudung",
        "penutup wajah",
        "awasan",
        "awasi",
        "pantau",
        "mantau",
        "intai",
        "privasi",
    ];

    /// Every entry the seven lists held before still finds itself: used as a
    /// text, it gives a finding under the language's own lists.
    #[test]
    fn no_entry_of_main_is_lost() {
        let languages: [(Locale, &[&str]); 7] = [
            (Locale::De, DE_BEFORE),
            (Locale::Fr, FR_BEFORE),
            (Locale::Es, ES_BEFORE),
            (Locale::PtBr, PT_BR_BEFORE),
            (Locale::Pl, PL_BEFORE),
            (Locale::Tr, TR_BEFORE),
            (Locale::Id, ID_BEFORE),
        ];
        let mut lost = Vec::new();
        for (locale, before) in languages {
            let missed = uncaught(locale, before);
            if !missed.is_empty() {
                lost.push(format!("{locale:?} lost {}: {missed:?}", missed.len()));
            }
        }
        assert!(lost.is_empty(), "{lost:#?}");
    }

    /// Every entry of every language's lists can be found at all: a
    /// `words`, `starts` or `parts` entry used as a text gives a finding
    /// that names that entry (an entry in upper case, or a word or start
    /// with a space, never matches anything), and a `words`, `starts` or
    /// `innocent` entry is made of word characters only, since those
    /// kinds are compared with single words. A `parts` entry is held to
    /// its written shape ([`part_shape_problems`]), and no entry of any
    /// kind holds a combining mark: the texts are compared as written, so
    /// a decomposed accent in an entry would match no composed letter.
    #[test]
    fn every_entry_finds_itself() {
        let mut wrong = Vec::new();
        for locale in [
            Locale::En,
            Locale::Ko,
            Locale::De,
            Locale::Fr,
            Locale::Es,
            Locale::PtBr,
            Locale::Pl,
            Locale::Tr,
            Locale::Id,
            Locale::Ru,
            Locale::Uk,
            Locale::Ja,
        ] {
            let own = forbidden(locale);
            for entry in own.words.iter().chain(own.starts).chain(own.parts) {
                let problems = problems_with(locale, &own, &[], &[(*entry).to_owned()]);
                if !problems.contains(&format!("{entry}: {entry}")) {
                    wrong.push(format!("{locale:?} {entry:?} does not find itself"));
                }
            }
            for entry in own.words.iter().chain(own.starts).chain(own.innocent) {
                if !entry.chars().all(char::is_alphanumeric) {
                    wrong.push(format!("{locale:?} {entry:?} is not one word"));
                }
            }
            let every = own.words.iter().chain(own.starts).chain(own.parts);
            for entry in every.chain(own.innocent) {
                if entry.chars().any(|c| ('\u{300}'..='\u{36f}').contains(&c)) {
                    wrong.push(format!("{locale:?} {entry:?} holds a combining mark"));
                }
            }
            wrong.extend(part_shape_problems(own.parts).map(|p| format!("{locale:?} {p}")));
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The `parts` entries that are not written as the guard reads text:
    /// alphanumeric characters, single spaces (the text's whitespace is
    /// collapsed to one space before parts are looked for), `-`, `'` and
    /// `’`, with no space at either end.
    fn part_shape_problems<'a>(parts: &'a [&'a str]) -> impl Iterator<Item = String> + 'a {
        let allowed = |c: char| c.is_alphanumeric() || matches!(c, ' ' | '-' | '\'' | '’');
        parts
            .iter()
            .filter(move |part| {
                !part.chars().all(allowed)
                    || part.starts_with(' ')
                    || part.ends_with(' ')
                    || part.contains("  ")
            })
            .map(|part| format!("{part:?} is not one spaced phrase"))
    }

    /// The names of the files among `files` (name, text) that hold a
    /// combining dot above (U+0307): in Turkish a decomposed `İ` (`I` and U+0307) would not fold to `i`
    /// in [`lowered`], so the guard could miss a forbidden stem.
    fn combining_dots(files: &[(&str, &str)]) -> Vec<String> {
        files
            .iter()
            .filter(|(_, text)| text.contains('\u{0307}'))
            .map(|(name, _)| (*name).to_owned())
            .collect()
    }

    /// No Turkish file holds a combining dot above; the check finds one.
    #[test]
    fn the_turkish_files_hold_no_combining_dot() {
        let found = combining_dots(&all_files_of(Locale::Tr));
        assert!(found.is_empty(), "{found:?}");
        let fixture = [("good", "Gİzle"), ("bad", "GI\u{0307}zle")];
        assert_eq!(combining_dots(&fixture), ["bad"]);
    }

    /// The line every machine-made file opens with (`docs/ui-spec.md`,
    /// section 8).
    const MACHINE_MADE_NOTICE: &str =
        "### Machine-made translation, not read by a native speaker. Corrections are welcome.";

    /// The names of the files among `files` (name, text) whose first line is
    /// not [`MACHINE_MADE_NOTICE`] followed by an empty line. Read by lines,
    /// so LF and CRLF agree.
    fn files_without_the_notice(files: &[(&str, &str)]) -> Vec<String> {
        files
            .iter()
            .filter(|(_, text)| {
                let mut lines = text.lines();
                lines.next() != Some(MACHINE_MADE_NOTICE) || lines.next() != Some("")
            })
            .map(|(name, _)| (*name).to_owned())
            .collect()
    }

    /// Every file of every translated language (English and Korean are
    /// written by hand and carry no notice), the two platform files
    /// included, begins with the notice; the check finds a file without it.
    #[test]
    fn every_translated_file_begins_with_the_notice() {
        let mut missing = Vec::new();
        for locale in Locale::SHIPPED {
            if matches!(locale, Locale::En | Locale::Ko) {
                continue;
            }
            let found = files_without_the_notice(&all_files_of(locale));
            missing.extend(found.into_iter().map(|name| format!("{locale:?} {name}")));
        }
        assert!(missing.is_empty(), "{missing:#?}");
        let crlf = format!("{MACHINE_MADE_NOTICE}\r\n\r\nid = x\r\n");
        let fixture = [
            ("lf", &*format!("{MACHINE_MADE_NOTICE}\n\nid = x\n")),
            ("crlf", &*crlf),
            ("none", "id = x\n"),
            ("no-gap", &*format!("{MACHINE_MADE_NOTICE}\nid = x\n")),
        ];
        assert_eq!(files_without_the_notice(&fixture), ["none", "no-gap"]);
    }

    /// Every message value of Japanese's eleven files, formatted for each
    /// system, as (id, text).
    fn japanese_values() -> Vec<(String, String)> {
        let sources: Vec<&str> = all_files_of(Locale::Ja)
            .into_iter()
            .map(|(_, s)| s)
            .collect();
        values_by_id(Locale::Ja, &sources)
            .into_iter()
            .flat_map(|(id, texts)| texts.into_iter().map(move |text| (id.clone(), text)))
            .collect()
    }

    /// What in `values` (id, text) breaks Japanese's way of marking a label,
    /// `[ラベル]`: a full-width or corner mark, a full-width `＞`, a space
    /// inside the brackets, a space between `]` and 、 or 。 or between 、
    /// or 。 and `[`, a bracket whose outside is neither a space, 、, 。 nor
    /// the value's end, or a parenthesis [`wrong_parentheses`] finds.
    fn label_mark_problems(values: &[(String, String)]) -> Vec<String> {
        let mut problems = Vec::new();
        for (id, text) in values {
            let chars: Vec<char> = text.chars().collect();
            let fine_outside = |c: Option<&char>| c.is_none_or(|c| matches!(c, ' ' | '、' | '。'));
            let wrong_mark = chars
                .iter()
                .any(|c| matches!(c, '「' | '『' | '［' | '］' | '＞'));
            let wrong_space = ["[ ", " ]", "] 、", "] 。", "。 [", "、 ["]
                .iter()
                .any(|s| text.contains(s));
            let wrong_outside = chars.iter().enumerate().any(|(at, c)| match c {
                '[' => !fine_outside(at.checked_sub(1).and_then(|before| chars.get(before))),
                ']' => !fine_outside(chars.get(at + 1)),
                _ => false,
            });
            // The maker's name is written the same in every language, with
            // its parenthesis directly after the Korean name.
            let wrong_parens = id != "about-author-name" && wrong_parentheses(&chars);
            if wrong_mark || wrong_space || wrong_outside || wrong_parens {
                problems.push(format!("{id}: {text}"));
            }
        }
        problems
    }

    /// Whether a half-width parenthesis in `chars` breaks the outside-space
    /// rule of the brackets: `(` after a space or at the start, `)` before
    /// a space, 、, 。 or the end, and no space directly inside.
    fn wrong_parentheses(chars: &[char]) -> bool {
        chars.iter().enumerate().any(|(at, c)| {
            let before = at.checked_sub(1).and_then(|before| chars.get(before));
            let after = chars.get(at + 1);
            match c {
                '(' => before.is_some_and(|c| *c != ' ') || after == Some(&' '),
                ')' => {
                    after.is_some_and(|c| !matches!(c, ' ' | '、' | '。')) || before == Some(&' ')
                }
                _ => false,
            }
        })
    }

    /// Each line of `files` (name, text), comments aside, with a no-break
    /// space (U+00A0, U+202F) directly before `[` or `(` or directly after
    /// `]` or `)`. Read from the file's lines because [`values_by_id`]
    /// gives values [`spaced`], where such a space is a plain one.
    fn no_break_spaces_beside_brackets(files: &[(&str, &str)]) -> Vec<String> {
        let wrong = |pair: &[char]| {
            matches!(
                pair,
                ['\u{00A0}' | '\u{202F}', '[' | '('] | [']' | ')', '\u{00A0}' | '\u{202F}']
            )
        };
        let mut problems = Vec::new();
        for (name, text) in files {
            for line in text.lines().filter(|line| !line.starts_with('#')) {
                let chars: Vec<char> = line.chars().collect();
                if chars.windows(2).any(wrong) {
                    problems.push(format!("{name}: {line}"));
                }
            }
        }
        problems
    }

    /// Japanese marks a label with half-width brackets, one space outside
    /// each (none at a value's start or before 、 and 。), and uses no other
    /// mark for it. Garim's Japanese quotes nothing but labels and the
    /// alert's word today, so 「 does not occur at all; a quotation that is
    /// not a label would still meet
    /// `no_japanese_text_can_leave_an_opening_mark_at_a_rows_end`. The
    /// values are read formatted, so the variant keys (`[macos]`) are not
    /// text. Half-width parentheses keep the same outside space, and the
    /// space beside a bracket is never a no-break one, which the files'
    /// lines are read for. The checks find planted wrong marks and spaces.
    #[test]
    fn japanese_marks_labels_with_half_width_brackets() {
        let marks = quotes(Locale::Ja);
        assert_eq!((marks.open, marks.close), ('[', ']'));
        let problems = label_mark_problems(&japanese_values());
        assert!(problems.is_empty(), "{problems:#?}");
        let planted = [
            ("good".to_owned(), "[設定] を開きます。".to_owned()),
            ("bad".to_owned(), "「設定」を開きます。".to_owned()),
            ("stop-space".to_owned(), "完了します。 [設定] を".to_owned()),
            ("tight-paren".to_owned(), "顔(マスク)を覆います".to_owned()),
            (
                "spaced-paren".to_owned(),
                "顔 (マスク) を覆います。".to_owned(),
            ),
            (
                "about-author-name".to_owned(),
                "윤성훈(Sunghoon Yoon)".to_owned(),
            ),
        ];
        assert_eq!(
            label_mark_problems(&planted),
            [
                "bad: 「設定」を開きます。",
                "stop-space: 完了します。 [設定] を",
                "tight-paren: 顔(マスク)を覆います",
            ]
        );
        let raw = no_break_spaces_beside_brackets(&all_files_of(Locale::Ja));
        assert!(raw.is_empty(), "{raw:#?}");
        let planted = [
            ("good", "a = 設定の [顔が見つからないとき]\n"),
            ("nbsp", "a = 設定の\u{00A0}[顔が見つからないとき]\n"),
            ("narrow", "b = (マスク)\u{202F}を\r\n"),
        ];
        assert_eq!(
            no_break_spaces_beside_brackets(&planted),
            [
                "nbsp: a = 設定の\u{00A0}[顔が見つからないとき]",
                "narrow: b = (マスク)\u{202F}を",
            ]
        );
    }

    /// The names of the files among `files` (name, text) that hold a
    /// combining (semi-)voiced sound mark (U+3099, U+309A) or a half-width
    /// katakana form (U+FF61 to U+FF9F): a decomposed プ would match no
    /// guard entry and could draw as two glyphs.
    fn decomposed_or_half_width_kana(files: &[(&str, &str)]) -> Vec<String> {
        let wrong = |c: char| matches!(c, '\u{3099}' | '\u{309A}' | '\u{FF61}'..='\u{FF9F}');
        files
            .iter()
            .filter(|(_, text)| text.chars().any(wrong))
            .map(|(name, _)| (*name).to_owned())
            .collect()
    }

    /// No Japanese file holds a decomposed or half-width kana; the check
    /// finds a planted decomposed プ.
    #[test]
    fn the_japanese_files_are_precomposed_and_hold_no_half_width_kana() {
        let found = decomposed_or_half_width_kana(&all_files_of(Locale::Ja));
        assert!(found.is_empty(), "{found:?}");
        let fixture = [("good", "プレビュー"), ("bad", "フ\u{309A}レビュー")];
        assert_eq!(decomposed_or_half_width_kana(&fixture), ["bad"]);
    }

    /// Whether `epaint` treats `c` as CJK, copied by hand from epaint
    /// 0.37.0's `text/unicode.rs` (`is_cjk`: `is_cjk_ideograph` or
    /// `is_kana`); a later version may add ranges.
    fn is_cjk_for_epaint(c: char) -> bool {
        matches!(c,
            '\u{4E00}'..='\u{9FFF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{2B740}'..='\u{2B81F}'
            | '\u{3040}'..='\u{309F}'
            | '\u{30A0}'..='\u{30FF}')
    }

    /// Each value of `values` (id, text) in which a non-ASCII opening mark
    /// stands directly before a character `epaint` treats as CJK, with the
    /// pair. The engine may end a row after any such mark; the half-width
    /// `(` and `[` are not listed because it takes ASCII punctuation as a
    /// break place only when nothing else fits.
    fn opening_marks_before_cjk(values: &[(String, String)]) -> Vec<String> {
        let opening = |c: char| {
            matches!(
                c,
                '（' | '「'
                    | '『'
                    | '［'
                    | '〔'
                    | '【'
                    | '｛'
                    | '“'
                    | '‘'
                    | '〈'
                    | '《'
                    | '〖'
                    | '〘'
                    | '｟'
                    | '«'
                    | '＜'
                    | '〝'
            )
        };
        let mut problems = Vec::new();
        for (id, text) in values {
            let chars: Vec<char> = text.chars().collect();
            for pair in chars.windows(2) {
                if opening(pair[0]) && is_cjk_for_epaint(pair[1]) {
                    problems.push(format!("{id}: {}{} in {text}", pair[0], pair[1]));
                }
            }
        }
        problems
    }

    /// No Japanese value can leave an opening mark at a row's end. `epaint`
    /// may end a row before a character it treats as CJK, at any width and
    /// display scale, so a full-width opening mark followed by kana or
    /// kanji can be left at a row's end, while a half-width `(` or `[` is
    /// only its last resort for a break. So no full-width opening mark
    /// stands directly before such a character. This needs no layout; it
    /// cannot see text the user's system supplies, and a closing mark at a
    /// row's start is `epaint`'s own list's job (`is_cjk_break_allowed`). The
    /// installer's and macOS's files are read too: their rows are broken
    /// by Inno Setup and the system, but the language writes parentheses
    /// one way. The check finds a planted （ before kana.
    #[test]
    fn no_japanese_text_can_leave_an_opening_mark_at_a_rows_end() {
        let problems = opening_marks_before_cjk(&japanese_values());
        assert!(problems.is_empty(), "{problems:#?}");
        let planted = [
            ("good".to_owned(), "顔 (マスク) を覆います。".to_owned()),
            ("bad".to_owned(), "顔（マスク）を覆います。".to_owned()),
            ("quote".to_owned(), "開発元“ガリム”の".to_owned()),
            ("angle".to_owned(), "〈設定".to_owned()),
            ("double-angle".to_owned(), "《顔".to_owned()),
            ("less".to_owned(), "＜マ".to_owned()),
        ];
        let found = opening_marks_before_cjk(&planted);
        assert_eq!(
            found,
            [
                "bad: （マ in 顔（マスク）を覆います。",
                "quote: “ガ in 開発元“ガリム”の",
                "angle: 〈設 in 〈設定",
                "double-angle: 《顔 in 《顔",
                "less: ＜マ in ＜マ",
            ]
        );
    }

    /// epaint 0.37.0's list of characters that may not begin a row, copied
    /// whole from its `text/unicode.rs` (`is_cjk_break_allowed`); a later
    /// version may change it.
    const EPAINT_NO_ROW_START: &str = ")]｝〕〉》」』】〙〗〟'\"｠»ヽヾーァィゥェォッャュョヮヵヶぁぃぅぇぉっゃゅょゎゕゖㇰㇱㇲㇳㇴㇵㇶㇷㇸㇹㇺㇻㇼㇽㇾㇿ々〻‐゠–〜?!‼⁇⁈⁉・、:;,。.！％），．：；？］”’…";

    /// The members of that list the engine's rule does not hold for and that
    /// stay a stated limit: the prolonged sound mark and the small kana.
    const ROW_START_LIMIT: &str = "ーァィゥェォッャュョヮヵヶぁぃぅぇぉっゃゅょゎゕゖ";

    /// Listed characters inside the engine's CJK ranges, without the stated
    /// limit: a row can begin with one, so no Japanese value may hold one.
    fn row_start_marks_the_engine_misses() -> Vec<char> {
        EPAINT_NO_ROW_START
            .chars()
            .filter(|c| is_cjk_for_epaint(*c) && !ROW_START_LIMIT.contains(*c))
            .collect()
    }

    /// The values of `values` (id, text) that hold one of `marks`, as
    /// "id: value", each once (the values are formatted once per system).
    fn values_holding(values: &[(String, String)], marks: &[char]) -> Vec<String> {
        let found: BTreeSet<String> = values
            .iter()
            .filter(|(_, text)| text.contains(marks))
            .map(|(id, text)| format!("{id}: {text}"))
            .collect();
        found.into_iter().collect()
    }

    /// No Japanese value holds `・ ゠ ヽ ヾ`. They are on epaint's list of
    /// characters that may not begin a row, but they lie inside its CJK
    /// ranges, and there the place before them is refused as a CJK break and
    /// then taken by the rule that a break is allowed before any CJK
    /// character (epaint 0.37.0's `RowBreakCandidates::add`; egui issue
    /// #8826), so a row can begin with one. Until the engine's rule works,
    /// Japanese values may not hold them, not even in an official name; such
    /// a name, if ever needed, is the translator's to decide. The set is
    /// derived from the copied list and pinned, so a change of the copy or of
    /// the stated limit is seen. Not asserted: ー and the small kana, which
    /// the same defect lets begin a row and which cannot be written away (a
    /// stated limit); the half-width `･` (U+FF65), which is not on the list
    /// and which `the_japanese_files_are_precomposed_and_hold_no_half_width_kana`
    /// forbids. The check finds planted `・` and `ヽ`.
    #[test]
    fn no_japanese_value_holds_a_mark_the_engine_may_begin_a_row_with() {
        let marks = row_start_marks_the_engine_misses();
        let set: BTreeSet<char> = marks.iter().copied().collect();
        assert_eq!(set, BTreeSet::from(['゠', '・', 'ヽ', 'ヾ']));
        let planted = [
            ("a".to_owned(), "試験・監督".to_owned()),
            ("b".to_owned(), "人ヽ".to_owned()),
            ("c".to_owned(), "コンピューター".to_owned()),
        ];
        assert_eq!(
            values_holding(&planted, &marks),
            ["a: 試験・監督", "b: 人ヽ"]
        );
        let found = values_holding(&japanese_values(), &marks);
        assert!(found.is_empty(), "{found:#?}");
    }

    /// `text` laid out at `width` in the body text's font, as the window's
    /// labels are; `ctx` has had one pass, so its fonts exist.
    fn body_layout(ctx: &egui::Context, text: &str, width: f32) -> std::sync::Arc<egui::Galley> {
        let font = crate::theme::fonts::font_id(&crate::theme::tokens::T5_REGULAR);
        let mut job = egui::text::LayoutJob::single_section(
            text.to_owned(),
            egui::TextFormat::simple(font, egui::Color32::BLACK),
        );
        job.wrap.max_width = width;
        job.wrap.break_anywhere = false;
        ctx.fonts_mut(|fonts| fonts.layout_job(job))
    }

    /// The rows `text` is laid out in at `width`, in the body text's font.
    fn rows_at(ctx: &egui::Context, text: &str, width: f32) -> Vec<String> {
        body_layout(ctx, text, width)
            .rows
            .iter()
            .map(|row| row.text())
            .collect()
    }

    /// epaint keeps a listed mark that lies outside its CJK ranges off a
    /// row's start after a CJK character: for each such mark the Japanese
    /// values hold (derived from the copied list and pinned: `、 。 ？ ！ …`
    /// and `] ) : .`), `漢字<mark>` six times (enough to wrap at eight em,
    /// few enough to keep the test short) is laid out at every width from
    /// a floor up to eight em, and no row after the first begins with the
    /// mark. The floor is the widest `字` plus mark, plus a tenth of the
    /// font size: below it a row holds only `字` and the engine's last
    /// resort begins the next row with the mark, which is right. The step
    /// is one point, well under half an em, because a half-width mark
    /// ends a row only in a band about one em wide.
    /// Premises: some width wraps, and at some width a row before the last
    /// ends with the mark. When a text brings a new such mark (`々` in
    /// 様々), the pin fails: add the mark to the pinned list, nothing else.
    /// Not asserted: a mark after a space, a hyphen or ASCII punctuation,
    /// where the engine lets a row begin with it by design (`…ます)、`);
    /// opening marks, which
    /// `no_japanese_text_can_leave_an_opening_mark_at_a_rows_end` keeps;
    /// ー and the small kana, a stated limit (see
    /// `no_japanese_value_holds_a_mark_the_engine_may_begin_a_row_with`).
    #[test]
    fn no_row_begins_with_a_no_start_mark_outside_the_cjk_ranges_after_a_cjk_character() {
        let values = japanese_values();
        let marks: Vec<char> = EPAINT_NO_ROW_START
            .chars()
            .filter(|c| !is_cjk_for_epaint(*c))
            .filter(|c| values.iter().any(|(_, text)| text.contains(*c)))
            .collect();
        let set: BTreeSet<char> = marks.iter().copied().collect();
        let pinned = BTreeSet::from(['、', '。', '？', '！', '…', ']', ')', ':', '.']);
        assert_eq!(set, pinned);
        let ctx = crate::window::test_support::themed();
        // One pass makes the fonts; its textures are not needed.
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
        let size = crate::theme::tokens::T5_REGULAR.size;
        let mut starts = Vec::new();
        let mut premises_missing = Vec::new();
        for mark in marks {
            let probe = format!("漢字{mark}").repeat(6);
            let whole = body_layout(&ctx, &probe, f32::INFINITY);
            let glyphs = &whole.rows[0].glyphs;
            let pair = glyphs
                .windows(2)
                .filter(|pair| pair[0].chr == '字' && pair[1].chr == mark)
                .map(|pair| pair[1].max_x() - pair[0].pos.x)
                .fold(0.0_f32, f32::max);
            let (mut wrapped, mut ended) = (false, false);
            let mut width = pair + size / 10.0;
            while width <= 8.0 * size {
                let rows = rows_at(&ctx, &probe, width);
                if rows.iter().skip(1).any(|row| row.starts_with(mark)) {
                    starts.push(format!("{mark} at {width}: {rows:?}"));
                }
                wrapped |= rows.len() > 1;
                ended |= rows[..rows.len() - 1].iter().any(|row| row.ends_with(mark));
                width += 1.0;
            }
            if !(wrapped && ended) {
                premises_missing.push(format!("{mark}: wrapped {wrapped}, ended {ended}"));
            }
        }
        assert!(starts.is_empty(), "{starts:#?}");
        assert!(premises_missing.is_empty(), "{premises_missing:#?}");
    }

    /// The sentence the confirmation adds after its body where "show as
    /// is" is replaced while the window is not shown, in Korean and English.
    const CONFIRM_NOT_SHOWN: [(Locale, &str); 2] = [
        (
            Locale::Ko,
            "가림 창을 최소화했거나, 닫아서 트레이에 둔 동안, 그리고 설정이나 도움말, 설정에서 연 화면을 띄워 둔 동안에는 이 설정이 쓰이지 않아요. 그때는 곧 '영상 전체를 흐리게 하기'가 대신 쓰여요.",
        ),
        (
            Locale::En,
            "While Garim's window is minimised, is closed to the tray, or shows Settings, Help or a screen opened from Settings, this setting is not used: soon \"Blur the whole picture\" is used in its place.",
        ),
    ];

    /// The confirmation's sentence for a system where "show as is" is
    /// replaced while the window is not shown is the body as it stands, one
    /// space, and one sentence more: the body's text is not copied, so it
    /// cannot drift from the maintainer's, and a reference that did not
    /// resolve would show here.
    #[test]
    fn confirm_as_is_body_windows_is_the_body_and_one_sentence() {
        for (locale, sentence) in CONFIRM_NOT_SHOWN {
            let strings = Strings::new(locale);
            let body = strings.label("confirm-as-is-body");
            let expected = format!("{body} {sentence}");
            assert_eq!(
                strings.label("confirm-as-is-body-windows"),
                expected,
                "{locale:?}"
            );
        }
    }

    /// How one language marks a quoted name: its opening and closing marks
    /// and the system terms it may quote that are no message of Garim's.
    /// Only the alert's word pairs across languages, by its own field; the
    /// other platform terms pair with nothing.
    struct Quotes {
        open: char,
        close: char,
        /// The word macOS's alert shows for "blocked" in this language, which
        /// the two set-up sentences quote; `None` where the system's own
        /// string shows no such word (then those sentences quote nothing in
        /// its place).
        alert_blocked: Option<&'static str>,
        /// The other platform terms this language may quote, each with its
        /// source.
        platform: &'static [&'static str],
    }

    /// Each language's quotation marks and platform terms.
    fn quotes(locale: Locale) -> Quotes {
        match locale {
            // "blocked": the macOS alert's word (`en/setup.ftl`'s
            // `setup-install-body-15` and `-14`).
            Locale::En | Locale::Pseudo => Quotes {
                open: '"',
                close: '"',
                alert_blocked: Some("blocked"),
                platform: &[],
            },
            // '차단됨': the same alert's word in Korean (`ko/setup.ftl`).
            Locale::Ko => Quotes {
                open: '\'',
                close: '\'',
                alert_blocked: Some("차단됨"),
                platform: &[],
            },
            // German marks a name „so“ where its English may leave it bare
            // (Apple's German strings; Microsoft's German style guide,
            // 4.2.15). The terms and their sources are the translators'
            // `quotes.txt`.
            Locale::De => Quotes {
                open: '„',
                close: '“',
                // macOS 26 loctable: SecurityPrivacyExtension.appex
                // Localizable.loctable, "System software from developer
                // “%@” was blocked from loading."
                alert_blocked: Some("blockiert"),
                platform: &[
                    // macOS 26 loctable: System Settings.app InfoPlist.loctable
                    // CFBundleName (soft hyphen dropped).
                    "Systemeinstellungen",
                    // macOS 26 loctable: GeneralSettings.appex
                    // InfoPlist.loctable CFBundleDisplayName.
                    "Allgemein",
                    // macOS 26 loctable: LoginItems.appex Localizable.loctable
                    // "Login Items & Extensions".
                    "Anmeldeobjekte & Erweiterungen",
                    // macOS 26 loctable: SettingsSystemExtensionController.appex
                    // Localizable.loctable CMIO_EXTENSIONS.
                    "Kameraerweiterungen",
                    // macOS 26 loctable: SecurityPrivacyExtension.appex
                    // InfoPlist.loctable CFBundleDisplayName.
                    "Datenschutz & Sicherheit",
                    // macOS 26 loctable: SecurityPrivacyExtension.appex
                    // Localizable.loctable "Security".
                    "Sicherheit",
                    // macOS: SystemFolderLocalizations.strings "Applications";
                    // Windows: support.microsoft.com/kb/969986 (C:\Programme
                    // for Program Files).
                    "Programme",
                    // Inno Setup German.isl (jrsoftware/issrc,
                    // Files/Languages/German.isl): ButtonInstall=&Installieren.
                    "Installieren",
                ],
            },
            // French marks « so », with no-break spaces inside, read as
            // spaces by `spaced`. The terms and their sources are the
            // translators' `quotes.txt`.
            Locale::Fr => Quotes {
                open: '«',
                close: '»',
                // macOS 26.6.2 loctable: SecurityPrivacyExtension.appex
                // Localizable.loctable (fr), "System software from developer
                // “%@” was blocked from loading." -> "Le chargement du
                // logiciel système du développeur « %@ » a été bloqué."
                alert_blocked: Some("bloqué"),
                platform: &[
                    // Inno Setup French.isl (jrsoftware/issrc main,
                    // Files/Languages/French.isl, official):
                    // ButtonInstall=&Installer.
                    "Installer",
                ],
            },
            Locale::Es => Quotes {
                open: '“',
                close: '”',
                // macOS 26.6.2 loctable, table "es": SecurityPrivacyExtension.appex
                // Localizable.loctable "System software from the following
                // developers was blocked from loading. …" -> "Se ha bloqueado la
                // carga del software del sistema …". A Latin-American Mac's
                // (es_419) says "Se impidió la carga…": the stated limit.
                alert_blocked: Some("bloqueado"),
                // Spanish writes the system's names unquoted; its quoted
                // pieces are Garim's own labels.
                platform: &[],
            },
            // macOS 26's pt_BR string reads "Os softwares de sistema dos
            // desenvolvedores a seguir não puderam ser carregados."
            // (SecurityPrivacyExtension Localizable.loctable), so there is
            // no word to quote.
            Locale::PtBr => Quotes {
                open: '“',
                close: '”',
                alert_blocked: None,
                platform: &[
                    // macOS: SystemFolderLocalizations/pt.lproj
                    // SystemFolderLocalizations.strings "Applications".
                    "Aplicativos",
                    // Inno Setup BrazilianPortuguese.isl (jrsoftware/issrc
                    // main, Files/Languages/BrazilianPortuguese.isl):
                    // ButtonInstall=&Instalar.
                    "Instalar",
                ],
            },
            // Polish marks „so”. The terms and their sources are the
            // translators' `quotes.txt`.
            Locale::Pl => Quotes {
                open: '„',
                close: '”',
                // macOS 26.6.2 loctable: SecurityPrivacyExtension.appex
                // Localizable.loctable (pl), "System software from developer
                // “%@” was blocked from loading." -> "Wczytywanie
                // oprogramowania systemowego od dewelopera „%@” zostało
                // zablokowane."
                alert_blocked: Some("zablokowane"),
                platform: &[
                    // Inno Setup Polish.isl (jrsoftware/issrc main,
                    // Files/Languages/Polish.isl, official):
                    // ButtonInstall=&Instaluj.
                    "Instaluj",
                ],
            },
            Locale::Tr => Quotes {
                open: '“',
                close: '”',
                // macOS 26.6.2 loctable: SecurityPrivacyExtension.appex
                // Localizable.loctable (tr), "System software from developer
                // “%@” was blocked from loading." -> "“%@” geliştiricisine
                // ait sistem yazılımının yüklenmesi engellendi."
                alert_blocked: Some("engellendi"),
                platform: &[
                    // Inno Setup Turkish.isl (jrsoftware/issrc main,
                    // Files/Languages/Turkish.isl, official): ButtonInstall=&Kur.
                    "Kur",
                ],
            },
            Locale::Id => Quotes {
                open: '“',
                close: '”',
                // macOS 26.6.2 loctable: SecurityPrivacyExtension.appex
                // Localizable.loctable (id), "System software from developer
                // “%@” was blocked from loading." -> "Perangkat lunak sistem
                // dari pengembang “%@” diblokir dari pemuatan."
                alert_blocked: Some("diblokir"),
                platform: &[
                    // Inno Setup Default.isl at is-6_7_1: ButtonInstall=&Install.
                    // Setup is shown in English for this language: Inno Setup
                    // ships Indonesian.isl only among its unofficial files.
                    "Install",
                ],
            },
            // Russian marks «so». The terms and their sources are the
            // translators' `quotes.txt`.
            Locale::Ru => Quotes {
                open: '«',
                close: '»',
                // macOS 26.6.2 loctable, table "ru": SecurityPrivacyExtension.appex
                // Localizable.loctable "System software from the following
                // developers was blocked from loading. …" -> "Загрузка
                // системного ПО перечисленных ниже разработчиков была
                // заблокирована. …" (quoted in the form that agrees with
                // "загрузка").
                alert_blocked: Some("заблокирована"),
                platform: &[
                    // Inno Setup Russian.isl (jrsoftware/issrc main,
                    // Files/Languages/Russian.isl, official):
                    // ButtonInstall=&Установить.
                    "Установить",
                    // Microsoft ru-ru support, Windows 11 and 10: Меню "Пуск".
                    "Пуск",
                ],
            },
            // Ukrainian marks «so». The terms and their sources are the
            // translators' `quotes.txt`.
            Locale::Uk => Quotes {
                open: '«',
                close: '»',
                // macOS 26.6.2 loctable: SecurityPrivacyExtension.appex
                // Localizable.loctable (uk), "System software from developer
                // “%@” was blocked from loading." -> "Завантаження системного
                // програмного забезпечення від розробника «%@» заблоковано."
                alert_blocked: Some("заблоковано"),
                platform: &[
                    // Inno Setup Ukrainian.isl (jrsoftware/issrc main,
                    // Files/Languages/Ukrainian.isl, official):
                    // ButtonInstall=&Встановити.
                    "Встановити",
                ],
            },
            // Japanese marks a control's label [so], with half-width
            // brackets, as Microsoft's and Mozilla's Japanese style guides
            // do. The terms and their sources are the translators'
            // `quotes.txt`.
            Locale::Ja => Quotes {
                open: '[',
                close: ']',
                // macOS 26.6.2 loctable: SecurityPrivacyExtension.appex
                // Localizable.loctable (ja), "System software from developer
                // “%@” was blocked from loading." -> "開発元“%@”のシステム
                // ソフトウェアの読み込みがブロックされました。"
                alert_blocked: Some("ブロック"),
                platform: &[
                    // Inno Setup Japanese.isl (jrsoftware/issrc main,
                    // Files/Languages/Japanese.isl, official):
                    // ButtonInstall=インストール(&I).
                    "インストール",
                    // Microsoft ja-jp support, "uninstall or remove apps and
                    // programs in Windows": [設定] > [アプリ] > [インストール済み
                    // アプリ]. Also Garim's own Settings title; listed for the
                    // installer's sentence, which means Windows' Settings.
                    "設定",
                    // The same Microsoft ja-jp support page.
                    "アプリ",
                ],
            },
        }
    }

    /// `text` with the no-break spaces Apple writes read as spaces, and
    /// trimmed.
    fn spaced(text: &str) -> String {
        text.replace(['\u{00A0}', '\u{202F}'], " ")
            .trim()
            .to_owned()
    }

    /// The pieces of `text` between `quotes`' marks, in order, each
    /// [`spaced`]. For a language whose two marks are one character the
    /// pieces are every second part; otherwise an opening mark inside a
    /// piece is an error. An unbalanced text is an error.
    fn quoted_pieces(text: &str, quotes: &Quotes) -> Result<Vec<String>, String> {
        if quotes.open == quotes.close {
            let parts: Vec<&str> = text.split(quotes.open).collect();
            if parts.len().is_multiple_of(2) {
                return Err(format!("unbalanced: {text}"));
            }
            return Ok(parts.iter().skip(1).step_by(2).map(|p| spaced(p)).collect());
        }
        let (mut pieces, mut open) = (Vec::new(), None::<String>);
        for c in text.chars() {
            match (c, open.as_mut()) {
                (c, Some(_)) if c == quotes.open => return Err(format!("nested: {text}")),
                (c, None) if c == quotes.open => open = Some(String::new()),
                (c, Some(_)) if c == quotes.close => {
                    pieces.extend(open.take().map(|piece| spaced(&piece)));
                }
                (c, None) if c == quotes.close => return Err(format!("unbalanced: {text}")),
                (c, Some(piece)) => piece.push(c),
                (_, None) => {}
            }
        }
        match open {
            Some(_) => Err(format!("unbalanced: {text}")),
            None => Ok(pieces),
        }
    }

    /// Each message of `sources` by id, with its value as each system's
    /// window formats it (placeables with no argument left as written).
    fn values_by_id(locale: Locale, sources: &[&str]) -> BTreeMap<String, Vec<String>> {
        let bundle = bundle_for(locale.tag(), sources, false);
        let mut values = BTreeMap::new();
        for id in sources.iter().flat_map(|source| ids_in(source)) {
            let texts = SYSTEMS.map(|system| {
                let message = bundle.get_message(id).and_then(|m| m.value());
                let mut args = FluentArgs::new();
                args.set("system", system_value(system));
                let mut errors = Vec::new();
                message.map_or_else(String::new, |pattern| {
                    let text = bundle.format_pattern(pattern, Some(&args), &mut errors);
                    spaced(&text)
                })
            });
            values.insert(id.to_owned(), texts.to_vec());
        }
        values
    }

    /// The window's nine files and the installer's of `locale`: every
    /// message a quoted name may stand in.
    fn quoted_sources(locale: Locale) -> Vec<&'static str> {
        let mut sources = locale.files().to_vec();
        sources.push(platform_files(locale)[0].1);
        sources
    }

    /// Each quoted piece in `sources` that is neither the value of one of
    /// their messages nor one of `locale`'s platform terms nor its alert's
    /// word, and each message whose marks do not pair.
    fn quotation_problems(locale: Locale, sources: &[&str]) -> Vec<String> {
        let marks = quotes(locale);
        let values = values_by_id(locale, sources);
        let known: BTreeSet<&str> = values.values().flatten().map(String::as_str).collect();
        let mut problems = Vec::new();
        for (id, texts) in &values {
            for text in texts {
                match quoted_pieces(text, &marks) {
                    Err(problem) => problems.push(format!("{id}: {problem}")),
                    Ok(pieces) => problems.extend(
                        pieces
                            .iter()
                            .filter(|piece| !known.contains(piece.as_str()))
                            .filter(|piece| !marks.platform.contains(&piece.as_str()))
                            .filter(|piece| marks.alert_blocked != Some(piece.as_str()))
                            .map(|piece| format!("{id}: {piece}")),
                    ),
                }
            }
        }
        problems.dedup();
        problems
    }

    /// Every piece a language quotes is one of that language's message
    /// values (a label, a title, a button) or a listed platform term, and
    /// its marks pair. Its limit: it proves the quoted text is SOME label
    /// of that language, not that it is the right one; the tests of the
    /// Settings labels below name the right ones.
    #[test]
    fn every_quoted_piece_is_a_label_or_a_listed_platform_term() {
        let mut problems = Vec::new();
        for locale in Locale::SHIPPED {
            let found = quotation_problems(locale, &quoted_sources(locale));
            problems.extend(found.into_iter().map(|p| format!("{locale:?} {p}")));
        }
        assert!(problems.is_empty(), "{problems:#?}");
    }

    /// Each of `locale`'s listed platform terms that no message of its
    /// eleven files (the window's nine, the installer's and macOS's) quotes.
    fn unquoted_platform_terms(locale: Locale) -> Vec<&'static str> {
        let marks = quotes(locale);
        let sources: Vec<&str> = all_files_of(locale).into_iter().map(|(_, s)| s).collect();
        let quoted: BTreeSet<String> = values_by_id(locale, &sources)
            .values()
            .flatten()
            .filter_map(|text| quoted_pieces(text, &marks).ok())
            .flatten()
            .collect();
        marks
            .platform
            .iter()
            .copied()
            .filter(|term| !quoted.contains(*term))
            .collect()
    }

    /// Every listed platform term is quoted by some message of its
    /// language: a term nobody quotes only widens what the quotation check
    /// lets through.
    #[test]
    fn every_listed_platform_term_is_quoted_somewhere() {
        let mut problems = Vec::new();
        for locale in Locale::SHIPPED {
            let found = unquoted_platform_terms(locale);
            problems.extend(found.into_iter().map(|term| format!("{locale:?} {term}")));
        }
        assert!(problems.is_empty(), "{problems:#?}");
    }

    /// Each label or alert's word English quotes in a message that
    /// `other`'s same message does not quote as its own value of that
    /// label (any message English gives that text) or as its own alert's
    /// word. A language may quote more than English, never less; where it
    /// has no alert's word, English's is not wanted of it.
    fn dropped_quotes(english: &[&str], other: Locale, sources: &[&str]) -> Vec<String> {
        let (en_marks, marks) = (quotes(Locale::En), quotes(other));
        let en_values = values_by_id(Locale::En, english);
        let values = values_by_id(other, sources);
        let mut problems = Vec::new();
        for (id, texts) in &en_values {
            let Some(theirs) = values.get(id) else {
                continue;
            };
            for (at, text) in texts.iter().enumerate() {
                let ours = quoted_pieces(text, &en_marks).unwrap_or_default();
                let quoted = quoted_pieces(&theirs[at], &marks).unwrap_or_default();
                for piece in ours {
                    let Some(wanted) = wanted_quotes(&piece, at, &en_values, &values, &marks)
                    else {
                        continue;
                    };
                    if !wanted.iter().any(|want| quoted.contains(want)) {
                        problems.push(format!("{id}: {piece}, wanted one of {wanted:?}"));
                    }
                }
            }
        }
        // A message with no selector reads the same on every system.
        problems.dedup();
        problems
    }

    /// What the other language must quote where English quotes `piece` on
    /// system number `at`: its alert's word where `piece` is English's, or
    /// its value of each message whose English value is `piece`. `None`
    /// where nothing is wanted: `piece` is English's alert's word and the
    /// other language's system shows no such word.
    fn wanted_quotes(
        piece: &str,
        at: usize,
        en_values: &BTreeMap<String, Vec<String>>,
        values: &BTreeMap<String, Vec<String>>,
        marks: &Quotes,
    ) -> Option<Vec<String>> {
        if quotes(Locale::En).alert_blocked == Some(piece) {
            return marks.alert_blocked.map(|word| vec![word.to_owned()]);
        }
        let wanted = en_values
            .iter()
            .filter(|(_, texts)| texts[at] == piece)
            .filter_map(|(id, _)| values.get(id).map(|texts| texts[at].clone()))
            .collect();
        Some(wanted)
    }

    /// No language drops a quote English makes: each label English quotes
    /// is quoted in the same message of every other language as that
    /// language's own text of it. Its limit: when several English messages
    /// share the quoted value (Off is both a cover style and an update
    /// setting), that language's text of any of them is accepted.
    #[test]
    fn every_language_quotes_what_english_quotes() {
        let english = quoted_sources(Locale::En);
        let mut problems = Vec::new();
        for locale in Locale::SHIPPED.into_iter().filter(|l| *l != Locale::En) {
            let found = dropped_quotes(&english, locale, &quoted_sources(locale));
            problems.extend(found.into_iter().map(|p| format!("{locale:?} {p}")));
        }
        assert!(problems.is_empty(), "{problems:#?}");
    }

    /// The quotation checks: a piece that is no message's value fails, a
    /// comment's apostrophe does not count, unpaired marks fail, and a
    /// sentence that drops a quote English makes fails.
    #[test]
    fn the_quotation_checks_fail_an_unknown_piece_unpaired_marks_and_a_dropped_quote() {
        let korean =
            "# Garim's comment, with an apostrophe\noff = 비활성\nhelp = '비활성'을 골라요.\n";
        assert_eq!(
            quotation_problems(Locale::Ko, &[korean]),
            Vec::<String>::new()
        );
        let unknown = "off = 비활성\nhelp = '켜짐'을 골라요.\n";
        assert_eq!(quotation_problems(Locale::Ko, &[unknown]).len(), 1);
        let unpaired = "off = 비활성\nhelp = '비활성을 골라요.\n";
        assert_eq!(quotation_problems(Locale::Ko, &[unpaired]).len(), 1);
        let english = "off = Off\nhelp = Choose \"Off\".\n";
        assert!(dropped_quotes(&[english], Locale::Ko, &[korean]).is_empty());
        let bare = "off = 비활성\nhelp = 비활성을 골라요.\n";
        assert_eq!(dropped_quotes(&[english], Locale::Ko, &[bare]).len(), 1);
        let label = "settings-face-lost-as-is = Unverändert zeigen\n";
        let no_label = format!("{label}help-bare-2 = Wählen Sie „Gesicht zeigen“.\n");
        assert_eq!(quotation_problems(Locale::De, &[&no_label]).len(), 1);
        let nested = format!("{label}help-bare-2 = Wählen Sie „„Unverändert zeigen“.\n");
        assert_eq!(quotation_problems(Locale::De, &[&nested]).len(), 1);
        // German `help-bare-2` with and without its marks, against
        // English's.
        let english = "settings-face-lost-as-is = Show as is\nhelp-bare-2 = If \"Show as is\" is chosen in Settings, the picture is sent uncovered while no face is found.\n";
        let marked = format!(
            "{label}help-bare-2 = Ist in den Einstellungen „Unverändert zeigen“ ausgewählt, wird das Bild ohne Abdeckung gesendet, solange kein Gesicht gefunden wird.\n"
        );
        assert!(dropped_quotes(&[english], Locale::De, &[&marked]).is_empty());
        let unmarked = format!(
            "{label}help-bare-2 = Ist in den Einstellungen Unverändert zeigen ausgewählt, wird das Bild ohne Abdeckung gesendet, solange kein Gesicht gefunden wird.\n"
        );
        assert_eq!(
            dropped_quotes(&[english], Locale::De, &[&unmarked]).len(),
            1
        );
        // A language with no alert's word is not asked for one, and is still
        // asked for every label English quotes; one with a word is asked
        // for it.
        let english = "off = Off\nhelp = Choose \"Off\". A \"blocked\" alert.\n";
        let portuguese = "off = Nenhuma\nhelp = Escolha “Nenhuma”. Um aviso de bloqueio.\n";
        assert!(dropped_quotes(&[english], Locale::PtBr, &[portuguese]).is_empty());
        let bare = "off = Nenhuma\nhelp = Escolha Nenhuma. Um aviso de bloqueio.\n";
        assert_eq!(dropped_quotes(&[english], Locale::PtBr, &[bare]).len(), 1);
        let spanish = "off = Ninguna\nhelp = Elija “Ninguna”. Algo bloqueado.\n";
        assert_eq!(dropped_quotes(&[english], Locale::Es, &[spanish]).len(), 1);
    }

    /// The two set-up sentences that quote the macOS alert's word.
    const ALERT_SENTENCES: [&str; 2] = ["setup-install-body-15", "setup-install-body-14"];

    /// What is wrong with [`ALERT_SENTENCES`] in `values` under `marks`: a
    /// sentence that is missing, whose marks do not pair, that does not
    /// quote the alert's word where the language has one, or that quotes
    /// anything where it has none (English quotes nothing else there, so
    /// nothing may stand in the word's place).
    fn alert_problems(marks: &Quotes, values: &BTreeMap<String, Vec<String>>) -> Vec<String> {
        let mut problems = Vec::new();
        for id in ALERT_SENTENCES {
            let Some(texts) = values.get(id) else {
                problems.push(format!("{id}: missing"));
                continue;
            };
            for text in texts {
                let fits = match (quoted_pieces(text, marks), marks.alert_blocked) {
                    (Err(_), _) => false,
                    (Ok(pieces), Some(word)) => pieces.iter().any(|piece| piece == word),
                    (Ok(pieces), None) => pieces.is_empty(),
                };
                if !fits {
                    problems.push(format!("{id}: {text}"));
                }
            }
        }
        problems.dedup();
        problems
    }

    /// Where a language's macOS alert shows a word for "blocked", both set-up
    /// sentences quote it between that language's marks; where it shows
    /// none, they quote nothing.
    #[test]
    fn the_set_up_sentences_quote_the_alerts_word_where_the_system_shows_one() {
        let mut problems = Vec::new();
        for locale in Locale::SHIPPED {
            let values = values_by_id(locale, &[file_of(locale, "setup")]);
            let found = alert_problems(&quotes(locale), &values);
            problems.extend(found.into_iter().map(|p| format!("{locale:?} {p}")));
        }
        assert!(problems.is_empty(), "{problems:#?}");
        let with_word = Quotes {
            open: '"',
            close: '"',
            alert_blocked: Some("blocked"),
            platform: &[],
        };
        let without_word = Quotes {
            open: '«',
            close: '»',
            alert_blocked: None,
            platform: &["Installer"],
        };
        let sentences = |body: &str| {
            let source =
                format!("setup-install-body-15 = {body}\nsetup-install-body-14 = {body}\n");
            values_by_id(Locale::En, &[&source])
        };
        assert!(alert_problems(&with_word, &sentences("A \"blocked\" alert.")).is_empty());
        assert_eq!(
            alert_problems(&with_word, &sentences("A blocked alert.")).len(),
            2
        );
        assert!(alert_problems(&without_word, &sentences("Une alerte.")).is_empty());
        assert_eq!(
            alert_problems(&without_word, &sentences("Une « bloquée ».")).len(),
            2
        );
        assert_eq!(
            alert_problems(&without_word, &sentences("« Installer ».")).len(),
            2
        );
        assert_eq!(alert_problems(&with_word, &BTreeMap::new()).len(), 2);
        assert_eq!(
            alert_problems(&with_word, &sentences("A \"blocked\" \"alert.")).len(),
            2
        );
    }

    /// Each file of `files` (its name and its text) that holds a narrow
    /// no-break space (U+202F), which Apple writes before French marks: the
    /// window's line breaker takes it for whitespace and may break a line
    /// there, unlike U+00A0, so a line could begin with a closing mark or a
    /// colon.
    fn narrow_space_problems(files: &[(String, String)]) -> Vec<String> {
        files
            .iter()
            .filter(|(_, text)| text.contains('\u{202F}'))
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// No `.ftl` file of any directory under `i18n/` holds a narrow no-break
    /// space; the check fails a file that does.
    #[test]
    fn no_translation_holds_a_narrow_no_break_space() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../i18n");
        let files: Vec<(String, String)> = i18n_directories()
            .into_iter()
            .flat_map(|(dir, names)| names.into_iter().map(move |name| format!("{dir}/{name}")))
            .map(|path| {
                let text = std::fs::read_to_string(root.join(&path)).unwrap();
                (path, text)
            })
            .collect();
        assert!(
            files.len() >= Locale::SHIPPED.len() * 11,
            "{} files",
            files.len()
        );
        let problems = narrow_space_problems(&files);
        assert!(problems.is_empty(), "{problems:#?}");
        let fixture = [
            ("a.ftl".to_owned(), "a = «\u{202F}b\u{202F}»\n".to_owned()),
            ("b.ftl".to_owned(), "a = «\u{00A0}b\u{00A0}»\n".to_owned()),
        ];
        assert_eq!(narrow_space_problems(&fixture), ["a.ftl"]);
    }

    /// The labels the Windows sentences quote are the Settings strings they
    /// name, in each language. English and Korean quote exactly these, in
    /// the sentences' order (Korean's order differs); another language may
    /// quote more (every piece is a label, by the test above), so there the
    /// expected labels are among the quoted pieces as a multiset.
    #[test]
    fn the_windows_sentences_quote_the_settings_labels() {
        for locale in Locale::SHIPPED {
            let (strings, marks) = (Strings::new(locale), quotes(locale));
            let (as_is, off, blur) = (
                strings.label("settings-face-lost-as-is"),
                strings.label("controls-style-off"),
                strings.label("settings-face-lost-blur"),
            );
            let windows = match locale {
                Locale::Ko => vec![&as_is, &off, &off, &as_is, &blur],
                _ => vec![&as_is, &off, &off, &blur, &as_is],
            };
            for (id, expected) in [
                ("confirm-as-is-body-windows", vec![&blur]),
                ("help-bare-windows", windows),
            ] {
                let text = strings.label(id);
                let mut pieces = quoted_pieces(&text, &marks).unwrap_or_default();
                if matches!(locale, Locale::En | Locale::Ko) {
                    assert_eq!(
                        pieces.iter().collect::<Vec<_>>(),
                        expected,
                        "{locale:?} {id}"
                    );
                    continue;
                }
                for label in expected {
                    let at = pieces.iter().position(|piece| piece == label);
                    let at = at.unwrap_or_else(|| panic!("{locale:?} {id}: {label} in {text}"));
                    pieces.remove(at);
                }
            }
        }
    }

    /// The Windows sentences are drafts in both languages: the mark sits on
    /// the line above each, read from text with either line ending.
    #[test]
    fn the_windows_sentences_are_drafts_in_both_languages() {
        let messages = [
            (EN_SETTINGS, "en", "confirm-as-is-body-windows"),
            (KO_SETTINGS, "ko", "confirm-as-is-body-windows"),
            (EN_HELP, "en", "help-bare-windows"),
            (KO_HELP, "ko", "help-bare-windows"),
        ];
        for ending in ["\n", "\r\n"] {
            for (source, tag, id) in messages {
                let text = source.replace("\r\n", "\n").replace('\n', ending);
                assert!(marked_draft(&text, id), "{tag} {id} {ending:?}");
            }
        }
    }

    /// ui-spec section 4's row "Garim Camera cannot be fed": the Korean is
    /// the accepted text, the English a draft.
    #[test]
    fn the_not_connected_strings_are_marked_as_the_spec_has_them() {
        for id in ["state-badge-not-connected", "state-strip-not-feeding"] {
            assert!(marked_draft(EN_STATE, id), "{id}");
            assert!(!marked_draft(KO_STATE, id), "{id}");
        }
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
        let tags = system(&["qaa-QA", "ko"]);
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
            resolve(LanguageChoice::System, &system(&["qaa"])),
            Locale::En
        );
        assert_eq!(resolve(LanguageChoice::System, &[]), Locale::En);
    }

    /// `qaa` (the start of ISO 639's range reserved for local use) is the
    /// tests' language that Garim does not ship: it parses, and no shipped
    /// language has its tag, whatever is added to Garim later.
    #[test]
    fn the_tests_unshipped_language_parses_and_is_not_shipped() {
        assert!("qaa".parse::<LanguageIdentifier>().is_ok());
        assert!("qaa-QA".parse::<LanguageIdentifier>().is_ok());
        assert_eq!(Locale::from_tag("qaa"), None);
    }

    /// Each language the system lists first among the shipped ones is
    /// chosen, whatever its region, and English stays the fallback.
    #[test]
    fn resolve_finds_each_shipped_language_and_falls_back_to_english() {
        for locale in Locale::SHIPPED {
            let tag = locale.tag();
            let tags = system(&["qaa", tag]);
            assert_eq!(resolve(LanguageChoice::System, &tags), locale, "{tag}");
            let fixed = LanguageChoice::fixed(locale).unwrap();
            assert_eq!(resolve(fixed, &system(&["qaa"])), locale, "{tag}");
        }
        let tags = system(&["en-GB", "ko"]);
        assert_eq!(resolve(LanguageChoice::System, &tags), Locale::En);
    }

    /// Between two shipped languages neither of which is English, the one
    /// the system lists first wins, whatever the order of `SHIPPED`; a tag
    /// in upper case is read as its language.
    #[test]
    fn resolve_keeps_the_systems_order_between_shipped_languages() {
        let cases = [
            (system(&["ko", "de"]), Locale::Ko),
            (system(&["de-AT", "ko-KR"]), Locale::De),
            (system(&["DE"]), Locale::De),
        ];
        for (tags, expected) in cases {
            assert_eq!(resolve(LanguageChoice::System, &tags), expected, "{tags:?}");
        }
    }

    /// A German system gets German whatever its region or form, and a
    /// stored German wins over the system.
    #[test]
    fn resolve_finds_german_for_its_regions() {
        for tag in ["de", "de-AT", "de-CH", "de_DE.UTF-8", "de-Latn-DE"] {
            let tags = system(&[tag]);
            assert_eq!(resolve(LanguageChoice::System, &tags), Locale::De, "{tag}");
        }
        let tags = system(&["qaa", "de"]);
        assert_eq!(resolve(LanguageChoice::System, &tags), Locale::De);
        let tags = system(&["en-GB", "de"]);
        assert_eq!(resolve(LanguageChoice::System, &tags), Locale::En);
        for tags in [system(&["ko-KR"]), system(&["en-US"]), Vec::new()] {
            assert_eq!(resolve(LanguageChoice::De, &tags), Locale::De, "{tags:?}");
        }
    }

    /// A French, Spanish or Portuguese system gets that language whatever
    /// its region or form: Brazilian Portuguese is the one Portuguese Garim
    /// ships, so a Portuguese system of any region gets it. Between it and
    /// another shipped language the system's order decides.
    #[test]
    fn resolve_finds_french_spanish_and_portuguese_for_their_regions() {
        let cases = [
            (Locale::Fr, &["fr", "fr-CA", "fr-BE", "fr_FR.UTF-8"][..]),
            (Locale::Es, &["es", "es-ES", "es-MX", "es-419", "es-US"][..]),
            (
                Locale::PtBr,
                &["pt-BR", "pt", "pt-PT", "pt-AO", "pt_BR.UTF-8"][..],
            ),
        ];
        for (expected, tags) in cases {
            for tag in tags {
                let found = resolve(LanguageChoice::System, &system(&[tag]));
                assert_eq!(found, expected, "{tag}");
            }
        }
        let tags = system(&["pt-PT", "de"]);
        assert_eq!(resolve(LanguageChoice::System, &tags), Locale::PtBr);
        let tags = system(&["de", "pt-PT"]);
        assert_eq!(resolve(LanguageChoice::System, &tags), Locale::De);
    }

    /// A Polish, Turkish or Indonesian system gets that language whatever
    /// its region or form. The old code `in` (deprecated in the IANA
    /// language subtag registry, its preferred value `id`) is not read as
    /// Indonesian: it is skipped as any unknown tag is, so the next language
    /// decides.
    #[test]
    fn resolve_finds_polish_turkish_and_indonesian() {
        let cases = [
            (Locale::Pl, &["pl", "pl-PL"][..]),
            (Locale::Tr, &["tr", "tr-TR", "tr-CY"][..]),
            (Locale::Id, &["id", "id-ID", "id_ID.UTF-8"][..]),
        ];
        for (expected, tags) in cases {
            for tag in tags {
                let found = resolve(LanguageChoice::System, &system(&[tag]));
                assert_eq!(found, expected, "{tag}");
            }
        }
        let tags = system(&["in"]);
        assert_eq!(resolve(LanguageChoice::System, &tags), Locale::En);
        let tags = system(&["in-ID", "pl"]);
        assert_eq!(resolve(LanguageChoice::System, &tags), Locale::Pl);
    }

    /// A Russian or Ukrainian system gets that language whatever its
    /// region or form, and between the two the system's order decides. A
    /// neighbouring language Garim does not ship (Belarusian, Kazakh,
    /// Bulgarian) is skipped, never served by another language: the next
    /// language the system lists decides, or English.
    #[test]
    fn resolve_finds_russian_and_ukrainian() {
        let cases: [(&[&str], Locale); 15] = [
            (&["ru"], Locale::Ru),
            (&["ru-RU"], Locale::Ru),
            (&["ru-UA"], Locale::Ru),
            (&["ru-KZ"], Locale::Ru),
            (&["ru-BY"], Locale::Ru),
            (&["ru_RU.UTF-8"], Locale::Ru),
            (&["uk"], Locale::Uk),
            (&["uk-UA"], Locale::Uk),
            (&["uk-UA", "ru-UA"], Locale::Uk),
            (&["ru-UA", "uk-UA"], Locale::Ru),
            (&["be"], Locale::En),
            (&["kk"], Locale::En),
            (&["bg"], Locale::En),
            (&["be", "uk"], Locale::Uk),
            (&["be-BY", "ru-BY"], Locale::Ru),
        ];
        for (tags, expected) in cases {
            let found = resolve(LanguageChoice::System, &system(tags));
            assert_eq!(found, expected, "{tags:?}");
        }
    }

    /// A Japanese system gets Japanese whether it names the language alone,
    /// with its region, or as a POSIX locale; after a language Garim does
    /// not ship, Japanese is the one served.
    #[test]
    fn resolve_finds_japanese() {
        let cases: [(&[&str], Locale); 4] = [
            (&["ja"], Locale::Ja),
            (&["ja-JP"], Locale::Ja),
            (&["ja_JP.UTF-8"], Locale::Ja),
            (&["qaa", "ja-JP"], Locale::Ja),
        ];
        for (tags, expected) in cases {
            let found = resolve(LanguageChoice::System, &system(tags));
            assert_eq!(found, expected, "{tags:?}");
        }
    }

    /// Every language but the pseudo locale is shipped, once, and its tag
    /// and its choice lead back to it.
    #[test]
    fn shipped_holds_every_language_but_pseudo_once() {
        let must_ship = |locale: Locale| match locale {
            Locale::En
            | Locale::Ko
            | Locale::De
            | Locale::Fr
            | Locale::Es
            | Locale::PtBr
            | Locale::Pl
            | Locale::Tr
            | Locale::Id
            | Locale::Ru
            | Locale::Uk
            | Locale::Ja => true,
            Locale::Pseudo => false,
        };
        // Every variant by hand: `must_ship` cannot be left incomplete, and
        // the array is held to `SHIPPED` below, so a variant missing from
        // either is noticed.
        let every = [
            Locale::De,
            Locale::En,
            Locale::Es,
            Locale::Fr,
            Locale::PtBr,
            Locale::Ko,
            Locale::Pl,
            Locale::Tr,
            Locale::Id,
            Locale::Ru,
            Locale::Uk,
            Locale::Ja,
            Locale::Pseudo,
        ];
        for locale in every {
            let count = Locale::SHIPPED.iter().filter(|l| **l == locale).count();
            assert_eq!(count, usize::from(must_ship(locale)), "{locale:?}");
        }
        for locale in Locale::SHIPPED {
            assert!(every.contains(&locale), "{locale:?} is not in the array");
        }
        assert_eq!(every.len(), Locale::SHIPPED.len() + 1);
        for locale in Locale::SHIPPED {
            assert_eq!(Locale::from_tag(locale.tag()), Some(locale));
            let choice = LanguageChoice::fixed(locale);
            assert_eq!(choice.and_then(LanguageChoice::locale), Some(locale));
        }
        assert_eq!(Locale::from_tag(Locale::Pseudo.tag()), None);
        assert_eq!(LanguageChoice::fixed(Locale::Pseudo), None);
        assert_eq!(LanguageChoice::System.locale(), None);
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

    /// `main` passes the stored choice and the system's languages: a
    /// stored language wins over the system's, and 시스템 언어 따르기
    /// follows the system's list.
    #[test]
    fn the_stored_language_decides_the_locale_at_start() {
        for (tags, followed) in [
            (system(&["ko-KR", "en-US"]), Locale::Ko),
            (system(&["en-US", "ko-KR"]), Locale::En),
            (system(&["qaa-QA"]), Locale::En),
            (Vec::new(), Locale::En),
        ] {
            for (stored, expected) in [
                (LanguageChoice::System, followed),
                (LanguageChoice::En, Locale::En),
                (LanguageChoice::Ko, Locale::Ko),
            ] {
                assert_eq!(resolve(stored, &tags), expected, "{stored:?} {tags:?}");
            }
        }
        assert_eq!(LanguageChoice::default(), LanguageChoice::System);
    }

    const LANGUAGE_NAMES: [(&str, &str); 12] = [
        ("language-name-de", "Deutsch"),
        ("language-name-en", "English"),
        ("language-name-es", "Español"),
        ("language-name-fr", "Français"),
        ("language-name-id", "Bahasa Indonesia"),
        ("language-name-ja", "日本語"),
        ("language-name-ko", "한국어"),
        ("language-name-pl", "Polski"),
        ("language-name-pt-br", "Português (Brasil)"),
        ("language-name-ru", "Русский"),
        ("language-name-tr", "Türkçe"),
        ("language-name-uk", "Українська"),
    ];

    /// Each language is named in its own language whatever the window's
    /// language, so every language's file holds the same text for each name. The
    /// pseudo locale is left out on purpose: it is `en` through a
    /// transform, so its names are accented like every other string.
    #[test]
    fn language_names_are_the_same_in_every_language() {
        for (id, name) in LANGUAGE_NAMES {
            let in_files: Vec<(&str, &str)> = Locale::SHIPPED
                .iter()
                .flat_map(|locale| file_of(*locale, "settings").lines())
                .filter(|line| scanned_id(line) == Some(id))
                .filter_map(|line| line.split_once('='))
                .map(|(key, text)| (key.trim(), text.trim()))
                .collect();
            assert_eq!(in_files, vec![(id, name); Locale::SHIPPED.len()], "{id}");
            for locale in Locale::SHIPPED {
                assert_eq!(Strings::new(locale).label(id), name, "{locale:?} {id}");
            }
        }
        let ids: Vec<&str> = LANGUAGE_NAMES.iter().map(|(id, _)| *id).collect();
        let mut endonyms: Vec<&str> = Locale::SHIPPED.map(Locale::endonym_id).to_vec();
        endonyms.sort_unstable();
        assert_eq!(ids, endonyms);
    }

    /// What is wrong with one language's own name as each shipped
    /// language's file gives it: names that differ, or a first letter in
    /// lower case where it has case.
    fn endonym_problem(names: &[String]) -> Option<String> {
        let first = names.first()?;
        let differs = names.iter().any(|name| name != first);
        let lower = first.chars().next().is_some_and(char::is_lowercase);
        (differs || lower).then(|| format!("{names:?}"))
    }

    /// Each language's own name is the same text in every language and
    /// begins with a capital where its script has case, and the Language
    /// select's order, `Locale::SHIPPED`'s, is the names' code-point order.
    #[test]
    fn the_endonyms_are_the_same_in_every_language_and_capitalised() {
        let bundles: Vec<Strings> = Locale::SHIPPED.map(Strings::new).into();
        let mut problems = Vec::new();
        for locale in Locale::SHIPPED {
            let id = locale.endonym_id();
            let names: Vec<String> = bundles.iter().map(|strings| strings.label(id)).collect();
            problems.extend(endonym_problem(&names).map(|problem| format!("{id}: {problem}")));
        }
        assert!(problems.is_empty(), "{problems:#?}");
        let english = Strings::new(Locale::En);
        let names = Locale::SHIPPED.map(|locale| english.label(locale.endonym_id()));
        assert!(names.is_sorted(), "{names:?}");
    }

    /// The name check fails a lower-case name and a name one file spells
    /// otherwise.
    #[test]
    fn the_endonym_check_fails_a_lower_case_or_differing_name() {
        let names = |list: &[&str]| {
            list.iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(endonym_problem(&names(&["Deutsch", "Deutsch"])), None);
        assert_eq!(endonym_problem(&names(&["한국어", "한국어"])), None);
        assert!(endonym_problem(&names(&["deutsch", "deutsch"])).is_some());
        assert!(endonym_problem(&names(&["Deutsch", "deutsch"])).is_some());
    }

    /// 시스템 언어 따르기 is ui-spec 7's Korean and carries no draft mark;
    /// the note's Korean is not ui-spec's and is a draft. The group's title
    /// is the English word "Language" in every locale, accepted text with
    /// no mark in either file, as the languages' own names are. Every other
    /// English line of them is a draft. The languages' names are names,
    /// not wording: no mark in either file.
    #[test]
    fn the_language_strings_are_marked_as_their_source_has_them() {
        let korean = Strings::new(Locale::Ko);
        assert_eq!(
            korean.label("settings-language-system"),
            "시스템 언어 따르기"
        );
        assert!(!marked_draft(KO_SETTINGS, "settings-language-system"));
        for locale in Locale::SHIPPED {
            let title = Strings::new(locale).label("settings-language");
            assert_eq!(title, "Language", "{locale:?}");
        }
        assert!(!marked_draft(KO_SETTINGS, "settings-language"), "ko");
        assert!(!marked_draft(EN_SETTINGS, "settings-language"), "en");
        assert_eq!(
            korean.label("settings-language-note"),
            "다음에 가림을 열 때 바뀌어요."
        );
        assert!(marked_draft(KO_SETTINGS, "settings-language-note"));
        for id in ["settings-language-system", "settings-language-note"] {
            assert!(marked_draft(EN_SETTINGS, id), "en {id} is not marked");
        }
        for (id, _) in LANGUAGE_NAMES {
            assert!(!marked_draft(EN_SETTINGS, id), "en {id}");
            assert!(!marked_draft(KO_SETTINGS, id), "ko {id}");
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
        let fallback = format_in(&korean.english, "state-badge-resting", &[], "macos");
        assert_eq!(fallback.as_deref(), Some("Resting"));
    }

    #[test]
    fn an_id_missing_in_korean_falls_back_to_english() {
        let strings = Strings::from_sources(
            Locale::Ko,
            SYSTEM,
            &["only-here = 한국어\n"],
            &["missing = English\n"],
        );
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
        for locale in Locale::SHIPPED {
            let text = Strings::new(locale).text(&covered_with_app().badge);
            assert!(!text.contains(marks), "{locale:?}: {text:?}");
        }
    }

    // The pseudo-locale (Android's checks, P5).

    /// Every state message as the window formats it, through `text` and
    /// `label`, keyed by id; panics unless every id of `STATE_IDS` is seen.
    fn every_state_text(strings: &Strings) -> BTreeMap<&'static str, String> {
        let mut texts = BTreeMap::new();
        texts.insert(STRIP_CLOSE_ID, strings.label(STRIP_CLOSE_ID));
        for view in one_view_per_row() {
            texts.insert(view.badge.id(), strings.text(&view.badge));
            match view.picture {
                Picture::Preview { strip } | Picture::Nothing { strip } => {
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

    /// `text` is `source` pseudo-localised as one bracketed unit: accented
    /// throughout (an app's name aside) and about 30 % longer.
    fn assert_one_pseudo_unit(id: &str, text: &str, source: &str) {
        let inner = text
            .strip_prefix('[')
            .and_then(|t| t.strip_suffix(']'))
            .unwrap_or_else(|| panic!("{id}: not one bracketed unit: {text}"));
        assert!(!inner.contains(['[', ']']), "{id}: {text}");
        let outside_app = inner.replace("Zoom", "").replace(CAMERA_NAME, "");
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

    #[test]
    fn every_state_string_is_pseudo_localised_as_one_unit() {
        // Every system, so each variant of a per-system message is checked.
        for system in SYSTEMS {
            let pseudo = every_state_text(&Strings::for_system(Locale::Pseudo, system));
            let english = every_state_text(&Strings::for_system(Locale::En, system));
            for ((id, text), (_, source)) in pseudo.iter().zip(&english) {
                assert_one_pseudo_unit(id, text, source);
            }
        }
    }

    #[test]
    fn every_start_string_is_pseudo_localised_as_one_unit() {
        let pseudo = Strings::new(Locale::Pseudo);
        let english = Strings::new(Locale::En);
        for id in START_IDS {
            let source = english.label(id);
            assert_ne!(source, *id, "{id} is missing in en");
            assert_one_pseudo_unit(id, &pseudo.label(id), &source);
        }
    }

    #[test]
    fn every_window_string_is_pseudo_localised_as_one_unit() {
        let pseudo = Strings::new(Locale::Pseudo);
        let english = Strings::new(Locale::En);
        for id in WINDOW_IDS {
            let source = english.label(id);
            assert_ne!(source, *id, "{id} is missing in en");
            assert_one_pseudo_unit(id, &pseudo.label(id), &source);
        }
    }

    #[test]
    fn every_tray_string_is_pseudo_localised_as_one_unit() {
        let pseudo = Strings::new(Locale::Pseudo);
        let english = Strings::new(Locale::En);
        for id in TRAY_IDS {
            let app = takes_app(id).then_some("Zoom");
            let source = english.format(id, app);
            assert_ne!(source, *id, "{id} is missing in en");
            assert_one_pseudo_unit(id, &pseudo.format(id, app), &source);
        }
    }

    #[test]
    fn every_controls_string_is_pseudo_localised_as_one_unit() {
        let pseudo = Strings::new(Locale::Pseudo);
        let english = Strings::new(Locale::En);
        for id in CONTROLS_IDS {
            let source = english.label(id);
            assert_ne!(source, *id, "{id} is missing in en");
            assert_one_pseudo_unit(id, &pseudo.label(id), &source);
        }
    }

    #[test]
    fn every_help_string_is_pseudo_localised_as_one_unit() {
        let pseudo = Strings::new(Locale::Pseudo);
        let english = Strings::new(Locale::En);
        for id in HELP_IDS {
            let source = english.label(id);
            assert_ne!(source, *id, "{id} is missing in en");
            assert_one_pseudo_unit(id, &pseudo.label(id), &source);
        }
    }

    #[test]
    fn every_setup_string_is_pseudo_localised_as_one_unit() {
        let pseudo = Strings::new(Locale::Pseudo);
        let english = Strings::new(Locale::En);
        for id in SETUP_IDS {
            let source = english.label(id);
            assert_ne!(source, *id, "{id} is missing in en");
            assert_one_pseudo_unit(id, &pseudo.label(id), &source);
        }
    }

    /// The setup strings, character for character (the Korean particles
    /// after "Garim Camera", "가림" and "Mac" included). The Korean of
    /// `SETUP_KOREAN_APPROVED` is the maintainer's text and
    /// carries no draft mark, not even above the comment over its entry
    /// (Fluent attaches the whole comment run to the entry); every other
    /// line, in both files, is a draft with its mark directly above it.
    /// Read by lines, so LF and CRLF alike.
    #[test]
    fn the_setup_strings_are_exact_and_marked_as_the_maintainer_left_them() {
        for id in SETUP_KOREAN_APPROVED {
            assert!(SETUP_IDS.contains(&id), "{id}");
        }
        let fr2 = "# draft (FR-2): not yet confirmed by the maintainer";
        let fr3 = "# draft (FR-3): not yet confirmed by the maintainer";
        let expected = SETUP_ACCESS_TEXTS
            .iter()
            .map(|row| (row, fr2))
            .chain(SETUP_GARIM_CAMERA_TEXTS.iter().map(|row| (row, fr3)));
        let (english, korean) = (Strings::new(Locale::En), Strings::new(Locale::Ko));
        let mut ids = Vec::new();
        for (&(id, en, ko), mark) in expected {
            ids.push(id);
            assert_eq!(english.label(id), en, "{id}");
            assert_eq!(korean.label(id), ko, "{id}");
            for (source, is_korean) in [(EN_SETUP, false), (KO_SETUP, true)] {
                let lines: Vec<&str> = source
                    .lines()
                    .map(|line| line.trim_end_matches('\r'))
                    .collect();
                let at = lines.iter().position(|line| scanned_id(line) == Some(id));
                let at = at.unwrap_or_else(|| panic!("{id} missing"));
                if is_korean && SETUP_KOREAN_APPROVED.contains(&id) {
                    let mut comments = lines[..at]
                        .iter()
                        .rev()
                        .take_while(|line| line.starts_with('#'));
                    assert!(
                        !comments.any(|line| line.starts_with("# draft")),
                        "{id} is approved in ko and keeps a draft mark"
                    );
                } else {
                    assert!(at > 0 && lines[at - 1] == mark, "{id}");
                }
            }
        }
        assert_eq!(ids, SETUP_IDS);
    }

    /// The setup ids whose Korean the maintainer approved: the first five on
    /// 2026-12-09, three of the restart's and the waiting frame's two on
    /// 2026-12-10.
    const SETUP_KOREAN_APPROVED: [&str; 10] = [
        "setup-access-title",
        "setup-access-body",
        "setup-access-button",
        "setup-checking",
        "setup-checking-update",
        "setup-install-title",
        "setup-install-body-15",
        "setup-restart-garim-body",
        "setup-restart",
        "setup-restart-failed-body",
    ];

    /// The access step's strings: id, English, Korean.
    const SETUP_ACCESS_TEXTS: [(&str, &str, &str); 3] = [
        (
            "setup-access-title",
            "Allow camera access",
            "카메라 사용을 허용해 주세요",
        ),
        (
            "setup-access-body",
            "Then Garim puts a mask on your face on screen.",
            "허용하면 영상 속 얼굴에 마스크를 씌워 드려요.",
        ),
        ("setup-access-button", "Get started", "시작하기"),
    ];

    /// The progress, the checking frame and the Garim Camera step's
    /// strings: id, English, Korean.
    const SETUP_GARIM_CAMERA_TEXTS: [(&str, &str, &str); 36] = [
        ("setup-step-1", "Step 1", "1단계"),
        ("setup-step-2", "Step 2", "2단계"),
        ("setup-progress-1", "Step 1 of 2", "2단계 중 1단계"),
        ("setup-progress-2", "Step 2 of 2", "2단계 중 2단계"),
        (
            "setup-checking",
            "Getting Garim Camera ready. One moment.",
            "Garim Camera를 준비하고 있어요. 잠시만 기다려 주세요.",
        ),
        (
            "setup-checking-update",
            "Finishing the update. One moment.",
            "업데이트를 마무리하고 있어요. 잠시만 기다려 주세요.",
        ),
        (
            "setup-install-title",
            "No need to put on a mask yourself",
            "이제 마스크를 직접 쓰지 않아도 돼요",
        ),
        (
            "setup-install-body-15",
            "First, install Garim Camera. Turn it on in System Settings > General > Login Items & Extensions > Camera Extensions to finish. A \"blocked\" alert is fine.",
            "먼저 Garim Camera를 설치해 주세요. 시스템 설정의 일반 > 로그인 항목 및 확장 프로그램 > 카메라 확장 프로그램에서 Garim Camera를 켜면 설치가 끝나요. '차단됨' 알림이 떠도 괜찮아요.",
        ),
        (
            "setup-install-body-14",
            "First, install Garim Camera. Allow it in System Settings > Privacy & Security > Security to finish. A \"blocked\" alert is fine.",
            "먼저 Garim Camera를 설치해 주세요. 시스템 설정의 개인정보 보호 및 보안 > 보안에서 Garim Camera를 허용하면 설치가 끝나요. '차단됨' 알림이 떠도 괜찮아요.",
        ),
        (
            "setup-open-settings",
            "Open System Settings",
            "시스템 설정 열기",
        ),
        (
            "setup-switch-on-title",
            "Garim Camera is still off",
            "Garim Camera가 아직 꺼져 있어요",
        ),
        (
            "setup-switch-on-body-15",
            "Turn it on in System Settings > General > Login Items & Extensions > Camera Extensions.",
            "시스템 설정의 일반 > 로그인 항목 및 확장 프로그램 > 카메라 확장 프로그램에서 켜 주세요.",
        ),
        (
            "setup-switch-on-body-14",
            "Allow it in System Settings > Privacy & Security > Security.",
            "시스템 설정의 개인정보 보호 및 보안 > 보안에서 허용해 주세요.",
        ),
        (
            "setup-restart-garim-title",
            "Restart Garim",
            "가림을 다시 시작해 주세요",
        ),
        (
            "setup-restart-garim-body",
            "Garim Camera is on. Restart Garim to finish.",
            "Garim Camera는 켜졌어요. 가림을 다시 시작하면 돼요.",
        ),
        ("setup-restart", "Restart", "다시 시작"),
        (
            "setup-still-missing-title",
            "Garim still can't find Garim Camera",
            "Garim Camera를 아직 찾지 못했어요",
        ),
        (
            "setup-still-missing-body",
            "Garim restarted. Turn Garim Camera off and on again in System Settings.",
            "가림을 다시 시작했어요. 시스템 설정에서 Garim Camera를 껐다가 다시 켜 주세요.",
        ),
        (
            "setup-reopen-title",
            "Quit Garim and open it again",
            "가림을 종료한 뒤 다시 열어 주세요",
        ),
        (
            "setup-reopen-body",
            "If Garim Camera is still not found, restart your Mac.",
            "그래도 Garim Camera를 찾지 못하면 Mac을 다시 시작해 주세요.",
        ),
        (
            "setup-reopen-body-14",
            "Quit Garim and open it again. If it is still not found, restart your Mac.",
            "가림을 종료한 뒤 다시 열어 주세요. 그래도 찾지 못하면 Mac을 다시 시작해 주세요.",
        ),
        (
            "setup-restart-failed-body",
            "Garim could not restart itself. Quit Garim and open it again.",
            "가림을 다시 시작하지 못했어요. 가림을 종료한 뒤 다시 열어 주세요.",
        ),
        ("setup-quit", "Quit Garim", "가림 종료"),
        (
            "setup-restart-mac-title",
            "Restart your Mac",
            "Mac을 다시 시작해 주세요",
        ),
        (
            "setup-restart-mac-body",
            "Garim Camera finishes installing after a restart.",
            "다시 시작하면 Garim Camera 설치가 끝나요.",
        ),
        (
            "setup-move-title",
            "Move Garim to the Applications folder",
            "가림을 응용 프로그램 폴더로 옮겨 주세요",
        ),
        (
            "setup-move-body",
            "Then open Garim again to install Garim Camera.",
            "옮긴 뒤 가림을 다시 열면 Garim Camera를 설치할 수 있어요.",
        ),
        (
            "setup-blocked-title",
            "Garim Camera can't be installed on this Mac",
            "이 Mac에서는 설치할 수 없어요",
        ),
        (
            "setup-blocked-body",
            "An administrator has blocked it.",
            "관리자가 Garim Camera 설치를 막아 두었어요.",
        ),
        (
            "setup-failed-title",
            "Couldn't install Garim Camera",
            "Garim Camera를 설치하지 못했어요",
        ),
        (
            "setup-failed-body",
            "If trying again doesn't help, install Garim again.",
            "다시 시도해도 안 되면 가림을 다시 설치해 주세요.",
        ),
        ("setup-try-again", "Try again", "다시 시도"),
        (
            "setup-finding-title",
            "Finding Garim Camera",
            "Garim Camera를 찾고 있어요",
        ),
        (
            "setup-finding-body",
            "Garim Camera is on. Give Garim a moment to find it.",
            "Garim Camera가 켜졌어요. 가림이 찾을 때까지 잠시만 기다려 주세요.",
        ),
        (
            "setup-unreadable-title",
            "Couldn't check Garim Camera",
            "Garim Camera의 상태를 확인하지 못했어요",
        ),
        (
            "setup-unreadable-body",
            "Try again in a moment.",
            "잠시 뒤에 다시 시도해 주세요.",
        ),
    ];

    #[test]
    fn the_app_name_is_not_transformed() {
        let pseudo = Strings::new(Locale::Pseudo);
        let text = pseudo.text(&covered_with_app().badge);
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
