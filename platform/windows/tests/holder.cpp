// SPDX-License-Identifier: GPL-3.0-or-later
//
// garim-test-holder <mode> <path> <event-name> [<seconds>]: holds a file
// the way a program using Garim Camera, or Garim itself, would, for the
// installer's tests. Modes:
//   load         LoadLibraryW(path): a filter loaded as a browser loads it;
//   image        nothing is opened: the running image is what is held (the
//                tests install it as the host);
//   read         CreateFileW(path, GENERIC_READ, FILE_SHARE_READ);
//   read-delete  the same, sharing read and delete.
// It then prints "ready", waits until the named event (made if the test has
// not made it) is set or the seconds have passed, lets go and exits 0. Exit
// 1 when the hold could not be taken, 64 for bad arguments.
//
// A console program with no window; it imports kernel32 alone (the static
// CRT included), so it passes package.ps1's checks when staged as the host.
// Built three times: with a version resource whose description is "Garim
// Test Holder", with a description of one space, and with no version
// resource, which Restart Manager names by the file name.

#include <windows.h>

#include <cstdio>
#include <cwchar>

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

class OwnedLibrary {
public:
  explicit OwnedLibrary(HMODULE module) : module_(module) {}
  ~OwnedLibrary() {
    if (module_ != nullptr) {
      FreeLibrary(module_);
    }
  }
  OwnedLibrary(const OwnedLibrary &) = delete;
  OwnedLibrary &operator=(const OwnedLibrary &) = delete;
  bool valid() const { return module_ != nullptr; }

private:
  HMODULE module_;
};

int usage() {
  std::printf("usage: garim-test-holder load|image|read|read-delete <path> "
              "<event-name> [<seconds>]\n");
  return 64;
}

int failed(const char *what) {
  std::printf("holder: %s failed, error %lu\n", what,
              static_cast<unsigned long>(GetLastError()));
  std::fflush(stdout);
  return 1;
}

// Prints "ready" and waits for the event or the time limit.
int hold_until_released(HANDLE event, DWORD limit) {
  std::printf("ready\n");
  std::fflush(stdout);
  const DWORD result = WaitForSingleObject(event, limit);
  if (result != WAIT_OBJECT_0 && result != WAIT_TIMEOUT) {
    return failed("WaitForSingleObject");
  }
  return 0;
}

int open_and_hold(const wchar_t *path, DWORD sharing, HANDLE event,
                  DWORD limit) {
  OwnedHandle file(CreateFileW(path, GENERIC_READ, sharing, nullptr,
                               OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr));
  if (!file.valid()) {
    return failed("CreateFileW");
  }
  return hold_until_released(event, limit);
}

} // namespace

int wmain(int argc, wchar_t **argv) {
  if (argc != 4 && argc != 5) {
    return usage();
  }
  const wchar_t *mode = argv[1];
  const wchar_t *path = argv[2];
  DWORD limit = INFINITE;
  if (argc == 5) {
    wchar_t *end = nullptr;
    const unsigned long seconds = std::wcstoul(argv[4], &end, 10);
    if (end == argv[4] || *end != L'\0' || seconds == 0 || seconds > 3600) {
      return usage();
    }
    limit = static_cast<DWORD>(seconds * 1000);
  }
  OwnedHandle event(CreateEventW(nullptr, TRUE, FALSE, argv[3]));
  if (!event.valid()) {
    return failed("CreateEventW");
  }
  if (std::wcscmp(mode, L"load") == 0) {
    OwnedLibrary library(LoadLibraryW(path));
    if (!library.valid()) {
      return failed("LoadLibraryW");
    }
    return hold_until_released(event.get(), limit);
  }
  if (std::wcscmp(mode, L"image") == 0) {
    return hold_until_released(event.get(), limit);
  }
  if (std::wcscmp(mode, L"read") == 0) {
    return open_and_hold(path, FILE_SHARE_READ, event.get(), limit);
  }
  if (std::wcscmp(mode, L"read-delete") == 0) {
    return open_and_hold(path, FILE_SHARE_READ | FILE_SHARE_DELETE,
                         event.get(), limit);
  }
  return usage();
}
