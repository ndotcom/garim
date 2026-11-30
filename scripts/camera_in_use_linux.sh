#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Spike S3's in-use probe on Linux (ADR-0008), run beside
# `crates/garim-capture/examples/spike_s3.rs` by `scripts/run_spike_s3_linux.sh`.
# Bash 5, no root.
#
#   camera_in_use_linux.sh <device path> [--poll <milliseconds>] [--pid <pid file>]
#
# It opens no device: it reads which processes hold the device path open,
# from the symbolic links in `/proc/<pid>/fd` (ADR-0008, after i3status-rs);
# a link to `<device path> (deleted)` (an unplugged device) counts as held.
# Each reading is one tab-separated line:
#
#   wall_ms=<start of the scan>  example=<0|1|unknown>  others=<names>
#   unreadable=<count>  end_ms=<end of the scan>
#
# `example` is whether the process whose PID is in the pid file holds the
# path: `unknown` while the file is missing or empty, or while that PID's
# descriptors cannot be read; `0` once the process is gone. `others` lists,
# comma separated, the names of the other holders, leaving out PipeWire's
# `pipewire` and `wireplumber`, which keep camera nodes open while nobody
# streams. `unreadable` counts the processes whose `fd` directory cannot be
# read (other users' processes); any of them could hold the device. Times
# are wall-clock milliseconds. With `--poll` it repeats until it is ended
# (SIGTERM). Exit status: 0; 2 usage.

set -uo pipefail

usage() {
  echo "usage: camera_in_use_linux.sh <device path> [--poll <milliseconds>] [--pid <pid file>]" >&2
  exit 2
}

[ $# -ge 1 ] || usage
# The links in /proc name the resolved node, not a /dev/v4l/by-id alias.
device=$(readlink -f -- "$1") || usage
shift
poll=
pid_file=
while [ $# -gt 0 ]; do
  case "$1" in
    --poll) [[ ${2-} =~ ^[0-9]+$ ]] || usage; poll=$2; shift 2 ;;
    --pid) [ -n "${2-}" ] || usage; pid_file=$2; shift 2 ;;
    *) usage ;;
  esac
done

now_ms() {
  # Digits only: the decimal separator follows the locale.
  local micros=${EPOCHREALTIME//[!0-9]/}
  echo $((micros / 1000))
}

# One pass: a single `find` for the holders, then a loop over the PIDs for
# the directories that cannot be read.
read_once() {
  local start example_pid="" example=unknown holders pid others="" name unreadable=0 dir
  start=$(now_ms)
  [ -z "$pid_file" ] || example_pid=$(head -n 1 "$pid_file" 2>/dev/null || true)
  # An unplugged device stays open with ` (deleted)` after its path.
  holders=$(find /proc/[0-9]*/fd \( -lname "$device" -o -lname "$device (deleted)" \) \
    -printf '%h\n' 2>/dev/null | cut -d / -f 3 | sort -un)
  for pid in $holders; do
    [ "$pid" != "$example_pid" ] || continue
    name=$(tr '\t,' '  ' <"/proc/$pid/comm" 2>/dev/null) || name="pid $pid"
    case "$name" in pipewire | wireplumber) continue ;; esac
    others="${others:+$others,}$name"
  done
  for dir in /proc/[0-9]*/fd; do
    [ -r "$dir" ] && [ -x "$dir" ] || unreadable=$((unreadable + 1))
  done
  if [[ $example_pid =~ ^[0-9]+$ ]]; then
    if [ ! -d "/proc/$example_pid" ]; then
      example=0
    elif [[ $'\n'$holders$'\n' == *$'\n'$example_pid$'\n'* ]]; then
      example=1
    elif [ -r "/proc/$example_pid/fd" ] && [ -x "/proc/$example_pid/fd" ]; then
      example=0
    fi
  fi
  printf 'wall_ms=%s\texample=%s\tothers=%s\tunreadable=%s\tend_ms=%s\n' \
    "$start" "$example" "$others" "$unreadable" "$(now_ms)"
}

read_once
[ -n "$poll" ] || exit 0
while :; do
  sleep "$(printf '%d.%03d' $((poll / 1000)) $((poll % 1000)))"
  read_once
done
