# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests for check_notice_files.py.

Run with `python3 -B scripts/test_check_notice_files.py`. Package
directories are made in a temporary tree and the metadata is a dict in
`cargo metadata`'s shape; no test runs cargo.
"""

import json
import os
import subprocess
import tempfile
import unittest
from unittest import mock

import check_notice_files as check

CFG = ("cfg_aliases", "0.2.2", "NOTICES.md")


class Tree:
    """Package directories under a temporary root, and their metadata."""

    def __init__(self, root):
        self.root = root
        self.meta = {"packages": [], "workspace_members": []}

    def package(self, name, version, files=(), member=False, manifest=True):
        directory = os.path.join(self.root, f"{name}-{version}")
        os.makedirs(directory, exist_ok=True)
        if manifest:
            open(os.path.join(directory, "Cargo.toml"), "w").close()
        for path in files:
            full = os.path.join(directory, path)
            os.makedirs(os.path.dirname(full), exist_ok=True)
            open(full, "w").close()
        package_id = f"registry+https://github.com/rust-lang/crates.io-index#{name}@{version}"
        self.meta["packages"].append(
            {
                "name": name,
                "version": version,
                "id": package_id,
                "manifest_path": os.path.join(directory, "Cargo.toml"),
            }
        )
        if member:
            self.meta["workspace_members"].append(package_id)
        return directory


class CheckNoticeFilesTest(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.tree = Tree(self.directory.name)

    def tearDown(self):
        self.directory.cleanup()

    def problems(self, known):
        found, problems, _ = check.notice_files(self.tree.meta)
        return problems + check.problems(found, known)

    def assert_fails(self, known, expected):
        problems = self.problems(known)
        self.assertTrue(any(expected in p for p in problems), problems)

    def test_the_listed_file_passes(self):
        self.tree.package("cfg_aliases", "0.2.2", ["NOTICES.md", "LICENSE"])
        self.tree.package("other", "1.0.0", ["LICENSE-MIT"])
        self.assertEqual(self.problems({CFG: "why"}), [])

    def test_the_table_holds_cfg_aliases(self):
        self.assertIn(CFG, check.KNOWN)

    def test_a_new_notice_file_fails_and_is_named(self):
        self.tree.package("cfg_aliases", "0.2.2", ["NOTICES.md"])
        self.tree.package("ring", "0.17.8", ["NOTICE"])
        self.assert_fails({CFG: "why"}, "ring 0.17.8 ships NOTICE: read it")

    def test_case_and_suffix_are_caught(self):
        self.tree.package("a", "1.0.0", ["notice.txt", "NOTICE-APACHE", "Notices.md"])
        found, problems, _ = check.notice_files(self.tree.meta)
        self.assertEqual(problems, [])
        self.assertEqual(
            found,
            {("a", "1.0.0", "notice.txt"), ("a", "1.0.0", "NOTICE-APACHE"), ("a", "1.0.0", "Notices.md")},
        )

    def test_a_name_that_only_holds_notice_is_not_found(self):
        self.tree.package("a", "1.0.0", ["THIRD-PARTY-NOTICES.txt"])
        found, _, _ = check.notice_files(self.tree.meta)
        self.assertEqual(found, set())

    def test_a_file_below_the_top_level_is_not_looked_at(self):
        self.tree.package("a", "1.0.0", [os.path.join("sub", "NOTICE")])
        found, problems, _ = check.notice_files(self.tree.meta)
        self.assertEqual((found, problems), (set(), []))

    def test_a_directory_named_notice_is_ignored(self):
        directory = self.tree.package("a", "1.0.0")
        os.makedirs(os.path.join(directory, "NOTICE"))
        found, _, _ = check.notice_files(self.tree.meta)
        self.assertEqual(found, set())

    def test_a_listed_file_that_is_gone_fails(self):
        self.tree.package("cfg_aliases", "0.2.2", ["LICENSE"])
        self.assert_fails(
            {CFG: "why"},
            "cfg_aliases 0.2.2 NOTICES.md is listed in KNOWN but is not in the lock's packages any more",
        )

    def test_a_listed_version_that_changed_fails_both_ways(self):
        self.tree.package("cfg_aliases", "0.2.3", ["NOTICES.md"])
        problems = self.problems({CFG: "why"})
        self.assertTrue(any("cfg_aliases 0.2.3 ships NOTICES.md" in p for p in problems), problems)
        self.assertTrue(any("cfg_aliases 0.2.2 NOTICES.md is listed in KNOWN" in p for p in problems), problems)

    def test_a_workspace_members_own_notice_is_ignored(self):
        self.tree.package("garim-core", "0.0.10", ["NOTICE"], member=True)
        self.tree.package("other", "1.0.0")
        self.assertEqual(self.problems({}), [])

    def test_no_package_outside_the_workspace_fails(self):
        self.tree.package("garim-core", "0.0.10", member=True)
        self.assert_fails({}, "no package outside the workspace was read")

    def test_a_package_directory_without_cargo_toml_fails(self):
        self.tree.package("a", "1.0.0", ["NOTICE"], manifest=False)
        self.assert_fails({}, "a 1.0.0: its package directory is not there")

    def test_a_missing_package_directory_fails(self):
        directory = self.tree.package("a", "1.0.0")
        os.remove(os.path.join(directory, "Cargo.toml"))
        os.rmdir(directory)
        self.assert_fails({}, "a 1.0.0: its package directory is not there")

    def test_a_missing_key_is_a_problem(self):
        self.tree.package("a", "1.0.0")
        del self.tree.meta["packages"][0]["manifest_path"]
        found, problems, _ = check.notice_files(self.tree.meta)
        self.assertTrue(any("is malformed" in p and "manifest_path" in p for p in problems), problems)
        del self.tree.meta["workspace_members"]
        found, problems, _ = check.notice_files(self.tree.meta)
        self.assertTrue(any("is malformed" in p and "workspace_members" in p for p in problems), problems)

    def test_the_count_is_of_the_packages_read(self):
        self.tree.package("garim-core", "0.0.10", member=True)
        self.tree.package("a", "1.0.0")
        self.tree.package("b", "1.0.0", ["NOTICE"])
        _, _, read = check.notice_files(self.tree.meta)
        self.assertEqual(read, 2)

    def test_a_relative_manifest_path_is_read_from_the_repository_root(self):
        self.tree.package("a", "1.0.0", ["NOTICE"])
        self.tree.meta["packages"][0]["manifest_path"] = os.path.join("a-1.0.0", "Cargo.toml")
        with mock.patch.object(check, "REPOSITORY", self.tree.root):
            found, problems, _ = check.notice_files(self.tree.meta)
        self.assertEqual((found, problems), ({("a", "1.0.0", "NOTICE")}, []))

    def test_problems_are_sorted(self):
        found = {("b", "1", "NOTICE"), ("a", "1", "NOTICE")}
        problems = check.problems(found, {})
        self.assertEqual(problems, sorted(problems))

    def test_the_command_asks_for_all_features_and_the_locked_resolution(self):
        result = subprocess.CompletedProcess([], 0, stdout='{"packages": [], "workspace_members": []}')
        with mock.patch.object(check.subprocess, "run", return_value=result) as run:
            self.assertEqual(check.metadata(), {"packages": [], "workspace_members": []})
        argv = run.call_args.args[0]
        self.assertEqual(argv[:2], ["cargo", "metadata"])
        self.assertIn("--all-features", argv)
        self.assertIn("--locked", argv)
        self.assertNotIn("--no-deps", argv)
        repository = os.path.dirname(os.path.dirname(os.path.abspath(check.__file__)))
        self.assertEqual(run.call_args.kwargs["cwd"], repository)
        self.assertEqual(run.call_args.kwargs["encoding"], "utf-8")
        # cargo's own standard error must reach the log.
        self.assertNotIn("stderr", run.call_args.kwargs)
        self.assertNotIn("capture_output", run.call_args.kwargs)

    def run_main(self, result):
        with mock.patch.object(check.subprocess, "run", return_value=result):
            with mock.patch.object(check.sys, "stdout") as out, mock.patch.object(check.sys, "stderr") as err:
                code = check.main()
        return code, "".join(c.args[0] for c in out.write.call_args_list), "".join(
            c.args[0] for c in err.write.call_args_list
        )

    def test_a_failing_cargo_metadata_exits_2(self):
        # cargo's own standard error is not captured: it reaches the log as is.
        code, _, err = self.run_main(subprocess.CompletedProcess([], 101, stdout=""))
        self.assertEqual(code, 2)
        self.assertIn("cargo metadata exited with 101", err)

    def test_output_that_is_not_json_exits_2(self):
        code, _, _ = self.run_main(subprocess.CompletedProcess([], 0, stdout="not json"))
        self.assertEqual(code, 2)

    def test_a_malformed_structure_exits_1(self):
        code, _, err = self.run_main(subprocess.CompletedProcess([], 0, stdout="{}"))
        self.assertEqual(code, 1)
        self.assertIn("workspace_members", err)

    def test_the_command_line_says_ok_or_lists_problems(self):
        for name, version, file in check.KNOWN:
            self.tree.package(name, version, [file])
        self.tree.package("other", "1.0.0")
        result = subprocess.CompletedProcess([], 0, stdout=json.dumps(self.tree.meta))
        code, out, err = self.run_main(result)
        self.assertEqual((code, err), (0, ""))
        self.assertRegex(out, r"^notice files: ok \(\d+ packages read, \d+ notice files, all listed\)\n$")
        self.tree.package("ring", "0.17.8", ["NOTICE"])
        result.stdout = json.dumps(self.tree.meta)
        code, _, err = self.run_main(result)
        self.assertEqual(code, 1)
        self.assertIn("ring 0.17.8 ships NOTICE", err)


if __name__ == "__main__":
    unittest.main()
