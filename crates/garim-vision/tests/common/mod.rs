// SPDX-License-Identifier: GPL-3.0-or-later
//! Synthetic test pictures: faces drawn in code (a flat cartoon and a shaded
//! 3D head), plain and textured backgrounds, and the detector built from the
//! bundled model and the library CI fetches. No photograph; nothing is
//! written to disk. The same pictures were measured against YuNet when the
//! detector was designed; the tests' margins come from those scores.

use std::path::{Path, PathBuf};
use std::time::Duration;

use garim_core::test_support::fixed_generation;
use garim_core::{CaptureTime, Frame, FrameBuffer, FrameSize, PixelFormat};
use garim_vision::runtime::onnx_runtime;
use garim_vision::{DetectionRule, YunetDetector};

/// The absolute path of the ONNX Runtime library, from
/// `GARIM_ONNXRUNTIME_TEST_LIBRARY`. Panics when it is unset, so a test that
/// needs the model never passes on nothing.
pub fn library_path() -> PathBuf {
    match std::env::var_os("GARIM_ONNXRUNTIME_TEST_LIBRARY") {
        Some(path) => PathBuf::from(path),
        None => panic!(
            "GARIM_ONNXRUNTIME_TEST_LIBRARY is not set: run `python3 scripts/fetch_onnxruntime.py` \
             and set the variable to the absolute library path it prints"
        ),
    }
}

/// The bundled YuNet model's bytes.
pub fn model_bytes() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../models/yunet/face_detection_yunet_2023mar.onnx");
    std::fs::read(path).unwrap()
}

/// A detector over the bundled model with `rule`.
pub fn detector_with(rule: DetectionRule) -> YunetDetector {
    let runtime = onnx_runtime(&library_path()).unwrap();
    YunetDetector::new(runtime, &model_bytes(), rule).unwrap()
}

/// A view of `buffer` at capture time `millis`.
pub fn frame_at(buffer: &FrameBuffer, millis: u64) -> Frame<'_> {
    let time = CaptureTime::from_duration(Duration::from_millis(millis));
    buffer.frame(fixed_generation(1), millis, time)
}

/// How a face is drawn.
#[derive(Clone, Copy, Debug)]
pub enum Style {
    /// Flat ellipses: skin, eyes, brows, nose, mouth.
    Cartoon,
    /// A lit height field with nose, brows, sockets, cheekbones and lips.
    Head3d,
}

/// What lies behind the face.
#[derive(Clone, Copy, Debug)]
pub enum Background {
    /// Uniform grey 128.
    Plain,
    /// Waves, stripes and per-pixel noise.
    Textured,
}

/// Where a drawn face is: its box (x, y, width, height) from hairline to
/// chin and cheek to cheek, and its five landmarks in the subject's order
/// (right eye first, which appears on the image's left).
#[derive(Clone, Copy, Debug)]
pub struct Truth {
    /// Box as (x, y, width, height) in frame pixels.
    pub bx: [f32; 4],
    /// Right eye, left eye, nose tip, right and left mouth corners.
    pub landmarks: [[f32; 2]; 5],
}

/// An RGB picture in 0..255 floats, converted to BGRA at the end.
struct Picture {
    width: usize,
    height: usize,
    pixels: Vec<[f32; 3]>,
}

impl Picture {
    fn new(width: usize, height: usize, colour: [f32; 3]) -> Picture {
        Picture {
            width,
            height,
            pixels: vec![colour; width * height],
        }
    }

    fn set(&mut self, x: i64, y: i64, colour: [f32; 3]) {
        if x >= 0 && y >= 0 && (x as usize) < self.width && (y as usize) < self.height {
            self.pixels[y as usize * self.width + x as usize] = colour;
        }
    }

    fn into_frame(self) -> FrameBuffer {
        let size = FrameSize::new(self.width as u32, self.height as u32).unwrap();
        let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        let mut view = buffer.frame_mut();
        let (bytes, _) = view.plane_mut();
        for (out, [r, g, b]) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(self.pixels) {
            let byte = |v: f32| v.clamp(0.0, 255.0) as u8;
            out.copy_from_slice(&[byte(b), byte(g), byte(r), 0xFF]);
        }
        buffer
    }
}

fn hash(x: i64, y: i64) -> f32 {
    let mut v = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    v ^= v >> 29;
    v = v.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    v ^= v >> 32;
    (v & 0xFFFF) as f32 / 65535.0
}

fn background(kind: Background, width: usize, height: usize) -> Picture {
    let mut picture = Picture::new(width, height, [128.0; 3]);
    if let Background::Textured = kind {
        for y in 0..height {
            for x in 0..width {
                let (fx, fy) = (x as f32, y as f32);
                let s = (fx * 0.07).sin() * (fy * 0.031).cos() * 40.0
                    + ((fx + fy) * 0.013).sin() * 30.0;
                let n = (hash(x as i64, y as i64) - 0.5) * 50.0;
                let stripe = if (x / 23 + y / 41) % 2 == 0 {
                    20.0
                } else {
                    -20.0
                };
                picture.pixels[y * width + x] = [
                    120.0 + s + n + stripe,
                    110.0 + s * 0.6 + n,
                    90.0 - s * 0.5 + n - stripe,
                ];
            }
        }
    }
    picture
}

/// The truth of a face centred at (`cx`, `cy`), `fh` high and 0.78 `fh` wide.
fn truth(cx: f32, cy: f32, fh: f32) -> Truth {
    let (a, b) = (0.39 * fh, 0.5 * fh);
    let p = |u: f32, v: f32| [cx + u * a, cy + v * b];
    Truth {
        bx: [cx - a, cy - b, 2.0 * a, 2.0 * b],
        landmarks: [
            p(-0.38, -0.12),
            p(0.38, -0.12),
            p(0.0, 0.22),
            p(-0.28, 0.5),
            p(0.28, 0.5),
        ],
    }
}

fn ellipse(picture: &mut Picture, (cx, cy): (f32, f32), (rx, ry): (f32, f32), colour: [f32; 3]) {
    let (x0, x1) = ((cx - rx).floor() as i64, (cx + rx).ceil() as i64);
    let (y0, y1) = ((cy - ry).floor() as i64, (cy + ry).ceil() as i64);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (u, v) = ((x as f32 + 0.5 - cx) / rx, (y as f32 + 0.5 - cy) / ry);
            if u * u + v * v <= 1.0 {
                picture.set(x, y, colour);
            }
        }
    }
}

const SKIN: [f32; 3] = [224.0, 178.0, 148.0];
const HAIR: [f32; 3] = [60.0, 40.0, 30.0];

fn neck_and_hair(picture: &mut Picture, cx: f32, cy: f32, fh: f32) {
    let (a, b) = (0.39 * fh, 0.5 * fh);
    for y in (cy + 0.6 * b) as i64..(cy + 2.2 * b) as i64 {
        let t = (y as f32 - cy) / b;
        let half = if t < 1.25 {
            0.55 * a
        } else {
            0.55 * a + (t - 1.25) * 2.5 * a
        };
        for x in (cx - half) as i64..(cx + half) as i64 {
            let colour = if t < 1.25 {
                SKIN.map(|v| v * 0.8)
            } else {
                [60.0, 80.0, 140.0]
            };
            picture.set(x, y, colour);
        }
    }
    ellipse(picture, (cx, cy - 0.12 * b), (1.1 * a, b), HAIR);
}

fn draw_cartoon(picture: &mut Picture, cx: f32, cy: f32, fh: f32) {
    let (a, b) = (0.39 * fh, 0.5 * fh);
    neck_and_hair(picture, cx, cy, fh);
    ellipse(picture, (cx, cy + 0.05 * b), (a, 0.95 * b), SKIN);
    for s in [-1.0, 1.0] {
        let (ex, ey) = (cx + s * 0.38 * a, cy - 0.12 * b);
        ellipse(picture, (ex, ey), (0.2 * a, 0.08 * b), [250.0; 3]);
        ellipse(picture, (ex, ey), (0.09 * a, 0.075 * b), [40.0, 30.0, 25.0]);
        ellipse(picture, (ex, ey - 0.16 * b), (0.24 * a, 0.025 * b), HAIR);
    }
    ellipse(
        picture,
        (cx, cy + 0.2 * b),
        (0.1 * a, 0.06 * b),
        [190.0, 130.0, 105.0],
    );
    ellipse(
        picture,
        (cx, cy + 0.5 * b),
        (0.3 * a, 0.06 * b),
        [170.0, 60.0, 60.0],
    );
}

fn gauss(d2: f32, s2: f32) -> f32 {
    (-d2 / s2).exp()
}

/// Height field of a head: ellipsoid plus nose, brow, eye sockets, lips.
fn head_z(u: f32, v: f32) -> Option<f32> {
    let r2 = u * u + v * v;
    if r2 > 1.0 {
        return None;
    }
    let mut z = (1.0 - r2).sqrt();
    let nose_v = ((v + 0.15) / 0.4).clamp(0.0, 1.0);
    if (-0.15..0.3).contains(&v) {
        z += 0.25 * nose_v * gauss(u * u, 0.006 + 0.01 * nose_v);
    }
    z += 0.08 * gauss(u * u + (v - 0.22).powi(2), 0.004);
    z += 0.06 * gauss((v + 0.27).powi(2), 0.003) * gauss(u * u, 0.35);
    for s in [-1.0_f32, 1.0] {
        z -= 0.12 * gauss((u - s * 0.38).powi(2) + 2.0 * (v + 0.12).powi(2), 0.02);
        z += 0.05 * gauss((u - s * 0.45).powi(2) + (v - 0.2).powi(2), 0.02);
    }
    z += 0.04 * gauss(u * u * 0.2 + 4.0 * (v - 0.5).powi(2), 0.004);
    z += 0.05 * gauss(u * u * 0.5 + (v - 0.85).powi(2), 0.01);
    Some(z)
}

/// Albedo of the 3D head at (`u`, `v`): skin, eyes, brows, mouth.
fn head_albedo(u: f32, v: f32) -> [f32; 3] {
    let mut albedo = SKIN;
    for s in [-1.0_f32, 1.0] {
        let (eu, ev) = (u - s * 0.38, v + 0.12);
        if eu * eu / 0.03 + ev * ev / 0.004 < 1.0 {
            albedo = [240.0, 240.0, 235.0];
            if eu * eu + ev * ev * 0.6 < 0.0035 {
                albedo = [50.0, 35.0, 25.0];
            }
        }
        let bv = v + 0.3;
        if eu * eu / 0.04 + bv * bv / 0.0008 < 1.0 {
            albedo = HAIR;
        }
    }
    if u * u / 0.06 + (v - 0.5).powi(2) / 0.0015 < 1.0 {
        albedo = [175.0, 85.0, 80.0];
    }
    albedo
}

fn draw_3d(picture: &mut Picture, cx: f32, cy: f32, fh: f32) {
    let (a, b) = (0.39 * fh, 0.5 * fh);
    neck_and_hair(picture, cx, cy, fh);
    let light = {
        let l = [-0.45_f32, -0.55, 0.7];
        let n = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt();
        l.map(|v| v / n)
    };
    let (du, dv) = (1.0 / a, 1.0 / b);
    for y in (cy - b) as i64..(cy + b) as i64 + 1 {
        for x in (cx - a) as i64..(cx + a) as i64 + 1 {
            let u = (x as f32 + 0.5 - cx) / a;
            let v = (y as f32 + 0.5 - cy) / b;
            let Some(z) = head_z(u, v) else { continue };
            let zx = head_z(u + du, v).unwrap_or(0.0) - head_z(u - du, v).unwrap_or(0.0);
            let zy = head_z(u, v + dv).unwrap_or(0.0) - head_z(u, v - dv).unwrap_or(0.0);
            let n = [-zx / (2.0 * du), -zy / (2.0 * dv) * (b / a), 1.0];
            let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            let lambert = ((n[0] * light[0] + n[1] * light[1] + n[2] * light[2]) / length).max(0.0);
            let shade = 0.3 + 0.75 * lambert * (0.6 + 0.4 * z.min(1.0));
            picture.set(x, y, head_albedo(u, v).map(|c| c * shade));
        }
    }
}

/// A `width` by `height` frame with one face `face_height` px high, centred
/// horizontally and moved vertically so the face fits, drawn in `style` on
/// `background`.
pub fn scene(
    style: Style,
    background_kind: Background,
    (width, height): (u32, u32),
    face_height: f32,
) -> (FrameBuffer, Truth) {
    let mut picture = background(background_kind, width as usize, height as usize);
    let (w, h) = (width as f32, height as f32);
    let (cx, cy) = (
        w / 2.0,
        (h / 2.0).min(h - 0.5 * face_height).max(0.5 * face_height),
    );
    match style {
        Style::Cartoon => draw_cartoon(&mut picture, cx, cy, face_height),
        Style::Head3d => draw_3d(&mut picture, cx, cy, face_height),
    }
    (picture.into_frame(), truth(cx, cy, face_height))
}

/// A frame of `background` with no face.
pub fn empty_scene(background_kind: Background, (width, height): (u32, u32)) -> FrameBuffer {
    background(background_kind, width as usize, height as usize).into_frame()
}

/// A uniform frame of grey `value`.
pub fn uniform(value: u8, (width, height): (u32, u32)) -> FrameBuffer {
    Picture::new(width as usize, height as usize, [f32::from(value); 3]).into_frame()
}
