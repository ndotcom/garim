// SPDX-License-Identifier: GPL-3.0-or-later
//! The preview block of the main window: the 16:9 frame with the picture or
//! its placeholder, the state badge at its top left, the strip along its
//! bottom edge, or the permission panel in place of the picture
//! (`docs/ui-spec.md` sections 4, 6 and 8; `design/components.css`
//! `.media`, `.badge.solid`, `.iconbtn`, `.callout.warning`).
//!
//! Invariants:
//! - What is drawn comes from one [`PassOutput`]: its texture only for
//!   [`Picture::Preview`], filling the frame with UV (0,0)-(1,1), shown as
//!   sent, not mirrored.
//! - The strip lies inside the frame and grows upward as far as its text
//!   needs; its text is never cut. The block's height never depends on
//!   whether a strip is shown.
//! - The badge is one row; only an application name too long for the
//!   frame can be cut there, with an ellipsis.
//! - Text drawn on the picture sits on opaque fills (the badge, the strip),
//!   so it never depends on what the picture shows.
//! - The accessibility tree carries formatted strings only: the frame is one
//!   `Image` node with no name or value of its own, labelled by the badge's
//!   node and the strip's (for a panel: its title's and body's), as egui
//!   relates a widget to its label (`Response::labelled_by`); no pixel, and
//!   no string is built from two messages.
//! - No action button is drawn: what each row's action opens belongs to a
//!   later step, so [`crate::view_model::StateView::action`] is ignored here.

use std::sync::Arc;

use egui::accesskit::Live;
use egui::epaint::RectShape;
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align, Color32, CornerRadius, FontSelection, Galley, Id, Margin, Painter, Pos2, Rect, Role,
    Sense, Stroke, StrokeKind, TextureHandle, Ui, WidgetInfo, WidgetText, pos2, vec2,
};

use crate::i18n::Strings;
use crate::theme::fonts;
use crate::theme::tokens::{self, Palette, TextToken, radius, size, space};
use crate::view_model::{Picture, STRIP_CLOSE_ID, Tone, strip_can_close};
use crate::window::pass::PassOutput;

/// What the user did in the preview block on this pass.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct MainOutput {
    /// The strip's close button was activated (click, Enter or Space).
    pub strip_closed: bool,
}

/// Draws the preview block for one pass: the frame with the pass's picture
/// or its placeholder, the badge, the strip (when the pass shows it), or the
/// permission panel. The texture is drawn only when the view's picture is
/// [`Picture::Preview`]; without one the placeholder fill is drawn.
pub fn main_view(ui: &mut Ui, shown: &PassOutput, strings: &Strings) -> MainOutput {
    let palette = tokens::palette(ui.ctx().theme());
    let side = space::X4 as i8;
    egui::Frame::NONE
        .fill(palette.bg_layer_default.color32())
        .inner_margin(Margin::symmetric(side, 0))
        .show(ui, |ui| preview_frame(ui, shown, strings))
        .inner
}

fn preview_frame(ui: &mut Ui, shown: &PassOutput, strings: &Strings) -> MainOutput {
    let view = &shown.view;
    let palette = tokens::palette(ui.ctx().theme());
    let width = ui.available_width();
    let (rect, frame) = ui.allocate_exact_size(vec2(width, width * 9.0 / 16.0), Sense::hover());
    let texture = shown
        .texture
        .as_ref()
        .filter(|_| matches!(view.picture, Picture::Preview { .. }));
    fill(ui, rect, texture, &view.picture, palette);
    let mut labels = Vec::with_capacity(3);
    if let Picture::Panel { title, body } = view.picture {
        let (title, body) = (strings.label(title), strings.label(body));
        labels.extend(panel(ui, rect, &title, &body, palette));
    }
    labels.insert(
        0,
        badge(ui, rect, &strings.text(&view.badge), view.tone, palette),
    );
    let mut output = MainOutput::default();
    if let Some(message) = view.strip().filter(|_| shown.strip_shown) {
        let closable = strip_can_close(view.row);
        let text = strings.text(message);
        let (label, closed) = strip(ui, rect, &text, closable, strings, palette);
        labels.push(label);
        output.strip_closed = closed;
    }
    frame.widget_info(|| WidgetInfo::new(Role::Image));
    labels
        .into_iter()
        .fold(frame, |frame, label| frame.labelled_by(label));
    output
}

/// The frame's fill: the texture (UV (0,0)-(1,1), clipped to the rounded
/// frame), the panel's background, or the placeholder.
fn fill(
    ui: &Ui,
    rect: Rect,
    texture: Option<&TextureHandle>,
    picture: &Picture,
    palette: &Palette,
) {
    let corners = CornerRadius::same(radius::R3 as u8);
    let painter = ui.painter();
    match (texture, picture) {
        (Some(texture), _) => {
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            let shape = RectShape::filled(rect, corners, Color32::WHITE);
            painter.add(shape.with_texture(texture.id(), uv));
        }
        (None, Picture::Panel { .. }) => {
            painter.rect_filled(rect, corners, palette.bg_warning_weak.color32());
        }
        (None, _) => {
            painter.rect_filled(rect, corners, palette.palette_gray_300.color32());
        }
    }
}

/// How a text is laid out.
struct Style<'a> {
    token: &'a TextToken,
    colour: Color32,
    width: f32,
    /// One row, cut with an ellipsis; otherwise as many rows as the text
    /// needs, never cut.
    one_row: bool,
    halign: Align,
}

/// `text` laid out in `style`. A one-row layout is cut with an ellipsis;
/// any other wraps and is never cut.
fn layout(ui: &Ui, text: &str, style: &Style<'_>) -> Arc<Galley> {
    let rich = WidgetText::from(fonts::rich(text, style.token).color(style.colour));
    let job = rich.into_layout_job(ui.style(), FontSelection::Default, Align::Min);
    let mut job: LayoutJob = Arc::unwrap_or_clone(job);
    job.wrap = if style.one_row {
        TextWrapping::truncate_at_width(style.width)
    } else {
        TextWrapping::wrap_at_width(style.width)
    };
    job.halign = style.halign;
    ui.painter().layout_job(job)
}

/// Paints `galley` at `pos` with `painter` and gives it an accessibility
/// node of `role` carrying `text`; returns the node's id.
fn text_node(
    ui: &Ui,
    painter: &Painter,
    (id, pos): (Id, Pos2),
    galley: Arc<Galley>,
    role: Role,
    text: &str,
) -> Id {
    let rect = galley.rect.translate(pos.to_vec2());
    painter.galley(pos, galley, Color32::PLACEHOLDER);
    let response = ui.interact(rect, id, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(role, true, text));
    response.id
}

/// `.badge.solid` at the frame's top left, 8 px in, one row; a polite
/// status node. Returns the node's id.
fn badge(ui: &Ui, frame: Rect, text: &str, tone: Tone, palette: &Palette) -> Id {
    let (fill, colour) = match tone {
        Tone::Positive => (palette.bg_positive_solid, palette.fg_on_positive_solid),
        Tone::Warning => (palette.bg_warning_solid, palette.fg_on_warning_solid),
        Tone::Neutral => (palette.bg_neutral_solid, palette.fg_neutral_inverted),
    };
    let padding = vec2(space::X2, space::X1);
    let style = Style {
        token: &tokens::T2_MEDIUM,
        colour: colour.color32(),
        width: frame.width() - 2.0 * (space::X2 + padding.x),
        one_row: true,
        halign: Align::Min,
    };
    let galley = layout(ui, text, &style);
    let mut outer = galley.size() + 2.0 * padding;
    // `.badge`'s `min-height`; no token holds it.
    outer.y = outer.y.max(24.0);
    let rect = Rect::from_min_size(frame.min + vec2(space::X2, space::X2), outer);
    let corners = CornerRadius::same(radius::R1_5 as u8);
    ui.painter().rect_filled(rect, corners, fill.color32());
    let pos = pos2(
        rect.left() + padding.x,
        rect.center().y - galley.size().y / 2.0,
    );
    let key = ui.scope_id().with("garim-badge");
    let id = text_node(ui, ui.painter(), (key, pos), galley, Role::Status, text);
    ui.ctx()
        .accesskit_node_builder(id, |node| node.set_live(Live::Polite));
    id
}

/// The strip along the frame's bottom edge, inside it, growing upward as
/// far as its text needs; with a close button when `closable`. Returns the
/// text node's id and whether the close button was activated.
fn strip(
    ui: &Ui,
    frame: Rect,
    text: &str,
    closable: bool,
    strings: &Strings,
    palette: &Palette,
) -> (Id, bool) {
    let close = if closable {
        size::BUTTON_SMALL + space::X2
    } else {
        0.0
    };
    let style = Style {
        token: &tokens::T4_REGULAR,
        colour: palette.fg_neutral.color32(),
        width: frame.width() - 2.0 * space::X4 - close,
        one_row: false,
        halign: Align::Min,
    };
    let galley = layout(ui, text, &style);
    let height = galley.size().y + 2.0 * space::X3;
    let rect = Rect::from_min_max(pos2(frame.left(), frame.bottom() - height), frame.max);
    let r3 = radius::R3 as u8;
    let corners = CornerRadius {
        nw: 0,
        ne: 0,
        sw: r3,
        se: r3,
    };
    ui.painter()
        .rect_filled(rect, corners, palette.bg_layer_floating.color32());
    let pos = rect.min + vec2(space::X4, space::X3);
    let key = ui.scope_id().with("garim-strip");
    let id = text_node(ui, ui.painter(), (key, pos), galley, Role::Label, text);
    (id, closable && close_button(ui, rect, strings, palette))
}

/// `.iconbtn` at the strip's right end: a focusable button named by
/// [`STRIP_CLOSE_ID`], its cross painted as two segments as egui paints its
/// own window close button (`egui/src/containers/window.rs`).
fn close_button(ui: &Ui, strip: Rect, strings: &Strings, palette: &Palette) -> bool {
    let side = size::BUTTON_SMALL;
    let centre = pos2(strip.right() - space::X2 - side / 2.0, strip.center().y);
    let rect = Rect::from_center_size(centre, vec2(side, side));
    let key = ui.scope_id().with("garim-strip-close");
    let response = ui.interact(rect, key, Sense::click());
    let label = strings.label(STRIP_CLOSE_ID);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
    let painter = ui.painter();
    if response.has_focus() {
        let corners = CornerRadius::same(radius::R2 as u8);
        let ring = Stroke::new(2.0, palette.stroke_focus_ring.color32());
        painter.rect_stroke(rect, corners, ring, StrokeKind::Inside);
    }
    let arm = 6.0;
    let stroke = Stroke::new(1.5, palette.fg_neutral.color32());
    for (from, to) in [
        (vec2(-arm, -arm), vec2(arm, arm)),
        (vec2(arm, -arm), vec2(-arm, arm)),
    ] {
        painter.line_segment([centre + from, centre + to], stroke);
    }
    response.clicked()
}

/// The panel's title and body, centred in the frame and clipped to it;
/// returns the two text nodes' ids.
fn panel(ui: &Ui, frame: Rect, title: &str, body: &str, palette: &Palette) -> [Id; 2] {
    let style = |token| Style {
        token,
        colour: palette.fg_warning_contrast.color32(),
        width: frame.width() - 2.0 * space::X4,
        one_row: false,
        halign: Align::Center,
    };
    let title_galley = layout(ui, title, &style(&tokens::T5_BOLD));
    let body_galley = layout(ui, body, &style(&tokens::T4_REGULAR));
    let total = title_galley.size().y + space::X1 + body_galley.size().y;
    let mut y = frame.center().y - total / 2.0;
    let x = frame.center().x;
    let clipped = ui.painter().with_clip_rect(frame);
    let mut ids = [Id::NULL; 2];
    for (index, (galley, text)) in [(title_galley, title), (body_galley, body)]
        .into_iter()
        .enumerate()
    {
        let height = galley.size().y;
        let key = (ui.scope_id().with(("garim-panel", index)), pos2(x, y));
        ids[index] = text_node(ui, &clipped, key, galley, Role::Label, text);
        y += height + space::X1;
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Locale;
    use crate::platform::System;
    use crate::view_model::{
        Facts, Liveness, Readers, Row, StateView, one_view_per_row, window_view,
    };
    use crate::window::picture::PreviewTexture;
    use crate::window::test_support::{Tree, bounds, click, frame, key, themed};
    use egui::accesskit::Node;
    use egui::epaint::Shape;
    use egui::{ColorImage, Galley, Key, TextureId, TextureOptions};
    use garim_core::{CaptureErrorKind, FaceLostSetting, PolicyOutput};
    use garim_vcam::SessionState;

    const BLUR: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    const LOCALES: [Locale; 3] = [Locale::En, Locale::Ko, Locale::Pseudo];
    const SYSTEMS: [System; 3] = [System::Macos, System::Windows, System::Linux];

    /// A live loop whose covered picture an app reads.
    fn facts() -> Facts {
        Facts {
            liveness: Liveness::Live,
            picture: Some(PolicyOutput::Covered),
            composed: Some(PolicyOutput::Covered),
            published: Some(PolicyOutput::Covered),
            readers: Readers::Reading,
            session: SessionState::Owner,
            capture_error: None,
            inference_failed: false,
            start_failed: false,
            transport_start_failed: false,
            normal_camera_in_use: false,
            garim_camera_app: None,
            normal_camera_app: None,
            start_failure: None,
            camera_unavailable: false,
        }
    }

    fn covered() -> StateView {
        window_view(&facts())
    }

    fn blurred() -> StateView {
        window_view(&Facts {
            picture: Some(BLUR),
            ..facts()
        })
    }

    fn other_feeder() -> StateView {
        window_view(&Facts {
            session: SessionState::NotOwner,
            ..facts()
        })
    }

    fn permission() -> StateView {
        window_view(&Facts {
            capture_error: Some(CaptureErrorKind::Permission),
            ..facts()
        })
    }

    fn stopped() -> StateView {
        window_view(&Facts {
            liveness: Liveness::Stopped,
            ..facts()
        })
    }

    fn english() -> Strings {
        Strings::new(Locale::En)
    }

    fn pass(view: &StateView, texture: Option<&TextureHandle>, strip_shown: bool) -> PassOutput {
        PassOutput {
            view: view.clone(),
            strip_shown,
            texture: texture.cloned(),
            // The block draws from the view alone; the facts are the tray's.
            facts: facts(),
        }
    }

    /// One pass drawing `view`; the tree and what the block reported.
    fn draw(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        shown: &PassOutput,
        strings: &Strings,
    ) -> (Tree, MainOutput) {
        let mut output = MainOutput::default();
        let tree = frame(ctx, events, |ui| {
            output = main_view(ui, shown, strings);
        });
        (tree, output)
    }

    fn shown(view: &StateView, strings: &Strings) -> Tree {
        let strip = view.strip().is_some();
        draw(&themed(), Vec::new(), &pass(view, None, strip), strings).0
    }

    fn image(tree: &Tree) -> &Node {
        tree.of_role(Role::Image).expect("no image node")
    }

    /// The nodes that label the image node, in order.
    fn labels(tree: &Tree) -> Vec<&Node> {
        image(tree)
            .labelled_by()
            .iter()
            .map(|id| tree.node(*id).expect("a label node is missing"))
            .collect()
    }

    /// The text a label node carries: a label's value, else its name.
    fn text_of(node: &Node) -> Option<&str> {
        node.value().or(node.label())
    }

    fn texture(ctx: &egui::Context) -> TextureHandle {
        let image = ColorImage::filled([2, 2], Color32::RED);
        ctx.load_texture("test", image, TextureOptions::LINEAR)
    }

    /// The textured rectangles painted with `id`, with their UV.
    fn painted_with(tree: &Tree, id: TextureId) -> Vec<(Rect, Rect)> {
        let mut found = Vec::new();
        visit(tree, &mut |shape| match shape {
            Shape::Rect(rect) => {
                if let Some(brush) = rect.brush.as_ref().filter(|b| b.fill_texture_id == id) {
                    found.push((rect.rect, brush.uv));
                }
            }
            Shape::Mesh(mesh) => assert_ne!(mesh.texture_id, id, "the preview drawn as a mesh"),
            _ => {}
        });
        found
    }

    /// The laid-out texts of the pass whose text is `text`.
    fn galleys_of(tree: &Tree, text: &str) -> Vec<Arc<Galley>> {
        let mut found = Vec::new();
        visit(tree, &mut |shape| {
            if let Shape::Text(shape) = shape
                && shape.galley.job.text == text
            {
                found.push(Arc::clone(&shape.galley));
            }
        });
        found
    }

    fn visit(tree: &Tree, each: &mut impl FnMut(&Shape)) {
        fn walk(shape: &Shape, each: &mut impl FnMut(&Shape)) {
            if let Shape::Vec(shapes) = shape {
                shapes.iter().for_each(|shape| walk(shape, each));
            } else {
                each(shape);
            }
        }
        for clipped in &tree.shapes {
            walk(&clipped.shape, each);
        }
    }

    #[test]
    fn every_row_shows_its_badge_text() {
        let strings = english();
        for view in one_view_per_row() {
            let tree = shown(&view, &strings);
            let status = tree.of_role(Role::Status).expect("no status node");
            assert_eq!(status.label(), Some(strings.text(&view.badge).as_str()));
            assert_eq!(status.live(), Some(Live::Polite), "{:?}", view.row);
        }
    }

    #[test]
    fn a_strip_is_drawn_only_when_shown() {
        let strings = english();
        let view = blurred();
        let sentence = strings.text(view.strip().expect("a strip"));
        let ctx = themed();
        let (tree, _) = draw(&ctx, Vec::new(), &pass(&view, None, true), &strings);
        assert!(tree.texts().contains(&sentence));
        let (tree, _) = draw(&ctx, Vec::new(), &pass(&view, None, false), &strings);
        assert!(!tree.texts().iter().any(|text| text.contains(&sentence)));
    }

    #[test]
    fn only_the_notice_strips_have_a_close_button() {
        let strings = english();
        let close = strings.label(STRIP_CLOSE_ID);
        let mut closable = Vec::new();
        for view in one_view_per_row() {
            let tree = shown(&view, &strings);
            let button = tree.named(&close);
            if strip_can_close(view.row) && view.strip().is_some() {
                let role = button.map(Node::role);
                assert_eq!(role, Some(Role::Button), "{:?}", view.row);
                closable.push(view.row);
            } else {
                assert!(button.is_none(), "{:?}", view.row);
            }
        }
        assert!(closable.contains(&Row::OtherFeeder), "{closable:?}");
        assert!(closable.contains(&Row::NormalCameraInUse), "{closable:?}");
    }

    #[test]
    fn clicking_the_close_button_reports_it() {
        let strings = english();
        let shown = pass(&other_feeder(), None, true);
        let ctx = themed();
        let (tree, output) = draw(&ctx, Vec::new(), &shown, &strings);
        assert!(!output.strip_closed);
        let close = tree
            .named(&strings.label(STRIP_CLOSE_ID))
            .expect("no close");
        let mut closed = false;
        click(&ctx, bounds(close).center(), |ui| {
            closed |= main_view(ui, &shown, &strings).strip_closed;
        });
        assert!(closed);
    }

    #[test]
    fn the_close_button_is_a_tab_stop_and_enter_activates_it() {
        let strings = english();
        let shown = pass(&other_feeder(), None, true);
        let ctx = themed();
        let close = strings.label(STRIP_CLOSE_ID);
        draw(&ctx, Vec::new(), &shown, &strings);
        let (tree, _) = draw(&ctx, key(Key::Tab), &shown, &strings);
        let focused = tree.focus.as_ref().and_then(|node| node.label());
        assert_eq!(focused, Some(close.as_str()));
        let (_, output) = draw(&ctx, key(Key::Enter), &shown, &strings);
        assert!(output.strip_closed);
    }

    #[test]
    fn the_permission_panel_shows_its_title_and_body() {
        let strings = english();
        let view = permission();
        let Picture::Panel { title, body } = view.picture else {
            panic!("not a panel: {view:?}");
        };
        let (title, body) = (strings.label(title), strings.label(body));
        let tree = shown(&view, &strings);
        let texts = tree.texts();
        assert!(texts.contains(&title) && texts.contains(&body), "{texts:?}");
        let labels: Vec<_> = labels(&tree).into_iter().filter_map(text_of).collect();
        let badge = strings.text(&view.badge);
        assert_eq!(labels, [badge.as_str(), &title, &body]);
    }

    #[test]
    fn the_image_node_is_labelled_by_the_badge_and_the_strip() {
        let strings = english();
        let view = blurred();
        let badge = strings.text(&view.badge);
        let sentence = strings.text(view.strip().expect("a strip"));
        let ctx = themed();
        let (tree, _) = draw(&ctx, Vec::new(), &pass(&view, None, true), &strings);
        let found = labels(&tree);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].role(), Role::Status);
        assert_eq!(text_of(found[0]), Some(badge.as_str()));
        assert_eq!(text_of(found[1]), Some(sentence.as_str()));
        let image = image(&tree);
        assert_eq!((image.label(), image.value()), (None, None));
        let (tree, _) = draw(&ctx, Vec::new(), &pass(&view, None, false), &strings);
        let only: Vec<_> = labels(&tree).into_iter().filter_map(text_of).collect();
        assert_eq!(only, [badge.as_str()]);
    }

    #[test]
    fn no_pixel_reaches_the_accessibility_tree() {
        let strings = english();
        let view = other_feeder();
        let ctx = themed();
        let picture = texture(&ctx);
        let (tree, _) = draw(
            &ctx,
            Vec::new(),
            &pass(&view, Some(&picture), true),
            &strings,
        );
        let image = image(&tree);
        assert!(!image.labelled_by().is_empty());
        assert_eq!((image.label(), image.value()), (None, None));
        assert_eq!(image.numeric_value(), None);
        let allowed = [
            strings.text(&view.badge),
            strings.text(view.strip().expect("a strip")),
            strings.label(STRIP_CLOSE_ID),
        ];
        for text in tree.texts() {
            assert!(allowed.contains(&text), "{text:?}");
        }
    }

    #[test]
    fn the_picture_is_not_mirrored() {
        let strings = english();
        let ctx = themed();
        // One row of two BGRA pixels: red on the left, blue on the right.
        let row: [u8; 8] = [0x00, 0x00, 0xff, 0xff, 0xff, 0x00, 0x00, 0xff];
        let mut picture = PreviewTexture::new();
        picture.upload(
            &ctx,
            [2, 1],
            std::iter::once(row.as_slice()),
            PolicyOutput::Covered,
        );
        let handle = picture.texture().expect("no texture");
        let (tree, _) = draw(
            &ctx,
            Vec::new(),
            &pass(&covered(), Some(handle), false),
            &strings,
        );
        let uploaded = tree
            .uploads
            .iter()
            .find(|(id, _)| *id == handle.id())
            .map(|(_, image)| image)
            .expect("the picture was not uploaded");
        assert_eq!(uploaded.size, [2, 1]);
        assert_eq!(uploaded.pixels[0], Color32::from_rgb(0xff, 0x00, 0x00));
        assert_eq!(uploaded.pixels[1], Color32::from_rgb(0x00, 0x00, 0xff));
        let [(rect, uv)] = painted_with(&tree, handle.id())[..] else {
            panic!("the picture was not painted once");
        };
        assert_eq!(uv, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)));
        let frame = bounds(image(&tree));
        assert_eq!(rect, frame);
        assert_eq!(rect.left(), frame.left(), "u = 0 is not at the left edge");
    }

    #[test]
    fn a_view_without_a_preview_draws_no_texture() {
        let strings = english();
        let ctx = themed();
        let picture = texture(&ctx);
        for view in [stopped(), permission()] {
            assert!(!matches!(view.picture, Picture::Preview { .. }), "{view:?}");
            let strip = view.strip().is_some();
            let shown = pass(&view, Some(&picture), strip);
            let (tree, _) = draw(&ctx, Vec::new(), &shown, &strings);
            assert!(
                painted_with(&tree, picture.id()).is_empty(),
                "{:?}",
                view.row
            );
        }
    }

    /// The one laid-out text of the pass whose text is `text`.
    fn one_galley(tree: &Tree, text: &str, case: &str) -> Arc<Galley> {
        let mut galleys = galleys_of(tree, text);
        assert_eq!(
            galleys.len(),
            1,
            "{case}: {text:?} laid out {} times",
            galleys.len()
        );
        galleys.remove(0)
    }

    /// The bounds of the node whose value is `text` (a label node).
    fn label_bounds(tree: &Tree, text: &str, case: &str) -> Rect {
        let node = tree.nodes.iter().find(|n| n.value() == Some(text));
        bounds(node.unwrap_or_else(|| panic!("{case}: no node for {text:?}")))
    }

    /// Asserts that the panel's title and body of `view`, if it shows the
    /// panel, are laid out whole, lie inside the frame and below the badge.
    fn panel_fits(tree: &Tree, view: &StateView, strings: &Strings, case: &str) {
        let Picture::Panel { title, body } = view.picture else {
            return;
        };
        let frame = bounds(image(tree));
        let badge = bounds(tree.of_role(Role::Status).expect("no badge node"));
        for id in [title, body] {
            let text = strings.label(id);
            assert!(!one_galley(tree, &text, case).elided, "{case} {id}: cut");
            let area = label_bounds(tree, &text, case);
            let inside = frame.contains_rect(area);
            assert!(inside, "{case} {id}: {area:?} outside {frame:?}");
            let below = area.top() >= badge.bottom();
            assert!(below, "{case} {id}: {area:?} reaches the badge {badge:?}");
        }
    }

    /// Every view with a strip, every badge (with the application name
    /// "Zoom" or none) and the permission panel, in every shipped locale and
    /// the pseudo-locale, worded for each of the three systems: no text is
    /// cut, the strip and the panel stay inside the frame, and neither
    /// reaches the badge. A very long application name may still be cut in
    /// the one-row badge, with an ellipsis; the badge then keeps its own row.
    #[test]
    fn no_strip_text_is_ever_cut() {
        // One context for every pass: building one loads the fonts.
        let ctx = themed();
        for (locale, system) in LOCALES
            .into_iter()
            .flat_map(|locale| SYSTEMS.map(|system| (locale, system)))
        {
            let strings = Strings::for_system(locale, system);
            for view in one_view_per_row() {
                let case = format!("{locale:?} {system:?} {:?}", view.row);
                let strip_shown = view.strip().is_some();
                let shown = pass(&view, None, strip_shown);
                let tree = draw(&ctx, Vec::new(), &shown, &strings).0;
                strip_fits(&tree, &view, &strings, &case);
                panel_fits(&tree, &view, &strings, &case);
            }
        }
    }

    /// Asserts that the badge of `view` is one whole row, and that its strip,
    /// if any, is whole, inside the frame and below the badge: the strip's
    /// fill begins `space::X3` above its text.
    fn strip_fits(tree: &Tree, view: &StateView, strings: &Strings, case: &str) {
        let badge_text = strings.text(&view.badge);
        let galley = one_galley(tree, &badge_text, case);
        assert!(!galley.elided, "{case}: badge cut");
        assert_eq!(galley.rows.len(), 1, "{case}");
        let Some(message) = view.strip() else {
            return;
        };
        let sentence = strings.text(message);
        assert!(
            !one_galley(tree, &sentence, case).elided,
            "{case}: strip cut"
        );
        let frame = bounds(image(tree));
        let badge = bounds(tree.of_role(Role::Status).expect("no badge node"));
        let text = label_bounds(tree, &sentence, case);
        assert!(frame.contains_rect(text), "{case}: strip outside the frame");
        let top = text.top() - space::X3;
        assert!(
            top >= badge.bottom(),
            "{case}: strip at {top} reaches the badge {badge:?}"
        );
    }

    /// Exactly one `[...]` unit of the pseudo-locale.
    fn one_unit(text: &str) -> bool {
        text.starts_with('[') && text.ends_with(']') && text.matches('[').count() == 1
    }

    #[test]
    fn every_rendered_string_is_one_pseudo_unit_inside_the_window() {
        for system in SYSTEMS {
            let strings = Strings::for_system(Locale::Pseudo, system);
            for view in one_view_per_row() {
                let case = format!("{system:?} {:?}", view.row);
                let tree = shown(&view, &strings);
                for node in &tree.nodes {
                    let area = bounds(node);
                    let inside = area.left() >= 0.0 && area.right() <= size::WINDOW_WIDTH;
                    assert!(inside, "{case} {:?} {area:?}", node.role());
                    for text in [node.label(), node.value()].into_iter().flatten() {
                        assert!(one_unit(text), "{case} {text:?}");
                    }
                }
                panel_fits(&tree, &view, &strings, &case);
            }
        }
    }

    #[test]
    fn the_layout_height_does_not_change_with_the_strip() {
        let strings = english();
        let ctx = themed();
        let view = blurred();
        let block = |strip_shown| {
            let mut rect = Rect::NOTHING;
            let shown = pass(&view, None, strip_shown);
            frame(&ctx, Vec::new(), |ui| {
                let scope = ui.scope(|ui| main_view(ui, &shown, &strings));
                rect = scope.response.rect;
            });
            rect
        };
        let (with, without) = (block(true), block(false));
        assert!(with.height() > 0.0);
        assert_eq!(with, without);
    }
}
