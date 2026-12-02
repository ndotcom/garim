// SPDX-License-Identifier: GPL-3.0-or-later
//! Headless passes for the window's tests: one egui pass at the window's
//! first size with AccessKit on, returning the accessibility tree and the
//! shapes painted. Nothing here is written anywhere.

use egui::accesskit::{Node, NodeId, Role};
use egui::epaint::{ClippedShape, ImageData};
use egui::{ColorImage, Event, OutputCommand, Pos2, RawInput, Rect, TextureId, Ui, pos2, vec2};

use crate::theme::{self, tokens};

/// A context with Garim's theme and fonts, as the window installs them.
pub(crate) fn themed() -> egui::Context {
    let ctx = egui::Context::default();
    theme::apply(&ctx, egui::Theme::Light);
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
