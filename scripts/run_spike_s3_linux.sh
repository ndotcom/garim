#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Runner of spike S3, Linux part (ADR-0008): runs one capture case of
# `crates/garim-capture/examples/spike_s3.rs`, or `v4l2-ctl`'s reading of
# the same device, with the in-use probe `scripts/camera_in_use_linux.sh`
# beside it, under the guards below. Run inside the Linux guest; bash 5, no
# root. `case` still passes the arguments of the nokhwa-based example this
# runner measured (`open --index <n> ...`); the example now answers them with
# its usage error (`exit=2`) until the runner is rewritten for the capture trait.
#
#   run_spike_s3_linux.sh [--crash-report-deviation-approved] <scratch dir> list
#   run_spike_s3_linux.sh [--crash-report-deviation-approved] <scratch dir> case <n> closest <width>x<height> <YUYV|MJPEG> | highest-rate | none
#   run_spike_s3_linux.sh [--crash-report-deviation-approved] <scratch dir> system-rate <n> <width>x<height> <fps> <pixel format>
#
# <n> is the number of /dev/video<n> (`0` or digits without a leading
# zero), which must be a character device. Build the example first:
#   cargo build --release -p garim-capture --example spike_s3
#
# The scratch directory lies outside any git work tree (asked of git, and
# the parents are also searched for a `.git` entry, so a git that fails
# cannot pass it); runs happen with it as the working directory, and logs go
# there (they hold timings, sizes and counts, never a pixel). The runner
# removes only its own marker file, `<run>.killed`, and nothing else.
#
# Crash guard, before `case` and `system-rate`, which open the camera
# (read from apport 2.34.1 in the guest). `ulimit -c 0` is applied and must
# read 0. `core_pattern` must pipe to `/usr/share/apport/apport` or be a
# plain file pattern (which the limit of 0 stops); any other pipe, or an
# unreadable pattern, refuses. apport skips an executable listed in
# `~/.apport-ignore.xml` with an `mtime` not older than the executable's
# (`apport/report.py` L1383-1436, called at `/usr/share/apport/apport`
# L1150 before a report is created). That entry is the one condition that
# does not depend on how apport classifies the binary (packaged or not,
# L1130-1137), so it is required for the binary about to run, the example
# or `v4l2-ctl`. An upload needs a `.upload` marker beside the report
# (`apport/fileutils.py` L202-211), which `whoopsie` looks for. All of
# these are printed and required, and a reading that cannot be taken
# refuses:
#   - the ignore entry, read in the real user's home with python3 as
#     `check_ignored` reads it (the runner prints the exact line to add
#     and refuses; it never edits the file; a rebuild changes the mtime);
#   - `/var/lib/apport/autoreport` absent; `apport-autoreport.path`,
#     `apport-autoreport.timer` and `whoopsie.service` neither `active`,
#     `activating` nor `reloading` (`systemctl is-active` prints `inactive`
#     also for a unit that does not exist; an empty answer refuses);
#   - GNOME's `report-technical-problems` `false` (a `gsettings` that
#     writes to stderr has fallen back to a memory backend: unread).
# `whoopsie.path` is printed only: with the above nothing reaches
# /var/crash. --crash-report-deviation-approved stays required, which only
# the maintainer's own message allows, because apport stays on and writes
# the crashed command line to /var/log/apport.log (ADR-0008 says error
# reports are switched off). Crash traces (/var/crash,
# /var/lib/systemd/coredump, core files in the scratch directory,
# /var/log/apport.log) are listed before and after a run.
#
# The `v4l2loopback` module, which Garim Camera would use, refuses when it
# appears in /sys/module or /proc/modules (Garim Camera cannot be excluded
# by identifier here: nokhwa's identifiers are empty on Linux).
#
# Before a run, a running `Video/Source` node in `pw-dump` (read with
# python3) refuses when its `api.v4l2.path` is this device or it has none
# (a libcamera node may hold the same camera). `pipewire_running=none` is
# printed only when a node for this path was found; otherwise the reading
# is `unknown` and the run goes on, and "busy" from nokhwa is then an
# environment failure. The device's current format and rate are printed
# before every run: nokhwa only sets what differs from them.
#
# A run still alive after the limit is ended with `kill -9`; that is a
# failure ("a call that does not return", ADR-0008). Exit 101 is a panic,
# 134 an abort; the last `start=`/`done=` pair names the step.
#
# The probe must be reading before the example starts. nokhwa keeps the
# device open until the camera is dropped, so stop + 1 s is labelled
# `expected_open_until_drop`; the release readings are drop + 1 s and exit
# + 1 s. Each is the first reading whose scan began at or after the event
# + 1 s, and counts only if that scan ended no later than 1.5 s after the
# event and the probe saw the example hold the device while it streamed;
# otherwise it is `unknown`, with the reason.
#
# Environment, for showing the runner without a camera only; each one set
# is printed as `override=` at the start of `case` and `system-rate`:
#   SPIKE_S3_LIMIT_SECONDS  outside limit per run (default 60)
#   SPIKE_S3_EXAMPLE        the example binary (default: the release build)
#   SPIKE_S3_PROBE          the probe (default: scripts/camera_in_use_linux.sh)
#   SPIKE_S3_SETTLE_SECONDS wait before the crash-trace scan (default 10)
#   SPIKE_S3_SYS_MODULE     where loaded modules are listed (default /sys/module)
#   SPIKE_S3_PROC_MODULES   the kernel's module list (default /proc/modules)
#   SPIKE_S3_REGULAR_FILE_DEVICE=1  accepts a regular file at /dev/video<n>
# The last three are refused when /dev/video<n> is a real character device.
#
# Exit status: 0 the run was measured (its own result is in `exit=`); 1
# `list` failed; 2 usage; 3 a guard refused.
# `case` and `system-rate` refuse unless GARIM_OPEN_REAL_CAMERA is set as
# .claude/rules/engineering.md asks; `list` opens each node, starts no stream.

set -euo pipefail

# Absolute before the run changes its working directory to the scratch one.
absolute() {
  case "$1" in /*) echo "$1" ;; *) echo "$PWD/$1" ;; esac
}

self=$(absolute "$0")
root=$(cd "$(dirname "$self")/.." && pwd -P)
limit=${SPIKE_S3_LIMIT_SECONDS:-60}
settle=${SPIKE_S3_SETTLE_SECONDS:-10}
example=$(absolute "${SPIKE_S3_EXAMPLE:-$root/target/release/examples/spike_s3}")
probe=$(absolute "${SPIKE_S3_PROBE:-$root/scripts/camera_in_use_linux.sh}")
sys_module=$(absolute "${SPIKE_S3_SYS_MODULE:-/sys/module}")
proc_modules=$(absolute "${SPIKE_S3_PROC_MODULES:-/proc/modules}")
apport_log=/var/log/apport.log
core_pattern_file=/proc/sys/kernel/core_pattern

usage() {
  sed -n '12,14p' "$self" | sed 's/^#   /usage: /' >&2
  exit 2
}

refuse() {
  echo "run_spike_s3_linux.sh: $*" >&2
  exit 3
}

deviation=0
if [ "${1-}" = "--crash-report-deviation-approved" ]; then
  deviation=1
  shift
fi
[ $# -ge 2 ] || usage
# Checked before anything is made: asked of git, which must be there, and
# by a search for `.git` in the parents, because git also fails (exit 128)
# on a repository it refuses to read, such as one of another owner.
command -v git >/dev/null || refuse "git is needed to check that the scratch directory lies outside a work tree"
parent=$1
while [ ! -e "$parent" ]; do parent=$(dirname "$parent"); done
parent=$(cd "$parent" && pwd -P) || refuse "cannot resolve the scratch directory's parent: $1"
if git -C "$parent" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  refuse "the scratch directory must lie outside any git repository: $1"
fi
dir=$parent
while :; do
  [ ! -e "$dir/.git" ] || refuse "the scratch directory must lie outside any git repository: $dir/.git"
  [ "$dir" != / ] || break
  dir=$(dirname "$dir")
done
mkdir -p "$1"
scratch=$(cd "$1" && pwd -P)
cd "$scratch"
mode=$2
shift 2

now_ms() {
  local micros=${EPOCHREALTIME//[!0-9]/}
  echo $((micros / 1000))
}

# `device_path <n>`: /dev/video<n>, or usage; refuses unless it is a
# character device.
device_path() {
  [[ $1 =~ ^(0|[1-9][0-9]*)$ ]] || usage
  echo "/dev/video$1"
}

# The testing variables that bypass a device check are refused on a real
# device, so that they cannot hide a loaded `v4l2loopback` there.
check_device() {
  local name
  if [ -c "$1" ]; then
    for name in SPIKE_S3_SYS_MODULE SPIKE_S3_PROC_MODULES SPIKE_S3_REGULAR_FILE_DEVICE; do
      [ -z "${!name+set}" ] || refuse "$name is for testing only and is refused with the character device $1"
    done
    return
  fi
  { [ "${SPIKE_S3_REGULAR_FILE_DEVICE-}" = 1 ] && [ -f "$1" ]; } || refuse "$1 is not a character device"
}

print_overrides() {
  env | LC_ALL=C sort | sed -n 's/^SPIKE_S3_/override=SPIKE_S3_/p'
}

# --- guards -------------------------------------------------------------

# The real user's home, from the password database, as apport finds it.
real_home() {
  getent passwd "$(id -u)" | cut -d : -f 6
}

# `ignore_entry <ignore file> <program>`: `listed`, `missing`, `absent` (no
# file) or `unparseable`, then the program's mtime, matched as apport's
# `check_ignored` does; fails when it cannot tell.
ignore_entry() {
  python3 - "$1" "$2" <<'PY'
import os, sys, xml.dom.minidom
ignore_file, program = sys.argv[1], sys.argv[2]
mtime = int(os.stat(program).st_mtime)
try:
    dom = xml.dom.minidom.parse(ignore_file)
except FileNotFoundError:
    print("absent", mtime)
    sys.exit()
except Exception:
    print("unparseable", mtime)
    sys.exit()
for ignore in dom.getElementsByTagName("ignore"):
    if ignore.getAttribute("program") == program:
        try:
            if float(ignore.getAttribute("mtime")) >= mtime:
                print("listed", mtime)
                sys.exit()
        except ValueError:
            pass
print("missing", mtime)
PY
}

# `guard_binary <path>`: apport must ignore a crash of this binary.
guard_binary() {
  local binary ignore_file entry state line rebuilt
  binary=$(readlink -f -- "$1") || refuse "cannot resolve $1"
  ignore_file=$(real_home)
  [ -n "$ignore_file" ] || refuse "cannot find the home directory apport reads"
  ignore_file=$ignore_file/.apport-ignore.xml
  entry=$(ignore_entry "$ignore_file" "$binary") ||
    refuse "cannot compare $ignore_file with the mtime of $binary (python3 is needed)"
  state=${entry% *}
  echo "crash_binary=$binary apport_ignore=$state"
  [ "$state" != listed ] || return 0
  line="<ignore program=\"$binary\" mtime=\"${entry#* }\"/>"
  rebuilt="(a rebuild changes the mtime, so the entry is needed again after each build)"
  if [ "$state" = absent ]; then
    refuse "apport is not told to ignore a crash of $binary; create $ignore_file with: <?xml version=\"1.0\" ?><apport>$line</apport> $rebuilt"
  fi
  refuse "apport is not told to ignore a crash of $binary ($state); put inside <apport> in $ignore_file: $line $rebuilt"
}

guard_units() {
  local unit state
  for unit in apport-autoreport.path apport-autoreport.timer whoopsie.service; do
    state=$(systemctl is-active "$unit" 2>/dev/null || true)
    echo "unit=$unit state=${state:-unknown}"
    case "$state" in
      "" | active | activating | reloading) refuse "$unit is ${state:-unknown}" ;;
    esac
  done
  echo "unit=whoopsie.path state=$(systemctl is-active whoopsie.path 2>/dev/null || true) (printed only)"
  [ ! -e /var/lib/apport/autoreport ] || refuse "/var/lib/apport/autoreport exists: automatic reporting is on"
  echo "autoreport_flag=absent"
}

guard_gnome() {
  local value
  if value=$(gsettings get org.gnome.desktop.privacy report-technical-problems 2>"$scratch/gsettings.err") &&
    [ ! -s "$scratch/gsettings.err" ]; then
    :
  else
    value=unknown
  fi
  echo "report_technical_problems=$value"
  [ "$value" = "false" ] || refuse "GNOME's report-technical-problems is $value: $(cat "$scratch/gsettings.err")"
}

# `guard_crash_reports <binary>`
guard_crash_reports() {
  local pattern
  ulimit -c 0
  echo "ulimit_c=$(ulimit -c)"
  [ "$(ulimit -c)" = 0 ] || refuse "core dumps are not off"
  pattern=$(cat "$core_pattern_file" 2>/dev/null) || refuse "cannot read $core_pattern_file"
  echo "core_pattern=$pattern"
  case "$pattern" in
    # The program itself, not a longer name that starts the same.
    "|/usr/share/apport/apport" | "|/usr/share/apport/apport "*) ;;
    "|"*) refuse "core_pattern pipes to a program other than apport: $pattern" ;;
  esac
  [ "$deviation" = "1" ] || refuse "apport stays on and logs crashed command lines; pass --crash-report-deviation-approved on the maintainer's word"
  echo "crash_report_deviation=approved"
  guard_binary "$1"
  guard_units
  guard_gnome
}

guard_no_loopback() {
  [ ! -e "$sys_module/v4l2loopback" ] || refuse "v4l2loopback is loaded ($sys_module); Garim Camera cannot be excluded on Linux"
  [ -r "$proc_modules" ] || refuse "cannot read $proc_modules"
  ! grep -q '^v4l2loopback ' "$proc_modules" || refuse "v4l2loopback is loaded ($proc_modules); Garim Camera cannot be excluded on Linux"
  echo "v4l2loopback=absent"
}

# `guard_capture <binary>`
guard_capture() {
  print_overrides
  guard_crash_reports "$1"
  guard_no_loopback
}

# `pipewire_states <device path> <pw-dump file>`: two words, the states of
# the `Video/Source` nodes for that path (comma separated, or `unknown`
# when there is none or the dump cannot be read), then which running node
# blocks the run: `v4l2`, `pathless` (no `api.v4l2.path`, as a libcamera
# node), `none` (only when a node for the path was found) or `unknown`.
pipewire_states() {
  python3 - "$1" "$2" <<'PY' 2>/dev/null || echo "unknown unknown"
import json, sys
path, dump = sys.argv[1], sys.argv[2]
try:
    with open(dump, encoding="utf-8") as file:
        objects = json.load(file)
    if not isinstance(objects, list):
        raise ValueError
except Exception:
    print("unknown unknown")
    sys.exit()
states, blocking = [], ""
for item in objects:
    if not isinstance(item, dict) or item.get("type") != "PipeWire:Interface:Node":
        continue
    info = item.get("info") or {}
    props = info.get("props") or {}
    if props.get("media.class") != "Video/Source":
        continue
    state = info.get("state")
    if props.get("api.v4l2.path") == path:
        states.append(str(state))
        if state == "running":
            blocking = blocking or "v4l2"
    elif "api.v4l2.path" not in props and state == "running":
        blocking = blocking or "pathless"
print(",".join(states) or "unknown", blocking or ("none" if states else "unknown"))
PY
}

guard_pipewire() {
  local reading=unknown
  if pw-dump >"$scratch/pw-dump.json" 2>"$scratch/pw-dump.err"; then
    reading=$(pipewire_states "$1" "$scratch/pw-dump.json")
  else
    reading="unknown unknown"
  fi
  echo "pipewire_state=${reading% *} pipewire_running=${reading#* }"
  case "${reading#* }" in
    v4l2) refuse "PipeWire streams from $1 for someone else" ;;
    pathless) refuse "a PipeWire camera node without a V4L2 path is running; it may hold $1" ;;
  esac
}

print_device_state() {
  echo "--- device state before the run"
  v4l2-ctl -d "$1" --get-fmt-video --get-parm 2>&1 || echo "device_state=unknown (exit $?)"
}

# The example refuses `open` by itself; this also covers `system-rate`,
# where v4l2-ctl opens the device (.claude/rules/engineering.md,
# "Checks on a real camera"). The script never sets the variable.
guard_real_camera() {
  [ "${GARIM_OPEN_REAL_CAMERA-}" = "the-developer-is-present" ] ||
    refuse "GARIM_OPEN_REAL_CAMERA is not set as .claude/rules/engineering.md asks: this mode opens the camera"
  echo "real_camera_gate=set"
}

# --- crash traces ---------------------------------------------------------

list_traces() {
  {
    find /var/crash /var/lib/systemd/coredump -type f 2>/dev/null || true
    find "$scratch" -maxdepth 1 -type f -name 'core*' 2>/dev/null || true
  } | LC_ALL=C sort
}

log_lines() {
  if [ -r "$apport_log" ]; then wc -l <"$apport_log"; else echo unknown; fi
}

# `scan_traces`: new crash traces and apport log lines since
# <scratch>/traces.before and $log_before.
scan_traces() {
  local file found=0 log_after
  echo "settle_seconds=$settle"
  sleep "$settle"
  list_traces >"$scratch/traces.after"
  while IFS= read -r file; do
    found=1
    echo "new_trace=$file size=$(stat -c %s "$file" 2>/dev/null || echo unknown)"
  done < <(LC_ALL=C comm -13 "$scratch/traces.before" "$scratch/traces.after")
  echo "new_traces=$found"
  log_after=$(log_lines)
  echo "apport_log_lines_before=$log_before after=$log_after"
  if [ "$log_before" != unknown ] && [ "$log_after" != unknown ] && [ "$log_after" -gt "$log_before" ]; then
    tail -n +"$((log_before + 1))" "$apport_log" | sed 's/^/new_apport_log_line=/'
  fi
}

start_trace_scan() {
  list_traces >"$scratch/traces.before"
  log_before=$(log_lines)
}

# --- the probe ------------------------------------------------------------

probe_pid=
stop_probe() {
  if [ -n "$probe_pid" ]; then
    kill "$probe_pid" 2>/dev/null || true
    wait "$probe_pid" 2>/dev/null || true
    probe_pid=
  fi
}
trap stop_probe EXIT

# Probe lines: wall_ms (scan start), example, others, unreadable, end_ms.

# `reading_before <log> <wall ms>`: the last reading whose scan ended before
# that time, without its timestamps, or `unknown`.
reading_before() {
  awk -F '\t' -v t="$2" '
    { split($5, e, "=") } e[2] + 0 < t { line = $2 " " $3 " " $4 }
    END { print (line != "" ? line : "unknown") }
  ' "$1"
}

# `example_between <log> <from ms> <to ms>`: 1 if a reading in that span
# saw the example hold the device, else 0 if one saw it not, else unknown.
example_between() {
  awk -F '\t' -v from="$2" -v to="$3" '
    BEGIN { s = "unknown" }
    { split($1, a, "="); ms = a[2] + 0 }
    ms >= from && ms <= to {
      if ($2 == "example=1") s = "1"
      else if ($2 == "example=0" && s != "1") s = "0"
    }
    END { print s }
  ' "$1"
}

# `reading_after <log> <event ms>`: the first reading whose scan began at
# or after event + 1 s, with its delay; `unknown (…)` when there is none or
# its scan ended more than 1.5 s after the event.
reading_after() {
  awk -F '\t' -v t="$2" '
    { split($1, a, "="); split($5, e, "=") }
    a[2] + 0 >= t + 1000 {
      delay = e[2] - t
      if (delay > 1500) print "unknown (the probe'"'"'s reading came " delay " ms after the event)"
      else print $2 " " $3 " " $4 " after_ms=" delay
      found = 1; exit
    }
    END { if (!found) print "unknown (no reading after the event)" }
  ' "$1"
}

# `wall_of <output> <key>`: wall_ms of the first `<key> ... wall_ms=` line.
wall_of() {
  sed -n "s/^$2 .*wall_ms=\\([0-9]*\\).*/\\1/p" "$1" | head -n 1
}

# --- one limited run ------------------------------------------------------

# `run_limited <name> <command...>`: runs it in the background with stdout
# and stderr in <scratch>/<name>.out and .err and its PID in <name>.pid;
# ends it with `kill -9` after $limit s. Sets `status`, `killed`,
# `start_ms` and `exit_ms`.
run_limited() {
  local name=$1 pid timer
  shift
  rm -f "$scratch/$name.killed"
  start_ms=$(now_ms)
  "$@" >"$scratch/$name.out" 2>"$scratch/$name.err" &
  pid=$!
  # Renamed into place, so the probe never reads half a line.
  echo "$pid" >"$scratch/$name.pid.new" && mv "$scratch/$name.pid.new" "$scratch/$name.pid"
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

guest_note() {
  echo "guest_note=figures from a virtual machine with USB passthrough; compare nokhwa with v4l2-ctl here, do not carry absolute figures over"
}

# --- nokhwa's format table ------------------------------------------------

# The V4L2 four-character code nokhwa asks for, from `frameformat_to_fourcc`
# in nokhwa-bindings-linux 0.1.4, src/lib.rs L931-940 (its inverse,
# `fourcc_to_frameformat`, is L919-929). Only the two labels this spike
# measures are accepted.
nokhwa_fourcc() {
  case "$1" in
    MJPEG) echo MJPG ;;
    YUYV) echo YUYV ;;
    *) usage ;;
  esac
}

# `offers_at_30 <formats file> <fourcc> <W>x<H>`: whether the
# `--list-formats-ext` listing offers that code at that size at 30 fps.
offers_at_30() {
  awk -v fcc="'$2'" -v size="$3" '
    /\[[0-9]+\]: / { f = $2 }
    /Size: / { s = $NF }
    /Interval: / && /\(30\.000 fps\)/ && f == fcc && s == size { found = 1 }
    END { exit !found }
  ' "$1"
}

# --- modes ----------------------------------------------------------------

mode_list() {
  local index status=0
  [ $# -eq 0 ] || usage
  [ -x "$example" ] || refuse "build the example first: $example"
  "$example" list >"$scratch/list.out" 2>"$scratch/list.err" || status=$?
  cat "$scratch/list.out"
  if [ "$status" != 0 ]; then
    echo "list_failed=exit $status"
    sed 's/^/list_stderr=/' "$scratch/list.err"
    exit 1
  fi
  while IFS= read -r index; do
    echo "formats_of=/dev/video$index"
    v4l2-ctl -d "/dev/video$index" --list-formats-ext 2>&1 || echo "formats=unknown (exit $?)"
  done < <(awk -F '\t' '$1 ~ /^index=[0-9]+$/ { sub("^index=", "", $1); print $1 }' "$scratch/list.out")
}

print_readings() {
  local log=$1 out=$2 opened streaming stopping stopped dropped seen
  local stop_reading drop_reading exit_reading never
  opened=$(wall_of "$out" start=create)
  streaming=$(wall_of "$out" done=open_stream)
  stopping=$(wall_of "$out" start=stop_stream)
  stopped=$(wall_of "$out" done=stop_stream)
  dropped=$(wall_of "$out" done=drop)
  echo "probe_before_open=$(reading_before "$log" "${opened:-$exit_ms}")"
  if [ -n "$streaming" ]; then
    seen=$(example_between "$log" "$streaming" "${stopping:-$exit_ms}")
  else
    seen="not reached"
  fi
  echo "probe_example_while_streaming=$seen"
  stop_reading="not reached"
  [ -z "$stopped" ] || stop_reading=$(reading_after "$log" "$stopped")
  echo "probe_stop_plus_1s_expected_open_until_drop=$stop_reading"
  # A release reading of 0 means something only from a probe that was seen
  # to read 1 for the example while it streamed.
  never="unknown (the probe never saw the example hold the device)"
  drop_reading=$never exit_reading=$never
  if [ "$seen" = "1" ]; then
    drop_reading="not reached"
    [ -z "$dropped" ] || drop_reading=$(reading_after "$log" "$dropped")
    exit_reading=$(reading_after "$log" "$exit_ms")
  fi
  echo "probe_drop_plus_1s=$drop_reading"
  if [ "$killed" = "1" ]; then
    echo "probe_after_kill_plus_1s=$exit_reading"
  else
    echo "probe_exit_plus_1s=$exit_reading"
  fi
}

check_case_words() {
  case "${1-}" in
    highest-rate | none) [ $# -eq 1 ] || usage ;;
    closest)
      { [ $# -eq 3 ] && [[ $2 =~ ^[1-9][0-9]*x[1-9][0-9]*$ ]]; } || usage
      nokhwa_fourcc "$3" >/dev/null
      ;;
    *) usage ;;
  esac
}

# `closest_offered <W>x<H> <label>`: whether the device lists nokhwa's code
# for the label at that size at 30 fps; prints `not_applicable=` if not.
closest_offered() {
  local fourcc
  fourcc=$(nokhwa_fourcc "$2")
  echo "closest_fourcc=$fourcc"
  v4l2-ctl -d "$path" --list-formats-ext >"$scratch/formats.txt" 2>"$scratch/formats.err" ||
    refuse "the format listing failed: $(cat "$scratch/formats.err")"
  if ! offers_at_30 "$scratch/formats.txt" "$fourcc" "$1"; then
    echo "not_applicable=the device does not list $fourcc at $1 at 30 fps"
    return 1
  fi
}

mode_case() {
  [ $# -ge 2 ] || usage
  path=$(device_path "$1")
  shift
  check_case_words "$@"
  check_device "$path"
  guard_real_camera
  [ -x "$example" ] || refuse "build the example first: $example"
  guard_capture "$example"
  if [ "$1" = "closest" ] && ! closest_offered "$2" "$3"; then
    echo "case=closest"
    return 0
  fi
  guard_pipewire "$path"
  print_device_state "$path"
  start_trace_scan
  : >"$scratch/example.pid"
  "$probe" "$path" --poll 100 --pid "$scratch/example.pid" >"$scratch/probe.log" 2>"$scratch/probe.err" &
  probe_pid=$!
  sleep 1
  if ! kill -0 "$probe_pid" 2>/dev/null || [ ! -s "$scratch/probe.log" ]; then
    refuse "the probe is not reading, so the example is not started: $(cat "$scratch/probe.err")"
  fi
  run_limited example "$example" open --index "${path#/dev/video}" "$@"
  case "$status" in
    101) echo "exit_meaning=panic; the last start=/done= pair names the step" ;;
    134) echo "exit_meaning=abort; the last start=/done= pair names the step" ;;
  esac
  if grep -qi 'device or resource busy' "$scratch/example.err"; then
    echo "failure_kind=environment (the device was busy), not a result about nokhwa"
  fi
  sleep 3
  stop_probe
  echo "--- example stdout"
  cat "$scratch/example.out"
  echo "--- example stderr"
  cat "$scratch/example.err"
  echo "--- probe"
  print_readings "$scratch/probe.log" "$scratch/example.out"
  echo "--- crash traces"
  scan_traces
  guest_note
}

mode_system_rate() {
  local size fps pixel_format width height last stream
  [ $# -eq 4 ] || usage
  path=$(device_path "$1")
  size=$2 fps=$3 pixel_format=$4
  [[ $size =~ ^[1-9][0-9]*x[1-9][0-9]*$ ]] || usage
  [[ $fps =~ ^[1-9][0-9]*$ ]] || usage
  [[ $pixel_format =~ ^[A-Z0-9]{4}$ ]] || usage
  width=${size%x*} height=${size#*x}
  check_device "$path"
  guard_real_camera
  command -v v4l2-ctl >/dev/null || refuse "v4l2-ctl is not installed"
  guard_capture "$(command -v v4l2-ctl)"
  guard_pipewire "$path"
  print_device_state "$path"
  start_trace_scan
  # No --stream-to: nothing is written.
  run_limited v4l2ctl v4l2-ctl -d "$path" \
    --set-fmt-video="width=$width,height=$height,pixelformat=$pixel_format" \
    --set-parm="$fps" --stream-mmap --stream-count=300
  # Each dequeued buffer prints `<`; the rate follows on some lines.
  for stream in out err; do
    echo "v4l2ctl_${stream}_frames=$(tr -cd '<' <"$scratch/v4l2ctl.$stream" | wc -c)"
    last=$(tr '\r' '\n' <"$scratch/v4l2ctl.$stream" | grep -E '<.* fps' | tail -n 1 || true)
    echo "v4l2ctl_${stream}_last_rate=$(printf '%s\n' "$last" | sed -n 's/.* \([0-9.]*\) fps.*/\1/p')"
  done
  echo "--- v4l2-ctl stdout (without the frame marks)"
  tr -d '<' <"$scratch/v4l2ctl.out"
  echo "--- v4l2-ctl stderr (without the frame marks)"
  tr -d '<' <"$scratch/v4l2ctl.err"
  echo "run_elapsed_ms=$((exit_ms - start_ms))"
  echo "--- crash traces"
  scan_traces
  guest_note
}

case "$mode" in
  list) mode_list "$@" ;;
  case) mode_case "$@" ;;
  system-rate) mode_system_rate "$@" ;;
  *) usage ;;
esac
