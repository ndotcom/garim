// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMedia
import CoreVideo

/// The newest frame the sink accepted. Its pixel buffer belongs to the
/// feeder's IOSurface; the extension holds one reference until a newer
/// frame replaces it. The extension never reads its pixels.
struct FedFrame {
    let pixelBuffer: CVPixelBuffer
    let format: CMVideoFormatDescription
    /// When the frame became showable on the staleness clock: the sink's
    /// `StreamSource.staleClockNow()` at take, moved back by how long the
    /// sample had been queued (`FedAge`), so the timeout runs from queueing.
    let arrival: UInt64
}

/// The fed frame, shared by the source and the sink stream. Touched only
/// on `StreamSource.queue`.
final class FrameStore {
    var frame: FedFrame?
}
