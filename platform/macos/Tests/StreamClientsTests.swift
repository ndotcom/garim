// SPDX-License-Identifier: GPL-3.0-or-later

import TestPicture
import XCTest

final class StreamClientsTests: XCTestCase {
    func test_the_first_start_makes_the_stream_active() {
        var clients = StreamClients()
        XCTAssertTrue(clients.start())
        XCTAssertEqual(clients.count, 1)
    }

    func test_one_of_two_clients_stopping_keeps_the_stream_running() {
        var clients = StreamClients()
        XCTAssertTrue(clients.start())
        XCTAssertFalse(clients.start())
        XCTAssertFalse(clients.stop())
        XCTAssertEqual(clients.count, 1)
        XCTAssertTrue(clients.stop())
        XCTAssertEqual(clients.count, 0)
    }

    func test_a_stop_without_a_start_stays_at_zero_and_reports_nothing() {
        var clients = StreamClients()
        XCTAssertFalse(clients.stop())
        XCTAssertEqual(clients.count, 0)
        XCTAssertTrue(clients.start())
    }

    func test_a_start_after_the_last_stop_makes_the_stream_active_again() {
        var clients = StreamClients()
        XCTAssertTrue(clients.start())
        XCTAssertTrue(clients.stop())
        XCTAssertTrue(clients.start())
        XCTAssertEqual(clients.count, 1)
    }
}
