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

/// The sleep rule over a run of sink requests: each completed request is
/// compared with the one before. The baseline is taken once, when the sink
/// is created, and is never reset when a session begins: a session that
/// begins after wake may otherwise take a frame queued before sleep as
/// fresh. After a sleep since the last completed request, the first
/// delivered sample is dropped, and any further one before the next empty
/// answer.
public struct SleepWatch {
    private var last: UInt64

    public init(offset: UInt64) {
        last = offset
    }

    /// True when the Mac slept since the previous call; `offset` becomes
    /// the baseline for the next one.
    public mutating func slept(at offset: UInt64, frameInterval: UInt64) -> Bool {
        defer { last = offset }
        return SleepCheck.slept(from: last, to: offset, frameInterval: frameInterval)
    }
}

/// The sink's sleep rule over completed requests. Once sleep is seen, every
/// delivered sample is dropped until a LATER request completes empty: only
/// an empty answer handled with no sleep since the request before it shows
/// that the queue has given up everything that may have waited across
/// sleep. The answer that carries the sleep never ends the drain: an empty
/// answer may have been made before the sleep and handled after the wake.
public struct AfterSleepGate {
    private var watch: SleepWatch
    private var draining = false

    public init(offset: UInt64) {
        watch = SleepWatch(offset: offset)
    }

    /// Call for every completed request of the current session; true only
    /// for a delivered sample that must be dropped (always false for an
    /// empty answer, `delivered` false).
    public mutating func drops(at offset: UInt64, frameInterval: UInt64, delivered: Bool) -> Bool {
        if watch.slept(at: offset, frameInterval: frameInterval) {
            draining = true
        } else if !delivered {
            draining = false
        }
        return delivered && draining
    }
}
