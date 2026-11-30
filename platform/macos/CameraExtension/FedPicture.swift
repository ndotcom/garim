// SPDX-License-Identifier: GPL-3.0-or-later

/// A 64-bit value as two rows of 32 square blocks across a BGRA picture,
/// most significant bit first (row 0 holds bits 63 to 32), white for 1 and
/// black for 0. The blocks have the side and pitch of `TestPicture`'s
/// frame-index blocks, which survived the browsers' colour conversion in
/// part 1, and no margin: 32 blocks span 1272 of 1280 columns.
public enum BlockCode {
    public static let blocksPerRow = 32
    /// Columns and rows the code covers from column 0 and row `top`.
    public static let width = (blocksPerRow - 1) * TestPicture.blockPitch + TestPicture.blockSide
    public static let height = TestPicture.blockPitch + TestPicture.blockSide

    public static let one: UInt32 = 0xFFFF_FFFF
    public static let zero: UInt32 = 0xFF00_0000

    /// Whether a code at row `top` fits in the picture, and `bytesPerRow`
    /// can be a BGRA row of `width` pixels.
    static func fits(bytesPerRow: Int, width: Int, height: Int, top: Int) -> Bool {
        top >= 0 && width >= Self.width && height >= Self.height && top <= height - Self.height
            && bytesPerRow % 4 == 0 && bytesPerRow / 4 >= width
    }

    /// Draws `value` into a locked BGRA picture; only the block pixels are
    /// written. Returns false and writes nothing when the code does not fit.
    public static func draw(
        _ value: UInt64, into base: UnsafeMutableRawPointer, bytesPerRow: Int, width: Int,
        height: Int, top: Int
    ) -> Bool {
        guard fits(bytesPerRow: bytesPerRow, width: width, height: height, top: top) else {
            return false
        }
        for bit in 0..<64 {
            let colour = (value >> (63 - bit)) & 1 == 1 ? one : zero
            let (x, y) = origin(of: bit, top: top)
            for row in y..<(y + TestPicture.blockSide) {
                for column in x..<(x + TestPicture.blockSide) {
                    base.storeBytes(
                        of: colour.littleEndian, toByteOffset: row * bytesPerRow + column * 4,
                        as: UInt32.self)
                }
            }
        }
        return true
    }

    /// Reads the code back from the centre pixel of each block: a block is 1
    /// when the mean of its blue, green and red is above the middle. Nil when
    /// the code does not fit; any picture that fits decodes to some value.
    public static func decode(
        from base: UnsafeRawPointer, bytesPerRow: Int, width: Int, height: Int, top: Int
    ) -> UInt64? {
        guard fits(bytesPerRow: bytesPerRow, width: width, height: height, top: top) else {
            return nil
        }
        var value: UInt64 = 0
        for bit in 0..<64 {
            let (x, y) = origin(of: bit, top: top)
            let offset =
                (y + TestPicture.blockSide / 2) * bytesPerRow + (x + TestPicture.blockSide / 2) * 4
            let sum = (0..<3).reduce(0) {
                $0 + Int(base.load(fromByteOffset: offset + $1, as: UInt8.self))
            }
            value = value << 1 | (sum > 3 * 0x80 ? 1 : 0)
        }
        return value
    }

    private static func origin(of bit: Int, top: Int) -> (x: Int, y: Int) {
        (
            (bit % blocksPerRow) * TestPicture.blockPitch,
            top + (bit / blocksPerRow) * TestPicture.blockPitch
        )
    }
}

/// The picture the spike's feeder sends into the sink: a dark blue field
/// (so a reader tells it from the placeholder's grey), the frame number as
/// a `BlockCode` at row 16 and the wall clock in milliseconds since 1970 as
/// a `BlockCode` at row 112. Synthetic; no allocation.
public enum FedPicture {
    /// Blue 0x40, green and red 0, read as a little-endian `UInt32`.
    public static let background: UInt32 = 0xFF00_0040
    public static let frameNumberTop = 16
    public static let wallClockTop = 112

    /// Draws into a locked BGRA picture of `height` rows of `bytesPerRow`
    /// bytes. Every byte of every row is written, row padding as zero.
    /// Returns false and writes nothing when the two codes do not fit.
    public static func draw(
        into base: UnsafeMutableRawPointer, bytesPerRow: Int, width: Int, height: Int,
        frameNumber: UInt64, wallClockMs: UInt64
    ) -> Bool {
        // The lower code fitting implies the upper one fits.
        guard
            BlockCode.fits(
                bytesPerRow: bytesPerRow, width: width, height: height, top: wallClockTop)
        else { return false }
        for y in 0..<height {
            let row = base + y * bytesPerRow
            for x in 0..<width {
                row.storeBytes(of: background.littleEndian, toByteOffset: x * 4, as: UInt32.self)
            }
            for offset in (width * 4)..<bytesPerRow {
                row.storeBytes(of: 0, toByteOffset: offset, as: UInt8.self)
            }
        }
        for (value, top) in [(frameNumber, frameNumberTop), (wallClockMs, wallClockTop)] {
            _ = BlockCode.draw(
                value, into: base, bytesPerRow: bytesPerRow, width: width, height: height, top: top)
        }
        return true
    }
}
