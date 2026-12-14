// SPDX-License-Identifier: GPL-3.0-or-later
//! The body of the Settings screen, which replaces the main view in the
//! same window under a top bar with a back button (`docs/ui-spec.md`
//! section 7): a scrolling list of 영상에서 얼굴을 못 찾을 때, 가리는 범위,
//! 언어, 자동 업데이트 (where the system offers the automatic update check)
//! and four information rows: three that open a screen of their own
//! (가림을 만든 이유, 만든이, 버전) and 오픈소스 라이선스, text only, with the
//! licence note and the copyright line under it. The other rows of
//! ui-spec 7 come with later steps.
//!
//! Invariants:
//! - 언어 applies at the next start (Signal, Firefox and OBS also ask for
//!   a restart): a choice is stored and changes no string of the running
//!   window; a note says so while the stored choice gives another locale
//!   than this run's.
//! - While a bare face is sent or may be held by a reader, the state
//!   table's warning for it is shown under the top bar on this screen too,
//!   as a strip of the window's floating surface with no close button
//!   (ui-spec 6; ADR-0004): the main view, which says it there, is not on
//!   screen.
//! - Nothing here reads the keeper: the caller passes the formatted
//!   sentence and the settings to show.
//! - Nothing here stores a choice: the view returns it. 그대로 보여주기,
//!   the one option that sends a bare face, is never returned as a choice
//!   and never shown as chosen until it is stored; it is returned as a
//!   question for the caller to ask (ADR-0004: the user's setting decides,
//!   and only on purpose).
//! - Each radio setting is one [`group::group_asking`] (one Tab stop, arrows
//!   choose, ui-spec 8) over whole rows, driven by its slice of options:
//!   nothing assumes how many there are or where one sits.
//! - The language group is a select ([`select`]) under a globe and the title "Language",
//!   the English word in every locale; each language is named in itself.
//!   The title is a `Label` node that labels the select, tagged `en` where
//!   the window is not English, and each entry carries its language where
//!   it is not the window's. The select acts only while no dialog is open.
//! - Sizes and colours are `design/components.css`'s (`.list-header`,
//!   `.row`, `.detail`, `.suffix`, `.note`, `.radiomark`) through
//!   [`tokens`]; text wraps to the window's width and never widens it.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use egui::TextWrapMode;
use egui::accesskit::{Live, Role};
use egui::{
    Color32, Context, CornerRadius, FontSelection, Galley, Id, Margin, Painter, Pos2, Rect, Sense,
    Stroke, Ui, WidgetInfo, WidgetText, pos2, vec2,
};
use garim_core::{CoverMargin, Covering};

use crate::i18n::{LanguageChoice, Locale, Strings, resolve};
use crate::keeper::{CameraChoice, CameraList};
use crate::settings::{AutoUpdate, FaceLost, UserSettings};
use crate::theme::fonts;
use crate::theme::tokens::{self, Palette, TextToken, radius, size, space};
use crate::view_model::{self, CameraItems};
use crate::window::group::{self, Item, ItemLook, focus_ring};
use crate::window::icons::{self, Icon};
use crate::window::info_view;
use crate::window::select::{Entry, select, vanished};

const WRAP: TextWrapMode = TextWrapMode::Wrap;
const CUT: TextWrapMode = TextWrapMode::Truncate;

/// The screen's title in the top bar.
pub(crate) const TITLE_ID: &str = "settings-title";

/// The identifiers of `settings.ftl` that take a camera's name as `$name`
/// ([`Strings::with_camera_name`]); with [`SETTINGS_IDS`], every
/// identifier of the file.
#[cfg(test)]
pub(crate) const SETTINGS_NAME_IDS: &[&str] = &[CAMERA_DEFAULT_NAMED_ID, CAMERA_ABSENT_ID];

/// The identifiers of `settings.ftl` that take no argument, for the tests
/// that hold the files and the code to the same list; those that take a
/// camera's name are [`SETTINGS_NAME_IDS`].
#[cfg(test)]
pub(crate) const SETTINGS_IDS: &[&str] = &[
    TITLE_ID,
    CAMERA_ID,
    CAMERA_DEFAULT_ID,
    CAMERA_NOTE_ID,
    FACE_LOST_ID,
    FACE_LOST[0].label_id,
    FACE_LOST[1].label_id,
    FACE_LOST[2].label_id,
    FACE_LOST[3].label_id,
    FACE_LOST_OFF_NOTE_ID,
    BLUR_DETAIL_ID,
    COVER_DETAIL_ID,
    FREEZE_DETAIL_ID,
    AS_IS_DETAIL_ID,
    CONFIRM_TITLE_ID,
    CONFIRM_BODY_ID,
    CONFIRM_KEEP_ID,
    CONFIRM_SHOW_ID,
    MARGIN_ID,
    MARGINS[0].label_id,
    MARGINS[1].label_id,
    MARGINS[2].label_id,
    LANGUAGE_ID,
    LANGUAGES[0].label_id,
    LANGUAGES[1].label_id,
    LANGUAGES[2].label_id,
    LANGUAGE_NOTE_ID,
    AUTO_UPDATE_ID,
    AUTO_UPDATES[0].label_id,
    AUTO_UPDATES[1].label_id,
    STORY_ID,
];

const CAMERA_ID: &str = "settings-camera";
const CAMERA_DEFAULT_ID: &str = "settings-camera-default";
/// Takes the resolved camera's label as `$name`.
const CAMERA_DEFAULT_NAMED_ID: &str = "settings-camera-default-named";
/// Takes the absent camera's stored name as `$name`.
const CAMERA_ABSENT_ID: &str = "settings-camera-absent";
const CAMERA_NOTE_ID: &str = "settings-camera-note-in-use";
const FACE_LOST_ID: &str = "settings-face-lost";
/// Under the face-lost rows while covering is off: the setting is kept and
/// used again once covering is on.
const FACE_LOST_OFF_NOTE_ID: &str = "settings-face-lost-off-note";
const BLUR_DETAIL_ID: &str = "settings-blur-detail";
const COVER_DETAIL_ID: &str = "settings-cover-detail";
const AS_IS_DETAIL_ID: &str = "settings-as-is-detail";
const FREEZE_DETAIL_ID: &str = "settings-freeze-detail";
const MARGIN_ID: &str = "settings-margin";
const LANGUAGE_ID: &str = "settings-language";
const LANGUAGE_NOTE_ID: &str = "settings-language-note";
const AUTO_UPDATE_ID: &str = "settings-auto-update";
/// The 가림을 만든 이유 row's name and the title of the screen it opens.
pub(crate) const STORY_ID: &str = "settings-story";

/// The confirmation shown before 그대로 보여주기 is stored: its title, its
/// sentence, the button that keeps the cover and the one that stores it.
pub(crate) const CONFIRM_TITLE_ID: &str = "confirm-as-is-title";
pub(crate) const CONFIRM_BODY_ID: &str = "confirm-as-is-body";
pub(crate) const CONFIRM_KEEP_ID: &str = "confirm-as-is-keep";
pub(crate) const CONFIRM_SHOW_ID: &str = "confirm-as-is-show";

/// One option of a radio setting: the value it stores, its name, whether
/// choosing it asks the user first, and a line shown under its name.
pub(crate) struct Choice<T> {
    pub(crate) value: T,
    pub(crate) label_id: &'static str,
    pub(crate) asks_first: bool,
    pub(crate) detail_id: Option<&'static str>,
}

/// 영상에서 얼굴을 못 찾을 때, in ui-spec 7's order, 마지막 장면에서 멈추기
/// before 그대로 보여주기 so the one option that asks stays last. Only the
/// option that sends a bare face asks first (Signal and Firefox ask only
/// before a setting that lowers a protection); every option carries a line
/// of one or two rows under its name.
pub(crate) const FACE_LOST: &[Choice<FaceLost>] = &[
    Choice {
        value: FaceLost::Blur,
        label_id: "settings-face-lost-blur",
        asks_first: false,
        detail_id: Some(BLUR_DETAIL_ID),
    },
    Choice {
        value: FaceLost::Cover,
        label_id: "settings-face-lost-cover",
        asks_first: false,
        detail_id: Some(COVER_DETAIL_ID),
    },
    Choice {
        value: FaceLost::Freeze,
        label_id: "settings-face-lost-freeze",
        asks_first: false,
        detail_id: Some(FREEZE_DETAIL_ID),
    },
    Choice {
        value: FaceLost::AsIs,
        label_id: "settings-face-lost-as-is",
        asks_first: true,
        detail_id: Some(AS_IS_DETAIL_ID),
    },
];

/// 가리는 범위, in ui-spec 7's order; nothing asks.
const MARGINS: &[Choice<CoverMargin>] = &[
    Choice {
        value: CoverMargin::Generous,
        label_id: "settings-margin-generous",
        asks_first: false,
        detail_id: None,
    },
    Choice {
        value: CoverMargin::Snug,
        label_id: "settings-margin-snug",
        asks_first: false,
        detail_id: None,
    },
    Choice {
        value: CoverMargin::VeryGenerous,
        label_id: "settings-margin-very-generous",
        asks_first: false,
        detail_id: None,
    },
];

/// 언어: 시스템 언어 따르기 first, the default, then each shipped language
/// by its own name, the same text in every locale (Firefox and OBS list
/// languages by their own names). The pseudo locale is not a choice.
const LANGUAGES: &[Choice<LanguageChoice>] = &[
    Choice {
        value: LanguageChoice::System,
        label_id: "settings-language-system",
        asks_first: false,
        detail_id: None,
    },
    Choice {
        value: LanguageChoice::En,
        label_id: "language-name-en",
        asks_first: false,
        detail_id: None,
    },
    Choice {
        value: LanguageChoice::Ko,
        label_id: "language-name-ko",
        asks_first: false,
        detail_id: None,
    },
];

/// 자동 업데이트 (ADR-0029): 켜기, the default, then 끄기; nothing asks
/// (turning it off lowers no protection, and a press still asks).
const AUTO_UPDATES: &[Choice<AutoUpdate>] = &[
    Choice {
        value: AutoUpdate::On,
        label_id: "settings-auto-update-on",
        asks_first: false,
        detail_id: None,
    },
    Choice {
        value: AutoUpdate::Off,
        label_id: "settings-auto-update-off",
        asks_first: false,
        detail_id: None,
    },
];

/// What the 언어 note compares a stored choice with: the locale this run
/// uses and the system's languages, both as they were at start. The
/// window's strings never change while it runs, so the note says when the
/// stored choice will give another locale at the next start.
pub(crate) struct StartLanguage {
    /// The locale of this run's strings.
    pub(crate) running: Locale,
    /// The system's languages, read once at start.
    pub(crate) system: Vec<String>,
}

impl StartLanguage {
    /// Whether `choice`, read at the next start, gives another locale than
    /// this run's (assuming the system's languages are unchanged).
    fn changes_at_next_start(&self, choice: LanguageChoice) -> bool {
        resolve(choice, &self.system) != self.running
    }
}

/// The 영상에서 얼굴을 못 찾을 때 group's id, so the caller can give it the
/// keyboard focus back when its confirmation closes.
pub(crate) fn face_lost_group() -> Id {
    Id::unique("garim-settings-face-lost")
}

/// The language group's select's id: the window asks whether its list is open
/// ([`crate::window::select::is_open`]) before its own rule for Escape.
pub(crate) fn language_select() -> Id {
    Id::unique("garim-settings-language")
}

/// Asks the language group, when it is next drawn, to scroll the list by
/// the least that shows its heading and its field together, without
/// focusing the select (a focused select brings only its field into view,
/// which can leave the heading above the visible part).
pub(crate) fn reveal_language_group(ctx: &Context) {
    ctx.data_mut(|data| data.insert_temp(reveal_wanted(), true));
}

/// Whether the language group, when it was last drawn after
/// [`reveal_language_group`], already lay wholly in view. Reading it
/// clears it.
pub(crate) fn language_group_shown(ctx: &Context) -> bool {
    ctx.data_mut(|data| data.remove_temp::<bool>(reveal_shown()))
        .unwrap_or(false)
}

/// Asks the list, when it is next drawn, to scroll to its end, focusing
/// nothing.
pub(crate) fn reveal_end(ctx: &Context) {
    ctx.data_mut(|data| data.insert_temp(end_wanted(), true));
}

/// Whether the list's end, when it was last drawn after [`reveal_end`],
/// already lay in view. Reading it clears it.
pub(crate) fn end_shown(ctx: &Context) -> bool {
    ctx.data_mut(|data| data.remove_temp::<bool>(end_revealed()))
        .unwrap_or(false)
}

/// Where [`reveal_end`]'s ask waits for the list's next draw.
fn end_wanted() -> Id {
    Id::unique("garim-settings-end")
}

/// Where the asked draw leaves [`end_shown`]'s answer.
fn end_revealed() -> Id {
    end_wanted().with("revealed")
}

/// At the list's end: when [`reveal_end`] asked, records whether the end
/// is in view and brings it there by the least scroll.
fn reveal_end_if_asked(ui: &Ui) {
    let asked = ui
        .ctx()
        .data_mut(|data| data.remove_temp::<bool>(end_wanted()))
        .unwrap_or(false);
    if !asked {
        return;
    }
    let end = ui.cursor().min;
    let shown = ui.clip_rect().bottom() >= end.y - 0.5;
    ui.ctx()
        .data_mut(|data| data.insert_temp(end_revealed(), shown));
    let last = Rect::from_min_max(pos2(end.x, end.y - 1.0), pos2(end.x + 1.0, end.y));
    group::bring_into_view(ui, last);
}

/// Where [`reveal_language_group`]'s ask waits for the group's next draw.
fn reveal_wanted() -> Id {
    language_select().with("reveal")
}

/// Where the asked draw leaves [`language_group_shown`]'s answer.
fn reveal_shown() -> Id {
    language_select().with("revealed")
}

/// The camera select's id, so the caller can give its field the keyboard
/// focus when 카메라 선택 opens Settings, and ask whether its list is open.
pub(crate) fn camera_group() -> Id {
    Id::unique("garim-settings-camera")
}

/// What the 카메라 group shows in one pass: the items the caller built
/// (and maps a pick over), and whether the note that the camera in use
/// changes later is shown under it.
pub(crate) struct CameraSection<'a> {
    pub(crate) items: &'a CameraItems,
    pub(crate) note: bool,
}

/// What the user did on the Settings screen in one pass.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct SettingsOutput {
    /// The index, in the camera group's items, of the item picked in this
    /// pass, when it differs from the stored one.
    pub(crate) camera: Option<usize>,
    /// The settings with this pass's choice applied, when one was made.
    pub(crate) chosen: Option<UserSettings>,
    /// 그대로 보여주기 was picked: the caller asks before storing it.
    pub(crate) ask_as_is: bool,
    /// The information row activated in this pass, and whether the primary
    /// pointer button did it (otherwise Enter, Space or an accessibility
    /// action).
    pub(crate) opened: Option<(InfoRow, bool)>,
}

/// One of Settings' three rows that open a screen of their own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum InfoRow {
    /// 가림을 만든 이유.
    Story,
    /// 만든이.
    Maker,
    /// 버전.
    Version,
}

/// The rows in the list's order, each with the message that names it.
const INFO_ROWS: [(InfoRow, &str); 3] = [
    (InfoRow::Story, STORY_ID),
    (InfoRow::Maker, info_view::AUTHOR_ID),
    (InfoRow::Version, info_view::VERSION_ID),
];

/// The widget id of `row`, so the caller can find or focus it.
pub(crate) fn info_row(row: InfoRow) -> Id {
    let name = match row {
        InfoRow::Story => "story",
        InfoRow::Maker => "maker",
        InfoRow::Version => "version",
    };
    Id::unique(("garim-settings-info", name))
}

/// The parts of the settings the list shows: the stored settings, the
/// 카메라 group when it is shown, whether the 자동 업데이트 group is shown
/// (`platform::auto_update`), and covering as the App holds it (the
/// face-lost rows carry a note while it is off).
type Shown<'a> = (&'a UserSettings, Option<CameraSection<'a>>, bool, Covering);

/// Draws the Settings body into `ui`: `warning`, when given, as a strip at
/// the top, then the list showing `user`, with the language group's note
/// decided against `language` and the 카메라 group first when `camera` is
/// given. With `enabled` false (a dialog is open) its select neither opens
/// nor commits, and its open list closes. Never fails.
pub(crate) fn settings_view(
    ui: &mut Ui,
    strings: &Strings,
    shown: Shown<'_>,
    language: &StartLanguage,
    warning: Option<&str>,
    enabled: bool,
) -> SettingsOutput {
    if let Some(text) = warning {
        warning_strip(ui, text);
    }
    egui::ScrollArea::vertical()
        .id_salt("garim-settings-list")
        .auto_shrink([false; 2])
        // `scroll_to_*` only (the wheel is unchanged): an animated area lands
        // a focused control's scroll one pass later, so the ring would be
        // drawn off-screen for a frame.
        .animated(false)
        .show(ui, |ui| list(ui, strings, shown, language, enabled))
        .inner
}

/// The rows, top to bottom: 카메라 and its note while it applies (when
/// the group is shown), 영상에서 얼굴을 못 찾을 때 (with a note while
/// covering is off, saying the setting is not used then: the rows stay
/// editable, the choice is kept and used once covering is on, and Settings
/// disables no row; with no note while covering is on),
/// 가리는 범위, 언어 and its note while it applies, 자동 업데이트 where the
/// system offers it, the four information rows with the licence note and
/// the copyright line; a [`divider`] after each group, its note included,
/// and none before the first. The camera
/// comes first because every other setting acts on its picture, as OBS's
/// capture source lists its device first, Chromium's camera page its
/// device list above the rest, and Signal's devices section its camera
/// first.
fn list(
    ui: &mut Ui,
    strings: &Strings,
    (user, camera, auto_update, covering): Shown<'_>,
    language: &StartLanguage,
    enabled: bool,
) -> SettingsOutput {
    // The rows carry their own padding, as the CSS's do.
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut out = SettingsOutput::default();
    let mut drawn_before = false;
    if let Some(section) = camera {
        out.camera = camera_rows(ui, strings, section.items, enabled);
        if section.note {
            note(ui, &strings.label(CAMERA_NOTE_ID));
        }
        // A section with no items draws no rows; only its note counts.
        drawn_before = !section.items.labels.is_empty() || section.note;
    } else {
        // The group can go while its list is open (a camera unplugged);
        // the select guards where the list stood.
        vanished(ui.ctx(), camera_group());
    }
    // A band stands after a group, before whatever follows it: none is
    // first or last.
    let mut between_groups = |ui: &mut Ui| {
        if drawn_before {
            divider(ui);
        }
        drawn_before = true;
    };
    let mut next = *user;
    between_groups(ui);
    face_lost_rows(ui, strings, user, &mut next, &mut out);
    // The setting is not used while covering is off; the rows stay
    // editable, so a note says so. While covering is on the group ends
    // with its last row.
    if covering != Covering::On {
        note(ui, &strings.label(FACE_LOST_OFF_NOTE_ID));
    }
    between_groups(ui);
    let margin = Id::unique("garim-settings-margin");
    if let Some(choice) = choice_rows(ui, strings, margin, MARGIN_ID, MARGINS, user.margin) {
        next.margin = choice.value;
    }
    between_groups(ui);
    if let Some(choice) = language_rows(ui, strings, user.language, enabled) {
        next.language = choice;
    }
    // From this pass's choice, so the note never lags the select.
    if language.changes_at_next_start(next.language) {
        note(ui, &strings.label(LANGUAGE_NOTE_ID));
    }
    if auto_update {
        between_groups(ui);
        let group = Id::unique("garim-settings-auto-update");
        let current = user.auto_update;
        if let Some(choice) = choice_rows(ui, strings, group, AUTO_UPDATE_ID, AUTO_UPDATES, current)
        {
            next.auto_update = choice.value;
        }
    }
    out.chosen = (next != *user).then_some(next);
    // The four rows are one group with no header: the band before them is
    // their only separation, none stands between them or after them.
    between_groups(ui);
    for (row, id) in INFO_ROWS {
        if let Some(by_pointer) = info_link_row(ui, row, &strings.label(id)) {
            out.opened = Some((row, by_pointer));
        }
    }
    licence_rows(ui, strings);
    reveal_end_if_asked(ui);
    out
}

/// The band after one of the list's groups: `space-x2` high, the list's
/// full width with no inset, in `bg-layer-basement`. SEED's strongest
/// separation is not a drawn line but an 8 px gap through which the
/// basement layer shows between two default-layer surfaces
/// (`design/components.css`'s `.block` and `.gap8`); painting the band
/// inside the one block gives the same pixels without cutting the
/// scrolled list into separately rounded blocks. The group above keeps
/// its own bottom padding over the band and the next header its top
/// padding under it. Space and paint only: no node, nothing to hover or
/// focus.
fn divider(ui: &mut Ui) {
    let top = ui.cursor().min;
    let width = ui.available_width().max(0.0);
    ui.add_space(space::X2);
    let band = Rect::from_min_size(top, vec2(width, space::X2));
    let palette = tokens::palette(ui.ctx().theme());
    ui.painter()
        .rect_filled(band, 0, palette.bg_layer_basement.color32());
}

/// One radio setting: its header (`.list-header`) and one row (`.row`)
/// per option, the option's name and its line under it on the left and
/// the radio mark (`.radiomark`) on the right, as the group `id` named by
/// the message `label_id`, showing `current`. The rows are whole items of
/// the group: one Tab stop, the arrows choose, a click anywhere on a row
/// chooses it. Returns the option picked in this pass when it differs from
/// `current`; one that asks first is returned but not shown as chosen, so
/// the caller asks before storing it. Nothing here counts the options or
/// gives one a place.
pub(crate) fn choice_rows<'a, T: Copy + PartialEq>(
    ui: &mut Ui,
    strings: &Strings,
    id: Id,
    label_id: &str,
    options: &'a [Choice<T>],
    current: T,
) -> Option<&'a Choice<T>> {
    if options.is_empty() {
        return None;
    }
    let width = ui.available_width();
    let measured = Measured::new(ui, strings, label_id, options, width);
    let (whole, _) = ui.allocate_exact_size(vec2(width, measured.height()), Sense::hover());
    let header_at = whole.min + vec2(space::X4, space::X4);
    let header = Arc::clone(&measured.header);
    ui.painter().galley(header_at, header, Color32::PLACEHOLDER);
    let top = whole.top() + measured.header_height;
    let area = Rect::from_min_max(pos2(whole.left(), top), whole.max);
    let items = stacked(area, &measured.rows);
    let chosen = options.iter().position(|o| o.value == current).unwrap_or(0);
    let palette = tokens::palette(ui.ctx().theme());
    let asks = |index: usize| options[index].asks_first;
    let rows = &measured.rows;
    let paint = |painter: &Painter, index: usize, item: &Item<'_>, look: ItemLook| {
        paint_row(painter, item.rect, &rows[index], look, palette);
    };
    let label = &measured.label;
    let picked = group::group_asking(ui, id, area, label, &items, chosen, asks, paint);
    describe_details(ui, strings, id, options);
    picked.map(|index| &options[index])
}

/// A radio setting's header and rows laid out for a list `width` wide,
/// before they are placed.
struct Measured {
    label: String,
    header: Arc<Galley>,
    header_height: f32,
    rows: Vec<RowText>,
}

impl Measured {
    fn new<T>(
        ui: &Ui,
        strings: &Strings,
        label_id: &str,
        options: &[Choice<T>],
        width: f32,
    ) -> Self {
        let label = strings.label(label_id);
        let header_width = width - 2.0 * space::X4;
        let header = text(ui, &label, &tokens::T4_BOLD, header_width, WRAP, false);
        let rows = options
            .iter()
            .map(|option| row_text(ui, strings, option, width))
            .collect();
        let header_height = space::X4 + header.size().y + space::X2;
        Measured {
            label,
            header,
            header_height,
            rows,
        }
    }

    /// The header's and the rows' height together.
    fn height(&self) -> f32 {
        self.header_height + self.rows.iter().map(RowText::height).sum::<f32>()
    }
}

/// 영상에서 얼굴을 못 찾을 때, its four options as plain rows, showing
/// `user`'s choice. The choice goes into `next`, or into `out` when it
/// asks first.
fn face_lost_rows(
    ui: &mut Ui,
    strings: &Strings,
    user: &UserSettings,
    next: &mut UserSettings,
    out: &mut SettingsOutput,
) {
    let id = face_lost_group();
    match choice_rows(ui, strings, id, FACE_LOST_ID, FACE_LOST, user.face_lost) {
        Some(choice) if choice.asks_first => out.ask_as_is = true,
        Some(choice) => next.face_lost = choice.value,
        None => {}
    }
}

/// The language group: the heading ([`language_heading`]), then the select over
/// [`LANGUAGES`] showing `current`, inset as a row's text is and with a
/// row's padding under it, acting only while `enabled`; scrolled into view
/// when [`reveal_language_group`] asked for it. Returns the choice
/// committed in this pass when it differs from `current`.
fn language_rows(
    ui: &mut Ui,
    strings: &Strings,
    current: LanguageChoice,
    enabled: bool,
) -> Option<LanguageChoice> {
    let (heading, top) = language_heading(ui, strings);
    let window = strings.locale();
    let labels: Vec<String> = LANGUAGES
        .iter()
        .map(|choice| strings.label(choice.label_id))
        .collect();
    let entries: Vec<Entry<'_>> = LANGUAGES
        .iter()
        .zip(&labels)
        .map(|(choice, label)| Entry {
            label,
            language: written_in(choice.value, window),
        })
        .collect();
    let chosen = LANGUAGES.iter().position(|o| o.value == current);
    let field = egui::Frame::NONE
        .inner_margin(select_margin())
        .show(ui, |ui| {
            let id = language_select();
            // The key says what the entries are; the languages are a fixed
            // list, so one constant serves and never closes an open list.
            select(ui, id, heading, &entries, chosen.unwrap_or(0), enabled, 0)
        });
    let wanted = ui.data_mut(|data| data.remove_temp::<bool>(reveal_wanted()));
    if wanted.is_some() {
        let span = top.union(field.response.rect);
        let shown = ui.clip_rect().contains_rect(span);
        if !shown {
            group::bring_into_view(ui, span);
        }
        ui.data_mut(|data| data.insert_temp(reveal_shown(), shown));
    }
    field
        .inner
        .and_then(|index| LANGUAGES.get(index))
        .map(|choice| choice.value)
        .filter(|value| *value != current)
}

/// The language an entry of the language select is written in, when it is not
/// the window's: each language is named in itself, and 시스템 언어 따르기
/// is in the window's language.
fn written_in(choice: LanguageChoice, window: Locale) -> Option<&'static str> {
    match choice {
        LanguageChoice::System => None,
        LanguageChoice::En => (window != Locale::En).then_some("en"),
        LanguageChoice::Ko => (window != Locale::Ko).then_some("ko"),
    }
}

/// The language group's heading (`.list-header`'s padding and style): the
/// globe in an 18-point box in `fg-neutral`, then the title. The title is
/// the English word in every locale, so its text is a `Label` node of its
/// own, tagged `en` in every locale but English (the pseudo locale's
/// included). Returns that node's id, which labels the select, and the
/// heading's whole rect, its padding included.
fn language_heading(ui: &mut Ui, strings: &Strings) -> (Id, Rect) {
    let palette = tokens::palette(ui.ctx().theme());
    let title = strings.label(LANGUAGE_ID);
    let width = ui.available_width();
    let indent = space::X4 + GLOBE + space::X2;
    let galley = text(
        ui,
        &title,
        &tokens::T4_BOLD,
        width - indent - space::X4,
        WRAP,
        false,
    );
    let height = space::X4 + galley.size().y + space::X2;
    let (whole, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let rect = Rect::from_min_size(whole.min + vec2(indent, space::X4), galley.size());
    let globe = pos2(whole.left() + space::X4 + GLOBE / 2.0, rect.center().y);
    let colour = palette.fg_neutral.color32();
    icons::paint(ui.painter(), Icon::Globe, globe, GLOBE, colour);
    ui.painter().galley(rect.min, galley, Color32::PLACEHOLDER);
    let id = language_select().with("heading");
    let response = ui.interact(rect, id, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, &title));
    if strings.locale() != Locale::En {
        ui.ctx()
            .accesskit_node_builder(id, |node| node.set_language("en"));
    }
    (id, whole)
}

/// The globe's box: the bar's icon box, as the chevrons'.
const GLOBE: f32 = 18.0;

/// The 카메라 group: the heading ([`camera_heading`]), then the select
/// [`camera_group`] over `items`' labels (a camera's name comes from the
/// system and carries no language), showing `items.chosen`, inset as the
/// language's select is, acting only while `enabled`. Nothing when there
/// are no items. Returns the index committed in this pass when it differs
/// from `items.chosen`; the caller maps it over the same `items`
/// ([`crate::view_model::choice_at`]).
fn camera_rows(
    ui: &mut Ui,
    strings: &Strings,
    items: &CameraItems,
    enabled: bool,
) -> Option<usize> {
    if items.labels.is_empty() {
        vanished(ui.ctx(), camera_group());
        return None;
    }
    let heading = camera_heading(ui, strings);
    let entries: Vec<Entry<'_>> = items
        .labels
        .iter()
        .map(|label| Entry {
            label,
            language: None,
        })
        .collect();
    let key = camera_key(items);
    let field = egui::Frame::NONE
        .inner_margin(select_margin())
        .show(ui, |ui| {
            let id = camera_group();
            select(ui, id, heading, &entries, items.chosen, enabled, key)
        });
    field.inner.filter(|index| *index != items.chosen)
}

/// What the camera select's entries are, for [`select`]'s key: per item
/// a tag, and for a chosen camera its id and its name, then every label,
/// all in order. Two cameras of one name that come back in the other order
/// give the same labels and another key. Kept only in the select's memory
/// for one comparison; never logged.
fn camera_key(items: &CameraItems) -> u64 {
    let mut hasher = DefaultHasher::new();
    for choice in &items.choices {
        match choice {
            CameraChoice::Automatic => 0_u8.hash(&mut hasher),
            CameraChoice::Chosen { id, name } => {
                1_u8.hash(&mut hasher);
                id.hash(&mut hasher);
                name.hash(&mut hasher);
            }
        }
    }
    items.labels.hash(&mut hasher);
    hasher.finish()
}

/// The 카메라 group's heading (`.list-header`'s padding and style), drawn
/// as a radio group's title is, as a `Label` node of its own with no
/// language. Returns that node's id, which labels the select.
fn camera_heading(ui: &mut Ui, strings: &Strings) -> Id {
    let title = strings.label(CAMERA_ID);
    let width = ui.available_width();
    let galley = text(
        ui,
        &title,
        &tokens::T4_BOLD,
        width - 2.0 * space::X4,
        WRAP,
        false,
    );
    let height = space::X4 + galley.size().y + space::X2;
    let (whole, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let rect = Rect::from_min_size(whole.min + vec2(space::X4, space::X4), galley.size());
    ui.painter().galley(rect.min, galley, Color32::PLACEHOLDER);
    let id = camera_group().with("heading");
    let response = ui.interact(rect, id, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, &title));
    id
}

/// A select's field inset as a row's text is, with a row's padding under it.
fn select_margin() -> Margin {
    let side = space::X4 as i8;
    Margin {
        left: side,
        right: side,
        top: 0,
        bottom: space::X3 as i8,
    }
}

/// The camera group's items for `list` and the `stored` choice, labelled
/// in `strings`: the default item names the camera it resolves to through
/// `$name`, an absent chosen camera's item its stored name
/// ([`crate::view_model::camera_items`]).
pub(crate) fn camera_items(
    strings: &Strings,
    list: Option<&CameraList>,
    stored: &CameraChoice,
) -> CameraItems {
    view_model::camera_items(
        list,
        stored,
        |resolved| match resolved {
            Some(name) => strings.with_camera_name(CAMERA_DEFAULT_NAMED_ID, name),
            None => strings.label(CAMERA_DEFAULT_ID),
        },
        |name| strings.with_camera_name(CAMERA_ABSENT_ID, name),
    )
}

/// What one row shows: its name (`t5-regular`), and its line under the
/// name (`.detail`, `t3-regular`, muted), each wrapped to the row's text
/// width, so a longer language makes the row taller, never wider.
struct RowText {
    /// The option's name, which is also its item's accessible name.
    label: String,
    name: Arc<Galley>,
    detail: Option<Arc<Galley>>,
}

impl RowText {
    /// `.row`: 12 above and below the body, at least 46; `.body`'s gap of
    /// 2 between the name and its line.
    fn height(&self) -> f32 {
        let detail = self
            .detail
            .as_ref()
            .map_or(0.0, |detail| DETAIL_GAP + detail.size().y);
        let body = self.name.size().y + detail;
        (2.0 * space::X3 + body).max(size::ROW_MIN)
    }
}

/// `.body`'s gap between a row's name and its line.
const DETAIL_GAP: f32 = 2.0;
/// `.radiomark`'s side.
const RADIOMARK: f32 = 24.0;
/// `.radiomark.on::after`'s side: the dot in the chosen mark.
const RADIOMARK_DOT: f32 = 10.0;
/// `.row .body`'s `padding-right`, between the text and the mark.
pub(crate) const BODY_END: f32 = 10.0;
/// How far inside a row its focus ring is drawn, so the list's clip at the
/// window's edges never cuts it.
pub(crate) const RING_INSET: f32 = 4.0;

fn row_text<T>(ui: &Ui, strings: &Strings, option: &Choice<T>, width: f32) -> RowText {
    let label = strings.label(option.label_id);
    let detail = option.detail_id.map(|id| strings.label(id));
    row_text_of(ui, label, detail, width)
}

/// A row showing `label`, and `detail` under it when given, laid out for a
/// list `width` wide.
fn row_text_of(ui: &Ui, label: String, detail: Option<String>, width: f32) -> RowText {
    let room = width - 2.0 * space::X4 - RADIOMARK - BODY_END;
    RowText {
        name: text(ui, &label, &tokens::T5_REGULAR, room, WRAP, false),
        detail: detail.map(|line| text(ui, &line, &tokens::T3_REGULAR, room, WRAP, true)),
        label,
    }
}

/// The rows as the group's items: one under another from the top of
/// `area`, each as wide as `area`.
fn stacked(area: Rect, rows: &[RowText]) -> Vec<Item<'_>> {
    let mut top = area.top();
    rows.iter()
        .map(|row| {
            let size = vec2(area.width(), row.height());
            let rect = Rect::from_min_size(pos2(area.left(), top), size);
            top = rect.bottom();
            Item {
                name: &row.label,
                rect,
            }
        })
        .collect()
}

/// `text` in `token`'s style at `width`, wrapped or cut with an ellipsis
/// as `wrap` says, in `fg-neutral`, or in `fg-neutral-muted` when `muted`.
pub(crate) fn text(
    ui: &Ui,
    text: &str,
    token: &TextToken,
    width: f32,
    wrap: TextWrapMode,
    muted: bool,
) -> Arc<Galley> {
    let palette = tokens::palette(ui.ctx().theme());
    let colour = if muted {
        palette.fg_neutral_muted
    } else {
        palette.fg_neutral
    };
    let rich = fonts::rich(text, token).color(colour.color32());
    WidgetText::from(rich).into_galley(ui, Some(wrap), width.max(0.0), FontSelection::Default)
}

/// One `.row`: the ring when the group has keyboard focus on it, the name
/// and its line at the row's padding, the radio mark centred at its end.
fn paint_row(painter: &Painter, rect: Rect, row: &RowText, look: ItemLook, palette: &Palette) {
    if look.focus_ring {
        focus_ring(painter, rect.shrink(RING_INSET), radius::R2, palette);
    }
    let at = rect.min + vec2(space::X4, space::X3);
    painter.galley(at, Arc::clone(&row.name), Color32::PLACEHOLDER);
    if let Some(detail) = &row.detail {
        let below = at + vec2(0.0, row.name.size().y + DETAIL_GAP);
        painter.galley(below, Arc::clone(detail), Color32::PLACEHOLDER);
    }
    let centre = pos2(rect.right() - space::X4 - RADIOMARK / 2.0, rect.center().y);
    radiomark(painter, centre, look.chosen, palette);
}

/// `.radiomark` (24, a 1-point inner edge in `stroke-neutral-weak`), and
/// `.radiomark.on` (filled `bg-brand-solid` with a 10-point dot in
/// `fg-on-brand-solid`).
fn radiomark(painter: &Painter, centre: Pos2, on: bool, palette: &Palette) {
    let radius = RADIOMARK / 2.0;
    if on {
        painter.circle_filled(centre, radius, palette.bg_brand_solid.color32());
        let dot = palette.fg_on_brand_solid.color32();
        painter.circle_filled(centre, RADIOMARK_DOT / 2.0, dot);
    } else {
        let edge = Stroke::new(1.0, palette.stroke_neutral_weak.color32());
        painter.circle_stroke(centre, radius - 0.5, edge);
    }
}

/// Gives each option's item its line under the name as its accessible
/// description, so a screen reader reads what the row says.
fn describe_details<T>(ui: &Ui, strings: &Strings, id: Id, options: &[Choice<T>]) {
    for (index, option) in options.iter().enumerate() {
        if let Some(detail) = option.detail_id {
            let line = strings.label(detail);
            let item = group::item_id(id, index);
            ui.ctx()
                .accesskit_node_builder(item, |node| node.set_description(line));
        }
    }
}

/// `.note` under a group: `t3-regular`, muted, wrapped, 4 above, 16 below
/// and at the sides; a label node, so a screen reader reads it in order.
fn note(ui: &mut Ui, text: &str) {
    let palette = tokens::palette(ui.ctx().theme());
    let side = space::X4 as i8;
    let margin = Margin {
        left: side,
        right: side,
        top: space::X1 as i8,
        bottom: side,
    };
    egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let rich = fonts::rich(text, &tokens::T3_REGULAR).color(palette.fg_neutral_muted.color32());
        ui.add(egui::Label::new(rich).wrap());
    });
}

/// The version shown at the end of the 버전 row: this build's own.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// One opening row named `name`, a link by the WAI-ARIA practices (it
/// opens another screen, it changes no setting): focusable, a click, Enter
/// or Space activates it once per press ([`group::pressed`]), the focus
/// ring shows while it has the focus, and the keyboard's focus brings it
/// into view. Its name on the left, the chevron at its end; 버전 shows the
/// version (`.suffix`) before the chevron and carries it as the link's
/// description. `Some(by_pointer)` when it was activated in this pass,
/// `by_pointer` true when the primary pointer button did it.
fn info_link_row(ui: &mut Ui, row: InfoRow, name: &str) -> Option<bool> {
    let palette = tokens::palette(ui.ctx().theme());
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, size::ROW_MIN), Sense::hover());
    let response = ui.interact(rect, info_row(row), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Link, true, name));
    let suffix = (row == InfoRow::Version).then_some(VERSION);
    if let Some(version) = suffix {
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_description(version));
    }
    let pointer = ui.input(|input| input.pointer.any_pressed() || input.pointer.any_released());
    if response.gained_focus() && !pointer {
        group::bring_into_view(ui, rect);
    }
    let painter = ui.painter();
    if response.has_focus() {
        focus_ring(painter, rect.shrink(RING_INSET), radius::R2, palette);
    }
    let chevron_centre = pos2(rect.right() - space::X4 - CHEVRON / 2.0, rect.center().y);
    let colour = palette.fg_neutral.color32();
    icons::paint(painter, Icon::ChevronRight, chevron_centre, CHEVRON, colour);
    let suffix_right = chevron_centre.x - CHEVRON / 2.0 - space::X1;
    let name_end = paint_suffix(ui, rect, suffix_right, suffix);
    paint_row_name(ui, rect, name, name_end);
    group::pressed(ui, &response).then(|| response.clicked_by(egui::PointerButton::Primary))
}

/// Paints `suffix`, when given, in `.suffix`'s style, its right edge at
/// `right` and centred on `rect`; where the row's name must end.
fn paint_suffix(ui: &Ui, rect: Rect, right: f32, suffix: Option<&str>) -> f32 {
    let Some(value) = suffix else {
        return right - BODY_END;
    };
    let shown = text(ui, value, &tokens::T4_REGULAR, f32::INFINITY, CUT, true);
    let left = right - shown.size().x;
    let at = pos2(left, rect.center().y - shown.size().y / 2.0);
    ui.painter().galley(at, shown, Color32::PLACEHOLDER);
    left - BODY_END
}

/// Paints `name` at `rect`'s padding, centred on it, cut with an ellipsis
/// before `end`.
fn paint_row_name(ui: &Ui, rect: Rect, name: &str, end: f32) {
    let left = rect.left() + space::X4;
    let label = text(ui, name, &tokens::T5_REGULAR, end - left, CUT, false);
    let at = pos2(left, rect.center().y - label.size().y / 2.0);
    ui.painter().galley(at, label, Color32::PLACEHOLDER);
}

/// 오픈소스 라이선스, the list's last row: text only, opening nothing, so
/// no chevron, no link role, no Tab stop and no pointer cursor; a label
/// node named by the row's name with the licence's identifier as its
/// value, which is painted at its end. Under it the licence note and the
/// copyright line, as plain muted text drawn as the information screens
/// draw theirs (not selectable).
fn licence_rows(ui: &mut Ui, strings: &Strings) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, size::ROW_MIN), Sense::hover());
    let name = strings.label(info_view::LICENCES_ID);
    let id = Id::unique("garim-settings-licence");
    let response = ui.interact(rect, id, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, &name));
    // egui gives a label's text as its value; the row's name is its label
    // and the identifier its value, as a screen reader reads a row.
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_label(name.as_str());
        node.set_value(info_view::LICENCE);
    });
    let end = paint_suffix(ui, rect, rect.right() - space::X4, Some(info_view::LICENCE));
    paint_row_name(ui, rect, &name, end);
    for id in [info_view::LICENCES_NOTE_ID, info_view::COPYRIGHT_ID] {
        info_view::padded(ui, info_view::ROW, |ui| {
            info_view::text(ui, &strings.label(id), &tokens::T3_REGULAR, true);
        });
    }
}

/// The chevron's box: the bar's icon box.
const CHEVRON: f32 = 18.0;

/// `text` on the window's floating surface (`bg-layer-floating`,
/// `t4-regular` in `fg-neutral`, 12 by 16 of padding, wrapped and never
/// cut), 16 in from each side; a label node, with no close button. The
/// node is a polite live region, as the main view's strip: the warning is
/// announced when it appears, and again each time Settings or one of its
/// information screens opens while a bare face is sent.
pub(crate) fn warning_strip(ui: &mut Ui, text: &str) {
    let palette = tokens::palette(ui.ctx().theme());
    let side = space::X4 as i8;
    egui::Frame::NONE
        .fill(palette.bg_layer_floating.color32())
        .corner_radius(CornerRadius::same(radius::R3 as u8))
        .outer_margin(Margin::symmetric(side, 0))
        .inner_margin(Margin::symmetric(side, space::X3 as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let rich = fonts::rich(text, &tokens::T4_REGULAR).color(palette.fg_neutral.color32());
            let label = ui.add(egui::Label::new(rich).wrap());
            ui.ctx()
                .accesskit_node_builder(label.id, |node| node.set_live(Live::Polite));
        });
}

#[cfg(test)]
mod tests;
