// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMediaIO
import Foundation
import TestPicture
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
    /// consume loop, as FastBG runs everything on one queue
    /// (heathdutton/FastBG@fb03f5a, Extension/Relay.swift L1-3).
    let queue = DispatchQueue(label: "\(extensionIdentifier).stream", qos: .userInteractive)
    // State below is touched only on `queue`.
    let store = FrameStore()
    private var timer: DispatchSourceTimer?
    private var frameIndex: UInt64 = 0
    private var clientCount = 0
    private var showingFed = false
    private var clientsObservation: NSKeyValueObservation?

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
        // `streamingClients` is the framework's own list, so it is right
        // even when a reader is killed and no stopStream comes (FastBG
        // Extension/Relay.swift L50-57). The token keeps the observation.
        clientsObservation = stream.observe(\.streamingClients) { [weak self] _, _ in
            guard let self else { return }
            self.queue.async { self.recount() }
        }
    }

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
        queue.async { [weak self] in self?.recount() }
    }

    func stopStream() throws {
        logger.notice("stream stopped")
        queue.async { [weak self] in self?.recount() }
    }

    /// Re-reads the number of clients reading the stream, runs the timer
    /// while it is above zero and pushes the `gclc` property when it changed
    /// (FastBG Extension/Relay.swift L57-70; lensbar pushes on the device,
    /// andrew-craig/lensbar@11df387 CameraDevice.swift L218-222). Called on
    /// `queue` from the observer, start, stop, a client's disconnect and
    /// every tick.
    func recount() {
        let count = stream.streamingClients.count
        if count > 0, timer == nil {
            startTimer()
        } else if count == 0, let timer {
            timer.cancel()
            self.timer = nil
        }
        guard count != clientCount else { return }
        logger.notice("clients \(self.clientCount) -> \(count)")
        clientCount = count
        let value = String(count)
        published.withLock { $0.clientCount = value }
        device?.notifyPropertiesChanged([
            DeviceSource.clientCountProperty: DeviceSource.readOnly(value)
        ])
    }

    /// Copies the counters for the `gsta` getter; called on `queue`.
    func publishCounters() {
        let counters = store.counters
        published.withLock { $0.counters = counters }
    }

    private func startTimer() {
        let timer = DispatchSource.makeTimerSource(flags: .strict, queue: queue)
        timer.schedule(
            deadline: .now(), repeating: .nanoseconds(33_333_333), leeway: .nanoseconds(0))
        timer.setEventHandler { [weak self] in self?.tick() }
        timer.resume()
        self.timer = timer
    }

    /// One tick: the fed frame if it is fresh, else the placeholder; each
    /// attempt falls back to the next (FramePolicy.attempts), and the tick
    /// is counted as skipped only when all fail. Nothing older than the
    /// timeout is sent: `.fed` is attempted only when `choose` says so.
    private func tick() {
        recount()
        guard timer != nil else { return }
        let now = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW)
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
                sentAt: Self.nanoseconds(hostTime) ?? 0, enqueuedAt: frame.enqueued)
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
            sample, discontinuity: [], hostTimeInNanoseconds: Self.nanoseconds(hostTime) ?? 0)
        return true
    }

    /// Nanoseconds of a host-clock time; nil when it is not a non-negative
    /// number.
    static func nanoseconds(_ time: CMTime) -> UInt64? {
        guard time.isNumeric else { return nil }
        let converted = time.convertScale(1_000_000_000, method: .default)
        guard converted.isNumeric else { return nil }
        return UInt64(exactly: converted.value)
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
