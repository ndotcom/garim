// SPDX-License-Identifier: GPL-3.0-or-later

/// Sleep shows as the gap between `CLOCK_MONOTONIC_RAW`, which counts while
/// the Mac sleeps, and `CLOCK_UPTIME_RAW`, which does not. Kept pure so it
/// can be tested.
public enum SleepCheck {
    /// The gap in nanoseconds; zero when the readings came in an order that
    /// would make it negative.
    public static func offset(monotonic: UInt64, uptime: UInt64) -> UInt64 {
        monotonic >= uptime ? monotonic - uptime : 0
    }

    /// True when the gap grew by more than `frameInterval` from `from` to
    /// `to`: the Mac slept in between. Smaller changes are the two clocks
    /// being read a moment apart.
    public static func slept(from: UInt64, to: UInt64, frameInterval: UInt64) -> Bool {
        to > from && to - from > frameInterval
    }
}
