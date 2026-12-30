#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# The built camera extension links nothing of the spike's feeder picture,
# block code, counters, delay statistics or test picture: none of their
# Swift symbols appears among the binary's demangled symbol names. The
# library holds one object file per source file and the linker takes an
# object only when the extension references something in it, so a name
# here means the extension still uses that code.
#
# The control comes first: the committed list of mangled names of the
# extension of a Release `build.sh 1` at 22111dd, before the spike's code
# left it (fixtures/extension-symbols-main.txt, `nm -j`), must fail through
# the same demangling step, so a check that has stopped finding anything
# does not pass unnoticed.
#
# usage: scripts/tests/extension-symbols-test.sh <the extension's executable>
# (macOS with the command-line tools: nm, xcrun swift-demangle)
# Prints "ok" or "FAIL" per case; exits 1 if any case failed.

set -euo pipefail

if [[ $# -ne 1 ]]; then
    echo "usage: $0 <the extension's executable>" >&2
    exit 64
fi

fixture=$(cd "$(dirname "$0")" && pwd)/fixtures/extension-symbols-main.txt
pattern='TestPicture\.(FedPicture|BlockCode|Counters|DelayStats|TestPicture)([^A-Za-z0-9_]|$)'
failures=0

# check <mangled names>: prints the demangled names that match the
# pattern. Status 0 when none matches and at least one name is of the
# library (an empty or stripped list is not clean), 1 when the check
# fails, 2 when demangling or grep fails.
check() {
    local demangled hits status=0
    demangled=$(xcrun swift-demangle <<<"$1") || return 2
    hits=$(grep -E "$pattern" <<<"$demangled") || status=$?
    ((status <= 1)) || return 2
    if [[ -n $hits ]]; then
        echo "$hits"
        return 1
    fi
    if ! grep -qF 'TestPicture.' <<<"$demangled"; then
        echo "no name of the TestPicture library at all: an empty or stripped list"
        return 1
    fi
}

# verdict <name> <wanted status> [pattern...]: as check-bundle-fixture.sh's.
verdict() {
    local name=$1 want=$2 ok=1 p line
    shift 2
    [[ $status -eq $want ]] || ok=0
    for p in "$@"; do
        grep -qF -- "$p" <<<"$out" || ok=0
    done
    if ((ok)); then
        echo "ok   $name"
    else
        echo "FAIL $name (status $status, wanted $want)"
        [[ -z $out ]] || while IFS= read -r line; do printf '     | %s\n' "$line"; done <<<"$out"
        failures=$((failures + 1))
    fi
}

control=$(<"$fixture")

status=0
out=$(check "$control" 2>&1) || status=$?
verdict the_control_from_main_fails 1 TestPicture.FedPicture TestPicture.BlockCode \
    TestPicture.Counters TestPicture.DelayStats TestPicture.TestPicture

status=0
out=$(check "$(grep -F FramePolicy <<<"$control")" 2>&1) || status=$?
verdict a_list_of_framepolicy_symbols_passes 0

status=0
out=$(check "" 2>&1) || status=$?
verdict an_empty_list_fails 1 'an empty or stripped list'

# A failing nm ends the run here (set -e), never as a pass.
names=$(nm -j "$1")
status=0
out=$(check "$names" 2>&1) || status=$?
verdict the_extension_links_no_spike_leftover 0

if ((failures)); then
    echo "$failures case(s) failed"
    exit 1
fi
echo "all cases passed"
