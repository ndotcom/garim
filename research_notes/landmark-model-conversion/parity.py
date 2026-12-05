# SPDX-License-Identifier: GPL-3.0-or-later
"""TFLite interpreter vs ONNX Runtime on the same input tensors.
usage: parity.py model.tflite model.onnx face_crops.npz out_prefix"""
import json, sys
import numpy as np
import tensorflow as tf
import onnxruntime as ort

tfl_path, onnx_path, crops_path, out = sys.argv[1:5]
it = tf.lite.Interpreter(model_path=tfl_path)
it.allocate_tensors()
tin = it.get_input_details()[0]
touts = {d['name']: d['index'] for d in it.get_output_details()}
so = ort.SessionOptions(); so.intra_op_num_threads = 1
s = ort.InferenceSession(onnx_path, so, providers=['CPUExecutionProvider'])
oin = s.get_inputs()[0].name
onames = [o.name for o in s.get_outputs()]
print('tflite input', tin['name'], tin['shape'], tin['dtype'], 'outputs', sorted(touts), file=sys.stderr)
print('ort', ort.__version__, 'outputs', onames, file=sys.stderr)


def run(x):
    it.set_tensor(tin['index'], x); it.invoke()
    t = {n: it.get_tensor(touts[n]).copy() for n in onames}
    o = dict(zip(onames, s.run(None, {oin: x})))
    return t, o


def sig(v):
    return 1.0 / (1.0 + np.exp(-v.astype(np.float64)))


inputs = [('zeros', np.zeros((1, 256, 256, 3), np.float32)), ('ones', np.ones((1, 256, 256, 3), np.float32))]
for seed in range(5):
    inputs.append((f'uniform_seed{seed}', np.random.default_rng(seed).random((1, 256, 256, 3), dtype=np.float32)))
g = np.linspace(0, 1, 256, dtype=np.float32)
grad = np.stack([np.broadcast_to(g[None, :], (256, 256)), np.broadcast_to(g[:, None], (256, 256)),
                 np.broadcast_to((g[None, :] + g[:, None]) / 2, (256, 256))], -1)[None].astype(np.float32)
inputs.append(('gradient', np.ascontiguousarray(grad)))
synthetic = len(inputs)
z = np.load(crops_path)
for i, x in zip(z['ids'], z['x']):
    inputs.append((str(i), np.ascontiguousarray(x[None])))

rows = []
for name, x in inputs:
    t, o = run(x)
    lt, lo = t['Identity'].reshape(478, 3), o['Identity'].reshape(478, 3)
    d = np.abs(lt.astype(np.float64) - lo)
    pt, po = float(t['Identity_1'].ravel()[0]), float(o['Identity_1'].ravel()[0])
    tt, to = float(t['Identity_2'].ravel()[0]), float(o['Identity_2'].ravel()[0])
    rows.append(dict(name=name, kind='synthetic' if len(rows) < synthetic else 'face',
                     lm_max=float(d.max()), lm_mean=float(d.mean()),
                     lm_xy_max=float(d[:, :2].max()), lm_xy_mean=float(d[:, :2].mean()), lm_z_max=float(d[:, 2].max()),
                     lm_xy_dist_max=float(np.hypot(*(lt[:, :2] - lo[:, :2]).T).max()),
                     pres_logit_tfl=pt, pres_logit_ort=po, pres_logit_diff=abs(pt - po),
                     pres_prob_diff=float(abs(sig(np.array(pt)) - sig(np.array(po)))), pres_prob_tfl=float(sig(np.array(pt))),
                     tongue_tfl=tt, tongue_ort=to, tongue_diff=abs(tt - to)))
json.dump(rows, open(out + '.json', 'w'), indent=1)


def summ(rs, k, f):
    v = np.array([r[k] for r in rs]); return f(v)


lines = ['| set | n | landmark max abs (crop px) | landmark mean abs | x/y max | x/y Euclid max | z max | presence logit max diff | presence prob max diff | tongue max diff | presence prob (TFLite) min / max |',
         '|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|']
for kind in ('synthetic', 'face'):
    rs = [r for r in rows if r['kind'] == kind]
    lines.append(f"| {kind} | {len(rs)} | {summ(rs,'lm_max',np.max):.3g} | {summ(rs,'lm_mean',np.mean):.3g} | "
                 f"{summ(rs,'lm_xy_max',np.max):.3g} | {summ(rs,'lm_xy_dist_max',np.max):.3g} | {summ(rs,'lm_z_max',np.max):.3g} | "
                 f"{summ(rs,'pres_logit_diff',np.max):.3g} | {summ(rs,'pres_prob_diff',np.max):.3g} | "
                 f"{summ(rs,'tongue_diff',np.max):.3g} | {summ(rs,'pres_prob_tfl',np.min):.4f} / {summ(rs,'pres_prob_tfl',np.max):.4f} |")
lines.append('')
lines.append('| synthetic input | landmark max | landmark mean | presence logit TFLite | ORT | diff | tongue diff |')
lines.append('|---|---:|---:|---:|---:|---:|---:|')
for r in rows[:synthetic]:
    lines.append(f"| {r['name']} | {r['lm_max']:.3g} | {r['lm_mean']:.3g} | {r['pres_logit_tfl']:.5f} | {r['pres_logit_ort']:.5f} | {r['pres_logit_diff']:.3g} | {r['tongue_diff']:.3g} |")
open(out + '.md', 'w').write('\n'.join(lines) + '\n')
print('\n'.join(lines))
