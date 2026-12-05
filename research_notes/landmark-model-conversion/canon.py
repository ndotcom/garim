# SPDX-License-Identifier: GPL-3.0-or-later
"""Rename every generated name in an ONNX file to a position-derived one, then save.
Initializers become w<k> in order of first use, node and inner tensor names n<k>/t<k>.<j>,
symbolic dims d<k>. Graph input/output names are kept. If two conversions give the same
bytes after this, they differ only in names.  usage: canon.py in.onnx out.onnx"""
import sys, onnx

m = onnx.load(sys.argv[1]); g = m.graph
keep = {v.name for v in g.input} | {v.name for v in g.output}
ren = {}
inits = {t.name: t for t in g.initializer}
order = []
for n in g.node:
    for i in n.input:
        if i in inits and i not in ren:
            ren[i] = f"w{len(order)}"; order.append(inits[i])
for k, n in enumerate(g.node):
    n.name = f"n{k}"
    for j, o in enumerate(n.output):
        if o not in keep: ren[o] = f"t{k}.{j}"
for n in g.node:
    n.input[:] = [ren.get(i, i) for i in n.input]
    n.output[:] = [ren.get(o, o) for o in n.output]
for t in order: t.name = ren[t.name]
del g.initializer[:]; g.initializer.extend(order)
dims = {}
for v in list(g.input) + list(g.output):
    for d in v.type.tensor_type.shape.dim:
        if d.dim_param:
            d.dim_param = dims.setdefault(d.dim_param, f"d{len(dims)}")
onnx.save(m, sys.argv[2])
