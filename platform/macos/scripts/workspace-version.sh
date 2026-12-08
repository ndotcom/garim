#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Prints `version` of the [workspace.package] table of a Cargo.toml: the
# shell copy of Config/Version.cmake's parser, for check-bundle.sh and
# release.sh, so that there are two parsers and no more. Both are run on the
# same manifests by scripts/tests/version-test.sh, which fails when they
# disagree; change them together.
#
# The table starts at its header (spaces and a trailing comment allowed) and
# ends at the next line that starts with '['; its first `version` key
# decides. A commented line is never it. A ';' on any table header or
# version line is refused, because CMake's file(STRINGS) would split that
# line. A UTF-8 byte order mark is dropped, as CMake drops it.
# Both parsers read lines, not TOML: a table header inside a multi-line
# string would be taken for the table by both alike. Cargo's manifests do
# not have that shape.
# The file reaches awk on stdin, never as an argument, because awk takes an
# argument holding '=' for a variable assignment.
#
# usage: workspace-version.sh <Cargo.toml>
# Exit 0 with the version (x.y.z of digits, no leading zero, no suffix) on
# stdout; 1 when the file cannot be read or holds no such version; 64 for
# bad usage. Written for the bash 3.2 that macOS ships.

set -euo pipefail

[[ $# -eq 1 ]] || { echo "usage: workspace-version.sh <Cargo.toml>" >&2; exit 64; }
[[ -f $1 && -r $1 ]] || { echo "workspace-version: $1: cannot be read" >&2; exit 1; }
# macOS's awk matches the byte escapes of the byte-order mark only in the C
# locale; every pattern here is ASCII, so the C locale changes nothing else.
value=$(LC_ALL=C awk '
    NR == 1 { sub(/^\357\273\277/, "") }
    { sub(/\r$/, "") }
    /^[ \t]*(\[|version[ \t]*=)/ && /;/ { split_line = 1 }
    done { next }
    /^[ \t]*\[/ { if (inside) done = 1; else if ($0 ~ /^[ \t]*\[[ \t]*workspace\.package[ \t]*\][ \t]*(#.*)?$/) inside = 1; next }
    inside && /^[ \t]*version[ \t]*=/ {
        if ($0 ~ /^[ \t]*version[ \t]*=[ \t]*"[^"]*"[ \t]*(#.*)?$/) { split($0, p, "\""); value = p[2] } else value = "<unreadable line>"
        done = 1 }
    END { print (split_line ? "<a table header or version line holds ;>" : value) }' <"$1")
[[ $value =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] || { echo "workspace-version: $1: [workspace.package] needs version = \"x.y.z\" of digits with no suffix; got '$value'" >&2; exit 1; }
echo "$value"
