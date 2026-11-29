// SPDX-License-Identifier: GPL-3.0-or-later

import CoreVideo
import TestPicture
import XCTest

final class FramePolicyTests: XCTestCase {
    private let timeout = FramePolicy.timeout
    private let now: UInt64 = 50_000_000_000

    private func choose(_ arrival: UInt64?, now: UInt64? = nil) -> FrameChoice {
        FramePolicy.choose(now: now ?? self.now, newestArrival: arrival, timeout: timeout)
    }

    func test_no_arrival_gives_the_placeholder() {
        XCTAssertEqual(choose(nil), .placeholder)
    }

    func test_an_arrival_inside_the_timeout_is_shown() {
        XCTAssertEqual(choose(now), .fed)
        XCTAssertEqual(choose(now - 1), .fed)
        XCTAssertEqual(choose(now - timeout + 1), .fed)
    }

    func test_an_arrival_exactly_at_the_timeout_is_shown() {
        XCTAssertEqual(choose(now - timeout), .fed)
    }

    func test_an_arrival_older_than_the_timeout_gives_the_placeholder() {
        XCTAssertEqual(choose(now - timeout - 1), .placeholder)
        XCTAssertEqual(choose(0), .placeholder)
    }

    func test_a_resumed_feeder_is_shown_again() {
        let stalled = now - 5_000_000_000
        XCTAssertEqual(choose(stalled), .placeholder)
        XCTAssertEqual(choose(now + 10, now: now + 20), .fed)
    }

    func test_an_arrival_after_now_counts_as_now() {
        XCTAssertEqual(choose(now + 1), .fed)
        // Would underflow if `now - arrival` were computed unchecked.
        XCTAssertEqual(choose(UInt64.max, now: 0), .fed)
    }

    func test_a_fed_tick_falls_back_to_the_placeholder() {
        XCTAssertEqual(
            FramePolicy.attempts(for: .fed), [.fed, .pooledPlaceholder, .sparePlaceholder])
    }

    func test_a_placeholder_tick_never_tries_the_fed_frame() {
        XCTAssertEqual(
            FramePolicy.attempts(for: .placeholder), [.pooledPlaceholder, .sparePlaceholder])
    }

    func test_buffer_check_accepts_only_1280x720_bgra_iosurface() {
        let bgra = kCVPixelFormatType_32BGRA
        XCTAssertTrue(
            BufferCheck.accepts(width: 1280, height: 720, pixelFormat: bgra, hasIOSurface: true))
        for (width, height) in [(640, 480), (1281, 720), (1280, 719), (0, 0), (-1280, -720)] {
            XCTAssertFalse(
                BufferCheck.accepts(
                    width: width, height: height, pixelFormat: bgra, hasIOSurface: true),
                "\(width)x\(height)")
        }
        XCTAssertFalse(
            BufferCheck.accepts(
                width: 1280, height: 720,
                pixelFormat: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, hasIOSurface: true))
        XCTAssertFalse(
            BufferCheck.accepts(width: 1280, height: 720, pixelFormat: bgra, hasIOSurface: false))
    }
}

final class DelayStatsTests: XCTestCase {
    func test_delay_stats_empty_has_no_summary() {
        XCTAssertNil(DelayStats().summary)
    }

    func test_delay_stats_keeps_the_last_300() {
        var stats = DelayStats()
        for delay: UInt64 in 1...301 {
            stats.add(sentAt: 1_000_000 + delay, enqueuedAt: 1_000_000)
        }
        let summary = stats.summary
        XCTAssertEqual(summary?.count, 300)
        XCTAssertEqual(summary?.min, 2)
        XCTAssertEqual(summary?.max, 301)
        XCTAssertEqual(summary?.median, 151)
    }

    func test_delay_stats_median_of_even_and_odd_counts() {
        var odd = DelayStats()
        for delay: UInt64 in [5, 1, 3] { odd.add(sentAt: delay, enqueuedAt: 0) }
        XCTAssertEqual(odd.summary?.median, 3)

        var even = DelayStats()
        for delay: UInt64 in [40, 10, 30, 20] { even.add(sentAt: delay, enqueuedAt: 0) }
        XCTAssertEqual(even.summary?.median, 25)
        XCTAssertEqual(even.summary?.min, 10)
        XCTAssertEqual(even.summary?.max, 40)

        var huge = DelayStats()
        for delay in [UInt64.max, UInt64.max - 2] { huge.add(sentAt: delay, enqueuedAt: 0) }
        XCTAssertEqual(huge.summary?.median, UInt64.max - 1)
    }

    func test_delay_of_a_future_or_invalid_timestamp_is_not_recorded() {
        var stats = DelayStats()
        stats.add(sentAt: 10, enqueuedAt: 11)
        stats.add(sentAt: 10, enqueuedAt: nil)
        stats.add(sentAt: 0, enqueuedAt: UInt64.max)
        XCTAssertNil(stats.summary)
        XCTAssertEqual(stats.badTimestamps, 3)
        stats.add(sentAt: 10, enqueuedAt: 10)
        XCTAssertEqual(stats.summary?.count, 1)
        XCTAssertEqual(stats.summary?.max, 0)
        XCTAssertEqual(stats.badTimestamps, 3)
    }
}
