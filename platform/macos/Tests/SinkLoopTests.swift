// SPDX-License-Identifier: GPL-3.0-or-later

import TestPicture
import XCTest

final class SinkPacingTests: XCTestCase {
    private let pacing = SinkPacing(frameDuration: 1.0 / 30)

    func test_pacing_doubles_to_the_cap_and_stays_there() {
        var idle = SinkPacing.firstIdleWait
        var waits: [Double] = []
        for _ in 0..<8 {
            let next = pacing.next(deliveredFrame: false, moreWaiting: false, idleWait: idle)
            waits.append(next.wait)
            idle = next.idleWait
        }
        let expected = [0.004, 0.008, 0.016, 0.032, 0.064, 0.1, 0.1, 0.1]
        XCTAssertEqual(waits.count, expected.count)
        for (wait, want) in zip(waits, expected) { XCTAssertEqual(wait, want, accuracy: 1e-12) }
    }

    func test_pacing_resets_after_a_frame() {
        let next = pacing.next(deliveredFrame: true, moreWaiting: false, idleWait: 0.1)
        // Two thirds of a 30 fps frame interval.
        XCTAssertEqual(next.wait, 2.0 / 90, accuracy: 1e-12)
        XCTAssertEqual(next.idleWait, SinkPacing.firstIdleWait)
    }

    func test_pacing_does_not_wait_when_more_frames_are_queued() {
        let next = pacing.next(deliveredFrame: true, moreWaiting: true, idleWait: 0.064)
        XCTAssertEqual(next.wait, 0)
        XCTAssertEqual(next.idleWait, SinkPacing.firstIdleWait)
    }
}

final class SinkSessionTests: XCTestCase {
    func test_a_newer_client_takes_over_the_session() {
        var session = SinkSession<String>()
        XCTAssertNil(session.authorised("a"))
        guard let first = session.started() else { return XCTFail("no session for a") }
        XCTAssertEqual(first.client, "a")
        XCTAssertTrue(session.continues(first.generation))
        // b is authorised while a's loop runs: b takes over at once.
        guard let second = session.authorised("b") else { return XCTFail("b did not take over") }
        XCTAssertEqual(second.client, "b")
        XCTAssertEqual(session.owner, "b")
        XCTAssertFalse(session.continues(first.generation))
        XCTAssertTrue(session.continues(second.generation))
        // The same client authorised again does not restart its own loop.
        XCTAssertNil(session.authorised("b"))
        XCTAssertTrue(session.continues(second.generation))
    }

    func test_a_disconnect_of_another_client_keeps_the_session() {
        var session = SinkSession<String>()
        _ = session.authorised("a")
        guard let running = session.started() else { return XCTFail("no session") }
        session.disconnected("b")
        XCTAssertTrue(session.continues(running.generation))
        session.disconnected("a")
        XCTAssertFalse(session.continues(running.generation))
        XCTAssertNil(session.owner)
        // a is gone, so a start finds nobody to consume from.
        XCTAssertNil(session.started())
    }

    func test_a_stale_generation_does_not_continue() {
        var session = SinkSession<String>()
        _ = session.authorised("a")
        guard let first = session.started(), let second = session.started() else {
            return XCTFail("no session")
        }
        XCTAssertFalse(session.continues(first.generation))
        XCTAssertTrue(session.continues(second.generation))
        XCTAssertFalse(session.continues(second.generation &+ 1))
    }

    func test_stop_ends_the_current_session() {
        var session = SinkSession<String>()
        _ = session.authorised("a")
        guard let running = session.started() else { return XCTFail("no session") }
        session.stopped()
        XCTAssertFalse(session.continues(running.generation))
        XCTAssertNil(session.owner)
        // A later start resumes with the newest authorised client.
        XCTAssertEqual(session.started()?.client, "a")
    }
}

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
