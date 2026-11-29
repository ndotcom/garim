// SPDX-License-Identifier: GPL-3.0-or-later

import TestPicture
import XCTest

final class SleepCheckTests: XCTestCase {
    private let interval: UInt64 = 33_333_333

    func test_a_frame_taken_after_sleep_is_dropped() {
        let before = SleepCheck.offset(monotonic: 10_000_000_000, uptime: 9_000_000_000)
        // Five seconds of sleep: the monotonic clock ran on, uptime did not.
        let after = SleepCheck.offset(monotonic: 15_100_000_000, uptime: 9_100_000_000)
        XCTAssertTrue(SleepCheck.slept(from: before, to: after, frameInterval: interval))
    }

    func test_clock_jitter_below_a_frame_interval_is_not_sleep() {
        let before = SleepCheck.offset(monotonic: 10_000_000_000, uptime: 9_000_000_000)
        XCTAssertFalse(
            SleepCheck.slept(from: before, to: before + interval, frameInterval: interval))
        XCTAssertFalse(SleepCheck.slept(from: before, to: before, frameInterval: interval))
        // Read in the other order, the offset can shrink a little.
        XCTAssertFalse(SleepCheck.slept(from: before, to: before - 1_000, frameInterval: interval))
        // Never underflows.
        XCTAssertEqual(SleepCheck.offset(monotonic: 1, uptime: 2), 0)
    }
}
