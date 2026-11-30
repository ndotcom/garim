// SPDX-License-Identifier: GPL-3.0-or-later

import TestPicture
import XCTest

final class SinkWaitTests: XCTestCase {
    func test_the_wait_doubles_from_4_ms_while_requests_stay_empty_and_stops_at_100_ms() {
        var wait = SinkWait()
        let waits = (0..<8).map { _ in wait.next(delivered: false, moreWaiting: false) }
        let ms: UInt64 = 1_000_000
        XCTAssertEqual(waits, [4, 8, 16, 32, 64, 100, 100, 100].map { $0 * ms })
    }

    func test_a_delivered_sample_resets_the_wait() {
        var wait = SinkWait()
        for _ in 0..<12 { _ = wait.next(delivered: false, moreWaiting: false) }
        let afterSample = wait.next(delivered: true, moreWaiting: false)
        XCTAssertEqual(afterSample, 11_111_111, "a third of a frame interval, as OBS polls")
        XCTAssertEqual(wait.next(delivered: false, moreWaiting: false), 4_000_000)
    }

    func test_no_wait_when_more_samples_are_waiting() {
        var wait = SinkWait()
        XCTAssertEqual(wait.next(delivered: true, moreWaiting: true), 0)
        // An empty request never asks again at once, whatever it claims.
        XCTAssertGreaterThan(wait.next(delivered: false, moreWaiting: true), 0)
    }
}

final class SinkOwnershipTests: XCTestCase {
    /// "a" authorised and started: the usual running session.
    private func running() throws -> (SinkOwnership<String>, SinkSession<String>) {
        var ownership = SinkOwnership<String>()
        _ = ownership.authorize("a")
        let session = try XCTUnwrap(ownership.start())
        return (ownership, session)
    }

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

    func test_a_newer_client_takes_over_a_running_session() throws {
        var (ownership, older) = try running()
        guard let newer = ownership.authorize("b") else { return XCTFail("no takeover") }
        XCTAssertEqual(newer.owner, "b")
        XCTAssertFalse(ownership.isCurrent(older))
        XCTAssertTrue(ownership.isCurrent(newer))
        XCTAssertNil(ownership.start(), "the start after the takeover keeps it")
        XCTAssertTrue(ownership.isCurrent(newer))
    }

    func test_reauthorising_the_owner_begins_a_new_session() throws {
        var (ownership, first) = try running()
        guard let second = ownership.authorize("a") else { return XCTFail("no new session") }
        XCTAssertEqual(second.owner, "a")
        XCTAssertNotEqual(first, second)
        XCTAssertFalse(ownership.isCurrent(first), "the old chain must stop")
        XCTAssertTrue(ownership.isCurrent(second))
    }

    func test_another_clients_disconnect_keeps_the_session() throws {
        var (ownership, session) = try running()
        // "b" is not the owner; "a" is still streaming. Ending and restarting
        // the session for "a" would make `session` stale and fails here.
        XCTAssertNil(ownership.disconnected("b", stillStreaming: ["a", "b"]))
        XCTAssertTrue(ownership.isCurrent(session))
        XCTAssertEqual(ownership.authorized, "a")
    }

    func test_the_owners_disconnect_ends_the_session() throws {
        var (ownership, session) = try running()
        XCTAssertNil(ownership.disconnected("a", stillStreaming: ["a"]), "only itself was left")
        XCTAssertFalse(ownership.isCurrent(session))
        XCTAssertNil(ownership.session)
        XCTAssertNil(ownership.start(), "a client that left does not feed again")
    }

    func test_the_owner_leaving_after_a_takeover_falls_back_to_a_client_still_streaming() throws {
        var (ownership, first) = try running()
        guard let taken = ownership.authorize("b") else { return XCTFail("no takeover") }
        // "b" took over but leaves; "a" never stopped, so no start will come.
        let resumed = ownership.disconnected("b", stillStreaming: ["a", "b"])
        XCTAssertEqual(resumed?.owner, "a")
        XCTAssertEqual(ownership.authorized, "a")
        XCTAssertFalse(ownership.isCurrent(taken))
        XCTAssertFalse(ownership.isCurrent(first), "a fresh session, not the old chain")
        XCTAssertTrue(resumed.map(ownership.isCurrent) ?? false)
    }

    func test_the_authorised_client_leaving_before_any_start_is_forgotten() {
        var ownership = SinkOwnership<String>()
        _ = ownership.authorize("a")
        XCTAssertNil(ownership.disconnected("a", stillStreaming: []))
        XCTAssertNil(ownership.authorized)
        XCTAssertNil(ownership.start())
    }

    func test_the_authorised_client_leaving_before_any_start_hands_over_to_a_streaming_one() {
        var ownership = SinkOwnership<String>()
        _ = ownership.authorize("a")
        XCTAssertEqual(ownership.disconnected("a", stillStreaming: ["c"])?.owner, "c")
    }

    func test_stop_ends_the_session() throws {
        var (ownership, session) = try running()
        ownership.stop()
        XCTAssertFalse(ownership.isCurrent(session))
    }

    func test_stop_forgets_the_feeder() throws {
        var ownership = try running().0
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

    func test_a_handler_of_an_ended_session_does_not_continue_after_a_quick_restart() throws {
        var (ownership, first) = try running()
        ownership.stop()
        _ = ownership.authorize("a")
        guard let second = ownership.start() else { return XCTFail("no second session") }
        XCTAssertEqual(first.owner, second.owner)
        XCTAssertFalse(ownership.isCurrent(first), "the same client, but an ended session")
        XCTAssertTrue(ownership.isCurrent(second))
    }
}
