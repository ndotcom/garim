// SPDX-License-Identifier: GPL-3.0-or-later
//
// Spike part 2's pure parts: the stub's exit code that carries its measured
// facts, the rule that decides whether a start asks to break away from the
// reader's job, and the stub's command line.

#include "check.h"
#include "spike_result.h"

#include <cstdlib>
#include <cwchar>

using namespace garim::spike;

namespace {

constexpr Integrity kIntegrities[] = {Integrity::Unknown, Integrity::Untrusted,
                                      Integrity::Low,     Integrity::Medium,
                                      Integrity::High,    Integrity::System};

Facts facts_from(unsigned flags, Integrity integrity) {
  Facts f{};
  f.in_job = (flags & 1) != 0;
  f.limits_read = (flags & 2) != 0;
  f.kill_on_job_close = (flags & 4) != 0;
  f.breakaway_ok = (flags & 8) != 0;
  f.silent_breakaway_ok = (flags & 16) != 0;
  f.app_container = (flags & 32) != 0;
  f.admin_enabled = (flags & 64) != 0;
  f.admin_check_failed = (flags & 128) != 0;
  f.integrity = integrity;
  return f;
}

bool same(const Facts &a, const Facts &b) {
  return a.in_job == b.in_job && a.limits_read == b.limits_read &&
         a.kill_on_job_close == b.kill_on_job_close &&
         a.breakaway_ok == b.breakaway_ok &&
         a.silent_breakaway_ok == b.silent_breakaway_ok &&
         a.integrity == b.integrity && a.app_container == b.app_container &&
         a.admin_enabled == b.admin_enabled &&
         a.admin_check_failed == b.admin_check_failed;
}

void a_result_round_trips_every_field() {
  for (unsigned flags = 0; flags < 256; ++flags) {
    for (const Integrity integrity : kIntegrities) {
      const Facts in = facts_from(flags, integrity);
      const uint32_t code = encode(in);
      Facts out = facts_from(~flags, Integrity::Unknown); // all wrong
      CHECK(decode(code, out));
      CHECK(same(in, out));
      // Never an ordinary code: the tag is there and bit 10 is set.
      CHECK((code & 0xFFFFF000u) == kResultTag);
      CHECK((code & 0x400u) != 0);
    }
  }
}

void ordinary_exit_codes_are_not_results() {
  const uint32_t codes[] = {
      // 0 is also what a stub killed by its job's kill-on-close returned,
      // measured in the guest (README, "Spike part 2").
      0,
      1,
      2,
      3,
      259,                             // STILL_ACTIVE
      0xC000013A,                      // STATUS_CONTROL_C_EXIT
      0xC0000005,                      // access violation
      0xC0000409,                      // stack buffer overrun / fail fast
      0x40010004,                      // DBG_TERMINATE_PROCESS
      kResultTag,                      // the bare tag: bit 10 missing
      kResultTag | 0x3FFu,             // every fact bit, but bit 10 missing
      kResultTag | 0x400u | (6u << 5), // integrity past System
      kResultTag | 0x400u | (7u << 5),
      kResultTag | 0x400u | 0x1000u, // bits 12-15 are part of the tag
      kResultTag | 0x400u | 0x8000u,
      kResultTag | 0x400u | 0x40000000u, // a bit above the tag
  };
  for (const uint32_t code : codes) {
    Facts f{};
    if (decode(code, f)) {
      std::printf("  0x%08lx decoded as a result\n",
                  static_cast<unsigned long>(code));
      CHECK(false);
    }
  }
}

// Firefox's rule (nsWindowsRestart.cpp): ask for breakaway only from a job
// that kills its processes on close and allows breakaway.
void breakaway_is_asked_only_when_the_job_kills_on_close_and_allows_it() {
  const DWORD kill = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
  const DWORD ok = JOB_OBJECT_LIMIT_BREAKAWAY_OK;
  const DWORD cases[] = {0, kill, ok, kill | ok};
  for (int in_job = 0; in_job < 2; ++in_job) {
    for (const DWORD flags : cases) {
      const bool expected = in_job != 0 && flags == (kill | ok);
      CHECK(breakaway_needed(in_job != 0, flags) == expected);
    }
  }
  // Other limits do not change the answer.
  CHECK(breakaway_needed(true, kill | ok |
                                   JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK |
                                   JOB_OBJECT_LIMIT_ACTIVE_PROCESS));
  CHECK(!breakaway_needed(true, kill | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK));
}

bool line_is(const wchar_t *path, wchar_t variant, DWORD pid, DWORD error,
             uint64_t time, const wchar_t *expected) {
  wchar_t out[512];
  const size_t length = wcslen(expected);
  const bool fits =
      command_line(out, length + 1, path, variant, pid, error, time) &&
      wcscmp(out, expected) == 0;
  wchar_t short_out[512];
  const bool one_short =
      command_line(short_out, length, path, variant, pid, error, time);
  return fits && !one_short;
}

void the_command_line_names_variant_reader_and_error() {
  CHECK(line_is(L"C:\\g\\garim-spike-stub.exe", L'a', 1234, 0,
                134000000000000000ull,
                L"\"C:\\g\\garim-spike-stub.exe\" garim-spike a 1234 0 "
                L"134000000000000000"));
  CHECK(line_is(L"C:\\Program Files\\Garim\\garim-spike-stub.exe", L'r', 8, 5,
                1,
                L"\"C:\\Program Files\\Garim\\garim-spike-stub.exe\" "
                L"garim-spike r 8 5 1"));
  CHECK(line_is(L"C:\\s.exe", L'c', 0xFFFFFFFFu, 0xFFFFFFFFu,
                0xFFFFFFFFFFFFFFFFull,
                L"\"C:\\s.exe\" garim-spike c 4294967295 4294967295 "
                L"18446744073709551615"));
  wchar_t out[4];
  CHECK(!command_line(out, 0, L"C:\\s.exe", L'a', 1, 0, 0));
  CHECK(!command_line(nullptr, 64, L"C:\\s.exe", L'a', 1, 0, 0));
}

void the_watcher_reads_back_every_command_line_field() {
  const wchar_t *paths[] = {L"C:\\g\\garim-spike-stub.exe",
                            L"C:\\x garim-spike y\\garim-spike-stub.exe"};
  const StubLine cases[] = {
      {L'a', 0, 0, 0}, {L'r', 0xFFFFFFFFu, 0xFFFFFFFFu, 0xFFFFFFFFFFFFFFFFull}};
  for (const wchar_t *path : paths) {
    for (const StubLine &want : cases) {
      wchar_t line[512];
      StubLine got{};
      CHECK(command_line(line, _countof(line), path, want.variant,
                         want.reader_pid, want.previous_error,
                         want.start_time));
      CHECK(parse_stub_line(line, got));
      CHECK(got.variant == want.variant && got.reader_pid == want.reader_pid &&
            got.previous_error == want.previous_error &&
            got.start_time == want.start_time);
    }
  }
  StubLine got{};
  // Truncated after the pid; a field missing; no variant; an unknown
  // variant; trailing text; no quoted program path.
  CHECK(!parse_stub_line(L"\"C:\\s.exe\" garim-spike a 1234", got));
  CHECK(!parse_stub_line(L"\"C:\\s.exe\" garim-spike a 1234 0", got));
  CHECK(!parse_stub_line(L"\"C:\\s.exe\" garim-spike 1 2 3", got));
  CHECK(!parse_stub_line(L"\"C:\\s.exe\" garim-spike x 1 2 3", got));
  CHECK(!parse_stub_line(L"\"C:\\s.exe\" garim-spike a 1 2 3 4", got));
  CHECK(!parse_stub_line(L"C:\\s.exe garim-spike a 1 2 3", got));
  // A hand-started stub's line may end in a space.
  CHECK(parse_stub_line(L"\"C:\\s.exe\" garim-spike a 0 0 0 ", got));
}

void integrity_follows_microsofts_rid_ranges() {
  CHECK(integrity_from_rid(0) == Integrity::Untrusted);
  CHECK(integrity_from_rid(0x0FFF) == Integrity::Untrusted);
  CHECK(integrity_from_rid(0x1000) == Integrity::Low);
  CHECK(integrity_from_rid(0x1FFF) == Integrity::Low);
  CHECK(integrity_from_rid(0x2000) == Integrity::Medium);
  CHECK(integrity_from_rid(0x2100) == Integrity::Medium); // medium plus
  CHECK(integrity_from_rid(0x2FFF) == Integrity::Medium);
  CHECK(integrity_from_rid(0x3000) == Integrity::High);
  CHECK(integrity_from_rid(0x3FFF) == Integrity::High);
  CHECK(integrity_from_rid(0x4000) == Integrity::System);
  CHECK(integrity_from_rid(0x5000) == Integrity::System);
}

void the_test_process_measures_itself() {
  const Facts f = measure_self();
  CHECK(f.integrity != Integrity::Unknown);
  CHECK(!f.admin_check_failed);
}

void the_command_line_is_read_from_outside() {
  wchar_t line[4096];
  CHECK(read_command_line(GetCurrentProcess(), line, _countof(line)) == 0);
  CHECK(wcscmp(line, GetCommandLineW()) == 0);
  CHECK(read_command_line(GetCurrentProcess(), line, 1) != 0);
}

} // namespace

int main() {
  RUN(a_result_round_trips_every_field);
  RUN(ordinary_exit_codes_are_not_results);
  RUN(breakaway_is_asked_only_when_the_job_kills_on_close_and_allows_it);
  RUN(the_command_line_names_variant_reader_and_error);
  RUN(the_watcher_reads_back_every_command_line_field);
  RUN(integrity_follows_microsofts_rid_ranges);
  RUN(the_test_process_measures_itself);
  RUN(the_command_line_is_read_from_outside);
  return TEST_EXIT_CODE();
}
