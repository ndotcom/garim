// SPDX-License-Identifier: GPL-3.0-or-later
//! Development tool that replays a clip through the real pipeline and
//! prints what was sent: `Pipeline::start` with the fake capture
//! (`garim_capture::fake`, whose delivery runs the product's newest-wins
//! hand-off), the product's detector (`yunet_factory`), landmarker
//! (`landmark_factory`), mask gate (`MaskReady::new()`, under the run's mask kind) and
//! cover (`artwork::cover_factory`), the product's limits, and the fake
//! virtual camera (`garim_vcam::fake`). A feeder thread delivers each frame
//! at its recorded time on the capture clock; a reader thread reads each
//! sent frame's record from the fake camera's ring. It prints numbers and
//! fixed words only, to standard output, once the run is over: a header,
//! one row per sent frame (its index, when the reader saw it, its kind, the
//! policy and fallback it was sent under, the clip frame whose picture it
//! shows, that frame's age, the clip frame whose plan it was drawn under,
//! how many corner tags read, whether the plan asked for a stand, its
//! regions with each track's draw choice (a mask with its slot) and gate
//! verdict, and where that gate call's landmark crop came from (the
//! track's box or the face's last landmarks), why a neutral frame with no
//! fallback was sent, the scene light's value the cover drew its masks
//! with (a number the plan carried, read through `CoverInput::mask_light`),
//! whether it came after the last live frame), then
//! totals and a verdict. The crop's source is
//! recovered by order: the landmark wrapper keeps the current frame's runs
//! (their crops and whether the face was present) under the gate's lock,
//! and the gate wrapper pairs its k-th call of the frame with the frame's
//! k-th present run and compares that run's crop with the product's
//! detection crop of the track it was asked about (`plan::source_of`). The
//! crops are kept for the current frame only: the detector wrapper clears
//! them when it is given the next frame, and they are cleared again before
//! the tables are handed to the report. No pixel, no
//! landmark, no point and no box is printed, no path is printed in the
//! report, and no file is written unless `--export-dir` is given: then the
//! frames sent, numbered below the limit, and nothing else, are written
//! there; a track is a per-run counter, not an identity.
//!
//! Export (`export.rs`): `--export-dir <directory> --export-max-frames <n>`,
//! both or neither, writes the bytes of each send numbered below `<n>`, as
//! the fake camera recorded them, into `<directory>/<send as six
//! digits>.bgra` (raw BGRA, 1280x720, 3686400 bytes; wider numbers print
//! wider), and nothing else. Before the pipeline starts the directory must
//! exist, be empty (hidden entries count: a directory opened in Finder
//! holds `.DS_Store`) and lie outside any git work tree: the tool refuses a
//! `.git` entry at the directory or above and a set `GIT_DIR` or
//! `GIT_WORK_TREE` (both set inside git hooks, so a run from a hook is
//! refused); keeping it outside a work tree the tool cannot see (a
//! repository elsewhere by configuration, a bare repository) is the
//! user's, and a symlink inside a repository that points outside resolves
//! outside and is accepted, though tools that follow links would copy the
//! pictures. Not defended: the directory swapped for a link, or filled by
//! another program, after the check (a file is still created new, never
//! overwritten); a path given as a bare word (the flag forgotten) is a
//! frame path, and a path given as the value of another flag is echoed by
//! that flag's error. On Windows a drive where the path cannot be resolved
//! is refused as unreadable. Only those who can open the directory can
//! reach the files: name a directory only you can open, a new empty
//! directory under the system's temporary directory (`mktemp -d`; on
//! Windows a new folder under %TEMP%) on a local disk, not a synced folder
//! (iCloud, Dropbox), a network share or a backed-up folder, and remove it
//! when the work is done. Files can hold the camera picture unchanged
//! (nobody in view, or "show as is"). One writer thread writes; the reader
//! moves each sent frame's bytes to it through a queue of `EXPORT_QUEUE`
//! frames and never waits: a frame that finds it full is not written. The
//! first error ends all writing and nothing is removed, so this run leaves
//! at most one partial file, the highest-numbered one it wrote (a file
//! shorter than 3686400 bytes is not a frame). Nothing is synced: on a
//! network share or a failing disk an error can come after the write
//! returned and is then not seen. A directory is a whole export only
//! together with its report: a verdict that is valid and totals that say
//! 0 not written; a directory without such a report (a crash, Ctrl-C) is
//! to be deleted, whatever its files look like. An export failure makes
//! the run not valid with exit status 0: a script reads the verdict line,
//! not the status.
//!
//! With `--frames`, a frame section follows the rows (`frames.rs`): one
//! line per clip frame from `--start-at`, each starting with `f` and a
//! tab, saying when the feeder delivered it and how late, whether `detect`
//! returned on it (and how many detections: a count, never a box), errored
//! or panicked, which cover call's plan was for it and that call's first
//! send. Without `--frames`, every line that does not start with `#` is a
//! sent row. A `# frame totals:` line is always printed: it partitions the
//! delivered frames by how far each got, with the capture pool's drops;
//! the verdict also fails a run whose detect calls were not recorded or
//! recorded twice, a frame with two cover calls, a cover call that names
//! no frame, or frame totals that do not add up. To record this the
//! detector wrapper makes four atomic writes per call (the current index,
//! the frame's landmark run count, entered, the outcome) and bumps two
//! counters, into a table made before the run, and takes the gate's lock
//! once to clear the landmark runs kept for the frame before.
//!
//! Slowed stages (`delay.rs`): `--detect-delay`, `--landmark-delay` and
//! `--cover-delay`, each with an optional `--*-jitter`, in whole
//! milliseconds. A delay is slept in the stage's wrapper before the real
//! call, after the frame is marked entered, so the pipeline gets the
//! result late as from a slower model: `<delay> + 0..<jitter> ms` per call,
//! `<jitter>` included (every landmark run: two targets sleep twice), the
//! jitter drawn from
//! SplitMix64 keyed by stage, clip frame and run of that frame under
//! `--seed` (default 0), so a frame's jitter does not depend on which
//! frames ran before it. The header prints the delays asked, the seed and
//! the generator; the totals print what each stage really slept (min,
//! mean, max). The capture fake has one slot: a frame held through a delay
//! makes the pool drop the frames that arrive meanwhile (`dropped at the
//! capture pool`), as a slow model does in the product, and the load check
//! counts them among the frames that never reached the detector. A cover
//! delay makes a frame late against its plan's age limit (the output limit
//! for a stand or freeze plan, one second otherwise: `age_limit` in
//! `pipeline/output.rs`); the cover runs on the output thread, which sends
//! nothing again while it sleeps. The feeder's last wait grows by twice
//! the longest delays one frame can sleep, so no call is still asleep at
//! the stop in a run that keeps up; one that is reads as a panic in the
//! counts and on its frame line (the panic counts include calls that had
//! not returned at the stop; a call shorter than the stop's own wait for
//! the inference thread returns before the counts are read). When any
//! delay was asked, a `# note:` line gives how many detect calls and
//! landmark runs had not returned, which the counts cannot tell apart
//! from panics. Without a delay asked the rows and frame lines are as
//! without these flags.
//!
//! Injected faults (`fault.rs`): `--detect-error-at`, `--detect-panic-at`,
//! `--landmark-error-at`, `--landmark-panic-at` and `--cover-error-at`, each
//! a comma-separated list of clip frame numbers; an entry of the two
//! detect and landmark error flags may end in `:restart` (default
//! `:retry`). A detect or landmark fault is returned in place of the real
//! call with the product's own error value (stage `Detect` or `Pose`;
//! `Retry` as for a failed run, `Restart` as once the model is broken),
//! after the frame is marked entered, so it goes through the same counts as
//! a real one; a landmark fault fails the first landmark run of its frame.
//! A cover fault is the real cover's own refusal of an output of another
//! size: the wrapper hands it a 1x1 view over the first four bytes of the
//! output, which it refuses before writing, marking itself so that no later
//! stand uses a frame kept before the refusal, as a failed draw does; a
//! failure in the middle of a draw is not imitated. A cover that does not
//! refuse is counted (`refusals failed`) and makes the run not valid. Each
//! fault fires once; one asked on a frame that never reached its stage is
//! listed as asked, not delivered. Each injected panic prints the panic
//! hook's line on standard error. After an injected detect restart the
//! detector waits a capture timeout before it is rebuilt, and after a
//! panic in either stage the detector is rebuilt with a model load; frames
//! meanwhile count in the load check as never reaching the detector. After
//! an injected landmark restart only the landmark stage waits: its frames
//! are still detected and are covered without landmarks. A call that fired
//! a fault slept no delay.
//! An injected fault does not make a run not valid by itself; a run whose
//! every landmark run failed on purpose gets a `# note:` where the gate
//! never asked would otherwise make it not valid. The header's `# faults
//! asked:` line and the totals' `# faults:` line are printed always; the
//! fault caveats, the frame lines' last column `faults` and the count of
//! injected failures in the landmark warning only when a fault flag was
//! given. An injected `:restart` is not fatal: the exit status stays 0.
//!
//! The totals always print a `# capture timeouts:` line after the
//! `# status:` line: the pipeline's count (`Status::capture_timeouts`)
//! from the status copy taken after the stop, and how many of them came
//! after the feeder's last delivery, read once from the status after its
//! delivery loop and before its end wait (`no frame delivered` when it
//! delivered none). Those after the last delivery come from the end wait,
//! with the capture still open, and those before the first from the start,
//! not from the clip; the first counted after may have ended just before
//! the read. A capture timeout makes the policy drop the hold and every
//! face's mask state, and a frame with no face detected or held plans
//! neutral for one grace period from the next processed frame.
//!
//! Why a neutral frame with no fallback was sent is the pipeline's own
//! word (`Status::neutral_cause`), printed in the row's `cause` column,
//! before `trailing`, and explained in the header's legend. The reader,
//! right after it sees a send and takes its time, copies the status, and
//! copies it again with a yield between while the copy has not counted
//! that send, at most `CAUSE_TRIES` times more (`copy_for_row`); the word
//! is printed only when that copy names that very send (`cause_for`), and
//! `-` otherwise: exact or absent, never guessed. A `# neutral causes:`
//! line after `# capture timeouts:` gives the final status's count of each
//! cause, how many of the bare neutral rows read were named, the extra
//! status copies (`cause waits`) and how many rows were named
//! `capture-timeout` (`capture-timeout rows named`). With `--frames`, each
//! of those rows also gets a `t` line (`t`, a tab, the row's `seen_ms`)
//! after the frame lines, in row order.
//!
//! The totals always print a `# stands:` line after the frame totals and
//! before the warnings, the notes and the load check (`stands.rs`), then
//! one `# stand:` line per stand that sent a kept frame: consecutive
//! stood rows that show one kept frame (grouped by the kept frame alone,
//! since the policy moves a stand's `not_before` on almost every frame),
//! skipping `again` and `lost` rows; any other row ends it. Each line gives
//! its sends, its duration by `seen_ms`, the kept frame, its rows, the faces
//! the stand is about in its first and last plan, the stand request's
//! `not_before` on its first and last row (ms since the run's start on the
//! capture clock, `<0` before it, `-` for a plan without a request), the
//! last live row before it whose plan asked no stand, with its frame's
//! capture time, and the row after it (its kind, policy, stand flag and
//! plans), from which why it ended is read, not proven. The cover wrapper
//! keeps each plan's stand request (`Copy`) in the record it already
//! writes. The `# stands:` line also counts the `?` rows whose plan asked
//! a stand (each ends a stand's line); a stand drawn throughout has no line,
//! and its rows are counted on the `# plans:` line (`stand asked and drawn
//! live`).
//!
//! A held or stood row whose shown frame had no row of its own sent (its
//! own compose drawn covered and refused as late, or never made) is
//! counted on the `# plans:` line, with no verdict: the output may hold a
//! frame it drew and did not send.
//!
//! Which capture frame a sent frame shows is read from a tag: the clip
//! frame's index, written into the three pixels at each of the four corners
//! of each frame before it is delivered (`tag.rs`), read back only under
//! the policies that keep the camera picture; one readable corner is
//! enough, and corners that disagree read `?`. Which cover call drew it is
//! read from a mark: the example wraps the product's cover, the detector
//! and the gate (`MarkingCover`, `SeeingDetector`, `ReplayGate`), records
//! each cover call's plan in a table made before the run (`plan.rs`), and
//! writes the call's number into pixels 3 to 5 of the first row after the
//! real cover drew. A row is joined to its call by that mark, so the frame
//! its plan was for (`planned`) and whether it stood (it shows another
//! frame than `planned`) are exact for composed rows, unless all four
//! corners are covered. The mark changes output pixels only, in frames that
//! go to the fake camera and the preview, which nothing reads here.
//!
//! The tool runs the product's default settings, with `--face-lost` mapped
//! through the product's own `UserSettings::pipeline`: the Mask style, under
//! which the health-mask hold (`RenderSettings::mask_hold`) is on. The tool
//! sets the hold on in its own settings as well, so a change of the
//! product's default style does not silently turn the measured hold off.
//!
//! It passes `landmark_factory`, not the product's
//! `landmark_factory_or_none`: a landmark model that cannot be loaded must
//! stop the tool before the run (both factories are called once as a
//! check), not become a run in which the hold never engages.
//!
//! Run it with `--release`: a debug build's cover and conversion are many
//! times slower, so its drops and late frames are the debug build's (the
//! header says which build ran, and warns of a debug one).
//!
//! Frames: one file per frame, raw BGRA, stride 4 x width, at the
//! pipeline's size, 1280x720, as `garim-vision`'s `gate_dump` reads them;
//! the capture crops and never scales, so scale the clip first. From a
//! clip with ffmpeg:
//!
//! ```text
//! mkdir frames
//! ffmpeg -i clip.mov -vf scale=1280:720 -pix_fmt bgra -f image2 \
//!     -c:v rawvideo frames/%06d.bgra
//! ffprobe -v error -select_streams v:0 -show_entries frame=pts_time \
//!     -of csv=p=0 clip.mov > times.txt
//! ls frames/*.bgra > list.txt
//! ```
//!
//! The times file must be strictly increasing, one time in seconds per
//! frame; a clip whose timestamps do not start at 0 is fine. Clips of real
//! people stay outside the repository and are passed by path.
//!
//! Lockstep (`lockstep.rs`, `--lockstep`): the pipeline is started with a
//! clock the tool drives, the lockstep limits (the product's capture
//! timeout, an output limit of one hour) and a long wait for a frame, so
//! no real-time timer of the loop fires between two frames. Each frame is
//! stamped with an hour plus its recorded offset, the clock set to the same
//! value before the delivery, and the next frame is delivered only once the
//! reader has finished the row of this one, or a wrapper of the detector,
//! the landmarker, the gate or the cover saw a panic (each finishes the
//! frame without a row). A panic anywhere else on the inference thread (the
//! tracker, the policy, the follower) finishes nothing and shows as a stall
//! at the guard. Every wait is bounded by a 60 s guard; a stall, or a frame
//! the capture pool dropped, ends the run as not valid with exit status 5.
//! The run ends by asking the pipeline to stop, closing the capture and
//! stopping it. Rows' times are on the tool's clock; lateness and the load
//! check print `-` or "not applicable". The paced mode (without
//! `--lockstep`) starts through `Pipeline::start` with the product's
//! limits and the capture clock; nothing in this paragraph applies to it.
//!
//! The person matte (`matte.rs`, `--matte` with `--matte-every`,
//! `--matte-thread` and `--composite blur`): a segmentation model run
//! through `garim_vision::hooks::MatteRunner` inside the real pipeline, to
//! measure what it costs the face cover and what a background composite
//! costs the output thread. The model's bytes are read once before the
//! run, with no path printed; nothing of the matte reaches the product's
//! policy or cover, and a failure of it is counted, never a neutral frame.
//! The composite changes the frames sent, so it cannot be exported. Without
//! these flags the report is as before them.
//!
//! The caller exports `ORT_DISABLE_TELEMETRY=1 ORT_RUNNING_UNIT_TESTS=1`
//! (`.cargo/config.toml` sets them for `cargo run`); this tool sets no
//! environment variable, and the runtime refuses to load without them.
//!
//! Exit status: 0 done; 1 standard output could not be written; 2 usage or
//! set-up (arguments, a frame list, the times, a frame file, the runtime,
//! a model, the artwork or the pipeline's start); 5 a stage stopped the run
//! (a fatal error of the inference or the output side seen during it, or a
//! lockstep run that stalled or lost a frame).

mod args;
mod delay;
mod export;
mod fault;
mod frames;
// MEASURING BRANCH, never merged: the Blur backdrop's halo.
mod halo;
mod lockstep;
mod matte;
mod plan;
mod rows;
mod stands;
mod tag;

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read as _, Write};
use std::num::NonZeroU8;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use garim_app::artwork::{self, BundledArtwork};
use garim_app::install::{LANDMARKS_SHA256, MULTICLASS_SHA256, SEGMENTER_SHA256, YUNET_SHA256};
use garim_app::pipeline::{
    AnySegmenter, BackgroundState, Detect, DetectorSource, InferenceState, LandmarkSource,
    Landmarks, Limits, MaskGate, MaskReady, MulticlassSource, NeutralCause, Pipeline, Preparing,
    Preview, Readiness, Segment, SegmenterChoice, SegmenterSide, SegmenterSource, Settings, Status,
    StatusHandle, Timing, landmark_factory, landscape_factory, multiclass_preparation,
    segmenter_factory_or_none, yunet_factory,
};
use garim_app::settings::{FaceLost, UserSettings};
use garim_capture::fake::{FakeCamera as CaptureCamera, FakeCapture, open_fake};
use garim_capture::{ColourRange, Plane, SourcePicture, SourcePlanes, capture_now};
use garim_core::{
    CaptureTime, Cover, CoverInput, FaceLostSetting, FaceTrack, Frame, FrameMut, FrameSize,
    MESH_POINTS, MeshPoint, PixelFormat, PolicyConfig, Recovery, StageError,
};
use garim_vcam::fake::{FakeCamera as VirtualCamera, Sent, SentObserver};
use garim_vision::{Detection, DetectionRule, LandmarkCrop, SegmenterKind};

use args::{HEIGHT, Mode, Options, WIDTH};
use delay::{Delayer, Delays, Pause, Slept, SleptByStage};
use export::{ExportResult, ExportSeen, Exporter, Finished, Offered, Writer, WriterEnd};
use fault::{Fault, FaultPlan, FaultReport, Faults};
use frames::{FrameCounts, FrameFacts};
use garim_app::pipeline::Clock;
use garim_render::{MaskKind, RenderSettings};
use lockstep::{OnPanic, Signals};
use plan::{Calls, Composes, Crops, DetectTable, Detected, Detects, Runs, Verdicts};
use rows::{Copies, Counts, Feed, Header, Plans, Read, Record, Totals, error_words};

const USAGE: &str = "usage: replay_measure --onnxruntime <absolute path> --model <YuNet .onnx>
         --landmarks <face landmarks .onnx> --size 1280x720
         (--fps <f64> | --times <file, one time in seconds per frame>)
         (<frame path>... | --list <file, one frame path per line>)
         [--start-at <clip frame index>] [--face-lost blur|freeze|cover|show]
         [--mask-kind dental|three-panel]
         [--frames] [--detect-delay <ms>] [--detect-jitter <ms>]
         [--landmark-delay <ms>] [--landmark-jitter <ms>]
         [--cover-delay <ms>] [--cover-jitter <ms>] [--seed <u64>]
         [--detect-error-at <frames>] [--detect-panic-at <frames>]
         [--landmark-error-at <frames>] [--landmark-panic-at <frames>]
         [--cover-error-at <frames>]
         [--export-dir <empty directory> --export-max-frames <n>] [--lockstep]
         [--matte <segmenter .onnx> [--matte-every <n>] [--matte-thread inference|own] [--composite blur]]
         [--segmenter-kind landscape|multiclass (with --matte)]
         [--background blur|image --segmenter <selfie_segmenter_landscape .onnx>
          [--multiclass <selfie_multiclass_256x256 .onnx>]]
Frames are raw BGRA, 1280x720, stride 4 x width. Run with --release.
--background runs the product's background effect (blur, or image: the
bundled picture) with the product's segmenter factory over the model
given, checked against the bundled model's digest. The model is built
twice: once by a check before the run, and again by the pipeline when the
effect first runs. It is refused with a --matte flag and with --lockstep.
--multiclass (with --background and --segmenter; for macOS) runs the
product's switch: the run starts on the landscape model and switches to
the multiclass model once the product's own preparation of it (its digest
checked, then a CoreML session, built on a thread of its own) is ready,
as the product does. Each opening of the effect prepares once, and a
preparation is made again after a failure of the multiclass model, so
the count can be above one within one opening; a clip is one opening
unless the effect is switched off and on. A missing file
stops the tool. QUIT GARIM FIRST: the run uses and sweeps Garim's own
CoreML cache directory (on macOS ~/Library/Caches/me.netwalk.garim/coreml/),
so the tool refuses the option while Garim runs, and HOLDS GARIM'S
ONE-INSTANCE LOCK UNTIL IT EXITS (a preparation still building when the
clip ends is left to end by itself as the process exits): Garim cannot be
started meanwhile, and a
run that is stuck blocks Garim's start: end it. Start such a run under a
time bound and check afterwards that nothing is left running. Do not
start the tool while Garim is restarting itself (after an update or a
repair): a tool started in that moment takes the lock and the new Garim
does not come up. Taking the lock as Garim does, the tool may create
Garim's configuration directory and its lock file if they do not exist.
The preparation is warm when the cache entry of this build exists, and
otherwise spends its first seconds compiling the model. The end lines say
which model the run ended on (multiclass: the choice still allows it and
it drew; landscape (not switched): it never drew, so the preparation did
not return in the run or its model never ran, and the preparations line
tells the two apart (0: none returned; 1 or more: one returned and the
model never drew); landscape (fell back): it
failed and the run gave it up), and how many preparations returned, with
the first one's time after the run's first delivered frame.
How the run differs from the product: frames come
from disk as BGRA; the sink is the tool's own and never blocks; no window
draws on the GPU; no virtual camera and no reader; the preview is on.
After the verdict it adds
  # background: <state at the end>
  # sends with a matte available: <count> of <known> read exactly
  # effect frames: <n>; with a matte: landscape <n>, multiclass <n>; without: <n>
  # matte gaps: <n>; matte ages: [<8 counts>]
  # matte runs: landscape [<6 counts>], multiclass [<6 counts>]
  # (counted at this run's pace: frames from disk and a sink that never blocks; ...)
  # segmenter kind at the end: multiclass | landscape (not switched) | landscape (fell back)   (with --multiclass)
  # multiclass preparations: <n>[ (first ready after <ms> ms)]   (with --multiclass)
  # first send with a matte available: <send|none>
  # segmenter runs: <count>[, median <ms> ms, max <ms> ms]   (without --multiclass)
  # segmenter runs, landscape: <count>[, median <ms> ms, max <ms> ms]   (with --multiclass)
  # segmenter runs, multiclass: <count>[, median <ms> ms, max <ms> ms]   (with --multiclass)
matte gaps counts the runs of effect frames without a matte that follow
a frame with one, each run once.
matte ages counts the effect frames with a matte by how many frames
older their matte was, 0 to 6, and in the last cell a matte of the frame
before captured 200 ms or more before it (or after it).
matte runs counts the segmenter's runs in the pipeline by model and by
time: under 20, 33, 50, 66 and 90 ms, and 90 ms or more.
A send is known when the reader's status copy was exactly its own (the
rule of <cover_blurred>); a frame sent again and a lost row are not
known. Sends are numbered from 0, the neutral frame sent at start-up, so
send n is the n-th after it. The runs are those of the segmenter's own
call, at most one per replayed frame; with --multiclass they are counted
by the model that ran: the landscape model's while a preparation runs,
the multiclass model's after the switch.
--matte runs a person-segmentation model (one input 256x144 RGB, one
channel out) through garim-vision's test hook inside the real pipeline,
on the CPU provider; --segmenter-kind multiclass runs the multiclass model
instead (one input 256x256 RGB in [-1, 1], six channels out, reduced to
one person weight), with its input, matte and blend sized for it
(default landscape);
to measure what it costs the face cover; nothing of it reaches the
product's policy or cover. --matte-every counts the detect calls that
reached the real detector and returned, a failed one included (it is
not segmented): the segmenter runs on calls 0, n, 2n, ... (default 1).
--matte-thread
inference (the default) runs it in the detector's wrapper on the
inference thread; own runs it on the tool's replay-matte thread, raised
as the inference thread, and the downscale runs on the detector thread
(an assumption of this measurement). --composite blur blends a
whole-frame strong blur under the drawn frame by the matte: the
composite is drawn after the cover, the reverse of the feature's order,
no picture is judged for looks, and its time is an upper estimate.
--matte-thread own is refused with --lockstep, and --composite is
refused with an export flag. With --matte each row gains
  <matte> <matte_age_frames> <matte_age_ms> <segment_ms> <hand-over_ms>
and with --composite blur also
  <composite> <composite_ms>
after <trailing>; the header's legend says what each holds. A run with a
WARNING about the matte or the composite is thrown out.
--lockstep stamps each frame with its recorded time on a clock the tool
drives and delivers the next one only once the row of the one before was
read: it measures the rule on every frame, what the product decides on a
machine that never falls behind, whatever the machine's load. It cannot
measure late or dropped pairs, frames sent again, the output limit's and
the hold bound's frames, the tail after the last frame, capture timeouts
for gaps in the clip, frames per second or the load check. A paced run
(without the flag) measures what a given machine does. A lockstep run that
waits 60 s for a frame prints lockstep stalled at clip frame <n> on
standard error, is not valid and exits with status 5.
--export-dir writes each send numbered below --export-max-frames, as sent,
into <directory>/<send as six digits>.bgra (raw BGRA, 1280x720). The
directory must exist, be empty and lie outside any git work tree: the tool
refuses a .git entry at the directory or above and a set GIT_DIR or
GIT_WORK_TREE; keeping it outside a work tree the tool cannot see (a
repository elsewhere by configuration, a bare repository) is yours. Only
those who can open the directory can reach the files: name a directory
only you can open, a new empty directory under the system's temporary
directory (mktemp -d; on Windows a new folder under %TEMP%) on a local
disk, not a synced folder, a network share or a backed-up folder, and
remove it when the work is done. A directory is a whole export only
together with its report: a verdict that is valid and totals that say 0
not written; a directory without such a report is to be deleted, whatever
its files look like. A script reads the verdict line, not the exit status.
<frames> is a comma-separated list of clip frame numbers, each once, from
--start-at to the clip's end; an entry of --detect-error-at or
--landmark-error-at may be <frame>:restart (default <frame>:retry). A
detect or landmark fault is returned in place of the real call, with the
product's own error value; a landmark fault fails the first landmark run
of its frame; a cover fault is the real cover's own refusal of an output
of another size (a failure in the middle of a draw is not imitated). Each
fault fires once, on the first call that reaches its stage on that frame;
one asked on a frame that never reached its stage is listed as asked, not
delivered. Each injected panic prints the panic hook's line on standard
error. After an injected detect restart the detector waits a capture
timeout before it is rebuilt, and after a panic in either stage the
detector is rebuilt with a model load; frames meanwhile count in the load
check as never reaching the detector. After an injected landmark restart
only the landmark stage waits: its frames are still detected and are
covered without landmarks. A call that fired a fault slept no delay.
A delay is slept in the stage's wrapper before the real call, after the
frame is marked entered: <delay> + 0..<jitter> ms per call, whole ms, a
jitter of at most 10000; every landmark run sleeps. The jitter is drawn
from splitmix64 keyed by stage, clip frame and run under --seed (default
0). The capture fake has one slot: a frame held through a delay makes the
pool drop the frames that arrive meanwhile (dropped at the capture pool),
counted by the load check among the frames that never reached the
detector. A cover delay makes a frame late against its plan's age limit
(the output limit for a stand or freeze plan, one second otherwise); the
output thread sends nothing again while the cover sleeps. The feeder's
last wait grows by twice the longest delays a frame can sleep; the panic
counts include calls that had not returned at the stop.
Header lines start with #. One line per sent frame, tab-separated:
  <send> <seen ms> <kind> <policy> <fallback> <tag> <age ms>
  <planned> <corners> <stand> <regions> <plans> <cause> <cover_blurred>
  <cover_unmasked> <mask_light> <trailing|->
<kind> is live, stood, again, kept, whole, neutral, lost or ?;
<cause> is why a neutral frame with no fallback was sent, as the
pipeline's status named that very frame (the header's legend), - where
the reader's status copy did not name it, and on every other row;
<cover_blurred> is blurred when the cover drew a mask region of the frame
as its blur, no when it did not, - where the reader's status copy was not
exactly that row's, on a lost row and on a frame sent again;
<cover_unmasked> is unmasked when the cover left a face of the frame
without its mask or blur (the health-mask style after the hold's first
mask; also a standing picture kept with such a face), no when it did
not, - on a lost row, when the frame was sent again, or when the row's
status copy is not exact. It counts only a face the cover had a region
for: a face shown under \"show as is\", or one for which no region was
planned, is not counted. In --lockstep the unknown count must be 0;
otherwise the count is incomplete and the run is not used. In
--lockstep, seconds are the sum, over the unmasked rows, of the gap
from the row's own clip frame (row n is the clip's frame n-1; row 0 is
the start-up row and belongs to no frame) to the next frame in the
times file; rows x frame period only for a clip of constant rate. In a
paced run a frame sent again prints - though the face may still show,
so the count is a lower bound there;
<mask_light> is the scene light's value the cover drew the frame's masks
with, four decimals (0 where the plan drew no mask by a pose), - for a
send no cover call made, ? where the call cannot be told;
<tag> is the clip frame shown (read from four corner tags), - where the
policy keeps no camera picture, ? where it cannot be read; <planned> is
the clip frame whose plan the cover drew (joined by the mark the example
writes into each composed frame), - for a send no cover call made, ?
where it cannot be told; <corners> is how many corner tags read; <stand>
is 1 when the plan asked for a stand; <plans> lists each region as
<track|->:<mask1|mask2|blur|style>[:ready|:keep|:uncovered|:no][:detection|:tracked],
+<n> beyond four. The verdict is the product's gate's: ready a mask may
be put on, keep it may only stay, uncovered the mask's nose-and-mouth
test refused a face mask_ready alone would have kept, no mask_ready
refused it. mask1 and mask2 are the mask slot the region holds, a
seat given and freed by the policy (for example a loss past grace, a
track that ends, a face that leaves trust under a live plan, a mask a
stand plan never sent, every neutral cause, a capture timeout, a new
generation, a restart); the word mask alone is not printed;
detection: the landmark run's crop was made from the track's box;
tracked: from the face's landmarks in the last frame it was followed;
printed only where the gate was asked, by pairing the frame's present
landmark runs with its gate calls in order. Both are printed with no
flag.
With --frames, one line per clip frame from --start-at follows the rows,
tab-separated, starting with f:
  f <frame> <delivered ms|-> <late ms|-> <detected> <detections|->
  <composed|-|?> <sent|-|<send>!> [<faults>]
<detected> is 1 (detect returned), 0 (never put to the detector), err or
panic; <composed> is the cover call whose plan was for the frame; <sent>
is that call's first send, ! when it was refilled neutral; <faults>, only
when a fault flag was given, lists the injected faults that fired on the
frame (detect-error, detect-panic, landmark-error, landmark-panic,
cover-error), - for none. Then one line per row named capture-timeout:
  t <seen ms>
Without --frames every line not starting with # is a row.
Totals and the verdict follow, as # lines. The # capture timeouts: line
gives the pipeline's count and how many came after the last delivery
(from the tool's end wait, not from the clip). The # neutral causes:
line gives the count of each cause, the bare neutral rows named, the
extra status copies and the capture-timeout rows named. Before the load check,
# stands: <count>, stand rows whose kept frame did not read <n>, then
per stand that sent a kept frame (consecutive stood
rows on one kept frame; again and lost rows skipped, any other row ends it):
  # stand: sends <a>-<b>, <ms> ms, kept frame <k>, rows <n>,
  faces <f>..<l>, not before <first>..<last> ms, after send <p> at <ms>;
  then send <c>: <kind> <policy> stand <0|1|-> <plans>
(or then end of run; after send - when no live row came before). The
row after a stand is evidence of why it ended, not proof.";

/// The product's two limits, as `LIMITS` in `crates/garim-app/src/source.rs`
/// sets them (private there, and marked provisional): a change there is
/// made here too, or the replay measures another loop.
const LIMITS: Limits = Limits {
    capture_timeout: Duration::from_millis(167),
    output_limit: Duration::from_millis(333),
};

/// Sent frames the fake camera keeps for the reader: 3.69 MB each at
/// 1280x720, about 118 MB. A record overwritten before it is read is a row
/// `lost`, and makes the run not valid.
const RING: usize = 32;

/// How long the reader waits for a send before it looks whether the run
/// is over.
const READER_GUARD: Duration = Duration::from_millis(50);

/// What the feeder waits beyond the output limit after its last frame, so
/// the sends that frame leads to are in the rows.
const END_MARGIN: Duration = Duration::from_millis(100);

/// What the feeder waits after its last frame: the output limit, the
/// margin, and the longest delays two frames can sleep (one frame may wait
/// in the mailbox behind the one in the stages; each frame makes one
/// detect, up to two landmark runs and one cover call), so no call is
/// still asleep at the stop in a run that keeps up.
fn end_wait(limits: &Limits, delays: &Delays) -> Duration {
    let inference = delays.detect.most() + delays.landmarks.most() * 2;
    limits.output_limit + END_MARGIN + inference * 2 + delays.cover.most() * 2
}

const FRAME_BYTES: usize = WIDTH as usize * HEIGHT as usize * 4;

/// Why a run stopped; each maps to an exit status.
enum Failure {
    Output(io::Error),
    Usage(String),
    Setup(String),
    Stopped(StageError),
    /// A lockstep run ended before its last frame (a stall or a drop).
    Lockstep(lockstep::LockstepEnd),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Failure::Output(error)
    }
}

impl Failure {
    fn exit_status(&self) -> u8 {
        match self {
            Failure::Output(_) => 1,
            Failure::Usage(_) | Failure::Setup(_) => 2,
            Failure::Stopped(_) | Failure::Lockstep(_) => 5,
        }
    }

    fn report(&self, err: &mut impl Write) -> io::Result<()> {
        match self {
            Failure::Output(error) => writeln!(err, "replay_measure: cannot write output: {error}"),
            Failure::Usage(reason) => writeln!(err, "replay_measure: {reason}\n{USAGE}"),
            Failure::Setup(reason) => writeln!(err, "replay_measure: {reason}"),
            Failure::Stopped(error) => writeln!(
                err,
                "replay_measure: a stage stopped the run: {}",
                error_words(*error)
            ),
            Failure::Lockstep(end) => writeln!(err, "replay_measure: {}", end.words()),
        }
    }
}

/// Counters shared with the detector, gate and landmark wrappers: fixed
/// atomics, nothing recorded per frame.
#[derive(Default)]
struct Counters {
    detect_entered: AtomicU64,
    detect_returned: AtomicU64,
    gate_calls: AtomicU64,
    gate_ready: AtomicU64,
    gate_ready_to_start: AtomicU64,
    gate_nose_refused: AtomicU64,
    landmark_entered: AtomicU64,
    landmark_returned: AtomicU64,
    landmark_errors: AtomicU64,
    landmark_builds: AtomicU64,
    landmark_failed_builds: AtomicU64,
}

fn bump(counter: &AtomicU64, by: bool) {
    counter.fetch_add(u64::from(by), Ordering::Relaxed);
}

impl Counters {
    fn snapshot(&self) -> Counts {
        let load = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
        Counts {
            gate_calls: load(&self.gate_calls),
            gate_ready: load(&self.gate_ready),
            gate_ready_to_start: load(&self.gate_ready_to_start),
            gate_nose_refused: load(&self.gate_nose_refused),
            landmark_entered: load(&self.landmark_entered),
            landmark_returned: load(&self.landmark_returned),
            landmark_errors: load(&self.landmark_errors),
            landmark_builds: load(&self.landmark_builds),
            landmark_failed_builds: load(&self.landmark_failed_builds),
            detect_entered: load(&self.detect_entered),
            detect_returned: load(&self.detect_returned),
            faults: None,
            crops: Crops::default(),
        }
    }
}

/// Takes `mutex` for one short write; a poisoned table is still written,
/// since a panic elsewhere must not hide what was recorded.
fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The clip index of the frame the inference thread is on, as the
/// detector wrapper last read it (`u32::MAX`: unreadable). Detect comes
/// first on every frame that can reach the gate, on the same thread.
type Current = Arc<AtomicU32>;

/// The product's gate (`MaskReady`), counting its calls and answers and
/// keeping each answer by the frame it was asked in, with whether the
/// nose-and-mouth test refused a face `garim_vision::mask_ready` alone would
/// have kept or let start. A detached inference thread may still write the
/// table after the stop; it is behind its mutex, and read once the run is
/// over.
struct ReplayGate {
    counters: Arc<Counters>,
    verdicts: Arc<Mutex<Verdicts>>,
    current: Current,
    product: MaskReady,
    /// `Some` in a lockstep run only.
    signals: Option<Arc<Signals>>,
}

impl MaskGate for ReplayGate {
    fn readiness(
        &self,
        kind: MaskKind,
        track: &FaceTrack,
        points: &[MeshPoint; MESH_POINTS],
        size: FrameSize,
    ) -> Readiness {
        let _panic = OnPanic {
            signals: self.signals.as_deref(),
            count: |counts| &mut counts.gate_panics,
        };
        // The product's answer first, then `mask_ready`'s, then every
        // count: a panic in either leaves the counts as they were.
        let readiness = self.product.readiness(kind, track, points, size);
        let refused = nose_refused(garim_vision::mask_ready(track, points, size), readiness);
        bump(&self.counters.gate_calls, true);
        bump(&self.counters.gate_ready, readiness.ready);
        bump(&self.counters.gate_ready_to_start, readiness.ready_to_start);
        bump(&self.counters.gate_nose_refused, refused);
        let frame = self.current.load(Ordering::Relaxed);
        // Paired with the frame's next present landmark run under the same
        // lock (`plan::Runs`), so the verdict carries its crop's source.
        locked(&self.verdicts).gate(frame, track, readiness, refused);
        readiness
    }
}

/// Whether the nose-and-mouth test, and not `mask_ready`, refused the face:
/// `base` (`mask_ready`'s answer) would keep a mask and `product` (the
/// product's gate's) keeps none.
fn nose_refused(base: Readiness, product: Readiness) -> bool {
    base.ready && !product.ready
}

/// What the detector and landmark wrappers share across rebuilds.
#[derive(Clone)]
struct Seen {
    current: Current,
    /// The landmark runs made on the current frame, saturating: the key of
    /// a landmark run's jitter.
    runs: Arc<AtomicU8>,
    detects: Arc<DetectTable>,
    counters: Arc<Counters>,
    /// The injected faults; their fired flags survive a rebuild.
    faults: Arc<Faults>,
    /// The gate's table, which also keeps the current frame's landmark
    /// runs for the gate to pair with.
    verdicts: Arc<Mutex<Verdicts>>,
    /// Bumped when a call panics, so a lockstep feeder does not wait for
    /// a row that never comes; `Some` in a lockstep run only.
    signals: Option<Arc<Signals>>,
}

/// The real detector, storing the clip index of each frame it is given for
/// the gate, and what each call did with that frame: four atomic writes
/// and two counters, no lock, no allocation; and the detect delay, slept
/// between the frame's "entered" and the real call. A detect fault asked
/// for the frame fires after "entered", in place of the delay and the real
/// call. With `--matte` it segments the frame on schedule between the real
/// call and the record of its outcome, so a segmenter that panics leaves
/// the call entered and never returned, as the pipeline counts it; a frame
/// whose detect failed is not segmented, though its call still counts on
/// the schedule.
struct SeeingDetector<D> {
    inner: D,
    seen: Seen,
    delayer: Delayer,
    matte: Option<matte::Segmenting>,
}

impl<D: Detect> Detect for SeeingDetector<D> {
    fn detect(&mut self, frame: &Frame<'_>) -> Result<&[Detection], StageError> {
        let _panic = OnPanic {
            signals: self.seen.signals.as_deref(),
            count: |counts| &mut counts.inference_panics,
        };
        let read = plan::index_of(frame);
        let index = read.map_or(u32::MAX, u32::from);
        // MEASURING BRANCH, never merged: each frame's clip index, for the
        // halo module's pairs (nothing unless it was started).
        halo::note_frame(frame.sequence(), read);
        self.seen.current.store(index, Ordering::Relaxed);
        self.seen.runs.store(0, Ordering::Relaxed);
        // A crop is kept for the current frame only: the last frame's runs
        // go here, even when this frame makes no landmark run.
        locked(&self.seen.verdicts).runs = Runs::new();
        bump(&self.seen.counters.detect_entered, true);
        // Before the inner call, so a detect that panics leaves its frame
        // marked entered.
        self.seen.detects.enter(index);
        // After "entered", so an injected fault goes through the same
        // records as a real one: a panic leaves the frame entered, an error
        // finishes it as an error and counts the call returned.
        match self.seen.faults.detect.fire(read) {
            Some(Fault::Panic) => {
                // The tool's purpose (`--detect-panic-at`): a panic as the
                // real detector's would be, caught by the pipeline.
                panic!("replay_measure: injected detect panic")
            }
            Some(Fault::Error(recovery)) => {
                self.seen.detects.finish(index, Detected::Error);
                bump(&self.seen.counters.detect_returned, true);
                return Err(fault::detect_error(recovery));
            }
            None => {}
        }
        // After "entered" and before the real call, so the pipeline gets
        // the result late, as from a slower model, and a call still asleep
        // at the stop reads as begun and not returned.
        self.delayer.pause(read, 0);
        let result = self.inner.detect(frame);
        // A frame whose detect failed goes neutral in the product: a matte
        // of it would be counted against nothing. Its call still counts on
        // the schedule.
        if let Some(segmenting) = &mut self.matte {
            match &result {
                Ok(_) => segmenting.segment(frame),
                Err(_) => segmenting.pass(),
            }
        }
        let outcome = match &result {
            Ok(found) => Detected::count(found.len()),
            Err(_) => Detected::Error,
        };
        self.seen.detects.finish(index, outcome);
        bump(&self.seen.counters.detect_returned, true);
        result
    }
}

/// `make`, each detector it builds wrapped; with `matte`, each wrapper
/// segments, its buffers (and an inline segmenter) made with it.
fn seeing<D: Detect>(
    mut make: impl FnMut() -> Result<D, StageError> + Send + 'static,
    seen: Seen,
    delayer: Delayer,
    matte: Option<matte::SegmentingParts>,
) -> impl FnMut() -> Result<SeeingDetector<D>, StageError> + Send + 'static {
    move || {
        make().map(|inner| SeeingDetector {
            inner,
            seen: seen.clone(),
            delayer: delayer.clone(),
            matte: matte.as_ref().and_then(matte::SegmentingParts::build),
        })
    }
}

/// What the cover wrapper shares across rebuilds of the cover: its call
/// counter, read before it is bumped (the cover runs on the output thread
/// only), the table of returned calls, the injected faults, and the
/// injected cover errors the cover did not refuse.
struct ComposeLog {
    entered: AtomicU64,
    table: Mutex<Composes>,
    faults: Arc<Faults>,
    refusal_failed: AtomicU64,
    /// `Some` in a lockstep run only.
    signals: Option<Arc<Signals>>,
}

/// The real cover, recording each call's plan and writing the call's
/// number as the mark into the frame it drew, after sleeping the cover
/// delay. On a frame named for a cover fault it hands the real cover an
/// output it must refuse instead, with no delay. With `--matte` it reads,
/// after a draw that succeeded and before the mark, which frame the output
/// carries and the matte for it, and with `--composite blur` composites
/// (`matte.rs`). Generic so its tests can wrap a test cover.
struct MarkingCover<C> {
    inner: C,
    log: Arc<ComposeLog>,
    delayer: Delayer,
    matte: Option<matte::CoverMatte>,
}

impl<C: Cover> Cover for MarkingCover<C> {
    fn cover(&mut self, input: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
        // A clone (of `None` in a paced run), since `refused` borrows the
        // whole wrapper.
        let signals = self.log.signals.clone();
        let _panic = OnPanic {
            signals: signals.as_deref(),
            count: |counts| &mut counts.cover_panics,
        };
        // Bumped before the inner call, so a call that panics is counted
        // begun and never returned.
        let sequence = self.log.entered.fetch_add(1, Ordering::Relaxed);
        let mut compose = plan::compose_of(input, sequence);
        if self.log.faults.cover.fire(compose.planned).is_some() {
            compose.inner_error = true;
            let result = self.refused(input, &mut out);
            locked(&self.log.table).record(compose);
            return result;
        }
        // Before the real cover, and so before the output's late check
        // after the draw (`Fresh` in `pipeline/output.rs`) reads the clock:
        // a slow cover makes the frame turn late while drawn.
        self.delayer.pause(compose.planned, 0);
        let result = self.inner.cover(input, out.reborrow());
        compose.inner_error = result.is_err();
        // Before the mark, so the composite never blends over it; the
        // corners it changes are written back inside.
        if let (Ok(()), Some(matte)) = (&result, &mut self.matte) {
            compose.matte = Some(matte.after_cover(input, &mut out, compose.planned));
        }
        // After the inner call, so a frame the cover keeps for a stand or a
        // freeze never carries this call's mark.
        if let (Ok(()), Ok(mark), Some(row0)) = (&result, u16::try_from(sequence), out.row_mut(0)) {
            tag::write_mark(row0, mark);
        }
        locked(&self.log.table).record(compose);
        result
    }

    fn forget_mask_poses(&mut self) {
        self.inner.forget_mask_poses();
    }
}

impl<C: Cover> MarkingCover<C> {
    /// An injected cover error: the real cover is handed a 1x1 view over
    /// the first four bytes of `out`, which it refuses by its own size
    /// check before writing anything, and marks itself so that no later
    /// stand uses a frame kept before it. A cover that does not refuse, or
    /// a view that cannot be made, is counted (`refusal failed`) and the
    /// frame still fails, so the pipeline refills it neutral.
    fn refused(
        &mut self,
        input: &CoverInput<'_>,
        out: &mut FrameMut<'_>,
    ) -> Result<(), StageError> {
        let (bytes, _) = out.plane_mut();
        let view = FrameSize::new(1, 1).ok().zip(bytes.get_mut(..4));
        let view =
            view.and_then(|(size, four)| FrameMut::new(PixelFormat::Bgra8, size, (four, 4)).ok());
        match view.map(|view| self.inner.cover(input, view)) {
            Some(Err(error)) => Err(error),
            Some(Ok(())) | None => {
                self.log.refusal_failed.fetch_add(1, Ordering::Relaxed);
                Err(fault::REFUSAL_FAILED)
            }
        }
    }
}

/// `make`, each cover it builds wrapped; with `matte`, each wrapper gets
/// its matte side, the compositor and its buffers made with it (a
/// compositor that cannot be built is counted and the cover built
/// without it).
fn marking<S, C: Cover>(
    mut make: impl FnMut(S) -> Result<C, StageError> + Send + 'static,
    log: Arc<ComposeLog>,
    delayer: Delayer,
    matte: Option<matte::CoverMatteParts>,
) -> impl FnMut(S) -> Result<MarkingCover<C>, StageError> + Send + 'static {
    move |settings| {
        let inner = make(settings)?;
        Ok(MarkingCover {
            inner,
            log: Arc::clone(&log),
            delayer: delayer.clone(),
            matte: matte.as_ref().map(matte::CoverMatteParts::build),
        })
    }
}

/// The real landmarker, counting runs begun, runs returned (the difference
/// is panics) and errors, so a landmark stage that closed mid-run is seen;
/// and the landmark delay, slept after "begun" and before the real run. A
/// landmark fault asked for the frame fires on its first run, after
/// "begun", in place of the delay and the real run. Generic so its tests
/// can wrap a test landmarker.
struct CountedLandmarker<L> {
    inner: L,
    seen: Seen,
    delayer: Delayer,
}

impl<L: Landmarks> Landmarks for CountedLandmarker<L> {
    fn landmarks(
        &mut self,
        frame: &Frame<'_>,
        crop: LandmarkCrop,
        out: &mut [MeshPoint; MESH_POINTS],
    ) -> Result<f32, StageError> {
        let _panic = OnPanic {
            signals: self.seen.signals.as_deref(),
            count: |counts| &mut counts.inference_panics,
        };
        let counters = &self.seen.counters;
        bump(&counters.landmark_entered, true);
        // Only the inference thread writes the run count, so a load and a
        // store do not race; they saturate where a `fetch_add` would wrap.
        let run = self.seen.runs.load(Ordering::Relaxed);
        self.seen
            .runs
            .store(run.saturating_add(1), Ordering::Relaxed);
        let current = self.seen.current.load(Ordering::Relaxed);
        let index = u16::try_from(current).ok();
        // Later runs of a frame skip the table look-up: it is cheap to skip,
        // and a fault fires once per frame by the table's own rule (`fire`).
        let fault = (run == 0).then(|| self.seen.faults.landmarks.fire(index));
        match fault.flatten() {
            Some(Fault::Panic) => {
                // The tool's purpose (`--landmark-panic-at`): a panic as the
                // real landmarker's would be, caught by the pipeline.
                panic!("replay_measure: injected landmark panic")
            }
            Some(Fault::Error(recovery)) => {
                bump(&counters.landmark_returned, true);
                bump(&counters.landmark_errors, true);
                return Err(fault::landmark_error(recovery));
            }
            None => {}
        }
        self.delayer.pause(index, run);
        let result = Landmarks::landmarks(&mut self.inner, frame, crop, out);
        bump(&counters.landmark_returned, true);
        bump(&counters.landmark_errors, result.is_err());
        // After the run (`LandmarkCrop` is `Copy`), never across it; an
        // error records nothing, since the product's frame ends there. The
        // follower's own test of presence, the strict `logit > 0.0`
        // (`follow_one` in `garim-vision/src/landmarks/follow.rs`), decides
        // which runs the gate is called for.
        if let Ok(logit) = result {
            locked(&self.seen.verdicts).run(current, crop.parts(), logit > 0.0);
        }
        result
    }

    fn frame_done(&mut self) {
        Landmarks::frame_done(&mut self.inner);
    }
}

/// `make`, counting builds and failed builds, each landmarker it builds
/// wrapped.
fn counted<L: Landmarks>(
    mut make: impl FnMut() -> Result<L, StageError> + Send + 'static,
    seen: Seen,
    delayer: Delayer,
) -> impl FnMut() -> Result<CountedLandmarker<L>, StageError> + Send + 'static {
    move || {
        let built = make();
        bump(&seen.counters.landmark_builds, true);
        bump(&seen.counters.landmark_failed_builds, built.is_err());
        built.map(|inner| CountedLandmarker {
            inner,
            seen: seen.clone(),
            delayer: delayer.clone(),
        })
    }
}

/// The sources as the product builds them, from the arguments; the
/// segmenter's only with `--background`.
fn sources(options: &Options) -> (DetectorSource, LandmarkSource, Option<SegmenterSource>) {
    let runtime_library = PathBuf::from(&options.library);
    let segmenter = options.background.as_ref().map(|ask| SegmenterSource {
        runtime_library: runtime_library.clone(),
        model: PathBuf::from(&ask.segmenter),
        model_sha256: SEGMENTER_SHA256,
    });
    let detector = DetectorSource {
        runtime_library: runtime_library.clone(),
        model: PathBuf::from(&options.model),
        model_sha256: YUNET_SHA256,
        rule: DetectionRule::default(),
    };
    let landmarks = LandmarkSource {
        runtime_library,
        model: PathBuf::from(&options.landmarks),
        model_sha256: LANDMARKS_SHA256,
    };
    (detector, landmarks, segmenter)
}

/// Builds each model once and drops it, so a runtime or a model that does
/// not load stops the tool here rather than making a neutral run (for the
/// segmenter, a run drawn as having no matte).
fn check_models(
    detector: &DetectorSource,
    landmarks: &LandmarkSource,
    segmenter: Option<&SegmenterSource>,
) -> Result<(), Failure> {
    let failed = |what: &str, error: StageError| {
        Failure::Setup(format!(
            "the {what} could not be built ({}); check --onnxruntime (absolute) and the model",
            error_words(error)
        ))
    };
    yunet_factory(detector.clone())()
        .map(drop)
        .map_err(|error| failed("detector", error))?;
    landmark_factory(landmarks.clone())()
        .map(drop)
        .map_err(|error| failed("landmark model", error))?;
    match segmenter {
        Some(source) => segmenter_factory_or_none(Some(source.clone()))()
            .map(drop)
            .map_err(|error| failed("background model", error)),
        None => Ok(()),
    }
}

/// The product's segmenter, timing each run into `runs`, with the kind
/// that ran, while it has room: the vector is made with the clip's frame
/// count as its capacity, so a run never allocates (a poisoned lock is
/// ignored).
struct TimedSegmenter<S> {
    inner: S,
    runs: Arc<Mutex<Vec<(SegmenterKind, Duration)>>>,
}

impl<S: Segment> Segment for TimedSegmenter<S> {
    fn segment(&mut self, input: &[f32], probabilities: &mut [f32]) -> Result<(), StageError> {
        let began = Instant::now();
        let result = self.inner.segment(input, probabilities);
        let took = began.elapsed();
        let mut runs = locked(&self.runs);
        if runs.len() < runs.capacity() {
            runs.push((self.inner.kind(), took));
        }
        result
    }

    fn kind(&self) -> garim_vision::SegmenterKind {
        self.inner.kind()
    }
}

/// The multiclass model's source for `--multiclass`, with the bundled
/// model's digest, as the product's installation names it.
fn multiclass_source(options: &Options) -> Option<MulticlassSource> {
    let file = options.background.as_ref()?.multiclass.as_ref()?;
    Some(MulticlassSource {
        model: PathBuf::from(file),
        model_sha256: MULTICLASS_SHA256,
    })
}

/// What the run keeps of its segmenter stage for the summary: the ONE
/// choice (the very `Arc` `Pipeline::start` is handed), the timed runs of
/// both models, and the preparations that returned.
struct Kept {
    choice: Arc<SegmenterChoice>,
    runs: Arc<Mutex<Vec<(SegmenterKind, Duration)>>>,
    prepared: Arc<Prepared>,
}

/// The multiclass preparations that returned a segmenter, and when the
/// first did, on the capture clock (`garim_capture::capture_now`, the
/// clock the run's start is read on). A first return before the first
/// frame's time would print 0 ms; it does not happen, since nothing asks
/// for a preparation before the effect has frames.
#[derive(Debug, Default)]
struct Prepared {
    count: AtomicU32,
    first: std::sync::OnceLock<CaptureTime>,
}

impl Prepared {
    /// A preparation returned a segmenter at `at`.
    fn returned(&self, at: CaptureTime) {
        self.count.fetch_add(1, Ordering::Relaxed);
        let _ = self.first.set(at);
    }
}

/// The run's segmenter stage as the product builds it: the ONE choice
/// (multiclass with `--multiclass`: the model is allowed; else landscape),
/// the product's landscape-only factory over `landscape` for the matte
/// thread, and with `--multiclass` the product's preparation of the
/// multiclass model for the loop's worker. Neither holds a share of the
/// choice. Every segmenter is timed into the kept runs, whose vector has
/// room for `frames` runs, made here before the start, so a run never
/// grows it; each preparation that returns is counted, the first timed.
#[expect(
    clippy::type_complexity,
    reason = "the stage's two builders, named once for their one caller"
)]
fn segmenter_stage(
    options: &Options,
    landscape: Option<SegmenterSource>,
    frames: usize,
) -> (
    impl FnMut() -> Result<TimedSegmenter<AnySegmenter>, StageError> + Send + 'static,
    Option<impl FnMut() -> Result<TimedSegmenter<AnySegmenter>, StageError> + Send + 'static>,
    Kept,
) {
    let multiclass = multiclass_source(options);
    let start = if multiclass.is_some() {
        SegmenterKind::Multiclass
    } else {
        SegmenterKind::Landscape
    };
    let kept = Kept {
        choice: Arc::new(SegmenterChoice::new(start)),
        runs: Arc::new(Mutex::new(Vec::with_capacity(frames))),
        prepared: Arc::default(),
    };
    let timed = |runs: &Arc<Mutex<Vec<(SegmenterKind, Duration)>>>| {
        let runs = Arc::clone(runs);
        move |inner: AnySegmenter| TimedSegmenter {
            inner,
            runs: Arc::clone(&runs),
        }
    };
    // Boxed at once: the preparation's type names the borrow of
    // `landscape`, which the landscape factory then takes.
    let preparation = multiclass_preparation(landscape.as_ref(), multiclass)
        .map(
            |prepare| -> Box<dyn FnMut() -> Result<AnySegmenter, StageError> + Send> {
                Box::new(prepare)
            },
        )
        .map(|mut prepare| {
            let (prepared, timed) = (Arc::clone(&kept.prepared), timed(&kept.runs));
            move || {
                prepare().map(|inner| {
                    prepared.returned(capture_now());
                    timed(inner)
                })
            }
        });
    let mut make = landscape_factory(landscape);
    let timed = timed(&kept.runs);
    let factory = move || make().map(&timed);
    (factory, preparation, kept)
}

/// A missing `--multiclass` file stops the tool before the run: a mistyped
/// path must not end as a silent measurement of the landscape model. Its
/// bytes are checked by the product's factory at the build.
fn check_multiclass_file(options: &Options) -> Result<(), Failure> {
    match multiclass_source(options) {
        Some(source) if !source.model.is_file() => Err(Failure::Setup(
            "the --multiclass file does not exist or is not a file".to_owned(),
        )),
        _ => Ok(()),
    }
}

/// Takes Garim's one-instance lock for a `--multiclass` run, as the app
/// takes it, once and without a pause: the run shares and sweeps Garim's
/// own CoreML cache directory, so it must not run beside Garim. Held until
/// the run returns; Garim cannot start meanwhile.
fn hold_garims_lock() -> Result<garim_app::instance::InstanceLock, Failure> {
    let settings = garim_app::settings::default_path();
    let dir = settings.as_deref().and_then(std::path::Path::parent);
    garim_app::instance::acquire(dir, 1, &mut || {}).map_err(lock_refused)
}

/// The tool's refusal for a lock it could not take.
fn lock_refused(refusal: garim_app::instance::Refusal) -> Failure {
    use garim_app::instance::Refusal;
    Failure::Setup(match refusal {
        Refusal::Held => "--multiclass: Garim is running; quit it first".to_owned(),
        Refusal::Unavailable(kind) => format!(
            "--multiclass: Garim's one-instance lock could not be tried ({kind}); \
             the run is refused, since it cannot tell that Garim is not running"
        ),
        // `instance::acquire` never gives this (only the product's start on
        // Windows makes it, before the lock is tried); refused all the same.
        Refusal::BelowMedium => "--multiclass: Garim's one-instance lock was not tried".to_owned(),
    })
}

/// The product's settings for `face_lost`, with the health-mask hold on:
/// the default Mask style turns it on (`UserSettings::pipeline`), and it is
/// set here too, so the measurement never runs without it.
fn settings(face_lost: FaceLost, artwork: &BundledArtwork) -> Settings {
    let mut settings = UserSettings {
        face_lost,
        ..UserSettings::default()
    }
    .pipeline(artwork.has_background());
    settings.render.mask_hold = true;
    settings
}

/// The settings a run starts the pipeline with: [`settings`] for its
/// `--face-lost`, with its `--background` effect and its `--mask-kind`.
fn run_settings(options: &Options, artwork: &BundledArtwork) -> Settings {
    let mut settings = settings(options.face_lost, artwork);
    if let Some(ask) = &options.background {
        settings.render.background = ask.effect;
    }
    settings.render.mask_kind = options.mask_kind;
    settings
}

/// The index of the frame to deliver next and how many frames before it
/// are skipped: the newest frame already due at `elapsed`, or `next` when
/// none after it is due. A feeder that fell behind delivers the newest due
/// frame, never a burst. `offsets` is strictly increasing.
fn due(elapsed: Duration, offsets: &[Duration], next: usize) -> (usize, usize) {
    let newest = offsets
        .iter()
        .enumerate()
        .skip(next)
        .take_while(|(_, at)| **at <= elapsed)
        .last()
        .map_or(next, |(index, _)| index);
    (newest, newest - next)
}

/// The fatal error to keep after one status copy: what ends the run with
/// exit 5. A fatal error in this copy replaces `kept`; when the copy holds
/// a fatal inference error (`InferenceState::Failed`) and a fatal output
/// error both, the inference error is kept; a copy with neither keeps
/// `kept`. Errors whose recovery is not `Fatal` are ignored.
fn keep_fatal(
    kept: Option<StageError>,
    inference: InferenceState,
    output: Option<StageError>,
) -> Option<StageError> {
    let fatal = |error: &StageError| error.recovery == Recovery::Fatal;
    let inference = match inference {
        InferenceState::Failed(error) => Some(error),
        _ => None,
    };
    inference.filter(fatal).or(output.filter(fatal)).or(kept)
}

fn since(t0: CaptureTime) -> Duration {
    capture_now().checked_duration_since(t0).unwrap_or_default()
}

/// Reads one frame file into `pixels`, reused; it must hold one frame.
fn read_frame(path: &str, pixels: &mut Vec<u8>) -> Result<(), ()> {
    let mut file = File::open(path).map_err(drop)?;
    pixels.clear();
    file.read_to_end(pixels).map_err(drop)?;
    args::check_frame_length(pixels.len() as u64).map_err(drop)
}

/// Reads clip frame `index`'s pixels into a reused buffer.
type ReadFrame = Box<dyn FnMut(usize, &mut Vec<u8>) -> Result<(), ()> + Send>;

/// The clip's frames: how many, and how each is read (the frame files, or
/// a test's frames).
struct Clip {
    frames: usize,
    read: ReadFrame,
}

impl Clip {
    /// The frame files at `paths`, each read when it is delivered.
    fn of_paths(paths: Vec<String>) -> Clip {
        Clip {
            frames: paths.len(),
            read: Box::new(move |index, pixels| {
                let path = paths.get(index).ok_or(())?;
                read_frame(path, pixels)
            }),
        }
    }
}

/// Delivers the replayed part of the clip at its times on the capture
/// clock, from `t0`.
struct Feeder {
    camera: CaptureCamera,
    clip: Clip,
    start_at: usize,
    /// Each replayed frame's time after the start frame's.
    offsets: Vec<Duration>,
    size: FrameSize,
    t0: CaptureTime,
    /// What it waits after its last frame ([`end_wait`]).
    end_wait: Duration,
    /// Read once after the last delivery, for the capture timeouts.
    status: StatusHandle,
}

/// What the feeder hands back: the capture camera (dropping it earlier
/// would close the mailbox and turn the last sends into capture errors),
/// each clip frame's delivery time (nanoseconds since `t0` + 1, 0 never
/// delivered), its measures, and the targets it delivered against.
struct Fed {
    /// `None` once [`Fed::close_camera`] dropped it.
    camera: Option<CaptureCamera>,
    /// The capture pool's drops, read when the camera was closed.
    pool_dropped: u64,
    delivered: Vec<u64>,
    feed: Feed,
    offsets: Vec<Duration>,
}

impl Fed {
    /// Reads the capture pool's drops and drops the capture camera, which
    /// closes the feed and wakes the loop's wait for a frame.
    fn close_camera(&mut self) {
        if let Some(camera) = self.camera.take() {
            self.pool_dropped = camera.dropped_frames();
        }
    }
}

impl Feeder {
    fn run(mut self) -> Fed {
        let mut delivered = vec![0; self.clip.frames];
        let mut feed = Feed::default();
        let mut pixels = Vec::with_capacity(FRAME_BYTES);
        let period = self.period();
        let mut next = 0;
        while next < self.offsets.len() {
            let (chosen, skipped) = due(since(self.t0), &self.offsets, next);
            feed.skipped += skipped as u64;
            next = chosen + 1;
            let index = self.start_at + chosen;
            let readable = (self.clip.read)(index, &mut pixels).is_ok();
            match u16::try_from(index) {
                Ok(tag) if readable => {
                    tag::write_tags(&mut pixels, WIDTH as usize, HEIGHT as usize, tag);
                    let target = self.offsets[chosen];
                    let at = self.deliver(&pixels, target);
                    let late = at.saturating_sub(target);
                    record_delivery(&mut feed, &mut delivered, index, at, late, period);
                }
                _ => feed.unreadable += 1,
            }
        }
        // Read once here, not per delivery, so the loop takes no extra
        // lock; the timeouts counted after this read come from the end
        // wait. Unreadable files after the last delivery widen the window
        // before the read only by their failed reads.
        feed.timeouts_at_last_delivery =
            (feed.delivered > 0).then(|| self.status.status().capture_timeouts);
        thread::sleep(self.end_wait);
        Fed {
            camera: Some(self.camera),
            pool_dropped: 0,
            delivered,
            feed,
            offsets: self.offsets,
        }
    }

    /// Sleeps until `target` after `t0`, then delivers `pixels` stamped
    /// with the capture clock; returns that stamp's offset from `t0`.
    fn deliver(&mut self, pixels: &[u8], target: Duration) -> Duration {
        thread::sleep(target.saturating_sub(since(self.t0)));
        let picture = SourcePicture {
            size: self.size,
            planes: SourcePlanes::Bgra(Plane {
                bytes: pixels,
                stride: WIDTH as usize * 4,
            }),
            range: ColourRange::Full,
            matrix: None,
        };
        let at = capture_now();
        self.camera.deliver(&picture, at);
        at.checked_duration_since(self.t0).unwrap_or_default()
    }

    /// The mean frame period of the replayed part; lateness beyond it is
    /// counted.
    fn period(&self) -> Option<Duration> {
        let gaps = u32::try_from(self.offsets.len().checked_sub(1)?).ok()?;
        self.offsets.last()?.checked_div(gaps)
    }
}

fn record_delivery(
    feed: &mut Feed,
    delivered: &mut [u64],
    index: usize,
    at: Duration,
    late: Duration,
    period: Option<Duration>,
) {
    if let Some(slot) = delivered.get_mut(index) {
        *slot = u64::try_from(at.as_nanos()).unwrap_or(u64::MAX - 1) + 1;
    }
    feed.delivered += 1;
    feed.late_sum += late;
    feed.late_max = feed.late_max.max(late);
    feed.late_over_period += u64::from(period.is_some_and(|period| late > period));
}

/// Reads each sent frame's record from the fake camera's ring while the
/// run goes on, keeping the small fields and the bytes of the four corner
/// tags and the mark, and dropping the picture at once, or handing it to
/// the export's writer.
struct Reader {
    observer: SentObserver,
    status: StatusHandle,
    t0: CaptureTime,
    /// The clock a row's time is read from: the capture clock, or a
    /// lockstep run's own.
    now: Clock,
    /// Told of every finished row, in a lockstep run only: what its feeder
    /// waits for. `None` in a paced run, which takes no lock for it.
    signals: Option<Arc<Signals>>,
    /// Set once `Pipeline::stop` returned: nothing is sent after it.
    stopped: Arc<AtomicBool>,
    capacity: usize,
    /// The export's queue, with `--export-dir` only. Dropped with the
    /// reader, which closes the queue and lets the writer finish.
    export: Option<Exporter>,
}

/// What the reader hands back.
struct Readings {
    records: Vec<Record>,
    copies: Copies,
    stopped_by: Option<StageError>,
    /// Status copies taken beyond one per row ([`copy_for_row`]).
    cause_waits: u64,
    /// What became of the offers to the export; all zero without it.
    export: ExportSeen,
}

/// Counts one send's offer to the export: `outcome` is `None` when the ring
/// lost the record before the read, and `past_limit` then tells whether the
/// send would have been written at all. A queued offer is counted by the
/// writer, and a closed one is found by subtraction (`not_written`).
fn count_offer(seen: &mut ExportSeen, outcome: Option<Offered>, past_limit: bool) {
    match outcome {
        Some(Offered::PastLimit) => seen.past_limit += 1,
        Some(Offered::Full) => seen.full += 1,
        Some(Offered::Queued | Offered::Closed) => {}
        None if past_limit => seen.past_limit += 1,
        None => seen.lost += 1,
    }
}

/// How many more status copies the reader takes for one row while the copy
/// has not counted it. The output thread counts a send just after the fake
/// camera took the frame, so a copy is short of it for microseconds at
/// most; the bound keeps a stalled output thread from holding the reader.
const CAUSE_TRIES: u32 = 1000;

/// The status copy that serves row `n`: `copy` is taken again, with a yield
/// between, while it has not counted the row (`sent <= n`) and tries
/// remain. Returns the last copy and how many copies were taken beyond the
/// first. Bounded by tries, not by a clock, so it is tested without one.
fn copy_for_row(n: u64, mut copy: impl FnMut() -> Status, tries: u32) -> (Status, u64) {
    let mut status = copy();
    let mut extra = 0;
    while status.sent <= n && extra < u64::from(tries) {
        thread::yield_now();
        status = copy();
        extra += 1;
    }
    (status, extra)
}

/// The status copy that serves row `n` in lockstep: `copy` is taken again,
/// with a yield between, until it has counted the row (`sent > n`) or
/// `guard` of real time has passed. Returns the last copy and how many
/// copies were taken beyond the first.
fn copy_until_counted(n: u64, mut copy: impl FnMut() -> Status, guard: Duration) -> (Status, u64) {
    let began = Instant::now();
    let mut status = copy();
    let mut extra = 0;
    while status.sent <= n && began.elapsed() < guard {
        thread::yield_now();
        status = copy();
        extra += 1;
    }
    (status, extra)
}

/// Row `n`'s cause, only when `status` counted that row and names it as
/// the frame its cause belongs to (`Status::neutral_at`); a later frame
/// can have replaced the cause, and then nothing is said of row `n`.
fn cause_for(n: u64, status: &Status) -> Option<NeutralCause> {
    status
        .neutral_cause
        .filter(|_| status.sent > n && status.neutral_at == n)
}

/// Row `n`'s cover-blurred flag (`Status::published_mask_blurred`), only
/// when `status` is exactly the copy after row `n` was counted and before
/// any later send (`sent == n + 1`): every new frame the driver took writes
/// the flag, so for a row that is not a frame sent again that copy's flag
/// is the row's own (a frame sent again leaves the flag as it was, and its
/// row prints `-` by its own rule). `None` otherwise: unknown, never
/// guessed.
fn mask_blurred_for(n: u64, status: &Status) -> Option<bool> {
    (status.sent == n + 1).then_some(status.published_mask_blurred)
}

/// What a row reads from its status copy, each by name so that two of the
/// three flags cannot change places unseen; every one is `None` when the
/// copy was not the row's own.
struct StatusWords {
    cause: Option<NeutralCause>,
    mask_blurred: Option<bool>,
    unmasked: Option<bool>,
    matte_available: Option<bool>,
}

/// Row `n`'s words from the status copy the reader took for it.
fn words_for(n: u64, status: &Status) -> StatusWords {
    StatusWords {
        cause: cause_for(n, status),
        mask_blurred: mask_blurred_for(n, status),
        unmasked: unmasked_for(n, status),
        // The matte fact is written as the blurred flag is, so the same
        // rule says when the copy is the row's own.
        matte_available: mask_blurred_for(n, status).map(|_| status.matte_available),
    }
}

/// Row `n`'s unmasked flag (`Status::published_unmasked`), under
/// `mask_blurred_for`'s rule: the driver writes it with the blurred flag,
/// so the copy with `sent == n + 1` holds the row's own. `None` otherwise.
fn unmasked_for(n: u64, status: &Status) -> Option<bool> {
    (status.sent == n + 1).then_some(status.published_unmasked)
}

impl Reader {
    fn run(self) -> Readings {
        let mut readings = Readings {
            records: Vec::with_capacity(self.capacity),
            copies: Copies::default(),
            stopped_by: None,
            cause_waits: 0,
            export: ExportSeen::default(),
        };
        let mut n = 0;
        loop {
            if self.observer.wait_for(n + 1, READER_GUARD).is_err() {
                if self.stopped.load(Ordering::SeqCst) && self.observer.sent() == n {
                    return readings;
                }
                continue;
            }
            // The time first, so the wait for the status never delays a
            // row's time; the status before the frame, whose copy is long
            // enough for a next send to replace the cause.
            let seen_at = (self.now)()
                .checked_duration_since(self.t0)
                .unwrap_or_default();
            let copy = || self.status.status();
            let (status, extra) = match self.signals {
                None => copy_for_row(n, copy, CAUSE_TRIES),
                // Nothing else is sent before this row is finished, so the
                // copy that counted it is exactly its own; a bound by tries
                // could give up first and leave the row's words unknown.
                Some(_) => copy_until_counted(n, copy, lockstep::GUARD),
            };
            readings.cause_waits += extra;
            let record = self.take(
                n,
                seen_at,
                words_for(n, &status),
                &mut readings.copies,
                &mut readings.export,
            );
            readings.records.push(record);
            readings.stopped_by = keep_fatal(readings.stopped_by, status.inference, status.output);
            // After the row is whole, so a lockstep feeder's next frame
            // cannot move the status the row was read from.
            if let Some(signals) = &self.signals {
                #[cfg(test)]
                signals.reader_hold_point(n);
                signals.bump(|counts| &mut counts.rows_read);
            }
            n += 1;
        }
    }

    /// Send `n`, or `None` when the ring overwrote it before this read.
    /// With the export, the sent bytes are then moved to its queue: the
    /// copy `record` made, not a second one, after the row's fields and
    /// tags were taken.
    fn take(
        &self,
        n: u64,
        seen_at: Duration,
        StatusWords {
            cause,
            mask_blurred,
            unmasked,
            matte_available,
        }: StatusWords,
        copies: &mut Copies,
        export: &mut ExportSeen,
    ) -> Record {
        let sent = self.sent(n, copies);
        let read = sent.as_ref().map(|(resent, sent)| Read {
            seen_at,
            resent: *resent,
            policy: sent.policy,
            fallback: sent.fallback,
            tags: tag::copy_tags(&sent.bytes, WIDTH as usize, HEIGHT as usize),
            cause,
            mask_blurred,
            unmasked,
            matte_available,
        });
        if let Some(exporter) = &self.export {
            let outcome = sent.map(|(_, sent)| exporter.offer(n, sent.bytes));
            count_offer(export, outcome, exporter.past_limit(n));
        }
        read
    }

    /// Send `n` and whether it was sent again, or `None` when the ring
    /// overwrote it. The copy `record` makes is timed: it holds the lock the
    /// output thread sends under, so its length is this tool's disturbance.
    fn sent(&self, n: u64, copies: &mut Copies) -> Option<(bool, Sent)> {
        let resent = self.observer.was_resent(n)?;
        let began = Instant::now();
        let sent = self.observer.record(n);
        let took = began.elapsed();
        copies.sum += took;
        copies.max = copies.max.max(took);
        Some((resent, sent?))
    }
}

/// What the wrappers write during the run: counters, and tables reserved
/// before it, so the pipeline's threads never make them grow.
struct Recorders {
    counters: Arc<Counters>,
    log: Arc<ComposeLog>,
    verdicts: Arc<Mutex<Verdicts>>,
    current: Current,
    runs: Arc<AtomicU8>,
    detects: Arc<DetectTable>,
    detect_delay: Delayer,
    landmark_delay: Delayer,
    cover_delay: Delayer,
    faults: Arc<Faults>,
    /// What the reader and the wrappers tell a lockstep feeder; `None` in
    /// a paced run.
    signals: Option<Arc<Signals>>,
}

impl Recorders {
    /// Room for `composes` cover calls, and the verdicts and detect
    /// outcomes of `frames` clip frames; each stage's delay of `delays`,
    /// slept through `pause`; the fault tables of `plan`; `signals` bumped
    /// by the wrappers.
    fn sized(
        frames: usize,
        composes: usize,
        (delays, pause): (Delays, Pause),
        plan: &FaultPlan,
        signals: Option<Arc<Signals>>,
    ) -> Recorders {
        let delayer = |delay, stage| {
            let slept = Arc::new(Slept::default());
            Delayer::new(delay, delays.seed, stage, Arc::clone(&pause), slept)
        };
        let faults = Arc::new(Faults::new(plan));
        Recorders {
            counters: Arc::new(Counters::default()),
            log: Arc::new(ComposeLog {
                entered: AtomicU64::new(0),
                table: Mutex::new(Composes::with_capacity(composes)),
                faults: Arc::clone(&faults),
                refusal_failed: AtomicU64::new(0),
                signals: signals.clone(),
            }),
            verdicts: Arc::new(Mutex::new(Verdicts::with_frames(frames))),
            current: Arc::new(AtomicU32::new(u32::MAX)),
            runs: Arc::new(AtomicU8::new(0)),
            detects: Arc::new(DetectTable::with_frames(frames)),
            detect_delay: delayer(delays.detect, delay::Stage::Detect),
            landmark_delay: delayer(delays.landmarks, delay::Stage::Landmarks),
            cover_delay: delayer(delays.cover, delay::Stage::Cover),
            faults,
            signals,
        }
    }

    /// What the detector and landmark wrappers write to.
    fn seen(&self) -> Seen {
        Seen {
            current: Arc::clone(&self.current),
            runs: Arc::clone(&self.runs),
            detects: Arc::clone(&self.detects),
            counters: Arc::clone(&self.counters),
            faults: Arc::clone(&self.faults),
            verdicts: Arc::clone(&self.verdicts),
            signals: self.signals.clone(),
        }
    }

    /// What each stage has slept so far.
    fn slept(&self) -> SleptByStage {
        SleptByStage {
            detect: self.detect_delay.totals(),
            landmarks: self.landmark_delay.totals(),
            cover: self.cover_delay.totals(),
        }
    }

    /// The tables as they stand, taken out, and the cover calls' counts.
    fn take(&self) -> (Composes, Calls, Verdicts) {
        let composes = std::mem::replace(&mut *locked(&self.log.table), Composes::with_capacity(0));
        let calls = Calls {
            refusal_failed: self.log.refusal_failed.load(Ordering::Relaxed),
            ..composes.counts(self.log.entered.load(Ordering::Relaxed))
        };
        let mut verdicts =
            std::mem::replace(&mut *locked(&self.verdicts), Verdicts::with_frames(0));
        // No crop part is handed on to the report.
        verdicts.runs = Runs::new();
        (composes, calls, verdicts)
    }
}

/// The running loop and what the example keeps of it.
struct Started {
    pipeline: Pipeline,
    camera: CaptureCamera,
    observer: SentObserver,
    face_lost: FaceLostSetting,
}

/// The stages' factories inside the tool's wrappers: the real models and
/// cover in a run, scripted ones in the tool's tests. The segmenter's has
/// no wrapper of the tool's: a run's is timed ([`timed_segmenter`]).
struct Stages<FD, FL, FS, FC> {
    detector: FD,
    landmarker: FL,
    segmenter: FS,
    cover: FC,
}

/// The fake capture with its one receiver, and the fake virtual camera
/// with the ring the reader reads.
fn open_cameras(
    size: FrameSize,
) -> Result<(CaptureCamera, garim_capture::FrameReceiver, VirtualCamera), Failure> {
    let capture = FakeCapture::new();
    let (camera, receivers) = open_fake(&capture, size, NonZeroU8::MIN).map_err(|error| {
        Failure::Setup(format!(
            "the fake capture did not open ({})",
            error_words(error)
        ))
    })?;
    let receiver = receivers
        .into_iter()
        .next()
        .ok_or_else(|| Failure::Setup("the fake capture gave no receiver".to_owned()))?;
    let virtual_camera = VirtualCamera::new(size)
        .map_err(|_| Failure::Setup("the fake virtual camera could not be made".to_owned()))?
        .with_ring(RING);
    Ok((camera, receiver, virtual_camera))
}

/// Opens the fake capture and the fake virtual camera and starts the
/// pipeline with `stages`, each behind its wrapper, and the product's gate.
/// Paced (`lockstep` is `None`): through `Pipeline::start`, with the
/// product's limits and the capture clock. Lockstep: with the clock the
/// feeder drives, [`lockstep::lockstep_limits`], and the long wait for a
/// frame, so that no real-time timer of the loop fires between frames.
fn start<D, L, S, C>(
    size: FrameSize,
    settings: Settings,
    stages: Stages<
        impl FnMut() -> Result<D, StageError> + Send + 'static,
        impl FnMut() -> Result<L, StageError> + Send + 'static,
        impl FnMut() -> Result<S, StageError> + Send + 'static,
        impl FnMut(RenderSettings) -> Result<C, StageError> + Send + 'static,
    >,
    recorders: &Recorders,
    (lockstep, matte): (Option<Clock>, Option<&matte::MatteRun>),
    side: SegmenterSide<S, impl FnMut() -> Result<S, StageError> + Send + 'static>,
) -> Result<Started, Failure>
where
    D: Detect + 'static,
    L: Landmarks + 'static,
    S: Segment + Send + 'static,
    C: Cover + 'static,
{
    let (camera, receiver, virtual_camera) = open_cameras(size)?;
    let observer = virtual_camera.observer();
    let gate = ReplayGate {
        counters: Arc::clone(&recorders.counters),
        verdicts: Arc::clone(&recorders.verdicts),
        current: Arc::clone(&recorders.current),
        product: MaskReady::new(),
        signals: recorders.signals.clone(),
    };
    let wrapped = Stages {
        detector: seeing(
            stages.detector,
            recorders.seen(),
            recorders.detect_delay.clone(),
            matte.map(|run| run.segmenting.clone()),
        ),
        landmarker: counted(
            stages.landmarker,
            recorders.seen(),
            recorders.landmark_delay.clone(),
        ),
        segmenter: stages.segmenter,
        cover: marking(
            stages.cover,
            Arc::clone(&recorders.log),
            recorders.cover_delay.clone(),
            matte.map(|run| run.cover.clone()),
        ),
    };
    let camera_side = (receiver, move || Ok(virtual_camera));
    let pipeline = start_pipeline(size, camera_side, wrapped, (gate, side), settings, lockstep)
        .map_err(|error| {
            Failure::Setup(format!(
                "the pipeline did not start ({})",
                error_words(error)
            ))
        })?;
    Ok(Started {
        pipeline,
        camera,
        observer,
        face_lost: settings.face_lost,
    })
}

/// The pipeline's start: paced through `Pipeline::start`, lockstep (with
/// its clock) through the entry that takes the long wait for a frame.
fn start_pipeline<D, L, S, C>(
    size: FrameSize,
    (receiver, make_camera): (
        garim_capture::FrameReceiver,
        impl FnOnce() -> Result<VirtualCamera, StageError> + Send + 'static,
    ),
    stages: Stages<
        impl FnMut() -> Result<D, StageError> + Send + 'static,
        impl FnMut() -> Result<L, StageError> + Send + 'static,
        impl FnMut() -> Result<S, StageError> + Send + 'static,
        impl FnMut(RenderSettings) -> Result<C, StageError> + Send + 'static,
    >,
    (gate, side): (
        ReplayGate,
        SegmenterSide<S, impl FnMut() -> Result<S, StageError> + Send + 'static>,
    ),
    settings: Settings,
    lockstep: Option<Clock>,
) -> Result<Pipeline, StageError>
where
    D: Detect + 'static,
    L: Landmarks + 'static,
    S: Segment + Send + 'static,
    C: Cover + 'static,
{
    let Stages {
        detector,
        landmarker,
        segmenter,
        cover,
    } = stages;
    let policy = PolicyConfig::default();
    match lockstep {
        None => Pipeline::start(
            receiver,
            size,
            make_camera,
            detector,
            landmarker,
            segmenter,
            side,
            gate,
            cover,
            settings,
            LIMITS,
            policy,
            Arc::new(capture_now),
            Preview::On,
        ),
        Some(clock) => Pipeline::start_with_frame_wait(
            receiver,
            size,
            make_camera,
            detector,
            landmarker,
            segmenter,
            // Unreachable with `--background` (refused with `--lockstep`):
            // the run's one choice and preparation all the same.
            side,
            gate,
            cover,
            settings,
            lockstep::lockstep_limits(),
            policy,
            clock,
            Preview::On,
            lockstep::LOCKSTEP_FRAME_WAIT,
        ),
    }
}

fn spawn<T: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<JoinHandle<T>, Failure> {
    thread::Builder::new()
        .name(name.to_owned())
        .spawn(work)
        .map_err(|error| Failure::Setup(format!("cannot start the {name} thread: {error}")))
}

fn join<T>(handle: JoinHandle<T>, name: &str) -> Result<T, Failure> {
    handle
        .join()
        .map_err(|_| Failure::Setup(format!("the {name} thread panicked")))
}

/// What one run measured.
struct Measured {
    readings: Readings,
    delivered: Vec<u64>,
    feed: Feed,
    status: Status,
    ring_overwritten: u64,
    counts: Counts,
    /// The face-lost setting as the product's mapping resolved it.
    face_lost: FaceLostSetting,
    composes: Composes,
    calls: Calls,
    verdicts: Verdicts,
    /// The detect table, copied once after the stop.
    detects: Detects,
    /// Pictures the capture pool dropped (every slot held).
    pool_dropped: u64,
    /// Each replayed frame's target after the start frame's.
    targets: Vec<Duration>,
    /// What each stage's delay slept, copied once after the stop.
    slept: SleptByStage,
    /// What the injected faults did, copied once after the stop.
    faults: FaultReport,
    /// The run's start on the capture clock, for a stand request's time.
    t0: CaptureTime,
    /// What the export did; `None` without `--export-dir`.
    export: Option<ExportResult>,
    /// The matte's counts, copied once after its thread stopped; `None`
    /// without `--matte`.
    matte: Option<matte::MatteReport>,
    /// The product's segmenter's runs, timed, with the kind that ran, at
    /// most one per replayed frame; empty without `--background`.
    segmenter_runs: Vec<(SegmenterKind, Duration)>,
    /// The run's one choice of segmenter, for the summary's line on the
    /// kind at the end; `None` until `finished` sets it.
    choice: Option<Arc<SegmenterChoice>>,
    /// Multiclass preparations that returned a segmenter in the run.
    preparations: u32,
    /// From the run's first delivered frame to the first preparation's
    /// return, on the tool's clock; `None` when none returned.
    first_ready: Option<Duration>,
}

/// The frame lines and their totals; the lines are printed only with
/// `--frames`, the totals always.
fn frame_part(
    text: &mut String,
    options: &Options,
    measured: &Measured,
    first_sends: &[Option<frames::FirstSend>],
) -> FrameCounts {
    let section = frames::frame_lines(&FrameFacts {
        start_at: options.start_at,
        delivered: &measured.delivered,
        // Lateness is real time: with no targets a lockstep frame line
        // prints `-` for it.
        targets: match options.mode {
            Mode::Paced => &measured.targets,
            Mode::Lockstep => &[],
        },
        detects: &measured.detects,
        composes: measured.composes.calls(),
        first_sends,
        faults: measured
            .faults
            .given
            .then_some(measured.faults.by_frame.as_slice()),
    });
    if options.frames {
        frames::frame_section(text, &section);
        timeout_lines(text, &measured.readings.records);
    }
    frames::count_frames(&section, &measured.detects, measured.pool_dropped)
}

/// One `t<TAB><seen_ms>` line per row named `capture-timeout`, in row
/// order. Built from the rows, not the frame lines: a timeout belongs to no
/// clip frame.
fn timeout_lines(text: &mut String, records: &[Record]) {
    for read in records.iter().flatten() {
        if read.cause == Some(NeutralCause::CaptureTimeout) {
            text.push_str("t\t");
            text.push_str(&rows::ms(read.seen_at));
            text.push('\n');
        }
    }
}

/// The header, the rows, the frame section with `--frames`, and the
/// totals, as one text written after the run.
/// A lockstep run's header, frame lines and totals print no real time.
fn report(options: &Options, frames: usize, measured: &Measured) -> String {
    let mut text = String::new();
    rows::header(
        &mut text,
        &Header {
            options,
            frames,
            limits: match options.mode {
                Mode::Paced => LIMITS,
                Mode::Lockstep => lockstep::lockstep_limits(),
            },
            end_wait: end_wait(&LIMITS, &options.delays),
            face_lost: measured.face_lost,
            debug: cfg!(debug_assertions),
            clip_gaps: lockstep::clip_gaps(&measured.targets, LIMITS.capture_timeout),
        },
    );
    // Only a kind other than the default is named, so a default run's
    // report is what it was before the option existed.
    if options.mask_kind == MaskKind::ThreePanel {
        text.push_str("# mask kind: three-panel\n");
    }
    let records = &measured.readings.records;
    let plans = Plans {
        composes: measured.composes.calls(),
        verdicts: &measured.verdicts,
        calls: measured.calls,
    };
    let rows = rows::classify(records, &measured.delivered, &plans);
    let lockstep = options.mode == Mode::Lockstep;
    for (send, (record, row)) in records.iter().zip(&rows).enumerate() {
        let line = rows::row_line(send, record, row, &measured.delivered, &plans);
        text.push_str(&line);
        if let Some(ask) = &options.matte {
            let columns = matte::text::row_columns(record, row, &plans, ask.composite, lockstep);
            text.push_str(&columns);
        }
        text.push('\n');
    }
    let first_sends = rows::first_sends(&rows, plans.composes.len());
    let frame_counts = frame_part(&mut text, options, measured, &first_sends);
    rows::totals(
        &mut text,
        &Totals {
            rows: &rows,
            feed: measured.feed,
            status: measured.status,
            ring_overwritten: measured.ring_overwritten,
            copies: measured.readings.copies,
            cause_waits: measured.readings.cause_waits,
            counts: measured.counts,
            stopped: measured.readings.stopped_by,
            calls: measured.calls,
            verdicts_unrecorded: measured.verdicts.unrecorded,
            frames: frame_counts,
            delays: options.delays,
            slept: measured.slept,
            composes: plans.composes,
            first_sends: &first_sends,
            clip_frames: frames,
            faults: &measured.faults,
            records,
            delivered: &measured.delivered,
            verdicts: &measured.verdicts,
            t0: measured.t0,
            export: measured.export,
            matte: options
                .matte
                .as_ref()
                .map(|ask| (measured.matte.unwrap_or_default(), ask.composite)),
        },
    );
    if let Some(ask) = &options.background {
        let state = measured.status.background;
        // Only with `--multiclass`: the choice at the end and the
        // preparations.
        let end = ask
            .multiclass
            .as_ref()
            .and(measured.choice.as_ref())
            .map(|choice| MulticlassEnd {
                kind: choice.kind(),
                preparations: measured.preparations,
                first_ready: measured.first_ready,
            });
        let effect = (&measured.status.timing, end);
        background_lines(&mut text, state, records, &measured.segmenter_runs, effect);
    }
    text
}

/// The `--background` lines: the effect's state at the end, the sends
/// with a matte available among those whose status copy was exactly their
/// own (`mask_blurred_for`'s rule; a paced reader can take its copy after
/// a later send, and then the row is not counted either way), the first
/// such send, and the segmenter's runs. A frame sent again and a lost row
/// are not counted. The first send is its index in `records`, which counts
/// every send from 0, the neutral frame sent at start-up: send n is the
/// n-th after that neutral frame.
fn background_lines(
    text: &mut String,
    state: BackgroundState,
    records: &[Record],
    runs: &[(SegmenterKind, Duration)],
    (timing, end): (&Timing, Option<MulticlassEnd>),
) {
    let known: Vec<(usize, bool)> = records
        .iter()
        .enumerate()
        .filter_map(|(send, record)| {
            let read = record.as_ref().filter(|read| !read.resent)?;
            read.matte_available.map(|available| (send, available))
        })
        .collect();
    let with_matte = known.iter().filter(|(_, available)| *available).count();
    let first = known.iter().find(|(_, available)| *available);
    text.push_str(&format!("# background: {}\n", state_word(state)));
    text.push_str(&format!(
        "# sends with a matte available: {with_matte} of {} read exactly\n",
        known.len()
    ));
    effect_lines(text, timing, end);
    text.push_str(&match first {
        Some((send, _)) => format!("# first send with a matte available: {send}\n"),
        None => "# first send with a matte available: none\n".to_owned(),
    });
    let of_kind = |kind| {
        let kind_runs = runs.iter().filter(move |(ran, _)| *ran == kind);
        kind_runs.map(|(_, took)| *took)
    };
    if end.is_some() {
        let landscape = of_kind(SegmenterKind::Landscape);
        runs_line(text, "# segmenter runs, landscape:", landscape);
        let multiclass = of_kind(SegmenterKind::Multiclass);
        runs_line(text, "# segmenter runs, multiclass:", multiclass);
    } else {
        let all = runs.iter().map(|(_, took)| *took);
        runs_line(text, "# segmenter runs:", all);
    }
}

/// One line of segmenter runs after `label`: the count, and with a run
/// the median (of the middle two for an even count) and the maximum.
fn runs_line(text: &mut String, label: &str, runs: impl Iterator<Item = Duration>) {
    let mut sorted: Vec<Duration> = runs.collect();
    sorted.sort_unstable();
    let middle = sorted.len() / 2;
    let median = match sorted.len() {
        0 => None,
        n if n % 2 == 1 => Some(sorted[middle]),
        _ => Some((sorted[middle - 1] + sorted[middle]) / 2),
    };
    text.push_str(&match (median, sorted.last()) {
        (Some(median), Some(max)) => format!(
            "{label} {}, median {} ms, max {} ms\n",
            sorted.len(),
            rows::ms(median),
            rows::ms(*max)
        ),
        _ => format!("{label} 0\n"),
    });
}

/// What `--multiclass` reports at the end of a run: the choice's kind and
/// the preparations that returned, with the first one's time after the
/// run's first frame.
#[derive(Clone, Copy, Debug)]
struct MulticlassEnd {
    kind: SegmenterKind,
    preparations: u32,
    first_ready: Option<Duration>,
}

/// The background effect's frame counts from the final status copy
/// (`Timing::effect_frames` and `matte_frames`, the matte's sizes in
/// `garim_render::MATTE_SIZES`' order: landscape, then multiclass), the
/// caveat that they count this run's pace, and with `--multiclass`
/// (`end`) the kind the run ended on and the preparations: "multiclass"
/// when the choice still allows the model and a multiclass matte was
/// drawn, "landscape (not switched)" when it allows it and none was,
/// "landscape (fell back)" when the choice fell back.
fn effect_lines(text: &mut String, timing: &Timing, end: Option<MulticlassEnd>) {
    let [landscape, multiclass] = timing.matte_frames;
    let without = timing
        .effect_frames
        .saturating_sub(landscape.saturating_add(multiclass));
    text.push_str(&format!(
        "# effect frames: {}; with a matte: landscape {landscape}, multiclass {multiclass}; \
         without: {without}\n",
        timing.effect_frames
    ));
    text.push_str(&format!(
        "# matte gaps: {}; matte ages: {:?}\n",
        timing.matte_gaps, timing.matte_ages
    ));
    let [landscape_runs, multiclass_runs] = timing.matte_runs;
    text.push_str(&format!(
        "# matte runs: landscape {landscape_runs:?}, multiclass {multiclass_runs:?}\n"
    ));
    text.push_str(
        "# (counted at this run's pace: frames from disk and a sink that never blocks; \
         not a camera under a meeting app's load)\n",
    );
    if let Some(end) = end {
        let word = match (end.kind, multiclass > 0) {
            (SegmenterKind::Multiclass, true) => "multiclass",
            (SegmenterKind::Multiclass, false) => "landscape (not switched)",
            (SegmenterKind::Landscape, _) => "landscape (fell back)",
        };
        text.push_str(&format!("# segmenter kind at the end: {word}\n"));
        text.push_str(&match end.first_ready {
            Some(first) if end.preparations > 0 => format!(
                "# multiclass preparations: {} (first ready after {} ms)\n",
                end.preparations,
                rows::ms(first)
            ),
            _ => format!("# multiclass preparations: {}\n", end.preparations),
        });
    }
}

/// The background state as one word of the report.
fn state_word(state: BackgroundState) -> &'static str {
    match state {
        BackgroundState::Off => "off",
        BackgroundState::Starting => "starting",
        BackgroundState::Running => "running",
        BackgroundState::WaitingToRetry => "waiting-to-retry",
        BackgroundState::CannotRun => "cannot-run",
        BackgroundState::NotAnswering => "not-answering",
    }
}

fn run(args: &[String], out: &mut impl Write) -> Result<(), Failure> {
    // MEASURING BRANCH, never merged: `--halo-stills` leaves the words first.
    let (args, halo_stills) = args::halo_stills(args).map_err(Failure::Usage)?;
    let options = args::parse_args(&args).map_err(Failure::Usage)?;
    let halo = halo_start(&options, halo_stills.as_deref())?;
    let export_dir = options
        .export
        .as_ref()
        .map(|ask| export_dir(&ask.dir))
        .transpose()?;
    let (paths, times) = args::paths_and_times(&options)?;
    let (detector, landmarks, background_model) = sources(&options);
    check_models(&detector, &landmarks, background_model.as_ref())?;
    check_multiclass_file(&options)?;
    // Only with `--multiclass`; held until this function returns, on every
    // way out (`main` returns its exit code; nothing exits the process
    // before this guard drops).
    let _garims_lock = multiclass_source(&options)
        .map(|_| hold_garims_lock())
        .transpose()?;
    let segmenter = options
        .matte
        .as_ref()
        .map(|ask| segmenter_factory(&options.library, &ask.model, ask.kind))
        .transpose()?;
    let start = times[options.start_at];
    let offsets = times[options.start_at..]
        .iter()
        .map(|time| time.saturating_sub(start))
        .collect();
    let frames = paths.len();
    let halo_paths = halo.as_ref().map(|_| paths.clone());
    let measured = measure(&options, (paths, offsets), export_dir, segmenter)?;
    let text = report(&options, frames, &measured);
    out.write_all(text.as_bytes())?;
    if let (Some(halo), Some(paths)) = (halo, halo_paths) {
        out.write_all(halo.finish(&text, &paths).as_bytes())?;
    }
    // A stage that stopped the run is its cause, before a stall it led to.
    match (measured.readings.stopped_by, measured.feed.lockstep_end) {
        (Some(error), _) => Err(Failure::Stopped(error)),
        (None, Some(end)) => Err(Failure::Lockstep(end)),
        (None, None) => Ok(()),
    }
}

/// The `--matte` model's bytes, read once; a failure names the error's
/// kind, never the path.
fn read_matte_model(path: &str) -> Result<Arc<[u8]>, Failure> {
    std::fs::read(path).map(Arc::from).map_err(|error| {
        Failure::Setup(format!("cannot read the --matte model ({})", error.kind()))
    })
}

/// The segmenter's factory over the `--matte` model with the runtime the
/// detector's factory initialised from `library`; one runner is built and
/// dropped here, so a model that does not load stops the tool before the
/// run, as `check_models` does for the others.
fn segmenter_factory(
    library: &str,
    model: &str,
    kind: SegmenterKind,
) -> Result<matte::SegmenterFactory, Failure> {
    let bytes = read_matte_model(model)?;
    let runtime = garim_vision::runtime::onnx_runtime(std::path::Path::new(library))
        .map_err(|_| Failure::Setup("the runtime for --matte did not load".to_owned()))?;
    let make: matte::SegmenterFactory = Arc::new(move || {
        let mut runner = match kind {
            SegmenterKind::Landscape => garim_vision::hooks::MatteRunner::new(runtime, &bytes)?,
            SegmenterKind::Multiclass => {
                garim_vision::hooks::MatteRunner::new_multiclass(runtime, &bytes)?
            }
        };
        Ok(
            Box::new(move |input: &[f32], weights: &mut [f32]| runner.run(input, weights))
                as matte::Segmenter,
        )
    });
    make().map(drop).map_err(|error| {
        Failure::Setup(format!(
            "the --matte model could not be built ({})",
            error_words(error)
        ))
    })?;
    Ok(make)
}

/// The directory `--export-dir` names, checked before the pipeline starts
/// and before any file exists, resolved. The git variables are read only
/// here, only with the flag, and only as set or not: their values are
/// neither kept nor printed. A refusal prints fixed words, never the path.
fn export_dir(given: &str) -> Result<PathBuf, Failure> {
    let git_dir_set = std::env::var_os("GIT_DIR").is_some();
    let git_work_tree_set = std::env::var_os("GIT_WORK_TREE").is_some();
    export::checked_dir(given, git_dir_set, git_work_tree_set).map_err(export_refusal)
}

/// MEASURING BRANCH, never merged: the halo module started before the
/// replay when `GARIM_MEASURE_HALO=1` asks for it, its stills directory
/// checked as `--export-dir`'s is (empty, outside any work tree; a refusal
/// prints fixed words, never the path). `--halo-stills` without the
/// variable is refused.
fn halo_start(options: &Options, stills: Option<&str>) -> Result<Option<halo::Halo>, Failure> {
    if !halo::asked() {
        return match stills {
            Some(_) => Err(Failure::Usage(
                "--halo-stills needs GARIM_MEASURE_HALO=1".to_owned(),
            )),
            None => Ok(None),
        };
    }
    let git_dir_set = std::env::var_os("GIT_DIR").is_some();
    let git_work_tree_set = std::env::var_os("GIT_WORK_TREE").is_some();
    let dir = stills
        .map(|given| export::checked_dir(given, git_dir_set, git_work_tree_set))
        .transpose()
        .map_err(|refusal| Failure::Usage(format!("--halo-stills: {}", refusal.words())))?;
    let blur = options
        .background
        .as_ref()
        .is_some_and(|ask| ask.effect == garim_render::BackgroundEffect::Blur);
    Ok(Some(halo::start(blur, dir)))
}

/// A refused export directory as a usage failure: fixed words only.
fn export_refusal(refusal: export::Refusal) -> Failure {
    Failure::Usage(format!("--export-dir: {}", refusal.words()))
}

/// The arguments after the program name; one that is not UTF-8 is refused.
fn arguments() -> Result<Vec<String>, Failure> {
    utf8_words(std::env::args_os().skip(1).map(OsString::into_string))
}

/// The words, each UTF-8. One that is not is named by its position from 1,
/// never echoed: it may be a path.
fn utf8_words(
    words: impl IntoIterator<Item = Result<String, OsString>>,
) -> Result<Vec<String>, Failure> {
    words
        .into_iter()
        .enumerate()
        .map(|(at, word)| {
            word.map_err(|_| Failure::Usage(format!("argument {} is not UTF-8", at + 1)))
        })
        .collect()
}

fn main() -> ExitCode {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let result = arguments().and_then(|args| run(&args, &mut out));
    let flushed = out.flush();
    let result = match (result, flushed) {
        (Err(failure), _) => Err(failure),
        (Ok(()), flushed) => flushed.map_err(Failure::Output),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            // Nothing is left to report a failure to write this to.
            let _ = failure.report(&mut io::stderr().lock());
            ExitCode::from(failure.exit_status())
        }
    }
}

/// Appended to a failure once the export's writer had started, when the
/// directory may hold files: a first file can be partial with none counted
/// written. No path: the user named the directory.
const UNFINISHED: &str =
    "; the export directory may hold files of a run that did not finish: delete it";

/// `failure`, with [`UNFINISHED`] appended to a set-up failure when the
/// writer wrote a file or stopped on an error or a panic.
fn unfinished(failure: Failure, finished: Option<&Finished>) -> Failure {
    let may_hold = finished.is_some_and(|f| f.written > 0 || f.end != WriterEnd::Drained);
    match failure {
        Failure::Setup(reason) if may_hold => Failure::Setup(format!("{reason}{UNFINISHED}")),
        failure => failure,
    }
}

/// The export's queue and writer over the resolved directory, or neither
/// without `--export-dir`; nothing is created by this.
fn start_export(
    export: Option<(PathBuf, u64)>,
) -> Result<(Option<Exporter>, Option<Writer>), Failure> {
    let Some((dir, max_frames)) = export else {
        return Ok((None, None));
    };
    let (exporter, writer) = export::start(dir, max_frames).map_err(|error| {
        Failure::Setup(format!(
            "cannot start the replay-export thread ({})",
            error.kind()
        ))
    })?;
    Ok((Some(exporter), Some(writer)))
}

/// What the report says of the export, from the writer and the reader.
fn export_result(finished: Option<Finished>, seen: ExportSeen) -> Option<ExportResult> {
    let finished = finished?;
    Some(ExportResult {
        written: finished.written,
        past_limit: seen.past_limit,
        full: seen.full,
        lost: seen.lost,
        end: finished.end,
    })
}

/// Runs the replay with the export's writer started first and finished on
/// every way out, so no error returns while it may still write, and a
/// failed run says when the directory may hold files.
fn measure(
    options: &Options,
    (paths, offsets): (Vec<String>, Vec<Duration>),
    export_dir: Option<PathBuf>,
    segmenter: Option<matte::SegmenterFactory>,
) -> Result<Measured, Failure> {
    let max_frames = options.export.as_ref().map(|ask| ask.max_frames);
    let (exporter, writer) = start_export(export_dir.zip(max_frames))?;
    // Every way out of the replay has dropped the exporter, so the queue is
    // closed and the writer ends once it has written what was queued.
    let replayed = replay(options, (paths, offsets), exporter, segmenter);
    let finished = writer.map(Writer::finish);
    let mut measured = replayed.map_err(|failure| unfinished(failure, finished.as_ref()))?;
    measured.export = export_result(finished, measured.readings.export);
    Ok(measured)
}

/// Runs the replay of the clip at `paths` with the real stages; with
/// `--matte`, `segmenter` and, with `--composite blur`, the second cover's
/// artwork and the run's render settings.
fn replay(
    options: &Options,
    (paths, offsets): (Vec<String>, Vec<Duration>),
    export: Option<Exporter>,
    segmenter: Option<matte::SegmenterFactory>,
) -> Result<Measured, Failure> {
    let (replay, kept) = real_replay(options, (paths, offsets), segmenter)?;
    let measured = replay_with(options, replay, export)?;
    Ok(finished(measured, kept))
}

/// What a replay measured, with what the run kept of its segmenter: the
/// timed runs, the preparations that returned and when the first did
/// after the run's first delivered frame, and the run's one choice for
/// the summary.
fn finished(mut measured: Measured, kept: Kept) -> Measured {
    measured.segmenter_runs = std::mem::take(&mut *locked(&kept.runs));
    measured.preparations = kept.prepared.count.load(Ordering::Relaxed);
    // A delivery is stored as its time after `t0` in nanoseconds plus one
    // (0: not delivered).
    let first_frame = measured
        .delivered
        .iter()
        .filter(|&&at| at > 0)
        .min()
        .map_or(Duration::ZERO, |&at| Duration::from_nanos(at - 1));
    measured.first_ready = kept.prepared.first.get().map(|ready| {
        ready
            .checked_duration_since(measured.t0)
            .unwrap_or_default()
            .saturating_sub(first_frame)
    });
    measured.choice = Some(kept.choice);
    measured
}

/// The replay of the real stages, as the product builds them, and what the
/// run keeps of its segmenter stage; `Replay::choice` is the very choice
/// kept. Opens nothing and builds no model.
#[expect(
    clippy::type_complexity,
    reason = "the real stages' factories, named once for their one caller"
)]
fn real_replay(
    options: &Options,
    (paths, offsets): (Vec<String>, Vec<Duration>),
    segmenter: Option<matte::SegmenterFactory>,
) -> Result<
    (
        Replay<
            impl FnMut() -> Result<garim_vision::YunetDetector, StageError> + Send + 'static,
            impl FnMut() -> Result<garim_vision::Landmarker, StageError> + Send + 'static,
            impl FnMut() -> Result<TimedSegmenter<AnySegmenter>, StageError> + Send + 'static,
            impl FnMut(RenderSettings) -> Result<garim_render::FrameCover, StageError> + Send + 'static,
            impl FnMut() -> Result<TimedSegmenter<AnySegmenter>, StageError> + Send + 'static,
        >,
        Kept,
    ),
    Failure,
> {
    let artwork = artwork::load().map_err(|error| {
        Failure::Setup(format!(
            "the bundled artwork did not decode ({})",
            error_words(error)
        ))
    })?;
    let (detector, landmarks, background_model) = sources(options);
    let settings = run_settings(options, &artwork);
    // One run per replayed frame fits without growing (`TimedSegmenter`).
    let (segmenter_factory, preparation, kept) =
        segmenter_stage(options, background_model, offsets.len());
    let composite = options.matte.as_ref().filter(|ask| ask.composite);
    let matte = segmenter.map(|make| matte::MatteSetup {
        make,
        // Cloned before the artwork moves into the product's factory.
        composite: composite.map(|_| matte::CompositeParts {
            size: options.size,
            render: settings.render,
            covers: artwork.covers.clone(),
        }),
    });
    let replay = Replay {
        settings,
        clip: Clip::of_paths(paths),
        offsets,
        // The real detector, landmarker, segmenter and cover, as the
        // product builds them; the segmenter's every build fails without
        // `--background`, which the effect left off never asks for.
        stages: Stages {
            detector: yunet_factory(detector),
            landmarker: landmark_factory(landmarks),
            segmenter: segmenter_factory,
            cover: artwork::cover_factory(Ok(artwork), options.size),
        },
        signals: Arc::default(),
        guard: lockstep::GUARD,
        matte,
        choice: Arc::clone(&kept.choice),
        // One run is one source: a mark of its own.
        preparing: Arc::default(),
        preparation,
    };
    Ok((replay, kept))
}

/// What one replay runs: the clip and each replayed frame's time after the
/// start frame's, the stages, the settings, and what a lockstep feeder
/// waits on and for how long per frame.
struct Replay<FD, FL, FS, FC, FP> {
    clip: Clip,
    offsets: Vec<Duration>,
    stages: Stages<FD, FL, FS, FC>,
    settings: Settings,
    signals: Arc<Signals>,
    guard: Duration,
    /// `Some` with `--matte`.
    matte: Option<matte::MatteSetup>,
    /// The run's one choice of segmenter, the very one kept for the
    /// summary; handed to `Pipeline::start` with the mark and the
    /// preparation.
    choice: Arc<SegmenterChoice>,
    /// The source's one-preparation-at-a-time mark.
    preparing: Arc<Preparing>,
    /// The multiclass model's preparation; `Some` with `--multiclass`.
    preparation: Option<FP>,
}

/// Runs the replay and ends it in an order that leaves no send outside the
/// rows. Paced: the feeder's last frame and its margin, the pipeline's
/// stop (nothing is sent after it returns), the reader's drain, and only
/// then the capture camera's drop. Lockstep: the last frame's row, the
/// stop asked (what the loop reads afterwards is handed to nobody), the
/// capture camera's drop (which wakes the loop's wait), the stop, the
/// reader's drain.
fn replay_with<D, L, S, C>(
    options: &Options,
    replay: Replay<
        impl FnMut() -> Result<D, StageError> + Send + 'static,
        impl FnMut() -> Result<L, StageError> + Send + 'static,
        impl FnMut() -> Result<S, StageError> + Send + 'static,
        impl FnMut(RenderSettings) -> Result<C, StageError> + Send + 'static,
        impl FnMut() -> Result<S, StageError> + Send + 'static,
    >,
    export: Option<Exporter>,
) -> Result<Measured, Failure>
where
    D: Detect + 'static,
    L: Landmarks + 'static,
    S: Segment + Send + 'static,
    C: Cover + 'static,
{
    // Sends outnumber frames only by the neutral and repeated ones; each
    // cover call is at most one send.
    let capacity = replay.offsets.len() * 2 + 64;
    let run = (options.mode == Mode::Lockstep).then(|| LockstepRun::new(&replay));
    let pause: Pause = Arc::new(delay::sleep_and_time);
    let signals = run.as_ref().map(|run| Arc::clone(&run.signals));
    let recorders = Recorders::sized(
        replay.clip.frames,
        capacity,
        (options.delays, pause),
        &options.faults,
        signals.clone(),
    );
    let clock = run.as_ref().map(|run| lockstep::clock_of(&run.nanos));
    // Before the pipeline starts: an own matte thread signals that its
    // model is built, or stops the tool here. On every way out after this
    // the worker is stopped after the pipeline (its `Drop` on an error).
    let matte_run = match (replay.matte, &options.matte) {
        (Some(setup), Some(ask)) => {
            Some(matte::MatteRun::start(setup, ask).map_err(Failure::Setup)?)
        }
        _ => None,
    };
    let started = start(
        options.size,
        replay.settings,
        replay.stages,
        &recorders,
        (clock.clone(), matte_run.as_ref()),
        SegmenterSide::with_preparation(replay.choice, replay.preparing, replay.preparation),
    )?;
    let status = started.pipeline.status_handle();
    let (t0, now): (CaptureTime, Clock) = match clock {
        Some(clock) => (CaptureTime::from_duration(lockstep::LOCKSTEP_BASE), clock),
        None => (capture_now(), Arc::new(capture_now)),
    };
    let (reader, stopped) = spawn_reader(&started, (t0, now), signals, capacity, export)?;
    // No return until the reader is joined: a reader left running would
    // keep the export's queue open, and the writer's finish would wait on
    // it for ever.
    let clip = (replay.clip, replay.offsets);
    let fed = match run {
        None => feed_paced(options, started.pipeline, started.camera, clip, t0),
        Some(run) => Ok(feed_lockstep(
            options,
            started.pipeline,
            started.camera,
            clip,
            run,
        )),
    };
    stopped.store(true, Ordering::SeqCst);
    let readings = join(reader, "reader");
    // The pipeline has stopped (the feed ends with it): the matte thread is
    // stopped and joined next, and only then is anything read for the
    // report.
    let matte = matte_run
        .map(|run| run.finish(matte::MATTE_STOP_BOUND))
        .transpose()
        .map_err(Failure::Setup);
    let mut measured = collect(
        &recorders,
        fed?,
        readings?,
        &status,
        &started.observer,
        started.face_lost,
        t0,
    );
    measured.matte = matte?;
    Ok(measured)
}

/// The paced feeder on its own thread, then the pipeline's stop; the
/// capture camera stays open until [`collect`].
fn feed_paced(
    options: &Options,
    pipeline: Pipeline,
    camera: CaptureCamera,
    (clip, offsets): (Clip, Vec<Duration>),
    t0: CaptureTime,
) -> Result<Fed, Failure> {
    let feeder = Feeder {
        camera,
        clip,
        start_at: options.start_at,
        offsets,
        size: options.size,
        t0,
        end_wait: end_wait(&LIMITS, &options.delays),
        status: pipeline.status_handle(),
    };
    let fed =
        spawn("replay-feeder", move || feeder.run()).and_then(|feeder| join(feeder, "feeder"));
    pipeline.stop();
    fed
}

/// Starts the reader of `started`'s sends, with row times read from
/// `now` since `t0`; returns it with the flag that tells it the pipeline
/// has stopped.
fn spawn_reader(
    started: &Started,
    (t0, now): (CaptureTime, Clock),
    signals: Option<Arc<Signals>>,
    capacity: usize,
    export: Option<Exporter>,
) -> Result<(JoinHandle<Readings>, Arc<AtomicBool>), Failure> {
    let stopped = Arc::new(AtomicBool::new(false));
    let reader = Reader {
        observer: started.observer.clone(),
        status: started.pipeline.status_handle(),
        t0,
        now,
        signals,
        stopped: Arc::clone(&stopped),
        capacity,
        export,
    };
    // A closure that cannot start is dropped, and the exporter in it.
    let reader = spawn("replay-reader", move || reader.run())?;
    Ok((reader, stopped))
}

/// What a lockstep run adds to a replay: the clock's nanoseconds, the
/// signals the feeder waits on, and its wait per frame.
struct LockstepRun {
    nanos: Arc<AtomicU64>,
    signals: Arc<Signals>,
    guard: Duration,
}

impl LockstepRun {
    /// The clock is set to the base before the pipeline starts: the
    /// output thread reads it for its start-up frame.
    fn new<FD, FL, FS, FC, FP>(replay: &Replay<FD, FL, FS, FC, FP>) -> LockstepRun {
        let base = lockstep::nanos_of(lockstep::LOCKSTEP_BASE);
        LockstepRun {
            nanos: Arc::new(AtomicU64::new(base)),
            signals: Arc::clone(&replay.signals),
            guard: replay.guard,
        }
    }
}

/// The lockstep feeder on this thread, then the run's end.
fn feed_lockstep(
    options: &Options,
    pipeline: Pipeline,
    camera: CaptureCamera,
    (clip, offsets): (Clip, Vec<Duration>),
    run: LockstepRun,
) -> Fed {
    let feeder = lockstep::LockstepFeeder {
        camera,
        clip,
        start_at: options.start_at,
        offsets,
        size: options.size,
        clock: run.nanos,
        guard: run.guard,
        signals: Arc::clone(&run.signals),
        status: pipeline.status_handle(),
    };
    end_lockstep(pipeline, feeder.run(), &run.signals)
}

/// Ends a lockstep run: a stall's flag first (it releases a stage that
/// waits on it), the stop asked, the capture camera dropped (which wakes
/// the loop's wait for a frame), then the stop.
fn end_lockstep(pipeline: Pipeline, mut fed: Fed, signals: &Signals) -> Fed {
    if fed.feed.lockstep_end.is_some() {
        signals.stall();
    }
    pipeline.request_stop();
    fed.close_camera();
    pipeline.stop();
    fed
}

/// What the run left, once the pipeline has stopped and the reader has
/// drained: the capture camera of a paced run is dropped only here, after
/// the last send.
fn collect(
    recorders: &Recorders,
    mut fed: Fed,
    mut readings: Readings,
    status: &StatusHandle,
    observer: &SentObserver,
    face_lost: FaceLostSetting,
    t0: CaptureTime,
) -> Measured {
    fed.close_camera();
    let Fed {
        pool_dropped,
        delivered,
        feed,
        offsets,
        ..
    } = fed;
    // A fatal error that came after the last row the reader read is in the
    // final status only; one copy serves both the verdict and the totals.
    let last = status.status();
    readings.stopped_by = keep_fatal(readings.stopped_by, last.inference, last.output);
    let (composes, calls, verdicts) = recorders.take();
    // Each read once, together: a detached inference thread may still
    // write the counters and the detect table, and the frame lines, their
    // totals and the counts lines are all built from these copies.
    let faults = recorders.faults.report(delivered.len());
    let counts = Counts {
        faults: faults.given.then(|| recorders.faults.injected()),
        crops: verdicts.crops,
        ..recorders.counters.snapshot()
    };
    let detects = recorders.detects.copy();
    let slept = recorders.slept();
    Measured {
        readings,
        delivered,
        feed,
        status: last,
        ring_overwritten: observer.overwritten(),
        face_lost,
        counts,
        composes,
        calls,
        verdicts,
        detects,
        pool_dropped,
        targets: offsets,
        slept,
        faults,
        t0,
        export: None,
        matte: None,
        segmenter_runs: Vec::new(),
        choice: None,
        preparations: 0,
        first_ready: None,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use garim_app::pipeline::InferenceState;
    use garim_core::test_support::{
        FakeCover, fake_plan, fake_plan_standing, fixed_generation, run_cover,
    };
    use garim_core::{FrameBuffer, PixelFormat, PolicyOutput, Recovery, Stage, StageError};

    use garim_vision::CropSource;

    use super::*;
    use crate::delay::Delay;
    use crate::fault::Injected;

    /// Recorders with no delay and no fault asked: their pause is never
    /// called.
    fn test_recorders(frames: usize, composes: usize) -> Recorders {
        faulted_recorders(frames, composes, &FaultPlan::default())
    }

    /// Recorders with the faults of `plan` and no delay asked.
    fn faulted_recorders(frames: usize, composes: usize, plan: &FaultPlan) -> Recorders {
        let never: Pause = Arc::new(|_| panic!("no delay was asked"));
        Recorders::sized(frames, composes, (Delays::default(), never), plan, None)
    }

    /// A frame of `width` x `height` carrying `index` in its corner tags.
    fn tagged(width: u32, height: u32, index: u16) -> FrameBuffer {
        let size = FrameSize::new(width, height).unwrap();
        let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        let mut view = buffer.frame_mut();
        tag::write_tags(view.plane_mut().0, width as usize, height as usize, index);
        buffer
    }

    /// One call of `cover` on a Covered plan for `input`, into `out`
    /// filled with zeros first; returns what it wrote.
    fn draw(cover: &mut dyn Cover, input: &FrameBuffer, out: &mut FrameBuffer) -> Vec<u8> {
        let frame = input.frame(
            fixed_generation(1),
            0,
            CaptureTime::from_duration(Duration::ZERO),
        );
        let plan = fake_plan(frame.stamp(), PolicyOutput::Covered, &[]);
        out.frame_mut().plane_mut().0.fill(0);
        let _ = run_cover(cover, frame, &plan, out.frame_mut());
        out.frame_mut().plane_mut().0.to_vec()
    }

    #[test]
    fn the_wrapper_marks_after_the_inner_cover_with_its_call_index() {
        let (width, height) = (10, 4);
        let input = tagged(width, height, 3);
        let mut out = tagged(width, height, 0);
        let recorders = test_recorders(0, 8);
        let mut cover = marking(
            |()| Ok(FakeCover::marker()),
            Arc::clone(&recorders.log),
            recorders.cover_delay.clone(),
            None,
        )(())
        .unwrap();
        for sequence in 0..2 {
            let bytes = draw(&mut cover, &input, &mut out);
            let tags = tag::copy_tags(&bytes, width as usize, height as usize).unwrap();
            assert_eq!(tag::read_mark(&tags.mark), Some(sequence));
            assert!(tags.mark.chunks(4).all(|pixel| pixel[3] == 0xFF));
            // The corners are the inner cover's own pixels.
            for pattern in tags.patterns {
                assert!(
                    pattern
                        .chunks(4)
                        .all(|pixel| pixel == [0x5A, 0x5A, 0x5A, 0xFF])
                );
            }
        }
        let (composes, calls, _) = recorders.take();
        let sequences: Vec<u64> = composes.calls().iter().map(|call| call.sequence).collect();
        assert_eq!(sequences, [0, 1]);
        assert_eq!((calls.entered, calls.returned), (2, 2));
    }

    #[test]
    fn the_wrapper_writes_no_mark_on_an_inner_error_and_records_it() {
        let error = StageError {
            stage: Stage::Render,
            recovery: Recovery::Retry,
        };
        let input = tagged(10, 4, 3);
        let mut out = tagged(10, 4, 0);
        let recorders = test_recorders(0, 8);
        let mut cover = MarkingCover {
            inner: FakeCover::failing(error),
            log: Arc::clone(&recorders.log),
            delayer: recorders.cover_delay.clone(),
            matte: None,
        };
        let bytes = draw(&mut cover, &input, &mut out);
        assert!(bytes.iter().all(|&byte| byte == 0));
        let (composes, calls, _) = recorders.take();
        assert!(composes.calls()[0].inner_error);
        assert_eq!(
            (calls.entered, calls.returned, calls.inner_errors),
            (1, 1, 1)
        );
    }

    /// Counts `forget_mask_poses` and draws nothing.
    struct CountsForgets(u32);

    impl Cover for CountsForgets {
        fn cover(&mut self, _: &CoverInput<'_>, _: FrameMut<'_>) -> Result<(), StageError> {
            Ok(())
        }

        fn forget_mask_poses(&mut self) {
            self.0 += 1;
        }
    }

    /// The loop tells the cover it holds to forget its mask poses; the
    /// tool's wrapper passes that on to the product's cover inside it.
    #[test]
    fn the_marking_cover_forwards_forget() {
        let recorders = test_recorders(0, 8);
        let mut cover = MarkingCover {
            inner: CountsForgets(0),
            log: Arc::clone(&recorders.log),
            delayer: recorders.cover_delay.clone(),
            matte: None,
        };
        cover.forget_mask_poses();
        cover.forget_mask_poses();
        assert_eq!(cover.inner.0, 2);
    }

    fn flagged(sent: u64, blurred: bool) -> Status {
        Status {
            published_mask_blurred: blurred,
            ..status(sent)
        }
    }

    /// A copy that counted row 4 and nothing after it (`sent` 5) carries
    /// row 4's flag, whichever it is.
    #[test]
    fn a_row_whose_status_copy_is_exactly_its_own_prints_the_flag() {
        assert_eq!(mask_blurred_for(4, &flagged(5, true)), Some(true));
        assert_eq!(mask_blurred_for(4, &flagged(5, false)), Some(false));
    }

    /// A copy taken after a later send (its flag is that send's) or before
    /// row 4 was counted says nothing of row 4.
    #[test]
    fn a_row_after_a_later_send_prints_no_flag_word() {
        assert_eq!(mask_blurred_for(4, &flagged(6, true)), None);
        assert_eq!(mask_blurred_for(4, &flagged(6, false)), None);
        assert_eq!(mask_blurred_for(4, &flagged(4, true)), None);
    }

    /// Row 4's unmasked word comes from `published_unmasked`, never from
    /// its neighbour `published_mask_blurred`, under the same exactness
    /// rule (`sent == n + 1`).
    #[test]
    fn unmasked_for_reads_published_unmasked_not_mask_blurred() {
        let opposite = |sent, unmasked: bool| Status {
            published_mask_blurred: !unmasked,
            published_unmasked: unmasked,
            ..status(sent)
        };
        assert_eq!(unmasked_for(4, &opposite(5, true)), Some(true));
        assert_eq!(unmasked_for(4, &opposite(5, false)), Some(false));
        for sent in [4, 6] {
            assert_eq!(unmasked_for(4, &opposite(sent, true)), None);
            assert_eq!(unmasked_for(4, &opposite(sent, false)), None);
        }
    }

    /// The row's words are wired each to its own flag: with the two cover
    /// flags opposite, either way round, each lands in its own field.
    #[test]
    fn each_status_word_comes_from_its_own_flag() {
        let flags = |blurred, unmasked| {
            let words = words_for(
                4,
                &Status {
                    published_mask_blurred: blurred,
                    published_unmasked: unmasked,
                    matte_available: false,
                    ..status(5)
                },
            );
            (words.mask_blurred, words.unmasked, words.matte_available)
        };
        assert_eq!(flags(true, false), (Some(true), Some(false), Some(false)));
        assert_eq!(flags(false, true), (Some(false), Some(true), Some(false)));
    }

    #[test]
    fn the_usage_text_names_the_segmenter_kind() {
        let usage = USAGE.replace("\r\n", "\n").replace('\n', " ");
        for words in [
            "[--segmenter-kind landscape|multiclass (with --matte)]",
            "--segmenter-kind multiclass runs the multiclass model",
        ] {
            assert!(usage.contains(words), "{words}");
        }
    }

    /// The `--matte` factory builds each kind from its own model on the CPU
    /// provider, runs it on an input of that kind's length into weights in
    /// [0, 1], and refuses the other kind's model.
    #[test]
    fn the_matte_factory_builds_each_kind_from_its_model() {
        let Some(library) = std::env::var_os("GARIM_ONNXRUNTIME_TEST_LIBRARY") else {
            panic!("GARIM_ONNXRUNTIME_TEST_LIBRARY is not set");
        };
        let library = library.to_str().unwrap().to_owned();
        let models = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../models");
        let landscape = models
            .join("selfie_segmenter_landscape")
            .join(garim_app::install::SEGMENTER_FILE);
        let multiclass = models.join("selfie_multiclass/selfie_multiclass_256x256.onnx");
        let path = |path: &PathBuf| path.to_str().unwrap().to_owned();
        for (kind, model, other) in [
            (SegmenterKind::Landscape, &landscape, &multiclass),
            (SegmenterKind::Multiclass, &multiclass, &landscape),
        ] {
            let make = segmenter_factory(&library, &path(model), kind)
                .unwrap_or_else(|_| panic!("{kind:?}"));
            let mut run = make().unwrap();
            let input = vec![0.5; kind.input_len()];
            let mut weights = vec![-1.0; kind.len()];
            run(&input, &mut weights).unwrap();
            assert!(weights.iter().all(|w| (0.0..=1.0).contains(w)), "{kind:?}");
            assert!(
                segmenter_factory(&library, &path(other), kind).is_err(),
                "{kind:?} with the other kind's model"
            );
        }
    }

    #[test]
    fn the_usage_text_names_the_cover_blurred_column() {
        let usage = USAGE.replace("\r\n", "\n").replace('\n', " ");
        for words in [
            "<plans> <cause> <cover_blurred>   <cover_unmasked> <mask_light> <trailing|->",
            "<cover_blurred> is blurred when the cover drew a mask region of the frame as its blur, no when \
             it did not, - where the reader's status copy was not exactly that row's, on a lost row and on a \
             frame sent again;",
            "<cover_unmasked> is unmasked when the cover left a face of the frame without its mask or blur \
             (the health-mask style after the hold's first mask; also a standing picture kept with such a \
             face), no when it did not, - on a lost row, when the frame was sent again, or when the row's \
             status copy is not exact. It counts only a face the cover had a region for: a face shown under \
             \"show as is\", or one for which no region was planned, is not counted. In --lockstep the unknown \
             count must be 0; otherwise the count is incomplete and the run is not used. In --lockstep, \
             seconds are the sum, over the unmasked rows, of the gap from the row's own clip frame (row n is \
             the clip's frame n-1; row 0 is the start-up row and belongs to no frame) to the next frame in the \
             times file; rows x frame period only for a clip of constant rate. In a paced run a frame sent \
             again prints - though the face may still show, so the count is a lower bound there;",
            "<mask_light> is the scene light's value the cover drew the frame's masks with, four decimals \
             (0 where the plan drew no mask by a pose), - for a send no cover call made, ? where the call \
             cannot be told;",
        ] {
            assert!(usage.contains(words), "{words}");
        }
    }

    /// A cover that panics, as a cover with a bug would.
    struct Panicking;

    impl Cover for Panicking {
        fn cover(&mut self, _: &CoverInput<'_>, _: FrameMut<'_>) -> Result<(), StageError> {
            panic!("the inner cover panicked");
        }
    }

    #[test]
    fn a_panic_in_the_inner_cover_is_entered_and_not_returned() {
        let input = tagged(10, 4, 3);
        let mut out = tagged(10, 4, 0);
        let recorders = test_recorders(0, 8);
        let mut cover = MarkingCover {
            inner: Panicking,
            log: Arc::clone(&recorders.log),
            delayer: recorders.cover_delay.clone(),
            matte: None,
        };
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            draw(&mut cover, &input, &mut out)
        }));
        assert!(caught.is_err());
        let (composes, calls, _) = recorders.take();
        assert!(composes.calls().is_empty());
        assert_eq!((calls.entered, calls.returned), (1, 0));
    }

    #[test]
    fn a_call_number_past_sixteen_bits_writes_no_mark_and_counts_an_overflow() {
        let (width, height) = (10, 4);
        let input = tagged(width, height, 3);
        let mut out = tagged(width, height, 0);
        let recorders = test_recorders(0, 8);
        recorders.log.entered.store(65_536, Ordering::Relaxed);
        let mut cover = MarkingCover {
            inner: FakeCover::marker(),
            log: Arc::clone(&recorders.log),
            delayer: recorders.cover_delay.clone(),
            matte: None,
        };
        let bytes = draw(&mut cover, &input, &mut out);
        assert!(
            bytes[tag::MARK_AT..tag::MARK_AT + tag::PATTERN]
                .chunks(4)
                .all(|pixel| pixel == [0x5A, 0x5A, 0x5A, 0xFF])
        );
        let (_, calls, _) = recorders.take();
        assert_eq!(calls.overflow, 1);
    }

    #[test]
    fn planned_is_read_from_the_input_corners_on_a_non_square_frame() {
        let input = tagged(6, 4, 517);
        let mut out = tagged(6, 4, 0);
        let recorders = test_recorders(0, 8);
        let mut cover = MarkingCover {
            inner: FakeCover::marker(),
            log: Arc::clone(&recorders.log),
            delayer: recorders.cover_delay.clone(),
            matte: None,
        };
        draw(&mut cover, &input, &mut out);
        let (composes, _, _) = recorders.take();
        let call = composes.calls()[0];
        assert_eq!(call.planned, Some(517));
        assert_eq!(
            (call.policy, call.stand, call.regions),
            (PolicyOutput::Covered, None, 0)
        );
    }

    #[test]
    fn the_wrapper_copies_the_plans_stand_request_into_the_compose_record() {
        let (width, height) = (40, 30);
        let input = tagged(width, height, 2);
        let mut out = tagged(width, height, 0);
        let recorders = test_recorders(0, 8);
        let mut cover = MarkingCover {
            inner: FakeCover::marker(),
            log: Arc::clone(&recorders.log),
            delayer: recorders.cover_delay.clone(),
            matte: None,
        };
        let at = |ms| CaptureTime::from_duration(Duration::from_millis(ms));
        let frame = input.frame(fixed_generation(1), 2, at(40));
        let rect = garim_core::PixelRect {
            x: 10,
            y: 8,
            width: 16,
            height: 12,
        };
        let region = garim_core::CoverRegion::new(rect, None, None).unwrap();
        let standing = fake_plan_standing(frame.stamp(), PolicyOutput::Holding, &[region], at(7));
        let _ = run_cover(&mut cover, frame, &standing, out.frame_mut());
        let plain = fake_plan(frame.stamp(), PolicyOutput::Holding, &[region]);
        let _ = run_cover(&mut cover, frame, &plain, out.frame_mut());
        let (composes, _, _) = recorders.take();
        let stands: Vec<_> = composes.calls().iter().map(|call| call.stand).collect();
        assert_eq!(
            stands,
            [Some(garim_core::StandRequest { not_before: at(7) }), None]
        );
    }

    /// A detection the detector could have returned; its place does not
    /// matter to the wrapper.
    fn detection() -> Detection {
        let point = garim_core::LandmarkPoint { x: 5, y: 2 };
        let landmarks = garim_core::FaceLandmarks {
            right_eye: point,
            left_eye: point,
            nose_tip: point,
            mouth_right: point,
            mouth_left: point,
        };
        let rect = garim_core::PixelRect {
            x: 1,
            y: 1,
            width: 4,
            height: 2,
        };
        Detection::new(rect, 0.9, landmarks).unwrap()
    }

    /// A detector returning detections built before the call, or an error.
    struct FixedDetector {
        found: Vec<Detection>,
        fail: Option<StageError>,
    }

    impl Detect for FixedDetector {
        fn detect(&mut self, _: &Frame<'_>) -> Result<&[Detection], StageError> {
            match self.fail {
                Some(error) => Err(error),
                None => Ok(&self.found),
            }
        }
    }

    /// A detector that panics, as a detector with a bug would.
    struct PanickingDetector;

    impl Detect for PanickingDetector {
        fn detect(&mut self, _: &Frame<'_>) -> Result<&[Detection], StageError> {
            panic!("the inner detector panicked");
        }
    }

    /// One detect call on `input`; the number of detections it returned.
    fn detect_once(detector: &mut dyn Detect, input: &FrameBuffer) -> Result<usize, StageError> {
        let frame = input.frame(
            fixed_generation(1),
            0,
            CaptureTime::from_duration(Duration::ZERO),
        );
        detector.detect(&frame).map(<[Detection]>::len)
    }

    /// The frame line of `frame` in a clip of `frames`, each delivered at 0
    /// and composed by no call, from `detects`.
    fn frame_text(frames: usize, frame: usize, detects: &Detects) -> String {
        let section = frames::frame_lines(&frames::FrameFacts {
            start_at: 0,
            delivered: &vec![1; frames],
            targets: &vec![Duration::ZERO; frames],
            detects,
            composes: &[],
            first_sends: &[],
            faults: None,
        });
        frames::frame_line_text(&section.lines[frame])
    }

    #[test]
    fn the_detector_wrapper_records_the_count_after_the_inner_call() {
        let recorders = test_recorders(8, 0);
        let make = || {
            Ok(FixedDetector {
                found: vec![detection(), detection()],
                fail: None,
            })
        };
        let mut detector =
            seeing(make, recorders.seen(), recorders.detect_delay.clone(), None)().unwrap();
        assert_eq!(detect_once(&mut detector, &tagged(10, 4, 5)), Ok(2));
        let detects = recorders.detects.copy();
        for frame in 0..8 {
            let expected = (frame == 5).then_some(Detected::Count(2));
            assert_eq!(detects.of(frame), expected, "frame {frame}");
        }
        assert_eq!((detects.unrecorded, detects.twice), (0, 0));
        let counts = recorders.counters.snapshot();
        assert_eq!((counts.detect_entered, counts.detect_returned), (1, 1));
        assert_eq!(recorders.current.load(Ordering::Relaxed), 5);
        assert_eq!(frame_text(8, 5, &detects), "f\t5\t0.0\t0.0\t1\t2\t-\t-");
    }

    #[test]
    fn the_detector_wrapper_records_an_error() {
        let error = StageError {
            stage: Stage::Detect,
            recovery: Recovery::Retry,
        };
        let recorders = test_recorders(8, 0);
        let mut detector = SeeingDetector {
            inner: FixedDetector {
                found: vec![detection()],
                fail: Some(error),
            },
            seen: recorders.seen(),
            delayer: recorders.detect_delay.clone(),
            matte: None,
        };
        assert_eq!(detect_once(&mut detector, &tagged(10, 4, 3)), Err(error));
        let detects = recorders.detects.copy();
        assert_eq!(detects.of(3), Some(Detected::Error));
        let counts = recorders.counters.snapshot();
        assert_eq!((counts.detect_entered, counts.detect_returned), (1, 1));
        assert_eq!(frame_text(8, 3, &detects), "f\t3\t0.0\t0.0\terr\t-\t-\t-");
    }

    #[test]
    fn a_panic_in_detect_is_entered_and_not_returned() {
        let recorders = test_recorders(8, 0);
        let mut detector = SeeingDetector {
            inner: PanickingDetector,
            seen: recorders.seen(),
            delayer: recorders.detect_delay.clone(),
            matte: None,
        };
        let input = tagged(10, 4, 6);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            detect_once(&mut detector, &input)
        }));
        assert!(caught.is_err());
        let detects = recorders.detects.copy();
        assert_eq!(detects.of(6), Some(Detected::Entered));
        let counts = recorders.counters.snapshot();
        assert_eq!((counts.detect_entered, counts.detect_returned), (1, 0));
        assert_eq!(frame_text(8, 6, &detects), "f\t6\t0.0\t0.0\tpanic\t-\t-\t-");
    }

    /// A pause that sleeps nothing: it records each duration asked and
    /// reports it as slept.
    fn recording() -> (Pause, Arc<Mutex<Vec<Duration>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&log);
        let pause: Pause = Arc::new(move |asked| {
            kept.lock().unwrap().push(asked);
            asked
        });
        (pause, log)
    }

    fn delay_of(base_ms: u64, jitter_ms: u64) -> Delay {
        Delay {
            base: Duration::from_millis(base_ms),
            jitter: Duration::from_millis(jitter_ms),
        }
    }

    fn delayer(delay: Delay, seed: u64, stage: delay::Stage, pause: Pause) -> Delayer {
        Delayer::new(delay, seed, stage, pause, Arc::new(Slept::default()))
    }

    /// A detector that notes it was called and finds one face.
    struct NotingDetector {
        called: Arc<AtomicBool>,
        found: Vec<Detection>,
    }

    impl Detect for NotingDetector {
        fn detect(&mut self, _: &Frame<'_>) -> Result<&[Detection], StageError> {
            self.called.store(true, Ordering::SeqCst);
            Ok(&self.found)
        }
    }

    /// What the detect wrapper had recorded when its pause was called.
    #[derive(Debug, PartialEq)]
    struct AtPause {
        slot: Option<Detected>,
        entered: u64,
        returned: u64,
        current: u32,
        /// The shared landmark run count, reset for the new frame.
        runs: u8,
        inner_called: bool,
        asked: Duration,
    }

    #[test]
    fn the_detect_delay_is_slept_after_entered_and_before_the_real_call() {
        let recorders = test_recorders(8, 0);
        let called = Arc::new(AtomicBool::new(false));
        let seen_at_pause = Arc::new(Mutex::new(Vec::new()));
        let pause: Pause = {
            let (detects, counters) = (
                Arc::clone(&recorders.detects),
                Arc::clone(&recorders.counters),
            );
            let (current, called, log) = (
                Arc::clone(&recorders.current),
                Arc::clone(&called),
                Arc::clone(&seen_at_pause),
            );
            let runs = Arc::clone(&recorders.runs);
            Arc::new(move |asked| {
                let counts = counters.snapshot();
                log.lock().unwrap().push(AtPause {
                    slot: detects.copy().of(5),
                    entered: counts.detect_entered,
                    returned: counts.detect_returned,
                    current: current.load(Ordering::SeqCst),
                    runs: runs.load(Ordering::SeqCst),
                    inner_called: called.load(Ordering::SeqCst),
                    asked,
                });
                asked
            })
        };
        let delay = delay_of(50, 40);
        let mut detector = SeeingDetector {
            inner: NotingDetector {
                called: Arc::clone(&called),
                found: vec![detection()],
            },
            seen: recorders.seen(),
            delayer: delayer(delay, 7, delay::Stage::Detect, pause),
            matte: None,
        };
        // Left over from an earlier frame's landmark runs.
        recorders.runs.store(7, Ordering::SeqCst);
        assert_eq!(detect_once(&mut detector, &tagged(10, 4, 5)), Ok(1));
        let expected = AtPause {
            slot: Some(Detected::Entered),
            entered: 1,
            returned: 0,
            current: 5,
            runs: 0,
            inner_called: false,
            asked: delay::asked(delay, 7, delay::key(delay::Stage::Detect, Some(5), 0)),
        };
        assert_eq!(*seen_at_pause.lock().unwrap(), [expected]);
        assert_eq!(recorders.detects.copy().of(5), Some(Detected::Count(1)));
        let counts = recorders.counters.snapshot();
        assert_eq!((counts.detect_entered, counts.detect_returned), (1, 1));
        assert_eq!(detector.delayer.totals().calls, 1);
    }

    /// A landmarker that finds a face on every run.
    struct FoundLandmarks;

    impl Landmarks for FoundLandmarks {
        fn landmarks(
            &mut self,
            _: &Frame<'_>,
            _: LandmarkCrop,
            _: &mut [MeshPoint; MESH_POINTS],
        ) -> Result<f32, StageError> {
            Ok(5.0)
        }

        fn frame_done(&mut self) {}
    }

    /// One landmark run on `input`, which must succeed.
    fn landmarks_once(landmarker: &mut dyn Landmarks, input: &FrameBuffer) {
        assert!(landmark_run(landmarker, input).is_ok());
    }

    /// One landmark run on `input`.
    fn landmark_run(
        landmarker: &mut dyn Landmarks,
        input: &FrameBuffer,
    ) -> Result<f32, StageError> {
        let frame = input.frame(
            fixed_generation(1),
            0,
            CaptureTime::from_duration(Duration::ZERO),
        );
        let crop = LandmarkCrop::new([5.0, 2.0], [4.0, 4.0], 0.0).unwrap();
        let origin = MeshPoint {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        let mut points = [origin; MESH_POINTS];
        landmarker.landmarks(&frame, crop, &mut points)
    }

    #[test]
    fn the_landmark_delay_is_keyed_by_the_run_of_the_frame() {
        let recorders = test_recorders(8, 0);
        let (pause, log) = recording();
        let delay = delay_of(30, 20);
        let mut detector = seeing(
            || {
                Ok(FixedDetector {
                    found: Vec::new(),
                    fail: None,
                })
            },
            recorders.seen(),
            recorders.detect_delay.clone(),
            None,
        )()
        .unwrap();
        let mut landmarker = counted(
            || Ok(FoundLandmarks),
            recorders.seen(),
            delayer(delay, 3, delay::Stage::Landmarks, pause),
        )()
        .unwrap();
        for (frame, runs) in [(5, 2), (6, 1)] {
            let input = tagged(10, 4, frame);
            assert_eq!(detect_once(&mut detector, &input), Ok(0));
            for _ in 0..runs {
                landmarks_once(&mut landmarker, &input);
            }
        }
        let keyed = |frame, run| {
            delay::asked(
                delay,
                3,
                delay::key(delay::Stage::Landmarks, Some(frame), run),
            )
        };
        let asked = log.lock().unwrap().clone();
        assert_eq!(asked, [keyed(5, 0), keyed(5, 1), keyed(6, 0)]);
        assert_ne!(asked[0], asked[1]);
        let counts = recorders.counters.snapshot();
        assert_eq!((counts.landmark_entered, counts.landmark_returned), (3, 3));
        assert_eq!(
            (counts.landmark_builds, counts.landmark_failed_builds),
            (1, 0)
        );
    }

    #[test]
    fn the_landmark_run_count_saturates_at_255() {
        let recorders = test_recorders(8, 0);
        let (pause, log) = recording();
        let delay = delay_of(30, 20);
        let mut detector = SeeingDetector {
            inner: FixedDetector {
                found: Vec::new(),
                fail: None,
            },
            seen: recorders.seen(),
            delayer: recorders.detect_delay.clone(),
            matte: None,
        };
        let mut landmarker = CountedLandmarker {
            inner: FoundLandmarks,
            seen: recorders.seen(),
            delayer: delayer(delay, 3, delay::Stage::Landmarks, pause),
        };
        let input = tagged(10, 4, 5);
        assert_eq!(detect_once(&mut detector, &input), Ok(0));
        for _ in 0..300 {
            landmarks_once(&mut landmarker, &input);
        }
        let keyed = |run| delay::asked(delay, 3, delay::key(delay::Stage::Landmarks, Some(5), run));
        let expected: Vec<Duration> = (0..300_u32)
            .map(|run| keyed(u8::try_from(run).unwrap_or(u8::MAX)))
            .collect();
        assert_eq!(*log.lock().unwrap(), expected);
        assert_eq!(recorders.runs.load(Ordering::SeqCst), u8::MAX);
    }

    /// A landmarker whose runs return `results` in order (a present face
    /// after the last).
    struct ScriptedLandmarks(std::vec::IntoIter<Result<f32, StageError>>);

    impl Landmarks for ScriptedLandmarks {
        fn landmarks(
            &mut self,
            _: &Frame<'_>,
            _: LandmarkCrop,
            _: &mut [MeshPoint; MESH_POINTS],
        ) -> Result<f32, StageError> {
            self.0.next().unwrap_or(Ok(1.0))
        }

        fn frame_done(&mut self) {}
    }

    /// The detector wrapper over frames with no face, the landmark wrapper
    /// over a [`ScriptedLandmarks`] of `results`, and the gate wrapper, all
    /// writing to `recorders`.
    fn crop_stages(
        recorders: &Recorders,
        results: Vec<Result<f32, StageError>>,
    ) -> (
        SeeingDetector<FixedDetector>,
        CountedLandmarker<ScriptedLandmarks>,
        ReplayGate,
    ) {
        let detector = SeeingDetector {
            inner: FixedDetector {
                found: Vec::new(),
                fail: None,
            },
            seen: recorders.seen(),
            delayer: recorders.detect_delay.clone(),
            matte: None,
        };
        let landmarker = CountedLandmarker {
            inner: ScriptedLandmarks(results.into_iter()),
            seen: recorders.seen(),
            delayer: recorders.landmark_delay.clone(),
        };
        let gate = ReplayGate {
            counters: Arc::clone(&recorders.counters),
            verdicts: Arc::clone(&recorders.verdicts),
            current: Arc::clone(&recorders.current),
            product: MaskReady::new(),
            signals: recorders.signals.clone(),
        };
        (detector, landmarker, gate)
    }

    /// One landmark run on `input` with `crop`.
    fn run_on(
        landmarker: &mut dyn Landmarks,
        input: &FrameBuffer,
        crop: LandmarkCrop,
    ) -> Result<f32, StageError> {
        let frame = input.frame(
            fixed_generation(1),
            0,
            CaptureTime::from_duration(Duration::ZERO),
        );
        let origin = MeshPoint {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        landmarker.landmarks(&frame, crop, &mut [origin; MESH_POINTS])
    }

    /// A track detected at `(x, y, w, h)` with both eyes on one pixel, so
    /// its detection crop is upright and `upright_crop_of` builds it.
    fn upright_track(id: u32, (x, y, width, height): (i32, i32, u32, u32)) -> FaceTrack {
        let rect = garim_core::PixelRect {
            x,
            y,
            width,
            height,
        };
        let point = garim_core::LandmarkPoint { x: 5, y: 2 };
        let landmarks = garim_core::FaceLandmarks {
            right_eye: point,
            left_eye: point,
            nose_tip: point,
            mouth_right: point,
            mouth_left: point,
        };
        let observation = garim_core::Observation::Detected(landmarks);
        FaceTrack::new(garim_core::TrackId(id), rect, 0.9, observation).unwrap()
    }

    /// The product's detection crop of an `upright_track` at that box.
    fn upright_crop_of((x, y, width, height): (i32, i32, u32, u32)) -> LandmarkCrop {
        let (x, y, width, height) = (x as f32, y as f32, width as f32, height as f32);
        let centre = [x + 0.5 * width, y + 0.5 * height];
        LandmarkCrop::new(centre, [1.5 * width, 1.5 * height], 0.0).unwrap()
    }

    fn ask(gate: &ReplayGate, track: &FaceTrack) {
        let origin = MeshPoint {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        let size = FrameSize::new(10, 4).unwrap();
        gate.readiness(MaskKind::Dental, track, &[origin; MESH_POINTS], size);
    }

    fn source_in(recorders: &Recorders, frame: u16, track: u32) -> Option<CropSource> {
        locked(&recorders.verdicts)
            .of(frame, track)
            .and_then(|(_, _, source)| source)
    }

    #[test]
    fn a_nose_refusal_is_ready_by_mask_ready_and_refused_by_the_product() {
        let answer = |ready, ready_to_start| Readiness {
            ready,
            ready_to_start,
        };
        let (start, keep, no) = (
            answer(true, true),
            answer(true, false),
            answer(false, false),
        );
        assert!(nose_refused(start, no));
        assert!(nose_refused(keep, no));
        assert!(!nose_refused(no, no), "mask_ready's own refusal");
        assert!(!nose_refused(start, start));
        assert!(!nose_refused(keep, keep));
        // The product never answers ready where `mask_ready` does not.
        assert!(!nose_refused(start, keep));
    }

    /// `--mask-kind three-panel` reaches the settings the pipeline runs
    /// with (the pipeline hands the gate the kind of the settings each
    /// frame is planned under: `garim-app`'s inference tests), and the
    /// tool's gate asks the product's under the kind it is given. The
    /// face is the gate's telling face (`pipeline::tests`, frontal, 80 px
    /// between the eyes, centred at (256, 120) in a 512x288 frame, its
    /// detector's nose moved by (58, -29) to (315, 99), beside the outer
    /// eye): under the dental mask and outside the three-panel one, so it
    /// is ready under the first and refused, counted as a nose refusal,
    /// under the second.
    #[test]
    fn the_mask_kind_option_reaches_the_gate() {
        use garim_render::MaskKind;
        use garim_vision::hooks::{FaceSpec, plausible_face};
        let artwork = artwork::load().unwrap();
        let options = |flags: &str| {
            let line = format!(
                "--onnxruntime /o --model m --landmarks l --size 1280x720 --fps 30 {flags} a"
            );
            let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
            args::parse_args(&words).unwrap()
        };
        let default = run_settings(&options(""), &artwork).render.mask_kind;
        assert_eq!(default, MaskKind::Dental);
        let kind = run_settings(&options("--mask-kind three-panel"), &artwork)
            .render
            .mask_kind;
        assert_eq!(kind, MaskKind::ThreePanel);
        let size = FrameSize::new(512, 288).unwrap();
        let spec = FaceSpec {
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            centre: [256.0, 120.0],
            eye_distance: 80.0,
        };
        let (points, track) = plausible_face(spec, size).unwrap();
        let garim_core::Observation::Detected(mut five) = track.observation() else {
            panic!("a generated track is detected");
        };
        (five.nose_tip.x, five.nose_tip.y) = (315, 99);
        let observation = garim_core::Observation::Detected(five);
        let track = FaceTrack::new(track.id(), track.rect(), track.score(), observation).unwrap();
        let recorders = test_recorders(8, 0);
        let (_, _, gate) = crop_stages(&recorders, Vec::new());
        recorders.current.store(0, Ordering::Relaxed);
        let dental = gate.readiness(MaskKind::Dental, &track, &points, size);
        assert_eq!((dental.ready, dental.ready_to_start), (true, true));
        assert_eq!(recorders.counters.snapshot().gate_nose_refused, 0);
        let three_panel = gate.readiness(kind, &track, &points, size);
        assert_eq!(
            (three_panel.ready, three_panel.ready_to_start),
            (false, false)
        );
        assert_eq!(recorders.counters.snapshot().gate_nose_refused, 1);
    }

    /// The tool's gate asks the product's: the 20 px face of the generator
    /// in a 128x72 frame with its detector's nose moved 16 px up, off the
    /// shipped mask (`garim_vision::mask_ready` alone lets it start), is
    /// refused, counted as a nose refusal and printed `:uncovered`.
    #[test]
    fn the_replay_gate_answers_as_the_product_and_counts_a_nose_refusal() {
        use garim_vision::hooks::{FaceSpec, plausible_face};
        let size = FrameSize::new(128, 72).unwrap();
        let spec = FaceSpec {
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            centre: [64.0, 36.0],
            eye_distance: 20.0,
        };
        let (points, track) = plausible_face(spec, size).unwrap();
        let garim_core::Observation::Detected(mut five) = track.observation() else {
            panic!("a generated track is detected");
        };
        five.nose_tip.y -= 16;
        let observation = garim_core::Observation::Detected(five);
        let track = FaceTrack::new(track.id(), track.rect(), track.score(), observation).unwrap();
        let start = Readiness {
            ready: true,
            ready_to_start: true,
        };
        assert_eq!(garim_vision::mask_ready(&track, &points, size), start);
        let recorders = test_recorders(8, 0);
        let (_, _, gate) = crop_stages(&recorders, Vec::new());
        recorders.current.store(0, Ordering::Relaxed);
        let answer = gate.readiness(MaskKind::Dental, &track, &points, size);
        assert_eq!((answer.ready, answer.ready_to_start), (false, false));
        let counts = recorders.counters.snapshot();
        assert_eq!((counts.gate_calls, counts.gate_ready), (1, 0));
        assert_eq!(counts.gate_nose_refused, 1);
        let mut measured = measured();
        let mut composes = Composes::with_capacity(4);
        let region = plan::RegionPlan {
            track: Some(track.id().0),
            draw: plan::Draw::Blur,
        };
        composes.record(plan::Compose {
            sequence: 0,
            planned: Some(0),
            policy: PolicyOutput::Covered,
            stand: None,
            regions: 1,
            listed: [Some(region), None, None, None],
            inner_error: false,
            matte: None,
            mask_light: 0.0,
        });
        measured.calls = composes.counts(1);
        measured.composes = composes;
        measured.verdicts = recorders.take().2;
        measured.counts.gate_nose_refused = counts.gate_nose_refused;
        let text = report(&options(false), 3, &measured).replace("\r\n", "\n");
        let row = text.lines().find(|line| !line.starts_with('#')).unwrap();
        assert!(row.contains("\t1:blur:uncovered\t"), "{row}");
        let totals = "# gate: asked 1, ready 0, ready_to_start 0, nose test refused 1, verdicts unrecorded 0";
        assert!(text.lines().any(|line| line == totals), "{text}");
    }

    #[test]
    fn the_gate_records_the_source_of_the_run_it_was_asked_about() {
        let recorders = test_recorders(8, 0);
        let (mut detector, mut landmarker, gate) = crop_stages(&recorders, Vec::new());
        let (first, second) = ((2, 3, 10, 20), (30, 1, 8, 8));
        let (a, b) = (upright_track(1, first), upright_track(2, second));
        let input = tagged(10, 4, 5);
        assert_eq!(detect_once(&mut detector, &input), Ok(0));
        // Track 1's run cropped from its box; track 2's from elsewhere.
        let tracked = LandmarkCrop::new([31.0, 4.5], [12.0, 12.0], 0.0).unwrap();
        assert_eq!(
            run_on(&mut landmarker, &input, upright_crop_of(first)),
            Ok(1.0)
        );
        assert_eq!(run_on(&mut landmarker, &input, tracked), Ok(1.0));
        ask(&gate, &a);
        ask(&gate, &b);
        assert_eq!(source_in(&recorders, 5, 1), Some(CropSource::Detection));
        assert_eq!(source_in(&recorders, 5, 2), Some(CropSource::Tracked));
        let crops = locked(&recorders.verdicts).crops;
        assert_eq!((crops.detection, crops.tracked, crops.unpaired), (1, 1, 0));
    }

    #[test]
    fn a_target_that_was_not_present_takes_no_source_and_the_next_gets_its_own() {
        let recorders = test_recorders(8, 0);
        // A logit of exactly 0 is not present: the follower's test is the
        // strict `> 0.0`.
        let (mut detector, mut landmarker, gate) = crop_stages(&recorders, vec![Ok(0.0), Ok(1.0)]);
        let second = (30, 1, 8, 8);
        let b = upright_track(2, second);
        let input = tagged(10, 4, 5);
        assert_eq!(detect_once(&mut detector, &input), Ok(0));
        // Target 1 was not present: no gate call. Its crop is made equal
        // to track 2's detection crop, so a gate call paired with it would
        // read `detection`.
        let tracked = LandmarkCrop::new([31.0, 4.5], [12.0, 12.0], 0.0).unwrap();
        assert_eq!(
            run_on(&mut landmarker, &input, upright_crop_of(second)),
            Ok(0.0)
        );
        assert_eq!(run_on(&mut landmarker, &input, tracked), Ok(1.0));
        ask(&gate, &b);
        assert_eq!(source_in(&recorders, 5, 2), Some(CropSource::Tracked));
        assert_eq!(source_in(&recorders, 5, 1), None);
        let crops = locked(&recorders.verdicts).crops;
        assert_eq!((crops.detection, crops.tracked, crops.unpaired), (0, 1, 0));
    }

    #[test]
    fn the_run_table_is_cleared_when_the_detector_moves_to_a_new_frame() {
        let recorders = test_recorders(8, 0);
        let (mut detector, mut landmarker, gate) = crop_stages(&recorders, Vec::new());
        let shape = (2, 3, 10, 20);
        let five = tagged(10, 4, 5);
        assert_eq!(detect_once(&mut detector, &five), Ok(0));
        assert_eq!(
            run_on(&mut landmarker, &five, upright_crop_of(shape)),
            Ok(1.0)
        );
        assert!(!locked(&recorders.verdicts).runs.is_empty());
        // Frame 6 makes no landmark run: frame 5's crop must not stay.
        assert_eq!(detect_once(&mut detector, &tagged(10, 4, 6)), Ok(0));
        assert!(locked(&recorders.verdicts).runs.is_empty());
        // A late gate call under frame 5's key finds nothing to pair with.
        recorders.current.store(5, Ordering::Relaxed);
        ask(&gate, &upright_track(1, shape));
        assert_eq!(locked(&recorders.verdicts).crops.unpaired, 1);
    }

    #[test]
    fn no_crop_part_is_handed_on_after_the_stop() {
        let recorders = test_recorders(8, 0);
        let (mut detector, mut landmarker, _) = crop_stages(&recorders, Vec::new());
        let input = tagged(10, 4, 5);
        assert_eq!(detect_once(&mut detector, &input), Ok(0));
        let crop = upright_crop_of((2, 3, 10, 20));
        assert_eq!(run_on(&mut landmarker, &input, crop), Ok(1.0));
        let (_, _, verdicts) = recorders.take();
        assert!(verdicts.runs.is_empty());
        assert!(locked(&recorders.verdicts).runs.is_empty());
    }

    #[test]
    fn an_injected_or_real_landmark_error_records_no_run() {
        let plan = FaultPlan {
            landmarks: vec![(5, Fault::Error(Recovery::Retry))],
            ..FaultPlan::default()
        };
        let recorders = faulted_recorders(8, 0, &plan);
        let real = StageError {
            stage: Stage::Pose,
            recovery: Recovery::Restart,
        };
        let (mut detector, mut landmarker, gate) = crop_stages(&recorders, vec![Err(real)]);
        let shape = (2, 3, 10, 20);
        let track = upright_track(1, shape);
        for frame in [5, 6] {
            // Frame 5's first run is the injected error, frame 6's the
            // landmarker's own; neither leaves a run for the gate.
            let input = tagged(10, 4, frame);
            assert_eq!(detect_once(&mut detector, &input), Ok(0));
            assert!(run_on(&mut landmarker, &input, upright_crop_of(shape)).is_err());
            ask(&gate, &track);
        }
        assert_eq!(recorders.faults.injected().landmark_errors, 1);
        let crops = locked(&recorders.verdicts).crops;
        assert_eq!((crops.detection, crops.tracked, crops.unpaired), (0, 0, 2));
    }

    #[test]
    fn a_gate_call_without_a_run_is_unpaired_and_not_valid() {
        let recorders = test_recorders(8, 0);
        let (mut detector, _, gate) = crop_stages(&recorders, Vec::new());
        let input = tagged(10, 4, 5);
        assert_eq!(detect_once(&mut detector, &input), Ok(0));
        ask(&gate, &upright_track(1, (2, 3, 10, 20)));
        assert_eq!(source_in(&recorders, 5, 1), None);
        let crops = locked(&recorders.verdicts).crops;
        assert_eq!((crops.unpaired, crops.unrecorded), (1, 0));
        let mut measured = measured();
        measured.counts.crops = crops;
        let text = report(&options(false), 3, &measured);
        assert!(text.contains("# crops: detection 0, tracked 0, unrecorded 0, unpaired 1\n"));
        assert_eq!(
            text.lines().last(),
            Some("# NOT VALID: 1 gate calls had no landmark run to pair with")
        );
    }

    /// A cover that notes when it was called.
    struct NotingCover {
        events: Arc<Mutex<Vec<&'static str>>>,
    }

    impl Cover for NotingCover {
        fn cover(&mut self, _: &CoverInput<'_>, _: FrameMut<'_>) -> Result<(), StageError> {
            self.events.lock().unwrap().push("cover");
            Ok(())
        }
    }

    #[test]
    fn the_cover_delay_is_slept_before_the_real_cover() {
        let recorders = test_recorders(0, 8);
        let events = Arc::new(Mutex::new(Vec::new()));
        let asked_log = Arc::new(Mutex::new(Vec::new()));
        let pause: Pause = {
            let (events, asked_log, log) = (
                Arc::clone(&events),
                Arc::clone(&asked_log),
                Arc::clone(&recorders.log),
            );
            Arc::new(move |asked| {
                // Begun, not yet recorded as returned.
                assert_eq!(log.entered.load(Ordering::SeqCst), 1);
                assert!(locked(&log.table).calls().is_empty());
                events.lock().unwrap().push("pause");
                asked_log.lock().unwrap().push(asked);
                asked
            })
        };
        let delay = delay_of(400, 30);
        let inner_events = Arc::clone(&events);
        let mut cover = marking(
            move |()| {
                Ok(NotingCover {
                    events: Arc::clone(&inner_events),
                })
            },
            Arc::clone(&recorders.log),
            delayer(delay, 9, delay::Stage::Cover, pause),
            None,
        )(())
        .unwrap();
        draw(&mut cover, &tagged(10, 4, 3), &mut tagged(10, 4, 0));
        assert_eq!(*events.lock().unwrap(), ["pause", "cover"]);
        let keyed = delay::asked(delay, 9, delay::key(delay::Stage::Cover, Some(3), 0));
        assert_eq!(*asked_log.lock().unwrap(), [keyed]);
        let (composes, calls, _) = recorders.take();
        assert_eq!(composes.calls()[0].planned, Some(3));
        assert_eq!((calls.entered, calls.returned), (1, 1));
    }

    #[test]
    fn the_jitter_of_a_frame_is_the_same_whichever_frames_ran_and_after_a_rebuild() {
        // What frame 7's detect and its two landmark runs ask, after `before`.
        let asked_for_seven = |before: &[u16]| {
            let recorders = test_recorders(16, 0);
            let (detect_pause, detect_log) = recording();
            let (landmark_pause, landmark_log) = recording();
            let found = || {
                Ok(FixedDetector {
                    found: Vec::new(),
                    fail: None,
                })
            };
            let detect_delay = delayer(delay_of(10, 50), 42, delay::Stage::Detect, detect_pause);
            let landmark_delay =
                delayer(delay_of(5, 25), 42, delay::Stage::Landmarks, landmark_pause);
            let mut detectors = seeing(found, recorders.seen(), detect_delay, None);
            let mut landmarkers = counted(|| Ok(FoundLandmarks), recorders.seen(), landmark_delay);
            for &frame in before.iter().chain(&[7]) {
                // A rebuild before every frame, as after a panic.
                let (mut detector, mut landmarker) = (detectors().unwrap(), landmarkers().unwrap());
                let input = tagged(10, 4, frame);
                assert_eq!(detect_once(&mut detector, &input), Ok(0));
                landmarks_once(&mut landmarker, &input);
                landmarks_once(&mut landmarker, &input);
            }
            let detect = *detect_log.lock().unwrap().last().unwrap();
            let landmarks = landmark_log.lock().unwrap();
            (detect, landmarks[landmarks.len() - 2..].to_vec())
        };
        let alone = asked_for_seven(&[]);
        assert_eq!(asked_for_seven(&[1, 2]), alone);
        assert_eq!(asked_for_seven(&[3, 9, 11]), alone);
        // Frame 7's own keys, not a position in a stream.
        let keyed = |delay, stage, run| delay::asked(delay, 42, delay::key(stage, Some(7), run));
        assert_eq!(alone.0, keyed(delay_of(10, 50), delay::Stage::Detect, 0));
        let landmarks = delay_of(5, 25);
        let runs = [0, 1].map(|run| keyed(landmarks, delay::Stage::Landmarks, run));
        assert_eq!(alone.1, runs);
    }

    fn detect_faults(faults: Vec<(u16, Fault)>) -> FaultPlan {
        FaultPlan {
            detect: faults,
            ..FaultPlan::default()
        }
    }

    #[test]
    fn an_injected_detect_error_returns_the_products_error_without_calling_the_detector_and_finishes_the_frame_as_error()
     {
        let restart = Fault::Error(Recovery::Restart);
        let recorders = faulted_recorders(8, 0, &detect_faults(vec![(5, restart)]));
        let called = Arc::new(AtomicBool::new(false));
        let (pause, log) = recording();
        let mut detector = SeeingDetector {
            inner: NotingDetector {
                called: Arc::clone(&called),
                found: vec![detection()],
            },
            seen: recorders.seen(),
            delayer: delayer(delay_of(50, 0), 0, delay::Stage::Detect, pause),
            matte: None,
        };
        let expected = StageError {
            stage: Stage::Detect,
            recovery: Recovery::Restart,
        };
        assert_eq!(detect_once(&mut detector, &tagged(10, 4, 5)), Err(expected));
        assert!(!called.load(Ordering::SeqCst), "the real detector ran");
        assert!(log.lock().unwrap().is_empty(), "a delay was slept");
        let detects = recorders.detects.copy();
        assert_eq!(detects.of(5), Some(Detected::Error));
        let counts = recorders.counters.snapshot();
        assert_eq!((counts.detect_entered, counts.detect_returned), (1, 1));
        assert_eq!(frame_text(8, 5, &detects), "f\t5\t0.0\t0.0\terr\t-\t-\t-");
        // The next frame is the real detector's again, delay and all.
        assert_eq!(detect_once(&mut detector, &tagged(10, 4, 6)), Ok(1));
        assert!(called.load(Ordering::SeqCst));
        assert_eq!(log.lock().unwrap().len(), 1);
    }

    #[test]
    fn an_injected_detect_panic_panics_after_entered_and_leaves_the_frame_entered() {
        let recorders = faulted_recorders(8, 0, &detect_faults(vec![(6, Fault::Panic)]));
        let called = Arc::new(AtomicBool::new(false));
        let mut detector = SeeingDetector {
            inner: NotingDetector {
                called: Arc::clone(&called),
                found: Vec::new(),
            },
            seen: recorders.seen(),
            delayer: recorders.detect_delay.clone(),
            matte: None,
        };
        let input = tagged(10, 4, 6);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            detect_once(&mut detector, &input)
        }));
        assert!(caught.is_err());
        assert!(!called.load(Ordering::SeqCst));
        let detects = recorders.detects.copy();
        assert_eq!(detects.of(6), Some(Detected::Entered));
        let counts = recorders.counters.snapshot();
        assert_eq!((counts.detect_entered, counts.detect_returned), (1, 0));
        assert_eq!(recorders.faults.injected().detect_panics, 1);
    }

    /// A detector on frames with no face, and a landmarker over
    /// [`FoundLandmarks`] whose delay is slept through `pause`.
    fn stages(
        recorders: &Recorders,
        pause: Pause,
    ) -> (
        SeeingDetector<FixedDetector>,
        CountedLandmarker<FoundLandmarks>,
    ) {
        let detector = SeeingDetector {
            inner: FixedDetector {
                found: Vec::new(),
                fail: None,
            },
            seen: recorders.seen(),
            delayer: recorders.detect_delay.clone(),
            matte: None,
        };
        let landmarker = CountedLandmarker {
            inner: FoundLandmarks,
            seen: recorders.seen(),
            delayer: delayer(delay_of(30, 0), 3, delay::Stage::Landmarks, pause),
        };
        (detector, landmarker)
    }

    #[test]
    fn an_injected_landmark_error_counts_entered_returned_and_error_and_fails_only_the_first_run() {
        let plan = FaultPlan {
            landmarks: vec![(5, Fault::Error(Recovery::Retry))],
            ..FaultPlan::default()
        };
        let recorders = faulted_recorders(8, 0, &plan);
        let (pause, log) = recording();
        let (mut detector, mut landmarker) = stages(&recorders, pause);
        let input = tagged(10, 4, 5);
        assert_eq!(detect_once(&mut detector, &input), Ok(0));
        let expected = StageError {
            stage: Stage::Pose,
            recovery: Recovery::Retry,
        };
        assert_eq!(landmark_run(&mut landmarker, &input), Err(expected));
        assert_eq!(landmark_run(&mut landmarker, &input), Ok(5.0));
        let counts = recorders.counters.snapshot();
        assert_eq!(
            (
                counts.landmark_entered,
                counts.landmark_returned,
                counts.landmark_errors
            ),
            (2, 2, 1)
        );
        // The faulted run slept nothing; the second run is run 1.
        let keyed = delay::asked(
            delay_of(30, 0),
            3,
            delay::key(delay::Stage::Landmarks, Some(5), 1),
        );
        assert_eq!(*log.lock().unwrap(), [keyed]);
        assert_eq!(recorders.faults.injected().landmark_errors, 1);
    }

    #[test]
    fn an_injected_landmark_panic_is_entered_and_not_returned() {
        let plan = FaultPlan {
            landmarks: vec![(5, Fault::Panic)],
            ..FaultPlan::default()
        };
        let recorders = faulted_recorders(8, 0, &plan);
        let (pause, log) = recording();
        let (mut detector, mut landmarker) = stages(&recorders, pause);
        let input = tagged(10, 4, 5);
        assert_eq!(detect_once(&mut detector, &input), Ok(0));
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            landmark_run(&mut landmarker, &input)
        }));
        assert!(caught.is_err());
        let counts = recorders.counters.snapshot();
        assert_eq!((counts.landmark_entered, counts.landmark_returned), (1, 0));
        assert!(log.lock().unwrap().is_empty());
        assert_eq!(recorders.faults.injected().landmark_panics, 1);
    }

    /// The real cover as the product builds it, with this tool's settings
    /// (the mask style, the hold forced on), for frames of `size`, behind
    /// the wrapper.
    fn real_cover(
        size: FrameSize,
        recorders: &Recorders,
    ) -> MarkingCover<garim_render::FrameCover> {
        let artwork = artwork::load().unwrap();
        let render = settings(FaceLost::Blur, &artwork).render;
        let mut make = artwork::cover_factory(Ok(artwork), size);
        marking(
            move |()| make(render),
            Arc::clone(&recorders.log),
            recorders.cover_delay.clone(),
            None,
        )(())
        .unwrap()
    }

    /// The output of one cover call on clip frame `index` captured at `ms`
    /// (one generation), with one face region in the middle; `stand` adds
    /// a stand request that any frame of the run may honour. Returns what
    /// the call returned, the clip frame the output's corners show, and the
    /// output's bytes, filled with 0x5C before the call.
    fn cover_frame(
        cover: &mut dyn Cover,
        index: u16,
        ms: u64,
        stand: bool,
    ) -> (Result<(), StageError>, Option<u16>, Vec<u8>) {
        let (width, height) = (40, 30);
        let input = tagged(width, height, index);
        let at = |ms| CaptureTime::from_duration(Duration::from_millis(ms));
        let frame = input.frame(fixed_generation(1), u64::from(index), at(ms));
        let rect = garim_core::PixelRect {
            x: 10,
            y: 8,
            width: 16,
            height: 12,
        };
        let region = garim_core::CoverRegion::new(rect, None, None).unwrap();
        let plan = if stand {
            fake_plan_standing(frame.stamp(), PolicyOutput::Covered, &[region], at(0))
        } else {
            fake_plan(frame.stamp(), PolicyOutput::Covered, &[region])
        };
        let mut out = tagged(width, height, 0);
        out.frame_mut().plane_mut().0.fill(0x5C);
        let result = run_cover(cover, frame, &plan, out.frame_mut());
        let bytes = out.frame_mut().plane_mut().0.to_vec();
        let shown = match tag::copy_tags(&bytes, width as usize, height as usize)
            .map(|tags| tag::read_corners(&tags.patterns))
        {
            Some(tag::Corners::Index { index, .. }) => Some(index),
            _ => None,
        };
        (result, shown, bytes)
    }

    #[test]
    fn a_cover_error_is_returned_by_the_real_cover_and_no_later_stand_uses_a_frame_kept_before_it()
    {
        // garim-render pins the rule itself (`tests/covers/stand.rs`:
        // `no_stand_on_a_kept_frame_from_before_a_render_error`); this test
        // pins that the injected refusal reaches it through the real cover.
        let size = FrameSize::new(40, 30).unwrap();
        // The control: without the fault the set-up really stands, on the
        // last frame kept.
        let recorders = test_recorders(0, 8);
        let mut cover = real_cover(size, &recorders);
        assert_eq!(cover_frame(&mut cover, 1, 0, false).1, Some(1));
        assert_eq!(cover_frame(&mut cover, 2, 33, false).1, Some(2));
        let (result, shown, _) = cover_frame(&mut cover, 3, 66, true);
        assert_eq!(
            (result, shown),
            (Ok(()), Some(2)),
            "the control did not stand"
        );

        let plan = FaultPlan {
            cover: vec![2],
            ..FaultPlan::default()
        };
        let recorders = faulted_recorders(0, 8, &plan);
        let mut cover = real_cover(size, &recorders);
        assert_eq!(cover_frame(&mut cover, 1, 0, false).1, Some(1));
        let (result, _, bytes) = cover_frame(&mut cover, 2, 33, false);
        let refused = StageError {
            stage: Stage::Render,
            recovery: Recovery::Restart,
        };
        assert_eq!(result, Err(refused));
        assert!(
            bytes.iter().all(|&byte| byte == 0x5C),
            "the output was written"
        );
        // Drawn live, not stood on frame 1, kept before the refusal.
        let (result, shown, _) = cover_frame(&mut cover, 3, 66, true);
        assert_eq!((result, shown), (Ok(()), Some(3)));
        let (composes, calls, _) = recorders.take();
        let flags: Vec<(Option<u16>, bool)> = composes
            .calls()
            .iter()
            .map(|call| (call.planned, call.inner_error))
            .collect();
        assert_eq!(flags, [(Some(1), false), (Some(2), true), (Some(3), false)]);
        assert_eq!((calls.inner_errors, calls.refusal_failed), (1, 0));
    }

    /// A cover that refuses an output of another size than its input, as
    /// the real cover does, and otherwise draws nothing.
    struct SizeChecking;

    impl Cover for SizeChecking {
        fn cover(&mut self, input: &CoverInput<'_>, out: FrameMut<'_>) -> Result<(), StageError> {
            if out.size() != input.frame().size() {
                return Err(StageError {
                    stage: Stage::Render,
                    recovery: Recovery::Restart,
                });
            }
            Ok(())
        }
    }

    #[test]
    fn the_fault_tables_survive_a_rebuild_of_the_wrappers() {
        let plan = FaultPlan {
            detect: vec![
                (3, Fault::Error(Recovery::Retry)),
                (4, Fault::Error(Recovery::Retry)),
            ],
            cover: vec![1, 2],
            ..FaultPlan::default()
        };
        let recorders = faulted_recorders(8, 8, &plan);
        let mut detectors = seeing(
            || {
                Ok(NotingDetector {
                    called: Arc::new(AtomicBool::new(false)),
                    found: Vec::new(),
                })
            },
            recorders.seen(),
            recorders.detect_delay.clone(),
            None,
        );
        assert!(detect_once(&mut detectors().unwrap(), &tagged(10, 4, 3)).is_err());
        let mut rebuilt = detectors().unwrap();
        // Fired once: the same frame again is the real detector's.
        assert_eq!(detect_once(&mut rebuilt, &tagged(10, 4, 3)), Ok(0));
        assert!(detect_once(&mut rebuilt, &tagged(10, 4, 4)).is_err());
        let mut covers = marking(
            |()| Ok(SizeChecking),
            Arc::clone(&recorders.log),
            recorders.cover_delay.clone(),
            None,
        );
        let mut out = tagged(10, 4, 0);
        assert!(draw_result(&mut covers(()).unwrap(), &tagged(10, 4, 1), &mut out).is_err());
        let mut rebuilt = covers(()).unwrap();
        assert!(draw_result(&mut rebuilt, &tagged(10, 4, 1), &mut out).is_ok());
        assert!(draw_result(&mut rebuilt, &tagged(10, 4, 2), &mut out).is_err());
        let report = recorders.faults.report(8);
        assert_eq!(report.kinds[0], (2, 2));
        assert_eq!(report.kinds[4], (2, 2));
    }

    /// One call of `cover` on a Covered plan for `input`, into `out`.
    fn draw_result(
        cover: &mut dyn Cover,
        input: &FrameBuffer,
        out: &mut FrameBuffer,
    ) -> Result<(), StageError> {
        let frame = input.frame(
            fixed_generation(1),
            0,
            CaptureTime::from_duration(Duration::ZERO),
        );
        let plan = fake_plan(frame.stamp(), PolicyOutput::Covered, &[]);
        run_cover(cover, frame, &plan, out.frame_mut())
    }

    #[test]
    fn a_cover_that_accepts_the_refused_view_counts_refusal_failed_and_is_not_valid() {
        let plan = FaultPlan {
            cover: vec![3],
            ..FaultPlan::default()
        };
        let recorders = faulted_recorders(0, 8, &plan);
        let (pause, log) = recording();
        let mut cover = MarkingCover {
            inner: FakeCover::writes_nothing(),
            log: Arc::clone(&recorders.log),
            delayer: delayer(delay_of(400, 0), 0, delay::Stage::Cover, pause),
            matte: None,
        };
        let result = draw_result(&mut cover, &tagged(10, 4, 3), &mut tagged(10, 4, 0));
        let expected = StageError {
            stage: Stage::Render,
            recovery: Recovery::Retry,
        };
        assert_eq!(result, Err(expected));
        assert!(log.lock().unwrap().is_empty(), "a delay was slept");
        let (composes, calls, _) = recorders.take();
        assert!(composes.calls()[0].inner_error);
        assert_eq!(
            (calls.entered, calls.returned, calls.refusal_failed),
            (1, 1, 1)
        );
        let fed = rows::Feed {
            delivered: 1,
            ..rows::Feed::default()
        };
        let verdict = rows::verdict(
            &[],
            0,
            &Counts::default(),
            &fed,
            &calls,
            &FrameCounts::default(),
        );
        assert_eq!(
            verdict,
            "# NOT VALID: 1 injected cover errors were not refused by the cover"
        );
    }

    #[test]
    fn the_not_returned_note_leaves_out_injected_panics() {
        let none = Delay::default();
        let asked = delays(delay_of(50, 0), none, none);
        let injected = |detect_panics, landmark_panics| Injected {
            detect_panics,
            landmark_errors: 0,
            landmark_panics,
        };
        let note = |detect, landmarks, faults| {
            let mut options = options(false);
            options.delays = asked;
            let mut measured = measured();
            measured.counts.faults = Some(faults);
            (
                measured.counts.detect_entered,
                measured.counts.detect_returned,
            ) = detect;
            (
                measured.counts.landmark_entered,
                measured.counts.landmark_returned,
            ) = landmarks;
            let text = report(&options, 3, &measured).replace("\r\n", "\n");
            text.lines()
                .find(|line| line.starts_with("# note: at the stop"))
                .map(str::to_owned)
        };
        assert_eq!(note((3, 1), (4, 2), injected(1, 1)), Some(note_words(1, 1)));
        assert_eq!(note((2, 1), (2, 1), injected(1, 1)), None);
        // Each stage subtracts its own injected panics, not the other's.
        assert_eq!(note((3, 1), (4, 2), injected(1, 0)), Some(note_words(1, 2)));
    }

    #[test]
    fn the_gate_note_is_printed_before_the_load_check() {
        let mut measured = measured();
        measured.counts.gate_calls = 0;
        measured.counts.landmark_errors = 1;
        measured.counts.faults = Some(Injected {
            landmark_errors: 1,
            ..Injected::default()
        });
        let text = report(&options(false), 3, &measured).replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[lines.len() - 3..],
            [
                "# note: the gate was never asked: every landmark run failed, all of them injected",
                "# load check: fed late by 0.0 ms on average (max 0.0 ms), 1 of 2 delivered frames never reached the detector",
                "# valid",
            ],
            "{text}"
        );
    }

    #[test]
    fn the_end_wait_grows_with_the_delays_asked() {
        let ms = Duration::from_millis;
        assert_eq!(end_wait(&LIMITS, &Delays::default()), ms(433));
        let delays = Delays {
            detect: delay_of(50, 40),
            landmarks: delay_of(30, 10),
            cover: delay_of(400, 0),
            seed: 7,
        };
        // 333 + 100 + 2 x (90 + 2 x 40) + 2 x 400.
        assert_eq!(end_wait(&LIMITS, &delays), ms(1573));
    }

    /// The not-returned note of a report with `delays` asked and `detect`
    /// and `landmarks` (entered, returned); checked to be at most one line,
    /// just before the load check.
    fn note_of(delays: Delays, detect: (u64, u64), landmarks: (u64, u64)) -> Option<String> {
        let mut options = options(false);
        options.delays = delays;
        let mut measured = measured();
        (
            measured.counts.detect_entered,
            measured.counts.detect_returned,
        ) = detect;
        (
            measured.counts.landmark_entered,
            measured.counts.landmark_returned,
        ) = landmarks;
        let text = report(&options, 3, &measured).replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        let notes: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|line| line.starts_with("# note: at the stop"))
            .collect();
        assert!(notes.len() <= 1, "{text}");
        if let Some(&line) = notes.first() {
            assert_eq!(lines[lines.len() - 3], line, "{text}");
        }
        notes.first().map(|line| (*line).to_owned())
    }

    fn note_words(detect: u64, landmarks: u64) -> String {
        format!(
            "# note: at the stop {detect} detect calls and {landmarks} landmark runs had not returned \
             (asleep in a delay or panicked; they read as panics in the counts; \
             the counts are read once and can lag a detached call by one)"
        )
    }

    fn delays(detect: Delay, landmarks: Delay, cover: Delay) -> Delays {
        Delays {
            detect,
            landmarks,
            cover,
            seed: 0,
        }
    }

    #[test]
    fn calls_not_returned_at_the_stop_are_noted_when_delays_were_asked() {
        let none = Delay::default();
        let open = ((3, 1), (4, 3));
        let note = |asked: Delays| note_of(asked, open.0, open.1);
        assert_eq!(note(Delays::default()), None);
        let detect = delays(delay_of(50, 0), none, none);
        assert_eq!(note(detect), Some(note_words(2, 1)));
        let cover = delays(none, none, delay_of(400, 0));
        assert_eq!(note(cover), Some(note_words(2, 1)));
        // A delay asked whose calls all returned notes nothing.
        assert_eq!(note_of(cover, (1, 1), (1, 1)), None);
    }

    #[test]
    fn a_panicked_call_in_a_delayed_run_is_noted_as_asleep_or_panicked() {
        let none = Delay::default();
        let asked = delays(delay_of(50, 0), none, none);
        assert_eq!(note_of(asked, (2, 1), (1, 1)), Some(note_words(1, 0)));
    }

    #[test]
    fn the_note_gives_each_stages_real_count_whatever_delay_was_asked() {
        let none = Delay::default();
        let landmarks_only = delays(none, delay_of(0, 5), none);
        assert_eq!(
            note_of(landmarks_only, (2, 1), (1, 1)),
            Some(note_words(1, 0))
        );
        let detect_only = delays(delay_of(50, 0), none, none);
        assert_eq!(note_of(detect_only, (1, 1), (4, 2)), Some(note_words(0, 2)));
        // No delay asked: a panic is only a panic, and no note is printed.
        assert_eq!(note_of(Delays::default(), (2, 1), (4, 2)), None);
    }

    #[test]
    fn a_detect_on_a_frame_without_a_readable_index_is_counted_unrecorded() {
        let recorders = test_recorders(8, 0);
        let mut detector = SeeingDetector {
            inner: FixedDetector {
                found: Vec::new(),
                fail: None,
            },
            seen: recorders.seen(),
            delayer: recorders.detect_delay.clone(),
            matte: None,
        };
        let size = FrameSize::new(10, 4).unwrap();
        let untagged = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        assert_eq!(detect_once(&mut detector, &untagged), Ok(0));
        let detects = recorders.detects.copy();
        assert_eq!(detects.unrecorded, 1);
        assert!((0..8).all(|frame| detects.of(frame).is_none()));
        let section = frames::frame_lines(&frames::FrameFacts {
            start_at: 0,
            delivered: &[1; 8],
            targets: &[Duration::ZERO; 8],
            detects: &detects,
            composes: &[],
            first_sends: &[],
            faults: None,
        });
        let counts = frames::count_frames(&section, &detects, 0);
        assert_eq!(
            frames::frame_verdict(&counts).as_deref(),
            Some("# NOT VALID: 1 detect calls were not recorded")
        );
    }

    fn options(frames: bool) -> Options {
        Options {
            library: "l".into(),
            model: "m".into(),
            landmarks: "k".into(),
            size: FrameSize::new(WIDTH, HEIGHT).unwrap(),
            clock: args::Clock::Fps(30.0),
            paths: vec!["a".into(); 3],
            list: None,
            start_at: 0,
            face_lost: FaceLost::Blur,
            frames,
            delays: Delays::default(),
            faults: FaultPlan::default(),
            export: None,
            mode: args::Mode::Paced,
            matte: None,
            background: None,
            mask_kind: MaskKind::Dental,
        }
    }

    /// What the reader keeps of a sent frame showing `index`, marked `mark`.
    fn sent_tags(index: u16, mark: u16) -> tag::Tags {
        let (width, height) = (10, 3);
        let mut bytes = vec![0x40; width * height * 4];
        tag::write_tags(&mut bytes, width, height, index);
        tag::write_mark(&mut bytes, mark);
        tag::copy_tags(&bytes, width, height).unwrap()
    }

    fn status(sent: u64) -> Status {
        Status {
            published: None,
            fallback: None,
            published_stood: false,
            published_mask_blurred: false,
            published_unmasked: false,
            background: garim_app::pipeline::BackgroundState::Off,
            matte_available: false,
            background_waiting: false,
            capture: None,
            capture_standing: None,
            inference: InferenceState::Running,
            detector_gone: None,
            output: None,
            running: false,
            sent,
            neutral_sent: 0,
            neutral_cause: None,
            neutral_at: 0,
            neutral_causes: garim_app::pipeline::NeutralCounts::ZERO,
            not_sent: 0,
            refused_runs: 0,
            refused_in_run: 0,
            dropped_pairs: 0,
            capture_timeouts: 0,
            late: 0,
            composed: None,
            composed_frames: 0,
            transport_start: None,
            timing: garim_app::pipeline::Timing::ZERO,
        }
    }

    /// A three-frame clip: frame 0 delivered at 0, detected once and
    /// composed by call 0, sent live as send 0; frame 1 delivered at 33 ms
    /// and never detected; frame 2 skipped by the feeder.
    fn measured() -> Measured {
        let ms = Duration::from_millis;
        let read = rows::Read {
            seen_at: ms(50),
            resent: false,
            policy: PolicyOutput::Covered,
            fallback: None,
            tags: Some(sent_tags(0, 0)),
            cause: None,
            mask_blurred: None,
            unmasked: None,
            matte_available: None,
        };
        let mut composes = Composes::with_capacity(4);
        composes.record(plan::Compose {
            sequence: 0,
            planned: Some(0),
            policy: PolicyOutput::Covered,
            stand: None,
            regions: 0,
            listed: [None; plan::MOST_REGIONS],
            inner_error: false,
            matte: None,
            mask_light: 0.0,
        });
        let calls = composes.counts(1);
        let table = plan::DetectTable::with_frames(3);
        table.enter(0);
        table.finish(0, Detected::count(1));
        Measured {
            readings: Readings {
                records: vec![Some(read)],
                copies: Copies::default(),
                stopped_by: None,
                cause_waits: 0,
                export: ExportSeen::default(),
            },
            delivered: vec![1, 33_000_001, 0],
            feed: rows::Feed {
                delivered: 2,
                timeouts_at_last_delivery: Some(0),
                ..rows::Feed::default()
            },
            status: status(1),
            ring_overwritten: 0,
            counts: Counts {
                gate_calls: 1,
                landmark_entered: 1,
                landmark_returned: 1,
                detect_entered: 1,
                detect_returned: 1,
                ..Counts::default()
            },
            face_lost: FaceLostSetting::StrongBlur,
            composes,
            calls,
            verdicts: Verdicts::with_frames(3),
            detects: table.copy(),
            pool_dropped: 0,
            targets: vec![Duration::ZERO, ms(33), ms(66)],
            slept: SleptByStage::default(),
            faults: FaultReport::default(),
            t0: CaptureTime::from_duration(Duration::ZERO),
            export: None,
            matte: None,
            segmenter_runs: Vec::new(),
            choice: None,
            preparations: 0,
            first_ready: None,
        }
    }

    #[test]
    fn without_the_frames_flag_the_output_has_no_frame_line() {
        let text = report(&options(false), 3, &measured()).replace("\r\n", "\n");
        let body: Vec<&str> = text.lines().filter(|line| !line.starts_with('#')).collect();
        assert_eq!(
            body,
            ["0\t50.0\tlive\tcovered\t-\t0\t50.0\t0\t4\t0\t0\tnone\t-\t-\t-\t0.0000\t-"]
        );
        assert!(!text.contains("# frame columns:"));
        let totals: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("# frame totals: "))
            .collect();
        assert_eq!(totals.len(), 1);
        assert!(totals[0].starts_with("# frame totals: delivered 2, not detected 1,"));
        assert_eq!(text.lines().last(), Some("# valid"));
    }

    /// The line after `# status:` in the report of `measured`.
    fn line_after_status(measured: &Measured) -> String {
        let text = report(&options(false), 3, measured).replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        let at = lines
            .iter()
            .position(|line| line.starts_with("# status: "))
            .unwrap();
        lines[at + 1].to_owned()
    }

    #[test]
    fn the_capture_timeouts_line_prints_the_total_and_the_count_after_the_last_delivery() {
        let mut measured = measured();
        measured.status.capture_timeouts = 5;
        measured.feed.timeouts_at_last_delivery = Some(2);
        assert_eq!(
            line_after_status(&measured),
            "# capture timeouts: 5 (3 after the last delivery; the first of them may have ended just before it)"
        );
        // A later read cannot exceed the final one; were it to, nothing
        // underflows.
        measured.feed.timeouts_at_last_delivery = Some(7);
        assert_eq!(
            line_after_status(&measured),
            "# capture timeouts: 5 (0 after the last delivery; the first of them may have ended just before it)"
        );
    }

    #[test]
    fn the_stand_lines_come_before_the_load_check_which_stays_last_before_the_verdict() {
        let text = report(&options(false), 3, &measured()).replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        let stands = lines
            .iter()
            .position(|line| line.starts_with("# stands: "))
            .unwrap();
        assert_eq!(
            lines[stands],
            "# stands: 0, stand rows whose kept frame did not read 0"
        );
        let n = lines.len();
        assert!(lines[n - 2].starts_with("# load check: "), "{text}");
        assert!(stands < n - 2);
        assert_eq!(lines[n - 1], "# valid");
    }

    #[test]
    fn the_capture_timeouts_line_says_when_no_frame_was_delivered() {
        let mut measured = measured();
        measured.status.capture_timeouts = 4;
        measured.feed.timeouts_at_last_delivery = None;
        assert_eq!(
            line_after_status(&measured),
            "# capture timeouts: 4 (no frame delivered)"
        );
    }

    fn naming(sent: u64, cause: Option<NeutralCause>, at: u64) -> Status {
        Status {
            neutral_cause: cause,
            neutral_at: at,
            ..status(sent)
        }
    }

    #[test]
    fn the_cause_is_taken_only_when_the_copy_names_this_very_row() {
        let timeout = Some(NeutralCause::CaptureTimeout);
        // The copy has not counted row 4 yet.
        assert_eq!(cause_for(4, &naming(4, timeout, 4)), None);
        // It names an earlier frame.
        assert_eq!(cause_for(4, &naming(5, timeout, 3)), None);
        // Row 4 was not a bare neutral frame.
        assert_eq!(cause_for(4, &naming(5, None, 4)), None);
        // A later frame was counted after row 4, and the cause is still 4's.
        assert_eq!(cause_for(4, &naming(6, timeout, 4)), timeout);
    }

    #[test]
    fn the_copy_is_taken_again_until_it_counts_the_row() {
        let timeout = Some(NeutralCause::CaptureTimeout);
        let mut script = [
            naming(3, None, 0),
            naming(3, None, 0),
            naming(4, timeout, 3),
        ]
        .into_iter();
        let mut taken = 0;
        let (copy, extra) = copy_for_row(
            3,
            || {
                taken += 1;
                script.next().unwrap()
            },
            10,
        );
        assert_eq!((taken, extra), (3, 2));
        assert_eq!(cause_for(3, &copy), timeout);
    }

    #[test]
    fn the_copy_gives_up_after_its_tries() {
        let mut taken = 0;
        let (copy, extra) = copy_for_row(
            3,
            || {
                taken += 1;
                naming(3, Some(NeutralCause::StartUp), 3)
            },
            5,
        );
        assert_eq!((taken, extra), (6, 5));
        assert_eq!(cause_for(3, &copy), None);
    }

    fn sent_with(cause: Option<NeutralCause>, seen: Duration) -> Record {
        Some(rows::Read {
            seen_at: seen,
            resent: false,
            policy: PolicyOutput::Neutral,
            fallback: None,
            tags: Some(sent_tags(0, 0)),
            cause,
            mask_blurred: None,
            unmasked: None,
            matte_available: None,
        })
    }

    #[test]
    fn the_t_lines_are_the_capture_timeout_rows() {
        let us = Duration::from_micros;
        let timeout = Some(NeutralCause::CaptureTimeout);
        let records = [
            sent_with(Some(NeutralCause::StartUp), us(0)),
            sent_with(timeout, us(100_000)),
            None,
            sent_with(None, us(150_000)),
            sent_with(Some(NeutralCause::CaptureError), us(200_000)),
            sent_with(timeout, us(233_440)),
        ];
        let mut text = String::new();
        timeout_lines(&mut text, &records);
        assert_eq!(text, "t\t100.0\nt\t233.4\n");
    }

    #[test]
    fn the_t_lines_follow_the_f_lines_only_with_the_frames_flag() {
        let mut measured = measured();
        measured.readings.records[0] = sent_with(
            Some(NeutralCause::CaptureTimeout),
            Duration::from_millis(50),
        );
        let with = report(&options(true), 3, &measured).replace("\r\n", "\n");
        let lines: Vec<&str> = with.lines().collect();
        let last_f = lines.iter().rposition(|line| line.starts_with("f\t"));
        let t = lines.iter().position(|line| line.starts_with("t\t"));
        assert_eq!(t, last_f.map(|at| at + 1), "{with}");
        assert_eq!(lines[t.unwrap()], "t\t50.0");
        let without = report(&options(false), 3, &measured).replace("\r\n", "\n");
        assert!(!without.lines().any(|line| line.starts_with("t\t")));
    }

    #[test]
    fn the_report_without_frames_is_the_report_with_frames_minus_the_frame_section() {
        let faulted = FaultPlan {
            cover: vec![2],
            ..FaultPlan::default()
        };
        for plan in [FaultPlan::default(), faulted] {
            frames_section_is_all_that_differs(&plan);
        }
    }

    /// The report with `plan`'s faults asked (none fired), with and without
    /// `--frames`.
    fn frames_section_is_all_that_differs(plan: &FaultPlan) {
        let mut measured = measured();
        let faults = Faults::new(plan);
        measured.faults = faults.report(3);
        let given = faults.given();
        let options = |frames| Options {
            faults: plan.clone(),
            ..options(frames)
        };
        let without = report(&options(false), 3, &measured).replace("\r\n", "\n");
        let with = report(&options(true), 3, &measured).replace("\r\n", "\n");
        let in_section = |line: &str| {
            line.starts_with("f\t")
                || line.starts_with("t\t")
                || line.starts_with("# frame columns:")
                || line.starts_with("# frame notes:")
        };
        let rest: Vec<&str> = with.lines().filter(|line| !in_section(line)).collect();
        assert_eq!(rest, without.lines().collect::<Vec<_>>());
        let lines: Vec<&str> = with.lines().collect();
        let frame_lines: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|line| line.starts_with("f\t"))
            .collect();
        let column = if given { "\t-" } else { "" };
        let expected = [
            "f\t0\t0.0\t0.0\t1\t1\t0\t0",
            "f\t1\t33.0\t0.0\t0\t-\t-\t-",
            "f\t2\t-\t-\t0\t-\t-\t-",
        ]
        .map(|line| format!("{line}{column}"));
        assert_eq!(frame_lines, expected);
        assert_eq!(with.contains(" sent faults\n"), given, "{with}");
        // After the rows, before the totals.
        let at = |test: &dyn Fn(&str) -> bool| lines.iter().position(|line| test(line));
        let row = at(&|line: &str| line.starts_with("0\t"));
        let section = at(&|line: &str| line.starts_with("# frame columns:"));
        let totals = at(&|line: &str| line.starts_with("# sends "));
        assert!(row < section && section < totals, "{with}");
    }

    #[test]
    fn the_load_check_is_printed_without_frames_as_the_line_before_the_verdict() {
        let mut measured = measured();
        measured.feed.late_sum = Duration::from_millis(6);
        measured.feed.late_max = Duration::from_millis(4);
        // A stopped line is printed after the warnings: the load check
        // still comes after it.
        measured.readings.stopped_by = Some(StageError {
            stage: Stage::Detect,
            recovery: Recovery::Fatal,
        });
        // A detect call asleep in a delay at the stop prints its note,
        // which also comes before the load check.
        measured.counts.detect_entered = 2;
        let expected = "# load check: fed late by 3.0 ms on average (max 4.0 ms), 1 of 2 delivered frames never reached the detector";
        for (frames, delayed) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut options = options(frames);
            if delayed {
                options.delays.detect.base = Duration::from_millis(50);
            }
            let text = report(&options, 3, &measured).replace("\r\n", "\n");
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(lines[lines.len() - 2..], [expected, "# valid"], "{text}");
            let checks = lines
                .iter()
                .filter(|line| line.starts_with("# load check:"));
            assert_eq!(checks.count(), 1);
            let noted = lines[lines.len() - 3].starts_with("# note: at the stop 1 detect calls");
            assert_eq!(noted, delayed, "{text}");
        }
    }

    #[test]
    fn the_usage_text_names_the_frame_section() {
        let usage = USAGE.replace("\r\n", "\n");
        let lines: Vec<&str> = usage.lines().collect();
        assert!(lines.iter().any(|line| line.contains("[--frames]")));
        assert!(lines.iter().any(|line| {
            line.trim_start()
                .starts_with("f <frame> <delivered ms|-> <late ms|-> <detected> <detections|->")
        }));
        assert!(
            lines
                .iter()
                .any(|line| line
                    .contains("Without --frames every line not starting with # is a row"))
        );
    }

    #[test]
    fn the_usage_text_names_the_slot_and_the_crops_source() {
        let usage = USAGE.replace("\r\n", "\n").replace('\n', " ");
        for words in [
            "<track|->:<mask1|mask2|blur|style>[:ready|:keep|:uncovered|:no][:detection|:tracked]",
            "mask1 and mask2 are the mask slot the region holds, a seat given and freed by the policy (for example a loss past grace, a track that ends, a face that leaves trust under a live plan, a mask a stand plan never sent, every neutral cause, a capture timeout, a new generation, a restart)",
            "detection: the landmark run's crop was made from the track's box",
            "tracked: from the face's landmarks in the last frame it was followed",
        ] {
            assert!(usage.contains(words), "{words}");
        }
        assert!(!usage.contains("<mask|"));
    }

    #[test]
    fn the_usage_text_names_the_delay_flags() {
        let usage = USAGE.replace("\r\n", "\n").replace('\n', " ");
        for flag in [
            "--detect-delay <ms>",
            "--detect-jitter <ms>",
            "--landmark-delay <ms>",
            "--landmark-jitter <ms>",
            "--cover-delay <ms>",
            "--cover-jitter <ms>",
            "--seed <u64>",
            "<delay> + 0..<jitter> ms",
            "the panic counts include calls that had not returned at the stop",
        ] {
            assert!(usage.contains(flag), "{flag}");
        }
    }

    #[test]
    fn the_usage_text_names_the_fault_flags() {
        let usage = USAGE.replace("\r\n", "\n").replace('\n', " ");
        for words in [
            "[--detect-error-at <frames>]",
            "[--detect-panic-at <frames>]",
            "[--landmark-error-at <frames>]",
            "[--landmark-panic-at <frames>]",
            "[--cover-error-at <frames>]",
            "<frame>:restart",
            "in place of the real call",
            "a failure in the middle of a draw is not imitated",
            "panic hook's line on standard error",
            "After an injected detect restart the detector waits a capture timeout before it is rebuilt",
            "after a panic in either stage the detector is rebuilt with a model load",
            "never reaching the detector",
            "After an injected landmark restart only the landmark stage waits: its frames are still detected and are covered without landmarks",
            "slept no delay",
            "<faults>",
        ] {
            assert!(usage.contains(words), "{words}");
        }
    }

    #[test]
    fn the_feeder_delivers_the_newest_due_frame_and_counts_the_skipped() {
        let ms = Duration::from_millis;
        let offsets = [ms(0), ms(33), ms(66), ms(100), ms(133)];
        assert_eq!(due(ms(0), &offsets, 0), (0, 0));
        assert_eq!(due(ms(10), &offsets, 1), (1, 0));
        assert_eq!(due(ms(40), &offsets, 1), (1, 0));
        assert_eq!(due(ms(105), &offsets, 1), (3, 2));
        assert_eq!(due(ms(500), &offsets, 2), (4, 2));
    }

    #[test]
    fn a_fatal_inference_state_seen_during_the_run_gives_exit_5() {
        let fatal = StageError {
            stage: Stage::Detect,
            recovery: Recovery::Fatal,
        };
        let retry = StageError {
            recovery: Recovery::Retry,
            ..fatal
        };
        let seen = [
            (InferenceState::Running, None),
            (InferenceState::Failed(retry), None),
            (InferenceState::Failed(fatal), None),
            (InferenceState::Stopped, None),
        ];
        let kept = seen.iter().fold(None, |kept, &(state, output)| {
            keep_fatal(kept, state, output)
        });
        assert_eq!(kept, Some(fatal));
        assert_eq!(Failure::Stopped(fatal).exit_status(), 5);
        let only_retries = keep_fatal(None, InferenceState::Failed(retry), Some(retry));
        assert_eq!(only_retries, None);
    }

    #[test]
    fn the_newest_fatal_error_is_kept_and_inference_wins_over_output() {
        let detect = StageError {
            stage: Stage::Detect,
            recovery: Recovery::Fatal,
        };
        let output = StageError {
            stage: Stage::Output,
            ..detect
        };
        let pose = StageError {
            stage: Stage::Pose,
            ..detect
        };
        let newer = keep_fatal(Some(detect), InferenceState::Running, Some(output));
        assert_eq!(newer, Some(output));
        let both = keep_fatal(Some(detect), InferenceState::Failed(pose), Some(output));
        assert_eq!(both, Some(pose));
    }

    #[test]
    fn the_report_without_the_export_flag_has_no_export_line() {
        let text = report(&options(false), 3, &measured());
        assert!(!text.contains("export"), "{text}");
        assert_eq!(text.lines().last(), Some("# valid"));
    }

    /// What a failure prints, with its exit status, and `out` after it.
    fn failure_text(failure: &Failure, out: Vec<u8>) -> (u8, String) {
        let mut text = Vec::new();
        failure.report(&mut text).unwrap();
        text.extend(out);
        (failure.exit_status(), String::from_utf8(text).unwrap())
    }

    /// What a refused run printed: its report text and its output.
    fn refused_run(words: &[String]) -> (u8, String) {
        let mut out = Vec::new();
        let failure = run(words, &mut out).err().unwrap();
        failure_text(&failure, out)
    }

    #[test]
    fn an_export_dir_refusal_never_prints_the_directory() {
        let scratch = crate::export::tests::Scratch::new();
        std::fs::write(scratch.path().join("plain"), b"x").unwrap();
        std::fs::create_dir(scratch.path().join("full")).unwrap();
        std::fs::write(scratch.path().join("full").join(".x"), b"x").unwrap();
        // A failure's log never holds the scratch's path: it is redacted.
        let redacted = |text: &str| text.replace(&scratch.name(), "<scratch>");
        // The directory cases go through the check with the git variables
        // given as unset, so the test reads no environment, and through the
        // same text builder as `run`.
        for (parts, reason) in [
            (["missing"].as_slice(), "the directory does not exist"),
            (&["plain"], "the path is not a directory"),
            (
                &["full"],
                "the directory is not empty (hidden entries count)",
            ),
        ] {
            let checked = export::checked_dir(&scratch.text(parts), false, false);
            let failure = checked.err().map(export_refusal).unwrap();
            let (status, text) = failure_text(&failure, Vec::new());
            assert_eq!(status, 2, "{}", redacted(&text));
            let expected = format!("replay_measure: --export-dir: {reason}\n");
            assert!(text.starts_with(&expected), "{}", redacted(&text));
            assert!(!text.contains(&scratch.name()), "{}", redacted(&text));
        }
        // These two fail in `parse_args`, before any environment read.
        let base =
            "--onnxruntime /ort --model y.onnx --landmarks l.onnx --size 1280x720 --fps 30 a";
        let base: Vec<String> = base.split_whitespace().map(str::to_owned).collect();
        let with = |extra: &[String]| [base.clone(), extra.to_vec()].concat();
        let flag = |name: &str| name.to_owned();
        let glued = with(&[
            format!("--export-dir={}", scratch.text(&["missing"])),
            flag("--export-max-frames"),
            flag("3"),
        ]);
        let swapped = with(&[
            flag("--export-dir"),
            flag("3"),
            flag("--export-max-frames"),
            scratch.text(&[]),
        ]);
        for (words, reason) in [
            (glued, args::EXPORT_UNKNOWN),
            (
                swapped,
                "--export-max-frames must be a whole number of at least 1",
            ),
        ] {
            let (status, text) = refused_run(&words);
            assert_eq!(status, 2, "{}", redacted(&text));
            let expected = format!("replay_measure: {reason}\n");
            assert!(text.starts_with(&expected), "{}", redacted(&text));
            assert!(!text.contains(&scratch.name()), "{}", redacted(&text));
        }
    }

    #[test]
    fn the_report_with_the_export_puts_its_totals_before_the_load_check_and_its_reason_first() {
        let options = Options {
            export: Some(args::ExportAsk {
                dir: "unused".to_owned(),
                max_frames: 2,
            }),
            ..options(false)
        };
        // The fixture has one row, send 0, below the limit: it found the
        // queue full, so nothing was written and nothing is past the limit.
        let mut measured = measured();
        measured.export = export_result(
            Some(Finished {
                written: 0,
                end: WriterEnd::Drained,
            }),
            ExportSeen {
                past_limit: 0,
                full: 1,
                lost: 0,
            },
        );
        let text = report(&options, 3, &measured).replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        let n = lines.len();
        assert_eq!(
            lines[n - 3],
            "# export: 0 written (handed to the system, not synced), 1 not written, 0 past the limit"
        );
        assert!(lines[n - 2].starts_with("# load check: "), "{text}");
        assert!(
            lines[n - 1].starts_with(
                "# NOT VALID: export: 1 frames found the queue full; 0 written, 1 not written"
            ),
            "{text}"
        );
        // The header is every `#` line before the first row.
        let header: Vec<&str> = lines
            .iter()
            .copied()
            .take_while(|line| line.starts_with('#'))
            .filter(|line| line.starts_with("# export: "))
            .collect();
        assert_eq!(header.len(), 4, "{text}");
        assert!(header[0].starts_with("# export: sends numbered below 2 are written"));
    }

    #[test]
    fn a_non_utf8_argument_is_not_echoed() {
        let words = vec![
            Ok("a".to_owned()),
            Err(std::ffi::OsString::from("person-name")),
        ];
        let failure = utf8_words(words).err().unwrap();
        let mut text = Vec::new();
        failure.report(&mut text).unwrap();
        let text = String::from_utf8(text).unwrap();
        assert!(
            text.starts_with("replay_measure: argument 2 is not UTF-8\n"),
            "{text}"
        );
        assert!(!text.contains("person-name"), "{text}");
        let words = utf8_words(vec![Ok("a".to_owned()), Ok("b".to_owned())]);
        assert_eq!(words.ok(), Some(vec!["a".to_owned(), "b".to_owned()]));
    }

    #[test]
    fn the_reader_counts_lost_records_and_sends_past_the_limit() {
        let mut seen = ExportSeen::default();
        count_offer(&mut seen, Some(Offered::Queued), false);
        count_offer(&mut seen, Some(Offered::Closed), false);
        count_offer(&mut seen, Some(Offered::Full), false);
        count_offer(&mut seen, Some(Offered::PastLimit), true);
        // A record the ring lost: below the limit it is lost, at or past
        // the limit it would not have been written anyway.
        count_offer(&mut seen, None, false);
        count_offer(&mut seen, None, true);
        assert_eq!(
            seen,
            ExportSeen {
                past_limit: 2,
                full: 1,
                lost: 1,
            }
        );
    }

    #[test]
    fn an_unfinished_run_says_the_directory_may_hold_files() {
        let text = |finished: Option<Finished>| {
            let failure = Failure::Setup("the reader thread panicked".to_owned());
            match unfinished(failure, finished.as_ref()) {
                Failure::Setup(text) => text,
                _ => panic!("not a set-up failure"),
            }
        };
        let finished = |written, end| Some(Finished { written, end });
        let bare = "the reader thread panicked";
        assert_eq!(text(None), bare);
        assert_eq!(text(finished(0, WriterEnd::Drained)), bare);
        let warned = format!("{bare}{UNFINISHED}");
        for (written, end) in [
            (1, WriterEnd::Drained),
            (0, WriterEnd::Failed(io::ErrorKind::StorageFull)),
            (0, WriterEnd::Panicked),
        ] {
            assert_eq!(text(finished(written, end)), warned);
        }
        assert!(!UNFINISHED.contains('/'));
    }

    #[test]
    fn the_usage_text_names_the_matte_flags() {
        let usage = USAGE.replace("\r\n", "\n").replace('\n', " ");
        for words in [
            "[--matte <segmenter .onnx> [--matte-every <n>] [--matte-thread inference|own] [--composite blur]]",
            "--matte-every counts the detect calls that reached the real detector and returned, a failed one included (it is not segmented)",
            "the downscale runs on the detector thread (an assumption of this measurement)",
            "the composite is drawn after the cover, the reverse of the feature's order",
            "no picture is judged for looks",
            "an upper estimate",
            "<matte> <matte_age_frames> <matte_age_ms> <segment_ms> <hand-over_ms>",
            "<composite> <composite_ms>",
            "--matte-thread own is refused with --lockstep",
            "--composite is refused with an export flag",
        ] {
            assert!(usage.contains(words), "{words}");
        }
    }

    /// The parts of a segmenting detector wrapper: inline, every `every`
    /// detect calls, with `make`'s segmenter.
    fn segmenting_parts(every: u32, make: matte::SegmenterFactory) -> matte::SegmentingParts {
        matte::SegmentingParts {
            every: std::num::NonZeroU32::new(every).unwrap(),
            calls: Arc::new(AtomicU64::new(0)),
            sink: matte::MatteSink {
                table: Arc::new(matte::MatteTable::new(SegmenterKind::Landscape)),
                totals: Arc::new(matte::MatteTotals::default()),
            },
            route: matte::RouteParts::Inline(make),
        }
    }

    /// A segmenter factory whose runs write `value` into every weight and
    /// count themselves in `runs`.
    fn filling(value: f32, runs: &Arc<AtomicU64>) -> matte::SegmenterFactory {
        let runs = Arc::clone(runs);
        Arc::new(move || {
            let runs = Arc::clone(&runs);
            Ok(Box::new(move |_: &[f32], weights: &mut [f32]| {
                runs.fetch_add(1, Ordering::Relaxed);
                weights.fill(value);
                Ok(())
            }) as matte::Segmenter)
        })
    }

    fn at_ms(ms: u64) -> CaptureTime {
        CaptureTime::from_duration(Duration::from_millis(ms))
    }

    /// One detect call on clip frame `index`, captured at 33 ms a frame.
    fn detect_frame(detector: &mut dyn Detect, index: u16) -> Result<usize, StageError> {
        let input = tagged(40, 30, index);
        let frame = input.frame(
            fixed_generation(1),
            u64::from(index),
            at_ms(u64::from(index) * 33),
        );
        detector.detect(&frame).map(<[Detection]>::len)
    }

    #[test]
    fn the_detector_wrapper_returns_the_inner_detections_and_segments_on_schedule() {
        let recorders = test_recorders(8, 0);
        let runs = Arc::new(AtomicU64::new(0));
        let parts = segmenting_parts(1, filling(0.5, &runs));
        let make = || {
            Ok(FixedDetector {
                found: vec![detection(), detection()],
                fail: None,
            })
        };
        let mut detector = seeing(
            make,
            recorders.seen(),
            recorders.detect_delay.clone(),
            Some(parts.clone()),
        )()
        .unwrap();
        for index in 0..3 {
            assert_eq!(detect_frame(&mut detector, index), Ok(2));
        }
        assert_eq!(runs.load(Ordering::Relaxed), 3);
        let table = &parts.sink.table;
        let found = table.newest_for(matte::tests::stamp(1, 2, 66), None);
        assert!(matches!(found, matte::Lookup::Found(made) if made.stamp.sequence() == 2));
        let report = parts.sink.totals.report(0);
        assert_eq!((report.runs, report.errors, report.skipped), (3, 0, 0));
        assert_eq!(report.segment.calls, 3);
        let counts = recorders.counters.snapshot();
        assert_eq!((counts.detect_entered, counts.detect_returned), (3, 3));
    }

    /// A cover drawing frame `shown`'s corner tags on grey 0x40, as a
    /// cover that drew a live frame (`shown` its plan's) or stood on
    /// another.
    struct ShowsFrame(u16);

    impl Cover for ShowsFrame {
        fn cover(&mut self, _: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
            let size = out.size();
            let bytes = out.plane_mut().0;
            bytes.fill(0x40);
            tag::write_tags(bytes, size.width() as usize, size.height() as usize, self.0);
            Ok(())
        }
    }

    /// A cover filling every byte with one value: the composite's blur in
    /// these tests.
    struct Fill(u8);

    impl Cover for Fill {
        fn cover(&mut self, _: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
            out.plane_mut().0.fill(self.0);
            Ok(())
        }
    }

    /// `inner` behind the wrapper, with the matte side over `table`; with
    /// `blur`, the composite draws it as the background.
    fn matte_cover<C: Cover>(
        inner: C,
        recorders: &Recorders,
        table: &Arc<matte::MatteTable>,
        blur: Option<Box<dyn Cover + Send>>,
    ) -> MarkingCover<C> {
        let size = FrameSize::new(40, 30).unwrap();
        let compositor = blur.map(|blur| {
            matte::Compositor::with_blur(blur, size, SegmenterKind::Landscape).unwrap()
        });
        MarkingCover {
            inner,
            log: Arc::clone(&recorders.log),
            delayer: recorders.cover_delay.clone(),
            matte: Some(matte::CoverMatte {
                table: Arc::clone(table),
                compositor,
            }),
        }
    }

    /// One cover call for clip frame `index` (sequence `index`, 33 ms a
    /// frame) under `policy`; the output's bytes, zeroed first.
    fn cover_at(cover: &mut dyn Cover, index: u16, policy: PolicyOutput) -> Vec<u8> {
        let input = tagged(40, 30, index);
        let frame = input.frame(
            fixed_generation(1),
            u64::from(index),
            at_ms(u64::from(index) * 33),
        );
        let plan = fake_plan(frame.stamp(), policy, &[]);
        let mut out = tagged(40, 30, 0);
        out.frame_mut().plane_mut().0.fill(0);
        let _ = run_cover(cover, frame, &plan, out.frame_mut());
        out.frame_mut().plane_mut().0.to_vec()
    }

    /// Puts a matte of `value` made from clip frame `index`.
    fn put_matte(table: &matte::MatteTable, index: u64, value: f32) {
        let made = matte::Made {
            stamp: matte::tests::stamp(1, index, index * 33),
            segment: Duration::from_millis(4),
            handover: None,
        };
        table.put(made, &vec![value; garim_vision::hooks::MATTE_LEN]);
    }

    fn matte_uses(recorders: &Recorders) -> Vec<Option<matte::MatteUse>> {
        let (composes, _, _) = recorders.take();
        composes.calls().iter().map(|call| call.matte).collect()
    }

    #[test]
    fn every_nth_segments_on_detect_calls_0_n_2n_and_covers_read_ages_0_to_n_minus_1() {
        let recorders = test_recorders(8, 8);
        let runs = Arc::new(AtomicU64::new(0));
        let parts = segmenting_parts(3, filling(1.0, &runs));
        let make = || {
            Ok(FixedDetector {
                found: Vec::new(),
                fail: None,
            })
        };
        let mut detectors = seeing(
            make,
            recorders.seen(),
            recorders.detect_delay.clone(),
            Some(parts.clone()),
        );
        // A rebuild after frame 3 keeps the schedule's count.
        let mut detector = detectors().unwrap();
        for index in 0..7 {
            if index == 4 {
                detector = detectors().unwrap();
            }
            assert_eq!(detect_frame(&mut detector, index), Ok(0));
        }
        assert_eq!(runs.load(Ordering::Relaxed), 3);
        assert_eq!(parts.sink.totals.report(0).skipped, 4);
        let ages: Vec<(u64, Duration)> = (0..7)
            .map(|index| {
                let recorders = test_recorders(0, 8);
                let mut cover = matte_cover(ShowsFrame(index), &recorders, &parts.sink.table, None);
                cover_at(&mut cover, index, PolicyOutput::Covered);
                match matte_uses(&recorders)[0].map(|used| used.matte) {
                    Some(matte::MatteRead::Used(aged)) => (aged.frames, aged.age),
                    other => panic!("frame {index}: {other:?}"),
                }
            })
            .collect();
        let ms = Duration::from_millis;
        assert_eq!(
            ages,
            [
                (0, ms(0)),
                (1, ms(33)),
                (2, ms(66)),
                (0, ms(0)),
                (1, ms(33)),
                (2, ms(66)),
                (0, ms(0))
            ]
        );
    }

    #[test]
    fn a_segmenter_error_stores_no_matte_and_is_counted() {
        let recorders = test_recorders(8, 0);
        let failing: matte::SegmenterFactory = Arc::new(|| {
            Ok(Box::new(|_: &[f32], _: &mut [f32]| {
                Err(StageError {
                    stage: Stage::Segment,
                    recovery: Recovery::Retry,
                })
            }) as matte::Segmenter)
        });
        let parts = segmenting_parts(1, failing);
        let make = || {
            Ok(FixedDetector {
                found: vec![detection()],
                fail: None,
            })
        };
        let mut detector = seeing(
            make,
            recorders.seen(),
            recorders.detect_delay.clone(),
            Some(parts.clone()),
        )()
        .unwrap();
        // The detect call is untouched by the matte's failure.
        assert_eq!(detect_frame(&mut detector, 2), Ok(1));
        let lookup = parts
            .sink
            .table
            .newest_for(matte::tests::stamp(1, 2, 66), None);
        assert_eq!(lookup, matte::Lookup::None);
        let report = parts.sink.totals.report(0);
        assert_eq!(
            (report.runs, report.errors, report.segment.calls),
            (1, 1, 0)
        );
        let mut text = String::new();
        matte::text::warnings(&mut text, &report, &[]);
        assert_eq!(
            text,
            "# WARNING: every matte run failed\n# matte verdict: discard this run\n"
        );
    }

    #[test]
    fn an_inline_runner_that_cannot_be_built_turns_segmenting_off_and_is_counted() {
        let recorders = test_recorders(8, 0);
        let refused: matte::SegmenterFactory = Arc::new(|| {
            Err(StageError {
                stage: Stage::Segment,
                recovery: Recovery::Fatal,
            })
        });
        let parts = segmenting_parts(1, refused);
        let make = || {
            Ok(FixedDetector {
                found: Vec::new(),
                fail: None,
            })
        };
        let mut detector = seeing(
            make,
            recorders.seen(),
            recorders.detect_delay.clone(),
            Some(parts.clone()),
        )()
        .unwrap();
        assert!(detector.matte.is_none());
        assert_eq!(detect_frame(&mut detector, 1), Ok(0));
        let report = parts.sink.totals.report(0);
        assert_eq!((report.rebuild_failed, report.runs), (1, 0));
        let mut text = String::new();
        matte::text::warnings(&mut text, &report, &[]);
        assert_eq!(
            text,
            "# WARNING: matte runner rebuild failed 1\n# WARNING: no matte run was made\n\
             # matte verdict: discard this run\n"
        );
    }

    #[test]
    fn a_segmenter_panic_is_not_recorded_as_a_returned_detect() {
        let recorders = test_recorders(8, 0);
        let panicking: matte::SegmenterFactory = Arc::new(|| {
            Ok(
                Box::new(|_: &[f32], _: &mut [f32]| -> Result<(), StageError> {
                    panic!("the matte model panicked")
                }) as matte::Segmenter,
            )
        });
        let parts = segmenting_parts(1, panicking);
        let make = || {
            Ok(FixedDetector {
                found: vec![detection()],
                fail: None,
            })
        };
        let mut detector = seeing(
            make,
            recorders.seen(),
            recorders.detect_delay.clone(),
            Some(parts),
        )()
        .unwrap();
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            detect_frame(&mut detector, 6)
        }));
        assert!(caught.is_err());
        let detects = recorders.detects.copy();
        assert_eq!(detects.of(6), Some(Detected::Entered));
        let counts = recorders.counters.snapshot();
        assert_eq!((counts.detect_entered, counts.detect_returned), (1, 0));
    }

    /// The clip index the corners of `bytes` (40 x 30) agree on.
    fn shown(bytes: &[u8]) -> Option<u16> {
        match tag::copy_tags(bytes, 40, 30).map(|tags| tag::read_corners(&tags.patterns)) {
            Some(tag::Corners::Index { index, .. }) => Some(index),
            _ => None,
        }
    }

    fn mark_of(bytes: &[u8]) -> Option<u16> {
        tag::copy_tags(bytes, 40, 30).and_then(|tags| tag::read_mark(&tags.mark))
    }

    #[test]
    fn a_composited_frame_still_reads_its_corner_index_and_mark() {
        let recorders = test_recorders(0, 8);
        let table = Arc::new(matte::MatteTable::new(SegmenterKind::Landscape));
        // A matte of 0 everywhere: the whole picture is the background.
        put_matte(&table, 3, 0.0);
        let mut cover = matte_cover(ShowsFrame(3), &recorders, &table, Some(Box::new(Fill(50))));
        let bytes = cover_at(&mut cover, 3, PolicyOutput::Covered);
        assert_eq!((shown(&bytes), mark_of(&bytes)), (Some(3), Some(0)));
        // Away from the tags and the mark the frame is the blur's, alpha
        // as the cover drew it.
        let middle = &bytes[(15 * 40 + 20) * 4..][..4];
        assert_eq!(middle, [50, 50, 50, 0x40]);
        let used = matte_uses(&recorders)[0].unwrap();
        assert!(matches!(used.matte, matte::MatteRead::Used(aged) if aged.frames == 0));
        assert!(matches!(used.composite, Some(matte::Composited::Drawn(_))));
    }

    #[test]
    fn a_stood_frame_reads_stood_and_is_not_composited() {
        for blur in [None, Some(Box::new(Fill(50)) as Box<dyn Cover + Send>)] {
            let composite = blur.is_some();
            let recorders = test_recorders(0, 8);
            let table = Arc::new(matte::MatteTable::new(SegmenterKind::Landscape));
            put_matte(&table, 5, 0.0);
            // The output carries frame 2 for a plan made for frame 5.
            let mut cover = matte_cover(ShowsFrame(2), &recorders, &table, blur);
            let bytes = cover_at(&mut cover, 5, PolicyOutput::Holding);
            assert!(
                bytes
                    .chunks(4)
                    .skip(40 + 3)
                    .take(30)
                    .all(|p| p == [0x40; 4]),
                "{composite}"
            );
            let used = matte_uses(&recorders)[0];
            assert_eq!(
                used,
                Some(matte::MatteUse {
                    matte: matte::MatteRead::Stood,
                    composite: None
                }),
                "{composite}"
            );
        }
    }

    #[test]
    fn an_unreadable_corner_reads_unknown_and_is_not_composited() {
        let recorders = test_recorders(0, 8);
        let table = Arc::new(matte::MatteTable::new(SegmenterKind::Landscape));
        put_matte(&table, 4, 0.0);
        // The marker fills every byte, the corners included.
        let mut cover = matte_cover(
            FakeCover::marker(),
            &recorders,
            &table,
            Some(Box::new(Fill(50))),
        );
        let bytes = cover_at(&mut cover, 4, PolicyOutput::Covered);
        assert!(
            bytes
                .chunks(4)
                .skip(40)
                .all(|p| p == [0x5A, 0x5A, 0x5A, 0xFF])
        );
        let used = matte_uses(&recorders)[0].unwrap();
        assert_eq!(
            (used.matte, used.composite),
            (matte::MatteRead::Unknown, None)
        );
    }

    #[test]
    fn a_whole_frame_policy_reads_whole_and_is_not_composited() {
        let recorders = test_recorders(0, 8);
        let table = Arc::new(matte::MatteTable::new(SegmenterKind::Landscape));
        put_matte(&table, 4, 0.0);
        let mut cover = matte_cover(ShowsFrame(4), &recorders, &table, Some(Box::new(Fill(50))));
        let blur = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
        let bytes = cover_at(&mut cover, 4, blur);
        assert!(bytes.chunks(4).skip(40).take(400).all(|p| p == [0x40; 4]));
        let used = matte_uses(&recorders)[0].unwrap();
        assert_eq!(
            (used.matte, used.composite),
            (matte::MatteRead::Whole, None)
        );
    }

    #[test]
    fn a_frame_with_no_matte_reads_none_and_is_left_as_drawn() {
        let recorders = test_recorders(0, 8);
        let table = Arc::new(matte::MatteTable::new(SegmenterKind::Landscape));
        // A matte of a later frame only.
        put_matte(&table, 6, 0.0);
        let mut cover = matte_cover(ShowsFrame(4), &recorders, &table, Some(Box::new(Fill(50))));
        let bytes = cover_at(&mut cover, 4, PolicyOutput::Covered);
        assert!(bytes.chunks(4).skip(40).take(400).all(|p| p == [0x40; 4]));
        let used = matte_uses(&recorders)[0].unwrap();
        assert_eq!((used.matte, used.composite), (matte::MatteRead::None, None));
    }

    /// A panic in the composite is caught in the wrapper, the call returns
    /// and reads `panicked`, and the frame still reads its corners and its
    /// mark. The injected panic comes from the blur, before the blend has
    /// written anything, so this does not prove that corners a blend had
    /// overwritten are written back; `a_composited_frame_still_reads_its_corner_index_and_mark`
    /// proves the write-back on the path a panic also takes.
    #[test]
    fn a_composite_panic_is_caught_and_reads_panicked() {
        let recorders = test_recorders(0, 8);
        let table = Arc::new(matte::MatteTable::new(SegmenterKind::Landscape));
        put_matte(&table, 3, 0.0);
        let mut cover = matte_cover(ShowsFrame(3), &recorders, &table, Some(Box::new(Panicking)));
        let bytes = cover_at(&mut cover, 3, PolicyOutput::Covered);
        assert_eq!((shown(&bytes), mark_of(&bytes)), (Some(3), Some(0)));
        let (composes, calls, _) = recorders.take();
        // Returned: not a panic of the product's cover.
        assert_eq!((calls.entered, calls.returned), (1, 1));
        let used = composes.calls()[0].matte.unwrap();
        assert_eq!(used.composite, Some(matte::Composited::Panicked));
        let mut text = String::new();
        let one_run = matte::MatteReport {
            runs: 1,
            ..matte::MatteReport::default()
        };
        matte::text::warnings(&mut text, &one_run, composes.calls());
        assert_eq!(
            text,
            "# WARNING: the composite panicked 1\n# matte verdict: discard this run\n"
        );
    }

    #[test]
    fn with_no_matte_flag_the_cover_wrappers_out_is_byte_identical() {
        // What the cover drew, and the mark: nothing else.
        let mut expected = {
            let mut bare = ShowsFrame(3);
            cover_at(&mut bare, 3, PolicyOutput::Covered)
        };
        tag::write_mark(&mut expected[..40 * 4], 0);
        let recorders = test_recorders(0, 8);
        let mut plain = MarkingCover {
            inner: ShowsFrame(3),
            log: Arc::clone(&recorders.log),
            delayer: recorders.cover_delay.clone(),
            matte: None,
        };
        assert_eq!(cover_at(&mut plain, 3, PolicyOutput::Covered), expected);
        // The matte alone, with a matte found, looks it up and draws nothing.
        let recorders = test_recorders(0, 8);
        let table = Arc::new(matte::MatteTable::new(SegmenterKind::Landscape));
        put_matte(&table, 3, 0.0);
        let mut looked_up = matte_cover(ShowsFrame(3), &recorders, &table, None);
        assert_eq!(cover_at(&mut looked_up, 3, PolicyOutput::Covered), expected);
        let used = matte_uses(&recorders)[0].unwrap();
        assert!(matches!(used.matte, matte::MatteRead::Used(_)));
        assert_eq!(used.composite, None);
    }

    /// The `--matte` ask, inline, every frame, with `composite`.
    fn matte_ask(composite: bool) -> args::MatteAsk {
        args::MatteAsk {
            model: "/sentinel/person-name/selfie.onnx".to_owned(),
            every: std::num::NonZeroU32::MIN,
            thread: args::MatteThread::Inference,
            composite,
            kind: SegmenterKind::Landscape,
        }
    }

    fn matte_options(composite: bool) -> Options {
        Options {
            matte: Some(matte_ask(composite)),
            ..options(false)
        }
    }

    /// [`measured`] whose one cover call used a matte one frame old and
    /// composited it, with the matte's counts.
    fn measured_with_matte() -> Measured {
        let mut measured = measured();
        let first = measured.composes.calls()[0];
        let mut composes = Composes::with_capacity(4);
        let aged = matte::Aged {
            frames: 1,
            age: Duration::from_millis(33),
            segment: Duration::from_micros(12_300),
            handover: None,
        };
        composes.record(plan::Compose {
            matte: Some(matte::MatteUse {
                matte: matte::MatteRead::Used(aged),
                composite: Some(matte::Composited::Drawn(Duration::from_micros(4_500))),
            }),
            ..first
        });
        measured.composes = composes;
        measured.matte = Some(matte::MatteReport {
            runs: 2,
            errors: 0,
            skipped: 0,
            segment: crate::delay::SleptTotals {
                calls: 2,
                sum: Duration::from_millis(20),
                min: Some(Duration::from_millis(8)),
                max: Duration::from_millis(12),
            },
            ..matte::MatteReport::default()
        });
        measured
    }

    /// Today's report of [`measured`] without any matte flag, as the tool
    /// printed it before the matte flags existed, less its two lines that
    /// depend on the build (a debug build's warning and `# build:`).
    const GOLDEN: &str = r#"# replay_measure
# clip: 3 frames, start at 0, fps 30
# size: 1280x720 BGRA
# limits: capture timeout 167.0 ms, output limit 333.0 ms
# delays asked: detect 0 ms + 0..0 ms, landmarks 0 ms + 0..0 ms, cover 0 ms + 0..0 ms; seed 0; generator splitmix64 keyed by stage, frame and run
# end wait: 433.0 ms
# faults asked: detect errors -, detect panics -, landmark errors -, landmark panics -, cover errors -
# face lost: blur
# mask hold: forced on (development)
# a run is a statement about the pipeline under the machine's load at that time: read the load check before the rows
# the feed starts at once after the pipeline's start: the first delivered frames may be dropped while the models are built
# frames are delivered as BGRA: the product's capture converts from the camera's format on the capture thread, not timed here
# each frame carries its clip index in its four corners, three pixels each, 12 pixels in all (the tag), a small change the detector sees
# each composed frame carries its cover call's number in pixels 3 to 5 of its first row (the mark), written after the cover drew; the preview picture would show it, nothing reads the preview here
# exact for composed rows: planned, stood (unless all four corners are covered: kind ?)
# inexact: late at the take is not recorded
# inexact: seen_ms is when the reader saw the send; a reader that falls behind gives several rows one time
# inexact: the order rule (cross-check only) reads a stand as live when its kept frame's own live row was not seen
# disturbance: the reader copies each sent frame once under the fake camera's lock, and copies the status under its lock at least once per row, before the frame, and again after a yield while the copy has not counted the row (bounded: see the cause column); the reader copies sum and max on the # ring: line time the frame copy only, and the # neutral causes: line counts the extra status copies as cause waits
# disturbance: per cover call one short lock, 4 x 12 bytes read and 12 written; per detect four atomic writes (the current index, the frame's landmark run count, entered, the outcome), two counters and one short lock (the landmark runs kept are cleared); per landmark run one atomic read and one write beside its counters, and one short lock once it returned; per gate call one short lock and one more mask_ready beside the product's gate (one more face pose); a stage with no delay asked adds one branch per call
# a delay is slept in the wrapper before the real call, after the frame is marked entered; its jitter 0..<j> ms includes <j> (inclusive); a frame held through a delay makes the one-slot capture pool drop the frames that arrive meanwhile
# a cover delay makes a frame late against its plan's age limit (the output limit for a stand or freeze plan, one second otherwise); while the cover sleeps the output thread sends nothing again, so gaps in the rows are then the output thread's
# the panic counts include calls that had not returned at the stop (asleep in a delay or panicked; a call shorter than the stop's own wait for the inference thread returns before the counts are read)
# trailing: sent after the last live row; a stand that ends the clip is marked trailing too
# a capture timeout makes the policy drop the hold and every face's mask state; a frame with no face detected or held plans neutral for one grace period from the next processed frame; it fires when the next delivery comes more than the capture timeout after the inference thread finished the frame before, and once more for each further capture timeout
# capture timeouts before the first delivery come from the tool's start, and those after the last delivery from the tool's end wait (the capture stays open), not from the clip
# plans column: <track|->:<mask1|mask2|blur|style>[:ready|:keep|:uncovered|:no][:detection|:tracked] per region, +<n> beyond four, none for no region; ready may be put on, keep may only stay, uncovered neither because the mask's nose-and-mouth test refused a face mask_ready alone would have kept, no neither because mask_ready refused it (the product's gate, MaskReady, in the planned frame)
# mask1, mask2: the mask slot the region holds, a seat given and freed by the policy (for example a loss past grace, a track that ends, a face that leaves trust under a live plan, a mask a stand plan never sent, every neutral cause, a capture timeout, a new generation, a restart); the word mask alone is not printed
# detection: the landmark run's crop for that track in the planned frame was made from the track's box; tracked: from the face's landmarks in the last frame it was followed; printed only where the gate was asked, found by pairing the frame's landmark runs whose presence logit was above 0, in order, with its gate calls, in order (a gate call with nothing to pair with makes the run not valid)
# the slot and the crop's source are printed with no flag: mask1 or mask2 stands where the word mask stood, and the source is a last word on a region whose track the gate was asked about; nothing else in a row changed with them
# stand lines: one line per stand that sent a kept frame: consecutive stood rows that show one kept frame, again and lost rows skipped; a lost row is skipped, so it can hide the row that ended a stand; any other row ends the line, a neutral row too even when the policy stands on; a ? row whose plan asked a stand ends it and is counted (stand rows whose kept frame did not read); a stand drawn from start to finish has no line (its rows are counted on the plans line as stand asked and drawn live)
# why a stand ended is read from the row after it, not proven: trust back (the face masked again with a ready verdict) ends a stand only after the minimum stand of 300 ms from its first frame; the bound is counted from the last live frame before the stand, 11 s while one face is masked or trusted and 1 s with more; a track is gone only past its grace; a neutral cause, a capture timeout, face-not-found and no-person also end a stand; two stands with no live row sent between them read as one line
# then send <c>: that row's kind, policy, stand flag and plans; a live row with stand 1 after a stand: the kept frame no longer fitted and the policy's stand goes on, drawn (the cover, once it draws a request plan, draws every request plan until a live one arrives)
# faces: drawn mask in this row, or drawn mask in the last live row before the stand and still present; this is the policy's count unless a live plan was not sent or a held face lost its track id
# after send <p> at <ms>: the last live frame sent before the stand (a live row whose plan asked a stand is not one), and its frame's capture time in ms since the run's start; the policy counts its bound from its last live plan, which is this frame or a later one that was not sent, so a stand may run past <p>'s capture time plus the bound, never end before it
# not before: the stand request's time on the stand's first and last row, in ms since the run's start on the capture clock, <0 before it, - for a plan without a request; the policy moves it on almost every frame of a stand
# cause: why a neutral row with no fallback was sent, as the pipeline's status named that very frame: start-up (the loop's first frame), new-feed (owed after a start that opened a new feed), after-send-error (owed after a failed send), too-old-output-limit (a pair older than the output limit when taken, whose plan may show a kept frame or was made under other settings), too-old-hold-bound (any other pair older than the hold bound when taken), hold-ended (the frame sent again reached the hold bound), no-pair-in-time (no pair within the output limit and nothing to send again), capture-timeout (the pair's frame is the capture's timeout), capture-error (any other capture error, the closed feed's included), cover-unavailable (the cover cannot be built or is in back-off); a frame that turned late while drawn has the fallback cover-failed/output/retry and no cause
# a neutral row the policy planned prints neutral-policy, and a plan that compose refused prints its own word: both have a fallback and no cause
# cause column: a word is exact (the status copy the reader took for that row named that very sent frame); - on a neutral row with no fallback means the copy no longer held, or after 1000 copies more did not yet hold, that row's cause: unknown, never guessed; on every other row - is the only value; the totals' neutral causes come from the final status, not from the reader; the totals' capture-timeout rows named can be fewer than the capture-timeout count when rows went unnamed; with --frames each of them also gets a t line (t, a tab, seen_ms) after the f lines
# cover_blurred column: blurred when the cover drew a mask region of that frame as its blur (no pose, no shape, or the mask refused), no when it did not, both from the status copy the reader took for that row when it was exactly that row's (it had counted that frame and none after it); - otherwise, on a lost row and on a frame sent again: unknown, never guessed
# cover_unmasked column: unmasked when the cover left a face of that frame without its mask or blur (the health-mask style after the hold's first mask; also a standing picture kept with such a face), no when it did not, both from the status copy the reader took for that row when it was exactly that row's (it had counted that frame and none after it); - otherwise, on a lost row and on a frame sent again: unknown, never guessed; it counts only a face the cover had a region for: a face shown under "show as is", or one for which no region was planned, is not counted; in --lockstep the unknown count must be 0; otherwise the count is incomplete and the run is not used
# mask_light column: the scene light's value the cover call drew that frame's masks with, as the plan gave it to the cover (0 before the light's first contribution, for a plan with no mask pose and for a late plan), four decimals; - for a send no cover call made, ? where the call cannot be told
# columns: send seen_ms kind policy fallback tag age_ms planned corners stand regions plans cause cover_blurred cover_unmasked mask_light trailing
0	50.0	live	covered	-	0	50.0	0	4	0	0	none	-	-	-	0.0000	-
# sends 1: again 0, live 1, stood 0, kept 0, neutral 0, whole 0, lost 0, ? 0
# feed: delivered 2, skipped 0, unreadable 0, late max 0.0 ms, late mean 0.0 ms, late over a frame period 0
# status: sent 1, neutral_sent 0, not_sent 0, dropped_pairs 0, late 0, composed_frames 0, resent 0, sent_late 0, late_sends 0
# capture timeouts: 0 (0 after the last delivery; the first of them may have ended just before it)
# neutral causes: start-up 0, new-feed 0, after-send-error 0, too-old-output-limit 0, too-old-hold-bound 0, hold-ended 0, no-pair-in-time 0, capture-timeout 0, capture-error 0, cover-unavailable 0; rows named 0 of 0 bare neutral rows read; cause waits 0; capture-timeout rows named 0
# cover blurred a mask: 0 rows; unknown 1 rows
# cover left a face unmasked: 0 rows; unknown 1 rows
# ring: overwritten 0; reader copies: sum 0.0 ms, max 0.0 ms
# gate: asked 1, ready 0, ready_to_start 0, nose test refused 0, verdicts unrecorded 0
# crops: detection 0, tracked 0, unrecorded 0, unpaired 0
# landmarks: runs 1, returned 1, errors 0, builds 0, failed builds 0
# delays slept: detect 0 calls, min -, mean -, max -; landmarks 0 calls, min -, mean -, max -; cover 0 calls, min -, mean -, max -
# faults: detect errors asked 0 fired 0, detect panics asked 0 fired 0, landmark errors asked 0 fired 0, landmark panics asked 0 fired 0, cover errors asked 0 fired 0, refusals failed 0; asked, not delivered: detect -; landmarks -; cover -
# corners read: 4 1, 3 0, 2 0, 1 0, 0 0, disagree 0, unreadable frames 0
# cover calls: begun 1, returned 1, inner errors 0, overflow 0
# plans: composed rows 1, unmarked 0, policy differs 0, stand asked and drawn live 0, stood without a stand asked 0, order rule differs 0, held or stood frames that show a frame whose own row was not sent 0
# frame totals: delivered 2, not detected 1, detect panics 0, detect errors 0, detected and not composed 0, composed 1, unaccounted 0; composed and refilled neutral 0, composed and not sent first 0, frames with two cover calls 0, composes without a frame 0, composed without a returned detect 0; dropped at the capture pool 0; detect calls begun 1 returned 1, unrecorded 0, recorded twice 0
# stands: 0, stand rows whose kept frame did not read 0
# load check: fed late by 0.0 ms on average (max 0.0 ms), 1 of 2 delivered frames never reached the detector
# valid
"#;

    /// `text`'s lines, with the two lines that depend on the build left out.
    fn without_build_lines(text: &str) -> Vec<String> {
        text.replace("\r\n", "\n")
            .lines()
            .filter(|line| {
                !line.starts_with("# WARNING: a debug build") && !line.starts_with("# build: ")
            })
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn the_report_without_matte_flags_equals_the_golden_of_main() {
        let golden: Vec<String> = GOLDEN
            .replace("\r\n", "\n")
            .lines()
            .map(str::to_owned)
            .collect();
        assert_eq!(
            without_build_lines(&report(&options(false), 3, &measured())),
            golden
        );
        // A matte recorded but not asked for prints nothing.
        assert_eq!(
            without_build_lines(&report(&options(false), 3, &measured_with_matte())),
            golden
        );
    }

    /// A line only `--matte` prints.
    fn matte_line(line: &str) -> bool {
        line.starts_with("# matte")
            || line.starts_with("# composite")
            || line.starts_with("# WARNING: the matte")
            || line.starts_with("# WARNING: matte")
            || line.starts_with("# WARNING: the composite")
            || line.starts_with("# WARNING: every matte")
            || line.starts_with("# WARNING: no matte")
    }

    #[test]
    fn matte_section_is_all_that_differs() {
        for composite in [false, true] {
            let measured = measured_with_matte();
            let without = without_build_lines(&report(&options(false), 3, &measured));
            let with = without_build_lines(&report(&matte_options(composite), 3, &measured));
            let fields = if composite { 7 } else { 5 };
            let mut columns = matte::text::MATTE_COLUMNS.to_owned();
            if composite {
                columns.push_str(matte::text::COMPOSITE_COLUMNS);
            }
            let stripped: Vec<String> = with
                .iter()
                .filter(|line| !matte_line(line))
                .map(|line| match line.strip_prefix("# columns: ") {
                    Some(_) => line.strip_suffix(columns.as_str()).unwrap().to_owned(),
                    None if line.starts_with('#') => line.clone(),
                    None => {
                        let cells: Vec<&str> = line.split('\t').collect();
                        cells[..cells.len() - fields].join("\t")
                    }
                })
                .collect();
            assert_eq!(stripped, without, "composite {composite}");
            let row = with.iter().find(|line| line.starts_with("0\t")).unwrap();
            let tail: Vec<&str> = row.split('\t').rev().take(fields).collect();
            let expected: &[&str] = if composite {
                &["4.5", "drawn", "-", "12.3", "33.0", "1", "used"]
            } else {
                &["-", "12.3", "33.0", "1", "used"]
            };
            assert_eq!(tail, expected, "composite {composite}");
        }
    }

    #[test]
    fn lockstep_prints_dash_for_segment_and_composite_ms_and_counts_in_totals() {
        let options = Options {
            mode: args::Mode::Lockstep,
            ..matte_options(true)
        };
        let mut measured = measured_with_matte();
        measured.feed.lockstep = true;
        let text = report(&options, 3, &measured).replace("\r\n", "\n");
        let row = text.lines().find(|line| line.starts_with("0\t")).unwrap();
        let tail: Vec<&str> = row.split('\t').rev().take(7).collect();
        assert_eq!(tail, ["-", "drawn", "-", "-", "33.0", "1", "used"]);
        let line = |start: &str| {
            text.lines()
                .find(|line| line.starts_with(start))
                .unwrap()
                .to_owned()
        };
        assert_eq!(
            line("# matte: runs"),
            "# matte: runs 2, errors 0, skipped by schedule 0, replaced in the mailbox 0, runner rebuild failed 0; \
             segment 2 calls, min -, mean -, max -; hand-over 0 calls, min -, mean -, max -"
        );
        assert_eq!(
            line("# matte per cover call:"),
            "# matte per cover call: used 1, none 0, evicted 0, stood 0, unknown 0, whole 0"
        );
        assert_eq!(
            line("# composite per cover call:"),
            "# composite per cover call: drawn 1, blur errors 0, panicked 0; composite 1 calls, min -, mean -, max -"
        );
        // Paced, the same times print.
        let paced = report(&matte_options(true), 3, &measured_with_matte()).replace("\r\n", "\n");
        assert!(
            paced.contains("segment 2 calls, min 8.0 ms, mean 10.0 ms, max 12.0 ms"),
            "{paced}"
        );
    }

    #[test]
    fn rows_sent_again_lost_or_neutral_print_dash_in_the_matte_columns() {
        let mut measured = measured_with_matte();
        let live = measured.readings.records[0].clone().unwrap();
        let again = rows::Read {
            resent: true,
            ..live.clone()
        };
        let neutral = rows::Read {
            policy: PolicyOutput::Neutral,
            tags: Some(sent_tags(0, 9)),
            ..live.clone()
        };
        measured.readings.records = vec![Some(live), Some(again), None, Some(neutral)];
        let text = report(&matte_options(true), 3, &measured).replace("\r\n", "\n");
        let rows: Vec<&str> = text.lines().filter(|line| !line.starts_with('#')).collect();
        assert_eq!(rows.len(), 4);
        let tail = |row: &str| row.split('\t').rev().take(7).collect::<Vec<_>>().join(",");
        assert_eq!(tail(rows[0]), "4.5,drawn,-,12.3,33.0,1,used");
        for row in &rows[1..] {
            assert_eq!(tail(row), "-,-,-,-,-,-,-", "{row}");
        }
    }

    #[test]
    fn a_matte_thread_panic_still_prints_the_report_with_its_warning() {
        let panicking: matte::SegmenterFactory = Arc::new(|| {
            Ok(
                Box::new(|_: &[f32], _: &mut [f32]| -> Result<(), StageError> {
                    panic!("the matte model panicked")
                }) as matte::Segmenter,
            )
        });
        let ask = args::MatteAsk {
            thread: args::MatteThread::Own,
            ..matte_ask(false)
        };
        let setup = matte::MatteSetup {
            make: panicking,
            composite: None,
        };
        let run = matte::MatteRun::start(setup, &ask).unwrap();
        let mut segmenting = run.segmenting.build().unwrap();
        let input = tagged(40, 30, 0);
        segmenting.segment(&input.frame(fixed_generation(1), 0, at_ms(0)));
        let mut measured = measured();
        measured.matte = Some(run.finish(matte::tests::JOIN_BOUND).unwrap());
        let options = Options {
            matte: Some(ask),
            ..options(false)
        };
        let text = report(&options, 3, &measured).replace("\r\n", "\n");
        assert!(
            text.lines()
                .any(|line| line == "# WARNING: the matte thread panicked"),
            "{text}"
        );
        assert!(text.contains("# matte: runs 1, errors 0,"), "{text}");
        assert_eq!(text.lines().last(), Some("# valid"));
    }

    #[test]
    fn nothing_printed_is_a_path_or_a_matte_value() {
        let options = matte_options(true);
        let text = report(&options, 3, &measured_with_matte());
        let debug = format!("{options:?}");
        for printed in [&text, &debug] {
            assert!(!printed.contains("person-name"), "{printed}");
            assert!(!printed.contains("sentinel"), "{printed}");
        }
        let failure = read_matte_model("/sentinel/person-name/missing.onnx")
            .err()
            .unwrap();
        let (status, said) = failure_text(&failure, Vec::new());
        assert_eq!(status, 2);
        assert!(
            said.starts_with("replay_measure: cannot read the --matte model ("),
            "{said}"
        );
        assert!(
            !said.contains("person-name") && !said.contains("sentinel"),
            "{said}"
        );
        // The weights live in the table and are never handed to the report:
        // a table full of a sentinel value prints none of it.
        let table = matte::MatteTable::new(SegmenterKind::Landscape);
        put_matte(&table, 0, 0.123_456);
        assert!(!format!("{table:?}").contains("0.123"));
        assert!(!text.contains("0.123"));
    }

    /// The last `# matte: ` line of the report of [`measured_with_matte`]
    /// (with `--matte --composite blur`), changed by `change`.
    fn matte_verdict(change: impl FnOnce(&mut Measured)) -> String {
        let mut measured = measured_with_matte();
        change(&mut measured);
        let text = report(&matte_options(true), 3, &measured).replace("\r\n", "\n");
        let lines: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("# matte verdict: "))
            .collect();
        lines.last().unwrap().to_string()
    }

    fn report_of(measured: &mut Measured) -> &mut matte::MatteReport {
        measured.matte.as_mut().unwrap()
    }

    const DISCARD: &str = "# matte verdict: discard this run";

    #[test]
    fn a_clean_matte_run_reads_ok() {
        assert_eq!(matte_verdict(|_| ()), "# matte verdict: ok");
        // The tool's own verdict is unchanged by the matte line.
        let text = report(&matte_options(true), 3, &measured_with_matte());
        assert_eq!(text.replace("\r\n", "\n").lines().last(), Some("# valid"));
    }

    #[test]
    fn a_run_whose_every_matte_run_failed_reads_discard() {
        let failed = |m: &mut Measured| report_of(m).errors = report_of(m).runs;
        assert_eq!(matte_verdict(failed), DISCARD);
    }

    #[test]
    fn a_run_with_no_matte_run_reads_discard() {
        assert_eq!(matte_verdict(|m| report_of(m).runs = 0), DISCARD);
    }

    #[test]
    fn a_run_with_a_failed_runner_rebuild_reads_discard() {
        assert_eq!(matte_verdict(|m| report_of(m).rebuild_failed = 1), DISCARD);
    }

    #[test]
    fn a_run_whose_matte_thread_panicked_reads_discard() {
        assert_eq!(
            matte_verdict(|m| report_of(m).thread_panicked = true),
            DISCARD
        );
    }

    #[test]
    fn a_run_whose_composite_panicked_reads_discard() {
        let panicked = |m: &mut Measured| {
            let mut call = m.composes.calls()[0];
            if let Some(used) = &mut call.matte {
                used.composite = Some(matte::Composited::Panicked);
            }
            let mut composes = Composes::with_capacity(4);
            composes.record(call);
            m.composes = composes;
        };
        assert_eq!(matte_verdict(panicked), DISCARD);
    }

    #[test]
    fn a_run_whose_matte_thread_did_not_stop_reads_discard() {
        assert_eq!(matte_verdict(|m| report_of(m).thread_left = true), DISCARD);
    }

    #[test]
    fn a_matte_run_with_no_run_warns_that_none_was_made() {
        let mut measured = measured_with_matte();
        report_of(&mut measured).runs = 0;
        let text = report(&matte_options(false), 3, &measured).replace("\r\n", "\n");
        let warnings: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("# WARNING: ") && matte_line(line))
            .collect();
        assert_eq!(warnings, ["# WARNING: no matte run was made"]);
    }

    #[test]
    fn a_failed_detect_is_not_segmented() {
        let recorders = test_recorders(8, 0);
        let runs = Arc::new(AtomicU64::new(0));
        let parts = segmenting_parts(2, filling(0.5, &runs));
        let failing = Arc::new(AtomicBool::new(true));
        let fails = Arc::clone(&failing);
        let make = move || {
            Ok(FixedDetector {
                found: Vec::new(),
                fail: fails.load(Ordering::Relaxed).then_some(StageError {
                    stage: Stage::Detect,
                    recovery: Recovery::Retry,
                }),
            })
        };
        let mut detectors = seeing(
            make,
            recorders.seen(),
            recorders.detect_delay.clone(),
            Some(parts.clone()),
        );
        // Call 0 fails: its error comes back and no matte is made.
        assert!(detect_frame(&mut detectors().unwrap(), 0).is_err());
        assert_eq!(runs.load(Ordering::Relaxed), 0);
        let none = parts
            .sink
            .table
            .newest_for(matte::tests::stamp(1, 0, 0), None);
        assert_eq!(none, matte::Lookup::None);
        // The schedule's count still advanced: call 1 is passed over, call
        // 2 segments.
        failing.store(false, Ordering::Relaxed);
        let mut detector = detectors().unwrap();
        assert_eq!(detect_frame(&mut detector, 1), Ok(0));
        assert_eq!(runs.load(Ordering::Relaxed), 0);
        assert_eq!(detect_frame(&mut detector, 2), Ok(0));
        assert_eq!(runs.load(Ordering::Relaxed), 1);
        let report = parts.sink.totals.report(0);
        assert_eq!((report.runs, report.errors, report.skipped), (1, 0, 1));
    }

    #[test]
    fn an_inline_segmenter_panic_is_counted_and_reads_discard() {
        let recorders = test_recorders(8, 0);
        let panicking: matte::SegmenterFactory = Arc::new(|| {
            Ok(
                Box::new(|_: &[f32], _: &mut [f32]| -> Result<(), StageError> {
                    panic!("the matte model panicked")
                }) as matte::Segmenter,
            )
        });
        let parts = segmenting_parts(1, panicking);
        let make = || {
            Ok(FixedDetector {
                found: vec![detection()],
                fail: None,
            })
        };
        let mut detector = seeing(
            make,
            recorders.seen(),
            recorders.detect_delay.clone(),
            Some(parts.clone()),
        )()
        .unwrap();
        // The panic still leaves the wrapper's `detect`, as a detect panic
        // would, and the call is not recorded as returned.
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            detect_frame(&mut detector, 6)
        }));
        assert!(caught.is_err());
        assert_eq!(recorders.detects.copy().of(6), Some(Detected::Entered));
        let counts = recorders.counters.snapshot();
        assert_eq!((counts.detect_entered, counts.detect_returned), (1, 0));
        let report = parts.sink.totals.report(0);
        assert_eq!((report.runs, report.segmenter_panicked), (1, 1));
        let mut text = String::new();
        matte::text::warnings(&mut text, &report, &[]);
        assert_eq!(
            text,
            "# WARNING: the segmenter panicked 1\n# matte verdict: discard this run\n"
        );
    }

    /// The parts of the real second cover, at the size of `cover_at`'s
    /// frames, with this tool's settings, as `real_cover` builds the first.
    fn real_composite_parts(size: FrameSize) -> matte::CompositeParts {
        let artwork = artwork::load().unwrap();
        matte::CompositeParts {
            size,
            render: settings(FaceLost::Blur, &artwork).render,
            covers: artwork.covers,
        }
    }

    #[test]
    fn the_real_compositor_draws_a_frame() {
        let recorders = test_recorders(0, 8);
        let table = Arc::new(matte::MatteTable::new(SegmenterKind::Landscape));
        put_matte(&table, 3, 0.5);
        let parts = matte::CoverMatteParts {
            table: Arc::clone(&table),
            composite: Some(real_composite_parts(FrameSize::new(40, 30).unwrap())),
            totals: Arc::new(matte::MatteTotals::default()),
        };
        let mut cover = MarkingCover {
            inner: ShowsFrame(3),
            log: Arc::clone(&recorders.log),
            delayer: recorders.cover_delay.clone(),
            matte: Some(parts.build()),
        };
        let bytes = cover_at(&mut cover, 3, PolicyOutput::Covered);
        let used = matte_uses(&recorders)[0].unwrap();
        assert!(
            matches!(used.composite, Some(matte::Composited::Drawn(_))),
            "{used:?}"
        );
        // Half the cover's 0x40 and half the blur of the input, which is
        // black away from its corner tags.
        let middle = &bytes[(15 * 40 + 20) * 4..][..4];
        assert_ne!(middle[..3], [0x40; 3], "{middle:?}");
        assert_eq!((shown(&bytes), mark_of(&bytes)), (Some(3), Some(0)));
    }

    #[test]
    fn a_compositor_that_cannot_be_built_turns_compositing_off_and_is_counted() {
        let recorders = test_recorders(0, 8);
        let totals = Arc::new(matte::MatteTotals::default());
        // So wide that the product's strong blur refuses its scratch size
        // (its downscale factor overflows) before anything is allocated.
        let too_wide = FrameSize::new(400_000, 1).unwrap();
        let parts = matte::CoverMatteParts {
            table: Arc::new(matte::MatteTable::new(SegmenterKind::Landscape)),
            composite: Some(real_composite_parts(too_wide)),
            totals: Arc::clone(&totals),
        };
        let mut covers = marking(
            |()| Ok(ShowsFrame(3)),
            Arc::clone(&recorders.log),
            recorders.cover_delay.clone(),
            Some(parts),
        );
        // The product's cover is still built, without a compositor.
        let cover = covers(()).unwrap();
        assert!(cover.matte.as_ref().is_some_and(|m| m.compositor.is_none()));
        let report = matte::MatteReport {
            runs: 1,
            ..totals.report(0)
        };
        assert_eq!(report.compositor_build_failed, 1);
        let mut text = String::new();
        matte::text::warnings(&mut text, &report, &[]);
        assert_eq!(
            text,
            "# WARNING: compositor build failed 1\n# matte verdict: discard this run\n"
        );
    }

    /// A covered row whose status copy said `matte_available` (`None`: the
    /// copy was not the row's own).
    fn matte_row(matte_available: Option<bool>, resent: bool) -> Record {
        Some(rows::Read {
            seen_at: Duration::ZERO,
            resent,
            policy: PolicyOutput::Covered,
            fallback: None,
            tags: None,
            cause: None,
            mask_blurred: None,
            unmasked: None,
            matte_available,
        })
    }

    #[test]
    fn the_background_lines_count_known_rows_and_the_runs_median_of_an_odd_count() {
        let ms = Duration::from_millis;
        let records = [
            None,
            matte_row(Some(false), false),
            matte_row(None, false),
            matte_row(Some(true), false),
            matte_row(Some(true), true),
            matte_row(Some(true), false),
        ];
        let mut text = String::new();
        let timing = Timing {
            effect_frames: 4,
            matte_frames: [2, 0],
            matte_gaps: 1,
            matte_ages: [1, 0, 1, 0, 0, 0, 0, 0],
            matte_runs: [[0, 2, 0, 0, 0, 1], [0; 6]],
            ..Timing::ZERO
        };
        background_lines(
            &mut text,
            BackgroundState::Running,
            &records,
            &[
                (SegmenterKind::Landscape, ms(9)),
                (SegmenterKind::Landscape, ms(4)),
                (SegmenterKind::Landscape, ms(5)),
            ],
            (&timing, None),
        );
        assert_eq!(
            text,
            "# background: running\n\
             # sends with a matte available: 2 of 3 read exactly\n\
             # effect frames: 4; with a matte: landscape 2, multiclass 0; without: 2\n\
             # matte gaps: 1; matte ages: [1, 0, 1, 0, 0, 0, 0, 0]\n\
             # matte runs: landscape [0, 2, 0, 0, 0, 1], multiclass [0, 0, 0, 0, 0, 0]\n\
             # (counted at this run's pace: frames from disk and a sink that never blocks; \
             not a camera under a meeting app's load)\n\
             # first send with a matte available: 3\n\
             # segmenter runs: 3, median 5.0 ms, max 9.0 ms\n"
        );
    }

    /// Options of a valid background run, with `--multiclass f` when asked.
    fn background_options(multiclass: bool) -> Options {
        let extra = if multiclass { " --multiclass f" } else { "" };
        let line = format!(
            "--onnxruntime /lib/ort --model y --landmarks l --size 1280x720 --fps 30 \
             --background blur --segmenter s{extra} a"
        );
        let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        args::parse_args(&words).unwrap()
    }

    #[test]
    fn the_multiclass_source_carries_the_bundled_hash_and_the_named_file() {
        let source = multiclass_source(&background_options(true)).unwrap();
        assert_eq!(source.model, PathBuf::from("f"));
        assert_eq!(source.model_sha256, garim_app::install::MULTICLASS_SHA256);
        assert!(multiclass_source(&background_options(false)).is_none());
    }

    /// The run's one choice: the `Replay` the real run starts carries the
    /// very `Arc` kept for the summary (`ptr_eq`); neither the landscape
    /// factory nor the preparation holds a share of it (the strong count is
    /// the two: the replay's and the kept one); and `finished` hands that
    /// same `Arc` to `Measured`. It starts at Multiclass with the option,
    /// with a preparation, and at Landscape without, with none. The one link
    /// left to the code is `replay_with` passing `Replay::choice`, its mark
    /// and its preparation on to `Pipeline::start` (through `start` and
    /// `start_pipeline`): reaching it would start a pipeline.
    #[test]
    fn one_choice_is_held_by_the_factory_the_replay_and_the_summary() {
        for (multiclass, kind) in [
            (true, garim_vision::SegmenterKind::Multiclass),
            (false, garim_vision::SegmenterKind::Landscape),
        ] {
            let options = background_options(multiclass);
            assert_eq!(multiclass_source(&options).is_some(), multiclass);
            let clip = (vec!["a".to_owned()], vec![Duration::ZERO]);
            let Ok((replay, kept)) = real_replay(&options, clip, None) else {
                panic!("the replay was not built");
            };
            assert!(Arc::ptr_eq(&replay.choice, &kept.choice), "{multiclass}");
            // Kept's and the replay's: the landscape-only factory and the
            // preparation hold no choice.
            assert_eq!(Arc::strong_count(&kept.choice), 2, "{multiclass}");
            assert_eq!(replay.preparation.is_some(), multiclass);
            assert_eq!(kept.choice.kind(), kind);
            let choice = Arc::clone(&kept.choice);
            drop(replay);
            let measured = finished(measured(), kept);
            let Some(summary) = measured.choice.as_ref() else {
                panic!("no choice for the summary");
            };
            assert!(Arc::ptr_eq(summary, &choice), "{multiclass}");
        }
    }

    #[test]
    fn the_summary_names_the_effect_frames_by_matte_size() {
        use garim_vision::SegmenterKind::{Landscape, Multiclass};
        // The words follow `MATTE_SIZES`' order.
        assert_eq!(
            garim_render::MATTE_SIZES,
            [
                (Landscape.width(), Landscape.height()),
                (Multiclass.width(), Multiclass.height())
            ]
        );
        let timing = Timing {
            effect_frames: 100,
            matte_frames: [10, 85],
            ..Timing::ZERO
        };
        let caveat = "# (counted at this run's pace: frames from disk and a sink that never \
                      blocks; not a camera under a meeting app's load)\n";
        let mut text = String::new();
        effect_lines(&mut text, &timing, None);
        assert_eq!(
            text,
            format!(
                "# effect frames: 100; with a matte: landscape 10, multiclass 85; without: 5\n\
                 # matte gaps: 0; matte ages: [0, 0, 0, 0, 0, 0, 0, 0]\n\
                 # matte runs: landscape [0, 0, 0, 0, 0, 0], multiclass [0, 0, 0, 0, 0, 0]\n\
                 {caveat}"
            )
        );
        let end = MulticlassEnd {
            kind: Multiclass,
            preparations: 1,
            first_ready: Some(Duration::from_millis(2500)),
        };
        let mut text = String::new();
        effect_lines(&mut text, &timing, Some(end));
        assert!(
            text.ends_with(&format!(
                "{caveat}# segmenter kind at the end: multiclass\n\
                 # multiclass preparations: 1 (first ready after 2500.0 ms)\n"
            )),
            "{text}"
        );
    }

    #[test]
    fn a_missing_multiclass_file_is_a_setup_failure() {
        assert!(check_multiclass_file(&background_options(false)).is_ok());
        assert!(matches!(
            check_multiclass_file(&background_options(true)),
            Err(Failure::Setup(_))
        ));
    }

    #[test]
    fn a_held_or_untried_lock_refuses_the_multiclass_run() {
        use garim_app::instance::Refusal;
        for (refusal, expected) in [
            (
                Refusal::Held,
                "--multiclass: Garim is running; quit it first",
            ),
            (
                Refusal::Unavailable(std::io::ErrorKind::NotFound),
                "--multiclass: Garim's one-instance lock could not be tried (entity not \
                 found); the run is refused, since it cannot tell that Garim is not running",
            ),
            (
                Refusal::BelowMedium,
                "--multiclass: Garim's one-instance lock was not tried",
            ),
        ] {
            let Failure::Setup(words) = lock_refused(refusal) else {
                panic!("{refusal:?}");
            };
            assert_eq!(words, expected, "{refusal:?}");
        }
    }

    /// The end line: multiclass when the choice still allows it and a
    /// multiclass matte was drawn; landscape (not switched) when it allows
    /// it and none was; landscape (fell back) when the choice fell back,
    /// whatever was drawn.
    #[test]
    fn the_end_line_says_multiclass_not_switched_or_fell_back() {
        use garim_vision::SegmenterKind::{Landscape, Multiclass};
        for (kind, multiclass_frames, word) in [
            (Multiclass, 3, "multiclass"),
            (Multiclass, 0, "landscape (not switched)"),
            (Landscape, 3, "landscape (fell back)"),
            (Landscape, 0, "landscape (fell back)"),
        ] {
            let timing = Timing {
                effect_frames: 10,
                matte_frames: [5, multiclass_frames],
                ..Timing::ZERO
            };
            let end = MulticlassEnd {
                kind,
                preparations: 0,
                first_ready: None,
            };
            let mut text = String::new();
            effect_lines(&mut text, &timing, Some(end));
            assert!(
                text.contains(&format!("# segmenter kind at the end: {word}\n")),
                "{text}"
            );
        }
    }

    /// The preparations line: none, one with the first ready time, several
    /// with the first one's.
    #[test]
    fn the_preparations_line_counts_and_times_the_first() {
        let ms = Duration::from_millis;
        for (preparations, first_ready, line) in [
            (0, None, "# multiclass preparations: 0\n"),
            (
                1,
                Some(ms(1234)),
                "# multiclass preparations: 1 (first ready after 1234.0 ms)\n",
            ),
            (
                3,
                Some(ms(250)),
                "# multiclass preparations: 3 (first ready after 250.0 ms)\n",
            ),
        ] {
            let end = MulticlassEnd {
                kind: SegmenterKind::Multiclass,
                preparations,
                first_ready,
            };
            let mut text = String::new();
            effect_lines(&mut text, &Timing::ZERO, Some(end));
            assert!(text.ends_with(line), "{text}");
        }
    }

    /// The first preparation's return is timed from the run's first
    /// delivered frame, on the tool's clock: `finished` takes it from the
    /// kept stage and the run's start and deliveries.
    #[test]
    fn the_first_preparation_is_timed_from_the_first_delivered_frame() {
        let ms = Duration::from_millis;
        let options = background_options(true);
        let clip = (vec!["a".to_owned()], vec![Duration::ZERO]);
        let Ok((_replay, kept)) = real_replay(&options, clip, None) else {
            panic!("the replay was not built");
        };
        // The run starts at 0 (`measured()`'s `t0`); frame 0 was not
        // delivered, frame 1 at 500 ms and frame 2, the first delivered,
        // at 300 ms (a delivery is stored as nanoseconds plus one). Two
        // preparations returned, at 900 and 4000 ms.
        kept.prepared.returned(CaptureTime::from_duration(ms(900)));
        kept.prepared.returned(CaptureTime::from_duration(ms(4000)));
        let mut run = measured();
        run.delivered = vec![0, 500_000_001, 300_000_001];
        let measured = finished(run, kept);
        assert_eq!(
            (measured.preparations, measured.first_ready),
            (2, Some(ms(600)))
        );
    }

    #[test]
    fn the_usage_text_names_the_multiclass_option() {
        let usage = USAGE.replace("\r\n", "\n").replace('\n', " ");
        for words in [
            "--multiclass <selfie_multiclass_256x256 .onnx>",
            "# effect frames:",
            "# matte gaps: <n>; matte ages: [<8 counts>]",
            "# matte runs: landscape [<6 counts>], multiclass [<6 counts>]",
            "matte gaps counts the runs of effect frames without a matte",
            "matte ages counts the effect frames with a matte",
            "matte runs counts the segmenter's runs in the pipeline",
            "# segmenter kind at the end:",
            "# multiclass preparations:",
            "starts on the landscape model and switches to the multiclass model",
            "HOLDS GARIM'S ONE-INSTANCE LOCK UNTIL IT EXITS",
            "for macOS",
            "while Garim is restarting itself",
            "may create Garim's configuration directory and its lock file",
            "uses and sweeps Garim's own CoreML cache directory",
            "made again after a failure of the multiclass model",
            "left to end by itself as the process exits",
            "the preparations line tells the two apart",
            "# segmenter runs, landscape:",
        ] {
            assert!(usage.contains(words), "{words}");
        }
    }

    #[test]
    fn the_background_lines_take_the_mean_of_the_middle_two_runs_of_an_even_count() {
        let ms = Duration::from_millis;
        let mut text = String::new();
        let runs = [ms(8), ms(4), ms(6), ms(20)].map(|run| (SegmenterKind::Landscape, run));
        background_lines(
            &mut text,
            BackgroundState::Running,
            &[],
            &runs,
            (&Timing::ZERO, None),
        );
        assert!(
            text.ends_with("# segmenter runs: 4, median 7.0 ms, max 20.0 ms\n"),
            "{text}"
        );
    }

    /// With `--multiclass` the runs are told apart by the kind that ran:
    /// one line per kind, each with the figures of the one line, a kind
    /// with no run its count 0.
    #[test]
    fn with_the_multiclass_option_the_runs_are_split_by_kind() {
        use garim_vision::SegmenterKind::{Landscape, Multiclass};
        let ms = Duration::from_millis;
        let end = MulticlassEnd {
            kind: Multiclass,
            preparations: 1,
            first_ready: Some(ms(100)),
        };
        let lines = |runs: &[(SegmenterKind, Duration)]| {
            let mut text = String::new();
            background_lines(
                &mut text,
                BackgroundState::Running,
                &[],
                runs,
                (&Timing::ZERO, Some(end)),
            );
            text
        };
        let both = [
            (Landscape, ms(8)),
            (Multiclass, ms(30)),
            (Landscape, ms(4)),
            (Multiclass, ms(50)),
            (Multiclass, ms(40)),
        ];
        let text = lines(&both);
        assert!(
            text.ends_with(
                "# segmenter runs, landscape: 2, median 6.0 ms, max 8.0 ms\n\
                 # segmenter runs, multiclass: 3, median 40.0 ms, max 50.0 ms\n"
            ),
            "{text}"
        );
        assert!(!text.contains("# segmenter runs:"), "{text}");
        let text = lines(&[(Landscape, ms(8))]);
        assert!(
            text.ends_with(
                "# segmenter runs, landscape: 1, median 8.0 ms, max 8.0 ms\n\
                 # segmenter runs, multiclass: 0\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn the_background_lines_with_no_matte_and_no_run() {
        let records = [matte_row(Some(false), false), matte_row(None, false)];
        let mut text = String::new();
        background_lines(
            &mut text,
            BackgroundState::CannotRun,
            &records,
            &[],
            (
                &Timing::ZERO,
                Some(MulticlassEnd {
                    kind: SegmenterKind::Landscape,
                    preparations: 0,
                    first_ready: None,
                }),
            ),
        );
        assert_eq!(
            text,
            "# background: cannot-run\n\
             # sends with a matte available: 0 of 1 read exactly\n\
             # effect frames: 0; with a matte: landscape 0, multiclass 0; without: 0\n\
             # matte gaps: 0; matte ages: [0, 0, 0, 0, 0, 0, 0, 0]\n\
             # matte runs: landscape [0, 0, 0, 0, 0, 0], multiclass [0, 0, 0, 0, 0, 0]\n\
             # (counted at this run's pace: frames from disk and a sink that never blocks; \
             not a camera under a meeting app's load)\n\
             # segmenter kind at the end: landscape (fell back)\n\
             # multiclass preparations: 0\n\
             # first send with a matte available: none\n\
             # segmenter runs, landscape: 0\n\
             # segmenter runs, multiclass: 0\n"
        );
    }

    #[test]
    fn check_models_fails_on_a_missing_segmenter_file() {
        let Some(library) = std::env::var_os("GARIM_ONNXRUNTIME_TEST_LIBRARY") else {
            panic!("GARIM_ONNXRUNTIME_TEST_LIBRARY is not set");
        };
        let library = PathBuf::from(library);
        let models = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../models");
        let detector = DetectorSource {
            runtime_library: library.clone(),
            model: models.join("yunet/face_detection_yunet_2023mar.onnx"),
            model_sha256: YUNET_SHA256,
            rule: DetectionRule::default(),
        };
        let landmarks = LandmarkSource {
            runtime_library: library.clone(),
            model: models.join("face_landmarks_detector/face_landmarks_detector.onnx"),
            model_sha256: LANDMARKS_SHA256,
        };
        let missing = SegmenterSource {
            runtime_library: library,
            model: models.join("selfie_segmenter_landscape/person-name-absent.onnx"),
            model_sha256: SEGMENTER_SHA256,
        };
        assert!(check_models(&detector, &landmarks, None).is_ok());
        match check_models(&detector, &landmarks, Some(&missing)) {
            Err(Failure::Setup(reason)) => {
                assert!(
                    reason.starts_with("the background model could not be built"),
                    "{reason}"
                );
                assert!(!reason.contains("person-name"), "{reason}");
            }
            _ => panic!("a missing segmenter file passed the check"),
        }
    }
}
