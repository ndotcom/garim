// SPDX-License-Identifier: GPL-3.0-or-later
//! 오픈소스 라이선스, the screen Settings' licence row opens: the notice
//! (Garim's licence, no warranty, where its text is), the copyright line,
//! and what ships in Garim, one entry per work with its licence's name and,
//! where its licence file gives one, its attribution.
//!
//! Invariants:
//! - Nothing is read at run time and nothing opens: the table is in the
//!   code, the address is plain text.
//! - The table lists what ships on the system it is drawn for and nothing
//!   else; the tests tie it to the bundle script, the model manifest, the
//!   asset licence files and `THIRD_PARTY.md`.
//! - The screen quotes an attribution only where a licence file or a
//!   record in the tree gives the line, and then the line whole; it claims
//!   nothing about where the listed parts' licence texts are.
//! - Licence identifiers and the attributions are quotations, kept here as
//!   they are. Where the window is not in English, an identifier's node
//!   and an attribution's written in ASCII carry `en`; an attribution with
//!   another script in it (SEED's, with a Korean company name) carries no
//!   tag, as it is not English as a whole. A licence line in words goes
//!   through the translations and carries no tag.

use egui::{Response, Ui};

use crate::i18n::{Locale, Strings};
use crate::platform::System;
use crate::theme::fonts;
use crate::theme::tokens::{self, TextToken, space};
use crate::window::info_view::{self, ROW, padded};

/// Where the GNU General Public License can be read, as the licence's own
/// sample notice gives it; shown as text, never opened.
pub(crate) const GPL_ADDRESS: &str = "https://www.gnu.org/licenses/";

/// One work that ships in Garim.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry {
    /// The work's key: a model's `name` in the manifest, else a fixed word.
    /// Only the tests read it, to tie the entry to the records.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the tests tie each entry to the records by it")
    )]
    pub(crate) key: &'static str,
    /// The message that names the work.
    pub(crate) name: &'static str,
    /// The message that says what it is for.
    pub(crate) purpose: &'static str,
    /// Its licence.
    pub(crate) licence: Licence,
    /// Its attribution lines, quoted from its records; empty when they give
    /// none.
    pub(crate) attribution: &'static [&'static str],
    /// The systems whose packages carry it.
    pub(crate) ships: Ships,
}

/// How an entry's licence is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Licence {
    /// A licence's identifier, or a name a licence gives itself, shown as
    /// it is on every screen.
    Named(&'static str),
    /// A licence line in words (more than one licence, a dedication, where
    /// a work was published), translated as any other text.
    Message(&'static str),
}

/// The systems whose packages carry an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ships {
    /// Every system.
    Everywhere,
    /// macOS and Windows: the Linux packages carry no ONNX Runtime.
    MacosAndWindows,
    /// Windows only: the camera filter's code and the setup program's.
    Windows,
}

impl Ships {
    /// Whether `system`'s packages carry the entry.
    fn on(self, system: System) -> bool {
        match (self, system) {
            (Ships::Everywhere, _) => true,
            (Ships::MacosAndWindows, System::Macos | System::Windows) => true,
            (Ships::MacosAndWindows, System::Linux) => false,
            (Ships::Windows, System::Windows) => true,
            (Ships::Windows, System::Macos | System::Linux) => false,
        }
    }
}

/// An entry that ships everywhere.
const fn work(
    key: &'static str,
    (name, purpose): (&'static str, &'static str),
    licence: Licence,
    attribution: &'static [&'static str],
) -> Entry {
    Entry {
        key,
        name,
        purpose,
        licence,
        attribution,
        ships: Ships::Everywhere,
    }
}

/// The two licence identifiers most entries show.
const MIT: Licence = Licence::Named("MIT");
const APACHE: Licence = Licence::Named("Apache-2.0");

/// [`work`] shipped only by the systems `ships` names.
const fn shipped(ships: Ships, entry: Entry) -> Entry {
    Entry { ships, ..entry }
}

/// Every entry, in the screen's order: the models, the runtime that runs
/// them, the assets, the code and data adapted from others, the setup
/// program's part, and the Rust libraries as one entry, since their list
/// and texts are the generated licences page's.
const ENTRIES: &[Entry] = &[
    work(
        "yunet",
        ("licences-yunet", "licences-yunet-purpose"),
        MIT,
        &["Copyright (c) 2020 Shiqi Yu <shiqi.yu@gmail.com>"],
    ),
    work(
        "face_landmarks_detector",
        ("licences-face-landmarks", "licences-face-landmarks-purpose"),
        APACHE,
        &[],
    ),
    work(
        "selfie_segmenter_landscape",
        (
            "licences-selfie-landscape",
            "licences-selfie-landscape-purpose",
        ),
        APACHE,
        &[],
    ),
    work(
        "selfie_multiclass",
        (
            "licences-selfie-multiclass",
            "licences-selfie-multiclass-purpose",
        ),
        APACHE,
        &[],
    ),
    shipped(
        Ships::MacosAndWindows,
        work(
            "onnxruntime",
            ("licences-onnx-runtime", "licences-onnx-runtime-purpose"),
            Licence::Message("licences-onnx-runtime-licence"),
            &[],
        ),
    ),
    work(
        "pretendard",
        ("licences-pretendard", "licences-pretendard-purpose"),
        Licence::Named("SIL Open Font License 1.1"),
        &[
            "Copyright (c) 2021, Kil Hyung-jin (https://github.com/orioncactus/pretendard), with Reserved Font Name Pretendard.",
        ],
    ),
    work(
        "noto-emoji",
        ("licences-noto-emoji", "licences-noto-emoji-purpose"),
        APACHE,
        &["Copyright 2013 Google, Inc. All Rights Reserved."],
    ),
    work(
        "lucide",
        ("licences-lucide", "licences-lucide-purpose"),
        Licence::Message("licences-lucide-licence"),
        &[
            "Copyright (c) 2026 Lucide Icons and Contributors",
            "Copyright (c) 2013-present Cole Bemis",
        ],
    ),
    work(
        "mediapipe",
        ("licences-mediapipe", "licences-mediapipe-purpose"),
        APACHE,
        &["Copyright 2020 The MediaPipe Authors."],
    ),
    work(
        "seed",
        ("licences-seed", "licences-seed-purpose"),
        APACHE,
        &["SEED Design, Copyright 2025 주식회사 당근마켓"],
    ),
    work(
        "fluent-pseudo",
        ("licences-fluent-pseudo", "licences-fluent-pseudo-purpose"),
        Licence::Message("licences-fluent-pseudo-licence"),
        &["Copyright 2017 Mozilla"],
    ),
    work(
        "photographs",
        ("licences-photographs", "licences-photographs-purpose"),
        Licence::Message("licences-photographs-licence"),
        &[],
    ),
    shipped(
        Ships::Windows,
        work(
            "libdshowcapture",
            (
                "licences-libdshowcapture",
                "licences-libdshowcapture-purpose",
            ),
            Licence::Named("LGPL-2.1-or-later"),
            &[],
        ),
    ),
    shipped(
        Ships::Windows,
        work(
            "splitmix",
            ("licences-splitmix", "licences-splitmix-purpose"),
            Licence::Message("licences-splitmix-licence"),
            &[],
        ),
    ),
    shipped(
        Ships::Windows,
        work(
            "inno-setup",
            ("licences-inno-setup", "licences-inno-setup-purpose"),
            Licence::Named("Inno Setup License"),
            &[],
        ),
    ),
    work(
        "rust-libraries",
        ("licences-rust-libraries", "licences-rust-libraries-purpose"),
        Licence::Message("licences-rust-libraries-licence"),
        &[],
    ),
];

/// The scroll area's salt of 오픈소스 라이선스.
const SALT: &str = "garim-info-licences";

/// The notice's first sentence: free software, the licence, no warranty.
/// Its second is [`Strings::licences_notice_texts`].
const NOTICE_TERMS_ID: &str = "licences-notice-terms";
/// The heading over the list of entries.
const HEADING_ID: &str = "licences-heading";

/// Draws 오픈소스 라이선스 into `ui` for `system`: `warning`, when given,
/// as a strip at the top that stays put; then the notice's two sentences
/// as one paragraph, the copyright line, the heading, and one block per
/// entry that ships on `system`. Text only, so the area is one Tab stop
/// while it is taller than its view. Opens nothing, asks for nothing,
/// never fails.
pub(crate) fn licences(ui: &mut Ui, strings: &Strings, system: System, warning: Option<&str>) {
    let title = strings.label(info_view::LICENCES_ID);
    // English quotations are tagged where the window speaks another
    // language, as the language select's names are.
    let english = strings.locale() != Locale::En;
    info_view::screen(ui, (SALT, Some(title.as_str())), warning, |ui| {
        padded(ui, ROW, |ui| {
            label(
                ui,
                &strings.label(NOTICE_TERMS_ID),
                &tokens::T4_REGULAR,
                false,
            );
            let texts = strings.licences_notice_texts(GPL_ADDRESS);
            label(ui, &texts, &tokens::T4_REGULAR, false);
        });
        padded(ui, ROW, |ui| {
            let copyright = strings.label(info_view::COPYRIGHT_ID);
            label(ui, &copyright, &tokens::T3_REGULAR, true);
        });
        info_view::header(ui, &strings.label(HEADING_ID));
        for entry in entries(system) {
            entry_block(ui, strings, entry, english);
        }
    });
}

/// One entry, padded as a row: its name and what it is for, beside it when
/// the whole of it fits there, else on its own line under the name (a
/// phrase cut after its first words beside the name reads as broken);
/// under them, muted, its licence and each attribution line, those quoted
/// in English (an identifier, an ASCII line) tagged `en` when `english`.
fn entry_block(ui: &mut Ui, strings: &Strings, entry: &Entry, english: bool) {
    padded(ui, ROW, |ui| {
        let (name, purpose) = (strings.label(entry.name), strings.label(entry.purpose));
        let (name_token, purpose_token) = (&tokens::T5_REGULAR, &tokens::T4_REGULAR);
        // One point to spare, so that rounding at an exact fit cannot wrap
        // the purpose after all.
        let room = ui.available_width() - SPARE;
        let beside = one_line_width(ui, &name, name_token)
            + space::X2
            + one_line_width(ui, &purpose, purpose_token)
            <= room;
        if beside {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::X2;
                label(ui, &name, name_token, false);
                label(ui, &purpose, purpose_token, true);
            });
        } else {
            label(ui, &name, name_token, false);
            label(ui, &purpose, purpose_token, true);
        }
        let (licence, quoted) = match entry.licence {
            Licence::Named(name) => (name.to_owned(), english),
            Licence::Message(id) => (strings.label(id), false),
        };
        quotation(ui, &licence, quoted);
        // A line with a name in another script (SEED's Korean company
        // name) is not English as a whole, so it carries no tag.
        for line in entry.attribution {
            quotation(ui, line, english && line.is_ascii());
        }
    });
}

/// The room left over when a purpose is placed beside its name.
const SPARE: f32 = 1.0;

/// The width `text` takes in `token`'s style on one line.
fn one_line_width(ui: &Ui, text: &str, token: &TextToken) -> f32 {
    egui::WidgetText::from(fonts::rich(text, token))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::FontSelection::Default,
        )
        .size()
        .x
}

/// `text` muted in `t3-regular`, its node tagged `en` when `english`.
fn quotation(ui: &mut Ui, text: &str, english: bool) {
    let response = label(ui, text, &tokens::T3_REGULAR, true);
    if english {
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_language("en"));
    }
}

/// `text` in `token`'s style, wrapped to the list's width, in
/// `fg-neutral`, or `fg-neutral-muted` when `muted`; not selectable. Its
/// response, so its node can be tagged.
fn label(ui: &mut Ui, text: &str, token: &TextToken, muted: bool) -> Response {
    let palette = tokens::palette(ui.ctx().theme());
    let colour = if muted {
        palette.fg_neutral_muted
    } else {
        palette.fg_neutral
    };
    let rich = fonts::rich(text, token).color(colour.color32());
    ui.add(egui::Label::new(rich).wrap().selectable(false))
}

/// The entries that ship on `system`, in the screen's order.
pub(crate) fn entries(system: System) -> impl Iterator<Item = &'static Entry> {
    ENTRIES.iter().filter(move |entry| entry.ships.on(system))
}

#[cfg(test)]
mod tests;
