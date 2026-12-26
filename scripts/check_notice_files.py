# SPDX-License-Identifier: GPL-3.0-or-later
"""Notice a crate in the lock that ships a NOTICE file (#976).

Apache-2.0, section 4(d), asks a distribution to carry the attribution
notices of a "NOTICE" text file the work ships; the licence page carries
licence texts, not such files. This script runs `cargo metadata` in the
repository root (it resolves the lock's packages for every target and
compiles nothing) and, for every package that is not a workspace member,
lists the files at the top of its package directory whose name, ignoring
case, starts with "notice". It fails unless that set of (name, version,
file) equals KNOWN, so a new file, or a listed one that left the lock, is
seen.

Outside the watch, on purpose: files below a package's top level (the ASF
places the file at the top of the source tree), names that hold "notice"
without starting with it (`THIRD-PARTY-NOTICES.txt`), and a directory
named `notice...`.

    python3 -B scripts/check_notice_files.py

Exit 0 with one line on standard output; 1 with each problem on its own
line on standard error; 2 when `cargo metadata` cannot be run, exits
non-zero (its standard error reaches the log as is) or prints no JSON.

Python 3.9 or newer, standard library only, one file.
"""

import json
import os
import subprocess
import sys

# Every NOTICE file the lock's packages ship, with why the licence page
# needs nothing more for it.
KNOWN = {
    ("cfg_aliases", "0.2.2", "NOTICES.md"): "an MIT text, on the licence page under cfg_aliases; a build dependency",
}

REPOSITORY = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def metadata():
    """`cargo metadata`'s parsed output; None, said on standard error, when there is none."""
    command = ["cargo", "metadata", "--format-version", "1", "--all-features", "--locked"]
    try:
        done = subprocess.run(command, cwd=REPOSITORY, stdout=subprocess.PIPE, encoding="utf-8", check=False)
    except OSError as error:
        print(f"cannot run cargo metadata: {error}", file=sys.stderr)
        return None
    if done.returncode != 0:
        print(f"cargo metadata exited with {done.returncode}", file=sys.stderr)
        return None
    try:
        return json.loads(done.stdout)
    except ValueError as error:
        print(f"cargo metadata printed no JSON: {error}", file=sys.stderr)
        return None


def notice_files(meta):
    """The (name, version, file) set of the non-member packages, the problems met, and how
    many packages were read. A relative `manifest_path` is read from the repository root."""
    try:
        members = set(meta["workspace_members"])
        packages = list(meta["packages"])
    except (KeyError, TypeError) as error:
        return set(), [f"cargo metadata's output is malformed: {error}"], 0
    found, problems, read = set(), [], 0
    for package in packages:
        try:
            if package["id"] in members:
                continue
            name, version = package["name"], package["version"]
            root = os.path.dirname(os.path.join(REPOSITORY, package["manifest_path"]))
        except (KeyError, TypeError) as error:
            problems.append(f"a package in cargo metadata's output is malformed: {error}")
            continue
        if not os.path.isdir(root) or not os.path.isfile(os.path.join(root, "Cargo.toml")):
            problems.append(f"{name} {version}: its package directory is not there: {root}")
            continue
        read += 1
        for entry in os.listdir(root):
            if entry.casefold().startswith("notice") and os.path.isfile(os.path.join(root, entry)):
                found.add((name, version, entry))
    if read == 0:
        problems.append("no package outside the workspace was read")
    return found, problems, read


def problems(found, known):
    """Each difference between the files found and the table, sorted."""
    lines = [
        f"{name} {version} ships {file}: read it; if it holds attribution notices of an "
        "Apache-2.0 work that Garim ships, the licence page has to carry them (ask the "
        "licence auditor); then add it to KNOWN with the reason"
        for name, version, file in found - set(known)
    ]
    lines += [
        f"{name} {version} {file} is listed in KNOWN but is not in the lock's packages any "
        "more: update the list"
        for name, version, file in set(known) - found
    ]
    return sorted(lines)


def main():
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8")
    meta = metadata()
    if meta is None:
        return 2
    found, met, read = notice_files(meta)
    met += problems(found, KNOWN)
    for problem in met:
        print(problem, file=sys.stderr)
    if met:
        return 1
    print(f"notice files: ok ({read} packages read, {len(found)} notice files, all listed)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
