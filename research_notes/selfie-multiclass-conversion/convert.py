# SPDX-License-Identifier: GPL-3.0-or-later
"""Convert Google's MediaPipe multiclass selfie segmenter TFLite to ONNX (opset 18) with tf2onnx.

usage: python -B -I convert.py IN.tflite OUT.onnx

The multiclass file has no custom operation, so tf2onnx converts it whole
and no hand repair is made. The opset is 18, as for the landscape file and
the landmark model (ADR-0024, ADR-0028). The script fails if any node
outside the standard ONNX domain remains. Its output is then rewritten by
`explicit_pads.py`, which gives the bundled file.
"""
import logging
import sys

import tf2onnx

logging.basicConfig(level=logging.INFO, format="%(levelname)s %(message)s")


def main(src, dst):
    model, _ = tf2onnx.convert.from_tflite(src, opset=18, output_path=dst)
    bad = [n.op_type for n in model.graph.node if n.domain not in ("", "ai.onnx") or n.op_type.startswith("TFL")]
    if bad:
        raise SystemExit(f"non-standard ops left: {bad}")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
