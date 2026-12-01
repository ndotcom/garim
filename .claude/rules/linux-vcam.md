---
paths:
  - "platform/linux/**"
---

# Linux: v4l2loopback + PipeWire

- v4l2loopback (a GPL-2.0-or-later kernel module: its source header says "either version 2 of the License, or (at your option) any later version") is an **external dependency**, never
  bundled; instruct users to load it with `exclusive_caps=1`. Use
  `V4L2_EVENT_PRI_CLIENT_USAGE` for wake/sleep when available, with an
  inotify/`/proc/*/fd` fallback.
- Provide a PipeWire `Video/Source` node in parallel for Flatpak/Firefox.
- During development the agent may load and unload the module (`sudo
  modprobe`, `rmmod`) on the development machine or guest to test, and
  unloads what it loaded when the test ends. The product itself never loads
  a kernel module without the user's action (`docs/ui-spec.md` section 10).
