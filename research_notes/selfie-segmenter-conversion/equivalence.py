# SPDX-License-Identifier: GPL-3.0-or-later
"""Compare the TFLite, Garim's ONNX (conv1, conv2) and a third-party ONNX on the same inputs.

usage: equivalence.py KIND(general|landscape) TFLITE OURS1 OURS2 THIRD FRAMES_DIR LEGACY_TFLITE OUT.json
Inputs: 100 uniform [0,1) tensors (numpy default_rng seed 0) and the 100 frames
FRAMES_DIR/*_<W>x<H>.rgb (RGB24, already resized by ffmpeg, bilinear stretch),
scaled /255 as the model card and metadata say. Third party takes NCHW.
"""
import glob, json, sys
import numpy as np
import onnxruntime as ort
import tensorflow as tf

kind, tfl, ours1, ours2, third, fdir, legacy, out = sys.argv[1:]
h, w = (256, 256) if kind == "general" else (144, 256)

rng = np.random.default_rng(0)
rand = [rng.random((1, h, w, 3), dtype=np.float32) for _ in range(100)]
files = sorted(glob.glob(f"{fdir}/*_{w}x{h}.rgb"))
assert len(files) == 100, len(files)
real = [np.fromfile(f, np.uint8).reshape(1, h, w, 3).astype(np.float32) / 255.0 for f in files]


def tflite_runner(path):
    it = tf.lite.Interpreter(model_path=path, num_threads=1)
    it.allocate_tensors()
    i, o = it.get_input_details()[0]["index"], it.get_output_details()[0]["index"]

    def run(x):
        it.set_tensor(i, x); it.invoke(); return it.get_tensor(o).reshape(h, w).copy()
    return run


def onnx_runner(path, nchw):
    so = ort.SessionOptions(); so.intra_op_num_threads = 1; so.inter_op_num_threads = 1
    s = ort.InferenceSession(path, so, providers=["CPUExecutionProvider"])
    name = s.get_inputs()[0].name

    def run(x):
        x = np.ascontiguousarray(x.transpose(0, 3, 1, 2)) if nchw else x
        return s.run(None, {name: x})[0].reshape(h, w)
    return run


runners = {"tflite": tflite_runner(tfl), "ours": onnx_runner(ours1, False), "ours_conv2": onnx_runner(ours2, False),
           "third": onnx_runner(third, True), "legacy_tflite": tflite_runner(legacy)}
pairs = [("ours", "tflite"), ("ours_conv2", "ours"), ("third", "tflite"), ("ours", "third"), ("legacy_tflite", "tflite")]
res = {}
for set_name, xs in (("random", rand), ("real", real)):
    outs = {k: np.stack([r(x) for x in xs]) for k, r in runners.items()}
    for a, b in pairs:
        d = np.abs(outs[a].astype(np.float64) - outs[b])
        flip = (outs[a] > 0.5) != (outs[b] > 0.5)
        res[f"{set_name}:{a}-vs-{b}"] = {"max_abs": float(d.max()), "mean_abs": float(d.mean()),
                                         "decision_differs_share": float(flip.mean()),
                                         "decision_differs_pixels": int(flip.sum()), "pixels": int(flip.size)}
    res[f"{set_name}:tflite_mean_output"] = float(outs["tflite"].mean())
json.dump(res, open(out, "w"), indent=1)
for k, v in res.items():
    print(kind, k, v)
