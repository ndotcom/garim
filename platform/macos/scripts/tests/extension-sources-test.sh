#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# The camera extension's own sources (the files CMakeLists.txt lists for
# the CameraExtension target) name nothing the spike left behind (the
# counters property, feeder identities, the delay statistics, the block
# code, the fed or the test picture, a process identifier), and the source
# stream fills its placeholder with the neutral picture and posts the host's
# start request only inside its `case .start:` block (check_start_post).
#
# Only the target's own list (`add_executable(CameraExtension`) is read,
# not the TestPicture library the extension links: the library still holds
# the spike's pictures and block code for the tool's feeder, and that the
# extension links none of them is proved on the built binary by
# extension-symbols-test.sh.
#
# Runs its self-test cases on fixtures it writes into a temporary
# directory, then the real check on platform/macos. Reads every file line
# by line with one trailing CR stripped, so a CRLF checkout passes too.
# Needs bash 3.2 or later and grep; runs on macOS and Linux.
#
# usage: scripts/tests/extension-sources-test.sh
# Prints "ok" or "FAIL" per case; exits 1 if any case failed.

set -euo pipefail

macos=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/extension-sources-test.XXXXXX")
# A case that makes a file unreadable restores it; chmod again in case it
# stopped half-way. Either step may fail without failing the run (its error
# still shows): a clean-up error is not a test result.
cleanup() {
    local final=$?
    chmod -R u+rwX "$tmp" || true
    rm -r "$tmp" || true
    exit "$final"
}
trap cleanup EXIT

failures=0
forbidden=(gsta Counters addFeeder signingID BlockCode FedPicture DelayStats frameNumber
    TestPicture.draw drawTestPicture)
start_line='add_executable(CameraExtension'

# lines_of <file>: the file's lines, each with one trailing CR stripped; a
# last line without a newline is kept.
lines_of() {
    local line
    while IFS= read -r line || [[ -n $line ]]; do
        printf '%s\n' "${line%$'\r'}"
    done <"$1"
}

# grep_lines <file> <grep arguments...>: grep over lines_of; a run with no
# match is not an error, a grep error (status 2) is.
grep_lines() {
    local status=0
    lines_of "$1" | grep "${@:2}" || status=$?
    ((status <= 1)) || return "$status"
}

# listed_sources <root>: prints the CameraExtension target's source list,
# one path per line; prints what is wrong and returns 1 when the list
# cannot be trusted.
listed_sources() {
    local root=$1 starts line token found=0 closed=0 failed=0 count=0
    local tokens=()
    starts=$(grep_lines "$root/CMakeLists.txt" -cxF "$start_line") || return 2
    if [[ $starts -ne 1 ]]; then
        echo "CMakeLists.txt: '$start_line' appears $starts times, wanted once" >&2
        return 1
    fi
    # Read from the file itself: a writer feeding this loop through a pipe
    # would be left writing after the break below.
    while IFS= read -r line || [[ -n $line ]]; do
        line=${line%$'\r'}
        if ((!found)); then
            [[ $line == "$start_line" ]] && found=1
            continue
        fi
        tokens=()
        read -r -a tokens <<<"$line" || true
        if [[ $line == *')'* ]]; then
            closed=1
            if ((${#tokens[@]})); then
                tokens[${#tokens[@]} - 1]=${tokens[${#tokens[@]} - 1]%)}
            fi
        fi
        for token in ${tokens[@]+"${tokens[@]}"}; do
            [[ -n $token ]] || continue
            if [[ ! $token =~ ^CameraExtension/[A-Za-z0-9_]+\.swift$ ]]; then
                echo "CMakeLists.txt: '$token' is not a CameraExtension/*.swift path" >&2
                failed=1
            elif [[ ! -f $root/$token ]]; then
                echo "CMakeLists.txt: $token is listed but does not exist" >&2
                failed=1
            elif [[ ! -r $root/$token ]]; then
                echo "CMakeLists.txt: $token is listed but cannot be read" >&2
                failed=1
            else
                echo "$token"
                count=$((count + 1))
            fi
        done
        ((!closed)) || break
    done <"$root/CMakeLists.txt"
    if ((!closed)); then
        echo "CMakeLists.txt: the CameraExtension source list is not closed" >&2
        return 1
    fi
    if ((!failed && !count)); then
        echo "CMakeLists.txt: the CameraExtension source list is empty" >&2
        return 1
    fi
    return "$failed"
}

# print_hits <file> <grep -n output>: one "file:line: text" per hit.
print_hits() {
    local hit
    while IFS= read -r hit; do
        [[ -n $hit ]] && echo "$1:${hit%%:*}: ${hit#*:}"
    done <<<"$2"
}

# check_target <root>: the whole check on <root>/CMakeLists.txt and the
# files it lists. Prints every finding; status 0 only when there is none.
check_target() {
    local root=$1 sources file line hits word failed=0 fills calls stream=0
    local patterns=()
    sources=$(listed_sources "$root") || return 1
    for word in "${forbidden[@]}"; do patterns+=(-e "$word"); done
    while IFS= read -r file; do
        hits=$(grep_lines "$root/$file" -nF "${patterns[@]}") || return 2
        [[ -z $hits ]] || failed=1
        print_hits "$file" "$hits"
        # Every line, not only logger calls: a logger call can span lines.
        hits=$(grep_lines "$root/$file" -nw pid) || return 2
        [[ -z $hits ]] || failed=1
        print_hits "$file" "$hits"
    done <<<"$sources"
    file=CameraExtension/StreamSource.swift
    while IFS= read -r line; do [[ $line != "$file" ]] || stream=1; done <<<"$sources"
    if ((!stream)); then
        echo "$file is not in the CameraExtension source list"
        return 1
    fi
    # Counted in lines: a call that swift-format wraps over two lines
    # still counts once, and one split so that its text is cut fails here
    # loudly.
    fills=$(grep_lines "$root/$file" -cF 'NeutralPicture.fill(') || return 2
    calls=$(grep_lines "$root/$file" -cF 'fillNeutral(into: ') || return 2
    if [[ $fills -ne 1 ]]; then
        echo "$file: 'NeutralPicture.fill(' on $fills lines, wanted 1 (the helper)"
        failed=1
    fi
    if [[ $calls -ne 2 ]]; then
        echo "$file: 'fillNeutral(into: ' on $calls lines, wanted 2 (the spare and the pool)"
        failed=1
    fi
    check_start_post "$root" "$file" "$sources" || failed=1
    return "$failed"
}

# check_start_post <root> <stream file> <sources>: the start request
# (ADR-0012 item 2) is posted on exactly one line of the stream source, with
# StartSignal.name, inside its `case .start:` block, and in no other listed
# file: `followReaderList` runs on every tick, and only that branch is taken
# once, where the reader count leaves zero. The block is the lines after the
# one line that is `case .start:` alone, up to the first non-blank line
# indented no deeper than it (the next `case`, `default:` or the switch's
# `}`). The post must be a statement of its own in that block's body: at the
# indentation of the body's first line, and beginning the line (`if `,
# `_ = ` or nothing before it), so not inside a closure or a loop.
# Indentation is the count of leading spaces (the repository's Swift is
# indented with spaces); a stream file indented with a tab is refused.
# Lines are compared with their surrounding blanks removed, and the post's
# line must be one of the two whole forms below, so it holds no second call.
# Limit: the check reads line text, not Swift, and assumes indentation
# follows structure.
check_start_post() {
    local post_statement='^(_ = )?notify_post[(]StartSignal[.]name[)]$'
    local post_condition='^if notify_post[(]StartSignal[.]name[)] != 0 [{]$'
    local root=$1 file=$2 sources=$3 line text lead n=0 starts=0 start=0 next=0
    local case_indent=0 body_indent=-1 posts=0 post=0 post_text='' post_indent=0
    local other hits failed=0
    while IFS= read -r line; do
        n=$((n + 1))
        lead=${line%%[![:space:]]*}
        text=${line#"$lead"}
        text=${text%"${text##*[![:space:]]}"}
        if [[ $lead == *$'\t'* ]]; then
            echo "$file:$n: indented with a tab; this check measures indentation in spaces"
            failed=1
        fi
        if [[ $text == 'case .start:' ]]; then
            starts=$((starts + 1))
            start=$n
            case_indent=${#lead}
        elif ((start && !next)) && [[ -n $text ]]; then
            if ((${#lead} <= case_indent)); then
                next=$n
            elif ((body_indent < 0)); then
                body_indent=${#lead}
            fi
        fi
        if [[ $text == *notify_post* ]]; then
            posts=$((posts + 1))
            post=$n
            post_text=$text
            post_indent=${#lead}
        fi
    done < <(lines_of "$root/$file")
    ((!start || next)) || next=$((n + 1))
    if [[ $starts -ne 1 ]]; then
        echo "$file: 'case .start:' on $starts lines, wanted 1"
        failed=1
    fi
    if [[ $posts -ne 1 ]]; then
        echo "$file: 'notify_post' on $posts lines, wanted 1 (the start request)"
        failed=1
    elif [[ $post_text != *'notify_post(StartSignal.name)'* ]]; then
        echo "$file:$post: the post's argument is not StartSignal.name"
        failed=1
    elif ((starts == 1 && !(start < post && post < next))); then
        echo "$file:$post: the post is not inside the 'case .start:' block"
        failed=1
    elif ((post_indent != body_indent)) ||
        ! [[ $post_text =~ $post_statement || $post_text =~ $post_condition ]]; then
        echo "$file:$post: the post is not a statement of its own at the 'case .start:' body's level"
        failed=1
    fi
    while IFS= read -r other; do
        [[ $other != "$file" ]] || continue
        hits=$(grep_lines "$root/$other" -nF notify_post) || return 2
        [[ -z $hits ]] || failed=1
        print_hits "$other" "$hits"
    done <<<"$sources"
    return "$failed"
}

# verdict <name> <wanted status> [pattern...]: as check-bundle-test.sh's;
# a pattern starting with "!" must not appear in the output.
verdict() {
    local name=$1 want=$2 ok=1 p line
    shift 2
    [[ $status -eq $want ]] || ok=0
    for p in "$@"; do
        if [[ $p == '!'* ]]; then
            if grep -qF -- "${p#!}" <<<"$out"; then ok=0; fi
        elif ! grep -qF -- "$p" <<<"$out"; then
            ok=0
        fi
    done
    if ((ok)); then
        echo "ok   $name"
    else
        echo "FAIL $name (status $status, wanted $want)"
        [[ -z $out ]] || while IFS= read -r line; do printf '     | %s\n' "$line"; done <<<"$out"
        failures=$((failures + 1))
    fi
}

run_check() {
    status=0
    out=$(check_target "$1" 2>&1) || status=$?
}

# ---- fixtures -------------------------------------------------------------

# fresh <name>: a clean target in $tmp/<name>, its path in $target.
fresh() {
    target=$tmp/$1
    mkdir -p "$target/CameraExtension"
    cat >"$target/CMakeLists.txt" <<'EOF'
add_library(TestPicture STATIC
  CameraExtension/Library.swift)

add_executable(CameraExtension
  CameraExtension/main.swift
  CameraExtension/StreamSource.swift)
target_link_libraries(CameraExtension PRIVATE TestPicture)
EOF
    cat >"$target/CameraExtension/main.swift" <<'EOF'
// A rapid start of the provider.
let provider = 1
EOF
    cat >"$target/CameraExtension/StreamSource.swift" <<'EOF'
func followReaderList() {
    switch change {
    case .start:
        startTimer()
        if notify_post(StartSignal.name) != 0 {
            logger.error("the start request could not be posted")
        }
    case .stop:
        timer = nil
    case nil: break
    }
}
func makeSpare() {
    guard fillNeutral(into: buffer) else { return }
}
func pooled() {
    guard let buffer, Self.fillNeutral(into: buffer) else { return }
}
private static func fillNeutral(into buffer: CVPixelBuffer) -> Bool {
    return NeutralPicture.fill(
        into: base)
}
EOF
    echo 'let counters = Counters()' >"$target/CameraExtension/Library.swift"
}

# splice <file> <first> <last> [text]: lines <first> to <last> of the file
# replaced by <text> (none: deleted); <last> = <first> - 1 inserts <text>
# before line <first>. In the fixture's StreamSource.swift line 3 is
# `case .start:`, lines 5 to 7 the post and line 8 `case .stop:`.
splice() {
    local file=$1 first=$2 last=$3 text=${4:-} n=0 line
    while IFS= read -r line; do
        n=$((n + 1))
        if ((n == first)) && [[ -n $text ]]; then printf '%s\n' "$text"; fi
        ((n >= first && n <= last)) || printf '%s\n' "$line"
    done <"$file" >"$file.new"
    mv "$file.new" "$file"
}
one_line_post='    _ = notify_post(StartSignal.name)'

# to_crlf <file>: rewrites the file with CRLF line ends.
to_crlf() {
    local line
    lines_of "$1" >"$1.lf"
    while IFS= read -r line; do printf '%s\r\n' "$line"; done <"$1.lf" >"$1"
    rm "$1.lf"
}

# ---- cases ----------------------------------------------------------------

fresh a_clean_target_passes
run_check "$target"
verdict a_clean_target_passes 0

for word in "${forbidden[@]}"; do
    fresh "each_forbidden_word_fails_$word"
    echo "// mentions $word here" >>"$target/CameraExtension/main.swift"
    run_check "$target"
    verdict "each_forbidden_word_fails ($word)" 1 "CameraExtension/main.swift:3: // mentions $word here"
done

fresh pid_in_a_two_line_logger_call_fails
cat >>"$target/CameraExtension/main.swift" <<'EOF'
logger.notice(
    "sink session of pid \(owner) began")
EOF
run_check "$target"
verdict pid_in_a_two_line_logger_call_fails 1 'CameraExtension/main.swift:4:     "sink session of pid'

fresh a_word_containing_pid_passes
echo 'let rapid = stupid + pidgin + pid_count' >>"$target/CameraExtension/main.swift"
run_check "$target"
verdict a_word_containing_pid_passes 0

fresh a_forbidden_word_in_an_unlisted_file_is_ignored
echo 'let pid = BlockCode.decode(gsta)' >>"$target/CameraExtension/Library.swift"
run_check "$target"
verdict a_forbidden_word_in_an_unlisted_file_is_ignored 0

fresh crlf_list_and_sources_are_read
to_crlf "$target/CMakeLists.txt"
to_crlf "$target/CameraExtension/main.swift"
to_crlf "$target/CameraExtension/StreamSource.swift"
run_check "$target"
verdict crlf_list_and_sources_are_read 0

fresh crlf_hit_is_found_and_printed_without_the_cr
echo 'let x = pid' >>"$target/CameraExtension/main.swift"
to_crlf "$target/CMakeLists.txt"
to_crlf "$target/CameraExtension/main.swift"
run_check "$target"
verdict crlf_hit_is_found_and_printed_without_the_cr 1 'CameraExtension/main.swift:3: let x = pid' \
    "!$(printf '\r')"

# About 200 comment lines of about 1 KB after the list, more than a pipe's
# buffer, read with SIGPIPE ignored as a CI runner may: a reader that stops
# at the list's end must leave no writer printing "write error" lines.
fresh a_reader_that_stops_early_leaves_no_broken_pipe
filler=$(printf '%01000d' 0)
for ((i = 0; i < 200; i++)); do printf '# filler %s %s\n' "$i" "$filler"; done >>"$target/CMakeLists.txt"
status=0
out=$( (trap '' PIPE; check_target "$target") 2>&1 ) || status=$?
verdict a_reader_that_stops_early_leaves_no_broken_pipe 0 '!write error'

fresh a_missing_list_fails
printf 'add_library(TestPicture STATIC\n  CameraExtension/Library.swift)\n' >"$target/CMakeLists.txt"
run_check "$target"
verdict a_missing_list_fails 1 "'add_executable(CameraExtension' appears 0 times"

fresh a_duplicated_list_fails
printf 'add_executable(CameraExtension\n  CameraExtension/main.swift)\n' >>"$target/CMakeLists.txt"
run_check "$target"
verdict a_duplicated_list_fails 1 "'add_executable(CameraExtension' appears 2 times"

fresh an_unclosed_list_fails
printf 'add_executable(CameraExtension\n  CameraExtension/main.swift\n  CameraExtension/StreamSource.swift\n' \
    >"$target/CMakeLists.txt"
run_check "$target"
verdict an_unclosed_list_fails 1 'source list is not closed'

fresh an_empty_list_fails
printf 'add_executable(CameraExtension\n  )\n' >"$target/CMakeLists.txt"
run_check "$target"
verdict an_empty_list_fails 1 'source list is empty'

fresh a_malformed_entry_fails
# shellcheck disable=SC2016 # ${EXTRA} is the fixture's CMake variable, written literally
printf 'add_executable(CameraExtension\n  CameraExtension/main.swift\n  ${EXTRA}\n  CameraExtension/StreamSource.swift)\n' \
    >"$target/CMakeLists.txt"
run_check "$target"
verdict a_malformed_entry_fails 1 "'\${EXTRA}' is not a CameraExtension/*.swift path"

fresh a_listed_file_that_does_not_exist_fails
rm "$target/CameraExtension/main.swift"
run_check "$target"
verdict a_listed_file_that_does_not_exist_fails 1 'CameraExtension/main.swift is listed but does not exist'

if [[ $(id -u) -eq 0 ]]; then
    echo "ok   an_unreadable_listed_file_fails (skipped as root)"
else
    fresh an_unreadable_listed_file_fails
    chmod 000 "$target/CameraExtension/main.swift"
    run_check "$target"
    chmod 644 "$target/CameraExtension/main.swift"
    verdict an_unreadable_listed_file_fails 1 'CameraExtension/main.swift is listed but cannot be read'
fi

fresh a_target_without_the_neutral_fill_fails
lines_of "$target/CameraExtension/StreamSource.swift" | grep -vF 'NeutralPicture.fill(' \
    >"$target/stream.swift"
mv "$target/stream.swift" "$target/CameraExtension/StreamSource.swift"
run_check "$target"
verdict 'a_target_without_the_neutral_fill_fails (no NeutralPicture.fill)' 1 \
    "'NeutralPicture.fill(' on 0 lines, wanted 1"

fresh a_target_without_the_neutral_fill_fails_one_call
lines_of "$target/CameraExtension/StreamSource.swift" | grep -vF 'guard fillNeutral(into: ' \
    >"$target/stream.swift"
mv "$target/stream.swift" "$target/CameraExtension/StreamSource.swift"
run_check "$target"
verdict 'a_target_without_the_neutral_fill_fails (one fillNeutral call)' 1 \
    "'fillNeutral(into: ' on 1 lines, wanted 2"

fresh a_target_that_still_draws_the_test_picture_fails
echo '    _ = TestPicture.draw(into: base)' >>"$target/CameraExtension/StreamSource.swift"
run_check "$target"
verdict a_target_that_still_draws_the_test_picture_fails 1 \
    'CameraExtension/StreamSource.swift:23:     _ = TestPicture.draw(into: base)'

fresh a_target_without_the_stream_source_fails
printf 'add_executable(CameraExtension\n  CameraExtension/main.swift)\n' >"$target/CMakeLists.txt"
run_check "$target"
verdict a_target_without_the_stream_source_fails 1 \
    'CameraExtension/StreamSource.swift is not in the CameraExtension source list'

# The start request (ADR-0012 item 2) is posted only where the reader count
# leaves zero: `followReaderList` runs on every tick, so a post outside the
# `case .start:` block would be sent thirty times a second.
stream_swift=CameraExtension/StreamSource.swift

fresh a_post_before_the_switch_fails
splice "$target/$stream_swift" 5 7
splice "$target/$stream_swift" 2 1 "$one_line_post"
run_check "$target"
verdict a_post_before_the_switch_fails 1 "$stream_swift:2: the post is not inside the 'case .start:' block"

fresh a_post_after_the_switch_fails
splice "$target/$stream_swift" 5 7
splice "$target/$stream_swift" 9 8 "$one_line_post"
run_check "$target"
verdict a_post_after_the_switch_fails 1 "$stream_swift:9: the post is not inside the 'case .start:' block"

fresh a_post_in_the_stop_case_fails
splice "$target/$stream_swift" 5 7
splice "$target/$stream_swift" 7 6 "$one_line_post"
run_check "$target"
verdict a_post_in_the_stop_case_fails 1 "$stream_swift:7: the post is not inside the 'case .start:' block"

fresh a_second_post_fails
splice "$target/$stream_swift" 8 7 "$one_line_post"
run_check "$target"
verdict a_second_post_fails 1 "$stream_swift: 'notify_post' on 2 lines, wanted 1"

fresh a_missing_post_fails
splice "$target/$stream_swift" 5 7
run_check "$target"
verdict a_missing_post_fails 1 "$stream_swift: 'notify_post' on 0 lines, wanted 1"

fresh a_post_beside_a_one_line_start_case_fails
splice "$target/$stream_swift" 3 7 '    case .start: startTimer(); _ = notify_post(StartSignal.name)'
run_check "$target"
verdict a_post_beside_a_one_line_start_case_fails 1 "$stream_swift: 'case .start:' on 0 lines, wanted 1"

fresh a_post_of_another_name_fails
splice "$target/$stream_swift" 5 5 '        if notify_post("other") != 0 {'
run_check "$target"
verdict a_post_of_another_name_fails 1 "$stream_swift:5: the post's argument is not StartSignal.name"

fresh a_post_in_another_extension_file_fails
echo '_ = notify_post(StartSignal.name)' >>"$target/CameraExtension/main.swift"
run_check "$target"
verdict a_post_in_another_extension_file_fails 1 \
    "CameraExtension/main.swift:3: _ = notify_post(StartSignal.name)"

# `case .start:` as the switch's last arm, the post after the switch's `}`,
# and a later `case` line elsewhere in the file: the block ends at the `}`.
fresh a_post_after_a_last_start_case_fails
splice "$target/$stream_swift" 8 10
splice "$target/$stream_swift" 5 7
splice "$target/$stream_swift" 6 5 "$one_line_post"
printf 'func other() {\n    switch x {\n    case .a: break\n    }\n}\n' >>"$target/$stream_swift"
run_check "$target"
verdict a_post_after_a_last_start_case_fails 1 "$stream_swift:6: the post is not inside the 'case .start:' block"

fresh a_post_in_a_closure_in_the_start_case_fails
splice "$target/$stream_swift" 5 7 '        timer.setEventHandler { notify_post(StartSignal.name) }'
run_check "$target"
verdict a_post_in_a_closure_in_the_start_case_fails 1 \
    "$stream_swift:5: the post is not a statement of its own at the 'case .start:' body's level"

fresh a_post_in_a_loop_in_the_start_case_fails
splice "$target/$stream_swift" 5 7 \
    $'        for _ in 0..<2 {\n            _ = notify_post(StartSignal.name)\n        }'
run_check "$target"
verdict a_post_in_a_loop_in_the_start_case_fails 1 \
    "$stream_swift:6: the post is not a statement of its own at the 'case .start:' body's level"

fresh a_second_post_on_the_post_line_fails
splice "$target/$stream_swift" 5 7 \
    '        _ = notify_post(StartSignal.name); for _ in 0..<1000 { _ = notify_post(StartSignal.name) }'
run_check "$target"
verdict a_second_post_on_the_post_line_fails 1 \
    "$stream_swift:5: the post is not a statement of its own at the 'case .start:' body's level"

fresh a_second_post_in_the_post_condition_fails
splice "$target/$stream_swift" 5 5 \
    '        if notify_post(StartSignal.name) != 0 || notify_post(StartSignal.name) != 0 {'
run_check "$target"
verdict a_second_post_in_the_post_condition_fails 1 \
    "$stream_swift:5: the post is not a statement of its own at the 'case .start:' body's level"

fresh a_tab_indented_stream_source_fails
splice "$target/$stream_swift" 4 4 $'\t\tstartTimer()'
run_check "$target"
verdict a_tab_indented_stream_source_fails 1 "$stream_swift:4: indented with a tab"

fresh a_crlf_post_inside_the_start_case_passes
to_crlf "$target/$stream_swift"
run_check "$target"
verdict a_crlf_post_inside_the_start_case_passes 0

# ---- the real check -------------------------------------------------------

run_check "$macos"
verdict the_extension_sources_hold_no_spike_leftover 0

if ((failures)); then
    echo "$failures case(s) failed"
    exit 1
fi
echo "all cases passed"
