---
status: "accepted"
date: 2026-12-15
decision-makers: [maintainer, coordinator]
consulted: [ADR-0007, ADR-0010, ADR-0015, the UI lane]
informed: [contributors]
---

# The user's own picture as the cover: the system's open panel, a bounded reader, one stored copy

> **Accepted by the coordinator under the delegation of 2026-12-02
> (self-approved), on the maintainer's answers of 2026-12-15** to six
> questions put with recommendations ("권고대로"): any picture with
> something to draw is accepted; it is cropped to a square around its
> centre; a sideways JPEG is drawn sideways in 0.1.0; `rfd` and a direct
> `png` dependency; a missing copy leaves the choice and blurs the face.
> The sentences this needs in the rule files (`CLAUDE.md` invariants 1
> and 4; `privacy-invariants.md` on the 이모지 style, on `Holding` and in
> review item 2; `engineering.md`'s fuzzed parsers) were shown to the
> maintainer as sentences, present beside proposed, and approved on
> 2026-12-15 ("승인"); they are entered with this record. A picture
> under the line is not counted among the cases of a bare face sent on
> purpose, and a file on a network volume is accepted ("응 그렇게들
> 해줘", the same day, to those two recommendations).

## Context and Problem Statement

The maintainer asked for "내 그림으로 가리기": the user picks a picture
file and it covers the face where an emoji would (ADR-0015). That needs
three things Garim does not have: a way to let the user name a file, a
reader for a file Garim did not make, and a place to keep the picture
across starts when no settings key may hold a path.

## Decision Drivers

- A found face is never sent bare by this: no picture held means a blur.
- The file is untrusted input: bounded bytes, bounded dimensions, checked
  before memory is taken for pixels.
- No path, name or size of the user's file is stored or logged by Garim
  (what the system's own panel keeps is said in ADR-0010's amendment).
- No new IPC on Linux without its own amendment of ADR-0010.
- The fewest new packages.

## Considered Options

1. The system's open panel through `rfd`, on macOS and Windows.
2. A dialog drawn by Garim inside its window (`egui-file-dialog`, MIT).
3. A path typed or dropped into the window.

For the reader: (a) `zune-jpeg` and `png` called directly, each with its
own limits; (b) the `image` crate's front end.
For keeping the picture: (i) one normalised copy in the configuration
directory; (ii) the path in the settings.

## Decision Outcome

Chosen: **1, (a), (i)**.

- **The panel.** `rfd` (MIT), a dependency of `garim-app` for the macOS
  and Windows targets only, called from `garim-app`'s `platform` module
  after the window's pass, on the main thread. On macOS a file chosen in
  an open panel is granted to the app without a prompt, while a path got
  any other way prompts for the whole folder (Apple,
  `NSDownloadsFolderUsageDescription`); option 2 and 3 lose on that.
  Rerun calls the synchronous `rfd::FileDialog` behind a main-thread
  token (`re_viewer_context/src/file_dialog.rs:15-47`); egui's own
  example calls it inside the frame
  (`examples/file_dialog/src/main.rs`), which Garim does not, because
  the window would stand still while the panel is up. On Linux `rfd`
  would speak to the desktop portal's file chooser over the session
  bus, which ADR-0010 does not allow: there is no panel on Linux: the
  tile is shown only while a picture is held or the stored choice is
  the own picture (then empty, with its note), it has no control that
  adds one, and that changes only by an amendment of ADR-0010. `rfd` is 0.18 (MIT; read
  at its tag 0.18.0) with `default-features = false` (its default
  features name the desktop portal and Wayland crates, declared for
  Linux and the BSDs only; switching them off keeps a Linux build from
  ever pulling them should the target gate be loosened), in the macOS
  and Windows target tables of `garim-app` only. It pulls no async
  runtime; the pull request that adds the line lists what the lock
  gains, and the licence auditor reads it there. Garim uses the
  ASYNCHRONOUS form, `AsyncFileDialog`: on macOS creating it on the
  main thread starts a sheet on Garim's window without blocking; on
  Windows `rfd` runs the dialog on a thread of its own; the answer is
  awaited on a small thread and reaches the window as a message. The
  synchronous call is not used: a window that runs no pass ends its
  own demand for the camera (the keeper's rule), so a blocking panel
  would stop the preview's camera about a second after it opened and
  freeze the status line and the tray while it was up.
- **The reader.** At most 15 MiB + 1 byte is read; PNG or JPEG by
  signature. `png` 0.18 (already in the lock through eframe; now a
  direct dependency of `garim-app`): the header is read first and a
  side above 4096 is refused before `read_info`. `zune-jpeg` (already a
  dependency): `decode_headers`, then Garim's own check of the
  dimensions, then `decode`; the decoder's own limit answers with an
  error that cannot be told from a broken file, so it is not the gate.
  `image`'s allocation limit is "non-strict … some decoders may ignore
  it" (`image-0.25.10/src/io/limits.rs:39`), so (b) loses. Caps
  elsewhere: Zoom's backgrounds 15 MB; Signal Desktop scales to at most
  4096 a side (`scaleImageToLevel.dom.ts:25-48`). The picture is cropped
  to a square around its centre and reduced to at most 512 a side, as
  avatars are (Mastodon's `400x400#`, `account/avatar.rb:9-15`; Signal
  Desktop's `cover: true, crop: true` at 512,
  `processImageFile.dom.ts:11-17`). Refused: unreadable, too large, too
  wide, not a picture, nothing to draw. Garim never makes a pixel
  transparent that the file did not itself mark so (the maintainer,
  2026-12-15: "투명정보가 있는 이미지가 아닌 한, 투명변환은 하지 마"):
  no background colour is guessed and removed; a file with no
  transparency (every JPEG, a PNG without an alpha channel or `tRNS`)
  becomes a fully opaque picture, and only the transparency a PNG
  carries is kept. A JPEG is decoded to RGB and Garim sets every pixel
  opaque itself (the decoder's own path from CMYK to RGBA leaves alpha
  unset in the pinned version). A decoder's PANIC is a refusal too
  (`NotAPicture`): the two decoders are not Garim's, and CI's fuzz run
  of 2026-12-15 found that the pinned `zune-jpeg` 0.5.15 panics on a
  hostile JPEG (a component's stride is computed from a running
  maximum of the sampling factors; seen on x86-64 in its AVX2
  transform and on aarch64 in its scalar one). Each call into a decoder therefore
  runs inside `catch_unwind`, for a picked file and for the stored
  copy; Garim's own code after the decode stays outside, so a bug of
  Garim's is not hidden. ClamAV's Rust image code guards its decoders
  the same way ("attempt to catch panics in case the decoders
  encounter unexpected issues", `libclamav_rust/src/fuzzy_hash.rs`),
  and so does the repository for inference. What the default panic
  hook then writes to the log is a place in the decoder's source and,
  for an index panic, buffer lengths that follow from the picture's
  dimensions; never the file's path, name or byte size, and never a
  pixel. The pin stays at 0.5.15: upstream's fix (commit 81582c09 of
  2026-04-13; its issue #409 lists further panics) is only in release
  candidates of 0.5.16; the pin is looked at again when that version
  is released (then also its minimum Rust version and its CMYK path).
  The reader has a fuzz target.
- **The copy.** `own-cover.png` in the configuration directory, Garim's
  own pixels (no metadata of the original survives, as Signal Desktop
  re-encodes every attachment), written through a sibling file that is
  renamed over it. The settings file holds the name `own` and no path.
  At start the copy is accepted only as 8-bit RGBA, square, at most 512
  a side, not interlaced. OBS and Webcamoid keep the path instead; that
  would need a settings key holding a path, and the panel's grant is
  for the pick only.
- **A file on a network volume.** The panel can return one; reading it
  makes the system fetch it. Garim itself opens no connection, the read
  is the user's own act on a file they named, and the bytes go nowhere
  but into the cover, so such a file is accepted (invariant 3 is about
  Garim's own IP use).

### Consequences

- Good, because the per-frame path does not change: the picture is
  drawn where an emoji is.
- Bad, because a picture Garim did not measure can cover little; the
  status line says so while it covers (ADR-0015's amendment of this
  day).
- Bad, because Linux has no way to choose a picture yet.
- License consequence: `rfd` (MIT) joins the generated licence bundle
  when it is added; `png` (MIT OR Apache-2.0) is already in it.

### Confirmation

The tests named in the closed design (the refusals by kind, the header
checks before pixels, the endless stream, the round trip of the copy,
the blur when no picture is held, the mandatory pair), the fuzz target,
and `cargo deny check` on the change that adds `rfd`.

## More Information

Relates to ADR-0015 (the emoji's draw), ADR-0010 (local IPC), ADR-0007
(dependencies). The design and its five red-team readings are quoted in
the pull requests of the slices.
