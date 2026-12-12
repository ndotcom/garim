// SPDX-License-Identifier: GPL-3.0-or-later
//! The update's scheduler: when a check is due, and when five idle minutes
//! have passed. Time is the gaps each test hands in; nothing reads a clock.

use std::time::Duration;

use proptest::prelude::*;

use crate::updater::schedule::{
    CheckSchedule, DAY, FIRST_CHECK, Gaps, IDLE_FOR, IdleMinutes, STRETCH_BOUND, WAKE_BOUND,
};

const NS: Duration = Duration::from_nanos(1);
const HALF_SECOND: Duration = Duration::from_millis(500);
const HOUR: Duration = Duration::from_secs(60 * 60);

/// A pass whose two clocks agree.
fn pass(gap: Duration) -> Gaps {
    Gaps {
        monotonic: gap,
        wall: gap,
    }
}

/// A schedule whose first check is due and was taken with `fraction`, at
/// counted time `FIRST_CHECK`.
fn first_taken(fraction: f64) -> CheckSchedule {
    let mut schedule = CheckSchedule::new();
    schedule.tick(pass(FIRST_CHECK));
    assert!(schedule.due());
    schedule.taken(fraction);
    assert!(!schedule.due());
    schedule
}

/// Asserts that, from counted time `now`, the schedule becomes due exactly
/// at `due_at`: not one nanosecond before, and at it.
fn assert_due_exactly_at(schedule: &mut CheckSchedule, now: Duration, due_at: Duration) {
    schedule.tick(pass(due_at - now - NS));
    assert!(!schedule.due(), "due before {due_at:?}");
    schedule.tick(pass(NS));
    assert!(schedule.due(), "not due at {due_at:?}");
}

/// Window `n`'s start in counted time: `FIRST_CHECK + (n - 1) * DAY`.
fn window_start(n: u32) -> Duration {
    FIRST_CHECK + DAY * (n - 1)
}

#[test]
fn the_first_check_is_due_at_thirty_seconds() {
    let mut schedule = CheckSchedule::new();
    schedule.tick(pass(Duration::from_secs(30)));
    assert!(schedule.due());
}

#[test]
fn nothing_is_due_before() {
    let mut schedule = CheckSchedule::new();
    assert!(!schedule.due());
    schedule.tick(pass(Duration::from_secs(30) - NS));
    assert!(!schedule.due());
}

#[test]
fn a_due_check_stays_due_until_taken() {
    let mut schedule = CheckSchedule::new();
    schedule.tick(pass(FIRST_CHECK));
    for _ in 0..10 {
        schedule.tick(pass(HALF_SECOND));
        assert!(schedule.due());
    }
    schedule.taken(0.5);
    assert!(!schedule.due());
}

#[test]
fn taken_when_not_due_changes_nothing() {
    let mut early = CheckSchedule::new();
    early.tick(pass(Duration::from_secs(10)));
    early.taken(0.5);
    assert_due_exactly_at(&mut early, Duration::from_secs(10), FIRST_CHECK);

    // Taken at 0.5: due at the next window's middle. A second `taken(0.0)`
    // while nothing is due would move it to that window's start.
    let mut again = first_taken(0.5);
    again.taken(0.0);
    assert_due_exactly_at(&mut again, FIRST_CHECK, window_start(2) + DAY / 2);
}

#[test]
fn day_one_has_no_second_check() {
    let mut schedule = first_taken(0.0);
    let mut now = FIRST_CHECK;
    while now + HOUR < window_start(2) {
        schedule.tick(pass(HOUR));
        now += HOUR;
        assert!(!schedule.due(), "due at {now:?}");
    }
    assert_due_exactly_at(&mut schedule, now, window_start(2));
}

#[test]
fn the_next_check_is_at_the_fraction_of_the_next_window() {
    let mut at_start = first_taken(0.0);
    assert_due_exactly_at(&mut at_start, FIRST_CHECK, window_start(2));

    let mut at_middle = first_taken(0.5);
    assert_due_exactly_at(&mut at_middle, FIRST_CHECK, window_start(2) + DAY / 2);
}

#[test]
fn a_check_taken_exactly_at_a_window_start_goes_to_the_next() {
    let mut schedule = first_taken(0.0);
    schedule.tick(pass(DAY));
    assert!(schedule.due());
    // Counted time is exactly window 2's start, which belongs to window 2.
    schedule.taken(0.0);
    assert_due_exactly_at(&mut schedule, window_start(2), window_start(3));
}

#[test]
fn the_longest_awake_gap_is_just_under_two_days() {
    let just_under_one = f64::from_bits(1.0f64.to_bits() - 1);
    let mut schedule = first_taken(0.0);
    let mut now = FIRST_CHECK;
    let mut seen: Vec<Duration> = Vec::new();
    while seen.len() < 2 {
        schedule.tick(pass(HALF_SECOND));
        now += HALF_SECOND;
        if schedule.due() {
            seen.push(now);
            schedule.taken(just_under_one);
        }
    }
    // The second check is seen at window 2's start; the third is due one
    // nanosecond before window 4's start and seen at the pass that reaches
    // it, which with passes of 500 ms is window 4's start: exactly two days.
    assert_eq!(seen[0], window_start(2));
    let gap = seen[1] - seen[0];
    assert!(gap >= 2 * DAY - Duration::from_secs(1), "gap {gap:?}");
    assert!(gap < 2 * DAY + HALF_SECOND, "gap {gap:?}");
    assert_eq!(gap, 2 * DAY);
}

#[test]
fn a_fraction_just_under_one_stays_inside_its_window() {
    let just_under_one = f64::from_bits(1.0f64.to_bits() - 1);
    let mut schedule = first_taken(just_under_one);
    schedule.tick(pass(DAY + DAY / 2));
    assert!(!schedule.due());
    schedule.tick(pass(window_start(3) - NS - FIRST_CHECK - DAY - DAY / 2));
    assert!(schedule.due(), "the due moment lies past its window");
}

#[test]
fn a_fraction_outside_the_range_is_clamped() {
    for low in [-1.0, f64::NAN, f64::NEG_INFINITY] {
        let mut schedule = first_taken(low);
        assert_due_exactly_at(&mut schedule, FIRST_CHECK, window_start(2));
    }
    for high in [1.0, 7.0, f64::INFINITY] {
        let mut schedule = first_taken(high);
        assert_due_exactly_at(&mut schedule, FIRST_CHECK, window_start(3) - NS);
    }
}

#[test]
fn a_sleep_of_three_days_fires_once() {
    let mut schedule = CheckSchedule::new();
    schedule.tick(Gaps {
        monotonic: Duration::ZERO,
        wall: 72 * HOUR,
    });
    assert!(schedule.due());
    schedule.taken(0.0);
    // Counted time 72 h lies in window 3; the next check opens window 4.
    let mut now = 72 * HOUR;
    while now + HALF_SECOND < window_start(4) {
        schedule.tick(pass(HALF_SECOND));
        now += HALF_SECOND;
        assert!(!schedule.due(), "due at {now:?}");
    }
    schedule.tick(pass(HALF_SECOND));
    assert!(schedule.due());
}

#[test]
fn a_check_taken_late_schedules_from_the_present() {
    let mut schedule = CheckSchedule::new();
    schedule.tick(pass(FIRST_CHECK));
    for _ in 0..40 {
        schedule.tick(pass(HOUR));
        assert!(schedule.due());
    }
    schedule.taken(0.25);
    let now = FIRST_CHECK + 40 * HOUR;
    assert_due_exactly_at(&mut schedule, now, FIRST_CHECK + 48 * HOUR + 6 * HOUR);
}

#[test]
fn a_wall_clock_set_back_does_not_stall() {
    let mut schedule = CheckSchedule::new();
    let set_back = Gaps {
        monotonic: HALF_SECOND,
        wall: Duration::ZERO,
    };
    for _ in 0..59 {
        schedule.tick(set_back);
        assert!(!schedule.due());
    }
    schedule.tick(set_back);
    assert!(schedule.due());
}

#[test]
fn a_wall_clock_set_forward_fires_once() {
    let mut schedule = first_taken(0.5);
    schedule.tick(Gaps {
        monotonic: HALF_SECOND,
        wall: 10 * DAY,
    });
    assert!(schedule.due());
    schedule.taken(0.5);
    for _ in 0..10_000 {
        schedule.tick(pass(HALF_SECOND));
        assert!(!schedule.due());
    }
}

#[test]
fn two_checks_in_different_windows_may_be_seconds_apart() {
    let mut schedule = CheckSchedule::new();
    let long_first_pass = window_start(2) - Duration::from_secs(5);
    schedule.tick(pass(long_first_pass));
    assert!(schedule.due());
    schedule.taken(0.0);
    assert_due_exactly_at(&mut schedule, long_first_pass, window_start(2));
}

#[test]
fn huge_gaps_do_not_panic() {
    let mut schedule = CheckSchedule::new();
    for _ in 0..10 {
        schedule.tick(pass(Duration::MAX / 2));
        if schedule.due() {
            schedule.taken(0.5);
        }
    }
    schedule.taken(0.5);
    schedule.tick(pass(Duration::MAX / 2));
    assert!(!schedule.due(), "a saturated count keeps checking");
}

/// The window of counted time `t`, by the test's own reading: 0 before the
/// first check, then 1, 2, ... for each day after it.
fn window_of(t: Duration) -> u128 {
    match t.checked_sub(FIRST_CHECK) {
        None => 0,
        Some(since) => since.as_nanos() / DAY.as_nanos() + 1,
    }
}

const DAY_NANOS: u64 = 24 * 60 * 60 * 1_000_000_000;

/// A pass length: mostly short, sometimes days long.
fn any_gap() -> impl Strategy<Value = u64> {
    prop_oneof![0..2_000_000_000u64, 0..4 * DAY_NANOS]
}

proptest! {
    #[test]
    fn no_window_has_two_checks(
        gaps in prop::collection::vec((any_gap(), any_gap()), 1..200),
        delays in prop::collection::vec(0..4u8, 200),
        fractions in prop::collection::vec(0.0..1.0f64, 200),
    ) {
        let mut schedule = CheckSchedule::new();
        let mut counted = Duration::ZERO;
        let mut seen_windows: Vec<u128> = Vec::new();
        let mut wait: Option<u8> = None;
        for (monotonic, wall) in gaps {
            let (monotonic, wall) = (Duration::from_nanos(monotonic), Duration::from_nanos(wall));
            counted += monotonic.max(wall);
            schedule.tick(Gaps { monotonic, wall });
            if schedule.due() && wait.is_none() {
                let window = window_of(counted);
                prop_assert!(seen_windows.last().is_none_or(|last| *last < window));
                seen_windows.push(window);
                wait = Some(delays[seen_windows.len() % delays.len()]);
            }
            match wait {
                Some(0) => {
                    schedule.taken(fractions[seen_windows.len() % fractions.len()]);
                    wait = None;
                }
                Some(left) => wait = Some(left - 1),
                None => {}
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(8))]

    #[test]
    fn while_awake_seen_checks_are_under_two_days_and_a_pass_apart(
        lengths in prop::collection::vec(500_000_000..=1_000_000_000u64, 1..50),
        fractions in prop::collection::vec(0.0..1.0f64, 2),
    ) {
        let longest = Duration::from_nanos(lengths.iter().copied().max().unwrap_or(0));
        let mut schedule = CheckSchedule::new();
        let mut counted = Duration::ZERO;
        let mut seen: Vec<Duration> = Vec::new();
        for length in lengths.iter().cycle() {
            counted += Duration::from_nanos(*length);
            // The third check falls in window 3 at the latest, which ends
            // before four days: a schedule that stops becoming due fails here.
            prop_assert!(counted < 4 * DAY, "no third check by {:?}", counted);
            schedule.tick(pass(Duration::from_nanos(*length)));
            if schedule.due() {
                if let Some(last) = seen.last() {
                    prop_assert!(counted - *last < 2 * DAY + longest);
                }
                seen.push(counted);
                if seen.len() == fractions.len() + 1 {
                    break;
                }
                schedule.taken(fractions[seen.len() - 1]);
            }
        }
    }
}

#[test]
fn five_minutes_of_holding_passes_reach_it() {
    let mut idle = IdleMinutes::new();
    for _ in 0..599 {
        assert!(!idle.tick(pass(HALF_SECOND), true));
    }
    assert!(idle.tick(pass(HALF_SECOND), true));
}

/// `count` holding passes of 500 ms, none of which may reach five minutes.
fn hold_short_of_it(idle: &mut IdleMinutes, count: usize) {
    for _ in 0..count {
        assert!(!idle.tick(pass(HALF_SECOND), true));
    }
}

#[test]
fn a_pass_that_does_not_hold_restarts() {
    let mut idle = IdleMinutes::new();
    hold_short_of_it(&mut idle, 599);
    assert!(!idle.tick(pass(HALF_SECOND), false));
    hold_short_of_it(&mut idle, 599);
    assert!(idle.tick(pass(HALF_SECOND), true));
}

#[test]
fn a_wake_restarts() {
    let mut idle = IdleMinutes::new();
    hold_short_of_it(&mut idle, 599);
    let wake = Gaps {
        monotonic: HALF_SECOND,
        wall: HALF_SECOND + Duration::from_millis(1500),
    };
    assert!(!idle.tick(wake, true));
    hold_short_of_it(&mut idle, 599);
    assert!(idle.tick(pass(HALF_SECOND), true));
}

#[test]
fn a_wake_shorter_than_the_bound_does_not_restart() {
    let mut idle = IdleMinutes::new();
    hold_short_of_it(&mut idle, 598);
    let short_wake = Gaps {
        monotonic: HALF_SECOND,
        wall: HALF_SECOND + Duration::from_millis(900),
    };
    assert!(!idle.tick(short_wake, true));
    assert!(idle.tick(pass(HALF_SECOND), true));
}

#[test]
fn a_wall_clock_set_back_adds_the_monotonic_gap() {
    let mut idle = IdleMinutes::new();
    let set_back = Gaps {
        monotonic: HALF_SECOND,
        wall: Duration::ZERO,
    };
    for _ in 0..599 {
        assert!(!idle.tick(set_back, true));
    }
    assert!(idle.tick(set_back, true));
}

#[test]
fn idle_huge_gaps_do_not_panic() {
    let huge = [
        Duration::MAX,
        Duration::MAX / 2,
        HALF_SECOND,
        Duration::ZERO,
    ];
    for monotonic in huge {
        for wall in huge {
            let mut idle = IdleMinutes::new();
            idle.tick(Gaps { monotonic, wall }, true);
            if monotonic > HALF_SECOND || wall > HALF_SECOND {
                assert!(!idle.tick(pass(HALF_SECOND), true));
            }
        }
    }
}

#[test]
fn a_stretched_pass_restarts() {
    let mut idle = IdleMinutes::new();
    hold_short_of_it(&mut idle, 599);
    assert!(!idle.tick(pass(Duration::from_secs(6)), true));
    hold_short_of_it(&mut idle, 599);
    assert!(idle.tick(pass(HALF_SECOND), true));
}

#[test]
fn a_pass_of_exactly_each_bound_does_not_restart() {
    let mut idle = IdleMinutes::new();
    for _ in 0..59 {
        assert!(!idle.tick(pass(STRETCH_BOUND), true));
    }
    let at_both_bounds = Gaps {
        monotonic: STRETCH_BOUND,
        wall: STRETCH_BOUND + WAKE_BOUND,
    };
    assert!(idle.tick(at_both_bounds, true));
}

#[test]
fn once_reached_it_stays_until_a_restart() {
    let mut idle = IdleMinutes::new();
    hold_short_of_it(&mut idle, 599);
    for _ in 0..10 {
        assert!(idle.tick(pass(HALF_SECOND), true));
    }
    assert!(!idle.tick(pass(HALF_SECOND), false));
}

#[test]
fn a_wall_jump_adds_nothing() {
    let mut idle = IdleMinutes::new();
    let wall_ahead = Gaps {
        monotonic: HALF_SECOND,
        wall: HALF_SECOND + Duration::from_millis(900),
    };
    for _ in 0..598 {
        assert!(!idle.tick(wall_ahead, true));
    }
    assert!(!idle.tick(pass(HALF_SECOND), true));
    assert!(idle.tick(pass(HALF_SECOND), true));
}

/// Feeds `passes` (monotonic and wall gaps in nanoseconds, and `holds`) to
/// a new count, checks each answer against the test's own sum of vouched
/// time, and returns the answers.
fn idle_against_own_sum(passes: &[(u64, u64, bool)]) -> Result<Vec<bool>, TestCaseError> {
    let mut idle = IdleMinutes::new();
    let mut vouched = Duration::ZERO;
    let mut answers = Vec::with_capacity(passes.len());
    for &(monotonic, wall, holds) in passes {
        let (monotonic, wall) = (Duration::from_nanos(monotonic), Duration::from_nanos(wall));
        let woke = wall > monotonic && wall - monotonic > Duration::from_secs(1);
        if !holds || monotonic > Duration::from_secs(5) || woke {
            vouched = Duration::ZERO;
        } else {
            vouched += monotonic;
        }
        let reached = idle.tick(Gaps { monotonic, wall }, holds);
        prop_assert_eq!(reached, vouched >= Duration::from_secs(300));
        answers.push(reached);
    }
    Ok(answers)
}

/// A pass: mostly an ordinary hidden one (400 to 600 ms, clocks agreeing,
/// holding), rarely anything (a long or mismatched pass, or one that does
/// not hold), so that runs of five minutes really happen.
fn any_idle_pass() -> impl Strategy<Value = (u64, u64, bool)> {
    prop_oneof![
        999 => (400_000_000..=600_000_000u64).prop_map(|gap| (gap, gap, true)),
        1 => (0..7_000_000_000u64, 0..9_000_000_000u64, any::<bool>()),
    ]
}

proptest! {
    #[test]
    fn idle_is_never_reached_before_five_vouched_minutes(
        passes in prop::collection::vec(any_idle_pass(), 1..1500),
    ) {
        idle_against_own_sum(&passes)?;
    }
}

#[test]
fn the_idle_property_sees_both_outcomes() {
    let ordinary = (500_000_000, 500_000_000, true);
    let disruption = (500_000_000, 500_000_000, false);
    let mut passes = vec![ordinary; 300];
    passes.push(disruption);
    passes.extend([ordinary; 700]);
    let answers = idle_against_own_sum(&passes).unwrap();
    // 300 passes reach 150 s; the disruption restarts; the 600th pass after
    // it reaches 300 s.
    assert!(answers[..900].iter().all(|reached| !reached));
    assert!(answers[900..].iter().all(|reached| *reached));
}

#[test]
fn the_constants_are_the_products_values() {
    assert_eq!(IDLE_FOR, Duration::from_secs(300));
    assert_eq!(STRETCH_BOUND, Duration::from_secs(5));
    assert_eq!(WAKE_BOUND, Duration::from_secs(1));
    assert_eq!(FIRST_CHECK, Duration::from_secs(30));
    assert_eq!(DAY, Duration::from_secs(86_400));
}
