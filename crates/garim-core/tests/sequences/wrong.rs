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

use std::num::NonZeroU32;
use std::time::Duration;

use garim_core::{
    CaptureGeneration, CaptureTime, CoverMargin, CoverPlan, CoverPolicy, FaceLostSetting,
    FaceTrack, Frame, Observation, PersonSignal, PixelRect, PolicyConfig, PolicyInput,
    PolicyOutput, Recovery, Stage, StageError, TrackId,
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
