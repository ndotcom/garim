# A5 fuzzing ADR: research notes (2026-11-30)

Scope: input for the A5 fuzzing ADR (`docs/roadmap.md:191-194`). Read-only; nothing in the repository was changed.
Sources were cloned shallowly at the commits named below (GitHub permalinks use those SHAs) or fetched from the vendor's documentation.
One local experiment was run in the scratchpad (section 1.3). It used rustc 1.100.1 stable on macOS arm64 only.

Commits used:

| Repo | Commit |
| --- | --- |
| rust-fuzz/cargo-fuzz | `bf2fc668dafda5295aa6fd01825ee67b885f0f2b` (2026-07-20) |
| rust-fuzz/book | `18cfe0e68cfee717392552d3511bac08458d2c01` |
| rust-fuzz/libfuzzer | `719e4efb9b8857ebaa782ae59376c8cbb78fed0f` (libfuzzer-sys 0.4.13) |
| rust-fuzz/afl.rs | `066b9e61d3b7cfd630ae16c517a0e9229cca53bb` |
| rust-fuzz/honggfuzz-rs | `e12231aeaf67243ab9c0ee2ed97beb186214be2c` |
| camshaft/bolero | `968b6b3510acbc22123e035278b1665e671a4c21` |
| AFLplusplus/LibAFL | `ce3823da7ba9c8fde9d692f9538942c17732b7a9` |
| rustls/rustls | `c6eba8c5eb62300f9652bc7ec9ef0711bfc2846c` |
| image-rs/image-png | `b2f10c6a7e3127d4aaf231f3eae731a33e6eb0bc` |
| image-rs/image | `e70e9fe5073f4b298a33b72993847241a8eaaca6` |
| gfx-rs/wgpu | `7d6a6fce9993b6df8b9a5a329e2f7b2b776f9704` |
| quinn-rs/quinn | `2abc5bcb3c06c56cda881cf91d3b6dfb7a74f8ea` |
| serde-rs/json | `f51fa15a7015c7d02817a46d2db44c899a0016e8` |
| rust-lang/regex | `fde4946d4a3cb367338a21493ec91ec7106a12b4` |
| tokio-rs/tokio | `0dfdc6ac20029a0c0271626379504318d4f1c7f2` |
| hyperium/hyper | `55247767429fb29753f724b467869aa6203db532` |

## 1. What cargo-fuzz / libFuzzer needs from the toolchain

### 1.1 Flags (source, `src/project.rs`)

[cargo-fuzz/src/project.rs#L167-L260](https://github.com/rust-fuzz/cargo-fuzz/blob/bf2fc668dafda5295aa6fd01825ee67b885f0f2b/src/project.rs#L167-L260):

- These are always added: `-Cpasses=sancov-module` and `-Cllvm-args=-sanitizer-coverage-{level=4,inline-8bit-counters,pc-table,trace-compares}`, then `--cfg fuzzing`, `-Cllvm-args=-simplifycfg-branch-fold-threshold=0`, `-Cdebug-assertions` and `-Ccodegen-units=1` (L177-L196, L208-L212, L258-L297). On Linux it also adds `-sanitizer-coverage-stack-depth` (L256-L258). On MSVC it adds `-Clink-arg=/include:main` (L262-L280). All of these are `-C` or `--cfg` options. None is a `-Z` option.
- The sanitizer defaults to `address` ([src/options.rs#L83-L84](https://github.com/rust-fuzz/cargo-fuzz/blob/bf2fc668dafda5295aa6fd01825ee67b885f0f2b/src/options.rs#L83-L84)). That adds `-Zsanitizer=<name>`; memory adds `-Zsanitizer-memory-track-origins` (L221-L240).
- `-Z build-std` is added for `--sanitizer memory`, `--build-std` and `--careful` (L171-L175). `--careful` also adds `-Zextra-const-ub-checks -Zstrict-init-checks` (L253-L255). The user's `-Z` flags are passed through (L167-L169).
- The switch to `-Csanitizer` is coded but never taken. `has_sanitizers_on_stable()` compares against a placeholder version `u32::MAX.u32::MAX`, with the comment "the release that stabilizes sanitizers is not currently known" ([src/rustc_version.rs#L93-L102](https://github.com/rust-fuzz/cargo-fuzz/blob/bf2fc668dafda5295aa6fd01825ee67b885f0f2b/src/rustc_version.rs#L93-L102)).
- cargo-fuzz treats `RUSTC_BOOTSTRAP` as nightly: "Checks if the compiler currently in use is nightly, or `RUSTC_BOOTSTRAP` is set" ([src/rustc_version.rs#L7-L9](https://github.com/rust-fuzz/cargo-fuzz/blob/bf2fc668dafda5295aa6fd01825ee67b885f0f2b/src/rustc_version.rs#L7-L9)). The version is only read when a sanitizer is selected (project.rs L221-L223).
- libfuzzer-sys compiles the C++ libFuzzer with `build.cpp(true)` and `std("c++17")`, so a C++ compiler is needed ([libfuzzer/build.rs#L28-L35](https://github.com/rust-fuzz/libfuzzer/blob/719e4efb9b8857ebaa782ae59376c8cbb78fed0f/build.rs#L28-L35)).

### 1.2 Platforms: the documents disagree

- The README says: "this only works on x86-64 and Aarch64, and only on Unix-like operating systems (not Windows). This also needs a nightly compiler" ([README.md#L13-L15](https://github.com/rust-fuzz/cargo-fuzz/blob/bf2fc668dafda5295aa6fd01825ee67b885f0f2b/README.md#L13-L15)).
- The book says: "this works on x86-64 Linux, x86-64 macOS and Apple-Silicon (aarch64) macOS, and Windows (thanks to the MSVC AddressSanitizer)", and "requires the nightly compiler since it uses the `-Z` compiler flag to provide address sanitization" ([book src/cargo-fuzz/setup.md#L5](https://github.com/rust-fuzz/book/blob/18cfe0e68cfee717392552d3511bac08458d2c01/src/cargo-fuzz/setup.md#L5)). The Windows setup page lists "MSVC v143 - VS 2022 C++ x64/x86 build tools" and "C++ AddressSanitizer" ([windows/setup.md#L16-L19](https://github.com/rust-fuzz/book/blob/18cfe0e68cfee717392552d3511bac08458d2c01/src/cargo-fuzz/windows/setup.md#L16-L19)).
- The CHANGELOG for 0.13.0 has "Added basic support for fuzzing on windows via the `--no-include-main-msvc`" ([CHANGELOG.md#L73](https://github.com/rust-fuzz/cargo-fuzz/blob/bf2fc668dafda5295aa6fd01825ee67b885f0f2b/CHANGELOG.md#L73)).
- Open issue [cargo-fuzz#450](https://github.com/rust-fuzz/cargo-fuzz/issues/450) (2026-08-30) points out that the README and the book disagree on Windows. The maintainer replied: "Probably, I don't develop on Windows so I'm not sure personally."
- rustc's AddressSanitizer target list names `aarch64-apple-darwin`, `aarch64-unknown-linux-gnu` and `x86_64-unknown-linux-gnu`. It does not name `x86_64-pc-windows-msvc` or `aarch64-pc-windows-msvc` ([unstable book, sanitizer](https://doc.rust-lang.org/nightly/unstable-book/compiler-flags/sanitizer.html)).
- Windows arm64:
  - No document claims support.
  - wgpu/naga excludes it explicitly: `fuzzable_platform: { not(any(target_arch = "wasm32", target_os = "ios", target_os = "openbsd", all(windows, target_arch = "aarch64"))) }` ([naga/fuzz/build.rs#L3](https://github.com/gfx-rs/wgpu/blob/7d6a6fce9993b6df8b9a5a329e2f7b2b776f9704/naga/fuzz/build.rs#L3)).
  - I found nothing further. Searches tried: cargo-fuzz open issues filtered for "windows", the book's Windows pages, and the unstable-book target list.

### 1.3 Does any of it work on stable?

- **Yes, with `--sanitizer none`. Tested here, macOS arm64 only.**
  - Setup: cargo-fuzz 0.13.2, built from the commit above, on `rustc 1.100.1 (20ddd0171 2026-11-25)` stable. The target was a planted panic behind a 3-byte magic, with `cargo fuzz init --fuzzing-workspace=true`.
  - `cargo +stable fuzz run --sanitizer none t1 -- -max_total_time=60` built the target and ran it ("Loaded 1 modules (177 inline 8-bit counters)"). It reported `ERROR: libFuzzer: deadly signal` on the planted crash.
  - `cargo +stable fuzz build t1` with the default address sanitizer failed: "the option `Z` is only accepted on the nightly compiler" (RUSTFLAGS shown with `-Zsanitizer=address`).
  - Linux and Windows were not tested here.
- Upstream status of stable support:
  - Open PR [cargo-fuzz#440](https://github.com/rust-fuzz/cargo-fuzz/pull/440) (not merged) would document that "reduced `--sanitizer none` mode works on stable". It adds that stable "does not provide sanitizer-based findings" and that `--build-std`, `--careful` and `-Z` flags still need nightly.
  - Issue [#411](https://github.com/rust-fuzz/cargo-fuzz/issues/411) "Request: Support for stable Rust" is closed.
  - The README still says nightly is needed (L14).
- **`RUSTC_BOOTSTRAP=1`** makes stable rustc accept `-Z` flags. The Rust documentation says: "Despite being usable on stable, this is an unstable feature… Using this feature opts you out of the normal stability/backwards compatibility guarantee of stable… we strongly discourage using this feature" ([unstable book, RUSTC_BOOTSTRAP](https://doc.rust-lang.org/nightly/unstable-book/compiler-environment-variables/RUSTC_BOOTSTRAP.html)). rustls uses it in CI (section 3).
- **Sanitizer stabilisation:**
  - PR [rust-lang/rust#123617](https://github.com/rust-lang/rust/pull/123617), "sanitizers: Stabilize AddressSanitizer and LeakSanitizer", is open and not merged (GitHub API, 2026-11-30).
  - Tracking issue [#123615](https://github.com/rust-lang/rust/issues/123615) is open (last updated 2026-11-27).
  - The sanitizer page still documents only `-Zsanitizer`.
  - A 2026 project goal, ["Stabilize MemorySanitizer and ThreadSanitizer Support"](https://goals.rust-lang.org/2026/stabilization-of-sanitizer-support.html), exists. Its search-result summary shows it as "Proposed". I could not load the page itself; only a redirect notice came back.

## 2. Alternatives

| Tool | Licence | Toolchain | Platforms | Corpus | CI notes |
| --- | --- | --- | --- | --- | --- |
| cargo-fuzz + libfuzzer-sys | cargo-fuzz MIT/Apache-2.0; libfuzzer-sys `(MIT OR Apache-2.0) AND NCSA` ([Cargo.toml#L5](https://github.com/rust-fuzz/libfuzzer/blob/719e4efb9b8857ebaa782ae59376c8cbb78fed0f/Cargo.toml#L5)) | nightly for ASan; stable with `--sanitizer none` (1.3) | Linux x64/arm64, macOS; Windows disputed (1.2) | `fuzz/corpus/<target>/` and `fuzz/artifacts/` (seen in the test run); `cargo fuzz cmin`, `coverage` ([book coverage.md](https://github.com/rust-fuzz/book/blob/18cfe0e68cfee717392552d3511bac08458d2c01/src/cargo-fuzz/coverage.md)) | `-max_total_time=N` bounds a run; OSS-Fuzz and ClusterFuzzLite expect cargo-fuzz |
| cargo-afl (AFL++) | Apache-2.0 ([cargo-afl/Cargo.toml#L5](https://github.com/rust-fuzz/afl.rs/blob/066b9e61d3b7cfd630ae16c517a0e9229cca53bb/cargo-afl/Cargo.toml#L5)) | stable for the basic build (`sancov-module` is chosen from rustc ≥1.59, [main.rs#L316-L324](https://github.com/rust-fuzz/afl.rs/blob/066b9e61d3b7cfd630ae16c517a0e9229cca53bb/cargo-afl/src/main.rs#L316-L324)); "cargo-afl must be compiled with nightly for CMPLOG and other advanced AFL++ features" when plugins are installed (L345-L351) | "x86-64 Linux, x86-64 macOS, and ARM64 macOS" ([book afl/setup.md#L12](https://github.com/rust-fuzz/book/blob/18cfe0e68cfee717392552d3511bac08458d2c01/src/afl/setup.md#L12)); no Windows, no Linux arm64 named | input/output dirs per AFL++ | `cargo afl system-config` needs root (README L22-L26); image-rs CI only runs `cargo afl check`, with nightly ([rust.yml#L126-L151](https://github.com/image-rs/image/blob/e70e9fe5073f4b298a33b72993847241a8eaaca6/.github/workflows/rust.yml#L126-L151)) |
| honggfuzz-rs | `MIT/Apache-2.0/Unlicense/WTFPL` ([Cargo.toml#L7](https://github.com/rust-fuzz/honggfuzz-rs/blob/e12231aeaf67243ab9c0ee2ed97beb186214be2c/Cargo.toml#L7)); bundles honggfuzz (C) | "Rust: stable, beta, nightly" ([README#L27](https://github.com/rust-fuzz/honggfuzz-rs/blob/e12231aeaf67243ab9c0ee2ed97beb186214be2c/README.md#L27)) | "GNU/Linux, macOS, FreeBSD, NetBSD, Android, WSL" (L28): no native Windows; Linux needs `binutils-dev libunwind-dev libblocksruntime-dev liblzma-dev` (L46) | hfuzz workspace dirs | apt packages on Linux runners |
| bolero | MIT ([lib/bolero/Cargo.toml#L9](https://github.com/camshaft/bolero/blob/968b6b3510acbc22123e035278b1665e671a4c21/lib/bolero/Cargo.toml#L9)) | "does not require nightly to execute test targets… `--sanitizer NONE`"; sanitizers use `cargo +nightly`; `--toolchain nightly-YYYY-MM-DD` ([rust-stable.md#L3-L24](https://github.com/camshaft/bolero/blob/968b6b3510acbc22123e035278b1665e671a4c21/book/src/features/rust-stable.md#L3-L24)); a `--rustc-bootstrap` switch ([project.rs#L64-L66](https://github.com/camshaft/bolero/blob/968b6b3510acbc22123e035278b1665e671a4c21/bin/cargo-bolero/src/project.rs#L64-L66)) | engines libfuzzer (default), afl, honggfuzz, kani, random ([engine.rs#L6-L19](https://github.com/camshaft/bolero/blob/968b6b3510acbc22123e035278b1665e671a4c21/bin/cargo-bolero/src/engine.rs#L6-L19)); platform limits are those of the engine (no separate list found) | the corpus is replayed by plain `cargo test`, "should either be commited… or be stored/restored" ([corpus-replay.md#L3](https://github.com/camshaft/bolero/blob/968b6b3510acbc22123e035278b1665e671a4c21/book/src/features/corpus-replay.md#L3)) | targets are `#[test]`s, so they run in the existing nextest job on all five runners as replay or random input; a new dependency with no ADR |
| LibAFL / libafl_libfuzzer | Apache-2.0 or MIT ([README#L127-L131](https://github.com/AFLplusplus/LibAFL/blob/ce3823da7ba9c8fde9d692f9538942c17732b7a9/README.md#L127-L131)) | libafl_libfuzzer: "install a recent **nightly** version of Rust" (crates/libafl_libfuzzer/README.md L22) | LibAFL "runs on Windows, macOS, iOS, Linux, and Android" (README L14); libafl_libfuzzer "known support… on Linux and macOS. Windows is only supported via [usage as a standalone…]" (libafl_libfuzzer README L18-L19) | libFuzzer-compatible | custom harness work; no comparable Rust product that uses it was found |
| proptest / arbitrary (no coverage feedback) | proptest MIT OR Apache-2.0 ([proptest/Cargo.toml#L5](https://github.com/proptest-rs/proptest/blob/master/proptest/Cargo.toml)); arbitrary MIT OR Apache-2.0 ([Cargo.toml#L17](https://github.com/rust-fuzz/arbitrary/blob/main/Cargo.toml)) | stable | all five runners | proptest regression files | proptest is already a workspace dependency (`Cargo.toml:29`); it runs inside `nextest`; it is not coverage-guided, so it cannot replace a fuzzer |

## 3. How comparable stable-product projects arrange fuzzing

| Project | Where the fuzz crate lives | Toolchain for fuzz | PR run | OSS-Fuzz / CFL | deny / licence |
| --- | --- | --- | --- | --- | --- |
| **rustls** | `fuzz/`, excluded: "`cargo fuzz` integration (requires nightly)" ([Cargo.toml#L33-L37](https://github.com/rustls/rustls/blob/c6eba8c5eb62300f9652bc7ec9ef0711bfc2846c/Cargo.toml#L33-L37)); own `[workspace] members=["."]` ([fuzz/Cargo.toml#L16-L17](https://github.com/rustls/rustls/blob/c6eba8c5eb62300f9652bc7ec9ef0711bfc2846c/fuzz/Cargo.toml#L16-L17)); own `Cargo.lock` | **stable + `RUSTC_BOOTSTRAP: 1`** ("cargo fuzz uses a bunch of -Z options") ([build.yml#L206-L231](https://github.com/rustls/rustls/blob/c6eba8c5eb62300f9652bc7ec9ef0711bfc2846c/.github/workflows/build.yml#L206-L231)) | each target `-max_total_time=10` on ubuntu arm64 (same lines); plus CIFuzz `fuzz-seconds: 150` on `pull_request` ([cifuzz.yml#L4-L25](https://github.com/rustls/rustls/blob/c6eba8c5eb62300f9652bc7ec9ef0711bfc2846c/.github/workflows/cifuzz.yml#L4-L25)) | OSS-Fuzz project `rustls` | the deny action runs over the root workspace only ([build.yml#L512-L518](https://github.com/rustls/rustls/blob/c6eba8c5eb62300f9652bc7ec9ef0711bfc2846c/.github/workflows/build.yml#L512-L518)), so the excluded fuzz crate is not checked |
| **image-png** | `fuzz/` with its own `[workspace]` ([fuzz/Cargo.toml#L18-L19](https://github.com/image-rs/image-png/blob/b2f10c6a7e3127d4aaf231f3eae731a33e6eb0bc/fuzz/Cargo.toml#L18-L19)); `check-cfg = ['cfg(fuzzing)']` in the root ([Cargo.toml#L51](https://github.com/image-rs/image-png/blob/b2f10c6a7e3127d4aaf231f3eae731a33e6eb0bc/Cargo.toml#L51)) | OSS-Fuzz image (latest nightly) | CIFuzz `fuzz-seconds: 120` on `pull_request` ([cifuzz.yml#L2-L21](https://github.com/image-rs/image-png/blob/b2f10c6a7e3127d4aaf231f3eae731a33e6eb0bc/.github/workflows/cifuzz.yml#L2-L21)) | OSS-Fuzz `image-png` | no deny config found |
| **image** | `fuzz/` (cargo-fuzz) and `fuzz-afl/`, each with its own workspace ([fuzz/Cargo.toml#L18-L19](https://github.com/image-rs/image/blob/e70e9fe5073f4b298a33b72993847241a8eaaca6/fuzz/Cargo.toml#L18-L19)) | `dtolnay/rust-toolchain@nightly`, undated | build only: `cargo fuzz check`, `cargo afl check` ([rust.yml#L126-L166](https://github.com/image-rs/image/blob/e70e9fe5073f4b298a33b72993847241a8eaaca6/.github/workflows/rust.yml#L126-L166)) | none found in `.github` | deny over the root only ([rust.yml#L207-L211](https://github.com/image-rs/image/blob/e70e9fe5073f4b298a33b72993847241a8eaaca6/.github/workflows/rust.yml#L207-L211)) |
| **wgpu / naga** | `naga/fuzz` is a **workspace member** ([Cargo.toml#L17](https://github.com/gfx-rs/wgpu/blob/7d6a6fce9993b6df8b9a5a329e2f7b2b776f9704/Cargo.toml#L17)); each target compiles to `fn main() {}` unless `cfg(all(fuzzable_platform, fuzzing))` ([wgsl_parser.rs#L1-L15](https://github.com/gfx-rs/wgpu/blob/7d6a6fce9993b6df8b9a5a329e2f7b2b776f9704/naga/fuzz/fuzz_targets/wgsl_parser.rs#L1-L15)), so stable workspace builds pass; `libfuzzer-sys = ">0.4.0,<=0.4.7"` pinned (Cargo.toml L160-L161) | none in CI | no fuzz job (grep "fuzz" in `.github/` finds nothing) | none found | `.deny.toml` `exclude-unpublished = true` (fuzz crate is `publish = false`) ([.deny.toml#L1-L8](https://github.com/gfx-rs/wgpu/blob/7d6a6fce9993b6df8b9a5a329e2f7b2b776f9704/.deny.toml#L1-L8)) |
| **quinn** | `fuzz` in `members`, not in `default-members` ([Cargo.toml#L2-L3](https://github.com/quinn-rs/quinn/blob/2abc5bcb3c06c56cda881cf91d3b6dfb7a74f8ea/Cargo.toml#L2-L3)) | **stable**: `cargo test --manifest-path fuzz/Cargo.toml` and `cargo clippy` in `fuzz/` ([rust.yml#L40,L124,L207-L210](https://github.com/quinn-rs/quinn/blob/2abc5bcb3c06c56cda881cf91d3b6dfb7a74f8ea/.github/workflows/rust.yml#L207-L210)) | no fuzzing run on PR, build/test only | none found | `deny.toml` allows `NCSA` ([deny.toml#L9](https://github.com/quinn-rs/quinn/blob/2abc5bcb3c06c56cda881cf91d3b6dfb7a74f8ea/deny.toml#L9)), so the fuzz crate passes as a member |
| **serde_json** | `fuzz/` with no `[workspace]` in the root, so it stands alone ([fuzz/Cargo.toml](https://github.com/serde-rs/json/blob/f51fa15a7015c7d02817a46d2db44c899a0016e8/fuzz/Cargo.toml)) | `dtolnay/rust-toolchain@nightly`, undated | `cargo fuzz check` only, timeout 45 min ([ci.yml#L141-L149](https://github.com/serde-rs/json/blob/f51fa15a7015c7d02817a46d2db44c899a0016e8/.github/workflows/ci.yml#L141-L149)) | none found | no deny |
| **tokio** | `tokio/fuzz/` with its own `[workspace]` ([tokio/fuzz/Cargo.toml#L19-L20](https://github.com/tokio-rs/tokio/blob/0dfdc6ac20029a0c0271626379504318d4f1c7f2/tokio/fuzz/Cargo.toml#L19-L20)) | **dated nightly** `rust_nightly: nightly-2026-03-01` ([ci.yml#L19](https://github.com/tokio-rs/tokio/blob/0dfdc6ac20029a0c0271626379504318d4f1c7f2/.github/workflows/ci.yml#L19)), used by `check-fuzzing` (L1299-L1316) | `cargo fuzz check --all-features` only | none found | deny over the root (`pr-audit.yml#L19-L23`) |
| **regex** | `fuzz/` with its own `[workspace]` ([fuzz/Cargo.toml#L32-L33](https://github.com/rust-lang/regex/blob/fde4946d4a3cb367338a21493ec91ec7106a12b4/fuzz/Cargo.toml#L32-L33)) | OSS-Fuzz (latest nightly) | no fuzz job in `.github` | OSS-Fuzz build script in the repository ([fuzz/oss-fuzz-build.sh](https://github.com/rust-lang/regex/blob/fde4946d4a3cb367338a21493ec91ec7106a12b4/fuzz/oss-fuzz-build.sh)) | n/a |
| hyper | no `fuzz/` directory at the commit | not found (searched `fuzz*` at the root and one level down, and `.github/`) | | | |

No project in the sample keeps a second `rust-toolchain.toml` in `fuzz/` (`ls fuzz/rust-toolchain*` came back empty for all of them). Pinning happens in CI instead: tokio pins a dated nightly, image and serde_json use an undated `@nightly`, and rustls uses stable with `RUSTC_BOOTSTRAP`.

Patterns seen:

- Running a fuzzer on every PR: rustls (10 s per target, plus 150 s CIFuzz) and image-png (120 s CIFuzz).
- Build-only: image, serde_json, tokio, quinn.

External services:

- **OSS-Fuzz**: "The OSS-Fuzz builder image has the latest nightly release of Rust as well as `cargo fuzz` pre-installed" ([OSS-Fuzz Rust guide](https://google.github.io/oss-fuzz/getting-started/new-project-guide/rust-lang/)).
- **ClusterFuzzLite** supports Rust on GitHub Actions and does PR ("code-change") fuzzing ([CFL](https://google.github.io/clusterfuzzlite/)).
  - Its example PR workflow uses `fuzz-seconds: 600`; the batch example uses 3600 s.
  - All examples use `runs-on: ubuntu-latest`.
  - Corpora go to an optional storage repo, or "as GitHub artifacts instead" ([CFL GitHub Actions](https://google.github.io/clusterfuzzlite/running-clusterfuzzlite/github-actions/)).
  - Any non-Linux runner support is not documented there.

Licence checks over a second manifest:

- cargo-deny takes `--manifest-path` ([cargo-deny docs/src/cli/common.md](https://github.com/EmbarkStudios/cargo-deny/blob/main/docs/src/cli/common.md)).
- The action has a `manifest-path` input, "Repo root relative path to the Cargo manifest to check" ([cargo-deny-action action.yml#L22-L25](https://github.com/EmbarkStudios/cargo-deny-action/blob/bb119f768ea239e765aeaef5769558d4f21213aa/action.yml#L22-L25)).
- None of the sampled projects runs deny over a separate fuzz manifest. They either leave it unchecked (rustls, image, tokio) or check it as a member (quinn; wgpu excludes it via `exclude-unpublished`).

**Garim-specific finding:**

- libfuzzer-sys is `(MIT OR Apache-2.0) AND NCSA`.
- `NCSA` is not in Garim's `deny.toml` allow list (`deny.toml:32-58`) and is not named in `.claude/rules/licensing.md`.
- So any deny run over the fuzz manifest would fail until the maintainer approves an `NCSA` entry. Under CLAUDE.md, "Ask before: … touching `LICENSE` or `deny.toml`".

## 4. Considered Options for the ADR

CI times below are precedents, not measurements for Garim. Build time for Garim's targets was not measured, because there is no fuzz crate yet.

1. **A: `fuzz/` own workspace, stable, `cargo fuzz run --sanitizer none`, bounded `-max_total_time` per target on PRs.**
   - Cost: one Linux job (rustls precedent: 10 s per target), and the stable toolchain that is already installed.
   - Maintenance: lowest; there is no nightly to bump.
   - Loss: no ASan. Rust panics, overflow (debug-assertions) and OOM/timeouts are still found.
   - Risk: stable support is undocumented upstream (PR #440 is open), and this was verified here on macOS arm64 only.
   - Rule fit: no `-Z` flags are used.
2. **B: A, plus a dated nightly with ASan.** Pinned as `channel = "nightly-YYYY-MM-DD"` in `fuzz/rust-toolchain.toml` (the rustup grammar `<channel>[-<date>]`, nearest file wins when walking up from the current directory, [rustup overrides](https://rust-lang.github.io/rustup/overrides.html)), or as `+nightly-…` in CI (tokio).
   - Cost: a second toolchain download per job, and a deliberate date bump.
   - Adds ASan, which matters for the `unsafe` decoding of the shared-memory ring header.
   - The toolchain file only applies when cargo runs inside `fuzz/`.
3. **C: stable + `RUSTC_BOOTSTRAP=1`** (rustls). This gets ASan without a second toolchain.
   - The Rust docs say it "opts you out of the normal stability/backwards compatibility guarantee" and that they "strongly discourage" it.
4. **D: ClusterFuzzLite** (or OSS-Fuzz, which needs project acceptance) on PRs.
   - Example: 600 s per PR; Linux/Docker only; corpus kept as artifacts or in a storage repo.
   - Highest CI minutes; the upstream nightly is outside Garim's control.
5. **E: bolero.**
   - Targets are `#[test]`s, so corpus replay runs in the existing nextest on all five runners on stable.
   - Coverage-guided runs go through libfuzzer, so the same nightly question remains.
   - It is a new dependency, and the ADR must name it.
6. **F: proptest only.** Stable, on all runners, already a dependency.
   - It is not coverage-guided, so it does not satisfy `engineering.md:100` ("get `cargo fuzz` targets") as written.

Any option that runs cargo-deny over `fuzz/Cargo.toml` needs `NCSA` approved in `deny.toml` first. A Windows run is not supported by evidence for arm64 and is disputed for x64 (section 1.2), so fuzzing runners would be Linux (and possibly macOS). Garim's own targets build on all five runners only if they follow naga's `cfg(fuzzing)` stub pattern.

**What the rules say, quoted without interpretation:**

- `CLAUDE.md:101`: "Edition 2024, stable toolchain (`rust-toolchain.toml`). No nightly features."
- `.claude/rules/rust.md:9`: "Edition 2024, stable toolchain, no nightly features, no `build.rs` network." That file's scope is `paths: "**/*.rs", "**/Cargo.toml"` (rust.md frontmatter, lines 2-4).
- `.claude/rules/engineering.md:99-100`: "IPC and file parsers (driver ring header, update manifest, `MANIFEST.toml`) get `cargo fuzz` targets".
- `docs/roadmap.md:191-194`: "a `fuzz/` crate in its own workspace while the product stays on stable … the ADR chooses how that crate gets the nightly features `cargo fuzz` needs".
- `docs/roadmap.md:379-381`: "Still to come: nightly features for the fuzz crate only (`CLAUDE.md` and `rust.md` say stable only), with A5's ADR."
- `rust-toolchain.toml:4-5`: `channel = "stable"`.

The roadmap itself records that a nightly for `fuzz/` conflicts with the current text of `CLAUDE.md` and `rust.md`, and that the edit goes in with A5's ADR approval. Option A uses no `-Z` flag and no `#![feature]`. Whether it counts as a "nightly feature" under the quoted text is for the maintainer to judge.

## Added while the ADR was reviewed (2026-11-30)

- libFuzzer's per-input timeout: "`-timeout` Timeout in seconds, default
  1200. If an input takes longer than this timeout, the process is treated
  as a failure case." (<https://llvm.org/docs/LibFuzzer.html>, Options).
  So a pull-request run needs its own small `-timeout`, or one hanging
  input holds the job for twenty minutes.
- NCSA: the FSF's licence list says "This license is based on the terms of
  the Expat and modified BSD licenses. It is a lax, permissive non-copyleft
  free software license, compatible with the GNU GPL."
  (<https://www.gnu.org/licenses/license-list.html#NCSA>).
- `deny.toml` already has `exceptions = [ ... ]` as an inline list under
  `[licenses]`; an exception for `libfuzzer-sys` is one more entry there.
