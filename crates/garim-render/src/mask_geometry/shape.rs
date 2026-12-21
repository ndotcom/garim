// SPDX-License-Identifier: GPL-3.0-or-later
//! One mask shape (its mesh, the data it is drawn with, and its head
//! proxy) as the app sees it, and the
//! trust test on it ([`MaskShape::covers`], ADR-0025 section 4): whether the
//! mask, placed by the pose fitted to a face's landmarks, fully covers the
//! pixels of the detector's nose point and two mouth-corner points.
//!
//! Invariants: no allocation (the posed vertices live in stack arrays sized
//! by the caps below), no state across calls, nothing logged, never a panic
//! or an `Err`: every refusal is `false`. Stack: about 57 kB per call
//! (4,096 snapped vertices of 12 bytes and 8,192 facing bytes), with no
//! recursion; it fits the 2 MiB default stack of the thread it runs on.

use garim_core::{FacePose, FrameSize};

use super::{Facing, HeadProxy, PosedBuffers, Snapped, pose_mask};
use crate::mask_draw::MaskAsset;
use crate::{MaskKind, dental_mask, three_panel_mask};

/// The most vertices a shape may have: the trust test's stack buffer.
const GATE_VERTICES: usize = 4096;
/// The most triangles a shape may have: the trust test's stack buffer.
const GATE_TRIANGLES: usize = 8192;

/// One mask shape: its compiled mesh with the data the drawing shades it
/// with, and the head proxy behind it. The trust test and the drawing read
/// this one value (the test the mesh inside `draw`), so they cannot be
/// given different meshes or proxies. Made only inside this crate. Not
/// `Debug`, not `Clone`.
pub struct MaskShape {
    draw: MaskAsset<'static>,
    proxy: HeadProxy,
}

/// The three frame points the trust test checks (pixels, the landmarks'
/// convention: pixel k's centre is at k): the detector's nose point and its
/// two mouth corners. Not `Debug`.
pub struct MaskTestPoints {
    /// The detector's nose point.
    pub nose_tip: [f32; 2],
    /// The detector's right mouth corner.
    pub mouth_right: [f32; 2],
    /// The detector's left mouth corner.
    pub mouth_left: [f32; 2],
}

impl MaskShape {
    /// `None` when the mesh has more than 4,096 vertices or 8,192
    /// triangles, the trust test's stack buffers.
    pub(crate) fn new(draw: MaskAsset<'static>, proxy: HeadProxy) -> Option<MaskShape> {
        let mesh = draw.mesh();
        let fits = mesh.positions.len() <= GATE_VERTICES && mesh.triangles.len() <= GATE_TRIANGLES;
        fits.then_some(MaskShape { draw, proxy })
    }

    /// The mesh and the data the drawing shades it with.
    pub(crate) fn draw(&self) -> &MaskAsset<'static> {
        &self.draw
    }

    /// The head proxy that hides the mask's back faces.
    pub(crate) fn proxy(&self) -> &HeadProxy {
        &self.proxy
    }

    /// The dental health mask (ADR-0025, section 1), from the asset compiled
    /// into this crate: its mesh, the per-vertex data, cords and maps the
    /// drawing shades it with, and the head proxy the measurement used.
    /// No allocation and no file read.
    ///
    /// `None` only if the compiled asset fails its own checks (an index out
    /// of range, a per-vertex array of another length, a number that is not
    /// finite, an occlusion outside 0..=1, a map of another size, a head
    /// proxy that is not finite or has a radius that is not positive, a
    /// mesh above the caps), which this crate's tests exclude. A caller
    /// treats `None` as "no mask": every face is blurred.
    pub fn dental() -> Option<MaskShape> {
        let proxy = HeadProxy::new(
            dental_mask::HEAD_PROXY_CENTRE,
            dental_mask::HEAD_PROXY_RADII,
        )?;
        MaskShape::new(dental_mask::asset()?, proxy)
    }

    /// The three-panel folded mask (ADR-0025, amendment of 2026-12-13): the
    /// mesh and ear cords `tools/three_panel_maskgen.py` generates, flat maps,
    /// the canonical face's head proxy (the one [`MaskShape::dental`]
    /// uses). No allocation and no file read.
    ///
    /// `None` only if the compiled-in asset fails the checks `dental()`
    /// runs, which this crate's tests exclude. A caller treats `None` as
    /// "no mask": every face is blurred.
    pub fn three_panel() -> Option<MaskShape> {
        let proxy = HeadProxy::new(
            dental_mask::HEAD_PROXY_CENTRE,
            dental_mask::HEAD_PROXY_RADII,
        )?;
        MaskShape::new(three_panel_mask::asset()?, proxy)
    }

    /// The shape of `kind`: [`MaskShape::dental`] or
    /// [`MaskShape::three_panel`]. The one place a kind becomes a shape.
    /// `None` exactly when that constructor gives `None`.
    pub fn of(kind: MaskKind) -> Option<MaskShape> {
        match kind {
            MaskKind::Dental => MaskShape::dental(),
            MaskKind::ThreePanel => MaskShape::three_panel(),
        }
    }

    /// Whether the mask placed by `pose` in a frame of `size` draws ALL four
    /// sub-samples of each pixel that holds one of `points` (the pixel by
    /// `f32::round`, ties away from zero): the drawing's own coverage, so
    /// the test and the drawn mask cannot disagree.
    ///
    /// `false`, never a panic or an `Err`, when any point is not finite or
    /// its pixel lies outside the frame, or the mask cannot be placed
    /// (a frame side above 2^22 pixels, a posed vertex not finite or at or
    /// behind the near plane, a coordinate out of range, the placed head
    /// proxy not finite, no triangle facing either way).
    ///
    /// What it does not see (ADR-0025 section 4): the eyes are not checked;
    /// only these three points are, so nostrils, lips and chin are not; it
    /// reads the pose fitted to the landmarks, so a face on which the
    /// detector and the landmark model agree on wrong points, or a pose
    /// misread with the nose past the mask's edge, can pass. On a face
    /// turned past the gate's turn bound the detector's nose point sits on
    /// the nose bridge, where a mask short of the nose would pass; within
    /// the bound such a pass was not seen on the measured clips and is not
    /// ruled out. It does not guarantee that the face is covered.
    pub fn covers(&self, pose: &FacePose, size: FrameSize, points: &MaskTestPoints) -> bool {
        let mut vertices = [Snapped::default(); GATE_VERTICES];
        let mut facing = [Facing::default(); GATE_TRIANGLES];
        let mesh = self.draw.mesh();
        let (Some(vertices), Some(facing)) = (
            vertices.get_mut(..mesh.positions.len()),
            facing.get_mut(..mesh.triangles.len()),
        ) else {
            return false;
        };
        let buffers = PosedBuffers::new(vertices, facing);
        let Some(mask) = pose_mask(mesh, &self.proxy, pose, size, buffers) else {
            return false;
        };
        let mut opaque = [false; 3];
        mask.opaque_at(
            &[points.nose_tip, points.mouth_right, points.mouth_left],
            &mut opaque,
        );
        opaque.iter().all(|&o| o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vertices(shape: &MaskShape) -> usize {
        shape.draw().mesh().positions.len()
    }

    /// Each kind gives its own module's mesh, and the two meshes differ.
    #[test]
    fn of_returns_each_kinds_shape() {
        let dental = MaskShape::of(MaskKind::Dental).unwrap();
        let three_panel = MaskShape::of(MaskKind::ThreePanel).unwrap();
        let dental_asset = dental_mask::asset().unwrap();
        let three_panel_asset = three_panel_mask::asset().unwrap();
        assert_eq!(vertices(&dental), dental_asset.mesh().positions.len());
        assert_eq!(
            vertices(&three_panel),
            three_panel_asset.mesh().positions.len()
        );
        assert_ne!(vertices(&dental), vertices(&three_panel));
    }
}
