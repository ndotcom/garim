// SPDX-License-Identifier: GPL-3.0-or-later
//! Where the artwork of a cover region is drawn: placement (b) of
//! ADR-0015, steadied per track by a One Euro filter.
//!
//! The artwork is a square centred on the region, its side the region's
//! longer side (MediaPipe's `square_long`), turned so that its x axis runs
//! along the eye line, from the subject's right eye to the left. Without
//! landmarks (`Holding`) it turns back to upright. Only the artwork follows
//! this placement; the 2D mask's opaque fill under it is taken from the
//! region on every frame and never from here (the emoji has no fill).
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
    /// eye vector from its landmarks or `(side, 0)` (upright) without.
    pub(crate) fn raw(region: &CoverRegion) -> Placement {
        let rect = region.rect();
        let (width, height) = (rect.width as f32, rect.height as f32);
        let side = if width < height { height } else { width };
        let (eye_x, eye_y) = match region.landmarks() {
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
    /// (`detections_to_rects_calculator.cc`). A fast turn through
    /// upside-down can pass the filtered vector near zero and snap the
    /// artwork upright for a frame; the 2D mask's fill under it does not
    /// move.
    pub(crate) fn direction(self) -> (f32, f32) {
        let length = self.length();
        if length >= 1.0 && length.is_finite() {
            (self.eye_x / length, self.eye_y / length)
        } else {
            (1.0, 0.0)
        }
    }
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
        // Without landmarks the eye vector eases back to upright at the
        // length it had, rather than snapping.
        let (eye_x, eye_y) = match region.landmarks() {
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
