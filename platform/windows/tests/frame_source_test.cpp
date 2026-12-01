// SPDX-License-Identifier: GPL-3.0-or-later
//
// The filter's hold on real named sections (ADR-0021), created under this
// process's own test names with the host's descriptor or a stranger's: whom
// it trusts, what it maps, when it lets go and opens again. The clock is
// the test's own, so stamps are judged without waiting.

#include "check.h"
#include "convert.h"
#include "frame_source.h"
#include "garim_transport.h"
#include "section_check.h"
#include "test_section.h"

#include <sddl.h>

#include <cstdio>
#include <string>
#include <vector>

using namespace garim;
using garim::test::NamedSection;

namespace {

constexpr uint64_t kFrequency = 1000000;

// Stamps for sections the source refuses before it reads a frame.
constexpr uint64_t kAnyStamp = 1000000000;

struct FakeClock {
  uint64_t now = kAnyStamp;
  Clock clock{read, this, kFrequency};
  static uint64_t read(void *self) {
    return static_cast<FakeClock *>(self)->now;
  }
};

// A host in the test: its section under `name`, header running, and the
// frames it publishes.
struct Host {
  NamedSection section;
  uint32_t published = 0;
  Host(const std::wstring &name, const std::wstring &sddl = test::host_sddl())
      : section(name, sddl) {
    if (section.ok) {
      test::write_header(section.view, GARIM_HOST_RUNNING);
    }
  }
  void publish(uint64_t stamp) {
    published = test::write_frame(section.view, published, stamp, 9);
  }
};

struct Sample {
  std::vector<uint8_t> bytes =
      std::vector<uint8_t>(info(Format::I420).image_size, 0xA5);
  uint8_t *data() { return bytes.data(); }
  bool is_neutral() const {
    std::vector<uint8_t> neutral(bytes.size());
    fill_neutral(Format::I420, neutral.data());
    return bytes == neutral;
  }
};

const uint8_t *map_nothing(HANDLE) { return nullptr; }

void a_section_written_by_the_layout_is_read() {
  const std::wstring name = test::test_name(L"read");
  Host host(name);
  CHECK(host.section.ok);
  FakeClock clock;
  host.publish(clock.now);
  FrameSource source(name.c_str(), clock.clock);
  ReaderState state;
  Sample sample;
  CHECK(source.fill(Format::I420, sample.data(), state) ==
        Delivered::HostFrame);
  CHECK(!sample.is_neutral());
  CHECK(source.counters().opened == 1 && source.counters().holding);
}

void an_absent_name_gives_the_placeholder() {
  FakeClock clock;
  FrameSource source(test::test_name(L"absent").c_str(), clock.clock);
  ReaderState state;
  Sample sample;
  CHECK(source.fill(Format::I420, sample.data(), state) ==
        Delivered::NotRunning);
  CHECK(sample.is_neutral());
  CHECK(source.counters().opened == 0 && !source.counters().holding);
}

// Refused for its descriptor, with the placeholder and nothing held.
void check_refused(const std::wstring &name, const wchar_t *what) {
  FakeClock clock;
  FrameSource source(name.c_str(), clock.clock);
  ReaderState state;
  Sample sample;
  const Delivered got = source.fill(Format::I420, sample.data(), state);
  const FrameSource::Counters counters = source.counters();
  if (counters.refused_trust != 1) {
    std::printf("  %ls was not refused for its descriptor\n", what);
  }
  CHECK(got == Delivered::NotRunning && sample.is_neutral());
  CHECK(counters.refused_trust == 1 && counters.opened == 0 &&
        !counters.holding);
}

void a_section_owned_by_someone_else_or_labelled_low_is_refused() {
  const std::wstring user = test::user_sid_text();
  const std::wstring owned = test::test_name(L"owned");
  Host administrators(owned, test::frames_sddl(L"BA", L"S:(ML;;NW;;;ME)"));
  if (administrators.section.ok) {
    administrators.publish(kAnyStamp);
    check_refused(owned, L"a section owned by Administrators");
  } else if (test::levels_optional()) {
    std::printf("  skipped: not elevated (a section owned by Administrators "
                "cannot be made, error %lu)\n",
                administrators.section.error);
  } else {
    std::printf("  cannot create a section owned by Administrators (error "
                "%lu): run elevated, or set GARIM_TEST_LEVELS=optional\n",
                administrators.section.error);
    CHECK(administrators.section.ok);
  }
  const std::wstring low = test::test_name(L"low");
  Host labelled_low(low, test::frames_sddl(user, L"S:(ML;;NW;;;LW)"));
  CHECK(labelled_low.section.ok);
  labelled_low.publish(kAnyStamp);
  check_refused(low, L"a section labelled low");
}

void a_section_without_a_label_is_refused() {
  const std::wstring name = test::test_name(L"unlabelled");
  Host host(name, test::frames_sddl(test::user_sid_text(), L""));
  CHECK(host.section.ok);
  host.publish(kAnyStamp);
  check_refused(name, L"a section without a label");
}

void a_section_labelled_inherit_only_is_refused() {
  const std::wstring name = test::test_name(L"inherit-only");
  Host host(name,
            test::frames_sddl(test::user_sid_text(), L"S:(ML;IO;NW;;;ME)"));
  CHECK(host.section.ok);
  host.publish(kAnyStamp);
  check_refused(name, L"a section labelled inherit-only");
}

// The descriptor of an SDDL string, freed on destruction.
struct Descriptor {
  PSECURITY_DESCRIPTOR value = nullptr;
  explicit Descriptor(const wchar_t *sddl) {
    ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, SDDL_REVISION_1,
                                                         &value, nullptr);
  }
  ~Descriptor() { LocalFree(value); }
  PSID owner() const {
    PSID sid = nullptr;
    BOOL defaulted = FALSE;
    GetSecurityDescriptorOwner(value, &sid, &defaulted);
    return sid;
  }
  const ACL *sacl() const {
    PACL acl = nullptr;
    BOOL present = FALSE;
    BOOL defaulted = FALSE;
    GetSecurityDescriptorSacl(value, &present, &acl, &defaulted);
    return present ? acl : nullptr;
  }
};

struct Sid {
  PSID value = nullptr;
  explicit Sid(const wchar_t *text) { ConvertStringSidToSidW(text, &value); }
  ~Sid() { LocalFree(value); }
};

// The owner prints as the alias "BA" in the descriptor's SDDL and as
// S-1-5-32-544 in standard notation: the same SID by value.
void sids_are_compared_by_value() {
  const Descriptor described(L"O:BAS:(ML;;NW;;;ME)");
  const Sid administrators(L"S-1-5-32-544");
  const Sid users(L"S-1-5-32-545");
  CHECK(described.value != nullptr && administrators.value != nullptr);
  CHECK(section_is_trusted(described.owner(), described.sacl(),
                           administrators.value));
  CHECK(!section_is_trusted(described.owner(), described.sacl(), users.value));
}

void the_label_must_be_medium_or_higher_and_apply_to_the_object() {
  const Sid owner(L"S-1-5-32-544");
  const struct {
    const wchar_t *sddl;
    bool trusted;
  } cases[] = {
      {L"O:BAS:(ML;;NW;;;ME)", true},
      {L"O:BAS:(ML;;NW;;;HI)", true},
      {L"O:BAS:(ML;;NW;;;SI)", true},
      {L"O:BAS:(ML;;NW;;;LW)", false},
      {L"O:BAS:(ML;IO;NW;;;ME)", false},
      {L"O:BAS:(ML;ID;NW;;;ME)", false},
      {L"O:BA", false},
      {L"O:BAS:", false},
  };
  for (const auto &c : cases) {
    const Descriptor described(c.sddl);
    CHECK(described.value != nullptr);
    if (section_is_trusted(described.owner(), described.sacl(), owner.value) !=
        c.trusted) {
      std::printf("  %ls: expected %d\n", c.sddl, c.trusted);
      CHECK(false);
    }
  }
}

// An ACL built by hand with one mandatory-label entry for `sid`: `flags`,
// and an AceSize of `declared` bytes, while the whole SID follows in the
// buffer whatever the size says.
struct LabelAcl {
  alignas(DWORD) BYTE buffer[256] = {};
  LabelAcl(PSID sid, BYTE flags, DWORD declared) {
    auto *acl = reinterpret_cast<ACL *>(buffer);
    CHECK(InitializeAcl(acl, sizeof(buffer), ACL_REVISION));
    auto *ace = reinterpret_cast<SYSTEM_MANDATORY_LABEL_ACE *>(acl + 1);
    ace->Header.AceType = SYSTEM_MANDATORY_LABEL_ACE_TYPE;
    ace->Header.AceFlags = flags;
    ace->Header.AceSize = static_cast<WORD>(declared);
    ace->Mask = SYSTEM_MANDATORY_LABEL_NO_WRITE_UP;
    CopySid(GetLengthSid(sid), &ace->SidStart, sid);
    acl->AceCount = 1;
  }
  const ACL *acl() const { return reinterpret_cast<const ACL *>(buffer); }
};

constexpr DWORD kSidAt = offsetof(SYSTEM_MANDATORY_LABEL_ACE, SidStart);

// A label entry whose AceSize ends inside its SID, or before the SID's
// first eight bytes: the SID is not read past the entry, and the section is
// not trusted, though the bytes after the entry would make a medium SID.
void a_label_ace_shorter_than_its_sid_is_refused() {
  const Sid owner(L"S-1-5-32-544");
  const Sid medium(L"S-1-16-8192");
  const DWORD whole = kSidAt + GetLengthSid(medium.value);
  CHECK(section_is_trusted(owner.value, LabelAcl(medium.value, 0, whole).acl(),
                           owner.value));
  for (const DWORD declared : {whole - 4, kSidAt + 4}) {
    CHECK(!section_is_trusted(
        owner.value, LabelAcl(medium.value, 0, declared).acl(), owner.value));
  }
}

// An ACL that ends exactly where a guard page begins, holding one label
// entry whose AceSize is the entry's fixed part alone (no SID byte):
// refused without a read past the entry. GetAce returns such an entry (as
// observed); the entry's own size check refuses it. A PAGE_NOACCESS page
// does not show a read: IsValidSid survives the fault and answers false
// (observed with the size check removed), so the page is a PAGE_GUARD
// page, whose guard flag any touch clears, caught or not.
void a_label_ace_ending_before_its_sid_is_not_read_past() {
  SYSTEM_INFO system;
  GetSystemInfo(&system);
  const DWORD page = system.dwPageSize;
  auto *pages = static_cast<BYTE *>(VirtualAlloc(
      nullptr, 2 * page, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE));
  CHECK(pages != nullptr);
  if (pages == nullptr) {
    return;
  }
  DWORD old = 0;
  CHECK(VirtualProtect(pages + page, page, PAGE_READWRITE | PAGE_GUARD, &old));
  const DWORD size = sizeof(ACL) + kSidAt;
  auto *acl = reinterpret_cast<ACL *>(pages + page - size);
  CHECK(InitializeAcl(acl, size, ACL_REVISION));
  auto *ace = reinterpret_cast<ACE_HEADER *>(acl + 1);
  ace->AceType = SYSTEM_MANDATORY_LABEL_ACE_TYPE;
  ace->AceFlags = 0;
  ace->AceSize = static_cast<WORD>(kSidAt);
  acl->AceCount = 1;
  void *entry = nullptr;
  CHECK(GetAce(acl, 0, &entry));
  const Sid owner(L"S-1-5-32-544");
  CHECK(!section_is_trusted(owner.value, acl, owner.value));
  MEMORY_BASIC_INFORMATION guard{};
  CHECK(VirtualQuery(pages + page, &guard, sizeof(guard)) != 0);
  CHECK((guard.Protect & PAGE_GUARD) != 0); // untouched
  VirtualFree(pages, 0, MEM_RELEASE);
}

void the_filter_cannot_map_frames_for_writing() {
  const std::wstring name = test::test_name(L"write");
  Host host(name);
  CHECK(host.section.ok);
  UniqueHandle reader(OpenFileMappingW(kFramesAccess, FALSE, name.c_str()));
  CHECK(static_cast<bool>(reader));
  void *view = MapViewOfFile(reader.get(), FILE_MAP_WRITE, 0, 0, 0);
  CHECK(view == nullptr);
  if (view != nullptr) {
    UnmapViewOfFile(view);
  }
}

void a_section_smaller_than_the_layout_is_refused() {
  const std::wstring name = test::test_name(L"undersized");
  NamedSection undersized(name, test::host_sddl(),
                          GARIM_FRAMES_SECTION_SIZE - 4096);
  CHECK(undersized.ok);
  test::write_header(undersized.view, GARIM_HOST_RUNNING);
  FakeClock clock;
  FrameSource source(name.c_str(), clock.clock);
  ReaderState state;
  Sample sample;
  CHECK(source.fill(Format::I420, sample.data(), state) ==
        Delivered::NotRunning);
  CHECK(sample.is_neutral());
  CHECK(source.counters().refused_map == 1 && !source.counters().holding);
}

void a_view_that_cannot_be_mapped_gives_the_placeholder() {
  const std::wstring name = test::test_name(L"unmappable");
  Host host(name);
  host.publish(kAnyStamp);
  FakeClock clock;
  FrameSource source(name.c_str(), clock.clock, map_nothing);
  ReaderState state;
  Sample sample;
  CHECK(source.fill(Format::I420, sample.data(), state) ==
        Delivered::NotRunning);
  CHECK(sample.is_neutral());
  CHECK(source.counters().refused_map == 1 && !source.counters().holding);
}

void nothing_fresh_closes_the_section_and_a_later_tick_opens_it_again() {
  const std::wstring name = test::test_name(L"reopen");
  FakeClock clock;
  ReaderState state;
  Sample sample;
  {
    Host host(name);
    host.publish(clock.now);
    FrameSource source(name.c_str(), clock.clock);
    CHECK(source.fill(Format::I420, sample.data(), state) ==
          Delivered::HostFrame);
    clock.now += limit_ticks(kFrequency);
    CHECK(source.fill(Format::I420, sample.data(), state) ==
          Delivered::NotRunning);
    CHECK(!source.counters().holding);
    host.publish(clock.now);
    CHECK(source.fill(Format::I420, sample.data(), state) ==
          Delivered::HostFrame);
    CHECK(source.counters().opened == 2);
    // Closed again on staleness, the source holds nothing: once the host
    // lets go, the name is free.
    clock.now += limit_ticks(kFrequency);
    source.fill(Format::I420, sample.data(), state);
    host.section.close();
    CHECK(test::name_is_free(name));
  }
}

// A host that says "stopping" and one that is killed (its handle simply
// closes): either way a new host's section is read at a later tick.
void a_new_hosts_section_is_picked_up_without_the_consumer_doing_anything() {
  const std::wstring name = test::test_name(L"restart");
  FakeClock clock;
  ReaderState state;
  Sample sample;
  FrameSource source(name.c_str(), clock.clock);
  {
    Host first(name);
    first.publish(clock.now);
    CHECK(source.fill(Format::I420, sample.data(), state) ==
          Delivered::HostFrame);
    test::set_state(first.section.view, GARIM_HOST_STOPPING);
    CHECK(source.fill(Format::I420, sample.data(), state) ==
          Delivered::NotRunning);
  }
  {
    Host second(name);
    CHECK(second.section.ok); // nothing of the first one was held
    second.publish(clock.now);
    CHECK(source.fill(Format::I420, sample.data(), state) ==
          Delivered::HostFrame);
    second.section.close(); // killed: no "stopping"
  }
  clock.now += limit_ticks(kFrequency);
  CHECK(source.fill(Format::I420, sample.data(), state) ==
        Delivered::NotRunning);
  CHECK(sample.is_neutral());
  Host third(name);
  CHECK(third.section.ok);
  third.publish(clock.now);
  CHECK(source.fill(Format::I420, sample.data(), state) ==
        Delivered::HostFrame);
  CHECK(source.counters().opened == 3);
}

void a_paused_source_opens_nothing() {
  const std::wstring name = test::test_name(L"paused");
  FakeClock clock;
  Host host(name);
  host.publish(clock.now);
  FrameSource source(name.c_str(), clock.clock);
  ReaderState state;
  Sample sample;
  source.suspend();
  CHECK(source.fill(Format::I420, sample.data(), state) ==
        Delivered::NotRunning);
  CHECK(sample.is_neutral());
  CHECK(source.counters().opened == 0 && !source.counters().holding);
  source.resume();
  CHECK(source.fill(Format::I420, sample.data(), state) ==
        Delivered::HostFrame);
  source.suspend();
  CHECK(!source.counters().holding);
}

// close() lets go at once; unlike suspend() the next tick opens again.
void close_lets_go_and_the_next_tick_opens_again() {
  const std::wstring name = test::test_name(L"close");
  FakeClock clock;
  Host host(name);
  host.publish(clock.now);
  FrameSource source(name.c_str(), clock.clock);
  ReaderState state;
  Sample sample;
  CHECK(source.fill(Format::I420, sample.data(), state) ==
        Delivered::HostFrame);
  source.close();
  CHECK(!source.counters().holding);
  CHECK(source.fill(Format::I420, sample.data(), state) ==
        Delivered::HostFrame);
  CHECK(source.counters().opened == 2);
}

// A name the source cannot hold (null, or longer than it keeps) opens
// nothing: never a truncated name that could be another object's.
void a_null_or_overlong_name_opens_nothing() {
  FakeClock clock;
  const std::wstring longest(200, L'x');
  for (const wchar_t *name :
       {static_cast<const wchar_t *>(nullptr), longest.c_str()}) {
    FrameSource source(name, clock.clock);
    ReaderState state;
    Sample sample;
    CHECK(source.fill(Format::I420, sample.data(), state) ==
          Delivered::NotRunning);
    CHECK(sample.is_neutral() && source.counters().opened == 0);
  }
}

void a_streaming_reader_opens_the_section_once() {
  const std::wstring name = test::test_name(L"once");
  FakeClock clock;
  Host host(name);
  FrameSource source(name.c_str(), clock.clock);
  ReaderState state;
  Sample sample;
  for (int i = 0; i < 10; ++i) {
    clock.now += 33333;
    host.publish(clock.now);
    CHECK(source.fill(Format::I420, sample.data(), state) ==
          Delivered::HostFrame);
  }
  CHECK(source.counters().opened == 1);
}

} // namespace

int main() {
  RUN(a_section_written_by_the_layout_is_read);
  RUN(an_absent_name_gives_the_placeholder);
  RUN(a_section_owned_by_someone_else_or_labelled_low_is_refused);
  RUN(a_section_without_a_label_is_refused);
  RUN(a_section_labelled_inherit_only_is_refused);
  RUN(sids_are_compared_by_value);
  RUN(the_label_must_be_medium_or_higher_and_apply_to_the_object);
  RUN(a_label_ace_shorter_than_its_sid_is_refused);
  RUN(a_label_ace_ending_before_its_sid_is_not_read_past);
  RUN(the_filter_cannot_map_frames_for_writing);
  RUN(a_section_smaller_than_the_layout_is_refused);
  RUN(a_view_that_cannot_be_mapped_gives_the_placeholder);
  RUN(nothing_fresh_closes_the_section_and_a_later_tick_opens_it_again);
  RUN(a_new_hosts_section_is_picked_up_without_the_consumer_doing_anything);
  RUN(a_paused_source_opens_nothing);
  RUN(close_lets_go_and_the_next_tick_opens_again);
  RUN(a_null_or_overlong_name_opens_nothing);
  RUN(a_streaming_reader_opens_the_section_once);
  return TEST_EXIT_CODE();
}
