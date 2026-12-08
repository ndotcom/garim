#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Fetches THIRD_PARTY_LICENSES.html for a release from the release
# workflow's run of the tag's push, the page cargo-about rendered there, so
# that the release bundle carries the page CI made for that commit. The run
# is chosen by its commit SHA, as apple-platform-rs (Justfile L49-66 at
# 0ebbd2ef3b96d5adccc30b1cad4deea38cd735c4) and PyOxidizer (Justfile
# L162-178 at 1ceca8664c71f39e849ce4873e00d821504b32bd) choose the run they
# sign from. Neither checks the run's event; apple-platform-rs filters
# `--status completed` (L56), so it requires a completed run, not a
# successful one, and PyOxidizer filters no status. This script also
# requires a push of the tag itself and that the workflow's macOS job
# succeeded (the run as a whole may have failed on another system).
#
# usage: scripts/fetch-licence-page.sh <tag v<x.y.z>> <out file>
#
# The job and the artifact are .github/workflows/release.yml's, by the names
# in JOB and ARTIFACT below: a rename there breaks this script, and is meant
# to. Every gh call names the repository of check-bundle.sh's
# REPOSITORY_URL (its one home), not one gh would infer from the remotes.
#
# Run in a clone of the repository at the tag, with `gh` signed in. The
# output lies outside the checkout and does not exist yet. Exit status: 64 a
# refused argument (nothing is asked of GitHub); 1 no such tag, no single
# push run for it, its macOS job not successful, or an artifact that is not
# the one page. Prints the run's id, the tag, its commit and the page's
# SHA-256.

set -euo pipefail

# The job's display name and the artifact's name in
# .github/workflows/release.yml, which keeps them fixed for this script.
JOB='macOS disk image (unsigned)'
ARTIFACT=third-party-licenses
PAGE=THIRD_PARTY_LICENSES.html

refuse() {
    echo "fetch-licence-page: $*" >&2
    exit 64
}
fail() {
    echo "fetch-licence-page: $*" >&2
    exit 1
}

[[ $# -eq 2 ]] || refuse "usage: $0 <tag v<x.y.z>> <out file>"
tag=$1
out=$2
[[ $tag =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] || refuse "not a tag v<x.y.z>: '$tag'"
[[ ! -e $out && ! -L $out ]] || refuse "$out exists; it is not overwritten"
out_dir=$(cd "$(dirname "$out")" 2>/dev/null && pwd -P) || refuse "no such directory: $(dirname "$out")"
repository=$(cd "$(dirname "$0")/../../.." && pwd -P)
# Both sides resolved, with a trailing slash: a sibling such as …/garim2 is
# not inside …/garim, and a link into the checkout is.
[[ "$out_dir/" != "$repository/"* ]] || refuse "$out lies inside the checkout"
out=$out_dir/$(basename "$out")
url=$(sed -n 's/^REPOSITORY_URL=//p' "$(dirname "$0")/check-bundle.sh")
[[ $url =~ ^https://github\.com/([A-Za-z0-9._-]+/[A-Za-z0-9._-]+)$ ]] ||
    fail "check-bundle.sh does not hold exactly one REPOSITORY_URL line"
github_repository=${BASH_REMATCH[1]}

cd "$repository"
sha=$(git rev-parse -q --verify "refs/tags/$tag^{commit}") || fail "no tag $tag in this clone"
runs=$(gh run list --repo "$github_repository" --workflow release.yml --commit "$sha" --event push --limit 100 \
    --json databaseId,headSha,headBranch,event \
    --jq ".[] | select(.event == \"push\" and .headSha == \"$sha\" and .headBranch == \"$tag\") | .databaseId")
count=$(grep -c . <<<"$runs" || true)
((count != 0)) || fail "no push run of release.yml for $tag ($sha)"
((count == 1)) || fail "$count push runs for $tag"
id=$runs
[[ $id =~ ^[0-9]+$ ]] || fail "not a run id: $id"

conclusion=$(gh run view "$id" --repo "$github_repository" --json jobs --jq ".jobs[] | select(.name == \"$JOB\") | .conclusion")
[[ $conclusion == success ]] || fail "run $id: the job '$JOB' did not succeed (${conclusion:-no such job, or not finished})"

dl=$(mktemp -d "${TMPDIR:-/tmp}/garim-page.XXXXXX")
trap 'rm -rf "$dl"' EXIT
gh run download "$id" --repo "$github_repository" --name "$ARTIFACT" --dir "$dl"
[[ $(ls -A "$dl") == "$PAGE" && -f $dl/$PAGE && ! -L $dl/$PAGE && -s $dl/$PAGE ]] ||
    fail "run $id: the artifact $ARTIFACT is not the one non-empty file $PAGE"
cp "$dl/$PAGE" "$out"
echo "fetch-licence-page: run $id, $tag ($sha), sha256 $(shasum -a 256 <"$out" | cut -c1-64)"
