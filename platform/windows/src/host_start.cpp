// SPDX-License-Identifier: GPL-3.0-or-later

#include "host_start.h"

#include "com_util.h"
#include "garim_transport.h"
#include "module.h"

#include <cwchar>
#include <new>

namespace garim {

namespace {

// --- The rows ---------------------------------------------------------------

Refusal check_rows(const FactSource &f) noexcept {
  DWORD session = 0;
  if (!f.session(f.context, session) || session == 0) {
    return Refusal::SessionZero;
  }
  DWORD rid = 0;
  if (!f.integrity(f.context, rid) || rid < SECURITY_MANDATORY_MEDIUM_RID) {
    return Refusal::BelowMedium;
  }
  bool yes = true;
  if (!f.app_container(f.context, yes) || yes) {
    return Refusal::AppContainer;
  }
  bool same = false;
  if (!f.session_user(f.context, same) || !same) {
    return Refusal::OtherUser;
  }
  TOKEN_ELEVATION_TYPE type = TokenElevationTypeFull;
  if (!f.elevation(f.context, type) || type == TokenElevationTypeFull) {
    return Refusal::Elevated;
  }
  yes = true;
  if (!f.restricted(f.context, yes) || yes) {
    return Refusal::Restricted;
  }
  yes = true;
  if (!f.virtualized(f.context, yes) || yes) {
    return Refusal::Virtualized;
  }
  return Refusal::None;
}

// --- The product's readers --------------------------------------------------

HANDLE token_of(void *context) noexcept {
  return static_cast<TokenFacts *>(context)->token;
}

bool read_dword(HANDLE token, TOKEN_INFORMATION_CLASS what,
                DWORD &value) noexcept {
  DWORD needed = 0;
  return token != nullptr &&
         GetTokenInformation(token, what, &value, sizeof(value), &needed) !=
             FALSE;
}

bool read_session(void *context, DWORD &id) noexcept {
  const auto *facts = static_cast<TokenFacts *>(context);
  id = facts->session;
  return facts->token != nullptr;
}

bool read_integrity(void *context, DWORD &rid) noexcept {
  HANDLE token = token_of(context);
  alignas(void *)
      BYTE buffer[sizeof(TOKEN_MANDATORY_LABEL) + SECURITY_MAX_SID_SIZE];
  DWORD needed = 0;
  if (token == nullptr ||
      !GetTokenInformation(token, TokenIntegrityLevel, buffer, sizeof(buffer),
                           &needed)) {
    return false;
  }
  PSID sid = reinterpret_cast<TOKEN_MANDATORY_LABEL *>(buffer)->Label.Sid;
  const UCHAR count = *GetSidSubAuthorityCount(sid);
  if (count == 0) {
    return false;
  }
  rid = *GetSidSubAuthority(sid, count - 1u);
  return true;
}

bool read_app_container(void *context, bool &yes) noexcept {
  DWORD value = 0;
  if (!read_dword(token_of(context), TokenIsAppContainer, value)) {
    return false;
  }
  yes = value != 0;
  return true;
}

// GetShellWindow makes the calling thread a GUI thread. The row is reached
// only after session, integrity and AppContainer passed (an AppContainer
// never reaches it), and no process with win32k calls disabled is known to
// host a DirectShow capture graph (the consumers measured load the filter in
// a browser's unsandboxed capture service or main process, OBS, ffmpeg).
bool read_session_user(void *context, bool &same) noexcept {
  same = session_user_is(token_of(context));
  return true;
}

bool read_elevation(void *context, TOKEN_ELEVATION_TYPE &type) noexcept {
  DWORD value = 0;
  if (!read_dword(token_of(context), TokenElevationType, value)) {
    return false;
  }
  type = static_cast<TOKEN_ELEVATION_TYPE>(value);
  return true;
}

// IsTokenRestricted returns FALSE both for "no" and for an error; only the
// last error tells them apart.
bool read_restricted(void *context, bool &yes) noexcept {
  HANDLE token = token_of(context);
  if (token == nullptr) {
    return false;
  }
  SetLastError(ERROR_SUCCESS);
  const BOOL restricted = IsTokenRestricted(token);
  if (!restricted && GetLastError() != ERROR_SUCCESS) {
    return false;
  }
  yes = restricted != FALSE;
  return true;
}

bool read_virtualized(void *context, bool &yes) noexcept {
  DWORD value = 0;
  if (!read_dword(token_of(context), TokenVirtualizationEnabled, value)) {
    return false;
  }
  yes = value != 0;
  return true;
}

// --- System libraries the DLL does not import -------------------------------

// A system DLL loaded once per process from System32 and kept; a caller
// that loses the race frees its extra reference. Not a delay-load import: a
// failing delay-load raises an exception inside the consumer.
HMODULE system_library(std::atomic<HMODULE> &slot,
                       const wchar_t *name) noexcept {
  HMODULE loaded = slot.load(std::memory_order_acquire);
  if (loaded != nullptr) {
    return loaded;
  }
  HMODULE fresh = LoadLibraryExW(name, nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
  if (fresh == nullptr) {
    return nullptr;
  }
  HMODULE expected = nullptr;
  if (!slot.compare_exchange_strong(expected, fresh,
                                    std::memory_order_acq_rel)) {
    FreeLibrary(fresh);
    return expected;
  }
  return fresh;
}

template <typename Function>
Function *function_in(HMODULE module, const char *name) noexcept {
  return module == nullptr
             ? nullptr
             : reinterpret_cast<Function *>(
                   reinterpret_cast<void *>(GetProcAddress(module, name)));
}

HMODULE user32() noexcept {
  static std::atomic<HMODULE> slot{nullptr};
  return system_library(slot, L"user32.dll");
}

HMODULE userenv() noexcept {
  static std::atomic<HMODULE> slot{nullptr};
  return system_library(slot, L"userenv.dll");
}

using GetShellWindowFn = HWND WINAPI();
using GetWindowThreadProcessIdFn = DWORD WINAPI(HWND, LPDWORD);
using CreateEnvironmentBlockFn = BOOL WINAPI(LPVOID *, HANDLE, BOOL);
using DestroyEnvironmentBlockFn = BOOL WINAPI(LPVOID);

// The token's user SID copied into `sid`.
bool user_of(HANDLE token, BYTE (&sid)[SECURITY_MAX_SID_SIZE]) noexcept {
  alignas(void *) BYTE buffer[sizeof(TOKEN_USER) + SECURITY_MAX_SID_SIZE];
  DWORD needed = 0;
  return token != nullptr &&
         GetTokenInformation(token, TokenUser, buffer, sizeof(buffer),
                             &needed) &&
         CopySid(sizeof(sid), sid,
                 reinterpret_cast<TOKEN_USER *>(buffer)->User.Sid) != FALSE;
}

// --- The command line -------------------------------------------------------

bool is_letter(wchar_t c) noexcept {
  return (c >= L'A' && c <= L'Z') || (c >= L'a' && c <= L'z');
}

// `X:\...`: a letter, a colon, a backslash. Nothing that starts with `\\`
// (a share, `\\?\`, `\\.\`) has this form.
bool has_drive_root(const wchar_t *path, size_t length) noexcept {
  return length >= 3 && is_letter(path[0]) && path[1] == L':' &&
         path[2] == L'\\';
}

// `"<path>" <argument>` into request.line; false when it does not fit.
bool write_line(StartRequest &request) noexcept {
  const wchar_t *argument = GARIM_STARTED_BY_CAMERA_ARGUMENT;
  const size_t path = wcsnlen(request.path, kLineChars);
  // Two quotes, a space, the argument and the NUL.
  if (path + 3 + wcslen(argument) + 1 > kLineChars) {
    return false;
  }
  return swprintf_s(request.line, kLineChars, L"\"%ls\" %ls", request.path,
                    argument) > 0;
}

// --- The installed layout ---------------------------------------------------

// The Program Files text's length without its one trailing backslash, or 0
// when it is no plain path: `X:\` and at least one character, no `/`, no
// doubled backslash (nor a second trailing one), no component `.` or `..`.
size_t plain_program_files(const wchar_t *text, size_t chars) noexcept {
  size_t length = wcsnlen(text, chars);
  if (length == chars) {
    return 0;
  }
  if (length > 0 && text[length - 1] == L'\\') {
    --length;
  }
  if (length < 4 || !has_drive_root(text, length)) {
    return 0;
  }
  size_t start = 3;
  for (size_t i = 3; i <= length; ++i) {
    if (i < length && text[i] == L'/') {
      return 0;
    }
    if (i == length || text[i] == L'\\') {
      const size_t part = i - start;
      const bool dots = text[start] == L'.' &&
                        (part == 1 || (part == 2 && text[start + 1] == L'.'));
      if (part == 0 || dots) {
        return 0;
      }
      start = i + 1;
    }
  }
  return length;
}

// True when `at` begins with the `length` characters of `part`, ignoring
// case, followed by a backslash; `at` then moves past that backslash. The
// caller has made sure `at` holds that many characters.
bool is_part_then_backslash(const wchar_t *&at, const wchar_t *part,
                            size_t length) noexcept {
  if (CompareStringOrdinal(at, static_cast<int>(length), part,
                           static_cast<int>(length), TRUE) != CSTR_EQUAL ||
      at[length] != L'\\') {
    return false;
  }
  at += length + 1;
  return true;
}

// A file name of its own: not empty, not `.` or `..`, no `\ / :`.
bool is_plain_file_part(const wchar_t *file) noexcept {
  return file[0] != L'\0' && wcscmp(file, L".") != 0 &&
         wcscmp(file, L"..") != 0 && wcspbrk(file, L"\\/:") == nullptr;
}

// --- The work item ----------------------------------------------------------

struct Queued {
  StartRequest *request;
  HMODULE pinned;
};

// The module reference taken at submit is released only when the callback
// has returned, so DllCanUnloadNow cannot unload a start in flight
// (microsoft/STL stl/src/taskscheduler.cpp @0cabaf3c: GetModuleHandleExW
// with FROM_ADDRESS at submit, FreeLibraryWhenCallbackReturns in the
// callback).
void CALLBACK run_queued(PTP_CALLBACK_INSTANCE instance,
                         void *context) noexcept {
  auto *queued = static_cast<Queued *>(context);
  FreeLibraryWhenCallbackReturns(instance, queued->pinned);
  run_start(queued->request);
  delete queued;
}

// --- The product ------------------------------------------------------------

bool product_read_path(void *, StartRequest &request) noexcept {
  return garim::read_installed_host(garim::product_target(),
                                    garim::drive_is_fixed, request);
}

bool product_submit(void *, StartRequest *request) noexcept {
  return submit_start(request);
}

// The product's session row, the first fact start_step reads and only after
// the pacing word allowed a decision: it opens the process token (never the
// thread's: the host runs as the process) and reads its session, so a step
// inside the gap opens nothing. A token that cannot be opened or read fails
// this row, and the session row refuses; the rows after it are not read.
bool open_and_read_session(void *context, DWORD &id) noexcept {
  auto *facts = static_cast<TokenFacts *>(context);
  if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &facts->token)) {
    facts->token = nullptr;
    return false;
  }
  return read_dword(facts->token, TokenSessionId, id);
}

// Closes the token the session row opened, if it opened one.
struct TokenCloser {
  TokenFacts &facts;
  ~TokenCloser() {
    if (facts.token != nullptr) {
      CloseHandle(facts.token);
    }
  }
};

} // namespace

Refusal first_refusal(const FactSource &facts) noexcept {
  return check_rows(facts);
}

FactSource token_fact_source(TokenFacts &facts) noexcept {
  return FactSource{&facts,
                    read_session,
                    read_integrity,
                    read_app_container,
                    read_session_user,
                    read_elevation,
                    read_restricted,
                    read_virtualized};
}

bool session_user_is(HANDLE token) noexcept {
  HMODULE module = user32();
  auto *shell_window = function_in<GetShellWindowFn>(module, "GetShellWindow");
  auto *window_process = function_in<GetWindowThreadProcessIdFn>(
      module, "GetWindowThreadProcessId");
  if (shell_window == nullptr || window_process == nullptr) {
    return false;
  }
  HWND shell = shell_window();
  DWORD pid = 0;
  if (shell == nullptr || window_process(shell, &pid) == 0 || pid == 0) {
    return false;
  }
  UniqueHandle process(
      OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid));
  HANDLE raw = nullptr;
  if (!process || !OpenProcessToken(process.get(), TOKEN_QUERY, &raw)) {
    return false;
  }
  UniqueHandle shell_token(raw);
  alignas(void *) BYTE ours[SECURITY_MAX_SID_SIZE];
  alignas(void *) BYTE theirs[SECURITY_MAX_SID_SIZE];
  return user_of(token, ours) && user_of(shell_token.get(), theirs) &&
         EqualSid(ours, theirs) != FALSE;
}

bool may_start(uint64_t now, uint64_t gap_ticks,
               std::atomic<uint64_t> &last) noexcept {
  uint64_t seen = last.load();
  if (seen != 0 && (seen > now || now - seen < gap_ticks)) {
    return false;
  }
  return last.compare_exchange_strong(seen, now > 1 ? now : 1);
}

bool read_machine_text(HKEY root, const wchar_t *key, const wchar_t *value,
                       StartRequest &request) noexcept {
  DWORD size = sizeof(request.path);
  const LSTATUS status = RegGetValueW(
      root, key, value, RRF_RT_REG_SZ | RRF_NOEXPAND | RRF_SUBKEY_WOW6464KEY,
      nullptr, request.path, &size);
  if (status != ERROR_SUCCESS) {
    request.path[0] = L'\0';
    return false;
  }
  return true;
}

bool host_path_from(const wchar_t *module_path, const ProductTarget &names,
                    wchar_t *path, size_t chars) noexcept {
  const size_t length = plain_program_files(path, chars);
  const size_t directory = wcslen(names.directory_name);
  const size_t filters = wcslen(names.filters_name);
  const size_t file = wcslen(names.file_name);
  if (length == 0 || length + 1 + directory + 1 + file + 1 > chars) {
    return false;
  }
  // <Program Files>\<directory>\<filters>\, then the module's own file.
  const size_t prefix = length + 1 + directory + 1 + filters + 1;
  const wchar_t *at = module_path;
  if (wcsnlen(module_path, prefix + 1) <= prefix ||
      !is_part_then_backslash(at, path, length) ||
      !is_part_then_backslash(at, names.directory_name, directory) ||
      !is_part_then_backslash(at, names.filters_name, filters) ||
      !is_plain_file_part(at)) {
    return false;
  }
  path[length] = L'\\';
  wmemcpy(path + length + 1, names.directory_name, directory);
  path[length + 1 + directory] = L'\\';
  wmemcpy(path + length + 2 + directory, names.file_name, file + 1);
  return true;
}

bool own_module_path(wchar_t *buffer, DWORD chars) noexcept {
  const DWORD length = GetModuleFileNameW(module_instance(), buffer, chars);
  return length != 0 && length < chars;
}

// request.line holds the module's path only until build_command_line
// writes the line over it; request.path holds Windows' text, then the
// host's path.
bool read_installed_host(const ProductTarget &target,
                         bool (*is_fixed)(const wchar_t *root),
                         StartRequest &request) noexcept {
  return read_machine_text(target.root, target.key, target.value, request) &&
         own_module_path(request.line, static_cast<DWORD>(kLineChars)) &&
         host_path_from(request.line, target, request.path, kLineChars) &&
         build_command_line(request, target.file_name, is_fixed);
}

bool drive_is_fixed(const wchar_t *root) noexcept {
  return GetDriveTypeW(root) == DRIVE_FIXED;
}

bool build_command_line(StartRequest &request, const wchar_t *file_name,
                        bool (*is_fixed)(const wchar_t *root)) noexcept {
  const size_t length = wcsnlen(request.path, kLineChars);
  if (length == kLineChars || wcschr(request.path, L'"') != nullptr) {
    return false;
  }
  if (!has_drive_root(request.path, length)) {
    return false;
  }
  const wchar_t *last = wcsrchr(request.path, L'\\');
  const auto last_at = static_cast<size_t>(last - request.path);
  const wchar_t root[] = {request.path[0], L':', L'\\', L'\0'};
  if (CompareStringOrdinal(last + 1, -1, file_name, -1, TRUE) != CSTR_EQUAL ||
      !is_fixed(root) || !write_line(request)) {
    return false;
  }
  // The root keeps its backslash: `C:` alone is the drive's current
  // directory, not its root.
  const size_t directory = last_at == 2 ? last_at + 1 : last_at;
  wmemcpy(request.directory, request.path, directory);
  request.directory[directory] = L'\0';
  return true;
}

StartResult start(StartRequest &request) noexcept {
  HMODULE module = userenv();
  auto *create_block =
      function_in<CreateEnvironmentBlockFn>(module, "CreateEnvironmentBlock");
  auto *destroy_block =
      function_in<DestroyEnvironmentBlockFn>(module, "DestroyEnvironmentBlock");
  if (create_block == nullptr || destroy_block == nullptr) {
    return {StartStep::Library, GetLastError()};
  }
  // TOKEN_DUPLICATE as well: CreateEnvironmentBlock needs it for a primary
  // token.
  HANDLE raw = nullptr;
  if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE,
                        &raw)) {
    return {StartStep::Token, GetLastError()};
  }
  UniqueHandle token(raw);
  // The environment a new logon of this user gets, not the consumer's: its
  // variables (PATH, compatibility layers, profilers) would change what the
  // host loads. Firefox builds its post-update child's environment the same
  // way (toolkit/mozapps/update/common/PostUpdateEnvironment.cpp L19-30
  // @124a6f50).
  void *block = nullptr;
  if (!create_block(&block, token.get(), FALSE)) {
    return {StartStep::Environment, GetLastError()};
  }
  struct BlockGuard {
    DestroyEnvironmentBlockFn *destroy;
    void *block;
    ~BlockGuard() { destroy(block); }
  } guard{destroy_block, block};
  // The interactive desktop, not the consumer's (which may be private), as
  // Firefox's restart does (toolkit/xre/nsWindowsRestart.cpp L144
  // @124a6f50). Writable, as CreateProcessW asks.
  wchar_t desktop[] = L"winsta0\\Default";
  STARTUPINFOW startup{};
  startup.cb = sizeof(startup);
  startup.lpDesktop = desktop;
  // The consumer's error mode and a below-normal priority class would
  // otherwise reach the host.
  const DWORD flags = DETACHED_PROCESS | CREATE_UNICODE_ENVIRONMENT |
                      CREATE_DEFAULT_ERROR_MODE | NORMAL_PRIORITY_CLASS;
  PROCESS_INFORMATION info{};
  BOOL created = CreateProcessW(request.path, request.line, nullptr, nullptr,
                                FALSE, flags | CREATE_BREAKAWAY_FROM_JOB, block,
                                request.directory, &startup, &info);
  DWORD error = created ? ERROR_SUCCESS : GetLastError();
  if (!created && error == ERROR_ACCESS_DENIED) {
    // A job without JOB_OBJECT_LIMIT_BREAKAWAY_OK refuses the breakaway
    // alone; the line is written again, since CreateProcessW may have
    // changed the buffer.
    if (!write_line(request)) {
      return {StartStep::Create, error};
    }
    created =
        CreateProcessW(request.path, request.line, nullptr, nullptr, FALSE,
                       flags, block, request.directory, &startup, &info);
    error = created ? ERROR_SUCCESS : GetLastError();
  }
  if (!created) {
    return {StartStep::Create, error};
  }
  CloseHandle(info.hThread);
  CloseHandle(info.hProcess);
  return {StartStep::None, ERROR_SUCCESS};
}

void run_start(StartRequest *request) noexcept {
  const StartResult result = start(*request);
  if (result.step != StartStep::None) {
#ifndef NDEBUG
    debug_log(L"host start failed: step %d, error %lu",
              static_cast<int>(result.step), result.error);
#endif
    uint64_t expected = request->stamp;
    request->under_way->compare_exchange_strong(expected, 0);
  }
  delete request;
}

bool submit_start(StartRequest *request) noexcept {
  HMODULE pinned = nullptr;
  if (!GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                          reinterpret_cast<LPCWSTR>(&run_queued), &pinned)) {
    return false;
  }
  auto *queued = new (std::nothrow) Queued{request, pinned};
  if (queued == nullptr ||
      !TrySubmitThreadpoolCallback(run_queued, queued, nullptr)) {
    delete queued;
    FreeLibrary(pinned);
    return false;
  }
  return true;
}

StepOutcome start_step(uint64_t now, uint64_t gap_ticks,
                       std::atomic<uint64_t> &pacing,
                       std::atomic<uint64_t> &under_way, const StartDeps &deps,
                       uint64_t &stamp, Refusal &reason) noexcept {
  if (!may_start(now, gap_ticks, pacing)) {
    return StepOutcome::NotYet;
  }
  reason = first_refusal(deps.facts);
  if (reason != Refusal::None) {
    return StepOutcome::Refused;
  }
  auto *request = new (std::nothrow) StartRequest;
  if (request == nullptr || !deps.read_path(deps.context, *request)) {
    delete request;
    reason = Refusal::NoPath;
    return StepOutcome::Refused;
  }
  stamp = now > 1 ? now : 1;
  request->stamp = stamp;
  request->under_way = &under_way;
  under_way.store(stamp);
  if (!deps.submit(deps.context, request)) {
    uint64_t expected = stamp;
    under_way.compare_exchange_strong(expected, 0);
    delete request;
    return StepOutcome::SubmitFailed;
  }
  return StepOutcome::Submitted;
}

ProductTarget product_target() noexcept {
  return ProductTarget{HKEY_LOCAL_MACHINE,
                       L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion",
                       L"ProgramFilesDir",
                       GARIM_INSTALL_DIRECTORY_NAME,
                       GARIM_FILTERS_DIRECTORY_NAME,
                       GARIM_HOST_FILE_NAME};
}

StepOutcome product_start_step(uint64_t now, uint64_t gap_ticks,
                               uint64_t &stamp, Refusal &reason) noexcept {
  TokenFacts token{nullptr, 0};
  const TokenCloser closer{token};
  FactSource facts = token_fact_source(token);
  facts.session = open_and_read_session;
  const StartDeps deps{facts, nullptr, product_read_path, product_submit};
  const StepOutcome outcome = start_step(
      now, gap_ticks, g_start_pacing, g_start_under_way, deps, stamp, reason);
#ifndef NDEBUG
  if (outcome != StepOutcome::NotYet) {
    debug_log(L"host start: outcome %d, refusal %d", static_cast<int>(outcome),
              static_cast<int>(reason));
  }
#endif
  return outcome;
}

} // namespace garim
