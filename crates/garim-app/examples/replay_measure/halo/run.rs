// SPDX-License-Identifier: GPL-3.0-or-later
//! The offline pass over a run's records: every third kept step S (k = 0,
//! 3, 6, ...) and its successor (for the flicker pair) is paired with the
//! matte its frame was blended with and, when the pair holds, measured
//! under every candidate; the control ties the f64 TODAY to the product's
//! blur on every measured frame, and the product control ties the f64
//! p-tile forms to the product's `weighted_backdrop`.

use garim_vision::SegmenterKind;

use super::blur::{
    Grid, PRODUCT_BOUND, Small, Up, channel, product_backdrop, product_blur, product_tiles,
    today_bytes, worst_against,
};
use super::lines::{Head, flicker_line, frame_line, histogram_lines};
use super::numbers::{Histograms, Measuring, Numbers, flicker, holes, numbers, resting};
use super::pairing::{Kept, Motion, Paired, Records, Skip, class_of};
use super::person::Person;
use super::planes::{CANDIDATES, Candidate, Field, TileBytes, Weights};
use super::stills::{Facts, FlickerFacts, Shot};

/// What a run recorded, and the report the replay printed.
pub(super) struct Input<'a> {
    pub(super) steps: &'a [Kept],
    pub(super) blends: &'a [(u64, u64)],
    pub(super) frames: &'a [(u64, u32)],
    pub(super) report: &'a str,
}

/// The pass's lines, and what the stills' choice reads.
pub(super) struct Outcome {
    pub(super) text: String,
    pub(super) facts: Vec<Facts>,
    pub(super) flickers: Vec<FlickerFacts>,
}

/// The render crate's two measuring exports the product forms read: the
/// tile weights (matte, frame width, height, grow) and the blur backdrop
/// (grid, frame, matte, grow). A seam so that a test can refuse either.
pub(super) struct Exports {
    pub(super) tiles: TilesExport,
    pub(super) backdrop: BackdropExport,
}

/// `tile_weights`: (matte, frame width, frame height, grow).
type TilesExport = fn(Field<'_, u8>, usize, usize, usize) -> Option<TileBytes>;
/// `weighted_backdrop`: (grid, BGRA frame, matte, grow) to BGRA bytes.
type BackdropExport = fn(&Grid, &[u8], Field<'_, u8>, usize) -> Option<Vec<u8>>;

/// The product's own exports.
pub(super) const PRODUCT: Exports = Exports {
    tiles: product_tiles,
    backdrop: product_backdrop,
};

/// Measures `input` on frames of `grid`'s size, at most `most` frames;
/// `read` gives a clip frame's BGRA bytes by its clip index.
pub(super) fn measure(
    input: &Input<'_>,
    grid: Grid,
    most: usize,
    read: &dyn Fn(u32) -> Option<Vec<u8>>,
) -> Outcome {
    measure_with(input, grid, most, read, &PRODUCT)
}

/// [`measure`] through the given exports.
pub(super) fn measure_with(
    input: &Input<'_>,
    grid: Grid,
    most: usize,
    read: &dyn Fn(u32) -> Option<Vec<u8>>,
    exports: &Exports,
) -> Outcome {
    let mut run = Run {
        steps: input.steps,
        records: Records::new(input.steps, input.blends, input.frames, input.report),
        up: Up::new(&grid),
        grid,
        read,
        exports,
        most,
        reached: false,
        outcome: Outcome {
            text: String::new(),
            facts: Vec::new(),
            flickers: Vec::new(),
        },
        skipped: [0; Skip::ALL.len()],
        histograms: vec![[[[[0; 65]; 7]; 3]; CANDIDATES.len()]; BLOCKS],
        blocks_measured: [false; BLOCKS],
        control: [0; 3],
        product_control: [0; 4],
        table_disagrees: 0,
    };
    let n = input.steps.len();
    for k in (0..n).step_by(3) {
        let first = run.frame(k);
        let second = if k + 1 < n { run.frame(k + 1) } else { None };
        if let (Some(first), Some(second)) = (first, second) {
            run.flicker(&first, &second);
        }
    }
    run.end();
    run.outcome
}

/// The models.
const KINDS: [SegmenterKind; 2] = [SegmenterKind::Landscape, SegmenterKind::Multiclass];
/// The histograms' blocks: one per model and class.
const BLOCKS: usize = KINDS.len() * Motion::ALL.len();

/// A model's name.
fn kind_name(kind: SegmenterKind) -> &'static str {
    match kind {
        SegmenterKind::Landscape => "landscape",
        SegmenterKind::Multiclass => "multiclass",
    }
}

/// The histograms' block of a model and a class.
fn block_of(kind: SegmenterKind, class: Motion) -> usize {
    let kind = match kind {
        SegmenterKind::Landscape => 0,
        SegmenterKind::Multiclass => 1,
    };
    let class = match class {
        Motion::Still => 0,
        Motion::Moving => 1,
        Motion::First => 2,
    };
    kind * Motion::ALL.len() + class
}

/// The pass's state.
struct Run<'a> {
    steps: &'a [Kept],
    records: Records,
    grid: Grid,
    up: Up,
    read: &'a dyn Fn(u32) -> Option<Vec<u8>>,
    exports: &'a Exports,
    most: usize,
    reached: bool,
    outcome: Outcome,
    /// Per [`Skip::ALL`].
    skipped: [u64; Skip::ALL.len()],
    /// Per block (model, then class: [`block_of`]) and candidate, pooled
    /// over the run's frames of that block.
    histograms: Vec<[Histograms; CANDIDATES.len()]>,
    /// The blocks that hold a measured frame: only they print `hh` lines.
    blocks_measured: [bool; BLOCKS],
    /// Frames controlled; of them, those whose integer TODAY differs from
    /// the product's blur; those whose f64 TODAY is over 1.5 levels off.
    control: [u64; 3],
    /// Frames controlled against the product's `weighted_backdrop`; of
    /// them, those whose f64 p-tile, p-tile-1, p-tile-2 is over
    /// [`PRODUCT_BOUND`] off its bytes.
    product_control: [u64; 4],
    /// Frame-candidates whose table did not sum to the whole seen share.
    table_disagrees: u64,
}

/// What one frame's measuring made before anything is printed.
struct Computed {
    /// Per candidate, its numbers and its histograms of this frame.
    numbers: Vec<(Numbers, Histograms)>,
    /// The product control's worst difference for grow 0, 1, 2.
    product_worst: [f64; 3],
}

/// A measured frame, kept until its flicker pair is done.
struct Done {
    paired: Paired,
    weights: Weights,
    person: Person,
    class: Motion,
    /// Per candidate, the small planes of B, G and R.
    colour: Vec<[Small; 3]>,
}

impl Run<'_> {
    /// Pairs and measures kept step `k`, or counts why it is left out.
    fn frame(&mut self, k: usize) -> Option<Done> {
        if self.outcome.facts.len() >= self.most {
            self.reached = true;
            return None;
        }
        let made = self.records.paired(self.steps, k).and_then(|paired| {
            let bgra = (self.read)(paired.clip)
                .filter(|bytes| bytes.len() == self.grid.pixels() * 4)
                .ok_or(Skip::FrameUnreadable)?;
            let mut done = self.planes(paired)?;
            let computed = self.computed(&mut done, &bgra)?;
            Ok((done, bgra, computed))
        });
        match made {
            Ok((done, bgra, computed)) => {
                self.measure_frame(&done, &bgra, computed);
                Some(done)
            }
            Err(skip) => {
                self.skipped[skip as usize] += 1;
                None
            }
        }
    }

    /// The weights (with the product's tile weights) from M's matte and
    /// the person from S's raw p.
    fn planes(&self, paired: Paired) -> Result<Done, Skip> {
        let (step, matte) = (&self.steps[paired.step], &self.steps[paired.matte]);
        let (width, height) = (step.kind.width(), step.kind.height());
        let field = (&matte.alpha[..], width, height);
        let (w, h, tiles) = (self.grid.width, self.grid.height, self.exports.tiles);
        let weights = Weights::with_product(&self.grid, field, |g| tiles(field, w, h, g))?;
        if step.p.len() != width * height {
            return Err(Skip::MatteSizeMismatch);
        }
        let person = Person::new(&self.grid, (&step.p, width, height), &weights.alpha);
        let previous = paired.step.checked_sub(1).map(|j| &self.steps[j].p[..]);
        Ok(Done {
            paired,
            class: class_of(&step.p, previous),
            weights,
            person,
            colour: Vec::new(),
        })
    }

    /// Every candidate's small planes (into `done`) and numbers, each with
    /// its own histograms, and the product control's worst differences,
    /// before anything is counted or printed, so a frame is measured for
    /// every candidate or for none.
    fn computed(&self, done: &mut Done, bgra: &[u8]) -> Result<Computed, Skip> {
        let channels: [Vec<f64>; 3] = std::array::from_fn(|c| channel(bgra, c));
        let colour = |c: &Candidate| -> Option<[Small; 3]> {
            let [b, g, r] = &channels;
            let run = |plane: &Vec<f64>| c.run(&self.grid, &done.weights, plane);
            Some([run(b)?, run(g)?, run(r)?])
        };
        done.colour = CANDIDATES
            .iter()
            .map(colour)
            .collect::<Option<_>>()
            .ok_or(Skip::ExportRefused)?;
        let product_worst = self.product_worst(done, bgra)?;
        let m = Measuring {
            grid: &self.grid,
            up: &self.up,
            weights: &done.weights,
            person: &done.person,
        };
        let mut numbers: Vec<(Numbers, Histograms)> = CANDIDATES
            .iter()
            .zip(&done.colour)
            .map(|(candidate, colour)| {
                let mut histograms = [[[0; 65]; 7]; 3];
                let numbers = numbers(&m, candidate, colour, &mut histograms)?;
                Some((numbers, histograms))
            })
            .collect::<Option<_>>()
            .ok_or(Skip::ExportRefused)?;
        if let Some((today, _)) = numbers.first_mut() {
            let (w, h) = (self.grid.width, self.grid.height);
            today.hole = Some(holes(&done.weights.alpha, w, h));
        }
        Ok(Computed {
            numbers,
            product_worst,
        })
    }

    /// For grow 0, 1, 2: the largest difference between the tool's f64
    /// p-tile-N backdrop of the real frame and the product's
    /// `weighted_backdrop` bytes; `export-refused` when the product refuses.
    fn product_worst(&self, done: &Done, bgra: &[u8]) -> Result<[f64; 3], Skip> {
        let matte = &self.steps[done.paired.matte];
        let field = (&matte.alpha[..], matte.kind.width(), matte.kind.height());
        let mut worst = [0.0; 3];
        for (grow, slot) in worst.iter_mut().enumerate() {
            let bytes = (self.exports.backdrop)(&self.grid, bgra, field, grow)
                .ok_or(Skip::ExportRefused)?;
            let c = CANDIDATES
                .iter()
                .position(|c| c.grow == Some(grow))
                .ok_or(Skip::ExportRefused)?;
            *slot = worst_against(&self.grid, &self.up, &done.colour[c], &bytes);
        }
        Ok(worst)
    }

    /// Every candidate's lines and the frame's facts, from its numbers.
    fn measure_frame(&mut self, done: &Done, bgra: &[u8], computed: Computed) {
        self.control(bgra, &done.colour[0]);
        self.product_control[0] += 1;
        for (grow, worst) in computed.product_worst.into_iter().enumerate() {
            self.product_control[grow + 1] += u64::from(worst > PRODUCT_BOUND);
        }
        let computed = computed.numbers;
        let paired = done.paired;
        let kind = self.steps[paired.step].kind;
        let block = block_of(kind, done.class);
        self.blocks_measured[block] = true;
        let head = Head {
            sequence: self.steps[paired.step].sequence,
            clip: paired.clip,
            matte_clip: paired.matte_clip,
            age: paired.age,
            class: done.class.name(),
            kind: kind_name(kind),
        };
        let shot = Shot {
            clip: paired.clip,
            step: paired.step,
            matte: paired.matte,
        };
        let mut facts = Facts {
            shot,
            leak48: 0.0,
            thin: [None; CANDIDATES.len()],
            lost: [None; CANDIDATES.len()],
        };
        for (c, (candidate, (numbers, histograms))) in CANDIDATES.iter().zip(computed).enumerate() {
            add_histograms(&mut self.histograms[block][c], &histograms);
            self.table_disagrees += u64::from(!numbers.table_agrees);
            self.outcome
                .text
                .push_str(&frame_line(&head, candidate.name, &numbers));
            if c == 0 {
                facts.leak48 = numbers.leak_sum[0][..4].iter().sum();
            }
            facts.thin[c] = numbers.thin.map(|bins| bins[0]);
            let (lost, count) = numbers.lost;
            facts.lost[c] = (count > 0).then(|| lost / count as f64);
        }
        self.outcome.facts.push(facts);
    }
}

/// `from`'s counts added into `into`.
fn add_histograms(into: &mut Histograms, from: &Histograms) {
    let pairs = into.iter_mut().flatten().flatten();
    for (a, b) in pairs.zip(from.iter().flatten().flatten()) {
        *a += b;
    }
}

impl Run<'_> {
    /// The control: the integer TODAY equals the product's blur in B, G, R
    /// byte for byte, and the f64 TODAY is within 1.5 levels of it.
    fn control(&mut self, bgra: &[u8], today: &[Small; 3]) {
        self.control[0] += 1;
        let Some(product) = product_blur(&self.grid, bgra) else {
            self.control[1] += 1;
            self.control[2] += 1;
            return;
        };
        let ours = today_bytes(&self.grid, bgra);
        let bgr = |p: usize| (0..3).map(move |c| 4 * p + c);
        let pixels = 0..self.grid.pixels();
        if pixels.clone().flat_map(bgr).any(|i| ours[i] != product[i]) {
            self.control[1] += 1;
        }
        let off = |p: usize| {
            let (x, y) = (p % self.grid.width, p / self.grid.width);
            (0..3).any(|c| {
                (self.up.at(&today[c].values, x, y) - f64::from(product[4 * p + c])).abs() > 1.5
            })
        };
        if pixels.into_iter().any(off) {
            self.control[2] += 1;
        }
    }

    /// The flicker of a measured pair (S, S+1), when S+1 is `still` against
    /// S and of S's model.
    fn flicker(&mut self, first: &Done, second: &Done) {
        let (a, b) = (
            &self.steps[first.paired.step],
            &self.steps[second.paired.step],
        );
        if second.class != Motion::Still || a.kind != b.kind {
            return;
        }
        let m = Measuring {
            grid: &self.grid,
            up: &self.up,
            weights: &first.weights,
            person: &first.person,
        };
        let mask = resting(&m, (&a.p, &b.p), (a.kind.width(), a.kind.height()));
        let ends = (
            (a.sequence, first.paired.clip),
            (b.sequence, second.paired.clip),
        );
        let mut mean = [None; CANDIDATES.len()];
        for (c, candidate) in CANDIDATES.iter().enumerate() {
            let pair = (&first.colour[c], &second.colour[c]);
            let (sum, count) = flicker(&self.grid, &self.up, &mask, pair);
            let line = flicker_line(ends, kind_name(a.kind), candidate.name, (sum, count));
            self.outcome.text.push_str(&line);
            mean[c] = (count > 0).then(|| sum / count as f64);
        }
        let shot = |d: &Done| Shot {
            clip: d.paired.clip,
            step: d.paired.step,
            matte: d.paired.matte,
        };
        self.outcome.flickers.push(FlickerFacts {
            shots: [shot(first), shot(second)],
            mean,
        });
    }

    /// The pooled histograms and the counts of the run.
    fn end(&mut self) {
        let text = &mut self.outcome.text;
        // Each block is found by `block_of`, the one map the measuring used,
        // so a label cannot name another block's histograms.
        let blocks = KINDS
            .iter()
            .flat_map(|&kind| Motion::ALL.iter().map(move |&class| (kind, class)));
        for (kind, class) in blocks {
            let block = block_of(kind, class);
            if !self.blocks_measured[block] {
                continue;
            }
            let lead = (kind_name(kind), class.name());
            for (candidate, histograms) in CANDIDATES.iter().zip(&self.histograms[block]) {
                text.push_str(&histogram_lines(lead, candidate.name, histograms));
            }
        }
        for (skip, count) in Skip::ALL.iter().zip(self.skipped) {
            text.push_str(&format!("# halo skipped {} {count}\n", skip.name()));
        }
        let [frames, bytes, over] = self.control;
        let [checked, k0, k1, k2] = self.product_control;
        text.push_str(&format!(
            "# halo control: {frames} frames; bytes differ on {bytes}; f64 over 1.5 levels on {over}\n\
             # halo product control: {checked} frames; over {PRODUCT_BOUND} levels on \
             {k0}/{k1}/{k2} (grow 0/1/2)\n\
             # halo table disagrees on {}\n\
             # halo measured {} frames\n",
            self.table_disagrees,
            self.outcome.facts.len()
        ));
        if self.reached {
            text.push_str(&format!(
                "# halo measured-frame bound reached ({})\n",
                self.most
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use garim_vision::SegmenterKind;

    use super::super::numbers::INDICATORS;
    use super::super::person::BAND_NAMES;
    use super::*;

    /// A landscape step whose raw p steps at texel 128 and whose matte is
    /// 0 up to texel 128 and 255 after (the chain's for that step).
    fn step(sequence: u64) -> Kept {
        step_of(sequence, SegmenterKind::Landscape, 128)
    }

    /// A step of `kind` whose raw p steps at column `edge`, with the
    /// chain's matte for it (0 up to `edge`, 255 after).
    fn step_of(sequence: u64, kind: SegmenterKind, edge: usize) -> Kept {
        let column = |n: usize| n % kind.width();
        Kept {
            sequence,
            kind,
            p: (0..kind.len())
                .map(|n| f32::from(u8::from(column(n) >= edge)))
                .collect(),
            alpha: (0..kind.len())
                .map(|n| if column(n) <= edge { 0 } else { 255 })
                .collect(),
        }
    }

    /// Clip frame `10 + s` for sequence `s`, and a row planned for each.
    fn frames_and_report(sequences: std::ops::RangeInclusive<u64>) -> (Vec<(u64, u32)>, String) {
        let frames = sequences.clone().map(|s| (s, 10 + s as u32)).collect();
        let report = sequences
            .map(|s| 10 + s)
            .map(|clip| format!("{clip}\t1.0\tlive\tcovered\t-\t{clip}\t2.0\t{clip}\t4\n"))
            .collect();
        (frames, report)
    }

    /// A 160 x 90 BGRA frame with content in every channel.
    fn frame() -> Vec<u8> {
        (0..160 * 90)
            .flat_map(|p| {
                let (x, y) = (p % 160, p / 160);
                [
                    (x * 3 % 256) as u8,
                    (y * 5 % 256) as u8,
                    ((x + y) % 256) as u8,
                    0xFF,
                ]
            })
            .collect()
    }

    fn report() -> String {
        (11..=14)
            .map(|clip| format!("{clip}\t1.0\tlive\tcovered\t-\t{clip}\t2.0\t{clip}\t4\n"))
            .collect()
    }

    fn count(text: &str, prefix: &str) -> usize {
        text.lines().filter(|l| l.starts_with(prefix)).count()
    }

    /// Four steps, each frame blended with its own matte or the one before:
    /// steps 0, 1 (a still pair) and 3 are measured: 3 x 14 `h` lines, 14
    /// `hf` (one per candidate); the `hh` lines come per model and class
    /// measured: landscape `-` (step 0) and landscape `still` (steps 1 and
    /// 3), 2 x 14 x 21; nothing skipped; both controls hold on all three
    /// (the product's at 160 x 90, its own grid of 80 x 45 tiles of 2 px).
    /// Only TODAY's lines carry `hole_px` (the matte's person is a band
    /// open to the frame's right edge: 0 holes).
    #[test]
    fn a_run_over_synthetic_steps_prints_every_line() {
        let steps: Vec<Kept> = (1..=4).map(step).collect();
        let frames: Vec<(u64, u32)> = (1..=4).map(|s| (s, 10 + s as u32)).collect();
        let report = report();
        let input = Input {
            steps: &steps,
            blends: &[(1, 1), (2, 1), (3, 3), (4, 3)],
            frames: &frames,
            report: &report,
        };
        let outcome = measure(&input, Grid::product(160, 90), 700, &|_| Some(frame()));
        let text = &outcome.text;
        assert_eq!(count(text, "h\t"), 42, "{text}");
        assert_eq!(count(text, "h\t1\t11\t11\t0\t-\tlandscape\ttoday\t"), 1);
        assert_eq!(count(text, "h\t1\t11\t11\t0\t-\tlandscape\tp-tile-2\t"), 1);
        assert_eq!(count(text, "hf\t1\t2\t1\t11\t12\tlandscape\ttoday\t"), 1);
        assert_eq!(count(text, "hf\t1\t2\t1\t11\t12\tlandscape\tp-tile-1\t"), 1);
        assert_eq!((count(text, "hf\t"), count(text, "hh\t")), (14, 588));
        assert_eq!(count(text, "hh\tlandscape\t-\t"), 294);
        assert_eq!(count(text, "hh\tlandscape\tstill\t"), 294);
        assert_eq!(count(text, "hh\tlandscape\tstill\tp-tile\t"), 21);
        let h_lines = text.lines().filter(|l| l.starts_with("h\t"));
        for line in h_lines {
            let hole = line.rsplit('\t').next().unwrap();
            let today = line.split('\t').nth(7) == Some("today");
            assert_eq!(hole, if today { "0" } else { "-" }, "{line}");
        }
        for skip in Skip::ALL {
            assert!(
                text.contains(&format!("# halo skipped {} 0\n", skip.name())),
                "{text}"
            );
        }
        let control = "# halo control: 3 frames; bytes differ on 0; f64 over 1.5 levels on 0\n";
        assert!(text.contains(control) && text.contains("# halo table disagrees on 0\n"));
        let product = "# halo product control: 3 frames; over 1.63 levels on 0/0/0 (grow 0/1/2)\n";
        assert!(text.contains(product), "{text}");
        assert!(text.contains("# halo measured 3 frames\n"), "{text}");
        assert_eq!((outcome.facts.len(), outcome.flickers.len()), (3, 1));
    }

    /// The same run on a grid of factor 4 (40 x 23 tiles) where the
    /// product's own grid for 160 x 90 is factor 2 (80 x 45): the product's
    /// weights are not of the tool's grid, so each of the three frames is
    /// skipped as `grid-mismatch` for every candidate: no `h`, `hf` or `hh`
    /// line, and no frame controlled.
    #[test]
    fn a_grid_mismatch_skips_the_frame_for_every_candidate() {
        let steps: Vec<Kept> = (1..=4).map(step).collect();
        let frames: Vec<(u64, u32)> = (1..=4).map(|s| (s, 10 + s as u32)).collect();
        let report = report();
        let input = Input {
            steps: &steps,
            blends: &[(1, 1), (2, 1), (3, 3), (4, 3)],
            frames: &frames,
            report: &report,
        };
        let outcome = measure(&input, Grid::new(160, 90, 4), 700, &|_| Some(frame()));
        let text = &outcome.text;
        assert_eq!(
            (count(text, "h\t"), count(text, "hf\t"), count(text, "hh\t")),
            (0, 0, 0)
        );
        assert!(text.contains("# halo skipped grid-mismatch 3\n"), "{text}");
        assert!(text.contains("# halo product control: 0 frames;"), "{text}");
        assert!(text.contains("# halo measured 0 frames\n"), "{text}");
    }

    fn refuse_tiles(_: (&[u8], usize, usize), _: usize, _: usize, _: usize) -> Option<TileBytes> {
        None
    }

    /// The product's backdrop refused for grow 2 only.
    fn refuse_grow_2(
        grid: &Grid,
        bgra: &[u8],
        matte: (&[u8], usize, usize),
        grow: usize,
    ) -> Option<Vec<u8>> {
        (grow != 2).then(|| product_backdrop(grid, bgra, matte, grow))?
    }

    /// An export that refuses (the tile weights, or the backdrop of one
    /// grow) skips each of the three frames as `export-refused` for every
    /// candidate: no `h`, `hf` or `hh` line.
    #[test]
    fn an_export_refusal_skips_the_frame_for_every_candidate() {
        let steps: Vec<Kept> = (1..=4).map(step).collect();
        let frames: Vec<(u64, u32)> = (1..=4).map(|s| (s, 10 + s as u32)).collect();
        let report = report();
        let input = Input {
            steps: &steps,
            blends: &[(1, 1), (2, 1), (3, 3), (4, 3)],
            frames: &frames,
            report: &report,
        };
        let refusals = [
            Exports {
                tiles: refuse_tiles,
                ..PRODUCT
            },
            Exports {
                backdrop: refuse_grow_2,
                ..PRODUCT
            },
        ];
        for exports in &refusals {
            let read = |_| Some(frame());
            let outcome = measure_with(&input, Grid::product(160, 90), 700, &read, exports);
            let text = &outcome.text;
            let lines = (count(text, "h\t"), count(text, "hf\t"), count(text, "hh\t"));
            assert_eq!(lines, (0, 0, 0), "{text}");
            assert!(text.contains("# halo skipped export-refused 3\n"), "{text}");
            assert!(outcome.facts.is_empty());
        }
    }

    /// Landscape steps 1 to 3 (the model that serves while the multiclass
    /// one is prepared), then multiclass steps 4 and 5. Step 2 is step 1
    /// with 36 texels of column 128 put below 0.5 (36 of 36864, under the
    /// 0.1 % that makes a step moving): still, but with another T1, so its
    /// pixel counts differ from step 1's. Step 5's p is moved by 16 columns
    /// (16 x 256 of 65536 texels cross 0.5: moving). Measured: step 1 (`-`),
    /// 2 (`still`), 4 (`-`: the step before is of another model) and 5
    /// (`moving`): four blocks of `hh` lines. Each `hh` line's count is
    /// the sum of its indicator's and band's pixel count over the `h` lines
    /// of the same model, class and candidate, for every candidate,
    /// indicator and band; so the labels cannot be swapped between blocks.
    /// Only the still pair flickers.
    #[test]
    fn the_histograms_split_by_model_and_class_add_up_to_the_whole() {
        use SegmenterKind::{Landscape, Multiclass};
        let mut second = step_of(2, Landscape, 128);
        for row in 0..36 {
            second.p[row * 256 + 128] = 0.0;
        }
        let steps = vec![
            step_of(1, Landscape, 128),
            second,
            step_of(3, Landscape, 128),
            step_of(4, Multiclass, 128),
            step_of(5, Multiclass, 144),
        ];
        let (frames, report) = frames_and_report(1..=5);
        let input = Input {
            steps: &steps,
            blends: &[(1, 1), (2, 1), (3, 3), (4, 4), (5, 4)],
            frames: &frames,
            report: &report,
        };
        let outcome = measure(&input, Grid::product(160, 90), 700, &|_| Some(frame()));
        let text = &outcome.text;
        assert_eq!(count(text, "h\t"), 4 * 14);
        let split = |prefix: &str| -> Vec<Vec<&str>> {
            text.lines()
                .filter(|l| l.starts_with(prefix))
                .map(|l| l.split('\t').collect())
                .collect()
        };
        let (h, hh) = (split("h\t"), split("hh\t"));
        // An `h` line: kind 6, class 5, candidate 7; the pixel count of
        // indicator i and band b is field 9 + 2 (7 i + b).
        let pixels = |kind: &str, class: &str, candidate: &str, field: usize| -> u64 {
            h.iter()
                .filter(|f| (f[6], f[5], f[7]) == (kind, class, candidate))
                .map(|f| f[field].parse::<u64>().unwrap())
                .sum()
        };
        let first = pixels("landscape", "-", "today", 21);
        let still = pixels("landscape", "still", "today", 21);
        assert!(
            first > 0 && still > 0 && first != still,
            "premise: {first} {still}"
        );
        for line in &hh {
            let i = INDICATORS.iter().position(|&n| n == line[4]).unwrap();
            let b = BAND_NAMES.iter().position(|&n| n == line[5]).unwrap();
            let want = pixels(line[1], line[2], line[3], 9 + 2 * (7 * i + b));
            assert_eq!(line[6].parse::<u64>().unwrap(), want, "{:?}", &line[..6]);
        }
        let blocks = [
            "landscape\t-",
            "landscape\tstill",
            "multiclass\t-",
            "multiclass\tmoving",
        ];
        for block in blocks {
            assert_eq!(count(text, &format!("hh\t{block}\t")), 14 * 21, "{block}");
        }
        assert_eq!(count(text, "hh\t"), 4 * 14 * 21);
        assert_eq!(count(text, "hf\t"), 14);
    }

    /// A pair whose second step crossed 0.5 at 8 of 256 columns (3 % of
    /// the texels) against the first is `moving`: no `hf` line.
    #[test]
    fn a_moving_successor_gives_no_hf_line() {
        let steps = vec![step(1), step_of(2, SegmenterKind::Landscape, 120)];
        let (frames, report) = frames_and_report(1..=2);
        let input = Input {
            steps: &steps,
            blends: &[(1, 1), (2, 2)],
            frames: &frames,
            report: &report,
        };
        let outcome = measure(&input, Grid::product(160, 90), 700, &|_| Some(frame()));
        assert_eq!(count(&outcome.text, "h\t2\t12\t12\t0\tmoving\t"), 14);
        assert_eq!(count(&outcome.text, "hf\t"), 0);
        assert!(outcome.flickers.is_empty());
    }

    /// With a bound of one frame, one is measured and the bound is said.
    #[test]
    fn the_measured_frames_are_bounded() {
        let steps: Vec<Kept> = (1..=4).map(step).collect();
        let frames: Vec<(u64, u32)> = (1..=4).map(|s| (s, 10 + s as u32)).collect();
        let report = report();
        let input = Input {
            steps: &steps,
            blends: &[(1, 1), (2, 1), (3, 3), (4, 3)],
            frames: &frames,
            report: &report,
        };
        let outcome = measure(&input, Grid::product(160, 90), 1, &|_| Some(frame()));
        assert_eq!(count(&outcome.text, "h\t"), 14);
        assert!(
            outcome
                .text
                .contains("# halo measured-frame bound reached (1)\n")
        );
    }
}
