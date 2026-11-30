// SPDX-License-Identifier: GPL-3.0-or-later

// Spike S3's in-use probe and format listing (ADR-0008), run beside
// `crates/garim-capture/examples/spike_s3.rs` by `scripts/run_spike_s3.sh`,
// which compiles it with `swiftc -O` into its scratch directory.
//
//   camera_in_use --formats <unique id>
//   camera_in_use <unique id> [--poll <milliseconds>]
//
// It opens no capture device and no capture session: it reads device
// properties and format descriptions only. `--formats` prints each format
// of the AVFoundation device with that unique identifier (size, the
// four-character code of its media subtype, frame-rate ranges). The probe
// prints, with a wall-clock timestamp in milliseconds,
// `kCMIODevicePropertyDeviceIsRunningSomewhere` of the Core Media I/O
// device whose UID equals the identifier, and
// `AVCaptureDevice.isInUseByAnotherApplication`; OverSight reads the first
// and notes it is unreliable on Apple silicon, hence the second. A read
// that cannot answer prints `unknown`, never 0 (ADR-0008). With `--poll` it
// repeats until it is ended (SIGTERM). Exit status: 0; 2 usage; 6 no
// AVFoundation device with that identifier.
//
// The property reads follow `platform/macos/ContainerApp/Feeder.swift`.

import AVFoundation
import CoreMediaIO
import Foundation

private func fail(_ status: Int32, _ message: String) -> Never {
    FileHandle.standardError.write(Data("camera_in_use: \(message)\n".utf8))
    exit(status)
}

private let usage = """
    usage: camera_in_use --formats <unique id>
           camera_in_use <unique id> [--poll <milliseconds>]
    """

private func wallMilliseconds() -> Int64 {
    Int64((Date().timeIntervalSince1970 * 1000).rounded(.down))
}

// MARK: - Core Media I/O property reads

private func globalAddress(_ selector: Int) -> CMIOObjectPropertyAddress {
    CMIOObjectPropertyAddress(
        mSelector: CMIOObjectPropertySelector(selector),
        mScope: CMIOObjectPropertyScope(kCMIOObjectPropertyScopeGlobal),
        mElement: CMIOObjectPropertyElement(kCMIOObjectPropertyElementMain))
}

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

private func readString(of object: CMIOObjectID, _ selector: Int) -> String? {
    var address = globalAddress(selector)
    var value: Unmanaged<CFTypeRef>?
    var used: UInt32 = 0
    let status = CMIOObjectGetPropertyData(
        object, &address, 0, nil, UInt32(MemoryLayout<Unmanaged<CFTypeRef>?>.size), &used, &value)
    guard status == noErr, let value else { return nil }
    // The caller owns the returned CFObject (CMIOHardwareDevice.h,
    // kCMIODevicePropertyDeviceUID); ARC releases it after this scope.
    let copied = value.takeRetainedValue()
    guard CFGetTypeID(copied) == CFStringGetTypeID() else { return nil }
    return copied as? String
}

/// The Core Media I/O device whose UID equals `uid`, or nil. The two
/// strings are not assumed equal; the probe prints both so a run shows it.
private func cmioDevice(withUID uid: String) -> CMIOObjectID? {
    let devices =
        readObjectIDs(of: CMIOObjectID(kCMIOObjectSystemObject), kCMIOHardwarePropertyDevices)
        ?? []
    return devices.first { readString(of: $0, kCMIODevicePropertyDeviceUID) == uid }
}

// MARK: - Modes

/// The four characters when all are printable ASCII, else `0x` and eight
/// hex digits (kCMPixelFormat_24RGB is 0x00000018).
private func fourCharacterCode(_ code: FourCharCode) -> String {
    let bytes = (0..<4).map { UInt8((code >> (24 - 8 * $0)) & 0xFF) }
    if bytes.allSatisfy({ $0 >= 0x20 && $0 < 0x7F }) {
        return String(decoding: bytes, as: UTF8.self)
    }
    return String(format: "0x%08x", code)
}

private func listFormats(of device: AVCaptureDevice) {
    for (index, format) in device.formats.enumerated() {
        let description = format.formatDescription
        let size = CMVideoFormatDescriptionGetDimensions(description)
        let code = fourCharacterCode(CMFormatDescriptionGetMediaSubType(description))
        let rates = format.videoSupportedFrameRateRanges
            .map { "\($0.minFrameRate)-\($0.maxFrameRate)" }
            .joined(separator: ",")
        print(
            "format=\(index)\twidth=\(size.width)\theight=\(size.height)"
                + "\tfourcc=\(code)\tfps=\(rates)")
    }
}

private func probe(_ device: AVCaptureDevice, every interval: UInt32?) {
    let cmio = cmioDevice(withUID: device.uniqueID)
    let cmioUID = cmio.flatMap { readString(of: $0, kCMIODevicePropertyDeviceUID) } ?? "unknown"
    repeat {
        let running = cmio.flatMap {
            readUInt32(of: $0, kCMIODevicePropertyDeviceIsRunningSomewhere)
        }
        let somewhere = running.map { $0 == 0 ? "0" : "1" } ?? "unknown"
        let otherApp = device.isInUseByAnotherApplication ? "1" : "0"
        print(
            "wall_ms=\(wallMilliseconds())\tsomewhere=\(somewhere)\tother_app=\(otherApp)"
                + "\tavf_id=\(device.uniqueID)\tcmio_uid=\(cmioUID)")
        if let interval { usleep(interval * 1000) }
    } while interval != nil
}

// Line-buffered, so a reading is in the log when the probe is ended.
setvbuf(stdout, nil, _IOLBF, 0)

let arguments = Array(CommandLine.arguments.dropFirst())
switch arguments.count {
case 2 where arguments[0] == "--formats":
    guard let device = AVCaptureDevice(uniqueID: arguments[1]) else {
        fail(6, "no device with unique id \(arguments[1])")
    }
    listFormats(of: device)
case 1, 3:
    var interval: UInt32?
    if arguments.count == 3 {
        guard arguments[1] == "--poll", let milliseconds = UInt32(arguments[2]),
            milliseconds > 0, milliseconds < 60_000
        else { fail(2, usage) }
        interval = milliseconds
    }
    guard !arguments[0].hasPrefix("--") else { fail(2, usage) }
    guard let device = AVCaptureDevice(uniqueID: arguments[0]) else {
        fail(6, "no device with unique id \(arguments[0])")
    }
    probe(device, every: interval)
default:
    fail(2, usage)
}
