// SPDX-License-Identifier: GPL-3.0-or-later
//
// A test writer of the frames section of ADR-0021: a fake section in memory
// for frame_reader's tests, and real named sections under per-process test
// names, created with the host's descriptor (garim-vcam objects.rs,
// frames_sddl) or another one. It writes a frame in the host's order
// (garim-vcam writer.rs): the odd sequence, a fence, the pixels and the
// stamp, the even sequence, then the published value. The picture is the
// test host's pattern (probe/sink.h), which the sink reads back.
#pragma once

#include "com_util.h"
#include "garim_transport.h"
#include "sink.h"

#include <windows.h>

#include <sddl.h>

#include <cstdint>
#include <cstdio>
#include <cstring>
#include <memory>
#include <string>

namespace garim::test {

inline size_t slot_offset(uint32_t published) {
  return GARIM_FRAMES_HEADER_SIZE +
         static_cast<size_t>((published / 2) % GARIM_SLOT_COUNT) *
             GARIM_SLOT_SIZE;
}

inline void store32(uint8_t *view, size_t offset, uint32_t value) {
  InterlockedExchange(reinterpret_cast<volatile LONG *>(view + offset),
                      static_cast<LONG>(value));
}

inline uint32_t load32(const uint8_t *view, size_t offset) {
  uint32_t value;
  std::memcpy(&value, view + offset, sizeof(value));
  return value;
}

// The header with state `state`, every identity word before the magic, as
// the host stores it.
inline void write_header(uint8_t *view, uint32_t state) {
  store32(view, GARIM_FRAMES_OFFSET_LAYOUT_VERSION, GARIM_LAYOUT_VERSION);
  store32(view, GARIM_FRAMES_OFFSET_HEADER_SIZE, GARIM_FRAMES_HEADER_SIZE);
  store32(view, GARIM_FRAMES_OFFSET_SLOT_COUNT, GARIM_SLOT_COUNT);
  store32(view, GARIM_FRAMES_OFFSET_SLOT_SIZE, GARIM_SLOT_SIZE);
  store32(view, GARIM_FRAMES_OFFSET_SLOT_HEADER_SIZE, GARIM_SLOT_HEADER_SIZE);
  store32(view, GARIM_FRAMES_OFFSET_WIDTH, GARIM_WIDTH);
  store32(view, GARIM_FRAMES_OFFSET_HEIGHT, GARIM_HEIGHT);
  store32(view, GARIM_FRAMES_OFFSET_ROW_STRIDE, GARIM_ROW_STRIDE);
  store32(view, GARIM_FRAMES_OFFSET_PIXEL_FORMAT, GARIM_PIXEL_FORMAT_BGRA);
  store32(view, GARIM_FRAMES_OFFSET_HOST_STATE, state);
  store32(view, GARIM_FRAMES_OFFSET_MAGIC, GARIM_FRAMES_MAGIC);
}

inline void set_state(uint8_t *view, uint32_t state) {
  store32(view, GARIM_FRAMES_OFFSET_HOST_STATE, state);
}

// Every pixel `bgra`.
inline void fill_bgra(uint8_t *pixels, const uint8_t (&bgra)[4]) {
  for (size_t i = 0; i < static_cast<size_t>(GARIM_WIDTH) * GARIM_HEIGHT; ++i) {
    std::memcpy(pixels + 4 * i, bgra, 4);
  }
}

// The test host's pattern with `index`.
inline void draw_pattern(uint8_t *pixels, uint16_t index) {
  fill_bgra(pixels, probe::kPatternBgra);
  for (int bit = 0; bit < probe::kPatternBits; ++bit) {
    const uint8_t value = (index & (0x8000 >> bit)) != 0 ? 0xFF : 0x00;
    for (int y = 0; y < probe::kPatternBlock; ++y) {
      uint8_t *row = pixels + static_cast<size_t>(y) * GARIM_ROW_STRIDE +
                     static_cast<size_t>(bit) * probe::kPatternBlock * 4;
      for (int x = 0; x < probe::kPatternBlock; ++x) {
        row[4 * x] = value;
        row[4 * x + 1] = value;
        row[4 * x + 2] = value;
        row[4 * x + 3] = 0xFF;
      }
    }
  }
}

// The host's next write after `published`: returns the new published value.
// `draw` fills the slot's pixels; `before_even` runs after the pixels and
// the stamp, before the even sequence (a writer caught mid-frame).
template <typename Draw, typename BeforeEven>
uint32_t write_frame_with(uint8_t *view, uint32_t published, uint64_t stamp,
                          Draw draw, BeforeEven before_even) {
  const uint32_t written = published + 2;
  const size_t slot = slot_offset(written);
  store32(view, slot + GARIM_SLOT_OFFSET_SEQUENCE, written - 1);
  MemoryBarrier();
  draw(view + slot + GARIM_SLOT_HEADER_SIZE);
  std::memcpy(view + slot + GARIM_SLOT_OFFSET_STAMP, &stamp, sizeof(stamp));
  before_even();
  store32(view, slot + GARIM_SLOT_OFFSET_SEQUENCE, written);
  store32(view, GARIM_FRAMES_OFFSET_PUBLISHED, written);
  return written;
}

inline uint32_t write_frame(uint8_t *view, uint32_t published, uint64_t stamp,
                            uint16_t index) {
  return write_frame_with(
      view, published, stamp,
      [index](uint8_t *pixels) { draw_pattern(pixels, index); }, [] {});
}

// A frames section in memory, zero-filled, 8-byte aligned.
struct FakeSection {
  std::unique_ptr<uint64_t[]> words{
      new uint64_t[GARIM_FRAMES_SECTION_SIZE / 8]()};
  uint8_t *bytes() { return reinterpret_cast<uint8_t *>(words.get()); }
};

// The effective token's user as an SID string (S-1-5-...).
inline std::wstring user_sid_text() {
  HANDLE raw = nullptr;
  if (!OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, TRUE, &raw) &&
      !OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw)) {
    return L"";
  }
  UniqueHandle token(raw);
  alignas(void *) BYTE buffer[sizeof(TOKEN_USER) + SECURITY_MAX_SID_SIZE];
  DWORD needed = 0;
  wchar_t *text = nullptr;
  if (!GetTokenInformation(token.get(), TokenUser, buffer, sizeof(buffer),
                           &needed) ||
      !ConvertSidToStringSidW(reinterpret_cast<TOKEN_USER *>(buffer)->User.Sid,
                              &text)) {
    return L"";
  }
  std::wstring sid(text);
  LocalFree(text);
  return sid;
}

// garim-vcam's frames_sddl for `owner`, with `label` as the SACL ("" for
// none).
inline std::wstring frames_sddl(const std::wstring &owner,
                                const std::wstring &label) {
  const std::wstring user = user_sid_text();
  return L"O:" + owner + L"D:P(A;;0x00020005;;;" + user +
         L")(A;;0x00020005;;;SY)(A;;0x00020005;;;OW)" + label;
}

inline std::wstring host_sddl() {
  return frames_sddl(user_sid_text(), L"S:(ML;;NW;;;ME)");
}

// A name of its own for each test section of this process.
inline std::wstring test_name(const wchar_t *tag) {
  wchar_t name[128];
  swprintf_s(name, L"%ls.test-%lu-%ls", GARIM_FRAMES_NAME,
             GetCurrentProcessId(), tag);
  return name;
}

// A named section created with `sddl`, mapped for writing through the
// creating handle, as the host does. `ok` false when the creation failed
// (`error` then holds GetLastError).
struct NamedSection {
  UniqueHandle handle;
  uint8_t *view = nullptr;
  bool ok = false;
  DWORD error = 0;

  NamedSection(const std::wstring &name, const std::wstring &sddl,
               uint64_t size = GARIM_FRAMES_SECTION_SIZE) {
    PSECURITY_DESCRIPTOR descriptor = nullptr;
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.c_str(), SDDL_REVISION_1, &descriptor, nullptr)) {
      error = GetLastError();
      return;
    }
    SECURITY_ATTRIBUTES attributes{sizeof(attributes), descriptor, FALSE};
    handle.reset(CreateFileMappingW(INVALID_HANDLE_VALUE, &attributes,
                                    PAGE_READWRITE,
                                    static_cast<DWORD>(size >> 32),
                                    static_cast<DWORD>(size), name.c_str()));
    error = GetLastError();
    LocalFree(descriptor);
    if (!handle || error == ERROR_ALREADY_EXISTS) {
      return;
    }
    view = static_cast<uint8_t *>(
        MapViewOfFile(handle.get(), FILE_MAP_WRITE, 0, 0, 0));
    ok = view != nullptr;
  }
  NamedSection(const NamedSection &) = delete;
  NamedSection &operator=(const NamedSection &) = delete;
  ~NamedSection() { close(); }
  void close() {
    if (view != nullptr) {
      UnmapViewOfFile(view);
      view = nullptr;
    }
    handle.reset();
  }
};

// garim-vcam's readers_sddl and wake_sddl (objects.rs) for `owner`, with
// `label` as the SACL.
inline std::wstring readers_sddl(const std::wstring &owner,
                                 const std::wstring &label) {
  const std::wstring user = user_sid_text();
  return L"O:" + owner + L"D:P(A;;0x00020007;;;" + user +
         L")(A;;0x00020007;;;SY)(A;;0x00020007;;;OW)" + label;
}

inline std::wstring wake_sddl(const std::wstring &owner,
                              const std::wstring &label) {
  const std::wstring user = user_sid_text();
  return L"O:" + owner + L"D:P(A;;0x00020002;;;" + user +
         L")(A;;0x00020002;;;SY)(A;;0x00020002;;;OW)" + label;
}

// The readers header as the host stores it (garim-vcam readers.rs,
// init_table): every identity word, then the magic; the beat left alone.
inline void write_readers_header(uint8_t *view) {
  store32(view, GARIM_READERS_OFFSET_LAYOUT_VERSION, GARIM_LAYOUT_VERSION);
  store32(view, GARIM_READERS_OFFSET_HEADER_SIZE, GARIM_READERS_HEADER_SIZE);
  store32(view, GARIM_READERS_OFFSET_RECORD_COUNT, GARIM_RECORD_COUNT);
  store32(view, GARIM_READERS_OFFSET_RECORD_SIZE, GARIM_RECORD_SIZE);
  store32(view, GARIM_READERS_OFFSET_MAGIC, GARIM_READERS_MAGIC);
}

// A named auto-reset event created with `sddl`, as the host creates Wake.
struct NamedEvent {
  UniqueHandle handle;
  bool ok = false;
  NamedEvent(const std::wstring &name, const std::wstring &sddl) {
    PSECURITY_DESCRIPTOR descriptor = nullptr;
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.c_str(), SDDL_REVISION_1, &descriptor, nullptr)) {
      return;
    }
    SECURITY_ATTRIBUTES attributes{sizeof(attributes), descriptor, FALSE};
    handle.reset(CreateEventW(&attributes, FALSE, FALSE, name.c_str()));
    ok = handle && GetLastError() != ERROR_ALREADY_EXISTS;
    LocalFree(descriptor);
  }
  // Whether the event is set; consumes it, as the host's wait does.
  bool was_set() const {
    return WaitForSingleObject(handle.get(), 0) == WAIT_OBJECT_0;
  }
};

// Whether a section of that name could be created anew now: no handle to
// the old one is held anywhere. The new one is closed again.
inline bool name_is_free(const std::wstring &name) {
  UniqueHandle fresh(CreateFileMappingW(INVALID_HANDLE_VALUE, nullptr,
                                        PAGE_READWRITE, 0, 4096, name.c_str()));
  return fresh && GetLastError() != ERROR_ALREADY_EXISTS;
}

// GARIM_TEST_LEVELS=optional lets a test that needs an elevated token pass
// where the process is not elevated; otherwise it fails loudly.
inline bool levels_optional() {
  char value[16] = {};
  size_t length = 0;
  return getenv_s(&length, value, "GARIM_TEST_LEVELS") == 0 &&
         std::strcmp(value, "optional") == 0;
}

} // namespace garim::test
