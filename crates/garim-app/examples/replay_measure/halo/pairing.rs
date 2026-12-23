// SPDX-License-Identifier: GPL-3.0-or-later
//! The pairs are the product's: a kept matte step S is measured against
//! the matte M the product blended S's own frame with (the last blend the
//! output recorded for that frame), found through the clip index each
//! detected frame's corner tag gave. Every step left out is counted under
//! its own name.

use std::collections::HashMap;

use garim_vision::SegmenterKind;

/// One matte step, kept by the step hook.
pub(super) struct Kept {
    pub(super) sequence: u64,
    pub(super) kind: SegmenterKind,
    /// The model's raw probabilities, the kind's length.
    pub(super) p: Vec<f32>,
    /// The chain's matte, the kind's length.
    pub(super) alpha: Vec<u8>,
}

/// Why a step was not measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Skip {
    /// No detected frame of this sequence read a clip index.
    NoClipIndex,
    /// The output recorded no sent blend of this frame.
    NoBlendRecorded,
    /// The matte the frame was blended with is not among the kept steps.
    MatteStepNotKept,
    /// The matte's own frame read no clip index (the run-to-run key).
    MatteHasNoClipIndex,
    /// The report has no row planned for the clip frame.
    NoRow,
    /// The clip frame's row was planned face-not-found with the strong
    /// blur: the person layer is blurred too, no sharp person stands.
    FaceNotFoundBlur,
    /// S and M are of different models.
    KindsDiffer,
    /// The clip frame's file did not read.
    FrameUnreadable,
    /// A kept plane is not its model's size (the hook hands the kind's
    /// length, so this stays 0).
    MatteSizeMismatch,
    /// The product's export refused the frame (`tile_weights` gave no
    /// weights or `weighted_backdrop` an error): no candidate is measured.
    ExportRefused,
    /// The product's tile weights are not of the tool's grid.
    GridMismatch,
}

impl Skip {
    /// Every skip, in the order of the enum (its index into a count).
    pub(super) const ALL: [Skip; 11] = [
        Skip::NoClipIndex,
        Skip::NoBlendRecorded,
        Skip::MatteStepNotKept,
        Skip::MatteHasNoClipIndex,
        Skip::NoRow,
        Skip::FaceNotFoundBlur,
        Skip::KindsDiffer,
        Skip::FrameUnreadable,
        Skip::MatteSizeMismatch,
        Skip::ExportRefused,
        Skip::GridMismatch,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Skip::NoClipIndex => "no-clip-index",
            Skip::NoBlendRecorded => "no-blend-recorded",
            Skip::MatteStepNotKept => "matte-step-not-kept",
            Skip::MatteHasNoClipIndex => "matte-frame-no-clip-index",
            Skip::NoRow => "no-row",
            Skip::FaceNotFoundBlur => "face-not-found-blur",
            Skip::KindsDiffer => "kinds-differ",
            Skip::FrameUnreadable => "frame-unreadable",
            Skip::MatteSizeMismatch => "matte-size-mismatch",
            Skip::ExportRefused => "export-refused",
            Skip::GridMismatch => "grid-mismatch",
        }
    }
}

/// A step paired with the matte its frame was blended with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Paired {
    /// Index of S among the kept steps.
    pub(super) step: usize,
    /// Index of M among the kept steps.
    pub(super) matte: usize,
    pub(super) clip: u32,
    pub(super) matte_clip: u32,
    /// `S.sequence - M.sequence`, in frames.
    pub(super) age: u64,
}

/// The run's records, indexed for the pairing.
pub(super) struct Records {
    step_of: HashMap<u64, usize>,
    clip_of: HashMap<u64, u32>,
    blend_of: HashMap<u64, u64>,
    policy_of: HashMap<u32, String>,
}

impl Records {
    /// From the kept steps, the blends `(frame, matte)` and the frames
    /// `(sequence, clip index)` in the order recorded (a later entry of the
    /// same sequence wins), and the report's text.
    pub(super) fn new(
        steps: &[Kept],
        blends: &[(u64, u64)],
        frames: &[(u64, u32)],
        report: &str,
    ) -> Records {
        Records {
            step_of: steps
                .iter()
                .enumerate()
                .map(|(k, step)| (step.sequence, k))
                .collect(),
            clip_of: frames.iter().copied().collect(),
            blend_of: blends.iter().copied().collect(),
            policy_of: first_planned_rows(report),
        }
    }

    /// The pair of kept step `k`, or why there is none.
    pub(super) fn paired(&self, steps: &[Kept], k: usize) -> Result<Paired, Skip> {
        let step = &steps[k];
        let clip = *self.clip_of.get(&step.sequence).ok_or(Skip::NoClipIndex)?;
        let matte_sequence = *self
            .blend_of
            .get(&step.sequence)
            .ok_or(Skip::NoBlendRecorded)?;
        let matte = *self
            .step_of
            .get(&matte_sequence)
            .ok_or(Skip::MatteStepNotKept)?;
        let matte_clip = *self
            .clip_of
            .get(&matte_sequence)
            .ok_or(Skip::MatteHasNoClipIndex)?;
        let policy = self.policy_of.get(&clip).ok_or(Skip::NoRow)?;
        if policy == "face-not-found/blur" {
            return Err(Skip::FaceNotFoundBlur);
        }
        if steps[matte].kind != step.kind {
            return Err(Skip::KindsDiffer);
        }
        Ok(Paired {
            step: k,
            matte,
            clip,
            matte_clip,
            age: step.sequence.saturating_sub(matte_sequence),
        })
    }
}

/// The policy of the first report row planned for each clip frame: the
/// row of that frame's own first composition. A row is a line whose first
/// field is a send number; its policy is the fourth field and the clip
/// frame its plan was for the eighth (`rows.rs`'s columns line; the field
/// `edge::planned_frame_at` read on the branch `measure/matte-bounds`).
fn first_planned_rows(report: &str) -> HashMap<u32, String> {
    let mut first = HashMap::new();
    for line in report.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.first().is_none_or(|f| f.parse::<u64>().is_err()) {
            continue;
        }
        let planned = fields.get(7).and_then(|f| f.parse::<u32>().ok());
        if let (Some(planned), Some(policy)) = (planned, fields.get(3)) {
            first.entry(planned).or_insert_with(|| (*policy).to_owned());
        }
    }
    first
}

/// How many frames have blends recorded with two different mattes.
pub(super) fn composed_with_two_mattes(blends: &[(u64, u64)]) -> u64 {
    let mut mattes: HashMap<u64, Vec<u64>> = HashMap::new();
    for &(frame, matte) in blends {
        let seen = mattes.entry(frame).or_default();
        if !seen.contains(&matte) {
            seen.push(matte);
        }
    }
    mattes.values().filter(|seen| seen.len() > 1).count() as u64
}

/// A step's class against the step before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Motion {
    /// Raw p crossed 0.5 at under 0.1 % of the texels.
    Still,
    /// Raw p crossed 0.5 at 0.1 % of the texels or more.
    Moving,
    /// No step before of the same model: a run's first step, or the first
    /// after the model changed; neither at rest nor moving.
    First,
}

impl Motion {
    /// Every class, in the order of the enum.
    pub(super) const ALL: [Motion; 3] = [Motion::Still, Motion::Moving, Motion::First];

    /// The word the lines print.
    pub(super) fn name(self) -> &'static str {
        match self {
            Motion::Still => "still",
            Motion::Moving => "moving",
            Motion::First => "-",
        }
    }
}

/// A step's class against the step before (`step1::class_of` on the
/// branch `measure/matte-bounds`): moving when raw p crossed 0.5 at 0.1 %
/// of the texels or more, else still; [`Motion::First`] with no step
/// before or one of another length (another model).
pub(super) fn class_of(p: &[f32], previous: Option<&[f32]>) -> Motion {
    let Some(before) = previous.filter(|b| b.len() == p.len()) else {
        return Motion::First;
    };
    let crossed = p
        .iter()
        .zip(before)
        .filter(|&(&now, &was)| (now >= 0.5) != (was >= 0.5))
        .count();
    if crossed as f64 >= 0.001 * p.len() as f64 {
        Motion::Moving
    } else {
        Motion::Still
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(sequence: u64, kind: SegmenterKind) -> Kept {
        Kept {
            sequence,
            kind,
            p: Vec::new(),
            alpha: Vec::new(),
        }
    }

    /// A report row as `rows.rs` prints it: send, seen_ms, kind, policy,
    /// fallback, tag, age_ms, planned, then more columns.
    fn row(send: u32, policy: &str, planned: u32) -> String {
        format!(
            "{send}\t1.0\tlive\t{policy}\t-\t{planned}\t2.0\t{planned}\t4\t0\t1\t-\t-\tno\tno\t-\t-\n"
        )
    }

    #[test]
    fn the_pairing_takes_the_last_offered_matte_and_counts_what_it_leaves_out() {
        use SegmenterKind::{Landscape, Multiclass};
        let kinds = [
            (10, Landscape),
            (11, Landscape),
            (12, Landscape),
            (13, Landscape),
            (14, Landscape),
            (15, Multiclass),
            (16, Landscape),
            (17, Landscape),
            (18, Landscape),
            (19, Landscape),
        ];
        let steps: Vec<Kept> = kinds.iter().map(|&(s, k)| kept(s, k)).collect();
        let frames = [
            (10, 100),
            (11, 101),
            (12, 999),
            (12, 102),
            (13, 103),
            (15, 105),
            (16, 106),
            (17, 107),
            (18, 108),
            (19, 109),
        ];
        let blends = [
            (10, 10),
            (11, 10),
            (11, 11),
            (12, 9),
            (13, 13),
            (15, 15),
            (16, 15),
            (18, 18),
            (19, 14),
        ];
        let mut report = String::from("# columns: send seen_ms kind policy\n");
        for (send, (policy, planned)) in [
            ("covered", 100),
            ("covered", 101),
            ("face-not-found/blur", 101),
            ("holding", 102),
            ("face-not-found/blur", 103),
            ("covered", 105),
            ("covered", 106),
            ("covered", 107),
            ("covered", 109),
        ]
        .into_iter()
        .enumerate()
        {
            report.push_str(&row(send as u32, policy, planned));
        }
        let records = Records::new(&steps, &blends, &frames, &report);
        let pair = |step, matte, clip, matte_clip, age| {
            Ok(Paired {
                step,
                matte,
                clip,
                matte_clip,
                age,
            })
        };
        let expected = [
            pair(0, 0, 100, 100, 0),
            pair(1, 1, 101, 101, 0),
            Err(Skip::MatteStepNotKept),
            Err(Skip::FaceNotFoundBlur),
            Err(Skip::NoClipIndex),
            pair(5, 5, 105, 105, 0),
            Err(Skip::KindsDiffer),
            Err(Skip::NoBlendRecorded),
            Err(Skip::NoRow),
            Err(Skip::MatteHasNoClipIndex),
        ];
        for (k, want) in expected.into_iter().enumerate() {
            assert_eq!(records.paired(&steps, k), want, "step {k}");
        }
        assert_eq!(composed_with_two_mattes(&blends), 1);
    }

    /// The run-to-run key is (S's clip index, M's clip index): a paired
    /// step's matte carries its own clip index, not S's, when they differ.
    #[test]
    fn a_kept_steps_sequence_has_a_clip_index() {
        let steps = [
            kept(20, SegmenterKind::Landscape),
            kept(22, SegmenterKind::Landscape),
        ];
        let frames = [(20, 200), (22, 203)];
        let report = row(0, "covered", 203);
        let records = Records::new(&steps, &[(22, 20)], &frames, &report);
        let paired = records.paired(&steps, 1).unwrap();
        assert_eq!((paired.clip, paired.matte_clip, paired.age), (203, 200, 2));
    }

    /// Of 2000 texels, one crossing 0.5 (0.05 %) is still, two (0.1 %)
    /// moving; 0.5 itself counts as above. No step before, or one of
    /// another length: `-`.
    #[test]
    fn the_class_of_a_step() {
        let before = vec![0.4f32; 2000];
        let mut one = before.clone();
        one[7] = 0.5;
        let mut two = one.clone();
        two[1999] = 0.9;
        assert_eq!(class_of(&before, Some(&before)), Motion::Still);
        assert_eq!(class_of(&one, Some(&before)), Motion::Still);
        assert_eq!(class_of(&two, Some(&before)), Motion::Moving);
        assert_eq!(class_of(&two, None), Motion::First);
        assert_eq!(class_of(&two, Some(&before[..1000])), Motion::First);
        let names = Motion::ALL.map(Motion::name);
        assert_eq!(names, ["still", "moving", "-"]);
    }
}
