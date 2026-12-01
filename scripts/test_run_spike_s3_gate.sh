#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests the real-camera gate of scripts/run_spike_s3.sh
# (.claude/rules/engineering.md, "Checks on a real camera"): `case`,
# `watch` and `system-rate` refuse with exit 3 before anything runs unless
# GARIM_OPEN_REAL_CAMERA holds the exact value the `spike_s3` example
# checks; `list` is not gated; the script never exports the variable.
#
# Nothing real is run: the example, the probe and ffmpeg are stubs given
# through the script's SPIKE_S3_* overrides, and every stub call is written
# to a marker file. No camera is opened. macOS bash 3.2:
#
#   /bin/bash scripts/test_run_spike_s3_gate.sh

set -uo pipefail

root=$(cd "$(dirname "$0")/.." && pwd -P)
script=$root/scripts/run_spike_s3.sh
failures=0

fail() {
  echo "FAIL: $*" >&2
  failures=$((failures + 1))
}

# `one_match <file> <sed expression>`: the one line the expression prints,
# or nothing (and a failure) when it prints zero or several.
one_match() {
  local found count
  found=$(sed -n -E "$2" "$1")
  count=$(printf '%s' "$found" | grep -c '' || true)
  if [ "$count" != "1" ]; then
    fail "$1: expected one match, found $count"
    return 1
  fi
  printf '%s\n' "$found"
}

# --- the one definition of the value ---------------------------------------

literal=$(one_match "$root/crates/garim-capture/examples/spike_s3.rs" \
  's/^const CONSENT_VALUE: &str = "([^"]+)";$/\1/p') || literal=
script_literal=$(one_match "$script" \
  's/^ *\[ "\$\{GARIM_OPEN_REAL_CAMERA-\}" = "([^"]+)" \] \|\|$/\1/p') || script_literal=
if [ -z "$literal" ]; then
  echo "cannot read the value from spike_s3.rs; nothing else is tested" >&2
  exit 1
fi
[ "$script_literal" = "$literal" ] ||
  fail "the script compares against '$script_literal', spike_s3.rs against '$literal'"

# --- scratch and stubs -----------------------------------------------------

ulimit -c 0
work=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/garim-gate-test.XXXXXX") || exit 1
marker=$work/marker
pids=$work/pids
: >"$pids"

cleanup() {
  local pid
  while IFS= read -r pid; do
    kill "$pid" 2>/dev/null || true
  done <"$pids"
  rm -r "$work" || echo "left behind: $work" >&2
}
trap cleanup EXIT

stub_id=STUB-0000
cat >"$work/example" <<EOF
#!/bin/bash
echo "example \$1 saw_variable=\${GARIM_OPEN_REAL_CAMERA+yes}" >>"$marker"
[ "\$1" != list ] || printf '0\tunique_id=$stub_id\tname=Stub Camera\n'
exit 0
EOF
cat >"$work/probe" <<EOF
#!/bin/bash
echo "probe \$1" >>"$marker"
[ "\$1" != --formats ] || exit 0
echo "\$\$" >>"$pids"
echo "wall_ms=0	somewhere=0	other_app=0"
exec sleep 30
EOF
cat >"$work/ffmpeg" <<EOF
#!/bin/bash
echo "ffmpeg \$*" >>"$marker"
case "\$*" in
  *-list_devices*)
    printf 'AVFoundation video devices:\n[x] [0] Stub Camera\nAVFoundation audio devices:\n' >&2
    exit 1 ;;
esac
echo "frame=  300 fps= 30 q=-0.0 size=N/A time=00:00:10.00 elapsed=0:00:10.00" >&2
EOF
chmod +x "$work/example" "$work/probe" "$work/ffmpeg"

export SPIKE_S3_EXAMPLE=$work/example SPIKE_S3_PROBE=$work/probe \
  SPIKE_S3_FFMPEG=$work/ffmpeg SPIKE_S3_SETTLE_SECONDS=0 SPIKE_S3_LIMIT_SECONDS=10

run_number=0
# `run <label> <args...>`: runs the script on a fresh scratch directory with
# an empty marker file; sets `status` and `err` (the stderr file).
run() {
  local label=$1
  shift
  run_number=$((run_number + 1))
  : >"$marker"
  err=$work/run$run_number.err
  status=0
  # Its own process group (job control on for this one start), so that the
  # `sleep` the script's run_limited timer leaves behind is ended with it.
  set -m
  /bin/bash "$script" --analytics-deviation-approved "$work/run$run_number" "$@" \
    >"$work/run$run_number.out" 2>"$err" </dev/null &
  pid=$!
  set +m
  wait "$pid" || status=$?
  kill -- "-$pid" 2>/dev/null || true
  echo "ran: $label (exit $status)"
}

modes() {
  case "$1" in
    case) echo "case $stub_id closest" ;;
    watch) echo "watch $stub_id" ;;
    system-rate) echo "system-rate $stub_id 1280x720 30 nv12" ;;
  esac
}

# --- refusals --------------------------------------------------------------

expect_refusal() {
  local label=$1
  [ "$status" = "3" ] || fail "$label: exit $status, not 3"
  grep -q GARIM_OPEN_REAL_CAMERA "$err" || fail "$label: stderr does not name the variable"
  ! grep -qF -- "$literal" "$err" || fail "$label: stderr prints the value"
  [ ! -s "$marker" ] || fail "$label: something ran before the refusal: $(tr '\n' ';' <"$marker")"
}

for mode in case watch system-rate; do
  # shellcheck disable=SC2046 # word splitting of the mode's arguments
  (failures=0; unset GARIM_OPEN_REAL_CAMERA; run "$mode, unset" $(modes "$mode"); expect_refusal "$mode, unset"; exit "$failures") ||
    failures=$((failures + $?))
  # shellcheck disable=SC2046
  (failures=0; export GARIM_OPEN_REAL_CAMERA="$literal-not"; run "$mode, wrong value" $(modes "$mode")
    expect_refusal "$mode, wrong value"; exit "$failures") || failures=$((failures + $?))
done

# --- positive control ------------------------------------------------------

# Each mode reaches the call that would open the camera, and that call went
# to a stub: if an override name changed, the marker would lack the line.
opening_line() {
  case "$1" in
    case) echo "^example open saw_variable=yes$" ;;
    watch) echo "^example watch saw_variable=yes$" ;;
    system-rate) echo "^ffmpeg .* -i Stub Camera:none " ;;
  esac
}

for mode in case watch system-rate; do
  # shellcheck disable=SC2046
  (failures=0; export GARIM_OPEN_REAL_CAMERA="$literal"; run "$mode, exact value" $(modes "$mode")
    [ "$status" = "0" ] || fail "$mode, exact value: exit $status: $(tail -n 3 "$err")"
    grep -q "$(opening_line "$mode")" "$marker" ||
      fail "$mode, exact value: the stub that stands for the camera did not run: $(tr '\n' ';' <"$marker")"
    exit "$failures") || failures=$((failures + $?))
done

# --- list is not gated, and the script does not export the variable --------

(
  failures=0
  unset GARIM_OPEN_REAL_CAMERA
  run "list, unset" list
  [ "$status" = "0" ] || fail "list, unset: exit $status: $(tail -n 3 "$err")"
  grep -q '^example list saw_variable=$' "$marker" ||
    fail "list, unset: the example saw the variable or did not run: $(tr '\n' ';' <"$marker")"
  exit "$failures"
) || failures=$((failures + $?))

if [ "$failures" -ne 0 ]; then
  echo "$failures failure(s)" >&2
  exit 1
fi
echo "all gate tests passed"
