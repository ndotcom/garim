# SPDX-License-Identifier: GPL-3.0-or-later
"""Make the app icon's renders from the decoded source picture.

    python3 export.py <decoded source PNG> [--iconset <dir> --placement margin|bleed]

The input is `garim-source.webp` decoded to an 8-bit RGBA PNG (the
commands are in SOURCES.md). The script crops it to the bounding box of
alpha >= 128, pads that box to a square with transparent pixels (the
odd pixel on the right or bottom), and makes every size from that one
square by a premultiplied area average. It writes, beside itself,
garim-<N>.png for N in 1024, 16, 20, 24, 32, 40, 48, 64, 256 and
garim.ico; with --iconset, also the ten PNGs of a macOS iconset into
<dir>. Standard library only.

The average is exact integer arithmetic, so the output does not depend
on float summation order or rounding mode. On one axis a canvas pixel o
covers [o*P, (o+1)*P) and source pixel i covers [O + i*Q, O + (i+1)*Q)
in a common unit; each source pixel weighs its overlap. The two axes are
done one after the other, keeping the full sums between them, which
equals the two-dimensional average exactly. Output alpha is the alpha
sum over the canvas pixel's whole area P*P, rounded half up; output
colour is the premultiplied colour sum over the alpha sum, rounded half
up, or 0 where the alpha sum is 0. Values are the stored 8-bit ones; no
gamma step.

Placements: "bleed" maps the square onto the whole canvas; "margin" maps
it onto [N*100/1024, N*924/1024) on both axes (824 of 1024, Apple's
icon grid), the rest transparent.
"""

import argparse
import struct
import sys
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
MASTER = 1024
WINDOWS_SIZES = [16, 20, 24, 32, 40, 48, 64, 256]
ICONSET = {
    16: ["icon_16x16"],
    32: ["icon_16x16@2x", "icon_32x32"],
    64: ["icon_32x32@2x"],
    128: ["icon_128x128"],
    256: ["icon_128x128@2x", "icon_256x256"],
    512: ["icon_256x256@2x", "icon_512x512"],
    1024: ["icon_512x512@2x"],
}


def fail(message):
    sys.exit(f"export.py: {message}")


# ---- reading the decoded source ------------------------------------------


def png_chunks(data):
    if not data.startswith(PNG_SIGNATURE):
        fail("input is not a PNG file")
    at = len(PNG_SIGNATURE)
    while at < len(data):
        if at + 12 > len(data):
            fail("input ends inside a chunk header")
        length, kind = struct.unpack(">I4s", data[at : at + 8])
        body = data[at + 8 : at + 8 + length]
        crc = data[at + 8 + length : at + 12 + length]
        if len(body) != length or len(crc) != 4:
            fail(f"chunk {kind!r} is cut short")
        if struct.unpack(">I", crc)[0] != zlib.crc32(kind + body):
            fail(f"chunk {kind!r} has a wrong CRC")
        yield kind, body
        at += 12 + length


def paeth(a, b, c):
    p = a + b - c
    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    return b if pb <= pc else c


def unfilter_row(kind, line, previous):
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
            fail(f"unknown PNG filter type {kind}")
        line[i] = (line[i] + predictor) & 0xFF


def decode_png(data):
    """(width, height, rows): rows of RGBA bytes, top-down."""
    header, compressed = None, bytearray()
    for kind, body in png_chunks(data):
        if kind == b"IHDR":
            header = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            compressed += body
        elif kind == b"IEND":
            break
        elif kind[0] & 0x20 == 0:
            fail(f"unsupported critical chunk {kind!r}")
    if header is None:
        fail("no IHDR chunk")
    width, height, depth, colour, method, filtering, interlace = header
    if (depth, colour, method, filtering, interlace) != (8, 6, 0, 0, 0):
        fail("input is not 8-bit RGBA without interlacing")
    raw = zlib.decompress(bytes(compressed))
    stride = width * 4
    if len(raw) != height * (1 + stride):
        fail("image data has the wrong length")
    rows, previous = [], bytearray(stride)
    for y in range(height):
        at = y * (1 + stride)
        line = bytearray(raw[at + 1 : at + 1 + stride])
        unfilter_row(raw[at], line, previous)
        rows.append(line)
        previous = line
    return width, height, rows


# ---- the padded square -----------------------------------------------------


def crop_box(width, height, rows):
    """(x0, y0, x1, y1), inclusive, of the pixels with alpha >= 128."""
    xs, ys = [], []
    for y in range(height):
        row = rows[y]
        opaque = [x for x in range(width) if row[4 * x + 3] >= 128]
        if opaque:
            ys.append(y)
            xs += (opaque[0], opaque[-1])
    if not ys:
        fail("input has no pixel with alpha >= 128")
    return min(xs), ys[0], max(xs), ys[-1]


def padded_square(rows, box):
    """(side, left, top, planes): premultiplied R, G, B and alpha planes."""
    x0, y0, x1, y1 = box
    width, height = x1 - x0 + 1, y1 - y0 + 1
    side = max(width, height)
    left, top = (side - width) // 2, (side - height) // 2
    planes = [[[0] * side for _ in range(side)] for _ in range(4)]
    for j in range(height):
        row = rows[y0 + j]
        for i in range(width):
            p = 4 * (x0 + i)
            alpha = row[p + 3]
            for c in range(3):
                planes[c][top + j][left + i] = row[p + c] * alpha
            planes[3][top + j][left + i] = alpha
    return side, left, top, planes


# ---- the area average ------------------------------------------------------


def axis_weights(size, side, pixel, source, offset):
    """Per canvas pixel o, the (source index, overlap) pairs on one axis."""
    weights = []
    for o in range(size):
        lo, hi = o * pixel, (o + 1) * pixel
        first = max(0, (lo - offset) // source)
        last = min(side - 1, (hi - 1 - offset) // source)
        pairs = []
        for i in range(first, last + 1):
            overlap = min(hi, offset + (i + 1) * source) - max(lo, offset + i * source)
            if overlap > 0:
                pairs.append((i, overlap))
        weights.append(pairs)
    return weights


def resample(square, size, placement):
    """Rows of RGBA bytes, size x size, from the padded square."""
    side, planes = square
    if placement == "bleed":
        pixel, source, offset = side, size, 0
    else:
        pixel, source, offset = MASTER * side, 824 * size, 100 * size * side
    weights = axis_weights(size, side, pixel, source, offset)
    across = [
        [[sum(row[i] * w for i, w in pairs) for pairs in weights] for row in plane]
        for plane in planes
    ]
    area = pixel * pixel
    out = []
    for pairs in weights:
        sums = []
        for plane in across:
            acc = [0] * size
            for i, w in pairs:
                acc = [a + v * w for a, v in zip(acc, plane[i])]
            sums.append(acc)
        line = bytearray()
        for x in range(size):
            alpha = sums[3][x]
            for c in range(3):
                line.append((2 * sums[c][x] + alpha) // (2 * alpha) if alpha else 0)
            line.append((2 * alpha + area) // (2 * area))
        out.append(bytes(line))
    return out


# ---- writing ---------------------------------------------------------------


def chunk(kind, body):
    return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))


def encode_png(rows, size):
    raw = b"".join(b"\x00" + row for row in rows)
    return (
        PNG_SIGNATURE
        + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def dib(rows, size):
    """A 32-bit ICO bitmap: BGRA rows bottom-up, then the AND mask."""
    pixels, mask = bytearray(), bytearray()
    mask_stride = (size + 31) // 32 * 4
    for row in reversed(rows):
        bits = bytearray(mask_stride)
        for x in range(size):
            r, g, b, a = row[4 * x : 4 * x + 4]
            pixels += bytes((b, g, r, a))
            if a == 0:
                bits[x // 8] |= 0x80 >> (x % 8)
        mask += bits
    header = struct.pack(
        "<IiiHHIIiiII", 40, size, 2 * size, 1, 32, 0, len(pixels) + len(mask), 0, 0, 0, 0
    )
    return header + bytes(pixels) + bytes(mask)


def encode_ico(renders, pngs):
    images = [pngs[n] if n == 256 else dib(renders[n], n) for n in WINDOWS_SIZES]
    directory = struct.pack("<HHH", 0, 1, len(WINDOWS_SIZES))
    offset = len(directory) + 16 * len(WINDOWS_SIZES)
    for size, image in zip(WINDOWS_SIZES, images):
        side = 0 if size == 256 else size
        directory += struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(image), offset)
        offset += len(image)
    return directory + b"".join(images)


def main():
    parser = argparse.ArgumentParser(description="Make the app icon's renders.")
    parser.add_argument("source", type=Path, help="garim-source.webp decoded to an RGBA PNG")
    parser.add_argument("--iconset", type=Path, help="also write a macOS iconset here")
    parser.add_argument("--placement", choices=["margin", "bleed"])
    args = parser.parse_args()
    if (args.iconset is None) != (args.placement is None):
        fail("--iconset and --placement go together")

    width, height, rows = decode_png(args.source.read_bytes())
    box = crop_box(width, height, rows)
    side, left, top, planes = padded_square(rows, box)
    print(f"crop x {box[0]}..{box[2]}, y {box[1]}..{box[3]}; square {side}; "
          f"padding left {left}, right {side - (box[2] - box[0] + 1) - left}, "
          f"top {top}, bottom {side - (box[3] - box[1] + 1) - top}")
    square = (side, planes)

    renders, pngs = {}, {}
    for size in [MASTER] + WINDOWS_SIZES:
        renders[size] = resample(square, size, "bleed")
        pngs[size] = encode_png(renders[size], size)
        (HERE / f"garim-{size}.png").write_bytes(pngs[size])
    (HERE / "garim.ico").write_bytes(encode_ico(renders, pngs))

    if args.iconset is not None:
        args.iconset.mkdir(parents=True, exist_ok=True)
        for size, names in ICONSET.items():
            if args.placement == "bleed" and size in pngs:
                data = pngs[size]
            else:
                data = encode_png(resample(square, size, args.placement), size)
            for name in names:
                (args.iconset / f"{name}.png").write_bytes(data)


if __name__ == "__main__":
    main()
