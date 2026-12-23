// SPDX-License-Identifier: GPL-3.0-or-later
//! The mask's draw on a synthetic mask and on the dental mask
//! (`MaskShape::dental()`), for this crate's benchmarks, allocation test
//! and golden images. Built only with the test-only `test-hooks` feature.
//!
//! The synthetic mask is no drawing of a face: a strip of 12 x 6 cm bent
//! about both axes, whose right end folds back behind itself (so back
//! faces and a self-overlap are drawn), four straight cords from its
//! corners, and maps made of integer patterns. Every position is an
//! integer over 2^16 cm, so `f32` holds it exactly and
//! `tools/mask_emulation.py` builds the same mesh bit for bit.

use garim_core::{FacePose, FrameMut, FrameSize, Matte, StageError};

use crate::composite::{GROW, TileWeights, size_index};
use crate::mask_draw::{
    CORD_POINTS, MaskAsset, MaskMaps, MaskSlot, MaskStrip, VertexData, draw_prepared, mask_colour,
    prepare_mask,
};
use crate::mask_geometry::HeadProxy;
use crate::{MASK_WHITE, MaskShape};

/// Map size of the synthetic mask, in texels.
const MAP_WIDTH: usize = 33;
const MAP_HEIGHT: usize = 17;
/// One centimetre in the synthetic mesh's integer units.
const UNIT: i64 = 1 << 16;

/// The data of a synthetic mask, owned.
pub(crate) struct Synthetic {
    pub(crate) positions: Vec<[f32; 3]>,
    pub(crate) triangles: Vec<[u16; 3]>,
    pub(crate) normals: Vec<[f32; 3]>,
    pub(crate) tangents: Vec<[f32; 3]>,
    pub(crate) map_coords: Vec<[f32; 2]>,
    pub(crate) occlusion: Vec<f32>,
    pub(crate) cords: Vec<[[f32; 3]; CORD_POINTS]>,
    pub(crate) detail: Vec<[u8; 4]>,
    pub(crate) horizon: Vec<[u8; 4]>,
    pub(crate) albedo: Vec<u8>,
}

impl Synthetic {
    /// The mask as the draw reads it; `None` only if the data were
    /// inconsistent, which `synthetic` does not make.
    pub(crate) fn asset(&self) -> Option<MaskAsset<'_>> {
        self.asset_with_cords(&self.cords)
    }

    /// The mask with `cords` in place of its own (none, for tests that
    /// look at the mask alone).
    pub(crate) fn asset_with_cords<'a>(
        &'a self,
        cords: &'a [[[f32; 3]; CORD_POINTS]],
    ) -> Option<MaskAsset<'a>> {
        let maps = MaskMaps::new(
            (MAP_WIDTH, MAP_HEIGHT),
            &self.detail,
            &self.horizon,
            &self.albedo,
            [0.8, 1.4],
        )?;
        let vertices = VertexData {
            normals: &self.normals,
            tangents: &self.tangents,
            map_coords: &self.map_coords,
            occlusion: &self.occlusion,
        };
        MaskAsset::new(&self.positions, &self.triangles, vertices, cords, maps)
    }

    /// The mask as a shape with [`synthetic_proxy`], with its cords or
    /// without. The data are leaked, as a shape holds `'static` slices like
    /// the compiled asset's: call it once per test or benchmark.
    pub(crate) fn shape(self, cords: bool) -> Option<MaskShape> {
        let data: &'static Synthetic = Box::leak(Box::new(self));
        let asset = if cords {
            data.asset()
        } else {
            data.asset_with_cords(&[])
        };
        MaskShape::new(asset?, synthetic_proxy()?)
    }
}

/// The synthetic head proxy: an ellipsoid behind the strip.
pub(crate) fn synthetic_proxy() -> Option<HeadProxy> {
    HeadProxy::new([0.0, 0.0, -4.0], [5.0, 4.0, 3.5])
}

/// Grid point (`i`, `j`) of the strip subdivided `detail` times (1, 2, 3
/// or 4), in units of 2^-16 cm: columns 0..=12 detail run from x = -6 to
/// 3 cm on z = -x^2/16 - y^2/32, the rest fold back to x = 1 cm and 3 cm
/// further back; rows run from y = -3 to 3 cm.
fn grid_point(i: i64, j: i64, detail: i64) -> [i64; 3] {
    let y = -3 * UNIT + j * (3 * UNIT / 4) / detail;
    let front = |x: i64| -(x / 1024) * (x / 1024) - (y / 1024) * (y / 1024) / 2;
    if i <= 12 * detail {
        let x = -6 * UNIT + i * (3 * UNIT / 4) / detail;
        [x, y, front(x)]
    } else {
        let k = i - 12 * detail;
        [
            3 * UNIT - k * (UNIT / 2) / detail,
            y,
            front(3 * UNIT) - k * (3 * UNIT / 4) / detail,
        ]
    }
}

fn cm(v: [i64; 3]) -> [f32; 3] {
    v.map(|c| c as f32 / UNIT as f32)
}

fn difference(a: [i64; 3], b: [i64; 3]) -> [i64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// The synthetic mask subdivided `detail` times: 256 triangles at 1,
/// 4096 at 4 (the real mask has about 4,600).
pub(crate) fn synthetic(detail: u16) -> Synthetic {
    let d = i64::from(detail.clamp(1, 4));
    let (columns, rows) = (16 * d, 8 * d);
    let mut s = Synthetic {
        positions: Vec::new(),
        triangles: Vec::new(),
        normals: Vec::new(),
        tangents: Vec::new(),
        map_coords: Vec::new(),
        occlusion: Vec::new(),
        cords: Vec::new(),
        detail: Vec::new(),
        horizon: Vec::new(),
        albedo: Vec::new(),
    };
    for j in 0..=rows {
        for i in 0..=columns {
            let p = |i: i64, j: i64| grid_point(i.clamp(0, columns), j.clamp(0, rows), d);
            let du = difference(p(i + 1, j), p(i - 1, j));
            let dv = difference(p(i, j + 1), p(i, j - 1));
            let normal = [
                du[1] * dv[2] - du[2] * dv[1],
                du[2] * dv[0] - du[0] * dv[2],
                du[0] * dv[1] - du[1] * dv[0],
            ];
            s.positions.push(cm(p(i, j)));
            // Scaled by 2^-30 (exact): the asset accepts components up to
            // 1e6, and the shading normalises.
            s.normals
                .push(normal.map(|c| c as f32 / (1u64 << 30) as f32));
            s.tangents.push(du.map(|c| c as f32));
            s.map_coords.push([
                (2 * i) as f32 / d as f32,
                (2 * (rows - j)) as f32 / d as f32,
            ]);
            s.occlusion.push(1.0 - (i % 3) as f32 / 8.0);
        }
    }
    let per = columns + 1;
    for j in 0..rows {
        for i in 0..columns {
            let a = j * per + i;
            let corner = [a, a + 1, a + per + 1, a + per].map(|v| v as u16);
            s.triangles.push([corner[0], corner[1], corner[2]]);
            s.triangles.push([corner[0], corner[2], corner[3]]);
        }
    }
    for (i, j, side, up) in [(0, 6, -1, 1), (0, 2, -1, -1), (12, 6, 1, 1), (12, 2, 1, -1)] {
        let start = grid_point(i, j, 1);
        s.cords.push(std::array::from_fn(|n| {
            let n = n as i64;
            cm([
                start[0] + side * n * 2048,
                start[1] + up * n * 1024,
                start[2] - n * 4096 - n * (47 - n) * 64,
            ])
        }));
    }
    for ty in 0..MAP_HEIGHT as i64 {
        for tx in 0..MAP_WIDTH as i64 {
            s.detail.push([
                (98 + (tx * 7 + ty * 3) % 61) as u8,
                (102 + (tx * 5 + ty * 11) % 53) as u8,
                (255 - 40 * ((tx / 4 + ty / 3) % 3)) as u8,
                0,
            ]);
            s.horizon.push([
                ((tx * 9 + ty * 5) % 120) as u8,
                ((tx * 3 + ty * 13) % 110) as u8,
                ((tx * 11 + ty * 7) % 100) as u8,
                ((tx * 13 + ty * 2) % 90) as u8,
            ]);
            s.albedo.push((80 + (tx * 17 + ty * 23) % 97) as u8);
        }
    }
    s
}

/// A flat shape of front-facing `triangles` over `positions` (normals +z,
/// tangents +x, occlusion 1, the synthetic strip's maps) with `cords` and
/// [`synthetic_proxy`].
fn flat_shape(
    positions: Vec<[f32; 3]>,
    triangles: Vec<[u16; 3]>,
    cords: Vec<[[f32; 3]; CORD_POINTS]>,
) -> Option<MaskShape> {
    let n = positions.len();
    Synthetic {
        normals: vec![[0.0, 0.0, 1.0]; n],
        tangents: vec![[1.0, 0.0, 0.0]; n],
        map_coords: vec![[16.0, 8.0]; n],
        occlusion: vec![1.0; n],
        positions,
        triangles,
        cords,
        ..synthetic(1)
    }
    .shape(true)
}

/// The quad from (x0, y0) to (x1, y1) at canonical depth `z` (cm),
/// counter-clockwise from the front.
fn flat_quad((x0, y0): (f32, f32), (x1, y1): (f32, f32), z: f32) -> [[f32; 3]; 4] {
    [[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]]
}

/// For the cover's tests of a mask that draws no fully covered pixel: a
/// quad 0.01 cm wide and 2 cm tall about the canonical origin, with one
/// straight cord from (0.2, 0.5, 0) to (3, 0.5, 0) cm. At scale 1 and
/// 20 cm it is about 0.04 pixels wide in a frame 90 pixels high, so no
/// pixel holds all four sub-samples while edge pixels and the cord are
/// drawn; at scale 400 it is about 15 pixels wide (and its cord, wider
/// than the draw's bound, is not drawn).
pub fn sliver_shape() -> Option<MaskShape> {
    let positions = flat_quad((-0.005, -1.0), (0.005, 1.0), 0.0).to_vec();
    let cord = std::array::from_fn(|n| {
        let t = n as f32 / (CORD_POINTS - 1) as f32;
        [0.2 + 2.8 * t, 0.5, 0.0]
    });
    flat_shape(positions, vec![[0, 1, 2], [0, 2, 3]], vec![cord])
}

/// For the cover's test of the work cap: six squares of 80 cm a side
/// stacked 1 mm apart, no cords. At 20 cm each triangle's box is the whole
/// of a 160x90 frame, twelve frames in all, past the cap of eight.
pub fn too_much_work_shape() -> Option<MaskShape> {
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    for k in 0..6_u16 {
        positions.extend(flat_quad((-40.0, -40.0), (40.0, 40.0), -0.1 * f32::from(k)));
        triangles.extend([[0, 1, 2], [0, 2, 3]].map(|t| t.map(|i: u16| i + 4 * k)));
    }
    flat_shape(positions, triangles, Vec::new())
}

/// The mask's draw with its buffers, on the synthetic mask (4,096
/// triangles) or the dental mask, for benchmarks and tests outside the
/// crate.
pub struct MaskBench {
    shape: MaskShape,
    slots: [MaskSlot; 2],
    strip: MaskStrip,
}

impl MaskBench {
    /// Every buffer for frames of `frame`, on the synthetic mask; `None`
    /// when a buffer's size overflows.
    pub fn new(frame: FrameSize) -> Option<MaskBench> {
        MaskBench::with_shape(synthetic(4).shape(true)?, frame)
    }

    /// The same without the ear cords, to measure their share.
    pub fn without_cords(frame: FrameSize) -> Option<MaskBench> {
        MaskBench::with_shape(synthetic(4).shape(false)?, frame)
    }

    /// The same on the dental mask (`MaskShape::dental()`), cords
    /// included.
    pub fn dental(frame: FrameSize) -> Option<MaskBench> {
        MaskBench::with_shape(MaskShape::dental()?, frame)
    }

    /// The same on the three-panel mask (`MaskShape::three_panel()`),
    /// cords included. `None` when `MaskShape::three_panel()` is `None`
    /// (its compiled asset fails its checks, which the crate's tests
    /// exclude) or a buffer's size overflows.
    pub fn three_panel(frame: FrameSize) -> Option<MaskBench> {
        MaskBench::with_shape(MaskShape::three_panel()?, frame)
    }

    fn with_shape(shape: MaskShape, frame: FrameSize) -> Option<MaskBench> {
        let slots = [MaskSlot::new(shape.draw()), MaskSlot::new(shape.draw())];
        Some(MaskBench {
            strip: MaskStrip::new(frame)?,
            slots,
            shape,
        })
    }

    /// A bench helper, not the product's loop: prepares the masks of the
    /// first two of `poses`, then draws those accepted in the order given
    /// (a caller lists them far to near; the product orders them from its
    /// plan, never from the pose) into `out`, which holds the picture they
    /// are drawn over. Returns the pixels drawn fully covered. A refused
    /// mask is skipped, without the region's blur the product draws in its
    /// place. The masks are lit with the scene light's value 0, the
    /// product's before any contribution. `Err` as the draw returns it: a
    /// frame of another size or format than `new`'s.
    pub fn draw(&mut self, poses: &[FacePose], out: &mut FrameMut<'_>) -> Result<u32, StageError> {
        let size = out.size();
        let [first, second] = &mut self.slots;
        let mut prepared = [first, second]
            .into_iter()
            .zip(poses)
            .map(|(slot, pose)| prepare_mask(&self.shape, pose, size, 0.0, slot).ok());
        let masks = [prepared.next().flatten(), prepared.next().flatten()];
        let mut opaque = 0;
        let colour = mask_colour(MASK_WHITE);
        for mask in masks.iter().flatten() {
            opaque += draw_prepared(mask, colour, &mut self.strip, out)?;
        }
        Ok(opaque)
    }
}

/// The blur backdrop's tile weights for one frame size, for the benchmark
/// of their fill alone (`composite/720p_tile_weights*`).
pub struct TileWeightsBench(TileWeights);

impl TileWeightsBench {
    /// The weights for frames of `size`; `None` when a size overflows.
    pub fn new(size: FrameSize) -> Option<TileWeightsBench> {
        let width = usize::try_from(size.width()).ok()?;
        let height = usize::try_from(size.height()).ok()?;
        TileWeights::new(width, height).map(TileWeightsBench)
    }

    /// Fills the weights from `matte` as a draw does, grown by the
    /// product's `GROW`; `None` when `matte` is not of `MATTE_SIZES`.
    pub fn fill(&mut self, matte: &Matte) -> Option<()> {
        self.0.fill(matte, size_index(matte)?, GROW);
        Some(())
    }
}

/// A synthetic person matte of the model's size (256 x 144), unstamped:
/// an ellipse about (128, 84) with radii 56 and 72 (it runs off the
/// bottom), 255 inside, 0 outside, ramped over about a seventh of its
/// radius. No outline of a person.
pub fn soft_edge_matte() -> Matte {
    soft_edge(flat_matte(0))
}

/// [`soft_edge_matte`] at the multiclass model's size (256 x 256): the
/// same ellipse, its centre and vertical radius scaled by 256 / 144, so it
/// covers the same part of a frame. Unstamped.
pub fn soft_edge_matte_square() -> Matte {
    let Some(matte) = Matte::new(256, 256) else {
        unreachable!("a fixed nonzero size");
    };
    soft_edge(matte)
}

/// The ellipse of [`soft_edge_matte`] drawn into `matte`, 256 wide, its
/// vertical measures scaled by the matte's height over 144 (exactly 1 for
/// the landscape size, so that matte is unchanged).
fn soft_edge(mut matte: Matte) -> Matte {
    let scale = matte.height() as f64 / 144.0;
    let rows = matte
        .alpha_mut()
        .as_chunks_mut::<256>()
        .0
        .iter_mut()
        .enumerate();
    for (y, row) in rows {
        for (x, weight) in row.iter_mut().enumerate() {
            let dx = (x as f64 - 128.0) / 56.0;
            let dy = (y as f64 - 84.0 * scale) / (72.0 * scale);
            let inside = (1.0 - (dx * dx + dy * dy).sqrt()) * 7.0;
            *weight = (inside.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    matte
}

/// A matte of the model's size with every weight `value`, unstamped.
pub fn flat_matte(value: u8) -> Matte {
    let Some(mut matte) = Matte::new(256, 144) else {
        unreachable!("a fixed nonzero size");
    };
    matte.alpha_mut().fill(value);
    matte
}
