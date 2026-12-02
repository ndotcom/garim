#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Runner of spike S3, Linux part (ADR-0008): runs one capture case of
# `crates/garim-capture/examples/spike_s3.rs` (the capture trait, ADR-0013),
# or `v4l2-ctl`'s reading of the same device, with the in-use probe
# `scripts/camera_in_use_linux.sh` beside it, under the guards below. Run
# inside the Linux guest; bash 5, GNU coreutils, no root. The example names
# a device by its node path, so <n> is passed to it as /dev/video<n>.
# `scripts/test_run_spike_s3_linux.sh` checks the helpers that read output.
#
#   run_spike_s3_linux.sh [--crash-report-deviation-approved] <scratch dir> list
#   run_spike_s3_linux.sh [--crash-report-deviation-approved] <scratch dir> case <n> <width>x<height> <fps|max>
#   run_spike_s3_linux.sh [--crash-report-deviation-approved] <scratch dir> watch <n> <width>x<height> <fps>
#   run_spike_s3_linux.sh [--crash-report-deviation-approved] <scratch dir> system-rate <n> <width>x<height> <fps> <pixel format>
#
# <n> is the number of /dev/video<n> (`0` or digits without a leading
# zero), which must be a character device. In `case`, `max` asks for the
# highest rate a format of that size lists; the backend chooses YUYV or
# Motion-JPEG by size and rate. Build the example first:
#   cargo build --release -p garim-capture --example spike_s3
#
# The scratch directory lies outside any git work tree (asked of git, and
# the parents are also searched for a `.git` entry, so a git that fails
# cannot pass it); runs happen with it as the working directory, and logs go
# there (they hold timings, sizes and counts, never a pixel). The runner
# removes only its own marker file, `<run>.killed`, and nothing else.
#
# Crash guard, before `case`, `watch` and `system-rate`, which open the
# camera (read from apport 2.34.1 in the guest). `ulimit -c 0` is applied
# and must read 0. Then `core_pattern` decides, by its first characters:
#   - `|/usr/share/apport/apport` (the program itself, alone or followed by
#     a space): --crash-report-deviation-approved is required, which only
#     the maintainer's own message allows, because apport stays on and
#     writes the crashed command line to /var/log/apport.log (ADR-0008 says
#     error reports are switched off);
#   - any other `|`, or `@`: refused, with the flag or without it;
#   - anything else names a file (or is empty), which the limit of 0 stops:
#     `crash_collector=none` is printed and the flag is not needed.
# In each branch that is not refused the checks below are printed and
# required, and a reading that cannot be taken refuses. apport skips an
# executable listed in `~/.apport-ignore.xml` with an `mtime` not older
# than the executable's (`apport/report.py` L1383-1436, called at
# `/usr/share/apport/apport` L1150 before a report is created). That entry
# is the one condition that does not depend on how apport classifies the
# binary (packaged or not, L1130-1137), so it is required for the binary
# about to run, the example or `v4l2-ctl`. An upload needs a `.upload`
# marker beside the report (`apport/fileutils.py` L202-211), which
# `whoopsie` looks for.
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
# /var/crash. Crash traces (/var/crash, /var/lib/systemd/coredump, core
# files in the scratch directory, /var/log/apport.log) are listed before
# and after a run, and `core_pattern` is read again after it: a value that
# differs prints `core_pattern_changed=1` and `failure=core_pattern changed
# during the run`.
#
# Garim Camera's own device is refused before the runner's own `v4l2-ctl`
# opens it (the device state, and `system-rate`'s stream): with
# `v4l2loopback` any open can take the image-loading role from a running
# writer (`crates/garim-capture/src/linux/nodes.rs`). The device is known
# by its sysfs name, /sys/class/video4linux/video<n>/name, being the label
# `Garim Camera` (with or without the one newline the kernel prints); a
# name that cannot be read refuses too, since judging by driver and card
# would itself open the node. Other loopback devices are not refused. The
# example's listing and opens need no such guard: the backend refuses the
# device itself.
#
# Before a run, a running `Video/Source` node in `pw-dump` (read with
# python3) refuses when its `api.v4l2.path` is this device or it has none
# (a libcamera node may hold the same camera). `pipewire_running=none` is
# printed only when a node for this path was found; otherwise the reading
# is `unknown` and the run goes on, and the example's `error=Busy` at
# `error_step=open` is then an environment failure. The device's current
# format and rate are printed before every run, so that what the backend
# set can be told from what was set before.
#
# A `case` or `system-rate` run still alive after the limit is ended with
# `kill -9`; that is a failure ("a call that does not return", ADR-0008).
# The example's exit statuses are named in `exit_meaning=` lines; after a
# panic (101) or an abort (134) the last `start=`/`done=` pair names the
# step.
#
# The probe must be reading before the example starts; it learns the
# example's PID from `<scratch>/example.pid`. `case` prints the last reading
# before the run, whether the example was seen holding the device while it
# streamed (`done=first_frame` to `start=close`), and the release readings
# at `done=close` + 1 s and at exit + 1 s. A release reading is the first
# reading whose scan began at or after the event + 1 s, and counts only if
# that scan ended no later than 1.5 s after the event and the probe saw the
# example hold the device while it streamed; otherwise it is `unknown`,
# with the reason.
#
# `watch` keeps the camera open and passes this script's standard input to
# the example, which reads `close`, `open` and `quit` there; it has no time
# limit. The example's output is shown as it comes and kept in
# `<scratch>/watch.out`. Do not wrap an interactive `watch` in `timeout`: it
# would be moved off the terminal. To end it early press Ctrl-C once; the
# report takes about 12 s. On INT or TERM the runner sends TERM to the
# example, waits for it, prints the same report as after `quit` and ends
# with `watch_ended_by=signal`. For each stream k (from the k-th
# `generation_change` to the first `start=close` or `error=` after it):
# `probe_watch_streaming_<k>`; after a close `probe_close_plus_1s_<k>`;
# after an error `probe_error_plus_1s_<k>` and
# `probe_released_after_error_<k>`, the readings that saw the example hold
# the device, of all readings, from `closed` to the next `start=open` (a
# few are expected: while it waits the example lists the devices every
# 250 ms, which opens each node for a moment). Then `probe_exit_plus_1s`.
#
# Environment, for showing the runner without a camera only; each one set
# is printed as `override=` at the start of `case`, `watch` and
# `system-rate`:
#   SPIKE_S3_LIMIT_SECONDS  outside limit per run (default 60)
#   SPIKE_S3_EXAMPLE        the example binary (default: the release build)
#   SPIKE_S3_PROBE          the probe (default: scripts/camera_in_use_linux.sh)
#   SPIKE_S3_SETTLE_SECONDS wait before the crash-trace scan (default 10)
#   SPIKE_S3_REGULAR_FILE_DEVICE=1  accepts a regular file at /dev/video<n>
# The last one is refused when /dev/video<n> is a real character device.
#
# Exit status: 0 the run was measured (its own result is in `exit=`; a
# `failure=` line says it does not count); 1 `list` failed; 2 usage; 3 a
# guard refused. `case`, `watch` and `system-rate` refuse unless
# GARIM_OPEN_REAL_CAMERA is set as .claude/rules/engineering.md asks;
# `list` opens each node, starts no stream.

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
video4linux=/sys/class/video4linux
apport_log=/var/log/apport.log
core_pattern_file=/proc/sys/kernel/core_pattern
# Set by `guard_crash_reports`, compared by `recheck_core_pattern`, which
# sets `core_pattern_rechecked` once it has printed.
core_pattern_before=
core_pattern_rechecked=

usage() {
  sed -n '12,15p' "$self" | sed 's/^#   /usage: /' >&2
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

# `device_path <n>`: /dev/video<n>, or usage. `check_device` tests what
# the path is.
device_path() {
  [[ $1 =~ ^(0|[1-9][0-9]*)$ ]] || usage
  echo "/dev/video$1"
}

# The testing variable that accepts a regular file is refused on a real
# device, so that a run on a camera cannot be mistaken for a shown one.
check_device() {
  if [ -c "$1" ]; then
    [ -z "${SPIKE_S3_REGULAR_FILE_DEVICE+set}" ] || refuse "SPIKE_S3_REGULAR_FILE_DEVICE is for testing only and is refused with the character device $1"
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
  core_pattern_before=$pattern
  # The flag is needed only while crashes go to apport (the maintainer's
  # decision, docs/roadmap.md, "Decisions of 2026-12-02, housekeeping"). A
  # pipe is not stopped by the core limit (core(5): "The RLIMIT_CORE limit
  # is not enforced for core dumps that are piped to a program via this
  # mechanism"), so any other program is refused. Linux 7.0 also accepts a
  # pattern that starts with `@` (a dump sent to a socket) while its core(5)
  # does not describe that form; it is refused rather than interpreted.
  # The ignore entry is still required with a file pattern: apport writes
  # its pipe back into core_pattern when it is started again during a run
  # (`systemctl restart apport.service` does so on Ubuntu 26.04).
  case "$pattern" in
    # The program itself, not a longer name that starts the same.
    "|/usr/share/apport/apport" | "|/usr/share/apport/apport "*)
      [ "$deviation" = "1" ] || refuse "apport stays on and logs crashed command lines; pass --crash-report-deviation-approved on the maintainer's word, or switch apport off for the run so that core_pattern names a file"
      echo "crash_report_deviation=approved"
      ;;
    "|"*) refuse "core_pattern pipes to a program other than apport: $pattern" ;;
    "@"*) refuse "core_pattern sends dumps to a socket: $pattern" ;;
    "") echo "crash_collector=none (core_pattern is empty; the core limit is 0)" ;;
    *) echo "crash_collector=none (core_pattern names a file; the core limit is 0)" ;;
  esac
  if [ "$deviation" = "1" ] && [ "${pattern:0:1}" != "|" ]; then
    echo "crash_report_deviation=not needed"
  fi
  guard_binary "$1"
  guard_units
  guard_gnome
}

# `guard_not_garim_camera <sysfs root> <n>`: refuses when video<n>'s name
# is Garim Camera's label or cannot be read (header). The label is
# compared as the backend's `is_garims_name` does: exactly, or followed by
# one newline.
guard_not_garim_camera() {
  local file=$1/video$2/name name
  # The `x` keeps every trailing newline from `$(...)`, so that only one
  # is taken off.
  name=$(cat "$file" 2>/dev/null && echo x) || refuse "cannot read $file, so Garim Camera cannot be excluded"
  name=${name%x}
  name=${name%$'\n'}
  [ "$name" != "Garim Camera" ] || refuse "video$2 is Garim Camera; the runner does not open it"
  echo "garim_camera=not video$2"
}

# `guard_capture <binary>`
guard_capture() {
  print_overrides
  guard_crash_reports "$1"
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

# The PID of the example or `v4l2-ctl` while it runs, cleared as soon as
# it is reaped, so that nothing signals a PID the system has given to
# another process. A runner ended by a signal it does not trap leaves no
# stream running, and still reads `core_pattern` again when a guard had
# read it and no report has.
example_pid=
clean_up() {
  if [ -n "$example_pid" ]; then
    kill -TERM "$example_pid" 2>/dev/null || true
  fi
  stop_probe
  if [ -n "$core_pattern_before" ] && [ -z "$core_pattern_rechecked" ]; then
    recheck_core_pattern || true
  fi
}
trap clean_up EXIT

# `start_probe <device path>`: the probe, reading every 100 ms, learns the
# example's PID from <scratch>/example.pid; the example is not started
# unless the probe is reading.
start_probe() {
  : >"$scratch/example.pid"
  "$probe" "$1" --poll 100 --pid "$scratch/example.pid" >"$scratch/probe.log" 2>"$scratch/probe.err" &
  probe_pid=$!
  sleep 1
  if ! kill -0 "$probe_pid" 2>/dev/null || [ ! -s "$scratch/probe.log" ]; then
    refuse "the probe is not reading, so the example is not started: $(cat "$scratch/probe.err")"
  fi
}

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

# `wall_of <output> <key> [k]`: wall_ms of the k-th (default first)
# `<key> ... wall_ms=` line, or nothing. <key> is a basic regular
# expression; `.*` may be empty, as in `generation_change wall_ms=`.
wall_of() {
  sed -n "s/^$2 .*wall_ms=\\([0-9]*\\).*/\\1/p" "$1" | sed -n "${3:-1}p"
}

# `watch_readings <probe log> <watch output> <exit ms>`: the counts, then
# for each stream k, from the k-th `generation_change` to the first
# `start=close` or `error=` line after it in file order (`close` typed
# twice prints two `start=close` lines, so the end is found by line, not
# by index), or to the exit: whether the probe saw the example hold the
# device, and after the end the release readings. Reads no globals.
watch_readings() {
  local log=$1 out=$2 exit_ms=$3 changes closes errors k from window
  local kind end closed_ms freed_ms open_ms listed_ms note
  changes=$(grep -c '^generation_change ' "$out" || true)
  closes=$(grep -c '^start=close ' "$out" || true)
  errors=$(grep -c '^error=' "$out" || true)
  echo "watch_generation_changes=$changes"
  echo "watch_closes=$closes"
  echo "watch_errors=$errors"
  k=1
  while [ "$k" -le "$changes" ]; do
    from=$(wall_of "$out" generation_change "$k")
    # One line: the end's kind and time, the first `done=close` after a
    # close, and after an error its `closed`, the next `start=open` and
    # the first `device_listed` (`-` for none).
    window=$(awk -v k="$k" '
      { t = "-"; if (match($0, /wall_ms=[0-9]+/)) t = substr($0, RSTART + 8, RLENGTH - 8) }
      /^generation_change / && ++g == k { inside = 1; next }
      inside == 1 && /^start=close / { kind = "close"; end = t; inside = 2; next }
      inside == 1 && /^error=/ { kind = "error"; end = t; inside = 2; next }
      inside == 2 && kind == "close" && /^done=close / && done == "" { done = t }
      inside == 2 && kind == "error" && /^closed / && freed == "" { freed = t }
      inside == 2 && freed != "" && /^start=open / && open == "" { open = t }
      inside == 2 && kind == "error" && /^device_listed / && listed == "" { listed = t }
      END {
        print (kind == "" ? "end" : kind), (end == "" ? "-" : end), (done == "" ? "-" : done),
          (freed == "" ? "-" : freed), (open == "" ? "-" : open), (listed == "" ? "-" : listed)
      }
    ' "$out")
    read -r kind end closed_ms freed_ms open_ms listed_ms <<<"$window"
    if [ "$end" = - ]; then end=$exit_ms; fi
    echo "probe_watch_streaming_$k=$(example_between "$log" "$from" "$end")"
    if [ "$kind" = close ]; then
      if [ "$closed_ms" = - ]; then
        echo "probe_close_plus_1s_$k=not reached"
      else
        echo "probe_close_plus_1s_$k=$(reading_after "$log" "$closed_ms")"
      fi
    elif [ "$kind" = error ]; then
      note=
      if [ "$listed_ms" != - ] && [ "$listed_ms" -le $((end + 1000)) ]; then
        note=" (reopened within that second)"
      fi
      echo "probe_error_plus_1s_$k=$(reading_after "$log" "$end")$note"
      if [ "$freed_ms" = - ]; then freed_ms=$end; fi
      if [ "$open_ms" = - ]; then open_ms=$exit_ms; fi
      echo "probe_released_after_error_$k=$(awk -F '\t' -v from="$freed_ms" -v to="$open_ms" '
        { split($1, a, "="); ms = a[2] + 0 }
        ms >= from && ms <= to { m++; if ($2 == "example=1") n++ }
        END { print (m ? (n + 0) " of " m : "unknown (no reading in the window)") }
      ' "$log")"
    fi
    k=$((k + 1))
  done
  echo "probe_exit_plus_1s=$(reading_after "$log" "$exit_ms")"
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
  example_pid=$pid
  # Renamed into place, so the probe never reads half a line.
  echo "$pid" >"$scratch/$name.pid.new" && mv "$scratch/$name.pid.new" "$scratch/$name.pid"
  (
    sleep "$limit"
    if kill -9 "$pid" 2>/dev/null; then : >"$scratch/$name.killed"; fi
  ) >/dev/null 2>&1 &
  timer=$!
  status=0
  wait "$pid" || status=$?
  example_pid=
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
  echo "guest_note=figures from a virtual machine with USB passthrough; compare the example with v4l2-ctl here, do not carry absolute figures over"
}

# `exit_meaning <status>`: what the example's exit status means, from
# `Failure::exit_status` in the example and the signals that can end it.
exit_meaning() {
  case "$1" in
    1) echo "exit_meaning=the example could not write its output" ;;
    2) echo "exit_meaning=the example refused its arguments" ;;
    3) echo "exit_meaning=permission was not given within the example's wait" ;;
    5) echo "exit_meaning=a capture error; error_step= names the step" ;;
    6) echo "exit_meaning=the device is not listed or excluded, or max was asked of a size no format has" ;;
    7) echo "exit_meaning=no capture backend, or a fatal capture error in watch" ;;
    101) echo "exit_meaning=panic; the last start=/done= pair names the step" ;;
    134) echo "exit_meaning=abort; the last start=/done= pair names the step" ;;
    143) echo "exit_meaning=ended by TERM, from the runner's trap or from outside" ;;
  esac
}

# `recheck_core_pattern`: a collector that appeared during the run (apport
# started again writes its pipe back) means the run does not count.
recheck_core_pattern() {
  local pattern
  # An unreadable file counts as changed: its value differs from any read.
  pattern=$(cat "$core_pattern_file" 2>/dev/null) || pattern="unknown (cannot read $core_pattern_file)"
  echo "core_pattern_after=$pattern"
  core_pattern_rechecked=1
  if [ "$pattern" != "$core_pattern_before" ]; then
    echo "core_pattern_changed=1"
    echo "failure=core_pattern changed during the run"
  fi
}

# --- modes ----------------------------------------------------------------

# The example's id of a device is its node path (the `unique_id=` field);
# its index in the listing is not the node's number.
mode_list() {
  local node status=0
  [ $# -eq 0 ] || usage
  [ -x "$example" ] || refuse "build the example first: $example"
  "$example" list >"$scratch/list.out" 2>"$scratch/list.err" || status=$?
  cat "$scratch/list.out"
  if [ "$status" != 0 ]; then
    echo "list_failed=exit $status"
    sed 's/^/list_stderr=/' "$scratch/list.err"
    exit 1
  fi
  while IFS= read -r node; do
    if [[ $node =~ ^/dev/video(0|[1-9][0-9]*)$ ]]; then
      echo "formats_of=$node"
      v4l2-ctl -d "$node" --list-formats-ext 2>&1 || echo "formats=unknown (exit $?)"
    else
      echo "formats_of=$node skipped=not a video node"
    fi
  done < <(awk -F '\t' '$1 ~ /^index=/ { sub("^unique_id=", "", $2); print $2 }' "$scratch/list.out")
}

# `print_readings <probe log> <example output>`: `case`'s readings. The
# example prints no marker for its device listing, which opens each node
# for a moment, so the reading before the run is the last one that ended
# before the example started.
print_readings() {
  local log=$1 out=$2 streaming closing closed seen close_reading exit_reading never
  streaming=$(wall_of "$out" done=first_frame)
  closing=$(wall_of "$out" start=close)
  closed=$(wall_of "$out" done=close)
  echo "probe_before_open=$(reading_before "$log" "$start_ms")"
  if [ -n "$streaming" ]; then
    seen=$(example_between "$log" "$streaming" "${closing:-$exit_ms}")
  else
    seen="not reached"
  fi
  echo "probe_example_while_streaming=$seen"
  # A release reading of 0 means something only from a probe that was seen
  # to read 1 for the example while it streamed.
  never="unknown (the probe never saw the example hold the device)"
  close_reading=$never exit_reading=$never
  if [ "$seen" = "1" ]; then
    close_reading="not reached"
    if [ -n "$closed" ]; then close_reading=$(reading_after "$log" "$closed"); fi
    exit_reading=$(reading_after "$log" "$exit_ms")
  fi
  echo "probe_close_plus_1s=$close_reading"
  if [ "$killed" = "1" ]; then
    echo "probe_after_kill_plus_1s=$exit_reading"
  else
    echo "probe_exit_plus_1s=$exit_reading"
  fi
}

# The arguments are checked before any device is touched; the backend
# chooses YUYV or Motion-JPEG by size and rate.
mode_case() {
  local size rate
  [ $# -eq 3 ] || usage
  path=$(device_path "$1")
  size=$2 rate=$3
  [[ $size =~ ^[1-9][0-9]*x[1-9][0-9]*$ ]] || usage
  [[ $rate =~ ^([1-9][0-9]*|max)$ ]] || usage
  check_device "$path"
  guard_real_camera
  [ -x "$example" ] || refuse "build the example first: $example"
  guard_capture "$example"
  guard_pipewire "$path"
  guard_not_garim_camera "$video4linux" "$1"
  print_device_state "$path"
  start_trace_scan
  start_probe "$path"
  run_limited example "$example" open "$path" "$size" "$rate"
  exit_meaning "$status"
  if grep -q '^error=Busy' "$scratch/example.err" && grep -q '^error_step=open' "$scratch/example.err"; then
    echo "failure_kind=environment (the device was busy)"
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
  recheck_core_pattern
  guest_note
}

# `end_watch <quit|signal>`: the one report of `watch`, for both ends, so
# that the signal path cannot run a second one.
end_watch() {
  # GNU tail with --pid ends by itself within about a second of the
  # example, so the example's last lines come before `exit=`.
  wait "$tail_pid" 2>/dev/null || true
  echo "exit=$status"
  exit_meaning "$status"
  sleep 2
  stop_probe
  echo "--- example stderr"
  cat "$scratch/watch.err"
  echo "--- probe"
  watch_readings "$scratch/probe.log" "$scratch/watch.out" "$exit_ms"
  echo "--- crash traces"
  scan_traces
  recheck_core_pattern
  echo "watch_ended_by=$1"
  guest_note
}

# Runs on INT or TERM during `watch`. The example, started with `&` by a
# script, ignores INT (bash manual, "Signals": "When job control is not in
# effect, asynchronous commands ignore SIGINT and SIGQUIT in addition to
# these inherited handlers"), so it is sent TERM, as GNU `timeout` passes a
# signal on to the command it runs (coreutils `src/timeout.c` L289-295 at
# ec239f7f, https://github.com/coreutils/coreutils/blob/ec239f7ff4ba5d118ff1f47b5a1dd414b8b68721/src/timeout.c#L289-L295).
# The `wait` the signal interrupted has returned with a status above 128
# (same section), and errexit holds in a trap, so every `kill` and `wait`
# here is guarded.
on_watch_signal() {
  trap - INT TERM
  if [ -n "$example_pid" ]; then
    kill -TERM "$example_pid" 2>/dev/null || true
    status=0
    wait "$example_pid" 2>/dev/null || status=$?
    example_pid=
    exit_ms=$(now_ms)
  fi
  end_watch signal
  exit 0
}

# Interactive and without a limit. The example runs in the background so
# that its own PID reaches the probe (a pipeline would give the PID of its
# last command), with its output in a file that `tail` shows. A background
# command of a script reads /dev/null unless redirected (bash manual,
# "Lists"), so the runner's standard input is handed to it with `<&0`.
mode_watch() {
  local size fps
  [ $# -eq 3 ] || usage
  path=$(device_path "$1")
  size=$2 fps=$3
  [[ $size =~ ^[1-9][0-9]*x[1-9][0-9]*$ ]] || usage
  [[ $fps =~ ^[1-9][0-9]*$ ]] || usage
  check_device "$path"
  guard_real_camera
  [ -x "$example" ] || refuse "build the example first: $example"
  guard_capture "$example"
  guard_pipewire "$path"
  guard_not_garim_camera "$video4linux" "$1"
  print_device_state "$path"
  start_trace_scan
  start_probe "$path"
  "$example" watch "$path" "$size" "$fps" <&0 >"$scratch/watch.out" 2>"$scratch/watch.err" &
  example_pid=$!
  # Renamed into place, so the probe never reads half a line.
  echo "$example_pid" >"$scratch/example.pid.new" && mv "$scratch/example.pid.new" "$scratch/example.pid"
  tail -n +1 -f --pid="$example_pid" "$scratch/watch.out" &
  tail_pid=$!
  trap on_watch_signal INT TERM
  status=0
  wait "$example_pid" || status=$?
  # Untrapped first, so that a signal cannot reach the handler with the
  # status or `exit_ms` half set.
  trap - INT TERM
  exit_ms=$(now_ms)
  example_pid=
  end_watch quit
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
  guard_not_garim_camera "$video4linux" "$1"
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
  recheck_core_pattern
  guest_note
}

case "$mode" in
  list) mode_list "$@" ;;
  case) mode_case "$@" ;;
  watch) mode_watch "$@" ;;
  system-rate) mode_system_rate "$@" ;;
  *) usage ;;
esac
