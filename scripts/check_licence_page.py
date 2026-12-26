# SPDX-License-Identifier: GPL-3.0-or-later
"""Check a generated THIRD_PARTY_LICENSES.html offline (#517).

cargo-about shows a licence's standard text for a crate whose package holds
no text of that licence, and says so only at debug level. For the licences
whose text has a line for the project's own notice (MIT and the like) that
loses the crate's copyright line. This script reads a page made from
Garim's `about.hbs` and fails unless:

  (0) every licence id on the page is in CHECKED_IDS or UNCHECKED_IDS;
  (i) every version in CLARIFIED (about.toml clarifies it to a file in its
      package) is on the page, under an entry of its licence whose text
      holds its copyright holder (dpi also under exactly one Apache-2.0
      entry and one MIT entry);
  (ii) under the standard text of a CHECKED_IDS licence no crate version is
       listed except those in NO_NOTICE and SHELDON_NOTICE_IN_REPO, and each of
       those is listed so;
  (iii) both NOTE_SENTENCES are on the page (whitespace runs read as one);
        the second names exactly the versions in SHELDON_NOTICE_IN_REPO;
  (iv) every crate line carries its authors.

    python3 -B scripts/check_licence_page.py THIRD_PARTY_LICENSES.html

Exit 0 with one line on standard output; 1 with each problem on its own
line on standard error; 2 on a usage error or a file that cannot be read.
The page is cargo-about's output of Garim's own template, so this is a
small reader of that template's shape, not an HTML parser.

Python 3.9 or newer, standard library only, one file (run with `-B`: the
disk image job's release.sh refuses a `__pycache__` in its checkout).
"""

import hashlib
import html
import re
import sys

# The cargo-about version the hashes below hold for: its own lock pins
# spdx 0.13.6. A convention test in garim-core's repo_conventions.rs
# keeps every workflow's `tool: cargo-about@…` equal to it.
CARGO_ABOUT_VERSION = "0.9.3"

# SHA-256 of each checked id's standard text as spdx 0.13.6's
# `LicenseId::text()` returns it: find the id in `spdx/src/text.rs`'s
# `LICENSE_TEXTS` table (an entry can span lines, and an id can map to
# another id's file), open the file its `include!` names under
# `src/text/licenses/`, and hash the raw string literal's content: the
# bytes between the leading `r#"` and the trailing `"#`, nothing
# translated. The test fixtures under `fixtures/licence-texts/` are those
# bytes (their SOURCE.md has the recipe and the hashes).
STANDARD_TEXT_SHA256 = {
    "MIT": "b05785f9f18e6716bab63424b11454513b9943a222595b70411009202fc592b5",
    "MIT-0": "59746d6285ffa44bfc7ecada352aa5d6a20dc8eab418a60ce091cc739012c135",
    "0BSD": "e3f18c71e10d673590eb9856c1d79dd3b4b0d65404efb5e8584dbede7edd608b",
    "BSD-2-Clause": "f32fb3b417a194167cfad068223fc975ba96c5960513a10f66a3c28720aec1df",
    "BSD-3-Clause": "5a93d5831e1297ab10fe643e1a631e83be392896da14ee2951285a79012df69d",
    "ISC": "521c6f0ed8e64736684f89843d16a4df6b4b7449acbcfc6ca6630a3037ca8c53",
    "Zlib": "bfb1112d49db5b1daecdfef24bd7e2f3ea0bafb33aa67aa0ab51e2bf8407c03d",
    "OFL-1.1": "8eea8287e5876b539670cadb82e99f9a7afddec6f6730811be1daf25d2e9bcfd",
}

# The licences of about.toml's `accepted` whose standard text has a line for
# the project's own copyright notice (SPDX's templates carry a
# `<copyrightText>` for them; #517's plan has the precedents). Together with
# UNCHECKED_IDS they are exactly `accepted`'s ids (the `WITH` entry aside);
# a convention test in garim-core's repo_conventions.rs reads both
# constants by lines, so each id stays on a line of its own.
CHECKED_IDS = (
    "MIT",
    "MIT-0",
    "0BSD",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Zlib",
    "OFL-1.1",
)

# Every other accepted licence, with why its standard text carries all there
# is to carry. One id per line (see CHECKED_IDS).
UNCHECKED_IDS = {
    "Apache-2.0": "no per-crate line in the licence's body; NOTICE files are watched by scripts/check_notice_files.py",
    "MPL-2.0": "no holder line belongs to the text",
    "BSL-1.0": "no holder line belongs to the text",
    "CC0-1.0": "no holder line belongs to the text",
    "Unlicense": "no holder line belongs to the text",
    "Unicode-3.0": "the holder is a fixed part of the text",
    "Unicode-DFS-2016": "the holder is a fixed part of the text",
    "LGPL-2.1-or-later": "the text is the licence",
    "LGPL-3.0-or-later": "the text is the licence",
    "GPL-2.0-or-later": "the text is the licence",
    "GPL-3.0-only": "the text is the licence",
    "GPL-3.0-or-later": "the text is the licence",
}

# The crate versions about.toml clarifies to a file in their package with
# their notice: (name, version, licence id, a holder the entry's text must hold).
CLARIFIED = (
    ("minisign-verify", "0.3.2", "MIT", "Frank Denis"),
    ("dpi", "0.1.2", "MIT", "Jorge Aparicio"),
)

# dpi is `Apache-2.0 AND MIT`: its two packaged files, one per licence.
DPI_APACHE = ("dpi", "0.1.2")

# The crate versions allowed under a checked licence's standard text, each
# with why. A listed version that is not so listed on the page fails too.
NO_NOTICE = {
    ("block2", "0.6.2"): "no notice file at its released commit (madsmtm/objc2; see the page's note)",
    ("objc2", "0.6.5"): "no notice file at its released commit (madsmtm/objc2; see the page's note)",
    ("objc2-encode", "4.1.0"): "no notice file at its released commit (madsmtm/objc2; see the page's note)",
    ("objc2-foundation", "0.3.2"): "no notice file at its released commit (madsmtm/objc2; see the page's note)",
    ("dispatch", "0.2.0"): "no notice file in its package or at its released commit; no holder stated anywhere",
    ("plotters", "0.3.7"): "not shipped: a dev-dependency's chain",
    ("plotters-backend", "0.3.7"): "not shipped: a dev-dependency's chain",
    ("plotters-svg", "0.3.7"): "not shipped: a dev-dependency's chain",
}

# The madsmtm/objc2 crate versions whose notice, "Copyright (c) Steven
# Sheldon", is in their repository, not in their package, allowed under the
# standard MIT text like NO_NOTICE. about.hbs's second note quotes that
# notice and must name exactly these, in this order (NOTE_SENTENCES is built
# from this dict). Only crates of that repository belong here: the note
# gives each the same notice.
SHELDON_IN_REPO = (
    "the notice is in the repository (madsmtm/objc2) at the package's commit, not in the "
    "package; quoted in the page's note"
)
SHELDON_NOTICE_IN_REPO = {
    ("objc2", "0.5.3"): SHELDON_IN_REPO,
    ("block2", "0.5.1"): SHELDON_IN_REPO,
    ("objc-sys", "0.3.5"): SHELDON_IN_REPO,
    ("objc2-app-kit", "0.2.2"): SHELDON_IN_REPO,
    ("objc2-foundation", "0.2.2"): SHELDON_IN_REPO,
}

OBJC2_NOTE_HEAD = (
    "The crates objc2, block2, objc-sys, objc2-app-kit, objc2-encode and objc2-foundation "
    "come from https://github.com/madsmtm/objc2. Their packages carry no licence file. "
    "Until 2025-01-22 that repository's LICENSE.txt was the MIT licence with the notice "
    '"Copyright (c) Steven Sheldon": that is the notice of the older releases listed here ('
)
OBJC2_NOTE_TAIL = (
    "), and it is reproduced here also for the code the later releases inherited. The "
    "licence of the later releases is stated in LICENSE.md of that repository."
)

# The two paragraphs about.hbs adds below the page's introduction.
NOTE_SENTENCES = (
    "Where no text of the licence shown for a crate was found in that crate's package, "
    "that licence's standard text is shown; every crate is listed with its authors as "
    "its own manifest gives them.",
    OBJC2_NOTE_HEAD
    + ", ".join(f"{name} {version}" for name, version in SHELDON_NOTICE_IN_REPO)
    + OBJC2_NOTE_TAIL,
)

ENTRY_START = '<li class="license">'
ID = re.compile(r'<h3 id="([^"]*)">')
PRE = re.compile(r'<pre class="license-text">(.*?)</pre>', re.S)
USED_BY = re.compile(r'<ul class="license-used-by">(.*?)</ul>', re.S)
ITEM = re.compile(r"<li>.*?</li>", re.S)
# Crate names and semver versions hold no character the engine escapes, so
# they are read as written. The crate counts for (i) and (ii) by its link
# alone, so that a page without the authors span fails those checks too.
CRATE_LINK = re.compile(r'<li><a href="[^"]*">([^ <]+) ([^ <]+)</a>')
AUTHORS = re.compile(r" <span class=\"authors\">authors \(from the crate's manifest\): (.*?)</span></li>", re.S)


def unescaped_sha256(pre):
    """The SHA-256 of a `<pre>` element's content, HTML-unescaped."""
    return hashlib.sha256(html.unescape(pre).encode("utf-8")).hexdigest()


def read_entries(page):
    """The page's entries as (id, text, [(name, version)], problems)."""
    body = page.split("</main>")[0]
    entries = []
    for chunk in body.split(ENTRY_START)[1:]:
        problems = []
        found = ID.search(chunk)
        licence_id = found.group(1) if found else "(none)"
        pres = PRE.findall(chunk)
        if len(pres) != 1:
            problems.append(f"the entry {licence_id} has {len(pres)} licence texts, not one")
        crates = []
        used_by = USED_BY.search(chunk)
        for item in ITEM.findall(used_by.group(1) if used_by else ""):
            link = CRATE_LINK.match(item)
            if link is None:
                problems.append(f"a list item that is no crate line: {item}")
                continue
            crates.append((link.group(1), link.group(2)))
            authors = AUTHORS.fullmatch(item, link.end())
            if authors is None or not authors.group(1).strip():
                problems.append(f"a crate line without its authors: {item}")
        entries.append((licence_id, pres[0] if len(pres) == 1 else "", crates, problems))
    return entries


def clarified_problems(entries):
    problems = []
    for name, version, licence_id, holder in CLARIFIED:
        under = [(i, html.unescape(t)) for i, t, crates, _ in entries if (name, version) in crates]
        if not under:
            problems.append(f"{name} {version} is not on the page (lock bump? update the table)")
            continue
        if not any(i == licence_id and holder in t for i, t in under):
            ids = ", ".join(sorted({i for i, _ in under}))
            problems.append(
                f"{name} {version} is under {ids} without '{holder}' in its text: the "
                "clarification in about.toml no longer matches the file in its package (the "
                "file or its hash changed)"
            )
    for licence_id in ("Apache-2.0", "MIT"):
        count = sum(1 for i, _, crates, _ in entries if i == licence_id and DPI_APACHE in crates)
        if count != 1:
            problems.append(f"dpi 0.1.2 is under {count} {licence_id} entries, not one")
    return problems


def standard_text_problems(entries):
    problems = []
    standard = set()
    allowed = {**NO_NOTICE, **SHELDON_NOTICE_IN_REPO}
    for licence_id, text, crates, _ in entries:
        if licence_id not in CHECKED_IDS:
            continue
        if unescaped_sha256(text) != STANDARD_TEXT_SHA256[licence_id]:
            continue
        for crate in crates:
            standard.add(crate)
            if crate not in allowed:
                problems.append(
                    f"{crate[0]} {crate[1]} is under the standard {licence_id} text, with no "
                    "notice of its own: clarify it in about.toml or add it to NO_NOTICE or "
                    "SHELDON_NOTICE_IN_REPO with the reason"
                )
    lists = (
        ("NO_NOTICE", NO_NOTICE, ""),
        ("SHELDON_NOTICE_IN_REPO", SHELDON_NOTICE_IN_REPO, ", and the page's note"),
    )
    for listed, versions, also in lists:
        for name, version in versions:
            if (name, version) not in standard:
                problems.append(
                    f"{name} {version} is listed in {listed} but is not under a checked "
                    "licence's standard text (it has a notice now, or left the lock): update "
                    f"the list{also}"
                )
    return problems


def check_page(page):
    """Every problem with the page, as one line each; empty when it passes."""
    entries = read_entries(page)
    if not entries:
        return ["the page lists no licence"]
    problems = [p for *_, entry_problems in entries for p in entry_problems]
    for licence_id, *_ in entries:
        if licence_id not in CHECKED_IDS and licence_id not in UNCHECKED_IDS:
            problems.append(f"licence id {licence_id} is in neither table")
    problems += clarified_problems(entries)
    problems += standard_text_problems(entries)
    flat = " ".join(page.split())
    for sentence in NOTE_SENTENCES:
        if " ".join(sentence.split()) not in flat:
            problems.append(f"the note is missing: {sentence}")
    return problems


def main(argv):
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8")
    if len(argv) != 2:
        print("usage: check_licence_page.py PAGE", file=sys.stderr)
        return 2
    try:
        with open(argv[1], newline="", encoding="utf-8") as handle:
            page = handle.read()
    except (OSError, UnicodeDecodeError) as error:
        print(f"cannot read {argv[1]}: {error}", file=sys.stderr)
        return 2
    problems = check_page(page)
    for problem in problems:
        print(problem, file=sys.stderr)
    if problems:
        return 1
    entries = read_entries(page)
    lines = sum(len(crates) for _, _, crates, _ in entries)
    print(f"licence page: ok ({len(entries)} entries, {lines} crate lines)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
