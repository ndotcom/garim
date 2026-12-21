#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# The release workflows' checks of a release's files and of its draft, in
# one place so release.yml and sign-update.yml compare the same things.
# Every expected name comes from names_of; the targets from the list file
# scripts/release-targets (one per line, LF, final LF, no blank line, in the
# order macos-arm64, windows-x64, windows-arm64; macos-arm64 is required).
#
# usage:
#   check-draft.sh names <version> <list>
#     prints the expected file names, one per line, in list order.
#   check-draft.sh files <dir> <version> <list> [--windows] [--built windows-<arch>=<hex>]...
#     checks that <dir> holds exactly the expected files (only the Windows
#     targets' with --windows), each <file>.sha256 the one line
#     "<64 lower-case hex>  <file>" + LF with the file's SHA-256, and each
#     Setup's SHA-256 equal to its --built hex (one --built per listed
#     Windows target, none for another); prints "setup-sha256 <name> <hex>"
#     per Setup and "sha256 <name> <hex>" per other file.
#   check-draft.sh draft <version> <list> <tagged.json>
#     <tagged.json> is the releases GitHub lists for the tag (an array);
#     prints one word: empty, partial, complete or complete-with-manifest.
#   check-draft.sh asset <name> <input-hex> <file> <listed-size> <listed-digest> <sha256-file>
#     checks a downloaded asset against the hand-given hex, GitHub's listed
#     size and digest and its .sha256 file; prints "<name> size <n> sha256 <hex>".
#
# Exit 0 when it holds; 1 for a refusal, one line per problem on stderr;
# 2 for usage or a malformed argument, one line on stderr and nothing on
# stdout. Every stderr line starts "check-draft: ". It reads only the paths
# it is given, writes no file and opens no network connection.

set -euo pipefail
export LC_ALL=C # byte-wise patterns and lengths

usage() { refuse "usage: check-draft.sh names|files|draft|asset <arguments> (see the script's head)"; }
refuse() { echo "check-draft: $1" >&2; exit 2; }

# read_text <path>: the whole file in $text; fails when unreadable or when
# it holds a NUL byte (which read would drop).
read_text() {
  [[ -f $1 && -r $1 ]] || return 1
  text=
  IFS= read -r -d '' text <"$1" || true
  [[ $(($(wc -c <"$1"))) -eq ${#text} ]]
}

# targets_of <list>: the list's targets, one per line; exit 2 if malformed.
targets_of() {
  local list=$1 line rest last=-1 index
  read_text "$list" || refuse "the list $list cannot be read"
  [[ $text != *$'\r'* ]] || refuse "the list $list has a carriage return"
  [[ -n $text ]] || refuse "the list $list does not name macos-arm64"
  [[ ${text: -1} == $'\n' ]] || refuse "the list $list does not end with a line feed"
  rest=$text
  while [[ -n $rest ]]; do
    line=${rest%%$'\n'*}
    rest=${rest#*$'\n'}
    case $line in
      macos-arm64) index=0 ;;
      windows-x64) index=1 ;;
      windows-arm64) index=2 ;;
      '') refuse "the list $list has a blank line" ;;
      *) refuse "the list $list names an unknown target '$line'" ;;
    esac
    [[ $index -ne $last ]] || refuse "the list $list names $line twice"
    [[ $index -gt $last ]] || refuse "the list $list has $line out of order (macos-arm64, windows-x64, windows-arm64)"
    [[ $last -ge 0 || $index -eq 0 ]] || refuse "the list $list does not name macos-arm64"
    last=$index
  done
  printf '%s' "$text"
}

# names_of <version> <list>: the expected file names, one per line, list order.
names_of() {
  local version=$1 rest target
  [[ $version =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] ||
    refuse "the version '$version' is not x.y.z (digits, no leading zero)"
  rest=$(targets_of "$2") || exit 2
  rest+=$'\n' # $(...) dropped the final line feed
  while [[ -n $rest ]]; do
    target=${rest%%$'\n'*}
    rest=${rest#*$'\n'}
    case $target in
      macos-arm64)
        printf 'Garim-%s-macos-arm64.%s\n' "$version" dmg "$version" dmg.sha256 "$version" zip "$version" zip.sha256 ;;
      *)
        printf 'garim-%s-%s-setup.%s\n' "$version" "$target" exe "$version" "$target" exe.sha256 ;;
    esac
  done
}

problems=0
problem() { echo "check-draft: $1" >&2; problems=$((problems + 1)); }

# The hex of a file's SHA-256; shasum where sha256sum is missing (the Mac).
sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum <"$1"; else shasum -a 256 <"$1"; fi | cut -c1-64
}

# in_lines <line> <lines>: whether <line> is one of the LF-separated <lines>.
in_lines() { [[ $'\n'$2$'\n' == *$'\n'"$1"$'\n'* ]]; }

# built_for <target>: the --built hex given for <target>, or nothing.
built_for() {
  local all=$'\n'$built
  [[ $all == *$'\n'"$1="* ]] || return 0
  all=${all#*$'\n'"$1="}
  printf '%s' "${all%%$'\n'*}"
}

# check_file <dir> <name>: the file's .sha256 and, for a Setup, its --built
# hex; adds its output line to $out.
check_file() {
  local dir=$1 name=$2 hex given target
  hex=$(sha256_of "$dir/$name")
  # A missing or linked .sha256 is reported in its own turn as an expected name.
  if [[ -e $dir/$name.sha256 && ! -L $dir/$name.sha256 ]]; then
    if ! read_text "$dir/$name.sha256" || [[ ! ${text:0:64} =~ ^[0-9a-f]{64}$ || $text != "${text:0:64}  $name"$'\n' ]]; then
      problem "$name.sha256 is not the one line '<64 lower-case hex>  $name'"
    elif [[ ${text:0:64} != "$hex" ]]; then
      problem "$name.sha256 gives ${text:0:64}; the file's SHA-256 is $hex"
    fi
  fi
  if [[ $name == *.exe ]]; then
    target=$(setup_target "$name")
    given=$(built_for "$target")
    # No hex is refused here too, whatever the target loop did; once only.
    if [[ -z $given ]]; then
      in_lines "$target" "$unbuilt" || problem "no --built for $target"
    elif [[ $given != "$hex" ]]; then
      problem "$name has the SHA-256 $hex, not the built $given"
    fi
    out+="setup-sha256 $name $hex"$'\n'
  else
    out+="sha256 $name $hex"$'\n'
  fi
}

# setup_target <Setup name>: windows-<arch> from garim-<v>-windows-<arch>-setup.exe.
setup_target() { local t=${1#garim-*-}; printf '%s' "${t%-setup.exe}"; }

# files <dir> <version> <list> [--windows] [--built windows-<arch>=<hex>]...
check_files() {
  local dir=$1 version=$2 list=$3 windows=0 key expected targets rest name entry
  shift 3
  built='' out='' unbuilt=''
  [[ -d $dir ]] || refuse "$dir is not a directory"
  while [[ $# -gt 0 ]]; do
    case $1 in
      --windows) windows=1; shift ;;
      --built)
        [[ $# -ge 2 ]] || usage
        [[ $2 =~ ^(windows-[a-z0-9]+)=[0-9a-f]{64}$ ]] ||
          refuse "--built '$2' is not windows-<arch>=<64 lower-case hex>"
        key=${BASH_REMATCH[1]}
        [[ -z $(built_for "$key") ]] || refuse "--built names $key twice"
        built+=$2$'\n'
        shift 2 ;;
      *) usage ;;
    esac
  done
  expected=$(names_of "$version" "$list") || exit 2
  targets=$(targets_of "$list") || exit 2
  # Before any problem is printed: exit 2 has one stderr line.
  [[ $windows -eq 0 || $targets == *windows-* ]] || refuse "--windows with a list that names no Windows target"

  rest=$built
  while [[ -n $rest ]]; do
    key=${rest%%=*} rest=${rest#*$'\n'}
    in_lines "$key" "$targets" || problem "--built names $key, which the list does not name"
  done
  rest=$targets$'\n'
  while [[ -n $rest ]]; do
    key=${rest%%$'\n'*} rest=${rest#*$'\n'}
    [[ $key != windows-* || -n $(built_for "$key") ]] || { problem "no --built for $key"; unbuilt+=$key$'\n'; }
  done

  if [[ $windows -eq 1 ]]; then
    rest=$expected$'\n' expected=
    while [[ -n $rest ]]; do
      name=${rest%%$'\n'*} rest=${rest#*$'\n'}
      [[ $name != garim-*-windows-* ]] || expected+=$name$'\n'
    done
    expected=${expected%$'\n'}
  fi

  shopt -s nullglob dotglob
  for entry in "$dir"/*; do
    # in_lines would match a name with a line feed against a run of lines.
    if [[ ${entry##*/} == *$'\n'* ]]; then problem "a file whose name holds a line feed is not expected here"
    else in_lines "${entry##*/}" "$expected" || problem "${entry##*/} is not expected here"
    fi
  done
  rest=$expected$'\n'
  while [[ -n $rest ]]; do
    name=${rest%%$'\n'*} rest=${rest#*$'\n'}
    # Links are refused as release.sh refuses them: the file must be here.
    if [[ -L $dir/$name ]]; then problem "$name is a symbolic link"
    elif [[ ! -f $dir/$name ]]; then problem "$name is missing"
    elif [[ ! -r $dir/$name ]]; then problem "$name cannot be read"
    elif [[ $name != *.sha256 ]]; then check_file "$dir" "$name"
    fi
  done
  [[ $problems -eq 0 ]] || exit 1
  printf '%s' "$out"
}

# draft <version> <list> <tagged.json>: one word for the tag's one draft.
# An asset counts as present only when its state is "uploaded"; any other
# state makes the draft partial.
check_draft() {
  local json=$3 expected count assets rest line name uploaded='' pending=0 manifest=0 present=0 complete=1
  expected=$(names_of "$1" "$2") || exit 2
  [[ -f $json && -r $json ]] || refuse "$json cannot be read"
  # One JSON value, an array of objects; two values would print two counts.
  count=$(jq 'if type == "array" and all(.[]; type == "object") then length else error end' "$json" 2>/dev/null) || count=''
  [[ $count =~ ^[0-9]+$ ]] || { problem "$json is not a JSON array of releases"; exit 1; }
  [[ $count -eq 1 ]] || { problem "$count releases carry the tag, not one"; exit 1; }
  [[ $(jq '.[0].draft' "$json" 2>/dev/null) == true ]] || { problem "the release is not a draft"; exit 1; }
  assets=$(jq -r '.[0].assets | if type == "array" then .[] | [.name, .state // ""] | @tsv else error end' "$json" 2>/dev/null) ||
    { problem "the release has no list of assets"; exit 1; }

  rest=$assets
  while [[ -n $rest ]]; do
    line=${rest%%$'\n'*} rest=${rest#"$line"} rest=${rest#$'\n'}
    name=${line%%$'\t'*}
    [[ $name == garim-update.txt ]] && manifest=1
    [[ $name == garim-update.txt ]] || in_lines "$name" "$expected" || problem "the draft has an unexpected asset $name"
    if [[ ${line#*$'\t'} == uploaded ]]; then uploaded+=$name$'\n'; else pending=1; fi
  done
  rest=$expected$'\n'
  while [[ -n $rest ]]; do
    name=${rest%%$'\n'*} rest=${rest#*$'\n'}
    if in_lines "$name" "$uploaded"; then present=1; else complete=0; fi
  done
  [[ $manifest -eq 0 || $complete -eq 1 ]] || problem "the draft has garim-update.txt while its files are not complete"
  [[ $problems -eq 0 ]] || exit 1

  if [[ $pending -eq 1 ]]; then echo partial
  elif [[ $complete -eq 1 ]] && in_lines garim-update.txt "$uploaded"; then echo complete-with-manifest
  elif [[ $complete -eq 1 ]]; then echo complete
  elif [[ $present -eq 0 ]]; then echo empty
  else echo partial
  fi
}

# asset <name> <input-hex> <file> <listed-size> <listed-digest> <sha256-file>:
# the comparisons sign-update.yml's check makes on the downloaded asset.
check_asset() {
  local name=$1 input=$2 file=$3 listed_size=$4 listed_digest=$5 sum=$6 hex size
  [[ $input =~ ^[0-9a-f]{64}$ ]] || { problem "the input '$input' is not 64 lower-case hex digits"; exit 1; }
  [[ -f $file && -r $file ]] || { problem "$file cannot be read"; exit 1; }
  hex=$(sha256_of "$file")
  size=$(($(wc -c <"$file")))
  [[ $hex == "$input" ]] || problem "$name has the SHA-256 $hex, not the input's $input"
  [[ $listed_digest == "sha256:$input" ]] || problem "GitHub's digest of $name is '$listed_digest', not sha256:$input"
  if ! read_text "$sum" || [[ $text != "$input  $name"$'\n' ]]; then
    problem "$sum is not the line '$input  $name'"
  fi
  [[ $size == "$listed_size" ]] || problem "$name has $size bytes; GitHub lists $listed_size"
  [[ $problems -eq 0 ]] || exit 1
  echo "$name size $size sha256 $hex"
}

[[ $# -ge 1 ]] || usage
mode=$1
shift
case $mode in
  names)
    [[ $# -eq 2 ]] || usage
    names_of "$1" "$2"
    ;;
  files)
    [[ $# -ge 3 ]] || usage
    check_files "$@"
    ;;
  draft)
    [[ $# -eq 3 ]] || usage
    # Without jq every JSON would read as malformed; say what is wrong.
    command -v jq >/dev/null 2>&1 || refuse "jq is not on PATH"
    check_draft "$@"
    ;;
  asset)
    [[ $# -eq 6 ]] || usage
    check_asset "$@"
    ;;
  *) usage ;;
esac
