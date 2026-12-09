#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests for fetch-licence-page.sh. The script runs from a copy in a fixture
# repository (one commit, tagged v0.1.0), so "inside the checkout" means
# that repository. A stand-in `gh` first on PATH answers from fixture JSON
# and applies --jq with the real jq, so the script's own filters are what
# select the run and the job; it records its arguments. Nothing reaches
# GitHub.
#
# usage: scripts/tests/fetch-licence-page-test.sh     (macOS with git and jq)
# Prints "ok" or "FAIL" per case; exits 1 if any case failed.

set -euo pipefail

command -v jq >/dev/null || { echo "FAIL this test needs jq"; exit 1; }
scripts=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/fetch-licence-page-test.XXXXXX")
cleanup() {
    local final=$?
    rm -r "$tmp" || true
    exit "$final"
}
trap cleanup EXIT

failures=0
# report <case> <ok 0|1> [detail]
report() {
    if (($2)); then
        echo "ok   $1"
    else
        echo "FAIL $1${3:+ ($3)}"
        failures=$((failures + 1))
    fi
}

repo=$tmp/repo
mkdir -p "$repo/platform/macos/scripts" "$tmp/stubs" "$tmp/out" "$tmp/repo2" "$tmp/fixture"
cp "$scripts/fetch-licence-page.sh" "$scripts/check-bundle.sh" "$repo/platform/macos/scripts/" 2>/dev/null || true
repository_name=$(sed -n 's#^REPOSITORY_URL=https://github.com/##p' "$scripts/check-bundle.sh")
git -C "$repo" init -q
git -C "$repo" add -A
git -C "$repo" -c user.name=fixture -c user.email=fixture@example.invalid -c commit.gpgsign=false \
    commit -q --allow-empty -m fixture
git -C "$repo" -c tag.gpgsign=false tag v0.1.0
sha=$(git -C "$repo" rev-parse HEAD)
other=$(printf 'b%.0s' {1..40})
fetch=$repo/platform/macos/scripts/fetch-licence-page.sh

cat >"$tmp/stubs/gh" <<'EOF'
#!/bin/bash
# fetch-licence-page-test.sh's stand-in for gh: answers from $GH_FIXTURE.
{ printf gh; printf ' %s' "$@"; echo; } >>"$GH_LOG"
jq_filter=""
args=("$@")
for ((i = 0; i < ${#args[@]}; i++)); do [[ ${args[i]} != --jq ]] || jq_filter=${args[i + 1]}; done
case "$1 $2" in
"run list") jq -r "$jq_filter" "$GH_FIXTURE/runs.json" ;;
"run view") jq -r "$jq_filter" "$GH_FIXTURE/jobs-$3.json" ;;
"run download")
    [[ -z ${GH_DOWNLOAD_FAILS:-} ]] || { echo "gh: fixture download failure" >&2; exit 1; }
    while [[ $# -gt 0 ]]; do [[ $1 != --dir ]] || dir=$2; shift; done
    cp -R "$GH_FIXTURE/artifact/." "$dir/"
    ;;
*) exit 1 ;;
esac
EOF
chmod +x "$tmp/stubs/gh"

# run <name> <event> <sha> <branch>: one JSON object of `gh run list`.
run() { printf '{"databaseId":%s,"event":"%s","headSha":"%s","headBranch":"%s"}' "$1" "$2" "$3" "$4"; }
# runs <object>...: the list.
runs() { (IFS=,; printf '[%s]\n' "$*") >"$tmp/fixture/runs.json"; }
# jobs <id> <conclusion of the macOS job | none>: that run's jobs.
jobs() {
    local mac=""
    [[ $2 == none ]] || mac=',{"name":"macOS disk image (unsigned)","conclusion":"'$2'"}'
    printf '{"jobs":[{"name":"build (x86_64-unknown-linux-gnu)","conclusion":"failure"}%s]}\n' "$mac" \
        >"$tmp/fixture/jobs-$1.json"
}
# artifact <file>...: the artifact's files, each one line of text.
artifact() {
    local file
    rm -rf "$tmp/fixture/artifact"
    mkdir "$tmp/fixture/artifact"
    for file in "$@"; do printf '<html>%s</html>\n' "$file" >"$tmp/fixture/artifact/$file"; done
}
good() {
    runs "$(run 11 workflow_dispatch "$sha" main)" "$(run 12 push "$sha" v0.1.0)"
    jobs 12 success
    artifact THIRD_PARTY_LICENSES.html
}

# fetch <out> [tag]: the script with the stand-in; $status, $out_text, $log.
fetch() {
    local log=$tmp/gh.log
    : >"$log"
    status=0
    out_text=$(cd "$repo" && PATH="$tmp/stubs:$PATH" GH_LOG=$log GH_FIXTURE=$tmp/fixture TMPDIR=$tmp/dltmp \
        GH_DOWNLOAD_FAILS=${GH_DOWNLOAD_FAILS:-} \
        "$fetch" "${2:-v0.1.0}" "$1" 2>&1) || status=$?
    gh_log=$(cat "$log")
}
mkdir "$tmp/dltmp"
n=0
next_out() { n=$((n + 1)); target=$tmp/out/page-$n.html; }

next_out
good
fetch "$target"
ok=0
[[ $status == 0 && $(cat "$target") == '<html>THIRD_PARTY_LICENSES.html</html>' &&
    $out_text == *"run 12, v0.1.0 ($sha), sha256 "* && -z $(ls -A "$tmp/dltmp") ]] && ok=1
report the_push_run_of_the_tag_is_taken_beside_a_dispatch_run $ok "status $status: $out_text"

ok=0
list_line=$(grep '^gh run list ' <<<"$gh_log" || true)
[[ $list_line == *" --workflow release.yml "* && $list_line == *" --commit $sha "* &&
    $list_line == *" --event push "* ]] && ok=1
report the_list_call_filters_by_commit_and_push_event $ok "$list_line"

# The repository is the one check-bundle.sh's REPOSITORY_URL names, on every
# call, never the one gh would infer from the clone's remotes.
ok=0
calls=0 named=0
while IFS= read -r line; do
    calls=$((calls + 1))
    [[ $line != *" --repo $repository_name "* ]] || named=$((named + 1))
done <<<"$gh_log"
[[ -n $repository_name && $calls == 3 && $named == 3 ]] && ok=1
report the_gh_calls_name_the_repository $ok "$gh_log"

# refused <case> <expected status> [tag]: the script fails with that status
# and writes nothing.
refused() {
    next_out
    fetch "$target" "${3:-}"
    local ok=0
    [[ $status == "$2" && ! -e $target ]] && ok=1
    report "$1" $ok "status $status: $out_text"
}

good
runs "$(run 12 push "$sha" main)"
refused a_push_run_of_the_same_commit_for_another_ref_is_refused 1
runs "$(run 12 push "$other" v0.1.0)"
refused a_run_for_another_commit_is_refused 1
runs "$(run 11 workflow_dispatch "$sha" v0.1.0)"
refused no_push_run_is_refused 1
runs "$(run 12 push "$sha" v0.1.0)" "$(run 13 push "$sha" v0.1.0)"
jobs 13 success
refused two_push_runs_are_refused 1

good
jobs 12 failure
refused a_failed_macos_job_is_refused_although_the_run_succeeded 1
jobs 12 none
refused a_missing_macos_job_is_refused 1
jobs 12 ""
refused a_running_macos_job_is_refused 1
# A matrix would add a suffix to the job's name; the name is matched whole.
printf '{"jobs":[{"name":"macOS disk image (unsigned) (aarch64)","conclusion":"success"}]}\n' \
    >"$tmp/fixture/jobs-12.json"
refused a_job_name_with_a_matrix_suffix_is_refused 1

# The run's own conclusion is not read: the jobs fixture has a failed
# Linux build job beside the macOS one in every case.
good
next_out
fetch "$target"
ok=0
[[ $status == 0 && -s $target ]] && ok=1
report a_successful_macos_job_is_accepted_although_the_run_failed $ok "status $status: $out_text"

ok=1
for files in "" "THIRD_PARTY_LICENSES.html other.txt" "page.html"; do
    good
    # shellcheck disable=SC2086 # the list is split on purpose
    artifact $files
    next_out
    fetch "$target"
    [[ $status == 1 && ! -e $target ]] || ok=0
done
good
: >"$tmp/fixture/artifact/THIRD_PARTY_LICENSES.html"
next_out
fetch "$target"
[[ $status == 1 && ! -e $target ]] || ok=0
report an_artifact_without_the_page_or_with_more_files_is_refused $ok "status $status: $out_text"

good
next_out
GH_DOWNLOAD_FAILS=1 fetch "$target"
ok=0
[[ $status == 1 && ! -e $target && -z $(ls -A "$tmp/dltmp") ]] && ok=1
report a_failed_download_writes_nothing $ok "status $status: $out_text"

good
ok=1
printf 'old\n' >"$tmp/out/existing.html"
fetch "$tmp/out/existing.html"
[[ $status == 64 && $(cat "$tmp/out/existing.html") == old && -z $gh_log ]] || ok=0
ln -s "$tmp/out/nowhere.html" "$tmp/out/dangling.html"
fetch "$tmp/out/dangling.html"
[[ $status == 64 && ! -e $tmp/out/nowhere.html && -z $gh_log ]] || ok=0
report an_existing_output_is_refused $ok "status $status: $out_text"

ok=1
fetch "$repo/page.html"
[[ $status == 64 && ! -e $repo/page.html && -z $gh_log ]] || ok=0
mkdir "$repo/platform/macos/out"
fetch "$repo/platform/macos/out/page.html"
[[ $status == 64 && ! -e $repo/platform/macos/out/page.html && -z $gh_log ]] || ok=0
ln -s "$repo/platform" "$tmp/link-into-repo"
fetch "$tmp/link-into-repo/page.html"
[[ $status == 64 && ! -e $repo/platform/page.html && -z $gh_log ]] || ok=0
report an_output_inside_the_checkout_is_refused $ok "status $status: $out_text"

fetch "$tmp/repo2/page.html"
ok=0
[[ $status == 0 && -s $tmp/repo2/page.html ]] && ok=1
report an_output_in_a_sibling_directory_is_accepted $ok "status $status: $out_text"

ok=1
fetch "$tmp/missing/page.html"
[[ $status == 64 && -z $gh_log ]] || ok=0
report an_output_in_a_missing_directory_is_refused $ok "status $status: $out_text"

ok=1
for tag in 0.1.0 v0.1 v01.0.0 v0.1.0-rc1 "v0.1.0 " vx.y.z; do
    next_out
    fetch "$target" "$tag"
    [[ $status == 64 && ! -e $target && -z $gh_log ]] || ok=0
done
report a_tag_that_is_not_v_x_y_z_is_refused $ok "status $status: $out_text"

next_out
fetch "$target" v9.9.9
ok=0
[[ $status == 1 && ! -e $target && -z $gh_log ]] && ok=1
report a_tag_unknown_locally_is_refused $ok "status $status: $out_text"

if ((failures)); then
    echo "$failures case(s) failed"
    exit 1
fi
echo "all cases passed"
