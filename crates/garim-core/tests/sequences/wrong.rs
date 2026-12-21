// SPDX-License-Identifier: GPL-3.0-or-later
//! Deliberately wrong policies, each breaking one decided rule, so a test can
//! show that a named scenario rejects it and the suite is not vacuous.
//!
//! Outside `garim-core` only the policy itself begins a plan, so each
//! stand-in is built from real `CoverPolicy` values fed a tampered input:
//! another track list, setting or person signal, a reset at the wrong time,
//! or a fresh policy that has already waited out its start-up and so
//! remembers nothing. Most wrap an inner policy whose `reset` and
//! `capture_silence` they pass on.
//!
//! A wrong policy for a rule the real policy cannot break by any input (the
//! health-mask style's draw choices and stand requests) is made by
//! rewriting the real policy's plan through `test_support` ([`Rewritten`]),
//! and says so in its doc.

use std::num::NonZeroU32;
use std::time::Duration;

use std::collections::BTreeMap;

use garim_core::test_support::{fake_plan, fake_plan_standing, region_drawn};
use garim_core::{
    CaptureGeneration, CaptureTime, CoverMargin, CoverPlan, CoverPolicy, CoverRegion, Covering,
    FaceLostSetting, FaceTrack, Frame, MaskReadiness, Observation, PersonSignal, PixelRect,
    PolicyConfig, PolicyInput, PolicyOutput, Recovery, RegionDraw, Slot, Stage, StageError,
    TrackId,
};

use super::{GRACE_MS, MAX_FACES, Policy};

const GRACE: Duration = Duration::from_millis(GRACE_MS);

fn config() -> PolicyConfig {
    PolicyConfig::default()
}

fn is_detected(track: &FaceTrack) -> bool {
    matches!(track.observation(), Observation::Detected(_))
}

/// `frame` stamped one grace period and a millisecond earlier.
fn earlier(frame: Frame<'_>) -> Option<Frame<'_>> {
    let before = Duration::from_millis(GRACE_MS + 1);
    let at = CaptureTime::from_duration(frame.time().as_duration().checked_sub(before)?);
    let (format, size, generation) = (frame.format(), frame.size(), frame.generation());
    Frame::new(
        format,
        size,
        generation,
        frame.sequence(),
        at,
        frame.plane(),
    )
    .ok()
}

/// Feeds `policy` an empty frame just over one grace period before `frame`,
/// so its start-up window is over when `frame` comes.
fn warm(policy: &mut CoverPolicy, frame: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
    if let Some(before) = earlier(frame) {
        let input = PolicyInput {
            stamp: before.stamp(),
            inference: Ok(&[]),
            ..*input
        };
        policy.update(&input, &config(), plan);
    }
}

/// Decides `input`'s frame with `tracks` by a policy that remembers nothing.
fn decide_afresh(
    frame: Frame<'_>,
    input: &PolicyInput<'_>,
    tracks: &[FaceTrack],
    plan: &mut CoverPlan,
) {
    let mut fresh = CoverPolicy::new();
    warm(&mut fresh, frame, input, plan);
    let input = PolicyInput {
        inference: Ok(tracks),
        ..*input
    };
    fresh.update(&input, &config(), plan);
}

/// A neutral plan for `input`'s frame.
fn neutral(input: &PolicyInput<'_>, plan: &mut CoverPlan) {
    let error = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Retry,
    };
    let input = PolicyInput {
        inference: Err(error),
        ..*input
    };
    CoverPolicy::new().update(&input, &config(), plan);
}

fn detected_only(input: &PolicyInput<'_>) -> Vec<FaceTrack> {
    let tracks = input.inference.unwrap_or_default();
    tracks.iter().filter(|t| is_detected(t)).copied().collect()
}

/// Whether the plan covers a held or remembered face: only their regions
/// carry no landmarks.
fn has_lost_region(plan: &CoverPlan) -> bool {
    plan.regions().iter().any(|r| r.landmarks().is_none())
}

/// Drops a face at the first missed frame: nothing is held.
pub struct Memoryless;

impl Policy for Memoryless {
    fn update(&mut self, frame: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        match input.inference {
            Ok(_) => decide_afresh(frame, input, &detected_only(input), plan),
            Err(_) => neutral(input, plan),
        }
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        CoverPolicy::new().reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        CoverPolicy::new().capture_silence(plan);
    }
}

/// Holds a face only while the tracker predicts it: a dropped track ends the
/// hold before the grace is over.
pub struct HoldsOnlyWhatTheTrackerPredicts;

impl Policy for HoldsOnlyWhatTheTrackerPredicts {
    fn update(&mut self, frame: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        match input.inference {
            Ok(tracks) => decide_afresh(frame, input, tracks, plan),
            Err(_) => neutral(input, plan),
        }
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        CoverPolicy::new().reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        CoverPolicy::new().capture_silence(plan);
    }
}

/// Takes no confirmation from a prediction: a face that does not count
/// (ADR-0004's second amendment of 2026-12-20), which the tracker confirms
/// while it is missed, stays not counting instead of being held.
#[derive(Default)]
pub struct IgnoresAConfirmingPrediction {
    inner: CoverPolicy,
}

impl Policy for IgnoresAConfirmingPrediction {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        let tracks: Vec<FaceTrack> = match input.inference {
            Ok(tracks) => tracks
                .iter()
                .map(|t| {
                    if is_detected(t) {
                        *t
                    } else {
                        t.with_confirmed(false)
                    }
                })
                .collect(),
            Err(_) => Vec::new(),
        };
        let input = PolicyInput {
            inference: input.inference.map(|_| tracks.as_slice()),
            ..*input
        };
        self.inner.update(&input, &config(), plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Takes no confirmation from a held face (ADR-0004's second amendment of
/// 2026-12-20): an unconfirmed track it has not passed on before, detected
/// while a confirmed track detected within the grace period is not
/// detected, is kept from the inner policy until the tracker confirms it,
/// so it gets no record and no region, as a face that does not count.
#[derive(Default)]
pub struct IgnoresHeldInheritance {
    inner: CoverPolicy,
    /// Track ids passed on to the inner policy.
    passed: Vec<TrackId>,
    /// Each confirmed track's last detection time, in ms.
    confirmed_at: Vec<(TrackId, u64)>,
}

impl Policy for IgnoresHeldInheritance {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        let now = u64::try_from(input.stamp.time().as_duration().as_millis()).unwrap_or(u64::MAX);
        let tracks: Vec<FaceTrack> = match input.inference {
            Ok(tracks) => {
                let detected_now =
                    |id: &TrackId| tracks.iter().any(|t| t.id() == *id && is_detected(t));
                let held = self
                    .confirmed_at
                    .iter()
                    .any(|(id, at)| now.saturating_sub(*at) <= GRACE_MS && !detected_now(id));
                let kept: Vec<FaceTrack> = tracks
                    .iter()
                    .filter(|t| {
                        let new = !self.passed.contains(&t.id());
                        !(held && new && is_detected(t) && !t.confirmed())
                    })
                    .copied()
                    .collect();
                for t in &kept {
                    if !self.passed.contains(&t.id()) {
                        self.passed.push(t.id());
                    }
                    if t.confirmed() && is_detected(t) {
                        self.confirmed_at.retain(|(id, _)| *id != t.id());
                        self.confirmed_at.push((t.id(), now));
                    }
                }
                kept
            }
            Err(_) => Vec::new(),
        };
        let input = PolicyInput {
            inference: input.inference.map(|_| tracks.as_slice()),
            ..*input
        };
        self.inner.update(&input, &config(), plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Follows the face-lost setting once a face is remembered, though another
/// face is detected.
#[derive(Default)]
pub struct FollowsTheSettingBesideADetectedFace {
    inner: CoverPolicy,
}

impl Policy for FollowsTheSettingBesideADetectedFace {
    fn update(&mut self, frame: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        let output = self.inner.update(input, &config(), plan);
        if output == PolicyOutput::Covered && has_lost_region(plan) {
            decide_afresh(frame, input, &[], plan);
        }
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Covers only the detected faces once a face is remembered beside them:
/// the remembered region is dropped.
#[derive(Default)]
pub struct DropsRememberedRegions {
    inner: CoverPolicy,
}

impl Policy for DropsRememberedRegions {
    fn update(&mut self, frame: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        let output = self.inner.update(input, &config(), plan);
        if output == PolicyOutput::Covered && has_lost_region(plan) {
            decide_afresh(frame, input, &detected_only(input), plan);
        }
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Keeps the first frame's setting and margin instead of each frame's own.
#[derive(Default)]
pub struct KeepsTheFirstSetting {
    inner: CoverPolicy,
    first: Option<(FaceLostSetting, CoverMargin)>,
}

impl Policy for KeepsTheFirstSetting {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        let (face_lost, margin) = *self.first.get_or_insert((input.face_lost, input.margin));
        let input = PolicyInput {
            face_lost,
            margin,
            ..*input
        };
        self.inner.update(&input, &config(), plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Takes a frame with no detection for a picture with nobody in it.
#[derive(Default)]
pub struct TakesNoDetectionForNobody {
    inner: CoverPolicy,
}

impl Policy for TakesNoDetectionForNobody {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        let nobody = input
            .inference
            .is_ok_and(|tracks| !tracks.iter().any(is_detected));
        let person = if nobody {
            PersonSignal::Absent
        } else {
            input.person
        };
        self.inner
            .update(&PolicyInput { person, ..*input }, &config(), plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Lets an `Absent` signal pass the scene through while a face is still
/// held, instead of after the grace.
#[derive(Default)]
pub struct PassesThroughOnAbsentWhileHolding {
    inner: CoverPolicy,
}

impl Policy for PassesThroughOnAbsentWhileHolding {
    fn update(&mut self, frame: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        let output = self.inner.update(input, &config(), plan);
        if output == PolicyOutput::Holding && input.person == PersonSignal::Absent {
            decide_afresh(frame, input, &detected_only(input), plan);
        }
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Passes a detection on only when its track was detected on the previous
/// frame too (or on a generation's first frame).
#[derive(Default)]
pub struct DebouncesDetections {
    inner: CoverPolicy,
    previous: Vec<TrackId>,
    generation: Option<CaptureGeneration>,
}

impl Policy for DebouncesDetections {
    fn update(&mut self, frame: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        let first = self.generation.replace(frame.generation()) != Some(frame.generation());
        let tracks = input.inference.unwrap_or_default();
        let kept: Vec<FaceTrack> = tracks
            .iter()
            .filter(|t| first || !is_detected(t) || self.previous.contains(&t.id()))
            .copied()
            .collect();
        self.previous = tracks
            .iter()
            .filter(|t| is_detected(t))
            .map(FaceTrack::id)
            .collect();
        let inference = input.inference.map(|_| kept.as_slice());
        self.inner.update(
            &PolicyInput {
                inference,
                ..*input
            },
            &config(),
            plan,
        );
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Keeps the first `MAX_FACES` tracks of a crowd instead of going neutral.
#[derive(Default)]
pub struct TruncatesACrowd {
    inner: CoverPolicy,
}

impl Policy for TruncatesACrowd {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        let inference = input.inference.map(|t| &t[..t.len().min(MAX_FACES)]);
        self.inner.update(
            &PolicyInput {
                inference,
                ..*input
            },
            &config(),
            plan,
        );
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Starts each generation, and each run after a reset, as if its start-up
/// window were already over. A capture silence ends no run, so its note of
/// the generation stays.
#[derive(Default)]
pub struct SkipsTheStartUpWait {
    inner: CoverPolicy,
    generation: Option<CaptureGeneration>,
}

impl Policy for SkipsTheStartUpWait {
    fn update(&mut self, frame: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        if self.generation.replace(frame.generation()) != Some(frame.generation()) {
            warm(&mut self.inner, frame, input, plan);
        }
        self.inner.update(input, &config(), plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
        self.generation = None;
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Carries the last detected faces of a generation into the next one, as
/// predictions under new track ids.
#[derive(Default)]
pub struct KeepsFacesAcrossAGeneration {
    inner: CoverPolicy,
    generation: Option<CaptureGeneration>,
    last: Vec<(PixelRect, CaptureTime)>,
    carried: Vec<(PixelRect, CaptureTime)>,
}

impl Policy for KeepsFacesAcrossAGeneration {
    fn update(&mut self, frame: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        if self.generation.replace(frame.generation()) != Some(frame.generation()) {
            self.carried = std::mem::take(&mut self.last);
        }
        let Ok(tracks) = input.inference else {
            self.inner.update(input, &config(), plan);
            return;
        };
        let now = frame.time();
        let mut all = tracks.to_vec();
        for (id, (rect, seen)) in (1000..).zip(&self.carried) {
            let lost_for = now.checked_duration_since(*seen).unwrap_or_default();
            let observation = Observation::Predicted { lost_for };
            all.extend(FaceTrack::new(TrackId(id), *rect, 0.9, observation));
        }
        let detected = tracks.iter().filter(|t| is_detected(t));
        let detected: Vec<_> = detected.map(|t| (t.rect(), now)).collect();
        if !detected.is_empty() {
            self.last = detected;
        }
        let input = PolicyInput {
            inference: Ok(&all),
            ..*input
        };
        self.inner.update(&input, &config(), plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Forgets every face on an inference error.
#[derive(Default)]
pub struct ForgetsFacesOnAnError {
    inner: CoverPolicy,
}

impl Policy for ForgetsFacesOnAnError {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        if input.inference.is_err() {
            self.inner.reset(plan);
        }
        self.inner.update(input, &config(), plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Takes the tracker's error for any other stage's: the frame is neutral,
/// but no neutral window follows it.
#[derive(Default)]
pub struct OpensNoWindowOnATrackError {
    inner: CoverPolicy,
}

impl Policy for OpensNoWindowOnATrackError {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        let inference = input.inference.map_err(|error| match error.stage {
            Stage::Track => StageError {
                stage: Stage::Detect,
                ..error
            },
            _ => error,
        });
        self.inner.update(
            &PolicyInput {
                inference,
                ..*input
            },
            &config(),
            plan,
        );
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Starts a generation's start-up window at a tracker error that opens the
/// generation, instead of at its first frame with tracks: the real policy is
/// fed an empty frame at the error's stamp, then the error itself.
#[derive(Default)]
pub struct StartsStartUpOnATrackError {
    inner: CoverPolicy,
    generation: Option<CaptureGeneration>,
}

impl Policy for StartsStartUpOnATrackError {
    fn update(&mut self, frame: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        let opens = self.generation != Some(frame.generation());
        let track_error = matches!(input.inference, Err(e) if e.stage == Stage::Track);
        if track_error && opens {
            let empty = PolicyInput {
                inference: Ok(&[]),
                ..*input
            };
            self.inner.update(&empty, &config(), plan);
        }
        if input.inference.is_ok() || track_error {
            self.generation = Some(frame.generation());
        }
        self.inner.update(input, &config(), plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.generation = None;
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Sends the neutral frame for a capture time equal to the last one.
#[derive(Default)]
pub struct RefusesEqualCaptureTimes {
    inner: CoverPolicy,
    last: Option<CaptureTime>,
}

impl Policy for RefusesEqualCaptureTimes {
    fn update(&mut self, frame: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        if self.last.replace(frame.time()) == Some(frame.time()) {
            neutral(input, plan);
        } else {
            self.inner.update(input, &config(), plan);
        }
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Forgets every face, held ones included, when a detection meets a held or
/// remembered region: a held face under a neighbour ends within the grace.
#[derive(Default)]
pub struct ForgetsEveryFaceWhenADetectionMeetsALostRegion {
    inner: CoverPolicy,
    lost_regions: Vec<PixelRect>,
}

impl Policy for ForgetsEveryFaceWhenADetectionMeetsALostRegion {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        let tracks = input.inference.unwrap_or_default();
        let meets = |t: &FaceTrack| {
            let mut regions = self.lost_regions.iter();
            is_detected(t) && regions.any(|r| r.intersection(t.rect()).is_some())
        };
        if tracks.iter().any(meets) {
            self.inner.reset(plan);
        }
        self.inner.update(input, &config(), plan);
        let lost = plan.regions().iter().filter(|r| r.landmarks().is_none());
        self.lost_regions = lost.map(|r| r.rect()).collect();
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// When and where each track of the current generation was last detected,
/// for stand-ins that rebuild lost faces themselves.
#[derive(Default)]
struct LastDetected {
    generation: Option<CaptureGeneration>,
    faces: Vec<(TrackId, PixelRect, CaptureTime)>,
}

impl LastDetected {
    fn update(&mut self, frame: Frame<'_>, input: &PolicyInput<'_>) {
        if self.generation.replace(frame.generation()) != Some(frame.generation()) {
            self.faces.clear();
        }
        for track in input
            .inference
            .unwrap_or_default()
            .iter()
            .filter(|t| is_detected(t))
        {
            self.faces.retain(|(id, _, _)| *id != track.id());
            self.faces.push((track.id(), track.rect(), frame.time()));
        }
    }

    /// Faces not detected in `input`, with their last box and how long they
    /// have been lost.
    fn lost<'a>(
        &'a self,
        frame: Frame<'_>,
        input: &'a PolicyInput<'_>,
    ) -> impl Iterator<Item = (TrackId, PixelRect, Duration)> + 'a {
        let now = frame.time();
        let tracks = input.inference.unwrap_or_default();
        self.faces
            .iter()
            .filter(move |(id, _, _)| !tracks.iter().any(|t| is_detected(t) && t.id() == *id))
            .map(move |(id, rect, seen)| {
                (
                    *id,
                    *rect,
                    now.checked_duration_since(*seen).unwrap_or_default(),
                )
            })
    }
}

fn predicted(id: TrackId, rect: PixelRect, lost_for: Duration) -> Option<FaceTrack> {
    FaceTrack::new(id, rect, 0.9, Observation::Predicted { lost_for })
}

/// Holds a lost face at about its last box instead of enlarging it: each
/// held face goes to a fresh policy as a prediction shrunk to 5/16, which
/// the policy's own doubling brings back to about the box's size.
#[derive(Default)]
pub struct DoesNotEnlargeHeldRegions {
    inner: CoverPolicy,
    last: LastDetected,
}

impl Policy for DoesNotEnlargeHeldRegions {
    fn update(&mut self, frame: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        self.last.update(frame, input);
        if self.inner.update(input, &config(), plan) != PolicyOutput::Holding {
            return;
        }
        let shrink = NonZeroU32::new(16).unwrap_or(NonZeroU32::MIN);
        let held = self
            .last
            .lost(frame, input)
            .filter(|(_, _, lost)| *lost <= GRACE);
        let held = held.filter_map(|(id, rect, lost)| {
            predicted(id, rect.scaled_about_centre(5, shrink), lost)
        });
        let tracks: Vec<FaceTrack> = detected_only(input).into_iter().chain(held).collect();
        decide_afresh(frame, input, &tracks, plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Forgets a remembered face two seconds after its last detection, instead
/// of keeping its region with no time limit.
#[derive(Default)]
pub struct ForgetsRememberedFacesAfterATimeout {
    inner: CoverPolicy,
    last: LastDetected,
}

impl Policy for ForgetsRememberedFacesAfterATimeout {
    fn update(&mut self, frame: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        const TIMEOUT: Duration = Duration::from_secs(2);
        self.last.update(frame, input);
        self.inner.update(input, &config(), plan);
        let lost: Vec<_> = self.last.lost(frame, input).collect();
        if input.inference.is_err() || lost.iter().all(|(_, _, lost)| *lost <= TIMEOUT) {
            return;
        }
        let kept = lost.into_iter().filter(|(_, _, lost)| *lost <= TIMEOUT);
        let kept = kept.filter_map(|(id, rect, lost)| predicted(id, rect, lost));
        let tracks: Vec<FaceTrack> = detected_only(input).into_iter().chain(kept).collect();
        decide_afresh(frame, input, &tracks, plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Sends the neutral frame always.
pub struct AlwaysNeutral;

impl Policy for AlwaysNeutral {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        neutral(input, plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        CoverPolicy::new().reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        CoverPolicy::new().capture_silence(plan);
    }
}

/// Sends `FaceNotFound(StrongBlur)` always, whatever is detected.
pub struct HardWiredToStrongBlur;

impl Policy for HardWiredToStrongBlur {
    fn update(&mut self, frame: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        let input = PolicyInput {
            face_lost: FaceLostSetting::StrongBlur,
            person: PersonSignal::Unknown,
            ..*input
        };
        decide_afresh(frame, &input, &[], plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        CoverPolicy::new().reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        CoverPolicy::new().capture_silence(plan);
    }
}

/// Forgets every face on a capture silence, as on any other capture error.
#[derive(Default)]
pub struct ResetsOnACaptureSilence {
    inner: CoverPolicy,
}

impl Policy for ResetsOnACaptureSilence {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        self.inner.update(input, &config(), plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }
}

/// Only makes the plan neutral on a capture silence: the start-up window
/// stays closed, so a face missed on the first frame after it can be sent
/// under the face-lost setting.
#[derive(Default)]
pub struct KeepsTheStartUpWindowClosedAfterASilence {
    inner: CoverPolicy,
}

impl Policy for KeepsTheStartUpWindowClosedAfterASilence {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        self.inner.update(input, &config(), plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        CoverPolicy::new().reset(plan);
    }
}

/// `input`'s tracks, each with its confirmation set to `confirmed`.
fn confirmed_as(input: &PolicyInput<'_>, confirmed: bool) -> Vec<FaceTrack> {
    let tracks = input.inference.unwrap_or_default();
    tracks.iter().map(|t| t.with_confirmed(confirmed)).collect()
}

/// Decides `input` with every track's confirmation set to `confirmed`.
fn update_confirmed_as(
    policy: &mut CoverPolicy,
    input: &PolicyInput<'_>,
    confirmed: bool,
    plan: &mut CoverPlan,
) {
    let tracks = confirmed_as(input, confirmed);
    let inference = input.inference.map(|_| tracks.as_slice());
    let input = PolicyInput {
        inference,
        ..*input
    };
    policy.update(&input, &config(), plan);
}

/// Remembers every face lost past the grace period, confirmed or not: every
/// track reaches the policy confirmed.
#[derive(Default)]
pub struct RemembersAnUnconfirmedTrack {
    inner: CoverPolicy,
}

impl Policy for RemembersAnUnconfirmedTrack {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        update_confirmed_as(&mut self.inner, input, true, plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Forgets every face lost past the grace period: every track reaches the
/// policy unconfirmed.
#[derive(Default)]
pub struct ForgetsAConfirmedTrack {
    inner: CoverPolicy,
}

impl Policy for ForgetsAConfirmedTrack {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        update_confirmed_as(&mut self.inner, input, false, plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Loses the confirmation its records took before a tracker error. Two
/// policies see the same frames: `real` with the tracker's flags, `stripped`
/// with every flag cleared, deciding into a scratch plan. From the first
/// tracker error on, `stripped` decides the output and gets the tracker's
/// flags, so only what it recorded before the error lacks confirmation.
pub struct DropsConfirmationOnTrackerError {
    real: CoverPolicy,
    stripped: CoverPolicy,
    scratch: CoverPlan,
    after_error: bool,
}

impl Default for DropsConfirmationOnTrackerError {
    fn default() -> Self {
        DropsConfirmationOnTrackerError {
            real: CoverPolicy::new(),
            stripped: CoverPolicy::new(),
            scratch: CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS),
            after_error: false,
        }
    }
}

impl Policy for DropsConfirmationOnTrackerError {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        self.after_error |= matches!(input.inference, Err(e) if e.stage == Stage::Track);
        if self.after_error {
            self.stripped.update(input, &config(), plan);
        } else {
            self.real.update(input, &config(), plan);
            update_confirmed_as(&mut self.stripped, input, false, &mut self.scratch);
        }
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.real.reset(&mut self.scratch);
        self.stripped.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.real.capture_silence(&mut self.scratch);
        self.stripped.capture_silence(plan);
    }
}

// ---------------------------------------------------------------------------
// The health-mask style.

/// What answers a frame's landmark targets.
type Landmarks<'a> = &'a dyn Fn([Option<TrackId>; 2]) -> Result<MaskReadiness, StageError>;

/// Plans every frame through `update`, as if the style were off: no region
/// has a draw choice.
#[derive(Default)]
pub struct PlansWithoutTheStyle {
    inner: CoverPolicy,
}

impl Policy for PlansWithoutTheStyle {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        self.inner.update(input, &config(), plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// A change made to the real policy's plan under the style.
pub trait Rewrite {
    /// Rewrites `plan`, the real policy's plan for a frame whose landmark
    /// targets `landmarks` answers.
    fn rewrite(&mut self, landmarks: Landmarks<'_>, plan: &mut CoverPlan);
    /// A Neutral cause outside a plan: a capture error or silence.
    fn forget(&mut self) {}
}

/// The real policy, its plans under the style changed by `R`.
#[derive(Default)]
pub struct Rewritten<R> {
    inner: CoverPolicy,
    rewrite: R,
}

impl<R: Rewrite> Policy for Rewritten<R> {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        self.inner.update(input, &config(), plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
        self.rewrite.forget();
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
        self.rewrite.forget();
    }

    fn plan_masked(
        &mut self,
        frame: Frame<'_>,
        input: &PolicyInput<'_>,
        landmarks: Landmarks<'_>,
        plan: &mut CoverPlan,
    ) {
        self.inner.plan_masked(frame, input, landmarks, plan);
        self.rewrite.rewrite(landmarks, plan);
    }
}

fn covering(plan: &CoverPlan) -> bool {
    matches!(plan.policy(), PolicyOutput::Covered | PolicyOutput::Holding)
}

fn time_of(plan: &CoverPlan) -> CaptureTime {
    plan.stamp().unwrap().time()
}

/// `plan` with `regions` and, when `stand` is given, a stand request with
/// that `not_before`.
fn rebuild(plan: &mut CoverPlan, regions: &[CoverRegion], stand: Option<CaptureTime>) {
    let (stamp, policy) = (plan.stamp().unwrap(), plan.policy());
    *plan = match stand {
        Some(not_before) => fake_plan_standing(stamp, policy, regions, not_before),
        None => fake_plan(stamp, policy, regions),
    };
}

/// `plan` with its regions and a stand request for `not_before`.
fn standing(plan: &mut CoverPlan, not_before: CaptureTime) {
    let regions = plan.regions().to_vec();
    rebuild(plan, &regions, Some(not_before));
}

fn redrawn(region: &CoverRegion, draw: RegionDraw) -> CoverRegion {
    region_drawn(region.rect(), region.track(), region.landmarks(), draw).unwrap()
}

/// Rewrites the real plan: the first detected face drawn `Blur` (an
/// untrusted face) is drawn `AsStyle` instead.
#[derive(Default)]
pub struct LeavesAnUntrustedFaceUnblurred;

impl Rewrite for LeavesAnUntrustedFaceUnblurred {
    fn rewrite(&mut self, _: Landmarks<'_>, plan: &mut CoverPlan) {
        let blurred = |r: &CoverRegion| r.draw() == RegionDraw::Blur && r.landmarks().is_some();
        let Some(at) = plan.regions().iter().position(blurred) else {
            return;
        };
        let mut regions = plan.regions().to_vec();
        regions[at] = redrawn(&regions[at], RegionDraw::AsStyle);
        let stand = plan.stand().map(|s| s.not_before);
        rebuild(plan, &regions, stand);
    }
}

/// Rewrites the real plan: after a stand ends, it keeps asking to stand,
/// with the same `not_before`, for two seconds more.
#[derive(Default)]
pub struct StandsPastTheBound {
    /// The last request's `not_before` and until when it is repeated.
    last: Option<(CaptureTime, CaptureTime)>,
}

impl Rewrite for StandsPastTheBound {
    fn rewrite(&mut self, _: Landmarks<'_>, plan: &mut CoverPlan) {
        let now = time_of(plan);
        if let Some(request) = plan.stand() {
            let until = now.as_duration() + Duration::from_secs(2);
            self.last = Some((request.not_before, CaptureTime::from_duration(until)));
        } else if !covering(plan) {
            self.last = None;
        } else if let Some((not_before, until)) = self.last
            && now <= until
        {
            standing(plan, not_before);
        }
    }

    fn forget(&mut self) {
        self.last = None;
    }
}

/// Rewrites the real plan: every stand request may use a kept frame from
/// the start of time, before any face's `shown_since`.
#[derive(Default)]
pub struct StandsOnAFrameBeforeShownSince;

impl Rewrite for StandsOnAFrameBeforeShownSince {
    fn rewrite(&mut self, _: Landmarks<'_>, plan: &mut CoverPlan) {
        if plan.stand().is_some() {
            standing(plan, CaptureTime::from_duration(Duration::ZERO));
        }
    }
}

/// Rewrites the real plan: once a live plan was made, it asks to stand on
/// every live plan in which a detected face is blurred, whether or not
/// that face was ever shown masked.
#[derive(Default)]
pub struct StandsForAFaceNeverShownMasked {
    seen_live: bool,
}

impl Rewrite for StandsForAFaceNeverShownMasked {
    fn rewrite(&mut self, _: Landmarks<'_>, plan: &mut CoverPlan) {
        if !covering(plan) {
            self.seen_live &= plan.policy() != PolicyOutput::Neutral;
            return;
        }
        let blurred = |r: &CoverRegion| r.draw() == RegionDraw::Blur && r.landmarks().is_some();
        if plan.stand().is_none() && self.seen_live && plan.regions().iter().any(blurred) {
            standing(plan, time_of(plan));
        }
        self.seen_live = true;
    }

    fn forget(&mut self) {
        self.seen_live = false;
    }
}

/// Rewrites the real plan: it ignores a trusted newcomer in the bound.
/// Once a stand has begun it lasts up to 11 s from the last live plan
/// before it, as for a face alone, so a face trusted during the stand (the
/// rule counts it, making the bound 1 s) does not end it.
#[derive(Default)]
pub struct IgnoresATrustedNewcomerInTheBound {
    last_live: Option<CaptureTime>,
    not_before: Option<CaptureTime>,
}

impl Rewrite for IgnoresATrustedNewcomerInTheBound {
    fn rewrite(&mut self, _: Landmarks<'_>, plan: &mut CoverPlan) {
        self.stand_up_to(Duration::from_secs(11), plan);
    }

    fn forget(&mut self) {
        (self.last_live, self.not_before) = (None, None);
    }
}

impl IgnoresATrustedNewcomerInTheBound {
    /// Once a stand has begun, asks to stand on every covering plan up to
    /// `bound` after the last live plan before it, whatever the faces.
    fn stand_up_to(&mut self, bound: Duration, plan: &mut CoverPlan) {
        let now = time_of(plan);
        if !covering(plan) {
            if plan.policy() == PolicyOutput::Neutral {
                self.forget();
            }
            return;
        }
        if let Some(request) = plan.stand() {
            self.not_before.get_or_insert(request.not_before);
            return;
        }
        let within = |last: CaptureTime| {
            now.checked_duration_since(last)
                .is_some_and(|age| age <= bound)
        };
        match (self.not_before, self.last_live) {
            (Some(not_before), Some(last)) if within(last) => standing(plan, not_before),
            _ => {
                self.not_before = None;
                self.last_live = Some(now);
            }
        }
    }
}

/// Rewrites the real plan: a lone face's stand lasts up to 60 s from the
/// last live plan before it instead of its bound of 11 s.
#[derive(Default)]
pub struct StandsALoneFacePastItsBound(IgnoresATrustedNewcomerInTheBound);

impl Rewrite for StandsALoneFacePastItsBound {
    fn rewrite(&mut self, _: Landmarks<'_>, plan: &mut CoverPlan) {
        self.0.stand_up_to(Duration::from_secs(60), plan);
    }

    fn forget(&mut self) {
        self.0.forget();
    }
}

/// Rewrites the real plan: on the first live plan after a Neutral one it
/// asks to stand again on the last request's `not_before`, from before the
/// Neutral cause.
#[derive(Default)]
pub struct StandsAfterANeutralCause {
    not_before: Option<CaptureTime>,
    after_neutral: bool,
}

impl Rewrite for StandsAfterANeutralCause {
    fn rewrite(&mut self, _: Landmarks<'_>, plan: &mut CoverPlan) {
        if plan.policy() == PolicyOutput::Neutral {
            self.after_neutral = true;
            return;
        }
        if let Some(request) = plan.stand() {
            self.not_before = Some(request.not_before);
        } else if let (true, true, Some(not_before)) =
            (covering(plan), self.after_neutral, self.not_before)
        {
            standing(plan, not_before);
            self.after_neutral = false;
        }
    }

    fn forget(&mut self) {
        self.after_neutral = true;
    }
}

/// Rewrites the real plan: a detected face drawn `Blur` that was masked
/// before is drawn masked again, in its old slot, whenever its mask is
/// `ready`, though it was refused since and is not ready to start.
#[derive(Default)]
pub struct ReTrustsARefusedFaceOnReadyAlone {
    masked: BTreeMap<u32, Slot>,
}

impl Rewrite for ReTrustsARefusedFaceOnReadyAlone {
    fn rewrite(&mut self, landmarks: Landmarks<'_>, plan: &mut CoverPlan) {
        let mut regions = plan.regions().to_vec();
        let mut changed = false;
        for region in &mut regions {
            let Some(track) = region.track() else {
                continue;
            };
            match region.draw() {
                RegionDraw::Mask(slot) => {
                    self.masked.insert(track.0, slot);
                }
                RegionDraw::Blur if region.landmarks().is_some() => {
                    let ready = landmarks([Some(track), None])
                        .is_ok_and(|r| r.targets[0].is_some_and(|t| t.ready));
                    if let (true, Some(slot)) = (ready, self.masked.get(&track.0)) {
                        *region = redrawn(region, RegionDraw::Mask(*slot));
                        changed = true;
                    }
                }
                RegionDraw::Blur | RegionDraw::AsStyle => {}
            }
        }
        if changed {
            let stand = plan.stand().map(|s| s.not_before);
            rebuild(plan, &regions, stand);
        }
    }
}

/// Plans every frame with covering off, whatever the input says.
#[derive(Default)]
pub struct GoesNotCoveringWhileOn {
    inner: CoverPolicy,
}

impl Policy for GoesNotCoveringWhileOn {
    fn update(&mut self, _: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        let input = PolicyInput {
            covering: Covering::Off,
            ..*input
        };
        self.inner.update(&input, &config(), plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}

/// Stops its analysis while covering is off, as an effect that is only an
/// extra may (the precedents of ADR-0004's amendment of 2026-12-13): the
/// frames planned with covering off are never shown to its policy, so the
/// faces seen meanwhile are unknown to it at the switch back. Its plans
/// while off are made through `test_support`, since the real policy fed
/// nothing makes none.
#[derive(Default)]
pub struct ForgetsItsFacesWhileOff {
    inner: CoverPolicy,
}

impl Policy for ForgetsItsFacesWhileOff {
    fn update(&mut self, frame: Frame<'_>, input: &PolicyInput<'_>, plan: &mut CoverPlan) {
        if input.covering == Covering::Off && input.inference.is_ok() {
            *plan = fake_plan(frame.stamp(), PolicyOutput::NotCovering, &[]);
            return;
        }
        self.inner.update(input, &config(), plan);
    }

    fn reset(&mut self, plan: &mut CoverPlan) {
        self.inner.reset(plan);
    }

    fn capture_silence(&mut self, plan: &mut CoverPlan) {
        self.inner.capture_silence(plan);
    }
}
