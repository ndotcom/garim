#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# CI's two decisions (.github/workflows/ci.yml); tests in
# scripts/test_ci_changes.sh.
#
# ci_changes.sh BASE HEAD
#   Prints `code=false` when the diff is text only, so the heavy jobs may
#   skip: at least one entry, and every entry a regular non-executable file
#   (old and new mode 100644 or 000000) whose path ends in `.md` and lies at
#   the repository root or under docs/, reports/, research_notes/ or
#   .claude/rules/. Prints `code=true` otherwise and on any error. Renames
#   are split into a deletion and an addition (--no-renames), so a file moved
#   into docs/ still counts its old path.
#
# ci_changes.sh --ci-ok
#   Exits 0 when the `needs` JSON in $NEEDS (`toJson(needs)` of the ci-ok
#   job) is green: every result `success`; or `changes` succeeded with
#   code=false and the only skipped jobs are the five that skip on purpose.
#   `failure` and `cancelled` always fail.
set -euo pipefail

# Reads `git diff --raw -z` (records: ":old new sha sha status" NUL path NUL)
# on stdin; status 0 only when it is non-empty and every entry is text.
text_only() {
  local meta path old new n=0
  while IFS= read -r -d '' meta; do
    IFS= read -r -d '' path || return 1
    [[ $meta == :* ]] || return 1
    read -r old new _ <<<"${meta#:}"
    [[ $old == 100644 || $old == 000000 ]] || return 1
    [[ $new == 100644 || $new == 000000 ]] || return 1
    case $path in
      docs/*.md | reports/*.md | research_notes/*.md | .claude/rules/*.md) ;;
      */*) return 1 ;;
      *.md) ;;
      *) return 1 ;;
    esac
    n=$((n + 1))
  done
  ((n > 0))
}

# The jobs that `needs: changes` and skip when code=false; the keys in ci.yml.
readonly SKIPPABLE='["clippy","test","macos-extension","windows-dshow","windows-dshow-format"]'

if [[ ${1-} == --ci-ok ]]; then
  jq . <<<"$NEEDS"
  # NEEDS must hold `changes` and the five; that it holds every job of
  # ci.yml is the guard's job in scripts/test_ci_changes.sh.
  jq -e --argjson skippable "$SKIPPABLE" '
    . as $needs
    | has("changes") and all($skippable[]; . as $k | $needs | has($k)) and (
      all(.[]; .result == "success")
      or (.changes.result == "success" and .changes.outputs.code == "false"
          and all(to_entries[];
                  .value.result == "success"
                  or (.value.result == "skipped" and (.key as $k | $skippable | index($k) != null)))))
  ' <<<"$NEEDS" >/dev/null || { echo "::error::a job failed, was cancelled, or was skipped when it should have run"; exit 1; }
  exit 0
fi

if [[ $# -eq 2 ]] && git diff --no-renames --raw -z --end-of-options "$1" "$2" -- | text_only; then
  echo code=false
else
  echo code=true
fi
