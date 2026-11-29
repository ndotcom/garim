# SPDX-License-Identifier: GPL-3.0-or-later
"""Create one ONNX Runtime environment with the telemetry switches unset.

CI control, never shipped. This is the one permitted second initialiser of
ONNX Runtime besides `garim_vision::runtime::onnx_runtime` (ADR-0007): CI
runs it to show that its telemetry checks can see telemetry when the
switches are off, on Linux and macOS under `scripts/run_offline.sh` with the
network denied, on Windows inside an ETW trace.

    GARIM_TELEMETRY_CONTROL=1 python scripts/ort_create_env.py <absolute library path>

Prints `environment created` and exits 0. Exit 1: the library did not load,
or `CreateEnv` failed. Exit 2: wrong arguments; GARIM_TELEMETRY_CONTROL is
not exactly `1`, so it never runs with telemetry on from an ordinary shell
by accident (CI sets it inside the offline or traced run only); or a switch
variable is present at all, so this can never be mistaken for the measured
run. Both are checked before the library is loaded.

It calls `OrtGetApiBase()->GetApi(17)->CreateEnv` through `ctypes`, because
the job has no `onnxruntime` Python package. `CreateEnv` is the fourth entry
of `OrtApi`, after `CreateStatus`, `GetErrorCode` and `GetErrorMessage`
(`onnxruntime_c_api.h`). It ends with `os._exit(0)` so the library's
teardown does not run (liteparse reports aborts there with telemetry on).
"""

import ctypes
import os
import sys

SWITCHES = ("ORT_DISABLE_TELEMETRY", "ORT_RUNNING_UNIT_TESTS")
GATE = "GARIM_TELEMETRY_CONTROL"
ORT_API_VERSION = 17
ORT_LOGGING_LEVEL_WARNING = 2
CREATE_ENV_INDEX = 3


class OrtApiBase(ctypes.Structure):
    _fields_ = [("GetApi", ctypes.c_void_p), ("GetVersionString", ctypes.c_void_p)]


def create_env(path):
    """Return None on success, or the reason it failed."""
    lib = ctypes.CDLL(path)
    lib.OrtGetApiBase.restype = ctypes.c_void_p
    base_pointer = lib.OrtGetApiBase()
    if not base_pointer:
        return "OrtGetApiBase returned null"
    base = OrtApiBase.from_address(base_pointer)
    get_api = ctypes.CFUNCTYPE(ctypes.c_void_p, ctypes.c_uint32)(base.GetApi)
    api = get_api(ORT_API_VERSION)
    if not api:
        return f"GetApi({ORT_API_VERSION}) returned null"
    table = (ctypes.c_void_p * (CREATE_ENV_INDEX + 1)).from_address(api)
    create = ctypes.CFUNCTYPE(
        ctypes.c_void_p, ctypes.c_int, ctypes.c_char_p, ctypes.POINTER(ctypes.c_void_p)
    )(table[CREATE_ENV_INDEX])
    env = ctypes.c_void_p()
    status = create(ORT_LOGGING_LEVEL_WARNING, b"garim-control", ctypes.byref(env))
    if status:
        return "CreateEnv returned an error status"
    if not env:
        return "CreateEnv returned no environment"
    return None


def main(argv):
    if len(argv) != 2:
        print("usage: ort_create_env.py <absolute library path>", file=sys.stderr)
        return 2
    if os.environ.get(GATE) != "1":
        print(
            f"refusing to run: {GATE}=1 is not set; this control loads ONNX Runtime with telemetry on,"
            " so run it only under scripts/run_offline.sh or the CI trace",
            file=sys.stderr,
        )
        return 2
    present = [name for name in SWITCHES if name in os.environ]
    if present:
        print(
            f"refusing to run: {', '.join(present)} is set; this control runs without the switches",
            file=sys.stderr,
        )
        return 2
    try:
        reason = create_env(argv[1])
    except OSError as error:
        reason = f"could not load {argv[1]}: {error}"
    if reason is not None:
        print(reason, file=sys.stderr)
        return 1
    print("environment created", flush=True)
    return 0


if __name__ == "__main__":
    status = main(sys.argv)
    sys.stderr.flush()
    os._exit(status)
