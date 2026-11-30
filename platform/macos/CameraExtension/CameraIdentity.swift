// SPDX-License-Identifier: GPL-3.0-or-later

import Foundation

/// The fixed identifiers of the Garim Camera device, shared by the extension
/// (which publishes the device) and the container app (which finds it by
/// `kCMIODevicePropertyDeviceUID`, the device ID as a UUID string, because
/// the extension passes no legacy ID). Fixed, so that applications see the
/// same device across restarts and updates of the extension.
public enum CameraIdentity {
    public static let deviceID = UUID(
        uuid: (
            0xE0, 0x7B, 0x98, 0xA7, 0x01, 0xD7, 0x4D, 0xD2,
            0x9B, 0x3D, 0xFA, 0x5F, 0xB5, 0xF0, 0x4A, 0x76
        ))
}
