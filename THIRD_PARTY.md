# Third-party code and assets in Garim

Code and assets copied or ported into this repository, with their origin. Crate
dependencies are listed separately in the generated `THIRD_PARTY_LICENSES.html`
(`cargo about generate about.hbs`); model weights in `models/MANIFEST.toml`.

| Path in Garim | Origin (URL @ commit) | License | What was taken |
| --- | --- | --- | --- |
| `design/tokens.json`, `design/components.css` | SEED Design 3.5.0, https://github.com/daangn/seed-design | Apache-2.0 | Token values (colour roles, type, spacing and radius scales) and component metrics; no code, logo or brand asset |
| `assets/fonts/pretendard/*.otf` | Pretendard 1.3.9, https://github.com/orioncactus/pretendard | OFL-1.1 (Reserved Font Name "Pretendard"), text in `assets/fonts/pretendard/OFL.txt` | Regular, Medium and Bold static OTF files, unmodified |
| `assets/backgrounds/photos/*.jpg` | Wikimedia Commons, five files; pages, authors and hashes in `assets/backgrounds/photos/SOURCES.md` | CC0 1.0 | Photographs, cropped to 16:9 and re-encoded |
