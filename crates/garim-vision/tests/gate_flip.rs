// SPDX-License-Identifier: GPL-3.0-or-later
//! The gate's verdicts through the cover policy's health-mask hold: a face
//! whose five-point error hovers between the start and keep bounds keeps a
//! mask it has, and once refused is not masked again until it meets the
//! start test. The verdicts are `mask_ready`'s own, on a plausible face
//! (`hooks::plausible_face`) whose landmarks are moved against its
//! detection; the policy is `garim-core`'s `observe` and `plan`. No model
//! runs and nothing is kept between the gate's calls: the hysteresis is the
//! policy's, the band is the gate's.

#![expect(clippy::unwrap_used, reason = "test setup")]

use std::time::Duration;

use garim_core::test_support::fixed_generation;
use garim_core::{
    CaptureTime, CoverMargin, CoverPlan, CoverPolicy, Covering, FaceLostSetting, FaceTrack,
    FrameBuffer, FrameSize, LandmarkTarget, MESH_POINTS, MaskReadiness, MeshPoint, PersonSignal,
    PixelFormat, PolicyConfig, PolicyInput, RegionDraw, TrackId,
};
use garim_vision::hooks::{FaceSpec, eye_distances, plausible_face};
use garim_vision::{five_point_error, mask_ready};

/// Frames 100 ms apart, as the in-sample clips' rate.
const STEP_MS: u64 = 100;

type Points = [MeshPoint; MESH_POINTS];

/// One face's frames through the policy, answered by the real gate.
struct Run {
    size: FrameSize,
    buffer: FrameBuffer,
    policy: CoverPolicy,
    plan: CoverPlan,
    config: PolicyConfig,
    face: FaceTrack,
    sequence: u64,
}

impl Run {
    fn new(size: FrameSize, face: FaceTrack) -> Run {
        Run {
            size,
            buffer: FrameBuffer::new(PixelFormat::Bgra8, size).unwrap(),
            policy: CoverPolicy::new(),
            plan: CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS),
            config: PolicyConfig::default(),
            face,
            sequence: 0,
        }
    }

    /// One frame with the face's landmarks at `points`: observes it, asks
    /// `mask_ready` for every listed target, plans it, and returns how the
    /// face is drawn and whether it was a landmark target.
    fn frame(&mut self, points: &Points) -> (RegionDraw, bool) {
        self.sequence += 1;
        let time = CaptureTime::from_duration(Duration::from_millis(self.sequence * STEP_MS));
        let stamp = self
            .buffer
            .frame(fixed_generation(1), self.sequence, time)
            .stamp();
        let tracks = [self.face];
        let input = PolicyInput {
            stamp,
            inference: Ok(&tracks),
            person: PersonSignal::Unknown,
            face_lost: FaceLostSetting::default(),
            margin: CoverMargin::default(),
            covering: Covering::On,
            unreported_low: false,
        };
        let token = self.policy.observe(&input, &self.config, &mut self.plan);
        let targets = token.targets();
        let asked = targets.contains(&Some(self.face.id()));
        let verdict = mask_ready(&self.face, points, self.size);
        let answer = targets.map(|target| {
            target.map(|track| LandmarkTarget {
                track,
                ready: verdict.ready,
                ready_to_start: verdict.ready_to_start,
            })
        });
        token.plan(Ok(MaskReadiness { targets: answer }));
        let draw = self
            .plan
            .regions()
            .iter()
            .find(|r| r.track() == Some(TrackId(1)))
            .map(|r| r.draw())
            .unwrap();
        (draw, asked)
    }

    /// `frames` frames at `points`, each drawn as `expected`.
    fn hold(&mut self, frames: usize, points: &Points, expected: Drawn, phase: &str) {
        for n in 0..frames {
            let (draw, _) = self.frame(points);
            assert_eq!(Drawn::of(draw), expected, "{phase}, frame {n}");
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Drawn {
    Masked,
    Blurred,
}

impl Drawn {
    fn of(draw: RegionDraw) -> Drawn {
        match draw {
            RegionDraw::Mask(_) => Drawn::Masked,
            RegionDraw::Blur => Drawn::Blurred,
            other => panic!("not a draw of the health-mask style: {other:?}"),
        }
    }
}

fn moved(points: &Points, dx: f32) -> Points {
    points.map(|p| MeshPoint { x: p.x + dx, ..p })
}

#[test]
fn a_face_at_the_keep_threshold_does_not_flip_once_refused() {
    let size = FrameSize::new(1280, 720).unwrap();
    let spec = FaceSpec {
        yaw: 0.0,
        pitch: 0.0,
        roll: 0.0,
        centre: [640.0, 360.0],
        eye_distance: 60.0,
    };
    let (good, face) = plausible_face(spec, size).unwrap();
    let (d_det, d_lm) = eye_distances(&face, &good).unwrap();
    let n = d_det.min(d_lm);
    // Between the bounds (kept, not started) and beyond the keep bound,
    // checked here against the measure so that a changed face fails first.
    let hovering = moved(&good, 0.38 * n);
    let refused = moved(&good, 0.55 * n);
    let verdicts = [&good, &hovering, &refused].map(|p| mask_ready(&face, p, size));
    let facts = verdicts.map(|v| (v.ready, v.ready_to_start));
    assert_eq!(facts, [(true, true), (true, false), (false, false)]);
    let hover_error = five_point_error(&face, &hovering).unwrap();

    let mut run = Run::new(size, face);
    // The start-up window (one grace period, 500 ms) passes and the face
    // starts within 1.5 s; then it stays masked.
    let started = (0..15).any(|_| Drawn::of(run.frame(&good).0) == Drawn::Masked);
    assert!(started, "never masked in 1.5 s");
    run.hold(5, &good, Drawn::Masked, "started");
    // Hovering between the bounds: the mask it has stays on.
    run.hold(20, &hovering, Drawn::Masked, "kept while hovering");
    // One refusal: blurred.
    run.hold(1, &refused, Drawn::Blurred, "refused");
    // Back between the bounds for 3 s: the gate is asked about the face on
    // every frame, answers "keep but not start", and the face is never
    // masked, because once refused it needs the start test.
    let mut asked_after_refusal = 0;
    for n in 0..30 {
        let (draw, asked) = run.frame(&hovering);
        assert_eq!(
            Drawn::of(draw),
            Drawn::Blurred,
            "hovering after the refusal, frame {n}, error {hover_error}"
        );
        asked_after_refusal += usize::from(asked);
    }
    assert_eq!(asked_after_refusal, 30, "asked on every frame");
    // It meets the start test: masked again.
    let (draw, asked) = run.frame(&good);
    assert!(asked);
    assert_eq!(Drawn::of(draw), Drawn::Masked, "started again");
}
