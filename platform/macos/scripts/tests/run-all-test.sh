#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests for run-all.sh, the runner CI uses for every `*-test.sh` here.
#
# Builds fixture directories of tiny test scripts under a temporary
# directory and runs the runner on each: one with a failing script, a
# script without the execute bit and a passing script named last; an
# empty one; one with a single passing script; one with a passing script
# and a script that has a CI step of its own; and the cases of scripts
# that run at the same time, which meet through named pipes the test
# makes. Nothing is fetched; nothing sleeps or reads the clock.
#
# Some cases cannot return on a wrong runner: a runner that runs the
# scripts one after another blocks in `scripts_run_side_by_side`; one
# that does not start its scripts blocks the interrupt case; one that
# catches TERM and keeps running blocks the interrupt case's `wait`; and
# one that prints no group line before all its scripts have ended (or
# none at all) blocks the failing-first case's first read. Such
# a regression shows in CI as the step's time limit, not as a FAIL line.
#
# usage: scripts/tests/run-all-test.sh
# Prints "ok" or "FAIL" per case; exits 1 if any case failed.

set -euo pipefail

runner=$(cd "$(dirname "$0")" && pwd)/run-all.sh
tmp=$(mktemp -d "${TMPDIR:-/tmp}/run-all-test.XXXXXX")
runner_pid=""
fixture_pid=""
# Ends what the background cases started if it is still there (a case
# went wrong), then removes the test's directory.
cleanup() {
    local p
    for p in $runner_pid $fixture_pid; do
        if kill -0 "$p" 2>/dev/null; then kill "$p" 2>/dev/null || true; fi
    done
    rm -r "$tmp"
}
trap cleanup EXIT

failures=0
check() { # description, then a command that must succeed
    local what=$1
    shift
    if "$@"; then
        echo "ok   $what"
    else
        echo "FAIL $what"
        failures=$((failures + 1))
    fi
}

# Runs the runner on $1 with a line waiting on its standard input (a test
# script that reads it would print it); sets $out and $status.
run_on() {
    status=0
    out=$("$runner" "$1" 2>&1 <<<"stdin-leaked") || status=$?
}

absent() { ! grep -q -F -- "$1" <<<"$2"; }
gone() { ! kill -0 "$1" 2>/dev/null; }
errors() { printf '%s\n' "$out" | grep '^::error::' || true; }
line_of() { printf '%s\n' "$out" | grep -n -F -x -- "$1" | head -n 1 | cut -d: -f1 || true; }
# The lines between `::group::$1` and the next `::endgroup::`.
group_of() { printf '%s\n' "$out" | awk -v g="::group::$1" '$0 == g { on = 1; next } on && $0 == "::endgroup::" { exit } on'; }
# Writes the fixture script $1 from the lines that follow, mode 755.
fixture() {
    local file=$1
    shift
    printf '%s\n' '#!/bin/sh' "$@" >"$file"
    chmod 755 "$file"
}

mixed=$tmp/mixed
mkdir "$mixed"
printf '#!/bin/sh\nexit 3\n' >"$mixed/aa-fails-test.sh"
printf '#!/bin/sh\nexit 0\n' >"$mixed/bb-mode644-test.sh"
# shellcheck disable=SC2016  # expands in the fixture script, not here
printf '#!/bin/sh\nread -r line || true\necho "read:${line:-}"\necho zz-marker\n' >"$mixed/zz-passes-test.sh"
chmod 755 "$mixed/aa-fails-test.sh" "$mixed/zz-passes-test.sh"
chmod 644 "$mixed/bb-mode644-test.sh"

run_on "$mixed"
check "a failure fails the run" test "$status" -ne 0
group=$(line_of "::group::$mixed/aa-fails-test.sh")
marker=$(line_of "zz-marker")
check "the script after a failure still runs" test -n "$group" -a -n "$marker"
check "it runs after the failing one" test "${marker:-0}" -gt "${group:-0}"
check "exactly two error lines" test "$(errors | wc -l | tr -d ' ')" -eq 2
check "the failing script is named with its status" \
    grep -q -F -x "::error::$mixed/aa-fails-test.sh failed (exit 3)" <<<"$(errors)"
check "the script without the execute bit is named" \
    grep -q -F -x "::error::$mixed/bb-mode644-test.sh failed (exit 126)" <<<"$(errors)"
check "the passing script is not named" absent zz-passes-test.sh "$(errors)"
check "the count line" grep -q -F -x "ran 3 test script(s)" <<<"$out"
check "no script reads the runner's standard input" absent stdin-leaked "$out"
# a_script_gets_no_standard_input
check "a script reads nothing from its standard input" \
    grep -q -F -x "read:" <<<"$(group_of "$mixed/zz-passes-test.sh")"

empty=$tmp/empty
mkdir "$empty"
run_on "$empty"
check "an empty directory fails the run" test "$status" -ne 0
check "an empty directory gives one error line" test "$(errors | wc -l | tr -d ' ')" -eq 1

passing=$tmp/passing
mkdir "$passing"
printf '#!/bin/sh\nexit 0\n' >"$passing/only-test.sh"
chmod 755 "$passing/only-test.sh"
run_on "$passing"
check "one passing script passes the run" test "$status" -eq 0
check "one passing script gives no error line" test -z "$(errors)"

# a_script_with_its_own_step_is_skipped_and_not_counted
own=$tmp/own-step
mkdir "$own"
printf '#!/bin/sh\nexit 0\n' >"$own/a-test.sh"
printf '#!/bin/sh\necho own-step-ran\nexit 64\n' >"$own/extension-symbols-test.sh"
chmod 755 "$own/a-test.sh" "$own/extension-symbols-test.sh"
run_on "$own"
check "a script with its own step: the run passes" test "$status" -eq 0
check "a script with its own step: not counted" grep -q -F -x "ran 1 test script(s)" <<<"$out"
check "a script with its own step: not executed" absent own-step-ran "$out"
check "a script with its own step: a line says it was skipped" \
    grep -q -F -x "skipped $own/extension-symbols-test.sh: it needs an argument and has a CI step of its own" <<<"$out"

# the_skip_line_stands_between_its_neighbours
between=$tmp/between
mkdir "$between"
fixture "$between/aa-test.sh" 'exit 0'
fixture "$between/extension-symbols-test.sh" 'exit 64'
fixture "$between/zz-test.sh" 'exit 0'
run_on "$between"
skip=$(line_of "skipped $between/extension-symbols-test.sh: it needs an argument and has a CI step of its own")
aa_group=$(line_of "::group::$between/aa-test.sh")
zz_group=$(line_of "::group::$between/zz-test.sh")
check "the skip line stands after the script before it" test "${skip:-0}" -gt "${aa_group:-0}" -a -n "$aa_group"
check "the skip line stands before the script after it" test "${skip:-0}" -lt "${zz_group:-0}" -a -n "$skip"

# scripts_run_side_by_side: each open of the named pipe blocks until its
# other end is opened, so aa and bb end only if they run at the same
# time. A runner that runs them one after another never returns here (in
# CI: the step's time limit).
side=$tmp/side
mkdir "$side"
mkfifo "$side/meet"
fixture "$side/aa-test.sh" 'echo a1' "echo x >'$side/meet'" 'echo a2'
fixture "$side/bb-test.sh" 'echo b1' "read -r _ <'$side/meet'"
run_on "$side"
check "side by side: the run passes" test "$status" -eq 0
check "side by side: aa's group holds its output whole" test "$(group_of "$side/aa-test.sh")" = "$(printf 'a1\na2')"
check "side by side: bb's group holds its output whole" test "$(group_of "$side/bb-test.sh")" = "b1"
aa_group=$(line_of "::group::$side/aa-test.sh")
bb_group=$(line_of "::group::$side/bb-test.sh")
check "side by side: the groups stand in name order" test -n "$aa_group" -a "${aa_group:-0}" -lt "${bb_group:-0}"

# a_script_that_fails_first_is_reported_after_one_that_ends_later: bb
# fails at once; aa cannot end before the test lets it, so the test sees
# the runner's first group line while aa still runs. A runner that
# reports scripts as they end (also one that polls) prints bb's group
# first. Who opens what, when:
# - The runner's output goes to the named pipe `out`: the runner's open
#   for writing and the test's `exec 4<` each block until the other comes,
#   in either order.
# - aa opens `release` for reading as it starts and blocks there. Only
#   after the first group line does the test open `release` read-write
#   (that open never blocks) and write one line, which aa then reads. aa
#   is usually already blocked in its open of the pipe by then; that open
#   and the write release it (checked by running on macOS: a reader
#   blocked first is released by a later read-write open and write). The
#   test keeps that descriptor until the runner's output has ended, so the
#   line is there whenever aa opens the pipe and a runner that never
#   starts aa does not hang the test either.
# A runner that prints no group line and does not exit hangs the first
# read (in CI: the step's time limit).
order=$tmp/order
mkdir "$order"
mkfifo "$order/release" "$order/out"
fixture "$order/aa-test.sh" "read -r _ <'$order/release'" 'echo late-marker'
fixture "$order/bb-test.sh" 'exit 3'
"$runner" "$order" </dev/null >"$order/out" 2>&1 &
runner_pid=$!
exec 4<"$order/out"
out=""
first_group=""
while IFS= read -r line <&4; do
    out="$out$line"$'\n'
    case $line in ::group::*) first_group=$line; break ;; esac
done
exec 5<>"$order/release"
echo release >&5
while IFS= read -r line <&4; do out="$out$line"$'\n'; done
exec 4<&- 5>&-
status=0
wait "$runner_pid" || status=$?
runner_pid=""
check "failing first: the run fails" test "$status" -ne 0
check "failing first: the first group is the script that still ran" \
    test "$first_group" = "::group::$order/aa-test.sh"
check "failing first: the later script's group holds its output" \
    grep -q -F -x late-marker <<<"$(group_of "$order/aa-test.sh")"
aa_group=$(line_of "::group::$order/aa-test.sh")
bb_group=$(line_of "::group::$order/bb-test.sh")
check "failing first: the failed script's group comes after" \
    test -n "$aa_group" -a "${aa_group:-0}" -lt "${bb_group:-0}"
check "failing first: one error line, for the failed script" \
    test "$(errors)" = "::error::$order/bb-test.sh failed (exit 3)"

# an_interrupted_runner_ends_its_scripts_and_leaves_no_directory: aa
# writes its pid, says it is ready, and then its shell blocks opening a
# pipe nobody opens (it starts no tool that could outlive it). TERM, never
# INT: a background job of this non-interactive shell ignores INT. If aa
# never starts, the read of `ready` does not return (the step's limit).
stop=$tmp/interrupt
runner_tmp=$tmp/interrupt-tmp
mkdir "$stop" "$runner_tmp"
mkfifo "$stop/ready" "$stop/never"
fixture "$stop/aa-test.sh" "echo \$\$ >'$stop/pid'" "echo x >'$stop/ready'" "read -r _ <'$stop/never'"
TMPDIR=$runner_tmp "$runner" "$stop" </dev/null >"$stop/out" 2>&1 &
runner_pid=$!
read -r _ <"$stop/ready"
fixture_pid=$(cat "$stop/pid")
check "interrupt: the runner's directory is under the given TMPDIR" test -n "$(ls -A "$runner_tmp")"
kill -TERM "$runner_pid"
status=0
wait "$runner_pid" || status=$?
# The runner reaped the fixture before it exited, so its pid is free; a
# reuse of that number in this instant is possible in theory only.
check "interrupt: the script was ended" gone "$fixture_pid"
check "interrupt: the runner left no directory" test -z "$(ls -A "$runner_tmp")"
# 143 alone proves nothing: a runner with no handler dies of TERM with it
# too. The two checks above carry the case.
check "interrupt: the runner's status is TERM's" test "$status" -eq 143

if [ "$failures" -ne 0 ]; then
    echo "$failures case(s) failed"
    exit 1
fi
echo "all cases passed"
