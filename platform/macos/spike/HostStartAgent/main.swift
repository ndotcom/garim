// SPDX-License-Identifier: GPL-3.0-or-later

// Spike of ADR-0012 rule 2, on the branch spike/b1-host-start only (never
// merged). A launchd agent started by the Darwin notification
// `me.netwalk.garim.reader-arrived`: it checks in for the event (as
// `man xpc_events` requires), writes one line to the file named by
// GARIM_SPIKE_OUT and exits. If no event arrives within 5 s (a manual
// start), it writes `no-event` instead. The 5 s is the spike's own number.
// It opens no camera, starts nothing and uses no network.

import Foundation
import XPC

let timeFormat = ISO8601DateFormatter()
timeFormat.formatOptions = [.withInternetDateTime, .withFractionalSeconds]

/// Appends one line to $GARIM_SPIKE_OUT and exits: 0 when written, 1 when
/// the variable is missing or the append fails.
func finish(_ what: String) -> Never {
    guard let path = ProcessInfo.processInfo.environment["GARIM_SPIKE_OUT"] else { exit(1) }
    let line = "\(timeFormat.string(from: Date())) \(what)\n"
    let fd = open(path, O_WRONLY | O_APPEND | O_CREAT, 0o600)
    guard fd >= 0 else { exit(1) }
    let bytes = Array(line.utf8)
    let written = write(fd, bytes, bytes.count)
    guard close(fd) == 0, written == bytes.count else { exit(1) }
    exit(0)
}

xpc_set_event_stream_handler("com.apple.notifyd.matching", DispatchQueue.main) { event in
    let name = xpc_dictionary_get_string(event, XPC_EVENT_KEY_NAME).map { String(cString: $0) }
    finish("event \(name ?? "(no name)")")
}

let timeout = DispatchSource.makeTimerSource(queue: DispatchQueue.main)
timeout.schedule(deadline: .now() + .seconds(5))
timeout.setEventHandler { finish("no-event") }
timeout.resume()

dispatchMain()
