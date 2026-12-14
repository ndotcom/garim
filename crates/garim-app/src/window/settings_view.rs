// SPDX-License-Identifier: GPL-3.0-or-later
//! The body of the Settings screen, which replaces the main view in the
//! same window under a top bar with a back button (`docs/ui-spec.md`
//! section 7): a scrolling list of 영상에서 얼굴을 못 찾을 때, 가리는 범위,
//! 언어, 자동 업데이트 (where the system offers the automatic update check)
//! and the 가림 정보 row that opens About. The other rows of ui-spec 7
//! come with later steps.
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
//! - Nothing here reads the keeper or decodes a picture: the caller passes
//!   the formatted sentence, the settings to show and the chosen picture's
//!   thumbnail.
//! - 가릴 화면 is shown under 화면 전체를 가리기 only while that is
//!   stored, indented, in a gap of the face-lost group that is a hole of
//!   it (ui-spec 7); its rows follow a choice one pass later, since the
//!   gap's height is fixed before the group is placed.
//! - Nothing here stores a choice: the view returns it. 그대로 보여주기,
//!   the one option that sends a bare face, is never returned as a choice
//!   and never shown as chosen until it is stored; it is returned as a
//!   question for the caller to ask (ADR-0004: the user's setting decides,
//!   and only on purpose).
//! - Each radio setting is one [`group::group_asking`] (one Tab stop, arrows
//!   choose, ui-spec 8) over whole rows, driven by its slice of options:
//!   nothing assumes how many there are or where one sits.
//! - Sizes and colours are `design/components.css`'s (`.list-header`,
//!   `.row`, `.detail`, `.suffix`, `.note`, `.radiomark`) through
//!   [`tokens`]; text wraps to the window's width and never widens it.

use std::sync::Arc;

use egui::TextWrapMode;
use egui::accesskit::{Live, Role};
use egui::{
    Color32, CornerRadius, FontSelection, Galley, Id, Margin, Painter, Pos2, Rect, Sense, Stroke,
    TextureHandle, Ui, UiBuilder, WidgetInfo, WidgetText, pos2, vec2,
};
use garim_core::{CoverMargin, Covering, WholeFrameFill};

use crate::artwork::BackgroundPicture;
use crate::i18n::{LanguageChoice, Locale, Strings, resolve};
use crate::keeper::{CameraChoice, CameraList};
use crate::settings::{AutoUpdate, FaceLost, UserSettings};
use crate::theme::fonts;
use crate::theme::tokens::{self, Palette, TextToken, radius, size, space};
use crate::view_model::{self, CameraItems};
use crate::window::controls::{link_node, paint_link};
use crate::window::group::{self, Item, ItemLook, focus_ring, group_asking_holed};
use crate::window::picker_view;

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
    FILL_ID,
    FILL[0].label_id,
    FILL[1].label_id,
    FACE_LOST_NOTE_ID,
    FACE_LOST_OFF_NOTE_ID,
    MASK_NOTE_ID,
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
    ABOUT_ID,
];

const CAMERA_ID: &str = "settings-camera";
const CAMERA_DEFAULT_ID: &str = "settings-camera-default";
/// Takes the resolved camera's label as `$name`.
const CAMERA_DEFAULT_NAMED_ID: &str = "settings-camera-default-named";
/// Takes the absent camera's stored name as `$name`.
const CAMERA_ABSENT_ID: &str = "settings-camera-absent";
const CAMERA_NOTE_ID: &str = "settings-camera-note-in-use";
const FACE_LOST_ID: &str = "settings-face-lost";
const FACE_LOST_NOTE_ID: &str = "settings-face-lost-note";
/// Under the face-lost rows while covering is off: the setting is kept and
/// used again once covering is on.
const FACE_LOST_OFF_NOTE_ID: &str = "settings-face-lost-off-note";
/// 가릴 화면, the header of the whole-frame cover's fill.
const FILL_ID: &str = "settings-face-lost-fill";
/// The picture line's way to the picker: the main view's link text.
const CHANGE_PICTURE_ID: &str = "controls-background-change";
const MASK_NOTE_ID: &str = "settings-mask-note";
const BLUR_DETAIL_ID: &str = "settings-blur-detail";
const COVER_DETAIL_ID: &str = "settings-cover-detail";
const AS_IS_DETAIL_ID: &str = "settings-as-is-detail";
const FREEZE_DETAIL_ID: &str = "settings-freeze-detail";
const MARGIN_ID: &str = "settings-margin";
const LANGUAGE_ID: &str = "settings-language";
const LANGUAGE_NOTE_ID: &str = "settings-language-note";
const AUTO_UPDATE_ID: &str = "settings-auto-update";
const ABOUT_ID: &str = "settings-about";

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

/// 영상에서 얼굴을 못 찾을 때, in ui-spec 7's order, 마지막 화면에서 멈추기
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

/// 가릴 화면, under 화면 전체를 가리기 while it is chosen, in ui-spec 7's
/// order: 단색 (the default) and 이미지; nothing asks, since both send a
/// whole-frame cover with no camera pixel.
pub(crate) const FILL: &[Choice<WholeFrameFill>] = &[
    Choice {
        value: WholeFrameFill::Solid,
        label_id: "settings-face-lost-fill-solid",
        asks_first: false,
        detail_id: None,
    },
    Choice {
        value: WholeFrameFill::Image,
        label_id: "settings-face-lost-fill-image",
        asks_first: false,
        detail_id: None,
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

/// The 카메라 group's id, so the caller can give it the keyboard focus
/// when 카메라 선택 opens Settings.
pub(crate) fn camera_group() -> Id {
    Id::unique("garim-settings-camera")
}

/// The 가릴 화면 group's id.
pub(crate) fn fill_group() -> Id {
    Id::unique("garim-settings-face-lost-fill")
}

/// The picture line's link's id, so the caller can give it the keyboard
/// focus when the picker opened from it closes.
pub(crate) fn fill_link() -> Id {
    Id::unique("garim-settings-fill-change")
}

/// What the 가릴 화면 block needs from the caller in one pass. The default
/// passes no thumbnail, offers no link and reveals nothing.
#[derive(Default)]
pub(crate) struct FillSection<'a> {
    /// The chosen picture's thumbnail, when it is made; without it a
    /// placeholder of the same size is drawn.
    pub(crate) thumb: Option<&'a TextureHandle>,
    /// Whether the way to the picker may be offered (the pictures loaded,
    /// no setup step pending).
    pub(crate) link: bool,
    /// Bring the face-lost group's chosen row into view in this pass, when
    /// that group has the keyboard focus: the rows under it moved.
    pub(crate) reveal: bool,
    /// Whether the link draws its focus ring while focused: false while it
    /// holds a focus the caller gave it after a return made with the
    /// pointer.
    pub(crate) ring: bool,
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
    /// The 가림 정보 row was activated.
    pub(crate) about_clicked: bool,
    /// The picture line's link was activated in this pass.
    pub(crate) change_picture: bool,
}

/// The parts of the settings the list shows: the stored settings, the
/// 카메라 group when it is shown, what the 가릴 화면 block needs, whether
/// the 자동 업데이트 group is shown (`platform::auto_update`), and covering
/// as the App holds it (the face-lost rows carry a note while it is off).
type Shown<'a> = (
    &'a UserSettings,
    Option<CameraSection<'a>>,
    FillSection<'a>,
    bool,
    Covering,
);

/// Draws the Settings body into `ui`: `warning`, when given, as a strip at
/// the top, then the list showing `user`, with the 언어 note decided
/// against `language`, the 카메라 group first when `camera` is given, and
/// the 가릴 화면 block from `fill` while 화면 전체를 가리기 is stored.
/// Never fails.
pub(crate) fn settings_view(
    ui: &mut Ui,
    strings: &Strings,
    shown: Shown<'_>,
    language: &StartLanguage,
    warning: Option<&str>,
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
        .show(ui, |ui| list(ui, strings, shown, language))
        .inner
}

/// The rows, top to bottom: 카메라 and its note while it applies (when
/// the group is shown), 영상에서 얼굴을 못 찾을 때 and its notes (while
/// covering is off the brief-loss note gives way to one saying the setting
/// is not used then: the rows stay editable, the choice is kept and used
/// once covering is on, and Settings disables no row),
/// 가리는 범위, 언어 and its note while it applies, 자동 업데이트 where the
/// system offers it, 가림 정보; a [`divider`] after each group, its notes
/// included, and none before the first. The camera
/// comes first because every other setting acts on its picture, as OBS's
/// capture source lists its device first, Chromium's camera page its
/// device list above the rest, and Signal's devices section its camera
/// first.
fn list(
    ui: &mut Ui,
    strings: &Strings,
    (user, camera, fill, auto_update, covering): Shown<'_>,
    language: &StartLanguage,
) -> SettingsOutput {
    // The rows carry their own padding, as the CSS's do.
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut out = SettingsOutput::default();
    let mut drawn_before = false;
    if let Some(section) = camera {
        out.camera = camera_rows(ui, strings, camera_group(), section.items);
        if section.note {
            note(ui, &strings.label(CAMERA_NOTE_ID));
        }
        // A section with no items draws no rows; only its note counts.
        drawn_before = !section.items.labels.is_empty() || section.note;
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
    face_lost_rows(ui, strings, (user, &fill), &mut next, &mut out);
    // "A brief loss keeps the face covered" is untrue while covering is
    // off, so the off note stands in its place.
    if covering == Covering::On {
        note(ui, &strings.label(FACE_LOST_NOTE_ID));
    } else {
        note(ui, &strings.label(FACE_LOST_OFF_NOTE_ID));
    }
    // Shown whatever the style: the sentence names the style it is about.
    note(ui, &strings.label(MASK_NOTE_ID));
    between_groups(ui);
    let margin = Id::unique("garim-settings-margin");
    if let Some(choice) = choice_rows(ui, strings, margin, MARGIN_ID, MARGINS, user.margin) {
        next.margin = choice.value;
    }
    between_groups(ui);
    let group = Id::unique("garim-settings-language");
    if let Some(choice) = choice_rows(ui, strings, group, LANGUAGE_ID, LANGUAGES, user.language) {
        next.language = choice.value;
    }
    // From this pass's choice, so the note never lags the radio mark.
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
    // 가림 정보 brings its own padding; the band is the space before it.
    between_groups(ui);
    out.about_clicked = about_row(ui, strings);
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
    choice_rows_gapped(ui, strings, id, label_id, options, current, (None, false)).0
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

/// [`choice_rows`] with, when `gap` is `Some((index, height))`, an empty
/// band `height` high, as wide as the rows, directly under the row at
/// `index`: the rows after it move down by it, and it is a hole of the
/// group ([`group::group_asking_holed`]), so the caller can draw other
/// controls in it. Returns the band's rect too. With `reveal`, while the
/// group has the keyboard focus, the row chosen as the pass began is
/// brought into view before the group runs, so that a step made in this
/// pass scrolls last.
fn choice_rows_gapped<'a, T: Copy + PartialEq>(
    ui: &mut Ui,
    strings: &Strings,
    id: Id,
    label_id: &str,
    options: &'a [Choice<T>],
    current: T,
    (gap, reveal): (Option<(usize, f32)>, bool),
) -> (Option<&'a Choice<T>>, Option<Rect>) {
    if options.is_empty() {
        return (None, None);
    }
    let gap = gap.filter(|(index, _)| *index < options.len());
    let width = ui.available_width();
    let measured = Measured::new(ui, strings, label_id, options, width);
    let total = measured.height() + gap.map_or(0.0, |(_, height)| height);
    let (whole, _) = ui.allocate_exact_size(vec2(width, total), Sense::hover());
    let header_at = whole.min + vec2(space::X4, space::X4);
    let header = Arc::clone(&measured.header);
    ui.painter().galley(header_at, header, Color32::PLACEHOLDER);
    let top = whole.top() + measured.header_height;
    let area = Rect::from_min_max(pos2(whole.left(), top), whole.max);
    let (items, hole) = gapped(stacked(area, &measured.rows), gap);
    let chosen = options.iter().position(|o| o.value == current).unwrap_or(0);
    if reveal && ui.ctx().memory(|memory| memory.has_focus(id)) {
        group::bring_into_view(ui, items[chosen].rect);
    }
    let palette = tokens::palette(ui.ctx().theme());
    let asks = |index: usize| options[index].asks_first;
    let rows = &measured.rows;
    let paint = |painter: &Painter, index: usize, item: &Item<'_>, look: ItemLook| {
        paint_row(painter, item.rect, &rows[index], look, palette);
    };
    let label = &measured.label;
    let holes = hole.as_slice();
    let picked = group_asking_holed(ui, id, area, holes, label, &items, chosen, asks, paint);
    describe_details(ui, strings, id, options);
    (picked.map(|index| &options[index]), hole)
}

/// `items`, with the ones after `gap`'s index moved down by its height,
/// and the band they make room for: as wide as the items, directly under
/// the item at that index.
fn gapped(mut items: Vec<Item<'_>>, gap: Option<(usize, f32)>) -> (Vec<Item<'_>>, Option<Rect>) {
    let Some((index, height)) = gap else {
        return (items, None);
    };
    let Some(above) = items.get(index).map(|item| item.rect) else {
        return (items, None);
    };
    for item in items.iter_mut().skip(index + 1) {
        item.rect = item.rect.translate(vec2(0.0, height));
    }
    let band = Rect::from_min_size(above.left_bottom(), vec2(above.width(), height));
    (items, Some(band))
}

/// 영상에서 얼굴을 못 찾을 때, with the 가릴 화면 block in a gap under
/// 화면 전체를 가리기 while that is stored. Both are laid out from `user`,
/// the settings as the pass began, since the block's height must be known
/// before the group is placed: a choice made in this pass shows its rows
/// in the next. The choices go into `next` and `out`.
fn face_lost_rows(
    ui: &mut Ui,
    strings: &Strings,
    (user, fill): (&UserSettings, &FillSection<'_>),
    next: &mut UserSettings,
    out: &mut SettingsOutput,
) {
    let cover_at = FACE_LOST.iter().position(|c| c.value == FaceLost::Cover);
    let line = user.face_lost_fill == WholeFrameFill::Image;
    let gap = cover_at
        .filter(|_| user.face_lost == FaceLost::Cover)
        .map(|index| {
            let width = ui.available_width() - space::X4;
            (index, fill_block_height(ui, strings, width, line))
        });
    let id = face_lost_group();
    let rows = (gap, fill.reveal);
    let current = user.face_lost;
    let (picked, hole) =
        choice_rows_gapped(ui, strings, id, FACE_LOST_ID, FACE_LOST, current, rows);
    match picked {
        Some(choice) if choice.asks_first => out.ask_as_is = true,
        Some(choice) => next.face_lost = choice.value,
        None => {}
    }
    if let Some(hole) = hole {
        let block = fill_block(ui, strings, hole, user, fill);
        if let Some(chosen) = block.fill {
            next.face_lost_fill = chosen;
        }
        out.change_picture = block.change_picture;
    }
}

/// The 가릴 화면 block's height at `width`: its header and rows as
/// [`choice_rows`] lays them out, and the picture line when `line`.
fn fill_block_height(ui: &Ui, strings: &Strings, width: f32, line: bool) -> f32 {
    let rows = Measured::new(ui, strings, FILL_ID, FILL, width).height();
    rows + if line { PICTURE_LINE } else { 0.0 }
}

/// What the 가릴 화면 block did in one pass.
#[derive(Default)]
struct FillOutput {
    /// The fill picked in this pass, when it differs from the stored one.
    fill: Option<WholeFrameFill>,
    /// The picture line's link was activated.
    change_picture: bool,
}

/// The 가릴 화면 block in `gap`, indented by `space-x4` under its parent
/// row: the group of [`FILL`] showing `user`'s fill, and the picture line
/// while 이미지 is stored. Drawn in a child `Ui` over the gap, which the
/// list has already allocated, so nothing moves the rows below.
fn fill_block(
    ui: &mut Ui,
    strings: &Strings,
    gap: Rect,
    user: &UserSettings,
    fill: &FillSection<'_>,
) -> FillOutput {
    let rect = gap.with_min_x(gap.left() + space::X4);
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
    child.spacing_mut().item_spacing.y = 0.0;
    let stored = user.face_lost_fill;
    let picked = choice_rows(&mut child, strings, fill_group(), FILL_ID, FILL, stored);
    let mut out = FillOutput {
        fill: picked.map(|choice| choice.value),
        ..FillOutput::default()
    };
    if stored == WholeFrameFill::Image {
        let size = vec2(child.available_width(), PICTURE_LINE);
        let (line, _) = child.allocate_exact_size(size, Sense::hover());
        out.change_picture = picture_line(&mut child, strings, line, user.background_picture, fill);
    }
    out
}

/// The picture line's height: two rows. One row's inner height
/// (`ROW_MIN` less `space-x2` above and below) is under the 32 points a
/// recognisable picture needs, so the line takes two.
const PICTURE_LINE: f32 = 2.0 * size::ROW_MIN;

/// The picture's size in the picture line: the line's height less
/// `space-x2` above and below, at the pictures' 16:9.
fn picture_size() -> egui::Vec2 {
    let height = PICTURE_LINE - 2.0 * space::X2;
    vec2((height * 16.0 / 9.0).round(), height)
}

/// The picture line in `line`: the chosen picture (its thumbnail, or a
/// placeholder of its size) at the left, its name beside it (a label, cut
/// to the room left of the link), and, when `fill.link`, the link to the
/// picker at the right end. The picture and the name are no controls.
/// Whether the link was activated.
fn picture_line(
    ui: &mut Ui,
    strings: &Strings,
    line: Rect,
    picture: BackgroundPicture,
    fill: &FillSection<'_>,
) -> bool {
    let inner = line.shrink2(vec2(space::X4, 0.0));
    let size = picture_size();
    let at = pos2(inner.left(), line.center().y - size.y / 2.0);
    let shown = Rect::from_min_size(at, size);
    paint_picture(ui, shown, fill.thumb);
    let text_of_link = strings.label(CHANGE_PICTURE_ID);
    let link = fill
        .link
        .then(|| picture_link_rect(ui, inner, &text_of_link));
    let name_right = link.map_or(inner.right(), |rect| rect.left() - space::X3);
    let index = BackgroundPicture::ALL.iter().position(|p| *p == picture);
    if let Some(id) = index.and_then(|index| picker_view::PICTURE_IDS.get(index)) {
        let left = shown.right() + space::X3;
        picture_name(ui, &strings.label(id), (left, name_right), line.center().y);
    }
    link.is_some_and(|rect| {
        let (response, activated) = link_node(ui, fill_link(), rect, &text_of_link);
        let pointer = ui.input(|input| input.pointer.any_pressed() || input.pointer.any_released());
        if response.gained_focus() && !pointer {
            group::bring_into_view(ui, rect);
        }
        paint_link(ui, rect, &text_of_link, Some(&response), fill.ring);
        activated
    })
}

/// The chosen picture in `rect`, `radius-2` corners: its thumbnail, or the
/// placeholder fill the picker's tiles use.
fn paint_picture(ui: &Ui, rect: Rect, thumb: Option<&TextureHandle>) {
    let palette = tokens::palette(ui.ctx().theme());
    let corners = CornerRadius::same(radius::R2 as u8);
    match thumb {
        Some(texture) => {
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            let shape = egui::epaint::RectShape::filled(rect, corners, Color32::WHITE);
            ui.painter().add(shape.with_texture(texture.id(), uv));
        }
        None => {
            let fill = palette.bg_neutral_weak_alpha.color32();
            ui.painter().rect_filled(rect, corners, fill);
        }
    }
}

/// The link's rect at the right end of `inner`: as wide as `text` in
/// `t4-medium` (rounded up to a whole point, so it is never cut), the
/// gap and the chevron's box; one line high, centred.
fn picture_link_rect(ui: &Ui, inner: Rect, text_of_link: &str) -> Rect {
    let measured = text(
        ui,
        text_of_link,
        &tokens::T4_MEDIUM,
        f32::INFINITY,
        CUT,
        false,
    );
    let width = measured.size().x.ceil() + space::X1 + CHEVRON;
    let height = tokens::T4_MEDIUM.line_height;
    let min = pos2(inner.right() - width, inner.center().y - height / 2.0);
    Rect::from_min_size(min, vec2(width, height))
}

/// The picture's `name` in `t4-regular` from `left`, wrapped at `right`
/// as the rows' texts are, in at most two lines (what a third would hold
/// is cut with an ellipsis), the block centred on `centre_y` and
/// left-aligned; a label node, so a screen reader reads which picture is
/// chosen.
fn picture_name(ui: &mut Ui, name: &str, (left, right): (f32, f32), centre_y: f32) {
    let palette = tokens::palette(ui.ctx().theme());
    let rich = fonts::rich(name, &tokens::T4_REGULAR).color(palette.fg_neutral.color32());
    let wrapping = egui::text::TextWrapping {
        max_rows: 2,
        ..egui::text::TextWrapping::wrap_at_width((right - left).max(0.0))
    };
    let galley = WidgetText::from(rich).into_galley_impl(
        ui.ctx(),
        ui.style(),
        wrapping,
        FontSelection::Default,
        ui.text_valign(),
    );
    let at = pos2(left, centre_y - galley.size().y / 2.0);
    let rect = Rect::from_min_size(at, galley.size());
    ui.painter().galley(at, galley, Color32::PLACEHOLDER);
    let id = Id::unique("garim-settings-fill-picture-name");
    let response = ui.interact(rect, id, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
}

/// The 카메라 group: its header and one row per item of `items`, labelled
/// at run time (a camera's name comes from the system), painted and driven
/// as [`choice_rows`]' rows are, as the group `id`, showing `items.chosen`.
/// No item asks first. Returns the index of the item picked in this pass
/// when it differs from `items.chosen`; the caller maps it over the same
/// `items` ([`crate::view_model::choice_at`]).
fn camera_rows(ui: &mut Ui, strings: &Strings, id: Id, items: &CameraItems) -> Option<usize> {
    if items.labels.is_empty() {
        return None;
    }
    let label = strings.label(CAMERA_ID);
    let width = ui.available_width();
    let header_width = width - 2.0 * space::X4;
    let header = text(ui, &label, &tokens::T4_BOLD, header_width, WRAP, false);
    let rows: Vec<RowText> = items
        .labels
        .iter()
        .map(|name| row_text_of(ui, name.clone(), None, width))
        .collect();
    let header_height = space::X4 + header.size().y + space::X2;
    let total = header_height + rows.iter().map(RowText::height).sum::<f32>();
    let (whole, _) = ui.allocate_exact_size(vec2(width, total), Sense::hover());
    let header_at = whole.min + vec2(space::X4, space::X4);
    ui.painter().galley(header_at, header, Color32::PLACEHOLDER);
    let area = Rect::from_min_max(pos2(whole.left(), whole.top() + header_height), whole.max);
    let stack = stacked(area, &rows);
    let chosen = items.chosen.min(rows.len() - 1);
    let palette = tokens::palette(ui.ctx().theme());
    let paint = |painter: &Painter, index: usize, item: &Item<'_>, look: ItemLook| {
        paint_row(painter, item.rect, &rows[index], look, palette);
    };
    group::group(ui, id, area, &label, &stack, chosen, paint)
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

/// The version shown at the end of the 가림 정보 row: this build's own.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The 가림 정보 row, a link by the WAI-ARIA practices (it opens another
/// screen, it changes no setting): focusable, a click, Enter or Space
/// activates it, the focus ring shows while it has the focus. Its name on
/// the left, the version (`.suffix`) and the chevron at its end; the
/// version is also the link's description. Whether it was activated.
fn about_row(ui: &mut Ui, strings: &Strings) -> bool {
    let palette = tokens::palette(ui.ctx().theme());
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, size::ROW_MIN), Sense::hover());
    let response = ui.interact(rect, Id::unique("garim-settings-about"), Sense::click());
    let name = strings.label(ABOUT_ID);
    response.widget_info(|| WidgetInfo::labeled(Role::Link, true, &name));
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_description(VERSION));
    let pointer = ui.input(|input| input.pointer.any_pressed() || input.pointer.any_released());
    if response.gained_focus() && !pointer {
        group::bring_into_view(ui, rect);
    }
    let painter = ui.painter();
    if response.has_focus() {
        focus_ring(painter, rect.shrink(RING_INSET), radius::R2, palette);
    }
    let chevron_centre = pos2(rect.right() - space::X4 - CHEVRON / 2.0, rect.center().y);
    let stroke = Stroke::new(1.5, palette.fg_neutral.color32());
    chevron(painter, chevron_centre, stroke);
    let version = text(ui, VERSION, &tokens::T4_REGULAR, f32::INFINITY, CUT, true);
    let suffix_right = chevron_centre.x - CHEVRON / 2.0 - space::X1;
    let suffix_left = suffix_right - version.size().x;
    let centre_y = rect.center().y;
    let version_at = pos2(suffix_left, centre_y - version.size().y / 2.0);
    painter.galley(version_at, version, Color32::PLACEHOLDER);
    let room = suffix_left - BODY_END - (rect.left() + space::X4);
    let label = text(ui, &name, &tokens::T5_REGULAR, room, CUT, false);
    let label_at = pos2(rect.left() + space::X4, centre_y - label.size().y / 2.0);
    painter.galley(label_at, label, Color32::PLACEHOLDER);
    response.clicked()
}

/// The chevron's box: the bar's icon box.
const CHEVRON: f32 = 18.0;

/// The chevron at the end of a link row, an own drawing in the 18-point
/// box the bar's icons use: two strokes meeting at a point towards the
/// trailing edge, 12 points tall. Also drawn after the main view's link
/// 이미지 바꾸기, which opens another screen as this row does.
pub(crate) fn chevron(painter: &Painter, centre: Pos2, stroke: Stroke) {
    let points = vec![
        centre + vec2(-3.0, -6.0),
        centre + vec2(3.0, 0.0),
        centre + vec2(-3.0, 6.0),
    ];
    painter.line(points, stroke);
}

/// `text` on the window's floating surface (`bg-layer-floating`,
/// `t4-regular` in `fg-neutral`, 12 by 16 of padding, wrapped and never
/// cut), 16 in from each side; a label node, with no close button. The
/// node is a polite live region, as the main view's strip: the warning is
/// announced when it appears, and again each time Settings or About opens
/// while a bare face is sent.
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
