// SPDX-License-Identifier: GPL-3.0-or-later
//! MEASUREMENT ONLY (branch `measure/matte-temporal`, never merged): the
//! matte edge's step 1 (`matte-edge-product-plan.md`, draft 2): the
//! candidates A (main's chain), C (the 1-2-1 blur of the probabilities
//! before the smoothstep) and J (Jitsi's reach) measured on every step of
//! one model, as `edge-step1/NOTE.md` defines the measures.
//!
//! With `GARIM_MEASURE_STEP1_KIND` set (`landscape` or `multiclass`), the
//! measuring thread keeps every step of that model (its sequence, capture
//! time and raw probabilities) and does nothing else during the run; the
//! measures are computed after it, one `s` line per step. With
//! `GARIM_MEASURE_STEP1_BACKGROUND` and `GARIM_MEASURE_STEP1_PAIR_DIR`, every
//! kept step is also composited over the background by A and by C at half
//! size (640x360) and written through the guarded export writer (sends 2i
//! and 2i + 1); with `GARIM_MEASURE_STEP1_GAPS_DIR`, the three steps with
//! the most one-texel gaps closed by C (at least 30 steps apart) are
//! composited by A and by C at full size. Numbers and fixed words only are
//! printed; nothing else is written.

use garim_app::pipeline::matte_measure::{blur_121_in_place, matte_alpha_of};
use garim_vision::SegmenterKind;

use crate::{edge, export};

const WIDTH: usize = 1280;
const HEIGHT: usize = 720;

/// What the environment asked.
pub(crate) struct Asked {
    pub(crate) kind: SegmenterKind,
    pub(crate) background: Option<String>,
    pub(crate) pair_dir: Option<String>,
    pub(crate) gaps_dir: Option<String>,
}

pub(crate) fn asked() -> Option<Asked> {
    let read = |name| std::env::var(name).ok();
    let kind = match read("GARIM_MEASURE_STEP1_KIND")?.as_str() {
        "landscape" => SegmenterKind::Landscape,
        "multiclass" => SegmenterKind::Multiclass,
        _ => return None,
    };
    Some(Asked {
        kind,
        background: read("GARIM_MEASURE_STEP1_BACKGROUND"),
        pair_dir: read("GARIM_MEASURE_STEP1_PAIR_DIR"),
        gaps_dir: read("GARIM_MEASURE_STEP1_GAPS_DIR"),
    })
}

/// One kept step.
pub(crate) struct Kept {
    pub(crate) sequence: u64,
    pub(crate) time_us: u64,
    pub(crate) p: Vec<f32>,
}

/// The three candidates of one step: A's, C's and J's matte-size alpha,
/// and J's frame-size plane (its table applies after the scale).
struct Candidates {
    mattes: [Vec<u8>; 3],
    j_plane: Vec<u8>,
}

/// The product's `blur_probabilities`, its text copied verbatim from
/// `crates/garim-app/src/pipeline/matte.rs` at 5a407e54 (pull request
/// #834), only made `pub(super)`: the reference the measuring blur is
/// checked against, value by value, by `to_bits()` (2026-12-18).
mod product_copy {
    use garim_vision::{SEGMENT_WIDTH, SegmenterKind};

    pub(super) fn blur_probabilities(probabilities: &mut [f32], width: usize, height: usize) {
        const {
            assert!(SegmenterKind::Landscape.width() <= SEGMENT_WIDTH);
            assert!(SegmenterKind::Multiclass.width() <= SEGMENT_WIDTH);
        }
        debug_assert!(width > 0 && height > 0 && width <= SEGMENT_WIDTH);
        debug_assert_eq!(probabilities.len(), width * height);
        if width == 0
            || height == 0
            || width > SEGMENT_WIDTH
            || probabilities.len() != width * height
        {
            return;
        }
        for p in probabilities.iter_mut() {
            *p = if p.is_nan() { 0.0 } else { p.clamp(0.0, 1.0) };
        }
        for row in probabilities.chunks_exact_mut(width) {
            let mut left = row[0];
            for x in 0..width {
                let centre = row[x];
                let right = row[(x + 1).min(width - 1)];
                row[x] = (left + 2.0 * centre + right) * 0.25;
                left = centre;
            }
        }
        let (mut above, mut centre) = ([0.0_f32; SEGMENT_WIDTH], [0.0_f32; SEGMENT_WIDTH]);
        above[..width].copy_from_slice(&probabilities[..width]);
        for y in 0..height {
            centre[..width].copy_from_slice(&probabilities[y * width..(y + 1) * width]);
            let below_y = (y + 1).min(height - 1);
            for x in 0..width {
                let below = if below_y == y {
                    centre[x]
                } else {
                    probabilities[below_y * width + x]
                };
                probabilities[y * width + x] = (above[x] + 2.0 * centre[x] + below) * 0.25;
            }
            above[..width].copy_from_slice(&centre[..width]);
        }
    }
}

/// How many real planes were checked against the product's blur.
static COMPARED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The real plane written for the bench (`GARIM_MEASURE_STEP1_PLANE_OUT`,
/// scratch only): the 60th checked, well into the run.
const PLANE_OUT_AT: usize = 60;

/// Panics unless `blurred` (the measuring blur of `p`) equals the product's
/// blur of `p` in every value's bits; counts the plane on standard error.
fn same_as_the_product(p: &[f32], blurred: &[f32], (w, h): (usize, usize)) {
    let mut product = p.to_vec();
    product_copy::blur_probabilities(&mut product, w, h);
    assert_eq!(product.len(), blurred.len());
    assert!(
        product
            .iter()
            .zip(blurred)
            .all(|(a, b)| a.to_bits() == b.to_bits()),
        "the measuring blur differs from the product's"
    );
    let n = COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    eprintln!("step1 bits equal to the product's blur: plane {n} ({w}x{h})");
    if n == PLANE_OUT_AT
        && let Ok(path) = std::env::var("GARIM_MEASURE_STEP1_PLANE_OUT")
    {
        let bytes: Vec<u8> = p.iter().flat_map(|v| v.to_le_bytes()).collect();
        if std::fs::write(path, bytes).is_err() {
            eprintln!("step1 plane not written");
        }
    }
}

fn candidates(p: &[f32], kind: SegmenterKind) -> Option<Candidates> {
    let size = (kind.width(), kind.height());
    let n = size.0 * size.1;
    let p = p.get(..n)?;
    let mut a = vec![0; n];
    matte_alpha_of(p, &mut a, kind);
    let mut blurred = p.to_vec();
    blur_121_in_place(&mut blurred, size.0, size.1);
    same_as_the_product(p, &blurred, size);
    let mut c = vec![0; n];
    matte_alpha_of(&blurred, &mut c, kind);
    let table = edge::table();
    let p8: Vec<f32> = p.iter().map(|&v| f32::from(edge::to_u8(v))).collect();
    let j8: Vec<u8> = edge::binomial(&p8, size, edge::jitsi_steps(size))
        .iter()
        .map(|&v| v.round().clamp(0.0, 255.0) as u8)
        .collect();
    let j_matte: Vec<u8> = j8.iter().map(|&v| table[usize::from(v)]).collect();
    let j_plane: Vec<u8> = edge::scaled(&j8, size)?
        .iter()
        .map(|&v| table[usize::from(v)])
        .collect();
    Some(Candidates {
        mattes: [a, c, j_matte],
        j_plane,
    })
}

/// Linear interpolation of where `level` lies between positions `i` and
/// `i + 1` of a line whose values are `lo` and `hi`.
fn between(i: usize, lo: u8, hi: u8, level: f32) -> f32 {
    let (lo, hi) = (f32::from(lo), f32::from(hi));
    if hi == lo {
        i as f32
    } else {
        i as f32 + (level - lo) / (hi - lo)
    }
}

/// One line of a plane (a row, or a column read with `stride`).
struct Line<'a> {
    plane: &'a [u8],
    start: usize,
    stride: usize,
    len: usize,
}

impl Line<'_> {
    fn at(&self, i: usize) -> u8 {
        self.plane[self.start + i * self.stride]
    }
}

/// The ramp widths along `line`: for each crossing of 128, the distance
/// between where the ramp passes 25.5 and 229.5, walking at most 64 px on
/// each side, or `None` where a walk does not reach its level.
fn ramps_along(
    line: &Line<'_>,
    mut gradient_share: impl FnMut(usize) -> Option<f32>,
    out: &mut Vec<f32>,
) {
    for x in 0..line.len.saturating_sub(1) {
        let (a, b) = (line.at(x), line.at(x + 1));
        let rising = a < 128 && b >= 128;
        let falling = a >= 128 && b < 128;
        if !rising && !falling {
            continue;
        }
        let Some(share) = gradient_share(x) else {
            continue;
        };
        // Walk towards the low side and the high side.
        let (low_dir, high_dir): (isize, isize) = if rising { (-1, 1) } else { (1, -1) };
        let low = walk(line, x, low_dir, |v| v <= 25, 25.5);
        let high = walk(line, x, high_dir, |v| v >= 230, 229.5);
        if let (Some(low), Some(high)) = (low, high) {
            out.push((high - low).abs() * share);
        }
    }
}

/// From the crossing between `x` and `x + 1`, walks in `dir` until `reached`
/// holds; returns the interpolated position of `level` there.
fn walk(
    line: &Line<'_>,
    x: usize,
    dir: isize,
    reached: impl Fn(u8) -> bool,
    level: f32,
) -> Option<f32> {
    let mut i = if dir < 0 { x as isize } else { x as isize + 1 };
    for _ in 0..64 {
        if i < 0 || i as usize >= line.len {
            return None;
        }
        let v = line.at(i as usize);
        if reached(v) {
            // The neighbour back towards the crossing.
            let j = i - dir;
            if j < 0 || j as usize >= line.len {
                return Some(i as f32);
            }
            let (lo_i, hi_i) = if i < j { (i, j) } else { (j, i) };
            let (lo_v, hi_v) = (line.at(lo_i as usize), line.at(hi_i as usize));
            return Some(between(lo_i as usize, lo_v, hi_v, level));
        }
        i += dir;
    }
    None
}

/// The gradient of `plane` at (x, y) by central differences, clamped.
fn gradient(plane: &[u8], x: usize, y: usize) -> (f32, f32) {
    let at = |x: usize, y: usize| f32::from(plane[y * WIDTH + x]);
    let (x0, x1) = (x.saturating_sub(1), (x + 1).min(WIDTH - 1));
    let (y0, y1) = (y.saturating_sub(1), (y + 1).min(HEIGHT - 1));
    (at(x1, y) - at(x0, y), at(x, y1) - at(x, y0))
}

/// The ramp widths of a frame plane, along rows and columns, each kept where
/// the edge's normal is within about 45 degrees of the line.
fn ramp_widths(plane: &[u8]) -> Vec<f32> {
    let mut widths = Vec::new();
    for y in 0..HEIGHT {
        let line = Line {
            plane,
            start: y * WIDTH,
            stride: 1,
            len: WIDTH,
        };
        ramps_along(
            &line,
            |x| {
                let (gx, gy) = gradient(plane, x, y);
                let g = gx.hypot(gy);
                (g > 0.0 && gx.abs() / g >= 0.7).then_some(gx.abs() / g)
            },
            &mut widths,
        );
    }
    for x in 0..WIDTH {
        let line = Line {
            plane,
            start: x,
            stride: WIDTH,
            len: HEIGHT,
        };
        ramps_along(
            &line,
            |y| {
                let (gx, gy) = gradient(plane, x, y);
                let g = gx.hypot(gy);
                (g > 0.0 && gy.abs() / g >= 0.7).then_some(gy.abs() / g)
            },
            &mut widths,
        );
    }
    widths
}

/// The crossings of `level` along one line: subpixel positions and whether
/// they rise.
fn crossings(line: &Line<'_>, level: u8) -> Vec<(f32, bool)> {
    let mut out = Vec::new();
    for x in 0..line.len.saturating_sub(1) {
        let (a, b) = (line.at(x), line.at(x + 1));
        if a < level && b >= level {
            out.push((between(x, a, b, f32::from(level)), true));
        } else if a >= level && b < level {
            out.push((between(x, b, a, f32::from(level)), false));
        }
    }
    out
}

/// The sum and count of absolute second differences of the contour of
/// `level`, chains linked line to line within 2 px and the same direction,
/// over `lines` consecutive lines made by `line_of`.
fn bending_over<'a>(lines: usize, line_of: impl Fn(usize) -> Line<'a>, level: u8) -> (f64, u64) {
    let (mut sum, mut count) = (0.0, 0);
    // Each crossing of the previous line: position, direction, and the
    // position of the crossing it continued, if any.
    let mut previous: Vec<(f32, bool, Option<f32>)> = Vec::new();
    for i in 0..lines {
        let mut current = Vec::new();
        for (x, rising) in crossings(&line_of(i), level) {
            let link = previous
                .iter()
                .filter(|p| p.1 == rising && (p.0 - x).abs() <= 2.0)
                .min_by(|a, b| (a.0 - x).abs().total_cmp(&(b.0 - x).abs()));
            let before = link.map(|p| p.0);
            if let (Some(p), Some(two_back)) = (link, link.and_then(|p| p.2)) {
                sum += f64::from((x - 2.0 * p.0 + two_back).abs());
                count += 1;
            }
            current.push((x, rising, before));
        }
        previous = current;
    }
    (sum, count)
}

/// The mean absolute second difference of the contour of `level` on a frame
/// plane, along rows and columns together; `None` with no triple.
pub(crate) fn bending(plane: &[u8], level: u8) -> Option<f64> {
    let rows = bending_over(
        HEIGHT,
        |y| Line {
            plane,
            start: y * WIDTH,
            stride: 1,
            len: WIDTH,
        },
        level,
    );
    let columns = bending_over(
        WIDTH,
        |x| Line {
            plane,
            start: x,
            stride: WIDTH,
            len: HEIGHT,
        },
        level,
    );
    let count = rows.1 + columns.1;
    (count > 0).then(|| (rows.0 + columns.0) / count as f64)
}

/// Halo, ring, cut and the hair band's mean alpha of a frame plane against
/// p at the nearest matte texel.
fn frame_counts(plane: &[u8], p: &[f32], (w, h): (usize, usize)) -> (u64, u64, u64, f64) {
    let (mut halo, mut ring, mut cut, mut hair_sum, mut hair_n) = (0, 0, 0, 0.0, 0u64);
    for y in 0..HEIGHT {
        let my = ((y * h + HEIGHT / 2) / HEIGHT).min(h - 1);
        for x in 0..WIDTH {
            let mx = ((x * w + WIDTH / 2) / WIDTH).min(w - 1);
            let (a, v) = (plane[y * WIDTH + x], p[my * w + mx]);
            if v < 0.10 {
                halo += u64::from(a >= 128);
                ring += u64::from(a >= 26);
            } else if v > 0.90 {
                cut += u64::from(a < 128);
            }
            if (0.10..=0.35).contains(&v) {
                hair_sum += f64::from(a) / 255.0;
                hair_n += 1;
            }
        }
    }
    let hair = if hair_n > 0 {
        hair_sum / hair_n as f64
    } else {
        f64::NAN
    };
    (halo, ring, cut, hair)
}

/// One- and two-texel gaps along rows and columns of the matte: for each
/// width, [closed, tinted, all] gap texels under `alpha`.
pub(crate) fn gaps(p: &[f32], alpha: &[u8], (w, h): (usize, usize)) -> [[u64; 3]; 2] {
    let mut counts = [[0u64; 3]; 2];
    let mut count = |index: usize, width: usize| {
        let a = alpha[index];
        let c = &mut counts[width - 1];
        c[0] += u64::from(a >= 128);
        c[1] += u64::from((1..=127).contains(&a));
        c[2] += 1;
    };
    let lines = [(h, w, w, 1), (w, h, 1, w)];
    for (lines_n, len, line_step, along) in lines {
        for l in 0..lines_n {
            let at = |i: usize| l * line_step + i * along;
            for i in 1..len.saturating_sub(1) {
                let (prev, here, next) = (p[at(i - 1)], p[at(i)], p[at(i + 1)]);
                if here < 0.10 && prev > 0.90 && next > 0.90 {
                    count(at(i), 1);
                }
                if i + 2 < len && here < 0.10 && next < 0.10 && prev > 0.90 && p[at(i + 2)] > 0.90 {
                    count(at(i), 2);
                    count(at(i + 1), 2);
                }
            }
        }
    }
    counts
}

/// Matte texels whose p moved by less than 0.05 and whose alpha crossed
/// 128 between two steps.
fn crossings_at_rest(p: &[f32], prev_p: &[f32], alpha: &[u8], prev_alpha: &[u8]) -> u64 {
    (0..p.len())
        .filter(|&i| {
            (p[i] - prev_p[i]).abs() < 0.05 && ((alpha[i] >= 128) != (prev_alpha[i] >= 128))
        })
        .count() as u64
}

fn median_and_p90(values: &mut [f32]) -> (f32, f32) {
    if values.is_empty() {
        return (f32::NAN, f32::NAN);
    }
    values.sort_by(f32::total_cmp);
    let at = |q: f32| values[((values.len() - 1) as f32 * q).round() as usize];
    (at(0.5), at(0.9))
}

/// One `s` line per kept step, after a header naming the columns.
pub(crate) fn lines(kept: &[Kept], kind: SegmenterKind) -> String {
    let size = (kind.width(), kind.height());
    let n = size.0 * size.1;
    let mut text = String::from(
        "# step1 s columns: seq time_us class(still|moving|-), then for A, C and J each: \
         ramp_median ramp_p90 ramp_n bend25 bend50 bend75 halo ring cut hair_band \
         gap1_closed gap1_tinted gap1_all gap2_closed gap2_tinted gap2_all crossings_at_rest\n",
    );
    let mut previous: Option<(&[f32], [Vec<u8>; 3])> = None;
    for step in kept {
        let Some(cands) = candidates(&step.p, kind) else {
            text.push_str(&format!(
                "# step1: step {} has no candidates\n",
                step.sequence
            ));
            continue;
        };
        let p = &step.p[..n];
        let class = match &previous {
            None => "-",
            Some((prev_p, _)) => {
                let crossed = (0..n)
                    .filter(|&i| (p[i] >= 0.5) != (prev_p[i] >= 0.5))
                    .count();
                if crossed as f64 >= 0.001 * n as f64 {
                    "moving"
                } else {
                    "still"
                }
            }
        };
        text.push_str(&format!("s\t{}\t{}\t{class}", step.sequence, step.time_us));
        for (k, matte) in cands.mattes.iter().enumerate() {
            let plane = if k == 2 {
                cands.j_plane.clone()
            } else {
                edge::scaled(matte, size).unwrap_or_else(|| vec![0; WIDTH * HEIGHT])
            };
            let mut widths = ramp_widths(&plane);
            let (median, p90) = median_and_p90(&mut widths);
            let bends: Vec<String> = [64u8, 128, 191]
                .iter()
                .map(|&t| bending(&plane, t).map_or("-".to_owned(), |b| format!("{b:.4}")))
                .collect();
            let (halo, ring, cut, hair) = frame_counts(&plane, p, size);
            let g = gaps(p, matte, size);
            let rest = previous.as_ref().map_or("-".to_owned(), |(prev_p, prev)| {
                crossings_at_rest(p, prev_p, matte, &prev[k]).to_string()
            });
            text.push_str(&format!(
                "\t{median:.3}\t{p90:.3}\t{}\t{}\t{}\t{}\t{halo}\t{ring}\t{cut}\t{hair:.4}\t{}\t{}\t{}\t{}\t{}\t{}\t{rest}",
                widths.len(),
                bends[0],
                bends[1],
                bends[2],
                g[0][0],
                g[0][1],
                g[0][2],
                g[1][0],
                g[1][1],
                g[1][2],
            ));
        }
        text.push('\n');
        previous = Some((p, cands.mattes));
    }
    text
}

/// A frame of 1280x720 BGRA halved to 640x360 by 2x2 means.
fn halved(frame: &[u8]) -> Vec<u8> {
    let mut out = vec![0; WIDTH * HEIGHT];
    for y in 0..HEIGHT / 2 {
        for x in 0..WIDTH / 2 {
            for c in 0..4 {
                let at = |dx: usize, dy: usize| {
                    u32::from(frame[((2 * y + dy) * WIDTH + 2 * x + dx) * 4 + c])
                };
                let sum = at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1);
                out[(y * (WIDTH / 2) + x) * 4 + c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    out
}

/// Writes `frames` (send number, bytes) through the guarded export writer
/// into `dir`, which must be new and empty; returns how many were written.
fn write_all(
    dir: &str,
    max: u64,
    frames: impl Iterator<Item = (u64, Vec<u8>)>,
) -> Result<u64, String> {
    let git_dir_set = std::env::var_os("GIT_DIR").is_some();
    let git_work_tree_set = std::env::var_os("GIT_WORK_TREE").is_some();
    let dir = export::checked_dir(dir, git_dir_set, git_work_tree_set)
        .map_err(|refusal| format!("dir: {}", refusal.words()))?;
    let (exporter, writer) =
        export::start(dir, max).map_err(|e| format!("writer: {}", e.kind()))?;
    for (n, bytes) in frames {
        let mut tries = 0;
        loop {
            match exporter.offer(n, bytes.clone()) {
                export::Offered::Queued => break,
                export::Offered::Full if tries < 5000 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                other => return Err(format!("send {n} not queued ({other:?})")),
            }
        }
    }
    drop(exporter);
    Ok(writer.finish().written)
}

/// The frame of `sequence` composited over `background` by A's and C's
/// frame-size alpha: (A's, C's).
fn composites(
    step: &Kept,
    kind: SegmenterKind,
    frame: &[u8],
    background: &[u8],
) -> Option<(Vec<u8>, Vec<u8>)> {
    let size = (kind.width(), kind.height());
    let cands = candidates(&step.p, kind)?;
    let mut out = [vec![0; WIDTH * HEIGHT * 4], vec![0; WIDTH * HEIGHT * 4]];
    for (k, o) in out.iter_mut().enumerate() {
        let plane = edge::scaled(&cands.mattes[k], size)?;
        garim_render::blend_by_alpha(frame, background, &plane, o)?;
    }
    let [a, c] = out;
    Some((a, c))
}

/// The pair: every kept step composited by A and by C at half size, sends
/// 2i (A) and 2i + 1 (C); `pair` lines give i, the sequence and the capture
/// time for the timeline.
pub(crate) fn pair(
    kept: &[Kept],
    kind: SegmenterKind,
    dir: &str,
    frame_of: impl Fn(u64) -> Option<Vec<u8>>,
    background: &[u8],
) -> String {
    let mut text = String::new();
    let mut frames = Vec::new();
    for (i, step) in (0u64..).zip(kept) {
        let Some(frame) = frame_of(step.sequence) else {
            text.push_str(&format!(
                "# step1 pair: no frame for sequence {}\n",
                step.sequence
            ));
            continue;
        };
        if let Some((a, c)) = composites(step, kind, &frame, background) {
            frames.push((2 * i, halved(&a)));
            frames.push((2 * i + 1, halved(&c)));
            text.push_str(&format!("pair\t{i}\t{}\t{}\n", step.sequence, step.time_us));
        }
    }
    let max = 2 * kept.len() as u64;
    match write_all(dir, max, frames.into_iter()) {
        Ok(written) => text.push_str(&format!("# step1 pair: written {written}\n")),
        Err(why) => text.push_str(&format!("# step1 pair: {why}\n")),
    }
    text
}

/// The gap stills: up to three steps with the most one-texel gap texels
/// that A leaves open and C closes, at least 30 steps apart, composited at
/// full size by A (send 2k) and C (2k + 1); `gapstill` lines give k, the
/// sequence, the count and the frame position of the first such texel.
pub(crate) fn gap_stills(
    kept: &[Kept],
    kind: SegmenterKind,
    dir: &str,
    frame_of: impl Fn(u64) -> Option<Vec<u8>>,
    background: &[u8],
) -> String {
    let size = (kind.width(), kind.height());
    let n = size.0 * size.1;
    // Per step: the count of texels open under A and closed under C, and
    // the first such texel.
    let mut found: Vec<(usize, u64, usize)> = Vec::new();
    for (i, step) in kept.iter().enumerate() {
        let Some(cands) = candidates(&step.p, kind) else {
            continue;
        };
        let p = &step.p[..n];
        let (w, h) = size;
        let mut closing = (0u64, usize::MAX);
        let mut note = |t: usize| {
            if cands.mattes[0][t] < 128 && cands.mattes[1][t] >= 128 {
                closing.0 += 1;
                closing.1 = closing.1.min(t);
            }
        };
        for y in 0..h {
            for x in 1..w - 1 {
                let t = y * w + x;
                if p[t] < 0.10 && p[t - 1] > 0.90 && p[t + 1] > 0.90 {
                    note(t);
                }
            }
        }
        for x in 0..w {
            for y in 1..h - 1 {
                let t = y * w + x;
                if p[t] < 0.10 && p[t - w] > 0.90 && p[t + w] > 0.90 {
                    note(t);
                }
            }
        }
        if closing.0 > 0 {
            found.push((i, closing.0, closing.1));
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.1));
    let mut chosen: Vec<(usize, u64, usize)> = Vec::new();
    for f in found {
        if chosen.len() < 3 && chosen.iter().all(|c| c.0.abs_diff(f.0) >= 30) {
            chosen.push(f);
        }
    }
    let mut text = format!(
        "# step1 gaps: steps with a one-texel gap closed by C: {}\n",
        chosen.len()
    );
    let mut frames = Vec::new();
    for (k, &(i, count, texel)) in (0u64..).zip(&chosen) {
        let step = &kept[i];
        let (w, h) = size;
        let (mx, my) = (texel % w, texel / w);
        let fx = (mx * WIDTH + WIDTH / 2) / w;
        let fy = (my * HEIGHT + HEIGHT / 2) / h;
        text.push_str(&format!(
            "gapstill\t{k}\t{}\t{count}\t{fx}\t{fy}\n",
            step.sequence
        ));
        if let Some(frame) = frame_of(step.sequence)
            && let Some((a, c)) = composites(step, kind, &frame, background)
        {
            frames.push((2 * k, a));
            frames.push((2 * k + 1, c));
        }
    }
    if !frames.is_empty() {
        match write_all(dir, 6, frames.into_iter()) {
            Ok(written) => text.push_str(&format!("# step1 gaps: written {written}\n")),
            Err(why) => text.push_str(&format!("# step1 gaps: {why}\n")),
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 256;
    const H: usize = 144;

    /// C's matte-size alpha of a landscape plane.
    fn c_alpha(p: &[f32]) -> Vec<u8> {
        let mut blurred = p.to_vec();
        blur_121_in_place(&mut blurred, W, H);
        let mut alpha = vec![0; W * H];
        matte_alpha_of(&blurred, &mut alpha, SegmenterKind::Landscape);
        alpha
    }

    fn plane(value_at: impl Fn(usize, usize) -> f32) -> Vec<f32> {
        (0..W * H).map(|i| value_at(i % W, i / W)).collect()
    }

    /// The plan's hand values: a straight edge 0, 0, 1, 1 gives 0, 81, 255,
    /// 255; a one-texel gap closes (255); a two-texel gap is tinted (81,
    /// 81); an isolated 1 gives 81 with a ring of 3 and corners 0.
    #[test]
    fn c_on_the_synthetic_planes_gives_the_plans_hand_values() {
        let edge = c_alpha(&plane(|x, _| if x >= 128 { 1.0 } else { 0.0 }));
        let row = &edge[72 * W + 126..72 * W + 130];
        println!("straight edge, columns 126..130: {row:?}");
        assert_eq!(row, [0, 81, 255, 255]);
        let one = c_alpha(&plane(|x, _| if x == 128 { 0.0 } else { 1.0 }));
        println!(
            "one-texel gap, columns 127..130: {:?}",
            &one[72 * W + 127..72 * W + 130]
        );
        assert_eq!(one[72 * W + 128], 255);
        let two = c_alpha(&plane(|x, _| if x == 128 || x == 129 { 0.0 } else { 1.0 }));
        println!(
            "two-texel gap, columns 127..131: {:?}",
            &two[72 * W + 127..72 * W + 131]
        );
        assert_eq!(&two[72 * W + 128..72 * W + 130], [81, 81]);
        let isolated = c_alpha(&plane(|x, y| if (x, y) == (128, 72) { 1.0 } else { 0.0 }));
        let around: Vec<[u8; 3]> = (71..=73)
            .map(|y| {
                [
                    isolated[y * W + 127],
                    isolated[y * W + 128],
                    isolated[y * W + 129],
                ]
            })
            .collect();
        println!("isolated 1, rows 71..=73, columns 127..=129: {around:?}");
        assert_eq!(around, [[0, 3, 0], [3, 81, 3], [0, 3, 0]]);
    }

    /// The bending measure's validation: a stepped disc against a smooth
    /// one at matte size, scaled by the product's scale. Printed; the
    /// measure is kept only if the stepped disc's value at 0.5 is at least
    /// twice the smooth one's. It is not (2026-12-18: stepped 0.297,
    /// smooth 0.475 at 0.5), so the measure is DROPPED (`NOTE.md`); this
    /// test records that verdict.
    #[test]
    fn bending_does_not_tell_a_stepped_disc_from_a_smooth_one() {
        let r =
            |x: usize, y: usize| ((x as f32 - 128.0).powi(2) + (y as f32 - 72.0).powi(2)).sqrt();
        let stepped = plane(|x, y| if r(x, y) <= 40.0 { 1.0 } else { 0.0 });
        let smooth = plane(|x, y| (0.5 - (r(x, y) - 40.0) / 3.0).clamp(0.0, 1.0));
        let frame = |p: &[f32]| {
            let mut alpha = vec![0; W * H];
            matte_alpha_of(p, &mut alpha, SegmenterKind::Landscape);
            edge::scaled(&alpha, (W, H)).unwrap()
        };
        let (s, m) = (frame(&stepped), frame(&smooth));
        for level in [64u8, 128, 191] {
            println!(
                "level {level}: stepped {:?}, smooth {:?}",
                bending(&s, level),
                bending(&m, level)
            );
        }
        let (bs, bm) = (bending(&s, 128).unwrap(), bending(&m, 128).unwrap());
        assert!(bs < 2.0 * bm, "stepped {bs} against smooth {bm}");
    }

    /// The gap count on a plane with one one-texel and one two-texel gap
    /// along a row. Each gap texel is also a one-texel gap along its column
    /// (the rows above and below are 1), and a texel counts once per line
    /// (`NOTE.md`): four one-texel gap texels, two two-texel ones.
    #[test]
    fn gaps_are_counted_by_width() {
        let p = plane(|x, y| {
            if y == 72 && (x == 50 || x == 100 || x == 101) {
                0.0
            } else {
                1.0
            }
        });
        let alpha = vec![0u8; W * H];
        let g = gaps(&p, &alpha, (W, H));
        assert_eq!(g[0], [0, 0, 4]);
        assert_eq!(g[1], [0, 0, 2]);
    }

    /// The measuring blur equals the product's (main's, through
    /// `blur_for_measure`) in every
    /// value's bits, at both sizes, on the hand patterns (a single one, a
    /// column and a row edge, the gaps, a constant), on planes with NaN,
    /// both infinities, 2.0 and -1.0 scattered over a ramp, and on
    /// pseudo-random values in [0, 1).
    #[test]
    fn the_measuring_blur_equals_the_products_bit_for_bit() {
        let mut seed = 0x2545_f491_u32;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 2.0, -1.0];
        let mut planes = 0;
        for kind in [SegmenterKind::Landscape, SegmenterKind::Multiclass] {
            let (w, h) = (kind.width(), kind.height());
            let at = |f: &dyn Fn(usize, usize) -> f32| -> Vec<f32> {
                (0..w * h).map(|i| f(i % w, i / w)).collect()
            };
            let mut set: Vec<Vec<f32>> = vec![
                at(&|x, y| f32::from(u8::from((x, y) == (100, 50)))),
                at(&|x, y| f32::from(u8::from((x, y) == (0, 0)))),
                at(&|x, y| f32::from(u8::from((x, y) == (w - 1, h - 1)))),
                at(&|x, _| f32::from(u8::from(x >= 128))),
                at(&|_, y| f32::from(u8::from(y >= 72))),
                at(&|x, _| f32::from(u8::from(x != 100))),
                at(&|x, _| f32::from(u8::from(x != 100 && x != 101))),
                at(&|_, _| 0.3),
                at(&|x, y| {
                    if (x * 7 + y * 13) % 97 == 0 {
                        odd[(x + y) % odd.len()]
                    } else {
                        (x % 9) as f32 / 8.0
                    }
                }),
            ];
            set.push((0..w * h).map(|_| random()).collect());
            for p in set {
                let mut measuring = p.clone();
                blur_121_in_place(&mut measuring, w, h);
                // Main's own `blur_probabilities`, through the wrapper, not
                // the copy: the run that lets the copy go (matte-bounds).
                let mut product = p.clone();
                garim_app::pipeline::matte_measure::blur_for_measure(&mut product, w, h);
                assert!(
                    measuring
                        .iter()
                        .zip(&product)
                        .all(|(a, b)| a.to_bits() == b.to_bits()),
                    "{kind:?}, plane {planes}"
                );
                planes += 1;
            }
        }
        println!("bits equal on {planes} planes");
        assert_eq!(planes, 20);
    }

    /// A constant plane comes back bit for bit, and a NaN reads as 0.
    #[test]
    fn the_blur_keeps_a_constant_plane_and_reads_a_nan_as_zero() {
        let mut constant = vec![0.3f32; W * H];
        blur_121_in_place(&mut constant, W, H);
        assert!(constant.iter().all(|&v| v == 0.3));
        let mut with_nan = vec![1.0f32; W * H];
        with_nan[72 * W + 128] = f32::NAN;
        let mut with_zero = vec![1.0f32; W * H];
        with_zero[72 * W + 128] = 0.0;
        blur_121_in_place(&mut with_nan, W, H);
        blur_121_in_place(&mut with_zero, W, H);
        assert_eq!(with_nan, with_zero);
    }
}
