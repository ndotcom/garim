#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Runs every `*-test.sh` beside it (or in the directory given as $1, for this script's own test), each in a
# log group with no standard input; goes on after a failure; fails at the end if any failed. With no test
# script the unexpanded pattern is run and fails, so an empty directory fails too.
set -u
dir=${1:-$(dirname "$0")}
ran=0
failed=""
for t in "$dir"/*-test.sh; do
  ran=$((ran + 1))
  echo "::group::$t"
  "$t" </dev/null
  status=$?
  echo "::endgroup::"
  if [ "$status" -ne 0 ]; then failed="$failed $t:$status"; fi
done
echo "ran $ran test script(s)"
for f in $failed; do echo "::error::${f%:*} failed (exit ${f##*:})"; done
[ -z "$failed" ]
