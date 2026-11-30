// SPDX-License-Identifier: GPL-3.0-or-later
//
// Owners for the handles, keys and COM allocations the filter uses, so that
// every exit path releases what it took (windows-dshow.md: RAII for all
// handles), and the one logging function.
#pragma once

#include <windows.h>

#include <dshow.h>
#include <wrl/client.h>

#include <cstdarg>
#include <cwchar>

namespace garim {

using Microsoft::WRL::ComPtr;

// A kernel handle closed on destruction. Holds null or a valid handle, never
// INVALID_HANDLE_VALUE (callers convert that to null).
class UniqueHandle {
public:
  UniqueHandle() noexcept = default;
  explicit UniqueHandle(HANDLE handle) noexcept : handle_(handle) {}
  UniqueHandle(const UniqueHandle &) = delete;
  UniqueHandle &operator=(const UniqueHandle &) = delete;
  ~UniqueHandle() { reset(); }

  HANDLE get() const noexcept { return handle_; }
  explicit operator bool() const noexcept { return handle_ != nullptr; }
  void reset(HANDLE handle = nullptr) noexcept {
    if (handle_ != nullptr) {
      CloseHandle(handle_);
    }
    handle_ = handle;
  }
  HANDLE release() noexcept {
    HANDLE handle = handle_;
    handle_ = nullptr;
    return handle;
  }

private:
  HANDLE handle_ = nullptr;
};

// A registry key closed on destruction.
class RegKey {
public:
  RegKey() noexcept = default;
  RegKey(const RegKey &) = delete;
  RegKey &operator=(const RegKey &) = delete;
  ~RegKey() {
    if (key_ != nullptr) {
      RegCloseKey(key_);
    }
  }

  HKEY get() const noexcept { return key_; }
  HKEY *put() noexcept { return &key_; }

private:
  HKEY key_ = nullptr;
};

// An SRWLOCK held exclusively, or shared, for the guard's scope.
class ExclusiveLock {
public:
  explicit ExclusiveLock(SRWLOCK &lock) noexcept : lock_(lock) {
    AcquireSRWLockExclusive(&lock_);
  }
  ExclusiveLock(const ExclusiveLock &) = delete;
  ExclusiveLock &operator=(const ExclusiveLock &) = delete;
  ~ExclusiveLock() { ReleaseSRWLockExclusive(&lock_); }

private:
  SRWLOCK &lock_;
};

class SharedLock {
public:
  explicit SharedLock(SRWLOCK &lock) noexcept : lock_(lock) {
    AcquireSRWLockShared(&lock_);
  }
  SharedLock(const SharedLock &) = delete;
  SharedLock &operator=(const SharedLock &) = delete;
  ~SharedLock() { ReleaseSRWLockShared(&lock_); }

private:
  SRWLOCK &lock_;
};

// CoInitializeEx with the matching CoUninitialize, which runs only if the
// initialisation succeeded (S_FALSE, already initialised, counts as success
// and is balanced as COM requires).
class CoInit {
public:
  explicit CoInit(DWORD model) noexcept
      : result_(CoInitializeEx(nullptr, model)) {}
  CoInit(const CoInit &) = delete;
  CoInit &operator=(const CoInit &) = delete;
  ~CoInit() {
    if (SUCCEEDED(result_)) {
      CoUninitialize();
    }
  }
  HRESULT result() const noexcept { return result_; }

private:
  HRESULT result_;
};

// Frees the parts of a media type that live in task memory, as callers of
// DirectShow interfaces free them.
inline void free_media_type_contents(AM_MEDIA_TYPE &type) noexcept {
  if (type.pbFormat != nullptr) {
    CoTaskMemFree(type.pbFormat);
    type.pbFormat = nullptr;
  }
  type.cbFormat = 0;
  if (type.pUnk != nullptr) {
    type.pUnk->Release();
    type.pUnk = nullptr;
  }
}

inline void delete_media_type(AM_MEDIA_TYPE *type) noexcept {
  if (type != nullptr) {
    free_media_type_contents(*type);
    CoTaskMemFree(type);
  }
}

// A media type allocated with CoTaskMemAlloc, freed with delete_media_type.
class MediaTypePtr {
public:
  MediaTypePtr() noexcept = default;
  explicit MediaTypePtr(AM_MEDIA_TYPE *type) noexcept : type_(type) {}
  MediaTypePtr(const MediaTypePtr &) = delete;
  MediaTypePtr &operator=(const MediaTypePtr &) = delete;
  ~MediaTypePtr() { delete_media_type(type_); }

  AM_MEDIA_TYPE *get() const noexcept { return type_; }
  AM_MEDIA_TYPE **put() noexcept {
    delete_media_type(type_);
    type_ = nullptr;
    return &type_;
  }
  AM_MEDIA_TYPE *release() noexcept {
    AM_MEDIA_TYPE *type = type_;
    type_ = nullptr;
    return type;
  }

private:
  AM_MEDIA_TYPE *type_ = nullptr;
};

// One line to the debugger output, prefixed "garim-camera: ". It writes no
// file and sends nothing. Never called per frame and never with pixel data.
inline void debug_log(const wchar_t *format, ...) noexcept {
  wchar_t line[256] = L"garim-camera: ";
  const size_t prefix = wcslen(line);
  va_list args;
  va_start(args, format);
  // One character is kept free for the newline, so wcscat_s cannot fail.
  _vsnwprintf_s(line + prefix, _countof(line) - prefix - 1, _TRUNCATE, format,
                args);
  va_end(args);
  wcscat_s(line, L"\n");
  OutputDebugStringW(line);
}

} // namespace garim
