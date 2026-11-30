// SPDX-License-Identifier: GPL-3.0-or-later

// The measurement modes of spike S1, part 2: feed the Garim Camera sink,
// watch the client count, read the counters (README.md, "Feed and
// measure"). Only Core Media I/O properties are read to find the device and
// its sink; no stream of any other device is started, and no camera is
// opened. The device lookup and the sink start follow the C API usage of
// OBS's virtual camera output (obsproject/obs-studio@6b658101,
// plugins/mac-virtualcam/src/obs-plugin/plugin-main.mm L370-445), except
// that the sink is chosen by its direction, not by its place in the list.

import CoreMediaIO
import CoreVideo
import Foundation
import TestPicture

struct FeedOptions {
    let frames: Int?
    let stallAfter: Int?
    let wrongBuffer: Bool
}

// MARK: - Core Media I/O property reads

private func globalAddress(_ selector: Int) -> CMIOObjectPropertyAddress {
    CMIOObjectPropertyAddress(
        mSelector: CMIOObjectPropertySelector(selector),
        mScope: CMIOObjectPropertyScope(kCMIOObjectPropertyScopeGlobal),
        mElement: CMIOObjectPropertyElement(kCMIOObjectPropertyElementMain))
}

/// A four-character code such as `gclc`, the selector of a custom property
/// (scope `glob`, element 0, as `DeviceSource` names them).
private func fourCharCode(_ code: String) -> Int {
    code.utf8.reduce(0) { $0 << 8 | Int($1) }
}

private let clientCountSelector = fourCharCode("gclc")
private let countersSelector = fourCharCode("gsta")

/// An array of object IDs (devices, streams); nil when a call fails.
private func readObjectIDs(of object: CMIOObjectID, _ selector: Int) -> [CMIOObjectID]? {
    var address = globalAddress(selector)
    var size: UInt32 = 0
    guard CMIOObjectGetPropertyDataSize(object, &address, 0, nil, &size) == noErr else {
        return nil
    }
    let stride = MemoryLayout<CMIOObjectID>.stride
    var ids = [CMIOObjectID](repeating: 0, count: Int(size) / stride)
    var used: UInt32 = 0
    // The raw pointer is the array's own storage, valid for this call only.
    let status = ids.withUnsafeMutableBytes { bytes in
        CMIOObjectGetPropertyData(
            object, &address, 0, nil, UInt32(bytes.count), &used, bytes.baseAddress)
    }
    guard status == noErr else { return nil }
    // Only the IDs the returned byte count covers.
    ids.removeLast(max(0, ids.count - Int(used) / stride))
    return ids
}

private func readUInt32(of object: CMIOObjectID, _ selector: Int) -> UInt32? {
    var address = globalAddress(selector)
    var value: UInt32 = 0
    var used: UInt32 = 0
    let status = CMIOObjectGetPropertyData(
        object, &address, 0, nil, UInt32(MemoryLayout<UInt32>.size), &used, &value)
    return status == noErr && used == MemoryLayout<UInt32>.size ? value : nil
}

/// A CFString property. `status` is the call's; a call that succeeds with
/// no string, or with another type, gives nil and `noErr`.
private func readString(of object: CMIOObjectID, _ selector: Int) -> (
    value: String?, status: OSStatus
) {
    var address = globalAddress(selector)
    var value: Unmanaged<CFTypeRef>?
    var used: UInt32 = 0
    let status = CMIOObjectGetPropertyData(
        object, &address, 0, nil, UInt32(MemoryLayout<Unmanaged<CFTypeRef>?>.size), &used, &value)
    guard status == noErr, let value else { return (nil, status) }
    // The caller owns the returned CFObject (CMIOHardwareDevice.h,
    // kCMIODevicePropertyDeviceUID; OBS releases it, plugin-main.mm
    // L401-409): `takeRetainedValue` hands that reference to ARC, which
    // releases it when `copied` goes out of scope.
    let copied = value.takeRetainedValue()
    guard CFGetTypeID(copied) == CFStringGetTypeID() else { return (nil, noErr) }
    return (copied as? String, noErr)
}

private func failCall(_ call: String, _ status: OSStatus) -> Never {
    report("\(call) failed with status \(status)")
    finish(.callFailed)
}

// MARK: - Finding the device and its sink

private func garimCameraIfListed() -> CMIODeviceID? {
    guard
        let devices = readObjectIDs(
            of: CMIOObjectID(kCMIOObjectSystemObject), kCMIOHardwarePropertyDevices)
    else { return nil }
    return devices.first { device in
        readString(of: device, kCMIODevicePropertyDeviceUID).value
            .flatMap(UUID.init(uuidString:)) == CameraIdentity.deviceID
    }
}

/// Garim Camera by its fixed UID, or exit 69. A process that has just
/// started can see the device list fill in late, so the lookup is repeated
/// for up to 2 s.
private func findGarimCamera() -> CMIODeviceID {
    report("listing Core Media I/O devices and reading their UIDs")
    let deadline = Date(timeIntervalSinceNow: 2)
    while true {
        if let device = garimCameraIfListed() { return device }
        guard Date() < deadline else { break }
        // Serve the run loop in case Core Media I/O posts there; with no
        // input source it returns at once, so sleep instead.
        if !RunLoop.current.run(mode: .default, before: Date(timeIntervalSinceNow: 0.1)) {
            Thread.sleep(forTimeInterval: 0.1)
        }
    }
    report(
        "no Garim Camera device (UID \(CameraIdentity.deviceID.uuidString)); is the extension installed?"
    )
    finish(.deviceNotFound)
}

/// The device's stream whose direction is 0, output (CMIOHardwareStream.h,
/// kCMIOStreamPropertyDirection), or exit 69. Stream order is not used.
private func findSink(of device: CMIODeviceID) -> CMIOStreamID {
    report("reading the device's streams and their directions")
    let streams = readObjectIDs(of: device, kCMIODevicePropertyStreams) ?? []
    guard let sink = streams.first(where: { readUInt32(of: $0, kCMIOStreamPropertyDirection) == 0 })
    else {
        report("Garim Camera is listed, but none of its streams takes frames (direction output)")
        finish(.deviceNotFound)
    }
    return sink
}

// MARK: - Feeding

/// The buffers the feeder sends: the one the extension takes, and the two
/// `--wrong-buffer` sends, which it must drop.
private enum BufferKind: CaseIterable {
    case fed
    case smallBGRA
    case otherFormat

    var size: (width: Int, height: Int) {
        self == .smallBGRA ? (640, 480) : (BufferCheck.width, BufferCheck.height)
    }

    var pixelFormat: OSType {
        self == .otherFormat
            ? kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange : kCVPixelFormatType_32BGRA
    }
}

final class Feeder {
    private let options: FeedOptions
    private var ticks = 0
    private var sent = 0
    private var droppedFull = 0
    private var failedEnqueues = 0
    private var stallReported = false
    private var ended = false
    // Set once in `run`, before the timer starts.
    private var device = CMIODeviceID(0)
    private var sink = CMIOStreamID(0)
    private var queue: CMSimpleQueue?
    private var pools: [BufferKind: CVPixelBufferPool] = [:]
    /// Kept so the timer and the signal sources stay alive until exit.
    private var sources: [DispatchSourceProtocol] = []

    init(options: FeedOptions) {
        self.options = options
    }

    /// Feeds until `--frames` ticks have passed or SIGINT/SIGTERM, then
    /// stops the stream, prints the summary and exits.
    func run() -> Never {
        device = findGarimCamera()
        sink = findSink(of: device)
        let kinds: [BufferKind] = options.wrongBuffer ? [.smallBGRA, .otherFormat] : [.fed]
        for kind in kinds { pools[kind] = makePool(kind) }
        queue = copyBufferQueue(of: sink)
        report("starting the sink stream (CMIODeviceStartStream)")
        let status = CMIODeviceStartStream(device, sink)
        guard status == noErr else { failCall("CMIODeviceStartStream", status) }
        if let queue {
            report("sink running; queue capacity \(CMSimpleQueueGetCapacity(queue)) samples")
        }
        startTimer()
        for signalNumber in [SIGINT, SIGTERM] { handle(signalNumber) }
        // Held until exit, so the system does not throttle the 30 Hz feed
        // and skew the measured delays.
        let activity = ProcessInfo.processInfo.beginActivity(
            options: [.userInitiated, .latencyCritical], reason: "feeding Garim Camera")
        withExtendedLifetime(activity) { dispatchMain() }
    }

    private func makePool(_ kind: BufferKind) -> CVPixelBufferPool {
        let attributes =
            [
                kCVPixelBufferWidthKey: kind.size.width,
                kCVPixelBufferHeightKey: kind.size.height,
                kCVPixelBufferPixelFormatTypeKey: kind.pixelFormat,
                kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary,
            ] as CFDictionary
        var pool: CVPixelBufferPool?
        let status = CVPixelBufferPoolCreate(kCFAllocatorDefault, nil, attributes, &pool)
        guard status == kCVReturnSuccess, let pool else {
            failCall("CVPixelBufferPoolCreate", status)
        }
        return pool
    }

    private func copyBufferQueue(of sink: CMIOStreamID) -> CMSimpleQueue {
        report("copying the sink's buffer queue (CMIOStreamCopyBufferQueue)")
        var copied: Unmanaged<CMSimpleQueue>?
        // An empty queue-altered proc, as OBS registers (plugin-main.mm
        // L431-433); no refCon, so no object is lent to the stream.
        let status = CMIOStreamCopyBufferQueue(sink, { _, _, _ in }, nil, &copied)
        // The caller owns the returned queue (CMIOHardwareStream.h):
        // `takeRetainedValue` hands that reference to ARC; `self.queue`
        // keeps it until the process exits.
        guard status == noErr, let queue = copied?.takeRetainedValue() else {
            failCall("CMIOStreamCopyBufferQueue", status)
        }
        return queue
    }

    private func startTimer() {
        let timer = DispatchSource.makeTimerSource(flags: .strict, queue: .main)
        timer.schedule(
            deadline: .now(), repeating: .nanoseconds(1_000_000_000 / 30), leeway: .nanoseconds(0))
        // Strong: the caller holds the feeder only for `run`, which never
        // returns; the process exits with the feeder alive.
        timer.setEventHandler { self.tick() }
        sources.append(timer)
        timer.resume()
    }

    private func handle(_ signalNumber: Int32) {
        signal(signalNumber, SIG_IGN)
        let source = DispatchSource.makeSignalSource(signal: signalNumber, queue: .main)
        source.setEventHandler { self.end() }
        sources.append(source)
        source.resume()
    }

    private func tick() {
        guard !ended else { return }
        ticks += 1
        if let stallAfter = options.stallAfter, ticks > stallAfter {
            if !stallReported {
                report("stalled after \(stallAfter) ticks; staying alive without enqueueing")
                stallReported = true
            }
        } else {
            enqueueFrame()
        }
        if let frames = options.frames, ticks >= frames { end() }
    }

    private func enqueueFrame() {
        guard let queue else { return }
        if CMSimpleQueueGetCount(queue) >= CMSimpleQueueGetCapacity(queue) {
            droppedFull += 1
            return
        }
        let kind: BufferKind =
            options.wrongBuffer ? (ticks % 2 == 1 ? .smallBGRA : .otherFormat) : .fed
        guard let sample = makeSample(kind) else {
            report("tick \(ticks): no sample buffer could be made")
            return
        }
        // The queue holds this +1 reference from here on: the side that
        // dequeues it (the extension's framework, or `drain`) releases it.
        let element = Unmanaged.passRetained(sample).toOpaque()
        if CMSimpleQueueEnqueue(queue, element: element) == noErr {
            sent += 1
        } else {
            // Refused: the reference passed above was not taken; release it.
            Unmanaged<CMSampleBuffer>.fromOpaque(element).release()
            failedEnqueues += 1
        }
    }

    /// A sample stamped with the host clock now. Only `.fed` buffers are
    /// drawn into; the wrong buffers are sent as the pool gives them.
    private func makeSample(_ kind: BufferKind) -> CMSampleBuffer? {
        guard let pool = pools[kind] else { return nil }
        var made: CVPixelBuffer?
        guard
            CVPixelBufferPoolCreatePixelBuffer(kCFAllocatorDefault, pool, &made)
                == kCVReturnSuccess,
            let buffer = made, kind != .fed || draw(into: buffer)
        else { return nil }
        var format: CMVideoFormatDescription?
        guard
            CMVideoFormatDescriptionCreateForImageBuffer(
                allocator: kCFAllocatorDefault, imageBuffer: buffer, formatDescriptionOut: &format)
                == noErr, let format
        else { return nil }
        var timing = CMSampleTimingInfo(
            duration: CMTime(value: 1, timescale: 30),
            presentationTimeStamp: CMClockGetTime(CMClockGetHostTimeClock()),
            decodeTimeStamp: .invalid)
        var sample: CMSampleBuffer?
        let status = CMSampleBufferCreateForImageBuffer(
            allocator: kCFAllocatorDefault, imageBuffer: buffer, dataReady: true,
            makeDataReadyCallback: nil, refcon: nil, formatDescription: format,
            sampleTiming: &timing, sampleBufferOut: &sample)
        return status == noErr ? sample : nil
    }

    private func draw(into buffer: CVPixelBuffer) -> Bool {
        guard CVPixelBufferLockBaseAddress(buffer, []) == kCVReturnSuccess else { return false }
        defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
        // The base address belongs to the locked buffer and is used only
        // until the unlock above.
        guard let base = CVPixelBufferGetBaseAddress(buffer) else { return false }
        return FedPicture.draw(
            into: base, bytesPerRow: CVPixelBufferGetBytesPerRow(buffer),
            width: CVPixelBufferGetWidth(buffer), height: CVPixelBufferGetHeight(buffer),
            frameNumber: UInt64(ticks),
            wallClockMs: clock_gettime_nsec_np(CLOCK_REALTIME) / 1_000_000)
    }

    /// Stops the stream, releases what is left in the queue, prints the
    /// summary and exits: 0, or 70 when the stop failed.
    private func end() {
        guard !ended else { return }
        ended = true
        report("stopping the sink stream (CMIODeviceStopStream)")
        let status = CMIODeviceStopStream(device, sink)
        let left = drain()
        let capacity = queue.map { Int(CMSimpleQueueGetCapacity($0)) } ?? 0
        report(
            "ticks \(ticks), sent \(sent), dropped (queue full) \(droppedFull), "
                + "failed enqueues \(failedEnqueues), left in queue \(left), queue capacity \(capacity)"
        )
        guard status == noErr else { failCall("CMIODeviceStopStream", status) }
        finish(.completed)
    }

    /// Releases the samples the extension did not take; returns their number.
    private func drain() -> Int {
        guard let queue else { return 0 }
        var left = 0
        while let element = CMSimpleQueueDequeue(queue) {
            // Each element is the +1 reference `enqueueFrame` passed in.
            Unmanaged<CMSampleBuffer>.fromOpaque(element).release()
            left += 1
        }
        return left
    }
}

// MARK: - Watching the client count

/// Prints each new `gclc` value the listener reports, with the time since
/// the previous change, and a poll line only for a value the listener has
/// not reported. Runs on the main queue only.
private final class ClientCountWatch {
    private let device: CMIODeviceID
    private var reported: String
    private var lastChange = DispatchTime.now()
    private var polledUnreported: String?
    private let wallClock: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withFullTime, .withFractionalSeconds]
        return formatter
    }()

    init(device: CMIODeviceID, initial: String) {
        self.device = device
        reported = initial
        report("clients \(initial) at start, \(wallClock.string(from: Date()))")
    }

    func listenerFired() {
        guard let value = readString(of: device, clientCountSelector).value else {
            report("the listener fired but gclc could not be read")
            return
        }
        guard value != reported else { return }
        let now = DispatchTime.now()
        let milliseconds = (now.uptimeNanoseconds - lastChange.uptimeNanoseconds) / 1_000_000
        report(
            "clients \(value) (\(milliseconds) ms after the previous change), "
                + wallClock.string(from: Date()))
        reported = value
        lastChange = now
        polledUnreported = nil
    }

    func poll() {
        guard let value = readString(of: device, clientCountSelector).value,
            value != reported, value != polledUnreported
        else { return }
        report(
            "poll: clients \(value), not reported by the listener, \(wallClock.string(from: Date()))"
        )
        polledUnreported = value
    }
}

func watchClients(seconds: Int?) -> Never {
    let device = findGarimCamera()
    report("reading gclc")
    let (initial, status) = readString(of: device, clientCountSelector)
    guard let initial else { failCall("reading gclc", status) }
    let watch = ClientCountWatch(device: device, initial: initial)
    var address = globalAddress(clientCountSelector)
    report("adding a listener for gclc (CMIOObjectAddPropertyListenerBlock)")
    // The block keeps `watch` alive for the life of the process; the
    // listener is never removed because the process ends with it.
    let added = CMIOObjectAddPropertyListenerBlock(device, &address, .main) { _, _ in
        watch.listenerFired()
    }
    guard added == noErr else { failCall("CMIOObjectAddPropertyListenerBlock", added) }
    let poller = DispatchSource.makeTimerSource(queue: .main)
    poller.schedule(deadline: .now() + 1, repeating: 1)
    poller.setEventHandler { watch.poll() }
    poller.resume()
    if let seconds {
        DispatchQueue.main.asyncAfter(deadline: .now() + .seconds(seconds)) {
            finish(.completed)
        }
    }
    withExtendedLifetime(poller) { dispatchMain() }
}

// MARK: - Reading the counters

/// Prints `gsta` (JSON) on stdout, so that it can be piped.
func readCounters() -> Never {
    let device = findGarimCamera()
    report("reading gsta")
    let (counters, status) = readString(of: device, countersSelector)
    guard let counters else { failCall("reading gsta", status) }
    print(counters)
    finish(.completed)
}
