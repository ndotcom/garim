#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Signs an unsigned build for Developer ID distribution: embeds the two
# provisioning profiles, writes the team prefix into the entitlements and
# the extension's Mach service name, and signs inside-out with the hardened
# runtime and a secure timestamp. Runs on the maintainer's Mac only.
#
# usage: scripts/sign.sh [--keychain <file>] <Garim.app> <app profile> <extension profile>
#        scripts/sign.sh --host [--keychain <file>] [--extension-profile-not-before <YYYY-MM-DD>]
#            <Garim.app> <app profile> <extension profile> [--minimum report]
#
# Without --host it signs the tool bundle of scripts/build.sh: the
# extension, then the app, with ContainerApp/ContainerApp.entitlements.
# With --host it signs the host bundle of scripts/bundle-host.sh: it runs
# check-bundle.sh first and stops if the bundle fails it, signs the ONNX
# Runtime library (no entitlements), the extension, then the app with
# HostApp/HostApp.entitlements, and runs the check again on the signed
# bundle. --minimum report is passed on to the check (for the time between
# pinning a library built for a newer macOS and raising the declared
# minimum); such a bundle is not notarised and not given to anyone.
# --extension-profile-not-before (with --host only) is the date the camera
# extension's VERSION file records as profile-expires (release.sh passes
# it): the extension's profile must not end on an earlier day, else nothing
# is signed. An installed extension keeps the profile it was signed with for
# as long as its version stands, so a recorded date beyond this profile's
# end would promise more than the profile holds.
#
# The two bundles share a name and an identifier, so the script is told
# which one it signs, and what the bundle holds must agree: before any
# profile or identity is read, a bundle with the runtime library or the
# models is refused without --host, and one with neither with --host.
#
# The identity is the one "Developer ID Application" identity in the
# keychain; the team identifier is read from it. --keychain names the
# keychain file to search and sign from (a signing job's own keychain)
# instead of the user's search list: an absolute path to a regular file, so
# that security and codesign cannot find another file of that name, given
# to them as it is. --host, --keychain and --extension-profile-not-before
# come before the bundle, in any order, each once. Neither the identity's
# name nor the team is written to a file under the repository, and the output shows them as <TEAM> and <NAME>.
# Temporary files live in a directory under $TMPDIR, removed on exit.
# Exit status: 64 bad usage or the wrong bundle; 1 the bundle fails its
# check, a missing profile, or a signing or verification failure; 70 the
# check could not run.

set -euo pipefail

usage() {
    echo "usage: $0 [--keychain <file>] <Garim.app> <app profile> <extension profile>" >&2
    echo "       $0 --host [--keychain <file>] [--extension-profile-not-before <YYYY-MM-DD>] <Garim.app> <app profile> <extension profile> [--minimum report]" >&2
    exit 64
}

host=0
minimum=""
# Read by find_identity (lib-identity.sh) as well.
keychain=""
not_before=""
while [[ ${1:-} == --host || ${1:-} == --keychain || ${1:-} == --extension-profile-not-before ]]; do
    if [[ $1 == --host ]]; then
        ((!host)) || usage
        host=1
        shift
    elif [[ $1 == --keychain ]]; then
        [[ -z $keychain && $# -ge 2 && -n $2 ]] || usage
        keychain=$2
        shift 2
    else
        # Spelled out: a range such as 0-9 can match other digits in some locales.
        [[ -z $not_before && $# -ge 2 && $2 =~ ^[0123456789]{4}-[0123456789]{2}-[0123456789]{2}$ ]] || usage
        not_before=$2
        shift 2
    fi
done
# Decided after the loop: the options come in any order.
[[ -z $not_before ]] || ((host)) || usage
if ((host)) && [[ $# -eq 5 && $4 == --minimum && $5 == report ]]; then
    minimum=report
elif [[ $# -ne 3 ]]; then
    usage
fi
# An option among the bundle and the profiles is a mistake, not a path.
[[ $1 != --* && $2 != --* && $3 != --* ]] || usage
keychain_option=()
if [[ -n $keychain ]]; then
    if [[ $keychain != /* ]]; then
        echo "sign.sh: --keychain: not an absolute path: $keychain" >&2
        exit 64
    fi
    if [[ ! -f $keychain ]]; then
        echo "sign.sh: --keychain: not a regular file: $keychain" >&2
        exit 64
    fi
    keychain_option=(--keychain "$keychain")
fi
app=${1%/}
app_profile=$2
extension_profile=$3

# holds_host_parts: the bundle holds the runtime library or the models,
# which only the host bundle has; a dangling link counts as present. True
# also for a host bundle assembled only half-way.
holds_host_parts() {
    local part
    for part in "$app/Contents/Frameworks/libonnxruntime.dylib" "$app/Contents/Resources/models"; do
        [[ -e $part || -L $part ]] && return 0
    done
    return 1
}

if ((host)); then
    if ! holds_host_parts; then
        echo "sign.sh: $app is not the host bundle (it carries neither Contents/Frameworks/libonnxruntime.dylib nor Contents/Resources/models)" >&2
        exit 64
    fi
elif holds_host_parts; then
    echo "sign.sh: $app is the host bundle (it carries libonnxruntime.dylib or the models); without --host this script signs only the tool bundle of scripts/build.sh; pass --host to sign the host bundle" >&2
    exit 64
fi

root=$(cd "$(dirname "$0")/.." && pwd)
app_id=me.netwalk.garim
extension_id=me.netwalk.garim.camera-extension
extension="$app/Contents/Library/SystemExtensions/$extension_id.systemextension"
library="$app/Contents/Frameworks/libonnxruntime.dylib"
app_entitlements=$root/ContainerApp/ContainerApp.entitlements
minimum_warning="sign.sh: --minimum report: the bundle's minimum macOS is reported, not enforced; do not give this bundle to anyone"

# Ends every failure message once the host bundle has been changed (the
# profiles copied in, the extension's plist edited, the library signed):
# such a bundle is not signed again. Empty on the tool path.
changed=""

fail() {
    echo "sign.sh: $*$changed" >&2
    exit 1
}

# check_bundle <failure message>: check-bundle.sh on $app against the
# repository's manifest, its i18n directory (the extension's usage text)
# and its "not running" picture (the extension's copy must be that file).
# Its output is shown as it is: it carries no identity (and the team
# is not known yet the first time). Exit 1 when the bundle fails the check,
# 70 when the check could not run.
check_bundle() {
    local status=0
    "$root/scripts/check-bundle.sh" "$app" --manifest "$root/../../models/MANIFEST.toml" \
        --i18n "$root/../../i18n" --extension-version "$root/CameraExtension/VERSION" \
        --not-running "$root/../../assets/not-running/not-running.png" \
        ${minimum:+--minimum "$minimum"} || status=$?
    case $status in
    0) ;;
    1) fail "$1" ;;
    *)
        echo "sign.sh: the check could not run (status $status)${changed:-; nothing was signed}" >&2
        exit 70
        ;;
    esac
}

# The host bundle is checked before anything else is read.
if ((host)); then
    app_entitlements=$root/HostApp/HostApp.entitlements
    echo "sign.sh: the host bundle (app entitlements: HostApp/HostApp.entitlements)"
    check_bundle "the bundle fails its check; nothing was signed"
    [[ -z $minimum ]] || echo "$minimum_warning"
fi

[[ -d $app && -d $extension ]] || fail "not a Garim.app with the extension embedded: $app"
[[ -f $app_profile ]] || fail "no such profile: $app_profile"
[[ -f $extension_profile ]] || fail "no such profile: $extension_profile"

tmp=$(mktemp -d "${TMPDIR:-/tmp}/garim-sign.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

# --- The identity -----------------------------------------------------------

# find_identity sets identity, name and team; redact replaces them in
# everything this script prints. The library is linted on its own.
identity="" team=""
# shellcheck source=lib-identity.sh disable=SC1091
source "$root/scripts/lib-identity.sh"
find_identity

# --- The profiles -------------------------------------------------------------

# day_before <a> <b>: a's calendar day is earlier than b's. Each starts with
# YYYY-MM-DD (b may be a timestamp); the days are compared as eight-digit
# numbers, so no locale's ordering takes part.
day_before() {
    local a=${1:0:10} b=${2:0:10}
    ((10#${a//-/} < 10#${b//-/}))
}

# check_profile <profile> <bundle id> [entitlement]: the profile is for
# <team>.<bundle id>, has not expired, lists the signing certificate among
# its DeveloperCertificates, and, if given, grants <entitlement> as true.
# Leaves its ExpirationDate in profile_expires.
profile_expires=""
check_profile() {
    local decoded="$tmp/profile.plist" application_id expires now
    security cms -D -i "$1" >"$decoded" 2>/dev/null || fail "cannot decode $1"
    application_id=$(/usr/libexec/PlistBuddy -c 'Print :Entitlements:com.apple.application-identifier' "$decoded") ||
        fail "$1 has no application identifier"
    [[ $application_id == "$team.$2" ]] ||
        fail "$1 is for $(redact <<<"$application_id"), not <TEAM>.$2"
    expires=$(plutil -extract ExpirationDate raw -o - "$decoded") || fail "$1 has no expiration date"
    # day_before reads the first ten characters as a day; anything else would
    # compare as "not before" without a word.
    [[ ${expires:0:10} =~ ^[0123456789]{4}-[0123456789]{2}-[0123456789]{2}$ ]] ||
        fail "$1 has an expiration date of another form"
    profile_expires=$expires
    now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
    [[ $expires > $now ]] || fail "$1 expired on $expires"
    profile_has_certificate "$decoded" || fail "$1 does not list the signing certificate"
    if [[ $# -ge 3 ]]; then
        [[ $(/usr/libexec/PlistBuddy -c "Print :Entitlements:$3" "$decoded" 2>/dev/null) == true ]] ||
            fail "$1 does not grant $3"
    fi
    echo "profile for <TEAM>.$2 valid until $expires, lists the signing certificate${3:+, grants $3}"
}

# profile_has_certificate <decoded profile>: one DeveloperCertificates entry
# is the signing certificate. find-identity's hash is the SHA-1 of the
# certificate's DER, which is what each entry holds. Prints neither.
profile_has_certificate() {
    local index=0 certificate sha1
    while certificate=$(plutil -extract "DeveloperCertificates.$index" raw -o - "$1" 2>/dev/null); do
        sha1=$(base64 -D <<<"$certificate" | shasum -a 1 | awk '{ print toupper($1) }') ||
            fail "cannot hash a certificate of the profile"
        [[ $sha1 == "$identity" ]] && return 0
        index=$((index + 1))
    done
    return 1
}

check_profile "$extension_profile" "$extension_id"
if [[ -n $not_before ]] && day_before "$profile_expires" "$not_before"; then
    fail "$extension_profile ends on $profile_expires, before the recorded $not_before: the VERSION file's profile-expires is later than this profile's end"
fi
check_profile "$app_profile" "$app_id" com.apple.developer.system-extension.install
if ((host)); then
    changed="; assemble the bundle again before signing"
fi
# A profile downloaded with a browser carries a quarantine attribute and the
# address it came from; cp, also with -X, carries the quarantine attribute
# along, and so does a file written over, so a NEW file is written with the
# profile's bytes only (a link in its place is removed, not written through).
for dst in "$extension/Contents/embedded.provisionprofile" "$app/Contents/embedded.provisionprofile"; do
    [[ ! -e $dst && ! -L $dst ]] || rm -- "$dst" || fail "cannot remove the embedded profile $dst"
done
cat "$extension_profile" >"$extension/Contents/embedded.provisionprofile"
cat "$app_profile" >"$app/Contents/embedded.provisionprofile"

# --- Entitlements and the Mach service name -----------------------------------

# entitlements <template> <bundle id> <output>: the template with the team
# prefix written in, plus the App ID and team entitlements a restricted
# entitlement is matched through (TN3125).
entitlements() {
    sed -e "s/\$(TeamIdentifierPrefix)/$team./g" "$1" >"$3" || fail "cannot write the entitlements for $2"
    /usr/libexec/PlistBuddy \
        -c "Add :com.apple.application-identifier string $team.$2" \
        -c "Add :com.apple.developer.team-identifier string $team" \
        "$3" 2>&1 | redact || fail "cannot add the App ID entitlements for $2"
    plutil -lint "$3" >/dev/null || fail "bad entitlements for $2"
}

entitlements "$root/CameraExtension/CameraExtension.entitlements" "$extension_id" "$tmp/extension.entitlements"
entitlements "$app_entitlements" "$app_id" "$tmp/app.entitlements"

# A child of the app group <TEAM>.me.netwalk.garim. Set, not appended, so a
# second run gives the same value.
/usr/libexec/PlistBuddy -c "Set :CMIOExtension:CMIOExtensionMachServiceName $team.$extension_id" \
    "$extension/Contents/Info.plist" 2>&1 | redact || fail "cannot set the Mach service name"

# --- Sign, inside-out, no --deep ----------------------------------------------

sign() {
    codesign --force --options runtime --timestamp --entitlements "$2" --sign "$identity" \
        ${keychain_option[@]+"${keychain_option[@]}"} "$1" 2>&1 | redact ||
        fail "codesign of $1 failed"
}

# Not exercised with a signing identity by any test; read by review.
# The host's runtime library is nested code, so it is signed before the app
# whose seal covers it, and with no entitlements: Apple, "Creating
# distribution-signed code for the Mac" (sign from the inside out; do not
# apply entitlements to library code). --force replaces the signature the
# library came with. The verification below proves this order only on a
# first signing: signing an already signed library again with the same
# identity and flags gives the same code hash, so sign a freshly assembled
# bundle.
if ((host)); then
    codesign --force --options runtime --timestamp --sign "$identity" \
        ${keychain_option[@]+"${keychain_option[@]}"} "$library" 2>&1 | redact ||
        fail "codesign of $library failed"
fi

sign "$extension" "$tmp/extension.entitlements"
sign "$app" "$tmp/app.entitlements"

# --- Verify -----------------------------------------------------------------

# verify <bundle> <expected entitlements>: a valid signature with the
# hardened runtime, a secure timestamp, this team, and exactly the expected
# entitlements.
verify() {
    local info
    codesign --verify --strict --deep --verbose=2 "$1" 2>&1 | redact ||
        fail "codesign --verify of $1 failed"
    info=$(codesign -d --verbose=4 "$1" 2>&1) || fail "$1: cannot read the signature"
    redact <<<"$info"
    grep -Eq '^CodeDirectory .*flags=0x[0-9a-f]+\([^)]*runtime' <<<"$info" || fail "$1: no hardened runtime"
    grep -q '^Timestamp=' <<<"$info" || fail "$1: no secure timestamp"
    grep -qx "TeamIdentifier=$team" <<<"$info" || fail "$1: wrong team"
    codesign -d --entitlements - --xml "$1" 2>/dev/null >"$tmp/actual.plist" ||
        fail "$1: cannot read the entitlements"
    plutil -convert xml1 -o "$tmp/actual.xml" "$tmp/actual.plist" || fail "$1: cannot convert its entitlements"
    plutil -convert xml1 -o "$tmp/expected.xml" "$2" || fail "$2: cannot convert the entitlements"
    cmp -s "$tmp/actual.xml" "$tmp/expected.xml" || fail "$1: entitlements differ from $2"
    redact <"$tmp/actual.xml"
}

# Not exercised with a signing identity by any test; read by review.
# verify_library: the runtime library has a valid signature, a secure
# timestamp, this team (so the hardened app's library validation loads it),
# and no entitlements: `codesign -d --entitlements - --xml` writes nothing
# to stdout for code that has none.
verify_library() {
    local info
    codesign --verify --strict --verbose=2 "$library" 2>&1 | redact ||
        fail "codesign --verify of $library failed"
    info=$(codesign -d --verbose=4 "$library" 2>&1) || fail "$library: cannot read the signature"
    redact <<<"$info"
    grep -q '^Timestamp=' <<<"$info" || fail "$library: no secure timestamp"
    grep -qx "TeamIdentifier=$team" <<<"$info" || fail "$library: wrong team"
    codesign -d --entitlements - --xml "$library" 2>/dev/null >"$tmp/library.plist" ||
        fail "$library: cannot read the entitlements"
    [[ ! -s $tmp/library.plist ]] || fail "$library: has entitlements"
}

verify "$extension" "$tmp/extension.entitlements"
verify "$app" "$tmp/app.entitlements"

# Not exercised with a signing identity by any test; read by review.
# The signed host bundle is checked again: signing adds files (the
# profiles, the signatures) and must leave the layout the check accepts.
if ((host)); then
    verify_library
    check_bundle "the signed bundle fails its check"
fi

echo "signed: $app"
if [[ -n $minimum ]]; then
    echo "$minimum_warning"
    echo "sign.sh: --minimum report: nothing in the bundle shows this; do not notarise it"
fi
