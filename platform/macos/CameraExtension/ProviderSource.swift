// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMediaIO
import Foundation
import os

let extensionIdentifier = "me.netwalk.garim.camera-extension"

/// What can stop the provider from starting. `main.swift` logs it and
/// stops the process: a provider that cannot start has nothing to serve.
enum ExtensionSetupError: Error {
    case formatDescription(OSStatus)
    case pixelBufferPool(CVReturn)
    case spareBuffer(CVReturn)
}

/// The provider: one device.
final class ProviderSource: NSObject, CMIOExtensionProviderSource {
    private(set) lazy var provider = CMIOExtensionProvider(source: self, clientQueue: clientQueue)

    private let clientQueue: DispatchQueue?
    private let deviceSource: DeviceSource
    private let logger = Logger(subsystem: extensionIdentifier, category: "provider")

    /// `clientQueue` nil lets Core Media I/O pick the queue for callbacks.
    init(clientQueue: DispatchQueue?) throws {
        self.clientQueue = clientQueue
        deviceSource = try DeviceSource(localizedName: "Garim Camera")
        super.init()
        try provider.addDevice(deviceSource.device)
    }

    func connect(to client: CMIOExtensionClient) throws {
        logger.info("client connected")
    }

    func disconnect(from client: CMIOExtensionClient) {
        logger.info("client disconnected")
        deviceSource.clientDisconnected(client)
    }

    var availableProperties: Set<CMIOExtensionProperty> {
        [.providerName, .providerManufacturer]
    }

    func providerProperties(forProperties properties: Set<CMIOExtensionProperty>) throws
        -> CMIOExtensionProviderProperties
    {
        let providerProperties = CMIOExtensionProviderProperties(dictionary: [:])
        if properties.contains(.providerName) {
            providerProperties.name = "Garim Camera"
        }
        if properties.contains(.providerManufacturer) {
            providerProperties.manufacturer = "Garim"
        }
        return providerProperties
    }

    func setProviderProperties(_ providerProperties: CMIOExtensionProviderProperties) throws {}
}
