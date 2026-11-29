// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMediaIO
import Foundation
import TestPicture
import os

/// The sink stream a feeder writes into, in the source stream's one format.
/// Accepted buffers become the source's fed frame; anything else is
/// dropped and counted, and its pixels are never read. Any local process
/// may feed it in this spike; the product needs a check of the feeder's
/// signature (task 0.8).
///
/// One consume loop runs at a time. Which feeder it serves and when it ends
/// is `SinkSession`'s rule; how long it waits between calls is
/// `SinkPacing`'s. Each step of the loop is a consume call whose result is
/// handled on `source.queue`, where all of this state lives.
final class SinkStreamSource: NSObject, CMIOExtensionStreamSource {
    /// A sink client, equal to another when the framework gives both the
    /// same client ID.
    private struct Feeder: Equatable {
        let client: CMIOExtensionClient
        static func == (lhs: Feeder, rhs: Feeder) -> Bool {
            lhs.client.clientID == rhs.client.clientID
        }
    }

    private(set) lazy var stream = CMIOExtensionStream(
        localizedName: "Garim Camera sink", streamID: streamID, direction: .sink,
        clockType: .hostTime, source: self)

    private let streamID: UUID
    private let source: StreamSource
    private let logger = Logger(subsystem: extensionIdentifier, category: "sink")
    private let pacing = SinkPacing(frameDuration: StreamSource.frameDuration.seconds)

    // State below is touched only on `source.queue`.
    private var session = SinkSession<Feeder>()
    /// `SleepCheck.offset` when the last consume call came back.
    private var lastSleepOffset: UInt64 = 0

    init(streamID: UUID, source: StreamSource) {
        self.streamID = streamID
        self.source = source
        super.init()
    }

    var formats: [CMIOExtensionStreamFormat] { [source.streamFormat] }

    /// The sink properties OBS's extension declares, with its queue size of
    /// one (obsproject/obs-studio@6b658101, plugins/mac-virtualcam/src/
    /// camera-extension/OBSCameraStreamSink.swift L48-57, L73-77).
    var availableProperties: Set<CMIOExtensionProperty> {
        [
            .streamActiveFormatIndex, .streamFrameDuration, .streamSinkBufferQueueSize,
            .streamSinkBuffersRequiredForStartup, .streamSinkBufferUnderrunCount,
            .streamSinkEndOfData,
        ]
    }

    func streamProperties(forProperties properties: Set<CMIOExtensionProperty>) throws
        -> CMIOExtensionStreamProperties
    {
        let streamProperties = CMIOExtensionStreamProperties(dictionary: [:])
        if properties.contains(.streamActiveFormatIndex) {
            streamProperties.activeFormatIndex = 0
        }
        if properties.contains(.streamFrameDuration) {
            streamProperties.frameDuration = StreamSource.frameDuration
        }
        if properties.contains(.streamSinkBufferQueueSize) {
            streamProperties.sinkBufferQueueSize = 1
        }
        if properties.contains(.streamSinkBuffersRequiredForStartup) {
            streamProperties.sinkBuffersRequiredForStartup = 1
        }
        return streamProperties
    }

    /// Requests are ignored: there is one format and one rate.
    func setStreamProperties(_ streamProperties: CMIOExtensionStreamProperties) throws {}

    /// Every feeder is let in, and recorded for the `gsta` property.
    func authorizedToStartStream(for client: CMIOExtensionClient) -> Bool {
        source.queue.async { [self] in
            source.store.counters.addFeeder(signingID: client.signingID, pid: client.pid)
            source.publishCounters()
            startLoop(session.authorised(Feeder(client: client)))
        }
        return true
    }

    func startStream() throws {
        source.queue.async { [self] in
            guard let loop = session.started() else {
                logger.error("sink started with no authorised client")
                return
            }
            startLoop(loop)
        }
    }

    func stopStream() throws {
        source.queue.async { [self] in
            session.stopped()
            logger.notice("sink stopped")
        }
    }

    /// From the provider: a feeder that quits or is killed sends no stop.
    func clientDisconnected(_ client: CMIOExtensionClient) {
        source.queue.async { [self] in session.disconnected(Feeder(client: client)) }
    }

    private func startLoop(_ loop: (client: Feeder, generation: Int)?) {
        guard let loop else { return }
        logger.notice("sink session \(loop.generation) for pid \(loop.client.client.pid)")
        lastSleepOffset = Self.sleepOffsetNow()
        requestSample(
            from: loop.client.client, generation: loop.generation,
            idleWait: SinkPacing.firstIdleWait)
    }

    /// One step: asks the framework for the feeder's next sample. The
    /// header says nothing about the queue the handler runs on, so its
    /// result is handled on ours.
    private func requestSample(
        from client: CMIOExtensionClient, generation: Int, idleWait: Double
    ) {
        guard session.continues(generation) else { return }
        stream.consumeSampleBuffer(from: client) { [weak self] sample, sequence, _, hasMore, _ in
            guard let self else { return }
            self.source.queue.async {
                self.handle(
                    sample, sequence: sequence, hasMore: hasMore, client: client,
                    generation: generation, idleWait: idleWait)
            }
        }
    }

    private func handle(
        _ sample: CMSampleBuffer?, sequence: UInt64, hasMore: Bool,
        client: CMIOExtensionClient, generation: Int, idleWait: Double
    ) {
        guard session.continues(generation) else { return }
        let offset = Self.sleepOffsetNow()
        let slept = SleepCheck.slept(
            from: lastSleepOffset, to: offset, frameInterval: Self.frameIntervalNs)
        lastSleepOffset = offset
        if let sample { accept(sample, sequence: sequence, afterSleep: slept) }
        let next = pacing.next(
            deliveredFrame: sample != nil, moreWaiting: hasMore, idleWait: idleWait)
        source.queue.asyncAfter(deadline: .now() + next.wait) { [weak self] in
            self?.requestSample(from: client, generation: generation, idleWait: next.idleWait)
        }
    }

    private static let frameIntervalNs =
        HostTime.nanoseconds(StreamSource.frameDuration) ?? 33_333_333

    private static func sleepOffsetNow() -> UInt64 {
        SleepCheck.offset(
            monotonic: clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW),
            uptime: clock_gettime_nsec_np(CLOCK_UPTIME_RAW))
    }

    /// Takes a consumed buffer as the newest fed frame, or drops it. A
    /// sample taken after the Mac slept since the previous call may have
    /// waited in the queue across sleep, so it is dropped: stamped now, it
    /// would look fresh. Before the buffer check only its attributes are
    /// read, never its pixels.
    private func accept(_ sample: CMSampleBuffer, sequence: UInt64, afterSleep: Bool) {
        defer { source.publishCounters() }
        guard !afterSleep else {
            source.store.counters.droppedAfterSleep += 1
            logger.notice("dropped a sink frame taken after sleep")
            return
        }
        guard let pixelBuffer = CMSampleBufferGetImageBuffer(sample),
            BufferCheck.accepts(
                width: CVPixelBufferGetWidth(pixelBuffer),
                height: CVPixelBufferGetHeight(pixelBuffer),
                pixelFormat: CVPixelBufferGetPixelFormatType(pixelBuffer),
                hasIOSurface: CVPixelBufferGetIOSurface(pixelBuffer) != nil)
        else {
            source.store.counters.dropped += 1
            return
        }
        var format: CMVideoFormatDescription?
        let status = CMVideoFormatDescriptionCreateForImageBuffer(
            allocator: kCFAllocatorDefault, imageBuffer: pixelBuffer, formatDescriptionOut: &format)
        guard status == noErr, let format else {
            source.store.counters.dropped += 1
            return
        }
        source.store.frame = FedFrame(
            pixelBuffer: pixelBuffer, format: format, arrival: StreamSource.staleClockNow(),
            enqueued: HostTime.nanoseconds(CMSampleBufferGetPresentationTimeStamp(sample)))
        source.store.counters.received += 1
        let now = HostTime.nanoseconds(CMClockGetTime(CMClockGetHostTimeClock())) ?? 0
        stream.notifyScheduledOutputChanged(
            CMIOExtensionScheduledOutput(sequenceNumber: sequence, hostTimeInNanoseconds: now))
    }
}
