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
//! - The licence names and the attributions are quotations, kept here as
//!   they are; their nodes carry `en` where the window is not in English.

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
    /// A licence's own name, in English on every screen.
    Named(&'static str),
    /// A message, for an entry that stands for many works.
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
        match self {
            Ships::Everywhere => true,
            Ships::MacosAndWindows => system != System::Linux,
            Ships::Windows => system == System::Windows,
        }
    }
}

/// An entry that ships everywhere and names its licence.
const fn work(
    key: &'static str,
    (name, purpose): (&'static str, &'static str),
    licence: &'static str,
    attribution: &'static [&'static str],
) -> Entry {
    Entry {
        key,
        name,
        purpose,
        licence: Licence::Named(licence),
        attribution,
        ships: Ships::Everywhere,
    }
}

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
        "MIT",
        &["Copyright (c) 2020 Shiqi Yu <shiqi.yu@gmail.com>"],
    ),
    work(
        "face_landmarks_detector",
        ("licences-face-landmarks", "licences-face-landmarks-purpose"),
        "Apache-2.0",
        &[],
    ),
    work(
        "selfie_segmenter_landscape",
        (
            "licences-selfie-landscape",
            "licences-selfie-landscape-purpose",
        ),
        "Apache-2.0",
        &[],
    ),
    work(
        "selfie_multiclass",
        (
            "licences-selfie-multiclass",
            "licences-selfie-multiclass-purpose",
        ),
        "Apache-2.0",
        &[],
    ),
    shipped(
        Ships::MacosAndWindows,
        work(
            "onnxruntime",
            ("licences-onnx-runtime", "licences-onnx-runtime-purpose"),
            "MIT, with the notices of the parts it includes",
            &[],
        ),
    ),
    work(
        "pretendard",
        ("licences-pretendard", "licences-pretendard-purpose"),
        "SIL Open Font License 1.1",
        &[
            "Copyright (c) 2021, Kil Hyung-jin (https://github.com/orioncactus/pretendard), with Reserved Font Name Pretendard.",
        ],
    ),
    work(
        "noto-emoji",
        ("licences-noto-emoji", "licences-noto-emoji-purpose"),
        "Apache-2.0",
        &["Copyright 2013 Google, Inc. All Rights Reserved."],
    ),
    work(
        "lucide",
        ("licences-lucide", "licences-lucide-purpose"),
        "ISC; MIT for the icons from Feather",
        &[
            "Copyright (c) 2026 Lucide Icons and Contributors",
            "Copyright (c) 2013-present Cole Bemis",
        ],
    ),
    work(
        "mediapipe",
        ("licences-mediapipe", "licences-mediapipe-purpose"),
        "Apache-2.0",
        &["Copyright 2020 The MediaPipe Authors."],
    ),
    work(
        "seed",
        ("licences-seed", "licences-seed-purpose"),
        "Apache-2.0",
        &["SEED Design, Copyright 2025 주식회사 당근마켓"],
    ),
    work(
        "fluent-pseudo",
        ("licences-fluent-pseudo", "licences-fluent-pseudo-purpose"),
        "Apache-2.0 or MIT",
        &["Copyright 2017 Mozilla"],
    ),
    work(
        "photographs",
        ("licences-photographs", "licences-photographs-purpose"),
        "CC0 1.0",
        &["Wikimedia Commons"],
    ),
    shipped(
        Ships::Windows,
        work(
            "libdshowcapture",
            (
                "licences-libdshowcapture",
                "licences-libdshowcapture-purpose",
            ),
            "LGPL-2.1-or-later",
            &[],
        ),
    ),
    shipped(
        Ships::Windows,
        work(
            "splitmix",
            ("licences-splitmix", "licences-splitmix-purpose"),
            "public domain",
            &[],
        ),
    ),
    shipped(
        Ships::Windows,
        work(
            "inno-setup",
            ("licences-inno-setup", "licences-inno-setup-purpose"),
            "Inno Setup License",
            &[],
        ),
    ),
    Entry {
        key: "rust-libraries",
        name: "licences-rust-libraries",
        purpose: "licences-rust-libraries-purpose",
        licence: Licence::Message("licences-rust-libraries-licence"),
        attribution: &[],
        ships: Ships::Everywhere,
    },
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

/// One entry, padded as a row: its name and, after it on the same line
/// while it fits, what it is for; under them, muted, its licence and each
/// attribution line, those quoted in English tagged `en` when `english`.
fn entry_block(ui: &mut Ui, strings: &Strings, entry: &Entry, english: bool) {
    padded(ui, ROW, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::X2;
            label(ui, &strings.label(entry.name), &tokens::T5_REGULAR, false);
            label(ui, &strings.label(entry.purpose), &tokens::T4_REGULAR, true);
        });
        let (licence, quoted) = match entry.licence {
            Licence::Named(name) => (name.to_owned(), english),
            Licence::Message(id) => (strings.label(id), false),
        };
        quotation(ui, &licence, quoted);
        for line in entry.attribution {
            quotation(ui, line, english);
        }
    });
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
