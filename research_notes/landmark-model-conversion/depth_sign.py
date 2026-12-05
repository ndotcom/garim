# SPDX-License-Identifier: GPL-3.0-or-later
"""Nose tip (1) and ear-side cheek points (234, 454) z on every face crop: sign of the depth axis.
usage: depth_sign.py model.onnx face_crops.npz"""
import sys, numpy as np, onnxruntime as ort
s = ort.InferenceSession(sys.argv[1], providers=['CPUExecutionProvider'])
z = np.load(sys.argv[2]); nose, side, cx = [], [], []
for x in z['x']:
    lm = s.run(['Identity'], {'input_12': np.ascontiguousarray(x[None])})[0].reshape(478, 3)
    nose.append(lm[1, 2]); side.append((lm[234, 2] + lm[454, 2]) / 2); cx.append(lm[:, 2].mean())
nose, side, cx = map(np.array, (nose, side, cx))
print('n', len(nose), 'nose z min/max', nose.min(), nose.max(), 'cheek-side z min/max', side.min(), side.max(),
      'mean z over 478 min/max', cx.min(), cx.max(), 'nose<side in all', bool((nose < side).all()))
