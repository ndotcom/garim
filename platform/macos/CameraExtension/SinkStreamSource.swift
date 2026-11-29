// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMediaIO
import Foundation
import TestPicture
import os

/// The sink stream a feeder writes into, in the source stream's one format.
/// Accepted buffers become the source's fed frame; anything else is
/// dropped and counted, never read. Any local process may feed it in this
/// spike (FastBG refuses unknown signing ids, Extension/Relay.swift L109,
/// L211; the product needs such a check).
///
/// One consume loop at a time, owned by the newest client authorised for
/// the sink and identified by a session number: a handler from an older
/// session returns without calling again (FastBG `sinkGeneration`, lensbar
/// `sinkSession`).
final class SinkStreamSource: NSObject, CMIOExtensionStreamSource {
    private(set) lazy var stream = CMIOExtensionStream(
        localizedName: "Garim Camera sink", streamID: streamID, direction: .sink,
        clockType: .hostTime, source: self)

    private let streamID: UUID
    private let source: StreamSource
    private let logger = Logger(subsystem: extensionIdentifier, category: "sink")

    // State below is touched only on `source.queue`.
    private var newestClient: CMIOExtensionClient?
    private var loopClient: CMIOExtensionClient?
    private var session = 0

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

    /// Every feeder is let in and recorded. A newer feeder takes over a
    /// running loop, since the framework may not start the stream again for
    /// it (FastBG Extension/Relay.swift L106-120).
    func authorizedToStartStream(for client: CMIOExtensionClient) -> Bool {
        source.queue.async { [self] in
            source.store.counters.addFeeder(signingID: client.signingID, pid: client.pid)
            source.publishCounters()
            newestClient = client
            if let loopClient, loopClient.clientID != client.clientID {
                begin(with: client)
            }
        }
        return true
    }

    func startStream() throws {
        source.queue.async { [self] in
            guard let client = newestClient else {
                logger.error("sink started with no authorised client")
                return
            }
            begin(with: client)
        }
    }

    func stopStream() throws {
        source.queue.async { [self] in end("sink stopped") }
    }

    /// A feeder that quits or is killed sends no stop: its disconnect ends
    /// its loop (FastBG Extension/Relay.swift L122-126).
    func clientDisconnected(_ client: CMIOExtensionClient) {
        source.queue.async { [self] in
            if newestClient?.clientID == client.clientID { newestClient = nil }
            if loopClient?.clientID == client.clientID { end("sink client disconnected") }
        }
    }

    private func begin(with client: CMIOExtensionClient) {
        session &+= 1
        loopClient = client
        logger.notice("sink session \(self.session) for pid \(client.pid)")
        consume(session: session, idleWait: Self.firstIdleWait)
    }

    private func end(_ why: StaticString) {
        guard loopClient != nil else { return }
        session &+= 1
        loopClient = nil
        logger.notice("\(why)")
    }

    private static let firstIdleWait = 0.004
    private static let longestIdleWait = 0.1
    private static let waitAfterFrame = 0.020

    /// One consume in flight. Paced as FastBG's (Extension/Relay.swift
    /// L145-172): after a frame the next call comes 20 ms later (at once if
    /// the framework says more are queued); after an empty call the wait
    /// starts at 4 ms and doubles up to 100 ms. The header says nothing
    /// about which queue the handler runs on, so it hops onto ours.
    private func consume(session: Int, idleWait: Double) {
        guard session == self.session, let client = loopClient else { return }
        stream.consumeSampleBuffer(from: client) { [weak self] sample, sequence, _, hasMore, _ in
            guard let self else { return }
            self.source.queue.async {
                guard session == self.session else { return }
                var wait = idleWait
                var nextIdleWait = min(idleWait * 2, Self.longestIdleWait)
                if let sample {
                    self.accept(sample, sequence: sequence)
                    wait = hasMore ? 0 : Self.waitAfterFrame
                    nextIdleWait = Self.firstIdleWait
                }
                self.source.queue.asyncAfter(deadline: .now() + wait) {
                    self.consume(session: session, idleWait: nextIdleWait)
                }
            }
        }
    }

    /// Takes a consumed buffer as the newest fed frame, or drops it. Reads
    /// only the buffer's attributes, never its pixels, before the check.
    private func accept(_ sample: CMSampleBuffer, sequence: UInt64) {
        defer { source.publishCounters() }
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
            pixelBuffer: pixelBuffer, format: format,
            arrival: clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW),
            enqueued: StreamSource.nanoseconds(CMSampleBufferGetPresentationTimeStamp(sample)))
        source.store.counters.received += 1
        let now = StreamSource.nanoseconds(CMClockGetTime(CMClockGetHostTimeClock())) ?? 0
        stream.notifyScheduledOutputChanged(
            CMIOExtensionScheduledOutput(sequenceNumber: sequence, hostTimeInNanoseconds: now))
    }
}
