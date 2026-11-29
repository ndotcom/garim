#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Runs one command with an emptied environment, a temporary home and cache
# directory, and the network denied; used by CI's ONNX Runtime telemetry
# check (ADR-0007, "Confirmation"). Linux and macOS.
#
#   PROBE_PY=<python> run_offline.sh <scratch dir> [NAME=VALUE ...] -- <absolute command> [args ...]
#
# The command sees only PATH=/usr/bin:/bin, HOME=<scratch>/home,
# XDG_CACHE_HOME=<scratch>/cache and the NAME=VALUE pairs (NAME a valid
# variable name other than those three). Before it runs, a
# probe written in Python (PROBE_PY) resolves github.com and must reach it on
# port 443 outside the block, then must fail to connect to the same numeric
# address inside the block with the command's environment. The first half is
# kesha's control: a probe that cannot connect anyway proves nothing.
#
# Exit status: the command's; 2 for wrong usage or no network to deny; 3 when
# the network is not denied.

set -euo pipefail

usage() {
  echo "usage: PROBE_PY=<python> run_offline.sh <scratch dir> [NAME=VALUE ...] -- <absolute command> [args ...]" >&2
  exit 2
}

[ $# -ge 3 ] || usage
scratch=$1
shift
pairs=()
while [ $# -gt 0 ] && [ "$1" != "--" ]; do
  # A regex in a variable: bash 3.2 (macOS) and later read it the same way.
  pair='^([A-Za-z_][A-Za-z0-9_]*)='
  [[ $1 =~ $pair ]] || usage
  case "${BASH_REMATCH[1]}" in
    PATH | HOME | XDG_CACHE_HOME)
      echo "run_offline.sh: ${BASH_REMATCH[1]} is set by this script and cannot be passed" >&2
      exit 2
      ;;
  esac
  pairs+=("$1")
  shift
done
[ "${1-}" = "--" ] || usage
shift
[ $# -ge 1 ] || usage
case "$1" in
  /*) ;;
  *) echo "run_offline.sh: the command must be an absolute path: $1" >&2; exit 2 ;;
esac
if ! test -x "${PROBE_PY-}"; then
  echo "run_offline.sh: PROBE_PY must name an executable Python interpreter, got '${PROBE_PY-}'" >&2
  exit 2
fi

mkdir -p "$scratch/home" "$scratch/cache"
scratch=$(cd "$scratch" && pwd -P)
# `${pairs[@]+...}`: bash 3.2 (macOS) treats an empty array as unset under -u.
environment=(PATH=/usr/bin:/bin "HOME=$scratch/home" "XDG_CACHE_HOME=$scratch/cache" ${pairs[@]+"${pairs[@]}"})

# `reach HOST` prints HOST's first IPv4 address once a connection to it on
# port 443 succeeds within 5 s. `blocked ADDRESS` exits 0 only when the
# connection fails with an errno that means "no route" or "not permitted".
PROBE='
import errno, socket, sys
mode, target = sys.argv[1], sys.argv[2]
if mode == "reach":
    address = socket.getaddrinfo(target, 443, socket.AF_INET, socket.SOCK_STREAM)[0][4][0]
    socket.create_connection((address, 443), 5).close()
    print(address)
    sys.exit(0)
try:
    socket.create_connection((target, 443), 5).close()
except OSError as error:
    print("probe: connect failed with errno", error.errno, errno.errorcode.get(error.errno, "?"))
    sys.exit(0 if error.errno in (errno.ENETUNREACH, errno.EPERM, errno.EACCES) else 3)
print("probe: connected")
sys.exit(3)
'

blocked() {
  case "$(uname -s)" in
    Darwin)
      /usr/bin/env -i "${environment[@]}" \
        /usr/bin/sandbox-exec -p '(version 1)(allow default)(deny network*)' "$@"
      ;;
    Linux)
      sudo /usr/bin/env -i "${environment[@]}" \
        unshare --net setpriv --reuid "$(id -u)" --regid "$(id -g)" --init-groups "$@"
      ;;
    *)
      echo "run_offline.sh: unsupported system $(uname -s)" >&2
      exit 2
      ;;
  esac
}

if ! address=$("$PROBE_PY" -I -c "$PROBE" reach github.com); then
  echo "run_offline.sh: no network to deny: the probe proves nothing" >&2
  exit 2
fi
if ! blocked "$PROBE_PY" -I -c "$PROBE" blocked "$address"; then
  echo "run_offline.sh: network is not denied (probe to $address:443)" >&2
  exit 3
fi
blocked "$@"
