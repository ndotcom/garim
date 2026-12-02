// SPDX-License-Identifier: GPL-3.0-or-later
//
// The filter's hold on real named objects (ADR-0021), created under this
// process's own test names with the host's descriptors or a stranger's: whom
// it trusts, what it maps, when it lets go and opens again, and its record
// in the readers table. The clock is the test's own, so stamps and the
// host's beat are judged without waiting.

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
  source.resume(0);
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
  source.close(0);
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

// --- The record in the readers table ------------------------------------

constexpr uint64_t kPeriod = kFrequency / 1000 * GARIM_HOST_BEAT_PERIOD_MS;
constexpr uint64_t kBeatTimeout =
    kFrequency / 1000 * GARIM_HOST_BEAT_TIMEOUT_MS;

std::wstring medium_label() { return L"S:(ML;;NW;;;ME)"; }

// The three names of one test.
struct Names {
  std::wstring frames, readers, wake;
  explicit Names(const std::wstring &tag)
      : frames(test::test_name((L"f-" + tag).c_str())),
        readers(test::test_name((L"r-" + tag).c_str())),
        wake(test::test_name((L"w-" + tag).c_str())) {}
};

// The host's readers table and wake event, made as the host makes them
// (or with the descriptors given).
struct Table {
  NamedSection section;
  test::NamedEvent wake;
  Table(const Names &names,
        const std::wstring &table_sddl =
            test::readers_sddl(test::user_sid_text(), medium_label()),
        const std::wstring &wake_sddl = test::wake_sddl(test::user_sid_text(),
                                                        medium_label()))
      : section(names.readers, table_sddl, GARIM_READERS_SECTION_SIZE),
        wake(names.wake, wake_sddl) {
    if (section.ok) {
      test::write_readers_header(section.view);
    }
  }
  static size_t record_at(uint32_t i) {
    return GARIM_READERS_HEADER_SIZE + size_t{i} * GARIM_RECORD_SIZE;
  }
  uint32_t token(uint32_t i) const {
    return test::load32(section.view, record_at(i) + GARIM_RECORD_OFFSET_TOKEN);
  }
  uint32_t heartbeat(uint32_t i) const {
    return test::load32(section.view,
                        record_at(i) + GARIM_RECORD_OFFSET_HEARTBEAT);
  }
  uint32_t claimed() const {
    uint32_t n = 0;
    for (uint32_t i = 0; i < GARIM_RECORD_COUNT; ++i) {
      n += token(i) != 0 ? 1 : 0;
    }
    return n;
  }
  void beat() {
    InterlockedIncrement(reinterpret_cast<volatile LONG *>(
        section.view + GARIM_READERS_OFFSET_HOST_BEAT));
  }
};

// A source over the three names, on the test's clock.
struct Reader {
  FakeClock clock;
  FrameSource source;
  explicit Reader(const Names &names, FrameSource::OpenTable open = nullptr)
      : source(names.frames.c_str(), names.readers.c_str(), names.wake.c_str(),
               clock.clock, nullptr, open) {}
  // Advances the clock by `ticks` and beats run 0.
  void beat_after(uint64_t ticks) {
    clock.now += ticks;
    source.beat(0);
  }
};

void the_filter_opens_wake_with_modify_state_and_read_control_and_sets_it() {
  const Names names(L"wake");
  Table table(names);
  CHECK(table.section.ok && table.wake.ok);
  Reader reader(names);
  reader.source.beat(0);
  const FrameSource::Counters c = reader.source.counters();
  CHECK(c.wake_opened == 1 && c.wake_held && c.wake_set == 1);
  CHECK(table.wake.was_set());
  CHECK(c.counted && c.table_held && table.claimed() == 1);
  // A plain count sets nothing.
  table.beat();
  reader.beat_after(kPeriod);
  CHECK(!table.wake.was_set() && table.heartbeat(0) == 1);
}

void check_table_refused(const Names &names, const wchar_t *what) {
  Host host(names.frames);
  FakeClock clock;
  host.publish(clock.now);
  FrameSource source(names.frames.c_str(), names.readers.c_str(),
                     names.wake.c_str(), clock.clock, nullptr, nullptr);
  source.beat(0);
  const FrameSource::Counters c = source.counters();
  if (c.table_refused != 1) {
    std::printf("  %ls was not refused\n", what);
  }
  CHECK(c.table_refused == 1 && !c.table_held && !c.counted && c.wake_set == 0);
  ReaderState state;
  Sample sample;
  CHECK(source.fill(Format::I420, sample.data(), state) ==
        Delivered::HostFrame);
}

void readers_owned_by_someone_else_or_labelled_low_is_refused_and_frames_still_read() {
  const std::wstring user = test::user_sid_text();
  const Names low(L"table-low");
  Table labelled_low(low, test::readers_sddl(user, L"S:(ML;;NW;;;LW)"));
  CHECK(labelled_low.section.ok);
  check_table_refused(low, L"a table labelled low");
  CHECK(labelled_low.claimed() == 0);
  const Names owned(L"table-owned");
  Table administrators(owned, test::readers_sddl(L"BA", medium_label()));
  if (administrators.section.ok) {
    check_table_refused(owned, L"a table owned by Administrators");
    CHECK(administrators.claimed() == 0);
  } else if (test::levels_optional()) {
    std::printf("  skipped: not elevated (a table owned by Administrators "
                "cannot be made, error %lu)\n",
                administrators.section.error);
  } else {
    std::printf("  cannot create a table owned by Administrators (error %lu): "
                "run elevated, or set GARIM_TEST_LEVELS=optional\n",
                administrators.section.error);
    CHECK(administrators.section.ok);
  }
  // A wake event labelled low is not set; the table is still counted.
  const Names wake_low(L"wake-low");
  Table event_low(wake_low, test::readers_sddl(user, medium_label()),
                  test::wake_sddl(user, L"S:(ML;;NW;;;LW)"));
  Reader reader(wake_low);
  reader.source.beat(0);
  const FrameSource::Counters c = reader.source.counters();
  CHECK(c.counted && !c.wake_held && c.wake_set == 0);
  CHECK(c.wake_refused == 1);
  CHECK(!event_low.wake.was_set());
  // A wake event owned by Administrators: the same.
  const Names wake_owned(L"wake-owned");
  Table event_owned(wake_owned, test::readers_sddl(user, medium_label()),
                    test::wake_sddl(L"BA", medium_label()));
  if (event_owned.wake.ok) {
    Reader other(wake_owned);
    other.source.beat(0);
    const FrameSource::Counters o = other.source.counters();
    CHECK(o.counted && !o.wake_held && o.wake_set == 0 && o.wake_refused == 1);
    CHECK(!event_owned.wake.was_set());
  } else if (test::levels_optional()) {
    std::printf("  skipped: not elevated (a wake event owned by "
                "Administrators cannot be made)\n");
  } else {
    std::printf("  cannot create a wake event owned by Administrators: run "
                "elevated, or set GARIM_TEST_LEVELS=optional\n");
    CHECK(event_owned.wake.ok);
  }
}

// A Wake that cannot be opened or trusted is tried at most once a beat
// period while the table is held, not on every beat.
void wake_opens_are_paced_while_wake_is_refused() {
  const Names names(L"wake-paced");
  Table table(names, test::readers_sddl(test::user_sid_text(), medium_label()),
              test::wake_sddl(test::user_sid_text(), L"S:(ML;;NW;;;LW)"));
  Reader reader(names);
  reader.source.beat(0);
  for (int i = 0; i < 9; ++i) {
    reader.beat_after(kPeriod / 20);
  }
  CHECK(reader.source.counters().wake_refused == 1);
  reader.beat_after(kPeriod);
  CHECK(reader.source.counters().wake_refused == 2);
  CHECK(reader.source.counters().counted && table.claimed() == 1);
}

void readers_of_another_layout_is_refused_by_the_source() {
  const Names names(L"table-layout");
  Table table(names);
  test::store32(table.section.view, GARIM_READERS_OFFSET_LAYOUT_VERSION, 1);
  Reader reader(names);
  reader.source.beat(0);
  CHECK(reader.source.counters().table_refused == 1);
  CHECK(table.claimed() == 0);
}

uint32_t g_refused_opens = 0;
HANDLE refuse_open(const wchar_t *) {
  ++g_refused_opens;
  SetLastError(ERROR_ACCESS_DENIED);
  return nullptr;
}

// The real low-integrity reader is not shown here (as for Frames, a test
// cannot lower its own token and keep its test objects); the open is made
// to fail as the system fails it, through the seam.
void a_reader_that_cannot_write_the_table_still_shows_frames_uncounted() {
  const Names names(L"no-write");
  Table table(names);
  Host host(names.frames);
  g_refused_opens = 0;
  Reader reader(names, refuse_open);
  host.publish(reader.clock.now);
  reader.source.beat(0);
  for (int i = 0; i < 5; ++i) {
    reader.beat_after(kPeriod / 10); // within one period: no new try
  }
  CHECK(g_refused_opens == 1);
  reader.beat_after(kPeriod);
  CHECK(g_refused_opens == 2);
  CHECK(!reader.source.counters().counted && table.claimed() == 0);
  host.publish(reader.clock.now);
  ReaderState state;
  Sample sample;
  CHECK(reader.source.fill(Format::I420, sample.data(), state) ==
        Delivered::HostFrame);
}

void readers_without_wake_is_counted() {
  const Names names(L"no-wake");
  Table table(names);
  table.wake.handle.reset(); // no Wake
  Reader reader(names);
  reader.source.beat(0);
  FrameSource::Counters c = reader.source.counters();
  CHECK(c.counted && table.claimed() == 1 && !c.wake_held && c.wake_set == 0);
  // Wake is tried again on the next beat while holding.
  test::NamedEvent wake(names.wake,
                        test::wake_sddl(test::user_sid_text(), medium_label()));
  table.beat();
  reader.beat_after(kPeriod);
  c = reader.source.counters();
  CHECK(c.wake_held && c.wake_opened == 1 && table.heartbeat(0) == 1);
}

void suspend_clears_the_record_and_closes_both() {
  const Names names(L"suspend");
  Table table(names);
  Reader reader(names);
  reader.source.beat(0);
  CHECK(table.claimed() == 1);
  reader.source.suspend();
  const FrameSource::Counters c = reader.source.counters();
  CHECK(table.claimed() == 0);
  CHECK(!c.table_held && !c.wake_held && !c.counted);
}

void a_sub_tick_after_pause_neither_claims_nor_counts() {
  const Names names(L"paused-beat");
  Table table(names);
  Reader reader(names);
  reader.source.beat(0);
  reader.source.suspend();
  const uint32_t heartbeat = table.heartbeat(0);
  for (int i = 0; i < 4; ++i) {
    table.beat();
    reader.beat_after(kPeriod);
  }
  CHECK(table.claimed() == 0 && table.heartbeat(0) == heartbeat);
  CHECK(reader.source.counters().table_opened == 1);
}

// Stop advances the run; a thread of the old run that wakes after the new
// run's Run (it was stopped from inside Receive) beats and closes with its
// own run: it neither counts nor claims, nor clears the new run's record.
void an_older_runs_thread_does_not_count_or_claim_after_a_new_run_starts() {
  const Names names(L"older-run");
  Table table(names);
  Reader reader(names);
  reader.source.resume(1);
  reader.source.beat(1);
  CHECK(table.claimed() == 1);
  reader.source.suspend(); // Stop
  reader.source.resume(2); // Run
  reader.beat_after(kPeriod);
  reader.source.beat(1); // the old thread's slice
  CHECK(table.claimed() == 0 && reader.source.counters().table_opened == 1);
  reader.source.beat(2);
  CHECK(table.claimed() == 1);
  const uint32_t token = table.token(0);
  reader.source.close(1); // the old thread ends
  CHECK(table.token(0) == token && reader.source.counters().counted);
  table.beat();
  reader.beat_after(kPeriod);
  reader.source.beat(2);
  CHECK(table.heartbeat(0) == 1);
}

void a_beat_of_the_previous_generation_after_a_resume_with_a_new_one_does_nothing() {
  const Names names(L"previous-run");
  Table table(names);
  Reader reader(names);
  reader.source.resume(4);
  reader.source.beat(3);
  CHECK(table.claimed() == 0 && reader.source.counters().table_opened == 0);
  reader.source.beat(4);
  CHECK(table.claimed() == 1);
}

// Lets the reader go on a still beat: holds, then a beat more than the
// timeout later.
void let_go(Reader &reader) {
  reader.source.beat(0);
  reader.beat_after(kBeatTimeout + 1);
  CHECK(!reader.source.counters().table_held);
}

void a_reader_let_go_does_not_open_frames_because_of_the_beat() {
  const Names names(L"letgo-frames");
  Table table(names);
  Host host(names.frames);
  Reader reader(names);
  host.publish(reader.clock.now);
  let_go(reader);
  for (int i = 0; i < 6; ++i) {
    reader.beat_after(kPeriod);
  }
  const FrameSource::Counters c = reader.source.counters();
  CHECK(c.opened == 0 && !c.holding);
  CHECK(c.table_opened == 7 && !c.table_held); // one hold, six looks
  CHECK(table.token(0) != 0);                  // the record kept
}

void a_reader_let_go_that_pauses_opens_nothing_and_writes_nothing() {
  const Names names(L"letgo-pause");
  Table table(names);
  Reader reader(names);
  let_go(reader);
  const uint32_t token = table.token(0);
  const uint32_t heartbeat = table.heartbeat(0);
  const uint64_t opened = reader.source.counters().table_opened;
  reader.source.suspend();
  CHECK(table.token(0) == token && table.heartbeat(0) == heartbeat);
  CHECK(reader.source.counters().table_opened == opened);
}

void beat_never_touches_frames() {
  const Names names(L"beat-frames");
  Table table(names);
  Host host(names.frames);
  Reader reader(names);
  for (int i = 0; i < 10; ++i) {
    host.publish(reader.clock.now);
    table.beat();
    reader.beat_after(kPeriod);
  }
  const FrameSource::Counters c = reader.source.counters();
  CHECK(c.opened == 0 && !c.holding && c.counted);
}

// The two liveness rules are independent: a still beat lets go of the
// table and leaves the view of Frames as it is.
void a_still_beat_does_not_close_frames() {
  const Names names(L"still-frames");
  Table table(names);
  Host host(names.frames);
  Reader reader(names);
  host.publish(reader.clock.now);
  ReaderState state;
  Sample sample;
  CHECK(reader.source.fill(Format::I420, sample.data(), state) ==
        Delivered::HostFrame);
  let_go(reader);
  CHECK(reader.source.counters().holding);
}

void the_first_beat_after_a_resume_opens_at_once() {
  const Names names(L"resume-opens");
  Table table(names);
  Reader reader(names);
  let_go(reader); // the next look is a period away
  reader.source.suspend();
  reader.source.resume(0);
  reader.source.beat(0); // same instant
  // Claimed anew; the record forgotten at the pause waits for the host's
  // free.
  CHECK(reader.source.counters().table_held && table.claimed() == 2);
}

// The host stalls for 1.5 s and recovers: the reader lets go, looks once a
// period, and counts again within two looks of the host's first new beat.
void a_reader_counts_again_within_two_sub_ticks_of_a_recovered_hosts_beat() {
  const Names names(L"recovered");
  Table table(names);
  Reader reader(names);
  for (int i = 0; i < 4; ++i) {
    table.beat();
    reader.beat_after(kPeriod);
  }
  const uint64_t stalled_at = reader.clock.now;
  while (reader.clock.now - stalled_at < 1500000) {
    reader.beat_after(kPeriod);
  }
  CHECK(!reader.source.counters().table_held);
  const uint32_t heartbeat = table.heartbeat(0);
  table.beat(); // the host's first beat after its stall
  int looks = 0;
  while (!reader.source.counters().table_held && looks < 4) {
    reader.beat_after(kPeriod);
    ++looks;
  }
  CHECK(looks <= 2 && reader.source.counters().table_held);
  CHECK(table.heartbeat(0) == heartbeat + 1 && table.claimed() == 1);
}

void a_host_restarted_while_readers_stream_is_counted_in_its_new_table() {
  const Names names(L"restarted");
  Reader reader(names);
  uint32_t first_token = 0;
  {
    Table first(names);
    for (int i = 0; i < 3; ++i) {
      first.beat();
      reader.beat_after(kPeriod);
    }
    first_token = first.token(0);
    reader.beat_after(kBeatTimeout + 1); // the host died
    CHECK(!reader.source.counters().table_held);
  }
  CHECK(test::name_is_free(names.readers));
  Table second(names);
  CHECK(second.section.ok && second.wake.ok); // nothing of the first held
  reader.beat_after(kPeriod);
  CHECK(reader.source.counters().table_held);
  CHECK(second.claimed() == 1 && second.token(0) != first_token);
  CHECK(second.wake.was_set());
}

// Mandatory: no table (no host) leaves the frames rule alone, claims and
// creates nothing.
void reader_record_follows_the_frames_rule_alone_when_there_is_no_table() {
  const Names names(L"no-table");
  Reader reader(names);
  for (int i = 0; i < 4; ++i) {
    reader.beat_after(kPeriod);
  }
  const FrameSource::Counters c = reader.source.counters();
  CHECK(c.table_opened == 0 && c.table_refused == 0 && !c.counted);
  CHECK(test::name_is_free(names.readers) && test::name_is_free(names.wake));
  ReaderState state;
  Sample sample;
  CHECK(reader.source.fill(Format::I420, sample.data(), state) ==
        Delivered::NotRunning);
}

// Mandatory: the token taken away claims anew; a damaged header after a
// let-go, or a table that vanished, leaves the reader uncounted; never a
// write outside the record.
void reader_record_is_uncounted_or_claims_anew_when_the_table_errors() {
  const Names names(L"errors");
  Reader reader(names);
  {
    Table table(names);
    reader.source.beat(0);
    test::store32(table.section.view, static_cast<size_t>(Table::record_at(0)),
                  0);
    table.beat();
    reader.beat_after(kPeriod);
    CHECK(table.claimed() == 1 && table.wake.was_set());
    reader.beat_after(kBeatTimeout + 1);
    CHECK(!reader.source.counters().table_held);
    test::store32(table.section.view, GARIM_READERS_OFFSET_MAGIC, 0);
    table.beat();
    reader.beat_after(kPeriod);
    const FrameSource::Counters c = reader.source.counters();
    CHECK(c.table_refused == 1 && !c.table_held);
  }
  reader.beat_after(kPeriod); // the table vanished
  CHECK(!reader.source.counters().table_held);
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
  RUN(the_filter_opens_wake_with_modify_state_and_read_control_and_sets_it);
  RUN(readers_owned_by_someone_else_or_labelled_low_is_refused_and_frames_still_read);
  RUN(wake_opens_are_paced_while_wake_is_refused);
  RUN(readers_of_another_layout_is_refused_by_the_source);
  RUN(a_reader_that_cannot_write_the_table_still_shows_frames_uncounted);
  RUN(readers_without_wake_is_counted);
  RUN(suspend_clears_the_record_and_closes_both);
  RUN(a_sub_tick_after_pause_neither_claims_nor_counts);
  RUN(an_older_runs_thread_does_not_count_or_claim_after_a_new_run_starts);
  RUN(a_beat_of_the_previous_generation_after_a_resume_with_a_new_one_does_nothing);
  RUN(a_reader_let_go_does_not_open_frames_because_of_the_beat);
  RUN(a_reader_let_go_that_pauses_opens_nothing_and_writes_nothing);
  RUN(beat_never_touches_frames);
  RUN(a_still_beat_does_not_close_frames);
  RUN(the_first_beat_after_a_resume_opens_at_once);
  RUN(a_reader_counts_again_within_two_sub_ticks_of_a_recovered_hosts_beat);
  RUN(a_host_restarted_while_readers_stream_is_counted_in_its_new_table);
  RUN(reader_record_follows_the_frames_rule_alone_when_there_is_no_table);
  RUN(reader_record_is_uncounted_or_claims_anew_when_the_table_errors);
  return TEST_EXIT_CODE();
}
