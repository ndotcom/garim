#!/usr/bin/env bash
# PostToolUse(Edit|Write) hook: format the single edited Rust file.
# Single-file rustfmt is fast (<100 ms) and never touches other files; the
# repo-wide `cargo fmt --all` stays a CI check. Never blocks (exit 0).
set -u
INPUT=$(cat)
FILE=$(printf '%s' "$INPUT" | jq -r '.tool_input.file_path // empty' 2>/dev/null) || exit 0
case "$FILE" in
  *.rs) ;;
  *) exit 0 ;;
esac
[ -f "$FILE" ] || exit 0
command -v rustfmt >/dev/null 2>&1 || exit 0
# rustfmt discovers rustfmt.toml from the file's directory upward.
rustfmt --edition 2024 --quiet "$FILE" 2>/dev/null || true
exit 0
