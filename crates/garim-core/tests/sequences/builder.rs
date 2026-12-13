// SPDX-License-Identifier: GPL-3.0-or-later
//! Building a sequence from a script, and refusing a script the ledger
//! cannot judge.
//!
//! The builder fills in what a tracker would report. A detected box is the
//! face's true box moved by a fixed, cycling jitter (ByteTrack's measurement
//! noise of h/20, made deterministic so no random numbers are involved). A
//! lost face is predicted at its last reported box for the tracker's one
//! second buffer, then dropped. A track is reported confirmed from the time
//! the script marks with [`Script::confirmed_from`], and unconfirmed before
//! it or with no mark, as a tracker starts every track.
//!
//! Under the health-mask style ([`Script::mask_hold`]) a detected face may
//! be marked ready for a mask ([`Face::ready`], [`Face::ready_not_to_start`]);
//! the runner answers the policy's landmark targets from these marks, and a
//! frame may make at most two faces ready, as the landmark side runs at most
//! two faces a frame.
//!
//! It refuses, at construction, a script that breaks a limit of the ledger:
//! a face under 16 px; a detected face wholly outside the frame (a plan with
//! no region left is neutral, which the ledger does not model); a prediction
//! of an identity before its first accepted detection in the run; two tracks
//! with one id in a frame; more than [`MAX_FACES`] distinct track ids on
//! accepted frames of one run (so the policy's records never fill); and a
//! detected box of another identity inside a lost face's footprint, unless
//! the script declared that face "ended by a neighbour's detection". The
//! footprint covers the largest region the policy may keep for the face, so
//! outside the declared case the policy never ends a remembered region the
//! ledger still requires. It also refuses a face the ledger has taken in
//! whose latest report was unconfirmed, while it is not detected, when its
//! last true box meets another identity's footprint: the ledger requires
//! such a face to show camera pixels once it is past the grace period, which
//! holds only where no other face's region may reach it.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use garim_core::{
    CoverMargin, Covering, FaceLandmarks, FaceLostSetting, FaceTrack, FrameSize, LandmarkPoint,
    Observation, PersonSignal, PixelRect, Stage, StageError, TrackId,
};

use super::{CLOCK_START_MS, FaceAt, FrameStep, MAX_FACES, Sequence, Step};

/// The smallest face a script may place: the jitter of `floor(h / 20)` px
/// stays inside the `Snug` region from this size on.
const MIN_FACE: u32 = 16;
/// How long the tracker predicts a lost face before dropping it.
const TRACKER_BUFFER_MS: u64 = 1000;

/// One face on one scripted frame, by ground-truth identity.
#[derive(Clone, Copy, Debug)]
pub struct Face {
    who: u32,
    truth: Option<PixelRect>,
    report: Report,
    fit: Fit,
}

/// What the landmark side says of a detected face under the health-mask
/// style: neither fact, `ready` only, or `ready` and `ready_to_start`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fit {
    No,
    Keep,
    Yes,
}

/// What the landmark side answers on a frame under the health-mask style.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Landmarks {
    /// Each target as the script's faces say.
    Answer,
    /// Nothing for any target: the model found no face.
    Nothing,
    /// An error: the model failed or timed out.
    Error,
}

#[derive(Clone, Copy, Debug)]
enum Report {
    Detected(u32),
    Lost(u32),
    Unreported,
}

impl Face {
    /// `who` at `truth`, found by the detector and tracked as `track`.
    pub fn detected(who: u32, track: u32, truth: PixelRect) -> Face {
        Face {
            who,
            truth: Some(truth),
            report: Report::Detected(track),
            fit: Fit::No,
        }
    }

    /// This face with a mask that passes both readiness facts.
    #[must_use]
    pub fn ready(self) -> Face {
        Face {
            fit: Fit::Yes,
            ..self
        }
    }

    /// This face with a mask that passes `ready` but not the stricter
    /// `ready_to_start`.
    #[must_use]
    pub fn ready_not_to_start(self) -> Face {
        Face {
            fit: Fit::Keep,
            ..self
        }
    }

    /// `who`, missed by the detector: the tracker predicts `track` at the
    /// last reported box for one second after the last detection, then
    /// drops it. `truth` is where the face is, `None` outside the picture.
    pub fn lost(who: u32, track: u32, truth: Option<PixelRect>) -> Face {
        Face {
            who,
            truth,
            report: Report::Lost(track),
            fit: Fit::No,
        }
    }

    /// `who` at `truth` with no report at all: a hand over the face, or a
    /// track the tracker dropped.
    pub fn unreported(who: u32, truth: PixelRect) -> Face {
        Face {
            who,
            truth: Some(truth),
            report: Report::Unreported,
            fit: Fit::No,
        }
    }
}

/// Why a script was refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refusal {
    /// A face box with a side under 16 px.
    FaceTooSmall { who: u32, at_ms: u64 },
    /// A detected face with no pixel in the frame.
    DetectedOutsideTheFrame { who: u32, at_ms: u64 },
    /// A lost face reported before its identity was detected in the run.
    PredictedBeforeDetected { who: u32, at_ms: u64 },
    /// Two tracks with one id on one frame.
    RepeatedTrackId { track: u32, at_ms: u64 },
    /// More than `MAX_FACES` track ids on accepted frames of one run.
    TooManyTrackIds { at_ms: u64 },
    /// A detected box of `by` inside the footprint of the lost face `lost`.
    NeighbourInFootprint { lost: u32, by: u32, at_ms: u64 },
    /// The last true box of `lost`, not detected and last reported
    /// unconfirmed, meets the footprint of `by`.
    UnconfirmedNotApart { lost: u32, by: u32, at_ms: u64 },
    /// More than two faces marked ready on one frame, or a face marked
    /// ready that is not detected.
    TooManyReady { at_ms: u64 },
}

/// A scenario being written: frames in capture order, with the setting,
/// margin and person signal in force when each is added.
pub struct Script {
    name: &'static str,
    size: FrameSize,
    face_lost: FaceLostSetting,
    margin: CoverMargin,
    person: PersonSignal,
    excused: Vec<u32>,
    confirmed_from: BTreeMap<u32, u64>,
    mask_hold: bool,
    landmarks: Landmarks,
    covering: Covering,
    entries: Vec<Entry>,
}

enum Entry {
    Frame(RawFrame),
    NewGeneration(FrameSize),
    CaptureError,
    CaptureSilence,
}

struct RawFrame {
    at_ms: u64,
    faces: Vec<Face>,
    error: Option<StageError>,
    person: PersonSignal,
    face_lost: FaceLostSetting,
    margin: CoverMargin,
    mask_hold: bool,
    landmarks: Landmarks,
    covering: Covering,
}

impl Script {
    /// An empty script for a 240x135 camera under `face_lost` and `margin`,
    /// with the person signal `Unknown`, as it is until segmentation exists.
    pub fn new(name: &'static str, face_lost: FaceLostSetting, margin: CoverMargin) -> Script {
        Script::sized(name, FrameSize::new(240, 135).unwrap(), face_lost, margin)
    }

    /// As [`Script::new`] for a camera of `size`.
    pub fn sized(
        name: &'static str,
        size: FrameSize,
        face_lost: FaceLostSetting,
        margin: CoverMargin,
    ) -> Script {
        Script {
            name,
            size,
            face_lost,
            margin,
            person: PersonSignal::Unknown,
            excused: Vec::new(),
            confirmed_from: BTreeMap::new(),
            mask_hold: false,
            landmarks: Landmarks::Answer,
            covering: Covering::On,
            entries: Vec::new(),
        }
    }

    /// The frames added from now on go through the health-mask style's two
    /// phases (`CoverPolicy::observe`, then `Observed::plan`).
    pub fn mask_hold(&mut self) {
        self.mask_hold = true;
    }

    /// The frames added from now on go through `CoverPolicy::update`: the
    /// style is switched off.
    pub fn style_off(&mut self) {
        self.mask_hold = false;
    }

    /// The user's covering switch for the frames added from now on.
    pub fn covering(&mut self, covering: Covering) {
        self.covering = covering;
    }

    /// What the landmark side answers on the frames added from now on.
    pub fn landmarks(&mut self, answer: Landmarks) {
        self.landmarks = answer;
    }

    /// The setting and margin for the frames added from now on.
    pub fn set(&mut self, face_lost: FaceLostSetting, margin: CoverMargin) {
        (self.face_lost, self.margin) = (face_lost, margin);
    }

    /// The person signal for the frames added from now on.
    pub fn person(&mut self, person: PersonSignal) {
        self.person = person;
    }

    /// Declares `who` "ended by a neighbour's detection": a neighbour may be
    /// detected inside its footprint, and from the first frame that happens
    /// while it is remembered the ledger no longer requires its last box.
    pub fn excuse(&mut self, who: u32) {
        self.excused.push(who);
    }

    /// The tracker reports `track` confirmed on every report at or after
    /// `at_ms` after the sequence's start; with no mark it never does. A
    /// track id names one track for the whole script, so a new generation's
    /// tracks get ids of their own.
    pub fn confirmed_from(&mut self, track: u32, at_ms: u64) {
        self.confirmed_from.insert(track, at_ms);
    }

    /// A frame `at_ms` after the sequence's start, with `faces`.
    pub fn frame(&mut self, at_ms: u64, faces: &[Face]) {
        self.push_frame(at_ms, faces, None);
    }

    /// A frame whose inference failed with `error`.
    pub fn error(&mut self, at_ms: u64, error: StageError, faces: &[Face]) {
        self.push_frame(at_ms, faces, Some(error));
    }

    fn push_frame(&mut self, at_ms: u64, faces: &[Face], error: Option<StageError>) {
        self.entries.push(Entry::Frame(RawFrame {
            at_ms,
            faces: faces.to_vec(),
            error,
            person: self.person,
            face_lost: self.face_lost,
            margin: self.margin,
            mask_hold: self.mask_hold,
            landmarks: self.landmarks,
            covering: self.covering,
        }));
    }

    /// A device switch or size change to a camera of `size`.
    pub fn new_generation(&mut self, size: FrameSize) {
        self.entries.push(Entry::NewGeneration(size));
    }

    /// A capture error that brings no frame.
    pub fn capture_error(&mut self) {
        self.entries.push(Entry::CaptureError);
    }

    /// A capture timeout: no frame came in time from the same camera. The
    /// run goes on, and so does the tracker: its ids, the faces it knows and
    /// what it last reported stand.
    pub fn silence(&mut self) {
        self.entries.push(Entry::CaptureSilence);
    }

    /// The sequence, or the first rule the script breaks.
    pub fn build(self) -> Result<Sequence, Refusal> {
        let mut checker = Checker::new(self.size, &self.excused, &self.confirmed_from);
        let mut steps = Vec::new();
        for entry in self.entries {
            steps.push(match entry {
                Entry::Frame(raw) => Step::Frame(checker.frame(raw)?),
                Entry::NewGeneration(size) => {
                    checker.forget();
                    checker.size = size;
                    Step::NewGeneration(size)
                }
                Entry::CaptureError => {
                    checker.forget();
                    Step::CaptureError
                }
                Entry::CaptureSilence => Step::CaptureSilence,
            });
        }
        Ok(Sequence {
            name: self.name,
            size: self.size,
            steps,
        })
    }
}

/// The jitter for a face whose larger side is `h`: `floor(h / 20)` px.
pub fn jitter(face: PixelRect) -> u32 {
    face.width.max(face.height) / 20
}

/// The box the detector reports for `truth` on a frame of jitter `phase`
/// (0, 1 or 2). Over the three phases the centre moves by `-j`, `0` and `+j`
/// on each axis and the size changes by `-j`, `0` and `+j`, arranged so that
/// the half pixel an odd size change adds never moves the centre further
/// than `j` on either axis.
pub fn jittered(truth: PixelRect, phase: usize) -> PixelRect {
    let j = jitter(truth) as i32;
    let (dx, dy, dsize) = [(j, 0, -j), (0, -j, j), (-j, j, 0)][phase % 3];
    PixelRect {
        x: truth.x + dx - dsize / 2,
        y: truth.y + dy - dsize / 2,
        width: truth.width.saturating_add_signed(dsize),
        height: truth.height.saturating_add_signed(dsize),
    }
}

/// How far a lost face's footprint reaches beyond its boxes:
/// `ceil(1.5 (h + 2j)) + 3j + 3` px for a face whose larger side is `h`.
/// 1.5 face heights is the widest held region (`VeryGenerous`); `h + 2j`
/// allows for the reported box being larger than the true one, `3j` for the
/// neighbour's own jitter and the reported box's offset, and 3 px for
/// outward rounding. 39 px for a 20 px face.
pub(super) fn reach(truth: PixelRect) -> u32 {
    let (h, j) = (truth.width.max(truth.height), jitter(truth));
    (3 * (h + 2 * j)).div_ceil(2) + 3 * j + 3
}

pub(super) fn grown(rect: PixelRect, by: u32) -> PixelRect {
    PixelRect {
        x: rect.x - by as i32,
        y: rect.y - by as i32,
        width: rect.width + 2 * by,
        height: rect.height + 2 * by,
    }
}

fn union(a: PixelRect, b: PixelRect) -> PixelRect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    let right = (a.x + a.width as i32).max(b.x + b.width as i32);
    let bottom = (a.y + a.height as i32).max(b.y + b.height as i32);
    PixelRect {
        x,
        y,
        width: (right - x) as u32,
        height: (bottom - y) as u32,
    }
}

/// Five landmarks at the box's centre: the policy only carries them.
fn landmarks(rect: PixelRect) -> FaceLandmarks {
    let centre = LandmarkPoint {
        x: rect.x + rect.width as i32 / 2,
        y: rect.y + rect.height as i32 / 2,
    };
    FaceLandmarks {
        right_eye: centre,
        left_eye: centre,
        nose_tip: centre,
        mouth_right: centre,
        mouth_left: centre,
    }
}

/// A face detected on an accepted frame of the run: its last true box and
/// the union of that box and the boxes predicted for it since.
struct Known {
    truth: PixelRect,
    area: PixelRect,
}

/// The builder's view of a run, to fill in reports and check the rules.
struct Checker<'a> {
    size: FrameSize,
    excused: &'a [u32],
    confirmed_from: &'a BTreeMap<u32, u64>,
    frames: usize,
    latest_ms: Option<u64>,
    /// When and where the tracker last saw each identity detected.
    reported: BTreeMap<u32, (u64, PixelRect)>,
    known: BTreeMap<u32, Known>,
    /// Whether each identity's latest report on an accepted frame of the run
    /// was confirmed.
    latest_confirmed: BTreeMap<u32, bool>,
    ids: BTreeSet<u32>,
}

impl<'a> Checker<'a> {
    fn new(
        size: FrameSize,
        excused: &'a [u32],
        confirmed_from: &'a BTreeMap<u32, u64>,
    ) -> Checker<'a> {
        Checker {
            size,
            excused,
            confirmed_from,
            frames: 0,
            latest_ms: None,
            reported: BTreeMap::new(),
            known: BTreeMap::new(),
            latest_confirmed: BTreeMap::new(),
            ids: BTreeSet::new(),
        }
    }

    /// A new generation or a capture error ends the run.
    fn forget(&mut self) {
        self.latest_ms = None;
        self.reported.clear();
        self.known.clear();
        self.latest_confirmed.clear();
        self.ids.clear();
    }

    fn frame(&mut self, raw: RawFrame) -> Result<FrameStep, Refusal> {
        let at_ms = CLOCK_START_MS + raw.at_ms;
        let phase = self.frames;
        self.frames += 1;
        let mut faces = Vec::new();
        let mut tracks = Vec::new();
        let mut predicted = Vec::new();
        for face in &raw.faces {
            let (at, track) = self.report(face, at_ms, phase, raw.error.is_none())?;
            faces.push(at);
            if let Some(track) = track {
                if let Observation::Predicted { .. } = track.observation() {
                    predicted.push((face.who, track.rect()));
                }
                tracks.push(track);
            }
        }
        if faces.iter().filter(|f| f.ready).count() > 2 {
            return Err(Refusal::TooManyReady { at_ms });
        }
        let ids: Vec<u32> = tracks.iter().map(|t| t.id().0).collect();
        if let Some(track) = ids
            .iter()
            .enumerate()
            .find_map(|(at, id)| ids[at + 1..].contains(id).then_some(*id))
        {
            return Err(Refusal::RepeatedTrackId { track, at_ms });
        }
        let neighbour_hits = if self.accepts(at_ms, raw.error, tracks.len()) {
            self.ids.extend(ids);
            if self.ids.len() > MAX_FACES {
                return Err(Refusal::TooManyTrackIds { at_ms });
            }
            self.record(&faces, &predicted, at_ms)?
        } else {
            Vec::new()
        };
        Ok(FrameStep {
            at_ms,
            faces,
            tracks,
            error: raw.error,
            person: raw.person,
            face_lost: raw.face_lost,
            margin: raw.margin,
            neighbour_hits,
            mask_hold: raw.mask_hold,
            landmarks: raw.landmarks,
            covering: raw.covering,
        })
    }

    /// The face on this frame and the track the tracker reports for it.
    fn report(
        &mut self,
        face: &Face,
        at_ms: u64,
        phase: usize,
        inferred: bool,
    ) -> Result<(FaceAt, Option<FaceTrack>), Refusal> {
        let who = face.who;
        if face.truth.is_some_and(|t| t.width.min(t.height) < MIN_FACE) {
            return Err(Refusal::FaceTooSmall { who, at_ms });
        }
        let mut at = FaceAt {
            who,
            truth: face.truth,
            detected: None,
            track: None,
            confirmed: false,
            ready: false,
            ready_to_start: false,
        };
        let track = match face.report {
            Report::Detected(track) => {
                let truth = face.truth.unwrap();
                if truth.clamped_to(self.size).is_none() {
                    return Err(Refusal::DetectedOutsideTheFrame { who, at_ms });
                }
                let rect = jittered(truth, phase);
                if inferred {
                    self.reported.insert(who, (at_ms, rect));
                }
                at.detected = Some(rect);
                (at.ready, at.ready_to_start) = match face.fit {
                    Fit::No => (false, false),
                    Fit::Keep => (true, false),
                    Fit::Yes => (true, true),
                };
                let observation = Observation::Detected(landmarks(rect));
                FaceTrack::new(TrackId(track), rect, 0.9, observation)
            }
            Report::Lost(track) => {
                let (Some(&(since, rect)), true) =
                    (self.reported.get(&who), self.known.contains_key(&who))
                else {
                    return Err(Refusal::PredictedBeforeDetected { who, at_ms });
                };
                let lost_ms = at_ms.saturating_sub(since);
                let lost_for = Duration::from_millis(lost_ms);
                let observation = Observation::Predicted { lost_for };
                (lost_ms <= TRACKER_BUFFER_MS)
                    .then(|| FaceTrack::new(TrackId(track), rect, 0.9, observation))
                    .flatten()
            }
            Report::Unreported => None,
        };
        let track = track.map(|t| t.with_confirmed(self.confirmed(t.id().0, at_ms)));
        if let Some(track) = track {
            (at.track, at.confirmed) = (Some(track.id().0), track.confirmed());
        }
        Ok((at, track))
    }

    /// Whether `track` is reported confirmed at capture time `at_ms`.
    fn confirmed(&self, track: u32, at_ms: u64) -> bool {
        self.confirmed_from
            .get(&track)
            .is_some_and(|from| at_ms >= CLOCK_START_MS + from)
    }

    /// Whether the policy records this frame's tracks: inference succeeded,
    /// time did not go back, and the frame is not a crowd. Moves the latest
    /// time as the policy does, crowd frames and tracker errors included
    /// (ADR-0004: a tracker error passes the time check).
    fn accepts(&mut self, at_ms: u64, error: Option<StageError>, tracks: usize) -> bool {
        let back = self.latest_ms.is_some_and(|latest| at_ms < latest);
        let tracker_error = error.is_some_and(|e| e.stage == Stage::Track);
        if back || (error.is_some() && !tracker_error) {
            return false;
        }
        self.latest_ms = Some(at_ms);
        error.is_none() && tracks <= MAX_FACES
    }

    /// Takes in an accepted frame and checks every lost face's footprint
    /// against the other identities' detected boxes. Returns the declared
    /// faces a neighbour met.
    fn record(
        &mut self,
        faces: &[FaceAt],
        predicted: &[(u32, PixelRect)],
        at_ms: u64,
    ) -> Result<Vec<u32>, Refusal> {
        for (who, rect) in predicted {
            if let Some(known) = self.known.get_mut(who) {
                known.area = union(known.area, *rect);
            }
        }
        for face in faces.iter().filter(|f| f.track.is_some()) {
            self.latest_confirmed.insert(face.who, face.confirmed);
        }
        let mut hits = Vec::new();
        for (lost, known) in &self.known {
            if faces.iter().any(|f| f.who == *lost && f.detected.is_some()) {
                continue;
            }
            let footprint = grown(known.area, reach(known.truth));
            let inside = |f: &&FaceAt| {
                f.who != *lost
                    && f.detected
                        .is_some_and(|d| footprint.intersection(d).is_some())
            };
            if let Some(by) = faces.iter().find(inside) {
                if !self.excused.contains(lost) {
                    return Err(Refusal::NeighbourInFootprint {
                        lost: *lost,
                        by: by.who,
                        at_ms,
                    });
                }
                hits.push(*lost);
            }
        }
        self.check_unconfirmed_apart(faces, at_ms)?;
        for face in faces {
            if let (Some(truth), Some(_)) = (face.truth, face.detected) {
                self.known.insert(face.who, Known { truth, area: truth });
            }
        }
        Ok(hits)
    }

    /// Refuses the frame if a known identity whose latest report was
    /// unconfirmed is not detected and its last true box meets another
    /// identity's footprint: around the box it is detected at now, or around
    /// its known area while it is lost.
    fn check_unconfirmed_apart(&self, faces: &[FaceAt], at_ms: u64) -> Result<(), Refusal> {
        let detected_now = |who: u32| faces.iter().any(|f| f.who == who && f.detected.is_some());
        let footprints = faces
            .iter()
            .filter_map(|f| Some((f.who, grown(f.detected?, reach(f.truth?)))))
            .chain(
                self.known
                    .iter()
                    .filter(|(who, _)| !detected_now(**who))
                    .map(|(who, k)| (*who, grown(k.area, reach(k.truth)))),
            );
        for (lost, known) in &self.known {
            if detected_now(*lost) || self.latest_confirmed.get(lost) != Some(&false) {
                continue;
            }
            let meets = |(by, footprint): &(u32, PixelRect)| {
                by != lost && footprint.intersection(known.truth).is_some()
            };
            if let Some((by, _)) = footprints.clone().find(meets) {
                return Err(Refusal::UnconfirmedNotApart {
                    lost: *lost,
                    by,
                    at_ms,
                });
            }
        }
        Ok(())
    }
}
