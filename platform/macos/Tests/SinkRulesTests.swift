// SPDX-License-Identifier: GPL-3.0-or-later

import TestPicture
import XCTest

final class SinkWaitTests: XCTestCase {
    func test_the_wait_grows_while_requests_stay_empty_and_stops_at_the_cap() {
        var wait = SinkWait()
        var waits: [UInt64] = []
        for _ in 0..<12 { waits.append(wait.next(delivered: false, moreWaiting: false)) }
        XCTAssertEqual(waits.first, SinkWait.firstEmptyWait)
        XCTAssertGreaterThan(SinkWait.firstEmptyWait, 0)
        for (earlier, later) in zip(waits, waits.dropFirst()) {
            XCTAssertTrue(later > earlier || later == SinkWait.cap, "\(waits)")
        }
        XCTAssertEqual(waits.last, SinkWait.cap)
        XCTAssertEqual(SinkWait.cap, 100_000_000)
    }

    func test_a_delivered_sample_resets_the_wait() {
        var wait = SinkWait()
        for _ in 0..<12 { _ = wait.next(delivered: false, moreWaiting: false) }
        let afterSample = wait.next(delivered: true, moreWaiting: false)
        XCTAssertGreaterThan(afterSample, 0)
        XCTAssertLessThan(afterSample, 33_333_333, "the rest must be shorter than a frame interval")
        XCTAssertEqual(wait.next(delivered: false, moreWaiting: false), SinkWait.firstEmptyWait)
    }

    func test_no_wait_when_more_samples_are_waiting() {
        var wait = SinkWait()
        XCTAssertEqual(wait.next(delivered: true, moreWaiting: true), 0)
        // An empty request never asks again at once, whatever it claims.
        XCTAssertGreaterThan(wait.next(delivered: false, moreWaiting: true), 0)
    }
}

final class SinkOwnershipTests: XCTestCase {
    func test_start_begins_a_session_for_the_newest_authorised_client() {
        var ownership = SinkOwnership<String>()
        XCTAssertNil(ownership.start(), "no client was authorised")
        XCTAssertNil(ownership.authorize("a"), "nothing is feeding yet")
        XCTAssertNil(ownership.authorize("b"))
        let session = ownership.start()
        XCTAssertEqual(session?.owner, "b")
        XCTAssertNil(ownership.start(), "a second start keeps the running session")
        XCTAssertTrue(session.map(ownership.isCurrent) ?? false)
    }

    func test_a_newer_client_takes_over_a_running_session() {
        var ownership = SinkOwnership<String>()
        _ = ownership.authorize("a")
        guard let older = ownership.start() else { return XCTFail("no session") }
        guard let newer = ownership.authorize("b") else { return XCTFail("no takeover") }
        XCTAssertEqual(newer.owner, "b")
        XCTAssertFalse(ownership.isCurrent(older))
        XCTAssertTrue(ownership.isCurrent(newer))
        XCTAssertNil(ownership.start(), "the start after the takeover keeps it")
        XCTAssertTrue(ownership.isCurrent(newer))
    }

    func test_another_clients_disconnect_keeps_the_session() {
        var ownership = SinkOwnership<String>()
        _ = ownership.authorize("a")
        guard let session = ownership.start() else { return XCTFail("no session") }
        ownership.disconnected("b")
        XCTAssertTrue(ownership.isCurrent(session))
        ownership.disconnected("a")
        XCTAssertFalse(ownership.isCurrent(session))
        XCTAssertNil(ownership.start(), "a client that left does not feed again")
    }

    func test_stop_ends_the_session() {
        var ownership = SinkOwnership<String>()
        _ = ownership.authorize("a")
        guard let session = ownership.start() else { return XCTFail("no session") }
        ownership.stop()
        XCTAssertFalse(ownership.isCurrent(session))
    }

    func test_stop_forgets_the_feeder() {
        var ownership = SinkOwnership<String>()
        _ = ownership.authorize("a")
        _ = ownership.start()
        ownership.stop()
        XCTAssertNil(ownership.authorized)
        XCTAssertNil(ownership.start(), "a start after stop needs a feeder again")
    }

    func test_start_without_an_authorised_feeder_takes_the_streams_first_client() {
        var ownership = SinkOwnership<String>()
        XCTAssertNil(ownership.start(fallback: nil))
        let session = ownership.start(fallback: "c")
        XCTAssertEqual(session?.owner, "c")
        XCTAssertEqual(ownership.authorized, "c")
        _ = ownership.authorize("d")
        XCTAssertEqual(
            ownership.start(fallback: "c")?.owner, nil,
            "d took over at authorisation; the fallback is not used while a feeder is known")
        XCTAssertEqual(ownership.session?.owner, "d")
    }

    func test_a_handler_of_an_ended_session_does_not_continue_after_a_quick_restart() {
        var ownership = SinkOwnership<String>()
        _ = ownership.authorize("a")
        guard let first = ownership.start() else { return XCTFail("no session") }
        ownership.stop()
        _ = ownership.authorize("a")
        guard let second = ownership.start() else { return XCTFail("no second session") }
        XCTAssertEqual(first.owner, second.owner)
        XCTAssertFalse(ownership.isCurrent(first), "the same client, but an ended session")
        XCTAssertTrue(ownership.isCurrent(second))
    }
}
