#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Notarises a signed Garim.app (scripts/sign.sh) or a signed disk image
# (scripts/release.sh), staples the ticket and checks it with Gatekeeper.
# Runs on the maintainer's Mac only.
#
# usage: scripts/notarize.sh <Garim.app | image.dmg> <notarytool keychain profile>
#
# An app is submitted zipped; an image, a regular file ending in .dmg, is
# submitted as it is and assessed as a file that is opened
# (`spctl -t open --context context:primary-signature`), not run, as
# Wireshark (.gitlab-ci.yml L826-830 at bffb516e21471564247e03f30941c1b68f50bcb5)
# and MTMR (build.sh L94-95 at f3f9919abc0cc6183d66ede256cca9094235e072) check
# their stapled images.
#
# The credentials stay in the keychain profile (`xcrun notarytool
# store-credentials`). The output shows the team identifier and the signing
# identity's name as <TEAM> and <NAME>. The zip lives in a directory under
# $TMPDIR, removed on exit.

set -euo pipefail

if [[ $# -ne 2 ]]; then
    echo "usage: $0 <Garim.app | image.dmg> <notarytool keychain profile>" >&2
    exit 64
fi
app=${1%/}
keychain_profile=$2

fail() {
    echo "notarize.sh: $*" >&2
    exit 1
}

if [[ $app == *.dmg ]]; then
    [[ -f $app && ! -L $app ]] || fail "not a regular file: $app"
else
    [[ -d $app ]] || fail "no such app: $app"
fi

tmp=$(mktemp -d "${TMPDIR:-/tmp}/garim-notarize.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

info=$(codesign -d --verbose=2 "$app" 2>&1) || fail "$app is not signed"
team=$(sed -n 's/^TeamIdentifier=//p' <<<"$info")
name=$(sed -n 's/^Authority=\(Developer ID Application: .*\)$/\1/p' <<<"$info")
[[ $team =~ ^[A-Z0-9]{10}$ && -n $name ]] || fail "$app is not signed with a Developer ID Application identity"

redact() {
    GARIM_TEAM=$team GARIM_NAME=$name perl -pe '
        s/\Q$ENV{GARIM_NAME}\E/<NAME>/g;
        s/\Q$ENV{GARIM_TEAM}\E/<TEAM>/g;'
}

if [[ $app == *.dmg ]]; then
    upload=$app
else
    upload="$tmp/Garim.zip"
    ditto -c -k --keepParent "$app" "$upload"
fi

# The submission's id and status are read from the result rather than from
# the exit code, so a rejected upload still prints its log.
xcrun notarytool submit "$upload" --keychain-profile "$keychain_profile" --wait \
    --output-format plist 2> >(redact >&2) >"$tmp/submit.plist" || true
id=$(/usr/libexec/PlistBuddy -c 'Print :id' "$tmp/submit.plist" 2>/dev/null || true)
status=$(/usr/libexec/PlistBuddy -c 'Print :status' "$tmp/submit.plist" 2>/dev/null || true)
[[ -n $id ]] || fail "the submission did not start: $(redact <"$tmp/submit.plist")"
echo "submission $id: $status"
if [[ $status != Accepted ]]; then
    # A failing log fetch must not end the script before the fail line.
    xcrun notarytool log "$id" --keychain-profile "$keychain_profile" 2>&1 | redact ||
        echo "notarize.sh: could not fetch the notarisation log" >&2
    fail "notarisation was not accepted (status: ${status:-none})"
fi

xcrun stapler staple "$app" 2>&1 | redact || fail "stapler staple failed"
xcrun stapler validate "$app" 2>&1 | redact || fail "stapler validate failed"
if [[ $app == *.dmg ]]; then
    spctl -a -vv -t open --context context:primary-signature "$app" 2>&1 | redact || fail "spctl assessment failed"
else
    spctl -a -vv -t exec "$app" 2>&1 | redact || fail "spctl assessment failed"
fi
