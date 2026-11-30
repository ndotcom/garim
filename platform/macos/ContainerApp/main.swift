// SPDX-License-Identifier: GPL-3.0-or-later

// Spike S1's container app: installs or removes the Garim Camera extension
// from the command line, and the measurement modes of part 2 (Feeder.swift).
// Exits with a status per outcome (ExitStatus).

import Foundation

let usage = """
    usage: Garim --install-extension | --remove-extension [--timeout <seconds, default 300>]
           Garim --feed [--frames <N>] [--stall-after <N>] [--wrong-buffer]
           Garim --watch-clients [--seconds <N>]
           Garim --read-counters
    """

enum Mode {
    case request(ExtensionRequest.Action, timeout: Int)
    case feed(FeedOptions)
    case watchClients(seconds: Int?)
    case readCounters
}

func parseArguments(_ arguments: ArraySlice<String>) -> Mode? {
    var mode: String?
    var values: [String: Int] = [:]
    var wrongBuffer = false
    var rest = arguments
    while let argument = rest.popFirst() {
        switch argument {
        case "--install-extension", "--remove-extension", "--feed", "--watch-clients",
            "--read-counters":
            guard mode == nil else { return nil }
            mode = argument
        case "--timeout", "--frames", "--stall-after", "--seconds":
            guard let value = rest.popFirst().flatMap({ Int($0) }), value > 0 else { return nil }
            values[argument] = value
        case "--wrong-buffer":
            wrongBuffer = true
        default:
            return nil
        }
    }
    let allowed: Set<String>
    let result: Mode
    switch mode {
    case "--install-extension", "--remove-extension":
        allowed = ["--timeout"]
        let action: ExtensionRequest.Action = mode == "--install-extension" ? .install : .remove
        result = .request(action, timeout: values["--timeout"] ?? 300)
    case "--feed":
        allowed = ["--frames", "--stall-after"]
        result = .feed(
            FeedOptions(
                frames: values["--frames"], stallAfter: values["--stall-after"],
                wrongBuffer: wrongBuffer))
    case "--watch-clients":
        allowed = ["--seconds"]
        result = .watchClients(seconds: values["--seconds"])
    case "--read-counters":
        allowed = []
        result = .readCounters
    default:
        return nil
    }
    guard Set(values.keys).isSubset(of: allowed), !wrongBuffer || mode == "--feed" else {
        return nil
    }
    return result
}

guard let mode = parseArguments(CommandLine.arguments.dropFirst()) else {
    report(usage)
    finish(.usage)
}

switch mode {
case .feed(let options): Feeder(options: options).run()
case .watchClients(let seconds): watchClients(seconds: seconds)
case .readCounters: readCounters()
case .request(let action, let timeout):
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
}
