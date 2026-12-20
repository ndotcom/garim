// SPDX-License-Identifier: GPL-3.0-or-later
//! The cover-policy state machine (ADR-0004): from one frame's face tracks,
//! person signal and user settings to that frame's [`CoverPlan`].
//!
//! Invariants:
//! - Every face detected in a frame is covered in that frame's plan, or the
//!   plan is `Neutral`, except under the candidate rule (ADR-0004's
//!   amendment of 2026-12-20): the first detection of a track that is not
//!   confirmed (the first the cover policy has taken in since it was last
//!   made anew), in a frame that holds a detected face confirmed by that
//!   frame, gets no region. A face lost within the grace period is held,
//!   enlarged, except a record the candidate rule releases: one of an
//!   unconfirmed track of which the policy took in one detection only, not
//!   held while a confirmed face is detected, or held since no earlier.
//! - The candidate rule keeps, per record, two bits (first of its track;
//!   released) and the ids of at most `MAX_FACES` tracks it took a
//!   detection of; no geometry. A plan from which it withheld a region, or
//!   in which a released record is alive, is marked as never kept for the
//!   freeze ([`crate::CoverInput::may_freeze`]).
//! - A face lost past the grace period is remembered at its last position,
//!   with no time limit, only if its track is confirmed: the tracker
//!   confirmed it (a run of detections spanning at least 0.3 s, with at
//!   least 3 detections and never two processed frames in a row without
//!   one), or a detection of it ended a confirmed remembered face. An
//!   unconfirmed face is held for the grace period and then forgotten.
//!   While another face is detected or held, a remembered face's region
//!   stays covered under every face-lost setting; once no face is detected
//!   or held, the setting decides the whole frame.
//! - Camera pixels pass through the whole frame (`NoPerson`,
//!   `FaceNotFound(ShowAsIs)`) only while no face is detected or held, or as
//!   `NotCovering` only while the input says the user switched covering
//!   off; under `Covered` and `Holding` only outside the regions, where the
//!   candidate rule's withheld or released faces may be.
//! - Every error, every input that breaks the tracker's contract and every
//!   frame the table cannot hold gives `Neutral`, never the raw frame.
//! - Time comes only from the frames' stamps (ADR-0017); nothing here reads a
//!   clock. After construction an update allocates nothing: the records are a
//!   fixed array, and the caller sizes the plan with
//!   [`CoverPolicy::MAX_REGIONS`].
//! - No landmark is stored between frames, and nothing here logs.

use std::num::NonZeroU32;
use std::time::Duration;

use crate::cover::{CoverMargin, CoverPlan, CoverRegion};
use crate::error::{Stage, StageError};
use crate::frame::{CaptureGeneration, CaptureTime, FrameStamp};
use crate::geometry::PixelRect;
use crate::signal::{Covering, FaceLostSetting, PersonSignal, PolicyConfig, PolicyOutput};
use crate::track::{FaceTrack, Observation, TrackId};

mod hold;
mod light;

use hold::{Hold, MaskState};
pub use hold::{LandmarkTarget, MaskReadiness, Observed};
use light::SceneLight;
pub use light::{LightSample, MASK_LIGHT_X_MAX};

/// Face records: tracks of this frame plus faces remembered past the grace
/// period, which outlive their tracks.
const RECORDS: usize = 2 * CoverPolicy::MAX_FACES;

const FIVE: NonZeroU32 = match NonZeroU32::new(5) {
    Some(five) => five,
    None => NonZeroU32::MIN,
};

/// One frame's input to the policy. Everything here is per frame: the policy
/// stores no setting, so a changed setting applies from the next frame on.
#[derive(Clone, Copy, Debug)]
pub struct PolicyInput<'a> {
    /// The frame the tracks were computed from. The plan is stamped with it,
    /// and its capture time is the only time the policy sees.
    pub stamp: FrameStamp,
    /// The tracker's tracks for this frame (at most one per id), or the error
    /// of any inference stage (detect, track, segment, pose). An empty slice
    /// means "the model found nothing".
    ///
    /// A `Track`-stage error means the tracker has dropped every track: for
    /// more detections than [`CoverPolicy::MAX_FACES`], for more held and
    /// new tracks together than that, for a capture time earlier than the
    /// previous frame's, or when the generation has used up its ids. The
    /// frame is `Neutral` and so are the frames of one grace period after
    /// it, as after a frame refused for its tracks (ADR-0004), unless its
    /// capture time is earlier than the last accepted one, which only makes
    /// that frame `Neutral`. Tracker errors that keep coming, as from a crowd
    /// that stays above the limit, keep extending that window, so the output
    /// stays `Neutral` while they last. A tracker error does not start a
    /// generation's start-up window; its first frame with tracks does.
    /// Errors of other stages make only their own frame `Neutral`. The
    /// detector's own error for more detections than it decodes is a
    /// `Detect` error and opens no window: that limit lies far above
    /// `MAX_FACES`, beyond any webcam picture, and ADR-0004 names the
    /// tracker's error.
    pub inference: Result<&'a [FaceTrack], StageError>,
    /// Whether a person is in the picture. Read only when `inference` is
    /// `Ok`. `Absent` may come only from a person-presence result for this
    /// frame; without one the caller passes `Unknown`, which the policy
    /// treats as "maybe present" and never turns into `NoPerson`.
    pub person: PersonSignal,
    /// What to send once no face is detected or held.
    pub face_lost: FaceLostSetting,
    /// How far the cover reaches beyond each face box.
    pub margin: CoverMargin,
    /// The user's switch for this frame. `Off` replaces every output but
    /// `Neutral` by `NotCovering`; the records (and the health-mask style's
    /// landmark targets aside, its hold) are kept exactly as under `On`.
    pub covering: Covering,
}

/// The cover-policy state machine. One lives on the inference thread and is
/// fed every processed frame in capture order.
///
/// Rows, checked in this order for every frame (ADR-0004 and the A1a design):
/// an inference error (E1), capture time going backwards within a generation
/// (T1), a new generation (G1), more than [`CoverPolicy::MAX_FACES`] tracks
/// or a repeated track id (C1), a new track with no free record (C2), the
/// neutral window of one grace period after a C1 or C2 frame or a tracker
/// error that passed T1 and G1, then the
/// outputs for detected, held and remembered faces (R1 to R10).
#[derive(Clone, Debug)]
pub struct CoverPolicy {
    /// `None` at start-up: before the first frame, or after a reset.
    run: Option<Run>,
    faces: [Option<Face>; RECORDS],
    /// The ids of tracks that took confirmation by inheritance (a detection
    /// of the track ended a confirmed remembered record), each at most once.
    /// An id stays while the tracker reports it; one no track of a frame
    /// reports is dropped at the start of `record`. At most `MAX_FACES`
    /// tracks are reported and the ids are unique, so the table cannot
    /// overflow. Cleared with every record by `reset` and on a new
    /// generation; kept through a capture silence.
    inherited: [Option<TrackId>; CoverPolicy::MAX_FACES],
    /// The ids of tracks the policy took a detection of (the candidate
    /// rule, ADR-0004's amendment of 2026-12-20), each at most once. Added
    /// at the end of `apply`; an id no track of a frame reports is dropped
    /// at the start of `record`. At most `MAX_FACES` tracks are reported and
    /// the ids are unique, so the table cannot overflow. Cleared with every
    /// record by `reset` and on a new generation; kept through a capture
    /// silence.
    seen: [Option<TrackId>; CoverPolicy::MAX_FACES],
    /// Whether this frame holds a qualifying face for the candidate rule: a
    /// track detected in it, confirmed for the policy as of this frame (the
    /// tracker's flag, or inheritance before it), whose region lies at least
    /// partly inside the frame. Set by `record`; read by the plan builders,
    /// which under the health-mask style run after `observe`.
    beside_confirmed: bool,
    /// The health-mask style's frame-level state (`hold.rs`). `None` until
    /// [`CoverPolicy::observe`] starts one; every reset sets it back to
    /// `None` with every record's mask state.
    hold: Option<Hold>,
    /// The health-mask style's state of each record, by the record's index
    /// in `faces` (`hold.rs`); all `NONE` while the style is off. Kept beside
    /// the records, not in them: the record is copied by value in the scans
    /// below, and holding this state made `update` about twice as slow.
    ///
    /// Invariant: while `hold` is `None`, every entry is `MaskState::NONE`.
    /// Only the style's phases write another state, and only while a hold
    /// exists; every path that ends the hold (`drop_hold`, a new generation,
    /// `reset`) clears the whole table. So the per-record clears where a
    /// record is created or freed are made only while a hold exists, and
    /// `update` with the style off writes nothing here; with them a state
    /// never outlives its face or passes to another. Any code that moves a
    /// record to another index must move `masks[i]` with it; today no code
    /// moves a record.
    masks: [MaskState; RECORDS],
    /// The scene light (`light.rs`), fed through [`Observed::feed_light`]
    /// and read by the health-mask style's plans. Cleared with the policy
    /// (`new`, `reset`) and on a new capture generation; kept through an
    /// error, a capture silence and the style's hold being dropped.
    light: SceneLight,
    /// Test only: never set a record's `refused` bit, to show that with
    /// both readiness facts equal the bit changes no plan.
    #[cfg(test)]
    never_refused: bool,
    /// Test only: the reference policy without the candidate rule, which no
    /// record is ever first of its track under.
    #[cfg(test)]
    without_candidate_rule: bool,
}

#[derive(Clone, Copy, Debug)]
struct Run {
    generation: CaptureGeneration,
    /// The first frame of the generation with tracks (not an error), which
    /// opens the start-up window; `None` while the run has seen only a
    /// tracker error, or since a capture silence, until the next frame with
    /// tracks that row T1 accepts; `None` counts as inside the window.
    started: Option<CaptureTime>,
    /// The latest capture time accepted; never moved back.
    last: CaptureTime,
    /// Frames up to this time are `Neutral`: one grace period after the
    /// last frame refused for its tracks (C1, C2) or the last tracker error,
    /// whose faces no record holds. `CaptureTime` of `Duration::MAX` when the sum overflowed, so
    /// the window lasts until a new generation or a reset.
    neutral_until: Option<CaptureTime>,
}

/// One face the policy keeps covering. Holds a box and times, never a
/// landmark.
#[derive(Clone, Copy, Debug)]
struct Face {
    /// `None` once another box took over the id (a reused id), so that id
    /// can never match this record again.
    track: Option<TrackId>,
    /// The face box when last detected (the predicted box if never), kept
    /// unclipped so a face half outside the frame grows from its true centre.
    last_box: PixelRect,
    /// When the face was last detected (for a face first seen as a
    /// prediction, when the tracker says it was lost). Never later than the
    /// run's `last`, since earlier frames are refused (T1).
    last_detected: CaptureTime,
    /// What the tracker said about this face in the current frame.
    this_frame: Report,
    /// Never cleared: on a frame the policy accepted, the record took in a
    /// report of a track confirmed for the policy (the tracker's flag, or
    /// the track's id in `inherited`). Only a confirmed record is kept past
    /// the grace period.
    confirmed: bool,
    /// Made from a detection of a track whose id was not in `seen`, outside
    /// a neutral window and the first frame of a run (the candidate rule,
    /// ADR-0004's amendment of 2026-12-20). Cleared at the record's next
    /// detection.
    first_of_track: bool,
    /// Released by the candidate rule in this frame: no region, not held.
    /// Assigned every frame the records are brought up to; cleared with
    /// `first_of_track`.
    released: bool,
}

#[derive(Clone, Copy, Debug)]
enum Report {
    Unreported,
    Detected,
    Predicted(PixelRect),
}

/// How a record stands in the current frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    /// Its track is detected in this frame.
    Detected,
    /// Lost, within the grace period.
    Held,
    /// Lost past the grace period.
    Remembered,
}

/// Where a track of the current frame goes in the records.
#[derive(Clone, Copy, Debug)]
enum Placement {
    /// It continues the record in this slot.
    Kept(usize),
    /// A prediction a detection of this frame stands for: it continues a
    /// remembered record that detection ends, or it has no record, was lost
    /// past the grace period and lies under that detection. It adds no
    /// record and no region; the detection's region covers the face there.
    Absorbed,
    /// A prediction of a track not confirmed for the policy, lost past the
    /// grace period, that no record holds: it adds no record and no region.
    Forgotten,
    /// It needs a free slot.
    New,
}

impl Face {
    /// The record a track starts, confirmed when the track is confirmed for
    /// the policy. A face first seen as a prediction counts as lost since
    /// the tracker's `lost_for`.
    fn first_seen(track: &FaceTrack, now: CaptureTime, confirmed: bool) -> Face {
        let (last_detected, this_frame) = match track.observation() {
            Observation::Detected(_) => (now, Report::Detected),
            Observation::Predicted { lost_for } => {
                let since = now.as_duration().saturating_sub(lost_for);
                (
                    CaptureTime::from_duration(since),
                    Report::Predicted(track.rect()),
                )
            }
        };
        Face {
            track: Some(track.id()),
            last_box: track.rect(),
            last_detected,
            this_frame,
            confirmed,
            first_of_track: false,
            released: false,
        }
    }

    /// Takes in this frame's track of the same face. A prediction changes
    /// nothing kept but the confirmation: the policy measures the loss from
    /// its own last detection, not from the tracker's `lost_for`.
    fn update(&mut self, track: &FaceTrack, now: CaptureTime, confirmed: bool) {
        self.confirmed |= confirmed;
        if !is_detected(track) {
            return;
        }
        // A box under 2x2 is no position to grow a held region from; the
        // detector's minimum size keeps real faces far above it.
        let rect = track.rect();
        if rect.width >= 2 && rect.height >= 2 {
            self.last_box = rect;
        }
        self.last_detected = now;
        self.this_frame = Report::Detected;
        self.first_of_track = false;
        self.released = false;
    }

    /// The region covered while the face is held or remembered.
    fn region(&self, margin: CoverMargin) -> PixelRect {
        let predicted = match self.this_frame {
            Report::Predicted(rect) => Some(rect),
            Report::Unreported | Report::Detected => None,
        };
        held_region_for(self.last_box, predicted, margin)
    }

    /// Held for the policy's grace period counted from the last detection,
    /// then remembered, whether or not the tracker still predicts the face:
    /// the policy's grace period decides, not the tracker's buffer, which
    /// serves only the continuity of ids.
    fn class(&self, now: CaptureTime, grace: Duration) -> Class {
        if matches!(self.this_frame, Report::Detected) {
            return Class::Detected;
        }
        // Row T1 keeps `last_detected <= now` within a generation; if it
        // ever failed, holding still covers the face.
        match now.checked_duration_since(self.last_detected) {
            Some(elapsed) if elapsed > grace => Class::Remembered,
            Some(_) | None => Class::Held,
        }
    }

    /// Whether `track` is this face again. The tracker's id decides, except
    /// that a detected box away from the face's region is a new face under a
    /// reused id.
    fn continues(&self, track: &FaceTrack, margin: CoverMargin) -> bool {
        self.track == Some(track.id())
            && match track.observation() {
                Observation::Predicted { .. } => true,
                Observation::Detected(_) => {
                    self.region(margin).intersection(track.rect()).is_some()
                }
            }
    }

    /// The track a held or remembered region carries, so a cover never
    /// joins two faces under one id: the record's id while it still owns it
    /// (`None` once a new box elsewhere took the id over), and for a
    /// remembered face only while the tracker still reports it. A detected
    /// face's region carries its track's id.
    fn region_track(&self, class: Class) -> Option<TrackId> {
        match (class, self.this_frame) {
            (Class::Remembered, Report::Unreported) => None,
            _ => self.track,
        }
    }
}

impl CoverPolicy {
    /// Tracks accepted in one frame. The tracker sends every track it has;
    /// above this number the frame is `Neutral`, never truncated, so no
    /// face is dropped.
    pub const MAX_FACES: usize = 32;

    /// The most regions one update pushes: one per record, and the records
    /// are the frame's tracks plus remembered faces. Build the plan with
    /// `CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS)` so an update
    /// never grows it.
    pub const MAX_REGIONS: usize = RECORDS;

    /// The start-up state: no record and no run. Allocates nothing.
    pub const fn new() -> CoverPolicy {
        CoverPolicy {
            run: None,
            faces: [None; RECORDS],
            inherited: [None; CoverPolicy::MAX_FACES],
            seen: [None; CoverPolicy::MAX_FACES],
            beside_confirmed: false,
            hold: None,
            masks: [MaskState::NONE; RECORDS],
            light: SceneLight::new(),
            #[cfg(test)]
            never_refused: false,
            #[cfg(test)]
            without_candidate_rule: false,
        }
    }

    /// Decides the plan for `input`'s frame, writes it into `plan` (begun
    /// with `input.stamp`) and returns its policy, which equals
    /// `plan.policy()`. A detected face may get no region, and a held one
    /// none, under the candidate rule (see the module's invariants); such a
    /// plan is marked as never kept for the freeze.
    ///
    /// Gives `Neutral`, changing no record, for an inference error and for a
    /// capture time earlier than the last accepted one in the same
    /// generation (until the time catches up). Gives `Neutral`, changing no
    /// record, for more than [`CoverPolicy::MAX_FACES`] tracks, a repeated
    /// track id, or a new track that finds every record taken, and then for
    /// one grace period after the last such frame, while the detections of
    /// those frames that fit are recorded; a tracker error opens the same
    /// window (see [`PolicyInput::inference`]). A new generation forgets every
    /// face, ends that window and opens a start-up window of one grace
    /// period from its first frame with tracks, and again from the first
    /// frame with tracks after a [`CoverPolicy::capture_silence`], during
    /// which a frame with no face detected or held is `Neutral`. A `Covered`
    /// or `Holding` plan whose regions all fall outside the frame becomes
    /// `Neutral`. A record whose track was never confirmed (see
    /// [`FaceTrack::confirmed`], or a detection of the track that ended a
    /// confirmed remembered face) is freed once lost past the grace period;
    /// if the tracker still predicts that track within its own count of the
    /// grace period (which can be shorter than the policy's after frames the
    /// policy did not take in), the prediction makes the record again and
    /// it is held for the rest of that grace. Plans without the health-mask
    /// style (every region [`RegionDraw::AsStyle`](crate::RegionDraw::AsStyle), no stand request) and
    /// forgets that style's hold, if [`CoverPolicy::observe`] began one.
    /// With [`Covering::Off`] every output these rules decide other than
    /// `Neutral` becomes `NotCovering`, a plan with no region, while the
    /// records advance exactly as with `On`; a frame whose regions would
    /// all fall outside the frame is then `NotCovering`, not `Neutral`.
    /// Never panics and, with a plan of `MAX_REGIONS` capacity, never
    /// allocates.
    pub fn update(
        &mut self,
        input: &PolicyInput<'_>,
        config: &PolicyConfig,
        plan: &mut CoverPlan,
    ) -> PolicyOutput {
        // A frame planned without the health-mask style forgets its hold,
        // so a style change clears it; with the style off this is one test.
        if self.hold.is_some() {
            self.drop_hold();
        }
        let grace = config.grace_period();
        let Some((tracks, first_frame)) = self.guard(input, grace) else {
            return neutral(input.stamp, plan);
        };
        if !self.record(tracks, input, grace, first_frame) {
            self.open_neutral_window(input.stamp.time(), grace);
            return neutral(input.stamp, plan);
        }
        if self.in_neutral_window(input.stamp.time()) {
            return neutral(input.stamp, plan);
        }
        let output = self.decide(tracks, input, grace);
        // After `decide`, so every Neutral cause above and the start-up wait
        // keep their meaning and the records advance as under `On`.
        if input.covering == Covering::Off && output != PolicyOutput::Neutral {
            return not_covering(input.stamp, plan);
        }
        self.fill(tracks, input, grace, output, plan)
    }

    /// Back to the start-up state, wherever the pipeline must start again: a
    /// capture error that brings no frame (for a timeout from the same
    /// camera, [`CoverPolicy::capture_silence`] keeps what is remembered
    /// instead). It forgets every record, remembered faces included, and
    /// every confirmation taken by inheritance, by ending the run, so the
    /// next frame starts as a new generation does. If
    /// `plan` was begun, it is begun again as `Neutral` with its own stamp, so a frame
    /// that arrives before the next update cannot be composed with the plan
    /// from before the error; a plan never begun is neutral already.
    pub fn reset(&mut self, plan: &mut CoverPlan) {
        *self = CoverPolicy::new();
        plan.clear_mask_poses();
        if let Some(stamp) = plan.stamp() {
            plan.begin(stamp, PolicyOutput::Neutral);
        }
    }

    /// For a capture timeout: no frame came in time, and the camera is the
    /// same one (a new camera, size or layout shows as a new generation at the
    /// next frame, which forgets everything, whatever was kept here).
    ///
    /// Keeps the run, every record (held and remembered faces) and the neutral
    /// window; they age by capture time as while frames keep coming. Opens the
    /// start-up window again at the next frame with tracks, so a frame with no
    /// face detected or held is `Neutral` for one grace period after a
    /// silence, as after [`CoverPolicy::reset`]. If `plan` was begun, it is
    /// begun again as `Neutral` with its own stamp, for the reason `reset`
    /// gives; a plan never begun is neutral already.
    ///
    /// Forgets the health-mask style's hold, as every Neutral cause does.
    ///
    /// Never fails, allocates nothing; twice is the same as once; before any
    /// frame it touches only the plan. The run's latest accepted time is kept:
    /// a later frame of the same generation with an EARLIER capture time is
    /// `Neutral` (row T1) until capture time has caught up.
    ///
    /// Nothing is shown earlier or less covered than after `reset`, on one
    /// condition the tracker meets: it reports a lost track as predicted for
    /// longer than the grace period (`garim-vision`'s lost-track buffer, 1 s),
    /// so a record still held after the silence is also reported. A held
    /// record the tracker does not report gives `Holding` here where `reset`
    /// gives `Neutral`, as it does between any two frames; the tracker drops
    /// tracks early only on its own error: that opens a neutral window, which
    /// is kept, except when the error is a capture time earlier than the last
    /// one, which row T1 makes `Neutral` with no window and which capture
    /// clocks rule out within a generation (ADR-0017).
    pub fn capture_silence(&mut self, plan: &mut CoverPlan) {
        if let Some(run) = &mut self.run {
            run.started = None;
        }
        self.drop_hold();
        plan.clear_mask_poses();
        if let Some(stamp) = plan.stamp() {
            plan.begin(stamp, PolicyOutput::Neutral);
        }
    }

    /// Rows E1, T1, G1 and C1, in that order. Returns the tracks when the
    /// frame goes on to the records, with whether this frame took row G1
    /// (the first frame of a run), `None` when it is `Neutral`.
    fn guard<'a>(
        &mut self,
        input: &PolicyInput<'a>,
        grace: Duration,
    ) -> Option<(&'a [FaceTrack], bool)> {
        // E1: no record or time changes; positions and times stay valid. A
        // tracker error goes on through T1 and G1 to the window below.
        let tracks = match input.inference {
            Ok(tracks) => Some(tracks),
            Err(error) if matches!(error.stage, Stage::Track) => None,
            Err(_) => return None,
        };
        let (generation, now) = (input.stamp.generation(), input.stamp.time());
        let first_frame = !matches!(&self.run, Some(run) if run.generation == generation);
        match &mut self.run {
            Some(run) if run.generation == generation => {
                if now < run.last {
                    // T1: a backend fault (the capture clock counts sleep and
                    // never goes back, ADR-0017). Every stored time is at or
                    // before `last`, which stays, so the records stay valid
                    // and frames are neutral until time catches up.
                    return None;
                }
                run.last = now;
            }
            // G1: a new generation (or the first frame) forgets every face.
            _ => {
                self.faces = [None; RECORDS];
                self.inherited = [None; CoverPolicy::MAX_FACES];
                self.seen = [None; CoverPolicy::MAX_FACES];
                if self.hold.take().is_some() {
                    self.masks = [MaskState::NONE; RECORDS];
                }
                // Also when no feed comes in this generation (the style
                // off, every landmark run failing): the earlier value and
                // its averaging state are not kept.
                self.light = SceneLight::new();
                self.run = Some(Run {
                    generation,
                    started: None,
                    last: now,
                    neutral_until: None,
                });
            }
        }
        let (Some(tracks), Some(run)) = (tracks, &mut self.run) else {
            // The tracker has dropped every track, so a face it saw last is
            // in no record and what it reports next carries new ids: as C1
            // (ADR-0004). The records stay as after any neutral frame.
            self.open_neutral_window(now, grace);
            return None;
        };
        // The start-up window opens at the generation's first frame with
        // tracks, and again at the first after a capture silence; an
        // inference error is no processed frame.
        run.started.get_or_insert(now);
        // C1: never truncate, so no face is dropped; a repeated id breaks the
        // tracker's contract and could merge two faces into one record.
        let fits = tracks.len() <= CoverPolicy::MAX_FACES && !has_repeated_id(tracks);
        if !fits {
            self.open_neutral_window(now, grace);
        }
        fits.then_some((tracks, first_frame))
    }

    /// Starts or extends the neutral window after a refused frame at `now`:
    /// its faces are in no record, so nothing could hold them. Called for a
    /// frame refused for its tracks (C1, C2) and for a tracker error that
    /// passed T1 and G1, whose tracks the tracker has dropped. Never called
    /// with a time earlier than the run's last, so a window is never
    /// shortened.
    fn open_neutral_window(&mut self, now: CaptureTime, grace: Duration) {
        if let Some(run) = &mut self.run {
            let end = now
                .as_duration()
                .checked_add(grace)
                .unwrap_or(Duration::MAX);
            run.neutral_until = Some(CaptureTime::from_duration(end));
        }
    }

    fn in_neutral_window(&self, now: CaptureTime) -> bool {
        let until = self.run.and_then(|run| run.neutral_until);
        until.is_some_and(|until| now <= until)
    }

    /// Brings the records up to this frame: drops inherited ids no track
    /// reports, sets the frame's reports, frees unconfirmed records lost past
    /// the grace period, ends every remembered face a detected box meets,
    /// then gives each track its record or a free slot, and assigns the
    /// candidate rule's release. Returns `false` when a new track finds no
    /// free slot (row C2). On that frame the frees and the dropped ids
    /// (inherited and seen) have happened; nothing else changes beyond the
    /// per-frame reports, which every frame rewrites before reading them.
    /// `first_frame` is row G1's: no record made on it is first of its
    /// track.
    fn record(
        &mut self,
        tracks: &[FaceTrack],
        input: &PolicyInput<'_>,
        grace: Duration,
        first_frame: bool,
    ) -> bool {
        let (now, margin) = (input.stamp.time(), input.margin);
        self.beside_confirmed = false;
        self.drop_unreported_inherited(tracks);
        self.drop_unreported_seen(tracks);
        // After the reports are reset: `class` reads them, and a record
        // detected on the last frame would still say so.
        self.mark_predictions(tracks);
        // Before the placements, so a freed slot counts as free and a
        // prediction of a freed record's track finds no record.
        self.forget_unconfirmed(now, grace);
        let ended = self.remembered_hit_by(tracks, now, grace, margin);
        let mut placements = [Placement::New; CoverPolicy::MAX_FACES];
        for (track, placement) in tracks.iter().zip(placements.iter_mut()) {
            *placement = self.placement(track, tracks, &ended, input, grace);
        }
        let placements = placements.get(..tracks.len()).unwrap_or_default();
        let needed = placements
            .iter()
            .filter(|p| matches!(p, Placement::New))
            .count();
        let free = self
            .faces
            .iter()
            .zip(ended)
            .filter(|(face, ended)| face.is_none() || *ended)
            .count();
        if needed > free {
            return false;
        }
        // Before `add_inherited`: a face that inherits in this frame is not
        // yet confirmed as of this frame.
        let beside_confirmed = self.holds_a_qualifying_face(tracks, input);
        // Only on a frame that ends the records, and before `apply` frees
        // them and reads the table for this frame's tracks.
        self.add_inherited(tracks, &ended, margin);
        let may_be_first = !first_frame && !self.in_neutral_window(now) && self.candidate_rule();
        if !self.apply(tracks, placements, &ended, now, may_be_first) {
            return false;
        }
        self.beside_confirmed = beside_confirmed;
        self.release_first_records(input, grace);
        true
    }

    /// Whether a track detected in this frame is confirmed for the policy
    /// and has a region at least partly inside the frame: the qualifying
    /// face of the candidate rule.
    fn holds_a_qualifying_face(&self, tracks: &[FaceTrack], input: &PolicyInput<'_>) -> bool {
        let size = input.stamp.size();
        tracks.iter().any(|t| {
            is_detected(t)
                && self.confirmed_for_policy(t)
                && cover_region_for(t.rect(), input.margin)
                    .clamped_to(size)
                    .is_some()
        })
    }

    /// The candidate rule's P: assigns every record's `released`. A record
    /// is released when it is first of its track, not confirmed, not
    /// detected in this frame, and a qualifying face is detected or a
    /// confirmed record is held (its region at least partly inside the
    /// frame) whose last detection is not older than this record's.
    /// Assigned afresh every frame, so a record whose qualifier went or that
    /// a prediction confirmed is held again at once.
    fn release_first_records(&mut self, input: &PolicyInput<'_>, grace: Duration) {
        // A record is released only while it is first of its track, and the
        // two bits are cleared together: with no such record there is
        // nothing to assign (the common frame).
        if !self.any_first_of_track() {
            return;
        }
        let (now, margin, size) = (input.stamp.time(), input.margin, input.stamp.size());
        // A confirmed record is never released, so "confirmed and not
        // released" is "confirmed" once this pass is over.
        let newest_held = self
            .faces
            .iter()
            .flatten()
            .filter(|f| {
                f.confirmed
                    && f.class(now, grace) == Class::Held
                    && f.region(margin).clamped_to(size).is_some()
            })
            .map(|f| f.last_detected)
            .max();
        let beside_confirmed = self.beside_confirmed;
        for face in self.faces.iter_mut().flatten() {
            let qualifies =
                beside_confirmed || newest_held.is_some_and(|held| held >= face.last_detected);
            face.released = face.first_of_track
                && !face.confirmed
                && !matches!(face.this_frame, Report::Detected)
                && qualifies;
        }
    }

    /// Whether some record is first of its track (and so may be withheld or
    /// released).
    fn any_first_of_track(&self) -> bool {
        self.faces.iter().flatten().any(|f| f.first_of_track)
    }

    /// Whether the candidate rule may withhold a region in this frame: a
    /// qualifying face is in it and some record is first of its track. Read
    /// once per plan, so the per-track test below runs only then.
    fn may_withhold(&self) -> bool {
        self.beside_confirmed && self.any_first_of_track()
    }

    /// The candidate rule's Q: whether detected `track`'s region is withheld
    /// in this frame. Its record is first of its track and not confirmed,
    /// and a qualifying face is in the frame.
    fn withheld(&self, track: &FaceTrack) -> bool {
        self.beside_confirmed
            && self.faces.iter().flatten().any(|f| {
                f.track == Some(track.id())
                    && f.first_of_track
                    && !f.confirmed
                    && matches!(f.this_frame, Report::Detected)
            })
    }

    /// Whether the plan of this frame may not be kept for the freeze: a
    /// region was withheld from it, or a record is released.
    fn not_for_freeze(&self, withheld_any: bool) -> bool {
        withheld_any || self.faces.iter().flatten().any(|f| f.released)
    }

    /// Whether the candidate rule applies: always, outside the reference
    /// policy of the tests.
    #[cfg(not(test))]
    fn candidate_rule(&self) -> bool {
        true
    }

    /// As in a normal build, unless the test made the reference policy.
    #[cfg(test)]
    fn candidate_rule(&self) -> bool {
        !self.without_candidate_rule
    }

    /// Whether `track` is confirmed for the policy: the tracker's flag, or
    /// its id in `inherited`.
    fn confirmed_for_policy(&self, track: &FaceTrack) -> bool {
        track.confirmed() || self.inherited.contains(&Some(track.id()))
    }

    /// Drops from `inherited` every id that no track of this frame reports.
    // At most 32 ids against at most 32 tracks: no index needed.
    fn drop_unreported_inherited(&mut self, tracks: &[FaceTrack]) {
        for slot in &mut self.inherited {
            if slot.is_some_and(|id| !tracks.iter().any(|t| t.id() == id)) {
                *slot = None;
            }
        }
    }

    /// Drops from `seen` every id that no track of this frame reports.
    fn drop_unreported_seen(&mut self, tracks: &[FaceTrack]) {
        for slot in &mut self.seen {
            if slot.is_some_and(|id| !tracks.iter().any(|t| t.id() == id)) {
                *slot = None;
            }
        }
    }

    /// Adds to `inherited` the id of every track for which `inherits` holds,
    /// if the id is not there yet. If no slot is free (unreachable, see the
    /// field) the id is not added, and the record's own latch still holds
    /// what it took in.
    fn add_inherited(
        &mut self,
        tracks: &[FaceTrack],
        ended: &[bool; RECORDS],
        margin: CoverMargin,
    ) {
        for track in tracks {
            let id = Some(track.id());
            if self.inherited.contains(&id) || !self.inherits(track, ended, margin) {
                continue;
            }
            if let Some(slot) = self.inherited.iter_mut().find(|slot| slot.is_none()) {
                *slot = id;
            }
        }
    }

    /// Whether `track` is detected and its box meets the region of a record
    /// in `ended` that is confirmed: it then takes over that confirmation.
    /// The region is the one `remembered_hit_by` tests, so a track inherits
    /// exactly from the records its detection ends.
    fn inherits(&self, track: &FaceTrack, ended: &[bool; RECORDS], margin: CoverMargin) -> bool {
        is_detected(track)
            && self.faces.iter().zip(ended).any(|(face, ended)| {
                *ended
                    && face.is_some_and(|f| {
                        f.confirmed && f.region(margin).intersection(track.rect()).is_some()
                    })
            })
    }

    /// Frees every record that is not confirmed and is lost past the grace
    /// period.
    fn forget_unconfirmed(&mut self, now: CaptureTime, grace: Duration) {
        let holding = self.hold.is_some();
        for (at, slot) in self.faces.iter_mut().enumerate() {
            if slot.is_some_and(|f| !f.confirmed && f.class(now, grace) == Class::Remembered) {
                *slot = None;
                clear_mask(holding, &mut self.masks, at);
            }
        }
    }

    /// Sets each record's report for this frame from the tracker's
    /// predictions; detections are set when the records are updated.
    fn mark_predictions(&mut self, tracks: &[FaceTrack]) {
        for face in self.faces.iter_mut().flatten() {
            face.this_frame = Report::Unreported;
        }
        for track in tracks {
            if matches!(track.observation(), Observation::Predicted { .. }) {
                let mut faces = self.faces.iter_mut().flatten();
                if let Some(face) = faces.find(|f| f.track == Some(track.id())) {
                    face.this_frame = Report::Predicted(track.rect());
                }
            }
        }
    }

    /// The slots of remembered faces whose region a detected box of this
    /// frame intersects: a face is found at that position again.
    // A plain scan of at most 32 tracks against at most 64 records, about
    // 2000 rectangle tests a frame: cheap at this size, so no index.
    fn remembered_hit_by(
        &self,
        tracks: &[FaceTrack],
        now: CaptureTime,
        grace: Duration,
        margin: CoverMargin,
    ) -> [bool; RECORDS] {
        let mut ended = [false; RECORDS];
        for (slot, ended) in self.faces.iter().zip(ended.iter_mut()) {
            let Some(face) = slot else { continue };
            if face.class(now, grace) != Class::Remembered {
                continue;
            }
            let region = face.region(margin);
            *ended = tracks
                .iter()
                .filter(|t| is_detected(t))
                .any(|t| region.intersection(t.rect()).is_some());
        }
        ended
    }

    fn placement(
        &self,
        track: &FaceTrack,
        tracks: &[FaceTrack],
        ended: &[bool; RECORDS],
        input: &PolicyInput<'_>,
        grace: Duration,
    ) -> Placement {
        let margin = input.margin;
        let mut slots = self.faces.iter().zip(ended).enumerate();
        let found = slots.find_map(|(at, (face, ended))| {
            face.filter(|f| f.continues(track, margin))
                .map(|_| (at, *ended))
        });
        match found {
            Some((at, false)) => Placement::Kept(at),
            Some((_, true)) if !is_detected(track) => Placement::Absorbed,
            None if is_stale_and_under_a_detection(track, tracks, grace, margin) => {
                Placement::Absorbed
            }
            None if !self.confirmed_for_policy(track) && is_lost_past_the_grace(track, grace) => {
                Placement::Forgotten
            }
            Some((_, true)) | None => Placement::New,
        }
    }

    /// Updates the kept records, frees the ended ones and gives the new
    /// tracks free slots, then adds the detected tracks' ids to `seen`. A
    /// new record made from a detection of a track whose id is not in
    /// `seen` is first of its track when `may_be_first` (the frame is not
    /// the first of a run and lies outside a neutral window). Returns
    /// `false` if a slot was missing after all, which the count in `record`
    /// rules out.
    fn apply(
        &mut self,
        tracks: &[FaceTrack],
        placements: &[Placement],
        ended: &[bool; RECORDS],
        now: CaptureTime,
        may_be_first: bool,
    ) -> bool {
        for (track, placement) in tracks.iter().zip(placements) {
            match placement {
                Placement::Kept(at) => {
                    let confirmed = self.confirmed_for_policy(track);
                    if let Some(Some(face)) = self.faces.get_mut(*at) {
                        face.update(track, now, confirmed);
                    }
                }
                Placement::Absorbed | Placement::Forgotten => {}
                Placement::New => self.release_id(track),
            }
        }
        let holding = self.hold.is_some();
        for (at, (slot, ended)) in self.faces.iter_mut().zip(ended).enumerate() {
            if *ended {
                *slot = None;
                clear_mask(holding, &mut self.masks, at);
            }
        }
        let new = tracks.iter().zip(placements);
        for (track, _) in new.filter(|(_, p)| matches!(p, Placement::New)) {
            let confirmed = self.confirmed_for_policy(track);
            let mut slots = self.faces.iter_mut().enumerate();
            let Some((at, slot)) = slots.find(|(_, slot)| slot.is_none()) else {
                return false;
            };
            let mut face = Face::first_seen(track, now, confirmed);
            face.first_of_track =
                may_be_first && is_detected(track) && !self.seen.contains(&Some(track.id()));
            *slot = Some(face);
            clear_mask(holding, &mut self.masks, at);
        }
        self.mark_seen(tracks);
        true
    }

    /// Adds the id of every detected track to `seen`, once; a prediction
    /// adds nothing. If no slot is free (unreachable, see the field) the id
    /// is not added and the record of that track is not first of it.
    fn mark_seen(&mut self, tracks: &[FaceTrack]) {
        for track in tracks.iter().filter(|t| is_detected(t)) {
            let id = Some(track.id());
            if self.seen.contains(&id) {
                continue;
            }
            if let Some(slot) = self.seen.iter_mut().find(|slot| slot.is_none()) {
                *slot = id;
            } else {
                for face in self.faces.iter_mut().flatten() {
                    if face.track == id {
                        face.first_of_track = false;
                        face.released = false;
                    }
                }
            }
        }
    }

    /// A detected box away from the record that holds its id is a new face
    /// under a reused id: that record keeps covering its own place but can
    /// never match the id again.
    fn release_id(&mut self, track: &FaceTrack) {
        if !is_detected(track) {
            return;
        }
        for face in self.faces.iter_mut().flatten() {
            if face.track == Some(track.id()) {
                face.track = None;
            }
        }
    }

    /// Rows R1 to R9. Any detected or held face keeps the frame `Covered` or
    /// `Holding` (R1, R2, R6); the face-lost setting applies only once none
    /// is left (R3, R4, R8, R9), and not inside the start-up window, which
    /// stays `Neutral` even with a face remembered (R7).
    fn decide(
        &self,
        tracks: &[FaceTrack],
        input: &PolicyInput<'_>,
        grace: Duration,
    ) -> PolicyOutput {
        let now = input.stamp.time();
        // A record the candidate rule released is not held.
        let mut records = self.faces.iter().flatten().filter(|f| !f.released);
        let held = records.any(|f| f.class(now, grace) == Class::Held);
        if held {
            return PolicyOutput::Holding;
        }
        if tracks.iter().any(is_detected) {
            return PolicyOutput::Covered;
        }
        if self.in_start_up(now, grace) {
            return PolicyOutput::Neutral;
        }
        // `Unknown` counts as "maybe present": only `Absent` passes through.
        match input.person {
            PersonSignal::Absent => PolicyOutput::NoPerson,
            PersonSignal::Present | PersonSignal::Unknown => {
                PolicyOutput::FaceNotFound(input.face_lost)
            }
        }
    }

    /// Whether `now` lies within one grace period of the run's first frame
    /// with tracks (since the last capture silence); one detection is enough
    /// to end the wait.
    fn in_start_up(&self, now: CaptureTime, grace: Duration) -> bool {
        let Some(started) = self.run.and_then(|run| run.started) else {
            return true;
        };
        now.checked_duration_since(started)
            .is_none_or(|elapsed| elapsed <= grace)
    }

    /// Begins `plan` under `output` and pushes every face's region: detected
    /// faces with their landmarks, held and remembered ones enlarged and
    /// without; except a region the candidate rule withholds or releases,
    /// which marks the plan as never kept for the freeze. A `Covered` or
    /// `Holding` plan left with no region (all of them outside the frame) is
    /// begun again as `Neutral` (R10).
    fn fill(
        &self,
        tracks: &[FaceTrack],
        input: &PolicyInput<'_>,
        grace: Duration,
        output: PolicyOutput,
        plan: &mut CoverPlan,
    ) -> PolicyOutput {
        plan.begin(input.stamp, output);
        if !matches!(output, PolicyOutput::Covered | PolicyOutput::Holding) {
            return output;
        }
        let (now, margin) = (input.stamp.time(), input.margin);
        let (may_withhold, mut withheld_any) = (self.may_withhold(), false);
        for track in tracks {
            if let Observation::Detected(landmarks) = track.observation() {
                if may_withhold && self.withheld(track) {
                    withheld_any = true;
                    continue;
                }
                let rect = cover_region_for(track.rect(), margin);
                push(
                    plan,
                    CoverRegion::new(rect, Some(track.id()), Some(landmarks)),
                );
            }
        }
        for face in self.faces.iter().flatten().filter(|f| !f.released) {
            let class = face.class(now, grace);
            if class != Class::Detected {
                let region = CoverRegion::new(face.region(margin), face.region_track(class), None);
                push(plan, region);
            }
        }
        if self.not_for_freeze(withheld_any) {
            plan.set_not_for_freeze();
        }
        if plan.regions().is_empty() {
            return neutral(input.stamp, plan);
        }
        output
    }
}

#[cfg(test)]
impl CoverPolicy {
    /// Whether every record's mask state is `NONE`: true whenever no hold
    /// exists (the invariant on `masks`).
    pub(crate) fn masks_all_none(&self) -> bool {
        self.masks.iter().all(|mask| *mask == MaskState::NONE)
    }
}

impl Default for CoverPolicy {
    /// Written by hand: the derive does not cover the record array's length.
    fn default() -> CoverPolicy {
        CoverPolicy::new()
    }
}

/// The region covering a detected face: the box grown by 0.1, 0.3 or 0.5 of
/// its size on each side for `Snug`, `Generous` and `VeryGenerous`, edges
/// rounded outward. Unclipped; `CoverPlan::push` clips.
pub(crate) fn cover_region_for(face_box: PixelRect, margin: CoverMargin) -> PixelRect {
    let fifths = match margin {
        CoverMargin::Snug => 6,
        CoverMargin::Generous => 8,
        CoverMargin::VeryGenerous => 10,
    };
    face_box.scaled_about_centre(fifths, FIVE)
}

/// The region covering a face that is held or remembered. The margin is at
/// least `Generous`; the region is the union of the margin regions of the
/// last box and of the tracker's predicted box when there is one, doubled
/// about its centre. For a still face that is 1.1, 1.1 and 1.5 of the box on
/// each side for `Snug`, `Generous` and `VeryGenerous`. It contains
/// `cover_region_for(last_box, margin)`.
pub(crate) fn held_region_for(
    last_box: PixelRect,
    predicted: Option<PixelRect>,
    margin: CoverMargin,
) -> PixelRect {
    let margin = match margin {
        CoverMargin::Snug | CoverMargin::Generous => CoverMargin::Generous,
        CoverMargin::VeryGenerous => CoverMargin::VeryGenerous,
    };
    let base = cover_region_for(last_box, margin);
    let base = match predicted {
        Some(predicted) => bounding_union(base, cover_region_for(predicted, margin)),
        None => base,
    };
    base.scaled_about_centre(2, NonZeroU32::MIN)
}

/// The smallest rectangle holding both; an empty one adds nothing. Computed
/// in `i64`; the size saturates at `u32::MAX`, which no frame reaches.
fn bounding_union(a: PixelRect, b: PixelRect) -> PixelRect {
    if a.is_empty() {
        return b;
    }
    if b.is_empty() {
        return a;
    }
    let span = |a_start: i32, a_len: u32, b_start: i32, b_len: u32| {
        let start = a_start.min(b_start);
        let end =
            (i64::from(a_start) + i64::from(a_len)).max(i64::from(b_start) + i64::from(b_len));
        let len = u32::try_from(end - i64::from(start)).unwrap_or(u32::MAX);
        (start, len)
    };
    let (x, width) = span(a.x, a.width, b.x, b.width);
    let (y, height) = span(a.y, a.height, b.y, b.height);
    PixelRect {
        x,
        y,
        width,
        height,
    }
}

/// Clears the mask state of the record at `at`, created or freed, while a
/// hold exists; without one every entry is `NONE` already (the invariant on
/// `CoverPolicy::masks`).
fn clear_mask(holding: bool, masks: &mut [MaskState; RECORDS], at: usize) {
    if let (true, Some(mask)) = (holding, masks.get_mut(at)) {
        *mask = MaskState::NONE;
    }
}

/// Begins `plan` as `Neutral` for `stamp`'s frame.
fn neutral(stamp: FrameStamp, plan: &mut CoverPlan) -> PolicyOutput {
    plan.begin(stamp, PolicyOutput::Neutral);
    PolicyOutput::Neutral
}

/// Begins `plan` as `NotCovering` for `stamp`'s frame: no region, no stand.
fn not_covering(stamp: FrameStamp, plan: &mut CoverPlan) -> PolicyOutput {
    plan.begin(stamp, PolicyOutput::NotCovering);
    PolicyOutput::NotCovering
}

/// Pushes `region` if it covers anything. An empty region or one wholly
/// outside the frame is skipped; `fill` turns a plan left empty to `Neutral`.
fn push(plan: &mut CoverPlan, region: Option<CoverRegion>) {
    if let Some(region) = region {
        plan.push(region);
    }
}

/// Whether `track` is a prediction lost past the grace period whose held
/// region a detected box of this frame intersects. A prediction within the
/// grace is a held face and keeps its record.
fn is_stale_and_under_a_detection(
    track: &FaceTrack,
    tracks: &[FaceTrack],
    grace: Duration,
    margin: CoverMargin,
) -> bool {
    if !is_lost_past_the_grace(track, grace) {
        return false;
    }
    let region = held_region_for(track.rect(), None, margin);
    tracks
        .iter()
        .filter(|t| is_detected(t))
        .any(|t| region.intersection(t.rect()).is_some())
}

/// Whether `track` is a prediction lost for longer than the grace period.
fn is_lost_past_the_grace(track: &FaceTrack, grace: Duration) -> bool {
    matches!(track.observation(), Observation::Predicted { lost_for } if lost_for > grace)
}

fn is_detected(track: &FaceTrack) -> bool {
    matches!(track.observation(), Observation::Detected(_))
}

/// Whether two tracks share an id, which the tracker promises never happens.
// A plain pairwise scan of at most 32 tracks, about 500 comparisons a
// frame: cheap at this size, and it needs no buffer.
fn has_repeated_id(tracks: &[FaceTrack]) -> bool {
    tracks
        .iter()
        .enumerate()
        .any(|(at, a)| tracks.iter().skip(at + 1).any(|b| b.id() == a.id()))
}

#[cfg(test)]
mod tests;
