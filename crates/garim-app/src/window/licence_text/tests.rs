// SPDX-License-Identifier: GPL-3.0-or-later
//! The licence's full text: the compiled-in text against the file, the
//! blocks against the rule, and the screen as drawn.

use super::*;
use crate::platform::System;
use crate::theme::tokens::size;
use crate::window::test_support::{Tree, each_shape, frame_high, themed};
use egui::accesskit::Role;
use egui::epaint::Shape;
use std::path::Path;

/// The workspace's `LICENSE` read at test time, line endings normalised.
fn file() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../LICENSE");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path:?}: {error}"));
    text.replace("\r\n", "\n")
}

/// `text` with every run of whitespace made one space, trimmed.
fn collapsed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The compiled-in text is the file, whatever line endings a checkout
/// gives either.
#[test]
fn the_embedded_licence_is_the_file() {
    assert_eq!(TEXT.replace("\r\n", "\n"), file());
}

/// The rule's counts on the real file: one header block, five centred
/// headings of six lines, eighteen section titles (0 to 17), five
/// sample-notice blocks, and the fifteen list items of sections 5, 6 and
/// 7 drawn as paragraphs.
#[test]
fn the_licences_blocks_are_classed_by_the_rule() {
    let blocks = blocks();
    let of = |kind: Kind| blocks.iter().filter(move |block| block.kind == kind);
    assert_eq!(of(Kind::Header).count(), 1, "header blocks");
    let header = of(Kind::Header).next().expect("a header");
    assert_eq!(header.lines.len(), 3, "{:?}", header.lines);
    assert_eq!(of(Kind::Centred).count(), 5, "centred blocks");
    let centred: usize = of(Kind::Centred).map(|block| block.lines.len()).sum();
    assert_eq!(centred, 6, "centred lines");
    let titles: Vec<&str> = of(Kind::SectionTitle)
        .map(|block| block.lines[0].as_str())
        .collect();
    assert_eq!(titles.len(), 18, "{titles:?}");
    for (number, title) in titles.iter().enumerate() {
        assert!(title.starts_with(&format!("{number}. ")), "{title}");
    }
    assert_eq!(of(Kind::Notice).count(), 5, "notice blocks");
    let items = of(Kind::Paragraph).filter(|block| {
        let mut chars = block.lines[0].chars();
        matches!((chars.next(), chars.next()), (Some(letter), Some(')')) if letter.is_ascii_lowercase())
    });
    assert_eq!(items.count(), 15, "list items");
}

/// The sample notices are the How-to-Apply appendix's five indented
/// blocks, in order and nothing else, each first line kept as the file
/// has it once its four leading spaces are gone.
#[test]
fn the_sample_notices_are_the_five_blocks_that_start_so() {
    let firsts: Vec<&str> = blocks()
        .iter()
        .filter(|block| block.kind == Kind::Notice)
        .map(|block| block.lines[0].as_str())
        .collect();
    let starts = [
        "<one line to give",
        "This program is free software",
        "This program is distributed",
        "You should have received",
        "<program>  Copyright",
    ];
    assert_eq!(firsts.len(), starts.len(), "{firsts:?}");
    for (first, start) in firsts.iter().zip(starts) {
        assert!(first.starts_with(start), "{first:?} should start {start:?}");
    }
}

/// CRLF line breaks give the same blocks as LF ones.
#[test]
fn the_blocks_are_the_same_on_lf_and_crlf() {
    let lf = file();
    let crlf = lf.replace('\n', "\r\n");
    assert_eq!(blocks_of(&crlf), blocks_of(&lf));
    assert_eq!(blocks_of(&lf), blocks());
}

/// The text drawn once for `locale`, in a window tall enough to paint all
/// of it; the tree and the window's height.
fn drawn(locale: Locale) -> (Tree, f32) {
    const TALL: f32 = 60_000.0;
    let strings = Strings::for_system(locale, System::Macos);
    let tree = frame_high(&themed(), (TALL, true), Vec::new(), |ui| {
        licence_text(ui, &strings, None);
    });
    (tree, TALL)
}

/// The texts painted, in the order they were painted, each with its rect.
fn painted(tree: &Tree) -> Vec<(String, egui::Rect)> {
    let mut found = Vec::new();
    each_shape(tree, &mut |shape| {
        if let Shape::Text(text) = shape {
            let rect = text.galley.rect.translate(text.pos.to_vec2());
            found.push((text.galley.job.text.clone(), rect));
        }
    });
    found
}

/// The texts read from the drawn screen, joined and collapsed, are the
/// file's text collapsed the same way: no word is dropped, added, moved or
/// changed, and no block is left undrawn or cut. The screen begins with
/// the licence's own first line, and paints one text per drawn line, so
/// nothing of Garim's own (an empty label included, which the collapsed
/// comparison would not see) stands among them. All of it is drawn in one
/// pass, the content no taller than the view.
#[test]
fn the_drawn_licence_is_the_files_text() {
    let (tree, height) = drawn(Locale::En);
    let texts = painted(&tree);
    let bottom = texts
        .iter()
        .map(|(_, rect)| rect.bottom())
        .fold(0.0, f32::max);
    assert!(
        bottom < height,
        "premise: the whole text fits the tall view"
    );
    let file = file();
    let first_line = file.lines().next().expect("an empty file").trim();
    assert_eq!(
        texts.first().map(|(text, _)| text.as_str()),
        Some(first_line),
        "the licence's first line comes first"
    );
    let lines: usize = blocks().iter().map(|block| block.lines.len()).sum();
    assert_eq!(texts.len(), lines, "one painted text per drawn line");
    let drawn: Vec<&str> = texts.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(collapsed(&drawn.join(" ")), collapsed(&file));
}

/// Six centred heading lines and eighteen section titles: 24 heading
/// nodes, each named by its text.
#[test]
fn the_text_has_24_heading_nodes() {
    let (tree, _) = drawn(Locale::En);
    let headings: Vec<&str> = tree
        .nodes
        .iter()
        .filter(|node| node.role() == Role::Heading)
        .filter_map(|node| node.label())
        .collect();
    assert_eq!(headings.len(), 24, "{headings:?}");
    assert!(headings.contains(&"GNU GENERAL PUBLIC LICENSE"));
    assert!(headings.contains(&"15. Disclaimer of Warranty."));
}

/// Sections 15 and 16 keep the capitals the licence sets them in.
#[test]
fn sections_15_and_16_keep_their_capitals() {
    let (tree, _) = drawn(Locale::En);
    let texts = painted(&tree);
    for start in [
        "THERE IS NO WARRANTY FOR THE PROGRAM",
        "IN NO EVENT UNLESS REQUIRED BY APPLICABLE LAW",
    ] {
        assert!(
            texts.iter().any(|(text, _)| text.starts_with(start)),
            "{start}"
        );
    }
}

/// In a window in any shipped language but English every text node of the
/// screen carries `en`, as all of them are the licence's. In an English
/// window nothing is tagged.
#[test]
fn the_full_text_is_tagged_english_in_every_window_not_in_english() {
    for locale in Locale::SHIPPED {
        let (tree, _) = drawn(locale);
        let tag = (locale != Locale::En).then_some("en");
        let mut seen = 0;
        for node in &tree.nodes {
            let text = node.label().or(node.value());
            let Some(text) = text.filter(|_| matches!(node.role(), Role::Label | Role::Heading))
            else {
                continue;
            };
            assert_eq!(node.language(), tag, "{locale:?}: {text}");
            seen += 1;
        }
        assert!(seen > 100, "{locale:?}: {seen} nodes");
    }
}

/// At the window's width nothing runs past its edge: a sample notice's
/// longest line (76 characters) wraps as a paragraph's line would.
#[test]
fn the_text_fits_the_windows_width() {
    for locale in Locale::SHIPPED.into_iter().chain([Locale::Pseudo]) {
        let (tree, _) = drawn(locale);
        for (text, rect) in painted(&tree) {
            assert!(
                rect.right() <= size::WINDOW_WIDTH + 0.5,
                "{locale:?}: {text}"
            );
        }
    }
}
