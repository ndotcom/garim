---
status: accepted
date: 2026-12-29
decision-makers: maintainer
---
# ADR-0032: The camera is opened in a capture process that the host ends

Relates to ADR-0008 (capture behind a trait; amends its line on release), ADR-0010 (local IPC; amended), ADR-0012 (the keeper), ADR-0016 (the leak rule of the Windows backend, retired by this), ADR-0004 (Neutral).

## Context and Problem Statement
The maintainer's Windows laptop kept its camera light on with Garim's window closed to the tray and no reader (2026-12-29). The close path was read twice and releases the camera when the driver answers. When it does not, today's backend waits one second, logs "camera closed", and after ten seconds forgets the objects; an unbounded `Shutdown` can also hang with no line at all. Made visible in the guest with a build that delays the close (branch `measure/windows-close-delay`): Windows records the camera in use under garim-app from X until the process ends (4 min 5 s left alone); the tray says "Resting" over an open camera; a reopen fails `Busy` and the window blames "another app". macOS's `stopRunning` has no bound either. The laptop's own cause is not proven; other holders (the Frame Server, another program) are not excluded.
Ending the process released the camera in every case measured: Windows guest 0.3 to 1.9 s (also suspended, also with the owner parked or its objects forgotten); Mac 46 to 94 ms (also frozen inside `stopRunning`). Not measured: a thread inside a driver request that never returns; a real PC.

## Decision Drivers
- What Garim says about the camera must be what Garim knows.
- A driver that does not answer must not keep Garim's hold on the camera.
- The fix is made where the operating system guarantees it, not by a longer wait (maintainer: "정석으로 고쳐야해. 꼼수 안된다.").
- No error path reaches the raw frame; frames never reach a file.

## Considered Options
A. Longer or repeated waits in the host, leak as today: loses; a wait cannot end another thread's driver call, and the leak is the fault.
B. Wait forever for the close (OBS, mpv, ffmpeg do): loses; the light stays on and the surface lies or hangs.
C. Restart the whole host when a close does not return: ends the hold, but loses the tray, the window and every reader's feed for a camera fault, and a reader's demand would restart it at once.
D. A capture process per loop, ended at a bound (chosen). Isolation has precedent in Chromium (video capture runs out of process by default on Windows and macOS, at 77d14eb7); ending a child at a bound is general practice (Chromium and Firefox: 2 s, then terminate), applied here by Garim's own decision.
E. Ask the system who streams (`IMFSensorActivityMonitor`) and only report: says the truth, frees nothing; kept as a possible addition to D.

## Decision Outcome
D, in three layers.
1. Contract. `Capture` gains an explicit end with a typed outcome: ended, or not ended within the bound. No outcome is "dropped, so closed". Every backend and the fake camera change with the trait.
2. Keeper and surfaces. A closing phase between running and idle. "Resting" is said only when no process this Garim started holds a camera; the preview's own use has its own word; a hold that could not be ended has its own sentence and never the "another app" one. A reopen while the old process ends waits in "preparing".
3. Capture process. One per loop; a stop is its end. The host asks it to end, waits 2 s, terminates it, waits 3 s more, then says "not released" and keeps watching the handle. It is the host's own executable in a capture mode, read from the raw arguments directly after hardening and before anything else of the application. It opens no camera unless it holds what its host handed it and its own hardening succeeded. Frames cross in unnamed shared memory inherited at start, in the ring form `garim-vcam` already has (its parser fuzzed); a torn frame is dropped; a header that does not fit is an error of the stage. A failed start, a child that dies and every other fault give the neutral frame.
   Windows: a job object with kill-on-close holding only the child; if the job or the start in it fails, capture fails (neutral frame).
   macOS: the child validates its starter by the audit trailer of a Mach message against its own designated requirement before it opens the camera; a pid is never trusted. Measured on the Mac: without this, the bundle's executable started with the responsibility disclaimed streams under the application's camera grant with no prompt. The port is found by a bootstrap name (as Chromium registers one); each side accepts nothing before the other validates.
   Linux: unchanged (it detaches after 1 s today); it follows only if its close is shown to fail the same way.
ADR-0008's sentence becomes: Garim's processes have released the camera within five seconds of the stop's start, or the surfaces say that it is unreleased.
ADR-0016's rule (forget the objects after ten seconds) is retired on Windows. [2026-12-29, made exact: what is retired is the rule's CONSEQUENCE in the product: no host keeps a leaked camera and no host's open is `Busy` after one. The in-process camera still runs inside the capture process, in the spike and in the backend's tests, and its close keeps its leak branch unless the Windows design replaces it there.]

### ADR-0010 is amended
Camera frames pass between the host and the capture process the host itself started, of the same user, through shared memory that has no name, handed over at that process's start. Garim writes them to no file; the capture process's dumps and error reports are switched off, and it opens no camera if they cannot be. On macOS the two find each other by one bootstrap name in the user's session and accept nothing before each has validated the other's code signature.
Stated limits: such memory can be paged out by the system, as the host's own memory can. On Windows a program of the same user can start Garim's executable in the capture mode itself; it then receives frames while Windows' privacy list names Garim, and the running Garim's tray does not know of it. That program could already open the camera under its own name.

### A log file on Windows
Garim on Windows writes a log to `%LOCALAPPDATA%\Garim\logs`: on by default, at most three files of 1 MB, fixed words and numbers only (never a pixel, a landmark, a path under the user's folder or a name). The Version screen has a row that opens the folder. `privacy-invariants.md`, review item 2, names the place.

### The words (through fluent, in every language; reviewed with the other wording)
Preview only: "미리보기 중" / "Previewing". Closing: "카메라를 닫는 중" / "Closing the camera". Not ended: "Garim이 카메라를 놓지 못했습니다. Garim을 종료하면 풀립니다." "Resting" claims only that Garim is not using the camera.

### macOS in the same release
Yes: its close is as unbounded, and the trait changes for every backend anyway.

### Consequences
- Good: a camera fault ends with one small process; the three delay rows become acceptance rows (system's record of use ends within the bound; no `Busy` at reopen; no "Resting" while in use).
- Bad: a process start per wake. Baseline measured on the Mac at 0.0.12: reader to first real frame 0.6 to 1.1 s; window to first picture 1.0 to 1.6 s. Measured again with the child; a slowdown is reported in figures and decided by the maintainer.
- Bad: one more copy of each frame across the ring; a budget in `BUDGETS.md`.
- Bad: hand-written Mach and Security FFI in the macOS backend; `security-framework` as a dependency of `garim-capture` is asked of the maintainer with the design. [Approved 2026-12-29, as above.]
- Limit: Garim does not see the device or its light. The Frame Server or another program can keep it on; Garim then says only what it knows.
- Licence: no code is copied; Chromium is read for the idea only.

## More Information
The maintainer approved the four parts above on 2026-12-29 ("승인함", to the amendment of ADR-0010 with its stated limits, the Windows log file, the words and macOS in the same release, as they were shown to them; entered by the coordinator; wording to be reviewed by them). The plan was read by five red teams before it closed; its precedents (Chromium at 77d14eb7 and e08b9264, Firefox at d74d44d2, Sparkle at dfcf352c, Microsoft's and Apple's pages) and the measurements of 2026-12-29 (the Windows guest's delay rows; the Mac's kill, grant and validation rows) are quoted in the design, which is red-teamed before any code. `security-framework` in `garim-capture` is asked of the maintainer with that design; nothing is added before. [2026-12-29: asked and approved that day ("1. 승인"): `security-framework`, `core-foundation` and `libc` as macOS-target dependencies of `garim-capture`; all three were already workspace dependencies and in the lock through `garim-app`, so no package enters the lock: only two edges under `garim-capture`.]

## For the design (points the Windows lane raised on reading this record, 2026-12-29)
1. A termination at the 2 s bound is an ORDINARY outcome in the log and the status (ordinary closes took up to 1.7 s); "not released" is withdrawn when the handle signals later (a process object once took 3.0 s to go on a busy guest).
2. A new child waits for the old one's END. While a child of ours is unended, the "another app" sentence is unreachable: a `Busy` then is our own hold.
3. The capture mode branches before the second-start event and the one-instance lock (named, as the two that would be visible).
4. Setup and the update: the child keeps garim-app.exe mapped. Order: the host stops its loop, the child is gone, then the host exits and tells Setup; the installer tests get a case with a loop running. An installer-touching change: its own six stages, privacy-reviewer, not batched.
5. The child is created suspended, put in the job, then resumed (or the job given in the attribute list); a host that is itself in a job nests one (Windows 8 or later). [Amended 2026-12-29, below: no handle list; the child takes its handles from its host.]
6. One writer of the log file: the child's lines go to the host over its channel (on Windows that is a queue in the start's unnamed memory, not a pipe: nothing there has a name, the channel included).
7. Acceptance rows: the three delays applied on top of the fix's branch (never in the product), plus a fourth: the child suspended; the host terminates it and the system's record ends.
8. The cost per wake: measured in the guest (an upper figure) and the process start alone on a CI Windows runner; no Windows PC is asked of anyone.
9. `IMFSensorActivityMonitor` (option E) is not needed for 0.1.0.

## Amendment, 2026-12-29 (the same day; from the lanes' plans and their red teams, before any code)
Entered by the coordinator; each point makes the decision stricter or says it more exactly; wording to be reviewed by the maintainer, who approved the decision above that day.

1. **How the frame memory reaches the capture process.** "Handed over at that process's start" and "inherited at start" are replaced, per system.
   Windows: nothing in the host is ever inheritable. A handle list (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST`) needs the handles inheritable in the host for a moment, and in that moment another process start of the host with inheritance on (Setup's, the opener's, or one made by another vendor's shell extension inside the file dialog, ADR-0010's amendment of 2026-12-15) would get the frame section too. So the child is started with inheritance off, in its job; its command line names its host's process id and the handle values; it opens its host, duplicates the section, the events and the channel to itself, checks each one's kind and size, closes the right to duplicate, and keeps a handle on which it waits for its host's end. Precedent: Chromium's shared-memory switch has this form beside the inherited one (the child duplicates from its parent). What it costs, said: for that moment the child holds a right on its host that amounts to control of it; and a process id is on the command line (a wrong or recycled one yields nothing of the right kind and size and is refused; the ring's header carries a value of that start which the child must find before it writes).
   macOS: the memory is a Mach memory entry sent in the rendezvous message after the peer has been validated; it never has a name (an `shm_open` name would exist for an instant) and does not exist for a peer that was not validated. The rendezvous is bound to one start: the host writes a fresh random value as the first record on the child's private channel, the child's one accepted request must carry it, and the bootstrap name has a random part. The validation is the designated requirement AND a code-directory hash equal to the checker's own: the same build only; a bundle replaced under a running host gives the neutral frame until Garim is started again.
2. **"One per loop"** becomes: one capture process per open. A reopen (permission, device, the user's retry) ends the child and starts the next one after its END; the child has no reopen path on any system. So a retry, like a camera change, can show the neutral frame for up to the end sequence's five seconds when the old child does not end by itself.
3. **The ring** is not `garim-vcam`'s layout (that file is the contract with the camera filter, generated into its C++ header). It is the same algorithm (three slots, a sequence that is odd while a slot is written, a published index; the reader drops a torn frame) with a layout and a fuzzed parser of its own in `garim-capture`. The memory is seen as atomic words; the neutral code has no `unsafe` (measured on the reference Mac: a 720p frame in about 0.09 ms each way, level with a plain copy).
4. **The child's own end.** On the end or an error of its channel the child exits at once, with no tidy stop of the camera (the tidy stop is the call that can hang) and by a call that makes no error report. "Ask" is the host closing its end of the channel, so a host that dies asks by dying.
5. **Error reports on macOS.** Measured that day on macOS 26 with core dumps off: a crashed process's report held no heap or stack byte, but the crashed thread's general registers and a few bytes of code: tens of bytes that inside a pixel loop can be pixel bytes. The host is in that position today. With handlers that end the process at once for the crash signals, no report was written. That becomes a step of the start hardening on macOS, for the host and the child; the child opens no camera unless it succeeded. On Windows, whether a report or a dump can hold a mapped view is measured in the guest before the Windows design closes.
6. **`open` has a bound** on its wait for the child's "ready" (the camera's start returned); past it the child is ended and the open fails as a timeout.
7. **The log file** lies inside the configuration directory, in `logs` (`%LOCALAPPDATA%\garim\logs`: the same place as written above; the configuration directory's own name), and is written only by the running Garim that holds the one-instance lock; only records of Garim's own crates reach it.
8. **The first slice needs no haste, no "terminated" outcome and no ask bound**: they come with the capture process, their first user. Until then an end is: ending, ended, or not ended (for good after a leak or a panic; on Windows the owner's signal now says whether it released or forgot its objects).
9. **A stated limit.** A capture process that another process of the same user has stopped (a stop signal, a debugger) runs no thread: if its host dies meanwhile it keeps the camera until it is continued or killed (measured on the Mac: a suspended capture process kept the camera on for as long as it was suspended). While the host lives, the host's termination ends such a child.
10. **A second stated limit (2026-12-29, from the privacy reviewer's reading of the Windows design).** A thread inside a driver request that never returns keeps a capture process from ending, whoever ends it ("Not measured", above). While the host lives, the surfaces say that the camera is not released. If the host is gone too, nothing says it: the process stays until its thread returns or the system restarts. This is the state today's Garim can be in as a whole; the capture process narrows it to one small process and, while the host lives, lets Garim say so.
