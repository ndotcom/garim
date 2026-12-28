// SPDX-License-Identifier: GPL-3.0-or-later

import CoreGraphics
import CoreMedia
import CoreVideo
import ImageIO
import TestPicture
import UniformTypeIdentifiers
import XCTest

/// One pixel as the loaded BGRA buffer holds it, in memory order.
private struct BGRA: Equatable, CustomStringConvertible {
    var b: UInt8
    var g: UInt8
    var r: UInt8
    var a: UInt8

    var description: String { "B \(b) G \(g) R \(r) A \(a)" }
}

/// Pictures made by the tests: flat colours drawn with CoreGraphics and
/// written with ImageIO into a temporary directory removed after each test.
final class NotRunningPictureTests: XCTestCase {
    private var directory: URL!

    override func setUpWithError() throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("not-running-picture-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
    }

    override func tearDownWithError() throws {
        try FileManager.default.removeItem(at: directory)
    }

    // MARK: making pictures

    private static let corners: [(x: Int, y: Int, rgb: (UInt8, UInt8, UInt8))] = [
        (0, 0, (0xFF, 0x00, 0x00)),
        (1279, 0, (0x00, 0xFF, 0x00)),
        (0, 719, (0x00, 0x00, 0xFF)),
        (1279, 719, (0x10, 0x20, 0x30)),
    ]

    /// RGBA bytes, rows top to bottom: 0x80 grey with the four corners'
    /// colours, every alpha 0xFF.
    private static func cornerBytes(width: Int = 1280, height: Int = 720) -> [UInt8] {
        var bytes = [UInt8](repeating: 0x80, count: width * height * 4)
        for index in stride(from: 3, to: bytes.count, by: 4) { bytes[index] = 0xFF }
        for corner in corners where corner.x < width && corner.y < height {
            let offset = (corner.y * width + corner.x) * 4
            bytes[offset] = corner.rgb.0
            bytes[offset + 1] = corner.rgb.1
            bytes[offset + 2] = corner.rgb.2
        }
        return bytes
    }

    /// Writes `bytes` (RGBA, 8 bits) as a PNG; `alpha` keeps the alpha
    /// channel (colour type 6), else it is skipped (colour type 2).
    private func writePNG(
        _ bytes: [UInt8], width: Int, height: Int, alpha: Bool, name: String = "picture.png"
    ) throws -> URL {
        let info: CGImageAlphaInfo = alpha ? .last : .noneSkipLast
        let provider = try XCTUnwrap(CGDataProvider(data: Data(bytes) as CFData))
        let image = try XCTUnwrap(
            CGImage(
                width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
                bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGBitmapInfo(rawValue: info.rawValue), provider: provider,
                decode: nil, shouldInterpolate: false, intent: .defaultIntent))
        return try write(image, name: name)
    }

    private func write(_ image: CGImage, name: String) throws -> URL {
        let url = directory.appendingPathComponent(name)
        let destination = try XCTUnwrap(
            CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil)
        )
        CGImageDestinationAddImage(destination, image, nil)
        XCTAssertTrue(CGImageDestinationFinalize(destination))
        return url
    }

    private static func pixel(_ buffer: CVPixelBuffer, x: Int, y: Int) -> BGRA {
        CVPixelBufferLockBaseAddress(buffer, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        guard let base = CVPixelBufferGetBaseAddress(buffer) else {
            return BGRA(b: 0, g: 0, r: 0, a: 0)
        }
        let row = base + y * CVPixelBufferGetBytesPerRow(buffer)
        let bytes = row.assumingMemoryBound(to: UInt8.self) + x * 4
        return BGRA(b: bytes[0], g: bytes[1], r: bytes[2], a: bytes[3])
    }

    private static func streamFormat() throws -> CMVideoFormatDescription {
        var format: CMVideoFormatDescription?
        let status = CMVideoFormatDescriptionCreate(
            allocator: kCFAllocatorDefault, codecType: kCVPixelFormatType_32BGRA, width: 1280,
            height: 720, extensions: nil, formatDescriptionOut: &format)
        XCTAssertEqual(status, noErr)
        return try XCTUnwrap(format)
    }

    // MARK: made pictures

    func test_a_picture_loads_with_its_pixels_unchanged_and_in_place() throws {
        let url = try writePNG(Self.cornerBytes(), width: 1280, height: 720, alpha: false)
        let buffer = try XCTUnwrap(NotRunningPicture.load(from: url))
        for corner in Self.corners {
            let (r, g, b) = corner.rgb
            XCTAssertEqual(
                Self.pixel(buffer, x: corner.x, y: corner.y), BGRA(b: b, g: g, r: r, a: 0xFF),
                "(\(corner.x), \(corner.y))")
        }
        XCTAssertEqual(Self.pixel(buffer, x: 640, y: 360), BGRA(b: 0x80, g: 0x80, r: 0x80, a: 0xFF))
    }

    func test_a_missing_file_gives_no_picture() {
        XCTAssertNil(NotRunningPicture.load(from: directory.appendingPathComponent("none.png")))
    }

    func test_a_file_that_is_no_image_gives_no_picture() throws {
        let url = directory.appendingPathComponent("text.png")
        try Data("not a picture".utf8).write(to: url)
        XCTAssertNil(NotRunningPicture.load(from: url))
    }

    func test_a_picture_of_another_size_gives_no_picture() throws {
        for (width, height) in [(1279, 720), (1280, 721), (640, 360)] {
            let url = try writePNG(
                Self.cornerBytes(width: width, height: height), width: width, height: height,
                alpha: false, name: "\(width)x\(height).png")
            XCTAssertNil(NotRunningPicture.load(from: url), "\(width)x\(height)")
        }
    }

    func test_a_grey_scale_picture_gives_no_picture() throws {
        let bytes = [UInt8](repeating: 0x80, count: 1280 * 720)
        let provider = try XCTUnwrap(CGDataProvider(data: Data(bytes) as CFData))
        let image = try XCTUnwrap(
            CGImage(
                width: 1280, height: 720, bitsPerComponent: 8, bitsPerPixel: 8, bytesPerRow: 1280,
                space: CGColorSpaceCreateDeviceGray(),
                bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.none.rawValue),
                provider: provider, decode: nil, shouldInterpolate: false,
                intent: .defaultIntent))
        XCTAssertNil(NotRunningPicture.load(from: try write(image, name: "grey.png")))
    }

    func test_an_opaque_picture_with_an_alpha_channel_loads() throws {
        let url = try writePNG(Self.cornerBytes(), width: 1280, height: 720, alpha: true)
        let buffer = try XCTUnwrap(NotRunningPicture.load(from: url))
        XCTAssertEqual(Self.pixel(buffer, x: 0, y: 0), BGRA(b: 0, g: 0, r: 0xFF, a: 0xFF))
    }

    func test_a_picture_with_one_translucent_pixel_gives_no_picture() throws {
        var bytes = Self.cornerBytes()
        bytes[(360 * 1280 + 640) * 4 + 3] = 0xFE
        let url = try writePNG(bytes, width: 1280, height: 720, alpha: true)
        XCTAssertNil(NotRunningPicture.load(from: url))
    }

    func test_the_loaded_buffer_matches_the_stream_format() throws {
        let url = try writePNG(Self.cornerBytes(), width: 1280, height: 720, alpha: false)
        let buffer = try XCTUnwrap(NotRunningPicture.load(from: url))
        XCTAssertTrue(BufferCheck.accepts(buffer, streamFormat: try Self.streamFormat()))
    }

    // MARK: the committed picture

    /// The repository's picture, found from this source file's place in the
    /// checkout the tests were built from.
    private static let committed = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent()  // Tests
        .deletingLastPathComponent()  // macos
        .deletingLastPathComponent()  // platform
        .deletingLastPathComponent()  // the repository
        .appendingPathComponent("assets/not-running/not-running.png")

    func test_the_committed_picture_loads_with_every_pixel_as_decoded() throws {
        let source = try XCTUnwrap(CGImageSourceCreateWithURL(Self.committed as CFURL, nil))
        let image = try XCTUnwrap(CGImageSourceCreateImageAtIndex(source, 0, nil))
        let layout = try XCTUnwrap(DecodedLayout(image), "a layout this test does not know")
        let data = try XCTUnwrap(image.dataProvider?.data as Data?)
        let buffer = try XCTUnwrap(NotRunningPicture.load(from: Self.committed))

        CVPixelBufferLockBaseAddress(buffer, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        let base = try XCTUnwrap(CVPixelBufferGetBaseAddress(buffer))
            .assumingMemoryBound(to: UInt8.self)
        let bytesPerRow = CVPixelBufferGetBytesPerRow(buffer)
        var mismatches = 0
        data.withUnsafeBytes { (decoded: UnsafeRawBufferPointer) in
            for y in 0..<720 {
                for x in 0..<1280 {
                    let from = y * image.bytesPerRow + x * layout.bytesPerPixel
                    let to = base + y * bytesPerRow + x * 4
                    let alpha = layout.hasAlpha ? decoded[from + 3] : 0xFF
                    let expected = [decoded[from + 2], decoded[from + 1], decoded[from], 0xFF]
                    let loaded = [to[0], to[1], to[2], to[3]]
                    if loaded != expected || alpha != 0xFF {
                        mismatches += 1
                        if mismatches <= 5 { print("(\(x), \(y)): \(loaded) != \(expected)") }
                    }
                }
            }
        }
        XCTAssertEqual(mismatches, 0)
    }

    func test_its_corners_are_the_neutral_grey() throws {
        let buffer = try XCTUnwrap(NotRunningPicture.load(from: Self.committed))
        for (x, y) in [(0, 0), (1279, 0), (0, 719), (1279, 719)] {
            XCTAssertEqual(
                Self.pixel(buffer, x: x, y: y), BGRA(b: 0x80, g: 0x80, r: 0x80, a: 0xFF),
                "(\(x), \(y))")
        }
    }
}

/// The decoded image's byte layout, for the layouts the committed-picture
/// test knows: 8 bits per channel, RGB or RGBA in that order, in the
/// default or big-endian byte order. Any other layout gives nil, so the
/// test fails rather than read bytes it does not understand.
private struct DecodedLayout {
    let bytesPerPixel: Int
    let hasAlpha: Bool

    init?(_ image: CGImage) {
        let order = image.bitmapInfo.intersection(.byteOrderMask)
        guard image.bitsPerComponent == 8, order == [] || order == .byteOrder32Big,
            image.colorSpace?.model == .rgb
        else { return nil }
        switch (image.bitsPerPixel, image.alphaInfo) {
        case (24, .none): (bytesPerPixel, hasAlpha) = (3, false)
        case (32, .noneSkipLast): (bytesPerPixel, hasAlpha) = (4, false)
        case (32, .last), (32, .premultipliedLast): (bytesPerPixel, hasAlpha) = (4, true)
        default: return nil
        }
    }
}
