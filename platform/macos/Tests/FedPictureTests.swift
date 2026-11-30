// SPDX-License-Identifier: GPL-3.0-or-later

import TestPicture
import XCTest

/// A BGRA picture on the heap with row padding, as a pixel buffer has.
private struct Picture {
    let width: Int
    let height: Int
    let bytesPerRow: Int
    var bytes: [UInt8]

    init(width: Int = 1280, height: Int = 720, padding: Int = 64, fill: UInt8 = 0x55) {
        self.width = width
        self.height = height
        bytesPerRow = width * 4 + padding
        bytes = [UInt8](repeating: fill, count: bytesPerRow * height)
    }

    mutating func drawCode(_ value: UInt64, top: Int, bytesPerRow: Int? = nil) -> Bool {
        let (width, height, rowBytes) = (self.width, self.height, bytesPerRow ?? self.bytesPerRow)
        return bytes.withUnsafeMutableBytes { raw in
            raw.baseAddress.map {
                BlockCode.draw(
                    value, into: $0, bytesPerRow: rowBytes, width: width, height: height, top: top)
            } ?? false
        }
    }

    func decodeCode(top: Int) -> UInt64? {
        bytes.withUnsafeBytes { raw in
            raw.baseAddress.flatMap {
                BlockCode.decode(
                    from: $0, bytesPerRow: bytesPerRow, width: width, height: height, top: top)
            }
        }
    }

    mutating func drawFed(frameNumber: UInt64, wallClockMs: UInt64) -> Bool {
        let (width, height, rowBytes) = (self.width, self.height, bytesPerRow)
        return bytes.withUnsafeMutableBytes { raw in
            raw.baseAddress.map {
                FedPicture.draw(
                    into: $0, bytesPerRow: rowBytes, width: width, height: height,
                    frameNumber: frameNumber, wallClockMs: wallClockMs)
            } ?? false
        }
    }

    func pixel(x: Int, y: Int) -> UInt32 {
        let offset = y * bytesPerRow + x * 4
        return UInt32(bytes[offset]) | UInt32(bytes[offset + 1]) << 8
            | UInt32(bytes[offset + 2]) << 16 | UInt32(bytes[offset + 3]) << 24
    }
}

final class BlockCodeTests: XCTestCase {
    // Milliseconds since 1970 in late 2026, a value of the size the feeder sends.
    private let wallClock: UInt64 = 1_795_867_200_123

    func test_block_code_round_trips() {
        for value in [0, 1, UInt64.max, wallClock, 0x8000_0000_0000_0001] {
            var picture = Picture()
            XCTAssertTrue(picture.drawCode(value, top: 16))
            XCTAssertEqual(picture.decodeCode(top: 16), value, "\(value)")
        }
    }

    func test_block_code_refuses_a_picture_too_small() {
        let cases: [(width: Int, height: Int, top: Int)] = [
            (1271, 720, 0),  // the 32nd block does not fit
            (1280, 71, 0),  // the second row does not fit
            (1280, 720, 649),  // the second row runs past the bottom
            (1280, 720, -1),
        ]
        for (width, height, top) in cases {
            var picture = Picture(width: width, height: height)
            let before = picture.bytes
            XCTAssertFalse(picture.drawCode(UInt64.max, top: top), "\(width)x\(height) at \(top)")
            XCTAssertTrue(picture.bytes == before, "bytes changed for \(width)x\(height) at \(top)")
            XCTAssertNil(picture.decodeCode(top: top))
        }
        var picture = Picture()
        XCTAssertFalse(picture.drawCode(1, top: 0, bytesPerRow: 1280 * 4 - 4))
        XCTAssertFalse(picture.drawCode(1, top: 0, bytesPerRow: 1280 * 4 + 2))
    }

    func test_block_code_decode_tolerates_colour_drift() {
        var picture = Picture()
        XCTAssertTrue(picture.drawCode(wallClock, top: 112))
        // What a browser's colour conversion can make of white and black.
        for index in picture.bytes.indices where index % 4 != 3 {
            switch picture.bytes[index] {
            case 0xFF: picture.bytes[index] = 0xD0
            case 0x00: picture.bytes[index] = 0x30
            default: break
            }
        }
        XCTAssertEqual(picture.decodeCode(top: 112), wallClock)
    }
}

final class FedPictureTests: XCTestCase {
    func test_fed_picture_writes_every_byte() {
        var pictures: [[UInt8]] = []
        for fill: UInt8 in [0x00, 0xAA, 0xFF] {
            var picture = Picture(fill: fill)
            XCTAssertTrue(picture.drawFed(frameNumber: 77, wallClockMs: 1_795_867_200_123))
            pictures.append(picture.bytes)
        }
        // Compared as booleans: a failure would otherwise print 3.7 MB.
        XCTAssertTrue(pictures[0] == pictures[1], "0x00 and 0xAA pre-fills differ")
        XCTAssertTrue(pictures[1] == pictures[2], "0xAA and 0xFF pre-fills differ")
        let picture = Picture(fill: 0xAA)
        var drawn = picture
        XCTAssertTrue(drawn.drawFed(frameNumber: 0, wallClockMs: 0))
        for y in 0..<drawn.height {
            let start = y * drawn.bytesPerRow + drawn.width * 4
            let padding = drawn.bytes[start..<((y + 1) * drawn.bytesPerRow)]
            XCTAssertTrue(padding.allSatisfy { $0 == 0 }, "row \(y)")
        }
    }

    func test_fed_picture_carries_both_values() {
        var picture = Picture()
        XCTAssertTrue(picture.drawFed(frameNumber: 12345, wallClockMs: 1_795_867_200_123))
        XCTAssertEqual(picture.decodeCode(top: FedPicture.frameNumberTop), 12345)
        XCTAssertEqual(picture.decodeCode(top: FedPicture.wallClockTop), 1_795_867_200_123)
        XCTAssertEqual(picture.pixel(x: 640, y: 360), FedPicture.background)
        // Blue, so the page tells it from the placeholder's grey.
        XCTAssertEqual(FedPicture.background, 0xFF00_0040)
    }

    func test_fed_picture_refuses_a_picture_too_small() {
        var picture = Picture(width: 640, height: 480)
        let before = picture.bytes
        XCTAssertFalse(picture.drawFed(frameNumber: 1, wallClockMs: 1))
        XCTAssertTrue(picture.bytes == before, "bytes changed")
    }
}
