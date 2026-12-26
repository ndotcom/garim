# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests for check_licence_page.py.

Run with `python3 -B scripts/test_check_licence_page.py`. Pages are built
here in the shape Garim's `about.hbs` gives cargo-about's output; the
standard licence texts are the fixtures under `fixtures/licence-texts`,
spdx 0.13.6's texts byte for byte (`fixtures/licence-texts/SOURCE.md`).
"""

import hashlib
import os
import subprocess
import sys
import tempfile
import unittest

import check_licence_page as check

TEXTS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "fixtures", "licence-texts")


def standard_text(licence_id):
    """The fixture's text, read as bytes and decoded without newline translation."""
    with open(os.path.join(TEXTS, f"{licence_id}.txt"), "rb") as handle:
        return handle.read().decode("utf-8")


def escape(text):
    """HTML-escape as the template engine (handlebars 6) does."""
    table = {
        "<": "&lt;",
        ">": "&gt;",
        '"': "&quot;",
        "&": "&amp;",
        "'": "&#x27;",
        "`": "&#x60;",
        "=": "&#x3D;",
    }
    return "".join(table.get(c, c) for c in text)


def crate_line(name, version, authors):
    if authors is None:
        return f'<li><a href=" https://crates.io/crates/{name} ">{name} {version}</a></li>'
    shown = ", ".join(escape(a) for a in authors) or "none given"
    return (
        f'<li><a href=" https://github.com/example/{name} ">{name} {version}</a> '
        f"<span class=\"authors\">authors (from the crate's manifest): {shown}</span></li>"
    )


def entry(licence_id, text, crates, shown_text=None):
    lines = "\n".join(
        "                    " + crate_line(name, version, authors)
        for name, version, authors in crates
    )
    return (
        '            <li class="license">\n'
        f'                <h3 id="{licence_id}">{licence_id} licence</h3>\n'
        "                <h4>Used by:</h4>\n"
        '                <ul class="license-used-by">\n'
        f"{lines}\n"
        "                </ul>\n"
        f'                <pre class="license-text">{escape(text) if shown_text is None else shown_text}</pre>\n'
        "            </li>\n"
    )


def page(entries, notes=None, crlf=False):
    """The page; with `crlf` the template's lines end in CRLF (a Windows
    checkout of about.hbs) while the licence texts keep their own bytes."""
    notes = check.NOTE_SENTENCES if notes is None else notes
    paragraphs = "".join(f'            <p class="note">{n}</p>\n' for n in notes)
    tokens = [f"@@text{i}@@" for i in range(len(entries))] if crlf else [None] * len(entries)
    body = "".join(entry(*e, shown_text=t) for e, t in zip(entries, tokens))
    text = (
        "<html>\n<body>\n    <main class=\"container\">\n"
        '        <div class="intro">\n'
        "            <h1>Third Party Licenses</h1>\n"
        "            <p>This page lists the licenses of the projects used in Garim.</p>\n"
        f"{paragraphs}"
        "        </div>\n"
        '        <ul class="licenses-overview">\n'
        '            <li><a href="#MIT">MIT License</a> (3)</li>\n'
        "        </ul>\n"
        '        <ul class="licenses-list">\n'
        f"{body}"
        "        </ul>\n    </main>\n</body>\n</html>\n"
    )
    if crlf:
        text = text.replace("\n", "\r\n")
        for (_, licence_text, _), token in zip(entries, tokens):
            text = text.replace(token, escape(licence_text))
    return text


AUTHORS = ["A. Author <a@example.org>"]
SHELDON = "MIT License\n\nCopyright (c) Steven Sheldon\n\nPermission is hereby granted...\n"
DENIS = "Copyright (c) 2019-2026 Frank Denis\n\nPermission is hereby granted...\n"
APARICIO = "    Copyright (c) 2018 Jorge Aparicio\n\nPermission is hereby granted...\n"
OWN_MIT = "Copyright (c) 2020 Someone\n\nPermission is hereby granted...\n"
OBJC_FAMILY = [
    ("block2", "0.5.1"),
    ("objc-sys", "0.3.5"),
    ("objc2", "0.5.3"),
    ("objc2-app-kit", "0.2.2"),
    ("objc2-foundation", "0.2.2"),
]


def good_entries():
    """Entries of a page that passes: the clarified versions with their
    holders, the eight without a notice under the standard MIT text, dpi
    under one Apache-2.0 and one MIT entry, and a standard Apache-2.0 entry."""
    no_notice = [(n, v, AUTHORS) for n, v in check.NO_NOTICE]
    return [
        ("Apache-2.0", "Apache License\nVersion 2.0\n", [("dpi", "0.1.2", []), ("ab", "1.0.0", AUTHORS)]),
        ("MIT", SHELDON, [(n, v, AUTHORS) for n, v in OBJC_FAMILY]),
        ("MIT", DENIS, [("minisign-verify", "0.3.2", ["Frank Denis <x@example.org>"])]),
        ("MIT", APARICIO, [("dpi", "0.1.2", [])]),
        ("MIT", standard_text("MIT"), no_notice),
        ("MIT", OWN_MIT, [("own", "2.0.0", AUTHORS)]),
    ]


def replaced(entries, at, new):
    out = list(entries)
    out[at] = new
    return out


class CheckLicencePageTest(unittest.TestCase):
    def assert_fails(self, text, expected):
        problems = check.check_page(text)
        self.assertTrue(
            any(expected in p for p in problems),
            f"expected {expected!r} in {problems!r}",
        )

    def test_good_page_passes(self):
        self.assertEqual(check.check_page(page(good_entries())), [])

    def test_good_page_passes_with_crlf(self):
        text = page(good_entries(), crlf=True)
        self.assertIn("\r\n", text)
        self.assertEqual(check.check_page(text), [])

    def test_a_clarified_crate_under_the_standard_text_fails(self):
        entries = good_entries()
        entries[2] = ("MIT", standard_text("MIT"), [("minisign-verify", "0.3.2", AUTHORS)])
        text = page(entries)
        self.assert_fails(text, "minisign-verify 0.3.2 is under MIT without 'Frank Denis' in its text")
        self.assert_fails(text, "minisign-verify 0.3.2 is under the standard MIT text")

    def test_a_holder_only_in_the_authors_line_fails(self):
        entries = good_entries()
        entries[2] = ("MIT", OWN_MIT, [("minisign-verify", "0.3.2", ["Frank Denis <x@example.org>"])])
        self.assert_fails(page(entries), "minisign-verify 0.3.2 is under MIT without 'Frank Denis'")

    def test_a_holder_under_another_id_does_not_count(self):
        entries = good_entries()
        entries[2] = ("Apache-2.0", "Apache\n" + DENIS, [("minisign-verify", "0.3.2", AUTHORS)])
        self.assert_fails(page(entries), "minisign-verify 0.3.2 is under Apache-2.0 without 'Frank Denis'")

    def test_a_clarified_version_missing_from_the_page_fails(self):
        entries = good_entries()
        entries[2] = ("MIT", DENIS, [("minisign-verify", "0.3.3", AUTHORS)])
        self.assert_fails(page(entries), "minisign-verify 0.3.2 is not on the page (lock bump? update the table)")

    def test_two_versions_of_one_name_are_told_apart(self):
        entries = good_entries()
        self.assertIn(("objc2", "0.6.5"), check.NO_NOTICE)
        self.assertEqual(check.check_page(page(entries)), [])
        # objc2 0.5.3 under the standard text, and 0.6.5 with the notice: both wrong.
        family = [(n, v, AUTHORS) for n, v in OBJC_FAMILY if n != "objc2"]
        no_notice = [(n, v, AUTHORS) for n, v in check.NO_NOTICE if n != "objc2"]
        entries[1] = ("MIT", SHELDON, family + [("objc2", "0.6.5", AUTHORS)])
        entries[4] = ("MIT", standard_text("MIT"), no_notice + [("objc2", "0.5.3", AUTHORS)])
        text = page(entries)
        self.assert_fails(text, "objc2 0.5.3 is under MIT without 'Steven Sheldon'")
        self.assert_fails(text, "objc2 0.5.3 is under the standard MIT text")
        self.assert_fails(text, "objc2 0.6.5 is listed in NO_NOTICE but is not under")

    def test_dpi_under_two_mit_entries_fails(self):
        entries = good_entries()
        entries.append(("MIT", OWN_MIT + "x", [("dpi", "0.1.2", [])]))
        self.assert_fails(page(entries), "dpi 0.1.2 is under 2 MIT entries, not one")

    def test_dpi_under_two_apache_entries_fails(self):
        entries = good_entries()
        entries.append(("Apache-2.0", "Apache License\nother\n", [("dpi", "0.1.2", [])]))
        self.assert_fails(page(entries), "dpi 0.1.2 is under 2 Apache-2.0 entries, not one")

    def test_dpi_without_its_apache_entry_fails(self):
        entries = replaced(good_entries(), 0, ("Apache-2.0", "Apache License\n", [("ab", "1.0.0", AUTHORS)]))
        self.assert_fails(page(entries), "dpi 0.1.2 is under 0 Apache-2.0 entries, not one")

    def test_an_unlisted_crate_under_standard_mit_fails(self):
        entries = good_entries()
        name, version, text = "newcomer", "0.1.0", standard_text("MIT")
        entries[4] = ("MIT", text, entries[4][2] + [(name, version, AUTHORS)])
        self.assert_fails(page(entries), "newcomer 0.1.0 is under the standard MIT text")

    def test_a_no_notice_crate_that_now_has_a_notice_fails(self):
        entries = good_entries()
        entries[4] = ("MIT", standard_text("MIT"), [(n, v, AUTHORS) for n, v in check.NO_NOTICE if n != "dispatch"])
        entries[5] = ("MIT", OWN_MIT, [("own", "2.0.0", AUTHORS), ("dispatch", "0.2.0", AUTHORS)])
        self.assert_fails(page(entries), "dispatch 0.2.0 is listed in NO_NOTICE but is not under")

    def test_every_checked_id_fails_on_its_standard_text(self):
        for licence_id in check.CHECKED_IDS:
            with self.subTest(licence_id=licence_id):
                with open(os.path.join(TEXTS, f"{licence_id}.txt"), "rb") as handle:
                    raw = handle.read()
                self.assertEqual(hashlib.sha256(raw).hexdigest(), check.STANDARD_TEXT_SHA256[licence_id])
                entries = good_entries() + [(licence_id, standard_text(licence_id), [("victim", "1.2.3", AUTHORS)])]
                self.assert_fails(page(entries), f"victim 1.2.3 is under the standard {licence_id} text")
                # The same crate under its own notice passes.
                own = "Copyright (c) 2021 Victim\n\n" + standard_text(licence_id)
                entries[-1] = (licence_id, own, [("victim", "1.2.3", AUTHORS)])
                self.assertEqual(check.check_page(page(entries)), [])

    def test_standard_apache_mpl_and_unicode_entries_pass(self):
        entries = good_entries() + [
            ("MPL-2.0", "Mozilla Public License Version 2.0\n", [("m", "1.0.0", AUTHORS)]),
            ("Unicode-3.0", "UNICODE LICENSE V3\n", [("u", "1.0.0", AUTHORS)]),
        ]
        self.assertEqual(check.check_page(page(entries)), [])

    def test_a_licence_id_in_neither_table_fails(self):
        entries = good_entries() + [("WTFPL", "anything\n", [("w", "1.0.0", AUTHORS)])]
        self.assert_fails(page(entries), "licence id WTFPL is in neither table")

    def test_a_missing_note_sentence_fails(self):
        for missing in check.NOTE_SENTENCES:
            with self.subTest(missing=missing[:20]):
                notes = [n for n in check.NOTE_SENTENCES if n != missing]
                self.assert_fails(page(good_entries(), notes), f"the note is missing: {missing[:40]}")

    def test_note_sentences_survive_rewrapped_whitespace(self):
        notes = [n.replace(" ", "\n                ", 3) for n in check.NOTE_SENTENCES]
        text = page(good_entries(), notes, crlf=True)
        self.assertEqual(check.check_page(text), [])

    def test_a_crate_line_without_authors_fails(self):
        entries = good_entries()
        entries[5] = ("MIT", OWN_MIT, [("own", "2.0.0", None)])
        self.assert_fails(page(entries), "a crate line without its authors:")
        entries[5] = ("MIT", OWN_MIT, [("own", "2.0.0", ["  "])])
        self.assert_fails(page(entries), "a crate line without its authors:")
        broken = page(good_entries()).replace('<li><a href=" https://github.com/example/own ">', "<li><b>", 1)
        self.assert_fails(broken, "a list item that is no crate line: <li><b>")

    def test_a_crate_line_without_authors_still_counts_for_the_other_checks(self):
        # A page made from a template without the authors span (main's before
        # #517) must still be told apart by (i) and (ii), not only by (iv).
        entries = [(i, t, [(n, v, None) for n, v, _ in c]) for i, t, c in good_entries()]
        problems = check.check_page(page(entries))
        self.assertTrue(any("a crate line without its authors:" in p for p in problems), problems)
        self.assertFalse(any("is not on the page" in p or "is listed in NO_NOTICE" in p for p in problems), problems)
        entries[2] = ("MIT", standard_text("MIT"), [("minisign-verify", "0.3.2", None)])
        self.assert_fails(page(entries), "minisign-verify 0.3.2 is under the standard MIT text")

    def test_a_page_with_no_entries_fails(self):
        self.assert_fails(page([]), "the page lists no licence")

    def test_the_pre_text_is_unescaped_before_hashing(self):
        text = standard_text("MIT")
        self.assertIn("<year>", text)
        tricky = text + 'a "quoted" & <tagged> line\n'
        written = entry("MIT", text, [("victim", "1.2.3", AUTHORS)])
        self.assertIn("&lt;year&gt;", written)
        self.assert_fails(page(good_entries() + [("MIT", text, [("victim", "1.2.3", AUTHORS)])]),
                          "victim 1.2.3 is under the standard MIT text")
        # The escaped text differs from the standard one only by escaping:
        # unescaped it must hash as the standard text; a real change must not.
        self.assertEqual(check.unescaped_sha256(escape(text)), check.STANDARD_TEXT_SHA256["MIT"])
        self.assertNotEqual(check.unescaped_sha256(escape(tricky)), check.STANDARD_TEXT_SHA256["MIT"])

    def test_the_hash_table_has_exactly_the_checked_ids(self):
        self.assertEqual(sorted(check.STANDARD_TEXT_SHA256), sorted(check.CHECKED_IDS))
        self.assertEqual(set(check.CHECKED_IDS) & set(check.UNCHECKED_IDS), set())

    def test_the_command_line_says_ok_or_lists_problems(self):
        with tempfile.TemporaryDirectory() as directory:
            good = os.path.join(directory, "good.html")
            bad = os.path.join(directory, "bad.html")
            with open(good, "w", encoding="utf-8", newline="") as handle:
                handle.write(page(good_entries()))
            with open(bad, "w", encoding="utf-8", newline="") as handle:
                handle.write(page([]))
            script = os.path.join(os.path.dirname(os.path.abspath(__file__)), "check_licence_page.py")
            run = lambda *a: subprocess.run([sys.executable, "-B", script, *a], capture_output=True, text=True)
            ok = run(good)
            self.assertEqual((ok.returncode, ok.stderr), (0, ""))
            self.assertRegex(ok.stdout, r"^licence page: ok \(6 entries, \d+ crate lines\)\n$")
            failed = run(bad)
            self.assertEqual(failed.returncode, 1)
            self.assertIn("the page lists no licence", failed.stderr)
            self.assertEqual(run().returncode, 2)
            self.assertEqual(run(os.path.join(directory, "missing.html")).returncode, 2)


if __name__ == "__main__":
    unittest.main()
