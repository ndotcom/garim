// SPDX-License-Identifier: GPL-3.0-or-later
//! The send convention of `VirtualCamera`, run against `FakeCamera`, which
//! shares the slot check with every real transport: exactly a proof's bytes
//! are sent, a proof from other memory is refused, and every outcome other
//! than `Sent` sends nothing.

#![expect(
    clippy::unwrap_used,
    reason = "setup helpers outside #[test] functions; a failed setup fails the test"
)]

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use garim_core::test_support::{FakeCover, fake_plan, fixed_generation};
use garim_core::{
    CaptureTime, Cover, CoverInput, CoverPlan, FrameBuffer, FrameMut, FrameSize, OutputFrame,
    OutputLoan, PixelFormat, PolicyConfig, PolicyOutput, Published, Recovery, Stage, StageError,
    compose,
};
use garim_vcam::fake::FakeCamera;
use garim_vcam::{ReaderCount, SendOutcome, SessionState, VirtualCamera};
use proptest::prelude::*;

fn size() -> FrameSize {
    FrameSize::new(6, 4).unwrap()
}

/// A camera picture and a `NoPerson` plan for it, so `compose` runs the
/// cover.
struct Scene {
    input: FrameBuffer,
    plan: CoverPlan,
    cover: FakeCover,
}

fn scene() -> Scene {
    let mut input = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    input.frame_mut().plane_mut().0.fill(0x11);
    let time = CaptureTime::from_duration(Duration::ZERO);
    let stamp = input.frame(fixed_generation(1), 0, time).stamp();
    let plan = fake_plan(stamp, PolicyOutput::NoPerson, &[]);
    Scene {
        input,
        plan,
        cover: FakeCover::marker(),
    }
}

impl Scene {
    fn compose<'a>(&mut self, loan: OutputLoan<'a>) -> OutputFrame<'a> {
        let time = CaptureTime::from_duration(Duration::ZERO);
        let input = self.input.frame(fixed_generation(1), 0, time);
        compose(
            input,
            &self.plan,
            &PolicyConfig::default(),
            &mut self.cover,
            loan,
        )
    }
}

fn started() -> FakeCamera {
    let mut camera = FakeCamera::new(size()).unwrap();
    camera.start().unwrap();
    camera
}

/// Publishes what `make_frame` composed and records the proof's bytes.
fn send(
    camera: &mut FakeCamera,
    make_frame: impl for<'a> FnOnce(OutputLoan<'a>) -> OutputFrame<'a>,
) -> (Result<SendOutcome, StageError>, Vec<u8>) {
    let mut recorded = Vec::new();
    let outcome = camera.send_with(|loan| {
        let id = loan.id();
        let proof = make_frame(loan).publish(id).ok()?;
        recorded = proof.bytes().to_vec();
        Some(proof)
    });
    (outcome, recorded)
}

fn send_marker(
    camera: &mut FakeCamera,
    scene: &mut Scene,
) -> (Result<SendOutcome, StageError>, Vec<u8>) {
    send(camera, |loan| scene.compose(loan))
}

#[expect(
    clippy::redundant_closure,
    reason = "the function item is not general over the loan's lifetime; the closure is"
)]
fn send_neutral(camera: &mut FakeCamera) -> (Result<SendOutcome, StageError>, Vec<u8>) {
    send(camera, |loan| OutputFrame::neutral(loan))
}

/// A marker frame's proof made from a leaked buffer, not from the lent one,
/// so its bytes differ from any neutral frame shown before. Leaked because
/// only a `'static` proof coerces to the closure's lifetime.
fn send_foreign(camera: &mut FakeCamera, scene: &mut Scene) -> Result<SendOutcome, StageError> {
    let other: &'static mut FrameBuffer = Box::leak(Box::new(
        FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap(),
    ));
    camera.send_with(move |_| {
        let foreign = OutputLoan::new(other.frame_mut());
        let id = foreign.id();
        scene.compose(foreign).publish(id).ok()
    })
}

/// Writes the marker over the whole output, then panics: a cover that dies
/// half-way and leaves its pixels in the staging buffer.
struct MarkerThenPanic;

impl Cover for MarkerThenPanic {
    fn cover(&mut self, _: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
        out.plane_mut().0.fill(0x5A);
        panic!("cover panicked half-way")
    }
}

const WRONG_SLOT: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};

const HAND_OFF_FAILED: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Retry,
};

#[test]
fn a_transport_sends_exactly_the_bytes_of_the_proof_after_compose() {
    let (mut camera, mut scene) = (started(), scene());
    let (outcome, recorded) = send_marker(&mut camera, &mut scene);
    assert_eq!(outcome, Ok(SendOutcome::Sent));
    assert_eq!(scene.cover.calls(), 1);
    assert!(recorded.contains(&0x5A));
    assert_eq!(camera.sent(), std::slice::from_ref(&recorded));
    assert_eq!(camera.reader().snapshot(), recorded);
}

#[test]
fn a_transport_sends_exactly_the_bytes_of_the_neutral_frame() {
    let mut camera = started();
    let (outcome, recorded) = send_neutral(&mut camera);
    assert_eq!(outcome, Ok(SendOutcome::Sent));
    assert_eq!(&recorded[..4], [0x80, 0x80, 0x80, 0xFF]);
    assert_eq!(camera.sent(), std::slice::from_ref(&recorded));
    assert_eq!(camera.reader().snapshot(), recorded);
}

#[test]
fn the_staging_buffer_is_exactly_the_frame() {
    let mut camera = started();
    let mut seen = None;
    let outcome = camera.send_with(|loan| {
        let id = loan.id();
        let frame = OutputFrame::neutral(loan);
        let proof = {
            let (bytes, stride) = frame.plane();
            seen = Some((frame.size(), stride, bytes.len()));
            frame.publish(id).ok()?
        };
        Some(proof)
    });
    assert_eq!(outcome, Ok(SendOutcome::Sent));
    assert_eq!(seen, Some((size(), 6 * 4, 6 * 4 * 4)));
    assert_eq!(camera.sent()[0].len(), 6 * 4 * 4);
}

#[test]
fn a_proof_from_another_buffer_is_refused_and_nothing_is_sent() {
    let (mut camera, mut scene) = (started(), scene());
    let (_, shown) = send_neutral(&mut camera);
    assert_eq!(send_foreign(&mut camera, &mut scene), Err(WRONG_SLOT));
    assert_eq!(scene.cover.calls(), 1);
    assert_eq!(camera.sent().len(), 1);
    assert_eq!(camera.reader().snapshot(), shown);
}

#[test]
fn a_proof_from_another_buffer_is_refused_even_when_not_feeding() {
    let (mut camera, mut scene) = (FakeCamera::new(size()).unwrap(), scene());
    assert_eq!(send_foreign(&mut camera, &mut scene), Err(WRONG_SLOT));
    assert!(camera.sent().is_empty());
}

#[test]
fn a_full_driver_drops_before_a_hand_off_failure() {
    let mut camera = started();
    camera.set_room(false);
    camera.fail_next_send(HAND_OFF_FAILED);
    assert_eq!(send_neutral(&mut camera).0, Ok(SendOutcome::Dropped));
    camera.set_room(true);
    assert_eq!(send_neutral(&mut camera).0, Err(HAND_OFF_FAILED));
    assert!(camera.sent().is_empty());
}

#[test]
fn after_a_panic_the_next_frame_is_exactly_what_was_composed() {
    let (mut camera, scene) = (started(), scene());
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        camera.send_with(|loan| {
            let id = loan.id();
            let time = CaptureTime::from_duration(Duration::ZERO);
            let input = scene.input.frame(fixed_generation(1), 0, time);
            let config = PolicyConfig::default();
            compose(input, &scene.plan, &config, &mut MarkerThenPanic, loan)
                .publish(id)
                .ok()
        })
    }));
    assert!(unwound.is_err());
    assert_eq!(camera.send_with(|_| None), Ok(SendOutcome::NothingToSend));
    let (outcome, recorded) = send_neutral(&mut camera);
    assert_eq!(outcome, Ok(SendOutcome::Sent));
    assert_eq!(camera.sent(), std::slice::from_ref(&recorded));
    assert!(!recorded.contains(&0x5A));
}

#[test]
fn a_dropped_loan_sends_nothing() {
    let mut camera = started();
    let outcome = camera.send_with(|_| None);
    assert_eq!(outcome, Ok(SendOutcome::NothingToSend));
    assert!(camera.sent().is_empty());
}

#[test]
fn a_dropped_output_frame_sends_nothing() {
    let mut camera = started();
    let outcome = camera.send_with(|loan| {
        let _ = OutputFrame::neutral(loan);
        None
    });
    assert_eq!(outcome, Ok(SendOutcome::NothingToSend));
    assert!(camera.sent().is_empty());
}

#[test]
fn a_dropped_proof_then_none_sends_nothing() {
    let mut camera = started();
    let outcome = camera.send_with(|loan| {
        let id = loan.id();
        let _ = OutputFrame::neutral(loan).publish(id);
        None
    });
    assert_eq!(outcome, Ok(SendOutcome::NothingToSend));
    assert!(camera.sent().is_empty());
    assert!(camera.reader().snapshot().is_empty());
}

#[test]
fn a_panic_in_the_closure_sends_nothing_and_leaves_the_camera_usable() {
    let (mut camera, mut scene) = (started(), scene());
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        camera.send_with(|_| -> Option<Published<'_>> { panic!("cover panicked") })
    }));
    assert!(unwound.is_err());
    assert!(camera.sent().is_empty());
    let (outcome, recorded) = send_marker(&mut camera, &mut scene);
    assert_eq!(outcome, Ok(SendOutcome::Sent));
    assert_eq!(camera.sent(), [recorded]);
}

#[test]
fn the_closure_runs_once_per_send_even_when_not_feeding() {
    let mut camera = FakeCamera::new(size()).unwrap();
    let mut calls = 0;
    let outcome = camera.send_with(|loan| {
        calls += 1;
        let id = loan.id();
        OutputFrame::neutral(loan).publish(id).ok()
    });
    assert_eq!(outcome, Ok(SendOutcome::NotFeeding));
    assert_eq!(calls, 1);
    assert!(camera.sent().is_empty());
}

#[test]
fn a_failed_hand_off_sends_nothing() {
    let mut camera = started();
    camera.fail_next_send(HAND_OFF_FAILED);
    let (outcome, _) = send_neutral(&mut camera);
    assert_eq!(outcome, Err(HAND_OFF_FAILED));
    assert!(camera.sent().is_empty());
    assert!(camera.reader().snapshot().is_empty());
    let (outcome, recorded) = send_neutral(&mut camera);
    assert_eq!(outcome, Ok(SendOutcome::Sent));
    assert_eq!(camera.sent(), [recorded]);
}

#[test]
fn a_full_driver_drops_the_frame() {
    let mut camera = started();
    camera.set_room(false);
    let (outcome, _) = send_neutral(&mut camera);
    assert_eq!(outcome, Ok(SendOutcome::Dropped));
    assert!(camera.sent().is_empty());
}

#[derive(Clone, Debug)]
enum Op {
    Neutral,
    Marker,
    Nothing,
    Foreign,
    Failure,
    NoRoom,
    Start,
    Stop,
    Readers(Option<u32>),
    Session(SessionState),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        Just(Op::Neutral),
        Just(Op::Marker),
        Just(Op::Nothing),
        Just(Op::Foreign),
        Just(Op::Failure),
        Just(Op::NoRoom),
        Just(Op::Start),
        Just(Op::Stop),
        proptest::option::of(0_u32..4).prop_map(Op::Readers),
        prop_oneof![
            Just(SessionState::Owner),
            Just(SessionState::NotOwner),
            Just(SessionState::DriverAbsent),
            Just(SessionState::Unknown),
        ]
        .prop_map(Op::Session),
    ]
}

/// Runs one operation; returns the outcome and recorded bytes of a send.
fn run(
    camera: &mut FakeCamera,
    scene: &mut Scene,
    op: &Op,
) -> Option<(Result<SendOutcome, StageError>, Vec<u8>)> {
    match op {
        Op::Neutral => Some(send_neutral(camera)),
        Op::Marker => Some(send_marker(camera, scene)),
        Op::Nothing => Some((camera.send_with(|_| None), Vec::new())),
        Op::Foreign => Some((send_foreign(camera, scene), Vec::new())),
        Op::Failure => {
            // Scripted only when the send reaches the hand-off, so the
            // failure cannot carry over to a later operation.
            if camera.is_feeding() {
                camera.fail_next_send(HAND_OFF_FAILED);
            }
            Some(send_marker(camera, scene))
        }
        Op::NoRoom => {
            camera.set_room(false);
            let sent = send_neutral(camera);
            camera.set_room(true);
            Some(sent)
        }
        Op::Start => {
            camera.start().unwrap();
            None
        }
        Op::Stop => {
            camera.stop();
            None
        }
        Op::Readers(count) => {
            camera.set_readers(count.map_or(ReaderCount::Unknown, ReaderCount::Known));
            None
        }
        Op::Session(state) => {
            camera.set_session(*state);
            None
        }
    }
}

proptest! {
    #[test]
    fn everything_sent_is_the_full_bytes_of_a_proof(ops in proptest::collection::vec(op(), 0..=32)) {
        let (mut camera, mut scene) = (FakeCamera::new(size()).unwrap(), scene());
        let mut expected = Vec::new();
        for op in &ops {
            if let Some((outcome, recorded)) = run(&mut camera, &mut scene, op) {
                if outcome == Ok(SendOutcome::Sent) {
                    prop_assert_eq!(recorded.len(), 6 * 4 * 4);
                    expected.push(recorded);
                }
                prop_assert_eq!(camera.sent(), &expected[..]);
            }
        }
        prop_assert_eq!(camera.reader().snapshot(), expected.last().cloned().unwrap_or_default());
    }
}
