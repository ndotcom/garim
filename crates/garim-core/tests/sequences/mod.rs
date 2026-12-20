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
//! Under the health-mask style (frames a script adds after
//! [`Script::mask_hold`]) the runner calls `observe`, answers the token's
//! landmark targets from the script's readiness marks, then `plan`; every
//! plan is also judged by a [`MaskLedger`], which checks the style's rules on
//! the plans themselves (draw choices, slots, the standing picture's
//! request and bounds). [`RegionsOnlyCover`] draws every plan's regions,
//! request or not, so the pixel ledger still judges each frame as covered.
//!
//! Only the crate's public API is used, so the same sequences can later drive
//! the whole pipeline.

mod builder;
mod cover;
mod ledger;
mod mask_ledger;
pub mod mask_scenarios;
pub mod scenarios;
pub mod wrong;

use std::collections::BTreeMap;
use std::time::Duration;

use garim_core::{
    CaptureGeneration, CaptureTime, Cover, CoverMargin, CoverPlan, CoverPolicy, Covering,
    FaceLostSetting, FaceTrack, Frame, FrameBuffer, FrameSize, LandmarkTarget, MaskReadiness,
    OutputFrame, OutputLoan, PersonSignal, PixelFormat, PixelRect, PolicyConfig, PolicyInput,
    PolicyOutput, Recovery, RegionDraw, Stage, StageError, TrackId, compose,
};

pub use builder::{Face, Landmarks, Refusal, Script, jitter, jittered};
pub use cover::{CAMERA, MARKER, NEUTRAL, RegionsOnlyCover, STAND_IN};
pub use ledger::{Ledger, Observed};
pub use mask_ledger::{MaskLedger, PlanSeen, RegionSeen};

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
    /// Whether the frame goes through the health-mask style's two phases.
    pub mask_hold: bool,
    /// What the landmark side answers, under the style.
    pub landmarks: Landmarks,
    /// The user's covering switch in force.
    pub covering: Covering,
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
    /// Whether a mask placed on this detection passes its checks (`ready`).
    pub ready: bool,
    /// Whether it passes the stricter check a mask needs to start.
    pub ready_to_start: bool,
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
    /// Decides `input`'s frame under the health-mask style, `landmarks`
    /// answering the landmark targets. A stand-in that knows nothing of the
    /// style plans as `update` does.
    fn plan_masked(
        &mut self,
        frame: Frame<'_>,
        input: &PolicyInput<'_>,
        landmarks: &dyn Fn([Option<TrackId>; 2]) -> Result<MaskReadiness, StageError>,
        plan: &mut CoverPlan,
    ) {
        let _ = landmarks;
        self.update(frame, input, plan);
    }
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

    fn plan_masked(
        &mut self,
        _: Frame<'_>,
        input: &PolicyInput<'_>,
        landmarks: &dyn Fn([Option<TrackId>; 2]) -> Result<MaskReadiness, StageError>,
        plan: &mut CoverPlan,
    ) {
        let config = PolicyConfig::default();
        let token = self.observe(input, &config, plan);
        let answer = landmarks(token.targets());
        token.plan(answer);
    }
}

/// The landmark side's answer for `step`'s targets: each listed track's
/// readiness as the script marked its detection; nothing, or an error, when
/// the script says so.
pub fn answer(
    step: &FrameStep,
    targets: [Option<TrackId>; 2],
) -> Result<MaskReadiness, StageError> {
    let entry = |listed: Option<TrackId>| {
        let track = listed?;
        let face = step
            .faces
            .iter()
            .find(|f| f.track == Some(track.0) && f.detected.is_some());
        Some(LandmarkTarget {
            track,
            ready: face.is_some_and(|f| f.ready),
            ready_to_start: face.is_some_and(|f| f.ready_to_start),
        })
    };
    match step.landmarks {
        Landmarks::Answer => Ok(MaskReadiness {
            targets: [entry(targets[0]), entry(targets[1])],
        }),
        Landmarks::Nothing => Ok(MaskReadiness {
            targets: [None, None],
        }),
        Landmarks::Error => Err(StageError {
            stage: Stage::Pose,
            recovery: Recovery::Retry,
        }),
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

/// What a run produced, with each frame's plan as the policy left it, in
/// capture order (for the health-mask style's scenarios).
#[derive(Debug)]
pub struct MaskOutcome {
    /// The run's outcome, as [`run`] gives it.
    pub outcome: Outcome,
    /// Each frame's plan.
    pub plans: Vec<PlanSeen>,
    /// Each bare face the candidate rule withheld at its first detection,
    /// as (identity, capture time) (see the ledger).
    pub withheld: Vec<(u32, u64)>,
    /// Each bare held face the candidate rule released, as (identity,
    /// capture time) (see the ledger).
    pub released: Vec<(u32, u64)>,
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

impl MaskOutcome {
    /// The plan of the frame captured `at_ms` after the sequence's start.
    pub fn plan_at(&self, at_ms: u64) -> &PlanSeen {
        let at = CLOCK_START_MS + at_ms;
        self.plans
            .iter()
            .find(|p| p.at_ms == at)
            .unwrap_or_else(|| panic!("no frame at {at_ms} ms"))
    }

    /// The times, after the sequence's start, of the frames whose plan
    /// asks to stand.
    pub fn stands(&self) -> Vec<u64> {
        let asking = self.plans.iter().filter(|p| p.stand.is_some());
        asking.map(|p| p.at_ms - CLOCK_START_MS).collect()
    }
}

impl PlanSeen {
    /// The draw of the first region of track `track`.
    pub fn draw_of(&self, track: u32) -> Option<RegionDraw> {
        let mut regions = self.regions.iter();
        let region = regions.find(|r| r.track == Some(TrackId(track)));
        region.map(|r| r.draw)
    }
}

/// What `plan` says, region by region.
fn seen(at_ms: u64, plan: &CoverPlan) -> PlanSeen {
    let regions = plan.regions().iter().map(|r| RegionSeen {
        rect: r.rect(),
        track: r.track(),
        detected: r.landmarks().is_some(),
        draw: r.draw(),
    });
    PlanSeen {
        at_ms,
        policy: plan.policy(),
        stand: plan.stand(),
        regions: regions.collect(),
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
/// every output frame with a fresh [`Ledger`], and every plan under the
/// health-mask style with a fresh [`MaskLedger`]. Runs to the end whatever
/// the ledgers say, so the outputs are complete; the first rejection is
/// kept.
pub fn run(sequence: &Sequence, policy: &mut dyn Policy, cover: &mut dyn Cover) -> Outcome {
    run_masked(sequence, policy, cover).outcome
}

/// As [`run`], with each frame's plan.
pub fn run_masked(
    sequence: &Sequence,
    policy: &mut dyn Policy,
    cover: &mut dyn Cover,
) -> MaskOutcome {
    let config = PolicyConfig::default();
    let mut ledger = Ledger::new();
    let mut masks = MaskLedger::new();
    let mut plans = Vec::new();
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
                masks.forget();
                Ok(())
            }
            Step::CaptureError => {
                policy.reset(&mut plan);
                masks.forget();
                let output = OutputFrame::neutral(OutputLoan::new(pictures.out.frame_mut()));
                ledger.judge_capture_error(&Observed::of(&output))
            }
            Step::CaptureSilence => {
                let stamp = plan.stamp();
                policy.capture_silence(&mut plan);
                masks.forget();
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
                    covering: frame_step.covering,
                };
                if frame_step.mask_hold {
                    let landmarks = |targets| answer(frame_step, targets);
                    policy.plan_masked(frame, &input, &landmarks, &mut plan);
                } else {
                    policy.update(frame, &input, &mut plan);
                }
                let planned = seen(frame_step.at_ms, &plan);
                let loan = OutputLoan::new(pictures.out.frame_mut());
                let output = compose(frame, &plan, &config, cover, loan);
                outputs.push((frame_step.at_ms, output.policy()));
                let judged = ledger.judge(frame_step, &Observed::of(&output));
                let judged = judged.and_then(|()| {
                    if !frame_step.mask_hold {
                        masks.forget();
                        return Ok(());
                    }
                    let confirmed = |who| ledger.may_be_confirmed(who);
                    let verdict = masks.judge(frame_step, &planned, &confirmed);
                    verdict.map_err(|why| format!("mask ledger: {why}"))
                });
                plans.push(planned);
                judged.map_err(|reason| {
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
    let outcome = Outcome {
        outputs,
        rejection,
        excuses_used: ledger.excuses_used().clone(),
        residuals: ledger.residuals().to_vec(),
    };
    MaskOutcome {
        outcome,
        plans,
        withheld: ledger.withheld().to_vec(),
        released: ledger.released().to_vec(),
    }
}
