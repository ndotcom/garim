// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMedia
import CoreVideo
import TestPicture

/// The newest frame the sink accepted. Its pixel buffer belongs to the
/// feeder's IOSurface; the extension holds one reference until a newer
/// frame replaces it.
struct FedFrame {
    let pixelBuffer: CVPixelBuffer
    let format: CMVideoFormatDescription
    /// When the frame became showable on the staleness clock: the sink's
    /// `StreamSource.staleClockNow()` at take, moved back by how long the
    /// sample had been queued (`FedAge`), so the timeout runs from queueing.
    let arrival: UInt64
    /// The feeder's presentation time, host-clock nanoseconds; nil when it
    /// was not a non-negative number.
    let enqueued: UInt64?
    /// Sent at least once on the source stream.
    var sent = false
    /// The frame number read from the picture on its last send.
    var frameNumber: UInt64?
}

/// The fed frame and the counters, shared by the source and the sink
/// stream. Touched only on `StreamSource.queue`.
final class FrameStore {
    var frame: FedFrame?
    var counters = Counters()
}
