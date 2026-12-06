// SPDX-License-Identifier: GPL-3.0-or-later
//! Delays slept on purpose in the wrappers, so a run can show what the
//! product sends when inference or the cover is slow. A stage's delay is
//! `base + 0..=jitter`; the jitter of one call is drawn from a keyed
//! generator, so frame N's k-th call of a stage gets the same jitter under
//! one seed whichever frames reached the stage and however often a wrapper
//! was rebuilt. Pure except [`sleep_and_time`], the real pause; the tests
//! give a pause that records and sleeps nothing.
//!
//! The wrappers sleep before the real call, as Envoy's fault filter holds
//! a request and forwards it after its timer (`fault_filter.cc`) and
//! `fail-rs`'s `sleep` runs at a fail point above the work. The jitter is
//! an extra `0..=jitter`, not Toxiproxy's `latency +/- jitter`
//! (`toxics/latency.go`); the header says `+ 0..<j> ms` and the totals
//! print the realised min, mean and max so the two are not confused.
//!
//! The generator is SplitMix64's finaliser (Steele, Lea and Flood; the
//! public-domain reference is prng.di.unimi.it/splitmix64.c, which "can be
//! seeded with any value", 0 included). The draw for a key is that
//! generator's output number `key` (0-based) for the seed, so a sequence
//! can be reproduced outside this tool; `rand_xoshiro`'s `reference` test
//! gives the outputs the tests compare with. The range is mapped by a
//! widening multiply without rejection: with the jitter capped at 10 s
//! (10^7 microseconds) the bias is below 2^-40, as Linux's fault injection
//! (`lib/fault-inject.c`) maps its draws by a plain modulo without
//! rejecting either.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// The Weyl increment of SplitMix64 (the golden ratio in 64 bits).
pub(crate) const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

/// The largest jitter asked, so the range's bias stays below 2^-40.
pub(crate) const MOST_JITTER: Duration = Duration::from_secs(10);

/// SplitMix64's finaliser, as prng.di.unimi.it/splitmix64.c writes it.
pub(crate) fn mix(z: u64) -> u64 {
    let z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The stage a delay is slept in front of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Detect,
    Landmarks,
    Cover,
}

/// Set in a key whose frame index did not read; frame 0xFFFF is a frame.
const UNREADABLE: u64 = 1 << 26;

/// The key of one call: the stage (bits 0 and 1), the clip frame (bits 2
/// to 17), the run of that frame (bits 18 to 25), and [`UNREADABLE`] for a
/// frame whose index did not read.
pub(crate) fn key(stage: Stage, frame: Option<u16>, run: u8) -> u64 {
    let stage = match stage {
        Stage::Detect => 0,
        Stage::Landmarks => 1,
        Stage::Cover => 2,
    };
    let frame = frame.map_or(UNREADABLE, |frame| u64::from(frame) << 2);
    stage | frame | (u64::from(run) << 18)
}

/// The draw of `key` under `seed`: the reference generator's output number
/// `key` (0-based) for that seed.
pub(crate) fn draw(seed: u64, key: u64) -> u64 {
    mix(seed.wrapping_add(GOLDEN.wrapping_mul(key.wrapping_add(1))))
}

/// A uniform extra delay in [0, jitter], in whole microseconds.
pub(crate) fn jitter_of(draw: u64, jitter: Duration) -> Duration {
    let span = u128::from(u64::try_from(jitter.as_micros()).unwrap_or(u64::MAX)) + 1;
    let micros = (u128::from(draw) * span) >> 64;
    Duration::from_micros(u64::try_from(micros).unwrap_or(u64::MAX))
}

/// One stage's delay: `base` on every call plus `0..=jitter`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Delay {
    pub(crate) base: Duration,
    pub(crate) jitter: Duration,
}

impl Delay {
    pub(crate) fn is_zero(self) -> bool {
        self.base.is_zero() && self.jitter.is_zero()
    }

    /// The longest one call can sleep.
    pub(crate) fn most(self) -> Duration {
        self.base + self.jitter
    }
}

/// The delays asked of the three stages, and the seed of their jitter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Delays {
    pub(crate) detect: Delay,
    pub(crate) landmarks: Delay,
    pub(crate) cover: Delay,
    pub(crate) seed: u64,
}

/// What one call of `delay` sleeps: the base plus its keyed jitter.
pub(crate) fn asked(delay: Delay, seed: u64, key: u64) -> Duration {
    if delay.jitter.is_zero() {
        return delay.base;
    }
    delay.base + jitter_of(draw(seed, key), delay.jitter)
}

/// Sleeps `asked` and returns what was really slept, which can be longer.
/// Only the run calls it; no test does.
pub(crate) fn sleep_and_time(asked: Duration) -> Duration {
    let began = Instant::now();
    thread::sleep(asked);
    began.elapsed()
}

/// Sleeps the duration given and returns what it slept: [`sleep_and_time`]
/// in a run, a recording function in the tests.
pub(crate) type Pause = Arc<dyn Fn(Duration) -> Duration + Send + Sync>;

/// What a stage slept, in atomics shared with the report (nanoseconds).
#[derive(Debug)]
pub(crate) struct Slept {
    calls: AtomicU64,
    sum: AtomicU64,
    /// `u64::MAX` until a call is recorded.
    min: AtomicU64,
    max: AtomicU64,
}

impl Default for Slept {
    fn default() -> Slept {
        Slept {
            calls: AtomicU64::new(0),
            sum: AtomicU64::new(0),
            min: AtomicU64::new(u64::MAX),
            max: AtomicU64::new(0),
        }
    }
}

impl Slept {
    pub(crate) fn record(&self, slept: Duration) {
        let nanos = u64::try_from(slept.as_nanos()).unwrap_or(u64::MAX);
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.sum.fetch_add(nanos, Ordering::Relaxed);
        self.min.fetch_min(nanos, Ordering::Relaxed);
        self.max.fetch_max(nanos, Ordering::Relaxed);
    }

    /// A plain copy, for the report; read once after the stop.
    pub(crate) fn snapshot(&self) -> SleptTotals {
        let min = self.min.load(Ordering::Relaxed);
        SleptTotals {
            calls: self.calls.load(Ordering::Relaxed),
            sum: Duration::from_nanos(self.sum.load(Ordering::Relaxed)),
            min: (min != u64::MAX).then(|| Duration::from_nanos(min)),
            max: Duration::from_nanos(self.max.load(Ordering::Relaxed)),
        }
    }
}

/// A stage's slept totals, copied.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SleptTotals {
    pub(crate) calls: u64,
    pub(crate) sum: Duration,
    /// `None` when no call was recorded.
    pub(crate) min: Option<Duration>,
    pub(crate) max: Duration,
}

impl SleptTotals {
    /// The mean of what was slept, `None` when no call was recorded.
    /// Divided in nanoseconds as `u128`, so any call count has a mean.
    pub(crate) fn mean(&self) -> Option<Duration> {
        let calls = u128::from(self.calls);
        let nanos = self.sum.as_nanos().checked_div(calls)?;
        Some(Duration::from_nanos(
            u64::try_from(nanos).unwrap_or(u64::MAX),
        ))
    }
}

/// The three stages' slept totals, copied once after the stop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SleptByStage {
    pub(crate) detect: SleptTotals,
    pub(crate) landmarks: SleptTotals,
    pub(crate) cover: SleptTotals,
}

/// One stage's delay as a wrapper uses it. Cloned into every wrapper a
/// factory builds, so a rebuild after a panic changes nothing.
#[derive(Clone)]
pub(crate) struct Delayer {
    delay: Delay,
    seed: u64,
    stage: Stage,
    pause: Pause,
    slept: Arc<Slept>,
}

impl Delayer {
    pub(crate) fn new(
        delay: Delay,
        seed: u64,
        stage: Stage,
        pause: Pause,
        slept: Arc<Slept>,
    ) -> Delayer {
        Delayer {
            delay,
            seed,
            stage,
            pause,
            slept,
        }
    }

    /// Sleeps this stage's delay for `run` of `frame` (`None`: its index
    /// did not read) and records what was slept. A stage with no delay
    /// asked neither pauses nor records: one branch per call. Allocates
    /// nothing and takes no lock.
    pub(crate) fn pause(&self, frame: Option<u16>, run: u8) {
        if self.delay.is_zero() {
            return;
        }
        let asked = asked(self.delay, self.seed, key(self.stage, frame, run));
        self.slept.record((self.pause)(asked));
    }

    /// What this stage has slept so far.
    pub(crate) fn totals(&self) -> SleptTotals {
        self.slept.snapshot()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::*;

    const SEED: u64 = 1_477_776_061_723_855_037;

    /// A pause that sleeps nothing: it records each duration asked and
    /// reports it as slept.
    fn recording() -> (Pause, Arc<Mutex<Vec<Duration>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&log);
        let pause: Pause = Arc::new(move |asked| {
            kept.lock().unwrap().push(asked);
            asked
        });
        (pause, log)
    }

    fn delay(base_ms: u64, jitter_ms: u64) -> Delay {
        Delay {
            base: Duration::from_millis(base_ms),
            jitter: Duration::from_millis(jitter_ms),
        }
    }

    #[test]
    fn the_draws_are_the_reference_generators_outputs() {
        // `rand_xoshiro`'s `reference` test for its SplitMix64, whose values
        // "were produced with the reference implementation"
        // (prng.di.unimi.it/splitmix64.c): output i (0-based) of seed s is
        // mix(s + (i + 1) x GOLDEN), so the draw of key i is output i.
        let expected = [
            1_985_237_415_132_408_290,
            2_979_275_885_539_914_483,
            13_511_426_838_097_143_398,
            8_488_337_342_461_049_707,
        ];
        let drawn: Vec<u64> = (0..4).map(|key| draw(SEED, key)).collect();
        assert_eq!(drawn, expected);
        assert_eq!(mix(SEED.wrapping_add(GOLDEN)), expected[0]);
    }

    #[test]
    fn distinct_keys_give_distinct_draws() {
        let mut keys = Vec::new();
        for stage in [Stage::Detect, Stage::Landmarks, Stage::Cover] {
            for run in [0, 1, 2, 254, u8::MAX] {
                keys.push(key(stage, None, run));
                for frame in (0..300).chain([u16::MAX - 1, u16::MAX]) {
                    keys.push(key(stage, Some(frame), run));
                }
            }
        }
        let mut draws: Vec<u64> = keys.iter().map(|&key| draw(7, key)).collect();
        keys.sort_unstable();
        keys.dedup();
        draws.sort_unstable();
        draws.dedup();
        assert_eq!(keys.len(), 3 * 5 * 303);
        assert_eq!(draws.len(), keys.len());
    }

    #[test]
    fn a_jitter_is_within_its_bound_and_reaches_both_ends() {
        let jitter = Duration::from_micros(3);
        let mut seen = [0_u32; 4];
        for frame in 0..2_000 {
            let extra = jitter_of(draw(11, key(Stage::Detect, Some(frame), 0)), jitter);
            assert!(extra <= jitter, "{extra:?}");
            let micros = usize::try_from(extra.as_micros()).unwrap();
            seen[micros] += 1;
        }
        assert!(seen.iter().all(|&n| n > 0), "{seen:?}");
        assert_eq!(jitter_of(u64::MAX, jitter), jitter);
        assert_eq!(jitter_of(0, jitter), Duration::ZERO);
    }

    #[test]
    fn no_jitter_asked_is_exactly_the_base() {
        for frame in 0..50 {
            let key = key(Stage::Landmarks, Some(frame), 1);
            assert_eq!(asked(delay(40, 0), 3, key), Duration::from_millis(40));
        }
        let jittered = asked(delay(40, 10), 3, key(Stage::Cover, Some(9), 0));
        let extra = jittered - Duration::from_millis(40);
        assert!(extra <= Duration::from_millis(10));
        assert_eq!(extra.subsec_nanos() % 1_000, 0, "whole microseconds");
    }

    #[test]
    fn nothing_is_asked_without_a_delay() {
        let (pause, log) = recording();
        let slept = Arc::new(Slept::default());
        let delayer = Delayer::new(delay(0, 0), 5, Stage::Detect, pause, Arc::clone(&slept));
        for frame in 0..10 {
            delayer.pause(Some(frame), 0);
        }
        delayer.pause(None, 3);
        assert!(log.lock().unwrap().is_empty());
        assert_eq!(slept.snapshot(), SleptTotals::default());
        assert_eq!(asked(delay(0, 0), 5, 77), Duration::ZERO);
    }

    #[test]
    fn a_jitter_only_delay_records_every_call() {
        let (pause, log) = recording();
        let slept = Arc::new(Slept::default());
        let tiny = Delay {
            base: Duration::ZERO,
            jitter: Duration::from_micros(1),
        };
        let delayer = Delayer::new(tiny, 2, Stage::Landmarks, pause, Arc::clone(&slept));
        for frame in 0..40 {
            delayer.pause(Some(frame), 0);
        }
        let asked = log.lock().unwrap().clone();
        assert_eq!(asked.len(), 40);
        // A draw of 0 is a call too.
        assert!(asked.contains(&Duration::ZERO));
        assert_eq!(slept.snapshot().calls, 40);
    }

    #[test]
    fn the_delayer_asks_the_keyed_duration_and_records_what_was_slept() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&log);
        // A pause that overshoots by 1 ms, as a real sleep can.
        let pause: Pause = Arc::new(move |asked| {
            kept.lock().unwrap().push(asked);
            asked + Duration::from_millis(1)
        });
        let slept = Arc::new(Slept::default());
        let wanted = delay(20, 30);
        let delayer = Delayer::new(wanted, 9, Stage::Cover, pause, Arc::clone(&slept));
        delayer.pause(Some(4), 0);
        delayer.pause(None, 2);
        let expected = [
            asked(wanted, 9, key(Stage::Cover, Some(4), 0)),
            asked(wanted, 9, key(Stage::Cover, None, 2)),
        ];
        assert_eq!(*log.lock().unwrap(), expected);
        let totals = slept.snapshot();
        assert_eq!(totals.calls, 2);
        assert_eq!(
            totals.sum,
            expected[0] + expected[1] + Duration::from_millis(2)
        );
    }

    #[test]
    fn slept_totals_count_min_mean_max() {
        let slept = Slept::default();
        assert_eq!(slept.snapshot().mean(), None);
        for ms in [30, 10, 50] {
            slept.record(Duration::from_millis(ms));
        }
        let totals = slept.snapshot();
        assert_eq!(totals.calls, 3);
        assert_eq!(totals.min, Some(Duration::from_millis(10)));
        assert_eq!(totals.max, Duration::from_millis(50));
        assert_eq!(totals.mean(), Some(Duration::from_millis(30)));
    }

    #[test]
    fn a_mean_exists_for_any_call_count() {
        let many = SleptTotals {
            calls: u64::from(u32::MAX) + 1,
            sum: Duration::from_secs(u64::from(u32::MAX) + 1),
            min: Some(Duration::from_secs(1)),
            max: Duration::from_secs(1),
        };
        assert_eq!(many.mean(), Some(Duration::from_secs(1)));
        let none = SleptTotals::default();
        assert_eq!(none.mean(), None);
    }

    #[test]
    fn the_most_a_delay_can_ask_is_its_base_plus_its_jitter() {
        assert_eq!(delay(50, 40).most(), Duration::from_millis(90));
        assert!(delay(0, 0).is_zero());
        assert!(!delay(0, 1).is_zero());
    }
}
