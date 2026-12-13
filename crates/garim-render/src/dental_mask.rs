// SPDX-License-Identifier: GPL-3.0-or-later
//! The dental health mask's asset (ADR-0025, section 1): a rigid mesh in the
//! canonical face's frame and three maps of 512 x 388 texels, all generated
//! by `tools/maskgen.py` from MediaPipe's canonical face and compiled in.
//! Nothing here is read at run time and nothing allocates.
//!
//! Invariant: the generated files are never edited by hand; the tests pin
//! their SHA-256 together with the generator's, so an edit to either side
//! alone fails.

#[rustfmt::skip]
mod mesh;

use crate::mask_draw::{CORD_POINTS, MaskAsset, MaskMaps, VertexData};

// The ear cords, for the tests that draw them one at a time.
#[cfg(test)]
pub(crate) use mesh::CORDS;
// The mask's shape for the trust test and the drawing (`MaskShape::dental()`).
pub(crate) use mesh::{HEAD_PROXY_CENTRE, HEAD_PROXY_RADII, POSITIONS, TRIANGLES};

/// The mesh with the data the drawing shades it with, all compiled in.
/// `None` only if the asset fails `MaskMaps::new`'s or `MaskAsset::new`'s
/// checks, which this module's tests exclude.
pub(crate) fn asset() -> Option<MaskAsset<'static>> {
    asset_with_cords(&mesh::CORDS)
}

/// [`asset`] with `cords` in place of its own: an empty table gives the
/// same mesh with nothing of the cords, for tests that compare the two.
/// `None` as for [`asset`].
pub(crate) fn asset_with_cords(
    cords: &'static [[[f32; 3]; CORD_POINTS]],
) -> Option<MaskAsset<'static>> {
    let maps = MaskMaps::new(
        (mesh::MAP_SIZE[0], mesh::MAP_SIZE[1]),
        maps::DETAIL,
        maps::HORIZON,
        maps::ALBEDO,
        mesh::ALBEDO_RANGE,
    )?;
    let vertices = VertexData {
        normals: &mesh::NORMALS,
        tangents: &mesh::TANGENTS,
        map_coords: &maps::MAP_COORDS,
        occlusion: &mesh::OCCLUSION,
    };
    MaskAsset::new(&POSITIONS, &TRIANGLES, vertices, cords, maps)
}

/// The three maps, row-major, row 0 the sheet's TOP (the largest v of the
/// flat sheet; the generator writes uv.y = (V0 - v) / texel / height).
pub(crate) mod maps {
    use super::mesh::{MAP_SIZE, UVS, VERTEX_COUNT};

    /// The detail map's bytes, 4 per texel.
    pub(crate) const DETAIL_BYTES: &[u8] =
        include_bytes!("../../../assets/covers/health-mask/dental_detail.rgba");
    /// The horizon map's bytes, 4 per texel.
    pub(crate) const HORIZON_BYTES: &[u8] =
        include_bytes!("../../../assets/covers/health-mask/dental_horizon.rgba");
    // A file of the wrong length does not build (`as_chunks` would drop a
    // remainder without a sign).
    const _: () = assert!(DETAIL_BYTES.len() == MAP_SIZE[0] * MAP_SIZE[1] * 4);
    const _: () = assert!(HORIZON_BYTES.len() == MAP_SIZE[0] * MAP_SIZE[1] * 4);
    const _: () = assert!(ALBEDO.len() == MAP_SIZE[0] * MAP_SIZE[1]);

    /// Detail: R, G = the normal map's x (along the fabric row) and y (up
    /// the column), written round((n + 1) / 2 * 255): n = 0 is written 128
    /// (numpy rounds 127.5 to even), n = -1 is 0, +1 is 255; B = fold
    /// occlusion v/255; A = the binding flag (255 in the sewn bands: top
    /// band, side seams, hem), read by neither renderer.
    pub(crate) static DETAIL: &[[u8; 4]] = DETAIL_BYTES.as_chunks::<4>().0;
    /// Horizon: the sine of the fabric's horizon toward +row, -row, up,
    /// down; v/255.
    pub(crate) static HORIZON: &[[u8; 4]] = HORIZON_BYTES.as_chunks::<4>().0;
    /// Albedo: one byte per texel, v/255 mapped linearly onto
    /// `ALBEDO_RANGE` (0.8..1.4).
    pub(crate) static ALBEDO: &[u8] =
        include_bytes!("../../../assets/covers/health-mask/dental_albedo.gray");
    /// Texel coordinates per vertex (texel k's centre at k), as the draw
    /// takes them: u * 512 - 0.5, v * 388 - 0.5, computed at compile time.
    pub(crate) static MAP_COORDS: [[f32; 2]; VERTEX_COUNT] = texels(&UVS);

    // 512 and 388 are exact in f32.
    const fn texels(uvs: &[[f32; 2]; VERTEX_COUNT]) -> [[f32; 2]; VERTEX_COUNT] {
        let size = [MAP_SIZE[0] as f32, MAP_SIZE[1] as f32];
        let mut out = [[0.0; 2]; VERTEX_COUNT];
        let mut i = 0;
        while i < VERTEX_COUNT {
            out[i] = [uvs[i][0] * size[0] - 0.5, uvs[i][1] * size[1] - 0.5];
            i += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests;
