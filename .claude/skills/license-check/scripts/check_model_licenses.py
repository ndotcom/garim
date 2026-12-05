"""Verify bundled model assets against models/MANIFEST.toml.

A model directory passes only when it has LICENSE and MODEL_CARD.md, every
other file in it except an optional NOTICE is declared exactly once in a
[[model]] table carrying the directory's name, its upstream source and a
matching SHA-256, every declared file exists, and every such table's licence
is on the bundle allowlist. LICENSE, NOTICE and MODEL_CARD.md are documents: they are not
hashed here, and the licence audit reads them. Anything this script does not
understand is a failure: the manifest is parsed as TOML, unknown keys are
rejected, and symlinks and nested directories are refused.

The directories `cache` and `optional` directly under the models directory
hold local downloads and are skipped with a printed line. They are not
checked here because they are never released: `.gitignore` ignores both, the
`model-licenses` CI job fails when git tracks any file under them, and
`release.yml` deletes both from the package before archiving it.
"""

import hashlib
import os
import re
import sys

ALLOWED = {
    "Apache-2.0", "MIT", "BSD-3-Clause", "BSD-2-Clause", "CC0-1.0",
    "GPL-3.0-or-later", "GPL-3.0-only", "GPL-2.0-or-later",
    "LGPL-3.0-or-later", "LGPL-2.1-or-later",
}
DOCS = {"LICENSE", "NOTICE", "MODEL_CARD.md"}
# Kept in step with the two `/models/...` lines of `.gitignore`.
IGNORED = {"cache", "optional"}
# `source` is required: licensing.md says a model's file comes from the
# upstream source written in MANIFEST.toml, or was converted by Garim from
# that source with the conversion recorded in its MODEL_CARD.md; for a
# converted file `sha256` is the converted file's, not the source's.
REQUIRED = ("name", "license", "source", "file", "sha256")
OPTIONAL = ("purpose",)
PLAIN = re.compile(r"[A-Za-z0-9_+-][A-Za-z0-9._+-]*")
SHA256 = re.compile(r"[0-9a-fA-F]{64}")


def read_manifest(path, problems):
    """Return {model name: {file name: sha256}}, recording every defect."""
    try:
        import tomllib
    except ImportError:
        problems.append("Python 3.11 or newer is needed to read the manifest")
        return {}
    try:
        with open(path, "rb") as handle:
            data = tomllib.load(handle)
    except OSError as error:
        problems.append(f"{path}: cannot read: {error}")
        return {}
    except tomllib.TOMLDecodeError as error:
        problems.append(f"{path}: not valid TOML: {error}")
        return {}
    for key in data:
        if key != "model":
            problems.append(f"MANIFEST.toml: unknown top-level key '{key}'")
    entries = data.get("model", [])
    if not isinstance(entries, list):
        problems.append("MANIFEST.toml: 'model' must be an array of tables")
        return {}
    declared = {}
    for number, entry in enumerate(entries, start=1):
        where = f"MANIFEST.toml: model entry {number}"
        if not isinstance(entry, dict):
            problems.append(f"{where}: not a table")
            continue
        unknown = [k for k in entry if k not in REQUIRED + OPTIONAL]
        bad = [k for k in REQUIRED + OPTIONAL if k in entry and not isinstance(entry[k], str)]
        missing = [k for k in REQUIRED if k not in entry]
        if unknown or bad or missing:
            problems.append(f"{where}: unknown {unknown}, not a string {bad}, missing {missing}")
            continue
        name, file = entry["name"], entry["file"]
        if not PLAIN.fullmatch(name) or not PLAIN.fullmatch(file) or file in DOCS:
            problems.append(f"{where}: name and file must be plain file names")
            continue
        if entry["license"] not in ALLOWED:
            problems.append(f"{where}: license '{entry['license']}' is not on the bundle allowlist")
        if not SHA256.fullmatch(entry["sha256"]):
            problems.append(f"{where}: sha256 is not 64 hex digits")
        files = declared.setdefault(name, {})
        if file in files:
            problems.append(f"{where}: '{file}' is declared twice for {name}")
        files[file] = entry["sha256"].lower()
    return declared


def sha256_of(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def check_model(directory, name, files, problems):
    present = set()
    for item in os.scandir(directory):
        if item.is_symlink() or not item.is_file(follow_symlinks=False):
            problems.append(f"{name}: '{item.name}' is not a regular file")
        else:
            present.add(item.name)
    for doc in ("LICENSE", "MODEL_CARD.md"):
        if doc not in present:
            problems.append(f"{name} has no {doc}")
    for file in sorted(present - DOCS):
        if file not in files:
            problems.append(f"{name}: '{file}' is not declared in MANIFEST.toml")
        elif sha256_of(os.path.join(directory, file)) != files[file]:
            problems.append(f"{name}: sha256 mismatch for '{file}'")
    for file in sorted(set(files) - present):
        problems.append(f"{name} declares '{file}', which is not in the directory")


def main(argv):
    root = argv[1] if len(argv) > 1 else "models"
    if root == "":
        print("FAIL: empty models path")
        return 1
    if not os.path.lexists(root):
        print(f"no {root} directory (nothing bundled yet)")
        return 0
    if os.path.islink(root) or not os.path.isdir(root):
        print(f"FAIL: {root} is not a directory")
        return 1
    manifest = os.path.join(root, "MANIFEST.toml")
    if not os.path.isfile(manifest) or os.path.islink(manifest):
        print(f"FAIL: {manifest} missing")
        return 1
    problems = []
    declared = read_manifest(manifest, problems)
    models = []
    for item in sorted(os.scandir(root), key=lambda entry: entry.name):
        if item.name == "MANIFEST.toml":
            continue
        if item.is_symlink() or not item.is_dir(follow_symlinks=False):
            problems.append(f"'{item.name}' under {root} is not a model directory")
            continue
        if item.name in IGNORED:
            print(f"skipped: {item.name} (local downloads; CI refuses tracked files here, the release deletes it)")
            continue
        models.append(item.name)
        if item.name not in declared:
            problems.append(f"{item.name} not in MANIFEST.toml")
        check_model(item.path, item.name, declared.get(item.name, {}), problems)
    for name in sorted(set(declared) - set(models)):
        problems.append(f"MANIFEST.toml declares {name}, which has no directory")
    for problem in problems:
        print(f"FAIL: {problem}")
    if not problems:
        for name in models:
            print(f"ok: {name}")
        if not models:
            print(f"no model directories under {root} (nothing bundled yet)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
