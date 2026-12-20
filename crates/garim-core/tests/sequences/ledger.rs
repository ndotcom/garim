// SPDX-License-Identifier: GPL-3.0-or-later
//! The oracle: a ledger of faces keyed by ground-truth identity, and the
//! judge that checks each output frame against it.
//!
//! The rules are restated from their decisions (ADR-0004 as amended on
//! 2026-11-30, the maintainer's decisions on remembered faces, capacity and
//! time), not derived from the policy's code, and nothing here calls the
//! policy. Per identity the ledger keeps when and where the face was last
//! detected in the current run; per run, its first and latest accepted
//! capture times and the end of the neutral window after a crowd or a
//! tracker error. A capture silence (a timeout from the same camera) keeps
//! all of it and only opens the start-up window again at the next frame
//! with tracks.
//!
//! A face is, on each frame: detected (reported `Detected` now), held (lost
//! for at most the grace period), remembered (lost for longer; this ends only
//! when the same identity is detected again, or the generation or run ends),
//! or never detected in this run.
//!
//! The frame must be neutral, every pixel the neutral fill, on an inference
//! error; when capture time is earlier than the latest accepted; on a frame
//! with more than [`MAX_FACES`] tracks, or with a tracker error not earlier
//! than the latest accepted, and for one grace period after the last such
//! frame (the tracker has dropped every track; ADR-0004); and in the
//! start-up window (one grace period from the run's first accepted frame
//! with tracks, or the first after a capture silence: a frame whose
//! inference failed is no processed frame) while no face is detected or
//! held.
//!
//! On every other frame the state must be exactly `Holding` when a face is
//! held, `Covered` or `Holding` when one is detected, and otherwise
//! `NoPerson` under an `Absent` signal or `FaceNotFound` with the frame's
//! setting. A detected face's box, a held face's last box, and, while any
//! face is detected or held, a confirmed remembered face's last box must
//! hold no camera pixel. So must a held face's present box while it lies
//! within the held reach: its last reported box grown by 1.1 times that
//! box's width and height on each side. The held region is the margin region (at least
//! `Generous`, 0.3 of the box per side) doubled about its centre, edges
//! rounded outward, which reaches 1.1, 1.1 and 1.5 face sizes beyond the box
//! for `Snug`, `Generous` and `VeryGenerous` (track A1's decision, also on
//! the policy's `held_region_for`, restated here, not called); 1.1 is the
//! least of the three.
//!
//! Camera pixels in a face's box are allowed only under `NoPerson` and
//! `FaceNotFound(ShowAsIs)`, and under `Covered` and `Holding` for a face no
//! rule above requires covered. Each such bare face on a frame is counted as
//! a residual; the scenarios state how many they expect. The cases are a face
//! never detected beside a detected one (the known residual of decision 7:
//! faces the detector misses, or too small to detect, are not reliably
//! covered; issue #38, `docs/roadmap.md`), a lost face that moved beyond its
//! required box, and a face whose remembered region a neighbour's detection
//! ended (the "ended by a neighbour" excuse a scenario declares).
//!
//! Under the health-mask style a frame whose landmark model failed must be
//! neutral too; its detections are recorded, as the policy records them in
//! its first phase.
//!
//! A frame whose input says the user switched covering off (ADR-0004,
//! amendment of 2026-12-13) and that no rule above makes neutral must be
//! exactly `NotCovering`, and only such a frame may be: there every face may
//! show camera pixels. Its detections are recorded as on any other frame,
//! so the faces go on across the switch and the frame after the switch back
//! is judged against them.
//!
//! A face is confirmed when its latest detection was reported on a confirmed
//! track, when it took the confirmation over (its detection lies within the
//! held reach of a confirmed remembered face's last reported box, itself
//! included: the policy's region of that face always reaches that far, so
//! the policy must end it and pass the confirmation on), when its previous
//! detection was confirmed on the same track and the new box lies within
//! that one's held reach, or when a confirmed prediction of the same track
//! was reported since. A face whose detection ever met the footprint of a
//! confirmed remembered face is marked as having met memory: the policy may
//! have passed confirmation to it where the ledger does not.
//!
//! The candidate rule (ADR-0004's amendment of 2026-12-20), restated from
//! the scenario's input: the ledger keeps the ids of the tracks detected on
//! accepted frames (not refused, not an error) and reported on every
//! accepted frame since; a run's first frame forgets them. A detection is a
//! candidate when its track's id is not kept, the frame is neither the
//! run's first nor inside the neutral window, and the face is not confirmed
//! as [`Ledger::detected_entry`] computes it (the strict reading). A
//! candidate beside another face detected in the same frame that is
//! confirmed or met memory (the lenient reading of the qualifier) may be
//! bare in that frame: it is listed as withheld. A candidate face that is
//! then held, not confirmed since (a confirmed prediction of its track
//! confirms it), while a face that is confirmed or met memory is detected,
//! or is held and was last detected no earlier, may be bare too: it is
//! listed as released and is not held for the state; its next detection
//! ends this.
//! Neither list is counted among the residuals; the scenarios state how
//! many withholdings they expect. The two readings are chosen so that the
//! ledger never demands a cover the policy may withhold. What it excuses
//! beyond the policy is pinned by the policy's unit tests: a candidate
//! beside a face that inherits its confirmation in that very frame
//! (`a_first_detection_beside_a_face_that_inherits_in_this_frame_is_covered`),
//! and beside a face whose region lies wholly outside the frame, which the
//! ledger does not test
//! (`a_first_detection_beside_a_confirmed_face_whose_region_is_outside_the_frame_is_covered`).
//!
//! The ledger is more lenient than the policy in one place: it ends a
//! remembered face on its re-detection anywhere, where the policy keeps the
//! old region unless the detection lies on it. It is stricter than the
//! decisions in one direction only: an unconfirmed face lost past the grace
//! period whose box the builder keeps apart from every other face's
//! footprint, and that never met a confirmed remembered face, must show
//! camera pixels under `Covered` and `Holding`. It inherits confirmation
//! only where the policy must, and is otherwise lenient.

use std::collections::{BTreeMap, BTreeSet};

use garim_core::{
    Covering, FaceLostSetting, FrameSize, OutputFrame, PersonSignal, PixelRect, PolicyOutput, Stage,
};

use super::builder::{grown, reach};
use super::{CAMERA, FaceAt, FrameStep, GRACE_MS, Landmarks, MAX_FACES, NEUTRAL};

/// An output frame as the judge sees it.
pub struct Observed<'a> {
    /// The state the frame carries.
    pub policy: PolicyOutput,
    /// Its bytes and stride.
    pub plane: (&'a [u8], usize),
    /// Its size.
    pub size: FrameSize,
}

impl<'a> Observed<'a> {
    /// What `output` carries.
    pub fn of(output: &'a OutputFrame<'_>) -> Observed<'a> {
        let (bytes, stride) = output.plane();
        Observed::from_parts(output.policy(), bytes, stride, output.size())
    }

    /// A frame carrying `policy` whose BGRA rows of `size` lie `stride`
    /// bytes apart in `bytes`: a frame the whole loop sent, judged as one
    /// `compose` returned.
    pub fn from_parts(
        policy: PolicyOutput,
        bytes: &'a [u8],
        stride: usize,
        size: FrameSize,
    ) -> Observed<'a> {
        Observed {
            policy,
            plane: (bytes, stride),
            size,
        }
    }

    /// The pixels of `rect` that lie in the frame, row by row.
    fn rows(&self, rect: PixelRect) -> impl Iterator<Item = &'a [u8]> + '_ {
        let clipped = rect.clamped_to(self.size);
        let (bytes, stride) = self.plane;
        clipped.into_iter().flat_map(move |r| {
            let (x, width) = (r.x as usize, r.width as usize);
            (r.y as usize..r.y as usize + r.height as usize)
                .map(move |y| &bytes[y * stride + x * 4..y * stride + (x + width) * 4])
        })
    }

    /// Whether a camera pixel lies inside `rect`.
    fn bare(&self, rect: PixelRect) -> bool {
        self.rows(rect)
            .any(|row| row.as_chunks::<4>().0.iter().any(|p| p[..3] == [CAMERA; 3]))
    }

    /// Whether every pixel is the neutral fill.
    fn all_neutral(&self) -> bool {
        let whole = PixelRect {
            x: 0,
            y: 0,
            width: self.size.width(),
            height: self.size.height(),
        };
        let neutral = [NEUTRAL, NEUTRAL, NEUTRAL, 0xFF].repeat(self.size.width() as usize);
        self.rows(whole).all(|row| row == neutral)
    }
}

#[derive(Clone, Copy)]
struct Run {
    /// The run's first frame with tracks, which opens the start-up window;
    /// `None` again after a capture silence until the next one.
    started: Option<u64>,
    last: u64,
    neutral_until: Option<u64>,
}

#[derive(Clone, Copy, Debug)]
struct Seen {
    at_ms: u64,
    truth: PixelRect,
    /// The box the detector reported then, which the held region grows from.
    reported: PixelRect,
    /// Its remembered region was ended by a neighbour's detection, which the
    /// scenario declared.
    excused: bool,
    /// The track it was last detected on.
    track: Option<u32>,
    /// Whether the policy must keep it past the grace period (see the
    /// module's doc).
    confirmed: bool,
    /// A detection of it met the footprint of a confirmed remembered face.
    met_memory: bool,
    /// Its last detection was a candidate's (see the module's doc).
    candidate: bool,
}

impl Seen {
    /// Lost for longer than the grace period at `now`.
    fn remembered_at(&self, now: u64) -> bool {
        now.saturating_sub(self.at_ms) > GRACE_MS
    }

    /// Whether the policy may count it as a qualifying face.
    fn may_qualify(&self) -> bool {
        self.confirmed || self.met_memory
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    Detected,
    Held,
    Remembered,
}

/// The oracle for one run of a sequence.
pub struct Ledger {
    run: Option<Run>,
    seen: BTreeMap<u32, Seen>,
    /// The track ids of the candidate rule (see the module's doc).
    tracks: BTreeSet<u32>,
    /// The identities withheld on the frame being judged.
    withheld_now: BTreeSet<u32>,
    excuses_used: BTreeMap<u32, u64>,
    residuals: Vec<(u32, u64)>,
    withheld: Vec<(u32, u64)>,
    released: Vec<(u32, u64)>,
}

fn must_be_neutral(observed: &Observed<'_>, why: &str) -> Result<(), String> {
    if observed.policy != PolicyOutput::Neutral {
        return Err(format!("{why} requires Neutral, got {:?}", observed.policy));
    }
    if !observed.all_neutral() {
        return Err(format!(
            "{why}: the frame says Neutral but a pixel is not the neutral fill"
        ));
    }
    Ok(())
}

/// A face the frame must hold no camera pixel of for its class, or that
/// the candidate rule lets go bare: `Withheld` and `Released`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Excuse {
    None,
    Withheld,
    Released,
}

fn check_state(
    step: &FrameStep,
    got: PolicyOutput,
    detected: bool,
    held: bool,
) -> Result<(), String> {
    let fits = if held {
        got == PolicyOutput::Holding
    } else if detected {
        matches!(got, PolicyOutput::Covered | PolicyOutput::Holding)
    } else if step.person == PersonSignal::Absent {
        got == PolicyOutput::NoPerson
    } else {
        got == PolicyOutput::FaceNotFound(step.face_lost)
    };
    if fits {
        return Ok(());
    }
    Err(format!(
        "state {got:?} is wrong with a face detected: {detected}, held: {held}, person {:?}, setting {:?}",
        step.person, step.face_lost
    ))
}

impl Ledger {
    /// A ledger before the first frame.
    pub fn new() -> Ledger {
        Ledger {
            run: None,
            seen: BTreeMap::new(),
            tracks: BTreeSet::new(),
            withheld_now: BTreeSet::new(),
            excuses_used: BTreeMap::new(),
            residuals: Vec::new(),
            withheld: Vec::new(),
            released: Vec::new(),
        }
    }

    /// A new generation or a reset: every face, every kept track id and the
    /// run are forgotten.
    pub fn forget(&mut self) {
        self.run = None;
        self.seen.clear();
        self.tracks.clear();
    }

    /// Judges the frame sent for a capture error: the run ends, the frame is
    /// neutral.
    pub fn judge_capture_error(&mut self, observed: &Observed<'_>) -> Result<(), String> {
        self.forget();
        must_be_neutral(observed, "a capture error")
    }

    /// Judges the frame sent for a capture timeout: the run and every face
    /// stay, the start-up window opens again at the next frame with tracks,
    /// and the frame is neutral.
    pub fn judge_capture_silence(&mut self, observed: &Observed<'_>) -> Result<(), String> {
        if let Some(run) = &mut self.run {
            run.started = None;
        }
        must_be_neutral(observed, "a capture silence")
    }

    /// Identities whose "ended by a neighbour" excuse was applied, with the
    /// capture time it began.
    pub fn excuses_used(&self) -> &BTreeMap<u32, u64> {
        &self.excuses_used
    }

    /// Each bare face under `Covered` or `Holding` that no rule required
    /// covered, as (identity, capture time).
    pub fn residuals(&self) -> &[(u32, u64)] {
        &self.residuals
    }

    /// Each bare face the candidate rule withheld at its first detection,
    /// as (identity, capture time).
    pub fn withheld(&self) -> &[(u32, u64)] {
        &self.withheld
    }

    /// Each bare held face the candidate rule released, as (identity,
    /// capture time).
    pub fn released(&self) -> &[(u32, u64)] {
        &self.released
    }

    /// Whether the policy may hold `who` confirmed: the ledger knows it as
    /// confirmed, or one of its detections met a confirmed remembered face
    /// (from which the policy may have passed confirmation on). The model
    /// stays one-directional: it never says a face must be confirmed.
    pub fn may_be_confirmed(&self, who: u32) -> bool {
        self.seen
            .get(&who)
            .is_some_and(|seen| seen.confirmed || seen.met_memory)
    }

    /// Judges the output of `step`, after which the ledger holds `step`'s
    /// detections.
    pub fn judge(&mut self, step: &FrameStep, observed: &Observed<'_>) -> Result<(), String> {
        self.withheld_now.clear();
        if let Some(why) = self.admit(step) {
            return must_be_neutral(observed, why);
        }
        // Under the health-mask style the landmark model's error makes the
        // frame neutral after its detections were recorded (ADR-0004: any
        // error on the hot path sends the neutral frame).
        if step.mask_hold && step.landmarks == Landmarks::Error {
            return must_be_neutral(observed, "a landmark model error");
        }
        self.apply_excuses(step);
        let faces = self.classes(step);
        let excuses = self.excuses(&faces);
        let detected = faces.iter().any(|(_, class, _)| *class == Class::Detected);
        let held = faces
            .iter()
            .zip(&excuses)
            .any(|((_, class, _), excuse)| *class == Class::Held && *excuse == Excuse::None);
        let started = self.run.and_then(|run| run.started).unwrap_or(step.at_ms);
        if !detected && !held && step.at_ms - started <= GRACE_MS {
            return must_be_neutral(observed, "start-up with no face detected or held");
        }
        if step.covering == Covering::Off {
            // The faces were taken in above, as under `On`: the frame after
            // the switch back is judged against them.
            if observed.policy != PolicyOutput::NotCovering {
                return Err(format!(
                    "covering off requires NotCovering, got {:?}",
                    observed.policy
                ));
            }
            return Ok(());
        }
        check_state(step, observed.policy, detected, held)?;
        check_required_faces(step, observed, &faces, &excuses, detected || held)?;
        check_unconfirmed_faces(observed, &faces)?;
        self.check_other_faces(step, observed, &faces, &excuses)
    }

    /// What the candidate rule lets go bare, face by face in `faces`'
    /// order: a candidate withheld at its detection in this frame, or a
    /// held candidate not confirmed since, beside a face that may qualify,
    /// detected now or held and last detected no earlier.
    fn excuses(&self, faces: &[(u32, Class, Seen)]) -> Vec<Excuse> {
        let qualifies = |who: u32, since: u64| {
            faces.iter().any(|(other, class, seen)| {
                *other != who
                    && seen.may_qualify()
                    && match class {
                        Class::Detected => true,
                        Class::Held => seen.at_ms >= since,
                        Class::Remembered => false,
                    }
            })
        };
        let excuse = |(who, class, seen): &(u32, Class, Seen)| match class {
            Class::Detected if self.withheld_now.contains(who) => Excuse::Withheld,
            Class::Held if seen.candidate && !seen.confirmed && qualifies(*who, seen.at_ms) => {
                Excuse::Released
            }
            _ => Excuse::None,
        };
        faces.iter().map(excuse).collect()
    }

    /// The rules that make a frame neutral, in the order they apply, with
    /// the run's bookkeeping. A crowd frame records nothing; a frame inside
    /// the neutral window records its detections.
    fn admit(&mut self, step: &FrameStep) -> Option<&'static str> {
        let tracker_error = step.error.is_some_and(|e| e.stage == Stage::Track);
        if step.error.is_some() && !tracker_error {
            return Some("an inference error");
        }
        let now = step.at_ms;
        let first_frame = self.run.is_none();
        let run = self.run.get_or_insert(Run {
            started: None,
            last: now,
            neutral_until: None,
        });
        if now < run.last {
            return Some("a capture time earlier than the latest accepted");
        }
        run.last = now;
        if tracker_error {
            run.neutral_until = Some(now + GRACE_MS);
            return Some("a tracker error");
        }
        // A frame whose inference failed is no processed frame, so the
        // start-up window opens at the first one with tracks.
        run.started.get_or_insert(now);
        if step.tracks.len() > MAX_FACES {
            run.neutral_until = Some(now + GRACE_MS);
            return Some("a frame with more tracks than MAX_FACES");
        }
        let in_window = run.neutral_until.is_some_and(|until| now <= until);
        // Every new entry is worked out from the entries before this frame,
        // so a face detected now still counts as remembered for the others.
        let mut detected: Vec<(u32, Seen)> = step
            .faces
            .iter()
            .filter_map(|face| Some((face.who, self.detected_entry(face, now)?)))
            .collect();
        self.take_tracks(step, first_frame || in_window, &mut detected);
        self.seen.extend(detected);
        for face in step.faces.iter().filter(|f| f.detected.is_none()) {
            if let Some(seen) = self.seen.get_mut(&face.who)
                && face.confirmed
                && seen.track == face.track
            {
                seen.confirmed = true;
            }
        }
        in_window
            .then_some("one grace period after a frame with too many tracks or a tracker error")
    }

    /// The candidate rule's step for an accepted frame: drops the kept ids
    /// no track reports, marks each detection in `detected` that is a
    /// candidate, notes the candidates withheld beside a face that may
    /// qualify, and keeps the ids of the detected tracks. `no_first` is set
    /// on a run's first frame (whose ids `forget` cleared) and inside the
    /// neutral window.
    fn take_tracks(&mut self, step: &FrameStep, no_first: bool, detected: &mut [(u32, Seen)]) {
        let reported: BTreeSet<u32> = step.tracks.iter().map(|t| t.id().0).collect();
        self.tracks.retain(|id| reported.contains(id));
        for (_, seen) in detected.iter_mut() {
            seen.candidate = !no_first
                && !seen.confirmed
                && seen.track.is_some_and(|id| !self.tracks.contains(&id));
        }
        for (who, seen) in detected.iter() {
            let beside = detected
                .iter()
                .any(|(other, s)| other != who && s.may_qualify());
            if seen.candidate && beside {
                self.withheld_now.insert(*who);
            }
        }
        for (_, seen) in detected.iter() {
            self.tracks.extend(seen.track);
        }
    }

    /// The entry for `face` detected at `now`, or `None` if it is not
    /// detected.
    fn detected_entry(&self, face: &FaceAt, now: u64) -> Option<Seen> {
        let (truth, reported) = (face.truth?, face.detected?);
        let memories = || {
            self.seen
                .values()
                .filter(|s| s.confirmed && s.remembered_at(now))
        };
        let inherited = memories()
            .filter(|s| !s.excused)
            .any(|s| held_reach(s.reported).intersection(reported).is_some());
        let previous = self.seen.get(&face.who);
        let carried = previous.is_some_and(|p| {
            p.track.is_some()
                && p.track == face.track
                && p.confirmed
                && held_reach(p.reported).intersection(reported).is_some()
        });
        let met_memory = previous.is_some_and(|p| p.met_memory)
            || memories().any(|s| footprint(s).intersection(reported).is_some());
        Some(Seen {
            at_ms: now,
            truth,
            reported,
            excused: false,
            track: face.track,
            confirmed: face.confirmed || inherited || carried,
            met_memory,
            candidate: false,
        })
    }

    /// A declared face is excused once a neighbour's detection meets its
    /// footprint while it is remembered: the policy ends remembered regions
    /// only, never held ones. The footprint is wider than the remembered
    /// region, so the excuse begins a few frames before the policy ends the
    /// region by intersection; the ledger is only more lenient for them.
    fn apply_excuses(&mut self, step: &FrameStep) {
        for who in &step.neighbour_hits {
            if let Some(seen) = self.seen.get_mut(who)
                && step.at_ms - seen.at_ms > GRACE_MS
            {
                seen.excused = true;
                self.excuses_used.entry(*who).or_insert(step.at_ms);
            }
        }
    }

    fn classes(&self, step: &FrameStep) -> Vec<(u32, Class, Seen)> {
        let detected_now = |who: u32| {
            step.faces
                .iter()
                .any(|f| f.who == who && f.detected.is_some())
        };
        self.seen
            .iter()
            .map(|(who, seen)| {
                let class = if detected_now(*who) {
                    Class::Detected
                } else if step.at_ms - seen.at_ms <= GRACE_MS {
                    Class::Held
                } else {
                    Class::Remembered
                };
                (*who, class, *seen)
            })
            .collect()
    }

    /// Faces in the picture beyond the required boxes: bare only in a
    /// pass-through state, or under `Covered`/`Holding`, where each bare one
    /// is counted as a residual.
    fn check_other_faces(
        &mut self,
        step: &FrameStep,
        observed: &Observed<'_>,
        faces: &[(u32, Class, Seen)],
        excuses: &[Excuse],
    ) -> Result<(), String> {
        let shows_camera = matches!(
            observed.policy,
            PolicyOutput::NoPerson | PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs)
        );
        let covering = matches!(
            observed.policy,
            PolicyOutput::Covered | PolicyOutput::Holding
        );
        for face in &step.faces {
            let Some(truth) = face.truth else { continue };
            if shows_camera || !observed.bare(truth) {
                continue;
            }
            if !covering {
                return Err(format!(
                    "face {} is bare under {:?}",
                    face.who, observed.policy
                ));
            }
            let at = faces.iter().position(|(who, _, _)| *who == face.who);
            let list = match at.and_then(|at| excuses.get(at)) {
                Some(Excuse::Withheld) => &mut self.withheld,
                Some(Excuse::Released) => &mut self.released,
                Some(Excuse::None) | None => &mut self.residuals,
            };
            list.push((face.who, step.at_ms));
        }
        Ok(())
    }
}

/// `reported` grown by 1.1 times its width and height on each side, rounded
/// in: the least the held region reaches beyond the box it grows from.
fn held_reach(reported: PixelRect) -> PixelRect {
    let (dx, dy) = (reported.width * 11 / 10, reported.height * 11 / 10);
    PixelRect {
        x: reported.x - dx as i32,
        y: reported.y - dy as i32,
        width: reported.width + 2 * dx,
        height: reported.height + 2 * dy,
    }
}

/// A held face's present box, when it lies within the held reach.
fn moved_within_reach(step: &FrameStep, who: u32, seen: &Seen) -> Option<PixelRect> {
    let face = step.faces.iter().find(|f| f.who == who)?;
    let truth = face.truth?;
    (held_reach(seen.reported).intersection(truth) == Some(truth)).then_some(truth)
}

fn check_required_faces(
    step: &FrameStep,
    observed: &Observed<'_>,
    faces: &[(u32, Class, Seen)],
    excuses: &[Excuse],
    someone_covered: bool,
) -> Result<(), String> {
    for ((who, class, seen), excuse) in faces.iter().zip(excuses) {
        if *excuse != Excuse::None {
            continue;
        }
        if *class == Class::Held
            && let Some(truth) = moved_within_reach(step, *who, seen)
            && observed.bare(truth)
        {
            return Err(format!(
                "face {who} (Held, moved within the held reach) is bare at {truth:?} under {:?}",
                observed.policy
            ));
        }
        let required = match class {
            Class::Detected | Class::Held => true,
            Class::Remembered => someone_covered && !seen.excused && seen.confirmed,
        };
        if required && observed.bare(seen.truth) {
            return Err(format!(
                "face {who} ({class:?}) is bare at {:?} under {:?}",
                seen.truth, observed.policy
            ));
        }
    }
    Ok(())
}

/// The widest a lost face's region may reach: its last true box grown by the
/// builder's footprint reach.
fn footprint(seen: &Seen) -> PixelRect {
    grown(seen.truth, reach(seen.truth))
}

/// Under `Covered` and `Holding`, an unconfirmed remembered face that never
/// met a confirmed remembered face and is not excused shows camera pixels:
/// the policy keeps no region for it, and the builder keeps every other
/// face's footprint off its box.
fn check_unconfirmed_faces(
    observed: &Observed<'_>,
    faces: &[(u32, Class, Seen)],
) -> Result<(), String> {
    if !matches!(
        observed.policy,
        PolicyOutput::Covered | PolicyOutput::Holding
    ) {
        return Ok(());
    }
    for (who, class, seen) in faces {
        let forgotten =
            *class == Class::Remembered && !seen.confirmed && !seen.met_memory && !seen.excused;
        if forgotten && !observed.bare(seen.truth) {
            return Err(format!(
                "face {who} (Remembered, unconfirmed) is covered at {:?} under {:?}",
                seen.truth, observed.policy
            ));
        }
    }
    Ok(())
}
