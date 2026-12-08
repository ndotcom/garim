// SPDX-License-Identifier: GPL-3.0-or-later

import CoreMedia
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

final class BufferMatchTests: XCTestCase {
    private func surfaceBuffer(width: Int = 1280, height: Int = 720) throws -> CVPixelBuffer {
        let attributes =
            [kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary] as CFDictionary
        var buffer: CVPixelBuffer?
        let status = CVPixelBufferCreate(
            kCFAllocatorDefault, width, height, kCVPixelFormatType_32BGRA, attributes, &buffer)
        XCTAssertEqual(status, kCVReturnSuccess)
        return try XCTUnwrap(buffer)
    }

    /// The source stream's description: BGRA 1280x720, no extensions.
    private func streamFormat() throws -> CMVideoFormatDescription {
        var format: CMVideoFormatDescription?
        let status = CMVideoFormatDescriptionCreate(
            allocator: kCFAllocatorDefault, codecType: kCVPixelFormatType_32BGRA, width: 1280,
            height: 720, extensions: nil, formatDescriptionOut: &format)
        XCTAssertEqual(status, noErr)
        return try XCTUnwrap(format)
    }

    func test_a_plain_buffer_of_the_stream_format_is_accepted() throws {
        XCTAssertTrue(BufferCheck.accepts(try surfaceBuffer(), streamFormat: try streamFormat()))
    }

    func test_a_buffer_of_another_size_is_refused() throws {
        let small = try surfaceBuffer(width: 640, height: 480)
        XCTAssertFalse(BufferCheck.accepts(small, streamFormat: try streamFormat()))
    }

    func test_a_buffer_with_colour_attachments_is_refused_because_it_could_not_be_sent() throws {
        let buffer = try surfaceBuffer()
        let format = try streamFormat()
        CVBufferSetAttachment(
            buffer, kCVImageBufferColorPrimariesKey, kCVImageBufferColorPrimaries_ITU_R_709_2,
            .shouldPropagate)
        XCTAssertFalse(BufferCheck.accepts(buffer, streamFormat: format))
        // Why: a sample of this buffer with the stream's description fails.
        var timing = CMSampleTimingInfo(
            duration: .invalid, presentationTimeStamp: .zero, decodeTimeStamp: .invalid)
        var sample: CMSampleBuffer?
        let status = CMSampleBufferCreateForImageBuffer(
            allocator: kCFAllocatorDefault, imageBuffer: buffer, dataReady: true,
            makeDataReadyCallback: nil, refcon: nil, formatDescription: format,
            sampleTiming: &timing, sampleBufferOut: &sample)
        XCTAssertNotEqual(status, noErr)
    }
}

final class FrameTimerRuleTests: XCTestCase {
    func test_no_readers_with_a_timer_stops_it() {
        XCTAssertEqual(FrameTimerRule.change(readers: 0, timerRunning: true), .stop)
    }

    func test_readers_without_a_timer_start_it() {
        XCTAssertEqual(FrameTimerRule.change(readers: 1, timerRunning: false), .start)
        XCTAssertEqual(FrameTimerRule.change(readers: 3, timerRunning: false), .start)
    }

    func test_otherwise_nothing_changes() {
        XCTAssertNil(FrameTimerRule.change(readers: 0, timerRunning: false))
        XCTAssertNil(FrameTimerRule.change(readers: 2, timerRunning: true))
    }
}

final class FedAgeTests: XCTestCase {
    private let ms: UInt64 = 1_000_000
    private let timeout = FramePolicy.timeout

    func test_a_sample_queued_100_ms_before_it_is_taken_is_shown_for_at_most_233_ms_more() {
        let arrival: UInt64 = 50_000 * ms
        let hostNow: UInt64 = 7_000 * ms
        let verdict = FedAge.judge(
            arrival: arrival, hostNow: hostNow, presented: hostNow - 100 * ms, timeout: timeout)
        guard case .keep(let showableFrom) = verdict else { return XCTFail("\(verdict)") }
        XCTAssertEqual(showableFrom, arrival - 100 * ms)
        let lastShown = arrival + timeout - 100 * ms
        XCTAssertEqual(
            FramePolicy.choose(now: lastShown, newestArrival: showableFrom, timeout: timeout), .fed)
        XCTAssertEqual(
            FramePolicy.choose(now: lastShown + 1, newestArrival: showableFrom, timeout: timeout),
            .placeholder, "never longer than the timeout after it was queued")
    }

    func test_a_sample_older_than_the_timeout_at_take_is_refused() {
        let hostNow: UInt64 = 7_000 * ms
        XCTAssertEqual(
            FedAge.judge(
                arrival: 50_000 * ms, hostNow: hostNow, presented: hostNow - timeout - 1,
                timeout: timeout), .tooOld)
        XCTAssertEqual(
            FedAge.judge(
                arrival: 50_000 * ms, hostNow: hostNow, presented: hostNow - timeout,
                timeout: timeout), .keep(showableFrom: 50_000 * ms - timeout))
    }

    func test_a_timestamp_in_the_future_gives_the_arrival_unchanged() {
        XCTAssertEqual(
            FedAge.judge(
                arrival: 50_000 * ms, hostNow: 7_000 * ms, presented: 9_000 * ms, timeout: timeout),
            .keep(showableFrom: 50_000 * ms))
    }

    func test_an_invalid_timestamp_is_refused() {
        XCTAssertEqual(
            FedAge.judge(
                arrival: 50_000 * ms, hostNow: 7_000 * ms, presented: nil, timeout: timeout),
            .badTimestamp)
    }

    func test_small_clock_values_do_not_underflow() {
        // Queued 200 ms ago by the host clock, but the staleness clock reads
        // only 50 ms: the frame is showable from 0, not from a wrapped value.
        XCTAssertEqual(
            FedAge.judge(
                arrival: 50 * ms, hostNow: 300 * ms, presented: 100 * ms, timeout: timeout),
            .keep(showableFrom: 0))
        XCTAssertEqual(
            FedAge.judge(arrival: 0, hostNow: 0, presented: 0, timeout: timeout),
            .keep(showableFrom: 0))
    }
}

final class HostTimeTests: XCTestCase {
    func test_nanoseconds_of_a_negative_or_invalid_time_is_nil() {
        XCTAssertNil(HostTime.nanoseconds(.invalid))
        XCTAssertNil(HostTime.nanoseconds(.indefinite))
        XCTAssertNil(HostTime.nanoseconds(.positiveInfinity))
        XCTAssertNil(HostTime.nanoseconds(CMTime(value: -1, timescale: 30)))
        XCTAssertEqual(HostTime.nanoseconds(CMTime(value: 3, timescale: 2)), 1_500_000_000)
        XCTAssertEqual(HostTime.nanoseconds(.zero), 0)
    }
}
