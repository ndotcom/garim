# SPDX-License-Identifier: GPL-3.0-or-later
"""Spike S3's system-tool reading on Windows (ADR-0008).

Run by `scripts/run_spike_s3_windows.ps1 system-rate`. Needs `cv2` from
`opencv-python` (Apache-2.0), installed in the measurement guest only;
nothing of it enters the repository or the product.

    camera_rate_windows.py --expect-single <width>x<height> <fps> <fourcc>

Opens camera 0 through OpenCV's Media Foundation backend (`cv2.CAP_MSMF`),
the same system path nokhwa uses on Windows, asks for unconverted frames,
the four-character code, size and rate, prints what OpenCV reads back,
reads one frame and then 300 more, and releases the camera. Of a frame it
keeps only the first one's `shape` and `dtype` and each one's arrival time
(`time.perf_counter()`); nothing is shown, decoded or written.

What OpenCV 4.x's backend does (`modules/videoio/src/cap_msmf.cpp`; line
numbers of the copy the design read):
  - it opens by index (L1229-1242), so the runner passes `--expect-single`
    only when exactly one camera is listed, Garim Camera included;
  - it reads through an asynchronous source reader
    (`MF_SOURCE_READER_ASYNC_CALLBACK`, L1241);
  - `CAP_PROP_CONVERT_RGB` 0 keeps the native type (L2338-2339, L1155),
    and an unconverted frame is one row of the sample's bytes
    (`cv::Mat(1, cursize, ...)`, L1975), for any code;
  - it chooses the native type by size and then rate only, not by the code
    (`VideoIsBetterThan` L318-339, `findBestVideoFormat` L654-667); setting
    `CAP_PROP_FOURCC` selects an output mode (L2334-2335). So the code read
    back (`CAP_PROP_FOURCC`, the native subtype, L2174-2175) is compared
    with the one asked for and printed as `fourcc_match=`. When the granted
    code, size or frame rate (rounded) differs from the request,
    `comparison=invalid (granted <code> <W>x<H> <fps> fps)` says that
    OpenCV's rate answers another request;
    otherwise `comparison=valid`. The first frame is judged against the
    granted code; for MJPG only whether it holds any byte is printed.
`OPENCV_VIDEOIO_MSMF_ENABLE_HW_TRANSFORMS=0` is set before `cv2` loads
(read at L976).

Prints `pid=` and `image=` first (the runner checks them), then
`start=`/`done=` lines with `wall_ms=` around opening and releasing.

Exit status: 0 measured; 1 not Windows or `cv2` missing; 2 usage, or
`--expect-single` not given; 5 the camera did not open or a read failed
(`error_step=` names the step).
"""

import os
import sys
import time

FRAMES = 300
USAGE = "usage: camera_rate_windows.py --expect-single <width>x<height> <fps> <YUY2|MJPG>"


def wall_ms():
    return time.time_ns() // 1_000_000


def parse_args(argv):
    """(width, height, fps, fourcc); raises ValueError with the reason."""
    if not argv or argv[0] != "--expect-single":
        raise ValueError("--expect-single is required: OpenCV opens by index, so only one camera may exist")
    if len(argv) != 4:
        raise ValueError("wrong number of arguments")
    size, fps, fourcc = argv[1:]
    width, sep, height = size.partition("x")
    numbers = (width, height, fps)
    if not sep or not all(n.isascii() and n.isdigit() and n[0] != "0" for n in numbers):
        raise ValueError(f"bad size or rate: {size} {fps}")
    if fourcc not in ("YUY2", "MJPG"):
        raise ValueError(f"the code must be YUY2 or MJPG, not {fourcc}")
    return int(width), int(height), int(fps), fourcc


def decode_fourcc(value):
    """The four characters of OpenCV's `CAP_PROP_FOURCC` double, or `unknown`."""
    try:
        code = int(value)
    except (TypeError, ValueError, OverflowError):
        return "unknown"
    if code <= 0 or code > 0xFFFFFFFF:
        return "unknown"
    text = "".join(chr((code >> shift) & 0xFF) for shift in (0, 8, 16, 24))
    return text if text.isprintable() and text.isascii() else f"0x{code:08X}"


def summarise(times):
    """(median interval us, worst interval us, fps) of arrival times in seconds.

    None for fewer than two arrivals. An even count of intervals gives the
    mean of the two middle ones, as the example's `summarise` does.
    """
    intervals = sorted(b - a for a, b in zip(times, times[1:]))
    if not intervals:
        return None
    middle = len(intervals) // 2
    if len(intervals) % 2:
        median = intervals[middle]
    else:
        median = (intervals[middle - 1] + intervals[middle]) / 2
    span = times[-1] - times[0]
    fps = len(intervals) / span if span > 0 else 0.0
    return round(median * 1e6), round(intervals[-1] * 1e6), fps


def comparison(requested, width, height, fps, granted, granted_width, granted_height, granted_fps):
    """`valid`, or `invalid (granted <code> <W>x<H> <fps> fps)` when OpenCV did
    not grant the code, the size or the frame rate (rounded) asked for."""
    try:
        granted_rate = round(granted_fps)
    except (TypeError, ValueError, OverflowError):
        granted_rate = None
    if (granted, granted_width, granted_height, granted_rate) == (requested, width, height, fps):
        return "valid"
    return f"invalid (granted {granted} {granted_width}x{granted_height} {granted_fps} fps)"


def first_frame_lines(shape, dtype, granted, width, height):
    """What is printed of the first frame, judged against the granted code.

    An unconverted frame is one row of the sample's bytes. For YUY2 that row
    is width x height x 2 bytes; for a compressed code only whether it holds
    any byte is printed, because its length depends on the picture.
    """
    one_row = len(shape) == 2 and shape[0] == 1
    if granted == "MJPG":
        lines = [f"first_dtype={dtype} first_bytes_above_zero={int(one_row and shape[1] > 0)}"]
        if one_row:
            converted, reason = 0, "one row of compressed bytes"
        else:
            converted, reason = 1, "not one row of bytes, so OpenCV converted"
    else:
        lines = [f"first_shape={'x'.join(map(str, shape))} first_dtype={dtype}"]
        if not one_row:
            converted, reason = 1, "not one row of bytes, so OpenCV converted"
        elif granted != "YUY2":
            converted, reason = 1, f"granted code {granted} is neither YUY2 nor MJPG"
        elif shape[1] != width * height * 2:
            converted, reason = 1, f"{shape[1]} bytes is not {width}x{height}x2 for YUY2"
        else:
            converted, reason = 0, "one row of the sample's bytes"
    lines.append(f"opencv_converted={converted} reason={reason}")
    return lines


def measure(cv2, width, height, fps, fourcc):
    print(f"start=open wall_ms={wall_ms()}", flush=True)
    capture = cv2.VideoCapture(0, cv2.CAP_MSMF)
    print(f"done=open wall_ms={wall_ms()}", flush=True)
    try:
        if not capture.isOpened():
            print("error_step=open", file=sys.stderr, flush=True)
            return 5
        for name, prop, value in (
            ("convert_rgb", cv2.CAP_PROP_CONVERT_RGB, 0),
            ("fourcc", cv2.CAP_PROP_FOURCC, cv2.VideoWriter_fourcc(*fourcc)),
            ("width", cv2.CAP_PROP_FRAME_WIDTH, width),
            ("height", cv2.CAP_PROP_FRAME_HEIGHT, height),
            ("fps", cv2.CAP_PROP_FPS, fps),
        ):
            print(f"set_{name}={int(bool(capture.set(prop, value)))}", flush=True)
        granted = decode_fourcc(capture.get(cv2.CAP_PROP_FOURCC))
        granted_width = int(capture.get(cv2.CAP_PROP_FRAME_WIDTH))
        granted_height = int(capture.get(cv2.CAP_PROP_FRAME_HEIGHT))
        print(f"backend={capture.getBackendName()}")
        print(f"granted width={granted_width} height={granted_height} "
              f"fps={capture.get(cv2.CAP_PROP_FPS)} fourcc={granted} "
              f"convert_rgb={int(capture.get(cv2.CAP_PROP_CONVERT_RGB))}")
        print(f"fourcc_requested={fourcc} fourcc_granted={granted} fourcc_match={int(granted == fourcc)}")
        granted_fps = capture.get(cv2.CAP_PROP_FPS)
        print(f"comparison={comparison(fourcc, width, height, fps, granted, granted_width, granted_height, granted_fps)}")
        print("opencv_reader=asynchronous source reader (cap_msmf.cpp L1241)", flush=True)
        print(f"start=first_frame wall_ms={wall_ms()}", flush=True)
        ok, frame = capture.read()
        print(f"done=first_frame wall_ms={wall_ms()}", flush=True)
        if not ok or frame is None:
            print("error_step=first_frame", file=sys.stderr, flush=True)
            return 5
        shape, dtype = tuple(frame.shape), str(frame.dtype)
        del frame
        for line in first_frame_lines(shape, dtype, granted, granted_width, granted_height):
            print(line, flush=True)
        times = []
        print(f"start=frames wall_ms={wall_ms()}", flush=True)
        for _ in range(FRAMES):
            ok, frame = capture.read()
            times.append(time.perf_counter())
            del frame
            if not ok:
                print(f"error_step=frames frames_read={len(times) - 1}", file=sys.stderr, flush=True)
                return 5
        print(f"done=frames wall_ms={wall_ms()}", flush=True)
        print(f"frames={len(times)}")
        print(f"elapsed_ms={round((times[-1] - times[0]) * 1000)}")
        summary = summarise(times)
        if summary is not None:
            median, worst, rate = summary
            print(f"fps={rate:.2f}\ninterval_median_us={median}\ninterval_worst_us={worst}")
        return 0
    finally:
        print(f"start=release wall_ms={wall_ms()}", flush=True)
        capture.release()
        print(f"done=release wall_ms={wall_ms()}", flush=True)


def main(argv):
    try:
        width, height, fps, fourcc = parse_args(argv)
    except ValueError as reason:
        print(f"camera_rate_windows.py: {reason}\n{USAGE}", file=sys.stderr)
        return 2
    if sys.platform != "win32":
        print("camera_rate_windows.py: needs Windows (OpenCV's Media Foundation backend)", file=sys.stderr)
        return 1
    print(f"pid={os.getpid()}", flush=True)
    print(f"image={getattr(sys, '_base_executable', sys.executable)}", flush=True)
    os.environ["OPENCV_VIDEOIO_MSMF_ENABLE_HW_TRANSFORMS"] = "0"
    try:
        import cv2
    except ImportError:
        print("camera_rate_windows.py: cv2 is missing (pip install opencv-python)", file=sys.stderr)
        return 1
    print(f"opencv_version={cv2.__version__}", flush=True)
    return measure(cv2, width, height, fps, fourcc)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
