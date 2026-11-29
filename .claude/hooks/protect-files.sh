#!/usr/bin/env bash
# PreToolUse(Edit|Write) hook: keep the project licence out of casual edits.
# Mirrors the Edit deny rule in settings.json so Claude gets an explanation
# instead of a bare permission error. Model assets under models/ are added
# under .claude/rules/licensing.md and are not blocked here.
set -u
INPUT=$(cat)
FILE=$(printf '%s' "$INPUT" | jq -r '.tool_input.file_path // empty' 2>/dev/null) || exit 0
[ -n "$FILE" ] || exit 0
FILE="${FILE//\\//}"
ROOT="${CLAUDE_PROJECT_DIR:-$PWD}"
REL="${FILE#"$ROOT"/}"

case "$REL" in
  LICENSE|COPYING)
    echo "Blocked: '$REL' is the project licence. Changing it needs an ADR (/adr) and a human; see .claude/rules/licensing.md." >&2
    exit 2 ;;
esac
exit 0
