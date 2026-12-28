// SPDX-License-Identifier: GPL-3.0-or-later

import CoreGraphics
import CoreVideo
import Foundation
import ImageIO

/// The "Garim is not running" picture (ADR-0012 rule 1): one PNG in the
/// extension's bundle, with no words, decoded once at start into one buffer
/// that the source stream then only reads. The extension draws nothing of
/// its own into it.
///
/// The decoding follows the two reference camera extensions, which draw a
/// picture into a BGRA buffer through a CoreGraphics context in device RGB,
/// 8 bits, little-endian 32-bit pixels and no flip (OBS's
/// `OBSCameraDeviceSource.swift`, `ldenoue/cameraextension`'s
/// `cameraextensionProvider.swift`). A device space is not colour-matched,
/// so the file's values reach the buffer as they are. Alpha is
/// `premultipliedFirst`, as ldenoue's, so every alpha byte of an opaque
/// picture reads 0xFF, as `NeutralPicture.pixel` carries. Unlike both, the
/// draw happens once, not per tick, and a picture that cannot be loaded is
/// not fatal: the stream sends the neutral frame instead.
public enum NotRunningPicture {
    private static let bufferAttributes =
        [
            kCVPixelBufferWidthKey: BufferCheck.width,
            kCVPixelBufferHeightKey: BufferCheck.height,
            kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_32BGRA,
            kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary,
        ] as CFDictionary

    /// The picture at `url` as a 1280x720 BGRA buffer backed by an
    /// IOSurface, made outside any pool and only ever read afterwards;
    /// nil when the file is missing, is not an image ImageIO reads, is not
    /// exactly 1280x720, is not 8-bit RGB (with or without alpha), or has a
    /// pixel that is not fully opaque. Never throws, never traps.
    public static func load(from url: URL) -> CVPixelBuffer? {
        guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
            let image = CGImageSourceCreateImageAtIndex(source, 0, nil),
            image.width == BufferCheck.width, image.height == BufferCheck.height,
            image.bitsPerComponent == 8, image.colorSpace?.model == .rgb
        else { return nil }
        var made: CVPixelBuffer?
        let status = CVPixelBufferCreate(
            kCFAllocatorDefault, BufferCheck.width, BufferCheck.height,
            kCVPixelFormatType_32BGRA, bufferAttributes, &made)
        guard status == kCVReturnSuccess, let buffer = made,
            CVPixelBufferLockBaseAddress(buffer, []) == kCVReturnSuccess
        else { return nil }
        defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
        guard draw(image, into: buffer), isOpaque(buffer) else { return nil }
        return buffer
    }

    /// Draws `image` over the whole of the locked `buffer`.
    private static func draw(_ image: CGImage, into buffer: CVPixelBuffer) -> Bool {
        let info =
            CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.premultipliedFirst.rawValue
        guard let base = CVPixelBufferGetBaseAddress(buffer),
            let context = CGContext(
                data: base, width: BufferCheck.width, height: BufferCheck.height,
                bitsPerComponent: 8, bytesPerRow: CVPixelBufferGetBytesPerRow(buffer),
                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: info)
        else { return false }
        context.setBlendMode(.copy)
        context.draw(
            image, in: CGRect(x: 0, y: 0, width: BufferCheck.width, height: BufferCheck.height))
        return true
    }

    /// True when every alpha byte of the locked `buffer` reads 0xFF: a
    /// translucent pixel would reach readers premultiplied, darker for one
    /// that ignores alpha and see-through for one that honours it.
    private static func isOpaque(_ buffer: CVPixelBuffer) -> Bool {
        guard let base = CVPixelBufferGetBaseAddress(buffer) else { return false }
        let bytesPerRow = CVPixelBufferGetBytesPerRow(buffer)
        let bytes = base.assumingMemoryBound(to: UInt8.self)
        for y in 0..<BufferCheck.height {
            let row = bytes + y * bytesPerRow
            for x in 0..<BufferCheck.width where row[x * 4 + 3] != 0xFF {
                return false
            }
        }
        return true
    }
}
