// SPDX-License-Identifier: GPL-3.0-or-later

/// The synthetic picture the spike's camera extension sent; `BlockCode`
/// keeps its block geometry. A dark grey field, a white vertical bar that
/// moves `barStep` px per frame, and the low eight bits of the frame index
/// as blocks along the bottom edge (bit 7 leftmost; drawn last, so they win
/// over the bar). No text, so the picture is checkable byte by byte; no
/// allocation.
///
/// Pixels are 32-bit BGRA; the colours are the pixel read as a little-endian
/// `UInt32` (0xAARRGGBB).
public enum TestPicture {
    public static let barWidth = 16
    public static let barStep = 8
    public static let blockSide = 32
    public static let blockPitch = 40
    public static let blockMargin = 8

    public static let background: UInt32 = 0xFF20_2020
    public static let bar: UInt32 = 0xFFFF_FFFF
    public static let bitOn: UInt32 = 0xFFFF_FFFF
    public static let bitOff: UInt32 = 0xFF00_0000

    /// Draws frame `frameIndex` into a locked BGRA buffer of `height` rows of
    /// `bytesPerRow` bytes starting at `base`. Every byte of every row is
    /// written, row padding as zero; nothing outside the rows is touched.
    ///
    /// Returns false and writes nothing when the geometry cannot be a BGRA
    /// buffer: a dimension not positive, a width above `Int.max / barStep`
    /// (the bar offset would overflow), or `bytesPerRow` smaller than
    /// `width * 4` or not a multiple of 4.
    public static func draw(
        into base: UnsafeMutableRawPointer, bytesPerRow: Int, width: Int, height: Int,
        frameIndex: UInt64
    ) -> Bool {
        guard width > 0, width <= Int.max / barStep, height > 0, bytesPerRow % 4 == 0,
            bytesPerRow / 4 >= width
        else { return false }
        // (i * step) mod w == ((i mod w) * step) mod w, without overflow.
        let barStart = Int(frameIndex % UInt64(width)) * barStep % width
        let bars = barStart..<min(barStart + barWidth, width)
        let blockRows = (height - blockMargin - blockSide)..<(height - blockMargin)
        for y in 0..<height {
            let row = base + y * bytesPerRow
            fill(row, 0..<width, background)
            fill(row, bars, bar)
            if blockRows.contains(y) {
                drawBlocks(row, width: width, bits: UInt8(truncatingIfNeeded: frameIndex))
            }
            for offset in (width * 4)..<bytesPerRow {
                row.storeBytes(of: 0, toByteOffset: offset, as: UInt8.self)
            }
        }
        return true
    }

    private static func drawBlocks(_ row: UnsafeMutableRawPointer, width: Int, bits: UInt8) {
        for block in 0..<8 {
            let start = blockMargin + block * blockPitch
            let on = bits & (0x80 >> block) != 0
            fill(row, min(start, width)..<min(start + blockSide, width), on ? bitOn : bitOff)
        }
    }

    private static func fill(
        _ row: UnsafeMutableRawPointer, _ columns: Range<Int>, _ colour: UInt32
    ) {
        for x in columns {
            row.storeBytes(of: colour.littleEndian, toByteOffset: x * 4, as: UInt32.self)
        }
    }
}
