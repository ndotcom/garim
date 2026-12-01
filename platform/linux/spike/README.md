# Track B3 spike: a `v4l2loopback` device fed from Rust

Tools for the spike that feeds ADR-0022 (the Linux virtual-camera
transport). Nothing here is product code. The device label
(`card_label="Garim spike"`), the device numbers (`video_nr=10`, `11`) and
the event ids below are the spike's choices for its runs, not the
product's.

| File | What |
| --- | --- |
| `crates/garim-vcam/examples/spike_b3.rs` | `feed` writes a test picture to a loopback device; `watch-usage` prints the module's client-usage events |
| `reader.html` | a page that reads the device in a browser and logs numbers only |
| `colours.py` | the colour tables the page's `bars` are judged against |

Only synthetic pixels exist, the tool's own drawing or the module's
placeholder, and that holds only because of the preflight below: the
page's first `getUserMedia` opens whichever camera the browser picks.
The page keeps no pixel and logs numbers; no network request is possible
from it (its content security policy forbids every fetch).

## Preflight (required before any browser is started)

Every video node on the machine must be a loopback device. List each
node's driver and stop unless every one is `v4l2 loopback`:

```sh
for node in /dev/video*; do
  driver=$(v4l2-ctl -D -d "$node" | sed -n 's/^\s*Driver name\s*:\s*//p')
  echo "$node $driver"
  [ "$driver" = "v4l2 loopback" ] || { echo "not a loopback device: $node"; exit 1; }
done
```

(`v4l2-ctl --list-devices` shows the same grouped by card.) Why: the
page's first `getUserMedia({video: true})` opens whichever camera the
browser picks, before the page has seen any label, and a page cannot read
`GARIM_OPEN_REAL_CAMERA` or any other switch of the machine. A real
camera present at that moment would be opened. Run the check again
immediately before every browser launch.

The page's own first open is also a reader: under `watch-usage` it shows
as a start and a stop before the labelled device is opened. The page logs
`{step: "first", label}` so those events can be told apart.

## The tool

```sh
cargo build --release -p garim-vcam --example spike_b3
target/release/examples/spike_b3 feed /dev/video10 1280x720 yuyv 30 [--frames N] [--hold-after-one] [--no-parm]
target/release/examples/spike_b3 watch-usage /dev/video10
```

Every line is `key=value ...` ending with `epoch_ms=` (the realtime clock,
the same clock as the page's `epoch_ms`). Exit status: 0 done, 1 output
failed, 2 usage, 5 a device call failed (`error_step=` names it, `errno=`
where there is one), 7 not Linux.

`feed` refuses a device whose driver is not exactly `v4l2 loopback`
(`error_step=not_loopback`, before any other call), a format other than
the one asked for (`error_step=format_not_granted`) and a frame interval
other than `1/fps` (`error_step=parm_not_granted`), and stops at a short
`write` (`error_step=short_write`). The width must be a multiple of 64,
the height even and at least 72, the rate 1 to 1000 (the module's own
bound, `v4l2loopback.c` L257 and L646-649 at v0.15.4).

The picture: the top half is eight 75 % colour bars (white, yellow, cyan,
green, magenta, red, blue, black) as BT.601 limited-range Y'CbCr bytes;
the bottom half is mid-grey (Y' 126) with a black block `width/8` wide and
`height/4` high whose left edge is at `(frame mod 56) * width/64`. The page
reads the block's position as `block_index` (0..55), so a skipped or
repeated frame shows as a jump in the index. The index wraps at 56, so it
aliases: a drop of a multiple of 56 frames is invisible, and a gap of 29
to 55 frames reads as `went_back`, not as a skip.

`watch-usage` makes the same driver check, then subscribes, with
`V4L2_EVENT_SUB_FL_SEND_INITIAL`, to `0x10E00001` (upstream's
`V4L2_EVENT_PRI_CLIENT_USAGE`, `v4l2loopback.c` lines 818-821 at v0.15.4)
and to `0x08000000`. A failed subscription prints `subscribe id= errno=`
and the other goes on; when both fail it stops with
`error_step=subscribe errno=<the last>`. Events print as `event id= count=
sequence=`; the module keeps one event per id, so a start and stop between
two reads merge, and a gap in `sequence` shows it.

Ubuntu's compatibility patch (`0001-v4l2loopback-backward-compatibility-for-v4l2-relayd.patch`),
the source of the second id: to be read from the guest's package source
before the runs and recorded here.

## The page

Load `reader.html` from `file://` with a query:

| Query | Does |
| --- | --- |
| `selftest=1` | runs the frame analysis, the step counting and the label match on built-in cases; logs a pass or fail per case, then `done`; no camera |
| `mode=enumerate` | `enumerateDevices()` only; logs `videoinputs` and `labels` |
| `mode=read&label=<label>&seconds=<n>` | opens any camera once (so labels are given out; logs its label), finds the one input labelled exactly `<label>` (or `<label> (…)`, the `vid:pid` suffix Chromium adds to some labels), opens it, logs `settings` and track events, analyses every presented frame, and after `n` seconds logs the summary, the change log in records of 100, `done`, and closes |
| `width=`, `height=`, `fps=` | constraints for the second open (Q9); with `width` or `height` the picture may be cropped or scaled, so only settings, frames and intervals are reported (`analysis: "off"`) |

Every record is a console line `GARIM_B3 <json>` with `epoch_ms`. A run
without `{"done":true}` is a failed run. Errors: `not_listed` (with the
labels seen), `ambiguous` (more than one label matches), `no_label`,
`bad_seconds` (missing or not a positive number), `no_rvfc` (the browser
lacks `requestVideoFrameCallback`, the only frame clock the page trusts),
`{step: "first" | "open", error}`, `{error: "page"}`. The `<video>` is in
the document (160x90, muted, inline), so whether frames are presented is
not in question.

The summary: `frames`, `interval_median_ms`, `interval_worst_ms`, `bars`
(the last frame's RGB at the eight bar centres), `distinct` (block
positions seen), `went_back` (forward distance mod 56 in 29..55), `skipped`
(2..28), `last_frame_epoch_ms`, `last_change_epoch_ms`, `trailing_stale_ms`
(last change to the summary, or to `ended`), `frames_after_last_change`,
and `changes` (the change log's full length; the log itself keeps the
first 2000). Transitions to or from `null` (no block found) count in
neither `went_back` nor `skipped`.

Chromium (on Ubuntu, a snap: page and profile under `$HOME/snap/chromium/common/`),
with `RUN_SECONDS` the run's `seconds=`:

```sh
RUN_SECONDS=10
timeout $((RUN_SECONDS + 20)) chromium --headless=new --user-data-dir=<profile> \
  --use-fake-ui-for-media-stream --no-first-run --disable-background-networking \
  --enable-logging=stderr --log-level=0 \
  "file://<page>?mode=read&label=Garim%20spike&seconds=$RUN_SECONDS" 2> <scratch>/chromium.txt
```

A line's payload is the text after `GARIM_B3 ` up to the last
`", source:`. Only that payload is copied anywhere (notes, reports,
issues): the rest of the line holds the page's path, which contains the
guest's user name. `--use-fake-ui-for-media-stream` grants the prompt and
keeps the real device list; adding `--use-fake-device-for-media-stream`
replaces the devices with Chromium's own test pattern (used to check the
page off Linux, never for the runs).

Firefox (a snap: profile under `$HOME/snap/firefox/common/`), with a
`user.js` in the profile:

```js
user_pref("media.navigator.permission.disabled", true);
user_pref("media.navigator.streams.fake", false);
user_pref("media.webrtc.camera.allow-pipewire", false);
user_pref("devtools.console.stdout.content", true);
user_pref("dom.allow_scripts_to_close_windows", true);
```

```sh
RUN_SECONDS=10
MOZ_CRASHREPORTER_DISABLE=1 timeout $((RUN_SECONDS + 20)) firefox --headless --no-remote \
  --profile <profile> "file://<page>?mode=read&label=Garim%20spike&seconds=$RUN_SECONDS" > <scratch>/firefox.txt
```

If a headless browser does not open the device, the same run under
`xvfb-run` is next, then a non-snap build; each attempt is recorded.

## Colours

`colours.py tables` decodes the tool's bar bytes as BT.601 limited, BT.709
limited and BT.601 full range (ITU-R BT.601-7, BT.709-6), clamps each
channel to 0..255 and rounds. `d` is the smallest, over the three pairs of
sets, of the largest per-channel difference between the two sets on any
bar; the tolerance is `floor(d/2) - 1`, so a reading within it of one
plain set is outside it for every other plain set. It then prints each
set's transferred set (a browser that also applies a transfer function:
the BT.709 inverse OETF, then the sRGB encoding, per channel, clamped and
rounded), and as `ambiguous` every pair of the six sets closer than twice
the tolerance.

```text
$ python3 -I colours.py tables
bt601_limited 191,191,191 192,192,1 0,191,190 0,191,0 191,0,192 191,0,1 0,1,192 0,0,0
bt709_limited 191,191,191 195,180,0 0,173,193 0,161,0 205,30,197 208,18,0 0,12,200 0,0,0
bt601_full 180,180,180 182,181,13 13,181,181 14,181,13 182,15,183 183,15,15 15,16,184 16,16,16
d 16 tolerance 7
bt601_limited_transferred 198,198,198 198,198,3 0,198,197 0,198,0 198,0,198 198,0,3 0,3,198 0,0,0
bt709_limited_transferred 198,198,198 201,188,0 0,181,199 0,170,0 210,46,203 213,34,0 0,26,206 0,0,0
bt601_full_transferred 188,188,188 189,189,28 28,189,189 29,189,28 189,30,190 190,30,30 30,31,191 31,31,31
ambiguous bt601_limited bt601_limited_transferred distance 7 (under 14)
```

**The one ambiguity.** BT.601 limited and its own transferred set are 7
apart, the tolerance itself, so a value midway between them (3 or 4 off)
is decided by nearness alone. The residual lines of a `verdict` show how
near each set was.

BT.709 limited clips: its cyan's red, among others, comes out below zero
before the clamp. Chromium attaches no colour space to V4L2 frames
(`media/capture/video/linux/v4l2_capture_delegate.cc` L1151-1165 at
a8bc004b), so which reading a browser applies is a result of the runs, not
an assumption.

`colours.py verdict <r,g,b x8>` takes a logged `bars` and prints the
signed residual (logged minus set) against each of the six sets and one
verdict: the nearest set (the largest channel distance over the bars),
named `<set>` or `transfer applied to <set>`, when it is within 7 and the
second nearest is strictly farther; else `no match`, a tie included. An
exact set is 0 from itself and 7 from its transfer; a real transfer is
the reverse. On a flat picture (the
module's placeholder) `no match` is the expected verdict; the placeholder
is recognised by `block_index: null` and its raw values.

```text
$ python3 -I colours.py verdict 191,191,191 195,180,0 0,173,193 0,161,0 205,30,197 208,18,0 0,12,200 0,0,0
residual bt601_limited 0,0,0 3,-12,-1 0,-18,3 0,-30,0 14,30,5 17,18,-1 0,11,8 0,0,0
residual bt709_limited 0,0,0 0,0,0 0,0,0 0,0,0 0,0,0 0,0,0 0,0,0 0,0,0
residual bt601_full 11,11,11 13,-1,-13 -13,-8,12 -14,-20,-13 23,15,14 25,3,-15 -15,-4,16 -16,-16,-16
residual bt601_limited_transferred -7,-7,-7 -3,-18,-3 0,-25,-4 0,-37,0 7,30,-1 10,18,-3 0,9,2 0,0,0
residual bt709_limited_transferred -7,-7,-7 -6,-8,0 0,-8,-6 0,-9,0 -5,-16,-6 -5,-16,0 0,-14,-6 0,0,0
residual bt601_full_transferred 3,3,3 6,-9,-28 -28,-16,4 -29,-28,-28 16,0,7 18,-12,-30 -30,-19,9 -31,-31,-31
verdict bt709_limited
```

The BT.601 limited set, then the same with its 75 % channels +7 (a real
transfer):

```text
$ python3 -I colours.py verdict 191,191,191 192,192,1 0,191,190 0,191,0 191,0,192 191,0,1 0,1,192 0,0,0
residual bt601_limited 0,0,0 0,0,0 0,0,0 0,0,0 0,0,0 0,0,0 0,0,0 0,0,0
residual bt709_limited 0,0,0 -3,12,1 0,18,-3 0,30,0 -14,-30,-5 -17,-18,1 0,-11,-8 0,0,0
residual bt601_full 11,11,11 10,11,-12 -13,10,9 -14,10,-13 9,-15,9 8,-15,-14 -15,-15,8 -16,-16,-16
residual bt601_limited_transferred -7,-7,-7 -6,-6,-2 0,-7,-7 0,-7,0 -7,0,-6 -7,0,-2 0,-2,-6 0,0,0
residual bt709_limited_transferred -7,-7,-7 -9,4,1 0,10,-9 0,21,0 -19,-46,-11 -22,-34,1 0,-25,-14 0,0,0
residual bt601_full_transferred 3,3,3 3,3,-27 -28,2,1 -29,2,-28 2,-30,2 1,-30,-29 -30,-30,1 -31,-31,-31
verdict bt601_limited
$ python3 -I colours.py verdict 198,198,198 199,199,1 0,198,197 0,198,0 198,0,199 198,0,1 0,1,199 0,0,0
residual bt601_limited 7,7,7 7,7,0 0,7,7 0,7,0 7,0,7 7,0,0 0,0,7 0,0,0
residual bt709_limited 7,7,7 4,19,1 0,25,4 0,37,0 -7,-30,2 -10,-18,1 0,-11,-1 0,0,0
residual bt601_full 18,18,18 17,18,-12 -13,17,16 -14,17,-13 16,-15,16 15,-15,-14 -15,-15,15 -16,-16,-16
residual bt601_limited_transferred 0,0,0 1,1,-2 0,0,0 0,0,0 0,0,1 0,0,-2 0,-2,1 0,0,0
residual bt709_limited_transferred 0,0,0 -2,11,1 0,17,-2 0,28,0 -12,-46,-4 -15,-34,1 0,-25,-7 0,0,0
residual bt601_full_transferred 10,10,10 10,10,-27 -28,9,8 -29,9,-28 9,-30,9 8,-30,-29 -30,-30,8 -31,-31,-31
verdict transfer applied to bt601_limited
```

`colours.py selftest` runs the verdict on each plain set, each transferred
set, BT.601 limited with its 75 % channels +3 and +4, and the flat
placeholder colour (242, 180, 114):

```text
$ python3 -I colours.py selftest
selftest bt601_limited pass got='bt601_limited' expected='bt601_limited'
selftest bt709_limited pass got='bt709_limited' expected='bt709_limited'
selftest bt601_full pass got='bt601_full' expected='bt601_full'
selftest bt601_limited_transferred pass got='transfer applied to bt601_limited' expected='transfer applied to bt601_limited'
selftest bt709_limited_transferred pass got='transfer applied to bt709_limited' expected='transfer applied to bt709_limited'
selftest bt601_full_transferred pass got='transfer applied to bt601_full' expected='transfer applied to bt601_full'
selftest bt601_limited_75_percent_plus_3 pass got='bt601_limited' expected='bt601_limited'
selftest bt601_limited_75_percent_plus_4 pass got='transfer applied to bt601_limited' expected='transfer applied to bt601_limited'
selftest placeholder pass got='no match' expected='no match'
selftest cases 9 failed 0
```
