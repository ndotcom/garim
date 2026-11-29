#!/usr/bin/env bash
# Stop hook: before Claude declares itself done, run clippy on the workspace
# if Rust files changed. On failure, block the stop (exit 2) with the first
# diagnostics so Claude fixes them. Guards against loops via stop_hook_active
# and Claude Code's own 8-block cap. Remove this entry from settings.json if
# the workspace is too slow to lint in <5 min on your machine.
set -u
INPUT=$(cat)
ACTIVE=$(printf '%s' "$INPUT" | jq -r '.stop_hook_active // false' 2>/dev/null)
[ "$ACTIVE" = "true" ] && exit 0            # we already asked once this turn
cd "${CLAUDE_PROJECT_DIR:-.}" || exit 0
[ -f Cargo.toml ] || exit 0                   # no workspace yet
command -v cargo >/dev/null 2>&1 || exit 0
git status --porcelain 2>/dev/null | grep -Eq '\.rs$|Cargo\.(toml|lock)$' || exit 0

OUT=$(cargo clippy --workspace --all-targets --all-features --message-format=short --quiet -- -D warnings 2>&1)
STATUS=$?
if [ $STATUS -ne 0 ]; then
  {
    echo "cargo clippy -D warnings failed; fix these before finishing (first 40 lines):"
    printf '%s\n' "$OUT" | head -40
  } >&2
  exit 2
fi
exit 0
