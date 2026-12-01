// SPDX-License-Identifier: GPL-3.0-or-later
//
// Spike part 2's probe modes (README, "Spike part 2"): --list, --once,
// --in-job, --watch and --as. Each prints to stdout only: device names,
// HRESULTs, process ids, exit codes and process facts. No file, pipe or
// named object is made and nothing is sent.

#include "probe.h"

#include <aclapi.h>
#include <tlhelp32.h>

#include <cstdio>
#include <cwchar>
#include <memory>
#include <new>

namespace garim::probe {

namespace {

const char *integrity_name(spike::Integrity integrity) {
  switch (integrity) {
  case spike::Integrity::Untrusted:
    return "untrusted";
  case spike::Integrity::Low:
    return "low";
  case spike::Integrity::Medium:
    return "medium";
  case spike::Integrity::High:
    return "high";
  case spike::Integrity::System:
    return "system";
  default:
    return "unknown";
  }
}

} // namespace

// The three limit facts are those of the immediate job: a null job handle
// reads only that one (QueryInformationJobObject).
void print_facts(const char *label, const spike::Facts &f) {
  std::printf("%s: in_job %d limits_read %d immediate_job_kill_on_close %d "
              "immediate_job_breakaway_ok %d "
              "immediate_job_silent_breakaway_ok %d integrity %s "
              "app_container %d admin_enabled %d admin_check_failed %d\n",
              label, f.in_job, f.limits_read, f.kill_on_job_close,
              f.breakaway_ok, f.silent_breakaway_ok,
              integrity_name(f.integrity), f.app_container, f.admin_enabled,
              f.admin_check_failed);
}

// ---------------------------------------------------------------------------
// --list and --once

// "Listed" and "can load" are separate columns: a consumer may list a camera
// whose DLL it cannot load (ADR-0009, item 2).
int list_devices() {
  ComPtr<ICreateDevEnum> devices;
  ComPtr<IEnumMoniker> monikers;
  HRESULT hr = CoCreateInstance(CLSID_SystemDeviceEnum, nullptr,
                                CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&devices));
  if (!call("CoCreateInstance(SystemDeviceEnum)", hr)) {
    return 3;
  }
  hr = devices->CreateClassEnumerator(CLSID_VideoInputDeviceCategory, &monikers,
                                      0);
  if (FAILED(hr)) {
    call("CreateClassEnumerator", hr);
    return 3;
  }
  int count = 0;
  ComPtr<IMoniker> moniker;
  while (hr == S_OK && monikers->Next(1, &moniker, nullptr) == S_OK) {
    wchar_t name[128] = L"", path[256] = L"";
    ComPtr<IPropertyBag> bag;
    if (SUCCEEDED(
            moniker->BindToStorage(nullptr, nullptr, IID_PPV_ARGS(&bag)))) {
      read_property(bag.Get(), L"FriendlyName", name, _countof(name));
      read_property(bag.Get(), L"DevicePath", path, _countof(path));
    }
    ComPtr<IBaseFilter> filter;
    const HRESULT bind =
        moniker->BindToObject(nullptr, nullptr, IID_PPV_ARGS(&filter));
    std::printf("list: \"%ls\" DevicePath \"%ls\" bind 0x%08lx\n", name, path,
                static_cast<unsigned long>(bind));
    ++count;
    moniker.Reset();
  }
  std::printf("list: %d devices\n", count);
  return 0;
}

int run_once(const wchar_t *name, DWORD hold_ms) {
  ComPtr<IMoniker> moniker;
  const HRESULT found = find_camera(name, moniker);
  if (FAILED(found) || found == S_FALSE) {
    std::printf("once: \"%ls\" %s\n", name,
                FAILED(found) ? "listing failed" : "not listed");
    return FAILED(found) ? 3 : 2;
  }
  Graph g;
  if (FAILED(build_graph(moniker.Get(), {}, -1, false, g))) {
    std::printf("once: \"%ls\" listed, opening failed\n", name);
    tear_down(g);
    return 3;
  }
  if (!call("Run", g.control->Run())) {
    tear_down(g);
    return 3;
  }
  const bool got = wait_frames(g.sink.Get(), 30);
  const uint64_t frames = g.sink->stats().frames;
  if (hold_ms != 0) {
    pump_until(nullptr, hold_ms);
  }
  const HRESULT stop = tear_down(g);
  std::printf("once: \"%ls\" listed, opened, %llu frames%s, held %lu ms, "
              "Stop 0x%08lx\n",
              name, static_cast<unsigned long long>(frames),
              got ? "" : " (fewer than 30 in time)",
              static_cast<unsigned long>(hold_ms),
              static_cast<unsigned long>(stop));
  return got && SUCCEEDED(stop) ? 0 : 1;
}

// ---------------------------------------------------------------------------
// --in-job

bool enter_new_job() {
  UniqueHandle job(CreateJobObjectW(nullptr, nullptr));
  JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
  limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
  if (!job ||
      !SetInformationJobObject(job.get(), JobObjectExtendedLimitInformation,
                               &limits, sizeof(limits)) ||
      !AssignProcessToJobObject(job.get(), GetCurrentProcess())) {
    std::printf("in-job: failed: error %lu (the row is invalid)\n",
                GetLastError());
    return false;
  }
  std::printf("in-job: in a new job, limits kill-on-close only\n");
  // The job's only handle stays open for the process's life: closing it
  // would kill the process. Its death closes the job.
  job.release();
  return true;
}

// ---------------------------------------------------------------------------
// --watch

namespace {

constexpr size_t kMaxStubs = 64;
constexpr wchar_t kStubFile[] = L"garim-spike-stub.exe";

struct Stub {
  DWORD pid = 0;
  UniqueHandle process; // kept open to the end: the pid cannot be reused
  bool pre_existing = false;
  bool line_read = false;
  spike::StubLine line;
  uint64_t created = 0;
  bool in_job_outside = false;
  UniqueHandle reader; // only if created before the stub
  bool reported = false;
};

struct Watch {
  uint64_t started = 0; // FILETIME of the watch's start
  Stub stubs[kMaxStubs];
  size_t count = 0;
  bool full_reported = false;
  // Pids whose OpenProcess failed, only so the failure is printed once;
  // they are not recorded, so a later stub with the same pid is still taken.
  DWORD unopened[kMaxStubs] = {};
  size_t unopened_count = 0;
};

uint64_t as_number(const FILETIME &t) {
  return (static_cast<uint64_t>(t.dwHighDateTime) << 32) | t.dwLowDateTime;
}

uint64_t creation_time(HANDLE process) {
  FILETIME created, exited, kernel, user;
  return GetProcessTimes(process, &created, &exited, &kernel, &user)
             ? as_number(created)
             : 0;
}

// The opened process is a stub (its pid was not reused between the snapshot
// and the open).
bool is_stub_image(HANDLE process) {
  wchar_t path[MAX_PATH];
  DWORD size = MAX_PATH;
  if (!QueryFullProcessImageNameW(process, 0, path, &size)) {
    return false;
  }
  constexpr size_t name = _countof(kStubFile) - 1;
  return size > name && path[size - name - 1] == L'\\' &&
         _wcsicmp(path + size - name, kStubFile) == 0;
}

void describe_stub(Stub &s, DWORD parent_pid) {
  wchar_t line[2048] = L"";
  const long status =
      spike::read_command_line(s.process.get(), line, _countof(line));
  s.line_read = status == 0 && spike::parse_stub_line(line, s.line);
  if (!s.line_read) {
    std::printf("watch: stub %lu: command line not read (status 0x%08lx); "
                "parent %lu stands in for the reader\n",
                s.pid, static_cast<unsigned long>(status), parent_pid);
    s.line.reader_pid = parent_pid;
  }
  BOOL in_job = FALSE;
  s.in_job_outside =
      IsProcessInJob(s.process.get(), nullptr, &in_job) && in_job;
  UniqueHandle reader(
      OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE,
                  s.line.reader_pid));
  const uint64_t reader_created = reader ? creation_time(reader.get()) : 0;
  if (reader_created != 0 && reader_created < s.created) {
    s.reader.reset(reader.release());
  }
}

bool known(const DWORD *pids, size_t count, DWORD pid) {
  for (size_t i = 0; i < count; ++i) {
    if (pids[i] == pid) {
      return true;
    }
  }
  return false;
}

void note_unopened(Watch &w, DWORD pid) {
  if (known(w.unopened, w.unopened_count, pid)) {
    return;
  }
  std::printf("watch: stub %lu not opened: error %lu\n", pid, GetLastError());
  if (w.unopened_count < kMaxStubs) {
    w.unopened[w.unopened_count++] = pid;
  }
}

void add_stub(Watch &w, const PROCESSENTRY32W &entry) {
  for (size_t i = 0; i < w.count; ++i) {
    if (w.stubs[i].pid == entry.th32ProcessID) {
      return;
    }
  }
  if (w.count == kMaxStubs) {
    if (!w.full_reported) {
      std::printf("watch: %zu stubs recorded, later ones ignored\n", kMaxStubs);
      w.full_reported = true;
    }
    return;
  }
  UniqueHandle process(
      OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, FALSE,
                  entry.th32ProcessID));
  if (!process) {
    note_unopened(w, entry.th32ProcessID);
    return;
  }
  if (!is_stub_image(process.get())) {
    return;
  }
  Stub &s = w.stubs[w.count++];
  s.pid = entry.th32ProcessID;
  s.process.reset(process.release());
  s.created = creation_time(s.process.get());
  if (s.created < w.started) {
    s.pre_existing = true;
    s.reported = true;
    std::printf("watch: stub %lu pre-existing\n", s.pid);
    return;
  }
  describe_stub(s, entry.th32ParentProcessID);
}

void scan(Watch &w) {
  UniqueHandle snapshot(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0));
  if (snapshot.get() == INVALID_HANDLE_VALUE) {
    snapshot.release();
    return;
  }
  PROCESSENTRY32W entry{};
  entry.dwSize = sizeof(entry);
  for (BOOL more = Process32FirstW(snapshot.get(), &entry); more;
       more = Process32NextW(snapshot.get(), &entry)) {
    if (_wcsicmp(entry.szExeFile, kStubFile) == 0) {
      add_stub(w, entry);
    }
  }
}

// The delay from the start time on the command line to the stub's creation
// time, in whole milliseconds; "n/a" without a start time (a stub started
// by hand carries 0).
void format_delay(const Stub &s, char (&out)[32]) {
  if (!s.line_read || s.line.start_time == 0) {
    std::snprintf(out, sizeof(out), "n/a");
    return;
  }
  const int64_t ticks =
      static_cast<int64_t>(s.created) - static_cast<int64_t>(s.line.start_time);
  std::snprintf(out, sizeof(out), "%lld ms",
                static_cast<long long>(ticks / 10000));
}

void report_exit(Stub &s) {
  DWORD code = 0;
  GetExitCodeProcess(s.process.get(), &code);
  FILETIME created, exited, kernel, user;
  uint64_t lifetime = 0;
  if (GetProcessTimes(s.process.get(), &created, &exited, &kernel, &user)) {
    lifetime = (as_number(exited) - as_number(created)) / 10000;
  }
  char delay[32];
  format_delay(s, delay);
  const char *alive = !s.reader ? "unknown"
                      : WaitForSingleObject(s.reader.get(), 0) == WAIT_TIMEOUT
                          ? "1"
                          : "0";
  std::printf("watch: stub %lu variant %lc reader %lu previous_error %lu "
              "start_time %llu created %llu delay %s lifetime %llu ms "
              "exit 0x%08lx in_job_outside %d reader_alive %s\n",
              s.pid, static_cast<wint_t>(s.line.variant), s.line.reader_pid,
              s.line.previous_error,
              static_cast<unsigned long long>(s.line.start_time),
              static_cast<unsigned long long>(s.created), delay,
              static_cast<unsigned long long>(lifetime),
              static_cast<unsigned long>(code), s.in_job_outside, alive);
  spike::Facts facts;
  if (spike::decode(code, facts)) {
    print_facts("watch:   facts", facts);
  } else {
    std::printf("watch:   not a result\n");
  }
  s.reported = true;
}

void report_exited(Watch &w) {
  for (size_t i = 0; i < w.count; ++i) {
    Stub &s = w.stubs[i];
    if (!s.reported &&
        WaitForSingleObject(s.process.get(), 0) == WAIT_OBJECT_0) {
      report_exit(s);
    }
  }
}

void report_end(const Watch &w) {
  size_t seen = 0;
  for (size_t i = 0; i < w.count; ++i) {
    const Stub &s = w.stubs[i];
    if (s.pre_existing) {
      continue;
    }
    ++seen;
    if (!s.reported) {
      std::printf("watch: stub %lu variant %lc still running at the end\n",
                  s.pid, static_cast<wint_t>(s.line.variant));
    }
  }
  std::printf("watch: %zu stubs seen\n", seen);
}

} // namespace

int watch_stubs(DWORD seconds) {
  Watch w;
  FILETIME now;
  GetSystemTimePreciseAsFileTime(&now);
  w.started = as_number(now);
  std::printf("watch: %lu s, every 100 ms\n", seconds);
  const ULONGLONG end = GetTickCount64() + seconds * 1000ull;
  while (GetTickCount64() < end) {
    scan(w);
    report_exited(w);
    Sleep(100);
  }
  report_exited(w);
  report_end(w);
  return 0;
}

// ---------------------------------------------------------------------------
// --as

namespace {

class LocalMemory {
public:
  LocalMemory() noexcept = default;
  LocalMemory(const LocalMemory &) = delete;
  LocalMemory &operator=(const LocalMemory &) = delete;
  ~LocalMemory() { LocalFree(memory_); }
  void reset(void *memory) noexcept {
    LocalFree(memory_);
    memory_ = memory;
  }

private:
  void *memory_ = nullptr;
};

bool fail(const char *step, DWORD error) {
  std::printf("as: %s failed: error %lu (the row is invalid)\n", step, error);
  return false;
}

bool fail(const char *step) { return fail(step, GetLastError()); }

bool well_known_sid(WELL_KNOWN_SID_TYPE type,
                    BYTE (&sid)[SECURITY_MAX_SID_SIZE]) {
  DWORD size = SECURITY_MAX_SID_SIZE;
  return CreateWellKnownSid(type, nullptr, sid, &size) != FALSE;
}

// Administrators and "local account and member of Administrators"
// (S-1-5-114) deny-only, every privilege but SeChangeNotify removed, no
// restricting SIDs. Chromium's sandbox builds its tokens so
// (chromium/src@0fd67798, sandbox/win/src/restricted_token.cc L157-169,
// L180-255); Microsoft's CreateRestrictedToken page: SIDs "not also found in
// the existing token" are ignored, and the new handle "has the same access
// rights as ExistingTokenHandle", hence the rights asked for below.
bool restrict_own_token(UniqueHandle &out) {
  HANDLE own = nullptr;
  if (!OpenProcessToken(GetCurrentProcess(),
                        TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY |
                            TOKEN_ADJUST_DEFAULT | READ_CONTROL | WRITE_DAC,
                        &own)) {
    return fail("OpenProcessToken");
  }
  UniqueHandle token(own);
  BYTE admins[SECURITY_MAX_SID_SIZE], local_admin[SECURITY_MAX_SID_SIZE];
  if (!well_known_sid(WinBuiltinAdministratorsSid, admins) ||
      !well_known_sid(WinLocalAccountAndAdministratorSid, local_admin)) {
    return fail("CreateWellKnownSid");
  }
  SID_AND_ATTRIBUTES disable[] = {{admins, 0}, {local_admin, 0}};
  HANDLE restricted = nullptr;
  if (!CreateRestrictedToken(token.get(), DISABLE_MAX_PRIVILEGE, 2, disable, 0,
                             nullptr, 0, nullptr, &restricted)) {
    return fail("CreateRestrictedToken");
  }
  out.reset(restricted);
  return true;
}

bool set_label(HANDLE token, bool low) {
  BYTE sid[SECURITY_MAX_SID_SIZE];
  if (!well_known_sid(low ? WinLowLabelSid : WinMediumLabelSid, sid)) {
    return fail("CreateWellKnownSid(label)");
  }
  TOKEN_MANDATORY_LABEL label{};
  label.Label.Sid = sid;
  label.Label.Attributes = SE_GROUP_INTEGRITY;
  return SetTokenInformation(token, TokenIntegrityLevel, &label,
                             sizeof(label) + GetLengthSid(sid)) ||
         fail("SetTokenInformation(TokenIntegrityLevel)");
}

// The new token's default DACL grants the user and SYSTEM full access, and
// the token object's own DACL gains the user: otherwise the objects the
// child creates, and its own token, carry ACEs for the Administrators group
// it can no longer use. Both precedents do this: Chromium
// (restricted_token.cc L180-255) and System Informer's
// PhFilterTokenForLimitedUser (winsiderss/systeminformer@aed25f60,
// phlib/util.c L7357-7560).
bool set_default_dacl(HANDLE token, PSID user) {
  BYTE system[SECURITY_MAX_SID_SIZE];
  alignas(ACL) BYTE acl_buffer[sizeof(ACL) + 2 * (sizeof(ACCESS_ALLOWED_ACE) +
                                                  SECURITY_MAX_SID_SIZE)];
  auto *acl = reinterpret_cast<ACL *>(acl_buffer);
  TOKEN_DEFAULT_DACL dacl{acl};
  return (well_known_sid(WinLocalSystemSid, system) &&
          InitializeAcl(acl, sizeof(acl_buffer), ACL_REVISION) &&
          AddAccessAllowedAce(acl, ACL_REVISION, GENERIC_ALL, user) &&
          AddAccessAllowedAce(acl, ACL_REVISION, GENERIC_ALL, system) &&
          SetTokenInformation(token, TokenDefaultDacl, &dacl, sizeof(dacl))) ||
         fail("TokenDefaultDacl");
}

// These three return their error instead of setting the last error.
bool add_user_to_token_dacl(HANDLE token, PSID user) {
  PACL old_dacl = nullptr;
  PSECURITY_DESCRIPTOR descriptor = nullptr;
  DWORD error =
      GetSecurityInfo(token, SE_KERNEL_OBJECT, DACL_SECURITY_INFORMATION,
                      nullptr, nullptr, &old_dacl, nullptr, &descriptor);
  if (error != ERROR_SUCCESS) {
    return fail("GetSecurityInfo(token)", error);
  }
  LocalMemory descriptor_owner;
  descriptor_owner.reset(descriptor);
  EXPLICIT_ACCESS_W access{};
  access.grfAccessPermissions = GENERIC_ALL;
  access.grfAccessMode = GRANT_ACCESS;
  access.grfInheritance = NO_INHERITANCE;
  access.Trustee.TrusteeForm = TRUSTEE_IS_SID;
  access.Trustee.ptstrName = static_cast<LPWSTR>(user);
  PACL new_dacl = nullptr;
  error = SetEntriesInAclW(1, &access, old_dacl, &new_dacl);
  if (error != ERROR_SUCCESS) {
    return fail("SetEntriesInAcl", error);
  }
  LocalMemory new_dacl_owner;
  new_dacl_owner.reset(new_dacl);
  error = SetSecurityInfo(token, SE_KERNEL_OBJECT, DACL_SECURITY_INFORMATION,
                          nullptr, nullptr, new_dacl, nullptr);
  return error == ERROR_SUCCESS || fail("SetSecurityInfo(token)", error);
}

bool grant_user(HANDLE token) {
  alignas(TOKEN_USER)
      BYTE user_buffer[sizeof(TOKEN_USER) + SECURITY_MAX_SID_SIZE];
  DWORD size = 0;
  if (!GetTokenInformation(token, TokenUser, user_buffer, sizeof(user_buffer),
                           &size)) {
    return fail("TokenUser");
  }
  const PSID user = reinterpret_cast<TOKEN_USER *>(user_buffer)->User.Sid;
  return set_default_dacl(token, user) && add_user_to_token_dacl(token, user);
}

// Which SID owns what the child creates (TokenOwner): the user,
// Administrators (as in an elevated token; deny-only in the child), or
// another. No SID or name is printed.
const char *owner_kind(HANDLE token) {
  alignas(TOKEN_OWNER) BYTE owner[sizeof(TOKEN_OWNER) + SECURITY_MAX_SID_SIZE];
  alignas(TOKEN_USER) BYTE user[sizeof(TOKEN_USER) + SECURITY_MAX_SID_SIZE];
  BYTE admins[SECURITY_MAX_SID_SIZE];
  DWORD size = 0;
  if (!GetTokenInformation(token, TokenOwner, owner, sizeof(owner), &size) ||
      !GetTokenInformation(token, TokenUser, user, sizeof(user), &size) ||
      !well_known_sid(WinBuiltinAdministratorsSid, admins)) {
    return "unknown";
  }
  const PSID sid = reinterpret_cast<TOKEN_OWNER *>(owner)->Owner;
  if (EqualSid(sid, reinterpret_cast<TOKEN_USER *>(user)->User.Sid)) {
    return "the user";
  }
  return EqualSid(sid, admins) ? "Administrators" : "another SID";
}

class AttributeList {
public:
  AttributeList() noexcept = default;
  AttributeList(const AttributeList &) = delete;
  AttributeList &operator=(const AttributeList &) = delete;
  ~AttributeList() {
    if (initialized_) {
      DeleteProcThreadAttributeList(list());
    }
  }
  bool init() noexcept {
    SIZE_T size = 0;
    InitializeProcThreadAttributeList(nullptr, 1, 0, &size);
    buffer_.reset(new (std::nothrow) BYTE[size]);
    initialized_ =
        buffer_ && InitializeProcThreadAttributeList(list(), 1, 0, &size);
    return initialized_;
  }
  LPPROC_THREAD_ATTRIBUTE_LIST list() noexcept {
    return reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(buffer_.get());
  }

private:
  std::unique_ptr<BYTE[]> buffer_;
  bool initialized_ = false;
};

// The three standard handles, made inheritable, without duplicates (stdout
// and stderr are often one pipe). Returns how many.
size_t standard_handles(HANDLE (&handles)[3]) {
  size_t count = 0;
  const DWORD standard[] = {STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
                            STD_ERROR_HANDLE};
  for (const DWORD which : standard) {
    const HANDLE h = GetStdHandle(which);
    bool seen = h == nullptr || h == INVALID_HANDLE_VALUE;
    for (size_t i = 0; i < count && !seen; ++i) {
      seen = handles[i] == h;
    }
    if (!seen &&
        SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT)) {
      handles[count++] = h;
    }
  }
  return count;
}

// Inherits only the standard handles: Microsoft's UpdateProcThreadAttribute
// page, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, "a list of handles to be inherited
// by the child process. These handles must be created as inheritable
// handles", with "a value of TRUE for the bInheritHandles parameter".
bool start_child(HANDLE token, const wchar_t *command, UniqueHandle &child) {
  HANDLE handles[3] = {};
  const size_t count = standard_handles(handles);
  AttributeList attributes;
  STARTUPINFOEXW startup{};
  startup.StartupInfo.cb = sizeof(startup);
  startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
  startup.StartupInfo.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
  startup.StartupInfo.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
  startup.StartupInfo.hStdError = GetStdHandle(STD_ERROR_HANDLE);
  if (count != 0) {
    if (!attributes.init() ||
        !UpdateProcThreadAttribute(attributes.list(), 0,
                                   PROC_THREAD_ATTRIBUTE_HANDLE_LIST, handles,
                                   count * sizeof(HANDLE), nullptr, nullptr)) {
      return fail("PROC_THREAD_ATTRIBUTE_HANDLE_LIST");
    }
    startup.lpAttributeList = attributes.list();
  }
  // CreateProcessAsUserW may write into the command line.
  const size_t length = wcslen(command) + 1;
  std::unique_ptr<wchar_t[]> line(new (std::nothrow) wchar_t[length]);
  if (!line) {
    return fail("allocation");
  }
  wcscpy_s(line.get(), length, command);
  PROCESS_INFORMATION process{};
  if (!CreateProcessAsUserW(token, nullptr, line.get(), nullptr, nullptr,
                            count != 0, EXTENDED_STARTUPINFO_PRESENT, nullptr,
                            nullptr, &startup.StartupInfo, &process)) {
    return fail("CreateProcessAsUserW");
  }
  CloseHandle(process.hThread);
  child.reset(process.hProcess);
  return true;
}

} // namespace

// A constructed token, not the filtered token of an interactive logon:
// Administrators deny-only, privileges cut further than UAC's, the label
// lowered, the default DACL set here; the elevation type, the linked token
// and the owner (TokenOwner, printed) are those of the caller's own token.
// The child stays in the caller's job.
int run_as(bool low, const wchar_t *command) {
  UniqueHandle token;
  UniqueHandle child;
  if (!restrict_own_token(token) || !set_label(token.get(), low) ||
      !grant_user(token.get()) || !start_child(token.get(), command, child)) {
    return 4;
  }
  std::printf("as: started at %s, token owner %s: %ls\n",
              low ? "low" : "medium", owner_kind(token.get()), command);
  WaitForSingleObject(child.get(), INFINITE);
  DWORD code = 4;
  GetExitCodeProcess(child.get(), &code);
  std::printf("as: child exit %lu (0x%08lx)\n", code,
              static_cast<unsigned long>(code));
  return static_cast<int>(code);
}

} // namespace garim::probe
