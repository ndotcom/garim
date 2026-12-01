# Test inputs of `garim-capture`: sources

Every file here is a synthetic pattern made by a script; no photograph,
drawing or picture of a person is used.

| File | What it is | Made by |
| --- | --- | --- |
| `mjpeg_bands_64x16_420.jpg` | Four vertical bands (red, green, blue, white), 64x16, baseline JPEG, 4:2:0, the standard Huffman tables | `cjpeg -quality 75 -sample 2x2` |
| `mjpeg_bands_64x16_422_restart.jpg` | The same bands, 64x16, 4:2:2, a restart marker after every MCU row (`DRI`) | `cjpeg -quality 75 -sample 2x1 -restart 1B` |
| `mjpeg_bands_1280x720_422.jpg` | The same bands, 1280x720, 4:2:2: the allocation count of the Linux backend's Motion-JPEG decode | `cjpeg -quality 75 -sample 2x1` |

The input of each was a binary PPM of the bands, written by this Python
script (`python3 bands.py <width> <height> > bands.ppm`):

```python
import sys
w, h = int(sys.argv[1]), int(sys.argv[2])
bands = [(255, 0, 0), (0, 255, 0), (0, 0, 255), (255, 255, 255)]
row = bytearray()
for x in range(w):
    row += bytes(bands[x * 4 // w])
sys.stdout.buffer.write(b"P6\n%d %d\n255\n" % (w, h) + bytes(row) * h)
```

`cjpeg` was libjpeg-turbo 3.2.0's. Without `-optimize` it writes the
standard Huffman tables (JPEG Annex K.3), which the tests rely on: a
frame with its `DHT` segments removed must decode, with the `AVI1`
marker, to the same picture as the frame with them.
