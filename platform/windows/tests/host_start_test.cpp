// SPDX-License-Identifier: GPL-3.0-or-later
//
// Starting the host (ADR-0012 item 2, ADR-0021 "Starting the host"). The
// pure part runs over fakes: the rows, the pacing word, the command line and
// the per-run step. The system part reads real tokens the test builds, real
// registry keys under test names, and starts a real child (start_child.exe,
// copied under the host's file name) that reports what it was given.
//
// Where each row is read: the hosted CI runners are a logged-on desktop
// (session 2, a shell window) with account control off, at high integrity
// with the elevation type Default, so no row refuses there and the product
// step runs end to end (HKLM written, a child started through the thread
// pool); the Full type and a filtered medium token are not present there.
// The test guest runs this over SSH in session 0 (no shell window: the
// shell-less row) and, through an interactive scheduled task, on a logged-on
// desktop as an administrator with account control on (run level Limited:
// medium, the Limited type, the session's user; Highest: high, the Full
// type, refused). A real consumer's graph starting a real host is not run.
// The module reference a start in flight holds is not tested: a test
// executable links the filter's code statically, so the pinned module would
// be the test's own image, and Windows has no public count of a module's
// references.

#include "check.h"
#include "garim_transport.h"
#include "host_start.h"
#include "module.h"
#include "start_report.h"

#include <aclapi.h>
#include <tlhelp32.h>
#include <userenv.h>

#include <algorithm>
#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cwchar>
#include <iterator>
#include <memory>
#include <string>
#include <vector>

using namespace garim;

namespace {

// --- The rows ---------------------------------------------------------------

// Facts with values the test sets, each reader counting its calls; `fails`
// names one row whose read fails.
struct FakeFacts {
  DWORD session = 1;
  DWORD rid = SECURITY_MANDATORY_MEDIUM_RID;
  bool app_container = false;
  bool same_user = true;
  TOKEN_ELEVATION_TYPE elevation = TokenElevationTypeLimited;
  bool restricted = false;
  bool virtualized = false;
  Refusal fails = Refusal::None;
  int calls[9] = {};

  static FakeFacts &of(void *self) { return *static_cast<FakeFacts *>(self); }
  bool read(Refusal row) {
    ++calls[static_cast<int>(row)];
    return fails != row;
  }
  int total() const {
    int n = 0;
    for (int c : calls) {
      n += c;
    }
    return n;
  }
  FactSource source() {
    return FactSource{
        this,
        [](void *s, DWORD &id) {
          id = of(s).session;
          return of(s).read(Refusal::SessionZero);
        },
        [](void *s, DWORD &rid) {
          rid = of(s).rid;
          return of(s).read(Refusal::BelowMedium);
        },
        [](void *s, bool &yes) {
          yes = of(s).app_container;
          return of(s).read(Refusal::AppContainer);
        },
        [](void *s, bool &same) {
          same = of(s).same_user;
          return of(s).read(Refusal::OtherUser);
        },
        [](void *s, TOKEN_ELEVATION_TYPE &type) {
          type = of(s).elevation;
          return of(s).read(Refusal::Elevated);
        },
        [](void *s, bool &yes) {
          yes = of(s).restricted;
          return of(s).read(Refusal::Restricted);
        },
        [](void *s, bool &yes) {
          yes = of(s).virtualized;
          return of(s).read(Refusal::Virtualized);
        },
    };
  }
};

// Makes row `row` refuse by its value.
void make_refuse(FakeFacts &f, Refusal row) {
  switch (row) {
  case Refusal::SessionZero:
    f.session = 0;
    break;
  case Refusal::BelowMedium:
    f.rid = SECURITY_MANDATORY_LOW_RID;
    break;
  case Refusal::AppContainer:
    f.app_container = true;
    break;
  case Refusal::OtherUser:
    f.same_user = false;
    break;
  case Refusal::Elevated:
    f.elevation = TokenElevationTypeFull;
    break;
  case Refusal::Restricted:
    f.restricted = true;
    break;
  case Refusal::Virtualized:
    f.virtualized = true;
    break;
  default:
    break;
  }
}

constexpr Refusal kRows[] = {
    Refusal::SessionZero, Refusal::BelowMedium, Refusal::AppContainer,
    Refusal::OtherUser,   Refusal::Elevated,    Refusal::Restricted,
    Refusal::Virtualized,
};

void each_row_refuses_alone() {
  for (const Refusal row : kRows) {
    FakeFacts facts;
    make_refuse(facts, row);
    const Refusal got = first_refusal(facts.source());
    if (got != row) {
      std::printf("  row %d gave %d\n", static_cast<int>(row),
                  static_cast<int>(got));
    }
    CHECK(got == row);
  }
}

void all_rows_passing_is_no_refusal() {
  FakeFacts facts;
  CHECK(first_refusal(facts.source()) == Refusal::None);
  CHECK(facts.total() == 7);
  // With UAC off the elevation type is Default: not refused.
  facts.elevation = TokenElevationTypeDefault;
  facts.rid = SECURITY_MANDATORY_HIGH_RID;
  CHECK(first_refusal(facts.source()) == Refusal::None);
}

void two_refusals_read_only_the_first_fact() {
  for (size_t i = 0; i + 1 < std::size(kRows); ++i) {
    FakeFacts facts;
    make_refuse(facts, kRows[i]);
    make_refuse(facts, kRows[i + 1]);
    CHECK(first_refusal(facts.source()) == kRows[i]);
    CHECK(facts.total() == static_cast<int>(i) + 1);
  }
}

void a_fact_that_cannot_be_read_refuses_at_its_row() {
  for (const Refusal row : kRows) {
    FakeFacts facts;
    facts.fails = row;
    CHECK(first_refusal(facts.source()) == row);
    CHECK(facts.total() == static_cast<int>(row)); // nothing after it read
  }
}

// Named by ADR-0021's confirmation tests: below medium, no start, nothing
// after the integrity row read.
void a_filter_below_medium_starts_no_host() {
  FakeFacts facts;
  facts.rid = SECURITY_MANDATORY_LOW_RID;
  std::atomic<uint64_t> pacing{0};
  std::atomic<uint64_t> under_way{0};
  int submits = 0;
  const StartDeps deps{facts.source(), &submits,
                       [](void *, StartRequest &) { return true; },
                       [](void *n, StartRequest *r) {
                         ++*static_cast<int *>(n);
                         delete r;
                         return true;
                       }};
  uint64_t stamp = 0;
  Refusal reason = Refusal::None;
  CHECK(start_step(5000, 100, pacing, under_way, deps, stamp, reason) ==
        StepOutcome::Refused);
  CHECK(reason == Refusal::BelowMedium && submits == 0 &&
        under_way.load() == 0);
}

// --- Pacing -----------------------------------------------------------------

constexpr uint64_t kGap = 1000;

void the_first_start_is_allowed() {
  std::atomic<uint64_t> word{0};
  CHECK(may_start(5, kGap, word));
  CHECK(word.load() == 5);
  std::atomic<uint64_t> at_zero{0};
  CHECK(may_start(0, kGap, at_zero));
  CHECK(at_zero.load() == 1); // never 0, which means "never started"
}

void a_start_after_the_gap_is_allowed() {
  std::atomic<uint64_t> word{0};
  CHECK(may_start(5000, kGap, word));
  CHECK(may_start(5000 + kGap, kGap, word));
  CHECK(word.load() == 5000 + kGap);
}

void a_second_start_within_the_gap_is_refused() {
  std::atomic<uint64_t> word{0};
  CHECK(may_start(5000, kGap, word));
  CHECK(!may_start(5000 + kGap - 1, kGap, word));
  CHECK(word.load() == 5000);
}

void a_word_stamped_after_now_is_inside_the_gap() {
  std::atomic<uint64_t> word{9000};
  CHECK(!may_start(5000, kGap, word));
  CHECK(word.load() == 9000);
}

void two_callers_sharing_a_word_share_the_gap() {
  std::atomic<uint64_t> word{0};
  CHECK(may_start(5000, kGap, word));  // one filter
  CHECK(!may_start(5001, kGap, word)); // another, same process
  CHECK(may_start(6000, kGap, word));
}

// --- The command line -------------------------------------------------------

const wchar_t *const kFile = GARIM_HOST_FILE_NAME;

// The drive lookup the pure tests pass: M: is a mapped network drive, R: a
// removable one, every other letter a fixed disk. It keeps the root it was
// last asked about.
wchar_t g_asked_root[4] = {};

bool fake_is_fixed(const wchar_t *root) {
  wcsncpy_s(g_asked_root, root, _TRUNCATE);
  switch (root[0]) {
  case L'M':
    return false; // GetDriveTypeW: DRIVE_REMOTE
  case L'R':
    return false; // GetDriveTypeW: DRIVE_REMOVABLE
  default:
    return true;
  }
}

struct Request {
  std::unique_ptr<StartRequest> r{new StartRequest};
  explicit Request(const std::wstring &path) {
    wcsncpy_s(r->path, path.c_str(), _TRUNCATE);
    g_asked_root[0] = L'\0';
  }
  bool build() { return build_command_line(*r, kFile, fake_is_fixed); }
};

void the_line_quotes_the_path_and_ends_with_the_argument() {
  Request q(L"C:\\Program Files\\Garim\\garim-app.exe");
  CHECK(q.build());
  CHECK(std::wstring(q.r->line) ==
        L"\"C:\\Program Files\\Garim\\garim-app.exe\" --started-by-camera");
}

void a_relative_path_is_refused() {
  CHECK(!Request(L"Garim\\garim-app.exe").build());
  CHECK(!Request(L"garim-app.exe").build());
}

void a_drive_relative_path_is_refused() {
  CHECK(!Request(L"C:garim-app.exe").build());
}

void a_rooted_path_without_a_drive_is_refused() {
  CHECK(!Request(L"\\Garim\\garim-app.exe").build());
}

// A host on a share would make the consumer open a network connection.
void a_unc_path_is_refused() {
  CHECK(!Request(L"\\\\server\\share\\Garim\\garim-app.exe").build());
  CHECK(!Request(L"\\\\server\\share\\garim-app.exe").build());
}

void a_long_unc_path_is_refused() {
  CHECK(!Request(L"\\\\?\\UNC\\server\\share\\garim-app.exe").build());
}

void a_quote_in_the_path_is_refused() {
  CHECK(!Request(L"C:\\Gar\"im\\garim-app.exe").build());
}

void a_path_to_another_file_name_is_refused() {
  CHECK(!Request(L"C:\\Garim\\cmd.exe").build());
  CHECK(!Request(L"C:\\Garim\\garim-app.exe.exe").build());
  CHECK(!Request(L"C:\\Garim\\").build());
}

void the_file_name_is_compared_ignoring_case() {
  CHECK(Request(L"C:\\Garim\\GARIM-APP.EXE").build());
}

void a_line_of_exactly_the_limit_is_accepted_and_one_more_refused() {
  // The line is the path, two quotes, a space and the argument; with its
  // NUL exactly kLineChars.
  const size_t fixed = 3 + wcslen(GARIM_STARTED_BY_CAMERA_ARGUMENT) + 1;
  const std::wstring tail = L"\\garim-app.exe";
  const size_t longest = kLineChars - fixed;
  const std::wstring at_limit =
      L"C:\\" + std::wstring(longest - 3 - tail.size(), L'a') + tail;
  CHECK(at_limit.size() == longest);
  Request ok(at_limit);
  CHECK(ok.build());
  CHECK(wcslen(ok.r->line) + 1 == kLineChars);
  const std::wstring over =
      L"C:\\" + std::wstring(longest - 2 - tail.size(), L'a') + tail;
  CHECK(!Request(over).build());
}

void the_directory_is_the_path_up_to_its_last_backslash() {
  Request q(L"C:\\Program Files\\Garim\\garim-app.exe");
  CHECK(q.build());
  CHECK(std::wstring(q.r->directory) == L"C:\\Program Files\\Garim");
}

void a_host_at_a_drives_root_runs_in_the_root() {
  Request q(L"D:\\garim-app.exe");
  CHECK(q.build());
  CHECK(std::wstring(q.r->directory) == L"D:\\");
}

void a_device_path_is_refused() {
  CHECK(!Request(L"\\\\?\\C:\\Garim\\garim-app.exe").build());
  CHECK(!Request(L"\\\\.\\C:\\Garim\\garim-app.exe").build());
}

void a_mapped_network_drive_is_refused() {
  CHECK(!Request(L"M:\\Garim\\garim-app.exe").build());
  CHECK(std::wstring(g_asked_root) == L"M:\\");
}

void a_removable_drive_is_refused() {
  CHECK(!Request(L"R:\\Garim\\garim-app.exe").build());
  CHECK(std::wstring(g_asked_root) == L"R:\\");
}

void a_fixed_drive_is_accepted() {
  Request q(L"C:\\Garim\\garim-app.exe");
  CHECK(q.build());
  CHECK(std::wstring(g_asked_root) == L"C:\\");
}

// The product's own lookup: the system drive is a fixed disk, and a letter
// with no drive behind it is not.
void the_products_lookup_finds_the_system_drive_fixed() {
  wchar_t windows[MAX_PATH];
  CHECK(GetSystemWindowsDirectoryW(windows, MAX_PATH) >= 3);
  const wchar_t system_root[] = {windows[0], L':', L'\\', L'\0'};
  CHECK(drive_is_fixed(system_root));
  const DWORD drives = GetLogicalDrives();
  for (int i = 25; i >= 0; --i) {
    if ((drives & (1u << i)) == 0) {
      const wchar_t absent[] = {static_cast<wchar_t>(L'A' + i), L':', L'\\',
                                L'\0'};
      CHECK(!drive_is_fixed(absent));
      break;
    }
  }
}

// --- The per-run step -------------------------------------------------------

// A step's dependencies with counters; the path reader and the submitter
// answer as told. The submitter takes the request (a real one queues it; a
// fake deletes it), so the test leaks nothing.
struct Step {
  FakeFacts facts;
  bool path_ok = true;
  bool submit_ok = true;
  int path_reads = 0;
  int submits = 0;
  uint64_t submitted_stamp = 0;
  std::atomic<uint64_t> pacing{0};
  std::atomic<uint64_t> under_way{0};
  uint64_t stamp = 0;
  Refusal reason = Refusal::None;

  static Step &of(void *self) { return *static_cast<Step *>(self); }
  StepOutcome run(uint64_t now) {
    const StartDeps deps{facts.source(), this,
                         [](void *s, StartRequest &) {
                           ++of(s).path_reads;
                           return of(s).path_ok;
                         },
                         [](void *s, StartRequest *r) {
                           ++of(s).submits;
                           of(s).submitted_stamp = r->stamp;
                           if (of(s).submit_ok) {
                             delete r;
                           }
                           return of(s).submit_ok;
                         }};
    return start_step(now, kGap, pacing, under_way, deps, stamp, reason);
  }
};

void pacing_is_asked_before_anything_is_read() {
  Step step;
  step.pacing = 5000;
  CHECK(step.run(5001) == StepOutcome::NotYet);
  CHECK(step.facts.total() == 0 && step.path_reads == 0 && step.submits == 0);
}

void a_refusal_reads_no_path_and_submits_nothing() {
  Step step;
  step.facts.elevation = TokenElevationTypeFull;
  CHECK(step.run(5000) == StepOutcome::Refused);
  CHECK(step.reason == Refusal::Elevated);
  CHECK(step.path_reads == 0 && step.submits == 0 &&
        step.under_way.load() == 0);
  CHECK(step.pacing.load() == 5000); // the gap is used
}

void no_path_is_a_refusal() {
  Step step;
  step.path_ok = false;
  CHECK(step.run(5000) == StepOutcome::Refused);
  CHECK(step.reason == Refusal::NoPath && step.submits == 0 &&
        step.under_way.load() == 0);
}

void a_start_stamps_the_word_and_submits() {
  Step step;
  CHECK(step.run(5000) == StepOutcome::Submitted);
  CHECK(step.stamp == 5000 && step.under_way.load() == 5000 &&
        step.submitted_stamp == 5000 && step.pacing.load() == 5000);
  CHECK(step.reason == Refusal::None);
}

void a_failed_submit_clears_the_word() {
  Step step;
  step.submit_ok = false;
  CHECK(step.run(5000) == StepOutcome::SubmitFailed);
  CHECK(step.under_way.load() == 0 && step.submits == 1);
  CHECK(step.pacing.load() == 5000);
}

// --- The registry -----------------------------------------------------------

// A key of this process's own under HKCU\Software, deleted on destruction.
struct TestKey {
  std::wstring path;
  HKEY root;
  REGSAM view;
  explicit TestKey(const wchar_t *tag, HKEY under = HKEY_CURRENT_USER,
                   REGSAM wow = 0)
      : root(under), view(wow) {
    wchar_t name[128];
    swprintf_s(name, L"SOFTWARE\\GarimTest-%lu-%ls", GetCurrentProcessId(),
               tag);
    path = name;
  }
  // Writes `bytes` raw as `type` under the value HostPath; false if the key
  // cannot be made.
  LSTATUS write(DWORD type, const void *bytes, DWORD size) const {
    HKEY key = nullptr;
    LSTATUS status =
        RegCreateKeyExW(root, path.c_str(), 0, nullptr, 0, KEY_SET_VALUE | view,
                        nullptr, &key, nullptr);
    if (status != ERROR_SUCCESS) {
      return status;
    }
    status = RegSetValueExW(key, L"HostPath", 0, type,
                            static_cast<const BYTE *>(bytes), size);
    RegCloseKey(key);
    return status;
  }
  LSTATUS write_string(DWORD type, const std::wstring &text) const {
    return write(type, text.c_str(),
                 static_cast<DWORD>((text.size() + 1) * sizeof(wchar_t)));
  }
  ~TestKey() { RegDeleteKeyExW(root, path.c_str(), view, 0); }
  bool read(StartRequest &request) const {
    return read_host_path(root, path.c_str(), L"HostPath", request);
  }
};

void a_string_value_is_read() {
  TestKey key(L"string");
  CHECK(key.write_string(REG_SZ, L"C:\\Garim\\garim-app.exe") == ERROR_SUCCESS);
  auto request = std::make_unique<StartRequest>();
  CHECK(key.read(*request));
  CHECK(std::wstring(request->path) == L"C:\\Garim\\garim-app.exe");
}

void a_missing_value_is_no_path() {
  TestKey key(L"missing");
  auto request = std::make_unique<StartRequest>();
  CHECK(!key.read(*request)); // no key
  const DWORD other = 1;
  HKEY made = nullptr;
  CHECK(RegCreateKeyExW(HKEY_CURRENT_USER, key.path.c_str(), 0, nullptr, 0,
                        KEY_SET_VALUE, nullptr, &made,
                        nullptr) == ERROR_SUCCESS);
  RegSetValueExW(made, L"Other", 0, REG_DWORD,
                 reinterpret_cast<const BYTE *>(&other), sizeof(other));
  RegCloseKey(made);
  CHECK(!key.read(*request)); // a key without the value
}

void a_dword_value_is_no_path() {
  TestKey key(L"dword");
  const DWORD value = 7;
  CHECK(key.write(REG_DWORD, &value, sizeof(value)) == ERROR_SUCCESS);
  auto request = std::make_unique<StartRequest>();
  CHECK(!key.read(*request));
}

void an_expand_string_value_is_no_path() {
  TestKey key(L"expand");
  CHECK(key.write_string(REG_EXPAND_SZ,
                         L"%ProgramFiles%\\Garim\\garim-app.exe") ==
        ERROR_SUCCESS);
  auto request = std::make_unique<StartRequest>();
  CHECK(!key.read(*request));
}

void a_value_without_its_terminator_is_read_terminated() {
  TestKey key(L"unterminated");
  const std::wstring text = L"C:\\Garim\\garim-app.exe";
  CHECK(key.write(REG_SZ, text.c_str(),
                  static_cast<DWORD>(text.size() * sizeof(wchar_t))) ==
        ERROR_SUCCESS);
  auto request = std::make_unique<StartRequest>();
  std::fill(std::begin(request->path), std::end(request->path), L'x');
  CHECK(key.read(*request));
  CHECK(std::wstring(request->path) == text);
}

void a_value_of_the_largest_size_is_read_and_one_more_refused() {
  TestKey key(L"largest");
  // sizeof(path) bytes with its terminator: kLineChars - 1 characters.
  const std::wstring largest(kLineChars - 1, L'a');
  CHECK(key.write_string(REG_SZ, largest) == ERROR_SUCCESS);
  auto request = std::make_unique<StartRequest>();
  CHECK(key.read(*request));
  CHECK(wcslen(request->path) == kLineChars - 1);
  CHECK(key.write_string(REG_SZ, largest + L"a") == ERROR_SUCCESS);
  CHECK(!key.read(*request));
}

// RegGetValueW returns the whole value; the path is what precedes the first
// NUL, and that string passes or fails the command line on its own merits.
void a_value_with_an_embedded_nul_is_cut_at_it() {
  TestKey key(L"nul");
  const wchar_t passes[] = L"C:\\Garim\\garim-app.exe\0D:\\other.exe";
  CHECK(key.write(REG_SZ, passes, sizeof(passes)) == ERROR_SUCCESS);
  Request q(L"");
  CHECK(key.read(*q.r));
  CHECK(std::wstring(q.r->path) == L"C:\\Garim\\garim-app.exe");
  CHECK(q.build());
  const wchar_t fails[] = L"C:\\Garim\\cmd.exe\0\\garim-app.exe";
  CHECK(key.write(REG_SZ, fails, sizeof(fails)) == ERROR_SUCCESS);
  CHECK(key.read(*q.r));
  CHECK(std::wstring(q.r->path) == L"C:\\Garim\\cmd.exe");
  CHECK(!q.build());
}

bool in_ci() {
  char value[8] = {};
  size_t length = 0;
  return getenv_s(&length, value, "CI") == 0 && length > 0;
}

// The key is written in HKLM's 64-bit view (HKLM\SOFTWARE is redirected for
// a 32-bit process, "Registry Keys Affected by WOW64"); the read must find
// it from every build, the x86 one included.
void the_64_bit_view_is_read_from_an_x86_build() {
  TestKey key(L"view", HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY);
  const LSTATUS written = key.write_string(REG_SZ, L"C:\\Garim\\garim-app.exe");
  if (written != ERROR_SUCCESS) {
    std::printf("  NOT TESTED here: cannot write HKLM (error %ld)%s\n",
                static_cast<long>(written),
                in_ci() ? "; CI must run elevated" : "");
    CHECK(!in_ci());
    return;
  }
#ifdef _WIN64
  std::printf("  (a 64-bit build: the view is its own)\n");
#else
  std::printf("  (an x86 build: the key is not in WOW6432Node)\n");
#endif
  auto request = std::make_unique<StartRequest>();
  CHECK(read_host_path(HKEY_LOCAL_MACHINE, key.path.c_str(), L"HostPath",
                       *request));
  CHECK(std::wstring(request->path) == L"C:\\Garim\\garim-app.exe");
}

void with_no_path_value_nothing_is_submitted() {
  TestKey key(L"switch"); // never written: the switch is off
  Step step;
  struct Context {
    Step *step;
    const TestKey *key;
  } context{&step, &key};
  const StartDeps deps{step.facts.source(), &context,
                       [](void *c, StartRequest &r) {
                         auto *ctx = static_cast<Context *>(c);
                         return ctx->key->read(r) &&
                                build_command_line(r, kFile, fake_is_fixed);
                       },
                       [](void *c, StartRequest *r) {
                         ++static_cast<Context *>(c)->step->submits;
                         delete r;
                         return true;
                       }};
  CHECK(start_step(5000, kGap, step.pacing, step.under_way, deps, step.stamp,
                   step.reason) == StepOutcome::Refused);
  CHECK(step.reason == Refusal::NoPath && step.submits == 0 &&
        step.under_way.load() == 0);
}

void the_product_reads_hklm_and_the_generated_names() {
  const ProductTarget target = product_target();
  CHECK(target.root == HKEY_LOCAL_MACHINE);
  CHECK(std::wstring(target.key) == GARIM_HOST_PATH_KEY);
  CHECK(std::wstring(target.value) == GARIM_HOST_PATH_VALUE);
  CHECK(std::wstring(target.file_name) == GARIM_HOST_FILE_NAME);
  CHECK(std::wstring(GARIM_HOST_PATH_KEY) == L"SOFTWARE\\Garim");
}

// --- The system part: real tokens -------------------------------------------

// Options for runs that know what the token should read (the guest's
// launchers, whose environment is not the test's): `--expect-integrity
// <rid>` (else GARIM_TEST_EXPECT_INTEGRITY), `--expect-virtualized`,
// `--facts-only` (the token tests alone) and `--out <file>` (the output to
// that file, for a process started with no console).
struct Options {
  DWORD expect_integrity = 0;
  bool has_integrity = false;
  bool expect_virtualized = false;
  bool facts_only = false;
};
Options g_options;

// Closes a token or process handle on destruction.
struct Owned {
  HANDLE handle = nullptr;
  Owned() = default;
  explicit Owned(HANDLE h) : handle(h) {}
  Owned(const Owned &) = delete;
  Owned &operator=(const Owned &) = delete;
  ~Owned() {
    if (handle != nullptr) {
      CloseHandle(handle);
    }
  }
};

HANDLE own_token(DWORD access) {
  HANDLE raw = nullptr;
  return OpenProcessToken(GetCurrentProcess(), access, &raw) ? raw : nullptr;
}

DWORD session_of(HANDLE token) {
  DWORD session = 0;
  DWORD needed = 0;
  GetTokenInformation(token, TokenSessionId, &session, sizeof(session),
                      &needed);
  return session;
}

// The product's readers over `token`, each read once (not lazily), for the
// printed line and the assertions; and first_refusal over the same.
struct ReadFacts {
  bool ok[7] = {};
  DWORD session = 0;
  DWORD rid = 0;
  bool app_container = false;
  bool same_user = false;
  TOKEN_ELEVATION_TYPE elevation = TokenElevationTypeDefault;
  bool restricted = false;
  bool virtualized = false;
  Refusal refusal = Refusal::None;
  explicit ReadFacts(HANDLE token) {
    TokenFacts facts{token, session_of(token)};
    const FactSource f = token_fact_source(facts);
    ok[0] = f.session(f.context, session);
    ok[1] = f.integrity(f.context, rid);
    ok[2] = f.app_container(f.context, app_container);
    ok[3] = f.session_user(f.context, same_user);
    ok[4] = f.elevation(f.context, elevation);
    ok[5] = f.restricted(f.context, restricted);
    ok[6] = f.virtualized(f.context, virtualized);
    refusal = first_refusal(f);
  }
  void print(const char *what) const {
    const char *unread = "(unread)";
    std::printf("  %s: session=%lu%s integrity=0x%lx%s app_container=%d%s "
                "session_user=%d%s elevation_type=%d%s restricted=%d%s "
                "virtualized=%d%s first_refusal=%d\n",
                what, session, ok[0] ? "" : unread, rid, ok[1] ? "" : unread,
                app_container, ok[2] ? "" : unread, same_user,
                ok[3] ? "" : unread, static_cast<int>(elevation),
                ok[4] ? "" : unread, restricted, ok[5] ? "" : unread,
                virtualized, ok[6] ? "" : unread, static_cast<int>(refusal));
  }
};

using GetShellWindowFn = HWND WINAPI();

bool a_shell_window_exists() {
  HMODULE user32 =
      LoadLibraryExW(L"user32.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
  auto *shell =
      user32 == nullptr
          ? nullptr
          : reinterpret_cast<GetShellWindowFn *>(reinterpret_cast<void *>(
                GetProcAddress(user32, "GetShellWindow")));
  return shell != nullptr && shell() != nullptr;
}

JOBOBJECT_BASIC_LIMIT_INFORMATION own_job_limits(bool &in_job) {
  BOOL in = FALSE;
  IsProcessInJob(GetCurrentProcess(), nullptr, &in);
  in_job = in != FALSE;
  JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
  if (in_job) {
    QueryInformationJobObject(nullptr, JobObjectExtendedLimitInformation,
                              &limits, sizeof(limits), nullptr);
  }
  return limits.BasicLimitInformation;
}

// Every reader's value for this process, and the runner's job, on every
// run: CI's runner is described from this line, not assumed.
void the_runners_facts_are_printed() {
  Owned token(own_token(TOKEN_QUERY));
  CHECK(token.handle != nullptr);
  ReadFacts(token.handle).print("this process");
  bool in_job = false;
  const JOBOBJECT_BASIC_LIMIT_INFORMATION limits = own_job_limits(in_job);
  std::printf("  shell window: %d; in a job: %d, limits 0x%lx, priority "
              "class 0x%lx\n",
              a_shell_window_exists(), in_job, limits.LimitFlags,
              limits.PriorityClass);
}

void a_restricted_copy_of_the_token_reads_as_restricted() {
  Owned own(own_token(TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY));
  BYTE everyone[SECURITY_MAX_SID_SIZE];
  DWORD size = sizeof(everyone);
  CHECK(CreateWellKnownSid(WinWorldSid, nullptr, everyone, &size));
  SID_AND_ATTRIBUTES restricting{everyone, 0};
  HANDLE raw = nullptr;
  CHECK(CreateRestrictedToken(own.handle, 0, 0, nullptr, 0, nullptr, 1,
                              &restricting, &raw));
  Owned restricted(raw);
  const ReadFacts facts(restricted.handle);
  facts.print("a restricted copy");
  CHECK(facts.ok[5] && facts.restricted);
  CHECK(facts.refusal != Refusal::None);
  const ReadFacts plain(own.handle);
  CHECK(plain.ok[5] && !plain.restricted);
}

void a_low_copy_of_the_token_reads_as_low() {
  Owned own(own_token(TOKEN_DUPLICATE | TOKEN_QUERY));
  HANDLE raw = nullptr;
  CHECK(DuplicateTokenEx(own.handle,
                         TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_DUPLICATE,
                         nullptr, SecurityImpersonation, TokenPrimary, &raw));
  Owned low(raw);
  BYTE sid[SECURITY_MAX_SID_SIZE];
  DWORD size = sizeof(sid);
  CHECK(CreateWellKnownSid(WinLowLabelSid, nullptr, sid, &size));
  TOKEN_MANDATORY_LABEL label{};
  label.Label.Attributes = SE_GROUP_INTEGRITY;
  label.Label.Sid = sid;
  CHECK(SetTokenInformation(low.handle, TokenIntegrityLevel, &label,
                            sizeof(label) + GetLengthSid(sid)));
  const ReadFacts facts(low.handle);
  facts.print("a low copy");
  CHECK(facts.ok[1] && facts.rid == SECURITY_MANDATORY_LOW_RID);
  CHECK(facts.refusal != Refusal::None);
}

bool expected_integrity(DWORD &rid) {
  if (g_options.has_integrity) {
    rid = g_options.expect_integrity;
    return true;
  }
  char value[32] = {};
  size_t length = 0;
  if (getenv_s(&length, value, "GARIM_TEST_EXPECT_INTEGRITY") != 0 ||
      length == 0) {
    return false;
  }
  rid = std::strtoul(value, nullptr, 0);
  return true;
}

void the_tokens_integrity_is_what_the_job_measured() {
  Owned token(own_token(TOKEN_QUERY));
  const ReadFacts facts(token.handle);
  DWORD expected = 0;
  if (!expected_integrity(expected)) {
    std::printf("  %s: GARIM_TEST_EXPECT_INTEGRITY is not set. It must hold "
                "the integrity RID that `whoami /groups` reports for this "
                "job, the independent measurement the reader's 0x%lx is "
                "compared with\n",
                in_ci() ? "FAILED" : "NOT TESTED here", facts.rid);
    CHECK(!in_ci());
    return;
  }
  std::printf("  expected 0x%lx, read 0x%lx\n", expected, facts.rid);
  CHECK(facts.ok[1] && facts.rid == expected);
}

// Session 0 over SSH (the guest's service runs): no shell window, so the
// row reads "another user".
void without_a_shell_the_user_reads_as_another() {
  Owned token(own_token(TOKEN_QUERY));
  if (a_shell_window_exists()) {
    std::printf("  NOT TESTED here: a shell window exists (a logged-on "
                "desktop), so there is no shell-less session to read\n");
    return;
  }
  CHECK(!session_user_is(token.handle));
}

// A logged-on desktop (the hosted CI runners, the guest's desktop session):
// the test runs as the shell's user, so its own token is the session's user.
// The runners are such a desktop (shell window 1, session 2), so under CI a
// missing shell window fails.
void on_a_desktop_the_users_own_token_is_the_sessions_user() {
  Owned token(own_token(TOKEN_QUERY));
  if (!a_shell_window_exists()) {
    std::printf("  %s: no shell window (session 0 or no logged-on "
                "desktop), so the positive row cannot be read\n",
                in_ci() ? "FAILED" : "NOT TESTED here");
    CHECK(!in_ci());
    return;
  }
  CHECK(session_user_is(token.handle));
}

std::wstring child_directory();
std::wstring child_image();
bool prepare_child_image();

// Grants ALL APPLICATION PACKAGES read and execute on `path` (and below it,
// for a directory), so an AppContainer process can load the image.
DWORD grant_packages(const std::wstring &path) {
  PACL old_dacl = nullptr;
  PSECURITY_DESCRIPTOR descriptor = nullptr;
  DWORD error = GetNamedSecurityInfoW(path.c_str(), SE_FILE_OBJECT,
                                      DACL_SECURITY_INFORMATION, nullptr,
                                      nullptr, &old_dacl, nullptr, &descriptor);
  if (error != ERROR_SUCCESS) {
    return error;
  }
  BYTE sid[SECURITY_MAX_SID_SIZE];
  DWORD size = sizeof(sid);
  CreateWellKnownSid(WinBuiltinAnyPackageSid, nullptr, sid, &size);
  EXPLICIT_ACCESSW access{};
  access.grfAccessPermissions = GENERIC_READ | GENERIC_EXECUTE;
  access.grfAccessMode = GRANT_ACCESS;
  access.grfInheritance = SUB_CONTAINERS_AND_OBJECTS_INHERIT;
  access.Trustee.TrusteeForm = TRUSTEE_IS_SID;
  access.Trustee.ptstrName = reinterpret_cast<LPWSTR>(sid);
  PACL new_dacl = nullptr;
  error = SetEntriesInAclW(1, &access, old_dacl, &new_dacl);
  if (error == ERROR_SUCCESS) {
    error = SetNamedSecurityInfoW(const_cast<wchar_t *>(path.c_str()),
                                  SE_FILE_OBJECT, DACL_SECURITY_INFORMATION,
                                  nullptr, nullptr, new_dacl, nullptr);
  }
  LocalFree(new_dacl);
  LocalFree(descriptor);
  return error;
}

// Starts the copied child in `container`, suspended, and reads its token.
void read_an_app_container_child(PSID container) {
  SECURITY_CAPABILITIES capabilities{};
  capabilities.AppContainerSid = container;
  SIZE_T size = 0;
  InitializeProcThreadAttributeList(nullptr, 1, 0, &size);
  std::unique_ptr<BYTE[]> bytes(new BYTE[size]);
  auto *list = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(bytes.get());
  CHECK(InitializeProcThreadAttributeList(list, 1, 0, &size));
  CHECK(UpdateProcThreadAttribute(
      list, 0, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &capabilities,
      sizeof(capabilities), nullptr, nullptr));
  STARTUPINFOEXW startup{};
  startup.StartupInfo.cb = sizeof(startup);
  startup.lpAttributeList = list;
  PROCESS_INFORMATION info{};
  std::wstring line = L"\"" + child_image() + L"\"";
  const BOOL started =
      CreateProcessW(child_image().c_str(), line.data(), nullptr, nullptr,
                     FALSE, CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT,
                     nullptr, nullptr, &startup.StartupInfo, &info);
  std::printf("  CreateProcessW (AppContainer, suspended): %d, error %lu\n",
              started, started ? 0 : GetLastError());
  DeleteProcThreadAttributeList(list);
  if (!started) {
    CHECK(!in_ci());
    return;
  }
  HANDLE raw = nullptr;
  CHECK(OpenProcessToken(info.hProcess, TOKEN_QUERY, &raw));
  Owned child(raw);
  const ReadFacts facts(child.handle);
  facts.print("an AppContainer child");
  CHECK(facts.ok[2] && facts.app_container);
  CHECK(facts.refusal != Refusal::None);
  TerminateProcess(info.hProcess, 1);
  WaitForSingleObject(info.hProcess, INFINITE);
  CloseHandle(info.hThread);
  CloseHandle(info.hProcess);
}

void an_app_container_childs_token_reads_as_app_container() {
  const wchar_t *profile = L"garim.test.host-start";
  std::printf("  DeleteAppContainerProfile (before): 0x%08lx\n",
              static_cast<unsigned long>(DeleteAppContainerProfile(profile)));
  PSID container = nullptr;
  const HRESULT created = CreateAppContainerProfile(
      profile, L"Garim test", L"Garim test", nullptr, 0, &container);
  std::printf("  CreateAppContainerProfile: 0x%08lx\n",
              static_cast<unsigned long>(created));
  if (FAILED(created) || !prepare_child_image()) {
    std::printf("  cannot create the profile or the image\n");
    CHECK(!in_ci());
    if (SUCCEEDED(created)) {
      FreeSid(container);
      DeleteAppContainerProfile(profile);
    }
    return;
  }
  std::printf("  grant on the directory: %lu, on the image: %lu\n",
              grant_packages(child_directory()), grant_packages(child_image()));
  read_an_app_container_child(container);
  FreeSid(container);
  std::printf("  DeleteAppContainerProfile (after): 0x%08lx\n",
              static_cast<unsigned long>(DeleteAppContainerProfile(profile)));
}

void the_elevation_type_agrees_with_the_linked_token() {
  Owned token(own_token(TOKEN_QUERY));
  const ReadFacts facts(token.handle);
  TOKEN_LINKED_TOKEN linked{};
  DWORD needed = 0;
  const BOOL has_linked = GetTokenInformation(token.handle, TokenLinkedToken,
                                              &linked, sizeof(linked), &needed);
  const DWORD error = has_linked ? ERROR_SUCCESS : GetLastError();
  if (has_linked) {
    CloseHandle(linked.LinkedToken);
  }
  std::printf("  elevation type %d; TokenLinkedToken: %d, error %lu\n",
              static_cast<int>(facts.elevation), has_linked, error);
  CHECK(facts.ok[4]);
  CHECK(has_linked || error == ERROR_NO_SUCH_LOGON_SESSION);
  CHECK((facts.elevation == TokenElevationTypeDefault) == !has_linked);
}

// A reader that read the 0/1 TokenElevation instead would give 0 here, on
// any runner.
void a_filtered_copy_reads_a_valid_elevation_type() {
  Owned own(own_token(TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY));
  HANDLE raw = nullptr;
  CHECK(CreateRestrictedToken(own.handle, LUA_TOKEN, 0, nullptr, 0, nullptr, 0,
                              nullptr, &raw));
  Owned filtered(raw);
  const ReadFacts facts(filtered.handle);
  facts.print("a filtered (LUA) copy");
  CHECK(facts.ok[4]);
  CHECK(facts.elevation == TokenElevationTypeDefault ||
        facts.elevation == TokenElevationTypeFull ||
        facts.elevation == TokenElevationTypeLimited);
}

// A token with virtualization enabled needs TokenVirtualizationAllowed,
// which only a holder of SeCreateTokenPrivilege can set; the guest starts
// this test with such a token and --expect-virtualized, and there the
// reader is asserted.
void the_virtualization_reader_reads_an_enabled_token() {
  Owned own(own_token(TOKEN_DUPLICATE | TOKEN_QUERY));
  HANDLE raw = nullptr;
  DuplicateTokenEx(own.handle,
                   TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_DUPLICATE,
                   nullptr, SecurityImpersonation, TokenPrimary, &raw);
  Owned copy(raw);
  // SetTokenInformation succeeds and changes nothing while the token does
  // not allow virtualization, so "built" is judged by the allowance.
  DWORD enable = 1;
  DWORD allowed = 0;
  DWORD needed = 0;
  const bool built =
      copy.handle != nullptr &&
      SetTokenInformation(copy.handle, TokenVirtualizationEnabled, &enable,
                          sizeof(enable)) != FALSE &&
      GetTokenInformation(copy.handle, TokenVirtualizationAllowed, &allowed,
                          sizeof(allowed), &needed) != FALSE &&
      allowed != 0;
  if (built) {
    const ReadFacts facts(copy.handle);
    facts.print("a copy with virtualization enabled");
    CHECK(facts.ok[6] && facts.virtualized);
    CHECK(facts.refusal != Refusal::None);
  }
  if (g_options.expect_virtualized) {
    Owned token(own_token(TOKEN_QUERY));
    const ReadFacts facts(token.handle);
    facts.print("this process, started virtualized");
    CHECK(facts.ok[6] && facts.virtualized);
    CHECK(facts.refusal != Refusal::None);
    return;
  }
  if (!built) {
    std::printf("  NOT TESTED here: the registry-virtualization reader (a "
                "token with virtualization enabled cannot be built by this "
                "test); asserted in the guest row \"virtualized launcher\"\n");
  }
}

// --- The system part: real starts -------------------------------------------

// Where the child is copied: %TEMP%\garim-start-<pid>\garim-app.exe, so its
// name passes build_command_line and its directory is not the test's.
std::wstring child_directory() {
  wchar_t temp[MAX_PATH];
  const DWORD length = GetTempPathW(MAX_PATH, temp);
  wchar_t directory[MAX_PATH];
  swprintf_s(directory, L"%.*lsgarim-start-%lu", static_cast<int>(length), temp,
             GetCurrentProcessId());
  return directory;
}

std::wstring child_image() {
  return child_directory() + L"\\" + GARIM_HOST_FILE_NAME;
}

// The helper executables are found beside this test's own image (the build
// puts them there; a copy of the three elsewhere, as the guest's desktop
// runs make, works the same way).
std::wstring beside_this_test(const wchar_t *file_name) {
  wchar_t path[MAX_PATH];
  const DWORD length = GetModuleFileNameW(nullptr, path, MAX_PATH);
  std::wstring directory(path, length < MAX_PATH ? length : 0);
  directory.resize(directory.find_last_of(L'\\') + 1);
  return directory + file_name;
}

bool g_image_ready = false;

// Removes this test's directories left by runs that have ended (an image
// can stay locked for a moment after its process ended, as an antivirus
// scan holds it, and the run's own removal then fails).
void remove_ended_runs_directories() {
  wchar_t temp[MAX_PATH];
  const DWORD length = GetTempPathW(MAX_PATH, temp);
  const std::wstring root(temp, length);
  WIN32_FIND_DATAW found{};
  HANDLE search = FindFirstFileW((root + L"garim-start-*").c_str(), &found);
  if (search == INVALID_HANDLE_VALUE) {
    return;
  }
  do {
    const DWORD pid = std::wcstoul(found.cFileName + 12, nullptr, 10);
    // A process that has ended may still be referenced (and so openable).
    Owned process(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid));
    DWORD code = STILL_ACTIVE;
    const bool ended =
        process.handle == nullptr
            ? GetLastError() == ERROR_INVALID_PARAMETER
            : GetExitCodeProcess(process.handle, &code) && code != STILL_ACTIVE;
    if (pid == GetCurrentProcessId() || ended) {
      const std::wstring directory = root + found.cFileName;
      DeleteFileW((directory + L"\\" + GARIM_HOST_FILE_NAME).c_str());
      RemoveDirectoryW(directory.c_str());
    }
  } while (FindNextFileW(search, &found));
  FindClose(search);
}

bool prepare_child_image() {
  if (g_image_ready) {
    return true;
  }
  remove_ended_runs_directories(); // a leftover of this pid's name included
  if (!CreateDirectoryW(child_directory().c_str(), nullptr) ||
      !CopyFileW(beside_this_test(L"" GARIM_START_CHILD).c_str(),
                 child_image().c_str(), FALSE)) {
    std::printf("  cannot copy the child: error %lu\n", GetLastError());
    return false;
  }
  g_image_ready = true;
  return true;
}

// The report section, its events, the inheritable event, and every child
// started; the children end when `done` is set or this process exits.
struct Children {
  HANDLE section = nullptr;
  HANDLE report = nullptr;
  HANDLE done = nullptr;
  HANDLE inheritable = nullptr;
  test::StartReport *view = nullptr;
  std::vector<HANDLE> processes;
  uint32_t number = 0;
};
Children g_children;

bool set_up_children() {
  wchar_t section_name[64];
  wchar_t report_name[64];
  wchar_t done_name[64];
  test::report_names(GetCurrentProcessId(), section_name, report_name,
                     done_name);
  Children &c = g_children;
  c.section = CreateFileMappingW(INVALID_HANDLE_VALUE, nullptr, PAGE_READWRITE,
                                 0, sizeof(test::StartReport), section_name);
  c.report = CreateEventW(nullptr, FALSE, FALSE, report_name);
  c.done = CreateEventW(nullptr, TRUE, FALSE, done_name);
  SECURITY_ATTRIBUTES inherit{sizeof(inherit), nullptr, TRUE};
  c.inheritable = CreateEventW(&inherit, TRUE, FALSE, nullptr);
  if (c.section == nullptr || c.report == nullptr || c.done == nullptr ||
      c.inheritable == nullptr || !prepare_child_image()) {
    return false;
  }
  c.view = static_cast<test::StartReport *>(MapViewOfFile(
      c.section, FILE_MAP_WRITE, 0, 0, sizeof(test::StartReport)));
  if (c.view == nullptr) {
    return false;
  }
  c.view->inherited_handle =
      static_cast<uint64_t>(reinterpret_cast<uintptr_t>(c.inheritable));
  // What a consumer may hand down and the host must not get.
  SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
  SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
  SetEnvironmentVariableW(L"GARIM_START_TEST", L"1");
  return true;
}

// The copied image's processes, with their exit codes, for a child that
// never reported.
void print_unreported_children() {
  HANDLE snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
  PROCESSENTRY32W entry{};
  entry.dwSize = sizeof(entry);
  for (BOOL more = Process32FirstW(snapshot, &entry); more;
       more = Process32NextW(snapshot, &entry)) {
    if (_wcsicmp(entry.szExeFile, GARIM_HOST_FILE_NAME) != 0) {
      continue;
    }
    Owned process(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE,
                              entry.th32ProcessID));
    wchar_t image[MAX_PATH];
    DWORD size = MAX_PATH;
    DWORD code = 0;
    if (process.handle != nullptr &&
        QueryFullProcessImageNameW(process.handle, 0, image, &size) &&
        _wcsicmp(image, child_image().c_str()) == 0) {
      GetExitCodeProcess(process.handle, &code);
      std::printf("  child %lu exit code 0x%lx\n", entry.th32ProcessID, code);
    }
  }
  CloseHandle(snapshot);
}

// Waits (bounded: an event, not a sleep) for the report of start `number`
// and keeps the child's handle; false, printed, when none came.
bool await_report(uint32_t number, test::StartReport &out) {
  if (WaitForSingleObject(g_children.report, 30000) != WAIT_OBJECT_0) {
    print_unreported_children();
    std::printf("  no report within 30 s: the child could not start on "
                "winsta0\\Default or failed its DLL initialisation\n");
    return false;
  }
  MemoryBarrier();
  out = *g_children.view;
  HANDLE child = OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                             FALSE, out.pid);
  if (child != nullptr) {
    g_children.processes.push_back(child);
  }
  return out.reported_number == number;
}

uint32_t next_start() {
  const uint32_t number = ++g_children.number;
  g_children.view->start_number = number;
  ResetEvent(g_children.report);
  return number;
}

// One start through the product's start(), and the child's report.
bool start_child(test::StartReport &out) {
  if (g_children.view == nullptr) {
    std::printf("  the children's objects could not be set up\n");
    return false;
  }
  const uint32_t number = next_start();
  auto request = std::make_unique<StartRequest>();
  wcsncpy_s(request->path, child_image().c_str(), _TRUNCATE);
  CHECK(build_command_line(*request, kFile, drive_is_fixed));
  const StartResult result = start(*request);
  if (result.step != StartStep::None) {
    std::printf("  start failed at step %d, error %lu\n",
                static_cast<int>(result.step), result.error);
    return false;
  }
  return await_report(number, out);
}

void the_child_gets_only_the_argument() {
  test::StartReport r{};
  CHECK(start_child(r));
  const std::wstring expected =
      L"\"" + child_image() + L"\" " GARIM_STARTED_BY_CAMERA_ARGUMENT;
  if (expected != r.command_line) {
    std::printf("  got %ls\n", r.command_line);
  }
  CHECK(expected == r.command_line);
}

// The test's own standard handles are made inheritable objects first, so a
// start that passed STARTF_USESTDHANDLES or inherited handles would hand
// them down.
void the_child_gets_no_standard_handle_of_the_consumer() {
  SECURITY_ATTRIBUTES inherit{sizeof(inherit), nullptr, TRUE};
  HANDLE read_end = nullptr;
  HANDLE write_end = nullptr;
  CHECK(CreatePipe(&read_end, &write_end, &inherit, 0));
  Owned in(read_end);
  Owned out(write_end);
  const DWORD which[3] = {STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
                          STD_ERROR_HANDLE};
  const HANDLE mine[3] = {read_end, write_end, g_children.inheritable};
  HANDLE saved[3] = {};
  for (int i = 0; i < 3; ++i) {
    saved[i] = GetStdHandle(which[i]);
    SetStdHandle(which[i], mine[i]);
  }
  test::StartReport r{};
  const bool started = start_child(r);
  for (int i = 0; i < 3; ++i) {
    SetStdHandle(which[i], saved[i]);
  }
  CHECK(started);
  for (int i = 0; i < 3; ++i) {
    const auto value = static_cast<uintptr_t>(r.std_handles[i]);
    std::printf("  standard handle %d: 0x%llx, a handle in the child: %u\n", i,
                static_cast<unsigned long long>(value),
                (r.std_valid >> i) & 1u);
    CHECK(value == 0 ||
          value == reinterpret_cast<uintptr_t>(INVALID_HANDLE_VALUE) ||
          ((r.std_valid >> i) & 1u) == 0);
  }
}

void the_child_does_not_get_the_consumers_environment() {
  test::StartReport r{};
  CHECK(start_child(r));
  CHECK(r.has_test_variable == 0 && r.has_system_root == 1);
}

void no_handle_is_inherited() {
  test::StartReport r{};
  CHECK(start_child(r));
  CHECK(r.set_inherited == 0);
  CHECK(WaitForSingleObject(g_children.inheritable, 0) == WAIT_TIMEOUT);
}

void the_child_has_the_default_error_mode_and_normal_priority() {
  test::StartReport r{};
  CHECK(start_child(r));
  bool in_job = false;
  const JOBOBJECT_BASIC_LIMIT_INFORMATION limits = own_job_limits(in_job);
  // A child that could not leave the runner's job gets that job's priority
  // limit, if it sets one.
  const DWORD expected =
      r.in_job != 0 && (limits.LimitFlags & JOB_OBJECT_LIMIT_PRIORITY_CLASS)
          ? limits.PriorityClass
          : NORMAL_PRIORITY_CLASS;
  std::printf("  error mode 0x%x, priority class 0x%x (expected 0x%lx), in a "
              "job %u\n",
              r.error_mode, r.priority_class, expected, r.in_job);
  CHECK(r.error_mode == 0);
  CHECK(r.priority_class == expected);
}

void the_child_runs_in_the_paths_directory() {
  test::StartReport r{};
  CHECK(start_child(r));
  CHECK(_wcsicmp(r.directory, child_directory().c_str()) == 0);
}

void a_failed_start_clears_the_word() {
  std::atomic<uint64_t> word{7};
  auto *request = new StartRequest;
  swprintf_s(request->path, kLineChars, L"%ls\\missing\\%ls",
             child_directory().c_str(), kFile);
  CHECK(build_command_line(*request, kFile, drive_is_fixed));
  request->stamp = 7;
  request->under_way = &word;
  run_start(request); // deletes it
  CHECK(word.load() == 0);
}

void a_failed_start_leaves_another_stamp_alone() {
  std::atomic<uint64_t> word{9}; // a later start's stamp
  auto *request = new StartRequest;
  swprintf_s(request->path, kLineChars, L"%ls\\missing\\%ls",
             child_directory().c_str(), kFile);
  CHECK(build_command_line(*request, kFile, drive_is_fixed));
  request->stamp = 7;
  request->under_way = &word;
  run_start(request);
  CHECK(word.load() == 9);
}

// Static: if the wait below gives up, the work item may still write it.
std::atomic<uint64_t> g_pool_word{0};

void a_submitted_start_that_fails_clears_the_word_from_the_pool() {
  g_pool_word = 11;
  auto *request = new StartRequest;
  swprintf_s(request->path, kLineChars, L"%ls\\missing\\%ls",
             child_directory().c_str(), kFile);
  CHECK(build_command_line(*request, kFile, drive_is_fixed));
  request->stamp = 11;
  request->under_way = &g_pool_word;
  if (!submit_start(request)) {
    delete request;
    CHECK(false);
    return;
  }
  // Bounded, as the other waits on a child: 30 s, yielding, never sleeping.
  const ULONGLONG deadline = GetTickCount64() + 30000;
  while (g_pool_word.load() != 0 && GetTickCount64() < deadline) {
    SwitchToThread();
  }
  CHECK(g_pool_word.load() == 0);
}

bool env_is(const char *name, const char *expected) {
  char value[32] = {};
  size_t length = 0;
  return getenv_s(&length, value, name) == 0 &&
         std::strcmp(value, expected) == 0;
}

// It writes HKEY_LOCAL_MACHINE\SOFTWARE\Garim and starts a process, so it
// runs only on a GitHub-hosted runner, a machine thrown away after the job:
// `CI` set, `GITHUB_ACTIONS` "true" and `RUNNER_ENVIRONMENT`
// "github-hosted" (a self-hosted or local Actions runner sets the first two
// and is a real machine). The guard deletes the key on every exit path it
// sees, but a test killed from outside (a crash, CTest's timeout) cannot run
// it and leaves the key; the next run then fails at "exists already" without
// writing. Returns the first condition that does not hold, or nullptr.
const char *not_on_a_hosted_runner() {
  if (!in_ci()) {
    return "CI is not set";
  }
  if (!env_is("GITHUB_ACTIONS", "true")) {
    return "GITHUB_ACTIONS is not true";
  }
  if (!env_is("RUNNER_ENVIRONMENT", "github-hosted")) {
    return "RUNNER_ENVIRONMENT is not github-hosted";
  }
  return nullptr;
}

// The product's key, created by this test or not touched at all: a key that
// exists already (and so any value in it) is never opened for writing. What
// it created, it deletes on every exit path.
struct ProductKey {
  HKEY key = nullptr;
  LSTATUS status = ERROR_SUCCESS;
  bool created = false;
  ProductKey() {
    DWORD disposition = 0;
    status = RegCreateKeyExW(HKEY_LOCAL_MACHINE, GARIM_HOST_PATH_KEY, 0,
                             nullptr, 0, KEY_SET_VALUE | KEY_WOW64_64KEY,
                             nullptr, &key, &disposition);
    created = status == ERROR_SUCCESS && disposition == REG_CREATED_NEW_KEY;
    if (status == ERROR_SUCCESS && !created) {
      RegCloseKey(key); // it existed: opened, nothing written
      key = nullptr;
    }
  }
  ProductKey(const ProductKey &) = delete;
  ProductKey &operator=(const ProductKey &) = delete;
  LSTATUS set(const std::wstring &path) const {
    return RegSetValueExW(
        key, GARIM_HOST_PATH_VALUE, 0, REG_SZ,
        reinterpret_cast<const BYTE *>(path.c_str()),
        static_cast<DWORD>((path.size() + 1) * sizeof(wchar_t)));
  }
  ~ProductKey() {
    if (!created) {
      return;
    }
    RegDeleteValueW(key, GARIM_HOST_PATH_VALUE);
    RegCloseKey(key);
    const LSTATUS removed = RegDeleteKeyExW(
        HKEY_LOCAL_MACHINE, GARIM_HOST_PATH_KEY, KEY_WOW64_64KEY, 0);
    if (removed != ERROR_SUCCESS) {
      std::printf("  could not delete HKLM\\%ls: error %ld\n",
                  GARIM_HOST_PATH_KEY, static_cast<long>(removed));
      ++test::failures;
    }
  }
};

// The call inside the gap must be NotYet and open nothing it keeps. The
// first, Submitted call is not measured: its work item opens and closes the
// token, the environment and the child's handles on a pool thread, and
// nothing public says when that item has ended. The child's report can
// arrive before the work item closes the child's handles, so one
// measurement here can still see that close; a step that kept a handle
// would raise the count on every attempt, so one unchanged attempt out of
// a bounded number decides it.
bool a_step_in_the_gap_keeps_no_handle(uint64_t now, uint64_t gap) {
  for (int attempt = 0; attempt < 100; ++attempt) {
    DWORD before = 0;
    DWORD after = 0;
    uint64_t again = 0;
    Refusal reason = Refusal::None;
    GetProcessHandleCount(GetCurrentProcess(), &before);
    const StepOutcome outcome = product_start_step(now, gap, again, reason);
    GetProcessHandleCount(GetCurrentProcess(), &after);
    if (outcome != StepOutcome::NotYet || again != 0) {
      std::printf("  inside the gap: outcome %d\n", static_cast<int>(outcome));
      return false;
    }
    if (before != 0 && after == before) {
      return true;
    }
    SwitchToThread();
  }
  std::printf("  inside the gap: the handle count changed on every attempt\n");
  return false;
}

// The product's whole path: product_start_step reads the HKLM value, decides
// on this process's token, stamps g_start_under_way and submits to the
// thread pool, whose work item starts the child. g_start_pacing is the
// module's process-wide word and this is the only test that uses it (every
// other test passes a word of its own), so nothing before it has used the
// gap; the second call, inside the gap, must be NotYet and leave this
// process's handle count as it was.
void product_step_with_the_key_written() {
  Owned token(own_token(TOKEN_QUERY));
  const ReadFacts facts(token.handle);
  if (facts.refusal != Refusal::None || g_children.view == nullptr) {
    facts.print("this process refuses or has no children's objects");
    CHECK(false);
    return;
  }
  ProductKey key;
  if (!key.created) {
    std::printf(
        "  HKLM\\%ls %ls (error %ld): nothing written\n", GARIM_HOST_PATH_KEY,
        key.status == ERROR_SUCCESS ? L"exists already" : L"cannot be created",
        static_cast<long>(key.status));
    CHECK(false);
    return;
  }
  if (key.set(child_image()) != ERROR_SUCCESS) {
    CHECK(false);
    return;
  }
  LARGE_INTEGER frequency{};
  LARGE_INTEGER now{};
  QueryPerformanceFrequency(&frequency);
  QueryPerformanceCounter(&now);
  const uint64_t gap =
      static_cast<uint64_t>(frequency.QuadPart) * kStartGapMs / 1000;
  const uint32_t number = next_start();
  uint64_t stamp = 0;
  Refusal reason = Refusal::None;
  const StepOutcome outcome = product_start_step(
      static_cast<uint64_t>(now.QuadPart), gap, stamp, reason);
  std::printf("  outcome %d, refusal %d\n", static_cast<int>(outcome),
              static_cast<int>(reason));
  CHECK(outcome == StepOutcome::Submitted);
  test::StartReport r{};
  if (outcome != StepOutcome::Submitted || !await_report(number, r)) {
    CHECK(false);
    return;
  }
  const std::wstring expected =
      L"\"" + child_image() + L"\" " GARIM_STARTED_BY_CAMERA_ARGUMENT;
  CHECK(expected == r.command_line);
  CHECK(r.parent_pid == GetCurrentProcessId());
  CHECK(stamp != 0 && g_start_under_way.load() == stamp);
  CHECK(a_step_in_the_gap_keeps_no_handle(
      static_cast<uint64_t>(now.QuadPart) + 1, gap));
}

void the_product_step_starts_the_child_named_by_hklm() {
  if (const char *missing = not_on_a_hosted_runner()) {
    std::printf("  NOT TESTED here: it writes HKEY_LOCAL_MACHINE\\SOFTWARE\\"
                "Garim, only done on a GitHub-hosted runner (%s)\n",
                missing);
    return;
  }
  const int before = test::failures;
  product_step_with_the_key_written(); // the key is deleted when it returns
  if (test::failures == before) {
    std::printf("  RAN here: the product's step started the child named by "
                "HKLM\n");
  }
}

// Starts start_job_helper, suspended, inside `job`, lets it call start()
// for the copied child, and waits for it and for the child's report.
bool start_through_helper(HANDLE job, test::StartReport &out) {
  if (g_children.view == nullptr) {
    return false;
  }
  const uint32_t number = next_start();
  const std::wstring helper = beside_this_test(L"" GARIM_START_JOB_HELPER);
  std::wstring line = L"\"" + helper + L"\" \"" + child_image() + L"\"";
  STARTUPINFOW startup{};
  startup.cb = sizeof(startup);
  PROCESS_INFORMATION info{};
  if (!CreateProcessW(helper.c_str(), line.data(), nullptr, nullptr, FALSE,
                      CREATE_SUSPENDED, nullptr, nullptr, &startup, &info)) {
    std::printf("  cannot start the helper: error %lu\n", GetLastError());
    return false;
  }
  Owned process(info.hProcess);
  Owned thread(info.hThread);
  if (!AssignProcessToJobObject(job, info.hProcess)) {
    std::printf("  cannot put the helper in the job: error %lu\n",
                GetLastError());
    TerminateProcess(info.hProcess, 1);
    return false;
  }
  ResumeThread(info.hThread);
  DWORD code = 1;
  if (WaitForSingleObject(info.hProcess, 60000) != WAIT_OBJECT_0 ||
      !GetExitCodeProcess(info.hProcess, &code) || code != 0) {
    std::printf("  the helper failed: exit %lu\n", code);
    return false;
  }
  return await_report(number, out);
}

// This test alone passes for a start that never asks for breakaway; the
// next one catches that.
void a_start_refused_for_breakaway_is_tried_once_without() {
  Owned job(CreateJobObjectW(nullptr, nullptr)); // no BREAKAWAY_OK
  test::StartReport r{};
  CHECK(job.handle != nullptr && start_through_helper(job.handle, r));
  CHECK(r.in_job == 1); // created without breakaway, inside the job
}

// This test alone passes for a start that never retries without breakaway;
// the previous one catches that.
void the_child_outlives_a_kill_on_close_job() {
  bool in_job = false;
  const JOBOBJECT_BASIC_LIMIT_INFORMATION own = own_job_limits(in_job);
  if (in_job &&
      (own.LimitFlags & (JOB_OBJECT_LIMIT_BREAKAWAY_OK |
                         JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK)) == 0) {
    std::printf("  NOT TESTED here: this process's job (limits 0x%lx) "
                "allows no breakaway, so no child can leave a job below it\n",
                own.LimitFlags);
    CHECK(!in_ci()); // until the runner's limits are recorded
    return;
  }
  Owned job(CreateJobObjectW(nullptr, nullptr));
  JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
  limits.BasicLimitInformation.LimitFlags =
      JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
  CHECK(SetInformationJobObject(job.handle, JobObjectExtendedLimitInformation,
                                &limits, sizeof(limits)));
  test::StartReport r{};
  if (!start_through_helper(job.handle, r)) {
    CHECK(false);
    return;
  }
  Owned child(OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                          FALSE, r.pid));
  CloseHandle(job.handle); // kills whatever is left in the job
  job.handle = nullptr;
  SetEvent(g_children.done);
  DWORD code = 0;
  CHECK(child.handle != nullptr &&
        WaitForSingleObject(child.handle, 30000) == WAIT_OBJECT_0 &&
        GetExitCodeProcess(child.handle, &code));
  std::printf("  child exit code 0x%lx\n", code);
  CHECK(code == test::kChildExitCode);
}

void tear_down_children() {
  Children &c = g_children;
  if (c.done != nullptr) {
    SetEvent(c.done);
  }
  for (HANDLE child : c.processes) {
    if (WaitForSingleObject(child, 30000) != WAIT_OBJECT_0) {
      std::printf("  a child did not end: terminated\n");
      TerminateProcess(child, 1);
    }
    CloseHandle(child);
  }
  if (c.view != nullptr) {
    UnmapViewOfFile(c.view);
  }
  for (HANDLE h : {c.section, c.report, c.done, c.inheritable}) {
    if (h != nullptr) {
      CloseHandle(h);
    }
  }
  if (g_image_ready) {
    if (!DeleteFileW(child_image().c_str())) {
      std::printf("  could not delete %ls: error %lu\n", child_image().c_str(),
                  GetLastError());
      print_unreported_children();
    }
    if (!RemoveDirectoryW(child_directory().c_str())) {
      std::printf("  could not remove %ls: error %lu\n",
                  child_directory().c_str(), GetLastError());
    }
  }
}

bool parse_options(int argc, char **argv) {
  for (int i = 1; i < argc; ++i) {
    if (std::strcmp(argv[i], "--facts-only") == 0) {
      g_options.facts_only = true;
    } else if (std::strcmp(argv[i], "--expect-virtualized") == 0) {
      g_options.expect_virtualized = true;
    } else if (std::strcmp(argv[i], "--expect-integrity") == 0 &&
               i + 1 < argc) {
      g_options.expect_integrity = std::strtoul(argv[++i], nullptr, 0);
      g_options.has_integrity = true;
    } else if (std::strcmp(argv[i], "--out") == 0 && i + 1 < argc) {
      FILE *out = nullptr;
      if (freopen_s(&out, argv[++i], "w", stdout) != 0) {
        return false;
      }
    } else {
      std::printf("unknown argument %s\n", argv[i]);
      return false;
    }
  }
  return true;
}

} // namespace

int main(int argc, char **argv) {
  if (!parse_options(argc, argv)) {
    return 64;
  }
  RUN(the_runners_facts_are_printed);
  RUN(a_restricted_copy_of_the_token_reads_as_restricted);
  RUN(a_low_copy_of_the_token_reads_as_low);
  RUN(the_tokens_integrity_is_what_the_job_measured);
  RUN(without_a_shell_the_user_reads_as_another);
  RUN(on_a_desktop_the_users_own_token_is_the_sessions_user);
  RUN(the_elevation_type_agrees_with_the_linked_token);
  RUN(a_filtered_copy_reads_a_valid_elevation_type);
  RUN(the_virtualization_reader_reads_an_enabled_token);
  if (g_options.facts_only) {
    std::printf("failures: %d\n", test::failures);
    return TEST_EXIT_CODE();
  }
  RUN(each_row_refuses_alone);
  RUN(all_rows_passing_is_no_refusal);
  RUN(two_refusals_read_only_the_first_fact);
  RUN(a_fact_that_cannot_be_read_refuses_at_its_row);
  RUN(a_filter_below_medium_starts_no_host);
  RUN(the_first_start_is_allowed);
  RUN(a_start_after_the_gap_is_allowed);
  RUN(a_second_start_within_the_gap_is_refused);
  RUN(a_word_stamped_after_now_is_inside_the_gap);
  RUN(two_callers_sharing_a_word_share_the_gap);
  RUN(the_line_quotes_the_path_and_ends_with_the_argument);
  RUN(a_relative_path_is_refused);
  RUN(a_drive_relative_path_is_refused);
  RUN(a_rooted_path_without_a_drive_is_refused);
  RUN(a_unc_path_is_refused);
  RUN(a_long_unc_path_is_refused);
  RUN(a_quote_in_the_path_is_refused);
  RUN(a_path_to_another_file_name_is_refused);
  RUN(the_file_name_is_compared_ignoring_case);
  RUN(a_line_of_exactly_the_limit_is_accepted_and_one_more_refused);
  RUN(the_directory_is_the_path_up_to_its_last_backslash);
  RUN(a_host_at_a_drives_root_runs_in_the_root);
  RUN(a_device_path_is_refused);
  RUN(a_mapped_network_drive_is_refused);
  RUN(a_removable_drive_is_refused);
  RUN(a_fixed_drive_is_accepted);
  RUN(the_products_lookup_finds_the_system_drive_fixed);
  RUN(pacing_is_asked_before_anything_is_read);
  RUN(a_refusal_reads_no_path_and_submits_nothing);
  RUN(no_path_is_a_refusal);
  RUN(a_start_stamps_the_word_and_submits);
  RUN(a_failed_submit_clears_the_word);
  RUN(with_no_path_value_nothing_is_submitted);
  RUN(the_product_reads_hklm_and_the_generated_names);
  RUN(a_string_value_is_read);
  RUN(a_missing_value_is_no_path);
  RUN(a_dword_value_is_no_path);
  RUN(an_expand_string_value_is_no_path);
  RUN(a_value_without_its_terminator_is_read_terminated);
  RUN(a_value_of_the_largest_size_is_read_and_one_more_refused);
  RUN(a_value_with_an_embedded_nul_is_cut_at_it);
  RUN(the_64_bit_view_is_read_from_an_x86_build);
  RUN(an_app_container_childs_token_reads_as_app_container);
  const bool children = set_up_children();
  if (!children) {
    std::printf("cannot set up the children's objects: error %lu\n",
                GetLastError());
    CHECK(children);
  }
  RUN(the_child_gets_only_the_argument);
  RUN(the_child_does_not_get_the_consumers_environment);
  RUN(the_child_gets_no_standard_handle_of_the_consumer);
  RUN(no_handle_is_inherited);
  RUN(the_child_has_the_default_error_mode_and_normal_priority);
  RUN(the_child_runs_in_the_paths_directory);
  RUN(a_failed_start_clears_the_word);
  RUN(a_failed_start_leaves_another_stamp_alone);
  RUN(a_submitted_start_that_fails_clears_the_word_from_the_pool);
  RUN(the_product_step_starts_the_child_named_by_hklm);
  RUN(a_start_refused_for_breakaway_is_tried_once_without);
  RUN(the_child_outlives_a_kill_on_close_job);
  tear_down_children();
  return TEST_EXIT_CODE();
}
