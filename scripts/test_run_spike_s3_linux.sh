#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Checks the helpers of `scripts/run_spike_s3_linux.sh` that turn the
# example's output and the probe's log into readings (`wall_of`,
# `reading_before`, `example_between`, `reading_after`, `watch_readings`,
# `print_readings`), and the crash guard's decision on `core_pattern`
# (`guard_crash_reports`, with the guards it calls stubbed), and the guard
# that keeps the runner's own opens off Garim Camera
# (`guard_not_garim_camera`, on a temporary sysfs tree). They are taken
# out of the runner by name, so this file tests the runner's own text and
# nothing is copied. The fixtures are
# written from the format strings of
# `crates/garim-capture/examples/spike_s3.rs` (`step`, `Watching::tick`,
# `Watching::frame_seen`, `wait_for_device`, `error_line`) and of
# `scripts/camera_in_use_linux.sh` (`read_once`). Needs bash 5, awk and
# sed; no device, no root, no network.
#
#   test_run_spike_s3_linux.sh
#
# Exit status: 0 every check passed; 1 a check failed or a helper aborted.

set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd -P)
runner=$here/run_spike_s3_linux.sh
failed=0
tmp=$(mktemp -d)
on_exit() {
  local status=$?
  rm -r "$tmp"
  if [ "$status" != 0 ]; then
    echo "test_run_spike_s3_linux: FAILED (exit $status)" >&2
  fi
}
trap on_exit EXIT

bash -n "$runner"

for f in wall_of reading_before example_between reading_after watch_readings \
  print_readings guard_crash_reports guard_not_garim_camera; do
  # The program is built first, so no brace is parsed inside `"$(...)"`.
  program="/^$f() {/,/^}/p"
  eval "$(sed -n "$program" "$runner")"
  if ! declare -F "$f" >/dev/null; then
    echo "test_run_spike_s3_linux: the runner has no function $f" >&2
    exit 1
  fi
done

# `check <name> <expected> <actual>`
check() {
  if [ "$2" != "$3" ]; then
    printf 'FAIL %s\n--- expected\n%s\n--- got\n%s\n' "$1" "$2" "$3" >&2
    failed=1
  fi
}

# `probe <wall ms> <example>`: one reading of the probe, its scan 5 ms long.
probe() {
  printf 'wall_ms=%s\texample=%s\tothers=%s\tunreadable=%s\tend_ms=%s\n' \
    "$1" "$2" "" 0 "$(($1 + 5))"
}

# --- close typed twice, then open: two `start=close` lines in window 1 ----

cat >"$tmp/close.out" <<'EOF'
start=open wall_ms=1000
done=open micros=10000 wall_ms=1010
generation_change wall_ms=1100
start=close wall_ms=5000
done=close micros=200 wall_ms=5001
start=close wall_ms=5500
done=close micros=5 wall_ms=5500
start=open wall_ms=7000
done=open micros=10000 wall_ms=7010
generation_change wall_ms=7100
start=close wall_ms=9000
done=close micros=200 wall_ms=9002
EOF
{
  probe 1200 1
  probe 4900 1
  probe 6010 0
  probe 7200 1
  probe 8900 1
  probe 10003 0
  probe 11005 0
} >"$tmp/close.log"

check "wall_of first" 5000 "$(wall_of "$tmp/close.out" start=close)"
check "wall_of k-th" 7100 "$(wall_of "$tmp/close.out" generation_change 2)"
check "wall_of past the last" "" "$(wall_of "$tmp/close.out" generation_change 3)"
check "reading_before" "example=1 others= unreadable=0" "$(reading_before "$tmp/close.log" 6000)"
check "reading_before none" unknown "$(reading_before "$tmp/close.log" 1000)"

# Called as a plain command, not in `$(...)`, so that errexit holds inside.
watch_readings "$tmp/close.log" "$tmp/close.out" 10000 >"$tmp/close.got"
check "close and reopen" "watch_generation_changes=2
watch_closes=3
watch_errors=0
probe_watch_streaming_1=1
probe_close_plus_1s_1=example=0 others= unreadable=0 after_ms=1014
probe_watch_streaming_2=1
probe_close_plus_1s_2=example=0 others= unreadable=0 after_ms=1006
probe_exit_plus_1s=example=0 others= unreadable=0 after_ms=1010" "$(cat "$tmp/close.got")"

# --- two removals with return, then a stream to the end -------------------

cat >"$tmp/return.out" <<'EOF'
start=open wall_ms=1000
done=open micros=10000 wall_ms=1010
generation_change wall_ms=1100
error=NotFound recovery=Restart wall_ms=3000
closed wall_ms=3001
device_listed wall_ms=3500
start=open wall_ms=3500
done=open micros=9000 wall_ms=3510
generation_change wall_ms=3600
error=NotFound recovery=Restart wall_ms=6000
closed wall_ms=6001
device_listed wall_ms=9000
start=open wall_ms=9000
done=open micros=9000 wall_ms=9010
return_to_first_frame_ms=95
generation_change wall_ms=9100
EOF
{
  probe 1200 1
  probe 2900 1
  probe 4002 1
  probe 5900 1
  probe 6200 1
  probe 6500 0
  probe 7000 0
  probe 8000 0
  probe 9500 1
  probe 13001 0
} >"$tmp/return.log"

check "wall_of error key" 6000 "$(wall_of "$tmp/return.out" 'error=[^ ]*' 2)"
check "wall_of closed" 3001 "$(wall_of "$tmp/return.out" closed)"
check "example_between empty" unknown "$(example_between "$tmp/return.log" 3001 3500)"

watch_readings "$tmp/return.log" "$tmp/return.out" 12000 >"$tmp/return.got"
check "removals with return" "watch_generation_changes=3
watch_closes=0
watch_errors=2
probe_watch_streaming_1=1
probe_error_plus_1s_1=example=1 others= unreadable=0 after_ms=1007 (reopened within that second)
probe_released_after_error_1=unknown (no reading in the window)
probe_watch_streaming_2=1
probe_error_plus_1s_2=example=0 others= unreadable=0 after_ms=1005
probe_released_after_error_2=1 of 4
probe_watch_streaming_3=1
probe_exit_plus_1s=example=0 others= unreadable=0 after_ms=1006" "$(cat "$tmp/return.got")"

# --- removal without return, ended by a signal ----------------------------

cat >"$tmp/gone.out" <<'EOF'
start=open wall_ms=1000
done=open micros=10000 wall_ms=1010
generation_change wall_ms=1100
error=NotFound recovery=Restart wall_ms=3000
closed wall_ms=3001
EOF
{
  probe 1200 1
  probe 2900 1
  probe 3200 0
  probe 4000 0
  probe 5000 0
  probe 6000 0
} >"$tmp/gone.log"

watch_readings "$tmp/gone.log" "$tmp/gone.out" 8000 >"$tmp/gone.got"
check "removal without return" "watch_generation_changes=1
watch_closes=0
watch_errors=1
probe_watch_streaming_1=1
probe_error_plus_1s_1=example=0 others= unreadable=0 after_ms=1005
probe_released_after_error_1=0 of 4
probe_exit_plus_1s=unknown (no reading after the event)" "$(cat "$tmp/gone.got")"

# --- the example ended before its first frame -----------------------------

cat >"$tmp/none.out" <<'EOF'
start=open wall_ms=1000
EOF
probe 1200 0 >"$tmp/none.log"
watch_readings "$tmp/none.log" "$tmp/none.out" 1300 >"$tmp/none.got"
check "no stream" "watch_generation_changes=0
watch_closes=0
watch_errors=0
probe_exit_plus_1s=unknown (no reading after the event)" "$(cat "$tmp/none.got")"

# --- a stream the probe did not see, then one it saw ---------------------

cat >"$tmp/unseen.out" <<'EOF'
start=open wall_ms=1000
done=open micros=10000 wall_ms=1010
generation_change wall_ms=1100
start=close wall_ms=3000
done=close micros=200 wall_ms=3001
start=open wall_ms=6000
done=open micros=10000 wall_ms=6010
generation_change wall_ms=6100
EOF
{
  probe 1200 0
  probe 2900 0
  probe 4100 0
  probe 6200 1
} >"$tmp/unseen.log"
watch_readings "$tmp/unseen.log" "$tmp/unseen.out" 7000 >"$tmp/unseen.got"
check "unseen, then seen" "watch_generation_changes=2
watch_closes=1
watch_errors=0
probe_watch_streaming_1=0
probe_close_plus_1s_1=example=0 others= unreadable=0 after_ms=1104
probe_watch_streaming_2=1
probe_exit_plus_1s=unknown (no reading after the event)" "$(cat "$tmp/unseen.got")"

# --- the first reading after a close came too late ------------------------

cat >"$tmp/late.out" <<'EOF'
generation_change wall_ms=1100
start=close wall_ms=3000
done=close micros=200 wall_ms=3001
EOF
{
  probe 1200 1
  probe 4600 0
} >"$tmp/late.log"
watch_readings "$tmp/late.log" "$tmp/late.out" 5000 >"$tmp/late.got"
check "late reading" "watch_generation_changes=1
watch_closes=1
watch_errors=0
probe_watch_streaming_1=1
probe_close_plus_1s_1=unknown (the probe's reading came 1604 ms after the event)
probe_exit_plus_1s=unknown (no reading after the event)" "$(cat "$tmp/late.got")"

# --- the output ends inside the close -------------------------------------

cat >"$tmp/cut.out" <<'EOF'
generation_change wall_ms=1100
start=close wall_ms=3000
EOF
probe 1200 1 >"$tmp/cut.log"
watch_readings "$tmp/cut.log" "$tmp/cut.out" 3100 >"$tmp/cut.got"
check "close not done" "watch_generation_changes=1
watch_closes=1
watch_errors=0
probe_watch_streaming_1=1
probe_close_plus_1s_1=not reached
probe_exit_plus_1s=unknown (no reading after the event)" "$(cat "$tmp/cut.got")"

# --- a reading between `error=` and `closed` is not in the release window --

cat >"$tmp/closing.out" <<'EOF'
generation_change wall_ms=1100
error=NotFound recovery=Restart wall_ms=3000
closed wall_ms=3300
EOF
{
  probe 1200 1
  probe 3100 1
  probe 3500 0
  probe 3700 0
  probe 4002 0
} >"$tmp/closing.log"
watch_readings "$tmp/closing.log" "$tmp/closing.out" 4000 >"$tmp/closing.got"
check "release from closed" "watch_generation_changes=1
watch_closes=0
watch_errors=1
probe_watch_streaming_1=1
probe_error_plus_1s_1=example=0 others= unreadable=0 after_ms=1007
probe_released_after_error_1=0 of 2
probe_exit_plus_1s=unknown (no reading after the event)" "$(cat "$tmp/closing.got")"

# --- listed again within the second, reopened later -----------------------

cat >"$tmp/listed.out" <<'EOF'
generation_change wall_ms=1100
error=NotFound recovery=Restart wall_ms=3000
closed wall_ms=3001
device_listed wall_ms=3500
start=open wall_ms=4500
done=open micros=10000 wall_ms=4510
generation_change wall_ms=4600
EOF
{
  probe 1200 1
  probe 4002 0
  probe 4700 1
} >"$tmp/listed.log"
watch_readings "$tmp/listed.log" "$tmp/listed.out" 6000 >"$tmp/listed.got"
check "reopen note from device_listed" "watch_generation_changes=2
watch_closes=0
watch_errors=1
probe_watch_streaming_1=1
probe_error_plus_1s_1=example=0 others= unreadable=0 after_ms=1007 (reopened within that second)
probe_released_after_error_1=0 of 1
probe_watch_streaming_2=1
probe_exit_plus_1s=unknown (no reading after the event)" "$(cat "$tmp/listed.got")"

# --- `case`'s readings (`print_readings` reads start_ms, exit_ms, killed) --

cat >"$tmp/case.out" <<'EOF'
case=1280x720 fps=30
start=open wall_ms=1000
done=open micros=10000 wall_ms=1010
start=first_frame wall_ms=1010
done=first_frame micros=50000 wall_ms=1060
start=frames wall_ms=1060
done=frames micros=10000000 wall_ms=11060
frames=300
generation_changes=0
start=close wall_ms=11100
done=close micros=300 wall_ms=11101
EOF
{
  probe 800 unknown
  probe 1500 1
  probe 11000 1
  probe 12110 0
  probe 12200 0
} >"$tmp/case.log"
{
  probe 800 unknown
  probe 1500 0
  probe 11000 0
  probe 12110 0
  probe 12200 0
} >"$tmp/never.log"
# shellcheck disable=SC2034 # read by the extracted print_readings
start_ms=900 exit_ms=11150 killed=0
print_readings "$tmp/case.log" "$tmp/case.out" >"$tmp/case.got"
check "case seen" "probe_before_open=example=unknown others= unreadable=0
probe_example_while_streaming=1
probe_close_plus_1s=example=0 others= unreadable=0 after_ms=1014
probe_exit_plus_1s=example=0 others= unreadable=0 after_ms=1055" "$(cat "$tmp/case.got")"
print_readings "$tmp/never.log" "$tmp/case.out" >"$tmp/never.got"
check "case never seen" "probe_before_open=example=unknown others= unreadable=0
probe_example_while_streaming=0
probe_close_plus_1s=unknown (the probe never saw the example hold the device)
probe_exit_plus_1s=unknown (the probe never saw the example hold the device)" "$(cat "$tmp/never.got")"
sed '/^start=close/,$d' "$tmp/case.out" >"$tmp/killed.out"
# shellcheck disable=SC2034 # read by the extracted print_readings
killed=1
print_readings "$tmp/case.log" "$tmp/killed.out" >"$tmp/killed.got"
check "case killed" "probe_before_open=example=unknown others= unreadable=0
probe_example_while_streaming=1
probe_close_plus_1s=not reached
probe_after_kill_plus_1s=example=0 others= unreadable=0 after_ms=1055" "$(cat "$tmp/killed.got")"

# --- the crash guard's decision on core_pattern ---------------------------

refuse() {
  echo "refused: $*"
  exit 3
}
guard_binary() { echo binary; }
guard_units() { echo units; }
guard_gnome() { echo gnome; }
core_pattern_file=$tmp/core_pattern

# `decision <flag 0|1> <pattern>`: the exit status and the deciding lines,
# from a subshell, since a refusal exits.
decision() {
  local status=0
  printf '%s\n' "$2" >"$core_pattern_file"
  (deviation=$1 guard_crash_reports /bin/true) >"$tmp/guard.got" 2>&1 || status=$?
  printf '%s' "$status"
  grep -E '^(crash_|refused|binary|units|gnome)' "$tmp/guard.got" |
    sed 's/ (.*//; s/^refused.*/refused/' | while IFS= read -r line; do printf ' %s' "$line"; done
}

apport='|/usr/share/apport/apport -p%p -s%s -c%c -d%d -P%P -u%u -g%g -F%F -- %E'
for pattern in "$apport" '|/usr/share/apport/apport'; do
  check "guard, no flag: $pattern" "3 refused" "$(decision 0 "$pattern")"
  check "guard, flag: $pattern" "0 crash_report_deviation=approved binary units gnome" "$(decision 1 "$pattern")"
done
for pattern in '|/usr/share/apport/apport-evil' '|/usr/share/apport//apport' \
  '| /usr/share/apport/apport' $'|/usr/share/apport/apport\t-p%p' \
  '|/usr/lib/systemd/systemd-coredump %P' '@/run/x'; do
  check "guard, no flag: $pattern" "3 refused" "$(decision 0 "$pattern")"
  check "guard, flag: $pattern" "3 refused" "$(decision 1 "$pattern")"
done
for pattern in core '/var/crash/core.%p' ''; do
  check "guard, no flag: '$pattern'" "0 crash_collector=none binary units gnome" "$(decision 0 "$pattern")"
  check "guard, flag: '$pattern'" "0 crash_collector=none crash_report_deviation=not needed binary units gnome" "$(decision 1 "$pattern")"
done

# --- the runner's own opens stay off Garim Camera ------------------------

# `named <name file contents|-> `: the guard's exit status on video7 of a
# temporary sysfs tree; `-` leaves the name file out.
named() {
  local status=0
  rm -r "$tmp/sys" 2>/dev/null || true
  mkdir -p "$tmp/sys/video7"
  [ "$1" = - ] || printf '%s' "$1" >"$tmp/sys/video7/name"
  (guard_not_garim_camera "$tmp/sys" 7) >/dev/null 2>&1 || status=$?
  printf '%s' "$status"
}
check "guard, Garim Camera with its newline" 3 "$(named $'Garim Camera\n')"
check "guard, Garim Camera without a newline" 3 "$(named 'Garim Camera')"
check "guard, another device" 0 "$(named $'Dummy video device\n')"
check "guard, no name file" 3 "$(named -)"
check "guard, two newlines is not the label" 0 "$(named $'Garim Camera\n\n')"
# The label the guard refuses is the one the backend refuses.
check "guard, the backend's label" 1 \
  "$(grep -cxF 'const GARIM_CAMERA: &str = "Garim Camera";' "$here/../crates/garim-capture/src/linux/nodes.rs" || true)"

if [ "$failed" != 0 ]; then
  exit 1
fi
echo "test_run_spike_s3_linux: ok"
