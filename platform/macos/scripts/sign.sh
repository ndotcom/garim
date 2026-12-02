#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Signs an unsigned build (scripts/build.sh) for Developer ID distribution:
# embeds the two provisioning profiles, writes the team prefix into the
# entitlements and the extension's Mach service name, and signs inside-out
# (extension, then app) with the hardened runtime and a secure timestamp.
# Runs on the maintainer's Mac only.
#
# usage: scripts/sign.sh <Garim.app> <app profile> <extension profile>
#
# The identity is the one "Developer ID Application" identity in the
# keychain; the team identifier is read from it. Neither is written to a
# file under the repository, and the output shows them as <TEAM> and <NAME>.
# Temporary files live in a directory under $TMPDIR, removed on exit.

set -euo pipefail

if [[ $# -ne 3 ]]; then
    echo "usage: $0 <Garim.app> <app profile> <extension profile>" >&2
    exit 64
fi
app=${1%/}
app_profile=$2
extension_profile=$3

# The host bundle (scripts/bundle-host.sh) shares this bundle's name and
# identifier, but this script would give it the tool's entitlements and
# leave its runtime library unsigned. Refused before any identity is read,
# also when it is assembled only half-way (the model in, the library not).
if [[ -e $app/Contents/Frameworks/libonnxruntime.dylib || -e $app/Contents/Resources/models ]]; then
    echo "sign.sh: $app is the host bundle (it carries libonnxruntime.dylib); this script signs only the tool bundle of scripts/build.sh" >&2
    exit 64
fi

root=$(cd "$(dirname "$0")/.." && pwd)
app_id=me.netwalk.garim
extension_id=me.netwalk.garim.camera-extension
extension="$app/Contents/Library/SystemExtensions/$extension_id.systemextension"

fail() {
    echo "sign.sh: $*" >&2
    exit 1
}

[[ -d $app && -d $extension ]] || fail "not a Garim.app with the extension embedded: $app"
[[ -f $app_profile ]] || fail "no such profile: $app_profile"
[[ -f $extension_profile ]] || fail "no such profile: $extension_profile"

tmp=$(mktemp -d "${TMPDIR:-/tmp}/garim-sign.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

# --- The identity -----------------------------------------------------------

identities=$(security find-identity -v -p codesigning | grep -F '"Developer ID Application: ' || true)
count=$(grep -c . <<<"$identities" || true)
[[ $count -eq 1 ]] || fail "expected one Developer ID Application identity in the keychain, found $count"
identity=$(awk '{ print $2 }' <<<"$identities")
name=$(sed -E 's/^[^"]*"(.*)"$/\1/' <<<"$identities")
team=$(sed -E 's/.*\(([A-Z0-9]{10})\)$/\1/' <<<"$name")
[[ $identity =~ ^[0-9A-F]{40}$ ]] || fail "could not read the identity's hash"
[[ $team =~ ^[A-Z0-9]{10}$ ]] || fail "could not read the team identifier from the identity's name"

# Replaces the identity strings in everything this script prints.
redact() {
    GARIM_TEAM=$team GARIM_NAME=$name GARIM_IDENTITY=$identity perl -pe '
        s/\Q$ENV{GARIM_NAME}\E/<NAME>/g;
        s/\Q$ENV{GARIM_IDENTITY}\E/<IDENTITY>/g;
        s/\Q$ENV{GARIM_TEAM}\E/<TEAM>/g;'
}

# --- The profiles -------------------------------------------------------------

# check_profile <profile> <bundle id> [entitlement]: the profile is for
# <team>.<bundle id>, has not expired, lists the signing certificate among
# its DeveloperCertificates, and, if given, grants <entitlement> as true.
check_profile() {
    local decoded="$tmp/profile.plist" application_id expires now
    security cms -D -i "$1" >"$decoded" 2>/dev/null || fail "cannot decode $1"
    application_id=$(/usr/libexec/PlistBuddy -c 'Print :Entitlements:com.apple.application-identifier' "$decoded") ||
        fail "$1 has no application identifier"
    [[ $application_id == "$team.$2" ]] ||
        fail "$1 is for $(redact <<<"$application_id"), not <TEAM>.$2"
    expires=$(plutil -extract ExpirationDate raw -o - "$decoded") || fail "$1 has no expiration date"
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
check_profile "$app_profile" "$app_id" com.apple.developer.system-extension.install
cp "$extension_profile" "$extension/Contents/embedded.provisionprofile"
cp "$app_profile" "$app/Contents/embedded.provisionprofile"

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
entitlements "$root/ContainerApp/ContainerApp.entitlements" "$app_id" "$tmp/app.entitlements"

# A child of the app group <TEAM>.me.netwalk.garim. Set, not appended, so a
# second run gives the same value.
/usr/libexec/PlistBuddy -c "Set :CMIOExtension:CMIOExtensionMachServiceName $team.$extension_id" \
    "$extension/Contents/Info.plist" 2>&1 | redact || fail "cannot set the Mach service name"

# --- Sign, inside-out, no --deep ----------------------------------------------

sign() {
    codesign --force --options runtime --timestamp --entitlements "$2" --sign "$identity" "$1" 2>&1 | redact ||
        fail "codesign of $1 failed"
}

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

verify "$extension" "$tmp/extension.entitlements"
verify "$app" "$tmp/app.entitlements"
echo "signed: $app"
