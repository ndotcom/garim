# SPDX-License-Identifier: GPL-3.0-or-later
"""Run two multiclass ONNX files on the same ten random inputs and compare.

usage: python -B -I ort_compare.py A.onnx B.onnx

ONNX Runtime, CPU provider, one intra-op thread. Inputs: ten uniform
tensors in [-1, 1) of shape [1, 256, 256, 3] (numpy `default_rng(0)`), the
model's input range. Prints, per input, the largest absolute difference of
the output `Identity` and whether the two outputs are bit-identical.
"""
import sys

import numpy as np
import onnxruntime as ort

o = ort.SessionOptions()
o.intra_op_num_threads = 1
a, b = (ort.InferenceSession(p, o, providers=["CPUExecutionProvider"]) for p in sys.argv[1:3])
rng = np.random.default_rng(0)
worst = 0.0
for k in range(10):
    x = rng.uniform(-1, 1, (1, 256, 256, 3)).astype(np.float32)
    ya = a.run(["Identity"], {"input_29": x})[0]
    yb = b.run(["Identity"], {"input_29": x})[0]
    d = float(np.abs(ya - yb).max())
    worst = max(worst, d)
    print(k, "max|diff|", d, "bitequal", bool(np.array_equal(ya, yb)), "range", float(ya.min()), float(ya.max()))
print("worst", worst)
