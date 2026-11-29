#!/usr/bin/env bash
# SessionStart hook: print cheap, non-derivable context. stdout is added to
# Claude's context (plain text). Keep it under ~20 lines and under a second.
set -u
cd "${CLAUDE_PROJECT_DIR:-.}" || exit 0

echo "Garim session context ($(date -u +%Y-%m-%dT%H:%MZ))"
echo "branch: $(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo '?'), dirty files: $(git status --porcelain 2>/dev/null | wc -l | tr -d ' ')"
if command -v rustc >/dev/null 2>&1; then
  echo "toolchain: $(rustc --version 2>/dev/null) / $(cargo --version 2>/dev/null)"
else
  echo "toolchain: rustc not found (install rustup; rust-toolchain.toml pins stable)"
fi
for tool in cargo-nextest cargo-deny cargo-about; do
  if command -v "$tool" >/dev/null 2>&1; then echo "$tool: installed"; else echo "$tool: missing (cargo install $tool)"; fi
done
[ -f Cargo.toml ] || echo "note: no Cargo workspace yet; build commands in CLAUDE.md are placeholders"
exit 0
