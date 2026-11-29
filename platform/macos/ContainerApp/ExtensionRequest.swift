// SPDX-License-Identifier: GPL-3.0-or-later

import Foundation
import SystemExtensions
import os

/// How the tool ends; the README lists the same table.
enum ExitStatus: Int32 {
    case completed = 0
    case failed = 1
    case timedOut = 2
    case completesAfterReboot = 3
    case usage = 64
    /// `--feed`, `--watch-clients`, `--read-counters`: no Garim Camera
    /// device, or it has no sink stream.
    case deviceNotFound = 69
    /// A Core Media I/O call failed; the message names its status.
    case callFailed = 70
    case notInApplications = 78
}

private let logger = Logger(subsystem: "me.netwalk.garim", category: "extension-request")

/// Writes a development message of this spike tool to stderr and to the
/// unified log. These are not product strings (the tool has no UI and is
/// replaced by the host app of lane B1).
func report(_ message: String) {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    logger.notice("\(message, privacy: .public)")
}

func finish(_ status: ExitStatus) -> Never {
    exit(status.rawValue)
}

/// Submits one activation or deactivation request for the camera extension
/// and ends the process when macOS answers.
final class ExtensionRequest: NSObject, OSSystemExtensionRequestDelegate {
    static let extensionIdentifier = "me.netwalk.garim.camera-extension"

    enum Action {
        case install
        case remove
    }

    private let action: Action

    init(_ action: Action) {
        self.action = action
    }

    /// Callbacks arrive on the main queue, which the caller's run loop serves.
    func submit() {
        let request: OSSystemExtensionRequest
        switch action {
        case .install:
            request = .activationRequest(
                forExtensionWithIdentifier: Self.extensionIdentifier, queue: .main)
        case .remove:
            request = .deactivationRequest(
                forExtensionWithIdentifier: Self.extensionIdentifier, queue: .main)
        }
        request.delegate = self
        report("submitting the \(action == .install ? "activation" : "deactivation") request")
        OSSystemExtensionManager.shared.submitRequest(request)
    }

    func request(
        _ request: OSSystemExtensionRequest,
        actionForReplacingExtension existing: OSSystemExtensionProperties,
        withExtension ext: OSSystemExtensionProperties
    ) -> OSSystemExtensionRequest.ReplacementAction {
        report(
            "replacing \(existing.bundleShortVersion) (\(existing.bundleVersion)) "
                + "with \(ext.bundleShortVersion) (\(ext.bundleVersion))")
        return .replace
    }

    func requestNeedsUserApproval(_ request: OSSystemExtensionRequest) {
        report("waiting for approval in System Settings")
    }

    func request(
        _ request: OSSystemExtensionRequest,
        didFinishWithResult result: OSSystemExtensionRequest.Result
    ) {
        switch result {
        case .completed:
            report("request completed")
            finish(.completed)
        case .willCompleteAfterReboot:
            report("request will complete after a restart")
            finish(.completesAfterReboot)
        @unknown default:
            report("request finished with an unknown result \(result.rawValue)")
            finish(.failed)
        }
    }

    func request(_ request: OSSystemExtensionRequest, didFailWithError error: Error) {
        let error = error as NSError
        report("request failed: \(error.domain) code \(error.code): \(error.localizedDescription)")
        finish(.failed)
    }
}
