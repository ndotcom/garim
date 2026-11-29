---
paths:
  - "platform/linux/**"
---

# Linux: v4l2loopback + PipeWire

- v4l2loopback (GPL-2.0 kernel module) is an **external dependency**, never
  bundled; instruct users to load it with `exclusive_caps=1`. Use
  `V4L2_EVENT_PRI_CLIENT_USAGE` for wake/sleep when available, with an
  inotify/`/proc/*/fd` fallback.
- Provide a PipeWire `Video/Source` node in parallel for Flatpak/Firefox.
- No `sudo`/`modprobe` from the agent; print the command for the user.
