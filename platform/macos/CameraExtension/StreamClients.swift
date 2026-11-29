// SPDX-License-Identifier: GPL-3.0-or-later

/// How many clients have started the stream and not stopped it. The stream
/// runs while the count is above zero, so one client closing does not stop
/// the picture for another. OBS counts the same way
/// (obsproject/obs-studio@6b658101, plugins/mac-virtualcam/src/camera-extension/
/// OBSCameraDeviceSource.swift L23, L134-139, L226-231: a counter, the timer
/// stopped only at zero).
public struct StreamClients {
    public private(set) var count = 0

    public init() {}

    /// Counts a start. Returns true when the stream became active (the
    /// first client).
    public mutating func start() -> Bool {
        count += 1
        return count == 1
    }

    /// Counts a stop. Returns true when the stream became idle (the last
    /// client). A stop without a start leaves the count at zero and returns
    /// false.
    public mutating func stop() -> Bool {
        guard count > 0 else { return false }
        count -= 1
        return count == 0
    }
}
