# Test inputs of `tests/icon_resource.rs`: sources

Two files, both synthetic: flat colours, no picture of anything. No
photograph, and no picture of a person, is used or stored.

| File | Made by | What it is |
| --- | --- | --- |
| `two.ico` | `make_two_ico.py` (below) | An icon file of two images: a 16x16 32-bit bitmap image and a 256x256 PNG image, each one flat colour. Its directory holds the values of the two kinds of image in `assets/icon/garim.ico`: for the bitmap, planes 1, bit count 32, colour count 0; for the PNG, width and height bytes 0, planes 1, bit count 32 |
| `two.res` | Microsoft's resource compiler, from `two.ico` | The compiled resource file the test compares the build script's writer with, byte for byte |

## How they were made

- `two.ico`: `python -I make_two_ico.py two.ico`, with the script below.
- `two.res`: Microsoft's resource compiler, run once on 2026-12-09 on
  Windows 11 ARM64 build 26300, as `rc.exe /l 0x409 /fo two.res two.rc`,
  where `two.rc` is the one line `1 ICON "two.ico"`. The compiler: Windows
  SDK 10.0.26100.0, `bin\10.0.26100.0\arm64\rc.exe`, file version
  10.0.26100.9457, banner "Microsoft (R) Windows (R) Resource Compiler
  Version 10.0.10011.16384".
- `two.res` holds nothing but what the compiler derived from `two.ico`:
  its bytes were checked and hold no path, user name or timestamp.
- SHA-256 (the bytes are kept on every OS by `.gitattributes`):
  `two.ico` `9f4d34d16712ff8aef06b4ec17e0c5870e7526eb618a9d677fccfe8b1e6a9455`
  (1832 bytes);
  `two.res` `345b94d5d46eb21a8b617c8c8bdf9c51a5e4ae8eda72cc1f4a35fda86c69e0cd`
  (1960 bytes).

## `make_two_ico.py`

```python
# Writes two.ico: a 16x16 32-bit bitmap image and a 256x256 PNG image, flat
# colours, with the directory values an icon editor writes for these kinds.
import struct, sys, zlib

def bitmap_image(size, bgra):
    header = struct.pack('<IiiHHIIiiII', 40, size, size * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    colour = bytes(bgra) * (size * size)
    mask_row = b'\x00' * (((size + 31) // 32) * 4)
    return header + colour + mask_row * size

def png_image(size, rgba):
    def chunk(kind, data):
        return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind + data))
    row = b'\x00' + bytes(rgba) * size
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', size, size, 8, 6, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress(row * size, 9)) + chunk(b'IEND', b''))

images = [(16, bitmap_image(16, (0x30, 0x60, 0x90, 0xFF))), (256, png_image(256, (0x90, 0x60, 0x30, 0xFF)))]
offset = 6 + 16 * len(images)
out = struct.pack('<HHH', 0, 1, len(images))
for size, data in images:
    out += struct.pack('<BBBBHHII', size % 256, size % 256, 0, 0, 1, 32, len(data), offset)
    offset += len(data)
for _, data in images:
    out += data
open(sys.argv[1], 'wb').write(out)
```
