#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Prints the camera extension's own version from CameraExtension/VERSION:
# the shell copy of Config/Version.cmake's reader of that file, for
# check-bundle.sh, release.sh and the tests, so that there are two readers
# and no more. Both are run on the same files by scripts/tests/version-test.sh,
# which fails when they disagree; change them together.
#
# The file is exactly three lines, in this order:
#   version = <x.y.z of digits, no leading zero, no suffix>
#   inputs = <64 lower-case hex digits>
#   profile-expires = <YYYY-MM-DD>
# `inputs` is the digest scripts/extension-inputs.sh computes over what is
# built into the extension; scripts/tests/extension-version-test.sh holds it
# against the tree. `profile-expires` is the UTC day on which the extension's
# provisioning profile, the one this version was first released with, ends;
# it is held to that shape only (every use compares days, no calendar rule
# is checked), and release.sh and sign.sh check it. One trailing CR per line
# is dropped and a last line without a newline is read; anything else (a
# blank line, a comment, a fourth line, a ';', which CMake's file(STRINGS)
# would split on) is refused.
#
# usage: extension-version.sh [--base] [--inputs | --profile-expires] <VERSION file>
# Exit 0 with the version (with --inputs: the digest; with --profile-expires:
# the date) on stdout; 1 with one sentence on stderr that names the file when
# it cannot be read or has another form; 64 for bad usage. --base is the base
# check's of extension-version-test.sh alone: it also accepts the older form
# of two lines, without the date, and then prints an empty line for
# --profile-expires; a file of three lines is held to the same rules. No
# product path passes it. Written for the bash 3.2 that macOS ships.

set -euo pipefail

usage() { echo "usage: extension-version.sh [--base] [--inputs | --profile-expires] <VERSION file>" >&2; exit 64; }
base=0
want=version
if [[ ${1:-} == --base ]]; then
    base=1
    shift
fi
if [[ ${1:-} == --inputs || ${1:-} == --profile-expires ]]; then
    want=${1#--}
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
[[ ${#lines[@]} -eq 3 || (${#lines[@]} -eq 2 && base -eq 1) ]] ||
    refuse "has ${#lines[@]} lines; it must be exactly 'version = x.y.z', then 'inputs = <64 hex digits>', then 'profile-expires = YYYY-MM-DD'"
[[ ${lines[0]} == 'version = '* ]] || refuse "its first line must be 'version = x.y.z'"
[[ ${lines[1]} == 'inputs = '* ]] || refuse "its second line must be 'inputs = <64 hex digits>'"
version=${lines[0]#version = }
inputs=${lines[1]#inputs = }
[[ $version =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] ||
    refuse "version must be x.y.z of digits with no leading zero and no suffix; got '$version'"
[[ $inputs =~ ^[0-9a-f]{64}$ ]] || refuse "inputs must be 64 lower-case hex digits; got '$inputs'"
expires=""
if [[ ${#lines[@]} -eq 3 ]]; then
    [[ ${lines[2]} == 'profile-expires = '* ]] || refuse "its third line must be 'profile-expires = YYYY-MM-DD'"
    expires=${lines[2]#profile-expires = }
    # Spelled out: a range such as 0-9 can match other digits in some locales.
    [[ $expires =~ ^[0123456789]{4}-[0123456789]{2}-[0123456789]{2}$ ]] ||
        refuse "profile-expires must be a date YYYY-MM-DD; got '$expires'"
fi
case $want in
inputs) echo "$inputs" ;;
profile-expires) echo "$expires" ;;
*) echo "$version" ;;
esac
