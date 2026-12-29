// SPDX-License-Identifier: GPL-3.0-or-later
//! The bodies of the three information screens Settings' list opens, each
//! drawn in the same window under a top bar with a back button
//! (`docs/ui-spec.md` section 7.1): 가림을 만든 이유 ([`story`]), 만든이
//! ([`maker`]) and 버전 ([`version`]); and the pieces they, Settings'
//! licence row and Help share. The names `AboutAction`, `ABOUT_IDS`, the
//! `garim-about-*` widget ids and the `about-*` messages keep the word of
//! the file their texts live in, `about.ftl`.
//!
//! Invariants:
//! - While a bare face is sent or may be held by a reader, the state
//!   table's warning for it is shown under the top bar on each screen, as
//!   on Settings ([`super::settings_view::warning_strip`]), with no close
//!   button (ADR-0004).
//! - On macOS and Windows the GitHub, homepage and e-mail rows are links:
//!   the view returns the [`Address`] activated, and the caller hands it to
//!   the system's handler. On Linux they are plain text: no link may start
//!   a child process there while ADR-0010's rule for child processes is
//!   not met. egui's own `OpenUrl` is never emitted.
//! - A row acts once per click, and once per first press of Enter or
//!   Space, never on a held key's repeats ([`pressed`]).
//! - No text here is selectable: with eframe's clipboard off, a copy
//!   would reach only egui's own clipboard, never another program.
//! - The update check's row (ADR-0026) is drawn only when the caller
//!   gives it ([`ResultShown`]), which it does only when a key is compiled
//!   in: the state of this run's last check, and whether its result node
//!   is live (not for the result a visit to 버전 began with). Its
//!   button only reports a press ([`AboutAction::CheckForUpdates`]); the
//!   view never asks for a check itself, and reports no press while a
//!   check, a download or an install runs. Its install button, 지금 설치,
//!   only reports a press too ([`AboutAction::InstallNow`]); the view
//!   never begins a download or an install itself, and reports no press
//!   while a check or an install runs. One line shows what the check found
//!   or the install's state, never both. Its sentence says who asks
//!   ([`UpdateNote`]), as plain text: no icon, badge or warning colour.
//!   At every size the window can have the whole block is in view without
//!   scrolling. Only in a window smaller than its minimum (a window
//!   manager that ignores the minimum size) does a keyboard focus on
//!   either button bring into view as much of the block from 지금 확인 to
//!   its last line as the view holds, the focused button kept in view.
//! - A screen whose scroll area holds no Tab stop and whose text is taller
//!   than its view (가림을 만든 이유; 만든이 on Linux; 오픈소스 라이선스,
//!   drawn by `licences_view` through [`screen`]) makes the area one
//!   Tab stop after the bar's buttons: a scroll-view node named by the
//!   screen's title, its ring drawn while it has the focus. While it has
//!   the focus the arrows, Page Up and Down, Space and Shift+Space, Home
//!   and End scroll it; no arrow moves the focus off it (the web's rule
//!   for a scrollable region with nothing focusable inside: ACT rule
//!   0ssw9k, axe-core's `scrollable-region-focusable`, and Chrome 132's
//!   focusable scrollers, which become focusable only then).

use egui::accesskit::{Live, Role};
use egui::{
    Align, Color32, CornerRadius, Event, Id, Key, Layout, Margin, Rect, Response, Sense,
    TextWrapMode, Ui, Vec2, WidgetInfo, pos2, vec2,
};

use crate::i18n::Strings;
use crate::platform::{Address, System};
use crate::start::Token;
use crate::theme::fonts;
use crate::theme::tokens::{self, TextToken, radius, size, space};
use crate::updater::setup::SetupLine;
use crate::updater::{InstallNotHere, InstallRetry, InstallShown, Version};
use crate::window::group::{bring_into_view, focus_ring, pressed};
use crate::window::icons::{self, Icon};
use crate::window::settings_view::{self, BODY_END, RING_INSET, warning_strip};

/// The identifiers of `about.ftl`, for the tests that hold the files and
/// the code to the same list.
#[cfg(test)]
pub(crate) const ABOUT_IDS: &[&str] = &[
    README_IDS[0],
    README_IDS[1],
    README_IDS[2],
    AUTHOR_ID,
    NAME_LABEL_ID,
    AUTHOR_NAME_ID,
    NICKNAME_LABEL_ID,
    NICKNAME_ID,
    AUTHOR_LINE_ID,
    GITHUB_ID,
    HOMEPAGE_ID,
    EMAIL_ID,
    VERSION_ID,
    UPDATE_CHECK_ID,
    UPDATE_SENTENCE_ID,
    UPDATE_SENTENCE_AUTOMATIC_ID,
    UPDATE_NOT_AUTOMATIC_ID,
    UPDATE_CANNOT_HERE_ID,
    UPDATE_CHECKING_ID,
    UPDATE_LATEST_ID,
    crate::i18n::UPDATE_NEWER_ID,
    UPDATE_FAILED_ID,
    UPDATE_CANNOT_READ_ID,
    UPDATE_RELEASES_ID,
    LOG_FOLDER_SENTENCE_ID,
    LOG_FOLDER_OPEN_ID,
    INSTALL_NOW_ID,
    INSTALL_LINE_IDS[0],
    INSTALL_LINE_IDS[1],
    INSTALL_LINE_IDS[2],
    INSTALL_LINE_IDS[3],
    INSTALL_LINE_IDS[4],
    INSTALL_LINE_IDS[5],
    INSTALL_LINE_IDS[6],
    INSTALL_LINE_IDS[7],
    INSTALL_LINE_IDS[8],
    INSTALL_LINE_IDS[9],
    INSTALL_LINE_IDS[10],
    INSTALL_LINE_IDS[11],
    INSTALL_LINE_IDS[12],
    INSTALL_LINE_IDS[13],
    INSTALL_LINE_IDS[14],
    INSTALL_LINE_IDS[15],
    INSTALL_LINE_IDS[16],
    INSTALL_LEAVING_ID,
    "about-setup-waiting",
    "about-setup-stayed",
    "about-setup-reader",
    "about-setup-refused",
    "about-setup-not-installed",
    OUTCOME_IDS[0],
    OUTCOME_IDS[1],
    OUTCOME_IDS[2],
    OUTCOME_IDS[3],
    // The main screen's notice row (`main_view`), kept in this file.
    crate::window::main_view::NOTICE_ID,
    crate::window::main_view::NOTICE_SKIP_ID,
    LAST_IDS[0],
    LAST_IDS[1],
    LAST_IDS[2],
    LAST_IDS[3],
    LICENCES_ID,
    LICENCES_NOTE_ID,
    COPYRIGHT_ID,
];

/// The button 지금 설치.
const INSTALL_NOW_ID: &str = "about-install-now";

/// The installer's outcome lines, by [`Token`]: installed (it takes the
/// running version), in use, failed, unknown.
const OUTCOME_IDS: [&str; 4] = [
    "about-update-outcome-installed",
    "about-update-outcome-in-use",
    "about-update-outcome-failed",
    "about-update-outcome-unknown",
];

/// The message of the installer's outcome line for `token`.
fn outcome_id(token: Token) -> &'static str {
    match token {
        Token::Installed => OUTCOME_IDS[0],
        Token::InUse => OUTCOME_IDS[1],
        Token::Failed => OUTCOME_IDS[2],
        Token::Unknown => OUTCOME_IDS[3],
    }
}

/// The sentence that leaving 버전 stops the installation.
const INSTALL_LEAVING_ID: &str = "about-install-leaving";

/// The last window's title and body when nothing usable is at the path,
/// then when what is there is not known.
const LAST_IDS: [&str; 4] = [
    "about-last-title",
    "about-last-body",
    "about-last-unknown-title",
    "about-last-unknown-body",
];

/// The one window shown when an update left no app at its path: a title,
/// the body and the releases page's row; for an `unknown` path, the text
/// that never says no Garim is installed. Whether the releases row was
/// activated.
pub(crate) fn last_window(ui: &mut Ui, strings: &Strings, system: System, unknown: bool) -> bool {
    let (title, body) = if unknown {
        (LAST_IDS[2], LAST_IDS[3])
    } else {
        (LAST_IDS[0], LAST_IDS[1])
    };
    header(ui, &strings.label(title));
    padded(ui, ROW, |ui| {
        text(ui, &strings.label(body), &tokens::T3_REGULAR, false);
    });
    releases_row(ui, strings, system)
}

/// The install's lines, each taking `$version` alone, for the tests that
/// hold the files and [`install_line_id`] to the same list.
#[cfg(test)]
pub(crate) const INSTALL_LINE_IDS: [&str; 17] = [
    "about-install-not-this-mac",
    "about-install-camera-off",
    "about-install-cannot-change",
    "about-install-not-this-copy",
    "about-install-offered",
    "about-install-downloading",
    "about-install-ready-automatic",
    "about-install-ready",
    "about-install-ready-held",
    "about-install-installing",
    "about-install-failed-again-automatic",
    "about-install-failed-again",
    "about-install-failed-by-hand",
    "about-install-fetch-failed-again",
    "about-install-fetch-failed-press",
    "about-install-fetch-failed-by-hand",
    "about-install-ready-at-opening",
];

/// The widget ids of 지금 확인 and 지금 설치.
const CHECK_BUTTON: &str = "garim-about-update-check";
const INSTALL_BUTTON: &str = "garim-about-update-install";

const UPDATE_CHECK_ID: &str = "about-update-check";
const UPDATE_SENTENCE_ID: &str = "about-update-sentence";
const UPDATE_SENTENCE_AUTOMATIC_ID: &str = "about-update-sentence-automatic";
const UPDATE_NOT_AUTOMATIC_ID: &str = "about-update-not-automatic";
const UPDATE_CANNOT_HERE_ID: &str = "about-update-cannot-here";
const UPDATE_CHECKING_ID: &str = "about-update-checking";
const UPDATE_LATEST_ID: &str = "about-update-latest";
const UPDATE_FAILED_ID: &str = "about-update-failed";
const UPDATE_CANNOT_READ_ID: &str = "about-update-cannot-read";
const UPDATE_RELEASES_ID: &str = "about-update-releases";
/// The log folder's sentence and its link (Windows only).
const LOG_FOLDER_SENTENCE_ID: &str = "about-log-folder-sentence";
const LOG_FOLDER_OPEN_ID: &str = "about-log-folder-open";

/// What the user asked for on 만든이, 버전 or 오픈소스 라이선스 in one
/// pass. It reaches the app through the one path the pointer guard filters,
/// so the second click of a double click that opened the screen asks
/// nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AboutAction {
    /// An address row was activated: hand this address to the system.
    Open(Address),
    /// 지금 확인 was pressed while no check, download or install runs.
    CheckForUpdates,
    /// 지금 설치 was pressed while it is enabled.
    InstallNow,
    /// The link to the licence's full text was activated, by the primary
    /// pointer button when `by_pointer` (otherwise Enter, Space or an
    /// accessibility action).
    OpenLicenceText {
        /// Whether the primary pointer button activated it.
        by_pointer: bool,
    },
}

/// What the update check's row shows in one pass: the state of this run's
/// last check, whenever it came.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum UpdateLook {
    /// The sentence and the button; no result line.
    Idle,
    /// A check runs: the button disabled, the checking line.
    Checking,
    /// The newest release is not above this one.
    UpToDate,
    /// A newer release, with its date as the signed file wrote it, and the
    /// releases page's row.
    Newer {
        /// The newer release's version.
        version: Version,
        /// Its release date, as written.
        released: String,
    },
    /// The check gave no answer this version can show a reason for; its
    /// kind is the log's, never shown.
    Failed,
    /// The release file verified, but this version cannot read it (its
    /// format is not one this version reads, or it asks for a newer
    /// reader): its own sentence and the releases page's row. Nothing of
    /// the file was read, so no version is named.
    CannotRead,
}

/// The update row as the caller gives it for one pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResultShown {
    /// What the row shows.
    pub(crate) look: UpdateLook,
    /// How many presses of 지금 확인 the window has handled.
    pub(crate) presses: u64,
    /// How many checks have ended in this run.
    pub(crate) finished: u64,
    /// Whether the check's line is live: with no install state, false for
    /// the result the visit to 버전 began with, true for any other; under
    /// an install state, true once 지금 확인 was pressed during the visit,
    /// so a scheduled check after such a press is announced too, and false
    /// before any press (a scheduled check then is not announced).
    pub(crate) live: bool,
    /// What the sentence under the button says about who asks.
    pub(crate) note: UpdateNote,
    /// What is shown of a newer version's install; `Nothing` for none.
    pub(crate) install: InstallShown,
    /// How many presses of 지금 설치 the window has handled.
    pub(crate) install_presses: u64,
    /// How many times the install's state has changed in this run.
    pub(crate) install_changes: u64,
    /// Whether an install state's line is announced: false while the
    /// state, `install_changes`, `install_presses` and `presses` are as
    /// the visit began, true once any of them moved.
    pub(crate) install_live: bool,
    /// Whether leaving 버전 now stops an install (a press is pending or the
    /// install is sealed before its hand-over): the sentence that says so
    /// stands between the line and the button.
    pub(crate) leaving_note: bool,
    /// The Windows install's sentence, shown in place of the install
    /// state's own line; `None` elsewhere.
    pub(crate) setup_line: Option<SetupLine>,
    /// What the installer said became of the update, drawn above the rows
    /// while the window still says it (the window's rule: once, until the
    /// screen is left or a button pressed).
    pub(crate) outcome: Option<Token>,
    /// This copy cannot update itself because of where it runs (macOS: the
    /// install place was read and is not `/Applications/Garim.app`): the
    /// line that says so, with what to do, stands under the sentence for as
    /// long as that holds, whatever the check shows.
    pub(crate) cannot_update: bool,
}

/// What 버전 says about who asks for a check (ADR-0029): information, no
/// reason, no warning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateNote {
    /// Only a press asks (not macOS, or the setting off): the sentence of
    /// the press.
    Pressed,
    /// Garim also asks by itself, about once a day (macOS, the setting on,
    /// the check at start passed or not yet finished): the automatic
    /// sentence.
    Automatic,
    /// The setting is on but this copy does not check by itself (macOS,
    /// the check at start said no): the sentence of the press, and under
    /// it the line that says so.
    NotByItself,
}

/// The releases page as shown, without its scheme. What is opened is
/// [`Address::Releases`], the newest release under this same section.
pub(crate) const RELEASES_SHOWN: &str = "github.com/ndotcom/garim/releases";

/// The README's story, one message per paragraph.
const README_IDS: [&str; 3] = ["about-readme-1", "about-readme-2", "about-readme-3"];
const NAME_LABEL_ID: &str = "about-name-label";
const AUTHOR_NAME_ID: &str = "about-author-name";
const NICKNAME_LABEL_ID: &str = "about-nickname-label";
const NICKNAME_ID: &str = "about-nickname";
const AUTHOR_LINE_ID: &str = "about-author-line";
const GITHUB_ID: &str = "about-github";
const HOMEPAGE_ID: &str = "about-homepage";
const EMAIL_ID: &str = "about-email";

/// The names of Settings' rows 만든이 and 버전, each also the title of the
/// screen it opens (one message serves both, so they cannot differ), and
/// of its fourth row, the licence's. The first row's is
/// [`settings_view::STORY_ID`].
pub(crate) const AUTHOR_ID: &str = "about-author";
pub(crate) const VERSION_ID: &str = "about-version";
pub(crate) const LICENCES_ID: &str = "about-licences";

/// The homepage, the e-mail address and the GitHub page as shown, without
/// their schemes; [`Address::text`] is what is opened.
pub(crate) const HOMEPAGE: &str = "netwalk.me";
pub(crate) const EMAIL: &str = "sh@netwalk.me";
pub(crate) const GITHUB: &str = "github.com/ndotcom";

/// This build's own version.
const VERSION: &str = env!("CARGO_PKG_VERSION");

pub(crate) const LICENCES_NOTE_ID: &str = "about-licences-note";
pub(crate) const COPYRIGHT_ID: &str = "about-copyright";

/// Garim's licence as the manifest declares it, so the row cannot drift
/// from what the crate is published under.
pub(crate) const LICENCE: &str = env!("CARGO_PKG_LICENSE");

/// `warning`, when given, as a strip at the top that stays put, then
/// `body` in a scroll area of its own named by `salt`; what `body`
/// returned. With `region` (the screen's title), the area becomes a Tab
/// stop of its own, after any inside it, while its content is taller than
/// its view ([`region_stop`]). It is given where the body holds no Tab
/// stop, and on 오픈소스 라이선스, whose one link would otherwise leave the
/// list under it out of a keyboard's reach: in this toolkit an arrow on a
/// focused link moves the focus and scrolls nothing.
pub(crate) fn screen<R>(
    ui: &mut Ui,
    (salt, region): (&str, Option<&str>),
    warning: Option<&str>,
    body: impl FnOnce(&mut Ui) -> R,
) -> R {
    if let Some(text) = warning {
        warning_strip(ui, text);
    }
    let id = region_id(salt);
    // Read before the area, from the focus of the last pass, so the scroll
    // they ask lands in this very pass.
    let keys = region.and_then(|_| region_keys(ui, id));
    let output = egui::ScrollArea::vertical()
        .id_salt(salt)
        .auto_shrink([false; 2])
        // `scroll_to_*` only (the wheel is unchanged), as on Settings: an
        // animated area stores even an unanimated request as a target and
        // lands it a pass later, so a row reached by Tab would stay below
        // the window, its focus ring unseen, for one more pass.
        .animated(false)
        .show(ui, |ui| {
            if let Some(keys) = keys {
                let delta = keys.delta(ui.clip_rect().height());
                ui.scroll_with_delta(vec2(0.0, delta));
            }
            // The rows carry their own padding, as the CSS's do.
            ui.spacing_mut().item_spacing.y = 0.0;
            body(ui)
        });
    if let Some(title) = region {
        region_stop(ui, id, title, output.inner_rect, output.content_size);
    }
    output.inner
}

/// The widget id of the scrolling region of the screen whose area is named
/// by `salt`.
fn region_id(salt: &str) -> Id {
    Id::unique(("garim-info-region", salt))
}

/// The scroll area's salt of 가림을 만든 이유 and of 만든이.
const STORY_SALT: &str = "garim-info-story";
const MAKER_SALT: &str = "garim-info-maker";

/// A scroll to an end: more than any screen can be tall, finite so that no
/// infinity reaches egui's arithmetic.
const TO_AN_END: f32 = 1.0e6;

/// The ring's distance inside the region's edge, as the rows' ring.
const REGION_RING_INSET: f32 = RING_INSET;

/// The scrolling asked by the keys of one pass, counted per kind.
#[derive(Clone, Copy, Default)]
struct RegionKeys {
    /// Line steps; positive towards the top.
    lines: f32,
    /// Page steps; positive towards the top.
    pages: f32,
    /// Home (positive) or End (negative), the last one pressed.
    end: f32,
}

impl RegionKeys {
    /// The delta for egui's `scroll_with_delta` (positive moves the content
    /// down, towards its top) when `visible` points show: a line is a line
    /// of the body text, a page the view less one line.
    fn delta(self, visible: f32) -> f32 {
        let line = tokens::T5_REGULAR.line_height;
        let page = (visible - line).max(line);
        self.lines * line + self.pages * page + self.end * TO_AN_END
    }
}

/// The region's keys of this pass (repeats included, so a held key keeps
/// scrolling), taken from the input while the region `id` has the focus:
/// Up and Down, Page Up and Page Down, Space and Shift+Space, Home and End.
/// Left and Right are taken and do nothing; for any arrow egui's own move
/// of the focus is cancelled, as `group::step` cancels it, so no arrow
/// moves the focus off the region. `None` without the focus, under a modal
/// layer, or when no such key was pressed.
fn region_keys(ui: &Ui, id: Id) -> Option<RegionKeys> {
    let focused = ui.ctx().memory(|memory| memory.has_focus(id));
    let layer = ui.layer_id();
    if !focused || !ui.ctx().memory(|memory| memory.allows_interaction(layer)) {
        return None;
    }
    let mut keys = RegionKeys::default();
    let (mut taken, mut arrow) = (false, false);
    ui.input_mut(|input| {
        input.events.retain(|event| {
            let Some((step, is_arrow)) = key_step(event) else {
                return true;
            };
            keys.lines += step.lines;
            keys.pages += step.pages;
            if step.end != 0.0 {
                keys.end = step.end;
            }
            taken = true;
            arrow |= is_arrow;
            false
        });
    });
    if arrow {
        ui.ctx()
            .memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    }
    taken.then_some(keys)
}

/// The scroll one key press asks of the region, and whether it is an
/// arrow; `None` for any other event, or a key with modifiers (Shift is
/// allowed with Space only).
fn key_step(event: &Event) -> Option<(RegionKeys, bool)> {
    let Event::Key {
        key,
        pressed: true,
        modifiers,
        ..
    } = event
    else {
        return None;
    };
    let shifted = modifiers.shift_only();
    if !modifiers.is_none() && !(shifted && *key == Key::Space) {
        return None;
    }
    let mut step = RegionKeys::default();
    match key {
        Key::ArrowUp => step.lines = 1.0,
        Key::ArrowDown => step.lines = -1.0,
        Key::ArrowLeft | Key::ArrowRight => {}
        Key::PageUp => step.pages = 1.0,
        Key::PageDown => step.pages = -1.0,
        Key::Space if shifted => step.pages = 1.0,
        Key::Space => step.pages = -1.0,
        Key::Home => step.end = 1.0,
        Key::End => step.end = -1.0,
        _ => return None,
    }
    let arrow = matches!(
        key,
        Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight
    );
    Some((step, arrow))
}

/// The region's Tab stop over `area`, made after the scroll area so that
/// whether its `content` is taller than the view is known in the same
/// pass, and so it comes after the bar's buttons: focusable, taking no
/// pointer press (the wheel stays the area's), its node a scroll view
/// named `title`, its ring drawn inside its edge while it has the focus
/// (it gets the focus only by Tab). None while the content fits.
fn region_stop(ui: &mut Ui, id: Id, title: &str, area: Rect, content: Vec2) {
    if content.y <= area.height() + 0.5 {
        return;
    }
    let response = ui.interact(area, id, Sense::focusable_noninteractive());
    response.widget_info(|| WidgetInfo::labeled(Role::ScrollView, true, title));
    if response.has_focus() {
        let palette = tokens::palette(ui.ctx().theme());
        let ring = area.shrink(REGION_RING_INSET);
        focus_ring(ui.painter(), ring, radius::R2, palette);
    }
}

/// One paragraph of a story, `t5-regular`, padded as a row.
fn paragraph(ui: &mut Ui, strings: &Strings, id: &str) {
    padded(ui, ROW, |ui| {
        text(ui, &strings.label(id), &tokens::T5_REGULAR, false)
    });
}

/// Draws 가림을 만든 이유 into `ui`: `warning`, when given, as a strip at
/// the top that stays put, then the README's three paragraphs; a region
/// Tab stop while the text is taller than its view. Asks for nothing.
/// Never fails.
pub(crate) fn story(ui: &mut Ui, strings: &Strings, warning: Option<&str>) {
    let title = strings.label(settings_view::STORY_ID);
    screen(ui, (STORY_SALT, Some(title.as_str())), warning, |ui| {
        for id in README_IDS {
            paragraph(ui, strings, id);
        }
    });
}

/// Draws 만든이 into `ui` as laid out on `system`: `warning`, when given,
/// as a strip at the top that stays put, then the rows 이름 and 닉네임 (a
/// name at the left, the value at the right), the sentence about the
/// maker's work, and the GitHub, homepage and e-mail rows. Returns the
/// address whose row was activated in this pass (never on Linux, where the
/// addresses are plain text). Never fails.
pub(crate) fn maker(
    ui: &mut Ui,
    strings: &Strings,
    system: System,
    warning: Option<&str>,
) -> Option<AboutAction> {
    // On Linux the addresses are text: nothing inside takes the focus.
    let title = strings.label(AUTHOR_ID);
    let region = (system == System::Linux).then_some(title.as_str());
    screen(ui, (MAKER_SALT, region), warning, |ui| {
        for (label, value) in [
            (NAME_LABEL_ID, AUTHOR_NAME_ID),
            (NICKNAME_LABEL_ID, NICKNAME_ID),
        ] {
            row(ui, &strings.label(label), |ui| {
                plain(ui, &strings.label(value))
            });
        }
        padded(ui, ROW, |ui| {
            text(
                ui,
                &strings.label(AUTHOR_LINE_ID),
                &tokens::T3_REGULAR,
                true,
            )
        });
        address_rows(ui, strings, system)
    })
}

/// The GitHub, homepage and e-mail rows: links on macOS and Windows, plain
/// text on Linux. The address activated, if any.
fn address_rows(ui: &mut Ui, strings: &Strings, system: System) -> Option<AboutAction> {
    let rows = [
        (Address::Github, GITHUB_ID, GITHUB),
        (Address::Homepage, HOMEPAGE_ID, HOMEPAGE),
        (Address::Email, EMAIL_ID, EMAIL),
    ];
    let mut asked = None;
    for (address, id, shown) in rows {
        let name = strings.label(id);
        if system == System::Linux {
            row(ui, &name, |ui| plain(ui, shown));
        } else if link_row(ui, Id::unique(("garim-about-link", id)), &name, shown) {
            asked = Some(AboutAction::Open(address));
        }
    }
    asked
}

/// Draws 버전 into `ui` as laid out on `system`: `warning`, when given, as
/// a strip at the top that stays put, then the plain row 버전 with this
/// build's version, or, when `update` is given (see [`ResultShown`]), the
/// update check's rows in its place; on Windows the log folder's row last.
/// Returns what was asked in this pass: a press of 지금 확인 (never while
/// the look is `Checking` or a download or an install runs), a press of
/// 지금 설치 (never while it is disabled), the releases page (never on
/// Linux) or the log folder (Windows only). Never fails.
pub(crate) fn version(
    ui: &mut Ui,
    strings: &Strings,
    system: System,
    warning: Option<&str>,
    update: Option<&ResultShown>,
) -> Option<AboutAction> {
    // Without a key the screen holds no button: on Windows the log folder's
    // link is its one tab stop; with a key the button is a stop.
    screen(ui, ("garim-info-version", None), warning, |ui| {
        let asked = match update {
            None => {
                row(ui, &strings.label(VERSION_ID), |ui| plain(ui, VERSION));
                None
            }
            Some(update) => update_rows(ui, strings, system, update),
        };
        // After the update rows have returned: their bring-into-view
        // measures to the cursor at their own end, which must not reach
        // this row.
        let log_folder = log_folder_rows(ui, strings, system);
        asked.or(log_folder.then_some(AboutAction::Open(Address::LogFolder)))
    })
}

/// The log folder's row, on Windows only (nothing elsewhere: no other
/// system writes the log file): the sentence, drawn as the update sentence
/// is, then a link named by the button's words with no address shown, so
/// the folder's path is never put on screen. Whether the link was
/// activated.
fn log_folder_rows(ui: &mut Ui, strings: &Strings, system: System) -> bool {
    if system != System::Windows {
        return false;
    }
    let sentence = strings.label(LOG_FOLDER_SENTENCE_ID);
    padded(ui, ROW, |ui| text(ui, &sentence, &tokens::T4_REGULAR, true));
    let open = strings.label(LOG_FOLDER_OPEN_ID);
    link_row(ui, Id::unique("garim-about-log-folder"), &open, "")
}

/// The version row with 지금 확인 at its end, the sentence under it (also
/// the button's description; which sentence, `shown.note` says), for
/// [`UpdateNote::NotByItself`] a plain line under the sentence drawn as it
/// is, the one status line ([`status`]), 지금 설치 on a row of its own
/// where the install's state has it ([`install_enabled`]), and the
/// releases page's row where [`releases_shown`] says (a link on macOS and
/// Windows, plain text on Linux).
/// The block is brought into view when the keyboard gives either button
/// the focus ([`block_into_view`]); a focus on 지금 설치 when it is no
/// longer drawn moves to 지금 확인. What was asked: a press of an enabled
/// button, or the releases page.
fn update_rows(
    ui: &mut Ui,
    strings: &Strings,
    system: System,
    shown: &ResultShown,
) -> Option<AboutAction> {
    if let Some(token) = shown.outcome {
        padded(ui, ROW, |ui| {
            let line = strings.update_outcome(outcome_id(token), VERSION);
            text(ui, &line, &tokens::T4_REGULAR, true);
        });
    }
    // Read before anything is drawn: the focus of the last pass.
    let install_id = Id::unique(INSTALL_BUTTON);
    let install_focused = ui.ctx().memory(|memory| memory.has_focus(install_id));
    let check_enabled = shown.look != UpdateLook::Checking && !busy(shown.install);
    let (check, sentence) = check_rows(ui, strings, shown, check_enabled);
    let mut asked = None;
    if let Some((response, _)) = &check
        && check_enabled
        && pressed(ui, response)
    {
        asked = Some(AboutAction::CheckForUpdates);
    }
    let line = status(strings, shown);
    if let Some(line) = &line {
        status_line(ui, line);
    }
    if shown.leaving_note {
        padded(ui, ROW, |ui| {
            let leaving = strings.label(INSTALL_LEAVING_ID);
            text(ui, &leaving, &tokens::T3_REGULAR, true);
        });
    }
    let description = line.map_or(sentence, |line| line.text);
    let install = install_row(ui, strings, shown, &description);
    if let Some((response, _, true)) = &install
        && pressed(ui, response)
    {
        asked = Some(AboutAction::InstallNow);
    }
    if releases_shown(shown) && releases_row(ui, strings, system) {
        asked = Some(AboutAction::Open(Address::Releases));
    }
    if install.is_none() && install_focused {
        let check_id = Id::unique(CHECK_BUTTON);
        ui.ctx().memory_mut(|memory| memory.request_focus(check_id));
    }
    bring_block_into_view(ui, check, install);
    asked
}

/// When the keyboard gave 지금 확인 the focus in this pass, the block from
/// it down ([`block_into_view`]); when it gave 지금 설치 the focus, the
/// same block where the view holds it all, otherwise the least scroll that
/// shows 지금 설치 (a block cut at the view's height would leave the
/// button out: the scroll area pads what it is asked to show).
fn bring_block_into_view(
    ui: &Ui,
    check: Option<(Response, bool)>,
    install: Option<(Response, bool, bool)>,
) {
    let Some((check, check_by_keyboard)) = check else {
        return;
    };
    let top = check.rect.top();
    if check_by_keyboard {
        block_into_view(ui, top);
    } else if let Some((install, true, _)) = install {
        if ui.cursor().min.y - top <= ui.clip_rect().height() {
            block_into_view(ui, top);
        } else {
            bring_into_view(ui, install.rect);
        }
    }
}

/// The version row with 지금 확인 at its end, enabled or not, then the
/// sentence and, for [`UpdateNote::NotByItself`], the line under it, and
/// for [`ResultShown::cannot_update`] the line that says so. The
/// button's response and whether the keyboard gave it the focus in this
/// pass (always given: the row's content is always laid out), and the
/// sentence.
fn check_rows(
    ui: &mut Ui,
    strings: &Strings,
    shown: &ResultShown,
    enabled: bool,
) -> (Option<(Response, bool)>, String) {
    let sentence_id = match shown.note {
        UpdateNote::Pressed | UpdateNote::NotByItself => UPDATE_SENTENCE_ID,
        UpdateNote::Automatic => UPDATE_SENTENCE_AUTOMATIC_ID,
    };
    let (name, sentence) = (strings.label(UPDATE_CHECK_ID), strings.label(sentence_id));
    let mut button = None;
    // As tall as the button, so the name is centred on its line as the
    // version and the button are.
    row_of_height(ui, &strings.label(VERSION_ID), size::BUTTON_SMALL, |ui| {
        // Laid out right to left: the button stands at the row's end.
        button = Some(weak_button(ui, CHECK_BUTTON, &name, &sentence, enabled));
        plain(ui, VERSION);
    });
    padded(ui, ROW, |ui| {
        text(ui, &sentence, &tokens::T3_REGULAR, true);
    });
    if shown.note == UpdateNote::NotByItself {
        // Drawn exactly as the sentence: information, not a warning.
        padded(ui, ROW, |ui| {
            let line = strings.label(UPDATE_NOT_AUTOMATIC_ID);
            text(ui, &line, &tokens::T3_REGULAR, true);
        });
    }
    if shown.cannot_update {
        // Information as the line above; the slot below says only that a
        // newer version exists, so what to do stands here.
        padded(ui, ROW, |ui| {
            let line = strings.label(UPDATE_CANNOT_HERE_ID);
            text(ui, &line, &tokens::T3_REGULAR, true);
        });
    }
    (button, sentence)
}

/// 지금 설치 at the end of a plain row of its own, with no label: the only
/// node there is the button, named by its text and described by the
/// status line as shown. Drawn only where [`install_enabled`] gives it;
/// its response, whether the keyboard gave it the focus in this pass, and
/// whether it is enabled.
fn install_row(
    ui: &mut Ui,
    strings: &Strings,
    shown: &ResultShown,
    description: &str,
) -> Option<(Response, bool, bool)> {
    let enabled = install_enabled(shown)?;
    let name = strings.label(INSTALL_NOW_ID);
    let mut button = None;
    padded(ui, ROW, |ui| {
        let height = size::BUTTON_SMALL;
        let layout = Layout::right_to_left(Align::Center);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), height), layout, |ui| {
            ui.set_min_height(height);
            button = Some(weak_button(ui, INSTALL_BUTTON, &name, description, enabled));
        });
    });
    button.map(|(response, from_keyboard)| (response, from_keyboard, enabled))
}

/// Whether 지금 설치 is drawn for `shown`, and if so whether it is enabled:
/// enabled while a version is offered or ready, or its download failed in
/// passing, or a Windows start ended without installing (a retry is a
/// press), and no check runs; drawn disabled while it installs, not drawn
/// otherwise.
pub(super) fn install_enabled(shown: &ResultShown) -> Option<bool> {
    match shown.install {
        InstallShown::Offered(_)
        | InstallShown::Ready(_)
        | InstallShown::ReadyHeld(_)
        | InstallShown::FetchFailed(InstallRetry::Again, _) => {
            Some(shown.look != UpdateLook::Checking)
        }
        InstallShown::Failed(InstallRetry::Again, _) if shown.setup_line.is_some() => {
            Some(shown.look != UpdateLook::Checking)
        }
        InstallShown::Installing(_) => Some(false),
        _ => None,
    }
}

/// Whether a download or an install runs: its line wins over a check's,
/// and 지금 확인 is disabled.
fn busy(install: InstallShown) -> bool {
    matches!(
        install,
        InstallShown::Downloading(_) | InstallShown::Installing(_)
    )
}

/// Whether the releases page's row stands under the line: with no install
/// state, for a newer version found or for a release file this version
/// cannot read; under a state, wherever the user
/// might fetch the version by hand (not while it is fetched, ready or
/// installed), and where Windows' Setup refused or ended without installing:
/// the page holds the installer to run by hand (a Setup of the wrong
/// architecture, for one, ends with a code that says only "not
/// installed").
pub(super) fn releases_shown(shown: &ResultShown) -> bool {
    if matches!(
        shown.setup_line,
        Some(SetupLine::Refused | SetupLine::NotInstalled)
    ) {
        return true;
    }
    match shown.install {
        InstallShown::Nothing => {
            matches!(
                shown.look,
                UpdateLook::Newer { .. } | UpdateLook::CannotRead
            )
        }
        InstallShown::NotHere(..)
        | InstallShown::Offered(_)
        | InstallShown::Failed(InstallRetry::ByHand, _)
        | InstallShown::FetchFailed(..) => true,
        // After a restart the version is installed again here: the page
        // is not the way (the specification gives the row to by-hand only).
        InstallShown::Failed(InstallRetry::Again, _)
        | InstallShown::Downloading(_)
        | InstallShown::Ready(_)
        | InstallShown::ReadyHeld(_)
        | InstallShown::Installing(_) => false,
    }
}

/// The releases page's row: a link on macOS and Windows, plain text on
/// Linux. Whether the link was activated.
fn releases_row(ui: &mut Ui, strings: &Strings, system: System) -> bool {
    let name = strings.label(UPDATE_RELEASES_ID);
    if system == System::Linux {
        row(ui, &name, |ui| plain(ui, RELEASES_SHOWN));
        return false;
    }
    let id = Id::unique("garim-about-releases");
    link_row(ui, id, &name, RELEASES_SHOWN)
}

/// Brings the update block into view from `top` to the end of what was
/// laid out so far, as much of it as the view holds from `top` down, so
/// what stands at `top` is never scrolled away. At every size the
/// window can have the block is already in view and this scrolls nothing;
/// it matters only in a window smaller than the minimum (a window manager
/// that ignores the minimum size).
fn block_into_view(ui: &Ui, top: f32) {
    let end = ui.cursor().min.y.max(top + 1.0);
    let height = (end - top).min(ui.clip_rect().height());
    let left = ui.max_rect().left();
    let block = Rect::from_min_size(pos2(left, top), vec2(1.0, height.max(1.0)));
    bring_into_view(ui, block);
}

/// `.btn.weak.s` (the reference design's small weak button): `name` in
/// `t4-bold` on `bg-neutral-weak`, 8 by 14 points in, at least 36 tall; its
/// node a button named `name` and described by `description`, with the
/// focus ring while it has the focus. While not `enabled` its text is in
/// `fg-disabled` and its node says so, but it keeps its sense: egui would
/// drop the focus of a disabled widget, and the keyboard user who pressed
/// it would lose their place (W3C APG, "Focusability of disabled
/// controls"). Its widget id is `id`. Its response, and whether the
/// keyboard gave it the focus in this pass.
fn weak_button(
    ui: &mut Ui,
    id: &str,
    name: &str,
    description: &str,
    enabled: bool,
) -> (Response, bool) {
    let palette = tokens::palette(ui.ctx().theme());
    let colour = if enabled {
        palette.fg_neutral
    } else {
        palette.fg_disabled
    };
    let rich = fonts::rich(name, &tokens::T4_BOLD).color(colour.color32());
    let label = egui::WidgetText::from(rich).into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    );
    let padding = vec2(14.0, 8.0);
    let mut outer = label.size() + 2.0 * padding;
    outer.y = outer.y.max(size::BUTTON_SMALL);
    let (rect, _) = ui.allocate_exact_size(outer, Sense::hover());
    let response = ui.interact(rect, Id::unique(id), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_description(description));
    let painter = ui.painter();
    let corners = CornerRadius::same(radius::R2 as u8);
    painter.rect_filled(rect, corners, palette.bg_neutral_weak.color32());
    let at = rect.center() - label.size() / 2.0;
    painter.galley(at, label, Color32::PLACEHOLDER);
    if response.has_focus() {
        focus_ring(painter, rect, radius::R2, palette);
    }
    let pointer = ui.input(|input| input.pointer.any_pressed() || input.pointer.any_released());
    let from_keyboard = response.gained_focus() && !pointer;
    (response, from_keyboard)
}

/// What the one status line shows in a pass: its text, its node's id and
/// its node's live setting (`None`: no live property at all).
struct Status {
    text: String,
    id: Id,
    live: Option<Live>,
}

/// The one status line of `shown`, by the first rule that holds: a
/// download's or an install's line (a check that runs meanwhile does not
/// replace it); the checking line; any other install state's line; the
/// check's result. Chromium's and Firefox's About pages keep one such slot
/// for both, never two stacked messages. Nothing for `Idle` with no state.
///
/// Every node's id names what makes it new, so a change removes one node
/// and adds another, and a node's live setting never changes during its
/// life. An install state's node is named by the state, the count of its
/// changes, the presses of 지금 설치 and of 지금 확인: polite when
/// `shown.install_live`, otherwise live-off, as macOS announces a node
/// added with a label unless it is live-off. The checking line under a
/// state, under an id of its own, is polite when `shown.live`: once 지금
/// 확인 was pressed during the visit, so a scheduled check after such a
/// press is announced too; before any press it is live-off.
fn status(strings: &Strings, shown: &ResultShown) -> Option<Status> {
    if let Some(line) = install_line(shown) {
        return Some(install_status(strings, shown, line));
    }
    if shown.install != InstallShown::Nothing {
        let key = ("checking-under-install", shown.presses, shown.finished);
        return Some(Status {
            text: strings.label(UPDATE_CHECKING_ID),
            id: Id::unique(("garim-update-result", key)),
            live: Some(if shown.live { Live::Polite } else { Live::Off }),
        });
    }
    look_status(strings, shown)
}

/// The install's line that [`status`] draws for `shown`, and the version
/// it names: a download's or an install's line whatever a check does, any
/// other state's while no check runs; `None` while the check's line is
/// drawn instead, or with no state.
pub(super) fn install_line(shown: &ResultShown) -> Option<(&'static str, Version)> {
    let checking = shown.look == UpdateLook::Checking;
    let standing = shown.install != InstallShown::Nothing;
    (busy(shown.install) || (standing && !checking))
        .then(|| status_line_id(shown))
        .flatten()
}

/// Whether drawing `shown` tells the user that the announced install of
/// `untold` did not happen: its line is Setup's refusal or "not installed"
/// for that version, or, after Setup found its file changed, the line that
/// offers that version by hand. The check's line, a reader's hold and any
/// other version's line tell nothing.
pub(super) fn tells(shown: &ResultShown, untold: Version) -> bool {
    use SetupLine::{NotInstalled, Refused};
    let telling = match (shown.install, shown.setup_line) {
        (InstallShown::Failed(_, version), Some(Refused | NotInstalled))
        | (InstallShown::FetchFailed(InstallRetry::ByHand, version), None) => version == untold,
        _ => false,
    };
    telling && install_line(shown).is_some()
}

/// The line `(id, version)` of the install's state, named and announced as
/// [`status`] says.
fn install_status(
    strings: &Strings,
    shown: &ResultShown,
    (id, version): (&str, Version),
) -> Status {
    let key = (
        shown.install,
        shown.install_changes,
        shown.install_presses,
        shown.presses,
    );
    Status {
        text: strings.install_line(id, &version),
        id: Id::unique(("garim-install-result", key)),
        live: Some(if shown.install_live {
            Live::Polite
        } else {
            Live::Off
        }),
    }
}

/// The check's result line: a node of its own per look, per count of
/// presses and per count of checks ended. When `shown.live` it is polite,
/// so screen readers announce it while the focus stays on the button;
/// otherwise (the result the visit to 버전 began with) it carries no live
/// property at all. A node without a live property takes its nearest live
/// ancestor's, so no ancestor of the status line may be given a live
/// property. Nothing for `Idle`.
fn look_status(strings: &Strings, shown: &ResultShown) -> Option<Status> {
    let (key, text) = match &shown.look {
        UpdateLook::Idle => return None,
        UpdateLook::Checking => ("checking", strings.label(UPDATE_CHECKING_ID)),
        UpdateLook::UpToDate => ("latest", strings.label(UPDATE_LATEST_ID)),
        UpdateLook::Newer { version, released } => {
            ("newer", strings.update_newer(version, released))
        }
        UpdateLook::Failed => ("failed", strings.label(UPDATE_FAILED_ID)),
        UpdateLook::CannotRead => ("cannot-read", strings.label(UPDATE_CANNOT_READ_ID)),
    };
    Some(Status {
        text,
        id: Id::unique(("garim-update-result", key, shown.presses, shown.finished)),
        live: shown.live.then_some(Live::Polite),
    })
}

/// The message of `install`'s line, and the version it names; `None` for
/// no state. Under the automatic note `Ready` and the two failures that
/// say "again" use the lines that say Garim installs or fetches again by
/// itself; under the other two notes only a press does, and the lines say
/// so.
pub(super) fn install_line_id(
    install: InstallShown,
    note: UpdateNote,
) -> Option<(&'static str, Version)> {
    let auto = note == UpdateNote::Automatic;
    Some(match install {
        InstallShown::Nothing => return None,
        InstallShown::NotHere(reason, version) => (not_here_id(reason), version),
        InstallShown::Offered(version) => ("about-install-offered", version),
        InstallShown::Downloading(version) => ("about-install-downloading", version),
        InstallShown::Ready(version) if auto => ("about-install-ready-automatic", version),
        InstallShown::Ready(version) => ("about-install-ready", version),
        InstallShown::ReadyHeld(version) => ("about-install-ready-held", version),
        InstallShown::Installing(version) => ("about-install-installing", version),
        InstallShown::Failed(InstallRetry::Again, version) if auto => {
            ("about-install-failed-again-automatic", version)
        }
        InstallShown::Failed(InstallRetry::Again, version) => {
            ("about-install-failed-again", version)
        }
        InstallShown::Failed(InstallRetry::ByHand, version) => {
            ("about-install-failed-by-hand", version)
        }
        InstallShown::FetchFailed(InstallRetry::Again, version) if auto => {
            ("about-install-fetch-failed-again", version)
        }
        InstallShown::FetchFailed(InstallRetry::Again, version) => {
            ("about-install-fetch-failed-press", version)
        }
        InstallShown::FetchFailed(InstallRetry::ByHand, version) => {
            ("about-install-fetch-failed-by-hand", version)
        }
    })
}

/// The message of `shown`'s install line: the Windows sentence where one
/// is given, else [`install_line_id`]'s; and the version it names.
pub(super) fn status_line_id(shown: &ResultShown) -> Option<(&'static str, Version)> {
    let (id, version) = install_line_id(shown.install, shown.note)?;
    Some((shown.setup_line.map_or(id, setup_line_id), version))
}

/// The message of a Windows install's sentence.
fn setup_line_id(line: SetupLine) -> &'static str {
    match line {
        SetupLine::NotThisCopy => "about-install-not-this-copy",
        SetupLine::ReaderHolds => "about-setup-reader",
        SetupLine::Waiting => "about-setup-waiting",
        SetupLine::Stayed => "about-setup-stayed",
        SetupLine::Refused => "about-setup-refused",
        SetupLine::NotInstalled => "about-setup-not-installed",
        SetupLine::ReadyAtOpening => "about-install-ready-at-opening",
        SetupLine::ReadyPress => "about-install-ready",
        SetupLine::FetchPress => "about-install-fetch-failed-press",
    }
}

/// The message that says why this copy cannot install a newer version.
/// Outside `/Applications/Garim.app` it says only that this copy cannot:
/// such a copy may already lie in Applications to the user's eyes (a
/// translocated one), and what to do stands in the line above
/// ([`ResultShown::cannot_update`]).
fn not_here_id(reason: InstallNotHere) -> &'static str {
    match reason {
        InstallNotHere::NotThisMac => "about-install-not-this-mac",
        InstallNotHere::CameraOff => "about-install-camera-off",
        InstallNotHere::CannotChange => "about-install-cannot-change",
        InstallNotHere::NotInApplications | InstallNotHere::NotThisCopy => {
            "about-install-not-this-copy"
        }
    }
}

/// `status`, `t4-regular`, padded as a row, its node a label with the
/// status's id and live setting.
fn status_line(ui: &mut Ui, status: &Status) {
    padded(ui, ROW, |ui| {
        let width = ui.available_width();
        let wrap = TextWrapMode::Wrap;
        let galley = settings_view::text(ui, &status.text, &tokens::T4_REGULAR, width, wrap, false);
        let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
        ui.painter()
            .galley(rect.left_top(), galley, Color32::PLACEHOLDER);
        let response = ui.interact(rect, status.id, Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::Label, true, &status.text));
        if let Some(live) = status.live {
            ui.ctx()
                .accesskit_node_builder(response.id, |node| node.set_live(live));
        }
    });
}

/// `.row`'s padding: 12 above and below, 16 at the sides.
pub(crate) const ROW: Margin = Margin::symmetric(space::X4 as i8, space::X3 as i8);
/// `.list-header`'s padding: 16 above and at the sides, 8 below.
pub(crate) const HEADER: Margin = Margin {
    left: space::X4 as i8,
    right: space::X4 as i8,
    top: space::X4 as i8,
    bottom: space::X2 as i8,
};

/// `add` inside `margin`, as wide as the list.
pub(crate) fn padded(ui: &mut Ui, margin: Margin, add: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

/// `.list-header`, as Settings' group names, laid out and placed as a
/// stock label would be, but with a heading's node whose name is the text:
/// egui gives a stock label's text as its value, and AccessKit names a
/// node from its value only for the label role.
pub(crate) fn header(ui: &mut Ui, label: &str) {
    header_in(ui, label, None);
}

/// [`header`], its node tagged with `language` when one is given (a
/// heading in another language than the window's).
pub(crate) fn header_in(ui: &mut Ui, label: &str, language: Option<&str>) {
    padded(ui, HEADER, |ui| {
        let width = ui.available_width();
        let wrap = TextWrapMode::Wrap;
        let galley = settings_view::text(ui, label, &tokens::T4_BOLD, width, wrap, false);
        let (rect, response) = ui.allocate_exact_size(galley.size(), Sense::hover());
        ui.painter()
            .galley(rect.left_top(), galley, Color32::PLACEHOLDER);
        response.widget_info(|| WidgetInfo::labeled(Role::Heading, true, label));
        if let Some(language) = language {
            ui.ctx()
                .accesskit_node_builder(response.id, |node| node.set_language(language));
        }
    });
}

/// A row that opens another screen inside the window, as Settings'
/// information rows and the licence screen's link to the full text are:
/// a link by the WAI-ARIA practices (it opens a screen, it changes no
/// setting), the list's width and [`size::ROW_MIN`] tall, its widget id
/// `id`; focusable, a click, Enter or Space activates it once per press
/// ([`pressed`]), the focus ring shows while it has the focus, and the
/// keyboard's focus brings it into view. Its name on the left, cut with an
/// ellipsis when short of room; the chevron at its end; `value`, when
/// given, before the chevron (`.suffix`) and as the link's description.
/// `Some(by_pointer)` when it was activated in this pass, `by_pointer`
/// true when the primary pointer button did it.
pub(crate) fn chevron_row(ui: &mut Ui, id: Id, name: &str, value: Option<&str>) -> Option<bool> {
    let palette = tokens::palette(ui.ctx().theme());
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, size::ROW_MIN), Sense::hover());
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Link, true, name));
    if let Some(value) = value {
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_description(value));
    }
    let pointer = ui.input(|input| input.pointer.any_pressed() || input.pointer.any_released());
    if response.gained_focus() && !pointer {
        bring_into_view(ui, rect);
    }
    let painter = ui.painter();
    if response.has_focus() {
        focus_ring(painter, rect.shrink(RING_INSET), radius::R2, palette);
    }
    let chevron_centre = pos2(rect.right() - space::X4 - CHEVRON / 2.0, rect.center().y);
    let colour = palette.fg_neutral.color32();
    icons::paint(painter, Icon::ChevronRight, chevron_centre, CHEVRON, colour);
    let suffix_right = chevron_centre.x - CHEVRON / 2.0 - space::X1;
    let name_end = paint_suffix(ui, rect, suffix_right, value);
    paint_row_name(ui, rect, name, name_end);
    pressed(ui, &response).then(|| response.clicked_by(egui::PointerButton::Primary))
}

/// The chevron's box: the bar's icon box.
pub(crate) const CHEVRON: f32 = 18.0;

/// Paints `suffix`, when given, in `.suffix`'s style, its right edge at
/// `right` and centred on `rect`; where the row's name must end.
fn paint_suffix(ui: &Ui, rect: Rect, right: f32, suffix: Option<&str>) -> f32 {
    let Some(value) = suffix else {
        return right - BODY_END;
    };
    let cut = TextWrapMode::Truncate;
    let shown = settings_view::text(ui, value, &tokens::T4_REGULAR, f32::INFINITY, cut, true);
    let left = right - shown.size().x;
    let at = pos2(left, rect.center().y - shown.size().y / 2.0);
    ui.painter().galley(at, shown, Color32::PLACEHOLDER);
    left - BODY_END
}

/// Paints `name` at `rect`'s padding, centred on it, cut with an ellipsis
/// before `end`.
fn paint_row_name(ui: &Ui, rect: Rect, name: &str, end: f32) {
    let left = rect.left() + space::X4;
    let cut = TextWrapMode::Truncate;
    let label = settings_view::text(ui, name, &tokens::T5_REGULAR, end - left, cut, false);
    let at = pos2(left, rect.center().y - label.size().y / 2.0);
    ui.painter().galley(at, label, Color32::PLACEHOLDER);
}

/// `label` in `token`'s style, wrapped to the list's width, in
/// `fg-neutral`, or `fg-neutral-muted` when `muted`; not selectable.
pub(crate) fn text(ui: &mut Ui, label: &str, token: &TextToken, muted: bool) {
    let palette = tokens::palette(ui.ctx().theme());
    let colour = if muted {
        palette.fg_neutral_muted
    } else {
        palette.fg_neutral
    };
    let rich = fonts::rich(label, token).color(colour.color32());
    ui.add(egui::Label::new(rich).wrap().selectable(false));
}

/// One `.row` at least 46 tall: `name` on the left, `suffix` at its end.
fn row(ui: &mut Ui, name: &str, suffix: impl FnOnce(&mut Ui)) {
    row_of_height(ui, name, size::ROW_MIN - 2.0 * space::X3, suffix);
}

/// [`row`] with its content at least `height` tall, `name` and `suffix`
/// centred on it.
fn row_of_height(ui: &mut Ui, name: &str, height: f32, suffix: impl FnOnce(&mut Ui)) {
    padded(ui, ROW, |ui| {
        let layout = Layout::left_to_right(Align::Center);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), height), layout, |ui| {
            ui.set_min_height(height);
            text(ui, name, &tokens::T5_REGULAR, false);
            ui.with_layout(Layout::right_to_left(Align::Center), suffix);
        });
    });
}

/// `.suffix`: `t4-regular`, muted, never a link.
fn plain(ui: &mut Ui, value: &str) {
    text(ui, value, &tokens::T4_REGULAR, true);
}

/// An address row as a link, built as Settings' opening rows: one
/// interactive rect the list's width and [`size::ROW_MIN`] tall, its node a
/// `Link` named `name` and described by `value`, the address shown. The
/// name on the left, cut with an ellipsis when short of room; the address
/// (`.suffix`) and the external-link glyph at the end, never cut. The
/// focus ring shows while it has the focus, and it is brought into view
/// when the keyboard gives it the focus. Whether it was activated
/// ([`pressed`]).
fn link_row(ui: &mut Ui, id: Id, name: &str, value: &str) -> bool {
    let palette = tokens::palette(ui.ctx().theme());
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, size::ROW_MIN), Sense::hover());
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Link, true, name));
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_description(value));
    let pointer = ui.input(|input| input.pointer.any_pressed() || input.pointer.any_released());
    if response.gained_focus() && !pointer {
        bring_into_view(ui, rect);
    }
    let painter = ui.painter();
    if response.has_focus() {
        focus_ring(painter, rect.shrink(RING_INSET), radius::R2, palette);
    }
    let glyph_centre = pos2(rect.right() - space::X4 - GLYPH / 2.0, rect.center().y);
    let colour = palette.fg_neutral.color32();
    icons::paint(painter, Icon::ExternalLink, glyph_centre, GLYPH, colour);
    let cut = TextWrapMode::Truncate;
    let address = settings_view::text(ui, value, &tokens::T4_REGULAR, f32::INFINITY, cut, true);
    let suffix_right = glyph_centre.x - GLYPH / 2.0 - space::X1;
    let suffix_left = suffix_right - address.size().x;
    let centre_y = rect.center().y;
    let address_at = pos2(suffix_left, centre_y - address.size().y / 2.0);
    painter.galley(address_at, address, Color32::PLACEHOLDER);
    let room = suffix_left - BODY_END - (rect.left() + space::X4);
    let label = settings_view::text(ui, name, &tokens::T5_REGULAR, room, cut, false);
    let label_at = pos2(rect.left() + space::X4, centre_y - label.size().y / 2.0);
    painter.galley(label_at, label, Color32::PLACEHOLDER);
    pressed(ui, &response)
}

/// The glyph's box: the bar's icon box, as the chevron's. The glyph,
/// Lucide's external link, says the row leaves the app, where Settings'
/// chevron leads to a screen inside it.
const GLYPH: f32 = 18.0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Locale;
    use crate::window::test_support::{Tree, each_shape, frame, key, themed};
    use egui::epaint::{Shape, TextShape};

    /// The one text shape painted in `tree`.
    fn one_text(tree: &Tree) -> TextShape {
        let mut found = Vec::new();
        each_shape(tree, &mut |shape| {
            if let Shape::Text(text) = shape {
                found.push(text.clone());
            }
        });
        assert_eq!(found.len(), 1, "{} text shapes", found.len());
        found.remove(0)
    }

    /// The text shape `draw` paints and the cursor's top after it, in a
    /// fresh window of the usual width.
    fn drawn(draw: impl Fn(&mut Ui)) -> (TextShape, f32) {
        let mut after = 0.0;
        let tree = frame(&themed(), Vec::new(), |ui| {
            draw(ui);
            after = ui.cursor().top();
        });
        (one_text(&tree), after)
    }

    /// The row as the window gives it with `install` under `note`, no check
    /// running.
    fn with_install(install: InstallShown, note: UpdateNote) -> ResultShown {
        ResultShown {
            look: UpdateLook::Idle,
            presses: 0,
            finished: 0,
            live: false,
            note,
            install,
            install_presses: 0,
            install_changes: 0,
            install_live: false,
            leaving_note: false,
            setup_line: None,
            outcome: None,
            cannot_update: false,
        }
    }

    /// What 버전 draws for one pass of the Windows install: the line's
    /// message, whether 지금 설치 is drawn and enabled, and whether the
    /// releases page's row stands; under a found newer version, no check
    /// running, the pressed note (Windows checks only on a press).
    fn windows_row(
        shown: crate::updater::setup::Shown,
    ) -> (InstallShown, &'static str, Option<bool>, bool) {
        let row = ResultShown {
            look: UpdateLook::Newer {
                version: Version::parse("0.2.0").expect("a version"),
                released: "2026-12-31".to_owned(),
            },
            setup_line: shown.line,
            ..with_install(shown.install, UpdateNote::Pressed)
        };
        let id = status_line_id(&row).map_or("", |(id, _)| id);
        (row.install, id, install_enabled(&row), releases_shown(&row))
    }

    /// Each line of the Windows install's list, first match first, with
    /// what 버전 draws for it.
    #[test]
    fn each_windows_state_shows_its_own_sentence() {
        use crate::platform::SweepState;
        use crate::updater::setup::{Exit, Facts, Origin, Outcome, Phase, shown};
        use crate::updater::{Fetched, Found, InstallNotHere, RunFacts, UpdateFile};
        use garim_vcam::ReaderCount;
        let v = |text: &str| Version::parse(text).expect("a version");
        let (v1, v2) = (v("0.2.0"), v("0.3.0"));
        let found_v1 = Found::scripted(v1, true);
        let found_v2 = Found::scripted(v2, true);
        let no_file = Found::scripted(v1, false);
        let file = UpdateFile {
            version: v1,
            name: "Garim-0.2.0-windows-x64-setup.exe".to_owned(),
            size: 7,
            sha256: "0".repeat(64),
            target: crate::updater::Target::WindowsX64,
        };
        let run = |fetched, found_refused| RunFacts {
            extension: crate::updater::Extension::Unknown,
            sweep: SweepState::NotClean,
            fetched,
            stopped: false,
            found_refused,
        };
        let quiet = run(Fetched::None, false);
        let ready = run(Fetched::Ready(&v1), false);
        let running = run(Fetched::Running(&v1), false);
        let passing = run(Fetched::FailedPassing(&v1), false);
        let refused = run(Fetched::None, true);
        let origin = Origin::Pressed;
        let (idle, waiting) = (
            Phase::Idle,
            Phase::Waiting {
                file: file.clone(),
                origin,
            },
        );
        let (stayed, closing) = (
            Phase::Stayed {
                file: file.clone(),
                origin,
            },
            Phase::Closing { file: file.clone() },
        );
        let nothing_stored = crate::settings::Tried::No;
        let facts = |found, run, phase, last, readers| Facts {
            found,
            in_place: true,
            release: true,
            run,
            phase,
            last,
            readers_now: readers,
            stored: &nothing_stored,
            refused: None,
            auto_on: true,
        };
        let none = ReaderCount::Known(0);
        let one = ReaderCount::Known(1);
        let ended = |exit| Some(Outcome { exit, version: v1 });
        use crate::updater::InstallRetry::{Again, ByHand};
        use InstallShown as I;
        type Drawn = (InstallShown, &'static str, Option<bool>, bool);
        let rows: Vec<(&str, Facts<'_>, Drawn)> = vec![
            (
                "not in place",
                Facts {
                    in_place: false,
                    ..facts(Some(&found_v1), &quiet, &idle, None, none)
                },
                (
                    I::NotHere(InstallNotHere::NotThisCopy, v1),
                    "about-install-not-this-copy",
                    None,
                    true,
                ),
            ),
            (
                "a debug build, named by its ready file",
                Facts {
                    release: false,
                    ..facts(Some(&found_v2), &ready, &idle, None, none)
                },
                (
                    I::NotHere(InstallNotHere::NotThisCopy, v1),
                    "about-install-not-this-copy",
                    None,
                    true,
                ),
            ),
            (
                "not in place and nothing found",
                Facts {
                    in_place: false,
                    ..facts(None, &quiet, &idle, None, none)
                },
                (I::Nothing, "", None, true),
            ),
            (
                "waiting, with a ready download",
                facts(Some(&found_v1), &ready, &waiting, None, none),
                (I::Installing(v1), "about-setup-waiting", Some(false), false),
            ),
            (
                "stayed",
                facts(Some(&found_v1), &ready, &stayed, None, one),
                (I::Installing(v1), "about-setup-stayed", Some(false), false),
            ),
            (
                "closing",
                facts(Some(&found_v2), &quiet, &closing, None, none),
                (I::Installing(v1), "about-setup-waiting", Some(false), false),
            ),
            (
                "downloading",
                facts(Some(&found_v1), &running, &idle, None, one),
                (I::Downloading(v1), "about-install-downloading", None, false),
            ),
            (
                "refused, with the releases row",
                facts(Some(&found_v1), &ready, &idle, ended(Exit::Refused), one),
                (
                    I::Failed(Again, v1),
                    "about-setup-refused",
                    Some(true),
                    true,
                ),
            ),
            (
                "a known reader after a start that installed nothing",
                facts(
                    Some(&found_v1),
                    &ready,
                    &idle,
                    ended(Exit::NotInstalled),
                    one,
                ),
                (I::ReadyHeld(v1), "about-setup-reader", Some(true), false),
            ),
            (
                "not installed",
                facts(
                    Some(&found_v1),
                    &ready,
                    &idle,
                    ended(Exit::NotInstalled),
                    none,
                ),
                (
                    I::Failed(Again, v1),
                    "about-setup-not-installed",
                    Some(true),
                    true,
                ),
            ),
            (
                "ready, an unknown count",
                facts(Some(&found_v1), &ready, &idle, None, ReaderCount::Unknown),
                (I::Ready(v1), AT_OPENING, Some(true), false),
            ),
            (
                "a ready file of an older version is named and installed by its own record",
                facts(Some(&found_v2), &ready, &idle, None, none),
                (I::Ready(v1), AT_OPENING, Some(true), false),
            ),
            (
                "ready, with the setting off",
                Facts {
                    auto_on: false,
                    ..facts(Some(&found_v1), &ready, &idle, None, none)
                },
                (I::Ready(v1), "about-install-ready", Some(true), false),
            ),
            (
                "nothing found",
                facts(None, &quiet, &idle, None, none),
                (I::Nothing, "", None, true),
            ),
            (
                "no file for the target",
                facts(Some(&no_file), &quiet, &idle, None, none),
                (I::Nothing, "", None, true),
            ),
            (
                "a fetch that failed in passing",
                facts(Some(&found_v1), &passing, &idle, None, none),
                (
                    I::FetchFailed(Again, v1),
                    "about-install-fetch-failed-press",
                    Some(true),
                    true,
                ),
            ),
            (
                "the found file refused in this run",
                facts(Some(&found_v1), &refused, &idle, None, none),
                (
                    I::FetchFailed(ByHand, v1),
                    "about-install-fetch-failed-by-hand",
                    None,
                    true,
                ),
            ),
            (
                "a changed v1 with v2 found",
                facts(Some(&found_v2), &quiet, &idle, None, none),
                (I::Offered(v2), "about-install-offered", Some(true), true),
            ),
            (
                "offered",
                facts(Some(&found_v1), &quiet, &idle, None, one),
                (I::Offered(v1), "about-install-offered", Some(true), true),
            ),
        ];
        for (name, facts, expected) in rows {
            assert_eq!(windows_row(shown(&facts)), expected, "{name}");
        }
    }

    // Which line of 버전 tells the user an announced update was not
    // installed.

    /// `install` with the Windows `line`, under `look`.
    fn windows_result(
        install: InstallShown,
        line: Option<SetupLine>,
        look: UpdateLook,
    ) -> ResultShown {
        ResultShown {
            look,
            setup_line: line,
            ..with_install(install, UpdateNote::Automatic)
        }
    }

    fn v(text: &str) -> Version {
        Version::parse(text).expect("a version")
    }

    /// A pin (it passes without the change it guards): it fails if
    /// `install_line` and `status` ever disagree on which line is drawn.
    /// Over every install state, each Windows sentence and the looks a
    /// check can have, `install_line` is the line `status` draws: the same
    /// text, or no install line where `status` draws the check's.
    #[test]
    fn the_install_line_is_what_status_draws() {
        use InstallRetry::{Again, ByHand};
        let strings = Strings::for_system(Locale::En, System::Windows);
        let version = v("0.2.0");
        let installs = [
            InstallShown::Nothing,
            InstallShown::NotHere(crate::updater::InstallNotHere::NotThisCopy, version),
            InstallShown::Offered(version),
            InstallShown::Downloading(version),
            InstallShown::Ready(version),
            InstallShown::ReadyHeld(version),
            InstallShown::Installing(version),
            InstallShown::Failed(Again, version),
            InstallShown::Failed(ByHand, version),
            InstallShown::FetchFailed(Again, version),
            InstallShown::FetchFailed(ByHand, version),
        ];
        let lines = [
            None,
            Some(SetupLine::ReaderHolds),
            Some(SetupLine::Refused),
            Some(SetupLine::NotInstalled),
            Some(SetupLine::ReadyAtOpening),
            Some(SetupLine::ReadyPress),
            Some(SetupLine::FetchPress),
        ];
        let looks = [UpdateLook::Idle, UpdateLook::Checking, UpdateLook::UpToDate];
        let mut drawn = 0;
        for install in installs {
            for line in lines {
                for look in looks.clone() {
                    let result = windows_result(install, line, look);
                    let case = format!("{install:?} {line:?} {:?}", result.look);
                    let text = status(&strings, &result).map(|status| status.text);
                    match install_line(&result) {
                        Some((id, version)) => {
                            drawn += 1;
                            assert_eq!(text, Some(strings.install_line(id, &version)), "{case}");
                        }
                        None => {
                            let check = look_status(&strings, &result).map(|status| status.text);
                            let under = strings.label(UPDATE_CHECKING_ID);
                            let checking = text.as_deref() == Some(under.as_str());
                            assert!(text == check || checking, "{case}");
                        }
                    }
                }
            }
        }
        assert!(drawn > 0);
    }

    /// While a check runs, 버전 draws the check's line, not the install's:
    /// nothing is told.
    #[test]
    fn a_checking_pass_tells_nothing() {
        let version = v("0.2.0");
        let failed = InstallShown::Failed(InstallRetry::Again, version);
        let line = Some(SetupLine::NotInstalled);
        let checking = windows_result(failed, line, UpdateLook::Checking);
        assert!(!tells(&checking, version));
        let idle = windows_result(failed, line, UpdateLook::Idle);
        assert!(tells(&idle, version));
        let refused = windows_result(failed, Some(SetupLine::Refused), UpdateLook::Idle);
        assert!(tells(&refused, version));
    }

    #[test]
    fn the_reader_holds_line_tells_nothing() {
        let version = v("0.2.0");
        let held = InstallShown::ReadyHeld(version);
        let result = windows_result(held, Some(SetupLine::ReaderHolds), UpdateLook::Idle);
        assert!(!tells(&result, version));
        let ready = windows_result(InstallShown::Ready(version), None, UpdateLook::Idle);
        assert!(!tells(&ready, version));
    }

    #[test]
    fn the_not_installed_line_of_another_version_tells_nothing() {
        let failed = InstallShown::Failed(InstallRetry::Again, v("0.2.0"));
        for line in [SetupLine::NotInstalled, SetupLine::Refused] {
            let result = windows_result(failed, Some(line), UpdateLook::Idle);
            assert!(!tells(&result, v("0.3.0")), "{line:?}");
        }
    }

    /// After Setup found its file changed, 버전 offers the version by hand:
    /// that line tells it, for its own version only.
    #[test]
    fn the_fetch_failed_by_hand_line_tells_a_changed_file() {
        let version = v("0.2.0");
        let by_hand = InstallShown::FetchFailed(InstallRetry::ByHand, version);
        let result = windows_result(by_hand, None, UpdateLook::Idle);
        assert!(tells(&result, version));
        assert!(!tells(&result, v("0.3.0")));
        let again = InstallShown::FetchFailed(InstallRetry::Again, version);
        assert!(!tells(
            &windows_result(again, None, UpdateLook::Idle),
            version
        ));
    }

    /// A start's outcome is shown beside a ready file of its own version
    /// only: a ready file of another version is ready, with the sentence of
    /// a file Garim would start by itself (the setting on, nothing stored)
    /// and no releases row.
    #[test]
    fn the_outcome_is_shown_only_beside_its_own_version() {
        use crate::platform::SweepState;
        use crate::updater::setup::{Exit, Facts, Outcome, Phase, shown};
        use crate::updater::{Fetched, Found, InstallRetry, RunFacts};
        use garim_vcam::ReaderCount;
        let v = |text: &str| Version::parse(text).expect("a version");
        let (v1, v2) = (v("0.2.0"), v("0.3.0"));
        let found = Found::scripted(v2, true);
        for (exit, id) in [
            (Exit::NotInstalled, "about-setup-not-installed"),
            (Exit::Refused, "about-setup-refused"),
        ] {
            for (ready, expected) in [
                (v2, (InstallShown::Ready(v2), AT_OPENING, Some(true), false)),
                (
                    v1,
                    (
                        InstallShown::Failed(InstallRetry::Again, v1),
                        id,
                        Some(true),
                        true,
                    ),
                ),
            ] {
                let run = RunFacts {
                    extension: crate::updater::Extension::Unknown,
                    sweep: SweepState::NotClean,
                    fetched: Fetched::Ready(&ready),
                    stopped: false,
                    found_refused: false,
                };
                let facts = Facts {
                    found: Some(&found),
                    in_place: true,
                    release: true,
                    run: &run,
                    phase: &Phase::Idle,
                    last: Some(Outcome { exit, version: v1 }),
                    readers_now: ReaderCount::Known(0),
                    stored: &crate::settings::Tried::No,
                    refused: None,
                    auto_on: true,
                };
                assert_eq!(windows_row(shown(&facts)), expected, "{exit:?} {ready:?}");
            }
        }
    }

    /// The Windows sentence of a ready file Garim would announce and start
    /// by itself.
    const AT_OPENING: &str = "about-install-ready-at-opening";

    /// One Windows pass over 0.2.0: its file ready (or its fetch failed in
    /// passing, with 0.2.0 found), and what decides the line around it.
    #[derive(Clone)]
    struct Case {
        fetch_failed: bool,
        stored: crate::settings::Tried,
        refused: Option<Version>,
        auto_on: bool,
        readers: garim_vcam::ReaderCount,
        last: Option<crate::updater::setup::Exit>,
        phase: crate::updater::setup::Phase,
        in_place: bool,
    }

    /// A ready 0.2.0 that Garim would start by itself: the setting on,
    /// nothing stored, none refused, no reader, idle, in place.
    fn ready_case() -> Case {
        Case {
            fetch_failed: false,
            stored: crate::settings::Tried::No,
            refused: None,
            auto_on: true,
            readers: garim_vcam::ReaderCount::Known(0),
            last: None,
            phase: crate::updater::setup::Phase::Idle,
            in_place: true,
        }
    }

    /// [`ready_case`] with the fetch of 0.2.0 failed in passing instead.
    fn fetch_failed_case() -> Case {
        Case {
            fetch_failed: true,
            ..ready_case()
        }
    }

    /// What `shown` gives for `case`.
    fn shown_for(case: &Case) -> crate::updater::setup::Shown {
        use crate::platform::SweepState;
        use crate::updater::setup::{Facts, Outcome, shown};
        use crate::updater::{Fetched, Found, RunFacts};
        let version = v("0.2.0");
        let found = Found::scripted(version, true);
        let fetched = if case.fetch_failed {
            Fetched::FailedPassing(&version)
        } else {
            Fetched::Ready(&version)
        };
        let run = RunFacts {
            extension: crate::updater::Extension::Unknown,
            sweep: SweepState::NotClean,
            fetched,
            stopped: false,
            found_refused: false,
        };
        shown(&Facts {
            found: Some(&found),
            in_place: case.in_place,
            release: true,
            run: &run,
            phase: &case.phase,
            last: case.last.map(|exit| Outcome { exit, version }),
            readers_now: case.readers,
            stored: &case.stored,
            refused: case.refused.as_ref(),
            auto_on: case.auto_on,
        })
    }

    /// `(name, case)` rows, each expected to give `expected`.
    fn assert_each(rows: &[(&str, Case)], expected: crate::updater::setup::Shown) {
        for (name, case) in rows {
            assert_eq!(shown_for(case), expected, "{name}");
        }
    }

    /// A ready file Garim would announce and start by itself says so,
    /// whatever other version is stored or was refused, also while the
    /// notice stands on it.
    #[test]
    fn a_ready_file_garim_would_start_says_at_the_next_opening() {
        use crate::settings::Tried;
        let notice = crate::updater::setup::Phase::Notice {
            file: crate::updater::UpdateFile {
                version: v("0.2.0"),
                name: "Garim-0.2.0-windows-x64-setup.exe".to_owned(),
                size: 7,
                sha256: "0".repeat(64),
                target: crate::updater::Target::WindowsX64,
            },
            drawn: std::time::Duration::ZERO,
        };
        let rows = [
            ("nothing stored", ready_case()),
            (
                "an older version stored",
                Case {
                    stored: Tried::Version(v("0.1.0")),
                    ..ready_case()
                },
            ),
            (
                "a newer version stored",
                Case {
                    stored: Tried::Version(v("0.3.0")),
                    ..ready_case()
                },
            ),
            (
                "another version refused",
                Case {
                    refused: Some(v("0.3.0")),
                    ..ready_case()
                },
            ),
            (
                "under the notice",
                Case {
                    phase: notice,
                    ..ready_case()
                },
            ),
        ];
        let expected = crate::updater::setup::Shown {
            install: InstallShown::Ready(v("0.2.0")),
            line: Some(SetupLine::ReadyAtOpening),
        };
        assert_each(&rows, expected);
    }

    /// A ready file whose version Garim will not start by itself (stored,
    /// unreadable, or its store failed in this run) says only a press
    /// installs it.
    #[test]
    fn a_ready_file_already_tried_says_press() {
        use crate::settings::Tried;
        let rows = [
            (
                "this version stored",
                Case {
                    stored: Tried::Version(v("0.2.0")),
                    ..ready_case()
                },
            ),
            (
                "the stored value unreadable",
                Case {
                    stored: Tried::Unreadable,
                    ..ready_case()
                },
            ),
            (
                "this version refused in this run",
                Case {
                    refused: Some(v("0.2.0")),
                    ..ready_case()
                },
            ),
        ];
        let expected = crate::updater::setup::Shown {
            install: InstallShown::Ready(v("0.2.0")),
            line: Some(SetupLine::ReadyPress),
        };
        assert_each(&rows, expected);
    }

    #[test]
    fn a_ready_file_with_the_setting_off_says_press() {
        let off = Case {
            auto_on: false,
            ..ready_case()
        };
        let expected = crate::updater::setup::Shown {
            install: InstallShown::Ready(v("0.2.0")),
            line: Some(SetupLine::ReadyPress),
        };
        assert_each(&[("the setting off", off)], expected);
    }

    /// An unknown count does not hold a press, so the file is plainly
    /// ready; that showing makes no attempt, which the line's limit names.
    #[test]
    fn a_ready_file_with_an_unknown_count_still_says_at_the_next_opening() {
        let unknown = Case {
            readers: garim_vcam::ReaderCount::Unknown,
            ..ready_case()
        };
        let expected = crate::updater::setup::Shown {
            install: InstallShown::Ready(v("0.2.0")),
            line: Some(SetupLine::ReadyAtOpening),
        };
        assert_each(&[("an unknown count", unknown)], expected);
    }

    /// The copy's place, a known reader and the last start's outcome of
    /// this version come before either ready line.
    #[test]
    fn a_known_reader_or_the_last_outcome_come_before_the_ready_lines() {
        use crate::updater::setup::{Exit, Shown};
        let version = v("0.2.0");
        let rows = [
            (
                Case {
                    in_place: false,
                    ..ready_case()
                },
                Shown {
                    install: InstallShown::NotHere(
                        crate::updater::InstallNotHere::NotThisCopy,
                        version,
                    ),
                    line: Some(SetupLine::NotThisCopy),
                },
            ),
            (
                Case {
                    readers: garim_vcam::ReaderCount::Known(1),
                    ..ready_case()
                },
                Shown {
                    install: InstallShown::ReadyHeld(version),
                    line: Some(SetupLine::ReaderHolds),
                },
            ),
            (
                Case {
                    last: Some(Exit::Refused),
                    ..ready_case()
                },
                Shown {
                    install: InstallShown::Failed(InstallRetry::Again, version),
                    line: Some(SetupLine::Refused),
                },
            ),
            (
                Case {
                    last: Some(Exit::NotInstalled),
                    ..ready_case()
                },
                Shown {
                    install: InstallShown::Failed(InstallRetry::Again, version),
                    line: Some(SetupLine::NotInstalled),
                },
            ),
        ];
        for (case, expected) in rows {
            assert_eq!(shown_for(&case), expected, "{expected:?}");
        }
    }

    /// A fetch that failed in passing of a version Garim will not fetch by
    /// itself (stored, unreadable, or the setting off) says only a press
    /// fetches it again.
    #[test]
    fn a_failed_fetch_garim_will_not_repeat_says_press() {
        use crate::settings::Tried;
        let rows = [
            (
                "this version stored",
                Case {
                    stored: Tried::Version(v("0.2.0")),
                    ..fetch_failed_case()
                },
            ),
            (
                "the stored value unreadable",
                Case {
                    stored: Tried::Unreadable,
                    ..fetch_failed_case()
                },
            ),
            (
                "the setting off",
                Case {
                    auto_on: false,
                    ..fetch_failed_case()
                },
            ),
        ];
        let expected = crate::updater::setup::Shown {
            install: InstallShown::FetchFailed(InstallRetry::Again, v("0.2.0")),
            line: Some(SetupLine::FetchPress),
        };
        assert_each(&rows, expected);
    }

    /// A fetch that failed in passing of a version Garim would fetch by
    /// itself keeps the note's own line.
    #[test]
    fn a_failed_fetch_garim_would_repeat_keeps_its_line() {
        let expected = crate::updater::setup::Shown {
            install: InstallShown::FetchFailed(InstallRetry::Again, v("0.2.0")),
            line: None,
        };
        assert_each(&[("nothing stored", fetch_failed_case())], expected);
    }

    /// The three lines draw their own strings, with the version, in both
    /// languages: the press lines the sentences the other notes draw.
    #[test]
    fn the_new_windows_lines_draw_their_strings() {
        let version = v("0.2.0");
        let rows = [
            (
                SetupLine::ReadyAtOpening,
                AT_OPENING,
                "The new version is downloaded: 0.2.0. Press Install now to install it. Otherwise, when Garim's window is next opened and no program is using Garim Camera, Garim says so and then tries to install it.",
                "새 버전을 받았어요: 0.2.0. 지금 설치를 누르면 설치해요. 누르지 않아도 다음에 가림 창을 열 때 가림 카메라를 쓰는 프로그램이 없으면 가림이 알린 뒤 설치를 시도해요.",
            ),
            (
                SetupLine::ReadyPress,
                "about-install-ready",
                "The new version is downloaded: 0.2.0. Press Install now to install it.",
                "새 버전을 받았어요: 0.2.0. 지금 설치를 누르면 설치해요.",
            ),
            (
                SetupLine::FetchPress,
                "about-install-fetch-failed-press",
                "Could not download the new version: 0.2.0. Press Install now to try again.",
                "새 버전을 받지 못했어요: 0.2.0. 지금 설치를 누르면 다시 받아요.",
            ),
        ];
        let en = Strings::for_system(Locale::En, System::Windows);
        let ko = Strings::for_system(Locale::Ko, System::Windows);
        for (line, id, english, korean) in rows {
            assert_eq!(setup_line_id(line), id, "{line:?}");
            assert_eq!(en.install_line(id, &version), english, "{id}");
            assert_eq!(ko.install_line(id, &version), korean, "{id}");
        }
    }

    /// Under every note a Windows line about a ready file or a failed fetch
    /// is drawn in place of the note's own: never macOS's sentence that
    /// Garim installs while its window is closed, nor that it fetches again
    /// later. With no Windows line (macOS) the automatic note still draws
    /// that sentence.
    #[test]
    fn on_windows_a_ready_file_never_reads_as_the_macos_sentence() {
        let strings = Strings::for_system(Locale::En, System::Windows);
        let version = v("0.2.0");
        let ready = InstallShown::Ready(version);
        let fetch = InstallShown::FetchFailed(InstallRetry::Again, version);
        let automatic = [
            strings.install_line("about-install-ready-automatic", &version),
            strings.install_line("about-install-fetch-failed-again", &version),
        ];
        let drawn = |install, line, note| {
            let result = ResultShown {
                setup_line: line,
                ..with_install(install, note)
            };
            status(&strings, &result).map(|status| status.text)
        };
        for note in EVERY_NOTE {
            for (install, line) in [
                (ready, SetupLine::ReadyAtOpening),
                (ready, SetupLine::ReadyPress),
                (fetch, SetupLine::FetchPress),
            ] {
                let text = drawn(install, Some(line), note).expect("a line");
                assert!(!automatic.contains(&text), "{note:?} {line:?}: {text}");
            }
        }
        let mac = drawn(ready, None, UpdateNote::Automatic);
        assert_eq!(mac.as_ref(), Some(&automatic[0]));
    }

    /// The ready and fetch lines tell nothing of an announced install that
    /// did not happen: a press or Garim's own attempt still lies ahead.
    #[test]
    fn the_ready_and_fetch_lines_tell_nothing() {
        let version = v("0.2.0");
        let ready = InstallShown::Ready(version);
        let fetch = InstallShown::FetchFailed(InstallRetry::Again, version);
        for (install, line) in [
            (ready, SetupLine::ReadyAtOpening),
            (ready, SetupLine::ReadyPress),
            (fetch, SetupLine::FetchPress),
        ] {
            let result = windows_result(install, Some(line), UpdateLook::Idle);
            assert!(!tells(&result, version), "{line:?}");
        }
    }

    const EVERY_NOTE: [UpdateNote; 3] = [
        UpdateNote::Pressed,
        UpdateNote::Automatic,
        UpdateNote::NotByItself,
    ];

    /// A passing failure has the button under every note; its line says
    /// that Garim fetches again by itself only under the automatic note,
    /// and to press under the other two.
    #[test]
    fn a_passing_failure_has_the_button_and_says_who_fetches_again_by_note() {
        let version = Version::parse("0.2.0").expect("a version");
        let failed = InstallShown::FetchFailed(InstallRetry::Again, version);
        for note in EVERY_NOTE {
            let id = if note == UpdateNote::Automatic {
                "about-install-fetch-failed-again"
            } else {
                "about-install-fetch-failed-press"
            };
            assert_eq!(
                install_line_id(failed, note),
                Some((id, version)),
                "{note:?}"
            );
            assert_eq!(install_enabled(&with_install(failed, note)), Some(true));
        }
    }

    /// Under the automatic note `Ready` and the two failures that say
    /// "again" use the lines that say Garim installs or tries by itself;
    /// under `Pressed` and `NotByItself` the pressed lines. `Ready` keeps
    /// its button under every note.
    #[test]
    fn under_the_automatic_note_ready_and_the_failures_say_garim_tries_by_itself() {
        let version = Version::parse("0.2.0").expect("a version");
        let ready = InstallShown::Ready(version);
        let failed = InstallShown::Failed(InstallRetry::Again, version);
        let fetch = InstallShown::FetchFailed(InstallRetry::Again, version);
        for note in EVERY_NOTE {
            let auto = note == UpdateNote::Automatic;
            let expected = if auto {
                [
                    "about-install-ready-automatic",
                    "about-install-failed-again-automatic",
                    "about-install-fetch-failed-again",
                ]
            } else {
                [
                    "about-install-ready",
                    "about-install-failed-again",
                    "about-install-fetch-failed-press",
                ]
            };
            for (state, id) in [ready, failed, fetch].into_iter().zip(expected) {
                assert_eq!(
                    install_line_id(state, note),
                    Some((id, version)),
                    "{note:?}"
                );
            }
            assert_eq!(install_enabled(&with_install(ready, note)), Some(true));
        }
    }

    /// The releases page is the way only for a failure the user fetches by
    /// hand; a failure that says "again after a restart" offers no row.
    #[test]
    fn a_failure_that_says_again_shows_no_releases_row_and_by_hand_shows_it() {
        let version = Version::parse("0.2.0").expect("a version");
        let again = with_install(
            InstallShown::Failed(InstallRetry::Again, version),
            UpdateNote::Pressed,
        );
        let by_hand = with_install(
            InstallShown::Failed(InstallRetry::ByHand, version),
            UpdateNote::Pressed,
        );
        assert!(!releases_shown(&again));
        assert!(releases_shown(&by_hand));
    }

    /// With no install state the page is the way for a newer version found
    /// and for a file this version cannot read, and for no other look.
    #[test]
    fn with_no_install_state_the_releases_row_follows_the_look() {
        let newer = UpdateLook::Newer {
            version: Version::parse("0.2.0").expect("a version"),
            released: "2026-12-31".to_owned(),
        };
        let table = [
            (UpdateLook::Idle, false),
            (UpdateLook::Checking, false),
            (UpdateLook::UpToDate, false),
            (newer, true),
            (UpdateLook::Failed, false),
            (UpdateLook::CannotRead, true),
        ];
        for (look, expected) in table {
            let shown = ResultShown {
                look: look.clone(),
                ..with_install(InstallShown::Nothing, UpdateNote::Pressed)
            };
            assert_eq!(releases_shown(&shown), expected, "{look:?}");
        }
    }

    /// The sentence that leaving stops the installation stands between the
    /// status line and the button row exactly when the view is told so.
    #[test]
    fn the_leaving_sentence_stands_between_the_line_and_the_button_exactly_when_told() {
        let ctx = themed();
        let strings = Strings::for_system(Locale::En, System::Macos);
        let version = Version::parse("0.2.0").expect("a version");
        let leaving = strings.label(INSTALL_LEAVING_ID);
        for told in [false, true] {
            let shown = ResultShown {
                leaving_note: told,
                ..with_install(InstallShown::Installing(version), UpdateNote::Pressed)
            };
            let clip = std::cell::Cell::new(egui::Rect::NOTHING);
            let mut draw = |ui: &mut Ui| {
                update_rows(ui, &strings, System::Macos, &shown);
            };
            let tree = under_a_filler_in(2000.0, &ctx, Vec::new(), &clip, &mut draw);
            let drawn = tree.texts().contains(&leaving);
            assert_eq!(drawn, told);
            if told {
                let line = rect_showing(
                    &tree,
                    &strings.install_line("about-install-installing", &version),
                );
                let sentence = rect_showing(&tree, &leaving);
                let button = rect_showing(&tree, &strings.label(INSTALL_NOW_ID));
                assert!(line.bottom() <= sentence.top(), "{line:?} {sentence:?}");
                assert!(sentence.bottom() <= button.top(), "{sentence:?} {button:?}");
            }
        }
    }

    /// The header, drawn with a heading's node, is laid out and placed
    /// exactly as the stock label it replaced: the same position, galley
    /// rect and wrap width, and the same room taken below it, in each
    /// shipped locale, the pseudo one, and for a text long enough to wrap.
    #[test]
    fn the_header_is_laid_out_as_the_stock_label_was() {
        let mut texts: Vec<String> = Locale::SHIPPED
            .into_iter()
            .chain([Locale::Pseudo])
            .map(|locale| Strings::for_system(locale, System::Macos).label("licences-heading"))
            .collect();
        texts.push(texts[0].repeat(8));
        for text in &texts {
            let (new, new_after) = drawn(|ui| header(ui, text));
            // The form the header had as a stock label.
            let (old, old_after) = drawn(|ui| {
                padded(ui, HEADER, |ui| {
                    super::text(ui, text, &tokens::T4_BOLD, false)
                })
            });
            assert_eq!(new.pos, old.pos, "{text}");
            assert_eq!(new.galley.rect, old.galley.rect, "{text}");
            let wrap = |shape: &TextShape| shape.galley.job.wrap.max_width;
            assert_eq!(wrap(&new), wrap(&old), "{text}");
            assert_eq!(new_after, old_after, "{text}");
        }
        assert!(one_row_more(&texts), "the long text does not wrap");
    }

    /// Whether the last text lays out on more rows than the first.
    fn one_row_more(texts: &[String]) -> bool {
        let rows = |text: &String| drawn(|ui| header(ui, text)).0.galley.rows.len();
        texts
            .last()
            .is_some_and(|long| rows(long) > rows(&texts[0]))
    }

    /// A filler taller than the area, above whatever `draw` draws.
    const FILLER: f32 = 400.0;
    /// The scroll area's height.
    const AREA: f32 = 160.0;

    /// One pass of `draw` in a scroll area [`AREA`] tall, under a
    /// [`FILLER`]; the tree, and the area's clip into `clip`.
    fn under_a_filler(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        clip: &std::cell::Cell<egui::Rect>,
        draw: &mut dyn FnMut(&mut Ui),
    ) -> Tree {
        under_a_filler_in(AREA, ctx, events, clip, draw)
    }

    /// [`under_a_filler`] in a scroll area `area` tall.
    fn under_a_filler_in(
        area: f32,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        clip: &std::cell::Cell<egui::Rect>,
        draw: &mut dyn FnMut(&mut Ui),
    ) -> Tree {
        frame(ctx, events, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("garim-test-filler")
                .max_height(area)
                .auto_shrink([false; 2])
                .animated(false)
                .show(ui, |ui| {
                    clip.set(ui.clip_rect());
                    ui.add_space(FILLER);
                    draw(ui);
                });
        })
    }

    /// The bounds of the node named or valued `text`.
    fn rect_showing(tree: &Tree, text: &str) -> egui::Rect {
        let node = tree
            .nodes
            .iter()
            .find(|node| node.label() == Some(text) || node.value() == Some(text))
            .unwrap_or_else(|| panic!("no {text}"));
        crate::window::test_support::bounds(node)
    }

    /// An address row below the view, reached by Tab, is brought wholly
    /// into the area's view.
    #[test]
    fn a_link_row_reached_by_tab_is_brought_into_view() {
        let ctx = themed();
        let clip = std::cell::Cell::new(egui::Rect::NOTHING);
        let mut draw = |ui: &mut Ui| {
            link_row(ui, Id::unique("garim-test-row"), "Homepage", HOMEPAGE);
        };
        let tree = under_a_filler(&ctx, Vec::new(), &clip, &mut draw);
        let before = rect_showing(&tree, "Homepage");
        assert!(
            !clip.get().contains_rect(before),
            "premise: {before:?} in view"
        );
        under_a_filler(&ctx, key(egui::Key::Tab), &clip, &mut draw);
        let tree = under_a_filler(&ctx, Vec::new(), &clip, &mut draw);
        let after = rect_showing(&tree, "Homepage");
        assert!(
            clip.get().expand(0.5).contains_rect(after),
            "{after:?} not in {:?}",
            clip.get()
        );
    }

    /// 지금 확인 below the view, reached by Tab, is brought into view with
    /// its sentence.
    #[test]
    fn the_check_button_reached_by_tab_is_brought_into_view_with_its_sentence() {
        let ctx = themed();
        let strings = Strings::for_system(Locale::En, System::Macos);
        let shown = ResultShown {
            look: UpdateLook::Idle,
            presses: 0,
            finished: 0,
            live: false,
            note: UpdateNote::Pressed,
            install: InstallShown::Nothing,
            install_presses: 0,
            install_changes: 0,
            install_live: false,
            leaving_note: false,
            setup_line: None,
            outcome: None,
            cannot_update: false,
        };
        let clip = std::cell::Cell::new(egui::Rect::NOTHING);
        let mut draw = |ui: &mut Ui| {
            update_rows(ui, &strings, System::Macos, &shown);
        };
        let (button, sentence) = (
            strings.label(UPDATE_CHECK_ID),
            strings.label(UPDATE_SENTENCE_ID),
        );
        let tree = under_a_filler(&ctx, Vec::new(), &clip, &mut draw);
        let before = rect_showing(&tree, &sentence);
        assert!(
            !clip.get().contains_rect(before),
            "premise: {before:?} in view"
        );
        under_a_filler(&ctx, key(egui::Key::Tab), &clip, &mut draw);
        let tree = under_a_filler(&ctx, Vec::new(), &clip, &mut draw);
        for text in [&button, &sentence] {
            let rect = rect_showing(&tree, text);
            assert!(
                clip.get().expand(0.5).contains_rect(rect),
                "{text}: {rect:?}"
            );
        }
    }

    /// The checking line under an install state is a node of its own, not
    /// the checking line of no state: with the same presses and checks
    /// ended, a state set while a check runs removes the one node and adds
    /// the other, so its live setting is never changed on a living node.
    #[test]
    fn the_checking_node_under_a_state_has_an_id_of_its_own() {
        let strings = Strings::for_system(Locale::En, System::Macos);
        let version = Version::parse("0.2.0").expect("a version");
        let mut shown = ResultShown {
            look: UpdateLook::Checking,
            presses: 1,
            finished: 1,
            live: false,
            note: UpdateNote::Pressed,
            install: InstallShown::Nothing,
            install_presses: 0,
            install_changes: 0,
            install_live: false,
            leaving_note: false,
            setup_line: None,
            outcome: None,
            cannot_update: false,
        };
        let plain = status(&strings, &shown).expect("the checking line");
        shown.install = InstallShown::Offered(version);
        let under = status(&strings, &shown).expect("the checking line");
        let checking = strings.label(UPDATE_CHECKING_ID);
        assert_eq!(
            (plain.text.as_str(), under.text.as_str()),
            (checking.as_str(), checking.as_str())
        );
        assert_ne!(plain.id, under.id);
    }

    /// The update block under `Ready`, below the view of a scroll area
    /// `area` tall, after Tab past 지금 확인 to 지금 설치: the tree of the
    /// pass after, the area's view, and the block's height as the block
    /// itself measures it (from 지금 확인's top to the end of what it laid
    /// out).
    fn install_reached_by_tab(area: f32) -> (Tree, egui::Rect, f32) {
        let ctx = themed();
        let strings = Strings::for_system(Locale::En, System::Macos);
        let version = Version::parse("0.2.0").expect("a version");
        let shown = ResultShown {
            look: UpdateLook::Idle,
            presses: 0,
            finished: 0,
            live: false,
            note: UpdateNote::Pressed,
            install: InstallShown::Ready(version),
            install_presses: 0,
            install_changes: 1,
            install_live: false,
            leaving_note: false,
            setup_line: None,
            outcome: None,
            cannot_update: false,
        };
        let clip = std::cell::Cell::new(egui::Rect::NOTHING);
        let end = std::cell::Cell::new(0.0);
        let mut draw = |ui: &mut Ui| {
            update_rows(ui, &strings, System::Macos, &shown);
            end.set(ui.cursor().min.y);
        };
        let install = strings.label(INSTALL_NOW_ID);
        let tree = under_a_filler_in(area, &ctx, Vec::new(), &clip, &mut draw);
        let before = rect_showing(&tree, &install);
        assert!(
            !clip.get().contains_rect(before),
            "premise: {before:?} in view"
        );
        // The first Tab reaches 지금 확인, the second 지금 설치.
        under_a_filler_in(area, &ctx, key(egui::Key::Tab), &clip, &mut draw);
        under_a_filler_in(area, &ctx, key(egui::Key::Tab), &clip, &mut draw);
        let tree = under_a_filler_in(area, &ctx, Vec::new(), &clip, &mut draw);
        let focused = tree.focus.as_ref().and_then(|node| node.label());
        assert_eq!(focused, Some(install.as_str()));
        let top = rect_showing(&tree, &strings.label(UPDATE_CHECK_ID)).top();
        (tree, clip.get(), end.get() - top)
    }

    /// 지금 설치 below the view, reached by Tab past 지금 확인, in a view
    /// that holds the whole block: the whole block is brought into view,
    /// 지금 확인 and the status line with the button.
    #[test]
    fn the_install_button_reached_by_tab_brings_the_whole_block_into_view_where_it_fits() {
        let (tree, clip, block) = install_reached_by_tab(400.0);
        assert!(block <= clip.height(), "premise: {block} > {clip:?}");
        let strings = Strings::for_system(Locale::En, System::Macos);
        let version = Version::parse("0.2.0").expect("a version");
        let texts = [
            strings.label(UPDATE_CHECK_ID),
            strings.install_line("about-install-ready", &version),
            strings.label(INSTALL_NOW_ID),
        ];
        for text in &texts {
            let rect = rect_showing(&tree, text);
            assert!(
                clip.expand(0.5).contains_rect(rect),
                "{text}: {rect:?} not in {clip:?}"
            );
        }
    }

    /// 지금 설치 reached by Tab in a view shorter than the block: the button
    /// is shown, though the block cut at the view's height would leave it
    /// out.
    #[test]
    fn the_install_button_reached_by_tab_is_shown_where_the_block_is_taller_than_the_view() {
        let (tree, clip, block) = install_reached_by_tab(80.0);
        assert!(block > clip.height(), "premise: {block} fits {clip:?}");
        let install = Strings::for_system(Locale::En, System::Macos).label(INSTALL_NOW_ID);
        let rect = rect_showing(&tree, &install);
        assert!(
            clip.expand(0.5).contains_rect(rect),
            "{rect:?} not in {clip:?}"
        );
    }
}
