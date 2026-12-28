# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of generate_picture.py, the step that turns the "Garim is not
running" PNG into the C++ include compiled into the DirectShow filter.

Run from anywhere: python3 -B platform/windows/scripts/tests/generate_picture_test.py

The PNGs are built here with zlib, so the tests do not lean on the
generator's own reading of the format: a decoder that mirrors, flips or
mis-filters rows gives the wrong pixels at the places these tests plant.
"""

import contextlib
import hashlib
import importlib.util
import io
import os
import re
import struct
import sys
import tempfile
import unittest
import zlib
from pathlib import Path

sys.dont_write_bytecode = True

HERE = Path(__file__).resolve().parent
REPOSITORY = HERE.parents[3]
_spec = importlib.util.spec_from_file_location(
    "generate_picture", HERE.parent / "generate_picture.py"
)
generate_picture = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(generate_picture)

WIDTH, HEIGHT = 1280, 720
NEUTRAL = (0x80, 0x80, 0x80, 0xFF)
INK = (10, 200, 30, 0xFF)
COMMITTED_PNG = REPOSITORY / "assets" / "not-running" / "not-running.png"
COMMITTED_INC = REPOSITORY / "platform" / "windows" / "src" / "not_running_picture.inc"
COMMITTED_HASH = "df81c2b394827da8306f7ff48aa1064518ffacc5764a25b7f152cd184f874b70"


def neutral_pixels(width=WIDTH, height=HEIGHT):
    return bytearray(bytes(NEUTRAL) * (width * height))


def plant(pixels, x, y, rgba=INK, width=WIDTH):
    at = (y * width + x) * 4
    pixels[at : at + 4] = bytes(rgba)


def chunk(kind, data, crc=None):
    if crc is None:
        crc = zlib.crc32(kind + data)
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", crc)


def paeth(a, b, c):
    p = a + b - c
    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    return b if pb <= pc else c


def filtered_row(kind, row, prior):
    """Encodes one scanline (RGBA, 4 bytes per pixel) with filter `kind`."""
    if kind == 0:
        return bytes(row)
    out = bytearray(len(row))
    for i, value in enumerate(row):
        left = row[i - 4] if i >= 4 else 0
        up = prior[i]
        upleft = prior[i - 4] if i >= 4 else 0
        predictor = (left, up, (left + up) // 2, paeth(left, up, upleft))[kind - 1]
        out[i] = (value - predictor) & 0xFF
    return bytes(out)


def make_png(
    pixels,
    width=WIDTH,
    height=HEIGHT,
    filter_kind=0,
    extra=b"",
    idat_crc=None,
    filter_byte=None,
):
    stride = width * 4
    raw = bytearray()
    prior = bytes(stride)
    for y in range(height):
        row = bytes(pixels[y * stride : (y + 1) * stride])
        raw.append(filter_kind if filter_byte is None else filter_byte)
        raw += filtered_row(filter_kind, row, prior)
        prior = row
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + extra
        + chunk(b"IDAT", zlib.compress(bytes(raw), 1), idat_crc)
        + chunk(b"IEND", b"")
    )


def parse_inc(text):
    """The four numbers and the bytes of a generated include."""
    numbers = {
        name: int(value)
        for name, value in re.findall(r"kPicture(X|Y|Width|Height) = (\d+);", text)
    }
    body = text.split("kPictureBgra[] = {", 1)[1].rsplit("};", 1)[0]
    data = bytes(int(v) for v in re.findall(r"\d+", body))
    return numbers["X"], numbers["Y"], numbers["Width"], numbers["Height"], data


class Run:
    """One run of the generator in a fresh directory: in.png, out.inc."""

    def __init__(self, directory, png, expected_hash=None):
        self.directory = directory
        self.png_path = os.path.join(directory, "in.png")
        self.out_path = os.path.join(directory, "out.inc")
        with open(self.png_path, "wb") as f:
            f.write(png)
        if expected_hash is None:
            expected_hash = hashlib.sha256(png).hexdigest()
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            self.status = generate_picture.main(
                [self.png_path, expected_hash, self.out_path]
            )
        self.stderr = stderr.getvalue()

    def output(self):
        with open(self.out_path, "rb") as f:
            return f.read().decode("ascii")


class GeneratePictureTest(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.directory = self._tmp.name

    def tearDown(self):
        self._tmp.cleanup()

    def run_on(self, png, expected_hash=None):
        return Run(self.directory, png, expected_hash)

    def assert_refused(self, run):
        self.assertEqual(run.status, 1)
        self.assertNotEqual(run.stderr.strip(), "")
        # Nothing at the output path, and no temporary file left beside it.
        self.assertEqual(os.listdir(self.directory), ["in.png"])

    def test_the_committed_picture_gives_the_committed_include(self):
        out = os.path.join(self.directory, "out.inc")
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            status = generate_picture.main([str(COMMITTED_PNG), COMMITTED_HASH, out])
        self.assertEqual(status, 0, stderr.getvalue())
        with open(out, "rb") as f:
            generated = f.read()
        self.assertNotIn(b"\r", generated)
        # Windows runners check out the committed copy with CRLF line ends.
        with open(COMMITTED_INC, "rb") as f:
            committed = f.read().replace(b"\r\n", b"\n")
        self.assertEqual(generated, committed)

    def test_a_wrong_hash_is_refused(self):
        pixels = neutral_pixels()
        plant(pixels, 600, 300)
        self.assert_refused(self.run_on(make_png(pixels), "0" * 64))

    def test_a_wrong_size_is_refused(self):
        pixels = neutral_pixels(640, 360)
        plant(pixels, 100, 100, width=640)
        self.assert_refused(self.run_on(make_png(pixels, 640, 360)))

    def test_a_pixel_that_is_not_opaque_is_refused(self):
        pixels = neutral_pixels()
        plant(pixels, 600, 300)
        plant(pixels, 0, 0, (0x80, 0x80, 0x80, 0xFE))
        self.assert_refused(self.run_on(make_png(pixels)))

    def test_an_extra_chunk_is_refused(self):
        pixels = neutral_pixels()
        plant(pixels, 600, 300)
        extra = chunk(b"tEXt", b"Comment\x00hello")
        self.assert_refused(self.run_on(make_png(pixels, extra=extra)))

    def test_a_bad_crc_is_refused(self):
        pixels = neutral_pixels()
        plant(pixels, 600, 300)
        self.assert_refused(self.run_on(make_png(pixels, idat_crc=0)))

    def test_an_unknown_filter_type_is_refused(self):
        pixels = neutral_pixels()
        plant(pixels, 600, 300)
        self.assert_refused(self.run_on(make_png(pixels, filter_byte=5)))

    def test_an_all_neutral_picture_is_refused(self):
        self.assert_refused(self.run_on(make_png(neutral_pixels())))

    def test_ink_in_opposite_corners_is_too_large(self):
        pixels = neutral_pixels()
        plant(pixels, 0, 0)
        plant(pixels, WIDTH - 1, HEIGHT - 1)
        self.assert_refused(self.run_on(make_png(pixels)))

    def test_ink_at_odd_coordinates_gives_the_even_rectangle_around_it(self):
        pixels = neutral_pixels()
        plant(pixels, 101, 51)
        plant(pixels, 203, 99)
        run = self.run_on(make_png(pixels))
        self.assertEqual(run.status, 0, run.stderr)
        x, y, width, height, data = parse_inc(run.output())
        self.assertEqual((x, y, width, height), (100, 50, 104, 50))
        self.assertEqual(len(data), width * height * 4)

    def test_ink_one_pixel_inside_each_edge_lies_inside_the_result(self):
        # The expected rectangle is x 200, y 100, 64 x 48.
        planted = [(201, 130), (262, 130), (230, 101), (230, 146)]
        pixels = neutral_pixels()
        for px, py in planted:
            plant(pixels, px, py)
        run = self.run_on(make_png(pixels))
        self.assertEqual(run.status, 0, run.stderr)
        x, y, width, height, data = parse_inc(run.output())
        self.assertEqual((x, y, width, height), (200, 100, 64, 48))
        for px, py in planted:
            self.assertTrue(x <= px < x + width and y <= py < y + height)
            at = ((py - y) * width + (px - x)) * 4
            # B, G, R, A in the include.
            self.assertEqual(tuple(data[at : at + 4]), (INK[2], INK[1], INK[0], INK[3]))
        self.assertEqual(tuple(data[0:4]), NEUTRAL)

    def test_every_filter_type_decodes_to_the_same_pixels(self):
        # A gradient, so that every predictor sees different neighbours.
        pixels = neutral_pixels()
        for py in range(300, 340):
            for px in range(600, 660):
                plant(pixels, px, py, ((px * 7) & 0xFF, (py * 5) & 0xFF, (px + py) & 0xFF, 0xFF))
        outputs = []
        for kind in range(5):
            run = self.run_on(make_png(pixels, filter_kind=kind))
            self.assertEqual(run.status, 0, run.stderr)
            # The header names each PNG's own hash; compare what is drawn.
            outputs.append(parse_inc(run.output()))
            os.remove(run.out_path)
        for kind in range(1, 5):
            self.assertEqual(outputs[kind], outputs[0], f"filter type {kind}")
        x, y, width, height, data = outputs[0]
        self.assertEqual((x, y, width, height), (600, 300, 60, 40))
        at = ((339 - y) * width + (659 - x)) * 4
        self.assertEqual(
            tuple(data[at : at + 4]), ((659 + 339) & 0xFF, (339 * 5) & 0xFF, (659 * 7) & 0xFF, 0xFF)
        )


if __name__ == "__main__":
    unittest.main()
