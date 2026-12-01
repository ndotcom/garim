// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMediaIO
import Foundation
import TestPicture
import notify
import os

/// What the device's custom properties show. The property getters read it
/// under the lock and never wait for the stream queue, which updates it.
struct PublishedState {
    var clientCount = "0"
    var counters = Counters()
}

/// The source stream applications read: 1280x720 BGRA at 30 frames per
/// second while at least one client reads it. Each tick sends the newest
/// frame the sink accepted if it arrived within `FramePolicy.timeout`, else
/// the synthetic test picture as the placeholder (swift-cmio.md, host
/// absence). No camera is opened.
final class StreamSource: NSObject, CMIOExtensionStreamSource {
    static let width: Int32 = 1280
    static let height: Int32 = 720
    static let frameDuration = CMTime(value: 1, timescale: 30)

    private(set) lazy var stream = CMIOExtensionStream(
        localizedName: "Garim Camera", streamID: streamID, direction: .source,
        clockType: .hostTime, source: self)

    /// Set by `DeviceSource` once the device exists; client-count changes
    /// are pushed on it.
    weak var device: CMIOExtensionDevice?
    let published = OSAllocatedUnfairLock(initialState: PublishedState())
    let streamFormat: CMIOExtensionStreamFormat

    private let streamID: UUID
    private let logger = Logger(subsystem: extensionIdentifier, category: "stream")
    private let formatDescription: CMVideoFormatDescription
    private let pool: CVPixelBufferPool
    // With a threshold, an exhausted pool returns an error instead of
    // growing; the tick then sends the spare.
    private let poolAuxAttributes = [kCVPixelBufferPoolAllocationThresholdKey: 5] as CFDictionary
    /// The placeholder for when the pool gives no buffer: drawn once (frame
    /// 0) at start-up, outside the pool, and only ever read afterwards.
    private let spare: CVPixelBuffer

    /// The one queue for this stream's state, the fed frame and the sink's
    /// consume loop, so none of it needs a lock.
    let queue = DispatchQueue(label: "\(extensionIdentifier).stream", qos: .userInteractive)
    // State below is touched only on `queue`.
    let store = FrameStore()
    private var timer: DispatchSourceTimer?
    private var frameIndex: UInt64 = 0
    private var showingFed = false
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
        streamFormat = CMIOExtensionStreamFormat(
            formatDescription: description, maxFrameDuration: Self.frameDuration,
            minFrameDuration: Self.frameDuration, validFrameDurations: nil)
        super.init()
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
        guard drawTestPicture(into: buffer, frameIndex: 0) else {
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
        if streamProperties.frameDuration != nil {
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
            // Spike of ADR-0012 rule 2, on the branch spike/b1-host-start
            // only (never merged): tell a launchd agent that a reader
            // arrived. The Darwin notification carries nothing but its
            // fixed name. Posted off the stream queue so the frame timer
            // is not delayed by it; a failed post is logged and ignored.
            DispatchQueue.global(qos: .utility).async { [logger] in
                let status = notify_post("me.netwalk.garim.reader-arrived")
                logger.notice("reader-arrived post status \(status)")
            }
        case .stop:
            timer?.cancel()
            timer = nil
        case nil: break
        }
    }

    /// On `queue`: ticks every frame interval from now.
    private func startTimer() {
        let timer = DispatchSource.makeTimerSource(flags: .strict, queue: queue)
        let interval = HostTime.nanoseconds(Self.frameDuration) ?? 33_333_333
        timer.schedule(
            deadline: .now(), repeating: .nanoseconds(Int(clamping: interval)),
            leeway: .nanoseconds(0))
        timer.setEventHandler { [weak self] in self?.tick() }
        self.timer = timer
        timer.resume()
    }

    /// Copies the counters for the `gsta` getter; called on `queue`.
    func publishCounters() {
        let counters = store.counters
        published.withLock { $0.counters = counters }
    }

    /// One tick: the fed frame if it is fresh, else the placeholder; each
    /// attempt falls back to the next (FramePolicy.attempts), and the tick
    /// is counted as skipped only when all fail. Nothing older than the
    /// timeout is sent: `.fed` is attempted only when `choose` says so.
    private func tick() {
        followReaderList()
        guard timer != nil else { return }
        let now = Self.staleClockNow()
        let choice = FramePolicy.choose(
            now: now, newestArrival: store.frame?.arrival, timeout: FramePolicy.timeout)
        if (choice == .fed) != showingFed {
            showingFed = choice == .fed
            logger.notice("now sending the \(self.showingFed ? "fed picture" : "placeholder")")
        }
        let hostTime = CMClockGetTime(CMClockGetHostTimeClock())
        var sent = false
        for attempt in FramePolicy.attempts(for: choice) where !sent {
            sent = send(attempt, at: hostTime)
        }
        if !sent { store.counters.skippedTicks += 1 }
        if sent == skipping {
            skipping = !sent
            if skipping {
                logger.error("a tick could send no picture; ticks are skipped")
            } else {
                logger.error("ticks send pictures again")
            }
        }
        publishCounters()
    }

    private func send(_ attempt: Attempt, at hostTime: CMTime) -> Bool {
        switch attempt {
        case .fed:
            return sendFed(at: hostTime)
        case .pooledPlaceholder:
            guard let buffer = pooledPlaceholder(),
                send(buffer, format: formatDescription, at: hostTime)
            else { return false }
            frameIndex &+= 1
            store.counters.placeholderTicks += 1
            return true
        case .sparePlaceholder:
            guard send(spare, format: formatDescription, at: hostTime) else { return false }
            store.counters.spareTicks += 1
            return true
        }
    }

    /// Sends the stored frame. Its delay is recorded on the first send only;
    /// later sends count as resends, and a frame number that changed while
    /// the extension held the buffer shows the feeder reused its surface.
    private func sendFed(at hostTime: CMTime) -> Bool {
        guard var frame = store.frame, send(frame.pixelBuffer, format: frame.format, at: hostTime)
        else { return false }
        let number = Self.frameNumber(in: frame.pixelBuffer)
        if frame.sent {
            store.counters.resends += 1
            if number != frame.frameNumber { store.counters.changedWhileHeld += 1 }
        } else {
            store.counters.delay.add(
                sentAt: HostTime.nanoseconds(hostTime) ?? 0, enqueuedAt: frame.enqueued)
            frame.sent = true
        }
        frame.frameNumber = number
        store.frame = frame
        store.counters.fedTicks += 1
        return true
    }

    private func pooledPlaceholder() -> CVPixelBuffer? {
        var buffer: CVPixelBuffer?
        let status = CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(
            kCFAllocatorDefault, pool, poolAuxAttributes, &buffer)
        guard status == kCVReturnSuccess, let buffer,
            Self.drawTestPicture(into: buffer, frameIndex: frameIndex)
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

    private static func drawTestPicture(into buffer: CVPixelBuffer, frameIndex: UInt64) -> Bool {
        guard CVPixelBufferLockBaseAddress(buffer, []) == kCVReturnSuccess else { return false }
        defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
        guard let base = CVPixelBufferGetBaseAddress(buffer) else { return false }
        return TestPicture.draw(
            into: base, bytesPerRow: CVPixelBufferGetBytesPerRow(buffer),
            width: CVPixelBufferGetWidth(buffer), height: CVPixelBufferGetHeight(buffer),
            frameIndex: frameIndex)
    }

    /// The fed picture's frame number; nil when the buffer cannot be read.
    private static func frameNumber(in buffer: CVPixelBuffer) -> UInt64? {
        guard CVPixelBufferLockBaseAddress(buffer, .readOnly) == kCVReturnSuccess else {
            return nil
        }
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        guard let base = CVPixelBufferGetBaseAddress(buffer) else { return nil }
        return BlockCode.decode(
            from: base, bytesPerRow: CVPixelBufferGetBytesPerRow(buffer),
            width: CVPixelBufferGetWidth(buffer), height: CVPixelBufferGetHeight(buffer),
            top: FedPicture.frameNumberTop)
    }
}
