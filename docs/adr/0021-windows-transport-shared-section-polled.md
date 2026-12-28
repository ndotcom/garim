---
status: "accepted"
date: 2026-12-02
decision-makers: [project owner]
consulted: [lane B2's spike parts 1 and 2 (roadmap section 9), windows-dshow.md, ADR-0002, ADR-0009, ADR-0010, ADR-0011, ADR-0012, ADR-0017]
informed: [contributors]
---

# Windows transport: a read-only shared section of three frame slots that the filter polls, and a table of readers

## Context and Problem Statement

On Windows the virtual camera is a DirectShow filter loaded inside every
application that reads it (ADR-0002, ADR-0009): x86, x64 and ARM64
processes, some elevated, some at low integrity. The host, one per user,
must hand them covered frames, learn when someone reads, and never leave
a reader on a stale picture (a host that is alive and late may send a
frame it already sent again, with a new stamp, within the bound of
ADR-0004's amendment of 2026-12-03). `windows-dshow.md` sketches "a shared-memory
ring with a header plus a named event"; this ADR fixes the transport and
amends that sketch. "(provisional)" marks what rests on rows measured
without a logged-on desktop (spike B2 part 2) and is confirmed or changed
after the hands-on session.

## Decision Drivers

- Invariant 1 and ADR-0012: host absence shows a placeholder, never a
  frame older than a timeout; nothing torn or half-written is shown.
- ADR-0010: the transport carries the `OutputFrame` and control signals;
  no socket. Garim's filter never writes the picture, and a process
  below the user's normal level cannot write anything of the transport.
- Several readers at once, of three architectures, one of them emulated;
  a reader or the host can be killed at any instruction.
- `garim-vcam` composes in a private staging buffer that no driver reads
  and makes a frame visible only when written in full (`VirtualCamera`);
  BGRA is the one working format (ADR-0017).

## Considered Options

1. A section the **host creates** and readers map read-only, holding three
   slots; readers poll a counter; a second small section where readers
   report themselves.
2. One buffer guarded by a **named mutex**, readers writing a heartbeat
   into it (softcam).
3. Objects the **filter creates** and the host opens, with request and
   reply events (Unity Capture).
4. A named pipe or a socket to the host.

## Decision Outcome

Chosen option: 1. It is the only shape in which a reader holds no lock
and needs no write access to the picture, and every part but two (named
below as Garim's own) has a precedent.

- **Objects.** Per logon session, in the session namespace:
  `Local\GarimCamera.2.Frames` and `Local\GarimCamera.2.Readers`
  (pagefile-backed sections) and `Local\GarimCamera.2.Wake` (an auto-reset
  event). The host creates all three; the filter only opens them by name
  and creates none. The digit is the layout version: a new layout takes
  new names.
- **Access.** The host creates each object with an explicit security
  descriptor, so that access does not depend on the level the host runs
  at (a host started by an elevated reader is elevated, since a started
  process has the reader's token): the owner is the user and every object
  carries a medium label with no-write-up. `Frames` grants the user,
  SYSTEM and the owner (an owner-rights entry, so that owning it gives no
  right to change the descriptor) read access only; the host writes
  through the handle it created. `Readers` and `Wake` grant the user
  read and write, and SYSTEM, and carry the same owner-rights entry:
  without it any process of the user could rewrite their access lists
  and let another principal write the table or set the event (pixels
  were never reachable that way; added 2026-12-02). So a low-integrity process can read the picture, as
  it can open the camera, and can write nothing; a low-integrity reader
  is not counted, and is not supported until one has been measured. The
  user's SID
  is used, not the logon SID that Looking Glass grants: the filter's
  check below is by user, and readers of one user may come from several
  logons. Measured with default descriptors (provisional): what a medium
  process creates is readable at low integrity but neither writable nor,
  for an event, openable there; what a high process creates is not
  writable from medium.
- **Who may feed.** A host whose own level is below medium, or whose
  level cannot be read (judged on
  the effective token: the thread's while it impersonates, else the
  process's, since that is the token a create is checked against;
  added 2026-12-02) leaves at
  once, before anything that takes a shared resource (the one-instance
  lock, these objects, the window, the reader watch; made exact on
  2026-12-02: the process's own first actions, the ONNX Runtime
  switches, hardening, logging, settling the environment and reading
  the arguments, come first as ADR-0007 and ADR-0018 require; built in
  the app with `garim_vcam::may_feed`: the tests
  `a_host_started_below_medium_exits_before_the_instance_check` and
  `the_lock_is_not_tried_below_medium`), as Looking Glass's
  helper refuses such
  tokens (for this early exit the host judges its PROCESS's token, from
  a thread that does not impersonate, and refuses if the thread
  impersonates or anything cannot be read, the rule the reader watch
  uses: a thread's token could read higher than the process's, so the
  effective token is the wrong question for "may this process be a
  host"; the transport's own check when it is built stays on the
  effective token): it could not create these objects and would only stand in a
  proper host's way; the transport itself refuses to be made in such a
  process, since there an access-denied answer from the session's own
  namespace would read as another program holding Garim Camera. The
  one-instance-per-user check of ADR-0012 is the lock file of ADR-0010,
  taken at `garim-app`'s start; no named object serves it (amended
  2026-12-02). The host then creates the
  objects and writes into none it did not create. When a name exists it
  tries again for two seconds (readers of a dead host let go within the
  freshness limit, below) and only then tells the user that another
  program, or a stuck earlier copy of Garim, or an application that was
  using Garim Camera and has stopped responding, holds Garim Camera (the
  host cannot tell the three apart: a create on a held name answers only
  that it exists or is denied; what the user can do is the same in all
  three; the third case added 2026-12-02). The
  filter reads `Frames` only when its owner is the user it runs as
  (compared by value) and it carries an explicit, non-inherit-only label
  of medium or higher (an unlabelled object is refused, so nothing rests
  on the system's default for unlabelled objects; added 2026-12-02), and
  its label is medium or higher. A program already running as the user
  at medium level is not kept out: creating the names first it can show
  any picture as Garim Camera's, and through `Readers` it can keep the
  camera on or off. The first is the residual ADR-0011 accepts on macOS;
  such a program could as well write into the host's memory. The notice
  is the only mitigation. After the notice the host goes on trying once
  a second while it runs.
- **Layout.** A header of fixed-width little-endian fields with explicit
  padding, the same bytes for x86, x64 and ARM64, beginning with magic,
  layout version and sizes; values shared while they change are 32 bits
  wide. The fields are B2's design. The layout is defined once in Rust
  (`garim-vcam`, `#[repr(C)]`, plain integers, size and offset
  assertions); the C header the filter includes is generated with
  `cbindgen`, checked in, and compared in CI; the filter repeats the
  assertions with `static_assert` and refuses a section whose magic,
  version, sizes or dimensions differ from what it was built for.
- **Frames.** One format in phases 1 to 3: 1280x720 BGRA, 30 per second
  (ADR-0017, as ADR-0011). The host composes in its private staging
  buffer and copies the finished frame into the slot after the newest.
  The filter converts to what its consumer negotiated (I420, YUY2 or
  NV12) while copying out of the slot.
- **Consistency.** The published value *p* is an even 32-bit number that
  grows by two per frame; both sides take the slot from it, (*p*/2) mod
  3. For the next frame the host sets that slot's sequence number to
  *p*+1, writes the stamp and the pixels, sets it to *p*+2, then
  publishes *p*+2; each store is an interlocked operation. The filter
  reads *p* with an acquiring load, requires the slot's sequence number
  to equal *p*, reads the stamp and copies the pixels, and requires the
  same again; a full memory barrier (`MemoryBarrier`) stands after the
  first check and after the copy, because an emulated x64 reader has no
  ordering it can rely on otherwise. It never uses an interlocked
  operation on `Frames`, which is mapped read-only. If either check
  fails it tries the newest slot once more and then delivers nothing for
  this tick, as long as the last frame this reader delivered is younger
  than the limit by its stamp (a run the host has not served yet may
  also deliver nothing for one stretch, bounded by the same limit, while it waits for a resting host's proof:
  the amendment "a resting host's beat is proof of a start"); after that it delivers the neutral frame
  while the published value still moves, so a reader lapped by a live
  host is never told that Garim is not running (added 2026-12-02). Numbers are compared for equality only. Three slots are
  enough (measured 2026-12-02 in the guest, 300 ticks at 33 ms, the view
  kept mapped: reading and converting took at most 3.8 ms as ARM64, 15
  ms as emulated x64 and 11.5 ms as emulated x86, against the 66 ms after
  which a reader is lapped; mapping the section on every tick cost about
  3 ms a frame more and reached 66 ms at worst in the emulated x86
  reader, so the filter keeps its view).
- **No new-frame event.** The filter's thread ticks at the negotiated
  rate on its own clock and takes the newest published frame, as the
  macOS extension's timer does. This removes the frame event
  `windows-dshow.md` names.
- **Freshness.** Each slot carries the `QueryPerformanceCounter` value of
  its publication. The filter shows a frame only while it is younger than
  333 ms on that counter (ADR-0011's limit; OBS's ten equal reads at 30
  per second are the same time), which is common to all processes and
  counts sleep; a stamp more than one tick in the future discards it.
  Otherwise the placeholder (ADR-0012): the neutral frame while a start
  is under way, judged on the filter's own clock from its own start of
  the host, or from first seeing the header say "starting", until the
  allowance ends; the "Garim is not running" picture otherwise. So the
  host can shorten a frame's life and never extend the neutral time. [2026-12-28: replaced by the amendment of that day, "the placeholder is chosen from the latest sign": each new sign gives one more allowance of the neutral frame.] The
  filter holds `Frames` only while it streams: it opens the name when its
  thread starts, closes view and handle when the thread ends (pause,
  stop) and whenever it sees no fresh frame, and opens again on later
  ticks. Whenever it closes `Frames` it closes `Readers` and `Wake` too:
  a reader that kept them would keep a restarted host out for ever
  (added 2026-12-02). So no reader keeps a dead host's section alive past the limit,
  and a restarted host is picked up without the consumer doing anything,
  with one exception (maintainer, 2026-12-02): a reader whose running
  graph is stuck downstream (blocked in its renderer or its allocator)
  holds the view until it moves, pauses, stops or exits; pause and stop
  close the view from the control thread whatever the streaming thread is
  blocked in. In the same way (maintainer, 2026-12-02), a stream that the
  consumer's own failure ended (its `Receive` failed) can deliver nothing
  more: the filter lets go of the section, and that consumer may show the
  last frame until it pauses, stops or runs the graph again. OBS's filter
  and softcam hold their mapping in every state
  (`virtualcam-filter.cpp` L216-218, L310-317 at 6b65810;
  `DShowSoftcam.cpp` L338-348 at fa38d89); a watchdog in the filter that
  closes a view no tick has used within the limit is the remedy if a
  common consumer is found to sit in a running graph without pulling. A host
  that exits in order says "stopping" first; a killed one is caught by
  age.
- **Readers.** `Readers` is a table of 32 records (a browser alone opens
  the camera twice per page; LGMP's eight is for one client program). A
  streaming filter claims a free record with a compare-and-swap of a
  random nonzero 32-bit token, then counts a 32-bit heartbeat up on every
  tick, and clears the record, again by compare-and-swap, when its
  thread ends; it counts only while the record still holds its token and
  claims again when it lost it. The host counts the records whose
  heartbeat changed within the last second on the host's own clock
  (LGMP's client timeout) and frees the others by compare-and-swap on
  the token it saw; that is ADR-0012's reader count.
  A record is counted from the scan that first sees its token. A scan that
  comes more than two seconds after the one before it (the host slept or
  stood still, and the readers very likely with it) frees nothing and
  gives every record a further second. It applies to one scan: the scan
  after it frees again, whatever its lateness, so, while the host scans
  about once a second, a dead reader cannot
  stay counted.

  Two projects read time out a peer, and neither has a rule for an
  observer that itself stood still. LGMP marks a subscriber that missed
  the queue's message timeout and collects it only after a further period
  (`lgmp/src/host.c` L355-405 at e38c140c), judged on the host's clock;
  that further period is the nearest in spirit. softcam's monitor declares
  the peer dead on its first read after its own stall
  (`src/softcamcore/Watchdog.cpp` L46-83 at fa38d892), and heals because
  its "alive" is a flag, where Garim's free is not. The other projects
  read for this ADR keep no record of readers (OBS's queue, Unity Capture,
  obs-virtual-cam, Spout), or know them by a connection (akvirtualcamera)
  or an abandoned mutex (Looking Glass's IDD helper), with no timing. The
  two-second threshold is therefore Garim's own, from the arithmetic: the
  host scans when its one-second wait ends, so scans are 1000 ms apart
  plus lateness; a threshold at 1000 ms would call every scan late and
  free nobody; 2000 ms allows a full second of lateness on a loaded
  machine. A suspend shorter than two seconds is not treated as one: the
  readers are then freed once and claim again within a tick, as without
  the rule.
  (This rule added 2026-12-02, approved by the maintainer.)
  The filter sets `Wake` after claiming;
  the host waits on `Wake` with a one-second timeout. A filter that finds
  no `Readers` starts the host and opens it on a later tick. With all 32
  records alive a further reader is not counted and still reads frames.
  A process of the user can claim a record, and the camera then runs
  while it keeps counting: accepted, since any local process can also
  open Garim Camera as a reader, with the same effect, and nothing is
  shown to anyone.
- **Starting the host** (provisional). When the filter starts streaming
  and finds no fresh frame and no host starting, it starts the host as
  ADR-0012 says, unless its own level is below medium, and not on the
  streaming thread before the first tick's sample is due: no
  handles inherited, the host's directory as the working directory, a
  breakaway from the reader's job always asked for, and, when that start
  is refused (error 5 from a job that forbids breakaway), once more
  without the request. The request carries nothing (ADR-0012).
- **Host.** A `windows` module of `garim-vcam` behind `VirtualCamera` and
  `CameraUsageMonitor`; how each outcome of those traits arises is B2's
  design. The module uses the `windows` crate (0.62, already in the
  workspace for `garim-capture`) with the features `Win32_Security`,
  `Win32_Security_Authorization`, `Win32_System_Memory` and
  `Win32_System_Threading` besides those already on; no new crate
  enters the lock file. cpal and ipc-channel use `windows` for such
  glue, Firefox's Rust helper, tokio, mio and interprocess `windows-sys`;
  `windows` keeps the host on the binding `garim-capture` already has
  (added 2026-12-02). `cbindgen` (MPL-2.0) is a build tool that developers and CI
  run at a pinned version (`cargo install --locked`); no crate depends on
  it, so `cargo deny` does not see it. Accepting this ADR is the
  approval of that tool.
- **Not supported.** Readers at low integrity (they read frames but are
  not counted and start no host), in another logon session, in session 0
  (services), in an AppContainer, running as another user, or with a
  restricted token that lacks the user's SID: unmeasured, or refused by
  the descriptors. A Media Foundation virtual camera will need its own
  ADR for who creates the objects and where.

### Consequences

- Good, because Garim's filter cannot stall the host or change the
  picture, a low-integrity process cannot write it, and no reader waits
  on a lock.
- Bad, because the picture is converted inside every reader's process on
  each tick, polling adds up to one frame interval of delay, a reader
  slower than about two intervals delivers nothing for that tick, and
  the section holds about 11 MB per session.
- Bad, because a program running as the user that takes a name first is
  not prevented, only reported, and a reader at low integrity gets the
  placeholder unless another reader keeps the host feeding.
- License consequence: none for the product; `cbindgen`'s output, a
  header of Garim's own declarations, is checked in. Nothing is copied
  from the projects read.

### Confirmation

`garim-vcam`: unit tests of the layout's sizes and offsets and of the
writer's order; a fuzz target for the host's reading of `Readers`, and
one for the header check whose corpus the filter's unit tests replay
against the C++ check. In `platform/windows`:
`a_slot_being_written_when_the_copy_starts_is_not_delivered`,
`a_frame_changed_during_the_copy_is_not_delivered`,
`a_tick_whose_two_tries_fail_delivers_nothing`,
`a_frame_older_than_the_limit_gives_the_placeholder`,
`a_stamp_in_the_future_is_discarded`,
`a_section_of_another_layout_is_refused`,
`a_section_owned_by_someone_else_or_labelled_low_is_refused`,
`the_filter_cannot_map_frames_for_writing`,
`a_host_restarted_while_readers_stream_feeds_them_again`,
`a_paused_graph_does_not_keep_a_new_host_out`,
`a_host_started_below_medium_exits_before_the_instance_check`,
`a_filter_below_medium_starts_no_host`,
`a_killed_readers_record_is_freed_and_a_slow_reader_claims_again`; a test
graph in CI that reads frames a test host writes, as ARM64, as x64 on
Intel and under emulation on ARM, and as x86.
The hands-on session confirms the provisional points. Accepting this ADR
edits `windows-dshow.md` (no frame event; the reader table instead of a
state event; "ring" becomes the three slots), ADR-0002 and ADR-0010's
virtual camera row (the three named objects and what each carries).

## Pros and Cons of the Options

- **Host creates, three slots, polled.** OBS: the producer creates the
  section and refuses an existing name, the filter maps it read-only,
  three slots, polled at the frame interval, the filter closes and
  reopens when the producer stops or ten reads are equal; but its fields
  are only `volatile`, which MSVC does not order on ARM64, nothing
  detects a slot overwritten during the copy, and there is no magic or
  version. LGMP supplies those: magic and version, asserted layout,
  atomics with explicit barriers and plain barrier-fenced reads, a table
  of clients with timeouts. Every multi-reader project read polls. Two
  parts are Garim's own. The odd and even sequence number is the Linux
  kernel's sequence lock ("the sequence count is odd and indicates to
  the readers that an update is in progress"); no video project read
  uses it (searched the nine projects below for sequence or generation
  counters around the pixel copy). And all four cameras judge a dead
  producer by a counter that stopped, on the reader's own clock, never
  by a stamp compared across processes: Garim compares the stamp because
  the other rule lets a reader that was itself stalled show a frame as
  old as its stall; Microsoft documents the counter as consistent across
  processes.
- **Named mutex, shared heartbeat (softcam).** Bad: a writer killed while
  holding the mutex hands the reader a half-written frame as
  `WAIT_ABANDONED`, which softcam ignores; a hung writer blocks every
  reader's thread; the heartbeat needs write access to the picture's
  section; one heartbeat cannot count readers.
- **Filter creates (Unity Capture).** Good: the objects' existence tells
  the sender a reader exists. Bad: whoever creates the names first
  receives the frames; its auto-reset reply event wakes one reader and
  the others time out; an elevated reader that creates first locks
  medium readers out (the measurement above).
- **Pipe or socket.** akvirtualcamera's control channel is TCP, which
  ADR-0010 forbids; a pipe per reader copies each frame once per reader
  and makes the host a server every reader can stall.
- Access: every virtual camera read passes no security attributes and no
  namespace prefix; OBS, softcam and Looking Glass treat an existing name
  as failure; only Looking Glass sets an explicit descriptor and a label.
  No project read checks the owner or label of a section it opens, or
  uses a private namespace (searched the same projects for
  `GetSecurityInfo`, `CreatePrivateNamespace`,
  `CreateBoundaryDescriptor`): the filter's check is Garim's own.
- Starting the host: akvirtualcamera starts its service from inside the
  reader with no breakaway; Chromium's launcher and Firefox's crash
  reporter ask for it always and accept failure; Firefox's restart asks
  only when its job kills on close and allows it. Part 2 measured the
  three (provisional): only asking always, with a plain start after a
  refusal, left every job that could be left and started in every
  reader. None of the projects retries: the retry is Garim's own.

## More Information

- Measurements: `docs/roadmap.md` section 9, "Lane B2's spike", parts 1
  and 2 (part 2's code is on the branch `spike/vcam-win-part2`).
- OBS (`obsproject/obs-studio@6b658101`): `shared/obs-shared-memory-queue/
  shared-memory-queue.c` L5-25, L78-133, L161-172, L196-217;
  `plugins/win-dshow/virtualcam-module/virtualcam-filter.cpp` L86-90,
  L195-229, L313-316.
- softcam (`tshino/softcam@fa38d892`): `src/softcamcore/FrameBuffer.cpp`
  L10-28, L72-142, L228-280; `Misc.cpp` L73-133.
- Unity Capture (`schellingb/UnityCapture@3ed54c32`): `Source/shared.inl`
  L42-135.
- Looking Glass (`gnif/LGMP@e38c140c`): `lgmp/src/headers.h` L31, L150-193,
  L211-354; `client.c` L31, L281-303, L407-434. (`gnif/LookingGlass@1b485305`):
  `idd/LGIddHelper/main.cpp` L1003-1009 (tokens refused), L1021-1172, L1889-1904, L2023-2029.
- Also read: Spout (`leadedge/Spout2@2bd42d21`), CatxFish/obs-virtual-cam,
  akvirtualcamera (`webcamoid/akvirtualcamera@9cf77ae6`,
  `windows/PlatformUtils/src/utils.cpp` L1615-1689,
  `VCamUtils/src/messageserver.cpp` L122-135), microsoft/Windows-Camera,
  smourier/VCamSample.
- Starting a process: Chromium (`chromium/src@0fd67798`)
  `base/process/launch_win.cc` L384-386; Firefox
  (`mozilla-firefox/firefox@229b0fef`) `toolkit/xre/nsWindowsRestart.cpp`
  L66-109, `toolkit/crashreporter/nsExceptionHandler.cpp` L1174-1184.
- A checked-in generated header: `rustls/rustls-ffi@d55e6700`,
  `librustls/src/rustls.h`, `.github/workflows/test.yaml` L284-296.
- Linux sequence locks: <https://docs.kernel.org/locking/seqlock.html>.
- Microsoft: kernel object namespaces
  (<https://learn.microsoft.com/en-us/windows/win32/termserv/kernel-object-namespaces>);
  mandatory integrity control
  (<https://learn.microsoft.com/en-us/windows/win32/secauthz/mandatory-integrity-control>);
  `CreateFileMappingW` (the creating handle "has full access"; views keep
  the object alive); `CreateEventW` (auto-reset releases "a single
  waiting thread"); `WaitForSingleObject` (`WAIT_ABANDONED`); `/volatile`
  ("Acquire/release semantics are not guaranteed" on ARM); the emulation
  settings page ("Fast is the default mode ... strict ... will increase
  the number of barriers"); acquiring high-resolution time stamps
  (consistent across processes, counts sleep, "± 1 tick").
- Measured in the guest by the transport's tests (2026-12-02; elevated,
  session 0; medium and low by a thread impersonating a lowered copy of
  the token): the explicit descriptors from an elevated host, created
  and read back (owner the user, protected DACL, medium no-write-up
  label, which reads back with the auto-inherited flag,
  `S:AI(ML;;NW;;;ME)`); the owner-rights entry (the user's own open for
  writing is refused); a create on a taken name returns 5 (access
  denied) when the existing object carries Garim's descriptor, 6
  (invalid handle) when an object of another kind holds the name, 183
  (already exists) when the existing object has an open descriptor, and
  all three mean "taken"; a low-integrity creator asking for a medium
  label gets 1314; a medium reader reads `Frames`, cannot map it for
  writing, claims a record and sets `Wake`; a low reader reads `Frames`
  and can write nothing.
- Also measured there since: a thread at medium integrity creates the
  three objects (owner and label read back; a medium reader opens them,
  claims a record and sets `Wake`; a whole transport starts and sends);
  a low-integrity process can create a name in the session namespace
  under its own label, so a low-integrity squatter on the names is
  possible, and it is the filter's check (the owner is the user, compared
  by value, and the label is medium or higher) that refuses its section.
  That the user cannot change a descriptor (`WRITE_DAC` and
  `WRITE_OWNER` refused on all three objects, at high and at medium) is
  shown for a token without the take-ownership, restore, backup and
  security privileges, which the tests drop.
- Not verified: a
  reader on a logged-on desktop, at low
  integrity with the filter loaded, with a restricted token, in an
  AppContainer or in another session; Zoom and Teams; the conversion's
  cost in the reader. Amends ADR-0002 and `windows-dshow.md`; relates to
  ADR-0009, 0010, 0011, 0012, 0016, 0017.

## Amendment, 2026-12-02: the reader watch, the host's beat, layout version 2

Accepted by the maintainer on 2026-12-02. ADR-0012's amendment of the same
day gives every host process one reader watch, which keeps the reader
count with no loop and no feed. On Windows that changes who owns the
objects and adds one field; the layout version becomes 2 and the names
carry that digit (a development machine can hold a filter and a host of
different ages, and this ADR's own rule is that a new layout takes new
names; LGMP raises its protocol version on every change,
`lgmp/include/lgmp/lgmp.h` L25 at e38c140c).

- **Who owns what.** `Readers` and `Wake` belong to the host process's
  reader watch, created once at start-up on the calling thread and kept
  until the process exits. `Frames` belongs to the loop's transport, which
  creates it at each start and creates nothing else. Where the Decision
  Outcome says "the host creates all three" and "the host then creates the
  objects", read: the watch its two, the transport its one, each with the
  descriptor given above. Each judges a taken name for itself: the watch
  for `Readers` and `Wake` (the count is then unknown, and after two
  seconds of refusals the watch reports that another program holds what it
  needs; it goes on trying once a second), the transport for `Frames` as
  before. The watch is not made in a process below medium integrity, nor on
  a thread that impersonates (the objects' owner and every later retry
  come from the process's token).
- **One source of the count.** The watch scans the table and is the one
  source of the reader count for the host's decisions (ADR-0012); the
  transport reports no count of its own.
- **The host's beat.** The readers header's first reserved word becomes
  `host_beat`: a 32-bit counter the watch increments, wrapping, at every
  wake-up of its worker. A reader compares it for change only, on its own
  clock; nothing depends on its rate. With it a reader can tell a host
  that is alive and publishes nothing (it has no reader yet, or its loop
  rests) from one that died.
- **The watch's wait.** As above, the host waits on `Wake` with a
  one-second timeout, in every state; in addition, while any record is
  claimed, it wakes every 250 ms (`HOST_BEAT_PERIOD_MS`) to beat. It scans
  at once when it starts, on `Wake`, on every timeout while no record is
  claimed, and about once a second while one is, so the late-scan rule
  above keeps its premise. A reader calls the host dead when the beat has
  not changed for more than 1000 ms (`HOST_BEAT_TIMEOUT_MS`); it judges
  the beat only while a record is claimed, which a reader brings about
  itself: it claims and sets `Wake` as it opens the table, and that puts
  the host into the faster beat (while no record is claimed the beat comes
  only once a second, which a reader must not measure against a
  one-second limit). The two
  numbers are LGMP's (its host writes its timestamp at most every 250 ms,
  `lgmp/src/host.c` L322-325, and its client's `LGMP_HEARTBEAT_TIMEOUT` is
  1000 ms on the client's own clock, `lgmp/src/client.c` L31, L402-441);
  softcam beats every 20 ms and gives up after 0.5 s
  (`src/softcamcore/FrameBuffer.h` L45-47 at fa38d892). Neither is a
  process that rests in the tray: LGMP's host runs every 10 ms, softcam's
  beat thread lives with its camera object; beating fast only while a
  record is claimed is Garim's own. A wait of five seconds while no record
  is claimed was considered and withdrawn: it broke the late-scan rule's
  premise and added a second bound for a saving nobody measured.
- **The two liveness rules are independent.** `Frames` follows only its
  freshness rule (above); `Readers` and `Wake` follow the beat. The
  sentence "Whenever it closes `Frames` it closes `Readers` and `Wake`
  too" is withdrawn: against a host that publishes only once it has
  counted a reader, it would have had every reader let go of the table on
  every tick, and the host could never have been woken. A dead host stops
  both signals, so all three objects are still released (the filter's
  side of the beat rule, and its bounds, are written with the filter's
  change).
- **Stated bound** (ADR-0012's, for Windows): a reader that stops counting
  is no longer counted after its record's heartbeat stood still for a
  second, judged at a scan; with scans about a second apart and the
  late-scan rule's further second, the camera can stay open with no reader
  for about three seconds at worst. On resume from sleep the count is
  unknown until the watch's first scan, at most a second later (the wait's
  timeout does not count time asleep).
- **What a process of the user can now do.** The Decision Outcome accepts
  that any process of the user can claim a record and so keep the camera
  running. With the watch the table exists while the host rests in the
  tray, so such a process can also make a resting host start its loop and
  open the camera, not only keep a running one. It could as well open
  Garim Camera as a real reader, with the same effect, and nothing is
  shown to anyone; the residual is the same one, said in full.
- **Crate features.** No change to the list above: the watch uses the same
  calls the transport used. Its look at the `Frames` name (note of
  2026-12-03 below) is an open of a section for query
  (`OpenFileMappingW` with `SECTION_QUERY`), of `Win32_System_Memory`,
  which the list already has.


## Amendment, 2026-12-02: the filter's record, its heartbeat and the host's beat

Accepted by the maintainer on 2026-12-02. It replaces, in "Readers" above,
"counts a 32-bit heartbeat up on every tick" and the word "random" of the
token, and gives the reader's side of the amendment before it.

- **The heartbeat does not depend on the frame rate.** The filter counts
  its heartbeat at least every 250 ms while its streaming thread runs,
  whatever the frame interval (plus the time one delivery takes: the
  slices start when the frame has been handed over): the thread cuts its own wait for the next
  frame into slices of at most that length and counts on each wake-up (no
  second thread, no timer of its own). The filter offers rates down to one
  frame a second, and the host frees a record whose heartbeat stood still
  for a second: a slow reader counting once per frame would be freed
  whenever a tick came a little late, and the camera would close and open
  again under it. softcam keeps its liveness signal apart from frames with
  a thread of its own that beats every 20 ms
  (`src/softcamcore/Watchdog.cpp` L29-33, `FrameBuffer.cpp` L129-141 at
  fa38d892); Looking Glass's client asks whether its session is valid on
  every pass of a loop that waits 100 ms (`client/src/main.c` L4120-4135
  at 1b485305); akvirtualcamera, OBS's filter and UnityCapture send no
  periodic signal. Cutting the frame wait into slices is Garim's own.
- **A consumer blocked downstream is freed.** The count is made by the
  streaming thread, so a consumer blocked in its renderer or allocator for
  more than the host's timeout stops counting and its record is freed;
  when it moves again it claims anew and sets `Wake`. softcam,
  akvirtualcamera (a client from the pin's run to its stop, `pin.cpp`
  L266-304 at 9cf77ae6) and v4l2loopback (from `STREAMON` to `STREAMOFF`)
  all keep such a consumer counted. Garim does not, because its count
  opens a physical camera (ADR-0012): a consumer that has taken no frame
  for a second is not looking at one. Such a consumer still holds the
  objects it has open, as the exception under "Freshness" says of the
  view.
- **Claiming.** The token is nonzero and unique enough among 32 readers;
  it is not random data from the system (a mix of the performance counter,
  the process and thread ids and a counter; no address, which a process
  that can read the table but not the reader's memory could otherwise
  narrow down): the
  filter lives inside other programs' sandboxes, where random-number calls
  can fail or need a library loaded (Chromium, `base/rand_util_win.cc`
  L28-31, and Mozilla's bug 1718348 say why they preload theirs), and
  nothing here needs secrecy; LGMP's ids are not cryptographic either
  (`lgmp/src/host.c` L135-141, `client.c` L377-381 at e38c140c). The claim
  takes the first free record from the start of the table (LGMP,
  `client.c` L482-581), by compare-and-swap; a lost swap moves on. `Wake`
  is set after every claim, after the token is stored.
- **Judging the host.** While it holds `Readers` and `Wake` the reader
  looks at `host_beat` on every wake-up and notes its own clock when the
  value changed. When it has not changed for more than
  `HOST_BEAT_TIMEOUT_MS` it lets go: it closes `Readers` and `Wake` and
  does not clear its record, and remembers the beat's value. (Clearing it
  would turn a host that merely stood still for a second, or a resume from
  sleep, into a count of zero and a closed camera.) From then on, at most
  once per `HOST_BEAT_PERIOD_MS`, it opens the two objects, sets `Wake`,
  and compares: while the beat equals the remembered value it closes them
  again in the same step, so nothing of a dead host is held for longer
  than an instant and readers whose looks interleave cannot keep its table
  alive between them; once the beat differs it holds again, counting on if
  its token is still in its record and claiming anew if not. A live host
  beats when `Wake` wakes it, so the look after next sees the change; no
  session word is needed for this (LGMP has one, since its client does not
  wake its host). The first open of a run has nothing remembered: it
  claims, sets `Wake`, and holds for at most the timeout and one look.
- **Letting go for good.** Pause and stop clear the record (by
  compare-and-swap of its own token) and close everything, from the
  control thread, as they close the view; a stream that ends clears the
  record its own run claimed. A reader that had let go and is then paused
  or stopped writes nothing: the host frees the record.
- **Readers that cannot be counted.** A reader that cannot open `Readers`
  for writing (low integrity), or finds every record taken, shows frames
  and is not counted; `Frames` never depends on the other two objects.
  With `Readers` open and `Wake` not, it claims and counts, and the host
  finds the record at its next scan.
- **Bounds.** A dead host's `Readers` and `Wake` are released by every
  running reader within about 1.75 s of its death, at any frame rate
  (a beat period, the reader's look, the timeout, a look), so a host
  restarted at once usually meets no taken name within its two seconds
  and at worst a notice that clears on its next try: where "Who may feed"
  says readers of a dead host let go within the freshness limit, that
  holds for `Frames`; for `Readers` and `Wake` it is this bound. A reader
  counts again within two looks (about half a second) of a recovered
  host's first beat, before that host's next scan. A `Wake` that is lost
  costs one let-go and at most one claim anew. A consumer killed outright
  clears nothing: the host frees its record after its timeout.
- **What the reader writes.** A token word it read as zero (claim) or as
  its own (clear), and the heartbeat of a record whose token it read as
  its own just before; an increment can land in a record that was freed
  and claimed by another reader in that instant, where it reads as a
  change and nothing more. Operations on the table are interlocked;
  Microsoft documents them for variables in memory shared between
  processes ("Interlocked Variable Access"); for processes of different
  architectures sharing one variable it documents nothing either way.
- **Confirmation.** `a_killed_readers_record_is_freed_and_a_slow_reader_claims_again`
  is shown in two parts: the graph test `a_killed_readers_record_is_freed`,
  and the unit test `a_freed_record_is_claimed_anew_with_wake` (with the
  heartbeat no longer tied to the frame rate, a slow reader is not freed
  in a graph, which a 1 fps graph test asserts instead).

## Amendment, 2026-12-02: the filter's identity, and the host checking that it is registered

The new class identifier was accepted by the maintainer on 2026-12-02; the
check is the design of the transport's start and decides nothing new for a
user.

- **Identity.** Garim Camera's filter has one class identifier for every
  architecture, `{D75DA6C3-A8AB-4E26-A7D9-52FCAD776E24}`, generated once
  and never changed: an application remembers a camera by it, and a
  32-bit and a 64-bit application must find the same one (ADR-0009). It
  is defined once, in `garim-vcam`'s layout module, and reaches the
  filter and its registration script through the generated header, which
  a test compares. [2026-12-21: the installer's script
  (`platform/windows/installer/garim.iss`) is to hold a COPY of the
  identifier as a literal, as the filter's `identity.h` already does
  (`kCameraClsid`), and no longer takes it as an input of its build: a
  Setup built with an empty identifier deleted under the class root in
  the test guest that day (nothing was published). A text test in
  `platform/windows/scripts/tests/installer_scripts.tests.ps1` holds the
  script's literal equal to the generated header's text exactly (case,
  braces and digits). The identifier is still defined once, in the
  layout module; the copies are held to it by tests. (Entered by the
  coordinator ahead of the Windows lane's change; wording to be reviewed
  by the maintainer.)] The identifier the filter carried during development
  is retired; `platform/windows/README.md` says how to remove a
  registration made with it.
- **The check.** Before each real try at starting (at most once a second,
  ADR-0023's pacing), the host reads whether the filter is registered:
  under `HKEY_CLASSES_ROOT`, in the 64-bit and in the 32-bit registry
  view, the filter's entry in the video input device category
  (`CLSID\{860BB310-5D01-11D0-BD3B-00A0C911CE86}\Instance\{clsid}`) and
  its server key (`CLSID\{clsid}\InprocServer32`) with a string default
  value that is not empty. It reads the value's type and size and not the
  value; it opens no file and writes nothing. `HKEY_CLASSES_ROOT` because
  that merged view is what an application's COM resolves through, a
  registration of the user's before the machine's. Both views because an
  ARM64 or x64 application and a 32-bit one each see one of them
  (Microsoft, "Registry Keys Affected by WOW64": the `CLSID` keys of both
  hives are redirected, and "redirected keys in these registry paths are
  effectively redirected for HKEY_CLASSES_ROOT also"); ARM64 and emulated
  x64 applications share the 64-bit view, and no third view exists for
  the DLLs ADR-0009 ships.
- **What it decides.** Registered in at least one view: the host creates
  `Frames` and feeds, and after the first frame sent its session reads
  `Owner`. In neither view: nothing is fed and `Frames` is not created;
  the start answers "wait for the device" and the session reads
  `DriverAbsent`, which the application shows as the driver not being
  installed and counts as no reader (ADR-0012). A view that could not be
  read (any code other than "not found") while no view is registered: the
  start fails and is tried again, logged when the code differs from the
  last one logged or a check has decided in between; a failed
  read is never taken for "not installed". The reader watch's `Readers`
  and `Wake` exist either way; what the watch answers for a record found
  while the filter is not registered is in the note of 2026-12-03 below.
- **Why the keys and not the file.** The two projects read here differ. OBS
  decides that its virtual camera is installed by whether its class key
  opens, in one registry view, and looks at nothing else (`vcam_installed`
  in `plugins/win-dshow/dshow-plugin.cpp`, obsproject/obs-studio at
  6b65810). akvirtualcamera first asks for the attributes of its own
  plugin file, at the place it computes from its own binary, and then
  compares the path stored under `InprocServer32` with that place as text
  (`listRegisteredCameras` and `fileExists`, a `GetFileAttributesA` call,
  in `windows/PlatformUtils/src/utils.cpp`, webcamoid/akvirtualcamera at
  9cf77ae6): it touches a file, but one whose place it knows itself, never
  the path the registry names. Garim follows OBS in stopping at the
  registry and asks for more evidence there (both keys, in both views,
  and a server value an application could load). It does not look at the
  file the registry names: that path is whatever a registration says, on
  a mapped or redirected drive the look can block for seconds on the
  thread that composes frames, and it would be a file outside the host's
  own directories touched on every try. It does not compare the path with
  an installation place of its own either: a development registration
  points elsewhere and is a registration all the same.
- **Consequences.** A registration whose DLL was deleted by hand reads as
  installed: applications list Garim Camera from the same category entry
  and fail to open it, and the host is ready to feed a camera nobody can
  read. Garim's window then shows nothing wrong: no reader is ever
  counted, so it reads as it does while no application uses the camera,
  and the failure shows only in the application that tried. An
  uninstaller removes the keys, so this needs a file deleted by hand. A
  filter unregistered while the host feeds is noticed at the host's next
  start, not before. Until that stop the watch counts the filter's
  readers as before, since it does not ask while this host's transport is
  started. A host running above medium integrity reads the
  user's registrations as well as the machine's through
  `HKEY_CLASSES_ROOT`, while COM in a process above medium integrity
  "ignores per-user COM configuration and accesses only per-machine COM
  configuration" (Microsoft, "Application Compatibility: UAC: COM
  Per-User Configuration",
  <https://learn.microsoft.com/en-us/previous-versions/bb756926(v=msdn.10)>;
  "Merged View of HKEY_CLASSES_ROOT",
  <https://learn.microsoft.com/en-us/windows/win32/sysinfo/merged-view-of-hkey-classes-root>,
  says the same of administrator rights with User Account Control
  disabled): such a host can read "registered" for a
  per-user registration that an elevated application does not see. The
  product's host runs at medium integrity and an installer registers for
  the machine, where the two agree. One check costs about 31 microseconds
  with nothing registered and 70 with a registration (medians of 1000;
  the largest 434 and 346; Windows 11 on ARM, in a virtual machine).
- **Crate features.** `Win32_System_Registry` joins the list above.

## Note, 2026-12-03: counts the watch withholds

Since pull requests #312 and #318 a scan that counts at least one reader
does not always give that number as the count (ADR-0012, "Where").
While no transport of this process is started (none holds `Frames`),
such a scan first asks two things:

- **Is the filter registered?** The check a start makes, in both
  registry views. An answer is reused for about a second, so a stream
  of `Wake`, which any process of the user can set, reads the registry
  about once a second at most, also when it cannot be read. A filter
  that was unregistered can stay loaded in a process that streams and
  keep its record beating; that record is not a reader of Garim Camera.
- **Does the `Frames` name exist?** One open of a section by that name
  for query, closed at once; nothing is mapped or read. Only "not
  found" counts as absent; every other answer (it opens, access is
  refused, the name is another kind of object) counts as present. The
  look is made on every such scan and never reused: it is one kernel
  call beside a scan of the table. While the name exists another holder
  has it (another program, an earlier Garim that is stuck, a consumer
  still holding the section of a host that closed it; the host cannot
  tell them apart), so a record in this host's table is not a reader
  this host can feed.

When the filter is not registered, its registration cannot be read, or
the name exists, the count is withheld: the watch answers unknown, not
the number and not zero. A scan that counts no reader answers a known
zero whatever the registry or the name says (a record whose heartbeat
stood still exists and is not counted). While a transport of this
process is started neither question is asked: its own start found the
filter registered, and `Frames` is its own. A count withheld by the
scan before a start is read as that number from the moment the
transport is started, not a scan later, so a loop that only a reader
keeps is not stopped in between (a read that finds the list of started
transports locked at that instant reads unknown, for that read alone;
from the first scan that begins after the start no lock is involved).

How soon a change reaches the count: a change of the frames' name,
within about a second; a change of the registration while no transport
of this process is started, within about two (an answer reused for up to
875 ms, then a full interval to the next scan); one made while a
transport is started is not seen until that transport stops, then
within about two seconds of the stop.

So a host whose start is refused because another holds `Frames` (its
session reads `NotFeeding`, then `NotOwner`) reads unknown or zero from
the watch once a scan has seen the name. A count stands until the next
scan, about a second at most: for that long after another holder takes
the name the watch can still give the count from before (nothing is fed
on it: the transport's own start is refused by the name), and after a
transport's stop the count it had stands as long. In the other
direction: when the other holder lets go between two of this
host's start tries, a scan can find the name absent and give the count
while the session still reads `NotOwner`; the next try, at most a
second later, creates `Frames`, and this host is then the feeder those
readers have. The watch creates and adopts nothing under the `Frames`
name. It logs one warning per change of the name to present, and only
when no transport of these names started while the scan asked; fixed
text and Win32 codes only. Not measured: what the look at the name
costs; Teams, Zoom and Firefox as readers.

## Amendment, 2026-12-02: the filter starts the host

This replaces the provisional "Starting the host" of the decision and
narrows three of its sentences. Wording entered on the maintainer's word of
2026-12-02 to proceed, to be reviewed by them. The measurements are in
`docs/roadmap.md`; they were taken in session 0 of the test guest, with
built tokens, and the token rows again on a logged-on desktop of the
guest, as a standard user and as an administrator with account control on
(both halves of the split token), where each row answered as written
here. A reader's graph starting a real host has not been run.

- **Where the host is.** The installer writes the full path of the host's
  executable as a `REG_SZ` value `HostPath` under
  `HKEY_LOCAL_MACHINE\SOFTWARE\Garim`. The filter reads it in the 64-bit
  view from every architecture, with no expansion of environment strings,
  and uses it only when it names a file on a fixed local disk by drive
  letter (a network path would make the reader's process open a network
  connection, which Garim's rule on networking forbids, and a mapped
  drive is one; a removable drive is refused with it because the path
  must name the same file for as long as the installation lasts, and
  such a drive can go or change its letter while readers run), holds no
  quotation mark and ends in the host's file name. The check reads the
  path's text and the drive's type; a link inside the path is not
  followed. Only an administrator writes the value and the directory it
  names.
  [Changed 2026-12-21: the filter no longer reads a value of Garim's. It
  takes the full path of its own module and tries a start only when that
  path is `<Program Files>\Garim\filters\<file>`, where Program Files is
  Windows' value `ProgramFilesDir` under
  `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion`, read as `REG_SZ` in
  the 64-bit view with no expansion; the comparison ignores case and
  accepts no other spelling of the path. The program it starts is
  `<Program Files>\Garim\garim-app.exe`, built from that value and not
  from the module's path, and the checks above (a fixed local disk by
  drive letter, no quotation mark, the host's file name, no link
  followed) apply to it as they did to the value. A copy of the filter
  anywhere else (a development build, a per-user registration of a copy)
  starts nothing. Setup installs into the directory the same value names
  and writes nothing for this; "only an administrator writes the value"
  now reads "only an administrator writes under Program Files". The
  generated names are `GARIM_INSTALL_DIRECTORY_NAME`,
  `GARIM_FILTERS_DIRECTORY_NAME` and `GARIM_HOST_FILE_NAME`, no longer
  provisional: the installer's design (ADR-0027) installs to them and a
  test pins the script to them; `GARIM_HOST_PATH_KEY` and
  `GARIM_HOST_PATH_VALUE` are gone, and with them two of the layout's
  name tests change (no byte of the layout does; "the layout's tests
  are unchanged" below holds for all but those two). "Until an installer
  writes the value the filter starts nothing: the value is the switch"
  no longer holds: no value is written, and the switch is the call
  (ADR-0019's note). In the #619 bracket, "both that call and the value
  are needed for a start" now reads "that call is the switch", and "a
  read of the value" is a read of Windows' value and of the module's
  path. Why: the value needed Setup to write and protect a key of
  Garim's own, and let an administrator point the start at any file
  named `garim-app.exe`; this is the second of the two ways the last
  sentence of this item left to the installer's design. Precedents
  beside those already named here: TortoiseGit (6f26b379), TortoiseSVN
  (`ShellExt.cpp` L201-216, r29823), PowerToys (5ffe2b9b) and nppShell
  (9a8aeb62) start their program from the module's folder, with no check
  of the place seen in the cited lines; "under Program Files" is checked
  before a start by Mozilla's maintenance service
  (`toolkit/mozapps/update/common/updatecommon.cpp` L383-496 at
  cc211618: the registry value in the 64-bit view, ignoring case, a
  separator required) and by Chromium's updater
  (`chrome/updater/win/app_command_runner.cc` L123-135 at d38f5bf2:
  shell folders and, for a 32-bit process, the environment variable
  `ProgramW6432`; case-sensitive except the drive letter). Garim follows
  Mozilla on the source (the filter runs inside other programs and does
  not trust their environment) and on case. Limits. What keeps the
  started file Garim's is that only an administrator writes under
  Program Files. Windows keeps drive letters per logon session; a
  program already running as the user may be able to change what `C:\`
  means for that user's own programs (the documented call refuses an
  existing name; a direct way was described by Project Zero in 2015 and
  was not verified on current Windows); such a program can start any
  program itself. File virtualization applies to legacy 32-bit programs;
  the start step's refusal of a virtualized token stands for that reason
  as well as for the registry's. (Entered by the coordinator; wording to
  be reviewed by the maintainer.)]
  The names are provisional until the installer's
  design (ADR-0019) and are defined once, in the generated header
  (`GARIM_HOST_PATH_KEY`, `GARIM_HOST_PATH_VALUE`, `GARIM_HOST_FILE_NAME`,
  and the argument `GARIM_STARTED_BY_CAMERA_ARGUMENT`); no byte of the
  layout changes, and the layout's tests are unchanged. Until an installer
  writes the value the filter starts nothing: the value is the switch.
  [Changed 2026-12-09 (#619): the shipped filter does not
  call the start step: a reader's run only records that it wants the host.
  The call returns with the change that completes the conditions of
  ADR-0019's note; from then on both that call and the value are needed
  for a start. What the absent call ends in every program reading Garim
  Camera, once per streaming run: the process token opened, user32 loaded
  and the streaming thread made a GUI thread by the look at the shell's
  window, the shell's process and token opened, and a read of the value.
  (Entered by the coordinator; wording to be reviewed by the maintainer.)]
  Precedents: 7-Zip's installer (`ip7z/7zip@d3296e39`,
  `C/Util/7zipInstall/7zipInstall.c` L61, L97-108) and Git for Windows
  (`git-for-windows/build-extra@90357eb9`, `installer/install.iss` L158)
  write such a value; both store a directory. The components that run
  inside another program and were read (akvirtualcamera
  `webcamoid/akvirtualcamera@9cf77ae6`, `windows/PlatformUtils/src/utils.cpp`
  L1776-1778; OBS `plugins/win-dshow/virtualcam-module/placeholder.cpp`
  L95-106 at `6b658101`; 7-Zip's shell extension,
  `CPP/7zip/UI/Common/CompressCall.cpp` L79-83) find their files beside
  their own module instead; the installer's design chooses between the two
  once, since three filters for three architectures need not sit beside
  the executable.
- **When.** A streaming run is the time from Run out of Stopped or Paused
  to the next Pause or Stop. A run starts the host at most once, and only
  until the host has served it (a header that says "starting", a host
  frame, or a published value that moved): on a look at the readers table
  that finds no table at all (the open fails with "not found"; a table
  that exists and is refused belongs to someone else and is never a
  reason). `Readers` lives for the host's whole life and `Frames` only
  while it feeds, so a host resting in the tray is not started twice, and
  a run that meets a host that is leaving starts one when the table has
  gone (ADR-0012, "one arriving during exit starts it again"). A run the
  host has served never starts one: a host the user quits during a call
  stays quit for that run (akvirtualcamera starts its service only when a
  filter is created, `windows/VCamIPC/src/ipcbridge.cpp` L752, L829-866,
  never during a stream). One process starts the host at most once in ten
  seconds, with no count (launchd's fixed ten seconds,
  launchd.plist(5) `ThrottleInterval`; systemd and the browsers' own
  process supervisors cap a count instead, which here would leave a
  long-lived reader unable to start Garim until it restarts).
- **How.** Off every COM call and off the streaming thread, as a
  thread-pool work item that holds a reference on the filter's module
  until it returns (microsoft/STL `0cabaf3c`, `stl/src/taskscheduler.cpp`
  L121, L140-144; Raymond Chen, "The Old New Thing", 2013-11-07). One
  `CreateProcessW`: the path as the application name, the command line the
  quoted path and the argument, which carries nothing else (ADR-0012); no
  handles inherited (the host's parent is the reader, so the reader's
  process id can be read by the host: the host never looks at its parent;
  starting it with the shell as its parent would hide that and is a
  possible later design); the path's directory as the working directory; an
  environment built for the user and not the reader's
  (`CreateEnvironmentBlock` with the process's own token and no
  inheritance, as Firefox's `PostUpdateEnvironment.cpp` L19-30 at
  `mozilla-firefox/firefox@124a6f50`; when it cannot be built nothing is
  started, never an empty block); detached, with the default error mode
  and the normal priority class, on the interactive desktop
  (`toolkit/xre/nsWindowsRestart.cpp` L144, same revision); a breakaway
  from the reader's job asked for, and after a refusal with error 5 once
  more without it. Measured: in a job that forbids breakaway the first try
  fails with 5 and the second works; in a job that kills on close the
  child that broke away lives and one that did not dies with the job.
  A 32-bit filter needs nothing more to start the 64-bit host: the block
  it builds holds the 32-bit program directories, and the native child
  still sees its own (measured from an x86 parent to ARM64 and x64
  children; Microsoft, "WOW64 Implementation Details": "when a 64-bit
  process is created by a 32-bit process, WOW64 sets the environment
  variables for the created process").
- **Who starts nothing.** A filter in session 0; below medium integrity;
  in an AppContainer; whose user is not the user of the session's shell
  (a reader running as SYSTEM or as another account on the user's
  desktop; Chromium, `base/win/elevation_util.cc` L60-89 at `ee172d13`,
  and Firefox, `browser/app/winlauncher/LaunchUnelevated.cpp` L120-125,
  take the shell's process as the session's user); elevated, meaning the
  full half of a split token (`TokenElevationTypeFull`; with account
  control off every program of an administrator is at high integrity with
  no split, and is not refused: Firefox tells the two apart the same way,
  same file L214-235; that an elevated reader starts no host, and is
  not given a host started without its elevation, was decided by the
  maintainer on 2026-12-02: the projects that start such a program
  unelevated do it through the shell or a copied token and fall back to
  running elevated when that fails, which Garim would not, and
  akvirtualcamera starts its service elevated); with a restricted token; or with registry
  virtualization on (measured: such a 32-bit reader is shown a value
  another program of the user planted, ahead of the installer's). These
  readers show Garim when Garim runs. A reader inside a packaged
  desktop application is not refused: measured, and documented by
  Microsoft (`UpdateProcThreadAttribute`, the desktop-app policy: "This
  behavior is the default"), its child runs outside the package.
  "Not supported" of the decision gains these rows, and "a restricted
  token that lacks the user's SID" becomes any restricted token. The
  sentence of "Access" that a host started by an elevated reader is
  elevated now holds only with account control off.
- **Freshness, replacing "from its own start of the host, or from first
  seeing the header say 'starting'".** A streaming run shows the neutral
  frame for one start-up allowance, counted from the first of these it
  sees: a start of the host made by a filter in this process (every filter
  instance of a process shares the time of the last such start), from that
  start's own time if it is still inside its allowance when the run sees
  it; or a header that says "starting", from the tick that sees it. A
  start by this process is preferred when both are seen on one tick. When
  a run sees, inside the allowance and while it has seen no header say
  "starting", that the start it counts from failed to create the host's
  process, the neutral frame ends at once and the run may count again from
  a later start or header; a host that is created and dies is not such a
  failure, and its allowance runs out. When an allowance has run out,
  nothing shows the neutral frame in that run again except a start the run
  itself makes, which is counted like any other, its failure included.
  The host can shorten a frame's life and never extend the neutral time: a
  "starting" header seen while a run is counting does not move the count's
  beginning. [2026-12-28: replaced by the amendment of that day, "the placeholder is chosen from the latest sign": each new sign gives one more allowance of the neutral frame.] A reader the host has lapped shows the neutral frame whatever
  the allowance says, as before. Sharing a start's time between the filter
  instances of one process is Garim's own rule; no project read has two
  readers in a process share a start.
- **Limits, stated.** A run that held the table of a resting host and was
  never served starts the host again if the user quits it then. A host
  that ends during a call it was serving is not started again until the
  reader's next run; the filter cannot tell a quit from a crash. A new run
  starts a host the user quit a moment ago: that is what waking for a
  reader means, and the host keeps no memory of a quit. A run that has
  seen a header say "starting" does not start the host itself. A filter of
  an older layout kept loaded across an upgrade finds its own table's name
  absent while a newer host runs and starts a second host at each run; a
  host started with the argument that finds another instance is to write
  one log line and end, with no window and no notice. That, and accepting
  the argument at all, is the app's half. Its first step exists (amended
  on 2026-12-02): the app accepts the argument, takes the one-instance
  lock and, until a host without a window is built, ends at once with one
  log line and nothing shown (exit 0 whether the lock was free or held, 1
  only if the lock could not be tried); until that host exists
  the reader shows the neutral frame for the allowance and then
  "Garim is not running"; the installer writes the value only after the
  app's half exists, and "exists" means more than accepting the argument
  (amended on 2026-12-02; ADR-0019's note lists the gates: the silent
  second instance, the idle quit, a tray, a hand start answered, the
  reader's demand on for Windows). A host that could not leave the reader's job (the
  second try) lives under that job's limits and ends with the reader if
  the job kills on close. While the session's shell has no window (it is
  restarting, or the session has another kind of shell) nothing is
  started, and a refusal lasts for the run: such a reader starts no host
  until its next run.

## Amendment, 2026-12-02: a resting host's beat is proof of a start

Drafted by the Windows lane from its design (two red-team passes, no
blocker left), entered by the coordinator before the implementation;
wording entered on the maintainer's word of 2026-12-02 to proceed, to be
reviewed.

**What was missing.** A host that rests in the tray holds `Readers` and
`Wake` and creates `Frames` only once its camera has opened. A reader
that opened then saw no start of its own (the table exists, so it starts
nothing), no word and no header, and showed "Garim is not running" for
the seconds the host needs to check its models and open the camera,
while Garim was running and about to feed it.

**The rule.** A streaming run may count its start-up allowance from a
third thing besides the process's word and a "starting" header: a
**proof**, the host's beat seen to change in a table the run holds (a
change while holding, or the table held again after a let-go, which
needs a changed beat). A reader's claim sets `Wake` and a resting host
beats at once on `Wake`, so the proof normally comes one tick after the
run's first look at the table; with no `Wake`, within the host's resting
period of a second.

- The **first look** is the run's first step on a table it holds. There
  is one in a run; holding the table again after a let-go, and a stream
  restarted inside the run, are not new ones. Pause and Run begin a new
  run.
- A run counts from a proof **once**, and only while the host has not
  served it (no "starting" header, no host frame delivered, no lap). The
  count begins at the first look, not at the proof, so the allowance is
  never extended. A proof that comes after that allowance has passed, or
  that reaches a run already counting or over, changes nothing; the word
  and a "starting" header seen on the same tick are preferred. [2026-12-28:
  replaced by the amendment of that day, "the placeholder is chosen from
  the latest sign": a proof leaves its sign, from the first look, beside
  another count, and the later of the two counts; it still counts once in
  a run, from the first look, and only inside that allowance.]
- The proof feeds the placeholder only. It does not mark the run served
  and changes nothing about starting the host.
- When the filter lets go of the table (the beat stood still past its
  timeout), a run that counts from a proof and has seen no "starting"
  header is back to "Garim is not running", and a proof not yet used is
  dropped: a host whose beat has stopped is not shown as starting on the
  strength of an older beat. [2026-12-28: replaced by the amendment of that
  day: a let-go no longer touches the run's wait state: the run is not
  back to "Garim is not running" by it, and a proof not yet used is not
  dropped (it still counts once, from the first look, inside that
  allowance only).]
- **Ticks that deliver nothing.** Between the first look and the proof
  the filter cannot tell a waking host from a dead host's table that
  other readers keep alive. For that stretch, and for at most the
  freshness limit counted from the first look, a tick that would say
  "Garim is not running" delivers no sample, so a call does not open on
  that picture and switch to the neutral frame a tick later. It applies
  only to a run the host has not served, never under a header that says
  "stopping", and once in a run; the first sample then comes at the next
  tick, so at most the freshness limit plus one tick interval after the
  first look. Nothing else is withheld: a host frame, the lapped
  reader's neutral frame and a neutral tick go out as before.

**Not satisfiable by a stale or foreign table.** A table whose beat
never changes gives no proof: its reader delivers nothing for the limit
and then "Garim is not running". [2026-12-28: by the amendment of that
day a stall of more than a second in that reader's own steps after its
first look gives one allowance of the neutral frame (the gap sign).] A program running as the user that
fakes a table with a moving beat gets a reader to show the neutral frame
for at most one allowance in a run where it would have said "not
running"; no picture is involved and nothing is started. [2026-12-28: by the
amendment of that day, more than one behind a consumer that blocks for
more than a second in every call, where every changed beat arms a gap
sign (its limit (g)); still no camera frame and nothing started.]

**Limits, stated.**
- A beat that flaps (changes, stalls past the timeout, changes again)
  gets one allowance of the neutral frame and no more. [2026-12-28: except
  behind a consumer that blocks for more than a second in every call
  (the amendment of that day, limit (g)).]
- A host that dies and is started again in the middle of a run by
  something else is not shown the neutral frame for its beat once the
  run's one count from a proof is spent or its first look is more than
  the allowance ago; the run then says "Garim is not running" until that
  host's `Frames` appears, as before. A run that never saw the beat
  change (its first look met a dead table) and holds a new host's table
  again inside the allowance counts that proof from its first look.
- A run that counts from another filter's start, uses up a proof
  meanwhile and then finds the word cleared says "Garim is not running"
  for up to one beat period, until the resting host's next beat counts.
  [2026-12-28: no longer so, by the amendment of that day: the proof left
  its sign at the first look, and a cleared word ends only the word's own
  count, so that tick shows the neutral frame inside the first look's
  allowance.]
- New: a run whose count from a proof ran out no longer counts from a
  "starting" header that comes later. Since `Frames` appears with that
  header and the host's own neutral frame at once, this shows only for a
  camera that takes longer than the allowance to open, and then for a
  tick. [2026-12-28: replaced by the amendment of that day: a "starting"
  header's new appearance is a sign and such a run counts from it.]
- After Pause and Run the consumer may still show the last host frame of
  the run before. If the host has gone to rest meanwhile, the new run's
  first look delivers nothing for the stretch above, so that frame (the
  host's covered output) can stay up to the limit plus one tick longer.
- A host that beats and never opens a camera shows the neutral frame for
  the allowance and then "Garim is not running" while Garim runs.
  [2026-12-28: and again for 10 s after a wake, and for as long as a
  consumer blocks for more than a second in every call (the amendment of
  that day, limits (a) and (g)); seen in the guest that day: the neutral
  frame for 10.0 s, then the picture, while Garim's window said that no
  camera is connected.]

**Precedents.** Virtual cameras that hold a frame back wait inside their
fill and then deliver, and only for a sender that exists: softcam waits
up to 0.5 s for a sender's next frame and, with no sender, sleeps 100 ms
and sends its placeholder (`tshino/softcam@fa38d892`,
`src/softcamcore/DShowSoftcam.cpp` L415-418 and L442-449,
`FrameBuffer.h` L41); Unity Capture waits up to 200 ms for an open
sender and returns at once when nothing is open
(`schellingb/UnityCapture@3ed54c32`, `Source/shared.inl` L42, L52, L55).
They disagree on the length and agree on the shape; both have one
placeholder. Delivering no sample instead of blocking, counting once,
and counting from the first look are Garim's own rules, chosen because
Garim has two placeholders and must not show the wrong one, and they
follow this ADR's "never extend the neutral time". [2026-12-28: that sentence is replaced by the amendment of that day; delivering no sample for the withheld tick and counting a proof once in a run stay.] The bound is this
ADR's freshness limit, 333 ms, between softcam's two waits and inside
the 500 ms Microsoft's hardware tests allow a camera for its first frame
("The first video and photo frames must be captured within 500ms",
<https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/troubleshooting-devicestreaming-testing>,
read 2026-12-02).

**Confirmation.** The filter's unit tests over a fake clock and table:
one tick withheld and then the neutral frame for a resting host that
beats; a dead table never shows the neutral frame; one allowance for a
flapping beat; a served run is never withheld.

## Amendment, 2026-12-28: the placeholder is chosen from the latest sign (#163's Windows half)

Decided by the coordinator on 2026-12-28 with the Windows lane's design
(five reads of the plan, two of the design): it is ADR-0012 rule 1 applied
to the filter, as the macOS extension has it since #1026; the maintainer
approved that rule for macOS on 2026-12-27. It trades one placeholder for
the other and never either for a camera frame. Wording to be reviewed by
the maintainer.

Until now both placeholders were the same pixels;
with the picture drawn, a run that was served and then met a camera change, a
restart or a wake was called 'not running' while Garim ran. The rule that
replaces 'Freshness''s sentence on the allowance and the amendment 'a resting
host's beat is proof of a start' where they differ:
A streaming run keeps one time, its latest sign that a host may feed soon. A
tick with no fresh frame shows the neutral frame while that time is less than
the start-up allowance (10 s) ago, and the 'Garim is not running' picture
otherwise. Each sign is an event: (1) a host frame delivered, or the host
seen to lap this reader; (2) the header saying 'starting' on a tick after one
on which a header said otherwise or no section existed under the name, or on
the run's first header read; (3) a
resting host's proof, counted from the run's first look at the table, once in
a run and only while the host has not served it; (4) a start stamped in the
process's word, from its stamp; (5) a step of the streaming thread more than
the beat timeout (1 s) after the run's last one (a wake from sleep, a
suspended process), counted from that step, and given only if since the
run's last such sign it has seen a sign of kind 1 or 2, the host's beat
change, or its first look at a held table. Nothing ends a count early: a cleared
word ends the word's own count and never shortens another sign's. A sample
filled while the graph is paused is the neutral frame. Sign (4) does not
arise in the product today: the filter starts no host, so no stamp is
written, which is why the picture shows at once with no Garim at a reader's
open (limit (e)); in the code the word is kept as a second time beside the
sign, with the same effect. Unsaid until now and harmless: a lap seen while
the last frame is still fresh delivers nothing and is no sign; a proof seen
under a 'stopping' header is dropped; a proof counts only when used within
10 s of the first look.
This replaces: 'the host can shorten a frame's life and never extend the
neutral time' (each new sign gives one more allowance of the neutral frame);
'when the filter lets go of the table, a run that counts from a proof is back
to Garim is not running' (a let-go no longer changes the placeholder); and
the limit 'a run whose count from a proof ran out no longer counts from a
starting header that comes later' (it does); 'a proof not yet used is
dropped' at a let-go (it is not); 'a proof that reaches a run already
counting or over changes nothing' (it leaves its sign, and the later of the
two counts); and the limit 'a run that counts from another filter's start,
uses up a proof meanwhile and then finds the word cleared says Garim is not
running for up to one beat period' (it shows the neutral frame). 'Counts from a proof once in a
run' stays. The ticks that deliver nothing are unchanged.
What bounds it: only a live host (or a program of the same user that fakes
a table with a moving beat, which could already publish any frame) can hold
a reader on the neutral frame: by
publishing, by starting its loop anew, or, behind a consumer that blocks its
own streaming thread for more than a second in every call, by beating. A
host whose process is gone gets its last sign's allowance and at most two
more from gaps; a host frozen while 'starting' gets one from 'starting' in a run, and at
most two more from gaps (the 'starting' sign arms one, a first look not yet
made another). Neither placeholder
holds a camera pixel, and no host frame older than the freshness limit is
shown under any of this.
Limits: (a) a Garim that runs and runs no loop (no camera, the chosen camera
not found, reader starts blocked, set-up not done) shows the neutral frame
for 10 s from the reader's first look, then the picture, and after a wake
10 s of the neutral frame again (#1038); (b) a proof that comes late (no
Wake event; a host slow to answer; a Pause long enough for the host to stop
its loop) leaves up to
about 0.7 s of the picture before the neutral frame; (c) a camera change, a
restart of Garim or a wake that takes more than 10 s to the next frame or
'starting' shows the picture until then; (d) a reader refused the readers
table (below medium integrity) over a Garim that has not fed it shows the
picture from its open until 'starting' or frames; (e) with no Garim at a
reader's open the picture shows at once, also after a wake (macOS: after
10 s); a Garim that quits or is killed under a reader: the neutral frame for
10 s from the last frame shown (a view still held shows the last frame
again while it is fresh, up to 333 ms after the host's last publish, and
each such tick is a sign), then the picture; (f) a loop restarted within one tick gives no new
sign; (g) a consumer that blocks for more than a second in every call over a
Garim that runs and feeds nothing sees the neutral frame for as long as that
lasts. Precedent: ADR-0012 rule 1's bracket of 2026-12-27 (the macOS
extension counts from the latest of a host frame, a stream start and a
wake); the Windows virtual cameras read (OBS, akvirtualcamera, UnityCapture,
softcam) have one placeholder and no allowance.
