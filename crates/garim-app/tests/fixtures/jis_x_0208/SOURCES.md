# Test inputs of `theme::fonts`'s Japanese coverage test: sources

Two character tables, no picture of anything. The test asserts that each
bundled face has a glyph for every character in them, and that the SHA-256
of each table's data lines (each character followed by LF, UTF-8, the `#`
lines left out) is the one stated for it at the end of this file.

| File | What it is |
| --- | --- |
| `jis-x-0208-kanji.txt` | The 6,355 kanji of JIS X 0208 (1990), rows 16-84 in ku-ten order: 2,965 of level 1, then 3,390 of level 2 |
| `jis-x-0208-kana.txt` | The 169 kana of JIS X 0208, row 4 (83 hiragana) then row 5 (86 katakana) |
| `LICENSE-UNICODE` | The Unicode License v3, byte for byte from https://www.unicode.org/license.txt (1,995 bytes, SHA-256 `e7a93b009565cfce55919a381437ac4db883e9da2126fa28b91d12732bc53d96`) |

Each table starts with `#` lines that say what it is and where it comes
from; the test's reader skips them. Below them, one character per line,
UTF-8, LF.

## Where the data comes from

- The kanji: the list is Unihan 18.0's, field `kJis0` (value `KKTT`, ku
  and ten), the entries of rows 16 to 84. The script wrote the file from
  CPython 3.15.0's `euc_jp` list (below) after comparing the two as ku-ten
  to character with no difference, so the bytes are the same either way.
  Source:
  https://www.unicode.org/Public/UCD/latest/ucd/Unihan.zip (8,340,649
  bytes, SHA-256 `4c93ea9c1f636451729a840978f1667a53886af37ba854fdcce109721c63d43e`;
  `Unihan_OtherMappings.txt`: "Date: 2026-07-31 00:00:00 GMT [KL]",
  "Unicode Version 18.0.0", "© 2026 Unicode®, Inc."). Unicode's data
  files are under the Unicode License v3 (https://www.unicode.org/terms_of_use.html),
  whose text is `LICENSE-UNICODE`.
- CPython 3.15.0's `euc_jp` list (the two bytes 0xA0 + ku, 0xA0 + ten
  for rows 16-84, keeping each code that decodes to one character) is the
  one the file was written from, as said above, so it is not a further
  check. The one further cross-check, equal to the Unihan list compared
  as ku-ten to character with no difference: WHATWG's index,
  https://encoding.spec.whatwg.org/index-jis0208.txt (275,768 bytes,
  SHA-256 `341dcde7e8b984e9c7bbf5ed75c8da7c6087d47083a1a2b3ed558bfd5bef9468`;
  its header: "Date: 2024-09-18"), restricted to rows 16-84 through
  pointer = (ku − 1) × 94 + (ten − 1).
- The kana: CPython 3.15.0's `euc_jp` codec, rows 4 and 5, decoded the
  same way (`kJis0` lists Han characters only).

## How they were made

`LC_ALL=C python -I jis.py <dir>`, Python 3.15.0, with `<dir>` holding
`dl/unihan/Unihan_OtherMappings.txt` from the zip above and
`dl/whatwg/index-jis0208.txt`, WHATWG's index above. The part of the
script that writes the tables is below. It leaves out the rest of the
script: reading `kJis0` from `Unihan_OtherMappings.txt`, asserting that no
ku-ten repeats in it, comparing that list with `py` as ku-ten to
character, and comparing it with WHATWG's index restricted to rows 16-84,
both of which found no difference.

```python
def euc(ku_range):
    out = {}
    for ku in ku_range:
        for ten in range(1, 95):
            try:
                s = bytes([0xA0 + ku, 0xA0 + ten]).decode("euc_jp")
            except UnicodeDecodeError:
                continue
            if len(s) == 1:
                out[(ku, ten)] = s
    return out

py = euc(range(16, 85))     # equal to Unihan kJis0's rows 16-84
kana = euc(range(4, 6))
kanji = [c for _, c in sorted(py.items())]
kana_l = [c for _, c in sorted(kana.items())]
(root / "jis-x-0208-kanji.txt").write_text("".join(c + "\n" for c in kanji), "utf-8")
(root / "jis-x-0208-kana.txt").write_text("".join(c + "\n" for c in kana_l), "utf-8")
```

The script's output before the `#` lines were added: `jis-x-0208-kanji.txt`
6,355 lines, SHA-256 `468cb120cbd5be73b64d896b247e61de0c4b3bb1753856f89da7768797239509`;
`jis-x-0208-kana.txt` 169 lines, SHA-256 `a350a29478c1aff3b5b7ac50ceebd013728e0016d6d908cf006330242acf36ca`.
