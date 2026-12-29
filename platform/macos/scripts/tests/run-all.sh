#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Runs every `*-test.sh` beside it (or in the directory given as $1, for this script's own test), all AT THE
# SAME TIME, each in the background with no standard input; then prints each one's output whole, in name
# order, in a log group; goes on after a failure; fails at the end if any failed. With no test script the
# unexpanded pattern is run and fails, so an empty directory fails too. A script that needs an argument has a
# CI step of its own and is skipped here, by its name in the `case` below, and not counted.
#
# What the author of a new script here must know:
# - It runs at the same time as every other script, so it shares nothing with them: no fixed path, port,
#   volume name or global setting; it works in a directory of its own under $TMPDIR.
# - A bound on elapsed time in it must hold while every other script runs beside it: they share the
#   processors.
# - INT and QUIT are ignored in it and in everything it starts (it is a background job of a non-interactive
#   shell), and a shell script cannot trap them (bash cannot reset a signal ignored on entry; a program in
#   another language that the script starts can install its own handler); a test that stops a process it
#   started sends TERM or HUP.
# - Its standard output and standard error go to one file, printed whole after it ended; a script that hangs
#   shows only its group line, the last line of the log (run it by itself to see its output).
#
# INT, TERM or HUP to this runner end the scripts that still run and remove its temporary directory. This is
# for a person at a terminal; nothing is promised for a cancelled CI run.
set -u
dir=${1:-$(dirname "$0")}
work=$(mktemp -d "${TMPDIR:-/tmp}/run-all.XXXXXX") || exit 1
trap 'rm -r "$work"' EXIT
# shellcheck disable=SC2317 # called by name through the traps below
interrupted() {
  trap - INT TERM HUP
  # Only jobs that still run: a script that has ended is not signalled (its pid may be another process's by
  # now), and nothing empty is expanded.
  local running
  running=$(jobs -p)
  # shellcheck disable=SC2086  # one pid per word
  [ -z "$running" ] || kill $running 2>/dev/null
  wait 2>/dev/null # no argument: only here, where no status is needed afterwards
  exit "$1"
}
trap 'interrupted 130' INT
trap 'interrupted 143' TERM
trap 'interrupted 129' HUP

ran=0
failed=""
count=0
scripts=() # every *-test.sh in name order; never empty: a pattern that matches nothing stays as one entry
pids=()    # by the same index: the script's pid, or "skip"
for t in "$dir"/*-test.sh; do
  case ${t##*/} in
    extension-symbols-test.sh) pids[count]=skip ;;
    *) "$t" </dev/null >"$work/$count.out" 2>&1 & pids[count]=$! ;;
  esac
  scripts[count]=$t
  count=$((count + 1))
done

i=0
while [ "$i" -lt "$count" ]; do
  t=${scripts[i]}
  if [ "${pids[i]}" = skip ]; then
    echo "skipped $t: it needs an argument and has a CI step of its own"
  else
    ran=$((ran + 1))
    echo "::group::$t"
    wait "${pids[i]}"
    status=$?
    cat "$work/$i.out"
    echo "::endgroup::"
    if [ "$status" -ne 0 ]; then failed="$failed $t:$status"; fi
  fi
  i=$((i + 1))
done
echo "ran $ran test script(s)"
for f in $failed; do echo "::error::${f%:*} failed (exit ${f##*:})"; done
[ -z "$failed" ]
status=$?
exit "$status"
