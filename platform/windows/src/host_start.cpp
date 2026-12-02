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

// The index of the backslash that ends the path's root (`X:\` or
// `\\server\share\`), or SIZE_MAX when the path has no such root.
size_t root_end(const wchar_t *path, size_t length) noexcept {
  if (length >= 3 && is_letter(path[0]) && path[1] == L':' &&
      path[2] == L'\\') {
    return 2;
  }
  if (length < 3 || path[0] != L'\\' || path[1] != L'\\' || path[2] == L'?' ||
      path[2] == L'.' || path[2] == L'\\') {
    return SIZE_MAX;
  }
  const wchar_t *server_end = wcschr(path + 2, L'\\');
  if (server_end == nullptr || server_end[1] == L'\\' ||
      server_end[1] == L'\0') {
    return SIZE_MAX;
  }
  const wchar_t *share_end = wcschr(server_end + 1, L'\\');
  return share_end == nullptr ? SIZE_MAX
                              : static_cast<size_t>(share_end - path);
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
  const ProductTarget target = product_target();
  return read_host_path(target.root, target.key, target.value, request) &&
         build_command_line(request, target.file_name);
}

bool product_submit(void *, StartRequest *request) noexcept {
  return submit_start(request);
}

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

bool read_host_path(HKEY root, const wchar_t *key, const wchar_t *value,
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

bool build_command_line(StartRequest &request,
                        const wchar_t *file_name) noexcept {
  const size_t length = wcsnlen(request.path, kLineChars);
  if (length == kLineChars || wcschr(request.path, L'"') != nullptr) {
    return false;
  }
  const size_t root = root_end(request.path, length);
  if (root == SIZE_MAX) {
    return false;
  }
  const wchar_t *last = wcsrchr(request.path, L'\\');
  const auto last_at = static_cast<size_t>(last - request.path);
  if (last_at < root ||
      CompareStringOrdinal(last + 1, -1, file_name, -1, TRUE) != CSTR_EQUAL ||
      !write_line(request)) {
    return false;
  }
  // The root keeps its backslash: `C:` alone is the drive's current
  // directory, not its root.
  const size_t directory = last_at == root ? last_at + 1 : last_at;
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
  return ProductTarget{HKEY_LOCAL_MACHINE, GARIM_HOST_PATH_KEY,
                       GARIM_HOST_PATH_VALUE, GARIM_HOST_FILE_NAME};
}

StepOutcome product_start_step(uint64_t now, uint64_t gap_ticks,
                               uint64_t &stamp, Refusal &reason) noexcept {
  // The process token, never the thread's: the host runs as the process.
  // Opened once per decision; if it cannot be, every reader fails and the
  // session row refuses.
  HANDLE raw = nullptr;
  TokenFacts facts{nullptr, 0};
  if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw)) {
    facts.token = raw;
    if (!read_dword(raw, TokenSessionId, facts.session)) {
      facts.token = nullptr;
    }
  }
  UniqueHandle token(raw);
  const StartDeps deps{token_fact_source(facts), nullptr, product_read_path,
                       product_submit};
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
