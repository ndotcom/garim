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
    /// The neutral picture filled into a buffer from the stream's pool.
    case pooledPlaceholder
    /// The neutral picture filled once at start-up into a buffer outside
    /// the pool, for when the pool gives none.
    case sparePlaceholder
    /// The "Garim is not running" picture, decoded once at start-up into a
    /// buffer outside the pool (`NotRunningPicture`).
    case notRunningPicture
}

/// Which placeholder a tick with no fresh host frame shows (ADR-0012 rule 1,
/// macOS).
public enum Placeholder {
    /// The neutral frame: a host may still be starting.
    case neutral
    /// The "Garim is not running" picture.
    case notRunning
}

/// The latest sign, on the staleness clock, that a host may feed soon: a
/// tick for which a fresh fed frame was chosen (also when its send then
/// failed), a reader's stream start, or a wake from sleep. The neutral
/// frame stands while within the start-up allowance of it; past it, or with
/// no sign at all, the "Garim is not running" picture.
public struct HostSigns {
    public private(set) var latest: UInt64?

    public init() {}

    /// A reader's stream start (the reader count leaving zero).
    public mutating func readerStarted(at now: UInt64) {
        note(now)
    }

    /// One tick's whole decision, in this order: a wake is noted first, so
    /// the first tick after sleep (whose `now` jumped by the sleep) does not
    /// show the picture; a fed tick is noted and answers nil (no
    /// placeholder); otherwise `.neutral` while `now` is within `allowance`
    /// of the latest sign (at exactly `allowance`: neutral; a sign later than
    /// `now` counts as now), `.notRunning` with no sign or past it. A tick
    /// with neither `fed` nor `slept` notes nothing.
    public mutating func tick(now: UInt64, fed: Bool, slept: Bool, allowance: UInt64)
        -> Placeholder?
    {
        if slept || fed { note(now) }
        if fed { return nil }
        guard let latest else { return .notRunning }
        return latest >= now || now - latest <= allowance ? .neutral : .notRunning
    }

    /// A note never lowers `latest`.
    private mutating func note(_ now: UInt64) {
        latest = max(latest ?? now, now)
    }
}

/// The source stream's rule for host absence (swift-cmio.md): show a fed
/// frame only while it is younger than the timeout, else the placeholder.
/// The timeout follows OBS's Windows virtual camera, which shows its
/// placeholder after 10 missed frame intervals
/// (obsproject/obs-studio@6b658101, shared/obs-shared-memory-queue/
/// shared-memory-queue.c L194-217); the product's value is task 0.8's.
public enum FramePolicy {
    /// Ten frame intervals at 30 fps, in nanoseconds.
    public static let timeout: UInt64 = 333_333_333

    /// The start-up allowance of `HostSigns`: ten seconds, in nanoseconds.
    /// It covers what was measured on macOS from a reader's open to the
    /// first fed frame: about 5 s for a host that launchd starts cold, under
    /// 1 s for a resident one, and a slow camera's open of 4 to 8 s seen
    /// once; not both at once. A host slower than this shows the picture
    /// until its first frame.
    public static let startAllowance: UInt64 = 10_000_000_000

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
    private static let notRunningAttempts: [Attempt] = [
        .notRunningPicture, .pooledPlaceholder, .sparePlaceholder,
    ]

    /// What a tick tries, in order, until one send succeeds, for the tick's
    /// answer from `HostSigns.tick` (nil: a fed tick). A fed tick that
    /// cannot send its frame shows the neutral frame rather than nothing; a
    /// placeholder tick never falls back to the fed frame, which is stale; a
    /// picture that cannot be sent falls back to the neutral frame. Only a
    /// not-running tick tries the picture.
    public static func attempts(for placeholder: Placeholder?) -> [Attempt] {
        switch placeholder {
        case nil: fedAttempts
        case .neutral: placeholderAttempts
        case .notRunning: notRunningAttempts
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

/// How long a fed sample may be shown, judged when the sink takes it. The
/// feeder's presentation time is input from another process, so it can only
/// shorten a frame's life, never lengthen it: the time from queueing to the
/// last send stays within the timeout (swift-cmio.md, host absence).
public enum FedAge {
    public enum Verdict: Equatable {
        /// Kept: `showableFrom` replaces the arrival on the staleness clock.
        case keep(showableFrom: UInt64)
        /// Queued longer ago than the timeout.
        case tooOld
        /// No valid presentation time; a feeder must stamp what it sends.
        case badTimestamp
    }

    /// `arrival` is the staleness clock read when the sink's request
    /// completed (`CLOCK_MONOTONIC_RAW`); `hostNow` and `presented` are
    /// host-clock nanoseconds, `presented` nil when the sample's time was
    /// invalid, not numeric or negative. A time in the future counts as now.
    /// The queueing age is moved onto the staleness clock by subtracting it
    /// from `arrival`, saturating at 0.
    public static func judge(arrival: UInt64, hostNow: UInt64, presented: UInt64?, timeout: UInt64)
        -> Verdict
    {
        guard let presented else { return .badTimestamp }
        let queued = hostNow > presented ? hostNow - presented : 0
        guard queued <= timeout else { return .tooOld }
        return .keep(showableFrom: arrival > queued ? arrival - queued : 0)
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
