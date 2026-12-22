// SPDX-License-Identifier: GPL-3.0-or-later
//! MEASUREMENT ONLY (a measuring branch, never merged): the
//! matte edge's step 0, seven stills of one step of one model
//! (`matte-edge-measurement-plan.md`, drafts 2 to 5).
//!
//! With `GARIM_MEASURE_EDGE_AT_MS`, `GARIM_MEASURE_EDGE_DIR` and
//! `GARIM_MEASURE_EDGE_BACKGROUND` set, the measuring thread keeps every
//! step of the kind `GARIM_MEASURE_EDGE_KIND` names (`landscape` when unset,
//! or `multiclass`), its raw probabilities and matte; after the run the sent
//! frame the reader saw last at or before that many milliseconds is found
//! in the report's rows (the harness's join of a send to the frame its plan
//! was for), the matte that drew that frame through the composed frames'
//! record, and that matte's step. Seven alpha planes are made from it and
//! each composited over the background with the product's own scale and
//! blend (`garim_render::scale_matte_to_plane`, `blend_by_alpha`); they are
//! written only by the guarded export writer into a new empty directory.
//! Nothing else is written; numbers and fixed words only are printed.

use garim_vision::SegmenterKind;

use crate::export;

/// The frame size the stills are made at.
const WIDTH: usize = 1280;
const HEIGHT: usize = 720;
/// Today's smoothstep bounds (ADR-0028, item 7).
const BOUNDS: (f32, f32) = (0.10, 0.50);
/// Jitsi's blur reach in camera pixels (`TARGET_BLUR_CAMERA_PX_TFLITE`,
/// `BackgroundFrameProcessor.ts:55`), turned into whole matte texels per
/// axis (l.253 rounds it for the width): 6 across both kinds; down, 6 for
/// the landscape matte and 11 for the square one, so the reach stays 32
/// camera pixels on each axis.
const JITSI_CAMERA_PX: usize = 32;

/// The seven stills, in order: file number, name and what it is.
pub(crate) const STILLS: [(&str, &str); 7] = [
    (
        "main",
        "Step.alpha, main's matte: the 3x3 binomial blur of p, then smoothstep(0.10, 0.50)",
    ),
    (
        "A",
        "smoothstep of raw p at matte size, scaled (#824's chain)",
    ),
    ("P", "round(p * 255), scaled: a probe, not a candidate"),
    (
        "D",
        "P's plane through a 256-entry smoothstep table per frame pixel",
    ),
    ("C", "3x3 binomial on p at matte size, smoothstep, scaled"),
    ("F4", "A's plane, Gaussian sigma 4 frame pixels"),
    (
        "J",
        "p in 8 bits, Jitsi's 3x3 kernel taps 32 camera px apart in whole texels, scaled, table",
    ),
];

/// The step the stills are made of.
pub(crate) struct Kept<'a> {
    pub(crate) probabilities: &'a [f32],
    /// The product's matte of that step (main's chain: the blur, then the
    /// smoothstep).
    pub(crate) alpha: &'a [u8],
}

/// The settings read from the environment, `None` when the edge stills are
/// not asked.
pub(crate) struct Asked {
    pub(crate) at_ms: f64,
    pub(crate) dir: String,
    pub(crate) background: String,
    /// The model whose steps are kept and drawn.
    pub(crate) kind: SegmenterKind,
}

pub(crate) fn asked() -> Option<Asked> {
    let read = |name| std::env::var(name).ok();
    let kind = match read("GARIM_MEASURE_EDGE_KIND").as_deref() {
        None | Some("landscape") => SegmenterKind::Landscape,
        Some("multiclass") => SegmenterKind::Multiclass,
        Some(_) => return None,
    };
    Some(Asked {
        at_ms: read("GARIM_MEASURE_EDGE_AT_MS")?.parse().ok()?,
        dir: read("GARIM_MEASURE_EDGE_DIR")?,
        background: read("GARIM_MEASURE_EDGE_BACKGROUND")?,
        kind,
    })
}

/// Jitsi's tap spacing in whole matte texels for a matte `width` by
/// `height` on the 1280x720 frame: [`JITSI_CAMERA_PX`] on each axis,
/// rounded.
pub(crate) fn jitsi_steps((width, height): (usize, usize)) -> (usize, usize) {
    let texels = |matte: usize, frame: usize| (JITSI_CAMERA_PX * matte + frame / 2) / frame;
    (texels(width, WIDTH), texels(height, HEIGHT))
}

/// The clip frame whose plan drew the send the reader saw last at or
/// before `at_ms`: a report row is `send`, `seen_ms`, ..., with the planned
/// clip frame in the eighth column (`rows.rs`, the columns line).
pub(crate) fn planned_frame_at(report: &str, at_ms: f64) -> Option<(f64, u32)> {
    report
        .lines()
        .filter(|line| {
            line.split('\t')
                .next()
                .is_some_and(|f| f.parse::<u64>().is_ok())
        })
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            let seen: f64 = fields.get(1)?.parse().ok()?;
            let planned: u32 = fields.get(7)?.parse().ok()?;
            (seen <= at_ms).then_some((seen, planned))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
}

/// The product's smoothstep at matte size, as `temporal::smoothstep_u8`.
fn smoothstep(values: &[f32], out: &mut [u8]) {
    crate::temporal::smoothstep_u8(values, out, BOUNDS);
}

/// The smoothstep of v / 255 for every 8-bit v.
pub(crate) fn table() -> [u8; 256] {
    let values: Vec<f32> = (0..=255u16).map(|v| f32::from(v) / 255.0).collect();
    let mut out = [0u8; 256];
    smoothstep(&values, &mut out);
    out
}

pub(crate) fn to_u8(p: f32) -> u8 {
    (p * 255.0).round().clamp(0.0, 255.0) as u8
}

/// A 3x3 kernel 1/16, 2/16, 4/16 over a `width` by `height` field, its taps
/// `step_x` texels apart across and `step_y` down, clamped at the border.
pub(crate) fn binomial(
    field: &[f32],
    (width, height): (usize, usize),
    (step_x, step_y): (usize, usize),
) -> Vec<f32> {
    let at = |x: isize, y: isize| {
        let x = x.clamp(0, width as isize - 1) as usize;
        let y = y.clamp(0, height as isize - 1) as usize;
        field[y * width + x]
    };
    let (sx, sy) = (step_x as isize, step_y as isize);
    let mut out = vec![0.0; field.len()];
    for y in 0..height as isize {
        for x in 0..width as isize {
            let mut sum = 0.0;
            for (dy, wy) in [(-sy, 1.0), (0, 2.0), (sy, 1.0)] {
                for (dx, wx) in [(-sx, 1.0), (0, 2.0), (sx, 1.0)] {
                    sum += wy * wx * at(x + dx, y + dy);
                }
            }
            out[y as usize * width + x as usize] = sum / 16.0;
        }
    }
    out
}

/// A separable Gaussian of `sigma` pixels over a frame-size plane, clamped
/// at the border, rounded back to 8 bits.
fn gaussian(plane: &[u8], (width, height): (usize, usize), sigma: f32) -> Vec<u8> {
    let radius = (3.0 * sigma).ceil() as isize;
    let weights: Vec<f32> = (-radius..=radius)
        .map(|d| (-(d * d) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let total: f32 = weights.iter().sum();
    let pass = |from: &[f32], horizontal: bool| -> Vec<f32> {
        let mut to = vec![0.0; from.len()];
        for y in 0..height as isize {
            for x in 0..width as isize {
                let mut sum = 0.0;
                for (k, w) in weights.iter().enumerate() {
                    let d = k as isize - radius;
                    let (sx, sy) = if horizontal { (x + d, y) } else { (x, y + d) };
                    let sx = sx.clamp(0, width as isize - 1) as usize;
                    let sy = sy.clamp(0, height as isize - 1) as usize;
                    sum += w * from[sy * width + sx];
                }
                to[y as usize * width + x as usize] = sum / total;
            }
        }
        to
    };
    let field: Vec<f32> = plane.iter().map(|&v| f32::from(v)).collect();
    let blurred = pass(&pass(&field, true), false);
    blurred
        .iter()
        .map(|&v| v.round().clamp(0.0, 255.0) as u8)
        .collect()
}

/// A matte `width` by `height` scaled to a frame-size plane.
pub(crate) fn scaled(matte: &[u8], (width, height): (usize, usize)) -> Option<Vec<u8>> {
    let mut plane = vec![0; WIDTH * HEIGHT];
    garim_render::scale_matte_to_plane((matte, width, height), (WIDTH, HEIGHT), &mut plane)?;
    Some(plane)
}

/// The seven frame-size alpha planes of `kept`, a step of `kind`, in
/// [`STILLS`]' order, and the share of matte pixels with A's alpha strictly
/// between 0 and 255.
pub(crate) fn planes(kept: &Kept<'_>, kind: SegmenterKind) -> Option<([Vec<u8>; 7], f64)> {
    let size = (kind.width(), kind.height());
    let scaled = |matte: &[u8]| scaled(matte, size);
    let n = size.0 * size.1;
    let p = kept.probabilities.get(..n)?;
    let mut a = vec![0; n];
    smoothstep(p, &mut a);
    let share = a.iter().filter(|&&v| v > 0 && v < 255).count() as f64 / n as f64;
    let table = table();
    let p8: Vec<u8> = p.iter().map(|&v| to_u8(v)).collect();
    let plane_p = scaled(&p8)?;
    let plane_d: Vec<u8> = plane_p.iter().map(|&v| table[usize::from(v)]).collect();
    let mut c = vec![0; n];
    smoothstep(&binomial(p, size, (1, 1)), &mut c);
    let plane_a = scaled(&a)?;
    let plane_f4 = gaussian(&plane_a, (WIDTH, HEIGHT), 4.0);
    let p8_field: Vec<f32> = p8.iter().map(|&v| f32::from(v)).collect();
    let j8: Vec<u8> = binomial(&p8_field, size, jitsi_steps(size))
        .iter()
        .map(|&v| v.round().clamp(0.0, 255.0) as u8)
        .collect();
    let plane_j: Vec<u8> = scaled(&j8)?
        .iter()
        .map(|&v| table[usize::from(v)])
        .collect();
    let planes = [
        scaled(kept.alpha.get(..n)?)?,
        plane_a,
        plane_p,
        plane_d,
        scaled(&c)?,
        plane_f4,
        plane_j,
    ];
    Some((planes, share))
}

/// The background picture: a PNG of 1280x720, as BGRA with alpha 0xFF.
pub(crate) fn background(path: &str) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("background: {}", e.kind()))?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|_| "background: not a PNG".to_owned())?;
    let mut buffer = vec![0; reader.output_buffer_size().ok_or("background: too large")?];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|_| "background: does not decode".to_owned())?;
    if (info.width as usize, info.height as usize) != (WIDTH, HEIGHT) {
        return Err(format!(
            "background: {}x{}, not 1280x720",
            info.width, info.height
        ));
    }
    let channels = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        other => return Err(format!("background: colour type {other:?}")),
    };
    let rows = buffer.chunks_exact(info.line_size).take(HEIGHT);
    let mut bgra = Vec::with_capacity(WIDTH * HEIGHT * 4);
    for row in rows {
        for px in row.chunks_exact(channels).take(WIDTH) {
            bgra.extend_from_slice(&[px[2], px[1], px[0], 0xFF]);
        }
    }
    Ok(bgra)
}

/// The capture frame of clip frame `index`: its raw BGRA file.
pub(crate) fn capture_frame(path: &str) -> Result<Vec<u8>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("frame: {}", e.kind()))?;
    if bytes.len() != WIDTH * HEIGHT * 4 {
        return Err("frame: not 1280x720 BGRA".to_owned());
    }
    Ok(bytes)
}

/// Composites `frame` over `background` by each plane and writes the
/// results, numbered 0 to 6 in [`STILLS`]' order, through the guarded
/// export writer into `dir` (which must be new and empty). Returns how many
/// were written.
pub(crate) fn write_stills(
    dir: &str,
    frame: &[u8],
    background: &[u8],
    planes: &[Vec<u8>; 7],
) -> Result<u64, String> {
    let git_dir_set = std::env::var_os("GIT_DIR").is_some();
    let git_work_tree_set = std::env::var_os("GIT_WORK_TREE").is_some();
    let dir = export::checked_dir(dir, git_dir_set, git_work_tree_set)
        .map_err(|refusal| format!("edge dir: {}", refusal.words()))?;
    let (exporter, writer) = export::start(dir, STILLS.len() as u64)
        .map_err(|e| format!("edge writer: {}", e.kind()))?;
    for (n, plane) in (0u64..).zip(planes) {
        let mut out = vec![0; WIDTH * HEIGHT * 4];
        garim_render::blend_by_alpha(frame, background, plane, &mut out)
            .ok_or("edge: lengths do not fit")?;
        // The writer's queue holds six: a full queue is offered again, at
        // most for about two seconds.
        let mut tries = 0;
        loop {
            match exporter.offer(n, out.clone()) {
                export::Offered::Queued => break,
                export::Offered::Full if tries < 2000 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                other => return Err(format!("edge: still {n} not queued ({other:?})")),
            }
        }
    }
    drop(exporter);
    Ok(writer.finish().written)
}
