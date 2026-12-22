// SPDX-License-Identifier: GPL-3.0-or-later
//! The offline pass over a run's records: every third kept step S (k = 0,
//! 3, 6, ...) and its successor (for the flicker pair) is paired with the
//! matte its frame was blended with and, when the pair holds, measured
//! under every candidate; the control ties the f64 TODAY to the product's
//! blur on every measured frame.

use super::blur::{Grid, Small, Up, channel, product_blur, today_bytes};
use super::lines::{Head, flicker_line, frame_line, histogram_lines};
use super::numbers::{Histograms, Measuring, flicker, numbers, resting};
use super::pairing::{Kept, Paired, Records, Skip, class_of};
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
        histograms: [[[[0; 65]; 7]; 3]; CANDIDATES.len()],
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
    /// Per candidate, pooled over the run.
    histograms: [Histograms; CANDIDATES.len()],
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
    class: &'static str,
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
        let head = Head {
            sequence: self.steps[paired.step].sequence,
            clip: paired.clip,
            matte_clip: paired.matte_clip,
            age: paired.age,
            class: done.class,
        };
        let shot = Shot {
            clip: paired.clip,
            step: paired.step,
            matte: paired.matte,
        };
        let mut facts = Facts {
            shot,
            leak48: 0.0,
            thin: [None; 8],
            lost: [None; 8],
        };
        let m = Measuring {
            grid: &self.grid,
            up: &self.up,
            weights: &done.weights,
            person: &done.person,
        };
        for (c, candidate) in CANDIDATES.iter().enumerate() {
            let numbers = numbers(&m, candidate, &done.colour[c], &mut self.histograms[c]);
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
        if second.class != "still" || a.kind != b.kind {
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
        let mut mean = [None; 8];
        for (c, candidate) in CANDIDATES.iter().enumerate() {
            let pair = (&first.colour[c], &second.colour[c]);
            let (sum, count) = flicker(&self.grid, &self.up, &mask, pair);
            self.outcome
                .text
                .push_str(&flicker_line(ends, candidate.name, (sum, count)));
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
        for (candidate, histograms) in CANDIDATES.iter().zip(&self.histograms) {
            text.push_str(&histogram_lines(candidate.name, histograms));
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

    use super::*;

    /// A landscape step whose raw p steps at texel 128 and whose matte is
    /// 0 up to texel 128 and 255 after (the chain's for that step).
    fn step(sequence: u64) -> Kept {
        let kind = SegmenterKind::Landscape;
        let column = |n: usize| n % kind.width();
        Kept {
            sequence,
            kind,
            p: (0..kind.len())
                .map(|n| f32::from(u8::from(column(n) >= 128)))
                .collect(),
            alpha: (0..kind.len())
                .map(|n| if column(n) <= 128 { 0 } else { 255 })
                .collect(),
        }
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
    /// steps 0, 1 (a still pair) and 3 are measured: 24 `h` lines, 8 `hf`,
    /// 8 x 21 `hh`; nothing skipped; the control holds on all three.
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
        assert_eq!(count(text, "h\t"), 24, "{text}");
        assert_eq!((count(text, "hf\t"), count(text, "hh\t")), (8, 168));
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
        assert_eq!(count(&outcome.text, "h\t"), 8);
        assert!(
            outcome
                .text
                .contains("# halo measured-frame bound reached (1)\n")
        );
    }
}
