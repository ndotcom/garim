// SPDX-License-Identifier: GPL-3.0-or-later

// Spike S1's container app: installs or removes the Garim Camera extension
// from the command line and exits with a status per outcome (ExitStatus).
//
//   Garim --install-extension | --remove-extension [--timeout <seconds>]

import Foundation

let usage =
    "usage: Garim --install-extension | --remove-extension [--timeout <seconds, default 300>]"

func parseArguments(_ arguments: ArraySlice<String>) -> (ExtensionRequest.Action, Int)? {
    var action: ExtensionRequest.Action?
    var timeout = 300
    var rest = arguments
    while let argument = rest.popFirst() {
        switch argument {
        case "--install-extension" where action == nil:
            action = .install
        case "--remove-extension" where action == nil:
            action = .remove
        case "--timeout":
            guard let value = rest.popFirst().flatMap({ Int($0) }), value > 0 else { return nil }
            timeout = value
        default:
            return nil
        }
    }
    return action.map { ($0, timeout) }
}

guard let (action, timeout) = parseArguments(CommandLine.arguments.dropFirst()) else {
    report(usage)
    finish(.usage)
}

// macOS activates a system extension only for an app in /Applications.
let bundlePath = Bundle.main.bundleURL.resolvingSymlinksInPath().standardizedFileURL.path
guard bundlePath.hasPrefix("/Applications/") else {
    report(
        "Garim must run from /Applications to install or remove its extension (runs from \(bundlePath))"
    )
    finish(.notInApplications)
}

// Held for the life of the run loop: the request keeps only a weak delegate.
let request = ExtensionRequest(action)
request.submit()
// The timer is also the run loop's input source, so run() does not return
// before a delegate callback or the timeout ends the process.
Timer.scheduledTimer(withTimeInterval: TimeInterval(timeout), repeats: false) { _ in
    report("no answer after \(timeout) s")
    finish(.timedOut)
}
RunLoop.main.run()
finish(.failed)
