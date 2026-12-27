# SPDX-License-Identifier: GPL-3.0-or-later
"""Compose the picture the camera drivers show while Garim is not running.

    python3 assets/not-running/compose.py <output PNG>

It reads `../icon/garim-256.png` (256x256) and `video-off-96.png`
(96x96), both 8-bit RGBA, by this script's own place. It fills a
1280x720 frame with the neutral grey 0x80, blends the icon at its own
256 pixels over the grey at x 512, y 143, and blends the glyph colour
0x17 by the render's alpha over the grey at x 592, y 481. Every pixel
is written opaque. The output is an 8-bit RGBA PNG with the chunks
IHDR, one IDAT and IEND only. Standard library only.

The blend is exact integer arithmetic on the stored 8-bit values, with
no gamma step: out = (src*a + 0x80*(255-a) + 127) // 255 per channel.
255 is odd, so no exact half arises and this is the nearest integer;
a = 0 gives exactly 0x80. The two rectangles do not overlap.

A missing or wrong input ends the script with a message before
anything is written; it writes only the path it is given, and refuses
a path that is one of its inputs.
"""

import struct
import sys
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
ICON_PATH = HERE / ".." / "icon" / "garim-256.png"
GLYPH_PATH = HERE / "video-off-96.png"
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
WIDTH, HEIGHT = 1280, 720
GREY = 0x80
INK = 0x17
ICON = (512, 143, 256, 256)
GLYPH = (592, 481, 96, 96)


def fail(message):
    sys.exit(f"compose.py: {message}")


# ---- reading -------------------------------------------------------------


def png_chunks(path, data):
    if not data.startswith(PNG_SIGNATURE):
        fail(f"{path} is not a PNG file")
    at = len(PNG_SIGNATURE)
    while at < len(data):
        if at + 12 > len(data):
            fail(f"{path} ends inside a chunk header")
        length, kind = struct.unpack(">I4s", data[at : at + 8])
        body = data[at + 8 : at + 8 + length]
        crc = data[at + 8 + length : at + 12 + length]
        if len(body) != length or len(crc) != 4:
            fail(f"{path}: chunk {kind!r} is cut short")
        if struct.unpack(">I", crc)[0] != zlib.crc32(kind + body):
            fail(f"{path}: chunk {kind!r} has a wrong CRC")
        yield kind, body
        at += 12 + length


def paeth(a, b, c):
    p = a + b - c
    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    return b if pb <= pc else c


def unfilter_row(path, kind, line, previous):
    if kind == 0:
        return
    for i in range(len(line)):
        left = line[i - 4] if i >= 4 else 0
        if kind == 1:
            predictor = left
        elif kind == 2:
            predictor = previous[i]
        elif kind == 3:
            predictor = (left + previous[i]) // 2
        elif kind == 4:
            predictor = paeth(left, previous[i], previous[i - 4] if i >= 4 else 0)
        else:
            fail(f"{path}: unknown PNG filter type {kind}")
        line[i] = (line[i] + predictor) & 0xFF


def header_and_data(path, data):
    header, compressed = None, bytearray()
    for kind, body in png_chunks(path, data):
        if kind == b"IHDR":
            if len(body) != 13:
                fail(f"{path}: IHDR has {len(body)} bytes, not 13")
            header = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            compressed += body
        elif kind == b"IEND":
            break
        elif kind[0] & 0x20 == 0:
            fail(f"{path}: unsupported critical chunk {kind!r}")
    if header is None or not compressed:
        fail(f"{path} has no IHDR or no IDAT chunk")
    return header, bytes(compressed)


def read_rgba(path, width, height):
    """The file's width*height*4 RGBA bytes, top-down."""
    try:
        data = path.read_bytes()
    except OSError as error:
        fail(f"cannot read {path}: {error}")
    header, compressed = header_and_data(path, data)
    expected = (width, height, 8, 6, 0, 0, 0)
    if header != expected:
        fail(f"{path}: IHDR (width, height, depth, colour, compression, "
             f"filter, interlace) is {header}, not {expected}")
    try:
        raw = zlib.decompress(compressed)
    except zlib.error as error:
        fail(f"{path}: image data does not decompress: {error}")
    stride = width * 4
    if len(raw) != height * (1 + stride):
        fail(f"{path}: image data has {len(raw)} bytes, not {height * (1 + stride)}")
    out, previous = bytearray(), bytearray(stride)
    for y in range(height):
        at = y * (1 + stride)
        line = bytearray(raw[at + 1 : at + 1 + stride])
        unfilter_row(path, raw[at], line, previous)
        out += line
        previous = line
    return bytes(out)


# ---- composing -------------------------------------------------------------


def blend(src, alpha):
    return (src * alpha + GREY * (255 - alpha) + 127) // 255


def place(frame, rect, pixels, colour_of):
    """Blend `pixels` (rect's w*h RGBA) over the frame at rect."""
    x0, y0, w, h = rect
    for y in range(h):
        for x in range(w):
            p = 4 * (y * w + x)
            alpha = pixels[p + 3]
            q = 4 * ((y0 + y) * WIDTH + x0 + x)
            for c in range(3):
                frame[q + c] = blend(colour_of(pixels, p + c), alpha)


def compose(icon, glyph):
    frame = bytearray(bytes((GREY, GREY, GREY, 0xFF)) * (WIDTH * HEIGHT))
    place(frame, ICON, icon, lambda pixels, at: pixels[at])
    place(frame, GLYPH, glyph, lambda pixels, at: INK)
    return frame


# ---- writing ---------------------------------------------------------------


def chunk(kind, body):
    return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))


def write_png(path, rgba):
    stride = WIDTH * 4
    raw = b"".join(b"\x00" + rgba[y * stride : (y + 1) * stride] for y in range(HEIGHT))
    path.write_bytes(
        PNG_SIGNATURE
        + chunk(b"IHDR", struct.pack(">IIBBBBB", WIDTH, HEIGHT, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def main():
    if len(sys.argv) != 2:
        print("usage: python3 compose.py <output PNG>", file=sys.stderr)
        sys.exit(2)
    output = Path(sys.argv[1])
    if output.resolve() in (ICON_PATH.resolve(), GLYPH_PATH.resolve()):
        fail(f"{output} is one of the inputs")
    icon = read_rgba(ICON_PATH, ICON[2], ICON[3])
    glyph = read_rgba(GLYPH_PATH, GLYPH[2], GLYPH[3])
    write_png(output, compose(icon, glyph))


if __name__ == "__main__":
    main()
