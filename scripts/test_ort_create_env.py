# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests for ort_create_env.py. No library is loaded: the path does not exist.

Run with `python scripts/test_ort_create_env.py`. The two cases differ only
in the switch, so together they show that the switch is why it exits 2.
"""

import os
import subprocess
import sys
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ort_create_env.py")


def run(extra_env):
    env = {k: v for k, v in os.environ.items() if k not in ("ORT_DISABLE_TELEMETRY", "ORT_RUNNING_UNIT_TESTS")}
    env.update(extra_env)
    with tempfile.TemporaryDirectory() as directory:
        missing = os.path.join(directory, "no-such-onnxruntime-library")
        return subprocess.run([sys.executable, SCRIPT, missing], env=env, capture_output=True, text=True)


class Refusal(unittest.TestCase):
    def test_a_present_switch_exits_2_before_loading(self):
        for name in ("ORT_DISABLE_TELEMETRY", "ORT_RUNNING_UNIT_TESTS"):
            for value in ("1", ""):
                result = run({name: value})
                self.assertEqual(result.returncode, 2, (name, value, result.stderr))
                self.assertIn(name, result.stderr)
                self.assertEqual(result.stdout, "")

    def test_without_a_switch_the_missing_library_exits_1(self):
        result = run({})
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("could not load", result.stderr)
        self.assertEqual(result.stdout, "")


if __name__ == "__main__":
    unittest.main()
