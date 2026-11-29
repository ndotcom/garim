# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests for fetch_onnxruntime.py.

Run with `python scripts/test_fetch_onnxruntime.py`. No test touches the
network or sleeps: downloads go through a fake opener, packages are small
zips built here whose size and SHA-256 the test computes and passes in, and
everything is written under temporary directories.

`GARIM_ORT_NUPKG` may name the real NuGet package; the test that checks the
member names against it is skipped otherwise.
"""

import hashlib
import http.client
import io
import os
import ssl
import sys
import tempfile
import unittest
import urllib.error
import zipfile
from unittest import mock

import fetch_onnxruntime as fetch


def build_package(directory, leave_out=()):
    """Write a zip laid out like the NuGet package; return (path, size, sha256)."""
    path = os.path.join(directory, "package.nupkg")
    with zipfile.ZipFile(path, "w") as archive:
        for rid, name in fetch.LIBRARIES.items():
            member = f"runtimes/{rid}/native/{name}"
            if member not in leave_out:
                archive.writestr(member, b"library for " + rid.encode())
        for name in fetch.COMMON_MEMBERS:
            if name not in leave_out:
                archive.writestr(name, b"text of " + name.encode())
    with open(path, "rb") as handle:
        data = handle.read()
    return path, len(data), hashlib.sha256(data).hexdigest()


class FakeResponse:
    """Hands out `data` and counts the bytes; raises `fail` on the second read."""

    def __init__(self, data, fail=None):
        self.data = data
        self.fail = fail
        self.handed_out = 0
        self.reads = 0

    def read(self, amount):
        self.reads += 1
        if self.fail is not None and self.reads > 1:
            raise self.fail
        chunk = self.data[self.handed_out:self.handed_out + amount]
        self.handed_out += len(chunk)
        return chunk

    def __enter__(self):
        return self

    def __exit__(self, *exc_info):
        return False


def opener_for(response):
    def opener(url, timeout):
        opener.timeout = timeout
        return response
    return opener


def refusing_opener(url, timeout):
    raise AssertionError("the opener must not be called")


def raising_opener(error):
    def opener(url, timeout):
        raise error
    return opener


class Temporary(unittest.TestCase):
    def setUp(self):
        holder = tempfile.TemporaryDirectory()
        self.addCleanup(holder.cleanup)
        self.dir = holder.name
        self.work = os.path.join(self.dir, "work")
        os.mkdir(self.work)
        quiet = mock.patch.object(sys, "stderr", io.StringIO())
        quiet.start()
        self.addCleanup(quiet.stop)

    def leftovers(self):
        return [name for name in os.listdir(self.work) if name.startswith((".new-", ".old-"))]


class DetectRid(unittest.TestCase):
    def test_detects_each_supported_rid(self):
        self.assertEqual(fetch.detect_rid("Linux", "x86_64"), "linux-x64")
        self.assertEqual(fetch.detect_rid("Linux", "aarch64"), "linux-arm64")
        self.assertEqual(fetch.detect_rid("Darwin", "arm64"), "osx-arm64")

    def test_windows_requires_an_explicit_rid(self):
        for machine in ("AMD64", "ARM64"):
            with self.assertRaises(fetch.FetchError) as caught:
                fetch.detect_rid("Windows", machine)
            self.assertIn("--rid win-x64", str(caught.exception))
            self.assertIn("--rid win-arm64", str(caught.exception))

    def test_unsupported_machine_is_refused(self):
        with self.assertRaises(fetch.FetchError) as caught:
            fetch.detect_rid("Darwin", "x86_64")
        message = str(caught.exception)
        self.assertIn("Darwin", message)
        self.assertIn("x86_64", message)
        for rid in fetch.LIBRARIES:
            self.assertIn(rid, message)


class VerifyPackage(Temporary):
    def test_package_with_wrong_size_is_refused(self):
        path, size, digest = build_package(self.dir)
        with self.assertRaises(fetch.FetchError) as caught:
            fetch.verify_package(path, size + 1, digest)
        self.assertIn(str(size + 1), str(caught.exception))
        self.assertIn(str(size), str(caught.exception))

    def test_package_with_wrong_hash_is_refused(self):
        path, size, digest = build_package(self.dir)
        wrong = "0" * 64
        with self.assertRaises(fetch.FetchError) as caught:
            fetch.verify_package(path, size, wrong)
        self.assertIn(wrong, str(caught.exception))
        self.assertIn(digest, str(caught.exception))


class Download(Temporary):
    def target(self):
        return os.path.join(self.work, fetch.PACKAGE_NAME)

    def assert_nothing_written(self):
        self.assertEqual(os.listdir(self.work), [])

    def test_download_longer_than_recorded_size_is_cut_off_and_removed(self):
        response = FakeResponse(b"x" * 11)
        with self.assertRaises(fetch.FetchError):
            fetch.download("https://example.invalid/p", self.target(), 10, opener_for(response))
        self.assert_nothing_written()

    def test_oversized_download_stops_before_reading_everything(self):
        response = FakeResponse(b"x" * (5 << 20))
        with self.assertRaises(fetch.FetchError):
            fetch.download("https://example.invalid/p", self.target(), 100, opener_for(response))
        self.assertLessEqual(response.handed_out, 1 << 20)
        self.assert_nothing_written()

    def test_download_failure_leaves_no_part_file(self):
        for error in (ConnectionResetError("reset"), http.client.IncompleteRead(b"")):
            with self.subTest(error=type(error).__name__):
                response = FakeResponse(b"x" * 10, fail=error)
                with self.assertRaises(fetch.FetchError) as caught:
                    fetch.download("https://example.invalid/p", self.target(), 10, opener_for(response))
                self.assertNotIn("certificate", str(caught.exception))
                self.assertGreater(response.handed_out, 0)
                self.assert_nothing_written()

    def test_certificate_failure_points_to_from_file(self):
        failure = ssl.SSLCertVerificationError("certificate verify failed")
        for error in (failure, urllib.error.URLError(failure)):
            with self.subTest(error=type(error).__name__):
                with self.assertRaises(fetch.FetchError) as caught:
                    fetch.download("https://example.invalid/p", self.target(), 10, raising_opener(error))
                self.assertIn("certificate store", str(caught.exception))
                self.assertIn("--from-file", str(caught.exception))
                self.assert_nothing_written()

    def test_download_uses_a_timeout(self):
        opener = opener_for(FakeResponse(b"x" * 10))
        fetch.download("https://example.invalid/p", self.target(), 10, opener)
        self.assertEqual(opener.timeout, 60)
        self.assertEqual(os.listdir(self.work), [fetch.PACKAGE_NAME])


class ObtainPackage(Temporary):
    def test_kept_package_is_reused_without_download(self):
        path, size, digest = build_package(self.dir)
        kept = os.path.join(self.work, fetch.PACKAGE_NAME)
        os.replace(path, kept)
        result = fetch.obtain_package(self.work, "https://example.invalid/p", size, digest, None, refusing_opener)
        self.assertEqual(result, kept)

    def test_corrupt_kept_package_is_replaced(self):
        path, size, digest = build_package(self.dir)
        kept = os.path.join(self.work, fetch.PACKAGE_NAME)
        with open(kept, "wb") as handle:
            handle.write(b"corrupt")
        with open(path, "rb") as handle:
            opener = opener_for(FakeResponse(handle.read()))
        result = fetch.obtain_package(self.work, "https://example.invalid/p", size, digest, None, opener)
        self.assertEqual(result, kept)
        fetch.verify_package(kept, size, digest)

    def test_from_file_is_verified_and_left_in_place(self):
        path, size, digest = build_package(self.dir)
        result = fetch.obtain_package(self.work, "https://example.invalid/p", size, digest, path, refusing_opener)
        self.assertEqual(result, path)
        self.assertTrue(os.path.isfile(path))
        self.assertEqual(os.listdir(self.work), [])
        with self.assertRaises(fetch.FetchError):
            fetch.obtain_package(self.work, "https://example.invalid/p", size + 1, digest, path, refusing_opener)
        self.assertTrue(os.path.isfile(path))


class Unpack(Temporary):
    def test_unpack_writes_library_and_licence_files(self):
        path, _, _ = build_package(self.dir)
        library = fetch.unpack(path, "linux-x64", self.work)
        destination = os.path.join(self.work, "linux-x64")
        self.assertTrue(os.path.isabs(library))
        self.assertEqual(library, os.path.abspath(os.path.join(destination, "libonnxruntime.so")))
        self.assertEqual(sorted(os.listdir(destination)), ["LICENSE", "ThirdPartyNotices.txt", "libonnxruntime.so"])
        with open(library, "rb") as handle:
            self.assertEqual(handle.read(), b"library for linux-x64")
        with open(os.path.join(destination, "LICENSE"), "rb") as handle:
            self.assertEqual(handle.read(), b"text of LICENSE")
        self.assertEqual(self.leftovers(), [])

    @unittest.skipIf(os.name == "nt", "Windows has no execute bit")
    def test_libraries_are_executable_after_unpack(self):
        path, _, _ = build_package(self.dir)
        for rid in fetch.LIBRARIES:
            with self.subTest(rid=rid):
                library = fetch.unpack(path, rid, self.work)
                self.assertEqual(os.stat(library).st_mode & 0o777, 0o755)

    def test_missing_member_fails_and_leaves_no_rid_directory(self):
        path, _, _ = build_package(self.dir, leave_out=("LICENSE",))
        with self.assertRaises(fetch.FetchError) as caught:
            fetch.unpack(path, "osx-arm64", self.work)
        self.assertIn("the package has no member LICENSE", str(caught.exception))
        self.assertEqual(os.listdir(self.work), [])

    def test_missing_member_keeps_existing_destination(self):
        path, _, _ = build_package(self.dir, leave_out=("runtimes/win-x64/native/onnxruntime.dll",))
        destination = os.path.join(self.work, "win-x64")
        os.mkdir(destination)
        with open(os.path.join(destination, "earlier"), "wb") as handle:
            handle.write(b"earlier run")
        with self.assertRaises(fetch.FetchError):
            fetch.unpack(path, "win-x64", self.work)
        self.assertEqual(os.listdir(destination), ["earlier"])
        self.assertEqual(self.leftovers(), [])

    def test_existing_destination_is_replaced(self):
        path, _, _ = build_package(self.dir)
        destination = os.path.join(self.work, "linux-arm64")
        os.mkdir(destination)
        with open(os.path.join(destination, "stale"), "wb") as handle:
            handle.write(b"stale")
        os.mkdir(os.path.join(self.work, ".new-crashed"))
        os.mkdir(os.path.join(self.work, ".old-crashed"))
        fetch.unpack(path, "linux-arm64", self.work)
        self.assertEqual(sorted(os.listdir(destination)), ["LICENSE", "ThirdPartyNotices.txt", "libonnxruntime.so"])
        self.assertEqual(self.leftovers(), [])

    def test_rename_is_retried_on_permission_error(self):
        source = os.path.join(self.work, "source")
        target = os.path.join(self.work, "target")
        with open(source, "wb") as handle:
            handle.write(b"data")
        real_replace = os.replace
        failures = [PermissionError("held by a scanner")] * 2

        def flaky_replace(src, dst):
            if failures:
                raise failures.pop()
            real_replace(src, dst)

        pauses = []
        with mock.patch.object(fetch.os, "replace", flaky_replace):
            fetch.rename_retrying(source, target, pause=pauses.append)
        self.assertEqual(pauses, [0.2, 0.4])
        self.assertTrue(os.path.isfile(target))

        pauses.clear()
        failures[:] = [PermissionError("held by a scanner")] * 5
        with mock.patch.object(fetch.os, "replace", flaky_replace):
            with self.assertRaises(fetch.FetchError) as caught:
                fetch.rename_retrying(target, source, pause=pauses.append)
        self.assertEqual(len(pauses), 4)
        self.assertIn("held by a scanner", str(caught.exception))

        pauses.clear()
        with self.assertRaises(fetch.FetchError):
            fetch.rename_retrying(os.path.join(self.work, "missing"), target, pause=pauses.append)
        self.assertEqual(pauses, [])

    def test_failed_install_restores_previous_destination(self):
        path, _, _ = build_package(self.dir)
        destination = os.path.join(self.work, "osx-arm64")
        os.mkdir(destination)
        with open(os.path.join(destination, "marker"), "wb") as handle:
            handle.write(b"earlier run")
        real_replace = os.replace

        def failing_replace(src, dst):
            if dst == destination and os.path.basename(src).startswith(".new-"):
                raise OSError("no space left on device")
            real_replace(src, dst)

        with mock.patch.object(fetch.os, "replace", failing_replace):
            with self.assertRaises(fetch.FetchError) as caught:
                fetch.unpack(path, "osx-arm64", self.work)
        self.assertIn("no space left on device", str(caught.exception))
        self.assertEqual(os.listdir(destination), ["marker"])
        self.assertEqual(self.leftovers(), [])

    def test_file_in_place_of_destination_or_sibling_is_replaced(self):
        path, _, _ = build_package(self.dir)
        for name in ("linux-x64", ".new-crashed", ".old-crashed"):
            with open(os.path.join(self.work, name), "wb") as handle:
                handle.write(b"a file, not a directory")
        fetch.unpack(path, "linux-x64", self.work)
        destination = os.path.join(self.work, "linux-x64")
        self.assertEqual(sorted(os.listdir(destination)), ["LICENSE", "ThirdPartyNotices.txt", "libonnxruntime.so"])
        self.assertEqual(self.leftovers(), [])


class Main(Temporary):
    def run_main(self, argv):
        stdout = io.TextIOWrapper(io.BytesIO())
        stderr = io.StringIO()
        with mock.patch.object(sys, "stdout", stdout), mock.patch.object(sys, "stderr", stderr):
            status = fetch.main(argv)
        stdout.flush()
        return status, stdout.buffer.getvalue(), stderr.getvalue()

    def package_constants(self, size, digest):
        return mock.patch.multiple(fetch, PACKAGE_SIZE=size, PACKAGE_SHA256=digest)

    def test_main_prints_only_the_library_path_on_stdout(self):
        path, size, digest = build_package(self.dir)
        with self.package_constants(size, digest):
            status, out, _ = self.run_main(["--rid", "linux-x64", "--work-dir", self.work, "--from-file", path])
        self.assertEqual(status, 0)
        library = os.path.abspath(os.path.join(self.work, "linux-x64", "libonnxruntime.so"))
        self.assertEqual(out, library.encode() + b"\n")

    def test_explicit_rid_skips_detection(self):
        path, size, digest = build_package(self.dir)
        with self.package_constants(size, digest), \
                mock.patch.object(fetch, "detect_rid", side_effect=AssertionError("detect_rid was called")):
            status, _, _ = self.run_main(["--rid", "win-arm64", "--work-dir", self.work, "--from-file", path])
        self.assertEqual(status, 0)

    def test_main_returns_one_and_writes_nothing_on_failure(self):
        path, size, digest = build_package(self.dir)
        with self.package_constants(size + 1, digest):
            status, out, err = self.run_main(["--rid", "linux-x64", "--work-dir", self.work, "--from-file", path])
        self.assertEqual(status, 1)
        self.assertEqual(out, b"")
        self.assertIn(str(size + 1), err)
        self.assertEqual(os.listdir(self.work), [])


class RealPackage(unittest.TestCase):
    @unittest.skipUnless(os.environ.get("GARIM_ORT_NUPKG"), "GARIM_ORT_NUPKG does not name the real package")
    def test_every_rid_names_members_that_exist_in_the_real_package(self):
        path = os.environ["GARIM_ORT_NUPKG"]
        fetch.verify_package(path, fetch.PACKAGE_SIZE, fetch.PACKAGE_SHA256)
        with zipfile.ZipFile(path) as archive:
            members = set(archive.namelist())
        for rid, name in fetch.LIBRARIES.items():
            self.assertIn(f"runtimes/{rid}/native/{name}", members)
        for name in fetch.COMMON_MEMBERS:
            self.assertIn(name, members)


if __name__ == "__main__":
    unittest.main()
