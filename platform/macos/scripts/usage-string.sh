#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Reads ONE named message from a fluent file that holds only it, for the
# host bundle (bundle-host.sh): the camera usage description of
# i18n/<language>/macos.ftl (camera-usage-description, the default) and the
# extension's usage description of i18n/en/macos-extension.ftl
# (extension-usage-description). The build has no Fluent parser, so this
# reader accepts one exact shape and refuses anything else, loudly.
#
# The file is accepted only when all of these hold, checked in this order:
#   1. it is a readable file with no NUL byte;
#   2. it does not start with a byte-order mark;
#   3. it is valid UTF-8;
#   4. every line is empty, a comment (#, ## or ### followed by a space or
#      the line's end), or the message line, which starts with
#      "<name> = " (one space on each side of =);
#   5. there is exactly one message line;
#   6. its text, with trailing spaces dropped as Fluent drops them, is not
#      empty, does not start with a space or a tab (Fluent would drop it,
#      the bundle would keep it), and holds no {, no }, no byte 0x01-0x1F or
#      0x7F (a tab or a carriage return included), and none of U+202A-202E,
#      U+2066-2069 (the bidi controls) or U+200B (the zero-width space).
# Rule 6 guards against the known reordering trick and against accidents;
# it is not a filter for every invisible character: people read the
# wording before it is merged.
#
# usage: usage-string.sh [--message <name>] <file.ftl>    prints the text
#        usage-string.sh <macos.ftl> <InfoPlist.strings>   writes the file
# --message names the message (default camera-usage-description); it must
# match ^[a-z][a-z0-9-]*$, comes first and is a separate argument
# (--message=<name> is not a form), and only the printing form takes it:
# the second form writes the camera text's key and stays the camera text's.
# The second form writes "NSCameraUsageDescription" = "<text>"; in UTF-8 and
# fails when the written file does not pass plutil -lint (macOS's iconv lets
# a code point above U+10FFFF through rule 3; plutil does not), removing it.
# A refusal prints "usage-string.sh: <file>: <reason>" on stderr and exits 1;
# exit 64 for bad usage.

set -euo pipefail
export LC_ALL=C

usage() {
    echo "usage: $0 [--message <name>] <file.ftl> | $0 <macos.ftl> <InfoPlist.strings>" >&2
    exit 64
}
name=camera-usage-description
# The count is checked before $2 is read; the name is used in grep patterns
# and messages, so only an identifier is accepted.
if [[ $# -ge 1 && $1 == --message ]]; then
    [[ $# -eq 3 && $2 =~ ^[a-z][a-z0-9-]*$ ]] || usage
    name=$2
    shift 2
    [[ $1 != --message ]] || usage
fi
[[ $# -eq 1 || $# -eq 2 ]] || usage
ftl=$1
prefix="$name = "

refuse() {
    echo "usage-string.sh: $ftl: $1" >&2
    exit 1
}

[[ -f $ftl && -r $ftl ]] || refuse "cannot be read"
[[ $(tr -d '\000' <"$ftl" | wc -c) -eq $(wc -c <"$ftl") ]] || refuse "holds a NUL byte"
[[ $(head -c 3 "$ftl") != $'\xef\xbb\xbf' ]] || refuse "starts with a byte-order mark"
iconv -f UTF-8 -t UTF-8 <"$ftl" >/dev/null 2>&1 || refuse "is not valid UTF-8"

# A carriage return anywhere outside the message line fails here; on the
# message line it fails rule 6.
cr=$'\r'
other=$(grep -a -n -v -E "^\$|^#{1,3}( [^$cr]*)?\$|^$prefix" "$ftl" | head -n 1 || true)
[[ -z $other ]] || refuse "line ${other%%:*}: a line the extractor does not read"

count=$(grep -a -c "^$prefix" "$ftl" || true)
[[ $count -ne 0 ]] || refuse "no $name message"
[[ $count -eq 1 ]] || refuse "$name appears more than once"

line=$(grep -a "^$prefix" "$ftl")
text=${line#"$prefix"}
text=${text%"${text##*[! ]}"}
[[ -n $text ]] || refuse "the text is empty"
[[ $text != [$' \t']* ]] || refuse "the text starts with a space or a tab"
! grep -q '[{}]' <<<"$text" || refuse "the text holds { or }"
! grep -q $'[\x01-\x1f\x7f]' <<<"$text" || refuse "the text holds a control character (a tab or a carriage return included)"
! grep -q -E $'\xe2\x80[\xaa-\xae]|\xe2\x81[\xa6-\xa9]|\xe2\x80\x8b' <<<"$text" ||
    refuse "the text holds a bidi control or a zero-width space"

if [[ $# -eq 1 ]]; then
    printf '%s\n' "$text"
    exit 0
fi
strings=$2
escaped=${text//\\/\\\\}
escaped=${escaped//\"/\\\"}
printf '"NSCameraUsageDescription" = "%s";\n' "$escaped" >"$strings"
if ! plutil -lint -s "$strings" >/dev/null 2>&1; then
    rm "$strings"
    refuse "the written $strings does not pass plutil -lint"
fi
