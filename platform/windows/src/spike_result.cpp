// SPDX-License-Identifier: GPL-3.0-or-later
//
// Written from Microsoft's pages for IsProcessInJob,
// QueryInformationJobObject (a null job handle reads the caller's immediate
// job), GetTokenInformation (TokenIntegrityLevel, TokenIsAppContainer) and
// CheckTokenMembership.

#include "spike_result.h"

#include "com_util.h"

#include <cstdio>
#include <cwchar>
#include <memory>
#include <new>

namespace garim::spike {

namespace {

constexpr uint32_t kAlwaysSet = 0x400;
constexpr uint32_t kTagMask = 0xFFFFF000;
constexpr int kIntegrityShift = 5;

uint32_t bit(bool value, int position) noexcept {
  return value ? (1u << position) : 0u;
}

bool has(uint32_t code, int position) noexcept {
  return (code & (1u << position)) != 0;
}

Integrity integrity_of(HANDLE token) noexcept {
  alignas(TOKEN_MANDATORY_LABEL) BYTE buffer[TOKEN_INTEGRITY_LEVEL_MAX_SIZE];
  DWORD size = 0;
  if (!GetTokenInformation(token, TokenIntegrityLevel, buffer, sizeof(buffer),
                           &size)) {
    return Integrity::Unknown;
  }
  const PSID sid = reinterpret_cast<TOKEN_MANDATORY_LABEL *>(buffer)->Label.Sid;
  const UCHAR count = *GetSidSubAuthorityCount(sid);
  return count == 0 ? Integrity::Unknown
                    : integrity_from_rid(*GetSidSubAuthority(sid, count - 1u));
}

void measure_job(Facts &f) noexcept {
  BOOL in_job = FALSE;
  f.in_job = IsProcessInJob(GetCurrentProcess(), nullptr, &in_job) && in_job;
  JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
  f.limits_read =
      QueryInformationJobObject(nullptr, JobObjectExtendedLimitInformation,
                                &limits, sizeof(limits), nullptr) != FALSE;
  if (f.limits_read) {
    const DWORD flags = limits.BasicLimitInformation.LimitFlags;
    f.kill_on_job_close = (flags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE) != 0;
    f.breakaway_ok = (flags & JOB_OBJECT_LIMIT_BREAKAWAY_OK) != 0;
    f.silent_breakaway_ok = (flags & JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK) != 0;
  }
}

void measure_token(Facts &f) noexcept {
  HANDLE raw = nullptr;
  if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw)) {
    UniqueHandle token(raw);
    f.integrity = integrity_of(token.get());
    DWORD app_container = 0;
    DWORD size = 0;
    f.app_container =
        GetTokenInformation(token.get(), TokenIsAppContainer, &app_container,
                            sizeof(app_container), &size) &&
        app_container != 0;
  }
  BYTE sid[SECURITY_MAX_SID_SIZE];
  DWORD sid_size = sizeof(sid);
  BOOL member = FALSE;
  f.admin_check_failed = !CreateWellKnownSid(WinBuiltinAdministratorsSid,
                                             nullptr, sid, &sid_size) ||
                         !CheckTokenMembership(nullptr, sid, &member);
  f.admin_enabled = !f.admin_check_failed && member;
}

} // namespace

uint32_t encode(const Facts &f) noexcept {
  return kResultTag | kAlwaysSet | bit(f.in_job, 0) | bit(f.limits_read, 1) |
         bit(f.kill_on_job_close, 2) | bit(f.breakaway_ok, 3) |
         bit(f.silent_breakaway_ok, 4) |
         (static_cast<uint32_t>(f.integrity) << kIntegrityShift) |
         bit(f.app_container, 8) | bit(f.admin_enabled, 9) |
         bit(f.admin_check_failed, 11);
}

bool decode(uint32_t code, Facts &f) noexcept {
  const uint32_t integrity = (code >> kIntegrityShift) & 7u;
  if ((code & (kTagMask | kAlwaysSet)) != (kResultTag | kAlwaysSet) ||
      integrity > static_cast<uint32_t>(Integrity::System)) {
    return false;
  }
  f.in_job = has(code, 0);
  f.limits_read = has(code, 1);
  f.kill_on_job_close = has(code, 2);
  f.breakaway_ok = has(code, 3);
  f.silent_breakaway_ok = has(code, 4);
  f.integrity = static_cast<Integrity>(integrity);
  f.app_container = has(code, 8);
  f.admin_enabled = has(code, 9);
  f.admin_check_failed = has(code, 11);
  return true;
}

Facts measure_self() noexcept {
  Facts f;
  measure_job(f);
  measure_token(f);
  return f;
}

bool breakaway_needed(bool in_job, DWORD limit_flags) noexcept {
  return in_job && (limit_flags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE) != 0 &&
         (limit_flags & JOB_OBJECT_LIMIT_BREAKAWAY_OK) != 0;
}

bool command_line(wchar_t *out, size_t capacity, const wchar_t *stub_path,
                  wchar_t variant, DWORD reader_pid, DWORD previous_error,
                  uint64_t start_time) noexcept {
  // _snwprintf_s with _TRUNCATE returns -1 when the text does not fit; a
  // zero capacity or null buffer would reach its invalid-parameter handler.
  if (out == nullptr || capacity == 0 || stub_path == nullptr) {
    return false;
  }
  return _snwprintf_s(out, capacity, _TRUNCATE,
                      L"\"%ls\" garim-spike %lc %lu %lu %llu", stub_path,
                      static_cast<wint_t>(variant),
                      static_cast<unsigned long>(reader_pid),
                      static_cast<unsigned long>(previous_error),
                      static_cast<unsigned long long>(start_time)) >= 0;
}

Integrity integrity_from_rid(DWORD rid) noexcept {
  if (rid < SECURITY_MANDATORY_LOW_RID) {
    return Integrity::Untrusted;
  }
  if (rid < SECURITY_MANDATORY_MEDIUM_RID) {
    return Integrity::Low;
  }
  if (rid < SECURITY_MANDATORY_HIGH_RID) {
    return Integrity::Medium;
  }
  return rid < SECURITY_MANDATORY_SYSTEM_RID ? Integrity::High
                                             : Integrity::System;
}

bool parse_stub_line(const wchar_t *line, StubLine &out) noexcept {
  // Past the quoted program path first: the path itself may contain the
  // marker.
  const wchar_t *close =
      line != nullptr && line[0] == L'"' ? wcschr(line + 1, L'"') : nullptr;
  static constexpr wchar_t kMarker[] = L" garim-spike ";
  constexpr size_t kMarkerLength = _countof(kMarker) - 1;
  if (close == nullptr || wcsncmp(close + 1, kMarker, kMarkerLength) != 0) {
    return false;
  }
  const wchar_t *fields = close + 1 + kMarkerLength;
  wchar_t variant = 0;
  unsigned long pid = 0, error = 0;
  unsigned long long time = 0;
  int used = 0;
  if (swscanf_s(fields, L"%lc %lu %lu %llu%n", &variant, 1u, &pid, &error,
                &time, &used) != 4 ||
      variant == 0 || wcschr(L"abcr", variant) == nullptr) {
    return false;
  }
  for (const wchar_t *tail = fields + used; *tail != L'\0'; ++tail) {
    if (*tail != L' ') {
      return false;
    }
  }
  out = StubLine{variant, pid, error, time};
  return true;
}

namespace {

// What NtQueryInformationProcess(ProcessCommandLineInformation) returns: a
// UNICODE_STRING whose buffer follows it.
struct CommandLineString {
  USHORT length; // bytes
  USHORT maximum_length;
  PWSTR buffer;
};

using QueryInformationProcess = LONG(NTAPI *)(HANDLE, ULONG, PVOID, ULONG,
                                              PULONG);

bool too_small(LONG status) noexcept {
  return status == static_cast<LONG>(0xC0000004) || // info length mismatch
         status == static_cast<LONG>(0xC0000023) || // buffer too small
         status == static_cast<LONG>(0x80000005);   // buffer overflow
}

} // namespace

// Information class 60 is undocumented, and Microsoft's page for
// NtQueryInformationProcess warns the function may change, so it is resolved
// at run time. As System Informer's PhGetProcessCommandLine does
// (winsiderss/systeminformer@aed25f60, phlib/nativeprocess.c L1913-1973):
// the limited query right suffices, and the size is retried on a length
// mismatch. As Chromium's cleaner does (108.0.5359.1, chrome/chrome_cleaner/
// engines/broker/scanner_sandbox_interface.cc L75-163): a null buffer, an odd
// length or one past the returned data is rejected. No PEB fallback: Windows
// 11 only.
long read_command_line(HANDLE process, wchar_t *out, size_t capacity) noexcept {
  static const auto query = reinterpret_cast<QueryInformationProcess>(
      reinterpret_cast<void *>(GetProcAddress(GetModuleHandleW(L"ntdll.dll"),
                                              "NtQueryInformationProcess")));
  if (query == nullptr || out == nullptr || capacity == 0) {
    return -1;
  }
  ULONG size = 1024;
  std::unique_ptr<BYTE[]> data;
  LONG status = -1;
  for (int attempt = 0; attempt < 3; ++attempt) {
    data.reset(new (std::nothrow) BYTE[size]);
    if (!data) {
      return -1;
    }
    ULONG needed = 0;
    status = query(process, 60, data.get(), size, &needed);
    if (!too_small(status) || needed <= size) {
      break;
    }
    size = needed;
  }
  if (status < 0) {
    return status;
  }
  const auto *text = reinterpret_cast<const CommandLineString *>(data.get());
  const BYTE *begin = reinterpret_cast<const BYTE *>(text->buffer);
  const size_t chars = text->length / 2u;
  if (text->buffer == nullptr || text->length % 2 != 0 || begin < data.get() ||
      begin + text->length > data.get() + size || chars + 1 > capacity) {
    return -1;
  }
  wmemcpy(out, text->buffer, chars);
  out[chars] = L'\0';
  return 0;
}

} // namespace garim::spike
