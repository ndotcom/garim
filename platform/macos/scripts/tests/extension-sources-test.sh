#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# The camera extension's own sources (the files CMakeLists.txt lists for
# the CameraExtension target) name nothing the spike left behind (the
# counters property, feeder identities, the delay statistics, the block
# code, the fed or the test picture, a process identifier), and the source
# stream fills its placeholder with the neutral picture, loads the "not
# running" picture once, decides each tick's placeholder in one call, and
# posts the host's start request and notes a reader's start only inside its
# `case .start:` block (check_start_post). Each tick takes its `now` and its
# sleep offset from one reading of the two clocks, the uptime clock first
# (check_tick_reading). The sink takes its sleep offset and the time it
# stores a frame under from one reading of the same clocks per completed
# request (check_sink_reading). No extension file but NotRunningPicture.swift
# decodes an image (check_image_decoding).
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
    local root=$1 sources file line hits word failed=0 fills calls stream=0 sink=0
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
    count_lines "$root/$file" 'NotRunningPicture.load(' 'the picture, loaded once at start' ||
        failed=1
    count_lines "$root/$file" 'signs.tick(' "the tick's one decision" || failed=1
    check_start_post "$root" "$file" "$sources" || failed=1
    check_tick_reading "$root" "$file" || failed=1
    file=CameraExtension/SinkStreamSource.swift
    while IFS= read -r line; do [[ $line != "$file" ]] || sink=1; done <<<"$sources"
    if ((sink)); then
        check_sink_reading "$root" "$file" || failed=1
    else
        echo "$file: the camera extension target does not list SinkStreamSource.swift"
        failed=1
    fi
    check_image_decoding "$root" || failed=1
    return "$failed"
}

# count_lines <file> <text> <what>: <text> on exactly one line of <file>.
count_lines() {
    local count
    count=$(grep_lines "$1" -cF "$2") || return 2
    if [[ $count -ne 1 ]]; then
        echo "${1#"$root/"}: '$2' on $count lines, wanted 1 ($3)"
        return 1
    fi
}

# body_of <file> <first line>: "<number>:<text>" for each line of the body
# that begins at the one line whose text (blanks around it removed) is
# <first line>, up to the first non-blank line indented no deeper than it
# (its closing brace); nothing when there is no such line. Indentation is
# counted in spaces, as check_start_post counts it.
body_of() {
    local line lead text n=0 inside=0 indent=0
    # Read from the file itself, as listed_sources does: a writer feeding
    # this loop through a pipe would be left writing after the break below.
    while IFS= read -r line || [[ -n $line ]]; do
        line=${line%$'\r'}
        n=$((n + 1))
        lead=${line%%[![:space:]]*}
        text=${line#"$lead"}
        text=${text%"${text##*[![:space:]]}"}
        if ((!inside)); then
            [[ $text != "$2" ]] || { inside=1; indent=${#lead}; }
            continue
        fi
        [[ -z $text || ${#lead} -gt $indent ]] || break
        printf '%s:%s\n' "$n" "$text"
    done <"$1"
}

# check_tick_reading <root> <stream file>: the tick takes `now` and the sleep
# offset from one reading of the two clocks, and that reading takes the
# uptime clock before the monotonic one: then a sleep between the two reads
# is always seen as sleep, with a `now` after the wake. Held by lines:
#   - in `tick`'s body, exactly one line names `clockReading(`, and it is
#     `let reading = Self.clockReading()`; exactly one line defines `now`
#     (`let now` or `var now`), and it is `let now = reading.now`; exactly
#     one line names `sleepWatch`, and it is `let slept =
#     sleepWatch.slept(at: reading.sleepOffset, frameInterval:
#     Self.frameInterval)`; and no line names `staleClockNow(`,
#     `clock_gettime` or `CLOCK_` (a clock read apart from the reading);
#   - `clockReading`'s body is exactly its three lines, in this order (the
#     uptime read, the monotonic read, the return of that monotonic value):
#     CLOCK_READING_BODY below.
# Limit: the check reads line text, not Swift.
CLOCK_READING_BODY=('let uptime = clock_gettime_nsec_np(CLOCK_UPTIME_RAW)'
    'let now = staleClockNow()'
    'return (now, SleepCheck.offset(monotonic: now, uptime: uptime))')
check_tick_reading() {
    local root=$1 file=$2 body hits line i=0 failed=0
    body=$(body_of "$root/$file" 'private func tick() {')
    if [[ -z $body ]]; then
        echo "$file: no 'private func tick() {' with a body"
        return 1
    fi
    tick_line "$body" 'clockReading(' '^let reading = Self[.]clockReading[(][)]$' ||
        { echo "$file: the tick does not take its clocks from one 'let reading = Self.clockReading()' ($hits_count lines name it)"; failed=1; }
    tick_line "$body" '' '^let now = reading[.]now$' '^(let|var) now[ :=]' ||
        { echo "$file: the tick does not take its now as 'let now = reading.now' alone ($forms_count such lines, $hits_count lines define now)"; failed=1; }
    tick_line "$body" 'sleepWatch' '^let slept = sleepWatch[.]slept[(]at: reading[.]sleepOffset, frameInterval: Self[.]frameInterval[)]$' ||
        { echo "$file: the tick does not give its sleep watch the reading's offset in 'let slept = sleepWatch.slept(at: reading.sleepOffset, frameInterval: Self.frameInterval)' ($forms_count such lines, $hits_count lines name sleepWatch)"; failed=1; }
    hits=$(grep -E 'staleClockNow[(]|clock_gettime|CLOCK_' <<<"$body" || true)
    while IFS= read -r line; do
        [[ -n $line ]] || continue
        echo "$file:${line%%:*}: the tick reads the clock apart from its one reading: ${line#*:}"
        failed=1
    done <<<"$hits"
    body=$(body_of "$root/$file" 'static func clockReading() -> (now: UInt64, sleepOffset: UInt64) {')
    if [[ -z $body ]]; then
        echo "$file: no 'static func clockReading() -> (now: UInt64, sleepOffset: UInt64) {' with a body"
        return 1
    fi
    while IFS= read -r line; do
        if [[ ${line#*:} != "${CLOCK_READING_BODY[i]:-}" ]]; then
            echo "$file:${line%%:*}: clockReading's body is not its three lines: ${line#*:}"
            return 1
        fi
        i=$((i + 1))
    done <<<"$body"
    if ((i != ${#CLOCK_READING_BODY[@]})); then
        echo "$file: clockReading's body has $i lines, wanted its three"
        failed=1
    fi
    return "$failed"
}

# tick_line <body> <text> <form> [defining pattern]: exactly one line of the
# body names <text> (or, with a defining pattern, matches it), and that line
# matches <form>; sets hits_count and forms_count.
tick_line() {
    local body=$1 text=$2 form=$3 pattern=${4:-} line
    hits_count=0 forms_count=0
    while IFS= read -r line; do
        [[ -n $line ]] || continue
        line=${line#*:}
        if [[ -n $pattern ]]; then
            [[ $line =~ $pattern ]] || continue
        else
            [[ $line == *"$text"* ]] || continue
        fi
        hits_count=$((hits_count + 1))
        [[ ! $line =~ $form ]] || forms_count=$((forms_count + 1))
    done <<<"$body"
    ((hits_count == 1 && forms_count == 1))
}

# check_sink_reading <root> <sink file>: each completed request reads the two
# clocks once, after the ownership guard, and that one reading gives both the
# sleep gate's offset and the time `take` hands to `FedAge.judge`, whose kept
# value is the only time a frame is stored under. A sleep before or inside
# the reading is then always seen by the gate, and a sleep after it leaves a
# stored time from before the sleep, which the tick finds stale. The proof is
# the positive flow, pinned by exact lines and by counting names over the
# whole file, comments included (lines compared with their surrounding
# blanks removed; "the word" is a whole-word match, every count a fixed
# string, counted in lines):
#   0. SINK_READING_RUN below stands once, as consecutive lines;
#   1. over the file: `FedFrame` only on `source.store.frame = FedFrame(`;
#      `clockReading` only on the gate's declaration and the request's `let
#      reading`; the word `reading` only on that `let`, the gate's `at:` line
#      and the call of `take`; `sleepGate` only on its declaration and the
#      gate's call, followed by its `at:` line; the word `slept` only on the
#      gate's call, the call of `take`, `take`'s signature and its guard; the
#      word `take` only on its call and its signature; `.store` and `.frame =`
#      only on the store line; the words `FedAge` and `judge` only on the
#      judge's line; no line begins with `#` (a branch that is not compiled);
#   2. `take` is SINK_TAKE_SIGNATURE; its body begins with its guard; the
#      word `arrival` is on exactly `arrival: arrival,`, right after the
#      judge's line, and `arrival: showableFrom)`; the word `showableFrom` is
#      on exactly the `guard case .keep` line and that line; the store line
#      is in the body, two lines before `arrival: showableFrom)`;
#   3. `CMClockGetHostTimeClock` on exactly two lines, and no line names
#      SINK_OTHER_CLOCKS (a scheduling deadline written `.now() +` is not
#      named by this list; the words are a backstop to the flow above).
# Limit: the check reads line text, not Swift. It guards against an edit
# made in good faith that reorders the reads, adds a second read, drops the
# gate's answer or stores a frame by another route; it is not a proof
# against code written to evade it.
SINK_READING_RUN=('guard ownership.isCurrent(session) else { return }'
    'let reading = StreamSource.clockReading()'
    'let slept = sleepGate.drops('
    'at: reading.sleepOffset, frameInterval: frameInterval, delivered: sample != nil)'
    'if let sample {'
    'take(sample, slept: slept, arrival: reading.now)')
SINK_GATE_DECLARATION='private var sleepGate = AfterSleepGate(offset: StreamSource.clockReading().sleepOffset)'
SINK_TAKE_SIGNATURE='private func take(_ sample: CMSampleBuffer, slept: Bool, arrival: UInt64) {'
SINK_JUDGE='let verdict = FedAge.judge('
SINK_STORE='source.store.frame = FedFrame('
SINK_OTHER_CLOCKS=('staleClockNow(' sleepOffsetNow clock_gettime CLOCK_ mach_ DispatchTime
    systemUptime 'Date(' Date.now CFAbsoluteTime ContinuousClock SuspendingClock)
check_sink_reading() {
    local root=$1 file=$2 line lead text n=0 i k runs=0 hits failed=0 count body
    local texts=() numbered='' patterns=()
    local run=("${SINK_READING_RUN[@]}")
    while IFS= read -r line; do
        n=$((n + 1))
        lead=${line%%[![:space:]]*}
        text=${line#"$lead"}
        text=${text%"${text##*[![:space:]]}"}
        texts+=("$text")
        numbered+="$n:$text"$'\n'
        if [[ $text == '#'* ]]; then
            echo "$file:$n: a line begins with '#': $text"
            failed=1
        fi
    done < <(lines_of "$root/$file")
    for ((i = 0; i + ${#run[@]} <= n; i++)); do
        for ((k = 0; k < ${#run[@]}; k++)); do
            [[ ${texts[i + k]} == "${run[k]}" ]] || continue 2
        done
        runs=$((runs + 1))
    done
    ((runs == 1)) ||
        { echo "$file: the ownership guard, the one reading, the gate's call and take's call are not one run of six lines ($runs such runs)"; failed=1; }
    named_lines "$numbered" -wF FedFrame "$SINK_STORE" ||
        { echo "$file: the store is given a frame other than on the one line '$SINK_STORE' ($named_count lines name FedFrame)"; failed=1; }
    named_lines "$numbered" -F clockReading "$SINK_GATE_DECLARATION" "${run[1]}" ||
        { echo "$file: the clocks are read other than by the gate's start and the request's one '${run[1]}' ($named_count lines name clockReading)"; failed=1; }
    named_lines "$numbered" -wF reading "${run[1]}" "${run[3]}" "${run[5]}" ||
        { echo "$file: the reading is named other than by its 'let', the gate's offset and take's arrival ($named_count lines name reading)"; failed=1; }
    if ! named_lines "$numbered" -F sleepGate "$SINK_GATE_DECLARATION" "${run[2]}" ||
        ! named_after "$numbered" "${run[2]}" "${run[3]}"; then
        echo "$file: the gate is named other than by its declaration and '${run[2]}' followed by its offset ($named_count lines name sleepGate)"
        failed=1
    fi
    named_lines "$numbered" -wF slept "${run[2]}" "${run[5]}" "$SINK_TAKE_SIGNATURE" 'guard !slept else { return }' ||
        { echo "$file: the gate's answer is named other than by its 'let', take's call, take's signature and take's guard ($named_count lines name slept)"; failed=1; }
    named_lines "$numbered" -wF take "${run[5]}" "$SINK_TAKE_SIGNATURE" ||
        { echo "$file: take is named other than by its one call and its signature ($named_count lines name take)"; failed=1; }
    named_lines "$numbered" -F .store "$SINK_STORE" ||
        { echo "$file: the store is named other than on the one line '$SINK_STORE' ($named_count lines name .store)"; failed=1; }
    named_lines "$numbered" -F '.frame =' "$SINK_STORE" ||
        { echo "$file: a frame is stored other than on the one line '$SINK_STORE' ($named_count lines name .frame =)"; failed=1; }
    count=$(grep -cwF judge <<<"$numbered" || true)
    if ! named_lines "$numbered" -wF FedAge "$SINK_JUDGE" ||
        ! named_lines "$numbered" -wF judge "$SINK_JUDGE"; then
        echo "$file: the judge is named other than by '$SINK_JUDGE' ($(grep -cwF FedAge <<<"$numbered" || true) lines name FedAge, $count lines name judge)"
        failed=1
    fi
    count=$(grep -cF CMClockGetHostTimeClock <<<"$numbered" || true)
    if ((count != 2)); then
        echo "$file: 'CMClockGetHostTimeClock' on $count lines, wanted 2 (take's and the report's host time)"
        failed=1
    fi
    for text in "${SINK_OTHER_CLOCKS[@]}"; do patterns+=(-e "$text"); done
    hits=$(grep -F "${patterns[@]}" <<<"$numbered" || true)
    while IFS= read -r line; do
        [[ -n $line ]] || continue
        echo "$file:${line%%:*}: a clock is read apart from the request's one reading: ${line#*:}"
        failed=1
    done <<<"$hits"
    body=$(body_of "$root/$file" "$SINK_TAKE_SIGNATURE")
    if [[ -z $body ]]; then
        echo "$file: no '$SINK_TAKE_SIGNATURE' with a body"
        return 1
    fi
    line=${body%%$'\n'*}
    [[ ${line#*:} == 'guard !slept else { return }' ]] ||
        { echo "$file: take does not begin with 'guard !slept else { return }'"; failed=1; }
    count=$(grep -cwF arrival <<<"$body" || true)
    if ! named_lines "$body" -wF arrival 'arrival: arrival,' 'arrival: showableFrom)' ||
        ! named_after "$body" "$SINK_JUDGE" 'arrival: arrival,' ||
        ! named_lines "$body" -F FedAge.judge "$SINK_JUDGE"; then
        echo "$file: take's arrival is named other than by the judge's 'arrival: arrival,' and the stored 'arrival: showableFrom)' ($count lines name it)"
        failed=1
    fi
    named_lines "$body" -wF showableFrom 'guard case .keep(let showableFrom) = verdict else { return }' 'arrival: showableFrom)' ||
        { echo "$file: the judge's kept time is named other than by its 'guard case .keep' and the stored 'arrival: showableFrom)' ($named_count lines name showableFrom)"; failed=1; }
    if ! named_lines "$body" -F source.store.frame "$SINK_STORE" ||
        ! named_after "$body" "$SINK_STORE" '*' 'arrival: showableFrom)'; then
        echo "$file: take does not store its frame as '$SINK_STORE' two lines before 'arrival: showableFrom)'"
        failed=1
    fi
    return "$failed"
}

# named_lines <lines> <grep flags> <name> <line>...: of <lines> ("<number>:
# <text>", one per line), those that name <name> (grep with <flags>) are
# exactly the given texts, each once; sets named_count.
named_lines() {
    local lines=$1 flags=$2 name=$3 hits want hit seen
    shift 3
    hits=$(grep "$flags" -- "$name" <<<"$lines" || true)
    named_count=0
    while IFS= read -r hit; do [[ -z $hit ]] || named_count=$((named_count + 1)); done <<<"$hits"
    ((named_count == $#)) || return 1
    for want in "$@"; do
        seen=0
        while IFS= read -r hit; do [[ ${hit#*:} != "$want" ]] || seen=$((seen + 1)); done <<<"$hits"
        ((seen == 1)) || return 1
    done
}

# named_after <lines> <text> <next>...: the one line of <lines> ("<number>:
# <text>") that is <text> is followed by lines that are <next>... in order
# ('*' matches any line).
named_after() {
    local lines=$1 first=$2 hit n want
    shift 2
    hit=$(grep -nxF -- "${first}" <<<"$(cut -d: -f2- <<<"$lines")" || true)
    [[ -n $hit && $hit != *$'\n'* ]] || return 1
    n=${hit%%:*}
    for want in "$@"; do
        n=$((n + 1))
        [[ $want == '*' ]] && continue
        hit=$(sed -n "${n}p" <<<"$lines")
        [[ ${hit#*:} == "$want" ]] || return 1
    done
}

# check_image_decoding <root>: ImageIO's decoder (`CGImageSource`) appears
# in no file under CameraExtension/ but NotRunningPicture.swift, the one
# place that decodes a picture, once, at start.
check_image_decoding() {
    local root=$1 path name hits failed=0
    for path in "$root"/CameraExtension/*.swift; do
        [[ -f $path ]] || continue
        name=CameraExtension/${path##*/}
        [[ $name != CameraExtension/NotRunningPicture.swift ]] || continue
        hits=$(grep_lines "$path" -nF CGImageSource) || return 2
        [[ -z $hits ]] || failed=1
        print_hits "$name" "$hits"
    done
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
# The reader's start (`signs.readerStarted(`, the start-up allowance's
# sign) is held to the same: one line, in that block's body, at its level,
# in the one whole form below. A second reader does not renew the
# allowance: only the count leaving zero takes that branch.
# Limit: the check reads line text, not Swift, and assumes indentation
# follows structure.
check_start_post() {
    local post_statement='^(_ = )?notify_post[(]StartSignal[.]name[)]$'
    local post_condition='^if notify_post[(]StartSignal[.]name[)] != 0 [{]$'
    local noted_statement='^signs[.]readerStarted[(]at: Self[.]staleClockNow[(][)][)]$'
    local root=$1 file=$2 sources=$3 line text lead n=0 starts=0 start=0 next=0
    local case_indent=0 body_indent=-1 posts=0 post=0 post_text='' post_indent=0
    local notes=0 noted=0 noted_text='' noted_indent=0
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
        if [[ $text == *'signs.readerStarted('* ]]; then
            notes=$((notes + 1))
            noted=$n
            noted_text=$text
            noted_indent=${#lead}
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
    if [[ $notes -ne 1 ]]; then
        echo "$file: 'signs.readerStarted(' on $notes lines, wanted 1 (the reader's start)"
        failed=1
    elif ((starts == 1 && !(start < noted && noted < next))); then
        echo "$file:$noted: the reader's start is not noted inside the 'case .start:' block"
        failed=1
    elif ((noted_indent != body_indent)) || ! [[ $noted_text =~ $noted_statement ]]; then
        echo "$file:$noted: the reader's start is not a statement of its own at the 'case .start:' body's level"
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

# verdict <name> <wanted status> [pattern...]: as check-bundle-fixture.sh's;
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
  CameraExtension/StreamSource.swift
  CameraExtension/SinkStreamSource.swift)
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
        signs.readerStarted(at: Self.staleClockNow())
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
let notRunning = NotRunningPicture.load(from: url)
private func tick() {
    followReaderList()
    let reading = Self.clockReading()
    let now = reading.now
    let slept = sleepWatch.slept(at: reading.sleepOffset, frameInterval: Self.frameInterval)
    let placeholder = signs.tick(now: now, fed: fed, slept: slept, allowance: allowance)
}
static func clockReading() -> (now: UInt64, sleepOffset: UInt64) {
    let uptime = clock_gettime_nsec_np(CLOCK_UPTIME_RAW)
    let now = staleClockNow()
    return (now, SleepCheck.offset(monotonic: now, uptime: uptime))
}
EOF
    cat >"$target/CameraExtension/SinkStreamSource.swift" <<'EOF'
private var sleepGate = AfterSleepGate(offset: StreamSource.clockReading().sleepOffset)
private func completed(
    _ session: SinkSession<SinkClient>, sample: CMSampleBuffer?, sequenceNumber: UInt64,
    moreWaiting: Bool
) {
    guard ownership.isCurrent(session) else { return }
    let reading = StreamSource.clockReading()
    let slept = sleepGate.drops(
        at: reading.sleepOffset, frameInterval: frameInterval, delivered: sample != nil)
    if let sample {
        take(sample, slept: slept, arrival: reading.now)
        reportConsumed(sequenceNumber)
    }
}
private func reportConsumed(_ sequenceNumber: UInt64) {
    let now = HostTime.nanoseconds(CMClockGetTime(CMClockGetHostTimeClock())) ?? 0
}
private func take(_ sample: CMSampleBuffer, slept: Bool, arrival: UInt64) {
    guard !slept else { return }
    guard let buffer = CMSampleBufferGetImageBuffer(sample) else { return }
    let presented = HostTime.nanoseconds(CMSampleBufferGetPresentationTimeStamp(sample))
    let verdict = FedAge.judge(
        arrival: arrival,
        hostNow: HostTime.nanoseconds(CMClockGetTime(CMClockGetHostTimeClock())) ?? 0,
        presented: presented, timeout: FramePolicy.timeout)
    guard case .keep(let showableFrom) = verdict else { return }
    source.store.frame = FedFrame(
        pixelBuffer: buffer, format: source.streamFormat.formatDescription,
        arrival: showableFrom)
}
EOF
    echo 'let counters = Counters()' >"$target/CameraExtension/Library.swift"
}

# splice <file> <first> <last> [text]: lines <first> to <last> of the file
# replaced by <text> (none: deleted); <last> = <first> - 1 inserts <text>
# before line <first>. In the fixture's StreamSource.swift line 3 is
# `case .start:`, lines 5 to 7 the post, line 8 the reader's start and
# line 9 `case .stop:`.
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

# About 200 lines of about 1 KB after the list, and as comment lines after
# the two Swift files' functions, more than a pipe's buffer, read with
# SIGPIPE ignored as a CI runner may: a reader that stops at the list's end
# or at a body's end must leave no writer printing "write error" lines.
fresh a_reader_that_stops_early_leaves_no_broken_pipe
filler=$(printf '%01000d' 0)
for ((i = 0; i < 200; i++)); do printf '# filler %s %s\n' "$i" "$filler"; done >>"$target/CMakeLists.txt"
for file in StreamSource.swift SinkStreamSource.swift; do
    for ((i = 0; i < 200; i++)); do printf '// filler %s %s\n' "$i" "$filler"; done >>"$target/CameraExtension/$file"
done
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
    'CameraExtension/StreamSource.swift:37:     _ = TestPicture.draw(into: base)'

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
splice "$target/$stream_swift" 10 9 "$one_line_post"
run_check "$target"
verdict a_post_after_the_switch_fails 1 "$stream_swift:10: the post is not inside the 'case .start:' block"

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
splice "$target/$stream_swift" 9 11
splice "$target/$stream_swift" 5 7
splice "$target/$stream_swift" 7 6 "$one_line_post"
printf 'func other() {\n    switch x {\n    case .a: break\n    }\n}\n' >>"$target/$stream_swift"
run_check "$target"
verdict a_post_after_a_last_start_case_fails 1 "$stream_swift:7: the post is not inside the 'case .start:' block"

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

# The "not running" picture is loaded once, at start; each tick's
# placeholder is decided by one call (the order of its notes is the type's);
# a reader's start is noted only where the count leaves zero.
fresh a_missing_picture_load_fails
lines_of "$target/$stream_swift" | grep -vF 'NotRunningPicture.load(' >"$target/stream.swift"
mv "$target/stream.swift" "$target/$stream_swift"
run_check "$target"
verdict a_missing_picture_load_fails 1 "$stream_swift: 'NotRunningPicture.load(' on 0 lines, wanted 1"

fresh a_second_picture_load_fails
echo '    let again = NotRunningPicture.load(from: url)' >>"$target/$stream_swift"
run_check "$target"
verdict a_second_picture_load_fails 1 "$stream_swift: 'NotRunningPicture.load(' on 2 lines, wanted 1"

fresh a_missing_tick_decision_fails
lines_of "$target/$stream_swift" | grep -vF 'signs.tick(' >"$target/stream.swift"
mv "$target/stream.swift" "$target/$stream_swift"
run_check "$target"
verdict a_missing_tick_decision_fails 1 "$stream_swift: 'signs.tick(' on 0 lines, wanted 1"

fresh a_second_tick_decision_fails
echo '    _ = signs.tick(now: now, fed: true, slept: false, allowance: allowance)' >>"$target/$stream_swift"
run_check "$target"
verdict a_second_tick_decision_fails 1 "$stream_swift: 'signs.tick(' on 2 lines, wanted 1"

fresh a_missing_reader_start_fails
splice "$target/$stream_swift" 8 8
run_check "$target"
verdict a_missing_reader_start_fails 1 "$stream_swift: 'signs.readerStarted(' on 0 lines, wanted 1"

fresh a_second_reader_start_fails
splice "$target/$stream_swift" 2 1 '    signs.readerStarted(at: Self.staleClockNow())'
run_check "$target"
verdict a_second_reader_start_fails 1 "$stream_swift: 'signs.readerStarted(' on 2 lines, wanted 1"

fresh a_reader_start_before_the_switch_fails
splice "$target/$stream_swift" 8 8
splice "$target/$stream_swift" 2 1 '    signs.readerStarted(at: Self.staleClockNow())'
run_check "$target"
verdict a_reader_start_before_the_switch_fails 1 \
    "$stream_swift:2: the reader's start is not noted inside the 'case .start:' block"

fresh a_reader_start_in_the_stop_case_fails
splice "$target/$stream_swift" 8 8
splice "$target/$stream_swift" 9 8 '        signs.readerStarted(at: Self.staleClockNow())'
run_check "$target"
verdict a_reader_start_in_the_stop_case_fails 1 \
    "$stream_swift:9: the reader's start is not noted inside the 'case .start:' block"

fresh a_reader_start_in_a_closure_in_the_start_case_fails
splice "$target/$stream_swift" 8 8 '        queue.async { signs.readerStarted(at: Self.staleClockNow()) }'
run_check "$target"
verdict a_reader_start_in_a_closure_in_the_start_case_fails 1 \
    "$stream_swift:8: the reader's start is not a statement of its own at the 'case .start:' body's level"

fresh a_reader_start_in_a_loop_in_the_start_case_fails
splice "$target/$stream_swift" 8 8 \
    $'        for _ in 0..<2 {\n            signs.readerStarted(at: Self.staleClockNow())\n        }'
run_check "$target"
verdict a_reader_start_in_a_loop_in_the_start_case_fails 1 \
    "$stream_swift:9: the reader's start is not a statement of its own at the 'case .start:' body's level"

fresh a_reader_start_at_another_time_fails
splice "$target/$stream_swift" 8 8 '        signs.readerStarted(at: 0)'
run_check "$target"
verdict a_reader_start_at_another_time_fails 1 \
    "$stream_swift:8: the reader's start is not a statement of its own at the 'case .start:' body's level"

fresh image_decoding_in_the_stream_source_fails
echo '    let source = CGImageSourceCreateWithURL(url, nil)' >>"$target/$stream_swift"
run_check "$target"
verdict image_decoding_in_the_stream_source_fails 1 \
    "$stream_swift:37:     let source = CGImageSourceCreateWithURL(url, nil)"

fresh image_decoding_in_a_library_file_fails
echo 'let image = CGImageSourceCreateImageAtIndex(source, 0, nil)' >"$target/CameraExtension/Library.swift"
run_check "$target"
verdict image_decoding_in_a_library_file_fails 1 \
    "CameraExtension/Library.swift:1: let image = CGImageSourceCreateImageAtIndex(source, 0, nil)"

fresh image_decoding_in_the_picture_loader_passes
echo 'let source = CGImageSourceCreateWithURL(url, nil)' >"$target/CameraExtension/NotRunningPicture.swift"
run_check "$target"
verdict image_decoding_in_the_picture_loader_passes 0

fresh a_crlf_reader_start_and_crlf_decoding_are_read
echo 'let source = CGImageSourceCreateWithURL(url, nil)' >>"$target/CameraExtension/Library.swift"
to_crlf "$target/CameraExtension/Library.swift"
to_crlf "$target/$stream_swift"
run_check "$target"
verdict a_crlf_reader_start_and_crlf_decoding_are_read 1 \
    "CameraExtension/Library.swift:2: let source = CGImageSourceCreateWithURL(url, nil)" \
    "!signs.readerStarted(" "!$(printf '\r')"

# The tick's `now` and sleep offset come from one reading, uptime first: a
# separate read of `now` reopens the window where a sleep between the two
# reads gives a wake noted at a time before it. In the fixture, lines 27 to
# 29 are the tick's reading, its `now` and its sleep read, and lines 33 to 35
# `clockReading`'s body: the two clock reads and the return.
fresh a_tick_that_reads_now_apart_fails
splice "$target/$stream_swift" 27 27 $'    let now = Self.staleClockNow()\n    let reading = Self.clockReading()'
run_check "$target"
verdict a_tick_that_reads_now_apart_fails 1 \
    "$stream_swift:27: the tick reads the clock apart from its one reading: let now = Self.staleClockNow()"

fresh a_tick_without_the_one_reading_fails
splice "$target/$stream_swift" 27 27 '    let now = Self.staleClockNow()'
run_check "$target"
verdict a_tick_without_the_one_reading_fails 1 \
    "$stream_swift: the tick does not take its clocks from one 'let reading = Self.clockReading()' (0 lines name it)"

fresh a_tick_with_two_readings_fails
splice "$target/$stream_swift" 28 27 '    let again = Self.clockReading()'
run_check "$target"
verdict a_tick_with_two_readings_fails 1 \
    "$stream_swift: the tick does not take its clocks from one 'let reading = Self.clockReading()' (2 lines name it)"

fresh a_reading_with_the_monotonic_clock_first_fails
splice "$target/$stream_swift" 33 34 \
    $'    let now = staleClockNow()\n    let uptime = clock_gettime_nsec_np(CLOCK_UPTIME_RAW)'
run_check "$target"
verdict a_reading_with_the_monotonic_clock_first_fails 1 \
    "$stream_swift:33: clockReading's body is not its three lines: let now = staleClockNow()"

fresh a_missing_tick_fails
splice "$target/$stream_swift" 25 31
run_check "$target"
verdict a_missing_tick_fails 1 "$stream_swift: no 'private func tick() {' with a body"

fresh a_tick_that_reads_the_raw_clock_fails
splice "$target/$stream_swift" 28 28 '    let now = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW)'
run_check "$target"
verdict a_tick_that_reads_the_raw_clock_fails 1 \
    "$stream_swift:28: the tick reads the clock apart from its one reading: let now = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW)"

fresh a_tick_whose_now_is_not_the_readings_fails
splice "$target/$stream_swift" 28 28 '    let now = reading.sleepOffset'
run_check "$target"
verdict a_tick_whose_now_is_not_the_readings_fails 1 \
    "$stream_swift: the tick does not take its now as 'let now = reading.now' alone (0 such lines, 1 lines define now)"

fresh a_tick_that_defines_now_twice_fails
splice "$target/$stream_swift" 29 28 '    var now = reading.now'
run_check "$target"
verdict a_tick_that_defines_now_twice_fails 1 \
    "$stream_swift: the tick does not take its now as 'let now = reading.now' alone (1 such lines, 2 lines define now)"

fresh a_tick_whose_sleep_read_is_not_the_readings_fails
splice "$target/$stream_swift" 29 29 \
    '    let slept = sleepWatch.slept(at: Self.offset(), frameInterval: Self.frameInterval)'
run_check "$target"
verdict a_tick_whose_sleep_read_is_not_the_readings_fails 1 \
    "$stream_swift: the tick does not give its sleep watch the reading's offset in 'let slept = sleepWatch.slept(at: reading.sleepOffset, frameInterval: Self.frameInterval)' (0 such lines, 1 lines name sleepWatch)"

fresh a_reading_that_returns_an_earlier_monotonic_read_fails
splice "$target/$stream_swift" 33 35 \
    $'    let first = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW)\n    let uptime = clock_gettime_nsec_np(CLOCK_UPTIME_RAW)\n    _ = staleClockNow()\n    return (first, SleepCheck.offset(monotonic: first, uptime: uptime))'
run_check "$target"
verdict a_reading_that_returns_an_earlier_monotonic_read_fails 1 \
    "$stream_swift:33: clockReading's body is not its three lines: let first = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW)"

fresh a_reading_that_returns_another_value_fails
splice "$target/$stream_swift" 35 35 '    return (uptime, SleepCheck.offset(monotonic: now, uptime: uptime))'
run_check "$target"
verdict a_reading_that_returns_another_value_fails 1 \
    "$stream_swift:35: clockReading's body is not its three lines: return (uptime, SleepCheck.offset(monotonic: now, uptime: uptime))"

fresh a_reading_with_a_fourth_line_fails
splice "$target/$stream_swift" 35 34 '    _ = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW)'
run_check "$target"
verdict a_reading_with_a_fourth_line_fails 1 \
    "$stream_swift:35: clockReading's body is not its three lines: _ = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW)"

fresh a_crlf_tick_reading_passes
to_crlf "$target/$stream_swift"
run_check "$target"
verdict a_crlf_tick_reading_passes 0

# The sink's one reading per completed request. In the fixture's
# SinkStreamSource.swift line 1 is the gate's declaration, lines 6 to 11 the
# ownership guard, the reading, the gate's call (8 and 9), the `if let` and
# take's call (11), line 12 the report, line 13 the `if`'s brace, line 16 the
# report's host time, line 18 take's signature, line 19 its guard, lines 22
# to 25 the judge (23 its arrival), line 26 the `guard case .keep` and lines
# 27 to 29 the store (29 its arrival); the file has 30 lines.
sink_swift=CameraExtension/SinkStreamSource.swift
reading_names="$sink_swift: the clocks are read other than by the gate's start and the request's one 'let reading = StreamSource.clockReading()'"
run_broken="$sink_swift: the ownership guard, the one reading, the gate's call and take's call are not one run of six lines (0 such runs)"
arrival_names="$sink_swift: take's arrival is named other than by the judge's 'arrival: arrival,' and the stored 'arrival: showableFrom)'"
kept_names="$sink_swift: the judge's kept time is named other than by its 'guard case .keep' and the stored 'arrival: showableFrom)'"
store_names="$sink_swift: the store is named other than on the one line 'source.store.frame = FedFrame('"
apart="a clock is read apart from the request's one reading"

fresh a_target_without_the_sink_source_fails
printf 'add_executable(CameraExtension\n  CameraExtension/main.swift\n  CameraExtension/StreamSource.swift)\n' \
    >"$target/CMakeLists.txt"
run_check "$target"
verdict a_target_without_the_sink_source_fails 1 \
    "$sink_swift: the camera extension target does not list SinkStreamSource.swift"

fresh a_crlf_sink_reading_passes
to_crlf "$target/$sink_swift"
run_check "$target"
verdict a_crlf_sink_reading_passes 0

fresh a_second_reading_in_another_function_fails
splice "$target/$sink_swift" 16 15 '    let reading = StreamSource.clockReading()'
run_check "$target"
verdict a_second_reading_in_another_function_fails 1 "$reading_names (3 lines name clockReading)"

fresh a_gate_given_its_own_clock_read_fails
splice "$target/$sink_swift" 9 9 \
    '        at: StreamSource.clockReading().sleepOffset, frameInterval: frameInterval, delivered: sample != nil)'
run_check "$target"
verdict a_gate_given_its_own_clock_read_fails 1 "$run_broken"

fresh a_gate_told_every_answer_delivered_fails
splice "$target/$sink_swift" 9 9 \
    '        at: reading.sleepOffset, frameInterval: frameInterval, delivered: true)'
run_check "$target"
verdict a_gate_told_every_answer_delivered_fails 1 "$run_broken"

fresh a_take_given_the_clock_now_fails
splice "$target/$sink_swift" 11 11 '        take(sample, slept: slept, arrival: StreamSource.staleClockNow())'
run_check "$target"
verdict a_take_given_the_clock_now_fails 1 \
    "$sink_swift:11: $apart: take(sample, slept: slept, arrival: StreamSource.staleClockNow())"

fresh a_take_that_shadows_its_arrival_fails
splice "$target/$sink_swift" 22 21 '    guard let arrival = presented else { return }'
run_check "$target"
verdict a_take_that_shadows_its_arrival_fails 1 "$arrival_names (3 lines name it)"

fresh a_take_that_loops_its_arrival_fails
splice "$target/$sink_swift" 26 25 '    }'
splice "$target/$sink_swift" 22 21 '    for arrival in [presented ?? 0] {'
run_check "$target"
verdict a_take_that_loops_its_arrival_fails 1 "$arrival_names (3 lines name it)"

fresh a_take_with_a_typed_closure_arrival_fails
splice "$target/$sink_swift" 22 21 '    let pick = { (arrival: UInt64) in arrival }'
run_check "$target"
verdict a_take_with_a_typed_closure_arrival_fails 1 "$arrival_names (3 lines name it)"

fresh a_reading_through_a_function_reference_fails
splice "$target/$sink_swift" 11 10 '        let reading = again()'
splice "$target/$sink_swift" 7 7 '    let again = StreamSource.clockReading'
run_check "$target"
verdict a_reading_through_a_function_reference_fails 1 "$reading_names (2 lines name clockReading)"

fresh a_second_reading_in_the_sample_scope_fails
splice "$target/$sink_swift" 11 10 '        let reading = (now: UInt64.max, sleepOffset: UInt64(0))'
run_check "$target"
verdict a_second_reading_in_the_sample_scope_fails 1 \
    "$sink_swift: the reading is named other than by its 'let', the gate's offset and take's arrival (4 lines name reading)"

fresh a_kept_time_rebound_after_the_verdict_fails
splice "$target/$sink_swift" 26 26 $'    guard case .keep = verdict else { return }\n    let showableFrom = presented ?? 0'
run_check "$target"
verdict a_kept_time_rebound_after_the_verdict_fails 1 "$kept_names (2 lines name showableFrom)"

fresh a_kept_time_taken_from_the_arrival_fails
splice "$target/$sink_swift" 27 26 '    let showableFrom = arrival'
run_check "$target"
verdict a_kept_time_taken_from_the_arrival_fails 1 "$kept_names (3 lines name showableFrom)"

fresh a_take_without_its_guard_fails
splice "$target/$sink_swift" 19 19
run_check "$target"
verdict a_take_without_its_guard_fails 1 "$sink_swift: take does not begin with 'guard !slept else { return }'"

fresh a_gate_answer_shadowed_in_the_sample_scope_fails
splice "$target/$sink_swift" 11 10 '        let slept = false'
run_check "$target"
verdict a_gate_answer_shadowed_in_the_sample_scope_fails 1 \
    "$sink_swift: the gate's answer is named other than by its 'let', take's call, take's signature and take's guard (5 lines name slept)"

fresh a_completed_that_stores_itself_fails
splice "$target/$sink_swift" 12 11 '        source.store.frame = nil'
run_check "$target"
verdict a_completed_that_stores_itself_fails 1 "$store_names (2 lines name .store)"

fresh a_frame_stored_through_an_alias_fails
splice "$target/$sink_swift" 12 11 \
    $'        let store = source.store\n        store.frame = FedFrame(pixelBuffer: buffer, format: format, arrival: UInt64.max)'
run_check "$target"
verdict a_frame_stored_through_an_alias_fails 1 \
    "$sink_swift: the store is given a frame other than on the one line 'source.store.frame = FedFrame(' (2 lines name FedFrame)"

fresh a_gate_answer_thrown_away_on_a_continuation_line_fails
splice "$target/$sink_swift" 10 9 '            && false'
run_check "$target"
verdict a_gate_answer_thrown_away_on_a_continuation_line_fails 1 "$run_broken"

fresh a_reading_kept_as_a_stored_property_fails
splice "$target/$sink_swift" 7 7
splice "$target/$sink_swift" 1 0 'let reading = StreamSource.clockReading()'
run_check "$target"
verdict a_reading_kept_as_a_stored_property_fails 1 "$run_broken"

fresh a_take_called_through_a_reference_fails
splice "$target/$sink_swift" 11 11 $'        let t = take\n        t(sample, false, .max)'
run_check "$target"
verdict a_take_called_through_a_reference_fails 1 \
    "$sink_swift: take is named other than by its one call and its signature (2 lines name take)"

fresh a_judge_shadowed_by_a_nested_type_fails
printf '%s\n' 'private enum FedAge {' \
    '    static func judge(arrival: UInt64, hostNow: UInt64, presented: UInt64?, timeout: UInt64) -> Verdict { .keep(.max) }' \
    '}' >>"$target/$sink_swift"
run_check "$target"
verdict a_judge_shadowed_by_a_nested_type_fails 1 \
    "$sink_swift: the judge is named other than by 'let verdict = FedAge.judge(' (2 lines name FedAge, 2 lines name judge)"

fresh a_frame_stored_through_an_alias_with_init_fails
splice "$target/$sink_swift" 12 11 \
    $'        let s = source.store\n        s.frame = .init(pixelBuffer: buffer, format: format, arrival: .max)'
run_check "$target"
verdict a_frame_stored_through_an_alias_with_init_fails 1 "$store_names (2 lines name .store)"

fresh a_pinned_run_in_a_dead_branch_fails
splice "$target/$sink_swift" 14 13 '    #endif'
splice "$target/$sink_swift" 6 5 '    #if NEVER'
run_check "$target"
verdict a_pinned_run_in_a_dead_branch_fails 1 "$sink_swift:6: a line begins with '#': #if NEVER"

fresh a_judge_given_another_arrival_fails
splice "$target/$sink_swift" 23 23 '        arrival: presented ?? 0,'
run_check "$target"
verdict a_judge_given_another_arrival_fails 1 "$arrival_names (2 lines name it)"

fresh a_frame_stored_under_the_raw_arrival_fails
splice "$target/$sink_swift" 29 29 '        arrival: arrival)'
run_check "$target"
verdict a_frame_stored_under_the_raw_arrival_fails 1 "$arrival_names (2 lines name it)"

fresh a_helper_that_reads_the_clock_fails
printf '%s\n' 'private func now() -> UInt64 {' '    StreamSource.staleClockNow()' '}' >>"$target/$sink_swift"
run_check "$target"
verdict a_helper_that_reads_the_clock_fails 1 "$sink_swift:32: $apart: StreamSource.staleClockNow()"

fresh a_take_that_reads_dispatch_time_fails
splice "$target/$sink_swift" 22 21 '    let later = DispatchTime.now().uptimeNanoseconds'
run_check "$target"
verdict a_take_that_reads_dispatch_time_fails 1 \
    "$sink_swift:22: $apart: let later = DispatchTime.now().uptimeNanoseconds"

fresh a_kept_sleep_offset_function_fails
printf '%s\n' 'private static func sleepOffsetNow() -> UInt64 {' '    0' '}' >>"$target/$sink_swift"
run_check "$target"
verdict a_kept_sleep_offset_function_fails 1 \
    "$sink_swift:31: $apart: private static func sleepOffsetNow() -> UInt64 {"

fresh a_third_host_clock_read_fails
splice "$target/$sink_swift" 17 16 '    let again = CMClockGetTime(CMClockGetHostTimeClock())'
run_check "$target"
verdict a_third_host_clock_read_fails 1 "$sink_swift: 'CMClockGetHostTimeClock' on 3 lines, wanted 2"

# ---- the real check -------------------------------------------------------

run_check "$macos"
verdict the_extension_sources_hold_no_spike_leftover 0

if ((failures)); then
    echo "$failures case(s) failed"
    exit 1
fi
echo "all cases passed"
