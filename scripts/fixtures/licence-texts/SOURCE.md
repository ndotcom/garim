# Standard licence texts for `test_check_licence_page.py`

Each `<id>.txt` here is the standard text of one licence that
`scripts/check_licence_page.py` checks, byte for byte as the `spdx` crate
0.13.6 (the version cargo-about 0.9.3's lock pins) returns it from
`LicenseId::text()`. They are test fixtures and ship in no package.
The texts come from the `spdx` crate 0.13.6 (MIT OR Apache-2.0); each file
is that licence's own document, unchanged.

How they were made (2026-12-26), with no editor and no newline translation:
for each id, the file `spdx-0.13.6/src/text/licenses/<id>` from the cargo
registry (`~/.cargo/registry/src/index.crates.io-*/`) was read as bytes,
checked to start with `r#"` and end with `"#`, and those three leading and
two trailing bytes were removed:

```python
raw = (src / licence_id).read_bytes()
assert raw.startswith(b'r#"') and raw.endswith(b'"#')
(out / f"{licence_id}.txt").write_bytes(raw[3:-2])
```

`.gitattributes` marks these files `-text` and `.editorconfig` leaves their
trailing whitespace and final newline alone, so every checkout keeps the
bytes (BSD-2-Clause, BSD-3-Clause and ISC end lines in a blank).

| id | SHA-256 of the registry file | SHA-256 of the fixture |
| --- | --- | --- |
| MIT | f67a5d7b294e9b0d112b57fc28b8d1f38adbcfae2d1441269757d1b1f0f247c5 | b05785f9f18e6716bab63424b11454513b9943a222595b70411009202fc592b5 |
| MIT-0 | 56d7d176802c38ad40c28136d58c4daf3e5ecb20923d46339d5848cd31aded60 | 59746d6285ffa44bfc7ecada352aa5d6a20dc8eab418a60ce091cc739012c135 |
| 0BSD | 985e0e1b7a7405d9d9b7b8cdebc411da77101d3558a1e7206046a24597267584 | e3f18c71e10d673590eb9856c1d79dd3b4b0d65404efb5e8584dbede7edd608b |
| BSD-2-Clause | dbc6a1aba90cb260b609a5be3eb196ad21963f3cdb655553a9ea08f151bc79fc | f32fb3b417a194167cfad068223fc975ba96c5960513a10f66a3c28720aec1df |
| BSD-3-Clause | 39ff83b75cefebe06b9fa6f70f5050e777e7010556139140e2a9690667a6aa6e | 5a93d5831e1297ab10fe643e1a631e83be392896da14ee2951285a79012df69d |
| ISC | 0fea35c746632d7546d1e65c00fda2791bbe518794b55c506826936ccebc2c60 | 521c6f0ed8e64736684f89843d16a4df6b4b7449acbcfc6ca6630a3037ca8c53 |
| Zlib | ea77ad21bba411f57c40b993cfebca36f37fb81504e0c3020f87050b3d961cf1 | bfb1112d49db5b1daecdfef24bd7e2f3ea0bafb33aa67aa0ab51e2bf8407c03d |
| OFL-1.1 | c21acc514a32d9a4d383b695a2d7ef0a41b637817052eaf8968d7cf5d6e53a1d | 8eea8287e5876b539670cadb82e99f9a7afddec6f6730811be1daf25d2e9bcfd |
