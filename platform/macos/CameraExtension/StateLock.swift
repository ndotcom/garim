// SPDX-License-Identifier: GPL-3.0-or-later

import Foundation

/// A value behind a lock, with the call shape of
/// `OSAllocatedUnfairLock(initialState:)`, which needs macOS 13.
/// `NSLock` is used because it needs no unsafe pointer and no manual
/// allocation. Not recursive: a closure must not take the same lock
/// again.
public final class StateLock<State>: @unchecked Sendable {
    // `@unchecked`: `state` is only read and written with `lock` held.
    private let lock = NSLock()
    private var state: State

    public init(initialState: State) { state = initialState }

    /// Runs `body` with the lock held and returns what it returns.
    public func withLock<R>(_ body: (inout State) throws -> R) rethrows -> R {
        lock.lock()
        defer { lock.unlock() }
        return try body(&state)
    }
}
