// SPDX-License-Identifier: GPL-3.0-or-later
//! The GNU General Public License's full text, the screen the licence
//! screen's link opens: one line saying what follows, then every word of
//! the workspace's `LICENSE`, in order, nothing omitted.
//!
//! Invariants:
//! - The text is compiled in and read from nowhere at run time. Its blocks
//!   are classed once, not on every pass.
//! - The file's hard-wrapped lines are re-flowed into paragraphs in the
//!   window's typeface, as the FSF's own web edition sets the licence;
//!   the header block and the sample notices keep their lines. Words,
//!   their order and their capitals are the file's.
//! - The text is English in every window language: where the window is not
//!   in English, every node of it carries `en`; the line above it is in the
//!   window's language and carries none.
//! - Nothing here is selectable, as nothing in the window is.

use std::sync::OnceLock;

use egui::Ui;

use crate::i18n::{Locale, Strings};
use crate::theme::fonts;
use crate::theme::tokens;
use crate::window::info_view::{self, ROW, padded};

/// The licence, as the workspace ships it.
const TEXT: &str = include_str!("../../../../LICENSE");

/// The screen's title: the licence's own name, the same in every language.
pub(crate) const TITLE_ID: &str = "licence-text-title";
/// The line above the text.
const LINE_ID: &str = "licence-text-line";
/// The scroll area's salt.
const SALT: &str = "garim-info-licence-text";

/// What a block of the file is, and so how it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The copyright and permission lines under the title, kept as lines.
    Header,
    /// A centred heading: each line a heading.
    Centred,
    /// A section's number and title: one heading.
    SectionTitle,
    /// A sample notice, kept as its lines.
    Notice,
    /// A paragraph or a list item, its lines joined.
    Paragraph,
}

/// One block of the file: its kind and the lines drawn for it (one line,
/// the joined text, for a paragraph and a section title).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Block {
    pub(crate) kind: Kind,
    pub(crate) lines: Vec<String>,
}

/// The number of spaces `line` starts with.
fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// Whether `line` is two spaces, a number, a full stop, a space and a
/// title that ends with a full stop.
fn section_title(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("  ") else {
        return false;
    };
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    digits > 0 && rest[digits..].starts_with(". ") && rest.ends_with('.')
}

/// Whether a block's first line, after four spaces, begins a list item: a
/// lower-case letter and a closing bracket.
fn list_item(first: &str) -> bool {
    let mut chars = first.chars().skip(4);
    matches!(
        (chars.next(), chars.next()),
        (Some(letter), Some(')')) if letter.is_ascii_lowercase()
    )
}

/// The kind of a block of non-blank `lines`, by the first rule that
/// matches: (0) every line starts with exactly one space; (1) every line
/// starts with at least 12; (2) one line that is a section title; (3)
/// every line starts with at least 4 and the first does not begin a list
/// item; (4) anything else.
fn kind_of(lines: &[&str]) -> Kind {
    if lines.iter().all(|line| indent(line) == 1) {
        Kind::Header
    } else if lines.iter().all(|line| indent(line) >= 12) {
        Kind::Centred
    } else if lines.len() == 1 && section_title(lines[0]) {
        Kind::SectionTitle
    } else if lines.iter().all(|line| indent(line) >= 4) && !list_item(lines[0]) {
        Kind::Notice
    } else {
        Kind::Paragraph
    }
}

/// One block's drawn lines: a header's and a centred heading's trimmed, a
/// notice's without their four leading spaces, a section title's and a
/// paragraph's trimmed and joined with one space.
fn block(kind: Kind, lines: &[&str]) -> Block {
    let lines = match kind {
        Kind::Header | Kind::Centred => lines.iter().map(|line| line.trim().to_owned()).collect(),
        Kind::Notice => lines
            .iter()
            .map(|line| {
                line.strip_prefix("    ")
                    .unwrap_or(*line)
                    .trim_end()
                    .to_owned()
            })
            .collect(),
        Kind::SectionTitle | Kind::Paragraph => {
            let joined: Vec<&str> = lines.iter().map(|line| line.trim()).collect();
            vec![joined.join(" ")]
        }
    };
    Block { kind, lines }
}

/// `text`'s blocks, in order: runs of non-blank lines, each classed by
/// [`kind_of`]. A line break is `\n` or `\r\n`.
pub(crate) fn blocks_of(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut run: Vec<&str> = Vec::new();
    for line in text.lines().chain([""]) {
        if line.trim().is_empty() {
            if !run.is_empty() {
                blocks.push(block(kind_of(&run), &run));
                run.clear();
            }
        } else {
            run.push(line);
        }
    }
    blocks
}

/// The licence's blocks, classed once.
fn blocks() -> &'static [Block] {
    static BLOCKS: OnceLock<Vec<Block>> = OnceLock::new();
    BLOCKS.get_or_init(|| blocks_of(TEXT))
}

/// Draws the full text into `ui`: `warning`, when given, as a strip at the
/// top that stays put; then the line saying what follows and the
/// licence's blocks, a paragraph's gap apart. Text only, so the area is
/// one Tab stop while it is taller than its view. Asks for nothing; never
/// fails.
pub(crate) fn licence_text(ui: &mut Ui, strings: &Strings, warning: Option<&str>) {
    let title = strings.label(TITLE_ID);
    let english = strings.locale() != Locale::En;
    info_view::screen(ui, (SALT, Some(title.as_str())), warning, |ui| {
        padded(ui, ROW, |ui| {
            label(ui, &strings.label(LINE_ID), true, false);
        });
        for block in blocks() {
            draw(ui, block, english);
        }
    });
}

/// One block: headings by [`info_view::header_in`], every other block's
/// lines as labels in one row's padding.
fn draw(ui: &mut Ui, block: &Block, english: bool) {
    let language = english.then_some("en");
    match block.kind {
        Kind::Centred | Kind::SectionTitle => {
            for line in &block.lines {
                info_view::header_in(ui, line, language);
            }
        }
        Kind::Header | Kind::Notice | Kind::Paragraph => padded(ui, ROW, |ui| {
            for line in &block.lines {
                label(ui, line, false, english);
            }
        }),
    }
}

/// `text` in `t4-regular`, wrapped to the list's width, muted when
/// `muted`, its node tagged `en` when `english`; not selectable.
fn label(ui: &mut Ui, text: &str, muted: bool, english: bool) {
    let palette = tokens::palette(ui.ctx().theme());
    let colour = if muted {
        palette.fg_neutral_muted
    } else {
        palette.fg_neutral
    };
    let rich = fonts::rich(text, &tokens::T4_REGULAR).color(colour.color32());
    let response = ui.add(egui::Label::new(rich).wrap().selectable(false));
    if english {
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_language("en"));
    }
}

#[cfg(test)]
mod tests;
