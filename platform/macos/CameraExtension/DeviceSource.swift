// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMediaIO
import Foundation
import IOKit.audio

/// The one device, "Garim Camera", with one source stream.
final class DeviceSource: NSObject, CMIOExtensionDeviceSource {
    /// Both fixed, so that applications see the same device across restarts and
    /// updates of the extension.
    private static let deviceID = UUID(
        uuid: (
            0xE0, 0x7B, 0x98, 0xA7, 0x01, 0xD7, 0x4D, 0xD2,
            0x9B, 0x3D, 0xFA, 0x5F, 0xB5, 0xF0, 0x4A, 0x76
        ))
    private static let streamID = UUID(
        uuid: (
            0x49, 0x4C, 0xE2, 0x8E, 0x73, 0xAB, 0x49, 0xF8,
            0xBA, 0x3E, 0xA4, 0x81, 0x8E, 0x74, 0xAE, 0x3F
        ))

    private(set) lazy var device = CMIOExtensionDevice(
        localizedName: localizedName, deviceID: Self.deviceID, legacyDeviceID: nil,
        source: self)

    private let localizedName: String
    private let streamSource: StreamSource

    init(localizedName: String) throws {
        self.localizedName = localizedName
        streamSource = try StreamSource(streamID: Self.streamID)
        super.init()
        try device.addStream(streamSource.stream)
    }

    var availableProperties: Set<CMIOExtensionProperty> {
        [.deviceTransportType, .deviceModel]
    }

    func deviceProperties(forProperties properties: Set<CMIOExtensionProperty>) throws
        -> CMIOExtensionDeviceProperties
    {
        let deviceProperties = CMIOExtensionDeviceProperties(dictionary: [:])
        if properties.contains(.deviceTransportType) {
            deviceProperties.transportType = kIOAudioDeviceTransportTypeVirtual
        }
        if properties.contains(.deviceModel) {
            deviceProperties.model = "Garim Camera (spike S1)"
        }
        return deviceProperties
    }

    func setDeviceProperties(_ deviceProperties: CMIOExtensionDeviceProperties) throws {}
}
