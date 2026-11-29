// SPDX-License-Identifier: GPL-3.0-or-later

import TestPicture
import XCTest

/// A heap buffer for one picture, with padding at the end of every row and
/// guard bytes before and after, so a test sees every byte `draw` writes.
private struct Canvas {
    static let guardSize = 256
    static let guardByte: UInt8 = 0x5C

    let width: Int
    let height: Int
    let bytesPerRow: Int
    var bytes: [UInt8]

    init(width: Int = 1280, height: Int = 720, padding: Int = 64, fill: UInt8 = 0xAA) {
        self.width = width
        self.height = height
        bytesPerRow = width * 4 + padding
        bytes = [UInt8](
            repeating: Canvas.guardByte, count: bytesPerRow * height + 2 * Canvas.guardSize)
        for index in Canvas.guardSize..<(Canvas.guardSize + bytesPerRow * height) {
            bytes[index] = fill
        }
    }

    mutating func draw(frameIndex: UInt64, bytesPerRow: Int? = nil) -> Bool {
        let (width, height, rowBytes) = (self.width, self.height, bytesPerRow ?? self.bytesPerRow)
        return bytes.withUnsafeMutableBytes { raw in
            guard let start = raw.baseAddress else { return false }
            return TestPicture.draw(
                into: start + Canvas.guardSize, bytesPerRow: rowBytes, width: width,
                height: height, frameIndex: frameIndex)
        }
    }

    /// The picture without the guard bytes.
    var picture: ArraySlice<UInt8> {
        bytes[Canvas.guardSize..<(Canvas.guardSize + bytesPerRow * height)]
    }

    func pixel(x: Int, y: Int) -> UInt32 {
        let offset = Canvas.guardSize + y * bytesPerRow + x * 4
        return UInt32(bytes[offset]) | UInt32(bytes[offset + 1]) << 8
            | UInt32(bytes[offset + 2]) << 16 | UInt32(bytes[offset + 3]) << 24
    }

    /// The columns of row 0 that hold the bar colour (row 0 is above the
    /// frame-index blocks).
    func barColumns() -> [Int] {
        (0..<width).filter { pixel(x: $0, y: 0) == TestPicture.bar }
    }

    /// The bits the blocks show, most significant (leftmost) first.
    func blockBits() -> [Bool?] {
        let y = height - TestPicture.blockMargin - TestPicture.blockSide / 2
        return (0..<8).map { block in
            let x =
                TestPicture.blockMargin + block * TestPicture.blockPitch + TestPicture.blockSide / 2
            switch pixel(x: x, y: y) {
            case TestPicture.bitOn: return true
            case TestPicture.bitOff: return false
            default: return nil
            }
        }
    }
}

final class TestPictureTests: XCTestCase {
    func test_every_byte_is_written() {
        var pictures: [ArraySlice<UInt8>] = []
        for fill: UInt8 in [0x00, 0xAA, 0xFF] {
            var canvas = Canvas(fill: fill)
            XCTAssertTrue(canvas.draw(frameIndex: 37))
            pictures.append(canvas.picture)
        }
        // Compared as booleans: a failure would otherwise print 3.7 MB.
        XCTAssertTrue(pictures[0] == pictures[1], "0x00 and 0xAA pre-fills differ")
        XCTAssertTrue(pictures[1] == pictures[2], "0xAA and 0xFF pre-fills differ")
    }

    func test_row_padding_is_zero() {
        var canvas = Canvas(fill: 0xAA)
        XCTAssertTrue(canvas.draw(frameIndex: 0))
        for y in 0..<canvas.height {
            let start = Canvas.guardSize + y * canvas.bytesPerRow + canvas.width * 4
            let padding = canvas.bytes[start..<(start + canvas.bytesPerRow - canvas.width * 4)]
            XCTAssertTrue(padding.allSatisfy { $0 == 0 }, "row \(y)")
        }
    }

    func test_every_pixel_alpha_is_0xFF() {
        var canvas = Canvas()
        XCTAssertTrue(canvas.draw(frameIndex: 0xA5))
        for y in 0..<canvas.height {
            for x in 0..<canvas.width where canvas.pixel(x: x, y: y) >> 24 != 0xFF {
                XCTFail("pixel (\(x), \(y)) is not opaque")
                return
            }
        }
    }

    func test_the_bar_moves_with_the_frame_index() {
        var canvas = Canvas()
        XCTAssertTrue(canvas.draw(frameIndex: 0))
        XCTAssertEqual(canvas.barColumns(), Array(0..<16))
        XCTAssertTrue(canvas.draw(frameIndex: 1))
        XCTAssertEqual(canvas.barColumns(), Array(8..<24))
        // 1280 / 8 frames later the bar is back at the left edge.
        XCTAssertTrue(canvas.draw(frameIndex: 160))
        XCTAssertEqual(canvas.barColumns(), Array(0..<16))
        XCTAssertTrue(canvas.draw(frameIndex: 161))
        XCTAssertEqual(canvas.barColumns(), Array(8..<24))
    }

    func test_the_bar_is_clipped_at_the_right_edge() {
        var canvas = Canvas()
        XCTAssertTrue(canvas.draw(frameIndex: 159))
        XCTAssertEqual(canvas.barColumns(), Array(1272..<1280))
    }

    func test_a_huge_frame_index_does_not_overflow() {
        var canvas = Canvas()
        // UInt64.max % 1280 == 255, and 255 * 8 % 1280 == 760.
        XCTAssertTrue(canvas.draw(frameIndex: UInt64.max))
        XCTAssertEqual(canvas.barColumns(), Array(760..<776))
    }

    func test_the_frame_index_blocks_encode_the_low_eight_bits() {
        var canvas = Canvas()
        let cases: [(UInt64, [Bool])] = [
            (0, [false, false, false, false, false, false, false, false]),
            (1, [false, false, false, false, false, false, false, true]),
            (255, [true, true, true, true, true, true, true, true]),
            (256, [false, false, false, false, false, false, false, false]),
        ]
        for (frameIndex, bits) in cases {
            XCTAssertTrue(canvas.draw(frameIndex: frameIndex))
            XCTAssertEqual(canvas.blockBits(), bits, "frame \(frameIndex)")
        }
    }

    func test_the_blocks_are_drawn_over_the_bar() {
        // Frame 0's bar covers columns 0..<16, which crosses block 7's left
        // margin and its first 8 columns; the block, not the bar, wins.
        var canvas = Canvas()
        XCTAssertTrue(canvas.draw(frameIndex: 0))
        let y = canvas.height - TestPicture.blockMargin - 1
        XCTAssertEqual(canvas.pixel(x: TestPicture.blockMargin, y: y), TestPicture.bitOff)
    }

    func test_drawing_does_not_touch_memory_outside_the_buffer() {
        var canvas = Canvas()
        XCTAssertTrue(canvas.draw(frameIndex: 159))
        let size = canvas.bytesPerRow * canvas.height
        XCTAssertTrue(canvas.bytes[..<Canvas.guardSize].allSatisfy { $0 == Canvas.guardByte })
        XCTAssertTrue(
            canvas.bytes[(Canvas.guardSize + size)...].allSatisfy { $0 == Canvas.guardByte })
    }

    func test_a_small_picture_is_clipped_not_overrun() {
        // Smaller than the block row: the blocks are clipped to the picture.
        var canvas = Canvas(width: 20, height: 10, padding: 4)
        XCTAssertTrue(canvas.draw(frameIndex: 255))
        let size = canvas.bytesPerRow * canvas.height
        XCTAssertTrue(canvas.bytes[..<Canvas.guardSize].allSatisfy { $0 == Canvas.guardByte })
        XCTAssertTrue(
            canvas.bytes[(Canvas.guardSize + size)...].allSatisfy { $0 == Canvas.guardByte })
        XCTAssertFalse(canvas.picture.contains(0xAA))
    }

    func test_bad_geometry_is_refused_and_nothing_is_written() {
        var canvas = Canvas(padding: 0)
        let before = canvas.bytes
        XCTAssertFalse(canvas.draw(frameIndex: 0, bytesPerRow: canvas.width * 4 - 4))
        XCTAssertFalse(canvas.draw(frameIndex: 0, bytesPerRow: canvas.width * 4 + 2))
        XCTAssertFalse(canvas.draw(frameIndex: 0, bytesPerRow: -4))
        XCTAssertTrue(canvas.bytes == before, "bytes changed")

        for (width, height) in [(0, 0), (4, 0), (0, 4)] {
            var empty = Canvas(width: width, height: height, padding: 0)
            XCTAssertFalse(empty.draw(frameIndex: 0), "\(width)x\(height)")
        }
    }

    func test_a_width_whose_bar_offset_would_overflow_is_refused_before_any_write() {
        // One past the largest width for which (width - 1) * barStep fits in
        // an Int. bytesPerRow is consistent with it, so only the width guard
        // can refuse; the 16-byte buffer would be overrun if anything were
        // written.
        let width = Int.max / TestPicture.barStep + 1
        var bytes = [UInt8](repeating: 0xAA, count: 16)
        let drawn = bytes.withUnsafeMutableBytes { raw in
            raw.baseAddress.map {
                TestPicture.draw(
                    into: $0, bytesPerRow: width * 4, width: width, height: 1,
                    frameIndex: UInt64.max)
            }
        }
        XCTAssertEqual(drawn, false)
        XCTAssertTrue(bytes.allSatisfy { $0 == 0xAA })
    }
}
