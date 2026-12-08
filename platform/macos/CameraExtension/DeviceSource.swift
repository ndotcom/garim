// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMediaIO
import Foundation
import IOKit.audio
import TestPicture

/// The one device, "Garim Camera": a source stream applications read, a sink
/// stream a feeder writes into, and one read-only custom property, the
/// reader count, which the host reads (ADR-0011).
final class DeviceSource: NSObject, CMIOExtensionDeviceSource {
    private static let streamID = UUID(
        uuid: (
            0x49, 0x4C, 0xE2, 0x8E, 0x73, 0xAB, 0x49, 0xF8,
            0xBA, 0x3E, 0xA4, 0x81, 0x8E, 0x74, 0xAE, 0x3F
        ))
    private static let sinkStreamID = UUID(
        uuid: (
            0x97, 0x97, 0x6F, 0x4B, 0x39, 0xA2, 0x4D, 0x02,
            0xBA, 0x41, 0x48, 0x20, 0x4D, 0x6A, 0x80, 0x1C
        ))

    /// Named as Apple's WWDC22 session 10022 prescribes
    /// (`4cc_<selector>_<scope>_<element>`); the value is a string.
    /// `gclc`: the number of clients reading the source stream, in decimal.
    static let clientCountProperty = CMIOExtensionProperty(rawValue: "4cc_gclc_glob_0000")

    static func readOnly(_ value: String) -> CMIOExtensionPropertyState<AnyObject> {
        CMIOExtensionPropertyState(value: value as NSString, attributes: .readOnlyPropertyAttribute)
    }

    private(set) lazy var device = CMIOExtensionDevice(
        localizedName: localizedName, deviceID: CameraIdentity.deviceID, legacyDeviceID: nil,
        source: self)

    private let localizedName: String
    private let streamSource: StreamSource
    private let sinkSource: SinkStreamSource

    init(localizedName: String) throws {
        self.localizedName = localizedName
        streamSource = try StreamSource(streamID: Self.streamID)
        sinkSource = SinkStreamSource(streamID: Self.sinkStreamID, source: streamSource)
        super.init()
        streamSource.device = device
        // Both streams are added before the provider adds the device, which
        // OBS's extension does too (OBSCameraDeviceSource.swift L94-96).
        try device.addStream(streamSource.stream)
        try device.addStream(sinkSource.stream)
    }

    /// From the provider: a client that quits or is killed sends no stop.
    func clientDisconnected(_ client: CMIOExtensionClient) {
        sinkSource.clientDisconnected(client)
        streamSource.queue.async { [streamSource] in streamSource.followReaderList() }
    }

    var availableProperties: Set<CMIOExtensionProperty> {
        [.deviceTransportType, .deviceModel, Self.clientCountProperty]
    }

    /// Reads the published snapshot under its lock; never waits for the
    /// stream queue.
    func deviceProperties(forProperties properties: Set<CMIOExtensionProperty>) throws
        -> CMIOExtensionDeviceProperties
    {
        let deviceProperties = CMIOExtensionDeviceProperties(dictionary: [:])
        if properties.contains(.deviceTransportType) {
            deviceProperties.transportType = kIOAudioDeviceTransportTypeVirtual
        }
        if properties.contains(.deviceModel) {
            deviceProperties.model = "Garim Camera"
        }
        let snapshot = streamSource.published.withLock { $0 }
        if properties.contains(Self.clientCountProperty) {
            deviceProperties.setPropertyState(
                Self.readOnly(snapshot.clientCount), forProperty: Self.clientCountProperty)
        }
        return deviceProperties
    }

    func setDeviceProperties(_ deviceProperties: CMIOExtensionDeviceProperties) throws {}
}
