#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Tests for scripts/ci_changes.sh: the path check on throwaway repositories,
# the ci-ok decision on sample `needs` documents, and a guard that ci-ok's
# `needs` in ci.yml lists every other job of the workflow.
# Run: bash scripts/test_ci_changes.sh (needs git and jq).
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
script="$root/scripts/ci_changes.sh"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failures=0

pass() { printf 'ok   %s\n' "$1"; }
fail() { printf 'FAIL %s\n' "$1"; failures=$((failures + 1)); }

g() { git -c user.name=ci -c user.email=ci@example.invalid "$@"; }

# A fresh repository with one commit holding a file of every kind the cases
# touch; prints its path.
new_repo() {
  local r
  r=$(mktemp -d "$work/repo.XXXXXX")
  (
    cd "$r"
    g init -q
    mkdir -p docs .claude/rules crates/a/src models/yunet platform/macos
    for f in docs/a.md .claude/rules/r.md README.md crates/a/src/lib.rs \
      models/yunet/MODEL_CARD.md platform/macos/README.md; do
      echo base >"$f"
    done
    g add -A
    g commit -qm base
  )
  printf '%s\n' "$r"
}

# check NAME EXPECTED REPO [BASE HEAD]: runs the path check on the repository.
check() {
  local name=$1 expected=$2 repo=$3 base=${4-HEAD^1} head=${5-HEAD} got
  got=$(cd "$repo" && bash "$script" "$base" "$head" 2>/dev/null) || true
  if [[ $got == "code=$expected" ]]; then pass "$name"; else fail "$name: expected code=$expected, got '$got'"; fi
}

# case_commit NAME EXPECTED COMMANDS: applies COMMANDS in a fresh repository,
# commits, and checks HEAD^1..HEAD.
case_commit() {
  local name=$1 expected=$2 cmds=$3 r
  r=$(new_repo)
  if ! (cd "$r" && eval "$cmds" && g add -A && g commit -q --allow-empty -m change); then
    fail "$name: setup failed"
    return
  fi
  check "$name" "$expected" "$r"
}

case_commit 'docs edit' false 'echo x >>docs/a.md'
case_commit 'rule edit' false 'echo x >>.claude/rules/r.md'
case_commit 'root README edit' false 'echo x >>README.md'
case_commit 'new md under reports/ and research_notes/' false \
  'mkdir reports research_notes && echo x >reports/r.md && echo x >research_notes/n.md'
case_commit 'nested md under docs/' false 'mkdir -p docs/adr && echo x >docs/adr/0001.md'
case_commit 'deleted md under docs/' false 'git rm -q docs/a.md'
case_commit 'md moved within docs/' false 'git mv docs/a.md docs/b.md'
case_commit 'path with a space' false 'echo x >"docs/a b.md"'
case_commit 'path with a newline' false "echo x >\$'docs/a\\nb.md'"
case_commit 'path starting with a colon' false "echo x >':notes.md'"
case_commit 'docs/x.rs' true 'echo x >docs/x.rs'
case_commit 'rename lib.rs into docs/' true 'git mv crates/a/src/lib.rs docs/lib.rs'
case_commit 'symlink under docs/' true 'ln -s a.md docs/link.md'
case_commit 'md turned into a symlink' true 'rm docs/a.md && ln -s ../README.md docs/a.md'
case_commit 'executable md' true 'chmod +x docs/a.md'
case_commit 'submodule entry under docs/' true \
  'git init -q docs/sub.md && g -C docs/sub.md commit -q --allow-empty -m sub && git config advice.addEmbeddedRepo false'
case_commit 'model card' true 'echo x >>models/yunet/MODEL_CARD.md'
case_commit 'platform README' true 'echo x >>platform/macos/README.md'
case_commit 'mixed change' true 'echo x >>docs/a.md && echo x >>crates/a/src/lib.rs'
case_commit 'newline path ending in .rs' true "echo x >\$'docs/a.md\\nb.rs'"
case_commit 'empty diff' true ':'
case_commit '.claude/rulesx/a.md' true 'mkdir .claude/rulesx && echo x >.claude/rulesx/a.md'
case_commit 'docsx/a.md' true 'mkdir docsx && echo x >docsx/a.md'
case_commit 'deleted executable md' true \
  'chmod +x docs/a.md && g add -A && g commit -qm exec && git rm -q docs/a.md'
# GitHub's merge ref: first parent the base branch (here with a code change),
# second the pull request (docs only). HEAD^1..HEAD is the pull request's part.
r=$(new_repo)
if (cd "$r" && git checkout -q -b pr && echo x >>docs/a.md && g commit -qam docs &&
  git checkout -q - && echo x >>crates/a/src/lib.rs && g commit -qam code &&
  g merge -q --no-ff -m merge pr); then
  check 'merge commit, docs on the pull request side' false "$r"
else
  fail 'merge commit, docs on the pull request side: setup failed'
fi
r=$(new_repo)
check 'bad revision' true "$r" no-such-revision HEAD
check 'missing arguments' true "$r" HEAD ''

# ci-ok decision. Every job of ci.yml except ci-ok, with one result each.
needs() { # needs CODE RESULT [JOB=RESULT ...]: all jobs RESULT, overrides after
  local code=$1 result=$2 doc
  shift 2
  doc=$(jq -n --arg r "$result" --arg c "$code" '
    ["changes","fmt","clippy","test","deny","actionlint","model-licenses",
     "macos-extension","windows-dshow","windows-dshow-format"]
    | map({key: ., value: {result: $r, outputs: {}}}) | from_entries
    | .changes.outputs = (if $c == "" then {} else {code: $c} end)')
  for kv in "$@"; do
    doc=$(jq --arg k "${kv%%=*}" --arg v "${kv#*=}" '.[$k].result = $v' <<<"$doc")
  done
  printf '%s\n' "$doc"
}
skip5=(clippy=skipped test=skipped macos-extension=skipped windows-dshow=skipped windows-dshow-format=skipped)

decide() { # decide NAME EXPECTED(pass|fail) NEEDS_JSON
  local got=fail
  if NEEDS=$3 bash "$script" --ci-ok >/dev/null 2>&1; then got=pass; fi
  if [[ $got == "$2" ]]; then pass "ci-ok: $1"; else fail "ci-ok: $1: expected $2, got $got"; fi
}

decide 'all success' pass "$(needs true success)"
decide 'all success, text only' pass "$(needs false success)"
decide 'one failure' fail "$(needs true success test=failure)"
decide 'one cancelled' fail "$(needs true success clippy=cancelled)"
decide 'cancelled with code=false' fail "$(needs false success "${skip5[@]}" windows-dshow=cancelled)"
decide 'dependants skipped, code=false' pass "$(needs false success "${skip5[@]}")"
decide 'dependants skipped, code=true' fail "$(needs true success "${skip5[@]}")"
decide 'changes failed, dependants skipped' fail "$(needs '' success changes=failure "${skip5[@]}")"
decide 'always-run job skipped, code=false' fail "$(needs false success "${skip5[@]}" fmt=skipped)"
decide 'empty needs' fail '{}'
decide 'changes missing, all success' fail "$(needs true success | jq 'del(.changes)')"
decide 'a skippable job missing, all success' fail "$(needs true success | jq 'del(.["windows-dshow"])')"
decide 'needs not JSON' fail 'not json'

# Guards over ci.yml: ci-ok's `needs` names every other job, and the jobs
# whose `needs` names `changes` are exactly the script's SKIPPABLE list. A
# line scan, not a YAML parser: PyYAML is not in Python's standard library
# and could not be confirmed on the runner image, so the scan is strict. A
# job is a line indented two spaces under `jobs:`, its key bare or quoted
# and nothing but a comment after the colon; a job's `needs` is one line,
# four spaces in, a name or a flow list. Anything else fails the guard.
ci="$root/.github/workflows/ci.yml"
scan_jobs() { # prints "job KEY", "needs KEY NAME...", or "bad LINE"
  awk '
    /^jobs:/ { j = 1; next }
    /^[^ #]/ { j = 0 }
    !j { next }
    /^  [^ #]/ {
      k = substr($0, 3)
      if (match(k, /^"[^"]*"/) || match(k, /^\047[^\047]*\047/)) { key = substr(k, 2, RLENGTH - 2) }
      else if (match(k, /^[A-Za-z0-9_-]+/)) { key = substr(k, 1, RLENGTH) }
      else { print "bad", $0; next }
      if (substr(k, RLENGTH + 1) !~ /^[ \t]*:[ \t]*(#.*)?$/) { print "bad", $0; next }
      job = key; print "job", key; next
    }
    /^    needs:/ {
      n = substr($0, 11); sub(/[ \t]*#.*/, "", n); gsub(/[][ \t"\047]/, "", n); gsub(/,/, " ", n)
      if (n == "") print "bad", $0; else print "needs", job, n
    }' "$1"
}
needs_guard() { # needs_guard CI_YML SCRIPT: status 0 when both guards hold
  local scan bad keys listed dependants skippable
  scan=$(scan_jobs "$1")
  bad=$(grep '^bad ' <<<"$scan" || true)
  keys=$(awk '$1 == "job" && $2 != "ci-ok" {print $2}' <<<"$scan" | sort)
  listed=$(awk '$1 == "needs" && $2 == "ci-ok" {for (i = 3; i <= NF; i++) print $i}' <<<"$scan" | sort)
  dependants=$(awk '$1 == "needs" && $2 != "ci-ok" {for (i = 3; i <= NF; i++) if ($i == "changes") print $2}' <<<"$scan" | sort)
  skippable=$(sed -n "s/^readonly SKIPPABLE='\(.*\)'\$/\1/p" "$2" | jq -r '.[]' | sort)
  if [[ -z $bad && -n $keys && $keys == "$listed" && -n $skippable && $skippable == "$dependants" ]]; then return; fi
  echo "unparsed [$bad] jobs [$(echo $keys)] ci-ok needs [$(echo $listed)]" \
    "needs changes [$(echo $dependants)] SKIPPABLE [$(echo $skippable)]"
  return 1
}
if msg=$(needs_guard "$ci" "$script"); then pass "ci.yml guards hold"; else fail "ci.yml guards hold: $msg"; fi
# Job keys the guard must see although ci-ok's needs misses them.
for extra in $'  newjob: # later\n    runs-on: ubuntu-24.04' $'  "newjob":\n    runs-on: ubuntu-24.04' \
  '  newjob: {runs-on: ubuntu-24.04, steps: [{run: "true"}]}'; do
  printf '%s\n' "$extra" | cat "$ci" - >"$work/ci.yml"
  if needs_guard "$work/ci.yml" "$script" >/dev/null; then fail "guard rejects '$extra'"; else pass "guard rejects '$extra'"; fi
done
# A dependant that no longer needs `changes` while SKIPPABLE still names it.
perl -0pe 's/(name: clang-format[^\n]*\n)    needs: changes\n/$1/' "$ci" >"$work/ci.yml"
if cmp -s "$ci" "$work/ci.yml"; then
  fail "guard rejects a SKIPPABLE mismatch: the fixture did not change"
elif needs_guard "$work/ci.yml" "$script" >/dev/null; then
  fail "guard rejects a SKIPPABLE mismatch"
else
  pass "guard rejects a SKIPPABLE mismatch"
fi

if ((failures)); then
  echo "$failures failed"
  exit 1
fi
echo "all passed"
