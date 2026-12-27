// SPDX-License-Identifier: GPL-3.0-or-later

/// The extension's one outgoing signal (ADR-0012 item 2): the name of the
/// Darwin notification the source stream posts when its reader count
/// leaves zero, so that the host's launch agent can start Garim. It carries
/// nothing but the name. The host bundle's launch agent property list
/// (HostApp/me.netwalk.garim.camera-start.plist) and garim-vcam hold the
/// same string; garim-vcam's contract tests hold the three equal.
enum StartSignal {
    static let name = "me.netwalk.garim.camera-reader-started"
}
