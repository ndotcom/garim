// SPDX-License-Identifier: GPL-3.0-or-later

// The spike's measurement modes: feed a synthetic picture into the Garim
// Camera's sink stream, watch the extension's client-count property, read
// its counters. No camera is opened: the device is found by reading
// properties only, and the one stream ever started is the sink.

import CoreMediaIO
import CoreVideo
import Foundation
import TestPicture

/// Reads and listens on Core Media I/O objects; global scope, main element.
enum CMIO {
    static let system = CMIOObjectID(kCMIOObjectSystemObject)
    /// The extension's custom device properties (DeviceSource).
    static let clientCount = fourCC("gclc")
    static let counters = fourCC("gsta")

    static func fourCC(_ code: StaticString) -> CMIOObjectPropertySelector {
        code.withUTF8Buffer { $0.reduce(0) { $0 << 8 | UInt32($1) } }
    }

    static func address(_ selector: CMIOObjectPropertySelector) -> CMIOObjectPropertyAddress {
        CMIOObjectPropertyAddress(
            mSelector: selector,
            mScope: CMIOObjectPropertyScope(kCMIOObjectPropertyScopeGlobal),
            mElement: CMIOObjectPropertyElement(kCMIOObjectPropertyElementMain))
    }

    static func objectIDs(_ object: CMIOObjectID, _ selector: Int) -> [CMIOObjectID] {
        var address = address(CMIOObjectPropertySelector(selector))
        var size: UInt32 = 0
        guard CMIOObjectGetPropertyDataSize(object, &address, 0, nil, &size) == noErr, size > 0
        else { return [] }
        let stride = MemoryLayout<CMIOObjectID>.stride
        var ids = [CMIOObjectID](repeating: 0, count: Int(size) / stride)
        var used: UInt32 = 0
        guard CMIOObjectGetPropertyData(object, &address, 0, nil, size, &used, &ids) == noErr
        else { return [] }
        return Array(ids.prefix(Int(used) / stride))
    }

    static func uint32(_ object: CMIOObjectID, _ selector: Int) -> UInt32? {
        var address = address(CMIOObjectPropertySelector(selector))
        var value: UInt32 = 0
        var used: UInt32 = 0
        let size = UInt32(MemoryLayout<UInt32>.size)
        guard CMIOObjectGetPropertyData(object, &address, 0, nil, size, &used, &value) == noErr
        else { return nil }
        return value
    }

    /// A CFString property. Ownership: the call returns the string at +1;
    /// `takeRetainedValue` hands that reference to ARC, which releases it.
    static func string(_ object: CMIOObjectID, _ selector: CMIOObjectPropertySelector) -> String? {
        var address = address(selector)
        guard CMIOObjectHasProperty(object, &address) else { return nil }
        var value: Unmanaged<CFString>?
        var used: UInt32 = 0
        let size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
        guard CMIOObjectGetPropertyData(object, &address, 0, nil, size, &used, &value) == noErr
        else { return nil }
        return value?.takeRetainedValue() as String?
    }

    /// The Garim Camera device: the one whose UID is the extension's fixed
    /// device ID (compared as UUIDs, as OBS's plugin-main.mm L395-402). The
    /// device list fills in asynchronously in a new process (lensbar
    /// VirtualCameraMonitor.swift L48-49; FastBG looks again for 8 s,
    /// App/VirtualCamera.swift L73-88), so it is read again for 2 s before
    /// giving up. Reads properties only.
    static func garimDevice() -> CMIODeviceID? {
        let deadline = Date().addingTimeInterval(2)
        repeat {
            let found = objectIDs(system, kCMIOHardwarePropertyDevices).first {
                string($0, CMIOObjectPropertySelector(kCMIODevicePropertyDeviceUID))
                    .flatMap(UUID.init(uuidString:)) == CameraIdentity.deviceID
            }
            if let found { return found }
            RunLoop.current.run(until: Date().addingTimeInterval(0.1))
        } while Date() < deadline
        return nil
    }

    /// The device's sink, by `kCMIOStreamPropertyDirection` 0 (output; 1 is
    /// the input stream applications read, CMIOHardwareStream.h L247), as
    /// FastBG (App/VirtualCamera.swift L221-223), not by position.
    static func sinkStream(of device: CMIODeviceID) -> CMIOStreamID? {
        objectIDs(device, kCMIODevicePropertyStreams).first {
            uint32($0, kCMIOStreamPropertyDirection) == 0
        }
    }

    static func requireDevice() -> CMIODeviceID {
        guard let device = garimDevice() else {
            report("no Garim Camera device (extension not installed, not approved, or restarting)")
            finish(.deviceNotFound)
        }
        return device
    }
}

func wallClock() -> String {
    Date().formatted(.iso8601.time(includingFractionalSeconds: true))
}

func monotonicMs() -> Double {
    Double(clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW)) / 1_000_000
}

/// `--read-counters`: prints the extension's `gsta` JSON on stdout.
func readCounters() -> Never {
    let device = CMIO.requireDevice()
    guard let counters = CMIO.string(device, CMIO.counters) else {
        report("the device has no readable counters property")
        finish(.callFailed)
    }
    print(counters)
    finish(.completed)
}

/// `--watch-clients`: prints each `gclc` change the listener delivers, with
/// the time since the previous change, and once a second polls the value
/// and says so when the poll saw a change the listener missed (lensbar
/// keeps a 5 s poll as a backstop, VirtualCameraMonitor.swift L24, L58).
func watchClients(seconds: Int?) -> Never {
    let device = CMIO.requireDevice()
    var last = CMIO.string(device, CMIO.clientCount)
    var lastChange = monotonicMs()
    print("\(wallClock()) clients \(last ?? "unreadable") (initial)")
    func check(_ via: String) {
        let value = CMIO.string(device, CMIO.clientCount)
        guard value != last else { return }
        let now = monotonicMs()
        print(
            "\(wallClock()) clients \(value ?? "unreadable") via \(via), "
                + String(format: "%.1f ms after the previous change", now - lastChange))
        last = value
        lastChange = now
    }
    var address = CMIO.address(CMIO.clientCount)
    let status = CMIOObjectAddPropertyListenerBlock(device, &address, .main) { _, _ in
        check("listener")
    }
    guard status == noErr else {
        report("CMIOObjectAddPropertyListenerBlock failed: \(status)")
        finish(.callFailed)
    }
    Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { _ in
        check("poll (the listener missed it)")
    }
    if let seconds {
        Timer.scheduledTimer(withTimeInterval: TimeInterval(seconds), repeats: false) { _ in
            finish(.completed)
        }
    }
    RunLoop.main.run()
    finish(.failed)
}

struct FeedOptions {
    /// Timer ticks to run, then stop; nil runs until SIGINT.
    var frames: Int?
    /// Ticks after which nothing more is enqueued; the process stays alive.
    var stallAfter: Int?
    /// Alternates 640x480 BGRA and 1280x720 420v buffers, which the
    /// extension must drop.
    var wrongBuffer = false
}

/// `--feed`: starts the sink stream and enqueues the fed picture at 30 Hz.
/// Each Core Media I/O call is announced first, so a kill by the system
/// shows where it happened.
final class Feeder {
    private let options: FeedOptions
    private let device: CMIODeviceID
    private let sink: CMIOStreamID
    private let queue: CMSimpleQueue
    private let pools: [CVPixelBufferPool]
    private var ticks = 0
    private var sent = 0
    private var droppedFull = 0
    private var enqueueFailed = 0
    private var otherFailures = 0
    private var timer: DispatchSourceTimer?
    private var interrupt: DispatchSourceSignal?

    init(options: FeedOptions) {
        self.options = options
        device = CMIO.requireDevice()
        guard let sink = CMIO.sinkStream(of: device) else {
            report("the Garim Camera device has no sink stream")
            finish(.deviceNotFound)
        }
        self.sink = sink
        pools = Self.makePools(wrongBuffer: options.wrongBuffer)
        report("CMIOStreamCopyBufferQueue(stream \(sink))")
        var copied: Unmanaged<CMSimpleQueue>?
        let status = CMIOStreamCopyBufferQueue(sink, { _, _, _ in }, nil, &copied)
        guard status == noErr, let copied else {
            report("CMIOStreamCopyBufferQueue failed: \(status)")
            finish(.callFailed)
        }
        // Ownership: a Copy function returns the queue at +1 (the header:
        // "the client will need to release the queue"); takeRetainedValue
        // gives that reference to ARC, which releases it with this object.
        queue = copied.takeRetainedValue()
    }

    private static func makePools(wrongBuffer: Bool) -> [CVPixelBufferPool] {
        let shapes: [(Int, Int, OSType)] =
            wrongBuffer
            ? [
                (640, 480, kCVPixelFormatType_32BGRA),
                (1280, 720, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange),
            ]
            : [(1280, 720, kCVPixelFormatType_32BGRA)]
        return shapes.map { width, height, format in
            let attributes =
                [
                    kCVPixelBufferWidthKey: width,
                    kCVPixelBufferHeightKey: height,
                    kCVPixelBufferPixelFormatTypeKey: format,
                    kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary,
                ] as CFDictionary
            var pool: CVPixelBufferPool?
            let status = CVPixelBufferPoolCreate(kCFAllocatorDefault, nil, attributes, &pool)
            guard status == kCVReturnSuccess, let pool else {
                report("CVPixelBufferPoolCreate failed: \(status)")
                finish(.callFailed)
            }
            return pool
        }
    }

    func run() -> Never {
        report("CMIODeviceStartStream(device \(device), stream \(sink))")
        let status = CMIODeviceStartStream(device, sink)
        guard status == noErr else {
            report("CMIODeviceStartStream failed: \(status)")
            finish(.callFailed)
        }
        report("feeding; queue capacity \(CMSimpleQueueGetCapacity(queue))")
        signal(SIGINT, SIG_IGN)
        let interrupt = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
        interrupt.setEventHandler { [self] in stop() }
        interrupt.resume()
        self.interrupt = interrupt
        let timer = DispatchSource.makeTimerSource(flags: .strict, queue: .main)
        timer.schedule(
            deadline: .now(), repeating: .nanoseconds(33_333_333), leeway: .nanoseconds(0))
        timer.setEventHandler { [self] in tick() }
        timer.resume()
        self.timer = timer
        dispatchMain()
    }

    private func tick() {
        if let frames = options.frames, ticks >= frames { stop() }
        let number = ticks
        ticks += 1
        if let stallAfter = options.stallAfter, number >= stallAfter { return }
        // A full queue: drop the new frame rather than wait (FastBG
        // App/VirtualCamera.swift L155-167; ldenoue ViewController.swift L290).
        guard CMSimpleQueueGetCount(queue) < CMSimpleQueueGetCapacity(queue) else {
            droppedFull += 1
            return
        }
        guard let sample = makeSample(frameNumber: UInt64(number)) else {
            otherFailures += 1
            return
        }
        // Ownership: passRetained adds the reference the queue holds. Once
        // enqueued, Core Media I/O takes the element and releases it after
        // the extension consumed it; on failure it is released here.
        let element = Unmanaged.passRetained(sample)
        if CMSimpleQueueEnqueue(queue, element: element.toOpaque()) == noErr {
            sent += 1
        } else {
            element.release()
            enqueueFailed += 1
        }
    }

    private func makeSample(frameNumber: UInt64) -> CMSampleBuffer? {
        let pool = pools[Int(frameNumber % UInt64(pools.count))]
        var buffer: CVPixelBuffer?
        guard
            CVPixelBufferPoolCreatePixelBuffer(kCFAllocatorDefault, pool, &buffer)
                == kCVReturnSuccess,
            let buffer, options.wrongBuffer || draw(into: buffer, frameNumber: frameNumber)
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
        guard
            CMSampleBufferCreateReadyWithImageBuffer(
                allocator: kCFAllocatorDefault, imageBuffer: buffer, formatDescription: format,
                sampleTiming: &timing, sampleBufferOut: &sample) == noErr
        else { return nil }
        return sample
    }

    private func draw(into buffer: CVPixelBuffer, frameNumber: UInt64) -> Bool {
        guard CVPixelBufferLockBaseAddress(buffer, []) == kCVReturnSuccess else { return false }
        defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
        guard let base = CVPixelBufferGetBaseAddress(buffer) else { return false }
        return FedPicture.draw(
            into: base, bytesPerRow: CVPixelBufferGetBytesPerRow(buffer),
            width: CVPixelBufferGetWidth(buffer), height: CVPixelBufferGetHeight(buffer),
            frameNumber: frameNumber, wallClockMs: UInt64(Date().timeIntervalSince1970 * 1000))
    }

    private func stop() -> Never {
        timer?.cancel()
        report("CMIODeviceStopStream(device \(device), stream \(sink))")
        let status = CMIODeviceStopStream(device, sink)
        // Ownership: elements still queued were never taken by Core Media
        // I/O, so the reference passRetained added is released here
        // (FastBG App/VirtualCamera.swift L139-153).
        while let element = CMSimpleQueueDequeue(queue) {
            Unmanaged<CMSampleBuffer>.fromOpaque(element).release()
        }
        report(
            "ticks \(ticks), sent \(sent), dropped (queue full) \(droppedFull), "
                + "enqueue failed \(enqueueFailed), other failures \(otherFailures), "
                + "queue capacity \(CMSimpleQueueGetCapacity(queue))")
        guard status == noErr else {
            report("CMIODeviceStopStream failed: \(status)")
            finish(.callFailed)
        }
        finish(.completed)
    }
}
