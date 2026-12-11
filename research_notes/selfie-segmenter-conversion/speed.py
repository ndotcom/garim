# SPDX-License-Identifier: GPL-3.0-or-later
"""Time several ONNX files interleaved in one run (ORT CPU, 1 intra-op thread, spinning off).

usage: speed.py FRAMES_DIR OUT.tsv label=path:layout:WxH ...   (layout nhwc|nchw)
Each round runs every model once, in an order rotated per round, on the same
real frame (cycling through the frames); 30 warm-up rounds, then 300 timed.
"""
import glob, statistics, sys, time
import numpy as np
import onnxruntime as ort

fdir, out = sys.argv[1], sys.argv[2]
models = []
for spec in sys.argv[3:]:
    label, rest = spec.split("=", 1)
    path, layout, size = rest.split(":")
    w, h = map(int, size.split("x"))
    so = ort.SessionOptions()
    so.intra_op_num_threads = 1; so.inter_op_num_threads = 1
    so.execution_mode = ort.ExecutionMode.ORT_SEQUENTIAL
    so.add_session_config_entry("session.intra_op.allow_spinning", "0")
    s = ort.InferenceSession(path, so, providers=["CPUExecutionProvider"])
    frames = []
    for f in sorted(glob.glob(f"{fdir}/*_{w}x{h}.rgb")):
        x = np.fromfile(f, np.uint8).reshape(1, h, w, 3).astype(np.float32) / 255.0
        frames.append(np.ascontiguousarray(x.transpose(0, 3, 1, 2)) if layout == "nchw" else x)
    models.append((label, s, s.get_inputs()[0].name, frames, []))

for r in range(330):
    k = r % len(models)
    for label, s, name, frames, times in models[k:] + models[:k]:
        x = frames[r % len(frames)]
        t0 = time.perf_counter(); s.run(None, {name: x}); dt = time.perf_counter() - t0
        if r >= 30:
            times.append(dt * 1e3)

with open(out, "w") as f:
    f.write("model\tmedian_ms\tp95_ms\tmin_ms\tmax_ms\tn\n")
    for label, _, _, _, t in models:
        t.sort()
        row = (label, statistics.median(t), t[int(0.95 * len(t)) - 1], t[0], t[-1], len(t))
        f.write("%s\t%.3f\t%.3f\t%.3f\t%.3f\t%d\n" % row)
        print("%-22s median %.3f  p95 %.3f  min %.3f  max %.3f  n %d" % row)
