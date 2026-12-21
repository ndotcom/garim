#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Notarises a signed Garim.app (scripts/sign.sh) or a signed disk image
# (scripts/release.sh), staples the ticket and checks it with Gatekeeper.
# Runs on the maintainer's Mac only.
#
# usage: scripts/notarize.sh <Garim.app | image.dmg> <notarytool keychain profile> [--keychain <file>]
#
# An app is submitted zipped; an image, a regular file ending in .dmg, is
# submitted as it is and assessed as a file that is opened
# (`spctl -t open --context context:primary-signature`), not run, as
# Wireshark (.gitlab-ci.yml L826-830 at bffb516e21471564247e03f30941c1b68f50bcb5)
# and MTMR (build.sh L94-95 at f3f9919abc0cc6183d66ede256cca9094235e072) check
# their stapled images.
#
# The credentials stay in the keychain profile (`xcrun notarytool
# store-credentials`). --keychain names the keychain file that holds the
# profile when it is not in the search list (a signing job's own keychain):
# an absolute path to a regular file, passed to notarytool's submit and log
# and to nothing else. The output shows the team identifier and the signing
# identity's name as <TEAM> and <NAME>, and the submission's identifier as
# <SUBMISSION> (any UUID-shaped string): the output may be kept in a shared
# log, and the identifier opens the submission's records to whoever holds
# the account. The zip lives in a directory under $TMPDIR, removed on exit.
#
# The wait for the notary service's answer ends after 30 minutes: without a
# bound notarytool waits as long as the service takes. The submission goes
# on at the service after the wait ends; this run staples only a result
# that says Accepted, so a wait that ends without one fails.
#
# The assessment must say `source=Notarized Developer ID`: spctl can exit 0
# for an image it did not assess (assessments disabled), and an app signed
# but not notarised is accepted with another source.

set -euo pipefail

usage() {
    echo "usage: $0 <Garim.app | image.dmg> <notarytool keychain profile> [--keychain <file>]" >&2
    exit 64
}
keychain_option=()
if [[ $# -eq 4 && $3 == --keychain ]]; then
    # An absolute path, so that notarytool cannot find a file of the same
    # name elsewhere than the one tested here.
    if [[ $4 != /* ]]; then
        echo "notarize.sh: --keychain: not an absolute path: $4" >&2
        exit 64
    fi
    if [[ ! -f $4 ]]; then
        echo "notarize.sh: --keychain: not a regular file: $4" >&2
        exit 64
    fi
    keychain_option=(--keychain "$4")
elif [[ $# -ne 2 ]]; then
    usage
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
        s/\Q$ENV{GARIM_TEAM}\E/<TEAM>/g;
        s/[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}/<SUBMISSION>/g;'
}

if [[ $app == *.dmg ]]; then
    upload=$app
else
    upload="$tmp/Garim.zip"
    ditto -c -k --keepParent "$app" "$upload"
fi

# The submission's id and status are read from the result rather than from
# the exit code, so a rejected upload still prints its log. PlistBuddy
# prints its error on stdout, so a failed read is taken as empty.
xcrun notarytool submit "$upload" --keychain-profile "$keychain_profile" \
    ${keychain_option[@]+"${keychain_option[@]}"} --wait --timeout 30m \
    --output-format plist 2> >(redact >&2) >"$tmp/submit.plist" || true
id=$(/usr/libexec/PlistBuddy -c 'Print :id' "$tmp/submit.plist" 2>/dev/null) || id=""
status=$(/usr/libexec/PlistBuddy -c 'Print :status' "$tmp/submit.plist" 2>/dev/null) || status=""
[[ -n $id ]] ||
    fail "no result from the notary service: the submission did not start, or its wait ended without one: $(redact <"$tmp/submit.plist")"
echo "submission <SUBMISSION>: $status"
if [[ $status != Accepted ]]; then
    # A failing log fetch must not end the script before the fail line.
    xcrun notarytool log "$id" --keychain-profile "$keychain_profile" \
        ${keychain_option[@]+"${keychain_option[@]}"} 2>&1 | redact ||
        echo "notarize.sh: could not fetch the notarisation log" >&2
    fail "notarisation was not accepted (status: ${status:-none})"
fi

xcrun stapler staple "$app" 2>&1 | redact || fail "stapler staple failed"
xcrun stapler validate "$app" 2>&1 | redact || fail "stapler validate failed"
assessment_status=0
if [[ $app == *.dmg ]]; then
    assessment=$(spctl -a -vv -t open --context context:primary-signature "$app" 2>&1) || assessment_status=$?
else
    assessment=$(spctl -a -vv -t exec "$app" 2>&1) || assessment_status=$?
fi
redact <<<"$assessment"
((assessment_status == 0)) || fail "spctl assessment failed"
grep -qx 'source=Notarized Developer ID' <<<"$assessment" || fail "the assessment did not say Notarized Developer ID"
