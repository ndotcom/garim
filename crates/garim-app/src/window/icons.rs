// SPDX-License-Identifier: GPL-3.0-or-later
//! The window's icons: Lucide's files in `assets/icons/` (ADR-0005), drawn
//! as egui shapes.
//!
//! Invariants:
//! - The parser reads only the files compiled into Garim. It is total: any
//!   text gives an outline or an error, never a panic. It is closed: what
//!   lies outside the subset Lucide's files use is an error, not a guess,
//!   so a file drawn to other conventions is not painted wrongly.
//! - Its work is bounded: a file flattens to at most [`MAX_POINTS`] points.
//!   An arc's and a circle's points are counted before they are made; a
//!   cubic's are counted as epaint gives them, and none past the bound is
//!   kept.
//! - An icon whose file does not parse paints nothing; the caller's button
//!   keeps everything else.

use std::sync::OnceLock;

use egui::{Color32, Painter, Pos2, Shape, Vec2};

/// Lucide's grid: every file is drawn in a 24-unit square.
const GRID: f32 = 24.0;

/// The most points one file may flatten to: a bound on the parser's work.
const MAX_POINTS: usize = 4096;

/// The window's icons, each one file of `assets/icons/`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Icon {
    Settings,
    Help,
    ExternalLink,
    Back,
    Close,
    ChevronRight,
    ChevronDown,
    Globe,
}

impl Icon {
    /// Every icon, once.
    pub(crate) const ALL: [Icon; 8] = [
        Icon::Settings,
        Icon::Help,
        Icon::ExternalLink,
        Icon::Back,
        Icon::Close,
        Icon::ChevronRight,
        Icon::ChevronDown,
        Icon::Globe,
    ];

    /// The file's name in `assets/icons/` and its text, embedded.
    fn file(self) -> (&'static str, &'static str) {
        match self {
            Icon::Settings => (
                "settings.svg",
                include_str!("../../../../assets/icons/settings.svg"),
            ),
            Icon::Help => (
                "circle-question-mark.svg",
                include_str!("../../../../assets/icons/circle-question-mark.svg"),
            ),
            Icon::ExternalLink => (
                "external-link.svg",
                include_str!("../../../../assets/icons/external-link.svg"),
            ),
            Icon::Back => (
                "arrow-left.svg",
                include_str!("../../../../assets/icons/arrow-left.svg"),
            ),
            Icon::Close => ("x.svg", include_str!("../../../../assets/icons/x.svg")),
            Icon::ChevronRight => (
                "chevron-right.svg",
                include_str!("../../../../assets/icons/chevron-right.svg"),
            ),
            Icon::ChevronDown => (
                "chevron-down.svg",
                include_str!("../../../../assets/icons/chevron-down.svg"),
            ),
            Icon::Globe => (
                "globe.svg",
                include_str!("../../../../assets/icons/globe.svg"),
            ),
        }
    }
}

/// The shapes that draw `icon` in a square of `side` points centred on
/// `centre`, in `colour`: per stroke one line of width `side / 12` (Lucide's
/// 2 units of 24), and a filled circle of half that width at every open end
/// and every join, which Lucide's round caps and joins ask for and egui's
/// lines do not draw. `colour` must be opaque: the circles lie over the
/// line and would darken a translucent one where they overlap. Empty when
/// the icon's file is outside the subset (logged once).
pub(crate) fn shapes(icon: Icon, centre: Pos2, side: f32, colour: Color32) -> Vec<Shape> {
    shapes_of(outline(icon), centre, side, colour, false)
}

/// Paints [`shapes`].
pub(crate) fn paint(painter: &Painter, icon: Icon, centre: Pos2, side: f32, colour: Color32) {
    painter.extend(shapes(icon, centre, side, colour));
}

/// Paints [`shapes`] turned half a turn about `centre`: a chevron that
/// points down then points up, with no second file to keep in step.
pub(crate) fn paint_turned(
    painter: &Painter,
    icon: Icon,
    centre: Pos2,
    side: f32,
    colour: Color32,
) {
    painter.extend(shapes_of(outline(icon), centre, side, colour, true));
}

/// Whether a pass painted exactly [`shapes`]`(icon, centre, side, colour)`,
/// one after another, among its shapes: what the call sites' tests check.
#[cfg(test)]
pub(crate) fn is_painted(
    tree: &crate::window::test_support::Tree,
    icon: Icon,
    centre: Pos2,
    side: f32,
    colour: Color32,
) -> bool {
    is_run_painted(tree, &shapes(icon, centre, side, colour))
}

/// [`is_painted`] for what [`paint_turned`] paints.
#[cfg(test)]
pub(crate) fn is_painted_turned(
    tree: &crate::window::test_support::Tree,
    icon: Icon,
    centre: Pos2,
    side: f32,
    colour: Color32,
) -> bool {
    is_run_painted(tree, &shapes_of(outline(icon), centre, side, colour, true))
}

/// Whether a pass painted `wanted`, one after another, among its shapes.
#[cfg(test)]
fn is_run_painted(tree: &crate::window::test_support::Tree, wanted: &[Shape]) -> bool {
    let mut painted = Vec::new();
    crate::window::test_support::each_shape(tree, &mut |shape| painted.push(shape.clone()));
    !wanted.is_empty() && painted.windows(wanted.len()).any(|run| run == wanted)
}

/// [`shapes`] of an outline, or nothing when there is none; `turned`
/// places every point reflected through `centre` (a half turn).
fn shapes_of(
    outline: Option<&Outline>,
    centre: Pos2,
    side: f32,
    colour: Color32,
    turned: bool,
) -> Vec<Shape> {
    let Some(outline) = outline else {
        return Vec::new();
    };
    let origin = centre - Vec2::splat(side / 2.0);
    let place = |at: &Pos2| {
        let placed = origin + at.to_vec2() * (side / GRID);
        if turned {
            centre + (centre - placed)
        } else {
            placed
        }
    };
    let line = egui::Stroke::new(side / 12.0, colour);
    let mut shapes = Vec::new();
    for stroke in &outline.strokes {
        let points: Vec<Pos2> = stroke.points.iter().map(place).collect();
        let ends = match (stroke.closed, points.first(), points.last()) {
            (false, Some(first), Some(last)) => vec![*first, *last],
            _ => Vec::new(),
        };
        let joins = stroke
            .joins
            .iter()
            .filter_map(|join| points.get(*join).copied());
        let dots: Vec<Pos2> = ends.into_iter().chain(joins).collect();
        shapes.push(if stroke.closed {
            Shape::closed_line(points, line)
        } else {
            Shape::line(points, line)
        });
        shapes.extend(
            dots.into_iter()
                .map(|at| Shape::circle_filled(at, side / 24.0, colour)),
        );
    }
    shapes
}

/// The outline of `icon`'s file, parsed on first use; `None`, logged once,
/// when the file is outside the subset, so that icon paints nothing while
/// its button keeps its name, hit area and focus ring.
fn outline(icon: Icon) -> Option<&'static Outline> {
    static OUTLINES: [OnceLock<Option<Outline>>; Icon::ALL.len()] =
        [const { OnceLock::new() }; Icon::ALL.len()];
    OUTLINES
        .get(icon as usize)?
        .get_or_init(|| {
            let (file, text) = icon.file();
            parse(text)
                .inspect_err(|error| {
                    tracing::error!(
                        file,
                        kind = error.kind(),
                        "an icon's file is outside what Garim draws; it is not painted"
                    );
                })
                .ok()
        })
        .as_ref()
}

/// An icon in Lucide's 24-unit grid: its strokes, curves already flattened.
#[derive(Debug)]
struct Outline {
    strokes: Vec<Stroke>,
}

/// One drawn line of an outline.
#[derive(Debug)]
struct Stroke {
    points: Vec<Pos2>,
    /// A circle's stroke, which has no ends.
    closed: bool,
    /// Indices into `points` where two path commands meet; a flattened
    /// curve's interior points are not among them.
    joins: Vec<usize>,
}

/// Why a file is outside the subset of SVG this module draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParseError {
    /// A child element other than `<path d>` or `<circle cx cy r>`, or a
    /// malformed one.
    Element,
    /// No `<svg>` root, or one whose attributes are not Lucide's.
    Root,
    /// A path command outside `M L H V C A` (either case), or path data
    /// that does not start with a move.
    Command(char),
    /// A missing, malformed, exponent-bearing or out-of-range number.
    Number,
    /// An arc flag that is not `0` or `1`, or an arc that cannot be
    /// flattened to finite points.
    Arc,
    /// More points than [`MAX_POINTS`].
    TooLong,
}

impl ParseError {
    /// The error's kind as a fixed word, for the log: the app's log lines
    /// carry kinds Garim chose, not formatted values.
    fn kind(self) -> &'static str {
        match self {
            ParseError::Element => "element",
            ParseError::Root => "root",
            ParseError::Command(_) => "command",
            ParseError::Number => "number",
            ParseError::Arc => "arc",
            ParseError::TooLong => "too long",
        }
    }
}

/// The root attributes every Lucide file carries, with the values the
/// drawing below assumes: a file drawn to other conventions would be
/// painted wrongly, so it is refused.
const ROOT_REQUIRED: [(&str, &str); 6] = [
    ("viewBox", "0 0 24 24"),
    ("fill", "none"),
    ("stroke", "currentColor"),
    ("stroke-width", "2"),
    ("stroke-linecap", "round"),
    ("stroke-linejoin", "round"),
];
/// Root attributes that change nothing of the drawing.
const ROOT_IGNORED: [&str; 3] = ["xmlns", "width", "height"];

/// The outline of one of Lucide's files, or why the file is outside the
/// subset: a root `<svg>` with Lucide's attributes and children
/// `<path d>` and `<circle cx cy r>` only.
fn parse(svg: &str) -> Result<Outline, ParseError> {
    let mut text = Cursor::new(svg);
    if !text.eat("<svg") {
        return Err(ParseError::Root);
    }
    let root = attributes(&mut text, ">").ok_or(ParseError::Root)?;
    let lucides = ROOT_REQUIRED.iter().all(|wanted| root.contains(wanted))
        && root.iter().all(|(name, value)| {
            ROOT_IGNORED.contains(name) || ROOT_REQUIRED.contains(&(*name, *value))
        });
    if !lucides {
        return Err(ParseError::Root);
    }
    let mut outline = Builder::default();
    loop {
        text.skip_space();
        if text.eat("</svg") {
            text.skip_space();
            let closed = text.eat(">") && {
                text.skip_space();
                text.rest.is_empty()
            };
            return if closed {
                Ok(outline.done())
            } else {
                Err(ParseError::Root)
            };
        }
        child(&mut text, &mut outline)?;
    }
}

/// Reads one child element into `outline`.
fn child(text: &mut Cursor<'_>, outline: &mut Builder) -> Result<(), ParseError> {
    let is_path = text.eat("<path");
    if !is_path && !text.eat("<circle") {
        return Err(ParseError::Element);
    }
    let found = attributes(text, "/>").ok_or(ParseError::Element)?;
    if is_path {
        let [("d", data)] = found.as_slice() else {
            return Err(ParseError::Element);
        };
        return path_data(data, outline);
    }
    let value = |name: &str| {
        found
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| *value)
    };
    let (Some(x), Some(y), Some(r), 3) = (value("cx"), value("cy"), value("r"), found.len()) else {
        return Err(ParseError::Element);
    };
    outline.circle((lone_number(x)?, lone_number(y)?), lone_number(r)?)
}

/// The attributes of the tag `text` is in, up to `end` (`>` for the root,
/// `/>` for a child), or `None` when the tag is malformed or names an
/// attribute twice.
fn attributes<'a>(text: &mut Cursor<'a>, end: &str) -> Option<Vec<(&'a str, &'a str)>> {
    let mut found = Vec::new();
    loop {
        let spaced = text.skip_space();
        if text.eat(end) {
            return Some(found);
        }
        let name_length = text
            .rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == ':'))?;
        let (name, rest) = text.rest.split_at_checked(name_length)?;
        text.rest = rest;
        if !spaced || name.is_empty() || !text.eat("=\"") {
            return None;
        }
        let (value, rest) = text.rest.split_at_checked(text.rest.find('"')?)?;
        text.rest = rest.get(1..)?;
        if found.iter().any(|(seen, _)| *seen == name) {
            return None;
        }
        found.push((name, value));
    }
}

/// A number that is the whole of an attribute's value.
fn lone_number(value: &str) -> Result<f64, ParseError> {
    let mut text = Cursor::new(value);
    let number = text.number()?;
    text.skip_space();
    if text.rest.is_empty() {
        Ok(number)
    } else {
        Err(ParseError::Number)
    }
}

/// Reads a path's `d` into `outline`.
fn path_data(data: &str, outline: &mut Builder) -> Result<(), ParseError> {
    let mut text = Cursor::new(data);
    let mut pen = Pen::default();
    let mut command: Option<char> = None;
    loop {
        let comma = text.skip_separators();
        let next = text.rest.chars().next();
        if comma && !next.is_some_and(starts_number) {
            return Err(ParseError::Number);
        }
        let Some(next) = next else {
            break;
        };
        if next.is_ascii_alphabetic() {
            text.rest = text.rest.get(next.len_utf8()..).unwrap_or_default();
            if command.is_none() && !matches!(next, 'M' | 'm') {
                return Err(ParseError::Command(next));
            }
            command = Some(next);
        } else if !starts_number(next) || command.is_none() {
            return Err(match command {
                Some(_) => ParseError::Number,
                None => ParseError::Command(next),
            });
        }
        let Some(current) = command else { break };
        command = Some(pen.command(current, &mut text, outline)?);
    }
    pen.finish(outline);
    Ok(())
}

/// Whether a number can start with `c`.
fn starts_number(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '.' | '-' | '+')
}

/// A position in text being read; it only ever moves forward, by slicing
/// at boundaries it has found, so no read can panic.
struct Cursor<'a> {
    rest: &'a str,
    /// A number or an arc flag was the last thing read, so one comma may
    /// follow it (SVG's `comma-wsp` lies only between numbers).
    after_number: bool,
}

impl<'a> Cursor<'a> {
    fn new(rest: &'a str) -> Self {
        Cursor {
            rest,
            after_number: false,
        }
    }
    /// Steps over `prefix` if the text starts with it.
    fn eat(&mut self, prefix: &str) -> bool {
        match self.rest.strip_prefix(prefix) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    /// Steps over XML whitespace; whether there was any.
    fn skip_space(&mut self) -> bool {
        let before = self.rest.len();
        self.rest = self.rest.trim_start_matches([' ', '\t', '\n', '\r']);
        self.rest.len() < before
    }

    /// Steps over whitespace and, right after a number, at most one comma
    /// with whitespace around it; whether it stepped over a comma, after
    /// which another number must follow.
    fn skip_separators(&mut self) -> bool {
        self.skip_space();
        let comma = std::mem::take(&mut self.after_number) && self.eat(",");
        self.skip_space();
        comma
    }

    /// SVG's number without an exponent: a sign, digits, a point, digits,
    /// at least one digit in all; numbers may run together (`0-3.32`,
    /// `.5.5`). Larger than [`MAX_NUMBER`] in size: an error.
    fn number(&mut self) -> Result<f64, ParseError> {
        self.skip_separators();
        let bytes = self.rest.as_bytes();
        let digits = |from: usize| {
            bytes.get(from..).map_or(0, |tail| {
                tail.iter().take_while(|b| b.is_ascii_digit()).count()
            })
        };
        let sign = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
        let whole = digits(sign);
        let mut end = sign + whole;
        let mut fraction = 0;
        if bytes.get(end) == Some(&b'.') {
            fraction = digits(end + 1);
            end += 1 + fraction;
        }
        if whole + fraction == 0 || matches!(bytes.get(end), Some(b'e' | b'E')) {
            return Err(ParseError::Number);
        }
        let (number, rest) = self.rest.split_at_checked(end).ok_or(ParseError::Number)?;
        let value: f64 = number.parse().map_err(|_| ParseError::Number)?;
        if !value.is_finite() || value.abs() > MAX_NUMBER {
            return Err(ParseError::Number);
        }
        self.rest = rest;
        self.after_number = true;
        Ok(value)
    }

    fn pair(&mut self) -> Result<(f64, f64), ParseError> {
        Ok((self.number()?, self.number()?))
    }

    /// An arc flag: one character, `0` or `1`.
    fn flag(&mut self) -> Result<bool, ParseError> {
        self.skip_separators();
        let flag = match self.rest.chars().next() {
            Some('0') => false,
            Some('1') => true,
            _ => return Err(ParseError::Arc),
        };
        self.rest = self.rest.get(1..).unwrap_or_default();
        self.after_number = true;
        Ok(flag)
    }
}

/// The largest number a file may write: Lucide's grid is 24 units, so a
/// larger one is a file this module was not made for.
const MAX_NUMBER: f64 = 1000.0;
/// How far, in grid units, a flattened curve may lie from the true one:
/// 0.02 pt in a 24-pt box, 0.04 of a pixel at 2x.
const TOLERANCE: f64 = 0.02;

/// The strokes read so far and the points they hold, within
/// [`MAX_POINTS`].
#[derive(Default)]
struct Builder {
    strokes: Vec<Stroke>,
    points: usize,
}

impl Builder {
    /// Counts `more` points against [`MAX_POINTS`] before they are made.
    fn reserve(&mut self, more: usize) -> Result<(), ParseError> {
        self.points = self
            .points
            .checked_add(more)
            .filter(|total| *total <= MAX_POINTS)
            .ok_or(ParseError::TooLong)?;
        Ok(())
    }

    /// A `<circle>`: one closed stroke, flattened as an arc is.
    fn circle(&mut self, (x, y): (f64, f64), r: f64) -> Result<(), ParseError> {
        if r < 0.0 {
            return Err(ParseError::Number);
        }
        if r < TOLERANCE {
            return Ok(());
        }
        let steps = segments(std::f64::consts::TAU, r)?;
        self.reserve(steps)?;
        let points = (0..steps)
            .map(|step| {
                let angle = std::f64::consts::TAU * step as f64 / steps as f64;
                point((x + r * angle.cos(), y + r * angle.sin()))
            })
            .collect();
        self.strokes.push(Stroke {
            points,
            closed: true,
            joins: Vec::new(),
        });
        Ok(())
    }

    fn done(self) -> Outline {
        Outline {
            strokes: self.strokes,
        }
    }
}

/// How many chords follow an arc of `sweep` radians on radius `radius`
/// (at least [`TOLERANCE`]) within [`TOLERANCE`] of it; checked finite and
/// within [`MAX_POINTS`] before anything is made.
fn segments(sweep: f64, radius: f64) -> Result<usize, ParseError> {
    let step = 2.0 * (1.0 - TOLERANCE / radius).acos();
    let count = (sweep.abs() / step).ceil();
    // Checked before `max`, which would turn a NaN into 1.
    if !count.is_finite() {
        return Err(ParseError::Arc);
    }
    let count = count.max(1.0);
    if count > MAX_POINTS as f64 {
        return Err(ParseError::TooLong);
    }
    Ok(count as usize)
}

fn point((x, y): (f64, f64)) -> Pos2 {
    Pos2::new(x as f32, y as f32)
}

/// The sub-path being drawn: the current point, its points, and where its
/// commands meet.
#[derive(Default)]
struct Pen {
    at: (f64, f64),
    points: Vec<Pos2>,
    joins: Vec<usize>,
    /// The end of the last command that drew something, which becomes a
    /// join when another command draws after it.
    last_end: Option<usize>,
}

impl Pen {
    /// Reads the operands of one `command` and draws it; the command that
    /// a repeat without a letter means (a line-to after a move).
    fn command(
        &mut self,
        command: char,
        text: &mut Cursor<'_>,
        outline: &mut Builder,
    ) -> Result<char, ParseError> {
        let relative = command.is_ascii_lowercase();
        let origin = if relative { self.at } else { (0.0, 0.0) };
        let offset = |(x, y): (f64, f64)| (origin.0 + x, origin.1 + y);
        match command {
            'M' | 'm' => {
                let to = offset(text.pair()?);
                self.move_to(to, outline)?;
                return Ok(if relative { 'l' } else { 'L' });
            }
            'L' | 'l' => self.line_to(offset(text.pair()?), outline)?,
            'H' | 'h' => {
                let x = text.number()?;
                self.line_to((origin.0 + x, self.at.1), outline)?;
            }
            'V' | 'v' => {
                let y = text.number()?;
                self.line_to((self.at.0, origin.1 + y), outline)?;
            }
            'C' | 'c' => {
                let (first, second) = (offset(text.pair()?), offset(text.pair()?));
                self.cubic_to(first, second, offset(text.pair()?), outline)?;
            }
            'A' | 'a' => {
                let (radii, rotation) = (text.pair()?, text.number()?);
                let (large, sweep) = (text.flag()?, text.flag()?);
                let arc = ArcTo {
                    radii,
                    rotation,
                    large,
                    sweep,
                    to: offset(text.pair()?),
                };
                self.arc_to(&arc, outline)?;
            }
            other => return Err(ParseError::Command(other)),
        }
        Ok(command)
    }

    fn move_to(&mut self, to: (f64, f64), outline: &mut Builder) -> Result<(), ParseError> {
        self.finish(outline);
        outline.reserve(1)?;
        self.points.push(point(to));
        self.at = to;
        Ok(())
    }

    fn line_to(&mut self, to: (f64, f64), outline: &mut Builder) -> Result<(), ParseError> {
        outline.reserve(1)?;
        self.points.push(point(to));
        self.ended(to);
        Ok(())
    }

    /// A cubic, flattened by epaint's own flattening; the points are
    /// counted against the bound as they come, so a large curve stops at
    /// [`MAX_POINTS`] instead of filling memory.
    fn cubic_to(
        &mut self,
        first: (f64, f64),
        second: (f64, f64),
        to: (f64, f64),
        outline: &mut Builder,
    ) -> Result<(), ParseError> {
        let curve = egui::epaint::CubicBezierShape::from_points_stroke(
            [point(self.at), point(first), point(second), point(to)],
            false,
            egui::Color32::TRANSPARENT,
            egui::Stroke::NONE,
        );
        let before = self.points.len();
        let mut bounded = Ok(());
        // The flattening's first point is the start, already drawn, so the
        // callback form, which omits it, is used.
        curve.for_each_flattened_with_t(TOLERANCE as f32, &mut |at, _| {
            bounded = bounded.and_then(|()| outline.reserve(1));
            if bounded.is_ok() {
                self.points.push(at);
            }
        });
        bounded?;
        if self.points.len() > before {
            if let Some(last) = self.points.last_mut() {
                *last = point(to);
            }
            self.ended(to);
        }
        self.at = to;
        Ok(())
    }

    /// SVG's elliptical arc by the specification's endpoint-to-centre
    /// conversion. Radii under [`TOLERANCE`] as written, or a zero
    /// radius, draw a straight line; this departs from SVG, which would
    /// scale tiny radii up, and no bundled file meets it.
    fn arc_to(&mut self, arc: &ArcTo, outline: &mut Builder) -> Result<(), ParseError> {
        if arc.to == self.at {
            return Ok(());
        }
        let (rx, ry) = (arc.radii.0.abs(), arc.radii.1.abs());
        if rx == 0.0 || ry == 0.0 || rx.max(ry) < TOLERANCE {
            return self.line_to(arc.to, outline);
        }
        // End points a rounding apart are the same point: the sweep between
        // them can come out as a whole turn, which SVG would not draw.
        let chord = (arc.to.0 - self.at.0).hypot(arc.to.1 - self.at.1);
        if chord < 1e-9 * rx.max(ry) {
            self.at = arc.to;
            return Ok(());
        }
        let ellipse = Ellipse::through(self.at, arc, rx, ry).ok_or(ParseError::Arc)?;
        let steps = segments(ellipse.sweep, ellipse.rx.max(ellipse.ry))?;
        outline.reserve(steps)?;
        self.points
            .extend((1..steps).map(|step| point(ellipse.at(step as f64 / steps as f64))));
        self.points.push(point(arc.to));
        self.ended(arc.to);
        Ok(())
    }

    /// A command that drew something ended at `to`.
    fn ended(&mut self, to: (f64, f64)) {
        if let Some(previous) = self.last_end {
            self.joins.push(previous);
        }
        self.last_end = Some(self.points.len().saturating_sub(1));
        self.at = to;
    }

    /// Ends the sub-path: one that drew nothing (a lone move) is dropped.
    fn finish(&mut self, outline: &mut Builder) {
        let points = std::mem::take(&mut self.points);
        let joins = std::mem::take(&mut self.joins);
        self.last_end = None;
        if points.len() >= 2 {
            outline.strokes.push(Stroke {
                points,
                closed: false,
                joins,
            });
        }
    }
}

/// An arc command's operands, the end point already absolute.
struct ArcTo {
    radii: (f64, f64),
    /// The ellipse's rotation, in degrees.
    rotation: f64,
    large: bool,
    sweep: bool,
    to: (f64, f64),
}

/// An arc in centre form.
struct Ellipse {
    centre: (f64, f64),
    rx: f64,
    ry: f64,
    /// The rotation's cosine and sine.
    turn: (f64, f64),
    start: f64,
    sweep: f64,
}

impl Ellipse {
    /// The arc from `from` that `arc` describes (SVG 1.1, appendix F.6.5
    /// and F.6.6: radii scaled up when too small); `None` when the numbers
    /// do not give a finite one.
    fn through(from: (f64, f64), arc: &ArcTo, rx: f64, ry: f64) -> Option<Ellipse> {
        let (sin, cos) = arc.rotation.to_radians().sin_cos();
        let (dx, dy) = ((from.0 - arc.to.0) / 2.0, (from.1 - arc.to.1) / 2.0);
        let (x1, y1) = (cos * dx + sin * dy, -sin * dx + cos * dy);
        let scale = ((x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry))
            .sqrt()
            .max(1.0);
        let (rx, ry) = (rx * scale, ry * scale);
        let numerator = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
        let denominator = rx * rx * y1 * y1 + ry * ry * x1 * x1;
        let sign = if arc.large == arc.sweep { -1.0 } else { 1.0 };
        let factor = sign * (numerator / denominator).max(0.0).sqrt();
        let (cx, cy) = (factor * rx * y1 / ry, -factor * ry * x1 / rx);
        let centre = (
            cos * cx - sin * cy + (from.0 + arc.to.0) / 2.0,
            sin * cx + cos * cy + (from.1 + arc.to.1) / 2.0,
        );
        let start = ((y1 - cy) / ry).atan2((x1 - cx) / rx);
        let end = ((-y1 - cy) / ry).atan2((-x1 - cx) / rx);
        let mut sweep = (end - start).rem_euclid(std::f64::consts::TAU);
        if !arc.sweep && sweep > 0.0 {
            sweep -= std::f64::consts::TAU;
        }
        let finite = [centre.0, centre.1, rx, ry, start, sweep];
        finite
            .iter()
            .all(|value| value.is_finite())
            .then_some(Ellipse {
                centre,
                rx,
                ry,
                turn: (cos, sin),
                start,
                sweep,
            })
    }

    /// The point a `fraction` of the way along the arc.
    fn at(&self, fraction: f64) -> (f64, f64) {
        let (sin, cos) = (self.start + self.sweep * fraction).sin_cos();
        let (x, y) = (self.rx * cos, self.ry * sin);
        let (turn_cos, turn_sin) = self.turn;
        (
            self.centre.0 + turn_cos * x - turn_sin * y,
            self.centre.1 + turn_sin * x + turn_cos * y,
        )
    }
}

#[cfg(test)]
mod tests {
    // Path fragments quoted in these tests are from Lucide 1.91.0 (ISC/MIT; `assets/icons/LICENSE`).
    use super::*;
    use egui::pos2;
    use sha2::{Digest, Sha256};
    use std::path::PathBuf;

    /// How far an arc's poly-line may lie from its curve: the flattening
    /// tolerance plus rounding.
    const ARC_BOUND: f32 = 0.02 + 1e-4;
    /// The cubic's bound: epaint's flattening tolerance is an estimate, not
    /// a proven bound.
    const CUBIC_BOUND: f32 = 0.03;

    fn outline_of(icon: Icon) -> Outline {
        parse(icon.file().1).unwrap()
    }

    /// `body` inside a root with Lucide's attributes.
    fn svg(body: &str) -> String {
        format!(
            "<svg\n  xmlns=\"http://www.w3.org/2000/svg\"\n  width=\"24\"\n  height=\"24\"\n  viewBox=\"0 0 24 24\"\n  fill=\"none\"\n  stroke=\"currentColor\"\n  stroke-width=\"2\"\n  stroke-linecap=\"round\"\n  stroke-linejoin=\"round\"\n>\n  {body}\n</svg>\n"
        )
    }

    fn path(d: &str) -> Result<Outline, ParseError> {
        parse(&svg(&format!("<path d=\"{d}\" />")))
    }

    /// The poly-line of each command of `stroke`: from the command's start
    /// point (the previous end) through its own points.
    fn pieces(stroke: &Stroke) -> Vec<&[Pos2]> {
        let last = stroke.points.len() - 1;
        let mut bounds = vec![0];
        bounds.extend(&stroke.joins);
        bounds.push(last);
        bounds
            .windows(2)
            .map(|pair| &stroke.points[pair[0]..=pair[1]])
            .collect()
    }

    /// The least distance from `point` to the segments of `line`.
    fn distance(point: Pos2, line: &[Pos2]) -> f32 {
        line.windows(2)
            .map(|pair| {
                let (a, b) = (pair[0], pair[1]);
                let along = b - a;
                let t = if along.length_sq() == 0.0 {
                    0.0
                } else {
                    ((point - a).dot(along) / along.length_sq()).clamp(0.0, 1.0)
                };
                (a + along * t).distance(point)
            })
            .fold(f32::INFINITY, f32::min)
    }

    /// The centre of the circle through three points.
    fn circumcentre(a: Pos2, b: Pos2, c: Pos2) -> Pos2 {
        let d = 2.0 * (a.x * (b.y - c.y) + b.x * (c.y - a.y) + c.x * (a.y - b.y));
        let square = |p: Pos2| p.x * p.x + p.y * p.y;
        pos2(
            (square(a) * (b.y - c.y) + square(b) * (c.y - a.y) + square(c) * (a.y - b.y)) / d,
            (square(a) * (c.x - b.x) + square(b) * (a.x - c.x) + square(c) * (b.x - a.x)) / d,
        )
    }

    fn near(a: Pos2, b: Pos2, within: f32) -> bool {
        a.distance(b) <= within
    }

    #[test]
    fn every_bundled_file_parses() {
        let shape = |icon: Icon| -> Vec<bool> {
            outline_of(icon).strokes.iter().map(|s| s.closed).collect()
        };
        assert_eq!(shape(Icon::Settings), [false, true]);
        assert_eq!(shape(Icon::Help), [true, false, false]);
        assert_eq!(shape(Icon::ExternalLink), [false, false, false]);
        assert_eq!(shape(Icon::Back), [false, false]);
        assert_eq!(shape(Icon::Close), [false, false]);
        assert_eq!(shape(Icon::ChevronRight), [false]);
        assert_eq!(shape(Icon::ChevronDown), [false]);
        assert_eq!(shape(Icon::Globe), [true, false, false]);
        let gear = outline_of(Icon::Settings);
        let teeth = &gear.strokes[0].points;
        assert!(near(teeth[0], teeth[teeth.len() - 1], 0.01));
        for icon in Icon::ALL {
            for stroke in outline_of(icon).strokes {
                assert!(
                    stroke.points.windows(2).all(|pair| pair[0] != pair[1]),
                    "{icon:?} repeats a point"
                );
            }
        }
    }

    #[test]
    fn the_straight_glyphs_are_exactly_the_files_points() {
        let points = |icon: Icon| -> Vec<Vec<Pos2>> {
            outline_of(icon)
                .strokes
                .into_iter()
                .map(|s| s.points)
                .collect()
        };
        assert_eq!(
            points(Icon::Close),
            [
                vec![pos2(18.0, 6.0), pos2(6.0, 18.0)],
                vec![pos2(6.0, 6.0), pos2(18.0, 18.0)],
            ]
        );
        let chevron = outline_of(Icon::ChevronRight);
        assert_eq!(
            chevron.strokes[0].points,
            [pos2(9.0, 18.0), pos2(15.0, 12.0), pos2(9.0, 6.0)]
        );
        assert_eq!(chevron.strokes[0].joins, [1]);
        let down = outline_of(Icon::ChevronDown);
        assert_eq!(
            down.strokes[0].points,
            [pos2(6.0, 9.0), pos2(12.0, 15.0), pos2(18.0, 9.0)]
        );
        assert_eq!(down.strokes[0].joins, [1]);
        assert_eq!(
            outline_of(Icon::Globe).strokes[2].points,
            [pos2(2.0, 12.0), pos2(22.0, 12.0)]
        );
        let arrow = outline_of(Icon::Back);
        assert_eq!(
            arrow.strokes[0].points,
            [pos2(12.0, 19.0), pos2(5.0, 12.0), pos2(12.0, 5.0)]
        );
        assert_eq!(arrow.strokes[0].joins, [1]);
        assert_eq!(arrow.strokes[1].points, [pos2(19.0, 12.0), pos2(5.0, 12.0)]);
        let link = outline_of(Icon::ExternalLink);
        assert_eq!(
            link.strokes[0].points,
            [pos2(15.0, 3.0), pos2(21.0, 3.0), pos2(21.0, 9.0)]
        );
        assert_eq!(link.strokes[1].points, [pos2(10.0, 14.0), pos2(21.0, 3.0)]);
        assert_eq!(
            outline_of(Icon::Help).strokes[2].points,
            [pos2(12.0, 17.0), pos2(12.01, 17.0)]
        );
        let joins: Vec<usize> = link.strokes.iter().map(|s| s.joins.len()).collect();
        assert_eq!(joins, [1, 0, 6]);
        let arcs = link
            .strokes
            .iter()
            .flat_map(|s| pieces(s))
            .filter(|piece| piece.len() > 2)
            .count();
        assert_eq!(arcs, 3);
        the_letters_no_bundled_file_uses_end_where_they_should();
    }

    fn the_letters_no_bundled_file_uses_end_where_they_should() {
        // From (1, 1): `L2 2` ends at (2, 2); `l1 0` at (3, 2); `C4 3 5 3
        // 6 2` at (6, 2); `c1 0 1 1 2 1` at (6 + 2, 2 + 1) = (8, 3); `V5` at
        // (8, 5); `v1` at (8, 6); `H9` at (9, 6); `h1` at (10, 6).
        let outline = path("M1 1L2 2l1 0C4 3 5 3 6 2c1 0 1 1 2 1V5v1H9h1").unwrap();
        let [stroke] = outline.strokes.as_slice() else {
            panic!("one stroke expected")
        };
        let ends: Vec<Pos2> = stroke.joins.iter().map(|j| stroke.points[*j]).collect();
        assert_eq!(
            ends,
            [
                pos2(2.0, 2.0),
                pos2(3.0, 2.0),
                pos2(6.0, 2.0),
                pos2(8.0, 3.0),
                pos2(8.0, 5.0),
                pos2(8.0, 6.0),
                pos2(9.0, 6.0),
            ]
        );
        assert_eq!(stroke.points[0], pos2(1.0, 1.0));
        assert_eq!(stroke.points[stroke.points.len() - 1], pos2(10.0, 6.0));
        assert!(stroke.points.windows(2).all(|pair| pair[0] != pair[1]));
    }

    /// The least distance from `point` to the axis-aligned ellipse about
    /// `centre` with radii `rx` and `ry`, by 20,000 samples: on the radii
    /// here they lie under 0.001 apart, which adds under 1e-5 to a
    /// distance near 0.02.
    fn distance_to_ellipse(point: Pos2, centre: Pos2, rx: f32, ry: f32) -> f32 {
        (0..20_000)
            .map(|step| {
                let angle = std::f32::consts::TAU * step as f32 / 20_000.0;
                centre + egui::vec2(rx * angle.cos(), ry * angle.sin())
            })
            .map(|on| on.distance(point))
            .fold(f32::INFINITY, f32::min)
    }

    /// Every chord of `piece` has its midpoint within [`ARC_BOUND`] of the
    /// true curve: the vertices lie on it by construction, the chords'
    /// middles are where a flattening strays.
    fn chords_hug(piece: &[Pos2], centre: Pos2, rx: f32, ry: f32) {
        for pair in piece.windows(2) {
            let middle = pair[0].lerp(pair[1], 0.5);
            let off = distance_to_ellipse(middle, centre, rx, ry);
            assert!(off <= ARC_BOUND, "{middle:?} lies {off} off");
        }
    }

    #[test]
    fn arcs_and_circles_lie_on_their_curves() {
        the_help_marks_circle_hook_and_curve_lie_on_their_curves();
        the_link_and_gear_arcs_lie_on_their_curves();
    }

    fn the_help_marks_circle_hook_and_curve_lie_on_their_curves() {
        let help = outline_of(Icon::Help);
        let ring = &help.strokes[0].points;
        let centre = pos2(12.0, 12.0);
        for (index, point) in ring.iter().enumerate() {
            assert!(
                (point.distance(centre) - 10.0).abs() <= ARC_BOUND,
                "{point:?}"
            );
            let next = ring[(index + 1) % ring.len()];
            let middle = point.lerp(next, 0.5);
            assert!(
                (middle.distance(centre) - 10.0).abs() <= ARC_BOUND,
                "{middle:?}"
            );
        }
        // `M9 9.5a3 2.5 0 0 1 6 0`: centre (12, 9.5), from angle π through
        // 3π/2, where it reaches y = 9.5 − 2.5 = 7, to (15, 9.5).
        let hook = pieces(&help.strokes[1]);
        let arc = hook[0];
        assert_eq!(arc[0], pos2(9.0, 9.5));
        assert!(near(arc[arc.len() - 1], pos2(15.0, 9.5), 1e-4));
        assert!(distance(pos2(12.0, 7.0), arc) <= ARC_BOUND);
        assert!(arc.iter().all(|p| p.y <= 9.52), "{arc:?}");
        chords_hug(arc, pos2(12.0, 9.5), 3.0, 2.5);
        // `c0 2-2 2-3 3.5` from (15, 9.5): control points (15, 11.5) and
        // (13, 11.5), end (12, 13). B(1/2) = (P0 + 3P1 + 3P2 + P3) / 8 =
        // (13.875, 11.4375); B(1/4) = (27P0 + 27P1 + 9P2 + P3) / 64 =
        // (14.671875, 10.6796875).
        let curve = hook[1];
        assert!(near(curve[curve.len() - 1], pos2(12.0, 13.0), 1e-4));
        assert!(distance(pos2(13.875, 11.4375), curve) <= CUBIC_BOUND);
        assert!(distance(pos2(14.671875, 10.679_687_5), curve) <= CUBIC_BOUND);
    }

    fn the_link_and_gear_arcs_lie_on_their_curves() {
        // `M18 13v6a2 2 0 0 1-2 2`: (18, 19) to (16, 21) about (16, 19),
        // through (16 + √2, 19 + √2).
        let link = outline_of(Icon::ExternalLink);
        let arc = pieces(&link.strokes[2])[1];
        assert_eq!(arc[0], pos2(18.0, 19.0));
        assert!(near(arc[arc.len() - 1], pos2(16.0, 21.0), 1e-4));
        assert!(distance(pos2(17.414, 20.414), arc) <= ARC_BOUND);
        chords_hug(arc, pos2(16.0, 19.0), 2.0, 2.0);
        // The gear's first arc, radius 2.34 from (9.671, 4.136) to
        // (14.330, 4.136): its centre lies sqrt(2.34² − 2.3295²) = 0.2214
        // below the chord's middle, at (12.0005, 4.3574); its top is
        // 2.34 above that, (12.0005, 2.0174).
        let gear = outline_of(Icon::Settings);
        let teeth = pieces(&gear.strokes[0]);
        assert_eq!(teeth.len(), 12);
        assert!(distance(pos2(12.0, 2.017), teeth[0]) <= ARC_BOUND);
        // sqrt(2.34² − 2.3295²) = 0.2214266, so the centre is (12.0005,
        // 4.3574266).
        chords_hug(teeth[0], pos2(12.0005, 4.357_426_6), 2.34, 2.34);
        for tooth in teeth {
            let centre = circumcentre(tooth[0], tooth[tooth.len() / 2], tooth[tooth.len() - 1]);
            for point in tooth {
                assert!(
                    (point.distance(centre) - 2.34).abs() <= ARC_BOUND,
                    "{point:?}"
                );
            }
        }
    }

    #[test]
    fn the_globes_meridian_arcs_lie_on_their_curves_inside_the_box() {
        // `M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20`: a chord of 20
        // on radius 14.5 puts each centre sqrt(14.5² − 10²) = 10.5 off the
        // chord's middle. The first arc, counter-clockwise from the top,
        // turns about (22.5, 12) and reaches x = 8; the second about
        // (1.5, 12) and reaches x = 16.
        let globe = outline_of(Icon::Globe);
        let meridian = pieces(&globe.strokes[1]);
        assert_eq!(meridian.len(), 2);
        assert!(distance(pos2(8.0, 12.0), meridian[0]) <= ARC_BOUND);
        chords_hug(meridian[0], pos2(22.5, 12.0), 14.5, 14.5);
        assert!(distance(pos2(16.0, 12.0), meridian[1]) <= ARC_BOUND);
        chords_hug(meridian[1], pos2(1.5, 12.0), 14.5, 14.5);
        let box_ = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(GRID, GRID));
        for stroke in &globe.strokes {
            for point in &stroke.points {
                assert!(box_.contains(*point), "{point:?}");
            }
        }
    }

    fn the_large_arc_flag_takes_the_long_way_round() {
        // From (0, 0) to (1, 1), radius 1, both flags set: the centre is
        // (1, 0) and the arc runs three quarters of a turn through (1, −1)
        // and (2, 0); the short arc would pass near (0.707, 0.293).
        let outline = path("M0 0a1 1 0 1 1 1 1").unwrap();
        let arc = pieces(&outline.strokes[0])[0];
        for point in arc {
            assert!(
                (point.distance(pos2(1.0, 0.0)) - 1.0).abs() <= ARC_BOUND,
                "{point:?}"
            );
        }
        assert!(distance(pos2(2.0, 0.0), arc) <= ARC_BOUND);
        chords_hug(arc, pos2(1.0, 0.0), 1.0, 1.0);
        assert!(distance(pos2(0.707, 0.293), arc) > 0.5);
    }

    #[test]
    fn the_parser_refuses_what_is_outside_the_subset() {
        roots_other_than_lucides_are_refused();
        elements_commands_and_numbers_outside_the_subset_are_refused();
        small_or_flat_or_empty_arcs_are_lines_or_nothing();
        commas_separate_numbers_and_nothing_else();
        the_large_arc_flag_takes_the_long_way_round();
    }

    fn roots_other_than_lucides_are_refused() {
        use ParseError::*;
        let root = |attributes: &str| {
            parse(&format!(
                "<svg {attributes}>\n  <path d=\"M1 1L2 2\" />\n</svg>\n"
            ))
            .err()
        };
        let lucide = "viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"";
        assert!(root(lucide).is_none());
        assert_eq!(root(&lucide.replace("0 0 24 24", "0 0 16 16")), Some(Root));
        assert_eq!(
            root(&lucide.replace("width=\"2\"", "width=\"1.5\"")),
            Some(Root)
        );
        assert_eq!(
            root(&lucide.replace("\"none\"", "\"currentColor\"")),
            Some(Root)
        );
        assert_eq!(
            root(&lucide.replace("stroke=\"currentColor\" ", "")),
            Some(Root)
        );
        assert_eq!(root(&format!("{lucide} class=\"x\"")), Some(Root));
        assert_eq!(parse("").err(), Some(Root));
    }

    fn elements_commands_and_numbers_outside_the_subset_are_refused() {
        use ParseError::*;
        let refused: [(&str, ParseError); 15] = [
            // A comma separates numbers only: not before the first,
            // doubled or trailing, and not in a lone number.
            ("<path d=\"M,1,2\" />", Number),
            ("<path d=\"M1,,2\" />", Number),
            ("<path d=\"M1 2,\" />", Number),
            ("<circle cx=\",12\" cy=\"12\" r=\"3\" />", Number),
            ("<path d=\"M1 1L2 2Z\" />", Command('Z')),
            ("<path d=\"M1 1Q2 2 3 3\" />", Command('Q')),
            ("<path d=\"M1 1S2 2 3 3\" />", Command('S')),
            ("<path d=\"M1 1T2 2\" />", Command('T')),
            ("<rect x=\"1\" y=\"1\" width=\"2\" height=\"2\" />", Element),
            ("<line x1=\"1\" y1=\"1\" x2=\"2\" y2=\"2\" />", Element),
            ("<path d=\"M1 1L2 2\" transform=\"scale(2)\" />", Element),
            ("<path d=\"M1\" />", Number),
            ("<path d=\"M1 2 L\" />", Number),
            ("<path d=\"M1e3 0\" />", Number),
            ("<path d=\"M9999 0\" />", Number),
        ];
        for (body, error) in refused {
            assert_eq!(parse(&svg(body)).err(), Some(error), "{body}");
        }
        assert_eq!(path("M0 0a1 1 0 2 0 1 1").err(), Some(Arc));
        let long = format!("M0 0{}", "L1 1".repeat(5000));
        assert_eq!(path(&long).err(), Some(TooLong));
    }

    fn small_or_flat_or_empty_arcs_are_lines_or_nothing() {
        let points = |d: &str| -> Vec<Vec<Pos2>> {
            path(d)
                .unwrap()
                .strokes
                .into_iter()
                .map(|s| s.points)
                .collect()
        };
        assert_eq!(
            points("M0 0a0.005 0.005 0 0 1 0.001 0"),
            [vec![pos2(0.0, 0.0), pos2(0.001, 0.0)]]
        );
        assert_eq!(
            points("M0 0a0 5 0 0 1 3 0"),
            [vec![pos2(0.0, 0.0), pos2(3.0, 0.0)]]
        );
        assert!(points("M1 1a2 2 0 0 1 0 0").is_empty());
        // End points 1e-10 apart: with the large-arc flag, rounding makes
        // the sweep a whole turn; it is treated as identical end points.
        assert!(points("M1 1a2 2 0 1 1 0.0000000001 0").is_empty());
        assert_eq!(
            points("M0 0a0.000000001 0.000000001 0 0 1 900 900"),
            [vec![pos2(0.0, 0.0), pos2(900.0, 900.0)]]
        );
        assert!(points("M1 2").is_empty());
    }

    /// A comma between two numbers reads as a space; one that is not
    /// between two numbers is refused.
    fn commas_separate_numbers_and_nothing_else() {
        let strokes = |d: &str| -> Vec<(Vec<Pos2>, bool, Vec<usize>)> {
            path(d)
                .unwrap()
                .strokes
                .into_iter()
                .map(|s| (s.points, s.closed, s.joins))
                .collect()
        };
        for (with_commas, spaced) in [
            ("M1,2 3,4", "M1 2 3 4"),
            ("M1 2,3 4", "M1 2 3 4"),
            ("M1 2 L3 , 4", "M1 2 L3 4"),
            ("M0 0a1,1 0 0,1 2,0", "M0 0a1 1 0 0 1 2 0"),
        ] {
            let read = strokes(with_commas);
            assert!(!read.is_empty(), "{with_commas}");
            assert_eq!(read, strokes(spaced), "{with_commas}");
        }
        for refused in ["M1 2,L3 4", "M1 2L,3 4"] {
            assert_eq!(path(refused).err(), Some(ParseError::Number), "{refused}");
        }
    }

    #[test]
    fn a_segment_count_that_is_not_a_number_is_an_error() {
        assert_eq!(segments(f64::NAN, 1.0), Err(ParseError::Arc));
        assert_eq!(segments(1.0, f64::NAN), Err(ParseError::Arc));
    }

    #[test]
    fn no_cut_or_changed_byte_of_a_bundled_file_makes_the_parser_panic() {
        // Returning is the proof: every call ends in `Ok` or `Err`.
        let alphabet = ['Z', '<', '"', '-', '.', '9', ' ', 'é'];
        for icon in Icon::ALL {
            let text = icon.file().1;
            for (at, _) in text.char_indices() {
                let _ = parse(&text[..at]);
                for with in alphabet {
                    let mut changed = String::with_capacity(text.len() + 1);
                    changed.push_str(&text[..at]);
                    changed.push(with);
                    let after = text[at..].chars().next().map_or(0, char::len_utf8);
                    changed.push_str(&text[at + after..]);
                    let _ = parse(&changed);
                }
            }
        }
    }

    /// Each file's SHA-256, pinned when it was copied from Lucide 1.91.0.
    const PINNED: [(&str, &str); 9] = [
        (
            "settings.svg",
            "0ae27fd0f81999229e3127ac96c5b32edfea448e291d509e76212b917551d66b",
        ),
        (
            "circle-question-mark.svg",
            "f7a980368d74bc78cbdae2a53819df8dcc05bfbbd6a7f015765855bcb132fffc",
        ),
        (
            "external-link.svg",
            "3891241b8c3bfc3a8a930078f26ffc5a7e9763da6d0162ace2050b28d4c1d1fe",
        ),
        (
            "arrow-left.svg",
            "c5f4b88076108eb1a0d95336e1aa7e7bb1419a3a92af96f6247d88cd3456f933",
        ),
        (
            "x.svg",
            "4a9cdab38fbb96162e7dace28e33f4ca0e49d8963a6162abc3d4691b7d675117",
        ),
        (
            "chevron-right.svg",
            "2758143d7b2434e4aa7307dfd34405c87909ff4052f21b5f3f40d45224b4f19b",
        ),
        (
            "chevron-down.svg",
            "66ea878e72ed3488bb3b464c39dfdccee8d1f78e560dccea40e5e12da0e87e87",
        ),
        (
            "globe.svg",
            "82c6b8fa0b8e8d775ec9becd86f74a4e50bff7bee4c81f7362de45348504f14d",
        ),
        (
            "LICENSE",
            "b495047bd93a9b06913511076f504daba17d5bbeb3e0650f3bb53a4220329c57",
        ),
    ];

    fn icons_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons")
    }

    fn read_text(name: &str) -> String {
        std::fs::read_to_string(icons_dir().join(name)).unwrap()
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// The `(file, SHA-256)` rows of `SOURCES.md`: table rows whose first
    /// cell is a name in backticks and whose last backticked value is 64
    /// hex digits. Read by lines, so LF and CRLF agree.
    fn recorded_hashes() -> Vec<(String, String)> {
        read_text("SOURCES.md")
            .lines()
            .filter_map(|line| {
                let mut quoted = line.strip_prefix("| `")?.split('`').step_by(2);
                let name = quoted.next()?;
                let hash = quoted.last()?;
                let is_hash = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
                is_hash.then(|| (name.to_owned(), hash.to_ascii_lowercase()))
            })
            .collect()
    }

    /// Where `stroke`'s round ends and joins lie: none on a closed stroke.
    fn dots(stroke: &Stroke) -> Vec<Pos2> {
        if stroke.closed {
            return Vec::new();
        }
        let mut at = vec![stroke.points[0], stroke.points[stroke.points.len() - 1]];
        at.extend(stroke.joins.iter().map(|join| stroke.points[*join]));
        at
    }

    fn same_points(a: &[Pos2], b: &[Pos2]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| near(*a, *b, 1e-4))
    }

    /// Checks `list` against `outline` drawn at `centre` in a square of
    /// `side`: per stroke its line, then a circle at each end and join.
    fn check_drawing(list: &[Shape], outline: &Outline, centre: Pos2, side: f32, colour: Color32) {
        let place = |p: &Pos2| centre - egui::vec2(side, side) / 2.0 + p.to_vec2() * side / 24.0;
        let mut shapes = list.iter();
        for stroke in &outline.strokes {
            let Some(Shape::Path(line)) = shapes.next() else {
                panic!("no line")
            };
            let placed: Vec<Pos2> = stroke.points.iter().map(place).collect();
            assert!(same_points(&line.points, &placed));
            assert_eq!(line.closed, stroke.closed);
            assert_eq!(line.fill, Color32::TRANSPARENT);
            assert_eq!(line.stroke.width, side / 12.0);
            assert_eq!(line.stroke.color, egui::epaint::ColorMode::Solid(colour));
            for dot in dots(stroke) {
                let Some(Shape::Circle(circle)) = shapes.next() else {
                    panic!("no circle")
                };
                assert!(near(circle.center, place(&dot), 1e-4));
                assert_eq!(circle.radius, side / 24.0);
                assert_eq!(circle.fill, colour);
                assert_eq!(circle.stroke.width, 0.0);
            }
        }
        assert!(shapes.next().is_none(), "a shape too many");
        let square = egui::Rect::from_center_size(centre, egui::vec2(side, side));
        let room = square.expand(side / 24.0 + 1e-3);
        for shape in list {
            assert!(
                room.contains_rect(shape.visual_bounding_rect()),
                "{shape:?}"
            );
        }
    }

    /// The points that place `shape`: a line's points or a circle's centre.
    fn placing_points(shape: &Shape) -> Vec<Pos2> {
        match shape {
            Shape::Path(line) => line.points.clone(),
            Shape::Circle(circle) => vec![circle.center],
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_shapes_are_strokes_of_a_twelfth_with_circles_at_ends_and_joins() {
        let colour = Color32::from_rgb(40, 90, 160);
        let centre = pos2(100.0, 50.0);
        let moved = egui::vec2(7.0, 3.0);
        for icon in Icon::ALL {
            let outline = outline_of(icon);
            for side in [18.0, 24.0] {
                let list = shapes(icon, centre, side, colour);
                check_drawing(&list, &outline, centre, side, colour);
                let elsewhere = shapes(icon, centre + moved, side, colour);
                assert_eq!(elsewhere.len(), list.len());
                for (there, here) in elsewhere.iter().zip(&list) {
                    let mut here = here.clone();
                    here.translate(moved);
                    assert!(same_points(&placing_points(there), &placing_points(&here)));
                }
            }
        }
    }

    #[test]
    fn a_turned_icon_is_its_shapes_reflected_through_the_centre() {
        let colour = Color32::from_rgb(40, 90, 160);
        let centre = pos2(100.0, 50.0);
        let reflect = |at: &Pos2| pos2(2.0 * centre.x - at.x, 2.0 * centre.y - at.y);
        for icon in Icon::ALL {
            for side in [18.0, 24.0] {
                let list = shapes(icon, centre, side, colour);
                check_drawing(&list, &outline_of(icon), centre, side, colour);
                let turned = shapes_of(outline(icon), centre, side, colour, true);
                assert_eq!(turned.len(), list.len(), "{icon:?}");
                for (turned, plain) in turned.iter().zip(&list) {
                    match (turned, plain) {
                        (Shape::Path(turned), Shape::Path(plain)) => {
                            let reflected: Vec<Pos2> = plain.points.iter().map(reflect).collect();
                            assert!(same_points(&turned.points, &reflected), "{icon:?}");
                            assert_eq!(turned.closed, plain.closed);
                            assert_eq!(turned.stroke, plain.stroke);
                        }
                        (Shape::Circle(turned), Shape::Circle(plain)) => {
                            assert!(near(turned.center, reflect(&plain.center), 1e-4));
                            assert_eq!(turned.radius, plain.radius);
                            assert_eq!(turned.fill, plain.fill);
                        }
                        other => panic!("{icon:?}: {other:?}"),
                    }
                }
            }
        }
        // The chevron's three points, turned, point up.
        let turned = shapes_of(
            outline(Icon::ChevronDown),
            pos2(12.0, 12.0),
            24.0,
            colour,
            true,
        );
        let Some(Shape::Path(line)) = turned.first() else {
            panic!("no line")
        };
        let up = [pos2(18.0, 15.0), pos2(12.0, 9.0), pos2(6.0, 15.0)];
        assert!(same_points(&line.points, &up), "{:?}", line.points);
    }

    #[test]
    fn an_icon_whose_file_does_not_parse_paints_nothing() {
        let colour = Color32::from_rgb(40, 90, 160);
        let refused = parse(&svg("<rect x=\"1\" y=\"1\" width=\"2\" height=\"2\" />"));
        assert_eq!(refused.as_ref().err(), Some(&ParseError::Element));
        let list = shapes_of(refused.as_ref().ok(), pos2(9.0, 9.0), 18.0, colour, false);
        assert!(list.is_empty());
    }

    #[test]
    fn every_icon_has_its_own_file() {
        let names: Vec<&str> = Icon::ALL.iter().map(|icon| icon.file().0).collect();
        for (index, icon) in Icon::ALL.iter().enumerate() {
            assert!(!Icon::ALL[..index].contains(icon), "{icon:?} twice");
            assert!(
                !names[..index].contains(&names[index]),
                "{} twice",
                names[index]
            );
        }
        assert_eq!(names.len(), 8);
    }

    #[test]
    fn the_svg_files_are_the_icons_files_and_embedded_as_they_are() {
        let mut on_disk: Vec<String> = std::fs::read_dir(icons_dir())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".svg"))
            .collect();
        on_disk.sort();
        let mut embedded: Vec<String> = Icon::ALL
            .iter()
            .map(|icon| icon.file().0.to_owned())
            .collect();
        embedded.sort();
        assert_eq!(on_disk, embedded);
        for icon in Icon::ALL {
            let (name, text) = icon.file();
            let bytes = std::fs::read(icons_dir().join(name)).unwrap();
            assert_eq!(text.as_bytes(), bytes, "{name}");
        }
    }

    #[test]
    fn every_file_has_its_pinned_hash_and_the_one_in_sources() {
        let recorded = recorded_hashes();
        assert_eq!(recorded.len(), PINNED.len(), "{recorded:?}");
        for (name, pinned) in PINNED {
            let bytes = std::fs::read(icons_dir().join(name)).unwrap();
            assert_eq!(sha256_hex(&bytes), pinned, "{name}");
            let row = recorded.iter().find(|(file, _)| file == name);
            assert_eq!(row.map(|(_, hash)| hash.as_str()), Some(pinned), "{name}");
        }
    }

    #[test]
    fn the_licence_carries_both_notices() {
        let licence = read_text("LICENSE");
        let lines: Vec<&str> = licence.lines().collect();
        assert!(lines.contains(&"ISC License"));
        assert!(lines.contains(&"The MIT License (MIT) (for the icons listed above)"));
    }

    #[test]
    fn the_sources_name_the_tag_and_its_commit() {
        let sources = read_text("SOURCES.md");
        assert!(sources.lines().any(|line| line.contains("`1.91.0`")));
        assert!(
            sources
                .lines()
                .any(|line| line.contains("bc3f40176b3c9a1a1a926652a1c4de414d8d6356"))
        );
    }
}
