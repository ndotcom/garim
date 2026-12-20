# SPDX-License-Identifier: GPL-3.0-or-later
"""Write the zero padding of every Conv, AveragePool and MaxPool that leaves it out.

usage: python -B -I explicit_pads.py IN.onnx OUT.onnx

An ONNX convolution or pooling without a `pads` attribute (and with no
`auto_pad`, or `auto_pad` NOTSET) has zero padding. ONNX Runtime's CoreML
execution provider, building an MLProgram, refuses such a node ("Unable to
parse ML Program: in operation ...: Required param 'pad' is missing"), so
this script writes `pads` = 0 on each of them. It changes no computation:
on the CPU provider the rewritten file's outputs equal the original's bit
for bit. A node with `auto_pad` SAME_UPPER, SAME_LOWER or VALID stops the
script (tf2onnx wrote none in this file). The model is saved after ONNX's
shape inference, which adds the inferred shapes (`value_info`) to the
graph; the bundled file was made that way.
"""
import sys

import onnx
from onnx import helper


def main(src, dst):
    m = onnx.shape_inference.infer_shapes(onnx.load(src))
    shapes = {v.name: v.type.tensor_type.shape.dim for v in list(m.graph.value_info) + list(m.graph.input)}
    rewritten = 0
    for n in m.graph.node:
        if n.op_type not in ("Conv", "AveragePool", "MaxPool"):
            continue
        at = {a.name: a for a in n.attribute}
        if "auto_pad" in at and at["auto_pad"].s.decode() != "NOTSET":
            raise SystemExit(f"{n.name}: auto_pad {at['auto_pad'].s.decode()} is not handled")
        if "pads" not in at:
            spatial = len(shapes[n.input[0]]) - 2
            n.attribute.append(helper.make_attribute("pads", [0] * (2 * spatial)))
            rewritten += 1
    onnx.save(m, dst)
    print("rewritten", rewritten)


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
