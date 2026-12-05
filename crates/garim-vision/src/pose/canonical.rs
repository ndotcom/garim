// SPDX-License-Identifier: GPL-3.0-or-later
//
// Adapted from MediaPipe,
// `mediapipe/modules/face_geometry/data/geometry_pipeline_metadata_landmarks.pbtxt`,
// https://github.com/google-ai-edge/mediapipe at commit
// dd1d0716a979cc3c94803df6c65c0cde3c53726e, under this notice:
//
//   Copyright 2020 The MediaPipe Authors.
//
//   Licensed under the Apache License, Version 2.0 (the "License");
//   you may not use this file except in compliance with the License.
//   You may obtain a copy of the License at
//
//        http://www.apache.org/licenses/LICENSE-2.0
//
//   Unless required by applicable law or agreed to in writing, software
//   distributed under the License is distributed on an "AS IS" BASIS,
//   WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//   See the License for the specific language governing permissions and
//   limitations under the License.
//
// Changed from the original: converted to Rust constants; only the 33
// landmarks of the `procrustes_landmark_basis` are kept (their ids, their
// weights, and the x, y, z of those 33 of the canonical mesh's 468
// vertices; no texture coordinates, no index buffer); each number is written
// as the shortest decimal that reads as the same `f32` MediaPipe parses.

//! The canonical face model's points the pose solver fits, in centimetres,
//! with MediaPipe's Procrustes weights: the 33 points MediaPipe's pose
//! solve weighs (the other 435 vertices carry weight 0 there, so the solver
//! needs only these).

/// How many landmarks the pose solver fits.
pub(super) const COUNT: usize = 33;

/// The landmark ids (indices into the 478 landmarks) of the fitted points.
pub(super) const IDS: [usize; COUNT] = [
    4, 6, 10, 33, 54, 67, 117, 119, 121, 127, 129, 132, 133, 136, 143, 147, 198, 205, 263, 284,
    297, 346, 348, 350, 356, 358, 361, 362, 365, 372, 376, 420, 425,
];
/// MediaPipe's weight of each fitted point, in the order of [`IDS`].
pub(super) const WEIGHTS: [f32; COUNT] = [
    0.07090994,   // 4
    0.032100145,  // 6
    0.008446551,  // 10
    0.05872417,   // 33
    0.00766708,   // 54
    0.009078059,  // 67
    0.009791938,  // 117
    0.014565368,  // 119
    0.018591361,  // 121
    0.0051979944, // 127
    0.120625205,  // 129
    0.0055600186, // 132
    0.053286184,  // 133
    0.066890456,  // 136
    0.014816548,  // 143
    0.014262834,  // 147
    0.025462192,  // 198
    0.04725228,   // 205
    0.05872417,   // 263
    0.00766708,   // 284
    0.009078059,  // 297
    0.009791938,  // 346
    0.014565368,  // 348
    0.018591361,  // 350
    0.0051979944, // 356
    0.120625205,  // 358
    0.0055600186, // 361
    0.053286184,  // 362
    0.066890456,  // 365
    0.014816548,  // 372
    0.014262834,  // 376
    0.025462192,  // 420
    0.04725228,   // 425
];
/// The canonical model's position of each fitted point, in the order of [`IDS`].
pub(super) const VERTICES: [[f32; 3]; COUNT] = [
    [0.0, -0.46317, 7.58658],          // 4
    [0.0, 2.473255, 5.788627],         // 6
    [0.0, 8.261778, 4.481535],         // 10
    [-4.445859, 2.663991, 3.173422],   // 33
    [-6.279331, 6.615427, 1.42585],    // 54
    [-3.523964, 8.005976, 3.729163],   // 67
    [-5.258659, 0.945811, 2.974312],   // 117
    [-3.300681, 0.861641, 3.872784],   // 119
    [-1.820731, 1.467954, 4.224124],   // 121
    [-7.743095, 2.364999, -2.005167],  // 127
    [-1.785794, -0.978284, 4.85047],   // 129
    [-7.270895, -2.890917, -2.252455], // 132
    [-1.856432, 2.585245, 3.757904],   // 133
    [-5.085276, -7.17859, 0.714711],   // 136
    [-6.407571, 2.236021, 1.560843],   // 143
    [-6.234883, -1.94443, 1.663542],   // 147
    [-1.246815, 0.230297, 5.681036],   // 198
    [-3.832928, -1.537326, 4.137731],  // 205
    [4.445859, 2.663991, 3.173422],    // 263
    [6.279331, 6.615427, 1.42585],     // 284
    [3.523964, 8.005976, 3.729163],    // 297
    [5.258659, 0.945811, 2.974312],    // 346
    [3.300681, 0.861641, 3.872784],    // 348
    [1.820731, 1.467954, 4.224124],    // 350
    [7.743095, 2.364999, -2.005167],   // 356
    [1.785794, -0.978284, 4.85047],    // 358
    [7.270895, -2.890917, -2.252455],  // 361
    [1.856432, 2.585245, 3.757904],    // 362
    [5.085276, -7.17859, 0.714711],    // 365
    [6.407571, 2.236021, 1.560843],    // 372
    [6.234883, -1.94443, 1.663542],    // 376
    [1.246815, 0.230297, 5.681036],    // 420
    [3.832928, -1.537326, 4.137731],   // 425
];
