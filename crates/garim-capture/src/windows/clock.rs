// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture clock on Windows: the performance counter, which ADR-0017
//! names. Whether it advances across sleep is measured on a real machine
//! in part 2 of A6 task 3, not assumed here.

use std::sync::OnceLock;
use std::time::Duration;

use ::windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use garim_core::CaptureTime;

/// Now, on the clock every frame's capture time is read from (ADR-0017):
/// `QueryPerformanceCounter` in nanoseconds. The same reading the backend
/// stamps frames with, so "now minus a frame's capture time" is that
/// frame's age. Never allocates, callable from any
/// thread. Microsoft Learn says of both
/// calls: "On systems that run Windows XP or later, the function will
/// always succeed when given valid parameters and will thus never return
/// zero", and the parameters here are valid locals; so a failure is not
/// handled beyond not panicking: the time would read zero.
pub fn capture_now() -> CaptureTime {
    // The frequency is fixed at boot (Microsoft Learn), so it is read once.
    static FREQUENCY: OnceLock<i64> = OnceLock::new();
    let frequency = *FREQUENCY.get_or_init(|| {
        let mut frequency = 0;
        // SAFETY: a valid, writable local.
        unsafe { QueryPerformanceFrequency(&mut frequency) }.map_or(0, |()| frequency)
    });
    let mut counter = 0;
    // SAFETY: a valid, writable local.
    let read = unsafe { QueryPerformanceCounter(&mut counter) };
    let counter = read.map_or(0, |()| counter);
    CaptureTime::from_duration(Duration::from_nanos(nanos(counter, frequency)))
}

/// `counter` ticks of a counter running at `frequency` ticks a second, in
/// nanoseconds, in 128-bit arithmetic: 0 for a negative counter or a
/// frequency that is not positive, `u64::MAX` past it.
pub(crate) fn nanos(counter: i64, frequency: i64) -> u64 {
    let (Ok(counter), Ok(frequency)) = (u128::try_from(counter), u128::try_from(frequency)) else {
        return 0;
    };
    if frequency == 0 {
        return 0;
    }
    u64::try_from(counter * 1_000_000_000 / frequency).unwrap_or(u64::MAX)
}
