#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests for run-all.sh, the runner CI uses for every `*-test.sh` here.
#
# Builds fixture directories of tiny test scripts under a temporary
# directory and runs the runner on each: one with a failing script, a
# script without the execute bit and a passing script named last; an
# empty one; one with a single passing script; one with a passing script
# and a script that has a CI step of its own. Nothing is fetched.
#
# usage: scripts/tests/run-all-test.sh
# Prints "ok" or "FAIL" per case; exits 1 if any case failed.

set -euo pipefail

runner=$(cd "$(dirname "$0")" && pwd)/run-all.sh
tmp=$(mktemp -d "${TMPDIR:-/tmp}/run-all-test.XXXXXX")
trap 'rm -r "$tmp"' EXIT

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
errors() { printf '%s\n' "$out" | grep '^::error::' || true; }
line_of() { printf '%s\n' "$out" | grep -n -F -x -- "$1" | head -n 1 | cut -d: -f1 || true; }

mixed=$tmp/mixed
mkdir "$mixed"
printf '#!/bin/sh\nexit 3\n' >"$mixed/aa-fails-test.sh"
printf '#!/bin/sh\nexit 0\n' >"$mixed/bb-mode644-test.sh"
# shellcheck disable=SC2016  # expands in the fixture script, not here
printf '#!/bin/sh\nread -r line || true\necho "${line:-}"\necho zz-marker\n' >"$mixed/zz-passes-test.sh"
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

if [ "$failures" -ne 0 ]; then
    echo "$failures case(s) failed"
    exit 1
fi
echo "all cases passed"
