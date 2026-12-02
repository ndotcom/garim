---
paths:
  - "platform/linux/**"
---

# Linux: v4l2loopback + PipeWire

- v4l2loopback (a GPL-2.0-or-later kernel module: its source header says "either version 2 of the License, or (at your option) any later version") is an **external dependency**, never
  bundled, version 0.15.0 or later; Garim creates its own device with
  `exclusive_caps=1` through the module's control device, and the module
  itself is loaded only by the user's action. Wake and sleep use the
  module's client-usage event (`V4L2_EVENT_PRI_CLIENT_USAGE`, and the
  second id Ubuntu's package sends); readers are never counted or
  detected by inotify or `/proc/*/fd` instead (ADR-0022, item 4: "for
  wake-up"). The helper's inotify watches are for other things and are
  allowed: a device node appearing or getting its group, the device's
  node being closed, and the host's lock file being closed (ADR-0022,
  "The helper").
- A PipeWire `Video/Source` node for Flatpak/Firefox comes later, as a
  separate transport (ADR-0022).
- During development the agent may load and unload the module (`sudo
  modprobe`, `rmmod`) on the development machine or guest to test, and
  unloads what it loaded when the test ends. The product itself never loads
  a kernel module without the user's action (`docs/ui-spec.md` section 10).
