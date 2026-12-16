#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Prints the camera extension's own version from CameraExtension/VERSION:
# the shell copy of Config/Version.cmake's reader of that file, for
# check-bundle.sh, release.sh and the tests, so that there are two readers
# and no more. Both are run on the same files by scripts/tests/version-test.sh,
# which fails when they disagree; change them together.
#
# The file is exactly two lines, in this order:
#   version = <x.y.z of digits, no leading zero, no suffix>
#   inputs = <64 lower-case hex digits>
# `inputs` is the digest scripts/extension-inputs.sh computes over what is
# built into the extension; scripts/tests/extension-version-test.sh holds it
# against the tree. One trailing CR per line is dropped and a last line
# without a newline is read; anything else (a blank line, a comment, a third
# line, a ';', which CMake's file(STRINGS) would split on) is refused.
#
# usage: extension-version.sh [--inputs] <VERSION file>
# Exit 0 with the version (with --inputs: the digest) on stdout; 1 with one
# sentence on stderr that names the file when it cannot be read or has
# another form; 64 for bad usage. Written for the bash 3.2 that macOS ships.

set -euo pipefail

usage() { echo "usage: extension-version.sh [--inputs] <VERSION file>" >&2; exit 64; }
want=version
if [[ $# -eq 2 && $1 == --inputs ]]; then
    want=inputs
    shift
fi
[[ $# -eq 1 && $1 != -* ]] || usage
file=$1
refuse() { echo "extension-version: $file: $1" >&2; exit 1; }

[[ -f $file && -r $file ]] || refuse "cannot be read"
lines=()
while IFS= read -r line || [[ -n $line ]]; do
    lines+=("${line%$'\r'}")
done <"$file"
[[ ${#lines[@]} -eq 2 ]] || refuse "has ${#lines[@]} lines; it must be exactly 'version = x.y.z' and then 'inputs = <64 hex digits>'"
[[ ${lines[0]} == 'version = '* ]] || refuse "its first line must be 'version = x.y.z'"
[[ ${lines[1]} == 'inputs = '* ]] || refuse "its second line must be 'inputs = <64 hex digits>'"
version=${lines[0]#version = }
inputs=${lines[1]#inputs = }
[[ $version =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] ||
    refuse "version must be x.y.z of digits with no leading zero and no suffix; got '$version'"
[[ $inputs =~ ^[0-9a-f]{64}$ ]] || refuse "inputs must be 64 lower-case hex digits; got '$inputs'"
if [[ $want == inputs ]]; then echo "$inputs"; else echo "$version"; fi
