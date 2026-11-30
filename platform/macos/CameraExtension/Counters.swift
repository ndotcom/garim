// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMedia
import Foundation

/// The extension's measurement counters, behind the `gsta` property. A
/// value, so that a copy can be handed to the property getter. Counts,
/// timings and feeder identities only, never frame content.
public struct Counters {
    public static let feederLimit = 4

    public var received = 0
    public var dropped = 0
    /// Frames the sink took after the Mac slept: they sat in the queue
    /// across sleep and would look fresh.
    public var droppedAfterSleep = 0
    /// Samples that reached the handler of a session that had already
    /// ended (a stop, a takeover or a disconnect while a request was out).
    public var droppedEndedSession = 0
    /// Samples whose presentation time showed they had been queued longer
    /// than `FramePolicy.timeout` when the sink took them.
    public var droppedQueuedTooLong = 0
    public var fedTicks = 0
    public var resends = 0
    public var changedWhileHeld = 0
    public var placeholderTicks = 0
    public var spareTicks = 0
    public var skippedTicks = 0
    public var delay = DelayStats()
    /// The last `feederLimit` sink clients authorised, oldest first.
    public private(set) var feeders: [(signingID: String?, pid: Int32)] = []

    public init() {}

    public mutating func addFeeder(signingID: String?, pid: Int32) {
        feeders.append((signingID, pid))
        if feeders.count > Self.feederLimit { feeders.removeFirst() }
    }

    /// The `gsta` value: one JSON object with sorted keys. A missing
    /// signing ID is `null`; `delayNs` is `{"count": 0}` before any delay.
    public func json() -> String {
        var delayNs: [String: Any] = ["count": 0]
        if let summary = delay.summary {
            delayNs = [
                "count": summary.count, "min": summary.min, "median": summary.median,
                "max": summary.max,
            ]
        }
        let counts: [String: Int] = [
            "received": received, "dropped": dropped, "droppedAfterSleep": droppedAfterSleep,
            "droppedEndedSession": droppedEndedSession,
            "droppedQueuedTooLong": droppedQueuedTooLong,
            "fedTicks": fedTicks, "resends": resends, "changedWhileHeld": changedWhileHeld,
            "placeholderTicks": placeholderTicks, "spareTicks": spareTicks,
            "skippedTicks": skippedTicks, "badTimestamps": delay.badTimestamps,
        ]
        var object: [String: Any] = counts
        object["delayNs"] = delayNs
        object["feeders"] = feeders.map { feeder -> [String: Any] in
            ["signingID": feeder.signingID ?? NSNull(), "pid": Int(feeder.pid)]
        }
        guard let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
        else { return "{}" }
        return String(decoding: data, as: UTF8.self)
    }
}

public enum HostTime {
    /// A time in nanoseconds; nil when it is invalid, not a finite number,
    /// or negative.
    public static func nanoseconds(_ time: CMTime) -> UInt64? {
        guard time.isNumeric else { return nil }
        let converted = time.convertScale(1_000_000_000, method: .default)
        guard converted.isNumeric else { return nil }
        return UInt64(exactly: converted.value)
    }
}
