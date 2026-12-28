// SPDX-License-Identifier: GPL-3.0-or-later

/// The source stream's neutral frame, its placeholder while a host may still
/// be starting and in place of ADR-0012's "Garim is not running" picture
/// when that cannot be loaded or sent: every pixel the neutral colour of
/// garim-core's `NEUTRAL_BGRA` (crates/garim-core/src/frame/neutral.rs),
/// which the Windows filter copies as `kNeutralBgra`
/// (platform/windows/src/convert.h), so every driver shows the same grey.
/// No allocation.
public enum NeutralPicture {
    /// B 0x80, G 0x80, R 0x80, A 0xFF, read as a little-endian `UInt32`.
    public static let pixel: UInt32 = 0xFF80_8080

    /// Writes `pixel` into every 4 bytes of a locked BGRA buffer of `height`
    /// rows of `bytesPerRow` bytes at `base`, row padding included, as
    /// garim-core fills padding; nothing outside the rows is touched.
    /// Returns false and writes nothing when the geometry cannot be a BGRA
    /// buffer: a dimension not positive, `bytesPerRow` not a multiple of 4
    /// or smaller than `width * 4`, or a size that overflows.
    public static func fill(
        into base: UnsafeMutableRawPointer, bytesPerRow: Int, width: Int, height: Int
    ) -> Bool {
        guard width > 0, height > 0, bytesPerRow % 4 == 0, bytesPerRow / 4 >= width,
            height <= Int.max / bytesPerRow
        else { return false }
        for offset in stride(from: 0, to: bytesPerRow * height, by: 4) {
            base.storeBytes(of: pixel.littleEndian, toByteOffset: offset, as: UInt32.self)
        }
        return true
    }
}
