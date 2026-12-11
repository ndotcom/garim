# SPDX-License-Identifier: GPL-3.0-or-later
# shellcheck shell=bash
# shellcheck disable=SC2154 # team is the caller's (lib-identity.sh's find_identity)
#
# The developer team in the host's Info.plist and the requirement an update
# must satisfy (ADR-0029); sourced, never run. scripts/release.sh sources it
# after lib-identity.sh.
#
# An installed Garim builds the requirement a downloaded update must satisfy
# from the key GarimDeveloperTeam in its own Info.plist; a bundle without the
# key never updates itself. release.sh writes the key into the assembled host
# before the bundle is checked and signed, and checks the update file's app
# and the image's app against the requirement built from the entry read back
# from each app's own plist.
#
# Needs from the caller: the variables `team`, `name` and `identity` and the
# function `redact` (lib-identity.sh). It reads `team` and assigns none of
# the caller's names; it sets two globals on purpose, `developer_team_entry`
# and `update_requirement`. No function exits: each checks every command's
# status itself and, on failure, prints one line beginning "update entry: "
# to stderr and returns 1. Call each on the left of || or inside `if`, so
# that a caller's ERR trap and errexit do not act on its status. Nothing
# printed holds the team: what is shown goes through `redact`, and the value
# that is judged is captured and never printed.

DEVELOPER_TEAM_KEY=GarimDeveloperTeam
# Fixed here; never read from the app being checked.
UPDATE_APP_ID=me.netwalk.garim

# write_developer_team <Info.plist>: inserts the key with the value $team.
# plutil refuses a key that is already there and leaves the file as it was.
write_developer_team() {
    local output
    if output=$(plutil -insert "$DEVELOPER_TEAM_KEY" -string "$team" "$1" 2>&1); then
        return 0
    fi
    [[ -z $output ]] || printf '%s\n' "$output" | redact >&2
    echo "update entry: $DEVELOPER_TEAM_KEY could not be written into $1 (is it already there?)" >&2
    return 1
}

# read_developer_team <Garim.app>: sets developer_team_entry. The key's XML
# form must be exactly the five lines plutil prints for one string of ten
# characters A-Z and 0-9 (a value with a newline, an integer, an array,
# a dict or data has another form).
read_developer_team() {
    local LC_ALL=C plist=$1/Contents/Info.plist capture line form='^<string>([A-Z0-9]{10})</string>$'
    local -a lines=()
    if ! capture=$(plutil -extract "$DEVELOPER_TEAM_KEY" xml1 -o - "$plist" 2>/dev/null); then
        echo "update entry: $plist has no $DEVELOPER_TEAM_KEY" >&2
        return 1
    fi
    # $( ) drops the final newline; the here-string gives it back, so five
    # lines read as five and a value over two lines as six.
    while IFS= read -r line; do lines+=("$line"); done <<<"$capture"
    if [[ ${#lines[@]} -ne 5 ||
        ${lines[0]} != '<?xml version="1.0" encoding="UTF-8"?>' ||
        ${lines[1]} != '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">' ||
        ${lines[2]} != '<plist version="1.0">' ||
        ${lines[4]} != '</plist>' ||
        ! ${lines[3]} =~ $form ]]; then
        echo "update entry: $DEVELOPER_TEAM_KEY in $plist is not one string of ten characters A-Z and 0-9" >&2
        return 1
    fi
    developer_team_entry=${BASH_REMATCH[1]}
}

# developer_team_is_the_signing_team <Garim.app>: the entry is $team; neither
# value is named on failure.
developer_team_is_the_signing_team() {
    read_developer_team "$1" || return 1
    if [[ $developer_team_entry != "$team" ]]; then
        echo "update entry: $DEVELOPER_TEAM_KEY in $1/Contents/Info.plist is not the team of the signing identity" >&2
        return 1
    fi
}

# build_update_requirement: sets update_requirement from developer_team_entry,
# the requirement ADR-0029 has an installed Garim test an update against. The
# leading = is codesign's mark for a requirement given as text.
build_update_requirement() {
    printf -v update_requirement '=identifier "%s" and anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] and certificate leaf[field.1.2.840.113635.100.6.1.13] and certificate leaf[subject.OU] = "%s" and notarized' \
        "$UPDATE_APP_ID" "$developer_team_entry"
}

# update_app_satisfies <Garim.app> <label>: the app's entry is the signing
# team and the app satisfies the requirement built from that entry. With
# --deep, codesign tests the requirement on the top-level code and the
# signatures of all nested code, so the camera extension's own identifier
# does not fail it.
update_app_satisfies() {
    local codesign_output codesign_status
    developer_team_is_the_signing_team "$1" || return 1
    build_update_requirement
    if codesign_output=$(codesign --verify --deep --strict --test-requirement="$update_requirement" "$1" 2>&1); then
        codesign_status=0
    else
        codesign_status=$?
    fi
    [[ -z $codesign_output ]] || printf '%s\n' "$codesign_output" | redact >&2
    if ((codesign_status != 0)); then
        echo "update entry: $2 does not satisfy the update requirement" >&2
        return 1
    fi
    echo "$2 names the signing team and satisfies the update requirement"
}

# carries_no_quarantine <directory>: no file or link under it (its own node,
# -s) carries com.apple.quarantine. xattr exits 0 with or without it.
carries_no_quarantine() {
    local listing line
    if ! listing=$(xattr -rs "$1" 2>/dev/null); then
        echo "update entry: the extended attributes of $1 could not be read" >&2
        return 1
    fi
    while IFS= read -r line; do
        if [[ $line == *': com.apple.quarantine' ]]; then
            echo "update entry: $1 carries com.apple.quarantine" >&2
            return 1
        fi
    done <<<"$listing"
}
