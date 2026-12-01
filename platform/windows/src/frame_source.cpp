// SPDX-License-Identifier: GPL-3.0-or-later

#include "frame_source.h"

#include "convert.h"
#include "section_check.h"

#include <aclapi.h>

#include <cstddef>
#include <cwchar>

namespace garim {

namespace {

uint64_t qpc_now(void *) noexcept {
  LARGE_INTEGER now;
  QueryPerformanceCounter(&now);
  return static_cast<uint64_t>(now.QuadPart);
}

uint64_t qpc_frequency() noexcept {
  LARGE_INTEGER frequency;
  QueryPerformanceFrequency(&frequency);
  return static_cast<uint64_t>(frequency.QuadPart);
}

const uint8_t *map_for_reading(HANDLE section) noexcept {
  return static_cast<const uint8_t *>(
      MapViewOfFile(section, FILE_MAP_READ, 0, 0,
                    static_cast<SIZE_T>(GARIM_FRAMES_SECTION_SIZE)));
}

// Memory the system allocated with LocalAlloc, freed on destruction.
struct LocalMemory {
  PSECURITY_DESCRIPTOR descriptor = nullptr;
  LocalMemory() noexcept = default;
  LocalMemory(const LocalMemory &) = delete;
  LocalMemory &operator=(const LocalMemory &) = delete;
  ~LocalMemory() {
    if (descriptor != nullptr) {
      LocalFree(descriptor);
    }
  }
};

// The SID is read only inside the entry: its fixed part (eight bytes)
// before IsValidSid looks at it, its whole length after. Without the first
// check the answer is the same (the second refuses) but IsValidSid reads
// past the entry; no test can see that read, so review keeps it.
bool is_medium_or_higher_label(const ACE_HEADER *ace) noexcept {
  constexpr size_t kSidAt = offsetof(SYSTEM_MANDATORY_LABEL_ACE, SidStart);
  if (ace->AceSize < kSidAt + 8) {
    return false;
  }
  const auto *label = reinterpret_cast<const SYSTEM_MANDATORY_LABEL_ACE *>(ace);
  PSID sid = const_cast<DWORD *>(&label->SidStart);
  const SID_IDENTIFIER_AUTHORITY mandatory = SECURITY_MANDATORY_LABEL_AUTHORITY;
  if (!IsValidSid(sid) || GetLengthSid(sid) > ace->AceSize - kSidAt ||
      memcmp(GetSidIdentifierAuthority(sid), &mandatory, sizeof(mandatory)) !=
          0 ||
      *GetSidSubAuthorityCount(sid) != 1) {
    return false;
  }
  return *GetSidSubAuthority(sid, 0) >= SECURITY_MANDATORY_MEDIUM_RID;
}

// The effective token's user (the thread's when it impersonates, else the
// process's), as the host takes it, copied into `sid`.
bool effective_user(BYTE (&sid)[SECURITY_MAX_SID_SIZE]) noexcept {
  HANDLE raw = nullptr;
  if (!OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, TRUE, &raw)) {
    if (GetLastError() != ERROR_NO_TOKEN ||
        !OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw)) {
      return false;
    }
  }
  UniqueHandle token(raw);
  alignas(void *) BYTE buffer[sizeof(TOKEN_USER) + SECURITY_MAX_SID_SIZE];
  DWORD needed = 0;
  if (!GetTokenInformation(token.get(), TokenUser, buffer, sizeof(buffer),
                           &needed)) {
    return false;
  }
  const auto *user = reinterpret_cast<const TOKEN_USER *>(buffer);
  return CopySid(sizeof(sid), sid, user->User.Sid) != FALSE;
}

} // namespace

bool section_is_trusted(PSID owner, const ACL *sacl, PSID user) noexcept {
  if (owner == nullptr || user == nullptr || !IsValidSid(owner) ||
      !IsValidSid(user) || !EqualSid(owner, user) || sacl == nullptr) {
    return false;
  }
  // The first label entry that applies to the object itself decides, as
  // the system's integrity check takes one label per object.
  for (DWORD i = 0; i < sacl->AceCount; ++i) {
    void *entry = nullptr;
    if (!GetAce(const_cast<ACL *>(sacl), i, &entry)) {
      return false;
    }
    const auto *ace = static_cast<const ACE_HEADER *>(entry);
    if (ace->AceType != SYSTEM_MANDATORY_LABEL_ACE_TYPE ||
        (ace->AceFlags & INHERIT_ONLY_ACE) != 0) {
      continue;
    }
    return (ace->AceFlags & INHERITED_ACE) == 0 &&
           is_medium_or_higher_label(ace);
  }
  return false;
}

FrameSource::FrameSource(const wchar_t *name) noexcept
    : FrameSource(name, Clock{qpc_now, nullptr, qpc_frequency()},
                  map_for_reading) {}

FrameSource::FrameSource(const wchar_t *name, const Clock &clock,
                         MapView map) noexcept
    : clock_(clock), map_(map != nullptr ? map : map_for_reading),
      allowance_ticks_(clock.frequency / 1000 * kStartAllowanceMs +
                       clock.frequency % 1000 * kStartAllowanceMs / 1000) {
  // A name it cannot keep whole stays empty and opens nothing: a truncated
  // name could be another object's.
  if (name != nullptr && wcslen(name) < _countof(name_)) {
    wcscpy_s(name_, name);
  }
}

FrameSource::~FrameSource() { close_locked(); }

Delivered FrameSource::fill(Format format, uint8_t *dst,
                            ReaderState &state) noexcept {
  ExclusiveLock lock(lock_);
  if (suspended_ || (view_ == nullptr && !open_locked())) {
    fill_neutral(format, dst);
    return absent_tick(state, clock_, allowance_ticks_);
  }
  const TickResult result =
      read_tick(view_, format, dst, state, clock_, allowance_ticks_);
  if (!result.keep_open) {
    close_locked();
  }
  return result.delivered;
}

void FrameSource::suspend() noexcept {
  ExclusiveLock lock(lock_);
  suspended_ = true;
  close_locked();
}

void FrameSource::resume() noexcept {
  ExclusiveLock lock(lock_);
  suspended_ = false;
}

void FrameSource::close() noexcept {
  ExclusiveLock lock(lock_);
  close_locked();
}

FrameSource::Counters FrameSource::counters() const noexcept {
  ExclusiveLock lock(lock_);
  Counters copy = counters_;
  copy.holding = view_ != nullptr;
  return copy;
}

// Under the lock. The handle names one object, so what was checked is what
// is mapped: no window between the check and the map.
bool FrameSource::open_locked() noexcept {
  if (name_[0] == L'\0') {
    return false;
  }
  UniqueHandle section(OpenFileMappingW(kFramesAccess, FALSE, name_));
  if (!section) {
    return false; // absent, or not ours to open
  }
  if (!has_user_) {
    has_user_ = effective_user(user_);
  }
  PSID owner = nullptr;
  PACL sacl = nullptr;
  LocalMemory descriptor;
  if (!has_user_ ||
      GetSecurityInfo(section.get(), SE_KERNEL_OBJECT,
                      OWNER_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION,
                      &owner, nullptr, nullptr, &sacl,
                      &descriptor.descriptor) != ERROR_SUCCESS ||
      !section_is_trusted(owner, sacl, user_)) {
    ++counters_.refused_trust;
    return false;
  }
  const uint8_t *view = map_(section.get());
  if (view == nullptr) {
    ++counters_.refused_map;
    return false;
  }
  if (check_frames_header(view, GARIM_FRAMES_HEADER_SIZE,
                          GARIM_FRAMES_SECTION_SIZE) != HeaderVerdict::Accept) {
    UnmapViewOfFile(view);
    ++counters_.refused_header;
    return false;
  }
  section_.reset(section.release());
  view_ = view;
  ++counters_.opened;
  return true;
}

void FrameSource::close_locked() noexcept {
  if (view_ != nullptr) {
    UnmapViewOfFile(view_);
    view_ = nullptr;
  }
  section_.reset();
}

} // namespace garim
