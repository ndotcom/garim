// SPDX-License-Identifier: GPL-3.0-or-later

import TestPicture
import XCTest

/// A picture area of `size` bytes, pre-filled with `before`, between guard
/// bytes, so a test sees every byte `NeutralPicture.fill` writes and every
/// byte it must leave alone.
private struct GuardedBlock {
    static let guardSize = 256
    static let guardByte: UInt8 = 0x5C
    static let before: UInt8 = 0xAA

    let size: Int
    var bytes: [UInt8]

    init(size: Int) {
        self.size = size
        let guardBytes = [UInt8](repeating: Self.guardByte, count: Self.guardSize)
        bytes = guardBytes + [UInt8](repeating: Self.before, count: size) + guardBytes
    }

    mutating func fill(width: Int, height: Int, bytesPerRow: Int) -> Bool {
        bytes.withUnsafeMutableBytes { raw in
            guard let start = raw.baseAddress else { return false }
            return NeutralPicture.fill(
                into: start + Self.guardSize, bytesPerRow: bytesPerRow, width: width,
                height: height)
        }
    }

    var guardsAreIntact: Bool {
        bytes[..<Self.guardSize].allSatisfy { $0 == Self.guardByte }
            && bytes[(Self.guardSize + size)...].allSatisfy { $0 == Self.guardByte }
    }
}

final class NeutralPictureTests: XCTestCase {
    func test_the_placeholder_is_the_neutral_colour_in_every_pixel() {
        let (width, height) = (1280, 720)
        let bytesPerRow = width * 4 + 64
        var block = GuardedBlock(size: bytesPerRow * height)
        XCTAssertTrue(block.fill(width: width, height: height, bytesPerRow: bytesPerRow))
        // B, G, R 0x80 and A 0xFF in memory order, padding included: the
        // value of garim-core's NEUTRAL_BGRA, written out, not taken from
        // `NeutralPicture.pixel`.
        let expected: [UInt8] = [0x80, 0x80, 0x80, 0xFF]
        let picture = block.bytes[GuardedBlock.guardSize..<(GuardedBlock.guardSize + block.size)]
        let firstWrong = zip(0..., picture).first { $0.1 != expected[$0.0 % 4] }
        XCTAssertNil(firstWrong.map { "byte \($0.0) is \($0.1)" })
        XCTAssertTrue(block.guardsAreIntact)
    }

    func test_bad_geometry_is_refused_and_nothing_is_written() {
        let geometries: [(width: Int, height: Int, bytesPerRow: Int)] = [
            (0, 2, 16),
            (4, 0, 16),
            (4, 2, 4 * 4 - 4),
            (4, 2, 17),
            (4, Int.max / 16 + 1, 16),
        ]
        for geometry in geometries {
            var block = GuardedBlock(size: 32)
            let original = block.bytes
            XCTAssertFalse(
                block.fill(
                    width: geometry.width, height: geometry.height,
                    bytesPerRow: geometry.bytesPerRow), "\(geometry)")
            XCTAssertEqual(block.bytes, original, "\(geometry)")
        }
    }
}
