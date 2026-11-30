# SPDX-License-Identifier: GPL-3.0-or-later
"""Spike S3's in-use probe on Windows (ADR-0008).

Run beside `crates/garim-capture/examples/spike_s3.rs` (or
`scripts/camera_rate_windows.py`) by `scripts/run_spike_s3_windows.ps1`.
Standard library only (`ctypes`, `winreg`); Python 3.13 or later.

    camera_in_use_windows.py [--poll <milliseconds>] [--pid <pid file>]

It opens no camera. It reads Media Foundation's sensor activity report:
`MFCreateSensorActivityMonitor` with a callback implemented here, then
`Start`. For every report the callback copies, for each device and each
process activity in it, the device's symbolic link, the process identifier
and the streaming flag; each report replaces the previous copy. The calls
follow Microsoft's documentation and Microsoft's sample (MIT):

  https://learn.microsoft.com/en-us/windows/win32/api/mfidl/nf-mfidl-mfcreatesensoractivitymonitor
  https://learn.microsoft.com/en-us/windows/win32/api/mfidl/nn-mfidl-imfsensoractivitymonitor
  https://learn.microsoft.com/en-us/windows/win32/api/mfidl/nn-mfidl-imfsensoractivitiesreportcallback
  https://learn.microsoft.com/en-us/windows/win32/api/mfidl/nn-mfidl-imfsensoractivitiesreport
  https://learn.microsoft.com/en-us/windows/win32/api/mfidl/nn-mfidl-imfsensoractivityreport
  https://learn.microsoft.com/en-us/windows/win32/api/mfidl/nf-mfidl-imfsensoractivityreport-getsymboliclink
  https://learn.microsoft.com/en-us/windows/win32/api/mfidl/nn-mfidl-imfsensorprocessactivity
  https://github.com/microsoft/Windows-Camera/tree/master/Samples/SensorActivityMonitorConsoleApp
    (main.cpp: MFStartup, then MFCreateSensorActivityMonitor, then Start)

Learn lists methods alphabetically, not in vtable order. The interface
identifiers and the method order below come from Microsoft's windows-rs
0.62.2 (https://github.com/microsoft/windows-rs, MIT OR Apache-2.0),
bindings generated from the Windows SDK headers:
`src/Windows/Win32/Media/MediaFoundation/mod.rs`, the `define_interface!`
lines and `*_Vtbl` structs of the interfaces named here. Only those
identifiers and that order are taken; no code is copied.

Before each reading lines `pid=` (this process) and `image=` (the
interpreter's real executable) are printed once. Each reading is one
tab-separated line:

  wall_ms=  pid_in_file=  example=  streaming=  process=  others=  devices=
  reports=  last_report_ms=  callback_errors=  registry_in_use=  end_ms=

`example` (from reports only) is `1` when the PID from the pid file is
listed for any device, streaming or not, `0` when the newest report does
not list it, `unknown` before the first report or without a PID.
`streaming` is that PID's streaming flag (`0` when not listed). `process`
is `alive`, `gone` or `unknown`, read from the system, never from a report:
a gone process is not a release. `others` lists the other PIDs as
`<pid>:<streaming>`. `last_report_ms` is when the newest report arrived
(`none` before one). `registry_in_use` is a second reading, never the one
that counts: the `NonPackaged` webcam consent-store entries whose
`LastUsedTimeStop` is 0, by executable name (`none`, or `unknown` when it
cannot be read). Microsoft does not document those values. Times are
wall-clock milliseconds from `time.time_ns()`.

Exit status: 0; 1 the monitor could not be created or started, or this is
not Windows; 2 usage. With `--poll` it runs until it is ended.
"""

import os
import sys
import threading
import time

USAGE = "usage: camera_in_use_windows.py [--poll <milliseconds>] [--pid <pid file>]"


def now_ms():
    return time.time_ns() // 1_000_000


def parse_args(argv):
    """Returns (poll milliseconds or None, pid file or None); raises ValueError."""
    poll, pid_file = None, None
    words = list(argv)
    while words:
        word = words.pop(0)
        if word == "--poll" and words and words[0].isdigit() and words[0].isascii():
            poll = int(words.pop(0))
        elif word == "--pid" and words and words[0]:
            pid_file = words.pop(0)
        else:
            raise ValueError(word)
    return poll, pid_file


def read_pid(pid_file):
    """The PID in the file, or None while it is missing, empty or not a number."""
    if pid_file is None:
        return None
    try:
        with open(pid_file, encoding="utf-8") as file:
            text = file.read().strip()
    except OSError:
        return None
    return int(text) if text.isascii() and text.isdigit() else None


def example_fields(snapshot, pid):
    """(example, streaming, others) from the newest report.

    `snapshot` is None before the first report, else a list of
    (symbolic link, pid, streaming) for every process activity in it.
    """
    others = {}
    listed, streaming = False, False
    for _link, activity_pid, active in snapshot or ():
        if activity_pid == pid:
            listed = True
            streaming = streaming or active
        else:
            others[activity_pid] = others.get(activity_pid, False) or active
    other_text = ",".join(f"{p}:{int(s)}" for p, s in sorted(others.items()))
    if snapshot is None or pid is None:
        return "unknown", "unknown", other_text
    if listed:
        return "1", str(int(streaming)), other_text
    return "0", "0", other_text


def format_line(fields):
    return "\t".join(f"{key}={value}" for key, value in fields)


class Reports:
    """What the callback copied; written on Media Foundation's threads."""

    def __init__(self):
        self.lock = threading.Lock()
        self.snapshot = None
        self.count = 0
        self.last_ms = None
        self.errors = 0

    def store(self, snapshot):
        with self.lock:
            self.snapshot = snapshot
            self.count += 1
            self.last_ms = now_ms()

    def failed(self):
        with self.lock:
            self.errors += 1

    def read(self):
        with self.lock:
            return self.snapshot, self.count, self.last_ms, self.errors


def reading(reports, pid_file, process_state, registry_in_use):
    """One probe line; `process_state(pid)` and `registry_in_use()` read the system."""
    start = now_ms()
    pid = read_pid(pid_file)
    snapshot, count, last_ms, errors = reports.read()
    example, streaming, others = example_fields(snapshot, pid)
    devices = "unknown" if snapshot is None else len({link for link, _, _ in snapshot})
    fields = [
        ("wall_ms", start),
        ("pid_in_file", "none" if pid is None else pid),
        ("example", example),
        ("streaming", streaming),
        ("process", "unknown" if pid is None else process_state(pid)),
        ("others", others),
        ("devices", devices),
        ("reports", count),
        ("last_report_ms", "none" if last_ms is None else last_ms),
        ("callback_errors", errors),
        ("registry_in_use", registry_in_use()),
    ]
    fields.append(("end_ms", now_ms()))
    return format_line(fields)


# --- Windows only below ---------------------------------------------------

# windows-rs 0.62.2 mod.rs, `define_interface!` lines (see the module header).
IID_IUNKNOWN = "00000000-0000-0000-c000-000000000046"
IID_REPORT_CALLBACK = "de5072ee-dbe3-46dc-8a87-b6f631194751"  # IMFSensorActivitiesReportCallback

# Vtable slots after IUnknown's QueryInterface (0), AddRef (1), Release (2),
# from the `*_Vtbl` structs in the same file.
RELEASE = 2
MONITOR_START = 3  # IMFSensorActivityMonitor: Start, Stop
REPORTS_GET_COUNT = 3  # IMFSensorActivitiesReport: GetCount,
REPORTS_GET_ACTIVITY_REPORT = 4  # GetActivityReport, GetActivityReportByDeviceName
REPORT_GET_SYMBOLIC_LINK = 4  # IMFSensorActivityReport: GetFriendlyName, GetSymbolicLink,
REPORT_GET_PROCESS_COUNT = 5  # GetProcessCount,
REPORT_GET_PROCESS_ACTIVITY = 6  # GetProcessActivity
PROCESS_GET_PROCESS_ID = 3  # IMFSensorProcessActivity: GetProcessId,
PROCESS_GET_STREAMING_STATE = 4  # GetStreamingState, GetStreamingMode, GetReportTime

MF_VERSION = 0x00020070  # windows-rs MF_VERSION = 131184 (MF_SDK_VERSION 2 << 16 | MF_API_VERSION 0x70)
MFSTARTUP_NOSOCKET = 1
COINIT_MULTITHREADED = 0
E_NOINTERFACE = -2147467262  # 0x80004002
SYMBOLIC_LINK_CHARS = 1024
PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
STILL_ACTIVE = 259
ERROR_INVALID_PARAMETER = 87
CONSENT_STORE = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam\NonPackaged"

# Kept for the life of the process: Media Foundation holds pointers to them.
_keep = []


def hex32(hr):
    return f"0x{hr & 0xFFFFFFFF:08X}"


def start_monitor(reports):
    """Creates and starts the monitor; returns None or an error text."""
    import ctypes
    import uuid
    from ctypes import POINTER, byref, c_uint32, c_ulong, c_void_p

    hresult = ctypes.c_long  # not ctypes.HRESULT, which raises on failure
    proto = ctypes.WINFUNCTYPE

    class GUID(ctypes.Structure):
        _fields_ = [("bytes", ctypes.c_ubyte * 16)]

    def guid_bytes(text):
        return uuid.UUID(text).bytes_le

    def call(pointer, slot, argtypes, *args):
        vtable = ctypes.cast(pointer, POINTER(POINTER(c_void_p)))[0]
        return proto(hresult, c_void_p, *argtypes)(vtable[slot])(pointer, *args)

    def release(pointer):
        vtable = ctypes.cast(pointer, POINTER(POINTER(c_void_p)))[0]
        proto(c_ulong, c_void_p)(vtable[RELEASE])(pointer)

    def checked(hr, what):
        if hr < 0:
            raise OSError(f"{what} {hex32(hr)}")

    def symbolic_link(activity):
        buffer = ctypes.create_unicode_buffer(SYMBOLIC_LINK_CHARS)
        written = c_uint32(0)
        hr = call(activity, REPORT_GET_SYMBOLIC_LINK, [c_void_p, c_uint32, POINTER(c_uint32)],
                  ctypes.cast(buffer, c_void_p), SYMBOLIC_LINK_CHARS, byref(written))
        checked(hr, "GetSymbolicLink")
        return buffer.value

    def processes(activity, link, snapshot):
        count = c_uint32(0)
        checked(call(activity, REPORT_GET_PROCESS_COUNT, [POINTER(c_uint32)], byref(count)),
                "GetProcessCount")
        for index in range(count.value):
            process = c_void_p()
            checked(call(activity, REPORT_GET_PROCESS_ACTIVITY, [c_uint32, POINTER(c_void_p)],
                         index, byref(process)), "GetProcessActivity")
            try:
                pid, streaming = c_uint32(0), ctypes.c_int(0)
                checked(call(process, PROCESS_GET_PROCESS_ID, [POINTER(c_uint32)], byref(pid)),
                        "GetProcessId")
                checked(call(process, PROCESS_GET_STREAMING_STATE, [POINTER(ctypes.c_int)],
                             byref(streaming)), "GetStreamingState")
                snapshot.append((link, pid.value, bool(streaming.value)))
            finally:
                release(process)

    def on_report(_this, report):
        # Never let an exception cross into Media Foundation; a report that
        # cannot be read whole is counted and leaves the last copy in place.
        try:
            snapshot = []
            count = c_uint32(0)
            checked(call(report, REPORTS_GET_COUNT, [POINTER(c_uint32)], byref(count)), "GetCount")
            for index in range(count.value):
                activity = c_void_p()
                checked(call(report, REPORTS_GET_ACTIVITY_REPORT, [c_uint32, POINTER(c_void_p)],
                             index, byref(activity)), "GetActivityReport")
                try:
                    processes(activity, symbolic_link(activity), snapshot)
                finally:
                    release(activity)
            reports.store(snapshot)
        except Exception:
            reports.failed()
        return 0

    accepted = {guid_bytes(IID_IUNKNOWN), guid_bytes(IID_REPORT_CALLBACK)}

    def query_interface(this, riid, out):
        if bytes(riid.contents.bytes) in accepted:
            out[0] = this
            return 0
        out[0] = None
        return E_NOINTERFACE

    # The object is never freed (it is module-level), so the count is nominal.
    def add_ref(_this):
        return 1

    query_type = proto(hresult, c_void_p, POINTER(GUID), POINTER(c_void_p))
    count_type = proto(c_ulong, c_void_p)
    report_type = proto(hresult, c_void_p, c_void_p)

    class Vtable(ctypes.Structure):
        _fields_ = [("QueryInterface", query_type), ("AddRef", count_type),
                    ("Release", count_type), ("OnActivitiesReport", report_type)]

    class Callback(ctypes.Structure):
        _fields_ = [("vtable", POINTER(Vtable))]

    vtable = Vtable(query_type(query_interface), count_type(add_ref), count_type(add_ref),
                    report_type(on_report))
    callback = Callback(ctypes.pointer(vtable))
    _keep.extend([vtable, callback])

    ole32 = ctypes.WinDLL("ole32")
    mfplat = ctypes.WinDLL("mfplat")
    ole32.CoInitializeEx.restype = hresult
    ole32.CoInitializeEx.argtypes = [c_void_p, ctypes.c_uint32]
    hr = ole32.CoInitializeEx(None, COINIT_MULTITHREADED)
    if hr < 0:
        return f"CoInitializeEx hresult={hex32(hr)}"
    mfplat.MFStartup.restype = hresult
    mfplat.MFStartup.argtypes = [c_ulong, c_ulong]
    hr = mfplat.MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET)
    if hr < 0:
        return f"MFStartup hresult={hex32(hr)}"
    create = None
    # Learn names mfsensorgroup as the library and mfplat.dll as the export.
    for name in ("mfsensorgroup", "mfplat"):
        try:
            create = getattr(ctypes.WinDLL(name), "MFCreateSensorActivityMonitor")
            break
        except (OSError, AttributeError):
            continue
    if create is None:
        return "MFCreateSensorActivityMonitor not found in mfsensorgroup.dll or mfplat.dll"
    create.restype = hresult
    create.argtypes = [c_void_p, POINTER(c_void_p)]
    monitor = c_void_p()
    hr = create(ctypes.addressof(callback), byref(monitor))
    if hr < 0 or not monitor.value:
        return f"MFCreateSensorActivityMonitor hresult={hex32(hr)}"
    _keep.append(monitor)
    hr = call(monitor, MONITOR_START, [])
    if hr < 0:
        return f"IMFSensorActivityMonitor::Start hresult={hex32(hr)}"
    return None


def process_state(pid):
    import ctypes

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.OpenProcess.restype = ctypes.c_void_p
    kernel32.OpenProcess.argtypes = [ctypes.c_uint32, ctypes.c_int, ctypes.c_uint32]
    kernel32.GetExitCodeProcess.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_uint32)]
    kernel32.CloseHandle.argtypes = [ctypes.c_void_p]
    handle = kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid)
    if not handle:
        # No such process; access denied and the rest cannot tell.
        return "gone" if ctypes.get_last_error() == ERROR_INVALID_PARAMETER else "unknown"
    try:
        code = ctypes.c_uint32(0)
        if not kernel32.GetExitCodeProcess(handle, ctypes.byref(code)):
            return "unknown"
        return "alive" if code.value == STILL_ACTIVE else "gone"
    finally:
        kernel32.CloseHandle(handle)


def registry_in_use():
    import winreg

    try:
        key = winreg.OpenKey(winreg.HKEY_CURRENT_USER, CONSENT_STORE)
    except FileNotFoundError:
        return "none"
    except OSError:
        return "unknown"
    names = []
    try:
        with key:
            index = 0
            while True:
                try:
                    name = winreg.EnumKey(key, index)
                except OSError:
                    break
                index += 1
                with winreg.OpenKey(key, name) as entry:
                    try:
                        stop, _ = winreg.QueryValueEx(entry, "LastUsedTimeStop")
                    except FileNotFoundError:
                        continue
                if stop == 0:
                    names.append(name.rsplit("#", 1)[-1].replace(",", " "))
    except OSError:
        return "unknown"
    return ",".join(names) or "none"


def main(argv):
    try:
        poll, pid_file = parse_args(argv)
    except ValueError:
        print(USAGE, file=sys.stderr)
        return 2
    if sys.platform != "win32":
        print("camera_in_use_windows.py: needs Windows (Media Foundation's sensor activity monitor)",
              file=sys.stderr)
        return 1
    print(f"pid={os.getpid()}", flush=True)
    print(f"image={getattr(sys, '_base_executable', sys.executable)}", flush=True)
    reports = Reports()
    error = start_monitor(reports)
    if error is not None:
        print(f"error={error}", file=sys.stderr, flush=True)
        return 1
    if poll is None:
        # A single reading taken at once would always precede the first report.
        time.sleep(0.5)
    print(reading(reports, pid_file, process_state, registry_in_use), flush=True)
    while poll is not None:
        time.sleep(poll / 1000)
        print(reading(reports, pid_file, process_state, registry_in_use), flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
