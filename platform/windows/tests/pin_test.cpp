// SPDX-License-Identifier: GPL-3.0-or-later
//
// COM identity, the pin category, the enumerators and the object count that
// DllCanUnloadNow answers from.

#include "check.h"
#include "com_util.h"
#include "identity.h"
#include "media_types.h"

#include <ks.h>
#include <ksmedia.h>

using namespace garim;

namespace {

ComPtr<IClassFactory> factory() {
  ComPtr<IClassFactory> f;
  CHECK(DllGetClassObject(kCameraClsid, IID_PPV_ARGS(&f)) == S_OK);
  return f;
}

ComPtr<IBaseFilter> new_filter() {
  ComPtr<IClassFactory> f = factory();
  ComPtr<IBaseFilter> filter;
  if (f) {
    CHECK(f->CreateInstance(nullptr, IID_PPV_ARGS(&filter)) == S_OK);
  }
  return filter;
}

ComPtr<IPin> pin_of(IBaseFilter *filter) {
  ComPtr<IPin> pin;
  CHECK(filter != nullptr && filter->FindPin(kPinName, &pin) == S_OK);
  return pin;
}

ComPtr<IUnknown> identity(IUnknown *object) {
  ComPtr<IUnknown> unknown;
  CHECK(object->QueryInterface(IID_PPV_ARGS(&unknown)) == S_OK);
  return unknown;
}

void object_count_drives_unload() {
  CHECK(DllCanUnloadNow() == S_OK);
  {
    ComPtr<IClassFactory> f = factory();
    CHECK(DllCanUnloadNow() == S_FALSE);
    CHECK(f->LockServer(TRUE) == S_OK);
    f.Reset();
    CHECK(DllCanUnloadNow() == S_FALSE);
    ComPtr<IClassFactory> again = factory();
    CHECK(again->LockServer(FALSE) == S_OK);
  }
  CHECK(DllCanUnloadNow() == S_OK);
  {
    ComPtr<IBaseFilter> filter = new_filter();
    CHECK(DllCanUnloadNow() == S_FALSE);
    ComPtr<IPin> pin = pin_of(filter.Get());
    filter.Reset();
    // The pin keeps the filter, and so the DLL, alive.
    CHECK(DllCanUnloadNow() == S_FALSE);
    PIN_INFO info{};
    CHECK(pin->QueryPinInfo(&info) == S_OK);
    CHECK(info.pFilter != nullptr);
    if (info.pFilter != nullptr) {
      info.pFilter->Release();
    }
    ComPtr<IEnumMediaTypes> types;
    CHECK(pin->EnumMediaTypes(&types) == S_OK);
    pin.Reset();
    // The enumerator alone keeps it alive too.
    CHECK(DllCanUnloadNow() == S_FALSE);
  }
  CHECK(DllCanUnloadNow() == S_OK);

  ComPtr<IClassFactory> f = factory();
  ComPtr<IUnknown> outer = f;
  ComPtr<IUnknown> inner;
  CHECK(f->CreateInstance(outer.Get(), IID_PPV_ARGS(&inner)) ==
        CLASS_E_NOAGGREGATION);
  CHECK(inner == nullptr);
  ComPtr<IClassFactory> other;
  CHECK(DllGetClassObject(CLSID_NULL, IID_PPV_ARGS(&other)) ==
        CLASS_E_CLASSNOTAVAILABLE);
  CHECK(other == nullptr);
  f.Reset();
  outer.Reset();
  CHECK(DllCanUnloadNow() == S_OK);
}

void interfaces_and_identity() {
  ComPtr<IBaseFilter> filter = new_filter();
  if (!filter) {
    return;
  }
  ComPtr<IUnknown> unknown = identity(filter.Get());
  ComPtr<IPersist> persist;
  ComPtr<IMediaFilter> media;
  ComPtr<IAMFilterMiscFlags> flags;
  CHECK(filter.As(&persist) == S_OK);
  CHECK(filter.As(&media) == S_OK);
  CHECK(filter.As(&flags) == S_OK);
  CHECK(identity(persist.Get()) == unknown);
  CHECK(identity(media.Get()) == unknown);
  CHECK(identity(flags.Get()) == unknown);
  CHECK(flags->GetMiscFlags() == AM_FILTER_MISC_FLAGS_IS_SOURCE);
  CLSID clsid{};
  CHECK(persist->GetClassID(&clsid) == S_OK && clsid == kCameraClsid);
  CHECK(persist->GetClassID(nullptr) == E_POINTER);

  // Optional interfaces consumers ask the filter for, which it lacks.
  ComPtr<IKsPropertySet> filter_props;
  CHECK(filter.As(&filter_props) == E_NOINTERFACE);
  CHECK(filter_props == nullptr);
  ComPtr<IAMVideoControl> video_control;
  CHECK(filter.As(&video_control) == E_NOINTERFACE);
  CHECK(video_control == nullptr);

  // The pin: its own identity, the same from each of its interfaces.
  ComPtr<IPin> pin = pin_of(filter.Get());
  ComPtr<IAMStreamConfig> config;
  ComPtr<IKsPropertySet> props;
  CHECK(pin.As(&config) == S_OK);
  CHECK(pin.As(&props) == S_OK);
  ComPtr<IUnknown> pin_unknown = identity(pin.Get());
  CHECK(pin_unknown != unknown);
  CHECK(identity(config.Get()) == pin_unknown);
  CHECK(identity(props.Get()) == pin_unknown);
  ComPtr<IMemInputPin> mem;
  CHECK(pin.As(&mem) == E_NOINTERFACE);
  CHECK(mem == nullptr);

  PIN_DIRECTION direction = PINDIR_INPUT;
  CHECK(pin->QueryDirection(&direction) == S_OK);
  CHECK(direction == PINDIR_OUTPUT);
  PIN_INFO info{};
  CHECK(pin->QueryPinInfo(&info) == S_OK);
  CHECK(info.dir == PINDIR_OUTPUT && wcscmp(info.achName, kPinName) == 0);
  CHECK(info.pFilter != nullptr && identity(info.pFilter) == unknown);
  if (info.pFilter != nullptr) {
    info.pFilter->Release();
  }
  LPWSTR id = nullptr;
  CHECK(pin->QueryId(&id) == S_OK && id != nullptr &&
        wcscmp(id, kPinName) == 0);
  CoTaskMemFree(id);
  ComPtr<IPin> missing;
  CHECK(filter->FindPin(L"Output", &missing) == VFW_E_NOT_FOUND);
  CHECK(missing == nullptr);
  ComPtr<IPin> peer;
  CHECK(pin->ConnectedTo(&peer) == VFW_E_NOT_CONNECTED && peer == nullptr);
  AM_MEDIA_TYPE type{};
  CHECK(pin->ConnectionMediaType(&type) == VFW_E_NOT_CONNECTED);
  CHECK(pin->Disconnect() == S_FALSE);

  FILTER_INFO filter_info{};
  CHECK(filter->JoinFilterGraph(nullptr, L"Camera") == S_OK);
  CHECK(filter->QueryFilterInfo(&filter_info) == S_OK);
  CHECK(wcscmp(filter_info.achName, L"Camera") == 0);
  CHECK(filter_info.pGraph == nullptr);
  FILTER_STATE state = State_Running;
  CHECK(filter->GetState(0, &state) == S_OK && state == State_Stopped);
  CHECK(filter->Pause() == S_OK);
  CHECK(filter->GetState(0, &state) == VFW_S_CANT_CUE && state == State_Paused);
  CHECK(filter->Stop() == S_OK);
}

void pin_category() {
  ComPtr<IBaseFilter> filter = new_filter();
  if (!filter) {
    return;
  }
  ComPtr<IKsPropertySet> props;
  CHECK(pin_of(filter.Get()).As(&props) == S_OK);
  GUID category = GUID_NULL;
  DWORD returned = 0;
  CHECK(props->Get(AMPROPSETID_Pin, AMPROPERTY_PIN_CATEGORY, nullptr, 0,
                   &category, sizeof(category), &returned) == S_OK);
  CHECK(category == PIN_CATEGORY_CAPTURE);
  CHECK(returned == 16);
  returned = 0;
  CHECK(props->Get(AMPROPSETID_Pin, AMPROPERTY_PIN_CATEGORY, nullptr, 0,
                   nullptr, 0, &returned) == S_OK);
  CHECK(returned == 16);
  CHECK(props->Get(AMPROPSETID_Pin, AMPROPERTY_PIN_CATEGORY, nullptr, 0,
                   nullptr, 0, nullptr) == E_POINTER);
  CHECK(props->Get(AMPROPSETID_Pin, AMPROPERTY_PIN_CATEGORY, nullptr, 0,
                   &category, 15, &returned) == E_UNEXPECTED);
  CHECK(props->Get(PROPSETID_VIDCAP_VIDEOPROCAMP, AMPROPERTY_PIN_CATEGORY,
                   nullptr, 0, &category, sizeof(category),
                   &returned) == E_PROP_SET_UNSUPPORTED);
  CHECK(props->Get(AMPROPSETID_Pin, AMPROPERTY_PIN_MEDIUM, nullptr, 0,
                   &category, sizeof(category),
                   &returned) == E_PROP_ID_UNSUPPORTED);
  DWORD support = 0;
  CHECK(props->QuerySupported(AMPROPSETID_Pin, AMPROPERTY_PIN_CATEGORY,
                              &support) == S_OK);
  CHECK(support == KSPROPERTY_SUPPORT_GET);
  CHECK(props->QuerySupported(PROPSETID_VIDCAP_VIDEOPROCAMP,
                              AMPROPERTY_PIN_CATEGORY,
                              &support) == E_PROP_SET_UNSUPPORTED);
  CHECK(props->QuerySupported(AMPROPSETID_Pin, AMPROPERTY_PIN_MEDIUM,
                              &support) == E_PROP_ID_UNSUPPORTED);
  CHECK(props->Set(AMPROPSETID_Pin, AMPROPERTY_PIN_CATEGORY, nullptr, 0,
                   &category, sizeof(category)) == E_PROP_SET_UNSUPPORTED);
}

void enumerators() {
  ComPtr<IBaseFilter> filter = new_filter();
  if (!filter) {
    return;
  }
  ComPtr<IEnumPins> pins;
  CHECK(filter->EnumPins(&pins) == S_OK);
  IPin *got[2] = {};
  ULONG fetched = 9;
  CHECK(pins->Next(2, got, &fetched) == S_FALSE && fetched == 1);
  CHECK(got[0] != nullptr &&
        identity(got[0]) == identity(pin_of(filter.Get()).Get()));
  CHECK(got[1] == nullptr);
  if (got[0] != nullptr) {
    got[0]->Release();
  }
  CHECK(pins->Next(1, got, &fetched) == S_FALSE && fetched == 0);
  CHECK(pins->Next(2, got, nullptr) == E_POINTER);
  CHECK(pins->Reset() == S_OK);
  CHECK(pins->Skip(1) == S_OK);
  CHECK(pins->Skip(1) == S_FALSE);
  CHECK(pins->Reset() == S_OK);
  ComPtr<IEnumPins> pins_clone;
  CHECK(pins->Clone(&pins_clone) == S_OK);
  CHECK(pins_clone->Next(1, got, nullptr) == S_OK);
  if (got[0] != nullptr) {
    got[0]->Release();
  }

  ComPtr<IEnumMediaTypes> types;
  CHECK(pin_of(filter.Get())->EnumMediaTypes(&types) == S_OK);
  AM_MEDIA_TYPE *some[4] = {};
  fetched = 0;
  CHECK(types->Next(4, some, &fetched) == S_FALSE && fetched == 3);
  for (ULONG i = 0; i < fetched; ++i) {
    CHECK(some[i] != nullptr && some[i]->subtype == kFormats[i].subtype);
    CHECK(some[i] != nullptr && some[i]->pbFormat != nullptr);
    delete_media_type(some[i]); // CoTaskMemFree of both parts
  }
  CHECK(types->Reset() == S_OK);
  CHECK(types->Skip(2) == S_OK);
  ComPtr<IEnumMediaTypes> types_clone;
  CHECK(types->Clone(&types_clone) == S_OK);
  CHECK(types_clone->Next(1, some, nullptr) == S_OK);
  CHECK(some[0] != nullptr && some[0]->subtype == kFormats[2].subtype);
  delete_media_type(some[0]);
  CHECK(types->Skip(2) == S_FALSE);
  CHECK(types->Next(1, some, nullptr) == S_FALSE);
}

// An unlock without a lock must not cancel a later lock or a live object.
void unbalanced_unlock_is_ignored() {
  CHECK(DllCanUnloadNow() == S_OK);
  ComPtr<IClassFactory> f = factory();
  CHECK(f->LockServer(FALSE) == S_OK);
  CHECK(DllCanUnloadNow() == S_FALSE); // the factory is still alive
  CHECK(f->LockServer(TRUE) == S_OK);
  f.Reset();
  CHECK(DllCanUnloadNow() == S_FALSE); // the lock still holds
  ComPtr<IClassFactory> again = factory();
  CHECK(again->LockServer(FALSE) == S_OK);
  again.Reset();
  CHECK(DllCanUnloadNow() == S_OK);
}

} // namespace

int main() {
  CoInit com(COINIT_MULTITHREADED);
  RUN(object_count_drives_unload);
  RUN(unbalanced_unlock_is_ignored);
  RUN(interfaces_and_identity);
  RUN(pin_category);
  RUN(enumerators);
  CHECK(DllCanUnloadNow() == S_OK);
  return TEST_EXIT_CODE();
}
