// SPDX-License-Identifier: GPL-3.0-or-later
//! The preview hand-off: copies of the frames the output thread composed,
//! from that thread to the window.
//!
//! The window pulls: it asks [`PreviewReader::take`] for the newest picture
//! at its own repaint interval, so the loop holds no UI handle and wakes
//! nobody. LinuxBroadcast does the same (`ui/mod.rs`: the UI drains to the
//! newest frame on a 33 ms repaint timer and stops the preview while the
//! window is hidden). Buffers are recycled as OBS recycles its cached
//! frames (`libobs/obs-source.c`, `cache_video`): three pictures of the
//! loop's frame size are made at start and only move after that, so a
//! copy allocates nothing.
//!
//! Invariants:
//! - a [`PreviewImage`] holds pixels only as copied by [`PreviewTap::offer`]
//!   from an [`OutputFrame`], whose only makers apply the cover policy or
//!   fill the neutral frame: the camera picture reaches the preview only
//!   where it reaches the output (`NoPerson`, and `FaceNotFound` under
//!   "show as is");
//! - the tap never blocks and never allocates: it copies into its own
//!   buffer with no lock held, then `try_lock`s the slot and skips the frame
//!   when the reader holds it;
//! - three buffers exist for the pair's life: one with the tap, one with
//!   the reader, one in the slot (`ready` or `spare`);
//! - pictures live in memory only; `Debug` prints sizes, never pixels. The
//!   reader's own buffer, and the one in the slot, stay in memory until the
//!   reader is dropped, even after the loop ended; they are never handed out
//!   again once the tap is gone.

use std::mem;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};

use garim_core::{FrameSize, OutputFrame, PixelFormat, PolicyOutput};

/// Whether [`super::Pipeline::start`] makes a preview hand-off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preview {
    /// No preview: nothing is allocated or copied for it.
    Off,
    /// Three frame-sized pictures are allocated at start, and the reader is
    /// handed out by [`super::Pipeline::take_preview`].
    On,
}

/// What a preview picture says of the health-mask style's blur. A hint for
/// the window's note only: nothing decides what is sent from it. Read from
/// the plan, the cover's settings and the cover's own report that it drew a
/// `Mask` region as its blur, not from the pixels.
///
/// Defined here, with no import from the rest of the pipeline, because
/// `benches/preview.rs` compiles this file on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskHint {
    /// No face region was drawn as a blur under the hold, or the frame
    /// stood, fell back, or is the neutral frame.
    NoBlur,
    /// A face region was drawn as a blur under the hold: that face has no
    /// mask in this frame.
    Blurred,
    /// As `Blurred`, and the landmark stage is closed for this frame: no
    /// face can be masked until the style is switched off and on or the
    /// camera starts again (ADR-0004's amendment of 2026-12-05).
    Unavailable,
    /// The cover left a face region as the frame is, or the frame stood on
    /// a kept frame that had one (ADR-0004's amendment of 2026-12-21): a
    /// face may show without its mask. Read from the cover's report only.
    Unmasked,
}

/// A copy of one output frame: BGRA, opaque, rows without stride padding,
/// with the policy that frame was composed under.
/// Only [`PreviewTap::offer`] writes one, from an [`OutputFrame`]; there is
/// no public constructor and no mutable access to the bytes.
///
/// The policy says what the picture shows: it is copied in the same step as
/// the rows, so a picture always carries its own frame's policy. A window
/// labels a picture with it and with nothing else (not the loop's status,
/// which may already describe a later frame). `stood` and the mask hint are
/// copied in that same step, so they too belong to the picture's own frame.
pub struct PreviewImage {
    size: FrameSize,
    bytes: Vec<u8>,
    policy: PolicyOutput,
    /// The frame is a kept frame sent again at the plan's stand request
    /// (`OutputFrame::stood`).
    stood: bool,
    /// The output thread's hint about the health-mask style's blur, as
    /// [`PreviewTap::offer`] was told.
    mask_hint: MaskHint,
    /// A matte usable for the frame was offered to the compose and the
    /// frame is not neutral, as [`PreviewTap::offer`] was told.
    matte: bool,
    /// [`Shared::generation`] when the copy began.
    generation: u64,
}

impl PreviewImage {
    /// A zeroed picture of `size`, or `None` when its length overflows or
    /// the allocator refuses it.
    fn blank(size: FrameSize) -> Option<PreviewImage> {
        let len = usize::try_from(size.width())
            .ok()?
            .checked_mul(usize::try_from(size.height()).ok()?)?
            .checked_mul(4)?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len).ok()?;
        bytes.resize(len, 0);
        Some(PreviewImage {
            size,
            bytes,
            policy: PolicyOutput::Neutral,
            stood: false,
            mask_hint: MaskHint::NoBlur,
            matte: false,
            generation: 0,
        })
    }

    /// The policy of the frame this picture was copied from; `Neutral` for
    /// a frame that fell back.
    pub fn policy(&self) -> PolicyOutput {
        self.policy
    }

    /// Whether the frame this picture was copied from is a kept frame the
    /// cover sent again at the policy's stand request, not its own capture.
    /// Copied with the rows, as the policy is; false for a frame that fell
    /// back and for a blank picture.
    pub fn stood(&self) -> bool {
        self.stood
    }

    /// What the output thread said, when it offered the frame, of a face
    /// region drawn as a blur under the health-mask style, and whether the
    /// landmark stage was closed for that frame. [`MaskHint::NoBlur`] for a
    /// stood frame, a frame that fell back, and a blank picture.
    pub fn mask_hint(&self) -> MaskHint {
        self.mask_hint
    }

    /// Whether a matte usable for the frame this picture was copied from
    /// was offered to its compose and the frame is not neutral. It does not
    /// say the background was replaced (a whole-frame cover, a held or a
    /// stood frame draws no composite). False for a blank picture.
    pub fn matte(&self) -> bool {
        self.matte
    }

    /// Dimensions, the loop's frame size.
    pub fn size(&self) -> FrameSize {
        self.size
    }

    /// The rows, top first, each `4 * width` bytes of BGRA.
    pub fn rows(&self) -> impl Iterator<Item = &[u8]> {
        self.bytes.chunks_exact(self.row_len())
    }

    fn row_len(&self) -> usize {
        (self.size.width() as usize).saturating_mul(4).max(1)
    }

    /// Copies `frame`'s rows into this picture. `false`, leaving the bytes
    /// partly written, for a frame of another size or format or whose plane
    /// is shorter than its rows; such a copy is never handed over.
    fn copy_from(&mut self, frame: &OutputFrame<'_>) -> bool {
        if frame.size() != self.size || frame.format() != PixelFormat::Bgra8 {
            return false;
        }
        let (plane, stride) = frame.plane();
        let row = self.row_len();
        for (y, out) in self.bytes.chunks_exact_mut(row).enumerate() {
            let start = stride.saturating_mul(y);
            let Some(from) = plane.get(start..start.saturating_add(row)) else {
                return false;
            };
            out.copy_from_slice(from);
        }
        true
    }
}

/// Prints the size only.
impl std::fmt::Debug for PreviewImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewImage")
            .field("size", &self.size)
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

/// What the tap and the reader share.
struct Shared {
    wanted: AtomicBool,
    /// Grows by one on every `want(false)`; a picture copied under an older
    /// value is never returned, so a picture taken from before the window
    /// stopped wanting one cannot reappear.
    generation: AtomicU64,
    slot: Mutex<Slot>,
}

/// Exactly one of the two holds a picture.
struct Slot {
    ready: Option<PreviewImage>,
    spare: Option<PreviewImage>,
}

/// The loop's end, owned by the output thread.
pub(super) struct PreviewTap {
    shared: Arc<Shared>,
    own: PreviewImage,
}

/// The window's end. Dropping it stops the copies, as `want(false)` does.
pub struct PreviewReader {
    shared: Arc<Shared>,
    own: PreviewImage,
}

/// Makes the two ends for frames of `size`, with three pictures allocated
/// here. `None` when they cannot be allocated.
pub(super) fn pair(size: FrameSize) -> Option<(PreviewTap, PreviewReader)> {
    let shared = Arc::new(Shared {
        wanted: AtomicBool::new(false),
        generation: AtomicU64::new(0),
        slot: Mutex::new(Slot {
            ready: None,
            spare: Some(PreviewImage::blank(size)?),
        }),
    });
    // On Apple systems std's `Mutex` boxes its pthread primitive on first
    // use; using it once here keeps that allocation off the output thread.
    drop(lock(&shared.slot));
    let tap = PreviewTap {
        shared: Arc::clone(&shared),
        own: PreviewImage::blank(size)?,
    };
    let reader = PreviewReader {
        shared,
        own: PreviewImage::blank(size)?,
    };
    Some((tap, reader))
}

impl PreviewTap {
    /// Copies `frame` for the reader if it wants pictures; otherwise only
    /// two atomic loads. Never blocks: when the reader holds the slot, the
    /// copy is not handed over and the next frame tries again. Never
    /// allocates, never fails; a frame of another size or format than the
    /// pair's is skipped. `hint` is the caller's hint for
    /// [`PreviewImage::mask_hint`] and `matte` its fact for
    /// [`PreviewImage::matte`], each kept with this frame's copy.
    pub(super) fn offer(&mut self, frame: &OutputFrame<'_>, hint: MaskHint, matte: bool) {
        // The generation is read before `wanted`: a `want(false)` that lands
        // after this point leaves the copy with an older generation, which
        // `take` refuses.
        let generation = self.shared.generation.load(Ordering::SeqCst);
        if !self.shared.wanted.load(Ordering::SeqCst) || !self.own.copy_from(frame) {
            return;
        }
        self.own.policy = frame.policy();
        self.own.stood = frame.stood();
        self.own.mask_hint = hint;
        self.own.matte = matte;
        self.own.generation = generation;
        let mut slot = match self.shared.slot.try_lock() {
            Ok(slot) => slot,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        let slot = &mut *slot;
        if let Some(back) = slot.ready.take().or_else(|| slot.spare.take()) {
            slot.ready = Some(mem::replace(&mut self.own, back));
        }
    }
}

/// The output thread ended: a picture it left in the slot is not handed
/// over, so the window cannot show a frame of a loop that no longer runs.
impl Drop for PreviewTap {
    fn drop(&mut self) {
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
    }
}

impl PreviewReader {
    /// Whether the loop should copy frames. The window passes `true` while
    /// it is shown and the loop is live, `false` otherwise. `false` also
    /// forgets a picture not yet taken, and one being copied meanwhile.
    pub fn want(&self, wanted: bool) {
        if wanted {
            self.shared.wanted.store(true, Ordering::SeqCst);
        } else {
            stop_copies(&self.shared);
        }
    }

    /// The newest picture copied since the last call, if any. A picture is
    /// returned only while the loop's end lives and was copied in the
    /// current generation: `None` when none came, when the only one came
    /// before the last `want(false)`, or once the loop's output thread has
    /// ended. The picture taken before goes back to the loop. Blocks at most for the
    /// tap's swap of two pictures, never behind a copy.
    pub fn take(&mut self) -> Option<&PreviewImage> {
        let mut slot = lock(&self.shared.slot);
        let ready = slot.ready.take()?;
        // A picture of an older generation still becomes this end's buffer,
        // so none is ever dropped; it is only not returned.
        slot.spare = Some(mem::replace(&mut self.own, ready));
        drop(slot);
        let current = self.shared.generation.load(Ordering::SeqCst);
        (self.own.generation == current).then_some(&self.own)
    }
}

impl PreviewReader {
    /// A handle that can end the copies from another thread while this
    /// reader is held elsewhere.
    pub fn stopper(&self) -> PreviewStop {
        PreviewStop {
            shared: Arc::clone(&self.shared),
        }
    }
}

/// Ends a reader's copies without holding the reader: whoever owns the loop
/// stops the preview while the window holds the reader on another thread.
/// It cannot take a picture and cannot ask for copies again; only the
/// reader's own [`PreviewReader::want`] can.
#[derive(Clone)]
pub struct PreviewStop {
    shared: Arc<Shared>,
}

impl PreviewStop {
    /// Does what `PreviewReader::want(false)` does: no frame is copied
    /// until the reader wants pictures again, and a picture copied before
    /// (or being copied meanwhile) is never returned. Never blocks.
    pub fn stop(&self) {
        stop_copies(&self.shared);
    }
}

impl std::fmt::Debug for PreviewStop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewStop").finish_non_exhaustive()
    }
}

fn stop_copies(shared: &Shared) {
    shared.wanted.store(false, Ordering::SeqCst);
    shared.generation.fetch_add(1, Ordering::SeqCst);
}

impl Drop for PreviewReader {
    fn drop(&mut self) {
        self.want(false);
    }
}

impl std::fmt::Debug for PreviewReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewReader")
            .field("size", &self.own.size)
            .finish_non_exhaustive()
    }
}

fn lock(slot: &Mutex<Slot>) -> MutexGuard<'_, Slot> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

// An explicit path, because `benches/preview.rs` also compiles this file
// through `#[path]`, where the default would look beside the bench.
#[cfg(test)]
#[path = "preview/tests.rs"]
mod tests;
