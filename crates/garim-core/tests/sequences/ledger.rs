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
//! that one's held reach, when a confirmed prediction of the same track was
//! reported since, or when it took confirmation from a held face: its
//! detection is on a track no entry has had (so the policy makes a new
//! record of it) and lies within the held reach of the last reported box
//! of a confirmed face lost within the grace period whose track no
//! detection of this frame is on (itself included, under its earlier
//! track: the policy holds
//! that face's record, whose region reaches that far, and must pass the
//! confirmation on; ADR-0004's second amendment of 2026-12-20). A face
//! whose detection ever met the footprint of a confirmed remembered face,
//! or of a held face that may be confirmed, is marked as having met
//! memory: the policy may have passed confirmation to it where the ledger
//! does not.
//!
//! A face that does not count is treated as not there (ADR-0004's second
//! amendment of 2026-12-20), restated from the scenario's input. A face
//! surely counts when it is confirmed as above, or exempt: its entry was
//! made while the run's exemption was surely open and the face has
//! continued since on the same track within the held reach and the grace
//! period. The exemption is open from the run's start and from a capture
//! silence, and the ledger closes it after the first accepted frame (not
//! refused, not an error) that detects a face that may be confirmed
//! (confirmed, or having met a confirmed face's footprint, remembered or
//! held): never later than the policy does. A face that may not count is
//! excused from every rule that requires it covered, its camera pixels
//! under `Covered` and `Holding` are listed as uncounted, not as residuals,
//! and the state is read from the faces that surely count, widened by the
//! others: a held face that may count allows `Holding`, a detected one
//! `Covered` or `Holding`, beside the face-lost setting. The start-up wait
//! counts every face, as the policy does. "May be confirmed" includes a
//! detection inside the footprint of a held face that may be confirmed and
//! whose track no detection of this frame is on: the policy confirms a new
//! track there at once.
//!
//! The ledger is more lenient than the policy in one place: it ends a
//! remembered face on its re-detection anywhere, where the policy keeps the
//! old region unless the detection lies on it. It is stricter than the
//! decisions in one direction only: an unconfirmed face lost past the grace
//! period whose box the builder keeps apart from every other face's
//! footprint, and that never met a confirmed remembered face, must show
//! camera pixels under `Covered` and `Holding`. It inherits confirmation
//! only where the policy must, and is otherwise lenient.

use std::collections::BTreeMap;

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
    /// The exemption is surely open (see the module's doc).
    exempting: bool,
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
    /// A detection of it met the footprint of a face that may be confirmed
    /// and is remembered, or held and not detected.
    met_memory: bool,
    /// Surely exempt (see the module's doc).
    exempt: bool,
}

impl Seen {
    /// Lost for longer than the grace period at `now`.
    fn remembered_at(&self, now: u64) -> bool {
        now.saturating_sub(self.at_ms) > GRACE_MS
    }

    /// Whether the policy may hold it confirmed.
    fn may_be_confirmed(&self) -> bool {
        self.confirmed || self.met_memory
    }

    /// Whether the policy surely counts it.
    fn surely_counts(&self) -> bool {
        self.confirmed || self.exempt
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
    excuses_used: BTreeMap<u32, u64>,
    residuals: Vec<(u32, u64)>,
    uncounted: Vec<(u32, u64)>,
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

/// Which faces of a frame are detected and held: those that surely count,
/// and those that may.
#[derive(Clone, Copy, Debug)]
struct Present {
    detected: bool,
    held: bool,
    may_be_detected: bool,
    may_be_held: bool,
}

fn check_state(step: &FrameStep, got: PolicyOutput, present: Present) -> Result<(), String> {
    let lost = if step.person == PersonSignal::Absent {
        PolicyOutput::NoPerson
    } else {
        PolicyOutput::FaceNotFound(step.face_lost)
    };
    let fits = if present.held {
        got == PolicyOutput::Holding
    } else if present.detected {
        matches!(got, PolicyOutput::Covered | PolicyOutput::Holding)
    } else {
        got == lost
            || (got == PolicyOutput::Holding && (present.may_be_held || present.may_be_detected))
            || (got == PolicyOutput::Covered && present.may_be_detected)
    };
    if fits {
        return Ok(());
    }
    Err(format!(
        "state {got:?} is wrong with {present:?}, person {:?}, setting {:?}",
        step.person, step.face_lost
    ))
}

impl Ledger {
    /// A ledger before the first frame.
    pub fn new() -> Ledger {
        Ledger {
            run: None,
            seen: BTreeMap::new(),
            excuses_used: BTreeMap::new(),
            residuals: Vec::new(),
            uncounted: Vec::new(),
        }
    }

    /// A new generation or a reset: every face and the run are forgotten.
    pub fn forget(&mut self) {
        self.run = None;
        self.seen.clear();
    }

    /// Judges the frame sent for a capture error: the run ends, the frame is
    /// neutral.
    pub fn judge_capture_error(&mut self, observed: &Observed<'_>) -> Result<(), String> {
        self.forget();
        must_be_neutral(observed, "a capture error")
    }

    /// Judges the frame sent for a capture timeout: the run and every face
    /// stay, the start-up window opens again at the next frame with tracks,
    /// the exemption opens again, and the frame is neutral.
    pub fn judge_capture_silence(&mut self, observed: &Observed<'_>) -> Result<(), String> {
        if let Some(run) = &mut self.run {
            run.started = None;
            run.exempting = true;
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

    /// Each bare face under `Covered` or `Holding` that may not count, as
    /// (identity, capture time).
    pub fn uncounted(&self) -> &[(u32, u64)] {
        &self.uncounted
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
        let present = present(&faces);
        let started = self.run.and_then(|run| run.started).unwrap_or(step.at_ms);
        if !present.may_be_detected && !present.may_be_held && step.at_ms - started <= GRACE_MS {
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
        check_state(step, observed.policy, present)?;
        check_required_faces(step, observed, &faces, present.detected || present.held)?;
        check_unconfirmed_faces(observed, &faces)?;
        self.check_other_faces(step, observed, &faces)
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
        let run = self.run.get_or_insert(Run {
            started: None,
            last: now,
            neutral_until: None,
            exempting: true,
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
        let exempting = run.exempting;
        // Every new entry is worked out from the entries before this frame,
        // so a face detected now still counts as remembered for the others.
        let detected: Vec<(u32, Seen)> = step
            .faces
            .iter()
            .filter_map(|face| Some((face.who, self.detected_entry(step, face, exempting)?)))
            .collect();
        // After this frame's entries are made: a face made in the frame that
        // closes the exemption is exempt.
        if detected.iter().any(|(_, seen)| seen.may_be_confirmed())
            && let Some(run) = &mut self.run
        {
            run.exempting = false;
        }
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

    /// The entry for `face` detected in `step`, or `None` if it is not
    /// detected. `exempting` is the exemption before this frame.
    fn detected_entry(&self, step: &FrameStep, face: &FaceAt, exempting: bool) -> Option<Seen> {
        let (truth, reported) = (face.truth?, face.detected?);
        let now = step.at_ms;
        let memories = || {
            self.seen
                .values()
                .filter(|s| s.confirmed && s.remembered_at(now))
        };
        // A face is held for the policy when no detection of this frame is
        // on its track (the policy places detections by track, not by who
        // the face is): another face detected on that track goes on with
        // its record.
        let track_detected = |track: Option<u32>| {
            track.is_some_and(|track| {
                step.faces
                    .iter()
                    .any(|f| f.detected.is_some() && f.track == Some(track))
            })
        };
        let held_and_may_be_confirmed = || {
            self.seen.values().filter(move |s| {
                s.may_be_confirmed() && !s.remembered_at(now) && !track_detected(s.track)
            })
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
        let new_track = face
            .track
            .is_some_and(|track| self.seen.values().all(|s| s.track != Some(track)));
        let from_held = new_track
            && self.seen.values().any(|s| {
                s.confirmed
                    && !s.excused
                    && !s.remembered_at(now)
                    && !track_detected(s.track)
                    && held_reach(s.reported).intersection(reported).is_some()
            });
        let met_memory = previous.is_some_and(|p| p.met_memory)
            || memories().any(|s| footprint(s).intersection(reported).is_some())
            || held_and_may_be_confirmed().any(|s| footprint(s).intersection(reported).is_some());
        // The same record goes on: the same track, within the grace and the
        // held reach. A face with no entry yet, or seen now on another
        // track, is a new record, made in this frame. The same track out of
        // reach or past the grace may be a record made again at a time the
        // ledger does not know: not surely exempt.
        let same_track = previous.is_some_and(|p| p.track.is_some() && p.track == face.track);
        let continues = previous.is_some_and(|p| {
            !p.remembered_at(now) && held_reach(p.reported).intersection(reported).is_some()
        });
        let exempt = match previous {
            Some(p) if same_track && continues => p.exempt,
            Some(_) if same_track => false,
            _ => exempting,
        };
        Some(Seen {
            at_ms: now,
            truth,
            reported,
            excused: false,
            track: face.track,
            confirmed: face.confirmed || inherited || carried || from_held,
            met_memory,
            exempt,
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
    /// is counted as a residual, or as uncounted when it may not count.
    fn check_other_faces(
        &mut self,
        step: &FrameStep,
        observed: &Observed<'_>,
        faces: &[(u32, Class, Seen)],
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
            let mut entry = faces.iter().filter(|(who, _, _)| *who == face.who);
            let list = match entry.next() {
                Some((_, Class::Detected | Class::Held, seen)) if !seen.surely_counts() => {
                    &mut self.uncounted
                }
                _ => &mut self.residuals,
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

/// Which faces are detected and held, by whether they surely count.
fn present(faces: &[(u32, Class, Seen)]) -> Present {
    let is = |class: Class, sure: bool| {
        faces
            .iter()
            .any(|(_, c, seen)| *c == class && (!sure || seen.surely_counts()))
    };
    Present {
        detected: is(Class::Detected, true),
        held: is(Class::Held, true),
        may_be_detected: is(Class::Detected, false),
        may_be_held: is(Class::Held, false),
    }
}

fn check_required_faces(
    step: &FrameStep,
    observed: &Observed<'_>,
    faces: &[(u32, Class, Seen)],
    someone_covered: bool,
) -> Result<(), String> {
    for (who, class, seen) in faces {
        if *class != Class::Remembered && !seen.surely_counts() {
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
