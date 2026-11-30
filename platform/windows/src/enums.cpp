// SPDX-License-Identifier: GPL-3.0-or-later

#include "enums.h"

#include "com_util.h"
#include "media_types.h"
#include "module.h"

#include <atomic>
#include <new>

namespace garim {

namespace {

// The shared parts of both enumerators: reference count, module count, the
// owner kept alive, and the cursor over `Count` items.
template <class Interface, ULONG Count> class Enumerator : public Interface {
public:
  Enumerator(IUnknown *owner, ULONG position) noexcept
      : owner_(owner), position_(position < Count ? position : Count) {}
  virtual ~Enumerator() = default;

  STDMETHODIMP QueryInterface(REFIID iid, void **out) noexcept override {
    if (out == nullptr) {
      return E_POINTER;
    }
    if (iid == IID_IUnknown || iid == __uuidof(Interface)) {
      *out = static_cast<Interface *>(this);
      AddRef();
      return S_OK;
    }
    *out = nullptr;
    return E_NOINTERFACE;
  }
  STDMETHODIMP_(ULONG) AddRef() noexcept override { return ++refs_; }
  STDMETHODIMP_(ULONG) Release() noexcept override {
    const ULONG left = --refs_;
    if (left == 0) {
      delete this;
    }
    return left;
  }
  STDMETHODIMP Skip(ULONG count) noexcept override {
    const ULONG left = Count - position_;
    position_ = count > left ? Count : position_ + count;
    return count > left ? S_FALSE : S_OK;
  }
  STDMETHODIMP Reset() noexcept override {
    position_ = 0;
    return S_OK;
  }

protected:
  // COM's rule for Next: `fetched` may be null only when one item is asked.
  static bool next_arguments_ok(ULONG count, const void *items,
                                const ULONG *fetched) noexcept {
    return items != nullptr && (fetched != nullptr || count == 1);
  }

  ModuleRef module_ref_;
  std::atomic<ULONG> refs_{1};
  ComPtr<IUnknown> owner_;
  ULONG position_;
};

class PinEnumerator final : public Enumerator<IEnumPins, 1> {
public:
  PinEnumerator(IUnknown *owner, IPin *pin, ULONG position) noexcept
      : Enumerator(owner, position), pin_(pin) {}

  STDMETHODIMP Next(ULONG count, IPin **pins,
                    ULONG *fetched) noexcept override {
    if (!next_arguments_ok(count, pins, fetched)) {
      return E_POINTER;
    }
    ULONG given = 0;
    while (given < count && position_ < 1) {
      pins[given] = pin_;
      pin_->AddRef();
      ++given;
      ++position_;
    }
    if (fetched != nullptr) {
      *fetched = given;
    }
    return given == count ? S_OK : S_FALSE;
  }
  STDMETHODIMP Clone(IEnumPins **out) noexcept override {
    return new_pin_enumerator(owner_.Get(), pin_, position_, out);
  }

private:
  IPin *pin_; // kept alive through owner_, which holds the pin's count
};

class MediaTypeEnumerator final
    : public Enumerator<IEnumMediaTypes, static_cast<ULONG>(kFormats.size())> {
public:
  using Enumerator::Enumerator;

  STDMETHODIMP Next(ULONG count, AM_MEDIA_TYPE **types,
                    ULONG *fetched) noexcept override {
    if (!next_arguments_ok(count, types, fetched)) {
      return E_POINTER;
    }
    ULONG given = 0;
    while (given < count && position_ < kFormats.size()) {
      AM_MEDIA_TYPE *type =
          new_media_type(kFormats[position_].format, kDefaultInterval);
      if (type == nullptr) {
        for (ULONG i = 0; i < given; ++i) {
          delete_media_type(types[i]);
          types[i] = nullptr;
        }
        if (fetched != nullptr) {
          *fetched = 0;
        }
        return E_OUTOFMEMORY;
      }
      types[given++] = type;
      ++position_;
    }
    if (fetched != nullptr) {
      *fetched = given;
    }
    return given == count ? S_OK : S_FALSE;
  }
  STDMETHODIMP Clone(IEnumMediaTypes **out) noexcept override {
    return new_media_type_enumerator(owner_.Get(), position_, out);
  }
};

} // namespace

HRESULT new_pin_enumerator(IUnknown *owner, IPin *pin, ULONG position,
                           IEnumPins **out) noexcept {
  if (out == nullptr) {
    return E_POINTER;
  }
  *out = new (std::nothrow) PinEnumerator(owner, pin, position);
  return *out == nullptr ? E_OUTOFMEMORY : S_OK;
}

HRESULT new_media_type_enumerator(IUnknown *owner, ULONG position,
                                  IEnumMediaTypes **out) noexcept {
  if (out == nullptr) {
    return E_POINTER;
  }
  *out = new (std::nothrow) MediaTypeEnumerator(owner, position);
  return *out == nullptr ? E_OUTOFMEMORY : S_OK;
}

} // namespace garim
