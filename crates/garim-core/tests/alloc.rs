// SPDX-License-Identifier: GPL-3.0-or-later
//! `CoverPolicy::update`, `capture_silence` and `reset` allocate nothing
//! once the policy and a plan of `CoverPolicy::MAX_REGIONS` capacity exist,
//! from the first frame on, over a script that takes every branch of
//! `update`'s rows: E1, a tracker error's window, T1, G1 with no run and
//! with a run (once from a tracker error), C1 for too many tracks and for a
//! repeated id, C2, a fitting frame inside the neutral window, each output
//! of `decide` (`FaceNotFound` under each face-lost setting), `fill` with
//! detected, held and remembered regions and its empty-plan fallback, an
//! unconfirmed record freed past its grace with its stale prediction
//! forgotten, a track that inherits confirmation, the inherited table read
//! for a prediction and an unreported id dropped from it, and
//! `capture_silence` and `reset` each of a begun and of a never-begun plan.
//! A face that does not count (ADR-0004's second amendment of 2026-12-20),
//! detected and missed, the exemption closed, and a track inheriting from
//! a held record allocate nothing either, through `update` and through
//! the health-mask style.
//! `compose` allocates nothing for a `Covered` plan it applies or a
//! `Neutral` plan it refuses, nor `compose_with_matte` handing a cover a
//! matte that was made before counting.
//!
//! The health-mask style's two phases (`observe`, then `Observed::plan`)
//! allocate nothing either, over a script through each of their branches:
//! a fresh hold, a slot given and a mask trusted, a stand begun and held by
//! its minimum, a live plan after the bound with a face blurred into its
//! dwell, a candidate rotated, a frame phase one finds neutral, a landmark
//! error, a dropped token, a plan left with no region, a face-lost frame,
//! and `update` clearing the hold. Every observed frame feeds the scene
//! light one usable and one non-finite sample (`Observed::feed_light`), so
//! its first contribution, its mean, a frame whose time went back and a new
//! generation's clearing are counted too.
//!
//! A small counting allocator local to this test binary (the test-only
//! exception in `rust.md`) counts the allocations and reallocations made on
//! this thread while it is armed. Every input is built before counting
//! starts, so only the code under test is counted.

#![expect(
    clippy::unwrap_used,
    reason = "setup helpers outside #[test] functions; a failed setup fails the test"
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use garim_core::test_support::{FakeCover, fixed_generation};
use garim_core::{
    CaptureTime, Cover, CoverInput, CoverMargin, CoverPlan, CoverPolicy, Covering, FaceLandmarks,
    FaceLostSetting, FacePose, FaceTrack, Fallback, FrameBuffer, FrameMut, FrameSize, FrameStamp,
    LandmarkPoint, LandmarkTarget, LightSample, MaskReadiness, Matte, Observation, OutputLoan,
    PersonSignal, PixelFormat, PixelRect, PolicyConfig, PolicyInput, PolicyOutput, Recovery, Stage,
    StageError, TrackId, compose, compose_with_matte,
};

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
static REALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    // `const` initialisation with no destructor: reading it never allocates.
    static ARMED: Cell<bool> = const { Cell::new(false) };
}

/// Counts every allocation and reallocation made on an armed thread.
struct Counting;

fn count(counter: &AtomicUsize) {
    if ARMED.with(Cell::get) {
        counter.fetch_add(1, Ordering::Relaxed);
    }
}

// SAFETY: every method forwards to `System` with the caller's arguments
// unchanged, so `System`'s contract is this allocator's; the counting
// touches only atomics and a const thread-local, none of which allocates or
// frees.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(&ALLOCATIONS);
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(&ALLOCATIONS);
        // SAFETY: the caller upholds `GlobalAlloc::alloc_zeroed`'s contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count(&REALLOCATIONS);
        // SAFETY: the caller upholds `GlobalAlloc::realloc`'s contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller upholds `GlobalAlloc::dealloc`'s contract.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// (allocations, reallocations) made by `work` on this thread.
fn allocations_in(work: impl FnOnce()) -> (usize, usize) {
    let before = (
        ALLOCATIONS.load(Ordering::Relaxed),
        REALLOCATIONS.load(Ordering::Relaxed),
    );
    ARMED.with(|armed| armed.set(true));
    work();
    ARMED.with(|armed| armed.set(false));
    (
        ALLOCATIONS.load(Ordering::Relaxed) - before.0,
        REALLOCATIONS.load(Ordering::Relaxed) - before.1,
    )
}

fn at(millis: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_millis(millis))
}

fn frame_720p() -> FrameBuffer {
    let size = FrameSize::new(1280, 720).unwrap();
    FrameBuffer::new(PixelFormat::Bgra8, size).unwrap()
}

fn detected(id: u32, x: i32, y: i32) -> FaceTrack {
    let point = LandmarkPoint { x, y };
    let landmarks = FaceLandmarks {
        right_eye: point,
        left_eye: point,
        nose_tip: point,
        mouth_right: point,
        mouth_left: point,
    };
    let rect = PixelRect {
        x,
        y,
        width: 20,
        height: 20,
    };
    FaceTrack::new(TrackId(id), rect, 0.9, Observation::Detected(landmarks)).unwrap()
}

/// A 20x20 face the tracker has not confirmed, predicted `lost_ms` after
/// its last detection.
fn predicted_unconfirmed(id: u32, x: i32, y: i32, lost_ms: u64) -> FaceTrack {
    let rect = detected(id, x, y).rect();
    let lost_for = Duration::from_millis(lost_ms);
    let observation = Observation::Predicted { lost_for };
    let track = FaceTrack::new(TrackId(id), rect, 0.5, observation).unwrap();
    track.with_confirmed(false)
}

/// 32 detected 20x20 faces with ids from `first_id`, on an 8x4 grid of
/// 80 px pitch starting at row `top`. A face's held region reaches at most
/// 22 px beyond its box under `Generous`, so no face of one grid touches the
/// region of another face, and grids 360 px apart never touch.
fn grid(first_id: u32, top: i32) -> Vec<FaceTrack> {
    (0..32u32)
        .map(|i| {
            let (column, row) = ((i % 8) as i32, (i / 8) as i32);
            detected(first_id + i, 30 + 80 * column, top + 80 * row)
        })
        .collect()
}

const DETECT_ERROR: StageError = StageError {
    stage: Stage::Detect,
    recovery: Recovery::Retry,
};

const TRACK_ERROR: StageError = StageError {
    stage: Stage::Track,
    recovery: Recovery::Retry,
};

/// One scripted frame and what the policy must give for it: the output and
/// the number of regions in the plan. Several rows give `Neutral` with no
/// region, so these alone do not show which row a step took; the comment on
/// each step in the script names the row and why the steps before it lead
/// there.
struct Step<'a> {
    stamp: FrameStamp,
    inference: Result<&'a [FaceTrack], StageError>,
    person: PersonSignal,
    face_lost: FaceLostSetting,
    expect: (PolicyOutput, usize),
}

fn step<'a>(
    stamp: FrameStamp,
    inference: Result<&'a [FaceTrack], StageError>,
    expect: (PolicyOutput, usize),
) -> Step<'a> {
    Step {
        stamp,
        inference,
        person: PersonSignal::Unknown,
        face_lost: FaceLostSetting::StrongBlur,
        expect,
    }
}

#[test]
fn the_counter_sees_an_allocation() {
    let counted = allocations_in(|| drop(black_box(Box::new(7_u64))));
    assert_eq!(counted, (1, 0));
}

#[test]
fn policy_update_silence_and_reset_allocate_nothing_after_construction() {
    use FaceLostSetting::{ShowAsIs, StrongBlur, WholeFrameCover};
    use PolicyOutput::{Covered, FaceNotFound, Holding, Neutral, NoPerson};
    const SOLID: FaceLostSetting = WholeFrameCover;

    let buffer = frame_720p();
    let stamp = |generation: u64, millis: u64| {
        let generation = fixed_generation(generation);
        buffer.frame(generation, millis, at(millis)).stamp()
    };
    let one = [detected(1, 30, 30)];
    let grid_a = grid(1, 30);
    let grid_b = grid(101, 390);
    // Grid B with its last face replaced by a newcomer far from every
    // region.
    let mut newcomer = grid_b.clone();
    newcomer[31] = detected(200, 1000, 600);
    let mut thirty_three = grid_b.clone();
    thirty_three.push(detected(200, 1000, 600));
    let repeated = [grid_b[0], grid_b[0]];
    let outside = [detected(300, 5000, 5000)];
    // Generation 5: unconfirmed track 400 beside confirmed 401, 402 and
    // 405, every pair far apart.
    let gen5_start = [
        detected(400, 30, 30).with_confirmed(false),
        detected(401, 1000, 600),
        detected(402, 500, 300),
        detected(405, 800, 100),
    ];
    let gen5_stale = [
        predicted_unconfirmed(400, 30, 30, 600),
        detected(401, 1000, 600),
    ];
    let gen5_inherit = [
        detected(403, 500, 300).with_confirmed(false),
        detected(404, 800, 100).with_confirmed(false),
        detected(401, 1000, 600),
    ];
    let gen5_predicted = [
        predicted_unconfirmed(403, 500, 300, 33),
        detected(401, 1000, 600),
    ];
    // Rows as `CoverPolicy`'s documentation names them, with the default
    // grace period of 500 ms; times in ms.
    let steps = [
        // Generation 1's first frame (G1 with no run yet), nothing detected:
        // inside its start-up window, so `decide` gives `Neutral`.
        step(stamp(1, 0), Ok(&[]), (Neutral, 0)),
        // Same generation, time accepted; one detection takes a new record.
        step(stamp(1, 33), Ok(&one), (Covered, 1)),
        // 32 detected: id 1 keeps its record, 31 take new ones.
        step(stamp(1, 66), Ok(&grid_a), (Covered, 32)),
        // Nothing detected 34 ms after the last detection: all 32 held.
        step(stamp(1, 100), Ok(&[]), (Holding, 32)),
        // 634 ms after it all 32 are remembered, none is detected or held,
        // and start-up (until 500) is over, so the face-lost setting
        // decides: once per setting, then `Absent` gives `NoPerson`.
        step(stamp(1, 700), Ok(&[]), (FaceNotFound(StrongBlur), 0)),
        Step {
            face_lost: SOLID,
            ..step(stamp(1, 733), Ok(&[]), (FaceNotFound(SOLID), 0))
        },
        Step {
            face_lost: ShowAsIs,
            ..step(stamp(1, 766), Ok(&[]), (FaceNotFound(ShowAsIs), 0))
        },
        Step {
            person: PersonSignal::Absent,
            ..step(stamp(1, 800), Ok(&[]), (NoPerson, 0))
        },
        // Grid B, clear of grid A's remembered regions: 32 detected regions
        // beside 32 remembered ones, and all 64 records are taken.
        step(stamp(1, 833), Ok(&grid_b), (Covered, 64)),
        // The newcomer finds no free record (C2): refused, and the neutral
        // window runs until 1366.
        step(stamp(1, 866), Ok(&newcomer), (Neutral, 0)),
        // Grid B again fits (every track keeps its record), but lies in the
        // window.
        step(stamp(1, 900), Ok(&grid_b), (Neutral, 0)),
        // 33 tracks (C1), then a repeated id (C1).
        step(stamp(1, 933), Ok(&thirty_three), (Neutral, 0)),
        step(stamp(1, 966), Ok(&repeated), (Neutral, 0)),
        // An inference error (E1).
        step(stamp(1, 1000), Err(DETECT_ERROR), (Neutral, 0)),
        // A tracker error at the same time: it passes T1 and opens the
        // window.
        step(stamp(1, 1000), Err(TRACK_ERROR), (Neutral, 0)),
        // Earlier than the last accepted time, 1000, in the same generation
        // (T1).
        step(stamp(1, 10), Ok(&one), (Neutral, 0)),
        // Generation 2 (G1 from a run) forgets every record and ends the
        // window; its first frame, with nothing detected, is in start-up.
        step(stamp(2, 2000), Ok(&[]), (Neutral, 0)),
        // A detection ends the start-up wait.
        step(stamp(2, 2033), Ok(&one), (Covered, 1)),
        // Generation 3: a face detected wholly outside the frame. `decide`
        // gives `Covered`, the region is clipped away, and `fill` turns the
        // empty plan to `Neutral` (R10).
        step(stamp(3, 3000), Ok(&outside), (Neutral, 0)),
        // Generation 4 opens with a tracker error (G1 from a run, the window
        // opened), and its first frame with tracks lies in that window.
        step(stamp(4, 4000), Err(TRACK_ERROR), (Neutral, 0)),
        step(stamp(4, 4033), Ok(&one), (Neutral, 0)),
        // Past the window: covered.
        step(stamp(4, 4600), Ok(&one), (Covered, 1)),
        // Generation 5: an unconfirmed detection beside confirmed ones.
        step(stamp(5, 5000), Ok(&gen5_start), (Covered, 4)),
        // Past the grace: 400's record is freed and its stale prediction
        // makes none; 402 and 405 are remembered beside detected 401.
        step(stamp(5, 5600), Ok(&gen5_stale), (Covered, 3)),
        // 403 and 404 end 402's and 405's records and inherit their
        // confirmation: two ids go into the table.
        step(stamp(5, 5633), Ok(&gen5_inherit), (Covered, 3)),
        // 403 predicted (its id read from the table) and 404 unreported (its
        // id dropped): both held, so the silence below has a begun
        // `Holding` plan to make neutral.
        step(stamp(5, 5666), Ok(&gen5_predicted), (Holding, 3)),
    ];
    let config = PolicyConfig::default();
    let mut policy = CoverPolicy::new();
    let mut plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    let mut never_begun = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    let mut results = [(Neutral, 0); 26];
    let mut after_silence = (Covered, None, None);

    let counted = allocations_in(|| {
        for (step, result) in steps.iter().zip(results.iter_mut()) {
            let input = PolicyInput {
                stamp: step.stamp,
                inference: step.inference,
                person: step.person,
                face_lost: step.face_lost,
                margin: CoverMargin::Generous,
                covering: Covering::On,
                unreported_low: false,
            };
            let output = policy.update(&input, &config, &mut plan);
            *result = (output, plan.regions().len());
        }
        // A begun plan is begun again as `Neutral`; one never begun stays.
        policy.capture_silence(&mut plan);
        policy.capture_silence(&mut never_begun);
        after_silence = (plan.policy(), plan.stamp(), never_begun.stamp());
        policy.reset(&mut plan);
        policy.reset(&mut never_begun);
    });

    let expected: Vec<_> = steps.iter().map(|step| step.expect).collect();
    assert_eq!(results.as_slice(), expected.as_slice());
    let begun = Some(stamp(5, 5666));
    assert_eq!(after_silence, (Neutral, begun, None), "after the silence");
    assert_eq!(plan.policy(), Neutral, "after reset");
    assert_eq!(plan.stamp(), begun, "after reset");
    assert_eq!(never_begun.stamp(), None, "after reset");
    assert_eq!(counted, (0, 0), "(allocations, reallocations)");
}

#[test]
fn compose_with_fake_cover_allocates_nothing() {
    let input = frame_720p();
    let mut output = frame_720p();
    let frame = input.frame(fixed_generation(1), 0, at(0));
    let config = PolicyConfig::default();
    let mut policy = CoverPolicy::new();
    let tracks = [detected(1, 600, 300)];
    let face = PolicyInput {
        stamp: frame.stamp(),
        inference: Ok(&tracks),
        person: PersonSignal::Unknown,
        face_lost: FaceLostSetting::StrongBlur,
        margin: CoverMargin::Generous,
        covering: Covering::On,
        unreported_low: false,
    };
    let mut covered = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    assert_eq!(
        policy.update(&face, &config, &mut covered),
        PolicyOutput::Covered
    );
    let error = PolicyInput {
        inference: Err(DETECT_ERROR),
        ..face
    };
    let mut refused = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    assert_eq!(
        policy.update(&error, &config, &mut refused),
        PolicyOutput::Neutral
    );
    // Its constructor allocates the fake's scratch buffer.
    let mut cover = FakeCover::marker();
    let mut results = [(PolicyOutput::Neutral, None); 2];

    let counted = allocations_in(|| {
        for (plan, result) in [&covered, &refused].into_iter().zip(results.iter_mut()) {
            let loan = OutputLoan::new(output.frame_mut());
            let composed = compose(frame, plan, &config, &mut cover, loan);
            *result = (composed.policy(), composed.fallback());
        }
    });

    assert_eq!(
        results,
        [
            (PolicyOutput::Covered, None),
            (PolicyOutput::Neutral, Some(Fallback::NeutralPolicy)),
        ]
    );
    assert_eq!(cover.calls(), 1);
    assert_eq!(counted, (0, 0), "(allocations, reallocations)");
}

/// Asks for the matte, as a background cover will, and writes the marker.
struct ReadsMatte {
    saw: Option<bool>,
    marker: FakeCover,
}

impl Cover for ReadsMatte {
    fn cover(&mut self, input: &CoverInput<'_>, out: FrameMut<'_>) -> Result<(), StageError> {
        self.saw = Some(input.matte().is_some());
        self.marker.cover(input, out)
    }
}

#[test]
fn compose_with_a_matte_allocates_nothing() {
    let input = frame_720p();
    let mut output = frame_720p();
    let frame = input.frame(fixed_generation(1), 0, at(0));
    let config = PolicyConfig::default();
    let tracks = [detected(1, 600, 300)];
    let face = PolicyInput {
        stamp: frame.stamp(),
        inference: Ok(&tracks),
        person: PersonSignal::Unknown,
        face_lost: FaceLostSetting::StrongBlur,
        margin: CoverMargin::Generous,
        covering: Covering::On,
        unreported_low: false,
    };
    let mut plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    let covered = CoverPolicy::new().update(&face, &config, &mut plan);
    assert_eq!(covered, PolicyOutput::Covered);
    let mut matte = Matte::new(256, 144).unwrap();
    matte.alpha_mut().fill(255);
    matte.commit(frame.stamp());
    let mut cover = ReadsMatte {
        saw: None,
        marker: FakeCover::marker(),
    };
    let mut composed = (PolicyOutput::Neutral, None);

    let counted = allocations_in(|| {
        let loan = OutputLoan::new(output.frame_mut());
        let out = compose_with_matte(frame, &plan, Some(&matte), &config, &mut cover, loan);
        composed = (out.policy(), out.fallback());
    });

    assert_eq!(composed, (PolicyOutput::Covered, None));
    assert_eq!(cover.saw, Some(true), "the matte reached the cover");
    assert_eq!(counted, (0, 0), "(allocations, reallocations)");
}

/// How the landmark side answers one frame of the mask-hold script.
#[derive(Clone, Copy)]
enum Answer {
    /// Each target ready (both facts) if its id is one of these.
    Ready([u32; 2]),
    /// The landmark model failed.
    Error,
    /// The token is dropped without a plan.
    Dropped,
}

/// Plans `input` through the two phases, answering as `answer` says;
/// returns the output and whether the plan asks to stand.
fn plan_masked(
    policy: &mut CoverPolicy,
    plan: &mut CoverPlan,
    input: &PolicyInput<'_>,
    answer: Answer,
    poses: [Option<FacePose>; 2],
) -> (PolicyOutput, bool) {
    let config = PolicyConfig::default();
    let mut token = policy.observe(input, &config, plan);
    token.feed_light(LIGHT);
    let entry = |listed: Option<TrackId>, ready: [u32; 2]| {
        listed.map(|track| {
            let fits = ready.contains(&track.0);
            LandmarkTarget {
                track,
                ready: fits,
                ready_to_start: fits,
            }
        })
    };
    let output = match answer {
        Answer::Ready(ready) => {
            let [first, second] = token.targets();
            let targets = [entry(first, ready), entry(second, ready)];
            token.plan_with_poses(Ok(MaskReadiness { targets }), poses)
        }
        Answer::Error => token.plan_with_poses(
            Err(StageError {
                stage: Stage::Pose,
                recovery: Recovery::Retry,
            }),
            poses,
        ),
        Answer::Dropped => {
            drop(token);
            plan.policy()
        }
    };
    (output, plan.stand().is_some())
}

/// The scene-light samples every observed frame of the script feeds.
const LIGHT: [Option<LightSample>; 2] = [
    Some(LightSample {
        slope: 0.3,
        yaw_degrees: 10.0,
    }),
    Some(LightSample {
        slope: f32::NAN,
        yaw_degrees: 0.0,
    }),
];

/// One frame of the mask-hold script: generation, time, tracks, the
/// landmark answer, and the expected output and stand request.
type MaskStep<'a> = (u64, u64, &'a [FaceTrack], Answer, (PolicyOutput, bool));

#[test]
fn mask_hold_observe_and_plan_allocate_nothing() {
    assert_the_mask_script_allocates_nothing([None; 2]);
}

/// As `mask_hold_observe_and_plan_allocate_nothing`, with a pose given for
/// each slot, so the masked frames store poses in the plan.
#[test]
fn observe_and_plan_with_poses_allocate_nothing() {
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let pose = FacePose::new(identity, [0.0, 0.0, -50.0], 1.0).unwrap();
    assert_the_mask_script_allocates_nothing([Some(pose); 2]);
}

/// Runs the mask-hold script through both phases, giving `poses` to every
/// frame's phase two, and asserts that nothing allocates.
fn assert_the_mask_script_allocates_nothing(poses: [Option<FacePose>; 2]) {
    use PolicyOutput::{Covered, FaceNotFound, Holding, Neutral};
    let buffer = frame_720p();
    let stamp = |generation: u64, millis: u64| {
        buffer
            .frame(fixed_generation(generation), millis, at(millis))
            .stamp()
    };
    let (a, b, c) = (
        detected(1, 30, 30),
        detected(2, 300, 30),
        detected(3, 600, 30),
    );
    let (both, all) = ([a, b], [a, b, c]);
    let outside = [detected(9, 5000, 5000)];
    const NONE: [u32; 2] = [0, 0];
    const LOST: PolicyOutput = FaceNotFound(FaceLostSetting::StrongBlur);
    // (generation, time, tracks, answer, expected output and request).
    let script: [MaskStep<'_>; 17] = [
        // A fresh hold; A and B take the slots and are masked.
        (7, 0, &both, Answer::Ready([1, 2]), (Covered, false)),
        // A lapses: a stand begins (1 s bound with two masked).
        (7, 33, &both, Answer::Ready([2, 0]), (Covered, true)),
        // A trusted again inside the minimum: the stand holds.
        (7, 66, &both, Answer::Ready([1, 2]), (Covered, true)),
        // A lapses again until the bound has passed: live, A blurred.
        (7, 500, &both, Answer::Ready([2, 0]), (Covered, true)),
        (7, 1000, &both, Answer::Ready([2, 0]), (Covered, true)),
        (7, 1033, &both, Answer::Ready([2, 0]), (Covered, false)),
        // A dwells; a third face is tried for the free slot, not ready.
        (7, 1066, &all, Answer::Ready([2, 0]), (Covered, false)),
        // B held while shown masked: the picture stands.
        (7, 1100, &[c], Answer::Ready(NONE), (Holding, true)),
        // A landmark error, then a dropped token: both neutral.
        (7, 1133, &all, Answer::Error, (Neutral, false)),
        (7, 1166, &all, Answer::Dropped, (Neutral, false)),
        // Phase one finds the frame neutral (time went back).
        (7, 10, &all, Answer::Ready([1, 2]), (Neutral, false)),
        (7, 1200, &all, Answer::Ready([1, 2]), (Covered, false)),
        // Every face lost past the grace: the face-lost setting.
        (7, 2000, &[], Answer::Ready(NONE), (LOST, false)),
        // A new generation whose one face lies wholly outside the frame:
        // no region, neutral. That face is held (off the frame) after it.
        (8, 3000, &outside, Answer::Ready([9, 0]), (Neutral, false)),
        (8, 3033, &both, Answer::Ready([1, 2]), (Holding, false)),
        (8, 3066, &both, Answer::Ready([2, 0]), (Holding, true)),
        (8, 3100, &both, Answer::Ready([1, 2]), (Holding, true)),
    ];
    let inputs: Vec<_> = script
        .iter()
        .map(|(generation, millis, tracks, _, _)| PolicyInput {
            stamp: stamp(*generation, *millis),
            inference: Ok(*tracks),
            person: PersonSignal::Unknown,
            face_lost: FaceLostSetting::StrongBlur,
            margin: CoverMargin::Generous,
            covering: Covering::On,
            unreported_low: false,
        })
        .collect();
    let after = PolicyInput {
        stamp: stamp(8, 3133),
        ..inputs[0]
    };
    let mut policy = CoverPolicy::new();
    let mut plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    let mut results = [(Neutral, false); 17];
    let mut updated = Neutral;

    let counted = allocations_in(|| {
        for ((input, step), result) in inputs.iter().zip(&script).zip(results.iter_mut()) {
            *result = plan_masked(&mut policy, &mut plan, input, step.3, poses);
        }
        updated = policy.update(&after, &PolicyConfig::default(), &mut plan);
    });

    let expected: Vec<_> = script.iter().map(|step| step.4).collect();
    assert_eq!(results.as_slice(), expected.as_slice());
    assert_eq!((updated, plan.stand()), (Holding, None));
    assert_eq!(counted, (0, 0), "(allocations, reallocations)");
}

/// One frame of the counting script: time, tracks, and the expected
/// output and number of regions.
type CountingStep = (u64, Vec<FaceTrack>, (PolicyOutput, usize));

/// The script of a face that does not count (ADR-0004's second amendment
/// of 2026-12-20): face 1 confirmed closes the exemption; unconfirmed track
/// 5 detected, missed, detected, missed: no region; face 1 missed: held,
/// 5 still no region; the tracker confirms 5: covered; face 1 missed again
/// and a new unconfirmed track 6 inside its held region: 6 inherits.
fn counting_script() -> [CountingStep; 8] {
    use PolicyOutput::{Covered, Holding};
    let one = || detected(1, 30, 30);
    let five = || detected(5, 600, 300).with_confirmed(false);
    let missed = |lost| predicted_unconfirmed(5, 600, 300, lost);
    let six = detected(6, 52, 30).with_confirmed(false);
    [
        (0, vec![one()], (Covered, 1)),
        (33, vec![one(), five()], (Covered, 1)),
        (66, vec![one(), missed(33)], (Covered, 1)),
        (99, vec![one(), five()], (Covered, 1)),
        (132, vec![one(), missed(33)], (Covered, 1)),
        (165, vec![missed(66)], (Holding, 1)),
        (198, vec![one(), detected(5, 600, 300)], (Covered, 2)),
        (231, vec![detected(5, 600, 300), six], (Holding, 3)),
    ]
}

/// The counting script's inputs, stamped from `buffer`.
fn counting_inputs<'a>(buffer: &FrameBuffer, script: &'a [CountingStep]) -> Vec<PolicyInput<'a>> {
    let stamp = |millis: u64| {
        let generation = fixed_generation(9);
        buffer.frame(generation, millis, at(millis)).stamp()
    };
    script
        .iter()
        .map(|(millis, tracks, _)| PolicyInput {
            stamp: stamp(*millis),
            inference: Ok(tracks.as_slice()),
            person: PersonSignal::Unknown,
            face_lost: FaceLostSetting::StrongBlur,
            margin: CoverMargin::Generous,
            covering: Covering::On,
            unreported_low: false,
        })
        .collect()
}

#[test]
fn a_face_that_does_not_count_allocates_nothing() {
    let buffer = frame_720p();
    let script = counting_script();
    let inputs = counting_inputs(&buffer, &script);
    let config = PolicyConfig::default();
    let mut policy = CoverPolicy::new();
    let mut plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    let mut results = [(PolicyOutput::Neutral, 0); 8];

    let counted = allocations_in(|| {
        for (input, result) in inputs.iter().zip(results.iter_mut()) {
            let output = policy.update(input, &config, &mut plan);
            *result = (output, plan.regions().len());
        }
    });

    let expected: Vec<_> = script.iter().map(|(_, _, expected)| *expected).collect();
    assert_eq!(results.as_slice(), expected.as_slice());
    assert_eq!(counted, (0, 0), "(allocations, reallocations)");
}

/// As `a_face_that_does_not_count_allocates_nothing`, through the
/// health-mask style's two phases, face 1 masked.
#[test]
fn a_face_that_does_not_count_under_the_mask_hold_allocates_nothing() {
    let buffer = frame_720p();
    let script = counting_script();
    let inputs = counting_inputs(&buffer, &script);
    let mut policy = CoverPolicy::new();
    let mut plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    let mut results = [(PolicyOutput::Neutral, 0); 8];

    let counted = allocations_in(|| {
        for (input, result) in inputs.iter().zip(results.iter_mut()) {
            let ready = Answer::Ready([1, 0]);
            let (output, _) = plan_masked(&mut policy, &mut plan, input, ready, [None; 2]);
            *result = (output, plan.regions().len());
        }
    });

    let expected: Vec<_> = script.iter().map(|(_, _, expected)| *expected).collect();
    assert_eq!(results.as_slice(), expected.as_slice());
    assert_eq!(counted, (0, 0), "(allocations, reallocations)");
}
