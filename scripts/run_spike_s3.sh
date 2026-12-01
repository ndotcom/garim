#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Runner of spike S3, Mac part (ADR-0008, ADR-0013): runs one capture case
# of `crates/garim-capture/examples/spike_s3.rs` (the capture trait's macOS
# backend), or ffmpeg's reading of the same device, with the in-use probe
# `scripts/camera_in_use.swift` beside it, under the guards below. macOS
# only; bash 3.2.
#
#   run_spike_s3.sh [--analytics-deviation-approved] <scratch dir> list
#   run_spike_s3.sh [--analytics-deviation-approved] <scratch dir> case <unique id> closest|highest-rate
#   run_spike_s3.sh [--analytics-deviation-approved] <scratch dir> system-rate <unique id> <width>x<height> <fps> <pixel format>
#   run_spike_s3.sh [--analytics-deviation-approved] <scratch dir> watch <unique id>
#
# `closest` opens at 1280x720 and 30 fps, `highest-rate` at 1280x720 and
# the highest rate a format of that size lists. `watch` keeps 1280x720 at
# 30 fps open with the probe beside it; type `close`, `open` or `quit`.
#
# Build the example first:
#   cargo build --release -p garim-capture --example spike_s3
#
# The scratch directory lies outside the repository; logs go there (they
# hold timings, sizes and counts, never a pixel). Nothing is deleted.
#
# Guards before `case`, `system-rate` and `watch`, which open a camera: first,
# GARIM_OPEN_REAL_CAMERA must hold the exact value the example checks
# (.claude/rules/engineering.md, "Checks on a real camera"; the script never
# sets it, and `list`, which starts no stream, is not gated); `ulimit -c`
# must be 0 (macOS shells start there, core(5)); the analytics setting
# ("Share Mac Analytics", AutoSubmit) must not be 1 or unreadable unless
# --analytics-deviation-approved is given, which only the maintainer's own
# message allows. Crash reports and core files are listed (name and size)
# before and after a run and never deleted.
#
# A run still alive after the limit is ended with `kill -9`; that is a
# failure ("a call that does not return", ADR-0008), the last `start=` line
# names the call, and the probe's release reading is labelled after_kill.
# Exit 101 from the example is a panic and 134 an abort; in both the last
# `start=`/`done=` pair names the step.
#
# The probe must be reading before the example starts. A reading that is
# missing or unreadable is `unknown`, and the release readings (stop + 1 s,
# exit + 1 s) are `unknown` unless the probe read 1 while the stream ran;
# `probe_busy_seen_by` names the property that did.
#
# Environment, for showing the guards without a camera only:
#   SPIKE_S3_LIMIT_SECONDS  outside limit per run (default 60; 300 frames
#                           take 10 s at 30 fps)
#   SPIKE_S3_EXAMPLE        the example binary (default: the release build)
#   SPIKE_S3_PROBE          a built probe (default: compiled from the source)
#   SPIKE_S3_FFMPEG         ffmpeg (default: ffmpeg on PATH)
#   SPIKE_S3_SETTLE_SECONDS wait before the crash-report scan (default 10)
#
# Exit status: 0 the run was measured (its own result is in `exit=`); 2
# usage; 3 a guard refused.

set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd -P)
# Garim Camera's device ID (platform/macos/CameraExtension/CameraIdentity.swift),
# which AVFoundation reports as its unique identifier; never measured here.
garim_camera=E07B98A7-01D7-4DD2-9B3D-FA5FB5F04A76
limit=${SPIKE_S3_LIMIT_SECONDS:-60}
settle=${SPIKE_S3_SETTLE_SECONDS:-10}
example=${SPIKE_S3_EXAMPLE:-$root/target/release/examples/spike_s3}
ffmpeg=${SPIKE_S3_FFMPEG:-ffmpeg}

usage() {
  sed -n '10,13p' "$0" | sed 's/^#   /usage: /' >&2
  exit 2
}

refuse() {
  echo "run_spike_s3.sh: $*" >&2
  exit 3
}

deviation=0
if [ "${1-}" = "--analytics-deviation-approved" ]; then
  deviation=1
  shift
fi
[ $# -ge 2 ] || usage
# Asked of git, not compared as strings: the file system ignores case, and a
# worktree lies inside the main checkout. Checked before anything is made.
# Success inside `.git` (which prints false) is refused too.
parent=$1
while [ ! -e "$parent" ]; do parent=$(dirname "$parent"); done
if git -C "$parent" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  refuse "the scratch directory must lie outside any git repository: $1"
fi
mkdir -p "$1"
scratch=$(cd "$1" && pwd -P)
mode=$2
shift 2

now_ms() {
  /usr/bin/perl -MTime::HiRes=time -e 'printf("%d\n", time() * 1000)'
}

# --- guards -------------------------------------------------------------

# The example refuses `open` and `watch` by itself; this also covers
# `system-rate`, where ffmpeg opens the device, and stops the probe from
# starting. scripts/test_run_spike_s3_gate.sh keeps the value equal to
# CONSENT_VALUE in crates/garim-capture/examples/spike_s3.rs.
guard_real_camera() {
  [ "${GARIM_OPEN_REAL_CAMERA-}" = "the-developer-is-present" ] ||
    refuse "GARIM_OPEN_REAL_CAMERA is not set as .claude/rules/engineering.md asks: this mode opens the camera"
  echo "real_camera_gate=set"
}

guard_capture() {
  local core analytics
  core=$(ulimit -c)
  echo "ulimit_c=$core"
  [ "$core" = "0" ] || refuse "core dumps are not off (ulimit -c is $core)"
  if analytics=$(defaults read "/Library/Application Support/CrashReporter/DiagnosticMessagesHistory" AutoSubmit 2>/dev/null); then
    :
  else
    analytics=unknown
  fi
  echo "analytics_autosubmit=$analytics"
  if [ "$analytics" != "0" ]; then
    [ "$deviation" = "1" ] || refuse "Share Mac Analytics is $analytics; switch it off or pass --analytics-deviation-approved on the maintainer's word"
    echo "analytics_deviation=approved"
  fi
}

# --- crash reports --------------------------------------------------------

report_dirs=("$HOME/Library/Logs/DiagnosticReports" /Library/Logs/DiagnosticReports /cores)

list_reports() {
  local dir
  for dir in "${report_dirs[@]}"; do
    # Unreadable directories list nothing; `find` reaches Retired/ too.
    find "$dir" -type f 2>/dev/null || true
  done | LC_ALL=C sort
}

scan_reports() {
  local before=$1 file found=0
  echo "settle_seconds=$settle"
  sleep "$settle"
  list_reports >"$scratch/reports.after"
  while IFS= read -r file; do
    found=1
    echo "new_report=$file size=$(stat -f %z "$file" 2>/dev/null || echo unknown)"
  done < <(LC_ALL=C comm -13 "$before" "$scratch/reports.after")
  echo "new_reports=$found"
}

# --- the probe ------------------------------------------------------------

probe_bin() {
  if [ -n "${SPIKE_S3_PROBE-}" ]; then
    echo "$SPIKE_S3_PROBE"
    return
  fi
  swiftc -O -o "$scratch/camera_in_use" "$root/scripts/camera_in_use.swift" >&2
  echo "$scratch/camera_in_use"
}

probe_pid=
stop_probe() {
  if [ -n "$probe_pid" ]; then
    kill "$probe_pid" 2>/dev/null || true
    wait "$probe_pid" 2>/dev/null || true
    probe_pid=
  fi
}
trap stop_probe EXIT

# `reading <log> before|after <wall ms>`: the last probe line before, or
# the first at or after, that time, without its identifiers; `unknown`
# when there is none (ADR-0008: a probe that cannot answer is unknown).
reading() {
  awk -F '\t' -v mode="$2" -v t="$3" '
    { split($1, a, "="); ms = a[2] + 0 }
    mode == "before" && ms < t { line = $2 " " $3 }
    mode == "after" && ms >= t { print $2 " " $3; found = 1; exit }
    END {
      if (mode == "before") print (line != "" ? line : "unknown")
      else if (!found) print "unknown"
    }
  ' "$1"
}

# `busy_between <log> <from ms> <to ms>`: per property, 1 if any reading in
# that span says in use, else 0 if any says not, else `unknown` (no
# readings, or only unreadable ones).
busy_between() {
  awk -F '\t' -v from="$2" -v to="$3" '
    function fold(state, field) {
      sub(/^[a-z_]+=/, "", field)
      if (field == "1") return "1"
      if (field == "0" && state != "1") return "0"
      return state
    }
    BEGIN { s = "unknown"; o = "unknown" }
    { split($1, a, "="); ms = a[2] + 0 }
    ms >= from && ms <= to { s = fold(s, $2); o = fold(o, $3) }
    END { print "somewhere=" s " other_app=" o }
  ' "$1"
}

# `seen_busy <busy_between output>`: the properties that read 1, comma
# separated, or nothing.
seen_busy() {
  local seen=""
  case "$1" in *somewhere=1*) seen=somewhere ;; esac
  case "$1" in *other_app=1*) seen="${seen:+$seen,}other_app" ;; esac
  echo "$seen"
}

# `wall_of <output> <key>`: wall_ms of the first `<key> ... wall_ms=` line.
wall_of() {
  sed -n "s/^$2 .*wall_ms=\\([0-9]*\\).*/\\1/p" "$1" | head -n 1
}

# --- one limited run ------------------------------------------------------

# `run_limited <name> <command...>`: runs it in the background with stdout
# and stderr in <scratch>/<name>.out and .err; ends it with `kill -9` after
# $limit s. Sets `status`, `killed`, `start_ms` and `exit_ms`.
run_limited() {
  local name=$1 pid timer
  shift
  rm -f "$scratch/$name.killed"
  start_ms=$(now_ms)
  "$@" >"$scratch/$name.out" 2>"$scratch/$name.err" &
  pid=$!
  # Its output goes nowhere: the `sleep` it leaves behind when the timer is
  # stopped must not hold a pipe on the runner's stdout open.
  (
    sleep "$limit"
    if kill -9 "$pid" 2>/dev/null; then : >"$scratch/$name.killed"; fi
  ) >/dev/null 2>&1 &
  timer=$!
  status=0
  wait "$pid" || status=$?
  exit_ms=$(now_ms)
  kill "$timer" 2>/dev/null || true
  wait "$timer" 2>/dev/null || true
  killed=0
  [ ! -e "$scratch/$name.killed" ] || killed=1
  echo "exit=$status"
  echo "killed=$killed"
  if [ "$killed" = "1" ]; then
    echo "failure=a call that does not return"
    echo "pending=$(grep '^start=' "$scratch/$name.out" | tail -n 1 || true)"
  fi
}

# --- modes ----------------------------------------------------------------

mode_list() {
  local probe id
  [ $# -eq 0 ] || usage
  [ -x "$example" ] || refuse "build the example first: $example"
  "$example" list | tee "$scratch/list.out"
  probe=$(probe_bin)
  while IFS= read -r id; do
    [ "$id" != "$garim_camera" ] || continue
    echo "formats_of=$id"
    "$probe" --formats "$id"
  done < <(awk -F '\t' '$2 ~ /^unique_id=/ { sub("^unique_id=", "", $2); print $2 }' "$scratch/list.out")
}

print_readings() {
  local log=$1 out=$2 opened streaming stopping stopped busy seen never
  local stop_reading exit_reading
  opened=$(wall_of "$out" start=open)
  streaming=$(wall_of "$out" done=open)
  stopping=$(wall_of "$out" start=close)
  stopped=$(wall_of "$out" done=close)
  echo "probe_before_open=$(reading "$log" before "${opened:-$exit_ms}")"
  if [ -n "$streaming" ]; then
    busy=$(busy_between "$log" "$streaming" "${stopping:-$exit_ms}")
  else
    busy="not reached"
  fi
  echo "probe_busy_while_streaming=$busy"
  # A release reading of 0 means something only from a probe that was seen
  # to read 1 for this device while it streamed.
  seen=$(seen_busy "$busy")
  never="unknown (the probe never saw the device busy)"
  echo "probe_busy_seen_by=${seen:-none}"
  if [ -z "$seen" ]; then
    stop_reading=$never
  elif [ -n "$stopped" ]; then
    stop_reading=$(reading "$log" after $((stopped + 1000)))
  else
    stop_reading="not reached"
  fi
  exit_reading=$never
  [ -z "$seen" ] || exit_reading=$(reading "$log" after $((exit_ms + 1000)))
  echo "probe_stop_plus_1s=$stop_reading"
  if [ "$killed" = "1" ]; then
    echo "probe_after_kill_plus_1s=$exit_reading"
  else
    echo "probe_exit_plus_1s=$exit_reading"
  fi
}

# `start_probe <id>`: the probe reading <id> every 100 ms, checked to be
# reading before anything opens the camera.
start_probe() {
  local probe
  probe=$(probe_bin)
  "$probe" "$1" --poll 100 >"$scratch/probe.log" 2>"$scratch/probe.err" &
  probe_pid=$!
  sleep 1
  if ! kill -0 "$probe_pid" 2>/dev/null || [ ! -s "$scratch/probe.log" ]; then
    refuse "the probe is not reading, so the example is not started: $(cat "$scratch/probe.err")"
  fi
}

mode_case() {
  local id rate
  guard_real_camera
  [ $# -eq 2 ] || usage
  id=$1
  [ "$id" != "$garim_camera" ] || refuse "Garim Camera is not measured"
  case "$2" in
    closest) rate=30 ;;
    highest-rate) rate=max ;;
    *) usage ;;
  esac
  [ -x "$example" ] || refuse "build the example first: $example"
  guard_capture
  list_reports >"$scratch/reports.before"
  start_probe "$id"
  run_limited example "$example" open --exclude "$garim_camera" "$id" 1280x720 "$rate"
  case "$status" in
    101) echo "exit_meaning=panic; the last start=/done= pair names the step" ;;
    134) echo "exit_meaning=abort; the last start=/done= pair names the step" ;;
  esac
  sleep 3
  stop_probe
  echo "--- example stdout"
  cat "$scratch/example.out"
  echo "--- example stderr"
  cat "$scratch/example.err"
  echo "--- probe"
  print_readings "$scratch/probe.log" "$scratch/example.out"
  echo "--- crash reports"
  scan_reports "$scratch/reports.before"
}

# The one video device ffmpeg lists under exactly this name (names are
# localised and compared byte for byte); ffmpeg has no unique-id option.
ffmpeg_name_is_unique() {
  local name=$1 count
  "$ffmpeg" -hide_banner -f avfoundation -list_devices true -i "" 2>"$scratch/ffmpeg_devices.txt" || true
  count=$(awk -v name="$name" '
    /AVFoundation video devices:/ { video = 1; next }
    /AVFoundation audio devices:/ { video = 0 }
    video { line = $0; sub(/^\[[^]]*\] \[[0-9]+\] /, "", line); if (line == name) n++ }
    END { print n + 0 }
  ' "$scratch/ffmpeg_devices.txt")
  [ "$count" = "1" ]
}

mode_system_rate() {
  local id size fps pixel_format name last
  guard_real_camera
  [ $# -eq 4 ] || usage
  id=$1 size=$2 fps=$3 pixel_format=$4
  [ "$id" != "$garim_camera" ] || refuse "Garim Camera is not measured"
  [[ $size =~ ^[0-9]+x[0-9]+$ ]] || usage
  [ -x "$example" ] || refuse "build the example first: $example"
  guard_capture
  "$example" list >"$scratch/list.out"
  # The name is everything after the first `name=` field (it may hold tabs).
  name=$(awk -F '\t' -v id="unique_id=$id" '$2 == id { print substr($0, index($0, "\tname=") + 6) }' "$scratch/list.out")
  [ -n "$name" ] || refuse "no device with unique id $id"
  ffmpeg_name_is_unique "$name" || refuse "ffmpeg does not list exactly one video device named '$name'"
  list_reports >"$scratch/reports.before"
  run_limited ffmpeg "$ffmpeg" -hide_banner -nostdin -f avfoundation -framerate "$fps" \
    -video_size "$size" -pixel_format "$pixel_format" -i "$name:none" \
    -frames:v 300 -f null -
  last=$(tr '\r' '\n' <"$scratch/ffmpeg.err" | grep 'frame=' | tail -n 1 || true)
  echo "ffmpeg_last_status=$last"
  echo "ffmpeg_fps=$(printf '%s\n' "$last" | sed -n 's/.*fps= *\([0-9.]*\).*/\1/p')"
  echo "ffmpeg_elapsed=$(printf '%s\n' "$last" | sed -n 's/.*elapsed=\([0-9:.]*\).*/\1/p')"
  echo "run_elapsed_ms=$((exit_ms - start_ms))"
  # avfoundation substitutes another pixel format and only says so here.
  grep -i 'not supported\|overriding' "$scratch/ffmpeg.err" | sed 's/^/ffmpeg_pixel_format_warning=/' || true
  echo "--- crash reports"
  scan_reports "$scratch/reports.before"
}

# Interactive and without a limit: stdin stays the terminal's, so the
# person at the Mac types `close`, `open` or `quit`. The relay of sleep and
# wake events comes with the host (track A6, task 3).
mode_watch() {
  local id
  guard_real_camera
  [ $# -eq 1 ] || usage
  id=$1
  [ "$id" != "$garim_camera" ] || refuse "Garim Camera is not measured"
  [ -x "$example" ] || refuse "build the example first: $example"
  guard_capture
  list_reports >"$scratch/reports.before"
  start_probe "$id"
  status=0
  "$example" watch "$id" 1280x720 30 2>"$scratch/watch.err" | tee "$scratch/watch.out" || status=$?
  echo "exit=$status"
  sleep 3
  stop_probe
  echo "--- example stderr"
  cat "$scratch/watch.err"
  echo "--- crash reports"
  scan_reports "$scratch/reports.before"
}

case "$mode" in
  list) mode_list "$@" ;;
  case) mode_case "$@" ;;
  system-rate) mode_system_rate "$@" ;;
  watch) mode_watch "$@" ;;
  *) usage ;;
esac
