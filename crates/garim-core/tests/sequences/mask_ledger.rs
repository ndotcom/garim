// SPDX-License-Identifier: GPL-3.0-or-later
//! The health-mask style's judge: it reads the plans themselves, beside the
//! pixel ledger, and checks the style's rules (ADR-0004, amendment of
//! 2026-12-05) on them.
//!
//! It keeps its own record of what was shown, derived only from the plans it
//! saw and the script's truth, never from the policy: the last live plan (a
//! `Covered` or `Holding` plan without a stand request), the faces masked in
//! it and since when (each face's unbroken run of live plans in which it was
//! masked), and which faces were detected and drawn blurred since their last
//! mask. A face is known by its ground-truth identity; a face lost for longer
//! than the grace period is no longer shown masked (the policy keeps "the
//! same face" only across a brief loss).
//!
//! The rules, on every plan of a frame under the style:
//! - in a live plan every region is drawn `Mask` or `Blur`;
//! - `Mask` only on a detected face the script made ready, that the pixel
//!   ledger knows, on this frame or an earlier one of the run, as
//!   confirmed or as having met a confirmed memory (its one-directional
//!   model: it never demands a mask, it only forbids one);
//!   at most two, on distinct slots; a face shown masked keeps its slot;
//! - a face that was detected and drawn `Blur` since its last `Mask` is
//!   drawn `Mask` again only on a frame the script made it ready to start;
//! - a stand request only on a `Covered` or `Holding` plan; never between a
//!   `Neutral` plan (or the start, or a style change) and the next live
//!   plan; the first request of a run needs a face shown masked that is not
//!   masked now (lapsing); no request later than its bound after the last
//!   live plan: 11 s while one face is shown masked or masked now, 1 s while
//!   two or more are; and `not_before` at or after every lapsing face's
//!   `shown_since`.
//!
//! It is lenient where the policy may be stricter: one identity can be two
//! records in the policy (an id switch), and the ledger counts it once. A
//! new track of a face shown masked under another track is such a second
//! record: it takes confirmation from the held record at once (ADR-0004's
//! second amendment of 2026-12-20) and may be masked in the other slot
//! while the held record keeps its own; the ledger does not count that mask
//! as the face's, so the face stays lapsing until the new track is shown
//! masked on a live plan.

use std::collections::{BTreeMap, BTreeSet};

use garim_core::{PixelRect, PolicyOutput, RegionDraw, Slot, StandRequest, TrackId};

use super::{FaceAt, FrameStep, GRACE_MS};

/// One region of a plan as the judge sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionSeen {
    /// The area.
    pub rect: PixelRect,
    /// The track it came from.
    pub track: Option<TrackId>,
    /// Whether it is a detected face's region (it carries landmarks).
    pub detected: bool,
    /// How it is drawn.
    pub draw: RegionDraw,
}

/// One frame's plan as the judge sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanSeen {
    /// The frame's capture time.
    pub at_ms: u64,
    /// The plan's policy.
    pub policy: PolicyOutput,
    /// Its stand request.
    pub stand: Option<StandRequest>,
    /// Its regions in plan order.
    pub regions: Vec<RegionSeen>,
}

/// A face masked in an unbroken run of live plans.
#[derive(Clone, Copy, Debug)]
struct Shown {
    since: u64,
    slot: Slot,
    /// The track it was masked on.
    track: Option<TrackId>,
}

/// The judge for one run of a sequence.
pub struct MaskLedger {
    last_live: Option<u64>,
    /// The previous plan asked to stand.
    standing: bool,
    shown: BTreeMap<u32, Shown>,
    /// Faces detected and drawn `Blur` since their last `Mask`.
    needs_start: BTreeSet<u32>,
    /// Faces the pixel ledger has known as possibly confirmed on some
    /// frame of the run. Kept per identity: after an id switch the policy's
    /// new record inherits the old record's confirmation, which the pixel
    /// ledger, keyed by identity, no longer shows on the new track.
    confirmed_once: BTreeSet<u32>,
    last_detected: BTreeMap<u32, u64>,
}

impl Default for MaskLedger {
    fn default() -> MaskLedger {
        MaskLedger::new()
    }
}

/// The face detected on `track` in `step`.
fn face_of(step: &FrameStep, track: Option<TrackId>) -> Option<&FaceAt> {
    let track = track?.0;
    let mut faces = step.faces.iter();
    faces.find(|f| f.track == Some(track) && f.detected.is_some())
}

impl MaskLedger {
    /// A judge before the first plan.
    pub fn new() -> MaskLedger {
        MaskLedger {
            last_live: None,
            standing: false,
            shown: BTreeMap::new(),
            needs_start: BTreeSet::new(),
            confirmed_once: BTreeSet::new(),
            last_detected: BTreeMap::new(),
        }
    }

    /// A Neutral cause outside a plan (a capture error or silence, a new
    /// generation) or a frame planned without the style: nothing shown
    /// before it may stand after it.
    pub fn forget(&mut self) {
        self.last_live = None;
        self.standing = false;
        self.shown.clear();
    }

    /// Judges `plan`, made for `step`; `confirmed` says whether the policy
    /// may hold a face confirmed.
    pub fn judge(
        &mut self,
        step: &FrameStep,
        plan: &PlanSeen,
        confirmed: &dyn Fn(u32) -> bool,
    ) -> Result<(), String> {
        self.age(step);
        let detected = step.faces.iter().filter(|f| f.detected.is_some());
        let known = detected.map(|f| f.who).filter(|who| confirmed(*who));
        self.confirmed_once.extend(known);
        let covering = matches!(plan.policy, PolicyOutput::Covered | PolicyOutput::Holding);
        if plan.stand.is_some() && !covering {
            return Err(format!("a stand request on a {:?} plan", plan.policy));
        }
        // Covering off shows no face masked, so nothing shown before it may
        // stand after it, as after a Neutral plan.
        if matches!(
            plan.policy,
            PolicyOutput::Neutral | PolicyOutput::NotCovering
        ) {
            self.forget();
            return Ok(());
        }
        if !covering {
            self.standing = false;
            return Ok(());
        }
        let masked = self.check_regions(step, plan)?;
        match plan.stand {
            Some(request) => self.check_request(step.at_ms, request, &masked),
            None => {
                self.live(step.at_ms, &masked);
                Ok(())
            }
        }
    }

    /// Takes in this frame's detections: a face lost for longer than the
    /// grace period before this frame is no longer shown masked.
    fn age(&mut self, step: &FrameStep) {
        let now = step.at_ms;
        let lost = |last: &u64| now.saturating_sub(*last) > GRACE_MS;
        let gone: Vec<u32> = (self.shown.keys())
            .filter(|who| self.last_detected.get(who).is_none_or(lost))
            .copied()
            .collect();
        for who in gone {
            self.shown.remove(&who);
        }
        for face in step.faces.iter().filter(|f| f.detected.is_some()) {
            self.last_detected.insert(face.who, now);
        }
    }

    /// The regions' draws; returns the faces masked, with their slots and
    /// tracks.
    fn check_regions(
        &mut self,
        step: &FrameStep,
        plan: &PlanSeen,
    ) -> Result<BTreeMap<u32, (Slot, Option<TrackId>)>, String> {
        let mut masked = BTreeMap::new();
        for region in &plan.regions {
            match region.draw {
                RegionDraw::AsStyle => {
                    return Err(format!(
                        "region {:?} drawn AsStyle in a live plan",
                        region.rect
                    ));
                }
                RegionDraw::Blur => {
                    if let (true, Some(face)) = (region.detected, face_of(step, region.track)) {
                        self.needs_start.insert(face.who);
                    }
                }
                RegionDraw::Mask(slot) => {
                    let Some(who) = self.check_mask(step, region, slot)? else {
                        continue;
                    };
                    let taken = masked.values().any(|(s, _)| *s == slot);
                    if taken || masked.insert(who, (slot, region.track)).is_some() {
                        return Err(format!("two masks on slot {slot:?} or on face {who}"));
                    }
                }
            }
        }
        Ok(masked)
    }

    /// One `Mask` region: whose face it is, after the checks on it; `None`
    /// for a second record of a face shown masked on another track (see the
    /// module's doc).
    fn check_mask(
        &mut self,
        step: &FrameStep,
        region: &RegionSeen,
        slot: Slot,
    ) -> Result<Option<u32>, String> {
        let Some(face) = face_of(step, region.track) else {
            return Err(format!(
                "a mask on {:?}, which is no detected face",
                region.rect
            ));
        };
        let who = face.who;
        if !face.ready {
            return Err(format!(
                "a mask on face {who}, which the script did not make ready"
            ));
        }
        if !self.confirmed_once.contains(&who) {
            return Err(format!("a mask on face {who}, which cannot be confirmed"));
        }
        if self.needs_start.remove(&who) && !face.ready_to_start {
            return Err(format!(
                "a mask on face {who}, blurred since its last mask, without ready to start"
            ));
        }
        if let Some(shown) = self.shown.get(&who) {
            if shown.track != region.track {
                return Ok(None);
            }
            if shown.slot != slot {
                return Err(format!(
                    "face {who} shown masked in slot {:?} is masked in {slot:?}",
                    shown.slot
                ));
            }
        }
        Ok(Some(who))
    }

    /// A plan that asks to stand.
    fn check_request(
        &mut self,
        now: u64,
        request: StandRequest,
        masked: &BTreeMap<u32, (Slot, Option<TrackId>)>,
    ) -> Result<(), String> {
        let Some(last_live) = self.last_live else {
            return Err("a stand request before any live plan since a Neutral plan".to_owned());
        };
        let lapsing: Vec<(&u32, &Shown)> = (self.shown.iter())
            .filter(|(who, _)| !masked.contains_key(who))
            .collect();
        if !self.standing && lapsing.is_empty() {
            return Err("the first stand request of a run has no lapsing face shown masked".into());
        }
        let counted = self
            .shown
            .keys()
            .chain(masked.keys())
            .collect::<BTreeSet<_>>();
        let bound = match counted.len() {
            0 => return Err("a stand request with no face shown masked or masked now".into()),
            1 => 11_000,
            _ => 1_000,
        };
        if now - last_live > bound {
            return Err(format!(
                "a stand request {} ms after the last live plan, past its bound of {bound} ms",
                now - last_live
            ));
        }
        let not_before = u64::try_from(request.not_before.as_duration().as_millis()).unwrap_or(0);
        if let Some((who, shown)) = lapsing.iter().find(|(_, s)| not_before < s.since) {
            return Err(format!(
                "not_before {not_before} is before face {who}'s shown_since {}",
                shown.since
            ));
        }
        self.standing = true;
        Ok(())
    }

    /// A live plan: the faces masked in it are shown masked.
    fn live(&mut self, now: u64, masked: &BTreeMap<u32, (Slot, Option<TrackId>)>) {
        self.last_live = Some(now);
        self.standing = false;
        self.shown.retain(|who, _| masked.contains_key(who));
        for (who, (slot, track)) in masked {
            let shown = Shown {
                since: now,
                slot: *slot,
                track: *track,
            };
            self.shown.entry(*who).or_insert(shown);
        }
    }
}
