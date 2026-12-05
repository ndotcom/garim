# SPDX-License-Identifier: GPL-3.0-or-later
"""Print a tflite file's output tensors in order and the descriptions its own TFLITE_METADATA gives for them,
read with the flatbuffer schemas that ship in the mediapipe wheel (mediapipe/tasks/metadata/).
usage: output_meta.py model.tflite"""
import sys
from mediapipe.tasks.metadata import schema_py_generated as tfl
from mediapipe.tasks.metadata import metadata_schema_py_generated as md

buf = bytearray(open(sys.argv[1], 'rb').read())
m = tfl.Model.GetRootAsModel(buf, 0)
g = m.Subgraphs(0)
for k in range(g.OutputsLength()):
    t = g.Tensors(g.Outputs(k))
    print(f'tflite output {k}: {t.Name().decode()} shape {list(t.ShapeAsNumpy())}')
for i in range(m.MetadataLength()):
    if m.Metadata(i).Name().decode() != 'TFLITE_METADATA':
        continue
    data = bytearray(m.Buffers(m.Metadata(i).Buffer()).DataAsNumpy().tobytes())
    meta = md.ModelMetadata.GetRootAsModelMetadata(data, 0)
    print('metadata model:', meta.Name().decode(), '|', meta.Description().decode(), '| version', meta.Version().decode())
    sg = meta.SubgraphMetadata(0)
    for k in range(sg.OutputTensorMetadataLength()):
        o = sg.OutputTensorMetadata(k)
        print(f'metadata output {k}: {o.Name().decode()} | {o.Description().decode()}')
