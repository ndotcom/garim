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

#include <atomic>
#include <cstdio>
#include <memory>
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
  uint64_t step = 0; // added after every read: a clock that moves mid-tick
  Clock clock{read, this, kFrequency};
  static uint64_t read(void *self) {
    auto *clock = static_cast<FakeClock *>(self);
    const uint64_t now = clock->now;
    clock->now += clock->step;
    return now;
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
  // The newest slot's sequence made odd: the writer is in it.
  void break_sequence() {
    test::store32(section.view,
                  test::slot_offset(published) + GARIM_SLOT_OFFSET_SEQUENCE,
                  published + 5);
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
  // The "Garim is not running" picture, as convert's draw_not_running
  // writes it.
  bool is_not_running() const {
    std::vector<uint8_t> picture(bytes.size());
    draw_not_running(Format::I420, picture.data());
    return bytes == picture;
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
  CHECK(sample.is_not_running());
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
  CHECK(got == Delivered::NotRunning && sample.is_not_running());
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
  CHECK(sample.is_not_running());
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
  CHECK(sample.is_not_running());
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
    // Stale after a frame: inside that frame's allowance, the neutral frame.
    clock.now += limit_ticks(kFrequency);
    CHECK(source.fill(Format::I420, sample.data(), state) ==
          Delivered::Neutral);
    CHECK(sample.is_neutral());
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
// closes): either way a new host's section is read at a later tick, and in
// between, inside the allowance of the last frame, the neutral frame shows.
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
          Delivered::Neutral);
    CHECK(sample.is_neutral());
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
  CHECK(source.fill(Format::I420, sample.data(), state) == Delivered::Neutral);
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
    CHECK(sample.is_not_running() && source.counters().opened == 0);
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

// A source over the three names, on the test's clock, with a "start under
// way" word of its own.
struct Reader {
  FakeClock clock;
  std::atomic<uint64_t> word{0};
  FrameSource source;
  explicit Reader(const Names &names, FrameSource::OpenTable open = nullptr)
      : source(names.frames.c_str(), names.readers.c_str(), names.wake.c_str(),
               clock.clock, nullptr, open, &word) {}
  // Advances the clock by `ticks` and beats run 0.
  void beat_after(uint64_t ticks) {
    clock.now += ticks;
    source.beat(0);
  }
  // Whether run `run` wants a start now (takes the wish).
  bool wants(uint64_t run = 0) {
    uint64_t epoch = 0;
    return source.take_start_wish(run, epoch);
  }
  // One frame tick as the streaming thread makes it, `ticks` after the
  // last: the beat, then the fill.
  ReaderState state;
  Sample sample;
  Delivered tick(uint64_t ticks = 0) {
    clock.now += ticks;
    source.beat(0);
    return source.fill(Format::I420, sample.data(), state);
  }
  // The clock moved to `to` with the streaming thread beating at least every
  // beat period on the way (no gap); `beating`, when given, beats before
  // each look, as a live host does.
  void walk_to(uint64_t to, Table *beating = nullptr) {
    while (clock.now + kPeriod < to) {
      if (beating != nullptr) {
        beating->beat();
      }
      clock.now += kPeriod;
      source.beat(0);
    }
    clock.now = to;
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
HANDLE refuse_open(const wchar_t *, DWORD *error) {
  ++g_refused_opens;
  *error = ERROR_ACCESS_DENIED;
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

// --- When a run wants the host started (ADR-0021, "Starting the host") ----
//
// A run is the time from a resume to the next suspend. It wants a start
// once, when a beat finds no readers table (the open fails with
// ERROR_FILE_NOT_FOUND and nothing else) while the run has neither decided
// nor been served. The step itself (host_start_test) is settled here by
// hand with each outcome.

void a_run_that_finds_readers_starts_nothing() {
  const Names names(L"w-found");
  Table table(names);
  Reader reader(names);
  reader.source.beat(0);
  CHECK(reader.source.counters().table_held);
  CHECK(!reader.wants());
}

void a_stale_beat_with_readers_present_starts_nothing() {
  const Names names(L"w-stale");
  Table table(names);
  Reader reader(names);
  let_go(reader);
  for (int i = 0; i < 4; ++i) {
    reader.beat_after(kPeriod);
  }
  CHECK(!reader.wants());
}

void readers_that_exist_but_are_refused_start_nothing() {
  const Names names(L"w-refused");
  Table table(names,
              test::readers_sddl(test::user_sid_text(), L"S:(ML;;NW;;;LW)"));
  CHECK(table.section.ok);
  Reader reader(names);
  reader.source.beat(0);
  CHECK(reader.source.counters().table_refused == 1);
  CHECK(!reader.wants());
}

void a_run_that_meets_an_exiting_host_starts_one_when_readers_goes() {
  const Names names(L"w-exiting");
  Reader reader(names);
  Sample sample;
  ReaderState state;
  {
    Host host(names.frames);
    test::set_state(host.section.view, GARIM_HOST_STOPPING);
    Table table(names);
    reader.source.beat(0);
    CHECK(reader.source.fill(Format::I420, sample.data(), state) ==
          Delivered::NotRunning);
    CHECK(!reader.wants());
  }
  reader.beat_after(kBeatTimeout + 1); // let go of what it held
  reader.beat_after(kPeriod);
  CHECK(reader.wants());
}

void a_run_that_meets_a_dead_hosts_readers_starts_one_when_it_goes() {
  const Names names(L"w-dead");
  Reader reader(names);
  {
    Table table(names); // another reader still holds it
    let_go(reader);
    reader.beat_after(kPeriod);
    CHECK(!reader.wants());
  }
  reader.beat_after(kPeriod);
  CHECK(reader.wants());
}

void a_host_that_stops_after_the_runs_first_frame_is_not_started_again() {
  const Names names(L"w-served");
  Reader reader(names);
  Sample sample;
  ReaderState state;
  {
    Table table(names);
    Host host(names.frames);
    host.publish(reader.clock.now);
    reader.source.beat(0);
    CHECK(reader.source.fill(Format::I420, sample.data(), state) ==
          Delivered::HostFrame);
  }
  reader.beat_after(kBeatTimeout + 1);
  for (int i = 0; i < 3; ++i) {
    reader.beat_after(kPeriod);
  }
  CHECK(!reader.wants());
}

void a_run_starts_at_most_one_host() {
  const Names names(L"w-once");
  Reader reader(names);
  reader.source.beat(0);
  uint64_t epoch = 0;
  CHECK(reader.source.take_start_wish(0, epoch));
  reader.word = reader.clock.now;
  reader.source.settle_start(epoch, StepOutcome::Submitted, reader.clock.now);
  for (int i = 0; i < 4; ++i) {
    reader.beat_after(kPeriod);
  }
  CHECK(!reader.wants());
}

void a_new_run_with_no_readers_decides_again() {
  const Names names(L"w-new-run");
  Reader reader(names);
  reader.source.beat(0);
  uint64_t epoch = 0;
  CHECK(reader.source.take_start_wish(0, epoch));
  reader.source.settle_start(epoch, StepOutcome::Refused, 0);
  reader.source.suspend(); // Stop
  reader.source.resume(1); // Run
  reader.beat_after(0);
  reader.source.beat(1);
  CHECK(reader.wants(1));
}

void a_run_resumed_after_the_host_quit_during_pause_starts_it() {
  const Names names(L"w-pause-quit");
  Reader reader(names);
  Sample sample;
  ReaderState state;
  {
    Table table(names);
    Host host(names.frames);
    host.publish(reader.clock.now);
    reader.source.beat(0);
    CHECK(reader.source.fill(Format::I420, sample.data(), state) ==
          Delivered::HostFrame);
    reader.source.suspend(); // Pause; the host quits meanwhile
  }
  reader.source.resume(0); // Run
  reader.source.beat(0);
  CHECK(reader.wants());
}

void a_stream_restarted_inside_a_run_keeps_its_flags() {
  const Names names(L"w-restart");
  Reader reader(names);
  reader.source.beat(0);
  uint64_t epoch = 0;
  CHECK(reader.source.take_start_wish(0, epoch));
  reader.source.settle_start(epoch, StepOutcome::Refused, 0);
  reader.source.close(0); // the stream ended by itself; Run restarts it
  reader.beat_after(kPeriod);
  CHECK(!reader.wants());
}

void readers_refused_for_access_starts_nothing() {
  const Names names(L"w-denied");
  Reader reader(names, refuse_open);
  reader.source.beat(0);
  CHECK(!reader.wants());
}

void a_name_held_by_another_object_type_starts_nothing() {
  const Names names(L"w-event");
  test::NamedEvent squatter(
      names.readers, test::wake_sddl(test::user_sid_text(), medium_label()));
  CHECK(squatter.ok);
  Reader reader(names);
  reader.source.beat(0);
  CHECK(!reader.wants());
}

void a_lapped_reader_counts_as_served() {
  const Names names(L"w-lapped");
  Reader reader(names);
  Sample sample;
  ReaderState state;
  {
    Host host(names.frames);
    host.publish(reader.clock.now);
    host.break_sequence();
    CHECK(reader.source.fill(Format::I420, sample.data(), state) ==
          Delivered::NotRunning);
    host.publish(reader.clock.now); // the published value moved
    host.break_sequence();
    CHECK(reader.source.fill(Format::I420, sample.data(), state) ==
          Delivered::Neutral);
  }
  reader.source.close(0);
  reader.source.beat(0);
  CHECK(!reader.wants());
}

void a_slow_stream_whose_slice_beat_finds_no_readers_still_starts() {
  const Names names(L"w-slow");
  Reader reader(names);
  reader.source.beat(0); // a slice of the wait: the wish is stored
  reader.beat_after(1);  // the tick's beat: paced, it opens nothing
  CHECK(reader.source.counters().table_opened == 0);
  CHECK(reader.wants());  // taken after the tick's beat
  CHECK(!reader.wants()); // once per stored wish
}

void a_refusal_is_final_for_the_run() {
  const Names names(L"w-refusal");
  Reader reader(names);
  reader.source.beat(0);
  uint64_t epoch = 0;
  CHECK(reader.source.take_start_wish(0, epoch));
  reader.source.settle_start(epoch, StepOutcome::Refused, 0);
  for (int i = 0; i < 4; ++i) {
    reader.beat_after(kPeriod);
  }
  CHECK(!reader.wants());
}

void a_failed_submit_is_final_for_the_run() {
  const Names names(L"w-submit");
  Reader reader(names);
  reader.source.beat(0);
  uint64_t epoch = 0;
  CHECK(reader.source.take_start_wish(0, epoch));
  reader.source.settle_start(epoch, StepOutcome::SubmitFailed, 0);
  reader.beat_after(kPeriod);
  CHECK(!reader.wants());
  ReaderState state;
  Sample sample;
  CHECK(reader.source.fill(Format::I420, sample.data(), state) ==
        Delivered::NotRunning);
}

void not_yet_is_not_final() {
  const Names names(L"w-not-yet");
  Reader reader(names);
  reader.source.beat(0);
  uint64_t epoch = 0;
  CHECK(reader.source.take_start_wish(0, epoch));
  reader.source.settle_start(epoch, StepOutcome::NotYet, 0);
  CHECK(!reader.wants()); // taken, nothing stored since
  reader.beat_after(kPeriod);
  CHECK(reader.wants());
}

void a_start_begins_the_runs_own_count() {
  const Names names(L"w-own");
  Reader reader(names);
  reader.source.beat(0);
  uint64_t epoch = 0;
  CHECK(reader.source.take_start_wish(0, epoch));
  const uint64_t stamp = reader.clock.now;
  reader.word = stamp;
  reader.source.settle_start(epoch, StepOutcome::Submitted, stamp);
  ReaderState state;
  Sample sample;
  CHECK(reader.source.fill(Format::I420, sample.data(), state) ==
        Delivered::Neutral);
  reader.clock.now = stamp + kFrequency / 1000 * kStartAllowanceMs;
  CHECK(reader.source.fill(Format::I420, sample.data(), state) ==
        Delivered::NotRunning);
}

void a_settle_after_a_pause_and_run_is_ignored() {
  const Names names(L"w-late-settle");
  Reader reader(names);
  reader.source.beat(0);
  uint64_t epoch = 0;
  CHECK(reader.source.take_start_wish(0, epoch));
  reader.source.suspend(); // Pause
  reader.source.resume(0); // Run: a new run of the same generation
  reader.source.settle_start(epoch, StepOutcome::Refused, 0);
  reader.source.beat(0);
  CHECK(reader.wants()); // the new run has not decided
}

void a_pause_and_run_the_thread_never_waited_through_forgets_the_wait() {
  const Names names(L"w-forget");
  Reader reader(names);
  Host host(names.frames);
  test::set_state(host.section.view, GARIM_HOST_STARTING);
  ReaderState state;
  Sample sample;
  const uint64_t t = reader.clock.now;
  CHECK(reader.source.fill(Format::I420, sample.data(), state) ==
        Delivered::Neutral);
  reader.source.suspend();
  reader.source.resume(0);
  test::set_state(host.section.view, GARIM_HOST_RUNNING);
  reader.clock.now = t + kFrequency;
  CHECK(reader.source.fill(Format::I420, sample.data(), state) ==
        Delivered::NotRunning);
}

// What the system answers when the filter opens the readers table's name
// (OpenFileMappingW, FILE_MAP_READ | FILE_MAP_WRITE | READ_CONTROL): only
// a name nobody created is absence.
void an_absent_table_an_event_of_that_name_and_a_refused_table_are_told_apart() {
  const Names absent(L"apart-absent");
  const Names event(L"apart-event");
  const Names read_only(L"apart-read-only");
  test::NamedEvent squatter(
      event.readers, test::wake_sddl(test::user_sid_text(), medium_label()));
  // The user may map it for reading only, as a reader below medium
  // integrity may not open the host's table for writing.
  NamedSection table(read_only.readers,
                     L"O:" + test::user_sid_text() + L"D:P(A;;0x00020004;;;" +
                         test::user_sid_text() + L")S:(ML;;NW;;;ME)",
                     GARIM_READERS_SECTION_SIZE);
  CHECK(squatter.ok && table.ok);
  if (table.ok) {
    test::write_readers_header(table.view);
  }
  DWORD codes[3] = {};
  const Names *all[3] = {&absent, &event, &read_only};
  for (int i = 0; i < 3; ++i) {
    UniqueHandle opened(
        OpenFileMappingW(kReadersAccess, FALSE, all[i]->readers.c_str()));
    codes[i] = opened ? ERROR_SUCCESS : GetLastError();
  }
  std::printf("  OpenFileMappingW: nobody's name %lu, an event's name %lu, a "
              "table the user may only read %lu\n",
              codes[0], codes[1], codes[2]);
  CHECK(codes[0] == ERROR_FILE_NOT_FOUND);
  CHECK(codes[1] != ERROR_FILE_NOT_FOUND && codes[1] != ERROR_SUCCESS);
  CHECK(codes[2] == ERROR_ACCESS_DENIED);
  for (int i = 0; i < 3; ++i) {
    Reader reader(*all[i]);
    reader.source.beat(0);
    CHECK(reader.wants() == (i == 0));
  }
}

void a_tick_while_paused_leaves_the_next_runs_wait_fresh() {
  const Names names(L"w-paused-tick");
  Reader reader(names);
  ReaderState state;
  Sample sample;
  const uint64_t t = reader.clock.now;
  reader.word = t;
  reader.source.suspend();
  CHECK(reader.source.fill(Format::I420, sample.data(), state) ==
        Delivered::Neutral); // a tick between two runs
  reader.source.resume(0);
  const uint64_t allowance = kFrequency / 1000 * kStartAllowanceMs;
  reader.clock.now = t + allowance;
  reader.word = t + allowance - 1; // a later start counts in the new run
  CHECK(reader.source.fill(Format::I420, sample.data(), state) ==
        Delivered::Neutral);
}

void a_starting_header_alone_counts_as_served() {
  const Names names(L"w-header");
  Reader reader(names);
  ReaderState state;
  Sample sample;
  {
    Host host(names.frames);
    test::set_state(host.section.view, GARIM_HOST_STARTING);
    CHECK(reader.source.fill(Format::I420, sample.data(), state) ==
          Delivered::Neutral);
  }
  reader.source.close(0);
  reader.source.beat(0);
  CHECK(!reader.wants());
}

void a_wish_is_not_taken_for_an_older_generation() {
  const Names names(L"w-older");
  Reader reader(names);
  reader.source.resume(1);
  reader.source.beat(1);
  CHECK(!reader.wants(0));
  CHECK(reader.wants(1));
}

// --- A resting host's beat (ADR-0021, "Freshness": a resting host's beat
// is proof of a start) --------------------------------------------------------
//
// A host resting in the tray holds the readers table and beats, and creates
// Frames only once its camera is open. A run's first look at a held table
// withholds a tick that would say "not running", for at most the freshness
// limit; a change of the beat while the run is not served counts the
// start-up allowance from that first look, once in the run. A test that
// moves the clock by more than the beat timeout over a run that would arm a
// gap walks it (Reader::walk_to) unless the gap is what it tests.

constexpr uint64_t kTick = 33333; // 30 frames a second
const uint64_t kLimit = limit_ticks(kFrequency);
constexpr uint64_t kAllowanceTicks = kFrequency / 1000 * kStartAllowanceMs;

void fill_every_record(Table &table) {
  for (uint32_t i = 0; i < GARIM_RECORD_COUNT; ++i) {
    test::store32(table.section.view,
                  Table::record_at(i) + GARIM_RECORD_OFFSET_TOKEN, 0x5000 + i);
  }
}

void a_resting_host_that_beats_shows_neutral_from_its_first_look() {
  const Names names(L"p-resting");
  Table table(names);
  Reader reader(names);
  CHECK(reader.tick() == Delivered::Nothing);
  CHECK(reader.sample.is_neutral());
  CHECK(table.wake.was_set());
  table.beat(); // the host, woken, beats at once
  CHECK(reader.tick(kTick) == Delivered::Neutral);
  CHECK(reader.sample.is_neutral());
}

void a_dead_table_is_withheld_for_the_bound_then_says_not_running() {
  const Names names(L"p-dead");
  Table table(names);
  Reader reader(names);
  const uint64_t t0 = reader.clock.now;
  CHECK(reader.tick() == Delivered::Nothing);
  for (uint64_t at = kTick; at < kLimit; at += kTick) {
    reader.clock.now = t0 + at;
    CHECK(reader.tick() == Delivered::Nothing);
  }
  reader.clock.now = t0 + kLimit;
  CHECK(reader.tick() == Delivered::NotRunning);
  CHECK(reader.sample.is_not_running());
}

void a_proof_after_the_bound_still_shows_neutral_from_the_first_look() {
  const Names names(L"p-late");
  Table table(names);
  Reader reader(names);
  const uint64_t t0 = reader.clock.now;
  CHECK(reader.tick() == Delivered::Nothing);
  reader.clock.now = t0 + kLimit;
  CHECK(reader.tick() == Delivered::NotRunning);
  table.beat();
  CHECK(reader.tick(kTick) == Delivered::Neutral);
  reader.walk_to(t0 + kAllowanceTicks - 1, &table);
  table.beat();
  CHECK(reader.tick() == Delivered::Neutral);
  table.beat();
  reader.clock.now = t0 + kAllowanceTicks;
  CHECK(reader.tick() == Delivered::NotRunning);
}

void a_full_table_with_a_proof_counts_from_the_first_look() {
  const Names names(L"p-full");
  Table table(names);
  fill_every_record(table);
  Reader reader(names);
  CHECK(reader.tick() == Delivered::Nothing);
  CHECK(reader.source.counters().table_held &&
        !reader.source.counters().counted);
  table.beat();
  CHECK(reader.tick(kTick) == Delivered::Neutral);
}

void a_refused_table_is_never_withheld() {
  const Names names(L"p-refused");
  Table table(names,
              test::readers_sddl(test::user_sid_text(), L"S:(ML;;NW;;;LW)"));
  CHECK(table.section.ok);
  Reader reader(names);
  CHECK(reader.tick() == Delivered::NotRunning);
  CHECK(reader.source.counters().table_refused == 1);
}

void no_table_is_never_withheld() {
  const Names names(L"p-none");
  Reader reader(names);
  CHECK(reader.tick() == Delivered::NotRunning);
}

void a_table_first_held_mid_run_is_withheld_once() {
  const Names names(L"p-mid-run");
  Reader reader(names);
  CHECK(reader.tick() == Delivered::NotRunning);
  reader.clock.now += 500000;
  Table table(names);
  CHECK(reader.tick() == Delivered::Nothing);
  const uint64_t looked = reader.clock.now;
  reader.clock.now = looked + kLimit - 1;
  CHECK(reader.tick() == Delivered::Nothing);
  reader.clock.now = looked + kLimit;
  CHECK(reader.tick() == Delivered::NotRunning);
  // The stream ends and Run starts it again, inside the same run: held
  // again, and not withheld again.
  reader.source.close(0);
  CHECK(reader.tick(kTick) == Delivered::NotRunning);
  CHECK(reader.source.counters().table_held);
}

void a_stream_restarted_inside_a_run_gets_no_second_first_look() {
  const Names names(L"p-restart");
  Table table(names);
  Reader reader(names);
  const uint64_t t0 = reader.clock.now;
  CHECK(reader.tick() == Delivered::Nothing);
  reader.clock.now = t0 + 200000;
  reader.source.close(0);
  CHECK(reader.tick() == Delivered::Nothing);
  CHECK(reader.source.counters().table_held);
  reader.clock.now = t0 + kLimit;
  CHECK(reader.tick() == Delivered::NotRunning);
}

// The let-go (the beat stood still past its timeout) changes nothing: the
// count from the proof runs from the first look to its end.
void a_host_that_dies_after_its_proof_says_not_running_one_allowance_after_the_first_look() {
  const Names names(L"p-dies");
  Table table(names);
  Reader reader(names);
  const uint64_t t0 = reader.clock.now;
  CHECK(reader.tick() == Delivered::Nothing);
  table.beat();
  CHECK(reader.tick(kTick) == Delivered::Neutral);
  bool let_go = false;
  while (reader.clock.now + kTick < t0 + kAllowanceTicks) {
    CHECK(reader.tick(kTick) == Delivered::Neutral);
    let_go = let_go || !reader.source.counters().table_held;
  }
  CHECK(let_go);
  CHECK(reader.tick(kTick) == Delivered::NotRunning);
  CHECK(reader.sample.is_not_running());
  for (int i = 0; i < 3; ++i) {
    CHECK(reader.tick(kTick) == Delivered::NotRunning);
  }
}

// Ticks until the reader has let go of the table (the beat stood still past
// the timeout); every one of them must not be Neutral.
void tick_until_let_go(Reader &reader) {
  for (int i = 0; i < 100 && reader.source.counters().table_held; ++i) {
    CHECK(reader.tick(kTick) != Delivered::Neutral);
  }
  CHECK(!reader.source.counters().table_held);
}

// A camera change under a reader: the host's loop says "stopping", its
// section goes, and a new loop says "starting" and feeds, while the host's
// beat goes on. Every tick in between shows the neutral frame.
void a_served_run_whose_host_stops_and_restarts_shows_the_neutral_frame_not_the_picture() {
  const Names names(L"p-mid-restart");
  Table table(names);
  Reader reader(names);
  {
    Host first(names.frames);
    first.publish(reader.clock.now);
    table.beat();
    CHECK(reader.tick() == Delivered::HostFrame);
    test::set_state(first.section.view, GARIM_HOST_STOPPING);
    table.beat();
    CHECK(reader.tick(kTick) == Delivered::Neutral);
    CHECK(reader.sample.is_neutral());
  }
  const uint64_t gone = reader.clock.now;
  while (reader.clock.now < gone + 3 * kFrequency) {
    table.beat();
    CHECK(reader.tick(kPeriod) == Delivered::Neutral);
    CHECK(reader.sample.is_neutral());
  }
  Host second(names.frames);
  test::set_state(second.section.view, GARIM_HOST_STARTING);
  table.beat();
  CHECK(reader.tick(kTick) == Delivered::Neutral);
  CHECK(reader.sample.is_neutral());
  test::set_state(second.section.view, GARIM_HOST_RUNNING);
  reader.clock.now += kTick;
  second.publish(reader.clock.now);
  table.beat();
  CHECK(reader.tick() == Delivered::HostFrame);
}

void a_run_that_joined_a_feeding_host_shows_neutral_from_a_restarted_hosts_starting_header() {
  const Names names(L"p-joined-start");
  Table table(names);
  Host host(names.frames);
  Reader reader(names);
  host.publish(reader.clock.now);
  CHECK(reader.tick() == Delivered::HostFrame);
  table.beat();
  test::set_state(host.section.view, GARIM_HOST_STARTING);
  CHECK(reader.tick(kLimit) == Delivered::Neutral);
}

// The frames stop inside the bound counted from the first look: the run
// was served, so the tick is not withheld; the last frame's allowance holds
// the neutral frame.
void frames_that_stop_for_a_run_that_joined_a_feeding_host_show_the_neutral_frame() {
  const Names names(L"p-joined-stop");
  Table table(names);
  Host host(names.frames);
  Reader reader(names);
  for (int i = 0; i < 3; ++i) {
    reader.clock.now += i == 0 ? 0 : kTick;
    host.publish(reader.clock.now - kLimit + kTick); // stale at the next tick
    table.beat();
    CHECK(reader.tick() == Delivered::HostFrame);
  }
  CHECK(reader.tick(kTick) == Delivered::Neutral);
  CHECK(reader.sample.is_neutral());
}

// A served run keeps no proof: the host's beats give no sign, and the run
// says "not running" one allowance after its frame.
void a_proof_after_the_run_was_served_changes_nothing() {
  const Names names(L"p-served");
  Table table(names);
  Host host(names.frames);
  Reader reader(names);
  const uint64_t fed = reader.clock.now;
  host.publish(fed);
  CHECK(reader.tick() == Delivered::HostFrame);
  table.beat();
  CHECK(reader.tick(kLimit) == Delivered::Neutral);
  reader.walk_to(fed + kAllowanceTicks - 1, &table);
  table.beat();
  CHECK(reader.tick() == Delivered::Neutral);
  table.beat();
  CHECK(reader.tick(1) == Delivered::NotRunning);
}

// "Stopping": never withheld, and a proof under it begins no count, then or
// after the header goes.
void a_stopping_header_is_never_withheld() {
  const Names names(L"p-stopping");
  Table table(names);
  Host host(names.frames);
  test::set_state(host.section.view, GARIM_HOST_STOPPING);
  Reader reader(names);
  CHECK(reader.tick() == Delivered::NotRunning);
  table.beat();
  CHECK(reader.tick(kTick) == Delivered::NotRunning);
  test::set_state(host.section.view, GARIM_HOST_RUNNING);
  CHECK(reader.tick(kTick) == Delivered::NotRunning);
}

void a_withheld_tick_over_a_torn_frames_slot_leaves_the_neutral_frame_in_the_buffer() {
  const Names names(L"p-torn");
  Table table(names);
  Host host(names.frames);
  Reader reader(names);
  host.publish(reader.clock.now);
  host.break_sequence();
  CHECK(!reader.sample.is_neutral());
  CHECK(reader.tick() == Delivered::Nothing);
  CHECK(reader.sample.is_neutral());
}

void a_run_with_a_proof_still_starts_the_host_when_the_table_goes() {
  const Names names(L"p-starts");
  Reader reader(names);
  {
    Table table(names);
    CHECK(reader.tick() == Delivered::Nothing);
    table.beat();
    CHECK(reader.tick(kTick) == Delivered::Neutral);
    for (int i = 0; i < 100 && reader.source.counters().table_held; ++i) {
      reader.tick(kTick);
    }
    CHECK(!reader.wants());
  }
  reader.tick(kPeriod);
  CHECK(reader.wants());
}

void pause_and_run_begin_a_new_first_look() {
  const Names names(L"p-pause");
  Table table(names);
  Reader reader(names);
  CHECK(reader.tick() == Delivered::Nothing);
  table.beat();
  CHECK(reader.tick(kTick) == Delivered::Neutral);
  reader.source.suspend();
  reader.source.resume(0);
  CHECK(reader.tick(kTick) == Delivered::Nothing);
  const uint64_t looked = reader.clock.now;
  reader.clock.now = looked + kLimit;
  CHECK(reader.tick() == Delivered::NotRunning);
  table.beat();
  CHECK(reader.tick(kTick) == Delivered::Neutral);
}

void a_suspended_tick_is_never_withheld() {
  const Names names(L"p-suspended");
  Table table(names);
  Reader reader(names);
  CHECK(reader.tick() == Delivered::Nothing);
  reader.source.suspend();
  CHECK(reader.tick(kTick) == Delivered::NotRunning);
  CHECK(reader.sample.is_neutral());
}

void a_reclaim_does_not_restart_the_allowance() {
  const Names names(L"p-reclaim");
  Table table(names);
  Reader reader(names);
  const uint64_t t0 = reader.clock.now;
  CHECK(reader.tick() == Delivered::Nothing);
  table.beat();
  CHECK(reader.tick(kTick) == Delivered::Neutral);
  test::store32(table.section.view,
                Table::record_at(0) + GARIM_RECORD_OFFSET_TOKEN, 0); // freed
  reader.walk_to(t0 + 5 * kFrequency, &table);
  table.beat();
  CHECK(reader.tick() == Delivered::Neutral);
  CHECK(table.claimed() == 1 && table.wake.was_set());
  reader.walk_to(t0 + kAllowanceTicks - 1, &table);
  table.beat();
  CHECK(reader.tick() == Delivered::Neutral);
  table.beat();
  reader.clock.now = t0 + kAllowanceTicks;
  CHECK(reader.tick() == Delivered::NotRunning);
}

void a_fresh_host_frame_on_the_first_tick_is_never_withheld() {
  const Names names(L"p-first-frame");
  Table table(names);
  Host host(names.frames);
  Reader reader(names);
  host.publish(reader.clock.now);
  CHECK(reader.tick() == Delivered::HostFrame);
}

void a_lapped_reader_is_never_withheld() {
  const Names names(L"p-lapped");
  Table table(names);
  Host host(names.frames);
  Reader reader(names);
  host.publish(reader.clock.now);
  host.break_sequence();
  CHECK(reader.tick() == Delivered::Nothing);
  host.publish(reader.clock.now); // the published value moved
  host.break_sequence();
  CHECK(reader.tick(kTick) == Delivered::Neutral);
}

// Beats while the host feeds are no proof: the run counts from its last
// frame and from nothing the beat said.
void a_proof_while_host_frames_flow_takes_no_sign() {
  const Names names(L"p-flowing");
  Table table(names);
  Host host(names.frames);
  Reader reader(names);
  for (int i = 0; i < 5; ++i) {
    reader.clock.now += i == 0 ? 0 : kTick;
    host.publish(reader.clock.now);
    table.beat();
    CHECK(reader.tick() == Delivered::HostFrame);
  }
  const uint64_t last = reader.clock.now;
  table.beat();
  CHECK(reader.tick(kLimit) == Delivered::Neutral);
  reader.walk_to(last + kAllowanceTicks, &table);
  table.beat();
  CHECK(reader.tick() == Delivered::NotRunning);
}

// At one frame a second the slices of the wait beat in between: the first
// tick is withheld and the second is a sample.
void at_one_frame_a_second_the_first_sample_comes_on_the_second_tick() {
  for (const bool host_beats : {true, false}) {
    const Names names(host_beats ? L"p-slow-beats" : L"p-slow-still");
    Table table(names);
    Reader reader(names);
    CHECK(reader.tick() == Delivered::Nothing);
    if (host_beats) {
      table.beat();
    }
    for (int slice = 0; slice < 3; ++slice) {
      reader.beat_after(kPeriod);
    }
    const Delivered second = reader.tick(kPeriod);
    CHECK(second == (host_beats ? Delivered::Neutral : Delivered::NotRunning));
  }
}

void two_sources_on_one_table_each_get_their_proof() {
  const Names names(L"p-two");
  Table table(names);
  Reader a(names);
  Reader b(names);
  CHECK(a.tick() == Delivered::Nothing);
  CHECK(b.tick() == Delivered::Nothing);
  CHECK(table.claimed() == 2);
  table.beat();
  CHECK(a.tick(kTick) == Delivered::Neutral);
  CHECK(b.tick(kTick) == Delivered::Neutral);
}

// Another reader keeps a dead host's table alive: through the let-go and
// the reopens on the same beat (two beat timeouts from the first look), the
// run never shows the neutral frame.
void a_dead_hosts_table_held_by_others_never_shows_neutral() {
  const Names names(L"p-held-by-others");
  Table table(names);
  test::store32(table.section.view, GARIM_READERS_OFFSET_HOST_BEAT, 41);
  Reader reader(names);
  const uint64_t t0 = reader.clock.now;
  CHECK(reader.tick() == Delivered::Nothing);
  tick_until_let_go(reader);
  while (reader.clock.now - t0 < 2 * kBeatTimeout) {
    CHECK(reader.tick(kTick) == Delivered::NotRunning);
  }
  // One hold and at least two reopens on the unchanged beat.
  CHECK(reader.source.counters().table_opened >= 3);
}

// Tick 1 delivers a host frame already limit - 1 old; tick 2 finds the same
// slot stale inside the bound: the neutral frame, delivered, not withheld.
void a_stale_host_frame_after_a_served_first_tick_is_never_withheld() {
  const Names names(L"p-stale-served");
  Table table(names);
  Host host(names.frames);
  Reader reader(names);
  host.publish(reader.clock.now - kLimit + 1);
  CHECK(reader.tick() == Delivered::HostFrame);
  CHECK(reader.tick(1) == Delivered::Neutral);
  CHECK(reader.sample.is_neutral());
}

// The run counts from another filter's start, a proof comes and counts
// beside it from the first look, then that start fails: the cleared word
// ends only its own count, and the proof's holds to its end.
void a_word_cleared_inside_the_bound_after_a_proof_leaves_the_proofs_count() {
  const Names names(L"p-word-cleared");
  Table table(names);
  Reader reader(names);
  const uint64_t t0 = reader.clock.now;
  reader.word = t0;
  CHECK(reader.tick() == Delivered::Neutral);
  table.beat();
  CHECK(reader.tick(kTick) == Delivered::Neutral);
  reader.word = 0;
  CHECK(reader.tick(kTick) == Delivered::Neutral);
  reader.walk_to(t0 + kAllowanceTicks - 1, &table);
  CHECK(reader.tick() == Delivered::Neutral);
  CHECK(reader.tick(1) == Delivered::NotRunning);
}

// No fill between the beat that saw the change and the let-go (ticks whose
// GetBuffer failed): the let-go does not drop the proof, which still counts
// once, from the first look, inside that allowance only.
void a_proof_pending_at_a_let_go_still_counts_from_the_first_look() {
  const Names names(L"p-pending");
  Table table(names);
  Reader reader(names);
  const uint64_t t0 = reader.clock.now;
  CHECK(reader.tick() == Delivered::Nothing);
  table.beat();
  reader.beat_after(kPeriod); // the proof, not yet taken by a fill
  reader.walk_to(reader.clock.now + kBeatTimeout + 2 * kPeriod);
  CHECK(!reader.source.counters().table_held);
  CHECK(reader.source.fill(Format::I420, reader.sample.data(), reader.state) ==
        Delivered::Neutral);
  reader.walk_to(t0 + kAllowanceTicks);
  CHECK(reader.source.fill(Format::I420, reader.sample.data(), reader.state) ==
        Delivered::NotRunning);
}

// The first look met a dead table; a new host's table, held again inside
// the allowance with another beat, is the run's first proof: it counts from
// the first look.
void a_restarted_host_after_a_dead_first_look_counts_its_proof_from_the_first_look() {
  const Names names(L"p-dead-then-new");
  Reader reader(names);
  const uint64_t t0 = reader.clock.now;
  {
    Table dead(names);
    test::store32(dead.section.view, GARIM_READERS_OFFSET_HOST_BEAT, 41);
    CHECK(reader.tick() == Delivered::Nothing);
    tick_until_let_go(reader);
  }
  CHECK(reader.tick(kPeriod) == Delivered::NotRunning); // the name is free
  Table restarted(names);
  test::store32(restarted.section.view, GARIM_READERS_OFFSET_HOST_BEAT, 7);
  Delivered held = Delivered::NotRunning;
  for (int i = 0; i < 20 && !reader.source.counters().table_held; ++i) {
    held = reader.tick(kTick);
  }
  CHECK(reader.source.counters().table_held);
  CHECK(held == Delivered::Neutral);
  reader.walk_to(t0 + kAllowanceTicks - 1, &restarted);
  restarted.beat();
  CHECK(reader.tick() == Delivered::Neutral);
  restarted.beat();
  reader.clock.now = t0 + kAllowanceTicks;
  CHECK(reader.tick() == Delivered::NotRunning);
}

// Through the glue: changes, stands still past the timeout, changes again
// on the same table, again and again. The count from the first look holds
// through the let-gos and ends at its end; the later changes count nothing.
void a_flapping_beat_on_one_table_gets_one_allowance() {
  const Names names(L"p-flap");
  Table table(names);
  Reader reader(names);
  const uint64_t t0 = reader.clock.now;
  CHECK(reader.tick() == Delivered::Nothing);
  table.beat();
  CHECK(reader.tick(kTick) == Delivered::Neutral);
  bool let_go = false;
  for (int i = 1; reader.clock.now + kPeriod < t0 + kAllowanceTicks; ++i) {
    if (i % 6 == 0) {
      table.beat(); // a change every 1.5 s: held, let go, held again
    }
    CHECK(reader.tick(kPeriod) == Delivered::Neutral);
    let_go = let_go || !reader.source.counters().table_held;
  }
  CHECK(let_go);
  reader.clock.now = t0 + kAllowanceTicks;
  CHECK(reader.tick() == Delivered::NotRunning);
  for (int i = 0; i < 12; ++i) {
    if (i % 6 == 0) {
      table.beat();
    }
    CHECK(reader.tick(kPeriod) == Delivered::NotRunning);
  }
}

// The run was served; the stream ends and starts again inside the bound
// and finds no Frames: delivered, not withheld; the frame's allowance holds
// the neutral frame.
void a_stream_restarted_inside_a_served_run_is_never_withheld() {
  const Names names(L"p-served-restart");
  Table table(names);
  Reader reader(names);
  {
    Host host(names.frames);
    host.publish(reader.clock.now);
    CHECK(reader.tick() == Delivered::HostFrame);
    reader.source.close(0);
  }
  CHECK(reader.tick(kTick) == Delivered::Neutral);
  CHECK(reader.sample.is_neutral());
  CHECK(reader.source.counters().table_held);
}

// A slot that is consistent and fresh when the copy starts, converted, and
// stale by the second check (the clock moves one count per read): the
// withheld tick leaves the neutral frame over the conversion.
void a_withheld_tick_over_a_stale_frames_slot_leaves_the_neutral_frame_in_the_buffer() {
  const Names names(L"p-stale-slot");
  Table table(names);
  Host host(names.frames);
  Reader reader(names);
  reader.source.beat(0);
  host.publish(reader.clock.now - kLimit + 1);
  CHECK(!reader.sample.is_neutral());
  reader.clock.step = 1;
  const Delivered got =
      reader.source.fill(Format::I420, reader.sample.data(), reader.state);
  reader.clock.step = 0;
  CHECK(got == Delivered::Nothing);
  CHECK(reader.sample.is_neutral());
}

// A thread of the run before (stopped from inside GetBuffer) fills after
// Stop and Run: its tick follows the new run's state, the new run's
// withholding and proof included.
void a_tick_of_an_older_generations_thread_after_stop_and_run_follows_the_new_runs_state() {
  const Names names(L"p-older-thread");
  Table table(names);
  Reader reader(names);
  reader.source.resume(1);
  reader.source.beat(1);
  table.beat();
  reader.clock.now += kTick;
  reader.source.beat(1);
  CHECK(reader.source.fill(Format::I420, reader.sample.data(), reader.state) ==
        Delivered::Neutral);
  reader.source.suspend(); // Stop
  reader.source.resume(2); // Run
  ReaderState older;       // the older thread's own reads
  CHECK(reader.source.fill(Format::I420, reader.sample.data(), older) ==
        Delivered::NotRunning); // the new run has not looked yet
  reader.clock.now += kTick;
  reader.source.beat(2); // the new run's first look
  CHECK(reader.source.fill(Format::I420, reader.sample.data(), older) ==
        Delivered::Nothing);
  table.beat();
  reader.clock.now += kTick;
  reader.source.beat(2); // the new run's proof
  CHECK(reader.source.fill(Format::I420, reader.sample.data(), older) ==
        Delivered::Neutral);
}

// --- What a delivered tick carries (ADR-0012 rule 1) ----------------------
//
// A NotRunning tick of a running graph carries the "Garim is not running"
// picture; a Neutral tick, a withheld tick and a tick while paused, the
// neutral frame; a host frame is never drawn over.

void a_delivered_not_running_tick_carries_the_picture() {
  const Names names(L"d-not-running");
  Reader reader(names);
  CHECK(reader.tick() == Delivered::NotRunning);
  CHECK(reader.sample.is_not_running());
  CHECK(!reader.sample.is_neutral());
}

void a_neutral_tick_carries_the_neutral_frame() {
  const Names names(L"d-neutral");
  Reader reader(names);
  reader.word = reader.clock.now; // a start under way
  CHECK(reader.tick() == Delivered::Neutral);
  CHECK(reader.sample.is_neutral());
}

void a_withheld_tick_leaves_the_neutral_frame() {
  const Names names(L"d-withheld");
  Table table(names);
  Reader reader(names);
  CHECK(reader.tick() == Delivered::Nothing);
  CHECK(reader.sample.is_neutral());
}

void a_host_frame_is_never_drawn_over() {
  const Names names(L"d-host-frame");
  Host host(names.frames);
  Reader reader(names);
  host.publish(reader.clock.now);
  CHECK(reader.tick() == Delivered::HostFrame);
  std::vector<uint8_t> expected(reader.sample.bytes.size());
  convert_bgra(Format::I420,
               host.section.view + test::slot_offset(host.published) +
                   GARIM_SLOT_HEADER_SIZE,
               expected.data());
  CHECK(reader.sample.bytes == expected);
  CHECK(!reader.sample.is_not_running());
}

// A paused renderer may keep the last sample it was handed as its still
// frame: such a sample is never the picture, also when the run's allowance
// had ended before the Pause.
void a_tick_while_paused_delivers_the_neutral_frame_never_the_picture() {
  {
    const Names names(L"d-paused");
    Reader reader(names);
    reader.source.suspend();
    CHECK(reader.tick() == Delivered::NotRunning);
    CHECK(reader.sample.is_neutral());
  }
  const Names names(L"d-paused-fed");
  Host host(names.frames);
  Reader reader(names);
  const uint64_t fed = reader.clock.now;
  host.publish(fed);
  CHECK(reader.tick() == Delivered::HostFrame);
  reader.walk_to(fed + kAllowanceTicks);
  CHECK(reader.tick() == Delivered::NotRunning);
  CHECK(reader.sample.is_not_running());
  reader.source.suspend();
  CHECK(reader.tick(kTick) == Delivered::NotRunning);
  CHECK(reader.sample.is_neutral());
}

// A served run whose host died: the table stands still (held, let go,
// reopened on the same beat) and the frames name goes. The neutral frame
// until one allowance after the last frame, then the picture.
void a_host_gone_shows_the_picture_one_allowance_after_its_last_frame() {
  const Names names(L"d-host-gone");
  Table table(names);
  Reader reader(names);
  uint64_t last = 0;
  {
    Host host(names.frames);
    for (int i = 0; i < 5; ++i) {
      reader.clock.now += i == 0 ? 0 : kTick;
      host.publish(reader.clock.now);
      table.beat();
      CHECK(reader.tick() == Delivered::HostFrame);
    }
    last = reader.clock.now;
  }
  // The view still held shows the last frame while it is fresh; each such
  // tick delivers it and is a sign.
  while (reader.tick(kTick) == Delivered::HostFrame) {
    last = reader.clock.now;
  }
  CHECK(reader.clock.now == last + kTick);
  CHECK(reader.sample.is_neutral());
  bool let_go = false;
  while (reader.clock.now + kTick < last + kAllowanceTicks) {
    CHECK(reader.tick(kTick) == Delivered::Neutral);
    CHECK(reader.sample.is_neutral());
    let_go = let_go || !reader.source.counters().table_held;
  }
  CHECK(let_go);
  CHECK(reader.tick(kTick) == Delivered::NotRunning);
  CHECK(reader.sample.is_not_running());
}

// --- Gaps: a sleep, a suspended process, a stalled machine ----------------
//
// A step more than the beat timeout after the run's last one gives a sign,
// once per arm (a host frame, a new "starting", a changed beat, the run's
// first look).

// The beat that sees the gap takes the sign, at its own time: the fill a
// beat period later counts from the beat, not from itself.
void a_step_after_a_gap_shows_the_neutral_frame_not_the_picture() {
  const Names names(L"g-beat-first");
  Table table(names);
  Host host(names.frames);
  Reader reader(names);
  host.publish(reader.clock.now);
  table.beat();
  CHECK(reader.tick() == Delivered::HostFrame);
  reader.clock.now += 30 * kFrequency; // the machine slept
  table.beat();                        // the host beats again on waking
  reader.source.beat(0);
  const uint64_t woke = reader.clock.now;
  CHECK(reader.source.counters().table_held);
  reader.clock.now += kPeriod;
  CHECK(reader.source.fill(Format::I420, reader.sample.data(), reader.state) ==
        Delivered::Neutral);
  CHECK(reader.sample.is_neutral());
  reader.walk_to(woke + kAllowanceTicks - 1, &table);
  CHECK(reader.source.fill(Format::I420, reader.sample.data(), reader.state) ==
        Delivered::Neutral);
  reader.clock.now += 1;
  CHECK(reader.source.fill(Format::I420, reader.sample.data(), reader.state) ==
        Delivered::NotRunning);
  CHECK(reader.sample.is_not_running());
}

// A frames-only source (no readers name) steps on every beat too, so a gap
// seen first by a beat counts from that beat.
void a_source_with_no_readers_name_steps_on_every_beat() {
  const std::wstring name = test::test_name(L"g-no-readers-name");
  FakeClock clock;
  Host host(name);
  FrameSource source(name.c_str(), clock.clock);
  ReaderState state;
  Sample sample;
  host.publish(clock.now);
  CHECK(source.fill(Format::I420, sample.data(), state) ==
        Delivered::HostFrame);
  clock.now += 30 * kFrequency;
  source.beat(0);
  const uint64_t woke = clock.now;
  clock.now += kPeriod;
  CHECK(source.fill(Format::I420, sample.data(), state) == Delivered::Neutral);
  while (clock.now + kPeriod < woke + kAllowanceTicks) {
    clock.now += kPeriod;
    source.beat(0);
  }
  clock.now = woke + kAllowanceTicks - 1;
  CHECK(source.fill(Format::I420, sample.data(), state) == Delivered::Neutral);
  clock.now += 1;
  CHECK(source.fill(Format::I420, sample.data(), state) ==
        Delivered::NotRunning);
}

void a_fill_that_comes_first_after_a_gap_is_neutral_not_the_picture() {
  const Names names(L"g-fill-first");
  Table table(names);
  Host host(names.frames);
  Reader reader(names);
  host.publish(reader.clock.now);
  table.beat();
  CHECK(reader.tick() == Delivered::HostFrame);
  reader.clock.now += 30 * kFrequency;
  CHECK(reader.source.fill(Format::I420, reader.sample.data(), reader.state) ==
        Delivered::Neutral);
  CHECK(reader.sample.is_neutral());
}

void a_wake_before_the_first_frame_of_a_proved_run_shows_the_neutral_frame() {
  const Names names(L"g-proved");
  Table table(names);
  Reader reader(names);
  CHECK(reader.tick() == Delivered::Nothing);
  // The first look's arm is spent by this gap (the beat stands still, so the
  // table is let go), so the arm the wake below uses is the proof's beat.
  CHECK(reader.tick(2 * kBeatTimeout) == Delivered::Neutral);
  CHECK(!reader.source.counters().table_held);
  table.beat();
  CHECK(reader.tick(kPeriod) == Delivered::Neutral); // the proof
  CHECK(reader.source.counters().table_held);
  table.beat();
  CHECK(reader.tick(30 * kFrequency) == Delivered::Neutral);
  CHECK(reader.sample.is_neutral());
}

void a_wake_after_the_first_look_and_before_any_beat_change_shows_the_neutral_frame() {
  const Names names(L"g-first-look");
  Table table(names);
  Reader reader(names);
  CHECK(reader.tick() == Delivered::Nothing);
  table.beat();
  CHECK(reader.tick(30 * kFrequency) == Delivered::Neutral);
  CHECK(reader.sample.is_neutral());
}

void two_wakes_with_a_live_beat_and_no_frame_between_show_the_neutral_frame() {
  const Names names(L"g-two-wakes");
  Table table(names);
  Reader reader(names);
  CHECK(reader.tick() == Delivered::Nothing);
  table.beat();
  CHECK(reader.tick(kTick) == Delivered::Neutral);
  for (int wake = 0; wake < 2; ++wake) {
    table.beat();
    CHECK(reader.tick(30 * kFrequency) == Delivered::Neutral);
    CHECK(reader.sample.is_neutral());
  }
}

// Steps 1.5 s apart (a consumer that holds the streaming thread for longer
// than the beat timeout in every call) over a host whose process is gone.
// The host's beat stops with its last frame (both on the same tick).
void gaps_on_every_step_over_a_dead_table_give_one_allowance() {
  const Names names(L"g-dead");
  Table table(names);
  Reader reader(names);
  uint64_t last = 0;
  {
    Host host(names.frames);
    host.publish(reader.clock.now);
    table.beat();
    CHECK(reader.tick() == Delivered::HostFrame);
    last = reader.clock.now;
  }
  const uint64_t step = kBeatTimeout + kBeatTimeout / 2;
  // The first step after the last frame is a gap armed by it; no later step
  // is armed: the picture from the first step at or after last + step +
  // the allowance.
  const uint64_t picture_from = last + step + kAllowanceTicks;
  for (int i = 0; i < 12; ++i) {
    const Delivered got = reader.tick(step);
    const bool neutral = reader.clock.now < picture_from;
    CHECK(got == (neutral ? Delivered::Neutral : Delivered::NotRunning));
    CHECK(neutral ? reader.sample.is_neutral()
                  : reader.sample.is_not_running());
  }
}

// The host's loop starts ("starting") and feeds for longer than the
// allowance, then stops (its section goes) while its beat goes on; a new
// "starting" header after the last frame's allowance ran out is a new sign: the
// neutral frame for one allowance from that header's tick.
void a_run_fed_past_the_allowance_counts_again_from_a_starting_header() {
  const Names names(L"g-fed-then-starting");
  Table table(names);
  Reader reader(names);
  const uint64_t t0 = reader.clock.now;
  uint64_t shown = t0;
  {
    Host host(names.frames);
    test::set_state(host.section.view, GARIM_HOST_STARTING);
    table.beat();
    CHECK(reader.tick() == Delivered::Neutral); // the loop's first start
    test::set_state(host.section.view, GARIM_HOST_RUNNING);
    for (uint64_t at = kPeriod; at <= kAllowanceTicks + kPeriod;
         at += kPeriod) {
      reader.clock.now = t0 + at;
      host.publish(reader.clock.now);
      table.beat();
      CHECK(reader.tick() == Delivered::HostFrame);
      shown = reader.clock.now;
    }
  }
  for (;;) {
    table.beat();
    if (reader.tick(kPeriod) != Delivered::HostFrame) {
      break;
    }
    shown = reader.clock.now;
  }
  while (reader.clock.now + kPeriod < shown + kAllowanceTicks) {
    table.beat();
    CHECK(reader.tick(kPeriod) == Delivered::Neutral);
  }
  reader.clock.now = shown + kAllowanceTicks;
  table.beat();
  CHECK(reader.tick() == Delivered::NotRunning);
  Host again(names.frames);
  test::set_state(again.section.view, GARIM_HOST_STARTING);
  table.beat();
  CHECK(reader.tick(kPeriod) == Delivered::Neutral);
  const uint64_t header = reader.clock.now;
  while (reader.clock.now + kPeriod < header + kAllowanceTicks) {
    table.beat();
    CHECK(reader.tick(kPeriod) == Delivered::Neutral);
    CHECK(reader.sample.is_neutral());
  }
  reader.clock.now = header + kAllowanceTicks;
  table.beat();
  CHECK(reader.tick() == Delivered::NotRunning);
  CHECK(reader.sample.is_not_running());
}

// The host beat once more after the reader's last look and then died: that
// change arms one more gap, and no more.
void a_beat_after_the_last_frame_of_a_dead_host_gives_at_most_one_more_gap_sign() {
  const Names names(L"g-dead-late-beat");
  Table table(names);
  Reader reader(names);
  uint64_t last = 0;
  {
    Host host(names.frames);
    host.publish(reader.clock.now);
    table.beat();
    CHECK(reader.tick() == Delivered::HostFrame);
    last = reader.clock.now;
  }
  table.beat(); // the host's last beat, after its last frame
  const uint64_t step = kBeatTimeout + kBeatTimeout / 2;
  const uint64_t picture_from = last + 2 * step + kAllowanceTicks;
  for (int i = 0; i < 12; ++i) {
    const Delivered got = reader.tick(step);
    CHECK(got == (reader.clock.now < picture_from ? Delivered::Neutral
                                                  : Delivered::NotRunning));
  }
}

void a_gap_in_a_run_that_never_held_a_table_shows_the_picture() {
  const Names names(L"g-no-table");
  Reader reader(names);
  CHECK(reader.tick() == Delivered::NotRunning);
  CHECK(reader.tick(30 * kFrequency) == Delivered::NotRunning);
  CHECK(reader.sample.is_not_running());
}

// The gap is judged by beat() before its name check and before a refused
// open, so a reader refused the table counts from the beat that saw the
// gap, armed by its host frame alone.
void a_reader_refused_the_table_gets_a_gap_sign_from_a_host_frame_alone() {
  const Names names(L"g-refused");
  Table table(names);
  Reader reader(names, refuse_open);
  {
    Host host(names.frames);
    host.publish(reader.clock.now);
    CHECK(reader.tick() == Delivered::HostFrame);
  }
  reader.clock.now += 30 * kFrequency;
  reader.source.beat(0);
  const uint64_t woke = reader.clock.now;
  reader.clock.now += kPeriod;
  CHECK(reader.source.fill(Format::I420, reader.sample.data(), reader.state) ==
        Delivered::Neutral);
  reader.walk_to(woke + kAllowanceTicks - 1);
  CHECK(reader.tick() == Delivered::Neutral);
  CHECK(reader.tick(1) == Delivered::NotRunning);
  CHECK(!reader.source.counters().counted);
}

// --- The "starting" bit across sections ------------------------------------

// The first host was killed while it said "starting"; its frames name went.
// The next host's "starting" is a new start.
void a_new_host_after_one_killed_while_starting_counts_from_its_own_starting() {
  const Names names(L"s-killed");
  Reader reader(names);
  const uint64_t t0 = reader.clock.now;
  {
    Host first(names.frames);
    test::set_state(first.section.view, GARIM_HOST_STARTING);
    CHECK(reader.tick() == Delivered::Neutral);
  }
  CHECK(reader.tick(kPeriod) == Delivered::Neutral); // the name is gone
  reader.walk_to(t0 + kAllowanceTicks);
  CHECK(reader.tick() == Delivered::NotRunning);
  Host second(names.frames);
  CHECK(second.section.ok);
  test::set_state(second.section.view, GARIM_HOST_STARTING);
  CHECK(reader.tick(kPeriod) == Delivered::Neutral);
  CHECK(reader.sample.is_neutral());
}

// A section present under the name but refused for its label does not say
// the name is gone: "starting" read before and after it is one start.
void a_refused_section_does_not_clear_the_starting_bit() {
  const Names names(L"s-refused");
  Reader reader(names);
  const uint64_t t0 = reader.clock.now;
  auto first = std::make_unique<Host>(names.frames);
  test::set_state(first->section.view, GARIM_HOST_STARTING);
  CHECK(reader.tick() == Delivered::Neutral);
  first.reset();
  auto low = std::make_unique<Host>(
      names.frames,
      test::frames_sddl(test::user_sid_text(), L"S:(ML;;NW;;;LW)"));
  CHECK(low->section.ok);
  CHECK(reader.tick(kPeriod) == Delivered::Neutral);
  CHECK(reader.source.counters().refused_trust >= 1);
  reader.walk_to(t0 + kAllowanceTicks);
  CHECK(reader.tick() == Delivered::NotRunning);
  low.reset();
  Host again(names.frames);
  CHECK(again.section.ok);
  test::set_state(again.section.view, GARIM_HOST_STARTING);
  CHECK(reader.tick(kPeriod) == Delivered::NotRunning);
}

// An event that holds the frames name makes the open fail with another
// error than ERROR_FILE_NOT_FOUND: not an absent section.
void an_event_under_the_frames_name_is_not_an_absent_section() {
  const Names names(L"s-event");
  Reader reader(names);
  const uint64_t t0 = reader.clock.now;
  {
    Host first(names.frames);
    test::set_state(first.section.view, GARIM_HOST_STARTING);
    CHECK(reader.tick() == Delivered::Neutral);
  }
  {
    test::NamedEvent squatter(
        names.frames, test::wake_sddl(test::user_sid_text(), medium_label()));
    CHECK(squatter.ok);
    CHECK(reader.tick(kPeriod) == Delivered::Neutral);
    reader.walk_to(t0 + kAllowanceTicks);
    CHECK(reader.tick() == Delivered::NotRunning);
  }
  Host again(names.frames);
  CHECK(again.section.ok);
  test::set_state(again.section.view, GARIM_HOST_STARTING);
  CHECK(reader.tick(kPeriod) == Delivered::NotRunning);
}

// The filter reopens Frames on every tick while nothing is fresh, so a
// header frozen in "starting" is read from a freshly opened view each tick:
// still one start.
void a_frozen_starting_header_shows_the_picture_after_one_allowance() {
  const Names names(L"s-frozen");
  Host host(names.frames);
  test::set_state(host.section.view, GARIM_HOST_STARTING);
  Reader reader(names);
  const uint64_t t0 = reader.clock.now;
  CHECK(reader.tick() == Delivered::Neutral);
  while (reader.clock.now + kPeriod < t0 + kAllowanceTicks) {
    CHECK(reader.tick(kPeriod) == Delivered::Neutral);
    CHECK(!reader.source.counters().holding);
  }
  reader.clock.now = t0 + kAllowanceTicks;
  CHECK(reader.tick() == Delivered::NotRunning);
  CHECK(reader.sample.is_not_running());
  CHECK(reader.source.counters().opened >= 40);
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
  RUN(a_run_that_finds_readers_starts_nothing);
  RUN(a_stale_beat_with_readers_present_starts_nothing);
  RUN(readers_that_exist_but_are_refused_start_nothing);
  RUN(a_run_that_meets_an_exiting_host_starts_one_when_readers_goes);
  RUN(a_run_that_meets_a_dead_hosts_readers_starts_one_when_it_goes);
  RUN(a_host_that_stops_after_the_runs_first_frame_is_not_started_again);
  RUN(a_run_starts_at_most_one_host);
  RUN(a_new_run_with_no_readers_decides_again);
  RUN(a_run_resumed_after_the_host_quit_during_pause_starts_it);
  RUN(a_stream_restarted_inside_a_run_keeps_its_flags);
  RUN(readers_refused_for_access_starts_nothing);
  RUN(a_name_held_by_another_object_type_starts_nothing);
  RUN(a_lapped_reader_counts_as_served);
  RUN(a_slow_stream_whose_slice_beat_finds_no_readers_still_starts);
  RUN(a_refusal_is_final_for_the_run);
  RUN(a_failed_submit_is_final_for_the_run);
  RUN(not_yet_is_not_final);
  RUN(a_start_begins_the_runs_own_count);
  RUN(a_settle_after_a_pause_and_run_is_ignored);
  RUN(a_pause_and_run_the_thread_never_waited_through_forgets_the_wait);
  RUN(an_absent_table_an_event_of_that_name_and_a_refused_table_are_told_apart);
  RUN(a_tick_while_paused_leaves_the_next_runs_wait_fresh);
  RUN(a_starting_header_alone_counts_as_served);
  RUN(a_wish_is_not_taken_for_an_older_generation);
  RUN(a_resting_host_that_beats_shows_neutral_from_its_first_look);
  RUN(a_dead_table_is_withheld_for_the_bound_then_says_not_running);
  RUN(a_proof_after_the_bound_still_shows_neutral_from_the_first_look);
  RUN(a_full_table_with_a_proof_counts_from_the_first_look);
  RUN(a_refused_table_is_never_withheld);
  RUN(no_table_is_never_withheld);
  RUN(a_table_first_held_mid_run_is_withheld_once);
  RUN(a_stream_restarted_inside_a_run_gets_no_second_first_look);
  RUN(a_host_that_dies_after_its_proof_says_not_running_one_allowance_after_the_first_look);
  RUN(a_served_run_whose_host_stops_and_restarts_shows_the_neutral_frame_not_the_picture);
  RUN(a_run_that_joined_a_feeding_host_shows_neutral_from_a_restarted_hosts_starting_header);
  RUN(frames_that_stop_for_a_run_that_joined_a_feeding_host_show_the_neutral_frame);
  RUN(a_proof_after_the_run_was_served_changes_nothing);
  RUN(a_stopping_header_is_never_withheld);
  RUN(a_withheld_tick_over_a_torn_frames_slot_leaves_the_neutral_frame_in_the_buffer);
  RUN(a_run_with_a_proof_still_starts_the_host_when_the_table_goes);
  RUN(pause_and_run_begin_a_new_first_look);
  RUN(a_suspended_tick_is_never_withheld);
  RUN(a_reclaim_does_not_restart_the_allowance);
  RUN(a_fresh_host_frame_on_the_first_tick_is_never_withheld);
  RUN(a_lapped_reader_is_never_withheld);
  RUN(a_proof_while_host_frames_flow_takes_no_sign);
  RUN(at_one_frame_a_second_the_first_sample_comes_on_the_second_tick);
  RUN(two_sources_on_one_table_each_get_their_proof);
  RUN(a_dead_hosts_table_held_by_others_never_shows_neutral);
  RUN(a_stale_host_frame_after_a_served_first_tick_is_never_withheld);
  RUN(a_word_cleared_inside_the_bound_after_a_proof_leaves_the_proofs_count);
  RUN(a_proof_pending_at_a_let_go_still_counts_from_the_first_look);
  RUN(a_restarted_host_after_a_dead_first_look_counts_its_proof_from_the_first_look);
  RUN(a_flapping_beat_on_one_table_gets_one_allowance);
  RUN(a_stream_restarted_inside_a_served_run_is_never_withheld);
  RUN(a_withheld_tick_over_a_stale_frames_slot_leaves_the_neutral_frame_in_the_buffer);
  RUN(a_tick_of_an_older_generations_thread_after_stop_and_run_follows_the_new_runs_state);
  RUN(a_delivered_not_running_tick_carries_the_picture);
  RUN(a_neutral_tick_carries_the_neutral_frame);
  RUN(a_withheld_tick_leaves_the_neutral_frame);
  RUN(a_host_frame_is_never_drawn_over);
  RUN(a_tick_while_paused_delivers_the_neutral_frame_never_the_picture);
  RUN(a_host_gone_shows_the_picture_one_allowance_after_its_last_frame);
  RUN(a_step_after_a_gap_shows_the_neutral_frame_not_the_picture);
  RUN(a_source_with_no_readers_name_steps_on_every_beat);
  RUN(a_fill_that_comes_first_after_a_gap_is_neutral_not_the_picture);
  RUN(a_wake_before_the_first_frame_of_a_proved_run_shows_the_neutral_frame);
  RUN(a_wake_after_the_first_look_and_before_any_beat_change_shows_the_neutral_frame);
  RUN(two_wakes_with_a_live_beat_and_no_frame_between_show_the_neutral_frame);
  RUN(gaps_on_every_step_over_a_dead_table_give_one_allowance);
  RUN(a_run_fed_past_the_allowance_counts_again_from_a_starting_header);
  RUN(a_beat_after_the_last_frame_of_a_dead_host_gives_at_most_one_more_gap_sign);
  RUN(a_gap_in_a_run_that_never_held_a_table_shows_the_picture);
  RUN(a_reader_refused_the_table_gets_a_gap_sign_from_a_host_frame_alone);
  RUN(a_new_host_after_one_killed_while_starting_counts_from_its_own_starting);
  RUN(a_refused_section_does_not_clear_the_starting_bit);
  RUN(an_event_under_the_frames_name_is_not_an_absent_section);
  RUN(a_frozen_starting_header_shows_the_picture_after_one_allowance);
  return TEST_EXIT_CODE();
}
