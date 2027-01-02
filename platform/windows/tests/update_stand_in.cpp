// SPDX-License-Identifier: GPL-3.0-or-later
//
// garim-update-stand-in: stands in for Garim's host in the installer's
// tests of the update mode (installer\garim.iss, UpdateMode); the tests
// stage it as garim-app.exe. Three uses:
//   --event <name> [--stay]   makes the manual-reset event <name>, new, with
//                             the default security; prints "ready" and
//                             waits for the event; prints "signalled" when
//                             it is set and exits 0, or with --stay waits
//                             until its standard input closes, then exits
//                             0. Exit 3 when the name exists already; exit
//                             2 when nothing sets the event within 600 s,
//                             so a stand-in whose test was killed ends.
//   --event <name> --child <milliseconds> [--child-first]
//                             as above (without --stay), and before
//                             "ready" starts a child from its own file,
//                             which stands for Garim's capture process
//                             (ADR-0032): "<own path>" --linger <own pid>
//                             <milliseconds>, inheriting no handle; prints
//                             "child <pid>" after "ready". With
//                             --child-first it ends the child (exit code 6)
//                             after "signalled" and waits for its end
//                             before it exits; exit 5 when the child has
//                             not ended within 30 s. <milliseconds> is 1 to
//                             600000.
//   --linger <pid> <milliseconds>
//                             the child: waits for the process <pid> to
//                             end, then <milliseconds> more, and exits 0;
//                             it keeps its file mapped by running from it.
//                             Exit 4 when it cannot open that process, 2
//                             when that process still runs 120 s after
//                             the child's start.
//   --update-outcome=<token>  what Setup starts at the end of an update:
//                             reads the REG_SZ value UpdateRecord under
//                             HKLM\SOFTWARE\GarimTest (64-bit view) and
//                             writes one line to the file it names,
//                             "argument=<the argument> user=<name>
//                             integrity=<level> pid=<id>"; with no such
//                             value it writes nothing. Exits 0.
// Exit 1 when a call fails, 64 for other arguments.
//
// A console program with no window and no filter code; it imports from
// kernel32 and advapi32 alone (the static CRT included), so it passes
// package.ps1's checks when staged as the host.

#include <windows.h>

#include <cstdio>
#include <cwchar>
#include <string>

namespace {

class OwnedHandle {
public:
  explicit OwnedHandle(HANDLE handle) : handle_(handle) {}
  ~OwnedHandle() {
    if (valid()) {
      CloseHandle(handle_);
    }
  }
  OwnedHandle(const OwnedHandle &) = delete;
  OwnedHandle &operator=(const OwnedHandle &) = delete;
  bool valid() const {
    return handle_ != nullptr && handle_ != INVALID_HANDLE_VALUE;
  }
  HANDLE get() const { return handle_; }

private:
  HANDLE handle_;
};

constexpr wchar_t kOutcomePrefix[] = L"--update-outcome=";
constexpr DWORD kEventLimit = 600 * 1000;
constexpr DWORD kLingerLimit = 120 * 1000;
constexpr DWORD kChildEndLimit = 30 * 1000;
constexpr unsigned long long kChildMostMs = 600 * 1000;
constexpr unsigned long long kMostProcessId = 0xFFFFFFFF;

int usage() {
  std::printf("usage: garim-update-stand-in --event <name> [--stay] | "
              "--event <name> --child <milliseconds> [--child-first] | "
              "--linger <pid> <milliseconds> | --update-outcome=<token>\n");
  return 64;
}

int failed(const char *what) {
  std::printf("stand-in: %s failed, error %lu\n", what,
              static_cast<unsigned long>(GetLastError()));
  std::fflush(stdout);
  return 1;
}

void say(const char *line) {
  std::printf("%s\n", line);
  std::fflush(stdout);
}

// Reads standard input until it ends or fails.
void wait_for_input_to_close() {
  const HANDLE input = GetStdHandle(STD_INPUT_HANDLE);
  char buffer[64];
  DWORD read = 0;
  while (ReadFile(input, buffer, sizeof buffer, &read, nullptr) && read > 0) {
  }
}

// The decimal number <text>, digits only, from 1 to <most>.
bool parse_number(const wchar_t *text, unsigned long long most, DWORD &value) {
  if (*text == L'\0') {
    return false;
  }
  unsigned long long number = 0;
  for (; *text != L'\0'; ++text) {
    if (*text < L'0' || *text > L'9') {
      return false;
    }
    number = number * 10 + static_cast<unsigned long long>(*text - L'0');
    if (number > most) {
      return false;
    }
  }
  if (number == 0) {
    return false;
  }
  value = static_cast<DWORD>(number);
  return true;
}

// Starts "<own path>" --linger <own pid> <milliseconds> with no handle
// inherited, so the child holds none of this process's redirected standard
// handles.
bool start_child(const wchar_t *milliseconds, PROCESS_INFORMATION &child) {
  wchar_t path[MAX_PATH];
  const DWORD length = GetModuleFileNameW(nullptr, path, MAX_PATH);
  if (length == 0 || length == MAX_PATH) {
    return false;
  }
  std::wstring command = L"\"" + std::wstring(path) + L"\" --linger " +
                         std::to_wstring(GetCurrentProcessId()) + L" " +
                         milliseconds;
  STARTUPINFOW startup{};
  startup.cb = sizeof startup;
  return CreateProcessW(path, command.data(), nullptr, nullptr, FALSE,
                        CREATE_NO_WINDOW, nullptr, nullptr, &startup,
                        &child) != FALSE;
}

// <child_ms> is null when no child is asked for.
int wait_for_event(const wchar_t *name, bool stay, const wchar_t *child_ms,
                   bool child_first) {
  OwnedHandle event(CreateEventW(nullptr, TRUE, FALSE, name));
  if (!event.valid()) {
    return failed("CreateEventW");
  }
  if (GetLastError() == ERROR_ALREADY_EXISTS) {
    say("exists");
    return 3;
  }
  PROCESS_INFORMATION started{};
  if (child_ms != nullptr && !start_child(child_ms, started)) {
    return failed("CreateProcessW");
  }
  OwnedHandle child(started.hProcess);
  OwnedHandle child_thread(started.hThread);
  say("ready");
  if (child.valid()) {
    std::printf("child %lu\n", static_cast<unsigned long>(started.dwProcessId));
    std::fflush(stdout);
  }
  const DWORD result = WaitForSingleObject(event.get(), kEventLimit);
  if (result == WAIT_TIMEOUT) {
    return 2;
  }
  if (result != WAIT_OBJECT_0) {
    return failed("WaitForSingleObject");
  }
  say("signalled");
  if (stay) {
    wait_for_input_to_close();
  }
  if (child_first) {
    if (!TerminateProcess(child.get(), 6)) {
      return failed("TerminateProcess");
    }
    const DWORD ended = WaitForSingleObject(child.get(), kChildEndLimit);
    if (ended == WAIT_TIMEOUT) {
      return 5;
    }
    if (ended != WAIT_OBJECT_0) {
      return failed("WaitForSingleObject");
    }
  }
  return 0;
}

// The child of --child: stays while its host runs (at most kLingerLimit),
// then <milliseconds> more.
int linger(const wchar_t *host_id, const wchar_t *milliseconds) {
  DWORD id = 0;
  DWORD ms = 0;
  if (!parse_number(host_id, kMostProcessId, id) ||
      !parse_number(milliseconds, kChildMostMs, ms)) {
    return usage();
  }
  OwnedHandle host(OpenProcess(SYNCHRONIZE, FALSE, id));
  if (!host.valid()) {
    return 4;
  }
  const DWORD result = WaitForSingleObject(host.get(), kLingerLimit);
  if (result == WAIT_TIMEOUT) {
    return 2;
  }
  if (result != WAIT_OBJECT_0) {
    return failed("WaitForSingleObject");
  }
  Sleep(ms);
  return 0;
}

// The name of this process's mandatory integrity level, or its number.
std::wstring integrity_level() {
  HANDLE raw = nullptr;
  if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw)) {
    return L"unknown";
  }
  OwnedHandle token(raw);
  alignas(TOKEN_MANDATORY_LABEL) unsigned char buffer[128];
  DWORD size = 0;
  if (!GetTokenInformation(token.get(), TokenIntegrityLevel, buffer,
                           sizeof buffer, &size)) {
    return L"unknown";
  }
  const auto *label = reinterpret_cast<TOKEN_MANDATORY_LABEL *>(buffer);
  const PSID sid = label->Label.Sid;
  const DWORD rid = *GetSidSubAuthority(sid, *GetSidSubAuthorityCount(sid) - 1);
  switch (rid) {
  case SECURITY_MANDATORY_LOW_RID:
    return L"Low";
  case SECURITY_MANDATORY_MEDIUM_RID:
    return L"Medium";
  case SECURITY_MANDATORY_HIGH_RID:
    return L"High";
  case SECURITY_MANDATORY_SYSTEM_RID:
    return L"System";
  default:
    return std::to_wstring(rid);
  }
}

std::wstring user_name() {
  wchar_t name[257];
  DWORD size = 257;
  if (!GetUserNameW(name, &size)) {
    return L"unknown";
  }
  return name;
}

int write_line(const wchar_t *path, const std::wstring &line) {
  const int bytes = WideCharToMultiByte(CP_UTF8, 0, line.c_str(),
                                        static_cast<int>(line.size()), nullptr,
                                        0, nullptr, nullptr);
  std::string text(static_cast<size_t>(bytes), '\0');
  WideCharToMultiByte(CP_UTF8, 0, line.c_str(), static_cast<int>(line.size()),
                      text.data(), bytes, nullptr, nullptr);
  OwnedHandle file(CreateFileW(path, GENERIC_WRITE, FILE_SHARE_READ, nullptr,
                               CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr));
  if (!file.valid()) {
    return failed("CreateFileW");
  }
  DWORD written = 0;
  if (!WriteFile(file.get(), text.data(), static_cast<DWORD>(text.size()),
                 &written, nullptr) ||
      written != text.size()) {
    return failed("WriteFile");
  }
  return 0;
}

int record_outcome(const wchar_t *argument) {
  wchar_t path[MAX_PATH];
  DWORD size = sizeof path;
  const LSTATUS status =
      RegGetValueW(HKEY_LOCAL_MACHINE, L"SOFTWARE\\GarimTest", L"UpdateRecord",
                   RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY, nullptr, path, &size);
  if (status == ERROR_FILE_NOT_FOUND) {
    return 0;
  }
  if (status != ERROR_SUCCESS) {
    SetLastError(static_cast<DWORD>(status));
    return failed("RegGetValueW");
  }
  const std::wstring line = L"argument=" + std::wstring(argument) + L" user=" +
                            user_name() + L" integrity=" + integrity_level() +
                            L" pid=" + std::to_wstring(GetCurrentProcessId()) +
                            L"\r\n";
  return write_line(path, line);
}

} // namespace

int wmain(int argc, wchar_t **argv) {
  if (argc == 2 &&
      std::wcsncmp(argv[1], kOutcomePrefix, std::wcslen(kOutcomePrefix)) == 0) {
    return record_outcome(argv[1]);
  }
  if (argc == 4 && std::wcscmp(argv[1], L"--linger") == 0) {
    return linger(argv[2], argv[3]);
  }
  if ((argc == 3 || argc == 4) && std::wcscmp(argv[1], L"--event") == 0) {
    if (argc == 4 && std::wcscmp(argv[3], L"--stay") != 0) {
      return usage();
    }
    return wait_for_event(argv[2], argc == 4, nullptr, false);
  }
  if ((argc == 5 || argc == 6) && std::wcscmp(argv[1], L"--event") == 0 &&
      std::wcscmp(argv[3], L"--child") == 0) {
    DWORD ms = 0;
    if (!parse_number(argv[4], kChildMostMs, ms) ||
        (argc == 6 && std::wcscmp(argv[5], L"--child-first") != 0)) {
      return usage();
    }
    return wait_for_event(argv[2], false, argv[4], argc == 6);
  }
  return usage();
}
