// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMediaIO
import Foundation
import TestPicture
import notify
import os

/// What the device's custom property shows. The getter reads it under the
/// lock and never waits for the stream queue, which updates it.
struct PublishedState {
    var clientCount = "0"
}

/// The source stream applications read: 1280x720 BGRA at 30 frames per
/// second while at least one client reads it. Each tick sends the newest
/// frame the sink accepted if it arrived within `FramePolicy.timeout`, else
/// a placeholder (swift-cmio.md, host absence): the neutral frame while
/// within `FramePolicy.startAllowance` of the latest sign that a host may
/// feed soon (a tick for which a fresh fed frame was chosen, also when its
/// send then failed; a reader's stream start; a wake from sleep seen by
/// these ticks), and the "Garim is not running" picture otherwise
/// (ADR-0012 rule 1; `HostSigns`). The picture is the bundle's
/// `not-running.png`, decoded once at start; when it is missing or cannot
/// be loaded or sent, the neutral frame is sent instead. No camera is
/// opened.
final class StreamSource: NSObject, CMIOExtensionStreamSource {
    static let width: Int32 = 1280
    static let height: Int32 = 720
    static let frameDuration = CMTime(value: 1, timescale: 30)
    private static let frameInterval = HostTime.nanoseconds(frameDuration) ?? 33_333_333

    private(set) lazy var stream = CMIOExtensionStream(
        localizedName: "Garim Camera", streamID: streamID, direction: .source,
        clockType: .hostTime, source: self)

    /// Set by `DeviceSource` once the device exists; client-count changes
    /// are pushed on it.
    weak var device: CMIOExtensionDevice?
    let published = StateLock(initialState: PublishedState())
    let streamFormat: CMIOExtensionStreamFormat

    private let streamID: UUID
    private let logger = Logger(subsystem: extensionIdentifier, category: "stream")
    private let formatDescription: CMVideoFormatDescription
    private let pool: CVPixelBufferPool
    // With a threshold, an exhausted pool returns an error instead of
    // growing; the tick then sends the spare.
    private let poolAuxAttributes = [kCVPixelBufferPoolAllocationThresholdKey: 5] as CFDictionary
    /// The placeholder for when the pool gives no buffer: filled once at
    /// start-up, outside the pool, and only ever read afterwards.
    private let spare: CVPixelBuffer
    /// The "Garim is not running" picture, decoded once at start-up outside
    /// the pool and only ever read afterwards; nil when the bundle's file
    /// is missing or cannot be loaded, and then the neutral frame is sent
    /// in its place.
    private let notRunning: CVPixelBuffer?

    /// The one queue for this stream's state, the fed frame and the sink's
    /// consume loop, so none of it needs a lock.
    let queue = DispatchQueue(label: "\(extensionIdentifier).stream", qos: .userInteractive)
    // State below is touched only on `queue`.
    let store = FrameStore()
    private var timer: DispatchSourceTimer?
    /// What the last tick chose: nil for the fed picture, else the
    /// placeholder; logged on a change only.
    private var showing: Placeholder? = .neutral
    /// The signs that a host may feed soon, which decide the placeholder.
    private var signs = HostSigns()
    /// Sleep seen by these ticks; its baseline is taken once, at start-up.
    private var sleepWatch = SleepWatch(offset: StreamSource.clockReading().sleepOffset)
    /// True from the first tick that could send nothing until one sends
    /// again, so a run of skipped ticks logs two lines, not one per tick.
    private var skipping = false

    /// The clock of the staleness rule: a fed frame's arrival and a tick's
    /// `now` both come from here. `CLOCK_MONOTONIC_RAW` keeps counting while
    /// the Mac sleeps, so a frame stored before sleep is older than the
    /// timeout after wake and the first ticks after wake send the
    /// placeholder (invariant 1). The reference projects use
    /// `CLOCK_UPTIME_RAW`, which stops during sleep; it must not replace
    /// this clock, or a pre-sleep frame would be shown as fresh after wake.
    static func staleClockNow() -> UInt64 {
        clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW)
    }

    init(streamID: UUID) throws {
        self.streamID = streamID
        var description: CMVideoFormatDescription?
        let status = CMVideoFormatDescriptionCreate(
            allocator: kCFAllocatorDefault, codecType: kCVPixelFormatType_32BGRA,
            width: Self.width, height: Self.height, extensions: nil,
            formatDescriptionOut: &description)
        guard status == noErr, let description else {
            throw ExtensionSetupError.formatDescription(status)
        }
        formatDescription = description
        pool = try Self.makePool()
        spare = try Self.makeSpare()
        notRunning = Bundle.main.url(forResource: "not-running", withExtension: "png")
            .flatMap { NotRunningPicture.load(from: $0) }
            .flatMap { BufferCheck.accepts($0, streamFormat: description) ? $0 : nil }
        streamFormat = CMIOExtensionStreamFormat(
            formatDescription: description, maxFrameDuration: Self.frameDuration,
            minFrameDuration: Self.frameDuration, validFrameDurations: nil)
        super.init()
        if notRunning == nil {
            logger.error("the not-running picture could not be loaded; the neutral frame stands in")
        }
        // The header says `streamingClients` is key-value observable; the
        // observer may fire on any thread, so it only hops onto `queue`.
        clientsObservation = stream.observe(\.streamingClients) { [weak self] _, _ in
            self?.queue.async { self?.followReaderList() }
        }
    }

    /// Kept for the life of the source; ends the observation when released.
    private var clientsObservation: NSKeyValueObservation?

    private static let bufferAttributes =
        [
            kCVPixelBufferWidthKey: width,
            kCVPixelBufferHeightKey: height,
            kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_32BGRA,
            kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary,
        ] as CFDictionary

    private static func makePool() throws -> CVPixelBufferPool {
        var pool: CVPixelBufferPool?
        let status = CVPixelBufferPoolCreate(kCFAllocatorDefault, nil, bufferAttributes, &pool)
        guard status == kCVReturnSuccess, let pool else {
            throw ExtensionSetupError.pixelBufferPool(status)
        }
        return pool
    }

    private static func makeSpare() throws -> CVPixelBuffer {
        var buffer: CVPixelBuffer?
        let status = CVPixelBufferCreate(
            kCFAllocatorDefault, Int(width), Int(height), kCVPixelFormatType_32BGRA,
            bufferAttributes, &buffer)
        guard status == kCVReturnSuccess, let buffer else {
            throw ExtensionSetupError.spareBuffer(status)
        }
        guard fillNeutral(into: buffer) else {
            throw ExtensionSetupError.spareBuffer(kCVReturnError)
        }
        return buffer
    }

    var formats: [CMIOExtensionStreamFormat] { [streamFormat] }

    var availableProperties: Set<CMIOExtensionProperty> {
        [.streamActiveFormatIndex, .streamFrameDuration]
    }

    func streamProperties(forProperties properties: Set<CMIOExtensionProperty>) throws
        -> CMIOExtensionStreamProperties
    {
        let streamProperties = CMIOExtensionStreamProperties(dictionary: [:])
        if properties.contains(.streamActiveFormatIndex) {
            streamProperties.activeFormatIndex = 0
        }
        if properties.contains(.streamFrameDuration) {
            streamProperties.frameDuration = Self.frameDuration
        }
        return streamProperties
    }

    /// There is one format and one frame rate: a request for another is
    /// logged and ignored, never refused, so a client keeps its stream.
    func setStreamProperties(_ streamProperties: CMIOExtensionStreamProperties) throws {
        if let index = streamProperties.activeFormatIndex, index != 0 {
            logger.error("ignored a request for format index \(index)")
        }
        if let duration = streamProperties.frameDuration, duration != Self.frameDuration {
            logger.info("ignored a frame duration request; the stream stays at 30 fps")
        }
    }

    func authorizedToStartStream(for client: CMIOExtensionClient) -> Bool {
        true
    }

    func startStream() throws {
        logger.notice("stream started")
        queue.async { [weak self] in self?.followReaderList() }
    }

    func stopStream() throws {
        logger.notice("stream stopped")
        queue.async { [weak self] in self?.followReaderList() }
    }

    /// Takes the number of readers from the framework's list of streaming
    /// clients, never from counting starts and stops, so a reader killed
    /// without a stop is gone from the count once the list drops it. Pushes
    /// a changed count as `gclc` and starts or stops the timer as
    /// `FrameTimerRule` says. Called on `queue`.
    func followReaderList() {
        let count = stream.streamingClients.count
        let text = String(count)
        let changed = published.withLock { state -> Bool in
            guard state.clientCount != text else { return false }
            state.clientCount = text
            return true
        }
        if changed {
            logger.notice("clients reading the stream: \(count)")
            device?.notifyPropertiesChanged([
                DeviceSource.clientCountProperty: DeviceSource.readOnly(text)
            ])
        }
        switch FrameTimerRule.change(readers: count, timerRunning: timer != nil) {
        case .start:
            startTimer()
            // The host's start request (ADR-0012 item 2): a name, nothing else.
            // Posted where the reader count leaves zero; a failed post is not
            // retried (the reader then gets the placeholder, as with no host).
            if notify_post(StartSignal.name) != 0 {
                logger.error("the start request could not be posted")
            }
            signs.readerStarted(at: Self.staleClockNow())
        case .stop:
            timer?.cancel()
            timer = nil
        case nil: break
        }
    }

    /// On `queue`: ticks every frame interval from now.
    private func startTimer() {
        let timer = DispatchSource.makeTimerSource(flags: .strict, queue: queue)
        timer.schedule(
            deadline: .now(), repeating: .nanoseconds(Int(clamping: Self.frameInterval)),
            leeway: .nanoseconds(0))
        timer.setEventHandler { [weak self] in self?.tick() }
        self.timer = timer
        timer.resume()
    }

    /// One tick: the fed frame if it is fresh, else the placeholder that
    /// `HostSigns` decides; each attempt falls back to the next
    /// (FramePolicy.attempts), and the tick is skipped only when all fail.
    /// Nothing older than the timeout is sent: `.fed` is attempted only when
    /// `choose` says so. The sleep is read before the decision, so the first
    /// tick after a wake (whose `now` jumped by the sleep) shows the neutral
    /// frame, not the picture. `now` and the sleep offset come from one
    /// reading of the two clocks (`clockReading`), so a wake is never noted
    /// at a time before it.
    private func tick() {
        followReaderList()
        guard timer != nil else { return }
        let reading = Self.clockReading()
        let now = reading.now
        let slept = sleepWatch.slept(at: reading.sleepOffset, frameInterval: Self.frameInterval)
        let choice = FramePolicy.choose(
            now: now, newestArrival: store.frame?.arrival, timeout: FramePolicy.timeout)
        let placeholder = signs.tick(
            now: now, fed: choice == .fed, slept: slept, allowance: FramePolicy.startAllowance)
        if placeholder != showing {
            showing = placeholder
            switch placeholder {
            case nil: logger.notice("now sending the fed picture")
            case .neutral: logger.notice("now sending the neutral frame")
            case .notRunning: logger.notice("now sending the not-running picture")
            }
        }
        let hostTime = CMClockGetTime(CMClockGetHostTimeClock())
        var sent = false
        for attempt in FramePolicy.attempts(for: placeholder) where !sent {
            sent = send(attempt, at: hostTime)
        }
        if sent == skipping {
            skipping = !sent
            if skipping {
                logger.error("a tick could send no picture; ticks are skipped")
            } else {
                logger.error("ticks send pictures again")
            }
        }
    }

    private func send(_ attempt: Attempt, at hostTime: CMTime) -> Bool {
        switch attempt {
        case .fed:
            guard let frame = store.frame else { return false }
            return send(frame.pixelBuffer, format: frame.format, at: hostTime)
        case .pooledPlaceholder:
            guard let buffer = pooledPlaceholder() else { return false }
            return send(buffer, format: formatDescription, at: hostTime)
        case .sparePlaceholder:
            return send(spare, format: formatDescription, at: hostTime)
        case .notRunningPicture:
            guard let notRunning else { return false }
            return send(notRunning, format: formatDescription, at: hostTime)
        }
    }

    private func pooledPlaceholder() -> CVPixelBuffer? {
        var buffer: CVPixelBuffer?
        let status = CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(
            kCFAllocatorDefault, pool, poolAuxAttributes, &buffer)
        guard status == kCVReturnSuccess, let buffer, Self.fillNeutral(into: buffer)
        else { return nil }
        return buffer
    }

    /// Wraps `buffer` in a new sample stamped with `hostTime` and sends it.
    private func send(
        _ buffer: CVPixelBuffer, format: CMVideoFormatDescription, at hostTime: CMTime
    ) -> Bool {
        var timing = CMSampleTimingInfo(
            duration: Self.frameDuration, presentationTimeStamp: hostTime,
            decodeTimeStamp: .invalid)
        var sample: CMSampleBuffer?
        let status = CMSampleBufferCreateForImageBuffer(
            allocator: kCFAllocatorDefault, imageBuffer: buffer, dataReady: true,
            makeDataReadyCallback: nil, refcon: nil, formatDescription: format,
            sampleTiming: &timing, sampleBufferOut: &sample)
        guard status == noErr, let sample else { return false }
        stream.send(
            sample, discontinuity: [], hostTimeInNanoseconds: HostTime.nanoseconds(hostTime) ?? 0)
        return true
    }

    /// One reading of the two clocks: `now` on the staleness clock, and the
    /// sleep offset (`SleepCheck`) computed from that same value, so a wake
    /// is never seen together with a `now` from before it. The uptime clock
    /// is read first: a sleep between the two reads then lands inside the
    /// offset and is seen at once, with a `now` after the wake. The sink's
    /// intake takes its arrival and its sleep offset from the same reading,
    /// for the same reason.
    static func clockReading() -> (now: UInt64, sleepOffset: UInt64) {
        let uptime = clock_gettime_nsec_np(CLOCK_UPTIME_RAW)
        let now = staleClockNow()
        return (now, SleepCheck.offset(monotonic: now, uptime: uptime))
    }

    /// Fills `buffer` with the neutral picture; false when it cannot be
    /// locked or `NeutralPicture` refuses its geometry.
    private static func fillNeutral(into buffer: CVPixelBuffer) -> Bool {
        guard CVPixelBufferLockBaseAddress(buffer, []) == kCVReturnSuccess else { return false }
        defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
        guard let base = CVPixelBufferGetBaseAddress(buffer) else { return false }
        return NeutralPicture.fill(
            into: base, bytesPerRow: CVPixelBufferGetBytesPerRow(buffer),
            width: CVPixelBufferGetWidth(buffer), height: CVPixelBufferGetHeight(buffer))
    }
}
