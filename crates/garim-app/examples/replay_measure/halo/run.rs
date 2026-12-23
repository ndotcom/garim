// SPDX-License-Identifier: GPL-3.0-or-later
//! The offline pass over a run's records: every third kept step S (k = 0,
//! 3, 6, ...) and its successor (for the flicker pair) is paired with the
//! matte its frame was blended with and, when the pair holds, measured
//! under every candidate; the control ties the f64 TODAY to the product's
//! blur on every measured frame.

use garim_vision::SegmenterKind;

use super::blur::{Grid, Small, Up, channel, product_blur, today_bytes};
use super::lines::{Head, flicker_line, frame_line, histogram_lines};
use super::numbers::{Histograms, Measuring, flicker, numbers, resting};
use super::pairing::{Kept, Motion, Paired, Records, Skip, class_of};
use super::person::Person;
use super::planes::{CANDIDATES, Weights};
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

/// Measures `input` on frames of `grid`'s size, at most `most` frames;
/// `read` gives a clip frame's BGRA bytes by its clip index.
pub(super) fn measure(
    input: &Input<'_>,
    grid: Grid,
    most: usize,
    read: &dyn Fn(u32) -> Option<Vec<u8>>,
) -> Outcome {
    let mut run = Run {
        steps: input.steps,
        records: Records::new(input.steps, input.blends, input.frames, input.report),
        up: Up::new(&grid),
        grid,
        read,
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
    /// Frame-candidates whose table did not sum to the whole seen share.
    table_disagrees: u64,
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
            let done = self.planes(paired).ok_or(Skip::MatteSizeMismatch)?;
            Ok((done, bgra))
        });
        match made {
            Ok((mut done, bgra)) => {
                self.measure_frame(&mut done, &bgra);
                Some(done)
            }
            Err(skip) => {
                self.skipped[skip as usize] += 1;
                None
            }
        }
    }

    /// The weights from M's matte and the person from S's raw p; `None`
    /// when a plane is not the kind's size.
    fn planes(&self, paired: Paired) -> Option<Done> {
        let (step, matte) = (&self.steps[paired.step], &self.steps[paired.matte]);
        let (width, height) = (step.kind.width(), step.kind.height());
        let weights = Weights::new(&self.grid, (&matte.alpha, width, height))?;
        if step.p.len() != width * height {
            return None;
        }
        let person = Person::new(&self.grid, (&step.p, width, height), &weights.alpha);
        let previous = paired.step.checked_sub(1).map(|j| &self.steps[j].p[..]);
        Some(Done {
            paired,
            class: class_of(&step.p, previous),
            weights,
            person,
            colour: Vec::new(),
        })
    }

    /// Every candidate's numbers on a frame, its lines and its facts.
    fn measure_frame(&mut self, done: &mut Done, bgra: &[u8]) {
        let channels: [Vec<f64>; 3] = std::array::from_fn(|c| channel(bgra, c));
        done.colour = CANDIDATES
            .iter()
            .map(|c| std::array::from_fn(|ch| c.run(&self.grid, &done.weights, &channels[ch])))
            .collect();
        self.control(bgra, &done.colour[0]);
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
        let m = Measuring {
            grid: &self.grid,
            up: &self.up,
            weights: &done.weights,
            person: &done.person,
        };
        for (c, candidate) in CANDIDATES.iter().enumerate() {
            let histograms = &mut self.histograms[block][c];
            let numbers = numbers(&m, candidate, &done.colour[c], histograms);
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
        text.push_str(&format!(
            "# halo control: {frames} frames; bytes differ on {bytes}; f64 over 1.5 levels on {over}\n\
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
    /// steps 0, 1 (a still pair) and 3 are measured: 3 x 11 `h` lines, 11
    /// `hf` (one per candidate); the `hh` lines come per model and class
    /// measured: landscape `-` (step 0) and landscape `still` (steps 1 and
    /// 3), 2 x 11 x 21; nothing
    /// skipped; the control holds on all three.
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
        assert_eq!(count(text, "h\t"), 33, "{text}");
        assert_eq!(count(text, "h\t1\t11\t11\t0\t-\tlandscape\ttoday\t"), 1);
        assert_eq!(count(text, "hf\t1\t2\t1\t11\t12\tlandscape\ttoday\t"), 1);
        assert_eq!(
            count(text, "hf\t1\t2\t1\t11\t12\tlandscape\tnc-tile+1\t"),
            1
        );
        assert_eq!((count(text, "hf\t"), count(text, "hh\t")), (11, 462));
        assert_eq!(count(text, "hh\tlandscape\t-\t"), 231);
        assert_eq!(count(text, "hh\tlandscape\tstill\t"), 231);
        assert_eq!(count(text, "hh\tlandscape\tstill\tcf-tile+2\t"), 21);
        for skip in Skip::ALL {
            assert!(
                text.contains(&format!("# halo skipped {} 0\n", skip.name())),
                "{text}"
            );
        }
        let control = "# halo control: 3 frames; bytes differ on 0; f64 over 1.5 levels on 0\n";
        assert!(text.contains(control) && text.contains("# halo table disagrees on 0\n"));
        assert!(text.contains("# halo measured 3 frames\n"), "{text}");
        assert_eq!((outcome.facts.len(), outcome.flickers.len()), (3, 1));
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
        assert_eq!(count(text, "h\t"), 44);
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
            assert_eq!(count(text, &format!("hh\t{block}\t")), 231, "{block}");
        }
        assert_eq!(count(text, "hh\t"), 4 * 231);
        assert_eq!(count(text, "hf\t"), 11);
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
        assert_eq!(count(&outcome.text, "h\t2\t12\t12\t0\tmoving\t"), 11);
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
        assert_eq!(count(&outcome.text, "h\t"), 11);
        assert!(
            outcome
                .text
                .contains("# halo measured-frame bound reached (1)\n")
        );
    }
}
