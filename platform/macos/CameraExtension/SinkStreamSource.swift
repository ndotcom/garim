// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMediaIO
import Foundation
import TestPicture
import os

/// A sink client, the same client while its `clientID` is the same.
struct SinkClient: Equatable {
    let client: CMIOExtensionClient

    static func == (left: SinkClient, right: SinkClient) -> Bool {
        left.client.clientID == right.client.clientID
    }
}

/// The sink stream a feeder writes into, in the source stream's one format.
/// The newest authorised client owns the taking of frames (`SinkOwnership`);
/// requests are paced by `SinkWait`. Each sample is checked with
/// `BufferCheck` before anything else uses it, and an accepted one becomes the
/// store's newest frame, which the source stream shows while it is fresh.
/// All state, and the store it shares with the source stream, is touched
/// only on `source.queue`; the framework's callbacks hop onto it.
final class SinkStreamSource: NSObject, CMIOExtensionStreamSource {
    private(set) lazy var stream = CMIOExtensionStream(
        localizedName: "Garim Camera sink", streamID: streamID, direction: .sink,
        clockType: .hostTime, source: self)

    private let streamID: UUID
    /// Strong: the device owns both sources and outlives them together.
    private let source: StreamSource
    private let logger = Logger(subsystem: extensionIdentifier, category: "sink")
    private let frameInterval = HostTime.nanoseconds(StreamSource.frameDuration) ?? 33_333_333

    // State below is touched only on `source.queue`.
    private var ownership = SinkOwnership<SinkClient>()
    private var wait = SinkWait()
    /// Its baseline is taken once here and moved on by every completed
    /// request, never reset when a session begins (`AfterSleepGate`).
    private var sleepGate = AfterSleepGate(offset: SinkStreamSource.sleepOffsetNow())

    init(streamID: UUID, source: StreamSource) {
        self.streamID = streamID
        self.source = source
        super.init()
    }

    var formats: [CMIOExtensionStreamFormat] { [source.streamFormat] }

    /// The properties a sink declares, as OBS's sink does
    /// (obsproject/obs-studio@6b658101, plugins/mac-virtualcam/src/
    /// camera-extension/OBSCameraStreamSink.swift L48-80).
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
        if properties.contains(.streamActiveFormatIndex) { streamProperties.activeFormatIndex = 0 }
        if properties.contains(.streamFrameDuration) {
            streamProperties.frameDuration = StreamSource.frameDuration
        }
        if properties.contains(.streamSinkBufferQueueSize) {
            streamProperties.sinkBufferQueueSize = 1
        }
        if properties.contains(.streamSinkBuffersRequiredForStartup) {
            streamProperties.sinkBuffersRequiredForStartup = 1
        }
        if properties.contains(.streamSinkBufferUnderrunCount) {
            streamProperties.sinkBufferUnderrunCount = 0
        }
        // 0: more data is (or will be) available (CMIOExtensionProperties.h).
        if properties.contains(.streamSinkEndOfData) { streamProperties.sinkEndOfData = 0 }
        return streamProperties
    }

    /// One format, no settable property: requests are ignored.
    func setStreamProperties(_ streamProperties: CMIOExtensionStreamProperties) throws {}

    /// Any client may feed in this spike.
    func authorizedToStartStream(for client: CMIOExtensionClient) -> Bool {
        // `signingID` exists from macOS 13; before it the feeder is counted
        // without one.
        let signingID: String? = if #available(macOS 13.0, *) { client.signingID } else { nil }
        let pid = client.pid
        source.queue.async { [weak self] in
            guard let self else { return }
            self.source.store.counters.addFeeder(signingID: signingID, pid: pid)
            self.source.publishCounters()
            if let session = self.ownership.authorize(SinkClient(client: client)) {
                self.begin(session, reason: "a newer feeder took over")
            }
        }
        return true
    }

    func startStream() throws {
        // Read here, on the framework's thread; the list is atomic and copied.
        let fallback = stream.streamingClients.first.map(SinkClient.init(client:))
        source.queue.async { [weak self] in
            guard let self else { return }
            guard self.ownership.authorized != nil || fallback != nil else {
                self.logger.error(
                    "sink start ignored: no client is authorised or streaming into it")
                return
            }
            guard let session = self.ownership.start(fallback: fallback) else { return }
            self.begin(session, reason: "the sink started")
        }
    }

    func stopStream() throws {
        source.queue.async { [weak self] in
            guard let self else { return }
            let ended = self.ownership.session
            self.ownership.stop()
            if let ended {
                self.logger.notice("sink session of pid \(ended.owner.client.pid) ended: stopped")
            }
        }
    }

    /// From the provider's queue: the owner's departure ends its session,
    /// and a session begins for a client that is still streaming into the
    /// sink, if there is one (`SinkOwnership.disconnected`).
    func clientDisconnected(_ client: CMIOExtensionClient) {
        // Read here; the list is atomic and copied.
        let stillStreaming = stream.streamingClients.map(SinkClient.init(client:))
        source.queue.async { [weak self] in
            guard let self else { return }
            let ended = self.ownership.session
            let next = self.ownership.disconnected(
                SinkClient(client: client), stillStreaming: stillStreaming)
            if let ended, !self.ownership.isCurrent(ended) {
                self.logger.notice("sink session of pid \(ended.owner.client.pid) ended: it left")
            }
            if let next { self.begin(next, reason: "the feeder left; another one still streams") }
        }
    }

    /// On `source.queue`.
    private func begin(_ session: SinkSession<SinkClient>, reason: String) {
        logger.notice(
            "sink session of pid \(session.owner.client.pid) began: \(reason, privacy: .public)")
        wait = SinkWait()
        request(for: session)
    }

    /// On `source.queue`. The handler only hops back; the session check
    /// there makes a handler of an ended session do nothing.
    private func request(for session: SinkSession<SinkClient>) {
        guard ownership.isCurrent(session) else { return }
        stream.consumeSampleBuffer(from: session.owner.client) {
            [weak self] sample, sequenceNumber, _, moreWaiting, _ in
            guard let self else { return }
            self.source.queue.async { [weak self] in
                self?.completed(
                    session, sample: sample, sequenceNumber: sequenceNumber,
                    moreWaiting: moreWaiting)
            }
        }
    }

    /// On `source.queue`.
    private func completed(
        _ session: SinkSession<SinkClient>, sample: CMSampleBuffer?, sequenceNumber: UInt64,
        moreWaiting: Bool
    ) {
        guard ownership.isCurrent(session) else {
            if sample != nil {
                source.store.counters.droppedEndedSession += 1
                source.publishCounters()
            }
            return
        }
        let slept = sleepGate.drops(
            at: Self.sleepOffsetNow(), frameInterval: frameInterval, delivered: sample != nil)
        if let sample {
            take(sample, slept: slept)
            reportConsumed(sequenceNumber)
        } else if let next = ownership.emptyAnswer(
            for: session, stillStreaming: stream.streamingClients.map(SinkClient.init(client:)))
        {
            return begin(next, reason: "the owner no longer streams; another client does")
        }
        let delay = wait.next(delivered: sample != nil, moreWaiting: moreWaiting)
        guard delay > 0 else { return request(for: session) }
        source.queue.asyncAfter(deadline: .now() + .nanoseconds(Int(clamping: delay))) {
            [weak self] in self?.request(for: session)
        }
    }

    /// Tells the feeder its buffer was taken, with the host time now, as
    /// OBS's extension does after each consumed sample
    /// (obsproject/obs-studio@6b658101, plugins/mac-virtualcam/src/
    /// camera-extension/OBSCameraDeviceSource.swift L249-268). Every
    /// delivered sample is reported, also one that was dropped.
    private func reportConsumed(_ sequenceNumber: UInt64) {
        let now = HostTime.nanoseconds(CMClockGetTime(CMClockGetHostTimeClock())) ?? 0
        stream.notifyScheduledOutputChanged(
            CMIOExtensionScheduledOutput(sequenceNumber: sequenceNumber, hostTimeInNanoseconds: now)
        )
    }

    /// On `source.queue`. Reads the sample's attributes only (its buffer's
    /// size, pixel format, IOSurface backing, format match and the
    /// presentation time), not its pixels. The one read of a fed frame's
    /// pixels is the source stream's: on each send it decodes the frame
    /// number's block code for the `resends` and `changedWhileHeld`
    /// counters. Nothing read is logged.
    private func take(_ sample: CMSampleBuffer, slept: Bool) {
        defer { source.publishCounters() }
        if slept {
            source.store.counters.droppedAfterSleep += 1
            return
        }
        // The stream's own format description, which the buffer was checked
        // to match; the feeder's description is not trusted.
        guard let buffer = CMSampleBufferGetImageBuffer(sample),
            BufferCheck.accepts(buffer, streamFormat: source.streamFormat.formatDescription)
        else {
            source.store.counters.dropped += 1
            return
        }
        let presented = HostTime.nanoseconds(CMSampleBufferGetPresentationTimeStamp(sample))
        let verdict = FedAge.judge(
            arrival: StreamSource.staleClockNow(),
            hostNow: HostTime.nanoseconds(CMClockGetTime(CMClockGetHostTimeClock())) ?? 0,
            presented: presented, timeout: FramePolicy.timeout)
        switch verdict {
        case .badTimestamp:
            source.store.counters.delay.countBadTimestamp()
        case .tooOld:
            source.store.counters.droppedQueuedTooLong += 1
        case .keep(let showableFrom):
            source.store.frame = FedFrame(
                pixelBuffer: buffer, format: source.streamFormat.formatDescription,
                arrival: showableFrom, enqueued: presented)
            source.store.counters.received += 1
        }
    }

    private static func sleepOffsetNow() -> UInt64 {
        SleepCheck.offset(
            monotonic: clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW),
            uptime: clock_gettime_nsec_np(CLOCK_UPTIME_RAW))
    }
}
