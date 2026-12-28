#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Builds Garim's macOS disk image from a clean checkout: the host bundle of
# ADR-0019 in release form, checked by check-bundle.sh, then (signed) signed,
# notarised and stapled; the image made by make-dmg.sh, then (signed)
# signed, notarised and stapled; then the image mounted read-only and the
# app inside checked again. The outputs are moved to --out last; the
# unsigned forms leave only the image (and with --for-signing the bundle's
# archive).
#
# The signed form also makes the update file of ADR-0029: it writes the
# signing identity's team into the unpacked host's Info.plist as
# GarimDeveloperTeam before that bundle is checked again (check-bundle.sh
# --developer-team required) and signed, since an installed Garim builds from
# that entry the requirement an update must satisfy (lib-update-entry.sh).
# After the app is stapled it is zipped (refused if it carries a quarantine
# attribute), the zip is unpacked again, and the unpacked app, and later the
# image's app, must name the signing team and satisfy that requirement. It
# leaves Garim-<version>-macos-arm64.dmg, Garim-<version>-macos-arm64.zip and
# beside each <file>.sha256 (its SHA-256 in the line `shasum -a 256` writes).
# A run of any form that fails during the hand-over takes back what it put
# into --out (in the unsigned forms, the image and the archive). Nothing is
# published: uploading and publishing are the maintainer's steps, and the
# signed update manifest is made by a separate workflow started by hand, as
# ADR-0029 section 4 decides.
#
# usage: scripts/release.sh --unsigned [--for-signing] --third-party-licences <file> --out <dir>
#        scripts/release.sh --app-profile <file> --extension-profile <file>
#            --notary-profile <name> [--keychain <file>] --out <dir>
#        scripts/release.sh --sign-bundle <archive> --bundle-sha256 <hex>
#            --app-profile <file> --extension-profile <file>
#            --notary-profile <name> [--keychain <file>] --out <dir>
#
# Building and signing can be two runs, so that the run that holds the key
# builds nothing. --unsigned --for-signing builds as --unsigned does, refuses
# ignored paths and Cargo and Rust variables as the signed form does, and also
# leaves the checked, unsigned bundle as
# Garim-<version>-macos-arm64-unsigned-bundle[-<commit, 12>].zip (ditto
# --norsrc --noextattr --noqtn) and prints its name, size and SHA-256.
# --sign-bundle signs such an archive: it builds nothing and fetches no page;
# under the signed form's refusals of the checkout and the tag, it copies the
# archive into its work directory, requires the copy's SHA-256 to be
# --bundle-sha256, finds the identity only then, unpacks it (refusing an entry
# outside Garim.app, an entry that is not a plain file or directory (a link
# among them), AppleDouble, quarantine, or a bundle already signed) and goes
# on as the signed form does from its developer team on; stderr says first and
# last that the bundle's origin is the caller's word. The one-run signed form
# takes the same way: it packs the checked bundle, then unpacks and signs
# that, so the bundle signed is the archive's in both.
#
# --keychain names the keychain file that holds the signing identity and the
# notary profile when it is not the user's search list (a signing job's own
# keychain); it is resolved (links included), must lie outside the checkout,
# and is passed on by that path to find-identity, sign.sh, both notarize.sh
# runs and the image's signing, and to nothing else.
#
# What it does depends on one fact, read before anything is built: whether
# HEAD is exactly the commit of the tag v<workspace version>.
#   signed               HEAD must be at the tag (and the version not
#                        0.0.0). The licence page is the one the release
#                        workflow rendered for the tag's push
#                        (fetch-licence-page.sh); SOURCE.txt names the tag;
#                        check-bundle.sh --release on the built bundle,
#                        and with --developer-team required on the unpacked
#                        one and on the mounted app (the developer team is
#                        this form's alone). Image
#                        Garim-<version>-macos-arm64.dmg,
#                        update file Garim-<version>-macos-arm64.zip and
#                        their two .sha256 files.
#   unsigned, at the tag the release workflow's run of the tag's push (or a
#                        manual run of it started on the tag's ref): the
#                        same SOURCE.txt and checks except the developer
#                        team; signing, notarising and stapling left out.
#                        Image Garim-<version>-macos-arm64-unsigned.dmg.
#   unsigned, off the tag a manual run of the release workflow started on
#                        another ref, or a local try: SOURCE.txt
#                        names HEAD's full commit id, which check-bundle.sh
#                        accepts only without --release, so the check runs
#                        without it and this script requires the licence
#                        page, SOURCE.txt and the version as CFBundleVersion
#                        itself. The image is not a release, and stderr says
#                        so first and last. Image
#                        Garim-<version>-macos-arm64-unsigned-<commit, 12>.dmg.
# The unsigned forms never run security, codesign, xcrun or spctl.
#
# The camera extension's VERSION file records, as profile-expires, the UTC
# day on which the profile its version was first released with ends; an
# installed extension keeps that profile for as long as its version stands.
# The forms that build (--unsigned, --unsigned --for-signing and the one-run
# signed form) refuse to start when that day is less than five years after
# today (`date -u`), before anything is built: the extension's version must
# then be raised with a new profile. --sign-bundle builds nothing and does
# not make this check. The forms that sign pass the recorded day to sign.sh
# (--extension-profile-not-before), which refuses an extension profile that
# ends earlier.
#
# The checkout must have no change, no untracked file and no path marked
# skip-worktree or assume-unchanged; the signed forms and --for-signing also
# refuse any path hidden by an ignore rule (.gitignore, .git/info/exclude or
# the global excludes file) other than the build directories target/ and
# platform/macos/build/, so that no ignored .cargo/config or other input joins
# the build. Those two are tolerated; only target/ is reused, where
# scripts/fetch_onnxruntime.py keeps the pinned ONNX Runtime, checked against
# its SHA-256 (the build configures fresh directories under the work
# directory). A fresh clone is the releaser's step (README.md, "Release"). The
# signed form and --for-signing refuse to start under the Cargo and Rust
# variables that check_rust_environment names, prints the active Rust
# toolchain, and names any Cargo configuration file above the checkout or in
# CARGO_HOME, which cargo would also read. C toolchain variables (CC, CFLAGS,
# SDKROOT, DEVELOPER_DIR and the like) are not checked; keeping them unset is
# the releaser's part.
#
# The work happens in a new directory under $TMPDIR (which must lie outside
# the checkout), removed on exit (left, and said so, only when a mounted
# volume cannot be detached). Profiles are linked from there, never copied.
# The identity is printed only as <IDENTITY>, <NAME> and <TEAM>
# (lib-identity.sh).
# A TERM or HUP ends the run at once: the commands it started are ended, a
# volume it attached is detached and the work directory removed. An INT sent
# to this script's process alone does not stop it (bash waits for the
# running command and then goes on); Ctrl-C in a terminal reaches the whole
# process group and ends both.
# Exit status: 64 bad usage or a refused argument; 1 a refusal of the
# checkout or the environment, or a failed step (named on stderr).

set -Eeuo pipefail

# day_before <a> <b>: a's calendar day is earlier than b's. Each starts with
# YYYY-MM-DD (b may be a timestamp); the days are compared as eight-digit
# numbers, so no locale's ordering takes part.
day_before() {
    local a=${1:0:10} b=${2:0:10}
    ((10#${a//-/} < 10#${b//-/}))
}

scripts=$(cd "$(dirname "$0")" && pwd -P)
repository=$(cd "$scripts/../../.." && pwd -P)
# find_identity sets identity, name and team; this script reads identity.
# It searches $keychain (--keychain) when that is not empty.
identity="" keychain=""
# shellcheck source=lib-identity.sh disable=SC1091
source "$scripts/lib-identity.sh"
# The developer team in the host's Info.plist and the update requirement.
# shellcheck source=lib-update-entry.sh disable=SC1091
source "$scripts/lib-update-entry.sh"

usage() {
    echo "usage: $0 --unsigned [--for-signing] --third-party-licences <file> --out <dir>" >&2
    echo "       $0 --app-profile <file> --extension-profile <file> --notary-profile <name> [--keychain <file>] --out <dir>" >&2
    echo "       $0 --sign-bundle <archive> --bundle-sha256 <hex> --app-profile <file> --extension-profile <file> --notary-profile <name> [--keychain <file>] --out <dir>" >&2
    echo "  leaves the image in <dir>; the signed form also the update file (.zip) and a .sha256 beside each" >&2
    exit 64
}
refuse() {
    echo "release.sh: $*" >&2
    exit 64
}
fail() {
    echo "release.sh: $*" >&2
    exit 1
}
# inside_checkout <directory>: both sides resolved, with a trailing slash, so
# a sibling such as .../garim2 is not inside .../garim and a link into the
# checkout is.
inside_checkout() {
    local d
    d=$(cd "$1" && pwd -P) || return 1
    [[ "$d/" == "$repository/"* ]]
}
# absolute <file>: the file's path with its directory resolved.
absolute() { echo "$(cd "$(dirname "$1")" && pwd -P)/$(basename "$1")"; }
# regular_file <option> <file>: a regular, non-empty file, else refused.
regular_file() { [[ -f $2 && -s $2 ]] || refuse "$1: not a regular non-empty file: $2"; }

# ---- step 1: refusals, before anything is built ------------------------------

step="1 (refusals)"
# Named once, by the shell that runs the steps: a failure inside $(...) ends
# that subshell quietly and fails the assignment in this one.
trap '[[ $BASH_SUBSHELL -gt 0 ]] || echo "release.sh: step $step failed" >&2; exit 1' ERR

parse_arguments() {
    unsigned=0 for_signing=0 sign_only=0 given_archive="" bundle_sha256="" page="" app_profile="" extension_profile="" notary_profile="" out="" keychain=""
    while [[ $# -gt 0 ]]; do
        case $1 in
        --unsigned)
            unsigned=1
            shift
            continue
            ;;
        --for-signing)
            for_signing=1
            shift
            continue
            ;;
        --third-party-licences | --app-profile | --extension-profile | --notary-profile | --keychain | --out | \
            --sign-bundle | --bundle-sha256)
            [[ $# -ge 2 && -n $2 ]] || usage
            ;;
        *) usage ;;
        esac
        case $1 in
        --third-party-licences) page=$2 ;;
        --app-profile) app_profile=$2 ;;
        --extension-profile) extension_profile=$2 ;;
        --notary-profile) notary_profile=$2 ;;
        --keychain) keychain=$2 ;;
        --out) out=$2 ;;
        --sign-bundle) sign_only=1 given_archive=$2 ;;
        --bundle-sha256) bundle_sha256=$2 ;;
        esac
        shift 2
    done
    [[ -n $out ]] || usage
}

# The signed form takes the tag's own licence page (step 1, below); the
# unsigned form is given the page CI rendered in the same job.
check_arguments() {
    ! inside_checkout "${TMPDIR:-/tmp}" || refuse "TMPDIR lies inside the checkout: ${TMPDIR:-/tmp}"
    ((!for_signing || unsigned)) || refuse "--for-signing is for --unsigned"
    if ((sign_only)); then
        ((!unsigned)) || refuse "--sign-bundle takes no --unsigned: it signs"
        [[ -z $page ]] || refuse "--sign-bundle takes no licence page: the bundle carries the page it was built with"
        [[ -n $bundle_sha256 ]] || refuse "--sign-bundle needs --bundle-sha256, the archive's SHA-256 its build printed"
        # Spelled out: a range such as a-f can match other letters in some
        # locales.
        [[ ${#bundle_sha256} -eq 64 && $bundle_sha256 != *[!0123456789abcdef]* ]] ||
            refuse "--bundle-sha256 is not 64 lower-case hex digits"
        regular_file --sign-bundle "$given_archive"
        given_archive=$(absolute "$given_archive")
        [[ ! -L $given_archive ]] || refuse "--sign-bundle: a link is not taken: $given_archive"
        ! inside_checkout "$(dirname "$given_archive")" || refuse "--sign-bundle lies inside the checkout: $given_archive"
    else
        [[ -z $bundle_sha256 ]] || refuse "--bundle-sha256 is for --sign-bundle"
    fi
    if ((unsigned)); then
        [[ -z $app_profile$extension_profile$notary_profile ]] || refuse "--unsigned takes no profile"
        [[ -z $keychain ]] || refuse "--keychain is for the signed form"
        [[ -n $page ]] || usage
        regular_file --third-party-licences "$page"
        page=$(readlink -f "$page")
        ! inside_checkout "$(dirname "$page")" || refuse "--third-party-licences lies inside the checkout: $page"
    else
        [[ -z $page ]] || refuse "--third-party-licences is for --unsigned; a release takes the tag's page itself"
        [[ -n $app_profile && -n $extension_profile && -n $notary_profile ]] || usage
        [[ $notary_profile =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || refuse "not a usable notary profile name: '$notary_profile'"
        regular_file --app-profile "$app_profile"
        regular_file --extension-profile "$extension_profile"
        app_profile=$(absolute "$app_profile")
        extension_profile=$(absolute "$extension_profile")
        if [[ -n $keychain ]]; then
            regular_file --keychain "$keychain"
            # Resolved through a link as well, so that a link from outside
            # to a file inside the checkout is refused below.
            keychain=$(readlink -f "$keychain")
            ! inside_checkout "$(dirname "$keychain")" || refuse "--keychain lies inside the checkout: $keychain"
        fi
    fi
    [[ -d $out ]] || refuse "--out: no such directory: $out"
    ! inside_checkout "$out" || refuse "--out lies inside the checkout: $out"
    out=$(cd "$out" && pwd -P)
}

# A release is built from the tracked files and nothing else of the tree.
# git's file-system monitor and untracked cache are not trusted for this.
GIT_FRESH=(-c core.fsmonitor=false -c core.untrackedCache=false)
check_checkout() {
    local changes listing
    changes=$(git "${GIT_FRESH[@]}" status --porcelain --untracked-files=all) || fail "git status failed"
    [[ -z $changes ]] || fail "the checkout has changes or untracked files"
    listing=$(git ls-files -v) || fail "git ls-files failed"
    ! grep -qE '^([a-z]|S) ' <<<"$listing" || fail "the checkout has paths marked skip-worktree or assume-unchanged"
}

# The signed forms and --for-signing: an ignored path outside the two build
# directories of .gitignore is refused, by name (an ignored .cargo/config would be read by
# cargo before the tracked .cargo/config.toml).
check_ignored() {
    local listing line hidden=""
    # -z: paths unquoted (a path with a space is not "quoted"); a newline in
    # a path splits it, and the first piece is refused, which is enough: a
    # path outside the build directories begins outside them.
    listing=$(git "${GIT_FRESH[@]}" status --porcelain -z --untracked-files=all --ignored | tr '\0' '\n') ||
        fail "git status failed"
    while IFS= read -r line; do
        [[ $line == '!! '* ]] || continue
        case ${line#!! } in
        target/* | platform/macos/build/*) ;;
        *) hidden+=" ${line#!! }" ;;
        esac
    done <<<"$listing"
    [[ -z $hidden ]] || fail "the checkout has ignored paths outside the build directories:$hidden"
}

# A build for signing takes nothing from the environment that changes what
# cargo or rustc build: every CARGO_* and RUSTC* variable, RUSTFLAGS,
# RUSTDOCFLAGS, RUSTUP_TOOLCHAIN and MACOSX_DEPLOYMENT_TARGET, except
# CARGO_HOME and RUSTUP_HOME (where the tools live), CARGO_TERM_* (how cargo
# prints) and CARGO_NET_RETRY (how often a download is tried, which this
# Mac's shell exports; Cargo.lock's checksums fix what is downloaded).
# Variables are named, never their values; configuration files are named
# with $HOME as ~.
check_rust_environment() {
    local variable inherited="" dir candidates found="" tilde toolchain
    for variable in $(compgen -e); do
        case $variable in
        CARGO_HOME | CARGO_TERM_* | CARGO_NET_RETRY) ;;
        CARGO_* | __CARGO_* | RUSTC* | RUSTFLAGS | RUSTDOCFLAGS | RUSTUP_TOOLCHAIN | MACOSX_DEPLOYMENT_TARGET)
            inherited+=" $variable"
            ;;
        esac
    done
    [[ -z $inherited ]] || fail "unset these variables before a release:$inherited"
    candidates=("${CARGO_HOME:-$HOME/.cargo}")
    dir=$repository
    while [[ $dir != / ]]; do
        dir=$(dirname "$dir")
        candidates+=("${dir%/}/.cargo")
    done
    for dir in "${candidates[@]}"; do
        [[ ! -f $dir/config.toml ]] || found+=" $dir/config.toml"
        [[ ! -f $dir/config ]] || found+=" $dir/config"
    done
    # bash 3.2 keeps quotes in a replacement written in place, so via a variable.
    tilde='~'
    found=${found//"$HOME"/$tilde}
    echo "release.sh: Cargo configuration outside the checkout that cargo reads:${found:- none}"
    # A directory override beats rust-toolchain.toml; the line says which won.
    if command -v rustup >/dev/null; then
        toolchain=$(rustup show active-toolchain 2>&1) || toolchain="(rustup failed)"
        toolchain=${toolchain%%$'\n'*}
        echo "release.sh: Rust toolchain: ${toolchain//"$HOME"/$tilde}"
    fi
}

parse_arguments "$@"
check_arguments
cd "$repository"
check_checkout
# The forms whose bundle is signed: an unsigned bundle built for signing is
# held to what the one-run signed form holds its build to.
if ((!unsigned || for_signing)); then
    check_ignored
fi
version=$("$scripts/workspace-version.sh" "$repository/Cargo.toml") || fail "no usable workspace version in Cargo.toml"
# The camera extension's own version (ADR-0019, amendment of 2026-12-16),
# and the digest of what is built into it, which must be the one its
# VERSION file records: a changed input with the version left alone would
# ship a changed extension that an installed copy of the same version keeps
# out.
extension_file=$repository/platform/macos/CameraExtension/VERSION
extension_version=$("$scripts/extension-version.sh" "$extension_file") ||
    fail "no usable extension version in platform/macos/CameraExtension/VERSION"
recorded_inputs=$("$scripts/extension-version.sh" --inputs "$extension_file") ||
    fail "no usable extension version in platform/macos/CameraExtension/VERSION"
recorded_expiry=$("$scripts/extension-version.sh" --profile-expires "$extension_file") ||
    fail "no usable extension version in platform/macos/CameraExtension/VERSION"
extension_inputs=$("$scripts/extension-inputs.sh" "$repository") ||
    fail "the camera extension's inputs could not be read"
[[ $extension_inputs == "$recorded_inputs" ]] ||
    fail "the camera extension's inputs changed without its version: see platform/macos/CameraExtension/VERSION"
head=$(git rev-parse HEAD)
tagged=$(git rev-parse -q --verify "refs/tags/v$version^{commit}" || true)
at_tag=0
[[ $tagged != "$head" ]] || at_tag=1

# The names an unsigned image cannot be mistaken for the release by.
if ((!unsigned)); then
    image_name=Garim-$version-macos-arm64.dmg volume="Garim $version"
elif ((at_tag)); then
    image_name=Garim-$version-macos-arm64-unsigned.dmg volume="Garim $version unsigned"
else
    image_name=Garim-$version-macos-arm64-unsigned-${head:0:12}.dmg volume="Garim $version unsigned"
fi
[[ ! -e $out/$image_name && ! -L $out/$image_name ]] || refuse "$out/$image_name exists; it is not overwritten"
# The signed image's checksum file (step 12).
sum=$image_name.sha256
((unsigned)) || [[ ! -e $out/$sum && ! -L $out/$sum ]] || refuse "$out/$sum exists; it is not overwritten"
# The signed form's update file (ADR-0029) and its checksum file (steps 7, 12).
zip_name=Garim-$version-macos-arm64.zip
zip_sum=$zip_name.sha256
((unsigned)) || [[ ! -e $out/$zip_name && ! -L $out/$zip_name ]] || refuse "$out/$zip_name exists; it is not overwritten"
((unsigned)) || [[ ! -e $out/$zip_sum && ! -L $out/$zip_sum ]] || refuse "$out/$zip_sum exists; it is not overwritten"
# The unsigned bundle's archive (step 5b), which --for-signing leaves in --out
# for a signing run elsewhere; named like the unsigned image.
if ((at_tag)); then
    bundle_archive_name=Garim-$version-macos-arm64-unsigned-bundle.zip
else
    bundle_archive_name=Garim-$version-macos-arm64-unsigned-bundle-${head:0:12}.zip
fi
((!for_signing)) || [[ ! -e $out/$bundle_archive_name && ! -L $out/$bundle_archive_name ]] ||
    refuse "$out/$bundle_archive_name exists; it is not overwritten"

if ((!unsigned)); then
    [[ $version != 0.0.0 ]] || fail "version 0.0.0 is not released"
    ((at_tag)) || fail "HEAD is not the commit of the tag v$version"
fi

# The forms that build: the recorded end of the extension's profile at least
# five years after today. After the refusals of --out and the tag, which
# come first, and before anything is built. Five years after a 29 February
# is a 29 February that may not exist: as a number it lies between 28
# February and 1 March, so 1 March is the first day accepted. A year above
# 9994 (the sum has five digits) or below 1000 (the sum loses its leading
# zeros, and every recorded date then passes) is not handled.
if ((!sign_only)); then
    # Spelled out: a range such as 0-9 can match other digits in some locales.
    if ! today=$(date -u +%Y-%m-%d) || [[ ! $today =~ ^[0123456789]{4}-[0123456789]{2}-[0123456789]{2}$ ]]; then
        fail "today's date could not be read"
    fi
    threshold=$((10#${today:0:4} + 5))${today:4}
    if day_before "$recorded_expiry" "$threshold"; then
        fail "the installed camera extension's profile ends on $recorded_expiry: raise the extension's version with a new profile"
    fi
fi

# The repository's URL has one home, check-bundle.sh's constant.
url=$(sed -n 's/^REPOSITORY_URL=//p' "$scripts/check-bundle.sh")
[[ $url =~ ^https://github\.com/[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ ]] ||
    fail "check-bundle.sh does not hold exactly one REPOSITORY_URL line"
not_a_release="release.sh: not at tag v$version: this image is not a release"
if ((at_tag)); then
    source_line="$url v$version"
    release_check=(--release)
else
    source_line="$url $head"
    release_check=()
fi
# The signed bundle must name its developer team; check-bundle.sh demands it
# from step 5c on, once the entry is written (signed forms only).
team_check=()
# --keychain, passed on to the commands that use a key (steps 6, 7, 9, 10).
keychain_option=()
[[ -z $keychain ]] || keychain_option=(--keychain "$keychain")
if ((!unsigned)); then
    echo "release.sh: signed release of v$version (HEAD is at its tag)"
elif ((at_tag)); then
    echo "release.sh: unsigned image of v$version (HEAD is at its tag): the release checks without signing"
else
    echo "release.sh: unsigned image of commit $head (HEAD is not at the tag v$version): not a release"
    echo "$not_a_release" >&2
fi
# The hash ties the archive to what the caller was handed, not to a build:
# stderr says so first and last.
built_elsewhere="release.sh: signing a bundle built elsewhere: its origin is the caller's word"
if ((sign_only)); then
    echo "$built_elsewhere" >&2
fi
# The forms that build what is signed; form C finds the identity at 5c,
# after its archive is checked.
if ((for_signing || (!unsigned && !sign_only))); then
    check_rust_environment
fi
if ((!unsigned && !sign_only)); then
    find_identity
fi

work=$(mktemp -d "${TMPDIR:-/tmp}/garim-release.XXXXXX")
mounted=0
# end_descendants <pid>: TERM to every process under <pid>, deepest first.
# A non-interactive bash keeps no job for a foreground command, so `jobs -p`
# would not list it; the process table does.
end_descendants() {
    local pid
    for pid in $(pgrep -P "$1"); do
        end_descendants "$pid"
        kill -TERM "$pid" 2>/dev/null || true
    done
}
# take_back_outputs: a run that did not finish leaves nothing of its own in
# --out. Each name step 12 listed is removed when it still is the file this
# run built (a regular file with the listed SHA-256); anything else under
# that name (another's file, or this run's cut short or altered) is left and
# named. No size or hash is printed. (The loop's variable is not `name`,
# which redact reads.)
take_back_outputs() {
    local i=0 entry digest path
    for entry in ${moved[@]+"${moved[@]}"}; do
        path=$out/$entry
        digest=""
        if [[ ! -e $path && ! -L $path ]]; then
            :
        elif [[ -L $path || ! -f $path ]]; then
            echo "release.sh: $entry in --out is not the file this run built; it is left as it is and is not to be uploaded; delete it before running again" >&2
        elif ! digest=$(shasum -a 256 <"$path" | cut -c1-64) || [[ -z $digest ]]; then
            echo "release.sh: $entry in --out could not be read; it is left as it is and is not to be uploaded; delete it before running again" >&2
        elif [[ $digest != "${moved_digest[i]-}" ]]; then
            echo "release.sh: $entry in --out is not the file this run built; it is left as it is and is not to be uploaded; delete it before running again" >&2
        elif rm -- "$path"; then
            echo "release.sh: removed $entry from --out: the run did not finish" >&2
        else
            echo "release.sh: $entry could not be removed from --out; delete it, it is not to be uploaded" >&2
        fi
        i=$((i + 1))
    done
}
# Ends the commands still running (a TERM or HUP runs this at once, while
# one may still write into $work or be attaching the volume), takes back
# what an unfinished step 12 put into --out, detaches the volume this run
# may have attached, removes the work directory; keeps the
# exit status, also when a removal fails.
cleanup() {
    local status=$?
    # One failing command here must not end the rest of the clean-up.
    set +e
    local tries=0
    trap - ERR
    end_descendants $$
    while [[ -n $(pgrep -P $$) ]] && ((tries++ < 50)); do /bin/sleep 0.1; done
    [[ -z $(pgrep -P $$) ]] || echo "release.sh: a command did not end on TERM" >&2
    ((handed_over)) || take_back_outputs
    if ((mounted)) && ! hdiutil detach "$work/mnt" >/dev/null 2>&1 &&
        ! hdiutil detach -force "$work/mnt" >/dev/null 2>&1 &&
        [[ $(stat -f %d "$work/mnt" 2>/dev/null) != "$(stat -f %d "$work")" ]]; then
        echo "release.sh: the volume at $work/mnt could not be detached; $work is left in place" >&2
        exit "$status"
    fi
    rm -rf "$work" || echo "release.sh: $work could not be removed" >&2
    exit "$status"
}
# What step 12 has put into --out (names, and each one's SHA-256), and
# whether it finished: set before the trap, which reads them on every exit.
moved=() moved_digest=() handed_over=0
# bash runs it also when a TERM or HUP ends the script.
trap cleanup EXIT
if ((!unsigned)); then
    mkdir "$work/profiles"
    ln -s "$app_profile" "$work/profiles/app.provisionprofile"
    ln -s "$extension_profile" "$work/profiles/extension.provisionprofile"
fi
if ((!unsigned && !sign_only)); then
    mkdir "$work/page"
    step="1 (the tag's licence page)"
    page=$work/page/THIRD_PARTY_LICENSES.html
    "$scripts/fetch-licence-page.sh" "v$version" "$page"
fi

# check_the_bundle <Garim.app>: check-bundle.sh, with the repository's i18n
# directory (the extension's usage text is the fluent text), the
# extension's VERSION file and the repository's "not running" picture (the
# extension's copy must be that file, byte for byte), with --developer-team required when signed and
# with --release at the tag. Off the tag the plain check only notes a
# missing page or SOURCE.txt and does not compare the host's
# CFBundleVersion with the version, so this does, and the extension's with
# the extension's version.
check_the_bundle() {
    local licenses=$1/Contents/Resources/licenses plist
    "$scripts/check-bundle.sh" "$1" --manifest "$repository/models/MANIFEST.toml" \
        --workspace-manifest "$repository/Cargo.toml" --i18n "$repository/i18n" \
        --extension-version "$extension_file" --not-running "$repository/assets/not-running/not-running.png" \
        ${team_check[@]+"${team_check[@]}"} ${release_check[@]+"${release_check[@]}"}
    ((!at_tag)) || return 0
    [[ -f $licenses/THIRD_PARTY_LICENSES.html && -s $licenses/THIRD_PARTY_LICENSES.html ]] ||
        fail "the bundle carries no licence page (Contents/Resources/licenses/THIRD_PARTY_LICENSES.html)"
    [[ -f $licenses/SOURCE.txt && -s $licenses/SOURCE.txt ]] ||
        fail "the bundle does not say where its source is (Contents/Resources/licenses/SOURCE.txt)"
    plist=$1/Contents/Info.plist
    [[ $(plutil -extract CFBundleVersion raw -o - "$plist" 2>/dev/null) == "$version" ]] ||
        fail "${plist#"$1/"}'s CFBundleVersion is not $version"
    plist=$1/Contents/Library/SystemExtensions/me.netwalk.garim.camera-extension.systemextension/Contents/Info.plist
    [[ $(plutil -extract CFBundleVersion raw -o - "$plist" 2>/dev/null) == "$extension_version" ]] ||
        fail "${plist#"$1/"}'s CFBundleVersion is not $extension_version"
}

# unpack_app <zip> <directory> <what, e.g. "the update file">: unpacks the zip
# into the new directory as an installed Garim unpacks an update, after its
# listing shows only entries under Garim.app, no `..` part, and only plain
# files and directories made on a Unix host (a link entry, and an entry
# through it, could make ditto write outside the directory; a bundle holds no
# link, check-bundle.sh refuses them; an entry marked as made on another host
# shows no Unix mode, so what is allowed is named, not what is refused); then
# the directory must hold Garim.app alone, no AppleDouble (._) or __MACOSX
# entry and no quarantine attribute (ditto -x restores one the zip carries).
unpack_app() {
    local listing zip_entry found names=0 i plain='^[-d][-rwxsStT]{9} +[0123456789.]+ unx '
    local -a long=()
    listing=$(zipinfo -1 "$1")
    while IFS= read -r zip_entry; do
        [[ $zip_entry == Garim.app/* && $zip_entry != */../* && $zip_entry != */.. ]] ||
            fail "$3 holds an entry outside Garim.app"
        names=$((names + 1))
    done <<<"$listing"
    # zipinfo's long form: two header lines, one line per entry starting
    # with its mode as ls -l writes it, and a totals line. The three are
    # dropped by position (a name cannot move them), and there must be one
    # entry line per name of the short listing.
    listing=$(zipinfo -s "$1")
    while IFS= read -r zip_entry; do long+=("$zip_entry"); done <<<"$listing"
    [[ $((${#long[@]} - 3)) -eq $names ]] || fail "$3 holds an entry that is not a plain file or directory"
    for ((i = 2; i < ${#long[@]} - 1; i++)); do
        [[ ${long[i]} =~ $plain ]] || fail "$3 holds an entry that is not a plain file or directory"
    done
    mkdir "$2"
    /usr/bin/ditto -x -k "$1" "$2"
    # Its own assignment, so that a failing find fails the step.
    found=$(find "$2" -type l)
    [[ -z $found ]] || fail "$3 holds an entry that is not a plain file or directory"
    [[ $(ls -A "$2") == Garim.app ]] || fail "the unpacked ${3#the } holds something other than Garim.app alone"
    # Its own assignment, so that a failing find fails the step.
    found=$(find "$2/Garim.app" -name '._*' -o -name __MACOSX)
    [[ -z $found ]] || fail "the unpacked ${3#the } holds AppleDouble (._) or __MACOSX entries"
    carries_no_quarantine "$2" || fail "the unpacked ${3#the } carries a quarantine attribute"
}

# make_update_file: the update file of ADR-0029, $work/$zip_name, a zip of
# the signed, notarised and stapled Garim.app in ADR-0029's form
# (ditto -c -k --keepParent), made from an app that carries no quarantine
# attribute (ditto keeps it in the zip and restores it on unpacking); then
# unpacked as an installed Garim unpacks it and the app in it checked as
# that Garim would check it.
make_update_file() {
    local unpacked=$work/unpacked
    carries_no_quarantine "$app" || fail "the app carries a quarantine attribute; the update file is not made from it"
    zip=$work/$zip_name
    /usr/bin/ditto -c -k --keepParent "$app" "$zip"
    unpack_app "$zip" "$unpacked" "the update file"
    update_app_satisfies "$unpacked/Garim.app" "the update file's app" ||
        fail "the update file's app is not one an installed Garim would accept"
    xcrun stapler validate "$unpacked/Garim.app"
}

# hand_over <built file> <size> <digest> <checksum file's digest> <what:
# image | update file>: step 12 for one output, and in the signed form its
# checksum file (already written as $work/<file name>.sha256). Each name is
# listed, digest first, before it is moved, so that the clean-up can take
# back what an unfinished run put into --out. The commands that can meet
# another's file fail with their own message: the ERR trap would name only
# the step.
hand_over() {
    local file_name sum_name mismatch
    file_name=$(basename "$1")
    sum_name=$file_name.sha256
    step="12 (move the $5 to --out)"
    [[ ! -e $out/$file_name && ! -L $out/$file_name ]] ||
        fail "$file_name appeared in --out during the run; it was not overwritten"
    moved_digest+=("$3") moved+=("$file_name")
    mv -n "$1" "$out/"
    # mv -n leaves an output that appeared after the line above as it is.
    [[ ! -e $1 && -f $out/$file_name && ! -L $out/$file_name && $(stat -f %z "$out/$file_name") == "$2" ]] ||
        fail "$file_name appeared in --out during the run; it was not overwritten"
    ((!unsigned)) || return 0
    step="12 (write the $5's checksum)"
    moved_digest+=("$4") moved+=("$sum_name")
    mv -n "$work/$sum_name" "$out/" ||
        fail "$file_name's checksum could not be put beside it in --out: $sum_name could not be moved"
    # mv -n leaves a checksum file that appeared after the first check as it is.
    [[ ! -e $work/$sum_name && -f $out/$sum_name && ! -L $out/$sum_name && $(<"$out/$sum_name") == "$3  $file_name" ]] ||
        fail "$file_name's checksum could not be put beside it in --out: $sum_name appeared in --out during the run and was not overwritten"
    # The file in --out against the digest of the file that was built: a
    # file swapped in between the checks and the move fails here.
    mismatch="$file_name in --out does not match the $5 that was built; it is not to be uploaded"
    (cd "$out" && shasum -a 256 --strict -c -- "$sum_name" >/dev/null) || {
        rm -- "$out/$sum_name" || fail "$mismatch, and $sum_name could not be removed"
        fail "$mismatch"
    }
}

# ---- steps 2-5: build, assemble and check the unsigned bundle ----------------

# Form C (--sign-bundle) builds nothing: it signs the archive it was given.
if ((!sign_only)); then
    step="2 (build the host)"
    cargo build --release --locked --target aarch64-apple-darwin -p garim-app --target-dir "$work/target"
    step="3 (configure)"
    # The ONNX Runtime version and hash live only in fetch_onnxruntime.py.
    lib=$(python3 "$repository/scripts/fetch_onnxruntime.py" --rid osx-arm64)
    runtime_dir=$(dirname "$lib")
    # The deployment target is build.sh's.
    cmake -G Xcode -S "$repository/platform/macos" -B "$work/build" -DCMAKE_OSX_ARCHITECTURES=arm64 \
        -DCMAKE_OSX_DEPLOYMENT_TARGET=12.3 -DCMAKE_OSX_SYSROOT=macosx -DGARIM_RELEASE=ON \
        -DGARIM_HOST_EXECUTABLE="$work/target/aarch64-apple-darwin/release/garim-app" \
        -DGARIM_ONNXRUNTIME_DIR="$runtime_dir" -DGARIM_THIRD_PARTY_LICENCES="$page" \
        -DGARIM_SOURCE="$source_line"
    step="4 (assemble)"
    xcodebuild -project "$work/build/GarimCamera.xcodeproj" -target GarimHostBundle -configuration Release \
        CODE_SIGNING_ALLOWED=NO SWIFT_TREAT_WARNINGS_AS_ERRORS=YES GCC_TREAT_WARNINGS_AS_ERRORS=YES build
    app=$work/build/HostBundle/Garim.app
    step="5 (check the bundle)"
    check_the_bundle "$app"
    if ((for_signing || !unsigned)); then
        # The bundle as the signing run takes it: no resource forks, extended
        # attributes or quarantine in the archive, so what it unpacks is what
        # was checked here.
        step="5b (pack the bundle)"
        bundle_archive=$work/$bundle_archive_name
        /usr/bin/ditto -c -k --keepParent --norsrc --noextattr --noqtn "$app" "$bundle_archive"
    fi
    if ((!unsigned)); then
        # The one-run form signs what it packed, through the seam a signing run
        # elsewhere takes: the archive's digest, taken here, is checked in 5c.
        bundle_sha256=$(shasum -a 256 <"$bundle_archive" | cut -c1-64)
    fi
fi

# ---- step 5c: take the bundle that is signed ---------------------------------

if ((!unsigned)); then
    if ((sign_only)); then
        # The copy is what is hashed and unpacked: the given file may change
        # after its hash is taken. -X leaves its extended attributes behind;
        # macOS keeps a quarantine attribute on the copy all the same, and
        # the unpacked tree is then refused.
        step="5c (copy the bundle archive)"
        bundle_archive=$work/$bundle_archive_name
        cp -X "$given_archive" "$bundle_archive"
    fi
    step="5c (check the bundle archive)"
    archive_sha256=$(shasum -a 256 <"$bundle_archive" | cut -c1-64)
    [[ $archive_sha256 == "$bundle_sha256" ]] || fail "the bundle archive is not the one the build made"
    if ((sign_only)); then
        # Only now: a wrong archive touches no keychain.
        step="5c (find the identity)"
        find_identity
    fi
    step="5c (unpack the bundle)"
    unpack_app "$bundle_archive" "$work/signing" "the bundle archive"
    extension_dir=$work/signing/Garim.app/Contents/Library/SystemExtensions/me.netwalk.garim.camera-extension.systemextension
    [[ ! -e $work/signing/Garim.app/Contents/_CodeSignature && ! -L $work/signing/Garim.app/Contents/_CodeSignature &&
        ! -e $extension_dir/Contents/_CodeSignature && ! -L $extension_dir/Contents/_CodeSignature ]] ||
        fail "the bundle is already signed"
    app=$work/signing/Garim.app
    # An installed Garim builds the requirement an update must satisfy from
    # this entry (ADR-0029); written before the bundle is checked and signed.
    step="5c (name the developer team)"
    write_developer_team "$app/Contents/Info.plist" || fail "the developer team could not be written into the host's Info.plist"
    team_check=(--developer-team required)
    step="5c (check the bundle)"
    check_the_bundle "$app"
fi

# ---- steps 6-10: sign the app, make the update file, sign the image ----------
#
# The app is notarised and stapled before it goes into the update file and
# the image, and the image is signed after that: nothing is signed after it
# is stapled.

image=$work/$image_name
if ((!unsigned)); then
    step="6 (sign the app)"
    "$scripts/sign.sh" --host ${keychain_option[@]+"${keychain_option[@]}"} \
        --extension-profile-not-before "$recorded_expiry" "$app" \
        "$work/profiles/app.provisionprofile" "$work/profiles/extension.provisionprofile"
    step="7 (notarise the app)"
    "$scripts/notarize.sh" "$app" "$notary_profile" ${keychain_option[@]+"${keychain_option[@]}"}
    step="7 (make the update file)"
    make_update_file
fi
step="8 (make the image)"
"$scripts/make-dmg.sh" "$app" "$image" "$volume"
if ((!unsigned)); then
    step="9 (sign the image)"
    codesign --sign "$identity" ${keychain_option[@]+"${keychain_option[@]}"} --timestamp \
        -i me.netwalk.garim.dmg "$image" 2>&1 | redact
    codesign --verify --strict --verbose=2 "$image" 2>&1 | redact
    step="10 (notarise the image)"
    "$scripts/notarize.sh" "$image" "$notary_profile" ${keychain_option[@]+"${keychain_option[@]}"}
fi

# ---- step 11: the image as a user receives it ----------------------------------

step="11 (check the mounted image)"
mkdir "$work/mnt"
# Set before the attach: a signal during it still detaches (cleanup's
# detach of a volume not mounted fails quietly).
mounted=1
hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$work/mnt" "$image"
entries=$(find "$work/mnt" -mindepth 1 -maxdepth 1 ! -name '.*' -exec basename {} \; | sort | tr '\n' ' ')
[[ $entries == "Applications Garim.app " ]] || fail "the volume holds '$entries', not Applications and Garim.app"
[[ $(readlink "$work/mnt/Applications") == /Applications ]] || fail "the volume's Applications is not a link to /Applications"
check_the_bundle "$work/mnt/Garim.app"
if ((!unsigned)); then
    codesign --verify --deep --strict --verbose=2 "$work/mnt/Garim.app" 2>&1 | redact
    xcrun stapler validate "$work/mnt/Garim.app"
    update_app_satisfies "$work/mnt/Garim.app" "the image's app" ||
        fail "the image's app is not one an installed Garim would accept"
fi
hdiutil detach "$work/mnt"
mounted=0

# ---- step 12: hand over ------------------------------------------------------

step="12 (move the image to --out)"
size=$(stat -f %z "$image")
sha256=$(shasum -a 256 <"$image" | cut -c1-64)
# The signed form leaves each output's checksum beside it, in the text-mode
# line of `shasum -a 256` (the name without a directory), so that
# `shasum -a 256 -c` in the download's directory checks it. They are
# written in the work directory, and nothing is moved while a checksum
# file's name is in --out. Every digest is taken before the first move.
sum_digest="" zip_sum_digest=""
if ((!unsigned)); then
    step="12 (write the image's checksum)"
    printf '%s  %s\n' "$sha256" "$image_name" >"$work/$sum" || fail "$sum could not be written"
    [[ ! -e $out/$sum && ! -L $out/$sum ]] || fail "$sum appeared in --out during the run; it was not overwritten"
    sum_digest=$(shasum -a 256 <"$work/$sum" | cut -c1-64)
    step="12 (write the update file's checksum)"
    zip_size=$(stat -f %z "$zip")
    zip_sha256=$(shasum -a 256 <"$zip" | cut -c1-64)
    printf '%s  %s\n' "$zip_sha256" "$zip_name" >"$work/$zip_sum" || fail "$zip_sum could not be written"
    [[ ! -e $out/$zip_sum && ! -L $out/$zip_sum ]] || fail "$zip_sum appeared in --out during the run; it was not overwritten"
    zip_sum_digest=$(shasum -a 256 <"$work/$zip_sum" | cut -c1-64)
fi
if ((for_signing)); then
    archive_size=$(stat -f %z "$bundle_archive")
    archive_sha256=$(shasum -a 256 <"$bundle_archive" | cut -c1-64)
fi
hand_over "$image" "$size" "$sha256" "$sum_digest" image
if ((for_signing)); then
    hand_over "$bundle_archive" "$archive_size" "$archive_sha256" "" "bundle archive"
fi
if ((!unsigned)); then
    hand_over "$zip" "$zip_size" "$zip_sha256" "$zip_sum_digest" "update file"
fi
# The outputs are complete and verified: a failure of the printing below
# leaves them in --out.
handed_over=1
echo "$image_name"
echo "size $size bytes"
echo "sha256 $sha256"
if ((for_signing)); then
    echo "$bundle_archive_name"
    echo "size $archive_size bytes"
    echo "sha256 $archive_sha256"
fi
if ((!unsigned)); then
    echo "$zip_name"
    echo "size $zip_size bytes"
    echo "sha256 $zip_sha256"
    echo "$sum"
    echo "$zip_sum"
    echo "signed, notarised and stapled"
elif ((at_tag)); then
    echo "UNSIGNED: not for distribution"
else
    echo "UNSIGNED: not for distribution; not a release: its bundle names commit $head, not a tag"
    echo "$not_a_release" >&2
fi
if ((sign_only)); then
    echo "$built_elsewhere" >&2
fi
