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
# It searches the caller's `keychain` (a keychain file, given to security as
# it is) when that is set and not empty, else the user's search list. When
# no valid identity is found it looks once more without -v: an identity
# listed there is present but not valid (its chain lacks the Developer ID
# intermediate certificate, or it has expired), and the failure says so
# without naming it.
# redact replaces the three in its input with <IDENTITY>, <NAME> and
# <TEAM>: nothing a caller prints shows them, and neither is written to a
# file under the repository.

find_identity() {
    local identities listed count search
    search=()
    [[ -z ${keychain:-} ]] || search=("$keychain")
    identities=$(security find-identity -v -p codesigning ${search[@]+"${search[@]}"} |
        grep -F '"Developer ID Application: ' || true)
    count=$(grep -c . <<<"$identities" || true)
    if [[ $count -eq 0 ]]; then
        listed=$(security find-identity -p codesigning ${search[@]+"${search[@]}"} || true)
        ! grep -qF '"Developer ID Application: ' <<<"$listed" ||
            fail "found a Developer ID Application identity that is not valid: its certificate chain is incomplete (the Developer ID intermediate certificate is missing) or it has expired"
    fi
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
