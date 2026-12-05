# SPDX-License-Identifier: GPL-3.0-or-later
"""Print an ONNX file's header, declared inputs/outputs and op histogram. usage: inspect_io.py model.onnx"""
import sys, collections, onnx
m = onnx.load(sys.argv[1]); g = m.graph
print('ir', m.ir_version, 'opsets', [(o.domain or 'ai.onnx', o.version) for o in m.opset_import], 'producer', m.producer_name, m.producer_version)
print('doc_string', repr(g.doc_string), 'metadata', list(m.metadata_props))
et = onnx.TensorProto.DataType.Name
def show(v):
    t = v.type.tensor_type
    return v.name, et(t.elem_type), [d.dim_param or d.dim_value for d in t.shape.dim]
for v in g.input: print('input', *show(v))
for v in g.output: print('output', *show(v))
print('nodes', len(g.node), dict(collections.Counter(n.op_type for n in g.node).most_common()))
print('initializers', len(g.initializer), 'params', sum(int(__import__('numpy').prod(t.dims)) for t in g.initializer))
