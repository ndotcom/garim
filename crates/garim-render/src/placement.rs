// SPDX-License-Identifier: GPL-3.0-or-later
//! Where the artwork of a cover region is drawn: placement (b) of
//! ADR-0015, steadied per track by a One Euro filter.
//!
//! The artwork is a square centred on the region, its side the region's
//! longer side (MediaPipe's `square_long`), turned so that its x axis runs
//! along the eye line, from the subject's right eye to the left. Without
//! landmarks (`Holding`), or with eye points that are not usable (closer
//! than an eighth of the region's width, or a line more than 45 degrees
//! from upright, as on a face turned aside: [`usable_eyes`]), it turns back
//! to upright. Only the artwork follows this placement; the 2D mask's
//! opaque fill under it is taken from the region on every frame and never
//! from here (the emoji has no fill).
//!
//! The filtered quantities are the centre, the side and the eye vector,
//! all in pixels, each with its speed divided by the object's size (the
//! mean of the region's width and height, MediaPipe's `GetObjectScale`).
//! No angle is filtered or computed: the filtered vector, divided by its
//! length, is the rotation's cosine and sine, so there is no wrap-around
//! and no library maths.
//!
//! State lives in at most [`MAX_REGIONS`] slots keyed by track. They hold
//! only those five smoothed numbers and a capture time, never a landmark,
//! are cleared on a new capture generation (track ids restart there), and
//! a slot whose track is missing from a frame is freed at the end of that
//! frame. A region without a track, or with no free slot, is placed from
//! its own frame alone.

use std::fmt;

use garim_core::{CaptureGeneration, CaptureTime, CoverPolicy, CoverRegion, OneEuro, TrackId};

/// Filter slots: one per region a plan can hold.
pub(crate) const MAX_REGIONS: usize = CoverPolicy::MAX_REGIONS;

/// The square the artwork is drawn in, in frame pixels. Its `Debug`
/// prints no coordinate: the eye vector comes from landmarks, which are
/// never logged (`privacy-invariants.md`).
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Placement {
    pub(crate) centre_x: f32,
    pub(crate) centre_y: f32,
    pub(crate) side: f32,
    /// The eye vector, left eye minus right eye; its direction is the
    /// square's x axis.
    pub(crate) eye_x: f32,
    pub(crate) eye_y: f32,
}

impl Placement {
    /// The placement from `region` alone: centred, its longer side, the
    /// eye vector from its landmarks when they are usable ([`usable_eyes`])
    /// or `(side, 0)` (upright) otherwise.
    pub(crate) fn raw(region: &CoverRegion) -> Placement {
        let rect = region.rect();
        let (width, height) = (rect.width as f32, rect.height as f32);
        let side = if width < height { height } else { width };
        let (eye_x, eye_y) = match region.landmarks().filter(|_| usable_eyes(region)) {
            Some(eyes) => (
                eyes.left_eye.x as f32 - eyes.right_eye.x as f32,
                eyes.left_eye.y as f32 - eyes.right_eye.y as f32,
            ),
            None => (side, 0.0),
        };
        Placement {
            centre_x: rect.x as f32 + width * 0.5,
            centre_y: rect.y as f32 + height * 0.5,
            side,
            eye_x,
            eye_y,
        }
    }

    /// The eye vector's length.
    fn length(self) -> f32 {
        (self.eye_x * self.eye_x + self.eye_y * self.eye_y).sqrt()
    }

    /// The square's x axis as a unit vector: the eye vector over its
    /// length, or `(1, 0)` (upright) when it is shorter than a pixel, as
    /// coincident eyes give upright in MediaPipe
    /// (`detections_to_rects_calculator.cc`). Coincident or collapsed eye
    /// points are not usable ([`usable_eyes`]) and never get here: every
    /// vector fed in has an x component of at least a pixel, and the
    /// filtered one is a weighted mean of such vectors, so this case is a
    /// guard against rounding and non-finite values. The 2D mask's fill
    /// under the artwork never follows this placement.
    pub(crate) fn direction(self) -> (f32, f32) {
        let length = self.length();
        if length >= 1.0 && length.is_finite() {
            (self.eye_x / length, self.eye_y / length)
        } else {
            (1.0, 0.0)
        }
    }
}

/// Whether `region`'s eye points are used for the roll (ADR-0015: "when
/// eye points count as usable"): they exist, they are at least an eighth of
/// the region's width apart, and their line is within 45 degrees of
/// upright. On a face turned aside the detector's two eye points collapse
/// and their line points anywhere; such a pair is not used and the picture
/// stands upright, eased as for a region without landmarks.
///
/// Integer arithmetic only, so both bounds are exact and inclusive on every
/// platform. Landmarks are not clamped to the frame: the differences are
/// taken in `i64` and the squares in `i128`, which no `i32` point or `u32`
/// width can overflow.
fn usable_eyes(region: &CoverRegion) -> bool {
    let Some(eyes) = region.landmarks() else {
        return false;
    };
    let dx = i64::from(eyes.left_eye.x) - i64::from(eyes.right_eye.x);
    let dy = i64::from(eyes.left_eye.y) - i64::from(eyes.right_eye.y);
    let (dx_wide, dy_wide) = (i128::from(dx), i128::from(dy));
    let width = i128::from(region.rect().width);
    let far_enough = 64 * (dx_wide * dx_wide + dy_wide * dy_wide) >= width * width;
    far_enough && dx > 0 && dy.abs() <= dx
}

impl fmt::Debug for Placement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Placement").finish_non_exhaustive()
    }
}

/// The filter state of one track. Its `Debug` prints the track only.
#[derive(Clone, Copy, PartialEq)]
struct Slot {
    track: TrackId,
    /// Whether a region of this track was placed in the current frame.
    seen: bool,
    /// The time of the last sample taken in.
    time: CaptureTime,
    /// Centre x, centre y, side, eye x, eye y.
    filters: [OneEuro; 5],
}

/// The filter slots of one cover. Its `Debug` prints how many are in use.
pub(crate) struct Slots {
    generation: Option<CaptureGeneration>,
    slots: [Option<Slot>; MAX_REGIONS],
}

impl fmt::Debug for Slot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Slot")
            .field("track", &self.track)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Slots {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let in_use = self.slots.iter().flatten().count();
        f.debug_struct("Slots")
            .field("in_use", &in_use)
            .finish_non_exhaustive()
    }
}

impl Slots {
    pub(crate) fn new() -> Slots {
        Slots {
            generation: None,
            slots: [None; MAX_REGIONS],
        }
    }

    /// Starts a frame of `generation`: a new generation clears every slot,
    /// since track ids restart there.
    pub(crate) fn begin(&mut self, generation: CaptureGeneration) {
        if self.generation != Some(generation) {
            self.slots = [None; MAX_REGIONS];
            self.generation = Some(generation);
        }
        for slot in self.slots.iter_mut().flatten() {
            slot.seen = false;
        }
    }

    /// Where to draw `region`'s artwork in the frame captured at `time`:
    /// filtered when the region has a track that has, or can get, a slot;
    /// its own placement otherwise, and also when `time` is not after the
    /// slot's last sample (the state is then left as it was, as MediaPipe's
    /// `OneEuroFilter::Apply` returns the value for such a timestamp).
    pub(crate) fn place(&mut self, region: &CoverRegion, time: CaptureTime) -> Placement {
        let raw = Placement::raw(region);
        let Some(track) = region.track() else {
            return raw;
        };
        let Some(slot) = self.slot_for(track) else {
            return raw;
        };
        let (next, placed) = match *slot {
            Some(state) => state.follow(region, raw, time),
            None => (Slot::start(track, time, raw), raw),
        };
        *slot = Some(next);
        placed
    }

    /// The slot `track` holds, else a free one; `None` when all are taken.
    fn slot_for(&mut self, track: TrackId) -> Option<&mut Option<Slot>> {
        let held = self
            .slots
            .iter()
            .position(|slot| slot.is_some_and(|s| s.track == track));
        let index = held.or_else(|| self.slots.iter().position(Option::is_none))?;
        self.slots.get_mut(index)
    }

    /// Ends the frame: frees every slot whose track was not placed in it.
    pub(crate) fn end(&mut self) {
        for slot in &mut self.slots {
            if slot.is_some_and(|s| !s.seen) {
                *slot = None;
            }
        }
    }
}

impl Slot {
    /// The state of a track first placed at `raw`, at `time`.
    fn start(track: TrackId, time: CaptureTime, raw: Placement) -> Slot {
        let values = [raw.centre_x, raw.centre_y, raw.side, raw.eye_x, raw.eye_y];
        Slot {
            track,
            seen: true,
            time,
            filters: values.map(OneEuro::start),
        }
    }

    /// The state after `region`, placed `raw` on its own, at `time`, and
    /// the placement to draw. A `time` not after the last sample returns
    /// `raw` and the state unchanged; a non-finite result returns `raw`
    /// and starts the track afresh.
    fn follow(self, region: &CoverRegion, raw: Placement, time: CaptureTime) -> (Slot, Placement) {
        let seen = Slot { seen: true, ..self };
        let step = time.checked_duration_since(self.time);
        let Some(step) = step.filter(|step| !step.is_zero()) else {
            return (seen, raw);
        };
        let rect = region.rect();
        let scale = 2.0 / (rect.width as f32 + rect.height as f32);
        // Without usable eye points the eye vector eases back to upright at
        // the length it had, rather than snapping.
        let (eye_x, eye_y) = match region.landmarks().filter(|_| usable_eyes(region)) {
            Some(_) => (raw.eye_x, raw.eye_y),
            None => (self.placement().length(), 0.0),
        };
        let inputs = [raw.centre_x, raw.centre_y, raw.side, eye_x, eye_y];
        let seconds = step.as_secs_f32();
        let mut next = Slot { time, ..seen };
        for (filter, value) in next.filters.iter_mut().zip(inputs) {
            *filter = filter.apply(value, scale, seconds);
        }
        if next.filters.iter().all(|filter| filter.is_finite()) {
            (next, next.placement())
        } else {
            (Slot::start(self.track, time, raw), raw)
        }
    }

    /// The filtered placement.
    fn placement(self) -> Placement {
        let [centre_x, centre_y, side, eye_x, eye_y] = self.filters.map(OneEuro::value);
        Placement {
            centre_x,
            centre_y,
            side,
            eye_x,
            eye_y,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use garim_core::test_support::fixed_generation;
    use garim_core::{FaceLandmarks, LandmarkPoint, PixelRect};
    use proptest::prelude::*;

    use super::*;

    fn at(micros: u64) -> CaptureTime {
        CaptureTime::from_duration(Duration::from_micros(micros))
    }

    fn region(x: i32, track: Option<u32>, eyes: Option<(i32, i32)>) -> CoverRegion {
        sized(x, (40, 50), track, eyes)
    }

    fn sized(
        x: i32,
        (width, height): (u32, u32),
        track: Option<u32>,
        eyes: Option<(i32, i32)>,
    ) -> CoverRegion {
        let rect = PixelRect {
            x,
            y: 10,
            width,
            height,
        };
        let landmarks = eyes.map(|(dx, dy)| {
            let point = |x, y| LandmarkPoint { x, y };
            FaceLandmarks {
                right_eye: point(x, 20),
                left_eye: point(x + dx, 20 + dy),
                nose_tip: point(x, 30),
                mouth_right: point(x, 40),
                mouth_left: point(x, 40),
            }
        });
        CoverRegion::new(rect, track.map(TrackId), landmarks)
            .unwrap_or_else(|| unreachable!("the test rectangle is not empty"))
    }

    /// Slots after track 1 at x 0 (time 0) then x 6 (time 1 ms).
    fn filtered() -> (Slots, Placement) {
        let mut slots = Slots::new();
        slots.begin(fixed_generation(1));
        slots.place(&region(0, Some(1), Some((20, 0))), at(0));
        slots.end();
        slots.begin(fixed_generation(1));
        let placed = slots.place(&region(6, Some(1), Some((20, 4))), at(1_000));
        slots.end();
        (slots, placed)
    }

    #[test]
    fn a_track_is_filtered_after_its_first_frame() {
        let (_, placed) = filtered();
        let raw = Placement::raw(&region(6, Some(1), Some((20, 4))));
        assert!(placed.centre_x < raw.centre_x, "{placed:?}");
    }

    /// Track 1 of `size` at x 0, then at x `moved` 1 ms later: the second
    /// placement.
    fn second_placement(size: (u32, u32), moved: i32) -> Placement {
        let mut slots = Slots::new();
        slots.begin(fixed_generation(1));
        slots.place(&sized(0, size, Some(1), None), at(0));
        slots.place(&sized(moved, size, Some(1), None), at(1_000))
    }

    /// MediaPipe's formulas by hand for the centre x of a 40x50 region
    /// moving 6 px in 1 ms (`te = 0.001`), speed scaled by
    /// `1 / mean(40, 50) = 1/45`:
    ///
    /// - raw speed `6 / 45 / 0.001 = 133.333` sizes per second;
    /// - `alpha(1 Hz) = 1 / (1 + (1/2π) / 0.001) = 0.00624395`, so the
    ///   filtered speed is `0.832527`;
    /// - cutoff `0.05 + 80 · 0.832527 = 66.6522` Hz, `alpha = 1 / (1 +
    ///   1/(2π · 66.6522 · 0.001)) = 0.295173`;
    /// - centre `20 + 0.295173 · 6 = 21.7710` (raw 26).
    ///
    /// Dropping the 1/size scale gives a cutoff of about 2997 Hz and a
    /// centre of 25.70; the step taken in milliseconds (1 instead of 0.001)
    /// gives an alpha of 0.983 and a centre of 25.90.
    #[test]
    fn the_filter_scales_speed_by_size_and_takes_the_step_in_seconds() {
        let placed = second_placement((40, 50), 6);
        assert!(
            (placed.centre_x - 21.7710).abs() < 1e-3,
            "{}",
            placed.centre_x
        );
        // Twice the size moving twice as far: the same speed in sizes, so
        // the same alpha and exactly twice the lag.
        let large = second_placement((80, 100), 12);
        assert_eq!(52.0 - large.centre_x, 2.0 * (26.0 - placed.centre_x));
    }

    #[test]
    fn debug_prints_no_coordinate() {
        let (slots, placed) = filtered();
        let printed = format!("{placed:?} {slots:?} {:?}", slots.slots[0]);
        assert_eq!(
            printed,
            "Placement { .. } Slots { in_use: 1, .. } Some(Slot { track: TrackId(1), .. })"
        );
    }

    fn assert_raw_and_kept(time: CaptureTime) {
        let (mut slots, _) = filtered();
        let kept = slots.slots;
        slots.begin(fixed_generation(1));
        let moved = region(30, Some(1), Some((20, 9)));
        assert_eq!(slots.place(&moved, time), Placement::raw(&moved));
        slots.end();
        assert_eq!(slots.slots, kept);
    }

    #[test]
    fn equal_stamps_use_the_raw_placement_and_keep_the_state() {
        assert_raw_and_kept(at(1_000));
    }

    #[test]
    fn an_earlier_stamp_uses_the_raw_placement_and_keeps_the_state() {
        assert_raw_and_kept(at(500));
    }

    /// The step is taken in integer time before it becomes seconds, so a
    /// clock that has run for 30 days gives the same placements as one
    /// that has just started.
    #[test]
    fn the_filter_works_after_thirty_days_of_uptime() {
        let run = |origin: u64| {
            let mut slots = Slots::new();
            (0..10_u32)
                .map(|i| {
                    slots.begin(fixed_generation(1));
                    let eyes = Some((20, i as i32 % 3));
                    let placed = slots.place(
                        &region(3 * i as i32, Some(1), eyes),
                        at(origin + 33_333 * u64::from(i)),
                    );
                    slots.end();
                    placed
                })
                .collect::<Vec<_>>()
        };
        let thirty_days = 30 * 24 * 3_600 * 1_000_000;
        assert_eq!(run(0), run(thirty_days));
    }

    /// A region of `size` at x 0 with no track and the eye vector `eyes`.
    fn eyes_in(size: (u32, u32), eyes: (i32, i32)) -> CoverRegion {
        sized(0, size, None, Some(eyes))
    }

    /// Whether `placed` stands upright as a region without landmarks does.
    fn upright(placed: Placement) -> bool {
        placed.eye_x == placed.side && placed.eye_y == 0.0
    }

    /// Whether `placed` turns along the eye vector `(dx, dy)`.
    fn along(placed: Placement, (dx, dy): (i32, i32)) -> bool {
        placed.eye_x == dx as f32 && placed.eye_y == dy as f32
    }

    #[test]
    fn eyes_closer_than_an_eighth_of_the_region_are_not_used_for_roll() {
        // 18.4 degrees: within the angle rule, so only the distance refuses.
        assert!(upright(Placement::raw(&eyes_in((160, 160), (18, 6)))));
        assert!(along(
            Placement::raw(&eyes_in((160, 160), (20, 6))),
            (20, 6)
        ));
        // Exactly an eighth of 160: usable.
        assert!(along(
            Placement::raw(&eyes_in((160, 160), (20, 0))),
            (20, 0)
        ));
        // The bound is against the width, not the longer side: the same
        // pair in a region 160 wide and 240 high is usable.
        assert!(along(
            Placement::raw(&eyes_in((160, 240), (20, 0))),
            (20, 0)
        ));
    }

    #[test]
    fn an_eye_line_beyond_45_degrees_is_not_used_for_roll() {
        assert!(upright(Placement::raw(&eyes_in((160, 160), (40, 41)))));
        assert!(along(
            Placement::raw(&eyes_in((160, 160), (40, 40))),
            (40, 40)
        ));
        assert!(upright(Placement::raw(&eyes_in((160, 160), (40, -41)))));
        assert!(along(
            Placement::raw(&eyes_in((160, 160), (40, -40))),
            (40, -40)
        ));
        assert!(upright(Placement::raw(&eyes_in((160, 160), (-40, 0)))));
        assert!(upright(Placement::raw(&eyes_in((160, 160), (0, 40)))));
        // Far enough apart for a 40-wide region: only the angle refuses.
        assert!(upright(Placement::raw(&eyes_in((40, 40), (10, 30)))));
    }

    /// The gate's arithmetic at the types' extremes. The second case is
    /// under the bound (64 x 4e8 squared, about 1.02e19, against a width
    /// squared of about 1.84e19), but both sides pass `i64::MAX`, so a
    /// saturating `i64` would call it usable; any exact arithmetic passes.
    #[test]
    fn the_gate_does_not_overflow_at_the_types_extremes() {
        let region = |right: i32, left: i32| {
            let rect = PixelRect {
                x: 0,
                y: 0,
                width: u32::MAX,
                height: 1,
            };
            let point = |x| LandmarkPoint { x, y: 0 };
            let landmarks = FaceLandmarks {
                right_eye: point(right),
                left_eye: point(left),
                nose_tip: point(0),
                mouth_right: point(0),
                mouth_left: point(0),
            };
            CoverRegion::new(rect, None, Some(landmarks))
                .unwrap_or_else(|| unreachable!("the test rectangle is not empty"))
        };
        assert!(usable_eyes(&region(i32::MIN, i32::MAX)));
        assert!(!usable_eyes(&region(0, 400_000_000)));
    }

    /// Track 1 of `size` at x 0, one frame every 33,333 us with the eye
    /// vectors `eyes`: the placement drawn on each frame.
    fn follow_track(size: (u32, u32), eyes: &[(i32, i32)]) -> Vec<Placement> {
        let mut slots = Slots::new();
        (0_u64..)
            .zip(eyes)
            .map(|(i, &eyes)| {
                slots.begin(fixed_generation(1));
                let placed = slots.place(&sized(0, size, Some(1), Some(eyes)), at(33_333 * i));
                slots.end();
                placed
            })
            .collect()
    }

    fn degrees(placed: Placement) -> f32 {
        placed.eye_y.atan2(placed.eye_x).to_degrees()
    }

    #[test]
    fn a_gated_frame_takes_the_no_landmarks_path() {
        let mut eyes = vec![(40, 15); 10];
        eyes.push((5, 1));
        let placed = follow_track((160, 160), &eyes);
        let (before, after) = (placed[9], placed[10]);
        assert!(
            (after.length() - before.length()).abs() < 0.1 * before.length(),
            "{} to {}",
            before.length(),
            after.length()
        );
        assert!(degrees(after) <= degrees(before));
    }

    /// The requirement is the bound on every frame. The angle after the
    /// last frame, 8.13e-7 degrees, is a figure this filter gives on this
    /// sequence, pinned to notice a change of the filter, not a
    /// requirement. The test isolates neither rule (tests above do).
    #[test]
    fn a_face_turning_aside_never_flips_the_picture() {
        let mut eyes = vec![(40, 10), (25, 12), (12, 14), (4, 9), (-3, 6), (-6, -4)];
        eyes.extend([(-6, -4); 60]);
        let placed = follow_track((160, 160), &eyes);
        for (i, placed) in placed.iter().enumerate() {
            assert!(placed.eye_x > 0.0, "frame {i}");
            assert!(degrees(*placed) <= 45.0, "frame {i}: {}", degrees(*placed));
        }
        let last = degrees(placed[placed.len() - 1]);
        assert!((last - 8.134e-7).abs() < 1e-9, "{last:e}");
    }

    /// Frames alternating between `usable` and `gated`, 60 in all,
    /// starting on `usable`.
    fn alternating(usable: (i32, i32), gated: (i32, i32)) -> Vec<(i32, i32)> {
        (0..60)
            .map(|i| if i % 2 == 0 { usable } else { gated })
            .collect()
    }

    fn assert_between(placed: &[Placement], top_degrees: f32) {
        for (i, placed) in placed.iter().enumerate() {
            let angle = degrees(*placed);
            assert!(placed.eye_x >= 0.0, "frame {i}");
            assert!(
                (-0.5..=top_degrees + 0.5).contains(&angle),
                "frame {i}: {angle}"
            );
        }
    }

    #[test]
    fn a_face_hovering_at_the_distance_bound_stays_between_its_targets() {
        let placed = follow_track((160, 160), &alternating((21, 7), (19, 6)));
        assert_between(&placed, 18.43);
        for (i, pair) in placed.windows(2).enumerate().skip(10) {
            let step = (pair[1].length() - pair[0].length()).abs();
            assert!(step < 1.0, "frame {}: {step}", i + 1);
        }
    }

    /// A too-close frame's line (here -79 degrees) is not fed to the filter.
    #[test]
    fn close_frames_with_a_wild_line_do_not_turn_a_hovering_face() {
        let placed = follow_track((160, 160), &alternating((21, 7), (3, -15)));
        assert_between(&placed, 18.43);
    }

    /// No bound on the length: on the way back from a gated frame the raw
    /// eye vector is fed again and the length swings by a few pixels.
    ///
    /// Steps of the angle are not bounded either. Here the largest is
    /// 41.7 degrees in one frame (43.5 to 1.9, frame 1), through the filter:
    /// a gated frame feeds an upright vector, and the filter's speed term
    /// lets it follow almost at once. The largest found on synthetic
    /// sequences is 44.1 degrees, from a track's first frame, which is drawn
    /// unfiltered: (40, 40) then a gated (39, 40) on this 80-wide region.
    #[test]
    fn an_eye_line_hovering_at_45_degrees_stays_between_its_targets() {
        let placed = follow_track((80, 80), &alternating((20, 19), (19, 20)));
        assert_between(&placed, 43.53);
    }

    fn coordinate() -> impl Strategy<Value = i32> {
        prop_oneof![Just(i32::MIN), Just(i32::MAX), Just(0), -2_000_i32..2_000]
    }

    fn any_region() -> impl Strategy<Value = CoverRegion> {
        let eyes = proptest::option::of((coordinate(), coordinate(), coordinate(), coordinate()));
        let rect = (
            coordinate(),
            coordinate(),
            1_u32..=u32::MAX,
            1_u32..=u32::MAX,
        );
        let track = proptest::option::of(0_u32..3);
        (rect, eyes, track).prop_map(|((x, y, width, height), eyes, track)| {
            let point = |x, y| LandmarkPoint { x, y };
            let landmarks = eyes.map(|(rx, ry, lx, ly)| FaceLandmarks {
                right_eye: point(rx, ry),
                left_eye: point(lx, ly),
                nose_tip: point(rx, ly),
                mouth_right: point(lx, ry),
                mouth_left: point(rx, ry),
            });
            let rect = PixelRect {
                x,
                y,
                width,
                height,
            };
            CoverRegion::new(rect, track.map(TrackId), landmarks)
                .unwrap_or_else(|| unreachable!("width and height are at least 1"))
        })
    }

    fn all_finite(slots: &Slots) -> bool {
        slots
            .slots
            .iter()
            .flatten()
            .all(|slot| slot.filters.iter().all(|filter| filter.is_finite()))
    }

    fn finite(placed: Placement) -> bool {
        [
            placed.centre_x,
            placed.centre_y,
            placed.side,
            placed.eye_x,
            placed.eye_y,
        ]
        .iter()
        .all(|value| value.is_finite())
    }

    proptest! {
        #[test]
        fn no_stamp_or_region_sequence_leaves_a_non_finite_state(
            frames in proptest::collection::vec(
                (prop_oneof![Just(0_u64), Just(1), Just(u64::MAX / 2), 0_u64..100_000], any_region()),
                1..12,
            ),
        ) {
            let mut slots = Slots::new();
            for (micros, region) in frames {
                slots.begin(fixed_generation(1));
                let placed = slots.place(&region, at(micros));
                slots.end();
                prop_assert!(finite(placed), "{:?}", placed);
                prop_assert!(all_finite(&slots));
            }
        }
    }
}
