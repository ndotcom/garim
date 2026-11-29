// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMediaIO
import Foundation
import TestPicture
import os

/// The one source stream: 1280x720 BGRA at 30 frames per second, carrying
/// the test picture while at least one client reads it. No camera is
/// opened; the picture is synthetic.
final class StreamSource: NSObject, CMIOExtensionStreamSource {
    static let width: Int32 = 1280
    static let height: Int32 = 720
    static let frameDuration = CMTime(value: 1, timescale: 30)

    private(set) lazy var stream = CMIOExtensionStream(
        localizedName: "Garim Camera", streamID: streamID, direction: .source,
        clockType: .hostTime, source: self)

    private let streamID: UUID
    private let logger = Logger(subsystem: extensionIdentifier, category: "stream")
    private let formatDescription: CMVideoFormatDescription
    private let streamFormat: CMIOExtensionStreamFormat
    private let pool: CVPixelBufferPool
    // With a threshold, an exhausted pool returns an error instead of
    // growing; the tick is then skipped.
    private let poolAuxAttributes = [kCVPixelBufferPoolAllocationThresholdKey: 5] as CFDictionary

    // State below is touched only on `queue`.
    private let queue = DispatchQueue(label: "\(extensionIdentifier).stream", qos: .userInteractive)
    private var timer: DispatchSourceTimer?
    private var frameIndex: UInt64 = 0
    private var clients = StreamClients()
    // True from the first refused buffer until one is given again, so a
    // run of refusals logs two lines, not one per tick.
    private var poolRefusing = false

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
        streamFormat = CMIOExtensionStreamFormat(
            formatDescription: description, maxFrameDuration: Self.frameDuration,
            minFrameDuration: Self.frameDuration, validFrameDurations: nil)
        super.init()
    }

    private static func makePool() throws -> CVPixelBufferPool {
        let attributes =
            [
                kCVPixelBufferWidthKey: width,
                kCVPixelBufferHeightKey: height,
                kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_32BGRA,
                kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary,
            ] as CFDictionary
        var pool: CVPixelBufferPool?
        let status = CVPixelBufferPoolCreate(kCFAllocatorDefault, nil, attributes, &pool)
        guard status == kCVReturnSuccess, let pool else {
            throw ExtensionSetupError.pixelBufferPool(status)
        }
        return pool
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

    /// Core Media I/O calls start and stop per client; the timer runs while
    /// any client is started (StreamClients).
    func startStream() throws {
        queue.sync {
            let becameActive = clients.start()
            logger.notice("stream started, \(self.clients.count) client(s)")
            guard becameActive, timer == nil else { return }
            let timer = DispatchSource.makeTimerSource(flags: .strict, queue: queue)
            timer.schedule(
                deadline: .now(), repeating: .nanoseconds(33_333_333), leeway: .nanoseconds(0))
            timer.setEventHandler { [weak self] in self?.sendFrame() }
            timer.resume()
            self.timer = timer
        }
    }

    func stopStream() throws {
        queue.sync {
            let becameIdle = clients.stop()
            logger.notice("stream stopped, \(self.clients.count) client(s)")
            guard becameIdle else { return }
            timer?.cancel()
            timer = nil
        }
    }

    /// One tick: draw into a pooled buffer and send it. Any failure skips the
    /// tick; there is no other picture to send instead.
    private func sendFrame() {
        var buffer: CVPixelBuffer?
        let status = CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(
            kCFAllocatorDefault, pool, poolAuxAttributes, &buffer)
        guard status == kCVReturnSuccess, let buffer else {
            if !poolRefusing {
                poolRefusing = true
                logger.error("no pixel buffer from the pool (\(status)); frames skipped")
            }
            return
        }
        if poolRefusing {
            poolRefusing = false
            logger.notice("the pool gives buffers again; frames resume")
        }
        guard draw(into: buffer) else {
            logger.error("could not draw the test picture; frame skipped")
            return
        }
        let now = CMClockGetTime(CMClockGetHostTimeClock())
        var timing = CMSampleTimingInfo(
            duration: Self.frameDuration, presentationTimeStamp: now, decodeTimeStamp: .invalid)
        var sample: CMSampleBuffer?
        let sampleStatus = CMSampleBufferCreateForImageBuffer(
            allocator: kCFAllocatorDefault, imageBuffer: buffer, dataReady: true,
            makeDataReadyCallback: nil, refcon: nil, formatDescription: formatDescription,
            sampleTiming: &timing, sampleBufferOut: &sample)
        guard sampleStatus == noErr, let sample else {
            logger.error("no sample buffer (\(sampleStatus)); frame skipped")
            return
        }
        let nanoseconds = UInt64(clamping: now.convertScale(1_000_000_000, method: .default).value)
        stream.send(sample, discontinuity: [], hostTimeInNanoseconds: nanoseconds)
        frameIndex &+= 1
    }

    private func draw(into buffer: CVPixelBuffer) -> Bool {
        guard CVPixelBufferLockBaseAddress(buffer, []) == kCVReturnSuccess else { return false }
        defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
        guard let base = CVPixelBufferGetBaseAddress(buffer) else { return false }
        return TestPicture.draw(
            into: base, bytesPerRow: CVPixelBufferGetBytesPerRow(buffer),
            width: CVPixelBufferGetWidth(buffer), height: CVPixelBufferGetHeight(buffer),
            frameIndex: frameIndex)
    }
}
