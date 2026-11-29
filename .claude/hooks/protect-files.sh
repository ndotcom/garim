#!/usr/bin/env bash
# PreToolUse(Edit|Write) hook: keep license-bearing files and shipped model
# assets out of casual edits. Mirrors the Edit deny rules in settings.json so
# Claude gets an explanation instead of a bare permission error.
set -u
INPUT=$(cat)
FILE=$(printf '%s' "$INPUT" | jq -r '.tool_input.file_path // empty' 2>/dev/null) || exit 0
[ -n "$FILE" ] || exit 0
FILE="${FILE//\\//}"
ROOT="${CLAUDE_PROJECT_DIR:-$PWD}"
REL="${FILE#"$ROOT"/}"

case "$REL" in
  LICENSE|COPYING|models/MANIFEST.toml|models/*/LICENSE*|models/*/NOTICE*|models/*.onnx|models/*/*.onnx|models/*/*.tflite|models/*/*.bin)
    echo "Blocked: '$REL' is a license or model asset. Changing licenses or shipped weights needs an ADR (/adr) and a human; see .claude/rules/licensing.md." >&2
    exit 2 ;;
esac
exit 0
