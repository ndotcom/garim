# What a slow loop should show, and how real-time loops are scheduled: precedents

Gathered by the macOS lane session on 2026-12-03 at the coordinator's
request, for the maintainer's decision after the blinking-output
diagnosis (`flicker-diagnosis-reading.md`). Reading only; no change is
recommended here. Every source is pinned in the two parts below; what
could not be opened or confirmed is said there.

## The two answers in short

**1. A late or missing processed frame.** Virtual-camera drivers that
keep their own frame clock re-send the LAST FRAME THEY WERE GIVEN while
the producer is alive but late, and show a placeholder only once the
producer has stopped: OBS's Windows filter (no time limit; a counter of
ten repeats, about 333 ms, only reopens the shared memory),
akvirtualcamera (no limit), Unity Capture (about 1 s, then an error
pattern), v4l2loopback with `sustain_framerate` (repeats; `timeout`
gives a placeholder after a chosen time). OBS's macOS camera extension
sends nothing while OBS is late (the reader then shows its own last
frame). OBS's own renderer, when it lags, sends the last finished
picture again. The unsafe forms are what segmentation filters do:
obs-backgroundremoval 1.5.0 applied the previous mask to the new frame
(for up to 299 frames by a setting) and passed the frame unfiltered on
errors; Jitsi Meet reuses a cached mask on new frames and writes the raw
frame when not ready, on an error or after 30 failures.
obs-backgroundremoval's current rewrite computes the mask on the same
frame and draws nothing on failure, "so that the unfiltered background
is never disclosed".
For Garim: holding the last COVERED OUTPUT frame is what the drivers do
and is the safe form; an old cover on a new frame, or the raw frame,
are ruled out by the invariants. Open for the maintainer: whether a
slow-loop hold takes on the rule ADR-0004 sets for "the last covered
frame held still" (only a frame whose covers all came from detections
in that frame), and its time limit (precedents range from 1 s to no
limit).

**2. Scheduling.** Nobody sets a priority on the camera thread. The
thread that produces the visible picture runs above default: OBS's
graphics thread is `QOS_CLASS_USER_INTERACTIVE` on macOS; Chromium runs
a "default" thread at USER_INITIATED on Apple and its compositor at
USER_INTERACTIVE (ABOVE_NORMAL on Windows); WebRTC's video queues are
ABOVE_NORMAL on Windows. Real-time scheduling and MMCSS are used for
audio only. A plain `pthread` (and so, by inference, a Rust
`std::thread`) gets `QOS_CLASS_DEFAULT`, below both of those classes:
candidate cause 1 (plain starvation). For work that must go on out of
view, projects hold an assertion: OBS disables App Nap for the whole
app in its plist and holds a display-sleep assertion while streaming,
recording or running its virtual camera; Chromium and Zed take
activities scoped to the work (`NSActivityUserInitiated…`); Apple's
header reserves `NSActivityLatencyCritical` for audio or video
recording. Apple's guide: an app is a candidate for App Nap when it is
not in front, has not recently updated a visible window, is not
audible and holds no assertion: candidate cause 2. NOT documented:
whether a status-bar app, an app running a capture session, or one
feeding a camera extension is exempt, and whether a process that is not
an app bundle is napped at all (indirect evidence says it may not be:
the hands-on runs so far were of an unbundled binary). On Windows a
minimised or fully covered window's process drops to low quality of
service by default; the documented opt-out is per thread or process.
What separates the two causes on the Mac: rows 1 and 2 of the
diagnosis (occluded against frontmost on a quiet machine), with
Activity Monitor's App Nap column and `pmset -g assertions`.

---

# Slow loop: what do virtual cameras and live video filters send when processing is late? (part 1)

Research date: 2026-12-03. Read-only precedent research for Garim (nothing in
the repository was changed, built or run). Every claim below comes from a
primary source fetched at the pinned commit or the dated page named. A claim
that is not verified is marked **UNVERIFIED**.

Categories used throughout (from the brief):

- **(i)** repeats the last fully processed output frame
- **(ii)** composites the NEW raw frame with the LAST mask or detection (stale mask on fresh pixels)
- **(iii)** passes the new frame unprocessed
- **(iv)** sends a placeholder, black or neutral frame
- **(v)** sends nothing (the consumer sees a freeze, a lower frame rate or a timeout)

Garim context (from `CLAUDE.md` invariant 1 and `.claude/rules/privacy-invariants.md`,
read-only): (iii) is forbidden outside `NoPerson` and "show as is"; (ii) can
uncover a face that moved; (i) re-sends something that was already sent covered;
today a loop late by more than 333 ms sends `Neutral` (iv).

---

## 1. OBS Studio virtual camera

Source: `obsproject/obs-studio` at commit `6b658101861d406e6e5c0e2d3c99fa094a0bfde4`
(raw URLs `https://raw.githubusercontent.com/obsproject/obs-studio/6b658101.../<path>`).

### 1a. macOS camera extension (`plugins/mac-virtualcam/src/camera-extension/OBSCameraDeviceSource.swift`)

- Two timers. The placeholder timer (lines 141-223) runs at
  `1.0 / Double(OBSCameraFrameRate)` and draws `placeholder.png` into each
  buffer, **but only while the sink has not started**: line 150
  `if self.sinkStarted { return }`.
- Once OBS's sink stream has started, `consumeBuffer` (lines 242-272) runs on a
  timer at three times the frame rate (line 282) and forwards a buffer only
  `if sampleBuffer != nil` (line 249). Nothing is re-sent when no buffer is in
  the queue. There is no "last frame" store and no timeout in the extension.
- Placeholder returns only when OBS stops the sink: `stopStreamingSink()`
  (lines 295-307) sets `sinkStarted = false`, so the placeholder timer's next tick
  draws again.
- **Result: while OBS is connected but late: (v), unbounded in time. Placeholder (iv) only after OBS stops the sink.**

### 1b. macOS legacy DAL plug-in (`plugins/mac-virtualcam/src/dal-plugin/OBSDALPlugIn.mm`, `OBSDALStream.mm`)

- While `PlugInStateReceivingFrames`, frames are queued only as they arrive
  (`receivedPixelBuffer` → `queuePixelBuffer`, OBSDALPlugIn.mm lines 196-223;
  OBSDALStream.mm 305-313; a full queue drops the new frame: `"Queue is full, bailing out"`).
- Every received frame re-arms a 5 s timer (OBSDALPlugIn.mm lines 218-220,
  comment `// Add 5 more seconds onto the timeout timer`). When it fires
  (lines 65-71): `DLog(@"No frames received for 5s, restarting connection"); [self stopStream]; [self startStream];`.
  `startStream` (lines 94-103) calls `startServingDefaultFrames`, so the
  placeholder (test card from `placeholder.png`, OBSDALStream.mm 151-207) is served.
- **Result: (v) for up to 5 s, then (iv) placeholder.**

### 1c. Windows DirectShow filter (`plugins/win-dshow/virtualcam-module/virtualcam-filter.cpp`, `plugins/win-dshow/shared-memory-queue.c`)

- The filter runs its own clock: `while (!stopped()) { ... Frame(filter_time); ... sleepto_100ns(cur_time += obs_interval); }`
  (virtualcam-filter.cpp lines 195-201). It produces a sample on every tick
  whether or not OBS wrote a new frame.
- `Frame()` (lines 205-308): if the queue state is `SHARED_QUEUE_STATE_READY`
  it calls `ShowOBSFrame`, else `ShowDefaultFrame` (the scaled placeholder,
  lines 319-324).
- `video_queue_read` (shared-memory-queue.c lines 194-218) reads the slot at
  `read_idx` whether or not it is new. So a tick with no new OBS frame **re-sends
  the last frame OBS wrote**. It counts repeats:
  ```c
  if (inc == vq->last_inc) {
      if (++vq->dup_counter == 10) {
          return false;
      }
  ```
  On `false`, `ShowOBSFrame` closes the mapping (`video_queue_close(vq); vq = nullptr;`, filter lines 310-317).
  On the next tick `Frame()` reopens it (`if (!vq) vq = video_queue_open();`).
  The new handle starts with `last_inc = 0` and `dup_counter = 0`
  (`struct video_queue vq = {0}`, lines 111-133). While OBS is running the state
  stays `READY`, because `video_queue_write` sets it on every write (line 172).
  So repeats go on. My reading: the 10-repeat counter (about 333 ms at 30 fps)
  only makes the filter close and reopen the mapping. It does not switch to the
  placeholder. **UNVERIFIED:** what the one sample on the failing tick holds. That
  tick writes nothing into the buffer `LockSampleData` returned, and that code is
  in libdshowcapture, which I did not read.
- The placeholder is sent only while the state is not `READY`: OBS never
  started, or OBS set `STOPPING` when the output stopped.
- **Result: while OBS is alive but late: (i), unbounded. (iv) only when OBS's output is stopped or not running.**

### 1d. OBS's own output when rendering lags (`libobs/obs-video.c`, `libobs/media-io/video-io.c`)

- `video_sleep` (obs-video.c lines 808-831): if the graphics thread overslept,
  `count = (int)(clamped_diff / interval_ns);`, `video->lagged_frames += count - 1;`,
  `vframe_info.count = count;`. That count goes with the frame to
  `output_video_data(video, &frame, vframe_info.count)` (line 911).
- `video_output_lock_frame` (video-io.c lines 509-545) stores `cfi->count = count`.
  The video thread (lines 196-212) then calls `video_output_cur_frame` until the
  count reaches zero (`complete = --frame_info->count == 0;`, line 169), and each
  call hands the same composited frame to every output callback with
  `timestamp += frame_time`. The virtual camera's output is one of these callbacks.
- When the outputs, not the renderer, are behind (`available_frames == 0`),
  OBS adds to the last cached frame's count instead
  (`video->cache[video->last_added].count += count; ...skipped += count;`, lines 520-524).
  The new render is dropped and the previous composite is sent again
  ("skipped frames due to encoding lag").
- Filters (including a background or face filter) run inside the render, so a
  slow filter makes the whole frame late. Outputs then get the last fully
  composited frame again.
- **Result: (i), unbounded in time; counted as "lagged" / "skipped" frames in the log.**

## 2. obs-backgroundremoval (`royshil/obs-backgroundremoval`, GPL-3.0)

`occ-ai/` and `locaal-ai/` returned nothing from the GitHub API; `royshil/` is the live repository.

### 2a. Release 1.5.0 (commit `b425e4c74ffb741cb02e660eaaaff3d03581a7bf`), `src/background-filter.cpp`

This is the architecture with "Calculate mask every X frame" and temporal smoothing.

- The frame is copied during **render**: `getRGBAFromStageSurface` writes
  `tf->inputBGRA = temp.clone();` (src/obs-utils/obs-utils.cpp line 72), and render
  calls it at the start (line 760).
- The mask is computed in `video_tick` (lines 519-700), on OBS's graphics
  thread before the next render. It uses that stored copy, so the mask always
  comes from the previous rendered frame and is applied to the current one.
  **The default (every frame) is already (ii), one frame stale.**
- Further reuse of an old mask, all (ii):
  - `maskEveryXFrames` (default 1, property range 1-300, lines 200, 278):
    `if (tf->maskEveryXFramesCount != 0 && !tf->backgroundMask.empty()) { // We are skipping processing of the mask for this frame. // Get the background mask previously generated. ; // Do nothing`
    (lines 579-586). So up to 299 frames reuse one mask (about 10 s at 30 fps).
  - Input lock busy: `std::unique_lock<std::mutex> lock(tf->inputBGRALock, std::try_to_lock); if (!lock.owns_lock()) { // No data to process return; }` (lines 549-553).
  - Image-similarity skip: `if (psnr > tf->imageSimilarityThreshold) { // The image is almost the same as the previous one. Skip processing. return; }` (lines 561-571).
  - Inference returns empty: `"Background mask is empty. This shouldn't happen. Using previous mask."` (lines 596-600).
  - Temporal smoothing blends the new mask with `lastBackgroundMask` (default factor 0.85, lines 282, 603-617).
- Before the first mask: `tf->backgroundMask = cv::Mat(imageBGRA.size(), CV_8UC1, cv::Scalar(255));`
  (lines 574-577). 255 marks background (`backgroundMask = 255 - outputImage`, line 515), so the whole frame is treated as background.
- If the mask is empty at render, the filter is disabled, or the stage surface
  fails: `obs_source_skip_video_filter(tf->source)` (lines 752-784). That passes
  the source **unfiltered**, which is (iii).
- No time bound on the reuse of an old mask.
- **Result: (ii) always (one frame), up to 299 frames by setting, unbounded under similarity skips; (iii) on error.**

### 2b. Current `main` (commit `d613ec92547e2d2dd926b06f8219d5789a3d5cc8`, 2026-12-01), a rewrite

- `MPLSPipeline::videoRender` (src/BackgroundRemoval/MediaPipeLandscapeShader/MPLSPipeline.cpp
  lines 231-282) renders the source into a texture. It then runs the
  segmentation network as GPU shader passes (`infer()`) and composites
  (`compositor_.prepare(...)`, `compositor_.draw(...)`), all in the same render
  call. Mask and pixels come from **the same frame**. A slow model makes OBS's
  render late, and OBS then repeats the last composite (1d), which is (i).
- Errors: lines 233-240 say
  `// The filter context recreates the pipeline when the target's size changes; until then, and after a failure, draw nothing rather than the unfiltered background.`.
  FilterContext.cpp lines 349-358 say
  `// Draws nothing when the parent is not shown or there is no pipeline, as live-backgroundremoval-lite does, so that the unfiltered background is never disclosed.`.
  "Nothing" here is a transparent source in the OBS scene, which is (iv).
- **Result: the project moved from (ii)+(iii) to per-frame synchronous plus (iv) on error, and states the privacy reason in its comments.**

## 3. Browser background effects

### 3a. Jitsi Meet (`jitsi/jitsi-meet` commit `5f03a9bb0edc28d5a97cc1c779281f5284f76f54`, `react/features/stream-effects/virtual-background/`)

- `pipeline/InsertableStreamsPipeline.ts`: `new window.MediaStreamTrackProcessor({ track: firstVideoTrack, maxBufferSize: 2 })` (lines 63-65).
  The loop reads one frame, `await this._processor.processFrame(frame)`, and
  writes the result (lines 159-207). Frames are processed one at a time. While
  one is being processed, the browser drops older queued frames (see 3c), so the
  output frame rate falls. Nothing is filled in: (v).
- `BackgroundFrameProcessor.ts` `processFrame` (lines 171-262):
  - CPU (TFLite) tier: `// CPU backends (TFLite) skip every Nth frame and reuse the cached mask.`.
    The stride is `inferenceStride ?? 2`. On a skipped frame,
    `maskData = this._cachedMaskData;` is composited with the **new** frame, which is (ii).
    Default: every second frame uses the previous frame's mask. GPU tiers run inference every frame.
  - When inference fails or returns nothing, the cached mask stays and is
    composited with the new frame, which is (ii). That lasts until
    `FAILURE_THRESHOLD = 30` consecutive failures (line 61; lines 295-315:
    `"Persistent inference failure ... — switching to passthrough"`, `this._isReady = false`).
  - `if (!this._isReady) { return null; }` and `if (!maskData) { return null; }`.
    The pipeline then writes the raw frame:
    `// Passthrough — write the raw frame to the generator.` (ISP lines 200-203), which is (iii).
    A thrown processing error also leaves `resultCanvas` null, so it is (iii) as well (ISP lines 179-183, 200-203).
  - Temporal EMA: `DEFAULT_TEMPORAL_BLEND_RATIO = 0.75` "toward previous blended mask" (line 14-15).
- `JitsiStreamBackgroundEffect.ts` `stopEffect` comment (lines ~268-272):
  `Keeps the V2 processor + backend alive so the next startEffect ... can process frames immediately without a re-init window in which raw camera frames would be passed through.`.
  Jitsi knows about the raw-passthrough window and narrows it, but does not close it.
- **Result: late → (v); CPU stride and failure → (ii) for 1 frame by default or up to 30 failed frames; not ready or persistent failure → (iii).**

### 3b. MediaPipe

- Tasks ImageSegmenter documentation
  (https://ai.google.dev/edge/mediapipe/solutions/vision/image_segmenter/python, "Last updated 2026-11-20"):
  LIVE_STREAM is `"Async · drops frames when busy ... Automatically drops incoming frames when busy so results stay current with low latency."`.
  The Python result callback is `def on_result(result, output_image: mp.Image, timestamp_ms: int)`.
  The callback returns the input image with its mask, so an application can
  composite each mask with the frame it came from. For web:
  `"Web tasks run synchronously—pair runningMode: "VIDEO" with requestAnimationFrame so each paint inspects only the latest camera frame (skipping intermediate frames when busy)."`.
  This is an API, not a policy. Dropping input frames is (v) at the output if the
  app draws only on results.
- Legacy Selfie Segmentation JS sample (`google-ai-edge/mediapipe` tag `v0.10.0`,
  `docs/solutions/selfie_segmentation.md` lines 217-242): the canvas is drawn
  only in `onResults`, from `results.segmentationMask` and `results.image`. Those
  are the mask and **the image it was computed on**. Between results the canvas
  keeps its last composite. If that canvas is captured as a stream, the consumer
  gets the last processed composite again, which is (i)/(v) depending on the sink.
  **UNVERIFIED** how `canvas.captureStream()` paces repeats.

### 3c. W3C mediacapture-transform (Editor's Draft dated 16 April 2026, https://w3c.github.io/mediacapture-transform/; repo head `cd21bb6ce029a24eb46205edcf02c105f3b79ca9`)

- `"When a new frame arrives to the MediaStreamTrackProcessor, if the queue has reached its maximum size, the oldest frame will be removed from the queue, and the new frame will be added to the queue. This means that for the particular case of a queue with a maximum size of 1, if there is a queued frame, it will aways be the most recent one. The UA is also free to remove any frames from the queue at any time."`.
  Discarded frames are counted in `discardedFrames`.
- The spec says nothing about what a `VideoTrackGenerator` / `MediaStreamTrackGenerator`
  sink shows when no frame is written. I searched the text for "repeat",
  "last frame" and "no frame" and found nothing. Processing that falls behind
  produces fewer frames, which is (v).

### 3d. Chromium's own camera effects

Searched `chromium/chromium` at `ad323e78063a6a68bfe6f00b396e855bee3fb5c0`
for `services/video_effects/` and `media/capture/video/video_capture_effects_processor.cc`
(404) and for directories named `*effect*` under `services/` and `media/capture/video/`
(none; `components/media_effects` holds only `media_device_info.*`). I found no
open processor to cite. Windows Studio Effects and ChromeOS camera effects run
in the OS, outside the browser; noted only.

## 4. Other virtual cameras

### 4a. akvirtualcamera / Webcamoid (`webcamoid/akvirtualcamera` commit `9cf77ae6379e5f635255f4b377478d388a46a3b2`, GPL-3.0)

- Service (`Service/src/service.cpp` lines 262-288): a listener's request waits
  up to 1 s for a new frame
  (`if (!slot.frameReady) this->m_frameAvailable.wait_for(this->m_peerMutex, std::chrono::seconds(1));`).
  It then answers with `slot.frame`, **the last frame stored**, and
  `isActive = slot.broadcaster.pid != 0`.
- DirectShow pin (`windows/dshow/BaseFilter/src/pin.cpp`): a timer drives
  `sendFrame` (line 117). It copies `m_currentFrame` into every sample while
  `m_frameReady` (lines 1160-1175). `frameReady(frame, isActive)` (lines 311-347)
  puts the broadcaster's frame there while `isActive`, and the user's default
  picture `m_testFrame` when `!isActive`. If no picture is set,
  `m_frameReady = false` and the pin sends `randomFrame()`, uniform random noise
  (lines 1176-1180, 1290-1303).
- `isActive` becomes false only when the broadcaster client is removed
  (`slot.second.broadcaster = {0, 0};`, service.cpp lines 142-144). That is a
  disconnect, not a time limit.
- **Result: broadcaster alive but late: (i), unbounded. Broadcaster gone: (iv) default picture (or noise).**

### 4b. v4l2loopback (`v4l2loopback/v4l2loopback` commit `d4af902038847294519d16e8680c5bc49c5af7f0`, GPL-2.0; the repo moved from `umlaeute/`)

- Default (no controls set): a reader's DQBUF waits in `get_capture_buffer` →
  `wait_event_interruptible(dev->read_event, can_read(dev, opener))`
  (v4l2loopback.c lines 1954-1966) until the writer writes. **(v), unbounded.**
- `sustain_framerate=1` (README lines 211-212: `"nominal device fps will be ensured by means of frame duplication when needed"`):
  `sustain_timer_clb` raises `reread_count` and wakes readers, first after 1.5
  frame periods and then every frame period (lines 2747-2780).
  `get_capture_buffer` then hands out the last written buffer again
  (`if (dev->write_position == opener->read_position) { ... pos = ... read_position + used_buffer_count - 1 ...`, lines 1975-1980).
  **(i), unbounded.**
- `timeout=<ms>` (README lines 213-214, 233-240: `"after which the loopback device will start outputting NULL frames, if the producer suddenly stopped"`):
  `timeout_timer_clb` sets `timeout_happened` and re-arms itself every timeout
  (lines ~2783-2795). The next capture copies `dev->timeout_image` into the buffer
  handed out (lines 1991-2006). That image is zeroed (`vzalloc`, line 2676) unless
  one was loaded with `v4l2loopback-ctl set-timeout-image` / `timeout_image_io`.
  **(iv) after the configured time.**
  Each write re-arms both timers (`buffer_written`, lines 1832-1856:
  `timer_delete_sync(...)` then `check_timers(dev)`).

### 4c. Unity Capture (`schellingb/UnityCapture` commit `3ed54c325e0ad71afcf4f246c07e5e17b3d7f2d2`; filter MIT)

- `Receive` (`Source/shared.inl` lines 42, 50-61) waits `RECEIVE_MAX_WAIT = 200` ms
  for a new frame. Either way it then copies the **shared buffer as it is**,
  i.e. the last frame Unity sent, and returns `RECEIVERES_OLDFRAME` if no new one came.
- `FillBuffer` (`Source/UnityCaptureFilter.cpp` lines 123-165): on OLDFRAME
  `if (++m_llFrameMissCount < m_llFrameMissMax) break;`, which keeps the repeated
  frame. Otherwise it draws an error pattern with
  `"Unity has stopped sending image data"`.
  `m_llFrameMissMax = (Timeout + RECEIVE_MAX_WAIT - 1) / RECEIVE_MAX_WAIT` (line 535).
- README: `'Timeout': ... Default is 1000 to allow stalls due to loading, etc.`.
  The stopped-sending output mode is user-chosen: black, two patterns, or green key
  (README "Output Device Configuration").
  **UNVERIFIED:** the README's claim that `Timeout = 0` keeps the image up. By the
  formula above, 0 gives `m_llFrameMissMax = 0`, which looks like it would show the
  pattern at once. I did not trace it further.
- **Result: (i) for about the timeout (default 1 s, at a reduced rate because each miss waits 200 ms), then (iv) pattern.**

### 4d. pyvirtualcam (`letmaik/pyvirtualcam` commit `54f28813bb80220a2043bd4efbc562e08495f020`)

pyvirtualcam has no stall policy of its own. It sends only when `send()` is
called, and stall behaviour is the backend's: OBS (1c), Unity Capture (4c) or
v4l2loopback (4b). README lines 41-82 name these backends.

### 4e. Camo, Snap Camera, mmhmm, Zoom, Teams

Web search ("virtual camera frozen OR last frame when app stops sending frames mmhmm OR Camo OR Snap Camera support")
found no public document from these vendors. Nothing to cite.
Consumer-side, for context only (search snippets, pages **not read**): Azure
Communication Services documents a "cameraFreeze" diagnostic for when frames stop
(https://learn.microsoft.com/en-us/azure/communication-services/resources/troubleshooting/voice-video-calling/references/ufd/camera-freeze).
A Vonage support article describes subscribers frozen on the last frame
(https://api.support.vonage.com/hc/en-us/articles/6646320705436-Publisher-Video-Freezing-on-Android-Chrome-54).
So (v) at a virtual camera usually looks to the far end like a held last frame,
and the app may flag it as a freeze.

## 5. Vendor guidance

- **Apple.** WWDC22 session 10022 "Create camera extensions with Core Media IO"
  (https://developer.apple.com/videos/play/wwdc2022/10022/): I searched the
  transcript for timer, placeholder, "no frames", repeat, "last frame", fallback,
  stops and sink. It describes sink streams (`consumeSampleBuffer`,
  `notifyScheduledOutputChanged`) and the template's moving white line at 60 fps.
  It gives **no guidance** on what a source stream should send when its producer
  stalls. The `CMIOExtensionStream.Discontinuity` documentation JSON could not be
  fetched (paths guessed under `/tutorials/data/documentation/coremediaio/...` did
  not return JSON), so its flags are not cited.
- **Microsoft.** `MEStreamTick` (https://learn.microsoft.com/en-us/windows/win32/medfound/mestreamtick):
  `"Signals that a media stream does not have data available at a specified time ... During the gap, the object should send the event about as often as it would normally produce samples. For video, send one event for each missing frame."`.
  This is the documented Media Foundation way to say "no frame here", i.e. (v)
  signalled explicitly.
  `IMFMediaStream::RequestSample` remarks: a stream that cannot fulfil a request
  `"simply releases the token object"`. Returning an error other than
  `MF_E_MEDIA_SOURCE_WRONGSTATE` is `"treat[ed] ... as fatal error and halts the session"`.
  The page `.../medfound/frame-server-custom-media-source` returned 404. No
  Microsoft guidance found on repeating the last frame or a placeholder.

---

## Table

| Project | Sent when processing / producer is late | Case | Time bound before it changes | Primary source |
| --- | --- | --- | --- | --- |
| OBS vcam, macOS camera extension | nothing; placeholder only after OBS stops the sink | (v) → (iv) on stop | none (stop event) | obs-studio@6b65810, OBSCameraDeviceSource.swift 141-307 |
| OBS vcam, macOS DAL plug-in | nothing, then reconnect and placeholder | (v) → (iv) | 5 s | OBSDALPlugIn.mm 65-71, 218-220 |
| OBS vcam, Windows DShow | last OBS frame re-read every tick; placeholder only if OBS output not READY | (i) → (iv) on stop | none (counter of 10 only reopens the mapping) | virtualcam-filter.cpp 195-317; shared-memory-queue.c 194-218 |
| OBS core (render lag) | last composited frame duplicated `count` times | (i) | none | obs-video.c 808-831, 911; video-io.c 160-181, 509-545 |
| obs-backgroundremoval 1.5.0 | previous frame's / Xth frame's mask on new frame; unfiltered on error | (ii); (iii) on error | 1 frame always; up to 299 frames by setting; unbounded with similarity skip | background-filter.cpp@b425e4c 519-617, 739-784 |
| obs-backgroundremoval main (2026-12) | mask of the same frame, synchronous; draws nothing on failure | (i) via OBS lag; (iv) on error | none | MPLSPipeline.cpp@d613ec9 231-282; FilterContext.cpp 349-358 |
| Jitsi Meet V2 | late: fewer frames; CPU stride / failure: cached mask on new frame; not ready / 30 failures: raw | (v); (ii); (iii) | stride 2 = 1 frame; 30 failed frames | InsertableStreamsPipeline.ts@5f03a9b 63-65, 159-207; BackgroundFrameProcessor.ts 61, 171-315 |
| MediaPipe Tasks LIVE_STREAM | drops input frames when busy; result carries its own input image | (v) (app-defined output) | n/a | ai.google.dev image_segmenter (2026-11-20) |
| MediaPipe legacy selfie sample | composites mask with the image it came from; canvas keeps last composite | (i)/(v) | n/a | mediapipe@v0.10.0 docs/solutions/selfie_segmentation.md 217-242 |
| W3C mediacapture-transform | oldest queued frames dropped; sink behaviour unspecified | (v) | n/a | ED 2026-04-16 |
| akvirtualcamera | last broadcast frame re-sent by timer; default picture (or noise) when broadcaster disconnects | (i) → (iv) | none (disconnect event); service waits 1 s per request | service.cpp@9cf77ae 262-288, 136-144; pin.cpp 311-347, 1160-1180 |
| v4l2loopback default | reader blocks | (v) | none | v4l2loopback.c@d4af902 1954-1966 |
| v4l2loopback `sustain_framerate` | last written buffer re-read at nominal fps | (i) | none | v4l2loopback.c 1975-1980, 2747-2780; README 211-212 |
| v4l2loopback `timeout` | zeroed frame or timeout image | (iv) | user-set ms | v4l2loopback.c 1991-2006, 2676; README 213-248 |
| Unity Capture | last frame in shared buffer re-sent; then error pattern | (i) → (iv) | Timeout, default 1000 ms | UnityCaptureFilter.cpp@3ed54c3 123-165, 535; shared.inl 42-61; README |
| pyvirtualcam | defers to backend | n/a | n/a | pyvirtualcam@54f2881 README |
| Media Foundation (docs) | `MEStreamTick` per missing frame | (v), signalled | n/a | learn.microsoft.com MEStreamTick |
| Apple CMIO (docs) | no guidance found | n/a | n/a | WWDC22 10022 transcript |

## Where they agree and disagree

- **Virtual camera drivers that own a clock repeat the last frame they were given (i)** while the producer is alive but late: OBS Windows, akvirtualcamera, Unity Capture, v4l2loopback with `sustain_framerate`. OBS core does the same at the render level. None of them repeats *processed* versus *raw* on purpose. They repeat whatever the producer last wrote, which for these producers is already the finished output.
- **They disagree on the bound.** OBS Windows and akvirtualcamera have none and switch only on an explicit stop or disconnect. Unity Capture switches after about 1 s (configurable). OBS's macOS DAL switches after 5 s. v4l2loopback leaves it to the user (`timeout`).
- **Drivers without their own clock send nothing (v)** while late: OBS macOS camera extension, v4l2loopback default, the W3C model, Jitsi's pipeline. Media Foundation documents a way to signal the gap.
- **Placeholder / neutral (iv) is used for "producer stopped or absent", not for "producer late"**, everywhere except Unity Capture after its timeout and v4l2loopback's timeout. The current obs-backgroundremoval and OBS's macOS DAL also use it on failure.
- **Stale mask on fresh pixels (ii) is common in segmentation filters**: obs-backgroundremoval 1.5.0 (always one frame, up to 299 by setting), Jitsi (CPU stride, failures up to 30 frames). Both also **pass the raw frame (iii)** when the model is not ready or keeps failing. That is background-effect logic, where an exposed background is a cosmetic failure.
- **The newest obs-backgroundremoval** moved away from this to same-frame synchronous segmentation, plus drawing nothing on failure. It gives the reason in a code comment: "so that the unfiltered background is never disclosed".

## What each choice would mean for Garim (no recommendation)

- **(i) repeat the last covered output frame.** Precedent: OBS core and OBS Windows (unbounded), akvirtualcamera (until disconnect), Unity Capture (about 1 s default), v4l2loopback `sustain_framerate` (unbounded). It would replace the blink to neutral with a short freeze, which is also what a meeting app shows by itself when frames stop (4e, consumer side). In Garim's terms the held frame would be one already sent covered. That is the same kind of frame ADR-0004's "last covered frame held still" re-sends, and it has the 60 s cap and the rule that every cover region came from a detection in that frame. Whether the slow-loop hold should inherit that rule (only frames whose covers were all fresh detections) or accept any covered output (including `Holding` frames) is a design question the precedents do not settle. None of them reasons about it.
- **Bound in time.** Precedents range from none (OBS, akvirtualcamera) through about 1 s (Unity Capture) to 5 s (OBS macOS DAL), and v4l2loopback leaves it to the user. Garim's current 333 ms is about where OBS Windows' repeat counter trips (10 ticks at 30 fps), but in OBS that counter does not end the repeats.
- **(ii) stale mask or detection on the new raw frame.** obs-backgroundremoval 1.5.0 and Jitsi do this. For Garim it would put an old cover position on new pixels, and a moving face could come out from under it. Garim's invariants rule this out, and its `Holding` state answers the same need with a predicted and enlarged cover instead. obs-backgroundremoval's own rewrite dropped the approach.
- **(iii) raw passthrough** (obs-backgroundremoval 1.5.0 on error, Jitsi when not ready or failing) is forbidden for Garim outside `NoPerson` and "show as is"; none of the drivers above do it on lateness.
- **(iv) neutral**, Garim's current behaviour on lateness, matches the drivers' "producer stopped" behaviour. Among the precedents read, only Unity Capture (after its timeout) and v4l2loopback `timeout` use it for a producer that is merely late, and both do so after a delay rather than at once.
- **(v) send nothing.** Precedent: the OBS macOS extension, the v4l2loopback default and Jitsi. The consumer would freeze on its own last frame, which is the last covered frame Garim sent. Garim does not control how long that lasts, and some apps flag it as a camera freeze (4e).

## Searches that returned nothing

- GitHub API: `occ-ai/obs-backgroundremoval`, `locaal-ai/obs-backgroundremoval` (no repo object).
- Chromium @ad323e7: `services/video_effects/*`, `media/capture/video/video_capture_effects_processor.cc` (404); `*effect*` under `services/` and `components/` (only `components/media_effects` with `media_device_info.*`).
- Microsoft Learn: `windows/win32/medfound/frame-server-custom-media-source` (404).
- Apple developer documentation JSON for `CMIOExtensionStream.Discontinuity` (not parseable / not found at guessed paths).
- Web search for Camo, Snap Camera, mmhmm stall behaviour (no vendor document).
- WWDC22 10022 transcript: terms timer, placeholder, "no frames", repeat, "last frame", fallback, stops (no guidance on stalls).

---

# Slow loop, part 2: thread priority, QoS and activity assertions (macOS, Windows)

Research only, 2026-12-03. Nothing in the repository was changed, built or run.
Question: on an overloaded Mac, Garim's inference and output threads (plain
`std::thread`, no QoS, window possibly hidden, feeding a virtual camera) went
unscheduled for more than 333 ms in bursts. Candidate causes: CPU starvation
of default-QoS threads, or App Nap / timer throttling. This note collects what
comparable projects do and what Apple and Microsoft say. It recommends no
change; the decision waits for a measurement.

Conventions: every source is pinned (commit or SDK version). "UNVERIFIED" marks
anything from memory or from a non-primary source. Line numbers are at the
pinned commit.

Pinned sources:

| Source | Pin |
| --- | --- |
| macOS SDK headers on this machine | MacOSX.sdk 27.0 (`xcrun --show-sdk-version`) |
| OBS Studio | `obsproject/obs-studio` @ `6b658101861d406e6e5c0e2d3c99fa094a0bfde4` (GPL-2.0-or-later) |
| Chromium | `chromium/chromium` @ `fe3b91fdadf7ec0020afd0fb049ac800a6cb3df0` (BSD-3-Clause); one old file at tag `61.0.3140.1` |
| WebRTC | `webrtc.googlesource.com/src` @ `793a7af88a933aa6fb57137cbe40b2fadf6ae0c7` (BSD-3-Clause) |
| FFmpeg | `FFmpeg/FFmpeg` @ `a2c031c45024609d4f28c94a5dd6cd8fd6139221` (LGPL-2.1-or-later / GPL) |
| GStreamer | `GStreamer/gstreamer` @ `f3bc493818d6886eeb32eecccb9549f02141c825` (LGPL-2.1-or-later) |
| obs-backgroundremoval | `royshil/obs-backgroundremoval` @ `d613ec92547e2d2dd926b06f8219d5789a3d5cc8` (GPL-3.0) |
| thread-priority crate | `iddm/thread-priority` @ `453ccacd6a3fd4416c572a412086a2ae30cdcc53`, v3.1.1 (MIT) |
| cpal | `RustAudio/cpal` @ `99ec27f29a5c8498d21902970a66dd5233bb1653`, v0.19.0 (Apache-2.0) |
| audio_thread_priority | `mozilla/audio_thread_priority` @ `f7823feae23ac705d09156eaa84a4deea75fa55e` (MPL-2.0) |
| Zed (gpui_apple, gpui_windows) | `zed-industries/zed` @ `a95b361b224c3066dedbe6a08a55de2807076af7` (those crates: Apache-2.0) |
| Apple Energy Efficiency Guide for Mac Apps | developer.apple.com archive, "Updated: 2016-09-13" |
| Microsoft Learn pages | as fetched 2026-12-03; "Last updated" dates quoted per page |

---

## 1. OBS Studio

**Graphics (video) thread, macOS: `QOS_CLASS_USER_INTERACTIVE`.**
`libobs/obs.c:715-723`:

```c
#ifdef __APPLE__
	pthread_attr_t attr;
	pthread_attr_init(&attr);
	pthread_attr_set_qos_class_np(&attr, QOS_CLASS_USER_INTERACTIVE, 0);
	errorcode = pthread_create(&video->video_thread, &attr, obs_graphics_thread_autorelease, obs);
#else
	errorcode = pthread_create(&video->video_thread, NULL, obs_graphics_thread, obs);
#endif
```

On Windows and Linux the graphics thread is created with no attribute and
no `SetThreadPriority` (default priority). It is the only `qos_class`
hit in the repository (GitHub code search `qos_class repo:obsproject/obs-studio`
returned only `libobs/obs.c`).

**Video output thread (`libobs/media-io/video-io.c:190`, created at :259):**
no priority or QoS; only `os_set_thread_name("video-io: video thread")`.
This is the thread that hands raw frames to outputs, the virtual camera
output among them.

**Audio threads, Windows: MMCSS "Audio".**
`libobs/media-io/audio-io.c:207-210` and
`plugins/win-wasapi/win-wasapi.cpp:1105`:
`AvSetMmThreadCharacteristics(L"Audio", &unused)`. No MMCSS for any video
thread (code search for `AvSetMmThreadCharacteristics` returned only these
two files).

**Windows `SetThreadPriority`:** only `plugins/obs-outputs/rtmp-windows.c:227`
(`THREAD_PRIORITY_ABOVE_NORMAL` on the RTMP send thread). Everything else
hit is the bundled `deps/w32-pthreads`.

**Process priority, Windows (user setting):**
`frontend/utility/platform-windows.cpp:190-207`, `SetProcessPriority()` maps
a settings string to `SetPriorityClass(... HIGH/ABOVE_NORMAL/NORMAL/BELOW_NORMAL/IDLE_PRIORITY_CLASS)`.
Default is the user's choice (Normal unless changed; UNVERIFIED default value).

**App Nap, macOS: disabled for the whole app in Info.plist.**
`frontend/cmake/macos/Info.plist.in:9-10`:
`<key>LSAppNapIsDisabled</key> <true/>`.

**`NSProcessInfo` activity, macOS: only while x264 encodes.**
`libobs/util/platform-cocoa.m:223-237`, `os_request_high_performance()`:
`[processInfo beginActivityWithOptions:NSActivityUserInitiated reason:...]`,
ended by `os_end_high_performance()`. The only caller in libobs/plugins is
`plugins/obs-x264/obs-x264.c:672` (begin at encoder create, "x264 encoding")
and `:93` (end at destroy); `obs-qsv11` also references it. On Windows the
function is a no-op (`libobs/util/platform-windows.c:816-825`).

**Sleep inhibition while active (includes the virtual camera).**
`os_inhibit_sleep_set_active()` (`platform-cocoa.m:259-283`) takes
`IOPMAssertionDeclareUserActivity(... kIOPMUserActiveLocal ...)` and
`IOPMAssertionCreateWithName(kIOPMAssertionTypeNoDisplaySleep, ...)`; on
Windows (`platform-windows.c:1166-1182`)
`SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_AWAYMODE_REQUIRED | ES_DISPLAY_REQUIRED)`.
It is reference-counted in `frontend/OBSApp.hpp:205-226`
(`IncrementSleepInhibition`/`DecrementSleepInhibition`), driven by
`OBSBasic::OnActivate`/`OnDeactivate` (`frontend/widgets/OBSBasic.hpp:694-726`),
which are called on stream start/stop, record start/stop, and virtual camera
start/stop (`frontend/widgets/OBSBasic_VirtualCam.cpp:57,74,95`), and by open
projectors (`OBSProjector.cpp:85,122`). Note: an IOKit power assertion is one
of Apple's listed App Nap exemptions (section 6), so this also keeps OBS out
of App Nap while the virtual camera runs, on top of `LSAppNapIsDisabled`.

**Camera extension (the reader-facing side), macOS:**
`plugins/mac-virtualcam/src/camera-extension/OBSCameraDeviceSource.swift:29-35`
puts its frame timers on a serial queue with `qos: .userInteractive`
targeting `.global(qos: .userInteractive)`, and uses
`DispatchSource.makeTimerSource(flags: .strict, ...)` (:141, :278).
`.strict` asks the system not to coalesce the timer.

## 2. Chromium

**Thread types** (`base/task/thread_type.h:31-50`; the header
`base/threading/platform_thread.h` includes it): `kBackground`, `kUtility`,
`kDefault`, `kPresentation` ("Suitable for user visible threads, ie.
compositing and presenting the foreground content"), `kAudioProcessing`,
`kRealtimeAudio` ("low-latency, glitch-resistant audio"). The older names
`kDisplayCritical`/`kCompositing` no longer exist at this commit.

**macOS mapping** (`base/threading/platform_thread_apple.mm:305-318`):

| ThreadType | macOS |
| --- | --- |
| kBackground | `QOS_CLASS_BACKGROUND` |
| kUtility | `QOS_CLASS_UTILITY` |
| kDefault | **`QOS_CLASS_USER_INITIATED`** (not `QOS_CLASS_DEFAULT`) |
| kPresentation, kAudioProcessing | `QOS_CLASS_USER_INTERACTIVE` |
| kRealtimeAudio | Mach `THREAD_TIME_CONSTRAINT_POLICY` (no QoS), `:259-303` |

Applied with `pthread_set_qos_class_self_np(*qos_class, 0)` (:340). So every
Chromium thread created as "default" runs at USER_INITIATED on Apple, one
class above what a plain `pthread_create` gets.

**Windows mapping** (`base/threading/platform_thread_win.cc:370-394`):
kBackground `THREAD_MODE_BACKGROUND_BEGIN`; kUtility `THREAD_PRIORITY_BELOW_NORMAL`;
kDefault `THREAD_PRIORITY_NORMAL`; kPresentation `THREAD_PRIORITY_ABOVE_NORMAL`;
kAudioProcessing `THREAD_PRIORITY_HIGHEST`; kRealtimeAudio
`THREAD_PRIORITY_TIME_CRITICAL`. EcoQoS (`:424-454`): kBackground and kUtility
get `THREAD_POWER_THROTTLING_EXECUTION_SPEED` on; all others are set with
`ControlMask = 0, StateMask = 0`, i.e. "let the system decide", **not** an
explicit HighQoS opt-out. No MMCSS in these files (grep of `AvSetMm`/`MMCSS`
in the fetched base files: nothing).

**Which threads use what:**
- Browser UI/main thread: `base::PlatformThread::SetDefaultThreadType(base::ThreadType::kPresentation)`
  (`content/browser/browser_main_loop.cc:648`).
- Viz compositor thread: `base::ThreadType::kPresentation`
  (`components/viz/service/main/viz_compositor_thread_runner_impl.cc:82`).
- Video capture on macOS: AVFoundation's sample delegate runs on
  `dispatch_queue_create("org.chromium.VideoCaptureDeviceAVFoundation.SampleDeliveryDispatchQueue", DISPATCH_QUEUE_SERIAL)`
  (`media/capture/video/apple/video_capture_device_avfoundation.mm:316-319`,
  delegate set at :477): no QoS attribute is given.
- Video capture service: `services/video_capture/video_capture_service_impl.cc:57-58`
  GPU IO runner `TaskPriority::USER_BLOCKING`; mac device monitor
  `USER_VISIBLE` (:433-434). The service itself runs in a utility process
  (`content/utility/services.cc:177,341`); I found no thread-type call for
  its main thread (searched the files above; not exhaustive).

**App Nap handling:**
- `chrome/app/app-Info.plist`: no `LSAppNapIsDisabled` or `NSAppSleepDisabled`
  (grep empty). Chrome does not opt out globally.
- Child processes: `base/process/process_mac.cc:69-91` sets the Mach
  `TASK_SUPPRESSION_POLICY` "to match the effect of App Nap"; the fields name
  what App Nap does in the kernel: `lowpri_cpu`, `timer_throttle =
  LATENCY_QOS_TIER_5`, `disk_throttle`, `suppressed_cpu`,
  `background_sockets`. Renderers are moved between `kUserBlocking`,
  `kUserVisible`, `kBestEffort` (:183-199; best-effort = suppression on).
  `SetCurrentTaskDefaultRole()` (:205ff) sets latency/throughput QoS tier 0
  "to match the default value given to App Nap enabled applications".
- Headless Chrome (a browser with no visible window) explicitly holds an
  activity "to disallow headless to be throttled as a background process":
  `headless/lib/browser/headless_platform_delegate_mac.mm:24-29, 53-57`:
  ```objc
  const NSActivityOptions kActivityOptions =
      (NSActivityUserInitiatedAllowingIdleSystemSleep |
       NSActivityLatencyCritical) &
      ~(NSActivitySuddenTerminationDisabled |
        NSActivityAutomaticTerminationDisabled);
  ```
  held for the process lifetime.
- History (tag 61.0.3140.1, `content/common/mac/app_nap_activity.mm`):
  renderers used the same option set while foreground, and had to *opt in* to
  App Nap eligibility by calling the private `__CFRunLoopSetOptionsReason`
  with the reasons macOS sends "during launch services check-in (HIToolbox)"
  and "in a dispatch_once in the NSApplication event loop". This suggests a
  process that never checks in as an application is not napped by default
  (my inference from Chromium's comment, not an Apple statement).
- `services/device/wake_lock/power_save_blocker/power_save_blocker_mac.cc:72-82`:
  wake locks map to IOKit `kIOPMAssertionTypeNoIdleSleep` /
  `kIOPMAssertionTypeNoDisplaySleep` (an IOKit assertion, which Apple lists
  as an App Nap exemption). Which of these Chrome takes during a getUserMedia
  capture: not traced (UNVERIFIED).
- What keeps a background tab's capture from throttling: in Chromium the
  capture runs in the video capture service / browser processes, not in the
  tab's renderer, so renderer backgrounding does not touch it (architecture
  inference from the files above; UNVERIFIED in detail).

## 3. WebRTC (libwebrtc)

`rtc_base/platform_thread.h:26-33`: `ThreadPriority { kLow = 1, kNormal,
kHigh, kVideo, kAudio, kRealtime }`.

- Windows (`rtc_base/platform_thread.cc:32-52`): kLow `BELOW_NORMAL`, kNormal
  `NORMAL`, kHigh and kVideo `ABOVE_NORMAL`, kAudio `HIGHEST`, kRealtime
  `TIME_CRITICAL` via `SetThreadPriority`.
- POSIX including macOS (`:53-97`): `SCHED_FIFO` with `pthread_setschedparam`,
  priorities spread from min+1 to max-1 (kNormal at the middle, kHigh/kVideo
  at top-2, kAudio top-1, kRealtime top). In Chromium builds on Linux it is a
  no-op (`:58-61`). Apple's `pthread/qos.h` (section 6) says such a call
  *permanently opts the thread out of QoS*.
- Task queues: on Apple the GCD factory maps Normal to
  `DISPATCH_QUEUE_PRIORITY_DEFAULT`, High/Audio/Video to `..._HIGH`, Low to
  `..._LOW` (`rtc_base/task_queue_gcd.cc:40-51`); stdlib/Win factories map
  High to `ThreadPriority::kRealtime` (`task_queue_stdlib.cc:38ff`,
  `task_queue_win.cc:58-70`).
- Encoder: `"VideoEncoderQueue"` at `Priority::kVideo` unless the field trial
  `WebRTC-MediaTaskQueuePriorities` is disabled, then kNormal
  (`video/video_send_stream_impl.cc:323-328`). Decoder: `"VideoDecoderQueue"`
  kVideo, else kHigh (`video/video_receive_stream2.cc:298-302`).
- Capture: no priority set in `modules/video_capture/video_capture_impl.cc`
  or `windows/sink_filter_ds.cc` (grep for `SetPriority|ThreadPriority`:
  empty); the capture thread is the OS's (DirectShow graph / AVFoundation queue).
- Inside Chrome, WebRTC's task queues come from Chromium's factory (UNVERIFIED
  detail), so Chromium's mapping in section 2 applies there.

## 4. FFmpeg and GStreamer

- FFmpeg: no priority or QoS anywhere in `libavdevice/avfoundation.m`,
  `libavdevice/dshow.c`, `dshow_pin.c`, `libavutil/thread.h`,
  `libavcodec/pthread_frame.c`, `libavfilter/pthread.c` (grep for
  `qos|SetThreadPriority|THREAD_PRIORITY|AvSetMm|sched_param|priority`: none).
  AVFoundation capture uses `dispatch_queue_create("avf_queue", NULL)`
  (`avfoundation.m:623`), no QoS attribute. GitHub code search
  `AvSetMmThreadCharacteristics repo:FFmpeg/FFmpeg`: no result.
- GStreamer: `gst/gsttask.c`, `gsttaskpool.c`, `gstsystemclock.c`: no priority
  or QoS API (grep empty). `avfvideosrc.m:521-523` creates its queues with
  `dispatch_queue_create(..., NULL)`, no QoS. Media Foundation source reader:
  none. The only priority code found is for audio ring-buffer threads:
  `gst-libs/gst/audio/gstaudioutilsprivate.c:303-306`,
  `AvSetMmThreadCharacteristics(TEXT("Pro Audio"), &taskIndex)` on Windows,
  called from `gstaudiosrc.c:200`.

## 5. Virtual-camera / filter apps and Rust

- OBS mac-virtualcam: see section 1 (camera extension's timer queue
  `.userInteractive`, strict timers; the host side's video-io thread has no
  priority; host app has `LSAppNapIsDisabled` and an IOKit assertion while
  the virtual camera runs).
- obs-backgroundremoval @ d613ec9: no thread of its own. Code search of
  `src/` for `thread|qos|priority|async` finds only a comment that
  `video_tick` "runs on the graphics thread" (`FilterContext.cpp:268-269`);
  the current version renders the model as a GPU effect
  (`MediaPipeLandscapeShader/MPLSEffect.cpp`) on OBS's graphics thread, which
  is USER_INTERACTIVE on macOS by OBS's own setting. (Older versions ran ONNX
  in the filter callback; UNVERIFIED, not re-read.)
- Rust crates (recorded only, none proposed):
  - `thread-priority` 3.1.1 (MIT): on macOS sets priority with
    `libc::pthread_setschedparam` (`src/unix.rs:586-607,637`), which per
    Apple's header opts the thread out of QoS. No `pthread_set_qos_class_self_np`
    (grep empty). Windows: `SetThreadPriority`, `SetThreadPriorityBoost`,
    `THREAD_MODE_BACKGROUND_*` (`src/windows.rs:11-12,203,307`).
  - `audio_thread_priority` (Mozilla, MPL-2.0): macOS
    `THREAD_TIME_CONSTRAINT_POLICY` via `thread_policy_set`
    (`src/rt_mach.rs:10-11,45-49`); Windows MMCSS `"Audio"`
    (`src/rt_win.rs:40,80-100`).
  - `cpal` 0.19.0 (Apache-2.0): optional `realtime` feature pulls
    `audio_thread_priority` for Windows, Linux/BSD and Android only
    (`Cargo.toml:23,115-132,137-141,221-222`); nothing for Apple, where
    Core Audio's own I/O thread is already real-time (UNVERIFIED wording).
  - Zed `gpui_apple` (Apache-2.0): `crates/gpui_apple/src/dispatcher.rs:33-46`
    maps gpui `Priority::High/Medium/Low` to GCD global queues
    High/Default/Low; `RealtimeAudio` gets a dedicated thread with Mach
    `THREAD_EXTENDED_POLICY` / precedence / time-constraint (`:106-180`,
    comment cites Chromium's `platform_thread_mac.mm`).
    `prevent_app_nap()` (`:76-81`) begins an activity with
    `NSActivityOptions::UserInitiatedAllowingIdleSystemSleep`, held as a guard
    ("Prevents App Nap-style throttling while the returned guard is held",
    `crates/gpui/src/executor.rs:111-116`); used while audio plays in calls
    (`crates/livekit_client/src/livekit_client/playback.rs:235`). Windows
    (`crates/gpui_windows/src/dispatcher.rs:108-113,157`): thread-pool
    callback priority High/Normal/Low; `THREAD_PRIORITY_TIME_CRITICAL` for
    realtime audio.
  - Alacritty, wezterm: not checked (no time-critical capture; out of scope).
  - Searches that returned nothing: `pthread_set_qos_class_self_np` in
    RustAudio/cpal and zed-industries/zed (GitHub code search).

## 6. Apple

**QoS classes, SDK header `usr/include/sys/qos.h:56-112`** (quotes):
- USER_INTERACTIVE: "Specifying this QOS class is a request to run with nearly
  all available system CPU and I/O bandwidth even under contention. This is
  not an energy-efficient QOS class to use for large tasks. The use of this
  QOS class should be limited to critical interaction with the user such as
  handling events on the main event loop, view drawing, animation, etc."
- USER_INITIATED: "requested to run at a priority below critical
  user-interactive work, but relatively higher than other work on the system.
  [...] limited to operations of short enough duration that the user is
  unlikely to switch tasks while waiting for the results."
- DEFAULT: "requested to run at a priority below critical user-interactive and
  user-initiated work, but relatively higher than utility and background
  tasks. **Threads created by pthread_create() without an attribute specifying
  a QOS class will default to QOS_CLASS_DEFAULT.** This QOS class value is not
  intended to be used as a work classification, it should only be set when
  propagating or restoring QOS class values provided by the system."
- UTILITY: "the work should be run in an energy and thermally-efficient manner."
- BACKGROUND: "requested to run at a priority below other work [...] most
  energy and thermally-efficient manner."
- The header says nothing more specific about what DEFAULT gets under
  contention than "below user-interactive and user-initiated". The Energy
  Guide (Table 10-2): "The priority level of this QoS falls between
  user-initiated and utility. Work that has no QoS information assigned is
  treated as default. The GCD global queue runs at this level."

Rust's `std::thread` calls `pthread_create` with an attribute that sets only
the stack size, so Garim's threads are QOS_CLASS_DEFAULT (inference from the
header and std's behaviour; not measured).

`pthread/qos.h:118-133` (`pthread_set_qos_class_self_np`): "Subsequent calls
to interfaces such as pthread_setschedparam() that are incompatible or in
conflict with the QOS class system will unset the QOS class [...] A thread so
modified is permanently opted-out of the QOS class system". Relevant to
WebRTC's and `thread-priority`'s macOS paths.

**`NSProcessInfo` activities, SDK `Foundation.framework/Headers/NSProcessInfo.h`:**
- Block comment `:305-333`: activities for "a long-running operation";
  "if your application requires high priority IO, you can include the
  'NSActivityLatencyCritical' flag [...] This should be reserved for
  activities like audio or video recording." "Be aware that failing to end
  these activities for an extended period of time can have significant
  negative impacts to the performance of your user's computer".
- `NSActivityUserInitiated = (0x00FFFFFFULL | NSActivityIdleSystemSleepDisabled)`,
  "A flag to indicate the app is performing a user-requested action." (`:379-382`)
- `NSActivityUserInitiatedAllowingIdleSystemSleep` = the same without the
  idle-sleep bit (`:383-384`).
- `NSActivityBackground = 0x000000FFULL`, "the app has initiated some kind of
  work, but not as the direct result of user request." (`:386-387`)
- `NSActivityLatencyCritical = 0xFF00000000ULL`, "A flag to indicate the
  activity requires the highest amount of timer and I/O precision available.
  Very few applications should need to use this constant." (`:389-392`)
- `NSActivityUserInteractive` (macOS 13+) = UserInitiated | LatencyCritical,
  "the app is responding to user interaction" (`:393-396`).

**App Nap, Energy Efficiency Guide, "Extend App Nap" (AppNap.html):**
- What it does: "Priority reduction, which reduces the process priority of
  the app so it receives a smaller share of available processor time; Timer
  throttling, which reduces the frequency with which the app's timers are
  fired; I/O throttling".
- When: "Generally, an app is a candidate for App Nap if: It isn't the
  foreground app; It hasn't recently updated content in the visible portion
  of a window; It isn't audible; It hasn't taken any IOKit power management
  or NSProcessInfo assertions; It isn't using OpenGL". "When the user brings
  the app to the foreground or when the app receives an XPC message or an
  Apple event, the app is automatically taken out of App Nap".
- How to see it: Activity Monitor's Energy pane, "App Nap" column.
- "Prioritize Work at the App Level": "If your app is doing lengthy
  user-initiated work, pass the NSActivityUserInitiated or
  NSActivityUserInitiatedAllowingIdleSystemSleep constant [...] Denoting
  user-initiated work prevents the system from deferring the operations or
  putting your app in App Nap." Check with `pmset -g assertions`.
- Kernel view (Chromium's `process_mac.cc:69-88`, section 2): suppression =
  low-priority CPU, timer throttle at latency tier 5, disk throttle,
  suppressed CPU.

**Not documented (searched, nothing primary found):**
- Whether a status-bar-only (`LSUIElement`) app, an app running an
  `AVCaptureSession`, or an app feeding a CMIO extension is exempt. Not
  documented. (Being "audible" is an exemption; camera capture is not
  listed.) A community claim says `LSUIElement`/background-only apps must set
  `NSSupportsAppNap` to be napped; UNVERIFIED, no Apple page found.
- `LSAppNapIsDisabled` (used by OBS): no Apple reference page found (tried
  the developer.apple.com JSON documentation paths for
  `bundleresources/information-property-list/lsappnapisdisabled` and the
  archived Launch Services keys page: no mention). Community reports of it
  working are mixed.
- `NSAppSleepDisabled` user default: community-only; an Apple forum thread
  (developer.apple.com/forums/thread/679178) has a user reporting that both
  it in Info.plist and an `NSActivityUserInitiatedAllowingIdleSystemSleep`
  activity made "no difference" for GCD work; Apple DTS replied only asking
  why not `NSActivityUserInitiated`. Anecdotal.
- App Nap for a process that is not an app bundle (launched from a terminal):
  not documented. Indirect evidence: Chromium 61 had to call private
  `__CFRunLoopSetOptionsReason` to make its non-app renderer processes
  eligible, mimicking the Launch Services check-in. Inference: a bare binary
  that never checks in as an application is not napped, while one that runs
  an `NSApplication` (Garim's tray app, even started from a terminal) may be.
  Test, do not assume.

## 7. Microsoft

**Priority classes and thread priority** (Scheduling Priorities; SetThreadPriority):
- "By default, the priority class of a process is NORMAL_PRIORITY_CLASS."
  "All threads are created using THREAD_PRIORITY_NORMAL."
- "A typical strategy is to use THREAD_PRIORITY_ABOVE_NORMAL or
  THREAD_PRIORITY_HIGHEST for the process's input thread [...] Background
  threads, particularly those that are processor intensive, can be set to
  THREAD_PRIORITY_BELOW_NORMAL or THREAD_PRIORITY_LOWEST".
- "Use HIGH_PRIORITY_CLASS with care." "You should almost never use
  REALTIME_PRIORITY_CLASS".
- SetThreadPriority remarks: "A thread with a base priority level above 11
  interferes with the normal operation of the operating system."
- Priority Boosts: "When a process that uses NORMAL_PRIORITY_CLASS is brought
  to the foreground, the scheduler boosts the priority class of the process
  associated with the foreground window" — i.e. a background or hidden
  window's process loses that boost.

**MMCSS** (Multimedia Class Scheduler Service, last updated 2025-07-14):
- Default tasks: "Audio, Capture, Distribution, Games, Playback, Pro Audio,
  Window Manager". Each task is a registry key with Priority, Scheduling
  Category (High/Medium/Low), Background Only, etc.
- Categories: High 23-26 ("designed for Pro Audio tasks"); Medium 16-22
  ("These threads are part of the application that is in the foreground");
  Low 8-15; 1-7 "have used their quota". MMCSS considers "Whether the
  application is in the foreground" and "How much CPU time is being
  consumed".
- `SystemResponsiveness` (default reserve 20 %) is guaranteed to low-priority tasks.
- The page does **not** say what each task is for or when to use "Capture"
  versus "Playback"; the per-task values live in the registry
  (`HKLM\...\Multimedia\SystemProfile\Tasks`). From memory, UNVERIFIED:
  Capture and Playback are Medium category; Pro Audio is High; Window
  Manager is Medium. Read on a Windows guest before relying on it.
- `AvSetMmThreadCharacteristicsW`: the name must match a task subkey; "When
  the task is completed, call the AvRevertMmThreadCharacteristics function."
- No project in this survey uses MMCSS for a video thread; all uses are audio
  ("Audio" in OBS and Mozilla's crate, "Pro Audio" in GStreamer).

**Power throttling / EcoQoS** (Quality of Service page, last updated 2025-12-09;
SetProcessInformation; SetThreadInformation):
- QoS levels by window state: "In Focus: High; Visible: Medium; Minimized, or
  Fully Occluded: Low". Low: "On battery, selects most efficient CPU frequency
  and schedules to efficient core." Medium also covers "lowering the QoS of
  the foreground application after a period of user inactivity (on battery
  only)". Audible processes are HighQoS. Threads tagged by MMCSS get Media or
  Deadline QoS.
- "If an application does not explicitly enable
  PROCESS_POWER_THROTTLING_EXECUTION_SPEED, the system will use its own
  heuristics to automatically infer a Quality of Service level."
- So yes: a minimised or occluded windowed app is throttled by default
  (Low QoS), with the effect on frequency and core choice mainly on battery.
- Opt-out: `SetThreadInformation(..., ThreadPowerThrottling, ...)` with
  `ControlMask = THREAD_POWER_THROTTLING_EXECUTION_SPEED, StateMask = 0`
  ("HighQoS // Turn EXECUTION_SPEED throttling off"), or the process
  equivalent with `ProcessPowerThrottling`.
- Timer resolution: "By default in Windows 11 if a window owning process
  becomes fully occluded, minimized, or otherwise non-visible to the end
  user, and non-audible, Windows may automatically ignore the timer
  resolution request" (SetProcessInformation remarks;
  `PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION` controls it).
- Chromium sets only EcoQoS on for background/utility and *clears the
  control* (system decides) for everything else; it does not force HighQoS.

---

## Table

| Project | Capture thread | Processing thread | Output / render thread | Activity assertion or equivalent | Primary source |
| --- | --- | --- | --- | --- | --- |
| OBS Studio | Plugin's or OS's (AVFoundation queue, DirectShow); none set | Graphics thread: macOS `USER_INTERACTIVE`; Win/Linux default | video-io thread: none; RTMP send: Win `ABOVE_NORMAL`; audio: Win MMCSS "Audio" | macOS `LSAppNapIsDisabled`; IOKit NoDisplaySleep + user-activity assertion while streaming/recording/virtual camera; `NSActivityUserInitiated` while x264 runs; Win `SetThreadExecutionState`; optional user process priority class | `libobs/obs.c:715-723`; `Info.plist.in:9`; `platform-cocoa.m:223-283`; `OBSBasic_VirtualCam.cpp:74` |
| OBS camera extension | — | — | Timer queue `.userInteractive`, strict timers | — | `OBSCameraDeviceSource.swift:29-35,141` |
| Chromium | macOS: AVFoundation serial queue, no QoS; service runners USER_BLOCKING/USER_VISIBLE | `kDefault` = macOS USER_INITIATED, Win NORMAL | Compositor/UI `kPresentation` = macOS USER_INTERACTIVE, Win ABOVE_NORMAL; audio realtime | No global opt-out; child processes moved in/out of the App Nap suppression policy; headless holds UserInitiatedAllowingIdleSystemSleep + LatencyCritical; wake locks via IOKit | `platform_thread_apple.mm:305-318`; `platform_thread_win.cc:370-454`; `viz_compositor_thread_runner_impl.cc:82`; `headless_platform_delegate_mac.mm:24-57` |
| WebRTC | OS's; none | Encoder queue `kVideo` (Win ABOVE_NORMAL; POSIX SCHED_FIFO top-2; GCD HIGH) | Decoder queue `kVideo`/`kHigh` | none | `platform_thread.cc:32-97`; `video_send_stream_impl.cc:323-328` |
| FFmpeg | `dispatch_queue_create(..., NULL)`; dshow none | none | none | none | `avfoundation.m:623` |
| GStreamer | `dispatch_queue_create(..., NULL)`; MF none | none (`GstTask` has no priority) | Audio ring buffer: Win MMCSS "Pro Audio" | none | `avfvideosrc.m:521`; `gstaudioutilsprivate.c:305` |
| obs-backgroundremoval | (OBS) | Runs on OBS graphics thread (GPU effect) | (OBS) | (OBS) | `FilterContext.cpp:268` |
| Zed / gpui | — | GCD High/Default/Low; Win thread-pool priorities | Realtime audio: Mach time-constraint; Win TIME_CRITICAL | `UserInitiatedAllowingIdleSystemSleep` activity held during call audio | `gpui_apple/src/dispatcher.rs:33-81,106-180` |
| audio_thread_priority / cpal | — | — | Audio: Mach time-constraint; Win MMCSS "Audio" | — | `rt_mach.rs:45`; `rt_win.rs:40` |

## Where they agree, where they disagree

Agree:
- Nobody sets a priority on the camera-capture thread itself; the OS or
  framework owns it (AVFoundation queue, DirectShow, MF).
- The thread that produces the picture the user sees runs above default:
  OBS's graphics thread (USER_INTERACTIVE, macOS only), Chromium's
  compositor (USER_INTERACTIVE / ABOVE_NORMAL), WebRTC's encoder/decoder
  (kVideo = ABOVE_NORMAL on Windows), the OBS camera extension's timers
  (`.userInteractive`).
- Real-time (Mach time-constraint, MMCSS, TIME_CRITICAL) is used only for
  audio. No project uses MMCSS "Capture" or "Playback" for video.
- Something that must keep running while not in front holds an assertion:
  OBS (Info.plist opt-out plus IOKit assertion while active), headless
  Chrome (activity for life), Zed (activity during call audio).

Disagree:
- macOS default: Chromium lifts every "default" thread to USER_INITIATED;
  OBS, FFmpeg, GStreamer and plain Rust leave them at DEFAULT.
- How to raise priority on macOS: QoS classes (OBS, Chromium, Zed) versus
  `pthread_setschedparam` SCHED_FIFO (WebRTC standalone, `thread-priority`),
  which Apple's header says opts the thread out of QoS permanently.
- App Nap: OBS disables it for the whole app in Info.plist (key not found in
  Apple's docs); Chrome does not, and instead holds activities only where
  needed (headless) and manages child processes itself; Zed scopes an
  activity to the work.
- Activity options: OBS `NSActivityUserInitiated` (blocks idle system
  sleep); Zed `...AllowingIdleSystemSleep`; headless Chrome adds
  `NSActivityLatencyCritical`, which Apple reserves for "audio or video
  recording" and says "very few applications should need".
- Windows QoS: Chromium clears the throttling control (system decides) for
  normal threads; Microsoft documents an explicit HighQoS opt-out; nobody in
  this survey uses the opt-out.

## What each practice would mean for Garim's three threads (no recommendation)

Garim today: capture = the system's thread (AVFoundation queue on macOS,
the Windows backend's thread); inference = `std::thread`; output =
`std::thread`; no QoS, priority or assertion anywhere.

macOS:
- Leaving things as they are (FFmpeg/GStreamer practice): inference and
  output are QOS_CLASS_DEFAULT, below USER_INITIATED and USER_INTERACTIVE
  work of every other app (a meeting app's render threads, WindowServer's
  clients). Under contention they lose; this is candidate cause 1.
- Chromium's practice (default = USER_INITIATED): both threads one class up;
  still below other apps' USER_INTERACTIVE threads.
- OBS's practice (the frame-producing thread at USER_INTERACTIVE): the output
  thread (and, if treated as the producer, the inference thread) would run
  with "nearly all available system CPU [...] even under contention"; Apple
  warns it is "not an energy-efficient QOS class to use for large tasks",
  which a continuous inference loop is.
- WebRTC / `thread-priority` practice (`pthread_setschedparam`): the thread
  leaves the QoS system for good; interaction with App Nap's priority
  reduction is not documented.
- Real-time (Mach time-constraint): used only for audio by everyone surveyed;
  it would need a period/computation budget that an inference of variable
  length does not have.
- App Nap: if the hidden-window Garim process is napped, timers are
  throttled (latency tier 5) and its priority lowered whatever thread QoS
  says; this is candidate cause 2. OBS's practice = Info.plist
  `LSAppNapIsDisabled` (undocumented) plus an IOKit assertion while the
  virtual camera runs; Zed's/Apple's documented practice = an
  `NSProcessInfo` activity held while a reader is attached
  (`UserInitiated...`; optionally `LatencyCritical`, as headless Chrome).
  Whether Garim is napped at all (tray `LSUIElement` app, `AVCaptureSession`
  running, CMIO extension reading over XPC — Apple says an XPC message wakes
  an app from App Nap) is not documented; the Activity Monitor "App Nap"
  column and `pmset -g assertions` separate the two causes (roadmap's
  hands-on row already names this test).

Windows:
- As is: both threads NORMAL in a NORMAL class process; when the window is
  minimised or occluded the process is Low QoS (efficient cores and lowest
  frequency on battery), loses the foreground boost, and on Windows 11 its
  timer-resolution request may be ignored.
- Chromium/WebRTC practice: output (and encoder-like inference) at
  `THREAD_PRIORITY_ABOVE_NORMAL`; does not change the QoS level.
- Microsoft's documented opt-out: `SetThreadInformation(ThreadPowerThrottling,
  ControlMask=EXECUTION_SPEED, StateMask=0)` on the two threads makes them
  HighQoS regardless of window state.
- MMCSS "Capture"/"Playback" on the output thread: documented for multimedia
  work, used by nobody surveyed for video; Medium category is tied to being
  "part of the application that is in the foreground", so a hidden Garim
  would fall to Low (8-15) anyway (inference from the MMCSS page).
- OBS's process-wide `SetPriorityClass` is a user setting there, not a
  default.

## Searches tried (including empty)

- GitHub code search (repo-scoped): obs-studio `os_request_high_performance`,
  `os_inhibit_sleep_set_active`, `SetThreadPriority`,
  `AvSetMmThreadCharacteristics`, `qos_class`, `NSAppSleepDisabled` (none),
  `LSAppNapIsDisabled`, `IncrementSleepInhibition`, `SetPriorityClass`;
  `dispatch_queue_attr_make_with_qos_class` (none); `userInteractive` and
  `SetProcessInformation` hit the rate limit (not retried).
- chromium/chromium `beginActivityWithOptions`, `NSActivityLatencyCritical`
  (both: only the headless file; GitHub's index of Chromium is partial).
- webrtc-sdk/webrtc `SetThreadType`, `TaskQueueFactory::Priority::kHigh`,
  `EncoderQueue`, `ThreadPriority::kHigh`: all empty (mirror not indexed);
  read googlesource directly instead.
- RustAudio/cpal and zed `pthread_set_qos_class_self_np`: empty.
  FFmpeg `AvSetMmThreadCharacteristics`: empty.
- Global `NSAppSleepDisabled`: only scripts and READMEs of unrelated projects.
- Web: "App Nap command line tool non-bundled process" and
  "LSAppNapIsDisabled Info.plist key": no Apple primary source; forum and
  wiki pages only (Apple forums thread 679178 read).
- Apple doc JSON for `LSAppNapIsDisabled`: 404 on two paths.
- Not read (per brief): FastBG, lensbar, lookfocus.
