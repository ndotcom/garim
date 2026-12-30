// SPDX-License-Identifier: GPL-3.0-or-later
//! The one-slot, newest-wins mailbox of frame-and-plan pairs from the
//! inference thread to the output thread, and the shelf the plans return on.
//!
//! Three plans exist, made at start. The inference thread always holds one;
//! [`Slot::put`] hands it over with its frame and returns another: the
//! displaced pair's, else one from the shelf. The output thread holds at
//! most one pair and shelves its plan before it takes the next, so when the
//! slot was empty the shelf holds at least one plan. After [`Slot::close`]
//! nothing is held: the frame is released and the pair's own plan comes
//! back, `displaced: false`. Nothing allocates after [`Slot::new`].

use std::sync::atomic::AtomicBool;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use garim_capture::PooledFrame;
use garim_core::{CaptureTime, CoverPlan, StageError};

use super::{Settings, lock};

/// A frame, or the capture error that came instead, with the plan made for
/// it and what the plan was made under.
pub(super) struct Pair {
    pub(super) frame: Result<PooledFrame, StageError>,
    pub(super) plan: CoverPlan,
    /// The frame's capture time; for an error, the clock when it arrived.
    pub(super) captured: CaptureTime,
    /// The settings the inference thread read once for this frame: a pair
    /// drawn under others is sent only inside the output limit and is not
    /// sent again.
    pub(super) settings: Settings,
    /// `Shared::epoch` when the pair was handed over: a frame from an older
    /// epoch is not sent again.
    pub(super) epoch: u64,
    /// The landmark stage is closed for this frame (its model cannot be
    /// used until the style is switched off and on): a hint for the
    /// window's note only, read by the output thread with the blur it drew.
    pub(super) masks_unavailable: bool,
}

/// What [`Slot::put`] gives back.
pub(super) struct Returned {
    pub(super) plan: CoverPlan,
    /// Whether a pair was dropped instead of sent: the waiting one it
    /// replaced, or this one when no plan was spare. A put refused because
    /// the loop was asked to stop is not a dropped pair and reports `false`.
    pub(super) displaced: bool,
}

pub(super) struct Slot {
    state: Mutex<State>,
    ready: Condvar,
}

struct State {
    pair: Option<Pair>,
    shelf: [Option<CoverPlan>; 3],
    /// Whether the missing spare has been logged. Never cleared: the case
    /// is reached only after a bug has lost a plan, and then puts alternate
    /// between finding a spare and not, so a flag cleared on a find would
    /// log every other frame. Once for the slot's life, as the kernel's
    /// `printk_once` and glog's `LOG_FIRST_N` do.
    shortage_logged: bool,
    /// Set by `close`, never cleared: the loop has been asked to stop.
    closed: bool,
}

impl Slot {
    /// A slot holding no pair, with `spare` on the shelf.
    pub(super) fn new(spare: [CoverPlan; 2]) -> Slot {
        let [first, second] = spare;
        let slot = Slot {
            state: Mutex::new(State {
                pair: None,
                shelf: [Some(first), Some(second), None],
                shortage_logged: false,
                closed: false,
            }),
            ready: Condvar::new(),
        };
        // Boxes the pthread primitives on Apple systems now, not per frame.
        drop(lock(&slot.state));
        slot.ready.notify_all();
        slot
    }

    /// Puts `pair` in the slot, replacing a waiting one, and returns a plan
    /// for the inference thread: the displaced pair's, else a spare. With
    /// neither (which the count of plans rules out) the pair is not put and
    /// its own plan comes back, so the output holds its last frame to the
    /// bound and then goes neutral by its limit, rather than the loop
    /// allocating or stopping. After [`Slot::close`] nothing is held: the
    /// frame is released and the pair's own plan comes back, `displaced:
    /// false`. Frames are released after the lock. Every
    /// plan returned holds no mask pose: a pose lives only in the plan of
    /// a pair still to be drawn.
    pub(super) fn put(&self, pair: Pair) -> Returned {
        let mut returned = self.put_pair(pair);
        returned.plan.clear_mask_poses();
        returned
    }

    fn put_pair(&self, pair: Pair) -> Returned {
        let mut state = lock(&self.state);
        // First: a put refused for the stop is neither a displaced pair nor
        // a lost plan. The pair's frame is released after the lock.
        if state.closed {
            drop(state);
            return Returned {
                plan: pair.plan,
                displaced: false,
            };
        }
        if let Some(old) = state.pair.take() {
            state.pair = Some(pair);
            drop(state);
            self.ready.notify_all();
            return Returned {
                plan: old.plan,
                displaced: true,
            };
        }
        let Some(spare) = state.shelf.iter_mut().find_map(Option::take) else {
            let first = !state.shortage_logged;
            state.shortage_logged = true;
            drop(state);
            if first {
                tracing::error!("no spare cover plan; the frame is not handed over");
            }
            return Returned {
                plan: pair.plan,
                displaced: true,
            };
        };
        state.pair = Some(pair);
        drop(state);
        self.ready.notify_all();
        Returned {
            plan: spare,
            displaced: false,
        }
    }

    /// The waiting pair, waiting up to `timeout` for one; `None` when none
    /// came in time or `stop` was set.
    pub(super) fn take(&self, timeout: Duration, stop: &AtomicBool) -> Option<Pair> {
        let state = lock(&self.state);
        let stopping = || stop.load(std::sync::atomic::Ordering::Acquire);
        let (mut state, _) = self
            .ready
            .wait_timeout_while(state, timeout, |state| state.pair.is_none() && !stopping())
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.pair.take()
    }

    /// Returns a used plan to the shelf, without its mask poses.
    pub(super) fn shelve(&self, mut plan: CoverPlan) {
        plan.clear_mask_poses();
        let mut state = lock(&self.state);
        if let Some(empty) = state.shelf.iter_mut().find(|place| place.is_none()) {
            *empty = Some(plan);
        }
    }

    /// Gives up the waiting pair and holds none from here on: the pair's
    /// plan returns to the shelf without its mask poses, its frame is
    /// released after the lock. Wakes a waiting `take` so it sees the stop
    /// flag. Idempotent.
    pub(super) fn close(&self) {
        let mut state = lock(&self.state);
        state.closed = true;
        let pair = state.pair.take();
        drop(state);
        // A place is free: the inference thread always holds one of the
        // three plans and the waiting pair held another.
        if let Some(pair) = pair {
            self.shelve(pair.plan);
        }
        self.ready.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    use garim_core::test_support::{mask_poses, set_mask_pose};
    use garim_core::{CaptureErrorKind, CaptureTime, CoverPlan, FacePose, Slot, StageError};

    use super::{Pair, Slot as HandOff, lock};

    #[derive(Clone, Copy, Debug)]
    enum Step {
        /// The inference thread hands over the plan it holds.
        Put,
        /// The output thread takes a pair, if it holds no plan.
        Take,
        /// The output thread shelves the plan it holds.
        Shelve,
        /// The loop is asked to stop: after it a put returns the putter's
        /// own plan and a take gives nothing.
        Close,
    }

    fn plans_in(slot: &HandOff) -> usize {
        let state = lock(&slot.state);
        usize::from(state.pair.is_some()) + state.shelf.iter().flatten().count()
    }

    /// Every sequence of up to eight steps, run as the two threads run
    /// them: the three plans made at start stay accounted for, with the
    /// inference thread, the output thread, in the slot or on the shelf.
    /// It does not catch a `close` that does nothing;
    /// `a_closed_slot_gives_up_its_pair_and_holds_no_later_one` does.
    #[test]
    fn every_sequence_of_puts_takes_and_shelves_keeps_three_plans() {
        let steps = [Step::Put, Step::Take, Step::Shelve, Step::Close];
        for length in 1..=8u32 {
            for code in 0..4usize.pow(length) {
                let sequence: Vec<Step> = (0..length)
                    .map(|i| steps[code / 4usize.pow(i) % 4])
                    .collect();
                run(&sequence);
            }
        }
    }

    fn run(sequence: &[Step]) {
        let slot = HandOff::new([CoverPlan::new(), CoverPlan::new()]);
        let stop = AtomicBool::new(false);
        let mut inference = CoverPlan::new();
        let mut output: Option<CoverPlan> = None;
        let mut closed = false;
        for step in sequence {
            match step {
                Step::Put => {
                    let pair = Pair {
                        frame: Err(StageError::capture(CaptureErrorKind::Timeout)),
                        plan: inference,
                        captured: CaptureTime::from_duration(Duration::ZERO),
                        settings: crate::settings::UserSettings::default().pipeline(false),
                        epoch: 0,
                        masks_unavailable: false,
                    };
                    inference = slot.put(pair).plan;
                }
                Step::Take if output.is_none() => {
                    output = slot.take(Duration::ZERO, &stop).map(|pair| pair.plan);
                    assert!(!closed || output.is_none(), "after {sequence:?}");
                }
                Step::Take => {}
                Step::Shelve => {
                    if let Some(plan) = output.take() {
                        slot.shelve(plan);
                    }
                }
                Step::Close => {
                    slot.close();
                    closed = true;
                }
            }
            let held = 1 + usize::from(output.is_some());
            assert_eq!(held + plans_in(&slot), 3, "after {sequence:?}");
        }
    }

    /// A plan holding a pose in both slots (a frontal pose at 40 cm).
    fn posed() -> CoverPlan {
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let pose = FacePose::new(identity, [0.0, 0.0, -40.0], 1.0).unwrap();
        let mut plan = CoverPlan::new();
        set_mask_pose(&mut plan, Slot::First, pose);
        set_mask_pose(&mut plan, Slot::Second, pose);
        assert!(holds_a_pose(&plan), "premise: the plan holds poses");
        plan
    }

    fn holds_a_pose(plan: &CoverPlan) -> bool {
        mask_poses(plan).iter().any(Option::is_some)
    }

    fn pair(plan: CoverPlan) -> Pair {
        Pair {
            frame: Err(StageError::capture(CaptureErrorKind::Timeout)),
            plan,
            captured: CaptureTime::from_duration(Duration::ZERO),
            settings: crate::settings::UserSettings::default().pipeline(false),
            epoch: 0,
            masks_unavailable: false,
        }
    }

    /// Read on the shelf itself, not through `put` (which clears a spare
    /// again), so this fails without `shelve`'s own clear.
    #[test]
    fn a_shelved_plan_holds_no_pose() {
        let slot = HandOff::new([CoverPlan::new(), CoverPlan::new()]);
        slot.shelve(posed());
        let state = lock(&slot.state);
        assert_eq!(state.shelf.iter().flatten().count(), 3, "premise: shelved");
        assert!(!state.shelf.iter().flatten().any(holds_a_pose));
    }

    #[test]
    fn displaced_plan_returns_to_inference_without_pose() {
        let slot = HandOff::new([CoverPlan::new(), CoverPlan::new()]);
        assert!(!slot.put(pair(posed())).displaced, "premise: a spare");
        let returned = slot.put(pair(CoverPlan::new()));
        assert!(returned.displaced, "premise: the posed pair was displaced");
        assert!(!holds_a_pose(&returned.plan));
    }

    #[test]
    fn a_plan_handed_back_for_want_of_a_spare_holds_no_pose() {
        let slot = HandOff::new([CoverPlan::new(), CoverPlan::new()]);
        let stop = AtomicBool::new(false);
        // Two pairs taken and held, nothing shelved: the shelf is empty.
        let mut held = Vec::new();
        for _ in 0..2 {
            slot.put(pair(CoverPlan::new()));
            held.push(slot.take(Duration::ZERO, &stop).unwrap());
        }
        assert_eq!(lock(&slot.state).shelf.iter().flatten().count(), 0);
        let returned = slot.put(pair(posed()));
        assert!(returned.displaced, "premise: no spare, handed back");
        assert!(lock(&slot.state).pair.is_none(), "premise: not put");
        assert!(!holds_a_pose(&returned.plan));
    }

    #[test]
    fn a_closed_slot_gives_up_its_pair_and_holds_no_later_one() {
        let slot = HandOff::new([CoverPlan::new(), CoverPlan::new()]);
        let stop = AtomicBool::new(false);
        assert!(!slot.put(pair(posed())).displaced, "premise: a spare");
        slot.close();
        {
            let state = lock(&slot.state);
            assert!(state.pair.is_none());
            // Two spares at `new`, one handed out by the put, one returned
            // by the close.
            assert_eq!(state.shelf.iter().flatten().count(), 2);
            assert!(!state.shelf.iter().flatten().any(holds_a_pose));
        }
        assert!(slot.take(Duration::ZERO, &stop).is_none());
        let returned = slot.put(pair(posed()));
        assert!(!returned.displaced);
        assert!(!holds_a_pose(&returned.plan));
        assert!(slot.take(Duration::ZERO, &stop).is_none());
        // A closed put that took a spare and dropped the pair's plan would
        // leave one.
        assert_eq!(lock(&slot.state).shelf.iter().flatten().count(), 2);
    }

    /// A put refused because the loop was asked to stop is not a lost plan.
    #[test]
    fn a_closed_slot_logs_no_shortage() {
        let slot = HandOff::new([CoverPlan::new(), CoverPlan::new()]);
        let stop = AtomicBool::new(false);
        // Two pairs taken and held, nothing shelved: the shelf is empty.
        let mut held = Vec::new();
        for _ in 0..2 {
            slot.put(pair(CoverPlan::new()));
            held.push(slot.take(Duration::ZERO, &stop).unwrap());
        }
        assert_eq!(lock(&slot.state).shelf.iter().flatten().count(), 0);
        slot.close();
        let text = crate::test_log::captured(|| {
            let returned = slot.put(pair(posed()));
            assert!(!returned.displaced);
            assert!(!holds_a_pose(&returned.plan));
        });
        assert!(!text.contains("no spare cover plan"), "{text}");
    }

    #[test]
    fn a_lost_cover_plan_is_logged_once_for_the_slots_life() {
        const MESSAGE: &str = "no spare cover plan";
        let slot = HandOff::new([CoverPlan::new(), CoverPlan::new()]);
        let stop = AtomicBool::new(false);
        // Two pairs taken and held, nothing shelved: the shelf is empty.
        let mut held = Vec::new();
        for _ in 0..2 {
            slot.put(pair(CoverPlan::new()));
            held.push(slot.take(Duration::ZERO, &stop).unwrap());
        }
        let text = crate::test_log::captured(|| {
            for _ in 0..3 {
                assert!(slot.put(pair(CoverPlan::new())).displaced, "premise");
            }
        });
        assert_eq!(text.matches(MESSAGE).count(), 1, "{text}");
        let text = crate::test_log::captured(|| {
            slot.shelve(held.pop().unwrap().plan);
            assert!(
                !slot.put(pair(CoverPlan::new())).displaced,
                "premise: a spare"
            );
            held.push(slot.take(Duration::ZERO, &stop).unwrap());
            assert!(slot.put(pair(CoverPlan::new())).displaced, "premise: none");
        });
        assert_eq!(text.matches(MESSAGE).count(), 0, "{text}");
    }
}
