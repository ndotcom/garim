# Third-party code and assets in Garim

Code and assets copied or ported into this repository, with their origin. Crate
dependencies are listed separately in the generated `THIRD_PARTY_LICENSES.html`
(`cargo about generate about.hbs`); model weights in `models/MANIFEST.toml`.

| Path in Garim | Origin (URL @ commit) | License | What was taken |
| --- | --- | --- | --- |
| `design/tokens.json`, `design/components.css` | SEED Design 3.5.0, https://github.com/daangn/seed-design | Apache-2.0 | Token values (colour roles, type, spacing and radius scales) and component metrics; no code, logo or brand asset |
| `assets/fonts/pretendard/*.otf` | Pretendard 1.3.9, https://github.com/orioncactus/pretendard | OFL-1.1 (Reserved Font Name "Pretendard"), text in `assets/fonts/pretendard/OFL.txt` | Regular, Medium and Bold static OTF files, unmodified |
| `assets/backgrounds/photos/*.jpg` | Wikimedia Commons, five files; pages, authors and hashes in `assets/backgrounds/photos/SOURCES.md` | CC0 1.0 | Photographs, cropped to 16:9 and re-encoded |
| `assets/covers/emoji/*.svg`, `assets/covers/emoji/*.png` | Noto Emoji, `2D/svg/`, https://github.com/googlefonts/noto-emoji @ 99701e07d3d1fe1bdbcdb14964547f0fd592966f | Apache-2.0, Copyright 2013 Google, Inc.; the folder's notice in `assets/covers/emoji/LICENSE`, full text in `assets/covers/emoji/LICENSE-2.0.txt` | Six emoji SVG files, unmodified, and a 512×512 PNG rendered from each; files and hashes in `assets/covers/SOURCES.md` |
| `platform/windows/src/media_types.cpp` (`fill_stream_caps`), `platform/windows/src/filter.cpp` (`Filter::Pin::Get`, `Filter::Pin::QuerySupported`) | libdshowcapture, `source/output-filter.cpp`, https://github.com/obsproject/libdshowcapture @ 8878638324393815512f802640b0d5ce940161f1 | LGPL-2.1-or-later, Copyright (C) 2023 Lain Bailey <lain@obsproject.com>; the upstream notice is repeated at the top of both files | Adapted: the filling of `VIDEO_STREAM_CONFIG_CAPS` (`OutputPin::GetStreamCaps`; Garim's maximum frame interval is 1 s), the pin-category answer of `IKsPropertySet::Get` (`OutputPin::Get`) and `IKsPropertySet::QuerySupported` (`OutputPin::QuerySupported`) |
| `crates/garim-render/src/one_euro.rs` | MediaPipe, `mediapipe/util/filtering/one_euro_filter.cc` and `mediapipe/util/filtering/low_pass_filter.cc`, https://github.com/google-ai-edge/mediapipe @ 17592c968e13bdb52cf0eb274f1d7d6b9fe263a1 | Apache-2.0, Copyright 2025 (one_euro_filter.cc) and 2020 (low_pass_filter.cc) The MediaPipe Authors; the upstream notice is repeated at the top of the file | Adapted: the One Euro filter's update (`OneEuroFilter::Apply`, `OneEuroFilter::GetAlpha`) and the low-pass step (`LowPassFilter::Apply`), written in Rust in `f32` with the time step passed in |
