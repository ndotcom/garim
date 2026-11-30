// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMedia
import CoreVideo

/// Which picture a tick of the source stream shows.
public enum FrameChoice {
    case fed
    case placeholder
}

/// One way of sending a picture on a tick, tried in the order
/// `FramePolicy.attempts(for:)` gives.
public enum Attempt {
    /// The newest frame the sink accepted.
    case fed
    /// The test picture drawn into a buffer from the stream's pool.
    case pooledPlaceholder
    /// The test picture drawn once at start-up into a buffer outside the
    /// pool, for when the pool gives none.
    case sparePlaceholder
}

/// The source stream's rule for host absence (swift-cmio.md): show a fed
/// frame only while it is younger than the timeout, else the placeholder.
/// The timeout follows OBS's Windows virtual camera, which shows its
/// placeholder after 10 missed frame intervals
/// (obsproject/obs-studio@6b658101, shared/obs-shared-memory-queue/
/// shared-memory-queue.c L194-217); the product's value is task 0.8's.
public enum FramePolicy {
    /// Ten frame intervals at 30 fps, in nanoseconds (a spike constant).
    public static let timeout: UInt64 = 333_333_333

    /// `now` and `newestArrival` are nanoseconds on one clock, both read in
    /// the extension. No arrival, or one older than `timeout`: the
    /// placeholder. An arrival later than `now` counts as now.
    public static func choose(now: UInt64, newestArrival: UInt64?, timeout: UInt64) -> FrameChoice {
        guard let arrival = newestArrival else { return .placeholder }
        guard arrival < now else { return .fed }
        return now - arrival <= timeout ? .fed : .placeholder
    }

    private static let fedAttempts: [Attempt] = [.fed, .pooledPlaceholder, .sparePlaceholder]
    private static let placeholderAttempts: [Attempt] = [.pooledPlaceholder, .sparePlaceholder]

    /// What a tick tries, in order, until one send succeeds. A fed tick that
    /// cannot send its frame shows the placeholder rather than nothing; a
    /// placeholder tick never falls back to the fed frame, which is stale.
    public static func attempts(for choice: FrameChoice) -> [Attempt] {
        switch choice {
        case .fed: fedAttempts
        case .placeholder: placeholderAttempts
        }
    }
}

/// Which sink buffers the extension takes: exactly the stream's one format.
public enum BufferCheck {
    public static let width = 1280
    public static let height = 720

    /// True only for a 1280x720 32-bit BGRA buffer backed by an IOSurface.
    public static func accepts(width: Int, height: Int, pixelFormat: OSType, hasIOSurface: Bool)
        -> Bool
    {
        width == Self.width && height == Self.height
            && pixelFormat == kCVPixelFormatType_32BGRA && hasIOSurface
    }

    /// The whole check of a fed buffer: the attributes above, and a match
    /// with the stream's format description
    /// (`CMVideoFormatDescriptionMatchesImageBuffer`). A buffer that does
    /// not match, for example one carrying colour attachments the plain
    /// description lacks, could not be wrapped in a sample with that
    /// description, so it could never be sent.
    public static func accepts(_ buffer: CVPixelBuffer, streamFormat: CMVideoFormatDescription)
        -> Bool
    {
        guard CFGetTypeID(buffer) == CVPixelBufferGetTypeID() else { return false }
        return accepts(
            width: CVPixelBufferGetWidth(buffer), height: CVPixelBufferGetHeight(buffer),
            pixelFormat: CVPixelBufferGetPixelFormatType(buffer),
            hasIOSurface: CVPixelBufferGetIOSurface(buffer) != nil)
            && CMVideoFormatDescriptionMatchesImageBuffer(streamFormat, imageBuffer: buffer)
    }
}

public enum FrameTimerChange {
    case start
    case stop
}

/// The source stream's timer runs exactly while at least one client reads
/// the stream.
public enum FrameTimerRule {
    /// What to do with the timer for the current reader count; nil when it
    /// is already as it should be.
    public static func change(readers: Int, timerRunning: Bool) -> FrameTimerChange? {
        switch (readers > 0, timerRunning) {
        case (true, false): .start
        case (false, true): .stop
        default: nil
        }
    }
}

/// The enqueue-to-send delay of the last 300 fed frames, in nanoseconds.
public struct DelayStats {
    public static let capacity = 300

    /// Sends whose enqueue time was missing, not numeric or later than the
    /// send; they are not recorded.
    public private(set) var badTimestamps = 0
    private var values: [UInt64] = []
    private var next = 0

    public init() {
        values.reserveCapacity(Self.capacity)
    }

    /// Records `sentAt - enqueuedAt`, both host time in nanoseconds.
    /// `enqueuedAt` is nil when the sample's timestamp was not a number.
    public mutating func add(sentAt: UInt64, enqueuedAt: UInt64?) {
        guard let enqueuedAt, enqueuedAt <= sentAt else {
            badTimestamps += 1
            return
        }
        let delay = sentAt - enqueuedAt
        if values.count < Self.capacity {
            values.append(delay)
        } else {
            values[next] = delay
            next = (next + 1) % Self.capacity
        }
    }

    /// Nil before the first recorded value. The median of an even count is
    /// the mean of the two middle values, rounded down.
    public var summary: (count: Int, min: UInt64, median: UInt64, max: UInt64)? {
        guard !values.isEmpty else { return nil }
        let sorted = values.sorted()
        let middle = sorted.count / 2
        let median =
            sorted.count % 2 == 1
            ? sorted[middle]
            : sorted[middle - 1] + (sorted[middle] - sorted[middle - 1]) / 2
        return (sorted.count, sorted[0], median, sorted[sorted.count - 1])
    }
}
