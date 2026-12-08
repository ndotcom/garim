# SPDX-License-Identifier: GPL-3.0-or-later
# shellcheck shell=bash
#
# The signing identity, shared by scripts/sign.sh and scripts/release.sh;
# sourced, never run.
#
# find_identity sets `identity` (the certificate's SHA-1, as codesign takes
# it), `name` ("Developer ID Application: ... (<TEAM>)") and `team`, from
# the one "Developer ID Application" identity in the keychain; any other
# count, or a hash or team it cannot read, ends in the caller's `fail`.
# redact replaces the three in its input with <IDENTITY>, <NAME> and
# <TEAM>: nothing a caller prints shows them, and neither is written to a
# file under the repository.

find_identity() {
    local identities count
    identities=$(security find-identity -v -p codesigning | grep -F '"Developer ID Application: ' || true)
    count=$(grep -c . <<<"$identities" || true)
    [[ $count -eq 1 ]] || fail "expected one Developer ID Application identity in the keychain, found $count"
    identity=$(awk '{ print $2 }' <<<"$identities")
    name=$(sed -E 's/^[^"]*"(.*)"$/\1/' <<<"$identities")
    team=$(sed -E 's/.*\(([A-Z0-9]{10})\)$/\1/' <<<"$name")
    [[ $identity =~ ^[0-9A-F]{40}$ ]] || fail "could not read the identity's hash"
    [[ $team =~ ^[A-Z0-9]{10}$ ]] || fail "could not read the team identifier from the identity's name"
}

redact() {
    GARIM_TEAM=$team GARIM_NAME=$name GARIM_IDENTITY=$identity perl -pe '
        s/\Q$ENV{GARIM_NAME}\E/<NAME>/g;
        s/\Q$ENV{GARIM_IDENTITY}\E/<IDENTITY>/g;
        s/\Q$ENV{GARIM_TEAM}\E/<TEAM>/g;'
}
