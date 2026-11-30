// SPDX-License-Identifier: GPL-3.0-or-later
//
// IEnumPins over one pin and IEnumMediaTypes over the format table. Each
// enumerator holds a reference to the object it enumerates for, and counts
// toward the module's object count. Media types are handed out in task
// memory (the structure and its pbFormat), as callers free them.
#pragma once

#include <windows.h>

#include <dshow.h>

namespace garim {

// An enumerator of the single pin `pin`, keeping `owner` (the pin's filter)
// alive. The probe's sink uses it for its input pin too.
HRESULT new_pin_enumerator(IUnknown *owner, IPin *pin, ULONG position,
                           IEnumPins **out) noexcept;

// An enumerator of the format table at 30 fps, keeping `owner` alive.
HRESULT new_media_type_enumerator(IUnknown *owner, ULONG position,
                                  IEnumMediaTypes **out) noexcept;

} // namespace garim
