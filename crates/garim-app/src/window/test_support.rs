// SPDX-License-Identifier: GPL-3.0-or-later
//! Headless passes for the window's tests: one egui pass at the window's
//! first size with AccessKit on, returning the accessibility tree and the
//! shapes painted. Nothing here is written anywhere.

use egui::accesskit::{Node, NodeId, Role};
use egui::epaint::{ClippedShape, ImageData, TextShape};
use egui::{
    ColorImage, Event, OutputCommand, Pos2, RawInput, Rect, Shape, TextureId, Ui, pos2, vec2,
};

use crate::theme::{self, tokens};

/// A context with Garim's theme and fonts, as the window installs them.
pub(crate) fn themed() -> egui::Context {
    let ctx = egui::Context::default();
    theme::apply(&ctx, egui::Theme::Light, None);
    ctx.enable_accesskit();
    ctx
}

/// What one pass produced.
pub(crate) struct Tree {
    pub(crate) nodes: Vec<Node>,
    /// The id of each of `nodes`, in the same order.
    pub(crate) ids: Vec<NodeId>,
    /// The images uploaded in this pass, by texture; copies, for checks.
    pub(crate) uploads: Vec<(TextureId, ColorImage)>,
    /// The node holding keyboard focus, if any.
    pub(crate) focus: Option<Node>,
    pub(crate) shapes: Vec<ClippedShape>,
    /// What the pass asked of the platform, such as an address to open.
    pub(crate) commands: Vec<OutputCommand>,
}

impl Tree {
    /// The first node whose name is `name`.
    pub(crate) fn named(&self, name: &str) -> Option<&Node> {
        self.nodes.iter().find(|node| node.label() == Some(name))
    }

    /// The first node of `role`.
    pub(crate) fn of_role(&self, role: Role) -> Option<&Node> {
        self.nodes.iter().find(|node| node.role() == role)
    }

    /// The node with `id`.
    pub(crate) fn node(&self, id: NodeId) -> Option<&Node> {
        let index = self.ids.iter().position(|each| *each == id)?;
        self.nodes.get(index)
    }

    /// Every name and value of every node.
    pub(crate) fn texts(&self) -> Vec<String> {
        self.nodes
            .iter()
            .flat_map(|node| [node.label(), node.value()])
            .flatten()
            .map(str::to_owned)
            .collect()
    }
}

/// A node's bounds as an egui rectangle.
pub(crate) fn bounds(node: &Node) -> Rect {
    let rect = node.bounds().unwrap_or_default();
    Rect::from_min_max(
        pos2(rect.x0 as f32, rect.y0 as f32),
        pos2(rect.x1 as f32, rect.y1 as f32),
    )
}

/// Runs one pass of `ui` at the window's first size with `events`.
pub(crate) fn frame(ctx: &egui::Context, events: Vec<Event>, ui: impl FnMut(&mut Ui)) -> Tree {
    frame_high(ctx, (tokens::WINDOW_HEIGHT, true), events, ui)
}

/// Runs one pass of `ui` at the window's first width, with `events`, at
/// `height` and with the window `focused` or not (egui's `RawInput`
/// reports a focused window unless told otherwise).
pub(crate) fn frame_high(
    ctx: &egui::Context,
    (height, focused): (f32, bool),
    events: Vec<Event>,
    ui: impl FnMut(&mut Ui),
) -> Tree {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(
            Pos2::ZERO,
            vec2(tokens::size::WINDOW_WIDTH, height),
        )),
        events,
        focused,
        ..RawInput::default()
    };
    let mut output = ctx.run_ui(input, ui);
    let uploads = output
        .textures_delta
        .set
        .iter()
        .filter_map(|(id, deltas)| deltas.last().map(|delta| (*id, delta)))
        .map(|(id, delta)| match &delta.image {
            ImageData::Color(image) => (id, (**image).clone()),
        })
        .collect();
    // No renderer takes the uploads here; egui asserts in debug builds that
    // an unhandled texture update is cleared, not dropped.
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.take();
    let (pairs, focus): (Vec<(NodeId, Node)>, _) = update.map_or((Vec::new(), None), |update| {
        (update.nodes, Some(update.focus))
    });
    let focus = pairs
        .iter()
        .find(|(id, _)| Some(*id) == focus)
        .map(|(_, node)| node.clone());
    let (ids, nodes) = pairs.into_iter().unzip();
    Tree {
        nodes,
        ids,
        uploads,
        focus,
        shapes: output.shapes,
        commands: output.platform_output.commands,
    }
}

/// A click at `pos`: three passes (move, press, release); the tree of the
/// last.
pub(crate) fn click(ctx: &egui::Context, pos: Pos2, mut ui: impl FnMut(&mut Ui)) -> Tree {
    let button = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(ctx, vec![Event::PointerMoved(pos)], &mut ui);
    frame(ctx, vec![button(true)], &mut ui);
    frame(ctx, vec![button(false)], &mut ui)
}

/// A key press and release in one pass.
pub(crate) fn key(key: egui::Key) -> Vec<Event> {
    [true, false]
        .into_iter()
        .map(|pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        })
        .collect()
}

/// Every painted shape of the pass, depth first, the members of a
/// `Shape::Vec` in its place and the `Vec` itself not given.
pub(crate) fn each_shape<'t>(tree: &'t Tree, each: &mut impl FnMut(&'t Shape)) {
    fn inner<'s>(shape: &'s Shape, each: &mut impl FnMut(&'s Shape)) {
        if let Shape::Vec(shapes) = shape {
            shapes.iter().for_each(|shape| inner(shape, each));
        } else {
            each(shape);
        }
    }
    for clipped in &tree.shapes {
        inner(&clipped.shape, each);
    }
}

/// The text shapes whose galley reads `text`, in painting order.
pub(crate) fn painted_texts<'t>(tree: &'t Tree, text: &str) -> Vec<&'t TextShape> {
    let mut found = Vec::new();
    each_shape(tree, &mut |shape| {
        if let Shape::Text(shape) = shape
            && shape.galley.job.text == text
        {
            found.push(shape);
        }
    });
    found
}

/// The text of `source` above its test module: the lines before the first
/// `#[cfg(test)]` that a `mod tests` follows (a test-only item elsewhere,
/// such as a `#[cfg(test)]` constant, does not end the scan). Read by
/// lines, so a checkout with CRLF line ends reads the same.
pub(crate) fn code_above_the_test_module(source: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let module = (0..lines.len()).find(|&at| {
        lines[at].trim() == "#[cfg(test)]"
            && lines[at + 1..]
                .iter()
                .map(|line| line.trim())
                .find(|line| !line.is_empty())
                .is_some_and(|next| next.starts_with("mod tests"))
    });
    lines[..module.unwrap_or(lines.len())].join("\n")
}

/// Whether `word` appears in `text` as a whole identifier.
pub(crate) fn names(text: &str, word: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word)
        .any(|(at, _)| !text[..at].ends_with(ident) && !text[at + word.len()..].starts_with(ident))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Color32;

    #[test]
    fn each_shape_yields_the_leaves_inside_a_vec_in_order() {
        let first = Shape::rect_filled(
            Rect::from_min_size(Pos2::ZERO, vec2(1.0, 1.0)),
            0.0,
            Color32::RED,
        );
        let nested = Shape::circle_filled(pos2(5.0, 5.0), 2.0, Color32::GREEN);
        let last = Shape::rect_filled(
            Rect::from_min_size(pos2(9.0, 9.0), vec2(1.0, 1.0)),
            0.0,
            Color32::BLUE,
        );
        let second_top = Shape::circle_filled(pos2(20.0, 20.0), 3.0, Color32::YELLOW);
        let tree = Tree {
            nodes: Vec::new(),
            ids: Vec::new(),
            uploads: Vec::new(),
            focus: None,
            shapes: vec![
                ClippedShape::new(
                    Rect::EVERYTHING,
                    Shape::Vec(vec![
                        first.clone(),
                        Shape::Vec(vec![nested.clone()]),
                        last.clone(),
                    ]),
                ),
                ClippedShape::new(Rect::EVERYTHING, second_top.clone()),
            ],
            commands: Vec::new(),
        };
        let mut seen = Vec::new();
        each_shape(&tree, &mut |shape| seen.push(shape));
        assert_eq!(seen, [&first, &nested, &last, &second_top]);
    }

    #[test]
    fn painted_texts_finds_a_text_by_exactly_what_it_reads() {
        let tree = frame(&themed(), Vec::new(), |ui| {
            ui.label("Blue");
            ui.label("Blu");
        });
        assert_eq!(painted_texts(&tree, "Blue").len(), 1);
        assert_eq!(painted_texts(&tree, "Blu").len(), 1);
        assert!(painted_texts(&tree, "Bl").is_empty());
    }
}
