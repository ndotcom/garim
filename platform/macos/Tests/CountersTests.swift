// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMedia
import TestPicture
import XCTest

final class CountersTests: XCTestCase {
    private func decoded(_ counters: Counters) -> [String: Any]? {
        try? JSONSerialization.jsonObject(with: Data(counters.json().utf8)) as? [String: Any]
    }

    func test_json_has_the_documented_keys_and_at_most_four_feeders() {
        var counters = Counters()
        counters.received = 7
        counters.delay.add(sentAt: 30, enqueuedAt: 10)
        for pid: Int32 in 1...6 { counters.addFeeder(signingID: pid == 6 ? nil : "tool", pid: pid) }
        guard let object = decoded(counters) else { return XCTFail("not a JSON object") }
        XCTAssertEqual(
            Set(object.keys),
            [
                "received", "dropped", "droppedAfterSleep", "fedTicks", "resends",
                "changedWhileHeld", "placeholderTicks", "spareTicks", "skippedTicks",
                "badTimestamps", "delayNs", "feeders", "droppedEndedSession",
                "droppedQueuedTooLong",
            ])
        XCTAssertEqual(object["received"] as? Int, 7)
        let delay = object["delayNs"] as? [String: Any]
        XCTAssertEqual(delay.map { Set($0.keys) }, ["count", "min", "median", "max"])
        XCTAssertEqual(delay?["median"] as? Int, 20)
        let feeders = object["feeders"] as? [[String: Any]]
        XCTAssertEqual(feeders?.compactMap { $0["pid"] as? Int }, [3, 4, 5, 6])
        XCTAssertTrue(feeders?.last?["signingID"] is NSNull)
        XCTAssertEqual(feeders?.first?["signingID"] as? String, "tool")
    }

    func test_json_of_empty_counters_has_a_delay_count_of_zero() {
        let delay = decoded(Counters())?["delayNs"] as? [String: Any]
        XCTAssertEqual(delay?["count"] as? Int, 0)
    }

    func test_nanoseconds_of_a_negative_or_invalid_time_is_nil() {
        XCTAssertNil(HostTime.nanoseconds(.invalid))
        XCTAssertNil(HostTime.nanoseconds(.indefinite))
        XCTAssertNil(HostTime.nanoseconds(.positiveInfinity))
        XCTAssertNil(HostTime.nanoseconds(CMTime(value: -1, timescale: 30)))
        XCTAssertEqual(HostTime.nanoseconds(CMTime(value: 3, timescale: 2)), 1_500_000_000)
        XCTAssertEqual(HostTime.nanoseconds(.zero), 0)
    }
}
