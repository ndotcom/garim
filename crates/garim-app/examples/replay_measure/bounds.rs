// SPDX-License-Identifier: GPL-3.0-or-later
//! MEASUREMENT ONLY (a measuring branch, never merged): the matte's
//! smoothstep bounds measured at the model's resolution
//! (`matte-bounds-design.md`, piece (b)).
//!
//! After the replay, from the raw probabilities `step1` kept, every kept step
//! is measured under 88 candidates: the 80 pairs of the grid (low 0.10 to
//! 0.50, high 0.50 to 0.90, by 0.05, low < high) and (0.28, 0.65), each with
//! the product's blur, and seven pairs without it ([`UNBLURRED`]). Each
//! candidate's alpha is the product's own: `blur_for_measure` on a copy of
//! p (once per step: the blur does not depend on the bounds), then
//! `alpha_for_measure` at the pair. The measures are at the matte's size, in
//! texels, against p cleaned as the product cleans it (NaN 0, clamped to
//! [0, 1]); the `s` lines of 12-18 count frame pixels against uncleaned p,
//! so their halo, ring, cut and band are not comparable in size with these.
//!
//! Narrow structures are the white top-hat of a reference mask: the mask
//! less its opening by a k x k square (k = 3, 5, 7), the idea taken from
//! scikit-image's `white_tophat` and OpenCV's `MORPH_TOPHAT` ("the image
//! minus its opening") and written here; texels beyond the plane are
//! background for the erosion. A narrow texel is attached when it lies in
//! the reference's largest 8-connected component (the first met in row
//! order on a tie), else detached.
//!
//! Lines, after the `s` lines: `fi seq index` per kept step (the clip frame
//! its corner tag gave, `-` when none was read: the capture sequence skips
//! frames the hand-off dropped, so it is not the clip frame); `n seq index
//! low high` and the `s` lines' 17 columns, per step and named pair with the
//! blur, each followed by its `nm seq index low high crossings_moving` (the
//! crossed texels the `n` line's `crossings_at_rest` leaves out); `g` lines, the sums per candidate and class over the run (they
//! carry no sequence: they sum steps); the midpoint check's lines. Numbers
//! and fixed words only.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use garim_app::pipeline::matte_measure::{alpha_for_measure, blur_for_measure, clamped};
use garim_core::{CaptureGeneration, CaptureTime, Frame, FrameMut, FrameSize, PixelFormat};
use garim_vision::SegmenterKind;

use crate::edge;
use crate::step1::{self, Backdrop, Kept};

/// The frame plane's length the named pairs' groups are measured at.
const FRAME_LEN: usize = 1280 * 720;
/// The element sizes of the top-hat.
const KS: [usize; 3] = [3, 5, 7];
/// The named pairs, in hundredths, each with the blur: measured at frame
/// resolution (`n` and `nm` lines) and drawn by the stills, in this order:
/// today's, the reference (0.28, 0.65), then the candidates at midpoint
/// 0.40 (the firm and the softer) and 0.425.
const NAMED: [(u16, u16); 5] = [(10, 50), (28, 65), (30, 50), (25, 55), (30, 55)];
/// The grid's candidates without the blur, in hundredths: a list of their
/// own, so the `g` lines and the count of candidates do not follow `NAMED`.
const UNBLURRED: [(u16, u16); 7] = [
    (10, 50),
    (25, 75),
    (35, 65),
    (40, 60),
    (50, 90),
    (28, 65),
    (50, 75),
];
/// Today's pair, the `n` group the self-check compares with C.
const TODAY: (u16, u16) = (10, 50);
/// A texel whose read value lies this close to a pair's midpoint may draw
/// 127 under one pair and 128 under another of that midpoint (f32 rounding
/// of t at 0.5); counted per candidate (`at_mid`).
const AT_MID: f32 = 1e-6;
const CLASSES: [&str; 3] = ["all", "still", "moving"];

/// One candidate: bounds in hundredths, so they are made from integers.
#[derive(Clone, Copy, Debug)]
struct Candidate {
    low: u16,
    high: u16,
    blur: bool,
}

impl Candidate {
    fn bounds(self) -> (f32, f32) {
        (f32::from(self.low) / 100.0, f32::from(self.high) / 100.0)
    }

    /// On the 0.05 grid with the blur.
    fn on_grid(self) -> bool {
        self.blur && self.low.is_multiple_of(5) && self.high.is_multiple_of(5)
    }
}

/// The 88 candidates: the grid with the blur, (0.28, 0.65) with it, then
/// [`UNBLURRED`] without it.
fn grid() -> Vec<Candidate> {
    let mut all = Vec::new();
    for low in (10..=50).step_by(5) {
        for high in (50..=90).step_by(5) {
            if low < high {
                all.push(Candidate {
                    low,
                    high,
                    blur: true,
                });
            }
        }
    }
    all.push(Candidate {
        low: 28,
        high: 65,
        blur: true,
    });
    all.extend(UNBLURRED.iter().map(|&(low, high)| Candidate {
        low,
        high,
        blur: false,
    }));
    all
}

/// Per reference (b, c, b') and element size: the narrow texels and whether
/// each is attached.
type Narrows = [[Vec<(usize, bool)>; 3]; 3];

/// One candidate's counts on one step, or their sums over steps.
#[derive(Clone, Debug, Default, PartialEq)]
struct Counts {
    halo128: u64,
    ring26: u64,
    cut128: u64,
    band_sum: f64,
    band_n: u64,
    drawn: u64,
    model_half: u64,
    /// Per reference and k: attached, detached, attached kept, detached kept.
    kept: [[[u64; 4]; 3]; 3],
    gaps: [[u64; 3]; 2],
    at_mid: u64,
}

impl Counts {
    fn add(&mut self, other: &Counts) {
        self.halo128 += other.halo128;
        self.ring26 += other.ring26;
        self.cut128 += other.cut128;
        self.band_sum += other.band_sum;
        self.band_n += other.band_n;
        self.drawn += other.drawn;
        self.model_half += other.model_half;
        for (mine, theirs) in self
            .kept
            .iter_mut()
            .flatten()
            .zip(other.kept.iter().flatten())
        {
            for (m, t) in mine.iter_mut().zip(theirs) {
                *m += t;
            }
        }
        for (m, t) in self
            .gaps
            .iter_mut()
            .flatten()
            .zip(other.gaps.iter().flatten())
        {
            *m += t;
        }
        self.at_mid += other.at_mid;
    }

    /// The counts at alpha >= 128, which depend on the midpoint alone up to
    /// the texels at it: drawn, halo, cut and every kept count.
    fn at_128(&self) -> Vec<u64> {
        let mut values = vec![self.drawn, self.halo128, self.cut128];
        for k in self.kept.iter().flatten() {
            values.extend([k[2], k[3]]);
        }
        values
    }
}

/// One pass of a k-wide segment along rows (`across`) or columns: an
/// erosion when `erode` (every texel of the window set, and the window
/// inside the plane), else a dilation (any texel of the window, clipped).
fn pass(src: &[bool], (w, h): (usize, usize), r: usize, across: bool, erode: bool) -> Vec<bool> {
    let mut out = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let (pos, len) = if across { (x, w) } else { (y, h) };
            let at = |i: usize| {
                if across {
                    src[y * w + i]
                } else {
                    src[i * w + x]
                }
            };
            out[y * w + x] = if erode {
                pos >= r && pos + r < len && (pos - r..=pos + r).all(at)
            } else {
                (pos.saturating_sub(r)..=(pos + r).min(len - 1)).any(at)
            };
        }
    }
    out
}

/// The opening of `mask` by a k x k square, by separable passes.
fn opened(mask: &[bool], size: (usize, usize), k: usize) -> Vec<bool> {
    let r = k / 2;
    let eroded = pass(&pass(mask, size, r, true, true), size, r, false, true);
    pass(&pass(&eroded, size, r, true, false), size, r, false, false)
}

/// The largest 8-connected component of `mask` (the first met in row order
/// on a tie); all false for an empty mask.
fn largest_component(mask: &[bool], (w, h): (usize, usize)) -> Vec<bool> {
    let mut label = vec![0u32; w * h];
    let (mut best, mut best_n, mut next) = (0u32, 0usize, 0u32);
    let mut stack = Vec::new();
    for (start, &set) in mask.iter().enumerate() {
        if !set || label[start] != 0 {
            continue;
        }
        next += 1;
        label[start] = next;
        stack.push(start);
        let mut count = 0;
        while let Some(t) = stack.pop() {
            count += 1;
            let (x, y) = (t % w, t / w);
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let u = ny * w + nx;
                    if mask[u] && label[u] == 0 {
                        label[u] = next;
                        stack.push(u);
                    }
                }
            }
        }
        if count > best_n {
            (best, best_n) = (next, count);
        }
    }
    label.iter().map(|&l| best != 0 && l == best).collect()
}

/// The top-hat's narrow texels of `mask` at k = 3, 5, 7, each with whether
/// it is attached.
fn narrow_texels(mask: &[bool], size: (usize, usize)) -> [Vec<(usize, bool)>; 3] {
    let largest = largest_component(mask, size);
    KS.map(|k| {
        let open = opened(mask, size, k);
        (0..mask.len())
            .filter(|&t| mask[t] && !open[t])
            .map(|t| (t, largest[t]))
            .collect()
    })
}

/// p as the product cleans it before its blur (NaN 0, clamped to [0, 1]):
/// what every measure of this module reads as p.
fn cleaned(p: &[f32]) -> Vec<f32> {
    p.iter().map(|&v| clamped(v)).collect()
}

/// The three references of a step, which no candidate changes: (b) what
/// today's chain draws (the blur, then (0.10, 0.50), alpha >= 128), (c)
/// p >= 0.5, (b') p >= 0.10; `clean` is p cleaned, `blurred` the product's
/// blur of it.
fn references(clean: &[f32], blurred: &[f32], size: (usize, usize)) -> Narrows {
    let mut alpha = vec![0; clean.len()];
    alpha_for_measure(blurred, &mut alpha, (0.10, 0.50));
    let today: Vec<bool> = alpha.iter().map(|&a| a >= 128).collect();
    let half: Vec<bool> = clean.iter().map(|&v| v >= 0.5).collect();
    let low: Vec<bool> = clean.iter().map(|&v| v >= 0.10).collect();
    [
        narrow_texels(&today, size),
        narrow_texels(&half, size),
        narrow_texels(&low, size),
    ]
}

/// One candidate's counts on one step: its alpha is the product's
/// smoothstep of `read` (the blurred p, or the cleaned p for no blur) at
/// `bounds`, written into `alpha`; the classes are of `clean`, the 12-18
/// comparisons (`p < 0.10`, `p > 0.90`, the band `0.10..=0.35`).
fn candidate_counts(
    clean: &[f32],
    read: &[f32],
    bounds: (f32, f32),
    size: (usize, usize),
    narrows: &Narrows,
    alpha: &mut [u8],
) -> Counts {
    alpha_for_measure(read, alpha, bounds);
    let mid = (bounds.0 + bounds.1) / 2.0;
    let mut c = Counts::default();
    for ((&v, &a), &s) in clean.iter().zip(alpha.iter()).zip(read) {
        let drawn = a >= 128;
        if v < 0.10 {
            c.halo128 += u64::from(drawn);
            c.ring26 += u64::from(a >= 26);
        } else if v > 0.90 {
            c.cut128 += u64::from(!drawn);
        }
        if (0.10..=0.35).contains(&v) {
            c.band_sum += f64::from(a) / 255.0;
            c.band_n += 1;
        }
        c.drawn += u64::from(drawn);
        c.model_half += u64::from(v >= 0.5);
        c.at_mid += u64::from((s - mid).abs() < AT_MID);
    }
    for (per_k, counts) in narrows.iter().flatten().zip(c.kept.iter_mut().flatten()) {
        for &(t, attached) in per_k {
            let slot = if attached { 0 } else { 1 };
            counts[slot] += 1;
            counts[slot + 2] += u64::from(alpha[t] >= 128);
        }
    }
    c.gaps = step1::gaps(clean, alpha, size);
    c
}

/// The first sequence at which the `n` groups of today's pair differ from
/// the `s` lines' C groups, or where one list runs on past the other.
pub(crate) fn first_mismatch(c: &[(u64, String)], today: &[(u64, String)]) -> Option<u64> {
    if let Some((group, _)) = c.iter().zip(today).find(|(a, b)| a != b) {
        return Some(group.0);
    }
    let longer = if c.len() > today.len() { c } else { today };
    longer.get(c.len().min(today.len())).map(|group| group.0)
}

/// The lines of the bounds and the `n` groups of today's pair.
pub(crate) struct Bounds {
    pub(crate) text: String,
    pub(crate) today: Vec<(u64, String)>,
}

/// One candidate's sums over the steps of one class, and their number.
#[derive(Clone, Debug, Default)]
struct Total {
    steps: u64,
    counts: Counts,
}

/// The `f`, `n` and `g` lines of `kept`, with their headers; `index_of`
/// gives a sequence's clip frame (`u32::MAX` or `None`: not read).
pub(crate) fn bounds_lines(
    kept: &[Kept],
    kind: SegmenterKind,
    index_of: impl Fn(u64) -> Option<u32>,
) -> Bounds {
    let size = (kind.width(), kind.height());
    let n = size.0 * size.1;
    let cands = grid();
    let named: Vec<usize> = NAMED
        .iter()
        .filter_map(|&pair| cands.iter().position(|c| c.blur && (c.low, c.high) == pair))
        .collect();
    let mut text = header(&cands);
    let mut today = Vec::with_capacity(kept.len());
    let mut totals = vec![<[Total; 3]>::default(); cands.len()];
    let mut alpha = vec![0u8; n];
    let mut without_index = 0u64;
    let mut previous: Option<(&[f32], Vec<Vec<u8>>)> = None;
    for step in kept {
        let Some(p) = step.p.get(..n) else {
            text.push_str(&format!(
                "# step1 bounds: step {} too short\n",
                step.sequence
            ));
            continue;
        };
        let index = index_of(step.sequence).filter(|&i| i != u32::MAX);
        let index = index.map_or_else(|| "-".to_owned(), |i| i.to_string());
        without_index += u64::from(index == "-");
        text.push_str(&format!("fi\t{}\t{index}\n", step.sequence));
        let class = step1::class_of(p, previous.as_ref().map(|(prev_p, _)| *prev_p));
        let clean = cleaned(p);
        let mut blurred = p.to_vec();
        blur_for_measure(&mut blurred, size.0, size.1);
        let narrows = references(&clean, &blurred, size);
        // The named pairs' alphas with the blur, in `NAMED`'s order.
        let mut alphas = vec![Vec::new(); named.len()];
        for (ci, cand) in cands.iter().enumerate() {
            let read = if cand.blur { &blurred } else { &clean };
            let counts = candidate_counts(&clean, read, cand.bounds(), size, &narrows, &mut alpha);
            // `all`, and the step's class unless it is the first (`-`).
            let slots = [Some(0), CLASSES.iter().position(|&c| c == class)];
            for slot in slots.into_iter().flatten() {
                let total = &mut totals[ci][slot];
                total.steps += 1;
                total.counts.add(&counts);
            }
            if let Some(k) = named.iter().position(|&x| x == ci) {
                alphas[k].clone_from(&alpha);
            }
        }
        for (k, (&ci, matte)) in named.iter().zip(&alphas).enumerate() {
            let cand = cands[ci];
            let plane = edge::scaled(matte, size).unwrap_or_else(|| vec![0; FRAME_LEN]);
            let before = previous
                .as_ref()
                .and_then(|(prev_p, prev)| Some((*prev_p, prev.get(k)?.as_slice())));
            let group = step1::group_columns(&plane, matte, p, size, before);
            let moving = before.map_or("-".to_owned(), |(prev_p, prev)| {
                step1::crossings_moving(p, prev_p, matte, prev).to_string()
            });
            let (low, high) = cand.bounds();
            text.push_str(&format!(
                "n\t{}\t{index}\t{low:.2}\t{high:.2}{group}\nnm\t{}\t{index}\t{low:.2}\t{high:.2}\t{moving}\n",
                step.sequence, step.sequence
            ));
            if (cand.low, cand.high) == TODAY {
                today.push((step.sequence, group));
            }
        }
        previous = Some((p, alphas));
    }
    text.push_str(&format!(
        "# step1 steps without a clip index: {without_index}\n"
    ));
    for (cand, per_class) in cands.iter().zip(&totals) {
        for (class, total) in CLASSES.iter().zip(per_class) {
            text.push_str(&g_line(*cand, class, total));
        }
    }
    text.push_str(&midpoint_lines(&cands, &totals));
    Bounds { text, today }
}

fn header(cands: &[Candidate]) -> String {
    let on_grid = cands.iter().filter(|c| c.on_grid()).count();
    let with_blur = cands.iter().filter(|c| c.blur).count();
    format!(
        "# step1 bounds: matte texels, p cleaned as the product cleans it (NaN 0, clamped to \
         [0, 1]); the s lines count frame pixels against uncleaned p (a NaN in no class): \
         their halo, ring, cut and band are not comparable in size with these\n\
         # step1 grid: pairs on the grid with the blur {on_grid}, with the blur in all \
         {with_blur}, named without the blur {}, candidates {}\n\
         # step1 references: b = main's chain today (the product's blur, then smoothstep \
         (0.10, 0.50)), alpha >= 128; c = cleaned p >= 0.5; bp = cleaned p >= 0.10\n\
         # step1 gap columns: the g lines' are of cleaned p, the s and n lines' of raw p: \
         they can differ at NaN texels\n\
         # step1 fi columns: seq index (the clip frame; - when its tag was not read)\n\
         # step1 n columns: seq index low high, then the s lines' 17 for that pair with the \
         blur: ramp_median ramp_p90 ramp_n bend25 bend50 bend75 halo ring cut hair_band \
         gap1_closed gap1_tinted gap1_all gap2_closed gap2_tinted gap2_all crossings_at_rest\n\
         # step1 nm columns: seq index low high crossings_moving\n\
         # step1 nm: the texels whose alpha crossed 128 since the step before and whose raw p \
         moved by 0.05 or more there (or is NaN): with the n line's crossings_at_rest, every \
         crossed texel once; - for the first step\n\
         # step1 g columns: low high blur class(all|still|moving) steps halo128 ring26 cut128 \
         band_sum band_n drawn model_half, then for references b c bp and k 3 5 7 each: att det \
         att_kept det_kept, then gap1_closed gap1_tinted gap1_all gap2_closed gap2_tinted \
         gap2_all at_mid\n",
        cands.len() - with_blur,
        cands.len()
    )
}

fn g_line(cand: Candidate, class: &str, total: &Total) -> String {
    let (low, high) = cand.bounds();
    let c = &total.counts;
    let mut line = format!(
        "g\t{low:.2}\t{high:.2}\t{}\t{class}\t{}\t{}\t{}\t{}\t{:.3}\t{}\t{}\t{}",
        u8::from(cand.blur),
        total.steps,
        c.halo128,
        c.ring26,
        c.cut128,
        c.band_sum,
        c.band_n,
        c.drawn,
        c.model_half
    );
    for value in c
        .kept
        .iter()
        .flatten()
        .flatten()
        .chain(c.gaps.iter().flatten())
    {
        line.push_str(&format!("\t{value}"));
    }
    line.push_str(&format!("\t{}\n", c.at_mid));
    line
}

/// The midpoint self-check: for every two candidates with the blur and one
/// midpoint (equal low + high in hundredths), per class, each count at
/// alpha >= 128 may differ by at most the larger `at_mid` of the two. One
/// summary line, and a line per count beyond it.
fn midpoint_lines(cands: &[Candidate], totals: &[[Total; 3]]) -> String {
    let (mut compared, mut beyond) = (0u64, String::new());
    for (i, a) in cands.iter().enumerate() {
        for (j, b) in cands.iter().enumerate().skip(i + 1) {
            if !(a.blur && b.blur) || a.low + a.high != b.low + b.high {
                continue;
            }
            for (class, (ta, tb)) in CLASSES.iter().zip(totals[i].iter().zip(&totals[j])) {
                compared += 1;
                let bound = ta.counts.at_mid.max(tb.counts.at_mid);
                let values = ta.counts.at_128().into_iter().zip(tb.counts.at_128());
                for (column, (va, vb)) in values.enumerate() {
                    if va.abs_diff(vb) > bound {
                        let ((la, ha), (lb, hb)) = (a.bounds(), b.bounds());
                        beyond.push_str(&format!(
                            "# step1 midpoint beyond: {la:.2} {ha:.2} against {lb:.2} {hb:.2} \
                             {class} count {column}: {va} {vb}, at_mid {bound}\n"
                        ));
                    }
                }
            }
        }
    }
    let lines = beyond.lines().count();
    format!(
        "# step1 midpoint check (count 0 drawn, 1 halo128, 2 cut128, then att_kept and \
         det_kept per reference and k): groups compared {compared}, counts beyond at_mid {lines}\n\
         {beyond}"
    )
}

/// More chosen steps than this write nothing: the stills are moments to
/// look at, five frames of 3.7 MB each.
const MOST_STILLS_STEPS: usize = 60;

const STILLS_NOTE: &str = "# note: the stills compose over the clip's own frame, where the \
    product composes over the frame it has drawn (the face covered): colours under the ramp \
    at a face can differ slightly from the product's\n";

/// Which clip frames the stills take.
#[derive(Debug, PartialEq)]
enum Spec {
    /// Every kept step whose clip frame is a multiple of n.
    Every(u32),
    List(BTreeSet<u32>),
}

/// `every:<n>` (n >= 1) or a comma-separated list of clip frame indices
/// (empty: none); otherwise the words naming the first bad part.
fn spec(text: &str) -> Result<Spec, String> {
    let bad = |part: &str| format!("not a clip frame index nor every:<n> with n >= 1: {part}");
    if let Some(n) = text.strip_prefix("every:") {
        return match n.parse::<u32>() {
            Ok(n) if n >= 1 => Ok(Spec::Every(n)),
            _ => Err(bad(text)),
        };
    }
    if text.is_empty() {
        return Ok(Spec::List(BTreeSet::new()));
    }
    text.split(',')
        .map(|part| part.parse::<u32>().map_err(|_| bad(part)))
        .collect::<Result<_, _>>()
        .map(Spec::List)
}

/// The chosen steps as (clip frame, place in `indices`), in clip-frame
/// order, and the listed clip frames no step has. A step without a clip
/// index (`None` or `u32::MAX`) is never chosen. Of two steps with one clip
/// index the first in kept order is taken: this picks the STEP (its p);
/// the frame drawn is that clip frame's own file, re-read by its index.
fn chosen(spec: &Spec, indices: &[Option<u32>]) -> (Vec<(u32, usize)>, Vec<u32>) {
    let mut first = BTreeMap::new();
    for (place, index) in indices.iter().enumerate() {
        if let Some(index) = index.filter(|&i| i != u32::MAX) {
            first.entry(index).or_insert(place);
        }
    }
    match spec {
        Spec::Every(n) => (
            first.into_iter().filter(|(i, _)| i % n == 0).collect(),
            Vec::new(),
        ),
        Spec::List(listed) => {
            let (found, missing): (Vec<u32>, Vec<u32>) =
                listed.iter().partition(|i| first.contains_key(i));
            (found.into_iter().map(|i| (i, first[&i])).collect(), missing)
        }
    }
}

/// The render crate's strong blur of a 1280x720 BGRA frame, the backdrop
/// the product draws for its blur.
fn strong_blurred(frame: &[u8]) -> Option<Vec<u8>> {
    let size = FrameSize::new(1280, 720).ok()?;
    let input = Frame::new(
        PixelFormat::Bgra8,
        size,
        CaptureGeneration::next(),
        0,
        CaptureTime::from_duration(std::time::Duration::ZERO),
        (frame, 1280 * 4),
    )
    .ok()?;
    let mut out = vec![0; frame.len()];
    let mut view = FrameMut::new(PixelFormat::Bgra8, size, (&mut out, 1280 * 4)).ok()?;
    garim_render::strong_blur(&input, &mut view)?;
    Some(out)
}

/// One step's composites, one per pair of [`NAMED`] in its order, each made
/// only when it is taken: main's chain for the pair (the product's blur of
/// raw `p`, once for the step; the pair's smoothstep; the product's scale to
/// 1280x720) and the product's blend of `frame` over the backdrop, which
/// with `blur` is made once for the step. `None` when `p` is short or the
/// blur fails; an item is `None` when its scale or blend fails.
fn composites<'a>(
    p: &[f32],
    kind: SegmenterKind,
    frame: Vec<u8>,
    backdrop: &'a Backdrop,
) -> Option<impl Iterator<Item = Option<Vec<u8>>> + use<'a>> {
    let size = (kind.width(), kind.height());
    let mut blurred = p.get(..size.0 * size.1)?.to_vec();
    blur_for_measure(&mut blurred, size.0, size.1);
    let back: Cow<'a, [u8]> = match backdrop {
        Backdrop::Picture(picture) => Cow::Borrowed(picture),
        Backdrop::Blur => Cow::Owned(strong_blurred(&frame)?),
    };
    Some(NAMED.iter().map(move |&(low, high)| {
        let mut alpha = vec![0; blurred.len()];
        let bounds = Candidate {
            low,
            high,
            blur: true,
        }
        .bounds();
        alpha_for_measure(&blurred, &mut alpha, bounds);
        let plane = edge::scaled(&alpha, size)?;
        let mut out = vec![0; frame.len()];
        garim_render::blend_by_alpha(&frame, &back, &plane, &mut out)?;
        Some(out)
    }))
}

/// The stills, asked by `(dir, spec)` (`GARIM_MEASURE_BOUNDS_STILLS_DIR`
/// and `GARIM_MEASURE_BOUNDS_STILLS`; empty text unless both are given):
/// for each chosen step j, in clip-frame order, and each pair k of
/// [`NAMED`], the step's frame (`frame_at` its clip index) composed by that
/// pair's matte over `backdrop`, written only through the guarded writer
/// (`step1::write_all`) as send 5 j + k, `<n:06>.bgra`, one at a time. The
/// lines name each still offered once the writer has returned.
pub(crate) fn stills(
    kept: &[Kept],
    kind: SegmenterKind,
    (dir, spec_text): (Option<&str>, Option<&str>),
    backdrop: &Backdrop,
    index_of: impl Fn(u64) -> Option<u32>,
    frame_at: impl Fn(u32) -> Option<Vec<u8>>,
) -> String {
    let (Some(dir), Some(spec_text)) = (dir, spec_text) else {
        return String::new();
    };
    let word = match backdrop {
        Backdrop::Blur => "blur",
        Backdrop::Picture(_) => "picture",
    };
    let mut text = format!("# step1 stills backdrop: {word}\n{STILLS_NOTE}");
    let spec = match spec(spec_text) {
        Ok(spec) => spec,
        Err(why) => return text + &format!("# step1 stills: {why}\n"),
    };
    let indices: Vec<Option<u32>> = kept.iter().map(|s| index_of(s.sequence)).collect();
    let (chosen, missing) = chosen(&spec, &indices);
    for index in missing {
        text.push_str(&format!(
            "# step1 stills: no kept step for clip frame {index}\n"
        ));
    }
    if chosen.len() > MOST_STILLS_STEPS {
        return text
            + &format!(
                "# step1 stills: {} steps chosen, more than {MOST_STILLS_STEPS}: none written\n",
                chosen.len()
            );
    }
    if chosen.is_empty() {
        return text + "# step1 stills: 0 steps chosen\n";
    }
    let pairs = NAMED.len() as u64;
    let (offered, unmade) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let frames = (0u64..).zip(&chosen).flat_map(|(j, &(index, place))| {
        let made =
            frame_at(index).and_then(|frame| composites(&kept[place].p, kind, frame, backdrop));
        let (offered, unmade) = (&offered, &unmade);
        if made.is_none() {
            unmade.borrow_mut().push(index);
        }
        made.into_iter()
            .flatten()
            .zip(0u64..)
            .filter_map(move |(still, k)| {
                let n = pairs * j + k;
                let Some(still) = still else {
                    unmade.borrow_mut().push(index);
                    return None;
                };
                offered.borrow_mut().push((index, k, n));
                Some((n, still))
            })
    });
    let max = pairs * chosen.len() as u64;
    let result = step1::write_all(dir, max, frames);
    for index in unmade.into_inner() {
        text.push_str(&format!(
            "# step1 stills: no frame or no still for clip frame {index}\n"
        ));
    }
    match result {
        Ok(written) => {
            for (index, k, n) in offered.into_inner() {
                let (low, high) = NAMED[k as usize];
                let (low, high) = (f32::from(low) / 100.0, f32::from(high) / 100.0);
                text.push_str(&format!(
                    "# step1 still: clip frame {index} pair {low:.2} {high:.2} file {n:06}.bgra\n"
                ));
            }
            text.push_str(&format!("# step1 stills: written {written} of {max}\n"));
        }
        Err(why) => text.push_str(&format!(
            "# step1 stills: {why}\n# step1 stills: the write failed; the files are not to be used\n"
        )),
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::tests::Scratch;

    const S: (usize, usize) = (40, 40);

    fn mask((w, h): (usize, usize), inside: impl Fn(usize, usize) -> bool) -> Vec<bool> {
        (0..w * h).map(|i| inside(i % w, i / w)).collect()
    }

    /// A filled 20x20 square, columns and rows 10..30 of the 40x40 plane.
    fn square(x: usize, y: usize) -> bool {
        (10..30).contains(&x) && (10..30).contains(&y)
    }

    fn lengths(narrow: &[Vec<(usize, bool)>; 3]) -> [usize; 3] {
        [narrow[0].len(), narrow[1].len(), narrow[2].len()]
    }

    /// Every k x k square fits inside it: nothing is narrow.
    #[test]
    fn a_filled_square_has_no_narrow_texel() {
        let narrow = narrow_texels(&mask(S, square), S);
        assert_eq!(lengths(&narrow), [0, 0, 0]);
    }

    /// The texel (30, 20) beside the square's right side: no element that
    /// covers it fits, at any size; the square's texels all stay.
    #[test]
    fn a_one_texel_bump_is_the_one_narrow_texel_at_every_size() {
        let narrow = narrow_texels(&mask(S, |x, y| square(x, y) || (x, y) == (30, 20)), S);
        for texels in &narrow {
            assert_eq!(texels, &vec![(20 * 40 + 30, true)]);
        }
    }

    /// An arm two texels high and six long (rows 19 and 20, columns
    /// 30..36): no 3x3 fits in two rows, so its 12 texels are narrow at
    /// every size, and none of the square's.
    #[test]
    fn an_arm_two_wide_is_narrow_at_every_size_and_the_square_is_not() {
        let arm = |x: usize, y: usize| (30..36).contains(&x) && (19..21).contains(&y);
        let narrow = narrow_texels(&mask(S, |x, y| square(x, y) || arm(x, y)), S);
        for texels in &narrow {
            assert_eq!(texels.len(), 12);
            assert!(texels.iter().all(|&(t, _)| arm(t % 40, t / 40)));
        }
    }

    /// An arm four high (rows 18..22) holds a 3x3 everywhere, a 5x5
    /// nowhere: its 24 texels are narrow at 5 and 7 only.
    #[test]
    fn an_arm_four_wide_is_narrow_from_five_on() {
        let arm = |x: usize, y: usize| (30..36).contains(&x) && (18..22).contains(&y);
        let narrow = narrow_texels(&mask(S, |x, y| square(x, y) || arm(x, y)), S);
        assert_eq!(lengths(&narrow), [0, 24, 24]);
        assert!(narrow[1].iter().all(|&(t, _)| arm(t % 40, t / 40)));
    }

    /// Row 20, columns 5..35: thirty texels, all narrow.
    #[test]
    fn a_one_texel_line_is_all_narrow() {
        let line = mask(S, |x, y| y == 20 && (5..35).contains(&x));
        assert_eq!(lengths(&narrow_texels(&line, S)), [30, 30, 30]);
    }

    /// |x - y| <= 1 on a 20x20 plane: 20 + 2 x 19 = 58 texels; a 3x3
    /// placed on it has corners at |x - y| = 2, so none fits.
    #[test]
    fn a_diagonal_band_three_wide_is_all_narrow_at_three() {
        let size = (20, 20);
        let band = mask(size, |x, y| x.abs_diff(y) <= 1);
        assert_eq!(narrow_texels(&band, size)[0].len(), 58);
    }

    /// Columns 0..4, rows 10..20, at the plane's left border: a 3x3 fits;
    /// a 5x5 would fit only by reaching beyond the plane, which counts as
    /// background, so all 40 texels are narrow at 5 and 7.
    #[test]
    fn beyond_the_plane_is_background_for_the_erosion() {
        let strip = mask(S, |x, y| x < 4 && (10..20).contains(&y));
        assert_eq!(lengths(&narrow_texels(&strip, S)), [0, 40, 40]);
    }

    /// The square with a bump, and a 2x2 island at columns and rows 35..37
    /// apart from it: the bump is attached (in the largest component), the
    /// island's four texels are detached; all five are narrow at 3.
    #[test]
    fn an_island_is_detached_and_a_bump_attached() {
        let island = |x: usize, y: usize| (35..37).contains(&x) && (35..37).contains(&y);
        let m = mask(S, |x, y| square(x, y) || (x, y) == (30, 20) || island(x, y));
        let three = &narrow_texels(&m, S)[0];
        let attached = three.iter().filter(|t| t.1).count();
        assert_eq!((attached, three.len() - attached), (1, 4));
        assert!(
            three
                .iter()
                .filter(|t| !t.1)
                .all(|&(t, _)| island(t % 40, t / 40))
        );
    }

    /// The texel (30, 30) touches the square (rows and columns 10..30) only
    /// at the corner (29, 29): no 3x3 holding it fits, so it is narrow; by
    /// 8-connectivity it is in the square's component, so it is attached
    /// (by 4-connectivity it would be an island of its own, detached).
    #[test]
    fn a_texel_touching_at_a_corner_is_attached() {
        let m = mask(S, |x, y| square(x, y) || (x, y) == (30, 30));
        assert_eq!(narrow_texels(&m, S)[0], vec![(30 * 40 + 30, true)]);
    }

    #[test]
    fn an_empty_reference_has_no_narrow_texel() {
        assert_eq!(
            lengths(&narrow_texels(&mask(S, |_, _| false), S)),
            [0, 0, 0]
        );
    }

    const LW: usize = 256;
    const LH: usize = 144;

    /// The landscape plane with p = 1 at columns 128 and on, else 0, plus
    /// `line` on row 72, columns 20..=60, when given.
    fn plane_with(line: Option<f32>) -> Vec<f32> {
        (0..LW * LH)
            .map(|i| {
                let (x, y) = (i % LW, i / LW);
                match line {
                    Some(v) if y == 72 && (20..=60).contains(&x) => v,
                    _ => f32::from(u8::from(x >= 128)),
                }
            })
            .collect()
    }

    fn blurred(p: &[f32]) -> Vec<f32> {
        let mut b = p.to_vec();
        blur_for_measure(&mut b, LW, LH);
        b
    }

    fn counts_at(p: &[f32], read: &[f32], bounds: (f32, f32), narrows: &Narrows) -> Counts {
        let mut alpha = vec![0; LW * LH];
        candidate_counts(p, read, bounds, (LW, LH), narrows, &mut alpha)
    }

    /// The blur of the 0/1 edge is 0, 0.25, 0.75, 1 across columns 126 to
    /// 129 (the rows are equal, so the pass down keeps them). At (0.10,
    /// 0.50), m = 0.30: the 0.75 and 1 columns are drawn (128 columns); the
    /// 0.25 column has alpha 81 (t = 0.375) and raw p 0, so it is ring, not
    /// halo. At (0.25, 0.75), m = 0.50: the same columns drawn, the 0.25
    /// column 0. At (0.70, 0.90), m = 0.80: the 0.75 column has alpha 40
    /// (t = 0.25) and raw p 1: one column of cut, 127 drawn. Without the
    /// blur at (0.10, 0.50): the 128 raw-1 columns, no halo, no cut.
    #[test]
    fn the_grid_measures_on_a_step_edge_are_the_hand_values() {
        let p = plane_with(None);
        let b = blurred(&p);
        let none = Narrows::default();
        let at = |read: &[f32], bounds| {
            let c = counts_at(&p, read, bounds, &none);
            (
                c.drawn,
                c.halo128,
                c.cut128,
                c.ring26,
                c.model_half,
                c.band_n,
            )
        };
        let column = 144;
        let half = 128 * column;
        assert_eq!(at(&b, (0.10, 0.50)), (half, 0, 0, column, half, 0));
        assert_eq!(at(&b, (0.25, 0.75)), (half, 0, 0, 0, half, 0));
        assert_eq!(at(&b, (0.70, 0.90)), (127 * column, 0, column, 0, half, 0));
        assert_eq!(at(&p, (0.10, 0.50)), (half, 0, 0, 0, half, 0));
    }

    /// The references in their order b, c, bp, told apart on the raw-1 half
    /// plane (columns 128 on: it touches three borders and opens back
    /// whole, and it is every reference's largest component) with, far from
    /// it and from each other, one texel of p = 0.6 at (50, 50) and a bar of
    /// p = 0.3 at row 100, columns 50..=52. Blurred, the texel is
    /// 0.6 x 4 / 16 = 0.15 and the bar's middle (0.3 + 0.6 + 0.3) / 4 x
    /// 2 / 4 = 0.15: both below 0.30, so neither is drawn by today's chain
    /// (alpha 11 at 0.15): b has no narrow texel. c (p >= 0.5) holds the
    /// texel: 1 detached. bp (p >= 0.10) holds the texel and the bar's 3: 4
    /// detached. None attached. Detached at k = 3: [0, 1, 4].
    #[test]
    fn the_references_are_today_then_half_then_a_tenth() {
        let p: Vec<f32> = (0..LW * LH)
            .map(|i| match (i % LW, i / LW) {
                (50, 50) => 0.6,
                (50..=52, 100) => 0.3,
                (x, _) => f32::from(u8::from(x >= 128)),
            })
            .collect();
        let narrows = references(&cleaned(&p), &blurred(&p), (LW, LH));
        let at_three = |r: usize| {
            let attached = narrows[r][0].iter().filter(|t| t.1).count();
            (attached, narrows[r][0].len() - attached)
        };
        assert_eq!(
            [at_three(0), at_three(1), at_three(2)],
            [(0, 0), (0, 1), (0, 4)]
        );
    }

    /// `model_half` counts cleaned raw p >= 0.5, not the plane the
    /// smoothstep reads: with the line of p = 1 on row 72 (41 texels,
    /// columns 20..=60), raw p gives the half plane's 128 x 144 = 18432 and
    /// the line's 41: 18473. The blurred plane would give 18432 (column 127
    /// is 0.25, column 128 0.75) and the line's 39 inner texels at exactly
    /// 0.5 (its ends are 0.375, the rows beside it 0.25): 18471.
    #[test]
    fn the_model_half_reads_raw_p_not_the_blurred() {
        let p = plane_with(Some(1.0));
        let c = counts_at(&p, &blurred(&p), (0.10, 0.50), &Narrows::default());
        assert_eq!(c.model_half, 18_473);
    }

    /// A NaN at (128, 72), the first column of the raw-1 half plane. Cleaned
    /// it is 0, so it is p < 0.10. The product's blur reads it as 0 as well:
    /// across, row 72 at column 128 is (0 + 0 + 1) / 4 = 0.25 and rows 71
    /// and 73 are (0 + 2 + 1) / 4 = 0.75; down, (0.75 + 0.5 + 0.75) / 4 =
    /// 0.5 exactly, so (0.10, 0.50) draws it (255): one texel of halo, and
    /// none other (column 127 is 0.25 or less, not drawn; the drawn columns
    /// have raw p 1). Uncleaned, the NaN is in no class: no halo.
    /// (Column 127, next to the half plane, is 0 already: a NaN there blurs
    /// to 0.25 like the rest of its column, is not drawn, and would show
    /// nothing.)
    #[test]
    fn the_measures_read_p_cleaned_so_a_nan_is_background() {
        let mut p = plane_with(None);
        p[72 * LW + 128] = f32::NAN;
        let b = blurred(&p);
        let none = Narrows::default();
        assert_eq!(counts_at(&cleaned(&p), &b, (0.10, 0.50), &none).halo128, 1);
        assert_eq!(counts_at(&p, &b, (0.10, 0.50), &none).halo128, 0, "premise");
    }

    /// A line of p = 0.9 blurs to 0.45 along row 72 (0.225 above and below,
    /// 0.3375 at its ends) and the edge to 0.25 and 0.75: no texel near
    /// m = 0.40. (0.10, 0.70) and (0.35, 0.45) share that midpoint: the
    /// measures at alpha >= 128 are equal, no texel is at the midpoint, and
    /// the faint ring differs (the premise that the two are not one).
    #[test]
    fn pairs_with_one_midpoint_draw_the_same_away_from_it() {
        let p = plane_with(Some(0.9));
        let b = blurred(&p);
        let narrows = references(&p, &b, (LW, LH));
        let wide = counts_at(&p, &b, (0.10, 0.70), &narrows);
        let tight = counts_at(&p, &b, (0.35, 0.45), &narrows);
        assert_eq!(wide.at_128(), tight.at_128());
        assert_eq!((wide.at_mid, tight.at_mid), (0, 0));
        assert_ne!(wide.ring26, tight.ring26);
        // Reference c (p >= 0.5): the 41 texels of the line are narrow at 3
        // and detached (the half plane is the largest component).
        assert_eq!(wide.kept[1][0][..2], [0, 41], "premise");
    }

    /// A line of p = 1 blurs to exactly 0.5 at its 39 inner texels (columns
    /// 21..=59: (0 + 2 + 0) / 4 down): (0.25, 0.75) and (0.40, 0.60) share
    /// m = 0.50, the count of texels at it is 39 for both, and it bounds
    /// every difference at alpha >= 128.
    #[test]
    fn texels_at_the_midpoint_are_counted_and_bound_the_difference() {
        let p = plane_with(Some(1.0));
        let b = blurred(&p);
        let narrows = references(&p, &b, (LW, LH));
        let even = counts_at(&p, &b, (0.25, 0.75), &narrows);
        let tight = counts_at(&p, &b, (0.40, 0.60), &narrows);
        assert_eq!((even.at_mid, tight.at_mid), (39, 39));
        for (a, t) in even.at_128().into_iter().zip(tight.at_128()) {
            assert!(a.abs_diff(t) <= 39, "{a} {t}");
        }
    }

    fn step(sequence: u64, p: Vec<f32>) -> Kept {
        Kept {
            sequence,
            time_us: sequence * 33_333,
            p,
        }
    }

    fn line_starting<'a>(text: &'a str, start: &str) -> Vec<&'a str> {
        text.lines()
            .find(|line| line.starts_with(start))
            .unwrap_or_else(|| panic!("no line starting {start:?} in\n{text}"))
            .split('\t')
            .collect()
    }

    /// Two equal step-edge steps: the first's class is `-` (all only), the
    /// second's `still`. (0.10, 0.50) with the blur draws 128 x 144 = 18432
    /// texels a step with a ring of 144 (the hand values above); the
    /// reference b is the drawn half plane, which touches three borders and
    /// opens back whole: no narrow texel. So `all` sums two steps, `still`
    /// one, `moving` none; 56 columns.
    #[test]
    fn the_g_lines_sum_the_steps_of_each_class() {
        let kept = [step(1, plane_with(None)), step(2, plane_with(None))];
        let text = bounds_lines(&kept, SegmenterKind::Landscape, |s| u32::try_from(s).ok()).text;
        let g = |class: &str| line_starting(&text, &format!("g\t0.10\t0.50\t1\t{class}\t"));
        let all = g("all");
        assert_eq!(all.len(), 56);
        assert_eq!(
            all[5..13],
            ["2", "0", "288", "0", "0.000", "0", "36864", "36864"]
        );
        assert!(all[13..].iter().all(|v| *v == "0"), "{all:?}");
        assert_eq!(
            g("still")[5..13],
            ["1", "0", "144", "0", "0.000", "0", "18432", "18432"]
        );
        assert_eq!(
            g("moving")[5..13],
            ["0", "0", "0", "0", "0.000", "0", "0", "0"]
        );
        assert!(text.contains("# step1 grid: pairs on the grid with the blur 80,"));
        assert!(text.contains("candidates 88\n"));
        assert!(text.contains("# step1 references: b = "));
        assert!(text.contains("# step1 gap columns: "));
    }

    /// Sequence 1 is clip frame 7; sequence 2's tag was not read
    /// (`u32::MAX`): the `fi` and `n` lines carry 7 and `-`, and the one
    /// without is counted. No line starts `f\t`: that kind is the report's
    /// own per-frame line (`frames.rs`).
    #[test]
    fn a_step_carries_its_clip_frame_index_not_its_sequence() {
        let kept = [step(1, plane_with(None)), step(2, plane_with(None))];
        let index = |s: u64| Some(if s == 1 { 7 } else { u32::MAX });
        let text = bounds_lines(&kept, SegmenterKind::Landscape, index).text;
        assert!(text.contains("\nfi\t1\t7\n"), "{text}");
        assert!(text.contains("\nfi\t2\t-\n"), "{text}");
        assert!(text.contains("# step1 fi columns: seq index"), "{text}");
        assert!(!text.lines().any(|line| line.starts_with("f\t")), "{text}");
        assert_eq!(
            line_starting(&text, "n\t1\t")[..5],
            ["n", "1", "7", "0.10", "0.50"]
        );
        assert_eq!(line_starting(&text, "n\t2\t")[..3], ["n", "2", "-"]);
        assert!(text.contains("# step1 steps without a clip index: 1\n"));
    }

    /// The named pair (0.10, 0.50) with the blur is C: its 17 columns equal
    /// the `s` line's C group (fields 21..38 after `s seq time class` and
    /// A's 17), the first step's and the second's (whose crossings at rest
    /// read the step before); a changed group is found by its sequence.
    #[test]
    fn the_named_ten_fifty_pair_is_c() {
        let edge_at = |c: usize| -> Vec<f32> {
            (0..LW * LH)
                .map(|i| f32::from(u8::from(i % LW >= c)))
                .collect()
        };
        let kept = [step(1, edge_at(128)), step(2, edge_at(130))];
        let kind = SegmenterKind::Landscape;
        let (s_text, c_groups) = step1::s_lines(&kept, kind);
        let bounds = bounds_lines(&kept, kind, |_| None);
        assert_eq!(first_mismatch(&c_groups, &bounds.today), None);
        for seq in ["1", "2"] {
            let s = line_starting(&s_text, &format!("s\t{seq}\t"));
            let n = line_starting(&bounds.text, &format!("n\t{seq}\t-\t0.10\t0.50\t"));
            assert_eq!(s[21..38], n[5..22], "{seq}");
        }
        let mut changed = bounds.today.clone();
        changed[1].1.push('x');
        assert_eq!(first_mismatch(&c_groups, &changed), Some(2));
        assert_eq!(first_mismatch(&c_groups, &bounds.today[..1]), Some(2));
    }

    /// Sets `p` to `v` over columns `xs` and rows `ys` of the landscape plane.
    fn fill(p: &mut [f32], xs: std::ops::Range<usize>, ys: std::ops::Range<usize>, v: f32) {
        for y in ys {
            for x in xs.clone() {
                p[y * LW + x] = v;
            }
        }
    }

    /// Two steps on a zero plane, at today's pair (0.10, 0.50), whose alpha
    /// is 128 or more where the blurred p is above about 0.30. Each figure's
    /// texels are counted with all those its blur reaches:
    /// - A, a 5x5 block (columns 10..15, rows 10..15) from 0.28 to 0.32: its
    ///   3x3 inner texels keep their value through the blur (alpha 108, then
    ///   147): 9 crossed, raw p moved 0.04: AT REST. Its edge texels blur to
    ///   0.75 of it (0.21, 0.24) and outside to 0.25 or less: not crossed.
    /// - B, a 5x5 block (columns 30..35, rows 10..15) from 0 to 1: inside it
    ///   blurs to 1, 0.75 or 0.5625, all 255; outside to 0.25 or less (81):
    ///   25 crossed, raw p moved 1: MOVING.
    /// - C, a 7x7 block of 0.35 (columns 50..57, rows 10..17) whose centre
    ///   (53, 13) becomes NaN, which the blur reads as 0: the centre blurs
    ///   from 0.35 (174) to 0.35 x 12/16 = 0.2625 (92): crossed, and
    ///   `NaN - 0.35` is not below 0.05: MOVING. Its four side neighbours
    ///   blur to 0.35 x 14/16 = 0.30625 (133), the four corners to
    ///   0.35 x 15/16: drawn in both steps, not crossed.
    /// - D, a 7x7 block of 0.31 (columns 70..77, rows 10..17) whose centre
    ///   (73, 13) goes from 0.22 to 0.30: the centre blurs from
    ///   (4 x 0.22 + 12 x 0.31) / 16 = 0.2875 (116) to 0.3075 (135):
    ///   crossed; raw p moved 0.08: MOVING, though its blurred p moved 0.02
    ///   (a count on the blurred p would call it at rest). Its four side
    ///   neighbours blur from (2 x 0.22 + 14 x 0.31) / 16 = 0.29875 (126)
    ///   to 0.30875 (136): crossed, raw p unchanged: AT REST. The corners
    ///   blur from 0.304375 (132) to 0.309375: not crossed.
    /// - E, the texel (90, 12) from 0 to 0.2: it blurs to 0.05 (alpha 0):
    ///   moved, not crossed.
    ///
    /// At rest 9 + 4 = 13, moving 25 + 1 + 1 = 27, and every crossed texel
    /// is one or the other: 40.
    #[test]
    fn the_moving_crossings_are_the_crossed_texels_not_at_rest() {
        let mut before = vec![0.0f32; LW * LH];
        fill(&mut before, 10..15, 10..15, 0.28);
        fill(&mut before, 50..57, 10..17, 0.35);
        fill(&mut before, 70..77, 10..17, 0.31);
        before[13 * LW + 73] = 0.22;
        let mut after = vec![0.0f32; LW * LH];
        fill(&mut after, 10..15, 10..15, 0.32);
        fill(&mut after, 30..35, 10..15, 1.0);
        fill(&mut after, 50..57, 10..17, 0.35);
        after[13 * LW + 53] = f32::NAN;
        fill(&mut after, 70..77, 10..17, 0.31);
        after[13 * LW + 73] = 0.30;
        after[12 * LW + 90] = 0.2;
        let drawn = |p: &[f32]| -> Vec<bool> {
            let mut alpha = vec![0; LW * LH];
            alpha_for_measure(&blurred(p), &mut alpha, (0.10, 0.50));
            alpha.iter().map(|&a| a >= 128).collect()
        };
        let (was, is) = (drawn(&before), drawn(&after));
        let crossed = was.iter().zip(&is).filter(|(a, b)| a != b).count();
        assert_eq!(crossed, 40, "premise");
        let kept = [step(1, before), step(2, after)];
        let text = bounds_lines(&kept, SegmenterKind::Landscape, |_| None).text;
        assert!(text.contains("# step1 nm columns: seq index low high crossings_moving\n"));
        let at_rest = line_starting(&text, "n\t2\t-\t0.10\t0.50\t");
        assert_eq!(at_rest.last(), Some(&"13"));
        let moving = line_starting(&text, "nm\t2\t");
        assert_eq!(moving, ["nm", "2", "-", "0.10", "0.50", "27"]);
        assert_eq!(
            line_starting(&text, "nm\t1\t"),
            ["nm", "1", "-", "0.10", "0.50", "-"]
        );
        let pairs: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("nm\t2\t"))
            .map(|line| line.split('\t').nth(3).unwrap())
            .collect();
        assert_eq!(pairs, ["0.10", "0.28", "0.30", "0.25", "0.30"]);
    }

    /// `every:60` takes the multiples of 60 (0 among them), one step per clip
    /// frame (the first in kept order: frame 60's second step is not taken);
    /// a step without a clip index is never taken, though u32::MAX is a
    /// multiple of 3 (4294967295 = 3 x 1431655765); a list is read as a set
    /// and names the frames it finds no step for; a bad part is named; an
    /// empty spec takes nothing.
    #[test]
    fn the_stills_spec_reads_every_n_and_a_list() {
        let indices = [
            Some(0),
            Some(59),
            Some(60),
            Some(u32::MAX),
            None,
            Some(120),
            Some(60),
        ];
        let every = spec("every:60").unwrap();
        assert_eq!(
            chosen(&every, &indices),
            (vec![(0, 0), (60, 2), (120, 5)], vec![])
        );
        let three = spec("every:3").unwrap();
        assert_eq!(
            chosen(&three, &[Some(u32::MAX), Some(3)]),
            (vec![(3, 1)], vec![])
        );
        let list = spec("12,7,7,3").unwrap();
        assert_eq!(
            chosen(&list, &[Some(7), Some(3), Some(5)]),
            (vec![(3, 1), (7, 0)], vec![12])
        );
        assert_eq!(
            spec("3,7,7,x").err().as_deref(),
            Some("not a clip frame index nor every:<n> with n >= 1: x")
        );
        assert_eq!(
            spec("every:0").err().as_deref(),
            Some("not a clip frame index nor every:<n> with n >= 1: every:0")
        );
        assert_eq!(chosen(&spec("").unwrap(), &indices), (vec![], vec![]));
    }

    const FRAME_BYTES: usize = 1280 * 720 * 4;

    /// A frame of one opaque BGR colour.
    fn coloured(bgr: [u8; 3]) -> Vec<u8> {
        [bgr[0], bgr[1], bgr[2], 0xFF].repeat(FRAME_BYTES / 4)
    }

    fn entries(dir: &std::path::Path) -> usize {
        std::fs::read_dir(dir).unwrap().count()
    }

    #[test]
    fn nothing_is_exported_without_both_variables() {
        let scratch = Scratch::new();
        let dir = scratch.text(&[]);
        let kept = [step(1, plane_with(None))];
        let backdrop = Backdrop::Picture(coloured([0, 0, 255]));
        for (d, s) in [(Some(dir.as_str()), None), (None, Some("every:1"))] {
            let text = stills(
                &kept,
                SegmenterKind::Landscape,
                (d, s),
                &backdrop,
                |_| Some(1),
                |_| Some(coloured([1, 2, 3])),
            );
            assert_eq!(text, "");
        }
        assert_eq!(entries(scratch.path()), 0);
    }

    /// 61 steps of clip frames 0 to 60, all chosen by `every:1`: refused
    /// before a frame is read or a file written.
    #[test]
    fn more_than_sixty_chosen_steps_write_nothing() {
        let scratch = Scratch::new();
        let dir = scratch.text(&[]);
        let kept: Vec<Kept> = (0..61).map(|s| step(s, Vec::new())).collect();
        let text = stills(
            &kept,
            SegmenterKind::Landscape,
            (Some(&dir), Some("every:1")),
            &Backdrop::Blur,
            |s| u32::try_from(s).ok(),
            |_| -> Option<Vec<u8>> { panic!("no frame is read") },
        );
        assert!(
            text.contains("# step1 stills: 61 steps chosen, more than 60: none written\n"),
            "{text}"
        );
        assert_eq!(entries(scratch.path()), 0);
    }

    /// p 0 everywhere: every pair's alpha is 0, so each of the five
    /// composites is the backdrop, which with `blur` is the render crate's
    /// strong blur of the step's own frame, made here apart.
    #[test]
    fn a_blur_stills_backdrop_is_the_strong_blur_of_the_frame() {
        use garim_core::{CaptureGeneration, CaptureTime, Frame, FrameMut, FrameSize, PixelFormat};
        let mut frame = coloured([10, 20, 30]);
        frame[FRAME_BYTES / 2..].copy_from_slice(&coloured([200, 150, 100])[FRAME_BYTES / 2..]);
        let size = FrameSize::new(1280, 720).unwrap();
        let input = Frame::new(
            PixelFormat::Bgra8,
            size,
            CaptureGeneration::next(),
            0,
            CaptureTime::from_duration(std::time::Duration::ZERO),
            (&frame, 1280 * 4),
        )
        .unwrap();
        let mut expected = vec![0; FRAME_BYTES];
        let mut out = FrameMut::new(PixelFormat::Bgra8, size, (&mut expected, 1280 * 4)).unwrap();
        garim_render::strong_blur(&input, &mut out).unwrap();
        assert!(expected != frame, "premise: the blur changes the frame");
        let p = vec![0.0; LW * LH];
        let made: Vec<Option<Vec<u8>>> =
            composites(&p, SegmenterKind::Landscape, frame.clone(), &Backdrop::Blur)
                .unwrap()
                .collect();
        assert_eq!(made.len(), 5);
        for still in made {
            assert!(still.unwrap() == expected);
        }
    }

    /// Two steps, kept in the reverse of their clip-frame order (sequence 1
    /// is clip frame 20, sequence 2 clip frame 10), each frame one colour,
    /// over one picture colour; raw p a vertical step from 0 to 0.6 at
    /// column 128, so the blurred p is 0.15 at column 127 and 0.45 at 128.
    /// The pairs' alphas, round(255 t^2 (3 - 2t)), t = (p - low) / (high -
    /// low), in `NAMED` order: at 0.45, 244, 112, 215, 189, 165; at 0.15,
    /// 11, 0, 0, 0, 0. The pixel read is (5 mx, 5 my): the scale reads frame
    /// position x at matte position x 256 / 1280 = x / 5, so 5 mx takes the
    /// texel's value with no share of its neighbour (the texel's centre,
    /// 5 mx + 2, takes 102/256 of the next column). Files 5 j + k: j = 0 is
    /// clip frame 10, so `000005.bgra` is frame 20's first pair.
    #[test]
    fn each_stills_file_holds_its_own_pairs_composite() {
        let scratch = Scratch::new();
        let dir = scratch.text(&[]);
        let p: Vec<f32> = (0..LW * LH)
            .map(|i| if i % LW >= 128 { 0.6 } else { 0.0 })
            .collect();
        let kept = [step(1, p.clone()), step(2, p)];
        let back = [0, 0, 255];
        let colour = |index: u32| {
            if index == 10 {
                [200, 100, 50]
            } else {
                [30, 60, 90]
            }
        };
        let text = stills(
            &kept,
            SegmenterKind::Landscape,
            (Some(&dir), Some("20,10,99")),
            &Backdrop::Picture(coloured(back)),
            |s| Some(if s == 1 { 20 } else { 10 }),
            |index| Some(coloured(colour(index))),
        );
        for line in [
            "# step1 stills backdrop: picture\n",
            "# step1 stills: no kept step for clip frame 99\n",
            "# step1 still: clip frame 10 pair 0.10 0.50 file 000000.bgra\n",
            "# step1 still: clip frame 10 pair 0.30 0.55 file 000004.bgra\n",
            "# step1 still: clip frame 20 pair 0.10 0.50 file 000005.bgra\n",
            "# step1 stills: written 10 of 10\n",
        ] {
            assert!(text.contains(line), "{line:?} in\n{text}");
        }
        let blended = |f: [u8; 3], a: u8| {
            let mut out = [0; 4];
            let (f, b) = ([f[0], f[1], f[2], 0xFF], [back[0], back[1], back[2], 0xFF]);
            garim_render::blend_by_alpha(&f, &b, &[a], &mut out).unwrap();
            out
        };
        let pixel = |bytes: &[u8], x: usize| -> [u8; 4] {
            let at = (360 * 1280 + x) * 4;
            bytes[at..at + 4].try_into().unwrap()
        };
        let at_045 = [244, 112, 215, 189, 165];
        let at_015 = [11, 0, 0, 0, 0];
        for (j, index) in [10u32, 20].into_iter().enumerate() {
            for k in 0..5 {
                let name = format!("{:06}.bgra", 5 * j + k);
                let bytes = std::fs::read(scratch.path().join(&name)).unwrap();
                assert_eq!(bytes.len(), FRAME_BYTES, "{name}");
                let f = colour(index);
                assert_eq!(pixel(&bytes, 640), blended(f, at_045[k]), "{name} at 0.45");
                assert_eq!(pixel(&bytes, 635), blended(f, at_015[k]), "{name} at 0.15");
            }
        }
        assert_eq!(entries(scratch.path()), 10);
    }

    /// 9 lows by 9 highs less the one equal pair, the extra (0.28, 0.65),
    /// and the seven pairs without the blur; bounds from integers.
    #[test]
    fn the_grid_has_eighty_pairs_and_eighty_eight_candidates() {
        let all = grid();
        assert_eq!(all.iter().filter(|c| c.on_grid()).count(), 80);
        assert_eq!(all.len(), 88);
        assert_eq!(all.iter().filter(|c| !c.blur).count(), 7);
        let extra = all.iter().find(|c| (c.low, c.high) == (28, 65)).unwrap();
        assert!(extra.blur && !extra.on_grid());
        assert_eq!(extra.bounds(), (0.28, 0.65));
        assert_eq!(all[0].bounds(), (0.10, 0.50));
    }

    /// The named pairs, in their order (today's, the reference (0.28, 0.65),
    /// then the three candidates), are each a candidate with the blur; the
    /// grid's seven without the blur are a list of their own, so the `g`
    /// lines and the count 88 stand.
    #[test]
    fn the_named_pairs_are_the_five_of_piece_c_and_the_grid_keeps_its_seven_without_the_blur() {
        assert_eq!(
            NAMED.as_slice(),
            &[(10, 50), (28, 65), (30, 50), (25, 55), (30, 55)]
        );
        let all = grid();
        let unblurred: Vec<(u16, u16)> = all
            .iter()
            .filter(|c| !c.blur)
            .map(|c| (c.low, c.high))
            .collect();
        assert_eq!(
            unblurred,
            [
                (10, 50),
                (25, 75),
                (35, 65),
                (40, 60),
                (50, 90),
                (28, 65),
                (50, 75)
            ]
        );
        assert_eq!(all.len(), 88);
        let found = NAMED
            .iter()
            .filter(|&&pair| all.iter().any(|c| c.blur && (c.low, c.high) == pair))
            .count();
        assert_eq!(found, NAMED.len());
    }
}
