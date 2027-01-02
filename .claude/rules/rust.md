---
paths:
  - "**/*.rs"
  - "**/Cargo.toml"
---

# Rust conventions

- Edition 2024, stable toolchain, no nightly features, no `build.rs` network.
- Every `.rs` file begins with `// SPDX-License-Identifier: GPL-3.0-or-later`.
- Errors: `thiserror` enums in library crates; `anyhow::Result` with
  `.context()` only in binaries. `unwrap()`/`expect()` are for tests. Use
  `#[expect(clippy::..., reason = "...")]` instead of `#[allow]`.
- Hot path (`garim-core`, `garim-vision`, `garim-render`, and
  `garim-capture` from its trait onward): no per-frame allocation, no `clone()` of frame buffers, no locks held across inference.
  Two exceptions: the Motion-JPEG decoder's own allocation inside the
  Linux backend (ADR-0016), and the allocations `ort` and ONNX Runtime
  make inside a run (ADR-0007), an execution provider's own threads and
  buffers included; Garim's own code around the run stays
  allocation-free.
  Pass `&mut` scratch buffers; add a criterion benchmark when you change it.
- Concurrency: one capture thread, one inference thread, one output thread,
  and one matte thread, started with the loop and fed by the inference
  thread through such a mailbox only while 배경 is not 그대로 (ADR-0028),
  and one thread that prepares the background effect's second model,
  started with the loop, waiting until the effect is wanted and
  preparing one session at a time (ADR-0028's amendment of 2026-12-15;
  maintainer, 2026-12-15: "승인"),
  connected by bounded channels; drop frames rather than queue them. A
  one-slot mailbox in which the newest frame replaces a waiting one is
  such a bounded hand-off.
- `unsafe` only in FFI/driver glue (`garim-vcam`, `garim-capture`'s
  backends per ADR-0013, platform crates) with a
  `// SAFETY:` comment naming the invariant. Fifteen exceptions, approved by
  the maintainer (the first two on 2026-11-30, the third on 2026-12-01,
  the fourth on 2026-12-02; the fifth and the sixth entered on
  2026-12-02 on their word to proceed; the seventh approved on
  2026-12-03; the eighth on 2026-12-04, in a smaller form than the one
  they were asked about; the ninth on 2026-12-04, with the second start
  that asks the first instance to show its window; the tenth on
  2026-12-04, with the log's destination on Windows; the eleventh on
  2026-12-04, the Windows half of that second start; the twelfth and
  the thirteenth on 2026-12-08 ("응"); the fourteenth and the fifteenth
  on 2026-12-21 ("응"), with the update inside the application on Windows
  (ADR-0029's amendment of 2026-12-21); the wording of the last eleven
  to be reviewed by them):
  `garim-app`'s `main` may call
  `std::env::set_var` for `ORT_DISABLE_TELEMETRY` and
  `ORT_RUNNING_UNIT_TESTS` as its first action, before any thread exists
  (ADR-0007); and test code, and only test code, may define a global
  allocator that counts allocations (`unsafe impl GlobalAlloc`), with its
  `// SAFETY:` comment, for the allocation-counting harness
  `engineering.md` names; and `garim-app`'s module `harden` may make the
  system calls that switch off core dumps and error-report memory at
  start-up (ADR-0018), and on macOS the handler it installs for the
  signals that would make a crash report, whose whole body is a fixed
  line written to standard error and `_exit`; macOS-only tests read the
  installed actions back and raise those signals in a child of the test
  binary (ADR-0018's amendment of 2026-12-29; the maintainer's word of
  that day, "셋다 권장으로", to this clause as it was shown to them);
  and `garim-app`'s module `platform` may read the
  one registry value that says whether the Windows taskbar is light or
  dark (`SystemUsesLightTheme`, one `RegGetValueW` call through
  `windows-sys`), for the tray glyph's colour; and the same module may
  hand an address to Windows' own handler for it: one `ShellExecuteW`
  call with the "open" verb through `windows-sys`, with the COM
  initialise and uninitialise calls around it, on a short-lived thread
  of its own, for an address from a closed list of constants in the
  binary (the camera-privacy settings page, the System Settings pane of
  the camera extension's switch, the homepage, `mailto:` the e-mail
  address, the GitHub releases page
  `https://github.com/ndotcom/garim/releases/latest`, the maker's GitHub
  address `https://github.com/ndotcom`; the second and the releases page
  added on the maintainer's word of 2026-12-08, "응", the maker's GitHub
  address on their word of 2026-12-14, "열리게"; ADR-0007) and
  never one built from input or read from a file (issue #220), and the
  folder of Garim's own log file, whose path Garim computes from the
  system's known folder and the fixed names `garim` and `logs`, never
  from input, a setting or a file (ADR-0032; the maintainer's word of
  2026-12-29, "승인", to this clause as it was shown to them); and the
  same module may tell the user that the window cannot be opened: one
  `MessageBoxW` call through `windows-sys`, on the main thread, once,
  when the drawing surface cannot be made, with a title and a text that
  are fixed strings from the translations (nothing is formatted into
  them), after which the process exits as it did (issue #262); and only
  after two read-only calls have said that the process's window station
  is visible (`GetProcessWindowStation`, then
  `GetUserObjectInformationW` with `UOI_FLAGS`, the bit `WSF_VISIBLE`):
  when the query fails or the bit is clear no box is shown, so a process
  with no desktop anyone sees (a service session, an SSH log-in) never
  waits for a click. macOS needs no `unsafe` for opening an address
  (ADR-0007). And the same module may, on macOS, raise the scheduling
  class of the loop's own threads: one `pthread_set_qos_class_self_np`
  call through `libc`, made by a thread on itself as it starts, with a
  class from a closed list in the binary (macOS has no safe way to
  raise a thread that is already running). And the same module may,
  on Windows, ask whether the user's session is locked: one
  `WTSQuerySessionInformationW` call through `windows-sys` for the
  current session with the class `WTSSessionInfoEx`, about once a
  second on a thread of its own; from the returned buffer it reads two
  fields, the level and the session's flags, each by an unaligned read
  and only after checking the buffer's length, and nothing else; and
  one `WTSFreeMemory` call frees that buffer; and a Windows-only test
  makes the same call twice to check the buffer's level and length.
  Nothing is written (ADR-0012's lock rule). And the same module may, on
  macOS, receive the system's notice that the user opened Garim again
  while it runs (the 'reopen application' Apple event): through
  `objc2`'s `define_class!` and `msg_send!` it defines one Objective-C
  class with one method, fetches the shared `NSAppleEventManager`
  (`sharedAppleEventManager`), registers one instance of the class with
  it for the event class 'aevt' and the event id 'rapp'
  (`setEventHandler:andSelector:forEventClass:andEventID:`) on the main
  thread once launching has finished, and removes that registration
  again (`removeEventHandlerForEventClass:andEventID:`) before the
  instance is released; the method reads nothing from the event or its
  reply and only calls a closure fixed at registration, catching a panic
  of it; a macOS-only test sends that method to an instance directly,
  and another, off the main thread, registers an instance and
  dispatches one built 'aevt'/'rapp' event through the manager before
  and after the removal, to prove that the removal took
  the handler out (for which it declares the encoding of the event
  descriptor's C structure) (ADR-0010). And the same module may, on Windows, join the console of
  the process that started Garim: it reads the process's standard error
  handle (`GetStdHandle`) and, when that value is neither null nor
  `INVALID_HANDLE_VALUE`, asks what kind of object it names
  (`GetFileType`), and makes one `AttachConsole` call with
  `ATTACH_PARENT_PROCESS` unless that is a disk file or a pipe, all
  through `windows-sys`, once, by `main` after the start-up protection
  and before anything is written, and not when Garim was started by the
  camera filter; the results are used for nothing else; the attach
  writes nothing and reads nothing back; it replaces the process's
  standard handles with the console's (Microsoft: always, unless the
  parent passed handles with `STARTF_USESTDHANDLES`, and then only null
  ones and console pseudo-handles), which is why it is not made when
  standard error is a file or a pipe (approved by the maintainer on
  2026-12-04: "승인"; the earlier clause, that the attach only gives
  handles a console program would have had, was false) (so that a start from a terminal shows the log
  there while the program has no console window of its own). And the
  same module may, on Windows, let a second start ask the running Garim
  to show its window through one named event: in the running Garim,
  `SetLastError` then `CreateEventW` with a fixed name of Garim's in the
  session's namespace and null security attributes, and `GetLastError`
  right after it, to tell an event Garim made from one that already
  existed; one more unnamed event that stops the wait; on a thread of
  its own `WaitForSingleObject` on that stop event before each try to
  make the named event and, while the name is taken, between tries, then
  `WaitForMultipleObjects` on the two; `SetEvent` on the stop event when
  the app lets go; and, in the second start, `OpenEventW` asking only
  `EVENT_MODIFY_STATE` and `SetEvent`. Each handle is taken into the
  standard library's owned handle once (`from_raw_handle`), which closes
  it. Nothing is read from the event and nothing but the signal passes
  through it. Windows-only tests make, set and wait on events, and make
  one mutex, under names of their own (ADR-0010). And `garim-app`'s
  module `harden` may, on Windows, load the ONNX Runtime library once
  per process so that its own imports are looked for only beside it and
  in the system directory: one `LoadLibraryExW` call through
  `windows-sys` with the flags
  `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32`, for
  the path `garim-vision`'s initialising function hands it after that
  function's own checks (ADR-0007) and from nowhere else; the handle is
  kept and never freed. And the same module may, on Windows, remove the
  current directory from the process's library search at start-up: one
  `SetDllDirectoryW` call with an empty string. And `garim-app`'s
  module `platform` may, on Windows, read where Windows keeps its Program
  Files directory: one `RegGetValueW` call through `windows-sys` for
  `HKEY_LOCAL_MACHINE`, the sub-key
  `SOFTWARE\Microsoft\Windows\CurrentVersion`, the value
  `ProgramFilesDir`, as a string in the 64-bit view (`RRF_RT_REG_SZ |
  RRF_SUBKEY_WOW6464KEY`; the value the camera filter reads, ADR-0021),
  into a buffer of 1024 UTF-16 units; a longer value, another type or a
  failed read is "not known"; nothing is written; the result is used
  only to tell whether Garim runs from its installed place. And the same
  module may, on Windows, let the installer that Garim started tell it
  to close, through one named event: in the running Garim,
  `CreateEventW` (through the same private maker as the show-window
  event's, with null security attributes) under the name
  `Local\me.netwalk.garim.update-` followed by 32 random hexadecimal
  digits, refused when the name already exists; one unnamed event that
  stops the wait; on a thread of its own `WaitForMultipleObjects` on the
  two, calling a closure fixed at creation at most once; when it is
  dropped, `SetEvent` on the stop event and a join of the thread. Each
  handle is taken into the standard library's owned handle once, which
  closes it. Nothing is read from the event and nothing but the signal
  passes through it; the installer sets it (ADR-0010, ADR-0027).
  Windows-only tests make, set and wait on such events under names of
  their own.
- Dependencies: workspace-level `[workspace.dependencies]`, exact-enough
  semver, no git dependencies. Check the license with `cargo deny check
  licenses` before adding; prefer rustls over openssl.
- Platform gating with `#[cfg(target_os = "...")]` modules, never runtime
  string checks. Keep platform code behind a trait in `garim-vcam`, or
  behind the capture trait in `garim-capture`'s backends (ADR-0013); the
  exceptions are `garim-app`'s modules `harden`, `install` and
  `platform`, as `engineering.md` names them (maintainer, 2026-12-01).
- Tests: unit tests in the module; integration tests in `tests/`; use
  `insta` for structured snapshots and image-diff tests with a tolerance.
  Run the narrowest test first (`cargo nextest run -p <crate> -E 'test(x)'`).
- Doc comments on every `pub` item state the contract and failure modes;
  comments explain *why*, not *what*, and never narrate change history.
- Validate with `cargo lint` (clippy -D warnings, all targets) and
  `cargo fmt --all` before handing off.
