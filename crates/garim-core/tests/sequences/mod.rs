// SPDX-License-Identifier: GPL-3.0-or-later
//! Recorded synthetic sequences for the cover policy: named scenarios written
//! as data, a runner that feeds them through a policy and [`compose`], and a
//! ledger keyed by ground-truth identity that judges every output frame,
//! pixel by pixel.
//!
//! What a passing run shows: on every frame, the state the output frame
//! carries and the pixels `compose` let through keep covered each face that
//! the decided rules of ADR-0004 require covered, the frame is neutral where
//! those rules require it, and a face's box shows camera pixels only in the
//! two states that allow it (`NoPerson`, `FaceNotFound(ShowAsIs)`) or, under
//! `Covered` and `Holding`, for a face no rule requires covered. Those are
//! counted as residuals and each scenario states how many it expects: a face
//! never detected beside a detected one is decision 7's known gap (faces the
//! detector misses, or too small to detect, are not reliably covered; issue
//! #38, `docs/roadmap.md`). A face lost past the grace period is required
//! covered only if its track was confirmed (a run the tracker confirmed, or
//! confirmation taken over from a confirmed remembered face); the ledger
//! also checks the opposite direction, that an unconfirmed face kept apart
//! from every other face is not left covered (see the ledger).
//!
//! The margin setting's fidelity (how far each margin reaches) is proven by
//! the policy's unit tests; under each margin this suite checks only that the
//! face boxes the rules name are covered.
//!
//! What it does not show: anything about a real cover. The cover here,
//! [`RegionsOnlyCover`], is a stand-in that leaves the camera picture outside
//! the plan's regions and writes a marker inside them; a renderer's blur or
//! mosaic strength, its smoothing and its drawing are judged by the
//! renderer's own tests. The camera picture is uniform, so a pixel is "bare"
//! exactly when the cover left the camera's value there, and the pixel check
//! amounts to "each required face box lies inside the union of the regions
//! `push` clipped, in a frame `compose` accepted".
//!
//! Only the crate's public API is used, so the same sequences can later drive
//! the whole pipeline.

mod builder;
mod cover;
mod ledger;
pub mod scenarios;
pub mod wrong;

use std::collections::BTreeMap;
use std::time::Duration;

use garim_core::{
    CaptureGeneration, CaptureTime, Cover, CoverMargin, CoverPlan, CoverPolicy, FaceLostSetting,
    FaceTrack, Frame, FrameBuffer, FrameSize, OutputFrame, OutputLoan, PersonSignal, PixelFormat,
    PixelRect, PolicyConfig, PolicyInput, PolicyOutput, StageError, compose,
};

pub use builder::{Face, Refusal, Script, jitter, jittered};
pub use cover::{CAMERA, MARKER, NEUTRAL, RegionsOnlyCover, STAND_IN};
pub use ledger::{Ledger, Observed};

/// ADR-0004's grace period, restated from its decided value (500 ms, the
/// value `PolicyConfig::default` documents) rather than read from the code.
pub const GRACE_MS: u64 = 500;
/// The most tracks one frame may carry before it is neutral (decision 8).
pub const MAX_FACES: usize = 32;
/// Time between frames: 30 frames a second.
pub const FRAME_MS: u64 = 33;
/// The capture clock's reading at a sequence's first frame. Not zero, as a
/// clock counted from boot never is, so a time one grace period before the
/// first frame exists.
pub const CLOCK_START_MS: u64 = 10_000;

/// One step of a sequence.
#[derive(Debug)]
pub enum Step {
    /// A frame from the camera, with what inference reported for it.
    Frame(FrameStep),
    /// A device switch or size change: a new capture generation of this
    /// size.
    NewGeneration(FrameSize),
    /// A capture error that brings no frame: the caller resets the policy
    /// and sends the neutral frame.
    CaptureError,
    /// A capture timeout: no frame came in time from the same camera. The
    /// caller tells the policy of the silence and sends the neutral frame;
    /// the run goes on.
    CaptureSilence,
}

/// One frame of a sequence.
#[derive(Debug)]
pub struct FrameStep {
    /// Capture time, on the capture clock.
    pub at_ms: u64,
    /// Every face in the picture or known to the tracker, by identity.
    pub faces: Vec<FaceAt>,
    /// What the tracker hands the policy, unless `error` is set.
    pub tracks: Vec<FaceTrack>,
    /// The inference error of this frame, if inference failed.
    pub error: Option<StageError>,
    /// The person signal.
    pub person: PersonSignal,
    /// The face-lost setting in force.
    pub face_lost: FaceLostSetting,
    /// The margin in force.
    pub margin: CoverMargin,
    /// Faces the script declared "ended by a neighbour's detection" whose
    /// footprint a neighbour's detected box intersects on this frame.
    pub neighbour_hits: Vec<u32>,
}

/// One face on one frame, by its ground-truth identity.
#[derive(Clone, Copy, Debug)]
pub struct FaceAt {
    /// Ground-truth identity: the same person keeps it whatever the tracker
    /// calls them.
    pub who: u32,
    /// Where the face is, or `None` when it is outside the picture.
    pub truth: Option<PixelRect>,
    /// The box the detector reported, when it found the face on this frame.
    pub detected: Option<PixelRect>,
    /// The scripted track id the tracker reports for the face on this frame,
    /// detected or predicted; `None` with no report.
    pub track: Option<u32>,
    /// Whether that track is reported confirmed; `false` with no report.
    pub confirmed: bool,
}

/// A built, validated sequence.
#[derive(Debug)]
pub struct Sequence {
    /// The scenario's name, for failure messages.
    pub name: &'static str,
    /// Frame size of the first generation.
    pub size: FrameSize,
    /// The steps in capture order.
    pub steps: Vec<Step>,
}

/// What the runner drives: the real [`CoverPolicy`] or a deliberately wrong
/// stand-in, so the suite can show that it rejects a wrong policy. `frame`
/// is the frame `input` was stamped from, for a stand-in that needs a stamp
/// of another time.
pub trait Policy {
    /// Decides `input`'s frame into `plan`.
    fn update(&mut self, frame: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan);
    /// Back to start-up after a capture error.
    fn reset(&mut self, plan: &mut CoverPlan);
    /// A capture timeout: no frame came in time from the same camera.
    fn capture_silence(&mut self, plan: &mut CoverPlan);
}

impl Policy for CoverPolicy {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        CoverPolicy::update(self, input, &PolicyConfig::default(), plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        CoverPolicy::reset(self, plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        CoverPolicy::capture_silence(self, plan);
    }
}

/// What a run produced.
#[derive(Debug)]
pub struct Outcome {
    /// Each frame's capture time and the state its output frame carried.
    pub outputs: Vec<(u64, PolicyOutput)>,
    /// The ledger's first rejection, if any, with the step that drew it.
    pub rejection: Option<String>,
    /// Identities whose "ended by a neighbour" excuse the ledger applied,
    /// with the capture time it began.
    pub excuses_used: BTreeMap<u32, u64>,
    /// Each bare face under `Covered` or `Holding` that no rule required
    /// covered, as (identity, capture time) (see the ledger).
    pub residuals: Vec<(u32, u64)>,
}

impl Outcome {
    /// Whether some frame went out under `state`.
    pub fn reaches(&self, state: PolicyOutput) -> bool {
        self.outputs.iter().any(|(_, output)| *output == state)
    }

    /// Whether a frame within one grace period of the first went out
    /// `Covered`.
    pub fn covered_within_the_grace(&self) -> bool {
        let Some((first, _)) = self.outputs.first() else {
            return false;
        };
        self.outputs
            .iter()
            .any(|(at, output)| *at <= first + GRACE_MS && *output == PolicyOutput::Covered)
    }
}

/// The camera picture (uniform [`CAMERA`]) and the output slot of one size.
struct Pictures {
    camera: FrameBuffer,
    out: FrameBuffer,
}

impl Pictures {
    fn new(size: FrameSize) -> Pictures {
        let mut camera = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        let mut view = camera.frame_mut();
        for pixel in view.plane_mut().0.as_chunks_mut::<4>().0 {
            *pixel = [CAMERA, CAMERA, CAMERA, 0xFF];
        }
        let out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        Pictures { camera, out }
    }
}

fn time(ms: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_millis(ms))
}

/// Feeds `sequence` through `policy` and [`compose`] with `cover`, and judges
/// every output frame with a fresh [`Ledger`]. Runs to the end whatever the
/// ledger says, so the outputs are complete; the first rejection is kept.
pub fn run(sequence: &Sequence, policy: &mut dyn Policy, cover: &mut dyn Cover) -> Outcome {
    let config = PolicyConfig::default();
    let mut ledger = Ledger::new();
    let mut plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    let mut pictures = Pictures::new(sequence.size);
    let mut generation = CaptureGeneration::next();
    let mut number = 0;
    let mut outputs = Vec::new();
    let mut rejection = None;
    for (index, step) in sequence.steps.iter().enumerate() {
        let verdict = match step {
            Step::NewGeneration(size) => {
                generation = CaptureGeneration::next();
                number = 0;
                pictures = Pictures::new(*size);
                ledger.forget();
                Ok(())
            }
            Step::CaptureError => {
                policy.reset(&mut plan);
                let output = OutputFrame::neutral(OutputLoan::new(pictures.out.frame_mut()));
                ledger.judge_capture_error(&Observed::of(&output))
            }
            Step::CaptureSilence => {
                let stamp = plan.stamp();
                policy.capture_silence(&mut plan);
                let output = OutputFrame::neutral(OutputLoan::new(pictures.out.frame_mut()));
                let state = plan.policy();
                if state != PolicyOutput::Neutral || plan.stamp() != stamp {
                    Err(format!("a capture silence left the plan {state:?}"))
                } else {
                    ledger.judge_capture_silence(&Observed::of(&output))
                }
            }
            Step::Frame(frame_step) => {
                number += 1;
                let frame = pictures
                    .camera
                    .frame(generation, number, time(frame_step.at_ms));
                let input = PolicyInput {
                    stamp: frame.stamp(),
                    inference: frame_step.error.map_or(Ok(&frame_step.tracks), Err),
                    person: frame_step.person,
                    face_lost: frame_step.face_lost,
                    margin: frame_step.margin,
                };
                policy.update(frame, &input, &mut plan);
                let loan = OutputLoan::new(pictures.out.frame_mut());
                let output = compose(frame, &plan, &config, cover, loan);
                outputs.push((frame_step.at_ms, output.policy()));
                ledger
                    .judge(frame_step, &Observed::of(&output))
                    .map_err(|reason| {
                        format!(
                            "at {} ms under {:?} and {:?}: {reason}",
                            frame_step.at_ms, frame_step.face_lost, frame_step.margin
                        )
                    })
            }
        };
        if let (Err(reason), None) = (verdict, &rejection) {
            rejection = Some(format!("{}, step {index}: {reason}", sequence.name));
        }
    }
    Outcome {
        outputs,
        rejection,
        excuses_used: ledger.excuses_used().clone(),
        residuals: ledger.residuals().to_vec(),
    }
}
