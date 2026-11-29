// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMedia
import CoreVideo
import Foundation
import TestPicture

/// The newest frame the sink accepted. Its pixel buffer belongs to the
/// feeder's IOSurface; the extension holds one reference until a newer
/// frame replaces it.
struct FedFrame {
    let pixelBuffer: CVPixelBuffer
    let format: CMVideoFormatDescription
    /// `CLOCK_MONOTONIC_RAW` nanoseconds when the sink took it.
    let arrival: UInt64
    /// The feeder's presentation time, host-clock nanoseconds; nil when it
    /// was not a non-negative number.
    let enqueued: UInt64?
    /// Sent at least once on the source stream.
    var sent = false
    /// The frame number read from the picture on its last send.
    var frameNumber: UInt64?
}

/// The measurement counters, a value so that a copy can be published for
/// the property getters. Counts and timings only, never frame content.
struct Counters {
    var received = 0
    var dropped = 0
    var fedTicks = 0
    var resends = 0
    var changedWhileHeld = 0
    var placeholderTicks = 0
    var spareTicks = 0
    var skippedTicks = 0
    var delay = DelayStats()
    /// The last four sink clients authorised, newest last.
    var feeders: [(signingID: String?, pid: pid_t)] = []

    mutating func addFeeder(signingID: String?, pid: pid_t) {
        feeders.append((signingID, pid))
        if feeders.count > 4 { feeders.removeFirst() }
    }

    /// The `gsta` property's value.
    func json() -> String {
        var delayNs: [String: Any] = ["count": 0]
        if let summary = delay.summary {
            delayNs = [
                "count": summary.count, "min": summary.min, "median": summary.median,
                "max": summary.max,
            ]
        }
        let object: [String: Any] = [
            "received": received, "dropped": dropped, "fedTicks": fedTicks, "resends": resends,
            "changedWhileHeld": changedWhileHeld, "placeholderTicks": placeholderTicks,
            "spareTicks": spareTicks, "skippedTicks": skippedTicks,
            "badTimestamps": delay.badTimestamps, "delayNs": delayNs,
            "feeders": feeders.map {
                ["signingID": $0.signingID ?? NSNull(), "pid": Int($0.pid)] as [String: Any]
            },
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
        else { return "{}" }
        return String(decoding: data, as: UTF8.self)
    }
}

/// The fed frame and the counters, shared by the source and the sink
/// stream. Touched only on `StreamSource.queue`.
final class FrameStore {
    var frame: FedFrame?
    var counters = Counters()
}
