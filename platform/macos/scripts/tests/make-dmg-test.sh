#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests for make-dmg.sh with the real hdiutil on a small fixture Garim.app
# (a directory with one text file; nothing of the product is built or run).
# Each image is attached read-only, without Finder, at a mount point under
# this test's temporary directory, and detached again. Two cases put a
# wrapper named hdiutil first on PATH: one that fails, and one that calls the
# real hdiutil and then creates the output file, as if another process had.
#
# usage: scripts/tests/make-dmg-test.sh     (macOS)
# Prints "ok" or "FAIL" per case; exits 1 if any case failed.

set -euo pipefail

scripts=$(cd "$(dirname "$0")/.." && pwd)
make_dmg=$scripts/make-dmg.sh
tmp=$(mktemp -d "${TMPDIR:-/tmp}/make-dmg-test.XXXXXX")
attached=()
cleanup() {
    local final=$? mount
    for mount in ${attached[@]+"${attached[@]}"}; do
        hdiutil detach "$mount" >/dev/null 2>&1 || hdiutil detach -force "$mount" >/dev/null 2>&1 || true
    done
    rm -r "$tmp" || true
    exit "$final"
}
trap cleanup EXIT

failures=0
# report <case> <ok 0|1> [detail]
report() {
    if (($2)); then
        echo "ok   $1"
    else
        echo "FAIL $1${3:+ ($3)}"
        failures=$((failures + 1))
    fi
}

app=$tmp/fixture/Garim.app
mkdir -p "$app/Contents/MacOS" "$tmp/out" "$tmp/stage" "$tmp/stubs"
printf 'fixture\n' >"$app/Contents/MacOS/Garim"

# run_make <output> [volume name]: make-dmg.sh with $tmp/stage as TMPDIR;
# $status and $out.
run_make() {
    status=0
    out=$(TMPDIR=$tmp/stage "$make_dmg" "$app" "$1" "${2-Garim Test}" 2>&1) || status=$?
}

# hdiutil's output is written to a file and read from there, never through
# a pipe: a helper process of hdiutil can keep a pipe open and the reader
# waiting (create-dmg L64 at a2b71d0fda6d0df2a86dc7f67082d4d73e84c59f).
#
# attach <image> <mount point>: attached read-only; $plist is hdiutil's answer.
attach() {
    mkdir "$2"
    hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$2" -plist "$1" >"$tmp/attach.plist"
    attached+=("$2")
    plist=$(cat "$tmp/attach.plist")
}

stage_is_empty() { [[ -z $(find "$tmp/stage" -mindepth 1 -maxdepth 1) ]]; }

# ---- a good image ----------------------------------------------------------

image=$tmp/out/Garim.dmg
run_make "$image" "Garim 0.1.0"
[[ $status == 0 && -f $image ]] || {
    echo "FAIL make-dmg.sh did not make an image (status $status): $out"
    exit 1
}

ok=0
hdiutil imageinfo -plist "$image" >"$tmp/imageinfo.plist"
format=$(plutil -extract Format raw -o - "$tmp/imageinfo.plist")
attach "$image" "$tmp/mnt"
hdiutil verify "$image" >/dev/null 2>&1 && [[ $format == UDZO && $plist == *"<string>Apple_HFS</string>"* ]] && ok=1
report the_image_verifies_is_udzo_and_hfs_plus $ok "format $format"

entries=$(find "$tmp/mnt" -mindepth 1 -maxdepth 1 ! -name '.*' -exec basename {} \; | sort | tr '\n' ' ')
# Hidden entries hdiutil itself adds are printed, not asserted (which ones
# depends on the macOS release).
echo "     hidden entries on the volume: $(find "$tmp/mnt" -mindepth 1 -maxdepth 1 -name '.*' -exec basename {} \; | sort | tr '\n' ' ')"
ok=0
[[ $entries == "Applications Garim.app " && -L $tmp/mnt/Applications &&
    $(readlink "$tmp/mnt/Applications") == /Applications &&
    $(cat "$tmp/mnt/Garim.app/Contents/MacOS/Garim") == fixture ]] && ok=1
report the_volume_holds_the_app_and_the_link_only $ok "entries: $entries"

name=""
for index in 0 1 2 3; do
    entry=$(plutil -extract "system-entities.$index" xml1 -o - - <<<"$plist" 2>/dev/null) || break
    if [[ $entry == *"<key>mount-point</key>"* ]]; then
        device=$(plutil -extract dev-entry raw -o - - <<<"$entry")
        name=$(diskutil info -plist "$device" | plutil -extract VolumeName raw -o - -)
    fi
done
ok=0
[[ $name == "Garim 0.1.0" ]] && ok=1
report the_volume_is_named_as_given $ok "name '$name'"
hdiutil detach "$tmp/mnt" >/dev/null
attached=()

ok=0
stage_is_empty && ok=1
report no_staging_folder_is_left_after_success $ok "$(ls -A "$tmp/stage")"

# ---- refusals --------------------------------------------------------------

ok=1
printf 'old\n' >"$tmp/out/existing.dmg"
run_make "$tmp/out/existing.dmg"
[[ $status == 64 && $(cat "$tmp/out/existing.dmg") == old ]] || ok=0
ln -s "$tmp/out/nowhere.dmg" "$tmp/out/dangling.dmg"
run_make "$tmp/out/dangling.dmg"
[[ $status == 64 && -L $tmp/out/dangling.dmg && ! -e $tmp/out/nowhere.dmg ]] || ok=0
report an_existing_output_is_refused_and_left_untouched $ok "status $status: $out"

ok=1
mkdir -p "$tmp/other/Other.app/Contents" "$tmp/other/Garim.app"
for input in "$tmp/other/Other.app" "$tmp/other/Garim.app" "$tmp/other/missing/Garim.app"; do
    status=0
    out=$(TMPDIR=$tmp/stage "$make_dmg" "$input" "$tmp/out/input.dmg" "Garim Test" 2>&1) || status=$?
    [[ $status == 64 && ! -e $tmp/out/input.dmg ]] || ok=0
done
report an_input_that_is_not_a_garim_app_is_refused $ok "status $status: $out"

ok=1
for output in "$tmp/out/image.img" "$tmp/missing/image.dmg"; do
    run_make "$output"
    [[ $status == 64 && ! -e $output ]] || ok=0
done
for volume in "" " Garim" "Garim/0.1" "-Garim" $'Garim\n0.1'; do
    run_make "$tmp/out/volume.dmg" "$volume"
    [[ $status == 64 && ! -e $tmp/out/volume.dmg ]] || ok=0
done
status=0
TMPDIR=$tmp/stage "$make_dmg" "$app" "$tmp/out/two.dmg" >/dev/null 2>&1 || status=$?
[[ $status == 64 && ! -e $tmp/out/two.dmg ]] || ok=0
report an_unusable_output_volume_name_or_argument_count_is_refused $ok "status $status: $out"

# ---- with a wrapper for hdiutil ---------------------------------------------

real_hdiutil=$(command -v hdiutil)
cat >"$tmp/stubs/hdiutil" <<EOF
#!/bin/bash
# make-dmg-test.sh's wrapper: fails, or runs the real hdiutil and then
# creates \$APPEAR_AT (as another process would) after "verify".
[[ \${HDIUTIL_FAILS:-} != 1 ]] || { echo "hdiutil: fixture failure" >&2; exit 1; }
# A "create" answers "Resource busy" (hdiutil's text on hosted runners) for
# as many runs as \$BUSY_FILE has lines left, removing one each time.
if [[ \$1 == create && -s \${BUSY_FILE:-/nonexistent} ]]; then
    sed -i '' 1d "\$BUSY_FILE"
    echo "hdiutil: create failed - Resource busy" >&2
    exit 1
fi
"$real_hdiutil" "\$@" || exit
if [[ \$1 == verify && -n \${APPEAR_AT:-} ]]; then printf 'appeared\n' >"\$APPEAR_AT"; fi
# A "create" that leaves a child holding its standard output open for 40 s,
# as a helper of hdiutil can; its pid goes to \$HOLD_PIDFILE.
if [[ \$1 == create && -n \${HOLD_PIDFILE:-} ]]; then
    /bin/sleep 40 &
    echo \$! >"\$HOLD_PIDFILE"
fi
EOF
chmod +x "$tmp/stubs/hdiutil"
# A stand-in for sleep that records its argument and waits for nothing.
cat >"$tmp/stubs/sleep" <<'EOF'
#!/bin/bash
echo "sleep $*" >>"$SLEEP_LOG"
EOF
chmod +x "$tmp/stubs/sleep"

# busy_make <case> <busy runs>: make-dmg.sh with "create" busy that often.
busy_make() {
    local i
    : >"$tmp/busy"
    for ((i = 0; i < $2; i++)); do echo busy >>"$tmp/busy"; done
    : >"$tmp/sleeps"
    status=0
    out=$(PATH="$tmp/stubs:$PATH" BUSY_FILE=$tmp/busy SLEEP_LOG=$tmp/sleeps TMPDIR=$tmp/stage \
        "$make_dmg" "$app" "$tmp/out/$1.dmg" "Garim Test" 2>&1) || status=$?
    sleeps=$(tr '\n' ' ' <"$tmp/sleeps")
}

busy_make busy-twice 2
ok=0
[[ $status == 0 && -f $tmp/out/busy-twice.dmg && $sleeps == "sleep 2 sleep 4 " &&
    $out == *"Resource busy (attempt 1 of 4)"* && $out == *"Resource busy (attempt 2 of 4)"* ]] && stage_is_empty && ok=1
report a_busy_hdiutil_create_is_tried_again $ok "status $status, sleeps '$sleeps': $out"

busy_make busy-always 10
ok=0
[[ $status == 1 && ! -e $tmp/out/busy-always.dmg && $sleeps == "sleep 2 sleep 4 sleep 8 " &&
    $(grep -c 'create failed - Resource busy' <<<"$out") == 4 && $out == *"hdiutil create failed"* ]] &&
    stage_is_empty && ok=1
report a_create_that_stays_busy_fails_after_four_attempts $ok "status $status, sleeps '$sleeps': $out"

status=0
out=$(PATH="$tmp/stubs:$PATH" HDIUTIL_FAILS=1 TMPDIR=$tmp/stage \
    "$make_dmg" "$app" "$tmp/out/failing.dmg" "Garim Test" 2>&1) || status=$?
ok=0
[[ $status == 1 && ! -e $tmp/out/failing.dmg ]] && stage_is_empty && ok=1
report a_failing_hdiutil_leaves_no_output_and_no_staging $ok "status $status: $out"

status=0
out=$(PATH="$tmp/stubs:$PATH" APPEAR_AT=$tmp/out/raced.dmg TMPDIR=$tmp/stage \
    "$make_dmg" "$app" "$tmp/out/raced.dmg" "Garim Test" 2>&1) || status=$?
ok=0
[[ $status == 1 && $(cat "$tmp/out/raced.dmg") == appeared && $out == *"appeared during the run"* ]] &&
    stage_is_empty && ok=1
report an_output_that_appears_during_the_run_is_not_overwritten $ok "status $status: $out"

started=$SECONDS
status=0
out=$(PATH="$tmp/stubs:$PATH" HOLD_PIDFILE=$tmp/hold.pid TMPDIR=$tmp/stage \
    "$make_dmg" "$app" "$tmp/out/held.dmg" "Garim Test" 2>&1) || status=$?
elapsed=$((SECONDS - started))
[[ ! -s $tmp/hold.pid ]] || kill "$(cat "$tmp/hold.pid")" 2>/dev/null || true
ok=0
[[ $status == 0 && -f $tmp/out/held.dmg && $elapsed -lt 30 ]] && ok=1
report hdiutil_create_output_is_not_read_through_a_pipe $ok "status $status after ${elapsed} s: $out"

ok=0
hdiutil info >"$tmp/info.txt"
[[ $(cat "$tmp/info.txt") != *"$tmp"* ]] && ok=1
report no_volume_of_the_test_stays_attached $ok

if ((failures)); then
    echo "$failures case(s) failed"
    exit 1
fi
echo "all cases passed"
