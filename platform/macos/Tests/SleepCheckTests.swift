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

    func test_a_session_that_begins_after_sleep_still_drops_its_first_sample() {
        // The baseline is taken once, when the sink is created.
        var watch = SleepWatch(offset: 1_000_000_000)
        // The Mac sleeps for five seconds while no feeder is connected; a
        // session begins after wake and nothing resets the baseline.
        let afterWake: UInt64 = 6_000_000_000
        XCTAssertTrue(watch.slept(at: afterWake, frameInterval: interval), "the first sample")
        XCTAssertFalse(watch.slept(at: afterWake + 1_000, frameInterval: interval), "the next")
    }

    func test_the_baseline_follows_every_completed_request() {
        var watch = SleepWatch(offset: 0)
        XCTAssertFalse(watch.slept(at: interval, frameInterval: interval))
        XCTAssertFalse(watch.slept(at: interval * 2, frameInterval: interval))
        XCTAssertTrue(watch.slept(at: interval * 4, frameInterval: interval))
    }
}
