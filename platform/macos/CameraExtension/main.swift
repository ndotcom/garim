// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMediaIO
import Foundation
import os

let providerSource: ProviderSource
do {
    providerSource = try ProviderSource(clientQueue: nil)
} catch {
    // The only fatal path of the extension: the sources throw instead.
    Logger(subsystem: extensionIdentifier, category: "main")
        .fault("the provider could not start: \(String(describing: error), privacy: .public)")
    fatalError("the provider could not start: \(error)")
}
CMIOExtensionProvider.startService(provider: providerSource.provider)
CFRunLoopRun()
