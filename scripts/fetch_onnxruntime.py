# SPDX-License-Identifier: GPL-3.0-or-later
"""Fetch the ONNX Runtime library for one platform (ADR-0007).

Downloads Microsoft.ML.OnnxRuntime from api.nuget.org, refuses it unless its
size and SHA-256 match the values written below, and unpacks the main
library with LICENSE and ThirdPartyNotices.txt into `<work dir>/<rid>`.
Standard output carries one line, the library's absolute path; progress and
errors go to standard error. Exit status 1 means nothing usable was produced.

    python scripts/fetch_onnxruntime.py [--rid RID] [--work-dir DIR] [--from-file NUPKG]

Precedents: rust-lang/rust `src/bootstrap/bootstrap.py` downloads into a
temporary file, verifies its SHA-256 and only then moves it into place
(https://github.com/rust-lang/rust/blob/7f04ca52bdda/src/bootstrap/bootstrap.py);
Cap keeps its native dependencies under `target/` (`scripts/setup.js` at
https://github.com/CapSoftware/Cap/blob/5a1b9c73a5b6/scripts/setup.js).

Not here on purpose: no stamp file (every run verifies the package and
unpacks it again, which takes seconds) and no lock against two runs on the
same work directory at once.

Python 3.9 or newer, standard library only.
"""

import argparse
import hashlib
import http.client
import os
import platform
import shutil
import ssl
import sys
import tempfile
import time
import urllib.error
import urllib.request
import zipfile

VERSION = "1.31.0"
PACKAGE_NAME = "microsoft.ml.onnxruntime.1.31.0.nupkg"
PACKAGE_URL = "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.31.0/" + PACKAGE_NAME
PACKAGE_SIZE = 159626085
PACKAGE_SHA256 = "7e35fdb4f5adb62f01e60798e2e5ed05108f5fbbe1cca03fbcc37903cf7c5e3b"
COMMON_MEMBERS = ("LICENSE", "ThirdPartyNotices.txt")
# rid -> main library; its member is "runtimes/<rid>/native/<name>". The
# package also has `*_providers_shared.*` and `.lib` files; they are not
# unpacked, because only plug-in execution providers load the former and
# nothing links against the latter.
LIBRARIES = {
    "linux-x64": "libonnxruntime.so",
    "linux-arm64": "libonnxruntime.so",
    "osx-arm64": "libonnxruntime.dylib",
    "win-x64": "onnxruntime.dll",
    "win-arm64": "onnxruntime.dll",
}
DETECTED = {
    ("Linux", "x86_64"): "linux-x64",
    ("Linux", "aarch64"): "linux-arm64",
    ("Darwin", "arm64"): "osx-arm64",
}
CHUNK = 1 << 20
TIMEOUT_SECONDS = 60
RENAME_ATTEMPTS = 5
RENAME_PAUSE_STEP = 0.2
NEW_PREFIX = ".new-"
OLD_PREFIX = ".old-"
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


class FetchError(Exception):
    """A failure with a message for the user; main prints it and returns 1."""


def progress(message):
    print(message, file=sys.stderr)


def detect_rid(system, machine):
    if system == "Windows":
        # An emulated interpreter reports the emulated machine (ADR-0007).
        raise FetchError("on Windows pass --rid win-x64 or --rid win-arm64")
    rid = DETECTED.get((system, machine))
    if rid is None:
        raise FetchError(f"no ONNX Runtime build for {system} {machine}; supported: {', '.join(LIBRARIES)}")
    return rid


def verify_package(path, size, sha256):
    try:
        actual_size = os.path.getsize(path)
        if actual_size != size:
            raise FetchError(f"{path}: expected {size} bytes, found {actual_size}")
        digest = hashlib.sha256()
        with open(path, "rb") as handle:
            for block in iter(lambda: handle.read(CHUNK), b""):
                digest.update(block)
    except OSError as error:
        raise FetchError(f"cannot read {path}: {error}") from error
    if digest.hexdigest() != sha256:
        raise FetchError(f"{path}: expected SHA-256 {sha256}, found {digest.hexdigest()}")


def rename_retrying(source, target, pause=time.sleep):
    # Virus scanners on Windows hold freshly written files for a moment, so a
    # rename can fail with PermissionError and succeed shortly after. rustup
    # retries its renames for this (`src/utils/mod.rs` `rename`,
    # rust-lang/rustup@c2a1d19eb11d, issue 1870) and pip retries `rmtree` for
    # 3 s (`src/pip/_internal/utils/misc.py`, pypa/pip@5b4d45102eb5).
    for attempt in range(1, RENAME_ATTEMPTS + 1):
        try:
            os.replace(source, target)
            return
        except PermissionError as error:
            if attempt == RENAME_ATTEMPTS:
                raise FetchError(f"cannot rename {source} to {target}: {error}") from error
            pause(RENAME_PAUSE_STEP * attempt)
        except OSError as error:
            raise FetchError(f"cannot rename {source} to {target}: {error}") from error


def certificate_failure(error):
    if isinstance(error, urllib.error.URLError):
        error = error.reason
    return isinstance(error, ssl.SSLCertVerificationError)


def download(url, target, size, opener=urllib.request.urlopen):
    part = target + ".part"
    renamed = False
    try:
        with opener(url, timeout=TIMEOUT_SECONDS) as response, open(part, "wb") as handle:
            total = 0
            for block in iter(lambda: response.read(CHUNK), b""):
                total += len(block)
                if total > size:
                    raise FetchError(f"{url}: more than the expected {size} bytes; stopped")
                handle.write(block)
        rename_retrying(part, target)
        renamed = True
    except (OSError, http.client.HTTPException) as error:
        if certificate_failure(error):
            raise FetchError(
                f"{url}: the server certificate could not be verified ({error}). Python checks it against "
                "the system certificate store; fix that store, or download the package another way and "
                "pass it with --from-file"
            ) from error
        raise FetchError(f"{url}: download failed: {error}") from error
    finally:
        if not renamed and os.path.lexists(part):
            os.remove(part)


def remove_file(path):
    try:
        os.remove(path)
    except OSError as error:
        raise FetchError(f"cannot remove {path}: {error}") from error


def obtain_package(work_dir, url, size, sha256, from_file, opener=urllib.request.urlopen):
    try:
        os.makedirs(work_dir, exist_ok=True)
    except OSError as error:
        raise FetchError(f"cannot create {work_dir}: {error}") from error
    if from_file is not None:
        verify_package(from_file, size, sha256)
        return from_file
    kept = os.path.join(work_dir, PACKAGE_NAME)
    if os.path.lexists(kept):
        try:
            verify_package(kept, size, sha256)
            progress(f"using the kept package {kept}")
            return kept
        except FetchError as error:
            progress(f"{error}; downloading it again")
            remove_file(kept)
    progress(f"downloading {url}")
    download(url, kept, size, opener)
    try:
        verify_package(kept, size, sha256)
    except FetchError:
        remove_file(kept)
        raise
    return kept


def remove_quietly(path):
    """Remove a file or a directory tree, ignoring errors; rmtree alone leaves files."""
    if os.path.isdir(path) and not os.path.islink(path):
        shutil.rmtree(path, ignore_errors=True)
    else:
        try:
            os.remove(path)
        except OSError:
            pass


def remove_stale_siblings(work_dir):
    """Remove temporary entries left by an earlier run that was killed."""
    for entry in os.scandir(work_dir):
        if entry.name.startswith((NEW_PREFIX, OLD_PREFIX)):
            remove_quietly(entry.path)


def write_members(package, rid, directory):
    """Write the rid's library and the common members; return the library path."""
    library = os.path.join(directory, LIBRARIES[rid])
    wanted = [(f"runtimes/{rid}/native/{LIBRARIES[rid]}", library)]
    wanted += [(member, os.path.join(directory, member)) for member in COMMON_MEMBERS]
    try:
        with zipfile.ZipFile(package) as archive:
            for member, path in wanted:
                try:
                    data = archive.read(member)
                except KeyError:
                    raise FetchError(f"the package has no member {member}") from None
                with open(path, "wb") as handle:
                    handle.write(data)
        if os.name != "nt":
            # The archive stores mode 0, and dlopen needs a readable file.
            os.chmod(library, 0o755)
    except (OSError, zipfile.BadZipFile) as error:
        raise FetchError(f"cannot unpack {package}: {error}") from error
    return library


def install(new, destination, old):
    """Put `new` at `destination`, keeping the old destination until it is in place."""
    had_old = os.path.lexists(destination)
    if had_old:
        try:
            rename_retrying(destination, old)
        except FetchError:
            shutil.rmtree(new, ignore_errors=True)
            raise
    try:
        rename_retrying(new, destination)
    except FetchError as error:
        if had_old:
            try:
                rename_retrying(old, destination)
            except FetchError:
                raise FetchError(f"{error}; the previous files are in {old}, the new ones in {new}") from error
        shutil.rmtree(new, ignore_errors=True)
        raise
    if had_old:
        remove_quietly(old)


def unpack(package, rid, work_dir):
    try:
        remove_stale_siblings(work_dir)
        new = tempfile.mkdtemp(prefix=NEW_PREFIX, dir=work_dir)
    except OSError as error:
        raise FetchError(f"cannot prepare {work_dir}: {error}") from error
    try:
        library = write_members(package, rid, new)
    except FetchError:
        shutil.rmtree(new, ignore_errors=True)
        raise
    destination = os.path.join(work_dir, rid)
    old = os.path.join(work_dir, OLD_PREFIX + os.path.basename(new)[len(NEW_PREFIX):])
    install(new, destination, old)
    return os.path.abspath(os.path.join(destination, os.path.basename(library)))


def main(argv):
    parser = argparse.ArgumentParser(description="Fetch the ONNX Runtime library (ADR-0007).")
    parser.add_argument("--rid", choices=list(LIBRARIES), default=None,
                        help="runtime identifier; required on Windows, detected elsewhere")
    parser.add_argument("--work-dir", default=os.path.join(ROOT, "target", "onnxruntime", VERSION),
                        help="where the package is kept and the library unpacked")
    parser.add_argument("--from-file", default=None,
                        help="use this downloaded package instead of downloading it")
    args = parser.parse_args(argv)
    try:
        rid = args.rid
        if rid is None:
            rid = detect_rid(platform.system(), platform.machine())
        package = obtain_package(args.work_dir, PACKAGE_URL, PACKAGE_SIZE, PACKAGE_SHA256, args.from_file)
        progress(f"unpacking {rid} into {os.path.join(args.work_dir, rid)}")
        library = unpack(package, rid, args.work_dir)
    except FetchError as error:
        progress(f"error: {error}")
        return 1
    sys.stdout.flush()
    sys.stdout.buffer.write(library.encode() + b"\n")
    sys.stdout.buffer.flush()
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
