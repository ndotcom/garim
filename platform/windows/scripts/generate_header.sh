#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Regenerates src/garim_transport.h, the filter's view of the transport
# layout of ADR-0021, from crates/garim-vcam/src/windows/layout.rs, and
# formats it with the repository's .clang-format. Runs from any directory.
# cbindgen reads that one file only, so it needs no cargo metadata and no
# network. CI runs it and fails when the checked-in header differs.
set -euo pipefail

readonly CBINDGEN_VERSION=0.29.4
readonly CLANG_FORMAT_VERSION=19.1.5
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
header="$root/platform/windows/src/garim_transport.h"

if ! cbindgen --version 2>/dev/null | grep -qx "cbindgen $CBINDGEN_VERSION"; then
  echo "needs cbindgen $CBINDGEN_VERSION: cargo install --locked cbindgen@$CBINDGEN_VERSION" >&2
  exit 1
fi
if ! clang-format --version 2>/dev/null | grep -q "clang-format version $CLANG_FORMAT_VERSION\b"; then
  echo "needs clang-format $CLANG_FORMAT_VERSION: python -m pip install clang-format==$CLANG_FORMAT_VERSION" >&2
  exit 1
fi

cbindgen --quiet \
  --config "$root/crates/garim-vcam/cbindgen.toml" \
  --output "$header" \
  "$root/crates/garim-vcam/src/windows/layout.rs"
clang-format -i --style=file "$header"
