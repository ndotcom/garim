// SPDX-License-Identifier: GPL-3.0-or-later

// The spike's measurement modes: feed a synthetic picture into the Garim
// Camera's sink stream, watch the extension's client-count property, read
// its counters. No camera is opened: the device is found by reading
// properties only, and the one stream ever started is the sink.

import CoreMediaIO
import CoreVideo
import Foundation
import TestPicture

/// Reads Core Media I/O properties; global scope, main element.
enum CMIO {
    static let system = CMIOObjectID(kCMIOObjectSystemObject)
    /// The extension's custom device properties (DeviceSource), as their
    /// four-character codes.
    static let clientCount: CMIOObjectPropertySelector = 0x6763_6C63  // 'gclc'
    static let counters: CMIOObjectPropertySelector = 0x6773_7461  // 'gsta'

    static func address(_ selector: CMIOObjectPropertySelector) -> CMIOObjectPropertyAddress {
        CMIOObjectPropertyAddress(
            mSelector: selector,
            mScope: CMIOObjectPropertyScope(kCMIOObjectPropertyScopeGlobal),
            mElement: CMIOObjectPropertyElement(kCMIOObjectPropertyElementMain))
    }

    /// A property's value as elements of `T`: `count` of them, or as many as
    /// the property's data size holds when `count` is nil. Nil when the
    /// object lacks the property or a call fails.
    private static func read<T>(
        _ object: CMIOObjectID, _ selector: CMIOObjectPropertySelector, as filler: T,
        count: Int? = 1
    ) -> [T]? {
        var address = address(selector)
        guard CMIOObjectHasProperty(object, &address) else { return nil }
        let elementSize = MemoryLayout<T>.stride
        var elements = count ?? 0
        if count == nil {
            var bytes: UInt32 = 0
            guard CMIOObjectGetPropertyDataSize(object, &address, 0, nil, &bytes) == noErr else {
                return nil
            }
            elements = Int(bytes) / elementSize
        }
        guard elements > 0 else { return [] }
        var values = [T](repeating: filler, count: elements)
        var written: UInt32 = 0
        let status = values.withUnsafeMutableBytes { raw -> OSStatus in
            guard let base = raw.baseAddress else {
                return OSStatus(kCMIOHardwareBadPropertySizeError)
            }
            return CMIOObjectGetPropertyData(
                object, &address, 0, nil, UInt32(raw.count), &written, base)
        }
        guard status == noErr else { return nil }
        return Array(values.prefix(Int(written) / elementSize))
    }

    static func objectIDs(_ object: CMIOObjectID, _ selector: Int) -> [CMIOObjectID] {
        read(object, CMIOObjectPropertySelector(selector), as: CMIOObjectID(0), count: nil) ?? []
    }

    static func uint32(_ object: CMIOObjectID, _ selector: Int) -> UInt32? {
        read(object, CMIOObjectPropertySelector(selector), as: UInt32(0))?.first
    }

    /// A CFString property. Ownership: the framework writes the string at
    /// +1; `takeRetainedValue` hands that reference to ARC, which releases
    /// it.
    static func string(_ object: CMIOObjectID, _ selector: CMIOObjectPropertySelector) -> String? {
        let written = read(object, selector, as: Unmanaged<CFString>?.none)?.first ?? nil
        return written?.takeRetainedValue() as String?
    }

    /// The Garim Camera device: the one whose UID is the extension's fixed
    /// device ID, compared as UUIDs (OBS compares CFUUIDs,
    /// obsproject/obs-studio@6b658101 plugins/mac-virtualcam/src/obs-plugin/
    /// plugin-main.mm L395-402). The device list can fill in after a new
    /// process first asks (lensbar's monitor notes this), so it is read
    /// again for 2 s before giving up. Reads properties only.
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
    /// the input stream applications read, CMIOHardwareStream.h L247), not
    /// by position.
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
/// and says so when the poll saw a change the listener missed (the idea of
/// a slow poll as a backstop to the listener comes from lensbar).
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
        // A full queue means the extension has not taken the last frame:
        // the new one is dropped rather than waited for (ldenoue/
        // cameraextension@e1e97557, MIT, checks the capacity the same way,
        // ViewController.swift L290).
        guard CMSimpleQueueGetCount(queue) < CMSimpleQueueGetCapacity(queue) else {
            droppedFull += 1
            return
        }
        guard let sample = makeSample(frameNumber: UInt64(number)) else {
            otherFailures += 1
            return
        }
        if enqueue(sample) { sent += 1 } else { enqueueFailed += 1 }
    }

    /// Puts one retained reference to `sample` in the sink queue.
    /// Ownership: `passRetained` adds the reference the queue's element
    /// holds; Core Media I/O takes the element and releases it once the
    /// extension consumed it. When the enqueue fails nobody else has the
    /// element, so that reference is released here.
    private func enqueue(_ sample: CMSampleBuffer) -> Bool {
        let element = Unmanaged.passRetained(sample)
        guard CMSimpleQueueEnqueue(queue, element: element.toOpaque()) == noErr else {
            element.release()
            return false
        }
        return true
    }

    /// Releases what is still queued after the stream stopped and returns
    /// how many. Ownership: those elements were never taken by Core Media
    /// I/O, so each still holds the reference `enqueue` added.
    private func releaseLeftovers() -> Int {
        var released = 0
        for _ in 0..<CMSimpleQueueGetCount(queue) {
            guard let element = CMSimpleQueueDequeue(queue) else { break }
            Unmanaged<CMSampleBuffer>.fromOpaque(element).release()
            released += 1
        }
        return released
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
        let leftovers = releaseLeftovers()
        report(
            "ticks \(ticks), sent \(sent), dropped (queue full) \(droppedFull), "
                + "left in the queue \(leftovers), "
                + "enqueue failed \(enqueueFailed), other failures \(otherFailures), "
                + "queue capacity \(CMSimpleQueueGetCapacity(queue))")
        guard status == noErr else {
            report("CMIODeviceStopStream failed: \(status)")
            finish(.callFailed)
        }
        finish(.completed)
    }
}
