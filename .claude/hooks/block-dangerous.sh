#!/usr/bin/env bash
# PreToolUse(Bash) hook: refuse commands that destroy work or bypass review.
# Exit 2 blocks the call and sends stderr to Claude as the reason.
# This is a safety net, not a security boundary (see permissions docs on
# what a Bash rule does not match). Requires jq.
set -u
INPUT=$(cat)
CMD=$(printf '%s' "$INPUT" | jq -r '.tool_input.command // empty' 2>/dev/null) || exit 0
[ -n "$CMD" ] || exit 0

deny() { echo "Blocked by .claude/hooks/block-dangerous.sh: $1. Ask the user to run it themselves if it is really needed." >&2; exit 2; }

case "$CMD" in
  *"rm -rf /"*|*"rm -rf ~"*|*"rm -rf \$HOME"*|*"rm -rf ."*|*"rm -rf *"*) deny "recursive delete of a broad path" ;;
esac
printf '%s' "$CMD" | grep -Eq '(^|[;&|[:space:]])git[[:space:]]+push[[:space:]].*(--force([[:space:]]|$)|-f([[:space:]]|$))' && deny "force push"
printf '%s' "$CMD" | grep -Eq '(^|[;&|[:space:]])git[[:space:]]+(reset[[:space:]]+--hard|clean[[:space:]]+-[a-zA-Z]*f|checkout[[:space:]]+--[[:space:]]+\.|branch[[:space:]]+-D)' && deny "history/worktree-destroying git command"
printf '%s' "$CMD" | grep -Eq '(^|[;&|[:space:]])(git[[:space:]]+commit|git[[:space:]]+push)[^|;&]*--no-verify' && deny "--no-verify skips the project hooks"
printf '%s' "$CMD" | grep -Eq '(^|[;&|[:space:]])cargo[[:space:]]+clean([[:space:]]|$)' && deny "cargo clean forces a full rebuild; delete a specific target dir instead"
printf '%s' "$CMD" | grep -Eq 'curl[^|]*\|[[:space:]]*(ba)?sh|wget[^|]*\|[[:space:]]*(ba)?sh' && deny "piping a download into a shell"
printf '%s' "$CMD" | grep -Eq '(^|[;&|[:space:]])(regsvr32|systemextensionsctl|modprobe|rmmod|launchctl[[:space:]]+(un)?load)([[:space:]]|$)' && deny "driver/system-extension registration must be done by the user"
exit 0
