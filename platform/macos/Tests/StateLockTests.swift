// SPDX-License-Identifier: GPL-3.0-or-later

import Foundation
import TestPicture
import XCTest

private struct Thrown: Error {}

final class StateLockTests: XCTestCase {
    func test_withLock_returns_the_closures_value() {
        let lock = StateLock(initialState: 41)
        XCTAssertEqual(lock.withLock { $0 + 1 }, 42)
    }

    func test_withLock_keeps_a_mutation() {
        let lock = StateLock(initialState: 1)
        lock.withLock { $0 = 7 }
        XCTAssertEqual(lock.withLock { $0 }, 7)
    }

    // The second `withLock` runs on another queue and is awaited with a
    // timeout; when it does not complete, the test fails and returns
    // without taking the lock again, so a lock left held by the throw fails
    // the test instead of hanging the run.
    func test_withLock_rethrows_and_releases() {
        let lock = StateLock(initialState: 0)
        XCTAssertThrowsError(try lock.withLock { _ in throw Thrown() }) {
            XCTAssertTrue($0 is Thrown)
        }
        let taken = expectation(description: "the lock is taken again")
        DispatchQueue.global().async {
            lock.withLock { $0 += 1 }
            taken.fulfill()
        }
        guard XCTWaiter().wait(for: [taken], timeout: 10) == .completed else {
            return XCTFail("the lock was not released")
        }
        XCTAssertEqual(lock.withLock { $0 }, 1)
    }

    // Catches a missing lock with high probability: without one, ten rounds
    // of 100 000 increments across every core all coming out exact is very
    // unlikely. It never fails a correct lock. A lock that is never
    // released makes this test hang rather than fail, as it must for a lock
    // that is not recursive.
    func test_concurrent_increments_are_not_lost() {
        for _ in 0..<10 {
            let counter = StateLock(initialState: 0)
            DispatchQueue.concurrentPerform(iterations: 100_000) { _ in
                counter.withLock { $0 += 1 }
            }
            XCTAssertEqual(counter.withLock { $0 }, 100_000)
        }
    }
}
